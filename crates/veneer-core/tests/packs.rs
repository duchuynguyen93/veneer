//! `.veneer` packs: round trips and the hardening against hostile files.

use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};

use veneer_core::packs::{
    self, FORMAT, PackError, PackMeta, PackWarning, delete_imported, export_pack, import_pack,
    inspect_pack, list_imported,
};
use veneer_core::presets::builtin;
use veneer_core::{
    Backdrop, BorderStyle, CaptionStyle, CornerStyle, CursorSpec, CursorStyle, Preset,
    PresetOverride, Rgb, Settings, Store, WallpaperSpec, WindowStyle,
};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

struct Env {
    _dir: tempfile::TempDir,
    root: PathBuf,
    store: Store,
}

fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let store = Store::new(root.join("data"));
    Env {
        _dir: dir,
        root,
        store,
    }
}

fn orchard() -> Preset {
    builtin().into_iter().find(|p| p.id == "orchard").unwrap()
}

fn png(w: u32, h: u32) -> Vec<u8> {
    let img = image::RgbImage::from_fn(w, h, |x, y| {
        image::Rgb([(x % 251) as u8, (y % 241) as u8, 90])
    });
    let mut out = Vec::new();
    img.write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

fn zip_bytes(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, data) in entries {
        if name.ends_with('/') {
            zip.add_directory(*name, opts).unwrap();
        } else {
            zip.start_file(*name, opts).unwrap();
            zip.write_all(data).unwrap();
        }
    }
    zip.finish().unwrap().into_inner()
}

/// `theme.toml` text: `format`, author, and the preset after `edit` ran on its TOML table.
fn theme_toml(preset: &Preset, format: i64, edit: impl FnOnce(&mut toml::Table)) -> String {
    let mut preset_table = toml::Table::try_from(preset).unwrap();
    edit(&mut preset_table);
    let mut t = toml::Table::new();
    t.insert("format".into(), format.into());
    t.insert("author".into(), "Tester".into());
    t.insert("version".into(), "1.0".into());
    t.insert("preset".into(), preset_table.into());
    toml::to_string(&t).unwrap()
}

fn write_pack(env: &Env, name: &str, entries: &[(&str, &[u8])]) -> PathBuf {
    let path = env.root.join(name);
    fs::write(&path, zip_bytes(entries)).unwrap();
    path
}

/// A pack of `preset` with an unmodified `theme.toml` and no image.
fn simple_pack(env: &Env, preset: &Preset) -> PathBuf {
    let text = theme_toml(preset, 1, |_| {});
    write_pack(env, "p.veneer", &[("theme.toml", text.as_bytes())])
}

fn with_id(id: &str) -> Preset {
    Preset {
        id: id.into(),
        ..orchard()
    }
}

fn file_wallpaper(path: &Path) -> Preset {
    let mut p = orchard();
    p.look.wallpaper = WallpaperSpec::File {
        path: path.to_string_lossy().into_owned(),
    };
    p
}

fn stored_files(env: &Env, id: &str) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(env.store.themes_dir().join(id))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn round_trip_gives_an_equal_preset() {
    let env = env();
    let mut original = orchard();
    original.id = "my-orchard".into();
    original.tweaks.corner_radius = 20.5;
    original.tweaks.opacity = 0.62;
    let out = env.root.join("o.veneer");
    let mut meta = PackMeta::new("Ada");
    meta.description = "Soft\nand bright".into();
    meta.license = "CC-BY-4.0".into();
    let warnings = export_pack(&original, &meta, &out).unwrap();
    assert!(warnings.is_empty());

    let summary = inspect_pack(&out).unwrap();
    assert_eq!(summary.name, "Orchard");
    assert_eq!(summary.meta.author, "Ada");
    assert_eq!(summary.meta.description, "Soft\nand bright");

    let done = import_pack(&env.store, &out).unwrap();
    assert_eq!(done.id, "my-orchard");
    assert_eq!(done.meta, meta);
    assert!(done.warnings.is_empty());
    assert_eq!(list_imported(&env.store), vec![original]);
}

#[test]
fn a_generated_cursor_travels_inside_the_pack() {
    let env = env();
    let mut original = with_id("pixel-pack");
    original.look.cursor = CursorSpec::Generated {
        style: CursorStyle::Pixel,
        fill: Rgb(1, 2, 3),
        outline: Rgb(250, 251, 252),
        accent: Rgb(9, 8, 7),
    };
    let out = env.root.join("c.veneer");
    export_pack(&original, &PackMeta::new("Ada"), &out).unwrap();
    // The cursor is in the file as text, not lost on the way.
    let mut zip = zip::ZipArchive::new(fs::File::open(&out).unwrap()).unwrap();
    let mut text = String::new();
    std::io::Read::read_to_string(&mut zip.by_name("theme.toml").unwrap(), &mut text).unwrap();
    assert!(text.contains("pixel") && text.contains("#FAFBFC"), "{text}");

    import_pack(&env.store, &out).unwrap();
    let back = list_imported(&env.store).pop().unwrap();
    assert_eq!(back.look.cursor, original.look.cursor);
    assert_eq!(back, original);
}

#[test]
fn a_pack_without_a_cursor_field_imports_as_keep() {
    let env = env();
    let text = theme_toml(&with_id("old-pack"), 1, |t| {
        let look = t.get_mut("look").unwrap().as_table_mut().unwrap();
        assert!(
            look.remove("cursor").is_some(),
            "the preset has a cursor to remove"
        );
    });
    let p = write_pack(&env, "old.veneer", &[("theme.toml", text.as_bytes())]);
    import_pack(&env.store, &p).unwrap();
    let back = list_imported(&env.store).pop().unwrap();
    assert_eq!(back.look.cursor, CursorSpec::Keep);
}

#[test]
fn a_pack_without_a_windows_field_imports_as_untouched_windows() {
    let env = env();
    let text = theme_toml(&with_id("old-windows"), 1, |t| {
        assert!(
            t.remove("windows").is_some(),
            "the preset has window styling to remove"
        );
    });
    let p = write_pack(&env, "old.veneer", &[("theme.toml", text.as_bytes())]);
    import_pack(&env.store, &p).unwrap();
    let back = list_imported(&env.store).pop().unwrap();
    assert!(back.windows.is_default());
}

#[test]
fn window_style_travels_in_a_pack() {
    let env = env();
    let mut original = with_id("styled");
    original.windows = WindowStyle {
        corners: CornerStyle::Small,
        border: BorderStyle::Color(Rgb(0x12, 0x34, 0x56)),
        caption: CaptionStyle::Accent,
        backdrop: Backdrop::Tabbed,
        dark_title: true,
    };
    let out = env.root.join("styled.veneer");
    export_pack(&original, &PackMeta::new("x"), &out).unwrap();
    let mut zip = zip::ZipArchive::new(fs::File::open(&out).unwrap()).unwrap();
    let mut text = String::new();
    std::io::Read::read_to_string(&mut zip.by_name("theme.toml").unwrap(), &mut text).unwrap();
    assert!(
        text.contains("#123456") && text.contains("tabbed"),
        "{text}"
    );
    import_pack(&env.store, &out).unwrap();
    let back = list_imported(&env.store).pop().unwrap();
    assert_eq!(back.windows, original.windows);
}

#[test]
fn round_trip_of_every_builtin() {
    let env = env();
    for (i, p) in builtin().into_iter().enumerate() {
        let out = env.root.join(format!("b{i}.veneer"));
        export_pack(&p, &PackMeta::new("x"), &out).unwrap();
        let done = import_pack(&env.store, &out).unwrap();
        // The ids belong to the built-ins, so the import is renamed; everything else is equal.
        assert_eq!(done.id, format!("{}-2", p.id));
        let back = list_imported(&env.store)
            .into_iter()
            .find(|x| x.id == done.id)
            .unwrap();
        assert_eq!(back, Preset { id: done.id, ..p });
    }
}

#[test]
fn own_wallpaper_travels_inside_the_pack() {
    let env = env();
    let image = env.root.join("mine.png");
    fs::write(&image, png(64, 36)).unwrap();
    let out = env.root.join("w.veneer");
    let warnings = export_pack(&file_wallpaper(&image), &PackMeta::new("x"), &out).unwrap();
    assert!(warnings.is_empty());
    fs::remove_file(&image).unwrap();

    let done = import_pack(&env.store, &out).unwrap();
    assert_eq!(
        stored_files(&env, &done.id),
        ["theme.toml", "wallpaper.png"]
    );
    let p = &list_imported(&env.store)[0];
    let WallpaperSpec::File { path } = &p.look.wallpaper else {
        panic!("expected a file wallpaper");
    };
    assert!(Path::new(path).is_absolute() && Path::new(path).starts_with(env.store.themes_dir()));
    assert_eq!(fs::read(path).unwrap(), png(64, 36));
}

#[test]
fn export_without_a_usable_image_keeps_the_preset_and_warns() {
    let env = env();
    let out = env.root.join("w.veneer");
    let p = file_wallpaper(&env.root.join("gone.png"));
    let warnings = export_pack(&p, &PackMeta::new("x"), &out).unwrap();
    assert!(matches!(warnings[..], [PackWarning::WallpaperDropped(_)]));
    let done = import_pack(&env.store, &out).unwrap();
    assert_eq!(done.name, "Orchard");
    assert!(matches!(
        list_imported(&env.store)[0].look.wallpaper,
        WallpaperSpec::Solid { .. }
    ));

    // Too big for a pack (33 MB of zeros is not an image either, but the size comes first).
    let big = env.root.join("big.png");
    fs::write(&big, vec![0u8; 33 * 1024 * 1024]).unwrap();
    let warnings = export_pack(&file_wallpaper(&big), &PackMeta::new("x"), &out).unwrap();
    assert!(matches!(warnings[..], [PackWarning::WallpaperDropped(_)]));
}

#[test]
fn a_zip_bomb_is_stopped_by_the_bytes_that_really_come_out() {
    let env = env();
    // Honest sizes: 34 MB of zeros squeezes to a few dozen KB.
    let theme = theme_toml(&file_wallpaper(Path::new("pack:wallpaper.png")), 1, |_| {});
    let zeros = vec![0u8; 34 * 1024 * 1024];
    let path = write_pack(
        &env,
        "bomb.veneer",
        &[("theme.toml", theme.as_bytes()), ("wallpaper.png", &zeros)],
    );
    assert!(fs::metadata(&path).unwrap().len() < 1024 * 1024);
    assert!(matches!(
        import_pack(&env.store, &path),
        Err(PackError::EntryTooLarge { .. })
    ));

    // The same archive with the sizes in its headers rewritten to 1 KB.
    let mut bytes = fs::read(&path).unwrap();
    patch_declared_size(&mut bytes, b"wallpaper.png", 1024);
    let lying = env.root.join("lying.veneer");
    fs::write(&lying, bytes).unwrap();
    assert!(import_pack(&env.store, &lying).is_err());
    assert!(list_imported(&env.store).is_empty());

    // An oversized theme.toml (padding that compresses to nothing).
    let mut fat = theme_toml(&orchard(), 1, |_| {});
    fat.push_str(&format!("\n# {}\n", " ".repeat(200_000)));
    let path = write_pack(&env, "fat.veneer", &[("theme.toml", fat.as_bytes())]);
    assert!(matches!(
        import_pack(&env.store, &path),
        Err(PackError::EntryTooLarge { .. })
    ));
}

/// Sets the declared uncompressed size of entry `name` in both its local and central headers.
fn patch_declared_size(bytes: &mut [u8], name: &[u8], size: u32) {
    for (sig, name_at, size_at, len_at) in [
        ([0x50, 0x4B, 0x03, 0x04], 30, 22, 26),
        ([0x50, 0x4B, 0x01, 0x02], 46, 24, 28),
    ] {
        let mut i = 0;
        while i + 50 < bytes.len() {
            if bytes[i..i + 4] == sig {
                let n = u16::from_le_bytes([bytes[i + len_at], bytes[i + len_at + 1]]) as usize;
                if bytes[i + name_at..].starts_with(name) && n == name.len() {
                    bytes[i + size_at..i + size_at + 4].copy_from_slice(&size.to_le_bytes());
                }
            }
            i += 1;
        }
    }
}

#[test]
fn hostile_entry_names_are_ignored_and_nothing_escapes() {
    let env = env();
    let theme = theme_toml(&orchard(), 1, |_| {});
    let evil: &[&str] = &[
        "../evil.txt",
        "..\\evil.txt",
        "/abs.txt",
        "C:\\abs.txt",
        "\\\\srv\\share\\x.png",
        "sub/wallpaper.png",
        "theme.toml.exe",
        "folder/",
        "Theme.toml",
    ];
    let mut entries: Vec<(&str, &[u8])> = vec![("theme.toml", theme.as_bytes())];
    entries.extend(evil.iter().take(7).map(|n| (*n, b"x".as_slice())));
    let path = write_pack(&env, "evil.veneer", &entries);
    let done = import_pack(&env.store, &path).unwrap();
    let skipped = done
        .warnings
        .iter()
        .filter(|w| matches!(w, PackWarning::SkippedEntry(_)))
        .count();
    assert_eq!(skipped, 7);
    // Only the chosen folder exists, with only our own file names, and nothing next to it.
    assert_eq!(stored_files(&env, &done.id), ["theme.toml"]);
    assert_eq!(fs::read_dir(env.store.themes_dir()).unwrap().count(), 1);
    assert!(!env.root.join("evil.txt").exists() && !env.store.dir.join("evil.txt").exists());
    assert!(!Path::new("/abs.txt").exists());
}

#[test]
fn entry_and_file_size_limits() {
    let env = env();
    let theme = theme_toml(&orchard(), 1, |_| {});
    let mut entries: Vec<(&str, &[u8])> = vec![("theme.toml", theme.as_bytes())];
    let names = ["a", "b", "c", "d", "e", "f", "g", "h"];
    entries.extend(names.iter().map(|n| (*n, b"x".as_slice())));
    let nine = write_pack(&env, "nine.veneer", &entries);
    assert!(matches!(
        import_pack(&env.store, &nine),
        Err(PackError::TooManyEntries)
    ));

    let huge = env.root.join("huge.veneer");
    fs::File::create(&huge)
        .unwrap()
        .set_len(packs::MAX_FILE_BYTES + 1)
        .unwrap();
    assert!(matches!(
        import_pack(&env.store, &huge),
        Err(PackError::FileTooLarge)
    ));

    let junk = env.root.join("junk.veneer");
    fs::write(&junk, b"definitely not a zip").unwrap();
    assert!(matches!(
        import_pack(&env.store, &junk),
        Err(PackError::NotAPack(_))
    ));
    let no_theme = write_pack(&env, "none.veneer", &[("wallpaper.png", &png(4, 4))]);
    assert!(matches!(
        import_pack(&env.store, &no_theme),
        Err(PackError::MissingTheme)
    ));
}

#[test]
fn wallpaper_paths_must_be_pack_names_that_exist() {
    let env = env();
    let img = png(8, 8);
    let try_path = |path: &str, with_image: bool| {
        let text = theme_toml(&orchard(), 1, |t| {
            let look = t["look"].as_table_mut().unwrap();
            let mut w = toml::Table::new();
            w.insert("kind".into(), "file".into());
            w.insert("path".into(), path.into());
            look.insert("wallpaper".into(), w.into());
        });
        let mut entries: Vec<(&str, &[u8])> = vec![("theme.toml", text.as_bytes())];
        if with_image {
            entries.push(("wallpaper.png", &img));
        }
        let p = write_pack(&env, "w.veneer", &entries);
        import_pack(&env.store, &p)
    };
    assert!(matches!(
        try_path("pack:wallpaper.jpg", true),
        Err(PackError::MissingImage(_))
    ));
    assert!(matches!(
        try_path("pack:wallpaper.png", false),
        Err(PackError::MissingImage(_))
    ));
    for bad in [
        "C:\\Windows\\Web\\img0.jpg",
        "\\\\host\\share\\a.png",
        "/etc/passwd",
        "wallpaper.png",
        "pack:../x.png",
        "pack:sub/wallpaper.png",
        "pack:wallpaper.bmp",
        "pack:",
        "PACK:wallpaper.png",
    ] {
        assert!(
            matches!(try_path(bad, true), Err(PackError::BadWallpaperPath(_))),
            "{bad}"
        );
    }
    assert!(try_path("pack:wallpaper.png", true).is_ok());
}

#[test]
fn newer_format_is_refused_with_its_own_error() {
    let env = env();
    let text = theme_toml(&orchard(), 2, |t| {
        t.insert("from_the_future".into(), 1.into());
    }) + "\n[extra]\nnew = true\n";
    let p = write_pack(&env, "f2.veneer", &[("theme.toml", text.as_bytes())]);
    assert!(matches!(
        import_pack(&env.store, &p),
        Err(PackError::FormatTooNew(2))
    ));
    let zero = theme_toml(&orchard(), 0, |_| {});
    let p = write_pack(&env, "f0.veneer", &[("theme.toml", zero.as_bytes())]);
    assert!(matches!(
        import_pack(&env.store, &p),
        Err(PackError::BadTheme(_))
    ));
    assert_eq!(FORMAT, 1);
}

#[test]
fn unknown_fields_are_ignored() {
    let env = env();
    let text = theme_toml(&orchard(), 1, |t| {
        t.insert("future_flag".into(), true.into());
    });
    let p = write_pack(&env, "u.veneer", &[("theme.toml", text.as_bytes())]);
    assert!(import_pack(&env.store, &p).is_ok());
}

#[test]
fn ids_are_normalised_and_made_unique() {
    let env = env();
    // A built-in id is taken: suffix.
    let done = import_pack(&env.store, &simple_pack(&env, &with_id("orchard"))).unwrap();
    assert_eq!(done.id, "orchard-2");
    assert!(done.warnings.contains(&PackWarning::IdChanged {
        from: "orchard".into(),
        to: "orchard-2".into()
    }));
    // The very same theme again replaces itself.
    let again = import_pack(&env.store, &simple_pack(&env, &with_id("orchard"))).unwrap();
    assert_eq!(again.id, "orchard-2");
    assert_eq!(list_imported(&env.store).len(), 1);
    // A different theme under the same id gets the next number.
    let mut other = with_id("orchard");
    other.tweaks.glow = 0.9;
    assert_eq!(
        import_pack(&env.store, &simple_pack(&env, &other))
            .unwrap()
            .id,
        "orchard-3"
    );
    assert_eq!(list_imported(&env.store).len(), 2);

    // Odd characters, case, and length.
    let done = import_pack(&env.store, &simple_pack(&env, &with_id("../Evil  Name!!"))).unwrap();
    assert_eq!(done.id, "evil-name");
    let long = "a".repeat(80);
    let done = import_pack(&env.store, &simple_pack(&env, &with_id(&long))).unwrap();
    assert_eq!(done.id.len(), 32);
    assert_eq!(packs::normalize_id("日本語"), "theme");
    assert_eq!(packs::normalize_id(""), "theme");
}

#[test]
fn windows_device_names_are_suffixed() {
    let env = env();
    for (raw, want) in [
        ("con", "con-2"),
        ("CON", "con-2"),
        ("Prn", "prn-2"),
        ("aux", "aux-2"),
        ("nul", "nul-2"),
        ("com1", "com1-2"),
        ("COM9", "com9-2"),
        ("lpt0", "lpt0-2"),
        ("com10", "com10"),
        ("console", "console"),
    ] {
        let done = import_pack(&env.store, &simple_pack(&env, &with_id(raw))).unwrap();
        assert_eq!(done.id, want, "{raw}");
        assert!(env.store.themes_dir().join(&done.id).is_dir());
    }
}

#[test]
fn damaged_and_oversized_images_are_rejected() {
    let env = env();
    let theme = theme_toml(&file_wallpaper(Path::new("pack:wallpaper.png")), 1, |_| {});
    let good = png(32, 32);
    let cases: Vec<Vec<u8>> = vec![
        good[..good.len() / 2].to_vec(),
        b"this is not an image".to_vec(),
        png(packs::MAX_IMAGE_SIDE + 1, 1),
    ];
    for (i, bad) in cases.iter().enumerate() {
        let p = write_pack(
            &env,
            "bad.veneer",
            &[("theme.toml", theme.as_bytes()), ("wallpaper.png", bad)],
        );
        assert!(
            matches!(import_pack(&env.store, &p), Err(PackError::BadImage(_))),
            "case {i}"
        );
    }
    assert!(list_imported(&env.store).is_empty());
    assert!(
        !env.store.themes_dir().exists()
            || fs::read_dir(env.store.themes_dir()).unwrap().count() == 0
    );

    // A real PNG just inside the limit is fine, and its extension follows its content.
    let p = write_pack(
        &env,
        "ok.veneer",
        &[
            ("theme.toml", theme.as_bytes()),
            ("wallpaper.png", &png(packs::MAX_IMAGE_SIDE, 1)),
        ],
    );
    assert!(import_pack(&env.store, &p).is_ok());
}

#[test]
fn unused_images_are_ignored_with_a_warning() {
    let env = env();
    let theme = theme_toml(&orchard(), 1, |_| {});
    let p = write_pack(
        &env,
        "u.veneer",
        &[
            ("theme.toml", theme.as_bytes()),
            ("wallpaper.png", &png(4, 4)),
        ],
    );
    let done = import_pack(&env.store, &p).unwrap();
    assert!(
        done.warnings
            .contains(&PackWarning::UnusedImage("wallpaper.png".into()))
    );
    assert_eq!(stored_files(&env, &done.id), ["theme.toml"]);
}

#[test]
fn bidi_and_invisible_characters_are_refused() {
    let env = env();
    for c in [
        '\u{061C}', '\u{180E}', '\u{200B}', '\u{200F}', '\u{202A}', '\u{202E}', '\u{2060}',
        '\u{2064}', '\u{2066}', '\u{206F}', '\u{FEFF}',
    ] {
        for field in ["name", "tagline"] {
            let text = theme_toml(&orchard(), 1, |t| {
                t.insert(field.into(), format!("ab{c}cd").into());
            });
            let p = write_pack(&env, "t.veneer", &[("theme.toml", text.as_bytes())]);
            assert!(
                matches!(import_pack(&env.store, &p), Err(PackError::BadField { .. })),
                "U+{:04X} in {field}",
                c as u32
            );
        }
    }
    // Ordinary non-ASCII text is still fine.
    let text = theme_toml(&orchard(), 1, |t| {
        t.insert("name".into(), "Vườn táo \u{1F34E}".into());
    });
    let p = write_pack(&env, "t.veneer", &[("theme.toml", text.as_bytes())]);
    assert!(import_pack(&env.store, &p).is_ok());
}

#[test]
fn texts_are_checked() {
    let env = env();
    let long_name = "n".repeat(41);
    type Edit = Box<dyn Fn(&mut toml::Table)>;
    let cases: Vec<(&str, Edit)> = vec![
        (
            "long name",
            Box::new(move |t| {
                t.insert("name".into(), long_name.clone().into());
            }),
        ),
        (
            "control in name",
            Box::new(|t| {
                t.insert("name".into(), "a\u{7}b".into());
            }),
        ),
        (
            "long tagline",
            Box::new(|t| {
                t.insert("tagline".into(), "t".repeat(121).into());
            }),
        ),
        (
            "newline in tagline",
            Box::new(|t| {
                t.insert("tagline".into(), "a\nb".into());
            }),
        ),
        (
            "empty name",
            Box::new(|t| {
                t.insert("name".into(), "  ".into());
            }),
        ),
    ];
    for (what, edit) in cases {
        let text = theme_toml(&orchard(), 1, edit);
        let p = write_pack(&env, "t.veneer", &[("theme.toml", text.as_bytes())]);
        assert!(
            matches!(import_pack(&env.store, &p), Err(PackError::BadField { .. })),
            "{what}"
        );
    }
    let mut text = theme_toml(&orchard(), 1, |_| {});
    text = text.replace(
        "author = \"Tester\"",
        &format!("author = \"{}\"", "a".repeat(61)),
    );
    let p = write_pack(&env, "t.veneer", &[("theme.toml", text.as_bytes())]);
    assert!(matches!(
        import_pack(&env.store, &p),
        Err(PackError::BadField {
            field: "author",
            ..
        })
    ));
}

#[test]
fn oversized_wallpaper_parameters_are_clamped() {
    let env = env();
    let colors = |n: usize| -> toml::Value {
        toml::Value::Array((0..n).map(|_| "#112233".into()).collect())
    };
    let wallpaper = |kind: &str, fill: &dyn Fn(&mut toml::Table)| {
        let mut w = toml::Table::new();
        w.insert("kind".into(), kind.into());
        fill(&mut w);
        w
    };
    let specs = [
        wallpaper("aurora", &|w| {
            w.insert("base_top".into(), "#000000".into());
            w.insert("base_bottom".into(), "#000000".into());
            w.insert("bands".into(), colors(2000));
            w.insert("seed".into(), 1.into());
        }),
        wallpaper("linear", &|w| {
            w.insert("stops".into(), colors(2000));
            w.insert("angle_deg".into(), f64::INFINITY.into());
        }),
        wallpaper("mesh", &|w| {
            w.insert("colors".into(), colors(2000));
            w.insert("seed".into(), 1.into());
        }),
        wallpaper("stripes", &|w| {
            w.insert("bg".into(), "#000000".into());
            w.insert("stripe".into(), "#FFFFFF".into());
            w.insert("angle_deg".into(), f64::NAN.into());
            w.insert("width".into(), 1e30.into());
            w.insert("gap".into(), (-5.0).into());
        }),
        wallpaper("solid", &|w| {
            w.insert("color".into(), "#000000".into());
            w.insert("grain".into(), 1e9.into());
        }),
    ];
    let mut seen = Vec::new();
    for (i, spec) in specs.into_iter().enumerate() {
        let text = theme_toml(&with_id(&format!("w{i}")), 1, |t| {
            t["look"]
                .as_table_mut()
                .unwrap()
                .insert("wallpaper".into(), spec.into());
        });
        let p = write_pack(&env, "c.veneer", &[("theme.toml", text.as_bytes())]);
        import_pack(&env.store, &p).unwrap();
        seen.extend(list_imported(&env.store));
    }
    let find = |id: &str| {
        seen.iter()
            .rev()
            .find(|p| p.id == id)
            .unwrap()
            .look
            .wallpaper
            .clone()
    };
    match find("w0") {
        WallpaperSpec::Aurora { bands, .. } => assert_eq!(bands.len(), WallpaperSpec::MAX_BANDS),
        other => panic!("{other:?}"),
    }
    match find("w1") {
        WallpaperSpec::Linear { stops, angle_deg } => {
            assert_eq!(stops.len(), WallpaperSpec::MAX_STOPS);
            assert!(angle_deg.is_finite());
        }
        other => panic!("{other:?}"),
    }
    match find("w2") {
        WallpaperSpec::Mesh { colors, .. } => {
            assert_eq!(colors.len(), WallpaperSpec::MAX_MESH_COLORS)
        }
        other => panic!("{other:?}"),
    }
    match find("w3") {
        WallpaperSpec::Stripes {
            angle_deg,
            width,
            gap,
            ..
        } => {
            assert!(angle_deg.is_finite());
            assert_eq!(width, WallpaperSpec::STRIPE_WIDTH_RANGE.1);
            assert_eq!(gap, WallpaperSpec::STRIPE_GAP_RANGE.0);
        }
        other => panic!("{other:?}"),
    }
    match find("w4") {
        WallpaperSpec::Solid { grain, .. } => assert_eq!(grain, 1.0),
        other => panic!("{other:?}"),
    }
}

#[test]
fn clamping_leaves_every_builtin_unchanged() {
    for p in builtin() {
        assert_eq!(p.look.wallpaper.clamped(), p.look.wallpaper, "{}", p.id);
    }
    let hostile = WallpaperSpec::Aurora {
        base_top: Rgb(0, 0, 0),
        base_bottom: Rgb(0, 0, 0),
        bands: vec![Rgb(1, 2, 3); 100_000],
        seed: 0,
    };
    // Rendering clamps too, so a huge spec still finishes quickly.
    let img = veneer_core::render(&hostile, 64, 36);
    assert_eq!((img.width(), img.height()), (64, 36));
}

#[test]
fn overrides_work_on_imported_presets_and_do_not_outlive_deletion() {
    let env = env();
    let id = import_pack(&env.store, &simple_pack(&env, &with_id("sunset")))
        .unwrap()
        .id;
    let base = list_imported(&env.store).remove(0);

    let mut edited = base.clone();
    edited.tweaks.corner_radius = 3.0;
    edited.look.accent = Rgb(1, 2, 3);
    let ov = PresetOverride::diff(&base, &edited);
    assert!(!ov.is_empty());
    let mut settings = Settings::default();
    settings.presets.insert(id.clone(), ov.clone());
    settings.selected = Some(id.clone());
    env.store.save_settings(&settings).unwrap();
    assert_eq!(ov.resolve(&base), edited);

    // Deleting the theme forgets the changes and the selection.
    delete_imported(&env.store, &id).unwrap();
    assert!(list_imported(&env.store).is_empty());
    let after = env.store.load_settings().unwrap();
    assert!(after.presets.is_empty() && after.selected.is_none());
    assert!(matches!(
        delete_imported(&env.store, &id),
        Err(PackError::NotImported(_))
    ));

    // Re-importing brings back the plain theme; new changes apply to it again.
    let again = import_pack(&env.store, &simple_pack(&env, &with_id("sunset")))
        .unwrap()
        .id;
    assert_eq!(again, id);
    let base = list_imported(&env.store).remove(0);
    assert_eq!(base.tweaks, orchard().tweaks);
    let resolved = ov.resolve(&base);
    assert_eq!(resolved.tweaks.corner_radius, 3.0);
    assert_eq!(resolved.look.accent, Rgb(1, 2, 3));
}

#[test]
fn delete_refuses_paths_and_unknown_ids() {
    let env = env();
    fs::create_dir_all(env.store.themes_dir()).unwrap();
    fs::create_dir_all(env.root.join("victim")).unwrap();
    for bad in ["../../victim", "..", ".", "", "a/b", "nope"] {
        assert!(
            matches!(
                delete_imported(&env.store, bad),
                Err(PackError::NotImported(_))
            ),
            "{bad:?}"
        );
    }
    assert!(env.root.join("victim").is_dir());
}

#[test]
fn a_broken_installed_theme_is_skipped() {
    let env = env();
    import_pack(&env.store, &simple_pack(&env, &with_id("good"))).unwrap();
    let bad = env.store.themes_dir().join("broken");
    fs::create_dir_all(&bad).unwrap();
    fs::write(bad.join("theme.toml"), "this is = not [valid").unwrap();
    fs::create_dir_all(env.store.themes_dir().join("empty")).unwrap();
    fs::create_dir_all(env.store.themes_dir().join(".tmp-left-over")).unwrap();
    let ids: Vec<String> = list_imported(&env.store)
        .into_iter()
        .map(|p| p.id)
        .collect();
    assert_eq!(ids, ["good"]);
}

#[test]
fn save_as_theme_installs_a_custom_image_and_suffixes_taken_ids() {
    let env = env();
    let img = env.root.join("mine.png");
    fs::write(&img, png(40, 30)).unwrap();
    let preset = file_wallpaper(&img);

    let first = packs::save_as_theme(&env.store, &preset, "My Look", "Ada").unwrap();
    assert_eq!(first.id, "my-look");
    assert_eq!(first.name, "My Look");
    assert_eq!(first.meta.author, "Ada");
    assert_eq!(
        stored_files(&env, "my-look"),
        ["theme.toml", "wallpaper.png"]
    );
    let listed = list_imported(&env.store);
    assert_eq!(listed.len(), 1);
    let WallpaperSpec::File { path } = &listed[0].look.wallpaper else {
        panic!("expected a file wallpaper");
    };
    assert!(Path::new(path).starts_with(env.store.themes_dir().join("my-look")));

    // Same name, other content: a new id, not a replacement.
    let mut other = preset.clone();
    other.look.accent = Rgb(1, 2, 3);
    let second = packs::save_as_theme(&env.store, &other, "My Look", "Ada").unwrap();
    assert_eq!(second.id, "my-look-2");
    assert_eq!(list_imported(&env.store).len(), 2);

    // No temp pack is left behind.
    let leftovers: Vec<_> = fs::read_dir(env.store.cache_dir())
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".veneer"))
        .collect();
    assert!(leftovers.is_empty());
}

#[test]
fn save_as_theme_keeps_generated_wallpapers_and_refuses_an_empty_name() {
    let env = env();
    let preset = orchard();
    let done = packs::save_as_theme(&env.store, &preset, "  Copy  ", "").unwrap();
    assert_eq!(done.name, "Copy");
    assert_eq!(stored_files(&env, "copy"), ["theme.toml"]);
    assert_eq!(
        list_imported(&env.store)[0].look.wallpaper,
        preset.look.wallpaper
    );
    assert!(matches!(
        packs::save_as_theme(&env.store, &preset, "   ", ""),
        Err(PackError::BadTheme(_))
    ));
}

#[test]
fn save_as_theme_drops_an_image_that_is_not_a_picture() {
    let env = env();
    let bad = env.root.join("bad.png");
    fs::write(&bad, b"not an image").unwrap();
    let done = packs::save_as_theme(&env.store, &file_wallpaper(&bad), "Broken", "").unwrap();
    assert!(
        done.warnings
            .iter()
            .any(|w| matches!(w, PackWarning::WallpaperDropped(_)))
    );
    assert!(matches!(
        list_imported(&env.store)[0].look.wallpaper,
        WallpaperSpec::Solid { .. }
    ));
}

#[test]
fn check_image_file_applies_the_pack_limits() {
    let env = env();
    let ok = env.root.join("a.png");
    fs::write(&ok, png(10, 10)).unwrap();
    assert_eq!(packs::check_image_file(&ok).unwrap(), "png");

    let text = env.root.join("b.png");
    fs::write(&text, b"hello").unwrap();
    assert!(matches!(
        packs::check_image_file(&text),
        Err(PackError::BadImage(_))
    ));

    let gif = env.root.join("c.gif");
    fs::write(&gif, b"GIF89a\x01\x00\x01\x00\x00\x00\x00;").unwrap();
    assert!(matches!(
        packs::check_image_file(&gif),
        Err(PackError::BadImage(_))
    ));
    assert!(matches!(
        packs::check_image_file(&env.root.join("missing.png")),
        Err(PackError::Io(_))
    ));
}
