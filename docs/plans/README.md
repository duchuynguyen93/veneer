# Veneer — lộ trình

Veneer: app Windows 11 đổi giao diện bằng một nút bấm. Chọn một kiểu dựng sẵn (preset), bấm Apply,
app đổi càng nhiều thứ càng tốt; trong mỗi preset có mục tinh chỉnh (bo góc, đổ bóng, độ mờ, độ trong,
màu nhấn, animation...). Luôn có nút "Restore original" đưa máy về đúng trạng thái trước khi dùng Veneer.

Giao diện song ngữ Việt + Anh (mặc định theo ngôn ngữ hệ thống, đổi được, lưu lại). Mọi chuỗi qua
`locales/en.toml` + `vi.toml`, test đảm bảo hai file cùng bộ key.

Stack: Rust + gpui-kit 0.9 (gpui-pre =0.3.11), giống Aurum. Chỉ hỗ trợ Windows 11. Dev trên Mac,
Windows kiểm chứng bằng CI `windows-latest` cho đến khi user chạy trên PC. Repo public, MIT.

## Ba tầng thay đổi

1. **Tầng hệ thống (registry + API chính thức)**: sáng/tối, màu nhấn + bảng màu nhấn, màu nhấn trên
   taskbar/title bar, trong suốt, hình nền, căn taskbar, tự ẩn, nút Search/Task view/Widgets, animation,
   con trỏ, bộ âm thanh. An toàn, hoàn tác bằng snapshot.
2. **Tầng shell tự vẽ (GPUI)**: widget desktop, dock, thanh trên đỉnh, taskbar trong suốt
   (SetWindowCompositionAttribute). Cần tiến trình nền + icon khay.
3. **Engine chèn vào Explorer (tự viết, không dùng Windhawk)**: DLL `cdylib` nạp vào explorer.exe qua
   XAML Diagnostics (`InitializeXamlDiagnosticsEx`, API chính thức dành cho công cụ dev, cách TranslucentTB
   và Taskbar Styler dùng), sửa cây XAML của taskbar và Start menu: nền, bo góc, khoảng cách, cỡ icon,
   taskbar nổi kiểu dock. KHÔNG chèn vào dwm.exe (cần SYSTEM, lỗi là đen màn hình). Bắt buộc:
   bộ đếm crash (explorer chết 2 lần trong 60 giây sau khi nạp thì tự tắt engine), không sửa file hệ thống,
   gỡ engine = khởi động lại explorer. Không chép code Windhawk/TranslucentTB (GPL-3), tự viết.

Giới hạn đã biết: Windows 11 không cho chỉnh độ bo/đổ bóng cửa sổ của app khác ở mức toàn hệ thống
(chỉ có tầng dwm). Thanh kéo bo góc/đổ bóng/blur áp cho taskbar (qua engine), dock, thanh trên, widget.

## Tài nguyên: sinh bằng code, không đóng gói ảnh có bản quyền

Hình nền sinh bằng Rust (gradient, mesh, synthwave, sọc, giấy) theo độ phân giải màn hình. Sau này
con trỏ và âm thanh cũng sinh bằng code. Không dùng hình nền/icon/con trỏ của Apple hay Microsoft.

## Presets (8)

| id | Tên | Ý | Hệ thống | Tinh chỉnh mặc định |
|---|---|---|---|---|
| orchard | Orchard | giống macOS | sáng, nhấn #0A84FF, trong suốt, taskbar giữa + tự ẩn (sau: dock + thanh trên), ẩn Search/Task view | bo 14, bóng 0.5, mờ 0.6 |
| overclock | Overclock | game thủ | tối, nhấn #FF2D55 lên taskbar, trong suốt, nền sọc đỏ trên đen | bo 4, glow 0.8 |
| liquid-glass | Liquid Glass | kính lỏng | tối, nhấn #7FD3FF, trong suốt, nền mesh cyan/teal/tím | bo 22, mờ 1.0, độ đục 0.55 |
| zen | Zen | tối giản | sáng, nhấn #6B7B6E, tắt trong suốt, tự ẩn, ẩn mọi nút, nền xám ấm có hạt | bo 8, bóng 0.15 |
| retro-95 | Retro 95 | thập niên 90 | sáng, nhấn #000080 lên title bar, tắt trong suốt, tắt animation, taskbar trái, nền teal #008080 | bo 0, bóng cứng |
| neon-tokyo | Neon Tokyo | cyberpunk | tối, nhấn #FF00A0 lên taskbar, nền synthwave (mặt trời + lưới) | bo 6, glow 1.0 |
| paper | Paper | giấy, đọc lâu | sáng, nhấn #333333, tắt trong suốt, tắt animation, nền giấy #F4F1EA | bo 2, bóng 0 |
| nordic | Nordic | bảng màu Nord | tối, nhấn #88C0D0, nền gradient #2E3440→#3B4252 có cực quang #A3BE8C | bo 10, bóng 0.3 |

## Vị trí + kích thước taskbar

> **Cập nhật 2026-12-24:** từ bản cập nhật tháng 9/2026 (KB5124008, build 26100/26200.9445) Windows 11 cho
> dời taskbar ra cả 4 cạnh và thu nhỏ nó, phát dần theo từng máy. Đoạn dưới viết khi chưa có tính năng này.
> Chưa biết Windows lưu cài đặt ở đâu: `veneer-probe taskbar` dò trên PC (mốc M1.56). Có kết quả thì cạnh và cỡ
> taskbar thành **tầng 1** (cài đặt chính thức), giữ Veneer Bar cho thứ Windows không làm được (pill, widget,
> nổi cách mép). Máy chưa nhận bản cập nhật thì giữ cách cũ: chỉ đáy.

Windows 11 chính thức chỉ cho taskbar nằm đáy, không chỉnh cao (TaskbarSi bị bỏ từ 22H2). Nên làm hai đường:

1. **Taskbar thật** (giữ nguyên chức năng Windows):
   - Đáy: luôn được. Đỉnh: thử nghiệm qua `StuckRects3` (byte cạnh = 1) + restart explorer; một số bản build
     flyout lịch/khay mở sai chỗ ⇒ đánh dấu "experimental", hỏng thì tự quay về đáy.
   - Cao / cỡ icon / độ dài (co lại ôm icon, nổi cách mép, bo góc kiểu dock): qua engine XAML (M2–M4), thử nghiệm.
   - Trái / phải dọc: không làm cho taskbar thật (cần hook code explorer, dễ vỡ).
2. **Veneer Bar** (M4, cửa sổ GPUI đăng ký AppBar bằng `SHAppBarMessage` — API chính thức, Windows tự chừa chỗ):
   đặt được ở **cả 4 cạnh**, chỉnh độ dày, độ dài (% cạnh), nổi/dính mép, căn đầu/giữa/cuối. Bật Veneer Bar thì
   taskbar thật chuyển tự ẩn. Có danh sách cửa sổ đang mở, ghim app, khay, đồng hồ. Dock của Orchard và thanh trên
   của Neon Tokyo là hai cấu hình của Veneer Bar.

Model (`ShellSpec.bar`): `edge` (bottom/top/left/right), `thickness` px 28–96, `length` 0.2–1.0, `floating` bool,
`margin` px 0–24, `align` (start/center/end), `icon_size` px 16–48, `use_veneer_bar` bool.

## Hai kiểu "quay lại"

- **Restore original**: về đúng trạng thái máy trước lần đầu dùng Veneer (snapshot gốc).
- **Reset to Windows default**: đưa về giao diện mặc định xuất xưởng của Windows 11, không cần snapshot:
  sáng (apps + system), màu nhấn #0078D4, AutoColorization 0, accent không lên taskbar/title bar, trong suốt bật,
  animation bật, taskbar giữa, không tự ẩn, Search dạng box, Task view hiện, Widgets hiện,
  hình nền `C:\Windows\Web\Wallpaper\Windows\img0.jpg` (thiếu file thì giữ hình nền hiện tại, báo Skipped).
  Từ M2 trở đi còn tắt engine, dock, thanh trên, widget, khôi phục con trỏ + âm thanh mặc định.
  Nút này cũng chụp snapshot gốc nếu chưa có (để vẫn Restore được). Có hộp xác nhận trước khi chạy.

## Quyết định sau review (2026-12-07)

- Snapshot: nhật ký từng value (Absent/Value/Unreadable), `schema_version`, ghi bản gốc ngay trước lần ghi đầu.
  Dấu `HKCU\Software\Veneer\Applied` ngoài thư mục dữ liệu: mất snapshot mà dấu còn ⇒ không chụp lại, chỉ cho
  Reset to Windows default.
- Hình nền qua COM `IDesktopWallpaper` theo từng màn hình (sinh ảnh đúng độ phân giải từng màn), lưu đường dẫn gốc
  + bản sao; đang slideshow/Spotlight ⇒ mặc định không đụng hình nền. Ảnh để ở `%LOCALAPPDATA%`, tên theo hash.
- Backend đổi sang `plan(&Preset) -> Vec<Change>` + `execute`, chạy trên thread COM riêng. Cho ra luôn: xem trước
  thay đổi, khoá hạng mục ("giữ hình nền của tôi"), undo lần Apply cuối.
- `capabilities()` dò quyền ghi (TaskbarDa có thể bị chặn) ⇒ Skipped + ẩn switch, không báo lỗi mãi.
- Màu: kiểm trên PC (AccentColor ABGR vs ColorizationColor ARGB, AccentPalette, StartColorMenu); spike
  `uxtheme` SetUserColorPreference. `needs_explorer_restart` mặc định false; broadcast bằng SendMessageTimeoutW.
- Bỏ mẹo StuckRects3 đưa taskbar lên đỉnh (nhiều khả năng đã chết từ 22H2) — đỉnh/trái/phải chỉ qua Veneer Bar.
  Taskbar trong suốt chuyển sang tầng 3 (engine).
- Thêm `veneer-probe` + log file + nút "Copy diagnostics" + CLI `veneer apply/restore/reset/status` ở M1.
- **Agent nền tối thiểu** (`veneer.exe --agent`, khay, mutex một bản, tự chạy) lên trước engine. Engine: cờ "armed"
  ghi trước khi chèn, giữ Shift khi khởi động để bỏ qua, selector XAML theo dải build, build lạ ⇒ tự tắt,
  Start menu là tiến trình riêng, DLL chép tên theo hash, phát hiện Windhawk/StartAllBack/ExplorerPatcher ⇒ không bật.
- Thử thuộc tính DWM áp lên cửa sổ app khác (corner preference, border/caption color) qua agent — có thể cho
  góc vuông Retro 95, viền neon Overclock mà không chèn DLL.
- Veneer Bar v1: không khay, không jump list; tách thanh trên đỉnh (M) và dock (L); né game toàn màn hình.
  Thứ tự chốt 2026-12-21: thanh trên đỉnh trước (M4a), dock đáy sau spike M2 (M4b). Xem "Bài học từ Seelen UI".
- Kiểm Windows 11 thật: thử runner `windows-11-arm` của GitHub và VM Win11 ARM trên Mac.

## Mốc

- **M0** — workspace, `veneer-core` (model preset, tinh chỉnh, sinh hình nền, bảng màu nhấn, snapshot,
  trait Backend, MockBackend), `veneer-app` (giao diện GPUI chạy với MockBackend), CI macOS + Windows.
- **M1** — `veneer-win`: backend thật cho tầng 1 (trừ con trỏ, âm thanh), snapshot gốc + restore, test
  khứ hồi registry trên CI Windows. → user chạy thử trên PC.
- **M1.5** — gói theme `.veneer` (nhập/xuất), con trỏ sinh bằng code, agent nền (khay, mutex, tự chạy) +
  kiểu cửa sổ app khác qua DWM. Chi tiết: `M1.5-packs-cursors-agent.md`. (v0.1.0 đã phát hành trước mốc này.)
- **M1.6** — kho theme online: repo GitHub public `veneer-themes` + `index.json`, app tải danh sách và nhập,
  góp theme bằng PR. Thay cho kho theme bán tiền.
- **M2** — spike engine tầng 3: DLL XAML Diagnostics làm taskbar trong suốt + bo góc trên máy thật.
  Điều kiện an toàn thêm sau khi đọc Lume: xem "Bài học từ Lume".
  Kết quả quyết định dock là taskbar thật được tạo dáng hay cửa sổ GPUI riêng.
- **M2.5** — hình nền động (kiểu DeskScapes): shader GPUI vẽ sau icon desktop (cửa sổ con của WorkerW),
  tự dừng khi có app toàn màn hình / chạy pin.
- **M3** — widget desktop (đồng hồ, lịch, CPU/GPU/RAM, nhạc đang phát) chạy trong agent.
  Sau M3: spike kính thật, so `CreateHostBackdropBrush` (xem "Bài học từ Smooth") với Windows.Graphics.Capture
  (xem "Bài học từ Lume").
- **M1.56** — `veneer-probe taskbar`: dò nơi Windows lưu cạnh và cỡ taskbar (bản 9/2026), đọc cạnh thật qua
  `ABM_GETTASKBARPOS`. Sửa câu "chỉ cho đặt ở đáy" trong app. Có kết quả trên PC thì đưa cạnh + cỡ vào tầng 1.
- **M1.57** — spike giấu taskbar không chèn DLL theo cách của Smooth (xem "Bài học từ Smooth"), trong
  `veneer-probe`: ghi trạng thái, ẩn, tự ẩn lại khi taskbar hiện ra, process canh gác trả lại. User thử trên PC:
  rê chuột xuống mép, app đòi chú ý, khởi động lại explorer, kill app, kill cả cây process.
  Code xong 2026-12-25 (`veneer-probe hide`, `restore`; module `veneer-win::taskbar_hide`). CI x64 + ARM đạt:
  ẩn được và giữ ẩn, trả đúng trạng thái gốc, kill `taskkill /F /T` thì process canh gác trả lại sau 25–200 ms.
  Phát hiện: Explorer tự hiện taskbar lại ~30–50 ms sau khi bật tự ẩn, nên phải ẩn lặp trong 500 ms đầu.
  Chờ PC: chuột ở mép, app nhấp nháy, Win+T, nhiều màn hình, đóng console bằng X.
- **M4a** — thanh trên đỉnh (Veneer Bar, AppBar). Làm **trước M2**: không cần chèn DLL. Taskbar thật đang ở
  đỉnh (bản Windows mới) thì không bật thanh trên đỉnh, hoặc hỏi người dùng chuyển taskbar về đáy.
  Trước khi làm thanh: spike khung pill trên GPUI (xem "Chuyển động kiểu pill").
- **M4b** — dock ở đáy, **sau M2**: phải chặn được taskbar thật bật lên ở mép đáy. Kèm tinh chỉnh tầng 3 đầy đủ.
  Nếu spike M1.57 đạt trên PC thì không cần chờ M2 (Smooth giấu được mà không chèn DLL).
- **M5** — bộ âm thanh sinh bằng code, bộ icon (kiểu IconPackager), ký số exe (SignPath cho OSS).
- **M6** — Fences: gom icon desktop vào ô, cuộn, gập.
- **M7** — Start riêng: launcher GPUI mở bằng phím Win, ẩn nút Start gốc qua engine.
- **M8** — skin thanh tiêu đề thật (nút ─ □ × riêng) — rủi ro cao, chỉ bật khi user tự chọn, có danh sách loại trừ game.

## Bài học từ Seelen UI (2026-12-21)

Đọc mã nguồn, changelog và issue của https://github.com/eythaann/Seelen-UI (bản 2.8.13), chưa chạy thử.
Giấy phép AGPL-3, Veneer là MIT: **chỉ học cách làm, không chép code**.

Khác hướng: Seelen thay cả shell bằng WebView2, Veneer chỉnh chính Windows và trả lại được. Không chạy theo phần
tự xếp cửa sổ, Alt+Tab, desktop ảo.

Cho Veneer Bar:
- **Taskbar tự ẩn vẫn bật lên** khi rê chuột xuống mép đáy hoặc khi có app đòi chú ý. Seelen phải chèn DLL vào
  explorer để chặn. Vì vậy dock đáy chờ M2, thanh trên đỉnh làm trước.
- **Khay hệ thống** của họ cũng dựa vào hook trong explorer: giữ quyết định v1 không khay.
- **Explorer khởi động lại thì mất chỗ đã chừa**: nghe `TaskbarCreated` rồi đăng ký AppBar lại. `SHAppBarMessage`
  chờ explorer trả lời, nên gọi trên một luồng riêng, không giữ khoá.
- **App WinUI 3 (WhatsApp...) làm cửa sổ topmost tụt xuống dưới** (microsoft-ui-xaml#9990): đặt lại topmost khi có
  cửa sổ lớp `WinUIDesktopWin32WindowClass` được tạo.
- **Phóng to khác toàn màn hình**: khi thanh tự ẩn không chừa chỗ, cửa sổ phóng to phủ kín màn hình và dễ bị nhầm là
  toàn màn hình (issue #1993, theo phân tích của người dùng). Cần test riêng cho hai trạng thái này.
- **Không chạm đường dẫn mạng trên luồng UI**: jump list trỏ tới ổ mạng mất kết nối làm treo cả dock (issue #2121).

Cho hình nền động (M2.5):
- Hai kiểu sắp lớp desktop: `WorkerW` là cửa sổ ngang hàng, hoặc là con của `Progman`. Phải dò cả hai.
- Chỉ gửi thông điệp tạo `WorkerW` khi chưa có; gửi lúc đã có thì explorer tạo lại và huỷ cửa sổ con của mình.
- Không đặt lại hình nền gốc để làm mới màn hình khi đang chạy: có máy bị nháy liên tục.

Khi thử Veneer trên PC, tắt Seelen trước: cả hai cùng đổi chế độ tự ẩn taskbar.

## Bài học từ Lume (2026-12-24)

Đọc mã nguồn và issue của https://github.com/HLoongDev/Lumedesktop (bản 1.1.7, app làm đẹp desktop của Trung
Quốc, 85–225 nghìn lượt tải mỗi bản). AGPL-3, phần taskbar sửa từ TranslucentTB (GPL): **chỉ học, không chép**.

Cho M2 (engine chèn vào explorer), thêm vào điều kiện bắt buộc:
- **Không nạp engine ngay lúc đăng nhập.** Lume nạp taskbar trong suốt khi shell chưa sẵn sàng thì explorer chết
  hai lần liền, màn hình đen sau mỗi lần khởi động lại, lặp lại được cả khi cài sạch (issue #182, #186). Chờ
  `Progman` + `Shell_TrayWnd` có mặt và explorer ổn định vài giây rồi mới nạp.
- **Crash thì trả lại mọi thứ đã đổi, không chỉ tắt engine.** Sau vụ trên, Lume để lại tự ẩn taskbar đang bật
  trong khi ghi nhận bản gốc là tắt. Lần mở sau mà thấy cờ "armed" của lần trước còn đó, hoặc bộ đếm crash đã
  kích, thì tắt engine và trả tự ẩn (cùng mọi giá trị engine đụng tới) theo snapshot.
- **Dò kiến trúc của chính `explorer.exe`** (`IsWow64Process2` hoặc đọc PE), không dùng `GetNativeSystemInfo`:
  từ tiến trình x64 chạy giả lập trên máy ARM64, hàm này báo AMD64, Lume chọn sai DLL và không bao giờ gắn được
  (issue #196). Veneer có bản ARM64 riêng, nhưng DLL nạp vào explorer vẫn phải đúng kiến trúc explorer.

Kính thật cho widget / Veneer Bar (spike sau M3, không hứa trước):
- Lume làm "liquid glass" thật bằng cách chụp liên tục các cửa sổ phía sau bằng Windows.Graphics.Capture
  (xin quyền chụp không viền vàng, `GraphicsCaptureAccess` kiểu Borderless, nên chỉ chạy từ 25H2), cho qua
  shader D3D11 rồi ghép bằng DirectComposition.
- Cái giá: khoảng 11% một nhân CPU lúc rảnh và 330 MB RAM cả cụm tiến trình (issue #180, có phần do WebView2).
- Với Veneer: phải thử xem có đưa texture chụp được vào GPUI không, đo CPU khi rảnh, và có đường lùi là nền
  mờ tĩnh lấy từ hình nền khi máy không hỗ trợ hoặc chạy pin.

Không làm: hiệu ứng thu nhỏ cửa sổ kiểu macOS (phải móc vào tiến trình app khác, cùng lý do bỏ M8).

## Bài học từ Smooth (2026-12-25)

Đọc mã nguồn, `docs/DESIGN.md` và issue của https://github.com/fursonek/smooth (bản 0.4, Rust, thay taskbar +
Start + Alt+Tab bằng thanh kính có pill ở giữa), chưa chạy thử. Chương trình là GPL-3: **chỉ học, không chép**.
Riêng crate `motion`, `shapes`, `compose` là MIT/Apache-2.0: chép vào Veneer được nếu giữ ghi chú bản quyền.
Lưu ý: repo mới một ngày, tác giả chỉ chạy trên một bản Windows (26300), x64; đã có lỗi cửa sổ admin, app ghim
không mở, icon khay mất.

Giấu taskbar không chèn DLL (đi ngược kết luận từ Seelen, phải spike M1.57 trên PC mới tin):
- Ghi trạng thái `ABM_GETSTATE` ra file **trước** khi đụng. File còn thì còn việc phải trả lại.
- Bật tự ẩn (`ABM_SETSTATE`), rồi `ShowWindowAsync(SW_HIDE)` mọi `Shell_TrayWnd` / `Shell_SecondaryTrayWnd` của
  explorer (lọc theo process, vì app có thể có cửa sổ cùng tên lớp). Dùng bản Async: explorer treo thì app không treo.
- Nghe `EVENT_OBJECT_SHOW` bằng `SetWinEventHook(... WINEVENT_OUTOFCONTEXT)` (chạy trong process mình, không chèn
  gì): taskbar hiện lại thì ẩn ngay, ẩn thêm lần nữa sau 300 ms. `TaskbarCreated` thì làm lại từ đầu.
- Chừa chỗ bằng `ABM_NEW` + `ABM_SETPOS`, không gọi `ABM_QUERYPOS`. Thanh tự ẩn thì không chừa.

Process canh gác (áp dụng cho Veneer Bar và M2):
- Process thứ hai rất nhỏ chờ process chính kết thúc rồi trả taskbar. Nó được mở qua một process trung gian thoát
  ngay, nên "End process tree" không với tới. Explorer đang sập thì thử lại trong 10 phút.
- Crash (panic hoặc mã lỗi NTSTATUS) mà app đã chạy hơn 1 phút thì mở lại app; dưới 1 phút thì thôi, tránh vòng lặp.
- Trả xong mà taskbar tự ẩn bị kẹt ở trạng thái hiện: bật tắt tự ẩn một lần cho nó thu vào.
- Lệnh `--restore` cho người dùng khi mọi thứ hỏng.

Khay hệ thống không chèn explorer: tạo cửa sổ cùng lớp `Shell_TrayWnd` đứng trước của explorer, đọc từng yêu cầu
rồi chuyển nguyên cho explorer, nên tắt app là explorer có lại ngay. Định dạng lấy từ ghi chú ManagedShell
(Apache-2.0). Vẫn hụt vài app (Proton VPN). Veneer Bar v1 vẫn không khay; ghi lại để mở sau.

Kính: `CreateHostBackdropBrush` của compositor Windows làm mờ trực tiếp những gì sau cửa sổ, cộng tăng độ bão hoà
(1.55 tối, 1.35 sáng) vì blur làm nhạt màu. Ba kiểu: kính sống, hình nền mờ vẽ một lần (rẻ nhất), màu đặc khi
Windows tắt trong suốt. Rẻ hơn hẳn cách chụp màn hình của Lume. Phải thử xem GPUI có lớp composition kiểu này không.

Chuyển động và bố cục (cho spike pill trước M4a):
- Lò xo ngắt giữa chừng được: giữ mô hình chính xác của từng lò xo, lò xo mới bắt đầu từ vị trí và vận tốc lúc bị
  ngắt. `Period` của animation lò xo Windows là 1/ω, không phải một chu kỳ (họ đo, tài liệu sai).
- Mỗi màn hình một cặp cửa sổ phủ kín: cửa sổ vẽ cho click xuyên qua, cửa sổ nhận chuột cắt vùng theo hình đảo.
  Pill phình thành bảng mà không đổi kích thước cửa sổ nào.
- Ẩn thanh: toàn màn hình thì nhường hẳn mép; khi ẩn giữ dải 2 px ở mép, chạm thì thanh ra từ chỗ con trỏ, rời xa
  80 đơn vị thì thu vào; không còn gì hiện thì ẩn cả cửa sổ để video/game được vẽ thẳng.
- Windows tắt animation thì giá trị nhảy thẳng, chỉ giữ fade ngắn.

Ngân sách để so cho Veneer Bar (họ đo trên máy mạnh): 25 MB RAM một màn 1080p, 0,4–0,9% một nhân khi rảnh, 120–150
ms tới lúc thấy thanh. GPUI sẽ nặng hơn: đặt ngân sách riêng và đo.
- Lấy icon thẳng từ file. `IShellItemImageFactory` giữ icon 256×256 trong cache tới hết đời process (48 MB với
  ~230 app).
- Họ vẽ bằng WARP vì driver card đồ hoạ thật đẩy bộ nhớ từ 31 lên 110 MB.

Về sản phẩm: Smooth gần như là Veneer Bar đã thành hình. Veneer giữ thế mạnh đổi theme một nút và trả lại an toàn;
Veneer Bar đi hẹp và chắc, không đua tính năng. Không học: pill mức dùng AI, danh sách clipboard, đọc database T3 Code.

## Chuyển động kiểu pill (tham khảo video demo Oriel, 2026-12-24)

Một video demo taskbar thay thế (Oriel) cho thấy cảm giác "mượt" đến từ một khung dùng chung, không từ từng
tính năng. Chỉ học nguyên lý, không chép tên, logo hay bố cục.

- Mọi popup **nở ra từ đúng pill của nó và thu về đúng pill đó**, không hiện ra từ hư không.
- **Khung đi trước, nội dung theo sau**: khung morph kích thước/vị trí/bo góc ~200 ms, giảm tốc cuối, không nảy
  (kiểu cubic-bezier(0.2, 0.8, 0.2, 1)). Nội dung trễ 60–100 ms, hiện bằng fade (+ blur nếu GPUI làm được).
- **Đóng** ngược lại: nội dung mờ đi trước, khung co sau, tổng ~150 ms.
- **Dãy phần tử** đổi trạng thái lần lượt, cách nhau 50–60 ms. Viền chọn **trượt** sang mục kế, không nhảy.
- **Số liệu sống tại chỗ** trên pill (CPU, nhạc). Pill được tạm đổi nội dung theo ngữ cảnh rồi trả lại.
- Phải giữ đủ tần số quét màn hình. Chưa kiểm GPUI có blur nội dung đủ nhanh không: spike trước khi hứa.

Không làm: pill đọc email lấy mã OTP, pill GitHub/lịch, pill mức dùng AI (đã có app riêng bên Mac).

## Mốc tham chiếu: Stardock Object Desktop

DeskScapes → M2.5 · CursorFX → M1.5 · SoundPackager, IconPackager → M5 · ObjectDock → M4b · Fences → M6 ·
Start11 → M7 · WindowBlinds/Curtains → M1.5 (màu/bo/nền qua DWM) + M8 (skin thật) · kho theme WinCustomize → M1.6.
