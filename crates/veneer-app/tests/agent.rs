//! `veneer agent` against real windows. Gated by `VENEER_SYSTEM_TESTS=1` (CI sets it): it starts
//! a process that restyles every window on the desktop, which a developer's PC should not do
//! just because `cargo test` ran.
#![cfg(windows)]

use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use veneer_core::window_style::{DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_WINDOW_CORNER_PREFERENCE};
use veneer_core::{Backdrop, CornerStyle, Store, WindowStyle, WindowStyleConfig};
use veneer_win::agent::find_agent;
use veneer_win::host_window::HostWindow;
use veneer_win::window_style::get_attribute;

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

#[test]
fn agent_exits_by_itself_when_styling_is_off() {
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
}
