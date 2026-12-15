#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

mod app;
mod assets;
mod cli;
mod crash;
mod i18n;
mod keys;
mod logging;
mod pack_text;
mod theme;
mod ui;

use gpui_kit::*;

const FONTS: [(&str, &[u8]); 1] = [("Inter", include_bytes!("../assets/fonts/Inter.ttf"))];

/// Registers the bundled fonts; a failure is logged and GPUI falls back to a system font.
fn load_fonts(cx: &mut App) {
    for (name, bytes) in FONTS {
        if let Err(e) = cx
            .text_system()
            .add_fonts(vec![std::borrow::Cow::Borrowed(bytes)])
        {
            log::warn!("cannot load font {name}: {e}");
        }
    }
}

fn main() {
    veneer_win::set_dpi_awareness();
    let args: Vec<String> = std::env::args().skip(1).collect();
    // A single `.veneer` argument (Explorer's "open with") opens the window and asks to import.
    if let [one] = args.as_slice()
        && one.to_ascii_lowercase().ends_with(".veneer")
    {
        let _ = app::LAUNCH_PACK.set(std::path::PathBuf::from(one));
    } else if !args.is_empty() {
        // The release exe is a GUI-subsystem program: borrow the parent's console to print.
        veneer_win::attach_parent_console();
        std::process::exit(cli::run(&args));
    }
    // One window per user: a second launch hands its `.veneer` argument over and quits. Only
    // the GUI path gets here, so CLI subcommands are never held back by a running window.
    let store = app::open_store();
    // The first instance has another working directory, so a relative path would point
    // nowhere (or somewhere else). `absolute` does not follow symlinks.
    let handoff = args.first().map(|a| {
        std::path::absolute(a)
            .unwrap_or_else(|_| std::path::PathBuf::from(a))
            .to_string_lossy()
            .into_owned()
    });
    let _instance = match veneer_win::single_instance::acquire(
        "Veneer.App",
        &store.cache_dir(),
        handoff.as_deref(),
    ) {
        veneer_win::single_instance::Instance::Running => return,
        veneer_win::single_instance::Instance::First(guard) => {
            if let Ok(mut slot) = app::HANDOFF.lock() {
                *slot = Some(guard.listen());
            }
            guard
        }
    };
    logging::init(&store);
    #[cfg(windows)]
    if let Ok(exe) = std::env::current_exe() {
        veneer_win::agent::ensure_running(&exe, &store);
    }
    crash::install(&store);

    gpui_kit::application()
        .with_assets(assets::Assets)
        .run(|cx| {
            gpui_kit::init(cx);
            load_fonts(cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();

            let bounds = Bounds::centered(None, size(px(1280.), px(820.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                // The title bar draws itself (see `ui::view`); traffic lights stay on macOS.
                titlebar: Some(TitlebarOptions {
                    title: Some("Veneer".into()),
                    appears_transparent: true,
                    traffic_light_position: Some(point(px(16.), px(14.))),
                }),
                window_min_size: Some(size(px(1100.), px(720.))),
                ..component::TitleBar::window_options()
            };
            let opened = gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| app::VeneerApp::new(window, cx))
            });
            if let Err(e) = opened {
                log::error!("cannot open window: {e}");
                cx.quit();
                return;
            }
            cx.activate(true);
        });
}
