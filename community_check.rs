use std::{io, os::windows::process::CommandExt, process::Command, thread};
#[link(name = "kernel32")]
extern "system" {
    fn GetSystemDirectoryW(buf: *mut u16, size: u32) -> u32;
}
fn check(server: &str) -> String {
    let mut b = [0u16; 1024];
    let n = unsafe { GetSystemDirectoryW(b.as_mut_ptr(), 1024) } as usize;
    if n == 0 || n >= b.len() {
        return "无法定位系统目录".into();
    }
    let curl = std::path::PathBuf::from(String::from_utf16_lossy(&b[..n])).join("curl.exe");
    let url = format!("https://{server}/");
    let r = Command::new(curl)
        .creation_flags(0x08000000)
        .args([
            "-q",
            "--noproxy",
            "*",
            "--silent",
            "--show-error",
            "--http1.1",
            "--connect-timeout",
            "6",
            "--max-time",
            "12",
            "--max-filesize",
            "2097152",
            "--compressed",
            "-H",
            "Host: steamcommunity.com",
            "-H",
            "Accept-Language: en-US",
            "-w",
            "\nSWIFTLINK_STATUS=%{http_code}  %{remote_ip}  %{time_total}s",
            &url,
        ])
        .output();
    let Ok(r) = r else {
        return "无法启动系统 curl".into();
    };
    if !r.status.success() {
        return format!(
            "失败 ({}) {}",
            r.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&r.stderr).trim()
        );
    }
    let html = String::from_utf8_lossy(&r.stdout);
    let Some((body, status)) = html.rsplit_once("\nSWIFTLINK_STATUS=") else {
        return "结果不完整".into();
    };
    let page = body.to_ascii_lowercase();
    let result = if status.starts_with("200 ")
        && page.contains("steamcommunity.com")
        && (page.contains("apphub")
            || page.contains("community_home")
            || page.contains("steam community :: home")
            || page.contains("communityhome"))
    {
        "匹配社区首页特征"
    } else {
        "未确认社区首页"
    };
    format!("HTTP {status}  {result}")
}
fn main() {
    println!("SwiftLink  ·  Steam 社区上游检测\n只请求公开首页，不携带账号信息，不跟随重定向，不修改配置。\n");
    let jobs: Vec<_> = [
        "steamcommunity.com",
        "steamstore-a.akamaihd.net",
        "steambroadcast.akamaized.net",
    ]
    .into_iter()
    .map(|server| thread::spawn(move || (server, check(server))))
    .collect();
    for job in jobs {
        if let Ok((s, r)) = job.join() {
            println!("{s}\n  {r}\n")
        }
    }
    println!("仅验证各连接域名的证书和首页特征，不代表登录可用。按回车退出。");
    let _ = io::stdin().read_line(&mut String::new());
}
