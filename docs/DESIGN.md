# Veneer — thiết kế giao diện (v2)

Bản M0 đầu tiên bị chê "phèn": title bar hệ thống trắng lạc tông, nút ngôn ngữ trôi một mình ở góc và bị cắt
viền, cả panel phải tô hồng toàn bộ (slider, switch), danh sách điều khiển dài một mạch không nhóm, nút Restore
mờ như chết, thẻ preset không đồng đều (một thẻ có nền, thẻ khác không), ảnh không bo góc.

## Nguyên tắc

1. **Màu là của preset, không phải của app.** Khung app trung tính màu than chì. Màu nhấn chỉ xuất hiện ở
   nút Apply, vòng chọn thẻ, phần đã kéo của slider và switch đang bật — và ở mức dịu (xem "Màu nhấn UI").
2. **Một nút là nhân vật chính.** Màn hình trả lời ngay "trông sẽ thế này — bấm Apply". Preview lớn + Apply ở
   ngay dưới preview. Mọi tinh chỉnh nằm ở inspector bên phải, chia tab, không bắt người dùng cuộn dài.
3. **Ít đường viền, nhiều khoảng thở.** Nhóm bằng bề mặt (card) thay vì gạch ngang; lưới 4px.

## Token

Font: **Inter** (OFL, có tiếng Việt) nhúng từ `aurum/crates/aurum-app/assets/fonts/Inter.ttf` kèm `OFL-Inter.txt`.
Số liệu (6 px, 85%) dùng Inter tabular nếu có, không thì JetBrains Mono 12 (chép luôn file + OFL).
Icon: Lucide SVG (chép thêm file cần dùng từ lucide.dev hoặc từ aurum, kèm LICENSE-LUCIDE.txt):
`languages`, `rotate-ccw`, `monitor`, `sparkles`, `panel-bottom`, `sliders-horizontal`, `check`, `x`, `minus`, `info`.

| token | giá trị |
|---|---|
| bg | #0B0C0F |
| stage | #101217 |
| surface | #15171C |
| surface-2 | #1C1F26 |
| surface-3 (hover/active) | #242832 |
| border | #23272F |
| border-strong | #313642 |
| text | #ECEEF2 |
| text-2 | #A3AAB6 |
| text-3 | #6B7280 |
| danger | #F87171 |
| ok | #4ADE80 |

Cỡ chữ: display 28/34 semibold, title 17 semibold, body 14, label 13, caption 12, overline 11 (chữ hoa,
text-3, cách chữ rộng nếu làm được, không thì để thường). Bo góc: 6 (input nhỏ), 10 (nút, thẻ), 14 (card lớn,
stage), full (pill). Khoảng: 4/8/12/16/24/32.

### Màu nhấn UI

`ui_accent = ensure_contrast(preset.accent, bg, 3.0)`: nếu tương phản với bg < 3:1 thì tăng lightness HSL tới khi
đạt (Retro 95 navy, Paper xám đậm sẽ sáng lên). Chữ trên nút Apply: trắng hoặc #0B0C0F theo luminance (chọn cái
tương phản cao hơn). Track slider: surface-3; phần đã kéo: ui_accent; núm: #F5F6F8 14px, viền 1px rgba(0,0,0,.25).
Switch bật: nền ui_accent, núm trắng; tắt: nền surface-3, núm text-3. Đặt hàm `ensure_contrast` + `relative_luminance`
trong `veneer-core::accent` kèm test.

## Bố cục (cửa sổ mặc định 1280x820, tối thiểu 1100x720)

```
┌ Title bar 44px ─────────────────────────────────────────────────────────────────┐
│ ◆ Veneer                                                    [🌐 VI | EN]  ─ □ × │
├──────────────────────────────────────────────────────┬──────────────────────────┤
│  STAGE (stage bg, padding 24)                         │ INSPECTOR 380px (surface)│
│  ┌────────── màn hình giả 16:9, bo 14, bóng ───────┐ │ [Look][Taskbar][System]  │
│  │ wallpaper + bar + cửa sổ giả + widget giả       │ │                          │
│  └──────────────────────────────────────────────────┘ │  card nhóm...           │
│  Neon Tokyo                         [ Apply  ⏎ ]      │                          │
│  Synthwave sunset with a neon glow   (44px, bo 10)    │                          │
│                                                        │                          │
│  PRESETS                                               │                          │
│  [thẻ][thẻ][thẻ][thẻ][thẻ][thẻ][thẻ][thẻ]  ← cuộn ngang│ ─────────────────────── │
│                                                        │ ⟲ Restore   ⊞ Win default│
└──────────────────────────────────────────────────────┴──────────────────────────┘
```

### Title bar

Tự vẽ như Aurum (`aurum/crates/aurum-app/src/main.rs` + `src/ui/shell.rs`: titlebar trong suốt trên macOS, trên
Windows tự vẽ nút ─ □ × và vùng kéo). Nền bg, viền dưới border. Trái: logo nhỏ (hình thoi 10px màu ui_accent) +
"Veneer" 14 semibold. Phải: **công tắc ngôn ngữ**.

**Công tắc ngôn ngữ:** pill cao 28, nền surface-2, viền border, padding trong 2px, bo full. Bên trái icon
`languages` 14px text-3 (padding trái 8). Hai đoạn "VI" và "EN" mỗi đoạn rộng 36, bo full, chữ 12 semibold.
Đoạn đang chọn: nền surface-3 + chữ text (KHÔNG tô màu nhấn); đoạn kia: chữ text-3, hover chữ text-2.
Không có gì bị cắt viền: nền đoạn chọn nằm gọn bên trong padding 2px. Tooltip: "Language / Ngôn ngữ".

### Stage (bên trái)

- **Màn hình giả**: chiếm toàn bộ chiều rộng stage, giữ 16:9, cao tối đa sao cho phần dưới vẫn hiện đủ hàng thẻ
  (tính theo chiều cao cửa sổ). Bo 14, viền 1px border-strong, bóng lớn mềm. Nội dung (vẽ bằng div đè lên ảnh nền
  sinh ở 960x540):
  - Thanh (bar) đúng cạnh/độ dày/độ dài/nổi/căn/cỡ icon theo `BarSpec`, nền sáng/tối theo mode với opacity +
    accent nếu accent_on_taskbar, bo theo corner_radius (scale), có bóng theo shadow, phát sáng viền theo glow
    (bóng màu accent). Icon giả: ô bo tròn màu trung tính, ô đầu màu accent.
  - **Cửa sổ giả** ở giữa-trái (~46% rộng): title bar mảnh + 3 dòng chữ giả + một nút accent; bo theo
    corner_radius, bóng theo shadow, nền sáng/tối, nếu transparency thì nền bán trong suốt theo opacity
    (blur không vẽ được trong GPUI thì giả bằng lớp phủ màu đậm hơn theo blur — ghi chú lại).
  - **Widget giả** theo `shell.widgets`, ở góc trên phải, xếp dọc: Clock "09:41" lớn, Calendar ô ngày, SystemStats
    3 thanh nhỏ CPU/GPU/RAM, NowPlaying bìa vuông + 2 dòng. Cùng ngôn ngữ bo/bóng/opacity.
  - Ảnh nền đổi khi chọn preset → fade nhẹ nếu dễ làm, không thì đổi thẳng.
- Dưới màn hình giả (khoảng cách 20): trái là tên preset (display) + tagline (body, text-2); phải là nút
  **Apply** (cao 44, padding ngang 28, bo 10, nền ui_accent, chữ 15 semibold, icon `sparkles`). Đang áp:
  chữ "Applying…" + spinner/đốm nhấp nháy, nút khoá. Xong: icon `check` 1.5 giây.
- **PRESETS** (overline) rồi hàng thẻ cuộn ngang, khoảng cách 12. Thẻ rộng 176: ảnh 16:9 bo 10 (thumbnail
  có thanh giả thu nhỏ như hiện tại), dưới là tên 13 semibold. Mọi thẻ cùng cấu trúc, không nền riêng.
  Đang chọn: vòng 2px ui_accent cách ảnh 3px + tên màu text; không chọn: tên text-2, hover vòng border-strong.

### Inspector (bên phải, 380, nền surface, viền trái border)

- Trên cùng: segmented 3 tab **Look / Taskbar / System** (VI: **Giao diện / Thanh tác vụ / Hệ thống**), cao 32,
  cùng kiểu với công tắc ngôn ngữ (đoạn chọn nền surface-3). Nội dung tab cuộn dọc nếu thiếu chỗ.
- Mỗi tab gồm các **card** (nền surface-2, bo 12, padding 16, cách nhau 12), tiêu đề card dạng overline.
  Dòng slider: nhãn label bên trái, giá trị caption tabular text-2 bên phải, slider bên dưới (khoảng 8).
  Dòng switch: nhãn trái, switch phải, cao 36, giữa các dòng hairline border.
- **Look**: card "Accent" (10 chấm màu tròn 22px + chấm màu gốc preset có viền nét đứt; chấm chọn có vòng
  2px text cách 2px); card "Shape" (Corner radius, Shadow); card "Material" (Blur, Opacity, Glow); chú thích
  caption text-3 có icon `info`: phạm vi của các thông số này.
- **Taskbar**: card "Position" — **sơ đồ chọn cạnh**: một màn hình giả 120x72 bo 6, bốn cạnh là vùng bấm được,
  cạnh đang chọn tô ui_accent dày 6, cạnh khác border-strong dày 4, hover sáng lên; bên dưới segmented Align
  (Start/Center/End). Card "Size" (Thickness, Length, Icon size, Margin). Card "Behavior" (Floating, Veneer Bar,
  Auto-hide, Search segmented Hidden/Icon/Box, Task view, Widgets). Chú thích experimental/M4.
- **System**: card "Appearance" (Dark mode, Transparency, Animations), card "Accent placement" (Accent on taskbar,
  Accent on title bars). Cuối tab: nút chữ "Reset this preset" (icon `rotate-ccw`, text-2).
- **Chân inspector (cố định)**: viền trên border, padding 16, hai nút phụ ngang nhau cao 36, nền surface-2,
  bo 10, chữ 13: "Restore original" (icon `rotate-ccw`) và "Windows default" (icon `monitor`).
  Restore khi chưa có snapshot: vẫn hiện bình thường nhưng chữ text-3 và tooltip "Nothing to restore yet —
  Veneer hasn't changed anything." (không làm mờ cả khối như chết). Windows default: bấm lần 1 nút đổi thành
  viền danger + chữ "Click again to reset" trong 4 giây.

### Báo cáo sau Apply / Restore / Reset

Sheet trượt lên từ đáy stage (không đẩy layout), nền surface-2, bo trên 14, rộng = stage − 48:
dòng tóm tắt "11 applied · 1 skipped · 0 failed" + nút `x`; danh sách mục (icon check ok / minus text-3 /
x danger, nhãn, lý do caption text-3). Tự đóng sau 8 giây nếu không có lỗi. Nút "Restart Explorer" ở góc phải
sheet nếu cần.

## Kiểm tra

Chụp màn hình ở 1280x820 cả **EN và VI**, mỗi bản ít nhất: preset Orchard, Neon Tokyo, Retro 95 (accent tối),
tab Taskbar với cạnh trái + Veneer Bar, sheet báo cáo sau Apply. Tự xem từng ảnh: không chữ nào bị cắt
(tiếng Việt dài hơn — nhãn phải xuống dòng hoặc rút gọn, không tràn), không key i18n thô (kiểu `sw.dark`),
dấu tiếng Việt đúng, màu nhấn chỉ ở các chỗ đã nói.
