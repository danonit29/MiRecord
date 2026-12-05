# mirecord

**mirecord** là phần mềm quay màn hình siêu nhẹ viết hoàn toàn bằng **Pure Rust** dành cho Windows (~530 KB `.exe`), tập trung vào trải nghiệm mở lên là quay ngay và tự động lưu vào `%USERPROFILE%\Videos\mirecord`.

## Tính năng chính
- **Quay màn hình 60 FPS sắc nét:** Bắt hình qua DXGI Desktop Duplication (tự fallback GDI), hiển thị con trỏ chuột hệ thống thật trong video, mã hóa phần cứng H.264 High Profile (~41.5 Mbps cho 1080p @ 60 FPS) + AAC 48kHz Stereo qua Windows Media Foundation.
- **Thu âm thanh hệ thống & Micro:** WASAPI Loopback + Microphone kèm Silence Padding chống lệch tiếng (A/V sync), chỉnh âm lượng màn hình (`0%–200%`), chỉnh độ nhạy Mic (`0%–400%`) và **Far-Field Voice Boost** (khuếch đại giọng nói khi ngồi xa mic).
- **Camera Engine độc lập:** Chạy luồng riêng biệt không làm nghẽn 60 FPS quay màn hình, tự chọn độ phân giải HD/FullHD gốc, chống ép hình bằng Center-Crop (`HALFTONE`), kéo di chuyển & resize tự do bằng chuột, hỗ trợ khung `Rounded` / `Circle` / `Rect` và lật ngang `Mirror`.
- **Giao diện Direct2D + DirectWrite siêu nhẹ:** Thanh công cụ bo tròn nền trắng đặc 100%, hỗ trợ Per-Monitor DPI (`WM_DPICHANGED`) và Pixel Snapping, kéo từ mọi vị trí trên thanh, đếm ngược `3 → 2 → 1` màu trắng kèm âm thanh chime báo hiệu, vẽ chú thích trực tiếp lên màn hình và chụp được bằng `Win + Shift + S`.
- **Tự động lưu:** Xuất file `.mp4` an toàn (ghi qua file tạm rồi atomic rename) vào `%USERPROFILE%\Videos\mirecord\mirecord_YYYY-MM-DD_HH-MM-SS.mp4`.

## Build & Chạy
```powershell
cargo build --release
.\target\release\mirecord.exe
```
