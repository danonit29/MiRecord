use crate::capture::webcam::WebcamDevice;
use crate::platform::d2d::{color_rgb, snap_to_pixel, D2dLayeredSurface};
use crate::ui::webcam_win32::CameraShape;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ActivePopover {
    SystemAudio,
    Microphone,
    Webcam,
}

pub struct PopoverData<'a> {
    pub kind: ActivePopover,
    pub system_audio_on: bool,
    pub system_volume: f32,
    pub mic_on: bool,
    pub mic_gain: f32,
    pub mic_far_field_boost: bool,
    pub webcam_on: bool,
    pub camera_shape: CameraShape,
    pub camera_mirror: bool,
    pub webcams: &'a [WebcamDevice],
    pub selected_webcam: usize,
}

pub const SHADOW_PAD: f32 = 8.0;

pub fn popover_logical_size(kind: ActivePopover) -> (i32, i32) {
    let (cw, ch) = match kind {
        ActivePopover::SystemAudio => (284, 148),
        ActivePopover::Microphone => (312, 224),
        ActivePopover::Webcam => (288, 250),
    };
    (cw + (SHADOW_PAD as i32) * 2, ch + (SHADOW_PAD as i32) * 2)
}

#[derive(Clone, Copy)]
pub enum PopoverHit {
    ToggleMain,
    SliderTrack { left: f32, right: f32 },
    Preset(f32),
    PresetMute,
    ToggleBoost,
    CameraShapeBtn(CameraShape),
    ToggleCameraMirror,
    WebcamRow(usize),
}

pub fn render_popover(surface: &D2dLayeredSurface, data: &PopoverData<'_>) -> Vec<(D2D_RECT_F, PopoverHit)> {
    let mut hits = Vec::new();
    if surface.begin_draw().is_err() {
        return hits;
    }

    let s = surface.dpi_scale;
    let w = surface.width as f32 / s;
    let h = surface.height as f32 / s;
    let card = D2D_RECT_F {
        left: snap_to_pixel(SHADOW_PAD, s),
        top: snap_to_pixel(SHADOW_PAD, s),
        right: snap_to_pixel(w - SHADOW_PAD, s),
        bottom: snap_to_pixel(h - SHADOW_PAD, s),
    };

    // Soft shadow + 100% solid opaque white rounded card
    surface.draw_soft_shadow(card, 14.0);
    if let (Ok(white), Ok(border)) = (
        surface.brush(color_rgb(255, 255, 255)),
        surface.brush(color_rgb(220, 226, 234)),
    ) {
        surface.fill_rounded_rect(card, 14.0, &white);
        surface.draw_rounded_rect(card, 14.0, 1.0, &border);
    }

    let x0 = card.left + 16.0;
    let x1 = card.right - 16.0;
    let y0 = card.top + 14.0;

    let Ok(title_fmt) = surface.text_format(
        "Segoe UI",
        14.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    ) else {
        surface.end_draw();
        return hits;
    };
    let Ok(body_fmt) = surface.text_format(
        "Segoe UI",
        12.5,
        DWRITE_FONT_WEIGHT_NORMAL,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    ) else {
        surface.end_draw();
        return hits;
    };
    let Ok(sub_fmt) = surface.text_format(
        "Segoe UI",
        11.0,
        DWRITE_FONT_WEIGHT_NORMAL,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    ) else {
        surface.end_draw();
        return hits;
    };
    let Ok(pct_fmt) = surface.text_format(
        "Segoe UI",
        13.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        DWRITE_TEXT_ALIGNMENT_TRAILING,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    ) else {
        surface.end_draw();
        return hits;
    };
    let Ok(chip_fmt) = surface.text_format(
        "Segoe UI",
        12.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        DWRITE_TEXT_ALIGNMENT_CENTER,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    ) else {
        surface.end_draw();
        return hits;
    };

    let Ok(ink_dark) = surface.brush(color_rgb(15, 23, 42)) else {
        surface.end_draw();
        return hits;
    };
    let Ok(ink_muted) = surface.brush(color_rgb(100, 116, 139)) else {
        surface.end_draw();
        return hits;
    };

    let header_rect = D2D_RECT_F {
        left: x0,
        top: y0,
        right: x1 - 46.0,
        bottom: y0 + 24.0,
    };
    let toggle_rect = D2D_RECT_F {
        left: x1 - 40.0,
        top: y0 + 1.0,
        right: x1,
        bottom: y0 + 23.0,
    };
    hits.push((toggle_rect, PopoverHit::ToggleMain));

    match data.kind {
        ActivePopover::SystemAudio => {
            surface.draw_text("Screen Audio", &title_fmt, header_rect, &ink_dark);
            draw_switch(surface, toggle_rect, data.system_audio_on);

            let track_y = y0 + 48.0;
            let track_l = x0;
            let track_r = x1 - 48.0;
            let norm = (data.system_volume / 2.0).clamp(0.0, 1.0);
            draw_slider(surface, track_l, track_r, track_y, norm, data.system_audio_on);
            hits.push((
                D2D_RECT_F {
                    left: track_l - 6.0,
                    top: track_y - 12.0,
                    right: track_r + 6.0,
                    bottom: track_y + 12.0,
                },
                PopoverHit::SliderTrack {
                    left: track_l,
                    right: track_r,
                },
            ));

            let pct_text = format!("{}%", (data.system_volume * 100.0).round() as u32);
            surface.draw_text(
                &pct_text,
                &pct_fmt,
                D2D_RECT_F {
                    left: track_r + 4.0,
                    top: track_y - 10.0,
                    right: x1,
                    bottom: track_y + 10.0,
                },
                &ink_dark,
            );

            // Preset chips
            let chip_y = y0 + 82.0;
            let chip_h = 28.0;
            let gap = 6.0;
            let chip_w = (x1 - x0 - gap * 3.0) / 4.0;
            let presets: [(&str, Option<f32>); 4] = [
                ("Mute", None),
                ("50%", Some(0.5)),
                ("100%", Some(1.0)),
                ("150%", Some(1.5)),
            ];
            for (idx, (label, val)) in presets.iter().enumerate() {
                let cx0 = x0 + idx as f32 * (chip_w + gap);
                let r = D2D_RECT_F {
                    left: cx0,
                    top: chip_y,
                    right: cx0 + chip_w,
                    bottom: chip_y + chip_h,
                };
                let active = match val {
                    None => !data.system_audio_on,
                    Some(v) => data.system_audio_on && (data.system_volume - v).abs() < 0.05,
                };
                draw_chip(surface, r, label, active, &chip_fmt);
                hits.push((
                    r,
                    match val {
                        None => PopoverHit::PresetMute,
                        Some(v) => PopoverHit::Preset(*v),
                    },
                ));
            }
        }
        ActivePopover::Microphone => {
            surface.draw_text("Microphone", &title_fmt, header_rect, &ink_dark);
            draw_switch(surface, toggle_rect, data.mic_on);

            let track_y = y0 + 48.0;
            let track_l = x0;
            let track_r = x1 - 48.0;
            let norm = (data.mic_gain / 4.0).clamp(0.0, 1.0);
            draw_slider(surface, track_l, track_r, track_y, norm, data.mic_on);
            hits.push((
                D2D_RECT_F {
                    left: track_l - 6.0,
                    top: track_y - 12.0,
                    right: track_r + 6.0,
                    bottom: track_y + 12.0,
                },
                PopoverHit::SliderTrack {
                    left: track_l,
                    right: track_r,
                },
            ));

            let pct_text = format!("{}%", (data.mic_gain * 100.0).round() as u32);
            surface.draw_text(
                &pct_text,
                &pct_fmt,
                D2D_RECT_F {
                    left: track_r + 4.0,
                    top: track_y - 10.0,
                    right: x1,
                    bottom: track_y + 10.0,
                },
                &ink_dark,
            );

            // Distance presets
            let chip_y = y0 + 78.0;
            let chip_h = 28.0;
            let gap = 6.0;
            let chip_w = (x1 - x0 - gap * 3.0) / 4.0;
            let presets = [
                ("Near", 1.0_f32),
                ("Normal", 1.5_f32),
                ("Far", 2.5_f32),
                ("Room", 3.5_f32),
            ];
            for (idx, (label, val)) in presets.iter().enumerate() {
                let cx0 = x0 + idx as f32 * (chip_w + gap);
                let r = D2D_RECT_F {
                    left: cx0,
                    top: chip_y,
                    right: cx0 + chip_w,
                    bottom: chip_y + chip_h,
                };
                let active = data.mic_on && (data.mic_gain - val).abs() < 0.15;
                draw_chip(surface, r, label, active, &chip_fmt);
                hits.push((r, PopoverHit::Preset(*val)));
            }

            // Far-Field Voice Boost card
            let card_y = y0 + 122.0;
            let boost_card = D2D_RECT_F {
                left: x0,
                top: card_y,
                right: x1,
                bottom: card_y + 56.0,
            };
            if let (Ok(bg), Ok(bd)) = (
                surface.brush(color_rgb(248, 250, 252)),
                surface.brush(color_rgb(226, 232, 240)),
            ) {
                surface.fill_rounded_rect(boost_card, 10.0, &bg);
                surface.draw_rounded_rect(boost_card, 10.0, 1.0, &bd);
            }
            if let Ok(boost_title_fmt) = surface.text_format(
                "Segoe UI",
                12.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            ) {
                surface.draw_text(
                    "Far-Field Voice Boost",
                    &boost_title_fmt,
                    D2D_RECT_F {
                        left: boost_card.left + 12.0,
                        top: boost_card.top + 8.0,
                        right: boost_card.right - 52.0,
                        bottom: boost_card.top + 26.0,
                    },
                    &ink_dark,
                );
            }
            surface.draw_text(
                "Auto-lifts distant voice clearly",
                &sub_fmt,
                D2D_RECT_F {
                    left: boost_card.left + 12.0,
                    top: boost_card.top + 27.0,
                    right: boost_card.right - 52.0,
                    bottom: boost_card.top + 46.0,
                },
                &ink_muted,
            );
            let boost_sw = D2D_RECT_F {
                left: boost_card.right - 50.0,
                top: boost_card.top + 17.0,
                right: boost_card.right - 10.0,
                bottom: boost_card.top + 39.0,
            };
            draw_switch(surface, boost_sw, data.mic_far_field_boost);
            hits.push((boost_card, PopoverHit::ToggleBoost));
        }
        ActivePopover::Webcam => {
            surface.draw_text("Webcam", &title_fmt, header_rect, &ink_dark);
            draw_switch(surface, toggle_rect, data.webcam_on);

            // Shape selector chips: Rounded (default) / Circle / Rect
            let shape_y = y0 + 36.0;
            let gap = 6.0;
            let chip_w = (x1 - x0 - gap * 2.0) / 3.0;
            for (idx, (label, sh)) in [
                ("Rounded", CameraShape::Rounded),
                ("Circle", CameraShape::Circle),
                ("Rect", CameraShape::Rectangle),
            ]
            .iter()
            .enumerate()
            {
                let cx0 = x0 + idx as f32 * (chip_w + gap);
                let r = D2D_RECT_F {
                    left: cx0,
                    top: shape_y,
                    right: cx0 + chip_w,
                    bottom: shape_y + 28.0,
                };
                draw_chip(surface, r, label, data.camera_shape == *sh, &chip_fmt);
                hits.push((r, PopoverHit::CameraShapeBtn(*sh)));
            }

            // Mirror camera toggle row
            let mirror_y = shape_y + 38.0;
            let mirror_card = D2D_RECT_F {
                left: x0,
                top: mirror_y,
                right: x1,
                bottom: mirror_y + 34.0,
            };
            if let (Ok(bg), Ok(bd)) = (
                surface.brush(color_rgb(248, 250, 252)),
                surface.brush(color_rgb(226, 232, 240)),
            ) {
                surface.fill_rounded_rect(mirror_card, 8.0, &bg);
                surface.draw_rounded_rect(mirror_card, 8.0, 1.0, &bd);
            }
            surface.draw_text(
                "Mirror camera (Horizontal)",
                &body_fmt,
                D2D_RECT_F {
                    left: mirror_card.left + 10.0,
                    top: mirror_card.top,
                    right: mirror_card.right - 52.0,
                    bottom: mirror_card.bottom,
                },
                &ink_dark,
            );
            let mirror_sw = D2D_RECT_F {
                left: mirror_card.right - 48.0,
                top: mirror_card.top + 6.0,
                right: mirror_card.right - 8.0,
                bottom: mirror_card.top + 28.0,
            };
            draw_switch(surface, mirror_sw, data.camera_mirror);
            hits.push((mirror_card, PopoverHit::ToggleCameraMirror));

            let list_y = mirror_y + 44.0;
            if data.webcams.is_empty() {
                surface.draw_text(
                    "No webcam detected on this PC.",
                    &body_fmt,
                    D2D_RECT_F {
                        left: x0,
                        top: list_y + 12.0,
                        right: x1,
                        bottom: list_y + 38.0,
                    },
                    &ink_muted,
                );
            } else {
                for (i, cam) in data.webcams.iter().take(2).enumerate() {
                    let ry = list_y + i as f32 * 34.0;
                    let r = D2D_RECT_F {
                        left: x0,
                        top: ry,
                        right: x1,
                        bottom: ry + 28.0,
                    };
                    let sel = data.selected_webcam == cam.index;
                    let (bg_c, bd_c, fg_c) = if sel {
                        (
                            color_rgb(254, 242, 242),
                            color_rgb(248, 113, 113),
                            color_rgb(185, 28, 28),
                        )
                    } else {
                        (
                            color_rgb(248, 250, 252),
                            color_rgb(226, 232, 240),
                            color_rgb(30, 41, 59),
                        )
                    };
                    if let (Ok(bg), Ok(bd), Ok(fg)) =
                        (surface.brush(bg_c), surface.brush(bd_c), surface.brush(fg_c))
                    {
                        surface.fill_rounded_rect(r, 8.0, &bg);
                        surface.draw_rounded_rect(r, 8.0, 1.0, &bd);
                        let label = if sel {
                            format!("* {}", cam.name)
                        } else {
                            cam.name.clone()
                        };
                        surface.draw_text(
                            &label,
                            &body_fmt,
                            D2D_RECT_F {
                                left: r.left + 10.0,
                                top: r.top,
                                right: r.right - 8.0,
                                bottom: r.bottom,
                            },
                            &fg,
                        );
                    }
                    hits.push((r, PopoverHit::WebcamRow(cam.index)));
                }
            }
        }
    }

    surface.end_draw();
    hits
}

fn draw_switch(surface: &D2dLayeredSurface, rect: D2D_RECT_F, on: bool) {
    let r = (rect.bottom - rect.top) * 0.5;
    let bg_col = if on {
        color_rgb(239, 68, 68)
    } else {
        color_rgb(203, 213, 225)
    };
    if let (Ok(bg), Ok(white)) = (surface.brush(bg_col), surface.brush(color_rgb(255, 255, 255))) {
        surface.fill_rounded_rect(rect, r, &bg);
        let cx = if on { rect.right - r } else { rect.left + r };
        let cy = (rect.top + rect.bottom) * 0.5;
        surface.fill_circle(cx, cy, r - 3.0, &white);
    }
}

fn draw_slider(
    surface: &D2dLayeredSurface,
    left: f32,
    right: f32,
    cy: f32,
    norm: f32,
    enabled: bool,
) {
    let track_h = 6.0;
    let track = D2D_RECT_F {
        left,
        top: cy - track_h * 0.5,
        right,
        bottom: cy + track_h * 0.5,
    };
    let fill_x = left + (right - left) * norm.clamp(0.0, 1.0);
    let fill_rect = D2D_RECT_F {
        left,
        top: track.top,
        right: fill_x.max(left + 3.0),
        bottom: track.bottom,
    };
    let accent = if enabled {
        color_rgb(239, 68, 68)
    } else {
        color_rgb(148, 163, 184)
    };

    if let (Ok(bg), Ok(fg), Ok(white), Ok(bd)) = (
        surface.brush(color_rgb(226, 232, 240)),
        surface.brush(accent),
        surface.brush(color_rgb(255, 255, 255)),
        surface.brush(color_rgb(148, 163, 184)),
    ) {
        surface.fill_rounded_rect(track, 3.0, &bg);
        surface.fill_rounded_rect(fill_rect, 3.0, &fg);
        surface.fill_circle(fill_x, cy, 8.0, &white);
        surface.draw_circle(fill_x, cy, 8.0, 1.8, if enabled { &fg } else { &bd });
    }
}

fn draw_chip(
    surface: &D2dLayeredSurface,
    rect: D2D_RECT_F,
    label: &str,
    active: bool,
    fmt: &windows::Win32::Graphics::DirectWrite::IDWriteTextFormat,
) {
    let (bg_c, bd_c, fg_c) = if active {
        (
            color_rgb(254, 226, 226),
            color_rgb(248, 113, 113),
            color_rgb(185, 28, 28),
        )
    } else {
        (
            color_rgb(241, 245, 249),
            color_rgb(226, 232, 240),
            color_rgb(51, 65, 85),
        )
    };
    if let (Ok(bg), Ok(bd), Ok(fg)) =
        (surface.brush(bg_c), surface.brush(bd_c), surface.brush(fg_c))
    {
        surface.fill_rounded_rect(rect, 8.0, &bg);
        surface.draw_rounded_rect(rect, 8.0, 1.0, &bd);
        surface.draw_text(label, fmt, rect, &fg);
    }
}
