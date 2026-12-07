//! Orchestration: snapshot, generate the wallpaper, apply; and the way back.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use image::ImageEncoder;
use image::codecs::png::{CompressionType, FilterType, PngEncoder};

use crate::backend::{ApplyReport, Backend};
use crate::error::CoreError;
use crate::model::{Preset, SystemLook};
use crate::snapshot::{Captured, SettingKey, Snapshot, WallpaperKind, WallpaperOriginal};
use crate::store::Store;
use crate::wallpaper::{self, WallpaperSpec};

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

/// Copies the current wallpaper file into `<dir>/backup/` and returns the copy's path.
fn backup_wallpaper_file(store: &Store, src: &Path) -> Result<Option<String>, CoreError> {
    if !src.is_file() {
        return Ok(None);
    }
    let dir = store.backup_dir();
    // After a restore the system points at our backup copy; reuse it instead of copying a
    // file onto itself (which would truncate it).
    if src.starts_with(&dir) {
        return Ok(Some(src.display().to_string()));
    }
    fs::create_dir_all(&dir)?;
    let ext = src.extension().and_then(|e| e.to_str()).unwrap_or("img");
    let dst = dir.join(format!("wallpaper.{ext}"));
    fs::copy(src, &dst)?;
    Ok(Some(dst.display().to_string()))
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
        if let Captured::Value(WallpaperOriginal {
            kind: WallpaperKind::Picture { path, backup_copy },
            ..
        }) = &mut original
        {
            *backup_copy = backup_wallpaper_file(store, Path::new(path.as_str()))?;
        }
        snap.wallpaper = Some(original);
        changed = true;
    }
    if changed {
        store.save_snapshot(&snap)?;
    }
    Ok(changed)
}

pub fn apply_preset(
    backend: &mut dyn Backend,
    store: &Store,
    preset: &Preset,
) -> Result<ApplyReport, CoreError> {
    apply_look(backend, store, &preset.id, &preset.look)
}

fn apply_look(
    backend: &mut dyn Backend,
    store: &Store,
    id: &str,
    look: &SystemLook,
) -> Result<ApplyReport, CoreError> {
    // An existing file is applied as is; anything else is generated at screen size.
    let wallpaper: Option<PathBuf> = match &look.wallpaper {
        WallpaperSpec::File { path } => {
            let p = PathBuf::from(path);
            p.is_file().then_some(p)
        }
        spec => {
            let png = store.wallpaper_path(id);
            write_wallpaper(spec, backend.screen_size(), &png)?;
            Some(png)
        }
    };
    let keys = backend.keys_for(look);
    capture_before_write(backend, store, &keys, wallpaper.is_some())?;
    Ok(backend.apply(look, wallpaper.as_deref()))
}

/// "Reset to Windows default": captures originals first (so Restore still works), then applies
/// the factory look. Needs no prior snapshot of its own.
pub fn reset_to_windows_default(
    backend: &mut dyn Backend,
    store: &Store,
) -> Result<ApplyReport, CoreError> {
    apply_look(
        backend,
        store,
        "windows-default",
        &SystemLook::windows_default(),
    )
}

/// `Ok(None)` when there is nothing to restore. The snapshot is deleted only if every item
/// succeeded, so a partial restore can be retried.
pub fn restore_original(
    backend: &mut dyn Backend,
    store: &Store,
) -> Result<Option<ApplyReport>, CoreError> {
    let Some(snap) = store.original_snapshot()? else {
        return Ok(None);
    };
    let report = backend.restore(&snap);
    if !report.has_failures() {
        // The wallpaper backup stays on disk: the system may now point at it.
        store.clear_original_snapshot()?;
    }
    Ok(Some(report))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{MockBackend, Outcome, Reason};
    use crate::model::SystemLook;
    use crate::presets::builtin;
    use crate::snapshot::SettingValue;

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

        apply_preset(&mut backend, &store, &presets[0]).unwrap();
        let first = store.original_snapshot().unwrap().expect("snapshot");
        assert_eq!(first.schema_version, 1);
        assert_eq!(first.settings.len(), 18);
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

        apply_preset(&mut backend, &store, &presets[1]).unwrap();
        let second = store.original_snapshot().unwrap().unwrap();
        assert_eq!(
            first, second,
            "second apply must not overwrite the snapshot"
        );
        assert!(store.wallpaper_path("overclock").is_file());
    }

    #[test]
    fn restore_returns_to_original_and_clears_snapshot() {
        let (_tmp, store, mut backend, presets) = setup();
        let original = backend.state().clone();
        apply_preset(&mut backend, &store, &presets[2]).unwrap();
        apply_preset(&mut backend, &store, &presets[4]).unwrap();

        let report = restore_original(&mut backend, &store)
            .unwrap()
            .expect("report");
        assert!(!report.has_failures());
        assert_eq!(backend.state(), &original);
        assert!(store.original_snapshot().unwrap().is_none());

        // A later apply snapshots afresh.
        apply_preset(&mut backend, &store, &presets[3]).unwrap();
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
        apply_preset(&mut backend, &store, &presets[0]).unwrap();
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
        apply_preset(&mut backend, &store, &presets[0]).unwrap();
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
        apply_preset(&mut backend, &store, &presets[1]).unwrap();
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
        apply_preset(&mut backend, &store, &presets[0]).unwrap();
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
        apply_preset(&mut backend, &store, &presets[1]).unwrap();
        assert_eq!(fs::read(&backup).unwrap(), b"original wallpaper bytes");
    }

    #[test]
    fn reset_to_windows_default_snapshots_and_restores() {
        let (_tmp, store, mut backend, presets) = setup();
        apply_preset(&mut backend, &store, &presets[1]).unwrap();
        restore_original(&mut backend, &store).unwrap();
        let original = backend.state().clone();
        assert!(store.original_snapshot().unwrap().is_none());

        let report = reset_to_windows_default(&mut backend, &store).unwrap();
        assert!(!report.has_failures());
        assert!(store.original_snapshot().unwrap().is_some());
        let d = SystemLook::windows_default();
        let expect: std::collections::BTreeMap<_, _> = crate::look_values(&d)
            .into_iter()
            .map(|(k, v)| (k, Captured::Value(v)))
            .collect();
        assert_eq!(backend.state().settings, expect);
        // The Windows wallpaper does not exist on the test machine: kept, reported as skipped.
        assert!(report.items.iter().any(|i| i.item == crate::ApplyItemKind::Wallpaper
            && matches!(&i.outcome, Outcome::Skipped(r) if r.key == Reason::WALLPAPER_MISSING)));
        assert_eq!(backend.state().wallpaper, original.wallpaper);

        restore_original(&mut backend, &store).unwrap().unwrap();
        assert_eq!(backend.state(), &original);
    }

    #[test]
    fn reset_keeps_existing_snapshot() {
        let (_tmp, store, mut backend, presets) = setup();
        apply_preset(&mut backend, &store, &presets[0]).unwrap();
        let first = store.original_snapshot().unwrap();
        reset_to_windows_default(&mut backend, &store).unwrap();
        assert_eq!(store.original_snapshot().unwrap(), first);
    }

    #[test]
    fn snapshot_json_round_trip_and_version_gate() {
        let (_tmp, store, mut backend, presets) = setup();
        backend.set_setting(SettingKey::MinAnimate, Captured::Unreadable("x".into()));
        apply_preset(&mut backend, &store, &presets[0]).unwrap();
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
        let expect: std::collections::BTreeMap<_, _> =
            crate::look_values(&SystemLook::windows_default())
                .into_iter()
                .map(|(k, v)| (k, Captured::Value(v)))
                .collect();
        assert_eq!(mock.state().settings, expect);
        assert_eq!(
            mock.read(SettingKey::SearchMode),
            Captured::Value(SettingValue::Dword(2))
        );
    }
}
