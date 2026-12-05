use crate::platform::win32::to_wide_null;
use windows::core::{Interface, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED,
    D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1DCRenderTarget, ID2D1Factory, ID2D1PathGeometry, ID2D1RenderTarget,
    ID2D1SolidColorBrush, ID2D1StrokeStyle, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_CAP_STYLE_ROUND, D2D1_ELLIPSE, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_LINE_JOIN_ROUND,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_ROUNDED_RECT,
    D2D1_STROKE_STYLE_PROPERTIES, D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
    DWRITE_PARAGRAPH_ALIGNMENT, DWRITE_TEXT_ALIGNMENT,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
    AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS,
    HBITMAP, HDC,
};
use windows::Win32::UI::WindowsAndMessaging::{UpdateLayeredWindow, ULW_ALPHA};

pub fn color_rgba(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a,
    }
}

pub fn color_rgb(r: u8, g: u8, b: u8) -> D2D1_COLOR_F {
    color_rgba(r, g, b, 1.0)
}

/// Snap a logical DIP coordinate onto the nearest physical pixel boundary.
#[inline]
pub fn snap_to_pixel(val: f32, dpi_scale: f32) -> f32 {
    let s = dpi_scale.max(1.0);
    (val * s).round() / s
}

/// Snap a stroke centerline so odd-pixel-wide horizontal/vertical lines align cleanly to pixel centers.
#[inline]
pub fn snap_stroke_center(val: f32, stroke_dip: f32, dpi_scale: f32) -> f32 {
    let s = dpi_scale.max(1.0);
    let phys_stroke = (stroke_dip * s).round().max(1.0);
    let half_px = if (phys_stroke as i32) % 2 == 1 { 0.5 } else { 0.0 };
    ((val * s).floor() + half_px) / s
}

/// Hardware-grade Direct2D + DirectWrite renderer targeting a 32-bit premultiplied BGRA DIB
/// for razor-sharp, anti-aliased, 100% opaque-interior rounded Win32 Layered Windows.
pub struct D2dLayeredSurface {
    pub factory: ID2D1Factory,
    pub dwrite: IDWriteFactory,
    pub rt: ID2D1DCRenderTarget,
    pub round_stroke: ID2D1StrokeStyle,
    pub dpi_scale: f32,
    pub width: i32,
    pub height: i32,
    hdc_mem: HDC,
    hbmp: HBITMAP,
    old_bmp: windows::Win32::Graphics::Gdi::HGDIOBJ,
    pub pixels: *mut u32,
}

impl D2dLayeredSurface {
    pub fn new(width: i32, height: i32) -> Result<Self, String> {
        Self::new_scaled(width as f32, height as f32, 1.0)
    }

    pub fn new_scaled(logical_w: f32, logical_h: f32, dpi_scale: f32) -> Result<Self, String> {
        let scale = dpi_scale.max(1.0);
        let width = (logical_w * scale).round().max(1.0) as i32;
        let height = (logical_h * scale).round().max(1.0) as i32;

        unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)
                .map_err(|e| format!("D2D1CreateFactory failed: {}", e))?;

            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)
                .map_err(|e| format!("DWriteCreateFactory failed: {}", e))?;

            let dpi = 96.0 * scale;
            let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: dpi,
                dpiY: dpi,
                ..Default::default()
            };

            let rt = factory
                .CreateDCRenderTarget(&rt_props)
                .map_err(|e| format!("CreateDCRenderTarget failed: {}", e))?;

            rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);

            let stroke_props = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                ..Default::default()
            };
            let round_stroke = factory
                .CreateStrokeStyle(&stroke_props, None)
                .map_err(|e| format!("CreateStrokeStyle failed: {}", e))?;

            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
            let hdc_screen = GetDC(None);
            let hbmp = CreateDIBSection(hdc_screen, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
                .map_err(|e| format!("CreateDIBSection failed: {}", e))?;
            let hdc_mem = CreateCompatibleDC(hdc_screen);
            ReleaseDC(None, hdc_screen);

            if bits.is_null() {
                let _ = DeleteDC(hdc_mem);
                let _ = DeleteObject(hbmp);
                return Err("CreateDIBSection returned null bits".to_string());
            }

            let old_bmp = SelectObject(hdc_mem, hbmp);

            Ok(Self {
                factory,
                dwrite,
                rt,
                round_stroke,
                dpi_scale: scale,
                width,
                height,
                hdc_mem,
                hbmp,
                old_bmp,
                pixels: bits as *mut u32,
            })
        }
    }

    pub fn set_text_cleartype(&self, enable: bool) {
        unsafe {
            self.rt.SetTextAntialiasMode(if enable {
                D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE
            } else {
                D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE
            });
        }
    }

    pub fn begin_draw(&self) -> Result<(), String> {
        unsafe {
            let subrect = RECT {
                left: 0,
                top: 0,
                right: self.width,
                bottom: self.height,
            };
            self.rt
                .BindDC(self.hdc_mem, &subrect)
                .map_err(|e| format!("BindDC failed: {}", e))?;
            self.rt.BeginDraw();
            self.rt.Clear(Some(&color_rgba(0, 0, 0, 0.0)));
            Ok(())
        }
    }

    pub fn end_draw(&self) {
        unsafe {
            let _ = self.rt.EndDraw(None, None);
        }
    }

    pub fn present(&self, hwnd: HWND, x: i32, y: i32) {
        unsafe {
            let hdc_screen = GetDC(None);
            let dst_pos = POINT { x, y };
            let win_size = SIZE {
                cx: self.width,
                cy: self.height,
            };
            let src_pos = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _ = UpdateLayeredWindow(
                hwnd,
                hdc_screen,
                Some(&dst_pos),
                Some(&win_size),
                self.hdc_mem,
                Some(&src_pos),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            ReleaseDC(None, hdc_screen);
        }
    }

    pub fn brush(&self, color: D2D1_COLOR_F) -> Result<ID2D1SolidColorBrush, String> {
        unsafe {
            let base: ID2D1RenderTarget = self
                .rt
                .cast()
                .map_err(|e| format!("Cast ID2D1RenderTarget failed: {}", e))?;
            base.CreateSolidColorBrush(&color, None)
                .map_err(|e| format!("CreateSolidColorBrush failed: {}", e))
        }
    }

    pub fn text_format(
        &self,
        family: &str,
        size: f32,
        weight: DWRITE_FONT_WEIGHT,
        h_align: DWRITE_TEXT_ALIGNMENT,
        v_align: DWRITE_PARAGRAPH_ALIGNMENT,
    ) -> Result<IDWriteTextFormat, String> {
        unsafe {
            let fam_w = to_wide_null(family);
            let loc_w = to_wide_null("en-us");
            let fmt = self
                .dwrite
                .CreateTextFormat(
                    PCWSTR(fam_w.as_ptr()),
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    PCWSTR(loc_w.as_ptr()),
                )
                .map_err(|e| format!("CreateTextFormat failed: {}", e))?;
            let _ = fmt.SetTextAlignment(h_align);
            let _ = fmt.SetParagraphAlignment(v_align);
            Ok(fmt)
        }
    }

    pub fn draw_text(
        &self,
        text: &str,
        fmt: &IDWriteTextFormat,
        rect: D2D_RECT_F,
        brush: &ID2D1SolidColorBrush,
    ) {
        let wide: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            self.rt.DrawText(
                &wide,
                fmt,
                &rect,
                brush,
                windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_NONE,
                windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    pub fn fill_rounded_rect(
        &self,
        rect: D2D_RECT_F,
        radius: f32,
        brush: &ID2D1SolidColorBrush,
    ) {
        let rr = D2D1_ROUNDED_RECT {
            rect,
            radiusX: radius,
            radiusY: radius,
        };
        unsafe {
            self.rt.FillRoundedRectangle(&rr, brush);
        }
    }

    pub fn draw_rounded_rect(
        &self,
        rect: D2D_RECT_F,
        radius: f32,
        stroke_width: f32,
        brush: &ID2D1SolidColorBrush,
    ) {
        let rr = D2D1_ROUNDED_RECT {
            rect,
            radiusX: radius,
            radiusY: radius,
        };
        unsafe {
            self.rt.DrawRoundedRectangle(&rr, brush, stroke_width, None);
        }
    }

    pub fn fill_circle(&self, cx: f32, cy: f32, r: f32, brush: &ID2D1SolidColorBrush) {
        let el = D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: cx, y: cy },
            radiusX: r,
            radiusY: r,
        };
        unsafe {
            self.rt.FillEllipse(&el, brush);
        }
    }

    pub fn draw_circle(
        &self,
        cx: f32,
        cy: f32,
        r: f32,
        stroke_width: f32,
        brush: &ID2D1SolidColorBrush,
    ) {
        let el = D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: cx, y: cy },
            radiusX: r,
            radiusY: r,
        };
        unsafe {
            self.rt.DrawEllipse(&el, brush, stroke_width, None);
        }
    }

    pub fn draw_ellipse(
        &self,
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
        stroke_width: f32,
        brush: &ID2D1SolidColorBrush,
    ) {
        let el = D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: cx, y: cy },
            radiusX: rx,
            radiusY: ry,
        };
        unsafe {
            self.rt.DrawEllipse(&el, brush, stroke_width, None);
        }
    }

    pub fn draw_line(
        &self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        stroke_width: f32,
        brush: &ID2D1SolidColorBrush,
    ) {
        unsafe {
            self.rt.DrawLine(
                D2D_POINT_2F { x: x0, y: y0 },
                D2D_POINT_2F { x: x1, y: y1 },
                brush,
                stroke_width,
                &self.round_stroke,
            );
        }
    }

    pub fn fill_polygon(&self, pts: &[(f32, f32)], brush: &ID2D1SolidColorBrush) {
        if pts.len() < 3 {
            return;
        }
        unsafe {
            let Ok(geo): Result<ID2D1PathGeometry, _> = self.factory.CreatePathGeometry() else {
                return;
            };
            let Ok(sink) = geo.Open() else {
                return;
            };
            sink.BeginFigure(
                D2D_POINT_2F {
                    x: pts[0].0,
                    y: pts[0].1,
                },
                D2D1_FIGURE_BEGIN_FILLED,
            );
            for &(x, y) in &pts[1..] {
                sink.AddLine(D2D_POINT_2F { x, y });
            }
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            let _ = sink.Close();
            self.rt.FillGeometry(&geo, brush, None);
        }
    }

    /// Draw a clean multi-layer soft drop shadow around a rounded rectangle (per-pixel alpha).
    pub fn draw_soft_shadow(&self, rect: D2D_RECT_F, radius: f32) {
        for (spread, alpha) in [(5.0_f32, 0.04), (3.0_f32, 0.07), (1.5_f32, 0.10)] {
            if let Ok(b) = self.brush(color_rgba(15, 23, 42, alpha)) {
                let r = D2D_RECT_F {
                    left: rect.left - spread,
                    top: rect.top - spread + 1.5,
                    right: rect.right + spread,
                    bottom: rect.bottom + spread + 2.0,
                };
                self.fill_rounded_rect(r, radius + spread, &b);
            }
        }
    }

    /// Save current premultiplied BGRA surface as a 32-bit BMP file for visual pixel verification.
    pub fn save_bmp(&self, path: &std::path::Path) -> Result<(), String> {
        let w = self.width as u32;
        let h = self.height as u32;
        let img_bytes = w * h * 4;
        let file_size = 54 + img_bytes;
        let mut out = Vec::with_capacity(file_size as usize);
        out.extend_from_slice(b"BM");
        out.extend_from_slice(&file_size.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&54u32.to_le_bytes());
        out.extend_from_slice(&40u32.to_le_bytes());
        out.extend_from_slice(&(self.width).to_le_bytes());
        out.extend_from_slice(&(-self.height).to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&img_bytes.to_le_bytes());
        out.extend_from_slice(&2835u32.to_le_bytes());
        out.extend_from_slice(&2835u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());

        let slice = unsafe { std::slice::from_raw_parts(self.pixels as *const u8, img_bytes as usize) };
        out.extend_from_slice(slice);
        std::fs::write(path, out).map_err(|e| format!("Save BMP failed: {}", e))
    }
}

impl Drop for D2dLayeredSurface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.hdc_mem, self.old_bmp);
            let _ = DeleteDC(self.hdc_mem);
            let _ = DeleteObject(self.hbmp);
        }
    }
}

#[allow(dead_code)]
fn _keep_interface_import<T: Interface>(_: &T) {}
