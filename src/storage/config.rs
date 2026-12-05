use std::fs;
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EncodingEngine {
    Auto,
    Gpu,
    Cpu,
}

impl EncodingEngine {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Gpu => "gpu",
            Self::Cpu => "cpu",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "gpu" => Self::Gpu,
            "cpu" => Self::Cpu,
            _ => Self::Auto,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto (Recommended)",
            Self::Gpu => "GPU (Hardware)",
            Self::Cpu => "CPU (Software)",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum VideoCodec {
    H264,
    Hevc,
    Av1,
}

impl VideoCodec {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::H264 => "h264",
            Self::Hevc => "hevc",
            Self::Av1 => "av1",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "hevc" | "h265" => Self::Hevc,
            "av1" => Self::Av1,
            _ => Self::H264,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::H264 => "H.264 / AVC",
            Self::Hevc => "HEVC / H.265",
            Self::Av1 => "AV1",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RecordingMode {
    FullScreen,
    Window,
    Region,
}

impl RecordingMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::FullScreen => "fullscreen",
            Self::Window => "window",
            Self::Region => "region",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "window" => Self::Window,
            "region" => Self::Region,
            _ => Self::FullScreen,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum QualityPreset {
    Auto,
    Compact,
    Balanced,
    Ultra,
}

impl QualityPreset {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Compact => "compact",
            Self::Balanced => "balanced",
            Self::Ultra => "ultra",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "compact" => Self::Compact,
            "balanced" => Self::Balanced,
            "ultra" => Self::Ultra,
            _ => Self::Auto,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto (Adaptive)",
            Self::Compact => "Compact (Light file)",
            Self::Balanced => "Balanced",
            Self::Ultra => "Ultra (High bitrate)",
        }
    }

    pub fn vbr_quality(self) -> u32 {
        match self {
            Self::Auto => 76,
            Self::Compact => 65,
            Self::Balanced => 78,
            Self::Ultra => 90,
        }
    }
}

#[derive(Clone, Debug)]
pub struct AppConfig {
    pub encoding_engine: EncodingEngine,
    pub video_codec: VideoCodec,
    pub video_fps: u32,
    pub quality_preset: QualityPreset,
    pub always_on_top: bool,
    pub recording_mode: RecordingMode,
    pub recent_recordings: Vec<PathBuf>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            encoding_engine: EncodingEngine::Auto,
            video_codec: VideoCodec::H264,
            video_fps: 60,
            quality_preset: QualityPreset::Auto,
            always_on_top: true,
            recording_mode: RecordingMode::FullScreen,
            recent_recordings: Vec::new(),
        }
    }
}

fn config_file_path() -> PathBuf {
    let base = std::env::var("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir());
    base.join("mirecord").join("config.ini")
}

impl AppConfig {
    /// Tải cấu hình từ %LOCALAPPDATA%\mirecord\config.ini (fallback về Default nếu chưa có).
    pub fn load() -> Self {
        let path = config_file_path();
        let Ok(content) = fs::read_to_string(&path) else {
            return Self::default();
        };

        let mut cfg = Self::default();
        for line in content.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let key = k.trim();
            let val = v.trim();
            match key {
                "encoding_engine" => cfg.encoding_engine = EncodingEngine::from_str(val),
                "video_codec" => cfg.video_codec = VideoCodec::from_str(val),
                "video_fps" => {
                    if let Ok(fps) = val.parse::<u32>() {
                        if fps == 30 || fps == 60 {
                            cfg.video_fps = fps;
                        }
                    }
                }
                "always_on_top" => cfg.always_on_top = val == "true" || val == "1",
                "quality_preset" => cfg.quality_preset = QualityPreset::from_str(val),
                "recording_mode" => cfg.recording_mode = RecordingMode::from_str(val),
                "recent" => {
                    if !val.is_empty() {
                        let p = PathBuf::from(val);
                        if p.exists() && cfg.recent_recordings.len() < 10 {
                            cfg.recent_recordings.push(p);
                        }
                    }
                }
                _ => {}
            }
        }
        cfg
    }

    /// Lưu cấu hình an toàn theo cơ chế atomic write (.tmp -> rename).
    pub fn save(&self) {
        let path = config_file_path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }

        let mut out = String::with_capacity(512);
        out.push_str("# MiRecord Configuration\n");
        out.push_str(&format!("encoding_engine={}\n", self.encoding_engine.as_str()));
        out.push_str(&format!("video_codec={}\n", self.video_codec.as_str()));
        out.push_str(&format!("video_fps={}\n", self.video_fps));
        out.push_str(&format!("quality_preset={}\n", self.quality_preset.as_str()));
        out.push_str(&format!("always_on_top={}\n", self.always_on_top));
        out.push_str(&format!("recording_mode={}\n", self.recording_mode.as_str()));
        for p in self.recent_recordings.iter().take(10) {
            out.push_str(&format!("recent={}\n", p.display()));
        }

        let tmp = path.with_extension("ini.tmp");
        if fs::write(&tmp, out).is_ok() {
            let _ = fs::rename(&tmp, &path);
        }
    }

    pub fn push_recent(&mut self, path: PathBuf) {
        self.recent_recordings.retain(|p| p != &path);
        self.recent_recordings.insert(0, path);
        self.recent_recordings.truncate(10);
        self.save();
    }
}
