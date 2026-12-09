# rplayer 文档

本目录集中存放 rplayer 项目的设计、开发与使用文档。代码之外的说明一律放在这里，避免散落在仓库根目录。

## 文档索引

| 文档 | 内容 |
| --- | --- |
| [product-design.md](product-design.md) | 产品定位、功能范围、技术方案与里程碑 |
| [mvp-design.md](mvp-design.md) | MVP 范围裁定、代码结构、核心流程与实施顺序 |
| [architecture.md](architecture.md) | 项目结构、模块划分与设计约定 |
| [development.md](development.md) | 环境要求、构建、运行与测试 |

## 约定

- 文件名使用小写英文短横线（kebab-case），例如 `playback-pipeline.md`。
- 每个文档开头用一级标题写明主题，正文从二级标题开始组织。
- 新增文档时同步更新上表的索引。
- 文档中的命令以仓库根目录为工作目录。

## 项目概况

- 语言：Rust（edition 2024，工具链由 `rust-toolchain.toml` 锁定为 1.97.1）
- 包名：`rplayer`，当前版本 `0.1.0`
- 入口：`src/main.rs`
- 定位：基于 **Bevy**（窗口/渲染/UI）与 **FFmpeg**（解复用/解码）的桌面播放器，音频输出用 `cpal`，文件对话框用 `rfd`
- 界面字体：内嵌 **Noto Sans CJK SC**（OFL 1.1，`assets/fonts/`），保证中文不依赖系统字体
- 当前状态：**MVP 已实现并可本机播放**（打开、播放/暂停、seek、音量/静音、全屏、Ctrl+O、切换文件、错误提示）。
  实现状态与已知限制见 [MVP 实现方案 §15](mvp-design.md)，环境与构建步骤见 [开发指南](development.md)

## 快速开始

```bash
# 1) 准备 FFmpeg 9.1 开发库（BtbN LGPL shared，解压到 third_party/ffmpeg/）
#    .cargo/config.toml 已把 FFMPEG_DIR 指向该目录
# 2) 构建与运行
cargo build --offline
cargo run --offline -- path/to/video.mp4

# 3) 自检（媒体链路、seek、暂停时钟、会话重建）
cargo run --offline -- --selftest path/to/video.mp4
```

> 首次构建需要网络拉取依赖：`cargo fetch`（可用本机代理 `127.0.0.1:7890`）。
> 运行期 FFmpeg 的 DLL 由 `build.rs` 自动复制到可执行文件目录。

