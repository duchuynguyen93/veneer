//! One GUI instance per user session. A second launch (double-clicking a `.veneer` while the
//! app is open) hands its argument to the running one and exits.
//!
//! The first instance owns the named mutex `Local\<name>` and a named auto-reset event
//! `Local\<name>.Open`. A second instance writes its argument to `handoff.txt` in `dir` (a folder
//! only this user can write), signals the event and quits; a thread of the first instance wakes
//! up, reads the file and passes the text on through a channel. A file plus an event, rather
//! than `WM_COPYDATA`, because the GPUI window procedure is not ours to extend.

/// What [`acquire`] found.
pub enum Instance {
    /// This process is (now) the instance that keeps the window.
    First(Guard),
    /// Another instance exists and has been given the argument: quit.
    Running,
}

/// Keeps the instance locks for the life of the process.
pub struct Guard {
    #[cfg(windows)]
    event: Option<isize>,
    #[cfg(windows)]
    dir: std::path::PathBuf,
}

#[cfg(windows)]
mod imp {
    use std::path::{Path, PathBuf};
    use std::sync::mpsc::{self, Receiver};
    use std::time::Duration;

    use windows::Win32::Foundation::{
        CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_OBJECT_0,
    };
    use windows::Win32::System::Threading::{
        CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, INFINITE, OpenEventW, SetEvent,
        WaitForSingleObject,
    };
    use windows::core::HSTRING;

    use super::{Guard, Instance};

    const FILE: &str = "handoff.txt";

    fn read_handoff(dir: &Path) -> Option<String> {
        let path = dir.join(FILE);
        let text = std::fs::read_to_string(&path).ok()?;
        let _ = std::fs::remove_file(&path);
        Some(text)
    }

    fn write_handoff(dir: &Path, arg: &str) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let tmp = dir.join(format!("{FILE}.{}.tmp", std::process::id()));
        std::fs::write(&tmp, arg)?;
        std::fs::rename(&tmp, dir.join(FILE))
    }

    pub fn acquire(name: &str, dir: &Path, arg: Option<&str>) -> Instance {
        let mutex_name = HSTRING::from(format!("Local\\{name}"));
        let event_name = HSTRING::from(format!("Local\\{name}.Open"));
        // SAFETY: plain FFI calls; the handles are kept (or closed) below.
        let mutex = unsafe { CreateMutexW(None, false, &mutex_name) };
        let Ok(mutex) = mutex else {
            // Cannot tell: behave as the only instance rather than refuse to start.
            return Instance::First(Guard {
                event: None,
                dir: dir.to_path_buf(),
            });
        };
        // SAFETY: reads the thread's last error right after the call above.
        let exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        if !exists {
            // SAFETY: as above; an auto-reset event, not signalled.
            let event = unsafe { CreateEventW(None, false, false, &event_name) }
                .ok()
                .map(|h| h.0 as isize);
            // The mutex handle lives until the process ends: that is what holds the name.
            return Instance::First(Guard {
                event,
                dir: dir.to_path_buf(),
            });
        }
        // SAFETY: closing the handle we just got.
        unsafe {
            let _ = CloseHandle(mutex);
        }
        if write_handoff(dir, arg.unwrap_or("")).is_err() {
            return Instance::First(Guard {
                event: None,
                dir: dir.to_path_buf(),
            });
        }
        // The first instance may still be creating its event.
        for _ in 0..30 {
            // SAFETY: plain FFI; the handle is closed right after use.
            if let Ok(event) = unsafe { OpenEventW(EVENT_MODIFY_STATE, false, &event_name) } {
                let signalled = unsafe { SetEvent(event) }.is_ok();
                unsafe {
                    let _ = CloseHandle(event);
                }
                if signalled {
                    return Instance::Running;
                }
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        // Nobody answered (a stuck first instance): start normally instead of doing nothing.
        let _ = std::fs::remove_file(dir.join(FILE));
        Instance::First(Guard {
            event: None,
            dir: dir.to_path_buf(),
        })
    }

    impl Guard {
        /// A channel that yields the argument of each later launch (empty text: no argument).
        pub fn listen(&self) -> Receiver<String> {
            let (tx, rx) = mpsc::channel();
            let Some(event) = self.event else {
                return rx;
            };
            let dir: PathBuf = self.dir.clone();
            std::thread::spawn(move || {
                let handle = HANDLE(event as *mut _);
                loop {
                    // SAFETY: the event handle stays open for the life of the process.
                    if unsafe { WaitForSingleObject(handle, INFINITE) } != WAIT_OBJECT_0 {
                        break;
                    }
                    let arg = read_handoff(&dir).unwrap_or_default();
                    if tx.send(arg).is_err() {
                        break;
                    }
                }
            });
            rx
        }
    }
}

#[cfg(windows)]
pub use imp::acquire;

/// Other platforms keep the current behaviour: every launch opens its own window.
#[cfg(not(windows))]
pub fn acquire(_name: &str, _dir: &std::path::Path, _arg: Option<&str>) -> Instance {
    Instance::First(Guard {})
}

#[cfg(not(windows))]
impl Guard {
    pub fn listen(&self) -> std::sync::mpsc::Receiver<String> {
        std::sync::mpsc::channel().1
    }
}
