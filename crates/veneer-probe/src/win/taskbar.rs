//! `veneer-probe taskbar`: where the taskbar is now, then a guided search for the registry
//! value that moves or shrinks it. Read-only: the user changes things in Windows Settings.

use std::mem::size_of;

use veneer_win::diag;
use veneer_win::discovery::{self, Snapshot, is_noisy};
use windows::Win32::Foundation::{ERROR_SUCCESS, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MONITORINFOEXW, MonitorFromWindow,
};
use windows::Win32::System::Registry::{HKEY, KEY_READ, REG_OPTION_OPEN_LINK, RegOpenKeyExW};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetClassNameW, GetWindowRect};
use windows::core::{BOOL, HSTRING};
use windows_registry::{CURRENT_USER, Key, Type};

use super::{Out, try_ask};

/// HKCU subtrees that are snapshotted. All of `CurrentVersion`, not just `Explorer`: where
/// Settings keeps the new taskbar edge is unknown, and `CloudStore` (outside `Explorer`) is a
/// likely place. A run that finds nothing would cost another round trip to the user's PC.
const ROOTS: &[&str] = &[
    r"Software\Microsoft\Windows\CurrentVersion",
    r"Software\Microsoft\Windows\Shell",
    r"Control Panel\Desktop\WindowMetrics",
];

const MAX_VALUES: usize = 200_000;

const STEPS: &[&str] = &[
    "Open Settings > Personalization > Taskbar. Move the taskbar to the TOP edge, wait 3 seconds, press Enter.",
    "Now move it to the LEFT edge, wait 3 seconds, press Enter.",
    "Now back to the BOTTOM, wait 3 seconds, press Enter.",
    "Now turn on the smaller taskbar (if your Settings has it), wait 3 seconds, press Enter.",
    "Now turn it off again, wait 3 seconds, press Enter.",
];

pub fn run(out: &mut Out) {
    out.line(&format!(
        "veneer-probe {} taskbar",
        env!("CARGO_PKG_VERSION")
    ));
    current_state(out);
    guided(out);
}

fn current_state(out: &mut Out) {
    out.line("\n== Current state ==");
    for name in ["CurrentBuild", "UBR", "DisplayVersion"] {
        out.line(&format!("{name}: {}", diag::nt(name)));
    }
    out.line(&diag::taskbar_position());
    let state = veneer_win::shell::appbar_state();
    out.line(&format!(
        "ABM_GETSTATE: 0x{state:08X} (autohide: {}, always on top: {})",
        state & 1 != 0,
        state & 2 != 0
    ));

    out.line("\n== Taskbar windows ==");
    taskbar_windows(out);

    out.line("\n== Monitors (rect and work area) ==");
    let screens = diag::screens();
    if screens.is_empty() {
        out.line("no monitor reported");
    }
    for s in screens {
        out.line(&format!(
            "{}: rect {}, work area {}, effective DPI {:?}",
            s.device,
            show_rect(s.rect),
            show_rect(s.work),
            s.dpi
        ));
    }
}

fn show_rect(r: RECT) -> String {
    format!(
        "({}, {})-({}, {}) {}x{}",
        r.left,
        r.top,
        r.right,
        r.bottom,
        r.right - r.left,
        r.bottom - r.top
    )
}

unsafe extern "system" fn collect(hwnd: HWND, data: LPARAM) -> BOOL {
    // SAFETY: `data` is the `Vec<HWND>` passed by `taskbar_windows`, alive for the whole
    // enumeration.
    let list = unsafe { &mut *(data.0 as *mut Vec<HWND>) };
    list.push(hwnd);
    BOOL(1)
}

fn taskbar_windows(out: &mut Out) {
    let mut windows: Vec<HWND> = Vec::new();
    // SAFETY: the callback only runs during this call and `windows` outlives it.
    if let Err(e) = unsafe {
        EnumWindows(
            Some(collect),
            LPARAM(&mut windows as *mut Vec<HWND> as isize),
        )
    } {
        out.line(&format!("cannot list windows: {e}"));
    }
    let mut found = false;
    for hwnd in windows {
        let mut buf = [0u16; 64];
        // SAFETY: `buf` is writable for its whole length. A window that is gone gives 0.
        let len = unsafe { GetClassNameW(hwnd, &mut buf) };
        let class = String::from_utf16_lossy(&buf[..len.max(0) as usize]);
        if class != "Shell_TrayWnd" && class != "Shell_SecondaryTrayWnd" {
            continue;
        }
        found = true;
        let mut rect = RECT::default();
        // SAFETY: valid out pointer.
        let rect = match unsafe { GetWindowRect(hwnd, &mut rect) } {
            Ok(()) => show_rect(rect),
            Err(e) => format!("(GetWindowRect failed: {e})"),
        };
        // SAFETY: plain FFI calls; an invalid window gives 0.
        let dpi = unsafe { GetDpiForWindow(hwnd) };
        out.line(&format!(
            "{class} {:?}: rect {rect}, {}, window DPI {dpi}",
            hwnd.0,
            monitor_of(hwnd)
        ));
    }
    if !found {
        out.line("no Shell_TrayWnd or Shell_SecondaryTrayWnd window");
    }
}

fn monitor_of(hwnd: HWND) -> String {
    // SAFETY: plain FFI call; DEFAULTTONEAREST always names a monitor.
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: `info` is a valid MONITORINFOEXW with `cbSize` set.
    let ok = unsafe {
        GetMonitorInfoW(
            monitor,
            (&mut info as *mut MONITORINFOEXW).cast::<MONITORINFO>(),
        )
    };
    if !ok.as_bool() {
        return format!(
            "monitor unknown (GetMonitorInfoW failed: {})",
            windows::core::Error::from_thread()
        );
    }
    let end = info.szDevice.iter().position(|&c| c == 0).unwrap_or(32);
    format!(
        "monitor {}",
        String::from_utf16_lossy(&info.szDevice[..end])
    )
}

/// What one walk over `ROOTS` found.
#[derive(Default)]
struct Walk {
    values: Snapshot,
    skipped: usize,
    unreadable: usize,
    missing: Vec<&'static str>,
    truncated: bool,
}

/// Opens `HKCU\path`. A registry symbolic link is opened as itself, not followed, so the walk
/// stays inside the roots.
fn open(path: &str) -> windows::core::Result<Key> {
    let mut key = HKEY::default();
    // SAFETY: `CURRENT_USER` is a predefined key, the path is NUL terminated and `key` is a
    // valid out pointer.
    let result = unsafe {
        RegOpenKeyExW(
            HKEY(CURRENT_USER.as_raw()),
            &HSTRING::from(path),
            Some(REG_OPTION_OPEN_LINK.0),
            KEY_READ,
            &mut key,
        )
    };
    if result != ERROR_SUCCESS {
        return Err(result.to_hresult().into());
    }
    // SAFETY: `key` was just opened and is owned (closed) by the returned `Key` alone.
    Ok(unsafe { Key::from_raw(key.0) })
}

fn type_number(ty: Type) -> u32 {
    match ty {
        Type::String => 1,
        Type::ExpandString => 2,
        Type::Bytes => 3,
        Type::U32 => 4,
        Type::MultiString => 7,
        Type::U64 => 11,
        Type::Other(n) => n,
    }
}

fn snapshot() -> Walk {
    let mut walk = Walk::default();
    for &root in ROOTS {
        let mut pending = vec![root.to_string()];
        while let Some(path) = pending.pop() {
            if walk.truncated {
                return walk;
            }
            let key = match open(&path) {
                Ok(k) => k,
                Err(e) if path == root && veneer_win::reg::is_not_found(&e) => {
                    walk.missing.push(root);
                    continue;
                }
                Err(_) => {
                    walk.unreadable += 1;
                    continue;
                }
            };
            let mut readable = true;
            match key.values() {
                Ok(values) => {
                    for (name, value) in values {
                        if walk.values.len() >= MAX_VALUES {
                            walk.truncated = true;
                            break;
                        }
                        walk.values.insert(
                            (format!("HKCU\\{path}"), name),
                            (type_number(value.ty()), value.to_vec()),
                        );
                    }
                }
                Err(_) => readable = false,
            }
            match key.keys() {
                Ok(names) => {
                    for name in names {
                        let child = format!("{path}\\{name}");
                        if is_noisy(&child) {
                            walk.skipped += 1;
                        } else {
                            pending.push(child);
                        }
                    }
                }
                Err(_) => readable = false,
            }
            if !readable {
                walk.unreadable += 1;
            }
        }
    }
    walk
}

fn summary(out: &mut Out, walk: &Walk) {
    out.line(&format!(
        "Read {} values; skipped {} noisy keys; {} keys unreadable.",
        walk.values.len(),
        walk.skipped,
        walk.unreadable
    ));
    for root in &walk.missing {
        out.line(&format!("HKCU\\{root} does not exist."));
    }
    if walk.truncated {
        out.line(&format!(
            "!! Stopped at {MAX_VALUES} values: the lists of changes may be wrong."
        ));
    }
}

fn guided(out: &mut Out) {
    out.line("\n== Guided search (only reads; you change the settings yourself) ==");
    let first = snapshot();
    summary(out, &first);
    let mut previous = first.values;
    for (i, step) in STEPS.iter().enumerate() {
        let keys = if i == 0 {
            "(n = my Settings has no such option, s = skip, q = quit)"
        } else {
            "(s = skip, q = quit)"
        };
        let question = format!("\nStep {} of {}. {step} {keys}", i + 1, STEPS.len());
        let answer = loop {
            let Some(answer) = try_ask(out, &question) else {
                out.line("No input, ending.");
                return;
            };
            let answer = answer.to_ascii_lowercase();
            if matches!(answer.as_str(), "" | "s" | "q") || (i == 0 && answer == "n") {
                break answer;
            }
        };
        match answer.as_str() {
            "q" => return,
            "s" => out.line("skipped"),
            "n" => {
                out.line("Moving the taskbar is not on this PC yet. Ending here.");
                return;
            }
            _ => {
                let walk = snapshot();
                summary(out, &walk);
                let changes = discovery::diff(&previous, &walk.values);
                out.line(&format!("{} value(s) changed:", changes.len()));
                for c in changes {
                    out.line(&c);
                }
                out.line(&diag::taskbar_position());
                previous = walk.values;
            }
        }
    }
    out.line("\nAll steps done.");
}
