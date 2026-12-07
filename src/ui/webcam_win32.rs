use crate::capture::webcam::{WebcamFrame, WebcamRunner};
use crate::platform::win32::{
    get_primary_screen_size, get_system_dpi_scale, load_app_icon, to_wide_null,
};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use windows::core::PCWSTR;
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F,
    D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap, ID2D1Factory, ID2D1HwndRenderTarget,
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_PROPERTIES, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_PRESENT_OPTIONS_IMMEDIATELY,
    D2D1_RENDER_TARGET_PROPERTIES,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    CreateEllipticRgn, CreateRoundRectRgn, DeleteObject, InvalidateRect, ScreenToClient,
    SetWindowRgn, ValidateRect,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TrackMouseEvent, TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    GetWindowRect, LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassExW, SetWindowPos,
    ShowWindow, TranslateMessage, CS_HREDRAW, CS_VREDRAW, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT,
    HTCAPTION, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, HWND_TOPMOST, IDC_ARROW,
    MINMAXINFO, MSG, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SW_HIDE, SW_MINIMIZE, SW_SHOWNA,
    WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_GETMINMAXINFO, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_NCHITTEST, WM_NCMOUSEMOVE, WM_PAINT, WM_SIZE, WM_SIZING, WM_USER, WNDCLASSEXW,
    WS_EX_APPWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

const WM_NCMOUSELEAVE: u32 = 0x02A2;
const WM_MOUSELEAVE: u32 = 0x02A3;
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

/// Independent Camera Engine & Standalone Resizable Window (Direct2D GPU, Zero-Latency).
pub struct WebcamPipWindow {
    hwnd_raw: Arc<AtomicIsize>,
    handle: Option<JoinHandle<()>>,
    runner: Option<WebcamRunner>,
    frame_slot: Arc<Mutex<Option<Arc<WebcamFrame>>>>,
    shape: Arc<AtomicU8>,
    mirror: Arc<AtomicBool>,
    user_closed: Arc<AtomicBool>,
}

impl WebcamPipWindow {
    pub fn new() -> Self {
        let hwnd_raw = Arc::new(AtomicIsize::new(0));
        let frame_slot = Arc::new(Mutex::new(None));
        let shape = Arc::new(AtomicU8::new(CameraShape::Rounded as u8));
        let mirror = Arc::new(AtomicBool::new(true));
        let user_closed = Arc::new(AtomicBool::new(false));

        let hwnd_clone = Arc::clone(&hwnd_raw);
        let slot_clone = Arc::clone(&frame_slot);
        let shape_clone = Arc::clone(&shape);
        let mirror_clone = Arc::clone(&mirror);
        let closed_clone = Arc::clone(&user_closed);
        let handle = thread::spawn(move || {
            run_pip_thread(
                hwnd_clone,
                slot_clone,
                shape_clone,
                mirror_clone,
                closed_clone,
            )
        });

        Self {
            hwnd_raw,
            handle: Some(handle),
            runner: None,
            frame_slot,
            shape,
            mirror,
            user_closed,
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

    pub fn take_user_closed(&self) -> bool {
        self.user_closed.swap(false, Ordering::AcqRel)
    }

    pub fn open(&mut self, device_index: usize) {
        self.close_stream();
        self.user_closed.store(false, Ordering::Release);
        let slot = Arc::clone(&self.frame_slot);
        let hwnd_ref = Arc::clone(&self.hwnd_raw);
        self.runner = Some(WebcamRunner::start(device_index, slot, hwnd_ref));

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

struct PipState {
    frame_slot: Arc<Mutex<Option<Arc<WebcamFrame>>>>,
    shape: Arc<AtomicU8>,
    mirror: Arc<AtomicBool>,
    user_closed: Arc<AtomicBool>,
    dpi_scale: f32,
    factory: ID2D1Factory,
    rt: Option<ID2D1HwndRenderTarget>,
    bitmap: Option<(u32, u32, ID2D1Bitmap)>,
    last_frame_ptr: usize,
    hovered: bool,
    tracking_mouse: bool,
    hover_btn: Option<u8>, // Some(0) = minimize, Some(1) = close
}

impl PipState {
    fn btn_rects(&self, dst_w: f32, dst_h: f32) -> (D2D_RECT_F, D2D_RECT_F) {
        let sh = CameraShape::from_u8(self.shape.load(Ordering::Acquire));
        let (rx, ty): (f32, f32) = if sh == CameraShape::Circle {
            (dst_w * 0.5 + 34.0, 14.0)
        } else {
            (dst_w - 12.0, 10.0)
        };
        let sz = 24.0;
        let close_rc = D2D_RECT_F {
            left: (rx - sz).max(4.0),
            top: ty.min((dst_h - sz - 4.0).max(4.0)),
            right: rx.max(28.0),
            bottom: (ty + sz).min(dst_h - 4.0),
        };
        let min_rc = D2D_RECT_F {
            left: (close_rc.left - sz - 6.0).max(4.0),
            top: close_rc.top,
            right: (close_rc.left - 6.0).max(28.0),
            bottom: close_rc.bottom,
        };
        (min_rc, close_rc)
    }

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
                    Some(frame.bgra.as_ptr() as *const _),
                    fw * 4,
                    &bmp_props,
                ) {
                    self.bitmap = Some((fw, fh, bmp));
                    self.last_frame_ptr = ptr_val;
                }
            }
        } else if let Some((_, _, bmp)) = self.bitmap.as_ref() {
            unsafe {
                let _ = bmp.CopyFromMemory(None, frame.bgra.as_ptr() as *const _, fw * 4);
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
        let show_controls = self.hovered;
        let hover_btn = self.hover_btn;
        let (min_rc, close_rc) = self.btn_rects(dst_w, dst_h);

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

            // Vẽ 2 nút điều khiển cửa sổ riêng (Thu nhỏ & Đóng) khi hover chuột
            if show_controls {
                if let (Ok(bg_norm), Ok(bg_close), Ok(white_b)) = (
                    rt.CreateSolidColorBrush(
                        &D2D1_COLOR_F {
                            r: 0.08,
                            g: 0.08,
                            b: 0.1,
                            a: 0.72,
                        },
                        None,
                    ),
                    rt.CreateSolidColorBrush(
                        &D2D1_COLOR_F {
                            r: 0.86,
                            g: 0.15,
                            b: 0.15,
                            a: 0.9,
                        },
                        None,
                    ),
                    rt.CreateSolidColorBrush(
                        &D2D1_COLOR_F {
                            r: 1.0,
                            g: 1.0,
                            b: 1.0,
                            a: 1.0,
                        },
                        None,
                    ),
                ) {
                    // Minimize circle
                    let m_cx = (min_rc.left + min_rc.right) * 0.5;
                    let m_cy = (min_rc.top + min_rc.bottom) * 0.5;
                    let mr = (min_rc.right - min_rc.left) * 0.5;
                    rt.FillEllipse(
                        &windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
                            point: D2D_POINT_2F { x: m_cx, y: m_cy },
                            radiusX: mr,
                            radiusY: mr,
                        },
                        if hover_btn == Some(0) { &bg_close } else { &bg_norm },
                    );
                    rt.DrawLine(
                        D2D_POINT_2F {
                            x: m_cx - 4.5,
                            y: m_cy,
                        },
                        D2D_POINT_2F {
                            x: m_cx + 4.5,
                            y: m_cy,
                        },
                        &white_b,
                        1.8,
                        None,
                    );

                    // Close circle
                    let c_cx = (close_rc.left + close_rc.right) * 0.5;
                    let c_cy = (close_rc.top + close_rc.bottom) * 0.5;
                    let cr = (close_rc.right - close_rc.left) * 0.5;
                    rt.FillEllipse(
                        &windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
                            point: D2D_POINT_2F { x: c_cx, y: c_cy },
                            radiusX: cr,
                            radiusY: cr,
                        },
                        if hover_btn == Some(1) { &bg_close } else { &bg_norm },
                    );
                    rt.DrawLine(
                        D2D_POINT_2F {
                            x: c_cx - 4.0,
                            y: c_cy - 4.0,
                        },
                        D2D_POINT_2F {
                            x: c_cx + 4.0,
                            y: c_cy + 4.0,
                        },
                        &white_b,
                        1.8,
                        None,
                    );
                    rt.DrawLine(
                        D2D_POINT_2F {
                            x: c_cx + 4.0,
                            y: c_cy - 4.0,
                        },
                        D2D_POINT_2F {
                            x: c_cx - 4.0,
                            y: c_cy + 4.0,
                        },
                        &white_b,
                        1.8,
                        None,
                    );
                }
            }

            if rt.EndDraw(None, None).is_err() {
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

fn rect_has(rc: D2D_RECT_F, x: f32, y: f32) -> bool {
    x >= rc.left && x <= rc.right && y >= rc.top && y <= rc.bottom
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
    user_closed: Arc<AtomicBool>,
) {
    unsafe {
        let Ok(factory) = D2D1CreateFactory::<ID2D1Factory>(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)
        else {
            return;
        };

        let app_icon = load_app_icon();
        let class_name = to_wide_null("MiRecorderWebcamPipWnd");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(pip_wnd_proc),
            hIcon: app_icon,
            hIconSm: app_icon,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let (sw, sh) = get_primary_screen_size();
        let dpi_scale = get_system_dpi_scale();
        let w = (320.0 * dpi_scale).round() as i32;
        let h = (240.0 * dpi_scale).round() as i32;
        let x = (sw as i32 - w - (24.0 * dpi_scale).round() as i32).max(20);
        let y = (sh as i32 - h - (64.0 * dpi_scale).round() as i32).max(20);

        let mut st = Box::new(PipState {
            frame_slot,
            shape,
            mirror,
            user_closed,
            dpi_scale,
            factory,
            rt: None,
            bitmap: None,
            last_frame_ptr: 0,
            hovered: false,
            tracking_mouse: false,
            hover_btn: None,
        });
        let st_ptr = &mut *st as *mut PipState;

        let title = to_wide_null("MiRecord Webcam");
        // Cửa sổ riêng độc lập (hiện trên Taskbar & Alt+Tab với WS_EX_APPWINDOW)
        let hwnd = CreateWindowExW(
            WS_EX_APPWINDOW | WS_EX_TOPMOST,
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
                    st.hovered = false;
                    st.hover_btn = None;
                }
            });
            let _ = ShowWindow(hwnd, SW_HIDE);
            LRESULT(0)
        }
        WM_CLOSE => {
            PIP_STATE.with(|c| {
                let ptr = c.get();
                if !ptr.is_null() {
                    (*ptr).user_closed.store(true, Ordering::Release);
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
                if left || right || top || bottom {
                    return LRESULT(match (left, right, top, bottom) {
                        (true, _, true, _) => HTTOPLEFT as isize,
                        (_, true, true, _) => HTTOPRIGHT as isize,
                        (true, _, _, true) => HTBOTTOMLEFT as isize,
                        (_, true, _, true) => HTBOTTOMRIGHT as isize,
                        (true, _, _, _) => HTLEFT as isize,
                        (_, true, _, _) => HTRIGHT as isize,
                        (_, _, true, _) => HTTOP as isize,
                        _ => HTBOTTOM as isize,
                    });
                }

                // Kiểm tra xem chuột có nằm trên 2 nút Thu nhỏ / Đóng không
                let mut pt = POINT { x, y };
                let _ = ScreenToClient(hwnd, &mut pt);
                let mut crc = RECT::default();
                let _ = GetClientRect(hwnd, &mut crc);
                let mut over_btn = false;
                PIP_STATE.with(|c| {
                    let ptr = c.get();
                    if !ptr.is_null() {
                        let st = &*ptr;
                        let (min_rc, close_rc) =
                            st.btn_rects(crc.right.max(1) as f32, crc.bottom.max(1) as f32);
                        let fx = pt.x as f32;
                        let fy = pt.y as f32;
                        over_btn = rect_has(min_rc, fx, fy) || rect_has(close_rc, fx, fy);
                    }
                });
                if over_btn {
                    return LRESULT(HTCLIENT as isize);
                }
                return LRESULT(HTCAPTION as isize);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_MOUSEMOVE => {
            PIP_STATE.with(|c| {
                let ptr = c.get();
                if !ptr.is_null() {
                    let st = &mut *ptr;
                    if !st.tracking_mouse {
                        let mut tme = TRACKMOUSEEVENT {
                            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        let _ = TrackMouseEvent(&mut tme);
                        st.tracking_mouse = true;
                    }
                    let mut crc = RECT::default();
                    let _ = GetClientRect(hwnd, &mut crc);
                    let fx = (lparam.0 & 0xFFFF) as i16 as f32;
                    let fy = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                    let (min_rc, close_rc) =
                        st.btn_rects(crc.right.max(1) as f32, crc.bottom.max(1) as f32);
                    let new_btn = if rect_has(min_rc, fx, fy) {
                        Some(0)
                    } else if rect_has(close_rc, fx, fy) {
                        Some(1)
                    } else {
                        None
                    };
                    if !st.hovered || st.hover_btn != new_btn {
                        st.hovered = true;
                        st.hover_btn = new_btn;
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                }
            });
            LRESULT(0)
        }
        WM_NCMOUSEMOVE => {
            PIP_STATE.with(|c| {
                let ptr = c.get();
                if !ptr.is_null() {
                    let st = &mut *ptr;
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE | TME_NONCLIENT,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = TrackMouseEvent(&mut tme);
                    if !st.hovered || st.hover_btn.is_some() {
                        st.hovered = true;
                        st.hover_btn = None;
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                }
            });
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_NCMOUSELEAVE | WM_MOUSELEAVE => {
            PIP_STATE.with(|c| {
                let ptr = c.get();
                if !ptr.is_null() {
                    let st = &mut *ptr;
                    st.tracking_mouse = false;
                    if st.hovered || st.hover_btn.is_some() {
                        st.hovered = false;
                        st.hover_btn = None;
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            PIP_STATE.with(|c| {
                let ptr = c.get();
                if !ptr.is_null() {
                    let st = &mut *ptr;
                    let mut crc = RECT::default();
                    let _ = GetClientRect(hwnd, &mut crc);
                    let fx = (lparam.0 & 0xFFFF) as i16 as f32;
                    let fy = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                    let (min_rc, close_rc) =
                        st.btn_rects(crc.right.max(1) as f32, crc.bottom.max(1) as f32);
                    if rect_has(min_rc, fx, fy) {
                        let _ = ShowWindow(hwnd, SW_MINIMIZE);
                    } else if rect_has(close_rc, fx, fy) {
                        st.user_closed.store(true, Ordering::Release);
                        let _ = ShowWindow(hwnd, SW_HIDE);
                    }
                }
            });
            LRESULT(0)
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
