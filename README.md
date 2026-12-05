# MiRecord

**MiRecord** là phần mềm quay màn hình siêu nhẹ viết hoàn toàn bằng **Pure Rust** dành cho Windows, tập trung vào trải nghiệm mở lên là quay ngay và tự động lưu vào `%USERPROFILE%\Videos\MiRecord`.

## Tính năng chính
- **Quay màn hình 60 FPS & Tối ưu dung lượng (VBR):**
  - Bắt hình qua DXGI Desktop Duplication (tự fallback GDI), hiển thị con trỏ chuột hệ thống thật trong video.
  - Hỗ trợ **Quality-Based VBR** (`ICodecAPI`) với 3 mức `Compact (Small File)`, **`Auto (Adaptive)`** *(mặc định — tự điều chỉnh theo độ phân giải, FPS và Codec)*, và `High (Ultra Crisp)`.
  - Tự động dò phần cứng (`MFTEnumEx`) hỗ trợ chọn **Encoding Engine** (`Auto / GPU / CPU`) và **Video Codec** (`H.264`, `HEVC`, `AV1`) + `30/60 FPS`.
- **3 Chế độ quay (`Recording Mode`):**
  - **Full Screen** *(mặc định)*: Quay toàn màn hình.
  - **Window:** Hiển thị danh sách cửa sổ đang mở, chọn để tô khung xanh dương và bấm quay (tự bám tọa độ cửa sổ theo thời gian thực).
  - **Custom Region:** Kéo chọn vùng tùy ý, giữ khung tô xanh dương chờ bấm quay.
- **Context Menu chuột phải Direct2D:**
  - Chuột phải lên thanh toolbar để mở menu cài đặt nhanh (`Start/Pause/Resume/Stop`, `Open Output Folder`, `Recent Recordings`, `Recording Mode`, `Encoding Engine`, `Video Quality`, `Drawing Tools`, `Always on Top`, `About MiRecord v1.0`, `Exit`).
  - Popover cài đặt Audio/Mic/Webcam tự động lật lên trên khi thanh công cụ đặt gần đáy màn hình.
- **Object-Based Vector Drawing Engine (Live Draw):**
  - Vẽ chú thích trực tiếp bằng Direct2D (`Select`, `Pen`, `Highlighter`, `Arrow`, `Line`, `Rectangle`, `Ellipse`), hỗ trợ chọn/di chuyển đối tượng và `Undo / Redo` theo Command Pattern (`Ctrl+Z`, `Ctrl+Y`, `Delete`, phím `1–7`, `ESC`).
- **Camera Engine cửa sổ riêng độc lập (Direct2D GPU):**
  - Tách thành cửa sổ riêng hiện trên Taskbar/`Alt+Tab` với nút Thu nhỏ (`—`) và Đóng (`×`) khi rê chuột.
  - Render bằng `ID2D1HwndRenderTarget` + `ID2D1Bitmap` (GPU scaling), truyền thẳng `BGRA`, lật gương bằng `Matrix3x2` và bật `MF_LOW_LATENCY` giúp phóng to mượt không trễ, không chớp.
- **Thu âm thanh hệ thống & Micro:** WASAPI Loopback + Microphone kèm Silence Padding chống lệch tiếng (A/V sync), chỉnh âm lượng màn hình (`0%–200%`), chỉnh độ nhạy Mic (`0%–400%`) và **Far-Field Voice Boost**.
- **Tự động lưu:** Xuất file `.mp4` an toàn (ghi qua file tạm rồi atomic rename) vào `%USERPROFILE%\Videos\MiRecord\MiRecord_YYYY-MM-DD_HH-MM-SS.mp4`.

## Build & Chạy
```powershell
cargo build --release
.\target\release\MiRecord.exe
```
Hoặc chạy trực tiếp bản đã xuất tại `.\publish\MiRecord.exe`.
