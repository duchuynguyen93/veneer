//! Panic hook and the crash note: a panic is logged with its location and a backtrace and
//! written to `crash.txt` in the cache folder; the next start offers to copy diagnostics.

use std::backtrace::Backtrace;
use std::fs;
use std::io::Write;
use std::panic;
use std::path::PathBuf;

use veneer_core::Store;

pub fn crash_path(store: &Store) -> PathBuf {
    store.cache_dir().join("crash.txt")
}

/// Installs the hook in front of the default one (which still prints to stderr).
pub fn install(store: &Store) {
    let path = crash_path(store);
    let previous = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        // Nothing in here may panic again.
        let thread = std::thread::current();
        let message = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "unknown panic payload".to_string()
        };
        let location = info
            .location()
            .map_or_else(|| "unknown location".to_string(), ToString::to_string);
        let backtrace = Backtrace::force_capture();
        let text = format!(
            "Veneer {} panicked on thread {:?}\nmessage: {message}\nlocation: {location}\n\nbacktrace:\n{backtrace}\n",
            env!("CARGO_PKG_VERSION"),
            thread.name().unwrap_or("unnamed"),
        );
        log::error!("panic: {message} at {location}\n{backtrace}");
        log::logger().flush();
        if let Some(dir) = path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        if let Ok(mut f) = fs::File::create(&path) {
            let _ = f.write_all(text.as_bytes());
        }
        previous(info);
    }));
}

/// The text of `crash.txt`, if the last run left one.
pub fn pending(store: &Store) -> Option<String> {
    fs::read_to_string(crash_path(store))
        .ok()
        .filter(|t| !t.trim().is_empty())
}

/// Forgets the crash note ("Close" in the dialog).
pub fn clear(store: &Store) {
    let _ = fs::remove_file(crash_path(store));
}

/// The first `message:` line, for the dialog.
pub fn headline(text: &str) -> String {
    text.lines()
        .find_map(|l| l.strip_prefix("message: "))
        .unwrap_or("")
        .chars()
        .take(160)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headline_picks_the_message_line() {
        let t = "Veneer 0.1 panicked\nmessage: index out of bounds\nlocation: a.rs:1:1\n";
        assert_eq!(headline(t), "index out of bounds");
        assert_eq!(headline("nothing"), "");
    }

    #[test]
    fn pending_and_clear_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::new(tmp.path());
        assert_eq!(pending(&store), None);
        fs::write(crash_path(&store), "message: boom\n").unwrap();
        assert_eq!(pending(&store).as_deref(), Some("message: boom\n"));
        clear(&store);
        assert_eq!(pending(&store), None);
    }
}
