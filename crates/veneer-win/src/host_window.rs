//! A plain captioned window on its own thread, for tests that style "another app's" window.
//! Only built with the `testing` feature.

use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, MSG,
    PostQuitMessage, RegisterClassW, SW_SHOW, ShowWindow, TranslateMessage, WM_DESTROY, WNDCLASSW,
    WS_OVERLAPPEDWINDOW,
};
use windows::core::w;

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_DESTROY {
        // SAFETY: ends this thread's message loop.
        unsafe { PostQuitMessage(0) };
        return LRESULT(0);
    }
    // SAFETY: forwarding the unhandled message with its own arguments.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

/// A visible top-level window with a title bar; closed (and its thread joined) on drop.
pub struct HostWindow {
    raw: isize,
    thread: Option<JoinHandle<()>>,
}

impl HostWindow {
    pub fn new() -> HostWindow {
        let (tx, rx) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            // SAFETY: a self-contained window and message loop on this thread.
            unsafe {
                let instance = GetModuleHandleW(None).unwrap_or_default();
                let class = w!("VeneerTestHost");
                let wc = WNDCLASSW {
                    lpfnWndProc: Some(proc),
                    hInstance: instance.into(),
                    lpszClassName: class,
                    ..Default::default()
                };
                RegisterClassW(&wc);
                let hwnd = CreateWindowExW(
                    Default::default(),
                    class,
                    w!("Veneer test host"),
                    WS_OVERLAPPEDWINDOW,
                    CW_USEDEFAULT,
                    CW_USEDEFAULT,
                    480,
                    320,
                    None,
                    None,
                    Some(instance.into()),
                    None,
                )
                .expect("CreateWindowExW");
                let _ = ShowWindow(hwnd, SW_SHOW);
                tx.send(hwnd.0 as isize).unwrap();
                let mut msg = MSG::default();
                while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        });
        let raw = rx
            .recv_timeout(Duration::from_secs(10))
            .expect("the host window did not come up");
        HostWindow {
            raw,
            thread: Some(thread),
        }
    }

    pub fn hwnd(&self) -> HWND {
        crate::window_style::hwnd_of(self.raw)
    }
}

impl Default for HostWindow {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for HostWindow {
    fn drop(&mut self) {
        // `DestroyWindow` only works from the owning thread, so ask it to close.
        // SAFETY: posting to a window handle is always safe.
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                Some(self.hwnd()),
                windows::Win32::UI::WindowsAndMessaging::WM_CLOSE,
                WPARAM(0),
                LPARAM(0),
            );
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
