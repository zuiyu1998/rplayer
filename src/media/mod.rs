//! 媒体层：FFmpeg 封装与公共类型。该层不依赖 Bevy，可单独测试。

pub mod audio;
pub mod demuxer;
pub mod timebase;
pub mod video;

pub use audio::AudioDecoder;
pub use demuxer::{Demuxer, Track};
pub use video::{DecodedFrame, VideoDecoder};

use std::path::PathBuf;
use std::time::Duration;

/// 播放所需的媒体信息（用于 `--info` 与界面显示）。
#[derive(Debug, Clone)]
pub struct MediaInfo {
    pub path: PathBuf,
    pub format: String,
    pub duration: Option<Duration>,
    pub bitrate: Option<u64>,
    pub video: VideoInfo,
    pub audio: Option<AudioInfo>,
}

#[derive(Debug, Clone, Default)]
pub struct VideoInfo {
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pub fps: Option<f64>,
}

#[derive(Debug, Clone, Default)]
pub struct AudioInfo {
    pub codec: String,
    pub sample_rate: u32,
    pub channels: u16,
}

/// 媒体层错误：只保留可读文本，FFmpeg 原始错误码写入日志。
#[derive(Debug, thiserror::Error)]
pub enum MediaError {
    #[error("无法打开文件：{0}")]
    Open(String),
    #[error("没有视频轨：{0}")]
    NoVideo(String),
    #[error("不支持的编解码器：{0}")]
    UnsupportedCodec(String),
    #[error("解码失败：{0}")]
    Decode(String),
    #[error("跳转失败：{0}")]
    Seek(String),
    #[error("音频设备不可用：{0}")]
    Audio(String),
    #[error("内部错误：{0}")]
    Internal(String),
}

impl MediaError {
    pub fn open(error: impl std::fmt::Display) -> Self {
        Self::Open(error.to_string())
    }
    pub fn decode(error: impl std::fmt::Display) -> Self {
        Self::Decode(error.to_string())
    }
}
