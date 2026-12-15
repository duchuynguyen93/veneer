//! Application state and actions. Rendering lives in `ui/`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::slider::{SliderEvent, SliderState};
use gpui_kit::*;
use veneer_core::packs::{self, PackError, PackMeta, PackWarning};
use veneer_core::{
    ApplyItem, ApplyItemKind, ApplyOptions, ApplyReport, Backend, BackendWorker, BarEdge, BarSpec,
    Capabilities, CoreError, CursorSpec, LockCategory, MockBackend, Outcome, PlannedChange, Preset,
    PresetOverride, Reason, Schedule, Settings, Slot, Store, ThemeMode, WallpaperSpec, palette,
    presets, report_took_effect,
};

use crate::i18n::{Lang, t, tf};
use crate::keys;
use crate::pack_text;
use crate::theme;

pub const PREVIEW_SIZE: (u32, u32) = (960, 540);

/// Cursor previews are drawn at twice their on-screen size so they stay sharp on HiDPI.
const CURSOR_PREVIEW_PX: u32 = 96;

pub type SharedBackend = Arc<BackendWorker>;

/// `VENEER_DATA_DIR` puts everything in one folder (tests, screenshots); otherwise the
/// per-user config and cache folders.
pub fn open_store() -> Store {
    match std::env::var_os("VENEER_DATA_DIR") {
        Some(dir) => Store::new(std::path::PathBuf::from(dir)),
        None => Store::standard(),
    }
}

/// A `.veneer` file given on the command line (`veneer theme.veneer`, also what a double click
/// in Explorer runs); the window asks about it once it is open.
pub static LAUNCH_PACK: OnceLock<PathBuf> = OnceLock::new();

/// What later launches of the app send to this instance (see `veneer_win::single_instance`):
/// a `.veneer` path, or empty text for "just bring the window forward". Taken by the window.
pub static HANDOFF: Mutex<Option<Receiver<String>>> = Mutex::new(None);

/// Built-in presets, then the imported themes.
pub fn all_presets(store: &Store) -> Vec<Preset> {
    let mut all = presets::builtin();
    all.extend(packs::list_imported(store));
    all
}

/// The Windows backend on Windows, the in-memory mock elsewhere or when `VENEER_MOCK=1`.
/// Call it on the thread that will use the backend.
pub fn make_backend(store: Store) -> Box<dyn Backend> {
    if std::env::var("VENEER_MOCK").is_ok_and(|v| v == "1") {
        return Box::new(MockBackend::new());
    }
    veneer_win::new_backend(store).unwrap_or_else(|| Box::new(MockBackend::new()))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Knob {
    Radius,
    Shadow,
    Blur,
    Opacity,
    Glow,
    Thickness,
    Length,
    IconSize,
    Margin,
}

pub const ALL_KNOBS: [Knob; 9] = [
    Knob::Radius,
    Knob::Shadow,
    Knob::Blur,
    Knob::Opacity,
    Knob::Glow,
    Knob::Thickness,
    Knob::Length,
    Knob::IconSize,
    Knob::Margin,
];

impl Knob {
    pub fn name_key(self) -> &'static str {
        match self {
            Knob::Radius => "knob.radius",
            Knob::Shadow => "knob.shadow",
            Knob::Blur => "knob.blur",
            Knob::Opacity => "knob.opacity",
            Knob::Glow => "knob.glow",
            Knob::Thickness => "knob.thickness",
            Knob::Length => "knob.length",
            Knob::IconSize => "knob.icon_size",
            Knob::Margin => "knob.margin",
        }
    }

    pub fn get(self, p: &Preset) -> f32 {
        match self {
            Knob::Radius => p.tweaks.corner_radius,
            Knob::Shadow => p.tweaks.shadow,
            Knob::Blur => p.tweaks.blur,
            Knob::Opacity => p.tweaks.opacity,
            Knob::Glow => p.tweaks.glow,
            Knob::Thickness => p.shell.bar.thickness,
            Knob::Length => p.shell.bar.length,
            Knob::IconSize => p.shell.bar.icon_size,
            Knob::Margin => p.shell.bar.margin,
        }
    }

    pub fn set(self, p: &mut Preset, v: f32) {
        match self {
            Knob::Radius => p.tweaks.corner_radius = v,
            Knob::Shadow => p.tweaks.shadow = v,
            Knob::Blur => p.tweaks.blur = v,
            Knob::Opacity => p.tweaks.opacity = v,
            Knob::Glow => p.tweaks.glow = v,
            Knob::Thickness => p.shell.bar.thickness = v,
            Knob::Length => p.shell.bar.length = v,
            Knob::IconSize => p.shell.bar.icon_size = v,
            Knob::Margin => p.shell.bar.margin = v,
        }
    }

    pub fn label(self, v: f32) -> String {
        match self {
            Knob::Radius | Knob::Thickness | Knob::IconSize | Knob::Margin => {
                format!("{} px", v.round() as i32)
            }
            _ => format!("{}%", (v * 100.0).round() as i32),
        }
    }

    fn state(self, value: f32) -> SliderState {
        let (min, max, step) = match self {
            Knob::Radius => (0.0, 32.0, 1.0),
            Knob::Opacity => (0.3, 1.0, 0.01),
            Knob::Thickness => (BarSpec::THICKNESS_RANGE.0, BarSpec::THICKNESS_RANGE.1, 1.0),
            Knob::Length => (BarSpec::LENGTH_RANGE.0, BarSpec::LENGTH_RANGE.1, 0.01),
            Knob::IconSize => (BarSpec::ICON_RANGE.0, BarSpec::ICON_RANGE.1, 1.0),
            Knob::Margin => (BarSpec::MARGIN_RANGE.0, BarSpec::MARGIN_RANGE.1, 1.0),
            _ => (0.0, 1.0, 0.01),
        };
        SliderState::new()
            .min(min)
            .max(max)
            .step(step)
            .default_value(value)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Look,
    Taskbar,
    System,
}

pub struct Report {
    /// Locale key of the heading; `name` fills its `{name}` placeholder.
    pub title_key: &'static str,
    pub title_name: Option<String>,
    pub items: Vec<ApplyItem>,
    pub needs_restart: bool,
    /// An apply that "Undo" (button and Ctrl+Z) can take back.
    pub undoable: bool,
}

/// What a confirmation dialog asks about.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Confirm {
    Restore,
    Reset,
}

impl Report {
    /// `(ok, skipped, failed)` counts.
    pub fn counts(&self) -> (usize, usize, usize) {
        let mut c = (0, 0, 0);
        for i in &self.items {
            match i.outcome {
                Outcome::Ok => c.0 += 1,
                Outcome::Skipped(_) => c.1 += 1,
                Outcome::Failed(_) => c.2 += 1,
            }
        }
        c
    }
}

/// A plain message box: title, lines of text, an OK button.
pub struct Message {
    pub title: String,
    pub lines: Vec<String>,
    /// A problem (red warning icon) rather than a note.
    pub error: bool,
}

/// A pack that was read and checked; the user is asked whether to import it.
pub struct PendingImport {
    pub path: PathBuf,
    pub name: String,
    pub author: String,
}

pub struct VeneerApp {
    /// Built-in presets, then (from `builtin_len`) the imported themes.
    pub presets: Vec<Preset>,
    pub builtin_len: usize,
    pub pending_import: Option<PendingImport>,
    /// Shown as a dialog while `Some` (import/export problems and notes).
    pub message: Option<Message>,
    /// The five preview cursors of a generated set, by look (see `cursor_images`).
    cursor_previews: HashMap<String, Vec<Arc<Image>>>,
    /// Index of the imported theme the delete dialog asks about.
    pub confirm_delete: Option<usize>,
    /// The author field of the export dialog; the dialog is open while this is `Some`.
    pub export_author: Option<Entity<InputState>>,
    pub settings: Settings,
    pub store: Store,
    pub backend: SharedBackend,
    pub selected: usize,
    pub previews: HashMap<String, Arc<Image>>,
    /// Previews of the pictures users chose as a wallpaper, by file path.
    custom_previews: HashMap<String, Arc<Image>>,
    /// The name field of "Save as new theme"; the dialog is open while this is `Some`.
    pub save_name: Option<Entity<InputState>>,
    pub sliders: Vec<(Knob, Entity<SliderState>)>,
    _subs: Vec<Subscription>,
    pub has_snapshot: bool,
    /// Locale key of the in-progress label.
    pub busy: Option<&'static str>,
    /// Shows the check mark on Apply for a moment after success.
    pub applied_flash: bool,
    pub report: Option<Report>,
    report_epoch: u32,
    /// Restore / Reset waiting for a "yes".
    pub confirm: Option<Confirm>,
    /// The record of the original look is gone: the dialog asks what to do.
    pub snapshot_lost: bool,
    /// What the backend reported at start-up; `None` until it answers.
    pub caps: Option<Capabilities>,
    /// Short confirmation ("Copied") shown at the bottom of the window.
    pub toast: Option<&'static str>,
    toast_epoch: u32,
    /// The latest report as plain English lines, for diagnostics.
    last_report: String,
    pub lang: Lang,
    pub tab: Tab,
    pub inspector_scroll: ScrollHandle,
    /// The horizontal preset strip; scrolled to the imported group after an import.
    pub strip_scroll: ScrollHandle,
    /// Focus of the root view, so the key bindings have a context to live in.
    pub focus: FocusHandle,
    /// `settings.json` as last seen on disk; a change means another process applied something.
    settings_mtime: Option<std::time::SystemTime>,
    /// What applying the selected preset would change; `None` while it is being worked out.
    pub planned: Option<Vec<PlannedChange>>,
    plan_epoch: u32,
    /// The "what will change" sheet is open.
    pub changes_open: bool,
    /// The one-page welcome is showing.
    pub welcome: bool,
    /// Text of `crash.txt` from the last run, while the dialog about it is open.
    pub crash: Option<String>,
    /// Folded cards of controls that do not do anything yet: Veneer Bar, dock and widgets.
    pub bar_soon_open: bool,
    pub dock_soon_open: bool,
    /// The two time fields of the schedule card and the field of the exclude card. They live
    /// in the inspector, so the window treats them like the dialogs' fields (`typing`).
    pub schedule_light_at: Entity<InputState>,
    pub schedule_dark_at: Entity<InputState>,
    pub exclude_input: Entity<InputState>,
    /// The preset list of this schedule slot is unfolded.
    pub schedule_pick: Option<Slot>,
}

/// Restore the original look; what was applied is forgotten once everything went back.
pub fn restore_job(b: &mut dyn Backend, s: &Store) -> Result<ApplyReport, CoreError> {
    let report = veneer_core::restore_original(b, s)?.unwrap_or_else(|| ApplyReport {
        items: vec![ApplyItem {
            item: ApplyItemKind::Restore,
            outcome: Outcome::Skipped(Reason::new(Reason::NOTHING_TO_RESTORE)),
        }],
        needs_explorer_restart: false,
    });
    if !report.has_failures()
        && let Err(e) = s.clear_applied()
    {
        log::warn!("cannot clear the applied preset: {e}");
    }
    Ok(report)
}

fn failure_report(title_key: &'static str, title_name: Option<String>, e: CoreError) -> Report {
    Report {
        title_key,
        title_name,
        items: vec![ApplyItem {
            item: ApplyItemKind::Operation,
            outcome: Outcome::Failed(Reason::error(e.to_string())),
        }],
        needs_restart: false,
        undoable: false,
    }
}

impl VeneerApp {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let store = open_store();
        let settings = store.load_settings().unwrap_or_else(|e| {
            log::warn!("settings unreadable, using defaults: {e}");
            Settings::default()
        });
        let builtin_len = presets::builtin().len();
        let presets = all_presets(&store);
        let selected = settings
            .selected
            .as_ref()
            .and_then(|id| presets.iter().position(|p| &p.id == id))
            .unwrap_or(0);
        let backend: SharedBackend = Arc::new(BackendWorker::spawn(
            {
                let store = store.clone();
                move || make_backend(store)
            },
            store.clone(),
        ));
        let has_snapshot = store.original_snapshot().ok().flatten().is_some();
        let welcome = !store.settings_exist() || !settings.welcomed;
        let crash = crate::crash::pending(&store);
        let settings_mtime = store.settings_mtime();
        let lang = settings
            .language
            .as_deref()
            .and_then(Lang::from_code)
            .unwrap_or_else(Lang::detect);

        let schedule_now = settings.schedule.clone().unwrap_or_default();
        let time_field = |text: String, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).default_value(text))
        };
        let schedule_light_at = time_field(schedule_now.light_at, window, cx);
        let schedule_dark_at = time_field(schedule_now.dark_at, window, cx);
        let exclude_hint = t(lang, "ui.exclude.hint").into_owned();
        let exclude_input = cx.new(|cx| InputState::new(window, cx).placeholder(exclude_hint));

        let mut this = VeneerApp {
            presets,
            builtin_len,
            pending_import: None,
            message: None,
            cursor_previews: HashMap::new(),
            confirm_delete: None,
            export_author: None,
            settings,
            store,
            backend,
            selected,
            previews: HashMap::new(),
            custom_previews: HashMap::new(),
            save_name: None,
            sliders: Vec::new(),
            _subs: Vec::new(),
            has_snapshot,
            busy: None,
            applied_flash: false,
            report: None,
            report_epoch: 0,
            confirm: None,
            snapshot_lost: false,
            caps: None,
            toast: None,
            toast_epoch: 0,
            last_report: String::new(),
            lang,
            tab: Tab::Look,
            inspector_scroll: ScrollHandle::new(),
            strip_scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
            settings_mtime,
            planned: None,
            plan_epoch: 0,
            changes_open: false,
            welcome,
            crash,
            bar_soon_open: false,
            dock_soon_open: false,
            schedule_light_at: schedule_light_at.clone(),
            schedule_dark_at: schedule_dark_at.clone(),
            exclude_input: exclude_input.clone(),
            schedule_pick: None,
        };
        keys::bind(cx);
        window.focus(&this.focus, cx);
        let initial = this.effective(selected);
        for knob in ALL_KNOBS {
            let state = cx.new(|_| knob.state(knob.get(&initial)));
            let sub = cx.subscribe(&state, move |this, _, ev: &SliderEvent, cx| match ev {
                SliderEvent::Change(v) => this.edit_preset(false, cx, |p| knob.set(p, v.end())),
                SliderEvent::Release(v) => this.edit_preset(true, cx, |p| knob.set(p, v.end())),
            });
            this._subs.push(sub);
            this.sliders.push((knob, state));
        }
        // A time is saved when the user leaves the field or presses Enter; a text that is not a
        // time goes back to the saved one.
        for (slot, input) in [
            (Slot::Light, schedule_light_at),
            (Slot::Dark, schedule_dark_at),
        ] {
            let sub = cx.subscribe_in(
                &input,
                window,
                move |this, _, ev: &InputEvent, window, cx| {
                    if matches!(ev, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                        this.commit_schedule_time(slot, window, cx);
                    }
                },
            );
            this._subs.push(sub);
        }
        let sub = cx.subscribe_in(
            &exclude_input,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.add_exclude(window, cx);
                }
            },
        );
        this._subs.push(sub);
        theme::apply(cx, initial.look.accent);
        this.generate_previews(cx);
        this.generate_custom_previews(cx);
        this.load_capabilities(cx);
        if let Some(path) = LAUNCH_PACK.get() {
            this.begin_import(path.clone(), cx);
        }
        this.watch_handoff(cx);
        this.watch_settings(cx);
        this.refresh_plan(cx);
        this.run_demo_script(window, cx);
        this
    }

    /// The preview images (Arrow, Hand, I-beam, Wait, Move) of a generated cursor set, drawn by
    /// the same code that writes the `.cur` files; empty for `Keep` and `WindowsDefault`.
    pub fn cursor_images(&mut self, spec: &CursorSpec) -> Vec<Arc<Image>> {
        use veneer_core::cursor::{CursorLook, CursorRole, frame_rgba};
        let Some(look) = CursorLook::from_spec(spec) else {
            return Vec::new();
        };
        self.cursor_previews
            .entry(look.hash8())
            .or_insert_with(|| {
                CursorRole::PREVIEW
                    .iter()
                    .filter_map(|&role| {
                        let px = frame_rgba(role, &look, CURSOR_PREVIEW_PX, 0);
                        let img =
                            image::RgbaImage::from_raw(CURSOR_PREVIEW_PX, CURSOR_PREVIEW_PX, px)?;
                        let mut png = Vec::new();
                        img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
                            .ok()?;
                        Some(Arc::new(Image::from_bytes(ImageFormat::Png, png)))
                    })
                    .collect()
            })
            .clone()
    }

    pub fn tr(&self, key: &str) -> String {
        t(self.lang, key).into_owned()
    }

    /// Translated tagline; the TOML text is the English fallback.
    pub fn tagline(&self, preset: &Preset) -> String {
        let key = format!("preset.{}.tagline", preset.id);
        if crate::i18n::has(self.lang, &key) {
            self.tr(&key)
        } else {
            preset.tagline.clone()
        }
    }

    pub fn set_lang(&mut self, lang: Lang, cx: &mut Context<Self>) {
        self.lang = lang;
        self.settings.language = Some(lang.code().to_string());
        self.save_settings();
        cx.notify();
    }

    pub fn set_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.tab = tab;
        cx.notify();
    }

    /// The preset with the user's saved overrides applied.
    pub fn effective(&self, ix: usize) -> Preset {
        let base = &self.presets[ix];
        match self.settings.presets.get(&base.id) {
            Some(ov) => ov.resolve(base),
            None => base.clone(),
        }
    }

    fn save_settings(&self) {
        // The exclude list belongs to `veneer exclude`, `applied`/`previous` to the jobs and the
        // CLI; keep what is on disk for all three.
        if let Err(e) = self.store.save_settings_keep_exclude(&self.settings) {
            log::warn!("cannot save settings: {e}");
        }
    }

    /// Takes `applied`, `previous` and the exclude list from disk (they are written by jobs and
    /// by the CLI, not by this window's settings saves).
    fn sync_applied(&mut self) {
        if let Ok(disk) = self.store.load_settings() {
            self.settings.applied = disk.applied;
            self.settings.previous = disk.previous;
            self.settings.window_exclude = disk.window_exclude;
        }
    }

    /// Re-reads `applied` when `settings.json` changed under us (a CLI or agent apply).
    fn watch_settings(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
                let alive = this.update(cx, |this, cx| {
                    let now = this.store.settings_mtime();
                    if now != this.settings_mtime {
                        this.settings_mtime = now;
                        let before = (
                            this.settings.applied.clone(),
                            this.settings.previous.clone(),
                            this.settings.window_exclude.clone(),
                        );
                        this.sync_applied();
                        if before
                            != (
                                this.settings.applied.clone(),
                                this.settings.previous.clone(),
                                this.settings.window_exclude.clone(),
                            )
                        {
                            this.has_snapshot = this.store.snapshot_exists();
                            this.refresh_plan(cx);
                            cx.notify();
                        }
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// The selected preset differs from what was last applied (or nothing was applied yet).
    pub fn applied_differs(&self) -> bool {
        let p = self.effective(self.selected);
        match &self.settings.applied {
            Some(a) => a.preset.look != p.look || a.preset.windows != p.windows,
            None => true,
        }
    }

    /// Whether the preset with this id is the one in use.
    pub fn is_applied(&self, id: &str) -> bool {
        self.settings
            .applied
            .as_ref()
            .is_some_and(|a| a.preset.id == id)
    }

    /// Whether the report sheet's "Undo" has something to go back to.
    pub fn can_undo(&self) -> bool {
        self.settings.previous.is_some() || self.has_snapshot
    }

    /// Works out, off the UI thread, what applying the selected preset would change. Waits a
    /// moment first so a dragged slider does not queue a job per pixel.
    pub fn refresh_plan(&mut self, cx: &mut Context<Self>) {
        self.plan_epoch += 1;
        let epoch = self.plan_epoch;
        self.planned = None;
        let preset = self.effective(self.selected);
        let settings = self.settings.clone();
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            let current = this.update(cx, |this, _| this.plan_epoch == epoch);
            if !matches!(current, Ok(true)) {
                return;
            }
            let Ok(items) = backend
                .call(move |b, s| veneer_core::plan_changes(b, s, &preset, &settings))
                .await
            else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if this.plan_epoch == epoch {
                    this.planned = Some(items);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub fn open_changes(&mut self, cx: &mut Context<Self>) {
        if self.planned.as_ref().is_some_and(|p| !p.is_empty()) {
            self.changes_open = true;
            cx.notify();
        }
    }

    /// Wallpapers are rendered once, off the UI thread; tweaks never change them.
    fn generate_previews(&mut self, cx: &mut Context<Self>) {
        let jobs: Vec<(String, veneer_core::WallpaperSpec)> = self
            .presets
            .iter()
            .filter(|p| !self.previews.contains_key(&p.id))
            .map(|p| (p.id.clone(), p.look.wallpaper.clone()))
            .collect();
        cx.spawn(async move |this, cx| {
            let rendered = cx
                .background_executor()
                .spawn(async move {
                    jobs.into_iter()
                        .map(|(id, spec)| {
                            let img = veneer_core::render(&spec, PREVIEW_SIZE.0, PREVIEW_SIZE.1);
                            let mut png = Vec::new();
                            let encoded = img.write_to(
                                &mut std::io::Cursor::new(&mut png),
                                image::ImageFormat::Png,
                            );
                            (id, encoded.ok().map(|_| png))
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                for (id, png) in rendered {
                    match png {
                        Some(bytes) => {
                            this.previews
                                .insert(id, Arc::new(Image::from_bytes(ImageFormat::Png, bytes)));
                        }
                        None => log::warn!("preview for {id} failed to encode"),
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The picture the stage shows for `p` (the effective preset): the user's own wallpaper if
    /// they chose one, else the preset's rendered wallpaper.
    pub fn preview_of(&self, p: &Preset) -> Option<Arc<Image>> {
        let own = self
            .settings
            .presets
            .get(&p.id)
            .and_then(|o| o.wallpaper.as_ref());
        if let Some(WallpaperSpec::File { path }) = own
            && let Some(img) = self.custom_previews.get(path)
        {
            return Some(img.clone());
        }
        self.previews.get(&p.id).cloned()
    }

    /// Previews for every wallpaper picture chosen so far that has none yet. The picture is
    /// cropped to 16:9 the way Windows "fill" shows it.
    fn generate_custom_previews(&mut self, cx: &mut Context<Self>) {
        let mut paths: Vec<String> = self
            .settings
            .presets
            .values()
            .filter_map(|o| match &o.wallpaper {
                Some(WallpaperSpec::File { path }) if !self.custom_previews.contains_key(path) => {
                    Some(path.clone())
                }
                _ => None,
            })
            .collect();
        paths.sort();
        paths.dedup();
        if paths.is_empty() {
            return;
        }
        cx.spawn(async move |this, cx| {
            let rendered = cx
                .background_executor()
                .spawn(async move {
                    paths
                        .into_iter()
                        .map(|path| {
                            let png = fill_preview(&path);
                            (path, png)
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                for (path, png) in rendered {
                    match png {
                        Some(bytes) => {
                            this.custom_previews
                                .insert(path, Arc::new(Image::from_bytes(ImageFormat::Png, bytes)));
                        }
                        None => log::warn!("preview of {path} failed"),
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ---- wallpaper ----------------------------------------------------------------------------

    /// "My picture": the native picker.
    pub fn choose_wallpaper(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(self.tr("wall.pick_prompt").into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update(cx, |this, cx| this.use_wallpaper_file(path, cx));
            }
        })
        .detach();
    }

    /// Checks the picture off the UI thread (PNG/JPEG, the limits packs use), then makes it the
    /// selected preset's wallpaper.
    pub fn use_wallpaper_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let p = path.clone();
            let checked = cx
                .background_executor()
                .spawn(async move { packs::check_image_file(&p) })
                .await;
            let _ = this.update(cx, |this, cx| match checked {
                Ok(_) => {
                    let spec = WallpaperSpec::File {
                        path: path.to_string_lossy().into_owned(),
                    };
                    this.settings.locked.remove(&LockCategory::Wallpaper);
                    this.edit_preset(true, cx, |p| p.look.wallpaper = spec);
                    this.generate_custom_previews(cx);
                }
                Err(e) => this.show_pack_error("wall.bad_image", &e, cx),
            });
        })
        .detach();
    }

    /// "Preset's": the wallpaper the preset generates, and Veneer may change it again.
    pub fn follow_preset_wallpaper(&mut self, cx: &mut Context<Self>) {
        let base = self.presets[self.selected].look.wallpaper.clone();
        self.settings.locked.remove(&LockCategory::Wallpaper);
        self.edit_preset(true, cx, |p| p.look.wallpaper = base);
    }

    /// "My picture" when one is already chosen: stop keeping the current wallpaper.
    pub fn use_own_wallpaper(&mut self, cx: &mut Context<Self>) {
        self.toggle_lock(LockCategory::Wallpaper, false, cx);
    }

    /// Sets the accent to the dominant colour of the wallpaper the preview shows.
    pub fn accent_from_wallpaper(&mut self, cx: &mut Context<Self>) {
        let p = self.effective(self.selected);
        let current = p.look.accent;
        let spec = p.look.wallpaper;
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_executor()
                .spawn(async move {
                    let img = match &spec {
                        WallpaperSpec::File { path } => image::open(path).ok()?.to_rgba8(),
                        generated => {
                            image::DynamicImage::ImageRgb8(veneer_core::render(generated, 256, 144))
                                .to_rgba8()
                        }
                    };
                    Some(palette::accent_from_image(&img, current))
                })
                .await;
            let _ = this.update(cx, |this, cx| match found {
                Some(c) if c != current => {
                    this.edit_preset(true, cx, |p| p.look.accent = c);
                    this.show_toast("wall.accent_toast", cx);
                }
                _ => this.show_toast("wall.no_accent_toast", cx),
            });
        })
        .detach();
    }

    /// "Save as new theme…": asks for a name first.
    pub fn open_save_as(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.effective(self.selected).name;
        let hint = self.tr("ui.save.name");
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(hint)
                .default_value(name)
        });
        input.update(cx, |i, cx| i.focus(window, cx));
        self.save_name = Some(input);
        cx.notify();
    }

    pub fn cancel_save_as(&mut self, cx: &mut Context<Self>) {
        self.save_name = None;
        cx.notify();
    }

    /// Builds a pack from the effective preset, installs it through the import path and selects
    /// the new theme. The preset it came from keeps the user's changes.
    pub fn confirm_save_as(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = &self.save_name else {
            return;
        };
        let name = input.read(cx).value().trim().to_string();
        if name.is_empty() {
            return;
        }
        self.save_name = None;
        let mut preset = self.effective(self.selected);
        // The tagline of a built-in preset is translated by id; the saved theme gets the text.
        preset.tagline = self.tagline(&preset);
        let author = self.settings.author.clone();
        let store = self.store.clone();
        cx.spawn_in(window, async move |this, cx| {
            let done = cx
                .background_executor()
                .spawn(async move { packs::save_as_theme(&store, &preset, &name, &author) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match done {
                Ok(done) => {
                    this.reload_imported(Some(&done.id));
                    this.generate_previews(cx);
                    let ix = this.selected;
                    this.select(ix, window, cx);
                    this.strip_scroll.scroll_to_item(1);
                    // A taken id getting a suffix is no news here; a dropped picture is.
                    let notes: Vec<_> = done
                        .warnings
                        .into_iter()
                        .filter(|w| !matches!(w, PackWarning::IdChanged { .. }))
                        .collect();
                    if !this.show_pack_notes(&notes, cx) {
                        this.show_toast("ui.save.toast", cx);
                    }
                }
                Err(e) => this.show_pack_error("ui.save.failed", &e, cx),
            });
        })
        .detach();
        cx.notify();
    }

    /// Whether preset `ix` is an imported theme (and so can be deleted).
    pub fn is_imported(&self, ix: usize) -> bool {
        ix >= self.builtin_len
    }

    pub fn select(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = ix;
        self.settings.selected = Some(self.presets[ix].id.clone());
        self.save_settings();
        self.sync_controls(window, cx);
        self.refresh_plan(cx);
    }

    /// Pushes the selected preset's values into the slider widgets and the theme accent.
    fn sync_controls(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let p = self.effective(self.selected);
        for (knob, state) in &self.sliders {
            let v = knob.get(&p);
            state.update(cx, |s, cx| s.set_value(v, window, cx));
        }
        theme::set_accent(cx, p.look.accent);
        cx.notify();
    }

    /// The one mutation point for user edits: applies `f` to the effective preset, then stores
    /// only what differs from the built-in preset. `persist` writes settings to disk (sliders
    /// pass false while dragging).
    pub fn edit_preset(
        &mut self,
        persist: bool,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Preset),
    ) {
        let base = &self.presets[self.selected];
        let id = base.id.clone();
        let mut p = self.effective(self.selected);
        f(&mut p);
        p.tweaks = p.tweaks.clamped();
        p.shell.bar = p.shell.bar.clamped();
        // Windows 11 keeps its own taskbar at the bottom: any other edge is the Veneer Bar.
        if p.shell.bar.edge != BarEdge::Bottom {
            p.shell.bar.use_veneer_bar = true;
        }
        theme::set_accent(cx, p.look.accent);
        let ov = PresetOverride::diff(base, &p);
        if ov.is_empty() {
            self.settings.presets.remove(&id);
        } else {
            self.settings.presets.insert(id, ov);
        }
        if persist {
            self.save_settings();
        }
        self.refresh_plan(cx);
        cx.notify();
    }

    pub fn reset_to_preset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.presets[self.selected].id.clone();
        self.settings.presets.remove(&id);
        self.save_settings();
        self.sync_controls(window, cx);
        self.refresh_plan(cx);
    }

    /// Runs `job` on the background executor against the shared backend and shows its report.
    fn run_job(
        &mut self,
        busy: &'static str,
        title_key: &'static str,
        title_name: Option<String>,
        undoable: bool,
        cx: &mut Context<Self>,
        job: impl FnOnce(&mut dyn Backend, &Store) -> Result<ApplyReport, CoreError> + Send + 'static,
    ) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(busy);
        self.report = None;
        self.confirm = None;
        let backend = self.backend.clone();
        let store = self.store.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = backend
                .call(move |b, s| {
                    // One engine run at a time across the window, the CLI and the agent. The
                    // guard lives on this (backend) thread, as a Windows mutex requires.
                    let _lock =
                        veneer_win::apply_lock::acquire(veneer_win::apply_lock::DEFAULT_WAIT)
                            .map_err(|e| CoreError::Io(std::io::Error::other(e.to_string())))?;
                    job(b, s)
                })
                .await
                .unwrap_or_else(|_| {
                    Err(CoreError::Io(std::io::Error::other(
                        "the backend thread stopped",
                    )))
                });
            let has_snapshot = store.original_snapshot().ok().flatten().is_some();
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                this.has_snapshot = has_snapshot;
                this.sync_applied();
                this.refresh_plan(cx);
                if matches!(result, Err(CoreError::SnapshotLost)) {
                    // Not a failure: ask the user what to do (see `ui::lost`).
                    this.snapshot_lost = true;
                    cx.notify();
                    return;
                }
                let report = match result {
                    Ok(r) => Report {
                        title_key,
                        title_name,
                        items: r.items,
                        needs_restart: r.needs_explorer_restart,
                        undoable,
                    },
                    Err(e) => failure_report(title_key, title_name, e),
                };
                let clean = report.counts().2 == 0;
                this.last_report = format!(
                    "{}\n{}",
                    tf(
                        Lang::En,
                        report.title_key,
                        &[("name", report.title_name.as_deref().unwrap_or(""))]
                    ),
                    crate::cli::report_lines(&ApplyReport {
                        items: report.items.clone(),
                        needs_explorer_restart: report.needs_restart,
                    })
                    .join("\n")
                );
                this.report = Some(report);
                this.report_epoch += 1;
                let epoch = this.report_epoch;
                if clean {
                    this.flash_applied(cx);
                    // Reports without failures close themselves; an apply stays longer so
                    // there is time to undo it.
                    let secs = if undoable { 12 } else { 8 };
                    cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .timer(Duration::from_secs(secs))
                            .await;
                        let _ = this.update(cx, |this, cx| {
                            if this.report_epoch == epoch {
                                this.report = None;
                                cx.notify();
                            }
                        });
                    })
                    .detach();
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ---- theme packs (.veneer) ------------------------------------------------------------

    /// A pack problem, in the user's language, in a plain message box.
    fn show_pack_error(&mut self, title_key: &str, e: &PackError, cx: &mut Context<Self>) {
        log::warn!("{title_key}: {e}");
        let text = pack_text::error_text(self.lang, e);
        self.show_message(self.tr(title_key), vec![text], true, cx);
    }

    pub fn show_message(
        &mut self,
        title: String,
        lines: Vec<String>,
        error: bool,
        cx: &mut Context<Self>,
    ) {
        self.message = Some(Message {
            title,
            lines,
            error,
        });
        cx.notify();
    }

    pub fn close_message(&mut self, cx: &mut Context<Self>) {
        self.message = None;
        cx.notify();
    }

    /// Notes about a finished import or export (files left out, a renamed theme), in a message
    /// box; `false` when there was nothing to say.
    fn show_pack_notes(&mut self, warnings: &[PackWarning], cx: &mut Context<Self>) -> bool {
        for w in warnings {
            log::info!("pack: {w}");
        }
        if warnings.is_empty() {
            return false;
        }
        let lines = warnings
            .iter()
            .map(|w| pack_text::warning_text(self.lang, w))
            .collect();
        self.show_message(self.tr("ui.pack.notes_title"), lines, false, cx);
        true
    }

    /// Bring the window forward and, if the second launch carried a `.veneer` file, ask about it.
    fn handle_handoff(&mut self, arg: &str, cx: &mut Context<Self>) {
        cx.activate(true);
        if arg.to_ascii_lowercase().ends_with(".veneer") {
            self.begin_import(PathBuf::from(arg), cx);
        }
    }

    /// Polls the channel a later launch of the app writes to.
    fn watch_handoff(&mut self, cx: &mut Context<Self>) {
        let Some(rx) = HANDOFF.lock().ok().and_then(|mut g| g.take()) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
                let mut args = Vec::new();
                while let Ok(a) = rx.try_recv() {
                    args.push(a);
                }
                if args.is_empty() {
                    continue;
                }
                let alive = this.update(cx, |this, cx| {
                    for a in &args {
                        this.handle_handoff(a, cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Re-reads the imported themes. The selection follows the theme by id.
    fn reload_imported(&mut self, keep: Option<&str>) {
        let selected_id = keep
            .map(str::to_string)
            .or_else(|| self.presets.get(self.selected).map(|p| p.id.clone()));
        self.presets.truncate(self.builtin_len);
        self.presets.extend(packs::list_imported(&self.store));
        self.selected = selected_id
            .and_then(|id| self.presets.iter().position(|p| p.id == id))
            .unwrap_or(0);
        self.previews
            .retain(|id, _| self.presets.iter().any(|p| &p.id == id));
    }

    /// "Import theme…": a file dialog, then the same question as for a double-clicked file.
    pub fn choose_import_file(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(self.tr("ui.pack.import_confirm").into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update(cx, |this, cx| this.begin_import(path, cx));
            }
        })
        .detach();
    }

    /// Reads and checks the pack off the UI thread, then asks "Import theme X by Y?".
    pub fn begin_import(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let p = path.clone();
            let summary = cx
                .background_executor()
                .spawn(async move { packs::inspect_pack(&p) })
                .await;
            let _ = this.update(cx, |this, cx| match summary {
                Ok(s) => {
                    this.pending_import = Some(PendingImport {
                        path,
                        name: s.name,
                        author: s.meta.author,
                    });
                    cx.notify();
                }
                Err(e) => this.show_pack_error("ui.report.import_failed", &e, cx),
            });
        })
        .detach();
    }

    pub fn cancel_import(&mut self, cx: &mut Context<Self>) {
        self.pending_import = None;
        cx.notify();
    }

    pub fn confirm_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.pending_import.take() {
            self.run_import(p.path, window, cx);
        }
    }

    /// Installs the pack, then selects the new theme.
    pub fn run_import(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.clone();
        cx.spawn_in(window, async move |this, cx| {
            let done = cx
                .background_executor()
                .spawn(async move { packs::import_pack(&store, &path) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match done {
                Ok(done) => {
                    this.reload_imported(Some(&done.id));
                    this.generate_previews(cx);
                    let ix = this.selected;
                    this.select(ix, window, cx);
                    // Child 1 of the strip is the imported group.
                    this.strip_scroll.scroll_to_item(1);
                    if !this.show_pack_notes(&done.warnings, cx) {
                        this.show_toast("ui.pack.imported_toast", cx);
                    }
                }
                Err(e) => this.show_pack_error("ui.report.import_failed", &e, cx),
            });
        })
        .detach();
        cx.notify();
    }

    pub fn ask_delete(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.is_imported(ix) && ix < self.presets.len() {
            self.confirm_delete = Some(ix);
            cx.notify();
        }
    }

    pub fn cancel_delete(&mut self, cx: &mut Context<Self>) {
        self.confirm_delete = None;
        cx.notify();
    }

    pub fn confirm_delete_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.confirm_delete.take() else {
            return;
        };
        let Some(id) = self.presets.get(ix).map(|p| p.id.clone()) else {
            return;
        };
        let was_selected = ix == self.selected;
        match packs::delete_imported(&self.store, &id) {
            Ok(()) => {
                // Settings were rewritten on disk: reload, then keep the old selection unless it
                // was the deleted theme.
                self.settings = self.store.load_settings().unwrap_or_default();
                let keep = (!was_selected).then(|| self.presets[self.selected].id.clone());
                self.reload_imported(keep.as_deref());
                let ix = self.selected;
                self.select(ix, window, cx);
            }
            Err(e) => self.show_pack_error("ui.report.import_failed", &e, cx),
        }
    }

    /// "Export theme…": asks for the author name first.
    pub fn open_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let author = self.settings.author.clone();
        let hint = self.tr("ui.pack.author");
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(hint)
                .default_value(author)
        });
        input.update(cx, |i, cx| i.focus(window, cx));
        self.export_author = Some(input);
        cx.notify();
    }

    pub fn cancel_export(&mut self, cx: &mut Context<Self>) {
        self.export_author = None;
        cx.notify();
    }

    /// Remembers the author, asks where to save, and writes the pack.
    pub fn confirm_export(&mut self, cx: &mut Context<Self>) {
        let Some(input) = self.export_author.take() else {
            return;
        };
        let author = input.read(cx).value().trim().to_string();
        self.settings.author = author.clone();
        self.save_settings();
        let preset = self.effective(self.selected);
        let dir = dirs::download_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_default();
        let rx = cx.prompt_for_new_path(&dir, Some(&format!("{}.veneer", preset.id)));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = rx.await else {
                return;
            };
            let done = cx
                .background_executor()
                .spawn(async move { packs::export_pack(&preset, &PackMeta::new(author), &path) })
                .await;
            let _ = this.update(cx, |this, cx| match done {
                Ok(warnings) => {
                    if !this.show_pack_notes(&warnings, cx) {
                        this.show_toast("ui.pack.exported_toast", cx);
                    }
                }
                Err(e) => this.show_pack_error("ui.report.export_failed", &e, cx),
            });
        })
        .detach();
    }

    fn flash_applied(&mut self, cx: &mut Context<Self>) {
        self.applied_flash = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1500))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.applied_flash = false;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn close_report(&mut self, cx: &mut Context<Self>) {
        self.report = None;
        self.report_epoch += 1;
        cx.notify();
    }

    pub fn apply(&mut self, cx: &mut Context<Self>) {
        self.apply_with(false, cx);
    }

    /// `force`: take the current look as the original although the record of it was lost.
    pub fn apply_with(&mut self, force: bool, cx: &mut Context<Self>) {
        if self.blocked_banner().is_some() {
            return;
        }
        self.snapshot_lost = false;
        let preset = self.effective(self.selected);
        let name = preset.name.clone();
        let opts = self.apply_options();
        self.run_job(
            "ui.applying",
            "ui.report.applied",
            Some(name),
            true,
            cx,
            move |b, s| {
                let report = if force {
                    veneer_core::apply_preset_force_new_snapshot(b, s, &preset, &opts)?
                } else {
                    veneer_core::apply_preset(b, s, &preset, &opts)?
                };
                if report_took_effect(&report)
                    && let Err(e) = s.record_applied(&preset)
                {
                    log::warn!("cannot record the applied preset: {e}");
                }
                Ok(report)
            },
        );
    }

    /// The reason Apply is locked, as a locale key.
    pub fn blocked_banner(&self) -> Option<&'static str> {
        let caps = self.caps.as_ref()?;
        if !caps.supported() {
            Some("ui.banner.unsupported")
        } else if caps.high_contrast {
            Some("ui.banner.contrast")
        } else {
            None
        }
    }

    pub fn is_protected(&self, keys: &[veneer_core::SettingKey]) -> bool {
        self.caps
            .as_ref()
            .is_some_and(|c| keys.iter().any(|k| c.protected.contains(k)))
    }

    fn load_capabilities(&mut self, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            if let Ok(caps) = backend.call(|b, _| b.capabilities()).await {
                let _ = this.update(cx, |this, cx| {
                    this.caps = Some(caps);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Unlock-able categories ("Keep mine").
    pub fn toggle_lock(&mut self, cat: LockCategory, on: bool, cx: &mut Context<Self>) {
        if on {
            self.settings.locked.insert(cat);
        } else {
            self.settings.locked.remove(&cat);
        }
        self.save_settings();
        self.refresh_plan(cx);
        cx.notify();
    }

    pub fn set_replace_slideshow(&mut self, on: bool, cx: &mut Context<Self>) {
        self.settings.replace_slideshow = on;
        self.save_settings();
        self.refresh_plan(cx);
        cx.notify();
    }

    // ---- light/dark schedule and the apps the agent leaves alone ----------------------------

    /// The schedule as shown: the saved one, or a fresh one (a light and a dark built-in preset).
    pub fn schedule(&self) -> Schedule {
        self.settings.schedule.clone().unwrap_or_else(|| {
            let pick = |mode| {
                self.presets
                    .iter()
                    .find(|p| p.look.apps_mode == mode)
                    .or(self.presets.first())
                    .map(|p| p.id.clone())
                    .unwrap_or_default()
            };
            Schedule {
                light: pick(ThemeMode::Light),
                dark: pick(ThemeMode::Dark),
                ..Schedule::default()
            }
        })
    }

    /// Saves the changed schedule and tells the agent (starts it, or lets it go).
    pub fn edit_schedule(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Schedule)) {
        let mut schedule = self.schedule();
        f(&mut schedule);
        self.settings.schedule = Some(schedule);
        self.save_settings();
        #[cfg(windows)]
        if let Ok(exe) = std::env::current_exe()
            && let Err(e) = veneer_win::agent::refresh_wanted(&exe, &self.store)
        {
            log::warn!("cannot update the agent for the schedule: {e}");
        }
        cx.notify();
    }

    pub fn set_schedule_preset(&mut self, slot: Slot, id: String, cx: &mut Context<Self>) {
        self.schedule_pick = None;
        self.edit_schedule(cx, |s| match slot {
            Slot::Light => s.light = id,
            Slot::Dark => s.dark = id,
        });
    }

    pub fn toggle_schedule_pick(&mut self, slot: Slot, cx: &mut Context<Self>) {
        self.schedule_pick = (self.schedule_pick != Some(slot)).then_some(slot);
        cx.notify();
    }

    /// A text field of the inspector has the keyboard: Enter, the arrows and 1/2/3 are for it.
    pub fn inspector_typing(&self, window: &Window, cx: &App) -> bool {
        [
            &self.schedule_light_at,
            &self.schedule_dark_at,
            &self.exclude_input,
        ]
        .into_iter()
        .any(|i| i.read(cx).focus_handle(cx).is_focused(window))
    }

    /// The text of a time field.
    pub fn schedule_time_text(&self, slot: Slot, cx: &App) -> String {
        match slot {
            Slot::Light => self.schedule_light_at.read(cx).value().to_string(),
            Slot::Dark => self.schedule_dark_at.read(cx).value().to_string(),
        }
    }

    /// Saves the field's time when it is valid; otherwise puts the saved time back.
    fn commit_schedule_time(&mut self, slot: Slot, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.schedule_time_text(slot, cx);
        let saved = self.schedule();
        let saved_text = match slot {
            Slot::Light => saved.light_at,
            Slot::Dark => saved.dark_at,
        };
        let input = match slot {
            Slot::Light => self.schedule_light_at.clone(),
            Slot::Dark => self.schedule_dark_at.clone(),
        };
        // The field always ends up showing the saved time, in its `HH:MM` form.
        let shown = match veneer_core::schedule::normalize_hhmm(&text) {
            Some(time) if time != saved_text => {
                self.edit_schedule(cx, |s| match slot {
                    Slot::Light => s.light_at = time.clone(),
                    Slot::Dark => s.dark_at = time.clone(),
                });
                time
            }
            Some(time) => time,
            None => saved_text,
        };
        if shown != text {
            input.update(cx, |i, cx| i.set_value(shown, window, cx));
        }
    }

    /// Writes the exclude list (a read-modify-write on the files, not `save_settings`, which
    /// keeps the list on disk) and has the agent read it again.
    fn edit_exclude(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Vec<String>)) {
        match self.store.update_window_exclude(f) {
            Ok(list) => {
                self.settings.window_exclude = list;
                self.settings_mtime = self.store.settings_mtime();
                #[cfg(windows)]
                veneer_win::agent::post_reload();
            }
            Err(e) => log::warn!("cannot save the exclude list: {e}"),
        }
        cx.notify();
    }

    /// "Add" of the exclude card: the field's text, as a file name like `veneer exclude add`.
    pub fn add_exclude(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = veneer_core::window_style::exe_key(&self.exclude_input.read(cx).value());
        if name.is_empty() {
            return;
        }
        self.exclude_input
            .update(cx, |i, cx| i.set_value("", window, cx));
        self.edit_exclude(cx, |list| {
            if !list.contains(&name) {
                list.push(name);
            }
        });
    }

    pub fn remove_exclude(&mut self, name: String, cx: &mut Context<Self>) {
        self.edit_exclude(cx, |list| list.retain(|e| *e != name));
    }

    pub fn dismiss_lost(&mut self, cx: &mut Context<Self>) {
        self.snapshot_lost = false;
        cx.notify();
    }

    /// "Reset to Windows default" from the lost-snapshot dialog (the dialog was the confirmation).
    pub fn reset_from_lost(&mut self, cx: &mut Context<Self>) {
        self.snapshot_lost = false;
        self.start_reset(cx);
    }

    fn show_toast(&mut self, key: &'static str, cx: &mut Context<Self>) {
        self.toast = Some(key);
        self.toast_epoch += 1;
        let epoch = self.toast_epoch;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1800))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.toast_epoch == epoch {
                    this.toast = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Puts app version, Windows build, what is applied, the agent and window-style state and
    /// the log tail on the clipboard. The author name and the saved tweaks are left out.
    pub fn copy_diagnostics(&mut self, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let store = self.store.clone();
        let last_report = self.last_report.clone();
        let applied = self.settings.applied.as_ref().map_or_else(
            || "none".to_string(),
            |a| format!("{} (at {})", a.preset.id, a.at),
        );
        let excludes = self.settings.window_exclude.len();
        let locked: Vec<String> = self
            .settings
            .locked
            .iter()
            .map(|c| format!("{c:?}"))
            .collect();
        cx.spawn(async move |this, cx| {
            let facts = backend
                .call(|b, _| (b.name(), b.capabilities(), b.monitors().len(), b.marker()))
                .await
                .ok();
            let mut out = format!("Veneer {}\n", env!("CARGO_PKG_VERSION"));
            match facts {
                Some((name, caps, monitors, marker)) => {
                    out += &format!(
                        "backend: {name}\nWindows build: {}.{} ({})\nhigh contrast: {}\nprotected keys: {:?}\nmonitors: {monitors}\nmarker: {marker}\n",
                        caps.build, caps.ubr, caps.display_version, caps.high_contrast, caps.protected
                    );
                }
                None => out += "backend: not answering\n",
            }
            #[cfg(windows)]
            let agent = veneer_win::agent::find_agent().is_some().to_string();
            #[cfg(not(windows))]
            let agent = "n/a".to_string();
            let style = match store.load_window_style() {
                Some(c) => format!("enabled: {}, {:?}", c.enabled, c.style),
                None => "none".to_string(),
            };
            out += &format!(
                "applied preset: {applied}\nagent running: {agent}\nwindow style config: {style}\nwindow excludes: {excludes}\nkeep mine: {locked:?}\nsnapshot exists: {}\n",
                store.snapshot_exists(),
            );
            if let Some(crash) = crate::crash::pending(&store) {
                out += &format!("\n-- last crash --\n{crash}\n");
            }
            out += &format!(
                "\n-- last report --\n{last_report}\n\n-- log (last 200 lines) --\n{}\n",
                crate::logging::tail(&store, 200),
            );
            let _ = this.update(cx, |this, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(out));
                this.show_toast("ui.copied", cx);
            });
        })
        .detach();
    }

    // ---- welcome, crash note, keyboard ------------------------------------------------------

    /// "Get started": the welcome is not shown again.
    pub fn finish_welcome(&mut self, cx: &mut Context<Self>) {
        self.welcome = false;
        self.settings.welcomed = true;
        self.save_settings();
        cx.notify();
    }

    /// "Close" on the crash note: forget it.
    pub fn close_crash(&mut self, cx: &mut Context<Self>) {
        crate::crash::clear(&self.store);
        self.crash = None;
        cx.notify();
    }

    /// Some dialog or sheet covers the window, so keys must not reach the stage.
    pub fn modal_open(&self) -> bool {
        self.confirm.is_some()
            || self.message.is_some()
            || self.export_author.is_some()
            || self.save_name.is_some()
            || self.pending_import.is_some()
            || self.confirm_delete.is_some()
            || self.changes_open
            || self.welcome
            || self.crash.is_some()
            || self.snapshot_lost
    }

    /// Escape: closes the topmost dialog, sheet or report.
    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        if self.confirm.is_some() {
            self.confirm = None;
        } else if self.message.is_some() {
            self.message = None;
        } else if self.export_author.is_some() {
            self.export_author = None;
        } else if self.save_name.is_some() {
            self.save_name = None;
        } else if self.pending_import.is_some() {
            self.pending_import = None;
        } else if self.confirm_delete.is_some() {
            self.confirm_delete = None;
        } else if self.changes_open {
            self.changes_open = false;
        } else if self.crash.is_some() {
            return self.close_crash(cx);
        } else if self.welcome {
            return self.finish_welcome(cx);
        } else if self.snapshot_lost {
            self.snapshot_lost = false;
        } else if self.report.is_some() {
            return self.close_report(cx);
        }
        cx.notify();
    }

    /// Enter.
    pub fn key_apply(&mut self, cx: &mut Context<Self>) {
        if !self.modal_open() {
            self.apply(cx);
        }
    }

    /// Up and down on the preset rail.
    pub fn key_step(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal_open() {
            return;
        }
        let next = self.selected.saturating_add_signed(delta);
        if next < self.presets.len() && next != self.selected {
            self.select(next, window, cx);
        }
    }

    /// Ctrl+Z: undo, while the report of an apply is still on screen.
    pub fn key_undo(&mut self, cx: &mut Context<Self>) {
        if !self.modal_open() && self.report.as_ref().is_some_and(|r| r.undoable) && self.can_undo()
        {
            self.undo(cx);
        }
    }

    pub fn key_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        if !self.modal_open() {
            self.set_tab(tab, cx);
        }
    }

    fn apply_options(&self) -> ApplyOptions {
        let mut settings = self.settings.clone();
        // Not owned by the GUI, so our copy may be stale (see `save_settings`).
        if let Ok(disk) = self.store.load_settings() {
            settings.window_exclude = disk.window_exclude;
        }
        crate::cli::options(&settings)
    }

    /// "Restore original" asks first.
    pub fn ask_restore(&mut self, cx: &mut Context<Self>) {
        if self.has_snapshot && self.busy.is_none() {
            self.confirm = Some(Confirm::Restore);
            cx.notify();
        }
    }

    /// "Windows default" asks first.
    pub fn ask_reset(&mut self, cx: &mut Context<Self>) {
        if self.busy.is_none() {
            self.confirm = Some(Confirm::Reset);
            cx.notify();
        }
    }

    pub fn cancel_confirm(&mut self, cx: &mut Context<Self>) {
        self.confirm = None;
        cx.notify();
    }

    pub fn confirm_now(&mut self, cx: &mut Context<Self>) {
        match self.confirm.take() {
            Some(Confirm::Restore) => self.start_restore(cx),
            Some(Confirm::Reset) => self.start_reset(cx),
            None => {}
        }
    }

    fn start_restore(&mut self, cx: &mut Context<Self>) {
        if !self.has_snapshot {
            return;
        }
        self.run_job(
            "ui.restoring",
            "ui.report.restored",
            None,
            false,
            cx,
            restore_job,
        );
    }

    fn start_reset(&mut self, cx: &mut Context<Self>) {
        self.run_job(
            "ui.resetting",
            "ui.report.reset",
            None,
            false,
            cx,
            |b, s| {
                let report = veneer_core::reset_to_windows_default(b, s)?;
                if !report.has_failures()
                    && let Err(e) = s.clear_applied()
                {
                    log::warn!("cannot clear the applied preset: {e}");
                }
                Ok(report)
            },
        );
    }

    /// Takes the last apply back: re-applies what was applied before it, or, when there was
    /// nothing before, restores the original look. Needs no confirmation: it is the undo.
    pub fn undo(&mut self, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        let opts = self.apply_options();
        match self.settings.previous.clone() {
            Some(prev) => {
                let name = prev.preset.name.clone();
                self.run_job(
                    "ui.undoing",
                    "ui.report.undone",
                    Some(name),
                    false,
                    cx,
                    move |b, s| {
                        let report = veneer_core::apply_preset(b, s, &prev.preset, &opts)?;
                        if report_took_effect(&report)
                            && let Err(e) = s.record_undone()
                        {
                            log::warn!("cannot record the undo: {e}");
                        }
                        Ok(report)
                    },
                );
            }
            None if self.has_snapshot => self.start_restore(cx),
            None => {}
        }
    }

    pub fn restart_explorer(&mut self, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = backend
                .call(|b, _| b.restart_explorer())
                .await
                .unwrap_or_else(|_| {
                    Err(veneer_core::BackendError::Explorer(
                        "backend thread stopped".into(),
                    ))
                });
            let _ = this.update(cx, |this, cx| {
                if let Some(r) = &mut this.report {
                    r.needs_restart = false;
                    r.items.push(ApplyItem {
                        item: ApplyItemKind::RestartExplorer,
                        outcome: match result {
                            Ok(()) => Outcome::Ok,
                            Err(e) => Outcome::Failed(Reason::error(e.to_string())),
                        },
                    });
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Debug builds only: `VENEER_DEMO="select:5,tab:taskbar,apply,lang:vi"` replays UI
    /// actions one per 1.5 s, so the window can be screenshotted in each state without GUI
    /// automation.
    fn run_demo_script(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(script) = std::env::var("VENEER_DEMO")
            .ok()
            .filter(|_| cfg!(debug_assertions))
        else {
            return;
        };
        // `VENEER_DEMO_MS` slows the steps down for slow screenshot scripts.
        let pace: u64 = std::env::var("VENEER_DEMO_MS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(1500);
        cx.spawn_in(window, async move |this, cx| {
            for step in script.split(',') {
                cx.background_executor()
                    .timer(Duration::from_millis(pace))
                    .await;
                let step = step.trim().to_string();
                let _ = this.update_in(cx, |this, window, cx| {
                    let (name, arg) = step.split_once(':').unwrap_or((step.as_str(), ""));
                    match name {
                        "select" => {
                            if let Ok(n) = arg.parse::<usize>()
                                && n < this.presets.len()
                            {
                                this.select(n, window, cx);
                            }
                        }
                        "tab" => {
                            let tab = match arg {
                                "taskbar" => Tab::Taskbar,
                                "system" => Tab::System,
                                _ => Tab::Look,
                            };
                            this.set_tab(tab, cx);
                        }
                        "edge" => {
                            let edge = match arg {
                                "top" => BarEdge::Top,
                                "left" => BarEdge::Left,
                                "right" => BarEdge::Right,
                                _ => BarEdge::Bottom,
                            };
                            this.edit_preset(true, cx, |p| p.shell.bar.edge = edge);
                        }
                        "lang" => {
                            if let Some(l) = Lang::from_code(arg) {
                                this.set_lang(l, cx);
                            }
                        }
                        "scroll" => {
                            if let Ok(v) = arg.parse::<f32>() {
                                this.inspector_scroll.set_offset(point(px(0.), px(-v)));
                                cx.notify();
                            }
                        }
                        "apply" => this.apply(cx),
                        "lost" => {
                            // Pretend the snapshot file vanished: marker set, no snapshot.
                            let backend = this.backend.clone();
                            cx.spawn(async move |this, cx| {
                                let _ = backend
                                    .call(|b, s| {
                                        let _ = b.set_marker(true);
                                        let _ = s.clear_original_snapshot();
                                    })
                                    .await;
                                let _ = this.update(cx, |this, cx| this.apply(cx));
                            })
                            .detach();
                        }
                        "caps" => {
                            let mut caps = this.caps.clone().unwrap_or_default();
                            caps.build = 26100;
                            match arg {
                                "old" => caps.build = 19045,
                                "hc" => caps.high_contrast = true,
                                "protected" => {
                                    caps.protected.insert(veneer_core::SettingKey::TaskbarDa);
                                }
                                _ => {}
                            }
                            this.caps = Some(caps);
                            cx.notify();
                        }
                        "lock" => {
                            let cat = match arg {
                                "cursors" => LockCategory::Cursors,
                                "wallpaper" => LockCategory::Wallpaper,
                                "colors" => LockCategory::Colors,
                                "taskbar" => LockCategory::Taskbar,
                                "windows" => LockCategory::Windows,
                                _ => LockCategory::Effects,
                            };
                            this.toggle_lock(cat, true, cx);
                        }
                        "import" => this.run_import(PathBuf::from(arg), window, cx),
                        "cursor" => {
                            let style = match arg {
                                "classic" => Some(veneer_core::CursorStyle::Classic),
                                "rounded" => Some(veneer_core::CursorStyle::Rounded),
                                "pixel" => Some(veneer_core::CursorStyle::Pixel),
                                _ => None,
                            };
                            this.edit_preset(true, cx, |p| {
                                p.look.cursor = match (style, arg) {
                                    (Some(style), _) => crate::ui::cursor_spec_for(&p.look, style),
                                    (None, "windows") => CursorSpec::WindowsDefault,
                                    _ => CursorSpec::Keep,
                                }
                            });
                        }
                        "pick" => {
                            let slot = if arg == "dark" { Slot::Dark } else { Slot::Light };
                            this.toggle_schedule_pick(slot, cx);
                        }
                        "pack-delete" => this.ask_delete(this.selected, cx),
                        "pack-export" => this.open_export(window, cx),
                        "wallpaper" => this.use_wallpaper_file(PathBuf::from(arg), cx),
                        "wallpaper-preset" => this.follow_preset_wallpaper(cx),
                        "accent-wallpaper" => this.accent_from_wallpaper(cx),
                        "save-as" => this.open_save_as(window, cx),
                        "save-name" => {
                            if let Some(input) = &this.save_name {
                                let arg = arg.to_string();
                                input.update(cx, |i, cx| i.set_value(arg, window, cx));
                            }
                        }
                        "save-go" => this.confirm_save_as(window, cx),
                        "diag" => this.copy_diagnostics(cx),
                        "restore" => this.ask_restore(cx),
                        "reset" => this.ask_reset(cx),
                        "confirm-restore" => {
                            this.confirm = Some(Confirm::Restore);
                            cx.notify();
                        }
                        "confirm-reset" => {
                            this.confirm = Some(Confirm::Reset);
                            cx.notify();
                        }
                        "yes" => this.confirm_now(cx),
                        "changes" => this.open_changes(cx),
                        "welcome" => {
                            this.welcome = true;
                            cx.notify();
                        }
                        "crash" => {
                            this.crash = Some(
                                "Veneer 0.1.0 panicked on thread \"main\"\nmessage: index out of bounds: the len is 3 but the index is 7\nlocation: crates/veneer-app/src/app.rs:123:9\n"
                                    .to_string(),
                            );
                            cx.notify();
                        }
                        "soon" => {
                            match arg {
                                "bar" => this.bar_soon_open = true,
                                _ => this.dock_soon_open = true,
                            }
                            cx.notify();
                        }
                        "shot" => {
                            // macOS only: capture this window to `$VENEER_SHOT_DIR/<arg>.png`.
                            cx.activate(true);
                            let b = window.bounds();
                            let region = format!(
                                "{},{},{},{}",
                                f32::from(b.origin.x) as i32,
                                f32::from(b.origin.y) as i32,
                                f32::from(b.size.width) as i32,
                                f32::from(b.size.height) as i32
                            );
                            let dir = std::env::var("VENEER_SHOT_DIR").unwrap_or_default();
                            let file = format!("{dir}/{arg}.png");
                            cx.spawn(async move |_, cx| {
                                cx.background_executor()
                                    .timer(Duration::from_millis(900))
                                    .await;
                                let _ = std::process::Command::new("screencapture")
                                    .args(["-x", "-R", &region, &file])
                                    .status();
                            })
                            .detach();
                        }
                        "undo" => this.undo(cx),
                        "close" => this.dismiss(cx),
                        // Key presses, through the same handlers the bindings call.
                        "key-enter" => this.key_apply(cx),
                        "key-down" => this.key_step(1, window, cx),
                        "key-up" => this.key_step(-1, window, cx),
                        "key-undo" => this.key_undo(cx),
                        "key-esc" => this.dismiss(cx),
                        _ => {}
                    }
                });
            }
        })
        .detach();
    }
}

/// A wallpaper picture as a 16:9 preview PNG: centre-cropped to the aspect ratio, then shrunk.
fn fill_preview(path: &str) -> Option<Vec<u8>> {
    let img = image::open(path).ok()?.to_rgb8();
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    let (tw, th) = PREVIEW_SIZE;
    // Largest crop with the preview's aspect ratio, centred.
    let (cw, ch) = if u64::from(w) * u64::from(th) > u64::from(h) * u64::from(tw) {
        ((u64::from(h) * u64::from(tw) / u64::from(th)) as u32, h)
    } else {
        (w, (u64::from(w) * u64::from(th) / u64::from(tw)) as u32)
    };
    let (cw, ch) = (cw.clamp(1, w), ch.clamp(1, h));
    let cropped = image::imageops::crop_imm(&img, (w - cw) / 2, (h - ch) / 2, cw, ch).to_image();
    let small = image::imageops::resize(&cropped, tw, th, image::imageops::FilterType::Triangle);
    let mut png = Vec::new();
    small
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .ok()?;
    Some(png)
}
