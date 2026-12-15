use veneer_core::presets::builtin;
use veneer_core::{Rgb, WallpaperSpec, render};

const ORDER: [&str; 8] = [
    "orchard",
    "overclock",
    "liquid-glass",
    "zen",
    "retro-95",
    "neon-tokyo",
    "paper",
    "nordic",
];

#[test]
fn builtin_presets_parse_in_order_with_unique_ids() {
    let presets = builtin();
    let ids: Vec<&str> = presets.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, ORDER);
    for p in &presets {
        assert!(p.tweaks.in_range(), "{} tweaks out of range", p.id);
        assert!(!p.name.is_empty() && !p.tagline.is_empty());
    }
}

#[test]
fn rgb_serde_round_trip() {
    #[derive(serde::Serialize, serde::Deserialize, PartialEq, Debug)]
    struct W {
        c: Rgb,
    }
    let w = W {
        c: Rgb(0x0A, 0x84, 0xFF),
    };
    let json = serde_json::to_string(&w).unwrap();
    assert_eq!(json, r##"{"c":"#0A84FF"}"##);
    assert_eq!(serde_json::from_str::<W>(&json).unwrap(), w);
    for bad in ["0A84FF", "#0A84F", "#GG84FF", "#0A84FFAA", "red"] {
        let src = format!(r#"{{"c":"{bad}"}}"#);
        assert!(serde_json::from_str::<W>(&src).is_err(), "{bad}");
    }
}

#[test]
fn tweaks_clamp() {
    let t = veneer_core::Tweaks {
        corner_radius: 99.0,
        shadow: -1.0,
        blur: f32::NAN,
        opacity: 0.0,
        glow: 2.0,
    }
    .clamped();
    assert!(t.in_range());
    assert_eq!(t.corner_radius, 32.0);
    assert_eq!(t.opacity, 0.3);
}

#[test]
fn render_is_deterministic_and_not_flat() {
    for p in builtin() {
        let a = render(&p.look.wallpaper, 64, 36);
        let b = render(&p.look.wallpaper, 64, 36);
        assert_eq!(a.as_raw(), b.as_raw(), "{} not deterministic", p.id);
        let first = a.get_pixel(0, 0);
        let flat = a.pixels().all(|px| px == first);
        let solid_plain =
            matches!(p.look.wallpaper, WallpaperSpec::Solid { grain, .. } if grain == 0.0);
        assert_eq!(flat, solid_plain, "{} flatness", p.id);
    }
}

#[test]
fn render_size_independent_of_threads_and_missing_file_falls_back() {
    let spec = WallpaperSpec::File {
        path: "/definitely/not/here.jpg".into(),
    };
    let img = render(&spec, 40, 30);
    assert_eq!((img.width(), img.height()), (40, 30));
    assert!(img.pixels().any(|p| p != img.get_pixel(0, 0)));
    assert_eq!(render(&spec, 0, 10).width(), 0);
}

#[test]
fn windows_default_look() {
    let d = veneer_core::SystemLook::windows_default();
    assert_eq!(d.accent, Rgb(0, 0x78, 0xD4));
    assert!(matches!(d.wallpaper, WallpaperSpec::File { .. }));
}

#[test]
fn bar_spec_clamps_and_defaults() {
    use veneer_core::{BarAlign, BarEdge, BarSpec, ShellSpec};
    let wild = BarSpec {
        thickness: 500.0,
        length: 0.0,
        margin: -3.0,
        icon_size: f32::NAN,
        ..BarSpec::default()
    }
    .clamped();
    assert!(wild.in_range());
    assert_eq!(wild.thickness, 96.0);
    assert_eq!(wild.length, 0.2);
    assert_eq!(wild.margin, 0.0);
    assert_eq!(wild.icon_size, BarSpec::default().icon_size);

    let d = BarSpec::default();
    assert_eq!(
        (
            d.edge,
            d.thickness,
            d.length,
            d.floating,
            d.margin,
            d.align,
            d.icon_size,
            d.use_veneer_bar
        ),
        (
            BarEdge::Bottom,
            48.0,
            1.0,
            false,
            0.0,
            BarAlign::Center,
            24.0,
            false
        )
    );

    // `bar` omitted entirely, and a partially given `bar`, both fall back to defaults.
    let none: ShellSpec = toml::from_str("widgets = []").unwrap();
    assert_eq!(none.bar, d);
    let part: ShellSpec = toml::from_str("widgets = []\n[bar]\nedge = \"left\"").unwrap();
    assert_eq!(part.bar.edge, BarEdge::Left);
    assert_eq!(part.bar.thickness, 48.0);
    assert!(!ShellSpec::windows_default().bar.use_veneer_bar);
}

#[test]
fn preset_bars_in_range() {
    use veneer_core::BarEdge;
    let presets = builtin();
    assert!(presets.iter().all(|p| p.shell.bar.in_range()));
    let by = |id: &str| presets.iter().find(|p| p.id == id).unwrap().shell.bar;
    assert!(by("orchard").floating && by("orchard").use_veneer_bar);
    assert_eq!(by("orchard").thickness, 64.0);
    assert_eq!(by("neon-tokyo").edge, BarEdge::Top);
    assert_eq!(by("zen"), veneer_core::BarSpec::default());
}

#[test]
fn builtin_cursors_follow_the_design() {
    use veneer_core::{CursorSpec, CursorStyle};
    let want = [
        (
            "orchard",
            CursorStyle::Rounded,
            Rgb(0, 0, 0),
            Rgb(255, 255, 255),
        ),
        (
            "overclock",
            CursorStyle::Classic,
            Rgb(0, 0, 0),
            Rgb(0xFF, 0x2D, 0x55),
        ),
        (
            "liquid-glass",
            CursorStyle::Rounded,
            Rgb(255, 255, 255),
            Rgb(0x7F, 0xD3, 0xFF),
        ),
        (
            "zen",
            CursorStyle::Rounded,
            Rgb(0x3A, 0x3F, 0x3B),
            Rgb(255, 255, 255),
        ),
        (
            "retro-95",
            CursorStyle::Pixel,
            Rgb(255, 255, 255),
            Rgb(0, 0, 0),
        ),
        (
            "neon-tokyo",
            CursorStyle::Classic,
            Rgb(0x0B, 0x0B, 0x14),
            Rgb(0xFF, 0x00, 0xA0),
        ),
        (
            "paper",
            CursorStyle::Classic,
            Rgb(0x33, 0x33, 0x33),
            Rgb(255, 255, 255),
        ),
        (
            "nordic",
            CursorStyle::Rounded,
            Rgb(0x2E, 0x34, 0x40),
            Rgb(0x88, 0xC0, 0xD0),
        ),
    ];
    let presets = builtin();
    for (id, style, fill, outline) in want {
        let p = presets.iter().find(|p| p.id == id).unwrap();
        let CursorSpec::Generated {
            style: s,
            fill: f,
            outline: o,
            accent,
        } = &p.look.cursor
        else {
            panic!("{id} has no generated cursor");
        };
        assert_eq!((*s, *f, *o), (style, fill, outline), "{id}");
        assert_eq!(*accent, p.look.accent, "{id}");
    }
}

#[test]
fn a_look_without_a_cursor_field_keeps_the_cursors() {
    use veneer_core::{CursorSpec, SystemLook};
    let mut look = toml::Table::try_from(SystemLook::windows_default()).unwrap();
    assert!(look.remove("cursor").is_some());
    let old: SystemLook = look.try_into().unwrap();
    assert_eq!(old.cursor, CursorSpec::Keep);
    assert_eq!(
        SystemLook::windows_default().cursor,
        CursorSpec::WindowsDefault
    );
}

#[test]
fn a_cursor_edit_is_stored_as_an_override() {
    use veneer_core::{CursorSpec, PresetOverride};
    let base = builtin().remove(0);
    assert!(PresetOverride::diff(&base, &base).is_empty());
    let mut edited = base.clone();
    edited.look.cursor = CursorSpec::WindowsDefault;
    let ov = PresetOverride::diff(&base, &edited);
    assert_eq!(ov.cursor, Some(CursorSpec::WindowsDefault));
    assert_eq!(ov.resolve(&base), edited);
}

#[test]
fn a_wallpaper_edit_is_stored_as_an_override_and_old_overrides_still_load() {
    use veneer_core::PresetOverride;
    let base = builtin().remove(0);
    let mut edited = base.clone();
    edited.look.wallpaper = WallpaperSpec::File {
        path: "/home/me/mine.png".to_string(),
    };
    let ov = PresetOverride::diff(&base, &edited);
    assert_eq!(ov.wallpaper, Some(edited.look.wallpaper.clone()));
    assert_eq!(ov.resolve(&base), edited);
    // Back to the preset's own wallpaper: nothing left to store.
    assert!(PresetOverride::diff(&base, &base).wallpaper.is_none());
    // Settings written before the field existed still load.
    let old: PresetOverride = serde_json::from_str(r#"{"corner_radius":4.0}"#).unwrap();
    assert_eq!(old.wallpaper, None);
    let json = serde_json::to_string(&ov).unwrap();
    assert_eq!(serde_json::from_str::<PresetOverride>(&json).unwrap(), ov);
}

#[test]
fn builtin_window_styles_match_the_plan() {
    use veneer_core::{Backdrop, BorderStyle, CaptionStyle, CornerStyle, ThemeMode};
    let presets = builtin();
    let by = |id: &str| presets.iter().find(|p| p.id == id).unwrap();
    assert_eq!(by("orchard").windows.corners, CornerStyle::Round);
    assert_eq!(by("orchard").windows.border, BorderStyle::None);
    assert_eq!(by("orchard").windows.backdrop, Backdrop::Mica);
    assert_eq!(by("overclock").windows.border, BorderStyle::Accent);
    assert_eq!(by("liquid-glass").windows.backdrop, Backdrop::Acrylic);
    assert_eq!(by("zen").windows.border, BorderStyle::None);
    assert_eq!(by("retro-95").windows.corners, CornerStyle::Square);
    assert_eq!(
        by("retro-95").windows.caption,
        CaptionStyle::Color(Rgb(0x00, 0x00, 0x80))
    );
    assert_eq!(by("neon-tokyo").windows.border, BorderStyle::Accent);
    assert_eq!(by("paper").windows.corners, CornerStyle::Small);
    assert_eq!(
        by("nordic").windows.caption,
        CaptionStyle::Color(Rgb(0x2E, 0x34, 0x40))
    );
    for p in &presets {
        assert!(!p.windows.is_default(), "{}", p.id);
        assert_eq!(
            p.windows.dark_title,
            p.look.apps_mode == ThemeMode::Dark,
            "{}",
            p.id
        );
    }
}

#[test]
fn window_style_edits_are_stored_as_overrides_and_the_agent_file_round_trips() {
    use veneer_core::{
        Backdrop, BorderStyle, CornerStyle, PresetOverride, Store, WindowStyleConfig,
    };
    let base = builtin().into_iter().find(|p| p.id == "zen").unwrap();
    let mut edited = base.clone();
    edited.windows.corners = CornerStyle::Square;
    edited.windows.border = BorderStyle::Color(Rgb(1, 2, 3));
    edited.windows.backdrop = Backdrop::Tabbed;
    edited.windows.dark_title = true;
    let ov = PresetOverride::diff(&base, &edited);
    assert_eq!(ov.window_corners, Some(CornerStyle::Square));
    assert_eq!(ov.window_caption, None, "unchanged fields are not stored");
    assert_eq!(ov.resolve(&base), edited);
    let json = serde_json::to_string(&ov).unwrap();
    assert_eq!(serde_json::from_str::<PresetOverride>(&json).unwrap(), ov);

    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path());
    assert_eq!(store.load_window_style(), None);
    let cfg = WindowStyleConfig {
        enabled: true,
        style: edited.windows,
        accent: edited.look.accent,
        exclude: vec!["game.exe".into()],
    };
    store.save_window_style(&cfg).unwrap();
    assert_eq!(store.load_window_style(), Some(cfg));
}
