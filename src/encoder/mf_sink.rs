use std::ffi::OsStr;
use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use windows::core::PCWSTR;
use windows::Win32::Media::MediaFoundation::{
    IMFAttributes, IMFMediaType, IMFSinkWriter, MFAudioFormat_AAC, MFAudioFormat_PCM,
    MFCreateAttributes, MFCreateMediaType, MFCreateMemoryBuffer, MFCreateSample,
    MFCreateSinkWriterFromURL, MFMediaType_Audio, MFMediaType_Video, MFShutdown, MFStartup,
    MFVideoFormat_H264, MFVideoFormat_RGB32, MFVideoInterlace_Progressive,
    MFSTARTUP_NOSOCKET, MF_MT_AUDIO_AVG_BYTES_PER_SECOND, MF_MT_AUDIO_BITS_PER_SAMPLE,
    MF_MT_AUDIO_BLOCK_ALIGNMENT, MF_MT_AUDIO_NUM_CHANNELS, MF_MT_AUDIO_SAMPLES_PER_SECOND,
    MF_MT_AVG_BITRATE, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE,
    MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE,
    MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, MF_SINK_WRITER_DISABLE_THROTTLING, MF_VERSION,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

pub const AUDIO_SAMPLE_RATE: u32 = 48_000;
pub const AUDIO_CHANNELS: u32 = 2;
pub const AUDIO_BITS_PER_SAMPLE: u32 = 16;

fn pack_u64(high: u32, low: u32) -> u64 {
    ((high as u64) << 32) | (low as u64)
}

fn to_wide_null(path: &Path) -> Vec<u16> {
    OsStr::new(path.as_os_str())
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// Bộ nén & đóng gói MP4 sử dụng Windows Media Foundation (H.264 + AAC).
pub struct MfMp4Sink {
    writer: IMFSinkWriter,
    video_stream_index: u32,
    audio_stream_index: u32,
    width: u32,
    height: u32,
    fps: u32,
    tmp_path: PathBuf,
    final_path: PathBuf,
    finalized: bool,
    com_initialized: bool,
}

impl MfMp4Sink {
    pub fn new(final_path: PathBuf, width: u32, height: u32, fps: u32) -> Result<Self, String> {
        // Đảm bảo kích thước chẵn cho bộ mã hóa H.264
        let width = (width & !1).max(2);
        let height = (height & !1).max(2);

        let tmp_name = format!(
            "{}.tmp.mp4",
            final_path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("MiRecorder")
        );
        let tmp_path = final_path.with_file_name(tmp_name);

        unsafe {
            let com_hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            let com_initialized = com_hr.is_ok();

            MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET)
                .map_err(|e| format!("MFStartup thất bại: {}", e))?;

            let mut attrs: Option<IMFAttributes> = None;
            MFCreateAttributes(&mut attrs, 2)
                .map_err(|e| format!("MFCreateAttributes thất bại: {}", e))?;
            let attrs = attrs.ok_or_else(|| "Không tạo được IMFAttributes".to_string())?;
            let _ = attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1);
            let _ = attrs.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1);

            let wide_tmp = to_wide_null(&tmp_path);
            let writer = MFCreateSinkWriterFromURL(PCWSTR(wide_tmp.as_ptr()), None, &attrs)
                .map_err(|e| format!("MFCreateSinkWriterFromURL thất bại: {}", e))?;

            // 1. Cấu hình Video Output (H.264)
            let video_out: IMFMediaType = MFCreateMediaType()
                .map_err(|e| format!("Tạo video_out MediaType lỗi: {}", e))?;
            video_out
                .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                .map_err(|e| format!("Set video major type lỗi: {}", e))?;
            video_out
                .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)
                .map_err(|e| format!("Set H264 subtype lỗi: {}", e))?;
            video_out
                .SetUINT32(&MF_MT_AVG_BITRATE, 8_000_000)
                .map_err(|e| format!("Set bitrate lỗi: {}", e))?;
            video_out
                .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
                .map_err(|e| format!("Set interlace lỗi: {}", e))?;
            video_out
                .SetUINT64(&MF_MT_FRAME_SIZE, pack_u64(width, height))
                .map_err(|e| format!("Set frame size lỗi: {}", e))?;
            video_out
                .SetUINT64(&MF_MT_FRAME_RATE, pack_u64(fps, 1))
                .map_err(|e| format!("Set frame rate lỗi: {}", e))?;
            video_out
                .SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u64(1, 1))
                .map_err(|e| format!("Set PAR lỗi: {}", e))?;

            let video_stream_index = writer
                .AddStream(&video_out)
                .map_err(|e| format!("AddStream video lỗi: {}", e))?;

            // 2. Cấu hình Video Input (RGB32 / BGRA top-down)
            let video_in: IMFMediaType = MFCreateMediaType()
                .map_err(|e| format!("Tạo video_in MediaType lỗi: {}", e))?;
            video_in
                .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                .map_err(|e| format!("Set video_in major type lỗi: {}", e))?;
            video_in
                .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)
                .map_err(|e| format!("Set RGB32 subtype lỗi: {}", e))?;
            video_in
                .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
                .map_err(|e| format!("Set video_in interlace lỗi: {}", e))?;
            video_in
                .SetUINT64(&MF_MT_FRAME_SIZE, pack_u64(width, height))
                .map_err(|e| format!("Set video_in frame size lỗi: {}", e))?;
            video_in
                .SetUINT64(&MF_MT_FRAME_RATE, pack_u64(fps, 1))
                .map_err(|e| format!("Set video_in frame rate lỗi: {}", e))?;
            video_in
                .SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u64(1, 1))
                .map_err(|e| format!("Set video_in PAR lỗi: {}", e))?;
            video_in
                .SetUINT32(&MF_MT_DEFAULT_STRIDE, width * 4)
                .map_err(|e| format!("Set default stride lỗi: {}", e))?;

            writer
                .SetInputMediaType(video_stream_index, &video_in, None)
                .map_err(|e| format!("SetInputMediaType video lỗi: {}", e))?;

            // 3. Cấu hình Audio Output (AAC 48kHz Stereo 128kbps)
            let audio_out: IMFMediaType = MFCreateMediaType()
                .map_err(|e| format!("Tạo audio_out MediaType lỗi: {}", e))?;
            audio_out
                .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)
                .map_err(|e| format!("Set audio_out major lỗi: {}", e))?;
            audio_out
                .SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC)
                .map_err(|e| format!("Set AAC subtype lỗi: {}", e))?;
            audio_out
                .SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, AUDIO_BITS_PER_SAMPLE)
                .map_err(|e| format!("Set audio bits lỗi: {}", e))?;
            audio_out
                .SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, AUDIO_CHANNELS)
                .map_err(|e| format!("Set audio channels lỗi: {}", e))?;
            audio_out
                .SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, AUDIO_SAMPLE_RATE)
                .map_err(|e| format!("Set audio sample rate lỗi: {}", e))?;
            audio_out
                .SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 16_000)
                .map_err(|e| format!("Set AAC bitrate lỗi: {}", e))?;

            let audio_stream_index = writer
                .AddStream(&audio_out)
                .map_err(|e| format!("AddStream audio lỗi: {}", e))?;

            // 4. Cấu hình Audio Input (PCM 48kHz Stereo 16-bit)
            let block_align = AUDIO_CHANNELS * (AUDIO_BITS_PER_SAMPLE / 8);
            let audio_in: IMFMediaType = MFCreateMediaType()
                .map_err(|e| format!("Tạo audio_in MediaType lỗi: {}", e))?;
            audio_in
                .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)
                .map_err(|e| format!("Set audio_in major lỗi: {}", e))?;
            audio_in
                .SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)
                .map_err(|e| format!("Set PCM subtype lỗi: {}", e))?;
            audio_in
                .SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, AUDIO_BITS_PER_SAMPLE)
                .map_err(|e| format!("Set audio_in bits lỗi: {}", e))?;
            audio_in
                .SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, AUDIO_CHANNELS)
                .map_err(|e| format!("Set audio_in channels lỗi: {}", e))?;
            audio_in
                .SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, AUDIO_SAMPLE_RATE)
                .map_err(|e| format!("Set audio_in rate lỗi: {}", e))?;
            audio_in
                .SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, block_align)
                .map_err(|e| format!("Set block align lỗi: {}", e))?;
            audio_in
                .SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, AUDIO_SAMPLE_RATE * block_align)
                .map_err(|e| format!("Set avg bytes/s lỗi: {}", e))?;

            writer
                .SetInputMediaType(audio_stream_index, &audio_in, None)
                .map_err(|e| format!("SetInputMediaType audio lỗi: {}", e))?;

            writer
                .BeginWriting()
                .map_err(|e| format!("BeginWriting thất bại: {}", e))?;

            Ok(Self {
                writer,
                video_stream_index,
                audio_stream_index,
                width,
                height,
                fps,
                tmp_path,
                final_path,
                finalized: false,
                com_initialized,
            })
        }
    }

    pub fn write_video_frame(&self, bgra: &[u8], pts_100ns: i64) -> Result<(), String> {
        let expected_len = (self.width * self.height * 4) as usize;
        if bgra.len() < expected_len {
            return Err(format!(
                "Kích thước frame video không khớp: nhận {}, cần {}",
                bgra.len(),
                expected_len
            ));
        }

        unsafe {
            let buffer = MFCreateMemoryBuffer(expected_len as u32)
                .map_err(|e| format!("MFCreateMemoryBuffer video lỗi: {}", e))?;
            let mut dest_ptr: *mut u8 = std::ptr::null_mut();
            buffer
                .Lock(&mut dest_ptr, None, None)
                .map_err(|e| format!("Buffer Lock video lỗi: {}", e))?;
            std::ptr::copy_nonoverlapping(bgra.as_ptr(), dest_ptr, expected_len);
            buffer
                .Unlock()
                .map_err(|e| format!("Buffer Unlock video lỗi: {}", e))?;
            buffer
                .SetCurrentLength(expected_len as u32)
                .map_err(|e| format!("SetCurrentLength video lỗi: {}", e))?;

            let sample = MFCreateSample()
                .map_err(|e| format!("MFCreateSample video lỗi: {}", e))?;
            sample
                .AddBuffer(&buffer)
                .map_err(|e| format!("AddBuffer video lỗi: {}", e))?;
            sample
                .SetSampleTime(pts_100ns)
                .map_err(|e| format!("SetSampleTime video lỗi: {}", e))?;
            let duration_100ns = 10_000_000i64 / (self.fps.max(1) as i64);
            sample
                .SetSampleDuration(duration_100ns)
                .map_err(|e| format!("SetSampleDuration video lỗi: {}", e))?;

            self.writer
                .WriteSample(self.video_stream_index, &sample)
                .map_err(|e| format!("WriteSample video lỗi: {}", e))
        }
    }

    pub fn write_audio_pcm(&self, pcm_bytes: &[u8], pts_100ns: i64) -> Result<(), String> {
        if pcm_bytes.is_empty() {
            return Ok(());
        }
        unsafe {
            let buffer = MFCreateMemoryBuffer(pcm_bytes.len() as u32)
                .map_err(|e| format!("MFCreateMemoryBuffer audio lỗi: {}", e))?;
            let mut dest_ptr: *mut u8 = std::ptr::null_mut();
            buffer
                .Lock(&mut dest_ptr, None, None)
                .map_err(|e| format!("Buffer Lock audio lỗi: {}", e))?;
            std::ptr::copy_nonoverlapping(pcm_bytes.as_ptr(), dest_ptr, pcm_bytes.len());
            buffer
                .Unlock()
                .map_err(|e| format!("Buffer Unlock audio lỗi: {}", e))?;
            buffer
                .SetCurrentLength(pcm_bytes.len() as u32)
                .map_err(|e| format!("SetCurrentLength audio lỗi: {}", e))?;

            let sample = MFCreateSample()
                .map_err(|e| format!("MFCreateSample audio lỗi: {}", e))?;
            sample
                .AddBuffer(&buffer)
                .map_err(|e| format!("AddBuffer audio lỗi: {}", e))?;
            sample
                .SetSampleTime(pts_100ns)
                .map_err(|e| format!("SetSampleTime audio lỗi: {}", e))?;

            let bytes_per_sec = (AUDIO_SAMPLE_RATE * AUDIO_CHANNELS * (AUDIO_BITS_PER_SAMPLE / 8)) as i64;
            let duration_100ns = (pcm_bytes.len() as i64 * 10_000_000) / bytes_per_sec;
            sample
                .SetSampleDuration(duration_100ns)
                .map_err(|e| format!("SetSampleDuration audio lỗi: {}", e))?;

            self.writer
                .WriteSample(self.audio_stream_index, &sample)
                .map_err(|e| format!("WriteSample audio lỗi: {}", e))
        }
    }

    /// Hoàn tất ghi moov atom và chuyển file tạm sang file .mp4 đích (atomic rename).
    pub fn finalize(&mut self) -> Result<PathBuf, String> {
        if self.finalized {
            return Ok(self.final_path.clone());
        }
        self.finalized = true;

        unsafe {
            self.writer
                .Finalize()
                .map_err(|e| format!("IMFSinkWriter::Finalize thất bại: {}", e))?;
        }

        if self.tmp_path.exists() {
            fs::rename(&self.tmp_path, &self.final_path).map_err(|e| {
                format!(
                    "Không thể đổi tên file tạm {:?} sang {:?}: {}",
                    self.tmp_path, self.final_path, e
                )
            })?;
        }

        Ok(self.final_path.clone())
    }
}

impl Drop for MfMp4Sink {
    fn drop(&mut self) {
        if !self.finalized {
            let _ = self.finalize();
        }
        unsafe {
            let _ = MFShutdown();
            if self.com_initialized {
                CoUninitialize();
            }
        }
    }
}
