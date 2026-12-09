<p align="center">
  <img src="assets/logo.png" alt="MiRecord Logo" width="110" />
</p>

# MiRecord

**MiRecord** is an ultra-lightweight screen recorder for Windows written entirely in **Pure Rust**, focused on instant launch-and-record simplicity with automatic saving to `%USERPROFILE%\Videos\MiRecord`.

## Key Features
- **Crisp 60 FPS Screen Recording & Smart Size Optimization (VBR):**
  - Captures via DXGI Desktop Duplication (with automatic GDI fallback) and preserves the real system mouse cursor in recordings.
  - Supports **Quality-Based VBR** (`ICodecAPI`) with 3 presets: `Compact (Small File)`, **`Auto (Adaptive)`** *(default — automatically adapts to resolution, FPS, and codec)*, and `High (Ultra Crisp)`.
  - Automatically probes hardware encoders (`MFTEnumEx`) to support **Encoding Engine** (`Auto / GPU / CPU`), **Video Codec** (`H.264`, `HEVC`, `AV1`), and `30/60 FPS`.
- **3 Recording Modes:**
  - **Full Screen** *(default)*: Records the entire primary display.
  - **Window:** Lists open windows in the context menu; selecting one highlights it with a blue frame and tracks its coordinates in real time.
  - **Custom Region:** Drag to select any screen region, keeping a blue highlight frame ready until you hit Record.
- **Direct2D Right-Click Context Menu:**
  - Right-click the floating toolbar for quick controls (`Start/Pause/Resume/Stop`, `Open Output Folder`, `Recent Recordings`, `Recording Mode`, `Encoding Engine`, `Video Quality`, `Drawing Tools`, `Always on Top`, `About MiRecord v1.0`, `Exit`).
  - Audio/Mic/Webcam popovers automatically flip upward when the toolbar is positioned near the bottom of the screen.
- **Object-Based Vector Drawing Engine (Live Draw):**
  - Draw annotations directly on screen via Direct2D (`Select`, `Pen`, `Highlighter`, `Arrow`, `Line`, `Rectangle`, `Ellipse`) with object selection/moving and Command-Pattern `Undo / Redo` (`Ctrl+Z`, `Ctrl+Y`, `Delete`, keys `1–7`, `ESC`).
- **Standalone GPU-Accelerated Webcam Window (Direct2D):**
  - Opens as an independent window on the Taskbar and `Alt+Tab` with hover Minimize (`—`) and Close (`×`) controls.
  - Rendered using `ID2D1HwndRenderTarget` + `ID2D1Bitmap` (GPU scaling), zero-copy `BGRA` frames, `Matrix3x2` GPU mirroring, and `MF_LOW_LATENCY` for smooth, flicker-free resizing.
- **System Audio & Microphone:**
  - WASAPI Loopback + Microphone mixing with continuous sample-based PTS (`48 kHz` Stereo AAC), jitter pre-buffering, per-source gain sliders, and **Far-Field Voice Boost**.
- **Safe Auto-Save:** Writes to a temporary file and atomically renames to `%USERPROFILE%\Videos\MiRecord\MiRecord_YYYY-MM-DD_HH-MM-SS.mp4`.

## Build & Run
```powershell
cargo build --release
.\target\release\MiRecord.exe
```
Or run the pre-built binary directly from `.\publish\MiRecord.exe`.

<div align="center">
<i> Tôi yêu em âm thầm không hy vọng, <br>
Lúc ruột rè hầm hực lòng ghen, <br>
Tôi yêu em, yêu chân thành đằm thắm <br>
Cầu cho em được người như tôi đã yêu em. <br><br>

Trước mặt em tôi trầm ngâm đứng lặng <br>
Không thể rời khỏi ánh mắt của em <br>
Và tôi nói: em ơi, em đẹp lắm <br>
Mà thâm tâm: Anh quá đỗi yêu em <br>
</i>
</div>

<i>Tú ơi, anh yêu em nhiều lắm❤️</i>




