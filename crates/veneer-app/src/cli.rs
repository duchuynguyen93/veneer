//! Command line: `veneer apply|restore|reset|status`. Any argument means "no window".

use veneer_core::{
    ApplyOptions, ApplyReport, Backend, CoreError, Outcome, Reason, Settings, Store, presets,
};

use crate::app::{make_backend, open_store};
use crate::i18n::{Lang, t};

const USAGE: &str = "Veneer: one-click Windows 11 theming

Usage:
  veneer                         open the window
  veneer apply <preset-id> [--force]
                                 apply a preset (with your saved tweaks and Keep-mine choices);
                                 --force takes the current look as the original if the record
                                 of the original look was lost
  veneer restore                 put the PC back as it was before Veneer
  veneer reset                   reset to the Windows default look
  veneer status                  Windows build, snapshot, marker, selected preset
  veneer --help

Output lines are `[ok]`, `[skip]` or `[fail]`, then the item and the reason.
Exit codes: 0 done, 1 some item failed, 2 could not run (unknown preset, original look lost
without --force, Windows not supported).";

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

fn finish(report: &ApplyReport) -> i32 {
    for line in report_lines(report) {
        println!("{line}");
    }
    i32::from(report.has_failures())
}

fn error(e: &CoreError) -> i32 {
    eprintln!("error: {e}");
    2
}

pub fn run(args: &[String]) -> i32 {
    let command = args.first().map(String::as_str).unwrap_or("");
    if matches!(command, "--help" | "-h" | "help") {
        println!("{USAGE}");
        return 0;
    }
    if !matches!(command, "apply" | "restore" | "reset" | "status") {
        eprintln!("unknown command {command:?}\n\n{USAGE}");
        return 2;
    }
    let store = open_store();
    let mut backend = make_backend();
    let caps = backend.capabilities();
    if command == "status" {
        return status(&store, backend.as_ref(), &caps);
    }
    // Only `apply` is blocked (as in the window): restore and reset must stay possible, e.g.
    // after high contrast was switched on.
    if command == "apply" {
        if !caps.supported() {
            eprintln!("{}", text("ui.banner.unsupported"));
            return 2;
        }
        if caps.high_contrast {
            eprintln!("{}", text("ui.banner.contrast"));
            return 2;
        }
    }
    let result = match command {
        "apply" => apply(args, &store, backend.as_mut()),
        "restore" => match veneer_core::restore_original(backend.as_mut(), &store) {
            Ok(Some(r)) => Ok(r),
            Ok(None) => {
                println!("Nothing to restore: Veneer has not changed this PC.");
                return 0;
            }
            Err(e) => Err(e),
        },
        _ => veneer_core::reset_to_windows_default(backend.as_mut(), &store),
    };
    match result {
        Ok(report) => finish(&report),
        Err(CoreError::SnapshotLost) => {
            eprintln!(
                "error: the record of your original look is gone. Run `veneer reset` to go to the \
                 Windows default, or add --force to take the current look as the original."
            );
            2
        }
        Err(e) => error(&e),
    }
}

fn apply(
    args: &[String],
    store: &Store,
    backend: &mut dyn Backend,
) -> Result<ApplyReport, CoreError> {
    let force = args.iter().any(|a| a == "--force");
    let Some(id) = args.iter().skip(1).find(|a| !a.starts_with("--")) else {
        eprintln!("usage: veneer apply <preset-id> [--force]");
        std::process::exit(2);
    };
    let presets = presets::builtin();
    let Some(base) = presets.iter().find(|p| &p.id == id) else {
        let ids: Vec<&str> = presets.iter().map(|p| p.id.as_str()).collect();
        eprintln!("no preset {id:?}; choose one of: {}", ids.join(", "));
        std::process::exit(2);
    };
    let settings = store.load_settings().unwrap_or_default();
    let preset = match settings.presets.get(id) {
        Some(ov) => ov.resolve(base),
        None => base.clone(),
    };
    let opts = options(&settings);
    if force {
        veneer_core::apply_preset_force_new_snapshot(backend, store, &preset, &opts)
    } else {
        veneer_core::apply_preset(backend, store, &preset, &opts)
    }
}

/// The user's "Keep mine" choices as engine options.
pub fn options(settings: &Settings) -> ApplyOptions {
    ApplyOptions {
        locked: settings.locked.clone(),
        replace_slideshow: settings.replace_slideshow,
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
