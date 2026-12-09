use crate::storage::config::{EncodingEngine, QualityPreset, VideoCodec};
use std::ffi::OsStr;
use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use windows::core::{GUID, Interface, PCWSTR, VARIANT};
use windows::Win32::Media::MediaFoundation::{
    eAVEncCommonRateControlMode_Quality, ICodecAPI, IMFAttributes, IMFMediaType, IMFSinkWriter,
    MFAudioFormat_AAC, MFAudioFormat_PCM, MFCreateAttributes, MFCreateMediaType,
    MFCreateMemoryBuffer, MFCreateSample, MFCreateSinkWriterFromURL, MFMediaType_Audio,
    MFMediaType_Video, MFShutdown, MFStartup, MFVideoFormat_AV1, MFVideoFormat_H264,
    MFVideoFormat_HEVC, MFVideoFormat_RGB32, MFVideoInterlace_Progressive,
    CODECAPI_AVEncCommonQuality, CODECAPI_AVEncCommonRateControlMode, MFSTARTUP_NOSOCKET,
    MF_MT_AUDIO_AVG_BYTES_PER_SECOND, MF_MT_AUDIO_BITS_PER_SAMPLE, MF_MT_AUDIO_BLOCK_ALIGNMENT,
    MF_MT_AUDIO_NUM_CHANNELS, MF_MT_AUDIO_SAMPLES_PER_SECOND, MF_MT_AVG_BITRATE,
    MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE,
    MF_MT_MAJOR_TYPE, MF_MT_MAX_KEYFRAME_SPACING, MF_MT_MPEG2_PROFILE, MF_MT_PIXEL_ASPECT_RATIO,
    MF_MT_SUBTYPE, MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, MF_SINK_WRITER_DISABLE_THROTTLING,
    MF_VERSION,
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
    #[allow(dead_code)]
    pub fn new(final_path: PathBuf, width: u32, height: u32, fps: u32) -> Result<Self, String> {
        Self::new_with_options(
            final_path,
            width,
            height,
            fps,
            EncodingEngine::Auto,
            VideoCodec::H264,
            QualityPreset::Auto,
        )
    }

    pub fn new_with_options(
        final_path: PathBuf,
        width: u32,
        height: u32,
        fps: u32,
        engine: EncodingEngine,
        codec: VideoCodec,
        quality: QualityPreset,
    ) -> Result<Self, String> {
        match Self::try_create(
            final_path.clone(),
            width,
            height,
            fps,
            engine,
            codec,
            quality,
        ) {
            Ok(sink) => Ok(sink),
            Err(err) if engine == EncodingEngine::Auto => {
                // Fallback an toàn về CPU Software H.264 nếu GPU/codec không khả dụng
                Self::try_create(
                    final_path,
                    width,
                    height,
                    fps,
                    EncodingEngine::Cpu,
                    VideoCodec::H264,
                    quality,
                )
                .map_err(|fb_err| format!("{} (fallback failed: {})", err, fb_err))
            }
            Err(err) => Err(err),
        }
    }

    fn try_create(
        final_path: PathBuf,
        width: u32,
        height: u32,
        fps: u32,
        engine: EncodingEngine,
        codec: VideoCodec,
        quality: QualityPreset,
    ) -> Result<Self, String> {
        // Đảm bảo kích thước chẵn cho bộ mã hóa video
        let width = (width & !1).max(2);
        let height = (height & !1).max(2);

        let tmp_name = format!(
            "{}.tmp.mp4",
            final_path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("mirecord")
        );
        let tmp_path = final_path.with_file_name(tmp_name);

        unsafe {
            let com_hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            let com_initialized = com_hr.is_ok();

            MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET)
                .map_err(|e| format!("MFStartup failed: {}", e))?;

            let mut attrs: Option<IMFAttributes> = None;
            MFCreateAttributes(&mut attrs, 2)
                .map_err(|e| format!("MFCreateAttributes failed: {}", e))?;
            let attrs = attrs.ok_or_else(|| "Failed to create IMFAttributes".to_string())?;
            let hw_flag = if engine == EncodingEngine::Cpu { 0 } else { 1 };
            let _ = attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, hw_flag);
            let _ = attrs.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1);

            let wide_tmp = to_wide_null(&tmp_path);
            let writer = MFCreateSinkWriterFromURL(PCWSTR(wide_tmp.as_ptr()), None, &attrs)
                .map_err(|e| format!("MFCreateSinkWriterFromURL failed: {}", e))?;

            // 1. Video Output (H.264 / HEVC / AV1 với mức bitrate tối ưu theo QualityPreset & độ phân giải)
            let fps_mult = (fps / 30).max(1);
            let pixels = width * height;
            let codec_factor_num = match codec {
                VideoCodec::H264 => 10,
                VideoCodec::Hevc => 7,
                VideoCodec::Av1 => 6,
            };
            let base_bitrate = match quality {
                QualityPreset::Compact => (pixels * 2 * fps_mult).clamp(2_500_000, 6_000_000),
                QualityPreset::Auto => {
                    // Tự động cân chỉnh theo độ phân giải, FPS và hiệu suất nén của Codec
                    if pixels <= 1_280 * 720 {
                        (pixels * 3 * fps_mult).clamp(3_000_000, 6_500_000)
                    } else if pixels <= 1_920 * 1_080 {
                        (pixels * 3 * fps_mult).clamp(5_000_000, 10_000_000)
                    } else {
                        (pixels * 3 * fps_mult).clamp(10_000_000, 24_000_000)
                    }
                }
                QualityPreset::High => (pixels * 10 * fps_mult).clamp(20_000_000, 44_000_000),
            };
            let target_bitrate = (base_bitrate * codec_factor_num / 10).max(2_000_000);
            let subtype = match codec {
                VideoCodec::H264 => MFVideoFormat_H264,
                VideoCodec::Hevc => MFVideoFormat_HEVC,
                VideoCodec::Av1 => MFVideoFormat_AV1,
            };
            let video_out: IMFMediaType = MFCreateMediaType()
                .map_err(|e| format!("Create video_out MediaType failed: {}", e))?;
            video_out
                .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                .map_err(|e| format!("Set video major type failed: {}", e))?;
            video_out
                .SetGUID(&MF_MT_SUBTYPE, &subtype)
                .map_err(|e| format!("Set video codec subtype failed: {}", e))?;
            video_out
                .SetUINT32(&MF_MT_AVG_BITRATE, target_bitrate)
                .map_err(|e| format!("Set bitrate failed: {}", e))?;
            if codec == VideoCodec::H264 {
                let _ = video_out.SetUINT32(&MF_MT_MPEG2_PROFILE, 100); // eAVEncH264VProfile_High
            }
            let _ = video_out.SetUINT32(&MF_MT_MAX_KEYFRAME_SPACING, fps * 4);
            video_out
                .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
                .map_err(|e| format!("Set interlace failed: {}", e))?;
            video_out
                .SetUINT64(&MF_MT_FRAME_SIZE, pack_u64(width, height))
                .map_err(|e| format!("Set frame size failed: {}", e))?;
            video_out
                .SetUINT64(&MF_MT_FRAME_RATE, pack_u64(fps, 1))
                .map_err(|e| format!("Set frame rate failed: {}", e))?;
            video_out
                .SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u64(1, 1))
                .map_err(|e| format!("Set PAR failed: {}", e))?;

            let video_stream_index = writer
                .AddStream(&video_out)
                .map_err(|e| format!("AddStream video failed: {}", e))?;

            // 2. Video Input (RGB32 / BGRA top-down)
            let video_in: IMFMediaType = MFCreateMediaType()
                .map_err(|e| format!("Create video_in MediaType failed: {}", e))?;
            video_in
                .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                .map_err(|e| format!("Set video_in major type failed: {}", e))?;
            video_in
                .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)
                .map_err(|e| format!("Set RGB32 subtype failed: {}", e))?;
            video_in
                .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
                .map_err(|e| format!("Set video_in interlace failed: {}", e))?;
            video_in
                .SetUINT64(&MF_MT_FRAME_SIZE, pack_u64(width, height))
                .map_err(|e| format!("Set video_in frame size failed: {}", e))?;
            video_in
                .SetUINT64(&MF_MT_FRAME_RATE, pack_u64(fps, 1))
                .map_err(|e| format!("Set video_in frame rate failed: {}", e))?;
            video_in
                .SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u64(1, 1))
                .map_err(|e| format!("Set video_in PAR failed: {}", e))?;
            video_in
                .SetUINT32(&MF_MT_DEFAULT_STRIDE, width * 4)
                .map_err(|e| format!("Set default stride failed: {}", e))?;

            writer
                .SetInputMediaType(video_stream_index, &video_in, None)
                .map_err(|e| format!("SetInputMediaType video failed: {}", e))?;

            // Kích hoạt Quality-Based VBR để giảm mạnh dung lượng khi quay màn hình tĩnh
            let mut raw_api: *mut std::ffi::c_void = std::ptr::null_mut();
            if writer
                .GetServiceForStream(
                    video_stream_index,
                    &GUID::zeroed(),
                    &ICodecAPI::IID,
                    &mut raw_api,
                )
                .is_ok()
                && !raw_api.is_null()
            {
                let codec_api = ICodecAPI::from_raw(raw_api);
                let rc_mode = VARIANT::from(eAVEncCommonRateControlMode_Quality.0 as u32);
                let _ = codec_api.SetValue(&CODECAPI_AVEncCommonRateControlMode, &rc_mode);
                let q_val = VARIANT::from(quality.vbr_quality());
                let _ = codec_api.SetValue(&CODECAPI_AVEncCommonQuality, &q_val);
            }

            // 3. Audio Output (AAC 48kHz Stereo 192kbps cho Auto/High, 128kbps cho Compact)
            let audio_avg_bytes = match quality {
                QualityPreset::Compact => 16_000,
                QualityPreset::Auto | QualityPreset::High => 24_000,
            };
            let audio_out: IMFMediaType = MFCreateMediaType()
                .map_err(|e| format!("Create audio_out MediaType failed: {}", e))?;
            audio_out
                .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)
                .map_err(|e| format!("Set audio_out major failed: {}", e))?;
            audio_out
                .SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC)
                .map_err(|e| format!("Set AAC subtype failed: {}", e))?;
            audio_out
                .SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, AUDIO_BITS_PER_SAMPLE)
                .map_err(|e| format!("Set audio bits failed: {}", e))?;
            audio_out
                .SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, AUDIO_CHANNELS)
                .map_err(|e| format!("Set audio channels failed: {}", e))?;
            audio_out
                .SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, AUDIO_SAMPLE_RATE)
                .map_err(|e| format!("Set audio sample rate failed: {}", e))?;
            audio_out
                .SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, audio_avg_bytes)
                .map_err(|e| format!("Set AAC bitrate failed: {}", e))?;

            let audio_stream_index = writer
                .AddStream(&audio_out)
                .map_err(|e| format!("AddStream audio failed: {}", e))?;

            // 4. Audio Input (PCM 48kHz Stereo 16-bit)
            let block_align = AUDIO_CHANNELS * (AUDIO_BITS_PER_SAMPLE / 8);
            let audio_in: IMFMediaType = MFCreateMediaType()
                .map_err(|e| format!("Create audio_in MediaType failed: {}", e))?;
            audio_in
                .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)
                .map_err(|e| format!("Set audio_in major failed: {}", e))?;
            audio_in
                .SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)
                .map_err(|e| format!("Set PCM subtype failed: {}", e))?;
            audio_in
                .SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, AUDIO_BITS_PER_SAMPLE)
                .map_err(|e| format!("Set audio_in bits failed: {}", e))?;
            audio_in
                .SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, AUDIO_CHANNELS)
                .map_err(|e| format!("Set audio_in channels failed: {}", e))?;
            audio_in
                .SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, AUDIO_SAMPLE_RATE)
                .map_err(|e| format!("Set audio_in rate failed: {}", e))?;
            audio_in
                .SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, block_align)
                .map_err(|e| format!("Set block align failed: {}", e))?;
            audio_in
                .SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, AUDIO_SAMPLE_RATE * block_align)
                .map_err(|e| format!("Set avg bytes/s failed: {}", e))?;

            writer
                .SetInputMediaType(audio_stream_index, &audio_in, None)
                .map_err(|e| format!("SetInputMediaType audio failed: {}", e))?;

            writer
                .BeginWriting()
                .map_err(|e| format!("BeginWriting failed: {}", e))?;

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
                "Video frame size mismatch: got {}, expected {}",
                bgra.len(),
                expected_len
            ));
        }

        unsafe {
            let buffer = MFCreateMemoryBuffer(expected_len as u32)
                .map_err(|e| format!("MFCreateMemoryBuffer video failed: {}", e))?;
            let mut dest_ptr: *mut u8 = std::ptr::null_mut();
            buffer
                .Lock(&mut dest_ptr, None, None)
                .map_err(|e| format!("Buffer Lock video failed: {}", e))?;
            std::ptr::copy_nonoverlapping(bgra.as_ptr(), dest_ptr, expected_len);
            buffer
                .Unlock()
                .map_err(|e| format!("Buffer Unlock video failed: {}", e))?;
            buffer
                .SetCurrentLength(expected_len as u32)
                .map_err(|e| format!("SetCurrentLength video failed: {}", e))?;

            let sample = MFCreateSample()
                .map_err(|e| format!("MFCreateSample video failed: {}", e))?;
            sample
                .AddBuffer(&buffer)
                .map_err(|e| format!("AddBuffer video failed: {}", e))?;
            sample
                .SetSampleTime(pts_100ns)
                .map_err(|e| format!("SetSampleTime video failed: {}", e))?;
            let duration_100ns = 10_000_000i64 / (self.fps.max(1) as i64);
            sample
                .SetSampleDuration(duration_100ns)
                .map_err(|e| format!("SetSampleDuration video failed: {}", e))?;

            self.writer
                .WriteSample(self.video_stream_index, &sample)
                .map_err(|e| format!("WriteSample video failed: {}", e))
        }
    }

    pub fn write_audio_pcm(&self, pcm_bytes: &[u8], pts_100ns: i64) -> Result<(), String> {
        if pcm_bytes.is_empty() {
            return Ok(());
        }
        unsafe {
            let buffer = MFCreateMemoryBuffer(pcm_bytes.len() as u32)
                .map_err(|e| format!("MFCreateMemoryBuffer audio failed: {}", e))?;
            let mut dest_ptr: *mut u8 = std::ptr::null_mut();
            buffer
                .Lock(&mut dest_ptr, None, None)
                .map_err(|e| format!("Buffer Lock audio failed: {}", e))?;
            std::ptr::copy_nonoverlapping(pcm_bytes.as_ptr(), dest_ptr, pcm_bytes.len());
            buffer
                .Unlock()
                .map_err(|e| format!("Buffer Unlock audio failed: {}", e))?;
            buffer
                .SetCurrentLength(pcm_bytes.len() as u32)
                .map_err(|e| format!("SetCurrentLength audio failed: {}", e))?;

            let sample = MFCreateSample()
                .map_err(|e| format!("MFCreateSample audio failed: {}", e))?;
            sample
                .AddBuffer(&buffer)
                .map_err(|e| format!("AddBuffer audio failed: {}", e))?;
            sample
                .SetSampleTime(pts_100ns)
                .map_err(|e| format!("SetSampleTime audio failed: {}", e))?;

            let bytes_per_sec = (AUDIO_SAMPLE_RATE * AUDIO_CHANNELS * (AUDIO_BITS_PER_SAMPLE / 8)) as i64;
            let duration_100ns = (pcm_bytes.len() as i64 * 10_000_000) / bytes_per_sec;
            sample
                .SetSampleDuration(duration_100ns)
                .map_err(|e| format!("SetSampleDuration audio failed: {}", e))?;

            self.writer
                .WriteSample(self.audio_stream_index, &sample)
                .map_err(|e| format!("WriteSample audio failed: {}", e))
        }
    }

    pub fn finalize(&mut self) -> Result<PathBuf, String> {
        if self.finalized {
            return Ok(self.final_path.clone());
        }
        self.finalized = true;

        unsafe {
            self.writer
                .Finalize()
                .map_err(|e| format!("IMFSinkWriter::Finalize failed: {}", e))?;
        }

        if self.tmp_path.exists() {
            fs::rename(&self.tmp_path, &self.final_path).map_err(|e| {
                format!(
                    "Failed to rename temporary file {:?} to {:?}: {}",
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
