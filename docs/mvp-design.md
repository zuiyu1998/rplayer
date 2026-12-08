# MVP 实现方案

| 项目 | 内容 |
| --- | --- |
| 文档状态 | v1.0（MVP 范围已裁定） |
| 最后更新 | 2026-12-07 |
| 对应里程碑 | M0 – M4（见 §11） |
| 关联文档 | [产品设计](product-design.md) · [架构说明](architecture.md) · [开发指南](development.md) |

本文回答三个问题：**MVP 到底做什么**、**代码怎么切**、**先做哪一步**。产品层面的定位与功能愿景见 [产品设计文档](product-design.md)，本文只负责把 MVP 收敛成可执行方案。

## 1. 结论摘要

1. **MVP = 能稳定看完一部 1080p30 本地视频**：打开（命令行/拖放/对话框）、播放暂停、拖动进度、音量静音、全屏、结束与错误状态正确，音画偏差 < 40 ms。
2. **渲染先用 CPU `swscale` 转 RGBA 再上传纹理**，把 GPU YUV 着色器留给 V1——先要正确，再要省带宽。
3. **线程模型固定为三线程 + 一个回调**：demux 线程（唯一读文件/seek 者）、视频解码线程、音频解码线程，加 cpal 音频回调。队列全部有界，代际号（generation）负责丢弃 seek 遗留帧。
4. **不引入 `clap`、播放列表、字幕、硬解、记忆设置**；`--info` 承担"看媒体信息"的需求，替代 MVP 内的图形信息面板。
5. **顺序：先证明能链接 FFmpeg（M0），再出首帧（M1），再出声（M2），最后才是交互（M3）**。音画同步是最容易返工的部分，必须排在 UI 之前。

## 2. MVP 范围

### 2.1 目标与非目标

**目标**：一个"看得完"的播放器。能打开常见格式、画面不花、声音不炸、拖动进度后 1 秒内恢复同步、窗口全屏正常、出错有明确提示。

**非目标**：格式覆盖竞赛、画质增强、低延迟直播、跨平台发布。MVP 只在 Windows 上验收，其他平台保证"能编译"即可。

### 2.2 必做清单与验收标准

| # | 功能 | 行为 | 验收标准 |
| --- | --- | --- | --- |
| 1 | 打开文件 | `rplayer file.mp4`、拖入窗口、`Ctrl+O` 对话框 | 三种入口走同一段加载逻辑；打不开时 2 s 内给出可读错误 |
| 2 | 播放 / 暂停 | `Space`、点击画面 | 暂停后画面冻结、声音立即停止；再按恢复且不重复丢帧 |
| 3 | 进度与 seek | 进度条拖动、`←/→` 拖动 5 s | 松开后 ≤ 300 ms 出画面；音频从新位置连续播放，无旧位置残音 |
| 4 | 音量 / 静音 | `↑/↓`、`M` | 音量 0–100% 线性可调，静音不丢时钟 |
| 5 | 全屏 | `F` / `F11` / 双击画面 | 切换后画面等比铺满、UI 仍可操作 |
| 6 | 画面适配 | 等比适应窗口，黑边填充 | 窗口任意缩放不变形、不拉伸 |
| 7 | 时间显示 | 当前时间 / 总时长 | 与 FFmpeg 报告的时长一致（±1 s），结束时停在末尾 |
| 8 | 结束状态 | 播完停在最后一帧 | 可拖动回任意位置继续播放 |
| 9 | 错误提示 | 解码失败、文件损坏、无音频设备 | 不 panic；画面中央显示原因 + 可重试入口 |
| 10 | 音画同步 | 音频主时钟 | 30 min 连续播放偏差 < 40 ms；seek 后 1 s 内收敛 |
| 11 | 媒体信息 | `--info` 打印后退出 | 容器、时长、编解码器、分辨率、fps、采样率、比特率齐全 |
| 12 | 切换文件 | 播放中再次打开（`Ctrl+O` / 拖放）替换当前文件 | 旧音频立即停止、不叠加；新文件 ≤1.5 s 出首帧并自动播放；连续切换 20 次线程与内存回到单会话基线 |

### 2.3 本次裁定：相对产品文档的调整

相对产品设计文档 §4.1 原先的 P0 列表，MVP 做如下收窄（产品文档已按本文同步更新），理由：先锁同步与 seek，UI 表面越少越稳：

| 项目 | 裁定 | 理由 |
| --- | --- | --- |
| 倍速播放 | 移到 V1 | 需要重配重采样器并引入新的时钟系数，与音画同步强耦合；MVP 只做 1× |
| 缩放模式切换（拉伸/原始） | 移到 V1 | 等比适应已覆盖 99% 场景，模式切换只是显示参数 |
| 图形化信息面板 | 由 `--info` 替代 | 同样的数据不必再做一层 UI |
| 记忆音量/窗口/目录 | 移到 V1 | 属体验增强，不影响"看得完" |

保留在 MVP 的：命令行/拖放/对话框三种打开方式、播放中切换文件、播放暂停、seek、音量静音、全屏、等比适配、时间显示、结束与错误状态、`--info`。

### 2.4 素材与格式基线

- 验收素材：H.264 + AAC 的 MP4、H.264 + AAC 的 MKV、VP9 + Opus 的 WebM，各一段 1080p30、≥ 10 min。
- 附带一段无音轨的视频（验证时钟退化路径）和一段 48 kHz/44.1 kHz 音频的素材（验证重采样）。
- 支持容器以 FFmpeg 编译进来的为准；不承诺列表之外的格式。

## 3. 总体设计

### 3.1 线程与通信

```text
┌──────────────┐  packets   ┌───────────────┐  frames   ┌──────────────────┐
│ demux 线程    │──────────► │ 视频解码线程   │─────────► │ Bevy 主线程       │
│ (唯一读文件)  │            └───────────────┘  (有界)   │ Update 取帧上纹理 │
│              │  packets   ┌───────────────┐  PCM     └──────────────────┘
│              │──────────► │ 音频解码线程   │────────► 环形缓冲 ──► cpal 回调
└──────────────┘            └───────────────┘            （主时钟）
      ▲                            ▲
      └──────── Command（seek/暂停/退出）──────────┘
```

规则：

1. **只有 demux 线程持有 `Demuxer`**（文件句柄与 seek 状态），其他线程不得直接 seek。
2. 队列全部有界：packet 队列 64 个包/路，视频帧队列 8–12 帧，音频环形缓冲 300 ms。
3. 主线程与音频回调**不允许阻塞**；回调内不分配内存、不加锁。
4. 每次 seek 由 demux 线程递增 `generation`，解码与呈现侧丢弃旧代次的数据，避免"seek 后闪回旧画面"。
5. 时钟只有两个写者：控制命令设置基准（seek/暂停/恢复），音频回调推进已播放样本数。

### 3.2 模块结构

```text
src/
├── main.rs              # 手写参数解析、--info 分支、构建 App
├── app.rs               # 插件注册、全局状态、事件定义
├── media/
│   ├── mod.rs           # MediaError、MediaInfo
│   ├── demuxer.rs       # 打开/探测/读包/seek（ffmpeg-next）
│   ├── video.rs         # 视频解码 + swscale → RGBA
│   ├── audio.rs         # 音频解码 + swresample → f32 立体声
│   └── timebase.rs      # Rational/time_base 与 Duration 互转
├── playback/
│   ├── mod.rs           # PlaybackSession、Command、状态
│   ├── pipeline.rs      # 三线程编排、队列、generation 管理
│   ├── clock.rs         # MasterClock
│   └── seek.rs          # seek 目标钳制与关键帧对齐
├── audio/
│   └── sink.rs          # cpal 设备选择、回调、环形缓冲、音量
└── ui/
    ├── mod.rs           # UI 插件
    ├── video.rs         # 视频 Sprite、等比适配
    ├── controls.rs      # 进度条、按钮、时间文本
    └── overlay.rs       # 错误/空状态/调试浮层
```

依赖方向：`ui`、`app` → `playback` → `media`；`audio` 只依赖 `playback::clock`；`media` 不依赖 Bevy。**`media` 层的可单测性是硬要求**。

### 3.3 状态机

```text
Idle ──OpenFile──► Opening ──Ok──► Playing ⇄ Paused
                      │              │
                      └───Err──► Error│ EOF
                                      ▼
                                   Ended ──OpenFile──► Opening
```

规则：

1. **任意状态**（`Idle`/`Paused`/`Playing`/`Ended`/`Error`）收到 `OpenFile`：先销毁旧会话，再进入 `Opening`。
2. `Opening` 成功：首帧就绪后进入 `Playing`；失败：进入 `Error`，保留路径供重试；`Opening` 期间的新打开请求忽略（MVP）。
3. `Playing` ⇄ `Paused` 只由用户操作触发；`Paused` 下 seek 仍保持 `Paused`，`Playing` 下 seek 保持 `Playing`。
4. `EOF` → `Ended`（停在最后一帧）；`Ended` 下 seek → `Playing`。
5. `Error` 下"重试" = 用记录的路径重新发起 `OpenFile`。

| 状态 | 允许的操作 | 说明 |
| --- | --- | --- |
| `Idle` | 打开文件 | 空状态提示"拖入视频或 Ctrl+O" |
| `Opening` | 忽略新的打开请求（MVP） | 在独立线程打开；UI 显示 loading，不阻塞渲染；期间不产生声音 |
| `Paused` | 播放、seek、音量、切换文件、关闭 | 首帧已上屏；时钟冻结 |
| `Playing` | 暂停、seek、音量、全屏、切换文件 | 音频回调推进时钟 |
| `Ended` | seek、重新播放、切换文件 | 停在最后一帧 |
| `Error(msg)` | 重试（重新打开该路径）、切换文件 | 保留错误文案与路径 |

**打开成功后自动播放**：不经过 `Paused` 中间态。首帧解码完成、上屏、时钟锚定到首帧 PTS 后，主线程同时启动时钟与音频（`AudioSink::resume()`），保证首帧即同步；`Paused` 只由用户操作触发。

**切换文件采用替换式**：先完整关闭旧会话（停音频、`Shutdown` + join 线程、drop 资源），再进入 `Opening`。这样任意时刻至多一个会话、一个音频设备流。`Opening` 期间的新请求直接忽略（MVP 取舍，见 §5.1.1）。

### 3.4 关键不变量

- 任意时刻至多一个 `PlaybackSession` 存活。
- 打开新文件（含播放中切换）必须先销毁旧会话，不允许两个会话并存。
- 视频纹理尺寸只在会话建立时创建一次；尺寸变化即视为新会话。
- 呈现的帧必须满足：`generation == current_generation` 且 `pts <= clock.now() + 15 ms`。
- 音频回调每次只能从环形缓冲取数或补静音，二者总量必须等于设备请求的帧数。
- 所有跨线程数据都是拥有所有权的值（`Vec<u8>`/`Vec<f32>`），不传 FFmpeg 裸指针。

## 4. 接口设计

> 以下为设计示意（非最终编译单元），字段与方法在实现时可调整，但职责边界应保持。

### 4.1 媒体层（不依赖 Bevy）

```rust
pub struct MediaInfo {
    pub path: PathBuf,
    pub format: String,                 // "mov,mp4,m4a,..."
    pub duration: Option<Duration>,
    pub bitrate: Option<u64>,
    pub video: VideoInfo,               // 必有（MVP 不放纯音频）
    pub audio: Option<AudioInfo>,
}

pub struct VideoInfo { pub codec: String, pub width: u32, pub height: u32, pub fps: Option<f64> }
pub struct AudioInfo { pub codec: String, pub sample_rate: u32, pub channels: u16 }

pub struct Demuxer { /* format::context::Input + 选定的两路 stream */ }

impl Demuxer {
    pub fn open(path: &Path) -> Result<(Self, MediaInfo), MediaError>;
    pub fn next_packet(&mut self) -> Result<Option<Packet>, MediaError>; // None = EOF
    pub fn seek(&mut self, target: Duration) -> Result<(), MediaError>;
}

pub struct VideoDecoder { /* 解码器 + sws::Context + 复用缓冲 */ }
impl VideoDecoder {
    pub fn send(&mut self, packet: &Packet) -> Result<(), MediaError>;
    pub fn receive(&mut self) -> Result<Option<DecodedFrame>, MediaError>; // Ok(None) = 需要更多包
    pub fn flush(&mut self);
}

pub struct DecodedFrame {
    pub pts: Duration,
    pub generation: u64,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,                  // 行紧密排列（已处理 stride）
}

pub struct AudioChunk {
    pub pts: Duration,
    pub generation: u64,
    pub samples: Vec<f32>,              // 交错立体声，设备采样率
}
```

错误类型：

```rust
#[derive(Debug, thiserror::Error)]
pub enum MediaError {
    #[error("无法打开文件：{0}")] Open(String),
    #[error("没有视频轨：{0}")] NoVideo(String),
    #[error("不支持的解码器：{0}")] UnsupportedCodec(String),
    #[error("解码失败：{0}")] Decode(String),
    #[error("跳转失败：{0}")] Seek(String),
    #[error("音频设备不可用：{0}")] Audio(String),
    #[error("内部错误：{0}")] Internal(String),
}
```

### 4.2 播放内核

```rust
pub enum Command { Pause, Resume, Seek(Duration), Shutdown }

pub struct PlaybackSession {
    pub info: MediaInfo,
    pub cmd_tx: Sender<Command>,        // 发给 demux 线程
    pub frame_rx: Receiver<DecodedFrame>,
    pub clock: Arc<MasterClock>,
    pub audio: Option<Arc<AudioSink>>,
    pub handle: JoinHandle<()>,         // pipeline 汇总线程（或三个 JoinHandle）
}

pub struct MasterClock {
    base_media: AtomicU64,              // 基准媒体时间（微秒）
    played_frames: AtomicU64,           // 已播放输出帧数
    device_rate: AtomicU32,
    paused: AtomicBool,
    running: AtomicBool,
}

impl MasterClock {
    pub fn now(&self) -> Duration;      // base + played/device_rate，暂停时取冻结值
    pub fn anchor(&self, media_time: Duration); // seek/恢复时重设基准
    pub fn add_played(&self, frames: u64);
    pub fn set_paused(&self, paused: bool);
}
```

### 4.3 音频输出

```rust
pub struct AudioSink {                  // 主线程持有（Arc），负责设备控制
    volume: Arc<AtomicU32>,             // f32 的位表示
    clock: Arc<MasterClock>,
    clear_flag: Arc<AtomicBool>,        // seek 时通知回调丢弃残留数据
    _stream: cpal::Stream,              // 必须持有，否则回调停止
}

pub struct AudioWriter {                // 移交给音频解码线程，唯一写者
    producer: HeapProducer<f32>,        // 环形缓冲写端
}

impl AudioSink {
    pub fn open(clock: Arc<MasterClock>, preferred: Option<&str>) -> Result<Self, MediaError>;
    pub fn writer(&self) -> AudioWriter;   // 仅在建立管线时调用一次
    pub fn pause(&self);                   // StreamTrait::pause
    pub fn resume(&self);                  // StreamTrait::play
    pub fn set_volume(&self, v: f32);
    pub fn clear(&self);                   // seek：置 clear_flag，由回调清空
}

impl AudioWriter {
    pub fn push(&mut self, samples: &[f32]) -> usize; // 返回实际写入量
    pub fn free_capacity(&self) -> usize;             // 背压依据
}
```

### 4.4 Bevy 侧资源与系统

```rust
#[derive(Resource)] struct Player {
    session: Option<PlaybackSession>,
    state: PlayerState,                 // 复用 §3.3 枚举
    info: Option<MediaInfo>,
    pending_open: bool,
}

#[derive(Resource)] struct VideoSurface { image: Handle<Image>, size: (u32, u32) }

#[derive(Event)] enum PlayerEvent {
    OpenFile(PathBuf),
    TogglePause,
    SeekBy(f64),
    SeekTo(Duration),
    SetVolume(f32),
    ToggleMute,
    ToggleFullscreen,
}
```

| 系统 | 时机 | 职责 |
| --- | --- | --- |
| `poll_open_requests` | `Update` | 消费 `OpenFile`，开线程执行 `Demuxer::open`，回投 `Opened(Result)` |
| `drain_frames` | `Update` | 从 `frame_rx` 最多取帧到本地槽位，丢弃过期 `generation` |
| `present_frame` | `Update` | 选中 `pts <= clock + 15ms` 的最新帧，写入纹理 |
| `tick_playback` | `Update` | 处理 `Command`、检查 EOF、推进 `Ended` |
| `handle_input` | `Update` | 键鼠 → `PlayerEvent` |
| `update_controls` | `Update` | 进度条位置、时间文本、按钮状态 |
| `fit_video` | `Update` | 窗口变化时重算 Sprite 尺寸 |
| `debug_overlay` | `Update` | `F3` 时显示帧率、队列深度、丢帧、欠载、解码耗时 |

系统间用 `run_if(in_state(...))` 与显式顺序约束，避免"UI 比 session 先跑"的空指针式问题（Rust 里表现为 `Option` 为 `None`）。

## 5. 核心流程

### 5.1 打开文件

1. `OpenFile(path)` 事件进入 `poll_open_requests`，状态置 `Opening`。
2. 起一次性线程：`Demuxer::open` → `MediaInfo` → 选择音频设备 → 创建 `AudioSink` → 起三个线程 → 回投 `Session(Box<PlaybackSession>)`。
3. 主线程收到会话：创建/重建纹理（按视频分辨率），等待 demux/解码线程送达首帧。
4. 首帧上屏：`clock.anchor(first_frame.pts)` → 状态置 `Playing` → `AudioSink::resume()`（无音轨则跳过）→ 开始按 §5.2 呈现后续帧。
5. `--info` 分支在第 2 步后直接打印并退出，不创建窗口、不建音频流。

失败：任意阶段失败都回投 `Err(MediaError)`，状态置 `Error(msg)`，释放已建资源。

### 5.1.1 切换文件（替换式）

播放中再次打开文件（`Ctrl+O`、拖放；命令行启动的新进程相互独立，不在此列）按以下顺序执行，**不得在旧会话仍持有音频流时打开新会话**：

1. 收到 `OpenFile(new_path)`：若当前状态是 `Opening`，忽略该请求并在 UI 上不反馈（MVP）；否则继续。
2. **停旧**：`AudioSink::pause()` + `clear()`（立刻静音）→ 向管线发 `Command::Shutdown` → `join` 三个线程 → drop `PlaybackSession`（含 `cpal::Stream`）。demux 循环每读一个包检查一次关闭标志（或用带超时的 `select`），避免 `join` 被阻塞读取卡住。
3. **清旧**：清空帧队列与 packet 队列；记录旧分辨率，用于第 5 步判断纹理是否重建。
4. **开新**：按 §5.1 第 1–3 步执行，状态保持 `Opening`，期间画面显示 loading 覆盖层而不是旧帧（避免误以为已切换）。
5. **上新**：若新分辨率不同则按新尺寸重建 `Image`，否则复用同一纹理句柄；首帧上屏后自动播放（§5.1 第 4 步）。

失败路径：新文件打不开时旧会话已被销毁，状态置 `Error(msg)`，保留 `new_path` 供"重试"。**这是 MVP 的已知取舍**：V1 改为"先在新线程完成打开，成功后原子切换，失败保留当前播放"。

验收注意：连续切换 20 个文件后，线程数、音频设备流数量、内存都应回到单会话基线（对应 §10.3）。

### 5.2 播放与音画同步

- 音频回调每消耗 N 个输出帧，`clock.add_played(N)`；时钟 = 基准 + 已播帧/设备采样率。
- 主线程 `present_frame` 规则：
  1. 丢弃 `generation` 不匹配的帧；
  2. 取队列中 `pts <= clock + 15 ms` 的最后一帧（更早的直接丢，计 `dropped`）；
  3. 若该帧与当前纹理不同则上传；
  4. 若队列为空且 demux 已 EOF 且时钟超过时长 → `Ended`。
- 无音频轨：退化为系统单调时钟，基准取视频首帧 PTS。
- 不睡眠、不等待：靠"到期才呈现"吸收渲染节奏与视频帧率的差异。

### 5.3 Seek

1. 控制层把目标钳制到 `[0, duration - 500ms]`，发送 `Command::Seek(target)`。
2. demux 线程：`generation += 1` → 清空两路 packet 队列 → `av_seek_frame` 到 `target - 500ms`（`AVSEEK_FLAG_BACKWARD`）→ 通知音频侧清空环形缓冲并暂停 → 回投 `Seeked { generation, target }`。
3. 解码线程看到新 `generation`：`flush()` 解码器，丢弃 `pts + 200ms < target` 的帧（视频同步用），音频丢弃旧数据。
4. 主线程收到 `Seeked`：`clock.anchor(target)`，状态恢复到 seek 前的状态（`Playing` 或 `Paused`），等待新代次首帧。
5. 音频侧预缓冲 ≥ 120 ms 后 `resume()`，避免一开始就欠载。

在 `Ended` 下发起 seek：完成后进入 `Playing`（见 §3.3 规则 4），不回到 `Ended`。

### 5.4 暂停 / 恢复

- 暂停：`clock.set_paused(true)` → `AudioSink::pause()`（设备暂停，缓冲保留）→ 状态 `Paused`。纹理保留最后一帧。
- 恢复：`clock.set_paused(false)` 且以当前 `clock.now()` 为基准 → `AudioSink::resume()`。
- 暂停期间允许 seek：按 §5.3 执行，完成后保持 `Paused`，只更新静帧。

### 5.5 结束与错误

- 结束：EOF 且队列排空且时钟 ≥ `duration - 100ms` → 停音频、状态 `Ended`，保留最后一帧。
- 解码错误：不 panic，转 `Error(msg)`，保留会话对象以便"重试"（重试即重新打开当前路径）。
- 音频设备错误：若设备被拔/独占失败，退化为"静音播放"，提示文案"音频设备不可用，已静音播放"，时钟切换为视频单调时钟（这是 MVP 唯一允许的音画降级路径）。

## 6. FFmpeg 实现要点

1. **打开与探测**：`format::input(&path)` 后读取流信息（对应 `avformat_find_stream_info`；ffmpeg-next 各版本封装名略有差异，以 docs.rs 为准）→ 用 `streams().best(Type::Video)` 与 `best(Type::Audio)` 选流；不要假设"第 0 路是视频"。
2. **时间基**：所有 PTS 用 `stream.time_base()` 换算成 `Duration`；比较统一用 `Duration`，避免混用不同 time_base 的整数。
3. **解码循环**：`send_packet` 返回 `EAGAIN` 不是错误（需要先 `receive`）；`receive` 返回 `EAGAIN` 也不是错误（需要更多包）。EOF 后调用 `flush()` 并继续 `receive` 直到取尽，否则尾帧丢失。
4. **视频转 RGBA**：`sws::Context::get(src_fmt, w, h, Rgba, w, h, BILINEAR)`；`sws` 输出可能有行填充，必须按 `stride(0)` 逐行拷贝到紧密的 `Vec<u8>`，否则画面斜切。
5. **缓冲复用**：复用 2–3 个 `Video`/`Vec<u8>` 缓冲，避免每帧分配；但交给主线程的必须是拥有所有权的拷贝或池化对象。
6. **音频重采样**：统一转成设备格式（优先 `F32`、设备采样率、立体声）；5.1 等布局通过 swr 下混；每包后 `run`，EOF 时补空帧把 swr 内部 delay 取尽（否则结尾几十毫秒被截断）。
7. **音频块 PTS**：用解码帧 PTS + 已消耗样本/采样率推算，保证 seek 后音频时钟基准正确。
8. **seek 语义**：`av_seek_frame` 只能到关键帧，向后 seek 必然解码若干帧再丢弃；这是 MVP 接受的开销。
9. **Windows 链接**：M0 必须先让 `cargo build` 通过 ffmpeg-sys-next 链接（vcpkg 或 `FFMPEG_DIR`），否则后续一切免谈。

## 7. Bevy 渲染与 UI（MVP 简化版）

- 只用 `Camera2d` + `Sprite` 显示视频：`Sprite { image: handle, custom_size: fit_rect(video, window) }`。
- 纹理：会话建立时创建 RGBA8 图像（如 `Image::new_fill`，具体签名以 Bevy 0.20 文档为准），逐帧 `images.get_mut(&handle).data.copy_from_slice(&frame.rgba)`。
- 用 `Rgba8UnormSrgb` 而非线性格式：FFmpeg 输出的是显示参考的 sRGB 值，交给 GPU 后不能再做一次线性化。
- 等比适配：按**显示宽高比**计算，`display_w = width * sar`、`aspect = display_w / height`，`scale = min(win_w / display_w, win_h / height)`，`custom_size = (display_w*scale, height*scale)`；SAR 取自流参数或 `AVFrame` 的 `sample_aspect_ratio`（缺省 1:1）。不处理 SAR 会把变形素材（DVD/部分 MKV）拉变形。
- 旋转元数据（`displaymatrix` side data）：MVP 检测到旋转角度时记 `warn` 日志并按未旋转显示；V1 用 Sprite 旋转 + 交换宽高支持手机竖拍素材。
- 色彩：MVP 沿用 `swscale` 的默认矩阵（常见约定：SD→BT.601、HD→BT.709）与 limited range 处理，不显式读取 `AVFrame` 的色彩元数据；V1 按 `color_space`/`color_range` 设置 sws 色彩参数，避免 BT.601 素材偏色。
- 覆盖层用 `bevy_ui`：底部控制栏（进度条 + 时间 + 音量 + 全屏按钮）、中央错误/空状态、`F3` 调试浮层。
- 控制栏 2 s 无输入自动淡出（透明度插值即可，不做动画系统）。
- 拖放：消费 Bevy 的文件拖放事件，转成 `PlayerEvent::OpenFile`。
- 对话框：`rfd` 在独立线程 `pick_file()`，结果通过 channel 回投；拿不到窗口句柄时用无父窗口模式。

## 8. 音频实现要点

- 设备选择：默认设备 → `supported_output_configs` 里优先 `F32`、`device.default_output_config().sample_rate()`、2 声道；不满足时按最接近的配置重采样。
- 回调逻辑：按请求帧数从环形缓冲取交错 f32，乘音量；不足部分补 0（记 `underrun`），并 `clock.add_played(requested)`。
- 暂停：`StreamTrait::pause()`；恢复前若缓冲 < 120 ms 先由解码线程补数据，再 `play()`。
- 音量：`Arc<AtomicU32>` 存 `f32::to_bits`，回调里 `f32::from_bits` 读取，避免锁。
- 设备丢失：`stream.err_fn` 记录并置标志，主线程轮询后走 §5.5 降级路径。

## 9. 错误、日志与调试

- 日志用 `tracing`：`info` 记录打开/结束/seek，`warn` 记录丢帧与欠载，`error` 记录失败路径；FFmpeg 自身日志级别调到 `AV_LOG_WARNING`，避免刷屏。
- 调试浮层（`F3`）：解码 fps、呈现 fps、队列深度、累计丢帧、累计欠载、最近一次解码耗时、时钟与最新帧 PTS 差值。**这是排查同步问题的唯一有效手段，必须做。**
- 错误文案走 `MediaError` 的 `Display`，不把 `ffmpeg` 原始错误码直接抛给用户，但日志里保留原始错误。

## 10. 测试与验收

### 10.1 单元测试（CI 可跑）

| 目标 | 用例 |
| --- | --- |
| `timebase` | 23.976 / 25 / 29.97 / 30 的 PTS↔时长换算，负 PTS 归零 |
| `seek` | 目标钳制、`target-500ms` 不越过 0、超出末尾钳制 |
| `fit_rect` | 竖屏/横屏/正方形窗口下的缩放与黑边计算 |
| 时间格式 | `00:00`、`01:02:03`、未知时长的显示 |
| 队列 | 有界队列满时 `try_send` 返回、代次过滤丢弃旧帧 |

### 10.2 集成测试（有 ffmpeg 命令行时）

`tests/decode_smoke.rs`：用 `ffmpeg -f lavfi` 现场生成 320×240、2 s 的视频（用内置的 `mpeg4` 编码器，避免依赖 libx264），然后：

1. `Demuxer::open` 成功且 `MediaInfo` 尺寸/时长正确；
2. 解码前 10 帧，PTS 单调、尺寸一致、RGBA 长度 = w*h*4；
3. 无 ffmpeg 可执行文件时 `eprintln!` 跳过，测试不失败。

### 10.3 手工验收清单（发布前逐项打勾）

- [ ] 三种打开方式都能进入 `Playing`
- [ ] 1080p30 MP4 连续播放 30 min，`F3` 中音画 PTS 差 < 40 ms
- [ ] 连续拖动进度条 20 次不崩溃、无残音、无黑屏超过 300 ms
- [ ] MKV（H.264/AAC）与 WebM（VP9/Opus）可播
- [ ] 无音轨文件播放正常，时钟不卡死
- [ ] 44.1 kHz 音频文件无爆音、无变调
- [ ] 全屏↔窗口、DPI 缩放、最小化恢复后画面尺寸正确
- [ ] 打开损坏文件/非视频文件显示错误且可重新打开
- [ ] 播放到结尾停最后一帧，回拖后可继续
- [ ] 播放中连续切换 20 个文件：旧音频立即停止、无残音、无崩溃、线程数与内存平稳
- [ ] 播放中切换到打不开的文件：进入错误界面，重试可重新打开该文件
- [ ] SAR≠1 的变形素材按显示宽高比呈现，不拉伸
- [ ] 最小化 10 s 后恢复：音频不中断、画面跳到当前进度、不出现失控追赶
- [ ] 拔掉音频设备时降级提示，不崩溃

### 10.4 性能基线（记录在案）

| 指标 | 目标 | 采集方式 |
| --- | --- | --- |
| 首帧时间 | < 800 ms | 打开到 `present_frame` 首次成功的时间戳差 |
| 解码耗时 | 1080p 单帧 < 8 ms | `tracing` span |
| 纹理上传 | 单帧 < 4 ms | `present_frame` span |
| 丢帧率 | < 1% | 调试浮层计数 |
| 欠载 | 30 min 内 < 5 次 | 调试浮层计数 |

## 11. 实施顺序与工作量

| 里程碑 | 内容 | 完成标志 | 估时 |
| --- | --- | --- | --- |
| M0 | 加依赖、Bevy 空窗口、参数解析、FFmpeg 链接打通 | `cargo run` 出窗口；`cargo build` 通过 ffmpeg-sys-next | 0.5 天 |
| M1 | demux + 视频解码 + swscale + 首帧上屏 + `--info` | 打开任意 1080p H.264 能显示首帧并无声播放（此时尚无音频） | 1.5 天 |
| M2 | cpal 输出 + 主时钟 + 音画同步 + 播放暂停 + 音量 | 有声、30 min 不漂移 | 2 天 |
| M3 | seek + 进度 UI + 全屏 + 快捷键 + 三种打开方式 + 播放中切换文件 + 错误状态 | 走通 §10.3 第 1–11 项 | 2 天 |
| M4 | 调试浮层、边界处理、测试、验收清单全过 | §10.3 全绿 | 1 天 |

总计约 7 个工作日，另留 2 天缓冲（FFmpeg 链接与同步调参是最常见的超支点）。

**每天可运行的检查点**：M0 后能出窗口；M1 后能看静帧；M2 后能听声；M3 后能拖动；M4 后可交付。任何一个里程碑未达标志，不进入下一个。

## 12. 风险与备选

| 风险 | 触发信号 | 备选方案 |
| --- | --- | --- |
| FFmpeg 在 Windows 链接失败 | M0 卡住 | 改用 vcpkg 静态库或 `ffmpeg-next` 的 `build` 特性源码构建；仍失败则先交付"外部 ffmpeg CLI 解码"的过渡版（不推荐） |
| 音画不同步 | 30 min 后 PTS 差持续扩大 | 优先检查音频 PTS 推算与 swr delay；把时钟基准改为"每个音频块的首样本 PTS"而非累计计数 |
| 每帧 RGBA 上传卡顿 | 呈现 span > 8 ms | 换 GPU YUV（三平面纹理 + 着色器），或降低视频分辨率重采样后上传 |
| Bevy 0.20 API 与预期不符 | M0/M1 编译反复 | 以 `docs.rs/bevy/0.20.1` 为准；把显示层收敛到 `ui/video.rs` 一个文件，替换成本可控 |
| cpal 回调欠载 | 调试浮层欠载数快速上涨 | 放大环形缓冲到 500 ms；把音频解码线程优先级调高；减少回调内工作量 |
| 队列/线程泄漏 | 反复打开或播放中切换后内存/线程数上涨 | 会话 `Drop` 中 `Shutdown` + `join`，音频流随会话销毁；验收加"切换 20 次内存与线程数回到基线" |
| 最小化/遮挡时呈现暂停 | 音频继续、时钟继续走，恢复瞬间需跳帧 | 依赖 `present_frame` 丢弃过期帧直接跳到当前时间；若 Bevy 在遮挡时完全停更，恢复后同样以最新到期帧对齐。验收见 §10.3 |

## 13. 与主流播放器的差距

对照 mpv / VLC / MPC-HC·BE / IINA 的公开设计，差距如下（多数是定位差异，不是缺陷；打 ✅ 的是 MVP 已覆盖的共性）：

| 能力 | 主流做法 | rplayer 现状 | 计划 |
| --- | --- | --- | --- |
| 解复用/解码 | FFmpeg libav*（系统播放器用 Media Foundation/AVFoundation） | ✅ 同样用 `ffmpeg-next` | — |
| 多线程管线 + 有界缓冲 | ✅ 解码与呈现分离 | ✅ 1 demux + 2 解码 + 有界队列 | — |
| 音频主时钟 + 追帧/丢帧 | ✅ 常见默认（mpv `video-sync=audio`） | ✅ 固定音频主时钟 + 到期呈现 | — |
| 关键帧 seek + 解码丢弃 | ✅ | ✅ | — |
| 硬件解码 | DXVA2/D3D11VA/VAAPI/VideoToolbox/NVDEC | 无，纯软解 | V2 |
| 色彩管理 / HDR | 按元数据转换、tone mapping | 默认 swscale 矩阵（601/709 约定） | V1 基础 / V2 HDR |
| GPU YUV 渲染与高质量缩放 | 独立 vo 层，着色器 YUV→RGB、多级缩放 | 固定 Sprite，MVP CPU RGBA | V1 |
| 显示节拍（23.976 等非整帧率） | `display-resample` / `display-tempo` 减少抖动 | 靠 vsync 自然吸收，可能 3:2 judder | V1 评估 |
| 字幕 | libass、多格式/样式 | 无 | V2 |
| 网络与协议 | HLS/DASH/RTSP/HTTP | 仅本地文件 | V2 |
| 多音轨/章节/播放列表 | 完整 | 单音轨、无章节 | V2 |
| 滤镜（去隔行、均衡器、降噪） | 完整 | 无 | 不做 |
| 扩展性（插件/脚本/IPC/配置） | VLC 模块系统、mpv Lua/JS + JSON IPC | 编译期固定、无配置 | 不做（定位差异） |
| 平台集成（媒体键、SMTC、任务栏缩略图） | 多数支持 | 无 | V1 评估 |
| 单实例与文件转发 | 多数支持 | 重复启动多窗口 | V1 |

其中只有两项属于 MVP 必须补的正确性问题，已写入 §7 与 §12：**SAR/DAR 显示宽高比**、**最小化/遮挡后的恢复对齐**。

## 14. 与后续版本的衔接

- **V1**：倍速与变速不变调、缩放模式切换、图形信息面板、记忆设置、截图、逐帧、GPU YUV 渲染、旋转元数据与色彩元数据（BT.601/709、limited/full range）、单实例运行（双击新文件复用已有窗口）、Linux 支持。
- **V2**：字幕、音轨切换、硬件解码、HDR、播放列表、网络流。
- 本文的接口边界（`media` 不依赖 Bevy、`PlaybackSession` 统一命令入口）即为 V1 扩展的落点：倍速只改重采样器与时钟系数，字幕只加一层 UI 与时间轴查询。

## 15. 实现状态与已知限制（2026-12-08）

### 15.1 里程碑

| 里程碑 | 状态 | 证据 |
| --- | --- | --- |
| M0 骨架 | 完成 | `cargo build --offline` 通过；Bevy 窗口可创建；`ffmpeg-sys-next` 链接成功 |
| M1 首帧 | 完成 | `--info` 输出 1280x720 / 30fps；运行日志 `first frame presented pts=0ns` |
| M2 音频与同步 | 完成（短样） | cpal 输出 48 kHz / 2ch / F32；时钟约 1 s/s 前进；6 s 样例在 5.952 s 触发 `playback ended`；尚未做 30 min 长测 |
| M3 交互 | 完成（代码路径） | `--selftest`：seek 后 `gen=1 pts=2.766s`、暂停时时钟漂移 0、关闭后重新打开正常；Ctrl+O / 全屏为交互路径，未做人工点测 |
| M4 打磨 | 部分 | `cargo test` 4 个单元测试通过；F3 调试浮层与性能基线未实现 |

### 15.2 与设计的偏差（MVP 范围内）

- 进度条：只支持点击/松开时 seek，**无拖动预览**；鼠标单击视频区域可暂停/继续。
- 无 F3 调试浮层，改用 `tracing` 日志观察时钟、队列与 EOF 状态。
- **SAR/DAR 未实现**，非 1:1 像素宽高比素材会被拉伸；旋转元数据与色彩元数据同样未处理（原计划 V1/§7）。
- 音频固定输出立体声；多声道设备只写入前两个声道，无直通。
- 打开失败会丢失当前播放（替换式切换的既定取舍）。
- 窗口关闭时不 join 线程（进程退出回收）；切换文件时会完整 join。
- 单实例、记忆设置、倍速、GPU YUV、硬解、字幕、网络流未实现（按 V1/V2）。

### 15.3 复现验证

```bash
cargo build --offline
cargo test --offline                         # 4 passed
cargo run --offline -- --info .setup/sample.mp4
cargo run --offline -- --selftest .setup/sample.mp4
cargo run --offline -- .setup/sample.mp4     # 窗口播放，6 s 后进入 Ended
```

样例素材的生成命令见 [开发指南](development.md#生成测试素材)。

### 15.4 后续优先级

1. SAR/DAR、旋转与色彩元数据（画面正确性）。
2. 进度条拖动预览与 F3 调试浮层（体验与排障）。
3. 30 min 长播 + `cargo clippy` 基线，补 23.976/60 Hz 抖动评估。
4. V1：倍速、GPU YUV、单实例、系统媒体键。
