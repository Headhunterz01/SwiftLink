use reqwest::{redirect::Policy, Client};
use std::{
    net::Ipv4Addr,
    sync::LazyLock,
    time::{Duration, Instant},
};
use tokio::{runtime::Runtime, sync::Semaphore};
pub static RT: LazyLock<Runtime> = LazyLock::new(|| {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .worker_threads(2)
        .build()
        .unwrap()
});
static LIMIT: Semaphore = Semaphore::const_new(14);
fn client(host: &str, ip: Option<Ipv4Addr>, der: Option<&[u8]>) -> Result<Client, String> {
    let mut b = Client::builder()
        .no_proxy()
        .http1_only()
        .redirect(Policy::none())
        .user_agent("SwiftLink/2.5")
        .timeout(Duration::from_secs(12))
        .connect_timeout(Duration::from_secs(5));
    if let Some(addr) = ip {
        b = b.resolve(host, (addr, 443).into())
    }
    if let Some(bytes) = der {
        b = b
            .tls_built_in_root_certs(false)
            .add_root_certificate(reqwest::Certificate::from_der(bytes).map_err(|e| e.to_string())?)
    }
    b.build().map_err(|e| e.to_string())
}
pub fn head(host: &str, ip: Option<Ipv4Addr>) -> Result<(String, u128), String> {
    RT.block_on(async {
        let _slot = LIMIT.acquire().await.unwrap();
        let c = client(host, ip, None)?;
        let start = Instant::now();
        let r = c
            .head(format!("https://{host}/"))
            .timeout(Duration::from_secs(7))
            .send()
            .await
            .map_err(|e| {
                if e.is_timeout() {
                    "超时".to_string()
                } else {
                    let mut err: &dyn std::error::Error = &e;
                    while let Some(next) = err.source() {
                        err = next
                    }
                    err.to_string()
                }
            })?;
        Ok((r.status().as_u16().to_string(), start.elapsed().as_millis()))
    })
}
async fn get(c: &Client, url: &str, page: bool) -> Option<Vec<u8>> {
    let _slot = LIMIT.acquire().await.ok()?;
    let mut q = c.get(url);
    let limit = if page {
        q = q
            .header("Host", "steamcommunity.com")
            .header("Accept-Language", "en-US");
        2097152
    } else {
        q = q
            .header("accept", "application/dns-message")
            .timeout(Duration::from_secs(4));
        65535
    };
    let mut r = q.send().await.ok()?;
    if r.status().as_u16() != 200 {
        return None;
    }
    let mut v = vec![];
    while let Some(part) = r.chunk().await.ok()? {
        if v.len() + part.len() > limit {
            return None;
        }
        v.extend_from_slice(&part)
    }
    Some(v)
}
pub fn page(name: &str, local: Option<&[u8]>) -> Option<Vec<u8>> {
    RT.block_on(async {
        let c = client(name, local.map(|_| Ipv4Addr::new(127, 0, 0, 21)), local).ok()?;
        get(&c, &format!("https://{name}/"), true).await
    })
}
pub async fn doh(url: String) -> Option<(Vec<std::net::IpAddr>, u64)> {
    static DNS: LazyLock<Client> = LazyLock::new(|| client("", None, None).unwrap());
    let body = get(&DNS, &url, false).await?;
    if !body.starts_with(&[0x12, 0x34]) {
        return None;
    }
    crate::wire::parse_dns_wire_response(&body).ok()
}

#[test]
fn local_http_client() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    RT.block_on(async {
        let (cfg, der) = crate::community::identity().unwrap();
        let sock = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let port = sock.local_addr().unwrap().port();
        let accept = tokio_rustls::TlsAcceptor::from(std::sync::Arc::new(cfg));
        let server = tokio::spawn(async move {
            let (s, _) = sock.accept().await.unwrap();
            let mut tls = accept.accept(s).await.unwrap();
            let mut bytes = [0; 2048];
            let n = tls.read(&mut bytes).await.unwrap();
            assert!(String::from_utf8_lossy(&bytes[..n])
                .to_lowercase()
                .contains("host: steamcommunity.com"));
            tls.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nOK")
                .await
                .unwrap();
            // Windows can reset the socket after the client consumes Content-Length.
            if let Err(e) = tls.shutdown().await {
                assert_eq!(e.kind(), std::io::ErrorKind::ConnectionReset);
            }
        });
        let c = client("steamcommunity.com", Some(Ipv4Addr::LOCALHOST), Some(&der)).unwrap();
        let body = get(&c, &format!("https://steamcommunity.com:{port}/"), true).await;
        assert_eq!(body.unwrap(), b"OK");
        server.await.unwrap()
    })
}
