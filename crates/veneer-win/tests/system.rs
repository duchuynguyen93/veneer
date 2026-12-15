//! Round trips against the real registry and shell. They change the PC's theme (and put it
//! back), so they do nothing unless `VENEER_SYSTEM_TESTS=1`. CI sets it; `cargo test` on a
//! developer's PC leaves the theme alone.
#![cfg(windows)]

use std::sync::Mutex;

use veneer_core::cursor::{self, CursorLook, CursorRole};
use veneer_core::presets::builtin;
use veneer_core::{
    ApplyOptions, ApplyReport, Backend, Captured, CursorSpec, CursorStyle, Outcome, Rgb,
    SettingKey, SettingValue, Store, SystemLook, apply_preset, look_values,
    reset_to_windows_default, restore_original,
};
use veneer_win::backend::ALL_KEYS;
use veneer_win::{WinBackend, reg};

/// The tests share one desktop, so they run one at a time.
static SERIAL: Mutex<()> = Mutex::new(());

fn enabled() -> bool {
    std::env::var("VENEER_SYSTEM_TESTS").is_ok_and(|v| v == "1")
}

/// Keys that are not plain registry values: a runner without a taskbar or desktop session may
/// not honour them, so they are logged, not asserted.
fn is_shell_state(key: SettingKey) -> bool {
    matches!(
        key,
        SettingKey::TaskbarAutohide | SettingKey::ClientAreaAnimation | SettingKey::MinAnimate
    )
}

/// A number whether stored as DWORD or as a string (`AutoColorization`).
fn number(c: &Captured<SettingValue>) -> Option<u64> {
    match c {
        Captured::Value(SettingValue::Dword(n) | SettingValue::Auto(n)) => Some(u64::from(*n)),
        Captured::Value(SettingValue::Str(s)) => s.trim().parse().ok(),
        _ => None,
    }
}

fn read_all(b: &WinBackend) -> Vec<(SettingKey, Captured<SettingValue>)> {
    ALL_KEYS.iter().map(|k| (*k, b.read(*k))).collect()
}

fn log_report(what: &str, report: &ApplyReport) {
    for item in &report.items {
        match &item.outcome {
            Outcome::Ok => eprintln!("{what}: {:?} ok", item.item),
            other => eprintln!("{what}: {:?} {other:?}", item.item),
        }
    }
}

/// Runs `change`, checks every non-protected registry key against `look`, restores, and checks
/// the machine is back where it started. Problems are collected so that the restore always runs.
fn round_trip(look: &SystemLook, change: impl FnOnce(&mut WinBackend, &Store) -> ApplyReport) {
    if !enabled() {
        eprintln!("skipped: set VENEER_SYSTEM_TESTS=1 to run (this changes the theme)");
        return;
    }
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::new(tmp.path().join("veneer"));
    let mut backend = WinBackend::new();
    if backend.marker() {
        eprintln!("skipped: Veneer has already changed this PC (marker set); not touching it");
        return;
    }
    let caps = backend.apply_capabilities();
    eprintln!(
        "build {} ubr {} {:?}, high contrast {}, protected {:?}",
        caps.build, caps.ubr, caps.display_version, caps.high_contrast, caps.protected
    );
    let before = read_all(&backend);
    let wallpaper_before = backend.read_wallpaper();

    let mut problems: Vec<String> = Vec::new();
    let report = change(&mut backend, &store);
    log_report("apply", &report);
    for (key, expected) in look_values(look) {
        if caps.protected.contains(&key) {
            continue;
        }
        let now = backend.read(key);
        if is_shell_state(key) {
            eprintln!("{key:?}: wrote {expected:?}, reads {now:?} (not asserted)");
            continue;
        }
        let matches = match &expected {
            SettingValue::Auto(n) => number(&now) == Some(u64::from(*n)),
            v => now == Captured::Value(v.clone()),
        };
        if !matches {
            problems.push(format!(
                "after apply {key:?}: expected {expected:?}, read {now:?}"
            ));
        }
    }

    match &look.cursor {
        CursorSpec::WindowsDefault => {
            for (key, value) in cursor::windows_default_values() {
                let now = backend.read(key);
                if now != Captured::Value(value.clone().expect("a value")) {
                    problems.push(format!(
                        "after apply {key:?}: expected {value:?}, read {now:?}"
                    ));
                }
            }
        }
        CursorSpec::Generated { .. } => {
            let arrow = reg::string(&backend.read(SettingKey::CursorArrow)).unwrap_or_default();
            eprintln!("cursor Arrow: {arrow}");
            if !arrow.ends_with("arrow.cur") || !std::path::Path::new(&arrow).is_file() {
                problems.push(format!("after apply the Arrow cursor is {arrow:?}"));
            }
        }
        CursorSpec::Keep => {}
    }

    match restore_original(&mut backend, &store) {
        Ok(Some(r)) => log_report("restore", &r),
        other => problems.push(format!("restore returned {other:?}")),
    }
    let after = read_all(&backend);
    for ((key, was), (_, is)) in before.iter().zip(&after) {
        if is_shell_state(*key) {
            eprintln!("{key:?}: was {was:?}, is {is:?} (not asserted)");
        } else if was != is {
            problems.push(format!("after restore {key:?}: was {was:?}, is {is:?}"));
        }
    }
    eprintln!(
        "wallpaper before {wallpaper_before:?}\nwallpaper after  {:?}",
        backend.read_wallpaper()
    );
    // A partial restore keeps the marker; clear it so the other test can run.
    let _ = backend.set_marker(false);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn apply_overclock_then_restore_round_trips() {
    let preset = builtin()
        .into_iter()
        .find(|p| p.id == "overclock")
        .expect("overclock preset");
    let look = preset.look.clone();
    round_trip(&look, move |b, s| {
        apply_preset(b, s, &preset, &ApplyOptions::default()).expect("apply")
    });
}

#[test]
fn reset_to_windows_default_then_restore_round_trips() {
    round_trip(&SystemLook::windows_default(), |b, s| {
        reset_to_windows_default(b, s).expect("reset")
    });
}

/// `REG_EXPAND_SZ` must come back as `REG_EXPAND_SZ` with `%SystemRoot%` unexpanded, `REG_SZ`
/// as `REG_SZ`, and the unnamed (default) value must work: that is how Restore returns the
/// cursor scheme exactly as it was. Runs under a scratch key, not the real Cursors key.
#[test]
fn registry_string_types_round_trip() {
    if !enabled() {
        eprintln!("skipped: set VENEER_SYSTEM_TESTS=1 to run");
        return;
    }
    let path = format!(r"Software\Veneer\SystemTest-{}", std::process::id());
    let expand = SettingValue::ExpandStr(r"%SystemRoot%\cursors\aero_arrow.cur".into());
    let plain = SettingValue::Str(r"C:\Windows\cursors\aero_arrow.cur".into());
    let empty = SettingValue::Str(String::new());
    let cases = [
        ("Expand", expand),
        ("Plain", plain),
        ("Empty", empty),
        ("", SettingValue::Str("Windows Default".into())),
        ("Number", SettingValue::Dword(2)),
    ];
    let mut problems = Vec::new();
    for (name, value) in &cases {
        if let Err(e) = reg::write_hkcu_raw(&path, name, Some(value)) {
            problems.push(format!("write {name:?}: {}", reg::describe(&e)));
            continue;
        }
        let read = reg::read_hkcu(&path, name);
        eprintln!("{name:?}: wrote {value:?}, read {read:?}");
        if read != Captured::Value(value.clone()) {
            problems.push(format!("{name:?}: wrote {value:?}, read {read:?}"));
        }
        // Writing back what was read keeps the type (what Restore does).
        if let Captured::Value(v) = &read {
            let _ = reg::write_hkcu_raw(&path, name, Some(v));
            if reg::read_hkcu(&path, name) != read {
                problems.push(format!("{name:?}: type changed on write-back"));
            }
        }
        let _ = reg::write_hkcu_raw(&path, name, None);
        if reg::read_hkcu(&path, name) != Captured::Absent {
            problems.push(format!("{name:?}: not deleted"));
        }
    }
    let _ = windows_registry::CURRENT_USER.remove_tree(&path);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// Every generated cursor loads in Windows and its hotspot is where the generator put it.
#[test]
fn generated_cursors_load_with_the_right_hotspot() {
    use windows::Win32::Graphics::Gdi::{BITMAP, DeleteObject, GetObjectW, HGDIOBJ};
    use windows::Win32::UI::WindowsAndMessaging::{
        DestroyCursor, GetIconInfo, HICON, ICONINFO, LoadCursorFromFileW,
    };
    use windows::core::HSTRING;

    if !enabled() {
        eprintln!("skipped: set VENEER_SYSTEM_TESTS=1 to run");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let mut problems = Vec::new();
    let mut loaded = 0;
    for (style, name) in [
        (CursorStyle::Classic, "classic"),
        (CursorStyle::Rounded, "rounded"),
        (CursorStyle::Pixel, "pixel"),
    ] {
        let look = CursorLook {
            style,
            fill: Rgb(0x20, 0x20, 0x20),
            outline: Rgb(0xFF, 0xFF, 0xFF),
            accent: Rgb(0xFF, 0x2D, 0x55),
        };
        let dir = tmp.path().join(name);
        let files = cursor::ensure_set(&dir, &look).expect("write cursors");
        for (role, path) in files {
            let wide = HSTRING::from(path.display().to_string());
            // SAFETY: `wide` is a valid NUL-terminated path; the handle is destroyed below.
            let handle = match unsafe { LoadCursorFromFileW(&wide) } {
                Ok(h) if !h.is_invalid() => h,
                other => {
                    problems.push(format!(
                        "{name} {role:?}: LoadCursorFromFileW gave {other:?}"
                    ));
                    continue;
                }
            };
            loaded += 1;
            if !role.animated() {
                let mut info = ICONINFO::default();
                // SAFETY: `info` is a valid out value; the bitmaps it returns are ours to free.
                let got = unsafe { GetIconInfo(HICON(handle.0), &mut info) };
                if got.is_err() || info.hbmColor.is_invalid() {
                    problems.push(format!("{name} {role:?}: GetIconInfo {got:?}"));
                } else {
                    let mut bmp = BITMAP::default();
                    // SAFETY: `bmp` is a BITMAP and the size passed is its size.
                    unsafe {
                        GetObjectW(
                            HGDIOBJ(info.hbmColor.0),
                            size_of::<BITMAP>() as i32,
                            Some((&mut bmp as *mut BITMAP).cast()),
                        );
                    }
                    let size = bmp.bmWidth as u32;
                    let expected = role.hotspot(size);
                    eprintln!(
                        "{name} {role:?}: {size} px, hotspot ({}, {}), expected {expected:?}",
                        info.xHotspot, info.yHotspot
                    );
                    if !cursor::SIZES.contains(&size) || (info.xHotspot, info.yHotspot) != expected
                    {
                        problems.push(format!(
                            "{name} {role:?}: {size} px, hotspot ({}, {}), expected {expected:?}",
                            info.xHotspot, info.yHotspot
                        ));
                    }
                }
                // SAFETY: both bitmaps came from GetIconInfo.
                unsafe {
                    let _ = DeleteObject(HGDIOBJ(info.hbmColor.0));
                    let _ = DeleteObject(HGDIOBJ(info.hbmMask.0));
                }
            } else {
                eprintln!("{name} {role:?}: animated cursor loaded");
            }
            // SAFETY: the handle came from LoadCursorFromFileW.
            unsafe {
                let _ = DestroyCursor(handle);
            }
        }
    }
    eprintln!("loaded {loaded} cursor files");
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    assert_eq!(loaded, 3 * CursorRole::ALL.len());
}

/// A second launch hands its argument to the first and is told to quit.
#[test]
fn second_instance_hands_its_argument_over() {
    use std::time::Duration;
    use veneer_win::single_instance::{Instance, acquire};

    let name = format!("Veneer.Test.{}", std::process::id());
    let tmp = tempfile::tempdir().unwrap();
    let Instance::First(guard) = acquire(&name, tmp.path(), None) else {
        panic!("the first launch must keep the window");
    };
    let rx = guard.listen();
    match acquire(&name, tmp.path(), Some(r"C:\themes\a b.veneer")) {
        Instance::Running => {}
        Instance::First(_) => panic!("the second launch must hand over and quit"),
    }
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(5)).as_deref(),
        Ok(r"C:\themes\a b.veneer")
    );
    // No argument: still a wake-up call.
    assert!(matches!(
        acquire(&name, tmp.path(), None),
        Instance::Running
    ));
    assert_eq!(rx.recv_timeout(Duration::from_secs(5)).as_deref(), Ok(""));
}

/// Another process's window is styled through the very calls the agent makes: set, read back,
/// reset. (The host window lives on a thread of this process; DWM treats it like any other
/// window, and the agent test in `veneer-app` covers the real cross-process path.)
#[test]
fn window_style_sets_and_resets_dwm_attributes() {
    use veneer_core::window_style::{
        DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
        resolve, should_style,
    };
    use veneer_core::{Backdrop, BorderStyle, CaptionStyle, CornerStyle, Rgb, WindowStyle};
    use veneer_win::host_window::HostWindow;
    use veneer_win::window_style::{apply_values, get_attribute, window_info};

    if !enabled() {
        eprintln!("skipped: set VENEER_SYSTEM_TESTS=1 to run");
        return;
    }
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let host = HostWindow::new();
    std::thread::sleep(std::time::Duration::from_millis(300));
    let hwnd = host.hwnd();

    // Seen from another process the window passes the agent's rules.
    let info = window_info(hwnd, 0);
    eprintln!("host window: {info:?}");
    assert!(should_style(&info, &[]), "{info:?}");
    assert!(!should_style(&window_info(hwnd, std::process::id()), &[]));

    let style = WindowStyle {
        corners: CornerStyle::Round,
        border: BorderStyle::Color(Rgb(0xFF, 0x00, 0xFF)),
        caption: CaptionStyle::Color(Rgb(0x00, 0x20, 0x40)),
        backdrop: Backdrop::Acrylic,
        dark_title: true,
    };
    let values = resolve(&style, Rgb(0x0A, 0x84, 0xFF));
    let refused = apply_values(hwnd, &values);
    assert!(refused.is_empty(), "Windows refused: {refused:?}");
    let read = |attr| get_attribute(hwnd, attr).expect("readable attribute");
    assert_eq!(read(DWMWA_WINDOW_CORNER_PREFERENCE), 2);
    assert_eq!(read(DWMWA_SYSTEMBACKDROP_TYPE), 3);
    assert_eq!(read(DWMWA_USE_IMMERSIVE_DARK_MODE), 1);

    let refused = apply_values(hwnd, &values.reset());
    assert!(refused.is_empty(), "Windows refused the reset: {refused:?}");
    assert_eq!(read(DWMWA_WINDOW_CORNER_PREFERENCE), 0);
    assert_eq!(read(DWMWA_SYSTEMBACKDROP_TYPE), 0);
    assert_eq!(read(DWMWA_USE_IMMERSIVE_DARK_MODE), 0);
}
