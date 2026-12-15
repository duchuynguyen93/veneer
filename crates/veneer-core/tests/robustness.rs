//! M1.55: damaged or odd on-disk state, slideshow restore, cursor pruning, settings merging.

use std::fs;
use std::path::{Path, PathBuf};

use veneer_core::presets::builtin;
use veneer_core::{
    ApplyItemKind, ApplyOptions, Backend, Captured, CoreError, CursorSpec, MockBackend, Outcome,
    Reason, SettingKey, SettingValue, Settings, Snapshot, Store, WallpaperKind, apply_preset,
    apply_preset_force_new_snapshot, reset_to_windows_default, restore_original,
};

fn setup() -> (tempfile::TempDir, Store, MockBackend) {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::new(tmp.path().join("veneer"));
    let wp = tmp.path().join("original.jpg");
    fs::write(&wp, b"original wallpaper bytes").unwrap();
    let mut backend = MockBackend::new();
    backend.set_wallpaper_file(&wp);
    (tmp, store, backend)
}

/// The user chose to replace a slideshow / Spotlight background.
fn replacing() -> ApplyOptions {
    ApplyOptions {
        replace_slideshow: true,
        ..Default::default()
    }
}

fn snapshot_path(store: &Store) -> PathBuf {
    store.dir.join("original-snapshot.json")
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .map(|d| {
            d.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

fn item(report: &veneer_core::ApplyReport, kind: ApplyItemKind) -> &Outcome {
    &report
        .items
        .iter()
        .find(|i| i.item == kind)
        .unwrap()
        .outcome
}

// ---------------------------------------------------------------------------------------------
// Damaged snapshot

#[test]
fn an_empty_snapshot_file_takes_the_snapshot_lost_path() {
    let (_tmp, store, mut backend) = setup();
    let preset = &builtin()[0];
    apply_preset(&mut backend, &store, preset, &ApplyOptions::default()).unwrap();
    assert!(backend.marker());

    // A power cut left a zero-byte file.
    fs::write(snapshot_path(&store), b"").unwrap();
    assert!(!store.snapshot_exists(), "a damaged file is not a snapshot");
    let err = apply_preset(&mut backend, &store, preset, &ApplyOptions::default()).unwrap_err();
    assert!(matches!(err, CoreError::SnapshotLost), "{err:?}");
    // The way out the UI offers still works.
    let r = apply_preset_force_new_snapshot(&mut backend, &store, preset, &ApplyOptions::default())
        .unwrap();
    assert!(!r.has_failures());
    assert!(store.original_snapshot().unwrap().is_some());
}

#[test]
fn a_garbage_snapshot_is_moved_aside_not_deleted() {
    let (_tmp, store, _backend) = setup();
    fs::create_dir_all(&store.dir).unwrap();
    fs::write(snapshot_path(&store), b"{ this is not json").unwrap();
    assert!(store.original_snapshot().unwrap().is_none());
    let found = names(&store.dir);
    assert!(
        !found.contains(&"original-snapshot.json".to_string()),
        "{found:?}"
    );
    let aside: Vec<_> = found
        .iter()
        .filter(|n| n.starts_with("original-snapshot.corrupt-") && n.ends_with(".json"))
        .collect();
    assert_eq!(aside.len(), 1, "{found:?}");
    assert_eq!(
        fs::read(store.dir.join(aside[0])).unwrap(),
        b"{ this is not json"
    );
}

#[test]
fn valid_json_of_the_wrong_shape_is_corrupt_too() {
    let (_tmp, store, _backend) = setup();
    fs::create_dir_all(&store.dir).unwrap();
    fs::write(snapshot_path(&store), br#"{"hello": 1}"#).unwrap();
    assert!(store.original_snapshot().unwrap().is_none());
    assert!(names(&store.dir).iter().any(|n| n.contains(".corrupt-")));
}

#[test]
fn a_newer_snapshot_blocks_apply_and_restore_but_not_reset() {
    let (_tmp, store, mut backend) = setup();
    let preset = &builtin()[0];
    apply_preset(&mut backend, &store, preset, &ApplyOptions::default()).unwrap();
    let mut newer = store.original_snapshot().unwrap().unwrap();
    newer.schema_version = 99;
    store.save_snapshot(&newer).unwrap();
    let before = fs::read(snapshot_path(&store)).unwrap();

    assert!(matches!(
        apply_preset(&mut backend, &store, preset, &ApplyOptions::default()),
        Err(CoreError::UnsupportedSnapshot(99))
    ));
    assert!(matches!(
        restore_original(&mut backend, &store),
        Err(CoreError::UnsupportedSnapshot(99))
    ));
    let r = reset_to_windows_default(&mut backend, &store).unwrap();
    assert!(!r.has_failures(), "{r:?}");
    // The newer Veneer still needs its file: not renamed, not rewritten.
    assert_eq!(fs::read(snapshot_path(&store)).unwrap(), before);
    assert!(!names(&store.dir).iter().any(|n| n.contains(".corrupt-")));
}

#[test]
fn a_newer_snapshot_with_a_different_shape_is_still_only_unsupported() {
    let (_tmp, store, _backend) = setup();
    fs::create_dir_all(&store.dir).unwrap();
    fs::write(
        snapshot_path(&store),
        br#"{"schema_version": 7, "something_new": [1, 2]}"#,
    )
    .unwrap();
    assert!(matches!(
        store.original_snapshot(),
        Err(CoreError::UnsupportedSnapshot(7))
    ));
    assert!(snapshot_path(&store).exists());
}

#[test]
fn reset_survives_a_garbage_snapshot() {
    let (_tmp, store, mut backend) = setup();
    apply_preset(
        &mut backend,
        &store,
        &builtin()[0],
        &ApplyOptions::default(),
    )
    .unwrap();
    fs::write(snapshot_path(&store), b"\0\0\0").unwrap();
    let r = reset_to_windows_default(&mut backend, &store).unwrap();
    assert!(!r.has_failures(), "{r:?}");
}

#[test]
fn saving_leaves_no_temp_file_behind() {
    let (_tmp, store, mut backend) = setup();
    apply_preset(
        &mut backend,
        &store,
        &builtin()[0],
        &ApplyOptions::default(),
    )
    .unwrap();
    store.save_settings(&Settings::default()).unwrap();
    store
        .save_window_style(&veneer_core::WindowStyleConfig::default())
        .unwrap();
    for dir in [store.dir.clone(), store.cache_dir()] {
        let tmp: Vec<_> = names(&dir)
            .into_iter()
            .filter(|n| n.ends_with(".tmp"))
            .collect();
        assert!(tmp.is_empty(), "{tmp:?}");
    }
}

#[test]
fn a_failed_save_removes_its_temp_file() {
    let (_tmp, store, _backend) = setup();
    // The target is a directory, so the rename fails after the temp file was written.
    fs::create_dir_all(snapshot_path(&store)).unwrap();
    assert!(store.save_snapshot(&Snapshot::new(1)).is_err());
    assert!(!names(&store.dir).iter().any(|n| n.ends_with(".tmp")));
}

/// A snapshot as v0.1.x wrote it: no `slideshow`, no `position`, `per_monitor_backup` missing.
const OLD_SNAPSHOT: &str = r##"{
  "schema_version": 1,
  "created_unix": 1765000000,
  "settings": {
    "apps_light": {"state": "value", "value": {"type": "dword", "value": 1}},
    "taskbar_da": {"state": "absent"}
  },
  "wallpaper": {"state": "value", "value": {
    "kind": {"kind": "slideshow"},
    "per_monitor": []
  }}
}"##;

#[test]
fn an_old_format_snapshot_still_loads() {
    let (_tmp, store, _backend) = setup();
    fs::create_dir_all(&store.dir).unwrap();
    fs::write(snapshot_path(&store), OLD_SNAPSHOT).unwrap();
    let snap = store.original_snapshot().unwrap().expect("loads");
    assert_eq!(snap.created_unix, 1_765_000_000);
    let Some(Captured::Value(w)) = snap.wallpaper else {
        panic!("wallpaper missing");
    };
    assert_eq!(w.kind, WallpaperKind::Slideshow);
    assert!(w.slideshow.is_none());
    assert!(!names(&store.dir).iter().any(|n| n.contains(".corrupt-")));
}

// ---------------------------------------------------------------------------------------------
// Slideshow and Spotlight

#[test]
fn replacing_then_restoring_brings_the_slideshow_back() {
    let (_tmp, store, mut backend) = setup();
    backend.set_wallpaper_slideshow(&[r"C:\Users\me\Pictures\Trips", r"C:\Users\me\Pictures\Cats"]);
    let before = backend.state().clone();

    let r = apply_preset(&mut backend, &store, &builtin()[1], &replacing()).unwrap();
    assert_eq!(item(&r, ApplyItemKind::Wallpaper), &Outcome::Ok);
    let Captured::Value(now) = backend.read_wallpaper() else {
        panic!("no wallpaper");
    };
    assert!(
        !matches!(now.kind, WallpaperKind::Slideshow),
        "reset replaced it"
    );

    let r = restore_original(&mut backend, &store).unwrap().unwrap();
    assert_eq!(item(&r, ApplyItemKind::Wallpaper), &Outcome::Ok);
    assert_eq!(backend.state().wallpaper, before.wallpaper);
    let Captured::Value(w) = backend.read_wallpaper() else {
        panic!("no wallpaper");
    };
    assert_eq!(w.kind, WallpaperKind::Slideshow);
    assert_eq!(
        w.slideshow.unwrap().paths,
        [r"C:\Users\me\Pictures\Trips", r"C:\Users\me\Pictures\Cats"]
    );
}

#[test]
fn a_slideshow_without_recorded_sources_and_spotlight_need_a_manual_step() {
    for kind in [WallpaperKind::Slideshow, WallpaperKind::Spotlight] {
        let (_tmp, store, mut backend) = setup();
        backend.set_wallpaper_kind(kind);
        apply_preset(&mut backend, &store, &builtin()[1], &replacing()).unwrap();
        let r = restore_original(&mut backend, &store).unwrap().unwrap();
        assert!(
            matches!(
                item(&r, ApplyItemKind::Wallpaper),
                Outcome::Skipped(Reason { key, .. }) if *key == Reason::WALLPAPER_RESTORE_MANUAL
            ),
            "{r:?}"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// Cursor pruning

fn cursor_dirs(store: &Store) -> Vec<String> {
    names(&store.cursors_dir())
}

/// A fake user-owned cursor folder inside Veneer's cursor folder, as left by "take the current
/// look as the original".
fn plant_folder(store: &Store, name: &str) -> PathBuf {
    let dir = store.cursors_dir().join(name);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("arrow.cur"), b"x").unwrap();
    dir
}

fn point_arrow_at(backend: &mut MockBackend, value: SettingValue) {
    backend.set_setting(SettingKey::CursorArrow, Captured::Value(value));
}

#[test]
fn restore_keeps_a_cursor_folder_the_restored_values_point_into() {
    for expanded in [true, false] {
        let (_tmp, store, mut backend) = setup();
        let dir = plant_folder(&store, "deadbeef");
        let value = if expanded {
            SettingValue::Str(dir.join("arrow.cur").display().to_string())
        } else {
            SettingValue::ExpandStr(r"%LOCALAPPDATA%\veneer\cursors\deadbeef\arrow.cur".into())
        };
        point_arrow_at(&mut backend, value);
        apply_preset(
            &mut backend,
            &store,
            &builtin()[0],
            &ApplyOptions::default(),
        )
        .unwrap();
        assert!(cursor_dirs(&store).len() >= 2, "ours came too");

        let r = restore_original(&mut backend, &store).unwrap().unwrap();
        assert!(!r.has_failures());
        assert_eq!(cursor_dirs(&store), ["deadbeef"], "expanded={expanded}");
    }
}

#[test]
fn restore_still_cleans_up_folders_nothing_points_into() {
    let (_tmp, store, mut backend) = setup();
    apply_preset(
        &mut backend,
        &store,
        &builtin()[0],
        &ApplyOptions::default(),
    )
    .unwrap();
    assert_eq!(cursor_dirs(&store).len(), 1);
    restore_original(&mut backend, &store).unwrap().unwrap();
    assert!(cursor_dirs(&store).is_empty());
}

/// A preset that writes the stock cursors, so `CursorPin` is left as it is.
fn stock_cursors() -> veneer_core::Preset {
    let mut p = builtin()[0].clone();
    p.look.cursor = CursorSpec::WindowsDefault;
    p
}

#[test]
fn nothing_is_pruned_when_a_cursor_value_cannot_be_read() {
    let (_tmp, store, mut backend) = setup();
    plant_folder(&store, "stray");
    backend.set_setting(
        SettingKey::CursorPin,
        Captured::Unreadable("access denied".into()),
    );
    apply_preset(
        &mut backend,
        &store,
        &stock_cursors(),
        &ApplyOptions::default(),
    )
    .unwrap();
    assert!(cursor_dirs(&store).contains(&"stray".to_string()));

    // Control: with everything readable the stray folder goes.
    let (_tmp, store, mut backend) = setup();
    plant_folder(&store, "stray");
    apply_preset(
        &mut backend,
        &store,
        &stock_cursors(),
        &ApplyOptions::default(),
    )
    .unwrap();
    assert!(!cursor_dirs(&store).contains(&"stray".to_string()));
}

#[test]
fn nothing_is_pruned_when_writing_the_cursors_failed() {
    let (_tmp, store, mut backend) = setup();
    plant_folder(&store, "stray");
    backend.fail_writes(SettingKey::CursorArrow);
    let r = apply_preset(
        &mut backend,
        &store,
        &builtin()[0],
        &ApplyOptions::default(),
    )
    .unwrap();
    assert!(matches!(
        item(&r, ApplyItemKind::Cursors),
        Outcome::Failed(_)
    ));
    assert!(cursor_dirs(&store).contains(&"stray".to_string()));
}

// ---------------------------------------------------------------------------------------------
// Settings

#[test]
fn the_gui_save_keeps_the_exclude_list_from_disk() {
    let (_tmp, store, _backend) = setup();
    let mut cli = Settings {
        window_exclude: vec!["game.exe".into()],
        ..Default::default()
    };
    store.save_settings(&cli).unwrap();

    // The GUI loaded earlier (empty list), changed something else, and saves.
    let gui = Settings {
        author: "Me".into(),
        ..Default::default()
    };
    store.save_settings_keep_exclude(&gui).unwrap();
    let on_disk = store.load_settings().unwrap();
    assert_eq!(on_disk.author, "Me");
    assert_eq!(on_disk.window_exclude, ["game.exe"]);

    // `save_settings` (the CLI) still writes the list it is given.
    cli.window_exclude.clear();
    store.save_settings(&cli).unwrap();
    assert!(store.load_settings().unwrap().window_exclude.is_empty());
}

#[test]
fn the_gui_save_works_without_a_settings_file() {
    let (_tmp, store, _backend) = setup();
    let s = Settings {
        window_exclude: vec!["a.exe".into()],
        ..Default::default()
    };
    store.save_settings_keep_exclude(&s).unwrap();
    assert_eq!(store.load_settings().unwrap().window_exclude, ["a.exe"]);
}
