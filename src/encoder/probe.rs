use crate::storage::config::{EncodingEngine, VideoCodec};
use windows::Win32::Media::MediaFoundation::{
    IMFActivate, MFShutdown, MFStartup, MFTEnumEx, MFMediaType_Video, MFSTARTUP_NOSOCKET,
    MFVideoFormat_AV1, MFVideoFormat_H264, MFVideoFormat_HEVC, MFT_CATEGORY_VIDEO_ENCODER,
    MFT_ENUM_FLAG_HARDWARE, MFT_ENUM_FLAG_SORTANDFILTER, MFT_REGISTER_TYPE_INFO, MF_VERSION,
};
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_MULTITHREADED};

#[derive(Clone, Debug)]
pub struct EncoderCapabilities {
    pub has_hw_h264: bool,
    pub has_hw_hevc: bool,
    pub has_hw_av1: bool,
}

impl EncoderCapabilities {
    pub fn supports_codec(&self, codec: VideoCodec, engine: EncodingEngine) -> bool {
        match (codec, engine) {
            (VideoCodec::H264, _) => true,
            (VideoCodec::Hevc, EncodingEngine::Cpu) => true,
            (VideoCodec::Hevc, _) => self.has_hw_hevc,
            (VideoCodec::Av1, EncodingEngine::Cpu) => false,
            (VideoCodec::Av1, _) => self.has_hw_av1,
        }
    }
}

fn has_hardware_encoder_for(subtype: &windows::core::GUID) -> bool {
    unsafe {
        let out_info = MFT_REGISTER_TYPE_INFO {
            guidMajorType: MFMediaType_Video,
            guidSubtype: *subtype,
        };
        let mut activates: *mut Option<IMFActivate> = std::ptr::null_mut();
        let mut count: u32 = 0;
        let hr = MFTEnumEx(
            MFT_CATEGORY_VIDEO_ENCODER,
            MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER,
            None,
            Some(&out_info),
            &mut activates,
            &mut count,
        );
        if hr.is_ok() && !activates.is_null() {
            let slice = std::slice::from_raw_parts_mut(activates, count as usize);
            for item in slice.iter_mut() {
                drop(item.take());
            }
            CoTaskMemFree(Some(activates as *const _));
            count > 0
        } else {
            false
        }
    }
}

/// Dò khả năng mã hóa phần cứng (NVENC / AMF / QSV) thông qua Media Foundation MFT.
pub fn probe_encoder_capabilities() -> EncoderCapabilities {
    unsafe {
        let com_ok = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let mf_ok = MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET).is_ok();

        let caps = if mf_ok {
            EncoderCapabilities {
                has_hw_h264: has_hardware_encoder_for(&MFVideoFormat_H264),
                has_hw_hevc: has_hardware_encoder_for(&MFVideoFormat_HEVC),
                has_hw_av1: has_hardware_encoder_for(&MFVideoFormat_AV1),
            }
        } else {
            EncoderCapabilities {
                has_hw_h264: false,
                has_hw_hevc: false,
                has_hw_av1: false,
            }
        };

        if mf_ok {
            let _ = MFShutdown();
        }
        if com_ok {
            CoUninitialize();
        }
        caps
    }
}
