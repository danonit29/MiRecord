use chrono::Local;
use std::fs;
use std::path::PathBuf;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{FOLDERID_Videos, KF_FLAG_DEFAULT, SHGetKnownFolderPath};

/// Lấy đường dẫn thư mục Videos\MiRecorder và tự động tạo nếu chưa tồn tại.
pub fn get_output_dir() -> Result<PathBuf, String> {
    let base_videos = get_windows_videos_dir().unwrap_or_else(|| {
        if let Ok(profile) = std::env::var("USERPROFILE") {
            PathBuf::from(profile).join("Videos")
        } else {
            PathBuf::from(".").join("Videos")
        }
    });

    let target_dir = base_videos.join("MiRecorder");
    fs::create_dir_all(&target_dir)
        .map_err(|e| format!("Không thể tạo thư mục lưu video {:?}: {}", target_dir, e))?;
    Ok(target_dir)
}

/// Tạo đường dẫn file MP4 mới theo thời gian thực: MiRecorder_YYYY-MM-DD_HH-MM-SS.mp4
pub fn generate_output_file_path() -> Result<PathBuf, String> {
    let dir = get_output_dir()?;
    let timestamp = Local::now().format("%Y-%m-%d_%H-%M-%S");
    let filename = format!("MiRecorder_{}.mp4", timestamp);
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
