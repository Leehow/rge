# AGF 自研游戏表现层：产品、架构与测试设计

**设计 v0.2　2026 年 11 月 21 日**

AGF 是面向 AI 编程工作方式的 Rust 原生 2D/3D 游戏表现层。它独立提供地图、相机、角色/物件呈现、鼠标交互、原生 UI、资产与 Agent 工具，通过协议连接外部规则或模拟后端。Rust + wgpu + WGSL 自研 renderer 是本版的正式路线。

本次重写把研发自由与验证效率放在架构中心：CPU 核心可独立验证，GPU/窗口有真实执行路径，优化有小型参考，失败留下可重放证据，日常按风险选测，发布按资格矩阵验收。不预设 AI 开发工期或未经测量的性能。

设计版本为 v0.2；wire 为 agf/0.1、content 为 agf-content/0.1、test 为 agf-test/0.1。内部渲染变更不强迫后端改协议。

## 使用方式

交给 Codex 时推荐提供完整 AGF_Codex_Kit_v0.2.zip，从 CODEX_START.md 开始。包内有规范分章、3 份 JSON Schema、协议/内容例、机器测试规格、正反例、消息 trace、AGENTS.md 和已经可运行的 Python 合同校验脚本。

当前交付是完整实施规格与合同素材，尚无已实现的 Rust 引擎。所有性能目标和 GPU 测试均需在实施阶段真实执行。分章为维护源，本文件由 tools/build_reading_copy.py 生成。

## 阅读目录

- [01 产品需求](#01-产品需求)
- [02 Rust 架构](#02-rust-架构)
- [03 后端协议](#03-后端协议)
- [04 资产与交互](#04-资产与交互)
- [05 Agent 工具](#05-agent-工具)
- [06 实施与验收](#06-实施与验收)
- [07 决策与来源](#07-决策与来源)
- [08 自研渲染器](#08-自研渲染器)
- [09 测试体系](#09-测试体系)
- [10 机器测试合同](#10-机器测试合同)
- [11 关键完整示例与交付校验](#11-关键完整示例与交付校验)


## 01 产品需求

### 1 文档定位

本文规定 AGF 自研版设计 v0.2 要交付什么、为谁交付，以及如何判定产品成立。技术实现见 [02 架构](#02-rust-架构)，线上数据合同见 [03 协议](#03-后端协议)，地图与资产合同见 [04 渲染与资产](#04-资产与交互)，命令与诊断见 [05 Agent 工具](#05-agent-工具)，实施顺序见 [06 实施与验收](#06-实施与验收)。技术取舍和来源见 [07 决策与来源](#07-决策与来源)；新增自研渲染实现见 [08](#08-自研渲染器)，测试体系见 [09](#09-测试体系)，机器测试合同见 [10](#10-机器测试合同)。

本文中的“必须”是发布阻断要求；“应”是允许有明确理由偏离的设计要求；“可”是允许的实现选项。首个可发布版本之后的内容只限定扩展边界，不要求首版实现。

本文是新产品的实施规格，不表示已有引擎已经完成。所有性能数字是待测预算。真实 TRPG 仓库尚未在本次设计中读取，涉及真实项目的 DTO、模块名和端点不得由实现者猜测。

### 2 产品定义

**AGF 是使用 Rust 实现的通用游戏表现层，供 Agent 通过代码、声明式内容和结构化命令制作原生 2D 与 3D 策略或 RPG 客户端。**

客户端提供地图、相机、角色与物件呈现、鼠标交互、玩家 UI、资产加载和制作工具。独立后端提供游戏事实、玩家可以看到的信息、可执行行为及行为结果。新后端通过适配器实现 AGF 协议，不需要采用客户端内部场景结构，也不需要用 Rust 编写。

产品必须同时证明以下能力。

| 成立条件 | 具体含义 | 首版证据 |
|---|---|---|
| 后端可替换 | 相同客户端接收不同后端提供的视图与行动结果 | 独立 Python 模拟后端通过正式 HTTP 与 SSE 协议驱动客户端；Rust 侧能使用同一 DTO 和测试合同 |
| 表现可替换 | 同一逻辑场景具有不同渲染绑定 | 同一房间、角色、门和行动状态分别以 2D 俯视与 3D 场景呈现 |
| Agent 可制作 | 内容修改有机器可操作的接口 | Agent 不打开制作编辑器即可增加物件、生成简单资产、验证引用、运行场景并截图 |
| 结果可检查 | 功能、数据与画面都有可检查证据 | 状态断言、命令回执、结构化诊断、截图及基准报告共同证明完成 |

“通用”指稳定的可视状态、交互和资产合同，不表示任意现有后端无需适配即可连接。“无编辑器”指首版不制作场景编辑器或蓝图工具；玩家窗口、菜单、日志、输入框和调试截图仍属于产品。

#### 2.1 本次重设计的优先级

用户选择自主研发，以保留对渲染结构、资产流程、调试和未来 GPU 模拟的控制。AI 可以加快大量实现工作，但本项目不预设具体倍数或工期。产品优化目标是缩短“改动 → 可重复验证 → 定位失败 → 修复”的总周期。

因此，首版明确用 Rust + wgpu 自研 renderer：场景、绘制、材质、动画、资源和观测由 AGF 维护；winit、egui 等只提供基础库能力。没有完整游戏引擎依赖。相应责任包括 GPU 资源正确性、色彩、深度、透明、动画、平台生命周期和真实硬件验收，不能因为 AI 写代码就省略。

“为 AI 设计”体现为明确合同、可检查状态、可控时钟、可重放输入、稳定错误码、自动截图和可最小化的失败，而非在运行时强行加入聊天模型。Agent 能在不用编辑器的情况下写功能、构造测试、运行验证、读取证据，并据此继续工作。

#### 2.2 版本轴

本包文档设计版为 v0.2，自研产品首版按本规格实施。已有线上 `agf/0.1` 和内容 `agf-content/0.1` 保持兼容；开发测试格式单独使用 `agf-test/0.1`。版本升级由格式是否变化决定，不以文档文件名机械替换所有 0.1。

### 3 目标用户与使用场景

#### 3.1 使用 Agent 的独立开发者

开发者描述一个场景或修改需求，由 Agent 修改项目数据、资产配方和表现绑定，运行工具验证，然后查看截图与报告。开发者不需要在场景编辑器里逐项拖放对象，也不需要为了改变一张地图重新编译引擎。

#### 3.2 游戏后端开发者

后端开发者已有规则系统、叙事系统或模拟器，希望复用地图显示、相机、鼠标选择和玩家 UI。接入工作包括生成玩家视图、把前端意图映射到后端命令、返回权威结果，以及准备表现配置。AGF 不负责重写其游戏规则。

#### 3.3 策略与 RPG 玩家

玩家通过鼠标查看地图、选择物件、发起行动、阅读状态和叙事，也可以直接输入自由文本。TRPG 的操作菜单是快捷入口，不能要求玩家只能从有限的预设叙事选项中选择。

#### 3.4 首版演示范围

首版演示使用一个平面室内场景：一个玩家、一个 NPC、一扇可交互的门、一件物品和少量静态装饰。模拟后端可以提供检查、移动、开门与自由文本回执等最小行为，用于验证接口。演示规则必须明确属于模拟后端，不得混入通用客户端。

该场景有两份表现配置：

- **2D 配置**：俯视矩形网格、地图纹理或瓦片、角色 token 和物件精灵。
- **3D 配置**：平面地板或室内模块、GLB 或程序化几何、角色标记、光照与相机。

两份配置复用相同逻辑对象 ID 和行动测试。2.5D 可以通过 3D 正交相机构成视觉风格；首版不据此承诺任意等距瓦片地图格式的导入。

### 4 产品边界与权威归属

| 数据或行为 | 权威拥有者 | 客户端责任 |
|---|---|---|
| 角色生命值、骰子、战斗、经济、任务、叙事世界事实 | 游戏后端 | 显示已披露结果，不自行改变规则事实 |
| 玩家可见的对象和信息 | 后端及其适配器 | 只保存收到的视图；撤回对象时清理当前视图与相关选择状态 |
| 玩家行动是否合法、是否成功 | 游戏后端 | 提交意图并显示等待、拒绝或成功 |
| 后端对象到视觉资源的映射 | 项目表现配置 | 解析绑定，建立精灵、模型、标记和 UI |
| 相机、悬停、选择、面板展开、文本编辑 | 客户端 | 本地即时响应，不需要每次等待后端 |
| 动画播放进度、过渡、粒子和镜头效果 | 客户端 | 根据权威状态或表现事件播放；效果不能创造游戏事实 |
| 模型、纹理、配方与构建产物 | 项目资产流程 | 导入、验证、缓存、预览和打包 |
| 命令与状态记录 | 各自协议端点 | 按协议追踪、去重和恢复，不能把“已发送”冒充“已执行” |

视觉实体不必与后端实体一一对应。例如一扇逻辑门可以对应门框、门板、名称和交互高亮四个视觉节点；多个视觉节点必须能回溯到同一逻辑对象。反过来，大规模模拟的众多后台对象可以聚合为少量地图标记，客户端不能假设所有后端实体都需要实例化。

后端不得把未披露秘密发送给客户端，再要求客户端仅靠隐藏 UI 保密。已被玩家获知的信息是否保留为历史记录由后端提供的公共历史决定；撤回当前可见性不等于能够抹去玩家已经看到的画面。

### 5 首版功能要求

#### 5.1 工程与运行

| 编号 | 要求 | 验收要点 |
|---|---|---|
| PR-01 | 原生桌面客户端，目标 Windows、Linux、macOS Apple Silicon | 每个平台有构建证据和运行状态记录；缺平台时明确未验证 |
| PR-02 | 一个项目可以包含多份表现配置 | 选择 2D 或 3D 配置不改变后端规则或逻辑对象身份 |
| PR-03 | 玩家客户端本身不依赖制作编辑器、Python、Blender 或 AI 服务 | 所需资源预先构建并随项目发布；独立示例后端的运行依赖另行注明 |
| PR-04 | 本地演示可离线运行 | 资源、字体和示例后端不依赖外部网络；“离线”允许访问本机回环地址 |
| PR-05 | 工程配置、资产和 UI 内容变更具有验证及安全重载流程 | 无效内容不能破坏上一份有效运行状态；协议或 Rust 代码变更仍可要求重新编译 |

#### 5.2 地图和交互

| 编号 | 要求 | 验收要点 |
|---|---|---|
| PR-06 | 2D 俯视矩形地图可运行 | 正确显示地图、角色和交互物件，图层及拾取顺序符合合同 |
| PR-07 | 3D 平面地图和室内场景可运行 | 正确显示几何或 GLB、基础材质、光照及拾取对象 |
| PR-08 | 两种表现共享输入语义 | 对同一逻辑对象执行同一测试，发送相同目标和行动意图 |
| PR-09 | 鼠标平移、缩放、悬停、单选、Shift 加单击多选及点地面均有定义 | 命中与坐标转换可测试；无命中时不会提交随机目标；多选产生稳定且去重的逻辑对象集合 |
| PR-10 | UI 与地图输入有明确优先级 | 点击 UI 不再穿透触发地图；文本框聚焦时快捷键不误触世界操作 |
| PR-11 | 视觉资源与交互代理可分开定义 | 模型细节不直接决定可交互对象身份；隐藏或禁用对象不接受非法选择 |
| PR-12 | 地图交互可以只生成意图 | 逻辑移动、路径可达、碰撞阻挡、行动点消耗仍由后端判断 |

普通单击替换当前选择；Shift 加单击切换该对象是否在当前选择中。多个视觉节点关联同一逻辑对象时，向后端发送的对象集合必须去重。多选本身是本地视觉操作；只有后端声明了相应行动能力时，才提交针对所选集合的游戏行动。

拖框选择、队伍队形、复杂导航网格和大型地形不构成首版阻断要求。首版必须给后续增加这些能力保留明确模块边界，不得用空实现声明已支持。

#### 5.3 后端接入与状态同步

| 编号 | 要求 | 验收要点 |
|---|---|---|
| PR-13 | 使用版本化协议与 schema | DTO 与 `schemas/agf-v0.1.schema.json` 一致，旧版本或不支持能力能得到明确结果 |
| PR-14 | 唯一首版进程外路线为 HTTP POST 与 SSE | 命令经 POST 提交，服务端更新经 SSE 提供；不同时开发另一套 WebSocket 数据路线 |
| PR-15 | 支持完整快照和原子增量更新 | 无效事务不产生部分世界更新；版本缺口进入明确恢复流程 |
| PR-16 | 命令、结果和表现事件可追踪 | 重试、断线、重复事件不会造成二次提交视觉结果或状态漂移 |
| PR-17 | 保留自由文本意图 | 原文、目标上下文与请求身份送达后端，不在客户端用关键词硬编码规则 |
| PR-18 | 跨语言接入经过真实运行验证 | Python 模拟后端作为独立进程驱动正式客户端，不是仅生成一份 JSON 文件 |
| PR-19 | 更新和诊断有资源上限 | 队列、消息和缓存受限；压力下执行定义好的背压或重同步，不静默丢弃权威增量 |
| PR-20 | 协议不依赖渲染器内部类型 | JSON 数据、后端 crate 和跨语言示例不需要理解 RenderHandle、GPU Buffer 或 draw 索引 |

HTTP 连接成功仅表示传输成立。客户端必须单独知道是否完成版本协商、是否取得有效快照以及是否可以提交行动。具体状态机、字段、序列规则和恢复策略以协议章节为准。

#### 5.4 玩家 UI 与叙事

| 编号 | 要求 | 验收要点 |
|---|---|---|
| PR-21 | 首版提供有限且可组合的声明式 UI | 文本、滚动记录、按钮、简单列表、状态值和文本输入满足演示需求 |
| PR-22 | 中文显示和输入可用 | 字体可离线使用；中文输入法、滚动、换行和长文本实际检查 |
| PR-23 | 后端等待与错误不会冻结窗口 | 命令提交后立即有本地反馈；后端耗时与 UI 反馈分开统计 |
| PR-24 | 结构化更新与叙事文本相互独立 | 文本说“门开了”不能自行改变门状态；必须由权威视图确认 |
| PR-25 | 操作菜单不限制开放行动 | 没有对应按钮的行为仍可作为自由文本意图发送 |

首版 UI 是有限组件集合，不是通用网页框架。复杂布局、主题变化和自定义组件可以扩展，但首版不开发 HTML/WebView 渲染路线，也不重新实现完整 CSS 系统。

Python 仅用于独立跨语言模拟后端时，它属于该后端自己的运行依赖；客户端不嵌入 Python。离线演示如果使用这个后端，应在启动说明中明确 Python 环境要求，不能把它误写成无需任何后端运行环境的单文件应用。

#### 5.5 资产与 Agent 制作

| 编号 | 要求 | 验收要点 |
|---|---|---|
| PR-26 | 公共资产通过明确支持矩阵导入 | 直接支持、受限支持、外部转换和未支持格式分开列出；失败不得伪装为导入成功 |
| PR-27 | 资产具有机器可读描述与来源 | ID、用途、尺寸、坐标、来源、许可记录、哈希及构建选项可查询 |
| PR-28 | 简单资产可由配方重复生成 | 至少包括 2D token 和 3D primitive 或简单道具，不要求接入任何 AI API |
| PR-29 | 离线 Blender 可作为可选生成器 | `doctor` 能识别是否具备该能力；缺少 Blender 不阻塞不依赖它的项目 |
| PR-30 | Agent 使用 CLI 及 stdio JSON 操作 | 一套底层命令服务同时支持人类命令行与机器结果，不重复维护两份业务逻辑 |
| PR-31 | 验证、构建、截图与诊断组成闭环 | 错误包含稳定错误码和具体对象、资产或字段路径；成功有可检查产物 |
| PR-32 | 制作工具与玩家客户端的依赖分离 | 构建完成后不随玩家客户端携带不需要的制作工具与源文件 |

#### 5.6 自研与验证能力

| 编号 | 要求 | 验收要点 |
|---|---|---|
| PR-33 | 渲染实现由 AGF 自主维护 | 依赖图不含完整游戏引擎；2D/3D 绘制、资源生命周期与 capture 使用自有 wgpu 路径 |
| PR-34 | CPU 核心可无 GPU 验证 | 协议、原子更新、坐标与选择测试在没有图形设备的环境可运行 |
| PR-35 | 离屏测试复用玩家绘制路径 | 同一场景、配置和帧 stamp 产生真实 GPU 图像；不另画一张近似“测试图” |
| PR-36 | 一次失败能留下可重放证据 | 输入、消息、tick、seed、内容 hash、设备、差异与错误可关联；无法重放的设备故障明确标注 |
| PR-37 | 优化有参考与不变量 | 批处理、实例化、缓存和拾取加速有小场景参考路径或独立 oracle；参考算法不随优化同步改成同一实现 |
| PR-38 | 改动可选择充分且必要的测试 | 影响图选测、未知变更兜底、关键门禁与全量发布验证都有定义，不能任意删测 |
| PR-39 | 视觉基线可审查 | 容差、遮罩、设备类别和版本固定；候选图不能自动成为“通过”的标准 |
| PR-40 | 能力不足不产生假通过 | passed/failed/blocked/skipped/not_run 分开；无 GPU、无平台、无真实后端不被折算成功 |
| PR-41 | 研究特性可独立评估 | 基线画质与算法路径分离，实验显式启用，有对比、已知限制与回退路径 |
| PR-42 | 测试设施自身可检测常见故障 | 有预期失败探针和抽样变异测试，确认错误确实能被 gate 发现 |

测试周期也必须可测：记录从启动检查到首个有效失败的时间、重放成功率、失败定位所需步骤、flaky 比例和跨平台剩余项。首版先建立测量，再确定预算；不能先宣称 AI 开发已缩短若干倍。

### 6 端到端玩家流程

#### 6.1 连接与进入地点

玩家打开项目，客户端校验本地配置与必需资源，连接适配器并完成协商。获得有效权威快照后显示地图与 UI。协商失败、资源缺失和网络中断必须区分，错误不能统一成空白窗口。

连接恢复期间可以继续查看上一幅画面，但画面与 UI 必须明确表明它尚未恢复为当前权威状态。是否允许排队输入按协议实现；不能在离线状态悄悄积累并随后重复执行危险或失效命令。

#### 6.2 点击与行动

玩家悬停门，客户端显示高亮和已披露的名称。玩家选中门，可使用后端提供的操作入口，也可在文本框描述任意行为。客户端立即显示选择与提交反馈，发送意图并等待。

后端拒绝时显示原因并清理等待状态；后端确认并更新门的权威状态后，客户端更新门的表现。开门动画可以被跳过或重复连接时不再播放，但权威门状态必须正确。

#### 6.3 2D 和 3D 表现

同一测试场景分别以 2D 和 3D 配置启动。玩家点击相应门板或精灵时均定位到相同逻辑门对象。界面中的名称、状态和行动语义不因表示模式改变。

切换方式可以是关闭后重新启动、重新加载表现配置或重新创建场景。首版不要求游戏运行中连续、无停顿地从 2D 变成 3D；更不要求自动生成缺失美术资源。

### 7 端到端 Agent 制作流程

1. Agent 创建或打开工程，读取 schema、资产索引与能力报告。
2. Agent 添加一个逻辑对象的表现绑定、一个交互代理和对应资产引用。
3. 如果需要新资产，Agent 写入可审查配方；首版配方只需产生 token、几何体或简单组合物件。
4. Agent 执行静态验证与变更影响规划，获取字段级错误；修复后构建标准资产。
5. Agent 运行固定场景与固定相机，等待必需资源就绪并输出截图及诊断。
6. Agent 执行语义输入测试，验证选中对象、发送命令和权威更新。
7. 失败时生成可重放证据与最小场景；修复后重跑受影响门禁。
8. Agent 汇报改动、验证证据与仍待人工判断的艺术质量。

Agent 不需要使用鼠标操作制作编辑器。视觉检查也不能省略：数据合法并不能证明模型尺寸合适、材质正确或 UI 可读。

### 8 首版非目标

- 制作编辑器、蓝图系统、资产商店、多人协作制作平台。
- 内置骰子、战斗、经济、叙事决策、游戏寻路或世界模拟规则。
- 任意后端的自动语义发现与无适配连接。
- 多个完整 renderer、通用 GPU 抽象层、动态加载任意 Rust 插件。
- MCP 服务、WebSocket 数据路线和共享内存传输的并行首版实现。
- 跨进程 GPU 零拷贝、跨设备显存互通、百万对象全量逐帧同步。
- 任意商业资产包直接导入、任意骨骼自动匹配、高质量角色资产自动生成。
- 大世界无缝流送、虚拟纹理、完整物理、复杂实时全局光照。
- HTML/WebView 客户端或以在线 AI API 为必要运行依赖。

这些非目标不会阻止日后扩展；其作用是让首版具备可结束的交付边界。

### 9 质量要求与完成定义

首版完成必须同时具备以下证据。

| 质量维度 | 必须提交的证据 |
|---|---|
| 产品闭环 | 2D 与 3D 完成同一套点选、行动、自由文本、结果更新流程 |
| 通用性 | 非 Rust 模拟后端运行记录与协议一致性报告 |
| 数据正确性 | 快照、原子增量、重连、重复消息和可见性测试 |
| Agent 可操作性 | 无编辑器完成内容与资产修改的命令记录、诊断和产物 |
| 视觉质量 | 固定相机截图，文字可读、比例正确、资源就绪，无明显错误占位 |
| 性能 | 锁定负载与画质的测量报告，数字注明环境和是否通过预算 |
| 可分发性 | 离线本地演示可启动，依赖与字体等资源齐全 |
| 可维护性 | schema、文档、fixture、实现及命令帮助一致 |
| 自研正确性 | GPU 生命周期、色彩、空间、透明、动画与输入具备参考结果和可定位失败 |
| 验证效率 | 快速反馈与按风险选测的实测记录；发布 gate 没有必需项被静默跳过 |

功能标为“完成”需要通过对应验收用例。“尚未测试”“工具不可用”“占位实现”必须明确记录，不能统一写成通过。

### 10 后续真实后端接入

完成首版通用闭环后，真实 TRPG 接入作为独立任务启动。实现者必须先读取目标仓库的当前版本、规则入口、可见状态 DTO、事件和文本流接口，再建立适配映射。

接入不得修改真实规则以迎合表现层，不得在 AGF 中重建规则或通过硬编码文字识别行动。若真实后端缺少某个公开状态，先记录缺口并设计其适配边界；不能伪造“已接入”的返回值。

社会模拟接入则需要额外确定兴趣区域、聚合与数据频率。首版协议为扩展留出边界，不保证所有海量数据适合 JSON 全量传输。任何 GPU 共享路径都属于独立能力和独立验收，不能影响一般 HTTP 与 SSE 后端的正确性。

## 02 Rust 架构

### 1 本版的架构决定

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

截至设计核验，wgpu 30.0.2、egui/egui-wgpu 0.37.0 与 winit 0.30.13 是候选版本；egui-wgpu 的公开依赖指向 wgpu 30 系列。**候选版本不等于本工程已编译通过**。M0 要联合解析这些依赖与 features、确定整个依赖树的最低工具链、跑最小 GPU/UI probe，再冻结 `Cargo.lock`、`rust-toolchain.toml` 和 `docs/dependency-baseline.md`。不独立升级其中一项造成两份不同主版本 wgpu 句柄。官方依据见 [07](#07-决策与来源)。

### 2 六个生产 crate 与一个测试工具 crate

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

### 3 状态所有权与数据流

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

### 4 核心接口与测试接缝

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

小场景参考路径与优化路径接收同一个 frame。两条路径使用同一稳定排序的 DrawItem 顺序；参考路径逐对象提交或使用简单算法，优化路径只对相邻兼容项批处理、实例化或裁剪；两者保持相同画质与可观察结果。几何拾取的参考 oracle 使用独立解析式而非再次调用待测的 production 函数。详见 [08](#08-自研渲染器)、[09](#09-测试体系)。

GPU 的 `Device`、`Queue`、内部 Handle 可出现在 render 与 client 集成接口中，这不违反后端隔离。egui-wgpu 使用同一 Device，不由 UI 组件私自新建设备。client 接收 renderer 提供的最终 UI 目标，在其上绘制 UI；最后的 capture 和 present 均在 UI 合成完成后执行。

### 5 调度、时钟与事件顺序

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

### 6 空间与场景

首版一个会话一个活动 scene。SceneDefinition 保存地图范围、可选方格、相机、静态装饰和环境。后端 View 保存动态实体与授权信息。新场景的状态与资产分开准备：协议可以已切换至新场景而资源仍加载，UI 显示 loading；旧场景不能继续接受游戏行为。

逻辑位置为 `{u,v,h}`：u 右/东，v 下/南，h 上。3D 为 `(u,h,v) * meters_per_map_unit`；2D 为 `(u,-v) * pixels_per_map_unit`。对象 yaw=0 朝 +v/+Z，正角绕 +Y 按右手旋转，+π/2 朝 +u。2D 深度顺序独立于高度字段。

方格中心为 `origin + ((col+0.5),(row+0.5))*cell_size`。拾取与绘图共享地图约定，但测试用手算标定点检查两者共同犯错的可能；至少覆盖非零 origin、非单位 cell_size、DPI 与 2D/3D 正交相机。3D clip depth 使用 0..1，与 OpenGL -1..1 约定不得混用。精确变换、pivot、逆映射与容差见 04、08。

地图只表达渲染和输入位置。点击地面是否能走、行动点是否足够、多层位置是否可达，均由后端判断。临时路径或范围覆盖层不是导航系统的权威计算。

### 7 资产、GPU 生命周期与热更新事务

CPU 资产阶段：Registered → Validating/Cooking → CpuReady 或 Failed。GPU 阶段：Queued → Uploading → GpuReady 或 Failed。资源状态不能用单个“loaded”掩盖依赖未就绪、shader 未建立或提交未完成。

内容提交使用单调 `content_generation`。异步任务携带 `{asset_id, content_generation, source_hash}`；晚到的旧任务不得覆盖新内容。CPU 包验证全部成功后建立候选；GPU 必需资源和依赖就绪后在帧边界换入。失败保留上一份有效内容，并在诊断中记录旧/新 generation 和失败阶段。

`RenderHandle` 至少有 slot、generation、device_epoch，索引复用要提升 generation；设备重建要提升 device_epoch。旧 handle 使用返回可诊断错误或开发占位，不静默指向新资源。GPU in-flight 资源退休以已完成 submission 或 API 保证为依据，不能用“过三帧一定安全”的猜测。

CPU 内容、shader 源、cook 元数据足以重建 GPU 内容。device loss 不重发后端命令、不清空已知权威事实；将图形状态切为 Recovering，保留网络与核心状态，重新选设备/建立资源；失败显示可操作原因或有序退出。失去 surface 与失去 device 必须区分，错误策略以锁定 API 为准。

热更新的回退范围也须区分：项目内容候选失败可继续旧有效内容；已经收到的后端场景变化不能因某张贴图失败而回滚成旧游戏事实。开发时允许带 ID 的缺失资源标记，正式验收要求所需资源全就绪且没有错误占位。

### 8 可测试性是公开的开发能力

开发工具可以观察 `Replica` 摘要、选择、UI 控件树、资源状态、帧 stamp、draw 统计、GPU 错误和 capture 结果。观察接口只读；修改游戏状态只能走后端协议。测试 runner 的 fixture/故障注入能力只作用于隔离测试进程。

为了让一次失败可复现，运行证据保留：引擎提交与 lock hash、内容 hash、suite hash、profile、算法路径、GPU/driver/API、viewport/DPI、seed、tick、输入、协议 trace、资源 generation、断言、图像及错误日志。症状定位按链路进行：消息 → reducer → presentation → picking/UI → GPU prepare → render pass → capture。最后一张截图不能成为唯一排错入口。

同一 suite 按能力运行三种范围：纯 CPU 状态验证、带真实设备的离屏渲染、带窗口的输入/生命周期。无窗口不等于无 GPU；软件 adapter 与物理 GPU 的结果分栏，不能相互冒充。具体门禁与机器格式分别见 09、10。

### 9 自主研究的边界

稳定产品接口为 wire、content、CLI/test 数据和逻辑空间；renderer 内部不是冻结 ABI。研究者可以改 pass 组织、材质、数据排列、绘制算法或引入新的 GPU 能力，前提是记录适用范围与可观测变化。

画质配置 `reference_v1` / `standard_v1` 与算法路径 `reference` / `optimized` 分开。研究分支用命名 feature、明确配置 hash 和对应测试场景启用。保持可运行参考路径，使错误可定位、性能改进可对比。若新特性改变合法画面，如更换光照模型，就提交对应基线提案与原因；不能要求不同模型像素不变。

不要求同时支持任意组合的实验 feature。每项实验声明兼容组合，默认关闭；相互冲突的组合启动即报错。成熟特性迁入标准配置前跑相关语义、图像、资源、性能与目标平台门禁。研究失败可回退到稳定配置，而不迫使后端或内容重写。

### 10 后端接入及未来 GPU 模拟

所有后端通过适配器提供可见 View、动作说明、自由文本入口和命令结果。Rust 适配器使用同一 protocol DTO；Python 等使用 JSON Schema 与 trace 合同。现有 TRPG 仓库需要实查，不能凭规格编造它的模块、数据库或 HTTP 路径。

低频策略数据优先通过兴趣区域过滤与聚合：区域颜色、流量、地块指标、代表人物。JSON/SSE 不负责传所有人口每帧完整状态。出现实际吞吐瓶颈后再加带版本的二进制列、共享内存或专用数据面，控制面仍保持会话与权限语义。

同进程 GPU 模拟扩展由 host 提供同一个 Device/Queue，显式声明 buffer usage、布局版本、读写阶段、generation、所有权和提交依赖。模拟 pass 与渲染 pass 统一排序；CPU 不需要每帧 readback全部数据。共享 wgpu 主版本不代表共享 Device；跨进程、跨 Device、跨 API 不承诺直接共享 Buffer。第一版只保留这一接缝，不交付假零拷贝示例。

### 11 发行与运行形态

玩家包包含 native 程序、已 cook 内容、中文字体、必要配置、资产来源与许可文件。玩家不需要 Rust 工具链、制作编辑器、Python、Blender 或 AI API。独立 Python 示例后端的运行依赖单列；发行可选择 Rust 本机后端，不能把“客户端无 Python”混同于“示例 Python 服务无需 Python”。

程序只关闭自己启动的后端子进程；远程连接用 HTTPS 与正常证书验证。日志不记录 auth token；开发 trace 保存必要公开状态并支持脱敏。窗口明确显示连接、同步与资源状态。

Windows x86_64/DX12、Linux x86_64/Vulkan、macOS arm64/Metal 是目标发布路径。Vulkan on Windows、软件 adapter 等另列可选覆盖。平台可构建、离屏可运行、窗口可交互、性能通过是不同证据；未验证的状态必须原样呈现。所有性能预算的唯一权威表在 06，图形正确性与测试门禁在 08、09。


### 12 已有 sound 事件的最小实现边界

wire 0.1 已有 `presentation.kind=sound`，content 已有 audio 类型；自研版要落实其处理，不能因为移除原引擎后忘记这一事件。基础音效作为 client 的独立 `audio` feature，采用 Rust 音频库（M0 联合核验并锁定 rodio 候选，见 07），不自研设备驱动。CPU 导入/解码和音频设备输出分开，`agf-core` 与无 GPU/无窗口工具构建不链接设备后端。

首版承诺 WAV PCM16、单声道/双声道、8–48 kHz、单片段不超过 30 秒；其它音频先离线转换。非空间音效以本地音量播放；不承诺 3D 混响、流媒体或音乐编辑。玩家可用本地静音选项；没有音频设备时显示一次 AUDIO_UNAVAILABLE，继续视觉与规则闭环，不重新播放积压事件。

sound 仍遵守 event_id 去重、after_revision 和 ttl：仅符合播放条件的 live 事件触发一次，replay 不重播。duration_ms 省略时播放自然长度，正数时取片段长度与该值的较小值，0 表示不播放。最多同时 16 个音效；超出时丢弃新的声音并记录 AUDIO_VOICE_LIMIT，但不丢弃对应权威状态消息。被丢弃或静音的 event 也记录已消费，重连不补播。

测试用内存输出 sink 验证去重、时长裁切、静音与并发上限，再由具备音频设备的平台做短人工播放检查。内存样本通过不证明真实设备有声音；纯渲染/协议资格与音频设备资格分别记录。该模块不能成为无 GPU CI 或全静音项目的必需外部设备条件。

## 03 后端协议

本章沿用 `agf/0.1` wire 合同。设计 v0.2 更换客户端渲染实现，不更改后端消息格式；测试注入与渲染诊断属于开发工具，不能混入后端权威状态。
本文定义 `agf/0.1` 的后端接入契约。它是待实施规格，不代表已有引擎或现有 TRPG 仓库已经提供这些接口。实现者必须先检查实际后端代码，再编写适配器；不得根据项目名称猜测现有路由、数据库结构或事件格式。

文中的“必须”是协议 0.1 的验收条件，“建议”是可以记录理由后调整的工程默认值。具体字段的机器验证以本交付包的 JSON Schema 为准；出现不一致时先修正文档、Schema 和样例，使三者一致，再开始实现。

### 1 协议的范围与权威边界

AGF 接收某位玩家当前可以看到的世界投影，并发送玩家意图。协议不传输完整规则世界，不运行骰子、战斗、经济、任务、导演或大模型推理规则。

| 参与者 | 负责的内容 |
| --- | --- |
| 游戏规则后端 | 游戏事实、行动合法性、身份与控制权、持久存档、规则副作用 |
| 后端适配器 | 将规则世界转换为当前玩家可见的 View；生成稳定对象引用、动作描述、增量、结果和叙事 |
| AGF 核心 | 验证协议、维护 View、管理连接与命令状态、把已验证变化交给表现系统 |
| AGF 客户端 | 地图绘制、相机、选择、拾取、界面、动画、特效、临时叙事文本 |
| 开发 CLI | 构建和验证项目、离线场景修改、开发诊断、截图及测试 |

后端接入的含义是实现本契约或编写适配器，不是把任意后端地址填入配置便可自动运行。

开发 CLI 不能成为游戏规则后门。它可以修改开发项目文件；连接游戏会话时，玩家行为仍须走经过授权的 commands 接口。改变相机和选中对象是本地表现操作，改变生命值、物品归属或行动结果是后端操作。

v0.1 只有一种线上传输：HTTP POST 命令，加 SSE 服务端消息流。一个 session 同时只有一个活动 scene、一个玩家可见 View 和一条活动 SSE 连接。不同时实施 WebSocket、gRPC、共享内存或通用动态插件 ABI。

### 2 标识符与版本

| 字段 | 类型 | 定义 |
| --- | --- | --- |
| protocol | 固定字符串 | v0.1 为 `agf/0.1`，不能用客户端软件版本代替 |
| client_id | 字符串 | 客户端实例标识；一次运行及其重连期间保持稳定，不是身份凭证 |
| session_id | 字符串 | 服务端创建的已授权会话标识，绑定游戏及已验证参与者 |
| epoch | UUID 字符串 | 当前投影视图流的世代；隔离旧世界或旧权限上下文的消息 |
| seq | JSON 安全整数 | 同一 session、同一 epoch 中的服务端消息序号，第一条为 1 |
| revision | JSON 安全整数 | View 的版本，初始为 0，只有提交状态变化才增加 |
| command_id | Id 字符串 | 一次玩家意图的稳定标识；客户端建议生成 UUID，查询和重试不得换 ID |
| entity.id | 字符串 | AGF View 中的可视对象 ID，与渲染器内部实体句柄无关 |
| entity.object_id | 可选字符串 | 后端给出的逻辑对象引用；多个可视对象可以指向同一逻辑对象 |

JSON 安全整数范围固定为 `0..=9007199254740991`。Rust 使用受约束的 `u64` newtype，反序列化和构造时都验证范围；禁止负数、小数、越界数值以及先转 `f64` 再转整数。`seq` 的下限为 1。

`seq`、`revision`、`base_revision`、`observed_revision`、`after_revision`、非 null 的 `applied_revision` 和 `chunk_index` 必须使用普通十进制整数字面量，不能出现小数点或指数记法。例如 `1` 合法，`1.0`、`1e0` 即使数学上等于整数也必须拒绝，返回 `COUNTER_INTEGER_ENCODING`。`chunk_index` 仍遵守其自身的 0 至 4095 上限。JSON Schema 的 integer 判断不足以独立执行这一词法限制；线上编解码必须通过 Serde 的整数反序列化或专门 codec 检查原始数字表示，不能先经 f64 或会规范化数字的通用解析器丢失字面量信息。对应 negative fixture `counter-float-lexeme` 和 `after-revision-float` 必须被拒绝。词法检查只针对这些协议结构位置；业务 args 可以合法使用 revision 等同名字符串键，不得全局递归按键名误判。

本协议选择安全整数以简化跨语言样例，并不允许无界 `u64` 数值直接进入 JSON。任一计数即将耗尽时，在旧范围内发送重同步通知，建立新 epoch，再从 snapshot 的 seq=1、revision=0 开始。除 epoch 之外的通用 Id 长度为 1 至 128 字符，并遵守 Schema 的字符范围；UUID 是新操作 ID 的生成建议，不是通用 Id 的唯一合法形式。

epoch 在后端重启、载入另一世界、玩家可见权限的根上下文改变或计数耗尽时更换。普通断线重连和同一世界的完整快照恢复通常保留 epoch。切换本地 2D/3D profile 不改变 epoch 或 revision。

客户端不能依赖 seq 与 revision 相等：一条动画、结果、流式文本或会话通知会增加 seq，但不会增加 revision。后端模拟 tick 可以作为扩展信息传入，不能替代上述任何计数。

### 3 会话握手与 HTTP 接口

| 方法与路径 | 用途 | 关键行为 |
| --- | --- | --- |
| `POST /v0/sessions` | 建立会话 | 验证身份，选择协议和能力，返回 session_id、epoch 及连接限制 |
| `GET /v0/sessions/{id}/events` | SSE 消息流 | 首次连接发 snapshot；重连按 Last-Event-ID 恢复 |
| `GET /v0/sessions/{id}/events?mode=snapshot` | 强制完整同步 | 在一致性屏障上取得当前快照，再接实时消息 |
| `POST /v0/sessions/{id}/commands` | 提交动作或自由文本 | 返回接受回执；游戏行为结果通过 command.result 返回 |
| `GET /v0/sessions/{id}/commands/{command_id}` | 查询操作状态 | 解决提交响应丢失和重连后的不确定性 |

握手请求 type 为 `session.request`，提交 `client_id`、`protocols:["agf/0.1"]`、`client:{name,version}`、`project_id`、`content_hash` 和 `capabilities`。v0.1 只接受一个已知协议，不必提前实现复杂版本协商。project_id 标识使用的内容项目；具体游戏世界与玩家身份由宿主后端的认证和路由上下文确定，不能只凭客户端填写的项目名授权。

握手返回 type 为 `session.accepted`，包括 protocol、session_id、epoch、content_hash、capabilities、controlled_actor_ids、heartbeat_ms 和 limits。content_hash 必须与当前项目包一致；不一致时拒绝进入 Ready，并报告内容版本不匹配，不能默默用另一套 prefab 继续运行。哈希计算规则见资产与项目打包规格。客户端不能凭自己声明的能力推断服务器支持；controlled_actor_ids 是当前控制集合提示，后端每次执行仍重新验证。

会话必须绑定已验证身份及可访问的游戏。原型本机模式可使用随机生成的本地凭据，并只监听回环地址；该模式须在配置中明确标识为本机开发模式。远程服务的认证由宿主后端负责，AGF 不另外创造一套账号系统。凭据不能放入 URL、录制文件或普通日志。

客户端请求中的 `session_id` 必须与 URL 及凭据对应。`client_id`、`actor_ids`、`object_id` 或任意自报 player 字段都不能取代身份认证。

HTTP 接受回执只代表命令已经被接收和登记，不代表后端游戏行为成功。后端不能为了等待长时间模型输出而一直不返回接受回执；慢任务继续通过 SSE 返回结果和叙事。

建议的 HTTP 状态分类：

| 状态 | 使用场景 |
| --- | --- |
| 201 | 新 session 建立 |
| 202 | 新命令已登记，正在处理 |
| 200 | 查询、重复命令的已有回执或已有结果 |
| 400 | 消息结构、参数类型或协议字段非法 |
| 401 / 403 | 未认证或无权访问，不应无限重试 |
| 409 | command_id 被用于不同操作、epoch 过期或明确的前提冲突 |
| 410 | session 已失效，需重新握手 |
| 413 | 消息超过大小限制 |
| 429 | 请求超过服务端明确的速率或并发限制 |
| 503 | 暂时不能接收新请求，应按服务端提示退避 |

门已锁住、行动失败或骰子检定失败属于规则结果，应通过 `command.result` 表达，不应一律伪装成网络故障。

### 4 服务端消息信封

所有有序服务端消息使用同一信封：

| 字段 | 必须 | 说明 |
| --- | --- | --- |
| protocol | 是 | `agf/0.1` |
| session_id | 是 | 当前已授权会话 |
| epoch | 是 | 当前流世代 |
| seq | 是 | 本消息在此流中的顺序 |
| delivery | 是 | `live` 或 `replay`；仅标识本次发送是否为保留消息补发 |
| type | 是 | 下表六类消息之一 |
| payload | 是 | 与 type 匹配的有类型消息体 |

| type | 消息体职责 | 是否改变 revision |
| --- | --- | --- |
| view.snapshot | 完整替换可见状态，含 `{revision, view}` | 建立或恢复指定 revision |
| view.patch | 原子更新，含 `{base_revision, revision, ops}` | 是，恰好增加 1 |
| presentation | 动画、镜头、音效、浮动提示等一次性表现 | 否 |
| command.result | 某个 command_id 的成功、拒绝或执行失败结果 | 否 |
| narration.delta | 流式文本的临时增量 | 否 |
| session.notice | 同步完成、需要重同步、进度和可恢复通知 | 否 |

`delivery` 是传输元数据。重发同一消息时 seq 和 payload 保持不变，只将 delivery 标成 replay；重复检测依赖消息身份，不比较整个线上包的原始字节。live 表示当前发送，并不授权跳过 seq 或 revision 检查。

核心消息种类未知、字段不符合 Schema 或协议版本不匹配时，客户端应报告结构化协议错误并停止继续应用。v0.1 的 session.notice.code 也按 Schema 中的枚举严格验证，不静默接收未知代码。已知通知只执行它规定的连接或提示行为，不得自行改写 View。扩展只能通过明确的新规格或已协商能力加入，不能把忽略任意未知字段当作兼容机制。

SSE 编码使用 `text/event-stream` 和 UTF-8。每条完整消息的 `id` 为 `epoch:seq`；`data` 为上述 JSON 信封，SSE 的 `event` 固定为 `agf`；具体业务类型只读取 JSON 信封的 type。心跳使用不含业务 data 的 SSE 注释。客户端以完整消息为单位解析，不能把一次网络读取等同于一条消息。

### 5 View 数据模型

完整快照的形状固定为：

```text
view.snapshot.payload
  revision
  view
    scene_id
    entities
    ui
    visibility
    overlays
```

每个 ViewEntity 包含：

| 字段 | 用途 |
| --- | --- |
| id | View 内唯一、稳定的可视对象身份 |
| object_id | 可选后端逻辑对象引用；pickable=true 时必须存在 |
| prefab | 项目资产清单中已声明的 prefab 标识，不是任意磁盘路径或下载地址 |
| pose | `{u, v, h, yaw_rad}` 规范位置与旋转 |
| state | 预声明视觉状态的 Id 字符串，例如 default 或 opened；不得复制完整规则对象 |
| label | 可选玩家可见名称 |
| pickable | 是否参加视觉拾取；不是规则授权标志 |
| actions | 后端当前声明的快捷动作描述 |

`object_id` 与 `id` 不可混淆。地图游戏拾取首先获得 entity.id，再读取 object_id。v0.1 中 pickable=true 必须有 object_id；没有逻辑引用的装饰对象仅显示，不参与玩家游戏目标拾取。开发工具的资产检查可使用视觉 ID，但不能据此绕过后端。向规则后端发送目标时使用后端认可的对象引用，不能把内部场景句柄数值、数组索引或本地碰撞体句柄当成业务目标。

同一个逻辑对象可以对应多个可视对象，例如城镇的建筑、名称标签和旗帜。反过来，大量后台人口也可以只对应一个聚合图标，协议不要求每个规则对象都创建可视实体。

`ui` 包含 log、inspection、inventory、actions、status_text 和 input_enabled；它是数据视图，不是任意可执行组件树。log 最多保留当前窗口的 200 条记录，完整历史属于后端存储。`visibility` 是 all 或有限 grid 模式；`overlays` 是路径线、范围、标记等表现辅助。不能把客户端任意执行的代码塞入这些字段。

grid 模式的单元索引采用行优先 `index=row*width+column`，每个索引必须小于 width*height，visible_cells 必须是 explored_cells 的子集。实体 ID、overlay ID 及日志 message_id 在对应集合中唯一。以上是 Schema 类型验证之外必须实施的语义校验。

### 6 坐标与场景替换

规范坐标使用地图空间 `{u,v,h}`：u 向右或东，v 向下或南，h 是高度。SceneDefinition 声明 `meters_per_map_unit`。

- 3D 世界映射为 `(x,y,z)=(u,h,v)*meters_per_map_unit`。
- 2D 世界 XY 映射为 `(u,-v)*pixels_per_map_unit`。
- 2D 绘制排序、图层和脚点排序独立于逻辑高度。
- `yaw_rad` 是绕 3D +Y 轴的右手弧度旋转；模型根朝向由 prefab 配置补偿。
- 矩形格中心包含 Scene.grid.origin：`u=grid.origin.u+(column+0.5)*cell_size`，`v=grid.origin.v+(row+0.5)*cell_size`。不能假定所有地图原点都是零。

前端只把拾取结果转换成地图目标或逻辑对象引用。是否能移动、距离如何计算、路径是否通行、是否消耗行动点，都由后端决定。前端可以显示后端给出的路径或范围 overlay。

当前 scene_id 改变时，必须通过完整 snapshot 原子替换场景状态，并清除旧场景选择、拾取缓存、局部详情、临时动画和叙事缓冲。若服务端需要主动切换场景，应先发 `session.notice` 的重同步通知，使客户端进入 Synchronizing，再进行新快照同步。不能把不同场景的实体 patch 混在同一个未切换的 View 中。

### 7 Patch 原子性

v0.1 仅使用这些有类型操作：

| 操作 | 语义 |
| --- | --- |
| entity.upsert | 按 id 新建或用完整记录替换 ViewEntity |
| entity.remove | 按 id 删除 ViewEntity |
| ui.replace | 完整替换当前 UI 数据 |
| visibility.replace | 完整替换当前可见性数据 |
| overlay.upsert | 按稳定 ID 新建或替换覆盖层 |
| overlay.remove | 按 ID 删除覆盖层 |

操作字段的精确名称以 Schema 为准。entity.remove 删除未知 ID 时返回 UNKNOWN_VIEW_ENTITY，overlay.remove 删除未知 ID 同样属于引用错误；整批拒绝并重同步，不静默按无操作处理。已经收到过的整条消息在 seq 层去重，因此操作层不需要用重复删除掩盖状态不一致。一次 patch 内操作按数组顺序执行，最终状态必须满足全部不变量。

提交算法：

1. 验证信封、消息大小、操作数量和字段类型。
2. 确认 `base_revision == current_revision`，且 `revision == base_revision + 1`。
3. 在暂存状态或等效事务性变更集合中按顺序执行全部 ops。
4. 检查最终对象 ID、引用、场景归属、数值范围和各模块不变量。
5. 一次性提交最终状态和新 revision，再通知渲染映射与 UI。
6. 任一步失败都保持旧状态、旧 revision，报告错误并请求完整同步。

不允许前半批对象已经出现在画面上，后半批失败后又留下混合状态。实现不必每次复制整张大地图，但对外语义必须等同于整批事务。

资产尚未加载或加载失败，不等同于协议无效。有效 prefab 引用在加载期间显示可拾取占位物；资源错误由资产诊断报告，不能让权威逻辑对象凭空消失。未在项目清单声明的 prefab 则是明确的数据校验错误。

### 8 玩家命令与动作描述

客户端命令包含以下字段：

| 字段 | 定义 |
| --- | --- |
| protocol | `agf/0.1` |
| type | `player.command` |
| session_id | 当前会话，与路由和认证一致 |
| epoch | 玩家发起意图时所在的视图世代 |
| command_id | 本次意图的稳定 Id，建议生成 UUID |
| observed_revision | 玩家发起意图时已经应用的 View 版本 |
| actor_ids | 请求执行行为的后端主体引用，可为空，所有控制权由后端验证 |
| input | action 或 intent 二选一的有类型结构 |

action 的结构为 `{kind:'action', action_id, targets, args}`。动作来自后端当前声明的 ActionDescriptor，包含 action_id、label、target_kind、enabled、可选 disabled_reason 和 fields。fields 使用 key、label、value_type、required，以及适用的 options、minimum、maximum、default；基础类型限定为 string、integer、number、boolean、enum。args 是最多 32 个标量字段的对象；后端必须再次检查参数类型、必填项、范围和枚举取值，不实现任意 JSON Schema 到通用 UI 的映射系统。

targets 元素只有两种：`{kind:'object',object_id}` 或 `{kind:'point',scene_id,position:{u,v,h}}`。target_kind=none 要求无目标，object 要求一个对象目标，point 要求一个地图点目标，selection 要求一个或多个不同的对象目标。对象引用不能用裸字符串目标或 ViewEntity.id 混代。

intent 的结构为 `{kind:'intent', text, context:{selected_object_ids, point?}}`；可选 point 为 `{scene_id,position:{u,v,h}}`。自然语言是正式输入，鼠标选择和地图位置提供上下文。前端不能用硬编码关键字表替代后端意图理解，也不能强制用户先选择有限动作菜单。

`observed_revision` 说明玩家观察到了哪个状态，不意味着任意世界变化都会使操作无效。后端应重验证目标存在性、主体控制权、动作前提及参数。若相关前提已失效，返回具体的拒绝理由或 `STALE_VIEW`；如果变化与本动作无关，可以正常执行。对于确实依赖精确快照的操作，后端可以明确要求重新确认。

客户端可立即显示鼠标选择、等待指示和操作排队状态。它不能提前把扣血、开门、移动完成、物品消耗等规则结果写入权威 View。

#### 8.1 战术交互扩展（`agf-interaction/0.1`，增量、可选字段）

版本说明：wire 仍为 `agf/0.1`；以下字段全部可选、只增不改，旧后端不发送、旧客户端忽略即可。能力名 `agf-interaction/0.1`，语义见 docs/research/interaction-contract.md。

快照（`view`）新增：

| 字段 | 形状 | 含义 |
| --- | --- | --- |
| `view.interaction` | `{mode, allow_switch?, party[], turn_mode?}` | 交互模式（`tactical_click` / `third_person`）与可控角色列表（契约中的 `party[]`，即头像栏顺序和 1..N 热键） |
| `view.turn` | `{mode, active_actor?, movement_budget_m?, round?}` | 回合模式、当前行动者、本回合剩余移动距离；全部由后端决定，引擎只显示 |
| `entities[].interactable` | `{verbs[], facts[]?, hostile?}` | 目标提供的动词（第一个是左键默认动作）与悬停提示短事实 |
| `entities[].actions[].tactical` | `{name?, icon?, range_m?, target, area?, cost?, anim?, sound?, effect_hook?, verbs[]?}` | 动作的战术表现：`target` 为 `single`/`self`/`ground_point`/`cone`/`circle`；射程环、范围模板、动画与音效钩子；`cost.available` 与 `disabled_reason` 由后端给出，引擎不计算可用性或效果 |

命令新增 `input.kind = "move"`：`{kind:"move", path:[MapPosition...], gait:"walk"|"run"}`，`actor_ids` 为移动的角色。后端接受、裁剪（如回合制移动预算）或拒绝；裁剪结果由 `command.result` 的 message 与随后的快照/patch 中的实际位置表达。战术动作沿用已有 `kind:"action"`：`action_id` 来自 `actions[]`，单体目标用 `{kind:"object"}`，地面点用 `{kind:"point"}`。`select` 只在本地，不上线。

时序：实时模式下客户端在点击当帧开始本地预测移动，后端结果到达后与之对账（裁剪则改走被批准的终点，拒绝则停下）；回合制下移动等待接受后才开始。重试遵守 §9：重发复用原 `command_id` 与原负载，状态 `unknown` 时先查询，不换新 ID 重做。Rust 实现：`agf_core::tactical::commands`（命令、追踪器、本地演示权威）；`agf_protocol::wire::validate_command` 校验命令形状。

### 9 命令身份 去重与结果恢复

去重作用域为服务端确认的游戏、已验证主体与 command_id。client_id、session_id 或 epoch 变化不能自动将同一意图变成新动作。

服务端顺序必须如下：

1. 验证当前请求确实有权使用该会话并访问该游戏。
2. 按已验证身份与 command_id 查已登记操作。
3. 检查同一 ID 的逻辑负载一致性。逻辑负载包含 actor_ids 和 input；重连路由元数据不应让已登记操作失去身份。
4. 相同负载返回已有回执或结果，不再次执行；负载不同返回 `COMMAND_ID_REUSED`。
5. 对尚未登记的新操作检查 epoch、observed_revision 和实际游戏前提。
6. 原子登记操作身份后再派发后端执行，避免两条并发相同请求都进入规则层。

JSON 对象键的排列不影响逻辑负载一致性；数组顺序按 Schema 定义，不能任意重排。客户端应保存待处理意图的原始结构，重试时不修改操作内容。用户确实要再次做相同动作时才生成新 command_id。

`command.result` 包含 command_id、status、code、message、applied_revision；status 限定为 succeeded、rejected、failed。succeeded 必须给出 applied_revision，拒绝或失败可以为 null。已知成功不代表动画已经播完，动画不能阻塞规则结果确认。applied_revision 指本结果对应的权威 View 版本；仅查询信息而未改变世界的成功动作可以引用当前版本。

接受回执 type 为 command.receipt，status 为 accepted 或 duplicate。查询返回 type 为 command.status，status 为 pending、terminal 或 unknown；terminal 携带完整 CommandResult，pending 和 unknown 的 result 必须为 null。结果不确定由查询状态 unknown 表达，不伪造成一个失败的 command.result。

POST 超时时，客户端不能假定后端未收到请求。先保留原 command_id 并查询；需要重试时仍用原 ID。GET 查不到操作也不意味着旧副作用一定没有发生，尤其在后端重启后。

协议提供稳定命令身份、重复检测与结果查询，不承诺跨任意后端的绝对 exactly-once。需要跨崩溃保证时，适配器或后端必须把去重记录与游戏状态提交放入可靠事务。若实际后端做不到，报告 `unknown`，让玩家或宿主后端处理；不得悄悄换 ID 自动重做。

握手中的 dedup_retention_ms 是终态结果至少保留的时间，从操作进入终态开始计时；尚未完成的操作记录不能因保留窗口到期被驱逐。未完成数量受 max_pending_commands 限制，上限为 32。超过已知去重窗口、遇到后端重启或收到 unknown 后，不允许无条件自动重试；必须先解决结果不确定性。

AGF 表现层不为这一机制引入独立游戏数据库。后端已有持久化方案继续由后端维护。

### 10 连接状态机与续传

客户端状态为 Disconnected、Connecting、Synchronizing、Ready、Reconnecting、Failed、Closed。

| 当前状态 | 事件 | 下一状态与行为 |
| --- | --- | --- |
| Disconnected | 用户连接 | Connecting，提交握手 |
| Connecting | 握手成功 | Synchronizing，建立 SSE |
| Synchronizing | 快照或连续补发完成，收到 sync_complete | Ready，开放游戏命令 |
| Ready | 网络断开或超时 | Reconnecting，保留最后画面但停止依赖旧状态的新命令 |
| Ready | seq 缺口、base_revision 错误、服务端重同步通知 | Synchronizing，关闭旧流并强制 snapshot |
| Reconnecting | 会话仍有效 | Synchronizing，尝试 Last-Event-ID 恢复 |
| 任意非关闭状态 | 不可恢复认证或协议错误 | Failed，显示可操作诊断 |
| 任意状态 | 用户退出 | Closed，释放连接与队列 |

SSE 的 `Last-Event-ID` 为最后一条完整解析并成功应用消息的 `epoch:seq`。只收到字节但尚未应用的消息不能提前作为断点。只有同时持有与断点相匹配的 View 状态时才允许续传；客户端重启后若只保存了 ID 而没有状态，必须请求 snapshot。

所有初次连接、完整快照和断线续传都必须以 delivery=live 的 session.notice code=sync_complete 结束同步阶段。快照可以先显示，但在该通知到达前游戏命令保持禁用。

服务端保留有界续传窗口。建议默认最多 10,000 条消息、64 MiB 或 5 分钟，任一先达到便裁剪。此窗口只是断线恢复缓存，不是规则存档或永久审计日志。

恢复流程：

1. epoch 匹配且断点仍有效：补发 seq+1 起的连续消息，发送 `session.notice` 的 `sync_complete`，再发送实时更新。
2. 断点过期或客户端使用 `mode=snapshot`：在串行投影输出器上取一致快照，为快照分配新的 seq，再从同一屏障接上实时更新。
3. session 已丢失：返回 SESSION_GONE，重新握手；旧操作先查询其身份，禁止作为新动作重发。
4. 新 SSE 连接接管同一 session 时，旧连接及其回调必须失效。客户端可使用本地 connection_generation 丢弃旧任务的迟到回调；它不必进入线上协议。

正常 Ready 状态下只接受 seq=last_seq+1。重复 seq≤last_seq 的消息忽略，不重复追加文本、播放音效或触发回调。seq>last_seq+1 表示出现缺口，必须进入重同步。

唯一例外是显式 Synchronizing 状态中的 snapshot：同 epoch 允许其 seq 跳到当前基线。客户端原子替换 View 和 revision，将 last_seq 设置为该快照序号，再丢弃旧队列。snapshot 的 revision 不得倒退到同 epoch 已知状态之前；若服务端意图恢复更早的世界，必须建立新 epoch。

delivery=replay 的 view.snapshot、view.patch、command.result 和必要会话通知按状态规则应用；presentation 和 narration.delta 默认只推进 seq，不播放、不追加临时正文。最终文字由 UI 日志状态补齐。重放的旧 sync_complete 仅推进 seq，不进入 Ready，也不报错；收到本轮 delivery=live 的 sync_complete 后进入 Ready。先前已播放事件不得因为重连再次播放。

sync_complete 使用现有 session.notice 类型，是同步结束的一条普通有序消息。不能仅等待下一条 live 业务消息来猜恢复完成，因为世界静止时可能一直没有新业务消息。

### 11 一次性表现与流式叙事

presentation 包含 event_id、after_revision、kind、可选目标和表现参数，以及 ttl_ms。kind 首版限定为 animate、float_text、camera_focus、sound；按 kind 读取 target_view_id、clip、text、asset_id、duration_ms 等适用字段。

服务端通常先发送状态变化，再发送表现。对于 after_revision 尚未达到的 live 表现，客户端只允许放入有界等待队列；依赖达到且目标仍有效才播放。ttl_ms 从本地收到完整消息时使用单调时钟计时，依赖等待期间超时便丢弃。delivery=replay 的表现直接跳过，不用 ttl_ms 判断历史新旧。TTL 不改变权威 View，也不代表网络中事件的实际年龄。

门打开必须是 View 中的状态，开门动画只是视觉过渡；角色死亡、掉落物、生命值、任务结果同理。一次性动画超时、丢弃或未重放，不能改变最终规则事实。

运动和动画使用独立的表现变换进行插值，不能反向修改 View 中的规范 pose。对象被移除时，其本地动画和特效引用也必须被清理。

narration.delta 使用 message_id、chunk_index 和 text。chunk_index 从 0 开始，当前 Schema 最大为 4095；单块 text 最多 4096 字符。客户端按消息和块序号去重，不能重复追加重发块；缺少块时不能自行编造缺失文字。最终权威全文通过 patch 写入 UI 或日志状态，并覆盖临时缓冲。

v0.1 重连后可以清空未完成的临时正文，保留“生成中”提示并等待最终状态。若后续要即时恢复半段输出，应增加明确的正文替换语义，不能让客户端用零散后续增量重建未知前缀。

快照必须包含当前 UI 日志窗口内已完成的玩家可见叙事，最多 200 条；单条最终文本最多 16384 字符。更长历史不自动进入 snapshot，由后端保管。一次性 delta 流不是存档；保存完整规则进度仍由后端负责。

### 12 可见性与信息边界

后端适配器必须按当前会话过滤实体、属性、动作、界面和文字。不能把隐藏 NPC 的完整信息发给客户端再设置 pickable=false 或 visibility=false。

对象离开可见范围时，相关详情与旧动作入口必须在同一个状态提交中失效。UI 不能继续显示已经失去访问权的隐藏属性。前端的选中状态和缓存需随之清理。

战争迷雾或黑色覆盖层不等于资源保密。若完整秘密房间已经写进随项目发给客户端的地图文件或纹理，用户仍可读取这些资产。v0.1 保证协议过滤，不承诺已下载资产不可被查看；需要隐藏地图布局时，项目必须拆分资产并由宿主按权限提供，后续再扩展受控分块加载。

### 13 资源限制与背压

默认限制按解码、解压后的内容计算：

| 项目 | v0.1 默认 |
| --- | --- |
| 单 snapshot | 8 MiB |
| 单 patch | 1 MiB |
| 单 patch 操作数 | 不超过 512 |
| 客户端待应用队列 | 最多 256 条消息或 16 MiB，任一先到即触发处理 |
| SSE 心跳 | 每 15 秒一条注释，不占 seq |
| 失联判定 | 45 秒未收到任何有效连接活动 |
| 重连退避 | 0.5 秒开始，指数增加，最大 10 秒并加入抖动 |

表中是默认值；握手可下调消息上限。若握手采用非默认 heartbeat_ms，失联阈值为 max(45000 ms,3*heartbeat_ms)，避免合法慢心跳被提前误判。快照应在独立的受限同步缓冲中构建或解析，不能因为将大快照拆成网络分块而绕过总大小限制。所有超限都返回明确错误，不分配无上限队列。

服务端可以在分配 seq 之前合并尚未发布的位置变化；已经编号的消息不能静默丢掉。客户端持续跟不上时，应停止当前流并恢复最新快照，不能继续显示漏掉更新的混合状态。

模型等待时间不使用 45 秒连接超时来判定失败：只要心跳或进度存在，长任务可以继续。每类操作的业务超时由后端明确声明，结果状态与网络连通状态分开。

渲染帧率与视图发布频率分离。v0.1 不通过 SSE 每帧发送全部世界，也不承诺百万对象 JSON 同步。后续批量实例、地图分块和 GPU 数据通道使用另行协商的能力；不会悄悄改变当前 DTO 含义。

### 14 Rust 实现位置

自研版采用六个生产 crate，测试工具单列；不因本协议额外创建大型服务端框架。

| crate | 本协议相关职责 |
| --- | --- |
| agf-protocol | DTO、标识符、受约束整数、Serde 编解码、Schema、结构化错误 |
| agf-core | View 存储、原子 patch、revision 验证、会话与命令状态机及不依赖渲染器的状态逻辑 |
| agf-assets | prefab/资产引用验证、导入与 cook 诊断 |
| agf-render | 自研 GPU 绘制、资源句柄与占位几何；不处理后端协议状态 |
| agf-client | transport 模块承载 HTTP/SSE；协调表现映射、资源加载、玩家交互与 UI 命令状态展示 |
| agf-cli | 正式命令入口；协调协议校验、回放、示例后端与自动验收 |

网络、模型和资产等待不得阻塞原生窗口主线程。网络任务把已限流的 DTO 放入有界队列，客户端在明确的帧阶段验证并提交状态。

协议记录回放的目标是重建相同规范 View 和命令轨迹。它不自动证明后端规则可复现，也不保证不同 GPU 或驱动产生逐像素相同的截图。

如后续增加同进程适配器，它重用同一 DTO 与状态机，但可以省去 JSON 编解码。共享 Rust 语言并不意味着不同版本或不同 Device 的 wgpu Buffer 可以直接共享。

### 15 协议验收清单

| 编号 | 场景 | 通过条件 |
| --- | --- | --- |
| PRO-01 | 初次握手与快照 | 未收到同步完成前不允许游戏操作；Ready 后 View 完整且 revision 正确 |
| PRO-02 | 连续 patch | 每批 revision 恰好加一；最终状态符合预期 |
| PRO-03 | 半批失败 | patch 前几项合法、最后一项非法，旧状态与 revision 完全保留 |
| PRO-04 | 缺失消息 | 跳过一个 seq，停止应用后续变化并恢复快照 |
| PRO-05 | 重复消息 | 重复 seq 不重复动画、日志、回调或状态变更 |
| PRO-06 | 续传窗口过期 | mode=snapshot 原子接上实时流，没有漏掉屏障后的更新 |
| PRO-07 | 旧连接迟到 | 新连接的状态不会被旧流回调覆盖 |
| PRO-08 | 命令响应丢失 | POST 已受理但客户端超时，原 ID 查询或重试后规则执行计数仍为一次 |
| PRO-09 | ID 复用冲突 | 相同 command_id 换成不同 input，收到明确冲突 |
| PRO-10 | 身份伪造 | 非本会话可控 actor 和不可见 target 被后端拒绝 |
| PRO-11 | 状态独立于动画 | 跳过开门表现后，快照中的门仍显示已打开 |
| PRO-12 | 资产失败 | 已声明资源加载失败时对象仍可识别、可拾取并显示占位诊断 |
| PRO-13 | 叙事中断 | 重复块不重复追加；最终日志覆盖临时文字且只保留一份 |
| PRO-14 | 新 epoch | 旧场景状态、选择、效果和临时叙事不进入新视图 |
| PRO-15 | 队列超限 | 内存和消息数受限，明确重同步，无静默丢状态 |
| PRO-16 | 2D 与 3D | 同一 View 在两种 profile 下拾取到相同 object_id 和动作目标 |
| PRO-17 | JSON 数值边界与词法 | 2^53-1 被接受；越界、负数、1.0 与 1e0 计数被拒绝；counter-float-lexeme 返回 COUNTER_INTEGER_ENCODING |
| PRO-18 | 后端无关性 | 独立 mock 后端与实际已核实的 TRPG 适配器使用同一前端协议，不修改核心规则逻辑 |

实际 TRPG 适配器验收必须记录检查过的仓库、提交、真实接口以及仍缺失的能力。没有访问实际仓库时，交付标记为 mock 已通过、真实适配待核实，不能写成已经接入。

### 16 资料与设计取舍依据

以下来源只支持对应协议事实，项目架构和预算是本规格的设计决定。

- WHATWG HTML Standard，Server-sent events：规定 SSE 的 UTF-8、text/event-stream、事件 ID、Last-Event-ID 等机制。它不提供业务去重事务或本规格的快照语义。https://html.spec.whatwg.org/multipage/server-sent-events.html
- RFC 8259，JSON：说明 JSON 格式和数字精度的互操作边界。本规格据此限制计数为 JSON 安全整数。https://www.rfc-editor.org/rfc/rfc8259
- JSON Schema Draft 2020-12：用于验证协议、配置和工具参数。https://json-schema.org/draft/2020-12

## 04 资产与交互

设计版本 0.2（自研渲染版）　编写日期 2026 年 11 月 21 日

协议仍为 `agf/0.1`，内容仍为 `agf-content/0.1`；版本号没有因换渲染器而改变。

本文件定义 AGF 首版表现能力、资源导入边界、Agent 制作资产的流程，以及可执行的验收条件。目标是让 Codex 能实现一个原生桌面表现层：同一份后端可见状态和同一份录制，分别用 2D 地图与 3D 地图展示，支持鼠标交互和中文游戏 UI。本文是实现要求，文中的性能预算、导入功能和验收项尚不代表已实现或已通过。

协议字段以 `schemas/agf-v0.1.schema.json` 和协议文档为准；项目、资产清单、表现配置及 recipe 的字段以配套 content schema 为准。CLI 的精确命令、参数、退出码和 JSON 返回值由 Agent 接口文档统一定义。本文不另行创造第二套文件格式或命令语法。

### 1 固定技术决策与包边界

#### 1.1 首版技术路线

首版使用 Rust + wgpu + WGSL 自研渲染器；winit 提供原生窗口和平台事件，egui、egui-winit、egui-wgpu 提供原生玩家 UI 接入，glam 提供数学运算，gltf/image 等库负责公共格式解析。AGF 自己拥有场景表现、资源生命周期、绘制队列、渲染 pass、材质、动画、拾取和截图的实现。没有可视化编辑器依赖，也不使用 WebView/HTML 作为玩家界面。

wgpu 提供跨图形 API 的设备、队列、资源和命令能力，不替 AGF 决定游戏场景与渲染结构。[S1] wgpu 30.0.2、egui 系列 0.37.0、winit 0.30.13 是本次查阅时的候选；M0 仍必须验证兼容 feature、工具链、原生窗口与离屏渲染，再提交 Cargo.lock。游戏 UI 与场景渲染共用一个 Device/Queue；egui-wgpu 使用格式明确的末级合成目标，避免颜色空间误用。[S2][S3]

自研范围从 wgpu 之上开始。首版不重写 Vulkan/Metal/DX12 绑定，不另建通用 ECS、反射语言、可视化材质图或渲染图编译器。使用类型明确的 Rust 数据与固定 pass 列表，先得到可调试、可测量的实现；实验功能按 [08 自研渲染器](#08-自研渲染器) 扩展。

#### 1.2 六个生产 crate 的职责

| crate | 与本规范相关的职责 | 必须保持的限制 |
| --- | --- | --- |
| `agf-protocol` | 可序列化协议类型、消息校验与稳定标识 | 不依赖 egui、wgpu 或图形设备 |
| `agf-core` | ViewStore、状态归约、可见状态查询、纯数据表现解析和交互语义 | 不保存 GPU 句柄；不要求窗口或 GPU |
| `agf-assets` | manifest、recipe、导入、标准化、缓存、lint、资源打包 | 离线数据工作可独立运行；不承担游戏规则 |
| `agf-render` | wgpu 设备、GPU 资源、WGSL、绘制队列、pass、离屏目标和 readback | 不发业务命令，不读后端连接，不依赖窗口事件 |
| `agf-client` | winit 生命周期、网络、egui、输入路由、相机控制及 core/render 整合 | UI 通过 render 提供的单一 GPU context 和最终目标绘制 |
| `agf-cli` | 将用户或 Agent 的请求交给各服务，汇总结构化结果 | 不复制导入、渲染和协议业务逻辑 |

另设开发测试包 `agf-testkit`，承载夹具、虚拟时钟、故障注入和验收 runner；它不进入玩家运行的必需依赖。离线 lint 和协议回放不能因为模块关系而初始化 GPU。模块级所有权和逐帧接口见 02 与 08，测试方法见 09。

### 2 首版范围

#### 2.1 必须实现的表现

| 领域 | 首个可发布版本必须交付 | 明确的后续能力 |
| --- | --- | --- |
| 2D 地图 | 原生正俯视、有限正方格地图、静态图层、sprite、角色 token、逐帧动画 | 六边格、等距 tile importer、无限地图与复杂骨骼 2D 动画 |
| 3D 地图 | 有限平面或室内地图、GLB 模型、基础 PBR、方向光、阴影、正交或透视相机 | 大世界地形、自动 streaming、虚拟纹理、复杂全局光照 |
| 共用交互 | 单选、Shift 多选、悬停、地图位置输入、后端动作、自由文本意图 | 框选、复杂 RTS 编队操作、编辑器 gizmo、任意手势系统 |
| 游戏 UI | 中文叙事、输入框、对象详情、列表、动作、状态、提示 | 通用网页布局、任意运行时组件代码、可视化 UI 编辑器 |
| 动画 | Sprite clip、GLB 静态模型、简单 node/skin clip 播放 | IK、布料、通用动画重定向、复杂 blend tree |
| 资产 | 受限公共格式导入、符号资产 ID、生成 recipe、lint、预览 | 所有公共资产格式的无损导入 |
| 自动化 | 数据验证、无窗口渲染截图、固定场景回放、结构化报告 | 全自动判定美术风格优劣 |

同一后端不必使用 ECS，也不必知道 wgpu。客户端只消费当前观察者被允许看到的状态。展示动画、本地相机、UI 状态和选择状态由客户端持有；规则、骰子、物品增减、移动合法性与世界事实始终由后端持有。

#### 2.2 2D 与 3D 一致性的含义

必须准备一个示例后端或录制，其中至少包含角色、可交互对象、移动、对象状态变化、叙事和可见性变化。使用 content schema 中的 `2d` 与 `3d` 两套表现配置播放同一份输入，证明对象身份、后端命令、可见状态和最终 ViewStore 一致；它们分别对应正俯视地图和 3D 桌面地图。

允许两个模式分别启动。首版不要求运行中无缝切换、不要求同时显示两个窗口，也不要求由 2D 图片自动产生 3D 模型。切换表现配置不会改变后端规则或生成第二套存档。

#### 2.3 素材缺失与暂未加载

已经通过清单验证但尚在异步加载的资源，可以显示稳定占位形状和加载状态。资产缺失、引用错误和不支持的导入特性必须产生结构化错误；不得把“永远显示占位符”算作该资产验收成功。

开发运行可以在非关键装饰资产失败后继续显示诊断。发布验证或固定测试场景中的必需资源失败，必须使该场景验收失败。两种行为要由明确运行模式决定，不可随机忽略。

### 3 地图坐标与资产坐标

#### 3.1 唯一逻辑地图坐标

后端可见对象使用 `pose {u,v,h,yaw_rad}`，其 Schema 类型为 `MapPose`。其中 `u/v/h` 是逻辑地图位置，`yaw_rad` 是朝向；只需要位置的消息使用 `MapPosition {u,v,h}`。

- `u`：向右或向东为正。
- `v`：向下或向南为正。
- `h`：高度向上为正。
- `yaw_rad`：绕 3D 世界 +Y 轴的右手旋转弧度。

场景必须明确 `meters_per_map_unit` 与 `pixels_per_map_unit`。图像像素不等于游戏距离，地图格数也不自动等于米。TRPG 可以在适配层把一格映射为特定距离；客户端不自行解释游戏规则中的速度、射程或行动点。

| 表现 | 映射约定 |
| --- | --- |
| 3D | `(x,y,z)=(u,h,v) × meters_per_map_unit`，地面为 XZ 平面，Y 向上 |
| 2D | `(x,y)=(u,-v) × pixels_per_map_unit`，sprite 排序深度单独计算 |
| 正方格中心 | `u=grid.origin.u+(col+0.5)×cell_size`、`v=grid.origin.v+(row+0.5)×cell_size` |
| 屏幕坐标 | 左上角为原点，x 向右、y 向下；包含 viewport 偏移与 DPI 换算 |
| 指针到地图 | 必须使用当前相机、viewport 和逆映射，不允许由窗口大小硬编码比例 |

默认 `yaw_rad=0` 对应地图 +v，即 3D +Z；`+π/2` 对应 +u。2D sprite 的规范零朝向为地图下方，其 XY 渲染平面的 `rotation_z` 与 `yaw_rad` 同号。模型或贴图原始前向由资产标准化或 prefab 根变换修正；sprite 方向图集按同一角度约定选帧。

所有位置、尺度和旋转必须是有限数值。零尺度、负尺度或极端尺度是否接受由 content schema 和 lint 明确；首版对可交互运行时对象默认只接受正尺度。非法数据不得传入 GPU 矩阵后才报错。

#### 3.2 2D 深度不是后端高度

2D 渲染顺序按显式图层、图层内排序规则、脚点位置和稳定标识确定。固定地面层、对象层、遮挡层、标记层分别处理。不能将后端 `h` 直接写成 sprite 的 Z 并期望同时解决楼层、遮挡和排序。

角色与竖立物件默认以脚点为 anchor。`v` 较大的角色在相同对象层内位于前面；同位置使用稳定对象 ID 消除闪烁。地图楼层是内容中的可见楼层选择或明确场景关系，不由 Z 缓冲隐式推断。

#### 3.3 glTF 与导出工具

glTF 采用右手坐标、+Y 向上和米单位；其节点名称不保证唯一。[S5] AGF importer 保留 glTF 的规范坐标，不隐式加一套引擎前向变换。来自 Blender 等作者工具的差异在导出或 prefab 根修正中处理一次；cook 报告记录坐标处理过程。

坐标验收资产必须非对称：带标号轴、只在一侧的门、明确正面箭头。仅用立方体验收不能发现左右镜像或前后颠倒。

带骨骼或动画的资产不得盲目应用所有根变换。优先把比例、pivot 和朝向修正在表现 wrapper 上，保留源骨架和 inverse bind 数据。源资产始终保留，标准化结果单独输出。

#### 3.4 尺寸 pivot 与变换顺序

`VisualBinding.size=[width,height,depth]` 表示目标包围盒尺寸，单位为场景 map unit，不是无量纲 scale。2D 读取 width/height，第三分量固定为 1；3D 读取三个分量。目标尺寸是模型根修正和对象 yaw 之前的本地尺寸。

`pivot` 是源包围盒内的归一化 anchor，每个分量在 0 到 1 之间。3D 默认 `[0.5,0,0.5]` 即底面中心；2D 默认 `[0.5,0,0]` 即底边中心，第三分量不参与平面计算。2D 的归一化 Y 从底部向顶部增加，不是图片的 y 向下坐标。

源 anchor 计算为 `source_min + pivot × source_extent`。3D 的目标尺寸乘 `meters_per_map_unit` 后，与源模型的米制包围盒比较得到 `Sfit`；2D 的目标尺寸乘 `pixels_per_map_unit`，再与图片或当前帧的像素尺寸比较。源包围盒某轴零厚度时，只允许目标该轴也为 0，不做除零缩放。蒙皮角色的三个缩放比例必须一致；不能通过非均匀拉伸让动画骨架迁就错误目标尺寸。

`root_rotation_rad` 按 X、Y、Z 顺序应用；列向量约定下为 `Rz × Ry × Rx`。最终 3D 变换按以下顺序组合：

`T(anchor) × Ry(yaw_rad + state.rotation_offset_rad) × Rroot × Sfit × T(-source_anchor)`。

2D 使用对应的 Z 轴平面旋转；其 root rotation 的 X/Y 分量必须为 0。省略的 state rotation 视为 0。资产根朝向只修正一次，动画在上述展示根的 child 内播放。

若 atlas 帧声明 `pivot_px`，它是当前帧内从左上角开始、x 向右 y 向下的像素 anchor，优先于 binding 的归一化 pivot；先转换成渲染平面的本地坐标再计算变换，不把两种 pivot 叠加。没有帧 anchor 时使用 binding pivot。

### 4 表现对象与自有资源生命周期

#### 4.1 稳定 ID 映射

客户端维护稳定 `ViewEntity.id` 到自有 `PresentationNode` 及其绘制子项的映射。可视对象通过 `object_id` 关联后端逻辑对象；一个游戏对象可拥有身体、图标、文字、选择环等多个可视 child。`PresentationHandle {slot,generation}` 与 GPU 资源句柄都是瞬时运行时标识，不得写入协议、资源包、存档或外部 Agent 返回值。内部可以将 `ViewEntity.id` 称为 view ID，但不能因此在 wire 数据中新造 `view_id` 或 `subject_id` 字段。

GLB 加载产生的 mesh child 必须回溯到其所属 view root。点击角色衣服或房屋窗户时，发出的仍是该可视对象对应的稳定目标；只有 content 明确声明的独立子对象才能成为独立交互目标。

#### 4.2 更新与销毁

ViewStore 接受协议更新后，客户端在帧边界生成表现差异：创建、更新、移除和可见性变化。采用按稳定 ID 的增量 reconcile，不得每收到一个 patch 就重建整个场景。

渲染器不得阻塞协议接收等待资产加载。表现 root 可以先创建，资源完成后替换其展示 child。场景切换、对象删除和视图重置后，异步加载结果必须检查当前场景代次和对象存活状态，禁止把过期资源重新挂回已经删除的对象。

对象移除必须同时清理：渲染 child、选择、悬停、目标提示、正在播放的对象效果、拾取代理和关联 UI 详情。引用计数仍被其他对象使用的共享资源不应被提前释放。

#### 4.3 静态地图与后端对象

地图包可以包含公开的地板、墙壁、植被等静态表现内容。与规则有关的门锁、物品、NPC、隐藏通道或剧情线索由后端提供状态与可见性；不能根据贴图颜色、文件名或 object name 猜测其规则含义。

内容版本 0.1 的 `SceneDefinition.map_asset_id` 专指 2D tilemap，可以为 null。3D 默认根据 `bounds` 生成地面平面，室内墙体与其他静态模型由 `decorations` 引用 prefab。动态门、NPC 和物品由 ViewEntity 创建。两种模式共用场景 ID 与坐标，但不要求用一个地图源文件自动推导全部 2D/3D 美术。

规则上的阻挡区和客户端的拾取代理是不同概念。静态地图中的对象属性可以用于作者标记和适配器映射，但不自动成为移动合法性的权威依据。

### 5 2D 渲染实现要求

#### 5.1 Tilemap

首版 Tiled importer 输出 AGF 内部地图数据，再由客户端生成分块 mesh。首版固定每块 32×32 格；后续可通过版本化导入设置调整。固定测试和 cook 报告必须记录该值，不能向既有 project schema 私自添加字段。

禁止为每个地面 tile 创建独立表现对象或独立 draw call。按“图层 × chunk × 材质或 atlas”组织 mesh 与资源句柄；空格不生成 quad；重复 tileset 共用纹理。变更时仅重建受影响的 chunk。摄像机视锥之外的 chunk 必须能够被裁剪。

复杂竖立物件和动态角色不必烘焙进地面 chunk，它们可以是独立 sprite。图层有透明遮挡时，绘制顺序与鼠标命中顺序必须一致。不能因为批处理把本应在角色后面的树冠画到前面。

#### 5.2 Sprite 与 atlas

支持独立 PNG 和 PNG 加帧清单，使用 `Asset.image` 的 `sampler`、`frames` 与 `clips`。帧的 `rect_px=[x,y,width,height]` 以源图左上为原点；`pivot_px` 是可选的帧内 anchor；`duration_ms` 是该帧持续时间。`clips` 的键是逻辑 clip ID，值中的 `frame_ids` 决定帧序。没有 frames 表示整张静态图片；有 frames 但没有活动 clip 时使用清单第一帧。首版不支持旋转帧和自动裁边帧；遇到这类源数据必须转换为支持形式，或明确报不支持。

语义 lint 必须拒绝 width/height 为 0、rect 超出源图、pivot 超出当前帧、重复 frame ID 和 clip 引用不存在帧。JSON Schema 校验通过并不能代替这些依赖真实图像尺寸的检查。

像素画可使用 nearest；手绘或普通 UI 图片可使用 linear。采样方式是资产或材质属性，不设全局强制 nearest。Atlas 生成应有 padding 和边缘扩展，避免缩放时采到邻格颜色。

透明度的导入和渲染约定必须一致。Cook 时检查图像维度、alpha、颜色空间和边缘，不得靠修改源素材掩盖 straight/premultiplied alpha 使用错误。

#### 5.3 2D 相机

必须支持平移、鼠标指向位置缩放、重置视图和地图边界限制。缩放前后鼠标下的地图位置应保持稳定；UI 占据的区域不能被计算成地图 viewport。支持窗口缩放与高 DPI，不能出现显示正常但点击偏移。

### 6 3D 渲染实现要求

#### 6.1 默认画面

使用 AGF 自研的 metallic-roughness 正向渲染管线，具体 BRDF、目标格式、曝光与 pass 顺序由 08 固定。示例场景包含地面、墙或建筑、至少一个模型对象、一盏方向光、基础环境照明和方向光阴影。默认质量档追求清晰稳定，不以光线追踪、路径追踪或高级全局光照作为首版依赖。

同一静态模型的多次实例共享 mesh、材质和纹理句柄。不要为每棵树或每张椅子重复加载相同 GLB。首版实现 CPU 视锥裁剪、共享资源和相邻兼容项批处理；保留一个关闭这些优化的参考执行路径用于差分测试。GPU driven 绘制可以独立实验，不能让基础场景依赖它。

#### 6.2 相机

至少有一种策略地图相机：平移、缩放、绕目标旋转、受限俯仰、重置。支持正交斜俯视和透视配置；实施时可以共用控制器，但不能让相机滚转到不可操作状态。

相机的夹角、缩放与边界由 content profile 定义。地图平面点选优先求射线与地面平面的交点；室内对象点选使用代理体。首版不要求完整相机物理碰撞系统或精细 mesh raycast。

相机 `distance`、`ortho_height`、`near` 和 `far` 都是 map unit，3D 乘 `meters_per_map_unit`、2D 乘 `pixels_per_map_unit`；`fov_y_rad` 为透视相机的垂直视野弧度。`near < far`、有效 FOV、缩放上下界和俯仰上下界必须经过语义检查。`controls` 的具体字段以 content schema 为准。

场景 lint 还必须检查 profile 约束：2D 相机只能是 orthographic；2D binding 的第三尺寸为 1、root rotation 的 X/Y 为 0，pick 只能是 rect/circle、alpha 或 ignore；3D pick 只能是 box/capsule 或 ignore。每种被项目使用的 profile 必须至少有一台相机，不能仅凭 cameras 数量满足要求就认为两种模式均可运行。

3D 相机的 yaw/pitch 表示望向 focus 的方向：零 yaw 朝 +v，负 pitch 向下看。方向为 `(sin(yaw)×cos(pitch), sin(pitch), cos(yaw)×cos(pitch))`，相机位置为 `focus - direction×distance`，随后转换到 3D 米制世界。2D 正俯视相机采用固定平面朝向，不将 3D orbit 公式套在 2D sprite 的 XY 平面。

#### 6.3 材质与模型能力

支持基础 metallic-roughness PBR、base color、normal、metallic/roughness、AO、emissive 纹理，以及 opaque、mask、blend。需要的纹理必须被清单依赖追踪，法线和材质通道读取方式应按 glTF 约定。

Base color 和 emissive 以颜色数据处理；normal、metallic、roughness、AO 作为线性数值数据。开发者不得通过随意提高灯光强度来掩盖错误颜色空间。

GLB 内的摄像机和灯光默认不作为游戏活动相机或全局灯光启用。客户端的相机和环境由场景配置管理；若未来需要导入模型灯光，应作为明确能力启用，不能由任意公共资产悄悄修改整个场景。

#### 6.4 glTF 核心子集的实施合同

首版必须支持三角形 primitive、索引与无索引 mesh、scene/node 层级、静态 matrix 或 TRS、dense 和 sparse accessor、外部或内嵌 PNG/JPEG、核心 metallic-roughness 与 `KHR_materials_unlit`。整数索引及 joint 数据在 cook 时转为内部固定表示；byte offset、stride、bufferView/accessor 边界和 normalized 规则必须验证。data URI 只接受受预算约束的内嵌字节；外部 URI 只允许项目内相对路径，运行时不自动下载远程纹理。

材质支持 `TEXCOORD_0` 与 `TEXCOORD_1`，严格读取每张纹理声明的 texCoord；遇到更高 UV 集、morph target、非三角形 primitive、压缩扩展或多组权重，不静默降级为成功。可导出转换后的源文件再导入。法线缺失时可生成三角面法线并复制顶点；要求法线贴图但缺 tangent 时，由固定版本 tangent 生成算法在 cook 阶段生成并记录结果；退化 UV 导致无法生成时明确失败。

简单 skin 首版支持 `JOINTS_0`/`WEIGHTS_0`，每顶点最多四个权重，每个 skin 最多 128 个 joint。总权重为 0、负权重、非有限权重及非法 joint index 必须失败；四个分量中的单个零权重合法（例如 [1,0,0,0]）。其余按总和规范化并在报告中注明。额外权重集需要显式转换，禁止静默丢弃。Node TRS 动画支持 STEP、LINEAR、CUBICSPLINE；旋转插值及 cubic tangent 的时间缩放按 glTF 约定，矩阵动画和 morph animation 明确不支持。普通静态节点可包含负 determinant 变换，必须正确处理法线、切线 handedness 与 front face；skin 的负/非均匀 scale 在首版拒绝，建议离线整理。

该子集是 AGF 的首版产品合同；公共格式中合法但超出子集的文件仍应返回具体的不支持诊断。蒙皮矩阵、动画抽样、材质 shader 与固定测试样本见 08，不能停留在“调用 gltf crate 加载模型”。

#### 6.5 动画权威边界

后端提供的对象位置挂在 presentation root；模型、骨架和效果是其 child。动画不得直接改写权威 root 或向后端伪造移动完成。

持久视觉状态映射到循环 clip 或静态 pose；一次性表现事件触发一次性动画、浮字或音效。重连后恢复当前状态，不重播已经消费的攻击、骰子和开门表现事件。移动插值是显示策略，不能据此批准原本被后端拒绝的移动。

首版支持一个清晰的 clip mapping、循环、一次性播放、速度和结束后的 fallback。缺 clip 必须有可诊断的 fallback，不允许凭模型名模糊匹配动画。复杂混合树、IK、重定向和 root motion 驱动世界移动不属于首个可发布版本。

`VisualState.clip` 与 `Presentation.clip` 都引用逻辑 clip ID。GLB 通过 `Asset.gltf.clips[clip_id].animation_index` 映射到唯一动画，sprite 通过 `Asset.image.clips[clip_id].frame_ids` 映射到帧序。GLB 场景由 `Asset.gltf.scene_index` 选择，所有索引在 cook 时验证。

持久状态的 `loop` 默认 true、`speed` 默认 1；`loop=false` 时，播放结束进入有效 `fallback_state`，未声明则保持末帧。Fallback 只改变本地展示，不修改后端 `state`；下次权威状态变化重新按新状态解析。Fallback 引用必须存在且不得形成自动循环。一次性 Presentation 动画播放结束后回到当前权威状态的展示。

### 7 鼠标拾取与输入

#### 7.1 输入路由

同一次指针动作按以下优先级路由：模态 UI、普通 UI 捕获、地图。必须由一个统一入口决定事件归属，而不是让 egui 和多个地图系统各自读取原始按钮后重复处理。

UI 文本输入获得焦点时，WASD、删除、空格等游戏快捷键不能继续控制地图。输入法处于 composition 阶段时，回车只负责输入法确认；仅在 composition 结束后的明确提交动作发送自由文本意图。

悬停和本地高亮不需要每帧询问后端。可用动作来自已收到的后端状态或协议定义的查询，不通过客户端的关键词匹配发明动作。

#### 7.2 2D 命中

命中可以使用显式 pick shape，或 sprite 的有效不透明区域。若使用 alpha-aware picking，透明像素不应挡住下层目标。简化 pick shape 必须通过 profile 显式选择，不能与画面差异过大而没有说明。

候选结果按交互层、可见绘制次序、脚点排序和稳定 ID 排序。绘制在前的交互对象通常优先；装饰对象可以声明不参与交互。地图格选择使用逻辑格坐标，不用 sprite quad 命中结果近似推导。

#### 7.3 3D 命中

首版采用简单代理：2D 为 rect/circle，3D 为 box/capsule；sprite 还可使用 alpha 命中。`pick.mode` 明确为 `proxy`、`alpha` 或 `ignore`，`pick.behavior` 区分 `target`、`block` 与 `passthrough`。可交互对象默认 opt-in，装饰可以 ignore；不要求对所有静态模型做精细 mesh raycast。精细 mesh raycast 可在后续用作调试或特殊资产能力，不计入首版必需项。

代理尺寸与 offset 均为 map unit，处于已经规范化的展示本地坐标；offset 按 x/y/z 顺序，2D 只用 x/y。`offset` 指代理几何中心相对于对象 anchor 的位移，不自动继承图片或模型的 pivot。因此底部中心 anchor 的矩形或箱体通常使用 `offset.y=height/2`。代理尺寸与 offset 不再乘模型的 `Sfit`，以免重复放大。代理随对象 yaw 和当前状态旋转，但不重复执行仅用于修正源资产朝向的 root rotation。rect 的 size 是 `[width,height]`，circle 是 `[radius]`，box 是 `[width,height,depth]`，capsule 是 `[radius,total_height]`；capsule 要求 total_height 不小于两倍 radius。各 shape 的数组长度与范围按 schema 校验。

AGF 实现 CPU 代理拾取，作为生产默认值及测试参考。代理与视觉资源分开存储，隐藏对象先过滤；复杂 mesh 的 CPU 顶点无需为点选长期驻留。GPU ID picking 是可选实验，必须保留对象身份、帧版本与遮挡规则的对照检查，不能用异步读回的旧像素直接发送命令。

#### 7.4 操作语义

| 操作 | 首版默认行为 |
| --- | --- |
| 单击对象 | 本地选择并显示已知详情；不自动执行“攻击”“开门”等规则动作 |
| 单击空地 | 取消选择，或将该位置作为当前明确交互模式的参数 |
| Shift 单击 | 增减选择；只对允许多选的对象生效 |
| 框选 | 后续可选能力；若实现，选择可见、可选且投影 anchor 在矩形内的对象 |
| 右键 | 显示或调用 profile 绑定且由后端声明的目标操作；不硬编码游戏语义 |
| 拖拽 | 达到拖拽阈值后取消 click；拖 UI 不传递给地图 |
| 悬停 | 本地提示与高亮；隐藏对象不进入候选 |
| 点击目标后移除 | 清空失效引用，后续提交不得误指向复用的运行时 slot |

移动范围、路径和攻击范围若来自后端，客户端可以渲染。客户端自行计算的临时几何辅助只能标成预览，不能覆盖后端判定。首版不引入完整物理引擎解决纯点选地图问题。

#### 7.5 可见性

先按当前观察者的可见状态过滤，再创建或更新拾取候选。视觉上隐藏但仍可被点击、悬停或通过详情面板发现的对象，属于错误。

战争迷雾是画面效果；隐藏事实仍需由后端过滤。不能把完整隐藏 NPC 列表放进前端，再认为盖一层雾便实现了数据隔离。静态公开地图资源和带剧情秘密的动态对象描述必须分开组织。

### 8 egui 游戏界面

#### 8.1 首版模板

UI 使用有类型的有限模板，不接受后端下发可执行脚本或任意 Rust/HTML。至少实现叙事日志、自由文本输入、对象详情、物品列表、动作表单、连接与加载状态、错误提示。

自由文本是正式输入通道。动作按钮用于对象交互和参数填写，不能取代 TRPG 的自由叙述，也不能把所有玩法限制为一组预先枚举的剧情选项。

后端字段与显示标签通过稳定字段 ID 绑定；禁止依据中文文字包含“打开”“检查”等词决定程序行为。中文是默认展示语言，字符串应集中管理，不散落在规则分支中。

#### 8.2 中文与可用性

必须打包可分发的 CJK 字体并保留来源/许可信息，完成字体回退配置。至少验证中英文混排、标点、长段落换行、滚动日志、复制粘贴、选区、输入法预编辑和提交。

项目用 `ui.font_asset_ids` 指定有序字体回退，用 `ui.scale` 与 `ui.theme` 配置显示。没有自定义字体时可采用引擎内置中文字体；正式打包必须包括该字体及其来源许可。自定义字体按普通 font 资产登记，不能依赖只在开发者机器上存在的系统字体。

省略可选 `Project.ui` 时，默认字体列表为空（使用内置中文字体）、scale 为 1、theme 为 dark。最终生效配置应能通过诊断查询，不依赖开发者的系统主题或字体配置。

字体及输入支持不能只靠英文 CI 截图声明完成。Windows 和 macOS 至少各有一次中文 IME 实机记录；Linux 在支持矩阵中声明实际测试的桌面会话。未实测的平台应标未验证。

UI 显示缩放与窗口 DPI 分开处理。最小窗口下必须能提交输入、关闭详情和看到连接状态；不能出现按钮落到屏幕外而无滚动入口。

### 9 公共资产导入支持矩阵

“支持导入”表示 importer 有明确子集、错误和测试素材。底层库能打开某个后缀，不等于 AGF 已支持该格式全部功能。

| 格式或能力 | 首版处理方式 | 必须实施的限制 |
| --- | --- | --- |
| PNG | 直接导入 | 尺寸、通道、alpha、采样方式与预算检查 |
| JPEG | 直接导入不透明图片或贴图 | 不将其用于需要透明背景的 token |
| TTF/OTF 字体 | 导入并验证可供原生 UI 使用 | 中文字形覆盖、来源/许可与可复现字体字节；彩色字体特性须独立验证 |
| WAV PCM16 | 基础非空间音效 | 单/双声道、8–48 kHz、片段≤30秒；设备输出按02第12节，其他编码离线转换 |
| PNG 加 atlas 清单 | 直接导入受限子集 | 矩形帧、pivot、duration、clip；不支持旋转/裁边帧 |
| Tiled `.tmj`、`.tsj` | 必须支持 | 有限 orthogonal、整数数组 tile data、单图片 tileset、多图层、rectangle/point objects |
| Tiled GID | 必须正确支持 | 空格、firstgid、多 tileset、水平/垂直/对角翻转 |
| Tiled infinite、hex、isometric、压缩 data、template、image collection | 后续 | 报不支持及字段位置；禁止静默少画一部分 |
| TMX、TSX | 首版离线转 JSON | 不要求运行时实现另一套 XML importer |
| GLB/glTF 2.0 | 必须支持核心子集 | 三角形 mesh、scene/node、基础 PBR、PNG/JPEG 纹理、简单 node/skin animation |
| glTF 扩展 | allowlist | 支持列表写进 importer；required 扩展未支持必须失败 |
| Draco、meshopt、BasisU 等压缩扩展 | 首版转换或明确拒绝 | 不因容器后缀是 GLB 就绕过检查 |
| SVG、WebP、PSD、Aseprite | 离线转换或后续 | 收敛到受支持 PNG 与帧清单 |
| FBX、OBJ、USD、Blend | 离线转 GLB | 转换器不作为玩家运行时依赖 |
| LDtk | 后续 | 不在首版同时维护两套完整地图 importer |
| Unity/Unreal 专有项目包 | 不直接支持 | 通过实际可行的源工具导出流程接入 |

Tiled 的 tile ID 高四位保存翻转信息，空格为 0；GID 只在一张地图内全局。Importer 必须先处理 flags，再决定对应 tileset 和局部 tile index。有限地图与 infinite chunks 不是同一种存储结构。[S7][S8]

首版扩展 allowlist 只承诺 `KHR_materials_unlit`；其余扩展逐项通过转换或后续实现接入。`extensionsRequired` 中未支持的项必须失败；仅列在 `extensionsUsed` 的未知项，只有核心 fallback 有效时才允许带警告导入，报告必须列出忽略项。AGF 的支持矩阵独立于解析库声称能读出的结构，不能因 gltf crate 可反序列化便宣称完整支持。[S5][S6]

#### 9.1 错误与检查

导入错误必须至少带资产 ID、阶段、稳定错误代码、源相对路径、字段或子资源位置和可执行的修复建议。具体返回包结构由 CLI 文档统一。

至少区分：格式无法解析、格式版本不支持、地图功能不支持、glTF required 扩展不支持、依赖缺失、引用越界、非法数值、atlas 帧越界、动画选择器不存在、重复或含糊 selector、超出声明预算。

超预算可以是警告或错误，但由 profile 明确决定。改变该策略时需要更新验收记录；不能让同一素材在本机警告、CI 默认失败而不解释。

### 10 资产身份与构建

#### 10.1 符号 ID

游戏协议、表现配置和场景只引用符号 `asset_id`。磁盘位置、缓存文件名、GLB scene selector 和纹理依赖由资产清单解析，不在后端消息中发送任意本机路径。

资产 ID 保持稳定，构建产物 hash 随内容变化。同一个角色可以绑定两个不同 asset ID，分别用于 2D 和 3D；每套表现配置选择明确变体，不按目录名猜测。

#### 10.2 必要元数据

每个导入资产记录来源、作者或提供方、source URL（若有）、许可标识或附带许可文件、源文件 hash、生成或转换工具及版本。程序化原创资源也应标记生成器和 recipe。

手写 source manifest 保存 asset_id、source、provenance 与导入配置。解析后的递归依赖、生成器或转换器实际版本、recipe hash、包围盒、面数、纹理估算、cook key 和最终产物 hash 写入机器生成的 cook 报告，不要求作者在 source schema 中手工重复维护。清单中的源 hash 与报告中的派生 hash 分别描述输入和输出。

这些字段用于追溯、重新构建和打包 attribution，不要求引擎实现法律推断系统。来源不明时明确标未知，发布检查按项目设定处理，不自动把所有公共下载当作 CC0。

#### 10.3 构建缓存与原子性

Cook key 必须覆盖源文件字节、递归依赖 hash、规范化 recipe、导入器版本和目标 profile。清单路径变化但内容一致时可以复用内容；任何实际依赖变化必须导致缓存失效。

构建写入独立临时目录，全部导入、lint 和产物检查成功后原子发布。失败保持旧产物可用，不覆盖原始来源，也不写半完成清单。

图形资源共享基于 cooked identity；清单更新后，客户端按新 hash 加载并替换，仍被旧对象使用的资源在安全生命周期后释放。热重载失败时保留旧画面并显示错误，不能变成无说明黑屏。

#### 10.4 资产选择器

GLB 需要指定可加载 scene；动画和子 mesh 如需选择，必须在构建阶段验证。名称可能重复，因此不能仅凭名字进行模糊匹配。选择器应使用清单定义的唯一位置，并与源内容 hash 一起追踪。

任何带有“door”“enemy”“health”等字符串的资源名都没有自动游戏语义。后端 `object_id`、表现状态和视觉资产之间的绑定必须来自结构化配置。

### 11 Agent 制作资产

#### 11.1 首版两种内置 recipe

首版 recipe 类型固定包含 `builtin.token` 和 `builtin.house`。它们必须无需 Blender 或联网即可运行。

| recipe | 输出与最低能力 | 验收重点 |
| --- | --- | --- |
| `builtin.token` | 生成透明 PNG token；可设置大小、主色、边框和 circle/square 轮廓 | alpha 正确、中心/pivot 稳定、参数改变能得到对应变化 |
| `builtin.house` | 生成受支持 GLB；参数控制宽深高、屋顶比例与材料配色，明确正面与地面原点 | 单位、bounds、法线、简单材质、正面标识、重复构建一致 |

参数的精确名字、默认值和范围使用配套 content schema，本文不另外规定平行格式。生成器输出受支持标准资产，不输出只有特定编辑器能打开的私有对象。

Token 参数为 `size_px`、`shape`、`fill_color`、`border_color`、`border_px`；size 与 border 为像素，颜色为 `#RRGGBB` sRGB，内部不透明、轮廓之外透明。要求 `2×border_px < size_px`，禁止靠超宽边框把图形全部覆盖。House 参数为 `width_m`、`depth_m`、`wall_height_m`、`roof_height_m`、`wall_color`、`roof_color`；线性尺寸是米，最终放入场景时按 VisualBinding 目标尺寸处理。两种 recipe 的 `generator_version` 为字符串 `"1"`，seed 被记录；当前不使用随机性的生成器也不得因时间戳或随机 ID 改变产物字节。

生成房屋不自动产生可进入房间、可开锁门或物品容器。若游戏需要这些规则对象，适配层和内容作者另外定义后端 `object_id` 与表现绑定。

#### 11.2 构建与反馈闭环

Agent 工作流是：创建或修改 recipe，构建，依据 build report 构造 manifest 条目，通过普通 import 登记到本地工作项目，check/cook，lint，预览，读取报告与图片，再修改并重新执行相关步骤。`lint` 和 `preview` 按已经登记的 asset_id 工作，不能安排在首次登记之前。构建不会自动修改 manifest；本地登记也不等于完成验证或进入可发布资源包。所有步骤使用 05 定义的 CLI，操作不要求鼠标点击编辑器。

Lint 至少输出格式兼容、依赖完整性、包围盒、triangle 数或像素尺寸、材质/纹理数、纹理内存估算、pivot/朝向、动画 clip、许可元数据完整性。法线或 UV 检查需区分确实错误与该资产不需要 UV 的合法情况。

3D 预览包含正面、侧面、背面、顶部和斜俯视。背景、灯光、地面、比例尺和相机由固定 preview profile 决定。2D 预览至少有深浅背景对照，便于发现透明边缘问题。

预览必须使用 AGF 实际运行时渲染；外部工具效果图可以作为附加参考，不能代替游戏内截图验收。发布包只包含已经完成必要 lint 与预览验收的资产；本地开发登记允许在预览前进行。

#### 11.3 可选 Blender 适配器

Blender 只作为离线制作工具。Agent 可以编写受版本控制的 Python generator，独立后台运行并导出 GLB，然后通过普通资产 import 接入 AGF。它不占用 首版内置 recipe 的 generator 枚举；内置枚举仍只有 `builtin.token` 与 `builtin.house`。外部脚本固定 Blender 版本、参数、输入和退出码；用参数数组启动进程，不能把自然语言参数直接拼成 shell 命令。[S9]

运行时不携带 Python 或 Blender。用户没有安装 Blender 时，内置两种 recipe 仍可用；环境检查应报告外部 Blender 能力不可用。独立脚本的运行失败不应妨碍正常 GLB 导入或其他 recipe。

#### 11.3a 导入的扫描资产与程序化树木

户外场景使用的扫描 PBR 材质属于“导入且 hash 锁定的数据资产”：`assets/pbr/manifest.json`（schema `rge-pbr-library/0.1`）登记 13 套 CC0 材质（Poly Haven、ambientCG，共 43 MB），每个文件有 SHA-256，加载时逐个校验；由 `tools/fetch_pbr_assets.py` 按 `assets/pbr/sources.json` 获取，加载器为 `crates/agf-assets/src/pbr_library.rs`，未新增 crate（图像解码器原已存在）。角色分三类：`mat:*` 绑定村落材质预设（`crates/agf-client/src/scanned_materials.rs` 在加载时按扫描的物理平铺尺寸重算米制 UV，并做按角色的反照率调色），`terrain:*` 供地形层，`leaf:*` 供树叶卡片。`AGF_PBR_LIBRARY=off` 强制回到 `mat_gen` 程序化预设，作为确定性回退。P-2 增加 `decal:*` 角色的 4 套 ambientCG 贴花（Leaking001/005/007/009，CC0，1K JPG，含 Opacity，下载合计 11.3 MB），由贴花图集 `assets/decals/atlas.json`（`rge-decal-atlas/0.1`，见 08 §8.3e）引用；图集条目也可把普通扫描套件配上程序化遮罩（斑块、上返潮带）。

树木由 `crates/agf-assets/src/tree_gen.rs` 程序化生成：向树冠吸引点生长分枝骨架，扫掠渐细树皮管，放置 alpha test 叶簇卡片（用扫描叶图集合成；图集缺失时用程序化叶），树冠遮蔽按顶点存储，输出 2 级 LOD（LOD1 在 24 m 以外，由 `RivervaleWorld::update_lod` / `crates/agf-client/src/village_trees.rs` 按相机切换）。

#### 11.3b 模块化建筑套件（P-7，`rge-kit/0.1`）

建筑由引擎生成器从**套件数据**装配，不导入整栋网格。套件文件是 `assets/kits/<kit>.kit.json`，schema 为 `schemas/rge-kit-v0.1.schema.json`，解析与语义校验在 `crates/agf-assets/src/kit.rs`。随仓库提供四个套件：`timber_village`（暗色半木结构、出挑上层、石基、石板瓦）、`thatched_cottage`（白灰泥、圆石基、厚茅草）、`castle`（方石、垛口、扶壁、塔楼、幕墙）、`monastery`（毛石墙、木檐、瓦顶）。

**套件的组成**

- `materials`：材质名 → `{role | set, color, tint, roughness, metallic, emissive, variants, tint_jitter, alpha_cutoff}`。`role` 绑定 PBR 库角色（`mat:*`），`set` 直接指定库中的套件 id，二者都有时 `set` 优先；叠加库（`AGF_PBR_OVERLAY`，见 G-TEX 试验）按角色覆盖时不需要改套件。没有库时用 `color`。`variants` 和 `tint_jitter` 让同一材质的件分到几个色调档，产生逐件的颜色差异。件的代码里不出现任何 CC0 套件 id，id 全部来自套件 JSON。
- `pieces`：按 `type` 区分的件。都是程序化截面或轮廓，不是导入网格。
  - `beam`、`brace`：截面 `section_m`、倒角、逐件 UV 偏移与旋转、端面年轮 UV 比例；可选 `trim` 指向修边贴图的一条。
  - `infill_panel`：凹入梁面的深度、边缘破损噪声与带宽、中心鼓起。
  - `plinth_course`、`ashlar_course`：逐块石头。参数有层高范围、石长范围、深度、灰缝宽和深、圆角、近景位移（每块封顶为最小半尺寸的 1/4）、外凸与旋转抖动、逐块 UV 偏移、转角石放大系数。
  - `thatch`：分层厚度、层数、檐口参差的长度和单簇宽度、屋脊卷半径、屋脊压条宽度、表面起伏。
  - `roof_tiles`：瓦片尺寸、厚度、搭接比例、位置和角度抖动、脊瓦半径、底板材质。
  - `opening`：`door`、`window` 或 `slit`。墙上真实开洞，侧壁、窗台、门楣都有进深。还包括内嵌窗框与直棂、横棂、菱形铅条、木板门扇与百叶、斜开的箭窗内侧、开洞里的暗色内部面；`frame_trim`、`sill_trim`、`lintel_trim` 可指向修边条；`card` 用镂空图片卡代替门扇、窗扇和百叶。
  - `jetty`：上层出挑。出挑量、托梁件与间距、挑檐底板、角部斜撑。
  - `chimney`：用哪种石层砌、截面、高出屋脊的高度，位置为 `gable`（山墙外）或 `ridge`（穿屋脊），帽石和烟囱帽。
  - `crenellation`：胸墙高、垛高、垛宽、垛口宽、厚度、压顶石、挑出的牛腿带。
  - `buttress`：宽、深、间距、收分级数、高度比例。
  - `eave`：椽头间距、斜撑与间隔、封檐板。
  - `banner`：尺寸、褶皱。
- `assembly`：哪个件承担哪个部位。`wall`、`upper_wall` 取 `timber_frame` 或 `masonry`；另有 post、rail、stud、brace、infill、masonry、plinth、roof、barge、door、window、slit、jetty、chimney、crenellation、buttress、eave、banner、tower、tower_roof，以及苔藓材质 `moss`。
- `framing`（木构墙）：目标立柱间距、横梁高度（层高的比例）、每开间立筋数、每开间斜撑样式循环（`none`、`rising`、`falling`、`chevron`、`cross`、`knee`）、山墙立筋间距。
- `trim`（可选修边贴图）：`{material, u_repeat_m, strips:[{index, v:[v0,v1], tag}]}`。挂了 `trim` 标签的梁、门楣、窗台、门框，把横截面映射到该条的 v0–v1，沿长度在 U 方向平铺。只有修边材质确实绑定到贴图时才启用，否则回到自身材质。
- `defaults`：`BuildingForm` 的默认值。`lod.switch_m` 是 LOD0→LOD1、LOD1→LOD2 的切换距离。

**世界文件接口**：`buildings[]` 增加 `kit` 和 `form`。`form` 逐字段覆盖套件默认值，字段有 `footprint_m`、`floors`、`storey_height_m`、`plinth_height_m`、`foundation_depth_m`、`roof`（gable、hip、pyramid、flat）、`roof_pitch_deg`、`eave_overhang_m`、`verge_overhang_m`、`jetty`、`door_offset_m`、`window_spacing_m`、`chimney`、`buttresses`、`banners`、`slits_per_wall`、`towers[]`（`at_m`、`radius_m`、`height_m`、`roof`、`cone_ratio`）、`bailey`（`footprint_m`、`wall_height_m`、`wall_thickness_m`、`keep_offset_m`、`gate_m`）。原有的 `style`（sag、lean、jitter、count、overhang、thatch、moss、bevel、seed）照常生效，每个实例的变化都由种子决定。

- 补丁里同 id 的旧预设改由套件装配，位置沿用补丁原位，比例为 1，落地高度取足迹四角和中心地面的平均值。
- 新增的 `settlements[]` 系统按道路摆放建筑：`count` 栋，间距 `spacing_m`，左右交替，正门朝路。可选 `center_m`、`setback_m`、`seed`。`assets` 指 `buildings[]` 的 id，每个实例另取种子。

**装配**（`kit_build.rs`）按以下步骤进行：

1. 每层四面墙先排开洞：门、窗、箭窗，留出边距，随机少数窗不开，按 `lit_fraction` 点亮部分窗、按概率加百叶。
2. 木构墙由 `kit_frame.rs` 规划：先排地梁、顶梁和角柱；在开洞两侧加门窗立筋，开洞上下加横梁，开洞因此是被构件围住的真洞；剩余跨度按立柱间距分开间；每个开间按样式放立筋加横梁，或放斜撑；最后在构件之间的凸多边形里填板（斜撑处按带状裁切，山墙处按椽线裁切）。
3. 砌体墙由 `kit_masonry.rs` 逐层砌石。层线会对齐到开洞的上下边，所以开洞两侧是切齐的石块；转角按奇偶层交替咬合；灰缝面退在石面后方。塔楼是闭合圆弧路径，用同一套逻辑。
4. 屋顶由 `kit_roof.rs` 按屋型（双坡、四坡、攒尖、平顶）生成坡面，再按件铺茅草（分层、檐口参差、山墙收边、屋脊斜接、屋脊卷、锯齿压条）或瓦（逐行搭接、抖动、脊瓦和戗脊瓦、底板和檐底），并加椽头、斜撑、封檐板、博风板。平顶加垛口和石面。
5. 其余部件：出挑托梁和挑檐底板、烟囱、扶壁、旗帜、塔楼（锥顶或垛口顶）、幕墙和城门。
6. 最后按 `style` 施加屋脊下垂、整体倾斜和苔藓。

**LOD**：一次装配就合并成一个网格（每种材质一个部件）。LOD1 是 `Detail::Proxy` 代理：平的石面（同一组开洞的相邻层合并成一个四边形）、单层茅草板、瓦面底板、不出小配件。LOD2 是 `Detail::Far`：在 LOD1 基础上，每面木墙只用一张填充面放在构件后面。`lod.rs` 的顶点聚类在这类薄几何上会打出空洞（实测，见 P-7 交接），所以只作为扫描道具的 LOD 路径保留。`RivervaleWorld::update_lod` 按相机距离换网格，同时更新形状的 min/max。

**贴花锚点**：装配时从真实几何导出贴花锚点，类型为 `DecalAnchors`：

- `wall_base`：首层墙脚，有石基时在石基外面
- `thresholds`：门槛
- `under_eave`：檐口线，法线朝下、朝外
- `beam_plaster`：填板和梁的交界线

`RivervaleWorld::decal_anchors()` 给出世界坐标。场景报告的 `world.decal_anchor_lines` 记录总数。

**工具**：`agf kit-sheet [--world FILE] [--kits a,b] --out PATH` 生成联系表，每个套件一行：件的展示（`kit_gallery.rs`）、三个变体、LOD1、LOD2。`agf scene-gate --object-ablation id,…` 测量指定物体的边际帧时。

**P-7b 追加**

- **窗内光**：`opening.interior` 字段如下：
  - `lit_material`、`dark_material`：亮窗和暗窗房间面的材质，亮窗材质的 `emissive` 就是室内光的颜色乘强度。
  - `depth_m`：房间进深。
  - `lit_fraction`：亮窗比例，按建筑种子逐窗决定。
  - `lit_below_sun_deg`：时段开关，太阳高度低于此值才点亮。数值取自光照预设的太阳高度，默认 22°：黄昏、黎明亮，白天暗。
  - `spill`：窗外暖光，含颜色、强度、范围和每栋数量。

  墙后是一个浅房间盒，透过窗格和铅条可以看到。亮的房间单独拆成每栋一个形状，`set_time_of_day` 在亮、暗两个网格间切换，并在最低的几扇亮窗外加点光源。`update_lod` 只保留离相机最近的 `MAX_DYNAMIC_LIGHTS` 盏灯。半透明玻璃试过：渲染器的混合路径会把窗后面的房间整片遮掉，所以有室内的窗不再加玻璃面。
- **材质 AO 强度**：`materials[].occlusion` 调扫描贴图里烘焙 AO 的强度。茅草用 0.45，配合提亮的 tint，并让最上一层用较亮的色调档、下层偏暗。
- **覆盖文件**：`AGF_KIT_OVERRIDE=<file>`，schema 为 `rge-kit-override/0.1`，内容 `{"kits": {"<id>": <RFC 7386 merge patch>}}`。加载套件时把补丁合并进去，`assets/kits` 本身不改。示例 `examples/overrides/gentex-detail.kit-override.json` 给梁、门楣、窗台挂修边条，给门、窗、百叶挂镂空卡。
- **生成资产叠加库**：`AGF_PBR_OVERLAY=<dir>`。库中 `set` id 和 `role` 都优先于 `assets/pbr`。`generated-private` 许可的套件必须带 `generated_from` 来源记录才被接受。叠加库由 `tools/pack_generated_overlay.py` 从 G-TEX 原图打包，放在仓库之外；没有叠加库时套件回到建模几何。
- **镂空卡新增字段**：`card.shutter_halves`：百叶图里左右两扇各占一半，左扇取左半；`card.when_lit`：默认 false，亮窗保留建模窗框，好让房间透出来。

#### 11.3c 设防群落方案（P-9，`rge-compound/0.1`）

城堡、修道院和有城墙的镇先由数据生成**平面方案**，再由套件装配（ADR-029）。规格文件 `examples/compounds/<id>.compound.json` 只写“要什么”，方案文件 `<id>.plan.json` 是 `agf compound plan` 的输出，世界文件用 `compounds[]` 引用方案。Schema 是 `schemas/rge-compound-v0.1.schema.json`，方案器在 `crates/agf-assets/src/compound.rs`，CPU 制图在 `compound_draw.rs`，装配在 `crates/agf-client/src/compound_build.rs`。

**规格（`spec`）**

- `site`：搜索圆（`search_center_m`、`search_radius_m`）或 `fixed_center_m`；`ridge_deg`（缺省为高地的主轴）、`cliff_side`（缺省取更陡的一侧）；`crag` 是方案请求的地形：沿山脊的崖体（半长、半宽、抬升、向进路的偏移、崖侧与缓坡侧的落差带、进路端的鞍部、边缘岩块噪声）。
- `approach.from_m`：进路起点，外门朝它；`inner_gate_turn_deg` 让内门偏转，进路在外院里拐弯。
- `wards[]`（由外向内，每个院一个台地）：名义半径、墙高、墙厚、垛墙、`elongation`（沿山脊的长宽比）、`shift_m`（沿山脊向进路端移动，低院因此向坡下伸长）、`outline_tolerance_m`（轮廓简化容差；等高线上比它深的凹凸都保留，包括内凹角）。
- `towers`：间距、半径、高出墙顶的范围、屋顶权重（圆锥、四角攒尖、垛口平顶）、方塔比例。
- `buildings[]`：`role`（keep、hall、chapel、gatehouse、service、windmill、dwelling）、院、占地、檐高、屋顶与坡度、`place`（`highest`、`along_wall`、`any`、`cliff_edge`、`along_ridge`）、老虎窗数、`module`（生成模块名）、`annexes`（楼梯塔、角部挑台塔、前置低楼）。
- `outworks`：栅栏离外墙的距离、高度、覆盖弧段。
- `silhouette`：轮廓规则（见下）和 `views`（世界相机名）。

**方案器**（按种子确定，同一规格在同一地形上逐字节相同）：

1. 在搜索圆里按突出度减去顶面起伏选崖顶或山嘴；定山脊方向（指向进路端）与崖侧。
2. 把 `crag` 请求变成 `relief[].crag` 地形印记，后面的一切都在印记后的地面上规划。
3. 每个院：沿山脊的椭圆在地面上取低分位高度作等高线，沿射线找到地面跌破它的位置（轻度平滑，保留凹凸）；内院与外院保持间隔。Douglas–Peucker 只保留比容差深的折点，长段按间距插入中间塔。
4. 台地高度：院内地面的中位并逐级抬高；建筑落在自然地面上（地基沉到最低角，由基座外的灌木与岩块遮住边缘）。
5. 门：外门在朝进路的那段墙上，内门偏转；门内留出通道，道路在建筑周围绕行。
6. 塔：位于折点与间隔点，半径、高度、屋顶按种子变化。
7. 建筑：主堡贴崖侧（偏离中心），大厅沿山脊，其余沿墙或空地。
8. 轮廓层级：主堡为主体量，2–3 个次体量（内院的塔优先），其余为小体量；相邻塔顶高差不足时只调小塔，必要时缩短屋顶（不低于屋型下限）。
9. 墙：塔与塔之间的直墙，每 2 m 一个采样，墙基在地面上，墙顶按整米台阶随坡升降，并保持高出墙内地面一道垛墙。
10. 附属体量：楼梯塔（高出垛墙、带尖顶）、挑台塔（悬挑在檐口下）、前置低楼（朝内门的一面）。
11. 外围栅栏沿外墙外侧、朝进路的弧段，木门在道路上。

**规则报告**（`report.rules`，`agf compound check` 复核）：`dominant_mass`（有主堡时它必须是主体量，且高出次高者 `dominant_min_ratio` 倍）、`secondary_masses`、`adjacent_towers_differ`、`stepped_terraces`、`roofs_break_skyline`（从每个 `views` 相机做透视，坡顶尖要同时高出体量与地形天际线）、`ridge_aspect`、`outline_asymmetry`（与沿山脊、沿法线两条轴的镜像各求 1−IoU，取小值）、`reentrant_corners`、`keep_off_centre`，以及墙基与地面的最大偏差 `wall_ground_error_m`。放不下的建筑列入 `unplaced`，不会静默丢掉。

**工具**：`agf compound plan <spec> --world <w> [--out plan.json] [--draw dir] [--seed n]` 输出方案、俯视图（山影 + 1 m 等高线、台地、墙、塔按屋型着色、建筑按用途着色、道路、栅栏、山脊轴）、进路方向的正交立面，以及每个 `views` 相机的透视轮廓图（远景地形、崖体、体量、近景地面，天际线上的坡顶尖标红）。`agf compound check <plan> --world <w>` 报告规则并检查方案能否从规格复现。

**装配**（`compound_build.rs`）：每段墙按墙顶台阶切块，块是无门的垛口砌体（`form.door = false`），埋到该段最低地面以下；内门处放带城门的块，外门处放门楼；圆塔是套件塔件包住藏在里面的核心块；方塔、主堡、大厅、礼拜堂、门楼是套件块（屋型来自方案）；服务建筑用 `service_kit`。每件都有套件的 LOD 链。形状的物体 id 为 `<compound>/<part>`，构图主体可以直接写整个群落的 id。`compounds[].replaces` 隐去补丁里被替代的物体（例如旧城堡），并清掉外院内的补丁树。方案请求的 `relief` 由世界构建器施加在近场与补丁上；世界文件顶层的 `relief[]` 也可以直接放崖体（远处城堡的崖就是第二个群落自己的请求）。

**其他世界数据**：`windmills[]`（石塔 + 转动的风车叶，沿用村庄生成器）；`wildlife.flocks[]`（boids 鸟群，见 docs/08 §8.3k）。

**材质家族与落地检查**（P-9 的通用部分，`crates/agf-client/src/material_family.rs`、`world_builder.rs`）：
- 材质家族：`compounds[].families.<name>` 指定一个锚点模块（`anchor`），其余成员（`members`，空 = 全部模块）的底色贴图在 CIE Lab 里按逐通道均值与标准差移向锚点（`strength` 混合，保留局部细节）；拉伸超过 `max_stretch` 的模块只报告为离群，不硬拉。`target_srgb` 给出家族目标色，锚点也调过去、只保留其对比度。`measure` / `protect` 用模型库清单里的 `material_families` 掩膜名决定哪些纹素参与统计、哪些纹素不动。`delight`（0..1）先去掉烘焙进底色的大尺度明暗。`kit: true` 时群落的套件件按锚点均值着色，色域钳制（`kit_max_chroma`、`kit_hue_deg`），`kit_hints` 按提示色分出本家族的套件纹素。`world_members` 把世界里的 `windmills[]` 等库模型拉进同一家族（重新加载一份再调，不改共享缓存）。没有 `families` 时模块仍走共享缓存，画面不变。
- 反照率区间判定：家族写 `albedo_band`（中位线性亮度区间，与 `tools/albedo_lint.py`、`examples/lighting/albedo-bands.json` 同一量）时，每个调过色的模块报告 `median_linear_y_after` 与 `albedo_band_pass`。
- 报告：`stats.material_families`（每个家族的锚点 Lab、目标 Lab、逐模块前后 ΔE 与区间判定、套件件的着色与色度色相）。
- 落地检查（所有世界）：props、风车与群落里的库模块和整体模型，逐个比较底面与足迹下 5×5 网格的地面。`float_m` 是底面减最低地面，超过 `grounding.float_tol_m`（默认 0.25）算悬空；`buried_m` 是最高地面减底面，超过 `grounding.bury_max_m`（默认 6）算埋得过深。结果写在 `stats.grounding`，有失败时加一条诊断。这里只合入检查本身；P-9 把 props、风车、整体模型改坐到足迹最低地面的放置改动仍在 P-9 分支。

**P-9b 补充（概念图对照 v3）**：
- 进场路：`approach.gate_toward_m` 决定外门、山脊进场端、栅栏弧与木门朝向，路仍从 `from_m` 起；`approach.via_m` 是路经过的点（蜿蜒的进场路）。
- 崖面岩石坡度规则：`cliff_dressing.slope`（`slope_deg`、`region_m`、`spacing_m`、`height_m`、`face_toward_m`/`min_facing`、`proud_m`、`sink_m`、`ward_margin_m`、`road_clear_m`、`min_ground_m`）。在群落地面的陡面上按抖动网格放岩石：按目标高度缩放，+Z 转向下坡方向，向外推出 `proud_m`，坐在岩石下坡半边的最低地面。外院与路带留空。物体 id `<compound>/cliff-rock#s<k>`。
- 生成栅栏：`modules.palisade_segment` 与可选的 `modules.palisade_gate_post`。段沿方案栅栏线按弧长摆放，相邻段重叠约 8%，长轴顺线，坐在线向两端与中点的最低地面；木门处留口，两根门柱夹住木门。物体 id `<compound>/palisade#k`、`<compound>/palisade-post#k`。没有 `palisade_segment` 时仍可用程序化占位 `palisade_role`。
- 材质家族：`families.<name>` 可以写 `target_srgb`（家族目标色，锚点也被调过去，只保留锚点的对比度）、`measure` / `protect`（库清单 `material_families` 掩膜的家族名：哪些纹素参与统计，哪些纹素不动）。
- 套件着色在 CIE Lab 里做色域钳制：着色后的均值取锚点的亮度；色度不超过 `kit_max_chroma`，色相落在 `kit_hue_deg` 之外时色度压向中性；三个通道整体缩放，不再逐通道各自截断（逐通道截断正是偏紫的原因）。`kit_hints` 把套件图集纹素按最近的提示色分类，只用本家族的纹素算套件均值。每件套件的 ΔE 前后、色度与色相写进 `gate.json` 的 `world.material_families[].kit_pieces`。
- 整体模型（远景城堡）坐在自身足迹下的最低地面，不再用台地高度。

#### 11.3d 建筑方案与参数化套件（BLENDER-ARCH，`rge-arch-plan/0.1`、`rge-arch-kit/0.1`）

专业流程的顺序：先画方案、白模，再用共享尺寸拼接的模块化套件和少数共享材质装出来。`rge-compound/0.1`（§11.3c）是方案器自己生成方案；本节是 **agent 直接写的方案**，按真实尺寸，由引擎装配、由 Blender 任务按方案出件。引擎 crate 里没有城堡专用代码：院、幕墙（砌体或木栅）、塔、门、建筑、道路、开口同样服务城墙、栅栏和房屋，城堡的具体内容都在数据里。

**方案**（`schemas/rge-arch-plan-v0.1.schema.json`，`crates/agf-assets/src/arch_plan.rs`；例子 `examples/arch/`）：
- 坐标是世界米，引擎轴：平面 `[x, z]`，y 向上。
- `materials`：至多六个共享材质槽（`stone`、`trim`、`roof`、`timber`…），每槽一个 PBR 集与**一个世界尺寸**；可写 `target_srgb_median`（实测目标中位色，如概念图墙面），任务据此算每通道一个线性增益。
- `masonry`：砌层高、转角石尺寸、灰缝宽与深。
- `openings`：门、城门、窗、箭孔的尺寸与类型（决定人体尺度检查的范围）。
- `profiles`：墙截面：墙高（地面到游道）、墙厚、垛墙（高、厚、垛宽、垛口宽、垛口深、压顶）、勒脚斜坡、勒脚石带、叠涩、基础深度、材质与修边槽。
- `wards`（由哪道闭合墙围成，内院写 `inside`）、`walls`（外墙面线的折线，`inside` 写院在行进方向的左或右；`walk_m` 每段游道高，`stairs`、`access`）、`towers`（圆、方、D 形；在墙的折点 `at_vertex` 或沿段 `at_edge`；半径、外凸 `projection_m`、高出游道 `rise_m`、屋顶、箭孔、通院门）、`gates`（在墙上的位置、开口、门楼块、可选侧塔、所接道路）、`buildings`（`role` 是自由字符串；占地、檐高、屋顶、`against` 靠哪道墙、`high_point`）、`roads`、`rules`（阈值）。
- `agf arch resolve <plan> --world W [--out]` 从世界地面（含所有群落印记）取样：每个墙折点与每段最低地面、塔与建筑的足迹最低点、未写的游道高（段内最高地面加墙高，向上取整到 0.25 m）。

**结构检查**（`agf arch lint <plan> [--world W] [--kit kit.json]`，`arch_lint.rs` 与 `arch_kit.rs`）。缺输入的项记 `not_run`，不算通过：
- 方案项：`closed_loops`（院墙闭合、不自交、内院在外院内）；`towers_on_wall_line`；`corner_and_run_flanking`（转角超过 `corner_deg` 必须有塔，塔/门之间的墙不超过 `max_run_m`）；`tower_clearance`（塔身间隙 ≥ 6 m，内外院之间也查）；`tower_tiers`（半径取套件档位 2/2.5/3/3.5/4 m，高出游道取整米）；`gate_on_road`；`buildings_placed`（在院内、贴墙、互不重叠、不压塔）；`human_scale`（开口、游道宽 ≥ 1 m、垛高 1.6–2.4 m、垛口窗台 0.8–1.3 m、砌层 0.15–0.6 m）；`walk_continuous_reachable`（游道高差只在塔或楼梯处变化，从院内楼梯、门或塔门可达每段）；`keep_on_high_point`。
- 套件项：`kit_covers_plan`；`seams`（墙端截面全部落在塔身内，嵌入不超过 `max_embed_m`）；`texel_density_uniform`（每个材质各件的 p95/p5 与名义密度）；`grounded`（墙件与塔基件的底不高于足迹下的最低地面）。

**装配在引擎**（`arch_kit.rs`，`agf arch assemble`）：
1. `--needs out.json`：方案需要的件清单（`rge-arch-needs/0.1`，按参数去重，id 由参数推出），以及尚无件类型的方案元素（`pending`，不静默丢掉）。
2. Blender 任务 `arch-kit` 按清单出件（docs/12 §9.7），写 `kit.json`（`rge-arch-kit/0.1`：每件的类型、参数、库模型 id、局部包围盒、各 LOD 三角形、实测纹素密度）与模型库。
3. `--kit kit.json --out props.json`：把件放成世界 `props[]`（带绝对 `y_m`）。墙段在 1 m 网格上用 8/4/2/1 m 模块贪心铺满，多出的不足 1 m 平分到两端，插进塔身；无塔折点按斜接量延长。塔是“塔基（基础 + 勒脚 + 石带）+ 4/2/1 m 塔身段 + 塔顶（叠涩垛口或檐口）+ 屋顶”的叠放，墙与塔都不缩放。

**木栅**（`construction: palisade` + `palisade`）：按方案的线、柱径、柱距、削尖长度、内侧横档高度与逐柱随机（高度、倾斜）由 `arch-kit` 用木材材质生成，和墙一样走 1 m 模块；每个模块单独取两端地面（解析后的折点地面插值），柱尖在高的一端上方 `height_m`，柱脚至少埋 `footing_m`，坡上的木栅因此跟着地形走（作者在地形折处加折点）。Tripo 栅栏件只作外观参考。检查：柱高 2–6 m、柱径 0.12–0.5 m、柱间缝 < 8 cm。

**v3 补充**：
- **场地整形**（`agf arch site <plan> --world W`）：
  - 方案生成地形印记，写成世界 `relief[]`：
    - 每个院一个 `plateau`（院墙多边形外扩到塔脚，取院的 `level_m`，外院肩宽 5 m，内院 3 m 做成陡坎）；
    - 每条道路一个坡道，按弧长线性爬到门所在院的标高。
  - 地形先按印记整形；整形后的陡带交给 ROCK 摆崖面件。
  - 基础件封顶 2 m：再深就是 `grounded` 不通过，提示抬高地形或改方案，不许更高的基础。
- **道路**：
  - `max_grade_deg`，默认 11°。
  - `agf arch resolve` 沿路每 2 m 取地面，生成 `profile_m`。
  - `reachable_from_road` 检查同时看坡度（任意 6 m 段）和路宽（≥ 2.5 m）。
- **新检查**：
  - `no_exposed_ends`：开放墙段必须止于塔或门。
  - `towers_swallow_walls`：墙在塔处的内侧面必须仍在塔身里；细塔要往内移，或者加粗。
  - 塔身间隙：同一道墙上的塔 ≥ 6 m，不同墙（内外院）之间 ≥ 4 m。
- **新件类型**：
  - `gatehouse`：双半圆塔、尖拱门洞、拱石、吊闸、门扇、垛口顶；`gateway` 不带塔。墙段在门块处断开，两侧各插入 0.3 m。
  - `building`：隅石、勒脚、束带、带斜面窗洞和琢石窗套的门窗、扶壁、叠涩垛墙，内收四坡顶或两坡顶加烟囱，可选角楼（`bartizans`）和楼梯塔（`stair_turret`）。
  - `windmill`：方案 `windmills[]` 给出塔身半径、高、帽、风叶（数量、长、宽、横档数、角度）。
  - 每种都有对应的 `*_footing` 基础件。
- **共享贴图**：
  - 件导出为 `.gltf` + `.bin`，贴图放在库的 `_shared/`，URI 写 `../_shared/<名>`。
  - 模型库清单顶层 `shared` 只锁一次哈希。
  - v3 全城堡 79 种件，库共 94 MB，其中共享贴图 83 MB；v2 是 13 种件就 209 MB。
- **非 CC0 素材**：材质槽的 `note` 写明 `DEMO-ONLY`（Fab 账户内素材）时，库清单的许可证字段会注明不可再分发。这类贴图只放仓库外（`.assets/fab`、`records/`），不进 git，也不进公开包。

**设防规则（`rules.fortress`，`arch_fortress.rs`）**：

规则取自真实的山嘴和山顶城堡：盖亚尔城堡、卡尔施泰因、上科尼斯堡；塔与门的做法参照皮埃尔丰和库西，见 Viollet-le-Duc 的《建筑辞典》。规则按数据检查，任何方案都可以打开；镇墙、房屋这类方案不打开。检查项如下：
- `tiers_step_up`：院沿 `inside` 链一级比一级高（≥ 3 m）；主堡在最内一院，且在最高处。
- `keep_far_from_gate`：主堡到主门的距离 ≥ 主门到最远墙点距离的 70%。
- `gates_staggered`：院与院之间的门偏离主门轴线（侧移 ≥ 6 m，或夹角 ≥ 25°）。
- `approach_under_walls`：道路至少 40% 的长度在墙外 25 m 以内，并且先经过一道外门（木栅门或外堡门）。
- `towers_flank`：塔身凸出墙面 ≥ 1 m，高出游道 ≥ 3 m；主门附近的塔不小于塔半径的中位数。
- `proportions`：幕墙高 8–12 m、厚 2–3 m；塔从脚到顶 15–25 m（容差 ±2 m）；主堡 25–35 m。
- `functional_buildings`：大厅和礼拜堂贴内墙（内侧、外侧都算）；下院有厨房、马厩、水井；有一处便门。
- `roof_by_type`：圆塔用锥顶或垛口平顶，方塔用四角攒尖、四坡或垛口平顶，大厅、礼拜堂、厨房、马厩用坡顶。
- `gatehouse_defences`：主门是门楼，带吊闸和吊桥坑。
- `open_edges_on_walls`：墙上不建的边（`open_edges`，相邻院共用的那段墙）必须落在另一道墙上。

**方案的配套能力**：
- 幕墙线从岩缘求出：`agf arch contour --world W --seed x,z --level h` 沿射线找地面跌破某标高的位置，再化简成多边形。
- 壕沟：`ditches[]` 由场地整形挖下去，吊桥跨在上面。
- 院与院可以相邻：外院把与内院共用的边标为 `open_edges`，不再建一遍。
- 方案用 `template` 字段记录所仿的城堡、出处和取舍理由。

**第三方套件接口**：方案的 `kit_map` 指向 `rge-arch-kitmap/0.1` 映射文件。文件里按件 id 或 `kind:<类型>` 给出替代模型，以及它在件坐标下的包围盒。装配时，映射到的件换用该模型，位置与生成件完全相同，其余件照常用生成件。`ModelLibrary` 对库共享贴图只解码一次，所有模型拿到同一个 `Arc<Image>`；渲染器按这个指针只上传一份 GPU 贴图。v3 首次整城渲染时 79 件各自解码 4K 贴图，导致 GPU device lost，这样改后不再重复。

**导航数据**（交互合同 §10.8，`arch_nav.rs`，`agf arch assemble --nav nav.json`，`rge-arch-nav/0.1`）：可走表面（游道条带、塔顶平台、院地面、道路）与连接（院内楼梯 `access`、游道折点的楼梯 `stairs`、游道进塔的门、塔的通院门、城门；门和城门 `toggle: true`）。套件 `kit.json` 每件另写件坐标下的可走面（`walkable`），碰撞代理是单独的 `_col.glb`。检查 `reachable_from_road` 在所有开关打开时，从道路经连接图走到每个可走面；真正的导航网格可达（坡度、净空）由 NAV 道（claude/tactical-nav）用这份文件烘焙后判定，在那之前记 `not_run`。

**碰撞外壳**：LOD0 三角网格对物理太重。`kit.json` 每件写 `hulls`（件坐标下的 `box` {min, max}、`cylinder`/`cone` {center_xz, radius, y}；墙件分勒脚、墙身、垛墙三个盒，塔件是圆柱，屋顶是圆锥），`agf arch assemble --kit` 把它们移到道具坐标（模型包围盒 x/z 中心、y 底）写进世界 `props[].hulls`。物理（RAPIER 道，`agf-core/src/play/collision.rs`）有外壳时优先用外壳，没有才退回三角网格；可走面见上面的导航数据。另有每件的 `_col.glb` 低模代理。

**风化遮罩**：按全引擎约定 `agf-weather-masks/0.1`（WEATHER 制定，§11.3w，claude/weather 8d7fc1a）。套件每件 LOD 网格把遮罩烘成 `COLOR_0` RGBA（Blender 浮点角点色，导出不做 sRGB 变换）：R 凸棱磨损、G 凹角锐度（未烘 AO，记 not_run）、B 离地高度（件的地线 y 处 1 → 2.5 m 处 0；屋顶和上段塔身没有地线，B 记 0）、A 雨痕源（法线 y < -0.5 的挑出面角点向正下方投射，3 m 内衰减，半宽 0.35 m）。模型库条目写 `"weather_masks": {"carrier": "COLOR_0", "height_ref_m": 2.5}`（`ModelEntry.weather_masks`；另有可选 `weather_protect` 材质名表）；碰撞件 `_col.glb` 不带遮罩。旧的 `TEXCOORD_1` / `_MASKS` 与 `uv1_role` 已作废。着色器读取归 WEATHER/LIGHT-2，本道只产出数据。

件的局部坐标：墙件沿 +X 从 0 到长度，外墙面在 z = 0，院在 +Z，y = 0 是基础底；塔件以 Y 轴为中心，y = 0 在件底，-Z 朝院外。风化不烘进贴图：引擎的世界空间风化（苔藓朝上与朝北、墙脚污渍、垛口下雨痕）直接作用；每个角点另带 `COLOR_0` 遮罩（上一段），供着色器使用。

#### 11.3w 模型风化顶点遮罩（`agf-weather-masks/0.1`）

模型库条目显式声明 `weather_masks: {"carrier":"COLOR_0","height_ref_m":2.5}` 后，glTF `COLOR_0` 的 RGBA 才作为凸棱磨损、凹处/AO、墙脚高度梯度和雨痕源；RGB 数据的缺省 A 为 0。遮罩按 primitive 存成可选的独立 RGBA8 顶点流，蒙皮和静态网格均可用；不占蒙皮权重或 UV1，LOD 必须随代表顶点保留对应的遮罩。glTF 材质的 `extras.agf_weather = "protect"` 或条目的 `weather_protect` 精确材质名可保护材质槽不受风化族覆盖。

使用 `agf assets lint-masks --input FILE [--height-ref M] [--mask-image FILE]` 核查三角形边长（有遮罩的部件最长边不得大于 0.75 m）；未烘焙或过粗有明确错误。离线核查用的 RGBA 图在顶点 UV 上采样，不能覆盖已有 `COLOR_0`。

#### 11.4 外部 AI 生成

可选图像或 3D 生成服务产物通过同一导入管线接入。记录 provider、模型标识、可提供的生成参数和产物 hash，保留实际输出。不能声称只保存 prompt 与 seed 就能永久重建相同结果。

来源为 hash 锁定的导入数据资产（见 11.3a）同样是被接受的来源；程序化生成保持为回退路径，不因导入资产而移除。

首版不内置 LLM 调用，不要求 API key，不实现自动复杂角色拓扑、绑定和动画重定向。Agent 也可以只组合公共资产或修改参数；这些路径具有同等地位。

### 12 数据验证与无窗口渲染

#### 12.1 两种无界面运行

| 模式 | GPU | 用途 |
| --- | --- | --- |
| 数据验证与协议回放 | 不需要 | schema、ViewStore、不变量、引用、recipe 与导入检查 |
| 无窗口渲染与截图 | 需要可用图形 adapter | 验证画面、相机、材质、UI、拾取与视觉回归 |

离屏模式不创建窗口，不等于不运行 GPU。窗口与离屏共用 agf-render 的 frame preparation、场景 pass、颜色转换和最终 UI 合成；仅末端选择呈现到 Surface 或将 final_sdr 复制到 staging buffer。没有可用 adapter 应报告 GPU 不可用；wgpu 的 noop 测试后端不执行图形计算，不能用来证明画面正确。[S1][S13]

可以在 CI 使用软件 adapter 做正确性 smoke test，但报告必须标明软件渲染；不得用其性能数字替代 M1 Max 或 RTX 5080 实机结果。

#### 12.2 Ready 条件

截图前至少满足：所需源资产和递归依赖完成、scene child 已实例化、指定表现配置已应用、相机与 viewport 固定、所需渲染 pipeline 可用、表现时间或动画帧固定。随后允许有限 warm-up；最后还必须等待目标帧的 UI 合成、GPU copy 与 mapping 完成，不能把“已提交 GPU 命令”当成截图已完成。[S13][S14]

固定 sleep 不是 ready 判断。超时必须报告卡在哪个阶段以及仍未完成的资产或 pipeline。成功截图返回文件、尺寸、相机、presentation time、场景版本、adapter/backend 与资源诊断摘要。

#### 12.3 视觉回归

同一平台和固定图形环境可以做有容差的图片比较；跨 Metal、Vulkan、DX12 不承诺逐像素一致。基线应记录分辨率、质量档、驱动、依赖锁定版本和资产 hash。

必须结合结构化断言：对象是否存在、world/map→screen 投影是否正确、选择目标是否正确、包围盒是否在视野内、必需资产是否 loaded。漂亮截图不能证明命令被正确发送，也不能替代协议测试。

### 13 性能测量要求

本节定义测量方法和优化目标，不宣称预先达成性能。

| 项目 | 固定方法 |
| --- | --- |
| 构建 | release；记录 Git commit、Cargo.lock hash 与 feature 集合 |
| 图形环境 | 记录 OS、adapter、backend、驱动、分辨率和质量档 |
| 2D 场景 | 使用 `06-implementation.md` 的 `bench_2d_small`；不另建一套验收负载 |
| 3D 场景 | 使用 `06-implementation.md` 的 `bench_3d_small`；三角形、材质、阴影以该 fixture 为准 |
| 帧时间 | 记录 p50/p95/p99，区分可获得的 CPU/GPU 时序；不可用字段标 unavailable |
| 输入延迟 | 点击到本地高亮与命令到权威更新分别测量 |
| 加载 | 冷缓存、暖缓存分别报告，并包含资源总字节数 |
| 内存 | CPU RSS 和引擎追踪 GPU allocation 分开；后者不能标成准确系统显存总量 |

所有负载、时间预算、预热和采样时长均以 `06-implementation.md` 的性能验收章节为唯一权威定义。本文只补充图形测量含义，不设第二套阈值。实施阶段在 M1 Max 与 RTX 5080 上记录真实基线；没跑过的平台不得声称通过。

优化顺序：减少无意义每帧工作，复用资源，限制交互候选，分块裁剪与增量更新，再依据 profiler 决定是否需要更复杂 GPU 路线。后端人口数不等于前端可视对象数；社会模拟应先提供区域聚合和可见对象，不把全部人口逐个创建为前端绘制对象。

### 14 实验与验收清单

以下编号可直接作为测试或验收报告 ID。每项记录所用场景、命令或操作、预期、实际和证据路径；确实不具备图形环境时标阻塞，不假造截图。

#### 14.1 坐标与地图

| ID | 实验 | 通过条件 |
| --- | --- | --- |
| RA-001 | 加载带轴标与非对称门的测试地图 | 2D/3D 的东南方向、米/像素尺度一致，无镜像 |
| RA-002 | 点选首格、边界格和地图外部 | 格索引、中心坐标和外部拒绝结果准确 |
| RA-003 | 缩放窗口、调整 DPI、移动 egui 面板 | 相同画面对象仍命中正确 object_id，无 viewport 偏移 |
| RA-004 | 鼠标指向一格并滚轮缩放 | 鼠标下地图位置在浮点容差内保持稳定 |
| RA-005 | Tiled 多 tileset 加 H/V/对角翻转 fixture | 图案与固定参考一致，无 GID 越界 |
| RA-006 | 导入 infinite 或 hex fixture | 明确错误含功能和位置，不产出残缺成功地图 |
| RA-007 | 检查 `bench_2d_small` 地面地图实体数 | 地面按 chunk/material 组织，不为每个 tile 生成独立表现对象或 draw call |

#### 14.2 交互与 UI

| ID | 实验 | 通过条件 |
| --- | --- | --- |
| RA-010 | 单击重叠对象和透明 sprite 空洞 | 命中顺序与声明的可见/交互顺序一致 |
| RA-011 | 点击 GLB 的不同 mesh child | 均映射到正确稳定 ViewEntity.id/object_id |
| RA-012 | 点击 UI 后的地图对象 | UI 捕获时无地图命令；非捕获区可正常点选 |
| RA-013 | 按下对象后拖动，再释放 | 只出现拖拽语义，不额外发送 click |
| RA-014 | 单选、Shift 增减选择 | 只含可见可选对象，顺序稳定；框选不计首版必需验收 |
| RA-015 | 悬停或选中对象随后被删除/隐藏 | 选择、hover、详情和命令目标全部失效 |
| RA-016 | 输入中文并用回车确认候选词 | 预编辑期间不提交意图，确认后只按明确提交触发一次 |
| RA-017 | 中英文长文、复制粘贴与最小窗口 | 无方框缺字，日志可滚动，输入及提交按钮可达 |
| RA-018 | 输入框聚焦时按游戏快捷键 | 不移动相机、不删除地图对象、不重复处理按键 |

#### 14.3 资源与生成

| ID | 实验 | 通过条件 |
| --- | --- | --- |
| RA-020 | 同参数两次构建 builtin.token 与 builtin.house | 规范化产物 hash 一致，缓存第二次命中 |
| RA-021 | 仅改变房屋宽度或 token 颜色 | 对应视觉与报告字段变化，其他无关参数不漂移 |
| RA-022 | 改动依赖纹理后重建 | cook key 变化，客户端更新新纹理 |
| RA-023 | 构建失败与热重载失败 | 旧资产仍可用，无半成品发布，报告指出失败阶段 |
| RA-024 | GLB 缺贴图、无效 scene/clip、未支持 required 扩展 | 每项均明确失败，不以黑材质或静态替代掩盖 |
| RA-025 | 相同模型放置 100 次 | 资源句柄共享，模型内容不重复加载 100 份 |
| RA-026 | Blender 未安装 | 两个 builtin recipe 可用；环境检查报告外部 Blender 不可用，已存在 GLB 仍可导入 |
| RA-027 | 外部生成素材导入 | 保存实际产物 hash 与来源，离线重开仍可加载 |
| RA-028 | 缺少 3D 变体 | 明确缺失诊断，不能宣称自动完成 2D 转 3D |

#### 14.4 状态一致性与离屏

| ID | 实验 | 通过条件 |
| --- | --- | --- |
| RA-030 | 同一 trace 分别运行 2D 与 3D | 最终 ViewStore、object_id 集和命令语义一致 |
| RA-031 | 播放移动动画后收到后端拒绝或修正 | 表现回到权威状态，不反向污染 ViewStore |
| RA-032 | 重连到一次性事件之后的 snapshot | 恢复持久状态，不重复播放已消费事件 |
| RA-033 | 资产加载中切换场景 | 旧任务完成后不能把对象生成到新场景 |
| RA-034 | 无窗口截图固定相机与固定时间 | 必需资源 ready 后产生正确尺寸图片和完整报告 |
| RA-035 | 无 GPU 环境运行数据验证 | 数据验证成功运行；截图单独报告 GPU 不可用 |
| RA-036 | 无效或永不就绪资产截图 | 有界超时并列出未完成项，不无限等待 |
| RA-037 | 固定性能 fixture 测量 | 输出真实 p50/p95/p99 与硬件信息，未测字段不伪造 |

### 15 官方参考来源

以下资料用于确认基础能力和格式约束，访问日期为 2026 年 11 月 21 日。AGF 的子集、默认行为与验收要求是本设计的工程决策。M0 应记录实际锁定版本；实现不得混用不同版本 API 示例。

- S1 [wgpu 30.0.2 官方 Rust API](https://docs.rs/wgpu/30.0.2/wgpu/)
- S2 [egui-wgpu crate 与依赖](https://docs.rs/crate/egui-wgpu/latest)
- S3 [egui-wgpu Renderer](https://docs.rs/egui-wgpu/latest/egui_wgpu/struct.Renderer.html)
- S4 [winit IME 事件](https://docs.rs/winit/latest/winit/event/enum.Ime.html)
- S5 [Khronos glTF 2.0 规范](https://registry.khronos.org/glTF/specs/2.0/glTF-2.0.html)
- S6 [Khronos glTF Schema](https://github.com/KhronosGroup/glTF/tree/main/specification/2.0/schema)
- S7 [Tiled JSON Map Format](https://doc.mapeditor.org/en/stable/reference/json-map-format/)
- S8 [Tiled Global Tile IDs](https://doc.mapeditor.org/en/stable/reference/global-tile-ids/)
- S9 [Blender 命令行参数](https://docs.blender.org/manual/en/5.0/advanced/command_line/arguments.html)
- S13 [wgpu Buffer 的 map/readback 生命周期](https://docs.rs/wgpu/latest/wgpu/struct.Buffer.html)
- S14 [wgpu Device 的 polling 与错误处理](https://docs.rs/wgpu/30.0.2/wgpu/struct.Device.html)

## 05 Agent 工具

### 1 制作工作流

Agent 的最小工作闭环为：读取 Schema 和项目 → 修改文本内容或生成资产 → 执行静态检查 → 生成可复现预览 → 运行交互测试 → 比较状态与性能 → 保留可审查的修改。开发者可以全程不用场景编辑器。

CLI 操作两类资源，必须分清：一类是本地项目内容，如 prefab、地图装饰、主题和资产；另一类是经后端授权的游戏行为，如移动、交谈、交易。修改场景装饰不等于在 TRPG 后端创建 NPC；真实 NPC、物品和规则对象必须通过后端已有的内容入口或游戏命令创建。不得用开发工具直接改写客户端状态来伪装游戏行为成功。

首版不运行内置大模型，不管理提示词代理，不要求任何 LLM API key。Agent 是调用工具的外部开发者。MCP 可以以后包装相同 command handler；首版先把 CLI 的输入、输出、错误和退出码做稳定。

### 2 命令语法

下列 `agf` 命令是待实现的产品接口。交付包当前可运行的内容校验脚本另见 README；不能把这些目标命令描述为已经安装。

| 命令 | 核心参数 | 成功结果 |
| --- | --- | --- |
| `agf doctor` | `--json` | 工具链、图形适配器、中文字体、可选 Blender 的实际能力报告 |
| `agf project init` | `--path DIR --template map-rpg` | 创建具有 2D/3D profile 的最小项目和内置示例资产 |
| `agf project check` | `--project FILE --json` | Schema、符号引用、坐标、资产依赖和来源检查 |
| `agf asset inspect` | `--source FILE --json` | 类型、哈希、尺寸、节点、clip、扩展与依赖，仅读取 |
| `agf asset import` | `--project FILE --source FILE --entry FILE --json` | 验证并复制源文件，登记一个 AssetManifest 条目 |
| `agf asset build` | `--project FILE --recipe FILE --json` | 执行允许的内置 recipe，生成 PNG 或 GLB 及构建报告 |
| `agf asset cook` | `--project FILE [--asset-id ID] --json` | 生成带内容哈希的运行时资产和索引，原子发布 |
| `agf asset lint` | `--project FILE [--asset-id ID] --json` | 检查已登记及已构建资产，不修改文件 |
| `agf asset preview` | `--project FILE --asset-id ID --profile 2d或3d --out DIR --json` | 2D 透明底预览或 3D 多视角预览，加结构化质量报告 |
| `agf scene replace` | `--project FILE --scene-id ID --source-file FILE --expect-sha256 HASH --json` | 用校验通过的新 SceneDefinition 原子替换一个场景文件 |
| `agf run` | `--project FILE --profile 2d或3d [--watch]` | 打开原生客户端，连接配置中的后端 |
| `agf capture` | `--project FILE --snapshot FILE --profile 2d或3d --camera ID --out DIR --json` | 固定逻辑状态的离屏图片和 inspection 报告 |
| `agf replay` | `--trace FILE --json` | 无 GPU 重放消息，输出末尾 revision、状态摘要和错误 |
| `agf test plan` | `--changed-files FILE --json` | 根据变更路径、依赖和共享合同返回必测 suite、原因、所需设备及未覆盖风险 |
| `agf test run` | `--suite FILE --out DIR --json` | 按 agf-test/0.1 运行案例，生成状态、语义断言、trace 与按能力要求产生的截图 |
| `agf test replay` | `--bundle DIR --out DIR --json` | 重放失败证据；校验版本/内容/能力，无法精确复现时明确说明 |
| `agf test baseline propose` | `--run DIR --out DIR --json` | 生成旧图、新图、差异、原因与指标候选；不更新已接受基线 |
| `agf test baseline accept` | `--proposal FILE --review-record FILE --json` | 校验审查记录及绑定 hash 后接受明确范围的基线，保留历史 |
| `agf bench` | `--project FILE --case bench_2d_small或bench_3d_small或bench_sync或bench_session --out DIR --json` | 按 06 的唯一基准定义产生逐帧数据和汇总 |
| `agf package` | `--project FILE --target TARGET --out DIR --json` | 组装客户端及必要内容，生成资产来源清单 |

表中“或”表示枚举选择，实际参数分别为 `2d`、`3d`、`bench_2d_small`、`bench_3d_small`、`bench_sync`、`bench_session`，不是含汉字的 shell 参数。路径用独立参数传入；不要把用户提供的路径拼成 shell 字符串执行。

`asset import --entry` 读取符合 content Schema 中 `Asset` 定义的单项 JSON。条目中的 source.path 是复制后相对项目根的目标位置，source.sha256 是期望的源内容哈希；使用 inspect 获得。导入必须检查哈希并在目标已存在且内容不同时报冲突。它不自动选择一个未知资产的许可，也不覆盖源文件。复杂格式先经外部工具转换到支持的格式，再导入。

`asset build` 只生成产物与 build report；Agent 随后使用报告构造或更新 manifest，再执行 cook。这样构建步骤不会在未审查元数据时悄悄改变项目引用。内置 recipe 只允许 `builtin.token`、`builtin.house`。Blender 脚本由外部开发流程执行，其 GLB 产物走普通导入。

`scene replace` 的 expected hash 指原场景文件的原始 UTF-8 字节 SHA-256，格式为 `sha256:...`。目标内容变化时返回 `CONTENT_CONFLICT`，不能覆盖他人修改；跨文件修改先由 Agent 在 git 工作区完成，再执行整体 check。首版不实现自定义多文件事务数据库。

### 3 统一输出和退出码

普通一次性命令在 `--json` 模式下只向 stdout 写一个最终 JSON 对象；进度和诊断写 stderr。长期 `run --json` 使用带 `kind` 字段的 NDJSON，一行一个完整 JSON，第一行报告进程启动，最后一行报告退出。不要把彩色日志混入 JSON 输出。

```json
{
  "schema_version": "agf-tool/0.1",
  "ok": false,
  "command": "project.check",
  "errors": [
    {
      "code": "ASSET_NOT_FOUND",
      "file": "prefabs.json",
      "pointer": "/prefabs/1/profiles/3d/asset_id",
      "message": "所引用的资产不存在",
      "related_id": "prop.door",
      "retryable": false
    }
  ],
  "warnings": [],
  "artifacts": [],
  "metrics": {}
}
```

报告使用 `errors`、`warnings` 数组和 `artifacts` 路径清单；`ok=true` 必须意味着该命令的所有必需步骤完成。单个资源失败时整体不得无条件报告成功。`pointer` 是 JSON Pointer；全局错误可省略 file、pointer、related_id。错误码稳定，message 默认中文。

| 退出码 | 含义 | Agent 下一步 |
| --- | --- | --- |
| 0 | 成功 | 继续下一阶段 |
| 2 | 参数、Schema 或内容错误 | 根据错误位置修正输入 |
| 3 | 文件或资源不存在、依赖不满足 | 修复引用或补全资源 |
| 4 | 后端连接或同步失败 | 检查状态和日志，不重做未知游戏行为 |
| 5 | 没有可用 GPU、图形能力或窗口系统 | 可继续纯数据工作，不能宣称视觉验收通过 |
| 6 | 内容 hash 冲突 | 重新读取并合并内容 |
| 7 | 测试或性能门禁不通过 | 读取断言与指标，修正后重跑相关测试 |
| 8 | 运行时内部错误 | 保留最小复现与日志 |

主要错误族包括 `SCHEMA_INVALID`、`COUNTER_INTEGER_ENCODING`、`CONTENT_CONFLICT`、`ASSET_NOT_FOUND`、`ASSET_LOAD_FAILED`、`UNSUPPORTED_ASSET_FEATURE`、`UNSUPPORTED_MAP_FEATURE`、`INVALID_COORDINATE`、`STREAM_GAP`、`REVISION_MISMATCH`、`GPU_UNAVAILABLE`、`READINESS_TIMEOUT`。具体协议拒绝码见 03。未知错误也必须含稳定的上层 code 与诊断详情。

### 4 文件和符号解析

`project.agf.json` 所在目录就是项目根。其 `asset_manifest`、`prefab_catalog`、`scene_files` 以及这些文件中 source.path 均相对项目根解析，而不是相对各自文件夹解析。仓库中的 `examples/content/project.agf.json` 是最小有效例子。

相对路径必须使用 `/`，不得包含绝对路径、盘符、`..`、NUL、换行或符号链接逃逸。所有文件名在大小写折叠后也必须唯一，避免 Windows、macOS 与 Linux 之间出现不同解析结果。读取时先进行路径规范化，再检查最终 canonical path 位于项目根以内；不能只用字符串前缀检查。

资产由 `asset_id` 引用，prefab 由 `prefab_id` 定义，ViewEntity.prefab 指向该键。SceneDefinition.map_asset_id 在 v0.1 专用于 2D tilemap；3D 以 scene bounds 生成基础地面，并加载 decorations 与后端实体。项目名、文件名、界面显示标签都不能冒充稳定 ID。

规则与优先级为：

- **wire 格式**以 `schemas/agf-v0.1.schema.json` 为准；顺序、权限、原子性等语义以 03 为准。
- **内容格式**以 `schemas/agf-content-v0.1.schema.json` 为准；空间、导入与变换语义以 02、04 和本节为准。
- **产品范围与验收**以 01 和 06 为准。不得为了通过 Schema 而删掉产品要求。
- 检测到规范、Schema 与示例互相冲突时，先报告并用最小修订使其一致；不得任选一个解释后掩盖另一个。

Schema 使用 Draft 2020-12。实现应缓存本地 Schema 和 `$id` 映射，禁止校验时从网络下载 `$ref`。既有两个 `$id` 为 `urn:agf:wire:0.1` 与 `urn:agf:content:0.1`。公开数据不包含 renderer 的序列化 GPU 类型。新增测试格式使用 `urn:agf:test:0.1`，独立于前两个格式。

Rust DTO 是实际 codec；Schema 约束数据形状，语义 validator 约束跨字段关系。首版可手写 DTO 并对照已冻结 Schema；后续如使用 schemars，必须显式检查生成物差异，不能让自动生成覆盖既定协议。

### 5 内容字段的补充语义

#### 5.1 Project

必需字段为 schema_version、kind、project_id、title、locale、asset_manifest、prefab_catalog、scene_files、default_scene_id、default_profile 和 backend。`ui` 为可选对象，缺省是 `font_asset_ids=[]`、`scale=1`、`theme=dark`。空字体列表表示使用随客户端分发的已许可中文默认字体，不表示可以假设操作系统自带合适字体。

backend.url 只接受 HTTP/HTTPS URL；明文 HTTP 默认仅允许 loopback。本机示例使用 4317 作为可覆盖默认端口，端口冲突时报告错误，不能占用或关闭未知进程。token_env 只保存环境变量名称，不把认证 token 写进项目或截图报告。

#### 5.2 AssetManifest 与导入描述

Asset.source 为 `file` 或 `builtin`。file 必须含 source.path 和 source.sha256；builtin 只引用打包的 token、cube、plane、house。`asset_type=image` 必须给出 image 导入对象；`asset_type=gltf` 必须给出 gltf 导入对象。空 frames 表示整张图片，空 clips 表示没有动画。

image.frames 的 `rect_px=[x,y,width,height]` 使用图片左上角原点，x 向右、y 向下；宽高必须大于零且矩形不超出源图片。`pivot_px` 相对当前帧左上角，必须在帧内；若提供它，则代替 prefab.pivot 的 2D 锚点，不能两次叠加偏移。image.clips 按逻辑 clip_id 映射 `frame_ids`，每帧时长读取 frames.duration_ms。

gltf.scene_index 和动画 animation_index 必须实际存在。gltf.clips 将逻辑 clip_id 映射到唯一 animation_index；VisualState.clip 和一次性 animate 事件都用逻辑 clip_id，不直接猜测可能重名的源动画名称。引用缺失或有 required extension 不支持时必须明确失败。

生成器版本、依赖 hash、归一化步骤、导入器版本、目标 profile、产物 hash、警告等写入机器生成的 build/cook report，避免维护两份互相漂移的手写 metadata。provenance 保存来源、作者、许可和署名要求；示例使用 `LicenseRef-Project-Original` 表示项目原创来源，发布前应落实为项目自己的明确许可文件。

#### 5.3 Prefab 与变换

每个首版 prefab 必须同时包含 `profiles.2d` 和 `profiles.3d`。这是一项首版示例与通用内容的约束；未来仅单模式项目可通过新的内容版本扩展，当前不能以缺失 profile 作为“支持 2D/3D”。

VisualBinding.size 是 `[width,height,depth]` 的目标显示包围盒尺寸，单位为 map unit，不是缩放倍率。2D 第三项固定为 1；3D 根据已归一化源包围盒进行轴向 fit。若源某轴零厚度，该轴目标尺寸只能为零。骨骼角色必须保持各非零轴相同缩放比，防止意外变形。

pivot 为源包围盒中的归一化锚点 `[0..1]`。3D 底部中心为 `[0.5,0,0.5]`，2D 底部中心为 `[0.5,0,0]`。root_rotation_rad 顺序为先 X、再 Y、再 Z；使用列向量时为 `Rz * Ry * Rx`。3D 根变换为 `T(anchor) * Ry(yaw + state_rotation) * Rroot * Sfit * T(-source_pivot)`；2D 使用对应的 Z 轴旋转。资产导入完成的坐标修正不得在这里重复施加。

拾取代理的 size/offset 都是 map unit，offset 为对象视觉 anchor 下的局部 xyz。rect 为 `[宽,高]`，circle 为 `[半径]`，box 为 `[宽,高,深]`，capsule 为 `[半径,总高度]`。代理几何以自身中心为原点；底部 anchor 的 box/rect 需要 offset.y 等于高度的一半，不能默认都填零。capsule 总高不得小于直径。

mode=alpha 只适用于 2D，threshold 用源纹理 alpha，忽略边框和选中高亮；mode=ignore 不产生拾取命中。behavior=target 产生候选目标，block 消费命中并挡住后层，passthrough 允许继续检查后层。最终游戏目标仍要求 `pickable=true` 且有 object_id；视觉遮挡和目标授权是两件事。

VisualState 缺省 `loop=true`、`speed=1`、白色 tint 与零 rotation_offset。fallback_state 只能指向同一 binding.states 中的键，并且不得形成环。没有 clip 的状态依然有效，如示例门通过非对称形状、旋转和颜色区分开闭。丢失 clip 时显示静态最终状态并给出资源诊断，不能因此改变后端逻辑。

#### 5.4 Scene 和相机

bounds 必须满足 min_u < max_u、min_v < max_v。至少有一个 2D 正交相机和一个 3D 相机。camera 的 distance、ortho_height、near、far 均为 map unit，3D 乘 meters_per_map_unit，2D 的平面跨度乘 pixels_per_map_unit。near 必须小于 far，controls 各 min 小于等于 max；focus 不随 profile 改变含义。

3D 相机的 yaw/pitch 表示望向 focus 的方向：`d=(sin(yaw)*cos(pitch), sin(pitch), cos(yaw)*cos(pitch))`，相机位置为 `focus-d*distance`。负 pitch 表示向下看，零 yaw 朝 +v。透视相机使用 fov_y_rad；正交相机使用 ortho_height，另一项保留但不参与投影。2D 固定俯视，orbit 的 yaw/pitch 不改变地图轴向。

Scene.environment 未提供时采用示例中的灰色清屏、环境亮度 100、方向光 15000 lux、yaw 0.7、pitch -0.8 和开启阴影；这些是项目默认画质配置，不是物理精确性承诺。玩家偏好可关闭阴影；性能测试必须固定配置。2D 渲染忽略 3D 光照并保留清屏颜色。

#### 5.5 Recipe

两种 recipe 都固定 `generator_version="1"` 并记录 seed。token 参数为 size_px、shape、fill_color、border_color、border_px；border_px 必须小于 size_px/2。house 参数为 width_m、depth_m、wall_height_m、roof_height_m、wall_color、roof_color；形状为矩形墙体加双坡屋顶，原点位于底部中心，+Y 向上，+Z 为正面。不自动生成房间规则、可进入区域、门交互或碰撞判定。

内置几何与光栅生成器只使用参数和 seed；相同工具版本、相同输入重复执行应输出相同文件 hash。首版避免生成时间戳、随机 UUID 等非确定字段。外部 AI 图片/模型则保留实际产物、模型与参数、来源和 hash，不承诺同一提示词可再次得到同一文件。

#### 5.6 角色化资产：查询、导入与项目锁文件（ADR-023，2026-11-25）

引擎提供角色要求、解析顺序和导入工具；资产归项目所有，由 agent 自己查找、声明许可后导入。引擎不列第三方来源。细节见 docs/12 §8，这里只写命令合同。

| 命令 | 作用 | 联网 |
|---|---|---|
| `agf assets roles [ROLE]` | 角色词表与要求（`assets/roles/asset-roles.json`） | 否 |
| `agf assets search [QUERY...] [--project DIR] [--source S]` | 已安装候选：项目导入、随引擎扫描、生成资产、引擎生成器 | 否 |
| `agf assets resolve --world FILE` | 世界用到的每个角色在当前策略下的选择与 `missing:` 建议，不建几何 | 否 |
| `agf assets import --project DIR --id ID --role ROLE --license ID --source URL (--input PATH \| --fetch-list FILE \| --url X.glb) [--yes]` | 取得 → 读 glTF → 按角色处理（LOD、卡片、impostor、风权重）→ 校验要求与许可白名单 → 装入 `<project>/.assets/<id>/`，写锁文件 | 仅 URL 输入且带 `--yes` |
| `agf assets fetch --all --project DIR [--yes]` | 按锁文件重新取得输入、重处理、逐文件核对产物哈希 | 缓存缺失且带 `--yes` |
| `agf pack build <项目目录 \| 清单.json> [--out DIR\|X.tar]` | 确定性构建 `agf-pack/0.1` 包（默认输出 `AGF_PACK_DIR`），过再分发闸门，生成 `LICENSES.md` | 否 |
| `agf pack add <目录 \| pack.json \| https URL> --project DIR [--yes]` | 显式安装：报体积、校验全部哈希、锁文件记 `pack:<id>@<version>` | 仅 URL 且带 `--yes` |
| `agf pack verify (--project DIR \| 包目录)` | 逐文件校验包与项目导入 | 否 |
| `agf pack list [--project DIR]` | 项目引用的包与本机已有的包 | 否 |
| `agf demo <world> [--yes] [--out DIR] [--no-render]` | 补装示例项目的包与导入，再渲染英雄镜头 | 需要时且带 `--yes` |

- `--license` 必填，由 agent 按来源页核实后声明，工具从不推断；不在项目 `allow_licenses` 里的许可在导入时拒绝（`LICENSE_NOT_ALLOWED`）。
- 下载前先输出计划（文件数、MB、未知大小数）；没有 `--yes` 只输出计划、不下载。下载进机器缓存 `AGF_ASSET_CACHE`（默认 `~/Library/Caches/agf/assets`，`<host>/<path>` 布局）。
- 失败码：角色要求不满足 `ROLE_REQUIREMENTS_NOT_MET`（附逐条违规与实测值），处理结果与锁文件不一致 `NOT_REPRODUCIBLE`，输入哈希不符 `ASSET_HASH_MISMATCH`。
- 锁文件 `<project>/assets.lock.json`（当前 `rge-project-assets/0.2`）入 git；`.assets/` 不入 git。项目包引用统一由 `agf_assets::project_assets::ProjectAssets::open` 解析，热重载也使用它返回的监听路径。相对路径以 `AGF_PROJECT_ASSETS` 或项目 `asset_dir` 为根；机器本地路径只查记录位置。仅旧版 `rge-project-assets/0.1` 的机器本地路径在记录位置缺少包清单时可回退到 `AGF_PACK_DIR/<目录名>`；仍须匹配包引用及清单 SHA-256。新版不回退：请在记录位置安装锁定的包，或有意更新锁定记录。构建报告 `stats.asset_resolution` 与世界诊断给出每个角色的来源、原因和缺口。
- 包构建失败码：许可或生成器不在再分发表里 `unknown to the redistribution gate`；包校验失败 `pack.verify` 返回 `ok:false`、退出码 7。
- 导入工具在 `tools/asset-import`（独立 crate，meshoptimizer 绑定只在它的 Cargo.lock 里，不进引擎依赖）；`agf assets import/fetch` 依次找 `AGF_ASSET_IMPORT_BIN`、`agf` 同目录的 `asset-import`、否则 `cargo run --release` 该工具。

### 6 内容 hash 与 cook 的边界

`content_hash` 用于握手识别同一份逻辑内容，不等于程序版本，也不等于一张渲染截图的 hash。v0.1 的 `agf-content-sha256-v1` 算法按以下步骤实施：

1. 收集 asset manifest、prefab catalog、所有 scene 文件，以及其中 `source.kind=file` 的递归源文件依赖；去重并按 UTF-8 路径字节升序排列。
2. 不包含 project.agf.json 中的 URL、认证环境变量、默认 profile、窗口偏好；project_id 在握手中单独校验。未被 manifest 引用的 recipe、缓存、日志和临时文件也不进入集合。
3. 对每个原始文件字节计算 SHA-256。索引前缀为 ASCII `AGF-CONTENT-1` 加换行。
4. 每条索引写入 `relative_path + NUL + lowercase_hex_sha256 + LF`，最后对整个索引字节计算 SHA-256，结果以 `sha256:` 前缀表示。
5. 提交 content.lock，记录算法名、路径和每个文件 hash；发行校验另对 cooked 文件做完整性检查。

采用文件原始字节意味着修改空白也会改变 hash，这是允许的。首版不要求 Python、Rust、JavaScript 对任意浮点 JSON 进行完全一致的“语义规范化”。跨语言适配器读取 content.lock 就能使用相同 hash。

cook cache key 包含源与所有递归依赖 hash、导入配置、工具版本、目标 profile 及必要的构建选项。目标平台相关纹理或 GPU 缓存使用不同 key。源、产物、登记内容三者分开保存；先写临时输出，校验成功后原子更新索引。生成失败保持上一份可用产物，不能留下半包资源。

### 7 观测与视觉验证

#### 7.1 可观察状态

每个可截图 frame 绑定 `{frame_id, session_id, epoch, scene_generation, seq, revision, tick, content_generation, viewport, profile, render_profile, execution_path}`。运行中 `inspect` 读取同一 frame stamp 的数据，不能拼接前一帧的 UI 与后一帧的 selection。开发接口公开如下只读内容：

| 视图 | 必需内容 | 用途 |
|---|---|---|
| replica | session/epoch/seq/revision、对象 ID 和状态、命令状态 | 判断后端更新是否已应用 |
| presentation | profile、相机、对象变换、屏幕包围框与可见性 | 判断坐标、映射或布局是否错误 |
| interaction | hover、selection、pick 候选及阻挡原因、最近输入所属控件 | 判断没点中、点错或 UI 穿透 |
| ui | 稳定 widget_id、rect、enabled、focus、composition 状态 | 自动点击和焦点断言；不是完整 UI 实现内部树 |
| assets | 依赖 ID、hash、CPU/GPU readiness、generation、失败阶段 | 定位异步资源或热重载问题 |
| render | draw/batch 数、三角形、逻辑资源字节、pipeline key、GPU errors、capture 状态 | 定位绘制错误与资源回归 |

CLI 当前规格不新增一个开放网络调试端口。runner 进程内通过 `Inspector` 接口取数据；`capture`/`test run` 将结果写入文件。长期运行的控制协议将来再设计，不能默认对远程客户端开放测试状态写入。

#### 7.2 捕获完成合同


一次 capture 的结果是图片加 inspection.json。后者至少记录引擎版本、content_hash、fixture hash、profile、scene_id、camera_id、分辨率、固定时间、可见对象 ID、各对象屏幕包围框、资源状态与错误。这样 Agent 不仅能看图，还能知道目标是否真的加载、是否可点选。

渲染就绪条件是：必要资产及递归依赖 Ready、场景实例化完成、相机矩阵和布局更新完成、相关 pipeline 不再编译、GPU upload 和本次渲染提交已完成，UI 绘制及所有 readback 完成。预热帧只用于管线/资源准备，不能替代 readiness 屏障，也不能悄悄推进测试固定 tick。每个等待都有上限和错误信息。超时返回 `READINESS_TIMEOUT` 及阻塞对象；禁止用固定 sleep 后截图代替这些条件。

GPU 能力检查与纯数据检查分别报告。`project check`、`replay` 和 protocol/core 测试不依赖 GPU；`capture`、asset preview、交互截图和 bench 必须实际获得图形适配器。没有 GPU 时不生成“看起来像游戏”的替代图片冒充渲染输出。

首次视觉回归采用明确对象检查与少量人工/Agent 图像检查，再对同一硬件和渲染配置建立容差基线。跨 Metal/Vulkan/DX12 不要求逐像素一致；必须验证对象身份、布局、交互与不透明/透明状态一致。截图只是证据之一，不能替代状态断言。

### 8 交互测试如何执行

自研版使用 Rust testkit 加严格的 `agf-test/0.1` 声明式测试合同，字段与执行语义见 [10](#10-机器测试合同)。它不是任意脚本虚拟机：步骤与断言是有限类型，不执行 JSON 中的 Rust、shell、JS 或任意表达式。低层数学、GPU ABI 等测试继续用 Rust 测试代码，不硬塞进 JSON。

测试环境启动符合正式 HTTP/SSE 协议的示例后端，并在客户端注入与真实输入共用的 pointer/key 事件。不能直接调用业务处理函数来证明“鼠标点击通过”。

固定案例先让相机把 MapPosition 投影到屏幕，再在对应像素注入鼠标按下与抬起；检查完整命中路径、选中 object_id 和发出的 PlayerCommand。UI 自动化映射注册稳定的控件 ID、屏幕矩形、enabled 与焦点状态，例如 `intent-input` 和 `action/door.open`。测试点击该控件的实际矩形，而不是绕过 UI 直接发送命令。

输入测试至少覆盖：2D 与 3D 点击同一扇门产生同一逻辑目标；菜单处理后端拒绝；UI 遮挡下的点击不穿透；Shift 多选逻辑对象去重；文字原样送达；重复提交不重复执行；角色正在动画时拾取仍映射正确。IME 的中文候选输入、组合回车和原生窗口焦点，需要在真实目标操作系统上补一次手动 smoke，自动注入字符串不能证明 IME 正确。

测试中的 mock 后端只实现明确的测试状态机，例如门开闭、移动和接收文字；必须标为 demo。不得把基于特定词语的 mock 响应当作真实 TRPG 规则与开放叙事能力。

### 9 Codex 的一次迭代应交付什么

一次工作块应有四项相互关联的结果：实现文件、覆盖该变更实际风险的测试、可重复执行命令、简短证据。协议修改需要 Schema 与正反 fixture；交互修改需要输入到命令的 trace；资产修改需要 recipe 或来源、lint、预览；性能修改需要同一场景下前后数据。

先根据变更影响运行足以覆盖当前风险的快速集合，结果充分后停止扩测；在 06、09 定义的里程碑和发布阶段再运行相关完整门禁。机器状态统一为 `passed`、`failed`、`blocked`、`skipped`、`not_run`，不把能力缺失或没有运行过的项目写成通过。

将阶段结果写入 `docs/progress.md`：当前里程碑、已通过任务 ID、执行命令、产物路径、剩余问题和下一步。遇到没有网络、GPU、真实后端或目标平台时，先完成不依赖它的工作，并留下可复现的阻断信息。不要凭空改掉验收范围，也不要在只完成骨架时宣称首个产品版本完成。


### 10 测试命令的执行合同

`test plan --changed-files` 读取一个 UTF-8 文件，每行一个仓库相对路径，已删除的文件也列出旧路径，重命名同时列出旧/新路径。路径来源可以是 git diff；命令不替用户提交代码。影响映射覆盖生产源码、shader、内容、schema、依赖锁、构建脚本和测试本身；未知目录、重命名不能自动落到“无测试”。规划输出列出为什么选中、为什么排除、最小能力、预计耗时来源以及发布仍需补充的矩阵。

`agf test` 从测试项目根目录执行，当前工作目录就是明确的测试根；`test run` 的 suite 路径相对这个根解析，绝对 suite 路径不改变根且必须规范化到根内。suite 内引用路径遵守第 10 章定义，不自动扫描父目录。运行目录必须是新目录或显式继续同一次 run；不同运行不能覆盖成同一个“通过记录”。每个 case 独立初始化可见状态、资源引用与时钟，按执行范围可复用 Device 但不得共享未清理 selection、命令账本和隐式随机状态。失败优先落盘证据，随后有序清理。退出码与本章第 3 节保持一致。

`--json` 的工具包裹对象保持 `agf-tool/0.1`。完整 `agf-test/0.1` run report 作为 artifact，包裹中 `ok=true` 只在所有必需 case 真正通过、没有必需能力缺失时成立。出现实际断言失败用退出码 7；只有 GPU/window 缺失阻止运行用 5；参数/schema 用 2；需要文件/能力依赖缺失用 3。报告保留每项原因，不能仅靠最终退出码区分所有失败。

`test replay` 校验 suite、消息、资源、shader、配置、工具链和 adapter 记录。语义重放可以在不同 GPU 上运行；图像重放应按相同设备类别基线或按规定容差比较。外部真实服务未被录制、OS 输入法、driver crash 等不能承诺完整重放。原输入与脱敏版本分别标记，删减必要字段导致行为变更时不能宣称相同复现。

`baseline propose` 只生成候选，包括改变的 case、旧/新图与 mask、图像指标、语义与 GPU 校验结果、内容/实现/hash、差异原因和审批状态。`baseline accept` 的 review record 必须引用这个 proposal hash、审查人或独立审查任务、判断理由和接受范围；不能把“我重新生成的图像与自己相同”作为接受理由。细则与初次建立基线见 09、10。该约束是实现产品的质量门禁，不要求用户为每次正常运行或内容编辑另行批准。

### 11 失败分类与修复入口

| 现象 | 先查的证据 | 建议归属 |
|---|---|---|
| 权威 state 不对 | snapshot/patch、seq/revision、原子拒绝报告 | protocol/core 或 backend adapter |
| state 正确而模型位置错 | MapPose、pivot、source bbox、CPU model matrix、相机 | core/assets |
| CPU draw list 正确而图像缺失 | resource generation、pipeline validation、draw统计、attachments | render |
| 场景画面对而点击目标错 | UI capture、ray、pick候选顺序、object映射 | client input/core picking |
| 仅部分平台图像异常 | backend/driver、feature/limit、shader ABI、色彩路径 | render/platform |
| 仅截图错、窗口对 | final_sdr stamp、copy extent、row padding、map完成时刻 | capture |
| 仅随机失败 | 固定seed/tick、晚到任务generation、网络调度、共享测试残留 | concurrency/test isolation |

失败包的最小化过程先保留失败类别与关键断言，再减少对象、消息、资产和输入。必须维护协议顺序前置条件，不能删掉 snapshot 或 sync_complete 后把一种新错误当作原错误。原始 bundle 始终保留；最小化失败不影响原失败报告。Agent 应以证据缩小修改范围，而非同时改 renderer、协议和测试阈值。


### 12 可复现 capture 的参数补充

`agf capture` 可接受 `--tick N --seed N --render-profile reference_v1|standard_v1 --execution-path reference|optimized`。省略时固定 tick=0、seed=0、reference_v1、reference；它是开发可复现截图的默认值。`agf run` 的默认玩家画质为 standard_v1、optimized；不支持时报告能力并允许显式选择 reference_v1，不静默换档。两条路径在报告中保留实际设置。

离线 capture 输入一个有效的 view.snapshot envelope，只读取它的可见 View；不连接后端、不允许提交行动，也不假冒已经获得 online Ready。render readiness 与 session Ready 分开。若要测试真实同步/输入，使用 test runner 或 run 连接正式适配器。capture 在固定 tick 编码帧，等待上传/管线/提交完成再写文件，预热不改变固定动画时间。

GPU capture 证据另含 device_epoch、target_generation 和对应 submission 标识；相同 tick 仍可能有不同 frame_id，不能用 tick 单独关联截图。`agf run` 和 `agf asset preview` 也接受 `--render-profile` 与 `--execution-path`；preview 作为开发预览默认 reference_v1/reference，并报告明确配置。

## 06 实施与验收

> 产品设计 v0.2；wire `agf/0.1`、content `agf-content/0.1` 保持兼容；测试合同 `agf-test/0.1`。本文命令与引擎测试均是实现阶段任务。本次文档包的合同验证与尚未开发的运行时测试必须分开报告。

### 1 实施原则与阅读顺序

目标是自主实现 Rust + wgpu 表现层，并把可观察、可重放、可定位的测试能力和运行时同步建设。每个里程碑交付能运行的增量和具体证据。工期以实际任务与环境反馈确定，不依据“AI 能一次写很多代码”推断所有测试已经变快。

阅读顺序：01 产品边界 → 02 架构/所有权 → 03 协议 → 04 资产与空间 → 08 自研渲染 → 05 工具 → 09 测试体系 → 10 测试合同 → 本章任务 → 07 决策与来源。`CODEX_START.md` 是执行入口，Schema、章节、示例和代码之间不得静默出现两套合同。

固定生产 crate 为 `agf-protocol`、`agf-core`、`agf-assets`、`agf-render`、`agf-client`、`agf-cli`。`agf-render` 拥有 GPU；`agf-client` 负责 winit/egui/网络接线；协议与核心不依赖 GPU。`agf-testkit` 作为开发测试 crate，通过 `test-tools` feature 接入开发 CLI，核心不反向依赖测试工具。

首版正式传输为 HTTP POST + SSE，Agent 接口为 CLI + stdio JSON。2D、3D、原生玩家窗口、自由文本意图、公共资产子集与基础配方均是完成条件。没有图形编辑器不等于没有玩家 UI；没有 Bevy 不等于必须自建窗口系统、跨平台 GPU API、字体库或完整物理引擎。

#### 1.1 v0.1 里程碑迁移

旧版 M0–M5 的编号由本版 M0–M6 取代；不要混用旧里程碑退出条件。CT-01..CT-19、AT-01..AT-10、IN-01..IN-06 保留含义并在必要处澄清。新 T/G/F 编号分别由 09 统一定义测试设施、GPU 正确性和故障断言。产品需求按当前 01 的完整 PR 清单映射，不硬编码旧版数量。

#### 1.2 状态与证据

任务状态为 `not_started`、`in_progress`、`blocked`、`implemented_unverified`、`verified`。代码已写完而所需设备不可用时只能是 `implemented_unverified` 或带具体阻塞的状态；不得写 `verified`。

每项完成记录包含 task_id、提交/工作版本、环境、实际执行命令、断言 ID、报告/日志/截图/trace 路径、限制和待测项。GPU 任务还包含设备/API/驱动、画质/执行路径、shader 与内容标识；真实后端任务包含目标仓库提交与适配映射。自动测试结果字段以 10 为准。

### 2 基础构建与依赖冻结

完整候选版至少可以执行：

```bash
cargo fmt --all -- --check
cargo check --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

上述命令不能代表所有 GPU、窗口、性能或人工资格项已经执行。CPU 路径至少分别运行 `agf-protocol`、`agf-core`、`agf-assets` 的测试；具体 feature 和测试命令在实施时锁入仓库文档，防止默认 feature 暗中要求窗口/GPU。

M0 检查候选依赖的真实兼容性、MSRV、feature、平台后端和许可证，提交锁文件与工具链约定。wgpu/egui-wgpu/egui-winit/winit 应作为一组验证；不能各自选择“最新”后假定 Device、纹理或窗口类型自动兼容。依赖树不得包含 Bevy 或其他完整游戏引擎来实现必需渲染功能。

开发环境可以使用 Python 合同工具和独立 Python mock 后端。玩家客户端的运行不依赖 Python、Blender、在线 AI 服务或 Rust 工具链。测试工具依赖与发行依赖分别记录。

### 3 M0：工程、合同与测试骨架

**目标：** 让后续每次实现都有可验证入口，并尽早发现依赖/设备能力问题。此时不开发复杂场景、编辑器或优化框架。

| 任务 | 内容 | 必需证据 |
|---|---|---|
| M0-01 | 建立六 crate 和开发测试 crate，锁定工具链/依赖 | 依赖图、编译记录；core 无 GPU/窗口反向依赖 |
| M0-02 | 落地 wire/content/test Schema、DTO、正反例 | T-01；已有包的正反例仍保持意义，不删除难实现边界 |
| M0-03 | 实现 Clock/seed/只读 inspect 与最小 case runner | T-02；纯 CPU case 可按确定 tick 运行 |
| M0-04 | 能力探测：CPU、GPU、窗口、可选外部工具分开 | 缺 GPU 的用例明确 blocked；基础 CPU 检查仍可运行 |
| M0-05 | 小型 wgpu+winit+egui 依赖 probe | 同 Device/Queue 能画色块、提交 UI 并得到 GPU 完成证据；未有设备如实记录 |
| M0-06 | 实现结构化结果、屏障超时和故意失败探针 | T-03 基础、T-04；报告能区分 assertion failure 与环境缺失 |
| M0-07 | 建立无 GPU CI、fixture catalog 和实现状态 | T-08 基础；计划场景不能被汇总为已执行 |

**退出条件：** 核心可构建、合同坏例有效、测试运行器会正确失败和报告缺能力；图形依赖至少完成实际编译。图形 probe 尚未实测时可继续 M1 的独立工作，但 M0-05 仍保持未验证，M2 完成前必须补齐实测。

### 4 M1：协议、权威状态与 CPU 参考

**目标：** 不打开窗口就能验证后端数据、重连、幂等、自由文本和空间逻辑。

| 任务 | 内容 | 必需证据 |
|---|---|---|
| M1-01 | 正式 DTO、会话状态机、SSE parser | CT-01/02、F-01/12；字节切分与计数器 lexical 边界 |
| M1-02 | 快照、原子 patch、seq/revision、选择失效 | CT-03/04/05/08/17；有限独立参考模型与坏例 |
| M1-03 | command_id 幂等、回执、终态查询、unknown | CT-06/14、F-03/04；不把 HTTP 200 当游戏成功 |
| M1-04 | replay、live sync_complete、一次性表现依赖 | CT-07；重播旧 sync_complete 不提前 Ready |
| M1-05 | 有界队列、消息限制、取消与重同步 | CT-09、F-02/05；真实受控流压力记录 |
| M1-06 | 独立 Python mock HTTP/SSE 后端 | 真实 socket 连通、可控成功/拒绝/断线；无客户端硬编码规则 |
| M1-07 | 自由文本与上下文、披露边界 | CT-13/15/16；秘密对象只存在于后端全量状态 |
| M1-08 | 坐标/相机/拾取解析参考与内容解析 | 非零 origin、非一 cell_size、已知轴向样例；不只做往返测试 |
| M1-09 | 语义 trace replay 与失败 bundle | T-06 CPU 部分；同输入产生相同状态/命令/副作用集合 |

**退出条件：** 无 GPU 可运行协议、状态与资产结构检查；独立服务至少一次实际中断恢复；语义 oracle 独立于生产 reducer。mock 只演示协议和受控业务结果，不声称具备真实 TRPG 推理。

### 5 M2：自研 GPU 参考路径与捕获闭环

**目标：** 从第一批 renderer 实现开始就能看见错误、捕获同帧状态并定位到 pass/资源。

| 任务 | 内容 | 必需证据 |
|---|---|---|
| M2-01 | Device/Queue/目标、资源代数、验证错误处理 | G-01/11、必要 F-10；真实 GPU 提交记录 |
| M2-02 | 固定相机、基础 sprite/mesh、不透明绘制 | G-02/03/05 基础；解析色块/已知几何 oracle |
| M2-03 | 明确 pass 顺序、色彩、深度与 alpha | G-03/04/06；场景与 UI 不混淆颜色合同 |
| M2-04 | final_sdr 离屏捕获与 GPU 完成屏障 | G-09/16、T-03；257 像素宽截图，状态/图像同帧 |
| M2-05 | shader/layout/资源热替换错误定位 | G-12、F-09；非法新版本保留上一有效版本 |
| M2-06 | 参考/优化执行路径最小差分 | G-10；同 render_profile 比较，保留独立 shader oracle |
| M2-07 | 图像断言、ROI、diff 与基线提案 | T-04/07；故意错色能被捕捉，不能自动接受新图 |

**退出条件：** 一个小型 2D 场景和一个小型 3D 场景在真实 GPU 生成可解释的输出；截图不依赖窗口截图软件或假图片；失败时有明确诊断与复现数据。此阶段简单场景只证明渲染基础，不替代 M3/M4 玩家闭环。

### 6 M3：2D 原生玩家闭环

| 任务 | 内容 | 必需证据 |
|---|---|---|
| M3-01 | winit 主循环、窗口/DPI/resize、egui 中文 UI | G-13、CT-11/12；真实窗口、字体与焦点记录 |
| M3-02 | tilemap/sprite/atlas/相机/层序 | G-05、相应 AT-01；相机与拾取同一空间合同 |
| M3-03 | hover、单选、Shift 多选、点地面 | CT-19；多个视觉节点归一到一个 object_id |
| M3-04 | 正式后端命令、等待/拒绝/成功、日志/检查/背包 | CT-01/10/14/15；只由权威 patch 改变世界状态 |
| M3-05 | 原样自由文本与动作参数表单 | CT-13；文本聚焦不触发地图快捷键 |
| M3-06 | 规范化输入场景、同帧 capture、取消恢复 | T-03、F-11；报告标明输入层级 |
| M3-07 | 真实桌面中文 IME 和基础可读性检查 | T-10 对当前平台；不把注入字符串当成 IME 实测 |
| M3-08 | 既有 sound 事件与基础可静音音效模块 | 02第12节：内存sink验证去重/时长/限额；有设备时单列实际输出验收 |

**退出条件：** 在真正原生窗口按门场景完成成功、拒绝、自由文本、断线恢复；固定操作可重放。没有 GPU 或桌面资格的环境可完成相关 CPU 工作，但不能宣布此阶段已验证。

### 7 M4：3D、公共资产与同语义表现

| 任务 | 内容 | 必需证据 |
|---|---|---|
| M4-01 | glTF/GLB 明确支持子集、mesh/material/camera | AT-01/02，G-02/06/07；不支持特性明确报错或声明降级 |
| M4-02 | 基础灯光/阴影、蒙皮、clip 与状态表现 | G-07/08；微型骨骼和关键帧，不靠复杂人物判断 |
| M4-03 | 3D 鼠标射线/代理、选择/fog/overlay | G-15、CT-10/19；隐藏对象不被拾取和描边泄露 |
| M4-04 | 用同一后端和行动脚本跑 3D 门场景 | CT-10/18；与 2D 命令、目标、状态和叙事语义相同 |
| M4-05 | profile/场景重载、异步资源生命周期 | G-11/12、AT-05、F-06/07/08 |
| M4-06 | 公共资产兼容性样例及来源记录 | 能 cook、运行、捕获；许可和来源齐全，非只解析成功 |
| M4-07 | reference_v1/standard_v1 与目标能力 | G-10、两轴证据；不足能力不能静默替换画质 |

**退出条件：** 2D 与 3D 都能实际游玩同一语义流程；基础 GLB 导入与既定动画子集有可重复证据；公开素材和程序化资产均按实际支持范围运行。只画默认立方体不构成 3D 游戏表现层完成。

### 8 M5：Agent 内容工作流、回归选择与后端接入

| 任务 | 内容 | 必需证据 |
|---|---|---|
| M5-01 | init/import/check/cook/lint/preview/capture/inspect/pack | AT-01..AT-10 对应内容；CLI/stdio 共用服务 |
| M5-02 | token/house 配方、hash、依赖缓存与事务热加载 | AT-03/04/05/06；没有 AI API/Blender 也可完成基础制作 |
| M5-03 | test plan/run/replay/baseline 工具 | T-05/06/07/08/09；未知变更保守扩大，失败不洗绿 |
| M5-04 | Agent 从空项目制作可交互物件 | 不改 Rust 核心，生成/导入/绑定/检查/运行/捕获完整可复现 |
| M5-05 | 真实 TRPG 接口盘点与适配 | IN-01..IN-06；有仓库上下文才实施，不臆造 DTO |
| M5-06 | 同一二进制连接另一语言示例后端 | 协议与内容不依赖 Rust 内部类型；后端差异只在适配 |
| M5-07 | 故障和性能最小回归路由 | F-01..F-12 相关项、风险选择记录；非每次全量重测 |

**退出条件：** Agent 可通过文档和工具独立完成完整内容迭代，并能基于失败证据继续修复。通用层完成可与真实 TRPG 接入状态分开报告：缺真实仓库不阻止工具研发，但“用户 TRPG 已接入”必须有 IN 证据。

### 9 M6：平台资格、性能与发行

| 任务 | 内容 | 必需证据 |
|---|---|---|
| M6-01 | Windows/DX12、macOS/Metal、Linux/Vulkan 构建与运行 | 每个平台分开记录构建、离屏、窗口、输入结果 |
| M6-02 | 完整相关 CT/AT/T/G/F 与坏例 | 必需项不含隐式 skipped/blocked；各类实际执行清楚 |
| M6-03 | 固定负载性能、30 分钟稳定性、冷启动 | 本章第 12 节的方法、原始样本和环境；不填推测值 |
| M6-04 | 离线玩家发行和开发工具发行 | 运行依赖清楚；字体/内容/许可完整；无在线资源隐患 |
| M6-05 | 真机 IME、DPI、窗口行为、可读性审阅 | T-10；自动结果与人工结果分别记录 |
| M6-06 | 新环境复现、文档/命令/Schema 一致 | 另一开发会话可按入口构建、运行、复现失败 |
| M6-07 | 发布报告、剩余限制、实验功能清单 | 支持范围与证据对应；实验能力不混入稳定承诺 |

**退出条件：** 声明支持范围内的必需任务均有证据。仍缺平台/真实后端/人工验收时可以交付明确标识的候选版，不能称全面验证。首版完成不要求所有未来研发方向实现。

### 10 协议和交互验收 CT

| ID | 输入与操作 | 必须断言 |
|---|---|---|
| CT-01 | 合法握手、完整快照、新 live sync_complete | Ready 条件齐全；对象集合和权威视图一致，旧 replayed 完成标记不提前解冻 |
| CT-02 | 不支持的协议或必需能力 | 明确拒绝，不按猜测字段继续 |
| CT-03 | 合法增量事务 | 只有完整前态/后态；引用有效，revision 正确 |
| CT-04 | 事务中一项非法引用 | 整批不提交；按协议恢复，不能部分成功 |
| CT-05 | seq 缺口或错误基线 | 重同步，无混合版本状态 |
| CT-06 | 重复请求与结果 | 幂等保持一项逻辑行动结果；不伪称跨崩溃 exactly once |
| CT-07 | SSE 中断补发已处理事件 | 状态恢复；副作用不重复；旧 replay 完成标记只推进流 |
| CT-08 | 断线时删除已选对象 | 恢复后对象、选择与相关面板一致清理 |
| CT-09 | 队列/消息限制 | 有限内存、明确诊断/恢复，不静默丢增量 |
| CT-10 | 2D/3D 分别点击同一门 | 目标为同一 object_id，不泄露 GPU/renderer 句柄 |
| CT-11 | 点击覆盖地图的 UI | UI 行为恰好一次，地图行为为零 |
| CT-12 | 文本框输入快捷键字符 | 原文进入文本，不触发相机/动作；真实 IME 另测 |
| CT-13 | 提交菜单外自由文本 | 原文和上下文完整到达后端，不关键词分类或强制改菜单 |
| CT-14 | 后端拒绝开门 | 权威状态不变，等待清除，拒绝可见 |
| CT-15 | 仅叙事说门开了 | 叙事显示，世界状态不自行变化 |
| CT-16 | 后端全量世界含秘密对象，视图不含 | 客户端状态、inspect、日志均不泄露它 |
| CT-17 | 无 GPU 重放同 trace | 相同语义、结果与版本；不能要求/伪造图像 |
| CT-18 | 2D/3D 配置分别加载 | 行动和对象语义一致；局部视觉状态各自正确 |
| CT-19 | 普通单击后 Shift 单击第二个和原对象 | 替换/切换集合符合合同；多个视觉节点不重复 object_id |

CT-07/08/09 至少有正式连接/压力路径证据，不能全部用直接调用 reducer 替代；纯模型检查是补充。

### 11 资产和 Agent 验收 AT

| ID | 输入与操作 | 必须断言 |
|---|---|---|
| AT-01 | 导入支持的 2D 资源和 GLB | 尺寸/朝向/来源/引用正确，实际渲染成功 |
| AT-02 | 损坏或不支持的内容 | 稳定错误码、路径、原因；不静默显示空白 |
| AT-03 | 相同配方与构建环境重复执行 | 内容结果可复现，允许不稳定元数据的范围明确 |
| AT-04 | 只改源资产或导入设置 | 正确依赖失效；不相关缓存不全量清空 |
| AT-05 | 热加载出现无效引用 | 旧有效代数保持，诊断精确，修复后原子提交 |
| AT-06 | 无 AI/Blender 基础制作 | token/house 核心路径成立，可选外部能力明确 |
| AT-07 | CLI 与 stdio 同操作 | 同服务语义、错误和退出分类；stdout 机器数据不混日志 |
| AT-08 | 固定场景 capture | 资源/pipeline 就绪、GPU 完成、图像与状态同帧；缺 GPU 明确 blocked |
| AT-09 | 本地构建项目重启运行 | 不依赖在线字体/素材/AI；缓存不是权威游戏存档 |
| AT-10 | 从空项目执行 Agent 内容流程 | 无隐藏手工操作，文档和工具足以复现 |

### 12 性能预算与测量方法

本节是本版固定负载与性能预算的唯一权威定义。它们是待实施的目标，不是已测结果。其他章节引用本节，不另设冲突门槛。M1 Max 与 RTX 5080 均待真机测量。

#### 12.1 固定负载

| 基准 | 负载与固定项 |
|---|---|
| `bench_2d_small` | 100×100 地图单元、1,000 个可见精灵、一个操作面板与滚动日志；纹理/图集/相机固定 |
| `bench_3d_small` | 200 个静态低多边形物件和 20 个角色标记；最多 250,000 三角形、64 材质、一盏方向光；阴影/材质/相机固定 |
| `bench_sync` | 1,000 个 view 对象，每秒 20 个批量增量，每批改 100 个对象；使用正式协议 |
| `bench_session` | 演示场景持续 30 分钟，循环选择、地点切换、状态刷新和有界日志滚动；循环脚本固定 |

地图单元不要求各自占一个对象。可以批次、分块和实例化，但不能减少应可见/可交互内容以满足预算。两个图形负载默认采用 1080p、`standard_v1`，具体渲染设置写入 fixture；只支持 reference_v1 的设备应另报结果和能力差异，不冒充标准负载。

#### 12.2 初始预算

| 指标 | 目标 | 范围 |
|---|---|---|
| 热身后的呈现帧间隔 | p95 ≤ 16.7 ms、p99 ≤ 33.3 ms | 1080p 固定负载；CPU 提交/等待/GPU 工作分别报告，不能简单相加当呈现时间 |
| hover/selection 到可见反馈 | p95 ≤ 50 ms | 只计本地处理与绘制，不含后端/LLM 时间 |
| 提交到本地 pending 提示 | ≤ 100 ms | 后端慢仍应及时显示等待并保持交互 |
| 单批同步 CPU 应用 | p95 ≤ 2 ms | 含验证和视图更新；不含网络传输/GPU 工作 |
| 长时稳定性 | 无持续无界增长 | 区分缓存上界、暂态峰值、稳定驻留与泄漏；RAM 必测，GPU 数据有能力再报 |

呈现帧间隔和输入到显示时间如只能获得应用级近似，报告测点和限制；不得把 CPU submit 结束当成显示器已经显示。GPU timestamp 不可用时标记 unavailable，保留 CPU/呈现测量，不填 0。

#### 12.3 方法与公平比较

使用 release 构建；预热 10 秒，稳定负载至少采样 60 秒；保留全部原始样本并统计 p50/p95/p99。冷启动、首次 shader 编译、首次 cook/上传单独测量。记录提交、工具链、依赖锁、OS/GPU/API/驱动、物理分辨率与缩放、vsync、render_profile、execution_path、seed、设备温度/电源条件（可获得时）、样本数量和测试时间。

同一 GPU 的性能任务串行运行，避免其他 GPU 作业竞争。对优化的前后比较尽量交错执行多轮相同负载，报告波动；差异未超过噪声时不宣称加速。算法比较保持同画质和相同显示结果。若预算失败，先报告瓶颈、样本和负载，再讨论优化或明确修订目标；不删慢样本、降画质或缩负载洗过关。

长时测试至少记录每个完整循环后的对象数、CPU/GPU 资源计数、缓存项数、RAM 与可用 GPU 内存指标，观察是否收敛。若驱动延迟回收内存，使用资源代数与活动引用佐证，不只看单次系统内存读数。故障注入的资源配额测试与正常性能测试分开。

| 环境 | 构建 | 离屏/窗口 | 输入/人工 | 性能 |
|---|---|---|---|---|
| macOS Apple Silicon / Metal / M1 Max | 待验证 | 待验证 | 待验证 | 待实测 |
| Windows x86_64 / DX12 / RTX 5080 | 待验证 | 待验证 | 待验证 | 待实测 |
| Linux x86_64 / Vulkan / 具名 GPU | 待验证 | 待验证 | 待验证 | 待实测 |

### 13 真实 TRPG 接入 IN

| ID | 工作 | 完成证据 |
|---|---|---|
| IN-01 | 读取实际仓库与目标版本 | 提交、构建方法、规则入口、流式接口与项目约束 |
| IN-02 | 盘点真实 DTO/事件 | 地点、对象、可见性、行动、结果、叙事的真实字段来源 |
| IN-03 | 映射与缺值规则 | 每个 AGF 字段的来源/转换/权限/缺值；不造虚假数据 |
| IN-04 | 实现适配器 | 玩家命令调用真实规则入口；规则不搬进表现层 |
| IN-05 | 真实场景端到端 | 自由文本、点击、叙事、状态和拒绝由真实后端驱动 |
| IN-06 | 记录能力缺口 | 最小接口需求与剩余限制；不靠关键词硬补规则 |

可以提前研究真实接入，但不得以未知 DTO 为前提编造实现。GPU 社会模拟另立实验：先测兴趣区域、聚合粒度、频率和缓冲所有权；`bench_sync` 成功不代表百万实体全量传输已经可用。

### 14 Codex 每个任务的工作闭环

1. 读取相关合同和待完成任务，列出会改变的可观察行为与验收 ID。
2. 确定独立期望与最小失败例；新增行为需要相应断言，普通文案或低影响改动不机械增加镜像测试。
3. 实现最小可运行增量；保留正式路径，不用 mock 成功值替代功能。
4. 先跑相关的最快失败定位检查，再跑风险相关回归；足够验证后停止无关扩测。
5. 若失败，保存原证据、缩小原因并修责任层；测试合同确需改变时说明理由，不能静默放宽阈值。
6. 更新完成状态、实际证据和待测平台。接口/Schema/命令变化同步更新文档与 fixture。

在已授权范围内自主推进依赖解析、常规内部选择、修复和测试，无需为每一个小决定向用户确认。对缺机器、缺真实仓库或无法重现的阻塞，明确已完成部分与最小所需条件，并继续独立可做的任务。

最终交付要让另一个开发者或 Codex 会话仅靠仓库入口，就能构建、运行、增加内容、执行适量回归、复现失败，并清楚知道哪些能力真实验证过。

## 07 决策与来源

### 1 本版的关键决策

本设计响应用户的明确选择：自行研发 Rust 游戏表现层，保留渲染架构控制，把验证与失败定位作为缩短开发反馈周期的核心工作。v0.1 文档中的完整引擎方案已被本版替代。保持已有协议与内容合同，是为了让内部研发不迫使后端随之迁移。

| ID | 决策 | 成本与收益 | 复核条件 |
|---|---|---|---|
| ADR-001-v2 | Rust + wgpu + WGSL 自研 renderer | 控制场景、pass、材质、调度与诊断；自行承担图形正确性和平台验证 | 只有测得 GPU API 缺失或关键限制时再讨论更底层 API |
| ADR-002-v2 | 六生产 crate，核心无 GPU，新增 agf-render | CPU 与 GPU 失败可隔离；有明确数据到绘制边界 | 实际出现复用方或瓶颈后才增加 crate/并行线程 |
| ADR-003 | 后端拥有规则、权限、可见事实 | 新后端要写适配器；客户端保持通用 | 产品根边界，保持不变 |
| ADR-004-v2 | winit 原生窗口，egui 原生玩家 UI | 复用输入/布局基础，自己维护焦点与游戏呈现 | UI 基础库限制真实需求时，可替换而不改变 UiState |
| ADR-005 | HTTP POST 命令 + SSE 更新 | 容易实现跨语言与重连；高频大规模数据另评估 | 兴趣过滤和合批后仍有实测吞吐问题 |
| ADR-006 | 2D/3D 共享对象身份和输入语义 | 要维护两份表现绑定；可分别启动或重载 | 无缝转换有实际需求及专门测试后扩展 |
| ADR-007 | 有类型的 UI/动作字段和测试步骤 | 易校验、可预测；首版没有任意可执行 DSL | 多个真实项目反复出现相同表达能力缺口 |
| ADR-008 | 明确 glTF/PNG/Tiled 支持子集 | 导入结果可验证；unsupported feature 必须显式失败 | 具体素材需要扩展且已有对应资产 fixture |
| ADR-009 | CLI/stdio JSON 是 Agent 正式入口 | 简单可重放；可随后包装 MCP | 正式命令与错误已稳定，且远程编排有需求 |
| ADR-010 | AI 资产生成在制作阶段，运行时可离线 | 不把模型服务变成玩家运行依赖；保存实际产物 | 用户明确要求游戏内生成并另定预算与依赖 |
| ADR-011-v2 | 测试先建立 CPU oracle、GPU 离屏、窗口三条路径 | 快速失败与真机证据分离；需要维护小型参考和环境记录 | 保持，不合并为一个笼统“测试通过” |
| ADR-012 | 性能先设预算再实测 | 不作“自研更快”或机器无关性能保证 | 根据固定负载证据修订 |
| ADR-013 | 用影响图选择日常测试，用里程碑/发布门禁补覆盖 | 降低重复执行成本；未知变更要扩大集合 | 漏测、flaky、选择开销有测量后更新映射 |
| ADR-014 | 基线画质与算法参考/优化分成两个轴 | 正确比较优化收益，允许单独研发视觉效果 | 新 feature 需要不同画面时提交明确基线迁移 |
| ADR-015 | 失败 bundle 与最小化是正式工具能力 | 降低人工重新搭场景成本；保留哈希与重现范围 | 先做确定性 case，设备崩溃另走平台诊断 |
| ADR-016 | 当前文档包只声称已执行的合同检查 | 避免示例、Schema 或截图占位冒充真实引擎验证 | 实现阶段逐步补齐运行证据 |
| ADR-017 | 导入 CC0 扫描数据资产（hash 锁定），而非只用代码生成纹理 | 来源 Poly Haven、ambientCG（CC0-1.0）；13 套共 43 MB，SHA-256 加载时校验；程序化预设保留为回退（`AGF_PBR_LIBRARY=off`）；不新增 crate。理由：程序化纹理在近景质量评分中是主要短板，扫描数据质量高、许可无附加义务、体积可控且可复现 | 许可或来源变化、体积/下载预算不再可接受，或程序化质量追平 |
| ADR-018 | 写实核心采用“前向 + 薄预通道”，不改为延迟或 visibility buffer | 在现有前向 + 4×MSAA 主通道之前加一个单采样的深度 + 视空间法线预通道（不透明与 alpha 测试物体、地形；草用简化几何），供半分辨率 GTAO、屏幕空间接触阴影、SSR 和 TAA 的运动/深度输入使用；主通道继续前向着色并在片元里读取 AO 结果。理由：前向路径已承载 MSAA、植被 alpha-to-coverage、半透明与水面，改延迟需重写全部材质路径并放弃 MSAA/A2C；预通道成本约为一次仅深度+法线的几何绘制（树卡占大头，可用 LOD1 代替），能解锁全部屏幕空间技术。天空 IBL 用解析天空每次时段变化时烘焙到小立方图（预滤波镜面 mip + SH9 漫反射），与渲染路径无关 | 预通道 + 主通道几何成本超过帧预算，或需要大量动态光源（再评估 clustered/deferred） |
| ADR-019 | 时间重建/超分是一个接口、可插拔后端（WGSL 参考 [R-5a]、MetalFX [R-5b]、DLSS [R-5c，推迟]）；启用时间阶段时**保留 4× MSAA**（植被继续 alpha-to-coverage），1×+哈希 alpha 只作可选低成本路径 | 同一输入（Halton 抖动、预通道深度相机重投影、渲染比例与 mip 偏置、超分前/后后处理拆分），不可用后端自动回退 WGSL 并记录；所有像素测试与基线走 WGSL。MSAA 两案实测（2560×1440、release、M1 Max，GPU 与用户窗口及其他进程共用，最好帧）：质量按与 2× 超采样参考（5120×2880 4×MSAA 盒式缩小）的亮度 SSIM，英雄镜头 alley/castle/lakeside——4× 无时间 0.974/0.925/0.888，4×+TAA 100 % 0.973/0.932/0.917，4×+TAAU 67 % 0.958/0.890/0.870，1×+哈希 TAA 100 % 0.937/0.811/0.818，1×+哈希 TAAU 67 % 0.925/0.789/0.779（1× 的平均 ΔE 6–8 vs 4× 的 1.6–3.9：1× 路径下树叶卡片出现整片深蓝底色，无时间阶段的 1× 渲染同样出现，是既有的 1× 植被缺陷，不是哈希 alpha 引起）。帧时 hero_alley/hero_lakeside：4× 无时间 21.8/28.8 ms，4×+TAA 100 % 21.4/33.5，4×+TAAU 67 % 13.3/21.6，1×+哈希 TAAU 67 % 11.6/19.5，1× 无时间 20.6/32.9——去掉 MSAA 在 67 % 只省约 2 ms，质量明显变差；67 % 比原生 TAA 省 35–38 %。逐物体运动向量未做（风动/动画物体靠邻域裁剪），见 08 §8.3c | 1× 植被缺陷修复后重测 1×+哈希案；或 MSAA 解析成为帧时主要成本；或 MetalFX 后端要求单采样输入 |
| ADR-021 | 间接光用**相机居中的辐照度探针级联**（每级 4 张 RGBA16F 三维纹理：天空可见度 L1 + 非天空辐射 L1，硬件三线性，在 GTAO 通道里半分辨率查表），烘焙走“光栅化体素场景 + 计算着色器逐探针追踪”，不用硬件光追；默认关闭（docs/08 §8.3h）。P-3 第一版（固定体、逐像素 8 探针 + Chebyshev 矩）由 P-3b 替换 | 原定的“每探针 6 面立方图”按 rivervale 实测规模要数百万次绘制调用（约 1.5 万探针 × 6 面，体素盒内 5561 个形状），改为每级沿三轴各画一次场景、追踪全在 GPU。P-3 第一版查表在共用 GPU 下 5–9 ms，结构上不对：P-3b 改为三维纹理硬件三线性 + 半分辨率、单一大网格改为环形滚动的级联（新露出的格子优先追踪，每帧 256 个探针）、天空项拆出（只存可见度，由当前天空重新照亮，天气不触发重烘；阳光转动超过 2° 才重扫反弹）、命中点加入自发光体素与点光源（体素阴影射线）。防漏光：不加可见度项，在几何体内的探针不移位，用偏暗的有效邻居填补，薄墙漏光测试 0.27 %（阈值 2 %）。代价：薄墙亮侧 1 格内略暗；合并后的英雄镜头开启后没有变好（小巷与湖边变暗、无暖色反弹），默认关闭；成本（协调方时段，CPU 负载 200–537，上限）：查表的开/关差在噪声之内（−3.7…+4.6 ms），摊销重扫每帧 256 个探针为 +6–8 ms，默认因此改为每帧 32 个（约 1 ms） | 亮窗数据（P-7b）进入后复评；GPU 空闲时测得查表 > 0.5 ms 或摊销 > 1 ms；薄墙之外出现可见漏光时加低分辨率可见度项 |
| ADR-022 | 建筑由引擎从程序化套件（`rge-kit/0.1`）装配，不导入整栋网格，也不生成整栋网格 | 套件数据只描述截面、轮廓、规则和 PBR 材质引用；墙框、开洞、石层、茅草、瓦都由生成器按 `buildings[].form` 与 `style` 装配，逐实例种子变化，同一机制换套件即换题材（寺院示例不改代码）。所有者 2026-11-24 23:49Z 决定不接外部生成服务、不购买资产；CC0 库里没有整栋中世纪建筑。整栋导入网格无法随数据改尺寸、开洞、层数、屋型，生成网格（Hunyuan 试验）细节不对齐且只有漫反射。代价：轮廓上限受生成器手艺限制（雕花、曲线拱、不规则老化需要逐项实现）；近景三角形较多（城堡 LOD0 约 24 万），靠合并代理 LOD 抵消。UV 按件干净分开、单位米，修边条与镂空卡由数据接入，后续贴图阶段（如 G-TEX 生成材质）可直接替换 | 有许可干净、可参数化的整栋资产来源；或生成器维护成本超过收益 |
| ADR-023 | 引擎不内置第三方资产，也不维护现成来源的推荐清单：引擎提供导入/处理工具、角色与解析顺序、项目锁文件和自制测试夹具；资产归使用它的项目所有 | 所有者 2026-11-25 决定：“公共资产我们用了，但是不内置进引擎，引擎只是给个建议，像树草之类的比较通用的东西可以用现成的”；随后补充：“现成来源最好不用写了，agent自己会查，而且你推荐了可能还会过期”。因此不写来源目录：由 agent 自行查找现成资产并核对许可，引擎的 `agf assets fetch/import <url或路径> --role --licence --source` 负责显式下载（先显示体积）、校验、处理（减面 LOD、impostor 烘焙、风动权重、PBR 打包），写入项目本地资产库或机器缓存（默认不进 git）及项目锁文件（哈希、许可、来源）。解析顺序：项目已装现成资产 → 生成资产 → 程序化生成；缺失时诊断只给通用建议（找现成资产并核对许可／生成／使用程序化），不点名来源。项目策略文件可禁用或重排来源、设许可白名单。引擎构建与测试不隐式联网，测试用自制或程序化夹具。ADR-017 的扫描材质与模型迁出引擎树（docs/research/asset-migration-plan.md），哈希不变、画面不变，不改写 git 历史 | 某类资产成为引擎运行时必需（如 UI 字体，作为引擎依赖保留并记录许可）；或所有者改变分发策略 |
| ADR-024 | 资产包（asset pack）：把我们处理好的资产打成独立分发、可直接加载的包，与引擎分开存放 | 所有者 2026-11-25 05:57Z：“虽然我们引擎和资产分离，但是我们也可以创建类似资产包的东西，别人可以直接加载我们优化过的东西，同时这个也方便展示”。不把资产放回引擎仓库，也不恢复第三方来源清单。格式 `agf-pack/0.1`：版本化目录或归档，内含引擎可直接用的资产（LOD 链、impostor 图集、打包 PBR、套件零件、贴花、图集）与清单（包 id、版本、引擎/Schema 兼容范围、逐资产角色标签、体积、SHA-256、来源 URL 或生成器+提示词、逐资产许可）及自动生成的 LICENSES 汇总（含必需署名）；确定性构建（同输入同哈希）。CLI：`agf pack build <项目或清单> --out <目录|归档>`、`agf pack add <路径|URL>`（装入项目资产库/缓存、校验哈希、下载前显示体积）、`agf pack verify`、`agf pack list`；项目锁文件可写 `pack:<id>@<版本>`。解析顺序：项目资产与已装包 → 生成 → 程序化；包需显式安装，引擎从不隐式安装。再分发闸门：CC0 可入；Tripo 付费输出按当前条款可入，但标为“生成资产，公开前需确认”；混元输出有地区限制，公开包排除（本地/私有包可含）；Codex 生成图带来源可入并标为生成；许可未知一律拒绝。首批三个包：base-surfaces-props（18 套 CC0 扫描材质 + 25 个扫描模型，即 A-MIGRATE 的去向）、vegetation（处理好的扫描树、地被、图集与引擎树木生成器预设）、medieval-village（套件材质、Codex 门窗/饰边/贴花、通过闸门的生成道具与远景房屋）；rivervale 与雪山寺院通过锁文件依赖这些包，作为演示场景，并提供一条命令的演示路径（装包 → 出英雄镜头）。构建出的包暂存在仓库外 `code2-support/rge/packs/`，不进 git、不发布；公开托管需所有者另建仓库 | 托管方式或许可策略变化；引擎运行时必需的内容（UI 字体）仍随引擎 |
| ADR-025 | 体积云是一个数据驱动的球壳云层：CPU 生成的可平铺噪声 + 降分辨率步进 + 自带时间累积 + 按预通道深度的上采样合成，在时间阶段之前写回 HDR；景深与材质表面扩展同样是通用数据开关 | 展示镜头（龙飞越云海）要求相机可在云层之上、之下、之中，山峰必须按深度穿出云海，龙在云前。备选：(a) 解析天空里的 2D 积云（现状，无体积、无视差、不能从上方看）；(b) 体素网格/froxel 体积雾（分辨率随距离急剧下降，几十公里外的云海无法表达）；(c) Schneider 2015 / Hillaire 2020 式云层步进（选定）。选 (c)：密度由 3D Perlin-Worley 基形 + 细节侵蚀 + 2D 天气图（直方图均衡，`coverage` 即面积占比，可测试）给出；光照为短光线步进 + 三八度多次散射近似 + 双瓣 HG + 只在背光侧的 Beer-powder + 天空 SH 环境，最后对云做一次与场景共用的空气透视。成本控制：四分之一像素步进、蓝噪声 + Halton 抖动、自适应步数与提前结束；在步进分辨率上按云平均距离重投影累积（不能复用 ADR-019 的时间阶段：那一级以场景深度重投影，云的视差与场景不同，且云噪声需要比 TAA 更长的累积），之后仍经过 ADR-019 的 TAA。合成按每个步进纹素记录的截断距离（棋盘格交替最近/最远）做深度感知上采样。噪声在 CPU 生成而不是 GPU 计算着色器，换来无需 GPU 的确定性/平铺单测，代价是首次约 0.2 s（release）生成，进程内按种子缓存。可选 2D 云阴影图经光照组乘进 `shadow_at`，所有受光表面共用。景深放在时间阶段之后、色调映射之前（HDR 散景、TAA 不被模糊输入干扰），薄透镜 CoC 由焦距/光圈/对焦距离/画幅计算。材质扩展（薄表面透射、细节法线、镜面遮蔽、带噪声与凹处遮罩的光泽涂层）进模型材质路径，是任何模型可用的数据开关，没有生物专用分支。全部默认关闭，关闭时逐字节不变（GPU 测试）。实测见 docs/research/renders/p4-sky/ | 3 ms（1440p、GPU 空闲）预算在常用镜头下守不住；或需要多层云/卷云/雷暴云砧；或需要云投射体积光柱（再评估 froxel 体积雾与云共用） |
| ADR-026 | 蒙皮生成角色走与静态资产同一条导入路径，但保留原节点图：归一化是包住场景根的新根节点，不重建网格；生物动作是数据驱动的程序化 `PoseDriver`（扇翅、滑翔、倾斜、颈部稳定、尾部弹簧），通过按资产存放的骨架映射（`agf-skeleton-map/0.1`）读取语义角色，代码里不出现 joint 名；人形用 clip 调度加 crossfade，root motion 交给 actor transform；挂点 + 握点作为附件；蒙皮 mesh 写运动矢量供 temporal 使用（docs/08 §8.3i） | 原 `normalize_glb` 把三角形展平后重新组装，skin 和 clip 全部丢失（实测输出 0 个 skin）。在包装节点上做归一化，`joint · IB · mesh⁻¹` 里包装变换相消，骨架必然跟着 mesh 走，不需要改写 inverse bind 或动画曲线，也不会改变 clip 的含义。Tripo 的骨架名称通用、左右不镜像、两翼不对称（3 根和 4 根指链），按名字写死会随下一个资产失效；自动映射只用拓扑和 rest 位置，结果存文件供复审。程序化扇翅不依赖资产自带 clip（wyvern 没有 clip），参数全部是数据，固定 tick 步进保证截图可复现。附件做成普通 shape，阴影、LOD、剔除都不需要特殊处理。代价：附件跟随依赖 CPU 姿态求值（每个 actor 每帧一次）；运动矢量只覆盖有 palette 的 mesh，移动的刚体仍靠邻域裁剪；8K 贴图不做 mip 流式加载，运行时上限 4096，原件保留在 records；auto-mapper 对多头、多尾、多对翅膀只列入 unassigned 和 notes | 出现需要 IK（落脚、抓握）或 GPU 姿态求值的场景；生成器开始输出标准命名骨架；刚体快速移动导致 TAA 拖影 |
| ADR-028 | 可游玩展示演示使用本地“演示权威”（demo authority）：角色移动与碰撞在客户端作为表现层预测运行，和玩家事件、测试注入、录制回放走同一条输入路径；真实游戏的规则与权威仍归后端（ADR-003） | 所有者 2026-11-25 要求“不能只是视频，引擎要能玩的，要操作主角动的，只是龙一直循环这个动作”。没有后端的展示无法让移动等待服务器往返，所以把控制器做成纯 CPU、固定 tick（默认 120 Hz）、确定性的模块（`agf_core::play`：数据化输入映射 `agf-input-map/0.1`、`InputMapper`、角色控制器、轨道相机、`PlayerSim`），输入是 `RawInput`（窗口事件、回放文件、测试都产生它），事件按消费它的 tick 打戳，所以录制 `agf-input-recording/0.1` 在任意帧率下逐位复现。碰撞是加载时由模型三角形逐格精确裁剪进 2.5D 列网格（每格合并高度区间），门洞、拱道只要高于角色就自然可通行，数据可把物体改为包围盒、忽略、挖洞或加盒；地形用世界高度场，深水阻挡。龙的循环完全在世界时间里（P-4 `agf-routine/0.1` + P-10 飞行状态机），与相机无关。后端以后可以运行同一代码来驱动或校验（同输入同结果），不改协议、不碰现有 POST + SSE 路径；`agf play` 不连接后端，也不写任何后端事实 | 演示需要多人/服务器校验移动；或控制器需要物理引擎级的刚体/斜面滑动（再评估） |
| ADR-029 | 设防群落（城堡、修道院、有城墙的镇）先由数据生成平面方案 `rge-compound/0.1`，再由套件或生成模块装配；镜头构图写进相机数据并作为可检查的 Tier A 质量项（构图 lint + 相机搜索） | 所有者 2026-11-25：“城堡设计的好看一点……城堡需要先用agent设计结构然后codex出图”。方案器读地形高度场：在搜索圆内按突出度与顶部平整度选崖顶/山嘴，外内城墙沿等高线，台地逐级抬高，塔位于折点和间隔，门楼朝进路、主堡占最高点，大厅沿墙，栅栏外围，全部按种子确定。轮廓规则是数据并逐条报告实测值：一个主体量（比次高者高出 `dominant_min_ratio`）、2–3 个次体量、其余为小体量；相邻塔顶高差不少于 `adjacent_min_delta_m`；台地逐级至少高 `terrace_min_step_m`；进路立面天际线上至少 `skyline_min_roofs` 个坡顶尖。`agf compound plan` 输出方案文件并画俯视图与轮廓立面（CPU 光栅），`agf compound check` 复核规则与可复现性；世界文件通过 `compounds[].plan` 引用方案。构图：相机的 `composition` 声明前景框/中景主体/背景的屏占比区间、主体轮廓贴天比例、地平线位置、至少一条边有近景遮挡、只允许锚点（如风车）出上边、墙脚与地面的裸露直线上限、层间明度差；`agf shot lint` 在 CPU 代理（三角形光栅 + 地形步进）上量化，`agf shot search` 在给定范围内采样低机位并按罚分排序，`agf scene-gate` 在 GPU 帧上报告同一组数字。代价：代理不含草与风动，排名与 GPU 帧可能有出入，所以终判以 scene-gate 为准；方案器只处理单中心、环状布局的群落 | 需要多中心或线状（沿山脊）群落；或代理排名与 GPU 测量在多个镜头上明显不一致 |
| ADR-030 | 通用风化层以 D-1（PR #4）的表面风化为底，职责是**融合**而非抢救干净贴图：生成模块与套件件在同一世界里读成同一种石头、长在地上 | 所有者与协调方 2026-11-25：主城堡英雄模块改用带年代感的参考图重新生成（年代感写进参考图最便宜），风化层只做融合。D-1 的世界数据 `weathering`（离物体基底高度的污渍、预通道凹度、遮蔽、朝上苔藓、湿润/水洼、视差）原样接手，冲突按 docs/08 §8.3i 解决：凹度走 `REALISM_CURVATURE_ON`、表面走 `REALISM_SURFACE_ON`、GI 烘焙与捕获通道不读贴花与屏幕空间凹度（`realism_pass()`），光照绑定 11 保留给 GI，表面绑定移到 12–17。新增 `weathering.growth`：北向（−Z）陡面也长苔藓、陡面上的竖向雨痕（遮蔽处更深）、大尺度反照率起伏；`compounds[].stone_grade` 是逐聚落的石色分级（线性色调乘到全部件上，让套件更冷更灰，靠近生成模块）。贴花图片与图集属于包内容（ADR-024），不进引擎树：移到 `code2-support/rge/packs/d1-surface-decals`，没有安装图集时贴花记为 not_run（`AGF_DECAL_ATLAS` 指向包）。不做逐资产的烘焙（AO/曲率/离地高度在着色器里用世界空间与预通道代替）；边缘磨损（凸曲率）未实现 | 需要逐资产烘焙才能达到的效果（凸边磨损、细缝苔藓）成为英雄镜头的主要差距；或 GPU 上的风化开销超过 1 ms |
| ADR-031 | 光照设计（LIGHT-1）：主光以相机/进路为参照写成数据（light rig），曝光以显示目标测光并夹在 rig 的入射曝光 ±1/4 档内，色调对比度改为绕中灰的幂曲线；先采用后自写（ADOPT BEFORE INVENT，所有者 2026-11-25） | 调研（候选、许可、处理）：Bevy 自动曝光（bevy_post_process auto_exposure，MIT/Apache-2.0）——直方图设计与本引擎相同（64 桶 log2、低/高百分位、对数均值），**移植**其 EV 域适应曲线（远处按 EV/s 线性、`transition` EV 内指数）到 `exposure.wgsl`，补偿曲线对应本引擎的 `target_display`；Bevy 色调映射（AgX 为 3D LUT、调色模块）——**参考**，其共享调色模块本轮未取到，对比度做法未核对，本引擎的趾部修复为自写并有单测；Bevy 大气（Hillaire 2020，环境图由 sky-view LUT 写立方体，无云项）——**参考**，本轮未移植，IBL 仍用解析天空并按体积云覆盖率烘焙积云；Bevy 级联阴影（4 级、0.1–150 m、首级 10 m、重叠 0.2、光空间方形拟合 + 纹素对齐）——**参考**，与本引擎同构，未改；GTAO、bloom 本轮未动。许可声明见仓库根 `THIRD_PARTY.md` | Bevy 的调色模块或大气被完整读过并显示更优；或光照 lint 在新世界上反复与概念图冲突 |
| ADR-032 | `agf play` 的角色控制器与碰撞采用 Rapier（`rapier3d` 0.36.1，Apache-2.0，纯 CPU，放在 `agf-core::play`），取代 ADR-028 的手写 2.5D 列网格与逐轴滑动 | 所有者 2026-11-25 新规“先采用、后自研”：角色控制器与碰撞是通用子系统，不是 rge 的独特之处。调研：rapier3d（Apache-2.0，自带 `KinematicCharacterController`：坡度上限、autostep、贴地、沿墙滑动，连续形状投射无穿透）→ 采用；parry3d 单独用（同许可，但要自己写控制器）→ 不选；avian3d（MIT/Apache，依赖 Bevy ECS）→ 不选（禁止引入完整引擎）；PhysX/Jolt 绑定（BSD/MIT，C++ 工具链、跨平台构建负担）→ 不选；继续手写 → 不选（已知台阶测试在基线失败）。碰撞内容：地形为高度场（`collision.cell_m` 采样），深水为只挡身体的盒（不挡相机），建筑/墙/岩石为放置模型的三角网格（LOD0，`FIX_INTERNAL_EDGES`，拓扑修不了时退回普通网格并计数），树干为圆柱，树冠与叶片卡不是身体碰撞体（相机仍按原规则被树冠盒挡住）；数据 `holes` 改为删除洞内三角形。身体为胶囊（半径 0.32、高 1.8），Rapier 保持 2 cm 间隙，报告的脚底已扣除。玩家手感参数不变（walk 1.4 / jog 3.2 / run 5.5 m/s、0.2 s 到奔跑、0.15 s 停下、120 Hz 固定 tick），同一构建上回放逐位复现（Rapier 查询对同输入同插入顺序确定；未开 `enhanced-determinism`，不承诺跨平台逐位一致）。Rapier 的 autostep 在胶囊恰好停在墙前 `offset` 处时，向上投射会因数值噪声碰到台阶棱而拒绝上台阶（0.35 m 箱形台阶实测），所以控制器在 Rapier 结果被墙挡住时补一次同样的“上抬—前探—下落到可走面”三次投射，上抬用零目标距离；墙面法线（与上方夹角超过坡度上限）把速度中朝墙分量去掉，其余保留为滑动。依赖与许可见仓库根 `THIRD_PARTY.md`；下载约 5 MB。代价：编译多约 50 s（debug，agf-core）；同时引入 glam 0.30–0.33（glamx/nalgebra），引擎自身仍为 glam 0.29，接口处按分量转换 | Rapier 修复 autostep 的接触容差后去掉补步；需要动态刚体、可推物体或多人服务器校验时直接用 Rapier 的刚体管线；跨平台逐位复现成为要求时开启 `enhanced-determinism` 并重测 |
| ADR-032h | 人形重定向（与 RAPIER 的 ADR-032 同号，两条线同时提交；整合时由 integrator 定号）（retarget）是引擎通用工具，动作来源先采用 CC0 现成库：`agf_core::retarget` 按骨架映射角色配对，逐骨用 bind-to-bind 旋转偏移（源参考姿态精确映射到目标静止姿态，与骨长无关），髋部位移与 root motion 按腿长比缩放，可选用两骨 IK 保持源脚着地；`agf anim retarget` 输出只含骨架节点与动画的小 GLB（经 `extra_clips` 按关节名合并）及质量报告（脚滑、膝肘翻转、旋转跳变）。设计参考 ozz-animation（MIT：采样→局部到模型→回局部）与 three.js SkeletonUtils（MIT：逐骨偏移、髋部缩放）；ozz-animation-rs 为 MPL-2.0 且需 nightly，只作参考不作依赖。动作数据来自 Quaternius Universal Animation Library 1/2 免费 Standard 版（CC0，官方页与包内 License.txt 核实；付费 Pro/Source 不用），放在包外 `humanoid-anim-ual` 包，逐文件记许可，第三方说明见根目录 THIRD_PARTY.md | 所有者 2026-11-25 “先采用再自研”政策；Tripo 只给了少量 clip，演示需要待机变体、走跑、跳、挥砍、受击等。成本：约 600 行 CPU 代码 + CLI；收益：任何人形映射之间可复用。与 leehowpc 上 Blender 烘焙路线对比后择一保留 | Blender 路线（外部工具）质量/成本明显更好时，引擎工具只保留为校验与指标；目标骨架非人形或缺腿时不适用 |
| ADR-033 | Blender 优先的离线工坊（所有者 2026-11-25：“很多东西其实我们都可以用 blender 来做吧，我们可以跟 blender 强协作”）：离线创作、网格/贴图处理、烘焙、模拟烘焙和真值渲染，先做成 Blender 任务；只有 Blender 任务做不到时才写自己的 Rust 工具。引擎保留运行时、规格（Schema/规范）与闸门，Blender 产物过同样的闸门。许可边界照 ADR-038（原 ADR-032） | 成本：任务脚本是 GPL、跑在 LAN 工作站上，引擎运行与测试不能依赖它。为此按能力分级运行：没有 Blender 时引擎照常运行，用到某任务的地方给出写明任务名的提示（`job X needs Blender (capability offline_dcc = none)`），产物保持待补，不静默跳过、不用替代品冒充。收益：成熟的 DCC 处理链（重拓扑、烘焙、UV、模拟、视频编码、路径追踪）不再自写。任务与运行器合同见 docs/12 §9。分工：BLENDER-A asset_prep、BLENDER-B 植被、C 布局/相机匹配、D 动画、E 模拟烘焙、F 真值渲染（reference-render）、G 小工具（turntable、encode-video） | 某类任务在 Blender 里反复做不稳、太慢或必须进运行时，再为它写 Rust 工具 |
| ADR-034 | 采用优先（adopt before invent）：通用子系统一律先选依赖、移植或紧跟参考实现；自研只放在 rge 独有的部分（面向 Agent 的数据规格、lint、门禁、资产策略、程序化生物层与飞行）。逐子系统的决定、许可核验与归属 lane 见 §8 | 所有者 2026-11-25：“很多东西都可以用一些开源方案，包括光照，粒子阴影等”。许可规则：代码接受 MIT、Apache-2.0、BSD、zlib；资产接受 CC0；MPL 只能作未修改的依赖；GPL/LGPL 只能作外部工具；其他许可交所有者决定。移植的代码在文件头写来源 URL、commit、许可和版权行，并登记到仓库根 `THIRD_PARTY.md`；“保留自研”必须写明对照了哪个参考 | 上游许可变化；采用后的依赖在门禁或体积上不达标；某项自研在对照评审中落后于参考 |
| ADR-035 | 片元着色器先计算导数、先做 alpha cutout，再执行其他 discard（背面、LOD 交叉淡化、hashed alpha 抖动）。原因：在 Metal 的 1× MSAA 下，排在前一个 discard 和 `fwidth` 之后的 cutout discard 没有生效，叶卡透明区域被画出（L-1，`tests/cutout_parity_gpu.rs`）。与 Bevy PBR 片元采样 base color 后立即 alpha_discard 的顺序一致，没有移植代码。 |
| ADR-036 | 世界尺度植被分三层、同源一张规则掩膜：近处完整网格树（瓦片流式，进形状尾部），中距实例化 impostor（瓦片剔除后每个 impostor 网格一次绘制），远处地形冠层（抬高的冠层壳 + 由同一批树正上方烘焙的冠层瓦片 + 视差），抖动交接；群系、覆盖、排除区全部是世界数据（docs/08 §8.3n） | 所有者：“盘子以外只有绿色的地，应该是复制我们现在盘子这些树”。全部用网格树到地平线不可行（数十万棵）；只用 impostor 到 24–32 km 同样不可行且远处每棵树不到一个像素；只在地形上画纹理则近处没有树、山脊没有树冠轮廓。三层各取所长：近处与“盘子”同一资产，中距与近处同一 impostor 图集（交接无差），远处冠层瓦片由同一批树的正上方视图烘焙、实例色分布共用，颜色统计可比。一次规则求值烘成掩膜，三层都读它，保证“哪里是森林”三层一致；摆树按世界网格单元的纯函数，瓦片可任意流入流出而树不重排。冠层做成地形顶点位移（而不是另一张壳网格）复用 CDLOD、阴影、预通道、GI 与雾，不增加绘制路径；代价是近场阴影 / 预通道里的冠层壳也随距离变化（按主相机距离淡入，所有通道一致）。没有选 GPU 计算剔除：impostor 层只到几百米、瓦片级 CPU 剔除后实例数为数千到一两万，绘制次数已有上界（impostor 网格数）；按世界性能实测再决定。 | 远景冠层出现可见重复、山脊轮廓不足（需要壳网格或 alpha 轮廓），或 impostor 层实例数使 CPU 拼接成为瓶颈（改 GPU 剔除 + 间接绘制）时 |
| ADR-036n | 战术点击模式的导航采用现成库（原 ADR-036，与 P-14 同号；合并时改号，整合时由 integrator 定号）：生成器 `rerecast` 1.0（Recast 的纯 Rust 移植，MIT OR Apache-2.0，无 C++ 工具链、不依赖 Bevy），寻路 `landmass` 0.9.3（MIT OR Apache-2.0：多边形 A* + 漏斗拉直、island 拼接、off-mesh 动画链接、类型代价）；导航网格由角色实际碰撞的同一份几何（`CollisionWorld::nav_sources`）按瓦片烘焙，每块瓦片按输入三角形与参数的内容哈希缓存；瓦片接缝由本仓库补齐（T 形顶点插入、跨瓦片高度统一），使 landmass 的 1 cm 边拼接成立（`agf_core::tactical::nav`，交互契约 §4、§10.8） | 所有者“先采用、后自研”。候选与许可（逐一核对 crate 自带 Cargo.toml）：`rerecast`（MIT/Apache，纯 Rust，可独立于 Bevy 使用，含与 C++ Recast 的逐阶段对照测试）→ 采用为生成器；`landmass`（MIT/Apache，独立库，Bevy 插件可选）→ 采用为寻路；`polyanya` 0.18（MIT/Apache，任意角寻路）→ 不选：其 recast 适配锁定 rerecast 0.5、与 landmass 的 geo 版本互斥，且需自写分层；`oxidized_navigation`（MIT/Apache）→ 不选：生成器绑定 Bevy ECS；Recast C++ 绑定（`recastnavigation-sys`，zlib）→ 不选：Windows 上需 C++ 工具链，crates.io 元数据未声明许可。悬停路径查询节流到光标移动、在工作线程计算（回放与测试可同步计算以保证确定性）；路径平滑为导航网格内验证过的圆角。新增传递依赖许可均为 MIT/Apache/ISC（earcutr 为 ISC，与 MIT 等价），见 THIRD_PARTY.md。代价：多一份碰撞几何副本（烘焙输入）；landmass 的 edge_link_distance 固定 1 cm 才需要接缝补齐；首次烘焙 160 m 见方约数秒（实测见 progress），之后命中缓存 | 动态障碍（门开关以外的移动物体）成为需求时，用 landmass 的 island 替换或 rerecast 局部重烘焙；landmass 开放 edge_link_distance 后删去接缝补齐；路径质量或性能不达标时再评估 polyanya |
| ADR-038 | Blender 作为离线工坊（BLENDER-BRIDGE，原 ADR-032，RAPIER 先合入故顺延为 ADR-038；所有者 2026-11-25：“在 leehowpc 安装一个 blender，然后看看引擎怎么和 blender 深度合作”）：Blender 只作为独立进程运行，引擎只经 `agf blender` 任务运行器和文件（glTF/GLB、EXR/PFM/PNG、JSON 报告）与它交互；不链接、不拷贝 Blender 代码；导入 bpy 的脚本只放在 `tools/blender-bridge/`（自带 GPL-3.0 许可文件 `tools/blender-bridge/LICENSE`，脚本带 SPDX 头），引擎 crate 不引用它们；Blender 产出的资产归项目所有 | 调研（先采用后自写）：ahujasid/blender-mcp（MIT）——GUI 内插件开 TCP 套接字执行任意 Python，无认证，需开着界面的 Blender，不适合远程无头批处理；Blender Lab blender_mcp（projects.blender.org/lab，页面未写许可）——同为“插件套接字 + MCP 中继”，后台模式只支持同步请求，面向交互；sandraschi/blender-mcp（MIT）——宣称默认后台运行，但服务端与 Blender 同机、没有传输/缓存/来源记录；Flamenco（Blender Studio，GPL-3.0-or-later）——渲染农场管理器（manager + worker 服务 + 共享存储），可远程批量渲染但部署重、只管渲染、不管任务脚本合同与内容哈希缓存。结论：没有一个同时满足“远程无头批处理 + 按内容哈希缓存 + 资产锁文件来源记录”，自写约 600 行的小运行器；MCP 类桥留作以后交互式“工坊会话”的候选（经 ssh 隧道），Flamenco 留作多机渲染时的候选。运行器：缓存键 = sha256(运行器版本、任务、规范化参数、输入哈希、脚本哈希、Blender 版本字符串、设备)；GPU 忙（nvidia-smi ≥40 % 或显存 ≥60 %）时等待，低优先级运行；`--project` 把工具版本与脚本哈希写进 `assets.lock.json` 的 `tool_runs`。能力分级 `offline_dcc: blender | none`（`agf blender probe`），与 docs/12 §7 的图像能力分级同法 | Blender 主版本升级（4.5 LTS → 下一个 LTS）时重跑 reference-render 并比较；出现多机渲染或交互式需求时复核 Flamenco / MCP 桥 |
| ADR-037 | 天空、太阳、云光照与雾取自同一个物理大气：移植 Bevy v0.19.1 的 Hillaire 2020 LUT 管线（透射率、多次散射、天空视图、空气透视体，计算着色器），介质与行星为世界数据（缺省地球），太阳颜色/照度由同一透射率给出（docs/08 §8.3o） | 所有者：天空灰、饱和度低（0.079 对概念图 0.13），先采用后自写。调研（候选、许可、处理）：Bevy `bevy_pbr::atmosphere` v0.19.1（最后一个 `.wgsl` 版本，v0.20 起为 `.wesl`；`Cargo.toml` 与 `LICENSE-MIT`/`LICENSE-APACHE` 在源码树中核对为 MIT OR Apache-2.0）——**移植**四个 LUT 通道与采样；Bruneton 透射率参数化（BSD-3-Clause，随 Bevy 文件携带）——**移植**并保留声明；Bevy 0.19 的介质 LUT（`ScatteringMedium`）——**不取**，改为解析密度（0.19 的地球 Mie 吸收/散射系数互换，按 Hillaire 原值）；Bevy 的渲染天空通道（深度合成 + 双源混合）——**不取**，本引擎为前向着色，空气透视在每个受光表面的 `apply_atmosphere` 里采样体纹理；D-6（`ag/d6-atmosphere`，PR #12）——远景环山脊、岩层条带与手绘云的数据化，未合并；它与本票同改 `outdoor.wgsl` 的手绘积云分支，合并时手绘云的天顶/地平/受光色应取本票的大气值。代价：每帧天空视图 + 空气透视体两个计算通道；空气透视体按距离线性分片（每片 1 km），近处靠首片线性淡出；云层高度处的太阳仍取相机处透射率。许可声明见 `THIRD_PARTY.md` | 需要多散射体积阴影（光柱）或从太空看行星（改用逐像素步进）；或空气透视体的线性分片在近景出现可见台阶 |

### 2 候选依赖与实际锁定

资料核验日期为 **2026 年 11 月 21 日**。公开包页可查到 wgpu 30.0.2、egui-wgpu 0.37.0 和 winit 0.30.13；egui-wgpu 的依赖范围包含 wgpu 30.0 与 winit 0.30.13。它们构成 M0 的候选组合，不是经过本项目验证的 lockfile。[R1][R2][R3]

M0 要保存完整依赖树与 features，检查整个组合的 Rust/MSRV，而非只看 wgpu 的最低版本。采用 Rust 2024 edition，具体工具链版本以成功构建为准。建立 2D 纹理、3D 三角形、中文 UI、离屏 readback 与 surface resize 的最小 probe；将实际结果和不足写入 dependency-baseline。锁定后使用 `--locked`，升级单独执行相关 gate。

wgpu 提供跨平台 GPU API，文档列出 Vulkan、Metal、D3D12 等后端；它不会替 AGF 决定场景结构、光照算法或游戏输入。原生目标首选 Windows/DX12、Linux/Vulkan、macOS/Metal。某个 API 在库中可用不意味着每台设备支持本产品的完整画质配置，实际 feature/limit/format 能力仍需探测。[R1]

wgpu 的 noop backend 不执行真实 GPU 计算，不能当图像/计算测试通过证据。软件 adapter 可提供额外功能测试覆盖，但不证明目标物理 GPU 的性能或驱动行为。[R1]

离线导入工具 `tools/asset-import`（A-LIB，ADR-023）是独立 crate，不属于引擎 workspace。它用 `meshopt` 0.7（meshoptimizer 的 Rust 绑定，MIT OR Apache-2.0，vendored C++ 经 `cc` 编译）做二次误差简化。这个依赖只记录在 `tools/asset-import/Cargo.lock`，引擎 `Cargo.lock` 不变，运行时也不加载它。下载调用系统 `curl`，不引入 HTTP 依赖。

### 3 主要技术依据

以下链接支持库/标准的事实。AGF 的产品字段、时钟、预算、容差、测试门禁与阶段是本项目的设计决定，不是这些来源作出的承诺。实现时优先使用锁定版本的文档与源码。

| 编号 | 官方或项目维护者资料 | 本设计使用的事实 |
|---|---|---|
| R1 | [wgpu 30.0.2 API](https://docs.rs/wgpu/30.0.2/wgpu/) | Rust GPU API、平台后端、0..1 深度、资源所有权、可选能力与 noop 限制 |
| R2 | [egui-wgpu 包元数据](https://docs.rs/crate/egui-wgpu/latest)；[egui workspace Cargo](https://github.com/emilk/egui/blob/main/Cargo.toml) | egui-wgpu/wgpu/winit 的候选版本关系，实施时保存解析结果 |
| R3 | [winit ApplicationHandler](https://docs.rs/winit/latest/winit/application/trait.ApplicationHandler.html) | 生命周期、resumed/suspended、RedrawRequested 与平台差异 |
| R4 | [egui-wgpu Renderer](https://docs.rs/egui-wgpu/latest/egui_wgpu/struct.Renderer.html)；[renderer 源码](https://docs.rs/crate/egui-wgpu/latest/source/src/renderer.rs) | UI 输出格式和颜色处理约定，推荐 gamma-space Unorm 目标 |
| R5 | [WGSL 规范](https://www.w3.org/TR/WGSL/) | shader 类型、布局、对齐、入口点与验证约束 |
| R6 | [wgpu Buffer](https://docs.rs/wgpu/latest/wgpu/struct.Buffer.html)；[COPY_BYTES_PER_ROW_ALIGNMENT](https://docs.rs/wgpu/latest/wgpu/constant.COPY_BYTES_PER_ROW_ALIGNMENT.html) | 异步映射和复制行对齐；读回结果必须处理 padding |
| R7 | [wgpu Device](https://docs.rs/wgpu/latest/wgpu/struct.Device.html) | 错误处理、poll 与设备操作的具体 API；名称以锁定版本为准 |
| R8 | [Khronos glTF 2.0](https://registry.khronos.org/glTF/specs/2.0/glTF-2.0.html) | 节点、材质、动画、蒙皮、坐标和 GLB 封装 |
| R9 | [Tiled JSON Map Format](https://doc.mapeditor.org/en/stable/reference/json-map-format/)；[Global Tile IDs](https://doc.mapeditor.org/en/stable/reference/global-tile-ids/) | 地图/图层/tileset 格式、GID 高位翻转与 firstgid |
| R10 | [Blender 后台命令参数](https://docs.blender.org/manual/en/5.0/advanced/command_line/arguments.html)；[glTF 导入导出](https://docs.blender.org/manual/en/latest/addons/scene_gltf2.html) | 可选离线脚本与 glTF 输出；不能据此保证任意材质无损转换 |
| R11 | [WHATWG SSE](https://html.spec.whatwg.org/multipage/server-sent-events.html) | UTF-8 event stream、事件字段、ID 和 Last-Event-ID |
| R12 | [RFC 8259](https://www.rfc-editor.org/rfc/rfc8259) | JSON 互操作与数字精度；AGF 另加计数编码约束 |
| R13 | [JSON Schema 2020-12](https://json-schema.org/draft/2020-12) | Schema 形状验证；跨字段和状态机关系另作语义校验 |
| R14 | [rodio 项目包与说明](https://docs.rs/crate/rodio/latest) | 原生音频播放与解码能力；0.23.0 为当前候选，具体 feature/API 需在 M0 验证 |

04、08 的局部来源编号用于对应章节。不要把 `latest` 当依赖锁定输入；资料日期、源码 commit 与实际 API 行为随 dependency-baseline 一起保存。本文不保证访问时的 upstream 主分支与候选发布版逐字相同。

### 4 真实后端的接入检查

已有 Rust TRPG 是首选真实适配对象。接入时读取实际仓库与版本，确认启动、认证、对象 ID、地点/位置、玩家可见状态、行动入口、叙事流、终态结果、持久化与幂等。当前设计没有读取真实仓库，不能凭空声明某函数或端点可直接调用。

如果后端只有文字地点，项目可显式映射“地点→SceneDefinition”“对象→表现锚点”；地图位置只作表现，不能从叙事文本自动变成权威路径与可达性。如果只存在叙事而没有结构化事实，先在 adapter 合同解决，不能在客户端对句子做关键词判断。

接入证据必须覆盖：真实玩家输入 → AGF 命令 → 实际后端调用 → 结构化结果/文字 → 权威视图 → 可见更新；拒绝与重连也在测试内。模拟后端回显自由文字只证明传输完整，不证明已经实现 TRPG 推理或规则能力。

### 5 风险、症状与验证

| 风险 | 可观察症状 | 优先验证 |
|---|---|---|
| CPU/GPU 布局不一致 | 一种设备正确、另一种随机扭曲 | ABI 大小/偏移断言，独立 buffer pattern readback |
| gamma 或透明混合错误 | 发灰、边缘黑边、UI 亮度错 | 线性/编码空间分别计算的解析色块、固定透明排序样本 |
| 变换约定共同错误 | 画面和拾取一起偏、单纯 roundtrip 仍过 | 独立手算点、非零原点、非单位尺度与已知投影 |
| 测试只镜像实现 | 错误稳定地通过两套相同代码 | 独立 oracle、预期失败探针、风险导向变异与人工基线审查 |
| 异步任务污染新内容 | 快速编辑后旧模型覆盖新模型 | generation 竞争、取消、失败回退与重复加载测试 |
| GPU 内存生命周期错误 | 切场景增长、device loss 后旧句柄命中新物件 | resource census、stale handle、in-flight retirement、重建测试 |
| 后端视图过宽或本地包有秘密 | UI 隐藏但数据可读 | adapter 字段白名单与内容披露边界；静态包视为玩家已知 |
| 状态仅存在动画/文本 | 重连后门或物品事实消失 | snapshot/replay 与显示最终状态一致性 |
| 未支持素材静默导入 | missing texture、clip、变形错误 | supported/required extension 检查，资产实际预览 |
| 选测遗漏或 flaky | 偶发坏包、反复重跑变绿 | 影响图兜底、失败次数保留、flaky 修复或有期限隔离 |
| 无 GPU/真机环境 | 空报告显示 passed | 能力缺失必须 blocked，发布聚合器拒绝假绿 |
| 自研范围增长过快 | 很多框架、没有可交互场景 | 每阶段完整垂直切片，实验与首版完成条件分开 |

### 6 版本与迁移

设计 v0.2 不改变 wire 0.1 和 content 0.1 的既有字段、逻辑坐标与幂等语义。测试格式单独版本化为 agf-test/0.1，工具输出 envelope 保持 agf-tool/0.1。内部 cooked 资产和 GPU pipeline cache 是可重建缓存，升级 importer/renderer 时可使其失效；不得因此修改源资产或后端 ID。

Schema 对已知对象严格限制字段。新必需字段、枚举或操作需要明确版本或能力协商；不能先默默接受，再让旧客户端丢掉关键含义。未来扩展命名空间要同时定义 required/optional 与未知处理规则。

源内容迁移在临时目录完成校验，再提交新 content_hash。图像基线迁移保留旧记录、差异与审查；算法优化没有合法理由改变语义时不能通过重置 baseline 消除失败。设计里可以调整预算，但必须写明测量依据，而不是为了放行一次回归改阈值。

### 7 研究方向

首版之后可按实际项目需要研究策略地图的大范围渲染、图层覆盖、多层场景、GPU culling、间接绘制、更高级材质、动态地形、二进制批量更新或同进程模拟数据共享。没有“必须先在完整引擎插件里表达”的限制。

每项研究从可验证问题开始：目标场景、指标、参考行为、能力要求、失败回退、实验组合和升级条件。探索可以大胆，完成状态仍以可重现证据表达。首版的最终证明是两个后端、两种表现、鼠标和自由文本同一合同、可导入/制作资产、可重复运行测试以及真实的可交互画面。

### 8 采用优先决策表（ADR-034）

本节只做调查与决定，不改代码。**核验日期 2026-11-25**。许可一律读上游源码树里的文件：用 GitHub API `repos/<owner>/<repo>/license` 取许可文件路径与 SPDX 判定，判定为 `NOASSERTION` 或多许可时再读原文；下表“核验”列给出所读文件。没有许可文件的仓库按“未授权”处理，只能读思路，不能抄代码。Rust 依赖的许可另从本机 cargo registry 里锁定版本的 `Cargo.toml` 读取。没有下载或克隆任何仓库。

决定的四种取值：

- **依赖**：作为 crate 或外部工具直接使用。
- **移植**：把代码复制或翻译进我们的源码。文件头写来源 URL、commit、许可与版权行，并登记 `THIRD_PARTY.md`。
- **参考**：照着文档或实现写，不复制代码。
- **保留自研（对照 X）**：现有实现已过门禁，用 X 做一次对照评审，差距大再升级为移植。

工作量：S ≤ 2 天，M ≤ 1 周，L > 1 周。lane 名沿用现有工作流（LIGHT-1、D-2、D-6、CLOUD、P-1、P-3、P-6、P-8、P-10、RAPIER、A-1、A-LIB）；“新开”是本表建议新开的 lane。

**移植 Bevy 着色器的注意事项**：Bevy `main` 与 v0.20.x 已把着色器改成 `.wesl`（用 `@if` 条件编译和模块导入），v0.19.1 是最后一个用纯 `.wgsl` 的标签（已核对 `crates/bevy_pbr/src/ssao/` 在两个标签下的文件名）。移植时优先取 v0.19.1；只有 v0.20 才有的功能（如 `contact_shadows`）要手工把 WESL 展开成 WGSL。Bevy 着色器依赖它自己的 view/mesh 绑定，所以只能移植算法函数，不能当依赖用。

#### 8.1 光照与阴影（第一优先）

| # | 子系统 | 现状 | 候选与许可（核验文件） | 适配 | 工作量 | 决定与理由 | lane |
|---|---|---|---|---|---|---|---|
| 1 | 光照单位、物理相机 | 光强是任意标度，没有 EV100、lux 或 nit | Filament PBR 文档与物理相机：Apache-2.0（[google/filament `LICENSE`](https://github.com/google/filament/blob/main/LICENSE)，文档在 `docs/Filament.md.html`） | 只是单位约定与公式，和 API 无关；要改场景数据里所有光强，并重做基线 | M | **参考**：太阳、天空、点光换成 lux/lm，加 EV100 曝光；场景光照才能跨场景一致，自动曝光也有了正确起点 | LIGHT-1 |
| 2 | 自动曝光 | 自研 64 桶直方图加百分位平均（`exposure.wgsl`） | Bevy `auto_exposure`：MIT/Apache-2.0（[bevy `LICENSE-MIT`、`LICENSE-APACHE`](https://github.com/bevyengine/bevy)，`crates/bevy_post_process/src/auto_exposure/`） | WGSL 计算着色器，结构和我们相同 | S | **保留自研，对照 Bevy**：补测光蒙版和曝光补偿曲线（数据化），算法本身不换 | LIGHT-1 |
| 3 | 色调映射 AgX | 自研。多项式与矩阵出自 Wrensch 的 iolite 博文，注释写 “MIT/CC0 snippets”，但该博文没有许可（页脚写 “All rights reserved”） | Filament `AgxToneMapper`：Apache-2.0（[`filament/src/ToneMapper.cpp`](https://github.com/google/filament/blob/main/filament/src/ToneMapper.cpp) 文件头）。Tony McMapface：MIT/Apache-2.0（[h3r2tic/tony-mc-mapface `LICENSE-MIT`、`LICENSE-APACHE`](https://github.com/h3r2tic/tony-mc-mapface)） | Filament 是几十行解析式，直接翻成 WGSL；McMapface 是 3D LUT，要加一张 3D 纹理 | S | **移植 Filament AgX**（用 Rec.2020 inset/outset 与 7 次对比曲线），补齐许可链；McMapface 作为可选 profile 以后再评 | LIGHT-1 |
| 4 | 环境光与辐照度（IBL） | 自研：天空立方体按 GGX 预滤波成 mip，加 SH9 | Bevy `light_probe/environment_filter`：MIT/Apache-2.0。Khronos glTF-Sample-Viewer IBL：Apache-2.0（[`LICENSE.md`](https://github.com/KhronosGroup/glTF-Sample-Viewer/blob/main/LICENSE.md)） | 都是 WGSL/GLSL 片段，直接可比 | S | **保留自研，对照 Bevy**：重点核对预滤波采样数和镜面遮蔽 | LIGHT-1 |
| 5 | CSM 阴影滤波 | 自研 4 级联，3×3 双线性 PCF，没有软阴影 | Bevy `render/shadow_sampling`（Castaño 13 tap、Jimenez 14 tap 时间抖动、PCSS 遮挡搜索）：MIT/Apache-2.0 | 纯 WGSL 函数，输入就是阴影图加比较采样器，和我们一样 | S–M | **移植**：半影随遮挡距离变化是画面上最明显的一项升级；级联划分与稳定化逻辑不动 | LIGHT-1 |
| 6 | 接触阴影（屏幕空间） | 没有。ADR-018 的预通道已经提供深度 | Bend Studio 屏幕空间阴影：Apache-2.0。原始下载在 [bendstudio.com 博文](https://www.bendstudio.com/blog/inside-bend-screen-space-shadows/)；源码文件头 “Copyright 2023 Sony Interactive Entertainment … Apache License 2.0” 是在 [doodlum/skyrim-community-shaders `bend_sss_gpu.hlsli`](https://github.com/doodlum/skyrim-community-shaders/tree/dev/features/Screen-Space%20Shadows/Shaders/ScreenSpaceShadows) 里读到的。Bevy 0.20 `contact_shadows`：MIT/Apache-2.0 | Bend 是 HLSL 计算着色器（groupshared），可译成 WGSL workgroup；Bevy 版是简单的逐像素光线步进 | M | **移植 Bend SSS**：效果最好且已在量产游戏中验证；移植时以官方下载包为准并记录其哈希 | LIGHT-1 |
| 7 | 树叶透光 | 自研：环绕漫反射加透射近似 | Bevy diffuse transmission（`transmission/`）：MIT/Apache-2.0。Godot backlight：MIT（[godotengine/godot `LICENSE.txt`](https://github.com/godotengine/godot/blob/master/LICENSE.txt)） | 都是着色公式 | S | **保留自研，对照 Bevy/Godot**：统一成一个“透射色 × 厚度”的材质参数 | P-8 |
| 8 | AO（GTAO） | 自研半分辨率 GTAO | XeGTAO：MIT（[GameTechDev/XeGTAO `LICENSE`](https://github.com/GameTechDev/XeGTAO/blob/master/LICENSE)，仓库已归档）。Bevy `ssao`：MIT/Apache-2.0，文件头注明 “heavily based on XeGTAO v1.30”，并加了 visibility bitmask | Bevy v0.19.1 的 `ssao.wgsl` 可以直接对照 | S | **保留自研，对照 XeGTAO v1.30**；若误差大，移植 Bevy v0.19.1 的 `ssao.wgsl` | LIGHT-1 |
| 9 | 全局光照 | 自研：相机居中的探针级联加体素烘焙（ADR-021，默认关闭） | NVIDIA RTXGI-DDGI：**NVIDIA RTX SDKs LICENSE（专有，不可接受）**（[`License.txt`](https://github.com/NVIDIAGameWorks/RTXGI-DDGI/blob/main/License.txt)；新仓库 [NVIDIA-RTX/RTXGI `License.md`](https://github.com/NVIDIA-RTX/RTXGI/blob/main/License.md) 同样如此）。DDGI 论文（Majercik 2019，JCGT）只读技术。Radiance Cascades 论文仓库：MIT（[Raikiri/RadianceCascadesPaper `LICENSE.txt`](https://github.com/Raikiri/RadianceCascadesPaper)），内容只有论文。Bevy `irradiance_volume`：MIT/Apache-2.0，静态烘焙 | 硬件光追在 wgpu/Metal 上不成熟，Bevy Solari 不适用 | M | **保留自研，对照 DDGI 论文**：引入探针重定位/分类与时间滞后，不动 RTXGI 代码 | P-3 |

#### 8.2 天空、大气与雾

| # | 子系统 | 现状 | 候选与许可（核验文件） | 适配 | 工作量 | 决定与理由 | lane |
|---|---|---|---|---|---|---|---|
| 10 | 大气与天空 | 自研解析 Rayleigh 渐变（`outdoor.wgsl`） | Hillaire 2020 参考实现：MIT（[sebh/UnrealEngineSkyAtmosphere `LICENSE`](https://github.com/sebh/UnrealEngineSkyAtmosphere/blob/master/LICENSE)，HLSL）。Bevy `atmosphere`（transmittance、multiscattering、sky-view、aerial-view LUT）：MIT/Apache-2.0 | Bevy v0.19.1 是现成 WGSL，参数（Rayleigh/Mie/臭氧密度）本身就是数据 | M | **移植 Bevy atmosphere**：同时得到天空和远景空气透视，对远景环的帮助最大 | D-6 |
| 11 | 高度雾、体积雾 | 自研高度雾 | Bevy `fog`（距离/大气雾）与 `volumetric_fog`（沿视线步进并采样阴影）：MIT/Apache-2.0 | WGSL；体积雾要读我们的 CSM | M | **高度雾保留自研（对照 Bevy fog）**；体积雾（光柱）推迟到 #10 之后，再移植 Bevy `volumetric_fog` | D-6 |
| 12 | 体积云 | 自研（ag/cloud-look） | Hillaire 2016 Frostbite 课程笔记与 Schneider Nubis 只读技术。SebLague/Clouds：MIT（[`LICENSE`](https://github.com/SebLague/Clouds/blob/master/LICENSE)，Unity HLSL）。Bevy 没有体积云 | 没有可直接用的 WGSL 实现 | S | **保留自研，对照 Hillaire 2016**：核对能量守恒积分和多次散射近似 | CLOUD |

#### 8.3 影响画面的其他项

| # | 子系统 | 现状 | 候选与许可（核验文件） | 适配 | 工作量 | 决定与理由 | lane |
|---|---|---|---|---|---|---|---|
| 13 | 粒子 | 几乎没有：`vfx.wgsl` 很薄，发射器在 CPU 上 | Bevy Hanabi 0.20：MIT/Apache-2.0（[djeedai/bevy_hanabi `LICENSE-MIT`、`LICENSE-APACHE2`](https://github.com/djeedai/bevy_hanabi)，`Cargo.toml` 写 `MIT OR Apache-2.0`）。GPU 计算的 init/update/indirect/sort 管线，用表达式图生成着色器 | 着色器已是 `.wesl`，并和 Bevy ECS 绑定，不能当依赖；管线结构与修饰器模型可以照搬到 wgpu | L | **移植**：只取 GPU 缓冲布局、init/update/indirect 三段和修饰器；效果仍用我们自己的面向 Agent 的数据规格描述 | 新开 VFX |
| 14 | 网格简化与 LOD | 引擎 `agf-assets/src/lod.rs` 是顶点聚类；`tools/asset-import` 已经用 `meshopt` 0.7 | meshoptimizer：MIT（[zeux/meshoptimizer `LICENSE.md`](https://github.com/zeux/meshoptimizer/blob/master/LICENSE.md)）。`meshopt` crate：MIT OR Apache-2.0（[gwihlidal/meshopt-rs](https://github.com/gwihlidal/meshopt-rs)；本机 registry 里 0.7.0 的 `Cargo.toml` 一致） | C++ 由 `cc` 编译，只在 CPU 上运行，不影响 wgpu | S | **依赖**：引擎 cook 路径的简化改用 `meshopt`，带属性权重以保住 UV 接缝；顶点缓存和 overdraw 优化另作性能项 | A-LIB |
| 15 | 碰撞凸包分解 | 没有 | parry3d `transformation/vhacd`（V-HACD 的 Rust 移植）：Apache-2.0（[dimforge/parry `LICENSE`](https://github.com/dimforge/parry/blob/master/LICENSE)），随 Rapier 一起到来。V-HACD：BSD-3-Clause（[kmammou/v-hacd `LICENSE`](https://github.com/kmammou/v-hacd/blob/master/LICENSE)）。CoACD 本体：MIT（[SarahWeiii/CoACD `LICENSE`](https://github.com/SarahWeiii/CoACD/blob/main/LICENSE)），但它的子模块 artem-ogre/CDT 是 **MPL-2.0**，还会构建 OpenVDB（Apache-2.0）、Boost 和 spdlog（MIT） | parry 是纯 Rust 且已在依赖树里；CoACD 要编 C++ 和 OpenVDB | S | **依赖 parry 的 VHACD**；CoACD 只作可选的离线外部工具（MPL 部分不修改），用于难分解的网格 | RAPIER |
| 16 | 纹理压缩与容器 | 未压缩 PNG/JPEG，CPU 生成完整 mip 链（`mips.rs`） | `ktx2` crate：Apache-2.0（[BVE-Reborn/ktx2 `LICENSE`](https://github.com/BVE-Reborn/ktx2)）。intel_tex_2：MIT/Apache-2.0（[Traverse-Research/intel-tex-rs-2](https://github.com/Traverse-Research/intel-tex-rs-2)），其上游 ISPCTextureCompressor 是 MIT 且已归档。bc7enc_rdo：MIT 或 Unlicense 二选一，但其中 `bc7e.ispc` 是 Apache-2.0（[`LICENSE`](https://github.com/richgel999/bc7enc_rdo/blob/master/LICENSE)）。astc-encoder：Apache-2.0（[`LICENSE.txt`](https://github.com/ARM-software/astc-encoder/blob/main/LICENSE.txt)）。basis_universal：Apache-2.0（[`LICENSE`](https://github.com/BinomialLLC/basis_universal/blob/master/LICENSE)）。basis-universal-rs：MIT/Apache-2.0。KTX-Software：主体 Apache-2.0，混有其他许可（按 REUSE 逐文件标注，[`LICENSE.md`](https://github.com/KhronosGroup/KTX-Software/blob/main/LICENSE.md)） | M1 Max 上 wgpu 同时提供 BC 和 ASTC；`ktx2` 是纯 Rust 读取器 | M | **依赖**：运行时用 `ktx2` 读取；离线 cook 用 intel_tex_2 编 BC7/BC5/BC4（桌面），以后再用 astc-encoder 编 Android 的 ASTC。Basis/UASTC 留待评估。画面收益主要是同样显存下能用更高分辨率 | A-LIB（或新开 TEX） |
| 17 | 布料（旗帜、披风） | 没有；弹簧区域用 verlet，VRM spring-bone 模型已经定下 | bevy_silk：MIT（[ManevilleF/bevy_silk `LICENSE`](https://github.com/ManevilleF/bevy_silk)，verlet，和 Bevy 绑定）。Müller 的 Ten Minute Physics XPBD 示例：[matthias-research/pages](https://github.com/matthias-research/pages) **没有许可文件**，只能读思路。Avian：MIT/Apache-2.0，但只做刚体 XPBD | 都是 CPU 侧求解，和渲染无关 | M | **参考**：在现有 verlet 弹簧区域上加距离与弯曲约束（XPBD 形式），数据模型和 spring-bone 共用 | P-10 |
| 18 | 水面 | 自研（D-2：平面反射、SSR、浅滩） | gasgiant/FFT-Ocean：MIT（[`LICENSE`](https://github.com/gasgiant/FFT-Ocean)，Unity HLSL 计算 FFT）。bevy_water：`Cargo.toml` 写 `MIT OR Apache-2.0`，但**仓库里没有许可文件**（[Neopallium/bevy_water](https://github.com/Neopallium/bevy_water)） | FFT 计算着色器可以翻成 WGSL | S（对照）/ L（FFT） | **保留自研，对照 FFT-Ocean**：只有出现大片开阔水域时才移植 FFT 波浪级联 | D-2 |
| 19 | Impostor | 自研（A-LIB 的 CPU 烘焙加 `impostor.wgsl`） | wojtekpil/Godot-Octahedral-Impostors：MIT（[`LICENSE`](https://github.com/wojtekpil/Godot-Octahedral-Impostors)） | 着色思路可以直接比较 | S | **保留自研，对照 Godot 八面体 impostor**：重点是相邻帧混合和深度重建 | P-8 |
| 20 | 泛光 | 自研：阈值、下采样、上采样 | Bevy `bloom`：MIT/Apache-2.0（COD/Jimenez 13 tap 下采样，第一级做 Karis 平均） | WGSL | S | **保留自研，对照 Bevy**：补第一级的萤火虫抑制 | LIGHT-1 |

#### 8.4 其余子系统

| # | 子系统 | 现状 | 候选与许可（核验文件） | 适配 | 工作量 | 决定与理由 | lane |
|---|---|---|---|---|---|---|---|
| 21 | 碰撞与角色控制器 | 自研，正在替换 | Rapier：Apache-2.0（[dimforge/rapier `LICENSE`](https://github.com/dimforge/rapier/blob/master/LICENSE)） | 纯 Rust | 进行中 | **依赖**（已在进行） | RAPIER |
| 22 | 刚体物理 | 没有 | 同一个 Rapier。Avian 和 Bevy 绑定，不选 | — | S（随 #21） | **依赖 Rapier** | RAPIER |
| 23 | 动画运行时 | 自研 | ozz-animation：MIT（[`LICENSE.md`](https://github.com/guillaumeblanc/ozz-animation/blob/master/LICENSE.md)，C++） | 只读算法 | S | **保留自研，对照 ozz**：采样、混合与加法层的语义；ozz 的 SoA 布局归入性能项 | P-10 |
| 24 | IK（两骨、注视） | 自研 | ozz `IkTwoBoneJob`、`IkAimJob`：MIT | 只读算法 | S | **保留自研，对照 ozz** | P-10 |
| 25 | 弹簧骨骼 | 自研 verlet；VRM spring-bone 模型已经定下 | pixiv/three-vrm：MIT（[`LICENSE`](https://github.com/pixiv/three-vrm/blob/dev/LICENSE)）。vrm-c/UniVRM：MIT（[`LICENSE.txt`](https://github.com/vrm-c/UniVRM/blob/master/LICENSE.txt)）。vrm-specification **没有许可文件**，只能当规范阅读 | TS/C# 翻成 Rust，代码量小 | S–M | **移植 three-vrm 的 VRMC_springBone 求解器**：既然要对齐 VRM 模型，就照搬它的参考行为 | P-10 |
| 26 | 蒙皮 | 自研线性混合蒙皮 | Bevy `skinning.wgsl`、glTF 2.0 规范 | WGSL | S | **保留自研，对照 glTF 规范与 Bevy** | P-10 |
| 27 | 音频 | rodio 0.23 加自研混音器（A-1 未合并） | kira 0.12：MIT/Apache-2.0（[tesselode/kira `LICENSE-MIT`、`LICENSE-APACHE`](https://github.com/tesselode/kira)），带子轨效果、tween、时钟和空间音频；解码可选 symphonia（MPL-2.0，作为未修改依赖可以接受）。rodio：MIT/Apache-2.0（[RustAudio/rodio](https://github.com/RustAudio/rodio)） | 都基于 cpal | M | **依赖 kira**，替换自研混音器：总线、ducking（tween 音量）、空间音频和按时钟触发的事件都已现成。应在 A-1 合并前决定，免得重复做 | A-1 |
| 28 | glTF 导入 | `gltf` crate 1.4.1：MIT OR Apache-2.0 | — | — | — | **依赖**（已采用） | A-LIB |
| 29 | 图像解码 | `image` 0.25.10、`png` 0.18.1：MIT OR Apache-2.0 | — | — | — | **依赖**（已采用）；压缩纹理见 #16 | A-LIB |
| 30 | 其他引擎参考 | — | Godot：MIT（[`LICENSE.txt`](https://github.com/godotengine/godot/blob/master/LICENSE.txt)）。O3DE：Apache-2.0 或 MIT 二选一（[`LICENSE.txt`](https://github.com/o3de/o3de/blob/development/LICENSE.txt)） | — | — | **参考**：Bevy 没有的东西，再去这两处找 | 各 lane |

#### 8.5 仅影响性能（推迟）

| # | 子系统 | 候选与许可 | 决定 | lane |
|---|---|---|---|---|
| 31 | TAAU 与超分 | 自研 WGSL TAA；MetalFX 后端（Apple 系统框架，不随包分发）在 P-6 分支，本基线的 `temporal.rs` 仍回退到 WGSL。FSR 1：MIT（[GPUOpen-Effects/FidelityFX-FSR `license.txt`](https://github.com/GPUOpen-Effects/FidelityFX-FSR)）。FSR 2.2：MIT（[GPUOpen-Effects/FidelityFX-FSR2 `LICENSE.txt`](https://github.com/GPUOpen-Effects/FidelityFX-FSR2/blob/master/LICENSE.txt)）。**当前的 AMD FSR SDK（FidelityFX-SDK，“Redstone”）**：[`Kits/FidelityFX/docs/license.md`](https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/blob/main/Kits/FidelityFX/docs/license.md) 只允许以二进制形式再分发，并禁止反向工程，**不可接受**。Bevy TAA：MIT/Apache-2.0 | **保留自研加 MetalFX，对照 Bevy TAA**；非 Mac 平台需要时再把 FSR 2.2 的 HLSL 移植成 WGSL（推迟） | P-6 |
| 32 | 地形 LOD | fstrugar/CDLOD：MIT（[`LICENSE`](https://github.com/fstrugar/CDLOD)）。bevy_terrain：MIT/Apache-2.0 | **保留自研，对照 CDLOD**：几何形变的过渡（推迟） | P-1 |
| 33 | 网格缓存与 overdraw 优化 | 同 #14 的 meshoptimizer | **依赖**（推迟，随 #14 一起接入） | A-LIB |
| 34 | 动画 SoA 布局 | ozz-animation：MIT | **参考**（推迟） | P-10 |

#### 8.6 许可问题清单

| 项 | 问题 | 处理 |
|---|---|---|
| 现有 AgX（`post.wgsl`） | 常量和多项式出自 iolite 博文，该博文没有许可（页脚写 “All rights reserved”），注释里的 “MIT/CC0” 无法核实 | 用 Filament 的 Apache-2.0 实现重写（#3），并删掉这句无依据的注释 |
| NVIDIA RTXGI / DDGI SDK | NVIDIA RTX SDKs LICENSE，专有 | 不移植；只读论文（#9） |
| AMD FidelityFX SDK（FSR 3.1+/4） | 只允许二进制再分发，禁止反向工程 | 不采用；需要时用 MIT 的 FSR 2.2 或 FSR 1（#31） |
| CoACD | 本体 MIT，但子模块 CDT 是 MPL-2.0 | 只作外部离线工具，不修改，不链接进引擎（#15） |
| matthias-research/pages、vrm-specification | 没有许可文件 | 只读思路和规范，不复制代码（#17、#25） |
| bevy_water | 只有 `Cargo.toml` 声明许可，仓库里没有许可文件 | 目前只作参考；若要移植，先从 crates.io 发布包里取许可文本（#18） |
| kira 的 symphonia 解码 | MPL-2.0 | 作为未修改依赖可以接受；也可以只开 ogg/wav 等需要的格式 |
| `webpki-root-certs` 1.0.11（经 reqwest 传入） | CDLA-Permissive-2.0（数据许可），不在接受清单里 | **交所有者决定**；它是宽松许可，风险低 |
| Bend SSS 的许可来源 | 许可行读自第三方仓库里的副本，官方下载包没在本机打开 | 移植前从官方包确认文件头，并记录包的哈希（#6） |

#### 8.7 按“画面收益 / 工作量”排的前五项

1. **#5 Bevy 软阴影滤波（PCSS + Castaño/Jimenez）**：S–M。纯函数移植，阳光阴影的半影立刻改善。
2. **#6 Bend 屏幕空间接触阴影**：M。预通道深度已有，补上角色、道具、石缝的落地感。
3. **#10 Bevy 大气 LUT 与空气透视**：M。天空和远景环同时受益，参数本身就是数据。
4. **#1 物理光照单位与曝光（Filament）**：M。能修正场景之间亮度不一致；前提是重做基线。
5. **#14 meshopt 替换顶点聚类 LOD**：S。工具侧已经验证过，远景轮廓和 UV 接缝明显变好。

粒子（#13）画面收益也高，但工作量 L，按比值排在第六，应作为单独的新 lane 尽早启动。

## 08 自研渲染器

设计版本 0.2（Rust + wgpu）　2026 年 11 月 21 日

本章规定自研渲染器的首个完整实现。图形库负责设备和跨 API 命令；AGF 自己定义帧数据、资源、着色、绘制顺序、交互代理、诊断和验证接口。实现者应能逐项实现以下合同，再由测试 runner 自动收集证据。所有预算与验证项是设计要求，不是已经完成的 GPU 实测。

本章与 04 分工：04 是作者可见的内容、坐标、导入和交互合同；本章是执行该合同的 GPU 与运行时设计；09 规定测试分层、平台覆盖与证据要求。协议和 content schema 不暴露 wgpu 类型，也不因换渲染器而升级。

### 1 自研边界与可研究范围

#### 1.1 由 AGF 维护的实现

AGF 维护以下模块：表现节点和资源句柄、CPU 到 GPU 数据转换、绘制队列、可见性裁剪、sprite/tile 批处理、静态和蒙皮 mesh、材质与灯光 WGSL、阴影、2D/3D 相机、拾取代理、资源热重载、截图和图形诊断。winit 提供平台窗口与事件，egui 系列提供原生 UI，wgpu 提供设备抽象，gltf/image 提供格式解析。

首版以明确的函数和固定 pass 列表组织渲染。无需先写通用 ECS、自己的 Metal/Vulkan 层、图形脚本语言或渲染图编译器。以后可以研究 GPU 裁剪、间接绘制、地形、特殊风格材质、GPU 模拟和新的 pass；每项研究都有可运行的已有实现作对照。

#### 1.2 两个独立维度

| 维度 | 取值 | 含义 |
| --- | --- | --- |
| `render_profile` | `reference_v1`、`standard_v1` | 明确、可版本化的画质和数值默认值 |
| `execution_path` | `reference`、`optimized` | 在相同 profile 下，选择简单逐项执行或经过验证的批次/裁剪优化 |

`reference_v1` 使用单采样、固定灯光/曝光、固定阴影设置，无随机抖动和自适应分辨率。`standard_v1` 首版使用 4× MSAA，其余材质公式与曝光相同；如设备不支持该目标格式和采样数组合，启动时返回明确能力错误，用户可显式选 reference，不隐式改画质却保留原 profile 名称。

参考执行路径使用与优化路径相同的有序绘制项、shader、资源和质量参数，但关闭 CPU 视锥裁剪与实例合批，逐项 draw。优化路径可以少画确定不可见项、将相邻兼容项合批；首版不重排透明对象，不自动改变材质。两条路径的差分用于发现优化错误，不能独立证明共同 shader 正确，因此必须另有解析色块、CPU 变换和材质数值测试。

`experimental:<name>:<revision>` 标识明确启用的研究实现。它必须报告相对哪个已验证 profile 的差异，不自动成为默认值。初期只是 Rust feature 与命名配置，不建立稳定的第三方二进制插件 ABI。

### 2 数据所有权与接口

#### 2.1 从状态到绘制

后端消息经 protocol/core 进入权威可见副本。`agf-core` 结合 PrefabCatalog 和局部交互状态，生成纯数据表现描述；`agf-assets` 提供 CPU cooked 数据；`agf-render` 解析资源引用并准备 GPU 帧。`agf-client` 协调 winit、网络、egui、相机和帧调度。

建议内部类型如下。它们是 Rust 内部合同，不是新增 wire 字段；M0 可调整具体泛型/生命周期，但不可改变数据所有权。

| 类型 | 最少内容 | 所有者 |
| --- | --- | --- |
| `PresentationNode` | 稳定 view ID、object ID、prefab/state、显示变换、可见性、pick proxy | core/client 的表现副本 |
| `PreparedScene` | 已解析 mesh/material/sprite 引用、当前动画 pose、静态 chunk、GPU 上传需求 | render |
| `FrameInput` | 02 的 PresentationFrame 与 FrameStamp，另含 frame ID、scene generation、content generation、相机、viewport、profile/path | client/testkit 提供 |
| `DrawItem` | 稳定身份、pass 类别、资源键、对象索引、深度/排序键、bounds | render CPU 阶段 |
| `FrameReport` | 输入版本、资源 ready 状态、draw/triangle 计数、各 pass 耗时、GPU 错误、capture token | render |
| `CaptureTicket` | 目标 frame ID、device epoch、target generation、submission 标识、等待阶段 | render |

表现副本不修改权威 ViewStore。动画、插值、相机和 UI 的变化不会产生业务 patch。网络线程只发送有界数据消息，不直接创建 GPU 对象，也不在 frame 编码期间修改已提取的 DrawItem。

#### 2.2 帧边界事务

每帧依次收取已验证权威变更、提交完整内容事务、更新局部输入和动画、提取不可变 FrameInput、准备资源与绘制项、编码场景与 UI、提交、呈现或读回。一个 frame 使用同一 scene generation、content generation 和已应用 revision。后台导入完成的资源只在下一次帧准备时加入，不能令同一对象的几何来自新版本、材质仍来自失效旧版本。

默认单一图形所有者负责设备对象创建、错误 scope 和 Queue 提交。CPU 导入/图片解码可以在线程池运行。初版不要求独立渲染线程；网络、导入和文件监听不得阻塞窗口主循环。将来拆线程时保留相同 FrameInput 和资源消息合同。

#### 2.3 UI 与唯一 GPU context

`agf-render` 创建和拥有 `GpuContext`；`agf-client` 的 UI 集成在受限帧阶段借用该 context，创建 egui-wgpu 资源并绘制到 render 提供的 final_sdr view。UI 不请求第二个 Device，不另行 present，不在 frame 中途私自提交业务 compute。

推荐将一帧分为 `prepare_frame`、`encode_scene`、`encode_ui`、`finish_frame` 四个有序步骤。UI pass 结束后才能 copy 截图或提交最终 present；`CaptureTicket` 必须绑定这次完整提交。底层 API 具体借用与 error scope 写法以 M0 锁定版本为准，不能为绕过借用错误把所有对象改成全局可变单例。

### 3 GPU 能力和生命周期

#### 3.1 支持目标

正式平台是 macOS arm64/Metal、Windows x86_64/DX12、Linux x86_64/Vulkan。Windows Vulkan 可作为额外诊断路线。初始化记录 OS、adapter 名称/vendor/device、driver 信息（不可得则 null）、backend、请求与实际 features/limits、target 格式及 sample count。

wgpu 文档列出上述原生后端，并规定其深度范围为 0 到 1。[R-S1] 首版不请求 ray tracing、mesh shader、bindless、timestamp query 等额外能力作为必需条件。Timestamp 若支持则启用，不支持时 GPU 时间为 unavailable，CPU 时间不能冒充 GPU 时间。

M0 能力探针至少实际创建目标纹理、深度纹理、基础 pipeline、UI renderer，执行一帧并读回已知色块。仅成功枚举 adapter 不足以证明整条管线可用。

#### 3.2 设备和 Surface 状态

设备状态为 `Uninitialized → Ready → Recovering → Ready|Failed`。Surface 另有 `Unavailable`、`Configured`、`Suspended`，其失效不等于 Device 丢失。

| 事件 | 必须行为 |
| --- | --- |
| 零宽或零高、最小化 | 暂停 surface acquire/present，保留逻辑副本；不 configure 0×0 目标 |
| resize、DPI 或地图 viewport 变化 | 合并到帧边界处理，增加 target generation，重建对应尺寸目标；事件到像素转换同时更新 |
| surface outdated | 根据当前非零尺寸重新 configure；失效帧不标呈现成功 |
| surface lost | 重建 Surface，再查询能力并按当前非零尺寸 configure；Device 仍有效时保留其资源，重建失败才进入更高层恢复 |
| surface timeout | 当前帧记录跳过；窗口仍响应；连续异常向上报告，不无限忙循环 |
| device loss | 停止旧提交，所有未完成 capture 标失败，device epoch 增加，使用 CPU cooked 数据重建资源 |
| 内存不足或反复恢复失败 | 结束图形运行并返回结构化诊断；不无限重试分配 |

上述 surface 状态遵循 wgpu 30 的 `CurrentSurfaceTexture`：Suboptimal 可使用当前纹理，但在释放当前 SurfaceTexture 后重新 configure；Occluded 跳过当前窗口帧；Validation 记录对应错误，不当作普通 timeout。任何 configure 都先确保旧 SurfaceTexture 已释放，避免重配时仍持有旧纹理。[R-S9]

首版 device recovery 至多自动尝试一次完整重建；失败进入 Failed，保留报告并允许用户重新启动。恢复后所有 GPU 句柄失效，UI 字体纹理亦重新上传。后端 session 不必因为 GPU 重建而改变；若网络期间已断线，按协议单独同步。模拟 device loss 只验证恢复状态机，不能冒充真实驱动丢失测试。

### 4 资源系统

#### 4.1 CPU identity 和 GPU handle

CPU 资产键包含 asset ID、源与依赖 hash、importer version 和 cooked artifact hash。GPU 键还包含 device epoch、用途（例如 base color 与 normal）和格式/采样要求。同一图像用于 sRGB 色彩与线性法线时不能错误复用同一解释方式的 view。

GPU 句柄采用类型明确的 `Handle<T> {slot:u32,generation:u32,device_epoch:u64}`。资源表中的 slot 复用必须增加 generation；整设备重建增加 epoch。读取失效句柄返回诊断或开发占位，不能落到新对象。generation 即将溢出时退役该 slot，不让旧句柄重新有效。

资源状态与 02 统一：CPU 阶段 `Registered → Validating/Cooking → CpuReady`，GPU 阶段 `Queued → Uploading → GpuReady`，任何阶段可进入 Failed。`GpuReady` 至少表示资源与需要的 pipeline 已创建验证、对应上传已排在使用它的提交之前；截图 Ready 还需目标帧完成。GPU resource readiness 与后端同步 Ready 分别记录。

#### 4.2 生命周期与上传

首版使用共享资源表与引用计数，static mesh/material/texture 按 cooked identity 共享。使用 `Queue::write_buffer` 等受检查上传路径，不先实现定制显存分配器。动态数据预留容量、几何增长，更新实际变化区间，不每帧重新分配所有 buffer。

记录每个 frame 保留的资源引用以及相关 submission。旧资源可从未来可见表中移除，但在引用它的编码/提交尚未结束时，不主动 destroy 或复用其底层存储；让 wgpu 引用与自有退役队列协同保持生命期。Staging 读回 buffer 完成映射、复制并 unmap 后才能返回池；“固定过两帧”不是安全完成证据。

必须限制待上传字节、cook 任务数与 readback 请求数。满载时返回 busy/排队状态，不能因 Agent 连续 capture 把所有显存耗尽。具体预算由测试环境配置记录，不改变游戏协议队列的合同。

#### 4.3 热重载事务

资产或 WGSL 修改产生 candidate generation：CPU 解析与 lint → 创建候选资源/pipeline → error scope 返回无错误 → 在帧边界整体切换。失败保留上一个有效 generation，并报告源文件、行列（可得时）、shader entry point、layout signature 与失败阶段。

切换必须检查当前 scene generation 和资源期待 hash，已取消任务不能重新挂回删除的对象。编译错误后的默认回退是旧有效版本；首次加载失败时开发模式用明确占位，正式测试失败。测试 runner 不允许自动修改 shader 或降低 profile 来“恢复”截图通过。

### 5 CPU 与 WGSL 内存合同

WGSL 对 host-shareable 类型有具体对齐与尺寸规则；Rust `repr(C)` 和 `bytemuck::Pod` 本身不能证明 shader 布局一致。[R-S2] 首版使用显式数组和 padding，避免 Rust bool、平台 usize、裸 Vec3 被直接传入 GPU。

初始布局固定如下，所有矩阵为列主序，类型都是 f32/u32；表中的 offset 和 size 为字节。变更必须增加内部 layout version 并使 pipeline/cache 失效。

| Buffer 类型 | 字段与偏移 | 总 stride |
| --- | --- | --- |
| `CameraGpu` | view_proj mat4@0；inverse_view_proj mat4@64；camera_world vec4@128；viewport vec4@144 | 160 |
| `ObjectGpu` | world mat4@0；normal 三个带 padding 的 vec4 列@64/80/96；索引/flags uvec4@112 | 128 |
| `MaterialGpu` | base_color vec4@0；emissive_xyz/roughness vec4@16；metallic/normal_scale/ao_strength/cutoff vec4@32；flags uvec4@48 | 64 |
| `JointGpu` | mesh-local joint matrix mat4@0 | 64 |

Object flags 的四项为 material index、skin joint offset、skin joint count、feature bits；stable view/object ID 不直接编码成字符串进 GPU。Camera viewport 包含地图 viewport 的 physical width、height、inverse width、inverse height，完整窗口/地图偏移另在 client 输入合同中保存。

首版 group0 放相机/灯光/阴影，group1 放材质和纹理，group2 放对象与 joint 数据。实际 bind layout 的 `min_binding_size`、storage/uniform 类型、visibility 和数量必须与 WGSL 一致。动态 uniform offset 使用设备 limits 中的对齐要求；不把上述 160 字节直接当作动态 offset 步长。

M0/M2 应建立 CPU size/offset 测试、WGSL parse/validate、bind layout 实际创建，以及 GPU sentinel compute/readback：写入可区分值，读取每个字段和矩阵元素，再对照 CPU 期望。只在 Rust 侧检查 `size_of` 不能发现 shader 读取了错误 offset。

### 6 逐帧 pass 和颜色合同

#### 6.1 目标与顺序

无论窗口还是离屏，先渲染到 AGF 自己的纹理，再选择末端输出。默认固定 pass 顺序：

1. CPU 提取、动画 pose、draw list、上传与 UI texture 更新。
2. 3D directional shadow pass（环境启用时）。
3. Scene pass：2D 有序 sprite/tile（关闭深度测试/写入），或 3D opaque/mask 后 transparent；其世界片元按 visibility grid 应用迷雾。
4. 世界 overlay：路径、范围、选择环、浮字所需几何；遵守固定遮挡策略。
5. Resolve（如果 MSAA）与显示转换，得到 final_sdr。
6. egui UI pass，覆盖在 final_sdr 上。
7. 可选 capture copy；可选 Surface present pass；提交和异步完成跟踪。

初版不强制深度 prepass，也不建立通用 frame graph。每个 pass 明确读写资源和 load/store 行为；禁止同一个 pass 在未定义读写关系下采样自己的 color attachment。新增 pass 要提交资源关系和测试，不能直接插到列表任意位置。

| 目标 | 格式/含义 | 约束 |
| --- | --- | --- |
| `scene_color` | `Rgba16Float`，线性场景颜色 | sample count 由 profile 固定；需要时 resolve 到同格式单采样纹理 |
| `scene_depth` | `Depth32Float`，0..1 普通深度 | clear=1，opaque/mask compare=Less，写深度；透明不写 |
| `shadow_depth` | `Depth32Float`，单采样 | 非户外场景为单层 2048²（同一深度数组的第 0 层，整场景拟合）；户外世界为 4 级联 × 2048² 深度数组（见 8.3a）；不与主深度复用 |
| `final_sdr` | `Rgba8Unorm`，内容字节已按 sRGB 编码 | 单采样；RENDER_ATTACHMENT、TEXTURE_BINDING、COPY_SRC；截图取这里 |

#### 6.2 线性场景和 gamma UI

颜色图像 base color/emissive 使用 sRGB view 采样，结果为线性；法线、metallic、roughness、AO 和 alpha 为线性数据。`#RRGGBB`、tint 和环境 clear_rgb 按作者 sRGB 色值解释，进场景时转换成线性；glTF factor 已为线性，不能再 decode。Alpha 不执行 sRGB 转换。

3D 场景在线性空间求光照、透明混合；2D 世界 sprite 同样在线性空间混合。3D 固定显示曲线为每通道 `mapped=x/(1+x)`（x=max(0,linear_scene)，曝光乘数初始为 1）；2D 为 clamp 到 [0,1]，不套 3D tone map。随后使用标准分段 sRGB 编码函数，写入 **非 sRGB** final_sdr，避免硬件再编码一次。

egui-wgpu 官方 Renderer 优先接受 Rgba8Unorm/Bgra8Unorm 的 gamma 目标。[R-S3] 因此 UI 按其自身 premultiplied/gamma 混合约定直接画到 final_sdr；不要把线性世界 sprite 的 blend/纹理规则复制给 egui。截图验证分别检查世界色块与 UI 色块。

如果 Surface view 是 `*Srgb`，末端 present shader 对 final_sdr 的已编码颜色先做 sRGB decode，再交给 Surface 的硬件 sRGB encode；如果 Surface view 是 Unorm，则直接输出已编码颜色。HDR/广色域输出不在首版基线，Surface 选择 SDR/sRGB gamut。这样截图字节和呈现输入具有同一色彩语义；操作系统显示器色彩管理不由 screenshot hash 代表。

解析色块 `linear_gray_patch` 与 `alpha_overlap_patch` 固定走 2D 显示转换路径：线性 0.5 灰对应约 188 的 sRGB8；红色 alpha=0.5 覆盖不透明蓝色得到线性 (0.5,0,0.5)，对应约 (188,0,188)。它们不经过 3D Reinhard 曲线。

截取的 PNG 标记 sRGB，RGB 保留正确字节；普通完整窗口 capture 最终 alpha 为 1。2D `asset preview` 必须另输出透明 PNG：scene_color 以 (0,0,0,0) 清屏，沿用世界 sprite 的线性预乘混合，显示转换先对 alpha>0 的 RGB 反预乘，再做 sRGB encode，PNG 保存 straight RGBA；alpha=0 时 RGB 固定为 0。该预览不绘制 UI，深浅背景对照图另行合成。透明预览与普通窗口 capture 是同一 renderer 的显式输出模式，不能通过抠除某种背景色制造透明。

### 7 2D 绘制与拾取

#### 7.1 有序队列与批次

2D 绘制键为 `(layer,anchor_v,stable_view_id,subitem_index)`，按从后到前执行；静态 ground chunk 在所属层先排。相同位置不以 hash map 遍历或加载完成先后决定顺序。对象当前状态的旋转、tint、frame 和 pivot 在 CPU 提取阶段确定。

Sprite shader 采样 straight-alpha 源颜色，在线性空间乘 tint，再在输出时转为 premultiplied RGB；混合为 color `(One, OneMinusSrcAlpha)`，alpha 同样使用可合成的 premultiplied 规则。不得同时在 cook 和 shader 各做一次 premultiply。透明像素的 RGB 边缘扩展与 alpha 保持分开，不修改点击 alpha。

优化路径只合并绘制队列中相邻且纹理/采样器、blend、shader、scissor 等完全兼容的项。跨透明排序边界不能因使用同一 atlas 而合批重排。Tilemap 按 32×32 chunk 保存稳定绘制项，Tiled flags 在 CPU cook 统一解码；空格不产生 quad。

#### 7.2 CPU 参考拾取

输入统一为相对于地图 viewport 的 physical pixel；先处理 UI capture、DPI 和 viewport offset，再逆投影为地图位置。不要让 testkit 直接选择 object ID 后就声称鼠标路径通过。

Proxy 命中使用 04 中明确的 map-unit shape/offset。2D 候选按绘制逆序处理：`passthrough` 不阻挡，`block` 终止继续寻找，`target` 选中对应逻辑对象。Alpha picking 使用源图当前 frame 的 texel alpha、正确 UV/翻转和边界，阈值读取 content 中必填的 `pick.alpha_threshold`（[0,1]，例如 0.1）；代理不参与图形 Sfit 的重复缩放。目标集合先做 observer visibility 过滤。

原始 pointer press、move、release、drag 阈值和 UI focus 路径需要独立用例。用于测试的语义 select 是调试便利 API，只证明选择状态，不能替代端到端鼠标验收。

### 8 3D 渲染与动画

#### 8.1 投影、面向和深度

采用右手世界、+Y 上、地图 +v 对应 +Z。view/projection 使用与 wgpu 0..1 深度一致的数学函数；禁止把 OpenGL 的 -1..1 projection 直接上传。顶点 front face 固定为 CCW，正 determinant opaque/mask 默认背面剔除；负 determinant 静态节点应翻转 front-face variant 或 cook 后调整，双面材质不剔除。Normal 使用 inverse-transpose；tangent handedness 处理 determinant 符号。

使用近/远平面、非对称轴标、相机旋转和负 determinant 测试；单个默认立方体不足以覆盖这些错误。CPU 投影/逆投影和拾取射线使用相同已解析相机矩阵，但测试 oracle 必须另用解析点或独立公式验证，以免两个错误函数互相抵消。

#### 8.2 材质和灯光公式

首版 metallic-roughness 正向材质使用 GGX NDF、Schlick Fresnel 和 Smith-Schlick 近似遮蔽，固定 epsilon。令 roughness `r=max(0.045,input_r)`、`a=r²`，`NoV/NoL/NoH/VoH` 均为对应方向点积在 [0,1] 的值：

- `F0=mix(vec3(0.04),base_color,metallic)`，`F=F0+(1-F0)*(1-VoH)^5`。
- `D=a² / (π * (NoH²*(a²-1)+1)²)`。
- `k=(r+1)²/8`，`G1(x)=x/(x*(1-k)+k)`，`G=G1(NoV)*G1(NoL)`。
- `specular=D*G*F/max(4*NoV*NoL,1e-5)`。
- `diffuse=(1-F)*(1-metallic)*base_color/π`。

直接光为 `(diffuse+specular)*E_dir*NoL*shadow`。本版显示归一化固定 `E_dir=sun_illuminance_lux/10000`，环境项为 `(ambient_brightness/1000)*base_color*(1-metallic)*AO`；加上线性 emissive 后送入显示转换。这是 AGF 的基础画面归一化，不声称完整物理摄影曝光或环境光积分。没有 IBL 时金属在缺少直接光的方向会暗，后续 IBL 实验必须单独版本化。清空色不经过灯光，只按显示路线转换。

glTF metallic 取纹理 B、roughness 取 G、AO 取 R；factor 相乘，缺失纹理按白或指定中性值。Normal texture 映射到 [-1,1]，X/Y 乘 normalScale 后规范化，使用固定 tangent basis。没有有效 UV 却引用纹理、法线贴图缺有效 tangent 等问题在 cook 阶段解决或失败；不把黑模型留给玩家猜测。[R-S4]

`KHR_materials_unlit` 使用线性 base color/tint，加其定义允许的 alpha 路径，不进行 PBR 光照。它与 2D 的共同颜色测试可用于发现 sRGB 双重变换。

#### 8.3 阴影和透明

单方向光、单正交 shadow map（2026-11-24 起为 2048²，即级联深度数组第 0 层；采样改为线性比较 + 3×3 tent PCF），单采样。使用当前可见 caster/receiver world bounds 的 light-space union（包括地图 ground），四周扩展一个 map unit；近远平面包围该 union，中心对齐 shadow texel，空场景采用地面 bounds。方向由 environment 的 sun yaw/pitch 决定；至少验证太阳方位与阴影相反方向。

Shadow depth clear=1，比较 LessEqual；接收端使用固定 3×3 PCF、normal bias 0.005 map unit，depth bias 的初值为 constant=2、slope_scale=2、clamp=0。偏移、PCF 和范围进入 profile fingerprint；改动必须重建基线。实现报告要给出实际光矩阵和 light bounds，便于诊断 acne、peter-panning 与范围裁切。有界场景（如地牢）仍用上述单张整场景阴影图；户外世界改用 8.3a 的级联阴影。

Opaque 与 alpha-mask 写深度；mask 按 glTF alphaCutoff 判定，主 pass、shadow pass 必须用同一 alpha 纹理/阈值。Blend 材质按相机空间深度从远到近、stable ID 打破平局，读深度、不写深度，采用线性 premultiplied 混合；首版 blend 不投射半透明阴影。交叉透明面不能由简单排序完全正确解决，该限制在 asset lint/文档中说明，未来 OIT 可独立实验。

迷雾使用不带 mip 的整数 grid texture，cell flags 区分未探索、已探索未可见和当前可见。`visibility.mode=all` 跳过该项；grid 原点、cell_size 和宽高来自协议状态。世界位置转换回 map 坐标后用 floor 定位，边界外视为未探索。参考 profile 的未探索 RGB 为线性黑，已探索未可见把线性世界 RGB 乘 0.25，当前可见不变；遮罩在 tone map 之前应用，UI 不被遮罩。该效果只隐藏公开地图细节，后端仍必须不下发观察者无权知道的动态事实。Overlay 和 proxy 创建必须使用相同 visibility 策略，不让路径提示泄漏隐藏对象。

#### 8.4 动画采样和 skin

CPU 保存 node 层级、rest TRS、clip channel、时间采样和 skin joint 列表。每帧动画时间由 presentation clock 给出，测试使用整数 tick；网络 wall clock 不直接推进 clip。没有动画 channel 的属性维持 rest pose。STEP/LINEAR/CUBICSPLINE 实现均有小型解析夹具，四元数按合法插值规则规范化；一次性动画和 fallback 不修改 ViewStore。

对 mesh node，设其 asset-space 全局矩阵为 `Gmesh`、第 j 个 joint 为 `Gjoint[j]`、inverse bind 为 `IB[j]`。上传 mesh-local joint matrix：

`J[j] = inverse(Gmesh) * Gjoint[j] * IB[j]`。

顶点位置为 `Mwrapper * Gmesh * Σ(weight[j]*J[j]) * source_position`。不能既把 joint 变到 world space，又在 vertex shader 重复乘对象 world。省略 inverse bind 时使用 identity；joint 顺序严格按 skin.joints，不能按节点名称重新排序。[R-S5]

首版拒绝 skin 的非均匀/负尺度，蒙皮 normal 采用相同权重混合 joint 的 3×3 旋转/均匀尺度部分，经过对象 normal matrix 后规范化；CPU 参考按同一明确定义计算。该近似与 LBS 的局限在变形压力夹具中保留，不声称有高质量体积保持。动态 skin bounds 采用保守联合：cook 为每个 joint 保存其非零权重顶点的 bind-space AABB；逐帧将各 AABB 的角点按对应 joint 与 world 变换，再取 union。非负归一化 LBS 权重保证顶点位于这些变换结果的凸包内，因此可用该 union 包围；不能仅测试三个抽样时刻便声称整个 clip bounds 保守。暂未实现该 bounds 的 skin 不做视锥裁剪，shadow bounds 采用全部 joint 变换后的整 mesh bind AABB union 作较宽回退，避免 bind-pose AABB 把动作或阴影裁掉。

#### 8.5 3D 拾取及可选 GPU ID

默认 CPU ray 对 box/capsule 代理相交；选择最近可交互命中，按 `target/block/passthrough` 和稳定 ID 决定，不依赖 mesh triangle 遍历顺序。地面输入由射线与声明地图平面相交，平行、相机后方或 bounds 外结果明确为无命中。

GPU ID picking 只作为额外执行路径：同帧生成稳定的 draw-ID→view/object 映射，ID=0 为空；readback 必须携带 frame ID、scene generation、revision、相机/viewport hash。返回时若对象已删除、scene 已切换或输入对应版本已失效，不提交旧目标。由于 proxy 与真实像素命中语义不同，实验必须显式声明按代理或按可见 mesh 取 ID，不能无声替换生产默认语义。

#### 8.3a 户外世界渲染路径

以下仅用于挂载 `OutdoorScene` 的户外世界；有界场景保持上文路径。

- **纹理过滤**：所有材质/模型纹理上传时在 CPU 构建完整 mip 链（sRGB 在线性光下平均，法线贴图平均后重新规范化），采样为三线性 + 16x 各向异性；nearest（像素风）材质不做缩小过滤。代码在 `crates/agf-render/src/mips.rs`、`models.rs`。
- **级联阴影**：4 级联 × 2048² 深度数组；practical 分割、包围球拟合、texel 对齐，采样为 3×3 tent 的双线性比较，级联间混合，按级联裁剪 caster。代码在 `lighting.rs`、`lighting.wgsl`。
- **地形层**：`OutdoorScene.terrain_layers` 含 5 层（草/路/沙/林/岩），1024² 2D 数组纹理带 mip。地面层用 XZ 平面采样，并以旋转的第二次采样去平铺；岩石在陡坡用三平面 + whiteout 法线（修复旧悬崖拉伸）；层间按高度混合，并有宏观变化。未绑定层时保留程序化生物群系。代码在 `outdoor.rs`、`outdoor.wgsl`（`terrain_layered`）。
- **植被材质路径**：`Material.foliage` 标记双面、顶点着色器风动（帧 uniform 在 group 0，使阴影 caster 同步摆动）、太阳透射，以及 4x MSAA 下的 alpha-to-coverage。
- **太阳色与散射雾**：`Atmosphere.sun_color`、`sun_inscatter`（朝向太阳的太阳色雾）；地形/水/模型共用同一雾模型（村落预设把户外空气雾设为 0）；天空在不透明几何之后绘制。
- **AgX**：`PostFx.agx` 保持既有 AgX/ACES 选择；户外预设的 Filament AgX look 由世界数据显式启用（见 §8.3l）。
- **统一世界编码器**：`crates/agf-render/src/lib.rs` 中原先重复的世界编码合并为一个 `encode_world_into_linear`，`draw` 与 `draw_rge_ui` 共用。
- **分块地形（CDLOD）**：`OutdoorScene.heightfield: Option<Arc<TerrainHeightfield>>`（边长、分辨率、最小角世界 XZ、`R32Float` 高度，可选远景环 `far_ring`，以近场中心为中心）。存在时替代三角网格地形绘制与投影。一个 32×32 网格实例化到 CPU 每帧四叉树选出的节点：节点尺寸逐级减半、LOD 距离逐级加倍（`TerrainLod.range_factor` 默认 5，低于约 4.5 时单测可测出裂缝），按节点 min/max 高度金字塔做视锥剔除；顶点着色器 `textureLoad` 手工双线性采样高度，并按 CDLOD 规则把奇数顶点形变到偶数邻点，相邻级别无裂缝（`terrain_chunks.rs` 单测在 CPU 上逐条共享边验证）。法线由 CPU 预计算为 `Rgba8Snorm` 纹理，片元逐像素采样。远景环用同一路径、自己的纹理：近场范围（内缩一个远景 texel 形成重叠）内 discard，外缘按半径淡入天空并在末端丢弃（只有与洞或外缘相交的补丁走带 discard 的着色器，见 §8.3d）；有远景环时天空 shader 的绘制山脉层关闭。片元与网格地形共用 `terrain_shade`（扫描层或程序化），没有逐顶点权重时用通用规则（`TerrainSurfaceRule`：水面以上一定高度内为沙，陡坡为岩，其余为草）。阴影：每个级联按其光视锥独立选节点，默认粗一级（`shadow_lod_shift=1`）。调试计数 `Renderer::terrain_chunk_stats()`。代码在 `terrain_chunks.rs`、`terrain_chunks.wgsl`。
- **作者网格地形洞（`TerrainHeightfield.mesh_hole`）**：给出 XZ 矩形时，近场在矩形内 discard（选点跳过完全落在洞内的节点，片元用与远景环相同的切洞着色器），场景自带的三角网格地形（`OutdoorScene.terrain_vertices`）照常绘制、投影、进预通道，与分块地形并存；未设置时仍按上文由分块地形替代网格地形。洞内高度应跟随网格（世界构建器在边缘 8 格内取精确高度、更里面下沉 3 m，避免隐藏的高度场给网格投影）。
- **积雪规则（`TerrainSurfaceRule.snow`）**：分块地形（近场与远景环）按高度（起始高度 + 过渡带，噪声抖动雪线）和坡度（法线 Y 区间）混入雪（数据给反照率），粗糙度提到 0.6、法线向几何法线收 60%。默认无雪。分块地形的岩石层另按视距（25–250 m）混入约 11 倍大的三平面平铺，减轻公里尺度山体上的扫描重复（只作用于分块地形，网格地形逐位不变）。
- **空气透视（`Atmosphere.aerial: AerialPerspective`，默认关闭）**：在 `apply_atmosphere` 的高度雾之后，对视线做单次散射：Rayleigh（每通道 β，海平面 5.8/13.5/33.1 ×10⁻⁶ m⁻¹ 乘倍率）+ Mie（灰色 β），密度按 `exp(-(y - 参考高度)/H)` 指数衰减，直线路径的密度加权长度用闭式 `len·ρ(y0)·(1-e^{-Δy/H})/(Δy/H)`；`T = exp(-(βR·LR + βM·LM))`，`颜色·T + 内散射·(1-T)`，内散射按两种介质光学厚度加权：Rayleigh 取天空低空颜色（世界构建器用预设的地平线/天顶色按天空 shader 的 0.62 缩放求得，远山因此融进其后的天空），Mie 取更亮更灰的地平线色并加太阳色 × 归一化 Henyey-Greenstein 相函数（朝太阳的光晕）。地形（近场与远景环）、模型、叶卡、草、水都经 `apply_atmosphere`，天空本身不加。关闭时着色逐位不变（GPU 测试覆盖）；远处偏蓝、对比降低由 `tests/aerial_perspective_gpu.rs` 验证。
- **远视距深度**：深度约定不变（`Depth32Float`、0..1、LessEqual、非反向 Z）。30 km 远平面配 near ≥ 1 m：20 km 处的深度分辨率约数十米量级，远山之间相距公里级，不产生可见 z-fighting；近场与远景环靠 discard 分区而不是共面重叠。near 更小（如 0.2 m）时远处误差按 1/near 放大，届时再评估反向 Z。
- **pass 剖析与消融**：`Renderer::profile_skip` 可跳过指定 pass，`Renderer::terrain_profile_skip` 做地形细分消融（§8.3d）；`agf scene-gate` 以连续吞吐 + 消融给出分 pass 耗时。耗时在 GPU 被其他进程占用时测得，数字只作相对参考；场景质量门禁与流程见 `12-agent-creative-pipeline.md` §6。

世界文件驱动（`agf-world/0.1` → 渲染数据，客户端 `world_builder.rs`）：近场高度由 agf-assets 的噪声 + 侵蚀生成并按参数哈希缓存（`target/world-cache/`，缓存键不含远景环）；远景环由 `terrain_gen::generate_far_ring` 用同一噪声在近场外生成，在 `blend_m` 内从近场边缘高度过渡，并加上按半径从 `mountain_rise_m[0]` 增长到 `[1]` 的山脉噪声层（映射到 `[0, 振幅]`）；随后 `stitch_near_to_ring` 把近场外缘（默认两个远景格）拼到远景环的插值上，网格对齐时接缝误差为 0（单测），不对齐时为厘米级并给出诊断。`terrain.water_level_m` 以下生成水面网格（近场细、远景环粗，作者补丁内由补丁自带水面）。

未实现（下一阶段）：平面水面反射。TAA/TAAU、自动曝光与每镜头 LUT 见 §8.3c（R-5a，默认关闭）。GTAO、接触阴影与天空 IBL 已按 §8.3b 1–4 实现，水面 SSR 与折射按 §8.3b 5 实现（均默认关闭，户外村落预设打开）。旧 SSAO 已移除的结论不变。


#### 8.3b 写实核心（第二批，设计已冻结，见 ADR-018）

1. **预通道**：单采样 `Depth32Float` + `Rg16Float` 视空间法线（八面体编码），与主通道同一相机；不透明模型、alpha 测试叶卡（LOD1 网格）、地形。主通道深度仍由 MSAA 主通道自己写，不复用（MSAA 与单采样不兼容）。
2. **GTAO**：半分辨率，每像素 2 个切片 × 4 步，半径以米为单位（默认 1.5 m），输出 R8 遮蔽 + 时间/空间降噪（4×4 双边模糊，深度权重）后上采样；主通道材质 AO 与它相乘，只作用于环境光项（不压直射光）。
3. **接触阴影**：沿太阳方向在深度缓冲里步进 16 步、最长 0.6 m，乘到直射阴影上，弥补级联阴影的纹素偏移造成的“漂浮”。
4. **天空 IBL**：时段或天空参数变化时，把解析天空（含远山层关闭）渲染到 128² 立方图，预滤波 6 级 GGX 镜面 mip，投影 SH9 漫反射；替换现有两色半球环境光（`Atmosphere.hemi_*` 作为无 IBL 时的回退）。
5. **SSR + 平面回退（水面）**：水面片元在预通道深度里做层次步进反射，失败时回退到天空 IBL；折射按水深偏移采样场景颜色副本。
6. **TAA**：亚像素抖动 + 运动向量（静态场景用相机重投影即可，动画物体先不写运动向量，接受轻微拖影），邻域裁剪；之后 MSAA 可降到 1× 或保留。
7. **自动曝光 + LUT**：亮度直方图（计算或降采样链）→ 平滑曝光；每个镜头可选 3D LUT（数据文件）。

全部参数都是数据（world/scene 描述或 PostFx/Atmosphere 字段），不写村落专用值。

**1–4 实现状态**（`crates/agf-render/src/realism.rs`、`realism.wgsl`、`realism_types.wgsl`）：
- 开关与参数在 `Atmosphere.realism: Realism`（`gtao`、`gtao_radius_m` 默认 1.5、`gtao_intensity`、`gtao_max_distance_m`、`contact_shadows`、`contact_length_m` 默认 0.6、`contact_thickness_m`、`sky_ibl`、`ibl_diffuse`、`ibl_specular`），全部默认关闭；关闭时主通道着色与旧版逐位相同（GPU 测试覆盖）。仅 Diorama 模式生效；IBL 需要 `OutdoorScene` 的解析天空。
- 预通道：需要 GTAO 或接触阴影时，在主通道前画单采样 `Depth32Float` + `Rg16Float` 八面体法线。法线存**世界空间**（偏离上文“视空间”：屏幕空间算法全部用逆 view-projection 在世界空间重建，省掉单独的视矩阵；编码与精度相同）。覆盖：不透明模型（叶卡按材质 cutoff 做 alpha 测试，跳过半透明部件）、原始盒体、网格地形、分块地形近场（远景环不进预通道，超出任何 AO/接触半径）。草与水不进。复用各自顶点着色器，新增 `prepass_fragment` / `terrain_prepass_fs` / `terrain_chunk_prepass_fs`。
- GTAO：半分辨率全屏片元通道，2 切片 × 每侧 4 步（二次分布），XeGTAO 的余弦加权弧积分与距离衰减，4×4 交错噪声；4×4 深度加权模糊；结果纹理 `Rgba16Float`（AO、接触阴影、视深）。主通道片元用 `realism_begin(frag_xy, world)` 按屏幕位置取 4 个半分辨率纹素，双线性 × 深度相似权重上采样（4×MSAA 下按像素中心着色），AO 只乘进 `shade_pbr_ambient`（环境/间接项），模型、地形、草、叶卡共用。
- 接触阴影：与 GTAO 同一通道（半分辨率），沿太阳方向在预通道深度里步进 16 步、最长 `contact_length_m`，厚度容差 `contact_thickness_m`，命中后按射线末段淡出，乘到 `shade_pbr` 的直射阴影项（盒体着色同样）。
- 天空 IBL：天空键（`OutdoorSky` 参数、太阳方向、`Atmosphere.ground_color`、是否有远景环）变化时重烘：解析天空（不含日盘与日冕，太阳是直射光；地平线以下混到 `ground_color`；绘制山脉层按 §8.3a 规则——有远景环时关闭）渲到 128² 源立方图并降采样完整 mip，GGX 预滤波到 6 级 mip（滤波重要性采样，64 样本），计算着色器以 16² mip 投影 SH9（预乘 Â_l/π）。打开后替换两色半球环境光与反射方向的天/地混合；`Atmosphere.hemi_*` 仍是关闭 IBL 时的回退。水面反射改为取预滤波立方图 mip 0（不再逐像素求解析天空）。云随时间漂移不触发重烘。
- 消融：`profile_skip` 64 = 预通道 + GTAO + 接触阴影，128 = IBL 查询（回退半球）；`agf scene-gate` 的 PARTS 已包含这两项，`--skip MASK` 可按掩码出 A/B 截图。

**5 实现状态**（水面 SSR + 折射；`outdoor.rs`、`outdoor.wgsl` 的 `water_fs`、`realism.rs` 的 `SceneCopy`、`lib.rs` 的 `encode_world_into_linear`）：
- 数据在 `OutdoorWater`：`ssr`、`ssr_steps`（默认 28，钳到 4..=64）、`ssr_max_distance_m`（80）、`ssr_thickness_m`（0.6）、`refraction`、`refraction_strength`（0.12 m / 单位法线倾斜 / 米水深，水深上限 2 m）、`absorption`（每米 RGB 消光）、`scatter_color`（深水散射色）。两项默认关闭；关闭时不拆主通道、不分配场景副本，水面着色与旧版逐位相同（GPU 测试覆盖）。
- 场景颜色副本：任一水面效果开启时主通道拆成两段：第一段画地形、不透明模型、草、天空；4×MSAA 时第一段直接 resolve 到副本 mip 0（`Rgba16Float`、4 级 mip，盒式降采样），单采样时用纹理拷贝；第二段 Load 颜色/深度继续画半透明部件、水、VFX，最后 resolve 到 `scene color`。半透明部件不在副本里（不会出现在反射/折射中）。
- 预通道：水面效果开启时即使 GTAO/接触阴影关闭也画预通道（GTAO 不跑）；分块地形此时把远景环也画进预通道（同样的近场洞与外缘裁剪），以便湖面反射远山与折射取到水深。水与草不进预通道。
- SSR：世界空间沿反射方向做二次分布的线性步进（近密远疏），每步投影到屏幕与预通道深度比较，厚度测试为 `ssr_thickness_m + 步长`，命中后 5 次二分细化；按视口边缘、距离（最后 40%）、朝向相机的射线与粗糙度淡出；未命中回退到原有天空反射（开 IBL 时为预滤波立方图，否则解析天空）。步进用的法线朝竖直方向收 60%（完整波浪法线会把命中打散成噪点），回退方向仍用完整法线。偏离 §8.3b 原文“层次步进”：本版为线性 + 二分，没有深度金字塔。
- 折射：按波浪法线 × 水深偏移场景副本采样点；偏移点的深度若在水面之前则退回不偏移。水深来自预通道深度重建的河床点（水面 y − 河床 y），预通道无内容（天空）时退回顶点水深。透射 `T = exp(−absorption × (视线路径 + 竖直水深))`（后者近似阳光下行），颜色 `副本 × T + scatter × 日照 × (1 − T)`，焦散乘 T；岸边泡沫与 alpha 用同一重建水深。折射开启时水面不透明（3 cm 软边），泡沫自己做 0.18 m 边缘淡入。
- 已知限制：副本颜色已含一次雾，水面再加一次（近似，村落雾很淡）；SSR 看不到草（不在预通道）和屏幕外物体；无平面反射回退（成本是整场景再画一次，下一步视需要做低分辨率版）。
- 消融：`profile_skip` 16（水 + VFX）或 64（预通道）同时关闭水面屏幕效果与主通道拆分。

#### 8.3c 时间重建 / 超分阶段（R-5a，见 ADR-019）

一个接口、可插拔后端：输入是渲染分辨率的抖动 HDR 颜色与预通道深度，输出是输出分辨率的 HDR 图，再进后处理。代码在 `crates/agf-render/src/temporal.rs`、`temporal.wgsl`（时间阶段），`grade.rs`、`exposure.wgsl`、`post.rs`/`post.wgsl`（曝光与 LUT）。全部默认关闭；关闭时（含非默认参数）帧逐字节不变（GPU 测试覆盖）。

- **数据**：`Renderer::set_temporal(Temporal)`：`enabled`、`backend`（`Wgsl` 本票；`MetalFx` 为 R-5b、`Dlss` 为 R-5c，本构建不可用时自动回退 WGSL 并在 `TemporalStatus.fallback_reason` 写明）、`render_scale`（钳到 0.5..=1，调校/测试档位 50/59/67/77/100 %）、`history_blend`（历史上限，默认 0.1）、`clip_gamma`（1.25）、`sharpness`（RCAS 0..1，默认 0.35）、`hashed_alpha`、`cut_distance_m`/`cut_angle_deg`（镜头切换判定）、`disocclusion_blend`。世界文件 `render.temporal`（`backend` 含 `off`、`render_scale`、`sharpness`、`history_blend`、`warmup_frames`）与 `render.auto_exposure`；相机 `exposure_bias_ev`、`lut`（相对世界文件的 `.cube`）、`lut_strength`。
- **共享输入**：Halton(2,3) 亚像素抖动只加在写入相机 uniform 的投影上（剔除、半透明排序、级联阴影用未抖动矩阵）；相位数 ≈ 8/scale²（8..32）。渲染比例与输出尺寸分离：世界 HDR/MSAA/深度目标与预通道、GTAO、场景副本按渲染尺寸分配，后处理与 UI 按输出尺寸；纹理 LOD 偏置 `log2(scale)` 经 `RealismGpu.contact.z` 送到模型材质（`textureSampleBias`）和扫描地形层（梯度乘 `2^bias`）。时间阶段开启时总是画预通道（含远景环），其深度用于相机重投影与去遮挡；上一帧深度拷到 `temporal previous depth`。
- **运动向量**：由深度做相机重投影（3×3 最近深度膨胀到前景）。偏离 R-5a 原文“预通道输出逐像素运动向量”：没有单独的速度目标；风动植被、草、风车叶、船等自己运动的物体没有逐物体运动，靠邻域裁剪去拖影（裁剪框随屏幕速度收紧）。逐物体速度要给预通道加第二个颜色目标并让每条顶点路径算上一帧位置（风动需上一帧时间，模型需上一帧变换），列为后续。水与草不进预通道，其重投影用其下的地形深度。
- **WGSL 解析**（TAA 100 %、TAAU < 100 %）：当前估计取离输出像素中心最近的渲染样本（距离按输出像素计），置信权重 `exp(-2 d²)`；历史 alpha 存累计权重（上限 `1/history_blend - 1`），混合系数 = 当前权重 / (累计 + 当前权重)，所以 100 % 时收敛到像素内抖动样本的均值（近似盒式超采样），低于 100 % 时只有落在附近的样本有分量。历史用 5 次双线性的 Catmull-Rom 取样；YCoCg 3×3 均值 ± γσ 与最小/最大取交的盒子做裁剪（Playdead 式向中心裁剪）；按上一帧深度在 2×2 内找同一表面，距离超过 `0.05 m + 3 % × 视距` 判为去遮挡（混合系数至少 `disocclusion_blend`、累计清零）；最终混合按 `1/(1+亮度)` 加权防闪烁；重投影出屏、镜头切换（眼点跳变 > 3 m 或视向变化 > 20°）、显式 `reset_temporal_history()`、尺寸或比例变化时重置历史。之后 RCAS 式锐化（在可逆色调映射域上做，限制 -0.1875 × 强度）写到输出分辨率的 `temporal resolved`，后处理读取它。
- **MSAA 关系**（ADR-019，两案实测见该行与 `docs/research/renders/09-temporal/`）：保留 4× MSAA 主通道 + 时间阶段（植被继续用 alpha-to-coverage）；1× 渲染器时植被改用哈希 alpha（`coverage` 与逐帧交错梯度噪声比较），由时间累积消除，作为可选的低成本路径（当前受既有 1× 植被卡片底色缺陷影响，未采用）。
- **后处理拆分**：超分前 = 主通道光照、雾、空气透视、水面；超分后 = 自动曝光、bloom、色调映射、调色、暗角、LUT、UI（原生分辨率）。
- **自动曝光**：对后处理输入（输出分辨率）每隔约 1/640 尺寸取样做 64 桶 log2 亮度直方图（-14..6 EV，纯黑不计），去掉最暗 `low_fraction`（10 %）与最亮 `1 - high_fraction`（10 %）后求平均对数亮度；目标系数 `key / 平均亮度`（key 默认 0.18，钳到 `2^min_ev..2^max_ev`）；按 `speed_up`/`speed_down` 在对数域指数逼近，`instant` 每帧直接取目标（离线截图用；scene-gate 总是 instant）。系数乘在 bloom 提取和合成的场景亮度上，再乘镜头曝光偏置 `2^exposure_bias_ev`；两者关闭时乘数恰为 1。
- **LUT**：`Lut3d::parse_cube`（`LUT_3D_SIZE`、`DOMAIN_MIN/MAX`、`TITLE`，拒绝 1D），上传为 `Rgba16Float` 3D 纹理（x=R，y=G，z=B），在 sRGB 编码后按纹素中心三线性查表，按 `lut_strength` 混合。数据：`examples/luts/dusk_alley.cube`（低调暖：压暗中间调、压脚、琥珀高光、棕色低饱和暗部）与 `neutral_day.cube`（以中灰为不动点的轻 S 曲线、饱和 +5 %），由 `tools/make_grade_luts.py` 生成。
- **记录**：`Renderer::temporal_status()`（请求/实际后端、回退原因、渲染/输出尺寸、MSAA、哈希 alpha、mip 偏置、抖动相位、历史帧数）。scene-gate 的 `gate.json` 中 `render_profile`（画质设定）与 `temporal.status`（实际执行路径）分开记录，并写每个镜头的 grade 与曝光。`--warmup N`（开启时间阶段默认 32）在每个镜头重置历史后以静止时间先画 N 帧再截图；`--sequence N` 截连续动画帧检查拖影。
- **`draw_rge_ui`**：同一路径；开启时间阶段或自动曝光时不再按场景键缓存视口帧。
- **测试**：`temporal.rs` 单测（Halton 值、抖动居中与覆盖四象限、抖动矩阵精确平移像素、重投影与 CPU 投影一致、静止相机零运动、渲染尺寸与 mip 偏置、镜头切换、后端回退）；`grade.rs` 单测（.cube 解析、恒等 LUT、两份 LUT 的范围/单调/色调）；`tests/temporal_gpu.rs`（1× 渲染器：静态场景 TAA 与 4×4 超采样参考的边缘误差 1.85 vs 无 AA 5.52（8 位均值）；TAAU 67 % 3.49 < 原生无 AA；移开的盒子 8 帧后无残影；亮暗相差 64 倍的同一场景自动曝光后平均亮度差 < 12 %、系数比 ≈ 64、平滑模式逐步逼近；恒等 LUT 逐像素差 ≤ 1；关闭设置逐字节不变；不可用后端回退并报告）。

#### 8.3d 地形性能（P-1）

世界文件路径（rivervale，2560×1440、4×MSAA、TAA 100 %、release、M1 Max）先剖析后改。证据与原始数字在 `docs/research/renders/p1-terrain-perf/`（`p1-terrain-perf.json`、前后图、并排图、远山条纹裁剪）。GPU 始终与用户的 agf-client 窗口（PID 714，未停）和系统进程共用：ioreg 利用率运行前约 23–28 %，部分时段 95–100 %；新旧二进制交替运行，取最好帧与中位数，数字只作相对比较。

**剖析工具**：`agf scene-gate --terrain-ablation [--profile-rounds N]` 在原有 pass 消融之外加地形消融（`Renderer::terrain_profile_skip`，`TERRAIN_*` 常量）：远景环主视图、近场主视图、地形进预通道、远景环进预通道、地形进阴影、远景环进阴影、地形着色换平色，以及着色内部的程序噪声 / 层纹理 / 光照。gate.json 另记中位数边际与 `terrain_chunks`（含走 discard 的补丁数 `cut`）。

**改前边际（ms，7 轮最好帧之差，castle / lakeside；alley 这一轮噪声过大不列）**：天空+地形 14.4 / 16.6，其中地形分层着色 13.9 / 14.7、远景环主视图 6.3 / 7.2、近场主视图 2.3 / 1.2；地形进预通道 0.5 / 0.6（远景环 0.4 / 0.4）、地形阴影 0.2 / 0.5（远景环 0.3 / 0.6）。结论：瓶颈是片元着色，不是几何、LOD、预通道或阴影。原因有二：（1）有作者网格洞时近场、以及整个远景环都用带 `discard` 的管线，Apple TBDR 对这类管线不做隐藏面消除，被房屋、树、近处地形挡住的远山与近场片元都完整着色；（2）分层着色本身重（每层 3 次取样、两层去平铺、岩石三平面 ×2、5 个 fbm4、光照），其中噪声、纹理、光照的单项消融分别约 1.5–4、1.4–3.5、0.5–2.6 ms，其余是寄存器压力。

**改动**（全部通用，无场景常数）：
1. 按补丁分 discard：CPU 选点时判断补丁盒是否与洞矩形相交或超出外缘半径，只有这些补丁（rivervale 主视图约 15 / 125）走 `terrain_far_fs` / `terrain_far_prepass_fs`；其余用无 discard 的 `terrain_chunk_fs`（远景环外缘淡入天空移到这里，对无淡出的场为空操作）。每个场另带 `flags.x` 决定是否取屏幕空间 AO/接触阴影，保持旧行为（只有无洞近场取）。单这一项 castle 30.4 → 22.4 ms、alley 25.5 → 18.0 ms（同一轮）。
2. 按足迹滤波的噪声 `fbm4_filtered(p, fw)`：每个八度在像素足迹从 0.75 到 3 个格点单位时淡到均值 0.5，超过后跳过；区间按 8×8 盒式超采样参考拟合（`tests/noise_filter_gpu.rs`，足迹 ≥ 0.3 时误差都低于点采样，≥ 2 时低于其 60 %，方差随足迹单调下降）；细足迹时与 `fbm4` 逐位相同。用于宏观变化、干斑、去平铺遮罩、雪线抖动。
3. 按 LOD 取层：地面层每像素覆盖 0.25–0.5 个平铺时淡到该层末级 mip 均值（两次取样、不取法线贴图），完全淡出后不取纹理；去平铺遮罩饱和为 0 或 1 时只取用到的那一次；三平面权重 < 2 % 的投影不取样（其余重归一）；岩石过 250 m 只取大平铺；干斑只在草/林地权重 > 0 时算；雪线噪声在高度或坡度上不可能生效时跳过。
4. 远山条纹：岩石大平铺（约 70 m）在 10–16 km 外每块只占 ~10 px，扫描图的水平层理重复成整面山的横纹（旧图 07/11 轮可见）。在每块 30 → 12 px 之间淡到层均值（法线用几何法线），条纹消失；该区域竖直梯度均值减半（见 json）。这是本票唯一有意的画面变化。
5. 五层采样改为具名变量（去掉动态下标数组），结果与改前在无 TAA 截图下逐像素平均差 < 0.01。

**未改及原因**：LOD 范围（`range_factor` 5 已接近 4.5 的裂缝下限，近场主视图几何 < 2 ms）、远景环视平线/遮挡剔除（隐藏面消除恢复后被挡的远景环只剩顶点成本）、阴影级联里跳过远景环（远景环阴影 ≤ 0.7 ms，且低太阳时远山可能真的遮住村落）、预通道里的远景环（≤ 0.7 ms，水面 SSR 与 TAA 重投影需要）。为远处补丁另编一条精简管线（覆盖常量）实测无可测收益，已放弃。

**改后**：交替测量的最好帧 alley 22.9 → 17.2 ms、castle 29.7 → 19.4 ms、lakeside 35.2 → 24.8 ms（中位数 31.9 → 21.0、34.0 → 24.7、37.1 → 27.2）；TAAU 67 % 为 16.2 → 12.9、20.5 → 16.5、25.0 → 19.7 ms。目标“GPU 空闲下三个英雄镜头稳定低于 16.6 ms”在本机共用 GPU 时未达到；改后天空+地形边际约 3–6 ms（两轮合并的最好帧；这两轮利用率在 23–100 % 间波动，边际噪声约 ±2 ms），剩余主要是模型、预通道+GTAO、阴影（主要是模型投影）与水面，不在本票范围。画面（8 位平均绝对差，TAA 截图 / 无 TAA 截图）：alley 0.009 / 0.003、castle 0.27 / 0.25、lakeside 0.05 / 0.02，无像素差超过 16；变化集中在远山（条纹去除）与城堡崖面三平面权重细节。注意：同一二进制两次进程的 TAA 截图偶尔会整体相差约 1.4（时间历史的进程间不确定性，与本票无关），对比以无 TAA 截图为准。

#### 8.3e 表面风化与投影贴花（P-2）

数据驱动的通用能力：世界文件 `weathering`、`decals`（字段见 12 §6.3）→ 客户端 `world_surface.rs` → `Renderer::set_surface(Surface)`。默认全关；`Surface::default()` 时材质着色器在 `surface_shade` 第一行返回，帧逐字节不变（GPU 测试覆盖）。代码：`crates/agf-render/src/surface.rs`、`surface.wgsl`、`surface_types.wgsl`、`decal_tiles.wgsl`；CPU 侧 `crates/agf-assets/src/surface.rs`（数据、图集、确定性摆放）。

**接入点**：模型（`model.wgsl`，不透明、非植被、金属度 ≤ 0.5）、原始盒体（`scene.wgsl`）、地形（`outdoor.wgsl` 的 `terrain_layered` 与 `terrain_procedural`，网格地形与分块近场共用）都在光照前调用同一个 `surface_shade(state, world, n_geom, frag, dpx, dpy, receiver, base_y, ao, road_weight)`（地形传入道路层权重 `w1`/`bw.y`，模型传 `1.0`），修改反照率 / 粗糙度 / 法线。草、水、叶卡、半透明部件不接收。资源在光照绑定组 11–16（表面 uniform、贴花盒体 storage、瓦片列表 storage、图集两张 2D 数组纹理、采样器），因此所有材质路径共用，无新增绑定组。

**投影贴花**（ADR-018 前向 + 薄预通道）：
- 盒体：中心、三根正交轴（X = 图像 u，Y = 图像上，Z = 投影轴、指向接收面外）、半尺寸；图集层、色调、不透明度、混合（`alpha` 插值 / `multiply` 乘）、法线夹角淡出、视距淡出、粗糙度权重、法线权重、湿度、边缘淡出（`edge_fade > 0.002` 时用世界空间多频噪声在盒边内侵蚀，地面贴花双向侵蚀、墙面贴花上缘不规则蠕变，避免矩形/平直带轮廓；`edge_fade = 0` 保留精确盒体供覆盖率测试）、接收者位（地形 1 / 模型 2）、`road_only` 位（`road_edge` 锚点自动启用，在地形上按 `road_weight` 淡出，不越界到草地）。`multiply` 混合对单片与累计暗化设下限（0.36），防止暮光石基座压成纯黑带。GPU 记录 128 B（`DecalGpu`）。
- 图集：2D 纹理数组（每个条目一层，避免 mip 串色），`albedo` = sRGB 色 + 线性 alpha，`aux` = 法线 XY + 粗糙度 + 粗糙度权重，CPU 生成完整 mip 链，采样为夹边三线性 + 16× 各向异性，按世界坐标对盒体轴的投影显式求梯度（`textureSampleGrad`）；粗糙度与法线权重均为 0 时跳过 `decal_aux` 采样。
- 每帧：CPU 按视锥、视距淡出终点与最小屏幕尺寸（投影直径 < 8 px 剔除）裁剪（保持数据顺序，最多 `MAX_VISIBLE_DECALS` = 4096）；预通道之后一个计算通道把可见盒体按 16×16 像素瓦片分箱：瓦片内预通道深度的最小/最大值确定一个视锥切片，切片 8 个角变换到盒体局部坐标后取包围盒与单位盒相交（保守）；按可见列表位图（原子或，顺序无关）取前 15 个（`MAX_DECALS_PER_TILE = 15`，`DECAL_TILE_STRIDE = 16`）写入瓦片列表——结果确定、与线程调度无关。主通道片元读自己瓦片的列表，跳过贡献 < 0.015 或累计不透明度 ≥ 0.92 后的贴花。`Renderer::read_decal_overlap()` 提供每瓦片与逐像素精确重叠诊断（写入 `gate.json`）。
- **成本上限的选择**：瓦片列表（不是簇、不是逐绘制列表）。理由：贴花几乎都贴在不透明表面上，预通道深度已经给出每个瓦片真实可见的深度范围，二维瓦片 + 深度范围就能把每像素候选压到个位数，不需要三维簇的深度切分；逐绘制列表对地形这种一次绘制覆盖整屏的接收者无效。每像素最坏 15 次盒体测试（瓦片上限），瓦片构建为 O(瓦片数 × 可见贴花数 / 256)。深度跨度很大的瓦片（前景墙 + 远山）切片很长，可能把上限占满，按数据顺序截断（规则在前、显式在后），见下方缺口。
- 需要预通道：有贴花时即使 GTAO/接触阴影关闭也画预通道（与水面屏幕效果同一路径）。

**风化**（材质参数，按接收者位生效）：
- 污垢：`strength` × max(高度项, 曲率凹陷项, 遮蔽项) × 噪声；高度项按片元相对物体底部（模型实例包围盒底，`m[3].y`）的高度在 `height_m` 内衰减；凹陷项来自预通道法线曲率（GTAO 通道在半分辨率下沿 ±x/±y 取约 0.12 m 外的邻点，`-(Δn·Δp)/|Δp|` 的均值，写入 AO 纹理 alpha 并随双边模糊、深度感知上采样，`RealismGpu.flags.w`）；遮蔽项为 `1 - 材质 AO × 屏幕 AO`。效果为去饱和后乘颜色。
- 苔藓：几何法线 Y 高于 `cos(max_slope_deg)` 的朝上面，世界坐标三八度值噪声按 `coverage` 阈值（凹陷处更易），反照率换为苔藓色、粗糙度提高、法线向几何法线收。
- 湿度：`amount` 全局（反照率 ×(1 − 0.36·湿度)、粗糙度 ×(1 − 0.55·湿度)）；积水：几何法线 Y 高于 `cos(puddle_max_slope_deg)` 的平地上，地形接收者按 `road_weight` 限定在道路/裸地（草地不再出镜面积水），世界 XZ 噪声高于 `1 − puddle_coverage` 处反照率 ×0.45、粗糙度 0.05、法线取几何法线，边缘一圈湿润。贴花也可写湿度（泥、潮痕）。
- 所有噪声按像素足迹淡到均值（同 §8.3d 的滤波原则）。

**灰泥变化**（CPU，建筑风格数据）：`buildings[].style.plaster_tint_jitter`（每栋一个亮度/冷暖色调）与 `plaster_wall_variation`（每个灰泥部件取四个变体之一），由风格 `seed` 决定，只改材质基色因子；扫描材质绑定（`scanned_materials::bind_part`）从此保留配方基色因子（预设恒为 1，无变化）。

**视差遮蔽映射（D-1，默认关闭）**：`Weathering.parallax`（`scale_m` 默认 `0.0` 即关闭、`fade_m`、`steps` 2..=16），世界文件 `weathering.parallax`。`fetch_pbr_assets.py --update-height` 支持为声明 `"height": true` 的 Poly Haven 套件按需抓取并 SHA-256 锁定 `Displacement` 高度图（首套 `cobble` / `cobblestone_floor_04`，目录与哈希锁在 `sources.json` / `manifest.json`，载荷不打入引擎仓库）；`pbr_library` 在本地存在高度图时校验哈希并打包进 `PbrSet.arm` 的 Alpha 通道（未拉取或无高度图时为 `255`，零新增贴图绑定与显存开销）。`outdoor.wgsl` 的 `sample_ground` 在道路/鹅卵石层（`layer == 1`）开启时做有界线性步进（2..16 步）+ 1 步割线细化，并随视距（`fade_m`）与掠射角平滑淡出；`--surface-skip 2`（去风化）或 `scale_m == 0` 时完全跳过，帧逐字节不变。近距掠射角（1.35 m 高、~22° 俯角，`pom-grazing-ab.jpg`）可见鹅卵石缝隙深度位移；在英雄镜头常规距离（`hero_alley` 1.6 m / 62° FOV）下差异较细微，保留为默认关闭的通用能力。

**消融**：`Renderer::surface_profile_skip`（1 贴花、2 风化含 POM）；`agf scene-gate --surface-ablation` 交替测 full / 去贴花 / 去风化 / 都去，`--surface-skip MASK` 出 A/B 截图。

**实测（D-1 PR #4 修订，rivervale，2560×1440、4×MSAA、TAA 关、release、M1 Max；6 轮 × 60 帧交错消融，`docs/research/renders/d1-surface-dirt/`）**：
- 重叠诊断（`read_decal_overlap`）：`hero_alley` 可见贴花 41 个，瓦片最大 11 / 均值 0.55，逐像素最大 6 / 非天空均值 0.391 / 被覆盖像素均值 1.472（覆盖 26.54%）；`hero_castle` 可见 0 个；`hero_lakeside` 可见 107 个，瓦片最大 15 / 均值 0.71，逐像素最大 6 / 非天空均值 0.103 / 覆盖均值 1.867。
- 耗时（测试前后主机 `ioreg` GPU 利用率 40% → 87%，仍存在外部竞争波动，待 GPU 空闲复测确认 ≤ 1.5 ms 目标）：`hero_alley` 全帧最好 36.51 / 中位 42.03 ms，贴花边际 +2.52 / −0.69 ms，风化含 POM +1.63 / −1.35 ms，合计 +5.99 / +3.02 ms；`hero_castle` 全帧 33.33 / 38.94 ms；`hero_lakeside` 全帧 38.32 / 50.80 ms。

**已知缺口**：瓦片上限在深度跨度大的瓦片可能截断；贴花只作用于不透明主通道（水面反射/折射取的场景副本已含贴花；草和半透明部件不接收）；重叠贴花按数据顺序叠加，没有优先级字段；高度污垢以实例包围盒底为基准，整片合并的网格（底部很低）高度项失效（城堡崖等大网格需要地面高度图）；墙锚点矩形是平面图带的外包络，墙贴花盒体仍需 `2.8 m` 盒深与 `offset_m: -0.7`，屋檐贴花仍按 `mount_height_m` 分规则配置（`eave-drips` 4.4 m + `cottage-eave-drips` 3.0 m，待 P-7 导出真实墙/檐线后删除）；目前仅地面鹅卵石层接入 POM，建筑墙体/石基座高度图视差留待 P-7 模块化套件统一接入。

**融合生长（P-9，ADR-030）**：`weathering.growth` 只作用于模型（`receivers` 含 models 的物体）：`north`（0–1）让北向（−Z）陡面像朝上面一样长苔藓（用 `moss` 的颜色、覆盖率与噪声）；`streaks` / `streak_scale_m` 在陡面上叠加竖向拉长的雨痕（反照率乘到 0.66、粗糙度略增，遮蔽越深越重）；`variation` / `variation_scale_m` 是大尺度反照率起伏（一面墙不再是一个颜色）。这些项与 D-1 的离基底高度污渍一起，把生成模块与套件件“种”进场地；逐聚落的石色由 `compounds[].stone_grade` 统一。合并时的位与绑定：凹度只在 `REALISM_CURVATURE_ON` 时由 GTAO 通道写入 AO 纹理的 alpha（`flags.w` 退役）；表面项要求 `REALISM_SURFACE_ON`；贴花与屏幕空间凹度只在 `REALISM_PASS_MAIN` 读取；表面绑定为 12–17（11 是 GI 半分辨率解算）。贴花图集属于包（ADR-024），未安装时 `gate.json` 的 `world.surface.decals_status` 为 `not_run`。

#### 8.3g 生长规则树与 impostor（P-8）

资产约束（所有者决定）：不用外部生成服务、不用付费资产、不下载成树（CC0 扫描成树每棵 0.5–1 GB）；只用 `assets/pbr` 里已有的 CC0 扫描图（树皮 `bark`、`leaves_summer`、`leaves_autumn`、`needles`）。树全部由通用生成器产生，树种是数据。

**骨架**（`agf-assets/src/tree_growth.rs`）：两种生长模式共用其后的一切。`colonize` 为空间殖民（Runions 2007）：吸引点按数据给的树冠包络（`crown_shape` 预设 ellipsoid/dome/cone/column，或显式 `crown_profile` 折线，加按种子的 `crown_irregularity` 分瓣）填充；节点朝影响半径内的吸引点生长，方向与上一段方向（`apical_dominance`，也按概率抑制侧芽）、向地性 `gravitropism`（+ 向上、− 下垂）、向光性 `phototropism`（朝局部 +X，树冠也向该侧偏移；摆放时把 +X 转向开阔侧——远离邻树与房屋）混合；杀距内的吸引点被消耗。增量最近点（只测新节点）+ 网格哈希，单棵 30–180 ms。`whorled` 为针叶树的单主干 L 系统：主干、按包络长度的轮生侧枝（中段下垂、梢头上翘）、成对二级侧枝。柳树用 `pendulous` 在梢头加下垂枝。两遍链平滑（分叉、根、梢不动）。完全由 `(参数, 种子)` 决定。

**管道模型**：`r_parent^n = Σ r_child^n`，梢头半径 `tip_radius_m`。给了 `trunk_radius_m` 时求解指数 `n = ln(梢数)/ln(r_trunk/r_tip)`（夹到 1.6–3，残差用整体缩放，关系仍精确），这样细枝保持真实粗细（先前整体缩放会把梢头放粗 3 倍，柳枝成黑线）。

**树皮**：枝链沿“延续子枝”（梢数最多者）扫成管；周向重复数 `round(周长/贴图尺寸)` 每链固定（无接缝），v 按局部周长推进，使纹素密度各向同性、随枝变细保持恒定；子枝从父节点轴线起管并在首环加粗 1.25 倍融入父枝（分叉过渡）；主干首段细分 4 环、下沉 0.3 m，按 `root_flare` × 指数衰减 × `roots` 个板根瓣放大（根部外扩）。管边数按周长/目标边长（LOD0 5 cm，上限 12）。

**叶**：簇卡放在末梢（`clusters_per_tip`）及半径低于 `twig_radius_m` 的细枝（概率 `twig_fill`），上方向 = 枝向（`hang` 混向下垂）+ 噪声，卡面垂直于上方向并朝树冠外侧，按 `orient_noise` 滚转；针叶树用 `sprig` 布局沿细枝铺针叶枝卡（LOD0 交叉成对）。卡片纹理由扫描叶图集合成（`leaf_card_maps`，带图集法线）或直接用针叶图集子矩形，alpha-to-coverage 与覆盖率保持 mip 沿用 §8.3a。颜色：`palette` 每项一个叶子 part（同一张图集、不同基色，例如秋叶的深红/焦橙/琥珀来自同一张枫叶图），按枝（`limb`）连片取色（`palette_coherence`），再加每簇 6 位色码（亮度与冷暖，`hue_jitter`）与每实例色调。法线向树冠椭球法线弯曲（`normal_bend`），冠内遮蔽写入 `uv1.x`；逆光透射沿用已有的 `foliage_transmission`。

**顶点约定**：`uv1.y` 为整数打包 `trunk<<18 | branch<<12 | leaf<<6 | hue`（各 6 位）。`trunk`/`branch`/`leaf` 是留给后续风动批次的层级权重（主干按高度²、枝按离所属主枝起点的距离、叶卡梢端 1/叶柄 0.3），本票不做动画。`model.wgsl` 只在植被材质且 `uv1.y ≥ 64`（叶卡必有叶位）时读低 6 位色码，扫描植物的第二套 UV 不受影响。

**LOD 链**：0 全量；1 保留 1/`lod1_ratio`（默认 6，柳树 3）的卡、边长 ×√ratio（叶面积守恒，上限 3.2 倍），细于 2.2 cm 的枝不扫管、隔点取样；2 树冠网格代理：叶卡按 k-means（最远点初始化）聚成 4–8 瓣，每瓣两层低面数椭球壳，每个面独立平面映射一张叶卡（随机滚转与偏移，镂空保持轮廓碎边），只留主干与主枝；3 impostor。距离由 `trees.lod.distances_m`（村落 20/45/70 m）给出，`cull_m` 外剔除。

**Impostor**（`agf-assets/src/impostor.rs`、`agf-render/src/impostor.wgsl`）：上半球八面体网格 `frames × frames`（默认 8×8、每帧 128 px；村落用 160 px），每帧是包围球的正交视图。烘焙在 CPU 上对 LOD0 做确定性光栅（2×2 超采样，与 GPU 相同的 alpha 测试，色码与冠内遮蔽烘入），输出反照率（alpha = 覆盖率）与物体空间法线 + 视深（alpha）两张图；再用全部帧的深度图估计每个纹素的天空可见度（投到每个视向判断是否被挡，强度 0.75）乘进反照率——网格 LOD 在冠内会被阴影图自遮挡，impostor 只作为公告牌投射/接收，没有这一项时明显偏亮。烘焙不依赖 GPU，缓存键 = 网格内容 + 纹理 + 设置的 SHA-256，写到 `target/world-cache/impostors/<key>.imp`（原子写，与地形缓存同法）；首次构建 rivervale 约 10 s 烘焙，之后命中缓存。绘制：`Material.impostor = frames`（MaterialGpu `flags.w` 第 9 位 + 16–23 位帧数），一个四边形，四个顶点都在包围球心，顶点着色器按眼睛（阴影级联里按太阳方向，`camera_world.w = 0`）把四边形转向观察者，在网格上取包围视向的三帧（重心权重），并把角点重投影到各帧平面（不摆动）；片元按 alpha 加权混合，用烘焙深度把着色点从公告牌平面移到树冠表面（阴影/雾/光照取该点），走 `shade_pbr` + 透射。独立管线（主通道、预通道、阴影），不改 `model.wgsl` 的主体。进入 impostor 前 `fade_m` 内交叉淡入：散布层在过渡带同时发出代理与 impostor，二者 tint.a 互补，`model.wgsl` 植被与 `impostor.wgsl` 用同一屏幕哈希做互补抖动（树皮不参与，带末直接切换）。

**数据**：世界文件 `trees`（`species` → `{"preset": oak|birch|pine|willow|autumn_broadleaf, ...任意参数覆盖}`、`variants`、`lod.{distances_m, cull_m, impostor.{frames, frame_px, fade_m}}`）；`patches[].trees` 把补丁的树位（`summer`/`autumn`/`birch`/`conifer`）映射到树种；散布 `generator: "tree"` 的 `params.species` 取树种或预设（`lod_distances_m` 给 4 个值时覆盖世界 LOD，其他个数时最后一项作剔除距离）。全部字段与说明在 `schemas/agf-world-v0.1.schema.json` 的 `$defs/TreeSpecies`。rivervale 打开四个树位（东岸秋树中混入暗色松，对照参考图城堡湖岸）；雪山寺院的松树改为生长树 + impostor。补丁没有 `trees` 时仍是旧骨架树。

**工具与测试**：`agf tree-sheet --out PATH [--species a,b] [--world FILE]` 出每个预设一行的转台联系表（LOD0 四个角度 + 同一机位的 LOD0/1/2/impostor）；`agf scene-gate --tree-ablation` 加“去掉全部树”的消融与按 LOD 的实例/卡数。CPU 单测：骨架按种子确定、管道模型逐节点成立、各 LOD 卡数与面数递减、`uv1.y` 打包往返、根部外扩、预设覆盖合并、八面体编解码、烘焙确定性与缓存命中、不同网格不同键。GPU 测试 `tests/impostor_gpu.rs`：橡树与松树 5 个视角（含物体旋转与 0.9 rad 俯视），4×4 块覆盖掩膜 IoU 每视角 ≥ 0.75、均值 ≥ 0.82（实测 0.81–0.94）。

**成本表**（rivervale，2560×1440 原生、4×MSAA、TAA 100 %、release；`agf scene-gate --tree-ablation`，每次 5 轮 × 60 帧；改前二进制 = bfe6fc2 只加消融补丁；原始数据与全部 24 次运行在 `docs/research/renders/p8-trees/p8-cost.json`）。**GPU 在 24 次运行中 21 次运行前利用率 97–100 %（PID 714 等未停），同一二进制的最好帧在 16.6–117 ms 之间跳动，部分边际为负，数字只作上界，不足以证明“英雄镜头不变慢”。**

| 镜头 | 全帧最好 改前 / 改后 | 全帧中位 改前 / 改后 | 树边际（中位）改前 / 改后 | 较安静的一对（r8–r9，改后为同配置的第 3 版）树边际 改前 / 改后 | 改后实例（LOD0 / LOD1 / 代理 / impostor） | 改后卡数（LOD0 / LOD1） |
| --- | --- | --- | --- | --- | --- | --- |
| hero_alley | 16.6 / 19.9 | 43.1 / 35.3 | 3.2 / 0.3 | 2.8（r9 为 −18，噪声）/ 7.7–8.0 | 10 / 83 / 157 / 185 | 36 694 / 50 776 |
| hero_castle | 16.7 / 32.4 | 44.8 / 46.4 | 0.6 / 3.0 | −0.4–0.6 / 3.2–3.3 | 0 / 63 / 118 / 236 | 0 / 37 320 |
| hero_lakeside | 23.1 / 40.4 | 51.4 / 52.2 | 4.1 / 5.0 | 3.0–3.3 / 5.7–7.0 | 0 / 67 / 133 / 223 | 0 / 38 951 |

实例数是该机位按距离发出的树（视锥剔除在渲染器里另做；交叉淡入带内同一棵树计两次）；改前是 380 棵旧骨架树（LOD0 820 张卡 < 24 m，其余 150 张）。结论：最安静的成对测量里，新树的边际比旧树多约 3–5 ms（城堡约 +3、湖边约 +3、巷子约 +5），**本票没有达到“不变慢”**。调整过程（均交替测量）：第 1 版 LOD1 保留 1/4 卡、距离 20/50/90 m，树边际中位 6.2–9.9 ms；第 2 版 1/10、16/40/70 m，6.2–8.1 ms，但 20–40 m 的英雄树卡片过粗；第 3 版 1/6、20/45/70 m（现行）3.2–8.0 ms；第 4 版再把 impostor 阴影改为单帧单次取样、代理内层壳只留上半，最后三轮被 100 % 占用淹没，没有可分辨的变化。剩余成本主要在中景代理（镂空双层壳的过度绘制）、impostor 片元（3 帧 × 反照率 + 法线 6 次取样与完整 PBR）以及四个阴影级联里的全部树 LOD；见 world-requirements “P-8 交接”的下一步。

**D-5 预设调参（2026-11-25）**：在不改任何树核心源码的前提下，通过世界文件数据精调了 `rivervale.world.json` 的 5 个树种（`summer-oak`、`autumn-maple`、`birch`、`shore-pine` 及新增并沿河岸散布的 `lakeside-willow`，用自定义 `crown_profile`、更高的 `crown_irregularity`、季节连片调色板与更实的松树 LOD1）和 `snow-monastery.world.json` 的 2 个高山针叶树种（`alpine-pine` 与高海拔风塑矮松 `timberline-pine`）。证据见 `docs/research/renders/d5-tree-presets/`（`tree-sheet-after.jpg`、并排图、`critique.md`）。帧时与消融：not_run（`gate.json` 的 `timings` 为空，留给帧时工单）。卡片数上升（shore-pine LOD0 +49 %、LOD1 +118 %，`lod1_ratio` 6→4；新增 lakeside-willow；寺院 `alpine-pine` `lod1_ratio` 6→4.5），是否恢复 P-8 的 1/6 比例待空闲窗口实测后决定。
#### 8.3h 间接光：相机居中的辐照度探针级联（P-3 / P-3b，见 ADR-021）

漫反射间接光，不用硬件光追。代码在 `gi.rs`（设置、级联与环形寻址、体素盒、调度、CPU 参考实现）、`gi_voxel.wgsl`（体素化写入）、`gi_resolve.wgsl`（体素归并）、`gi_bake.wgsl`（探针追踪）、`gi_combine.wgsl`（写 3D 纹理与填补无效探针）、`gi_sample.wgsl`（查表），接线在 `lib.rs::encode_gi`（在 `encode_realism` 里、天空 IBL 烘焙之后调用）、`realism.rs/.wgsl`（GTAO 通道第二个输出）、`lighting.rs/.wgsl`（11 号绑定与 `realism_begin` 上采样）。默认关闭；关闭、开后再关、消融位 256 时画面逐字节不变（GPU 测试覆盖）。

1. **级联**：最多 3 级、以相机为中心，探针在世界格点 `格号 × 间距` 上（默认 1 m / 4 m / 16 m，32×32×32、32×32×32、32×16×32，共 81 920 个）。探针按环形寻址存放（纹素 = 格号 mod 尺寸）：相机跨过一个格子时只有新露出的一片要追踪，其余保留。
2. **体素场景**：每级一个体素盒，覆盖探针盒外加 4 格边距，原点按 4 格对齐（相机每移动 4 格才重新体素化）。体素边长 = 间距 / `voxels_per_probe`（默认 3），每级不超过 4 194 304 个体素（超出则放大体素）。内容：不透明模型与原始盒体沿三轴光栅化，记录反照率、法线、植被标记和**自发光**（材质 emissive × 自发光贴图，亮窗与发光道具由此进入）；impostor 卡片跳过（只在最粗一级附近出现，遮挡略去）；地形从上方走自身着色路径写入高度 + 反照率图。累加器为整数，结果确定。
3. **追踪**：每帧一个探针列表（新露出的格子优先，然后按级联轮流扫描，每帧 `probes_per_frame` 个），每个探针发出固定的球面斐波那契射线（默认 128 条），从所在级联的体素网格出发，出盒后进入下一更粗的级联。存两项 L1：
   - (a) **天空可见度**（未命中 = 1）。不存天空颜色，查表时由当前天空 SH9 重新照亮，所以天气、天空颜色变化不需要重烘。
   - (b+c) **非天空辐射**（辐照度 / π）：命中点的反照率 ×（阳光 × 可见性［阴影级联覆盖处用级联，否则在体素里朝太阳步进］+ 场景点光源［窗口衰减与聚光锥同着色，体素阴影射线］+ 上一轮查表（天空项按可见度的开放方向取样）+ 常量环境光）+ 自发光。阳光转动超过 `sun_rebake_deg`（默认 2°）、灯光或几何变化时重新扫描；第一轮扫描不读上一轮（从下方收敛）。
4. **无效探针**：超过 25 % 背面命中或过半射线在两个体素内命中的探针判为在几何体内，**不移位**（移出薄墙的探针会落在某一侧，把那一侧的光带过墙），由合并通道用 3×3×3 内有效邻居填补，权重 `1/(亮度 + 0.1)²` 偏向较暗的一侧；离正面太近的有效探针向外推开（最多 0.45 间距，只影响射线起点）。没有有效邻居时按开阔天空填。
5. **存储与查表**：每级四张 RGBA16F 三维纹理（可见度 L1、r/g/b L1），重复寻址 + 硬件三线性。查表在 GTAO 通道里以半分辨率进行（预通道深度与法线；法线 0.3 + 视线 0.3 间距偏移；逐级淡出 2 格；所有级联之外为开阔天空），输出 (bounce.rgb, 天空系数)。开天空 IBL 时，天空系数 = SH9(弯曲法线) × 可见度 / SH9(法线)：弯曲法线 = 法线 + 可见度 L1 的方向项，因为可见的那部分天空并不是平均的天空。材质着色在 `realism_begin` 里用 AO 通道的深度权重做 4 点上采样，环境光 = 天空 SH9(逐像素法线) × 天空系数 + bounce，GTAO 照乘；天空镜面按 `specular_occlusion` 乘可见度。
6. **数据**：世界文件 `gi`：`enabled`、`cascades[]`（`spacing_m`、`dims`）、`rays_per_probe`、`bounces`、`probes_per_frame`（默认 32）、`voxels_per_probe`、`max_ray_m`（64）、`normal_bias`、`view_bias`、`intensity`、`foliage_density_per_m`（0.25，植被体素按此统计放行，只部分遮挡）、`sun_rebake_deg`、`specular_occlusion`、`emissive`、`point_lights`。rivervale 与雪山寺院都带 `"gi": {"enabled": false}`：在合并后的英雄镜头里，开启后画面没有变好（见下）。
7. **诊断**：`Renderer::gi_stats()`、`gi_probe_states()`；scene-gate 的 `gate.json.gi`、每镜头 `gi_bake`（收敛帧数、墙钟）、`--gi-dump`（探针有效/无效/移位计数）、`--skip 256`、消融 `gi_probes` 与 `gi_bake_amortized_ms`。`Renderer::gi_converge` 先整体重置再以每帧 4096 个探针收敛，截图确定。

**GPU 测试**（`tests/gi_gpu.rs`，两级 0.5 m / 2 m）：红墙旁白地面 R/G 增益 +0.065（远处 +0.019）；墙心正好落在探针平面上的 0.1 m 薄墙，封闭房间近墙比远处多出的亮度为亮室的 0.27 %（阈值 2 %）；开阔实心地面探针结果与天空 SH9 一致（0.1422 / 0.1422）；关闭、再关、消融位逐字节不变，两个独立渲染器烘焙结果逐字节相同。

**画面**（`docs/research/renders/p3b-gi/`）：城堡镜头的树冠内部与崖面有了体积；小巷与湖边整体变暗，屋檐下、树下与近景推车接近全黑，看不到暖色反弹（合并时 P-7b 的亮窗数据尚未进分支，场景里只有少量灯笼点光源）。所以默认关闭。

**成本**（`docs/research/renders/p3b-gi/p3b-cost.json`；协调方安排的时段，我方其他 GPU 任务已暂停，但 CPU 负载平均 200–537，另有 codexmat / asset-library 的 agf 进程与 ag-d2 测试在跑，ioreg 利用率中位 100 %（含本次运行），全部是上限）：同一二进制交替的 GI 开/关全帧（消融位 256）——alley 最好 51.1 ms、castle 48.8、lakeside 56.8；查表边际最好 / 中位 alley +4.6 / −1.5、castle −3.7 / −6.8、lakeside 0.0 / +3.3 ms，在噪声之内，≤ 0.5 ms 的目标在这种机器状态下既没证实也没否定。摊销重扫在每帧 256 个探针时为 +6.2–8.3 ms（中位），远超 1 ms 目标；按每个探针约 25–30 µs 推算，1 ms 对应约 32 个探针每帧，现为默认值（3 次扫描全量重烘约 7700 帧；scene-gate 收敛用每帧 4096 个）。收敛烘焙（32.8 万次探针追踪）：进程首个镜头 23–33 s（含管线预热），之后 4.5–5 s。显存 107.9 MiB。

**已知限制**：薄墙防漏光依赖“偏暗邻居填补”，会让墙在亮侧 1 个探针间距内略暗；没有每探针可见度项（漏光测试通过，未加）；impostor 树不进体素；点光源最多 16 个（与着色同一列表）；天空颜色变化时 (b+c) 中被天空照亮的反弹不更新。

#### 8.3w 模型风化族（WEATHER）

`weather_families` 指向世界目录内的 JSON。库模型按精确 ID、最长模型前缀匹配风化族；族可按 glTF 材质名覆盖某个槽（例如用独立的 slate 族代替石墙族）。不透明槽可选择覆盖基础色而保留法线、粗糙度等贴图，受保护、混合透明、镂空、植被和 impostor 槽不接受该基础色覆盖。白模不加载风化族。没有启用族时走现有表面着色路径。

模型片元着色器在 PBR 照明前计算世界空间宏观色差、逐石块明度、地衣、凹处积垢、磨损、墙脚潮湿、苔藓及浅洗带和雨痕。烘焙遮罩提供位置，材质 AO/反照率提供纹素尺度的信息；没有遮罩时按材质 AO 和模型高度回退，无凸棱磨损。启用的族替代该模型的旧表面风化分支，保留投影贴花；独立的地形风化不变。GI 体素与 impostor 仍使用未风化的表面。

`MaterialGpu` 仍为 112 B；`flags.w` 的 bit 25/26 分别启用风化族和烘焙遮罩。仅风化主通道使用 `WeatherGpu` 144 B uniform（group 3 binding 0），不新增采样纹理。有遮罩的风化分支在同组 binding 1 绑定独立、只读的 RGBA8 流（4 B/顶点），按 mesh part 的 `vertex_index` 读取并归一化，不新增顶点属性；无流分支提供零 RGBA，不声明该绑定、不分配占位缓冲，保留材质 AO 等非烘焙回退。两种风化管线首次使用时创建。关闭时使用原 Models 源和布局；阴影、深度、体素及运动向量不读遮罩，所有路径保留原蒙皮权重。

#### 8.3i `RealismGpu` 位域（realism flags 分配规则）

`RealismGpu`（`realism.rs` / `realism_types.wgsl`，光照组 9 号、写实核心组 1 号绑定）在末尾追加 `bits: vec4u`（偏移 144，结构体 144 → 160 字节）。`bits.x` 是具名位，`bits.yzw` 整体保留为 0。

| 位 | 常量（Rust 与 WGSL 同名） | 含义 | 设置方 |
| --- | --- | --- | --- |
| 0 | `REALISM_GI_ON` | 本帧解析了探针级联 GI（P-3b；原 `flags.w`） | `RealismPass::write_uniform` |
| 1 | `REALISM_SURFACE_ON` | 表面贴花 / 风化开启 | D-1 / P-9（未落地） |
| 2 | `REALISM_CURVATURE_ON` | 材质着色可用曲率 / 凹度项 | D-1 / P-9（未落地） |
| 3 | — | 保留 | — |
| 4–5 | `REALISM_PASS_MASK`（`REALISM_PASS_SHIFT` = 4） | 通道类型，单个取值：`REALISM_PASS_MAIN` = 0、`REALISM_PASS_PLANAR` = 16（平面反射，D-2）、`REALISM_PASS_GI_BAKE` = 32、`REALISM_PASS_CAPTURE` = 48（离线环境 / 探针立方体捕获） | 主通道写 MAIN；GI 烘焙见下 |
| 6–31 | `REALISM_RESERVED_MASK`（含第 3 位） | 保留 | — |

- `flags.xyz` 保持原义（屏幕 AO、接触阴影、天空 IBL）；`flags.w` 退役，恒为 0，不再赋予任何含义。
- WGSL 用 `realism_bit(REALISM_GI_ON)`、`realism_pass() == REALISM_PASS_GI_BAKE` 读取。通道类型是一个两位字段，判断时与 `REALISM_PASS_*` 比较，不要当独立位测试。
- GI 烘焙：`Lights.realism_bake_uniform` 与主 uniform 同帧、同内容写入，只把通道类型改为 `REALISM_PASS_GI_BAKE`；地形体素光栅（`gi_raster_group`）和探针追踪（`trace_group`）在 9 号绑定读它。之后的贴花与屏幕空间查表在该通道应跳过。模型 / 盒体素化管线不绑定光照组，不受影响。
- 玩家窗口与离屏截图走同一绘制路径，都写 `REALISM_PASS_MAIN`；`REALISM_PASS_CAPTURE` 只给天空 / 探针一类离线立方体捕获，不用来区分截图。
- 选择追加 `vec4u` 而不是把空闲浮点分量（如 `sun.w`、`ao.w`）bitcast 成 u32：追加不移动任何已有偏移；浮点分量里藏整数既难读又会被下一个需要标量的功能误用；一个 `vec4u` 给出 32 位具名位外加 3 个整字保留，只多 16 字节。
- 单元测试 `realism::tests::realism_bits_match_wgsl` 用 naga 解析 `realism_types.wgsl`，要求两边的 `REALISM_*` 常量集合与取值完全一致；`realism_gpu_layout_matches_wgsl` 核对结构体大小与 `flags`/`bits` 偏移；`realism_bits_are_disjoint` 要求所有位非已分配即保留且互不重叠。

**规则：新的 realism 开关 = 新的具名位（Rust 与 WGSL 各加一个同名常量，更新上表与测试列表），永远不复用或改写已有 lane（`flags.*`、其他 vec4 的空闲分量）。** 新的通道类型只能占用 `REALISM_PASS_MASK` 内尚未定义的值；字段用满时另开保留位并更新本节。

#### 8.3k 镜头构图检查与相机搜索（P-9，见 ADR-029）

构图是相机数据的一部分，是 Tier A 质量的可检查项。世界相机（或 `--cameras` 表）可带 `composition`：

| 字段 | 含义 |
| --- | --- |
| `subject` / `anchor` | 物体 id（也匹配 `id#k`、`id/part`、`id:part`）；锚点是允许出上边的物体（如风车） |
| `foreground_max_m` / `background_min_m` | 分层距离：近于前者为前景，远于后者或天空为背景，中间为中景 |
| `foreground_share` / `midground_share` / `background_share` / `subject_share` | 屏占比区间 |
| `subject_sky_edge` | 主体上轮廓有多少比例紧邻天空 |
| `horizon` | 视平线位置（从上往下的比例，由相机算出） |
| `frame_edges` | 至少 `min_edges` 条边（默认左、右、下）在宽 `strip` 的条带里被近景遮挡物（植被、岩石、道具、锚点；不算地面和水面）覆盖 `min_cover` 以上 |
| `top_edge_anchor_only` | 只有锚点可以碰上边，主体不能被上边切掉 |
| `bare_wall_base_max_px` | 墙脚直接落在地面上、前面没有遮挡的最长连续线（按 1280 宽折算） |
| `value_separation_min` | 前/中、中/背景平均亮度差 `|a−b|/max` 的下限 |

`agf_assets::composition::evaluate` 对“逐像素类别 + 深度（+ 亮度）”帧计算全部数值，每项给出通过与否和越界的归一化罚分。两种测量路径：

- **GPU（`agf scene-gate`，默认开启，`--composition off` 关闭）**：用该帧的预通道深度（`Renderer::read_prepass_depth`，线性化为视深），再用只含某一类的场景各重画一次预通道（裸地形、主体、锚点、植被）；某像素的类别就是能在裸地形之前复现该帧深度的那一类。水不进预通道，所以地面低于水位的像素按水面平面深度记为水。亮度取最终输出图。分析分辨率为渲染尺寸的 1/4。镜头报告的 `composition` 写明路径 `gpu_prepass_depth+class_redraws`，并输出类别图 `<camera>-composition.png`。
- **CPU 代理（`agf shot lint|search`）**：把场景中每个形状的三角形（按渲染器同样的“网格归一化到 min/max 盒”变换）光栅到小尺寸类别 + 深度缓冲（植被卡按贴图 alpha 测试，impostor 取卡片中部的树冠形），再对地形（补丁精确高度 0.5 m 网格、近场、远环）与水面做步进。代理不含草、风动与着色，只作排名；终判用 scene-gate。没有亮度，`value_separation` 在代理里记为未评估。

**相机搜索**：`agf shot search --world W --camera NAME [--samples N] [--distance a,b] [--height a,b] [--fov a,b] [--yaw-span deg] [--top N] [--out dir]` 以主体包围盒为中心，在当前机位方位的 ±`yaw-span` 内采样（地面以上 `height`，落在水里时向主体方向退回陆地），目标点在主体上抖动，按罚分排序，再在前四名周围细化；输出可直接粘贴的相机字段、各项检查与代理类别图。rivervale（192×108）每个候选约 0.2 s。

**镜头框景物（`cameras[].frame_dressing[]`）**：相对视锥摆放的资产，例如左上角的框景阔叶树、近景石头。字段 `model`（模块库）或 `tree`（`trees.species` 或预设，取生长树 LOD0），`frame_x`（底部所在的竖直画框线，0 为左边、1 为右边，可以在画外），`distance_m`（离眼睛的水平距离），`height_m` 或 `scale`，`yaw_deg`，`sink_m`，`aspect`（默认 16:9）。它们在视线走廊与 `clearings[]` 之后放置，所以不会被清掉；物体 id 就是 `id`，可以直接作为构图元素。

**地形坡道（`relief[].ramp`）**：`path_m` 是 `[x, z, y]` 折线，y 是剖面高度。`half_width_m` 以内地面取剖面，`shoulder_m` 内平滑过渡回原地面；`shoulder_left_m` / `shoulder_right_m` 可以单侧缩短，做出一侧陡降的鞍部。`mode` 取 `fill`（只填）、`cut`（只挖）或 `both`。坡道在所有抬升与崖体之后作用（`world::apply_relief`），所以能把草地接到崖上的台地。

**落地检查（所有世界）**：props、风车、框景物、群落里的库模块与整体模型，逐个比较底面与足迹下 5×5 网格的地面。`float_m` 是底面减最低地面，超过 `grounding.float_tol_m`（默认 0.25）就算悬空；`buried_m` 是最高地面减底面，超过 `bury_max_m`（默认 6）就算埋得过深。结果写在 `stats.grounding`，有失败时加一条诊断。props、风车与框景物都坐在足迹下的最低地面。

**季节**：`trees.season` 加上 `trees.season_variants[id][season]`。所有树种 id（森林群系、散布、补丁树位、框景物）都按世界季节解析，换季不必改树种表。

**鸟群**：世界数据 `wildlife.flocks[]`（数量、中心、半径、高度带、速度、翼展、种子）。`agf_core::flock` 是固定 1/30 s 步长的 boids（分离、对齐、聚合、游走目标、软边界），从种子确定，时间回退时从头重算，所以每次截图同一时刻的位置相同。三种翼位（上、平、下）各一份共享网格，渲染器按网格合并实例绘制；每只鸟在 `animate` 里只改变换和翼位网格。
#### 8.3j 体积云、景深与展示场景（P-4，见 ADR-025）

**体积云层**（`crates/agf-render/src/clouds.rs`、`clouds.wgsl`、`cloud_noise.rs`）。数据在 `Renderer::set_clouds(CloudLayer)`，世界文件 `clouds` 段（schema `$defs/Clouds`）；缺省关闭，关闭时（含零覆盖率）不跑任何 pass、不分配纹理，光照 uniform 的云阴影字为 0，帧逐字节不变（`tests/clouds_gpu.rs`）。仅 Diorama 且有 `OutdoorScene` 时生效。

- **噪声**（CPU 生成、确定、可平铺，进程内按种子缓存）：128³ RGBA8 基形（R = Perlin-Worley：Perlin fBm 以反转 Worley 膨胀；G/B/A = 2×/4×/8× 频率的反转 Worley fBm），32³ RGBA8 细节侵蚀（三个频率的 Worley fBm），512² 天气图（R 覆盖场、G 云型，均做直方图均衡，使数据 `coverage = c` 恰好覆盖天气图面积的 c），64² void-and-cluster 蓝噪声。所有格点随纹理环绕，`sample(p) = sample(p + 1)`。
- **几何**：行星球壳（半径默认 6360 km，球心固定在 `(0, −R, 0)`），层高 `altitude_m = [底, 顶]`（世界 Y 即海拔）。相机在层下、层内、层上三种情况分别求射线段；段终点截到预通道深度（远景环也进预通道）与 `max_distance_m`。地平线处云海按地球曲率下沉。
- **密度**：天气图覆盖率按 `smoothstep(1−c−soft, 1−c+soft)` 得局部覆盖，云型（层云/层积云/积云三条高度剖面插值）由 `cloud_type ± type_variation·(G−0.5)` 决定；基形 `remap(R, GBA fBm − 1, 1)` × 高度剖面，再按局部覆盖 remap 削去；细节噪声按高度在“底部丝缕/顶部团块”间混合后侵蚀边缘（`detail_strength`）。整体随 `wind_m_s × time` 平移。
- **光照**：每个有密度的样本向太阳做 `light_steps` 步（二次间距、跨层厚 1.6 倍）的光学深度；多次散射近似（Wrenninge / Hillaire 2020）三个八度 `Σ aⁱ·exp(−τ·bⁱ)·phase(cosθ, g·cⁱ)`；相函数为双瓣 Henyey-Greenstein（`phase_g = [前向, 后向]`、`phase_back_weight`）；Beer-powder 只在背光方向混入（`powder`）；环境光取天空 SH9 朝上辐照（无 IBL 时用半球天空色），向下混到 `atmosphere.ground_color`；按 Hillaire 2015 的能量守恒步内积分。最后把云当作平均距离处的“表面”做一次 `apply_atmosphere`（高度雾 + 空气透视），只加在云遮挡部分，背后场景已有自己的空气透视。
- **性能路径**：步进分辨率 `march_scale`（默认 0.5 = 四分之一像素），每帧 Halton 亚像素抖动 + 蓝噪声（R2 序列平移）射线起点；自适应步数（短路径一半）、透射率 < 0.005 提前结束。时间累积在步进分辨率上：用云的透射加权平均距离重建世界点，按上一帧未抖动视图投影重投影历史，YCoCg + 透射率 3×3 方差盒（γ = 1.5）向中心裁剪，混合 `temporal_blend`（默认 0.1）；镜头切换（同 §8.3c 判据）、层数据变化、`reset_temporal_history()` 时重置。合成在渲染分辨率：每个步进纹素记录它用来截断射线的场景距离（棋盘格交替取 2×2 内最近/最远，保证轮廓两侧都有代表），全分辨率按双线性 × 对数距离相似度取 4 个纹素，以固定功能混合 `scene·T + L`（One / SrcAlpha）写回 HDR 目标，位于时间阶段之前。所以山峰插进云海、模型在云前都由深度正确遮挡，TAA 再稳定一次。
- **云阴影**：`shadows` 开启时每帧画 512² 阴影图（以相机为中心、按纹素对齐的 `extent_m` 方块，沿太阳方向穿过层的 12 步透射率，按 `strength` 混合）；光照组 binding 12（11 是 GI）+ `DynamicLightsGpu.cloud_shadow`，`shadow_at` 在级联阴影之外乘上它（层以上的点不受影响，层内线性过渡），模型、地形、草、水共用。
- **天空**：`replace_sky_clouds`（世界文件 `keep_sky_clouds: false` 默认）时解析天空的绘制积云覆盖率置 0，IBL 键随之变化。
- **消融**：`profile_skip`（u16）512 = 云（步进、累积、合成、阴影图），1024 = 景深（256 是 GI 探针）；scene-gate PARTS 含 `clouds`、`dof`。

**景深**（`dof.rs`、`dof.wgsl`）：`Renderer::set_depth_of_field(DepthOfField)`；薄透镜 CoC = `f²/(N(S1−f)) · (S2−S1)/S2`，按 `sensor_height_mm` 换算成输出像素（`max_coc_px` 截断）。在时间阶段之后、曝光/bloom/色调映射之前处理 HDR：半分辨率合成颜色 + 带符号 CoC（取 2×2 中最近的），半分辨率黄金角盘采样（`taps`，默认 48；样本自身 CoC 覆盖中心才计入，背景样本上限为中心 CoC，防止清晰前景渗到虚化背景里），全分辨率按每像素 |CoC| 在清晰与模糊间混合。需要后处理链开启；关闭时逐字节不变。已知限制：近景虚化不向外扩散到背景（不是散射式前景），翅膀尖等近处物体只在自身轮廓内变虚。

**材质表面扩展**（`agf_core::mesh::SurfaceParams`，`MaterialGpu` 由 64 增至 112 字节，`flags.w` 第 10/11/12 位）：薄表面透射（背面受光的包裹项 + 朝太阳看的前向瓣，按厚度衰减、透射色着色，遮罩图 R 通道）、细节法线（按基础 UV 平铺 `detail_tiling`，叠到扰动后的切线框）、Lagarde 镜面遮蔽（作用于环境镜面）、光泽涂层（低粗糙度电介质瓣，太阳 + 环境，Fresnel 取走底层能量；遮罩 G 通道 × `gloss_variation` 的 UV 值噪声 × 遮蔽凹处项）。全部默认关闭且有独立开关位，未开启的材质着色不变。世界文件通过 `actors[].materials`（`*` 或部件序号）设置。

**数据**：世界文件新增 `clouds`、`actors[]`（模型、变换、`size_m`、关键帧路径与 `orient_to_path`、动画片段、材质覆盖）、`camera_paths[]`（居中 Catmull-Rom 关键帧，镜头参数继承自 `camera`）；`sky.sun_elevation_deg / sun_azimuth_deg` 覆盖预设太阳方向；`atmosphere.ground_color` 覆盖下半球环境色；相机新增 `focal_length_mm`、`sensor_height_mm`（默认 24）、`aperture_f`（有则开景深）、`focus_distance_m`（默认眼到目标距离），`fov_deg` 与 `focal_length_mm` 二选一。远景环大于 40 km 时远裁剪面取其尺寸的 3/4（否则仍是 30 km）。

**工具**：`agf capture --world W --path NAME [--frames N] [--fps 30] [--size WxH] [--warmup N] [--mp4 on|off]` 按相机路径逐帧渲染编号 JPEG（首帧前预热，其后时间历史连续流动，不在路径中重置），本机 PATH 上有 `ffmpeg` 时编码 H.264 MP4（不安装任何东西），写 `capture.json`。scene-gate 在世界有云时默认预热 32 帧。

**第二轮补充（r2/r3）**：
- **云形与光照新参数**：`dome_relief`（单元核心高、边缘低，形成穹顶与谷）、`domain_warp`（细节噪声对基形查表的域扭曲，掩盖平铺）、光线步进改为锥形采样（6 个固定偏移随距离张开）；`actor_shadow`：最多 4 个演员包围球（`Renderer::set_cloud_occluders`，scene-gate 从 `actors[]` 取）在云的太阳光路上叠加光学深度，龙在云海上投下柔和影子（物理上 1–2 km 外的 12–16 m 物体影子以半影为主，强度是数据）；`quality.debug_view = sun_transmittance | ambient` 只显示一个光照项，用于调亮暗反差。r3 把天空 SH 环境光从 1.2 降到 0.35：r2 的平灰主要是环境光（天空平均辐亮度约 0.5）压过了乘相函数后的太阳项（2.6 × ~0.03）。
- **上采样**：4 个步进纹素都与本像素深度不符（权重和 < 0.2，即细于一个步进纹素的轮廓）时只取深度最接近的一个，不再混合不匹配的纹素（r2 远景里的块状暗斑）。层内点的云阴影改为 `T^(上方柱体占比)`。
- **天空**：`sky.sun_disc_deg`（真实太阳约 0.27°）给出带临边昏暗的小日盘与窄日晕，辐亮度按立体角反比缩放；不设时保持旧的软日盘（逐字节不变）。`sky.zenith_color / horizon_color` 覆盖预设。
- **远景环山体**：从 ag/d6-atmosphere（PR #12）移植 `massif_frequency_per_km / massif_floor`（低频山体包络）、`warp_km`、`power`、远景环 `erosion`；默认值逐位不变，且不进地形缓存键。world stats 记录远景环最高的 8 个山顶（相机构图用）。
- **世界文件继承**：`extends: <相对路径>`（对象逐键合并、数组与标量替换）与 `append: {数组名: [...]}`（拼接到基础世界的数组），在 schema 校验之前展开；相对数据路径按继承文件所在目录解析。`castle-dragon.world.json` 继承 rivervale，只写云层、更高的远景环山体、龙与相机。
- **演员例程**（`agf_core::routine`，`agf-routine/0.1`）：命名锚点（位置 + 朝向）+ 段落（`state`、`duration_s`、`at` 停留或 `from/points/to` 路径、`ease`），按世界时间循环；`Routine::sample(t)` 给出位置、偏航、俯仰（限 `max_pitch_deg`）、协调转弯坡度（`tan = 侧向加速度 / g`，`bank_gain`、`max_bank_deg`）、速度与当前状态名；段落首尾必须连续并闭环（加载时校验）；路径是弧长参数化的 Catmull-Rom，相邻段的控制点互相延伸，切线跨段连续；低速时朝向向锚点朝向过渡。`actors[].routine` 指向例程文件；有 `motion` 时，例程的段名（P-10 的 `perch/takeoff/flap/glide/dive/land`）与时长直接生成 `motion.states` 与 `period_s`（一条时间线），停留段调用 `set_perch_surface` 让脚落在锚点高度。`actors[].pivot = base` 把模型底面中心放到位置上（站立、栖息）。
- **相机挂接**：`cameras[].rig = {kind: orbit|chase, actor, distance_m, height_m, yaw_deg, orbit_deg_s, look_ahead_s}`，按演员在当前时间的位置求眼点与目标（`CameraRigDesc::pose`），scene-gate 与 capture 共用（`GateCamera::at_time`）；`agf capture --camera NAME` 用单个世界相机（固定或挂接）拍整段。

#### 8.3m 蒙皮生成角色、骨架映射与程序化生物动作（P-10，见 ADR-026）

**生成资产导入保留蒙皮**（`agf-assets/src/skinned_glb.rs`）：`mesh_gen::normalize_glb` 遇到带 skin 或 animation 的 GLB 时，改走 `normalize_skinned_glb`。原文件的节点图、skin、inverse bind 和 clip 按字节保留；归一化（上轴、按目标高度等比缩放、落地、X/Z 居中）只是新增一个包住原场景根节点的根节点 `agf_normalize`。joint 世界矩阵和蒙皮 mesh 节点的世界矩阵同时带上这个包装变换，`Gjoint * IB * inverse(Gmesh)` 里两者相消，包装变换只作用一次，所以骨架必然跟着 mesh 走；clip 通道是节点局部量，同样不受影响。超过 `max_texture_px` 的贴图按原编码降采样，BIN 重新排布，accessor 的 bufferView 下标不变。报告在静态审计之外增加 `skin` 段（joint 数、inverse bind 数、最大影响数、权重和误差、clip 列表）。`merge_clips` 按 joint 名把同骨架其他 GLB 里的 clip 拷进来（Tripo 每个 clip 单独一个文件）。实测：wyvern 56 joints、85,406 顶点；fighter 65 joints；权重和误差 < 2e-7。

**贴图预算按资产配置**：`model::LoadOptions.max_texture_px` 和库清单的 `max_texture_px` 设置后，任何边长不超过 `TEXTURE_PX_CEILING = 8192` 的贴图都接受，加载时降采样到上限，不再因超过 32 MP 直接拒绝；未设置时保持原预算。8K 的 mip 流式加载本票不做：生成资产的运行时副本默认 4096（`DEFAULT_GENERATED_TEXTURE_PX`），8K 原件保留在 records。

**蒙皮 LOD**（`lod.rs`）：聚类桶的键加入顶点主 joint，不同骨骼的顶点不会合并；保留的代表顶点带着自己的 joints/weights，rig 在每一级共享。

**骨架映射**（`agf-core/src/skeleton.rs`，`agf-skeleton-map/0.1`）：每个资产一份文件，把通用 joint 名映射到语义角色：spine、neck、head、jaw、wing_l/r 与 arm_l/r（`{arm[], fingers[][]}`）、leg_l/r、tail、unassigned，并记录 forward/up、`proposed_by`、`reviewed`。`auto_map` 只看拓扑和 rest 位置，不按名字匹配：骨盆是根下第一个 ≥3 子节点的 joint；子孙最多的分支是上身；“手”是不在头路径上、≥2 个子节点且各自起一条单链的 joint；头尖是上身里手以外最远的叶；向后且 ≥4 节的长链是尾；剩下的是腿；左右按在 `up × forward` 上的投影；直立的身体判为 humanoid。wyvern 和 Mixamo fighter 都能直接得到正确映射（`assets/rigs/*.skeleton.json`）；动作代码只读映射，不出现任何资产的 joint 名。

**程序化飞行**（`agf-core/src/flight.rs`，`FlightParams` 全部是数据）：所有旋转都在生物模型空间（forward/up/left）里写，再共轭到 joint 的 rest 坐标系，因此不依赖 joint 自身的轴约定。扇翅：肩部绕 `outward × up` 升降，周期不对称（下拍占 `downstroke_fraction`，C1 连续），外侧各 joint 按 `wave_lag` 滞后，形成弯曲波。上拍收翼：腕部绕 up 后掠并下屈，指链向平均方向合拢。滑翔：`glide` 让幅度淡出到固定上反角，叠加带种子的小幅修正。身体：与翅膀反向起伏，并随扇翅俯仰；倾斜来自 `bank_deg` 或外部信号。颈/头：在颈链上分摊抵消身体的滚转和俯仰（`head_stabilize`），并朝转弯方向看。尾：阻尼弹簧链，每节绝对角跟随父节，由身体俯仰、竖直加速度和转弯驱动；以固定 tick 从 t = 0 起步进，任意时刻、任意求值顺序得到的姿态逐位相同。

**路径跟随**（`path_follow.rs`）：向心 Catmull-Rom 曲线加弧长表；速度取 `speed_m_s`，没有时取 walk clip 的 root motion 速度；沿切线朝向，用模型自身的 forward 对齐；按协调转弯 `tan φ = v²κ/g` 倾斜并做窗口平滑；步行者用 `level`。

**clip 混合与 root motion**（`clip_mix.rs`）：带 crossfade（smoothstep 权重）的 clip 调度。root motion 取骨盆在一个周期内的水平位移；原地播放时减去其中的线性部分，保留摆动，循环接缝处不跳；actor transform 按积分得到的 clip 速度移动。`foot_slide` 统计着地帧中脚的平均和峰值水平速度。

**飞行状态机**（同在 `flight.rs`）：状态 perch / takeoff / flap / glide / dive / land，`states[{state, at_s, blend_s}]` 加 `period_s`（世界时间按周期取模，长时间运行不漂移，测试中 41 个周期后翼尖位置误差 < 1 mm）。每个状态都是从基础 `FlightParams` 派生出的一组参数（姿态字段：`wing_fold`、`wing_sweep_deg`、`body_pitch_up_deg`、`neck_s`、`tail_droop_deg`、`leg_extend_deg`、`crouch`、`breath_deg`、`head_wander_deg`、`ik_weight`，加上 `downstroke_depth`、`max_body_pitch_deg`）。takeoff 和 land 随状态内的时间变化：takeoff 先下蹲、张翼，再做两次强力下拍，结束在上拍顶点，与后续 flap 衔接；land 是 flare（翼前掠、腿前伸、反向扇翅），65 % 处触地后收翼进入 perch。两个状态的姿态按 slerp 混合，尾部弹簧与 droop 在混合之后统一处理。栖息时脚部做两段骨 IK：膝盖取 rest 中离髋–趾连线最远的关节；先把身体升降到髋部位于腿长 85 % 处（下蹲时更低），再逐腿把趾尖放到地面。地面高度在 rig 空间（`set_ground`，`ActorMotion::set_perch_surface` 用逆 actor 变换换算），任意 actor 缩放下都成立。`wing_phase()`、`time_at_phase()` 给静帧与序列选取上拍顶点。网格变体（`MotionDesc.variants`）：某些状态下显示另一份网格（例如单独生成的栖息网格），切换发生在混合的中点。

**人形移动**（`locomotion.rs`）：`set_locomotion(speed, turn_rate, dt)` 由控制器每 tick 调用一次。idle、walk、run 按速度混合，全部原地播放；步态相位按 速度/混合步幅 推进，因此播放速率跟随速度。run 与 walk 共享归一化相位，用左腿趾高曲线自动对齐相位偏移；没有 run clip 时用 walk × `run_rate` 代替。转弯时上身向内倾。单次动作（`set_action`：跳、攻击）以 crossfade 叠加在移动之上，clip 结束后交还；去掉水平根位移，保留竖直位移。**look-at**（`look_at.rs`）：胸、颈、头分摊转向目标，带偏航/俯仰限位和临界阻尼平滑（固定 tick），超出 `give_up_yaw_deg` 视为不在视野内，头回正；俯仰用平滑饱和（`限位·tanh(角/限位)`，默认上下各 25°，不会顶在限位上），目标高于 `give_up_pitch_deg`（默认 75°）前 20° 内渐出回正，避免对着屋顶上的龙把头仰到极限；可包住任意其他 driver。

**次级运动（C-0，`soft.rs`）**：Tripo 角色是一整块焊接网格，没有布料或头发骨骼。软区域按骨架和 bind 几何自动检测，也可以用 `agf-soft/0.1` 数据覆盖，然后作为额外的 palette 项进入蒙皮：每个软顶点保留原有蒙皮，把份额 `s`（附着处为 0，自由边为 1）交给一个软项 `T(位移) · 锚点 palette 项`。因此上一帧 palette（运动矢量）也覆盖次级运动。

区域有三类：
- `skirt`：骨盆周围一圈摆链。顶点筛选条件是在腿部胶囊半径的 1.3 倍之外、介于膝和骨盆之间，并排除手臂。
- `hair`：头后、颈以上，由头或颈主导的顶点。
- `flutter`：指链之间离骨骼较远的膜面，沿翼面法线做带种子的波动。

摆链求解：verlet，固定 120 Hz tick，段长约束，拉回动画 rest 形状，重力，相对风（`WindSample` trait，签名与 `wind::WindField::sample` 相同）和 actor 自身运动的阻力，并从骨架生成的腿部胶囊里推出来。actor 变换通过 `set_actor_transform` 传入（用于惯性），仿真只向前推进（时间回退或前跳超过 1 s 时复位），相同的求值时间序列结果相同。

实测：fighter 衣摆 1740 个顶点、头发 892 个，共 15 条链；wyvern 膜面 40,331 个顶点、7 个 cell。

**动画事件**（`ActorMotion::events(t0, t1)`、`Locomotion::drain_events()`）：
- 脚着地：按步态相位穿过各腿着地相位来判断。着地相位取自 walk clip 的趾高曲线，并标明是哪只脚。
- 扇翅下拍、起飞（takeoff 进行到 30 %）、着陆（land 进行到 65 %）：都按时间计算，可循环，时间窗口任意切分时结果一致。

**`actors[].motion` / `attach`**（`actor_motion.rs`、`agf-assets/src/actor_rig.rs`）：`MotionDesc{skeleton_map, flight, extra_clips, clips, root_motion, sockets, path}`；`ActorMotion` 给出 rig 的 pose driver 和 actor transform。飞行加路径时由 transform 负责滚转，pose 里只做次级动作。

**挂点与附件**（`attach.rs`）：挂点 = 骨骼名 + 局部偏移（清单 `sockets` 或 `agf-sockets/0.1` 文件）；握点 = 道具自身模型空间里的帧（清单 `grip` 或 `agf-grips/0.1`；约定 +Y 沿道具主轴离开手，+Z 为正面）。道具位置 = `父 placement · 骨骼帧（去掉缩放）· 挂点偏移 · 握点⁻¹`，同一道具可以放进不同挂点（手持与挂在腰侧只是两个挂点）。附件是普通 shape，和其他模型一样投射和接收阴影，每帧由 CPU pose 更新（与 palette 用的是同一个 `Rig::pose`）。未知挂点报 `SOCKET_UNKNOWN`，未知骨骼报 `SOCKET_BONE_MISSING`。

**渲染**：GPU 蒙皮沿用 §8.4 的路径（每个 mesh 的 joint 上限 128，palette 用 storage buffer），主通道、prepass 和阴影级联走同一个顶点函数，蒙皮 mesh 因此会写深度、投射阴影。Rig 上可以挂 `PoseDriver`；palette 按 mesh 身份区分，带 driver 的 rig 由一个 actor 独占。

**蒙皮运动矢量**（`motion.rs`、`motion.wgsl`）：在 prepass 之后、temporal 阶段开启（或设了 `Renderer::motion_vectors`）时，对有 palette 的 mesh 再画一遍。用上一帧的 palette（按绘制时间轮换；同一时间重绘时无运动）和上一帧的对象变换（场景 shape 数不变时为上一次上传的 instance 缓冲，作为 storage 按 instance 下标读取），以 LessEqual 加向相机方向的小深度偏移，对 prepass 深度做只读测试，写入 `Rgba16Float`：rg 为当前减上一帧的无抖动 uv，b 为已写标记。temporal resolve 在已写像素用这个速度，并跳过对它的视差遮挡测试（运动表面不在上一帧深度的位置），其他像素仍用相机重投影。`capture_motion()` 可读回该目标，用于测试和调试图。

**证据**：`docs/research/renders/p10-anim/`。

#### 8.3l 世界尺度森林：三层植被（P-14，见 ADR-029）

问题：手工布置的村落补丁（“盘子”）之外只有裸草地，龙追逐镜头里补丁外一直到地平线都是空山。目标：同一套生物群系规则覆盖整个地形，远处哪怕只是贴图也要读作大森林。

**数据**（`agf-world/0.1` 的 `forest`，字段与默认值见 `schemas/agf-world-v0.1.schema.json` 的 `forest` 与 `$defs/ForestBiome`；无 `forest` 的世界完全不变）：
- `biomes[]`（最多 3 个）：树种 → 权重（`trees.species` 或预设，与散布 / 补丁树同一解析，包与生长规则树都适用）、边缘树种 `edge_species`（密度低于 `edge_below` 时接管）、海拔窗口 `height_m`（两侧按 `height_blend_m` 软化，且分界线加噪声，林线不是等高线）、坡度 `slope_deg`、湿度窗口 `moisture`（1 = 水边，按 `moisture_range_m` 衰减并加噪声）、`spacing_m`、`scale`。
- `coverage`：大尺度 fbm 覆盖（`threshold` 越低林越多）、高频噪声做参差林缘、小尺度噪声挖出林中空地、`tone_frequency_per_km` 给相邻林分不同的明暗冷暖。
- `exclude`：道路（硬清空 `roads_m` + 田地带 `fields_m`）、水（`water_m` + 河岸草甸 `meadow_m`）、补丁（`patch_margin_m` + `patch_ramp_m`）、显式矩形；渐变终点按 `ragged_m` 噪声抖动。世界构建器另把已放置的建筑与障碍物（含将来的 `clearings`）作为清空区。
- `tiers`：`tile_m`、`near_m`、`impostor_m`、`fade_m`、`impostor_shadows`；`canopy`：`height_m`、`tile_m`、`texel_m`、`parallax`。

**一次规则求值，三层同源**（`agf-assets/src/forest.rs`）：`ForestField::evaluate` 在每个地面点给出密度、群系混合与林分色调；`bake` 在近场与远景环各自的高度网格上逐点求值（坡度用网格差分，到水距离用两遍 3-4 倒角距离变换），写成 RGBA8 掩膜（r 密度、g/b 群系 1/2 权重、a 色调）。远景层直接读这张掩膜；近层与 impostor 层在同一掩膜上摆树。摆树（`Placement::tile_trees`）：世界坐标抖动网格，单元 = 0.8 × 最小间距，每单元的候选是 (种子, 单元) 的纯函数；保留概率 = 掩膜密度 × (单元/群系间距)²；邻近规则只看其他单元的纯候选（0.55 × 间距内优先级高者胜），所以一块瓦片的树只取决于瓦片键，跨瓦片边界也满足间距；最后按精确规则硬排除（水下、道路 `roads_m` 内、清空区边距内）。实例色 `tree_tint(jitter, tone)` 与冠层烘焙共用，两层颜色分布一致。

**三层**（距离按相机到瓦片盒的三维距离）：
1. **近层（< `near_m`）**：瓦片里的树进每相机的形状尾部（`RivervaleWorld::update_lod`，与散布树同一条路径），用物种的完整网格 LOD 链（LOD0/LOD1/树冠代理/impostor），与“盘子”里的树完全同一资产。
2. **impostor 层（到 `impostor_m`）**：瓦片流入 `OutdoorScene.forest`（`ForestLayer`，内部可变，相机移动不重建场景）。渲染器（`agf-render/src/forest.rs`）按瓦片做视锥 + 外半径剔除，把可见瓦片的实例按网格拼进一个实例缓冲，**每个 impostor 网格一次实例化绘制**（不论多少瓦片），并进预通道与阴影级联（每级联同样拼接）。实例 tint.a = 2 标记森林层：`impostor.wgsl` 在 `[impostor_m - fade_m, impostor_m]`（帧 uniform yz）内按抖动淡出，完全淡出的树塌成一点；顶点着色器加廉价摆动 `impostor_sway`（与 `foliage_wind` 同一阵风律，ag/w1-wind-sway 的风场接入点）。用的是与近层同一张 impostor 图集与着色，两层交接处无可见差异。
3. **冠层（`impostor_m - fade_m` 之后到远景环外缘）**：`TerrainHeightfield.canopy`（`TerrainCanopy`）。每个场带自己的掩膜纹理（绑定 5），共享冠层瓦片数组（6 反照率+覆盖、7 法线+高度、8 重复三线性各向异性采样器）。顶点：`chunk_height` 在淡入带后按 `shell_m × smoothstep(密度) × 淡入 × 世界固定的树冠尺度起伏` 抬高地形（四叉树节点盒按壳高放宽），山脊与天际线成为起伏的树顶轮廓；阴影、预通道、GI 烘焙用同一顶点函数。片元：`chunk_canopy` 采样冠层瓦片（一步视差；两个群系层按掩膜混合），按林分色调调色，并按“稀林只留高冠”（冠高阈值随密度变化）决定覆盖；`apply_canopy` 把冠层反照率 / 法线 / 粗糙度混入地形着色，`canopy_transmission` 加与 impostor 相同的逆光透射；之后照常走 `shade_pbr`、雪、雾与空气透视、云阴影（地形接收什么冠层就接收什么）。林下地面（全部距离）：林地落叶层权重 + 遮蔽 + 反照率压暗。
冠层瓦片（`agf-assets/src/forest_canopy.rs`）由同一批物种 LOD0 的正上方正交视图（`impostor::top_view`，与 impostor 烘焙同一光栅器）按群系的树种权重、间距、缩放、随机朝向与实例色分布盖章合成，按高度取最高者，边缘环绕可平铺；冠间空隙存为暗林下色（冠均色 × 0.3），mip 远看就是森林该有的平均色。构建报告记录每层冠层与每个 impostor 图集的颜色均值 / 标准差。

**调试与门禁**：`TERRAIN_FOREST_DEBUG`（着色掩码位 16）把地形画成分类色：洋红 = 森林群系（密度 ≥ 0.3）但读作裸地，黄 = 冠层覆盖，深灰 = 其他。`agf scene-gate --forest-coverage` 每个镜头渲两帧（有树 / 两个树层都隐藏），`bare_fraction = 有树时洋红像素 / 无树时(洋红 + 黄)`（树只会遮挡地面，所以分母取无树帧），写进 `gate.json` 的 `forest_coverage` 并存两张分类图。`--forest-ablation` 增加 `forest:near_tier`、`forest:impostor_tier`、`forest:canopy`、`forest:far_vegetation`（后两者合计）消融与每层瓦片 / 实例 / 绘制数。`TERRAIN_SKIP_CANOPY`、`TERRAIN_SKIP_FOREST_IMPOSTORS` 为对应消融位。

**测试**：`agf_assets::forest::tests`（瓦片确定性、跨瓦片间距、排除区在掩膜与树上都成立、树密度跟随掩膜、粗细两张掩膜一致、距离变换精度）、`forest_canopy::tests`（确定性、可平铺、颜色保持）、`agf_render::forest::tests`（naga 校验森林涉及的着色器、层计数）、`world_builder::tests::forest_tiers_share_one_mask_and_respect_exclusions`（冠层掩膜与摆树掩膜逐字节相同、近层 / impostor 层均有树、无树在路 / 水上、重建确定、隐藏树后两层为空）与 `worlds_without_forest_are_unchanged`。

**证据与数字**见 `docs/research/renders/p14-forest/`（README 列出每张图与 gate.json）。

#### 8.3l 光照设计：灯光 rig、补光、曝光与色调（LIGHT-1）

问题（P-9 概念对照 v1，`docs/research/renders/light1/`）：整帧中位亮度比概念图低约 1.7 档，四分之一像素低于 0.003，城堡阴影面补光约差 5 倍，主光从城堡背后打来。下面的能力都是数据驱动的引擎能力，不是按场景手调。

- **灯光 rig（数据）**：`agf_assets::light_rig`。主光相对一个视角声明：`key_azimuth_deg`（俯视下绕主体的角度，0 = 从相机背后打来的正面光，+ = 相机左侧，±90 侧光，180 逆光）、`key_elevation_deg`、可选 `key_cct_k`（色温，经 Planck 轨迹拟合换成亮度归一的线性 sRGB，作为直射太阳色和天空的太阳色）、可选 `key_to_fill` 带（供 lint）。`solve(eye, target, rig)` 给出引擎约定的太阳方位/高度（朝向太阳的单位向量 `(-sin a·cos e, sin e, -cos a·cos e)`，与 `sky.sun_azimuth_deg` 相同），`describe` 是逆运算（报告现有太阳相对相机在哪）。世界级 `sky.light_rig`：`camera`（按世界文件的某个相机解）或 `approach: [[x,z],[x,z]]`（可玩世界：玩家沿主路走向城门时的视向，例如 rivervale 的城堡路），覆盖 `sun_azimuth_deg`/`sun_elevation_deg`。相机级 `light_rig`：scene-gate 对该镜头单独解太阳（英雄静帧），截完恢复世界太阳。`gate.json` 每个镜头写 `light`（太阳方位/高度、相对相机的主光方位、色温）。
- **主光强度与“主体在阳光里”**：rig 的 `key_illuminance_lux` 设直射太阳照度（引擎辐亮度 = lux/10000，Daylight 预设 26000）；天空补光由天空模型固定，所以这是满足 key-to-fill 带的那个旋钮（rivervale：48000 lux → 灰球 6.5:1）。`subject_in_sun: true`（+ `subject_radius_m`）：解算器用 CPU 云密度（`CloudLayer::optical_depth_cpu`）沿风向把整片云场平移（`CloudLayer::field_offset_m`，等价于云多飘了 dt 秒，只改 CPU 打包的风位移，不改云步进），直到主体及其周围五点的太阳可见度 ≥ 0.95；世界级 rig 以相机目标或进路终点为主体，镜头级 rig 以该镜头目标为主体。v1 的城堡正处在云影里（可见度 0.25），这是“影子不正常、整体发灰”的另一半原因。
- **补光**：阴影面的光 = 天空 SH9 漫反射（`sky_irradiance`，乘 AO）+ GI 探针的反弹（开启时）+ 固定 ambient。天空 IBL 由解析天空烘焙；体积云层开启时屏幕上的手绘积云被隐藏，此前 IBL 也就只烘焙晴空——50 % 云量的天空按晴空给补光。现在 IBL 烘焙时按体积云层的 `coverage` 画手绘积云（`OutdoorPass::ibl_cloud_coverage`，`water_refr.z`，进 IBL key），漫反射 SH 与反射都看到同云量的天空（统计等价，不跑云步进）。
- **曝光**：`render.auto_exposure.target_display` 是显示线性亮度目标（日间外景帧中位 0.10–0.13，rivervale 用 0.115）；`AutoExposure::with_display_target` 用 `tone.rs`（后处理链的 CPU 镜像：曝光、白平衡、AgX/ACES、饱和、对比、sRGB、LUT）二分求反，得到使显示值等于目标的场景值作为 key。配合 `low_fraction`/`high_fraction` 0.45/0.55 即按帧中位测光；`min_ev`/`max_ev` 钳位，窗口路径按 `speed_up/down` 平滑，离线截图 `instant`（scene-gate 总是）所以同 tick 确定。镜头的 LUT 参与求反。曝光与调色的来源统一在 `agf-client/src/shot_look.rs`（`auto_exposure`、`exposure_for_view`、`grade_for`）：离线英雄镜头与 play 的电影机位/玩家机位必须走同一函数（play 侧接入见 progress）。
- **曝光与入射测光的夹持**：`render.auto_exposure.incident_window_ev`：把按帧中位测得的曝光夹在 rig 推出的入射曝光（灰卡正对主光时等于 lint 的 `grey_target`，`shot_look::incident_grey`）±N 档内，满天空或满屏暗林的镜头不会被推离 rig 声明的光（rivervale 0.25 档）。平滑采用 Bevy 自动曝光的 EV 域适应曲线（离目标远时按 `speed_up/down` EV/s 线性，`transition_ev`（1.5）档内指数，ADR-031，`THIRD_PARTY.md`）。
- **色调曲线的趾部**：后处理的对比度原来是显示线性域 `(x - 0.5)·c + 0.5`，c = 1.08 时把所有低于 0.037 的值压成纯黑——这是 v1 里大片纯黑（树、阴影）的直接原因。现在对比度是绕中灰 0.18 的一对幂曲线（下方 `p·(x/p)^c`，上方镜像），斜率在支点为 c，0 与 1 不动，(0,1) 内严格递增，不会压黑也不会提前削顶（`post.wgsl` `grade_contrast` 与 `tone.rs` 同式，单测覆盖）。这改动影响所有开后处理的场景（共享色调代码）。AgX 自身的趾部保留（场景 0.01 → 显示约 0.006）。
- **AgX**：`PostFx.agx` 保持既有 AgX/ACES 选择。只有 `render.look.enabled: true` 才在 AgX 路径使用 Filament 转换和 ASC CDL（`base`/`none`、`punchy`、`golden`，可独立覆盖 slope、offset、power、saturation）；省略或设为 false 时，即使旧世界已留有 look 字段，也保持原先的 AgX 和显示空间对比度/饱和度。启用后不再叠加这两个显示空间参数；逐镜头曝光偏置和 LUT 仍独立生效。
- **光照校准与 lint**：`agf scene-gate --calibrate on|all`（`lighting_lint.rs`）在镜头目标方向、第一表面之前放 18 % 灰球、0.9 白球和铬球（各约画面高 7 %）。测量走后处理的校准探针（`Renderer::lighting_probe_scale`，`post.wgsl` `extra.w`）：输出 色调映射前、所有曝光系数之后 的线性值，不做色调映射、调色、bloom、暗角；只计 prepass 深度等于球面的像素。报告灰球受光面（n·l > 0.7）与背光面（n·l < -0.25）、key-to-fill = 受光/背光、白球受光减背光的主光色温与背光面的补光色温，以及该镜头本身成片的帧中位、p5、纯黑占比；另存 `<shot>-calib.jpg`（带球成片）与 `<shot>-calib-probe.png`。阈值是数据（`examples/lighting/daylight.lint.json`，表见 docs/09 §7.5）。球落在投影阴影里时状态为 `ball_in_cast_shadow`，不判定。可选基岩开启时，`gate.json` 的 `rock_albedo` 用与着色器相同的公式测量岩槽分级后的线性反照率均值，并在超出 `rock_mean_luminance` 时把 `pass` 记为 false；裂缝压暗和光照不计入。
- **植被**：叶卡的阳光透射用 `mix(0.25, 1, 级联阴影) × 云影`（多层叶片仍透过约四分之一的阳光），冠层自遮蔽环境光下限 0.3（`model.wgsl`），树冠内部不再全黑。
- **探针 GI 的现状**：rivervale 开 GI 时阴影面补光减半（灰球 key:fill 6.5 → 14，纯黑 1.2 % → 9 %，`docs/research/renders/light1/gi-ab/`），天空可见度遮挡过强、反弹偏弱；在 GI 负责方修好之前 rivervale 保持 GI 关闭。
- **反照率 lint**：`tools/albedo_lint.py <library>` 读模型库的底色贴图（乘 baseColorFactor，转线性），按 `material_families` 的族掩码逐族统计中位/p5/低于 0.03 的占比与 `baked_shading_ev`（1/32 盒式模糊后 p90/p10 的档数，衡量烘焙进底色的大尺度明暗）；族/模型到区间的映射按精确名字写在 `examples/lighting/albedo-bands.json`。修正走世界的材质层（`compounds[].stone_grade` 等），不改贴图。

#### 8.3n 世界尺度森林：三层植被（P-14，见 ADR-036）

问题：手工布置的村落补丁（“盘子”）之外只有裸草地，龙追逐镜头里补丁外一直到地平线都是空山。目标：同一套生物群系规则覆盖整个地形，远处哪怕只是贴图也要读作大森林。

**数据**（`agf-world/0.1` 的 `forest`，字段与默认值见 `schemas/agf-world-v0.1.schema.json` 的 `forest` 与 `$defs/ForestBiome`；无 `forest` 的世界完全不变）：
- `biomes[]`（最多 3 个）：树种 → 权重（`trees.species` 或预设，与散布 / 补丁树同一解析，包与生长规则树都适用）、边缘树种 `edge_species`（密度低于 `edge_below` 时接管）、海拔窗口 `height_m`（两侧按 `height_blend_m` 软化，且分界线加噪声，林线不是等高线）、坡度 `slope_deg`、湿度窗口 `moisture`（1 = 水边，按 `moisture_range_m` 衰减并加噪声）、`spacing_m`、`scale`。
- `coverage`：大尺度 fbm 覆盖（`threshold` 越低林越多）、高频噪声做参差林缘、小尺度噪声挖出林中空地、`tone_frequency_per_km` 给相邻林分不同的明暗冷暖。
- `exclude`：道路（硬清空 `roads_m` + 田地带 `fields_m`）、水（`water_m` + 河岸草甸 `meadow_m`）、补丁（`patch_margin_m` + `patch_ramp_m`）、显式矩形；渐变终点按 `ragged_m` 噪声抖动。世界构建器另把已放置的建筑与障碍物（含将来的 `clearings`）作为清空区。
- `tiers`：`tile_m`、`near_m`、`impostor_m`、`fade_m`、`impostor_shadows`；`canopy`：`height_m`、`tile_m`、`texel_m`、`parallax`。

**一次规则求值，三层同源**（`agf-assets/src/forest.rs`）：`ForestField::evaluate` 在每个地面点给出密度、群系混合与林分色调；`bake` 在近场与远景环各自的高度网格上逐点求值（坡度用网格差分，到水距离用两遍 3-4 倒角距离变换），写成 RGBA8 掩膜（r 密度、g/b 群系 1/2 权重、a 色调）。远景层直接读这张掩膜；近层与 impostor 层在同一掩膜上摆树。摆树（`Placement::tile_trees`）：世界坐标抖动网格，单元 = 0.8 × 最小间距，每单元的候选是 (种子, 单元) 的纯函数；保留概率 = 掩膜密度 × (单元/群系间距)²；邻近规则只看其他单元的纯候选（0.55 × 间距内优先级高者胜），所以一块瓦片的树只取决于瓦片键，跨瓦片边界也满足间距；最后按精确规则硬排除（水下、道路 `roads_m` 内、清空区边距内）。实例色 `tree_tint(jitter, tone)` 与冠层烘焙共用，两层颜色分布一致。

**三层**（距离按相机到瓦片盒的三维距离）：
1. **近层（< `near_m`）**：瓦片里的树进每相机的形状尾部（`RivervaleWorld::update_lod`，与散布树同一条路径），用物种的完整网格 LOD 链（LOD0/LOD1/树冠代理/impostor），与“盘子”里的树完全同一资产。
2. **impostor 层（到 `impostor_m`）**：瓦片流入 `OutdoorScene.forest`（`ForestLayer`，内部可变，相机移动不重建场景）。渲染器（`agf-render/src/forest.rs`）按瓦片做视锥 + 外半径剔除，把可见瓦片的实例按网格拼进一个实例缓冲，**每个 impostor 网格一次实例化绘制**（不论多少瓦片），并进预通道与阴影级联（每级联同样拼接）。实例 tint.a = 2 标记森林层：`impostor.wgsl` 在 `[impostor_m - fade_m, impostor_m]`（帧 uniform yz）内按抖动淡出，完全淡出的树塌成一点；顶点着色器加廉价摆动 `impostor_sway`（与 `foliage_wind` 同一阵风律，ag/w1-wind-sway 的风场接入点）。用的是与近层同一张 impostor 图集与着色，两层交接处无可见差异。
3. **冠层（`impostor_m - fade_m` 之后到远景环外缘）**：`TerrainHeightfield.canopy`（`TerrainCanopy`）。每个场带自己的掩膜纹理（绑定 5），共享冠层瓦片数组（6 反照率+覆盖、7 法线+高度、8 重复三线性各向异性采样器）。顶点：`chunk_height` 在淡入带后按 `shell_m × smoothstep(密度) × 淡入 × 世界固定的树冠尺度起伏` 抬高地形（四叉树节点盒按壳高放宽），山脊与天际线成为起伏的树顶轮廓；阴影、预通道、GI 烘焙用同一顶点函数。片元：`chunk_canopy` 采样冠层瓦片（一步视差；两个群系层按掩膜混合），按林分色调调色，并按“稀林只留高冠”（冠高阈值随密度变化）决定覆盖；`apply_canopy` 把冠层反照率 / 法线 / 粗糙度混入地形着色，`canopy_transmission` 加与 impostor 相同的逆光透射；之后照常走 `shade_pbr`、雪、雾与空气透视、云阴影（地形接收什么冠层就接收什么）。林下地面（全部距离）：林地落叶层权重 + 遮蔽 + 反照率压暗。
冠层瓦片（`agf-assets/src/forest_canopy.rs`）由同一批物种 LOD0 的正上方正交视图（`impostor::top_view`，与 impostor 烘焙同一光栅器）按群系的树种权重、间距、缩放、随机朝向与实例色分布盖章合成，按高度取最高者，边缘环绕可平铺；冠间空隙存为暗林下色（冠均色 × 0.3），mip 远看就是森林该有的平均色。构建报告记录每层冠层与每个 impostor 图集的颜色均值 / 标准差。

**调试与门禁**：`TERRAIN_FOREST_DEBUG`（着色掩码位 16）把地形画成分类色：洋红 = 森林群系（密度 ≥ 0.3）但读作裸地，黄 = 冠层覆盖，深灰 = 其他。`agf scene-gate --forest-coverage` 每个镜头渲两帧（有树 / 两个树层都隐藏），`bare_fraction = 有树时洋红像素 / 无树时(洋红 + 黄)`（树只会遮挡地面，所以分母取无树帧），写进 `gate.json` 的 `forest_coverage` 并存两张分类图。`--forest-ablation` 增加 `forest:near_tier`、`forest:impostor_tier`、`forest:canopy`、`forest:far_vegetation`（后两者合计）消融与每层瓦片 / 实例 / 绘制数。`TERRAIN_SKIP_CANOPY`、`TERRAIN_SKIP_FOREST_IMPOSTORS` 为对应消融位。

**测试**：`agf_assets::forest::tests`（瓦片确定性、跨瓦片间距、排除区在掩膜与树上都成立、树密度跟随掩膜、粗细两张掩膜一致、距离变换精度）、`forest_canopy::tests`（确定性、可平铺、颜色保持）、`agf_render::forest::tests`（naga 校验森林涉及的着色器、层计数）、`world_builder::tests::forest_tiers_share_one_mask_and_respect_exclusions`（冠层掩膜与摆树掩膜逐字节相同、近层 / impostor 层均有树、无树在路 / 水上、重建确定、隐藏树后两层为空）与 `worlds_without_forest_are_unchanged`。

**证据与数字**见 `docs/research/renders/p14-forest/`（README 列出每张图与 gate.json）。

#### 8.3o 物理天空与空气透视：Hillaire 2020 LUT（ATMOS，见 ADR-037）

问题：解析天空（天顶/地平两色渐变 + 手调太阳光晕）与太阳、云、雾各自取色，天空发灰（英雄镜头天空饱和度 0.079 对概念图 0.13，天空 p99 0.44 对 0.82）。现在天空、太阳、云的光照与雾都由同一个大气介质算出。全部默认关闭（`AtmosphereScattering::enabled = false`），关闭时逐字节不变（GPU 测试 `atmosphere_gpu`）。

- **介质（数据）**：世界文件 `atmosphere.scattering`（schema 同名）：行星半径 6360 km、大气厚 100 km、海平面世界 Y、地面反照率 0.3；Rayleigh 散射 (5.802, 13.558, 33.1)×10⁻⁶/m、标高 8 km；Mie 散射 3.996×10⁻⁶/m、吸收 0.444×10⁻⁶/m、标高 1.2 km、Cornette-Shanks g = 0.8；臭氧吸收 (0.650, 1.881, 0.085)×10⁻⁶/m、25 km 处帐篷形、全宽 30 km（Hillaire 2020 的地球值）。字段全部可选，缺省即地球。
- **四张表（`atmosphere.rs` / `atmosphere.wgsl`，计算着色器，移植自 Bevy v0.19.1，THIRD_PARTY.md）**：透射率 256×128（Bruneton 参数化，40 步）与多次散射 32×32（64 方向 × 20 步，几何级数）只在介质改变时重算；天空视图 400×200（地平线加密的纬度映射，24 步二次分布，含地面反射）与空气透视体 32×32×32（相机视锥 froxel，按距离线性分片到 `aerial_max_distance_km`（32 km），每片 10 步，对数存储）每帧重算。所有表都是“单位大气层顶太阳照度”下的辐亮度，使用处乘大气层顶照度。
- **单位（与 LIGHT-1/LIGHT-2 一致）**：引擎照度 = lux / 10000，引擎辐亮度 = nits / 10000。`sun_illuminance_at = ground`（缺省）：灯光 rig 的 `key_illuminance_lux` 就是相机处的直射太阳照度（LIGHT-1 的 key:fill 标定不变），大气层顶照度 = 它 / 透射率亮度；`space`：给的是大气层顶照度（地球约 128 000 lux），地面值随太阳高度自然变暗变红。透射率亮度低于 5 % 时按 5 % 计，避免日落时层顶照度发散。
- **太阳（一个来源）**：直射太阳的颜色 = 相机高度处沿太阳方向的透射率按亮度归一（CPU 镜像 `AtmosphereScattering::sun`，与 GPU 透射率表同式，单测对照），写进光照组的 `sun_color` 与 `lighting.sun.w`；开启时取代 rig 的 `key_cct_k`（`gate.json` 的 `light.atmosphere` 记录透射率、色温、层顶与地面照度）。日盘：相机处太阳照度 / 日盘立体角（真实半径 0.2725°，或 `sky.sun_disc_deg`），临边昏暗，上限 `sun_disc_radiance_cap`（引擎单位 2000，半浮点余量与泛光）。
- **天空与 IBL**：`outdoor.wgsl eval_sky_cov` 用天空视图表代替渐变和手调 Mie 光晕；手绘积云与远山的天顶色、地平色、受光白色改为表中的天顶/地平辐亮度与“正对太阳的白色朗伯面”（太阳照度/π）。天空 IBL 烘焙同一函数，所以 SH9 漫反射补光、反射与体积云的环境光（`sky_irradiance`）都来自这张表；IBL 键含介质、层顶照度与相机高度（50 m 量化）。
- **空气透视**：开启时 `apply_atmosphere` 的距离雾由空气透视体给内散射（首片向相机线性淡出，同 Bevy），透射率按同一 Rayleigh+Mie 介质的闭式路径积分（近地短段精确）；取代 `atmosphere.aerial_perspective` 的闭式模型。体积云在其平均距离上调用同一函数。
- **雾**：高度雾的颜色改为同一大气照亮的雾：天空 SH9 上下半球的各向同性份额 + 相机处太阳经 HG(g = 0.6) 前向散射；户外远景雾（`aerial_fog_density`）的颜色取天空视图表在该方向地平线略上方的辐亮度。雾的密度仍是原数据。
- **绑定**：空气透视体在光照组绑定 19（模型管线采样纹理 16 个，正好在默认上限内）；天空视图表与其采样器（u 重复、v 夹紧）在户外组 2 的绑定 9、10（分块地形的场组同号；5–8 是 P-14 的森林掩膜与冠层，合并时由 5、6 改号）。
- **与云的分工**：云的步进与着色归 CLOUD-LOOK（`ag/cloud-look`）；这里只提供输入：`sun_radiance() × lighting.sun.w` 已是大气给出的相机处太阳，`sky_irradiance` 来自由天空视图表烘焙的 IBL，云的空气透视走空气透视体。云层高度（1–2 km）处透射率比地面高约 1–3 %，未单独计入。
- **实测与证据**：`docs/research/renders/atmos/`（leehowpc RTX 5080 DX12；英雄镜头与日落视角前后、天空指标表、回归表），见 progress。

#### 8.3p 环境风：转子与旗布

- `wind.rotors[]` 用放置节点 ID 指定一个刚体网格。已有独立帆节点时直接绑定；组合网格可指定 `split_plane_z_tol_m`，装载时把局部 Z 薄片内完整三角形拆为 `<node>.rotor`，塔身保留原 ID。枢轴按局部米指定；拆分失败给出诊断，不修改塔身。只有拆分件停用原整网格 LOD，避免恢复静止帆。
- 每帧转子只写 `base × T(pivot) × R(angle) × T(-pivot)`，包括地面高度、朝向和缩放，不重新生成网格。角度按 30 Hz 绝对时间网格积分：轮毂阵风驱动速度经 1.1 s 低通，再应用 `cut_in_m_s`、`rpm_per_m_s` 和 `max_rpm`。保留试验分支一小时求值上限，不把当前积分成本当作已测性能。在目标风速下，通过帆半径和 RPM 调到约 1.5–2 倍风速；不是所有风速强制同比。
- `flags[]` 缺省为空。`kind: "pole"` 由材质 mode 4 运行 GPU 旗面波，`uv1.x` 是距旗杆的距离比例，0 一侧不动。主绘制、预通道和投影共用顶点入口。 `kind: "banner"` 保留顶部固定的垂布摆动。`motion: "cloth"` 显式启用同一静止网格上的固定步长 CPU 小布料对照，禁用该旗的 shader 位移；无自碰撞；有风时每次求值从 `t - 1 s` 的静止姿势和零速度开始，以 120 Hz 固定步预演至 `t`，使用绝对时间采样风场，不继承上一帧。静风直接复用静止网格。这不是转子动画路径。旗的布置可以使用世界坐标，也可在命名宿主的 AABB 顶部加世界坐标偏移。
- 新配置不改既有草和树的变形公式。缺省无转子/旗，且静风停止新风驱动；视觉恒等与实际旗面可见性由独立 GPU 门禁确认。结构性风/旗配置修改进入整世界重建，复用可用的地形缓存。

#### 8.3r SMAA 1x（默认关）

世界字段 `render.smaa` 可取 `off | low | medium | high | ultra`，缺省为 `off`。开启时，共用的 `encode_scene_to` 在色调映射或显示转换之后、UI 合成之前执行亮度边缘检测、混合权重计算和邻域混合。邻域混合使用 `Rgba8Unorm` 的 gamma 编码图像。原生 UI 独立视口和普通帧均复制各自本次写入的 SDR 纹理；预设改变会使原生 UI 的场景缓存失效。

首次启用时按需创建三张全分辨率纹理（SDR 拷贝、RG8 边缘、RGBA8 权重）、两张小查找表（面积 160×560 RG8、搜索 64×16 R8）和一个 1×1 占位纹理。关闭时不调度三遍绘制或创建新中间纹理；已创建的资源可供后续启用复用。不占用地形或模型管线的采样纹理槽。来源与许可见 `THIRD_PARTY.md`。

#### 8.3s 统一超分接口与 AMD FSR 1.0 / FSR 2（TAAU）（默认关）

世界字段 `render.upscale` 接受 `{ mode, quality, render_scale, sharpness, fallback }`，缺省或 `mode: "off"` 时不改变原生渲染路径、不创建超分管线、不分配输出分辨率中间纹理。`mode` 可取 `off | fsr1 | fsr2 | dlss | xess | metalfx`，`quality` 可取 `native (100 %) | ultra_quality (77 %) | quality (67 %) | balanced (59 %) | performance (50 %)`，`render_scale` 可覆盖 `[0.5, 1.0]`，`sharpness` 在 `[0, 1]` 内控制 RCAS 锐化强度。

运行时能力与厂商钩子探测（`Renderer::vendor_upscaler_probes` / `upscaler_capabilities` / `probe_upscaler`）按当前后端、厂商、编译特性与外部 SDK 路径如实报告可用性：纯 WGSL 的 `fsr1`（EASU 12-tap 各向异性 Lanczos2 空间上采样 + RCAS，带可逆感知色调映射）与 `fsr2`（纯 WGSL 时间抗锯齿超分 TAAU：Halton 亚像素抖动、深度与蒙皮运动重投影、YCoCg 3×3 方差裁剪、去遮挡与 RCAS，均运行于 HDR 目标之后、景深与色调映射之前，并与 `render.smaa`、4× MSAA 兼容）在 DX12、Vulkan、Metal 全后端可用；尚未链接外部原生 SDK 或系统框架的 `dlss`、`xess`、`metalfx` 保留独立编译门控特性与钩子接口，明确报告 `Unavailable(reason)`，绝不伪造可用。`fallback` 默认 `strict`（门禁中不可用即显式报错，不静默替换）；交互式场景可显式选择 `fsr2`、`fsr1` 或 `off`，并在 `UpscaleStatus.fallback_reason` 记录原因。源码与 MIT 许可见 `THIRD_PARTY.md`。

### 9 截图完成与诊断

#### 9.1 必须跨过的完成边界

一次 capture 的状态依次为 `WaitingForResources → FrameEncoded → Submitted → Mapping → Written` 或 Failed。资源 Ready、场景 generation、要求 revision、相机、viewport、presentation tick、pipeline generation 均满足后才编码。UI 先完成合成，随后 copy final_sdr 到 staging buffer；提交该 command buffer 后启动 map，事件循环或离屏 runner 持续有限 polling。

RGBA8 的无 padding 行长为 `width*4`，copy 行长按 `align_up(width*4,256)` 分配；乘法与总字节数检查溢出和预算。wgpu 的 buffer-texture copy 要求 bytes_per_row 按 256 对齐，`Queue::write_texture` 不受此同一约束。[R-S6] 写 PNG 时逐行去除 padding，尺寸不是 64 的倍数也必须正确。

map 成功后读取范围、复制 CPU 字节、释放 BufferView、unmap，才将 staging buffer 还池。映射 buffer 与 GPU 使用互斥；不得依赖“已经 sleep 100 ms”。[R-S7] Capture 超时报告等待阶段和未满足条件；取消、device loss、target generation 变化必须清理请求，并禁止把旧图写入新请求文件。

#### 9.2 证据

每张 capture 至少伴随以下信息：fixture/case ID、commit/lock hash、content/cook hash、frame/tick/revision、scene generation、render profile、execution path、viewport physical size/DPI、相机、device epoch、backend/adapter、shader/layout/pipeline fingerprint、资源 ready 列表、GPU error scopes、图片 sha256。

开发检查可输出 normals、depth、shadow、wireframe 替代几何、bounds、pick proxy 等诊断图。它们是旁路证据，不改变正式捕获结果。GPU depth 调试图应通过可控 shader 映射到颜色再读回，不假设所有后端允许任意原始 depth copy。

### 10 错误定位与缓存

Shader/module/pipeline 建立使用 wgpu 的受检查 API、error scope 和 uncaptured-error 回调；首版不使用 unchecked 或 passthrough shader API。[R-S8] 给资源和 pass 加稳定 label，诊断含 asset/shader path、entry、layout version、profile、device epoch 和 frame ID，方便 Agent 定位到修改点。

CPU pipeline cache key 至少包含 WGSL 源 hash/entry、shader feature、vertex layout、bind layout version、target/depth format、sample count、blend/depth/cull 状态。任何一项改变都失效。设备级 GPU pipeline 对象不跨 device epoch 复用；可选驱动二进制缓存要额外绑定 backend、adapter/driver 和 wgpu 版本，并允许删除缓存重新构建。先实现内存 cache，不把跨设备持久 shader cache 当成首版前置任务。

**DX12 着色器编译器（WARMSTART，实测见 09 §10.3）**：wgpu 30 在 DX12 上把 WGSL 经 naga 转 HLSL，再在创建管线的线程上编译；默认 `Dx12Compiler::Auto` 在 PATH 上找不到 `dxcompiler.dll` 时退回 FXC，用 FXC 编我们的管线每次启动约 100 s。`agf_render::instance` 在 Windows 上改用 DXC，查找顺序：`AGF_DXC_DIR`、可执行文件旁、Windows SDK `bin\<ver>\x64`（≥ 10.0.26100，即 DXC 1.8.2502，wgpu 30 的最低版本；`dxil.dll` 负责签名，其目录放到进程 PATH 最前）。SDK 的 `Redist\D3D\x64` 里是 DXC 10.0.19041，太旧，不用；被 wgpu 拒绝的 DXC 会让 DX12 一个适配器都没有，所以先在临时 instance 上探测，不行就退回 FXC 并打一行日志。可再分发 DXC 的情况见 `THIRD_PARTY.md`。`WGPU_DX12_COMPILER` 或 `agf --dx12-compiler fxc|dxc|auto` 可显式覆盖。所选编译器写进 `agf --build-info` 和报告的 `startup.dx12_shader_compiler`；换编译器属于执行路径变化，像素对比只在同一编译器下成立（等价性实测见 09 §10.3）。wgpu 30 的 `PipelineCache` 只有 Vulkan 实现，DX12 的 `create_pipeline_cache` 是空桩，DXIL→GPU 这一步由驱动自己的着色器缓存负责。GI 烘焙管线（网格地形、分块地形、网格体素化）改为首次使用时才创建（`lazy.rs`），绝大多数世界不开 GI。

资源内存报告区分 CPU bytes、GPU 已申请估算值、池内可复用容量与等待退役容量。后两者不等于泄漏；持续增长到退出才释放也不能因为“有引用计数”便判无泄漏。09 的往返场景和 soak 对比稳定状态容量。

### 11 研发扩展合同

每个实验提交包含假设、影响的 pass/资源、启用条件、同功能同质量的对照、正确性 oracle、预期性能指标、已跑环境、关闭方式。先固定一个可复现的输入，再开发实验；修改基线不能替代解释差异。失败时用 feature/配置关闭即可回到正式路径，业务协议和内容 ID 不变。

优先实验方向可以是 instancing、GPU culling、indirect draw、地形分块、特殊材质与风格化 pass、GPU 社会模拟数据可视化。加入 compute pass 时必须声明读写 buffer、producer/consumer 顺序、结果被哪一帧消费和过载策略。

同进程模拟若与 renderer 共用兼容 wgpu、同一 Device/Queue，可通过明确的 typed buffer/view 和所有权合同减少 CPU 往返；由单一提交协调器安排 compute→render 的顺序。不是把任意 wgpu Buffer 或显卡地址放进 JSON。跨进程、跨 Device、跨 API 不承诺零拷贝，首版 SSE 数据合同保持不变。

### 12 渲染实现检查点

R 编号用于实现级证据，与 09 的 G 编号覆盖关系由验收报告记录。每个用例应有独立的故障样本或明确的解析期望。

| ID | 最小测试 | 必须发现的错误 |
| --- | --- | --- |
| R-001 | 已知清屏色、奇数宽 capture | 未完成 GPU 读取、行 padding 或通道顺序错误 |
| R-002 | CPU offset + GPU sentinel | Rust/WGSL layout、矩阵转置、动态 offset 错误 |
| R-003 | 近远平面与非对称轴标 | 错误深度范围、左右/前后翻转 |
| R-004 | 颜色梯度、0.5 alpha 色块、egui 色块 | 双重 sRGB、alpha premultiply 重复或 UI 路线混用 |
| R-005 | 同位置不同 layer 的 sprites | 不稳定排序或不合法合批重排 |
| R-006 | atlas 非方帧、pivot、翻转、alpha 空洞 | frame/pivot/UV 与点击不一致 |
| R-007 | 同 profile reference/optimized | culling、实例索引或 batching 改变可见结果 |
| R-008 | 金属/粗糙度/法线/AO 独立色卡 | glTF 通道、缺省值、normal basis 误读 |
| R-009 | mask 主 pass 与 shadow | 阈值/alpha 路线不一致，镂空被画实 |
| R-010 | 前后两个透明面与遮挡物 | blend 排序、错误深度写入 |
| R-011 | 两 joint 不对称骨架固定三时刻 | inverse bind、joint 顺序、重复 world 变换错误 |
| R-012 | STEP/LINEAR/CUBICSPLINE 小 clip | 时间边界、四元数与 cubic tangent 缩放错误 |
| R-013 | resize、最小化、恢复、DPI 切换 | 0×0 target、旧 viewport、输入偏移 |
| R-014 | 删除对象并复用 slot | 失效 generation 句柄命中新资源 |
| R-015 | 场景切换中完成旧上传 | 过期资源重新生成到当前场景 |
| R-016 | shader 编译失败后修复 | 半提交 candidate、旧有效画面丢失 |
| R-017 | capture 中取消/注入 device loss | 悬挂 map、复用 staging、伪造成功截图 |
| R-018 | 同资产 100 实例反复进出场景 | 重复纹理、CPU/GPU 容量持续增长 |
| R-019 | CPU pick 隐藏/block/passthrough | 看不见的对象可选、点击穿透规则错误 |
| R-020 | reference profile 与 standard profile | 不支持能力被静默降级、报告 profile 不真实 |

### 13 官方参考

访问日期 2026 年 11 月 21 日。这里的 API 和格式事实与 AGF 的设计公式、限制和默认值分开；后者是本项目需要实现并验证的决策。

- R-S1 [wgpu 30.0.2：后端、深度与 Surface 颜色](https://docs.rs/wgpu/30.0.2/wgpu/)
- R-S2 [W3C WGSL：host-shareable 布局与对齐](https://www.w3.org/TR/WGSL/#alignment-and-size)
- R-S3 [egui-wgpu Renderer：目标格式与提交阶段](https://docs.rs/egui-wgpu/latest/egui_wgpu/struct.Renderer.html)
- R-S4 [Khronos metallic-roughness Schema](https://github.com/KhronosGroup/glTF/blob/main/specification/2.0/schema/material.pbrMetallicRoughness.schema.json)
- R-S5 [Khronos skin Schema](https://github.com/KhronosGroup/glTF/blob/main/specification/2.0/schema/skin.schema.json)
- R-S6 [wgpu COPY_BYTES_PER_ROW_ALIGNMENT](https://docs.rs/wgpu/latest/wgpu/constant.COPY_BYTES_PER_ROW_ALIGNMENT.html)
- R-S7 [wgpu Buffer mapping](https://docs.rs/wgpu/latest/wgpu/struct.Buffer.html)
- R-S8 [wgpu Device 错误处理与 shader 创建](https://docs.rs/wgpu/30.0.2/wgpu/struct.Device.html)

- R-S9 [wgpu CurrentSurfaceTexture：Outdated、Lost 与其他结果](https://docs.rs/wgpu/30.0.2/wgpu/enum.CurrentSurfaceTexture.html)

## 09 测试体系

> 设计版本：v0.2；测试合同：`agf-test/0.1`。本章是待实现的测试体系，具体 JSON 字段由 [10 测试合同](#10-机器测试合同) 定义。本次交付中实际存在的合同校验脚本，只证明文档、Schema 与示例相符，不表示已经实现或运行 AGF 引擎。

### 1 测试要解决的产品问题

本项目按“AI 能持续产出实现，验证能力决定迭代速度”的目标设计工作流。需要缩短的是一次改动从提出、编译、暴露问题到确定原因的总时间。生成代码的速度、缺陷率和真实图形兼容性仍需要通过实施记录判断，不预先承诺固定开发工期。

缩短测试周期采用四个具体手段：让大部分语义错误在无 GPU 环境暴露；把 GPU 错误收敛到小场景和明确不变量；根据依赖选择足够的回归集合；每次失败自动生成可重放证据。测试通过后的人工工作主要集中在真实平台输入、可读性和美术判断上。

实施后记录以下指标，不只统计测试数量：

| 指标 | 起止与用途 |
|---|---|
| 首次有效反馈时间 | 从改动保存到首个相关检查结果；把编译、队列等待、执行分别计时 |
| 失败定位时间 | 从失败到能够命名责任层与最小复现；用来衡量日志和 replay 是否有效 |
| 修复闭环时间 | 从失败到相关回归通过；不能只报告单个测试执行耗时 |
| 测试不稳定率 | 同一构建、输入和资格环境产生不同结果的次数占比 |
| 缺陷逃逸 | 合并后才发现、此前本应被已声明断言覆盖的错误 |
| 证据完备率 | 需要 GPU、窗口、真实后端的必需项中，有相应实际运行证据的比例 |

这些指标不应变成“删慢测试”“减少断言”“抹掉第一次失败”的激励。运行报告保留原始结果；优化测试时间也必须保持相同风险覆盖。

### 2 可测试性必须进入运行时结构

#### 2.1 七个必要接缝

| 接缝 | 生产实现 | 测试控制 | 禁止的替代方式 |
|---|---|---|---|
| `Clock` | 单调时间；表现插值与网络超时各有明确用途 | 固定 tick 驱动表现；可推进的逻辑时钟驱动超时 | 用大量 `sleep` 期待异步工作完成 |
| `IdSource` 与随机源 | 生成会话内局部 ID、配方随机数 | 固定 seed、记录算法版本 | 把系统时间混进期望结果 |
| 传输边界 | 正式 HTTP POST 与 SSE 客户端 | 纯消息 replay；独立 mock HTTP 服务；故障代理 | 只调用返回成功的假网络函数 |
| 资源服务 | 相同的读取、校验、cook、缓存和 GPU 上传路径 | 临时项目根目录、受控 I/O 延迟、损坏 fixture | 测试专用绕过导入校验的“好资源”入口 |
| 输入边界 | winit 事件规范化为运行时输入 | 规范化指针/按键/文本事件注入 | 把语义命令注入成功当成鼠标命中成功 |
| 渲染入口 | `RenderSnapshot` 加帧参数进入自研 renderer | 同入口渲染到离屏目标；参考与优化执行路径 | 另写一套截图专用渲染逻辑 |
| 只读观察接口 | 读取当前语义状态、资源状态、拾取结果、统计与诊断 | 有限 JSON Pointer 断言和证据导出 | 通过 inspect 修改权威状态以让断言通过 |

测试钩子必须接在真实逻辑边界。调度、状态归约、场景提取、资源上传、绘制和 UI 合成不能各自另有一个简化“测试版本”。小型参考算法只服务于特定 oracle，例如单物件逐个绘制、解析射线求交；它们不发展成第二个完整游戏引擎。

`agf-core` 的正确性测试不得初始化 `wgpu`、创建窗口或启动系统字体服务。`agf-render` 可以包含不申请 GPU 的 CPU 规划测试，真实 GPU 测试则必须有独立标签和能力条件。`agf-testkit` 是开发测试依赖，不得被核心反向依赖。`agf-cli` 的测试命令由 `test-tools` feature 提供；普通玩家发行包不必携带测试 fixture、故障注入器和基线审批工具。

#### 2.2 观察量与权威边界

观察接口应分开提供语义、渲染、输入与证据域，完整字段见 10。至少能确认当前 session/epoch/seq/revision、对象 ID 和状态、选择集合、待处理命令、当前场景与 profile、资产代数、帧号、GPU 设备代数、UI 焦点、最近拾取候选和诊断。

观察数据只能包含该客户端获准收到的可见状态。测试服务中的秘密对象可以用于验证不披露，但不能经由 debug inspect 绕过协议进入客户端。生产日志不得记录 token 或默认保存玩家完整自由文本；复现包显式记录脱敏策略。脱敏包若改变输入含义，应标记为不能逐字重放并保留可人工构造的最小公开 fixture。

### 3 六层测试与各自能证明的事情

| 层 | 内容与运行条件 | 能证明 | 不能证明 |
|---|---|---|---|
| L0 合同与静态检查 | Schema、fixture、依赖边界、格式、编译、WGSL 校验 | 类型/格式一致、支持范围明确、依赖可构建 | 游戏逻辑、GPU 图像或真实输入正确 |
| L1 纯 CPU 语义 | reducer、命令状态机、坐标、资产解析、性质测试 | 权威状态与确定性算法符合合同 | GPU 能执行 shader；桌面窗口可用 |
| L2 组件与受控服务 | 正式传输对 mock 服务、cook/cache、输入路由、资源生命周期 | 跨组件交互、故障恢复与数据边界 | 所有真实设备和真实后端规则正确 |
| L3 离屏 GPU | 真正申请设备、提交、readback；小场景与图像断言 | shader/布局/绘制/资源/GPU 输出符合已测场景 | OS 窗口、IME、显示器色彩管理、全部美术质量 |
| L4 原生窗口与端到端 | 真窗口、winit、egui、独立后端；规范化输入和少量 OS 操作 | 玩家流程、焦点、窗口生命周期与平台组合 | 未运行的平台同样正确；真实后端业务已接入 |
| L5 发布资格 | 真机矩阵、长期运行、性能、离线发行、人工审阅 | 被列明版本/配置/设备上的可交付程度 | 任意机器、任意素材或未来修改都合格 |

无 GPU CI 必须能够跑 L0/L1 和不需要 GPU 的 L2。软件图形后端如能实际执行 shader，可作为额外 L3 兼容性证据，报告中明确设备类型；它不代替 M1 Max、RTX 5080 或目标 Linux GPU 的性能和图形资格。仅创建资源而不执行绘制的替身不属于 L3。

结果必须区分 `passed`、`failed`、`blocked`、`skipped`、`not_run`。缺 GPU、缺窗口环境或缺真实后端时，所需用例为 `blocked`；尚未开始执行为 `not_run`。`skipped` 只适用于有记录的非必需范围决定。必需项中任一 `failed`、`blocked`、`skipped` 或 `not_run` 均不能汇总为完整发布通过。退出码沿用 05 的统一分类，不另发明一套。

### 4 可重放 fixture 与屏障

#### 4.1 固定输入，分开两种确定性

每个自动用例固定随机 seed、tick 频率、地图/资产来源、后端响应脚本、相机、viewport、缩放比例、表现 profile、渲染质量 profile 与执行路径。时间推进由 case 指定，不依赖 CPU 快慢。所有尺寸指物理像素还是逻辑点必须明确。 表现时间只随 `advance_ticks` 推进；等待 I/O 或 GPU 不隐式推进动画。应用层超时可由可控时钟测试，真实传输与测试看门狗仍使用有上限的单调墙钟，防止冻结逻辑时间导致死等；两种时间在报告中分开。

以下结果要求精确一致：对象 ID、权威状态、事件顺序、选择集合、命令原文与目标、资产内容哈希、枚举错误码、离散测试 tick。浮点算法按规定误差比较；例如坐标往返按地图尺度计算绝对加相对容差，不能用宽松通用 `epsilon` 掩盖单位错误。

GPU 图像的跨设备执行不承诺逐像素确定性。消除随机抖动、自适应曝光和时钟漂移能提高可重复性，仍不能消除驱动和浮点实现差异。用例分别声明精确状态、数值容差与视觉阈值，不用一个“deterministic=true”覆盖所有输出。

#### 4.2 资源就绪不能用帧数猜测

测试运行器提供 10 规定的类型化屏障：场景就绪、必需资产就绪、指定流序号、指定视图版本、GPU 完成等。截图前必须：

1. 达到测试指定的权威版本，并完成该版本的表现提取。
2. 必需 CPU 资产、GPU 资源与 pipeline 已就绪；开发占位符数量为零，除非该用例专门测缺失资源降级。
3. 固定表现 tick、相机、输入态；提交要捕获的帧。
4. 等待对应 GPU 工作与 readback 完成，输出与该帧配套的语义证据。

每个屏障有上限和结构化超时结果。超时证据包含等待条件、当前状态、仍缺的 asset/pipeline、最后 seq/revision、最近诊断。不能把“等了 30 帧”当成资源已就绪，也不能无限等待使 CI 无法定位。 `scene_ready` 绑定内容/场景代数；捕获前再次核对目标帧的必需资源。一次早期就绪不能覆盖后续状态引入的新资源，`gpu_idle` 也不等于尚在读取的 CPU 资产已经就绪。

捕获包中的图像、语义 snapshot、选择结果与统计必须绑定相同帧和场景代数。若截图发生在新场景而语义来自旧场景，即使各自单独看起来合理也属于失败。

#### 4.3 最小场景库

测试资产使用项目自有、可重建的微型资源；公共资产导入另有兼容性场景。不要让一张远程图片下线导致所有渲染测试失败。

| 场景族 | 最小内容 | 主要问题 |
|---|---|---|
| `axes_and_units` | 已知位置与尺寸的三轴、方格、地面和相机 | 单位、正反面、投影、拾取逆变换 |
| `sprite_order` | 相交精灵、相同层级 tie、alpha 孔洞和图集边缘 | 排序、批次破坏层序、过滤、透明拾取 |
| `color_and_alpha` | 已知线性色块、sRGB 纹理、透明前后景、独立 UI 色块 | 双重 gamma、错误纹理标记、alpha 混合 |
| `mesh_and_skin` | 硬法线立方体、双骨骼小网格、已知关键帧 | 法线变换、蒙皮、关节索引、动画插值 |
| `door_loop` | 玩家、NPC、门、物品、日志、自由输入 | 同一后端在 2D/3D 的完整行为 |
| `resource_lifecycle` | 可替换贴图/网格、失败版本、重复场景加载 | 代数句柄、热重载原子性、释放与缓存 |
| `surface_lifecycle` | 原生窗口、UI、受控重建动作 | resize、最小化、DPI、surface 恢复 |
| `fault_session` | 长流、断线、重复、非法事务、未知命令结果 | 同步恢复、幂等、背压、有限内存 |

fixture catalog 记录实际实现状态；只有名称和计划的场景不能当成可执行测试。10 中的测试示例先规定输入与预期，M0 至相应里程碑逐项实现。

### 5 防止 AI 用同一错误验证同一错误

#### 5.1 独立判定来源

关键断言至少有一种独立于被测实现的依据：合同中可手算的值、独立参考状态机、解析几何、受控后端真值、经过审阅的固定图像或已知变换性质。测试可以调用被测 API 获得结果，但不能调用同一算法生成全部期望值。

例如：测试“地图点投影再反投影”只能证明两函数互相抵消。若二者都把 u/v 搞反，往返仍会通过。必须再给一组固定相机和已知地图点，直接断言其屏幕象限、中心位置与距离关系。测试方格中心同样使用手算的非零 origin 和非一 cell_size，避免默认值掩盖偏移错误。

对于重连，独立模型应只实现有限的协议规范状态：最后应用 seq、revision、对象字典、终态命令和副作用事件集合。不要把生产 reducer 复制一份作为“参考”。将有效操作序列同时送入模型和生产实现；在每一步比较语义快照和允许的副作用，再加入重复、断线、非法事务等变换。

#### 5.2 性质、差分与变形测试

| 方法 | 必须验证的关系 | 独立性限制 |
|---|---|---|
| 事务性质 | 非法 patch 前后状态哈希相同；成功只增加一次 revision | 哈希不能漏掉 UI、选择失效或 overlay |
| 重放性质 | 同一消息重复不会重复提交状态和一次性表现 | 除消息外还检查副作用日志 |
| 顺序性质 | 制造 seq 缺口必进入同步；旧 replayed sync_complete 不开启 Ready | 不允许由测试直接设置连接状态 |
| 几何性质 | 平移相机与场景同量时投影相对关系不变；已知射线命中已知代理 | 同时保留独立解析样例 |
| 资产性质 | 相同输入和构建版本产生相同内容结果；只改依赖使正确缓存失效 | 不把每次全部清缓存视为正确增量实现 |
| 2D/3D 差分 | 同逻辑对象与行动输出相同命令及权威结果 | 只比较语义；两套图像无需相似 |
| 渲染优化差分 | 同画质、同输入，参考逐物件绘制与优化批次/裁剪结果在阈值内 | 共用 shader 的差分不能证明 shader 公式正确 |
| 输入变形 | 同 object 的多个视觉节点仍只选择一次；UI 捕获后地图命令数为零 | 需要真实拾取与路由，不能直接发语义命令 |

属性生成器必须限制在合同允许域，记录 seed 和最小反例。错误输入生成器另行覆盖非法 UTF-8/SSE 切分、JSON 数值边界、索引范围、资产长度/stride、大小上限等。Fuzz 的作用是发现崩溃、资源无界增长和合同违反；有限运行未发现错误不能证明无缺陷。

#### 5.3 测试自身的负控制

每个关键设施至少有一个刻意失败的探针，并断言工具确实捕获失败。例如修改一个可见中心像素应使严格色块测试失败；关闭 UI 输入捕获应使点击穿透测试失败；漏应用一个 patch 操作应使状态比较失败；把截图屏障删掉应被合同检查或运行器拒绝。

这些探针置于测试工具自身的用例中，预期是“检测到指定失败”，不通过修改正式实现来制造持续红灯。对高风险模块可以做定向 mutation 检查，覆盖已知容易产生的错误类别；不要求每次提交运行庞大全仓 mutation，也不以单一覆盖率百分比决定完成。

### 6 GPU 正确性验收

以下 G 编号是稳定验收索引，具体资源/算法合同见 08。用例在适合的层执行，不要求所有项每次运行真机。

| ID | 场景与操作 | 必须观察的结果 |
|---|---|---|
| G-01 | CPU/WGSL buffer 布局，已知矩阵和 padding | 字节偏移、stride、绑定范围与 GPU 读回一致；不能只看 Rust `size_of` |
| G-02 | near/far、正交/透视和已知轴点 | wgpu 深度范围与投影约定正确；边界裁剪、正面与地图方向一致 |
| G-03 | 不透明色块、sRGB 纹理和线性值 | 色彩转换恰好执行一次；数据纹理不被当作颜色纹理解码 |
| G-04 | 已知半透明前后景与 UI 色块 | 场景按指定线性/alpha 合同混合；UI 按其独立 gamma 合同验证 |
| G-05 | 精灵相交、相同层级、图集边缘 | 批次优化不改变可见排序；稳定 tie；不采到相邻图集区域 |
| G-06 | 3D 相交面、单面/双面、透明物件 | 深度写入、剔除、透明顺序符合声明的子集；限制可复现 |
| G-07 | 固定法线/光向、非均匀缩放 | 法线变换和材质响应正确；基础公式有解析样例 |
| G-08 | 双骨骼网格与给定关键帧 | 关节/逆绑定/权重/动画时刻正确；暂停、循环与速度可验证 |
| G-09 | 非整齐宽度的截图，如 257 像素 | 处理 GPU row padding；PNG 无条纹、错行、BGRA 颠倒或上下倒置 |
| G-10 | 同质量下 reference/optimized 路径 | 输出和语义一致；优化开关记录在证据中 |
| G-11 | 资源释放、旧句柄、同索引新代数 | 旧句柄不引用新对象；已提交 GPU 工作仍安全完成 |
| G-12 | shader/资源热替换合法版本与非法版本 | 合法版本原子生效；失败保留上一有效版本并输出诊断 |
| G-13 | resize、零尺寸、最小化、恢复、DPI 改变 | 不创建非法零尺寸目标；输入与图像坐标同步；恢复后可捕获 |
| G-14 | 受控 surface/device 失败 | 进入明确恢复或终止流程；设备代数变化、旧 GPU 资源不复用 |
| G-15 | 选择描边、fog、overlay 与拾取可见性 | 视觉与可交互对象一致；不可见对象不经描边/拾取泄露 |
| G-16 | final_sdr 窗口显示与离屏捕获同帧 | 使用同一最终图像源；无额外 tone mapping、曝光或色彩转换漂移 |

G-14 的受控注入只证明应用恢复分支被覆盖。若没有真实设备丢失证据，报告不得称已验证所有驱动故障。正常资源耗尽测试需设置可控配额，不能通过无上限分配拖垮运行测试的机器。

### 7 视觉测试、阈值和基线治理

#### 7.1 两个配置轴

`render_profile` 是画质合同，首版包括 `reference_v1` 与 `standard_v1`；`execution_path` 是算法路径，分 `reference` 与 `optimized`。差分只在同一 `render_profile` 下比较算法。不能把单采样参考画面和 4x MSAA 标准画面的边缘差异当作优化 bug。

`reference_v1` 用固定曝光、固定灯光/阴影参数、单采样和无随机抖动。`standard_v1` 的能力检查与 4x MSAA 要求按 08 执行；不支持时报告能力缺失，不能静默降低画质后宣称该 profile 通过。

#### 7.2 捕获的颜色含义

统一捕获 `final_sdr`，格式为 `Rgba8Unorm`，字节含义是 sRGB8，场景 tone mapping/编码和 egui UI 合成已完成。CPU 比较器不得因为纹理格式名为 Unorm 就把字节当成线性光。

线性灰值 0.5 在执行标准 sRGB 编码后约为 188/255。用约 128/255 作为期望会把正确转换判成错误。线性混合公式在适当的 shader 微型夹具或解码后的场景 ROI 上检验；UI 使用它自身的 gamma 合成合同，不能硬套 3D 线性混合公式。需要隔离一个阶段时，使用明确的测试 profile/fixture，记录 tone mapping 是否禁用或固定。

#### 7.3 三种图像断言

1. **解析色块与几何探针。** 在远离边缘的预定坐标采样，使用手算颜色与已知形状。可采用单通道 1–2 LSB 等严格误差，但阈值按 fixture 中的公式和经过验证的精度给定。此类用例不依赖批准后的任意整图作为唯一真值。
2. **同资格环境的图像回归。** 比较预期图、实际图、差异图和声明 ROI。使用 10 与对应 baseline manifest 中的具体指标；当前示例给出归一化 RGBA RMSE 不大于 0.01、每像素最大 RGBA 通道差大于 8（0–255 量程）计作变化像素、变化像素比例不大于 0.5%。是否适用必须由各 fixture 的稳定性测量确认后冻结。这是初始合同候选，不是已经验证的通用视觉阈值；比较器只应用 manifest 声明的指标与阈值。
3. **跨 GPU 的结构与语义检查。** 检查关键 ROI 的颜色区间、物件可见性、位置/轮廓范围、选中对象和无验证错误；图像相似度可作诊断。不同设备不直接套同设备严格 golden 阈值，更不能仅凭某个相似度分数就宣布画面正确。

任何总图指标都要配合关键 ROI 和语义断言。大面积背景可能让一个小人物完全消失却仍有很低平均误差。反过来，单个非关键抗锯齿边缘不应掩盖已经满足的状态结论。

遮罩只允许针对明确非确定区域，必须随 case 审阅并显示在差异报告。默认遮罩面积上限建议为图像的 0.5%；需要更多时说明原因和替代断言，不能通过自动增加遮罩洗掉失败。关键对象、文字、输入区域和出错像素不得为了过关直接遮罩。参考场景应首先移除不必要的非确定性，而不是大量遮罩。

#### 7.4 基线是一项受控变更

基线身份使用稳定 case、2D/3D profile、质量 profile、viewport/缩放和平台资格类。提交、shader hash、asset hash、driver 版本记录为来源和比较条件。不要把每次变化的源代码 hash 当成全新基线身份，使每个改动都退化成“没有旧图可以比较”。

更改基线按以下流程进行：

1. 测试运行输出差异，不自动覆盖原基线。
2. `agf test baseline propose --run <dir> --out <dir> --json` 产生候选、差异图、受影响 case、阈值和变更理由。
3. 独立审阅者确认这是预期设计变化，关联需求或修复；可由另一个 Agent 先分析，但涉及新的视觉效果仍需合适的人工判断。
4. `agf test baseline accept --proposal <path> --review-record <path> --json` 校验审批记录和源版本，原子更新基线索引。记录本次接受人/角色、时间、理由和范围。

接受基线不表示之前失败没有发生。修改图像、阈值、遮罩和 oracle 都属于测试合同变更，应与单纯实现修复区分记录。更新驱动或字体后，先对旧基线运行资格评估；不能默认把所有差异直接接受。

#### 7.5 光照校准与 lint 阈值（LIGHT-1）

日间外景的光照 lint（`agf scene-gate --calibrate on`，docs/08 §8.3l）。本表是维护源，`examples/lighting/daylight.lint.json` 是机读副本，两处同改。

| 检查 | 量 | 阈值 |
|---|---|---|
| grey_exposure_ev | 灰球（反照率 0.18）受光面，色调映射输入 | 0.18 ± 1/3 档 |
| key_to_fill | 灰球受光面 / 背光面（中性竖直面近似） | 镜头 `light_rig.key_to_fill`，缺省 6–8（晴到碎云） |
| shadow_floor | 灰球背光面，色调映射输入 | ≥ 0.018（受光目标的 1/10，阴影不得发黑） |
| frame_median | 成片显示线性亮度中位 | 0.10–0.13 |
| frame_p5 | 成片显示线性亮度 5 分位 | ≥ 0.004 |
| black_share | 成片显示线性亮度 < 0.0005 的占比 | ≤ 1 % |
| rock_mean_luminance | 可选基岩岩槽分级后的线性反照率均值（裂缝压暗和光照不算） | 0.25–0.40，越界失败 |

`rock_mean_luminance` 写进每次 `agf scene-gate` 的 `gate.json` `rock_albedo`（基岩关闭或没有扫描层时为 `not_run`），不依赖 `--calibrate`。失败只把该检查的 `pass` 记为 false，不改进程退出码，审阅图仍然写出。它量的是与着色器同一公式的分级结果，不是成片亮度。

反照率 lint（`tools/albedo_lint.py`，机读副本 `examples/lighting/albedo-bands.json`）：线性亮度中位 石材 0.30–0.50、屋面石板 0.10–0.25、木材 0.08–0.25、草 0.10–0.20、岩石 0.20–0.45；任何族低于 0.03 的纹素 ≤ 2 %；`baked_shading_ev` ≤ 1.5。只读贴图，修正走世界材质层。

### 8 输入与真实玩家流程

输入验证分三个层次：语义命令测试验证后端合同；规范化指针/按键/文本事件测试验证命中、焦点和 UI 路由；少量真实窗口操作验证 winit/OS 的接线。报告必须写明采用哪一种输入，不把“直接发送打开门命令”描述为“真实鼠标点击通过”。

每个 profile 至少运行同一门场景：Ready → 点选门 → 发行动 → 收到拒绝 → 保持原状态 → 再运行成功条件 → 权威 patch 开门 → 叙事显示 → 提交菜单外自由文本。断言 UI 等待反馈、命令内容、对象状态、所选逻辑 ID、叙事最终文本和诊断。自由文本使用包含中文标点与非菜单行为的固定句子，完整保留原文；客户端不判断剧情或从文本推断门状态。

输入位置用物理像素和明确 scale factor 转换；测试相同对象的 1x、2x 缩放与 viewport 变化。UI 中的点击、拖动、滚动、文本聚焦优先级有明确规则；被捕获事件不能继续移动相机或触发地图动作。

人工或真实桌面资格清单至少包含中文 IME 组合输入/候选窗/确认与取消、复制粘贴、DPI/多显示器切换、最小化恢复、焦点离开与返回、UI 可读性、长文本与不同窗口比例。规范化文本事件不会触发系统输入法，因此不能替代 IME 实测。自动布局检查可提前发现越界和遮挡，人工仍需要判断信息是否易读、地图是否易辨认。

### 9 故障矩阵与恢复证据

| ID | 注入点 | 断言与保留证据 |
|---|---|---|
| F-01 | SSE 任意字节切分、半行、心跳、流关闭 | 正式 parser 正确拼帧；超时状态明确；不重复处理已应用 envelope |
| F-02 | 缺 seq、错误 base_revision、同 epoch 版本回退 | 原子拒绝/重同步；无混合视图；新 live sync_complete 前不进入 Ready |
| F-03 | 请求已提交后断网，响应丢失 | 同 command_id 查询/重试；未知结果保持 unknown；不自动生成新命令重复行动 |
| F-04 | 同 ID 不同逻辑 payload、重复终态结果 | 冲突明确；已完成行动不重复执行；幂等检查先于连接元数据变化 |
| F-05 | 队列达到条数或字节上限，后端持续快发 | 按协议取消旧流并重同步；内存有界；不丢中间 patch 拼接状态 |
| F-06 | 延迟或失败的资产读取/上传 | 状态保留、开发占位/诊断正确；正式 capture 不将未就绪当成功 |
| F-07 | 损坏 GLB、缺贴图、越界 accessor、错误 atlas | 在已声明边界报精确错误；失败不污染旧缓存和场景 |
| F-08 | 热加载过程再修改内容、半写文件 | 只提交完整一致的新代数；失败保留旧有效代数；无新旧混搭 |
| F-09 | shader 编译或 pipeline 校验失败 | 错误关联源/entry/pass；已有效场景保持，失败版本不能进入 Ready |
| F-10 | surface 失效或受控 device 重建 | 记录设备代数与原因；重建必要资源或清楚终止；旧句柄不复用 |
| F-11 | 捕获期间切换场景、关闭窗口、取消任务 | 正常取消或完成已固定帧；不输出混合代数证据；资源释放 |
| F-12 | 日志长文本、超大 snapshot、非法计数器 | 遵循协议上限与精确解析；不截断后冒充完整合法状态 |

故障开关只通过开发测试接口或独立测试服务启用；正常玩家配置不得意外打开。生成器要留下注入位置与事件索引，不只留下一个 seed。协议级 minimizer 必须保持必要握手/快照/顺序约束，避免将原故障缩减成无关的“输入不合法”。

### 10 按改动影响选择回归

#### 10.1 显式依赖索引

`agf test plan --changed-files <file> --json` 读取变更路径、模块与 case 标签映射，以及声明的资产/shader 依赖，输出选中集合和每项理由。此能力的第一版可以是小型显式映射表加保守闭包，不必研发静态全程序影响分析。

| 变更类别 | 必选集合 | 具体扩大条件 |
|---|---|---|
| 协议 DTO/Schema/reducer | 所有协议正反例、模型/性质、重连、幂等、两种 profile 语义 smoke | wire 版本/同步状态机变化增加完整端到端 |
| 坐标/相机/拾取 | CPU 解析几何、双 profile 输入、G-02/G-15、DPI 小矩阵 | 投影共用模块变化扩大所有场景图像检查 |
| 单个 shader/pass | WGSL/布局、依赖场景 ROI、相关 G 用例、同画质算法差分 | tone-map/公共 binding/全局 shader include 变化扩大全部 GPU 基线 |
| 批次/裁剪/实例化 | 排序/透明边界、参考优化差分、对应性能场景 | 使用 GPU 间接提交等新能力增加目标 API 矩阵 |
| 资产 importer/cook | 相应格式正反例、依赖失效、热加载、对应 2D/3D GPU 场景 | 核心 manifest/hash 变化扩大所有内容回归 |
| UI/输入 | 纯路由、相关窗口流程、文字/布局、CT-11/12/13 | winit/egui 升级增加平台/IME 资格项 |
| GPU 资源/生命周期 | G-01/09/11/12/13/14、故障和稳定性子集 | Device/Surface/Queue 共享逻辑变化扩大平台 GPU 矩阵 |
| 测试运行器/比较器/基线格式 | 测试设施负控制、旧证据兼容、主要协议/GPU smoke | 分层选择器变化使用全量清单校验漏选 |
| 依赖锁/工具链/构建 feature | 完整可构建检查、CPU 套件、基础 GPU 与平台资格计划 | 图形/窗口/字体依赖变化扩大对应设备/API/输入矩阵 |
| 文档或单一静态资产 | 文档链接/Schema/相应资产回归 | 只有能证明与代码、合同无关时才不运行无关 GPU 用例 |
| 未识别路径或不完整变更列表 | 保守选择全部 CPU 与主 GPU smoke，并列出待分类项 | 发布资格不允许未知依赖造成隐式漏测 |

选择器不能仅相信文件后缀；shader 依赖和资源导入配置必须进入映射。计划中显示哪些检查被省略及依据。测试选择规则的错误可以漏掉真实问题，因此每次改变选择器都要用固定“变更路径→预期 case 集合”坏例验证，并定期运行全量套件检查漏选。

#### 10.2 反馈时间预算

初始调度预算建议如下，实施后以真实硬件与 CI 记录修正，不能当成本次已达到的速度。

| 工作情境 | 目标与方式 |
|---|---|
| 单次局部改动 | 已缓存环境下，相关 CPU 检查尽量在 30 秒内反馈；编译耗时独列 |
| shader/渲染局部改动 | 优先一个最小 GPU 反例，相关集合目标 90 秒内反馈；不先跑长时稳定性 |
| 合并门槛 | 完整 CPU + 风险相关 GPU/端到端，目标 8 分钟内；按独立 fixture 分片 |
| 定期与候选版 | 全量图形、故障、平台、性能与 30 分钟稳定性，按需要安排较长任务 |

缓存编译、资产和不变 shader 产物能减少等待，但缓存键必须覆盖工具链、依赖锁、构建 feature、输入内容、导入设置与生成器版本。性能基准冷/热缓存分开，禁止用缓存掩盖导入器没有执行。并行分片只在各自独立目录、端口、会话和设备资源配额下进行；同一 GPU 上并行性能测试会互相干扰，应串行测量。

对一次修复，相关风险已有足够证据后停止扩测并继续交付。全量、跨平台、长时测试应由明确的风险或发布门槛触发，不把每次微小改动都扩大成所有设备重测。

#### 10.3 离线作业启动时间（WARMSTART）

问题：每个离线作业（`agf scene-gate`、`agf capture`、需要构建世界的测试）在第一帧之前要花约 150 s；leehowpc（DX12）上其中约 116 s 是创建渲染器，大部分花在 FXC 编译着色器上。工具与约定：

- `agf --timing …`：每个计时 span（`agf_core::timing`）结束时打印到 stderr。`gate.json` 和 `capture.json` 的 `startup` 块总是带上：`to_first_frame_s`（第一帧在 CPU 侧完成时的进程时间）、`first_frame_s`、`frame_median_s`、按阶段汇总的 `stages`、完整的 `timing.spans`、`dx12_shader_compiler`。渲染器在单独的 `renderer` 线程上创建，与世界构建并行，所以各阶段时间可以重叠；`wait for renderer` 是世界构建没能掩盖掉的那部分。
- DX12 着色器编译器选择见 08 §10。`agf --dx12-compiler fxc` 重现旧路径，用于 A/B 对照；`AGF_CAPTURE_PNG=1` 让 scene-gate/capture 额外存一份无损 PNG，`tools/pixel_diff.py A.png B.png` 给出最大和平均像素差。
- Windows 可玩构建清单（`logs/lpc-play-pack.ps1`）：
  - `agf.exe` 旁边只附带 DXC 1.9.2609 的 `dxcompiler.dll`（官方发布版，按哈希固定，NCSA/MIT 许可）以及 `licenses\dxc\`；**不附带 dxil.dll**。
  - 不附带 dxil.dll 的原因：它的再分发清单在发布包里看不到。而且实测不需要它：在 leehowpc 上，没有 dxil.dll、带 dxil.dll、用 SDK 的 DXC 1.8.2502，三者渲染 hero_castle 逐像素相同。
  - 安全网：exe 旁没有 dxil.dll 时，agf 启动时先编译一条测试管线；失败就在本次会话里改用 FXC，并打一行日志。
  - 打包时在隐藏所有 Windows SDK（`AGF_DXC_SDK=off`）的情况下运行 `agf --build-info`，核对选中的是 exe 旁那份 DXC；不是就打印 WARNING（较旧的分支会出现这种情况）。lpc 作业的 `lpc-run.json` 经 `stamp_check.stamp` 记录同一字段。
  - 实测（作业 20261125-144356）：附带 DXC 且隐藏 SDK 时出图，与 SDK DXC 1.8.2502 逐像素相同；完全没有 DXC 时回退到 FXC，只打一行日志。

### 11 CI 与平台资格

最小流水线包括四种作业：无 GPU 合同/CPU 作业；一台有资格 GPU 的离屏作业；有桌面的原生窗口作业；定期及候选版的平台/性能作业。CPU 作业的总状态不能覆盖 GPU 作业的缺席。

正式发行支持矩阵至少列明 macOS Apple Silicon/Metal、Windows x86_64/DX12、Linux x86_64/Vulkan。M1 Max 与 RTX 5080 是重点实测设备；其他设备可以补充覆盖，不能冒名替代。Linux 若宣称 X11 与 Wayland 都可用，应分别有窗口证据；只验证其中一种就如实限定。

每个矩阵项分别显示构建、离屏、窗口、输入、性能与人工审阅状态。驱动/GPU/API 组合以有限资格类管理；不承诺穷举所有显卡。依赖升级或新增 GPU 特性时按影响扩大资格矩阵。Windows Vulkan 等额外后端可列为实验范围，经过资格测试后再升级正式支持。

合并前需要与变更风险相符的证据；release 需要所有声明支持平台的必需项通过。没有某平台机器时，可以交付“候选版/待该平台验收”，并继续可独立完成的工作。不得把交叉编译通过写成真机运行通过。

### 12 失败证据、重放与最小化

失败运行产生独立目录，至少包括 `run.json`、环境与依赖标识、实际执行步骤、seed/时钟/输入轨迹、源 fixture 标识、受影响资源哈希、诊断，以及适用的权威 trace、语义 snapshot、实际图/预期图/差异图。目录内的确切文件名和机器字段由 10 统一。

GPU 证据还记录 adapter/backend/driver、设备代数、render_profile、execution_path、纹理/深度格式、采样数、窗口与 viewport、缩放、shader/cook 版本、验证错误和 GPU 时间可用性。缺失计时能力用 `unavailable`，不能写 0。不要为“有报告”输出一堆没有关联 ID 的普通日志。

重放步骤：先在最小必要层验证语义输入，再以固定相机和资产恢复 GPU/窗口路径。`agf test replay --bundle <path> --out <directory> --json` 不应静默联网拉取最新依赖或替换缺失资产。缺少所需字节或不匹配资格环境时报告具体原因；用户可以显式选择降级为语义重放，但该结果不能覆盖原来的 GPU 失败。

自动最小化应在保持同一失败断言的前提下减少消息、输入步骤、对象和资源。每次候选都重新运行相同 oracle，记录已验证的最小反例及原始包。图形错误可先减到一个 pass/物件/材质；模型不能只凭截图想象原因。最小化是诊断优化，不是修复后必须无限优化反例的交付门槛。

### 13 测试不稳定与失败处理纪律

首次失败必须保留。允许进行一次或少量有明确诊断目的的重跑，例如区分环境异常和可重现 bug；原运行仍是失败，不以“重试直到绿”覆盖。相同输入有时成功有时失败时，标记不稳定测试或环境问题并调查时钟、异步屏障、资源污染、GPU竞争和非固定字体。

隔离不稳定测试必须有原因、责任人/任务、有效期和替代覆盖。必需发布项不能仅靠隔离变成发布成功。基础设施故障和产品失败分别计数，但两者都可能使当前资格结论无法得出。

Agent 处理失败按顺序执行：核对环境和输入 → 找到最早违反的不变量 → 形成最小复现 → 修复责任层 → 运行原反例与受影响回归 → 保存证据。测试代码本身错误可以修，但需要说明合同依据、独立期望和旧断言为何不成立；不能因为难修实现而扩大阈值。

### 14 保留研发自由的实验规则

新 renderer 技术可放在独立 feature、pass 或实验 profile 下。默认稳定路径保持可运行，实验不强制改变 wire 协议或后台规则。每个实验应说明假设、所需设备能力、支持的场景/材质范围、正确性 oracle、性能指标与退出方式。

先用小样验证“能产生正确结果”，再测性能收益，最后扩大场景和平台。性能对比保持同输入、同画质、同相机与同统计方法，列明显存/上传量/编译时间等成本；不能通过减少阴影、改变透明语义或省略对象获得不对等的提速。

GPU driven culling、间接绘制、复杂地形、更多灯光、新后处理、GPU 社会模拟共享 buffer 都可以按这一方式研发。它们不需要先被塞入一个巨大的通用插件框架。实验转正式支持时补齐必需 oracle、case、平台资格和失败恢复；撤销实验应只恢复相关实现，不要求重写项目内容和后端适配。

### 15 测试设施的完成条件

| ID | 必须具备的能力 | 验收 |
|---|---|---|
| T-01 | 合同与 fixture 检查 | 正例通过、坏例按指定分类失败；Schema 不能接受未知操作 |
| T-02 | 确定时间、输入与只读观察 | 同 seed/tick 的语义状态精确复现，输入层级清楚 |
| T-03 | 正式屏障与原子 capture | 不靠 sleep；就绪超时可定位；图像与状态同帧 |
| T-04 | 测试设施负控制 | 故意违反关键断言时工具确实报告失败 |
| T-05 | 影响选择器 | 固定路径映射不漏必需 case，未知变更保守扩大并告警 |
| T-06 | 失败 bundle 与 replay | 在声明环境复现同一断言；缺资产/资格不被当作成功 |
| T-07 | 视觉差异与基线提案 | 阈值/ROI/遮罩可检查；无自动覆盖基线 |
| T-08 | 结果与能力汇总 | 必需 blocked/not_run 不会汇总为 passed；测试统计可追溯 |
| T-09 | 测试隔离与资源清理 | 分片不共享可变目录/端口/会话；取消后资源释放 |
| T-10 | 人工资格清单与真实平台证据 | IME/窗口/可读性与自动结果分开记录，声明支持有对应证据 |

最初优先实现 T-01 至 T-04；它们决定后续 AI 产出的实现是否容易验证。T-05 至 T-10 随功能增长补齐，并在 M6 形成发布资格。测试设施不必先拥有复杂 UI，但每项必需能力都必须通过自身的真实断言证明可用。

## 10 机器测试合同

### 1 本章的地位和交付范围

本章定义 Agent 与 `agf-testkit` 之间的测试合同，避免测试只能藏在人工操作步骤或 Rust 测试函数中。测试目标、输入、完成屏障、预期值和证据都应有可读取的形式。测试框架消费这些合同，不需要 Agent 临时生成脚本、修改运行中的内存，或猜测什么时候截图。

产品设计版本为 **v0.2**；本章新增格式为 **`agf-test/0.1`**。游戏线协议仍为 `agf/0.1`，内容仍为 `agf-content/0.1`，三者独立演进。

本设计包已经包含并实际验证的是：

- `schemas/agf-test-v0.1.schema.json`：Draft 2020-12 Schema。
- `examples/tests/fixtures/`：11 个待实现 fixture provider 的合同，包含现有源文件引用及 SHA-256。
- `examples/tests/valid/`：10 个 suite，共 13 个 case；另有 1 份明确标记 `not_run` 的报告。
- `examples/tests/baselines/`：1 份 `planned` 图像基线元数据，无伪造截图或批准记录。
- `examples/tests/invalid/`：11 个必须被拒绝的测试合同坏例。
- `tools/validate_test_specs.py`：已经可以运行的规格校验器。

`agf test run`、Rust fixture providers、GPU 离屏渲染、窗口自动化和真正的图像比较器都属于后续实现任务。当前 Python 脚本通过，表示这些文件的结构、引用、hash、屏障声明和报告规则相互一致；**不表示 13 个引擎测试已经运行或通过**。实际报告单独记录 `engine_tests_run=false`、`gpu_tests_run=false` 和已批准图像基线数 0。

测试分层、改动路由、运行预算和发布资格以 [09 测试体系](#09-测试体系) 为准；GPU 和捕获语义以 [08 自研渲染器](#08-自研渲染器) 为准；本章是 JSON 字段及步骤语义的唯一权威。

### 2 文件类型、路径和身份

Schema 接受四种根文档，每一种对象都限制 `additionalProperties:false`。

| `kind` | 作用 | 本包示例 |
|---|---|---|
| `suite` | 执行环境、所需能力、case 与有序步骤 | `examples/tests/valid/02-door-2d.json` |
| `fixture` | 被测试的固定场景或协议事件源及其版本、源文件 | `examples/tests/fixtures/fx.door.json` |
| `capture_baseline` | 图像比较身份、阈值、屏蔽区域、批准状态与来源证据 | `examples/tests/baselines/door-2d-planned.json` |
| `run_report` | 与确切 suite 对应的一次执行结果 | `examples/tests/valid/11-not-run-report.json` |

所有 `path` 均相对于**测试项目根目录**；本包的根目录是同时包含 `schemas/`、`examples/`、`tools/` 的 `AGF_Codex_Kit/`。不相对于 JSON 所在目录，不根据当前进程工作目录猜测。`agf test` 必须从明确的测试项目根启动，当前工作目录即测试根，不扫描父目录。`--suite` 可为相对或绝对路径，但规范化后必须位于这个根内；绝对 suite 路径不改变根。所有示例命令都在本包根目录运行。禁止绝对路径、`..`、反斜杠及符号链接逃逸。

每个 case 的 `fixture` 必须包含 `id`、`path`、`sha256`。hash 为被引用 fixture JSON **原始文件字节**的 SHA-256，表示成 `sha256:` 加 64 个小写十六进制字符。fixture 的每个源文件也独立列出原始字节 hash；换行或空格变化会使 hash 改变，这是有意的。不要通过跨语言浮点 JSON 重序列化计算这些身份。

fixture 声明 `provider`、`provider_version=1`、支持的 mode/profile 和 `implementation_status`。当前所有 fixture 的状态都是 `planned`。实现时必须在 Rust provider registry 中登记相同 provider/version、实际加载并校验源文件；把 JSON 字段改成 `implemented` 不能替代 provider 的存在和执行证据。provider 缺失或尚未交付时，case 是 `blocked`，不能返回一个空场景然后报告通过。

同一 suite 的 case ID 唯一，capture ID 在同一 case 内唯一。suite 的 hash 和路径写入 run report，报告必须枚举其全部 case，不能省略未通过的 case。后来修改 suite 后，旧报告仍然属于旧的 hash；不能把旧报告嫁接到新目标。

### 3 执行环境与能力

`suite.execution` 必须完整声明以下字段。

| 字段 | 语义 |
|---|---|
| `mode` | `cpu_replay`、`offscreen_gpu` 或 `window` |
| `profile` | 游戏表现维度：`2d` 或 `3d` |
| `render_profile` | 固定画质：`reference_v1` 或 `standard_v1`，定义见 08 |
| `execution_path` | 同画质的实现路径：`reference` 或 `optimized` |
| `viewport.width/height` | 真实渲染目标的物理像素尺寸，1–8192 |
| `viewport.scale_factor` | UI 逻辑像素到物理像素的缩放系数 |
| `seed` | 32 位无符号随机种子 |
| `tick_hz` | 虚拟时钟频率；示例统一 60 Hz |

`profile`、`render_profile`、`execution_path` 是三个不同的轴。例如 `3d + reference_v1 + optimized` 表示 3D、参考画质、优化后的批次路径；它应该与 `3d + reference_v1 + reference` 比较。不能将 `reference_v1` 与 `standard_v1` 的不同抗锯齿结果当成优化回归。

所有执行使用注入的虚拟时钟。动画时间只由 `advance_ticks` 前进，不依赖机器运行快慢、系统时间或真实网络延迟。资产读取和 GPU 完成属于异步外部条件，按明确屏障等待；等待期间泵送所需 I/O 与设备事件，但不偷偷推进动画时间。故障和输入在步骤边界进入正式队列。所有计数值使用 JSON 整数 token；`1.0` 不作为整数编码接受。

`requires` 是 suite 和 case 两层能力集合的并集，全部都是该 case 的前置要求。v0.1 的能力名为：

| 能力 | 证明范围 |
|---|---|
| `cpu_core` | 纯数据 reducer、协议和测试驱动可运行 |
| `gpu_render` | 实际 GPU 或明确标识的软件 GPU 可创建、提交和完成渲染；设备类型另记录 |
| `window` | 能创建并接收事件的原生窗口与有效 Surface |
| `capture_rgba8` | 能从真实提交结果读回并编码 RGBA8 PNG |
| `msaa4` | 此画质实际使用的颜色、深度格式及 resolve 组合支持 4x MSAA |
| `input_router` | 注入事件进入正式 UI/地图输入路由 |
| `fault_injection` | fixture 可在指定边界触发已登记故障 |
| `os_ime_manual` | 有人工操作真实操作系统输入法的验收条件 |

`cpu_replay` 不能声明图形捕获或 GPU 屏障；`offscreen_gpu` 和 `window` 必须要求 `gpu_render`；窗口模式另要求 `window`。`standard_v1` 的图形执行必须要求 `msaa4`。能力缺失产生 `blocked` 并写明原因；不能把 `standard_v1` 静默降成 1x MSAA 后沿用原标签。软件 GPU 能验证部分功能，但其设备信息不能伪装为硬件 GPU，也不能满足真机性能与发布平台资格。

### 4 步骤语义与完成屏障

自动 case 的 `steps` 顺序执行。有限步骤集合只表达测试行为，不执行任意代码。没有 shell、eval、任意 HTTP URL、任意 Rust 函数名或脚本注入功能。

| `op` | 完成条件与约束 |
|---|---|
| `load_trace` | 校验 fixture 源文件身份，按原始次序提交其 JSONL 信封；使用正式解码/reducer；不绕过 seq/revision 校验 |
| `await` | 等待指定 barrier；达到 `deadline_ms` 仍不满足则中止本 case，并保存未完成的任务、资产、seq、revision、GPU submission 状态 |
| `advance_ticks` | 恰好推进 `count` 个虚拟 tick，按相同调度边界更新动画与局部表现 |
| `input` | 注入有类型的输入事件，进入正式输入路由；等待该事件的本地处理回执及对应inspect提交后完成，不承诺后端命令已经执行 |
| `inject_fault` | 由匹配的 fixture provider 触发一种故障，等待该故障完成处理并出现恰好一次预期诊断；固定 10 秒上限，记录超时分类 |
| `capture` | 对当前已提交帧发起捕获；在该捕获自己的 GPU copy/map 完成后保存 PNG 和同帧状态，不仅仅返回一个文件名 |
| `assert` | 从本步骤一致的 inspect 快照或已命名 capture 读取实际值；不存在字段、类型不符、未找到 capture 均为失败 |

`await.barrier` 有以下五种形式。

| `kind` | 条件 |
|---|---|
| `stream_seq` | 已**成功应用**的 seq 至少为 `at_least`；收到字节不算完成 |
| `view_revision` | 已原子提交的视图 revision 至少为 `at_least` |
| `assets_ready` | 当前活动内容事务要求的资产完成解码/cook/GPU 上传；已失败的资源不能被占位符掩盖 |
| `scene_ready` | 权威副本、当前场景、所需资产、字体、所需 pipeline、相机和 UI 均已准备；就绪代数可读 |
| `gpu_idle` | driver用当前虚拟tick和已准备场景驱动一次render_once，提交该目标帧并等待完成；依据wgpu通知，不等待未来capture请求来触发帧 |

`scene_ready` 不表示未来任何内容变动都自动完成。切换场景、提交新的资源事务、重建影响当前画面的 pipeline 后，driver 重新检查对应代数。`gpu_idle` 不是永久为真：`input`、`advance_ticks`、`load_trace` 或 `inject_fault` 之后必须重新建立屏障。

**`capture` 前必须有 `scene_ready`，且最后一次可能改动画面的步骤之后必须有 `gpu_idle`。** 规格校验器已拒绝“没有屏障直接截图”的坏例。实际 runner 还必须复核代数、frame ID 和提交状态，防止在复杂异步路径中使用陈旧的就绪标记。门动作示例在revision达到1后重新执行scene_ready，再执行gpu_idle；GPU完成不能替代新资源加载完成。capture的copy/map有独立完成等待，前一gpu_idle不依赖capture才能触发，避免循环等待。

capture 读取 `final_sdr`，即 08 定义的最终 SDR 字节目标，包含此 case 所启用的游戏 UI。其 RGBA8 内容使用 sRGB 编码；读回路径不得再次 gamma 编码。窗口模式与离屏模式共用同一场景和最终合成代码，窗口呈现步骤位于其后；不以桌面截屏作为算法正确性 oracle。

每次 capture 的 `capture.json` 与 `semantic.json` 必须引用同一 `frame_id`、`epoch`（会话或 fixture）、`scene_generation`、应用后的 `seq`/`revision`、content generation、pipeline generation、seed、virtual tick、viewport 和三个执行轴。没有后端的解析色块场景使用明确的本地 fixture epoch、seq=0/revision=0，不能伪造真实会话。capture step 期间固定住这一帧的 render packet 与 inspect 快照；后续网络消息留到下一步。

### 5 输入注入的范围

`input.event` 首版只有以下五类：

- `pointer_click`：`button`、`shift` 和一个 `position`；position 为物理像素或 `object_anchor`。
- `focus_control`：聚焦 `intent_input` 或 `map_view`。
- `text_commit`：向当前焦点控件提交已经完成输入法组合的文本。
- `key`：`Enter`、`Escape` 或物理 `W` 键事件及 Shift 状态。
- `invoke_action`：调用已展示动作的 UI action handler，动作 ID 必须确实来自当前可见动作数据。

`object_anchor` 指 fixture 独立登记的内部测试锚点，不是 prefab 的脚底或地图原点。每个登记包含 object_id、唯一 view_id 和约定的局部点；door_mock 登记 `door-study → view-door`，2D 使用拾取代理中心的局部偏移 `(0,0.6)` 地图单位，3D 使用局部偏移 `(0,1.1,0)`（渲染坐标XYZ、单位为地图单位），经过对象同一朝向变换后定位。测试驱动从当前frame的已注册锚点使用真实相机投影到物理像素，再走与鼠标一致的命中检测和UI捕获。这个点独立于picker算法与其返回值，不能通过扫描附近像素寻找一个会命中的点。

没有注册锚点、同一个object有多个view且没有唯一登记、锚点在屏幕外时明确失败。锚点被UI或其它对象遮挡时，按真实遮挡结果断言；不能直接执行 `selection.insert(object_id)`，也不能返回输入的object_id来冒充命中。

`invoke_action` 证明动作 handler 到协议的连通；它不证明动作按钮在画面上的位置或可点击区域正确。需要验证 UI 命中时，新增使用物理像素 `pointer_click` 的 case，仍走同一输入路由。

`text_commit` 接受完整字符串，保留 Unicode 内容及空白；不执行关键词分类。单独的物理 `W` 键事件不自动生成一个文本字符，文本产生由独立 `text_commit` 表达。自动路由 case 先提交中文文本，再注入物理 W 键，检查地图没有响应，然后用 Enter 提交原始文本。它不能证明拼音组合、候选窗口或剪贴板由 OS 正确实现；这些由 `manual_ime` case 验收。

UI 的自动路由同时观测焦点、地图点击计数、地图实际消费的键事件计数、相机焦点和命令目标。本包文本 case 在 W 事件后推进3个虚拟tick，并断言地图消费键计数仍为0、camera focus仍为 `[6,4,0]`；它验证地图没有因键穿透而移动，不能只以“没有新的map click”作替代。

### 6 稳定 inspect 视图

测试不得引用临时 ECS ID、wgpu handle 地址、HashMap 迭代位置或 GUI 内部控件索引。以下字段由测试接口明确导出；它们是只读状态，不提供修改世界的后门。

| JSON Pointer | 类型及含义 |
|---|---|
| `/semantic/seq`、`/semantic/revision` | 已应用的协议计数 |
| `/semantic/ready` | 同步状态允许发出游戏命令 |
| `/semantic/scene_id` | 当前逻辑场景 ID |
| `/semantic/selection` | 按 object_id 字节序排序、去重后的选中对象数组 |
| `/semantic/visible_object_ids` | 当前已授权可见对象 ID 集合的规范顺序 |
| `/semantic/entities_by_object/<object_id>/state` | 对应逻辑对象的表现状态；同一对象多 view 时必须一致或明确报错，不取任意一个 |
| `/semantic/command_count` | 本 case 中创建的不同 command_id 数量，重复发送同 ID 不重复计数 |
| `/semantic/narration_commit_count` | 不同 message_id 的最终叙事提交数 |
| `/semantic/presentation_effect_count` | 实际触发的非 replay 瞬时效果数 |
| `/input/last_intent_text` | 最后一个 intent 命令的原始文本；没有命令时为 null |
| `/input/map_click_count` | 真正由地图处理的点击计数 |
| `/input/map_key_count` | 真正由地图处理的键事件计数 |
| `/input/map_camera_focus` | 当前相机焦点，按 `[u,v,h]` 返回地图单位坐标 |
| `/input/focus_control` | `intent_input`、`map_view` 或 null |
| `/input/last_command_target_ids` | 最近行动命令的逻辑对象目标数组 |
| `/render/frame_id`、`/render/device_epoch` | 本次运行的帧和设备代数 |
| `/render/pipeline_generation`、`/render/draw_count` | 当前提交路径的 pipeline 代数和实际 draw 调用数 |
| `/render/uncaptured_gpu_error_count` | 没被已声明 scope 捕获的 GPU 错误总数，正常用例必须为 0 |
| `/render/readback/width` | 最近已完成 capture 的真实宽度 |
| `/render/readback/padded_bytes_per_row` | GPU buffer copy 使用的每行跨度 |
| `/render/readback/png_bytes_per_row` | 去除 padding 后编码 PNG 的 RGBA8 原始行字节数 |
| `/assets/active_generation`、`/assets/reload_failures` | 活动资源事务代数与失败计数 |
| `/diagnostics/codes` | 本 case 从开始到当前步骤的结构化诊断码序列 |

JSON Pointer 的转义遵循 RFC 6901：对象 ID 中的 `~` 写为 `~0`，`/` 写为 `~1`。实现需先解 `~1`，再解 `~0`；错误转义如 `~2` 必须拒绝。只读字段使用允许列表；未知路径是合同错误，而不是默认返回 null。[来源：RFC 6901](https://www.rfc-editor.org/rfc/rfc6901)

`entities_by_object` 是测试观测投影，不改变 wire schema 中实体数组和多 view 关系。若后端故意让同一对象的多个 view 表示不同状态，应按需求新增明确聚合观测合同，不能隐藏歧义。协议对象 ID 的稳定性仍由 03 约束。

### 7 断言、数值和图像比较

首版断言集合为：

| `assertion.kind` | 合同 |
|---|---|
| `eq` | 实际值与 `expected` 类型和值一致；数组顺序有定义；不做字符串/数字隐式转换 |
| `approx` | 仅用于数值；`abs(actual-expected) <= abs_tolerance + rel_tolerance * abs(expected)`；NaN/Infinity 一律失败 |
| `contains` | 实际值是数组，必须含有与 `expected` 类型和值相同的元素；不用于字符串模糊匹配 |
| `pixel_rgba8` | 从已完成 capture 的物理像素读取 RGBA8，四通道逐一满足绝对误差上限 |
| `image_diff` | 依据已批准 baseline 的比较设置，输出实际图、参考图、差异图与区域统计 |

等值断言允许 scalar 或 scalar 数组；首版不加入任意对象递归比较表达式、正则脚本、SQL 查询或 JavaScript 条件。需要更多状态时新增稳定 inspect 字段并提供正反例，不让测试依赖内部布局。

#### 7.1 解析色块

`linear_gray_patch` 走 2D 或直接 SDR 转换输入路径，关闭 UI、光照、曝光变化和色调映射，线性亮度 0.5 经 sRGB 编码后约为 188。`alpha_overlap_patch` 采用不透明蓝背景和 alpha=0.5 的红色前景，预乘混合得到线性 `(0.5,0,0.5,1)`，期望约 `(188,0,188,255)`。这两个期望由标准转换关系推导，不能从当前 shader 截一张图作为自己的真值。

3D 画质若使用固定 tone mapping，其场景线性亮度必须先经过该曲线；不能拿 3D 亮度 0.5 无条件套用 188。这里的 fixture 明确绕开那一步，以单独定位 SDR 编码与 alpha 合成。[来源：W3C sRGB 转换参考](https://www.w3.org/TR/css-color-4/#color-conversion-code)

色块样本远离边界，首版每通道允许 ±1 的量化误差。测试失败时检查：是否漏编码或重复编码、纹理采样色彩空间、alpha 是否重复预乘、是否意外启用了 tone mapping。不要自动将阈值扩大到容纳 128 与 188 的差异。

#### 7.2 257 像素捕获

RGBA8 宽度为 257 时，紧凑行字节数为 `257*4=1028`；使用 256 字节对齐的 buffer-texture copy 时，行跨度为 1280。编码 PNG 前应逐行只取前 1028 字节，不包含后续 padding。此 case 刻意使用非 64 倍数宽度，避免“只用 1920 宽截图”掩盖常见错误。[来源：wgpu COPY_BYTES_PER_ROW_ALIGNMENT](https://docs.rs/wgpu/latest/wgpu/constant.COPY_BYTES_PER_ROW_ALIGNMENT.html)

这里验证的是 buffer copy/readback；不能把这一规则错误套到具有不同限制的 `Queue::write_texture` 上传路径。

#### 7.3 基线身份与比较

baseline 稳定 key 为 `case_id + profile + render_profile + platform_class + viewport`。它没有把 engine commit、content hash、shader hash 塞进 key；这些字段属于来源证据和缓存失效依据。每改一次 shader 就换一把“没有旧基线”的 key，会绕开回归检测。

`produced_by_execution_path` 记录基线由 reference 还是 optimized 生成，但算法差分应在相同画质下进行；对 optimized 的正确性比较可以引用 reference 产生的基线。平台资格类的拆分见 09；不能把某台机器的一张图当成所有 GPU 的逐像素真值。

比较在 PNG 解码后的 sRGB8 值上进行，不比较 PNG 文件压缩字节。v0.1 `comparison` 定义：未遮罩像素的四通道归一化值用于 RMSE；若某像素任一通道的绝对差大于 `outlier_channel_delta`，该像素计入 outlier；outlier fraction 的分母是未遮罩像素数。RMSE 和 outlier fraction 必须同时不超限。alpha 不是可以默认忽略的通道。

默认示例的 RMSE≤0.01、outlier fraction≤0.005、channel delta=8 只是基线的初始候选值，需要针对固定 fixture 和真实平台校准、冻结并审核；它们不是证明任何画面正确的通用阈值。遮罩必须有矩形边界、原因和负责人，且不能超出图像。面积限制、禁止遮住交互目标及基线批准流程以 09 为准。

`approval_status=planned` 的元数据不能被 `image_diff` 当作已批准基线使用。规格校验可以允许其存在；真正运行比较时必须 `blocked`，直到捕获、审阅并正式批准。当前包的 planned 基线没有图片路径、图片 hash 或批准记录。

### 8 故障注入与诊断合同

首版 fault ID 有且只有四种。故障只在测试构建的 fixture registry 可用，玩家运行时不接受后端传来的这些指令。

| fault | provider | 恰好一次的预期诊断 | 必须保留的事实 |
|---|---|---|---|
| `invalid_patch_unknown_remove` | `atomic_bad_patch` | `UNKNOWN_VIEW_ENTITY` | 前面有效 op 也不得提交；门仍 closed，revision 保持 0，进入重同步 |
| `transport_disconnect_duplicate_replay` | `reconnect_duplicate` | `TRANSPORT_DISCONNECTED` | 不重复日志和瞬时效果；收到新的 live sync_complete 后才恢复 Ready |
| `asset_reload_invalid` | `asset_reload_invalid` | `ASSET_RELOAD_FAILED` | active generation 保持上一有效值，错误候选不能部分替换画面 |
| `shader_bad_binding` | `shader_bad_binding` | `SHADER_VALIDATION_FAILED` | 错误在 scope 中捕获；保留上一 pipeline generation；未捕获 GPU 错误为 0 |

`inject_fault.expected_diagnostic` 必须与该 fault 固定映射一致，且后续步骤显式断言 diagnostic 出现。runner 记录触发位置、candidate generation、错误 scope 和对应 case。出现预期诊断不意味着其它错误被许可；其余 GPU validation error、panic、非预期日志级 error 仍使 case 失败。

`inject_fault` 的完成点是故障已被正式执行路径处理，并产生相应状态及诊断。不能在发出损坏消息后立即读取旧状态得出“事务正确”的假结论。若已具备 provider 和设备，但代码路径在 10 秒上限内不完成，应记 `failed` 并保存因果链；只有前置能力缺失才用 `blocked`。

重连 fixture 的实际事件序列是：先处理现有 happy trace 至 seq=7/revision=2，故障触发断线，重放 seq=3..7（`delivery=replay`），最后发新的 live sync_complete seq=8。已有 seq 一律去重，瞬时效果总计仍为 1。进一步覆盖“断在 patch 的半个 UTF-8 字符处”“旧 sync_complete 位于重放尾部”等网络故障，按 09 加入额外 provider，而不是修改此固定案例的事件含义。

### 9 Fixture provider 的具体落地要求

同一 fixture 的场景控制和断言 oracle 分开实现。provider 负责给出输入，不允许读取当前渲染结果再倒推断言期望。以下是首版 provider version 1 的固定内容；新增变体另起 provider version 或 fixture ID。

| provider | 需要实现的固定行为 |
|---|---|
| `trace_happy_path` | 加载现有 7 行 trace，终点 seq=7/revision=2，门 open；不创建 GPU |
| `door_mock` | 使用现有项目、prefab、snapshot 和 sync_complete；收到 `door.open` 后才发布开门 patch；记录原始 intent 及 command targets；不能在客户端点击时直接改变门 |
| `overlap_pick` | 2D 正交、640×480、每地图单位 64 像素、焦点地图原点；两个 2×2 map-unit 的居中方块完全重叠；back layer=0、front layer=1；均 target，中心点击命中 `obj-front` |
| `occlusion_pick` | 3D 单位1米，camera eye=(0,1,6)、focus=(0,1,0)、Y up、FOV=π/3、near=0.1、far=100；尺寸(2,2,1)的前方 box 中心(0,1,2)且 behavior=block，后方同尺寸中心(0,1,0)且 behavior=target；中心点击 selection 为空 |
| `linear_gray_patch` | 整幅填充线性灰0.5，2D SDR合成路径，无UI；中心解析色值及宽257 readback检查 |
| `alpha_overlap_patch` | 同上但用蓝底+半透明红覆盖；前景的输入颜色为非预乘 RGBA，渲染路径只预乘一次 |
| `atomic_bad_patch` | 初始化到 seq=2/revision=0；使用已有坏例构造整个失败事务；没有半更新 |
| `reconnect_duplicate` | 采用第8节精确事件序列；传输故障必须经过连接状态机 |
| `asset_reload_invalid` | 有效内容事务设为 generation=1；下一候选在准备阶段失败；正式画面继续引用 generation=1 |
| `shader_bad_binding` | 已有效 sprite pipeline generation=1；尝试不匹配绑定的候选 pipeline；错误 scope 消费后只产生声明的结构化诊断 |
| `manual_ime` | 有真实窗口、已登记并有许可记录的 CJK 字体、地图和原生输入框；操作系统输入法由人操作 |

procedural fixture 的固定几何常量位于 provider version 1 的测试代码及本合同中，不能从生产场景 loader 的当前结果“生成预期”。发生不可兼容变化时修改 version 和 hash、说明原因，并检查是否只是在适配错误实现。

旧内容示例的 `ui.font_asset_ids` 当前为空，按05使用客户端分发的默认 CJK 字体。`door_mock` 窗口和 `manual_ime` provider 可以复用该字体，但报告仍需记录实际加载的字体来源、许可证与 hash。只有默认和显式配置字体均不可用时，才按缺能力或内容加载错误处理；不能用缺字方框截图充数。

### 10 结果状态、聚合与退出码

run report 记录 `suite_id`、`suite_path`、`suite_sha256`、三个执行轴、实际环境、每个 case 的 required 标志、状态、执行断言数和 artifact hash。case 名单必须与引用 suite 完全一致。自动通过的 case 必须执行至少 suite 声明的全部断言数量，并提供实际证据；人工通过必须附 reviewer 记录。

| 状态 | 含义 |
|---|---|
| `passed` | 已真正执行，并满足全部断言或人工清单 |
| `failed` | 条件具备且已执行，结果违反合同，包括超时、GPU错误、断言差异 |
| `blocked` | 缺必要能力、provider、设备或已批准基线，无法完成验证 |
| `skipped` | 非必需 case 因预先批准的原因不执行，必须有 review record；必需 case 不能 skipped |
| `not_run` | 尚未开始执行；设计包样例使用此状态 |

suite `passed` 要求所有必需 case 均 `passed`；其余只允许 `passed` 或有批准记录的非必需 `skipped`。任意真实失败使 suite `failed`；存在未解决的 blocked 或部分未执行使 suite `blocked`；全部未执行时为 `not_run`。不能通过去掉 GPU case、把 required 改 false 或过滤结果来让同一 suite 变绿。

`engine_executed=false` 的 report 中不能有任何 passed case。GPU通过报告必须给出 OS、真实设备、图形 backend 与实现 commit；驱动信息尽力读取，API确实不可得时允许 `driver=null`，但必须提供非空 `driver_unavailable_reason`，不能捏造版本；还要满足所需 capabilities。声称用了窗口但实际只有软件离屏适配器，是报告错误。

CLI 保持 [05 Agent 工具](#05-agent-工具) 的退出码，不创建另一套：0 成功；2 参数/Schema；3 缺文件或依赖；4 后端连接/同步；5 GPU/图形/窗口；6 hash 冲突；7 测试或性能断言失败；8 内部错误。单个 case 的 blocked 原因决定对应非零码；同一批有多个失败时，先将完整 report 写盘，再返回具有明确优先级的码：内部错误8→已执行断言失败7→hash6→图形5→连接4→文件3→参数2。报告才是每个 case 的最终说明，不能只看一个汇总退出码。

### 11 CLI 与证据目录合同

以下命令是实施阶段必须提供的接口，当前设计包没有声称它们已存在：

```bash
agf test plan --changed-files reports/changed-files.txt --json
agf test run --suite examples/tests/valid/06-color-readback.json --out reports/color-readback --json
agf test replay --bundle reports/failure-001 --out reports/replay-001 --json
agf test baseline propose --run reports/color-readback --out reports/proposal-001 --json
agf test baseline accept --proposal reports/proposal-001/proposal.json --review-record reports/review-001.json --json
```

`--changed-files` 为仓库相对路径的 UTF-8 一行一条清单，包含新增、删除以及 rename 两侧路径。plan 应输出所选 case、依赖原因、估算时间、执行模式和缺失能力，不立即改动基线。新增未知目录、Schema、依赖锁文件或测试路由表变化必须走 09 的保守升级规则。

`--out` 是一次运行的独立证据包目录，至少有 `run.json`、`environment.json`、`steps.jsonl`、`diagnostics.jsonl`。需要可重放时，在包内按原测试根相对结构镜像复制引用输入，例如 `examples/tests/valid/...`、fixture及源文件；run.json中的suite/fixture引用指向这些副本，capture等artifact路径相对于包根。不要递归复制主run.json自身或整个reports目录。只有元数据而没有必需输入字节的目录必须标记为 metadata-only，不能称为可重放bundle。图形 case 另保存 `captures/<capture_id>.png`、`captures/<capture_id>.json` 和同帧 semantic snapshot；失败时保存 diff、消息 trace、输入事件、虚拟时钟、随机种子、资源/pipeline 代数与最小复现入口。

replay 将 bundle 作为独立解析根，不依赖原始工作目录；必须先核对 bundle 的 source hashes、工具版本和能力；不能静默使用工作区“看起来相同”的新文件。缺少 GPU 的机器仍可重放语义部分，但其图形部分保持 blocked。最小化操作应保留导致故障的协议因果前提，不允许删除 snapshot、seq关联或错误的上下文之后产生一个不同故障，再声称原问题已复现。

baseline propose 只生成审阅候选及对比证据；accept 必须引用明确的 review record 并保留原基线版本。新图不覆盖旧图后再让测试发现“它们相同”。测试框架不应为了自动修复CI而自行接受本次失败截图。`planned` fixture 不得出现在 passed case 中；仅将 implementation_status 改写为 implemented 仍不足以通过实际 runner 的 provider registry 检查。

### 12 当前规格验证与下一步实施

在本包根目录执行以下命令即可复核已交付的规格文件：

```bash
python3 tools/validate_contract.py
python3 tools/validate_test_specs.py
```

第一个命令校验既有 wire/content 合同、正反例和参考 trace；第二个命令检查新增测试 Schema、11 个 fixture 的真实引用/hash、10 个 suite 的 13 个 case、planned baseline、未执行报告，以及 11 个坏例。第二个报告写入 `examples/tests/SPEC_VALIDATION_REPORT.json`。

11 个坏例分别证明：错误 JSON Pointer 被拒绝、未知可执行 step 被拒绝、缺就绪屏障的截图被拒绝、fixture hash 错误被拒绝、GPU模式漏能力声明被拒绝、必需case blocked却汇总passed被拒绝、没有图片与审核记录的approved基线被拒绝、重复case ID被拒绝、planned provider却报告passed被拒绝、执行断言数少于suite声明却报告passed被拒绝。

这些检查可立即减少 Codex 从错误规格出发实现的概率。真正实现 runner 时，应先让“故意错误的渲染/故意丢失的对象/故意重复的命令”导致相应测试失败，再连接生产路径；只有 checker 能识别目标故障，测试通过才有含义。09 中的故障探针与基线审阅仍是必需门槛。

来源核对日期：2026-11-21。外部来源仅用于 JSON Pointer、sRGB 转换与 wgpu copy 对齐事实；case IDs、字段、阈值、状态机及运行流程是本项目设计决定，不能被误读成相关库自带的功能。

附加编码坏例将 deadline_ms 写成 10000.0，规格校验器按 AGF 的整数 token 合同拒绝；这一限制只作用于 Schema 中的 integer 字段，不会把浮点期望值或一般 number 字段一并禁止。

## 11 关键完整示例与交付校验

以下示例来自包内相应文件。内容中的 builtin 是待实施的符号资源，测试中的 provider 是待实现夹具；没有用占位图片冒充 GPU 结果。

### 项目入口

包内文件 `examples/content/project.agf.json`。

```json
{
  "schema_version": "agf-content/0.1",
  "kind": "project",
  "project_id": "agf-demo",
  "title": "AGF 双模式宅邸示例",
  "locale": "zh-CN",
  "asset_manifest": "assets.json",
  "prefab_catalog": "prefabs.json",
  "scene_files": [
    "hall.scene.json"
  ],
  "default_scene_id": "haunted-house-hall",
  "default_profile": "2d",
  "backend": {
    "transport": "http_sse",
    "url": "http://127.0.0.1:4317",
    "token_env": "AGF_BACKEND_TOKEN"
  },
  "ui": {
    "font_asset_ids": [],
    "scale": 1.0,
    "theme": "dark"
  }
}
```

### 同一逻辑空间的两种相机

包内文件 `examples/content/hall.scene.json`。

```json
{
  "schema_version": "agf-content/0.1",
  "kind": "scene",
  "scene_id": "haunted-house-hall",
  "title": "宅邸走廊",
  "meters_per_map_unit": 1.0,
  "pixels_per_map_unit": 64.0,
  "bounds": {
    "min_u": 0,
    "min_v": 0,
    "max_u": 12,
    "max_v": 8
  },
  "grid": {
    "cell_size": 1.0,
    "origin": {
      "u": 0,
      "v": 0
    }
  },
  "map_asset_id": null,
  "decorations": [],
  "cameras": [
    {
      "id": "overview-2d",
      "profile": "2d",
      "projection": "orthographic",
      "focus": {
        "u": 6,
        "v": 4,
        "h": 0
      },
      "distance": 10,
      "yaw_rad": 0,
      "pitch_rad": -1.57079632679,
      "ortho_height": 10,
      "fov_y_rad": 1.0471975512,
      "near": 0.1,
      "far": 1000,
      "controls": {
        "min_distance": 2,
        "max_distance": 200,
        "min_ortho_height": 2,
        "max_ortho_height": 128,
        "min_pitch_rad": -1.57079632679,
        "max_pitch_rad": -1.57079632679
      }
    },
    {
      "id": "overview-3d",
      "profile": "3d",
      "projection": "orthographic",
      "focus": {
        "u": 6,
        "v": 4,
        "h": 0
      },
      "distance": 15,
      "yaw_rad": 0.785398163,
      "pitch_rad": -0.785398163,
      "ortho_height": 12,
      "fov_y_rad": 1.0471975512,
      "near": 0.1,
      "far": 1000,
      "controls": {
        "min_distance": 2,
        "max_distance": 200,
        "min_ortho_height": 2,
        "max_ortho_height": 128,
        "min_pitch_rad": -1.4835298642,
        "max_pitch_rad": -0.2617993878
      }
    }
  ],
  "environment": {
    "clear_rgba": [
      0.12,
      0.13,
      0.15,
      1
    ],
    "ambient_brightness": 100,
    "sun_illuminance_lux": 15000,
    "sun_yaw_rad": 0.7,
    "sun_pitch_rad": -0.8,
    "shadows_enabled": true
  }
}
```

### 角色与门的双模式绑定

包内文件 `examples/content/prefabs.json`。

```json
{
  "schema_version": "agf-content/0.1",
  "kind": "prefab_catalog",
  "prefabs": [
    {
      "prefab_id": "actor.investigator",
      "profiles": {
        "2d": {
          "asset_id": "builtin-token",
          "size": [
            0.8,
            0.8,
            1
          ],
          "root_rotation_rad": [
            0,
            0,
            0
          ],
          "pivot": [
            0.5,
            0.0,
            0.0
          ],
          "layer": 20,
          "pick": {
            "mode": "proxy",
            "behavior": "target",
            "shape": "rect",
            "size": [
              0.8,
              0.8
            ],
            "offset": [
              0,
              0.4,
              0
            ]
          },
          "states": {
            "idle": {
              "tint": [
                0.25,
                0.4,
                0.9,
                1
              ]
            }
          }
        },
        "3d": {
          "asset_id": "builtin-cube",
          "size": [
            0.8,
            1.8,
            0.8
          ],
          "root_rotation_rad": [
            0,
            0,
            0
          ],
          "pivot": [
            0.5,
            0.0,
            0.5
          ],
          "layer": 20,
          "pick": {
            "mode": "proxy",
            "behavior": "target",
            "shape": "box",
            "size": [
              0.8,
              1.8,
              0.8
            ],
            "offset": [
              0,
              0.9,
              0
            ]
          },
          "states": {
            "idle": {
              "tint": [
                0.25,
                0.4,
                0.9,
                1
              ]
            }
          }
        }
      }
    },
    {
      "prefab_id": "prop.door",
      "profiles": {
        "2d": {
          "asset_id": "builtin-token",
          "size": [
            0.2,
            1.2,
            1
          ],
          "root_rotation_rad": [
            0,
            0,
            0
          ],
          "pivot": [
            0.5,
            0.0,
            0.0
          ],
          "layer": 10,
          "pick": {
            "mode": "proxy",
            "behavior": "target",
            "shape": "rect",
            "size": [
              0.2,
              1.2
            ],
            "offset": [
              0,
              0.6,
              0
            ]
          },
          "states": {
            "closed": {
              "tint": [
                0.5,
                0.3,
                0.15,
                1
              ]
            },
            "open": {
              "rotation_offset_rad": 1.57079632679,
              "tint": [
                0.25,
                0.8,
                0.35,
                1
              ]
            }
          }
        },
        "3d": {
          "asset_id": "builtin-cube",
          "size": [
            0.2,
            2.2,
            1.2
          ],
          "root_rotation_rad": [
            0,
            0,
            0
          ],
          "pivot": [
            0.5,
            0.0,
            0.5
          ],
          "layer": 10,
          "pick": {
            "mode": "proxy",
            "behavior": "target",
            "shape": "box",
            "size": [
              0.2,
              2.2,
              1.2
            ],
            "offset": [
              0,
              1.1,
              0
            ]
          },
          "states": {
            "closed": {
              "tint": [
                0.5,
                0.3,
                0.15,
                1
              ]
            },
            "open": {
              "rotation_offset_rad": 1.57079632679,
              "tint": [
                0.25,
                0.8,
                0.35,
                1
              ]
            }
          }
        }
      }
    }
  ]
}
```

### 权威快照

包内文件 `examples/valid/01-snapshot.json`。

```json
{
  "protocol": "agf/0.1",
  "session_id": "session-demo-001",
  "epoch": "2b65442c-2d8d-4d16-9916-2bbac7f10001",
  "seq": 1,
  "delivery": "live",
  "type": "view.snapshot",
  "payload": {
    "revision": 0,
    "view": {
      "scene_id": "haunted-house-hall",
      "entities": [
        {
          "id": "view-investigator",
          "object_id": "actor-investigator",
          "prefab": "actor.investigator",
          "pose": {
            "u": 2.5,
            "v": 3.5,
            "h": 0,
            "yaw_rad": 0
          },
          "state": "idle",
          "label": "调查员",
          "pickable": true,
          "actions": []
        },
        {
          "id": "view-door",
          "object_id": "door-study",
          "prefab": "prop.door",
          "pose": {
            "u": 5.0,
            "v": 2.5,
            "h": 0,
            "yaw_rad": 0
          },
          "state": "closed",
          "label": "书房门",
          "pickable": true,
          "actions": [
            {
              "action_id": "door.open",
              "label": "打开",
              "target_kind": "object",
              "enabled": true,
              "fields": []
            }
          ]
        }
      ],
      "ui": {
        "log": [
          {
            "message_id": "msg-start",
            "kind": "narration",
            "text": "你站在宅邸的走廊里，书房门紧闭。"
          }
        ],
        "inspection": null,
        "inventory": [],
        "actions": [
          {
            "action_id": "actor.move",
            "label": "移动",
            "target_kind": "point",
            "enabled": true,
            "fields": []
          }
        ],
        "status_text": "请选择目标或输入你的行动",
        "input_enabled": true
      },
      "visibility": {
        "mode": "all"
      },
      "overlays": []
    }
  }
}
```

### 结构化动作

包内文件 `examples/valid/02-command-open.json`。

```json
{
  "protocol": "agf/0.1",
  "type": "player.command",
  "session_id": "session-demo-001",
  "epoch": "2b65442c-2d8d-4d16-9916-2bbac7f10001",
  "command_id": "cmd-open-001",
  "observed_revision": 0,
  "actor_ids": [
    "actor-investigator"
  ],
  "input": {
    "kind": "action",
    "action_id": "door.open",
    "targets": [
      {
        "kind": "object",
        "object_id": "door-study"
      }
    ],
    "args": {}
  }
}
```

### 自由文本意图

包内文件 `examples/valid/03-command-intent.json`。

```json
{
  "protocol": "agf/0.1",
  "type": "player.command",
  "session_id": "session-demo-001",
  "epoch": "2b65442c-2d8d-4d16-9916-2bbac7f10001",
  "command_id": "cmd-intent-001",
  "observed_revision": 0,
  "actor_ids": [
    "actor-investigator"
  ],
  "input": {
    "kind": "intent",
    "text": "我先贴近门缝听一会儿，再问同伴有没有闻到异常气味。",
    "context": {
      "selected_object_ids": [
        "door-study"
      ]
    }
  }
}
```

### 原子更新

包内文件 `examples/valid/04-patch-open.json`。

```json
{
  "protocol": "agf/0.1",
  "session_id": "session-demo-001",
  "epoch": "2b65442c-2d8d-4d16-9916-2bbac7f10001",
  "seq": 3,
  "delivery": "live",
  "type": "view.patch",
  "payload": {
    "base_revision": 0,
    "revision": 1,
    "ops": [
      {
        "op": "entity.upsert",
        "entity": {
          "id": "view-door",
          "object_id": "door-study",
          "prefab": "prop.door",
          "pose": {
            "u": 5.0,
            "v": 2.5,
            "h": 0,
            "yaw_rad": 0
          },
          "state": "open",
          "label": "书房门",
          "pickable": true,
          "actions": []
        }
      },
      {
        "op": "ui.replace",
        "ui": {
          "log": [
            {
              "message_id": "msg-start",
              "kind": "narration",
              "text": "你站在宅邸的走廊里，书房门紧闭。"
            },
            {
              "message_id": "msg-open",
              "kind": "narration",
              "text": "门缓缓打开。"
            }
          ],
          "inspection": null,
          "inventory": [],
          "actions": [
            {
              "action_id": "actor.move",
              "label": "移动",
              "target_kind": "point",
              "enabled": true,
              "fields": []
            }
          ],
          "status_text": "书房门已经打开",
          "input_enabled": true
        }
      }
    ]
  }
}
```

### 命令终态

包内文件 `examples/valid/05-command-result.json`。

```json
{
  "protocol": "agf/0.1",
  "session_id": "session-demo-001",
  "epoch": "2b65442c-2d8d-4d16-9916-2bbac7f10001",
  "seq": 4,
  "delivery": "live",
  "type": "command.result",
  "payload": {
    "command_id": "cmd-open-001",
    "status": "succeeded",
    "code": "OK",
    "message": "门已经打开",
    "applied_revision": 1
  }
}
```

### 程序化房屋配方

包内文件 `examples/content/house.recipe.json`。

```json
{
  "schema_version": "agf-content/0.1",
  "kind": "recipe",
  "recipe_id": "house-small-01",
  "generator": "builtin.house",
  "generator_version": "1",
  "seed": 42,
  "parameters": {
    "width_m": 4,
    "depth_m": 5,
    "wall_height_m": 2.5,
    "roof_height_m": 1.5,
    "wall_color": "#ad9270",
    "roof_color": "#785033"
  },
  "output_asset_id": "house-small-01",
  "output_path": "generated/house-small-01.glb",
  "provenance": {
    "origin": "original",
    "source_url": "",
    "license": "LicenseRef-Project-Original",
    "author": "AGF example",
    "attribution": ""
  }
}
```

### 2D token 配方

包内文件 `examples/content/token.recipe.json`。

```json
{
  "schema_version": "agf-content/0.1",
  "kind": "recipe",
  "recipe_id": "investigator-token-01",
  "generator": "builtin.token",
  "generator_version": "1",
  "seed": 42,
  "parameters": {
    "size_px": 128,
    "shape": "circle",
    "fill_color": "#4066cc",
    "border_color": "#ffffff",
    "border_px": 4
  },
  "output_asset_id": "investigator-token-01",
  "output_path": "generated/investigator-token-01.png",
  "provenance": {
    "origin": "original",
    "source_url": "",
    "license": "LicenseRef-Project-Original",
    "author": "AGF example",
    "attribution": ""
  }
}
```

### 2D 行动测试规格

包内文件 `examples/tests/valid/02-door-2d.json`。

```json
{
  "schema_version": "agf-test/0.1",
  "kind": "suite",
  "suite_id": "TS-DOOR-2D",
  "execution": {
    "mode": "offscreen_gpu",
    "profile": "2d",
    "render_profile": "reference_v1",
    "execution_path": "reference",
    "viewport": {
      "width": 640,
      "height": 480,
      "scale_factor": 1
    },
    "seed": 42,
    "tick_hz": 60
  },
  "requires": [
    "cpu_core",
    "gpu_render"
  ],
  "cases": [
    {
      "id": "TC-DOOR-2D",
      "required": true,
      "fixture": {
        "id": "fx.door",
        "path": "examples/tests/fixtures/fx.door.json",
        "sha256": "sha256:34aa20b2b6e0aed3692f1b3b5fe671d790bc018f6c8c716739e0df08185e6497"
      },
      "requires": [
        "input_router",
        "capture_rgba8"
      ],
      "purpose": "两种表现共享相同 object_id、行动与权威状态；对象锚点投影后走真实拾取。",
      "automation": "automatic",
      "steps": [
        {
          "op": "await",
          "barrier": {
            "kind": "scene_ready"
          },
          "deadline_ms": 10000
        },
        {
          "op": "input",
          "event": {
            "kind": "pointer_click",
            "button": "left",
            "position": {
              "kind": "object_anchor",
              "object_id": "door-study"
            },
            "shift": false
          }
        },
        {
          "op": "assert",
          "assertion": {
            "kind": "eq",
            "pointer": "/semantic/selection",
            "expected": [
              "door-study"
            ]
          }
        },
        {
          "op": "input",
          "event": {
            "kind": "invoke_action",
            "action_id": "door.open"
          }
        },
        {
          "op": "await",
          "barrier": {
            "kind": "view_revision",
            "at_least": 1
          },
          "deadline_ms": 10000
        },
        {
          "op": "assert",
          "assertion": {
            "kind": "eq",
            "pointer": "/semantic/entities_by_object/door-study/state",
            "expected": "open"
          }
        },
        {
          "op": "assert",
          "assertion": {
            "kind": "eq",
            "pointer": "/input/last_command_target_ids",
            "expected": [
              "door-study"
            ]
          }
        },
        {
          "op": "await",
          "barrier": {
            "kind": "scene_ready"
          },
          "deadline_ms": 10000
        },
        {
          "op": "await",
          "barrier": {
            "kind": "gpu_idle"
          },
          "deadline_ms": 10000
        },
        {
          "op": "capture",
          "capture_id": "door-open",
          "target": "final_sdr"
        },
        {
          "op": "assert",
          "assertion": {
            "kind": "eq",
            "pointer": "/render/uncaptured_gpu_error_count",
            "expected": 0
          }
        }
      ]
    }
  ]
}
```

### 颜色与奇数宽读回测试规格

包内文件 `examples/tests/valid/06-color-readback.json`。

```json
{
  "schema_version": "agf-test/0.1",
  "kind": "suite",
  "suite_id": "TS-COLOR-READBACK",
  "execution": {
    "mode": "offscreen_gpu",
    "profile": "2d",
    "render_profile": "reference_v1",
    "execution_path": "reference",
    "viewport": {
      "width": 257,
      "height": 257,
      "scale_factor": 1
    },
    "seed": 42,
    "tick_hz": 60
  },
  "requires": [
    "cpu_core",
    "gpu_render"
  ],
  "cases": [
    {
      "id": "TC-GRAY-257",
      "required": true,
      "fixture": {
        "id": "fx.gray",
        "path": "examples/tests/fixtures/fx.gray.json",
        "sha256": "sha256:3e519dddd2627938d41dacd21f67a1d75a67fcf375099eb0183e295f222e686d"
      },
      "requires": [
        "capture_rgba8"
      ],
      "purpose": "宽257 RGBA8行未对齐：GPU copy行1280字节，编码PNG前剔除至1028；同时核对线性色彩。",
      "automation": "automatic",
      "steps": [
        {
          "op": "await",
          "barrier": {
            "kind": "scene_ready"
          },
          "deadline_ms": 10000
        },
        {
          "op": "await",
          "barrier": {
            "kind": "gpu_idle"
          },
          "deadline_ms": 10000
        },
        {
          "op": "capture",
          "capture_id": "color",
          "target": "final_sdr"
        },
        {
          "op": "assert",
          "assertion": {
            "kind": "pixel_rgba8",
            "capture": "color",
            "x": 128,
            "y": 128,
            "expected": [
              188,
              188,
              188,
              255
            ],
            "channel_tolerance": 1
          }
        },
        {
          "op": "assert",
          "assertion": {
            "kind": "eq",
            "pointer": "/render/readback/width",
            "expected": 257
          }
        },
        {
          "op": "assert",
          "assertion": {
            "kind": "eq",
            "pointer": "/render/readback/padded_bytes_per_row",
            "expected": 1280
          }
        },
        {
          "op": "assert",
          "assertion": {
            "kind": "eq",
            "pointer": "/render/readback/png_bytes_per_row",
            "expected": 1028
          }
        },
        {
          "op": "assert",
          "assertion": {
            "kind": "eq",
            "pointer": "/render/uncaptured_gpu_error_count",
            "expected": 0
          }
        }
      ]
    },
    {
      "id": "TC-ALPHA-257",
      "required": true,
      "fixture": {
        "id": "fx.alpha",
        "path": "examples/tests/fixtures/fx.alpha.json",
        "sha256": "sha256:43a8823b16994607f0ed9d78dbf50f05cf97417f238e97a7ad79cedcccffc356"
      },
      "requires": [
        "capture_rgba8"
      ],
      "purpose": "宽257 RGBA8行未对齐：GPU copy行1280字节，编码PNG前剔除至1028；同时核对线性色彩。",
      "automation": "automatic",
      "steps": [
        {
          "op": "await",
          "barrier": {
            "kind": "scene_ready"
          },
          "deadline_ms": 10000
        },
        {
          "op": "await",
          "barrier": {
            "kind": "gpu_idle"
          },
          "deadline_ms": 10000
        },
        {
          "op": "capture",
          "capture_id": "color",
          "target": "final_sdr"
        },
        {
          "op": "assert",
          "assertion": {
            "kind": "pixel_rgba8",
            "capture": "color",
            "x": 128,
            "y": 128,
            "expected": [
              188,
              0,
              188,
              255
            ],
            "channel_tolerance": 1
          }
        },
        {
          "op": "assert",
          "assertion": {
            "kind": "eq",
            "pointer": "/render/readback/width",
            "expected": 257
          }
        },
        {
          "op": "assert",
          "assertion": {
            "kind": "eq",
            "pointer": "/render/readback/padded_bytes_per_row",
            "expected": 1280
          }
        },
        {
          "op": "assert",
          "assertion": {
            "kind": "eq",
            "pointer": "/render/readback/png_bytes_per_row",
            "expected": 1028
          }
        },
        {
          "op": "assert",
          "assertion": {
            "kind": "eq",
            "pointer": "/render/uncaptured_gpu_error_count",
            "expected": 0
          }
        }
      ]
    }
  ]
}
```

### 明确未执行的测试报告

包内文件 `examples/tests/valid/11-not-run-report.json`。

```json
{
  "schema_version": "agf-test/0.1",
  "kind": "run_report",
  "run_id": "example-not-run",
  "suite_id": "TS-DOOR-2D",
  "execution": {
    "mode": "offscreen_gpu",
    "profile": "2d",
    "render_profile": "reference_v1",
    "execution_path": "reference",
    "viewport": {
      "width": 640,
      "height": 480,
      "scale_factor": 1
    },
    "seed": 42,
    "tick_hz": 60
  },
  "status": "not_run",
  "engine_executed": false,
  "environment": {
    "os": null,
    "gpu": null,
    "driver": null,
    "backend": null,
    "engine_commit": null,
    "available_capabilities": [],
    "driver_unavailable_reason": null
  },
  "cases": [
    {
      "case_id": "TC-DOOR-2D",
      "required": true,
      "status": "not_run",
      "reason": "设计包仅提供测试合同；引擎和runner尚未实现。",
      "assertions_run": 0,
      "artifacts": [],
      "review_record": null
    }
  ],
  "suite_path": "examples/tests/valid/02-door-2d.json",
  "suite_sha256": "sha256:98da46cba0d5a15c123baca8800cc5754923b4f3046a06db37494c04abd4d2cc"
}
```

### 本次真实校验范围

协议与内容检查：2 份 Schema、23 个正例、10 个坏例、7 条消息 trace。测试规格检查：1 份 Schema、23 份正例文档、10 个 suite 定义、13 个 case 定义、11 个坏例。这些是实际执行的规格校验，不能称为引擎用例通过；Rust 引擎、GPU、窗口、真机性能和真实 TRPG 接入尚未实现或执行。fixture providers 当前均 planned，批准的图像基线为 0。
