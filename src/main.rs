#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio_dsp;
mod capture;
mod drawing;
mod encoder;
mod platform;
mod recorder;
mod storage;
#[path = "../mirecord.desktop.rustnative/mod.rs"]
mod ui;

use crate::platform::d2d::D2dLayeredSurface;
use crate::platform::overlay::render_countdown_digit_d2d;
use crate::platform::win32::enable_per_monitor_dpi_awareness;
use crate::ui::popover_win32::{popover_logical_size, render_popover, ActivePopover, PopoverData};
use crate::ui::toolbar_win32::{
    render_toolbar_d2d, run_toolbar_app, ToolbarRenderInput, TOOLBAR_WIN_H, TOOLBAR_WIN_W,
};
use std::path::PathBuf;

fn main() {
    enable_per_monitor_dpi_awareness();

    // Optional headless diagnostic render to inspect exact Direct2D pixels
    let args: Vec<String> = std::env::args().collect();
    if args.len() >= 3 && args[1] == "--diag-render" {
        let dir = PathBuf::from(&args[2]);
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(tb) = D2dLayeredSurface::new(TOOLBAR_WIN_W, TOOLBAR_WIN_H) {
            let inp = ToolbarRenderInput {
                is_recording: true,
                is_paused: false,
                is_counting_down: false,
                elapsed_secs: 132,
                system_audio_on: true,
                system_volume: 1.0,
                mic_on: true,
                mic_gain: 1.5,
                mic_far_field_boost: true,
                webcam_on: false,
                annotation_on: false,
                active_popover: None,
                hovered: None,
            };
            render_toolbar_d2d(&tb, &inp);
            let _ = tb.save_bmp(&dir.join("diag_toolbar.bmp"));
        }
        let (pw, ph) = popover_logical_size(ActivePopover::Microphone);
        if let Ok(pop) = D2dLayeredSurface::new(pw, ph) {
            let data = PopoverData {
                kind: ActivePopover::Microphone,
                system_audio_on: true,
                system_volume: 1.0,
                mic_on: true,
                mic_gain: 2.5,
                mic_far_field_boost: true,
                webcam_on: false,
                camera_shape: crate::ui::webcam_win32::CameraShape::Rounded,
                camera_mirror: true,
                webcams: &[],
                selected_webcam: 0,
            };
            render_popover(&pop, &data);
            let _ = pop.save_bmp(&dir.join("diag_popover.bmp"));
        }
        if let Ok(cd) = D2dLayeredSurface::new(220, 220) {
            render_countdown_digit_d2d(&cd, 220.0, 3);
            let _ = cd.save_bmp(&dir.join("diag_countdown.bmp"));
        }
        return;
    }

    let _ = run_toolbar_app();
}
