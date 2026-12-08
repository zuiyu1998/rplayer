//! 解复用：打开文件、读取 packet、seek。

use std::path::Path;
use std::time::Duration;

use ffmpeg_next::format::context::Input;
use ffmpeg_next::{Rational, codec};

use super::timebase;
use super::{AudioInfo, MediaError, MediaInfo, VideoInfo};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Track {
    Video,
    Audio,
}

/// 一个待解码的 packet，附带其所属轨道。
pub struct DemuxPacket {
    pub track: Track,
    pub packet: ffmpeg_next::Packet,
}

pub struct Demuxer {
    input: Input,
    info: MediaInfo,
    video_index: usize,
    audio_index: Option<usize>,
    video_time_base: Rational,
    audio_time_base: Option<Rational>,
}

impl Demuxer {
    pub fn open(path: &Path) -> Result<(Self, MediaInfo), MediaError> {
        let input = ffmpeg_next::format::input(&path).map_err(MediaError::open)?;

        let video_stream = input
            .streams()
            .best(ffmpeg_next::media::Type::Video)
            .ok_or_else(|| MediaError::NoVideo(path.display().to_string()))?;
        let video_index = video_stream.index();
        let video_time_base = video_stream.time_base();
        let video_params = video_stream.parameters();
        let video_id = video_params.id();
        let video_codec = codec_name(video_id);
        let (video_width, video_height) =
            super::video::probe_dimensions(&video_params).unwrap_or((0, 0));
        let fps = timebase::rational_to_f64(video_stream.avg_frame_rate())
            .or_else(|| timebase::rational_to_f64(video_stream.rate()));

        let audio_stream = input.streams().best(ffmpeg_next::media::Type::Audio);
        let audio_index = audio_stream.as_ref().map(|s| s.index());
        let audio_time_base = audio_stream.as_ref().map(|s| s.time_base());
        let audio_codec = audio_stream
            .as_ref()
            .map(|s| codec_name(s.parameters().id()));
        let audio_format = audio_stream
            .as_ref()
            .and_then(|s| super::audio::probe_format(&s.parameters()).ok());

        let mut bitrate: i64 = 0;
        for stream in input.streams() {
            bitrate += stream.parameters().bit_rate();
        }

        let duration = {
            let from_format = timebase::micros_to_duration(input.duration());
            if !from_format.is_zero() {
                Some(from_format)
            } else {
                let from_stream =
                    timebase::pts_to_duration(video_stream.duration(), video_time_base);
                if from_stream.is_zero() {
                    None
                } else {
                    Some(from_stream)
                }
            }
        };

        let info = MediaInfo {
            path: path.to_path_buf(),
            format: input.format().name().to_owned(),
            duration,
            bitrate: if bitrate > 0 {
                Some(bitrate as u64)
            } else {
                None
            },
            video: VideoInfo {
                codec: video_codec,
                width: video_width,
                height: video_height,
                fps,
            },
            audio: audio_index.map(|_| AudioInfo {
                codec: audio_codec.unwrap_or_default(),
                sample_rate: audio_format.map(|(rate, _)| rate).unwrap_or(0),
                channels: audio_format.map(|(_, channels)| channels).unwrap_or(0),
            }),
        };

        Ok((
            Self {
                input,
                info: info.clone(),
                video_index,
                audio_index,
                video_time_base,
                audio_time_base,
            },
            info,
        ))
    }

    pub fn info(&self) -> &MediaInfo {
        &self.info
    }

    pub fn video_index(&self) -> usize {
        self.video_index
    }

    pub fn audio_index(&self) -> Option<usize> {
        self.audio_index
    }

    pub fn video_time_base(&self) -> Rational {
        self.video_time_base
    }

    pub fn audio_time_base(&self) -> Option<Rational> {
        self.audio_time_base
    }

    pub fn video_parameters(&self) -> Result<codec::Parameters, MediaError> {
        self.input
            .stream(self.video_index)
            .map(|stream| stream.parameters())
            .ok_or_else(|| MediaError::Internal("视频流索引失效".into()))
    }

    pub fn audio_parameters(&self) -> Result<codec::Parameters, MediaError> {
        self.audio_index
            .and_then(|index| self.input.stream(index))
            .map(|stream| stream.parameters())
            .ok_or_else(|| MediaError::Internal("音频流索引失效".into()))
    }

    /// 读取下一个视频/音频 packet；返回 `None` 表示文件结束。
    pub fn next_packet(&mut self) -> Result<Option<DemuxPacket>, MediaError> {
        let mut packets = self.input.packets();
        while let Some((stream, packet)) = packets.next() {
            let index = stream.index();
            if index == self.video_index {
                return Ok(Some(DemuxPacket {
                    track: Track::Video,
                    packet,
                }));
            }
            if Some(index) == self.audio_index {
                return Ok(Some(DemuxPacket {
                    track: Track::Audio,
                    packet,
                }));
            }
        }
        Ok(None)
    }

    /// 跳到目标时间（尽量落到目标之前的关键帧）。
    pub fn seek(&mut self, target: Duration) -> Result<(), MediaError> {
        let target_us = target.as_micros().min(i64::MAX as u128) as i64;
        self.input
            .seek(target_us, ..target_us)
            .map_err(|error| MediaError::Seek(error.to_string()))
    }
}

fn codec_name(id: codec::Id) -> String {
    match ffmpeg_next::decoder::find(id) {
        Some(codec) => codec.name().to_owned(),
        None => format!("{id:?}"),
    }
}
