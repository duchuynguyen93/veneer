# M0 — Scaffold, core, giao diện chạy với MockBackend

Mục tiêu: workspace build sạch trên macOS, `veneer-core` có toàn bộ logic không phụ thuộc nền tảng kèm test,
`veneer-app` mở cửa sổ GPUI hiển thị 8 preset (ảnh xem trước sinh thật), chọn preset, tinh chỉnh, bấm Apply
gọi MockBackend và hiện báo cáo. CI macOS + Windows xanh. Chưa đụng registry thật (M1).

Tham khảo dự án anh em đã chạy được: `/Users/duchuynguyen93/Code/Personal/aurum` (cùng stack, đọc
`Cargo.toml`, `rust-toolchain.toml`, `.github/workflows/build.yml`, `crates/aurum-app/src/main.rs`,
`crates/aurum-app/build.rs`, `docs/plans/M0-scaffold.md` mục "Kết quả khảo sát API").

## Quyết định kỹ thuật (không đổi trong lúc implement)

- UI: `gpui-kit = "0.9"` (exact-pin `gpui-pre =0.3.11` qua gpui-kit), `gpui_kit::*` re-export gpui.
  Không dùng crate `gpui` gốc, không git dependency. Toolchain ghim `1.99.1` trong `rust-toolchain.toml`.
- Profile như Aurum (`dev opt-level 1`, deps opt 3, release lto thin + codegen-units 1 + strip).
- Workspace resolver 3, edition 2024, license MIT, authors `duchuynguyen93`. Ba crate:
  - `crates/veneer-core` (lib): không phụ thuộc UI, không phụ thuộc Windows.
  - `crates/veneer-win` (lib): M0 chỉ là crate rỗng có `lib.rs` với doc comment "Windows backend, M1".
  - `crates/veneer-app` (bin `veneer`): GPUI.
- Ngôn ngữ giao diện: tiếng Anh. Code + comment tiếng Anh.

## veneer-core

Deps: `serde` (derive), `toml`, `image` (default-features = false, features png), `thiserror`, `serde_json`.

### Model (`model.rs`)

```rust
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Rgb(pub u8, pub u8, pub u8);   // serde dạng chuỗi "#RRGGBB" (tự viết impl Serialize/Deserialize)

pub enum ThemeMode { Light, Dark }        // serde lowercase
pub enum TaskbarAlign { Left, Center }    // serde lowercase
pub enum SearchMode { Hidden, Icon, Box } // serde lowercase

pub struct SystemLook {
    pub apps_mode: ThemeMode,
    pub system_mode: ThemeMode,
    pub accent: Rgb,
    pub accent_on_taskbar: bool,   // Start + taskbar
    pub accent_on_title_bars: bool,
    pub transparency: bool,
    pub animations: bool,
    pub taskbar_align: TaskbarAlign,
    pub taskbar_autohide: bool,
    pub search: SearchMode,
    pub show_task_view: bool,
    pub show_widgets: bool,
    pub wallpaper: WallpaperSpec,
}

pub struct Tweaks {            // mọi f32 đã clamp qua Tweaks::clamped()
    pub corner_radius: f32,    // 0..=32 px
    pub shadow: f32,           // 0..=1
    pub blur: f32,             // 0..=1
    pub opacity: f32,          // 0.3..=1
    pub glow: f32,             // 0..=1
}

pub struct ShellSpec {         // M0 chỉ lưu + dùng cho ảnh xem trước, chưa có tác dụng thật
    pub dock: bool,
    pub top_bar: bool,
    pub widgets: Vec<WidgetKind>,   // Clock, Calendar, SystemStats, NowPlaying (serde kebab-case)
}

pub struct Preset { pub id: String, pub name: String, pub tagline: String,
                    pub look: SystemLook, pub tweaks: Tweaks, pub shell: ShellSpec }
```

Mọi struct derive `Clone, Debug, PartialEq, Serialize, Deserialize`; serde `rename_all = "snake_case"` cho field.

### Presets (`presets.rs` + `crates/veneer-core/presets/*.toml`)

8 file TOML nhúng bằng `include_str!`, hàm `pub fn builtin() -> Vec<Preset>` theo thứ tự:
orchard, overclock, liquid-glass, zen, retro-95, neon-tokyo, paper, nordic.
Giá trị lấy theo bảng trong `docs/plans/README.md`. Chỗ bảng không nói: Search mặc định `icon`,
Task view hiện, Widgets ẩn, animation bật, tự ẩn tắt, taskbar giữa, accent không lên title bar.
`opacity` mặc định 0.85, `glow` 0, `blur` 0.4, `shadow` 0.3 nếu bảng không nói.
Shell: orchard dock+top_bar+[clock]; overclock [system-stats, clock]; liquid-glass [clock, now-playing];
zen []; retro-95 [clock]; neon-tokyo top_bar+[system-stats, now-playing]; paper [calendar]; nordic [clock, calendar].

Wallpaper từng preset:
- orchard: Mesh soft xanh #5AA9FF / tím #A78BFA / cam đào #FDBA8C / hồng #F9A8D4
- overclock: Stripes bg #0A0A0C, stripe #FF2D55, góc 30°, rộng 6% chiều cao, mật độ thưa, cộng vignette
- liquid-glass: Mesh #0B132B / #1C7C8C / #7FD3FF / #6D28D9
- zen: Solid #E9E6DF grain 0.04
- retro-95: Solid #008080 grain 0
- neon-tokyo: Synthwave sky #0B0221→#2D0B59, sun #FF00A0→#FFB000, grid #00F0FF
- paper: Solid #F4F1EA grain 0.06
- nordic: Aurora base #2E3440→#3B4252, aurora #A3BE8C + #88C0D0

### Hình nền (`wallpaper.rs`)

```rust
pub enum WallpaperSpec {              // serde tag = "kind", kebab-case
    Solid { color: Rgb, grain: f32 },
    Linear { stops: Vec<Rgb>, angle_deg: f32 },
    Mesh { colors: Vec<Rgb>, seed: u64 },       // 3..=6 đốm màu Gaussian lớn trộn mềm trên nền màu đầu tiên
    Stripes { bg: Rgb, stripe: Rgb, angle_deg: f32, width: f32, gap: f32 },
    Synthwave { sky_top: Rgb, sky_bottom: Rgb, sun_top: Rgb, sun_bottom: Rgb, grid: Rgb },
    Aurora { base_top: Rgb, base_bottom: Rgb, bands: Vec<Rgb>, seed: u64 },
}
pub fn render(spec: &WallpaperSpec, width: u32, height: u32) -> image::RgbImage;
```
Yêu cầu: tất định (cùng spec + kích thước ⇒ cùng pixel; PRNG tự viết, ví dụ SplitMix64, không dùng `rand`),
có dither nhẹ chống banding cho gradient, chạy 3840x2160 dưới 2 giây ở `--release`
(dùng `std::thread::scope` chia theo dải hàng nếu cần). Kích thước tính theo tỉ lệ (không hard-code px)
để ảnh xem trước 320x180 trông giống bản 4K. Mặt trời Synthwave có các khe ngang ở nửa dưới, lưới phối cảnh
hội tụ về đường chân trời.

### Màu nhấn (`accent.rs`)

- `pub fn accent_palette(accent: Rgb) -> [Rgb; 8]`: 8 sắc từ sáng nhất đến tối nhất, phần tử [3] là accent
  gốc (giống cách Windows lưu `AccentPalette`). Làm trong không gian HSL: [0..3] tăng lightness, [4..7] giảm;
  phần tử [7] luôn là xám rất tối #000000-ish theo kiểu Windows (để nguyên quy ước: [7] = lightness 0.1).
- `pub fn to_abgr(c: Rgb, alpha: u8) -> u32` và `to_argb`. Test: `to_abgr(Rgb(0x0A,0x84,0xFF),0xFF) == 0xFFFF840A`.
- `pub fn palette_bytes(p: &[Rgb;8]) -> [u8;32]` RGBA, A = 0x00 (Windows lưu A = 0).

### Snapshot + Backend (`backend.rs`)

```rust
/// Trạng thái hệ thống đọc được. Option = không đọc được / không có giá trị (khi restore thì xoá value).
pub struct SystemState {
    pub apps_light: Option<u32>, pub system_light: Option<u32>,
    pub enable_transparency: Option<u32>, pub color_prevalence_taskbar: Option<u32>,
    pub color_prevalence_title_bars: Option<u32>,
    pub dwm_accent_color: Option<u32>, pub dwm_colorization_color: Option<u32>,
    pub accent_palette: Option<Vec<u8>>, pub accent_color_menu: Option<u32>, pub start_color_menu: Option<u32>,
    pub auto_colorization: Option<String>,
    pub taskbar_al: Option<u32>, pub show_task_view: Option<u32>, pub taskbar_da: Option<u32>,
    pub search_mode: Option<u32>, pub taskbar_autohide: Option<bool>,
    pub client_area_animation: Option<bool>, pub min_animate: Option<bool>,
    pub wallpaper_path: Option<String>,
}
pub struct Snapshot { pub created_unix: u64, pub state: SystemState,
                      pub wallpaper_backup: Option<String> }  // bản sao file hình nền gốc

pub struct ApplyItem { pub label: String, pub outcome: Outcome }  // Outcome: Ok | Skipped(String) | Failed(String)
pub struct ApplyReport { pub items: Vec<ApplyItem>, pub needs_explorer_restart: bool }

pub trait Backend: Send {
    fn name(&self) -> &'static str;
    fn read_state(&self) -> Result<SystemState, BackendError>;
    /// wallpaper_png: file PNG đã sinh sẵn ở đúng độ phân giải.
    fn apply(&mut self, look: &SystemLook, wallpaper_png: &std::path::Path) -> ApplyReport;
    fn restore(&mut self, snap: &Snapshot) -> ApplyReport;
    fn screen_size(&self) -> (u32, u32);
    fn restart_explorer(&mut self) -> Result<(), BackendError>;
}
```
`MockBackend`: giữ một `SystemState` trong bộ nhớ (khởi tạo giống máy Windows mặc định: sáng, nhấn #0078D4,
taskbar giữa...), `apply` ghi vào state đó và trả mỗi mục `Ok`, `restore` chép state về. screen_size (2560,1440).

### Lưu trữ (`store.rs`)

`Store { dir: PathBuf }` với `Store::default_dir()` = `dirs::config_dir()/veneer` (Windows: `%APPDATA%\veneer`).
- `original_snapshot()` / `save_original_snapshot_if_absent(&Snapshot)`: file `original-snapshot.json`.
  **Chỉ ghi lần đầu**; các lần Apply sau không ghi đè — để Restore luôn về trạng thái trước khi dùng Veneer.
  Restore thành công thì xoá file (lần Apply kế lại chụp mới).
- `settings.json`: preset đang chọn + Tweaks người dùng đã sửa theo từng preset id (`HashMap<String, Tweaks>`)
  + `SystemLook` override theo preset id.
- `wallpaper_path(preset_id)` = `dir/wallpapers/<id>.png`.
Ghi file theo kiểu ghi tạm rồi rename.

### Điều phối (`engine.rs`)

`pub fn apply_preset(backend: &mut dyn Backend, store: &Store, preset: &Preset) -> Result<ApplyReport, CoreError>`:
1. Nếu chưa có snapshot gốc: `read_state`, chép file hình nền hiện tại (nếu có và tồn tại) vào
   `dir/backup/wallpaper.<ext>`, lưu snapshot.
2. Sinh hình nền ở `backend.screen_size()`, lưu PNG.
3. `backend.apply`.
`pub fn restore_original(...) -> Result<Option<ApplyReport>, CoreError>`: không có snapshot ⇒ `Ok(None)`.

### Test bắt buộc (`cargo test -p veneer-core`)

- 8 preset parse được, id duy nhất, đúng thứ tự, mọi tweak trong khoảng.
- Rgb serde khứ hồi `"#0A84FF"`; chuỗi sai báo lỗi.
- `accent_palette`: [3] == accent, lightness đơn điệu giảm từ [0] tới [7].
- `to_abgr` / `palette_bytes` đúng byte.
- `render` mọi preset ở 64x36 tất định (2 lần ra giống nhau) và không phải ảnh một màu (trừ Solid grain 0).
- Engine với MockBackend + Store trong thư mục tạm: apply lần 1 tạo snapshot, apply lần 2 không đổi snapshot,
  restore đưa state mock về đúng ban đầu và xoá snapshot, restore khi không có snapshot ⇒ None.

## veneer-app

Deps: `veneer-core`, `veneer-win` (chưa dùng), `gpui-kit`, `log`, `env_logger`, `dirs`, `image`.
`build.rs` nhúng icon như Aurum là KHÔNG cần ở M0 (bỏ qua).

Cửa sổ 1180x760, tiêu đề "Veneer". Hướng thiết kế: nền tối trung tính #0E0F12, bề mặt #16181D, viền #262A31,
chữ chính #ECEEF2, chữ phụ #9AA1AD, màu nhấn của app lấy theo preset đang chọn. Font hệ thống mặc định.
Khai báo màu trong `crates/veneer-app/src/theme.rs`.

Bố cục:
- **Trái (lưới preset, cuộn được)**: thẻ 2 cột. Mỗi thẻ: ảnh xem trước 16:9 (hình nền sinh ở 384x216, nạp qua
  `ImageSource::Image(Arc<Image>)` từ bytes PNG; sinh trên background executor, cache theo spec + tweaks),
  vẽ đè lên ảnh một "taskbar giả" (dải dưới cao ~10%, nền theo sáng/tối + opacity + accent nếu
  accent_on_taskbar, bo góc theo corner_radius thu nhỏ theo tỉ lệ, căn icon trái/giữa = 5 ô vuông nhỏ),
  nếu `shell.dock` thì taskbar giả thành dock nổi bo tròn, nếu `top_bar` thì thêm dải mảnh ở trên;
  bên dưới ảnh: tên (đậm) + tagline (chữ phụ). Thẻ đang chọn có viền màu nhấn 2px.
- **Phải (panel 360px)**: tên preset, nút lớn **Apply** (màu nhấn), nút phụ **Restore original**
  (vô hiệu khi không có snapshot), rồi mục **Customize**:
  - Slider: Corner radius (0–32), Shadow, Blur, Opacity (30–100%), Glow.
  - Switch: Dark mode (đặt cả apps_mode + system_mode), Transparency, Animations, Accent on taskbar,
    Accent on title bars, Auto-hide taskbar, Show Task view, Show Widgets.
  - Chọn: Taskbar align (Left / Center), Search (Hidden / Icon / Box).
  - Màu nhấn: 10 ô màu sẵn + ô accent gốc của preset.
  - Dòng chú thích nhỏ: "Radius, shadow, blur and glow shape the dock, widgets and taskbar engine (coming in M2–M4)."
  - Nút "Reset to preset defaults".
  Mọi thay đổi cập nhật ảnh xem trước ngay và lưu vào settings.json.
- **Báo cáo**: sau Apply/Restore hiện danh sách mục với dấu ✓ / – / ✕ và lý do; nếu `needs_explorer_restart`
  thì có nút "Restart Explorer".

Chọn backend: `#[cfg(windows)]` vẫn dùng `MockBackend` ở M0 (M1 thay). Mọi gọi backend + sinh hình nền 4K chạy
trên background executor, UI hiện trạng thái "Applying…".

Dùng component gpui-kit có sẵn (Button, Slider, Switch, scrollable...) — đọc source gpui-kit 0.9 trong
`~/.cargo/registry/src/*/gpui-kit-0.9*/` để lấy đúng API; nếu thiếu component nào thì tự vẽ bằng div.

## CI (`.github/workflows/build.yml`)

Như Aurum: job macOS `cargo test --workspace` + `cargo build -p veneer-app`; job Windows `cargo test --workspace`
+ `cargo build -p veneer-app --release` + upload `target/release/veneer.exe` artifact 7 ngày.
`paths-ignore` cho `**.md`, `docs/**`.

## Repo

`.gitignore` (target/, .DS_Store, *.log), LICENSE MIT, README tiếng Anh ngắn (là gì, 8 preset, trạng thái M0,
cách build, ghi rõ Windows 11 only và mới qua CI). KHÔNG tạo repo GitHub, KHÔNG push — orchestrator làm.
Commit local được.

## Định nghĩa xong

- `cargo test --workspace` xanh trên macOS; `cargo clippy --workspace -- -D warnings` sạch.
- `cargo tree -i gpui-pre` ra đúng một phiên bản.
- `cargo run -p veneer-app` mở cửa sổ, 8 thẻ có ảnh xem trước thật. Chụp màn hình bằng `screencapture -x`
  vào `/private/tmp/claude-501/s/217124292004/scratchpad/` và tự xem: chữ hiện, ảnh hiện, thẻ không vỡ.
  Chụp thêm sau khi chọn preset khác và kéo một slider nếu điều khiển được (không được thì nói rõ).
- Ghi chú phát hiện API (component gpui-kit dùng được, cách nạp ảnh) vào mục "Kết quả" cuối file này.

## Kết quả (M0 đã implement)

Kiểm chứng: macOS, Rust 1.99.1, gpui-kit 0.9 / `gpui-pre` 0.3.12 (một phiên bản duy nhất). 32 test (5 i18n,
19 core lib, 8 core integration), `clippy --workspace --all-targets -D warnings` sạch. Windows chỉ qua CI.

### API gpui-kit / gpui đã dùng được
- Ảnh từ bytes: `Arc<gpui::Image>` (`Image::from_bytes(ImageFormat::Png, bytes)`) → `img(ImageSource::Image(arc))`.
  Ảnh KHÔNG theo clip bo góc của khung cha (`overflow_hidden` + `rounded`), phải `.rounded(px)` trên chính `img`.
- `Slider::new(&Entity<SliderState>)` + `SliderEvent::{Change,Release}`; `set_value(v, window, cx)` không phát sự kiện.
  Màu lấy từ `Theme.tokens.slider_bar / slider_thumb`; switch từ `tokens.switch / switch_thumb`; `Switch::color(c)`
  chỉ đổi màu khi bật. Token là `ThemeToken` (`.into()` từ `Hsla`).
- Nút Apply/footer/segmented tự vẽ bằng `div` (kiểm soát màu tốt hơn `Button`); `Spinner`, `Tooltip::new(..).build`,
  `TitleBar::new().h(px(44.))` dùng được. Cửa sổ: `TitleBar::window_options()` + `appears_transparent`.
- Icon Lucide: gpui-kit đã gói sẵn; 11 file cần dùng được chép vào `assets/icons/` kèm `LICENSE-LUCIDE.txt`.
- Inter.ttf (OFL) nhúng, nạp qua `cx.text_system().add_fonts`. Không dùng JetBrains Mono.
- GPUI không có backdrop blur / letter-spacing: `blur` được giả bằng lớp tint đậm hơn; overline chỉ viết hoa.
- Cuộn: `.id(..).overflow_y_scroll().track_scroll(&ScrollHandle)`.
- Chụp màn hình tự động: `screencapture -l <windowId>`; cửa sổ GPUI bị che thì ngừng vẽ nên phải đưa lên trước
  (`osascript ... frontmost`). Bản debug có `VENEER_DEMO="select:5,tab:taskbar,edge:left,lang:vi,apply"`.

### Định dạng snapshot (`original-snapshot.json`, schema_version 1)
```
{ schema_version, created_unix,
  settings: { <SettingKey snake_case>: {state: "absent"} | {state:"value", value:{type:"dword|str|binary|bool", value}}
                                      | {state:"unreadable", value:"<lý do>"} },
  wallpaper: null | Captured<{kind: picture{path, backup_copy} | solid_color{rgb} | slideshow | spotlight | unknown,
                              per_monitor: [[monitor_id, path]]}> }
```
Capture-on-first-write (`engine::capture_before_write`): trước mỗi apply, key nào chưa có trong snapshot thì đọc giá trị
hiện tại ghi vào; key đã có không bao giờ bị ghi đè; hình nền chụp (kèm copy file) lần đầu bị ghi. Restore: `absent`
→ xoá, `value` → ghi lại, `unreadable` → bỏ qua + báo Skipped (không bao giờ coi đọc lỗi là absent). Chỉ xoá snapshot nếu
không mục nào Failed. `Backend`: `read/read_wallpaper/write/restore_wallpaper/keys_for/apply/...`; `restore` có cài sẵn
mặc định theo `write`. Thêm key ở M1+ chỉ cần thêm variant `SettingKey` (+ `item_kind`).

### Khác
- `settings.json`: `version`, `language`, `selected`, `presets: {id: PresetOverride}` (mọi field `Option`, chỉ lưu phần
  khác preset gốc). File hỏng → đổi tên `settings.json.bak`, dùng mặc định.
- `ShellSpec` bỏ `dock`/`top_bar` (suy ra từ `bar`); Orchard = dock nổi, Neon Tokyo = thanh trên.
- Reset to Windows default: `SystemLook::windows_default()` + `ShellSpec::windows_default()` (bar mặc định, không Veneer Bar;
  M0 chưa áp shell thật). Hình nền thiếu file → Skipped.
- i18n: `locales/{en,vi}.toml`, fallback vi → en → key; ngôn ngữ mặc định theo `sys-locale`. Báo cáo của core dùng enum
  `ApplyItemKind` + `Reason{key, detail}`, UI dịch.
- Giao diện theo `docs/DESIGN.md` v2. Chưa làm: tự cuộn dải preset tới thẻ đang chọn khi mở app; track slider vẫn pha
  màu nhấn (token theme) thay vì surface-3 thuần; nút ─ □ × Windows dùng của `TitleBar` (chưa thấy trên Windows).
