use crate::capture::webcam::WebcamDevice;
use crate::platform::win32::{
    apply_rounded_window_region, exclude_window_from_capture_by_title,
};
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
    pub popover_opened: bool,
}

/// Minimalist pill-shaped floating toolbar: drag from anywhere, 100% English ASCII UI.
pub fn render_toolbar(ui: &mut Ui, state: &mut ToolbarViewState<'_>) -> ToolbarActions {
    let mut actions = ToolbarActions::default();
    ui.style_mut().interaction.selectable_labels = false;

    // Background drag layer spanning the entire toolbar so dragging anywhere moves the bar.
    let full_rect = ui.max_rect();
    let drag_id = ui.id().with("toolbar_drag_anywhere");
    let bg_drag = ui.interact(full_rect, drag_id, Sense::drag());

    let (primary_down, drag_by_motion) = ui.ctx().input(|i| {
        let down = i.pointer.primary_down();
        let moved = down
            && i.pointer.hover_pos().is_some_and(|p| full_rect.contains(p))
            && i.pointer
                .press_origin()
                .zip(i.pointer.interact_pos())
                .is_some_and(|(orig, cur)| orig.distance(cur) > 3.5);
        (down, moved)
    });

    let fired_id = ui.id().with("toolbar_drag_fired");
    let already_fired = ui.data(|d| d.get_temp::<bool>(fired_id).unwrap_or(false));
    if !primary_down {
        if already_fired {
            ui.data_mut(|d| d.insert_temp(fired_id, false));
        }
    } else if !already_fired && (bg_drag.drag_started() || drag_by_motion) {
        ui.data_mut(|d| d.insert_temp(fired_id, true));
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }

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
        if draw_circle_button(ui, 34.0, pause_tip, |painter, center| {
            if !state.is_recording {
                let dot_color = if state.is_counting_down {
                    Color32::from_rgb(245, 158, 11)
                } else {
                    Color32::from_rgb(239, 68, 68)
                };
                painter.circle_filled(center, 7.5, dot_color);
            } else if state.is_paused {
                let pts = vec![
                    Pos2::new(center.x - 4.0, center.y - 6.5),
                    Pos2::new(center.x - 4.0, center.y + 6.5),
                    Pos2::new(center.x + 6.5, center.y),
                ];
                painter.add(egui::Shape::convex_polygon(
                    pts,
                    Color32::from_rgb(31, 41, 55),
                    Stroke::NONE,
                ));
            } else {
                let bar_color = Color32::from_rgb(31, 41, 55);
                painter.rect_filled(
                    Rect::from_center_size(Pos2::new(center.x - 3.5, center.y), Vec2::new(3.2, 12.0)),
                    1.0,
                    bar_color,
                );
                painter.rect_filled(
                    Rect::from_center_size(Pos2::new(center.x + 3.5, center.y), Vec2::new(3.2, 12.0)),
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
        let stop_resp = draw_circle_button(ui, 34.0, stop_tip, |painter, center| {
            let color = if stop_enabled {
                Color32::from_rgb(239, 68, 68)
            } else {
                Color32::from_rgb(248, 113, 113)
            };
            painter.rect_filled(
                Rect::from_center_size(center, Vec2::splat(11.0)),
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
                .font(FontId::monospace(16.0))
                .color(Color32::from_rgb(55, 65, 81)),
        );

        ui.add_space(2.0);

        // 4. Visual drag grip dots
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
        grip_resp.on_hover_text("Drag anywhere to move");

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
            if draw_icon_button(ui, 26.0, &sys_tip, |painter, c| {
                let col = icon_color(sys_on);
                let body = vec![
                    Pos2::new(c.x - 9.0, c.y - 3.5),
                    Pos2::new(c.x - 4.5, c.y - 3.5),
                    Pos2::new(c.x + 1.5, c.y - 8.0),
                    Pos2::new(c.x + 1.5, c.y + 8.0),
                    Pos2::new(c.x - 4.5, c.y + 3.5),
                    Pos2::new(c.x - 9.0, c.y + 3.5),
                ];
                painter.add(egui::Shape::convex_polygon(body, col, Stroke::NONE));
                if sys_on {
                    painter.line_segment(
                        [Pos2::new(c.x + 5.0, c.y - 4.0), Pos2::new(c.x + 5.0, c.y + 4.0)],
                        Stroke::new(2.2_f32, col),
                    );
                    painter.line_segment(
                        [Pos2::new(c.x + 8.5, c.y - 6.5), Pos2::new(c.x + 8.5, c.y + 6.5)],
                        Stroke::new(2.2_f32, col),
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
                "Audio volume settings",
            )
            .clicked()
            {
                if toggle_popover(state.active_popover, ActivePopover::SystemAudio) {
                    actions.popover_opened = true;
                }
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
            if draw_icon_button(ui, 26.0, &mic_tip, |painter, c| {
                let col = icon_color(mic_on);
                painter.circle_filled(Pos2::new(c.x + 2.5, c.y - 3.5), 5.0, col);
                painter.line_segment(
                    [Pos2::new(c.x - 0.5, c.y - 6.5), Pos2::new(c.x + 5.5, c.y - 0.5)],
                    Stroke::new(1.5_f32, Color32::WHITE),
                );
                painter.line_segment(
                    [Pos2::new(c.x - 1.0, c.y + 0.5), Pos2::new(c.x - 6.5, c.y + 7.0)],
                    Stroke::new(2.8_f32, col),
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
                "Mic gain & far-field boost",
            )
            .clicked()
            {
                if toggle_popover(state.active_popover, ActivePopover::Microphone) {
                    actions.popover_opened = true;
                }
            }
        });

        // 7. Webcam button + device selector arrow
        let cam_on = *state.webcam_on;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            if draw_icon_button(
                ui,
                26.0,
                if cam_on { "Webcam: ON" } else { "Webcam: OFF" },
                |painter, c| {
                    let col = icon_color(cam_on);
                    painter.circle_stroke(Pos2::new(c.x, c.y - 1.5), 6.0, Stroke::new(2.2_f32, col));
                    painter.circle_filled(Pos2::new(c.x, c.y - 1.5), 2.6, col);
                    painter.line_segment(
                        [Pos2::new(c.x - 5.0, c.y + 7.0), Pos2::new(c.x + 5.0, c.y + 7.0)],
                        Stroke::new(2.2_f32, col),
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
                if toggle_popover(state.active_popover, ActivePopover::Webcam) {
                    actions.popover_opened = true;
                }
            }
        });

        // 8. Screen Annotation (Pen) button
        let pen_on = *state.annotation_on;
        if draw_icon_button(
            ui,
            26.0,
            if pen_on {
                "Draw: ON (Right-click clear, ESC exit)"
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
                    [Pos2::new(c.x - 5.5, c.y + 5.5), Pos2::new(c.x + 5.5, c.y - 6.5)],
                    Stroke::new(2.8_f32, col),
                );
                painter.line_segment(
                    [Pos2::new(c.x - 6.5, c.y + 7.0), Pos2::new(c.x + 6.0, c.y + 7.0)],
                    Stroke::new(1.8_f32, col),
                );
            },
        )
        .clicked()
        {
            *state.annotation_on = !*state.annotation_on;
        }

        // 9. Minimize (-) button
        if draw_icon_button(ui, 24.0, "Minimize", |painter, c| {
            painter.line_segment(
                [Pos2::new(c.x - 6.0, c.y), Pos2::new(c.x + 6.0, c.y)],
                Stroke::new(2.4_f32, Color32::from_rgb(31, 41, 55)),
            );
        })
        .clicked()
        {
            actions.minimize = true;
        }

        ui.add_space(6.0);
    });

    actions
}

pub struct PopoverResult {
    pub switch_webcam: Option<usize>,
    pub toggle_webcam: bool,
}

/// User-friendly rounded settings popover below the toolbar with toggle switches & quick presets.
pub fn show_settings_popover(
    ctx: &Context,
    active_popover: &mut Option<ActivePopover>,
    popover_had_focus: &mut bool,
    toolbar_outer_rect: Option<Rect>,
    system_audio_on: &mut bool,
    system_volume: &mut f32,
    mic_on: &mut bool,
    mic_gain: &mut f32,
    mic_far_field_boost: &mut bool,
    webcam_on: &mut bool,
    webcams: &[WebcamDevice],
    selected_webcam: &mut usize,
) -> PopoverResult {
    let mut result = PopoverResult {
        switch_webcam: None,
        toggle_webcam: false,
    };

    let Some(kind) = *active_popover else {
        *popover_had_focus = false;
        return result;
    };

    let (pop_w, pop_h, x_offset) = match kind {
        ActivePopover::SystemAudio => (280.0, 148.0, 125.0),
        ActivePopover::Microphone => (304.0, 222.0, 145.0),
        ActivePopover::Webcam => (264.0, 166.0, 185.0),
    };

    let pos = if let Some(r) = toolbar_outer_rect {
        Pos2::new((r.left() + x_offset).max(8.0), r.bottom() + 8.0)
    } else {
        Pos2::new(200.0, 80.0)
    };

    let vp_id = ViewportId::from_hash_of("mirecorder_settings_popover");
    let builder = ViewportBuilder::default()
        .with_title(POPOVER_WINDOW_TITLE)
        .with_decorations(false)
        .with_transparent(false)
        .with_always_on_top()
        .with_resizable(false)
        .with_position(pos)
        .with_inner_size(Vec2::new(pop_w, pop_h));

    let mut close_now = false;

    ctx.show_viewport_immediate(vp_id, builder, |ctx, _| {
        let ppp = ctx.pixels_per_point();
        let _ = exclude_window_from_capture_by_title(POPOVER_WINDOW_TITLE);
        let _ = apply_rounded_window_region(POPOVER_WINDOW_TITLE, (14.0 * ppp).round() as i32);

        let focused = ctx.input(|i| i.viewport().focused.unwrap_or(false));
        if focused {
            *popover_had_focus = true;
        } else if *popover_had_focus {
            close_now = true;
        }

        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            close_now = true;
        }

        // Modern light theme visuals for sliders & buttons
        let mut visuals = egui::Visuals::light();
        visuals.widgets.inactive.bg_fill = Color32::from_rgb(241, 245, 249);
        visuals.widgets.hovered.bg_fill = Color32::from_rgb(226, 232, 240);
        visuals.widgets.active.bg_fill = Color32::from_rgb(239, 68, 68);
        visuals.selection.bg_fill = Color32::from_rgb(239, 68, 68);
        ctx.set_visuals(visuals);

        let frame = egui::Frame::none()
            .fill(Color32::WHITE)
            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(226, 232, 240)))
            .rounding(14.0)
            .inner_margin(egui::Margin::same(14.0));

        egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
            ui.style_mut().spacing.slider_width = pop_w - 92.0;

            match kind {
                ActivePopover::SystemAudio => {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("Screen Audio")
                                .strong()
                                .size(14.0)
                                .color(Color32::from_rgb(15, 23, 42)),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            draw_toggle_switch(ui, system_audio_on);
                        });
                    });

                    ui.add_space(10.0);

                    let mut pct = (*system_volume * 100.0).round();
                    ui.horizontal(|ui| {
                        let slider = egui::Slider::new(&mut pct, 0.0..=200.0)
                            .show_value(false)
                            .trailing_fill(true);
                        if ui.add_enabled(*system_audio_on, slider).changed() {
                            *system_volume = (pct / 100.0).clamp(0.0, 2.0);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                egui::RichText::new(format!("{}%", pct as u32))
                                    .font(FontId::monospace(13.0))
                                    .strong()
                                    .color(Color32::from_rgb(51, 65, 85)),
                            );
                        });
                    });

                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if draw_preset_chip(ui, "Mute", !*system_audio_on).clicked() {
                            *system_audio_on = false;
                        }
                        for (label, val) in [("50%", 0.5_f32), ("100%", 1.0_f32), ("150%", 1.5_f32)] {
                            let active = *system_audio_on && (*system_volume - val).abs() < 0.05;
                            if draw_preset_chip(ui, label, active).clicked() {
                                *system_audio_on = true;
                                *system_volume = val;
                            }
                        }
                    });
                }
                ActivePopover::Microphone => {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("Microphone")
                                .strong()
                                .size(14.0)
                                .color(Color32::from_rgb(15, 23, 42)),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            draw_toggle_switch(ui, mic_on);
                        });
                    });

                    ui.add_space(10.0);

                    let mut pct = (*mic_gain * 100.0).round();
                    ui.horizontal(|ui| {
                        let slider = egui::Slider::new(&mut pct, 0.0..=400.0)
                            .show_value(false)
                            .trailing_fill(true);
                        if ui.add_enabled(*mic_on, slider).changed() {
                            *mic_gain = (pct / 100.0).clamp(0.0, 4.0);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                egui::RichText::new(format!("{}%", pct as u32))
                                    .font(FontId::monospace(13.0))
                                    .strong()
                                    .color(Color32::from_rgb(51, 65, 85)),
                            );
                        });
                    });

                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        for (label, val) in [
                            ("Near", 1.0_f32),
                            ("Normal", 1.5_f32),
                            ("Far", 2.5_f32),
                            ("Room", 3.5_f32),
                        ] {
                            let active = *mic_on && (*mic_gain - val).abs() < 0.15;
                            if draw_preset_chip(ui, label, active).clicked() {
                                *mic_on = true;
                                *mic_gain = val;
                            }
                        }
                    });

                    ui.add_space(10.0);

                    // Soft card for Far-Field Voice Boost
                    egui::Frame::none()
                        .fill(Color32::from_rgb(248, 250, 252))
                        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(226, 232, 240)))
                        .rounding(10.0)
                        .inner_margin(egui::Margin::symmetric(10.0, 8.0))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.label(
                                        egui::RichText::new("Far-Field Voice Boost")
                                            .strong()
                                            .size(12.5)
                                            .color(Color32::from_rgb(30, 41, 59)),
                                    );
                                    ui.label(
                                        egui::RichText::new("Auto-lifts distant speech cleanly")
                                            .size(11.0)
                                            .color(Color32::from_rgb(100, 116, 139)),
                                    );
                                });
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        draw_toggle_switch(ui, mic_far_field_boost);
                                    },
                                );
                            });
                        });
                }
                ActivePopover::Webcam => {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("Webcam")
                                .strong()
                                .size(14.0)
                                .color(Color32::from_rgb(15, 23, 42)),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if draw_toggle_switch(ui, webcam_on).clicked() {
                                result.toggle_webcam = true;
                            }
                        });
                    });

                    ui.add_space(8.0);

                    if webcams.is_empty() {
                        ui.centered_and_justified(|ui| {
                            ui.label(
                                egui::RichText::new("No webcam detected on this PC.")
                                    .size(12.5)
                                    .color(Color32::from_rgb(100, 116, 139)),
                            );
                        });
                    } else {
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 6.0;
                            for cam in webcams {
                                let is_sel = *selected_webcam == cam.index;
                                if draw_device_row(ui, &cam.name, is_sel).clicked() {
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
        *popover_had_focus = false;
    }

    result
}

fn toggle_popover(slot: &mut Option<ActivePopover>, target: ActivePopover) -> bool {
    if *slot == Some(target) {
        *slot = None;
        false
    } else {
        *slot = Some(target);
        true
    }
}

fn draw_toggle_switch(ui: &mut Ui, on: &mut bool) -> Response {
    let desired_size = Vec2::new(38.0, 22.0);
    let (rect, mut resp) = ui.allocate_exact_size(desired_size, Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let how_on = ui.ctx().animate_bool_responsive(resp.id, *on);
    let bg = if *on {
        Color32::from_rgb(239, 68, 68)
    } else {
        Color32::from_rgb(203, 213, 225)
    };
    let radius = rect.height() * 0.5;
    ui.painter().rect_filled(rect, radius, bg);
    let knob_x = egui::lerp((rect.left() + radius)..=(rect.right() - radius), how_on);
    ui.painter().circle_filled(
        Pos2::new(knob_x, rect.center().y),
        radius - 3.0,
        Color32::WHITE,
    );
    resp
}

fn draw_preset_chip(ui: &mut Ui, label: &str, active: bool) -> Response {
    let (bg, fg, border) = if active {
        (
            Color32::from_rgb(254, 226, 226),
            Color32::from_rgb(185, 28, 28),
            Color32::from_rgb(248, 113, 113),
        )
    } else {
        (
            Color32::from_rgb(241, 245, 249),
            Color32::from_rgb(51, 65, 85),
            Color32::from_rgb(226, 232, 240),
        )
    };
    let btn = egui::Button::new(egui::RichText::new(label).size(12.0).color(fg))
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, border))
        .rounding(8.0)
        .min_size(Vec2::new(56.0, 26.0));
    ui.add(btn)
}

fn draw_device_row(ui: &mut Ui, name: &str, selected: bool) -> Response {
    let (bg, fg, border) = if selected {
        (
            Color32::from_rgb(254, 242, 242),
            Color32::from_rgb(185, 28, 28),
            Color32::from_rgb(252, 165, 165),
        )
    } else {
        (
            Color32::from_rgb(248, 250, 252),
            Color32::from_rgb(30, 41, 59),
            Color32::from_rgb(226, 232, 240),
        )
    };
    let text = if selected {
        format!("* {}", name)
    } else {
        name.to_string()
    };
    let btn = egui::Button::new(egui::RichText::new(text).size(12.5).color(fg))
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, border))
        .rounding(8.0)
        .min_size(Vec2::new(ui.available_width(), 30.0));
    ui.add(btn)
}

fn draw_dropdown_arrow(ui: &mut Ui, active: bool, tooltip: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(12.0, 24.0), Sense::click());
    let painter = ui.painter();
    if active || resp.hovered() {
        painter.rect_filled(rect, 4.0, Color32::from_rgb(243, 244, 246));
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
        [Pos2::new(c.x - 8.5, c.y - 8.5), Pos2::new(c.x + 8.5, c.y + 8.5)],
        Stroke::new(2.4_f32, Color32::from_rgb(31, 41, 55)),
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
        size * 0.45,
        bg,
        Stroke::new(1.8_f32, Color32::from_rgb(31, 41, 55)),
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
        painter.rect_filled(rect, 6.0, Color32::from_rgb(243, 244, 246));
    }
    paint_icon(painter, rect.center());
    resp.on_hover_text(tooltip)
}
