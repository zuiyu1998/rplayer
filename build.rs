//! 构建脚本：把 FFmpeg 运行期 DLL 复制到可执行文件目录，避免手动改 PATH。

use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-env-changed=FFMPEG_DIR");

    let Ok(ffmpeg_dir) = env::var("FFMPEG_DIR") else {
        return;
    };
    let ffmpeg_dir = PathBuf::from(ffmpeg_dir);
    let bin = ffmpeg_dir.join("bin");
    if !bin.is_dir() {
        return;
    }

    let Ok(profile_dir) = env::var("OUT_DIR") else {
        return;
    };
    // OUT_DIR = target/<profile>/build/rplayer-<hash>/out
    let mut profile_dir = PathBuf::from(profile_dir);
    for _ in 0..3 {
        profile_dir.pop();
    }

    let Ok(entries) = fs::read_dir(&bin) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("dll") {
            let Some(name) = path.file_name() else {
                continue;
            };
            let dst = profile_dir.join(name);
            let _ = fs::copy(&path, &dst);
        }
    }

    // 记录一个标记文件，便于排查构建脚本是否真的运行过
    let _ = fs::write(profile_dir.join(".ffmpeg-dlls-copied"), b"ok");
}
