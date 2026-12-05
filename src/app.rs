use crate::audio_dsp::mixer::AudioControlParams;
use crate::capture::webcam::{list_webcams, WebcamDevice, WebcamFrame, WebcamRunner};
use crate::platform::overlay::{AnnotationOverlay, CountdownOverlay};
use crate::platform::win32::{
    apply_rounded_window_region, exclude_window_from_capture_by_title, get_logical_screen_size,
    is_escape_key_down, minimize_window_by_title, play_recording_start_chime,
};
use crate::recorder::RecordingSession;
use crate::ui::toolbar::{
    render_toolbar, show_settings_popover, ActivePopover, ToolbarViewState,
};
use crate::ui::webcam_pip::{show_webcam_pip_viewport, WebcamPipState, WebcamUiStatus};
use crossbeam_channel::{bounded, Receiver};
use egui::{Color32, Stroke};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const TOOLBAR_WINDOW_TITLE: &str = "MiRecorder";
const COUNTDOWN_DURATION_SECS: f32 = 3.0;

pub struct MiRecorderApp {
    session: Option<RecordingSession>,
    countdown_started_at: Option<Instant>,
    countdown_overlay: CountdownOverlay,
    annotation_overlay: AnnotationOverlay,

    system_audio_on: bool,
    system_volume: f32,
    mic_on: bool,
    mic_gain: f32,
    mic_far_field_boost: bool,
    audio_params: Arc<AudioControlParams>,

    webcam_on: bool,
    annotation_on: bool,
    active_popover: Option<ActivePopover>,
    popover_had_focus: bool,

    webcams: Vec<WebcamDevice>,
    selected_webcam: usize,
    webcam_runner: Option<WebcamRunner>,
    webcam_rx: Option<Receiver<Result<WebcamFrame, String>>>,
    webcam_pip: WebcamPipState,

    capture_excluded_applied: bool,
    last_rounded_radius_px: Option<i32>,
    screen_size: (f32, f32),
    last_status: Option<String>,
    status_dirty: bool,
}

impl MiRecorderApp {
    pub fn new() -> Self {
        let (sw, sh) = get_logical_screen_size();
        let webcams = list_webcams();
        let system_audio_on = true;
        let system_volume = 1.0_f32;
        let mic_on = true;
        let mic_gain = 1.5_f32;
        let mic_far_field_boost = true;

        let audio_params = Arc::new(AudioControlParams::new(
            system_audio_on,
            mic_on,
            system_volume,
            mic_gain,
            mic_far_field_boost,
        ));

        Self {
            session: None,
            countdown_started_at: None,
            countdown_overlay: CountdownOverlay::new(),
            annotation_overlay: AnnotationOverlay::new(TOOLBAR_WINDOW_TITLE),
            system_audio_on,
            system_volume,
            mic_on,
            mic_gain,
            mic_far_field_boost,
            audio_params,
            webcam_on: false,
            annotation_on: false,
            active_popover: None,
            popover_had_focus: false,
            webcams,
            selected_webcam: 0,
            webcam_runner: None,
            webcam_rx: None,
            webcam_pip: WebcamPipState::default(),
            capture_excluded_applied: false,
            last_rounded_radius_px: None,
            screen_size: (sw, sh),
            last_status: None,
            status_dirty: false,
        }
    }

    fn sync_audio_params(&self) {
        self.audio_params.update(
            self.system_audio_on,
            self.mic_on,
            self.system_volume,
            self.mic_gain,
            self.mic_far_field_boost,
        );
    }

    fn set_status(&mut self, msg: Option<String>) {
        self.last_status = msg;
        self.status_dirty = true;
    }

    fn start_recording(&mut self) {
        self.sync_audio_params();
        match RecordingSession::start(Arc::clone(&self.audio_params)) {
            Ok(sess) => {
                self.session = Some(sess);
                self.set_status(None);
            }
            Err(err) => {
                self.set_status(Some(format!("Record error: {}", err)));
            }
        }
    }

    fn stop_recording(&mut self) {
        self.countdown_started_at = None;
        self.countdown_overlay.set_digit(None);
        if let Some(sess) = self.session.take() {
            match sess.stop_and_save() {
                Ok(saved_path) => {
                    self.set_status(Some(format!("Saved: {}", saved_path.display())));
                }
                Err(err) => {
                    self.set_status(Some(format!("Save error: {}", err)));
                }
            }
        }
    }

    fn sync_webcam_state(&mut self) {
        if !self.webcam_on {
            if let Some(mut runner) = self.webcam_runner.take() {
                runner.stop();
            }
            self.webcam_rx = None;
            self.webcam_pip.texture = None;
            return;
        }

        if self.webcams.is_empty() {
            self.webcams = list_webcams();
        }
        if self.webcams.is_empty() {
            self.webcam_pip.status = WebcamUiStatus::Empty;
            return;
        }

        if let Some(mut runner) = self.webcam_runner.take() {
            runner.stop();
        }

        let (tx, rx) = bounded(2);
        let idx = self.selected_webcam.min(self.webcams.len() - 1);
        self.webcam_pip.status = WebcamUiStatus::Loading;
        self.webcam_runner = Some(WebcamRunner::start(idx, tx));
        self.webcam_rx = Some(rx);
    }
}

impl Drop for MiRecorderApp {
    fn drop(&mut self) {
        self.stop_recording();
        self.annotation_overlay.set_active(false);
        if let Some(mut runner) = self.webcam_runner.take() {
            runner.stop();
        }
    }
}

impl eframe::App for MiRecorderApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [1.0, 1.0, 1.0, 1.0]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Apply capture exclusion once HWND exists
        if !self.capture_excluded_applied {
            if exclude_window_from_capture_by_title(TOOLBAR_WINDOW_TITLE) {
                self.capture_excluded_applied = true;
            }
        }

        // Apply crisp Win32 rounded pill clipping only when DPI changes
        let radius_px = (25.0 * ctx.pixels_per_point()).round() as i32;
        if self.last_rounded_radius_px != Some(radius_px) {
            if apply_rounded_window_region(TOOLBAR_WINDOW_TITLE, radius_px) {
                self.last_rounded_radius_px = Some(radius_px);
            }
        }

        // Update window title only when status actually changed
        if self.status_dirty {
            self.status_dirty = false;
            let title = match &self.last_status {
                Some(status) => format!("{} - {}", TOOLBAR_WINDOW_TITLE, status),
                None => TOOLBAR_WINDOW_TITLE.to_string(),
            };
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
        }

        // Handle ESC globally for annotation mode or countdown cancellation
        if self.annotation_overlay.take_esc_pressed()
            || (self.annotation_on && is_escape_key_down())
        {
            self.annotation_on = false;
        }
        if self.countdown_started_at.is_some() && is_escape_key_down() {
            self.countdown_started_at = None;
            self.countdown_overlay.set_digit(None);
        }

        // Keep Win32 transparent annotation overlay synced with Pen button
        self.annotation_overlay.set_active(self.annotation_on);

        // Live-update audio volumes, mute flags, and Far-Field Boost
        self.sync_audio_params();

        // Pull latest webcam frame if active
        if let Some(rx) = &self.webcam_rx {
            while let Ok(res) = rx.try_recv() {
                match res {
                    Ok(frame) => {
                        self.webcam_pip
                            .update_frame(ctx, frame.width, frame.height, frame.rgba);
                    }
                    Err(err) => {
                        self.webcam_pip.status = WebcamUiStatus::Error(err);
                    }
                }
            }
        }

        let is_recording = self.session.is_some();
        let is_paused = self
            .session
            .as_ref()
            .map(|s| s.is_paused())
            .unwrap_or(false);
        let is_counting_down = self.countdown_started_at.is_some();
        let elapsed_secs = self
            .session
            .as_ref()
            .map(|s| s.elapsed_seconds())
            .unwrap_or(0);

        let toolbar_outer_rect = ctx.input(|i| i.viewport().outer_rect);

        let panel_frame = egui::Frame::none()
            .fill(Color32::WHITE)
            .rounding(25.0)
            .stroke(Stroke::new(1.2_f32, Color32::from_rgb(203, 213, 225)))
            .inner_margin(egui::Margin::symmetric(8.0, 4.0));

        let actions = egui::CentralPanel::default()
            .frame(panel_frame)
            .show(ctx, |ui| {
                let mut view_state = ToolbarViewState {
                    is_recording,
                    is_paused,
                    is_counting_down,
                    elapsed_secs,
                    system_audio_on: &mut self.system_audio_on,
                    system_volume: &mut self.system_volume,
                    mic_on: &mut self.mic_on,
                    mic_gain: &mut self.mic_gain,
                    mic_far_field_boost: &mut self.mic_far_field_boost,
                    webcam_on: &mut self.webcam_on,
                    annotation_on: &mut self.annotation_on,
                    active_popover: &mut self.active_popover,
                };
                render_toolbar(ui, &mut view_state)
            })
            .inner;

        if actions.popover_opened {
            self.popover_had_focus = false;
        }

        if actions.toggle_record_or_pause {
            if is_counting_down {
                self.countdown_started_at = None;
                self.countdown_overlay.set_digit(None);
            } else if !is_recording {
                self.active_popover = None;
                self.countdown_started_at = Some(Instant::now());
            } else if let Some(sess) = &self.session {
                if sess.is_paused() {
                    sess.resume();
                } else {
                    sess.pause();
                }
            }
        }

        if actions.stop_recording {
            self.stop_recording();
        }

        if actions.refresh_webcams {
            self.webcams = list_webcams();
        }

        if actions.toggle_webcam {
            self.sync_webcam_state();
        }

        if actions.minimize {
            self.active_popover = None;
            minimize_window_by_title(TOOLBAR_WINDOW_TITLE);
        }

        // Settings popover (System Volume / Mic Gain & Boost / Webcam Selector)
        let pop_res = show_settings_popover(
            ctx,
            &mut self.active_popover,
            &mut self.popover_had_focus,
            toolbar_outer_rect,
            &mut self.system_audio_on,
            &mut self.system_volume,
            &mut self.mic_on,
            &mut self.mic_gain,
            &mut self.mic_far_field_boost,
            &mut self.webcam_on,
            &self.webcams,
            &mut self.selected_webcam,
        );
        if pop_res.toggle_webcam {
            self.sync_webcam_state();
        }
        if let Some(new_idx) = pop_res.switch_webcam {
            self.selected_webcam = new_idx;
            if self.webcam_on {
                self.sync_webcam_state();
            }
        }

        // Pure white 3 - 2 - 1 countdown at screen center + chime sound on start
        if let Some(started) = self.countdown_started_at {
            let elapsed = started.elapsed().as_secs_f32();
            if elapsed >= COUNTDOWN_DURATION_SECS {
                self.countdown_started_at = None;
                self.countdown_overlay.set_digit(None);
                play_recording_start_chime();
                self.start_recording();
            } else {
                let digit = (COUNTDOWN_DURATION_SECS - elapsed).ceil().clamp(1.0, 3.0) as u32;
                self.countdown_overlay.set_digit(Some(digit));
            }
        } else {
            self.countdown_overlay.set_digit(None);
        }

        // Webcam PiP (visible in recording)
        show_webcam_pip_viewport(
            ctx,
            &mut self.webcam_on,
            &mut self.webcam_pip,
            self.screen_size.0,
            self.screen_size.1,
        );

        // Repaint only when active (no idle repaint loop that causes jitter)
        if self.countdown_started_at.is_some() {
            ctx.request_repaint_after(Duration::from_millis(25));
        } else if self.webcam_on {
            ctx.request_repaint_after(Duration::from_millis(33));
        } else if is_recording || self.annotation_on {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
    }
}
