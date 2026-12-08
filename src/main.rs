//! rplayer：基于 Bevy + FFmpeg 的本地视频播放器（MVP）。
//!
//! 部分方法（媒体探测、统计字段）为后续 V1 预留，MVP 暂未全部使用。
#![allow(dead_code)]

mod app;
mod audio;
mod media;
mod playback;
mod ui;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use bevy::log::{Level, LogPlugin};
use bevy::prelude::*;
use bevy::window::{MonitorSelection, WindowMode, WindowPlugin};

use app::{Player, PlayerCommand, PlayerPlugin};
use media::timebase::format_duration;
use playback::PlaybackSession;

#[derive(Resource)]
struct StartupFile(Option<PathBuf>);

#[derive(Resource)]
struct StartupWindow {
    fullscreen: bool,
}

fn main() {
    ffmpeg_next::init().expect("failed to initialize ffmpeg");

    let mut path: Option<PathBuf> = None;
    let mut info_only = false;
    let mut selftest = false;
    let mut volume = 0.8f32;
    let mut fullscreen = false;

    let args: Vec<String> = std::env::args().collect();
    let mut index = 1;
    while index < args.len() {
        match args[index].as_str() {
            "--info" => info_only = true,
            "--selftest" => selftest = true,
            "--fullscreen" => fullscreen = true,
            "--volume" => {
                index += 1;
                if let Some(value) = args.get(index) {
                    match value.parse::<f32>() {
                        Ok(value) => volume = value.clamp(0.0, 1.0),
                        Err(_) => {
                            eprintln!("--volume 需要 0..1 之间的数字");
                            std::process::exit(2);
                        }
                    }
                }
            }
            "--speed" => {
                // MVP 固定 1×，接受参数但忽略
                index += 1;
            }
            "--help" | "-h" => {
                print_help();
                return;
            }
            other => path = Some(PathBuf::from(other)),
        }
        index += 1;
    }

    if info_only {
        match path {
            Some(path) => match media::Demuxer::open(&path) {
                Ok((_, info)) => {
                    print_info(&info);
                    return;
                }
                Err(error) => {
                    eprintln!("{error}");
                    std::process::exit(1);
                }
            },
            None => {
                eprintln!("--info 需要指定文件路径");
                std::process::exit(2);
            }
        }
    }

    if selftest {
        match path {
            Some(path) => run_selftest(&path),
            None => {
                eprintln!("--selftest 需要指定文件路径");
                std::process::exit(2);
            }
        }
        return;
    }

    let mut player = Player::default();
    player.volume = volume;

    let mut application = App::new();
    application
        .add_plugins(
            DefaultPlugins
                .set(LogPlugin {
                    filter: "wgpu_core=warn,wgpu_hal=warn,naga=warn,icu_provider=off".into(),
                    level: Level::INFO,
                    ..default()
                })
                .set(WindowPlugin {
                    primary_window: Some(Window {
                        title: "rplayer".into(),
                        resolution: (1280, 720).into(),
                        ..default()
                    }),
                    ..default()
                }),
        )
        .add_plugins(PlayerPlugin)
        .insert_resource(player)
        .insert_resource(StartupFile(path))
        .insert_resource(StartupWindow { fullscreen })
        .add_systems(Update, (startup_open, startup_window).chain())
        .run();
}

fn startup_open(
    mut writer: MessageWriter<PlayerCommand>,
    startup: Res<StartupFile>,
    mut done: Local<bool>,
) {
    if *done {
        return;
    }
    *done = true;
    if let Some(path) = &startup.0 {
        writer.write(PlayerCommand::OpenFile(path.clone()));
    }
}

fn startup_window(
    startup: Res<StartupWindow>,
    mut windows: Query<&mut Window, With<bevy::window::PrimaryWindow>>,
    mut done: Local<bool>,
) {
    if *done {
        return;
    }
    *done = true;
    if !startup.fullscreen {
        return;
    }
    if let Ok(mut window) = windows.single_mut() {
        window.mode = WindowMode::BorderlessFullscreen(MonitorSelection::Current);
    }
}

fn print_info(info: &media::MediaInfo) {
    println!("File: {}", info.path.display());
    println!("Format: {}", info.format);
    let duration = info
        .duration
        .map(format_duration)
        .unwrap_or_else(|| "--:--".to_string());
    println!("Duration: {duration}");
    println!(
        "Video: {} {}x{} {}",
        info.video.codec,
        info.video.width,
        info.video.height,
        info.video
            .fps
            .map(|fps| format!("{fps:.3} fps"))
            .unwrap_or_else(|| "fps 未知".to_string())
    );
    if let Some(audio) = &info.audio {
        println!(
            "Audio: {} {} Hz {} ch",
            audio.codec, audio.sample_rate, audio.channels
        );
    }
    if let Some(bitrate) = info.bitrate {
        println!("Bitrate: {:.1} Mbps", bitrate as f64 / 1_000_000.0);
    }
}

fn print_help() {
    println!(
        "rplayer [OPTIONS] [FILE]\n\
         \n\
         Options:\n\
         \x20 --volume <0..1>     初始音量\n\
         \x20 --fullscreen        以全屏启动\n\
         \x20 --speed <0.25..4>   MVP 固定 1.0（参数保留）\n\
         \x20 --info              打印媒体信息后退出\n\
         \n\
         Keys:\n\
         \x20 Space          播放 / 暂停\n\
         \x20 Left / Right   后退 / 前进 5 秒\n\
         \x20 Up / Down      音量 ±5%\n\
         \x20 M              静音\n\
         \x20 F / F11        全屏切换\n\
         \x20 Ctrl+O         打开文件对话框\n"
    );
}

fn run_selftest(path: &std::path::Path) {
    let mut session = match PlaybackSession::open(path) {
        Ok(session) => session,
        Err(error) => {
            eprintln!("selftest: open failed: {error}");
            std::process::exit(1);
        }
    };
    println!(
        "selftest: opened {}x{} duration={:?} has_audio={}",
        session.info.video.width,
        session.info.video.height,
        session.info.duration,
        session.has_audio
    );

    session.start();
    let Some(first) = wait_first_frame(&session, Duration::from_secs(5)) else {
        eprintln!("selftest: no first frame");
        std::process::exit(1);
    };
    println!(
        "selftest: first frame gen={} pts={:?}",
        first.generation, first.pts
    );

    let target = Duration::from_secs(3);
    session.seek(target);
    std::thread::sleep(Duration::from_millis(200));
    session.start();

    let deadline = Instant::now() + Duration::from_secs(6);
    let mut seek_frame = None;
    while Instant::now() < deadline {
        let _ = session.drain_status();
        while let Some(frame) = session.try_recv_frame() {
            if frame.generation > first.generation
                && frame.pts + Duration::from_millis(250) >= target
            {
                seek_frame = Some(frame);
                break;
            }
        }
        if seek_frame.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let Some(seek_frame) = seek_frame else {
        eprintln!("selftest: no frame after seek");
        std::process::exit(1);
    };
    println!(
        "selftest: seek frame gen={} pts={:?}",
        seek_frame.generation, seek_frame.pts
    );

    session.set_paused(true);
    std::thread::sleep(Duration::from_millis(300));
    let pause_start = session.clock.now();
    std::thread::sleep(Duration::from_millis(300));
    let pause_end = session.clock.now();
    let drift = pause_end.saturating_sub(pause_start);
    println!("selftest: paused clock drift={drift:?}");
    if drift > Duration::from_millis(50) {
        eprintln!("selftest: clock advanced while paused");
        std::process::exit(1);
    }
    session.set_paused(false);

    session.set_volume(0.3);
    std::thread::sleep(Duration::from_millis(200));
    println!("selftest: clock after resume={:?}", session.clock.now());

    session.shutdown();

    let second = match PlaybackSession::open(path) {
        Ok(session) => session,
        Err(error) => {
            eprintln!("selftest: reopen failed: {error}");
            std::process::exit(1);
        }
    };
    second.start();
    let Some(frame) = wait_first_frame(&second, Duration::from_secs(5)) else {
        eprintln!("selftest: no frame after reopen");
        std::process::exit(1);
    };
    println!("selftest: reopen OK pts={:?}", frame.pts);
    second.shutdown();

    println!("selftest: OK");
}

fn wait_first_frame(session: &PlaybackSession, timeout: Duration) -> Option<media::DecodedFrame> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        let _ = session.drain_status();
        if let Some(frame) = session.try_recv_frame() {
            return Some(frame);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    None
}
