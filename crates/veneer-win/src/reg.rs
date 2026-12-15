//! Registry access and the table of which `SettingKey` lives where.

use veneer_core::{BackendError, Captured, SettingKey, SettingValue};
use windows::core::Error;
use windows_registry::{CURRENT_USER, Key, LOCAL_MACHINE, Type, Value};

pub const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
pub const DWM: &str = r"Software\Microsoft\Windows\DWM";
pub const ACCENT: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent";
pub const DESKTOP: &str = r"Control Panel\Desktop";
pub const ADVANCED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
pub const SEARCH: &str = r"Software\Microsoft\Windows\CurrentVersion\Search";
pub const VENEER: &str = r"Software\Veneer";
pub const SPOTLIGHT: &str = r"Software\Microsoft\Windows\CurrentVersion\DesktopSpotlight\Settings";
pub const CURSORS: &str = r"Control Panel\Cursors";
pub const NT_VERSION: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";

/// Where a `SettingKey` is stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Loc {
    /// A value under `HKEY_CURRENT_USER`.
    Reg(&'static str, &'static str),
    /// `SHAppBarMessage(ABM_GETSTATE / ABM_SETSTATE)`.
    AppBarAutohide,
    /// `SPI_GET/SETCLIENTAREAANIMATION`.
    ClientAreaAnimation,
    /// `SPI_GET/SETANIMATION`.
    MinAnimate,
}

pub fn loc(key: SettingKey) -> Loc {
    use SettingKey as K;
    match key {
        K::AppsLight => Loc::Reg(PERSONALIZE, "AppsUseLightTheme"),
        K::SystemLight => Loc::Reg(PERSONALIZE, "SystemUsesLightTheme"),
        K::EnableTransparency => Loc::Reg(PERSONALIZE, "EnableTransparency"),
        K::ColorPrevalenceTaskbar => Loc::Reg(PERSONALIZE, "ColorPrevalence"),
        K::ColorPrevalenceTitleBars => Loc::Reg(DWM, "ColorPrevalence"),
        K::DwmAccentColor => Loc::Reg(DWM, "AccentColor"),
        K::DwmColorizationColor => Loc::Reg(DWM, "ColorizationColor"),
        K::AccentPalette => Loc::Reg(ACCENT, "AccentPalette"),
        K::AccentColorMenu => Loc::Reg(ACCENT, "AccentColorMenu"),
        K::StartColorMenu => Loc::Reg(ACCENT, "StartColorMenu"),
        K::AutoColorization => Loc::Reg(DESKTOP, "AutoColorization"),
        K::TaskbarAl => Loc::Reg(ADVANCED, "TaskbarAl"),
        K::ShowTaskView => Loc::Reg(ADVANCED, "ShowTaskViewButton"),
        K::TaskbarDa => Loc::Reg(ADVANCED, "TaskbarDa"),
        K::SearchMode => Loc::Reg(SEARCH, "SearchboxTaskbarMode"),
        K::TaskbarAutohide => Loc::AppBarAutohide,
        K::ClientAreaAnimation => Loc::ClientAreaAnimation,
        K::MinAnimate => Loc::MinAnimate,
        // The scheme name is the key's default (unnamed) value.
        K::CursorScheme => Loc::Reg(CURSORS, ""),
        K::CursorSchemeSource => Loc::Reg(CURSORS, "Scheme Source"),
        K::CursorArrow => Loc::Reg(CURSORS, "Arrow"),
        K::CursorHelp => Loc::Reg(CURSORS, "Help"),
        K::CursorAppStarting => Loc::Reg(CURSORS, "AppStarting"),
        K::CursorWait => Loc::Reg(CURSORS, "Wait"),
        K::CursorCrosshair => Loc::Reg(CURSORS, "Crosshair"),
        K::CursorIBeam => Loc::Reg(CURSORS, "IBeam"),
        K::CursorNWPen => Loc::Reg(CURSORS, "NWPen"),
        K::CursorNo => Loc::Reg(CURSORS, "No"),
        K::CursorSizeNS => Loc::Reg(CURSORS, "SizeNS"),
        K::CursorSizeWE => Loc::Reg(CURSORS, "SizeWE"),
        K::CursorSizeNWSE => Loc::Reg(CURSORS, "SizeNWSE"),
        K::CursorSizeNESW => Loc::Reg(CURSORS, "SizeNESW"),
        K::CursorSizeAll => Loc::Reg(CURSORS, "SizeAll"),
        K::CursorUpArrow => Loc::Reg(CURSORS, "UpArrow"),
        K::CursorHand => Loc::Reg(CURSORS, "Hand"),
        K::CursorPin => Loc::Reg(CURSORS, "Pin"),
        K::CursorPerson => Loc::Reg(CURSORS, "Person"),
    }
}

const ERROR_FILE_NOT_FOUND: u32 = 0x8007_0002;
const ERROR_PATH_NOT_FOUND: u32 = 0x8007_0003;
pub const ACCESS_DENIED: u32 = 0x8007_0005;

pub fn code(e: &Error) -> u32 {
    e.code().0 as u32
}

pub fn is_not_found(e: &Error) -> bool {
    matches!(code(e), ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND)
}

/// `message (0xHRESULT)`, for reports and logs.
pub fn describe(e: &Error) -> String {
    format!("{} (0x{:08X})", e.message().trim(), code(e))
}

fn to_setting(v: Value) -> Captured<SettingValue> {
    match v.ty() {
        Type::U32 => match <[u8; 4]>::try_from(&v[..]) {
            Ok(b) => Captured::Value(SettingValue::Dword(u32::from_le_bytes(b))),
            Err(_) => Captured::Unreadable("DWORD value has the wrong length".into()),
        },
        // The raw data: `%SystemRoot%` stays unexpanded, so the type and text survive a restore.
        Type::String => match String::try_from(v) {
            Ok(s) => Captured::Value(SettingValue::Str(s)),
            Err(e) => Captured::Unreadable(describe(&e)),
        },
        Type::ExpandString => match String::try_from(v) {
            Ok(s) => Captured::Value(SettingValue::ExpandStr(s)),
            Err(e) => Captured::Unreadable(describe(&e)),
        },
        Type::Bytes => Captured::Value(SettingValue::Binary(v.to_vec())),
        other => Captured::Unreadable(format!("unsupported registry type {other:?}")),
    }
}

/// Reads `root\path\name`. A missing value or parent key is `Absent`, any other failure
/// `Unreadable`.
pub fn read(root: &Key, path: &str, name: &str) -> Captured<SettingValue> {
    let key = match root.open(path) {
        Ok(k) => k,
        Err(e) if is_not_found(&e) => return Captured::Absent,
        Err(e) => return Captured::Unreadable(describe(&e)),
    };
    match key.get_value(name) {
        Ok(v) => to_setting(v),
        Err(e) if is_not_found(&e) => Captured::Absent,
        Err(e) => Captured::Unreadable(describe(&e)),
    }
}

pub fn read_hkcu(path: &str, name: &str) -> Captured<SettingValue> {
    read(CURRENT_USER, path, name)
}

pub fn read_hklm(path: &str, name: &str) -> Captured<SettingValue> {
    read(LOCAL_MACHINE, path, name)
}

pub fn dword(c: &Captured<SettingValue>) -> Option<u32> {
    match c {
        Captured::Value(SettingValue::Dword(n)) => Some(*n),
        _ => None,
    }
}

pub fn string(c: &Captured<SettingValue>) -> Option<String> {
    match c {
        Captured::Value(SettingValue::Str(s) | SettingValue::ExpandStr(s)) => Some(s.clone()),
        _ => None,
    }
}

/// Writes (`Some`) or deletes (`None`) `HKCU\path\name`, creating the parent key when needed.
/// Deleting something that is not there is fine.
pub fn write_hkcu_raw(path: &str, name: &str, value: Option<&SettingValue>) -> Result<(), Error> {
    let Some(value) = value else {
        let key = match CURRENT_USER.options().write().open(path) {
            Ok(k) => k,
            Err(e) if is_not_found(&e) => return Ok(()),
            Err(e) => return Err(e),
        };
        return match key.remove_value(name) {
            Err(e) if !is_not_found(&e) => Err(e),
            _ => Ok(()),
        };
    };
    let key = CURRENT_USER.options().read().write().create().open(path)?;
    match value {
        SettingValue::Dword(n) => key.set_u32(name, *n),
        SettingValue::Str(s) => key.set_string(name, s),
        SettingValue::ExpandStr(s) => key.set_expand_string(name, s),
        SettingValue::Binary(b) => key.set_bytes(name, Type::Bytes, b),
        // A string where the value already is one (AutoColorization is REG_SZ on most PCs),
        // a DWORD otherwise.
        SettingValue::Auto(n) => match key.get_type(name) {
            Ok(Type::String | Type::ExpandString) => key.set_string(name, n.to_string()),
            _ => key.set_u32(name, *n),
        },
        SettingValue::Bool(_) => Err(Error::from_hresult(windows::core::HRESULT(
            0x8007_0057_u32 as i32, // E_INVALIDARG: a Bool does not belong in the registry
        ))),
    }
}

pub fn write_hkcu(
    path: &str,
    name: &str,
    value: Option<&SettingValue>,
) -> Result<(), BackendError> {
    write_hkcu_raw(path, name, value)
        .map_err(|e| BackendError::Write(format!("{path}\\{name}: {}", describe(&e))))
}

/// `KEY_SET_VALUE`.
const KEY_SET_VALUE: u32 = 0x0002;

/// Whether Windows lets us set values under `HKCU\path`, found by opening the key for that
/// access and nothing more: no value is written or deleted, so it is safe on every start.
/// Returns the error when Windows refuses; used to find protected keys. A key that does not
/// exist yet counts as writable (the real write creates it and reports a failure then).
pub fn probe_open_for_write(path: &str) -> Result<(), Error> {
    match CURRENT_USER.options().access(KEY_SET_VALUE).open(path) {
        Ok(_) => Ok(()),
        Err(e) if is_not_found(&e) => Ok(()),
        Err(e) => Err(e),
    }
}

/// Tries to write the value back as it is (an absent value gets `dummy` written and is deleted
/// at once; `dummy` is the Windows default so nothing flickers). Returns the error when Windows
/// refuses. Catches protection at the value level (UCPD), which opening the key does not. Writes
/// to the registry, so only used when preparing an Apply.
pub fn probe_write(path: &str, name: &str, dummy: &SettingValue) -> Result<(), Error> {
    match read_hkcu(path, name) {
        Captured::Value(v) => write_hkcu_raw(path, name, Some(&v)),
        Captured::Absent => {
            write_hkcu_raw(path, name, Some(&dummy.clone().normalized()))?;
            write_hkcu_raw(path, name, None)
        }
        // Not readable, so not safe to overwrite; leave it to the real write to fail.
        Captured::Unreadable(_) => Ok(()),
    }
}
