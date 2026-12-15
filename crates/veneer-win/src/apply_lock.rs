//! The cross-process lock around every engine run (`Local\Veneer.Apply`), so the window, the
//! command line and the tray agent never apply, restore or reset on top of each other.
//!
//! A Windows mutex belongs to the thread that took it: acquire and drop the guard on the same
//! thread (inside the closure that runs the engine). Other platforms have no second process to
//! guard against, so the lock there is a no-op.

use std::fmt;
use std::time::Duration;

/// Why the lock could not be taken.
#[derive(Debug, PartialEq, Eq)]
pub enum LockError {
    /// Another Veneer process is still applying.
    Busy,
}

impl fmt::Display for LockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LockError::Busy => f.write_str("another Veneer apply is still running"),
        }
    }
}

impl std::error::Error for LockError {}

/// Holds the lock until dropped.
pub struct ApplyGuard {
    #[cfg(windows)]
    handle: Option<isize>,
}

/// How long a caller waits for another apply to finish.
pub const DEFAULT_WAIT: Duration = Duration::from_secs(30);

#[cfg(windows)]
pub fn acquire(timeout: Duration) -> Result<ApplyGuard, LockError> {
    use windows::Win32::Foundation::{CloseHandle, WAIT_ABANDONED, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};
    use windows::core::w;

    // SAFETY: plain FFI with a constant name; the handle is closed in `Drop` or below.
    let Ok(mutex) = (unsafe { CreateMutexW(None, false, w!("Local\\Veneer.Apply")) }) else {
        // Cannot tell whether someone else applies: carry on rather than refuse to work.
        log::warn!("cannot create the apply mutex; applying without it");
        return Ok(ApplyGuard { handle: None });
    };
    let ms = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX);
    // SAFETY: waits on the handle created above.
    let r = unsafe { WaitForSingleObject(mutex, ms) };
    // An abandoned mutex means its owner died mid-apply; we own it now, and the engine's
    // capture-on-first-write keeps the snapshot safe.
    if r == WAIT_OBJECT_0 || r == WAIT_ABANDONED {
        Ok(ApplyGuard {
            handle: Some(mutex.0 as isize),
        })
    } else {
        // SAFETY: closing the handle we created.
        unsafe {
            let _ = CloseHandle(mutex);
        }
        Err(LockError::Busy)
    }
}

#[cfg(windows)]
impl Drop for ApplyGuard {
    fn drop(&mut self) {
        use windows::Win32::Foundation::{CloseHandle, HANDLE};
        use windows::Win32::System::Threading::ReleaseMutex;

        if let Some(h) = self.handle.take() {
            let handle = HANDLE(h as *mut _);
            // SAFETY: the handle is ours; the release only works on the owning thread, which is
            // where the guard is dropped by contract.
            unsafe {
                let _ = ReleaseMutex(handle);
                let _ = CloseHandle(handle);
            }
        }
    }
}

#[cfg(not(windows))]
pub fn acquire(_timeout: Duration) -> Result<ApplyGuard, LockError> {
    Ok(ApplyGuard {})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_free_lock_can_be_taken_again_after_release() {
        // Generous waits: the other test of this file holds the same system-wide mutex briefly.
        {
            let _first = acquire(Duration::from_secs(5)).expect("first");
        }
        let _b = acquire(Duration::from_secs(5)).expect("second");
    }

    #[cfg(windows)]
    #[test]
    fn a_held_lock_times_out_for_another_thread() {
        let held = acquire(Duration::from_secs(5)).expect("first");
        let other = std::thread::spawn(|| acquire(Duration::from_millis(100)).err());
        assert_eq!(other.join().unwrap(), Some(LockError::Busy));
        drop(held);
    }
}
