//! 应用层：Bevy 资源、消息、系统与播放会话生命周期。

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::window::{FileDragAndDrop, MonitorSelection, PrimaryWindow, WindowMode};
use bevy::winit::{UpdateMode, WinitSettings};

use crate::media::{DecodedFrame, MediaInfo, Track};
use crate::playback::{PlaybackSession, Status};

#[derive(Message, Debug)]
pub enum PlayerCommand {
    OpenFile(PathBuf),
    OpenDialog,
    TogglePause,
    SeekBy(f64),
    SeekTo(f64),
    AdjustVolume(f32),
    ToggleMute,
    ToggleFullscreen,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PlayerState {
    Idle,
    Playing,
    Paused,
    Ended,
    Error(String),
}

impl PlayerState {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Idle => "等待打开文件",
            Self::Playing => "播放中",
            Self::Paused => "已暂停",
            Self::Ended => "播放结束",
            Self::Error(_) => "播放出错",
        }
    }
}

#[derive(Resource)]
pub struct Player {
    pub session: Option<PlaybackSession>,
    pub info: Option<MediaInfo>,
    pub state: PlayerState,
    pub pending: VecDeque<DecodedFrame>,
    pub volume: f32,
    pub muted: bool,
}

impl Default for Player {
    fn default() -> Self {
        Self {
            session: None,
            info: None,
            state: PlayerState::Idle,
            pending: VecDeque::new(),
            volume: 0.8,
            muted: false,
        }
    }
}

impl Player {
    pub fn effective_volume(&self) -> f32 {
        if self.muted { 0.0 } else { self.volume }
    }

    pub fn position(&self) -> Duration {
        self.session
            .as_ref()
            .map(|session| session.clock.now())
            .unwrap_or(Duration::ZERO)
    }
}

#[derive(Resource, Default)]
pub struct VideoSurface {
    pub image: Option<Handle<Image>>,
    pub size: (u32, u32),
}

#[derive(Resource, Default)]
pub struct DialogState {
    rx: Mutex<Option<Receiver<Option<PathBuf>>>>,
}

#[derive(Component)]
pub struct VideoSprite;

pub struct PlayerPlugin;

impl Plugin for PlayerPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<PlayerCommand>()
            .insert_resource(ClearColor(Color::BLACK))
            .insert_resource(WinitSettings {
                focused_mode: UpdateMode::Continuous,
                unfocused_mode: UpdateMode::Continuous,
            })
            .init_resource::<Player>()
            .init_resource::<VideoSurface>()
            .init_resource::<DialogState>()
            .add_systems(Startup, setup)
            .add_systems(Startup, crate::ui::setup)
            .add_systems(
                Update,
                (
                    handle_input,
                    poll_dialog,
                    handle_drag_drop,
                    crate::ui::handle_pointer,
                    handle_commands,
                    tick_playback,
                    crate::ui::fit_video,
                    crate::ui::update,
                )
                    .chain(),
            );
    }
}

fn setup(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    mut surface: ResMut<VideoSurface>,
) {
    commands.spawn(Camera2d);

    let image = create_image(&mut images, 2, 2);
    surface.image = Some(image.clone());
    surface.size = (2, 2);

    commands.spawn((
        Sprite {
            image,
            custom_size: Some(Vec2::new(2.0, 2.0)),
            ..default()
        },
        VideoSprite,
    ));
}

pub fn create_image(images: &mut Assets<Image>, width: u32, height: u32) -> Handle<Image> {
    let width = width.max(2);
    let height = height.max(2);
    let image = Image::new_fill(
        Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[0, 0, 0, 255],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    images.add(image)
}

fn handle_input(keys: Res<ButtonInput<KeyCode>>, mut writer: MessageWriter<PlayerCommand>) {
    let control = keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight);
    if control && keys.just_pressed(KeyCode::KeyO) {
        writer.write(PlayerCommand::OpenDialog);
    }
    if keys.just_pressed(KeyCode::Space) {
        writer.write(PlayerCommand::TogglePause);
    }
    if keys.just_pressed(KeyCode::ArrowLeft) {
        writer.write(PlayerCommand::SeekBy(-5.0));
    }
    if keys.just_pressed(KeyCode::ArrowRight) {
        writer.write(PlayerCommand::SeekBy(5.0));
    }
    if keys.just_pressed(KeyCode::ArrowUp) {
        writer.write(PlayerCommand::AdjustVolume(0.05));
    }
    if keys.just_pressed(KeyCode::ArrowDown) {
        writer.write(PlayerCommand::AdjustVolume(-0.05));
    }
    if keys.just_pressed(KeyCode::KeyM) {
        writer.write(PlayerCommand::ToggleMute);
    }
    if keys.just_pressed(KeyCode::KeyF) || keys.just_pressed(KeyCode::F11) {
        writer.write(PlayerCommand::ToggleFullscreen);
    }
}

fn poll_dialog(mut dialog: ResMut<DialogState>, mut writer: MessageWriter<PlayerCommand>) {
    let state: &mut DialogState = &mut dialog;
    let Ok(mut slot) = state.rx.lock() else {
        return;
    };
    let Some(rx) = slot.take() else {
        return;
    };
    match rx.try_recv() {
        Ok(Some(path)) => {
            writer.write(PlayerCommand::OpenFile(path));
        }
        Ok(None) => {}
        Err(TryRecvError::Empty) => *slot = Some(rx),
        Err(TryRecvError::Disconnected) => {}
    }
}

fn handle_drag_drop(
    mut reader: MessageReader<FileDragAndDrop>,
    mut writer: MessageWriter<PlayerCommand>,
) {
    for event in reader.read() {
        if let FileDragAndDrop::DroppedFile { path_buf, .. } = event {
            writer.write(PlayerCommand::OpenFile(path_buf.clone()));
        }
    }
}

fn handle_commands(
    mut reader: MessageReader<PlayerCommand>,
    mut player: ResMut<Player>,
    mut surface: ResMut<VideoSurface>,
    mut images: ResMut<Assets<Image>>,
    mut sprites: Query<&mut Sprite, With<VideoSprite>>,
    mut windows: Query<&mut Window, With<PrimaryWindow>>,
    mut dialog: ResMut<DialogState>,
) {
    for command in reader.read() {
        match command {
            PlayerCommand::OpenFile(path) => {
                if let Some(session) = player.session.take() {
                    session.shutdown();
                }
                player.pending.clear();
                match PlaybackSession::open(path) {
                    Ok(session) => {
                        let (width, height) = (session.info.video.width, session.info.video.height);
                        if surface.size != (width, height) || surface.image.is_none() {
                            let handle = create_image(&mut images, width, height);
                            surface.image = Some(handle.clone());
                            surface.size = (width, height);
                            if let Ok(mut sprite) = sprites.single_mut() {
                                sprite.image = handle;
                            }
                        }
                        session.set_volume(player.effective_volume());
                        player.info = Some(session.info.clone());
                        player.state = PlayerState::Playing;
                        player.session = Some(session);
                    }
                    Err(error) => {
                        player.info = None;
                        player.state = PlayerState::Error(error.to_string());
                    }
                }
            }
            PlayerCommand::OpenDialog => open_dialog(&mut *dialog),
            PlayerCommand::TogglePause => {
                let Some(session) = player.session.as_ref() else {
                    continue;
                };
                match player.state {
                    PlayerState::Playing if session.started => {
                        session.set_paused(true);
                        player.state = PlayerState::Paused;
                    }
                    PlayerState::Paused => {
                        session.set_paused(false);
                        player.state = PlayerState::Playing;
                    }
                    _ => {}
                }
            }
            PlayerCommand::SeekBy(delta) => {
                let Some(session) = player.session.as_mut() else {
                    continue;
                };
                if session.started {
                    let target = (session.clock.now().as_secs_f64() + delta).max(0.0);
                    session.seek(Duration::from_secs_f64(target));
                    player.pending.clear();
                }
            }
            PlayerCommand::SeekTo(seconds) => {
                let Some(session) = player.session.as_mut() else {
                    continue;
                };
                if session.started {
                    session.seek(Duration::from_secs_f64(seconds.max(0.0)));
                    player.pending.clear();
                }
            }
            PlayerCommand::AdjustVolume(delta) => {
                player.volume = (player.volume + delta).clamp(0.0, 1.0);
                player.muted = false;
                if let Some(session) = player.session.as_ref() {
                    session.set_volume(player.effective_volume());
                }
            }
            PlayerCommand::ToggleMute => {
                player.muted = !player.muted;
                if let Some(session) = player.session.as_ref() {
                    session.set_volume(player.effective_volume());
                }
            }
            PlayerCommand::ToggleFullscreen => {
                if let Ok(mut window) = windows.single_mut() {
                    window.mode = match window.mode {
                        WindowMode::Windowed => {
                            WindowMode::BorderlessFullscreen(MonitorSelection::Current)
                        }
                        _ => WindowMode::Windowed,
                    };
                }
            }
        }
    }
}

fn open_dialog(dialog: &mut DialogState) {
    let Ok(mut slot) = dialog.rx.lock() else {
        return;
    };
    if slot.is_some() {
        return;
    }
    let (tx, rx) = mpsc::channel();
    *slot = Some(rx);
    std::thread::spawn(move || {
        let path = rfd::FileDialog::new()
            .add_filter(
                "视频",
                &[
                    "mp4", "mkv", "webm", "avi", "mov", "flv", "ts", "m4v", "wmv",
                ],
            )
            .pick_file();
        let _ = tx.send(path);
    });
}

fn tick_playback(
    mut player: ResMut<Player>,
    surface: Res<VideoSurface>,
    mut images: ResMut<Assets<Image>>,
    time: Res<Time>,
    mut diagnostics_timer: Local<f32>,
) {
    let Some(mut session) = player.session.take() else {
        return;
    };

    for status in session.drain_status() {
        match status {
            Status::Seeked { generation, target } => {
                session.generation.store(generation, Ordering::SeqCst);
                player.pending.clear();
                session.clock.anchor(target);
                if player.state == PlayerState::Playing {
                    session.start();
                } else {
                    session.clock.set_paused(true);
                }
            }
            Status::TrackEof(Track::Video) => session.video_eof = true,
            Status::TrackEof(Track::Audio) => session.audio_eof = true,
            Status::Error(message) => player.state = PlayerState::Error(message),
        }
    }

    while let Some(frame) = session.try_recv_frame() {
        if frame.generation != session.current_generation() {
            continue;
        }
        player.pending.push_back(frame);
        if player.pending.len() > 32 {
            player.pending.pop_front();
        }
    }

    let now = session.clock.now();
    let mut chosen: Option<DecodedFrame> = None;
    loop {
        let eligible = player
            .pending
            .front()
            .map(|frame| frame.pts <= now + Duration::from_millis(15))
            .unwrap_or(false);
        if !eligible {
            break;
        }
        chosen = player.pending.pop_front();
    }

    if let Some(frame) = chosen {
        if let Some(handle) = &surface.image {
            if let Some(mut image) = images.get_mut(handle) {
                image.data = Some(frame.rgba);
            }
        }
        if !session.started {
            session.started = true;
            session.clock.anchor(frame.pts);
            session.start();
            player.state = PlayerState::Playing;
            tracing::info!(pts = ?frame.pts, "first frame presented");
        }
    }

    if !session.has_audio && player.state == PlayerState::Playing && session.started {
        session.clock.advance_wall(time.delta());
    }

    let duration = session.info.duration;
    let ended = session.video_eof
        && player.pending.is_empty()
        && match duration {
            Some(duration) => session.clock.now() + Duration::from_millis(100) >= duration,
            None => session.audio_eof,
        };
    if ended && player.state == PlayerState::Playing {
        player.state = PlayerState::Ended;
        session.set_paused(true);
        tracing::info!(position = ?session.clock.now(), "playback ended");
    }

    *diagnostics_timer += time.delta_secs();
    if *diagnostics_timer >= 1.0 {
        *diagnostics_timer = 0.0;
        tracing::info!(
            clock = ?session.clock.now(),
            generation = session.current_generation(),
            video_eof = session.video_eof,
            audio_eof = session.audio_eof,
            pending = player.pending.len(),
            state = ?player.state,
            "playback tick"
        );
    }

    player.session = Some(session);
}
