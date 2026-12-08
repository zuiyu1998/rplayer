//! 音频解码 + `swresample` 转设备格式（F32 / 立体声 / 设备采样率）。

use std::time::Duration;

use ffmpeg_next::{ChannelLayout, Rational, codec, format, frame, software::resampling};

use super::MediaError;
use super::timebase;

/// 一段已重采样的交错立体声 PCM。
pub struct AudioChunk {
    pub pts: Duration,
    pub generation: u64,
    pub samples: Vec<f32>,
}

pub struct AudioDecoder {
    decoder: ffmpeg_next::decoder::Audio,
    time_base: Rational,
    out_rate: u32,
    resampler: Option<resampling::Context>,
    src_format: Option<format::Sample>,
    src_layout: ChannelLayout,
    src_rate: u32,
    input_rate: u32,
    input_channels: u16,
    generation: u64,
    last_pts: Duration,
}

impl AudioDecoder {
    pub fn new(
        parameters: codec::Parameters,
        time_base: Rational,
        out_rate: u32,
    ) -> Result<Self, MediaError> {
        let context =
            codec::context::Context::from_parameters(parameters).map_err(MediaError::decode)?;
        let decoder = context.decoder().audio().map_err(MediaError::decode)?;
        let input_rate = decoder.rate();
        let input_channels = decoder.channels();
        Ok(Self {
            decoder,
            time_base,
            out_rate,
            resampler: None,
            src_format: None,
            src_layout: ChannelLayout::STEREO,
            src_rate: 0,
            input_rate,
            input_channels,
            generation: 0,
            last_pts: Duration::ZERO,
        })
    }

    pub fn input_rate(&self) -> u32 {
        self.input_rate
    }

    pub fn input_channels(&self) -> u16 {
        self.input_channels
    }

    pub fn set_generation(&mut self, generation: u64) {
        self.generation = generation;
    }

    pub fn flush(&mut self) {
        self.decoder.flush();
        self.resampler = None;
        self.last_pts = Duration::ZERO;
    }

    pub fn decode(&mut self, packet: &ffmpeg_next::Packet) -> Result<Vec<AudioChunk>, MediaError> {
        if let Err(error) = self.decoder.send_packet(packet) {
            if !is_again(&error) {
                return Err(MediaError::decode(error));
            }
        }
        self.drain()
    }

    pub fn finish(&mut self) -> Result<Vec<AudioChunk>, MediaError> {
        let _ = self.decoder.send_eof();
        let mut chunks = self.drain()?;
        if let Some(mut resampler) = self.resampler.take() {
            let mut out = frame::Audio::new(
                format::Sample::F32(format::sample::Type::Packed),
                4096,
                ChannelLayout::STEREO,
            );
            if let Ok(Some(_)) = resampler.flush(&mut out) {
                chunks.push(self.chunk_from(&out));
            }
        }
        Ok(chunks)
    }

    fn drain(&mut self) -> Result<Vec<AudioChunk>, MediaError> {
        let mut chunks = Vec::new();
        loop {
            let mut frame = frame::Audio::empty();
            match self.decoder.receive_frame(&mut frame) {
                Ok(()) => chunks.push(self.convert(frame)?),
                Err(error) if is_again(&error) || matches!(error, ffmpeg_next::Error::Eof) => break,
                Err(error) => return Err(MediaError::decode(error)),
            }
        }
        Ok(chunks)
    }

    fn convert(&mut self, frame: frame::Audio) -> Result<AudioChunk, MediaError> {
        let src_format = frame.format();
        let src_layout = if frame.channel_layout().is_empty() {
            if frame.channels() <= 1 {
                ChannelLayout::MONO
            } else {
                ChannelLayout::STEREO
            }
        } else {
            frame.channel_layout()
        };
        let src_rate = frame.rate().max(1);

        let need_new = self.src_format != Some(src_format)
            || self.src_layout != src_layout
            || self.src_rate != src_rate
            || self.resampler.is_none();
        if need_new {
            self.resampler = Some(
                resampling::Context::get(
                    src_format,
                    src_layout,
                    src_rate,
                    format::Sample::F32(format::sample::Type::Packed),
                    ChannelLayout::STEREO,
                    self.out_rate,
                )
                .map_err(MediaError::decode)?,
            );
            self.src_format = Some(src_format);
            self.src_layout = src_layout;
            self.src_rate = src_rate;
        }

        let out_samples =
            ((frame.samples() as u64 * self.out_rate as u64) / src_rate as u64) as usize + 2048;
        let mut out = frame::Audio::new(
            format::Sample::F32(format::sample::Type::Packed),
            out_samples,
            ChannelLayout::STEREO,
        );
        let resampler = self
            .resampler
            .as_mut()
            .ok_or_else(|| MediaError::Internal("重采样器未初始化".into()))?;
        resampler
            .run(&frame, &mut out)
            .map_err(MediaError::decode)?;

        let pts = frame
            .pts()
            .map(|pts| timebase::pts_to_duration(pts, self.time_base))
            .filter(|pts| !pts.is_zero())
            .unwrap_or(self.last_pts);
        let chunk = self.chunk_at(&out, pts);
        self.last_pts =
            pts + Duration::from_secs_f64(chunk.samples.len() as f64 / 2.0 / self.out_rate as f64);
        Ok(chunk)
    }

    fn chunk_from(&self, out: &frame::Audio) -> AudioChunk {
        self.chunk_at(out, self.last_pts)
    }

    fn chunk_at(&self, out: &frame::Audio, pts: Duration) -> AudioChunk {
        let frames = out.samples();
        let bytes = out.data(0);
        let want = frames * 2 * 4;
        let take = want.min(bytes.len());
        let mut samples = Vec::with_capacity(take / 4);
        for chunk in bytes[..take].chunks_exact(4) {
            samples.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
        }
        AudioChunk {
            pts,
            generation: self.generation,
            samples,
        }
    }
}

/// 只读探测音频采样率与声道数（创建临时解码器，不参与解码）。
pub fn probe_format(parameters: &codec::Parameters) -> Result<(u32, u16), MediaError> {
    let context =
        codec::context::Context::from_parameters(parameters.clone()).map_err(MediaError::decode)?;
    let decoder = context.decoder().audio().map_err(MediaError::decode)?;
    Ok((decoder.rate(), decoder.channels()))
}

fn is_again(error: &ffmpeg_next::Error) -> bool {
    matches!(error, ffmpeg_next::Error::Other { errno } if *errno == 11 || *errno == 35 || *errno == 10035)
}
