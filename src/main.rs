#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod audio_dsp;
mod capture;
mod encoder;
mod platform;
mod recorder;
mod storage;
mod ui;

use crate::app::{MiRecorderApp, TOOLBAR_WINDOW_TITLE};
use crate::platform::win32::get_primary_screen_size;
use egui::{Pos2, Vec2, ViewportBuilder};

fn main() -> eframe::Result<()> {
    let (screen_w, _) = get_primary_screen_size();
    let toolbar_w = 424.0;
    let toolbar_h = 48.0;
    let start_x = ((screen_w as f32 - toolbar_w) * 0.5).max(20.0);

    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_title(TOOLBAR_WINDOW_TITLE)
            .with_decorations(false)
            .with_always_on_top()
            .with_resizable(false)
            .with_inner_size(Vec2::new(toolbar_w, toolbar_h))
            .with_position(Pos2::new(start_x, 24.0)),
        ..Default::default()
    };

    eframe::run_native(
        TOOLBAR_WINDOW_TITLE,
        options,
        Box::new(|_cc| Ok(Box::new(MiRecorderApp::new()))),
    )
}
