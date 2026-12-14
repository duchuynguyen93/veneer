//! Shell and user32 calls: auto-hide, animation flags, broadcasts, Explorer restart, DPI.

use std::ffi::c_void;
use std::mem::size_of;
use std::time::{Duration, Instant};

use veneer_core::{Captured, SettingValue};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WAIT_OBJECT_0, WPARAM};
use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
use windows::Win32::System::Threading::{
    CreateProcessW, OpenProcess, PROCESS_CREATION_FLAGS, PROCESS_INFORMATION, PROCESS_SYNCHRONIZE,
    PROCESS_TERMINATE, STARTUPINFOW, TerminateProcess, WaitForSingleObject,
};
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Shell::{
    ABM_GETSTATE, ABM_SETSTATE, ABS_AUTOHIDE, APPBARDATA, SHAppBarMessage, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ANIMATIONINFO, FindWindowW, GetWindowThreadProcessId, HWND_BROADCAST, PostMessageW,
    SMTO_ABORTIFHUNG, SPI_GETANIMATION, SPI_GETCLIENTAREAANIMATION, SPI_GETHIGHCONTRAST,
    SPI_SETANIMATION, SPI_SETCLIENTAREAANIMATION, SPI_SETCURSORS, SPIF_SENDCHANGE,
    SPIF_UPDATEINIFILE, SW_SHOWNORMAL, SYSTEM_PARAMETERS_INFO_ACTION,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SendMessageTimeoutW, WM_SETTINGCHANGE, WM_USER,
};
use windows::core::{BOOL, Error, HSTRING, PCWSTR, PWSTR, w};

use crate::reg::describe;

fn spi_get(
    action: SYSTEM_PARAMETERS_INFO_ACTION,
    ui_param: u32,
    data: *mut c_void,
) -> Result<(), Error> {
    // SAFETY: `data` points at a live value of the type `action` expects (callers below).
    unsafe {
        windows::Win32::UI::WindowsAndMessaging::SystemParametersInfoW(
            action,
            ui_param,
            Some(data),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
}

fn spi_set(
    action: SYSTEM_PARAMETERS_INFO_ACTION,
    ui_param: u32,
    data: *mut c_void,
) -> Result<(), Error> {
    // SAFETY: as in `spi_get`; the flags persist the change and notify other windows.
    unsafe {
        windows::Win32::UI::WindowsAndMessaging::SystemParametersInfoW(
            action,
            ui_param,
            Some(data),
            SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
        )
    }
}

/// `SPI_SETCURSORS`: reloads the cursors from the registry and tells running programs.
pub fn reload_cursors() -> Result<(), Error> {
    // SAFETY: SPI_SETCURSORS takes no data.
    unsafe {
        windows::Win32::UI::WindowsAndMessaging::SystemParametersInfoW(
            SPI_SETCURSORS,
            0,
            None,
            SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
        )
    }
}

/// `SPI_GETCLIENTAREAANIMATION`.
pub fn client_area_animation() -> Captured<SettingValue> {
    let mut on = BOOL(0);
    match spi_get(SPI_GETCLIENTAREAANIMATION, 0, (&mut on as *mut BOOL).cast()) {
        Ok(()) => Captured::Value(SettingValue::Bool(on.as_bool())),
        Err(e) => Captured::Unreadable(describe(&e)),
    }
}

pub fn set_client_area_animation(on: bool) -> Result<(), Error> {
    // For this action the BOOL is passed in the pointer argument itself.
    spi_set(
        SPI_SETCLIENTAREAANIMATION,
        0,
        usize::from(on) as *mut c_void,
    )
}

/// `SPI_GETANIMATION` (`ANIMATIONINFO.iMinAnimate`).
pub fn min_animate() -> Captured<SettingValue> {
    let mut info = ANIMATIONINFO {
        cbSize: size_of::<ANIMATIONINFO>() as u32,
        iMinAnimate: 0,
    };
    match spi_get(
        SPI_GETANIMATION,
        info.cbSize,
        (&mut info as *mut ANIMATIONINFO).cast(),
    ) {
        Ok(()) => Captured::Value(SettingValue::Bool(info.iMinAnimate != 0)),
        Err(e) => Captured::Unreadable(describe(&e)),
    }
}

pub fn set_min_animate(on: bool) -> Result<(), Error> {
    let mut info = ANIMATIONINFO {
        cbSize: size_of::<ANIMATIONINFO>() as u32,
        iMinAnimate: i32::from(on),
    };
    spi_set(
        SPI_SETANIMATION,
        info.cbSize,
        (&mut info as *mut ANIMATIONINFO).cast(),
    )
}

pub fn high_contrast() -> bool {
    let mut hc = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    spi_get(
        SPI_GETHIGHCONTRAST,
        hc.cbSize,
        (&mut hc as *mut HIGHCONTRASTW).cast(),
    )
    .is_ok()
        && hc.dwFlags.contains(HCF_HIGHCONTRASTON)
}

fn tray_window() -> Option<HWND> {
    // SAFETY: plain FFI call with a static class name.
    unsafe { FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) }
        .ok()
        .filter(|h| !h.is_invalid())
}

fn appbar_data() -> APPBARDATA {
    APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        hWnd: tray_window().unwrap_or_default(),
        ..Default::default()
    }
}

/// Raw `ABM_GETSTATE` bits (`ABS_AUTOHIDE`, `ABS_ALWAYSONTOP`).
pub fn appbar_state() -> u32 {
    let mut abd = appbar_data();
    // SAFETY: `abd` is a valid APPBARDATA with `cbSize` set.
    unsafe { SHAppBarMessage(ABM_GETSTATE, &mut abd) as u32 }
}

pub fn autohide() -> Captured<SettingValue> {
    Captured::Value(SettingValue::Bool(appbar_state() & ABS_AUTOHIDE != 0))
}

pub fn set_autohide(on: bool) -> Result<(), Error> {
    let state = appbar_state();
    let next = if on {
        state | ABS_AUTOHIDE
    } else {
        state & !ABS_AUTOHIDE
    };
    let mut abd = appbar_data();
    abd.lParam = LPARAM(next as isize);
    // SAFETY: as in `appbar_state`; ABM_SETSTATE reads the new state from `lParam`.
    unsafe { SHAppBarMessage(ABM_SETSTATE, &mut abd) };
    // The call has no return value to check; read back to find out whether it took.
    if ((appbar_state() & ABS_AUTOHIDE) != 0) == on {
        Ok(())
    } else {
        Err(Error::from_hresult(windows::core::HRESULT(
            0x8000_4005_u32 as i32, // E_FAIL
        )))
    }
}

/// Tells running programs that theme and taskbar settings changed. Never `SendMessageW`:
/// a hung window would hang us. Each send waits at most one second.
pub fn broadcast_setting_change() {
    for topic in [
        w!("ImmersiveColorSet"),
        w!("TraySettings"),
        w!("WindowsThemeElement"),
    ] {
        let mut result = 0usize;
        // SAFETY: `topic` is a static NUL-terminated wide string that outlives the call.
        unsafe {
            SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_SETTINGCHANGE,
                WPARAM(0),
                LPARAM(topic.as_ptr() as isize),
                SMTO_ABORTIFHUNG,
                1000,
                Some(&mut result),
            );
        }
    }
}

/// Quits Explorer gracefully (the undocumented `WM_USER + 436` the Start menu's "Exit
/// Explorer" uses), force-kills it after 5 s, and starts it again unless Windows already did.
pub fn restart_explorer() -> Result<(), String> {
    if let Some(tray) = tray_window() {
        let mut pid = 0u32;
        // SAFETY: `pid` is a valid out pointer.
        unsafe { GetWindowThreadProcessId(tray, Some(&mut pid)) };
        // SAFETY: plain FFI calls; the handle is closed below.
        let process = unsafe { OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, pid) }
            .map_err(|e| format!("cannot open Explorer: {}", describe(&e)))?;
        // SAFETY: `process` is a valid handle until `CloseHandle`.
        unsafe {
            let _ = PostMessageW(Some(tray), WM_USER + 436, WPARAM(0), LPARAM(0));
            if WaitForSingleObject(process, 5000) != WAIT_OBJECT_0 {
                let _ = TerminateProcess(process, 1);
                let _ = WaitForSingleObject(process, 2000);
            }
            let _ = CloseHandle(process);
        }
    }
    // Windows often restarts the shell by itself; give it a moment before starting another.
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        if tray_window().is_some() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let mut cmd: Vec<u16> = "explorer.exe\0".encode_utf16().collect();
    let startup = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        ..Default::default()
    };
    let mut info = PROCESS_INFORMATION::default();
    // SAFETY: `cmd` is a mutable NUL-terminated buffer, `startup`/`info` are valid for the call.
    unsafe {
        CreateProcessW(
            PCWSTR::null(),
            Some(PWSTR(cmd.as_mut_ptr())),
            None,
            None,
            false,
            PROCESS_CREATION_FLAGS(0),
            None,
            PCWSTR::null(),
            &startup,
            &mut info,
        )
        .map_err(|e| format!("cannot start Explorer: {}", describe(&e)))?;
        let _ = CloseHandle(info.hProcess);
        let _ = CloseHandle(info.hThread);
    }
    Ok(())
}

/// Per-monitor DPI awareness, so monitor sizes are physical pixels. Already set (manifest,
/// another call) is fine.
pub fn set_dpi_awareness() {
    // SAFETY: plain FFI call.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

/// Lets a GUI-subsystem exe print to the console it was started from.
pub fn attach_parent_console() {
    // SAFETY: plain FFI call; failure (no parent console) is fine.
    let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}

/// Opens a URI such as `ms-settings:taskbar`.
pub fn open_uri(uri: &str) {
    let uri = HSTRING::from(uri);
    // SAFETY: `uri` outlives the call.
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &uri,
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}
