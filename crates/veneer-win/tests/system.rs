//! Round trips against the real registry and shell. They change the PC's theme (and put it
//! back), so they do nothing unless `VENEER_SYSTEM_TESTS=1`. CI sets it; `cargo test` on a
//! developer's PC leaves the theme alone.
#![cfg(windows)]

use std::sync::Mutex;

use veneer_core::presets::builtin;
use veneer_core::{
    ApplyOptions, ApplyReport, Backend, Captured, Outcome, SettingKey, SettingValue, Store,
    SystemLook, apply_preset, look_values, reset_to_windows_default, restore_original,
};
use veneer_win::WinBackend;
use veneer_win::backend::ALL_KEYS;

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
