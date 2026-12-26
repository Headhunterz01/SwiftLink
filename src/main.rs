#![windows_subsystem = "windows"]
mod community;
mod hosts;
mod http;
mod net;
mod prefs;
mod relay;
mod wire;
use std::{
    mem::zeroed,
    path::PathBuf,
    ptr::{null, null_mut},
    sync::Mutex,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{
        LibraryLoader::GetModuleHandleW, SystemInformation::GetSystemDirectoryW,
        Threading::CreateMutexW,
    },
    UI::{HiDpi::SetProcessDpiAwarenessContext, Shell::*, WindowsAndMessaging::*},
};
fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
fn system() -> PathBuf {
    let mut b = [0; 512];
    let n = unsafe { GetSystemDirectoryW(b.as_mut_ptr(), 512) };
    PathBuf::from(String::from_utf16_lossy(&b[..n as usize]))
}
fn path() -> PathBuf {
    system().join("drivers/etc/hosts")
}
static APPLYING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static RESULT: Mutex<Option<(net::Rules, String)>> = Mutex::new(None);
unsafe fn label(h: HWND, id: i32, s: &str) {
    SetWindowTextW(GetDlgItem(h, id), w(s).as_ptr());
}
unsafe fn alert(h: HWND, s: &str) {
    MessageBoxW(h, w(s).as_ptr(), w("SwiftLink").as_ptr(), MB_ICONWARNING);
}
unsafe fn tray(h: HWND, op: u32) -> bool {
    let mut d: NOTIFYICONDATAW = zeroed();
    d.cbSize = size_of_val(&d) as _;
    d.hWnd = h;
    d.uID = 1;
    d.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    d.uCallbackMessage = WM_APP + 2;
    d.hIcon = LoadIconW(GetModuleHandleW(null()),101usize as _);
    let tip = w("SwiftLink");
    d.szTip[..tip.len()].copy_from_slice(&tip);
    Shell_NotifyIconW(op, &d) != 0
}
unsafe fn state(h: HWND, busy: bool) {
    let on = hosts::active(&path()).unwrap_or(false);
    for i in 1..=6 {
        EnableWindow(
            GetDlgItem(h, i),
            (!busy && if i == 6 { on } else { !on }) as _,
        );
    }
    label(
        h,
        7,
        if busy {
            "正在检测 HTTPS 连接…"
        } else if on {
            "加速中 · 自动复检与故障恢复，停止后恢复解析。"
        } else {
            "启动会修改 hosts，需要管理员权限。关闭窗口时恢复。"
        },
    );
}
#[link(name = "user32")]
extern "system" {
    fn EnableWindow(h: HWND, on: i32) -> i32;
}
unsafe fn run(h: HWND, id: usize) {
    let mut mask = 0;
    for i in 0..3 {
        if SendMessageW(GetDlgItem(h, i + 1), BM_GETCHECK, 0, 0) == 1 {
            mask |= 1 << i
        }
    }
    if mask == 0 && id != 6 {
        return alert(h, "请先选择服务");
    }
    if id != 4 && IsUserAnAdmin() == 0 {
        let exe = std::env::current_exe().unwrap();
        if ShellExecuteW(
            h,
            w("runas").as_ptr(),
            w(&exe.to_string_lossy()).as_ptr(),
            w(&format!("--admin {id} {mask}")).as_ptr(),
            null(),
            SW_SHOW,
        ) as usize
            > 32
        {
            DestroyWindow(h);
        } else {
            alert(h, "没有获得管理员权限，配置未修改。")
        }
        return;
    }
    if id == 6 {
        net::cancel();
        match hosts::change(&path(), &vec![]) {
            Ok(_) => {
                relay::stop();
                label(h, 8, "已移除 SwiftLink 规则。")
            }
            Err(e) => alert(h, &e.to_string()),
        }
        state(h, false);
        return;
    }
    if id == 5 && mask & 2 != 0 {
        let choice=MessageBoxW(h,w("启用 Steam 社区 HTTPS 反代？\n\n仅为 steamcommunity.com 创建有效期 1 天的非 CA 证书，约 22 小时后自动申请续期，添加到当前用户受信任的根证书存储。停止时尝试移除。\n\n本机可解密登录信息和 Cookie，请求转发至 steamstore-a.akamaihd.net 或 steambroadcast.akamaized.net，按入口域名校验证书。\n\n是：启用反代。否：使用原有透传。取消：不启动。").as_ptr(),w("SwiftLink · 社区反代").as_ptr(),MB_YESNOCANCEL|MB_ICONWARNING|MB_DEFBUTTON2);
        if choice == IDCANCEL {
            return;
        }
        if choice == IDYES {
            mask |= 8;
        }
    }
    APPLYING.store(id == 5, std::sync::atomic::Ordering::SeqCst);
    state(h, true);
    label(h, 8, "正在检测节点与本地 TLS 转发…");
    let win = h as usize;
    std::thread::spawn(move || {
        let result = net::scan(mask, id == 5);
        *RESULT.lock().unwrap() = Some(result);
        PostMessageW(win as HWND, WM_APP + 1, id, 0);
    });
}
unsafe extern "system" fn proc(h: HWND, m: u32, a: usize, b: isize) -> isize {
    match m {
        WM_COMMAND if (4..=6).contains(&a) => run(h, a),
        x if x == WM_APP + 1 => {
            let Some((rules, mut log)) = RESULT.lock().unwrap().take() else {
                return 0;
            };
            if rules.is_empty() && a == 5 {
                log += "\r\n没有需要写入 hosts 的地址。"
            } else if a == 5 {
                match hosts::change(&path(), &rules) {
                    Ok(n) => {
                        if n > 0 {
                            net::watch(rules.clone(), h as usize);
                        }
                        log += &format!("\r\n已写入 {n} 条，跳过 {} 条已有映射。", rules.len() - n)
                    }
                    Err(e) => {
                        relay::stop();
                        alert(h, &format!("写入失败 {e}"))
                    }
                }
            }
            if a == 5
                && !std::fs::read(path())
                    .map(|b| String::from_utf8_lossy(&b).into_owned())
                    .unwrap_or_default()
                    .contains("127.0.0.21 steamcommunity.com # SwiftLink-26CE-v1")
            {
                community::stop();
            }
            if !hosts::active(&path()).unwrap_or(false) {
                relay::stop();
            }
            APPLYING.store(false, std::sync::atomic::Ordering::SeqCst);
            label(h, 8, &log);
            state(h, false)
        }
        WM_SIZE if a == SIZE_MINIMIZED as usize => {
            if tray(h, NIM_ADD) {
                ShowWindow(h, SW_HIDE);
            }
        }
        x if x == WM_APP + 2 => {
            if matches!(b as u32, WM_LBUTTONUP | WM_RBUTTONUP) {
                tray(h, NIM_DELETE);
                ShowWindow(h, SW_RESTORE);
                SetForegroundWindow(h);
            }
        }
        x if x == WM_APP + 3 => label(h, 7, "已切换失效地址。停止加速可恢复系统解析。"),
        WM_POWERBROADCAST if a == 18 || a == 7 => {
            net::wake();
            return 1;
        }
        x if x == WM_APP + 4 => label(h, 7, "证书续期失败，30 分钟后重试。"),
        x if x == WM_APP + 5 => label(h, 7, "网络变化，正在复检地址…"),
        x if x == WM_APP + 6 => label(h, 7, "后台复检完成，继续监测连接。"),
        WM_CLOSE => {
            if APPLYING.load(std::sync::atomic::Ordering::SeqCst) {
                alert(h, "正在启用加速，请等检测完成再退出，以便清理临时证书。");
                return 0;
            }
            net::cancel();
            if IsUserAnAdmin() != 0 && hosts::active(&path()).unwrap_or(true) {
                if let Err(e) = hosts::change(&path(), &vec![]) {
                    if MessageBoxW(
                        h,
                        w(&format!("恢复失败 {e}。仍然退出？")).as_ptr(),
                        w("SwiftLink").as_ptr(),
                        MB_YESNO,
                    ) != IDYES
                    {
                        return 0;
                    }
                }
            }
            community::stop();
            DestroyWindow(h);
        }
        WM_DESTROY => {
            tray(h, NIM_DELETE);
            PostQuitMessage(0);
        }
        _ => return DefWindowProcW(h, m, a, b),
    }
    0
}
fn main() {
    unsafe {
        let args: Vec<_> = std::env::args().collect();
        let elevated = IsUserAnAdmin() != 0;
        if args.get(1).is_some_and(|v| v == "--admin") && !elevated {
            return;
        }
        let key = if elevated {
            "Local\\SwiftLink26Admin"
        } else {
            "Local\\SwiftLink26User"
        };
        let lock = CreateMutexW(null(), 0, w(key).as_ptr());
        if lock.is_null() || GetLastError() == ERROR_ALREADY_EXISTS {
            alert(null_mut(), "程序已运行，请查看任务栏或系统托盘。");
            return;
        }
        if elevated {
            community::cleanup();
        }
        if elevated && hosts::active(&path()).unwrap_or(false) {
            if let Err(e) = hosts::change(&path(), &vec![]) {
                alert(null_mut(), &format!("无法清理上次的 SwiftLink 规则 {e}"));
                return;
            }
        }
        SetProcessDpiAwarenessContext(-2isize as _);
        let scale = |v: i32| v * windows_sys::Win32::UI::HiDpi::GetDpiForSystem() as i32 / 96;
        let inst = GetModuleHandleW(null());
        let class = w("SwiftLink26");
        let mut wc: WNDCLASSW = zeroed();
        wc.hInstance = inst;
        wc.hIcon = LoadIconW(inst, 101usize as _);
        wc.lpszClassName = class.as_ptr();
        wc.lpfnWndProc = Some(proc);
        wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        wc.hbrBackground = (COLOR_BTNFACE + 1) as _;
        RegisterClassW(&wc);
        let style = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
        let mut r = RECT {
            left: 0,
            top: 0,
            right: scale(544),
            bottom: scale(442),
        };
        AdjustWindowRect(&mut r, style, 0);
        let h = CreateWindowExW(
            0,
            class.as_ptr(),
            w("SwiftLink").as_ptr(),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            r.right - r.left,
            r.bottom - r.top,
            null_mut(),
            null_mut(),
            inst,
            null(),
        );
        if h.is_null() {
            return;
        }
        let font = |px, weight| {
            CreateFontW(
                -scale(px),
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                1,
                0,
                0,
                5,
                0,
                w("Microsoft YaHei UI").as_ptr(),
            )
        };
        let body = font(15, 400);
        let title = font(23, 700);
        let control = |id: usize, c: &str, t: &str, x, y, width, height, flags| {
            let child = CreateWindowExW(
                0,
                w(c).as_ptr(),
                w(t).as_ptr(),
                WS_VISIBLE | WS_CHILD | flags,
                scale(x),
                scale(y),
                scale(width),
                scale(height),
                h,
                id as _,
                inst,
                null(),
            );
            SendMessageW(
                child,
                WM_SETFONT,
                if id == 9 { title } else { body } as usize,
                1,
            );
            child
        };
        control(9, "STATIC", "SwiftLink", 22, 14, 240, 36, 0);
        control(10, "STATIC", "最小化到托盘", 407, 22, 116, 24, 2);
        let mask = args
            .get(3)
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(3);
        for (i, t) in ["GitHub", "Steam 社区及商店", "OneDrive 网页"]
            .iter()
            .enumerate()
        {
            let btn = control(
                i + 1,
                "BUTTON",
                t,
                [22, 158, 370][i],
                59,
                [126, 200, 155][i],
                28,
                WS_TABSTOP | BS_AUTOCHECKBOX as u32,
            );
            SendMessageW(btn, BM_SETCHECK, (mask >> i) & 1, 0);
        }
        control(8,"EDIT","选择服务后点击「检测连接」查看地址和响应时间。\r\n\r\nSteam 社区可选 HTTPS 反代，启用时需信任临时证书。\r\n使用本机网络直连，检测时不会修改 hosts。\r\n启动加速时会重新检测，保留已有的 hosts 映射。",22,101,500,235,WS_BORDER|WS_VSCROLL|ES_MULTILINE as u32|ES_READONLY as u32|WS_TABSTOP);
        for (i, t) in ["检测连接", "启动加速", "停止加速"].iter().enumerate() {
            control(
                4 + i,
                "BUTTON",
                t,
                22 + 171 * i as i32,
                352,
                158,
                40,
                WS_TABSTOP,
            );
        }
        control(7, "STATIC", "", 22, 405, 510, 26, 0);
        state(h, false);
        ShowWindow(h, SW_SHOW);
        if args.get(1).is_some_and(|v| v == "--admin") {
            if let Some(id @ (5 | 6)) = args.get(2).and_then(|v| v.parse().ok()) {
                run(h, id)
            }
        }
        let mut msg = zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if IsDialogMessageW(h, &msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}
#[test]
#[ignore]
fn online() {
    let (r, l) = net::scan(7, false);
    println!("{l}");
    assert!(!r.is_empty());
}
