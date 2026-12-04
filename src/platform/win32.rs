use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use windows::core::PCWSTR;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetSystemMetrics, SetWindowDisplayAffinity, ShowWindow, SM_CXSCREEN, SM_CYSCREEN,
    SW_MINIMIZE, WDA_EXCLUDEFROMCAPTURE,
};

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// Tìm HWND theo tiêu đề cửa sổ và gắn WDA_EXCLUDEFROMCAPTURE để thanh Toolbar tàng hình trong video quay.
pub fn exclude_window_from_capture_by_title(title: &str) -> bool {
    let wide = to_wide_null(title);
    unsafe {
        let Ok(hwnd) = FindWindowW(None, PCWSTR(wide.as_ptr())) else {
            return false;
        };
        if hwnd.0.is_null() {
            return false;
        }
        SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE).is_ok()
    }
}

/// Thu nhỏ cửa sổ theo tiêu đề (dùng cho nút `-` trên toolbar không viền).
pub fn minimize_window_by_title(title: &str) {
    let wide = to_wide_null(title);
    unsafe {
        if let Ok(hwnd) = FindWindowW(None, PCWSTR(wide.as_ptr())) {
            if !hwnd.0.is_null() {
                let _ = ShowWindow(hwnd, SW_MINIMIZE);
            }
        }
    }
}

/// Lấy độ phân giải màn hình chính (đảm bảo số chẵn cho H.264 encoder).
pub fn get_primary_screen_size() -> (u32, u32) {
    unsafe {
        let w = GetSystemMetrics(SM_CXSCREEN).max(2) as u32;
        let h = GetSystemMetrics(SM_CYSCREEN).max(2) as u32;
        (w & !1, h & !1)
    }
}

/// Đảm bảo HWND hợp lệ (dùng để kiểm tra nhanh).
#[allow(dead_code)]
pub fn is_valid_hwnd(hwnd: HWND) -> bool {
    !hwnd.0.is_null()
}
