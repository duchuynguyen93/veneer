//! `IDesktopWallpaper`: per-monitor wallpapers, position, background colour, slideshow state.

use veneer_core::{Rgb, SlideshowOriginal};
use windows::Win32::Foundation::COLORREF;
use windows::Win32::System::Com::IBindCtx;
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize,
};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    DESKTOP_SLIDESHOW_OPTIONS, DESKTOP_WALLPAPER_POSITION, DSS_SLIDESHOW, DesktopWallpaper,
    IDesktopWallpaper, SHCreateShellItemArrayFromIDLists, SHParseDisplayName, SIGDN_FILESYSPATH,
};
use windows::core::{Error, HSTRING, IUnknown, PCWSTR, PWSTR};

/// One attached monitor as `IDesktopWallpaper` sees it.
#[derive(Clone, Debug)]
pub struct DesktopMonitor {
    pub id: String,
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
}

impl DesktopMonitor {
    /// The primary monitor contains the point (0, 0).
    pub fn primary(&self) -> bool {
        self.left <= 0
            && self.top <= 0
            && i64::from(self.left) + i64::from(self.width) > 0
            && i64::from(self.top) + i64::from(self.height) > 0
    }
}

/// COM must be initialised on the calling thread; `ComGuard` does that and undoes it.
pub struct ComGuard {
    initialised: bool,
}

impl ComGuard {
    /// STA on the current thread. `RPC_E_CHANGED_MODE` (already MTA) is tolerated: COM is
    /// usable, we just must not uninitialise it.
    pub fn new() -> Self {
        // SAFETY: plain FFI call.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        ComGuard {
            initialised: hr.is_ok(),
        }
    }
}

impl Default for ComGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.initialised {
            // SAFETY: balances the successful `CoInitializeEx` in `new`.
            unsafe { CoUninitialize() };
        }
    }
}

/// Takes ownership of a COM-allocated string.
fn take(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: `p` is a NUL-terminated string allocated by COM; freed exactly once here.
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    }
}

pub struct Desktop {
    wp: IDesktopWallpaper,
}

impl Desktop {
    pub fn new() -> Result<Self, Error> {
        // SAFETY: COM is initialised by the owner of this thread (`ComGuard`).
        let wp: IDesktopWallpaper =
            unsafe { CoCreateInstance(&DesktopWallpaper, None::<&IUnknown>, CLSCTX_ALL)? };
        Ok(Desktop { wp })
    }

    /// Attached monitors with their physical rectangle. Paths that have no rectangle
    /// (disconnected) are left out.
    pub fn monitors(&self) -> Result<Vec<DesktopMonitor>, Error> {
        // SAFETY: all calls are plain COM method calls on a live interface.
        unsafe {
            let count = self.wp.GetMonitorDevicePathCount()?;
            let mut out = Vec::new();
            for i in 0..count {
                let id = take(self.wp.GetMonitorDevicePathAt(i)?);
                let Ok(rc) = self.wp.GetMonitorRECT(&HSTRING::from(id.as_str())) else {
                    continue;
                };
                out.push(DesktopMonitor {
                    id,
                    left: rc.left,
                    top: rc.top,
                    width: (rc.right - rc.left).max(0) as u32,
                    height: (rc.bottom - rc.top).max(0) as u32,
                });
            }
            Ok(out)
        }
    }

    /// The picture path of one monitor; empty for a solid colour.
    pub fn wallpaper(&self, monitor_id: &str) -> Result<String, Error> {
        // SAFETY: plain COM call; the returned string is freed by `take`.
        unsafe { Ok(take(self.wp.GetWallpaper(&HSTRING::from(monitor_id))?)) }
    }

    /// Sets one monitor's wallpaper, or every monitor's when `monitor_id` is `None`.
    pub fn set_wallpaper(&self, monitor_id: Option<&str>, path: &str) -> Result<(), Error> {
        let path = HSTRING::from(path);
        // SAFETY: plain COM call; both strings outlive it.
        unsafe {
            match monitor_id {
                Some(id) => self.wp.SetWallpaper(&HSTRING::from(id), &path),
                None => self.wp.SetWallpaper(PCWSTR::null(), &path),
            }
        }
    }

    pub fn position(&self) -> Result<u32, Error> {
        // SAFETY: plain COM call.
        unsafe { self.wp.GetPosition().map(|p| p.0 as u32) }
    }

    pub fn set_position(&self, position: u32) -> Result<(), Error> {
        // SAFETY: plain COM call.
        unsafe {
            self.wp
                .SetPosition(DESKTOP_WALLPAPER_POSITION(position as i32))
        }
    }

    pub fn background_color(&self) -> Result<Rgb, Error> {
        // SAFETY: plain COM call. COLORREF is 0x00BBGGRR.
        let c = unsafe { self.wp.GetBackgroundColor()? }.0;
        Ok(Rgb(c as u8, (c >> 8) as u8, (c >> 16) as u8))
    }

    pub fn set_background_color(&self, c: Rgb) -> Result<(), Error> {
        let packed = u32::from(c.0) | (u32::from(c.1) << 8) | (u32::from(c.2) << 16);
        // SAFETY: plain COM call.
        unsafe { self.wp.SetBackgroundColor(COLORREF(packed)) }
    }

    /// Raw `DESKTOP_SLIDESHOW_STATE` bits.
    pub fn status_bits(&self) -> Result<i32, Error> {
        // SAFETY: plain COM call.
        unsafe { self.wp.GetStatus().map(|s| s.0) }
    }

    pub fn is_slideshow(&self) -> Result<bool, Error> {
        Ok(self.status_bits()? & DSS_SLIDESHOW.0 != 0)
    }

    /// The folders or pictures the slideshow draws from, and its options.
    pub fn slideshow(&self) -> Result<SlideshowOriginal, Error> {
        // SAFETY: plain COM calls on live interfaces; the path strings are freed by `take`.
        unsafe {
            let items = self.wp.GetSlideshow()?;
            let mut paths = Vec::new();
            for i in 0..items.GetCount()? {
                let item = items.GetItemAt(i)?;
                paths.push(take(item.GetDisplayName(SIGDN_FILESYSPATH)?));
            }
            let mut options = DESKTOP_SLIDESHOW_OPTIONS(0);
            let mut tick = 0u32;
            self.wp.GetSlideshowOptions(&mut options, &mut tick)?;
            Ok(SlideshowOriginal {
                paths,
                options: options.0 as u32,
                tick_ms: tick,
            })
        }
    }

    /// Switches the slideshow back on with these sources and options.
    pub fn set_slideshow(&self, slideshow: &SlideshowOriginal) -> Result<(), Error> {
        let mut pidls: Vec<*mut ITEMIDLIST> = Vec::new();
        let result = (|| {
            for path in &slideshow.paths {
                let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
                // SAFETY: `pidl` receives a COM-allocated list, freed below.
                unsafe {
                    SHParseDisplayName(
                        &HSTRING::from(path.as_str()),
                        None::<&IBindCtx>,
                        &mut pidl,
                        0,
                        None,
                    )?;
                }
                pidls.push(pidl);
            }
            let list: Vec<*const ITEMIDLIST> = pidls.iter().map(|p| p.cast_const()).collect();
            // SAFETY: the lists in `list` stay alive until after both calls.
            unsafe {
                let items = SHCreateShellItemArrayFromIDLists(&list)?;
                self.wp.SetSlideshow(&items)?;
                self.wp.SetSlideshowOptions(
                    DESKTOP_SLIDESHOW_OPTIONS(slideshow.options as i32),
                    slideshow.tick_ms,
                )
            }
        })();
        for pidl in pidls {
            // SAFETY: each list came from `SHParseDisplayName` and is freed exactly once.
            unsafe { CoTaskMemFree(Some(pidl as *const _)) };
        }
        result
    }
}
