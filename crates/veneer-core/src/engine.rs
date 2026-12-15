//! Orchestration: snapshot, generate the wallpaper, apply; and the way back.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use image::ImageEncoder;
use image::codecs::png::{CompressionType, FilterType, PngEncoder};

use crate::backend::{
    ApplyItemKind, ApplyReport, Backend, Capabilities, MonitorInfo, Outcome, Reason, WallpaperPlan,
    build_report, look_values,
};
use crate::cursor::{self, CURSOR_KEYS, CursorLook, CursorRole, CursorWrite};
use crate::error::CoreError;
use crate::model::{CursorSpec, Preset, SystemLook, WindowStyle};
use crate::snapshot::{
    Captured, LockCategory, SettingKey, SettingValue, Snapshot, WallpaperKind, WallpaperOriginal,
};
use crate::store::Store;
use crate::wallpaper::{self, WallpaperSpec};
use crate::window_style::WindowStyleConfig;

mod plan;
pub use plan::{PlannedChange, plan_changes};

/// What the user asked for beyond the preset itself.
#[derive(Clone, Debug, Default)]
pub struct ApplyOptions {
    /// "Keep mine": categories left untouched.
    pub locked: BTreeSet<LockCategory>,
    /// Replace a slideshow or Spotlight background too.
    pub replace_slideshow: bool,
    /// Executables the window-style agent leaves alone (from the settings).
    pub window_exclude: Vec<String>,
}

/// Size used when the backend cannot list monitors.
const FALLBACK_SIZE: (u32, u32) = (2560, 1440);

/// Renders the preset's wallpaper at `size` and writes it as PNG (fast compression: at 4K a
/// noisy gradient would otherwise cost seconds).
pub fn write_wallpaper(
    spec: &WallpaperSpec,
    size: (u32, u32),
    out: &Path,
) -> Result<(), CoreError> {
    let img = wallpaper::render(spec, size.0, size.1);
    if let Some(parent) = out.parent() {
        fs::create_dir_all(parent)?;
    }
    let file = fs::File::create(out)?;
    PngEncoder::new_with_quality(
        std::io::BufWriter::new(file),
        CompressionType::Fast,
        FilterType::Sub,
    )
    .write_image(
        img.as_raw(),
        img.width(),
        img.height(),
        image::ExtendedColorType::Rgb8,
    )?;
    Ok(())
}

pub(crate) fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// `<preset-id>-<w>x<h>-<hash8>.png`, the hash covering the spec and the size, so the same
/// look at the same size always maps to the same file.
fn generated_name(id: &str, spec: &WallpaperSpec, size: (u32, u32)) -> Result<String, CoreError> {
    let mut key = serde_json::to_vec(spec)?;
    key.extend_from_slice(format!("|{}x{}", size.0, size.1).as_bytes());
    let hash = fnv1a64(&key) as u32;
    Ok(format!("{id}-{}x{}-{hash:08x}.png", size.0, size.1))
}

/// Whether `name` is `<id>-<w>x<h>-<8 hex>.png` (and not another preset whose id merely starts
/// with `<id>-`).
fn is_generated_for(name: &str, id: &str) -> bool {
    let Some(rest) = name
        .strip_prefix(id)
        .and_then(|r| r.strip_prefix('-'))
        .and_then(|r| r.strip_suffix(".png"))
    else {
        return false;
    };
    let mut parts = rest.splitn(2, 'x');
    let (Some(w), Some(tail)) = (parts.next(), parts.next()) else {
        return false;
    };
    let Some((h, hash)) = tail.split_once('-') else {
        return false;
    };
    let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    digits(w) && digits(h) && hash.len() == 8 && hash.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Renders (unless the right file is already there) one PNG for `size`.
fn ensure_generated(
    store: &Store,
    id: &str,
    spec: &WallpaperSpec,
    size: (u32, u32),
) -> Result<PathBuf, CoreError> {
    let path = store.wallpapers_dir().join(generated_name(id, spec, size)?);
    if path.is_file() {
        return Ok(path);
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    write_wallpaper(spec, size, &tmp)?;
    fs::rename(&tmp, &path)?;
    Ok(path)
}

/// Deletes this preset's generated wallpapers that are not in `keep`.
fn prune_generated(store: &Store, id: &str, keep: &[PathBuf]) {
    let Ok(entries) = fs::read_dir(store.wallpapers_dir()) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        if is_generated_for(&name.to_string_lossy(), id) && !keep.contains(&path) {
            let _ = fs::remove_file(path);
        }
    }
}

/// Case- and separator-insensitive "is `path` inside `dir`" (Windows paths).
fn is_inside(dir: &Path, path: &str) -> bool {
    let norm = |s: &str| s.to_lowercase().replace('\\', "/");
    let mut dir = norm(&dir.to_string_lossy());
    if !dir.ends_with('/') {
        dir.push('/');
    }
    norm(path).starts_with(&dir)
}

/// Copies one wallpaper file into `<dir>/backup/<name>.<ext>`; `None` when it is not a file.
fn backup_file(
    store: &Store,
    src: &Path,
    name: &str,
    fallback: Option<&Path>,
) -> Result<Option<String>, CoreError> {
    let dir = store.backup_dir();
    // After a restore the system points at our backup copy; reuse it instead of copying a
    // file onto itself (which would truncate it).
    if src.starts_with(&dir) && src.is_file() {
        return Ok(Some(src.display().to_string()));
    }
    // The original file may be gone; the system can still hold its pixels elsewhere.
    let (src, ext) = if src.is_file() {
        (
            src,
            src.extension().and_then(|e| e.to_str()).unwrap_or("img"),
        )
    } else if let Some(f) = fallback.filter(|f| f.is_file()) {
        (f, "jpg")
    } else {
        return Ok(None);
    };
    fs::create_dir_all(&dir)?;
    let dst = dir.join(format!("{name}.{ext}"));
    fs::copy(src, &dst)?;
    Ok(Some(dst.display().to_string()))
}

/// Backs up the wallpaper file(s) of a captured `Picture`: the single file, and each
/// per-monitor file. `fallback` stands in for a file that is already gone.
fn backup_wallpaper_files(
    store: &Store,
    original: &mut WallpaperOriginal,
    fallback: Option<&Path>,
) -> Result<(), CoreError> {
    let WallpaperKind::Picture { path, backup_copy } = &mut original.kind else {
        return Ok(());
    };
    *backup_copy = backup_file(store, Path::new(path.as_str()), "wallpaper", fallback)?;
    original.per_monitor_backup = Vec::new();
    for (n, (_, p)) in original.per_monitor.iter().enumerate() {
        original.per_monitor_backup.push(backup_file(
            store,
            Path::new(p.as_str()),
            &format!("wallpaper-{n}"),
            fallback,
        )?);
    }
    Ok(())
}

/// Capture-on-first-write: records the current value of every key in `keys` that the snapshot
/// does not hold yet (and the wallpaper, if `wallpaper` is true and not yet held), then saves.
/// Entries already in the snapshot are never touched. Returns whether anything was added.
pub fn capture_before_write(
    backend: &mut dyn Backend,
    store: &Store,
    keys: &[SettingKey],
    wallpaper: bool,
) -> Result<bool, CoreError> {
    let mut snap = match store.original_snapshot()? {
        Some(s) => s,
        None => {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            Snapshot::new(now)
        }
    };
    let mut changed = !store.snapshot_exists();
    for key in keys {
        if !snap.settings.contains_key(key) {
            snap.settings.insert(*key, backend.read(*key));
            changed = true;
        }
    }
    if wallpaper && snap.wallpaper.is_none() {
        let mut original = backend.read_wallpaper();
        if let Captured::Value(w) = &mut original {
            backup_wallpaper_files(store, w, backend.wallpaper_fallback_source().as_deref())?;
        }
        snap.wallpaper = Some(original);
        changed = true;
    }
    if changed {
        store.save_snapshot(&snap)?;
    }
    Ok(changed)
}

/// True when there is no snapshot file but Veneer has evidently changed this PC before: the
/// marker is set, or the current wallpaper is one of our generated files.
fn snapshot_lost(backend: &dyn Backend, store: &Store) -> bool {
    if store.snapshot_exists() {
        return false;
    }
    if backend.marker() {
        return true;
    }
    let dir = store.wallpapers_dir();
    match backend.read_wallpaper() {
        Captured::Value(w) => {
            let mut paths: Vec<&str> = w.per_monitor.iter().map(|(_, p)| p.as_str()).collect();
            if let WallpaperKind::Picture { path, .. } = &w.kind {
                paths.push(path);
            }
            let leftovers: Vec<String> = store
                .leftover_wallpapers()
                .iter()
                .map(|p| p.to_lowercase())
                .collect();
            paths
                .into_iter()
                .any(|p| is_inside(&dir, p) && !leftovers.contains(&p.to_lowercase()))
        }
        _ => false,
    }
}

/// Remembers our generated wallpapers that are still set after a Restore or Reset which had no
/// original wallpaper to put back, so the next Apply is not taken for "snapshot lost".
fn record_leftover_wallpapers(backend: &dyn Backend, store: &Store) {
    let dir = store.wallpapers_dir();
    let mut paths = Vec::new();
    if let Captured::Value(w) = backend.read_wallpaper() {
        if let WallpaperKind::Picture { path, .. } = &w.kind {
            paths.push(path.clone());
        }
        paths.extend(w.per_monitor.iter().map(|(_, p)| p.clone()));
    }
    paths.retain(|p| is_inside(&dir, p));
    store.set_leftover_wallpapers(&paths);
}

/// Whether the wallpaper the user had before Veneer is a slideshow or Spotlight.
fn original_is_dynamic(backend: &dyn Backend, snap: Option<&Snapshot>) -> bool {
    let original = match snap.and_then(|s| s.wallpaper.clone()) {
        Some(c) => c,
        None => backend.read_wallpaper(),
    };
    matches!(
        original,
        Captured::Value(WallpaperOriginal {
            kind: WallpaperKind::Slideshow | WallpaperKind::Spotlight,
            ..
        })
    )
}

fn plan_wallpaper(
    backend: &dyn Backend,
    store: &Store,
    id: &str,
    look: &SystemLook,
    locked: &BTreeSet<LockCategory>,
    replace_slideshow: bool,
    snap: Option<&Snapshot>,
) -> Result<WallpaperPlan, CoreError> {
    if locked.contains(&LockCategory::Wallpaper) {
        return Ok(WallpaperPlan::Keep(Reason::new(Reason::LOCKED)));
    }
    if !replace_slideshow && original_is_dynamic(backend, snap) {
        return Ok(WallpaperPlan::Keep(Reason::new(
            Reason::WALLPAPER_SLIDESHOW,
        )));
    }
    // An existing file is applied as is; anything else is generated at each screen's size.
    let spec = match &look.wallpaper {
        WallpaperSpec::File { path } => {
            let p = PathBuf::from(path);
            return Ok(if p.is_file() {
                WallpaperPlan::Same(p)
            } else {
                WallpaperPlan::Keep(Reason::new(Reason::WALLPAPER_MISSING))
            });
        }
        spec => spec,
    };
    let monitors: Vec<MonitorInfo> = backend.monitors();
    let plan = if monitors.is_empty() {
        WallpaperPlan::Same(ensure_generated(store, id, spec, FALLBACK_SIZE)?)
    } else {
        let mut per = Vec::new();
        for m in &monitors {
            per.push((
                m.id.clone(),
                ensure_generated(store, id, spec, (m.width.max(1), m.height.max(1)))?,
            ));
        }
        WallpaperPlan::PerMonitor(per)
    };
    let used: Vec<PathBuf> = match &plan {
        WallpaperPlan::Same(p) => vec![p.clone()],
        WallpaperPlan::PerMonitor(l) => l.iter().map(|(_, p)| p.clone()).collect(),
        WallpaperPlan::Keep(_) => Vec::new(),
    };
    prune_generated(store, id, &used);
    Ok(plan)
}

/// What to do with the cursors in one apply.
enum CursorPlan {
    /// Nothing to write (and nothing to report).
    Nothing,
    /// Not written, reported as skipped.
    Skip(Reason),
    Write {
        values: Vec<CursorWrite>,
        /// The current values must be captured into the snapshot first. False when the values
        /// are the snapshot's own.
        capture: bool,
        /// The look whose files stay in use (the others are deleted afterwards).
        look: Option<CursorLook>,
    },
}

/// Whether `value` is a path inside Veneer's cursor folder.
fn points_into(dir: &Path, value: &Captured<SettingValue>) -> bool {
    match value {
        Captured::Value(SettingValue::Str(s) | SettingValue::ExpandStr(s)) => is_inside(dir, s),
        _ => false,
    }
}

fn plan_cursors(
    backend: &dyn Backend,
    store: &Store,
    id: &str,
    spec: &CursorSpec,
    caps: &Capabilities,
    locked: &BTreeSet<LockCategory>,
    snap: Option<&Snapshot>,
) -> Result<CursorPlan, CoreError> {
    if locked.contains(&LockCategory::Cursors) {
        return Ok(CursorPlan::Skip(Reason::new(Reason::LOCKED)));
    }
    if caps.high_contrast && !matches!(spec, CursorSpec::Keep) {
        return Ok(CursorPlan::Skip(Reason::new(Reason::HIGH_CONTRAST)));
    }
    Ok(match spec {
        CursorSpec::Keep => {
            // Veneer decides nothing: if it set cursors earlier, the user's own come back.
            let Some(snap) = snap else {
                return Ok(CursorPlan::Nothing);
            };
            let values: Vec<CursorWrite> = CURSOR_KEYS
                .iter()
                .filter_map(|k| match snap.settings.get(k)? {
                    Captured::Absent => Some((*k, None)),
                    Captured::Value(v) => Some((*k, Some(v.clone()))),
                    Captured::Unreadable(_) => None,
                })
                .collect();
            if caps.high_contrast || values.is_empty() {
                CursorPlan::Nothing
            } else {
                CursorPlan::Write {
                    values,
                    capture: false,
                    look: None,
                }
            }
        }
        CursorSpec::WindowsDefault => {
            let mut values = cursor::windows_default_values();
            // The stock scheme has no Pin / Person; remove the ones we wrote for a generated set.
            let dir = store.cursors_dir();
            for role in [CursorRole::Pin, CursorRole::Person] {
                if points_into(&dir, &backend.read(role.key())) {
                    values.push((role.key(), None));
                }
            }
            CursorPlan::Write {
                values,
                capture: true,
                look: None,
            }
        }
        CursorSpec::Generated { .. } => {
            let look = CursorLook::from_spec(spec).expect("generated spec has a look");
            let files = cursor::ensure_set(&store.cursors_dir(), &look)?;
            CursorPlan::Write {
                values: cursor::generated_values(&format!("Veneer {id}"), &files),
                capture: true,
                look: Some(look),
            }
        }
    })
}

/// Writes the values; one outcome for the whole set (the worst failure wins).
fn write_cursors(backend: &mut dyn Backend, values: &[CursorWrite]) -> Outcome {
    let mut outcome = Outcome::Ok;
    for (key, value) in values {
        if let Err(e) = backend.write(*key, value.as_ref())
            && outcome == Outcome::Ok
        {
            outcome = Outcome::Failed(Reason::error(e.to_string()));
        }
    }
    backend.notify_cursors_changed();
    outcome
}

/// The folder name under `root` that a cursor value points into, if any. Also matches the
/// unexpanded form (`%LOCALAPPDATA%\veneer\cursors\<hash>\...`) that a snapshot or the
/// registry may hold, where only the tail identifies the folder.
fn cursor_folder(root: &Path, value: &str) -> Option<String> {
    let norm = |s: &str| s.to_lowercase().replace('\\', "/");
    let value = norm(value);
    let root = format!("{}/", norm(&root.to_string_lossy()).trim_end_matches('/'));
    let rest = match value.strip_prefix(&root) {
        Some(rest) => rest,
        None if value.starts_with('%') => {
            let (_, rest) = value.split_once("/veneer/cursors/")?;
            rest
        }
        None => return None,
    };
    rest.split('/')
        .next()
        .filter(|n| !n.is_empty())
        .map(str::to_string)
}

/// Deletes generated cursor folders nobody needs: all but `current` and the ones that the
/// cursor registry values as they are right now, or the snapshot's captured values, point into.
/// When any of that cannot be read, nothing is deleted: a folder still in use is worse than a
/// leftover one.
fn prune_cursors(backend: &dyn Backend, store: &Store, current: Option<&CursorLook>) {
    let root = store.cursors_dir();
    let mut keep: Vec<String> = current.map(CursorLook::hash8).into_iter().collect();
    let mut add = |c: &Captured<SettingValue>| {
        if let Captured::Value(SettingValue::Str(s) | SettingValue::ExpandStr(s)) = c
            && let Some(name) = cursor_folder(&root, s)
        {
            keep.push(name);
        }
    };
    for key in CURSOR_KEYS {
        let now = backend.read(key);
        if let Captured::Unreadable(why) = &now {
            log::warn!("not pruning cursor folders: {key:?} is unreadable ({why})");
            return;
        }
        add(&now);
    }
    match store.original_snapshot() {
        Ok(Some(snap)) => snap.settings.values().for_each(&mut add),
        Ok(None) => {}
        Err(e) => {
            log::warn!("not pruning cursor folders: cannot read the snapshot ({e})");
            return;
        }
    }
    cursor::prune(&root, &keep);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Normal,
    /// The user accepted the current look as the original.
    Force,
    /// "Reset to Windows default": ignores locks, runs even when the snapshot is lost.
    Reset,
}

pub fn apply_preset(
    backend: &mut dyn Backend,
    store: &Store,
    preset: &Preset,
    opts: &ApplyOptions,
) -> Result<ApplyReport, CoreError> {
    apply_look(
        backend,
        store,
        &preset.id,
        &preset.look,
        &preset.windows,
        opts,
        Mode::Normal,
    )
}

/// Like [`apply_preset`], but when the snapshot is lost it takes the current look as the new
/// original instead of refusing.
pub fn apply_preset_force_new_snapshot(
    backend: &mut dyn Backend,
    store: &Store,
    preset: &Preset,
    opts: &ApplyOptions,
) -> Result<ApplyReport, CoreError> {
    apply_look(
        backend,
        store,
        &preset.id,
        &preset.look,
        &preset.windows,
        opts,
        Mode::Force,
    )
}

fn apply_look(
    backend: &mut dyn Backend,
    store: &Store,
    id: &str,
    look: &SystemLook,
    windows: &WindowStyle,
    opts: &ApplyOptions,
    mode: Mode,
) -> Result<ApplyReport, CoreError> {
    let lost = mode != Mode::Force && snapshot_lost(backend, store);
    if lost && mode == Mode::Normal {
        return Err(CoreError::SnapshotLost);
    }
    let (locked, replace_slideshow) = match mode {
        Mode::Reset => (BTreeSet::new(), true),
        _ => (opts.locked.clone(), opts.replace_slideshow),
    };
    let caps = backend.apply_capabilities();
    // Reset has to work whatever state the snapshot file is in. A snapshot from a newer Veneer
    // is then treated as absent and left alone: nothing is captured, so it is never replaced.
    let (snap, snap_blocked) = match store.original_snapshot() {
        Ok(snap) => (snap, false),
        Err(e) if mode == Mode::Reset => {
            log::warn!("Reset: ignoring the snapshot ({e})");
            (None, true)
        }
        Err(e) => return Err(e),
    };

    // Keys that are not written: locked by the user, or refused by Windows.
    let mut extra: Vec<(ApplyItemKind, Outcome)> = Vec::new();
    let mut skip = BTreeSet::new();
    let mut keys = Vec::new();
    for (key, _) in look_values(look) {
        if locked.contains(&key.category()) {
            extra.push((
                key.item_kind(),
                Outcome::Skipped(Reason::new(Reason::LOCKED)),
            ));
            skip.insert(key);
        } else if caps.protected.contains(&key) {
            extra.push((
                key.item_kind(),
                Outcome::Skipped(Reason::new(Reason::PROTECTED)),
            ));
            skip.insert(key);
        } else {
            keys.push(key);
        }
    }

    let plan = plan_wallpaper(
        backend,
        store,
        id,
        look,
        &locked,
        replace_slideshow,
        snap.as_ref(),
    )?;
    let cursor_plan = plan_cursors(
        backend,
        store,
        id,
        &look.cursor,
        &caps,
        &locked,
        snap.as_ref(),
    )?;
    if let CursorPlan::Write { capture: true, .. } = &cursor_plan {
        keys.extend(CURSOR_KEYS);
    }
    if lost {
        extra.push((
            ApplyItemKind::Snapshot,
            Outcome::Skipped(Reason::new(Reason::SNAPSHOT_LOST)),
        ));
    } else {
        let writes_wallpaper = !matches!(plan, WallpaperPlan::Keep(_));
        if !snap_blocked {
            capture_before_write(backend, store, &keys, writes_wallpaper)?;
        }
        // Set on every apply that has a snapshot, so a marker write that failed earlier is
        // retried.
        if store.snapshot_exists() && !backend.marker() {
            backend.set_marker(true)?;
        }
        // A snapshot exists again, so earlier leftovers no longer matter.
        store.set_leftover_wallpapers(&[]);
    }

    let report = backend.apply(look, &skip, &plan);
    match cursor_plan {
        CursorPlan::Nothing => {}
        CursorPlan::Skip(reason) => extra.push((ApplyItemKind::Cursors, Outcome::Skipped(reason))),
        CursorPlan::Write { values, look, .. } => {
            let outcome = write_cursors(backend, &values);
            // A failed write may have left the registry half old, half new: keep every folder.
            if !matches!(outcome, Outcome::Failed(_)) {
                prune_cursors(backend, store, look.as_ref());
            }
            extra.push((ApplyItemKind::Cursors, outcome));
        }
    }
    if let Some(outcome) = window_style_outcome(backend, look, windows, opts, &locked, mode) {
        extra.push((ApplyItemKind::WindowStyle, outcome));
    }
    backend.notify_changed();
    let needs_restart = report.needs_explorer_restart;
    let clean = !report.has_failures();
    let report = build_report(
        report
            .items
            .into_iter()
            .map(|i| (i.item, i.outcome))
            .chain(extra),
        needs_restart,
    );
    if lost && clean {
        // The PC now has the factory look, so the next apply may take a fresh snapshot of it.
        backend.set_marker(false)?;
        record_leftover_wallpapers(backend, store);
    }
    Ok(report)
}

/// Hands the preset's window style to the agent. `Reset` switches styling off; a locked category
/// leaves the agent's config as it is. `None` when there is nothing worth reporting.
fn window_style_outcome(
    backend: &mut dyn Backend,
    look: &SystemLook,
    windows: &WindowStyle,
    opts: &ApplyOptions,
    locked: &BTreeSet<LockCategory>,
    mode: Mode,
) -> Option<Outcome> {
    if mode == Mode::Reset {
        // Part of the way back to the Windows default; only a failure is news.
        return match backend.set_window_style(None) {
            Outcome::Ok => None,
            other => Some(other),
        };
    }
    if locked.contains(&LockCategory::Windows) {
        return Some(Outcome::Skipped(Reason::new(Reason::LOCKED)));
    }
    let cfg = WindowStyleConfig {
        enabled: !windows.is_default(),
        style: *windows,
        accent: look.accent,
        exclude: opts.window_exclude.clone(),
    };
    Some(backend.set_window_style(Some(&cfg)))
}

/// "Reset to Windows default": captures originals first (so Restore still works), then applies
/// the factory look. Needs no prior snapshot of its own; when the snapshot was lost it still
/// runs, captures nothing and says so in the report.
pub fn reset_to_windows_default(
    backend: &mut dyn Backend,
    store: &Store,
) -> Result<ApplyReport, CoreError> {
    apply_look(
        backend,
        store,
        "windows-default",
        &SystemLook::windows_default(),
        &WindowStyle::default(),
        &ApplyOptions::default(),
        Mode::Reset,
    )
}

/// `Ok(None)` when there is nothing to restore. The snapshot is deleted only if every item
/// succeeded, so a partial restore can be retried. Ignores "Keep mine".
pub fn restore_original(
    backend: &mut dyn Backend,
    store: &Store,
) -> Result<Option<ApplyReport>, CoreError> {
    let Some(snap) = store.original_snapshot()? else {
        return Ok(None);
    };
    let mut report = backend.restore(&snap);
    // Not in the snapshot: the Windows default is "no attributes set". Only a failure shows.
    let windows = backend.set_window_style(None);
    if windows != Outcome::Ok {
        report = build_report(
            report
                .items
                .into_iter()
                .map(|i| (i.item, i.outcome))
                .chain([(ApplyItemKind::WindowStyle, windows)]),
            report.needs_explorer_restart,
        );
    }
    if snap.settings.keys().any(|k| k.is_cursor()) {
        backend.notify_cursors_changed();
    }
    backend.notify_changed();
    if !report.has_failures() {
        // Marker first: if it cannot be cleared the snapshot stays and Restore can be retried.
        backend.set_marker(false)?;
        // The wallpaper backup stays on disk: the system may now point at it.
        store.clear_original_snapshot()?;
        if snap.settings.keys().any(|k| k.is_cursor()) {
            // The system points at the user's own cursors again, unless the snapshot was taken
            // while ours were set: whatever the registry points at now stays.
            prune_cursors(backend, store, None);
        }
        record_leftover_wallpapers(backend, store);
    }
    Ok(Some(report))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{Capabilities, MockBackend, Outcome, Reason};
    use crate::model::SearchMode;
    use crate::model::SystemLook;
    use crate::presets::builtin;
    use crate::snapshot::SettingValue;

    /// The registry values of a stock Windows 11: the default look plus the stock cursor scheme.
    fn default_settings(
        look: &SystemLook,
    ) -> std::collections::BTreeMap<SettingKey, Captured<SettingValue>> {
        crate::look_values(look)
            .into_iter()
            .map(|(k, v)| (k, Some(v)))
            .chain(cursor::windows_default_values())
            .filter_map(|(k, v)| Some((k, Captured::Value(v?.normalized()))))
            .collect()
    }

    fn generated_files(store: &Store, id: &str) -> usize {
        fs::read_dir(store.wallpapers_dir())
            .map(|d| {
                d.flatten()
                    .filter(|e| is_generated_for(&e.file_name().to_string_lossy(), id))
                    .count()
            })
            .unwrap_or(0)
    }

    fn two_monitors(b: &mut MockBackend) {
        b.set_monitors(vec![
            MonitorInfo {
                id: "m1".into(),
                width: 1920,
                height: 1080,
                primary: true,
            },
            MonitorInfo {
                id: "m2".into(),
                width: 1280,
                height: 1024,
                primary: false,
            },
        ]);
    }

    fn setup() -> (tempfile::TempDir, Store, MockBackend, Vec<Preset>) {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::new(tmp.path().join("veneer"));
        // A real wallpaper file so the backup path is exercised.
        let wp = tmp.path().join("original.jpg");
        fs::write(&wp, b"original wallpaper bytes").unwrap();
        let mut backend = MockBackend::new();
        backend.set_wallpaper_file(&wp);
        (tmp, store, backend, builtin())
    }

    #[test]
    fn first_apply_snapshots_and_second_keeps_it() {
        let (_tmp, store, mut backend, presets) = setup();
        let original = backend.state().clone();
        assert!(store.original_snapshot().unwrap().is_none());

        apply_preset(&mut backend, &store, &presets[0], &ApplyOptions::default()).unwrap();
        let first = store.original_snapshot().unwrap().expect("snapshot");
        assert_eq!(first.schema_version, 1);
        assert_eq!(first.settings.len(), 18 + CURSOR_KEYS.len());
        assert_eq!(
            first.settings[&SettingKey::TaskbarAl],
            original.settings[&SettingKey::TaskbarAl]
        );
        let Some(Captured::Value(w)) = &first.wallpaper else {
            panic!("wallpaper not captured")
        };
        let WallpaperKind::Picture { backup_copy, .. } = &w.kind else {
            panic!("not a picture")
        };
        let backup = backup_copy.clone().expect("wallpaper backup");
        assert_eq!(fs::read(&backup).unwrap(), b"original wallpaper bytes");
        assert_ne!(backend.state(), &original);

        apply_preset(&mut backend, &store, &presets[1], &ApplyOptions::default()).unwrap();
        let second = store.original_snapshot().unwrap().unwrap();
        assert_eq!(
            first, second,
            "second apply must not overwrite the snapshot"
        );
        assert!(generated_files(&store, "overclock") >= 1);
    }

    #[test]
    fn restore_returns_to_original_and_clears_snapshot() {
        let (_tmp, store, mut backend, presets) = setup();
        let original = backend.state().clone();
        apply_preset(&mut backend, &store, &presets[2], &ApplyOptions::default()).unwrap();
        apply_preset(&mut backend, &store, &presets[4], &ApplyOptions::default()).unwrap();

        let report = restore_original(&mut backend, &store)
            .unwrap()
            .expect("report");
        assert!(!report.has_failures());
        assert_eq!(backend.state(), &original);
        assert!(store.original_snapshot().unwrap().is_none());

        // A later apply snapshots afresh.
        apply_preset(&mut backend, &store, &presets[3], &ApplyOptions::default()).unwrap();
        assert!(store.original_snapshot().unwrap().is_some());
    }

    #[test]
    fn restore_without_snapshot_is_none() {
        let (_tmp, store, mut backend, _) = setup();
        assert!(restore_original(&mut backend, &store).unwrap().is_none());
    }

    #[test]
    fn absent_originals_are_deleted_on_restore() {
        let (_tmp, store, mut backend, presets) = setup();
        backend.set_setting(SettingKey::TaskbarDa, Captured::Absent);
        let original = backend.state().clone();
        apply_preset(&mut backend, &store, &presets[0], &ApplyOptions::default()).unwrap();
        assert!(matches!(
            backend.read(SettingKey::TaskbarDa),
            Captured::Value(_)
        ));
        restore_original(&mut backend, &store).unwrap();
        assert_eq!(backend.read(SettingKey::TaskbarDa), Captured::Absent);
        assert_eq!(backend.state(), &original);
    }

    #[test]
    fn unreadable_is_skipped_on_restore_not_deleted() {
        let (_tmp, store, mut backend, presets) = setup();
        backend.set_setting(
            SettingKey::SearchMode,
            Captured::Unreadable("access denied".into()),
        );
        apply_preset(&mut backend, &store, &presets[0], &ApplyOptions::default()).unwrap();
        let after_apply = backend.read(SettingKey::SearchMode);
        assert!(matches!(after_apply, Captured::Value(_)));

        let report = restore_original(&mut backend, &store).unwrap().unwrap();
        // Left as the preset wrote it (neither deleted nor guessed), reported as skipped.
        assert_eq!(backend.read(SettingKey::SearchMode), after_apply);
        let search = report
            .items
            .iter()
            .find(|i| i.item == crate::ApplyItemKind::Search)
            .unwrap();
        assert!(matches!(&search.outcome, Outcome::Skipped(r) if r.key == Reason::UNREADABLE));
        assert!(!report.has_failures());
        assert!(
            store.original_snapshot().unwrap().is_none(),
            "skips do not keep the snapshot"
        );
    }

    #[test]
    fn partial_failure_keeps_snapshot() {
        let (_tmp, store, mut backend, presets) = setup();
        apply_preset(&mut backend, &store, &presets[1], &ApplyOptions::default()).unwrap();
        backend.fail_writes(SettingKey::TaskbarAl);
        let report = restore_original(&mut backend, &store).unwrap().unwrap();
        assert!(report.has_failures());
        assert!(store.original_snapshot().unwrap().is_some());
        // Other entries were still restored.
        assert_eq!(
            backend.read(SettingKey::AppsLight),
            Captured::Value(SettingValue::Dword(1))
        );
        // Retry succeeds and clears it.
        backend.heal_writes();
        let report = restore_original(&mut backend, &store).unwrap().unwrap();
        assert!(!report.has_failures());
        assert!(store.original_snapshot().unwrap().is_none());
    }

    #[test]
    fn later_capture_adds_new_keys_without_touching_existing() {
        let (_tmp, store, mut backend, _) = setup();
        capture_before_write(&mut backend, &store, &[SettingKey::AppsLight], false).unwrap();
        let first = store.original_snapshot().unwrap().unwrap();
        assert_eq!(first.settings.len(), 1);
        assert!(first.wallpaper.is_none());

        // The system changes, then a later milestone starts writing two keys.
        backend
            .write(SettingKey::AppsLight, Some(&SettingValue::Dword(0)))
            .unwrap();
        backend
            .write(SettingKey::TaskbarAl, Some(&SettingValue::Dword(0)))
            .unwrap();
        let added = capture_before_write(
            &mut backend,
            &store,
            &[SettingKey::AppsLight, SettingKey::TaskbarAl],
            true,
        )
        .unwrap();
        assert!(added);
        let second = store.original_snapshot().unwrap().unwrap();
        assert_eq!(
            second.settings[&SettingKey::AppsLight],
            first.settings[&SettingKey::AppsLight]
        );
        assert_eq!(
            second.settings[&SettingKey::TaskbarAl],
            Captured::Value(SettingValue::Dword(0)),
            "new key records its value from just before its first write"
        );
        assert!(second.wallpaper.is_some());
        // Nothing new: no rewrite.
        assert!(
            !capture_before_write(&mut backend, &store, &[SettingKey::AppsLight], true).unwrap()
        );
    }

    #[test]
    fn reapply_after_restore_does_not_clobber_backup() {
        let (_tmp, store, mut backend, presets) = setup();
        apply_preset(&mut backend, &store, &presets[0], &ApplyOptions::default()).unwrap();
        let snap = store.original_snapshot().unwrap().unwrap();
        let Some(Captured::Value(WallpaperOriginal {
            kind:
                WallpaperKind::Picture {
                    backup_copy: Some(backup),
                    ..
                },
            ..
        })) = snap.wallpaper
        else {
            panic!()
        };
        // Simulate the system pointing at the backup after a restore.
        backend.set_wallpaper_file(Path::new(&backup));
        store.clear_original_snapshot().unwrap();
        backend.set_marker(false).unwrap();
        apply_preset(&mut backend, &store, &presets[1], &ApplyOptions::default()).unwrap();
        assert_eq!(fs::read(&backup).unwrap(), b"original wallpaper bytes");
    }

    #[test]
    fn reset_to_windows_default_snapshots_and_restores() {
        let (_tmp, store, mut backend, presets) = setup();
        apply_preset(&mut backend, &store, &presets[1], &ApplyOptions::default()).unwrap();
        restore_original(&mut backend, &store).unwrap();
        let original = backend.state().clone();
        assert!(store.original_snapshot().unwrap().is_none());

        let report = reset_to_windows_default(&mut backend, &store).unwrap();
        assert!(!report.has_failures());
        assert!(store.original_snapshot().unwrap().is_some());
        let d = SystemLook::windows_default();
        let expect = default_settings(&d);
        assert_eq!(backend.state().settings, expect);
        // The stock Windows wallpaper exists on Windows machines and not elsewhere: applied
        // when present, otherwise kept and reported as skipped.
        let default_wp = match SystemLook::windows_default().wallpaper {
            WallpaperSpec::File { path } => PathBuf::from(path),
            _ => unreachable!("the Windows default wallpaper is a file"),
        };
        if default_wp.is_file() {
            assert_eq!(item(&report, ApplyItemKind::Wallpaper), &Outcome::Ok);
            assert_ne!(backend.state().wallpaper, original.wallpaper);
        } else {
            assert!(skipped_with(
                item(&report, ApplyItemKind::Wallpaper),
                Reason::WALLPAPER_MISSING
            ));
            assert_eq!(backend.state().wallpaper, original.wallpaper);
        }

        restore_original(&mut backend, &store).unwrap().unwrap();
        assert_eq!(backend.state(), &original);
    }

    #[test]
    fn reset_keeps_existing_snapshot() {
        let (_tmp, store, mut backend, presets) = setup();
        apply_preset(&mut backend, &store, &presets[0], &ApplyOptions::default()).unwrap();
        let first = store.original_snapshot().unwrap();
        reset_to_windows_default(&mut backend, &store).unwrap();
        assert_eq!(store.original_snapshot().unwrap(), first);
    }

    #[test]
    fn snapshot_json_round_trip_and_version_gate() {
        let (_tmp, store, mut backend, presets) = setup();
        backend.set_setting(SettingKey::MinAnimate, Captured::Unreadable("x".into()));
        apply_preset(&mut backend, &store, &presets[0], &ApplyOptions::default()).unwrap();
        let snap = store.original_snapshot().unwrap().unwrap();
        let json = serde_json::to_string(&snap).unwrap();
        assert_eq!(serde_json::from_str::<Snapshot>(&json).unwrap(), snap);

        let mut newer = snap;
        newer.schema_version = 99;
        store.save_snapshot(&newer).unwrap();
        assert!(matches!(
            store.original_snapshot(),
            Err(CoreError::UnsupportedSnapshot(99))
        ));
    }

    #[test]
    fn settings_store_diffs_and_survive_schema_changes() {
        use crate::store::{PresetOverride, Settings};
        let (_tmp, store, _, presets) = setup();
        assert_eq!(store.load_settings().unwrap(), Settings::default());

        let base = &presets[3];
        let mut edited = base.clone();
        edited.tweaks.corner_radius = 20.0;
        edited.look.accent = crate::Rgb(1, 2, 3);
        edited.shell.bar.edge = crate::BarEdge::Left;
        let ov = PresetOverride::diff(base, &edited);
        assert_eq!(ov.corner_radius, Some(20.0));
        assert_eq!(ov.shadow, None, "unchanged fields are not stored");
        assert_eq!(ov.resolve(base), edited);
        assert!(PresetOverride::diff(base, base).is_empty());

        let mut s = Settings {
            selected: Some("zen".into()),
            language: Some("vi".into()),
            ..Default::default()
        };
        s.presets.insert("zen".into(), ov);
        store.save_settings(&s).unwrap();
        assert_eq!(store.load_settings().unwrap(), s);

        // A file with unknown fields and missing ones still loads.
        fs::write(
            store.dir.join("settings.json"),
            br#"{"version": 7, "future_field": 1, "presets": {"zen": {"shadow": 0.9, "new_knob": true}}}"#,
        )
        .unwrap();
        let loaded = store.load_settings().unwrap();
        assert_eq!(loaded.presets["zen"].shadow, Some(0.9));
        assert_eq!(loaded.language, None);
    }

    #[test]
    fn corrupt_settings_are_moved_aside() {
        let (_tmp, store, _, _) = setup();
        fs::create_dir_all(&store.dir).unwrap();
        fs::write(store.dir.join("settings.json"), b"{ not json").unwrap();
        assert_eq!(store.load_settings().unwrap(), Default::default());
        assert!(store.dir.join("settings.json.bak").is_file());
        assert!(!store.dir.join("settings.json").exists());
    }

    #[test]
    fn mock_default_matches_windows_default_look() {
        let mock = MockBackend::new();
        let expect = default_settings(&SystemLook::windows_default());
        assert_eq!(mock.state().settings, expect);
        assert_eq!(
            mock.read(SettingKey::SearchMode),
            Captured::Value(SettingValue::Dword(2))
        );
    }

    fn item(report: &ApplyReport, kind: ApplyItemKind) -> &Outcome {
        &report
            .items
            .iter()
            .find(|i| i.item == kind)
            .unwrap()
            .outcome
    }

    fn skipped_with(o: &Outcome, key: &str) -> bool {
        matches!(o, Outcome::Skipped(r) if r.key == key)
    }

    fn preset_with(f: impl FnOnce(&mut Preset)) -> Preset {
        let mut p = builtin()[0].clone();
        f(&mut p);
        p
    }

    #[test]
    fn colorization_color_is_argb_and_start_menu_uses_shade_4() {
        let look = &builtin()[1].look; // overclock, #FF2D55
        let values: std::collections::BTreeMap<_, _> =
            crate::look_values(look).into_iter().collect();
        assert_eq!(
            values[&SettingKey::DwmColorizationColor],
            SettingValue::Dword(0xC4FF2D55)
        );
        assert_eq!(
            values[&SettingKey::DwmAccentColor],
            SettingValue::Dword(0xFF552DFF)
        );
        let palette = crate::accent_palette(look.accent);
        assert_eq!(
            values[&SettingKey::StartColorMenu],
            SettingValue::Dword(crate::to_abgr(palette[4], 0xFF))
        );
        assert_eq!(values[&SettingKey::AutoColorization], SettingValue::Auto(0));
    }

    #[test]
    fn search_mode_icon_label_round_trips() {
        assert_eq!(
            serde_json::to_string(&SearchMode::IconLabel).unwrap(),
            "\"icon-label\""
        );
        assert_eq!(
            serde_json::from_str::<SearchMode>("\"icon-label\"").unwrap(),
            SearchMode::IconLabel
        );
        let (_tmp, store, mut backend, _) = setup();
        let p = preset_with(|p| p.look.search = SearchMode::IconLabel);
        apply_preset(&mut backend, &store, &p, &ApplyOptions::default()).unwrap();
        assert_eq!(
            backend.read(SettingKey::SearchMode),
            Captured::Value(SettingValue::Dword(3))
        );
    }

    #[test]
    fn explorer_restart_is_never_requested() {
        let (_tmp, store, mut backend, presets) = setup();
        let r = apply_preset(&mut backend, &store, &presets[0], &ApplyOptions::default()).unwrap();
        assert!(!r.needs_explorer_restart);
    }

    #[test]
    fn per_monitor_wallpapers_one_file_per_distinct_size() {
        let (_tmp, store, mut backend, presets) = setup();
        two_monitors(&mut backend);
        apply_preset(&mut backend, &store, &presets[1], &ApplyOptions::default()).unwrap();
        assert_eq!(generated_files(&store, "overclock"), 2);
        let Captured::Value(w) = backend.read_wallpaper() else {
            panic!()
        };
        assert_eq!(w.per_monitor.len(), 2);
        assert_ne!(w.per_monitor[0].1, w.per_monitor[1].1);
        for (_, p) in &w.per_monitor {
            let img = image::open(p).unwrap();
            assert!(matches!(img.width(), 1920 | 1280));
        }

        // Two monitors of the same size share one file.
        let (_tmp2, store2, mut backend2, presets2) = setup();
        two_monitors(&mut backend2);
        let mut mons = backend2.monitors();
        mons[1].width = 1920;
        mons[1].height = 1080;
        backend2.set_monitors(mons);
        apply_preset(
            &mut backend2,
            &store2,
            &presets2[1],
            &ApplyOptions::default(),
        )
        .unwrap();
        assert_eq!(generated_files(&store2, "overclock"), 1);
    }

    #[test]
    fn no_monitors_means_one_2560x1440_file() {
        let (_tmp, store, mut backend, presets) = setup();
        apply_preset(&mut backend, &store, &presets[1], &ApplyOptions::default()).unwrap();
        let Captured::Value(w) = backend.read_wallpaper() else {
            panic!()
        };
        let WallpaperKind::Picture { path, .. } = w.kind else {
            panic!()
        };
        assert_eq!(image::image_dimensions(path).unwrap(), (2560, 1440));
    }

    #[test]
    fn unchanged_wallpaper_is_not_rendered_again_and_old_ones_go() {
        let (_tmp, store, mut backend, presets) = setup();
        apply_preset(&mut backend, &store, &presets[1], &ApplyOptions::default()).unwrap();
        let dir = store.wallpapers_dir();
        let file = fs::read_dir(&dir).unwrap().next().unwrap().unwrap().path();
        // Tamper with the file: a second apply must keep it (same hash), not render again.
        fs::write(&file, b"marker").unwrap();
        apply_preset(&mut backend, &store, &presets[1], &ApplyOptions::default()).unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"marker");

        // A different size gives a new file and the stale one is deleted.
        backend.set_monitors(vec![MonitorInfo {
            id: "m".into(),
            width: 800,
            height: 600,
            primary: true,
        }]);
        apply_preset(&mut backend, &store, &presets[1], &ApplyOptions::default()).unwrap();
        assert!(!file.exists());
        assert_eq!(generated_files(&store, "overclock"), 1);

        // Another preset's files, even with a longer id sharing the prefix, are left alone.
        fs::write(dir.join("overclock-extra-800x600-0123abcd.png"), b"x").unwrap();
        apply_preset(&mut backend, &store, &presets[1], &ApplyOptions::default()).unwrap();
        assert!(dir.join("overclock-extra-800x600-0123abcd.png").exists());
    }

    #[test]
    fn slideshow_original_keeps_the_wallpaper_unless_replaced() {
        for kind in [WallpaperKind::Slideshow, WallpaperKind::Spotlight] {
            let (_tmp, store, mut backend, presets) = setup();
            backend.set_wallpaper_kind(kind);
            let r =
                apply_preset(&mut backend, &store, &presets[1], &ApplyOptions::default()).unwrap();
            assert!(skipped_with(
                item(&r, ApplyItemKind::Wallpaper),
                Reason::WALLPAPER_SLIDESHOW
            ));
            assert_eq!(generated_files(&store, "overclock"), 0);
            assert!(
                store
                    .original_snapshot()
                    .unwrap()
                    .unwrap()
                    .wallpaper
                    .is_none()
            );

            let opts = ApplyOptions {
                replace_slideshow: true,
                ..Default::default()
            };
            let r = apply_preset(&mut backend, &store, &presets[1], &opts).unwrap();
            assert_eq!(item(&r, ApplyItemKind::Wallpaper), &Outcome::Ok);
        }
    }

    #[test]
    fn marker_without_snapshot_is_snapshot_lost_and_force_recovers() {
        let (_tmp, store, mut backend, presets) = setup();
        let opts = ApplyOptions::default();
        apply_preset(&mut backend, &store, &presets[1], &opts).unwrap();
        assert!(backend.marker(), "first capture sets the marker");
        // The snapshot file disappears (reinstall, cleaned profile).
        store.clear_original_snapshot().unwrap();

        let err = apply_preset(&mut backend, &store, &presets[2], &opts).unwrap_err();
        assert!(matches!(err, CoreError::SnapshotLost));
        assert!(
            store.original_snapshot().unwrap().is_none(),
            "nothing captured"
        );

        let r = apply_preset_force_new_snapshot(&mut backend, &store, &presets[2], &opts).unwrap();
        assert!(!r.has_failures());
        assert!(store.original_snapshot().unwrap().is_some());
        assert!(backend.marker());
    }

    #[test]
    fn our_own_wallpaper_without_marker_also_counts_as_lost() {
        let (_tmp, store, mut backend, presets) = setup();
        apply_preset(&mut backend, &store, &presets[1], &ApplyOptions::default()).unwrap();
        store.clear_original_snapshot().unwrap();
        backend.set_marker(false).unwrap();
        let err =
            apply_preset(&mut backend, &store, &presets[2], &ApplyOptions::default()).unwrap_err();
        assert!(matches!(err, CoreError::SnapshotLost));
    }

    #[test]
    fn full_restore_clears_the_marker_partial_does_not() {
        let (_tmp, store, mut backend, presets) = setup();
        apply_preset(&mut backend, &store, &presets[1], &ApplyOptions::default()).unwrap();
        backend.fail_writes(SettingKey::TaskbarAl);
        restore_original(&mut backend, &store).unwrap();
        assert!(backend.marker());
        backend.heal_writes();
        restore_original(&mut backend, &store).unwrap();
        assert!(!backend.marker());
        // After a clean restore the next apply is a fresh start, not "lost".
        apply_preset(&mut backend, &store, &presets[2], &ApplyOptions::default()).unwrap();
    }

    #[test]
    fn reset_runs_when_the_snapshot_is_lost_and_says_so() {
        let (_tmp, store, mut backend, presets) = setup();
        apply_preset(&mut backend, &store, &presets[1], &ApplyOptions::default()).unwrap();
        store.clear_original_snapshot().unwrap();
        let r = reset_to_windows_default(&mut backend, &store).unwrap();
        assert!(!r.has_failures());
        assert!(skipped_with(
            item(&r, ApplyItemKind::Snapshot),
            Reason::SNAPSHOT_LOST
        ));
        assert!(store.original_snapshot().unwrap().is_none());
        assert_eq!(
            backend.read(SettingKey::AppsLight),
            Captured::Value(SettingValue::Dword(1))
        );
        assert!(
            !backend.marker(),
            "factory look reached: next apply may capture"
        );
    }

    #[test]
    fn apply_restore_apply_without_an_original_wallpaper_is_not_lost() {
        // No wallpaper recorded (Restore cannot put one back): our PNG stays set afterwards.
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::new(tmp.path().join("veneer"));
        let mut backend = MockBackend::new();
        let presets = builtin();
        let opts = ApplyOptions::default();
        apply_preset(&mut backend, &store, &presets[1], &opts).unwrap();
        restore_original(&mut backend, &store).unwrap().unwrap();
        apply_preset(&mut backend, &store, &presets[2], &opts).unwrap();
        assert!(store.original_snapshot().unwrap().is_some());
        restore_original(&mut backend, &store).unwrap().unwrap();

        // Lost, then Reset (the stock wallpaper may be missing): the next Apply must not be
        // refused again.
        apply_preset(&mut backend, &store, &presets[1], &opts).unwrap();
        store.clear_original_snapshot().unwrap();
        reset_to_windows_default(&mut backend, &store).unwrap();
        apply_preset(&mut backend, &store, &presets[3], &opts).unwrap();
        assert!(store.original_snapshot().unwrap().is_some());
    }

    #[test]
    fn locked_categories_are_neither_captured_nor_applied() {
        let (_tmp, store, mut backend, presets) = setup();
        let before = backend.state().clone();
        let opts = ApplyOptions {
            locked: [LockCategory::Wallpaper, LockCategory::Taskbar].into(),
            ..Default::default()
        };
        // Orchard differs from the default in several taskbar keys.
        let r = apply_preset(&mut backend, &store, &presets[0], &opts).unwrap();
        let snap = store.original_snapshot().unwrap().unwrap();
        assert!(snap.wallpaper.is_none());
        for key in snap.settings.keys() {
            assert!(!opts.locked.contains(&key.category()), "{key:?} captured");
        }
        for key in [
            SettingKey::TaskbarAl,
            SettingKey::SearchMode,
            SettingKey::TaskbarDa,
            SettingKey::ShowTaskView,
            SettingKey::TaskbarAutohide,
        ] {
            assert_eq!(backend.read(key), before.settings[&key], "{key:?} changed");
        }
        assert_eq!(backend.state().wallpaper, before.wallpaper);
        assert_ne!(
            backend.read(SettingKey::DwmAccentColor),
            before.settings[&SettingKey::DwmAccentColor]
        );
        // Not vacuous: unlocked, this preset would have changed the locked taskbar keys.
        let wanted: std::collections::BTreeMap<_, _> =
            crate::look_values(&presets[0].look).into_iter().collect();
        assert!(
            [
                SettingKey::TaskbarAutohide,
                SettingKey::SearchMode,
                SettingKey::TaskbarDa
            ]
            .iter()
            .any(|k| wanted[k].clone().normalized()
                != match &before.settings[k] {
                    Captured::Value(v) => v.clone(),
                    _ => panic!(),
                })
        );
        assert!(skipped_with(
            item(&r, ApplyItemKind::Wallpaper),
            Reason::LOCKED
        ));
        assert!(skipped_with(
            item(&r, ApplyItemKind::TaskbarAlign),
            Reason::LOCKED
        ));
        assert_eq!(item(&r, ApplyItemKind::ThemeMode), &Outcome::Ok);
    }

    #[test]
    fn locks_do_not_stop_restore_or_reset() {
        let (_tmp, store, mut backend, presets) = setup();
        let original = backend.state().clone();
        apply_preset(&mut backend, &store, &presets[1], &ApplyOptions::default()).unwrap();
        restore_original(&mut backend, &store).unwrap();
        assert_eq!(backend.state(), &original);

        let r = reset_to_windows_default(&mut backend, &store).unwrap();
        assert!(
            !r.items
                .iter()
                .any(|i| matches!(&i.outcome, Outcome::Skipped(r) if r.key == Reason::LOCKED))
        );
    }

    #[test]
    fn protected_keys_are_skipped_not_written() {
        let (_tmp, store, mut backend, presets) = setup();
        backend.set_capabilities(Capabilities {
            build: 26100,
            protected: [SettingKey::TaskbarDa].into(),
            ..Default::default()
        });
        let before = backend.read(SettingKey::TaskbarDa);
        let r = apply_preset(&mut backend, &store, &presets[0], &ApplyOptions::default()).unwrap();
        assert!(skipped_with(
            item(&r, ApplyItemKind::Widgets),
            Reason::PROTECTED
        ));
        assert_eq!(backend.read(SettingKey::TaskbarDa), before);
        let snap = store.original_snapshot().unwrap().unwrap();
        assert!(!snap.settings.contains_key(&SettingKey::TaskbarDa));
    }

    #[test]
    fn capabilities_support_check() {
        assert!(!Capabilities::default().supported());
        assert!(
            Capabilities {
                build: 22000,
                ..Default::default()
            }
            .supported()
        );
    }

    #[test]
    fn settings_locks_survive_json() {
        use crate::store::Settings;
        let mut s = Settings::default();
        s.locked.insert(LockCategory::Effects);
        s.replace_slideshow = true;
        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains("\"effects\""));
        assert_eq!(serde_json::from_str::<Settings>(&json).unwrap(), s);
    }

    // ---- cursors -----------------------------------------------------------------------------

    fn arrow(b: &MockBackend) -> Captured<SettingValue> {
        b.read(SettingKey::CursorArrow)
    }

    fn generated_dirs(store: &Store) -> Vec<String> {
        let mut dirs: Vec<String> = fs::read_dir(store.cursors_dir())
            .map(|d| {
                d.flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        dirs.sort();
        dirs
    }

    fn with_cursor(preset: &Preset, cursor: CursorSpec) -> Preset {
        let mut p = preset.clone();
        p.look.cursor = cursor;
        p
    }

    /// A PC where the user had their own cursors, with no `Pin`/`Person` values.
    fn user_cursors(b: &mut MockBackend) {
        b.set_setting(
            SettingKey::CursorArrow,
            Captured::Value(SettingValue::Str(r"C:\mine\arrow.cur".into())),
        );
        b.set_setting(
            SettingKey::CursorScheme,
            Captured::Value(SettingValue::Str("My scheme".into())),
        );
        b.set_setting(
            SettingKey::CursorHand,
            Captured::Value(SettingValue::ExpandStr(
                r"%SystemRoot%\mine\hand.cur".into(),
            )),
        );
    }

    #[test]
    fn generated_cursors_are_written_reported_once_and_restored() {
        let (_tmp, store, mut backend, presets) = setup();
        user_cursors(&mut backend);
        let original = backend.state().clone();
        let report =
            apply_preset(&mut backend, &store, &presets[0], &ApplyOptions::default()).unwrap();
        assert_eq!(
            report
                .items
                .iter()
                .filter(|i| i.item == ApplyItemKind::Cursors)
                .count(),
            1,
            "one row for the whole set"
        );
        assert_eq!(item(&report, ApplyItemKind::Cursors), &Outcome::Ok);
        let Captured::Value(SettingValue::Str(path)) = arrow(&backend) else {
            panic!("Arrow is not a string");
        };
        assert!(
            path.ends_with("arrow.cur") && Path::new(&path).is_file(),
            "{path}"
        );
        assert_eq!(
            backend.read(SettingKey::CursorScheme),
            Captured::Value(SettingValue::Str("Veneer orchard".into()))
        );
        assert!(matches!(
            backend.read(SettingKey::CursorPin),
            Captured::Value(SettingValue::Str(_))
        ));

        let snap = store.original_snapshot().unwrap().unwrap();
        assert_eq!(snap.settings[&SettingKey::CursorPin], Captured::Absent);
        assert_eq!(
            snap.settings[&SettingKey::CursorHand],
            Captured::Value(SettingValue::ExpandStr(
                r"%SystemRoot%\mine\hand.cur".into()
            ))
        );

        restore_original(&mut backend, &store).unwrap();
        assert_eq!(backend.state(), &original);
        assert!(generated_dirs(&store).is_empty(), "the generated files go");
    }

    #[test]
    fn only_the_cursor_folder_in_use_stays() {
        let (_tmp, store, mut backend, presets) = setup();
        apply_preset(&mut backend, &store, &presets[0], &ApplyOptions::default()).unwrap();
        assert_eq!(generated_dirs(&store).len(), 1);
        apply_preset(&mut backend, &store, &presets[1], &ApplyOptions::default()).unwrap();
        let dirs = generated_dirs(&store);
        assert_eq!(dirs.len(), 1, "{dirs:?}");
        let Captured::Value(SettingValue::Str(path)) = arrow(&backend) else {
            panic!("Arrow is not a string");
        };
        assert!(path.contains(&dirs[0]), "{path} vs {dirs:?}");
    }

    #[test]
    fn keep_without_earlier_cursor_changes_writes_nothing() {
        let (_tmp, store, mut backend, presets) = setup();
        user_cursors(&mut backend);
        let before = backend.state().settings.clone();
        let preset = with_cursor(&presets[0], CursorSpec::Keep);
        let report = apply_preset(&mut backend, &store, &preset, &ApplyOptions::default()).unwrap();
        assert!(
            report
                .items
                .iter()
                .all(|i| i.item != ApplyItemKind::Cursors)
        );
        let snap = store.original_snapshot().unwrap().unwrap();
        assert!(snap.settings.keys().all(|k| !k.is_cursor()));
        for key in CURSOR_KEYS {
            assert_eq!(backend.state().settings.get(&key), before.get(&key));
        }
        assert!(generated_dirs(&store).is_empty());
    }

    #[test]
    fn keep_after_generated_brings_the_users_own_cursors_back() {
        let (_tmp, store, mut backend, presets) = setup();
        user_cursors(&mut backend);
        let own = backend.state().settings.clone();
        apply_preset(&mut backend, &store, &presets[0], &ApplyOptions::default()).unwrap();
        assert_ne!(arrow(&backend), own[&SettingKey::CursorArrow]);

        let preset = with_cursor(&presets[1], CursorSpec::Keep);
        let report = apply_preset(&mut backend, &store, &preset, &ApplyOptions::default()).unwrap();
        assert_eq!(item(&report, ApplyItemKind::Cursors), &Outcome::Ok);
        for key in CURSOR_KEYS {
            assert_eq!(
                backend.read(key),
                own.get(&key).cloned().unwrap_or(Captured::Absent),
                "{key:?}"
            );
        }
        assert!(generated_dirs(&store).is_empty());
    }

    #[test]
    fn locked_cursors_are_skipped_entirely() {
        let (_tmp, store, mut backend, presets) = setup();
        user_cursors(&mut backend);
        let before = backend.state().settings.clone();
        let opts = ApplyOptions {
            locked: [LockCategory::Cursors].into(),
            ..Default::default()
        };
        let report = apply_preset(&mut backend, &store, &presets[0], &opts).unwrap();
        assert_eq!(
            item(&report, ApplyItemKind::Cursors),
            &Outcome::Skipped(Reason::new(Reason::LOCKED))
        );
        for key in CURSOR_KEYS {
            assert_eq!(
                backend.state().settings.get(&key),
                before.get(&key),
                "{key:?}"
            );
        }
        let snap = store.original_snapshot().unwrap().unwrap();
        assert!(snap.settings.keys().all(|k| !k.is_cursor()));
        assert!(generated_dirs(&store).is_empty());
    }

    #[test]
    fn high_contrast_skips_the_cursors() {
        let (_tmp, store, mut backend, presets) = setup();
        backend.set_capabilities(Capabilities {
            build: 26100,
            high_contrast: true,
            ..Default::default()
        });
        let before = arrow(&backend);
        let report =
            apply_preset(&mut backend, &store, &presets[0], &ApplyOptions::default()).unwrap();
        assert_eq!(
            item(&report, ApplyItemKind::Cursors),
            &Outcome::Skipped(Reason::new(Reason::HIGH_CONTRAST))
        );
        assert_eq!(arrow(&backend), before);
    }

    /// A snapshot made by v0.1.0 has no cursor keys: the first cursor write adds them, and
    /// Restore brings the cursors back without touching what the snapshot already held.
    #[test]
    fn a_v0_1_0_snapshot_gains_cursor_keys_on_the_first_cursor_write() {
        let (_tmp, store, mut backend, presets) = setup();
        user_cursors(&mut backend);
        let original = backend.state().clone();
        // v0.1.0 applied the look keys only and left no cursor entries.
        let preset = with_cursor(&presets[0], CursorSpec::Keep);
        apply_preset(&mut backend, &store, &preset, &ApplyOptions::default()).unwrap();
        let old = store.original_snapshot().unwrap().unwrap();
        assert_eq!(old.settings.len(), 18);

        apply_preset(&mut backend, &store, &presets[0], &ApplyOptions::default()).unwrap();
        let new = store.original_snapshot().unwrap().unwrap();
        assert_eq!(new.settings.len(), 18 + CURSOR_KEYS.len());
        for (key, value) in &old.settings {
            assert_eq!(&new.settings[key], value, "{key:?} must not be replaced");
        }
        assert_eq!(new.wallpaper, old.wallpaper);

        let report = restore_original(&mut backend, &store).unwrap().unwrap();
        assert!(!report.has_failures());
        assert_eq!(backend.state(), &original);
    }

    #[test]
    fn windows_default_cursors_clean_up_pin_and_person() {
        let (_tmp, store, mut backend, presets) = setup();
        apply_preset(&mut backend, &store, &presets[0], &ApplyOptions::default()).unwrap();
        assert!(matches!(
            backend.read(SettingKey::CursorPin),
            Captured::Value(_)
        ));
        let preset = with_cursor(&presets[1], CursorSpec::WindowsDefault);
        apply_preset(&mut backend, &store, &preset, &ApplyOptions::default()).unwrap();
        assert_eq!(backend.read(SettingKey::CursorPin), Captured::Absent);
        assert_eq!(backend.read(SettingKey::CursorPerson), Captured::Absent);
        assert_eq!(
            arrow(&backend),
            Captured::Value(SettingValue::ExpandStr(
                r"%SystemRoot%\cursors\aero_arrow.cur".into()
            ))
        );
    }

    #[test]
    fn expand_str_survives_snapshot_json() {
        let mut snap = Snapshot::new(1);
        snap.settings.insert(
            SettingKey::CursorSizeNWSE,
            Captured::Value(SettingValue::ExpandStr(
                r"%SystemRoot%\cursors\x.cur".into(),
            )),
        );
        snap.settings
            .insert(SettingKey::CursorPin, Captured::Absent);
        let json = serde_json::to_string(&snap).unwrap();
        assert!(json.contains("\"expand_str\""), "{json}");
        assert!(json.contains("cursor_size_nwse"), "{json}");
        assert_eq!(serde_json::from_str::<Snapshot>(&json).unwrap(), snap);
    }

    fn window_cfg(b: &MockBackend) -> Option<crate::WindowStyleConfig> {
        b.window_style().cloned()
    }

    #[test]
    fn apply_hands_the_window_style_to_the_agent() {
        let (_tmp, store, mut backend, presets) = setup();
        let orchard = &presets[0];
        let opts = ApplyOptions {
            window_exclude: vec!["game.exe".into()],
            ..Default::default()
        };
        let report = apply_preset(&mut backend, &store, orchard, &opts).unwrap();
        assert_eq!(item(&report, ApplyItemKind::WindowStyle), &Outcome::Ok);
        let cfg = window_cfg(&backend).expect("config handed over");
        assert!(cfg.enabled);
        assert_eq!(cfg.style, orchard.windows);
        assert_eq!(cfg.accent, orchard.look.accent);
        assert_eq!(cfg.exclude, vec!["game.exe".to_string()]);
    }

    #[test]
    fn a_preset_without_window_style_turns_the_agent_config_off() {
        let (_tmp, store, mut backend, presets) = setup();
        apply_preset(&mut backend, &store, &presets[0], &ApplyOptions::default()).unwrap();
        let mut plain = presets[1].clone();
        plain.windows = crate::WindowStyle::default();
        apply_preset(&mut backend, &store, &plain, &ApplyOptions::default()).unwrap();
        let cfg = window_cfg(&backend).expect("a config, switched off");
        assert!(!cfg.enabled);
    }

    #[test]
    fn locked_windows_leave_the_agent_config_alone() {
        let (_tmp, store, mut backend, presets) = setup();
        apply_preset(&mut backend, &store, &presets[0], &ApplyOptions::default()).unwrap();
        let before = window_cfg(&backend);
        let opts = ApplyOptions {
            locked: [LockCategory::Windows].into(),
            ..Default::default()
        };
        let report = apply_preset(&mut backend, &store, &presets[4], &opts).unwrap();
        assert_eq!(
            item(&report, ApplyItemKind::WindowStyle),
            &Outcome::Skipped(Reason::new(Reason::LOCKED))
        );
        assert_eq!(window_cfg(&backend), before);
    }

    #[test]
    fn restore_and_reset_turn_window_styling_off() {
        let (_tmp, store, mut backend, presets) = setup();
        apply_preset(&mut backend, &store, &presets[0], &ApplyOptions::default()).unwrap();
        assert!(window_cfg(&backend).is_some());
        let report = restore_original(&mut backend, &store).unwrap().unwrap();
        assert!(!report.has_failures());
        assert_eq!(window_cfg(&backend), None);

        apply_preset(&mut backend, &store, &presets[0], &ApplyOptions::default()).unwrap();
        let locked = ApplyOptions {
            locked: LockCategory::ALL.into(),
            ..Default::default()
        };
        let _ = apply_preset(&mut backend, &store, &presets[1], &locked);
        let report = reset_to_windows_default(&mut backend, &store).unwrap();
        assert!(!report.has_failures());
        assert_eq!(window_cfg(&backend), None, "reset ignores Keep mine");
    }
}
