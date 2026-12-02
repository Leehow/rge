# 07 决策、依据与版本演进

## 1 本版的关键决策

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

## 2 候选依赖与实际锁定

资料核验日期为 **2026 年 11 月 21 日**。公开包页可查到 wgpu 30.0.2、egui-wgpu 0.37.0 和 winit 0.30.13；egui-wgpu 的依赖范围包含 wgpu 30.0 与 winit 0.30.13。它们构成 M0 的候选组合，不是经过本项目验证的 lockfile。[R1][R2][R3]

M0 要保存完整依赖树与 features，检查整个组合的 Rust/MSRV，而非只看 wgpu 的最低版本。采用 Rust 2024 edition，具体工具链版本以成功构建为准。建立 2D 纹理、3D 三角形、中文 UI、离屏 readback 与 surface resize 的最小 probe；将实际结果和不足写入 dependency-baseline。锁定后使用 `--locked`，升级单独执行相关 gate。

wgpu 提供跨平台 GPU API，文档列出 Vulkan、Metal、D3D12 等后端；它不会替 AGF 决定场景结构、光照算法或游戏输入。原生目标首选 Windows/DX12、Linux/Vulkan、macOS/Metal。某个 API 在库中可用不意味着每台设备支持本产品的完整画质配置，实际 feature/limit/format 能力仍需探测。[R1]

wgpu 的 noop backend 不执行真实 GPU 计算，不能当图像/计算测试通过证据。软件 adapter 可提供额外功能测试覆盖，但不证明目标物理 GPU 的性能或驱动行为。[R1]

离线导入工具 `tools/asset-import`（A-LIB，ADR-023）是独立 crate，不属于引擎 workspace。它用 `meshopt` 0.7（meshoptimizer 的 Rust 绑定，MIT OR Apache-2.0，vendored C++ 经 `cc` 编译）做二次误差简化。这个依赖只记录在 `tools/asset-import/Cargo.lock`，引擎 `Cargo.lock` 不变，运行时也不加载它。下载调用系统 `curl`，不引入 HTTP 依赖。

## 3 主要技术依据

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

## 4 真实后端的接入检查

已有 Rust TRPG 是首选真实适配对象。接入时读取实际仓库与版本，确认启动、认证、对象 ID、地点/位置、玩家可见状态、行动入口、叙事流、终态结果、持久化与幂等。当前设计没有读取真实仓库，不能凭空声明某函数或端点可直接调用。

如果后端只有文字地点，项目可显式映射“地点→SceneDefinition”“对象→表现锚点”；地图位置只作表现，不能从叙事文本自动变成权威路径与可达性。如果只存在叙事而没有结构化事实，先在 adapter 合同解决，不能在客户端对句子做关键词判断。

接入证据必须覆盖：真实玩家输入 → AGF 命令 → 实际后端调用 → 结构化结果/文字 → 权威视图 → 可见更新；拒绝与重连也在测试内。模拟后端回显自由文字只证明传输完整，不证明已经实现 TRPG 推理或规则能力。

## 5 风险、症状与验证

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

## 6 版本与迁移

设计 v0.2 不改变 wire 0.1 和 content 0.1 的既有字段、逻辑坐标与幂等语义。测试格式单独版本化为 agf-test/0.1，工具输出 envelope 保持 agf-tool/0.1。内部 cooked 资产和 GPU pipeline cache 是可重建缓存，升级 importer/renderer 时可使其失效；不得因此修改源资产或后端 ID。

Schema 对已知对象严格限制字段。新必需字段、枚举或操作需要明确版本或能力协商；不能先默默接受，再让旧客户端丢掉关键含义。未来扩展命名空间要同时定义 required/optional 与未知处理规则。

源内容迁移在临时目录完成校验，再提交新 content_hash。图像基线迁移保留旧记录、差异与审查；算法优化没有合法理由改变语义时不能通过重置 baseline 消除失败。设计里可以调整预算，但必须写明测量依据，而不是为了放行一次回归改阈值。

## 7 研究方向

首版之后可按实际项目需要研究策略地图的大范围渲染、图层覆盖、多层场景、GPU culling、间接绘制、更高级材质、动态地形、二进制批量更新或同进程模拟数据共享。没有“必须先在完整引擎插件里表达”的限制。

每项研究从可验证问题开始：目标场景、指标、参考行为、能力要求、失败回退、实验组合和升级条件。探索可以大胆，完成状态仍以可重现证据表达。首版的最终证明是两个后端、两种表现、鼠标和自由文本同一合同、可导入/制作资产、可重复运行测试以及真实的可交互画面。

## 8 采用优先决策表（ADR-034）

本节只做调查与决定，不改代码。**核验日期 2026-11-25**。许可一律读上游源码树里的文件：用 GitHub API `repos/<owner>/<repo>/license` 取许可文件路径与 SPDX 判定，判定为 `NOASSERTION` 或多许可时再读原文；下表“核验”列给出所读文件。没有许可文件的仓库按“未授权”处理，只能读思路，不能抄代码。Rust 依赖的许可另从本机 cargo registry 里锁定版本的 `Cargo.toml` 读取。没有下载或克隆任何仓库。

决定的四种取值：

- **依赖**：作为 crate 或外部工具直接使用。
- **移植**：把代码复制或翻译进我们的源码。文件头写来源 URL、commit、许可与版权行，并登记 `THIRD_PARTY.md`。
- **参考**：照着文档或实现写，不复制代码。
- **保留自研（对照 X）**：现有实现已过门禁，用 X 做一次对照评审，差距大再升级为移植。

工作量：S ≤ 2 天，M ≤ 1 周，L > 1 周。lane 名沿用现有工作流（LIGHT-1、D-2、D-6、CLOUD、P-1、P-3、P-6、P-8、P-10、RAPIER、A-1、A-LIB）；“新开”是本表建议新开的 lane。

**移植 Bevy 着色器的注意事项**：Bevy `main` 与 v0.20.x 已把着色器改成 `.wesl`（用 `@if` 条件编译和模块导入），v0.19.1 是最后一个用纯 `.wgsl` 的标签（已核对 `crates/bevy_pbr/src/ssao/` 在两个标签下的文件名）。移植时优先取 v0.19.1；只有 v0.20 才有的功能（如 `contact_shadows`）要手工把 WESL 展开成 WGSL。Bevy 着色器依赖它自己的 view/mesh 绑定，所以只能移植算法函数，不能当依赖用。

### 8.1 光照与阴影（第一优先）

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

### 8.2 天空、大气与雾

| # | 子系统 | 现状 | 候选与许可（核验文件） | 适配 | 工作量 | 决定与理由 | lane |
|---|---|---|---|---|---|---|---|
| 10 | 大气与天空 | 自研解析 Rayleigh 渐变（`outdoor.wgsl`） | Hillaire 2020 参考实现：MIT（[sebh/UnrealEngineSkyAtmosphere `LICENSE`](https://github.com/sebh/UnrealEngineSkyAtmosphere/blob/master/LICENSE)，HLSL）。Bevy `atmosphere`（transmittance、multiscattering、sky-view、aerial-view LUT）：MIT/Apache-2.0 | Bevy v0.19.1 是现成 WGSL，参数（Rayleigh/Mie/臭氧密度）本身就是数据 | M | **移植 Bevy atmosphere**：同时得到天空和远景空气透视，对远景环的帮助最大 | D-6 |
| 11 | 高度雾、体积雾 | 自研高度雾 | Bevy `fog`（距离/大气雾）与 `volumetric_fog`（沿视线步进并采样阴影）：MIT/Apache-2.0 | WGSL；体积雾要读我们的 CSM | M | **高度雾保留自研（对照 Bevy fog）**；体积雾（光柱）推迟到 #10 之后，再移植 Bevy `volumetric_fog` | D-6 |
| 12 | 体积云 | 自研（ag/cloud-look） | Hillaire 2016 Frostbite 课程笔记与 Schneider Nubis 只读技术。SebLague/Clouds：MIT（[`LICENSE`](https://github.com/SebLague/Clouds/blob/master/LICENSE)，Unity HLSL）。Bevy 没有体积云 | 没有可直接用的 WGSL 实现 | S | **保留自研，对照 Hillaire 2016**：核对能量守恒积分和多次散射近似 | CLOUD |

### 8.3 影响画面的其他项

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

### 8.4 其余子系统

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

### 8.5 仅影响性能（推迟）

| # | 子系统 | 候选与许可 | 决定 | lane |
|---|---|---|---|---|
| 31 | TAAU 与超分 | 自研 WGSL TAA；MetalFX 后端（Apple 系统框架，不随包分发）在 P-6 分支，本基线的 `temporal.rs` 仍回退到 WGSL。FSR 1：MIT（[GPUOpen-Effects/FidelityFX-FSR `license.txt`](https://github.com/GPUOpen-Effects/FidelityFX-FSR)）。FSR 2.2：MIT（[GPUOpen-Effects/FidelityFX-FSR2 `LICENSE.txt`](https://github.com/GPUOpen-Effects/FidelityFX-FSR2/blob/master/LICENSE.txt)）。**当前的 AMD FSR SDK（FidelityFX-SDK，“Redstone”）**：[`Kits/FidelityFX/docs/license.md`](https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/blob/main/Kits/FidelityFX/docs/license.md) 只允许以二进制形式再分发，并禁止反向工程，**不可接受**。Bevy TAA：MIT/Apache-2.0 | **保留自研加 MetalFX，对照 Bevy TAA**；非 Mac 平台需要时再把 FSR 2.2 的 HLSL 移植成 WGSL（推迟） | P-6 |
| 32 | 地形 LOD | fstrugar/CDLOD：MIT（[`LICENSE`](https://github.com/fstrugar/CDLOD)）。bevy_terrain：MIT/Apache-2.0 | **保留自研，对照 CDLOD**：几何形变的过渡（推迟） | P-1 |
| 33 | 网格缓存与 overdraw 优化 | 同 #14 的 meshoptimizer | **依赖**（推迟，随 #14 一起接入） | A-LIB |
| 34 | 动画 SoA 布局 | ozz-animation：MIT | **参考**（推迟） | P-10 |

### 8.6 许可问题清单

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

### 8.7 按“画面收益 / 工作量”排的前五项

1. **#5 Bevy 软阴影滤波（PCSS + Castaño/Jimenez）**：S–M。纯函数移植，阳光阴影的半影立刻改善。
2. **#6 Bend 屏幕空间接触阴影**：M。预通道深度已有，补上角色、道具、石缝的落地感。
3. **#10 Bevy 大气 LUT 与空气透视**：M。天空和远景环同时受益，参数本身就是数据。
4. **#1 物理光照单位与曝光（Filament）**：M。能修正场景之间亮度不一致；前提是重做基线。
5. **#14 meshopt 替换顶点聚类 LOD**：S。工具侧已经验证过，远景轮廓和 UV 接缝明显变好。

粒子（#13）画面收益也高，但工作量 L，按比值排在第六，应作为单独的新 lane 尽早启动。
