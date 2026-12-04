use crate::capture::webcam::{list_webcams, WebcamDevice, WebcamFrame, WebcamRunner};
use crate::platform::win32::{
    exclude_window_from_capture_by_title, get_primary_screen_size, minimize_window_by_title,
};
use crate::recorder::RecordingSession;
use crate::ui::annotation::{show_annotation_viewport, AnnotationState};
use crate::ui::toolbar::{render_toolbar, ToolbarViewState};
use crate::ui::webcam_pip::{show_webcam_pip_viewport, WebcamPipState, WebcamUiStatus};
use crossbeam_channel::{bounded, Receiver};
use egui::{Color32, Stroke};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

pub const TOOLBAR_WINDOW_TITLE: &str = "MiRecorder";

pub struct MiRecorderApp {
    session: Option<RecordingSession>,
    system_audio_on: bool,
    mic_on: bool,
    system_audio_flag: Arc<AtomicBool>,
    mic_flag: Arc<AtomicBool>,
    webcam_on: bool,
    annotation_on: bool,

    webcams: Vec<WebcamDevice>,
    selected_webcam: usize,
    webcam_runner: Option<WebcamRunner>,
    webcam_rx: Option<Receiver<Result<WebcamFrame, String>>>,
    webcam_pip: WebcamPipState,

    annotation_state: AnnotationState,
    capture_excluded_applied: bool,
    screen_size: (f32, f32),
    last_status: Option<String>,
}

impl MiRecorderApp {
    pub fn new() -> Self {
        let (sw, sh) = get_primary_screen_size();
        let webcams = list_webcams();
        Self {
            session: None,
            system_audio_on: true,
            mic_on: true,
            system_audio_flag: Arc::new(AtomicBool::new(true)),
            mic_flag: Arc::new(AtomicBool::new(true)),
            webcam_on: false,
            annotation_on: false,
            webcams,
            selected_webcam: 0,
            webcam_runner: None,
            webcam_rx: None,
            webcam_pip: WebcamPipState::default(),
            annotation_state: AnnotationState::default(),
            capture_excluded_applied: false,
            screen_size: (sw as f32, sh as f32),
            last_status: None,
        }
    }

    fn start_recording(&mut self) {
        self.system_audio_flag
            .store(self.system_audio_on, Ordering::Release);
        self.mic_flag.store(self.mic_on, Ordering::Release);

        match RecordingSession::start(
            Arc::clone(&self.system_audio_flag),
            Arc::clone(&self.mic_flag),
        ) {
            Ok(sess) => {
                self.session = Some(sess);
                self.last_status = None;
            }
            Err(err) => {
                self.last_status = Some(format!("Lỗi bắt đầu quay: {}", err));
            }
        }
    }

    fn stop_recording(&mut self) {
        if let Some(sess) = self.session.take() {
            match sess.stop_and_save() {
                Ok(saved_path) => {
                    self.last_status = Some(format!("Đã lưu: {}", saved_path.display()));
                }
                Err(err) => {
                    self.last_status = Some(format!("Lỗi lưu video: {}", err));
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
        if let Some(mut runner) = self.webcam_runner.take() {
            runner.stop();
        }
    }
}

impl eframe::App for MiRecorderApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Ẩn thanh Toolbar khỏi video quay ngay khi HWND sẵn sàng
        if !self.capture_excluded_applied {
            if exclude_window_from_capture_by_title(TOOLBAR_WINDOW_TITLE) {
                self.capture_excluded_applied = true;
            }
        }

        // Cập nhật trạng thái mute/unmute tức thời cho luồng audio
        self.system_audio_flag
            .store(self.system_audio_on, Ordering::Release);
        self.mic_flag.store(self.mic_on, Ordering::Release);

        // Nhận khung hình mới từ luồng Webcam nếu đang bật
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
        let elapsed_secs = self
            .session
            .as_ref()
            .map(|s| s.elapsed_seconds())
            .unwrap_or(0);

        let panel_frame = egui::Frame::none()
            .fill(Color32::WHITE)
            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(209, 213, 219)))
            .inner_margin(egui::Margin::symmetric(6.0, 4.0));

        let actions = egui::CentralPanel::default()
            .frame(panel_frame)
            .show(ctx, |ui| {
                let mut view_state = ToolbarViewState {
                    is_recording,
                    is_paused,
                    elapsed_secs,
                    system_audio_on: &mut self.system_audio_on,
                    mic_on: &mut self.mic_on,
                    webcam_on: &mut self.webcam_on,
                    annotation_on: &mut self.annotation_on,
                    webcams: &self.webcams,
                    selected_webcam: &mut self.selected_webcam,
                };
                let act = render_toolbar(ui, &mut view_state);

                if let Some(status) = &self.last_status {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Title(
                        format!("{} - {}", TOOLBAR_WINDOW_TITLE, status),
                    ));
                }
                act
            })
            .inner;

        if actions.toggle_record_or_pause {
            if !is_recording {
                self.start_recording();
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

        if let Some(new_idx) = actions.switch_webcam {
            self.selected_webcam = new_idx;
            if self.webcam_on {
                self.sync_webcam_state();
            }
        }

        if actions.minimize {
            minimize_window_by_title(TOOLBAR_WINDOW_TITLE);
        }

        // Hiển thị lớp phủ vẽ bút & cửa sổ Webcam PiP (nếu đang bật)
        show_annotation_viewport(
            ctx,
            &mut self.annotation_on,
            &mut self.annotation_state,
            self.screen_size.0,
            self.screen_size.1,
        );

        show_webcam_pip_viewport(
            ctx,
            &mut self.webcam_on,
            &mut self.webcam_pip,
            self.screen_size.0,
            self.screen_size.1,
        );

        if is_recording || self.webcam_on {
            ctx.request_repaint_after(Duration::from_millis(33));
        } else {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }
}
