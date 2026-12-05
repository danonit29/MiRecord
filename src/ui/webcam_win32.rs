use crate::capture::webcam::{WebcamFrame, WebcamRunner};
use crate::platform::win32::{get_primary_screen_size, get_system_dpi_scale, to_wide_null};
use crossbeam_channel::{bounded, Receiver};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateEllipticRgn, CreateRoundRectRgn, DeleteObject, EndPaint, FillRect,
    GetStockObject, InvalidateRect, SetBrushOrgEx, SetStretchBltMode, SetWindowRgn,
    StretchDIBits, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLACK_BRUSH, DIB_RGB_COLORS, HALFTONE,
    HBRUSH, PAINTSTRUCT, SRCCOPY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    GetWindowRect, KillTimer, LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassExW,
    SetTimer, SetWindowPos, ShowWindow, TranslateMessage, CS_HREDRAW, CS_VREDRAW, HTBOTTOM,
    HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT,
    HWND_TOPMOST, IDC_ARROW, MINMAXINFO, MSG, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SW_HIDE,
    SW_SHOWNA, WM_DESTROY, WM_GETMINMAXINFO, WM_NCHITTEST, WM_PAINT, WM_SIZE, WM_SIZING, WM_TIMER,
    WM_USER, WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

const WM_CAM_CLOSE: u32 = WM_USER + 201;
const WM_CAM_SHOW: u32 = WM_USER + 202;
const WM_CAM_HIDE: u32 = WM_USER + 203;
const WM_CAM_SYNC_SHAPE: u32 = WM_USER + 204;
const TIMER_POLL_FRAME: usize = 1;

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

/// Independent Camera Engine & Resizable PiP Window.
/// Runs on dedicated threads so webcam capture/rendering never blocks 60 FPS screen recording.
pub struct WebcamPipWindow {
    hwnd_raw: Arc<AtomicIsize>,
    handle: Option<JoinHandle<()>>,
    runner: Option<WebcamRunner>,
    frame_slot: Arc<Mutex<Option<WebcamFrame>>>,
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
    }

    pub fn is_mirror(&self) -> bool {
        self.mirror.load(Ordering::Acquire)
    }

    pub fn open(&mut self, device_index: usize) {
        self.close_stream();
        let (tx, rx) = bounded(2);
        let slot = Arc::clone(&self.frame_slot);
        let hwnd_ref = Arc::clone(&self.hwnd_raw);
        let mirror_ref = Arc::clone(&self.mirror);
        self.runner = Some(WebcamRunner::start(device_index, tx));

        // Asynchronous frame forwarding thread (never blocks screen capture or UI)
        thread::spawn(move || forward_frames(rx, slot, hwnd_ref, mirror_ref));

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
    slot: Arc<Mutex<Option<WebcamFrame>>>,
    hwnd_raw: Arc<AtomicIsize>,
    mirror: Arc<AtomicBool>,
) {
    while let Ok(res) = rx.recv() {
        if let Ok(mut frame) = res {
            let do_mirror = mirror.load(Ordering::Acquire);
            let w = frame.width;
            let h = frame.height;

            // Convert RGBA -> BGRA and optionally mirror horizontally in one pass
            if do_mirror && w > 0 {
                for row in 0..h {
                    let row_start = row * w * 4;
                    let row_slice = &mut frame.rgba[row_start..row_start + w * 4];
                    for x in 0..(w / 2) {
                        let li = x * 4;
                        let ri = (w - 1 - x) * 4;
                        let lb = row_slice[li + 2];
                        let lg = row_slice[li + 1];
                        let lr = row_slice[li];
                        let rb = row_slice[ri + 2];
                        let rg = row_slice[ri + 1];
                        let rr = row_slice[ri];
                        row_slice[li] = rb;
                        row_slice[li + 1] = rg;
                        row_slice[li + 2] = rr;
                        row_slice[ri] = lb;
                        row_slice[ri + 1] = lg;
                        row_slice[ri + 2] = lr;
                    }
                    if w % 2 == 1 {
                        let mi = (w / 2) * 4;
                        row_slice.swap(mi, mi + 2);
                    }
                }
            } else {
                for px in frame.rgba.chunks_exact_mut(4) {
                    px.swap(0, 2);
                }
            }

            if let Ok(mut g) = slot.lock() {
                *g = Some(frame);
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
    frame_slot: Arc<Mutex<Option<WebcamFrame>>>,
    shape: Arc<AtomicU8>,
    dpi_scale: f32,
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
                if !rgn.is_invalid() && SetWindowRgn(hwnd, rgn, true) == 0 {
                    let _ = DeleteObject(rgn);
                }
            }
            CameraShape::Circle => {
                let d = w.min(h);
                let ox = (w - d) / 2;
                let oy = (h - d) / 2;
                let rgn = CreateEllipticRgn(ox, oy, ox + d + 1, oy + d + 1);
                if !rgn.is_invalid() && SetWindowRgn(hwnd, rgn, true) == 0 {
                    let _ = DeleteObject(rgn);
                }
            }
            CameraShape::Rectangle => {
                let _ = SetWindowRgn(hwnd, None, true);
            }
        }
    }
}

fn run_pip_thread(
    hwnd_raw: Arc<AtomicIsize>,
    frame_slot: Arc<Mutex<Option<WebcamFrame>>>,
    shape: Arc<AtomicU8>,
    _mirror: Arc<AtomicBool>,
) {
    unsafe {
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
        let h = (210.0 * dpi_scale).round() as i32; // Natural 4:3 default, resizable freely with center-crop
        let x = (sw as i32 - w - (24.0 * dpi_scale).round() as i32).max(20);
        let y = (sh as i32 - h - (64.0 * dpi_scale).round() as i32).max(20);

        let mut st = Box::new(PipState {
            frame_slot,
            shape,
            dpi_scale,
        });
        let st_ptr = &mut *st as *mut PipState;

        let title = to_wide_null("MiRecorder Webcam");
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
        WM_CAM_SHOW => {
            PIP_STATE.with(|c| {
                let ptr = c.get();
                if !ptr.is_null() {
                    let st = &*ptr;
                    let sh = CameraShape::from_u8(st.shape.load(Ordering::Acquire));
                    apply_pip_window_shape(hwnd, sh, st.dpi_scale);
                }
            });
            let _ = ShowWindow(hwnd, SW_SHOWNA);
            let _ = SetTimer(hwnd, TIMER_POLL_FRAME, 33, None);
            LRESULT(0)
        }
        WM_CAM_HIDE => {
            let _ = KillTimer(hwnd, TIMER_POLL_FRAME);
            let _ = ShowWindow(hwnd, SW_HIDE);
            LRESULT(0)
        }
        WM_CAM_SYNC_SHAPE => {
            PIP_STATE.with(|c| {
                let ptr = c.get();
                if !ptr.is_null() {
                    let st = &*ptr;
                    let sh = CameraShape::from_u8(st.shape.load(Ordering::Acquire));
                    if sh == CameraShape::Circle {
                        let mut wr = RECT::default();
                        if GetWindowRect(hwnd, &mut wr).is_ok() {
                            let side = (wr.right - wr.left).min(wr.bottom - wr.top).max(160);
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
                    apply_pip_window_shape(hwnd, sh, st.dpi_scale);
                    let _ = InvalidateRect(hwnd, None, false);
                }
            });
            LRESULT(0)
        }
        WM_CAM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_GETMINMAXINFO => {
            let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
            mmi.ptMinTrackSize = POINT { x: 140, y: 140 };
            mmi.ptMaxTrackSize = POINT { x: 960, y: 960 };
            LRESULT(0)
        }
        WM_NCHITTEST => {
            let sx = (lparam.0 & 0xFFFF) as i16 as i32;
            let sy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut wr = RECT::default();
            if GetWindowRect(hwnd, &mut wr).is_ok() {
                let edge = 10;
                let left = sx < wr.left + edge;
                let right = sx >= wr.right - edge;
                let top = sy < wr.top + edge;
                let bottom = sy >= wr.bottom - edge;

                let hit = match (left, right, top, bottom) {
                    (true, _, true, _) => HTTOPLEFT,
                    (_, true, true, _) => HTTOPRIGHT,
                    (true, _, _, true) => HTBOTTOMLEFT,
                    (_, true, _, true) => HTBOTTOMRIGHT,
                    (true, _, _, _) => HTLEFT,
                    (_, true, _, _) => HTRIGHT,
                    (_, _, true, _) => HTTOP,
                    (_, _, _, true) => HTBOTTOM,
                    _ => HTCAPTION,
                };
                return LRESULT(hit as isize);
            }
            LRESULT(HTCAPTION as isize)
        }
        WM_SIZING => {
            let mut is_circle = false;
            PIP_STATE.with(|c| {
                let ptr = c.get();
                if !ptr.is_null() {
                    let st = &*ptr;
                    is_circle = st.shape.load(Ordering::Acquire) == CameraShape::Circle as u8;
                }
            });
            if is_circle {
                let r = &mut *(lparam.0 as *mut RECT);
                let w = r.right - r.left;
                let h = r.bottom - r.top;
                let side = w.max(h).max(140);
                r.right = r.left + side;
                r.bottom = r.top + side;
                return LRESULT(1);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_SIZE => {
            PIP_STATE.with(|c| {
                let ptr = c.get();
                if !ptr.is_null() {
                    let st = &*ptr;
                    let sh = CameraShape::from_u8(st.shape.load(Ordering::Acquire));
                    apply_pip_window_shape(hwnd, sh, st.dpi_scale);
                }
            });
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_TIMER => {
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);

            let mut painted = false;
            PIP_STATE.with(|c| {
                let ptr = c.get();
                if !ptr.is_null() {
                    let st = &*ptr;
                    if let Ok(guard) = st.frame_slot.try_lock() {
                        if let Some(frame) = guard.as_ref() {
                            let dst_w = rc.right.max(1) as f32;
                            let dst_h = rc.bottom.max(1) as f32;
                            let fw = frame.width.max(1) as f32;
                            let fh = frame.height.max(1) as f32;

                            // Center-crop (aspect-fill) so camera is NEVER squished or stretched
                            let dst_aspect = dst_w / dst_h;
                            let src_aspect = fw / fh;
                            let (src_x, src_y, src_w, src_h) = if src_aspect > dst_aspect {
                                let crop_w = (fh * dst_aspect).round().clamp(1.0, fw);
                                let ox = ((fw - crop_w) * 0.5).round();
                                (ox as i32, 0i32, crop_w as i32, frame.height as i32)
                            } else {
                                let crop_h = (fw / dst_aspect).round().clamp(1.0, fh);
                                let oy = ((fh - crop_h) * 0.5).round();
                                (0i32, oy as i32, frame.width as i32, crop_h as i32)
                            };

                            let bmi = BITMAPINFO {
                                bmiHeader: BITMAPINFOHEADER {
                                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                                    biWidth: frame.width as i32,
                                    biHeight: -(frame.height as i32),
                                    biPlanes: 1,
                                    biBitCount: 32,
                                    biCompression: BI_RGB.0,
                                    ..Default::default()
                                },
                                ..Default::default()
                            };
                            let _ = SetStretchBltMode(hdc, HALFTONE);
                            let _ = SetBrushOrgEx(hdc, 0, 0, None);
                            let _ = StretchDIBits(
                                hdc,
                                0,
                                0,
                                rc.right,
                                rc.bottom,
                                src_x,
                                src_y,
                                src_w,
                                src_h,
                                Some(frame.rgba.as_ptr() as *const _),
                                &bmi,
                                DIB_RGB_COLORS,
                                SRCCOPY,
                            );
                            painted = true;
                        }
                    }
                }
            });

            if !painted {
                let black = HBRUSH(GetStockObject(BLACK_BRUSH).0);
                FillRect(hdc, &rc, black);
            }
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
