use crate::capture::webcam::WebcamDevice;
use egui::{
    Align2, Color32, FontId, Pos2, Rect, Response, Sense, Stroke, Ui, Vec2, ViewportCommand,
};

pub struct ToolbarViewState<'a> {
    pub is_recording: bool,
    pub is_paused: bool,
    pub elapsed_secs: u64,
    pub system_audio_on: &'a mut bool,
    pub mic_on: &'a mut bool,
    pub webcam_on: &'a mut bool,
    pub annotation_on: &'a mut bool,
    pub webcams: &'a [WebcamDevice],
    pub selected_webcam: &'a mut usize,
}

#[derive(Default)]
pub struct ToolbarActions {
    pub toggle_record_or_pause: bool,
    pub stop_recording: bool,
    pub toggle_webcam: bool,
    pub switch_webcam: Option<usize>,
    pub refresh_webcams: bool,
    pub minimize: bool,
}

/// Vẽ thanh điều khiển nổi tối giản đúng theo giao diện mẫu.
pub fn render_toolbar(ui: &mut Ui, state: &mut ToolbarViewState<'_>) -> ToolbarActions {
    let mut actions = ToolbarActions::default();

    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(10.0, 0.0);
        ui.add_space(6.0);

        // 1. Nút tròn Record / Pause / Resume
        let pause_tip = if !state.is_recording {
            "Bắt đầu quay màn hình"
        } else if state.is_paused {
            "Tiếp tục quay"
        } else {
            "Tạm dừng quay"
        };
        if draw_circle_button(ui, 32.0, pause_tip, |painter, center| {
            if !state.is_recording {
                // Chấm đỏ Record
                painter.circle_filled(center, 7.0, Color32::from_rgb(239, 68, 68));
            } else if state.is_paused {
                // Icon Play (Resume)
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
                // Icon Pause (||)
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

        // 2. Nút tròn Stop (ô vuông đỏ)
        let stop_enabled = state.is_recording;
        let stop_resp = draw_circle_button(ui, 32.0, "Dừng & tự động lưu vào Videos\\MiRecorder", |painter, center| {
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

        // 3. Bộ đếm thời gian 00:00:00
        let hrs = state.elapsed_secs / 3600;
        let mins = (state.elapsed_secs % 3600) / 60;
        let secs = state.elapsed_secs % 60;
        let timer_text = format!("{:02}:{:02}:{:02}", hrs, mins, secs);
        ui.label(
            egui::RichText::new(timer_text)
                .font(FontId::monospace(15.0))
                .color(Color32::from_rgb(55, 65, 81)),
        );

        ui.add_space(4.0);

        // 4. Grip kéo di chuyển thanh toolbar (lưới chấm xám nhạt)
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
        grip_resp.on_hover_text("Kéo để di chuyển thanh công cụ");

        // 5. Nút Loa (System Audio)
        let sys_on = *state.system_audio_on;
        if draw_icon_button(ui, 24.0, if sys_on { "Âm thanh hệ thống: BẬT" } else { "Âm thanh hệ thống: TẮT" }, |painter, c| {
            let col = icon_color(sys_on);
            // Thân loa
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
                // Sóng âm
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

        // 6. Nút Microphone
        let mic_on = *state.mic_on;
        if draw_icon_button(ui, 24.0, if mic_on { "Micro: BẬT" } else { "Micro: TẮT" }, |painter, c| {
            let col = icon_color(mic_on);
            // Đầu micro
            painter.circle_filled(Pos2::new(c.x + 2.0, c.y - 3.0), 4.5, col);
            // Thân chéo của micro giống ảnh mẫu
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

        // 7. Nút Webcam + mũi tên chọn thiết bị
        let cam_on = *state.webcam_on;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 1.0;
            if draw_icon_button(ui, 24.0, if cam_on { "Webcam: BẬT" } else { "Webcam: TẮT" }, |painter, c| {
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
            })
            .clicked()
            {
                *state.webcam_on = !*state.webcam_on;
                actions.toggle_webcam = true;
            }

            // Mũi tên dropdown nhỏ bên cạnh webcam
            let popup_id = ui.make_persistent_id("webcam_select_popup");
            let (arrow_rect, arrow_resp) =
                ui.allocate_exact_size(Vec2::new(12.0, 24.0), Sense::click());
            let ac = arrow_rect.center();
            let tri = vec![
                Pos2::new(ac.x - 3.0, ac.y - 1.0),
                Pos2::new(ac.x + 3.0, ac.y - 1.0),
                Pos2::new(ac.x, ac.y + 2.5),
            ];
            ui.painter().add(egui::Shape::convex_polygon(
                tri,
                Color32::from_rgb(55, 65, 81),
                Stroke::NONE,
            ));
            if arrow_resp.clicked() {
                actions.refresh_webcams = true;
                ui.memory_mut(|m| m.toggle_popup(popup_id));
            }
            arrow_resp.clone().on_hover_text("Chọn thiết bị Webcam");

            egui::popup_below_widget(
                ui,
                popup_id,
                &arrow_resp,
                egui::PopupCloseBehavior::CloseOnClickOutside,
                |ui| {
                    ui.set_min_width(180.0);
                    if state.webcams.is_empty() {
                        ui.label("Không tìm thấy Webcam");
                    } else {
                        for cam in state.webcams {
                            let selected = *state.selected_webcam == cam.index;
                            if ui.selectable_label(selected, &cam.name).clicked() {
                                *state.selected_webcam = cam.index;
                                actions.switch_webcam = Some(cam.index);
                                ui.memory_mut(|m| m.close_popup());
                            }
                        }
                    }
                },
            );
        });

        // 8. Nút Bút vẽ (Annotation)
        let pen_on = *state.annotation_on;
        if draw_icon_button(
            ui,
            26.0,
            if pen_on {
                "Bút vẽ màn hình: ĐANG BẬT (chuột phải để xóa nét)"
            } else {
                "Bật bút vẽ lên màn hình"
            },
            |painter, c| {
                let col = if pen_on {
                    Color32::from_rgb(220, 38, 38)
                } else {
                    Color32::from_rgb(31, 41, 55)
                };
                // Thân bút chéo
                painter.line_segment(
                    [Pos2::new(c.x - 5.0, c.y + 5.0), Pos2::new(c.x + 5.0, c.y - 6.0)],
                    Stroke::new(2.2_f32, col),
                );
                // Nét vẽ uốn nhỏ ở chân bút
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

        // 9. Nút Thu nhỏ (-)
        if draw_icon_button(ui, 22.0, "Thu nhỏ xuống thanh tác vụ", |painter, c| {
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

#[allow(dead_code)]
fn _keep_align_import() -> Align2 {
    Align2::CENTER_CENTER
}
