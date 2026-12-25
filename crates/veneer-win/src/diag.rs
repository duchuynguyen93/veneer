//! Read-only dumps for `veneer-probe`: everything Veneer reads or writes, in a form a human
//! can diff. Nothing here changes the system.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::mem::size_of;

use veneer_core::{Backend, Captured, SettingValue};
use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Shell::{ABM_GETTASKBARPOS, ABS_AUTOHIDE, APPBARDATA, SHAppBarMessage};
use windows::core::BOOL;
use windows_registry::{CURRENT_USER, Key, LOCAL_MACHINE, Type};

use crate::backend::{ALL_KEYS, WinBackend};
use crate::discovery::{edge_name, hex};
use crate::reg::{self, describe};
use crate::shell;
use crate::wallpaper::Desktop;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hive {
    Hkcu,
    Hklm,
}

impl Hive {
    fn root(self) -> &'static Key {
        match self {
            Hive::Hkcu => CURRENT_USER,
            Hive::Hklm => LOCAL_MACHINE,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Hive::Hkcu => "HKCU",
            Hive::Hklm => "HKLM",
        }
    }
}

/// Which values of a key are interesting.
#[derive(Clone, Copy, Debug)]
pub enum Filter {
    All,
    Prefixes(&'static [&'static str]),
    Names(&'static [&'static str]),
}

impl Filter {
    fn matches(self, name: &str) -> bool {
        match self {
            Filter::All => true,
            Filter::Prefixes(p) => p.iter().any(|p| name.starts_with(p)),
            Filter::Names(n) => n.iter().any(|n| n.eq_ignore_ascii_case(name)),
        }
    }
}

pub struct Watched {
    pub hive: Hive,
    pub path: &'static str,
    pub filter: Filter,
}

/// Every registry key `veneer-probe` looks at (the places Veneer writes, plus neighbours
/// that Windows Settings may also touch).
pub const WATCHED: &[Watched] = &[
    Watched {
        hive: Hive::Hkcu,
        path: reg::PERSONALIZE,
        filter: Filter::All,
    },
    Watched {
        hive: Hive::Hkcu,
        path: reg::DWM,
        filter: Filter::All,
    },
    Watched {
        hive: Hive::Hkcu,
        path: reg::ACCENT,
        filter: Filter::All,
    },
    Watched {
        hive: Hive::Hkcu,
        path: reg::ADVANCED,
        filter: Filter::Prefixes(&["Taskbar", "ShowTaskView", "Start_"]),
    },
    Watched {
        hive: Hive::Hkcu,
        path: reg::SEARCH,
        filter: Filter::Prefixes(&["SearchboxTaskbarMode"]),
    },
    Watched {
        hive: Hive::Hkcu,
        path: reg::DESKTOP,
        filter: Filter::Names(&[
            "WallPaper",
            "WallpaperStyle",
            "TileWallpaper",
            "AutoColorization",
        ]),
    },
    Watched {
        hive: Hive::Hkcu,
        path: r"Control Panel\Colors",
        filter: Filter::Names(&["Hilight", "HotTrackingColor"]),
    },
    Watched {
        hive: Hive::Hkcu,
        path: r"Software\Microsoft\Windows\CurrentVersion\Explorer\StuckRects3",
        filter: Filter::Names(&["Settings"]),
    },
    Watched {
        hive: Hive::Hkcu,
        path: reg::SPOTLIGHT,
        filter: Filter::All,
    },
    Watched {
        hive: Hive::Hkcu,
        path: reg::VENEER,
        filter: Filter::All,
    },
    Watched {
        hive: Hive::Hklm,
        path: r"SYSTEM\CurrentControlSet\Services\UCPD",
        filter: Filter::Names(&["Start"]),
    },
];

/// `REG_DWORD 0x00000001 (1)`, `REG_SZ "text"`, `REG_BINARY 0A 84 ...`.
fn show(v: &windows_registry::Value) -> String {
    match v.ty() {
        Type::U32 => match <[u8; 4]>::try_from(&v[..]) {
            Ok(b) => {
                let n = u32::from_le_bytes(b);
                format!("REG_DWORD 0x{n:08X} ({n})")
            }
            Err(_) => format!("REG_DWORD (bad length) {}", hex(v)),
        },
        Type::U64 => format!("REG_QWORD {}", hex(v)),
        Type::String => format!(
            "REG_SZ {:?}",
            String::try_from(v.clone()).unwrap_or_else(|_| hex(v))
        ),
        Type::ExpandString => format!(
            "REG_EXPAND_SZ {:?}",
            String::try_from(v.clone()).unwrap_or_else(|_| hex(v))
        ),
        Type::MultiString => format!("REG_MULTI_SZ {}", hex(v)),
        Type::Bytes => format!("REG_BINARY ({} bytes) {}", v.len(), hex(v)),
        Type::Other(n) => format!("type {n} {}", hex(v)),
    }
}

/// `"<hive>\<path>\<name>" -> "<type> <data>"` for one watched key. A missing key gives the
/// single entry `"<hive>\<path>" -> "(key does not exist)"`.
pub fn dump_key(w: &Watched) -> BTreeMap<String, String> {
    dump_key_with(w, w.filter)
}

/// Like [`dump_key`] but with `filter` instead of the watched key's own.
pub fn dump_key_with(w: &Watched, filter: Filter) -> BTreeMap<String, String> {
    let base = format!("{}\\{}", w.hive.name(), w.path);
    let mut out = BTreeMap::new();
    let key = match w.hive.root().open(w.path) {
        Ok(k) => k,
        Err(e) if reg::is_not_found(&e) => {
            out.insert(base, "(key does not exist)".to_string());
            return out;
        }
        Err(e) => {
            out.insert(base, format!("(cannot open: {})", describe(&e)));
            return out;
        }
    };
    match key.values() {
        Ok(values) => {
            for (name, value) in values {
                if filter.matches(&name) {
                    out.insert(format!("{base}\\{name}"), show(&value));
                }
            }
        }
        Err(e) => {
            out.insert(base, format!("(cannot list values: {})", describe(&e)));
        }
    }
    out
}

/// Values that are not in the registry but that Veneer also reads.
fn shell_state() -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let state = shell::appbar_state();
    out.insert(
        "ABM_GETSTATE".to_string(),
        format!("0x{state:08X} (autohide: {})", state & 1 != 0),
    );
    let flag = |c: Captured<SettingValue>| match c {
        Captured::Value(SettingValue::Bool(b)) => b.to_string(),
        Captured::Unreadable(e) => format!("(unreadable: {e})"),
        other => format!("{other:?}"),
    };
    out.insert(
        "SPI_GETCLIENTAREAANIMATION".to_string(),
        flag(shell::client_area_animation()),
    );
    out.insert(
        "SPI_GETANIMATION.iMinAnimate".to_string(),
        flag(shell::min_animate()),
    );
    out.insert(
        "SPI_GETHIGHCONTRAST".to_string(),
        shell::high_contrast().to_string(),
    );
    out
}

/// One line: which edge the shell says the taskbar is on, its rect and whether it auto-hides.
pub fn taskbar_position() -> String {
    let autohide = shell::appbar_state() & ABS_AUTOHIDE != 0;
    let mut abd = APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        ..Default::default()
    };
    // SAFETY: `abd` is a live APPBARDATA with `cbSize` set.
    if unsafe { SHAppBarMessage(ABM_GETTASKBARPOS, &mut abd) } == 0 {
        return format!("ABM_GETTASKBARPOS failed (returned 0); autohide: {autohide}");
    }
    let r = abd.rc;
    format!(
        "ABM_GETTASKBARPOS: edge {}, rect left={} top={} right={} bottom={} ({}x{}); autohide: {autohide}",
        edge_name(abd.uEdge),
        r.left,
        r.top,
        r.right,
        r.bottom,
        r.right - r.left,
        r.bottom - r.top
    )
}

/// Everything `veneer-probe diff` compares: every value of every watched key (the default
/// report's name filters would hide exactly the unknown values diff is there to find).
pub fn dump_all() -> BTreeMap<String, String> {
    let mut all = shell_state();
    for w in WATCHED {
        all.extend(dump_key_with(w, Filter::All));
    }
    all
}

/// Human-readable list of what differs between two dumps.
pub fn diff(before: &BTreeMap<String, String>, after: &BTreeMap<String, String>) -> Vec<String> {
    let mut lines = Vec::new();
    for (k, new) in after {
        match before.get(k) {
            Some(old) if old == new => {}
            Some(old) => lines.push(format!("CHANGED  {k}\n    was: {old}\n    now: {new}")),
            None => lines.push(format!("ADDED    {k}\n    now: {new}")),
        }
    }
    for (k, old) in before {
        if !after.contains_key(k) {
            lines.push(format!("REMOVED  {k}\n    was: {old}"));
        }
    }
    lines
}

/// `yyyyMMdd-HHmmss`, local time.
pub fn timestamp() -> String {
    // SAFETY: plain FFI call.
    let t = unsafe { GetLocalTime() };
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    )
}

/// A value of `HKLM\...\Windows NT\CurrentVersion` as text.
pub fn nt(name: &str) -> String {
    match reg::read_hklm(reg::NT_VERSION, name) {
        Captured::Value(SettingValue::Str(s)) => s,
        Captured::Value(SettingValue::Dword(n)) => n.to_string(),
        Captured::Absent => "(absent)".to_string(),
        other => format!("{other:?}"),
    }
}

/// One monitor, as `screens` sees it.
pub struct Screen {
    pub device: String,
    pub rect: RECT,
    /// `rect` minus what appbars such as the taskbar reserve.
    pub work: RECT,
    pub dpi: Option<(u32, u32)>,
}

unsafe extern "system" fn collect(h: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
    // SAFETY: `data` is the `Vec<Screen>` passed by `screens`, alive for the whole enumeration.
    let list = unsafe { &mut *(data.0 as *mut Vec<Screen>) };
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: `info` is a valid MONITORINFOEXW with `cbSize` set.
    if unsafe { GetMonitorInfoW(h, (&mut info as *mut MONITORINFOEXW).cast::<MONITORINFO>()) }
        .as_bool()
    {
        let (mut x, mut y) = (0u32, 0u32);
        // SAFETY: valid out pointers.
        let dpi = unsafe { GetDpiForMonitor(h, MDT_EFFECTIVE_DPI, &mut x, &mut y) }
            .ok()
            .map(|()| (x, y));
        let end = info.szDevice.iter().position(|&c| c == 0).unwrap_or(32);
        list.push(Screen {
            device: String::from_utf16_lossy(&info.szDevice[..end]),
            rect: info.monitorInfo.rcMonitor,
            work: info.monitorInfo.rcWork,
            dpi,
        });
    }
    BOOL(1)
}

pub fn screens() -> Vec<Screen> {
    let mut list: Vec<Screen> = Vec::new();
    // SAFETY: the callback only runs during this call and `list` outlives it.
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(collect),
            LPARAM(&mut list as *mut Vec<Screen> as isize),
        );
    }
    list
}

/// The default `veneer-probe` report. Must run on a thread that may use COM (the probe's main
/// thread, via `WinBackend::new`).
pub fn report() -> String {
    let mut out = String::new();
    let _ = writeln!(out, "== Windows ==");
    for name in [
        "ProductName",
        "EditionID",
        "DisplayVersion",
        "CurrentBuild",
        "UBR",
    ] {
        let _ = writeln!(out, "{name}: {}", nt(name));
    }

    let _ = writeln!(out, "\n== Registry ==");
    for w in WATCHED {
        for (k, v) in dump_key(w) {
            let _ = writeln!(out, "{k} = {v}");
        }
    }
    let ucpd = LOCAL_MACHINE
        .open(r"SYSTEM\CurrentControlSet\Services\UCPD")
        .is_ok();
    let _ = writeln!(out, "UCPD service key exists: {ucpd}");

    let _ = writeln!(out, "\n== Shell / SPI ==");
    for (k, v) in shell_state() {
        let _ = writeln!(out, "{k} = {v}");
    }
    let _ = writeln!(out, "{}", taskbar_position());

    let mut backend = WinBackend::new();
    let caps = backend.capabilities();
    let _ = writeln!(out, "\n== Capabilities (what Veneer's backend sees) ==");
    let _ = writeln!(
        out,
        "build {} ubr {} version {:?} supported {} high_contrast {}",
        caps.build,
        caps.ubr,
        caps.display_version,
        caps.supported(),
        caps.high_contrast
    );
    let _ = writeln!(out, "protected keys: {:?}", caps.protected);
    let _ = writeln!(out, "\nValues as Veneer reads them:");
    for key in ALL_KEYS {
        let _ = writeln!(out, "{key:?} = {:?}", backend.read(key));
    }
    let _ = writeln!(
        out,
        "Veneer marker (HKCU\\Software\\Veneer Applied): {}",
        backend.marker()
    );

    let _ = writeln!(out, "\n== IDesktopWallpaper ==");
    match Desktop::new() {
        Err(e) => {
            let _ = writeln!(out, "cannot create IDesktopWallpaper: {}", describe(&e));
        }
        Ok(d) => {
            let _ = writeln!(
                out,
                "status bits: {:?}",
                d.status_bits().map_err(|e| describe(&e))
            );
            let _ = writeln!(
                out,
                "position: {:?}",
                d.position().map_err(|e| describe(&e))
            );
            let _ = writeln!(
                out,
                "background colour: {:?}",
                d.background_color().map_err(|e| describe(&e))
            );
            match d.monitors() {
                Err(e) => {
                    let _ = writeln!(out, "monitors: {}", describe(&e));
                }
                Ok(list) => {
                    let _ = writeln!(out, "monitors: {}", list.len());
                    for m in list {
                        let _ = writeln!(
                            out,
                            "  {}\n    rect left={} top={} size={}x{} primary={}\n    wallpaper: {:?}",
                            m.id,
                            m.left,
                            m.top,
                            m.width,
                            m.height,
                            m.primary(),
                            d.wallpaper(&m.id).map_err(|e| describe(&e))
                        );
                    }
                }
            }
        }
    }
    let _ = writeln!(
        out,
        "wallpaper as Veneer reads it: {:?}",
        backend.read_wallpaper()
    );

    let _ = writeln!(out, "\n== Displays (DPI) ==");
    for s in screens() {
        let _ = writeln!(
            out,
            "{}: {}x{} at ({}, {}), effective DPI {:?}",
            s.device,
            s.rect.right - s.rect.left,
            s.rect.bottom - s.rect.top,
            s.rect.left,
            s.rect.top,
            s.dpi
        );
    }
    out
}
