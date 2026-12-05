use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::InvalidateRect;
use windows::Win32::Media::MediaFoundation::{
    IMFAttributes, IMFMediaSource, IMFMediaType, IMFSourceReader, MFCreateAttributes,
    MFCreateMediaType, MFCreateSourceReaderFromMediaSource, MFEnumDeviceSources, MFMediaType_Video,
    MFShutdown, MFStartup, MFVideoFormat_RGB32, MFSTARTUP_NOSOCKET,
    MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME, MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
    MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID, MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK,
    MF_LOW_LATENCY, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE,
    MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, MF_SOURCE_READER_FIRST_VIDEO_STREAM,
};
use windows::Win32::System::Com::{
    CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_MULTITHREADED,
};

#[derive(Clone, Debug)]
pub struct WebcamDevice {
    pub name: String,
    pub index: usize,
}

pub struct WebcamFrame {
    pub width: usize,
    pub height: usize,
    pub bgra: Vec<u8>,
}

/// Liệt kê danh sách thiết bị Webcam trên máy thông qua Windows Media Foundation.
pub fn list_webcams() -> Vec<WebcamDevice> {
    let mut devices = Vec::new();
    unsafe {
        let com_ok = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        if MFStartup(MF_VERSION_COMPAT, MFSTARTUP_NOSOCKET).is_err() {
            if com_ok {
                CoUninitialize();
            }
            return devices;
        }

        let mut attrs: Option<IMFAttributes> = None;
        if MFCreateAttributes(&mut attrs, 1).is_ok() {
            if let Some(attrs) = attrs {
                let _ = attrs.SetGUID(
                    &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
                    &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
                );
                let mut pp_devices: *mut Option<windows::Win32::Media::MediaFoundation::IMFActivate> =
                    std::ptr::null_mut();
                let mut count: u32 = 0;
                if MFEnumDeviceSources(&attrs, &mut pp_devices, &mut count).is_ok()
                    && !pp_devices.is_null()
                {
                    let slice = std::slice::from_raw_parts(pp_devices, count as usize);
                    for (idx, activate_opt) in slice.iter().enumerate() {
                        if let Some(act) = activate_opt {
                            let mut name_ptr = PWSTR::null();
                            let mut name_len = 0u32;
                            let name = if act
                                .GetAllocatedString(
                                    &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME,
                                    &mut name_ptr,
                                    &mut name_len,
                                )
                                .is_ok()
                                && !name_ptr.is_null()
                            {
                                let s = PCWSTR(name_ptr.0).to_string().unwrap_or_else(|_| {
                                    format!("Camera {}", idx + 1)
                                });
                                CoTaskMemFree(Some(name_ptr.0 as *const _));
                                s
                            } else {
                                format!("Camera {}", idx + 1)
                            };
                            devices.push(WebcamDevice { name, index: idx });
                        }
                    }
                    CoTaskMemFree(Some(pp_devices as *const _));
                }
            }
        }

        let _ = MFShutdown();
        if com_ok {
            CoUninitialize();
        }
    }
    devices
}

const MF_VERSION_COMPAT: u32 = windows::Win32::Media::MediaFoundation::MF_VERSION;

pub struct WebcamRunner {
    stop_flag: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl WebcamRunner {
    pub fn start(
        device_index: usize,
        frame_slot: Arc<Mutex<Option<Arc<WebcamFrame>>>>,
        notify_hwnd: Arc<AtomicIsize>,
    ) -> Self {
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_clone = Arc::clone(&stop_flag);

        let handle = thread::spawn(move || {
            let _ = run_webcam_loop(device_index, &stop_clone, &frame_slot, &notify_hwnd);
        });

        Self {
            stop_flag,
            handle: Some(handle),
        }
    }

    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for WebcamRunner {
    fn drop(&mut self) {
        self.stop();
    }
}

fn run_webcam_loop(
    device_index: usize,
    stop_flag: &AtomicBool,
    frame_slot: &Arc<Mutex<Option<Arc<WebcamFrame>>>>,
    notify_hwnd: &Arc<AtomicIsize>,
) -> Result<(), String> {
    unsafe {
        let com_ok = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        MFStartup(MF_VERSION_COMPAT, MFSTARTUP_NOSOCKET)
            .map_err(|e| format!("MFStartup webcam failed: {}", e))?;

        let result = (|| -> Result<(), String> {
            let mut attrs: Option<IMFAttributes> = None;
            MFCreateAttributes(&mut attrs, 1)
                .map_err(|e| format!("MFCreateAttributes webcam failed: {}", e))?;
            let attrs = attrs.ok_or_else(|| "Missing webcam IMFAttributes".to_string())?;
            attrs
                .SetGUID(
                    &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
                    &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
                )
                .map_err(|e| format!("SetGUID vidcap failed: {}", e))?;

            let mut pp_devices: *mut Option<windows::Win32::Media::MediaFoundation::IMFActivate> =
                std::ptr::null_mut();
            let mut count: u32 = 0;
            MFEnumDeviceSources(&attrs, &mut pp_devices, &mut count)
                .map_err(|e| format!("MFEnumDeviceSources failed: {}", e))?;

            if pp_devices.is_null() || count == 0 {
                return Err("No webcam device found".to_string());
            }

            let slice = std::slice::from_raw_parts(pp_devices, count as usize);
            let idx = device_index.min((count - 1) as usize);
            let source: IMFMediaSource = slice[idx]
                .as_ref()
                .ok_or_else(|| "Failed to open webcam device".to_string())?
                .ActivateObject()
                .map_err(|e| format!("ActivateObject webcam failed: {}", e))?;

            let _ = &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK;
            CoTaskMemFree(Some(pp_devices as *const _));

            let mut reader_attrs: Option<IMFAttributes> = None;
            MFCreateAttributes(&mut reader_attrs, 2)
                .map_err(|e| format!("Create reader attrs failed: {}", e))?;
            if let Some(ra) = reader_attrs.as_ref() {
                let _ = ra.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1);
                let _ = ra.SetUINT32(&MF_LOW_LATENCY, 1);
            }

            let reader: IMFSourceReader =
                MFCreateSourceReaderFromMediaSource(&source, reader_attrs.as_ref())
                    .map_err(|e| format!("MFCreateSourceReaderFromMediaSource failed: {}", e))?;

            // Ưu tiên chuẩn mượt >= 29fps (720p/1080p) trước các chế độ FPS thấp gây trễ
            let mut best_native: Option<IMFMediaType> = None;
            let mut best_size: Option<(u32, u32)> = None;
            let mut best_score: u64 = 0;
            let mut m_idx: u32 = 0;
            while let Ok(native_type) =
                reader.GetNativeMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32, m_idx)
            {
                m_idx += 1;
                if let Ok(fs) = native_type.GetUINT64(&MF_MT_FRAME_SIZE) {
                    let nw = (fs >> 32) as u32;
                    let nh = (fs & 0xFFFF_FFFF) as u32;
                    let fps_val = native_type
                        .GetUINT64(&MF_MT_FRAME_RATE)
                        .map(|fr| {
                            let num = (fr >> 32) as u32;
                            let den = (fr & 0xFFFF_FFFF).max(1) as u32;
                            num / den
                        })
                        .unwrap_or(30);
                    if nw <= 1920 && nh <= 1080 && fps_val >= 20 {
                        let area = (nw as u64) * (nh as u64);
                        let fps_bonus = if fps_val >= 29 {
                            2_000_000 + (fps_val as u64) * 10_000
                        } else {
                            (fps_val as u64) * 5_000
                        };
                        let score = area + fps_bonus;
                        if score > best_score {
                            best_score = score;
                            best_size = Some((nw, nh));
                            best_native = Some(native_type);
                        }
                    }
                }
            }

            // Lock hardware camera stream to its native HD format first so it does not fall back to 640x480
            if let Some(ref native) = best_native {
                let _ = reader.SetCurrentMediaType(
                    MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32,
                    None,
                    native,
                );
            }

            let rgb_type: IMFMediaType =
                MFCreateMediaType().map_err(|e| format!("Create RGB32 MediaType failed: {}", e))?;
            let _ = rgb_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video);
            let _ = rgb_type.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32);
            if let Some((bw, bh)) = best_size {
                let packed = ((bw as u64) << 32) | (bh as u64);
                let _ = rgb_type.SetUINT64(&MF_MT_FRAME_SIZE, packed);
            }
            let _ = reader.SetCurrentMediaType(
                MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32,
                None,
                &rgb_type,
            );

            let current_type = reader
                .GetCurrentMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32)
                .map_err(|e| format!("GetCurrentMediaType webcam failed: {}", e))?;
            let frame_size = current_type
                .GetUINT64(&MF_MT_FRAME_SIZE)
                .map_err(|e| format!("Get webcam resolution failed: {}", e))?;
            let width = (frame_size >> 32) as usize;
            let height = (frame_size & 0xFFFF_FFFF) as usize;

            while !stop_flag.load(Ordering::Acquire) {
                let mut stream_flags = 0u32;
                let mut sample = None;
                let read_res = reader.ReadSample(
                    MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32,
                    0,
                    None,
                    Some(&mut stream_flags),
                    None,
                    Some(&mut sample),
                );
                if read_res.is_err() {
                    thread::sleep(Duration::from_millis(20));
                    continue;
                }

                if let Some(sample) = sample {
                    if let Ok(buffer) = sample.ConvertToContiguousBuffer() {
                        let mut data_ptr: *mut u8 = std::ptr::null_mut();
                        let mut cur_len: u32 = 0;
                        if buffer
                            .Lock(&mut data_ptr, None, Some(&mut cur_len))
                            .is_ok()
                        {
                            let expected = width * height * 4;
                            if (cur_len as usize) >= expected && !data_ptr.is_null() {
                                // Truyền thẳng BGRA vào Direct2D (zero channel-swap overhead)
                                let bgra = std::slice::from_raw_parts(data_ptr, expected).to_vec();
                                let arc_frame = Arc::new(WebcamFrame {
                                    width,
                                    height,
                                    bgra,
                                });
                                if let Ok(mut g) = frame_slot.lock() {
                                    *g = Some(arc_frame);
                                }
                                let raw = notify_hwnd.load(Ordering::Acquire);
                                if raw != 0 {
                                    let _ = InvalidateRect(HWND(raw as *mut _), None, false);
                                }
                            }
                            let _ = buffer.Unlock();
                        }
                    }
                } else {
                    thread::sleep(Duration::from_millis(10));
                }
            }

            let _ = source.Shutdown();
            Ok(())
        })();

        let _ = MFShutdown();
        if com_ok {
            CoUninitialize();
        }
        result
    }
}
