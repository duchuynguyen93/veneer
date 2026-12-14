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
    let caps = backend.capabilities();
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

/// Diagnostic: which `.ani` layouts does `LoadCursorFromFileW` accept? Logged, not asserted.
#[test]
fn ani_layout_experiments() {
    use windows::Win32::UI::WindowsAndMessaging::{DestroyCursor, LoadCursorFromFileW};
    use windows::core::HSTRING;

    if !enabled() {
        return;
    }
    fn u32le(v: u32) -> [u8; 4] {
        v.to_le_bytes()
    }
    fn chunk(out: &mut Vec<u8>, id: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(id);
        out.extend_from_slice(&u32le(data.len() as u32));
        out.extend_from_slice(data);
        if data.len() % 2 == 1 {
            out.push(0);
        }
    }
    struct Opts {
        rate: bool,
        info: bool,
        cx: u32,
        bits: u32,
        planes: u32,
        flags: u32,
        single: bool,
        frames: usize,
    }
    let look = CursorLook {
        style: CursorStyle::Classic,
        fill: Rgb(0x20, 0x20, 0x20),
        outline: Rgb(255, 255, 255),
        accent: Rgb(255, 0, 80),
    };
    let first_only = |cur: &[u8]| -> Vec<u8> {
        let size = u32::from_le_bytes(cur[14..18].try_into().unwrap()) as usize;
        let off = u32::from_le_bytes(cur[18..22].try_into().unwrap()) as usize;
        let mut out = cur[..6].to_vec();
        out[4] = 1;
        out.extend_from_slice(&cur[6..14]);
        out.extend_from_slice(&u32le(size as u32));
        out.extend_from_slice(&u32le(22));
        out.extend_from_slice(&cur[off..off + size]);
        out
    };
    let build = |o: &Opts| -> Vec<u8> {
        let mut anih = Vec::new();
        for v in [
            36,
            o.frames as u32,
            o.frames as u32,
            o.cx,
            o.cx,
            o.bits,
            o.planes,
            3,
            o.flags,
        ] {
            anih.extend_from_slice(&u32le(v));
        }
        let mut body = b"ACON".to_vec();
        if o.info {
            let mut info = b"INFO".to_vec();
            chunk(&mut info, b"INAM", b"Veneer\0");
            chunk(&mut body, b"LIST", &info);
        }
        chunk(&mut body, b"anih", &anih);
        if o.rate {
            let mut rate = Vec::new();
            for _ in 0..o.frames {
                rate.extend_from_slice(&u32le(3));
            }
            chunk(&mut body, b"rate", &rate);
        }
        let mut frames = b"fram".to_vec();
        for f in 0..o.frames {
            let cur = cursor::cur_bytes(CursorRole::Wait, &look, f);
            let cur = if o.single { first_only(&cur) } else { cur };
            chunk(&mut frames, b"icon", &cur);
        }
        chunk(&mut body, b"LIST", &frames);
        let mut out = Vec::new();
        chunk(&mut out, b"RIFF", &body);
        out
    };
    let base = || Opts {
        rate: true,
        info: false,
        cx: 0,
        bits: 0,
        planes: 0,
        flags: 1,
        single: false,
        frames: 12,
    };
    let variants: Vec<(&str, Opts)> = vec![
        ("current", base()),
        (
            "no rate",
            Opts {
                rate: false,
                ..base()
            },
        ),
        (
            "with INFO",
            Opts {
                info: true,
                ..base()
            },
        ),
        (
            "single 32px images",
            Opts {
                single: true,
                ..base()
            },
        ),
        (
            "single 32px, 32x32 header",
            Opts {
                single: true,
                cx: 32,
                bits: 32,
                planes: 1,
                ..base()
            },
        ),
        (
            "32x32 header",
            Opts {
                cx: 32,
                bits: 32,
                planes: 1,
                ..base()
            },
        ),
        ("flags 3 (sequence)", Opts { flags: 3, ..base() }),
        (
            "2 frames",
            Opts {
                frames: 2,
                ..base()
            },
        ),
        (
            "2 frames single",
            Opts {
                frames: 2,
                single: true,
                ..base()
            },
        ),
        (
            "INFO+single+hdr",
            Opts {
                info: true,
                single: true,
                cx: 32,
                bits: 32,
                planes: 1,
                ..base()
            },
        ),
    ];
    let tmp = tempfile::tempdir().unwrap();
    for (i, (name, o)) in variants.iter().enumerate() {
        let path = tmp.path().join(format!("v{i}.ani"));
        std::fs::write(&path, build(o)).unwrap();
        let wide = HSTRING::from(path.display().to_string());
        // SAFETY: valid NUL-terminated path; the handle is destroyed.
        match unsafe { LoadCursorFromFileW(&wide) } {
            Ok(h) if !h.is_invalid() => {
                eprintln!("ANI VARIANT {name}: loads");
                unsafe {
                    let _ = DestroyCursor(h);
                }
            }
            other => eprintln!("ANI VARIANT {name}: FAILS {other:?}"),
        }
    }
    // Output of passing tests is hidden; fail on purpose so the log shows the findings.
    panic!("diagnostic run: see the ANI VARIANT lines above");
}
