//! The background agent (`veneer agent`): a hidden window, a tray icon and a WinEvent hook that
//! give other apps' windows the style in `window-style.json`. No GPUI, no injected code: only
//! `DwmSetWindowAttribute` from outside.
//!
//! The window is an ordinary hidden top-level window (never shown), not a message-only one:
//! tray callbacks and `FindWindowW` both need a real top-level window.

use std::cell::RefCell;
use std::collections::HashMap;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use veneer_core::schedule::{LocalTime, active_at, next_switch};
use veneer_core::window_style::{DwmValues, Prior, resolve, should_style, values_for};
use veneer_core::{Schedule, SettingValue, Slot, Store, WindowStyleConfig, packs, presets};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, POINT, WPARAM,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentProcessId};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_SHIFT};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CHILDID_SELF, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
    DestroyWindow, DispatchMessageW, EVENT_OBJECT_DESTROY, EVENT_OBJECT_SHOW, FindWindowW,
    GetCursorPos, GetMessageW, HICON, IDI_APPLICATION, KillTimer, LoadIconW, MF_CHECKED, MF_POPUP,
    MF_SEPARATOR, MF_STRING, MSG, OBJID_WINDOW, PBT_APMRESUMEAUTOMATIC, PostMessageW,
    PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SetForegroundWindow, SetTimer,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage, WINEVENT_OUTOFCONTEXT,
    WINEVENT_SKIPOWNPROCESS, WM_DESTROY, WM_LBUTTONDBLCLK, WM_NULL, WM_POWERBROADCAST,
    WM_RBUTTONUP, WM_TIMECHANGE, WM_TIMER, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use crate::reg::{self, describe};
use crate::window_style::{
    apply_values, hwnd_of, is_window, may_be_styled, read_prior, top_level_windows, window_info,
    window_info_with,
};

/// Window class of the agent's hidden window; also how the app finds a running agent.
pub const CLASS: PCWSTR = w!("Veneer.Agent");
const MUTEX: PCWSTR = w!("Local\\Veneer.Agent");
/// Auto-start entry under `HKCU\...\Run`.
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "Veneer";
/// Flag of the Run entry: only a start with Windows honours the Shift escape hatch.
const AUTOSTART_FLAG: &str = "--autostart";
/// The pid -> executable cache is dropped when it grows past this (and on every reload).
const EXE_CACHE_MAX: usize = 512;

/// Tray callback message.
const WM_TRAY: u32 = 0x8000 + 1; // WM_APP + 1
const CMD_OPEN: usize = 1;
const CMD_PAUSE: usize = 2;
const CMD_QUIT: usize = 3;
/// Items of the "Theme" submenu are `CMD_THEME + index into the preset list`.
const CMD_THEME: usize = 100;
const DETACHED_PROCESS: u32 = 0x0000_0008;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Timer id of the next light/dark boundary on the agent's window.
const SCHEDULE_TIMER: usize = 1;
/// Added to the wait for a boundary, so the timer never fires a moment before it.
const TIMER_SLACK_MS: u32 = 1000;

/// Menu texts, already translated.
#[derive(Clone, Debug)]
pub struct AgentStrings {
    pub tooltip: String,
    pub open: String,
    pub pause: String,
    pub quit: String,
    /// Label of the submenu that lists the presets.
    pub theme: String,
}

pub struct AgentOptions {
    pub store: Store,
    /// The executable "Open Veneer" starts.
    pub exe: PathBuf,
    pub strings: AgentStrings,
    /// Started by the Run entry (`--autostart`), not by the app or by hand.
    pub autostart: bool,
}

fn registered(name: PCWSTR, cell: &'static OnceLock<u32>) -> u32 {
    // SAFETY: `name` is a constant, NUL-terminated wide string.
    *cell.get_or_init(|| unsafe { RegisterWindowMessageW(name) })
}

fn msg_reload() -> u32 {
    static M: OnceLock<u32> = OnceLock::new();
    registered(w!("Veneer.Reload"), &M)
}

fn msg_quit() -> u32 {
    static M: OnceLock<u32> = OnceLock::new();
    registered(w!("Veneer.Quit"), &M)
}

fn msg_taskbar_created() -> u32 {
    static M: OnceLock<u32> = OnceLock::new();
    registered(w!("TaskbarCreated"), &M)
}

/// The running agent's window, if any.
pub fn find_agent() -> Option<HWND> {
    // SAFETY: plain FFI with a constant class name.
    unsafe { FindWindowW(CLASS, PCWSTR::null()) }
        .ok()
        .filter(|h| !h.0.is_null())
}

/// Asks a running agent to re-read its config. False when there is none.
pub fn post_reload() -> bool {
    match find_agent() {
        // SAFETY: posting to a window handle is always safe; failure is reported.
        Some(h) => unsafe { PostMessageW(Some(h), msg_reload(), WPARAM(0), LPARAM(0)) }.is_ok(),
        None => false,
    }
}

fn spawn_detached(exe: &Path, args: &[&str]) -> std::io::Result<()> {
    std::process::Command::new(exe)
        .args(args)
        .creation_flags(DETACHED_PROCESS)
        .spawn()
        .map(|_| ())
}

/// What the app tells the agent. The agent is wanted while window styling is on (`style_on`,
/// see `Backend::set_window_style`) or the light/dark schedule is (read from `store`). Wanted:
/// make sure an agent runs and starts with Windows. Not wanted: let the running agent reset
/// the windows and quit, and stop starting it; with no agent running, do that reset here from
/// `old`, the config the windows were last styled with.
pub fn set_wanted(
    exe: &Path,
    store: &Store,
    style_on: bool,
    old: Option<&WindowStyleConfig>,
) -> Result<(), String> {
    let wanted = style_on || schedule_on(store);
    if wanted {
        let command = format!("\"{}\" agent {AUTOSTART_FLAG}", exe.display());
        reg::write_hkcu_raw(RUN_KEY, RUN_VALUE, Some(&SettingValue::Str(command)))
            .map_err(|e| format!("cannot write the Run entry: {}", describe(&e)))?;
        // A fresh agent reads the config itself; a running one is told to.
        if !post_reload() {
            // Styling went off while only the schedule keeps the agent: the new agent has no
            // prior values, so the windows are given back here first.
            if !style_on && let Some(old) = old {
                reset_orphans(old);
            }
            spawn_detached(exe, &["agent"]).map_err(|e| format!("cannot start the agent: {e}"))?;
        }
        Ok(())
    } else {
        if !post_reload()
            && let Some(old) = old
        {
            reset_orphans(old);
        }
        reg::write_hkcu_raw(RUN_KEY, RUN_VALUE, None)
            .map_err(|e| format!("cannot remove the Run entry: {}", describe(&e)))
    }
}

/// For the window after it changed the schedule: [`set_wanted`] with the styling state read
/// from disk.
pub fn refresh_wanted(exe: &Path, store: &Store) -> Result<(), String> {
    let style_on = store.load_window_style().is_some_and(|c| c.enabled);
    set_wanted(exe, store, style_on, None)
}

fn schedule_on(store: &Store) -> bool {
    store
        .load_settings()
        .is_ok_and(|s| s.schedule.is_some_and(|sch| sch.enabled))
}

/// Called once when the app starts: the agent is wanted (styling or a schedule is on) but none
/// runs (it crashed, was killed, or the user quit it from the tray), so start one. Without
/// `--autostart`: the user just opened the app, which is not the "Shift while signing in" case.
pub fn ensure_running(exe: &Path, store: &Store) {
    if find_agent().is_some() || !store.agent_wanted() {
        return;
    }
    match spawn_detached(exe, &["agent"]) {
        Ok(()) => log::info!("agent: started again because styling or the schedule is on"),
        Err(e) => log::warn!("agent: cannot start it: {e}"),
    }
}

/// Runs `"<exe>" apply <id> --quiet` with no window. Not waited for: the message loop must keep
/// going, and the apply takes the Apply mutex itself.
fn spawn_apply(exe: &Path, id: &str) {
    let spawned = std::process::Command::new(exe)
        .args(["apply", id, "--quiet"])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    match spawned {
        Ok(_) => log::info!("agent: applying {id}"),
        Err(e) => log::warn!("agent: cannot apply {id}: {e}"),
    }
}

/// One pass over the desktop for when the agent is gone and styling is switched off: puts
/// back what `old` set. No prior values exist any more, so the readable attributes go to the
/// system default (a window whose own dark mode was on loses it; acceptable, the alternative
/// is leaving the theme on windows for good).
fn reset_orphans(old: &WindowStyleConfig) {
    if !old.enabled {
        return;
    }
    let undo = resolve(&old.style, old.accent).reset();
    if undo.is_empty() {
        return;
    }
    // SAFETY: plain FFI.
    let own_pid = unsafe { GetCurrentProcessId() };
    let mut count = 0;
    for raw in top_level_windows() {
        let hwnd = hwnd_of(raw);
        if may_be_styled(hwnd) && should_style(&window_info(hwnd, own_pid), &old.exclude) {
            apply_values(hwnd, &undo);
            count += 1;
        }
    }
    log::info!("agent: no agent was running, reset {count} window(s) directly");
}

/// `veneer agent --shutdown`: tells the running agent to reset the windows and exit, waits up to
/// three seconds. Always "succeeds": no agent is the goal state.
pub fn shutdown() -> i32 {
    if let Some(h) = find_agent() {
        // SAFETY: as in `post_reload`.
        let _ = unsafe { PostMessageW(Some(h), msg_quit(), WPARAM(0), LPARAM(0)) };
        let start = Instant::now();
        while find_agent().is_some() && start.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(50));
        }
        if find_agent().is_some() {
            log::warn!("agent --shutdown: the agent is still running after 3 s");
        }
    }
    0
}

/// A window the agent has styled (or did, and gave back).
struct Tracked {
    /// What it carried before the first write; kept until the window is destroyed.
    prior: Prior,
    /// Carries `State::values` now.
    active: bool,
}

struct State {
    store: Store,
    exe: PathBuf,
    strings: AgentStrings,
    own_pid: u32,
    config: Option<WindowStyleConfig>,
    /// What the active windows currently carry; `None` while nothing is styled.
    values: Option<DwmValues>,
    paused: bool,
    /// Windows by raw `HWND` value.
    windows: HashMap<isize, Tracked>,
    /// Executable name per process id (opening a process is the costly part of a check).
    exe_cache: HashMap<u32, String>,
    /// Refusals per executable name, so each is logged once.
    refused: HashMap<String, u32>,
    hook: Option<HWINEVENTHOOK>,
    icon: HICON,
    /// The active light/dark schedule, as of the last reload.
    schedule: Option<Schedule>,
    /// What the schedule was last carried out for: the schedule and its slot. A reload with
    /// the same pair never applies again (the user may have picked another theme since).
    enforced: Option<(Schedule, Slot)>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// Runs `f` on the agent's state. `None` when the state is already borrowed (a nested message
/// during a call below) or not there yet: the caller just skips that event.
fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.with(|s| {
        let mut guard = s.try_borrow_mut().ok()?;
        guard.as_mut().map(f)
    })
}

impl State {
    /// Whether `hwnd` may be styled under the current config.
    fn qualifies(&mut self, hwnd: HWND) -> bool {
        let Some(cfg) = &self.config else {
            return false;
        };
        if !may_be_styled(hwnd) {
            return false;
        }
        let cache = &mut self.exe_cache;
        let info = window_info_with(hwnd, self.own_pid, |pid| cached_exe_name(cache, pid));
        should_style(&info, &cfg.exclude)
    }

    fn style_window(&mut self, raw: isize) {
        let Some(values) = self.values else {
            return;
        };
        if self.windows.get(&raw).is_some_and(|t| t.active) {
            return;
        }
        let hwnd = hwnd_of(raw);
        if !self.qualifies(hwnd) {
            return;
        }
        // The window's own values, read before the first write only: later reads would see ours.
        let prior = self
            .windows
            .get(&raw)
            .map_or_else(|| read_prior(hwnd), |t| t.prior);
        let refused = apply_values(hwnd, &values_for(&prior, &DwmValues::default(), &values));
        // Counted as styled even when refused, so the same window is not retried on every show.
        self.windows.insert(
            raw,
            Tracked {
                prior,
                active: true,
            },
        );
        if !refused.is_empty() {
            let info = window_info(hwnd, self.own_pid);
            let key = if info.exe_name.is_empty() {
                format!("({})", info.class)
            } else {
                info.exe_name
            };
            let count = self.refused.entry(key.clone()).or_insert(0);
            *count += 1;
            if *count == 1 {
                let detail: Vec<String> = refused
                    .iter()
                    .map(|(a, h)| format!("attribute {a}: 0x{:08X}", h.0 as u32))
                    .collect();
                log::info!("agent: {key} refused window style ({})", detail.join(", "));
            }
        }
    }

    /// Moves the active windows from `old` (what they carry) to `self.values`: new values
    /// overwrite, attributes no longer wanted go back to the window's prior. A window that no
    /// longer qualifies (new exclusion) gets everything back. Handles of destroyed windows are
    /// forgotten.
    fn retarget(&mut self, old: Option<DwmValues>) {
        let old = old.unwrap_or_default();
        self.windows.retain(|raw, _| is_window(hwnd_of(*raw)));
        let active: Vec<isize> = self
            .windows
            .iter()
            .filter(|(_, t)| t.active)
            .map(|(raw, _)| *raw)
            .collect();
        for raw in active {
            let hwnd = hwnd_of(raw);
            let keep = self.values.is_some() && self.qualifies(hwnd);
            let wanted = if keep {
                self.values.unwrap_or_default()
            } else {
                DwmValues::default()
            };
            if let Some(t) = self.windows.get_mut(&raw) {
                apply_values(hwnd, &values_for(&t.prior, &old, &wanted));
                t.active = keep;
            }
        }
    }

    /// Hands every styled window that still exists back to its own values.
    fn reset_all(&mut self) {
        let before = self.windows.values().filter(|t| t.active).count();
        let old = self.values.take();
        self.retarget(old);
        log::info!("agent: reset {before} window(s)");
    }

    fn style_existing(&mut self) {
        for raw in top_level_windows() {
            self.style_window(raw);
        }
        log::info!(
            "agent: {} window(s) styled",
            self.windows.values().filter(|t| t.active).count()
        );
    }

    fn wanted(&self) -> Option<DwmValues> {
        let cfg = self.config.as_ref().filter(|c| c.enabled)?;
        if self.paused {
            return None;
        }
        Some(resolve(&cfg.style, cfg.accent))
    }

    /// Brings the windows in line with the config and the pause state.
    fn refresh(&mut self) {
        let old = self.values.take();
        self.values = self.wanted();
        self.retarget(old);
        if self.values.is_some() {
            self.style_existing();
        }
    }

    /// Re-reads the config and brings the windows in line. Returns false when styling is
    /// switched off for good (the agent then exits). A changed style is laid over the old one,
    /// not reset first, so the window never flashes through the system look.
    fn reload(&mut self) -> bool {
        self.config = self.store.load_window_style();
        self.schedule = self
            .store
            .load_settings()
            .ok()
            .and_then(|s| s.schedule)
            .filter(|s| s.enabled);
        self.exe_cache.clear();
        self.refresh();
        self.config.as_ref().is_some_and(|c| c.enabled) || self.schedule.is_some()
    }

    /// Looks at the clock: the preset to apply now (when the slot is one the schedule has not
    /// been carried out for yet, and that preset is not the applied one) and how long until
    /// the next boundary.
    fn schedule_step(&mut self, now: LocalTime) -> (Option<String>, Option<Duration>) {
        let Some(schedule) = self.schedule.clone().filter(Schedule::is_active) else {
            self.enforced = None;
            return (None, None);
        };
        let wait = next_switch(&schedule, now);
        let Some(slot) = active_at(&schedule, now) else {
            return (None, wait);
        };
        let key = (schedule, slot);
        if self.enforced.as_ref() == Some(&key) {
            return (None, wait);
        }
        let id = key.0.preset_for(slot).to_string();
        self.enforced = Some(key);
        let applied = self
            .store
            .load_settings()
            .ok()
            .and_then(|s| s.applied)
            .map(|a| a.preset.id);
        let apply = (!id.is_empty() && applied.as_deref() != Some(id.as_str())).then_some(id);
        (apply, wait)
    }
}

fn local_time() -> LocalTime {
    // SAFETY: plain FFI, no arguments.
    let t = unsafe { GetLocalTime() };
    LocalTime::new(t.wHour as u8, t.wMinute as u8, t.wSecond as u8)
}

/// Carries the schedule out for the clock now (see `State::schedule_step`) and arms the timer
/// for the next boundary. Called at start-up, on the timer, after a reload, a clock change and a
/// resume from sleep.
fn schedule_tick(hwnd: HWND) {
    let Some((apply, wait, exe)) = with_state(|s| {
        let (apply, wait) = s.schedule_step(local_time());
        (apply, wait, s.exe.clone())
    }) else {
        return;
    };
    if let Some(id) = apply {
        spawn_apply(&exe, &id);
    }
    // SAFETY: plain FFI on our own window; setting a timer with an id that exists replaces it.
    unsafe {
        match wait {
            Some(wait) => {
                let ms = u32::try_from(wait.as_millis()).unwrap_or(u32::MAX - TIMER_SLACK_MS);
                SetTimer(
                    Some(hwnd),
                    SCHEDULE_TIMER,
                    ms.saturating_add(TIMER_SLACK_MS),
                    None,
                );
            }
            None => {
                let _ = KillTimer(Some(hwnd), SCHEDULE_TIMER);
            }
        }
    }
}

/// `exe_name_of` through the cache; failures are not cached (the process may be openable later).
fn cached_exe_name(cache: &mut HashMap<u32, String>, pid: u32) -> String {
    if let Some(name) = cache.get(&pid) {
        return name.clone();
    }
    let name = crate::window_style::exe_name_of(pid);
    if !name.is_empty() {
        if cache.len() >= EXE_CACHE_MAX {
            cache.clear();
        }
        cache.insert(pid, name.clone());
    }
    name
}

fn add_tray(hwnd: HWND) {
    let Some((icon, tip)) = with_state(|s| (s.icon, s.strings.tooltip.clone())) else {
        return;
    };
    let mut nid = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: WM_TRAY,
        hIcon: icon,
        ..Default::default()
    };
    for (slot, unit) in nid.szTip.iter_mut().take(127).zip(tip.encode_utf16()) {
        *slot = unit;
    }
    // SAFETY: `nid` is fully initialised and outlives the call.
    if !unsafe { Shell_NotifyIconW(NIM_ADD, &nid) }.as_bool() {
        log::warn!("agent: cannot add the tray icon");
    }
}

fn remove_tray(hwnd: HWND) {
    let nid = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        ..Default::default()
    };
    // SAFETY: as in `add_tray`.
    let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &nid) };
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

fn tray_menu(hwnd: HWND) {
    let Some((strings, paused, store)) =
        with_state(|s| (s.strings.clone(), s.paused, s.store.clone()))
    else {
        return;
    };
    // Built-in presets, then the imported ones, as the window lists them.
    let mut themes = presets::builtin();
    themes.extend(packs::list_imported(&store));
    let applied = store
        .load_settings()
        .ok()
        .and_then(|s| s.applied)
        .map(|a| a.preset.id);
    // SAFETY: plain FFI; the menu (and the submenu it owns) is destroyed before returning and
    // the strings outlive it.
    let command = unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let (open, pause, quit, theme) = (
            wide(&strings.open),
            wide(&strings.pause),
            wide(&strings.quit),
            wide(&strings.theme),
        );
        let names: Vec<Vec<u16>> = themes.iter().map(|p| wide(&p.name)).collect();
        let _ = AppendMenuW(menu, MF_STRING, CMD_OPEN, PCWSTR(open.as_ptr()));
        if let Ok(sub) = CreatePopupMenu() {
            for (i, (p, name)) in themes.iter().zip(&names).enumerate() {
                let flags = if applied.as_deref() == Some(p.id.as_str()) {
                    MF_STRING | MF_CHECKED
                } else {
                    MF_STRING
                };
                let _ = AppendMenuW(sub, flags, CMD_THEME + i, PCWSTR(name.as_ptr()));
            }
            // The submenu handle goes in as the item id; `DestroyMenu(menu)` destroys it too.
            let _ = AppendMenuW(menu, MF_POPUP, sub.0 as usize, PCWSTR(theme.as_ptr()));
        }
        let pause_flags = if paused {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING
        };
        let _ = AppendMenuW(menu, pause_flags, CMD_PAUSE, PCWSTR(pause.as_ptr()));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, CMD_QUIT, PCWSTR(quit.as_ptr()));
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        // Required so the menu closes when the user clicks elsewhere.
        let _ = SetForegroundWindow(hwnd);
        let picked = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            at.x,
            at.y,
            None,
            hwnd,
            None,
        );
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        picked.0 as usize
    };
    match command {
        CMD_OPEN => open_app(),
        CMD_PAUSE => toggle_pause(),
        CMD_QUIT => quit(hwnd),
        n if n >= CMD_THEME => {
            if let (Some(p), Some(exe)) = (themes.get(n - CMD_THEME), with_state(|s| s.exe.clone()))
            {
                spawn_apply(&exe, &p.id);
            }
        }
        _ => {}
    }
}

fn open_app() {
    if let Some(exe) = with_state(|s| s.exe.clone())
        && let Err(e) = spawn_detached(&exe, &[])
    {
        log::warn!("agent: cannot open Veneer: {e}");
    }
}

fn toggle_pause() {
    with_state(|s| {
        s.paused = !s.paused;
        log::info!(
            "agent: styling {}",
            if s.paused { "paused" } else { "resumed" }
        );
        s.refresh();
    });
}

/// Resets the windows, removes the tray icon and ends the message loop.
fn quit(hwnd: HWND) {
    with_state(|s| {
        s.reset_all();
        if let Some(hook) = s.hook.take() {
            // SAFETY: the hook was returned by `SetWinEventHook` and is removed once.
            let _ = unsafe { UnhookWinEvent(hook) };
        }
    });
    remove_tray(hwnd);
    // SAFETY: plain FFI on our own window; failing only means there was no timer.
    let _ = unsafe { KillTimer(Some(hwnd), SCHEDULE_TIMER) };
    // SAFETY: destroying our own window from its own thread; WM_DESTROY ends the loop.
    let _ = unsafe { DestroyWindow(hwnd) };
}

unsafe extern "system" fn on_event(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if id_object != OBJID_WINDOW.0 || id_child != CHILDID_SELF as i32 || hwnd.0.is_null() {
        return;
    }
    let raw = hwnd.0 as isize;
    match event {
        EVENT_OBJECT_SHOW => {
            with_state(|s| s.style_window(raw));
        }
        // A handle value can be handed out again; forget it with the window.
        EVENT_OBJECT_DESTROY => {
            with_state(|s| s.windows.remove(&raw));
        }
        _ => {}
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == msg_reload() {
        if with_state(State::reload) == Some(false) {
            log::info!("agent: nothing to do any more, exiting");
            quit(hwnd);
        } else {
            schedule_tick(hwnd);
        }
        return LRESULT(0);
    }
    if msg == msg_quit() {
        log::info!("agent: asked to quit");
        quit(hwnd);
        return LRESULT(0);
    }
    if msg == msg_taskbar_created() {
        add_tray(hwnd);
        return LRESULT(0);
    }
    match msg {
        WM_TIMER if wp.0 == SCHEDULE_TIMER => {
            schedule_tick(hwnd);
            LRESULT(0)
        }
        // The clock was set, or the PC woke up: a boundary may have passed unnoticed.
        WM_TIMECHANGE => {
            schedule_tick(hwnd);
            LRESULT(0)
        }
        WM_POWERBROADCAST => {
            if wp.0 as u32 == PBT_APMRESUMEAUTOMATIC {
                schedule_tick(hwnd);
            }
            LRESULT(1)
        }
        WM_TRAY => {
            match lp.0 as u32 {
                WM_RBUTTONUP => tray_menu(hwnd),
                WM_LBUTTONDBLCLK => open_app(),
                _ => {}
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            // SAFETY: ends this thread's message loop.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        // SAFETY: forwarding the unhandled message with its own arguments.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

// `MAKEINTRESOURCE(1)`: a resource id, not a real pointer.
#[allow(clippy::manual_dangling_ptr)]
fn load_icon() -> HICON {
    // SAFETY: plain FFI. Resource 1 is the exe's own icon when it has one.
    unsafe {
        let module = GetModuleHandleW(None).ok().map(Into::into);
        LoadIconW(module, PCWSTR(1 as *const u16))
            .or_else(|_| LoadIconW(None, IDI_APPLICATION))
            .unwrap_or_default()
    }
}

/// Runs the agent until it is told to quit. Returns the process exit code.
pub fn run(opts: AgentOptions) -> i32 {
    // Holding Shift while Windows starts the agent is the way out if styling ever misbehaves.
    // Only the Run entry's `--autostart` start honours it: starts from the app do not.
    // SAFETY: plain FFI.
    if opts.autostart && unsafe { GetAsyncKeyState(i32::from(VK_SHIFT.0)) } < 0 {
        log::info!("agent: Shift held at sign-in, not styling anything");
        return 0;
    }
    // SAFETY: plain FFI; the mutex handle is kept for the life of the process, which is what
    // holds the name.
    let mutex = unsafe { CreateMutexW(None, false, MUTEX) };
    // SAFETY: reads the last error right after the call above.
    if mutex.is_ok() && unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        // Another agent runs (or is starting): tell it to re-read the config, and leave.
        log::info!("agent: one is already running, asking it to reload");
        let start = Instant::now();
        while !post_reload() && start.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(50));
        }
        if let Ok(m) = mutex {
            // SAFETY: closing the handle we just got.
            let _ = unsafe { CloseHandle(m) };
        }
        return 0;
    }

    // SAFETY: plain FFI.
    let own_pid = unsafe { GetCurrentProcessId() };
    STATE.with(|s| {
        *s.borrow_mut() = Some(State {
            store: opts.store,
            exe: opts.exe,
            strings: opts.strings,
            own_pid,
            config: None,
            values: None,
            paused: false,
            windows: HashMap::new(),
            exe_cache: HashMap::new(),
            refused: HashMap::new(),
            hook: None,
            icon: load_icon(),
            schedule: None,
            enforced: None,
        });
    });

    // SAFETY: plain FFI; the class and window live as long as the loop below.
    let hwnd = unsafe {
        let instance = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassW(&wc);
        match CreateWindowExW(
            WS_EX_TOOLWINDOW,
            CLASS,
            w!("Veneer agent"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance.into()),
            None,
        ) {
            Ok(h) => h,
            Err(e) => {
                log::error!("agent: cannot create the window: {}", describe(&e));
                return 1;
            }
        }
    };

    add_tray(hwnd);
    // SAFETY: `on_event` matches WINEVENTPROC; out-of-context hooks are delivered through this
    // thread's message loop.
    let hook = unsafe {
        // DESTROY (0x8001) and SHOW (0x8002) are adjacent, so this range holds just those two.
        SetWinEventHook(
            EVENT_OBJECT_DESTROY,
            EVENT_OBJECT_SHOW,
            None,
            Some(on_event),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        )
    };
    if hook.0.is_null() {
        log::warn!("agent: cannot watch for new windows");
    }
    with_state(|s| s.hook = (!hook.0.is_null()).then_some(hook));
    log::info!("agent: started");
    if with_state(State::reload) == Some(false) {
        log::info!("agent: nothing to do, exiting");
        quit(hwnd);
    } else {
        // The right preset for this time of day, if a schedule is on.
        schedule_tick(hwnd);
    }

    let mut msg = MSG::default();
    // SAFETY: the standard message loop on the thread that owns the window.
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    log::info!("agent: stopped");
    0
}
