use crate::encoder::probe::EncoderCapabilities;
use crate::platform::d2d::{color_rgb, color_rgba, snap_to_pixel, D2dLayeredSurface};
use crate::platform::picker::OpenWindowInfo;
use crate::storage::config::{EncodingEngine, QualityPreset, RecordingMode, VideoCodec};
use std::path::PathBuf;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
};

pub const CTX_SHADOW_PAD: f32 = 8.0;
pub const CTX_MENU_W: f32 = 256.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ContextMenuPage {
    Root,
    RecordingMode,
    WindowList,
    EncodingEngine,
    VideoQuality,
    RecentRecordings,
    DrawingTools,
    About,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ContextMenuAction {
    StartRecording,
    PauseOrResume,
    StopRecording,
    OpenOutputFolder,
    OpenRecent(usize),
    Navigate(ContextMenuPage),
    SetRecordingMode(RecordingMode),
    SelectOpenWindow(usize),
    SetEncodingEngine(EncodingEngine),
    SetVideoCodec(VideoCodec),
    SetVideoFps(u32),
    SetQualityPreset(QualityPreset),
    ToggleDrawMode,
    ClearDrawings,
    ToggleAlwaysOnTop,
    ExitApp,
}

pub struct ContextMenuData<'a> {
    pub page: ContextMenuPage,
    pub is_recording: bool,
    pub is_paused: bool,
    pub always_on_top: bool,
    pub annotation_on: bool,
    pub recording_mode: RecordingMode,
    pub encoding_engine: EncodingEngine,
    pub video_codec: VideoCodec,
    pub video_fps: u32,
    pub quality_preset: QualityPreset,
    pub caps: &'a EncoderCapabilities,
    pub recent_recordings: &'a [PathBuf],
    pub open_windows: &'a [OpenWindowInfo],
    pub hovered_idx: Option<usize>,
}

enum MenuRowKind {
    Action {
        label: String,
        right_hint: Option<String>,
        checked: bool,
        disabled: bool,
        is_danger: bool,
        has_arrow: bool,
        action: ContextMenuAction,
    },
    Separator,
    Header(String),
}

fn build_rows(data: &ContextMenuData<'_>) -> Vec<MenuRowKind> {
    match data.page {
        ContextMenuPage::Root => {
            let mut rows = Vec::new();
            if data.is_recording {
                rows.push(MenuRowKind::Action {
                    label: if data.is_paused {
                        "Resume Recording".to_string()
                    } else {
                        "Pause Recording".to_string()
                    },
                    right_hint: None,
                    checked: false,
                    disabled: false,
                    is_danger: false,
                    has_arrow: false,
                    action: ContextMenuAction::PauseOrResume,
                });
                rows.push(MenuRowKind::Action {
                    label: "Stop Recording".to_string(),
                    right_hint: Some("F9".to_string()),
                    checked: false,
                    disabled: false,
                    is_danger: true,
                    has_arrow: false,
                    action: ContextMenuAction::StopRecording,
                });
            } else {
                rows.push(MenuRowKind::Action {
                    label: "Start Recording".to_string(),
                    right_hint: Some("F9".to_string()),
                    checked: false,
                    disabled: false,
                    is_danger: false,
                    has_arrow: false,
                    action: ContextMenuAction::StartRecording,
                });
            }

            rows.push(MenuRowKind::Action {
                label: "Open Output Folder".to_string(),
                right_hint: None,
                checked: false,
                disabled: false,
                is_danger: false,
                has_arrow: false,
                action: ContextMenuAction::OpenOutputFolder,
            });
            rows.push(MenuRowKind::Action {
                label: "Recent Recordings".to_string(),
                right_hint: None,
                checked: false,
                disabled: false,
                is_danger: false,
                has_arrow: true,
                action: ContextMenuAction::Navigate(ContextMenuPage::RecentRecordings),
            });
            rows.push(MenuRowKind::Separator);
            rows.push(MenuRowKind::Action {
                label: "Recording Mode".to_string(),
                right_hint: Some(data.recording_mode.as_str().to_string()),
                checked: false,
                disabled: data.is_recording,
                is_danger: false,
                has_arrow: true,
                action: ContextMenuAction::Navigate(ContextMenuPage::RecordingMode),
            });
            rows.push(MenuRowKind::Action {
                label: "Encoding Engine".to_string(),
                right_hint: Some(match data.encoding_engine {
                    EncodingEngine::Auto => "Auto".to_string(),
                    EncodingEngine::Gpu => "GPU".to_string(),
                    EncodingEngine::Cpu => "CPU".to_string(),
                }),
                checked: false,
                disabled: data.is_recording,
                is_danger: false,
                has_arrow: true,
                action: ContextMenuAction::Navigate(ContextMenuPage::EncodingEngine),
            });
            rows.push(MenuRowKind::Action {
                label: "Video Quality".to_string(),
                right_hint: Some(format!("{} {}fps", data.video_codec.as_str().to_uppercase(), data.video_fps)),
                checked: false,
                disabled: data.is_recording,
                is_danger: false,
                has_arrow: true,
                action: ContextMenuAction::Navigate(ContextMenuPage::VideoQuality),
            });
            rows.push(MenuRowKind::Action {
                label: "Drawing Tools".to_string(),
                right_hint: None,
                checked: data.annotation_on,
                disabled: false,
                is_danger: false,
                has_arrow: true,
                action: ContextMenuAction::Navigate(ContextMenuPage::DrawingTools),
            });
            rows.push(MenuRowKind::Separator);
            rows.push(MenuRowKind::Action {
                label: "Always on Top".to_string(),
                right_hint: None,
                checked: data.always_on_top,
                disabled: false,
                is_danger: false,
                has_arrow: false,
                action: ContextMenuAction::ToggleAlwaysOnTop,
            });
            rows.push(MenuRowKind::Action {
                label: "About MiRecord".to_string(),
                right_hint: None,
                checked: false,
                disabled: false,
                is_danger: false,
                has_arrow: true,
                action: ContextMenuAction::Navigate(ContextMenuPage::About),
            });
            rows.push(MenuRowKind::Separator);
            rows.push(MenuRowKind::Action {
                label: "Exit".to_string(),
                right_hint: None,
                checked: false,
                disabled: false,
                is_danger: true,
                has_arrow: false,
                action: ContextMenuAction::ExitApp,
            });
            rows
        }
        ContextMenuPage::RecordingMode => vec![
            MenuRowKind::Action {
                label: "← Recording Mode".to_string(),
                right_hint: None,
                checked: false,
                disabled: false,
                is_danger: false,
                has_arrow: false,
                action: ContextMenuAction::Navigate(ContextMenuPage::Root),
            },
            MenuRowKind::Separator,
            MenuRowKind::Action {
                label: "Full Screen".to_string(),
                right_hint: None,
                checked: data.recording_mode == RecordingMode::FullScreen,
                disabled: data.is_recording,
                is_danger: false,
                has_arrow: false,
                action: ContextMenuAction::SetRecordingMode(RecordingMode::FullScreen),
            },
            MenuRowKind::Action {
                label: "Window".to_string(),
                right_hint: Some("List".to_string()),
                checked: data.recording_mode == RecordingMode::Window,
                disabled: data.is_recording,
                is_danger: false,
                has_arrow: true,
                action: ContextMenuAction::Navigate(ContextMenuPage::WindowList),
            },
            MenuRowKind::Action {
                label: "Custom Region".to_string(),
                right_hint: Some("Drag".to_string()),
                checked: data.recording_mode == RecordingMode::Region,
                disabled: data.is_recording,
                is_danger: false,
                has_arrow: false,
                action: ContextMenuAction::SetRecordingMode(RecordingMode::Region),
            },
        ],
        ContextMenuPage::WindowList => {
            let mut rows = vec![
                MenuRowKind::Action {
                    label: "← Select Window".to_string(),
                    right_hint: None,
                    checked: false,
                    disabled: false,
                    is_danger: false,
                    has_arrow: false,
                    action: ContextMenuAction::Navigate(ContextMenuPage::RecordingMode),
                },
                MenuRowKind::Separator,
            ];
            if data.open_windows.is_empty() {
                rows.push(MenuRowKind::Header("Không có cửa sổ nào đang mở".to_string()));
            } else {
                for (i, w) in data.open_windows.iter().take(10).enumerate() {
                    let short_title: String = if w.title.chars().count() > 26 {
                        format!("{}…", w.title.chars().take(25).collect::<String>())
                    } else {
                        w.title.clone()
                    };
                    rows.push(MenuRowKind::Action {
                        label: short_title,
                        right_hint: Some(format!("{}×{}", w.width, w.height)),
                        checked: false,
                        disabled: data.is_recording,
                        is_danger: false,
                        has_arrow: false,
                        action: ContextMenuAction::SelectOpenWindow(i),
                    });
                }
            }
            rows
        }
        ContextMenuPage::EncodingEngine => vec![
            MenuRowKind::Action {
                label: "← Encoding Engine".to_string(),
                right_hint: None,
                checked: false,
                disabled: false,
                is_danger: false,
                has_arrow: false,
                action: ContextMenuAction::Navigate(ContextMenuPage::Root),
            },
            MenuRowKind::Separator,
            MenuRowKind::Action {
                label: EncodingEngine::Auto.label().to_string(),
                right_hint: None,
                checked: data.encoding_engine == EncodingEngine::Auto,
                disabled: data.is_recording,
                is_danger: false,
                has_arrow: false,
                action: ContextMenuAction::SetEncodingEngine(EncodingEngine::Auto),
            },
            MenuRowKind::Action {
                label: EncodingEngine::Gpu.label().to_string(),
                right_hint: if data.caps.has_hw_h264 {
                    Some("Ready".to_string())
                } else {
                    Some("N/A".to_string())
                },
                checked: data.encoding_engine == EncodingEngine::Gpu,
                disabled: data.is_recording || !data.caps.has_hw_h264,
                is_danger: false,
                has_arrow: false,
                action: ContextMenuAction::SetEncodingEngine(EncodingEngine::Gpu),
            },
            MenuRowKind::Action {
                label: EncodingEngine::Cpu.label().to_string(),
                right_hint: None,
                checked: data.encoding_engine == EncodingEngine::Cpu,
                disabled: data.is_recording,
                is_danger: false,
                has_arrow: false,
                action: ContextMenuAction::SetEncodingEngine(EncodingEngine::Cpu),
            },
        ],
        ContextMenuPage::VideoQuality => {
            let hevc_ok = data.caps.supports_codec(VideoCodec::Hevc, data.encoding_engine);
            let av1_ok = data.caps.supports_codec(VideoCodec::Av1, data.encoding_engine);
            vec![
                MenuRowKind::Action {
                    label: "← Video Quality".to_string(),
                    right_hint: None,
                    checked: false,
                    disabled: false,
                    is_danger: false,
                    has_arrow: false,
                    action: ContextMenuAction::Navigate(ContextMenuPage::Root),
                },
                MenuRowKind::Separator,
                MenuRowKind::Header("Codec".to_string()),
                MenuRowKind::Action {
                    label: VideoCodec::H264.label().to_string(),
                    right_hint: None,
                    checked: data.video_codec == VideoCodec::H264,
                    disabled: data.is_recording,
                    is_danger: false,
                    has_arrow: false,
                    action: ContextMenuAction::SetVideoCodec(VideoCodec::H264),
                },
                MenuRowKind::Action {
                    label: VideoCodec::Hevc.label().to_string(),
                    right_hint: if hevc_ok { None } else { Some("N/A".to_string()) },
                    checked: data.video_codec == VideoCodec::Hevc,
                    disabled: data.is_recording || !hevc_ok,
                    is_danger: false,
                    has_arrow: false,
                    action: ContextMenuAction::SetVideoCodec(VideoCodec::Hevc),
                },
                MenuRowKind::Action {
                    label: VideoCodec::Av1.label().to_string(),
                    right_hint: if av1_ok { None } else { Some("N/A".to_string()) },
                    checked: data.video_codec == VideoCodec::Av1,
                    disabled: data.is_recording || !av1_ok,
                    is_danger: false,
                    has_arrow: false,
                    action: ContextMenuAction::SetVideoCodec(VideoCodec::Av1),
                },
                MenuRowKind::Separator,
                MenuRowKind::Header("Size & Quality (VBR)".to_string()),
                MenuRowKind::Action {
                    label: QualityPreset::Compact.label().to_string(),
                    right_hint: None,
                    checked: data.quality_preset == QualityPreset::Compact,
                    disabled: data.is_recording,
                    is_danger: false,
                    has_arrow: false,
                    action: ContextMenuAction::SetQualityPreset(QualityPreset::Compact),
                },
                MenuRowKind::Action {
                    label: QualityPreset::Auto.label().to_string(),
                    right_hint: None,
                    checked: data.quality_preset == QualityPreset::Auto,
                    disabled: data.is_recording,
                    is_danger: false,
                    has_arrow: false,
                    action: ContextMenuAction::SetQualityPreset(QualityPreset::Auto),
                },
                MenuRowKind::Action {
                    label: QualityPreset::High.label().to_string(),
                    right_hint: None,
                    checked: data.quality_preset == QualityPreset::High,
                    disabled: data.is_recording,
                    is_danger: false,
                    has_arrow: false,
                    action: ContextMenuAction::SetQualityPreset(QualityPreset::High),
                },
                MenuRowKind::Separator,
                MenuRowKind::Header("Frame Rate".to_string()),
                MenuRowKind::Action {
                    label: "60 FPS (Smooth)".to_string(),
                    right_hint: None,
                    checked: data.video_fps == 60,
                    disabled: data.is_recording,
                    is_danger: false,
                    has_arrow: false,
                    action: ContextMenuAction::SetVideoFps(60),
                },
                MenuRowKind::Action {
                    label: "30 FPS (Compact)".to_string(),
                    right_hint: None,
                    checked: data.video_fps == 30,
                    disabled: data.is_recording,
                    is_danger: false,
                    has_arrow: false,
                    action: ContextMenuAction::SetVideoFps(30),
                },
            ]
        }
        ContextMenuPage::RecentRecordings => {
            let mut rows = vec![
                MenuRowKind::Action {
                    label: "← Recent Recordings".to_string(),
                    right_hint: None,
                    checked: false,
                    disabled: false,
                    is_danger: false,
                    has_arrow: false,
                    action: ContextMenuAction::Navigate(ContextMenuPage::Root),
                },
                MenuRowKind::Separator,
            ];
            if data.recent_recordings.is_empty() {
                rows.push(MenuRowKind::Header("Chưa có video nào".to_string()));
            } else {
                for (i, p) in data.recent_recordings.iter().take(7).enumerate() {
                    let name = p
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("recording.mp4")
                        .to_string();
                    rows.push(MenuRowKind::Action {
                        label: name,
                        right_hint: None,
                        checked: false,
                        disabled: false,
                        is_danger: false,
                        has_arrow: false,
                        action: ContextMenuAction::OpenRecent(i),
                    });
                }
            }
            rows
        }
        ContextMenuPage::DrawingTools => vec![
            MenuRowKind::Action {
                label: "← Drawing Tools".to_string(),
                right_hint: None,
                checked: false,
                disabled: false,
                is_danger: false,
                has_arrow: false,
                action: ContextMenuAction::Navigate(ContextMenuPage::Root),
            },
            MenuRowKind::Separator,
            MenuRowKind::Action {
                label: if data.annotation_on {
                    "Disable Live Draw".to_string()
                } else {
                    "Enable Live Draw".to_string()
                },
                right_hint: Some("ESC".to_string()),
                checked: data.annotation_on,
                disabled: false,
                is_danger: false,
                has_arrow: false,
                action: ContextMenuAction::ToggleDrawMode,
            },
            MenuRowKind::Action {
                label: "Clear All Annotations".to_string(),
                right_hint: None,
                checked: false,
                disabled: false,
                is_danger: true,
                has_arrow: false,
                action: ContextMenuAction::ClearDrawings,
            },
        ],
        ContextMenuPage::About => vec![
            MenuRowKind::Action {
                label: "← About MiRecord".to_string(),
                right_hint: None,
                checked: false,
                disabled: false,
                is_danger: false,
                has_arrow: false,
                action: ContextMenuAction::Navigate(ContextMenuPage::Root),
            },
            MenuRowKind::Separator,
            MenuRowKind::Header("MiRecord v1.0".to_string()),
        ],
    }
}

pub fn context_menu_logical_size(data: &ContextMenuData<'_>) -> (i32, i32) {
    let rows = build_rows(data);
    let mut h = 16.0_f32;
    for r in &rows {
        h += match r {
            MenuRowKind::Action { .. } => 30.0,
            MenuRowKind::Separator => 9.0,
            MenuRowKind::Header(_) => 22.0,
        };
    }
    let w = (CTX_MENU_W + CTX_SHADOW_PAD * 2.0).ceil() as i32;
    let total_h = (h + CTX_SHADOW_PAD * 2.0).ceil() as i32;
    (w, total_h)
}

pub fn render_context_menu(
    surface: &D2dLayeredSurface,
    data: &ContextMenuData<'_>,
) -> Vec<(D2D_RECT_F, ContextMenuAction)> {
    let mut hits = Vec::new();
    if surface.begin_draw().is_err() {
        return hits;
    }

    let s = surface.dpi_scale;
    let rows = build_rows(data);
    let (total_w, total_h) = context_menu_logical_size(data);
    let card = D2D_RECT_F {
        left: CTX_SHADOW_PAD,
        top: CTX_SHADOW_PAD,
        right: total_w as f32 - CTX_SHADOW_PAD,
        bottom: total_h as f32 - CTX_SHADOW_PAD,
    };

    surface.draw_soft_shadow(card, 12.0);
    if let (Ok(bg), Ok(border)) = (
        surface.brush(color_rgb(252, 252, 253)),
        surface.brush(color_rgba(24, 24, 27, 0.12)),
    ) {
        surface.fill_rounded_rect(card, 12.0, &bg);
        surface.draw_rounded_rect(card, 12.0, 1.0, &border);
    }

    let Ok(ink) = surface.brush(color_rgb(24, 24, 27)) else {
        surface.end_draw();
        return hits;
    };
    let Ok(muted) = surface.brush(color_rgb(120, 125, 135)) else {
        surface.end_draw();
        return hits;
    };
    let Ok(disabled_b) = surface.brush(color_rgb(175, 180, 190)) else {
        surface.end_draw();
        return hits;
    };
    let Ok(danger_b) = surface.brush(color_rgb(220, 38, 38)) else {
        surface.end_draw();
        return hits;
    };
    let Ok(hover_bg) = surface.brush(color_rgba(24, 24, 27, 0.06)) else {
        surface.end_draw();
        return hits;
    };
    let Ok(sep_b) = surface.brush(color_rgba(24, 24, 27, 0.08)) else {
        surface.end_draw();
        return hits;
    };
    let Ok(accent_b) = surface.brush(color_rgb(37, 99, 235)) else {
        surface.end_draw();
        return hits;
    };

    let Ok(fmt_main) = surface.text_format(
        "Segoe UI",
        13.0,
        DWRITE_FONT_WEIGHT_NORMAL,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    ) else {
        surface.end_draw();
        return hits;
    };
    let Ok(fmt_bold) = surface.text_format(
        "Segoe UI",
        12.5,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    ) else {
        surface.end_draw();
        return hits;
    };
    let Ok(fmt_right) = surface.text_format(
        "Segoe UI",
        11.5,
        DWRITE_FONT_WEIGHT_NORMAL,
        DWRITE_TEXT_ALIGNMENT_TRAILING,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    ) else {
        surface.end_draw();
        return hits;
    };

    let mut y = card.top + 8.0;

    for row in rows {
        match row {
            MenuRowKind::Separator => {
                let sy = snap_to_pixel(y + 4.5, s);
                surface.draw_line(card.left + 12.0, sy, card.right - 12.0, sy, 1.0, &sep_b);
                y += 9.0;
            }
            MenuRowKind::Header(text) => {
                let rc = D2D_RECT_F {
                    left: card.left + 14.0,
                    top: y,
                    right: card.right - 14.0,
                    bottom: y + 22.0,
                };
                surface.draw_text(&text, &fmt_bold, rc, &muted);
                y += 22.0;
            }
            MenuRowKind::Action {
                label,
                right_hint,
                checked,
                disabled,
                is_danger,
                has_arrow,
                action,
            } => {
                let row_rc = D2D_RECT_F {
                    left: card.left + 6.0,
                    top: y,
                    right: card.right - 6.0,
                    bottom: y + 30.0,
                };

                let hit_idx = hits.len();
                let is_hovered = !disabled && data.hovered_idx == Some(hit_idx);
                if is_hovered {
                    surface.fill_rounded_rect(row_rc, 7.0, &hover_bg);
                }

                let text_brush = if disabled {
                    &disabled_b
                } else if is_danger {
                    &danger_b
                } else {
                    &ink
                };

                if checked {
                    let chk_rc = D2D_RECT_F {
                        left: row_rc.left + 8.0,
                        top: row_rc.top,
                        right: row_rc.left + 24.0,
                        bottom: row_rc.bottom,
                    };
                    surface.draw_text("✓", &fmt_bold, chk_rc, &accent_b);
                }

                let label_rc = D2D_RECT_F {
                    left: row_rc.left + 26.0,
                    top: row_rc.top,
                    right: row_rc.right - 26.0,
                    bottom: row_rc.bottom,
                };
                surface.draw_text(&label, &fmt_main, label_rc, text_brush);

                if let Some(hint) = right_hint {
                    let right_pad = if has_arrow { 22.0 } else { 10.0 };
                    let hint_rc = D2D_RECT_F {
                        left: row_rc.left + 100.0,
                        top: row_rc.top,
                        right: row_rc.right - right_pad,
                        bottom: row_rc.bottom,
                    };
                    surface.draw_text(&hint, &fmt_right, hint_rc, &muted);
                }

                if has_arrow {
                    let arr_rc = D2D_RECT_F {
                        left: row_rc.right - 20.0,
                        top: row_rc.top,
                        right: row_rc.right - 8.0,
                        bottom: row_rc.bottom,
                    };
                    surface.draw_text("›", &fmt_right, arr_rc, &muted);
                }

                if !disabled {
                    hits.push((row_rc, action));
                }
                y += 30.0;
            }
        }
    }

    surface.end_draw();
    hits
}
