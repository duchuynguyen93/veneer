//! `veneer-probe`: prints what Windows says about the things Veneer is unsure of, so the answers
//! can be checked on a real PC. It only reads (checking which settings Windows protects writes
//! each value back as it is), except in `live` mode, which flips a setting, asks what you saw and
//! puts it back, and in `hide` mode, which hides the taskbar and gives it back.
//!
//! ```text
//! veneer-probe        report of versions, registry values, taskbar and wallpaper state
//! veneer-probe diff   change something in Windows Settings, see which values moved
//! veneer-probe live   flip a few taskbar settings and ask whether the change shows
//! veneer-probe dwm    set DWM window attributes on another process's window, record HRESULTs
//! veneer-probe taskbar  where the taskbar is now; then move it in Settings, see what changed
//! veneer-probe hide   hide the taskbar (nothing injected), try things, give it back
//! veneer-probe restore  emergency: give the taskbar back
//! ```
//! Every run also writes `veneer-probe-<yyyyMMdd-HHmmss>.txt` to the current folder.

#[cfg(windows)]
mod win;

fn main() {
    #[cfg(windows)]
    win::run();
    #[cfg(not(windows))]
    println!("veneer-probe only runs on Windows");
}
