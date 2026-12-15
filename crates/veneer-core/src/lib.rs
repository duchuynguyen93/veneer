//! Platform-independent core of Veneer: preset model, wallpaper generator, accent palette,
//! the `Backend` trait with a mock, snapshot storage and the apply/restore engine.

pub mod accent;
pub mod backend;
pub mod cursor;
pub mod engine;
pub mod error;
pub mod model;
pub mod packs;
pub mod palette;
pub mod presets;
pub mod schedule;
pub mod snapshot;
pub mod store;
pub mod wallpaper;
pub mod window_style;
pub mod worker;

pub use accent::{
    accent_palette, contrast_ratio, ensure_contrast, palette_bytes, relative_luminance, to_abgr,
    to_argb,
};
pub use backend::{
    ApplyItem, ApplyItemKind, ApplyReport, Backend, Capabilities, MockBackend, MockState,
    MonitorInfo, Outcome, Reason, WallpaperPlan, build_report, look_values,
};
pub use engine::{
    ApplyOptions, PlannedChange, apply_preset, apply_preset_force_new_snapshot,
    capture_before_write, plan_changes, reset_to_windows_default, restore_original,
    write_wallpaper,
};
pub use error::{BackendError, CoreError};
pub use model::{
    Backdrop, BarAlign, BarEdge, BarSpec, BorderStyle, CaptionStyle, CornerStyle, CursorSpec,
    CursorStyle, Preset, Rgb, SearchMode, ShellSpec, SystemLook, TaskbarAlign, ThemeMode, Tweaks,
    WidgetKind, WindowStyle,
};
pub use schedule::{LocalTime, Schedule, Slot};
pub use snapshot::{
    Captured, LockCategory, RestoreTarget, SettingKey, SettingValue, SlideshowOriginal, Snapshot,
    WallpaperKind, WallpaperOriginal,
};
pub use store::{AppliedRecord, PresetOverride, Settings, Store, report_took_effect};
pub use wallpaper::{WallpaperSpec, render};
pub use window_style::{DwmValues, WindowInfo, WindowStyleConfig};
pub use worker::BackendWorker;
