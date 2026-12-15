//! `veneer agent` against real windows. Gated by `VENEER_SYSTEM_TESTS=1` (CI sets it): it starts
//! a process that restyles every window on the desktop, which a developer's PC should not do
//! just because `cargo test` ran.
#![cfg(windows)]

use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use veneer_core::window_style::{
    DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
};
use veneer_core::{Backdrop, CornerStyle, Schedule, Store, WindowStyle, WindowStyleConfig};
use veneer_win::agent::{find_agent, post_reload};
use veneer_win::host_window::HostWindow;
use veneer_win::window_style::{get_attribute, set_attribute};

/// One agent per user session, so the tests take turns.
static SERIAL: Mutex<()> = Mutex::new(());

const EXE: &str = env!("CARGO_BIN_EXE_veneer");

fn enabled() -> bool {
    std::env::var("VENEER_SYSTEM_TESTS").is_ok_and(|v| v == "1")
}

fn until(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    loop {
        if done() {
            return true;
        }
        if start.elapsed() > limit {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn veneer(dir: &std::path::Path) -> Command {
    let mut c = Command::new(EXE);
    c.env("VENEER_DATA_DIR", dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    c
}

/// Kills the agent if the test fails half way, so it does not outlive the test.
struct Guard(Child);

impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn corner(host: &HostWindow) -> Option<u32> {
    get_attribute(host.hwnd(), DWMWA_WINDOW_CORNER_PREFERENCE).ok()
}

#[test]
fn agent_styles_windows_and_gives_them_back_on_shutdown() {
    if !enabled() {
        eprintln!("skipped: set VENEER_SYSTEM_TESTS=1 to run");
        return;
    }
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::new(tmp.path());
    store
        .save_window_style(&WindowStyleConfig {
            enabled: true,
            style: WindowStyle {
                corners: CornerStyle::Round,
                backdrop: Backdrop::Acrylic,
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap();
    assert!(find_agent().is_none(), "an agent is already running");

    // One window exists before the agent starts (found by the first sweep), one appears after
    // (found through the WinEvent hook).
    let before = HostWindow::new();
    let agent = Guard(
        veneer(tmp.path())
            .arg("agent")
            .spawn()
            .expect("start agent"),
    );
    let log = || std::fs::read_to_string(store.log_path()).unwrap_or_default();
    assert!(
        until(Duration::from_secs(10), || find_agent().is_some()),
        "the agent window never appeared; log:\n{}",
        log()
    );
    let after = HostWindow::new();
    for (name, host) in [("before", &before), ("after", &after)] {
        assert!(
            until(Duration::from_secs(3), || corner(host) == Some(2)),
            "the {name} window did not get round corners (reads {:?}); log:\n{}",
            corner(host),
            log()
        );
        assert_eq!(
            get_attribute(host.hwnd(), DWMWA_SYSTEMBACKDROP_TYPE).ok(),
            Some(3),
            "{name}"
        );
    }

    // A second agent just nudges the first and leaves.
    let second = veneer(tmp.path())
        .arg("agent")
        .status()
        .expect("second agent");
    assert!(second.success());

    let status = veneer(tmp.path())
        .args(["agent", "--shutdown"])
        .status()
        .expect("shutdown");
    assert!(status.success());
    let mut agent = agent;
    assert!(
        until(Duration::from_secs(5), || agent
            .0
            .try_wait()
            .ok()
            .flatten()
            .is_some()),
        "the agent did not exit; log:\n{}",
        log()
    );
    assert!(find_agent().is_none());
    for (name, host) in [("before", &before), ("after", &after)] {
        assert_eq!(corner(host), Some(0), "the {name} window was not reset");
        assert_eq!(
            get_attribute(host.hwnd(), DWMWA_SYSTEMBACKDROP_TYPE).ok(),
            Some(0),
            "{name}"
        );
    }
}

fn dark(host: &HostWindow) -> Option<u32> {
    get_attribute(host.hwnd(), DWMWA_USE_IMMERSIVE_DARK_MODE).ok()
}

/// The agent hands a window back what it had, not the system default: a window that set its
/// own dark mode keeps it when the style drops `dark_title` (a reload) and after shutdown.
#[test]
fn agent_restores_the_windows_own_values() {
    if !enabled() {
        eprintln!("skipped: set VENEER_SYSTEM_TESTS=1 to run");
        return;
    }
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::new(tmp.path());
    let config = |dark_title| WindowStyleConfig {
        enabled: true,
        style: WindowStyle {
            corners: CornerStyle::Round,
            dark_title,
            ..Default::default()
        },
        ..Default::default()
    };
    store.save_window_style(&config(true)).unwrap();
    assert!(find_agent().is_none(), "an agent is already running");

    // `own` chose dark mode itself; `plain` did not.
    let own = HostWindow::new();
    set_attribute(own.hwnd(), DWMWA_USE_IMMERSIVE_DARK_MODE, 1).expect("set own dark mode");
    let plain = HostWindow::new();
    assert_eq!(
        dark(&own),
        Some(1),
        "the test window did not take dark mode"
    );
    assert_eq!(dark(&plain), Some(0));

    let mut agent = Guard(
        veneer(tmp.path())
            .arg("agent")
            .spawn()
            .expect("start agent"),
    );
    let log = || std::fs::read_to_string(store.log_path()).unwrap_or_default();
    assert!(
        until(Duration::from_secs(10), || find_agent().is_some()),
        "the agent window never appeared; log:\n{}",
        log()
    );
    assert!(
        until(Duration::from_secs(5), || dark(&plain) == Some(1)
            && corner(&own) == Some(2)),
        "the windows were not styled (plain dark {:?}, own corner {:?}); log:\n{}",
        dark(&plain),
        corner(&own),
        log()
    );
    assert_eq!(dark(&own), Some(1));

    // The style drops `dark_title` (corners stay, so the config really changes): `plain` goes
    // back to 0 and `own` must stay at its own 1 rather than be reset to 0.
    store.save_window_style(&config(false)).unwrap();
    assert!(post_reload(), "no agent to reload");
    assert!(
        until(Duration::from_secs(5), || dark(&plain) == Some(0)),
        "dark mode was not given back after the reload; log:\n{}",
        log()
    );
    assert_eq!(
        dark(&own),
        Some(1),
        "the reload took the window's own dark mode"
    );
    assert_eq!(
        corner(&own),
        Some(2),
        "the corners flickered off in the reload"
    );

    let status = veneer(tmp.path())
        .args(["agent", "--shutdown"])
        .status()
        .expect("shutdown");
    assert!(status.success());
    assert!(
        until(Duration::from_secs(5), || agent
            .0
            .try_wait()
            .ok()
            .flatten()
            .is_some()),
        "the agent did not exit; log:\n{}",
        log()
    );
    assert_eq!(
        dark(&own),
        Some(1),
        "shutdown took the window's own dark mode"
    );
    assert_eq!(dark(&plain), Some(0));
    assert_eq!(corner(&own), Some(0));
}

#[test]
fn agent_exits_by_itself_when_nothing_is_wanted() {
    if !enabled() {
        eprintln!("skipped: set VENEER_SYSTEM_TESTS=1 to run");
        return;
    }
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = tempfile::tempdir().unwrap();
    // No config at all: nothing to do, so the agent leaves at once.
    let mut agent = Guard(
        veneer(tmp.path())
            .arg("agent")
            .spawn()
            .expect("start agent"),
    );
    assert!(
        until(Duration::from_secs(10), || agent
            .0
            .try_wait()
            .ok()
            .flatten()
            .is_some()),
        "the agent stayed up without a config"
    );

    // Styling and the schedule both switched off, as the window leaves them: same.
    let store = Store::new(tmp.path());
    store
        .save_window_style(&WindowStyleConfig::default())
        .unwrap();
    store
        .update_settings(|s| {
            s.schedule = Some(Schedule {
                enabled: false,
                ..Schedule::default()
            })
        })
        .unwrap();
    let mut agent = Guard(
        veneer(tmp.path())
            .arg("agent")
            .spawn()
            .expect("start agent"),
    );
    assert!(
        until(Duration::from_secs(10), || agent
            .0
            .try_wait()
            .ok()
            .flatten()
            .is_some()),
        "the agent stayed up with styling and the schedule both off"
    );
}

/// The schedule alone keeps the agent alive, leaves windows unstyled, and the agent goes away
/// when the schedule is switched off (a reload).
#[test]
fn agent_stays_for_the_schedule_alone_and_leaves_when_it_is_off() {
    if !enabled() {
        eprintln!("skipped: set VENEER_SYSTEM_TESTS=1 to run");
        return;
    }
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::new(tmp.path());
    // The same preset for both slots, and it is the applied one: whatever the clock says, the
    // start-up check finds nothing to apply (no `apply` runs on the machine of the test).
    let paper = veneer_core::presets::builtin()
        .into_iter()
        .find(|p| p.id == "paper")
        .expect("built-in paper preset");
    store.record_applied(&paper).unwrap();
    let schedule = |enabled| Schedule {
        enabled,
        light: "paper".into(),
        dark: "paper".into(),
        ..Schedule::default()
    };
    store
        .update_settings(|s| s.schedule = Some(schedule(true)))
        .unwrap();
    assert!(store.agent_wanted());
    assert!(
        store.load_window_style().is_none_or(|c| !c.enabled),
        "styling must be off for this test"
    );
    assert!(find_agent().is_none(), "an agent is already running");

    let host = HostWindow::new();
    let mut agent = Guard(
        veneer(tmp.path())
            .arg("agent")
            .spawn()
            .expect("start agent"),
    );
    let log = || std::fs::read_to_string(store.log_path()).unwrap_or_default();
    assert!(
        until(Duration::from_secs(10), || find_agent().is_some()),
        "the agent window never appeared; log:\n{}",
        log()
    );
    // It must still be up after the time a styling-less agent would have left in.
    assert!(
        !until(Duration::from_secs(3), || agent
            .0
            .try_wait()
            .ok()
            .flatten()
            .is_some()),
        "the agent left although the schedule is on; log:\n{}",
        log()
    );
    assert!(find_agent().is_some());
    assert_eq!(corner(&host), Some(0), "the schedule alone styled a window");

    store
        .update_settings(|s| s.schedule = Some(schedule(false)))
        .unwrap();
    assert!(post_reload(), "no agent to reload");
    assert!(
        until(Duration::from_secs(10), || agent
            .0
            .try_wait()
            .ok()
            .flatten()
            .is_some()),
        "the agent stayed after the schedule was switched off; log:\n{}",
        log()
    );
}
