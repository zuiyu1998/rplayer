//! 音频主时钟：`base + played_frames / device_rate`。

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::Duration;

#[derive(Debug)]
pub struct MasterClock {
    base_us: AtomicU64,
    played_frames: AtomicU64,
    rate: AtomicU32,
    paused: AtomicBool,
}

impl MasterClock {
    pub fn new(rate: u32) -> Self {
        Self {
            base_us: AtomicU64::new(0),
            played_frames: AtomicU64::new(0),
            rate: AtomicU32::new(rate.max(1)),
            paused: AtomicBool::new(true),
        }
    }

    pub fn set_rate(&self, rate: u32) {
        self.rate.store(rate.max(1), Ordering::Relaxed);
    }

    pub fn rate(&self) -> u32 {
        self.rate.load(Ordering::Relaxed)
    }

    pub fn now(&self) -> Duration {
        let base = self.base_us.load(Ordering::Relaxed);
        let played = self.played_frames.load(Ordering::Relaxed);
        let rate = self.rate.load(Ordering::Relaxed) as u64;
        let played_us = played * 1_000_000 / rate.max(1);
        Duration::from_micros(base.saturating_add(played_us))
    }

    /// 以某个媒体时间重新锚定时钟（打开文件、seek 时使用）。
    pub fn anchor(&self, media_time: Duration) {
        let micros = media_time.as_micros().min(u64::MAX as u128) as u64;
        self.base_us.store(micros, Ordering::Relaxed);
        self.played_frames.store(0, Ordering::Relaxed);
    }

    pub fn add_played(&self, frames: u64) {
        self.played_frames.fetch_add(frames, Ordering::Relaxed);
    }

    /// 无音轨时用真实时间推进时钟。
    pub fn advance_wall(&self, delta: Duration) {
        let frames = (delta.as_secs_f64() * self.rate() as f64) as u64;
        self.played_frames.fetch_add(frames, Ordering::Relaxed);
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Release);
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Acquire)
    }
}
