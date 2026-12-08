# MiRecord Development & Release Workflow

Tài liệu này quy định tiêu chuẩn kiến trúc, giao diện, luồng xử lý kỹ thuật và quy trình build/kiểm thử bắt buộc cho dự án **MiRecord** (Pure Rust Screen Recorder for Windows).

---

## 1. Tổng quan & Công nghệ cốt lõi
- **Ngôn ngữ & Toolchain:** Rust Edition 2021 (`Pure Rust`, không phụ thuộc FFmpeg/Electron/WebView).
- **Hệ sinh thái Windows Native (`windows = "0.58"`):**
  - **Đồ họa UI & Vector:** `Direct2D` + `DirectWrite` (`ID2D1DCRenderTarget`, `ID2D1HwndRenderTarget`, `UpdateLayeredWindow`).
  - **Quay màn hình:** `DXGI Desktop Duplication` (GPU D3D11) tự động fallback sang `GDI` khi cần.
  - **Mã hóa & Đóng gói Video/Audio:** `Windows Media Foundation` (`IMFSinkWriter`, `ICodecAPI`, `MFTEnumEx` -> MP4 H.264/HEVC/AV1 + AAC 48 kHz Stereo).
  - **Thu âm thanh:** `WASAPI` (`SystemLoopback` + `Microphone`, `AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM`).
  - **Nhúng tài nguyên Windows:** `winres` trong `build.rs`.

---

## 2. Cấu trúc Module Dự án
```text
j:\MiRecord\
├── assets\
│   ├── logo.png              # Logo chuẩn 512x512
│   └── icon.ico              # Multi-size Windows icon (16, 24, 32, 48, 64, 256 px)
├── mirecord.desktop.rustnative\ # Giao diện Desktop Pure Rust + Direct2D
│   ├── toolbar_win32.rs      # Thanh điều khiển nổi + event loop chính
│   ├── popover_win32.rs      # Popover Audio/Mic/Webcam (tự lật lên trên khi gần đáy)
│   ├── context_menu.rs       # Menu chuột phải Direct2D phân trang động
│   └── webcam_win32.rs       # Cửa sổ Webcam độc lập (Direct2D GPU, Matrix3x2 mirror)
├── publish\                  # Thư mục xuất MiRecord.exe (được ignore khỏi Git)
├── src\
│   ├── main.rs               # Entry point, bật Per-Monitor DPI V2 & chế độ --diag-render
│   ├── recorder.rs           # Điều phối đa luồng Capture / Audio / Encoder & Pause/Resume
│   ├── audio_dsp\
│   │   └── mixer.rs          # Trộn System Audio + Mic, Far-Field AGC Boost & Soft Limiter
│   ├── capture\
│   │   ├── d3d.rs            # Khởi tạo D3D11 Device & DXGI Output Duplication
│   │   ├── screen.rs         # Chụp màn hình + con trỏ hệ thống thật
│   │   ├── audio.rs          # WASAPI Loopback & Mic capture (buffer 100ms, chống tràn)
│   │   └── webcam.rs         # Media Foundation WebcamReader (zero-swap BGRA, MF_LOW_LATENCY)
│   ├── drawing\
│   │   ├── objects.rs        # DrawObject vector (Pen, Highlighter, Arrow, Line, Rect, Ellipse)
│   │   ├── commands.rs       # Command Pattern cho Undo / Redo
│   │   └── mod.rs            # DrawingEngine & Direct2D renderer
│   ├── encoder\
│   │   ├── clock.rs          # MasterClock đồng bộ A/V & bù trừ Pause/Resume
│   │   ├── probe.rs          # Dò phần cứng NVENC/AMF/QSV qua MFTEnumEx
│   │   └── mf_sink.rs        # IMFSinkWriter + ICodecAPI Quality-Based VBR + atomic rename
│   ├── platform\
│   │   ├── d2d.rs            # Wrapper Direct2D/DirectWrite + Pixel Snapping
│   │   ├── overlay.rs        # CountdownOverlay (3-2-1) & AnnotationOverlay (Vector Live Draw)
│   │   ├── picker.rs         # Chọn vùng Region, liệt kê cửa sổ & khung tô xanh dương
│   │   └── win32.rs          # DPI helpers, chime WAV synthesis, load_app_icon (256px)
│   └── storage\
│       ├── config.rs         # Lưu/tải %LOCALAPPDATA%\MiRecord\config.ini (atomic write)
│       └── paths.rs          # Quản lý %USERPROFILE%\Videos\MiRecord & ShellExecuteW
├── build.rs                  # Nhúng assets/icon.ico & metadata MiRecord vào PE resource
├── build.bat                 # Script tự động build Release & xuất publish\MiRecord.exe
└── workflow.md               # Tài liệu quy trình & tiêu chuẩn kỹ thuật (file này)
```

---

## 3. Tiêu chuẩn Giao diện & Thương hiệu (UI/UX & Brand Rules)
1. **Nhận diện thương hiệu thống nhất:**
   - Tên gói, binary, cửa sổ, thư mục lưu video (`Videos\MiRecord`), thư mục cấu hình (`%LOCALAPPDATA%\MiRecord`) và metadata Windows (`ProductName`, `FileDescription`, `OriginalFilename`) bắt buộc viết hoa đúng **`MiRecord`**.
   - Icon `assets/icon.ico` bắt buộc có đủ 6 kích thước (`16, 24, 32, 48, 64, 256 px`); `build.rs` phải có `println!("cargo:rerun-if-changed=assets/icon.ico");`.
2. **Hiển thị sắc nét theo DPI:**
   - Mọi tính toán tọa độ Direct2D phải qua `dpi_scale` và `snap_to_pixel` / `snap_stroke_center`.
   - Cửa sổ Popover và Context Menu phải tự kẹp mép màn hình; Popover tự động **lật lên trên** (`trc.top - ph + 2`) khi thanh toolbar đặt gần đáy màn hình.
3. **Chụp màn hình được mọi thành phần UI:**
   - Không gắn `WDA_EXCLUDEFROMCAPTURE` lên Toolbar, Context Menu, Popover hay Selection Picker để người dùng luôn chụp ảnh được giao diện khi cần.
4. **Menu chuột phải đồng bộ trạng thái:**
   - Khi đang ghi hình (`is_recording`), hiển thị `Pause`/`Resume`/`Stop` và vô hiệu hóa (`disabled`) các mục thay đổi `Recording Mode`, `Encoding Engine`, `Video Quality`.
   - Trong `render_context_menu`, chỉ tăng/đánh chỉ số `hits` cho các dòng không bị `disabled` để hover luôn khớp 100%.

---

## 4. Quy tắc Kỹ thuật Bất biến (Technical Invariants)

### A. Capture & Video Encoding (`recorder.rs`, `mf_sink.rs`, `probe.rs`)
- **Mặc định khi khởi động:** Luôn đặt `RecordingMode::FullScreen` và `QualityPreset::Auto` (Adaptive VBR).
- **3 mức Quality VBR (`ICodecAPI`):**
  - `Compact` (`VBR 65`, 2.5–6 Mbps)
  - `Auto` *(mặc định, ở giữa)* (`VBR 76`, tự động tính bitrate theo độ phân giải, FPS và hệ số nén `H.264 / HEVC / AV1`)
  - `High` (`VBR 90`, 20–44 Mbps)
- **Fallback an toàn:** Khi `EncodingEngine::Auto` khởi tạo GPU/Codec thất bại, tự động fallback về CPU Software H.264.
- **Ghi file an toàn:** Luôn ghi ra `.tmp.mp4` rồi `rename` sang `.mp4` sau khi `Finalize()` thành công.

### B. Audio Pipeline (`capture/audio.rs`, `audio_dsp/mixer.rs`, `recorder.rs`)
- **PTS liên tục chuẩn 48 kHz:** Luôn cộng dồn `CHUNK_PTS_100NS = 200_000` (20 ms = 960 frames) cho mỗi chunk nối tiếp (chỉ resync với `MasterClock` khi độ lệch `> 60 ms` hoặc sau Pause/Resume) để tránh giựt tiếng AAC.
- **Jitter & Định thời:** Pre-buffer `25 ms` lúc khởi tạo luồng audio, kết hợp ngủ trừ trước `3 ms` + `yield_now()` đến đúng `next_tick` để tránh underrun.

### C. Drawing & Selection Overlay (`drawing/*`, `platform/overlay.rs`, `platform/picker.rs`)
- **Không dùng bitmap thô:** Mọi nét vẽ phải là `DrawObject` vector lưu lịch sử qua `CommandHistory` (Undo/Redo).
- **Modal Picker (`picker.rs`):** Tuyệt đối **KHÔNG** gọi `PostQuitMessage(0)` bên trong `picker_wnd_proc` (tránh làm thoát nhầm vòng lặp chính của ứng dụng).

### D. Standalone Webcam Window (`capture/webcam.rs`, `ui/webcam_win32.rs`)
- **Cửa sổ độc lập:** Dùng `WS_EX_APPWINDOW` với tiêu đề `MiRecord Webcam` và nút Thu nhỏ (`—`) / Đóng (`×`) khi hover; đồng bộ `take_user_closed()` về toolbar.
- **Zero-Latency & Zero-Flicker:**
  - `WebcamRunner` truyền thẳng dữ liệu `BGRA` từ Media Foundation vào slot `Arc<Mutex<Option<Arc<WebcamFrame>>>>` (cấm đảo kênh màu lặp `BGRA -> RGBA -> BGRA` trên CPU) và bật `MF_LOW_LATENCY`.
  - Render bằng `ID2D1HwndRenderTarget` (`D2D1_PRESENT_OPTIONS_IMMEDIATELY`), lật gương bằng `Matrix3x2` trên GPU, xử lý `WM_ERASEBKGND => 1`, giữ lại `ID2D1Bitmap` cũ nếu `try_lock()` bận.

---

## 5. Quy trình Build, Kiểm thử & Git Discipline
1. **Build chuẩn (`0 Error, 0 Warning`):**
   - Chạy `.\build.bat` (hoặc `.\build.bat --clean` nếu muốn xóa `target` sau khi xuất `.exe`).
   - Kết quả đầu ra hợp lệ nằm tại `publish\MiRecord.exe`.
2. **Tự kiểm thử bắt buộc:**
   - Khởi động `publish\MiRecord.exe`, xác nhận tiến trình sống ổn định và hiển thị UI không crash.
3. **Kỷ luật Git:**
   - Stage đích danh các file thay đổi (cấm `git add .` hoặc `git add -A`).
   - **Chỉ commit local**; tuyệt đối không tự ý `git push` trừ khi người dùng yêu cầu rõ ràng.
