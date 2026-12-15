//! Command line: `veneer apply|restore|reset|status|import|export`. Any argument means "no
//! window", except a single `.veneer` file, which opens the window (see `main`).

use veneer_core::packs::{self, PackMeta};
use veneer_core::{
    ApplyOptions, ApplyReport, Backend, CoreError, Outcome, Reason, Settings, Store,
};

use crate::app::{all_presets, make_backend, open_store};
use crate::i18n::{Lang, t};

const USAGE: &str = "Veneer: one-click Windows 11 theming

Usage:
  veneer                         open the window
  veneer apply <preset-id> [--force] [--quiet]
                                 apply a preset (with your saved tweaks and Keep-mine choices);
                                 --force takes the current look as the original if the record
                                 of the original look was lost; --quiet prints nothing (the
                                 exit code tells), as the tray agent runs it
  veneer restore                 put the PC back as it was before Veneer
  veneer reset                   reset to the Windows default look
  veneer status                  Windows build, snapshot, marker, selected preset
  veneer exclude list            executables whose windows the tray agent never restyles
  veneer exclude add <exe>       leave <exe> (a file name such as game.exe) alone
  veneer exclude remove <exe>    style <exe> again
  veneer agent                   run the background agent (tray icon + window styling); the app
                                 starts it by itself when a theme styles other apps' windows
  veneer agent --shutdown        stop the agent and give the windows their normal look back
  veneer import <file.veneer>    add a theme pack to your presets
  veneer export <preset-id> <file.veneer> [--author NAME]
                                 save a preset, with your tweaks, as a shareable theme pack
                                 (the author defaults to the name last used in the window)
  veneer <file.veneer>           open the window and ask whether to import the pack
  veneer --help

Output lines are `[ok]`, `[skip]` or `[fail]`, then the item and the reason.
Exit codes: 0 done, 1 some item failed, 2 could not run (unknown preset, original look lost
without --force, Windows not supported, a theme pack that cannot be read or written).";

fn text(key: &str) -> String {
    t(Lang::En, key).into_owned()
}

fn reason(r: &Reason) -> String {
    match &r.detail {
        Some(d) => format!("{}: {d}", text(r.key)),
        None => text(r.key),
    }
}

/// `[ok] item`, `[skip] item: reason`, `[fail] item: reason`, one per report item.
pub fn report_lines(report: &ApplyReport) -> Vec<String> {
    let mut lines: Vec<String> = report
        .items
        .iter()
        .map(|i| {
            let item = text(i.item.key());
            match &i.outcome {
                Outcome::Ok => format!("[ok] {item}"),
                Outcome::Skipped(r) => format!("[skip] {item}: {}", reason(r)),
                Outcome::Failed(r) => format!("[fail] {item}: {}", reason(r)),
            }
        })
        .collect();
    if report.needs_explorer_restart {
        lines.push(format!("[note] {}", text("ui.restart_explorer")));
    }
    lines
}

fn finish(report: &ApplyReport, quiet: bool) -> i32 {
    if !quiet {
        for line in report_lines(report) {
            println!("{line}");
        }
    }
    i32::from(report.has_failures())
}

fn error(e: &CoreError, quiet: bool) -> i32 {
    if !quiet {
        eprintln!("error: {e}");
    }
    2
}

pub fn run(args: &[String]) -> i32 {
    let command = args.first().map(String::as_str).unwrap_or("");
    if matches!(command, "--help" | "-h" | "help") {
        println!("{USAGE}");
        return 0;
    }
    if !matches!(
        command,
        "apply" | "restore" | "reset" | "status" | "import" | "export" | "exclude" | "agent"
    ) {
        eprintln!("unknown command {command:?}\n\n{USAGE}");
        return 2;
    }
    let store = open_store();
    // `apply --quiet`: no console output at all, only the exit code.
    let quiet = command == "apply" && args.iter().any(|a| a == "--quiet");
    match command {
        "import" => return import(args, &store),
        "export" => return export(args, &store),
        "exclude" => return exclude(args, &store),
        "agent" => return agent(args, &store),
        _ => {}
    }
    let mut backend = make_backend(store.clone());
    let caps = backend.capabilities();
    if command == "status" {
        return status(&store, backend.as_ref(), &caps);
    }
    // Only `apply` is blocked (as in the window): restore and reset must stay possible, e.g.
    // after high contrast was switched on.
    if command == "apply" {
        if !caps.supported() {
            if !quiet {
                eprintln!("{}", text("ui.banner.unsupported"));
            }
            return 2;
        }
        if caps.high_contrast {
            if !quiet {
                eprintln!("{}", text("ui.banner.contrast"));
            }
            return 2;
        }
    }
    // One engine run at a time across the window, the agent and other command lines.
    let _lock = match veneer_win::apply_lock::acquire(veneer_win::apply_lock::DEFAULT_WAIT) {
        Ok(l) => l,
        Err(e) => {
            if !quiet {
                eprintln!("error: {e}");
            }
            return 2;
        }
    };
    let result = match command {
        "apply" => apply(args, &store, backend.as_mut(), quiet),
        "restore" => match veneer_core::restore_original(backend.as_mut(), &store) {
            Ok(Some(r)) => {
                if !r.has_failures() {
                    let _ = store.clear_applied();
                }
                Ok(r)
            }
            Ok(None) => {
                println!("Nothing to restore: Veneer has not changed this PC.");
                return 0;
            }
            Err(e) => Err(e),
        },
        _ => veneer_core::reset_to_windows_default(backend.as_mut(), &store).inspect(|r| {
            if !r.has_failures() {
                let _ = store.clear_applied();
            }
        }),
    };
    match result {
        Ok(report) => finish(&report, quiet),
        Err(CoreError::SnapshotLost) => {
            if !quiet {
                eprintln!(
                    "error: the record of your original look is gone. Run `veneer reset` to go to \
                     the Windows default, or add --force to take the current look as the original."
                );
            }
            2
        }
        Err(e) => error(&e, quiet),
    }
}

fn apply(
    args: &[String],
    store: &Store,
    backend: &mut dyn Backend,
    quiet: bool,
) -> Result<ApplyReport, CoreError> {
    let force = args.iter().any(|a| a == "--force");
    let Some(id) = args.iter().skip(1).find(|a| !a.starts_with("--")) else {
        if !quiet {
            eprintln!("usage: veneer apply <preset-id> [--force] [--quiet]");
        }
        std::process::exit(2);
    };
    let presets = all_presets(store);
    let Some(base) = presets.iter().find(|p| &p.id == id) else {
        if !quiet {
            let ids: Vec<&str> = presets.iter().map(|p| p.id.as_str()).collect();
            eprintln!("no preset {id:?}; choose one of: {}", ids.join(", "));
        }
        std::process::exit(2);
    };
    let settings = store.load_settings().unwrap_or_default();
    let preset = match settings.presets.get(id) {
        Some(ov) => ov.resolve(base),
        None => base.clone(),
    };
    let opts = options(&settings);
    let report = if force {
        veneer_core::apply_preset_force_new_snapshot(backend, store, &preset, &opts)?
    } else {
        veneer_core::apply_preset(backend, store, &preset, &opts)?
    };
    if veneer_core::report_took_effect(&report)
        && let Err(e) = store.record_applied(&preset)
        && !quiet
    {
        eprintln!("warning: cannot record the applied preset: {e}");
    }
    Ok(report)
}

/// `veneer agent [--shutdown | --autostart]`; `--autostart` is what the Run entry passes.
#[cfg(windows)]
fn agent(args: &[String], store: &Store) -> i32 {
    if args.iter().any(|a| a == "--shutdown") {
        return veneer_win::agent::shutdown();
    }
    crate::logging::init(store);
    let settings = store.load_settings().unwrap_or_default();
    let lang = settings
        .language
        .as_deref()
        .and_then(Lang::from_code)
        .unwrap_or_else(Lang::detect);
    let tr = |key: &str| t(lang, key).into_owned();
    let Ok(exe) = std::env::current_exe() else {
        eprintln!("error: cannot find this program's own path");
        return 2;
    };
    veneer_win::agent::run(veneer_win::agent::AgentOptions {
        store: store.clone(),
        exe,
        strings: veneer_win::agent::AgentStrings {
            tooltip: tr("agent.tooltip"),
            open: tr("agent.open"),
            pause: tr("agent.pause"),
            quit: tr("agent.quit"),
            theme: tr("agent.theme"),
        },
        autostart: args.iter().any(|a| a == "--autostart"),
    })
}

#[cfg(not(windows))]
fn agent(_args: &[String], _store: &Store) -> i32 {
    eprintln!("The agent only runs on Windows.");
    2
}

/// `veneer exclude list|add <exe>|remove <exe>`.
fn exclude(args: &[String], store: &Store) -> i32 {
    let usage = "usage: veneer exclude list | add <exe> | remove <exe>";
    let mut settings = store.load_settings().unwrap_or_default();
    let name = args.get(2).map(|a| veneer_core::window_style::exe_key(a));
    match (args.get(1).map(String::as_str), name) {
        (Some("list"), None) => {
            for e in &settings.window_exclude {
                println!("{e}");
            }
            return 0;
        }
        (Some("add"), Some(n)) if !n.is_empty() => {
            if !settings.window_exclude.contains(&n) {
                settings.window_exclude.push(n.clone());
            }
            println!("[ok] {n} is left alone");
        }
        (Some("remove"), Some(n)) if !n.is_empty() => {
            settings.window_exclude.retain(|e| *e != n);
            println!("[ok] {n} is styled again");
        }
        _ => {
            eprintln!("{usage}");
            return 2;
        }
    }
    if let Err(e) = store.save_settings(&settings) {
        eprintln!("error: {e}");
        return 2;
    }
    // A running agent reads the list from its own file: update it in place.
    if let Some(mut cfg) = store.load_window_style() {
        cfg.exclude = settings.window_exclude.clone();
        if store.save_window_style(&cfg).is_ok() {
            #[cfg(windows)]
            veneer_win::agent::post_reload();
        }
    }
    0
}

/// `veneer import <file>`: no backend needed, only the theme folder.
fn import(args: &[String], store: &Store) -> i32 {
    let [_, file] = args else {
        eprintln!("usage: veneer import <file.veneer>");
        return 2;
    };
    match packs::import_pack(store, std::path::Path::new(file)) {
        Ok(done) => {
            println!(
                "[ok] imported {:?} by {} as {}",
                done.name, done.meta.author, done.id
            );
            for w in &done.warnings {
                println!("[note] {w}");
            }
            0
        }
        Err(e) => {
            eprintln!("error: {e}");
            2
        }
    }
}

/// `veneer export <id> <file> [--author NAME]`: the preset with the user's saved tweaks.
fn export(args: &[String], store: &Store) -> i32 {
    let usage = "usage: veneer export <preset-id> <file.veneer> [--author NAME]";
    let mut positional = Vec::new();
    let mut author = None;
    let mut rest = args.iter().skip(1);
    while let Some(a) = rest.next() {
        if a == "--author" {
            match rest.next() {
                Some(name) => author = Some(name.clone()),
                None => {
                    eprintln!("{usage}");
                    return 2;
                }
            }
        } else {
            positional.push(a);
        }
    }
    let [id, file] = positional.as_slice() else {
        eprintln!("{usage}");
        return 2;
    };
    let presets = all_presets(store);
    let Some(base) = presets.iter().find(|p| &p.id == *id) else {
        let ids: Vec<&str> = presets.iter().map(|p| p.id.as_str()).collect();
        eprintln!("no preset {id:?}; choose one of: {}", ids.join(", "));
        return 2;
    };
    let settings = store.load_settings().unwrap_or_default();
    let preset = match settings.presets.get(*id) {
        Some(ov) => ov.resolve(base),
        None => base.clone(),
    };
    let author = author
        .filter(|a| !a.trim().is_empty())
        .unwrap_or(settings.author);
    match packs::export_pack(&preset, &PackMeta::new(author), std::path::Path::new(file)) {
        Ok(warnings) => {
            println!("[ok] exported {:?} to {file}", preset.name);
            for w in &warnings {
                println!("[note] {w}");
            }
            0
        }
        Err(e) => {
            eprintln!("error: {e}");
            2
        }
    }
}

/// The user's "Keep mine" choices as engine options.
pub fn options(settings: &Settings) -> ApplyOptions {
    ApplyOptions {
        locked: settings.locked.clone(),
        replace_slideshow: settings.replace_slideshow,
        window_exclude: settings.window_exclude.clone(),
    }
}

fn status(store: &Store, backend: &dyn Backend, caps: &veneer_core::Capabilities) -> i32 {
    let settings = store.load_settings().unwrap_or_default();
    println!("backend: {}", backend.name());
    println!(
        "Windows build: {}.{} {} (supported: {})",
        caps.build,
        caps.ubr,
        caps.display_version,
        caps.supported()
    );
    println!("high contrast: {}", caps.high_contrast);
    println!("protected settings: {:?}", caps.protected);
    println!("snapshot of the original look: {}", store.snapshot_exists());
    println!("applied marker: {}", backend.marker());
    println!(
        "selected preset: {}",
        settings.selected.as_deref().unwrap_or("(none)")
    );
    0
}
