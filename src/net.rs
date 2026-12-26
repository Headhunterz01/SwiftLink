use std::{
    net::{Ipv4Addr, ToSocketAddrs},
    thread,
};
pub const SITES: [(&str, usize); 37] = [
    ("github.com", 0),
    ("api.github.com", 0),
    ("raw.githubusercontent.com", 0),
    ("github.githubassets.com", 0),
    ("release-assets.githubusercontent.com", 0),
    ("steamcommunity.com", 1),
    ("store.steampowered.com", 1),
    ("onedrive.live.com", 2),
    ("1drv.ms", 2),
    ("gist.github.com", 0),
    ("gist.githubusercontent.com", 0),
    ("avatars.githubusercontent.com", 0),
    ("user-images.githubusercontent.com", 0),
    ("private-user-images.githubusercontent.com", 0),
    ("objects.githubusercontent.com", 0),
    ("codeload.github.com", 0),
    ("media.githubusercontent.com", 0),
    ("github-cloud.s3.amazonaws.com", 0),
    ("ghcr.io", 0),
    ("pkg-containers.githubusercontent.com", 0),
    ("npm.pkg.github.com", 0),
    ("community.steamstatic.com", 1),
    ("store.steamstatic.com", 1),
    ("shared.steamstatic.com", 1),
    ("avatars.steamstatic.com", 1),
    ("community.akamai.steamstatic.com", 1),
    ("store.akamai.steamstatic.com", 1),
    ("shared.akamai.steamstatic.com", 1),
    ("avatars.akamai.steamstatic.com", 1),
    ("community.fastly.steamstatic.com", 1),
    ("store.fastly.steamstatic.com", 1),
    ("shared.fastly.steamstatic.com", 1),
    ("avatars.fastly.steamstatic.com", 1),
    ("images.steamusercontent.com", 1),
    ("images.akamai.steamusercontent.com", 1),
    ("api.onedrive.com", 2),
    ("public.dm.files.1drv.com", 2),
];
pub type Rules = Vec<(&'static str, Ipv4Addr)>;
use std::sync::Mutex;
pub fn valid(ip: &Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !ip.is_private()
        && !ip.is_loopback()
        && !ip.is_link_local()
        && !ip.is_documentation()
        && a > 0
        && a < 224
        && !matches!(
            (a, b, c),
            (100, 64..=127, _) | (198, 18..=19, _) | (192, 0, 0)
        )
}
fn candidates(host: &str) -> Vec<Ipv4Addr> {
    let mut ips = Vec::new();
    let mut add = |ip| {
        if valid(&ip) && !ips.contains(&ip) {
            ips.push(ip)
        }
    };
    for addr in (host, 443).to_socket_addrs().into_iter().flatten().take(8) {
        if let std::net::IpAddr::V4(ip) = addr.ip() {
            add(ip)
        }
    }
    ips
}
fn direct(host: &'static str, ips: &[Ipv4Addr]) -> Result<(u128, Ipv4Addr), String> {
    let mut best = None;
    let mut errors = vec![];
    let jobs: Vec<_> = ips
        .iter()
        .copied()
        .map(|ip| thread::spawn(move || (ip, probe(host, Some(ip)))))
        .collect();
    for j in jobs {
        if let Ok((ip, result)) = j.join() {
            match result {
                Ok(ms) => {
                    let score = rank(host, ip, Some(ms));
                    if best.is_none_or(|(_, previous)| score < rating(host, previous)) {
                        best = Some((ms, ip))
                    }
                }
                Err(e) => {
                    rank(host, ip, None);
                    errors.push(format!("{ip} {e}"))
                }
            }
        }
    }
    best.ok_or_else(|| errors.join(" / "))
}
use crate::http::head as sample;
pub fn probe(host: &str, ip: Option<Ipv4Addr>) -> Result<u128, String> {
    let (code, ms) = sample(host, ip)?;
    if code.starts_with(['2', '3'])
        || code == "404"
            && matches!(
                host,
                "release-assets.githubusercontent.com" | "github.githubassets.com"
            )
    {
        Ok(ms)
    } else {
        Err(format!("HTTP {code}"))
    }
}
use std::{
    collections::HashMap,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
static WAKE: AtomicBool = AtomicBool::new(false);
pub fn wake() {
    WAKE.store(true, Ordering::SeqCst);
    crate::relay::reset()
}
fn route() -> Option<std::net::IpAddr> {
    let sock = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("1.1.1.1:443").ok()?;
    Some(sock.local_addr().ok()?.ip())
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn saved(h: &str) -> Option<Ipv4Addr> {
    let data = crate::prefs::get(h);
    let value = std::str::from_utf8(&data).ok()?;
    let mut parts = value.split_whitespace();
    if now().checked_sub(parts.next()?.parse().ok()?)? > 1800
        || parts.next()? != route()?.to_string()
    {
        return None;
    }
    parts.next()?.parse().ok().filter(valid)
}
fn remember(h: &str, ip: Ipv4Addr) {
    if valid(&ip) {
        if let Some(addr) = route() {
            crate::prefs::set(h, format!("{} {addr} {ip}", now()).as_bytes());
        }
    }
}
type History = HashMap<(String, Ipv4Addr), (u128, u8)>;
static HISTORY: std::sync::LazyLock<Mutex<History>> = std::sync::LazyLock::new(Default::default);
fn rating(h: &str, ip: Ipv4Addr) -> u128 {
    HISTORY
        .lock()
        .unwrap()
        .get(&(h.to_owned(), ip))
        .map_or(u128::MAX, |(avg, f)| avg + u128::from(*f) * 250)
}
fn rank(h: &str, ip: Ipv4Addr, ms: Option<u128>) -> u128 {
    let mut map = HISTORY.lock().unwrap();
    let (avg, fail) = map.entry((h.into(), ip)).or_insert((ms.unwrap_or(500), 0));
    if let Some(t) = ms {
        *avg = (*avg * 2 + t) / 3;
        *fail = fail.saturating_sub(1)
    } else {
        *fail = fail.saturating_add(2)
    }
    *avg + u128::from(*fail) * 250
}
pub fn scan(mask: u8, apply: bool) -> (Rules, String) {
    let mut rules = vec![];
    let mut log = String::new();
    let jobs: Vec<_> = SITES
        .into_iter()
        .filter(|(_, i)| mask & (1 << i) != 0)
        .map(|(host, group)| {
            thread::spawn(move || {
                if apply && host != "steamcommunity.com" && host != "store.steampowered.com" {
                    if let Some(ip) = saved(host) {
                        if probe(host, Some(ip)).is_ok() {
                            return (host, Some(ip), format!("缓存已验证  {ip}"));
                        }
                    }
                }
                if resource(host) {
                    let key = format!("default-{host}");
                    let stamp = String::from_utf8(crate::prefs::get(&key)).unwrap_or_default();
                    if apply
                        && route().is_some_and(|addr| {
                            stamp.split_once(' ').is_some_and(|(t, a)| {
                                a == addr.to_string()
                                    && t.parse::<u64>()
                                        .ok()
                                        .and_then(|v| now().checked_sub(v))
                                        .is_some_and(|age| age < 600)
                            })
                        })
                        && healthy_default(host)
                    {
                        return (host, None, "系统解析已复验".into());
                    }
                    let (ip, msg) = optimize(host);
                    if ip.is_none() && msg.starts_with("保留系统解析") {
                        if let Some(addr) = route() {
                            crate::prefs::set(&key, format!("{} {addr}", now()).as_bytes());
                        }
                    } else {
                        crate::prefs::set(&key, &[]);
                    }
                    return (host, ip, msg);
                }
                if host == "steamcommunity.com" && (!apply || mask & 8 != 0) {
                    let (ip, msg) = crate::community::run(apply);
                    return (host, ip, msg);
                }
                let relay = crate::relay::address(host);
                let mut ips = crate::relay::resolve(host);
                for ip in candidates(host) {
                    if !ips.contains(&ip) {
                        ips.push(ip)
                    }
                }
                ips.truncate(6);
                if ips.is_empty() {
                    return (host, None, "无可用 IPv4".to_string());
                }
                let mut why = String::new();
                if let Some(addr) = relay.filter(|_| group == 1) {
                    match crate::relay::start(host, addr, apply, ips.clone()) {
                        Ok(ms) => return (host, Some(addr), format!("本地透传    {ms} ms")),
                        Err(e) => why = format!("透传 {e}；"),
                    }
                }
                match direct(host, &ips) {
                    Ok((ms, ip)) => (host, Some(ip), format!("{ip}    {ms} ms")),
                    Err(e) => {
                        if let Some(addr) = relay.filter(|_| group == 0) {
                            match crate::relay::start(host, addr, apply, ips) {
                                Ok(ms) => {
                                    return (host, Some(addr), format!("本地透传    {ms} ms"))
                                }
                                Err(error) => why = format!("透传 {error}；"),
                            }
                        }
                        (host, None, format!("{why}直连 {e}"))
                    }
                }
            })
        })
        .collect();
    for job in jobs {
        if let Ok((host, ip, msg)) = job.join() {
            if let Some(ip) = ip {
                remember(host, ip);
                rules.push((host, ip))
            }
            log += &format!("{host}    {msg}\r\n")
        }
    }
    (rules, log)
}

fn resource(h: &str) -> bool {
    SITES[9..].iter().any(|x| x.0 == h)
}
fn faster(base: u128, ms: u128) -> bool {
    ms + 40 <= base && ms * 5 <= base * 4
}
fn optimize(h: &'static str) -> (Option<Ipv4Addr>, String) {
    let initial = sample(h, None);
    let mut ips = crate::relay::resolve(h);
    ips.truncate(3);
    let results: Vec<_> = ips
        .into_iter()
        .map(|ip| thread::spawn(move || (ip, sample(h, Some(ip)))))
        .collect();
    let mut best = None;
    for job in results {
        if let Ok((ip, Ok((code, ms)))) = job.join() {
            let comparable = match &initial {
                Ok((status, base)) => {
                    status == &code
                        && faster(*base, ms)
                        && (code.starts_with(['2', '3'])
                            || matches!(code.as_str(), "403" | "404" | "401"))
                }
                Err(_) => code.starts_with(['2', '3']),
            };
            if comparable && best.is_none_or(|(t, _)| ms < t) {
                best = Some((ms, ip))
            }
        }
    }
    if let Some((_, ip)) = best {
        if let Ok((code, t)) = sample(h, Some(ip)) {
            match (initial.as_ref(), sample(h, None)) {
                (Ok((status, _)), Ok((c, b))) if *status == code && c == code && faster(b, t) => {
                    return (Some(ip), format!("{ip}   {b} → {t} ms (HTTP {code})"))
                }
                (Err(_), Err(_)) if code.starts_with(['2', '3']) => {
                    return (Some(ip), format!("{ip}   {t} ms"))
                }
                _ => (),
            }
        }
    }
    (
        None,
        match initial {
            Ok((c, t)) => format!("保留系统解析   {t} ms (HTTP {c})"),
            Err(e) => format!("未更改 · {e}"),
        },
    )
}
#[test]
fn threshold() {
    assert!(!faster(100, 70));
    assert!(!faster(1000, 850));
    assert!(faster(300, 210));
}

static GENERATION: Mutex<u64> = Mutex::new(0);
pub fn cancel() {
    *GENERATION.lock().unwrap() += 1;
}
fn healthy_default(h: &str) -> bool {
    sample(h, None).is_ok_and(|(c, _)| {
        c.starts_with(['2', '3']) || matches!(c.as_str(), "401" | "403" | "404")
    })
}
fn healthy(h: &str, ip: Ipv4Addr) -> bool {
    if resource(h) {
        sample(h, Some(ip)).is_ok_and(|(c, _)| {
            c.starts_with(['2', '3']) || matches!(c.as_str(), "401" | "403" | "404")
        })
    } else {
        probe(h, Some(ip)).is_ok()
    }
}
fn installed(rules: &Rules, bytes: &[u8]) -> Rules {
    let text = String::from_utf8_lossy(bytes);
    rules
        .iter()
        .copied()
        .filter(|(h, ip)| {
            text.lines()
                .any(|l| l == format!("{ip} {h} # SwiftLink-26CE-v1"))
        })
        .collect()
}
pub fn watch(mut rules: Rules, window: usize) {
    cancel();
    let session = *GENERATION.lock().unwrap();
    thread::spawn(move || {
        let path = crate::path();
        let mut current = route();
        let mut interval = 45;
        let post = |id| unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                window as _,
                windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + id,
                0,
                0,
            );
        };
        loop {
            let start = SystemTime::now();
            let mut changed = false;
            loop {
                thread::sleep(Duration::from_secs(5));
                if *GENERATION.lock().unwrap() != session {
                    return;
                }
                let next = route();
                if WAKE.swap(false, Ordering::SeqCst) || current != next {
                    current = next;
                    changed = true;
                    crate::relay::reset();
                    post(5);
                    break;
                }
                if start.elapsed().unwrap_or_default().as_secs() >= interval {
                    break;
                }
            }
            let mut failed = false;
            if crate::community::renew().is_err() {
                post(4);
            }

            if *GENERATION.lock().unwrap() != session {
                return;
            }
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            rules = installed(&rules, &bytes);
            if rules.is_empty() {
                return;
            }
            let mut updated = rules.clone();
            for (h, ip) in &mut updated {
                if *GENERATION.lock().unwrap() != session {
                    return;
                }
                if ip.is_loopback() || healthy(h, *ip) || healthy(h, *ip) {
                    continue;
                }
                failed = true;
                rank(h, *ip, None);
                let mut candidates = crate::relay::resolve(h);
                candidates.sort_by_key(|ip| rating(h, *ip));
                candidates.retain(|candidate| *candidate != *ip);
                if let Some(next) = candidates
                    .into_iter()
                    .take(5)
                    .find(|v| probe(h, Some(*v)).is_ok())
                {
                    remember(h, next);
                    *ip = next;
                }
            }
            interval = if failed || changed {
                30
            } else {
                (interval * 2).min(600)
            };
            if changed && updated == rules {
                post(6)
            }
            if updated != rules {
                let guard = GENERATION.lock().unwrap();
                if *guard != session {
                    return;
                }
                if std::fs::read(&path).ok().as_ref() != Some(&bytes) {
                    continue;
                }
                if crate::hosts::change(&path, &updated).is_ok() {
                    rules = updated;
                    unsafe {
                        windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                            window as _,
                            windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 3,
                            0,
                            0,
                        );
                    }
                }
            }
        }
    });
}
#[test]
fn respects_external_edits() {
    let ip = Ipv4Addr::new(1, 2, 3, 4);
    let r = vec![("github.com", ip)];
    assert!(installed(&r, b"1.2.3.4 github.com\n").is_empty());
    assert!(installed(&r, b"1.2.3.5 github.com # SwiftLink-26CE-v1\n").is_empty());
    assert_eq!(
        installed(&r, b"1.2.3.4 github.com # SwiftLink-26CE-v1\r\n"),
        r
    );
}

#[test]
fn unstable_node_is_penalized() {
    let ip = Ipv4Addr::new(8, 8, 8, 8);
    let old = rank("test", ip, Some(100));
    assert!(rank("test", ip, None) > old);
    assert!(rank("test", ip, Some(60)) > old);
}
