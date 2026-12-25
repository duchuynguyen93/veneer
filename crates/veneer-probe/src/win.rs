//! The Windows-only part of the probe.

mod dwm;
mod hide;
mod taskbar;

use std::fs::File;
use std::io::{self, BufRead, Write};
use std::thread::sleep;
use std::time::Duration;

use veneer_core::{Backend, Captured, SettingKey, SettingValue};
use veneer_win::{WinBackend, diag, set_dpi_awareness, shell};

/// Prints to the screen and to the report file.
struct Out {
    file: File,
    path: String,
}

impl Out {
    fn new() -> io::Result<Out> {
        let path = format!("veneer-probe-{}.txt", diag::timestamp());
        Ok(Out {
            file: File::create(&path)?,
            path,
        })
    }

    fn line(&mut self, text: &str) {
        println!("{text}");
        let _ = writeln!(self.file, "{text}");
    }

    fn footer(&mut self) {
        let path = self.path.clone();
        self.line("");
        self.line(&format!("Report saved to {path}"));
        self.line("Send this file to the developer.");
    }
}

fn read_line() -> String {
    let mut s = String::new();
    let _ = io::stdin().lock().read_line(&mut s);
    s.trim().to_string()
}

/// Like [`ask`], but `None` when stdin has ended (closed, or not a console) or cannot be read,
/// which `ask` cannot tell from a plain Enter.
fn try_ask(out: &mut Out, question: &str) -> Option<String> {
    print!("{question} ");
    let _ = io::stdout().flush();
    let mut s = String::new();
    let read = io::stdin().lock().read_line(&mut s);
    let answer = match read {
        Ok(0) | Err(_) => None,
        Ok(_) => Some(s.trim().to_string()),
    };
    if answer.is_none() {
        println!();
    }
    let _ = writeln!(
        out.file,
        "{question} {}",
        answer.as_deref().unwrap_or("(no input)")
    );
    answer
}

fn ask(out: &mut Out, question: &str) -> String {
    print!("{question} ");
    let _ = io::stdout().flush();
    let answer = read_line();
    let _ = writeln!(out.file, "{question} {answer}");
    answer
}

fn yes(answer: &str) -> bool {
    answer.eq_ignore_ascii_case("y") || answer.eq_ignore_ascii_case("yes")
}

pub fn run() {
    set_dpi_awareness();
    // The child of `dwm`: no report file, stdout carries the handshake. The guard of `hide`:
    // no report file and no output at all.
    match std::env::args().nth(1).as_deref() {
        Some("host-window") => {
            dwm::host_window();
            return;
        }
        Some("guard-launch") => hide::guard_launch(std::env::args().nth(2)),
        Some("guard") => {
            hide::guard(std::env::args().nth(2));
            return;
        }
        _ => {}
    }
    let mut out = match Out::new() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("cannot create the report file here: {e}");
            std::process::exit(1);
        }
    };
    let mut ok = true;
    match std::env::args().nth(1).as_deref() {
        None => report(&mut out),
        Some("diff") => diff(&mut out),
        Some("live") => live(&mut out),
        Some("dwm") => dwm::run(&mut out),
        Some("taskbar") => taskbar::run(&mut out),
        Some("hide") => ok = hide::run(&mut out),
        Some("restore") => ok = hide::restore(&mut out),
        Some("hide-selftest") => ok = hide::selftest(&mut out),
        Some("hide-hold") => ok = hide::hold(&mut out),
        Some("hide-check") => ok = hide::check(&mut out, std::env::args().nth(2)),
        Some("hide-check-hidden") => ok = hide::check_hidden(&mut out),
        Some(other) => {
            out.line(&format!(
                "unknown mode {other:?}; use: veneer-probe [diff|live|dwm|taskbar|hide|restore]"
            ));
            std::process::exit(2);
        }
    }
    out.footer();
    if !ok {
        std::process::exit(1);
    }
}

fn report(out: &mut Out) {
    out.line(&format!(
        "veneer-probe {} report",
        env!("CARGO_PKG_VERSION")
    ));
    out.line(&diag::report());
    cursors(out);
}

/// Raw dump of the cursor scheme: names, registry types, values with `%vars%` left unexpanded.
fn cursors(out: &mut Out) {
    use windows_registry::{CURRENT_USER, Type};
    let ty_name = |t: Type| match t {
        Type::U32 => "REG_DWORD".to_string(),
        Type::U64 => "REG_QWORD".to_string(),
        Type::String => "REG_SZ".to_string(),
        Type::ExpandString => "REG_EXPAND_SZ".to_string(),
        Type::MultiString => "REG_MULTI_SZ".to_string(),
        Type::Bytes => "REG_BINARY".to_string(),
        Type::Other(n) => format!("type {n}"),
    };
    let show = |name: &str, v: &windows_registry::Value| {
        let data = match v.ty() {
            Type::U32 if v.len() >= 4 => {
                let n = u32::from_le_bytes([v[0], v[1], v[2], v[3]]);
                format!("{n} (0x{n:08X})")
            }
            Type::String | Type::ExpandString | Type::MultiString => {
                format!("{:?}", String::from_utf16_lossy(v.as_wide()))
            }
            _ => format!("{:02X?}", &**v),
        };
        let name = if name.is_empty() { "(Default)" } else { name };
        format!("  {name} [{}] = {data}", ty_name(v.ty()))
    };
    for path in [
        r"Control Panel\Cursors",
        r"Software\Microsoft\Accessibility",
    ] {
        out.line(&format!("\nHKCU\\{path} (raw, not expanded)"));
        let key = match CURRENT_USER.open(path) {
            Ok(k) => k,
            Err(e) => {
                out.line(&format!("  cannot open: {e}"));
                continue;
            }
        };
        let accessibility = path.ends_with("Accessibility");
        match key.values() {
            Ok(values) => {
                for (name, v) in values {
                    if !accessibility
                        || ["CursorType", "CursorSize", "CursorColor"].contains(&name.as_str())
                    {
                        out.line(&show(&name, &v));
                    }
                }
            }
            Err(e) => out.line(&format!("  cannot list values: {e}")),
        }
    }
}

fn diff(out: &mut Out) {
    out.line("veneer-probe diff: finds which values change when you change something in Windows.");
    let mut before = diag::dump_all();
    out.line(&format!("Recorded {} values.", before.len()));
    loop {
        let answer = ask(
            out,
            "Now change something in Windows Settings (e.g. pick another accent color), then press Enter (q to quit):",
        );
        if answer.eq_ignore_ascii_case("q") {
            break;
        }
        let after = diag::dump_all();
        let changes = diag::diff(&before, &after);
        if changes.is_empty() {
            out.line("No watched value changed.");
        } else {
            out.line(&format!("{} value(s) changed:", changes.len()));
            for c in changes {
                out.line(&c);
            }
        }
        before = after;
    }
}

/// One reversible experiment: write `to`, broadcast, wait, ask, put `original` back.
fn experiment(out: &mut Out, backend: &mut WinBackend, key: SettingKey, to: u32, question: &str) {
    let original = backend.read(key);
    out.line(&format!(
        "\n-- {key:?}: currently {original:?}, will try {to} --"
    ));
    if !yes(&ask(out, "Run this experiment? (y/n)")) {
        out.line("skipped");
        return;
    }
    let restore = |out: &mut Out, backend: &mut WinBackend| {
        let value = match &original {
            Captured::Value(v) => Some(v.clone()),
            _ => None,
        };
        match backend.write(key, value.as_ref()) {
            Ok(()) => out.line(&format!("{key:?} put back to {original:?}")),
            Err(e) => out.line(&format!(
                "!! could not put {key:?} back to {original:?}: {e}. Set it back by hand."
            )),
        }
        shell::broadcast_setting_change();
    };
    if let Err(e) = backend.write(key, Some(&SettingValue::Dword(to))) {
        out.line(&format!("write failed: {e}"));
        return;
    }
    shell::broadcast_setting_change();
    sleep(Duration::from_secs(2));
    let seen = ask(out, question);
    out.line(&format!("{key:?}: after broadcast, change visible: {seen}"));
    if !yes(&seen)
        && yes(&ask(
            out,
            "Restart Explorer to see whether it shows then? This closes your taskbar for a moment. (y/n)",
        ))
    {
        match backend.restart_explorer() {
            Ok(()) => {
                sleep(Duration::from_secs(2));
                let seen = ask(
                    out,
                    "After the Explorer restart, is the change visible? (y/n)",
                );
                out.line(&format!(
                    "{key:?}: after Explorer restart, change visible: {seen}"
                ));
            }
            Err(e) => out.line(&format!("restart failed: {e}")),
        }
    }
    restore(out, backend);
    sleep(Duration::from_secs(1));
}

fn live(out: &mut Out) {
    out.line("veneer-probe live: flips a few settings, asks what you see, puts each back.");
    let mut backend = WinBackend::new();
    let dword = |b: &WinBackend, k| match b.read(k) {
        Captured::Value(SettingValue::Dword(n)) => Some(n),
        _ => None,
    };

    let al = dword(&backend, SettingKey::TaskbarAl).unwrap_or(1);
    experiment(
        out,
        &mut backend,
        SettingKey::TaskbarAl,
        u32::from(al == 0),
        "Did the taskbar icons move? (y/n)",
    );

    let tv = dword(&backend, SettingKey::ShowTaskView).unwrap_or(1);
    experiment(
        out,
        &mut backend,
        SettingKey::ShowTaskView,
        u32::from(tv == 0),
        "Did the Task view button appear or disappear? (y/n)",
    );

    let search = dword(&backend, SettingKey::SearchMode).unwrap_or(2);
    experiment(
        out,
        &mut backend,
        SettingKey::SearchMode,
        if search == 0 { 1 } else { 0 },
        "Did the Search button change? (y/n)",
    );

    match dword(&backend, SettingKey::SystemLight) {
        Some(0) => {
            let cp = dword(&backend, SettingKey::ColorPrevalenceTaskbar).unwrap_or(0);
            experiment(
                out,
                &mut backend,
                SettingKey::ColorPrevalenceTaskbar,
                u32::from(cp == 0),
                "Did the taskbar colour change? (y/n)",
            );
        }
        other => out.line(&format!(
            "\nSkipping accent-on-taskbar: it only works when Windows mode is dark (SystemUsesLightTheme = {other:?})."
        )),
    }
}
