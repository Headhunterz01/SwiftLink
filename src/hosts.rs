use super::net::{Rules, SITES};
use std::{
    fs,
    io::{self, Write},
    os::windows::fs::OpenOptionsExt,
    path::Path,
};
const TAG: &str = " # SwiftLink-26CE-v1";
fn managed(line: &[u8]) -> bool {
    let Ok(s) = std::str::from_utf8(line) else {
        return false;
    };
    let Some(entry) = s.trim_end().strip_suffix(TAG) else {
        return false;
    };
    let Some((ip, h)) = entry.split_once(' ') else {
        return false;
    };
    ip.parse::<std::net::Ipv4Addr>().is_ok() && SITES.iter().any(|x| x.0 == h)
}
pub fn active(p: &Path) -> io::Result<bool> {
    Ok(fs::read(p)?.split(|b| *b == 10).any(managed))
}
#[link(name = "kernel32")]
extern "system" {
    fn ReplaceFileW(
        file: *const u16,
        new: *const u16,
        backup: *const u16,
        flags: u32,
        a: usize,
        b: usize,
    ) -> i32;
}
pub fn change(p: &Path, rules: &Rules) -> io::Result<usize> {
    let _lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(1 | 4)
        .open(p)?;
    let old = fs::read(p)?;
    if old.contains(&0) {
        return Err(io::Error::other("不支持此 hosts 编码"));
    }
    let mut out = Vec::new();
    for line in old.split_inclusive(|b| *b == 10) {
        if managed(line) {
            if out.ends_with(b"\r\n# SwiftLink-26CE-join\r\n") {
                out.truncate(out.len() - b"\r\n# SwiftLink-26CE-join\r\n".len())
            }
        } else {
            out.extend_from_slice(line)
        }
    }
    let mut n = 0;
    for (host, ip) in rules {
        if String::from_utf8_lossy(&out).lines().any(|l| {
            l.split('#')
                .next()
                .unwrap()
                .split_whitespace()
                .skip(1)
                .any(|h| h.trim_end_matches('.').eq_ignore_ascii_case(host))
        }) {
            continue;
        }
        if !out.is_empty() && !out.ends_with(b"\n") {
            out.extend_from_slice(b"\r\n# SwiftLink-26CE-join\r\n")
        }
        out.extend_from_slice(format!("{ip} {host}{TAG}\r\n").as_bytes());
        n += 1
    }
    if out != old {
        let tmp = p.with_extension(format!("swiftlink-{}", std::process::id()));
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        f.write_all(&out)?;
        f.sync_all()?;
        drop(f);
        let wide = |p: &Path| super::w(&p.to_string_lossy());
        drop(_lock);
        if fs::read(p)? != old {
            return Err(io::Error::other("hosts 已变化，请重试"));
        }
        if unsafe {
            ReplaceFileW(
                wide(p).as_ptr(),
                wide(&tmp).as_ptr(),
                std::ptr::null(),
                0,
                0,
                0,
            )
        } == 0
        {
            let e = io::Error::last_os_error();
            let _ = fs::remove_file(tmp);
            return Err(e);
        }
    }
    Ok(n)
}
#[test]
fn cycle() {
    let p = std::env::temp_dir().join(format!("swiftlink-{}.test", std::process::id()));
    let rules = vec![
        ("github.com", "1.1.1.1".parse().unwrap()),
        ("steamcommunity.com", "2.2.2.2".parse().unwrap()),
    ];
    for base in [
        b"# \xfe\r\n127.0.0.1 GITHUB.COM".as_slice(),
        b"# foo\n",
        b"",
    ] {
        fs::write(&p, base).unwrap();
        assert_eq!(
            change(&p, &rules).unwrap(),
            if base.contains(&254) { 1 } else { 2 }
        );
        assert!(active(&p).unwrap());
        change(&p, &vec![]).unwrap();
        assert_eq!(fs::read(&p).unwrap(), base);
    }
    change(&p, &rules).unwrap();
    fs::OpenOptions::new()
        .append(true)
        .open(&p)
        .unwrap()
        .write_all(b"# later\n")
        .unwrap();
    change(&p, &vec![]).unwrap();
    assert_eq!(fs::read(&p).unwrap(), b"# later\n");
    fs::remove_file(p).unwrap()
}
