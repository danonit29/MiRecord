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
use crate::platform::win32::{enable_per_monitor_dpi_awareness, get_logical_screen_size};
use egui::{FontData, FontDefinitions, FontFamily, Pos2, Vec2, ViewportBuilder};

fn install_crisp_windows_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    if let Ok(segoe) = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf") {
        fonts
            .font_data
            .insert("segoe_ui".to_owned(), FontData::from_owned(segoe));
        if let Some(list) = fonts.families.get_mut(&FontFamily::Proportional) {
            list.insert(0, "segoe_ui".to_owned());
        }
    }
    if let Ok(consolas) = std::fs::read(r"C:\Windows\Fonts\consola.ttf") {
        fonts
            .font_data
            .insert("consolas".to_owned(), FontData::from_owned(consolas));
        if let Some(list) = fonts.families.get_mut(&FontFamily::Monospace) {
            list.insert(0, "consolas".to_owned());
        }
    }
    ctx.set_fonts(fonts);
    ctx.tessellation_options_mut(|opts| {
        opts.feathering = true;
        opts.feathering_size_in_pixels = 0.35;
    });
}

fn main() -> eframe::Result<()> {
    enable_per_monitor_dpi_awareness();

    let (screen_w, screen_h) = get_logical_screen_size();
    let toolbar_w = 446.0;
    let toolbar_h = 50.0;
    let start_x = ((screen_w - toolbar_w) * 0.5).max(20.0);
    let start_y = ((screen_h - toolbar_h) * 0.5).max(20.0);

    let options = eframe::NativeOptions {
        multisampling: 4,
        viewport: ViewportBuilder::default()
            .with_title(TOOLBAR_WINDOW_TITLE)
            .with_decorations(false)
            .with_transparent(false)
            .with_always_on_top()
            .with_resizable(false)
            .with_inner_size(Vec2::new(toolbar_w, toolbar_h))
            .with_position(Pos2::new(start_x, start_y)),
        ..Default::default()
    };

    eframe::run_native(
        TOOLBAR_WINDOW_TITLE,
        options,
        Box::new(|cc| {
            install_crisp_windows_fonts(&cc.egui_ctx);
            Ok(Box::new(MiRecorderApp::new()))
        }),
    )
}
