//! The background agent (`veneer agent`): a hidden window, a tray icon and a WinEvent hook that
//! give other apps' windows the style in `window-style.json`. No GPUI, no injected code: only
//! `DwmSetWindowAttribute` from outside.
//!
//! The window is an ordinary hidden top-level window (never shown), not a message-only one:
//! tray callbacks and `FindWindowW` both need a real top-level window.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use veneer_core::window_style::{DwmValues, resolve, should_style};
use veneer_core::{SettingValue, Store, WindowStyleConfig};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, POINT, WPARAM,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentProcessId};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_SHIFT};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CHILDID_SELF, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
    DestroyWindow, DispatchMessageW, EVENT_OBJECT_SHOW, FindWindowW, GetCursorPos, GetMessageW,
    HICON, IDI_APPLICATION, IsWindow, LoadIconW, MF_CHECKED, MF_SEPARATOR, MF_STRING, MSG,
    OBJID_WINDOW, PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW,
    SetForegroundWindow, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage,
    WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_DESTROY, WM_LBUTTONDBLCLK, WM_NULL,
    WM_RBUTTONUP, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use crate::reg::{self, describe};
use crate::window_style::{apply_values, hwnd_of, top_level_windows, window_info};

/// Window class of the agent's hidden window; also how the app finds a running agent.
pub const CLASS: PCWSTR = w!("Veneer.Agent");
const MUTEX: PCWSTR = w!("Local\\Veneer.Agent");
/// Auto-start entry under `HKCU\...\Run`.
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "Veneer";

/// Tray callback message.
const WM_TRAY: u32 = 0x8000 + 1; // WM_APP + 1
const CMD_OPEN: usize = 1;
const CMD_PAUSE: usize = 2;
const CMD_QUIT: usize = 3;
const DETACHED_PROCESS: u32 = 0x0000_0008;

/// Menu texts, already translated.
#[derive(Clone, Debug)]
pub struct AgentStrings {
    pub tooltip: String,
    pub open: String,
    pub pause: String,
    pub quit: String,
}

pub struct AgentOptions {
    pub store: Store,
    /// The executable "Open Veneer" starts.
    pub exe: PathBuf,
    pub strings: AgentStrings,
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

/// What the app tells the agent (see `Backend::set_window_style`). Turned on: make sure an agent
/// runs and starts with Windows. Turned off: let the running agent reset the windows and quit,
/// and stop starting it.
pub fn set_wanted(exe: &Path, wanted: bool) -> Result<(), String> {
    if wanted {
        let command = format!("\"{}\" agent", exe.display());
        reg::write_hkcu_raw(RUN_KEY, RUN_VALUE, Some(&SettingValue::Str(command)))
            .map_err(|e| format!("cannot write the Run entry: {}", describe(&e)))?;
        // A fresh agent reads the config itself; a running one is told to.
        if !post_reload() {
            spawn_detached(exe, &["agent"]).map_err(|e| format!("cannot start the agent: {e}"))?;
        }
        Ok(())
    } else {
        post_reload();
        reg::write_hkcu_raw(RUN_KEY, RUN_VALUE, None)
            .map_err(|e| format!("cannot remove the Run entry: {}", describe(&e)))
    }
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

struct State {
    store: Store,
    exe: PathBuf,
    strings: AgentStrings,
    own_pid: u32,
    config: Option<WindowStyleConfig>,
    /// What the styled windows currently carry; `None` while nothing is styled.
    values: Option<DwmValues>,
    paused: bool,
    /// Raw `HWND` values of the windows styled with `values`.
    styled: HashSet<isize>,
    /// Refusals per executable name, so each is logged once.
    refused: HashMap<String, u32>,
    hook: Option<HWINEVENTHOOK>,
    icon: HICON,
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
    fn style_window(&mut self, raw: isize) {
        let (Some(values), Some(cfg)) = (self.values, &self.config) else {
            return;
        };
        if self.styled.contains(&raw) {
            return;
        }
        let hwnd = hwnd_of(raw);
        let info = window_info(hwnd, self.own_pid);
        if !should_style(&info, &cfg.exclude) {
            return;
        }
        let refused = apply_values(hwnd, &values);
        // Counted as styled even when refused, so the same window is not retried on every show.
        self.styled.insert(raw);
        if !refused.is_empty() {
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

    /// Hands every styled window that still exists back to the system.
    fn reset_all(&mut self) {
        let Some(values) = self.values.take() else {
            self.styled.clear();
            return;
        };
        let undo = values.reset();
        let mut count = 0;
        for raw in self.styled.drain() {
            let hwnd = hwnd_of(raw);
            // SAFETY: `IsWindow` accepts any handle value.
            if unsafe { IsWindow(Some(hwnd)) }.as_bool() {
                apply_values(hwnd, &undo);
                count += 1;
            }
        }
        log::info!("agent: reset {count} window(s)");
    }

    fn style_existing(&mut self) {
        for raw in top_level_windows() {
            self.style_window(raw);
        }
        log::info!("agent: {} window(s) styled", self.styled.len());
    }

    fn wanted(&self) -> Option<DwmValues> {
        let cfg = self.config.as_ref().filter(|c| c.enabled)?;
        if self.paused {
            return None;
        }
        Some(resolve(&cfg.style, cfg.accent))
    }

    /// Re-reads the config and brings the windows in line. Returns false when styling is
    /// switched off for good (the agent then exits).
    fn reload(&mut self) -> bool {
        let new = self.store.load_window_style();
        let enabled = new.as_ref().is_some_and(|c| c.enabled);
        let changed = new != self.config;
        self.config = new;
        if changed {
            // New style or new exclusions: start from the system's own look.
            self.reset_all();
        }
        if !enabled {
            return false;
        }
        match self.wanted() {
            Some(values) => {
                self.values = Some(values);
                self.style_existing();
            }
            None => self.reset_all(),
        }
        true
    }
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
    let Some((strings, paused)) = with_state(|s| (s.strings.clone(), s.paused)) else {
        return;
    };
    // SAFETY: plain FFI; the menu is destroyed before returning and the strings outlive it.
    let command = unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let (open, pause, quit) = (
            wide(&strings.open),
            wide(&strings.pause),
            wide(&strings.quit),
        );
        let _ = AppendMenuW(menu, MF_STRING, CMD_OPEN, PCWSTR(open.as_ptr()));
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
        match s.wanted() {
            Some(values) => {
                s.values = Some(values);
                s.style_existing();
            }
            None => s.reset_all(),
        }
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
    // SAFETY: destroying our own window from its own thread; WM_DESTROY ends the loop.
    let _ = unsafe { DestroyWindow(hwnd) };
}

unsafe extern "system" fn on_event(
    _hook: HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if id_object == OBJID_WINDOW.0 && id_child == CHILDID_SELF as i32 && !hwnd.0.is_null() {
        with_state(|s| s.style_window(hwnd.0 as isize));
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == msg_reload() {
        if with_state(State::reload) == Some(false) {
            log::info!("agent: window styling is off, exiting");
            quit(hwnd);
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
    // Holding Shift while the agent starts is the way out if styling ever misbehaves.
    // SAFETY: plain FFI.
    if unsafe { GetAsyncKeyState(i32::from(VK_SHIFT.0)) } < 0 {
        log::info!("agent: Shift held at start, not styling anything");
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
            styled: HashSet::new(),
            refused: HashMap::new(),
            hook: None,
            icon: load_icon(),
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
        SetWinEventHook(
            EVENT_OBJECT_SHOW,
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
        log::info!("agent: window styling is off, exiting");
        quit(hwnd);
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
