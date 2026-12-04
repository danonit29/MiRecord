use egui::{
    Color32, ColorImage, Context, Pos2, Sense, TextureHandle, TextureOptions, Vec2,
    ViewportBuilder, ViewportCommand, ViewportId,
};

pub enum WebcamUiStatus {
    Loading,
    Empty,
    Ready,
    Error(String),
}

pub struct WebcamPipState {
    pub texture: Option<TextureHandle>,
    pub status: WebcamUiStatus,
}

impl Default for WebcamPipState {
    fn default() -> Self {
        Self {
            texture: None,
            status: WebcamUiStatus::Loading,
        }
    }
}

impl WebcamPipState {
    pub fn update_frame(&mut self, ctx: &Context, width: usize, height: usize, rgba: Vec<u8>) {
        let image = ColorImage::from_rgba_unmultiplied([width, height], &rgba);
        match &mut self.texture {
            Some(tex) => tex.set(image, TextureOptions::LINEAR),
            None => {
                self.texture =
                    Some(ctx.load_texture("mirecorder_webcam_tex", image, TextureOptions::LINEAR));
            }
        }
        self.status = WebcamUiStatus::Ready;
    }
}

/// Hiển thị cửa sổ nổi Webcam nhỏ ở góc màn hình (KHÔNG gắn WDA_EXCLUDEFROMCAPTURE để hiện trong video).
pub fn show_webcam_pip_viewport(
    ctx: &Context,
    webcam_on: &mut bool,
    pip: &mut WebcamPipState,
    screen_w: f32,
    screen_h: f32,
) {
    if !*webcam_on {
        return;
    }

    let pip_w = 240.0;
    let pip_h = 180.0;
    let vp_id = ViewportId::from_hash_of("mirecorder_webcam_pip");
    let builder = ViewportBuilder::default()
        .with_title("MiRecorder Webcam")
        .with_decorations(false)
        .with_always_on_top()
        .with_position(Pos2::new((screen_w - pip_w - 24.0).max(20.0), (screen_h - pip_h - 64.0).max(20.0)))
        .with_inner_size(Vec2::new(pip_w, pip_h));

    ctx.show_viewport_immediate(vp_id, builder, |ctx, _| {
        let frame = egui::Frame::none()
            .fill(Color32::from_rgb(17, 24, 39))
            .rounding(8.0);
        egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
            let drag_resp = ui.interact(ui.max_rect(), ui.id().with("cam_drag"), Sense::drag());
            if drag_resp.drag_started() {
                ctx.send_viewport_cmd(ViewportCommand::StartDrag);
            }

            match &pip.status {
                WebcamUiStatus::Ready => {
                    if let Some(tex) = &pip.texture {
                        ui.image((tex.id(), ui.available_size()));
                    }
                }
                WebcamUiStatus::Loading => {
                    ui.centered_and_justified(|ui| {
                        ui.colored_label(Color32::LIGHT_GRAY, "Starting webcam...");
                    });
                }
                WebcamUiStatus::Empty => {
                    ui.centered_and_justified(|ui| {
                        ui.colored_label(Color32::LIGHT_GRAY, "No webcam found");
                    });
                }
                WebcamUiStatus::Error(msg) => {
                    ui.centered_and_justified(|ui| {
                        ui.colored_label(Color32::from_rgb(248, 113, 113), msg);
                    });
                }
            }
        });
    });
}
