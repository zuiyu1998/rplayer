# 架构说明

> MVP 已实现并可运行；实现状态、与设计的偏差见 [MVP 实现方案 §15](mvp-design.md)。

## 目标

`rplayer` 是一个用 Rust 实现的桌面播放器：Bevy 负责窗口、渲染与 UI，FFmpeg（经 `ffmpeg-next`）负责解复用、解码与音视频转换，音频由 `cpal` 输出。功能范围见 [产品设计文档](product-design.md)，MVP 的代码结构、线程模型与实施顺序见 [MVP 实现方案](mvp-design.md)。

## 当前结构

```text
src/
├── main.rs          # 参数解析、--info / --selftest、Bevy App 组装
├── app.rs           # 资源与消息、打开/切换文件、呈现与结束检测
├── ui.rs            # 控制栏、错误/空状态、等比适配、鼠标交互
├── audio.rs         # cpal 输出：环形缓冲、音量、暂停、音频控制线程
├── media/           # FFmpeg 封装（不依赖 Bevy）
│   ├── demuxer.rs   # 打开/探测、读 packet、seek
│   ├── video.rs     # 视频解码 + swscale → RGBA
│   ├── audio.rs     # 音频解码 + swresample → 设备格式
│   ├── timebase.rs  # PTS/时长/帧率换算与格式化
│   └── mod.rs       # MediaInfo / MediaError
└── playback/
    ├── mod.rs       # 三线程管线、会话生命周期、命令与状态
    └── clock.rs     # 音频主时钟
```

依赖保持单向：`ui`/`app` → `playback` → `media`；`audio` 通过 `MasterClock` 与命令通道接入播放内核。`media` 层不依赖 Bevy，便于单元测试。

线程约定：1 个 demux 线程（唯一持有文件与 seek 状态）+ 视频/音频各 1 个解码线程 + cpal 回调线程 + 1 个音频控制线程（持有 `cpal::Stream`）；主线程（Bevy `Update`）只做取帧与交互，永不阻塞。

## 设计约定

- 错误处理优先使用 `Result`，避免 `unwrap`/`expect` 出现在非测试代码中。
- 公共类型与函数补充文档注释（`///`），`cargo doc` 应无警告。
- 时间、采样率等数值统一使用显式单位命名或类型，避免裸 `u64` 混用。
- 新增依赖前先确认是否可以用标准库解决；引入后在下表记录用途与版本。
- 解码线程、音频回调不得阻塞主线程；跨线程数据一律走有界队列或 channel。

### 依赖记录

| crate | 版本 | 状态 | 用途 |
| --- | --- | --- | --- |
| `bevy` | 0.20.1 | 已接入 | 窗口、渲染、UI、输入；启用 `2d`/`ui`/`default_font`/`multi_threaded`/`complex_script_segmentation` |
| `ffmpeg-next` / `ffmpeg-sys-next` | 9.1.0 / 9.1.1 | 已接入 | FFmpeg 解复用/解码/缩放/重采样；需 FFmpeg 9.1 开发库 |
| `cpal` | 0.18.2 | 已接入 | 音频输出（PCM 推送、播放游标即主时钟） |
| `rfd` | 0.18.0 | 已接入 | 系统原生文件对话框（`Ctrl+O`） |
| `crossbeam-channel` | 0.5.17 | 已接入 | 有界队列：命令、packet、帧、状态 |
| `ringbuf` | 0.4.8 | 已接入 | 音频环形缓冲（无锁 SPSC），供 cpal 回调取数 |
| `thiserror` | 2.0.21 | 已接入 | `MediaError` 类型 |
| `tracing` | 0.1.44 | 已接入 | 结构化日志（配合 `bevy_log`） |
| `anyhow` | 1.0.105 | 已接入 | 预留的应用层错误传播 |

精确版本以 `Cargo.lock` 为准。
