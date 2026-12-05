use crate::drawing::objects::{DrawColor, DrawTool};
use crate::drawing::DrawingEngine;
use crate::platform::d2d::{color_rgb, D2dLayeredSurface};
use crate::platform::win32::{
    bring_window_topmost_by_title, get_primary_screen_size, get_system_dpi_scale, to_wide_null,
};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, VK_CONTROL, VK_DELETE, VK_ESCAPE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, LoadCursorW,
    PostMessageW, PostQuitMessage, RegisterClassExW, SetCursor, SetWindowDisplayAffinity,
    ShowWindow, TranslateMessage, CS_HREDRAW, CS_VREDRAW, IDC_ARROW, IDC_CROSS, MSG, SW_HIDE,
    SW_SHOWNA, WDA_EXCLUDEFROMCAPTURE, WM_DESTROY, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_RBUTTONDOWN, WM_SETCURSOR, WM_USER, WNDCLASSEXW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

const WM_APP_SYNC_STATE: u32 = WM_USER + 101;
const WM_APP_CLOSE: u32 = WM_USER + 102;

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

        let title = to_wide_null("mirecord Countdown");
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
    engine: Mutex<DrawingEngine>,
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
            engine: Mutex::new(DrawingEngine::new()),
        });
        let shared_clone = Arc::clone(&shared);
        let handle = thread::spawn(move || run_annotation_thread(shared_clone));
        Self {
            shared,
            handle: Some(handle),
        }
    }

    fn post_sync(&self) {
        let raw = self.shared.hwnd_raw.load(Ordering::Acquire);
        if raw != 0 {
            unsafe {
                let _ = PostMessageW(HWND(raw as *mut _), WM_APP_SYNC_STATE, WPARAM(0), LPARAM(0));
            }
        }
    }

    pub fn set_active(&self, active: bool) {
        let prev = self.shared.active.swap(active, Ordering::AcqRel);
        if prev != active {
            self.post_sync();
        }
    }

    #[allow(dead_code)]
    pub fn set_tool(&self, tool: DrawTool) {
        if let Ok(mut eng) = self.shared.engine.lock() {
            eng.set_tool(tool);
        }
        self.post_sync();
    }

    #[allow(dead_code)]
    pub fn set_color(&self, color: DrawColor) {
        if let Ok(mut eng) = self.shared.engine.lock() {
            eng.active_color = color;
        }
        self.post_sync();
    }

    #[allow(dead_code)]
    pub fn undo(&self) {
        if let Ok(mut eng) = self.shared.engine.lock() {
            eng.undo();
        }
        self.post_sync();
    }

    #[allow(dead_code)]
    pub fn redo(&self) {
        if let Ok(mut eng) = self.shared.engine.lock() {
            eng.redo();
        }
        self.post_sync();
    }

    pub fn clear_all(&self) {
        if let Ok(mut eng) = self.shared.engine.lock() {
            eng.clear_all();
        }
        self.post_sync();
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
    surface: D2dLayeredSurface,
    drawing: bool,
}

impl AnnotationWndState {
    fn redraw(&self, hwnd: HWND, active: bool) {
        if let Ok(eng) = self.shared.engine.lock() {
            eng.render_to_surface(&self.surface, active);
        }
        self.surface.present(hwnd, 0, 0);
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
        let dpi_scale = get_system_dpi_scale().max(1.0);
        let logical_w = sw as f32 / dpi_scale;
        let logical_h = sh as f32 / dpi_scale;

        let Ok(surface) = D2dLayeredSurface::new_scaled(logical_w, logical_h, dpi_scale) else {
            return;
        };

        let mut state = Box::new(AnnotationWndState {
            shared: Arc::clone(&shared),
            surface,
            drawing: false,
        });
        let state_ptr = &mut *state as *mut AnnotationWndState;

        let title = to_wide_null("mirecord Annotation");
        // NOTE: Do NOT set WDA_EXCLUDEFROMCAPTURE so drawings are captured naturally in the video
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP,
            0,
            0,
            sw as i32,
            sh as i32,
            None,
            None,
            None,
            Some(state_ptr as *const _),
        )
        .unwrap_or_default();

        if hwnd.0.is_null() {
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
                    let active = st.shared.active.load(Ordering::Acquire);
                    if active {
                        st.redraw(hwnd, true);
                        let _ = ShowWindow(hwnd, SW_SHOWNA);
                        // Keep floating toolbar above annotation layer so buttons remain clickable
                        bring_window_topmost_by_title(&st.shared.toolbar_title);
                    } else {
                        st.drawing = false;
                        st.redraw(hwnd, false);
                        let _ = ShowWindow(hwnd, SW_HIDE);
                    }
                }
            });
            LRESULT(0)
        }
        WM_SETCURSOR => {
            let mut is_select = false;
            ANNOTATION_STATE.with(|cell| {
                let ptr = cell.get();
                if !ptr.is_null() {
                    let st = &*ptr;
                    if let Ok(eng) = st.shared.engine.lock() {
                        is_select = eng.active_tool == DrawTool::Select;
                    }
                }
            });
            let cur_id = if is_select { IDC_ARROW } else { IDC_CROSS };
            if let Ok(cur) = LoadCursorW(None, cur_id) {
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
                    let lx = x as f32 / st.surface.dpi_scale;
                    let ly = y as f32 / st.surface.dpi_scale;
                    st.drawing = true;
                    if let Ok(mut eng) = st.shared.engine.lock() {
                        eng.on_pointer_down(lx, ly);
                    }
                    st.redraw(hwnd, true);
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
                        let lx = x as f32 / st.surface.dpi_scale;
                        let ly = y as f32 / st.surface.dpi_scale;
                        if let Ok(mut eng) = st.shared.engine.lock() {
                            eng.on_pointer_move(lx, ly);
                        }
                        st.redraw(hwnd, true);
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
                    if let Ok(mut eng) = st.shared.engine.lock() {
                        eng.on_pointer_up();
                    }
                    st.redraw(hwnd, true);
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
                    if let Ok(mut eng) = st.shared.engine.lock() {
                        eng.undo();
                    }
                    st.redraw(hwnd, true);
                }
            });
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            let ctrl = (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0;
            ANNOTATION_STATE.with(|cell| {
                let ptr = cell.get();
                if !ptr.is_null() {
                    let st = &mut *ptr;
                    if vk == VK_ESCAPE.0 {
                        st.shared.active.store(false, Ordering::Release);
                        st.shared.esc_pressed.store(true, Ordering::Release);
                        st.drawing = false;
                        let _ = ShowWindow(hwnd, SW_HIDE);
                    } else if ctrl && vk == b'Z' as u16 {
                        if let Ok(mut eng) = st.shared.engine.lock() {
                            eng.undo();
                        }
                        st.redraw(hwnd, true);
                    } else if ctrl && vk == b'Y' as u16 {
                        if let Ok(mut eng) = st.shared.engine.lock() {
                            eng.redo();
                        }
                        st.redraw(hwnd, true);
                    } else if vk == VK_DELETE.0 {
                        if let Ok(mut eng) = st.shared.engine.lock() {
                            eng.delete_selected();
                        }
                        st.redraw(hwnd, true);
                    } else {
                        let new_tool = match vk as u8 {
                            b'1' => Some(DrawTool::Select),
                            b'2' => Some(DrawTool::Pen),
                            b'3' => Some(DrawTool::Highlighter),
                            b'4' => Some(DrawTool::Arrow),
                            b'5' => Some(DrawTool::Line),
                            b'6' => Some(DrawTool::Rectangle),
                            b'7' => Some(DrawTool::Ellipse),
                            _ => None,
                        };
                        if let Some(t) = new_tool {
                            if let Ok(mut eng) = st.shared.engine.lock() {
                                eng.set_tool(t);
                            }
                            st.redraw(hwnd, true);
                        }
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
