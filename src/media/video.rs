//! 视频解码 + `swscale` 转 RGBA（MVP 路径，见 docs/mvp-design.md §5.5）。

use std::time::Duration;

use ffmpeg_next::{Rational, codec, format, frame, software::scaling};

use super::MediaError;
use super::timebase;

/// 解码后的一帧 RGBA，行紧密排列（stride 已处理）。
pub struct DecodedFrame {
    pub pts: Duration,
    pub generation: u64,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

pub struct VideoDecoder {
    decoder: ffmpeg_next::decoder::Video,
    time_base: Rational,
    scaler: Option<scaling::Context>,
    width: u32,
    height: u32,
    generation: u64,
    last_pts: Duration,
}

impl VideoDecoder {
    pub fn new(parameters: codec::Parameters, time_base: Rational) -> Result<Self, MediaError> {
        let context =
            codec::context::Context::from_parameters(parameters).map_err(MediaError::decode)?;
        let decoder = context.decoder().video().map_err(MediaError::decode)?;
        let width = decoder.width();
        let height = decoder.height();
        Ok(Self {
            decoder,
            time_base,
            scaler: None,
            width,
            height,
            generation: 0,
            last_pts: Duration::ZERO,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn time_base(&self) -> Rational {
        self.time_base
    }

    pub fn set_generation(&mut self, generation: u64) {
        self.generation = generation;
    }

    /// seek 时清空解码器内部缓冲。
    pub fn flush(&mut self) {
        self.decoder.flush();
        self.last_pts = Duration::ZERO;
    }

    pub fn decode(
        &mut self,
        packet: &ffmpeg_next::Packet,
    ) -> Result<Vec<DecodedFrame>, MediaError> {
        if let Err(error) = self.decoder.send_packet(packet) {
            if !is_again(&error) {
                return Err(MediaError::decode(error));
            }
        }
        self.drain()
    }

    /// 文件结束时把解码器里剩余的帧取尽。
    pub fn finish(&mut self) -> Result<Vec<DecodedFrame>, MediaError> {
        let _ = self.decoder.send_eof();
        self.drain()
    }

    fn drain(&mut self) -> Result<Vec<DecodedFrame>, MediaError> {
        let mut frames = Vec::new();
        loop {
            let mut frame = frame::Video::empty();
            match self.decoder.receive_frame(&mut frame) {
                Ok(()) => frames.push(self.convert(frame)?),
                Err(error) if is_again(&error) || matches!(error, ffmpeg_next::Error::Eof) => break,
                Err(error) => return Err(MediaError::decode(error)),
            }
        }
        Ok(frames)
    }

    fn convert(&mut self, frame: frame::Video) -> Result<DecodedFrame, MediaError> {
        let width = frame.width();
        let height = frame.height();
        if width == 0 || height == 0 {
            return Err(MediaError::Internal("解码帧尺寸为 0".into()));
        }

        if self.scaler.is_none() {
            self.scaler = Some(make_scaler(frame.format(), width, height)?);
        }

        let mut rgba = frame::Video::new(format::Pixel::RGBA, width, height);
        let scaler = self
            .scaler
            .as_mut()
            .ok_or_else(|| MediaError::Internal("缩放器未初始化".into()))?;
        if let Err(error) = scaler.run(&frame, &mut rgba) {
            if matches!(error, ffmpeg_next::Error::InputChanged) {
                self.scaler = Some(make_scaler(frame.format(), width, height)?);
                self.scaler
                    .as_mut()
                    .expect("scaler just created")
                    .run(&frame, &mut rgba)
                    .map_err(MediaError::decode)?;
            } else {
                return Err(MediaError::decode(error));
            }
        }

        let stride = rgba.stride(0);
        let row = width as usize * 4;
        let source = rgba.data(0);
        let mut data = Vec::with_capacity(row * height as usize);
        for y in 0..height as usize {
            let start = y * stride;
            if start + row > source.len() {
                break;
            }
            data.extend_from_slice(&source[start..start + row]);
        }
        if data.len() != row * height as usize {
            return Err(MediaError::Internal("RGBA 行拷贝长度不一致".into()));
        }

        let pts = frame
            .pts()
            .map(|pts| timebase::pts_to_duration(pts, self.time_base))
            .filter(|pts| !pts.is_zero())
            .unwrap_or(self.last_pts);
        self.last_pts = pts;

        Ok(DecodedFrame {
            pts,
            generation: self.generation,
            width,
            height,
            rgba: data,
        })
    }
}

/// 只读探测视频尺寸（创建临时解码器，不参与解码）。
pub fn probe_dimensions(parameters: &codec::Parameters) -> Result<(u32, u32), MediaError> {
    let context =
        codec::context::Context::from_parameters(parameters.clone()).map_err(MediaError::decode)?;
    let decoder = context.decoder().video().map_err(MediaError::decode)?;
    Ok((decoder.width(), decoder.height()))
}

fn make_scaler(
    format: format::Pixel,
    width: u32,
    height: u32,
) -> Result<scaling::Context, MediaError> {
    scaling::Context::get(
        format,
        width,
        height,
        format::Pixel::RGBA,
        width,
        height,
        scaling::flag::Flags::BILINEAR,
    )
    .map_err(MediaError::decode)
}

fn is_again(error: &ffmpeg_next::Error) -> bool {
    matches!(error, ffmpeg_next::Error::Other { errno } if *errno == 11 || *errno == 35 || *errno == 10035)
}
