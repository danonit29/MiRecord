use crate::capture::audio::{AudioSourceKind, WasapiCapture};
use crate::encoder::mf_sink::{AUDIO_CHANNELS, AUDIO_SAMPLE_RATE};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// Samples per 20ms chunk at 48kHz Stereo (960 frames * 2 channels = 1920 samples = 3840 bytes).
pub const CHUNK_FRAMES: usize = (AUDIO_SAMPLE_RATE as usize) / 50;
pub const CHUNK_SAMPLES: usize = CHUNK_FRAMES * (AUDIO_CHANNELS as usize);

/// Lock-free shared audio settings updated live from the UI thread.
pub struct AudioControlParams {
    pub system_enabled: AtomicBool,
    pub mic_enabled: AtomicBool,
    pub system_gain_bits: AtomicU32,
    pub mic_gain_bits: AtomicU32,
    pub mic_far_field_boost: AtomicBool,
}

impl AudioControlParams {
    pub fn new(
        system_enabled: bool,
        mic_enabled: bool,
        system_gain: f32,
        mic_gain: f32,
        mic_far_field_boost: bool,
    ) -> Self {
        Self {
            system_enabled: AtomicBool::new(system_enabled),
            mic_enabled: AtomicBool::new(mic_enabled),
            system_gain_bits: AtomicU32::new(system_gain.to_bits()),
            mic_gain_bits: AtomicU32::new(mic_gain.to_bits()),
            mic_far_field_boost: AtomicBool::new(mic_far_field_boost),
        }
    }

    pub fn update(
        &self,
        system_enabled: bool,
        mic_enabled: bool,
        system_gain: f32,
        mic_gain: f32,
        mic_far_field_boost: bool,
    ) {
        self.system_enabled.store(system_enabled, Ordering::Release);
        self.mic_enabled.store(mic_enabled, Ordering::Release);
        self.system_gain_bits
            .store(system_gain.to_bits(), Ordering::Release);
        self.mic_gain_bits
            .store(mic_gain.to_bits(), Ordering::Release);
        self.mic_far_field_boost
            .store(mic_far_field_boost, Ordering::Release);
    }

    pub fn system_enabled(&self) -> bool {
        self.system_enabled.load(Ordering::Acquire)
    }

    pub fn mic_enabled(&self) -> bool {
        self.mic_enabled.load(Ordering::Acquire)
    }

    pub fn system_gain(&self) -> f32 {
        f32::from_bits(self.system_gain_bits.load(Ordering::Acquire)).clamp(0.0, 2.0)
    }

    pub fn mic_gain(&self) -> f32 {
        f32::from_bits(self.mic_gain_bits.load(Ordering::Acquire)).clamp(0.0, 4.0)
    }

    pub fn mic_far_field_boost(&self) -> bool {
        self.mic_far_field_boost.load(Ordering::Acquire)
    }
}

/// Real-time audio mixer for System Audio + Microphone with Far-Field AGC Boost & Soft Limiter.
pub struct AudioMixer {
    system_cap: Option<WasapiCapture>,
    mic_cap: Option<WasapiCapture>,
    sys_buf: Vec<i16>,
    mic_buf: Vec<i16>,
    agc_gain: f32,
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
            agc_gain: 1.0,
        }
    }

    /// Mix one 20ms chunk into 16-bit little-endian PCM bytes ready for AAC encoding.
    pub fn mix_chunk_bytes(&mut self, params: &AudioControlParams) -> Vec<u8> {
        let sys_on = params.system_enabled();
        let mic_on = params.mic_enabled();
        let sys_gain = params.system_gain();
        let mic_gain = params.mic_gain();
        let far_field = params.mic_far_field_boost();

        if let Some(sys) = self.system_cap.as_mut() {
            sys.pop_samples(CHUNK_SAMPLES, sys_on, &mut self.sys_buf);
        } else {
            self.sys_buf.fill(0);
        }

        if let Some(mic) = self.mic_cap.as_mut() {
            mic.pop_samples(CHUNK_SAMPLES, mic_on, &mut self.mic_buf);
        } else {
            self.mic_buf.fill(0);
        }

        // Far-field Auto Gain Control (AGC) with gentle noise floor gating for distant voices
        let agc_factor = if mic_on && far_field {
            let mut sum_sq = 0.0_f32;
            for &s in &self.mic_buf {
                let f = s as f32 / 32768.0;
                sum_sq += f * f;
            }
            let rms = (sum_sq / (CHUNK_SAMPLES as f32)).sqrt();

            let target_gain = if rms > 0.0045 {
                // Lift distant quiet speech toward ~ -15 dBFS without over-amplifying loud speech
                (0.18 / rms).clamp(1.0, 4.0)
            } else {
                // Soft noise gate when silent so room hiss is not boosted
                0.35
            };

            let alpha = if target_gain < self.agc_gain {
                0.35 // Fast attack when voice becomes loud
            } else {
                0.08 // Smooth release when boosting distant voice
            };
            self.agc_gain += (target_gain - self.agc_gain) * alpha;
            self.agc_gain
        } else {
            self.agc_gain = 1.0;
            1.0
        };

        let effective_mic_gain = mic_gain * agc_factor;

        let mut out_bytes = Vec::with_capacity(CHUNK_SAMPLES * 2);
        for i in 0..CHUNK_SAMPLES {
            let sys_sample = (self.sys_buf[i] as f32 / 32768.0) * sys_gain;
            let mic_sample = soft_limit((self.mic_buf[i] as f32 / 32768.0) * effective_mic_gain);
            let mixed = soft_limit(sys_sample + mic_sample);
            let sample_i16 = (mixed * 32767.0).clamp(i16::MIN as f32, i16::MAX as f32) as i16;
            out_bytes.extend_from_slice(&sample_i16.to_le_bytes());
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

/// Transparent soft-knee limiter to prevent harsh digital clipping at high microphone boost.
#[inline]
fn soft_limit(x: f32) -> f32 {
    let ax = x.abs();
    if ax <= 0.85 {
        x
    } else {
        let compressed = 0.85 + 0.15 * ((ax - 0.85) / 0.15).tanh();
        compressed.copysign(x)
    }
}
