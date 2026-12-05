use crate::capture::webcam::{WebcamFrame, WebcamRunner};
use crate::platform::win32::{get_primary_screen_size, to_wide_null};
use crossbeam_channel::{bounded, Receiver};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, FillRect, GetStockObject, InvalidateRect, SetBrushOrgEx,
    SetStretchBltMode, StretchDIBits, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLACK_BRUSH,
    DIB_RGB_COLORS, HALFTONE, HBRUSH, PAINTSTRUCT, SRCCOPY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    KillTimer, LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassExW, SendMessageW,
    SetTimer, ShowWindow, TranslateMessage, CS_HREDRAW, CS_VREDRAW, HTCAPTION, IDC_ARROW, MSG,
    SW_HIDE, SW_SHOWNA, WM_DESTROY, WM_LBUTTONDOWN, WM_NCLBUTTONDOWN, WM_PAINT, WM_TIMER, WM_USER,
    WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

const WM_CAM_CLOSE: u32 = WM_USER + 201;
const WM_CAM_SHOW: u32 = WM_USER + 202;
const WM_CAM_HIDE: u32 = WM_USER + 203;
const TIMER_POLL_FRAME: usize = 1;

pub struct WebcamPipWindow {
    hwnd_raw: Arc<AtomicIsize>,
    handle: Option<JoinHandle<()>>,
    runner: Option<WebcamRunner>,
    frame_slot: Arc<std::sync::Mutex<Option<WebcamFrame>>>,
}

impl WebcamPipWindow {
    pub fn new() -> Self {
        let hwnd_raw = Arc::new(AtomicIsize::new(0));
        let frame_slot = Arc::new(std::sync::Mutex::new(None));
        let hwnd_clone = Arc::clone(&hwnd_raw);
        let slot_clone = Arc::clone(&frame_slot);
        let handle = thread::spawn(move || run_pip_thread(hwnd_clone, slot_clone));
        Self {
            hwnd_raw,
            handle: Some(handle),
            runner: None,
            frame_slot,
        }
    }

    pub fn open(&mut self, device_index: usize) {
        self.close_stream();
        let (tx, rx) = bounded(2);
        let slot = Arc::clone(&self.frame_slot);
        let hwnd_ref = Arc::clone(&self.hwnd_raw);
        self.runner = Some(WebcamRunner::start(device_index, tx));

        // Forward frames into shared slot for GDI repaint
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
    slot: Arc<std::sync::Mutex<Option<WebcamFrame>>>,
    hwnd_raw: Arc<AtomicIsize>,
) {
    while let Ok(res) = rx.recv() {
        if let Ok(mut frame) = res {
            // Convert RGBA back to BGRA for StretchDIBits
            for px in frame.rgba.chunks_exact_mut(4) {
                px.swap(0, 2);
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
    frame_slot: Arc<std::sync::Mutex<Option<WebcamFrame>>>,
}

thread_local! {
    static PIP_STATE: std::cell::Cell<*mut PipState> = const { std::cell::Cell::new(std::ptr::null_mut()) };
}

fn run_pip_thread(
    hwnd_raw: Arc<AtomicIsize>,
    frame_slot: Arc<std::sync::Mutex<Option<WebcamFrame>>>,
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
        let w = 288i32;
        let h = 162i32;
        let x = (sw as i32 - w - 24).max(20);
        let y = (sh as i32 - h - 64).max(20);

        let mut st = Box::new(PipState { frame_slot });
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
            let _ = ShowWindow(hwnd, SW_SHOWNA);
            let _ = SetTimer(hwnd, TIMER_POLL_FRAME, 33, None);
            LRESULT(0)
        }
        WM_CAM_HIDE => {
            let _ = KillTimer(hwnd, TIMER_POLL_FRAME);
            let _ = ShowWindow(hwnd, SW_HIDE);
            LRESULT(0)
        }
        WM_CAM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
            SendMessageW(hwnd, WM_NCLBUTTONDOWN, WPARAM(HTCAPTION as usize), LPARAM(0));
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
                    if let Ok(guard) = st.frame_slot.lock() {
                        if let Some(frame) = guard.as_ref() {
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
                                0,
                                0,
                                frame.width as i32,
                                frame.height as i32,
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
