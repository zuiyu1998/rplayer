# rplayer

一个用 Rust 编写的本地视频播放器：**Bevy** 负责窗口、渲染与 UI，**FFmpeg** 负责解复用与解码，**cpal** 输出音频，**rfd** 提供文件对话框。

MVP 已实现：打开文件（命令行 / 拖放 / `Ctrl+O`）、播放/暂停、seek、音量/静音、全屏、切换文件、结束与错误状态。

界面中文使用内嵌的 **Noto Sans CJK SC**（OFL 1.1，`assets/fonts/`），不依赖系统字体。

## 快速开始

```bash
# 1) 准备 FFmpeg 9.1 开发库（BtbN LGPL shared），解压到 third_party/ffmpeg/
#    .cargo/config.toml 中 FFMPEG_DIR 已指向该目录；详见 docs/development.md
# 2) 构建（首次需联网 cargo fetch）
cargo build --offline
# 3) 播放
cargo run --offline -- path/to/video.mp4
# 4) 自检（打开 / seek / 暂停时钟 / 会话重建）
cargo run --offline -- --selftest path/to/video.mp4
```

工具链由 `rust-toolchain.toml` 锁定为 Rust 1.97.1，Bevy 0.20.1 需要该版本。

## 键位

| 键 | 功能 |
| --- | --- |
| `Space` / 单击画面 | 播放 / 暂停 |
| `←` / `→` | 后退 / 前进 5 s |
| 单击进度条 | 跳到对应位置 |
| `↑` / `↓` | 音量 ±5% |
| `M` | 静音 |
| `F` / `F11` | 全屏切换 |
| `Ctrl+O` | 打开文件对话框 |

## 命令行

```text
rplayer [OPTIONS] [FILE]
  --volume <0..1>   初始音量
  --fullscreen      全屏启动
  --info            打印媒体信息后退出
  --selftest        播放链路自检后退出（隐藏选项，用于验证）
```

## 文档

- [docs/README.md](docs/README.md)：文档索引
- [产品设计](docs/product-design.md) · [MVP 实现方案](docs/mvp-design.md) · [架构说明](docs/architecture.md) · [开发指南](docs/development.md)

## 已知限制

MVP 尚未实现：进度条拖动预览、F3 调试浮层、SAR/DAR（非 1:1 像素宽高比素材会变形）、旋转/色彩元数据、硬件解码、字幕、网络流、多音轨、倍速。完整清单与实现状态见 [MVP 实现方案 §15](docs/mvp-design.md)。
