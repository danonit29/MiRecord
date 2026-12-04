use egui::{Color32, Context, Pos2, Sense, Stroke, Vec2, ViewportBuilder, ViewportId};

#[derive(Default)]
pub struct AnnotationState {
    pub strokes: Vec<Vec<Pos2>>,
    pub current_stroke: Vec<Pos2>,
}

impl AnnotationState {
    pub fn clear(&mut self) {
        self.strokes.clear();
        self.current_stroke.clear();
    }
}

/// Hiển thị lớp phủ trong suốt toàn màn hình để vẽ bút trực tiếp khi người dùng bật nút Bút.
/// Cửa sổ này KHÔNG gắn WDA_EXCLUDEFROMCAPTURE để nét vẽ được ghi trực tiếp vào video.
pub fn show_annotation_viewport(
    ctx: &Context,
    annotation_on: &mut bool,
    state: &mut AnnotationState,
    screen_w: f32,
    screen_h: f32,
) {
    if !*annotation_on {
        return;
    }

    let vp_id = ViewportId::from_hash_of("mirecorder_annotation_overlay");
    let builder = ViewportBuilder::default()
        .with_title("MiRecorder Annotation")
        .with_decorations(false)
        .with_transparent(true)
        .with_always_on_top()
        .with_position(Pos2::new(0.0, 0.0))
        .with_inner_size(Vec2::new(screen_w, screen_h));

    ctx.show_viewport_immediate(vp_id, builder, |ctx, _| {
        let frame = egui::Frame::none().fill(Color32::from_rgba_unmultiplied(0, 0, 0, 1));
        egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
            let (rect, resp) = ui.allocate_exact_size(ui.available_size(), Sense::drag());

            if resp.dragged() {
                if let Some(pos) = resp.interact_pointer_pos() {
                    state.current_stroke.push(pos);
                }
            }
            if resp.drag_stopped() && !state.current_stroke.is_empty() {
                let done = std::mem::take(&mut state.current_stroke);
                state.strokes.push(done);
            }

            // Chuột phải để xóa toàn bộ nét vẽ
            if resp.secondary_clicked() {
                state.clear();
            }

            // Nhấn Esc để tắt chế độ vẽ
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                *annotation_on = false;
            }

            let painter = ui.painter_at(rect);
            let stroke_style = Stroke::new(3.5_f32, Color32::from_rgb(239, 68, 68));
            for line in &state.strokes {
                if line.len() >= 2 {
                    painter.add(egui::Shape::line(line.clone(), stroke_style));
                }
            }
            if state.current_stroke.len() >= 2 {
                painter.add(egui::Shape::line(state.current_stroke.clone(), stroke_style));
            }
        });
    });
}
