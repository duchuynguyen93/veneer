//! `veneer-probe hide`: can the taskbar be hidden without putting anything inside Explorer,
//! stay hidden, and always come back? Plus `restore`, the guard process that gives the
//! taskbar back if the probe dies, and the self-test modes CI runs.

use std::cell::{Cell, RefCell};
use std::io::{self, Write};
use std::mem::size_of;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError, mpsc};
use std::thread::{self, JoinHandle, sleep};
use std::time::{Duration, Instant};

use veneer_win::hide_plan::{AUTOHIDE, ReShow, decode, encode};
use veneer_win::{diag, shell, taskbar_hide};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Console::{GetConsoleWindow, SetConsoleCtrlHandler};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW, CreateProcessW, DETACHED_PROCESS,
    GetExitCodeProcess, INFINITE, OpenProcess, PROCESS_INFORMATION, PROCESS_SYNCHRONIZE,
    STARTUPINFOW, WaitForSingleObject,
};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    ChangeWindowMessageFilterEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    EVENT_OBJECT_SHOW, FLASHW_TIMERNOFG, FLASHW_TRAY, FLASHWINFO, FlashWindowEx, GA_ROOTOWNER,
    GetAncestor, GetMessageW, KillTimer, MSG, MSGFLT_ALLOW, OBJID_WINDOW, PostMessageW,
    PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SetTimer, TranslateMessage,
    WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_CLOSE, WM_DESTROY, WM_ENDSESSION, WM_TIMER,
    WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{BOOL, HSTRING, PCWSTR, PWSTR, w};

use super::{Out, try_ask};

const SKIPPED: &str = "no explorer taskbar: skipped";

const SCENARIOS: &[&str] = &[
    "Move the pointer to the bottom edge and leave it there 3 s. Did the taskbar appear?",
    "Type f and Enter: in 3 s the console window flashes for attention. Click another window now. Did the taskbar appear?",
    "Press Win. Did Start open? Press Win+T. Did anything appear at the bottom?",
    "Maximize a window. Does it cover the full screen down to the bottom edge?",
    "Restart Explorer (Task Manager > Windows Explorer > Restart). After it comes back, is the taskbar hidden again within ~2 s?",
    "If you have more than one screen: is the taskbar hidden on every screen? (n/a if you have one)",
];

fn state_line() -> String {
    let state = shell::appbar_state();
    format!(
        "ABM_GETSTATE: {state} (autohide: {}, always on top: {})",
        state & 1 != 0,
        state & 2 != 0
    )
}

/// Polls `done` until it is true or `limit` passes.
fn wait_for(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + limit;
    loop {
        if done() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        sleep(Duration::from_millis(100));
    }
}

fn no_taskbar(out: &mut Out) -> bool {
    let none = taskbar_hide::explorer_bars().is_empty();
    if none {
        out.line(SKIPPED);
    }
    none
}

// ---- The guard ---------------------------------------------------------------------------

/// Starts this exe again with `args`, detached from the console and inheriting no handles (an
/// inherited pipe would keep whoever reads the probe's output waiting).
fn spawn_detached(args: &str) -> io::Result<PROCESS_INFORMATION> {
    let exe = std::env::current_exe()?;
    let mut cmd: Vec<u16> = format!("\"{}\" {args}\0", exe.display())
        .encode_utf16()
        .collect();
    let application = HSTRING::from(exe.as_os_str());
    // Not the current folder: the guard outlives the probe and would keep it in use.
    let dir = HSTRING::from(taskbar_hide::probe_dir()?.as_os_str());
    let startup = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        ..Default::default()
    };
    let mut info = PROCESS_INFORMATION::default();
    // SAFETY: the strings are NUL terminated, `cmd` is mutable, `startup` and `info` are valid
    // for the call.
    unsafe {
        CreateProcessW(
            &application,
            Some(PWSTR(cmd.as_mut_ptr())),
            None,
            None,
            false,
            DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW,
            None,
            &dir,
            &startup,
            &mut info,
        )
    }
    .map_err(io::Error::other)?;
    Ok(info)
}

fn close(info: PROCESS_INFORMATION) {
    // SAFETY: both handles came from CreateProcessW and are closed once.
    unsafe {
        let _ = CloseHandle(info.hProcess);
        let _ = CloseHandle(info.hThread);
    }
}

/// Starts the guard through a go-between that exits at once, so the guard has no living
/// parent below this process and "End process tree" cannot reach it.
fn spawn_guard() -> io::Result<()> {
    let info = spawn_detached(&format!("guard-launch {}", std::process::id()))?;
    let mut code = 1u32;
    // SAFETY: `hProcess` is open and `code` is a valid out pointer.
    let read = unsafe {
        WaitForSingleObject(info.hProcess, 10_000);
        GetExitCodeProcess(info.hProcess, &mut code)
    };
    close(info);
    read.map_err(io::Error::other)?;
    if code == 0 {
        Ok(())
    } else {
        Err(io::Error::other(format!("guard-launch exit code {code}")))
    }
}

/// `guard-launch <pid>`: starts `guard <pid>` and exits.
pub fn guard_launch(pid: Option<String>) -> ! {
    let code = match pid.and_then(|p| p.parse::<u32>().ok()) {
        Some(pid) => match spawn_detached(&format!("guard {pid}")) {
            Ok(info) => {
                close(info);
                0
            }
            Err(_) => 1,
        },
        None => 2,
    };
    std::process::exit(code);
}

/// `guard <pid>`: waits for that process to end, however it ends, then gives the taskbar
/// back. Silent; one line in `guard.log`.
pub fn guard(pid: Option<String>) {
    let Some(pid) = pid.and_then(|p| p.parse::<u32>().ok()) else {
        std::process::exit(2);
    };
    // SAFETY: plain FFI calls; the handle is closed below. A process that cannot be opened is
    // taken to be gone.
    unsafe {
        if let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            WaitForSingleObject(process, INFINITE);
            let _ = CloseHandle(process);
        }
    }
    let had_note = taskbar_hide::note_exists();
    // Explorer may be down for a while; try for ten minutes.
    let restored = (0..600).any(|attempt| {
        if attempt > 0 {
            sleep(Duration::from_secs(1));
        }
        taskbar_hide::restore()
    });
    let mut outcome = match (restored, had_note) {
        (false, _) => "gave up, the taskbar is still to be restored",
        (true, true) => "restored the taskbar",
        (true, false) => "nothing to restore",
    }
    .to_string();
    if restored {
        sleep(Duration::from_secs(2));
        if taskbar_hide::settle() {
            outcome.push_str(", settled a stuck taskbar");
        }
    }
    let Ok(dir) = taskbar_hide::probe_dir() else {
        return;
    };
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("guard.log"));
    if let Ok(mut log) = log {
        let _ = writeln!(
            log,
            "{} guard for pid {pid}: {outcome}; {}",
            diag::timestamp(),
            taskbar_hide::describe()
        );
    }
}

// ---- The hook thread ---------------------------------------------------------------------

/// What the hook thread tells the main thread.
struct Shared {
    start: Instant,
    reshows: Mutex<Vec<ReShow>>,
    events: Mutex<Vec<String>>,
    safety_net: AtomicU32,
}

static SHARED: OnceLock<Shared> = OnceLock::new();

fn shared() -> &'static Shared {
    SHARED.get_or_init(|| Shared {
        start: Instant::now(),
        reshows: Mutex::default(),
        events: Mutex::default(),
        safety_net: AtomicU32::new(0),
    })
}

fn since_start() -> u64 {
    shared().start.elapsed().as_millis() as u64
}

fn event(text: &str) {
    let ms = since_start();
    shared()
        .events
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(format!("+{}.{:03} s {text}", ms / 1000, ms % 1000));
}

/// A re-shown taskbar not yet seen to be hidden again.
struct Pending {
    hwnd: HWND,
    index: usize,
    since: Instant,
}

thread_local! {
    static WINDOW: Cell<HWND> = Cell::new(HWND::default());
    static PENDING: RefCell<Vec<Pending>> = const { RefCell::new(Vec::new()) };
    static RESTARTING: Cell<bool> = const { Cell::new(false) };
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
}

const TIMER_AGAIN: usize = 1;
const TIMER_RESTART: usize = 2;
const TIMER_SAFETY: usize = 3;
const TIMER_WATCH: usize = 4;

fn set_timer(id: usize, ms: u32) {
    // SAFETY: the window belongs to this thread.
    unsafe { SetTimer(Some(WINDOW.get()), id, ms, None) };
}

fn kill_timer(id: usize) {
    // SAFETY: the window belongs to this thread; a timer that is not set is ignored.
    unsafe {
        let _ = KillTimer(Some(WINDOW.get()), id);
    }
}

unsafe extern "system" fn on_show(
    _: HWINEVENTHOOK,
    _: u32,
    hwnd: HWND,
    object: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    if object != OBJID_WINDOW.0 || !taskbar_hide::note_exists() {
        return;
    }
    let Some(class) = taskbar_hide::explorer_bar_class(hwnd) else {
        return;
    };
    let at_ms = since_start();
    PENDING.with_borrow_mut(|pending| {
        if pending.iter().any(|p| p.hwnd == hwnd) {
            return;
        }
        let mut reshows = shared()
            .reshows
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        pending.push(Pending {
            hwnd,
            index: reshows.len(),
            since: Instant::now(),
        });
        reshows.push(ReShow {
            at_ms,
            class,
            hidden_after_ms: None,
        });
    });
    taskbar_hide::cover();
    set_timer(TIMER_AGAIN, 300);
    set_timer(TIMER_WATCH, 20);
}

fn on_timer(id: usize) {
    match id {
        TIMER_AGAIN => {
            kill_timer(TIMER_AGAIN);
            taskbar_hide::cover();
        }
        TIMER_WATCH => PENDING.with_borrow_mut(|pending| {
            pending.retain(|p| {
                if !taskbar_hide::is_visible(p.hwnd) {
                    let mut reshows = shared()
                        .reshows
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner);
                    reshows[p.index].hidden_after_ms = Some(p.since.elapsed().as_millis() as u64);
                    return false;
                }
                p.since.elapsed() < Duration::from_secs(5)
            });
            if pending.is_empty() {
                kill_timer(TIMER_WATCH);
            }
        }),
        TIMER_RESTART => {
            // The new Explorer may not have its taskbar yet; the timer keeps running then.
            if !taskbar_hide::explorer_bars().is_empty() {
                kill_timer(TIMER_RESTART);
                taskbar_hide::cover_again();
                RESTARTING.set(false);
                event("hid the new taskbar");
            }
        }
        TIMER_SAFETY => {
            let quiet = !RESTARTING.get() && PENDING.with_borrow(Vec::is_empty);
            if quiet && taskbar_hide::cover() > 0 {
                shared().safety_net.fetch_add(1, Ordering::Relaxed);
                event("safety net hid a taskbar the hook missed");
            }
        }
        _ => {}
    }
}

unsafe extern "system" fn hook_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let created = TASKBAR_CREATED.get();
    if created != 0 && msg == created {
        event("explorer restarted");
        RESTARTING.set(true);
        set_timer(TIMER_RESTART, 1000);
        return LRESULT(0);
    }
    match msg {
        WM_TIMER => on_timer(wp.0),
        // Logoff or shutdown: console handlers are not told in a process that uses user32.
        WM_ENDSESSION if wp.0 != 0 => {
            taskbar_hide::restore();
        }
        WM_DESTROY => {
            // SAFETY: plain FFI call.
            unsafe { PostQuitMessage(0) };
        }
        // SAFETY: forwards the arguments Windows passed in.
        _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
    LRESULT(0)
}

/// The hidden window and the hook, then the message loop both need. Out-of-context hooks are
/// delivered only to a thread that pumps messages.
fn hook_thread(ready: mpsc::Sender<Result<isize, String>>) {
    // SAFETY: the class name and procedure are static; the window and hook are created and
    // destroyed on this thread.
    unsafe {
        let instance = GetModuleHandleW(None).unwrap_or_default();
        let class = w!("VeneerProbeHideHook");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(hook_proc),
            hInstance: instance.into(),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassW(&wc);
        // Top-level, never shown: a message-only window would not get the TaskbarCreated
        // broadcast.
        let hwnd = match CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class,
            PCWSTR::null(),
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
                let _ = ready.send(Err(format!("CreateWindowExW failed: {e}")));
                return;
            }
        };
        WINDOW.set(hwnd);
        let created = RegisterWindowMessageW(w!("TaskbarCreated"));
        TASKBAR_CREATED.set(created);
        // Lets the broadcast through if the probe runs elevated.
        let _ = ChangeWindowMessageFilterEx(hwnd, created, MSGFLT_ALLOW, None);
        let hook = SetWinEventHook(
            EVENT_OBJECT_SHOW,
            EVENT_OBJECT_SHOW,
            None,
            Some(on_show),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        );
        if hook.is_invalid() {
            let _ = DestroyWindow(hwnd);
            let _ = ready.send(Err("SetWinEventHook failed".to_string()));
            return;
        }
        set_timer(TIMER_SAFETY, 2000);
        let _ = ready.send(Ok(hwnd.0 as isize));
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let _ = UnhookWinEvent(hook);
    }
}

struct Hook {
    window: isize,
    thread: JoinHandle<()>,
}

impl Hook {
    fn start() -> Result<Hook, String> {
        let (tx, rx) = mpsc::channel();
        let thread = thread::spawn(move || hook_thread(tx));
        let window = rx.recv().map_err(|_| "hook thread died".to_string())??;
        Ok(Hook { window, thread })
    }

    fn stop(self) {
        // SAFETY: posting to a window of our own thread; DefWindowProc destroys it on close.
        let posted = unsafe {
            PostMessageW(
                Some(HWND(self.window as *mut _)),
                WM_CLOSE,
                WPARAM(0),
                LPARAM(0),
            )
        };
        if posted.is_ok() {
            let _ = self.thread.join();
        }
    }
}

// ---- Modes -------------------------------------------------------------------------------

unsafe extern "system" fn on_console_ctrl(_: u32) -> BOOL {
    taskbar_hide::restore();
    // Not handled: the default handler ends the process.
    BOOL(0)
}

/// Flashes this console's taskbar button after 3 s. Under Windows Terminal the console window
/// is a hidden stand-in owned by the real one, hence the root owner.
fn flash_later() {
    thread::spawn(|| {
        sleep(Duration::from_secs(3));
        // SAFETY: plain FFI calls; `info` is a valid FLASHWINFO with `cbSize` set.
        unsafe {
            let info = FLASHWINFO {
                cbSize: size_of::<FLASHWINFO>() as u32,
                hwnd: GetAncestor(GetConsoleWindow(), GA_ROOTOWNER),
                dwFlags: FLASHW_TRAY | FLASHW_TIMERNOFG,
                uCount: 0,
                dwTimeout: 0,
            };
            let _ = FlashWindowEx(&info);
        }
    });
}

/// Asks every scenario; stops at `q` or when stdin ends.
fn checklist(out: &mut Out) {
    for (i, scenario) in SCENARIOS.iter().enumerate() {
        let question = format!("\n{}. {scenario} (y/n/s = skip/q = quit)", i + 1);
        loop {
            let Some(answer) = try_ask(out, &question) else {
                out.line("No input, ending.");
                return;
            };
            match answer.to_ascii_lowercase().as_str() {
                "y" | "n" | "s" | "n/a" => break,
                "q" => return,
                "f" => {
                    println!("Flashing in 3 s: click another window now.");
                    flash_later();
                }
                _ => {}
            }
        }
    }
}

/// `veneer-probe hide`: interactive, for a real PC.
pub fn run(out: &mut Out) -> bool {
    out.line(&format!("veneer-probe {} hide", env!("CARGO_PKG_VERSION")));
    if taskbar_hide::note_exists() {
        out.line("Leftover from an earlier run: restoring first");
        if !taskbar_hide::restore() {
            out.line("!! could not restore the leftover; is Explorer running?");
            return false;
        }
        sleep(Duration::from_secs(2));
        taskbar_hide::settle();
    }
    out.line(
        "WARNING: quit Veneer's tray agent and Seelen UI (or other taskbar tools) first, because they also manage auto-hide.",
    );
    if no_taskbar(out) {
        return true;
    }
    for name in ["CurrentBuild", "UBR", "DisplayVersion"] {
        out.line(&format!("{name}: {}", diag::nt(name)));
    }
    out.line(&diag::taskbar_position());
    out.line(&state_line());
    let original = shell::appbar_state();

    // Guard first: without it nothing is hidden.
    if let Err(e) = spawn_guard() {
        out.line(&format!("cannot start the guard, nothing changed: {e}"));
        return false;
    }
    // SAFETY: `on_console_ctrl` is a valid handler for the life of the process.
    if let Err(e) = unsafe { SetConsoleCtrlHandler(Some(on_console_ctrl), true) } {
        out.line(&format!("no console handler (the guard still works): {e}"));
    }
    shared();
    if let Err(e) = taskbar_hide::hide() {
        out.line(&format!("hide failed: {e}"));
        taskbar_hide::restore();
        return false;
    }
    let hook = match Hook::start() {
        Ok(h) => h,
        Err(e) => {
            out.line(&format!("cannot watch the taskbar: {e}"));
            taskbar_hide::restore();
            return false;
        }
    };
    out.line("\nThe taskbar should be hidden now. Try each of these:");
    checklist(out);

    hook.stop();
    out.line("\n== Times the taskbar showed itself again ==");
    {
        let reshows = shared()
            .reshows
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if reshows.is_empty() {
            out.line("none");
        }
        for r in reshows.iter() {
            out.line(&r.line());
        }
    }
    for line in shared()
        .events
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
    {
        out.line(line);
    }
    out.line(&format!(
        "Safety net (not the hook) had to act {} time(s).",
        shared().safety_net.load(Ordering::Relaxed)
    ));

    let restored = taskbar_hide::restore();
    if !restored {
        out.line("!! could not restore yet; the guard keeps trying after this window closes.");
    }
    sleep(Duration::from_secs(2));
    if taskbar_hide::settle() {
        out.line("The taskbar was stuck in view; toggled auto-hide once.");
    }
    out.line("\n== Final state ==");
    out.line(&diag::taskbar_position());
    out.line(&state_line());
    out.line(&format!(
        "Same as before hiding: {}",
        shell::appbar_state() == original
    ));
    out.line(
        "\nKill tests: run `veneer-probe hide` again, then (a) close this console window with X, (b) in Task Manager use End task, (c) End process tree. Each time the taskbar must come back within ~3 s. Run `veneer-probe hide` once more afterwards: it reports any leftover.",
    );
    restored
}

/// `veneer-probe restore`: emergency. `true` when the taskbar is visible in its old state.
pub fn restore(out: &mut Out) -> bool {
    out.line("veneer-probe restore");
    let noted = taskbar_hide::note_exists()
        .then(|| veneer_win::hide_plan::restore_state(taskbar_hide::noted_state()));
    out.line(&format!("before: {}", taskbar_hide::describe()));
    let restored = taskbar_hide::restore();
    sleep(Duration::from_secs(2));
    taskbar_hide::settle();
    out.line(&format!("after: {}", taskbar_hide::describe()));
    out.line(&diag::taskbar_position());
    out.line(&state_line());
    let ok = restored
        && taskbar_hide::is_shown_now()
        && noted.is_none_or(|state| shell::appbar_state() == state);
    out.line(if ok { "restore: OK" } else { "restore: FAILED" });
    ok
}

// ---- Self-tests for CI -------------------------------------------------------------------

fn timeline(out: &mut Out, label: &str) {
    let start = Instant::now();
    let mut last = None;
    let mut changes = Vec::new();
    while start.elapsed() < Duration::from_millis(1500) {
        let now: Vec<bool> = taskbar_hide::explorer_bars()
            .into_iter()
            .map(taskbar_hide::is_visible)
            .collect();
        if last.as_ref() != Some(&now) {
            changes.push(format!("{}ms {now:?}", start.elapsed().as_millis()));
            last = Some(now);
        }
        sleep(Duration::from_millis(2));
    }
    out.line(&format!("visible {label}: {}", changes.join(", ")));
}

/// `hide` then `restore` in one process.
pub fn selftest(out: &mut Out) -> bool {
    if no_taskbar(out) {
        return true;
    }
    if !taskbar_hide::restore() {
        out.line("FAIL: could not restore a leftover");
        return false;
    }
    let original = shell::appbar_state();
    out.line(&format!("before: {}", taskbar_hide::describe()));
    let limit = Duration::from_secs(3);
    if let Err(e) = taskbar_hide::hide() {
        out.line(&format!("FAIL: hide: {e}"));
        taskbar_hide::restore();
        return false;
    }
    // TEMPORARY diagnosis.
    timeline(out, "after hide()");
    let asked = taskbar_hide::cover();
    out.line(&format!("cover() again asked {asked}"));
    timeline(out, "after second cover()");
    for bar in taskbar_hide::explorer_bars() {
        use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, ShowWindow};
        unsafe {
            windows::Win32::Foundation::SetLastError(Default::default());
            let was = ShowWindow(bar, SW_HIDE);
            let err = windows::Win32::Foundation::GetLastError();
            out.line(&format!(
                "sync ShowWindow(SW_HIDE): was visible {}, last error {}",
                was.as_bool(),
                err.0
            ));
        }
    }
    timeline(out, "after sync ShowWindow");
    let hidden = wait_for(limit, || {
        taskbar_hide::is_hidden_now() && shell::appbar_state() & AUTOHIDE != 0
    });
    out.line(&format!("hidden: {}", taskbar_hide::describe()));
    let restored = taskbar_hide::restore();
    let back = wait_for(limit, || {
        taskbar_hide::is_shown_now() && shell::appbar_state() == original
    });
    out.line(&format!("restored: {}", taskbar_hide::describe()));
    let note_gone = !taskbar_hide::note_exists();
    let ok = hidden && restored && back && note_gone;
    out.line(&format!(
        "hide-selftest: {} (original state {original}; hidden {hidden}, restore returned {restored}, visible and original state {back}, note gone {note_gone})",
        if ok { "PASS" } else { "FAIL" }
    ));
    ok
}

fn original_path() -> io::Result<std::path::PathBuf> {
    Ok(taskbar_hide::probe_dir()?.join("original.txt"))
}

/// Hides with the guard running and waits to be killed.
pub fn hold(out: &mut Out) -> bool {
    if no_taskbar(out) {
        return true;
    }
    if !taskbar_hide::restore() {
        out.line("FAIL: could not restore a leftover");
        return false;
    }
    let saved = original_path().and_then(|p| std::fs::write(p, encode(shell::appbar_state())));
    if let Err(e) = saved {
        out.line(&format!("FAIL: cannot save the original state: {e}"));
        return false;
    }
    if let Err(e) = spawn_guard() {
        out.line(&format!("FAIL: cannot start the guard: {e}"));
        return false;
    }
    if let Err(e) = taskbar_hide::hide() {
        out.line(&format!("FAIL: hide: {e}"));
        taskbar_hide::restore();
        return false;
    }
    out.line(&format!("holding (pid {})", std::process::id()));
    let _ = io::stdout().flush();
    sleep(Duration::from_secs(120));
    out.line("not killed; restoring");
    let restored = taskbar_hide::restore();
    sleep(Duration::from_secs(2));
    taskbar_hide::settle();
    restored
}

/// Whether there is nothing to check: no taskbar, and `hide-hold` never got to hide one.
fn nothing_to_check(out: &mut Out) -> bool {
    let held = original_path().is_ok_and(|p| p.exists());
    !held && no_taskbar(out)
}

/// `hide-check-hidden`: exit code for "the taskbar is hidden right now".
pub fn check_hidden(out: &mut Out) -> bool {
    if nothing_to_check(out) {
        return true;
    }
    let ok = wait_for(Duration::from_secs(3), || {
        taskbar_hide::note_exists()
            && taskbar_hide::is_hidden_now()
            && shell::appbar_state() & AUTOHIDE != 0
    });
    out.line(&format!(
        "hide-check-hidden: {}; {}",
        if ok { "PASS" } else { "FAIL" },
        taskbar_hide::describe()
    ));
    ok
}

/// `hide-check <seconds>`: waits for someone else (the guard) to have given the taskbar back.
pub fn check(out: &mut Out, seconds: Option<String>) -> bool {
    if nothing_to_check(out) {
        return true;
    }
    let Some(seconds) = seconds.and_then(|s| s.parse::<u64>().ok()) else {
        out.line("usage: veneer-probe hide-check <seconds>");
        return false;
    };
    let original = original_path()
        .and_then(std::fs::read_to_string)
        .ok()
        .and_then(|t| decode(&t));
    let Some(original) = original else {
        out.line("FAIL: no original.txt from hide-hold");
        return false;
    };
    let start = Instant::now();
    let ok = wait_for(Duration::from_secs(seconds), || {
        !taskbar_hide::note_exists()
            && taskbar_hide::is_shown_now()
            && shell::appbar_state() == original
    });
    out.line(&format!(
        "hide-check: {} after {} ms (original state {original}; note gone {}, all visible {}); {}",
        if ok { "PASS" } else { "FAIL" },
        start.elapsed().as_millis(),
        !taskbar_hide::note_exists(),
        taskbar_hide::is_shown_now(),
        taskbar_hide::describe()
    ));
    ok
}
