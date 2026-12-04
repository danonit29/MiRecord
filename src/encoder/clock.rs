use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

struct ClockInner {
    started_at: Instant,
    paused_at: Option<Instant>,
    total_paused: Duration,
}

/// Đồng hồ chuẩn (Master Clock) đồng bộ Video & Audio, hỗ trợ bù trừ thời gian khi Pause/Resume.
pub struct MasterClock {
    paused: AtomicBool,
    inner: Mutex<ClockInner>,
}

impl MasterClock {
    pub fn new() -> Self {
        Self {
            paused: AtomicBool::new(false),
            inner: Mutex::new(ClockInner {
                started_at: Instant::now(),
                paused_at: None,
                total_paused: Duration::ZERO,
            }),
        }
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Acquire)
    }

    pub fn pause(&self) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if guard.paused_at.is_none() {
            guard.paused_at = Some(Instant::now());
            self.paused.store(true, Ordering::Release);
        }
    }

    pub fn resume(&self) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(p) = guard.paused_at.take() {
            guard.total_paused += p.elapsed();
        }
        self.paused.store(false, Ordering::Release);
    }

    /// Thời gian thực đã quay (không tính thời gian Pause).
    pub fn active_duration(&self) -> Duration {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let now = guard.paused_at.unwrap_or_else(Instant::now);
        now.saturating_duration_since(guard.started_at)
            .saturating_sub(guard.total_paused)
    }

    /// Trả về PTS theo đơn vị 100-nanosecond (chuẩn Media Foundation).
    /// Trả `None` khi đang ở trạng thái Pause.
    pub fn pts_100ns(&self) -> Option<i64> {
        if self.is_paused() {
            return None;
        }
        let d = self.active_duration();
        let ns = d.as_nanos();
        Some((ns / 100) as i64)
    }

    pub fn elapsed_seconds(&self) -> u64 {
        self.active_duration().as_secs()
    }
}
