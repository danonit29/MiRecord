use crate::capture::audio::{AudioSourceKind, WasapiCapture};
use crate::encoder::mf_sink::{AUDIO_CHANNELS, AUDIO_SAMPLE_RATE};

/// Số mẫu cho mỗi chunk 20ms ở 48kHz Stereo (960 frames * 2 channels = 1920 samples = 3840 bytes).
pub const CHUNK_FRAMES: usize = (AUDIO_SAMPLE_RATE as usize) / 50;
pub const CHUNK_SAMPLES: usize = CHUNK_FRAMES * (AUDIO_CHANNELS as usize);

/// Bộ trộn System Audio + Microphone với Silence Padding chống trôi A/V Sync.
pub struct AudioMixer {
    system_cap: Option<WasapiCapture>,
    mic_cap: Option<WasapiCapture>,
    sys_buf: Vec<i16>,
    mic_buf: Vec<i16>,
}

impl AudioMixer {
    pub fn new() -> Self {
        let system_cap = WasapiCapture::new(AudioSourceKind::SystemLoopback).ok();
        let mic_cap = WasapiCapture::new(AudioSourceKind::Microphone).ok();
        Self {
            system_cap,
            mic_cap,
            sys_buf: vec![0i16; CHUNK_SAMPLES],
            mic_buf: vec![0i16; CHUNK_SAMPLES],
        }
    }

    /// Trộn 1 chunk 20ms thành byte PCM 16-bit little-endian sẵn sàng đưa vào AAC encoder.
    pub fn mix_chunk_bytes(&mut self, system_enabled: bool, mic_enabled: bool) -> Vec<u8> {
        if let Some(sys) = self.system_cap.as_mut() {
            sys.pop_samples(CHUNK_SAMPLES, system_enabled, &mut self.sys_buf);
        } else {
            self.sys_buf.fill(0);
        }

        if let Some(mic) = self.mic_cap.as_mut() {
            mic.pop_samples(CHUNK_SAMPLES, mic_enabled, &mut self.mic_buf);
        } else {
            self.mic_buf.fill(0);
        }

        let mut out_bytes = Vec::with_capacity(CHUNK_SAMPLES * 2);
        for i in 0..CHUNK_SAMPLES {
            let mixed = (self.sys_buf[i] as i32 + self.mic_buf[i] as i32)
                .clamp(i16::MIN as i32, i16::MAX as i32) as i16;
            out_bytes.extend_from_slice(&mixed.to_le_bytes());
        }
        out_bytes
    }

    pub fn drain_all(&mut self) {
        if let Some(sys) = self.system_cap.as_mut() {
            sys.drain();
        }
        if let Some(mic) = self.mic_cap.as_mut() {
            mic.drain();
        }
    }
}
