//! `veneer-probe dwm`: can one process set DWM window attributes on another process's window?
//! The parent spawns itself as `host-window` (a plain captioned window), then calls
//! `DwmSetWindowAttribute` across the process boundary and reads each value back.

use std::ffi::c_void;
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWINDOWATTRIBUTE, DwmGetWindowAttribute, DwmSetWindowAttribute,
};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::Win32::UI::WindowsAndMessaging::{
    CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    MSG, PostMessageW, PostQuitMessage, RegisterClassW, SW_SHOW, SetTimer, ShowWindow,
    TranslateMessage, WM_CLOSE, WM_DESTROY, WM_TIMER, WNDCLASSW, WS_OVERLAPPEDWINDOW,
};
use windows::core::w;

use super::Out;

const HOST_LIFETIME_MS: u32 = 30_000;

/// Whether this process runs with an elevated token.
fn elevated() -> Option<bool> {
    unsafe {
        let mut token = Default::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).ok()?;
        let mut info = TOKEN_ELEVATION::default();
        let mut len = 0u32;
        GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut info as *mut _ as *mut c_void),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        )
        .ok()?;
        Some(info.TokenIsElevated != 0)
    }
}

unsafe extern "system" fn host_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_TIMER => {
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

/// Child mode: shows a window, prints `<hwnd>` and `<elevated>` on stdout, exits after 30 s
/// or on WM_CLOSE.
pub fn host_window() {
    unsafe {
        let instance = GetModuleHandleW(None).unwrap_or_default();
        let class = w!("VeneerProbeHost");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(host_proc),
            hInstance: instance.into(),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassW(&wc);
        let hwnd = match CreateWindowExW(
            Default::default(),
            class,
            w!("Veneer probe host"),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            480,
            320,
            None,
            None,
            Some(instance.into()),
            None,
        ) {
            Ok(h) => h,
            Err(e) => {
                eprintln!("CreateWindowExW failed: {e}");
                std::process::exit(1);
            }
        };
        let _ = ShowWindow(hwnd, SW_SHOW);
        SetTimer(Some(hwnd), 1, HOST_LIFETIME_MS, None);
        println!("{}", hwnd.0 as usize);
        println!(
            "{}",
            elevated().map_or("unknown", |e| if e { "1" } else { "0" })
        );
        use std::io::Write;
        let _ = std::io::stdout().flush();
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn hex(hr: windows::core::HRESULT) -> String {
    format!("0x{:08X}", hr.0 as u32)
}

/// Sets a 4-byte attribute, returns the HRESULT.
fn set(hwnd: HWND, attr: u32, value: u32) -> windows::core::HRESULT {
    unsafe {
        match DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(attr as i32),
            &value as *const u32 as *const c_void,
            4,
        ) {
            Ok(()) => windows::core::HRESULT(0),
            Err(e) => e.code(),
        }
    }
}

/// Reads a 4-byte attribute; the value is `None` when Windows refuses.
fn get(hwnd: HWND, attr: u32) -> (windows::core::HRESULT, Option<u32>) {
    unsafe {
        let mut value = 0u32;
        match DwmGetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(attr as i32),
            &mut value as *mut u32 as *mut c_void,
            4,
        ) {
            Ok(()) => (windows::core::HRESULT(0), Some(value)),
            Err(e) => (e.code(), None),
        }
    }
}

pub fn run(out: &mut Out) {
    out.line("veneer-probe dwm: cross-process DwmSetWindowAttribute on a host window.");
    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            out.line(&format!("cannot find own exe: {e}"));
            return;
        }
    };
    let mut child = match Command::new(exe)
        .arg("host-window")
        .stdout(Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            out.line(&format!("cannot spawn host-window: {e}"));
            return;
        }
    };
    let mut lines = BufReader::new(child.stdout.take().expect("piped")).lines();
    let hwnd_num: Option<usize> = lines
        .next()
        .and_then(|l| l.ok())
        .and_then(|l| l.trim().parse().ok());
    let child_elevated = lines.next().and_then(|l| l.ok()).unwrap_or_default();
    let Some(hwnd_num) = hwnd_num else {
        out.line("host-window did not print an HWND");
        let _ = child.kill();
        return;
    };
    let hwnd = HWND(hwnd_num as *mut c_void);
    out.line(&format!("child pid {} hwnd {hwnd_num}", child.id()));
    out.line(&format!(
        "parent elevated: {}",
        elevated().map_or("unknown".to_string(), |e| e.to_string())
    ));
    out.line(&format!("child elevated: {}", child_elevated.trim()));
    sleep(Duration::from_millis(500));

    // (name, attribute, value to set, value to reset to)
    let attrs: [(&str, u32, u32, u32); 6] = [
        ("DWMWA_WINDOW_CORNER_PREFERENCE", 33, 2, 0),
        ("DWMWA_BORDER_COLOR", 34, 0x00FF_00FF, 0xFFFF_FFFF),
        ("DWMWA_CAPTION_COLOR", 35, 0x0040_2000, 0xFFFF_FFFF),
        ("DWMWA_TEXT_COLOR", 36, 0x00FF_FFFF, 0xFFFF_FFFF),
        ("DWMWA_SYSTEMBACKDROP_TYPE", 38, 3, 0),
        ("DWMWA_USE_IMMERSIVE_DARK_MODE", 20, 1, 0),
    ];
    out.line("");
    out.line("attribute | set value | set | get (HRESULT, value) | reset value | reset");
    for (name, attr, value, default) in attrs {
        let s = set(hwnd, attr, value);
        let (gh, gv) = get(hwnd, attr);
        let r = set(hwnd, attr, default);
        out.line(&format!(
            "{name}({attr}) | 0x{value:08X} | {} | {} {} | 0x{default:08X} | {}",
            hex(s),
            hex(gh),
            gv.map_or("not readable".to_string(), |v| format!("0x{v:08X}")),
            hex(r),
        ));
    }

    unsafe {
        let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                out.line(&format!("\nchild exited: {status}"));
                break;
            }
            Ok(None) if start.elapsed() < Duration::from_secs(2) => {
                sleep(Duration::from_millis(100))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                out.line("\nchild killed after 2 s");
                break;
            }
        }
    }
}
