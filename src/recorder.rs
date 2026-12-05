use crate::audio_dsp::mixer::{AudioControlParams, AudioMixer};
use crate::capture::screen::ScreenCapturer;
use crate::encoder::clock::MasterClock;
use crate::encoder::mf_sink::MfMp4Sink;
use crate::storage::config::{EncodingEngine, VideoCodec};
use crate::storage::paths::generate_output_file_path;
use crossbeam_channel::{bounded, select, Sender};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const DEFAULT_TARGET_FPS: u32 = 60;

#[derive(Clone, Copy, Debug)]
pub struct RecordingOptions {
    pub engine: EncodingEngine,
    pub codec: VideoCodec,
    pub fps: u32,
}

impl Default for RecordingOptions {
    fn default() -> Self {
        Self {
            engine: EncodingEngine::Auto,
            codec: VideoCodec::H264,
            fps: DEFAULT_TARGET_FPS,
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
        let width = capturer.width;
        let height = capturer.height;
        let target_fps = options.fps.clamp(15, 120);

        let clock = Arc::new(MasterClock::new());
        let stop_flag = Arc::new(AtomicBool::new(false));

        let (tx_video, rx_video) = bounded::<MediaPacket>(4);
        let (tx_audio, rx_audio) = bounded::<MediaPacket>(32);
        let (tx_ctrl, rx_ctrl) = bounded::<MediaPacket>(2);

        // Luồng Encoder & Muxer (Media Foundation SinkWriter)
        let enc_path = output_path.clone();
        let encoder_handle = thread::spawn(move || -> Result<PathBuf, String> {
            let mut sink = MfMp4Sink::new_with_options(
                enc_path,
                width,
                height,
                target_fps,
                options.engine,
                options.codec,
            )?;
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

        // Luồng Screen Capture (30 FPS đều đặn)
        let stop_v = Arc::clone(&stop_flag);
        let clock_v = Arc::clone(&clock);
        let video_handle = thread::spawn(move || {
            let mut cap = capturer;
            let frame_interval = Duration::from_micros(1_000_000 / target_fps as u64);

            while !stop_v.load(Ordering::Acquire) {
                let tick_start = Instant::now();
                if let Some(pts) = clock_v.pts_100ns() {
                    if let Ok(bgra) = cap.capture_frame() {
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

        // Luồng Audio Capture & Mixer (20ms / chunk)
        let stop_a = Arc::clone(&stop_flag);
        let clock_a = Arc::clone(&clock);
        let audio_handle = thread::spawn(move || {
            let mut mixer = AudioMixer::new();
            let chunk_interval = Duration::from_millis(20);

            while !stop_a.load(Ordering::Acquire) {
                let tick_start = Instant::now();
                if let Some(pts) = clock_a.pts_100ns() {
                    let pcm = mixer.mix_chunk_bytes(&audio_params);
                    let _ = tx_audio.try_send(MediaPacket::Audio {
                        pcm,
                        pts_100ns: pts,
                    });
                } else {
                    mixer.drain_all();
                }

                let spent = tick_start.elapsed();
                if spent < chunk_interval {
                    thread::sleep(chunk_interval - spent);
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
