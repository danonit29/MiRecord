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
use crate::platform::win32::get_logical_screen_size;
use egui::{Pos2, Vec2, ViewportBuilder};

fn main() -> eframe::Result<()> {
    let (screen_w, screen_h) = get_logical_screen_size();
    let toolbar_w = 430.0;
    let toolbar_h = 48.0;
    let start_x = ((screen_w - toolbar_w) * 0.5).max(20.0);
    let start_y = ((screen_h - toolbar_h) * 0.5).max(20.0);

    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_title(TOOLBAR_WINDOW_TITLE)
            .with_decorations(false)
            .with_transparent(true)
            .with_always_on_top()
            .with_resizable(false)
            .with_inner_size(Vec2::new(toolbar_w, toolbar_h))
            .with_position(Pos2::new(start_x, start_y)),
        ..Default::default()
    };

    eframe::run_native(
        TOOLBAR_WINDOW_TITLE,
        options,
        Box::new(|_cc| Ok(Box::new(MiRecorderApp::new()))),
    )
}
