# 开发指南

## 环境要求

- **Rust 1.97.1**：仓库根目录的 `rust-toolchain.toml` 锁定该版本，`cargo` 会自动安装/切换，无需手动 `rustup update`。
- MSVC 工具链（Windows）：当前开发与验收平台是 Windows + MSVC。
- **FFmpeg 9.1 开发库**（`ffmpeg-next` 需要 `libavformat`/`libavcodec`/`libswresample`/`libswscale`）。
  本仓库约定放在 `third_party/ffmpeg/ffmpeg-n9.1-latest-win64-lgpl-shared-9.1/`，由 `.cargo/config.toml` 中的
  `FFMPEG_DIR` 指向；该目录被 `.gitignore` 排除，新克隆需要按下方步骤自行准备。
- 检查版本：

```bash
rustc --version     # 1.97.1
cargo --version     # 1.97.1
```

## FFmpeg 开发库

### Windows（当前已验证）

使用 BtbN 的 FFmpeg 9.1 LGPL shared 构建（含 `include/`、`lib/`、`bin/`）：

```powershell
$url = "https://github.com/FFmpeg-Builds/FFmpeg-Builds/releases/download/latest/ffmpeg-n9.1-latest-win64-lgpl-shared-9.1.zip"
curl.exe -L --retry 5 -x "http://127.0.0.1:7890" -o third_party\ffmpeg\ffmpeg.zip $url   # 代理按需
tar -xf third_party\ffmpeg\ffmpeg.zip -C third_party\ffmpeg
Test-Path third_party\ffmpeg\ffmpeg-n9.1-latest-win64-lgpl-shared-9.1\include\libavformat\avformat.h
```

- `ffmpeg-sys-next` 通过 `FFMPEG_DIR` 找到 `include/` 与 `lib/`。
- `build.rs` 会把 `bin/*.dll` 复制到 `target/<profile>/`，因此 `cargo run` 不需要手动改 PATH；
  直接双击其它目录下的 exe 时，需要把 DLL 一起复制过去。
- 该构建是 **LGPL**；不要把 GPL 组件静态打包进发布产物。

### Linux / macOS（未在本仓库验证）

```bash
# Linux
sudo apt install libavformat-dev libavcodec-dev libswscale-dev libswresample-dev
# macOS
brew install ffmpeg
```

`pkg-config` 能找到上述库即可，不需要 `FFMPEG_DIR`。

### 音频与对话框

- `cpal` 在 Linux 上需要 ALSA 开发库（`libasound2-dev`）。
- `rfd` 在 Linux 上默认走 xdg-desktop-portal；没有门户时可改用 `gtk3` 特性。
- Windows/macOS 上两者使用系统原生实现，无额外依赖。

## 常用命令

以下命令均在仓库根目录执行。依赖已缓存时可加 `--offline`。

| 目的 | 命令 |
| --- | --- |
| 编译（debug） | `cargo build --offline` |
| 编译（release） | `cargo build --offline --release` |
| 运行并打开视频 | `cargo run --offline -- path/to/video.mp4` |
| 打印媒体信息后退出 | `cargo run --offline -- --info path/to/video.mp4` |
| 播放链路自检 | `cargo run --offline -- --selftest path/to/video.mp4` |
| 全屏启动 | `cargo run --offline -- --fullscreen path/to/video.mp4` |
| 单元测试 | `cargo test --offline` |
| 格式化 | `cargo fmt` |
| 静态检查 | `cargo clippy --offline --all-targets` |
| 生成文档 | `cargo doc --no-deps --open` |

`--selftest` 会依次验证：打开文件 → 首帧 → seek 后新代次帧 → 暂停时时钟不前进 → 音量设置 →
关闭会话 → 重新打开；任何一步失败都会以非零退出码结束，适合接入 CI 或提交前自检。

首次构建需要网络拉取依赖：

```powershell
$env:HTTPS_PROXY = "http://127.0.0.1:7890"   # 按需
cargo fetch
```

## 生成测试素材

LGPL 构建不含 `libx264`，用内置 `mpeg4` 编码器生成带音轨的样例：

```powershell
$ff = "third_party\ffmpeg\ffmpeg-n9.1-latest-win64-lgpl-shared-9.1\bin\ffmpeg.exe"
& $ff -y -f lavfi -i "testsrc2=size=1280x720:rate=30:duration=6" `
      -f lavfi -i "sine=frequency=440:sample_rate=48000:duration=6" `
      -c:v mpeg4 -q:v 3 -pix_fmt yuv420p -c:a aac -shortest .setup\sample.mp4
```

## 目录结构

```text
rplayer/
├── Cargo.toml            # 依赖（bevy / ffmpeg-next / cpal / rfd / crossbeam-channel / ringbuf）
├── Cargo.lock            # 依赖锁定，应提交
├── rust-toolchain.toml   # 锁定 Rust 1.97.1
├── build.rs              # 复制 FFmpeg DLL 到 target
├── .cargo/config.toml    # FFMPEG_DIR
├── assets/fonts/         # Noto Sans CJK SC（OFL），通过 include_bytes! 内嵌进二进制
├── src/
│   ├── main.rs           # 参数解析、--info / --selftest、Bevy App 组装
│   ├── app.rs            # 资源、消息、打开/切换、呈现与结束检测
│   ├── ui.rs             # 控制栏、错误/空状态、等比适配、鼠标交互
│   ├── audio.rs          # cpal 输出、环形缓冲、音量、暂停
│   ├── media/            # 不依赖 Bevy 的 FFmpeg 封装
│   └── playback/         # 三线程管线、主时钟、seek
├── docs/
└── third_party/          # 本地 FFmpeg SDK（git 忽略）
```

## 设计约定

- 媒体层（`media/`）不依赖 Bevy，可在无窗口环境测试。
- 解码线程不阻塞主线程；跨线程数据全部通过有界 channel / 无锁环形缓冲传递。
- 新增依赖时同步更新 [架构说明](architecture.md) 的依赖记录表。

## 已知环境注意

- `Cargo.toml` 启用了 Bevy 的 `complex_script_segmentation` 特性：不启用时中文 UI 的文本布局每帧都会向 stderr 打印 ICU4X 警告。
- Bevy 默认的 `WinitSettings` 在窗口失焦后会降为低功耗更新模式，播放会卡住；本项目显式使用 `UpdateMode::Continuous`。
- 仓库内的 `third_party/` 与 `target/` 均不提交；`Cargo.lock` 应提交。

## 提交约定

- 提交信息使用祈使句简述改动，例如 `add playback pipeline`。
- 单次提交聚焦一件事；格式化与逻辑改动尽量分开。
- 不要提交 `target/`、`third_party/`、`.setup/` 等构建/临时产物。
