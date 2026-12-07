//! Platform-independent core of Veneer: preset model, wallpaper generator, accent palette,
//! the `Backend` trait with a mock, snapshot storage and the apply/restore engine.

pub mod accent;
pub mod backend;
pub mod engine;
pub mod error;
pub mod model;
pub mod presets;
pub mod snapshot;
pub mod store;
pub mod wallpaper;

pub use accent::{
    accent_palette, contrast_ratio, ensure_contrast, palette_bytes, relative_luminance, to_abgr,
    to_argb,
};
pub use backend::{
    ApplyItem, ApplyItemKind, ApplyReport, Backend, MockBackend, MockState, Outcome, Reason,
    look_values,
};
pub use engine::{
    apply_preset, capture_before_write, reset_to_windows_default, restore_original, write_wallpaper,
};
pub use error::{BackendError, CoreError};
pub use model::{
    BarAlign, BarEdge, BarSpec, Preset, Rgb, SearchMode, ShellSpec, SystemLook, TaskbarAlign,
    ThemeMode, Tweaks, WidgetKind,
};
pub use snapshot::{
    Captured, SettingKey, SettingValue, Snapshot, WallpaperKind, WallpaperOriginal,
};
pub use store::{PresetOverride, Settings, Store};
pub use wallpaper::{WallpaperSpec, render};
