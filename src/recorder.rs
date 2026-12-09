use crate::audio_dsp::mixer::{AudioControlParams, AudioMixer};
use crate::capture::screen::ScreenCapturer;
use crate::encoder::clock::MasterClock;
use crate::encoder::mf_sink::MfMp4Sink;
use crate::storage::config::{EncodingEngine, QualityPreset, VideoCodec};
use crate::storage::paths::generate_output_file_path;
use crossbeam_channel::{bounded, select, Sender};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST,
};
use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;

const DEFAULT_TARGET_FPS: u32 = 60;

#[derive(Clone, Copy, Debug)]
pub enum CaptureTarget {
    FullScreen,
    Region {
        x: i32,
        y: i32,
        width: u32,
        height: u32,
    },
    Window {
        hwnd_raw: isize,
        width: u32,
        height: u32,
    },
}

#[derive(Clone, Copy, Debug)]
pub struct RecordingOptions {
    pub engine: EncodingEngine,
    pub codec: VideoCodec,
    pub fps: u32,
    pub quality: QualityPreset,
    pub target: CaptureTarget,
}

impl Default for RecordingOptions {
    fn default() -> Self {
        Self {
            engine: EncodingEngine::Auto,
            codec: VideoCodec::H264,
            fps: DEFAULT_TARGET_FPS,
            quality: QualityPreset::Auto,
            target: CaptureTarget::FullScreen,
        }
    }
}

enum MediaPacket {
    Video { bgra: Vec<u8>, pts_100ns: i64 },
    Audio { pcm: Vec<u8>, pts_100ns: i64 },
    Stop,
}

pub struct RecordingSession {
    pub clock: Arc<MasterClock>,
    stop_flag: Arc<AtomicBool>,
    tx_ctrl: Sender<MediaPacket>,
    video_handle: Option<JoinHandle<()>>,
    audio_handle: Option<JoinHandle<()>>,
    encoder_handle: Option<JoinHandle<Result<PathBuf, String>>>,
}

impl RecordingSession {
    #[allow(dead_code)]
    pub fn start(audio_params: Arc<AudioControlParams>) -> Result<Self, String> {
        Self::start_with_options(audio_params, RecordingOptions::default())
    }

    pub fn start_with_options(
        audio_params: Arc<AudioControlParams>,
        options: RecordingOptions,
    ) -> Result<Self, String> {
        let output_path = generate_output_file_path()?;
        let capturer = ScreenCapturer::new()?;
        let full_w = capturer.width;
        let full_h = capturer.height;
        let (out_w, out_h) = match options.target {
            CaptureTarget::FullScreen => (full_w, full_h),
            CaptureTarget::Region { width, height, .. }
            | CaptureTarget::Window { width, height, .. } => {
                ((width & !1).max(64), (height & !1).max(64))
            }
        };
        let target_fps = options.fps.clamp(15, 120);

        let stop_flag = Arc::new(AtomicBool::new(false));

        let (tx_video, rx_video) = bounded::<MediaPacket>(4);
        let (tx_audio, rx_audio) = bounded::<MediaPacket>(32);
        let (tx_ctrl, rx_ctrl) = bounded::<MediaPacket>(2);
        let (tx_ready, rx_ready) = bounded::<Result<(), String>>(1);

        // Luồng Encoder & Muxer (Media Foundation SinkWriter)
        let enc_path = output_path.clone();
        let encoder_handle = thread::spawn(move || -> Result<PathBuf, String> {
            let mut sink = match MfMp4Sink::new_with_options(
                enc_path,
                out_w,
                out_h,
                target_fps,
                options.engine,
                options.codec,
                options.quality,
            ) {
                Ok(s) => {
                    let _ = tx_ready.send(Ok(()));
                    s
                }
                Err(e) => {
                    let _ = tx_ready.send(Err(e.clone()));
                    return Err(e);
                }
            };
            let mut last_video_pts: i64 = -1;
            let mut last_audio_pts: i64 = -1;

            loop {
                select! {
                    recv(rx_ctrl) -> msg => {
                        if matches!(msg, Ok(MediaPacket::Stop) | Err(_)) {
                            break;
                        }
                    }
                    recv(rx_video) -> msg => {
                        if let Ok(MediaPacket::Video { bgra, pts_100ns }) = msg {
                            let safe_pts = if pts_100ns <= last_video_pts {
                                last_video_pts + 1
                            } else {
                                pts_100ns
                            };
                            last_video_pts = safe_pts;
                            let _ = sink.write_video_frame(&bgra, safe_pts);
                        }
                    }
                    recv(rx_audio) -> msg => {
                        if let Ok(MediaPacket::Audio { pcm, pts_100ns }) = msg {
                            let safe_pts = if pts_100ns <= last_audio_pts {
                                last_audio_pts + 1
                            } else {
                                pts_100ns
                            };
                            last_audio_pts = safe_pts;
                            let _ = sink.write_audio_pcm(&pcm, safe_pts);
                        }
                    }
                }
            }

            sink.finalize()
        });

        // Chờ Media Foundation SinkWriter sẵn sàng trước khi chạy MasterClock và luồng capture
        match rx_ready.recv() {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                let _ = encoder_handle.join();
                return Err(e);
            }
            Err(_) => {
                let _ = encoder_handle.join();
                return Err("Encoder thread exited before initialization".to_string());
            }
        }
        let clock = Arc::new(MasterClock::new());

        // Luồng Screen Capture
        let stop_v = Arc::clone(&stop_flag);
        let clock_v = Arc::clone(&clock);
        let target = options.target;
        let video_handle = thread::spawn(move || {
            let mut cap = capturer;
            let frame_interval = Duration::from_micros(1_000_000 / target_fps as u64);

            while !stop_v.load(Ordering::Acquire) {
                let tick_start = Instant::now();
                if let Some(pts) = clock_v.pts_100ns() {
                    if let Ok(full_bgra) = cap.capture_frame() {
                        let bgra = match target {
                            CaptureTarget::FullScreen => full_bgra,
                            CaptureTarget::Region { x, y, .. } => {
                                crop_bgra(&full_bgra, cap.width, cap.height, x, y, out_w, out_h)
                            }
                            CaptureTarget::Window { hwnd_raw, .. } => {
                                let mut rc = RECT::default();
                                let ok = unsafe {
                                    GetWindowRect(HWND(hwnd_raw as *mut _), &mut rc).is_ok()
                                };
                                let (wx, wy) = if ok { (rc.left, rc.top) } else { (0, 0) };
                                crop_bgra(&full_bgra, cap.width, cap.height, wx, wy, out_w, out_h)
                            }
                        };
                        // Bounded channel: nếu encoder chậm thì drop frame thay vì làm phình RAM
                        let _ = tx_video.try_send(MediaPacket::Video {
                            bgra,
                            pts_100ns: pts,
                        });
                    }
                }
                let spent = tick_start.elapsed();
                if spent < frame_interval {
                    thread::sleep(frame_interval - spent);
                }
            }
        });

        // Luồng Audio Capture & Mixer (20ms / chunk, PTS liên tục chuẩn 48kHz)
        let stop_a = Arc::clone(&stop_flag);
        let clock_a = Arc::clone(&clock);
        let audio_handle = thread::spawn(move || {
            unsafe {
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
            }
            let mut mixer = AudioMixer::new();
            // Tạo jitter buffer ~25ms cho WASAPI tránh hụt mẫu (underrun) gây tiếng giựt
            thread::sleep(Duration::from_millis(25));
            let chunk_interval = Duration::from_millis(20);
            const CHUNK_PTS_100NS: i64 = 200_000; // 20ms = 960 frames @ 48kHz
            let mut next_audio_pts: Option<i64> = None;
            let mut next_tick = Instant::now();

            while !stop_a.load(Ordering::Acquire) {
                if let Some(wall_pts) = clock_a.pts_100ns() {
                    let pts = match next_audio_pts {
                        Some(p) if (wall_pts - p).abs() <= 600_000 => p,
                        _ => wall_pts,
                    };
                    next_audio_pts = Some(pts + CHUNK_PTS_100NS);

                    let pcm = mixer.mix_chunk_bytes(&audio_params);
                    let _ = tx_audio.try_send(MediaPacket::Audio {
                        pcm,
                        pts_100ns: pts,
                    });
                } else {
                    next_audio_pts = None;
                    mixer.drain_all();
                }

                next_tick += chunk_interval;
                let now = Instant::now();
                if next_tick > now {
                    let rem = next_tick - now;
                    if rem > Duration::from_millis(3) {
                        thread::sleep(rem - Duration::from_millis(3));
                    }
                    while Instant::now() < next_tick {
                        std::thread::yield_now();
                    }
                } else {
                    next_tick = now;
                }
            }
        });

        Ok(Self {
            clock,
            stop_flag,
            tx_ctrl,
            video_handle: Some(video_handle),
            audio_handle: Some(audio_handle),
            encoder_handle: Some(encoder_handle),
        })
    }

    pub fn pause(&self) {
        self.clock.pause();
    }

    pub fn resume(&self) {
        self.clock.resume();
    }

    pub fn is_paused(&self) -> bool {
        self.clock.is_paused()
    }

    pub fn elapsed_seconds(&self) -> u64 {
        self.clock.elapsed_seconds()
    }

    /// Dừng quay an toàn và chờ IMFSinkWriter::Finalize() chốt xong file .mp4.
    pub fn stop_and_save(mut self) -> Result<PathBuf, String> {
        self.stop_flag.store(true, Ordering::Release);

        if let Some(vh) = self.video_handle.take() {
            let _ = vh.join();
        }
        if let Some(ah) = self.audio_handle.take() {
            let _ = ah.join();
        }

        let _ = self.tx_ctrl.send(MediaPacket::Stop);

        if let Some(eh) = self.encoder_handle.take() {
            match eh.join() {
                Ok(res) => res,
                Err(_) => Err("Video encoder thread panicked while finalizing file".to_string()),
            }
        } else {
            Err("Encoder thread handle missing".to_string())
        }
    }
}

fn crop_bgra(
    src: &[u8],
    src_w: u32,
    src_h: u32,
    rx: i32,
    ry: i32,
    out_w: u32,
    out_h: u32,
) -> Vec<u8> {
    let mut dst = vec![0u8; (out_w * out_h * 4) as usize];
    let src_stride = (src_w * 4) as usize;
    let dst_stride = (out_w * 4) as usize;

    for row in 0..out_h as i32 {
        let sy = ry + row;
        if sy < 0 || sy >= src_h as i32 {
            continue;
        }
        let sx_start = rx.max(0);
        let sx_end = (rx + out_w as i32).min(src_w as i32);
        if sx_end <= sx_start {
            continue;
        }
        let copy_px = (sx_end - sx_start) as usize;
        let dst_x_off = (sx_start - rx) as usize;
        let src_off = (sy as usize) * src_stride + (sx_start as usize) * 4;
        let dst_off = (row as usize) * dst_stride + dst_x_off * 4;
        let len = copy_px * 4;
        if src_off + len <= src.len() && dst_off + len <= dst.len() {
            dst[dst_off..dst_off + len].copy_from_slice(&src[src_off..src_off + len]);
        }
    }
    dst
}
