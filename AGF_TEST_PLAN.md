# AGF 自研版测试方案与实施验收

**设计 v0.2　2026 年 11 月 21 日**

本文件完整收录测试体系、机器测试合同和实施/验收路线。配合完整 AGF 设计中的 Rust 架构、自研渲染器、协议与资产合同使用。目标是缩短 AI 开发的验证与失败定位周期，保持可观察结果和发布资格的可信度。

这里的引擎、GPU、窗口、性能用例是待实现与待执行合同。当前可运行的是文档包的 Python 规格校验；不把预期结果、planned fixture 或基线元数据称为真实引擎通过证据。

## 目录

- [09 测试体系](#09-测试体系)
- [10 机器测试合同](#10-机器测试合同)
- [06 实施与验收](#06-实施与验收)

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

测试分层、改动路由、运行预算和发布资格以 [09 测试体系](#09-测试体系) 为准；GPU 和捕获语义以 08 自研渲染器（见完整设计的08 自研渲染器） 为准；本章是 JSON 字段及步骤语义的唯一权威。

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

CLI 保持 05 Agent 工具（见完整设计的05 Agent 工具） 的退出码，不创建另一套：0 成功；2 参数/Schema；3 缺文件或依赖；4 后端连接/同步；5 GPU/图形/窗口；6 hash 冲突；7 测试或性能断言失败；8 内部错误。单个 case 的 blocked 原因决定对应非零码；同一批有多个失败时，先将完整 report 写盘，再返回具有明确优先级的码：内部错误8→已执行断言失败7→hash6→图形5→连接4→文件3→参数2。报告才是每个 case 的最终说明，不能只看一个汇总退出码。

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

## 交付时的规格校验

协议与内容检查：2 份 Schema、23 个正例、10 个坏例、7 条消息 trace。测试规格检查：1 份 Schema、23 份正例文档、10 个 suite 定义、13 个 case 定义、11 个坏例。这些是实际执行的规格校验，不能称为引擎用例通过；Rust 引擎、GPU、窗口、真机性能和真实 TRPG 接入尚未实现或执行。fixture providers 当前均 planned，批准的图像基线为 0。
