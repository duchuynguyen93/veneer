//! Application state and actions. Rendering lives in `ui/`.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::slider::{SliderEvent, SliderState};
use gpui_kit::*;
use veneer_core::{
    ApplyItem, ApplyItemKind, ApplyOptions, ApplyReport, Backend, BackendWorker, BarEdge, BarSpec,
    CoreError, MockBackend, Outcome, Preset, PresetOverride, Reason, Settings, Store, presets,
};

use crate::i18n::{Lang, t};
use crate::theme;

pub const PREVIEW_SIZE: (u32, u32) = (960, 540);

pub type SharedBackend = Arc<BackendWorker>;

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

pub struct VeneerApp {
    pub presets: Vec<Preset>,
    pub settings: Settings,
    pub store: Store,
    pub backend: SharedBackend,
    pub selected: usize,
    pub previews: HashMap<String, Arc<Image>>,
    pub sliders: Vec<(Knob, Entity<SliderState>)>,
    _subs: Vec<Subscription>,
    pub has_snapshot: bool,
    /// Locale key of the in-progress label.
    pub busy: Option<&'static str>,
    /// Shows the check mark on Apply for a moment after success.
    pub applied_flash: bool,
    pub report: Option<Report>,
    report_epoch: u32,
    pub confirm_reset: bool,
    confirm_epoch: u32,
    /// The record of the original look is gone: the dialog asks what to do.
    pub snapshot_lost: bool,
    pub lang: Lang,
    pub tab: Tab,
    pub inspector_scroll: ScrollHandle,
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
    }
}

impl VeneerApp {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let store = std::env::var_os("VENEER_DATA_DIR")
            .map(std::path::PathBuf::from)
            .map(Store::new)
            .unwrap_or_else(Store::standard);
        let settings = store.load_settings().unwrap_or_else(|e| {
            log::warn!("settings unreadable, using defaults: {e}");
            Settings::default()
        });
        let presets = presets::builtin();
        let selected = settings
            .selected
            .as_ref()
            .and_then(|id| presets.iter().position(|p| &p.id == id))
            .unwrap_or(0);
        let backend: SharedBackend = Arc::new(BackendWorker::spawn(
            || Box::new(MockBackend::new()),
            store.clone(),
        ));
        let has_snapshot = store.original_snapshot().ok().flatten().is_some();
        let lang = settings
            .language
            .as_deref()
            .and_then(Lang::from_code)
            .unwrap_or_else(Lang::detect);

        let mut this = VeneerApp {
            presets,
            settings,
            store,
            backend,
            selected,
            previews: HashMap::new(),
            sliders: Vec::new(),
            _subs: Vec::new(),
            has_snapshot,
            busy: None,
            applied_flash: false,
            report: None,
            report_epoch: 0,
            confirm_reset: false,
            confirm_epoch: 0,
            snapshot_lost: false,
            lang,
            tab: Tab::Look,
            inspector_scroll: ScrollHandle::new(),
        };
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
        theme::apply(cx, initial.look.accent);
        this.generate_previews(cx);
        this.run_demo_script(window, cx);
        this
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
        if let Err(e) = self.store.save_settings(&self.settings) {
            log::warn!("cannot save settings: {e}");
        }
    }

    /// Wallpapers are rendered once, off the UI thread; tweaks never change them.
    fn generate_previews(&mut self, cx: &mut Context<Self>) {
        let jobs: Vec<(String, veneer_core::WallpaperSpec)> = self
            .presets
            .iter()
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

    pub fn select(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = ix;
        self.settings.selected = Some(self.presets[ix].id.clone());
        self.save_settings();
        self.sync_controls(window, cx);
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
        cx.notify();
    }

    pub fn reset_to_preset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.presets[self.selected].id.clone();
        self.settings.presets.remove(&id);
        self.save_settings();
        self.sync_controls(window, cx);
    }

    /// Runs `job` on the background executor against the shared backend and shows its report.
    fn run_job(
        &mut self,
        busy: &'static str,
        title_key: &'static str,
        title_name: Option<String>,
        cx: &mut Context<Self>,
        job: impl FnOnce(&mut dyn Backend, &Store) -> Result<ApplyReport, CoreError> + Send + 'static,
    ) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(busy);
        self.report = None;
        self.confirm_reset = false;
        let backend = self.backend.clone();
        let store = self.store.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = backend
                .call(move |b, s| job(b, s))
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
                    },
                    Err(e) => failure_report(title_key, title_name, e),
                };
                let clean = report.counts().2 == 0;
                this.report = Some(report);
                this.report_epoch += 1;
                let epoch = this.report_epoch;
                if clean {
                    this.flash_applied(cx);
                    // Reports without failures close themselves.
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(Duration::from_secs(8)).await;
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
        let preset = self.effective(self.selected);
        let name = preset.name.clone();
        let opts = self.apply_options();
        self.run_job(
            "ui.applying",
            "ui.report.applied",
            Some(name),
            cx,
            move |b, s| veneer_core::apply_preset(b, s, &preset, &opts),
        );
    }

    fn apply_options(&self) -> ApplyOptions {
        ApplyOptions {
            locked: self.settings.locked.clone(),
            replace_slideshow: self.settings.replace_slideshow,
        }
    }

    pub fn restore(&mut self, cx: &mut Context<Self>) {
        if !self.has_snapshot {
            return;
        }
        self.run_job("ui.restoring", "ui.report.restored", None, cx, |b, s| {
            Ok(
                veneer_core::restore_original(b, s)?.unwrap_or_else(|| ApplyReport {
                    items: vec![ApplyItem {
                        item: ApplyItemKind::Restore,
                        outcome: Outcome::Skipped(Reason::new(Reason::NOTHING_TO_RESTORE)),
                    }],
                    needs_explorer_restart: false,
                }),
            )
        });
    }

    pub fn reset_windows(&mut self, cx: &mut Context<Self>) {
        if !self.confirm_reset {
            self.confirm_reset = true;
            self.confirm_epoch += 1;
            let epoch = self.confirm_epoch;
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(4)).await;
                let _ = this.update(cx, |this, cx| {
                    if this.confirm_epoch == epoch && this.confirm_reset {
                        this.confirm_reset = false;
                        cx.notify();
                    }
                });
            })
            .detach();
            cx.notify();
            return;
        }
        self.run_job("ui.resetting", "ui.report.reset", None, cx, |b, s| {
            veneer_core::reset_to_windows_default(b, s)
        });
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

    /// Debug builds only: `VENEER_DEMO="select:5,tab:taskbar,edge:left,apply,lang:vi"` replays UI
    /// actions one per 1.5 s, so the window can be screenshotted in each state without GUI
    /// automation.
    fn run_demo_script(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(script) = std::env::var("VENEER_DEMO")
            .ok()
            .filter(|_| cfg!(debug_assertions))
        else {
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            for step in script.split(',') {
                cx.background_executor()
                    .timer(Duration::from_millis(1500))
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
                        "restore" => this.restore(cx),
                        "reset" => this.reset_windows(cx),
                        _ => {}
                    }
                });
            }
        })
        .detach();
    }
}
