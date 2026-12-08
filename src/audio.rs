//! cpal 音频输出：无锁环形缓冲 + 音量 + 暂停/继续。
//!
//! cpal 的 `Stream` 由独立的控制线程持有，避免把平台相关的非 `Sync` 句柄
//! 塞进 Bevy 资源；播放内核只通过 `AudioController` 与它通信。

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, OutputCallbackInfo, SampleFormat, SizedSample, StreamConfig};
use ringbuf::traits::{Consumer, Producer, Split};
use ringbuf::{HeapCons, HeapProd, HeapRb};

use crate::media::MediaError;
use crate::playback::clock::MasterClock;

/// 交给音频控制线程的指令。
#[derive(Debug, Clone, Copy)]
pub enum AudioControl {
    Play,
    Pause,
    Shutdown,
}

/// 播放内核侧持有的音频句柄（原子量 + 通道，可安全放进 Bevy 资源）。
pub struct AudioController {
    pub tx: mpsc::Sender<AudioControl>,
    pub volume: Arc<AtomicU32>,
    pub clear: Arc<AtomicBool>,
    pub device_rate: u32,
    pub channels: u16,
    pub underruns: Arc<AtomicU64>,
}

impl AudioController {
    pub fn play(&self) {
        let _ = self.tx.send(AudioControl::Play);
    }
    pub fn pause(&self) {
        let _ = self.tx.send(AudioControl::Pause);
    }
    pub fn shutdown(&self) {
        let _ = self.tx.send(AudioControl::Shutdown);
    }
    pub fn set_volume(&self, volume: f32) {
        self.volume
            .store(volume.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }
    pub fn clear(&self) {
        self.clear.store(true, Ordering::Release);
    }
}

/// 音频解码线程持有的环形缓冲写端。
pub struct AudioWriter {
    producer: HeapProd<f32>,
}

impl AudioWriter {
    /// 写入交错立体声 f32；返回实际写入的样本数。
    pub fn push(&mut self, samples: &[f32]) -> usize {
        self.producer.push_slice(samples)
    }
}

pub struct AudioSink {
    volume: Arc<AtomicU32>,
    clear: Arc<AtomicBool>,
    clock: Arc<MasterClock>,
    underruns: Arc<AtomicU64>,
    stream: cpal::Stream,
}

impl AudioSink {
    fn play(&self) {
        let _ = self.stream.play();
    }
    fn pause(&self) {
        let _ = self.stream.pause();
    }
}

/// 打开默认输出设备，建立 300 ms 环形缓冲与 cpal 流（未开始播放）。
///
/// 返回：sink（交给控制线程）、写端（交给音频解码线程）、设备参数与共享原子量。
#[allow(clippy::type_complexity)]
pub fn open(
    clock: Arc<MasterClock>,
) -> Result<
    (
        AudioSink,
        AudioWriter,
        u32,
        u16,
        Arc<AtomicU64>,
        Arc<AtomicU32>,
        Arc<AtomicBool>,
    ),
    MediaError,
> {
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or_else(|| MediaError::Audio("没有默认输出设备".into()))?;
    let supported = device
        .default_output_config()
        .map_err(|error| MediaError::Audio(error.to_string()))?;

    let sample_format = supported.sample_format();
    let config: StreamConfig = supported.into();
    let device_rate = config.sample_rate.max(1);
    let channels = config.channels.max(1);
    clock.set_rate(device_rate);

    let volume = Arc::new(AtomicU32::new(1.0f32.to_bits()));
    let clear = Arc::new(AtomicBool::new(false));
    let underruns = Arc::new(AtomicU64::new(0));

    let capacity = (device_rate as usize * channels as usize / 3).max(2048);
    let ring = HeapRb::<f32>::new(capacity);
    let (producer, consumer) = ring.split();

    let stream = match sample_format {
        SampleFormat::F32 => build::<f32>(
            &device,
            &config,
            consumer,
            volume.clone(),
            clear.clone(),
            clock.clone(),
            underruns.clone(),
        )?,
        SampleFormat::I16 => build::<i16>(
            &device,
            &config,
            consumer,
            volume.clone(),
            clear.clone(),
            clock.clone(),
            underruns.clone(),
        )?,
        SampleFormat::U16 => build::<u16>(
            &device,
            &config,
            consumer,
            volume.clone(),
            clear.clone(),
            clock.clone(),
            underruns.clone(),
        )?,
        SampleFormat::I32 => build::<i32>(
            &device,
            &config,
            consumer,
            volume.clone(),
            clear.clone(),
            clock.clone(),
            underruns.clone(),
        )?,
        SampleFormat::U8 => build::<u8>(
            &device,
            &config,
            consumer,
            volume.clone(),
            clear.clone(),
            clock.clone(),
            underruns.clone(),
        )?,
        other => {
            return Err(MediaError::Audio(format!(
                "不支持的输出采样格式：{other:?}"
            )));
        }
    };

    tracing::info!(
        device_rate,
        channels,
        format = ?sample_format,
        "音频输出已打开"
    );

    Ok((
        AudioSink {
            volume: volume.clone(),
            clear: clear.clone(),
            clock,
            underruns: underruns.clone(),
            stream,
        },
        AudioWriter { producer },
        device_rate,
        channels,
        underruns,
        volume,
        clear,
    ))
}

/// 起线程持有 cpal Stream，处理播放/暂停/关闭。
pub fn spawn_control(
    sink: AudioSink,
    device_rate: u32,
    channels: u16,
    underruns: Arc<AtomicU64>,
    volume: Arc<AtomicU32>,
    clear: Arc<AtomicBool>,
    clock: Arc<MasterClock>,
) -> (AudioController, thread::JoinHandle<()>) {
    let (tx, rx) = mpsc::channel::<AudioControl>();

    let handle = thread::Builder::new()
        .name("audio-control".into())
        .spawn(move || {
            for control in rx {
                match control {
                    AudioControl::Play => {
                        clock.set_paused(false);
                        sink.play();
                    }
                    AudioControl::Pause => {
                        clock.set_paused(true);
                        sink.pause();
                    }
                    AudioControl::Shutdown => break,
                }
            }
        })
        .expect("failed to spawn audio control thread");

    (
        AudioController {
            tx,
            volume,
            clear,
            device_rate,
            channels,
            underruns,
        },
        handle,
    )
}

fn build<T>(
    device: &cpal::Device,
    config: &StreamConfig,
    mut consumer: HeapCons<f32>,
    volume: Arc<AtomicU32>,
    clear: Arc<AtomicBool>,
    clock: Arc<MasterClock>,
    underruns: Arc<AtomicU64>,
) -> Result<cpal::Stream, MediaError>
where
    T: SizedSample + FromSample<f32> + 'static,
{
    let channels = config.channels as usize;
    let mut scratch = vec![0f32; 4096];

    let stream = device
        .build_output_stream(
            config.clone(),
            move |data: &mut [T], _: &OutputCallbackInfo| {
                let frames = data.len() / channels;

                if clear.swap(false, Ordering::AcqRel) {
                    while consumer.pop_slice(&mut scratch) > 0 {}
                    for sample in data.iter_mut() {
                        *sample = T::from_sample(0.0);
                    }
                    return;
                }

                if clock.is_paused() {
                    for sample in data.iter_mut() {
                        *sample = T::from_sample(0.0);
                    }
                    return;
                }

                let gain = f32::from_bits(volume.load(Ordering::Relaxed));
                let mut produced = 0usize;
                let mut exhausted = false;
                while produced < frames {
                    let need_frames = (frames - produced).min(scratch.len() / 2);
                    let got = consumer.pop_slice(&mut scratch[..need_frames * 2]);
                    let got_frames = got / 2;
                    if got_frames == 0 {
                        exhausted = true;
                        break;
                    }
                    for index in 0..got_frames {
                        let left = scratch[index * 2] * gain;
                        let right = scratch[index * 2 + 1] * gain;
                        let base = (produced + index) * channels;
                        for channel in 0..channels {
                            let value = match channel {
                                0 => left,
                                1 => right,
                                _ => 0.0,
                            };
                            data[base + channel] = T::from_sample(value);
                        }
                    }
                    produced += got_frames;
                }

                if produced < frames {
                    if exhausted {
                        underruns.fetch_add(1, Ordering::Relaxed);
                    }
                    for index in produced * channels..data.len() {
                        data[index] = T::from_sample(0.0);
                    }
                }
                clock.add_played(frames as u64);
            },
            |error| tracing::warn!("音频流出错：{error}"),
            None,
        )
        .map_err(|error| MediaError::Audio(error.to_string()))?;
    Ok(stream)
}
