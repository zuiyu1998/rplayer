//! 播放内核：三线程管线（demux / 视频解码 / 音频解码）+ 主时钟。

pub mod clock;

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, TryRecvError, TrySendError, bounded};

use crate::audio::{self, AudioController, AudioWriter};
use crate::media::{
    AudioDecoder, DecodedFrame, Demuxer, MediaError, MediaInfo, Track, VideoDecoder,
};
use clock::MasterClock;

/// 主线程发给 demux 线程的指令。
#[derive(Debug, Clone, Copy)]
pub enum Command {
    Seek(Duration),
    Shutdown,
}

/// 管线回报给主线程的状态。
#[derive(Debug)]
pub enum Status {
    Seeked { generation: u64, target: Duration },
    Error(String),
    TrackEof(Track),
}

enum VideoMsg {
    Packet(ffmpeg_next::Packet),
    Flush(u64),
    Eof,
}

enum AudioMsg {
    Packet(ffmpeg_next::Packet),
    Flush(u64),
    Eof,
}

pub struct PlaybackSession {
    pub info: MediaInfo,
    pub clock: Arc<MasterClock>,
    pub audio: Option<AudioController>,
    pub frame_rx: Receiver<DecodedFrame>,
    pub status_rx: Receiver<Status>,
    pub generation: Arc<AtomicU64>,
    pub has_audio: bool,
    pub started: bool,
    pub video_eof: bool,
    pub audio_eof: bool,
    cmd_tx: Sender<Command>,
    closed: Arc<AtomicBool>,
    handles: Vec<JoinHandle<()>>,
    audio_handle: Option<JoinHandle<()>>,
}

impl PlaybackSession {
    pub fn open(path: &Path) -> Result<Self, MediaError> {
        let (demuxer, info) = Demuxer::open(path)?;

        let video_time_base = demuxer.video_time_base();
        let video_parameters = demuxer.video_parameters()?;

        let clock = Arc::new(MasterClock::new(48_000));
        clock.set_paused(true);

        let mut audio_controller: Option<AudioController> = None;
        let mut audio_writer: Option<AudioWriter> = None;
        let mut audio_params: Option<(ffmpeg_next::codec::Parameters, ffmpeg_next::Rational, u32)> =
            None;
        let mut audio_control_handle: Option<JoinHandle<()>> = None;
        let mut has_audio = false;

        if demuxer.audio_index().is_some() {
            match (demuxer.audio_parameters(), demuxer.audio_time_base()) {
                (Ok(parameters), Some(time_base)) => match audio::open(clock.clone()) {
                    Ok((sink, writer, rate, channels, underruns, volume, clear)) => {
                        let (controller, control_handle) = audio::spawn_control(
                            sink,
                            rate,
                            channels,
                            underruns,
                            volume,
                            clear,
                            clock.clone(),
                        );
                        audio_controller = Some(controller);
                        audio_writer = Some(writer);
                        audio_params = Some((parameters, time_base, rate));
                        audio_control_handle = Some(control_handle);
                        has_audio = true;
                    }
                    Err(error) => {
                        tracing::warn!("音频设备不可用，改为静音播放：{error}");
                    }
                },
                (Err(error), _) => tracing::warn!("音频参数不可用：{error}"),
                _ => {}
            }
        }

        let generation = Arc::new(AtomicU64::new(0));
        let closed = Arc::new(AtomicBool::new(false));

        let (cmd_tx, cmd_rx) = bounded::<Command>(16);
        let (video_tx, video_rx) = bounded::<VideoMsg>(64);
        let (audio_tx, audio_rx) = bounded::<AudioMsg>(64);
        let (frame_tx, frame_rx) = bounded::<DecodedFrame>(12);
        let (status_tx, status_rx) = bounded::<Status>(64);

        let video_status = status_tx.clone();
        let video_handle = thread::Builder::new()
            .name("video-decoder".into())
            .spawn(
                move || match VideoDecoder::new(video_parameters, video_time_base) {
                    Ok(decoder) => run_video_decoder(decoder, video_rx, frame_tx, video_status),
                    Err(error) => {
                        let _ = video_status.try_send(Status::Error(error.to_string()));
                    }
                },
            )
            .map_err(|error| MediaError::Internal(error.to_string()))?;

        let audio_enabled = audio_params.is_some();
        let audio_sender = if audio_enabled { Some(audio_tx) } else { None };
        let audio_decode_handle = audio_params.and_then(|(parameters, time_base, rate)| {
            let writer = audio_writer?;
            let status = status_tx.clone();
            let closed = closed.clone();
            thread::Builder::new()
                .name("audio-decoder".into())
                .spawn(
                    move || match AudioDecoder::new(parameters, time_base, rate) {
                        Ok(decoder) => run_audio_decoder(decoder, audio_rx, writer, status, closed),
                        Err(error) => {
                            let _ = status.try_send(Status::Error(error.to_string()));
                        }
                    },
                )
                .ok()
        });

        let demux_status = status_tx.clone();
        let demux_generation = generation.clone();
        let demux_closed = closed.clone();
        let demux_handle = thread::Builder::new()
            .name("demuxer".into())
            .spawn(move || {
                run_demux(
                    demuxer,
                    cmd_rx,
                    video_tx,
                    audio_sender,
                    demux_status,
                    demux_generation,
                    demux_closed,
                );
            })
            .map_err(|error| MediaError::Internal(error.to_string()))?;

        let mut handles = vec![demux_handle, video_handle];
        if let Some(handle) = audio_decode_handle {
            handles.push(handle);
        }

        tracing::info!(
            path = %path.display(),
            video = ?(info.video.width, info.video.height),
            audio = info.audio.is_some(),
            duration = ?info.duration,
            "会话已建立"
        );

        Ok(Self {
            info,
            clock,
            audio: audio_controller,
            frame_rx,
            status_rx,
            generation,
            has_audio,
            started: false,
            video_eof: false,
            audio_eof: !has_audio,
            cmd_tx,
            closed,
            handles,
            audio_handle: audio_control_handle,
        })
    }

    pub fn duration(&self) -> Option<Duration> {
        self.info.duration
    }

    pub fn current_generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    pub fn try_recv_frame(&self) -> Option<DecodedFrame> {
        self.frame_rx.try_recv().ok()
    }

    pub fn drain_status(&self) -> Vec<Status> {
        let mut statuses = Vec::new();
        while let Ok(status) = self.status_rx.try_recv() {
            statuses.push(status);
        }
        statuses
    }

    /// 请求 seek（目标会被钳制到 `[0, duration - 500ms]`）。
    pub fn seek(&mut self, target: Duration) {
        let clamped = match self.info.duration {
            Some(duration) => target.min(duration.saturating_sub(Duration::from_millis(500))),
            None => target,
        };
        if let Some(audio) = &self.audio {
            audio.clear();
        }
        self.clock.set_paused(true);
        let _ = self.cmd_tx.send(Command::Seek(clamped));
    }

    /// 切换暂停状态；音轨由控制线程同步时钟。
    pub fn set_paused(&self, paused: bool) {
        if let Some(audio) = &self.audio {
            if paused {
                audio.pause();
            } else {
                audio.play();
            }
        } else {
            self.clock.set_paused(paused);
        }
    }

    pub fn set_volume(&self, volume: f32) {
        if let Some(audio) = &self.audio {
            audio.set_volume(volume);
        }
    }

    /// 播放器主循环需要知道音频时钟是否可用（无音轨时用真实时间推进）。
    pub fn start(&self) {
        if let Some(audio) = &self.audio {
            audio.play();
        } else {
            self.clock.set_paused(false);
        }
    }

    pub fn shutdown(mut self) {
        let _ = self.cmd_tx.send(Command::Shutdown);
        self.closed.store(true, Ordering::SeqCst);
        for handle in std::mem::take(&mut self.handles) {
            let _ = handle.join();
        }
        if let Some(audio) = &self.audio {
            audio.shutdown();
        }
        if let Some(handle) = self.audio_handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for PlaybackSession {
    fn drop(&mut self) {
        let _ = self.cmd_tx.send(Command::Shutdown);
        self.closed.store(true, Ordering::SeqCst);
        if let Some(audio) = &self.audio {
            audio.shutdown();
        }
    }
}

fn run_video_decoder(
    mut decoder: VideoDecoder,
    rx: Receiver<VideoMsg>,
    frame_tx: Sender<DecodedFrame>,
    status_tx: Sender<Status>,
) {
    loop {
        match rx.recv() {
            Ok(VideoMsg::Flush(generation)) => {
                decoder.set_generation(generation);
                decoder.flush();
            }
            Ok(VideoMsg::Packet(packet)) => match decoder.decode(&packet) {
                Ok(frames) => push_frames(&frame_tx, frames),
                Err(error) => {
                    let _ = status_tx.try_send(Status::Error(error.to_string()));
                    return;
                }
            },
            Ok(VideoMsg::Eof) | Err(_) => {
                if let Ok(frames) = decoder.finish() {
                    push_frames(&frame_tx, frames);
                }
                let _ = status_tx.try_send(Status::TrackEof(Track::Video));
                return;
            }
        }
    }
}

fn push_frames(frame_tx: &Sender<DecodedFrame>, frames: Vec<DecodedFrame>) {
    for frame in frames {
        if let Err(TrySendError::Full(_)) = frame_tx.try_send(frame) {
            // 队列满时丢弃当前帧；主线程之后会按 PTS 跳帧。
        }
    }
}

fn run_audio_decoder(
    mut decoder: AudioDecoder,
    rx: Receiver<AudioMsg>,
    mut writer: AudioWriter,
    status_tx: Sender<Status>,
    closed: Arc<AtomicBool>,
) {
    loop {
        match rx.recv() {
            Ok(AudioMsg::Flush(generation)) => {
                decoder.set_generation(generation);
                decoder.flush();
            }
            Ok(AudioMsg::Packet(packet)) => match decoder.decode(&packet) {
                Ok(chunks) => {
                    for chunk in chunks {
                        if !push_samples(&mut writer, &chunk.samples, &closed) {
                            return;
                        }
                    }
                }
                Err(error) => {
                    let _ = status_tx.try_send(Status::Error(error.to_string()));
                    return;
                }
            },
            Ok(AudioMsg::Eof) | Err(_) => {
                if let Ok(chunks) = decoder.finish() {
                    for chunk in chunks {
                        if !push_samples(&mut writer, &chunk.samples, &closed) {
                            return;
                        }
                    }
                }
                let _ = status_tx.try_send(Status::TrackEof(Track::Audio));
                return;
            }
        }
    }
}

fn push_samples(writer: &mut AudioWriter, samples: &[f32], closed: &AtomicBool) -> bool {
    let mut offset = 0;
    while offset < samples.len() {
        let written = writer.push(&samples[offset..]);
        if written == 0 {
            if closed.load(Ordering::SeqCst) {
                return false;
            }
            thread::sleep(Duration::from_millis(2));
        } else {
            offset += written;
        }
    }
    true
}

#[allow(clippy::too_many_arguments)]
fn run_demux(
    mut demuxer: Demuxer,
    cmd_rx: Receiver<Command>,
    video_tx: Sender<VideoMsg>,
    audio_tx: Option<Sender<AudioMsg>>,
    status_tx: Sender<Status>,
    generation: Arc<AtomicU64>,
    _closed: Arc<AtomicBool>,
) {
    let mut pending_seek: Option<Duration> = None;

    'outer: loop {
        while let Ok(command) = cmd_rx.try_recv() {
            match command {
                Command::Shutdown => break 'outer,
                Command::Seek(target) => pending_seek = Some(target),
            }
        }

        if let Some(target) = pending_seek.take() {
            let new_generation = generation.fetch_add(1, Ordering::SeqCst) + 1;
            let _ = video_tx.send(VideoMsg::Flush(new_generation));
            if let Some(audio_tx) = &audio_tx {
                let _ = audio_tx.send(AudioMsg::Flush(new_generation));
            }
            let seek_target = target.saturating_sub(Duration::from_millis(500));
            match demuxer.seek(seek_target) {
                Ok(()) => {
                    let _ = status_tx.try_send(Status::Seeked {
                        generation: new_generation,
                        target,
                    });
                }
                Err(error) => {
                    let _ = status_tx.try_send(Status::Error(error.to_string()));
                    break;
                }
            }
            continue;
        }

        match demuxer.next_packet() {
            Ok(None) => {
                let _ = video_tx.send(VideoMsg::Eof);
                if let Some(audio_tx) = &audio_tx {
                    let _ = audio_tx.send(AudioMsg::Eof);
                }
                break;
            }
            Ok(Some(packet)) => match packet.track {
                Track::Video => {
                    match send_wait(&video_tx, VideoMsg::Packet(packet.packet), &cmd_rx) {
                        SendOutcome::Sent => {}
                        SendOutcome::Seek(target) => {
                            pending_seek = Some(target);
                            continue 'outer;
                        }
                        SendOutcome::Shutdown => break 'outer,
                    }
                }
                Track::Audio => {
                    if let Some(audio_tx) = &audio_tx {
                        match send_wait(audio_tx, AudioMsg::Packet(packet.packet), &cmd_rx) {
                            SendOutcome::Sent => {}
                            SendOutcome::Seek(target) => {
                                pending_seek = Some(target);
                                continue 'outer;
                            }
                            SendOutcome::Shutdown => break 'outer,
                        }
                    }
                }
            },
            Err(error) => {
                let _ = status_tx.try_send(Status::Error(error.to_string()));
                break;
            }
        }
    }
}

enum SendOutcome {
    Sent,
    Seek(Duration),
    Shutdown,
}

fn send_wait<T>(tx: &Sender<T>, message: T, cmd_rx: &Receiver<Command>) -> SendOutcome
where
    T: Send,
{
    let mut message = message;
    loop {
        match tx.try_send(message) {
            Ok(()) => return SendOutcome::Sent,
            Err(TrySendError::Disconnected(_)) => return SendOutcome::Shutdown,
            Err(TrySendError::Full(returned)) => {
                message = returned;
                thread::sleep(Duration::from_millis(2));
                match cmd_rx.try_recv() {
                    Ok(Command::Shutdown) => return SendOutcome::Shutdown,
                    Ok(Command::Seek(target)) => return SendOutcome::Seek(target),
                    Err(TryRecvError::Empty) => {}
                    Err(TryRecvError::Disconnected) => return SendOutcome::Shutdown,
                }
            }
        }
    }
}
