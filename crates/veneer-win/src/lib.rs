//! The real Windows backend: registry, shell and `IDesktopWallpaper` calls behind
//! `veneer_core::Backend`. On other platforms the crate only offers no-op stand-ins so the
//! workspace builds everywhere.

#[cfg(windows)]
pub mod agent;
pub mod apply_lock;
#[cfg(windows)]
pub mod backend;
#[cfg(windows)]
pub mod diag;
pub mod discovery;
pub mod hide_plan;
#[cfg(all(windows, feature = "testing"))]
pub mod host_window;
#[cfg(windows)]
pub mod reg;
#[cfg(windows)]
pub mod shell;
pub mod single_instance;
#[cfg(windows)]
pub mod taskbar_hide;
#[cfg(windows)]
pub mod wallpaper;
#[cfg(windows)]
pub mod window_style;

#[cfg(windows)]
pub use backend::WinBackend;
#[cfg(windows)]
pub use shell::{attach_parent_console, open_uri, set_dpi_awareness};

use veneer_core::Backend;

/// The Windows backend, or `None` on other platforms. Call it on the thread that will use the
/// backend (COM is initialised there); see `veneer_core::BackendWorker`.
pub fn new_backend(store: veneer_core::Store) -> Option<Box<dyn Backend>> {
    #[cfg(windows)]
    {
        Some(Box::new(WinBackend::with_store(store)))
    }
    #[cfg(not(windows))]
    {
        let _ = store;
        None
    }
}

/// Makes the process per-monitor DPI aware so monitor sizes are physical pixels. Call first
/// thing in `main`. An "already set" error is ignored.
#[cfg(not(windows))]
pub fn set_dpi_awareness() {}

/// Attaches to the console of the parent process so a GUI-subsystem build can print.
#[cfg(not(windows))]
pub fn attach_parent_console() {}

/// Opens a URI such as `ms-settings:taskbar` with the shell.
#[cfg(not(windows))]
pub fn open_uri(_uri: &str) {}
