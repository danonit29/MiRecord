use crate::capture::d3d::D3dContext;
use crate::platform::win32::get_primary_screen_size;
use windows::core::Interface;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Texture2D, D3D11_CPU_ACCESS_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIOutputDuplication, IDXGIResource, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject,
    GetDC, GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, SRCCOPY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DrawIconEx, GetCursorInfo, GetIconInfo, CURSORINFO, CURSOR_SHOWING, DI_NORMAL, HICON, ICONINFO,
};

enum CaptureBackend {
    Dxgi {
        d3d: D3dContext,
        duplication: IDXGIOutputDuplication,
        staging: Option<ID3D11Texture2D>,
    },
    Gdi,
}

/// Bộ bắt hình màn hình chính: ưu tiên DXGI Desktop Duplication (GPU), tự fallback sang GDI nếu cần.
pub struct ScreenCapturer {
    backend: CaptureBackend,
    pub width: u32,
    pub height: u32,
    last_frame: Vec<u8>,
}

impl ScreenCapturer {
    pub fn new() -> Result<Self, String> {
        if let Ok(d3d) = D3dContext::new() {
            if let Ok((duplication, width, height)) = d3d.create_duplication() {
                let last_frame = vec![0u8; (width * height * 4) as usize];
                let mut cap = Self {
                    backend: CaptureBackend::Dxgi {
                        d3d,
                        duplication,
                        staging: None,
                    },
                    width,
                    height,
                    last_frame,
                };
                // Seed initial desktop frame via GDI so first DXGI timeouts never emit a black frame.
                let _ = cap.capture_gdi();
                return Ok(cap);
            }
        }

        let (width, height) = get_primary_screen_size();
        let last_frame = vec![0u8; (width * height * 4) as usize];
        Ok(Self {
            backend: CaptureBackend::Gdi,
            width,
            height,
            last_frame,
        })
    }

    /// Chụp 1 frame BGRA (top-down, kích thước `width * height * 4`).
    /// Nếu màn hình không đổi (DXGI timeout), trả về bản sao frame gần nhất để giữ nhịp FPS ổn định.
    pub fn capture_frame(&mut self) -> Result<Vec<u8>, String> {
        let mut fallback_to_gdi = false;

        if let CaptureBackend::Dxgi {
            d3d,
            duplication,
            staging,
        } = &mut self.backend
        {
            unsafe {
                let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
                let mut resource: Option<IDXGIResource> = None;
                match duplication.AcquireNextFrame(16, &mut frame_info, &mut resource) {
                    Ok(()) => {
                        // Only copy the desktop texture when a new desktop image was actually presented;
                        // cursor-only updates have LastPresentTime == 0 and must not overwrite last_frame.
                        if frame_info.LastPresentTime != 0 {
                            if let Some(res) = resource {
                                if let Ok(tex) = res.cast::<ID3D11Texture2D>() {
                                    let mut desc = D3D11_TEXTURE2D_DESC::default();
                                    tex.GetDesc(&mut desc);

                                    let need_staging = staging.is_none();
                                    if need_staging {
                                        let mut staging_desc = desc;
                                        staging_desc.Usage = D3D11_USAGE_STAGING;
                                        staging_desc.BindFlags = 0;
                                        staging_desc.CPUAccessFlags =
                                            D3D11_CPU_ACCESS_READ.0 as u32;
                                        staging_desc.MiscFlags = 0;
                                        let mut new_staging = None;
                                        if d3d
                                            .device
                                            .CreateTexture2D(
                                                &staging_desc,
                                                None,
                                                Some(&mut new_staging),
                                            )
                                            .is_ok()
                                        {
                                            *staging = new_staging;
                                        }
                                    }

                                    if let Some(st) = staging.as_ref() {
                                        d3d.context.CopyResource(st, &tex);
                                        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                                        if d3d
                                            .context
                                            .Map(st, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                                            .is_ok()
                                        {
                                            let row_bytes = (self.width * 4) as usize;
                                            let pitch = mapped.RowPitch as usize;
                                            let src_base = mapped.pData as *const u8;
                                            let max_h = self.height.min(desc.Height) as usize;
                                            for y in 0..max_h {
                                                let src_row = std::slice::from_raw_parts(
                                                    src_base.add(y * pitch),
                                                    row_bytes,
                                                );
                                                let dst_start = y * row_bytes;
                                                self.last_frame
                                                    [dst_start..dst_start + row_bytes]
                                                    .copy_from_slice(src_row);
                                            }
                                            d3d.context.Unmap(st, 0);
                                        }
                                    }
                                }
                            }
                        }
                        let _ = duplication.ReleaseFrame();
                        let mut out = self.last_frame.clone();
                        composite_mouse_cursor(&mut out, self.width, self.height);
                        return Ok(out);
                    }
                    Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => {
                        let mut out = self.last_frame.clone();
                        composite_mouse_cursor(&mut out, self.width, self.height);
                        return Ok(out);
                    }
                    Err(_) => {
                        fallback_to_gdi = true;
                    }
                }
            }
        }

        if fallback_to_gdi {
            self.backend = CaptureBackend::Gdi;
        }

        self.capture_gdi()?;
        let mut out = self.last_frame.clone();
        composite_mouse_cursor(&mut out, self.width, self.height);
        Ok(out)
    }

    fn capture_gdi(&mut self) -> Result<(), String> {
        unsafe {
            let hdc_screen = GetDC(None);
            if hdc_screen.is_invalid() {
                return Err("GDI GetDC(None) failed".to_string());
            }
            let hdc_mem = CreateCompatibleDC(hdc_screen);
            let hbitmap = CreateCompatibleBitmap(hdc_screen, self.width as i32, self.height as i32);
            let old_obj = SelectObject(hdc_mem, hbitmap);

            let _ = BitBlt(
                hdc_mem,
                0,
                0,
                self.width as i32,
                self.height as i32,
                hdc_screen,
                0,
                0,
                SRCCOPY,
            );

            let mut bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: self.width as i32,
                    // Âm để nhận ảnh top-down (khớp stride dương của Media Foundation)
                    biHeight: -(self.height as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };

            GetDIBits(
                hdc_mem,
                hbitmap,
                0,
                self.height,
                Some(self.last_frame.as_mut_ptr() as *mut _),
                &mut bmi,
                DIB_RGB_COLORS,
            );

            SelectObject(hdc_mem, old_obj);
            let _ = DeleteObject(hbitmap);
            let _ = DeleteDC(hdc_mem);
            ReleaseDC(None, hdc_screen);
        }
        Ok(())
    }
}

/// Draw the real Windows system cursor (with hotspot, alpha, and XOR/I-beam support) onto a BGRA frame.
fn composite_mouse_cursor(frame: &mut [u8], width: u32, height: u32) {
    unsafe {
        let mut ci = CURSORINFO {
            cbSize: std::mem::size_of::<CURSORINFO>() as u32,
            ..Default::default()
        };
        if GetCursorInfo(&mut ci).is_err() || ci.flags != CURSOR_SHOWING || ci.hCursor.0.is_null() {
            return;
        }

        let mut ii = ICONINFO::default();
        let (hot_x, hot_y) = if GetIconInfo(HICON(ci.hCursor.0), &mut ii).is_ok() {
            if !ii.hbmMask.is_invalid() {
                let _ = DeleteObject(ii.hbmMask);
            }
            if !ii.hbmColor.is_invalid() {
                let _ = DeleteObject(ii.hbmColor);
            }
            (ii.xHotspot as i32, ii.yHotspot as i32)
        } else {
            (0, 0)
        };

        let draw_x = ci.ptScreenPos.x - hot_x;
        let draw_y = ci.ptScreenPos.y - hot_y;

        let patch: i32 = 64;
        let fw = width as i32;
        let fh = height as i32;

        // Visible intersection between [draw_x..draw_x+patch] and [0..fw]
        let x0 = draw_x.max(0);
        let y0 = draw_y.max(0);
        let x1 = (draw_x + patch).min(fw);
        let y1 = (draw_y + patch).min(fh);
        if x0 >= x1 || y0 >= y1 {
            return;
        }

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: patch,
                biHeight: -patch,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let hdc_screen = GetDC(None);
        let Ok(hbmp) = CreateDIBSection(hdc_screen, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
        else {
            ReleaseDC(None, hdc_screen);
            return;
        };
        if bits.is_null() {
            let _ = DeleteObject(hbmp);
            ReleaseDC(None, hdc_screen);
            return;
        }

        let patch_bytes = std::slice::from_raw_parts_mut(bits as *mut u8, (patch * patch * 4) as usize);
        patch_bytes.fill(0);

        // Copy background patch from captured screen frame
        let copy_cols = (x1 - x0) as usize * 4;
        for y in y0..y1 {
            let src_off = ((y * fw + x0) * 4) as usize;
            let dst_off = (((y - draw_y) * patch + (x0 - draw_x)) * 4) as usize;
            patch_bytes[dst_off..dst_off + copy_cols]
                .copy_from_slice(&frame[src_off..src_off + copy_cols]);
        }

        let hdc_mem = CreateCompatibleDC(hdc_screen);
        let old_obj = SelectObject(hdc_mem, hbmp);

        // Render system cursor onto the copied desktop background
        let _ = DrawIconEx(
            hdc_mem,
            0,
            0,
            HICON(ci.hCursor.0),
            0,
            0,
            0,
            None,
            DI_NORMAL,
        );

        // Copy composited cursor patch back to the frame
        for y in y0..y1 {
            let dst_off = ((y * fw + x0) * 4) as usize;
            let src_off = (((y - draw_y) * patch + (x0 - draw_x)) * 4) as usize;
            frame[dst_off..dst_off + copy_cols]
                .copy_from_slice(&patch_bytes[src_off..src_off + copy_cols]);
        }

        SelectObject(hdc_mem, old_obj);
        let _ = DeleteDC(hdc_mem);
        let _ = DeleteObject(hbmp);
        ReleaseDC(None, hdc_screen);
    }
}
