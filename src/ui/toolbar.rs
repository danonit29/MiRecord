use crate::capture::webcam::WebcamDevice;
use crate::platform::win32::exclude_window_from_capture_by_title;
use egui::{
    Color32, Context, FontId, Pos2, Rect, Response, Sense, Stroke, Ui, Vec2, ViewportBuilder,
    ViewportCommand, ViewportId,
};

pub const POPOVER_WINDOW_TITLE: &str = "MiRecorder Settings";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ActivePopover {
    SystemAudio,
    Microphone,
    Webcam,
}

pub struct ToolbarViewState<'a> {
    pub is_recording: bool,
    pub is_paused: bool,
    pub is_counting_down: bool,
    pub elapsed_secs: u64,
    pub system_audio_on: &'a mut bool,
    pub system_volume: &'a mut f32,
    pub mic_on: &'a mut bool,
    pub mic_gain: &'a mut f32,
    pub mic_far_field_boost: &'a mut bool,
    pub webcam_on: &'a mut bool,
    pub annotation_on: &'a mut bool,
    pub active_popover: &'a mut Option<ActivePopover>,
}

#[derive(Default)]
pub struct ToolbarActions {
    pub toggle_record_or_pause: bool,
    pub stop_recording: bool,
    pub toggle_webcam: bool,
    pub refresh_webcams: bool,
    pub minimize: bool,
}

/// Minimalist floating toolbar matching the reference design (100% English ASCII UI).
pub fn render_toolbar(ui: &mut Ui, state: &mut ToolbarViewState<'_>) -> ToolbarActions {
    let mut actions = ToolbarActions::default();

    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(8.0, 0.0);
        ui.add_space(6.0);

        // 1. Record / Pause / Resume button
        let pause_tip = if state.is_counting_down {
            "Cancel countdown"
        } else if !state.is_recording {
            "Start recording (3s)"
        } else if state.is_paused {
            "Resume"
        } else {
            "Pause"
        };
        if draw_circle_button(ui, 32.0, pause_tip, |painter, center| {
            if !state.is_recording {
                let dot_color = if state.is_counting_down {
                    Color32::from_rgb(245, 158, 11)
                } else {
                    Color32::from_rgb(239, 68, 68)
                };
                painter.circle_filled(center, 7.0, dot_color);
            } else if state.is_paused {
                let pts = vec![
                    Pos2::new(center.x - 3.5, center.y - 6.0),
                    Pos2::new(center.x - 3.5, center.y + 6.0),
                    Pos2::new(center.x + 6.0, center.y),
                ];
                painter.add(egui::Shape::convex_polygon(
                    pts,
                    Color32::from_rgb(31, 41, 55),
                    Stroke::NONE,
                ));
            } else {
                let bar_color = Color32::from_rgb(31, 41, 55);
                painter.rect_filled(
                    Rect::from_center_size(Pos2::new(center.x - 3.5, center.y), Vec2::new(3.0, 11.0)),
                    1.0,
                    bar_color,
                );
                painter.rect_filled(
                    Rect::from_center_size(Pos2::new(center.x + 3.5, center.y), Vec2::new(3.0, 11.0)),
                    1.0,
                    bar_color,
                );
            }
        })
        .clicked()
        {
            actions.toggle_record_or_pause = true;
        }

        // 2. Stop button (red square)
        let stop_enabled = state.is_recording || state.is_counting_down;
        let stop_tip = if state.is_counting_down {
            "Cancel countdown"
        } else {
            "Stop & Save"
        };
        let stop_resp = draw_circle_button(ui, 32.0, stop_tip, |painter, center| {
            let color = if stop_enabled {
                Color32::from_rgb(239, 68, 68)
            } else {
                Color32::from_rgb(245, 165, 165)
            };
            painter.rect_filled(
                Rect::from_center_size(center, Vec2::splat(10.0)),
                1.5,
                color,
            );
        });
        if stop_enabled && stop_resp.clicked() {
            actions.stop_recording = true;
        }

        ui.add_space(4.0);

        // 3. Timer 00:00:00
        let hrs = state.elapsed_secs / 3600;
        let mins = (state.elapsed_secs % 3600) / 60;
        let secs = state.elapsed_secs % 60;
        let timer_text = format!("{:02}:{:02}:{:02}", hrs, mins, secs);
        ui.label(
            egui::RichText::new(timer_text)
                .font(FontId::monospace(15.0))
                .color(Color32::from_rgb(55, 65, 81)),
        );

        ui.add_space(2.0);

        // 4. Drag grip (dotted pattern)
        let (grip_rect, grip_resp) = ui.allocate_exact_size(Vec2::new(14.0, 28.0), Sense::drag());
        let grip_painter = ui.painter();
        let dot_color = Color32::from_rgb(203, 213, 225);
        for row in 0..6 {
            for col in 0..2 {
                let x = grip_rect.left() + 4.0 + col as f32 * 5.0;
                let y = grip_rect.top() + 3.0 + row as f32 * 4.4;
                grip_painter.circle_filled(Pos2::new(x, y), 1.1, dot_color);
            }
        }
        if grip_resp.drag_started() {
            ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
        }
        grip_resp.on_hover_text("Drag to move");

        // 5. System Audio button + volume dropdown arrow
        let sys_on = *state.system_audio_on;
        let sys_pct = (*state.system_volume * 100.0).round() as u32;
        let sys_tip = if sys_on {
            format!("System Audio: {}%", sys_pct)
        } else {
            "System Audio: Muted".to_string()
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            if draw_icon_button(ui, 24.0, &sys_tip, |painter, c| {
                let col = icon_color(sys_on);
                let body = vec![
                    Pos2::new(c.x - 8.0, c.y - 3.0),
                    Pos2::new(c.x - 4.0, c.y - 3.0),
                    Pos2::new(c.x + 1.0, c.y - 7.0),
                    Pos2::new(c.x + 1.0, c.y + 7.0),
                    Pos2::new(c.x - 4.0, c.y + 3.0),
                    Pos2::new(c.x - 8.0, c.y + 3.0),
                ];
                painter.add(egui::Shape::convex_polygon(body, col, Stroke::NONE));
                if sys_on {
                    painter.line_segment(
                        [Pos2::new(c.x + 4.5, c.y - 3.5), Pos2::new(c.x + 4.5, c.y + 3.5)],
                        Stroke::new(1.8_f32, col),
                    );
                    painter.line_segment(
                        [Pos2::new(c.x + 8.0, c.y - 5.5), Pos2::new(c.x + 8.0, c.y + 5.5)],
                        Stroke::new(1.8_f32, col),
                    );
                } else {
                    draw_slash(painter, c);
                }
            })
            .clicked()
            {
                *state.system_audio_on = !*state.system_audio_on;
            }

            if draw_dropdown_arrow(
                ui,
                *state.active_popover == Some(ActivePopover::SystemAudio),
                "System volume",
            )
            .clicked()
            {
                toggle_popover(state.active_popover, ActivePopover::SystemAudio);
            }
        });

        // 6. Microphone button + gain/boost dropdown arrow
        let mic_on = *state.mic_on;
        let mic_pct = (*state.mic_gain * 100.0).round() as u32;
        let mic_tip = if mic_on {
            if *state.mic_far_field_boost {
                format!("Mic: {}% + Boost", mic_pct)
            } else {
                format!("Mic: {}%", mic_pct)
            }
        } else {
            "Mic: Muted".to_string()
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            if draw_icon_button(ui, 24.0, &mic_tip, |painter, c| {
                let col = icon_color(mic_on);
                painter.circle_filled(Pos2::new(c.x + 2.0, c.y - 3.0), 4.5, col);
                painter.line_segment(
                    [Pos2::new(c.x - 1.0, c.y + 0.5), Pos2::new(c.x - 6.0, c.y + 6.5)],
                    Stroke::new(2.4_f32, col),
                );
                if !mic_on {
                    draw_slash(painter, c);
                }
            })
            .clicked()
            {
                *state.mic_on = !*state.mic_on;
            }

            if draw_dropdown_arrow(
                ui,
                *state.active_popover == Some(ActivePopover::Microphone),
                "Mic gain & boost",
            )
            .clicked()
            {
                toggle_popover(state.active_popover, ActivePopover::Microphone);
            }
        });

        // 7. Webcam button + device selector arrow
        let cam_on = *state.webcam_on;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            if draw_icon_button(
                ui,
                24.0,
                if cam_on { "Webcam: ON" } else { "Webcam: OFF" },
                |painter, c| {
                    let col = icon_color(cam_on);
                    painter.circle_stroke(Pos2::new(c.x, c.y - 1.5), 5.5, Stroke::new(1.8_f32, col));
                    painter.circle_filled(Pos2::new(c.x, c.y - 1.5), 2.2, col);
                    painter.line_segment(
                        [Pos2::new(c.x - 4.5, c.y + 6.5), Pos2::new(c.x + 4.5, c.y + 6.5)],
                        Stroke::new(1.8_f32, col),
                    );
                    if !cam_on {
                        draw_slash(painter, c);
                    }
                },
            )
            .clicked()
            {
                *state.webcam_on = !*state.webcam_on;
                actions.toggle_webcam = true;
            }

            if draw_dropdown_arrow(
                ui,
                *state.active_popover == Some(ActivePopover::Webcam),
                "Select webcam",
            )
            .clicked()
            {
                actions.refresh_webcams = true;
                toggle_popover(state.active_popover, ActivePopover::Webcam);
            }
        });

        // 8. Screen Annotation (Pen) button
        let pen_on = *state.annotation_on;
        if draw_icon_button(
            ui,
            24.0,
            if pen_on {
                "Draw: ON (ESC exit)"
            } else {
                "Draw on screen"
            },
            |painter, c| {
                let col = if pen_on {
                    Color32::from_rgb(220, 38, 38)
                } else {
                    Color32::from_rgb(31, 41, 55)
                };
                painter.line_segment(
                    [Pos2::new(c.x - 5.0, c.y + 5.0), Pos2::new(c.x + 5.0, c.y - 6.0)],
                    Stroke::new(2.2_f32, col),
                );
                painter.line_segment(
                    [Pos2::new(c.x - 6.0, c.y + 6.5), Pos2::new(c.x + 5.0, c.y + 6.5)],
                    Stroke::new(1.5_f32, col),
                );
            },
        )
        .clicked()
        {
            *state.annotation_on = !*state.annotation_on;
        }

        // 9. Minimize (-) button
        if draw_icon_button(ui, 22.0, "Minimize", |painter, c| {
            painter.line_segment(
                [Pos2::new(c.x - 5.5, c.y), Pos2::new(c.x + 5.5, c.y)],
                Stroke::new(2.0_f32, Color32::from_rgb(31, 41, 55)),
            );
        })
        .clicked()
        {
            actions.minimize = true;
        }

        ui.add_space(4.0);
    });

    actions
}

pub struct PopoverResult {
    pub switch_webcam: Option<usize>,
}

/// Separate child viewport popover below the toolbar so sliders & menus are never clipped by the 48px bar.
pub fn show_settings_popover(
    ctx: &Context,
    active_popover: &mut Option<ActivePopover>,
    toolbar_outer_rect: Option<Rect>,
    system_audio_on: &mut bool,
    system_volume: &mut f32,
    mic_on: &mut bool,
    mic_gain: &mut f32,
    mic_far_field_boost: &mut bool,
    webcams: &[WebcamDevice],
    selected_webcam: &mut usize,
) -> PopoverResult {
    let mut result = PopoverResult {
        switch_webcam: None,
    };

    let Some(kind) = *active_popover else {
        return result;
    };

    let (pop_w, pop_h, x_offset) = match kind {
        ActivePopover::SystemAudio => (250.0, 122.0, 130.0),
        ActivePopover::Microphone => (270.0, 168.0, 165.0),
        ActivePopover::Webcam => (240.0, 136.0, 190.0),
    };

    let pos = if let Some(r) = toolbar_outer_rect {
        Pos2::new((r.left() + x_offset).max(8.0), r.bottom() + 6.0)
    } else {
        Pos2::new(200.0, 80.0)
    };

    let vp_id = ViewportId::from_hash_of("mirecorder_settings_popover");
    let builder = ViewportBuilder::default()
        .with_title(POPOVER_WINDOW_TITLE)
        .with_decorations(false)
        .with_always_on_top()
        .with_resizable(false)
        .with_position(pos)
        .with_inner_size(Vec2::new(pop_w, pop_h));

    let mut close_now = false;

    ctx.show_viewport_immediate(vp_id, builder, |ctx, _| {
        let _ = exclude_window_from_capture_by_title(POPOVER_WINDOW_TITLE);

        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            close_now = true;
        }

        let frame = egui::Frame::none()
            .fill(Color32::WHITE)
            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(203, 213, 225)))
            .rounding(6.0)
            .inner_margin(egui::Margin::same(10.0));

        egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
            ui.visuals_mut().override_text_color = Some(Color32::from_rgb(31, 41, 55));

            match kind {
                ActivePopover::SystemAudio => {
                    ui.horizontal(|ui| {
                        ui.strong("System Audio");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("X").clicked() {
                                close_now = true;
                            }
                        });
                    });
                    ui.separator();
                    ui.checkbox(system_audio_on, "Record screen audio");
                    ui.add_space(4.0);
                    let mut pct = (*system_volume * 100.0).round();
                    ui.horizontal(|ui| {
                        ui.label("Volume:");
                        if ui
                            .add(egui::Slider::new(&mut pct, 0.0..=200.0).suffix("%"))
                            .changed()
                        {
                            *system_volume = (pct / 100.0).clamp(0.0, 2.0);
                        }
                    });
                    ui.add_space(2.0);
                    if ui.small_button("Reset 100%").clicked() {
                        *system_volume = 1.0;
                    }
                }
                ActivePopover::Microphone => {
                    ui.horizontal(|ui| {
                        ui.strong("Microphone & Far-Field Boost");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("X").clicked() {
                                close_now = true;
                            }
                        });
                    });
                    ui.separator();
                    ui.checkbox(mic_on, "Record microphone");
                    ui.add_space(4.0);
                    let mut pct = (*mic_gain * 100.0).round();
                    ui.horizontal(|ui| {
                        ui.label("Mic Gain:");
                        if ui
                            .add(egui::Slider::new(&mut pct, 0.0..=400.0).suffix("%"))
                            .changed()
                        {
                            *mic_gain = (pct / 100.0).clamp(0.0, 4.0);
                        }
                    });
                    ui.add_space(4.0);
                    ui.checkbox(mic_far_field_boost, "Far-Field Voice Boost (Auto Gain)");
                    ui.label(
                        egui::RichText::new("Amplifies distant voice clearly without clipping.")
                            .size(11.0)
                            .color(Color32::from_rgb(107, 114, 128)),
                    );
                    ui.add_space(2.0);
                    if ui.small_button("Reset 150%").clicked() {
                        *mic_gain = 1.5;
                        *mic_far_field_boost = true;
                    }
                }
                ActivePopover::Webcam => {
                    ui.horizontal(|ui| {
                        ui.strong("Select Webcam");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("X").clicked() {
                                close_now = true;
                            }
                        });
                    });
                    ui.separator();
                    if webcams.is_empty() {
                        ui.label("No webcam detected.");
                    } else {
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            for cam in webcams {
                                let is_sel = *selected_webcam == cam.index;
                                if ui.selectable_label(is_sel, &cam.name).clicked() {
                                    *selected_webcam = cam.index;
                                    result.switch_webcam = Some(cam.index);
                                    close_now = true;
                                }
                            }
                        });
                    }
                }
            }
        });
    });

    if close_now {
        *active_popover = None;
    }

    result
}

fn toggle_popover(slot: &mut Option<ActivePopover>, target: ActivePopover) {
    if *slot == Some(target) {
        *slot = None;
    } else {
        *slot = Some(target);
    }
}

fn draw_dropdown_arrow(ui: &mut Ui, active: bool, tooltip: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(11.0, 24.0), Sense::click());
    let painter = ui.painter();
    if active || resp.hovered() {
        painter.rect_filled(rect, 3.0, Color32::from_rgb(243, 244, 246));
    }
    let ac = rect.center();
    let tri = vec![
        Pos2::new(ac.x - 3.0, ac.y - 1.0),
        Pos2::new(ac.x + 3.0, ac.y - 1.0),
        Pos2::new(ac.x, ac.y + 2.5),
    ];
    painter.add(egui::Shape::convex_polygon(
        tri,
        if active {
            Color32::from_rgb(239, 68, 68)
        } else {
            Color32::from_rgb(55, 65, 81)
        },
        Stroke::NONE,
    ));
    resp.on_hover_text(tooltip)
}

fn icon_color(active: bool) -> Color32 {
    if active {
        Color32::from_rgb(31, 41, 55)
    } else {
        Color32::from_rgb(107, 114, 128)
    }
}

fn draw_slash(painter: &egui::Painter, c: Pos2) {
    painter.line_segment(
        [Pos2::new(c.x - 8.0, c.y - 8.0), Pos2::new(c.x + 8.0, c.y + 8.0)],
        Stroke::new(2.0_f32, Color32::from_rgb(31, 41, 55)),
    );
}

fn draw_circle_button(
    ui: &mut Ui,
    size: f32,
    tooltip: &str,
    paint_icon: impl FnOnce(&egui::Painter, Pos2),
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let painter = ui.painter();
    let center = rect.center();
    let bg = if resp.hovered() {
        Color32::from_rgb(243, 244, 246)
    } else {
        Color32::WHITE
    };
    painter.circle(
        center,
        size * 0.46,
        bg,
        Stroke::new(1.4_f32, Color32::from_rgb(31, 41, 55)),
    );
    paint_icon(painter, center);
    resp.on_hover_text(tooltip)
}

fn draw_icon_button(
    ui: &mut Ui,
    size: f32,
    tooltip: &str,
    paint_icon: impl FnOnce(&egui::Painter, Pos2),
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let painter = ui.painter();
    if resp.hovered() {
        painter.rect_filled(rect, 4.0, Color32::from_rgb(243, 244, 246));
    }
    paint_icon(painter, rect.center());
    resp.on_hover_text(tooltip)
}
