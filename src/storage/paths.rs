use chrono::Local;
use std::ffi::OsStr;
use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use windows::core::PCWSTR;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{FOLDERID_Videos, KF_FLAG_DEFAULT, SHGetKnownFolderPath, ShellExecuteW};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/// Lấy đường dẫn thư mục Videos\MiRecorder và tự động tạo nếu chưa tồn tại.
pub fn get_output_dir() -> Result<PathBuf, String> {
    let base_videos = get_windows_videos_dir().unwrap_or_else(|| {
        if let Ok(profile) = std::env::var("USERPROFILE") {
            PathBuf::from(profile).join("Videos")
        } else {
            PathBuf::from(".").join("Videos")
        }
    });

    let target_dir = base_videos.join("MiRecord");
    fs::create_dir_all(&target_dir)
        .map_err(|e| format!("Failed to create output folder {:?}: {}", target_dir, e))?;
    Ok(target_dir)
}

/// Tạo đường dẫn file MP4 mới theo thời gian thực: MiRecorder_YYYY-MM-DD_HH-MM-SS.mp4
pub fn generate_output_file_path() -> Result<PathBuf, String> {
    let dir = get_output_dir()?;
    let timestamp = Local::now().format("%Y-%m-%d_%H-%M-%S");
    let filename = format!("MiRecord_{}.mp4", timestamp);
    Ok(dir.join(filename))
}

fn get_windows_videos_dir() -> Option<PathBuf> {
    unsafe {
        let raw = SHGetKnownFolderPath(&FOLDERID_Videos, KF_FLAG_DEFAULT, None).ok()?;
        let path_str = raw.to_string().ok();
        CoTaskMemFree(Some(raw.0 as *const _));
        path_str.map(PathBuf::from)
    }
}

fn to_wide_null_os(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

/// Mở thư mục hoặc tệp bằng Windows Explorer / ứng dụng mặc định.
pub fn open_path_in_shell(path: &Path) {
    let verb = to_wide_null_os(OsStr::new("open"));
    let target = to_wide_null_os(path.as_os_str());
    unsafe {
        let _ = ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(target.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

/// Mở thư mục lưu video (Videos\mirecord).
pub fn open_output_folder() {
    if let Ok(dir) = get_output_dir() {
        open_path_in_shell(&dir);
    }
}
