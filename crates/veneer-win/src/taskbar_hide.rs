//! Hides the Windows taskbar without putting anything inside Explorer, and gives it back.
//!
//! The taskbar is set to auto-hide (so it reserves no room) and its windows are hidden. Before
//! the first change the original state goes into a note file: while the note exists there is
//! something to give back, and any process can do that with [`restore`].

use std::ffi::c_void;
use std::io;
use std::mem::size_of;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread::sleep;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Shell::{ABM_SETSTATE, APPBARDATA, SHAppBarMessage};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetCursorPos, GetWindowRect, GetWindowThreadProcessId,
    IsWindowVisible, SW_HIDE, SW_SHOWNA, ShowWindow, ShowWindowAsync,
};
use windows::core::{BOOL, PWSTR};

use crate::hide_plan::{
    ALWAYS_ON_TOP, AUTOHIDE, BarView, Rect, decode, encode, is_explorer, is_taskbar_class,
    looks_stuck, restore_state,
};
use crate::shell;

/// Keeps a `cover` on one thread from landing after a `restore` on another, which would leave
/// the taskbar hidden with no note.
static LOCK: Mutex<()> = Mutex::new(());

/// How long [`hide`] keeps hiding. Explorer reacts to the auto-hide change a moment after the
/// call returns and shows the taskbar again (seen on the CI runners after about 20 ms).
const EXPLORER_REACTS: Duration = Duration::from_millis(500);

/// How long [`restore`] keeps showing the taskbar, in case a hide sent earlier arrives late.
const LATE_HIDE: Duration = Duration::from_millis(300);

fn lock() -> MutexGuard<'static, ()> {
    LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `%LOCALAPPDATA%\veneer\probe`, created if missing.
pub fn probe_dir() -> io::Result<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "LOCALAPPDATA is not set"))?;
    let dir = PathBuf::from(base).join("veneer").join("probe");
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

pub fn note_path() -> io::Result<PathBuf> {
    Ok(probe_dir()?.join("taskbar-hidden.txt"))
}

/// Whether there is a taskbar state to give back.
pub fn note_exists() -> bool {
    note_path().is_ok_and(|p| p.exists())
}

/// The noted original state; `None` when there is no note or it is unreadable.
pub fn noted_state() -> Option<u32> {
    decode(&std::fs::read_to_string(note_path().ok()?).ok()?)
}

fn class_of(hwnd: HWND) -> String {
    let mut buf = [0u16; 64];
    // SAFETY: `buf` is writable for its whole length. A window that is gone gives 0.
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..len.max(0) as usize])
}

fn image_path(pid: u32) -> Option<String> {
    // SAFETY: plain FFI call; the handle is closed below.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: `process` is open, `buf` holds `len` characters and `len` is a valid pointer.
    let result = unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
    };
    // SAFETY: `process` was opened above and is closed once.
    unsafe {
        let _ = CloseHandle(process);
    }
    result.ok()?;
    Some(String::from_utf16_lossy(&buf[..len as usize]))
}

/// The window's class if it is one of Explorer's taskbars. Other programs may use the same
/// class names, so the owning process decides.
pub fn explorer_bar_class(hwnd: HWND) -> Option<String> {
    let class = class_of(hwnd);
    if !is_taskbar_class(&class) {
        return None;
    }
    let mut pid = 0u32;
    // SAFETY: `pid` is a valid out pointer.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if pid == 0 || pid == std::process::id() {
        return None;
    }
    is_explorer(&image_path(pid)?).then_some(class)
}

unsafe extern "system" fn collect(hwnd: HWND, data: LPARAM) -> BOOL {
    // SAFETY: `data` is the `Vec<HWND>` passed by `explorer_bars`, alive for the whole
    // enumeration.
    let list = unsafe { &mut *(data.0 as *mut Vec<HWND>) };
    list.push(hwnd);
    BOOL(1)
}

/// Explorer's taskbar windows, the primary one first.
pub fn explorer_bars() -> Vec<HWND> {
    let mut all: Vec<HWND> = Vec::new();
    // SAFETY: the callback only runs during this call and `all` outlives it.
    let _ = unsafe { EnumWindows(Some(collect), LPARAM(&mut all as *mut Vec<HWND> as isize)) };
    let mut bars: Vec<(bool, HWND)> = all
        .into_iter()
        .filter_map(|h| explorer_bar_class(h).map(|c| (c != "Shell_TrayWnd", h)))
        .collect();
    bars.sort_by_key(|&(secondary, _)| secondary);
    bars.into_iter().map(|(_, h)| h).collect()
}

pub fn is_visible(hwnd: HWND) -> bool {
    // SAFETY: plain FFI call; an invalid window gives false.
    unsafe { IsWindowVisible(hwnd) }.as_bool()
}

/// Whether there is a taskbar and every one of them is invisible.
pub fn is_hidden_now() -> bool {
    let bars = explorer_bars();
    !bars.is_empty() && !bars.into_iter().any(is_visible)
}

/// Whether there is a taskbar and every one of them is visible.
pub fn is_shown_now() -> bool {
    let bars = explorer_bars();
    !bars.is_empty() && bars.into_iter().all(is_visible)
}

/// One line for a report: each taskbar, the appbar state and whether the note exists.
pub fn describe() -> String {
    let bars: Vec<String> = explorer_bars()
        .into_iter()
        .map(|h| {
            format!(
                "{} {:?} visible={}",
                class_of(h),
                h.0 as *const c_void,
                is_visible(h)
            )
        })
        .collect();
    format!(
        "{} taskbar(s) [{}], ABM_GETSTATE={}, note present={}",
        bars.len(),
        bars.join(", "),
        shell::appbar_state(),
        note_exists()
    )
}

fn set_state(bar: HWND, state: u32) {
    let mut abd = APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        hWnd: bar,
        lParam: LPARAM(state as isize),
        ..Default::default()
    };
    // SAFETY: `abd` is a valid APPBARDATA with `cbSize` set; ABM_SETSTATE reads `lParam`.
    unsafe { SHAppBarMessage(ABM_SETSTATE, &mut abd) };
}

/// Writes the note (if there is none yet), turns auto-hide on and hides the taskbars. Takes
/// half a second, to outlast Explorer's own reaction.
pub fn hide() -> io::Result<()> {
    let _guard = lock();
    let bars = explorer_bars();
    let Some(&first) = bars.first() else {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "no Explorer taskbar",
        ));
    };
    let note = note_path()?;
    if !note.try_exists()? {
        let tmp = note.with_extension("tmp");
        std::fs::write(&tmp, encode(shell::appbar_state()))?;
        std::fs::rename(&tmp, &note)?;
    }
    set_state(first, AUTOHIDE);
    let start = Instant::now();
    while start.elapsed() < EXPLORER_REACTS {
        cover_locked();
        sleep(Duration::from_millis(20));
    }
    Ok(())
}

fn cover_locked() -> usize {
    if !note_exists() {
        return 0;
    }
    let mut asked = 0;
    for bar in explorer_bars() {
        if is_visible(bar) {
            // Async: a hung Explorer must not hang us.
            // SAFETY: plain FFI call; a window that is gone is ignored.
            unsafe {
                let _ = ShowWindowAsync(bar, SW_HIDE);
            }
            asked += 1;
        }
    }
    asked
}

/// Hides any taskbar that is showing, only while the note exists. Returns how many it asked to
/// hide.
pub fn cover() -> usize {
    let _guard = lock();
    cover_locked()
}

/// After an Explorer restart: auto-hide on again, then [`cover`].
pub fn cover_again() {
    let _guard = lock();
    if !note_exists() {
        return;
    }
    if let Some(&first) = explorer_bars().first() {
        set_state(first, AUTOHIDE);
        cover_locked();
    }
}

/// Gives the taskbar back. Safe to call at any time, from any process. `false` means there is
/// still something to give back (Explorer is down, or the note cannot be removed).
pub fn restore() -> bool {
    let _guard = lock();
    let Ok(note) = note_path() else {
        return false;
    };
    let text = match std::fs::read_to_string(&note) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return true,
        read => read.ok(),
    };
    let state = restore_state(text.as_deref().and_then(decode));
    let bars = explorer_bars();
    let Some(&first) = bars.first() else {
        return false;
    };
    // The note goes first, so that nothing hides the taskbar again.
    match std::fs::remove_file(&note) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return false,
        _ => {}
    }
    for &bar in &bars {
        // SAFETY: plain FFI call; SW_SHOWNA shows without taking focus.
        unsafe {
            let _ = ShowWindow(bar, SW_SHOWNA);
        }
    }
    set_state(first, state);
    // A `ShowWindowAsync(SW_HIDE)` sent just before can still land after the show above and
    // leave the taskbar hidden with no note. Keep showing for a moment.
    let start = Instant::now();
    while start.elapsed() < LATE_HIDE {
        sleep(Duration::from_millis(50));
        for &bar in &bars {
            if !is_visible(bar) {
                // SAFETY: plain FFI call; SW_SHOWNA shows without taking focus.
                unsafe {
                    let _ = ShowWindow(bar, SW_SHOWNA);
                }
            }
        }
    }
    true
}

fn rect(r: RECT) -> Rect {
    Rect {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

fn view(bar: HWND) -> Option<BarView> {
    let mut window = RECT::default();
    // SAFETY: valid out pointer.
    unsafe { GetWindowRect(bar, &mut window) }.ok()?;
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` is a valid MONITORINFO with `cbSize` set.
    let ok =
        unsafe { GetMonitorInfoW(MonitorFromWindow(bar, MONITOR_DEFAULTTONEAREST), &mut info) };
    if !ok.as_bool() {
        return None;
    }
    let mut cursor = POINT::default();
    // SAFETY: valid out pointer.
    unsafe { GetCursorPos(&mut cursor) }.ok()?;
    Some(BarView {
        state: shell::appbar_state(),
        note_present: note_exists(),
        visible: is_visible(bar),
        bar: rect(window),
        monitor: rect(info.rcMonitor),
        cursor: (cursor.x, cursor.y),
    })
}

/// An auto-hide taskbar that was given back can stay in view. Turning auto-hide off and on
/// once makes it slide out. Returns whether it had to.
pub fn settle() -> bool {
    let _guard = lock();
    let bars = explorer_bars();
    let Some(&first) = bars.first() else {
        return false;
    };
    if !bars.iter().any(|&b| view(b).is_some_and(looks_stuck)) {
        return false;
    }
    let original = shell::appbar_state();
    set_state(first, ALWAYS_ON_TOP);
    set_state(first, original);
    true
}
