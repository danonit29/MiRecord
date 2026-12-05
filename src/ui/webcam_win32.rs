use crate::capture::webcam::{WebcamFrame, WebcamRunner};
use crate::platform::win32::{get_primary_screen_size, get_system_dpi_scale, to_wide_null};
use crossbeam_channel::{bounded, Receiver};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use windows::core::PCWSTR;
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap, ID2D1Factory, ID2D1HwndRenderTarget,
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_PROPERTIES, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_PRESENT_OPTIONS_IMMEDIATELY,
    D2D1_RENDER_TARGET_PROPERTIES,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    CreateEllipticRgn, CreateRoundRectRgn, DeleteObject, InvalidateRect, SetWindowRgn,
    ValidateRect,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    GetWindowRect, LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassExW, SetWindowPos,
    ShowWindow, TranslateMessage, CS_HREDRAW, CS_VREDRAW, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT,
    HTCAPTION, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, HWND_TOPMOST, IDC_ARROW, MINMAXINFO,
    MSG, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SW_HIDE, SW_SHOWNA, WM_DESTROY,
    WM_ERASEBKGND, WM_GETMINMAXINFO, WM_NCHITTEST, WM_PAINT, WM_SIZE, WM_SIZING, WM_USER,
    WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

const WM_CAM_CLOSE: u32 = WM_USER + 201;
const WM_CAM_SHOW: u32 = WM_USER + 202;
const WM_CAM_HIDE: u32 = WM_USER + 203;
const WM_CAM_SYNC_SHAPE: u32 = WM_USER + 204;

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum CameraShape {
    Rounded = 0,
    Circle = 1,
    Rectangle = 2,
}

impl CameraShape {
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Circle,
            2 => Self::Rectangle,
            _ => Self::Rounded,
        }
    }
}

/// Independent Camera Engine & Resizable PiP Window (GPU-accelerated Direct2D).
pub struct WebcamPipWindow {
    hwnd_raw: Arc<AtomicIsize>,
    handle: Option<JoinHandle<()>>,
    runner: Option<WebcamRunner>,
    frame_slot: Arc<Mutex<Option<Arc<WebcamFrame>>>>,
    shape: Arc<AtomicU8>,
    mirror: Arc<AtomicBool>,
}

impl WebcamPipWindow {
    pub fn new() -> Self {
        let hwnd_raw = Arc::new(AtomicIsize::new(0));
        let frame_slot = Arc::new(Mutex::new(None));
        let shape = Arc::new(AtomicU8::new(CameraShape::Rounded as u8));
        let mirror = Arc::new(AtomicBool::new(true));

        let hwnd_clone = Arc::clone(&hwnd_raw);
        let slot_clone = Arc::clone(&frame_slot);
        let shape_clone = Arc::clone(&shape);
        let mirror_clone = Arc::clone(&mirror);
        let handle = thread::spawn(move || {
            run_pip_thread(hwnd_clone, slot_clone, shape_clone, mirror_clone)
        });

        Self {
            hwnd_raw,
            handle: Some(handle),
            runner: None,
            frame_slot,
            shape,
            mirror,
        }
    }

    pub fn set_shape(&self, shape: CameraShape) {
        self.shape.store(shape as u8, Ordering::Release);
        let raw = self.hwnd_raw.load(Ordering::Acquire);
        if raw != 0 {
            unsafe {
                let _ = PostMessageW(HWND(raw as *mut _), WM_CAM_SYNC_SHAPE, WPARAM(0), LPARAM(0));
            }
        }
    }

    pub fn get_shape(&self) -> CameraShape {
        CameraShape::from_u8(self.shape.load(Ordering::Acquire))
    }

    pub fn set_mirror(&self, mirror: bool) {
        self.mirror.store(mirror, Ordering::Release);
        let raw = self.hwnd_raw.load(Ordering::Acquire);
        if raw != 0 {
            unsafe {
                let _ = InvalidateRect(HWND(raw as *mut _), None, false);
            }
        }
    }

    pub fn is_mirror(&self) -> bool {
        self.mirror.load(Ordering::Acquire)
    }

    pub fn open(&mut self, device_index: usize) {
        self.close_stream();
        let (tx, rx) = bounded(2);
        let slot = Arc::clone(&self.frame_slot);
        let hwnd_ref = Arc::clone(&self.hwnd_raw);
        self.runner = Some(WebcamRunner::start(device_index, tx));

        thread::spawn(move || forward_frames(rx, slot, hwnd_ref));

        let raw = self.hwnd_raw.load(Ordering::Acquire);
        if raw != 0 {
            unsafe {
                let _ = PostMessageW(HWND(raw as *mut _), WM_CAM_SHOW, WPARAM(0), LPARAM(0));
            }
        }
    }

    pub fn close_stream(&mut self) {
        if let Some(mut r) = self.runner.take() {
            r.stop();
        }
        if let Ok(mut g) = self.frame_slot.lock() {
            *g = None;
        }
        let raw = self.hwnd_raw.load(Ordering::Acquire);
        if raw != 0 {
            unsafe {
                let _ = PostMessageW(HWND(raw as *mut _), WM_CAM_HIDE, WPARAM(0), LPARAM(0));
            }
        }
    }
}

impl Drop for WebcamPipWindow {
    fn drop(&mut self) {
        self.close_stream();
        let raw = self.hwnd_raw.load(Ordering::Acquire);
        if raw != 0 {
            unsafe {
                let _ = PostMessageW(HWND(raw as *mut _), WM_CAM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn forward_frames(
    rx: Receiver<Result<WebcamFrame, String>>,
    slot: Arc<Mutex<Option<Arc<WebcamFrame>>>>,
    hwnd_raw: Arc<AtomicIsize>,
) {
    while let Ok(res) = rx.recv() {
        if let Ok(mut frame) = res {
            // Convert RGBA -> BGRA (mirror thực hiện trên GPU bằng Matrix3x2)
            for px in frame.rgba.chunks_exact_mut(4) {
                px.swap(0, 2);
            }
            let arc_frame = Arc::new(frame);
            if let Ok(mut g) = slot.lock() {
                *g = Some(arc_frame);
            }
            let raw = hwnd_raw.load(Ordering::Acquire);
            if raw != 0 {
                unsafe {
                    let _ = InvalidateRect(HWND(raw as *mut _), None, false);
                }
            }
        }
    }
}

struct PipState {
    frame_slot: Arc<Mutex<Option<Arc<WebcamFrame>>>>,
    shape: Arc<AtomicU8>,
    mirror: Arc<AtomicBool>,
    dpi_scale: f32,
    factory: ID2D1Factory,
    rt: Option<ID2D1HwndRenderTarget>,
    bitmap: Option<(u32, u32, ID2D1Bitmap)>,
    last_frame_ptr: usize,
}

impl PipState {
    fn ensure_rt(&mut self, hwnd: HWND) -> bool {
        if self.rt.is_some() {
            return true;
        }
        let mut rc = RECT::default();
        unsafe {
            if GetClientRect(hwnd, &mut rc).is_err() {
                return false;
            }
            let w = rc.right.max(1) as u32;
            let h = rc.bottom.max(1) as u32;
            let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_IGNORE,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                ..Default::default()
            };
            let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
                hwnd,
                pixelSize: D2D_SIZE_U {
                    width: w,
                    height: h,
                },
                presentOptions: D2D1_PRESENT_OPTIONS_IMMEDIATELY,
            };
            if let Ok(rt) = self.factory.CreateHwndRenderTarget(&rt_props, &hwnd_props) {
                self.rt = Some(rt);
                return true;
            }
        }
        false
    }

    fn upload_latest_frame(&mut self) {
        let maybe_frame = if let Ok(guard) = self.frame_slot.try_lock() {
            guard.clone()
        } else {
            return;
        };
        let Some(frame) = maybe_frame else {
            return;
        };
        let ptr_val = Arc::as_ptr(&frame) as usize;
        if ptr_val == self.last_frame_ptr && self.bitmap.is_some() {
            return;
        }
        let Some(rt) = self.rt.as_ref() else {
            return;
        };

        let fw = frame.width as u32;
        let fh = frame.height as u32;
        if fw == 0 || fh == 0 {
            return;
        }

        let need_new_bmp = self
            .bitmap
            .as_ref()
            .is_none_or(|(bw, bh, _)| *bw != fw || *bh != fh);
        if need_new_bmp {
            let bmp_props = D2D1_BITMAP_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_IGNORE,
                },
                dpiX: 96.0,
                dpiY: 96.0,
            };
            unsafe {
                if let Ok(bmp) = rt.CreateBitmap(
                    D2D_SIZE_U {
                        width: fw,
                        height: fh,
                    },
                    Some(frame.rgba.as_ptr() as *const _),
                    fw * 4,
                    &bmp_props,
                ) {
                    self.bitmap = Some((fw, fh, bmp));
                    self.last_frame_ptr = ptr_val;
                }
            }
        } else if let Some((_, _, bmp)) = self.bitmap.as_ref() {
            unsafe {
                let _ = bmp.CopyFromMemory(None, frame.rgba.as_ptr() as *const _, fw * 4);
                self.last_frame_ptr = ptr_val;
            }
        }
    }

    fn render(&mut self, hwnd: HWND) {
        if !self.ensure_rt(hwnd) {
            return;
        }
        self.upload_latest_frame();

        let mut rc = RECT::default();
        unsafe {
            if GetClientRect(hwnd, &mut rc).is_err() {
                return;
            }
        }
        let dst_w = rc.right.max(1) as f32;
        let dst_h = rc.bottom.max(1) as f32;
        let do_mirror = self.mirror.load(Ordering::Acquire);

        let Some(rt) = self.rt.as_ref() else {
            return;
        };

        unsafe {
            rt.BeginDraw();
            if let Some((bw, bh, bmp)) = self.bitmap.as_ref() {
                let fw = *bw as f32;
                let fh = *bh as f32;
                let dst_aspect = dst_w / dst_h;
                let src_aspect = fw / fh;

                let src_rect = if src_aspect > dst_aspect {
                    let crop_w = (fh * dst_aspect).clamp(1.0, fw);
                    let ox = (fw - crop_w) * 0.5;
                    D2D_RECT_F {
                        left: ox,
                        top: 0.0,
                        right: ox + crop_w,
                        bottom: fh,
                    }
                } else {
                    let crop_h = (fw / dst_aspect).clamp(1.0, fh);
                    let oy = (fh - crop_h) * 0.5;
                    D2D_RECT_F {
                        left: 0.0,
                        top: oy,
                        right: fw,
                        bottom: oy + crop_h,
                    }
                };

                let dst_rect = D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: dst_w,
                    bottom: dst_h,
                };

                if do_mirror {
                    let cx = dst_w * 0.5;
                    let m = Matrix3x2 {
                        M11: -1.0,
                        M12: 0.0,
                        M21: 0.0,
                        M22: 1.0,
                        M31: 2.0 * cx,
                        M32: 0.0,
                    };
                    rt.SetTransform(&m);
                } else {
                    rt.SetTransform(&Matrix3x2::identity());
                }

                rt.DrawBitmap(
                    bmp,
                    Some(&dst_rect),
                    1.0,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    Some(&src_rect),
                );
                rt.SetTransform(&Matrix3x2::identity());
            } else {
                rt.Clear(Some(&D2D1_COLOR_F {
                    r: 0.08,
                    g: 0.08,
                    b: 0.09,
                    a: 1.0,
                }));
            }

            if rt.EndDraw(None, None).is_err() {
                // Target bị lost (đổi GPU / sleep): reset để tạo lại ở frame sau
                self.bitmap = None;
                self.rt = None;
            }
            let _ = ValidateRect(hwnd, None);
        }
    }
}

thread_local! {
    static PIP_STATE: std::cell::Cell<*mut PipState> = const { std::cell::Cell::new(std::ptr::null_mut()) };
}

fn apply_pip_window_shape(hwnd: HWND, shape: CameraShape, dpi_scale: f32) {
    unsafe {
        let mut rc = RECT::default();
        if GetClientRect(hwnd, &mut rc).is_err() {
            return;
        }
        let w = rc.right.max(1);
        let h = rc.bottom.max(1);
        match shape {
            CameraShape::Rounded => {
                let rad = (16.0 * dpi_scale).round() as i32 * 2;
                let rgn = CreateRoundRectRgn(0, 0, w + 1, h + 1, rad, rad);
                if !rgn.is_invalid() && SetWindowRgn(hwnd, rgn, false) == 0 {
                    let _ = DeleteObject(rgn);
                }
            }
            CameraShape::Circle => {
                let d = w.min(h);
                let ox = (w - d) / 2;
                let oy = (h - d) / 2;
                let rgn = CreateEllipticRgn(ox, oy, ox + d + 1, oy + d + 1);
                if !rgn.is_invalid() && SetWindowRgn(hwnd, rgn, false) == 0 {
                    let _ = DeleteObject(rgn);
                }
            }
            CameraShape::Rectangle => {
                let _ = SetWindowRgn(hwnd, None, false);
            }
        }
    }
}

fn run_pip_thread(
    hwnd_raw: Arc<AtomicIsize>,
    frame_slot: Arc<Mutex<Option<Arc<WebcamFrame>>>>,
    shape: Arc<AtomicU8>,
    mirror: Arc<AtomicBool>,
) {
    unsafe {
        let Ok(factory) = D2D1CreateFactory::<ID2D1Factory>(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)
        else {
            return;
        };

        let class_name = to_wide_null("MiRecorderWebcamPipWnd");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(pip_wnd_proc),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let (sw, sh) = get_primary_screen_size();
        let dpi_scale = get_system_dpi_scale();
        let w = (280.0 * dpi_scale).round() as i32;
        let h = (210.0 * dpi_scale).round() as i32;
        let x = (sw as i32 - w - (24.0 * dpi_scale).round() as i32).max(20);
        let y = (sh as i32 - h - (64.0 * dpi_scale).round() as i32).max(20);

        let mut st = Box::new(PipState {
            frame_slot,
            shape,
            mirror,
            dpi_scale,
            factory,
            rt: None,
            bitmap: None,
            last_frame_ptr: 0,
        });
        let st_ptr = &mut *st as *mut PipState;

        let title = to_wide_null("mirecord Webcam");
        // Do NOT set WDA_EXCLUDEFROMCAPTURE so webcam appears in recorded video
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP,
            x,
            y,
            w,
            h,
            None,
            None,
            None,
            None,
        )
        .unwrap_or_default();

        if hwnd.0.is_null() {
            return;
        }

        PIP_STATE.with(|c| c.set(st_ptr));
        apply_pip_window_shape(hwnd, CameraShape::Rounded, dpi_scale);
        hwnd_raw.store(hwnd.0 as isize, Ordering::Release);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        PIP_STATE.with(|c| c.set(std::ptr::null_mut()));
        hwnd_raw.store(0, Ordering::Release);
    }
}

unsafe extern "system" fn pip_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_CAM_SHOW => {
            let _ = ShowWindow(hwnd, SW_SHOWNA);
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_CAM_HIDE => {
            PIP_STATE.with(|c| {
                let ptr = c.get();
                if !ptr.is_null() {
                    let st = &mut *ptr;
                    st.bitmap = None;
                    st.last_frame_ptr = 0;
                }
            });
            let _ = ShowWindow(hwnd, SW_HIDE);
            LRESULT(0)
        }
        WM_CAM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_CAM_SYNC_SHAPE => {
            let mut sh = CameraShape::Rounded;
            let mut scale = 1.0;
            PIP_STATE.with(|c| {
                let ptr = c.get();
                if !ptr.is_null() {
                    let st = &*ptr;
                    sh = CameraShape::from_u8(st.shape.load(Ordering::Acquire));
                    scale = st.dpi_scale;
                }
            });
            if sh == CameraShape::Circle {
                let mut wr = RECT::default();
                if GetWindowRect(hwnd, &mut wr).is_ok() {
                    let side = (wr.right - wr.left).min(wr.bottom - wr.top).max(120);
                    let _ = SetWindowPos(
                        hwnd,
                        HWND_TOPMOST,
                        0,
                        0,
                        side,
                        side,
                        SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            }
            apply_pip_window_shape(hwnd, sh, scale);
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_GETMINMAXINFO => {
            let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
            let mut scale = 1.0;
            PIP_STATE.with(|c| {
                let ptr = c.get();
                if !ptr.is_null() {
                    scale = (*ptr).dpi_scale;
                }
            });
            mmi.ptMinTrackSize = POINT {
                x: (120.0 * scale).round() as i32,
                y: (120.0 * scale).round() as i32,
            };
            mmi.ptMaxTrackSize = POINT {
                x: (1600.0 * scale).round() as i32,
                y: (1200.0 * scale).round() as i32,
            };
            LRESULT(0)
        }
        WM_SIZING => {
            let mut sh = CameraShape::Rounded;
            PIP_STATE.with(|c| {
                let ptr = c.get();
                if !ptr.is_null() {
                    sh = CameraShape::from_u8((*ptr).shape.load(Ordering::Acquire));
                }
            });
            if sh == CameraShape::Circle {
                let rect = &mut *(lparam.0 as *mut RECT);
                let w = rect.right - rect.left;
                let h = rect.bottom - rect.top;
                let side = w.max(h);
                rect.right = rect.left + side;
                rect.bottom = rect.top + side;
            }
            LRESULT(1)
        }
        WM_NCHITTEST => {
            let mut rc = RECT::default();
            if GetWindowRect(hwnd, &mut rc).is_ok() {
                let x = (lparam.0 & 0xFFFF) as i16 as i32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                let border = 10;
                let left = x < rc.left + border;
                let right = x >= rc.right - border;
                let top = y < rc.top + border;
                let bottom = y >= rc.bottom - border;
                return LRESULT(match (left, right, top, bottom) {
                    (true, _, true, _) => HTTOPLEFT as isize,
                    (_, true, true, _) => HTTOPRIGHT as isize,
                    (true, _, _, true) => HTBOTTOMLEFT as isize,
                    (_, true, _, true) => HTBOTTOMRIGHT as isize,
                    (true, _, _, _) => HTLEFT as isize,
                    (_, true, _, _) => HTRIGHT as isize,
                    (_, _, true, _) => HTTOP as isize,
                    (_, _, _, true) => HTBOTTOM as isize,
                    _ => HTCAPTION as isize,
                });
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_SIZE => {
            let new_w = (lparam.0 & 0xFFFF) as u32;
            let new_h = ((lparam.0 >> 16) & 0xFFFF) as u32;
            PIP_STATE.with(|c| {
                let ptr = c.get();
                if !ptr.is_null() {
                    let st = &mut *ptr;
                    if let Some(rt) = st.rt.as_ref() {
                        let _ = rt.Resize(&D2D_SIZE_U {
                            width: new_w.max(1),
                            height: new_h.max(1),
                        });
                    }
                    let sh = CameraShape::from_u8(st.shape.load(Ordering::Acquire));
                    apply_pip_window_shape(hwnd, sh, st.dpi_scale);
                }
            });
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_PAINT => {
            PIP_STATE.with(|c| {
                let ptr = c.get();
                if !ptr.is_null() {
                    (*ptr).render(hwnd);
                }
            });
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
