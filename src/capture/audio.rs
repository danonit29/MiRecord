use crate::encoder::mf_sink::{AUDIO_BITS_PER_SAMPLE, AUDIO_CHANNELS, AUDIO_SAMPLE_RATE};
use std::collections::VecDeque;
use windows::Win32::Media::Audio::{
    eCapture, eConsole, eRender, IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator,
    MMDeviceEnumerator, AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_E_DEVICE_INVALIDATED,
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_LOOPBACK,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, WAVEFORMATEX, WAVE_FORMAT_PCM,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AudioSourceKind {
    SystemLoopback,
    Microphone,
}

/// Bộ thu âm WASAPI chuẩn 48kHz Stereo 16-bit PCM (hỗ trợ tự phục hồi khi đổi thiết bị).
pub struct WasapiCapture {
    kind: AudioSourceKind,
    audio_client: IAudioClient,
    capture_client: IAudioCaptureClient,
    buffer: VecDeque<i16>,
    com_initialized: bool,
}

impl WasapiCapture {
    pub fn new(kind: AudioSourceKind) -> Result<Self, String> {
        unsafe {
            let com_initialized = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();

            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                    .map_err(|e| format!("Failed to create IMMDeviceEnumerator: {}", e))?;

            let flow = match kind {
                AudioSourceKind::SystemLoopback => eRender,
                AudioSourceKind::Microphone => eCapture,
            };

            let device = enumerator
                .GetDefaultAudioEndpoint(flow, eConsole)
                .map_err(|e| format!("Default audio device not found: {}", e))?;

            let audio_client: IAudioClient = device
                .Activate(CLSCTX_ALL, None)
                .map_err(|e| format!("Activate IAudioClient failed: {}", e))?;

            let block_align = (AUDIO_CHANNELS * (AUDIO_BITS_PER_SAMPLE / 8)) as u16;
            let wave_format = WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_PCM as u16,
                nChannels: AUDIO_CHANNELS as u16,
                nSamplesPerSec: AUDIO_SAMPLE_RATE,
                nAvgBytesPerSec: AUDIO_SAMPLE_RATE * block_align as u32,
                nBlockAlign: block_align,
                wBitsPerSample: AUDIO_BITS_PER_SAMPLE as u16,
                cbSize: 0,
            };

            let mut flags =
                AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
            if kind == AudioSourceKind::SystemLoopback {
                flags |= AUDCLNT_STREAMFLAGS_LOOPBACK;
            }

            // Buffer 100ms (1_000_000 đơn vị 100ns)
            audio_client
                .Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    flags,
                    1_000_000,
                    0,
                    &wave_format,
                    None,
                )
                .map_err(|e| format!("IAudioClient::Initialize failed: {}", e))?;

            let capture_client: IAudioCaptureClient = audio_client
                .GetService()
                .map_err(|e| format!("Get IAudioCaptureClient failed: {}", e))?;

            audio_client
                .Start()
                .map_err(|e| format!("IAudioClient::Start failed: {}", e))?;

            Ok(Self {
                kind,
                audio_client,
                capture_client,
                buffer: VecDeque::with_capacity(9600),
                com_initialized,
            })
        }
    }

    fn try_recover(&mut self) {
        if let Ok(mut new_cap) = Self::new(self.kind) {
            unsafe {
                let _ = self.audio_client.Stop();
            }
            self.audio_client = new_cap.audio_client.clone();
            self.capture_client = new_cap.capture_client.clone();
            self.buffer.clear();
            // Đã chuyển quyền giữ client sang self, tránh Drop của new_cap gọi Stop()
            if new_cap.com_initialized {
                unsafe { CoUninitialize(); }
            }
            new_cap.com_initialized = false;
            std::mem::forget(new_cap);
        }
    }

    /// Đọc toàn bộ gói âm thanh đang chờ từ WASAPI vào hàng đợi nội bộ.
    pub fn poll_packets(&mut self) {
        unsafe {
            loop {
                let packet_frames = match self.capture_client.GetNextPacketSize() {
                    Ok(n) => n,
                    Err(e) => {
                        if e.code() == AUDCLNT_E_DEVICE_INVALIDATED {
                            self.try_recover();
                        }
                        break;
                    }
                };
                if packet_frames == 0 {
                    break;
                }

                let mut data_ptr: *mut u8 = std::ptr::null_mut();
                let mut num_frames: u32 = 0;
                let mut flags: u32 = 0;

                if let Err(e) = self
                    .capture_client
                    .GetBuffer(&mut data_ptr, &mut num_frames, &mut flags, None, None)
                {
                    if e.code() == AUDCLNT_E_DEVICE_INVALIDATED {
                        self.try_recover();
                    }
                    break;
                }

                let sample_count = (num_frames * AUDIO_CHANNELS) as usize;
                let is_silent = (flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0;

                if is_silent || data_ptr.is_null() {
                    for _ in 0..sample_count {
                        self.buffer.push_back(0);
                    }
                } else {
                    let samples =
                        std::slice::from_raw_parts(data_ptr as *const i16, sample_count);
                    self.buffer.extend(samples.iter().copied());
                }

                let _ = self.capture_client.ReleaseBuffer(num_frames);

                // Tránh tích tụ trễ quá lớn (> 200ms)
                let max_samples = (AUDIO_SAMPLE_RATE * AUDIO_CHANNELS / 5) as usize;
                while self.buffer.len() > max_samples {
                    self.buffer.pop_front();
                }
            }
        }
    }

    /// Rút đúng `count` mẫu i16 (nếu thiếu tự động đệm 0 để tránh ngắt quãng khi hệ thống im lặng).
    pub fn pop_samples(&mut self, count: usize, enabled: bool, out: &mut [i16]) {
        self.poll_packets();
        for dst in out.iter_mut().take(count) {
            let s = self.buffer.pop_front().unwrap_or(0);
            *dst = if enabled { s } else { 0 };
        }
    }

    /// Xả sạch buffer đang tồn đọng (dùng khi đang Pause).
    pub fn drain(&mut self) {
        self.poll_packets();
        self.buffer.clear();
    }
}

impl Drop for WasapiCapture {
    fn drop(&mut self) {
        unsafe {
            let _ = self.audio_client.Stop();
            if self.com_initialized {
                CoUninitialize();
            }
        }
    }
}
