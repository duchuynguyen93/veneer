# M1 — Backend Windows thật, veneer-probe, CLI

Mục tiêu: bấm Apply trên Windows 11 đổi máy thật (tầng 1), Restore / Windows default chạy thật, có công cụ
`veneer-probe` để user chạy trên PC chốt các điểm chưa chắc, có CLI và log. Kiểm chứng: CI `windows-latest`
(Windows Server, chỉ chứng minh đọc/ghi registry) + job `windows-11-arm` (Windows 11 client thật, không GUI tương tác).

Nhắc lại các quyết định trong `docs/plans/README.md` mục "Quyết định sau review". Plan này là bản cụ thể.
Làm theo thứ tự Phần 1 → 2 → 3 → 4. Mỗi phần xong phải `cargo test --workspace` + clippy sạch trên Mac.

Trên Mac kiểm biên dịch Windows bằng: `rustup target add x86_64-pc-windows-msvc` rồi
`cargo check -p veneer-core -p veneer-win -p veneer-probe --target x86_64-pc-windows-msvc`
(không check được veneer-app cho Windows trên Mac — để CI làm).

## Phần 1 — veneer-core

1. **Sửa giá trị ghi** (`backend.rs::look_values`):
   - `DwmColorizationColor` = `to_argb(accent, 0xC4)` (ARGB, không phải ABGR). `DwmAccentColor`,
     `AccentColorMenu`, `StartColorMenu` giữ ABGR. `StartColorMenu` lấy `palette[4]` thay `palette[1]`.
     Comment ghi rõ "phải kiểm bằng `veneer-probe diff`".
   - `SearchMode` thêm biến thể `IconLabel` (= 3), serde `icon-label`, có trong UI segmented (nhãn EN "Icon + label",
     VI "Biểu tượng + nhãn") và i18n.
   - `AutoColorization`: bỏ kiểu cố định. Thêm `SettingValue::Auto(u32)` nghĩa là "ghi số này theo đúng kiểu
     đang có của value (REG_SZ thì ghi chuỗi số, REG_DWORD thì ghi DWORD; không tồn tại thì DWORD)". Backend thật lo
     việc chọn kiểu; Mock coi như Dword.
   - `SettingKey::needs_explorer_restart` trả `false` cho mọi key (giữ hàm để probe `live` cho kết quả rồi chỉnh).
2. **Màn hình + hình nền theo từng màn**:
   ```rust
   pub struct MonitorInfo { pub id: String, pub width: u32, pub height: u32, pub primary: bool }
   pub enum WallpaperPlan { Keep(Reason), Same(PathBuf), PerMonitor(Vec<(String, PathBuf)>) }
   ```
   - Trait `Backend`: bỏ `screen_size`, thêm `fn monitors(&self) -> Vec<MonitorInfo>` (rỗng ⇒ engine dùng 2560x1440,
     `Same`). `apply(&mut self, look, wallpaper: &WallpaperPlan) -> ApplyReport`.
   - Engine: spec sinh ⇒ render một PNG cho mỗi kích thước khác nhau, `PerMonitor`. `File` tồn tại ⇒ `Same`,
     không tồn tại ⇒ `Keep(wallpaper_missing)`. Hình nền gốc đang là `Slideshow` hoặc `Spotlight` (đọc từ snapshot
     hoặc `read_wallpaper`) ⇒ `Keep(wallpaper_slideshow)` trừ khi người dùng bật cài đặt "Replace slideshow/Spotlight".
   - File PNG: `Store::cache_dir()` = `dirs::data_local_dir()/veneer` (Windows `%LOCALAPPDATA%\veneer`);
     tên `wallpapers/<preset-id>-<w>x<h>-<hash8>.png` (hash FNV-1a 64 của JSON spec + kích thước); ghi file tạm
     rồi rename; xoá file cũ cùng `<preset-id>-` không còn dùng. Có sẵn và đúng hash thì không render lại.
     Snapshot + settings + backup vẫn ở `config_dir` (Roaming). `VENEER_DATA_DIR` đặt cả hai vào thư mục đó.
3. **Dấu đã áp** — trait thêm `fn marker(&self) -> bool; fn set_marker(&mut self, on: bool) -> Result<(), BackendError>`
   (Windows: `HKCU\Software\Veneer` value `Applied` DWORD; Mock: bool). Engine:
   - Trước khi chụp snapshot mới (chưa có file): nếu `marker()` true, hoặc hình nền hiện tại nằm trong
     `cache_dir()/wallpapers` ⇒ trả `Err(CoreError::SnapshotLost)` — không chụp.
   - `apply_preset_force_new_snapshot(...)`: như apply nhưng bỏ qua kiểm tra (người dùng chấp nhận lấy hiện trạng làm gốc).
   - Lần chụp đầu thành công ⇒ `set_marker(true)`. Restore thành công trọn vẹn ⇒ `set_marker(false)`.
   - `reset_to_windows_default` khi `SnapshotLost` thì vẫn chạy (không chụp snapshot), report có dòng Skipped
     `snapshot_lost`.
4. **Khoá hạng mục** — `Settings.locked: BTreeSet<LockCategory>` với `LockCategory { Wallpaper, Colors, Taskbar, Effects }`
   (Colors = mode + accent + accent surfaces; Effects = transparency + animations; Taskbar = align, autohide, search,
   task view, widgets). `SettingKey::category()`. Engine nhận `&BTreeSet<LockCategory>`: bỏ key bị khoá khỏi cả
   capture lẫn apply, hình nền bị khoá ⇒ `Keep(locked)`. Report hiện các mục khoá là Skipped `locked`.
   Reset to Windows default KHÔNG theo khoá (nó là "về mặc định toàn bộ"), Restore cũng không.
5. **Khả năng** — trait thêm `fn capabilities(&mut self) -> Capabilities`:
   ```rust
   pub struct Capabilities { pub build: u32, pub ubr: u32, pub display_version: String,
       pub high_contrast: bool, pub protected: BTreeSet<SettingKey> }
   impl Capabilities { pub fn supported(&self) -> bool { self.build >= 22000 } }
   ```
   Engine: key trong `protected` ⇒ không ghi, Skipped `protected`. Mock: build 26100, không protected
   (có setter để test).
6. **Worker** (`worker.rs`): backend chạy trên một thread riêng.
   `BackendWorker::spawn(make: impl FnOnce() -> Box<dyn Backend> + Send + 'static, store: Store)`;
   `fn call<R: Send + 'static>(&self, f: impl FnOnce(&mut dyn Backend, &Store) -> R + Send + 'static) -> oneshot::Receiver<R>`
   (dùng `futures-channel` oneshot hoặc `crossbeam-channel` bounded(1) + poll; chọn cái await được trong GPUI).
   Bỏ bound `Send` khỏi trait `Backend` (backend COM được tạo ngay trên thread worker).
7. **Test thêm**: ColorizationColor ARGB; SearchMode IconLabel khứ hồi; WallpaperPlan PerMonitor với 2 màn khác
   kích thước sinh 2 file, cùng kích thước sinh 1; hash không đổi ⇒ không render lại (kiểm mtime hoặc đếm); slideshow
   gốc ⇒ Keep; marker có + không snapshot ⇒ SnapshotLost; force ⇒ chụp; restore trọn vẹn ⇒ marker tắt; khoá
   Wallpaper/Taskbar loại đúng key và không capture key bị khoá; protected ⇒ Skipped; worker gọi tuần tự đúng thứ tự.

## Phần 2 — veneer-win (`WinBackend`)

Deps (chỉ `[target.'cfg(windows)'.dependencies]`): `windows` (bản mới nhất đã có trong registry, ví dụ 0.62) với
features cần thiết (`Win32_Foundation`, `Win32_UI_WindowsAndMessaging`, `Win32_UI_Shell`, `Win32_System_Com`,
`Win32_System_Registry`, `Win32_Graphics_Gdi`, `Win32_UI_HiDpi`, `Win32_System_Console`...), `windows-registry`.
Trên non-Windows crate chỉ export `pub fn new_backend() -> Option<Box<dyn Backend>>` trả `None`.

Bảng key (HKCU trừ khi ghi khác):

| SettingKey | Vị trí | Kiểu |
|---|---|---|
| AppsLight | `Software\Microsoft\Windows\CurrentVersion\Themes\Personalize` `AppsUseLightTheme` | DWORD |
| SystemLight | như trên `SystemUsesLightTheme` | DWORD |
| EnableTransparency | như trên `EnableTransparency` | DWORD |
| ColorPrevalenceTaskbar | như trên `ColorPrevalence` | DWORD |
| ColorPrevalenceTitleBars | `Software\Microsoft\Windows\DWM` `ColorPrevalence` | DWORD |
| DwmAccentColor | DWM `AccentColor` | DWORD |
| DwmColorizationColor | DWM `ColorizationColor` | DWORD |
| AccentPalette | `Software\Microsoft\Windows\CurrentVersion\Explorer\Accent` `AccentPalette` | BINARY 32 |
| AccentColorMenu | Explorer\Accent `AccentColorMenu` | DWORD |
| StartColorMenu | Explorer\Accent `StartColorMenu` | DWORD |
| AutoColorization | `Control Panel\Desktop` `AutoColorization` | theo kiểu hiện có |
| TaskbarAl | `Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced` `TaskbarAl` | DWORD |
| ShowTaskView | Advanced `ShowTaskViewButton` | DWORD |
| TaskbarDa | Advanced `TaskbarDa` | DWORD |
| SearchMode | `Software\Microsoft\Windows\CurrentVersion\Search` `SearchboxTaskbarMode` | DWORD |
| TaskbarAutohide | `SHAppBarMessage(ABM_GETSTATE / ABM_SETSTATE, ABS_AUTOHIDE)` | Bool (không phải registry) |
| ClientAreaAnimation | `SystemParametersInfoW(SPI_GET/SETCLIENTAREAANIMATION)` | Bool |
| MinAnimate | `SPI_GET/SETANIMATION` (`ANIMATIONINFO.iMinAnimate`) | Bool |

- Đọc: value không tồn tại ⇒ `Absent`; key cha không tồn tại ⇒ `Absent`; lỗi khác ⇒ `Unreadable(mã lỗi)`.
- Ghi: tạo key cha nếu thiếu; `None` ⇒ xoá value (không tồn tại thì coi là Ok). SPI luôn kèm
  `SPIF_UPDATEINIFILE | SPIF_SENDCHANGE`.
- Sau `apply` / `restore`: broadcast `SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, 0, L"ImmersiveColorSet",
  SMTO_ABORTIFHUNG, 1000)`, rồi `L"TraySettings"`, rồi `L"WindowsThemeElement"`. Không bao giờ `SendMessageW`.
- `capabilities()`: build/UBR/DisplayVersion từ `HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion`
  (`CurrentBuild` là chuỗi, `UBR` DWORD); high contrast qua `SPI_GETHIGHCONTRAST` (`HCF_HIGHCONTRASTON`);
  protected: với từng registry key, thử ghi lại đúng giá trị hiện có (value vắng mặt: ghi rồi xoá ngay); lỗi access
  denied ⇒ protected. Cache kết quả trong backend.
- Hình nền: COM `IDesktopWallpaper` (`CoCreateInstance(&DesktopWallpaper, CLSCTX_ALL)`), COM init STA trên thread
  worker. `monitors()`: `GetMonitorDevicePathCount/At` + `GetMonitorRECT` (kích thước vật lý: gọi
  `SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)` ở đầu `main` của app/CLI/probe; lỗi
  "đã đặt" thì bỏ qua); primary = monitor chứa (0,0).
  `read_wallpaper()`: `GetStatus` có `DSS_SLIDESHOW` ⇒ `Slideshow`; Spotlight: `HKCU\Software\Microsoft\Windows\
  CurrentVersion\DesktopSpotlight\Settings` `EnabledState` == 1 (CHƯA CHẮC — ghi chú, probe sẽ xác nhận) ⇒
  `Spotlight`; đường dẫn rỗng ở mọi màn ⇒ `SolidColor{GetBackgroundColor}`; còn lại `Picture` + per_monitor list
  + `GetPosition`. `WallpaperOriginal` thêm field `position: Option<u32>` (serde default) nếu chưa có.
  `apply`: `SetPosition(DWPOS_FILL)` rồi `SetWallpaper(monitor_id, path)` từng màn (`Same` ⇒ `SetWallpaper(null)`).
  `restore_wallpaper`: Picture ⇒ từng màn dùng đường dẫn gốc nếu file còn, không thì `backup_copy`; khôi phục position.
  SolidColor ⇒ `SetBackgroundColor` + `SetWallpaper(null, "")`. Slideshow/Spotlight ⇒ Skipped (`wallpaper_slideshow`;
  M1 không đụng nên không cần khôi phục).
  Sao lưu: `backup_wallpaper_file` giờ sao lưu từng file per-monitor (tên `wallpaper-<n>.<ext>`). Nếu file gốc
  không tồn tại, thử `%APPDATA%\Microsoft\Windows\Themes\TranscodedWallpaper` (chép thành `.jpg`).
- `restart_explorer()`: tìm explorer bằng `FindWindowW("Shell_TrayWnd")` → `GetWindowThreadProcessId` →
  `PostMessageW(WM_USER+436)` (thoát êm), đợi tối đa 5s rồi `TerminateProcess` nếu còn, rồi
  `CreateProcessW("explorer.exe")`. Chỉ chạy khi người dùng bấm.
- Marker: `HKCU\Software\Veneer` `Applied`.
- Không `unwrap` trên kết quả Win32; mọi lỗi thành `BackendError` có mã HRESULT/WIN32.

**Test hệ thống** `crates/veneer-win/tests/system.rs` — mỗi test `return` ngay nếu biến môi trường
`VENEER_SYSTEM_TESTS` != "1" (để `cargo test` trên PC user KHÔNG đổi theme máy). Nội dung: tạo Store tạm, chụp
`read` toàn bộ key, `apply_preset(overclock)` với `WinBackend`, đọc lại từng key không protected khớp `look_values`
(TaskbarAutohide + wallpaper: chỉ log, không assert — runner có thể không có taskbar/desktop), `restore_original`,
đọc lại toàn bộ khớp trạng thái ban đầu. Thêm test `reset_to_windows_default` tương tự.

## Phần 3 — veneer-probe (`crates/veneer-probe`, bin `veneer-probe`)

Trên non-Windows: in "veneer-probe only runs on Windows" và thoát 0. Không bao giờ đổi máy trừ chế độ `live`.
Output vừa in ra màn hình vừa ghi `veneer-probe-<yyyyMMdd-HHmmss>.txt` vào thư mục hiện tại.

- `veneer-probe` (mặc định): ProductName, EditionID, DisplayVersion, CurrentBuild, UBR; mọi value (tên, kiểu, giá trị
  hex/bytes) trong các key: Personalize, DWM, Explorer\Accent, Explorer\Advanced (chỉ các tên bắt đầu bằng `Taskbar`,
  `ShowTaskView`, `Start_`), Search (`SearchboxTaskbarMode*`), `Control Panel\Desktop` (`WallPaper`, `WallpaperStyle`,
  `TileWallpaper`, `AutoColorization`), `Control Panel\Colors` (`Hilight`, `HotTrackingColor`),
  `Explorer\StuckRects3` `Settings` (bytes), `DesktopSpotlight\Settings` (toàn bộ), `HKLM\SYSTEM\CurrentControlSet\
  Services\UCPD` (`Start`, có tồn tại không); kết quả `capabilities()` (protected keys); ABM_GETSTATE; SPI animation +
  high contrast; IDesktopWallpaper: số màn, từng màn id/rect/path/position, GetStatus, background color; DPI từng màn.
- `veneer-probe diff`: dump đầy đủ mọi value của các key trên → in "Now change something in Windows Settings
  (e.g. pick another accent color), then press Enter" → dump lại → in danh sách value đổi (cũ → mới) dạng hex.
  Lặp tới khi người dùng gõ `q`.
- `veneer-probe live`: thí nghiệm có hoàn tác, mỗi bước hỏi y/n: đảo `TaskbarAl`, broadcast, chờ 2s, hỏi "Did the taskbar
  icons move? (y/n)", trả lại. Tương tự `ShowTaskViewButton`, `SearchboxTaskbarMode` (0↔ giá trị hiện tại),
  `ColorPrevalence` taskbar (chỉ khi system mode đang tối). Ghi câu trả lời vào file.
- In cuối file: "Send this file to the developer".

## Phần 4 — veneer-app + CI

- **Backend**: `#[cfg(windows)]` dùng `veneer_win::new_backend()` qua `BackendWorker`; nơi khác MockBackend. Biến
  `VENEER_MOCK=1` ép Mock cả trên Windows. Đầu `main`: đặt DPI awareness (Windows).
- **Chặn**: `capabilities().supported() == false` ⇒ banner trên stage "Veneer needs Windows 11 (build 22000+)" + Apply
  khoá. High contrast ⇒ banner "High contrast is on — Veneer leaves your colours alone" + Apply khoá. Key protected ⇒
  switch tương ứng khoá + tooltip "Windows blocks changing this setting" + nút nhỏ mở `ms-settings:taskbar`
  (`ShellExecuteW`).
- **Accent on taskbar** khoá khi system mode sáng (tooltip: "Only works with dark mode for Windows").
- **SnapshotLost**: hộp thoại (modal gpui-kit nếu có, không thì sheet) với 3 nút: "Reset to Windows default",
  "Use current look as original" (gọi force), "Cancel". Giải thích ngắn: mất bản ghi giao diện gốc.
- **Khoá hạng mục**: tab System thêm card "Keep mine" / "Giữ nguyên của tôi" với 4 switch Wallpaper / Colors / Taskbar /
  Effects (lưu Settings.locked, áp cho mọi preset) + switch "Replace slideshow or Spotlight". Ảnh xem trước vẫn theo preset.
- **Báo cáo**: thêm lý do mới (`locked`, `protected`, `snapshot_lost`, `wallpaper_slideshow`) vào cả en.toml và vi.toml.
  Nút "Restart Explorer" chỉ hiện khi `needs_explorer_restart`.
- **Log**: file `cache_dir()/veneer.log` (append, cắt còn 0 khi > 1 MB lúc khởi động) + stderr ở bản debug.
- **Diagnostics**: nút icon `bug` (Lucide, chép thêm) trên title bar cạnh nút ngôn ngữ, tooltip "Copy diagnostics":
  chép vào clipboard: phiên bản app, capabilities, monitors, settings.json, báo cáo gần nhất, 200 dòng log cuối.
  Hiện toast "Copied".
- **CLI** (cùng exe): `veneer apply <preset-id> [--force]`, `veneer restore`, `veneer reset`, `veneer status`,
  `veneer --help`. Có tham số ⇒ không mở GUI. Windows bản release: `AttachConsole(ATTACH_PARENT_PROCESS)` trước khi in.
  In báo cáo tiếng Anh từng dòng `[ok] / [skip] / [fail] <mục> <lý do>`. Mã thoát: 0 ok, 1 có Failed, 2 lỗi
  (preset không có, SnapshotLost không --force, Windows không hỗ trợ). `apply` dùng tweak/override người dùng đã lưu
  của preset đó và khoá hạng mục. `status`: build, có snapshot không, marker, preset đang chọn.
  Viết parse tay, không thêm clap.
- **CI** `.github/workflows/build.yml`:
  - Job `windows`: như cũ + `cargo test -p veneer-win` với `VENEER_SYSTEM_TESTS: "1"` + build `veneer-probe` release;
    artifact `veneer-windows` gồm `veneer.exe` + `veneer-probe.exe`.
  - Job mới `windows-11-arm` (`runs-on: windows-11-arm`, `continue-on-error: true`): toolchain 1.99.1 target
    `aarch64-pc-windows-msvc`; KHÔNG build veneer-app; chạy `cargo run -p veneer-probe --release` (lưu file txt làm
    artifact `probe-win11-arm`), rồi `cargo test -p veneer-core -p veneer-win` với `VENEER_SYSTEM_TESTS: "1"`.
- README: cách dùng CLI, veneer-probe, cảnh báo `VENEER_SYSTEM_TESTS`.

## Định nghĩa xong

- Mac: `cargo test --workspace` xanh, clippy `-D warnings` sạch, `cargo check` 3 crate cho `x86_64-pc-windows-msvc` sạch.
- App trên Mac vẫn chạy (Mock): chụp màn hình tab System có card "Keep mine" (EN + VI) và sheet SnapshotLost
  (giả lập bằng Mock: thêm lệnh `VENEER_DEMO` `lost` đặt marker + xoá snapshot rồi Apply). Tự xem ảnh.
- CI push lên `main` (orchestrator push; implementer chỉ commit local): orchestrator sẽ xem kết quả job Windows.
- Ghi mục "Kết quả" cuối file này: API Windows đã dùng, chỗ còn nghi, chỗ lệch plan.

## Kết quả

**API Windows đã dùng** (crate `windows` 0.62, `windows-registry` 0.6): registry HKCU/HKLM qua `windows-registry`
(`open/get_value/set_u32/set_string/set_bytes/remove_value`); `SHAppBarMessage(ABM_GETSTATE/SETSTATE)`;
`SystemParametersInfoW` (`SPI_GET/SETCLIENTAREAANIMATION`, `SPI_GET/SETANIMATION`, `SPI_GETHIGHCONTRAST`);
`SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, SMTO_ABORTIFHUNG, 1000)` cho ImmersiveColorSet, TraySettings,
WindowsThemeElement; COM `IDesktopWallpaper` (STA trên thread worker); `FindWindowW/PostMessageW(WM_USER+436)/
TerminateProcess/CreateProcessW` cho restart Explorer; `SetProcessDpiAwarenessContext`; `AttachConsole`; `ShellExecuteW`.

**Chỗ lệch / bổ sung so với plan**
- `Backend::apply` nhận thêm `skip: &BTreeSet<SettingKey>` (key bị khoá hoặc protected, engine tự báo Skipped).
- Trait thêm `notify_changed()` (engine gọi sau apply và restore; Windows broadcast ở đó) và `wallpaper_fallback_source()`
  (TranscodedWallpaper để sao lưu khi file gốc mất). `keys_for` bị bỏ khỏi trait.
- `WallpaperOriginal` thêm `per_monitor_backup` (bản sao từng màn) cùng `position`; `RestoreTarget` dùng chung cho backend.
- `ApplyOptions { locked, replace_slideshow }` truyền vào `apply_preset`; `Settings.replace_slideshow` mới.
- Reset to Windows default luôn thay slideshow/Spotlight (replace = true) và khi SnapshotLost thì xoá marker sau khi
  chạy sạch (máy đã về mặc định, lần Apply sau chụp snapshot mới); plan không nói.
- Marker được đặt lại ở mọi lần Apply có snapshot nếu đang tắt (thử lại nếu lần ghi trước lỗi). Restore xoá marker TRƯỚC khi xoá snapshot.
- Diagnostics/probe dùng chung `veneer_win::diag` (dump registry, diff, timestamp, báo cáo).
- Hộp thoại SnapshotLost và toast tự vẽ (không dùng modal gpui-kit vì cần Root). Lựa chọn Search 4 phương án xếp hai hàng.
- Demo (`VENEER_DEMO`) thêm: `lost`, `caps:old|hc|protected`, `lock:<cat>`, `diag`.

**Còn nghi, cần PC thật (xem `veneer-probe`)**
- `DwmColorizationColor` ARGB 0xC4, `StartColorMenu` = shade 4, `AccentColorMenu`/`DwmAccentColor` ABGR: `veneer-probe diff` sau khi đổi màu nhấn trong Settings.
- Khoá Spotlight (`DesktopSpotlight\Settings\EnabledState == 1`) và giá trị `SearchboxTaskbarMode` = 3 cho "icon + label".
- Key nào cần restart Explorer / có hiện ngay sau broadcast: `veneer-probe live`.
- `ABM_SETSTATE` có ăn mà không cần cửa sổ taskbar thật; ghi đọc lại AutoColorization (REG_SZ hay DWORD).
- Danh sách protected (TaskbarDa, UCPD): phần Capabilities trong báo cáo probe.
