use crate::audio_dsp::mixer::AudioControlParams;
use crate::capture::webcam::{list_webcams, WebcamDevice};
use crate::encoder::probe::{probe_encoder_capabilities, EncoderCapabilities};
use crate::platform::d2d::{
    color_rgb, color_rgba, snap_stroke_center, snap_to_pixel, D2dLayeredSurface,
};
use crate::platform::overlay::{AnnotationOverlay, CountdownOverlay};
use crate::platform::picker::{
    list_open_windows, pick_screen_region, OpenWindowInfo, SelectionFrameOverlay,
};
use crate::platform::win32::{
    get_dpi_scale_for_hwnd, get_primary_screen_size, is_escape_key_down, load_app_icon,
    play_recording_start_chime, to_wide_null,
};
use crate::recorder::{CaptureTarget, RecordingOptions, RecordingSession};
use crate::storage::config::{AppConfig, RecordingMode};
use crate::storage::paths::{open_output_folder, open_path_in_shell};
use crate::ui::context_menu::{
    context_menu_logical_size, render_context_menu, ContextMenuAction, ContextMenuData,
    ContextMenuPage,
};
use crate::ui::popover_win32::{
    popover_logical_size, render_popover, ActivePopover, PopoverData, PopoverHit,
};
use crate::ui::webcam_win32::WebcamPipWindow;
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_CENTER,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_ESCAPE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW,
    GetWindowRect, KillTimer, LoadCursorW, PostQuitMessage, RegisterClassExW, SendMessageW,
    SetCursor, SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow, TranslateMessage,
    CS_HREDRAW, CS_VREDRAW, HTCAPTION, HWND_NOTOPMOST, HWND_TOPMOST, IDC_ARROW, IDC_HAND, MSG,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_MINIMIZE, SW_SHOW,
    WM_ACTIVATE, WM_CLOSE, WM_DESTROY, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_NCLBUTTONDOWN, WM_RBUTTONUP, WM_SETCURSOR, WM_TIMER, WNDCLASSEXW, WS_EX_APPWINDOW,
    WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_DPICHANGED: u32 = 0x02E0;

pub const TOOLBAR_WINDOW_TITLE: &str = "MiRecord";
const COUNTDOWN_DURATION_SECS: f32 = 3.0;
const TIMER_TICK_ID: usize = 1;

// Window layout: transparent top strip for crisp DirectWrite tooltip + padded shadow around pill bar
pub const TOOLTIP_STRIP_H: f32 = 28.0;
pub const BAR_PAD: f32 = 8.0;
pub const BAR_W: f32 = 424.0;
pub const BAR_H: f32 = 50.0;
pub const TOOLBAR_WIN_W: i32 = (BAR_W + BAR_PAD * 2.0) as i32;
pub const TOOLBAR_WIN_H: i32 = (TOOLTIP_STRIP_H + BAR_H + BAR_PAD * 2.0) as i32;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ToolbarBtn {
    RecordOrPause,
    Stop,
    SystemAudio,
    SystemAudioArrow,
    Mic,
    MicArrow,
    Webcam,
    WebcamArrow,
    Pen,
    Minimize,
}

pub struct HitZone {
    rect: D2D_RECT_F,
    btn: ToolbarBtn,
}

pub struct ToolbarRenderInput {
    pub is_recording: bool,
    pub is_paused: bool,
    pub is_counting_down: bool,
    pub elapsed_secs: u64,
    pub system_audio_on: bool,
    pub system_volume: f32,
    pub mic_on: bool,
    pub mic_gain: f32,
    pub mic_far_field_boost: bool,
    pub webcam_on: bool,
    pub annotation_on: bool,
    pub active_popover: Option<ActivePopover>,
    pub hovered: Option<ToolbarBtn>,
}

fn rect_contains(r: D2D_RECT_F, x: f32, y: f32) -> bool {
    x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
}

fn btn_tooltip(btn: ToolbarBtn, inp: &ToolbarRenderInput) -> String {
    match btn {
        ToolbarBtn::RecordOrPause => {
            if inp.is_counting_down {
                "Cancel countdown".to_string()
            } else if !inp.is_recording {
                "Start recording (3s)".to_string()
            } else if inp.is_paused {
                "Resume".to_string()
            } else {
                "Pause".to_string()
            }
        }
        ToolbarBtn::Stop => {
            if inp.is_counting_down {
                "Cancel countdown".to_string()
            } else {
                "Stop & Save".to_string()
            }
        }
        ToolbarBtn::SystemAudio => {
            if inp.system_audio_on {
                format!("Screen Audio: {}%", (inp.system_volume * 100.0).round() as u32)
            } else {
                "Screen Audio: Muted".to_string()
            }
        }
        ToolbarBtn::SystemAudioArrow => "Screen audio volume".to_string(),
        ToolbarBtn::Mic => {
            if inp.mic_on {
                if inp.mic_far_field_boost {
                    format!("Mic: {}% + Boost", (inp.mic_gain * 100.0).round() as u32)
                } else {
                    format!("Mic: {}%", (inp.mic_gain * 100.0).round() as u32)
                }
            } else {
                "Mic: Muted".to_string()
            }
        }
        ToolbarBtn::MicArrow => "Mic gain & far-field boost".to_string(),
        ToolbarBtn::Webcam => {
            if inp.webcam_on {
                "Webcam: ON".to_string()
            } else {
                "Webcam: OFF".to_string()
            }
        }
        ToolbarBtn::WebcamArrow => "Select webcam".to_string(),
        ToolbarBtn::Pen => {
            if inp.annotation_on {
                "Draw: ON (Right-click clear, ESC exit)".to_string()
            } else {
                "Draw on screen".to_string()
            }
        }
        ToolbarBtn::Minimize => "Minimize".to_string(),
    }
}

pub fn render_toolbar_d2d(surface: &D2dLayeredSurface, inp: &ToolbarRenderInput) -> Vec<HitZone> {
    let mut hits = Vec::new();
    if surface.begin_draw().is_err() {
        return hits;
    }

    let s = surface.dpi_scale;
    let bar = D2D_RECT_F {
        left: snap_to_pixel(BAR_PAD, s),
        top: snap_to_pixel(TOOLTIP_STRIP_H + BAR_PAD, s),
        right: snap_to_pixel(BAR_PAD + BAR_W, s),
        bottom: snap_to_pixel(TOOLTIP_STRIP_H + BAR_PAD + BAR_H, s),
    };
    let cy = snap_stroke_center((bar.top + bar.bottom) * 0.5, 2.4, s);
    let radius = BAR_H * 0.5;

    // Soft drop shadow + 100% solid opaque white pill background
    surface.draw_soft_shadow(bar, radius);
    let Ok(white) = surface.brush(color_rgb(255, 255, 255)) else {
        surface.end_draw();
        return hits;
    };
    let Ok(border) = surface.brush(color_rgb(209, 213, 219)) else {
        surface.end_draw();
        return hits;
    };
    let Ok(hover_bg) = surface.brush(color_rgb(241, 245, 249)) else {
        surface.end_draw();
        return hits;
    };
    let Ok(ink) = surface.brush(color_rgb(31, 41, 55)) else {
        surface.end_draw();
        return hits;
    };
    let Ok(muted_ink) = surface.brush(color_rgb(107, 114, 128)) else {
        surface.end_draw();
        return hits;
    };
    let Ok(red) = surface.brush(color_rgb(239, 68, 68)) else {
        surface.end_draw();
        return hits;
    };
    let Ok(red_soft) = surface.brush(color_rgb(248, 113, 113)) else {
        surface.end_draw();
        return hits;
    };
    let Ok(amber) = surface.brush(color_rgb(245, 158, 11)) else {
        surface.end_draw();
        return hits;
    };
    let Ok(grip_brush) = surface.brush(color_rgb(203, 213, 225)) else {
        surface.end_draw();
        return hits;
    };

    surface.fill_rounded_rect(bar, radius, &white);
    surface.draw_rounded_rect(bar, radius, 1.0, &border);

    // 1. Record / Pause / Resume circle button
    let b1_cx = bar.left + 29.0;
    let b1_rect = D2D_RECT_F {
        left: b1_cx - 17.0,
        top: cy - 17.0,
        right: b1_cx + 17.0,
        bottom: cy + 17.0,
    };
    hits.push(HitZone {
        rect: b1_rect,
        btn: ToolbarBtn::RecordOrPause,
    });
    if inp.hovered == Some(ToolbarBtn::RecordOrPause) {
        surface.fill_circle(b1_cx, cy, 16.0, &hover_bg);
    }
    surface.draw_circle(b1_cx, cy, 16.0, 1.8, &ink);
    if !inp.is_recording {
        surface.fill_circle(b1_cx, cy, 7.5, if inp.is_counting_down { &amber } else { &red });
    } else if inp.is_paused {
        surface.fill_polygon(
            &[
                (b1_cx - 4.0, cy - 6.5),
                (b1_cx - 4.0, cy + 6.5),
                (b1_cx + 6.5, cy),
            ],
            &ink,
        );
    } else {
        surface.fill_rounded_rect(
            D2D_RECT_F {
                left: b1_cx - 5.2,
                top: cy - 6.0,
                right: b1_cx - 2.0,
                bottom: cy + 6.0,
            },
            1.0,
            &ink,
        );
        surface.fill_rounded_rect(
            D2D_RECT_F {
                left: b1_cx + 2.0,
                top: cy - 6.0,
                right: b1_cx + 5.2,
                bottom: cy + 6.0,
            },
            1.0,
            &ink,
        );
    }

    // 2. Stop circle button
    let b2_cx = b1_cx + 42.0;
    let b2_rect = D2D_RECT_F {
        left: b2_cx - 17.0,
        top: cy - 17.0,
        right: b2_cx + 17.0,
        bottom: cy + 17.0,
    };
    hits.push(HitZone {
        rect: b2_rect,
        btn: ToolbarBtn::Stop,
    });
    let stop_active = inp.is_recording || inp.is_counting_down;
    if stop_active && inp.hovered == Some(ToolbarBtn::Stop) {
        surface.fill_circle(b2_cx, cy, 16.0, &hover_bg);
    }
    surface.draw_circle(b2_cx, cy, 16.0, 1.8, &ink);
    surface.fill_rounded_rect(
        D2D_RECT_F {
            left: b2_cx - 5.5,
            top: cy - 5.5,
            right: b2_cx + 5.5,
            bottom: cy + 5.5,
        },
        1.5,
        if stop_active { &red } else { &red_soft },
    );

    // 3. Timer 00:00:00 (crisp DirectWrite Segoe UI)
    surface.set_text_cleartype(true);
    let hrs = inp.elapsed_secs / 3600;
    let mins = (inp.elapsed_secs % 3600) / 60;
    let secs = inp.elapsed_secs % 60;
    let timer_str = format!("{:02}:{:02}:{:02}", hrs, mins, secs);
    if let Ok(timer_fmt) = surface.text_format(
        "Segoe UI",
        16.5,
        DWRITE_FONT_WEIGHT_MEDIUM,
        DWRITE_TEXT_ALIGNMENT_CENTER,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    ) {
        surface.draw_text(
            &timer_str,
            &timer_fmt,
            D2D_RECT_F {
                left: b2_cx + 26.0,
                top: bar.top,
                right: b2_cx + 116.0,
                bottom: bar.bottom,
            },
            &ink,
        );
    }

    // 4. Dotted drag grip (2x6 grid matching reference)
    let grip_x = b2_cx + 128.0;
    for row in 0..6 {
        for col in 0..2 {
            let gx = grip_x + col as f32 * 5.0;
            let gy = cy - 11.0 + row as f32 * 4.4;
            surface.fill_circle(gx, gy, 1.15, &grip_brush);
        }
    }

    // 5. System Audio icon + arrow
    let sys_cx = grip_x + 28.0;
    let sys_rect = icon_rect(sys_cx, cy, 28.0);
    hits.push(HitZone {
        rect: sys_rect,
        btn: ToolbarBtn::SystemAudio,
    });
    if inp.hovered == Some(ToolbarBtn::SystemAudio) {
        surface.fill_rounded_rect(sys_rect, 6.0, &hover_bg);
    }
    let sys_b = if inp.system_audio_on { &ink } else { &muted_ink };
    surface.fill_polygon(
        &[
            (sys_cx - 9.0, cy - 3.5),
            (sys_cx - 4.5, cy - 3.5),
            (sys_cx + 1.5, cy - 8.0),
            (sys_cx + 1.5, cy + 8.0),
            (sys_cx - 4.5, cy + 3.5),
            (sys_cx - 9.0, cy + 3.5),
        ],
        sys_b,
    );
    if inp.system_audio_on {
        surface.draw_line(sys_cx + 5.0, cy - 4.0, sys_cx + 5.0, cy + 4.0, 2.2, sys_b);
        surface.draw_line(sys_cx + 8.5, cy - 6.5, sys_cx + 8.5, cy + 6.5, 2.2, sys_b);
    } else {
        surface.draw_line(sys_cx - 8.5, cy - 8.5, sys_cx + 8.5, cy + 8.5, 2.4, &ink);
    }

    let sys_arr_cx = sys_cx + 19.0;
    let sys_arr_rect = D2D_RECT_F {
        left: sys_arr_cx - 6.0,
        top: cy - 12.0,
        right: sys_arr_cx + 6.0,
        bottom: cy + 12.0,
    };
    hits.push(HitZone {
        rect: sys_arr_rect,
        btn: ToolbarBtn::SystemAudioArrow,
    });
    draw_arrow(
        surface,
        sys_arr_cx,
        cy,
        sys_arr_rect,
        inp.hovered == Some(ToolbarBtn::SystemAudioArrow),
        inp.active_popover == Some(ActivePopover::SystemAudio),
        &hover_bg,
        &ink,
        &red,
    );

    // 6. Microphone icon + arrow
    let mic_cx = sys_arr_cx + 25.0;
    let mic_rect = icon_rect(mic_cx, cy, 28.0);
    hits.push(HitZone {
        rect: mic_rect,
        btn: ToolbarBtn::Mic,
    });
    if inp.hovered == Some(ToolbarBtn::Mic) {
        surface.fill_rounded_rect(mic_rect, 6.0, &hover_bg);
    }
    let mic_b = if inp.mic_on { &ink } else { &muted_ink };
    surface.fill_circle(mic_cx + 2.5, cy - 3.5, 5.2, mic_b);
    surface.draw_line(mic_cx - 1.0, cy - 6.8, mic_cx + 5.8, cy, 1.6, &white);
    surface.draw_line(mic_cx - 1.0, cy + 0.5, mic_cx - 6.5, cy + 7.2, 2.8, mic_b);
    if !inp.mic_on {
        surface.draw_line(mic_cx - 8.5, cy - 8.5, mic_cx + 8.5, cy + 8.5, 2.4, &ink);
    }

    let mic_arr_cx = mic_cx + 18.0;
    let mic_arr_rect = D2D_RECT_F {
        left: mic_arr_cx - 6.0,
        top: cy - 12.0,
        right: mic_arr_cx + 6.0,
        bottom: cy + 12.0,
    };
    hits.push(HitZone {
        rect: mic_arr_rect,
        btn: ToolbarBtn::MicArrow,
    });
    draw_arrow(
        surface,
        mic_arr_cx,
        cy,
        mic_arr_rect,
        inp.hovered == Some(ToolbarBtn::MicArrow),
        inp.active_popover == Some(ActivePopover::Microphone),
        &hover_bg,
        &ink,
        &red,
    );

    // 7. Webcam icon + arrow
    let cam_cx = mic_arr_cx + 25.0;
    let cam_rect = icon_rect(cam_cx, cy, 28.0);
    hits.push(HitZone {
        rect: cam_rect,
        btn: ToolbarBtn::Webcam,
    });
    if inp.hovered == Some(ToolbarBtn::Webcam) {
        surface.fill_rounded_rect(cam_rect, 6.0, &hover_bg);
    }
    let cam_b = if inp.webcam_on { &ink } else { &muted_ink };
    surface.draw_circle(cam_cx, cy - 1.5, 6.0, 2.2, cam_b);
    surface.fill_circle(cam_cx, cy - 1.5, 2.5, cam_b);
    surface.draw_line(cam_cx - 5.0, cy + 7.2, cam_cx + 5.0, cy + 7.2, 2.2, cam_b);
    if !inp.webcam_on {
        surface.draw_line(cam_cx - 8.5, cy - 8.5, cam_cx + 8.5, cy + 8.5, 2.4, &ink);
    }

    let cam_arr_cx = cam_cx + 18.0;
    let cam_arr_rect = D2D_RECT_F {
        left: cam_arr_cx - 6.0,
        top: cy - 12.0,
        right: cam_arr_cx + 6.0,
        bottom: cy + 12.0,
    };
    hits.push(HitZone {
        rect: cam_arr_rect,
        btn: ToolbarBtn::WebcamArrow,
    });
    draw_arrow(
        surface,
        cam_arr_cx,
        cy,
        cam_arr_rect,
        inp.hovered == Some(ToolbarBtn::WebcamArrow),
        inp.active_popover == Some(ActivePopover::Webcam),
        &hover_bg,
        &ink,
        &red,
    );

    // 8. Pen / Annotation icon
    let pen_cx = cam_arr_cx + 26.0;
    let pen_rect = icon_rect(pen_cx, cy, 28.0);
    hits.push(HitZone {
        rect: pen_rect,
        btn: ToolbarBtn::Pen,
    });
    if inp.hovered == Some(ToolbarBtn::Pen) {
        surface.fill_rounded_rect(pen_rect, 6.0, &hover_bg);
    }
    let pen_b = if inp.annotation_on { &red } else { &ink };
    surface.draw_line(pen_cx - 5.5, cy + 5.5, pen_cx + 5.5, cy - 6.5, 2.8, pen_b);
    surface.draw_line(pen_cx - 6.5, cy + 7.2, pen_cx + 6.5, cy + 7.2, 1.8, pen_b);

    // 9. Minimize (-) icon (pixel-snapped horizontal line)
    let min_cx = snap_to_pixel(pen_cx + 34.0, s);
    let min_cy = snap_stroke_center(cy, 2.4, s);
    let min_rect = icon_rect(min_cx, cy, 26.0);
    hits.push(HitZone {
        rect: min_rect,
        btn: ToolbarBtn::Minimize,
    });
    if inp.hovered == Some(ToolbarBtn::Minimize) {
        surface.fill_rounded_rect(min_rect, 6.0, &hover_bg);
    }
    surface.draw_line(min_cx - 6.0, min_cy, min_cx + 6.0, min_cy, 2.4, &ink);

    // Optional crisp English tooltip pill in the transparent top strip above the hovered icon
    if let Some(hbtn) = inp.hovered {
        if let Some(hz) = hits.iter().find(|z| z.btn == hbtn) {
            let tip = btn_tooltip(hbtn, inp);
            let tip_w = (tip.len() as f32 * 6.8 + 18.0).clamp(64.0, BAR_W - 12.0);
            let center_x = (hz.rect.left + hz.rect.right) * 0.5;
            let left = (center_x - tip_w * 0.5).clamp(bar.left + 4.0, bar.right - tip_w - 4.0);
            let tip_rect = D2D_RECT_F {
                left,
                top: 4.0,
                right: left + tip_w,
                bottom: TOOLTIP_STRIP_H,
            };
            if let (Ok(tip_bg), Ok(tip_fmt)) = (
                surface.brush(color_rgba(15, 23, 42, 0.92)),
                surface.text_format(
                    "Segoe UI",
                    11.5,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    DWRITE_TEXT_ALIGNMENT_CENTER,
                    DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                ),
            ) {
                surface.fill_rounded_rect(tip_rect, 6.0, &tip_bg);
                surface.draw_text(&tip, &tip_fmt, tip_rect, &white);
            }
        }
    }

    surface.end_draw();
    hits
}

fn icon_rect(cx: f32, cy: f32, size: f32) -> D2D_RECT_F {
    let half = size * 0.5;
    D2D_RECT_F {
        left: cx - half,
        top: cy - half,
        right: cx + half,
        bottom: cy + half,
    }
}

fn draw_arrow(
    surface: &D2dLayeredSurface,
    cx: f32,
    cy: f32,
    rect: D2D_RECT_F,
    hovered: bool,
    active: bool,
    hover_bg: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
    ink: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
    red: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
) {
    if hovered || active {
        surface.fill_rounded_rect(rect, 4.0, hover_bg);
    }
    surface.fill_polygon(
        &[(cx - 3.2, cy - 1.2), (cx + 3.2, cy - 1.2), (cx, cy + 2.6)],
        if active { red } else { ink },
    );
}

// ============================================================================
// MAIN WIN32 APPLICATION CONTROLLER (TOOLBAR + POPOVER + RECORDING PIPELINE)
// ============================================================================

struct AppState {
    toolbar_hwnd: HWND,
    toolbar_surface: D2dLayeredSurface,
    toolbar_hits: Vec<HitZone>,

    popover_hwnd: HWND,
    popover_surface: Option<D2dLayeredSurface>,
    popover_hits: Vec<(D2D_RECT_F, PopoverHit)>,
    popover_dragging_slider: Option<(f32, f32)>,

    ctx_hwnd: HWND,
    ctx_surface: Option<D2dLayeredSurface>,
    ctx_open: bool,
    ctx_page: ContextMenuPage,
    ctx_hits: Vec<(D2D_RECT_F, ContextMenuAction)>,
    ctx_hovered: Option<usize>,

    config: AppConfig,
    encoder_caps: EncoderCapabilities,
    capture_target: CaptureTarget,
    open_windows: Vec<OpenWindowInfo>,
    selection_frame: SelectionFrameOverlay,

    session: Option<RecordingSession>,
    countdown_started_at: Option<Instant>,
    countdown_overlay: CountdownOverlay,
    annotation_overlay: AnnotationOverlay,
    webcam_pip: WebcamPipWindow,

    system_audio_on: bool,
    system_volume: f32,
    mic_on: bool,
    mic_gain: f32,
    mic_far_field_boost: bool,
    audio_params: Arc<AudioControlParams>,

    webcam_on: bool,
    annotation_on: bool,
    active_popover: Option<ActivePopover>,
    last_closed_popover: Option<(ActivePopover, Instant)>,
    webcams: Vec<WebcamDevice>,
    selected_webcam: usize,

    hovered: Option<ToolbarBtn>,
    tracking_mouse: bool,
    mouse_down_pos: Option<(i32, i32)>,
    mouse_down_btn: Option<ToolbarBtn>,
    last_drawn_sec: u64,
}

impl AppState {
    fn sync_audio(&self) {
        self.audio_params.update(
            self.system_audio_on,
            self.mic_on,
            self.system_volume,
            self.mic_gain,
            self.mic_far_field_boost,
        );
    }

    fn redraw_toolbar(&mut self) {
        let elapsed_secs = self
            .session
            .as_ref()
            .map(|s| s.elapsed_seconds())
            .unwrap_or(0);
        self.last_drawn_sec = elapsed_secs;

        let inp = ToolbarRenderInput {
            is_recording: self.session.is_some(),
            is_paused: self.session.as_ref().is_some_and(|s| s.is_paused()),
            is_counting_down: self.countdown_started_at.is_some(),
            elapsed_secs,
            system_audio_on: self.system_audio_on,
            system_volume: self.system_volume,
            mic_on: self.mic_on,
            mic_gain: self.mic_gain,
            mic_far_field_boost: self.mic_far_field_boost,
            webcam_on: self.webcam_on,
            annotation_on: self.annotation_on,
            active_popover: self.active_popover,
            hovered: self.hovered,
        };
        self.toolbar_hits = render_toolbar_d2d(&self.toolbar_surface, &inp);

        unsafe {
            let mut rc = RECT::default();
            if GetWindowRect(self.toolbar_hwnd, &mut rc).is_ok() {
                self.toolbar_surface
                    .present(self.toolbar_hwnd, rc.left, rc.top);
            }
        }
    }

    fn open_or_toggle_popover(&mut self, kind: ActivePopover) {
        if self.active_popover == Some(kind) {
            self.close_popover();
            return;
        }
        // Prevent re-opening when WM_ACTIVATE closed this popover right as user clicked the arrow button
        if let Some((prev_kind, closed_at)) = self.last_closed_popover.take() {
            if prev_kind == kind && closed_at.elapsed() < Duration::from_millis(450) {
                return;
            }
        }
        if kind == ActivePopover::Webcam {
            self.webcams = list_webcams();
        }
        self.active_popover = Some(kind);
        self.popover_dragging_slider = None;

        let (pw_dip, ph_dip) = popover_logical_size(kind);
        let scale = self.toolbar_surface.dpi_scale;
        let Ok(pop_surf) = D2dLayeredSurface::new_scaled(pw_dip as f32, ph_dip as f32, scale)
        else {
            return;
        };
        let pw = pop_surf.width;
        let ph = pop_surf.height;
        self.popover_surface = Some(pop_surf);

        unsafe {
            let (sw, sh) = get_primary_screen_size();
            let mut trc = RECT::default();
            let _ = GetWindowRect(self.toolbar_hwnd, &mut trc);
            let x_off_dip = match kind {
                ActivePopover::SystemAudio => 125.0,
                ActivePopover::Microphone => 145.0,
                ActivePopover::Webcam => 185.0,
            };
            let mut px = (trc.left + (x_off_dip * scale).round() as i32).max(8);
            if px + pw > sw as i32 - 8 {
                px = (sw as i32 - pw - 8).max(8);
            }
            let mut py = trc.bottom - 2;
            if py + ph > sh as i32 - 8 {
                py = (trc.top - ph + 2).max(8);
            }
            let _ = SetWindowPos(
                self.popover_hwnd,
                HWND_TOPMOST,
                px,
                py,
                pw,
                ph,
                SWP_NOACTIVATE,
            );
            self.redraw_popover();
            let _ = ShowWindow(self.popover_hwnd, SW_SHOW);
            let _ = SetForegroundWindow(self.popover_hwnd);
        }
        self.redraw_toolbar();
    }

    fn redraw_popover(&mut self) {
        let Some(kind) = self.active_popover else {
            return;
        };
        let Some(surface) = self.popover_surface.as_ref() else {
            return;
        };
        let data = PopoverData {
            kind,
            system_audio_on: self.system_audio_on,
            system_volume: self.system_volume,
            mic_on: self.mic_on,
            mic_gain: self.mic_gain,
            mic_far_field_boost: self.mic_far_field_boost,
            webcam_on: self.webcam_on,
            camera_shape: self.webcam_pip.get_shape(),
            camera_mirror: self.webcam_pip.is_mirror(),
            webcams: &self.webcams,
            selected_webcam: self.selected_webcam,
        };
        self.popover_hits = render_popover(surface, &data);
        unsafe {
            let mut rc = RECT::default();
            if GetWindowRect(self.popover_hwnd, &mut rc).is_ok() {
                surface.present(self.popover_hwnd, rc.left, rc.top);
            }
        }
    }

    fn close_popover(&mut self) {
        if let Some(prev) = self.active_popover.take() {
            self.last_closed_popover = Some((prev, Instant::now()));
            self.popover_dragging_slider = None;
            unsafe {
                let _ = ShowWindow(self.popover_hwnd, SW_HIDE);
            }
            self.redraw_toolbar();
        }
    }

    fn close_context_menu(&mut self) {
        if self.ctx_open {
            self.ctx_open = false;
            self.ctx_hovered = None;
            unsafe {
                let _ = ShowWindow(self.ctx_hwnd, SW_HIDE);
            }
        }
    }

    fn open_context_menu(&mut self, screen_x: i32, screen_y: i32) {
        self.close_popover();
        self.ctx_open = true;
        self.ctx_page = ContextMenuPage::Root;
        self.ctx_hovered = None;
        self.redraw_context_menu_at(Some((screen_x, screen_y)));
        unsafe {
            let _ = SetForegroundWindow(self.ctx_hwnd);
        }
    }

    fn redraw_context_menu_at(&mut self, anchor_pos: Option<(i32, i32)>) {
        let data = ContextMenuData {
            page: self.ctx_page,
            is_recording: self.session.is_some(),
            is_paused: self.session.as_ref().is_some_and(|s| s.is_paused()),
            always_on_top: self.config.always_on_top,
            annotation_on: self.annotation_on,
            recording_mode: self.config.recording_mode,
            encoding_engine: self.config.encoding_engine,
            video_codec: self.config.video_codec,
            video_fps: self.config.video_fps,
            quality_preset: self.config.quality_preset,
            caps: &self.encoder_caps,
            recent_recordings: &self.config.recent_recordings,
            open_windows: &self.open_windows,
            hovered_idx: self.ctx_hovered,
        };
        let (lw, lh) = context_menu_logical_size(&data);
        let scale = self.toolbar_surface.dpi_scale;
        let need_new = self
            .ctx_surface
            .as_ref()
            .is_none_or(|surf| {
                (surf.dpi_scale - scale).abs() > 0.01
                    || surf.width != (lw as f32 * scale).round() as i32
                    || surf.height != (lh as f32 * scale).round() as i32
            });
        if need_new {
            if let Ok(surf) = D2dLayeredSurface::new_scaled(lw as f32, lh as f32, scale) {
                self.ctx_surface = Some(surf);
            }
        }
        let Some(surf) = self.ctx_surface.as_ref() else {
            return;
        };
        self.ctx_hits = render_context_menu(surf, &data);

        unsafe {
            let (sw, sh) = get_primary_screen_size();
            let mut rc = RECT::default();
            let _ = GetWindowRect(self.ctx_hwnd, &mut rc);
            let (mut x, mut y) = anchor_pos.unwrap_or((rc.left, rc.top));
            if x + surf.width > sw as i32 {
                x = (sw as i32 - surf.width - 8).max(0);
            }
            if y + surf.height > sh as i32 {
                y = (y - surf.height).max(0);
            }
            let _ = SetWindowPos(
                self.ctx_hwnd,
                HWND_TOPMOST,
                x,
                y,
                surf.width,
                surf.height,
                SWP_NOACTIVATE,
            );
            surf.present(self.ctx_hwnd, x, y);
            let _ = ShowWindow(self.ctx_hwnd, SW_SHOW);
        }
    }

    fn handle_context_action(&mut self, action: ContextMenuAction) {
        match action {
            ContextMenuAction::StartRecording => {
                self.close_context_menu();
                if self.session.is_none() && self.countdown_started_at.is_none() {
                    self.countdown_started_at = Some(Instant::now());
                    self.redraw_toolbar();
                }
            }
            ContextMenuAction::PauseOrResume => {
                self.close_context_menu();
                if let Some(sess) = &self.session {
                    if sess.is_paused() {
                        sess.resume();
                    } else {
                        sess.pause();
                    }
                    self.redraw_toolbar();
                }
            }
            ContextMenuAction::StopRecording => {
                self.close_context_menu();
                self.stop_recording_now();
            }
            ContextMenuAction::OpenOutputFolder => {
                self.close_context_menu();
                open_output_folder();
            }
            ContextMenuAction::OpenRecent(idx) => {
                if let Some(p) = self.config.recent_recordings.get(idx).cloned() {
                    self.close_context_menu();
                    open_path_in_shell(&p);
                }
            }
            ContextMenuAction::Navigate(page) => {
                if page == ContextMenuPage::WindowList {
                    self.open_windows = list_open_windows(self.toolbar_hwnd);
                }
                self.ctx_page = page;
                self.ctx_hovered = None;
                self.redraw_context_menu_at(None);
            }
            ContextMenuAction::SetRecordingMode(mode) => {
                match mode {
                    RecordingMode::FullScreen => {
                        self.config.recording_mode = RecordingMode::FullScreen;
                        self.capture_target = CaptureTarget::FullScreen;
                        self.selection_frame.hide();
                        self.config.save();
                        self.redraw_context_menu_at(None);
                    }
                    RecordingMode::Region => {
                        self.close_context_menu();
                        if let Some((x, y, width, height)) = pick_screen_region() {
                            self.config.recording_mode = RecordingMode::Region;
                            self.capture_target = CaptureTarget::Region {
                                x,
                                y,
                                width,
                                height,
                            };
                            self.selection_frame.show_rect(x, y, width, height);
                            self.config.save();
                        }
                    }
                    RecordingMode::Window => {
                        self.open_windows = list_open_windows(self.toolbar_hwnd);
                        self.ctx_page = ContextMenuPage::WindowList;
                        self.ctx_hovered = None;
                        self.redraw_context_menu_at(None);
                    }
                }
            }
            ContextMenuAction::SelectOpenWindow(idx) => {
                if let Some(w) = self.open_windows.get(idx).cloned() {
                    self.config.recording_mode = RecordingMode::Window;
                    self.capture_target = CaptureTarget::Window {
                        hwnd_raw: w.hwnd_raw,
                        width: w.width,
                        height: w.height,
                    };
                    self.selection_frame.show_rect(w.x, w.y, w.width, w.height);
                    self.config.save();
                }
                self.close_context_menu();
            }
            ContextMenuAction::SetEncodingEngine(engine) => {
                self.config.encoding_engine = engine;
                self.config.save();
                self.redraw_context_menu_at(None);
            }
            ContextMenuAction::SetVideoCodec(codec) => {
                self.config.video_codec = codec;
                self.config.save();
                self.redraw_context_menu_at(None);
            }
            ContextMenuAction::SetVideoFps(fps) => {
                self.config.video_fps = fps;
                self.config.save();
                self.redraw_context_menu_at(None);
            }
            ContextMenuAction::SetQualityPreset(preset) => {
                self.config.quality_preset = preset;
                self.config.save();
                self.redraw_context_menu_at(None);
            }
            ContextMenuAction::ToggleDrawMode => {
                self.annotation_on = !self.annotation_on;
                self.annotation_overlay.set_active(self.annotation_on);
                self.close_context_menu();
                self.redraw_toolbar();
            }
            ContextMenuAction::ClearDrawings => {
                self.annotation_overlay.clear_all();
                self.close_context_menu();
            }
            ContextMenuAction::ToggleAlwaysOnTop => {
                self.config.always_on_top = !self.config.always_on_top;
                self.config.save();
                unsafe {
                    let insert_after = if self.config.always_on_top {
                        HWND_TOPMOST
                    } else {
                        HWND_NOTOPMOST
                    };
                    let _ = SetWindowPos(
                        self.toolbar_hwnd,
                        insert_after,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
                self.redraw_context_menu_at(None);
            }
            ContextMenuAction::ExitApp => {
                self.close_context_menu();
                self.stop_recording_now();
                unsafe {
                    PostQuitMessage(0);
                }
            }
        }
    }

    fn start_recording_now(&mut self) {
        self.selection_frame.hide();
        self.sync_audio();
        let opts = RecordingOptions {
            engine: self.config.encoding_engine,
            codec: self.config.video_codec,
            fps: self.config.video_fps,
            quality: self.config.quality_preset,
            target: self.capture_target,
        };
        if let Ok(sess) = RecordingSession::start_with_options(Arc::clone(&self.audio_params), opts)
        {
            self.session = Some(sess);
        }
        self.redraw_toolbar();
    }

    fn stop_recording_now(&mut self) {
        self.countdown_started_at = None;
        self.countdown_overlay.set_digit(None);
        if let Some(sess) = self.session.take() {
            if let Ok(path) = sess.stop_and_save() {
                self.config.push_recent(path);
            }
        }
        self.redraw_toolbar();
    }

    fn sync_webcam(&mut self) {
        if !self.webcam_on {
            self.webcam_pip.close_stream();
            return;
        }
        if self.webcams.is_empty() {
            self.webcams = list_webcams();
        }
        if !self.webcams.is_empty() {
            let idx = self.selected_webcam.min(self.webcams.len() - 1);
            self.webcam_pip.open(idx);
        }
    }

    fn handle_toolbar_click(&mut self, btn: ToolbarBtn) {
        match btn {
            ToolbarBtn::RecordOrPause => {
                if self.countdown_started_at.is_some() {
                    self.countdown_started_at = None;
                    self.countdown_overlay.set_digit(None);
                } else if self.session.is_none() {
                    self.close_popover();
                    self.countdown_started_at = Some(Instant::now());
                } else if let Some(sess) = &self.session {
                    if sess.is_paused() {
                        sess.resume();
                    } else {
                        sess.pause();
                    }
                }
                self.redraw_toolbar();
            }
            ToolbarBtn::Stop => {
                if self.session.is_some() || self.countdown_started_at.is_some() {
                    self.stop_recording_now();
                }
            }
            ToolbarBtn::SystemAudio => {
                self.system_audio_on = !self.system_audio_on;
                self.sync_audio();
                self.redraw_toolbar();
                self.redraw_popover();
            }
            ToolbarBtn::SystemAudioArrow => {
                self.open_or_toggle_popover(ActivePopover::SystemAudio);
            }
            ToolbarBtn::Mic => {
                self.mic_on = !self.mic_on;
                self.sync_audio();
                self.redraw_toolbar();
                self.redraw_popover();
            }
            ToolbarBtn::MicArrow => {
                self.open_or_toggle_popover(ActivePopover::Microphone);
            }
            ToolbarBtn::Webcam => {
                self.webcam_on = !self.webcam_on;
                self.sync_webcam();
                self.redraw_toolbar();
                self.redraw_popover();
            }
            ToolbarBtn::WebcamArrow => {
                self.open_or_toggle_popover(ActivePopover::Webcam);
            }
            ToolbarBtn::Pen => {
                self.annotation_on = !self.annotation_on;
                self.annotation_overlay.set_active(self.annotation_on);
                self.redraw_toolbar();
            }
            ToolbarBtn::Minimize => {
                self.close_popover();
                unsafe {
                    let _ = ShowWindow(self.toolbar_hwnd, SW_MINIMIZE);
                }
            }
        }
    }

    fn apply_slider_x(&mut self, x: f32, left: f32, right: f32) {
        let norm = ((x - left) / (right - left).max(1.0)).clamp(0.0, 1.0);
        match self.active_popover {
            Some(ActivePopover::SystemAudio) => {
                self.system_volume = (norm * 2.0 * 20.0).round() / 20.0;
                self.system_audio_on = self.system_volume > 0.0;
            }
            Some(ActivePopover::Microphone) => {
                self.mic_gain = (norm * 4.0 * 20.0).round() / 20.0;
                self.mic_on = self.mic_gain > 0.0;
            }
            _ => {}
        }
        self.sync_audio();
        self.redraw_popover();
        self.redraw_toolbar();
    }

    fn on_timer_tick(&mut self) {
        if self.webcam_on && self.webcam_pip.take_user_closed() {
            self.webcam_on = false;
            self.sync_webcam();
            self.redraw_toolbar();
            self.redraw_popover();
        }

        if self.annotation_overlay.take_esc_pressed()
            || (self.annotation_on && is_escape_key_down())
        {
            self.annotation_on = false;
            self.annotation_overlay.set_active(false);
            self.redraw_toolbar();
        }

        if let Some(started) = self.countdown_started_at {
            if is_escape_key_down() {
                self.countdown_started_at = None;
                self.countdown_overlay.set_digit(None);
                self.redraw_toolbar();
                return;
            }
            let elapsed = started.elapsed().as_secs_f32();
            if elapsed >= COUNTDOWN_DURATION_SECS {
                self.countdown_started_at = None;
                self.countdown_overlay.set_digit(None);
                play_recording_start_chime();
                self.start_recording_now();
            } else {
                let digit = (COUNTDOWN_DURATION_SECS - elapsed).ceil().clamp(1.0, 3.0) as u32;
                self.countdown_overlay.set_digit(Some(digit));
            }
        }

        if let Some(sess) = &self.session {
            let secs = sess.elapsed_seconds();
            if secs != self.last_drawn_sec {
                self.redraw_toolbar();
            }
        }
    }
}

thread_local! {
    static APP_PTR: std::cell::Cell<*mut AppState> = const { std::cell::Cell::new(std::ptr::null_mut()) };
}

fn unpack_xy(lparam: LPARAM) -> (i32, i32) {
    let x = (lparam.0 & 0xFFFF) as i16 as i32;
    let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
    (x, y)
}

pub fn run_toolbar_app() -> Result<(), String> {
    unsafe {
        let default_cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();

        let app_icon = load_app_icon();
        let tb_class = to_wide_null("MiRecorderToolbarD2DWnd");
        let tb_wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(toolbar_wnd_proc),
            hIcon: app_icon,
            hIconSm: app_icon,
            hCursor: default_cursor,
            lpszClassName: PCWSTR(tb_class.as_ptr()),
            ..Default::default()
        };
        RegisterClassExW(&tb_wc);

        let pop_class = to_wide_null("MiRecorderPopoverD2DWnd");
        let pop_wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(popover_wnd_proc),
            hCursor: default_cursor,
            lpszClassName: PCWSTR(pop_class.as_ptr()),
            ..Default::default()
        };
        RegisterClassExW(&pop_wc);

        let ctx_class = to_wide_null("MiRecorderCtxMenuD2DWnd");
        let ctx_wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(context_menu_wnd_proc),
            hCursor: default_cursor,
            lpszClassName: PCWSTR(ctx_class.as_ptr()),
            ..Default::default()
        };
        RegisterClassExW(&ctx_wc);

        let (sw, sh) = get_primary_screen_size();
        let start_x = ((sw as i32 - TOOLBAR_WIN_W) / 2).max(0);
        let start_y = ((sh as i32 - TOOLBAR_WIN_H) / 2).max(0);

        let title = to_wide_null(TOOLBAR_WINDOW_TITLE);
        let toolbar_hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_APPWINDOW,
            PCWSTR(tb_class.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP,
            start_x,
            start_y,
            TOOLBAR_WIN_W,
            TOOLBAR_WIN_H,
            None,
            None,
            None,
            None,
        )
        .map_err(|e| format!("CreateWindowExW toolbar failed: {}", e))?;

        let pop_title = to_wide_null("MiRecord Settings");
        let popover_hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            PCWSTR(pop_class.as_ptr()),
            PCWSTR(pop_title.as_ptr()),
            WS_POPUP,
            start_x,
            start_y + TOOLBAR_WIN_H,
            320,
            240,
            toolbar_hwnd,
            None,
            None,
            None,
        )
        .map_err(|e| format!("CreateWindowExW popover failed: {}", e))?;

        let ctx_title = to_wide_null("MiRecord Menu");
        let ctx_hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            PCWSTR(ctx_class.as_ptr()),
            PCWSTR(ctx_title.as_ptr()),
            WS_POPUP,
            start_x,
            start_y + TOOLBAR_WIN_H,
            280,
            320,
            toolbar_hwnd,
            None,
            None,
            None,
        )
        .map_err(|e| format!("CreateWindowExW context menu failed: {}", e))?;

        let mut config = AppConfig::load();
        config.recording_mode = RecordingMode::FullScreen;
        if !config.always_on_top {
            let _ = SetWindowPos(
                toolbar_hwnd,
                HWND_NOTOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
        let encoder_caps = probe_encoder_capabilities();

        let init_scale = get_dpi_scale_for_hwnd(toolbar_hwnd);
        let toolbar_surface =
            D2dLayeredSurface::new_scaled(TOOLBAR_WIN_W as f32, TOOLBAR_WIN_H as f32, init_scale)?;
        if toolbar_surface.width != TOOLBAR_WIN_W || toolbar_surface.height != TOOLBAR_WIN_H {
            let cx = ((sw as i32 - toolbar_surface.width) / 2).max(0);
            let cy = ((sh as i32 - toolbar_surface.height) / 2).max(0);
            let _ = SetWindowPos(
                toolbar_hwnd,
                HWND_TOPMOST,
                cx,
                cy,
                toolbar_surface.width,
                toolbar_surface.height,
                SWP_NOACTIVATE,
            );
        }
        let audio_params = Arc::new(AudioControlParams::new(true, true, 1.0, 1.5, true));

        let mut app = Box::new(AppState {
            toolbar_hwnd,
            toolbar_surface,
            toolbar_hits: Vec::new(),
            popover_hwnd,
            popover_surface: None,
            popover_hits: Vec::new(),
            popover_dragging_slider: None,
            ctx_hwnd,
            ctx_surface: None,
            ctx_open: false,
            ctx_page: ContextMenuPage::Root,
            ctx_hits: Vec::new(),
            ctx_hovered: None,
            config,
            encoder_caps,
            capture_target: CaptureTarget::FullScreen,
            open_windows: Vec::new(),
            selection_frame: SelectionFrameOverlay::new(),
            session: None,
            countdown_started_at: None,
            countdown_overlay: CountdownOverlay::new(),
            annotation_overlay: AnnotationOverlay::new(TOOLBAR_WINDOW_TITLE),
            webcam_pip: WebcamPipWindow::new(),
            system_audio_on: true,
            system_volume: 1.0,
            mic_on: true,
            mic_gain: 1.5,
            mic_far_field_boost: true,
            audio_params,
            webcam_on: false,
            annotation_on: false,
            active_popover: None,
            last_closed_popover: None,
            webcams: list_webcams(),
            selected_webcam: 0,
            hovered: None,
            tracking_mouse: false,
            mouse_down_pos: None,
            mouse_down_btn: None,
            last_drawn_sec: 0,
        });

        let app_ptr = &mut *app as *mut AppState;
        APP_PTR.with(|c| c.set(app_ptr));

        app.redraw_toolbar();
        let _ = ShowWindow(toolbar_hwnd, SW_SHOW);
        let _ = SetTimer(toolbar_hwnd, TIMER_TICK_ID, 30, None);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let _ = KillTimer(toolbar_hwnd, TIMER_TICK_ID);
        app.stop_recording_now();
        app.annotation_overlay.set_active(false);
        APP_PTR.with(|c| c.set(std::ptr::null_mut()));
    }
    Ok(())
}

unsafe extern "system" fn toolbar_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_SETCURSOR => {
            let mut is_hover_btn = false;
            APP_PTR.with(|c| {
                let ptr = c.get();
                if !ptr.is_null() {
                    is_hover_btn = (*ptr).hovered.is_some();
                }
            });
            let cursor_id = if is_hover_btn { IDC_HAND } else { IDC_ARROW };
            if let Ok(cur) = LoadCursorW(None, cursor_id) {
                SetCursor(cur);
            }
            LRESULT(1)
        }
        WM_MOUSEMOVE => {
            APP_PTR.with(|c| {
                let ptr = c.get();
                if ptr.is_null() {
                    return;
                }
                let app = &mut *ptr;
                let (x, y) = unpack_xy(lparam);
                let s = app.toolbar_surface.dpi_scale;
                let lx = x as f32 / s;
                let ly = y as f32 / s;

                // Drag from anywhere on toolbar once pointer moves > 3px while pressed
                if let Some((dx0, dy0)) = app.mouse_down_pos {
                    if (x - dx0).abs() > 3 || (y - dy0).abs() > 3 {
                        app.mouse_down_pos = None;
                        app.mouse_down_btn = None;
                        app.close_popover();
                        let _ = ReleaseCapture();
                        SendMessageW(hwnd, WM_NCLBUTTONDOWN, WPARAM(HTCAPTION as usize), LPARAM(0));
                        return;
                    }
                }

                if !app.tracking_mouse {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = TrackMouseEvent(&mut tme);
                    app.tracking_mouse = true;
                }

                let new_hover = app
                    .toolbar_hits
                    .iter()
                    .find(|z| rect_contains(z.rect, lx, ly))
                    .map(|z| z.btn);
                if new_hover != app.hovered {
                    app.hovered = new_hover;
                    app.redraw_toolbar();
                }
            });
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            APP_PTR.with(|c| {
                let ptr = c.get();
                if !ptr.is_null() {
                    let app = &mut *ptr;
                    app.tracking_mouse = false;
                    if app.hovered.is_some() {
                        app.hovered = None;
                        app.redraw_toolbar();
                    }
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            APP_PTR.with(|c| {
                let ptr = c.get();
                if !ptr.is_null() {
                    let app = &mut *ptr;
                    let (x, y) = unpack_xy(lparam);
                    let s = app.toolbar_surface.dpi_scale;
                    let lx = x as f32 / s;
                    let ly = y as f32 / s;
                    let hit_btn = app
                        .toolbar_hits
                        .iter()
                        .find(|z| rect_contains(z.rect, lx, ly))
                        .map(|z| z.btn);
                    if hit_btn.is_none() {
                        // Clicking any empty/label/grip area drags immediately with zero delay
                        app.close_popover();
                        let _ = ReleaseCapture();
                        SendMessageW(hwnd, WM_NCLBUTTONDOWN, WPARAM(HTCAPTION as usize), LPARAM(0));
                    } else {
                        app.mouse_down_pos = Some((x, y));
                        app.mouse_down_btn = hit_btn;
                        SetCapture(hwnd);
                    }
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            APP_PTR.with(|c| {
                let ptr = c.get();
                if !ptr.is_null() {
                    let app = &mut *ptr;
                    let _ = ReleaseCapture();
                    let btn = app.mouse_down_btn.take();
                    app.mouse_down_pos = None;
                    if let Some(b) = btn {
                        app.handle_toolbar_click(b);
                    }
                }
            });
            LRESULT(0)
        }
        WM_DPICHANGED => {
            APP_PTR.with(|c| {
                let ptr = c.get();
                if ptr.is_null() {
                    return;
                }
                let app = &mut *ptr;
                let new_dpi = (wparam.0 & 0xFFFF) as u32;
                let new_scale = (new_dpi as f32 / 96.0).max(1.0);
                if let Ok(new_surf) =
                    D2dLayeredSurface::new_scaled(TOOLBAR_WIN_W as f32, TOOLBAR_WIN_H as f32, new_scale)
                {
                    let suggested = &*(lparam.0 as *const RECT);
                    let _ = SetWindowPos(
                        hwnd,
                        HWND_TOPMOST,
                        suggested.left,
                        suggested.top,
                        new_surf.width,
                        new_surf.height,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                    app.toolbar_surface = new_surf;
                    app.redraw_toolbar();
                    if let Some(kind) = app.active_popover {
                        app.active_popover = None;
                        app.open_or_toggle_popover(kind);
                    }
                }
            });
            LRESULT(0)
        }
        WM_TIMER => {
            APP_PTR.with(|c| {
                let ptr = c.get();
                if !ptr.is_null() {
                    (&mut *ptr).on_timer_tick();
                }
            });
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            APP_PTR.with(|c| {
                let ptr = c.get();
                if !ptr.is_null() {
                    let mut pt = POINT::default();
                    let _ = GetCursorPos(&mut pt);
                    (&mut *ptr).open_context_menu(pt.x, pt.y);
                }
            });
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe extern "system" fn popover_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_SETCURSOR => {
            if let Ok(cur) = LoadCursorW(None, IDC_ARROW) {
                SetCursor(cur);
            }
            LRESULT(1)
        }
        WM_ACTIVATE => {
            // Auto-close popover when user clicks outside
            if (wparam.0 & 0xFFFF) == 0 {
                APP_PTR.with(|c| {
                    let ptr = c.get();
                    if !ptr.is_null() {
                        (&mut *ptr).close_popover();
                    }
                });
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if wparam.0 as u16 == VK_ESCAPE.0 {
                APP_PTR.with(|c| {
                    let ptr = c.get();
                    if !ptr.is_null() {
                        (&mut *ptr).close_popover();
                    }
                });
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            APP_PTR.with(|c| {
                let ptr = c.get();
                if ptr.is_null() {
                    return;
                }
                let app = &mut *ptr;
                let (x, y) = unpack_xy(lparam);
                let s = app
                    .popover_surface
                    .as_ref()
                    .map(|p| p.dpi_scale)
                    .unwrap_or(app.toolbar_surface.dpi_scale);
                let lx = x as f32 / s;
                let ly = y as f32 / s;
                let hit = app
                    .popover_hits
                    .iter()
                    .find(|(r, _)| rect_contains(*r, lx, ly))
                    .map(|(_, h)| *h);

                if let Some(h) = hit {
                    match h {
                        PopoverHit::ToggleMain => {
                            match app.active_popover {
                                Some(ActivePopover::SystemAudio) => {
                                    app.system_audio_on = !app.system_audio_on;
                                    app.sync_audio();
                                }
                                Some(ActivePopover::Microphone) => {
                                    app.mic_on = !app.mic_on;
                                    app.sync_audio();
                                }
                                Some(ActivePopover::Webcam) => {
                                    app.webcam_on = !app.webcam_on;
                                    app.sync_webcam();
                                }
                                None => {}
                            }
                            app.redraw_popover();
                            app.redraw_toolbar();
                        }
                        PopoverHit::SliderTrack { left, right } => {
                            app.popover_dragging_slider = Some((left, right));
                            SetCapture(hwnd);
                            app.apply_slider_x(lx, left, right);
                        }
                        PopoverHit::PresetMute => {
                            app.system_audio_on = false;
                            app.sync_audio();
                            app.redraw_popover();
                            app.redraw_toolbar();
                        }
                        PopoverHit::Preset(v) => {
                            match app.active_popover {
                                Some(ActivePopover::SystemAudio) => {
                                    app.system_audio_on = true;
                                    app.system_volume = v;
                                }
                                Some(ActivePopover::Microphone) => {
                                    app.mic_on = true;
                                    app.mic_gain = v;
                                }
                                _ => {}
                            }
                            app.sync_audio();
                            app.redraw_popover();
                            app.redraw_toolbar();
                        }
                        PopoverHit::ToggleBoost => {
                            app.mic_far_field_boost = !app.mic_far_field_boost;
                            app.sync_audio();
                            app.redraw_popover();
                            app.redraw_toolbar();
                        }
                        PopoverHit::CameraShapeBtn(shape) => {
                            app.webcam_pip.set_shape(shape);
                            app.redraw_popover();
                        }
                        PopoverHit::ToggleCameraMirror => {
                            let next = !app.webcam_pip.is_mirror();
                            app.webcam_pip.set_mirror(next);
                            app.redraw_popover();
                        }
                        PopoverHit::WebcamRow(idx) => {
                            app.selected_webcam = idx;
                            if app.webcam_on {
                                app.sync_webcam();
                            }
                            app.close_popover();
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            APP_PTR.with(|c| {
                let ptr = c.get();
                if !ptr.is_null() {
                    let app = &mut *ptr;
                    if let Some((left, right)) = app.popover_dragging_slider {
                        let (x, _) = unpack_xy(lparam);
                        let s = app
                            .popover_surface
                            .as_ref()
                            .map(|p| p.dpi_scale)
                            .unwrap_or(app.toolbar_surface.dpi_scale);
                        app.apply_slider_x(x as f32 / s, left, right);
                    }
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            APP_PTR.with(|c| {
                let ptr = c.get();
                if !ptr.is_null() {
                    let app = &mut *ptr;
                    if app.popover_dragging_slider.is_some() {
                        app.popover_dragging_slider = None;
                        let _ = ReleaseCapture();
                    }
                }
            });
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe extern "system" fn context_menu_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ACTIVATE => {
            if (wparam.0 & 0xFFFF) == 0 {
                APP_PTR.with(|c| {
                    let ptr = c.get();
                    if !ptr.is_null() {
                        (&mut *ptr).close_context_menu();
                    }
                });
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            let mut is_hover = false;
            APP_PTR.with(|c| {
                let ptr = c.get();
                if !ptr.is_null() {
                    is_hover = (*ptr).ctx_hovered.is_some();
                }
            });
            let cur_id = if is_hover { IDC_HAND } else { IDC_ARROW };
            if let Ok(cur) = LoadCursorW(None, cur_id) {
                SetCursor(cur);
            }
            LRESULT(1)
        }
        WM_MOUSEMOVE => {
            APP_PTR.with(|c| {
                let ptr = c.get();
                if !ptr.is_null() {
                    let app = &mut *ptr;
                    let (x, y) = unpack_xy(lparam);
                    let s = app
                        .ctx_surface
                        .as_ref()
                        .map(|p| p.dpi_scale)
                        .unwrap_or(app.toolbar_surface.dpi_scale);
                    let lx = x as f32 / s;
                    let ly = y as f32 / s;
                    let new_hover = app
                        .ctx_hits
                        .iter()
                        .enumerate()
                        .find(|(_, (rc, _))| rect_contains(*rc, lx, ly))
                        .map(|(i, _)| i);
                    if new_hover != app.ctx_hovered {
                        app.ctx_hovered = new_hover;
                        app.redraw_context_menu_at(None);
                    }
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            APP_PTR.with(|c| {
                let ptr = c.get();
                if !ptr.is_null() {
                    let app = &mut *ptr;
                    let (x, y) = unpack_xy(lparam);
                    let s = app
                        .ctx_surface
                        .as_ref()
                        .map(|p| p.dpi_scale)
                        .unwrap_or(app.toolbar_surface.dpi_scale);
                    let lx = x as f32 / s;
                    let ly = y as f32 / s;
                    let clicked = app
                        .ctx_hits
                        .iter()
                        .find(|(rc, _)| rect_contains(*rc, lx, ly))
                        .map(|(_, act)| *act);
                    if let Some(action) = clicked {
                        app.handle_context_action(action);
                    }
                }
            });
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if wparam.0 as u16 == VK_ESCAPE.0 {
                APP_PTR.with(|c| {
                    let ptr = c.get();
                    if !ptr.is_null() {
                        (&mut *ptr).close_context_menu();
                    }
                });
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
