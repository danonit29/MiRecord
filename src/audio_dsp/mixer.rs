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

/// Real-time Float32 Audio DSP & Mixer:
/// HPF 80 Hz -> Smooth Noise Gate -> Adaptive AGC / Soft-Knee Compressor -> Gain Smoothing -> Master Limiter.
pub struct AudioMixer {
    system_cap: Option<WasapiCapture>,
    mic_cap: Option<WasapiCapture>,
    sys_i16: Vec<i16>,
    mic_i16: Vec<i16>,
    sys_f32: Vec<f32>,
    mic_f32: Vec<f32>,
    // High-Pass Filter 80 Hz state (Left & Right)
    hpf_prev_in: [f32; 2],
    hpf_prev_out: [f32; 2],
    // Smooth dynamic envelopes
    gate_gain: f32,
    agc_gain: f32,
    comp_gain: f32,
    smooth_sys_gain: f32,
    smooth_mic_gain: f32,
}

impl AudioMixer {
    pub fn new() -> Self {
        let system_cap = WasapiCapture::new(AudioSourceKind::SystemLoopback).ok();
        let mic_cap = WasapiCapture::new(AudioSourceKind::Microphone).ok();
        Self {
            system_cap,
            mic_cap,
            sys_i16: vec![0i16; CHUNK_SAMPLES],
            mic_i16: vec![0i16; CHUNK_SAMPLES],
            sys_f32: vec![0.0; CHUNK_SAMPLES],
            mic_f32: vec![0.0; CHUNK_SAMPLES],
            hpf_prev_in: [0.0; 2],
            hpf_prev_out: [0.0; 2],
            gate_gain: 1.0,
            agc_gain: 1.0,
            comp_gain: 1.0,
            smooth_sys_gain: 1.0,
            smooth_mic_gain: 1.0,
        }
    }

    /// Mix one 20ms chunk in Float32 and convert to 16-bit little-endian PCM bytes for AAC encoding.
    pub fn mix_chunk_bytes(&mut self, params: &AudioControlParams) -> Vec<u8> {
        let sys_on = params.system_enabled();
        let mic_on = params.mic_enabled();
        let target_sys_gain = if sys_on { params.system_gain() } else { 0.0 };
        let target_mic_gain = if mic_on { params.mic_gain() } else { 0.0 };
        let far_field = params.mic_far_field_boost();

        if let Some(sys) = self.system_cap.as_mut() {
            sys.pop_samples(CHUNK_SAMPLES, sys_on, &mut self.sys_i16);
        } else {
            self.sys_i16.fill(0);
        }

        if let Some(mic) = self.mic_cap.as_mut() {
            mic.pop_samples(CHUNK_SAMPLES, mic_on, &mut self.mic_i16);
        } else {
            self.mic_i16.fill(0);
        }

        // 1. Chuyển sang Float32 & lọc High-Pass 80 Hz cho Microphone (cắt ù quạt/môi trường)
        const HPF_ALPHA: f32 = 0.9896;
        let mut mic_sum_sq = 0.0_f32;
        for i in 0..CHUNK_SAMPLES {
            self.sys_f32[i] = self.sys_i16[i] as f32 / 32768.0;

            let raw_mic = self.mic_i16[i] as f32 / 32768.0;
            let ch = i & 1;
            let hpf = HPF_ALPHA * (self.hpf_prev_out[ch] + raw_mic - self.hpf_prev_in[ch]);
            self.hpf_prev_in[ch] = raw_mic;
            self.hpf_prev_out[ch] = hpf;
            self.mic_f32[i] = hpf;
            mic_sum_sq += hpf * hpf;
        }

        // 2. Smooth Noise Gate + Adaptive AGC + Soft-Knee Compressor cho Microphone
        let rms = (mic_sum_sq / (CHUNK_SAMPLES as f32)).sqrt();
        let gate_target = if !mic_on || rms < 0.005 {
            0.08 // Giảm ~22 dB tiếng ồn nền khi im lặng, không cắt cụt đột ngột
        } else {
            1.0
        };
        let gate_alpha = if gate_target > self.gate_gain { 0.45 } else { 0.08 };
        self.gate_gain += (gate_target - self.gate_gain) * gate_alpha;

        let agc_factor = if mic_on && far_field && rms > 0.006 {
            let target_agc = (0.18 / rms).clamp(1.0, 3.2);
            let a = if target_agc < self.agc_gain { 0.35 } else { 0.08 };
            self.agc_gain += (target_agc - self.agc_gain) * a;
            self.agc_gain
        } else {
            self.agc_gain += (1.0 - self.agc_gain) * 0.1;
            self.agc_gain
        };

        // Compressor (Threshold -16 dBFS = 0.16, Ratio 3:1) làm giọng nói dày và đều
        let pre_comp_rms = rms * target_mic_gain * agc_factor;
        let comp_target = if pre_comp_rms > 0.16 {
            let over = pre_comp_rms - 0.16;
            let compressed = 0.16 + over / 3.0;
            (compressed / pre_comp_rms).clamp(0.35, 1.0)
        } else {
            1.0
        };
        let comp_alpha = if comp_target < self.comp_gain { 0.40 } else { 0.12 };
        self.comp_gain += (comp_target - self.comp_gain) * comp_alpha;

        // 3. Gain Smoothing (tránh tiếng click/pop khi người dùng kéo thanh trượt) & Mix Float32
        let sys_step = (target_sys_gain - self.smooth_sys_gain) / (CHUNK_SAMPLES as f32);
        let eff_mic_target = target_mic_gain * self.gate_gain * agc_factor * self.comp_gain;
        let mic_step = (eff_mic_target - self.smooth_mic_gain) / (CHUNK_SAMPLES as f32);

        let mut out_bytes = Vec::with_capacity(CHUNK_SAMPLES * 2);
        for i in 0..CHUNK_SAMPLES {
            self.smooth_sys_gain += sys_step;
            self.smooth_mic_gain += mic_step;

            let sys_s = self.sys_f32[i] * self.smooth_sys_gain;
            let mic_s = self.mic_f32[i] * self.smooth_mic_gain;
            let mixed = soft_limit(sys_s + mic_s);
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

/// Master soft-knee limiter preventing harsh digital clipping in Float32 domain.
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
