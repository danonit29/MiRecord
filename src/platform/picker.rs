use crate::platform::d2d::{color_rgb, color_rgba, D2dLayeredSurface};
use crate::platform::win32::{get_primary_screen_size, get_system_dpi_scale, to_wide_null};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EnumWindows, GetCursorPos,
    GetMessageW, GetWindowLongW, GetWindowRect, GetWindowTextW, IsIconic, IsWindowVisible,
    LoadCursorW, PostQuitMessage, RegisterClassExW, SetCursor, SetWindowPos, ShowWindow,
    TranslateMessage, CS_HREDRAW, CS_VREDRAW, GWL_EXSTYLE, HWND_TOPMOST, IDC_CROSS, MSG,
    SWP_NOACTIVATE, SW_HIDE, SW_SHOW, SW_SHOWNA, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_RBUTTONDOWN, WM_SETCURSOR, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

#[derive(Clone, Copy)]
enum PickerMode {
    Region,
    Window { exclude_hwnd: isize },
}

struct PickerState {
    mode: PickerMode,
    surface: D2dLayeredSurface,
    overlay_hwnd: HWND,
    dragging: bool,
    start_pt: (f32, f32),
    curr_pt: (f32, f32),
    hover_win: Option<(isize, RECT)>,
    result_region: Option<(i32, i32, u32, u32)>,
    result_window: Option<(isize, i32, i32, u32, u32)>,
    done: bool,
}

thread_local! {
    static PICKER_PTR: std::cell::Cell<*mut PickerState> = const { std::cell::Cell::new(std::ptr::null_mut()) };
}

fn find_window_at(pt: POINT, exclude_a: isize, exclude_b: isize) -> Option<(isize, RECT)> {
    struct SearchCtx {
        pt: POINT,
        exclude_a: isize,
        exclude_b: isize,
        found: Option<(isize, RECT)>,
    }

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut SearchCtx);
        let raw = hwnd.0 as isize;
        if raw == ctx.exclude_a || raw == ctx.exclude_b {
            return BOOL(1);
        }
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return BOOL(1);
        }
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if (ex & WS_EX_TOOLWINDOW.0) != 0 {
            return BOOL(1);
        }
        let mut rc = RECT::default();
        if GetWindowRect(hwnd, &mut rc).is_ok() {
            let w = rc.right - rc.left;
            let h = rc.bottom - rc.top;
            if w >= 64
                && h >= 64
                && ctx.pt.x >= rc.left
                && ctx.pt.x <= rc.right
                && ctx.pt.y >= rc.top
                && ctx.pt.y <= rc.bottom
            {
                ctx.found = Some((raw, rc));
                return BOOL(0);
            }
        }
        BOOL(1)
    }

    let mut ctx = SearchCtx {
        pt,
        exclude_a,
        exclude_b,
        found: None,
    };
    unsafe {
        let _ = EnumWindows(Some(enum_cb), LPARAM(&mut ctx as *mut _ as isize));
    }
    ctx.found
}

impl PickerState {
    fn render(&self) {
        if self.surface.begin_draw().is_err() {
            return;
        }
        let s = self.surface.dpi_scale;
        let lw = self.surface.width as f32 / s;
        let lh = self.surface.height as f32 / s;

        let bg_alpha = match self.mode {
            PickerMode::Region => 0.35,
            PickerMode::Window { .. } => 0.18,
        };
        if let Ok(dim_b) = self.surface.brush(color_rgba(12, 14, 18, bg_alpha)) {
            self.surface.fill_rounded_rect(
                D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: lw,
                    bottom: lh,
                },
                0.0,
                &dim_b,
            );
        }

        let sel_rect = match self.mode {
            PickerMode::Region if self.dragging => {
                let l = self.start_pt.0.min(self.curr_pt.0);
                let t = self.start_pt.1.min(self.curr_pt.1);
                let r = self.start_pt.0.max(self.curr_pt.0);
                let b = self.start_pt.1.max(self.curr_pt.1);
                Some(D2D_RECT_F {
                    left: l,
                    top: t,
                    right: r,
                    bottom: b,
                })
            }
            PickerMode::Window { .. } => self.hover_win.map(|(_, rc)| D2D_RECT_F {
                left: rc.left as f32 / s,
                top: rc.top as f32 / s,
                right: rc.right as f32 / s,
                bottom: rc.bottom as f32 / s,
            }),
            _ => None,
        };

        if let Some(rc) = sel_rect {
            if let (Ok(fill_b), Ok(border_b)) = (
                self.surface.brush(color_rgba(59, 130, 246, 0.14)),
                self.surface.brush(color_rgb(59, 130, 246)),
            ) {
                self.surface.fill_rounded_rect(rc, 2.0, &fill_b);
                self.surface.draw_rounded_rect(rc, 2.0, 2.0, &border_b);
            }
            let pw = ((rc.right - rc.left) * s).round() as i32;
            let ph = ((rc.bottom - rc.top) * s).round() as i32;
            if pw >= 32 && ph >= 24 {
                let badge = D2D_RECT_F {
                    left: rc.left + 6.0,
                    top: (rc.top - 28.0).max(8.0),
                    right: rc.left + 114.0,
                    bottom: (rc.top - 4.0).max(32.0),
                };
                if let (Ok(bg), Ok(fg), Ok(fmt)) = (
                    self.surface.brush(color_rgba(24, 24, 27, 0.88)),
                    self.surface.brush(color_rgb(255, 255, 255)),
                    self.surface.text_format(
                        "Segoe UI",
                        11.5,
                        DWRITE_FONT_WEIGHT_SEMI_BOLD,
                        DWRITE_TEXT_ALIGNMENT_CENTER,
                        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                    ),
                ) {
                    self.surface.fill_rounded_rect(badge, 6.0, &bg);
                    self.surface
                        .draw_text(&format!("{} × {}", pw, ph), &fmt, badge, &fg);
                }
            }
        } else {
            let hint = match self.mode {
                PickerMode::Region => "Kéo chuột để chọn vùng quay (ESC để hủy)",
                PickerMode::Window { .. } => "Click vào cửa sổ cần quay (ESC để hủy)",
            };
            let pill = D2D_RECT_F {
                left: lw * 0.5 - 170.0,
                top: 24.0,
                right: lw * 0.5 + 170.0,
                bottom: 58.0,
            };
            if let (Ok(bg), Ok(fg), Ok(fmt)) = (
                self.surface.brush(color_rgba(24, 24, 27, 0.88)),
                self.surface.brush(color_rgb(255, 255, 255)),
                self.surface.text_format(
                    "Segoe UI",
                    13.0,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    DWRITE_TEXT_ALIGNMENT_CENTER,
                    DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                ),
            ) {
                self.surface.fill_rounded_rect(pill, 10.0, &bg);
                self.surface.draw_text(hint, &fmt, pill, &fg);
            }
        }

        self.surface.end_draw();
        self.surface.present(self.overlay_hwnd, 0, 0);
    }
}

fn run_picker(mode: PickerMode) -> (Option<(i32, i32, u32, u32)>, Option<(isize, i32, i32, u32, u32)>) {
    unsafe {
        let class_name = to_wide_null("MiRecorderRegionPickerWnd");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(picker_wnd_proc),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let (sw, sh) = get_primary_screen_size();
        let dpi_scale = get_system_dpi_scale().max(1.0);
        let Ok(surface) =
            D2dLayeredSurface::new_scaled(sw as f32 / dpi_scale, sh as f32 / dpi_scale, dpi_scale)
        else {
            return (None, None);
        };

        let title = to_wide_null("mirecord Picker");
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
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
            None,
        )
        .unwrap_or_default();

        if hwnd.0.is_null() {
            return (None, None);
        }

        let mut st = Box::new(PickerState {
            mode,
            surface,
            overlay_hwnd: hwnd,
            dragging: false,
            start_pt: (0.0, 0.0),
            curr_pt: (0.0, 0.0),
            hover_win: None,
            result_region: None,
            result_window: None,
            done: false,
        });

        let ptr = &mut *st as *mut PickerState;
        PICKER_PTR.with(|c| c.set(ptr));

        st.render();
        let _ = ShowWindow(hwnd, SW_SHOW);

        let mut msg = MSG::default();
        while !st.done && GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        PICKER_PTR.with(|c| c.set(std::ptr::null_mut()));
        let _ = DestroyWindow(hwnd);
        (st.result_region, st.result_window)
    }
}

pub fn pick_screen_region() -> Option<(i32, i32, u32, u32)> {
    run_picker(PickerMode::Region).0
}

#[allow(dead_code)]
pub fn pick_target_window(exclude_hwnd: HWND) -> Option<(isize, i32, i32, u32, u32)> {
    run_picker(PickerMode::Window {
        exclude_hwnd: exclude_hwnd.0 as isize,
    })
    .1
}

#[derive(Clone, Debug)]
pub struct OpenWindowInfo {
    pub hwnd_raw: isize,
    pub title: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Liệt kê các cửa sổ đang mở có tiêu đề để người dùng chọn trong Context Menu.
pub fn list_open_windows(exclude_hwnd: HWND) -> Vec<OpenWindowInfo> {
    struct ListCtx {
        exclude: isize,
        items: Vec<OpenWindowInfo>,
    }

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut ListCtx);
        let raw = hwnd.0 as isize;
        if raw == ctx.exclude || ctx.items.len() >= 10 {
            return BOOL(1);
        }
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return BOOL(1);
        }
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if (ex & WS_EX_TOOLWINDOW.0) != 0 {
            return BOOL(1);
        }
        let mut buf = [0u16; 128];
        let len = GetWindowTextW(hwnd, &mut buf);
        if len <= 0 {
            return BOOL(1);
        }
        let title = String::from_utf16_lossy(&buf[..len as usize]).trim().to_string();
        if title.is_empty() || title.eq_ignore_ascii_case("Program Manager") {
            return BOOL(1);
        }
        let mut rc = RECT::default();
        if GetWindowRect(hwnd, &mut rc).is_ok() {
            let w = ((rc.right - rc.left) & !1).max(0) as u32;
            let h = ((rc.bottom - rc.top) & !1).max(0) as u32;
            if w >= 64 && h >= 64 {
                ctx.items.push(OpenWindowInfo {
                    hwnd_raw: raw,
                    title,
                    x: rc.left,
                    y: rc.top,
                    width: w,
                    height: h,
                });
            }
        }
        BOOL(1)
    }

    let mut ctx = ListCtx {
        exclude: exclude_hwnd.0 as isize,
        items: Vec::new(),
    };
    unsafe {
        let _ = EnumWindows(Some(enum_cb), LPARAM(&mut ctx as *mut _ as isize));
    }
    ctx.items
}

/// Khung tô xanh dương (click-through) đánh dấu vùng hoặc cửa sổ đang được chọn để quay.
pub struct SelectionFrameOverlay {
    hwnd: HWND,
    surface: Option<D2dLayeredSurface>,
}

unsafe extern "system" fn selection_frame_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

impl SelectionFrameOverlay {
    pub fn new() -> Self {
        unsafe {
            let class_name = to_wide_null("MiRecorderSelectionFrameWnd");
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(selection_frame_wnd_proc),
                lpszClassName: PCWSTR(class_name.as_ptr()),
                ..Default::default()
            };
            RegisterClassExW(&wc);

            let title = to_wide_null("mirecord Selection");
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE
                    | WS_EX_TRANSPARENT,
                PCWSTR(class_name.as_ptr()),
                PCWSTR(title.as_ptr()),
                WS_POPUP,
                0,
                0,
                100,
                100,
                None,
                None,
                None,
                None,
            )
            .unwrap_or_default();

            Self {
                hwnd,
                surface: None,
            }
        }
    }

    pub fn show_rect(&mut self, x: i32, y: i32, width: u32, height: u32) {
        if self.hwnd.0.is_null() || width < 16 || height < 16 {
            return;
        }
        let s = get_system_dpi_scale().max(1.0);
        let lw = width as f32 / s;
        let lh = height as f32 / s;
        let need_new = self
            .surface
            .as_ref()
            .is_none_or(|sf| sf.width != width as i32 || sf.height != height as i32);
        if need_new {
            self.surface = D2dLayeredSurface::new_scaled(lw, lh, s).ok();
        }
        let Some(surf) = self.surface.as_ref() else {
            return;
        };
        if surf.begin_draw().is_ok() {
            let rc = D2D_RECT_F {
                left: 1.5,
                top: 1.5,
                right: lw - 1.5,
                bottom: lh - 1.5,
            };
            if let (Ok(fill_b), Ok(border_b)) = (
                surf.brush(color_rgba(59, 130, 246, 0.12)),
                surf.brush(color_rgb(59, 130, 246)),
            ) {
                surf.fill_rounded_rect(rc, 2.0, &fill_b);
                surf.draw_rounded_rect(rc, 2.0, 3.0, &border_b);
            }
            surf.end_draw();
        }
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                x,
                y,
                surf.width,
                surf.height,
                SWP_NOACTIVATE,
            );
            surf.present(self.hwnd, x, y);
            let _ = ShowWindow(self.hwnd, SW_SHOWNA);
        }
    }

    pub fn hide(&self) {
        if !self.hwnd.0.is_null() {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
    }
}

impl Drop for SelectionFrameOverlay {
    fn drop(&mut self) {
        if !self.hwnd.0.is_null() {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

fn unpack_xy(lparam: LPARAM) -> (i32, i32) {
    let x = (lparam.0 & 0xFFFF) as i16 as i32;
    let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
    (x, y)
}

unsafe extern "system" fn picker_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_SETCURSOR => {
            if let Ok(cur) = LoadCursorW(None, IDC_CROSS) {
                SetCursor(cur);
            }
            LRESULT(1)
        }
        WM_LBUTTONDOWN => {
            PICKER_PTR.with(|c| {
                let ptr = c.get();
                if ptr.is_null() {
                    return;
                }
                let st = &mut *ptr;
                match st.mode {
                    PickerMode::Region => {
                        let (x, y) = unpack_xy(lparam);
                        let s = st.surface.dpi_scale;
                        st.dragging = true;
                        st.start_pt = (x as f32 / s, y as f32 / s);
                        st.curr_pt = st.start_pt;
                        SetCapture(hwnd);
                        st.render();
                    }
                    PickerMode::Window { exclude_hwnd } => {
                        let mut pt = POINT::default();
                        let _ = GetCursorPos(&mut pt);
                        if let Some((wh, rc)) = find_window_at(pt, hwnd.0 as isize, exclude_hwnd) {
                            let w = ((rc.right - rc.left) & !1).max(64) as u32;
                            let h = ((rc.bottom - rc.top) & !1).max(64) as u32;
                            st.result_window = Some((wh, rc.left, rc.top, w, h));
                        }
                        st.done = true;
                        PostQuitMessage(0);
                    }
                }
            });
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            PICKER_PTR.with(|c| {
                let ptr = c.get();
                if ptr.is_null() {
                    return;
                }
                let st = &mut *ptr;
                match st.mode {
                    PickerMode::Region if st.dragging => {
                        let (x, y) = unpack_xy(lparam);
                        let s = st.surface.dpi_scale;
                        st.curr_pt = (x as f32 / s, y as f32 / s);
                        st.render();
                    }
                    PickerMode::Window { exclude_hwnd } => {
                        let mut pt = POINT::default();
                        let _ = GetCursorPos(&mut pt);
                        let new_hw = find_window_at(pt, hwnd.0 as isize, exclude_hwnd);
                        if new_hw.map(|v| v.0) != st.hover_win.map(|v| v.0) {
                            st.hover_win = new_hw;
                            st.render();
                        }
                    }
                    _ => {}
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            PICKER_PTR.with(|c| {
                let ptr = c.get();
                if ptr.is_null() {
                    return;
                }
                let st = &mut *ptr;
                if matches!(st.mode, PickerMode::Region) && st.dragging {
                    st.dragging = false;
                    let _ = ReleaseCapture();
                    let s = st.surface.dpi_scale;
                    let x = (st.start_pt.0.min(st.curr_pt.0) * s).round() as i32;
                    let y = (st.start_pt.1.min(st.curr_pt.1) * s).round() as i32;
                    let w = (((st.start_pt.0 - st.curr_pt.0).abs() * s).round() as i32 & !1).max(0);
                    let h = (((st.start_pt.1 - st.curr_pt.1).abs() * s).round() as i32 & !1).max(0);
                    if w >= 64 && h >= 64 {
                        st.result_region = Some((x, y, w as u32, h as u32));
                    }
                    st.done = true;
                    PostQuitMessage(0);
                }
            });
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            PICKER_PTR.with(|c| {
                let ptr = c.get();
                if !ptr.is_null() {
                    (*ptr).done = true;
                    PostQuitMessage(0);
                }
            });
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if wparam.0 as u16 == VK_ESCAPE.0 {
                PICKER_PTR.with(|c| {
                    let ptr = c.get();
                    if !ptr.is_null() {
                        (*ptr).done = true;
                        PostQuitMessage(0);
                    }
                });
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
