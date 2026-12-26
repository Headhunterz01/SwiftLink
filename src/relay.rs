use crate::{net, wire};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use std::{
    io::{self, Read, Write},
    net::{IpAddr, Ipv4Addr, Shutdown, TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
        Arc, Mutex,
    },
    thread,
    time::Duration,
};
static SERVERS: Mutex<Vec<(Arc<AtomicBool>, thread::JoinHandle<()>)>> = Mutex::new(Vec::new());
pub fn stop() {
    crate::community::stop();
    for (flag, j) in SERVERS.lock().unwrap().drain(..) {
        flag.store(true, SeqCst);
        let _ = j.join();
    }
}
/// 公共 DNS 在国内经常被污染，这里为 Steam 域名保留一组实测可达的 Akamai 边缘 IP。
/// 放在候选列表最前面，确保 scan 截断后仍然保留。
fn fallback_ips(host: &str) -> &'static [Ipv4Addr] {
    const STEAM: &[Ipv4Addr] = &[
        Ipv4Addr::new(184, 29, 46, 118),
        Ipv4Addr::new(104, 81, 131, 7),
        Ipv4Addr::new(2, 23, 88, 217),
        Ipv4Addr::new(23, 61, 225, 233),
        Ipv4Addr::new(23, 222, 49, 49),
    ];
    if matches!(host, "steamcommunity.com" | "store.steampowered.com") {
        STEAM
    } else {
        &[]
    }
}
use std::{collections::HashMap, sync::LazyLock, time::Instant};
type Cache = HashMap<String, (Instant, Vec<Ipv4Addr>)>;
static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(Default::default);
static EPOCH: AtomicUsize = AtomicUsize::new(0);
pub fn reset() {
    EPOCH.fetch_add(1, SeqCst);
    CACHE.lock().unwrap().clear();
}
pub fn resolve(host: &str) -> Vec<Ipv4Addr> {
    if let Some((expires, ips)) = CACHE.lock().unwrap().get(host) {
        if *expires > Instant::now() {
            return ips.clone();
        }
    }
    let epoch = EPOCH.load(SeqCst);
    let query = URL_SAFE_NO_PAD.encode(wire::encode_dns_query_a(host).unwrap());
    let (mut ips, ttl) = crate::http::RT.block_on(async {
        let jobs = ["dns.google", "cloudflare-dns.com", "dns.alidns.com"].map(|domain| {
            tokio::spawn(crate::http::doh(format!(
                "https://{domain}/dns-query?dns={query}"
            )))
        });
        let mut ips = vec![];
        let mut ttl = 600;
        for job in jobs {
            if let Ok(Some((answers, t))) = job.await {
                ttl = ttl.min(t);
                for addr in answers.into_iter().take(3) {
                    if let IpAddr::V4(ip) = addr {
                        if net::valid(&ip) && !ips.contains(&ip) {
                            ips.push(ip)
                        }
                    }
                }
            }
        }
        (ips, ttl)
    });
    for &ip in fallback_ips(host) {
        if !ips.contains(&ip) {
            ips.push(ip)
        }
    }
    let mut cache = CACHE.lock().unwrap();
    if epoch == EPOCH.load(SeqCst) && !ips.is_empty() {
        cache.insert(
            host.into(),
            (Instant::now() + Duration::from_secs(ttl), ips.clone()),
        );
    }
    ips
}
const COMMUNITY: &str = "steamcommunity.com";
fn first_record(hdr: [u8; 5], data: &[u8], host: &str) -> io::Result<Vec<u8>> {
    if host == COMMUNITY {
        if data.first() != Some(&1) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        return Ok([hdr.as_slice(), data].concat());
    }
    hello(data, host)
}
fn stage_error(stage: &str, e: &io::Error) -> String {
    let reason = match e.kind() {
        io::ErrorKind::ConnectionReset => "连接重置",
        io::ErrorKind::ConnectionRefused => "拒绝连接",
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => "超时",
        io::ErrorKind::UnexpectedEof => "对端关闭",
        _ => return format!("{stage} {e}"),
    };
    format!("{stage} {reason}")
}
fn response(peer: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut head = [0; 5];
    peer.read_exact(&mut head)?;
    match head[0] {
        22 => Ok(head.to_vec()),
        21 if u16::from_be_bytes([head[3], head[4]]) == 2 => {
            let mut alert = [0; 2];
            peer.read_exact(&mut alert)?;
            Err(io::Error::other(format!(
                "TLS Alert {} (level {})",
                alert[1], alert[0]
            )))
        }
        t => Err(io::Error::other(format!("首条记录类型 {t}"))),
    }
}
fn hello(data: &[u8], host: &str) -> io::Result<Vec<u8>> {
    if data.is_empty() || data[0] != 1 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let at = data
        .windows(host.len())
        .position(|p| p.eq_ignore_ascii_case(host.as_bytes()))
        .ok_or(io::ErrorKind::InvalidData)?;
    let (msg, split) = (data, at + host.len() / 2);
    let mut out = vec![];
    let (a, b) = msg.split_at(split);
    for chunk in [a, b] {
        out.extend([22, 3, 1]);
        out.extend((chunk.len() as u16).to_be_bytes());
        out.extend(chunk)
    }
    Ok(out)
}
fn forward(
    mut local: TcpStream,
    host: &str,
    ips: &[Ipv4Addr],
    preferred: &AtomicUsize,
    diagnostic: Option<Arc<Mutex<String>>>,
) -> io::Result<()> {
    local.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut hdr = [0; 5];
    local.read_exact(&mut hdr)?;
    let n = u16::from_be_bytes([hdr[3], hdr[4]]) as usize;
    if hdr[0] != 22 || n > 16384 || n < 40 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut buf = vec![0; n];
    local.read_exact(&mut buf)?;
    let first = first_record(hdr, &buf, host)?;
    let start = preferred.load(SeqCst);
    let report = |msg: String| {
        if let Some(d) = &diagnostic {
            *d.lock().unwrap() = msg
        }
    };
    for offset in 0..if diagnostic.is_some() { 1 } else { ips.len() } {
        let index = (start + offset) % ips.len();
        report("TCP 连接中".into());
        let mut peer = match TcpStream::connect_timeout(
            &(ips[index], 443).into(),
            Duration::from_millis(1300),
        ) {
            Ok(p) => p,
            Err(e) => {
                report(stage_error("TCP", &e));
                continue;
            }
        };
        peer.set_read_timeout(Some(Duration::from_millis(1800)))?;
        peer.set_write_timeout(Some(Duration::from_secs(10)))?;
        if let Err(e) = peer.write_all(&first) {
            report(stage_error("发送握手", &e));
            continue;
        }
        report("等待 TLS 首包".into());
        let resp = match response(&mut peer) {
            Ok(r) => r,
            Err(e) => {
                report(stage_error("TLS 首包", &e));
                continue;
            }
        };
        report("已收握手首包".into());
        preferred.store(index, SeqCst);
        let idle = Some(Duration::from_secs(120));
        peer.set_read_timeout(idle)?;
        local.set_read_timeout(idle)?;
        local.set_write_timeout(idle)?;
        local.write_all(&resp)?;
        let mut a = local.try_clone()?;
        let mut b = peer.try_clone()?;
        thread::scope(|scope| {
            scope.spawn(move || {
                let _ = io::copy(&mut a, &mut b);
                let _ = b.shutdown(Shutdown::Write);
            });
            let _ = io::copy(&mut peer, &mut local);
            let _ = local.shutdown(Shutdown::Both);
        });
        return Ok(());
    }
    Err(io::ErrorKind::NotConnected.into())
}

pub fn start(
    host: &'static str,
    addr: Ipv4Addr,
    apply: bool,
    ips: Vec<Ipv4Addr>,
) -> Result<u128, String> {
    let count = ips.len();
    if ips.is_empty() {
        return Err("公共 DNS 未返回可用地址".into());
    }
    let listener =
        TcpListener::bind((addr, 443)).map_err(|e| format!("本机 443 端口不可用 {e}"))?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let done = Arc::new(AtomicBool::new(false));
    let cancel = done.clone();
    let index = Arc::new(AtomicUsize::new(0));
    let pref = index.clone();
    let diag = Arc::new(Mutex::new(None::<Arc<Mutex<String>>>));
    let current = diag.clone();
    let addresses = ips.clone();
    let worker = thread::spawn(move || {
        let mut pool = Arc::new(ips);
        let mut version = EPOCH.load(SeqCst);
        let mut age = std::time::Instant::now();

        while !cancel.load(SeqCst) {
            match listener.accept() {
                Ok((s, _)) => {
                    if Arc::strong_count(&pref) > 48 {
                        continue;
                    }
                    if age.elapsed().as_secs() > 300 || version != EPOCH.load(SeqCst) {
                        version = EPOCH.load(SeqCst);
                        let refreshed = resolve(host);
                        if !refreshed.is_empty() {
                            pool = Arc::new(refreshed)
                        }
                        age = std::time::Instant::now();
                    }
                    let diagnostic = current.lock().unwrap().clone();
                    let p = pref.clone();
                    let list = pool.clone();
                    thread::spawn(move || {
                        let _ = s.set_nonblocking(false);
                        let _ = forward(s, host, &list, &p, diagnostic);
                    });
                }
                Err(_) => thread::sleep(Duration::from_millis(25)),
            }
        }
    });
    let check = retry(count, &index, || {
        if host != COMMUNITY {
            return net::probe(host, Some(addr));
        }
        let ip = addresses[index.load(SeqCst) % count];
        let trace = Arc::new(Mutex::new("等待本地握手".to_string()));
        *diag.lock().unwrap() = Some(trace.clone());
        let result = net::probe(host, Some(addr));
        *diag.lock().unwrap() = None;
        result.map_err(|e| format!("{ip} {} [{e}]", trace.lock().unwrap()))
    });
    if apply && check.is_ok() {
        SERVERS.lock().unwrap().push((done, worker))
    } else {
        done.store(true, SeqCst);
        let _ = worker.join();
    }
    check
}
pub fn address(host: &str) -> Option<Ipv4Addr> {
    let n = match host {
        "steamcommunity.com" => 21,
        "store.steampowered.com" => 22,
        "github.com" => 23,
        "raw.githubusercontent.com" => 24,
        _ => return None,
    };
    Some(Ipv4Addr::new(127, 0, 0, n))
}
fn retry(
    count: usize,
    index: &AtomicUsize,
    mut probe: impl FnMut() -> Result<u128, String>,
) -> Result<u128, String> {
    let mut errors = Vec::new();
    let mut tried = vec![false; count];
    for _ in 0..count {
        let n = index.load(SeqCst) % count;
        if tried[n] {
            break;
        }
        tried[n] = true;
        match probe() {
            Ok(ms) => return Ok(ms),
            Err(e) => errors.push(e),
        }
        let selected = index.load(SeqCst) % count;
        tried[selected] = true;
        let Some(next) = (1..=count)
            .map(|i| (selected + i) % count)
            .find(|&i| !tried[i])
        else {
            break;
        };
        index.store(next, SeqCst);
    }
    errors.dedup();
    Err(errors.join(" / "))
}
#[test]
fn failed_https_moves_to_next_address() {
    let index = AtomicUsize::new(0);
    let result = retry(3, &index, || match index.load(SeqCst) {
        0 => {
            index.store(1, SeqCst);
            Err("certificate".into())
        }
        2 => Ok(123),
        _ => panic!(),
    });
    assert_eq!(result, Ok(123));
    assert_eq!(index.load(SeqCst), 2);
}
#[cfg(test)]
fn client_hello(host: &str) -> Vec<u8> {
    let mut list = vec![0, 0];
    list.push(0);
    list.extend((host.len() as u16).to_be_bytes());
    list.extend(host.as_bytes());
    let list_len = (list.len() - 2) as u16;
    list[..2].copy_from_slice(&list_len.to_be_bytes());
    let mut ext = vec![0, 0];
    ext.extend((list.len() as u16).to_be_bytes());
    ext.extend(list);
    let mut body = vec![3, 3];
    body.extend([0; 32]);
    body.push(0);
    body.extend([0, 2, 0x13, 0x01]);
    body.extend([1, 0]);
    body.extend((ext.len() as u16).to_be_bytes());
    body.extend(ext);
    let mut msg = vec![1];
    msg.extend(&u32::try_from(body.len()).unwrap().to_be_bytes()[1..]);
    msg.extend(body);
    msg
}
#[test]
fn records_preserve_handshake() {
    let host = "github.com";
    let msg = client_hello(host);
    let data = hello(&msg, host).unwrap();
    let n = u16::from_be_bytes([data[3], data[4]]) as usize;
    assert_eq!([&data[5..5 + n], &data[10 + n..]].concat(), msg);
    assert!(hello(&msg, "another.example").is_err());
}
#[test]
fn community_preserves_entire_record() {
    let data = client_hello(COMMUNITY);
    let mut header = [22, 3, 3, 0, 0];
    header[3..].copy_from_slice(&(data.len() as u16).to_be_bytes());
    assert_eq!(
        first_record(header, &data, COMMUNITY).unwrap(),
        [header.as_slice(), &data].concat()
    );
}
#[test]
fn distinguishes_alert_from_eof() {
    assert!(response(&mut &[21u8, 3, 3, 0, 2, 2, 40][..])
        .unwrap_err()
        .to_string()
        .contains("Alert 40"));
    assert_eq!(
        response(&mut &[22u8, 3][..]).unwrap_err().kind(),
        io::ErrorKind::UnexpectedEof
    );
}
