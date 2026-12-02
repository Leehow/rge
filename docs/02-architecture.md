# 02 Rust 架构与运行合同

## 1 本版的架构决定

AGF 自行实现场景呈现、绘制调度、材质、动画、资源生命周期、拾取、截图和验证基础。Rust + wgpu + WGSL 是正式路线，不依赖 Bevy、Godot、Unity 或其他完整游戏引擎。采用 wgpu 是复用跨平台 GPU API；场景组织、渲染算法和产品接口由 AGF 掌握。后续确有 API 能力限制时，可以基于测量另开研究路线，不把当前基础库当永久产品边界。

本设计版号为 **v0.2**。线上协议仍为 `agf/0.1`，内容格式仍为 `agf-content/0.1`，新增测试合同为 `agf-test/0.1`。更换内部 renderer 不要求后端跟随换一套消息。

| 层级 | 采用的基础 | AGF 自己负责的工作 |
|---|---|---|
| GPU 接口 | wgpu、WGSL | 管线、pass、材质、光照、阴影、批次、上传、显存预算与诊断 |
| 窗口与设备输入 | winit | 生命周期、事件路由、DPI、窗口尺寸与渲染尺寸协调 |
| 原生玩家 UI | egui、egui-winit、egui-wgpu | 固定 UI 模板、中文字体、后端 ViewModel、焦点策略和测试语义树 |
| 数学 | glam | 地图空间约定、坐标变换合同、相机和拾取算法 |
| 内容读写 | serde、serde_json、gltf、image | 支持子集、导入检查、内部 cooked 格式、缓存与热更新事务 |
| 网络 | Tokio、reqwest；示例服务可选 axum | HTTP/SSE 会话、限额、重同步、重试与命令去重 |
| 工具 | clap、tracing、sha2、thiserror 等 | CLI、结构化错误、证据包、按风险选测和发布打包 |

截至设计核验，wgpu 30.0.2、egui/egui-wgpu 0.37.0 与 winit 0.30.13 是候选版本；egui-wgpu 的公开依赖指向 wgpu 30 系列。**候选版本不等于本工程已编译通过**。M0 要联合解析这些依赖与 features、确定整个依赖树的最低工具链、跑最小 GPU/UI probe，再冻结 `Cargo.lock`、`rust-toolchain.toml` 和 `docs/dependency-baseline.md`。不独立升级其中一项造成两份不同主版本 wgpu 句柄。官方依据见 [07](07-decisions-sources.md)。

## 2 六个生产 crate 与一个测试工具 crate

| crate | 职责 | 可依赖 | 不能承担 |
|---|---|---|---|
| `agf-protocol` | ID、wire DTO、codec、协议错误与格式验证 | serde 等纯数据库 | GPU、窗口、规则引擎、网络请求 |
| `agf-core` | 权威视图副本、原子 reducer、选择、地图数学、交互语义、纯 CPU 表现提取 | protocol、glam 等纯数据库；纯 CPU 的 rapier3d（演示角色控制器与碰撞查询，ADR-032） | 网络等待、文件读取、GPU 资源 |
| `agf-assets` | 内容类型验证、解析、recipe、cook、CPU 资源包及依赖 hash | core、protocol、image、gltf | 创建 Device、运行后端规则 |
| `agf-render` | 自有 wgpu renderer、资源代数、渲染包上传、GPU 帧、离屏目标及读回 | core、assets、wgpu | 创建玩家 session、解释叙事、拥有窗口事件循环 |
| `agf-client` | native shell、网络、UI、输入路由、音画协调、运行时观测 | 上述 crate、winit、egui 系列、网络库 | 直接调用后端私有规则对象 |
| `agf-cli` | `agf` 程序、参数、配置、命令服务、报告、打包 | 上述 crate；client/render 可选 | 复制核心业务、用测试接口伪造游戏事实 |
| `agf-testkit` | 开发期场景 runner、oracle、故障计划、差异比较、证据整理 | 按功能依赖上述库 | 成为 core 的反向依赖、随玩家包携带全部测试资源 |

每个 crate 先使用模块划分，不再为相机、字体、pass 各建一个包。不实现完整 ECS 框架。首版用稳定 ID 索引的表、连续 draw 数组和明确 dirty set 即可；未来引入 ECS 必须有负载证据，并保持 wire 和内容边界。

`agf-cli` 默认 `client` feature 包含 2D/3D 与原生窗口；`--no-default-features` 只构建检查、导入、纯数据重放命令，依赖图不出现 wgpu、winit、egui。开发构建显式启用 `test-tools`：CPU 测试可单独构建，GPU 与窗口 runner 分别启用对应 feature。工具入口发现未编译能力时返回结构化能力错误，不能只输出空报告。

`agf-client` 的 transport 放在 `src/transport/`，纯 CPU reducer 不依赖 Tokio。`agf-testkit` 依赖 client 的测试适配接口，client 不依赖 testkit。测试注入钩子用 `test-hooks` 开发 feature，正式玩家构建关闭；相同事件归一化、拾取与命令生成代码在两种构建中共用。不以 `cfg(test)` 换掉实际被测算法。

目标目录如下，表示实施位置，不表示当前已经存在 Rust 实现：

```text
crates/agf-protocol/src/{ids,wire,commands,codec,error}.rs
crates/agf-core/src/{replica,reducer,selection,coordinates,input,presentation,content}.rs
crates/agf-assets/src/{registry,import,cook,recipe,lint,pack}.rs
crates/agf-render/src/{device,resources,prepare,passes,render2d,render3d,capture}.rs
crates/agf-render/shaders/*.wgsl
crates/agf-client/src/{app,transport,ui,input,inspect,lifecycle}.rs
crates/agf-cli/src/{main,commands,report}.rs
crates/agf-testkit/src/{runner,clock,oracle,faults,compare,evidence}.rs
fixtures/{protocol,content,render,interaction,faults,performance}/
examples/backend-rust/
examples/backend-python/
docs/{dependency-baseline,progress,decisions}/
```

## 3 状态所有权与数据流

```mermaid
flowchart TD
  B[规则后端与适配器] -->|SSE| R[权威视图副本]
  R --> P[CPU 表现与交互]
  A[已构建内容] --> P
  P --> G[自研 GPU 渲染]
  P --> U[原生玩家 UI]
  U --> I[统一输入路由]
  I --> P
  P -->|POST 意图| B
  P --> T[语义断言与回放]
  G --> C[截图与图像断言]
  U --> C
```

存在四种不同所有权，不能合并成“一个可随意修改的游戏世界”：

1. **游戏权威状态**在后端。客户端只有被许可的投影，不持有全部真实世界。
2. **Replica** 保存收到的可见事实和序号。只有有效快照或原子 patch 可以改变它。
3. **PresentationState** 保存相机、选择、草稿、局部动画时钟、视觉插值。失去它可重建，不改变门是否打开等事实。
4. **RenderWorld** 保存 GPU 句柄、资源缓存、实例数据、上传状态。Device 丢失可以全部重建，不造成玩家命令重发。

`ViewEntityId` 是视图节点身份；`ObjectId` 是后端游戏对象身份；`AssetId` 是内容符号；`RenderHandle` 是本次运行内部句柄。四者不可互相代替。一个对象可有多个视觉节点，命中最终去重为逻辑 ObjectId。GPU 实例数组下标、buffer offset、glTF 节点索引不得写进后端消息。

## 4 核心接口与测试接缝

以下为边界伪代码；字段以 Schema 和正式章节为准，M0 后按锁定库版本落实，不把它们冒充第三方已有 API。

```rust
// agf-core: no filesystem, async runtime, window, or GPU dependency.
pub struct Replica { /* session, epoch, seq, revision, view, command ledger */ }
pub struct ChangeSet { /* changed and removed IDs, UI and visibility dirty bits */ }
pub struct FrameStamp { /* frame_id, scene_generation, seq, revision, tick, content_generation, profile */ }
pub struct PresentationFrame { /* camera, draw intents, pick proxies, UI view model */ }

impl Replica {
    pub fn accept(&mut self, msg: ServerEnvelope) -> Result<ChangeSet, ApplyError>;
}

pub fn build_presentation(
    replica: &Replica,
    local: &PresentationState,
    content: &ResolvedContent,
    tick: Tick,
) -> Result<PresentationFrame, PresentationError>;

pub fn route_input(
    input: NormalizedInput,
    ui_capture: &UiCaptureState,
    frame: &PresentationFrame,
    local: &mut PresentationState,
) -> InputEffects; // local selection and/or outbound intent, never game facts

// agf-render: internal API may expose wgpu; wire/content APIs may not.
pub struct Renderer { /* single device owner, caches, passes, generations */ }
pub struct PreparedFrame { /* immutable stamp and resolved draw resources */ }
pub struct CaptureTicket { /* frame stamp, submission identity, map completion */ }
```

`PresentationFrame` 是一帧有限的 CPU 数据：符号资源引用、变换、视口、可见性、图层、代理、UI ViewModel；不是重新设计一套 Vulkan 命令语言。渲染器把它转为具体 draw list。对象静态部分与 dirty set 可增量更新，不能为“不可变帧”每帧深拷贝全部网格或纹理。

小场景参考路径与优化路径接收同一个 frame。两条路径使用同一稳定排序的 DrawItem 顺序；参考路径逐对象提交或使用简单算法，优化路径只对相邻兼容项批处理、实例化或裁剪；两者保持相同画质与可观察结果。几何拾取的参考 oracle 使用独立解析式而非再次调用待测的 production 函数。详见 [08](08-renderer.md)、[09](09-testing.md)。

GPU 的 `Device`、`Queue`、内部 Handle 可出现在 render 与 client 集成接口中，这不违反后端隔离。egui-wgpu 使用同一 Device，不由 UI 组件私自新建设备。client 接收 renderer 提供的最终 UI 目标，在其上绘制 UI；最后的 capture 和 present 均在 UI 合成完成后执行。

## 5 调度、时钟与事件顺序

winit 事件循环留在平台要求的主线程；图形上下文和窗口在相应生命周期回调中创建，渲染由 RedrawRequested 驱动。网络在独立 Tokio runtime，文件读取与 decode/cook 在有界 worker 中进行，GPU 提交由单一 render owner 组织。首版不引入独立 render thread 来增加同步复杂度；测得需要后再拆。

每个可绘制帧按以下语义执行：

1. 消费本帧允许的网络消息；每个 patch 完整校验后原子提交。记录 seq/revision。
2. 接收完成的内容/资源任务；仅提交仍匹配内容 generation 的候选结果。
3. 根据当前窗口物理尺寸、DPI、相机和 UI 配置建立布局；egui 获取本次原生输入并判断捕获。
4. 未被 UI 捕获的归一化输入进入相机和世界拾取，产生选择变化或待发送意图；文本草稿不参与规则判断。
5. 更新固定表现 tick、局部动画和插值，构建本帧 PresentationFrame；选择高亮与 UI 在该 stamp 下保持一致。
6. 准备 GPU 资源与 draw list，依次提交场景、合成、UI；必要时登记 capture ticket，再 present。

事件路由可以跨函数拆分，但一次 pointer down/up 只能归属同一个有效控件或地图交互；拖动与文本编辑 capture 不能在帧中途转移到世界。UI 当前帧的遮挡、pointer capture、键盘 focus、IME composition 是正式输入合同的一部分。

本地表现时钟默认固定 60 ticks/s。实时运行可用 accumulator 和受限 catch-up；暂停/失焦的策略显式记录，不能靠系统墙钟直接决定动画采样。测试 clock 由 runner 推进整数 tick；网络时间、随机 seed、deadline 均可注入。**这不强迫后端以 60 Hz 更新**。后端消息顺序与本地渲染帧率是两个概念。

时间耗尽时延后下一整个 patch，不切开单次事务。队列默认限额 256 条或 16 MiB，达到任一上限则取消旧流、进入 Synchronizing 并请求 snapshot；停止接受新的游戏命令，但相机与错误面板继续响应。正式 Ready 条件仍遵守协议的新 live sync_complete 屏障。

禁止在主线程以无限 `block_on` 等待网络、磁盘或 GPU readback。截图工具可以在独立受限等待路径中等待 GPU 完成；必须有 deadline、取消和错误结果。超时不会把尚未完成的帧标成成功。

## 6 空间与场景

首版一个会话一个活动 scene。SceneDefinition 保存地图范围、可选方格、相机、静态装饰和环境。后端 View 保存动态实体与授权信息。新场景的状态与资产分开准备：协议可以已切换至新场景而资源仍加载，UI 显示 loading；旧场景不能继续接受游戏行为。

逻辑位置为 `{u,v,h}`：u 右/东，v 下/南，h 上。3D 为 `(u,h,v) * meters_per_map_unit`；2D 为 `(u,-v) * pixels_per_map_unit`。对象 yaw=0 朝 +v/+Z，正角绕 +Y 按右手旋转，+π/2 朝 +u。2D 深度顺序独立于高度字段。

方格中心为 `origin + ((col+0.5),(row+0.5))*cell_size`。拾取与绘图共享地图约定，但测试用手算标定点检查两者共同犯错的可能；至少覆盖非零 origin、非单位 cell_size、DPI 与 2D/3D 正交相机。3D clip depth 使用 0..1，与 OpenGL -1..1 约定不得混用。精确变换、pivot、逆映射与容差见 04、08。

地图只表达渲染和输入位置。点击地面是否能走、行动点是否足够、多层位置是否可达，均由后端判断。临时路径或范围覆盖层不是导航系统的权威计算。

## 7 资产、GPU 生命周期与热更新事务

CPU 资产阶段：Registered → Validating/Cooking → CpuReady 或 Failed。GPU 阶段：Queued → Uploading → GpuReady 或 Failed。资源状态不能用单个“loaded”掩盖依赖未就绪、shader 未建立或提交未完成。

内容提交使用单调 `content_generation`。异步任务携带 `{asset_id, content_generation, source_hash}`；晚到的旧任务不得覆盖新内容。CPU 包验证全部成功后建立候选；GPU 必需资源和依赖就绪后在帧边界换入。失败保留上一份有效内容，并在诊断中记录旧/新 generation 和失败阶段。

`RenderHandle` 至少有 slot、generation、device_epoch，索引复用要提升 generation；设备重建要提升 device_epoch。旧 handle 使用返回可诊断错误或开发占位，不静默指向新资源。GPU in-flight 资源退休以已完成 submission 或 API 保证为依据，不能用“过三帧一定安全”的猜测。

CPU 内容、shader 源、cook 元数据足以重建 GPU 内容。device loss 不重发后端命令、不清空已知权威事实；将图形状态切为 Recovering，保留网络与核心状态，重新选设备/建立资源；失败显示可操作原因或有序退出。失去 surface 与失去 device 必须区分，错误策略以锁定 API 为准。

热更新的回退范围也须区分：项目内容候选失败可继续旧有效内容；已经收到的后端场景变化不能因某张贴图失败而回滚成旧游戏事实。开发时允许带 ID 的缺失资源标记，正式验收要求所需资源全就绪且没有错误占位。

## 8 可测试性是公开的开发能力

开发工具可以观察 `Replica` 摘要、选择、UI 控件树、资源状态、帧 stamp、draw 统计、GPU 错误和 capture 结果。观察接口只读；修改游戏状态只能走后端协议。测试 runner 的 fixture/故障注入能力只作用于隔离测试进程。

为了让一次失败可复现，运行证据保留：引擎提交与 lock hash、内容 hash、suite hash、profile、算法路径、GPU/driver/API、viewport/DPI、seed、tick、输入、协议 trace、资源 generation、断言、图像及错误日志。症状定位按链路进行：消息 → reducer → presentation → picking/UI → GPU prepare → render pass → capture。最后一张截图不能成为唯一排错入口。

同一 suite 按能力运行三种范围：纯 CPU 状态验证、带真实设备的离屏渲染、带窗口的输入/生命周期。无窗口不等于无 GPU；软件 adapter 与物理 GPU 的结果分栏，不能相互冒充。具体门禁与机器格式分别见 09、10。

## 9 自主研究的边界

稳定产品接口为 wire、content、CLI/test 数据和逻辑空间；renderer 内部不是冻结 ABI。研究者可以改 pass 组织、材质、数据排列、绘制算法或引入新的 GPU 能力，前提是记录适用范围与可观测变化。

画质配置 `reference_v1` / `standard_v1` 与算法路径 `reference` / `optimized` 分开。研究分支用命名 feature、明确配置 hash 和对应测试场景启用。保持可运行参考路径，使错误可定位、性能改进可对比。若新特性改变合法画面，如更换光照模型，就提交对应基线提案与原因；不能要求不同模型像素不变。

不要求同时支持任意组合的实验 feature。每项实验声明兼容组合，默认关闭；相互冲突的组合启动即报错。成熟特性迁入标准配置前跑相关语义、图像、资源、性能与目标平台门禁。研究失败可回退到稳定配置，而不迫使后端或内容重写。

## 10 后端接入及未来 GPU 模拟

所有后端通过适配器提供可见 View、动作说明、自由文本入口和命令结果。Rust 适配器使用同一 protocol DTO；Python 等使用 JSON Schema 与 trace 合同。现有 TRPG 仓库需要实查，不能凭规格编造它的模块、数据库或 HTTP 路径。

低频策略数据优先通过兴趣区域过滤与聚合：区域颜色、流量、地块指标、代表人物。JSON/SSE 不负责传所有人口每帧完整状态。出现实际吞吐瓶颈后再加带版本的二进制列、共享内存或专用数据面，控制面仍保持会话与权限语义。

同进程 GPU 模拟扩展由 host 提供同一个 Device/Queue，显式声明 buffer usage、布局版本、读写阶段、generation、所有权和提交依赖。模拟 pass 与渲染 pass 统一排序；CPU 不需要每帧 readback全部数据。共享 wgpu 主版本不代表共享 Device；跨进程、跨 Device、跨 API 不承诺直接共享 Buffer。第一版只保留这一接缝，不交付假零拷贝示例。

## 11 发行与运行形态

玩家包包含 native 程序、已 cook 内容、中文字体、必要配置、资产来源与许可文件。玩家不需要 Rust 工具链、制作编辑器、Python、Blender 或 AI API。独立 Python 示例后端的运行依赖单列；发行可选择 Rust 本机后端，不能把“客户端无 Python”混同于“示例 Python 服务无需 Python”。

程序只关闭自己启动的后端子进程；远程连接用 HTTPS 与正常证书验证。日志不记录 auth token；开发 trace 保存必要公开状态并支持脱敏。窗口明确显示连接、同步与资源状态。

Windows x86_64/DX12、Linux x86_64/Vulkan、macOS arm64/Metal 是目标发布路径。Vulkan on Windows、软件 adapter 等另列可选覆盖。平台可构建、离屏可运行、窗口可交互、性能通过是不同证据；未验证的状态必须原样呈现。所有性能预算的唯一权威表在 06，图形正确性与测试门禁在 08、09。


## 12 已有 sound 事件的最小实现边界

wire 0.1 已有 `presentation.kind=sound`，content 已有 audio 类型；自研版要落实其处理，不能因为移除原引擎后忘记这一事件。基础音效作为 client 的独立 `audio` feature，采用 Rust 音频库（M0 联合核验并锁定 rodio 候选，见 07），不自研设备驱动。CPU 导入/解码和音频设备输出分开，`agf-core` 与无 GPU/无窗口工具构建不链接设备后端。

首版承诺 WAV PCM16、单声道/双声道、8–48 kHz、单片段不超过 30 秒；其它音频先离线转换。非空间音效以本地音量播放；不承诺 3D 混响、流媒体或音乐编辑。玩家可用本地静音选项；没有音频设备时显示一次 AUDIO_UNAVAILABLE，继续视觉与规则闭环，不重新播放积压事件。

sound 仍遵守 event_id 去重、after_revision 和 ttl：仅符合播放条件的 live 事件触发一次，replay 不重播。duration_ms 省略时播放自然长度，正数时取片段长度与该值的较小值，0 表示不播放。最多同时 16 个音效；超出时丢弃新的声音并记录 AUDIO_VOICE_LIMIT，但不丢弃对应权威状态消息。被丢弃或静音的 event 也记录已消费，重连不补播。

测试用内存输出 sink 验证去重、时长裁切、静音与并发上限，再由具备音频设备的平台做短人工播放检查。内存样本通过不证明真实设备有声音；纯渲染/协议资格与音频设备资格分别记录。该模块不能成为无 GPU CI 或全静音项目的必需外部设备条件。
