use crate::platform::win32::exclude_window_from_capture_by_title;
use egui::{
    Align2, Color32, Context, FontId, Pos2, Stroke, Vec2, ViewportBuilder, ViewportId,
};
use std::f32::consts::{FRAC_PI_2, TAU};

pub const COUNTDOWN_WINDOW_TITLE: &str = "MiRecorder Countdown";

pub enum CountdownAction {
    Continue,
    Cancelled,
}

/// Renders a centered 3-2-1 countdown overlay in the middle of the primary screen.
pub fn show_countdown_viewport(
    ctx: &Context,
    remaining_secs: f32,
    screen_w: f32,
    screen_h: f32,
) -> CountdownAction {
    let mut action = CountdownAction::Continue;
    let size = 220.0;
    let pos_x = ((screen_w - size) * 0.5).max(0.0);
    let pos_y = ((screen_h - size) * 0.5).max(0.0);

    let digit = remaining_secs.ceil().clamp(1.0, 3.0) as u32;
    let frac = remaining_secs.fract();
    let progress = if frac == 0.0 { 1.0 } else { frac };

    let vp_id = ViewportId::from_hash_of("mirecorder_countdown_overlay");
    let builder = ViewportBuilder::default()
        .with_title(COUNTDOWN_WINDOW_TITLE)
        .with_decorations(false)
        .with_transparent(true)
        .with_always_on_top()
        .with_resizable(false)
        .with_position(Pos2::new(pos_x, pos_y))
        .with_inner_size(Vec2::splat(size));

    ctx.show_viewport_immediate(vp_id, builder, |ctx, _| {
        let _ = exclude_window_from_capture_by_title(COUNTDOWN_WINDOW_TITLE);

        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            action = CountdownAction::Cancelled;
        }

        let frame = egui::Frame::none().fill(Color32::TRANSPARENT);
        egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
            let rect = ui.max_rect();
            let center = rect.center();
            let painter = ui.painter();

            // Dark translucent circular backdrop
            painter.circle_filled(center, 92.0, Color32::from_rgba_unmultiplied(15, 23, 42, 220));
            painter.circle_stroke(
                center,
                92.0,
                Stroke::new(3.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 45)),
            );

            // Animated red progress arc around the circle
            let radius = 84.0;
            let segments = 48;
            let active_segs = ((segments as f32) * progress).ceil() as usize;
            if active_segs >= 2 {
                let mut arc_pts = Vec::with_capacity(active_segs + 1);
                for i in 0..=active_segs {
                    let t = (i as f32) / (segments as f32);
                    let angle = -FRAC_PI_2 + t * TAU;
                    arc_pts.push(Pos2::new(
                        center.x + radius * angle.cos(),
                        center.y + radius * angle.sin(),
                    ));
                }
                painter.add(egui::Shape::line(
                    arc_pts,
                    Stroke::new(5.5_f32, Color32::from_rgb(239, 68, 68)),
                ));
            }

            // Large centered countdown number (3, 2, 1)
            painter.text(
                Pos2::new(center.x, center.y - 6.0),
                Align2::CENTER_CENTER,
                digit.to_string(),
                FontId::proportional(92.0),
                Color32::WHITE,
            );

            // Subtle hint below the digit
            painter.text(
                Pos2::new(center.x, center.y + 56.0),
                Align2::CENTER_CENTER,
                "ESC to cancel",
                FontId::proportional(12.0),
                Color32::from_rgb(203, 213, 225),
            );
        });
    });

    action
}
