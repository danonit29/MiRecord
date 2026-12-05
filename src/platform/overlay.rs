use crate::platform::d2d::{color_rgb, D2dLayeredSurface};
use crate::platform::win32::{
    bring_window_topmost_by_title, get_primary_screen_size, get_system_dpi_scale, to_wide_null,
};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
    AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS,
    HBITMAP,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, LoadCursorW,
    PostMessageW, PostQuitMessage, RegisterClassExW, SetCursor, SetWindowDisplayAffinity,
    ShowWindow, TranslateMessage, UpdateLayeredWindow, CS_HREDRAW, CS_VREDRAW, IDC_CROSS, MSG,
    SW_HIDE, SW_SHOWNA, ULW_ALPHA, WDA_EXCLUDEFROMCAPTURE, WM_DESTROY, WM_KEYDOWN,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONDOWN, WM_SETCURSOR, WM_USER,
    WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};

const WM_APP_SYNC_STATE: u32 = WM_USER + 101;
const WM_APP_CLOSE: u32 = WM_USER + 102;

fn make_layered_dib(width: i32, height: i32) -> Option<(HBITMAP, *mut u32)> {
    unsafe {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height, // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let hdc_screen = GetDC(None);
        let hbmp = CreateDIBSection(hdc_screen, &bmi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        ReleaseDC(None, hdc_screen);
        if bits.is_null() {
            let _ = DeleteObject(hbmp);
            return None;
        }
        Some((hbmp, bits as *mut u32))
    }
}

fn push_layered_bitmap(hwnd: HWND, hbmp: HBITMAP, x: i32, y: i32, w: i32, h: i32) {
    unsafe {
        let hdc_screen = GetDC(None);
        let hdc_mem = CreateCompatibleDC(hdc_screen);
        let old_bmp = SelectObject(hdc_mem, hbmp);

        let dst_pos = POINT { x, y };
        let win_size = SIZE { cx: w, cy: h };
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
            hdc_mem,
            Some(&src_pos),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        );

        SelectObject(hdc_mem, old_bmp);
        let _ = DeleteDC(hdc_mem);
        ReleaseDC(None, hdc_screen);
    }
}

// ============================================================================
// 1. PURE WHITE NUMBER COUNTDOWN OVERLAY (3 - 2 - 1) WITH ZERO BOX/FRAME
// ============================================================================

struct CountdownShared {
    digit: AtomicU32, // 0 = hidden, 1..=3 = visible digit
    hwnd_raw: AtomicIsize,
}

pub struct CountdownOverlay {
    shared: Arc<CountdownShared>,
    handle: Option<JoinHandle<()>>,
}

impl CountdownOverlay {
    pub fn new() -> Self {
        let shared = Arc::new(CountdownShared {
            digit: AtomicU32::new(0),
            hwnd_raw: AtomicIsize::new(0),
        });
        let shared_clone = Arc::clone(&shared);
        let handle = thread::spawn(move || run_countdown_thread(shared_clone));
        Self {
            shared,
            handle: Some(handle),
        }
    }

    pub fn set_digit(&self, digit: Option<u32>) {
        let val = digit.unwrap_or(0);
        let prev = self.shared.digit.swap(val, Ordering::AcqRel);
        if prev != val {
            let raw = self.shared.hwnd_raw.load(Ordering::Acquire);
            if raw != 0 {
                unsafe {
                    let _ = PostMessageW(HWND(raw as *mut _), WM_APP_SYNC_STATE, WPARAM(0), LPARAM(0));
                }
            }
        }
    }
}

impl Drop for CountdownOverlay {
    fn drop(&mut self) {
        let raw = self.shared.hwnd_raw.load(Ordering::Acquire);
        if raw != 0 {
            unsafe {
                let _ = PostMessageW(HWND(raw as *mut _), WM_APP_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

struct CountdownWndState {
    shared: Arc<CountdownShared>,
    size: i32,
    pos_x: i32,
    pos_y: i32,
    surface: D2dLayeredSurface,
    last_rendered: u32,
}

fn run_countdown_thread(shared: Arc<CountdownShared>) {
    unsafe {
        let class_name = to_wide_null("MiRecorderCountdownOverlayWnd");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(countdown_wnd_proc),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let (sw, sh) = get_primary_screen_size();
        let dpi_scale = get_system_dpi_scale();
        let Ok(surface) = D2dLayeredSurface::new_scaled(220.0, 220.0, dpi_scale) else {
            return;
        };
        let size = surface.width;
        let pos_x = ((sw as i32 - size) / 2).max(0);
        let pos_y = ((sh as i32 - size) / 2).max(0);

        let mut state = Box::new(CountdownWndState {
            shared: Arc::clone(&shared),
            size,
            pos_x,
            pos_y,
            surface,
            last_rendered: 0,
        });
        let state_ptr = &mut *state as *mut CountdownWndState;

        let title = to_wide_null("MiRecorder Countdown");
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE,
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP,
            pos_x,
            pos_y,
            size,
            size,
            None,
            None,
            None,
            Some(state_ptr as *const _),
        )
        .unwrap_or_default();

        if hwnd.0.is_null() {
            return;
        }

        let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
        shared.hwnd_raw.store(hwnd.0 as isize, Ordering::Release);

        COUNTDOWN_STATE.with(|cell| cell.set(state_ptr));
        let _ = PostMessageW(hwnd, WM_APP_SYNC_STATE, WPARAM(0), LPARAM(0));

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        COUNTDOWN_STATE.with(|cell| cell.set(std::ptr::null_mut()));
        shared.hwnd_raw.store(0, Ordering::Release);
    }
}

thread_local! {
    static COUNTDOWN_STATE: std::cell::Cell<*mut CountdownWndState> = const { std::cell::Cell::new(std::ptr::null_mut()) };
}

unsafe extern "system" fn countdown_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_APP_SYNC_STATE => {
            COUNTDOWN_STATE.with(|cell| {
                let ptr = cell.get();
                if !ptr.is_null() {
                    let st = &mut *ptr;
                    let d = st.shared.digit.load(Ordering::Acquire);
                    if d == 0 {
                        st.last_rendered = 0;
                        let _ = ShowWindow(hwnd, SW_HIDE);
                    } else {
                        if st.last_rendered != d {
                            let logical_sz = st.size as f32 / st.surface.dpi_scale;
                            render_countdown_digit_d2d(&st.surface, logical_sz, d);
                            st.last_rendered = d;
                        }
                        st.surface.present(hwnd, st.pos_x, st.pos_y);
                        let _ = ShowWindow(hwnd, SW_SHOWNA);
                    }
                }
            });
            LRESULT(0)
        }
        WM_APP_CLOSE => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// DirectWrite razor-sharp pure white countdown digit (zero frame, zero blur).
pub fn render_countdown_digit_d2d(surface: &D2dLayeredSurface, size: f32, digit: u32) {
    if surface.begin_draw().is_err() {
        return;
    }
    if let (Ok(fmt), Ok(white)) = (
        surface.text_format(
            "Segoe UI",
            size * 0.68,
            DWRITE_FONT_WEIGHT_BOLD,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        ),
        surface.brush(color_rgb(255, 255, 255)),
    ) {
        let rect = D2D_RECT_F {
            left: 0.0,
            top: 0.0,
            right: size,
            bottom: size,
        };
        surface.draw_text(&digit.to_string(), &fmt, rect, &white);
    }
    surface.end_draw();
}

// ============================================================================
// 2. IN-PLACE TRANSPARENT SCREEN ANNOTATION OVERLAY (NO NEW OPAQUE WINDOW)
// ============================================================================

struct AnnotationShared {
    active: AtomicBool,
    esc_pressed: AtomicBool,
    hwnd_raw: AtomicIsize,
    toolbar_title: String,
}

pub struct AnnotationOverlay {
    shared: Arc<AnnotationShared>,
    handle: Option<JoinHandle<()>>,
}

impl AnnotationOverlay {
    pub fn new(toolbar_title: &str) -> Self {
        let shared = Arc::new(AnnotationShared {
            active: AtomicBool::new(false),
            esc_pressed: AtomicBool::new(false),
            hwnd_raw: AtomicIsize::new(0),
            toolbar_title: toolbar_title.to_string(),
        });
        let shared_clone = Arc::clone(&shared);
        let handle = thread::spawn(move || run_annotation_thread(shared_clone));
        Self {
            shared,
            handle: Some(handle),
        }
    }

    pub fn set_active(&self, active: bool) {
        let prev = self.shared.active.swap(active, Ordering::AcqRel);
        if prev != active {
            let raw = self.shared.hwnd_raw.load(Ordering::Acquire);
            if raw != 0 {
                unsafe {
                    let _ = PostMessageW(HWND(raw as *mut _), WM_APP_SYNC_STATE, WPARAM(0), LPARAM(0));
                }
            }
        }
    }

    pub fn take_esc_pressed(&self) -> bool {
        self.shared.esc_pressed.swap(false, Ordering::AcqRel)
    }
}

impl Drop for AnnotationOverlay {
    fn drop(&mut self) {
        let raw = self.shared.hwnd_raw.load(Ordering::Acquire);
        if raw != 0 {
            unsafe {
                let _ = PostMessageW(HWND(raw as *mut _), WM_APP_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

struct AnnotationWndState {
    shared: Arc<AnnotationShared>,
    width: i32,
    height: i32,
    hbmp: HBITMAP,
    pixels: *mut u32,
    drawing: bool,
    last_pt: Option<(i32, i32)>,
}

const OVERLAY_HIT_BG: u32 = 0x0100_0000; // 1/255 alpha: visually invisible, captures mouse clicks

impl AnnotationWndState {
    fn clear_canvas(&mut self) {
        let slice = unsafe {
            std::slice::from_raw_parts_mut(self.pixels, (self.width * self.height) as usize)
        };
        slice.fill(OVERLAY_HIT_BG);
    }

    fn draw_brush_segment(&mut self, x0: i32, y0: i32, x1: i32, y1: i32) {
        let radius = 2.4_f32;
        let bound = radius.ceil() as i32 + 1;

        let min_x = (x0.min(x1) - bound).max(0);
        let max_x = (x0.max(x1) + bound).min(self.width - 1);
        let min_y = (y0.min(y1) - bound).max(0);
        let max_y = (y0.max(y1) + bound).min(self.height - 1);

        let dx = (x1 - x0) as f32;
        let dy = (y1 - y0) as f32;
        let len_sq = dx * dx + dy * dy;

        let slice = unsafe {
            std::slice::from_raw_parts_mut(self.pixels, (self.width * self.height) as usize)
        };

        for py in min_y..=max_y {
            let row = py * self.width;
            for px in min_x..=max_x {
                let t = if len_sq < 0.0001 {
                    0.0
                } else {
                    (((px - x0) as f32 * dx + (py - y0) as f32 * dy) / len_sq).clamp(0.0, 1.0)
                };
                let cx = x0 as f32 + t * dx;
                let cy = y0 as f32 + t * dy;
                let dist = ((px as f32 - cx).powi(2) + (py as f32 - cy).powi(2)).sqrt();

                if dist <= radius + 0.8 {
                    let cov = ((radius + 0.8 - dist) / 1.2).clamp(0.0, 1.0);
                    let idx = (row + px) as usize;
                    let prev_a = (slice[idx] >> 24) as f32 / 255.0;
                    let new_a = prev_a.max(cov);
                    let a_byte = (new_a * 255.0).round().clamp(1.0, 255.0) as u32;
                    // Premultiplied red (#EF4444 = 239, 68, 68)
                    let r = (239.0 * new_a).round() as u32;
                    let g = (68.0 * new_a).round() as u32;
                    let b = (68.0 * new_a).round() as u32;
                    slice[idx] = (a_byte << 24) | (r << 16) | (g << 8) | b;
                }
            }
        }
    }
}

thread_local! {
    static ANNOTATION_STATE: std::cell::Cell<*mut AnnotationWndState> = const { std::cell::Cell::new(std::ptr::null_mut()) };
}

fn run_annotation_thread(shared: Arc<AnnotationShared>) {
    unsafe {
        let class_name = to_wide_null("MiRecorderAnnotationOverlayWnd");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(annotation_wnd_proc),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let (sw, sh) = get_primary_screen_size();
        let width = sw as i32;
        let height = sh as i32;

        let Some((hbmp, pixels)) = make_layered_dib(width, height) else {
            return;
        };

        let mut state = Box::new(AnnotationWndState {
            shared: Arc::clone(&shared),
            width,
            height,
            hbmp,
            pixels,
            drawing: false,
            last_pt: None,
        });
        state.clear_canvas();
        let state_ptr = &mut *state as *mut AnnotationWndState;

        let title = to_wide_null("MiRecorder Annotation");
        // NOTE: Do NOT set WDA_EXCLUDEFROMCAPTURE so drawings are captured naturally in the video
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP,
            0,
            0,
            width,
            height,
            None,
            None,
            None,
            Some(state_ptr as *const _),
        )
        .unwrap_or_default();

        if hwnd.0.is_null() {
            let _ = DeleteObject(hbmp);
            return;
        }

        shared.hwnd_raw.store(hwnd.0 as isize, Ordering::Release);
        ANNOTATION_STATE.with(|cell| cell.set(state_ptr));

        let _ = PostMessageW(hwnd, WM_APP_SYNC_STATE, WPARAM(0), LPARAM(0));

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        ANNOTATION_STATE.with(|cell| cell.set(std::ptr::null_mut()));
        shared.hwnd_raw.store(0, Ordering::Release);
        let _ = DeleteObject(hbmp);
    }
}

fn unpack_xy(lparam: LPARAM) -> (i32, i32) {
    let x = (lparam.0 & 0xFFFF) as i16 as i32;
    let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
    (x, y)
}

unsafe extern "system" fn annotation_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_APP_SYNC_STATE => {
            ANNOTATION_STATE.with(|cell| {
                let ptr = cell.get();
                if !ptr.is_null() {
                    let st = &mut *ptr;
                    if st.shared.active.load(Ordering::Acquire) {
                        push_layered_bitmap(hwnd, st.hbmp, 0, 0, st.width, st.height);
                        let _ = ShowWindow(hwnd, SW_SHOWNA);
                        // Keep floating toolbar above annotation layer so buttons remain clickable
                        bring_window_topmost_by_title(&st.shared.toolbar_title);
                    } else {
                        st.drawing = false;
                        st.last_pt = None;
                        st.clear_canvas();
                        let _ = ShowWindow(hwnd, SW_HIDE);
                    }
                }
            });
            LRESULT(0)
        }
        WM_SETCURSOR => {
            if let Ok(cur) = LoadCursorW(None, IDC_CROSS) {
                SetCursor(cur);
            }
            LRESULT(1)
        }
        WM_LBUTTONDOWN => {
            ANNOTATION_STATE.with(|cell| {
                let ptr = cell.get();
                if !ptr.is_null() {
                    let st = &mut *ptr;
                    let (x, y) = unpack_xy(lparam);
                    st.drawing = true;
                    st.last_pt = Some((x, y));
                    st.draw_brush_segment(x, y, x, y);
                    push_layered_bitmap(hwnd, st.hbmp, 0, 0, st.width, st.height);
                    SetCapture(hwnd);
                }
            });
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            ANNOTATION_STATE.with(|cell| {
                let ptr = cell.get();
                if !ptr.is_null() {
                    let st = &mut *ptr;
                    if st.drawing {
                        let (x, y) = unpack_xy(lparam);
                        let (px, py) = st.last_pt.unwrap_or((x, y));
                        st.draw_brush_segment(px, py, x, y);
                        st.last_pt = Some((x, y));
                        push_layered_bitmap(hwnd, st.hbmp, 0, 0, st.width, st.height);
                    }
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            ANNOTATION_STATE.with(|cell| {
                let ptr = cell.get();
                if !ptr.is_null() {
                    let st = &mut *ptr;
                    st.drawing = false;
                    st.last_pt = None;
                    let _ = ReleaseCapture();
                }
            });
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            ANNOTATION_STATE.with(|cell| {
                let ptr = cell.get();
                if !ptr.is_null() {
                    let st = &mut *ptr;
                    st.clear_canvas();
                    push_layered_bitmap(hwnd, st.hbmp, 0, 0, st.width, st.height);
                }
            });
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if wparam.0 as u16 == VK_ESCAPE.0 {
                ANNOTATION_STATE.with(|cell| {
                    let ptr = cell.get();
                    if !ptr.is_null() {
                        let st = &mut *ptr;
                        st.shared.active.store(false, Ordering::Release);
                        st.shared.esc_pressed.store(true, Ordering::Release);
                        st.drawing = false;
                        st.last_pt = None;
                        st.clear_canvas();
                        let _ = ShowWindow(hwnd, SW_HIDE);
                    }
                });
            }
            LRESULT(0)
        }
        WM_APP_CLOSE => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
