use std::{
    net::Ipv4Addr,
    sync::{
        atomic::{AtomicUsize, Ordering::Relaxed},
        Arc, Mutex,
    },
    thread,
    time::Duration,
};
use tokio::{
    io::copy_bidirectional,
    net::{TcpListener, TcpStream},
    sync::{oneshot, Semaphore},
    time::timeout,
};
use tokio_rustls::{
    rustls::{pki_types::PrivatePkcs8KeyDer, ClientConfig, RootCertStore, ServerConfig},
    TlsAcceptor, TlsConnector,
};
use windows_sys::Win32::Security::Cryptography::*;
const ORIGINS: [&str; 2] = ["steamstore-a.akamaihd.net", "steambroadcast.akamaized.net"];
const LOCAL: Ipv4Addr = Ipv4Addr::new(127, 0, 0, 21);
use crate::prefs;
struct Trust(usize, &'static str);
const LABEL: &[u8] = b"SwiftLink Community Session";
pub fn cleanup() {
    for key in ["SessionA", "SessionB"] {
        let der = prefs::get(key);
        if !der.windows(LABEL.len()).any(|v| v == LABEL) {
            continue;
        }
        unsafe {
            let store = CertOpenSystemStoreW(0, crate::w("ROOT").as_ptr());
            if store.is_null() {
                continue;
            }
            let mut ctx = CertEnumCertificatesInStore(store, std::ptr::null());
            while !ctx.is_null() {
                let bytes =
                    std::slice::from_raw_parts((*ctx).pbCertEncoded, (*ctx).cbCertEncoded as usize);
                if bytes == der {
                    drop(Trust(ctx as usize, key));
                    break;
                }
                ctx = CertEnumCertificatesInStore(store, ctx);
            }
            CertCloseStore(store, 0);
        }
    }
}

impl Drop for Trust {
    fn drop(&mut self) {
        unsafe {
            if CertDeleteCertificateFromStore(self.0 as *const CERT_CONTEXT) != 0 {
                prefs::set(self.1, &[]);
            } else {
                crate::alert(
                    std::ptr::null_mut(),
                    "证书清理失败，请在 certmgr.msc 检查 SwiftLink Community Session。",
                )
            }
        }
    }
}
pub(crate) fn identity() -> Result<(ServerConfig, Vec<u8>), String> {
    use rcgen::*;
    let mut p =
        CertificateParams::new(vec!["steamcommunity.com".into()]).map_err(|e| e.to_string())?;
    p.distinguished_name = DistinguishedName::new();
    p.distinguished_name
        .push(DnType::CommonName, "steamcommunity.com");
    p.distinguished_name
        .push(DnType::OrganizationName, "SwiftLink Community Session");
    p.is_ca = IsCa::ExplicitNoCa;
    p.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    p.not_before = time::OffsetDateTime::now_utc() - time::Duration::minutes(5);
    p.not_after = time::OffsetDateTime::now_utc() + time::Duration::days(1);
    let key = KeyPair::generate().map_err(|e| e.to_string())?;
    let cert = p
        .self_signed(&key)
        .map_err(|e| e.to_string())?
        .der()
        .clone();
    let config = ServerConfig::builder_with_provider(Arc::new(
        tokio_rustls::rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|e| e.to_string())?
    .with_no_client_auth()
    .with_single_cert(
        vec![cert.clone()],
        PrivatePkcs8KeyDer::from(key.serialize_der()).into(),
    )
    .map_err(|e| e.to_string())?;
    Ok((config, cert.to_vec()))
}
fn trust(bytes: &[u8], slot: &'static str) -> Result<Trust, String> {
    unsafe {
        let store = CertOpenSystemStoreW(0, crate::w("ROOT").as_ptr());
        if store.is_null() {
            return Err("无法打开当前用户证书存储".into());
        }
        if !prefs::set(slot, bytes) {
            CertCloseStore(store, 0);
            return Err("无法保存证书清理记录".into());
        }
        let mut ctx = std::ptr::null_mut();
        let ok = CertAddEncodedCertificateToStore(
            store,
            X509_ASN_ENCODING,
            bytes.as_ptr(),
            bytes.len() as _,
            CERT_STORE_ADD_NEW,
            &mut ctx,
        );
        CertCloseStore(store, 0);
        if ok == 0 {
            return Err("未获证书信任，社区反代未启用".into());
        }
        Ok(Trust(ctx as usize, slot))
    }
}
struct Session {
    active: Arc<Mutex<TlsAcceptor>>,
    renew: std::time::SystemTime,
    der: Vec<u8>,
    _trust: Trust,
    halt: oneshot::Sender<()>,
    worker: thread::JoinHandle<()>,
}
static SESSION: Mutex<Option<Session>> = Mutex::new(None);
pub fn stop() {
    if let Some(s) = SESSION.lock().unwrap().take() {
        let _ = s.halt.send(());
        let _ = s.worker.join();
    }
}
async fn serve(
    sock: TcpStream,
    a: TlsAcceptor,
    c: TlsConnector,
    first: Arc<AtomicUsize>,
    allowed: [bool; 2],
) {
    let Ok(Ok(mut local)) = timeout(Duration::from_secs(8), a.accept(sock)).await else {
        return;
    };
    if local.get_ref().1.server_name() != Some("steamcommunity.com") {
        return;
    }
    let start = first.load(Relaxed);
    for i in 0..2 {
        let idx = (start + i) % 2;
        if !allowed[idx] {
            continue;
        }
        let host = ORIGINS[idx];
        let dial = async {
            let stream = TcpStream::connect((host, 443)).await?;
            c.connect(host.try_into().unwrap(), stream).await
        };
        if let Ok(Ok(mut remote)) = timeout(Duration::from_secs(5), dial).await {
            first.store(idx, Relaxed);
            let _ = copy_bidirectional(&mut local, &mut remote).await;
            return;
        }
    }
}
fn launch(primary: usize, allowed: [bool; 2]) -> Result<Session, String> {
    let listener =
        std::net::TcpListener::bind((LOCAL, 443)).map_err(|e| format!("社区端口不可用 {e}"))?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let listener = {
        let _guard = rt.enter();
        TcpListener::from_std(listener).map_err(|e| e.to_string())?
    };
    let (cfg, der) = identity()?;
    let accept = TlsAcceptor::from(Arc::new(cfg));
    let roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let connect = TlsConnector::from(Arc::new(
        ClientConfig::builder_with_provider(Arc::new(
            tokio_rustls::rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_root_certificates(roots)
        .with_no_client_auth(),
    ));
    let (halt, rx) = oneshot::channel();
    let guard = trust(&der, "SessionA")?;
    let active = Arc::new(Mutex::new(accept));
    let listener_key = active.clone();
    let worker = thread::spawn(move || {
        let first = Arc::new(AtomicUsize::new(primary));
        let slots = Arc::new(Semaphore::new(64));
        rt.spawn(async move {
            loop {
                let Ok((sock, _)) = listener.accept().await else {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    continue;
                };
                let Ok(permit) = slots.clone().try_acquire_owned() else {
                    continue;
                };
                let job = serve(
                    sock,
                    listener_key.lock().unwrap().clone(),
                    connect.clone(),
                    first.clone(),
                    allowed,
                );
                tokio::spawn(async move {
                    let _permit = permit;
                    job.await;
                });
            }
        });
        let _ = rt.block_on(rx);
        rt.shutdown_background();
    });
    Ok(Session {
        der,
        active,
        renew: std::time::SystemTime::now() + Duration::from_secs(22 * 3600),
        _trust: guard,
        halt,
        worker,
    })
}
fn matches_page(body: &str) -> bool {
    let page = body.to_ascii_lowercase();
    page.contains("steamcommunity.com")
        && [
            "apphub",
            "community_home",
            "steam community :: home",
            "communityhome",
        ]
        .iter()
        .any(|s| page.contains(s))
}
fn check(name: &str, local: bool) -> bool {
    let der = if local {
        SESSION.lock().unwrap().as_ref().map(|s| s.der.clone())
    } else {
        None
    };
    crate::http::page(name, der.as_deref())
        .is_some_and(|r| matches_page(&String::from_utf8_lossy(&r)))
}
pub fn run(apply: bool) -> (Option<Ipv4Addr>, String) {
    let jobs = ORIGINS.map(|n| thread::spawn(move || check(n, false)));
    let names: Vec<_> = ORIGINS
        .into_iter()
        .zip(jobs)
        .filter_map(|(n, j)| j.join().ok().filter(|ok| *ok).map(|_| n))
        .collect();
    if names.is_empty() {
        return (None, "两个备用入口均未确认社区首页".into());
    }
    if !apply {
        return (None, format!("备用入口 {}/2 可用，未安装证书", names.len()));
    }
    match launch(
        if names[0] == ORIGINS[0] { 0 } else { 1 },
        ORIGINS.map(|h| names.contains(&h)),
    ) {
        Ok(session) => *SESSION.lock().unwrap() = Some(session),
        Err(e) => return (None, e),
    }
    if !check("steamcommunity.com", true) {
        stop();
        return (None, "反代首页校验失败，已请求清理证书".into());
    }
    (
        Some(Ipv4Addr::new(127, 0, 0, 21)),
        format!("社区首页验证通过 · 反代入口 {} 个", names.len()),
    )
}

#[test]
fn session_keys_are_unique() {
    let (_, a) = identity().unwrap();
    let (_, b) = identity().unwrap();
    assert_ne!(a, b);
}

#[test]
fn offline_tls() {
    let (server, cert) = identity().unwrap();
    let mut roots = RootCertStore::empty();
    roots.add(cert.into()).unwrap();
    let client = ClientConfig::builder_with_provider(Arc::new(
        tokio_rustls::rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_root_certificates(roots)
    .with_no_client_auth();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let (a, b) = tokio::io::duplex(65536);
        let accept = TlsAcceptor::from(Arc::new(server));
        let task = tokio::spawn(async move { accept.accept(a).await.unwrap() });
        let _client = TlsConnector::from(Arc::new(client))
            .connect("steamcommunity.com".try_into().unwrap(), b)
            .await
            .unwrap();
        assert_eq!(
            task.await.unwrap().get_ref().1.server_name(),
            Some("steamcommunity.com")
        );
    });
}

pub fn renew() -> Result<(), String> {
    let mut session = SESSION.lock().unwrap();
    let Some(s) = session.as_mut() else {
        return Ok(());
    };
    let now = std::time::SystemTime::now();
    if now < s.renew {
        return Ok(());
    }
    s.renew = now + Duration::from_secs(1800);
    let (cfg, der) = identity()?;
    let key = if s._trust.1 == "SessionA" {
        "SessionB"
    } else {
        "SessionA"
    };
    let guard = trust(&der, key)?;
    *s.active.lock().unwrap() = TlsAcceptor::from(Arc::new(cfg));
    s.der = der;
    s._trust = guard;
    s.renew = now + Duration::from_secs(22 * 3600);
    Ok(())
}
