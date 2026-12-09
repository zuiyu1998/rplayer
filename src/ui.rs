//! 覆盖层 UI：底部控制栏（进度 + 时间/状态）与中央提示/错误。

use std::time::Duration;

use bevy::prelude::*;
use bevy::text::{Font, FontSize};
use bevy::ui::RelativeCursorPosition;
use bevy::window::PrimaryWindow;

use crate::app::{Player, PlayerCommand, PlayerState, VideoSprite, VideoSurface};
use crate::media::timebase::format_duration;

#[derive(Component)]
pub struct ProgressFill;

#[derive(Component)]
pub struct ProgressTrack;

#[derive(Component)]
pub struct VideoClickArea;

#[derive(Component)]
pub struct InfoText;

#[derive(Component)]
pub struct OverlayText;

pub fn setup(mut commands: Commands, mut fonts: ResMut<Assets<Font>>) {
    // 内嵌 Noto Sans CJK SC（OFL），保证中文不依赖系统字体。
    let font = fonts.add(Font::from_bytes(
        include_bytes!("../assets/fonts/NotoSansCJKsc-Regular.otf").to_vec(),
    ));
    let font_text = font.clone();
    let font_overlay = font.clone();
    commands.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            bottom: Val::Px(0.0),
            width: Val::Percent(100.0),
            height: Val::Px(64.0),
            flex_direction: FlexDirection::Column,
            justify_content: JustifyContent::Center,
            padding: UiRect::all(Val::Px(14.0)),
            row_gap: Val::Px(8.0),
            ..default()
        },
        BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.7)),
        children![
            (
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(6.0),
                    ..default()
                },
                BackgroundColor(Color::srgb(0.30, 0.30, 0.30)),
                ProgressTrack,
                RelativeCursorPosition::default(),
                children![(
                    Node {
                        width: Val::Percent(0.0),
                        height: Val::Percent(100.0),
                        ..default()
                    },
                    BackgroundColor(Color::srgb(0.95, 0.95, 0.95)),
                    ProgressFill,
                )],
            ),
            (
                Text::new("rplayer"),
                TextFont {
                    font: font_text.into(),
                    font_size: FontSize::Px(16.0),
                    ..default()
                },
                TextColor(Color::WHITE),
                InfoText,
            ),
        ],
    ));

    commands.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            top: Val::Px(0.0),
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            ..default()
        },
        children![(
            Text::new("拖入视频文件或按 Ctrl+O 打开"),
            TextFont {
                font: font_overlay.into(),
                font_size: FontSize::Px(20.0),
                ..default()
            },
            TextColor(Color::srgb(0.88, 0.88, 0.88)),
            OverlayText,
        )],
    ));

    // 视频区域（不含底部控制栏）：单击切换播放/暂停。
    commands.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            top: Val::Px(0.0),
            right: Val::Px(0.0),
            bottom: Val::Px(64.0),
            ..default()
        },
        BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.0)),
        VideoClickArea,
        RelativeCursorPosition::default(),
    ));
}

/// 鼠标交互：单击进度条跳转，单击视频区域播放/暂停。
pub fn handle_pointer(
    mouse: Res<ButtonInput<MouseButton>>,
    track: Query<&RelativeCursorPosition, (With<ProgressTrack>, Without<VideoClickArea>)>,
    video: Query<&RelativeCursorPosition, (With<VideoClickArea>, Without<ProgressTrack>)>,
    player: Res<Player>,
    mut writer: MessageWriter<PlayerCommand>,
) {
    if mouse.just_released(MouseButton::Left) {
        if let Ok(relative) = track.single() {
            if relative.cursor_over() {
                if let (Some(normalized), Some(info)) = (relative.normalized, player.info.as_ref())
                {
                    if let Some(duration) = info.duration {
                        let target = normalized.x.clamp(0.0, 1.0) as f64 * duration.as_secs_f64();
                        writer.write(PlayerCommand::SeekTo(target));
                    }
                }
            }
        }
    }

    if mouse.just_pressed(MouseButton::Left) {
        if let Ok(relative) = video.single() {
            if relative.cursor_over() {
                writer.write(PlayerCommand::TogglePause);
            }
        }
    }
}

pub fn fit_video(
    surface: Res<VideoSurface>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut sprites: Query<&mut Sprite, With<VideoSprite>>,
) {
    let Ok(window) = windows.single() else {
        return;
    };
    let Ok(mut sprite) = sprites.single_mut() else {
        return;
    };
    let video = Vec2::new(surface.size.0 as f32, surface.size.1 as f32);
    let viewport = Vec2::new(window.width(), window.height());
    if video.x <= 1.0 || video.y <= 1.0 || viewport.x <= 1.0 || viewport.y <= 1.0 {
        return;
    }
    let scale = (viewport.x / video.x).min(viewport.y / video.y);
    sprite.custom_size = Some(video * scale);
}

pub fn update(
    player: Res<Player>,
    mut info_texts: Query<&mut Text, With<InfoText>>,
    mut overlay_texts: Query<&mut Text, (With<OverlayText>, Without<InfoText>)>,
    mut fills: Query<&mut Node, With<ProgressFill>>,
) {
    let position = player.position();
    let total = player
        .info
        .as_ref()
        .and_then(|info| info.duration)
        .unwrap_or(Duration::ZERO);
    let total_label = if total.is_zero() {
        "--:--".to_string()
    } else {
        format_duration(total)
    };
    let name = player
        .info
        .as_ref()
        .and_then(|info| info.path.file_name())
        .and_then(|name| name.to_str())
        .unwrap_or("未打开文件");
    let muted = if player.muted { "   ·   静音" } else { "" };

    if let Ok(mut text) = info_texts.single_mut() {
        text.0 = format!(
            "{} / {}   ·   {}   ·   {}{}",
            format_duration(position),
            total_label,
            player.state.label(),
            name,
            muted
        );
    }

    if let Ok(mut text) = overlay_texts.single_mut() {
        text.0 = match &player.state {
            PlayerState::Error(message) => message.clone(),
            PlayerState::Idle => "拖入视频文件或按 Ctrl+O 打开".to_string(),
            _ => String::new(),
        };
    }

    if let Ok(mut node) = fills.single_mut() {
        let seconds = total.as_secs_f64();
        let percent = if seconds > 0.0 {
            (position.as_secs_f64() / seconds * 100.0).clamp(0.0, 100.0) as f32
        } else {
            0.0
        };
        node.width = Val::Percent(percent);
    }
}
