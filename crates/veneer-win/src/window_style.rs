//! The Win32 half of window styling: reading what a window is, and setting or resetting its DWM
//! attributes. The decisions live in `veneer_core::window_style`.

use std::ffi::c_void;

use veneer_core::WindowInfo;
use veneer_core::window_style::{
    DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DwmValues, Prior, exe_key, may_have_title_bar,
};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{
    DWMWINDOWATTRIBUTE, DwmGetWindowAttribute, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GA_PARENT, GA_ROOT, GWL_EXSTYLE, GWL_STYLE, GetAncestor, GetClassNameW,
    GetDesktopWindow, GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId, IsWindow,
    IsWindowVisible, IsZoomed,
};
use windows::core::{BOOL, HRESULT, PWSTR};

/// Sets one 4-byte DWM attribute.
pub fn set_attribute(hwnd: HWND, attr: u32, value: u32) -> windows::core::Result<()> {
    // SAFETY: `value` is a live u32 and the size passed is its size.
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(attr as i32),
            (&value as *const u32).cast::<c_void>(),
            4,
        )
    }
}

/// Reads one 4-byte DWM attribute. Windows refuses the colour attributes (E_INVALIDARG).
pub fn get_attribute(hwnd: HWND, attr: u32) -> windows::core::Result<u32> {
    let mut value = 0u32;
    // SAFETY: `value` is a live u32 and the size passed is its size.
    unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(attr as i32),
            (&mut value as *mut u32).cast::<c_void>(),
            4,
        )?;
    }
    Ok(value)
}

/// Sets every attribute in `values`; returns the ones Windows refused as `(attribute, HRESULT)`.
pub fn apply_values(hwnd: HWND, values: &DwmValues) -> Vec<(u32, HRESULT)> {
    values
        .attributes()
        .into_iter()
        .filter_map(|(attr, v)| set_attribute(hwnd, attr, v).err().map(|e| (attr, e.code())))
        .collect()
}

/// What `hwnd` carries now, for the attributes Windows lets us read. Called once per window,
/// right before the first write.
pub fn read_prior(hwnd: HWND) -> Prior {
    Prior {
        dark: get_attribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE).ok(),
        corner: get_attribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE).ok(),
        backdrop: get_attribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE).ok(),
    }
}

/// Whether `hwnd` is worth asking the process about: a visible, real top-level window with a
/// title bar. Reads two window longs and one ancestor; every window the hook sees pays this, so
/// it stays cheap. Anything it refuses `should_style` refuses too.
pub fn may_be_styled(hwnd: HWND) -> bool {
    // SAFETY: plain FFI on a window handle; every call tolerates a handle that has gone.
    unsafe {
        GetAncestor(hwnd, GA_ROOT) == hwnd
            && IsWindowVisible(hwnd).as_bool()
            && may_have_title_bar(
                GetWindowLongPtrW(hwnd, GWL_STYLE) as u32,
                GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32,
            )
    }
}

/// Whether `hwnd` still names a window.
pub fn is_window(hwnd: HWND) -> bool {
    // SAFETY: `IsWindow` accepts any handle value.
    unsafe { IsWindow(Some(hwnd)) }.as_bool()
}

/// File name of the executable of process `pid`; empty when Windows will not tell (protected or
/// elevated processes).
pub fn exe_name_of(pid: u32) -> String {
    // SAFETY: plain FFI; the handle is closed before returning.
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_FORMAT(0),
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(process);
        if !ok {
            return String::new();
        }
        exe_key(&String::from_utf16_lossy(&buf[..len as usize]))
    }
}

/// Everything `should_style` needs to know about `hwnd`.
pub fn window_info(hwnd: HWND, own_pid: u32) -> WindowInfo {
    window_info_with(hwnd, own_pid, exe_name_of)
}

/// [`window_info`] with the executable lookup supplied (the agent caches it per process).
pub fn window_info_with(
    hwnd: HWND,
    own_pid: u32,
    mut exe_of: impl FnMut(u32) -> String,
) -> WindowInfo {
    // SAFETY: plain FFI on a window handle; every call tolerates a handle that has gone.
    unsafe {
        let mut class = [0u16; 256];
        let n = GetClassNameW(hwnd, &mut class).max(0) as usize;
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let mut rect = RECT::default();
        let have_rect = GetWindowRect(hwnd, &mut rect).is_ok();
        let mut monitor = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let have_monitor = GetMonitorInfoW(
            MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST),
            &mut monitor,
        )
        .as_bool();
        // A maximized window sticks out a few pixels past the screen (and covers all of it
        // when the taskbar hides itself) but is not "full screen": it keeps its title bar.
        let covers_monitor = have_rect
            && have_monitor
            && !IsZoomed(hwnd).as_bool()
            && rect.left <= monitor.rcMonitor.left
            && rect.top <= monitor.rcMonitor.top
            && rect.right >= monitor.rcMonitor.right
            && rect.bottom >= monitor.rcMonitor.bottom;
        WindowInfo {
            class: String::from_utf16_lossy(&class[..n]),
            exe_name: if pid == own_pid {
                String::new()
            } else {
                exe_of(pid)
            },
            style: GetWindowLongPtrW(hwnd, GWL_STYLE) as u32,
            ex_style: GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32,
            visible: IsWindowVisible(hwnd).as_bool(),
            is_top_level: GetAncestor(hwnd, GA_PARENT) == GetDesktopWindow(),
            covers_monitor,
            own_process: pid == own_pid,
        }
    }
}

unsafe extern "system" fn collect(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: `lparam` is the `&mut Vec<isize>` passed by `top_level_windows`.
    let list = unsafe { &mut *(lparam.0 as *mut Vec<isize>) };
    list.push(hwnd.0 as isize);
    BOOL(1)
}

/// Every top-level window, as raw handle values.
pub fn top_level_windows() -> Vec<isize> {
    let mut list: Vec<isize> = Vec::new();
    // SAFETY: the callback only runs during this call, while `list` is alive.
    unsafe {
        let _ = EnumWindows(
            Some(collect),
            LPARAM((&mut list as *mut Vec<isize>) as isize),
        );
    }
    list
}

/// A raw handle value back as an `HWND`.
pub fn hwnd_of(raw: isize) -> HWND {
    HWND(raw as *mut c_void)
}
