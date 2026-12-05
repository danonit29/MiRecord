use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::sync::OnceLock;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{CreateRoundRectRgn, DeleteObject, SetWindowRgn};
use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
use windows::Win32::UI::HiDpi::{
    GetDpiForSystem, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetSystemMetrics, GetWindowRect, SetWindowDisplayAffinity, SetWindowPos,
    ShowWindow, HWND_TOPMOST, SM_CXSCREEN, SM_CYSCREEN, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SW_MINIMIZE, WDA_EXCLUDEFROMCAPTURE,
};

pub fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// Enable Per-Monitor V2 DPI awareness before any window/metrics call.
pub fn enable_per_monitor_dpi_awareness() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

/// System DPI scale factor (1.0 at 96 DPI, 1.25 at 120 DPI, etc.).
pub fn get_system_dpi_scale() -> f32 {
    unsafe {
        let dpi = GetDpiForSystem();
        if dpi == 0 {
            1.0
        } else {
            dpi as f32 / 96.0
        }
    }
}

/// Primary screen size in physical pixels (even-aligned for H.264 encoder).
pub fn get_primary_screen_size() -> (u32, u32) {
    unsafe {
        let w = GetSystemMetrics(SM_CXSCREEN).max(2) as u32;
        let h = GetSystemMetrics(SM_CYSCREEN).max(2) as u32;
        (w & !1, h & !1)
    }
}

/// Primary screen size in logical points for egui/winit positioning.
pub fn get_logical_screen_size() -> (f32, f32) {
    let (pw, ph) = get_primary_screen_size();
    let scale = get_system_dpi_scale();
    (pw as f32 / scale, ph as f32 / scale)
}

/// Exclude a window from screen capture so it stays invisible in recorded videos.
pub fn exclude_window_from_capture_by_title(title: &str) -> bool {
    let wide = to_wide_null(title);
    unsafe {
        let Ok(hwnd) = FindWindowW(None, PCWSTR(wide.as_ptr())) else {
            return false;
        };
        if hwnd.0.is_null() {
            return false;
        }
        SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE).is_ok()
    }
}

/// Clip a Win32 window to a true rounded rectangle using SetWindowRgn.
pub fn apply_rounded_window_region(title: &str, radius_px: i32) -> bool {
    let wide = to_wide_null(title);
    unsafe {
        let Ok(hwnd) = FindWindowW(None, PCWSTR(wide.as_ptr())) else {
            return false;
        };
        if hwnd.0.is_null() {
            return false;
        }
        let mut rect = RECT::default();
        if GetWindowRect(hwnd, &mut rect).is_err() {
            return false;
        }
        let w = (rect.right - rect.left).max(1);
        let h = (rect.bottom - rect.top).max(1);
        let d = (radius_px * 2).min(w).min(h);
        let rgn = CreateRoundRectRgn(0, 0, w + 1, h + 1, d, d);
        if rgn.is_invalid() {
            return false;
        }
        if SetWindowRgn(hwnd, rgn, true) == 0 {
            let _ = DeleteObject(rgn);
            return false;
        }
        true
    }
}

/// Re-assert topmost z-order for a window (keeps toolbar clickable above screen annotation overlay).
pub fn bring_window_topmost_by_title(title: &str) {
    let wide = to_wide_null(title);
    unsafe {
        if let Ok(hwnd) = FindWindowW(None, PCWSTR(wide.as_ptr())) {
            if !hwnd.0.is_null() {
                let _ = SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }
}

/// Minimize window by title.
pub fn minimize_window_by_title(title: &str) {
    let wide = to_wide_null(title);
    unsafe {
        if let Ok(hwnd) = FindWindowW(None, PCWSTR(wide.as_ptr())) {
            if !hwnd.0.is_null() {
                let _ = ShowWindow(hwnd, SW_MINIMIZE);
            }
        }
    }
}

#[allow(dead_code)]
pub fn is_valid_hwnd(hwnd: HWND) -> bool {
    !hwnd.0.is_null()
}

/// Returns true while the physical Escape key is pressed (works across non-activating overlays).
pub fn is_escape_key_down() -> bool {
    unsafe { (GetAsyncKeyState(VK_ESCAPE.0 as i32) as u16 & 0x8000) != 0 }
}

/// Synthesize a crisp, pleasant 2-note chime WAV in memory and play it asynchronously.
pub fn play_recording_start_chime() {
    static CHIME_WAV: OnceLock<Vec<u8>> = OnceLock::new();
    let wav = CHIME_WAV.get_or_init(build_start_chime_wav);
    unsafe {
        let _ = PlaySoundW(
            PCWSTR(wav.as_ptr() as *const u16),
            None,
            SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
        );
    }
}

fn build_start_chime_wav() -> Vec<u8> {
    let sample_rate: u32 = 44_100;
    let total_ms: usize = 260;
    let num_samples = (sample_rate as usize * total_ms) / 1000;
    let data_bytes = (num_samples * 2) as u32;

    let mut buf = Vec::with_capacity(44 + data_bytes as usize);
    // Standard 16-bit Mono PCM WAV header
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    buf.extend_from_slice(b"WAVE");
    buf.extend_from_slice(b"fmt ");
    buf.extend_from_slice(&16u32.to_le_bytes());
    buf.extend_from_slice(&1u16.to_le_bytes()); // PCM
    buf.extend_from_slice(&1u16.to_le_bytes()); // Mono
    buf.extend_from_slice(&sample_rate.to_le_bytes());
    buf.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    buf.extend_from_slice(&2u16.to_le_bytes());
    buf.extend_from_slice(&16u16.to_le_bytes());
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_bytes.to_le_bytes());

    let split_idx = (sample_rate as usize * 100) / 1000;
    for i in 0..num_samples {
        let t = i as f32 / sample_rate as f32;
        let (freq, local_t, dur) = if i < split_idx {
            (880.0_f32, t, 0.10_f32) // A5
        } else {
            (1174.66_f32, (i - split_idx) as f32 / sample_rate as f32, 0.16_f32) // D6
        };

        let attack = (local_t / 0.012).min(1.0);
        let decay = (1.0 - local_t / dur).max(0.0).powf(1.4);
        let wave = (std::f32::consts::TAU * freq * local_t).sin()
            + 0.25 * (std::f32::consts::TAU * freq * 2.0 * local_t).sin();
        let sample = (wave * 0.28 * attack * decay * 32767.0)
            .clamp(i16::MIN as f32, i16::MAX as f32) as i16;
        buf.extend_from_slice(&sample.to_le_bytes());
    }
    buf
}
