# 追加需求：广阔世界、天气、生物、通行规则、人物（2026-11-24）

来源：用户 2026-11-24 的追加要求，配三张参考图（同目录 `reference/`）：

- `ref-wide-village.png`：航拍大地区。村落只占画面一小块，外面是连绵森林、田地、土路，远处是有体量的雪山和空气透视；右下是同一地区的雪景。
- `ref-tower-pasture.png`：平视牧场。前景草和野花、羊群、残塔和半木屋、天上鸟群、体积感的云、远山。
- `ref-characters.png`：人物。皮肤细节、金属盔甲、毛领、布料斗篷。

用户原话要点：不要像之前那样"一个盘子"，要像很广阔的地区，远景要做好；环境要有雾、雪、风，风能吹动草，也能吹动人的头发和衣服；人物建模和贴图；障碍与通行（哪里能走、哪里不能走，涉水和爬山有技能要求）；水有深度、有水中生物；天上有鸟，地上有各种动物。

## 首要原则：研发的是引擎，场景只是考题

用户随后澄清："主要还是研发这个引擎，这些要求是为了考验这个引擎是否可以通过 agent 直接构建出一个绝美的场景和图画。"

所以每一批的交付物首先是**通用的引擎能力和 agent 框架**，这个村落只是验收用例：

- 每项能力都做成 agent 可以用数据或工具调用驱动的通用功能（地形生成、散布、天气、风场、通行图、生物群、人物管线），不为这一个场景写死逻辑或手调参数。
- 验收方式：agent 只拿到一句设计师指令加参考图，通过引擎的工具面（`agf mcp` 等）从零搭出场景，不改引擎源码。能做到才算这项能力完成。
- 每批结束时用一个**不同题材**的小场景复验一次（例如沙漠绿洲、雪山寺院、海边渔村），证明能力不是只对村落有效。
- 记录 agent 在搭建过程中被引擎卡住或被迫绕路的地方，这些就是下一步的引擎缺口。
- 文档（docs/05、docs/12）要写清楚 agent 的标准工作流和每个工具的用法，让一个没有上下文的新 agent 也能照着做出同等质量。

## 分批

第一批（进行中）是 `quality-gap-2026-11-24.md` 的阶段 0。下面接着排。每批单独一个 PR，每批都走参考图评分闭环和性能门槛（2560×1440 下 60 帧）。

### 第二批：广阔世界和远景

- 世界从 160 m 的"盘子"扩到公里级（目标至少 4 km × 4 km 可达，视距到 20 km 以上的远景）。
- 地形：高度场加水力侵蚀（离线生成，哈希锁定），分块 LOD（CDLOD 或 clipmap），边界不能看见"世界尽头"。
- 远山是真实几何（低精度远景地形环），不再是天空 shader 里的画。
- 森林成片：实例化加 LOD 加远处 impostor 或公告板，数量级到几万棵以上；田地、土路、篱笆按规则散布。
- 村落只占地图一小部分，布局沿道路生长，不是摆在正中间。
- 物理天空和空气透视（远处偏蓝、对比度降低），云有体积感。
- 分块剔除和流式加载，保证性能。

### 第三批：天气和风

- 一个全局风场（方向、强度、阵风噪声），所有受风对象从同一处取值：草、树叶、旗帜、水面波纹、雨雪粒子、人物头发和布料。
- 雾：高度雾加体积雾（光柱），晨雾和山谷雾可调。
- 雪：降雪粒子；积雪按朝上法线和高度混合进地表、屋顶、树冠；冬季预设（参考图右下）。
- 天气预设可切换（晴、雾、雪、大风），切换有过渡。

### 第四批：通行规则和水

- 引擎产出"通行图"：每个位置的类别（可走、涉水、游泳、攀爬、不可通行）和代价，由地形坡度、水深、障碍物（建筑、树、岩石、篱笆）计算。
- 点击行走的寻路遵守通行图；不可达要给出原因。
- 技能要求是规则，按 AGENTS.md 归后端所有：引擎只上报"这段路需要游泳（水深多少）或攀爬（坡度/高度多少）"，是否允许、要什么检定由后端决定。接口要设计成系统无关（不写死 D&D）。
- 水有真实深度：水深图、按深度的颜色吸收和能见度、岸边泡沫、折射、反射；角色涉水和游泳的表现不同。
- 调试视图：通行类别和水深可叠加显示（给 agent 自检用）。

### 第五批：生物

- 天上：鸟群（boids），有盘旋、栖息、受惊起飞。
- 地上：家畜和野生动物（羊、牛、马、鹿、兔、狗等），骨骼动画，游荡、吃草、避让，受通行图约束。
- 水中：鱼群和其他水生生物，受水深约束，从水面上可见（折射后）。
- 生物是数据驱动的（种类、数量、栖息地规则），不写死在引擎里。

### 第六批：人物

- 蒙皮人物模型和完整 PBR 贴图（皮肤、金属、皮革、布料、毛皮）。
- 皮肤次表面散射近似、眼睛、头发卡片。
- 头发和衣服（斗篷、裙摆）受第三批的风场驱动（骨骼链弹簧或简化布料）。
- 资产来源走导入或生成（CC0 库、文生 3D、图像生成贴图），不在 Rust 里手敲。
- 现实预期：先做到中近景可信；参考图里的脸部特写是 MetaHuman 级别，属于长期目标。

## 贯穿所有批次

- 内容是数据，不编译进引擎 crate。
- 每批更新美术简报、资产清单（每件资产标明来源和许可）、评分记录和帧时间。
- 不破坏地牢场景、UI 展示和协议。

---

## 进度与工单（由实施会话维护）

### 第一批 / Phase 0 — 已完成（PR #1，草稿）

- [x] mip + 各向异性、扫描材质库、地形 triplanar、骨架树 + 叶卡、级联阴影、美术参数、场景质量门槛。证据：`docs/research/renders/00-baseline` … `03-phase0-third`，评分 16→31/60。
- 仍写死在村落代码（`crates/agf-client/src/{outdoor_world,scene_gate,scanned_materials,village_trees}.rs`）：机位表、扫描调色表、树种参数、散布数量、城堡视线走廊、光照预设。第二批的 B1/B4 会把它们迁成数据。

### 第二批设计（A 档，实施前冻结）

**目标形态**：agent 只写一个世界描述文件 + 调工具，就能得到公里级地区；引擎 crate 不含任何具体地区内容。

1. **世界描述 `*.world.json`（`agf-world/0.1`）**：`terrain`（范围 m、分辨率、种子、噪声层、侵蚀迭代、海平面/水体）、`layers`（地表层 → 扫描库 role + 混合规则：高度/坡度/噪声/遮罩）、`scatter`（规则列表：资产或生成器 + 密度 + 约束 坡度/高度/离路距离/离水距离/遮罩 + 尺寸抖动 + LOD 距离）、`roads`（折线 + 宽度，压平地形并写路面层）、`settlements`（沿路生长的布局规则 + 建筑资产清单）、`sky`/`atmosphere`/`lighting` 预设、`cameras`（门槛机位）。村落迁为 `examples/worlds/rivervale.world.json`。Schema 放 `schemas/`，由 agf-assets 校验。
2. **地形生成（CPU，离线，哈希锁定缓存）**：fbm + ridged 噪声 → 液滴式水力侵蚀 → 高度图（如 4 km / 2049² ≈ 2 m 网格）+ 远景环（24 km / 1025²）。输出 R32F 高度 + 法线/层权重图，按参数哈希缓存在 `target/world-cache/`，可选导出为锁定数据资产。
3. **分块地形渲染（CDLOD）**：一个 33×33 网格块实例化；四叉树按距离选 LOD，顶点着色器采样高度纹理并在 LOD 边界做形变（无裂缝）；视锥剔除到块。远景环用同一路径、更低分辨率，替代天空里画的山（天空 shader 的山脉层在有远景地形时关闭）。
4. **散布系统**：CPU 按规则生成实例（确定性、分块），GPU 实例化；每种资产 2 级网格 LOD + 远处公告板 impostor（离线从网格渲染 8 方向图集）；按块剔除。目标几万棵树。
5. **大气**：先做解析单次散射天空（Rayleigh + Mie，太阳角驱动）+ 与之一致的空气透视（远处偏蓝、对比降低），雾与天空同一模型；体积云放第三批（与天气一起）。
6. **工具面**：`agf mcp` 新增/扩展 `rge_world_build`（读 world.json → 生成/缓存 → 返回统计与诊断）、`rge_world_inspect`（高度/坡度/层权重/散布密度采样与调试视图），`rge_screenshot` 支持任意 eye/target 机位；`agf scene-gate` 改为读 world.json 的 `cameras`。

### 第二批工单

| 编号 | 档 | 内容 | 验收 |
|---|---|---|---|
| B2-1 | B | `agf-world/0.1` schema + 加载/校验（agf-assets） | 合法/非法样例单测；村落以外再写一个样例 |
| B2-2 | B | 地形生成：噪声 + 液滴侵蚀 + 缓存（agf-assets，纯 CPU） | 确定性哈希单测；4 km 高度图生成 < 30 s（release） |
| B2-3 | A→B | CDLOD 分块地形渲染 + 远景环（agf-render） | 4 km 可视、20 km 远景、无裂缝；2560×1440 帧时 |
| B2-4 | B | 散布规则 + 实例化 + impostor（agf-assets/agf-render） | ≥ 2 万棵树；远处 impostor；帧时 |
| B2-5 | A | 解析天空 + 空气透视（lighting/outdoor shader） | 远景偏蓝、对比降低；与参考图 ref-wide-village 并排评分 |
| B2-6 | B | 道路压平 + 沿路聚落布局规则 | 村落沿路，不在地图中央 |
| B2-7 | B | MCP 工具 `rge_world_build` / `rge_world_inspect`，scene-gate 读 world 机位 | agent 只用工具搭出场景 |
| B2-8 | C | 村落迁为 `examples/worlds/rivervale.world.json`，文档 05/12 工作流 | 旧机位渲染可复现 |
| B2-9 | B | 异题材复验（如雪山寺院），记录被引擎卡住的地方 | `docs/research/renders/b2-*` + 缺口清单 |

### 写实批次状态与交接（2026-11-24 晚）

- 完成：B2-1、B2-2、B2-3（提交 71da944、64ea5dd）；ADR-018；写实核心 1–4 项（1d9e298、0cf1340、eea2b89）。第 4 轮英雄镜头 24/24/25 / 60，证据 `docs/research/renders/04-realism-core/`（`vs-reference.jpg`、`critique.md`）。
- GitHub Actions 已按所有者要求删除；验证用 `tools/verify_local.sh`（PR #1 分支 3bb3a26；本分支合并 PR #1 分支后即可用）。
- 下一步工单（按顺序）：
  1. R-1（C）：`scene_gate.rs` 机位改为从数据读取，并按三张参考面板重新取景（巷子暗调近景、湖上航拍城堡、湖边平视）。
  2. R-2（B）：§8.3b 第 5 项 SSR + 平面回退 + 折射（水面）。
  3. ~~R-3（B）：村落改由 `examples/worlds/rivervale.world.json` 驱动，接 B2-2 地形与 B2-3 远景环（真山），空气透视。~~ 已完成，见下“R-3 交接”。
  4. R-4（A 设计 → B 实现）：道具/杂物散布（密度图 + 规则）与建筑生成器不规则度（下垂、出挑、木梁差异、苔藓/茅草厚度）、贴花。
  5. R-5（B）：自动曝光、每镜头 LUT、TAA。
- 已知问题：程序化地形远处摩尔纹（噪声未按导数滤波）；IBL 开启后阴影区偏暗需回调曝光；帧时测量一直被其他 GPU 任务干扰，60 fps 未验证。

### R-3 交接（2026-11-24，已完成）

- **能力**：`agf-world/0.1` 增加可选字段：`terrain.far_ring.{blend_m, stitch_m, mountains, mountain_rise_m}`、`atmosphere.aerial_perspective`、`patches[]`（`builtin:<name>` 作者补丁）。agf-assets `terrain_gen::{generate_far_ring, stitch_near_to_ring, seam_error}`；agf-render `Atmosphere.aerial`（空气透视，默认关）、`TerrainSurfaceRule.snow`、`TerrainHeightfield.mesh_hole`、分块地形岩石视距宏平铺；agf-client `world_builder.rs`；`agf scene-gate --world PATH`。说明见 08 §8.3a、12 §6.3。
- **数据**：`examples/worlds/rivervale.world.json`（2 km 近场 + 32 km 远景环真山、积雪、远处水体、空气透视、旧 8 机位）；`snow-monastery.world.json` 加空气透视与远景山，并调了噪声与机位（见下）。
- **证据**：`docs/research/renders/07-mountains/`（`vs-reference.jpg`、`critique.md`，评分 24/31/27）与 `07-mountains/monastery/`。
- **仍写死在客户端的内容**（`builtin:rivervale-village` → `outdoor_world.rs`）：村落高度函数 `height_at` / `river_channel` / `road_weight` 与 160 m 网格地形的生物群系权重；全部摆放（城堡、3 栋都铎屋、3 栋茅屋、2 座风车及动画、石桥、码头、小船及摆动、水井、2 辆推车、火盆 + 火焰特效、19 棵手摆树、约 380 棵散布树、120 块石头、骑士）、城堡视线走廊与建筑占地；5.5 万株草的散布规则；灯笼点光源；村落水面网格与睡莲遮罩；三套光照预设表 `lighting_preset`（世界文件只能按名字/小时选其一）；扫描材质映射 `scanned_materials.rs`、树种 `village_trees.rs`；空气透视内散射色从天空预设推导的常数（`world_builder.rs`）。摆放迁成数据要等 B2-4 散布、B2-6 道路/聚落与资产目录。
- **异题材复验（雪山寺院）中引擎卡住或被迫绕行的地方**：
  1. 没有散布系统（B2-4）：`pines`、`boulders` 两条规则未生成；`generator: tree` 的 `species: pine` 没有对应树种（只有橡树/桦树）。
  2. 没有道路与聚落（B2-6），也没有资产目录：`pilgrim-path`、寺院 9 栋建筑（`monastery-hall` 等）、`rock-boulder-01` 都无法解析，画面里没有寺院。
  3. 表面规则只有草/沙/岩/雪四个槽：`terrain:gravel`（scree）被忽略，层规则里的噪声破碎不生效；雪是纯色反照率，没有雪的扫描材质。
  4. 天空只有 day/golden/dawn 三套预设：`alpine-clear` 按名字映射到 day；机位 `time_of_day` 小时被分桶，太阳位置不随小时连续变化；黄昏预设的天空与远山偏紫灰。
  5. 没有地形检查工具（`rge_world_inspect`）：原机位全部对着近处山坡，只能用 Python 读 `target/world-cache/*.hf` 算高度与视线后重放机位。机位 `target` 只能写绝对高度，不能写“地面 + h”。
  6. 噪声层不感知坡度：原始数据（ridged 520 m @ 1.1/km）中位坡度 62°，满屏岩壁、雪规则无处可落；侵蚀不改变这一点。只能降频率与振幅（中位坡度 34°）。
  7. 公里尺度的岩石材质：扫描贴图在 100 m–1 km 的山面上仍呈横向条带（本轮加的视距宏平铺只减轻），需要随机/六边形平铺或宏观反照率。
  8. 远景环与近场网格不对齐（24 km / 4 km）时接缝只能近似（实测 1 mm，给诊断）；淡入天空的范围 `TerrainLod.far_fade` 不在 schema 里；远景环水面是粗网格。
  9. 陡坡上的草斑来自粗法线的坡度判断，远处饱和的亮绿色块没有随距离降饱和。
  10. 只支持一个补丁，且只能是编译进客户端的 `builtin:`。

### R-4 设计（A 档，冻结）：道具散布、建筑不规则度、贴花

**原则**：全部是数据驱动的通用能力，村落只是一个数据实例。

1. **道具库**：`assets/props/manifest.json`，结构与 PBR 库一致（来源 URL、许可、SHA-256），条目可以是导入的 GLB（CC0 库，如 Poly Haven 模型）或生成器配方（`mesh_gen` / `village_gen` 的 recipe JSON），每件写明 `footprint_m`、`up_axis`、`tags`（如 `cart`、`pot`、`bench`、`crate`、`hay`、`plank`、`cloth`）。
2. **散布规则**（`scatter` 段，沿用 `agf-world/0.1` 的规则形状，补字段）：`anchor`（`terrain` | `building_wall` | `building_door` | `road_edge` | `under_eave`）、`tags` 选件、`density_per_100m2`、`density_map`（可选灰度图，世界坐标映射）、`cluster`（簇大小、半径、簇内抖动）、`align`（贴墙朝外 / 随机偏航 / 沿路切线）、`min_spacing_m`、`ground_snap` + `tilt_to_slope`。CPU 确定性生成（种子 + 规则哈希），输出实例表交给现有实例化绘制。建筑需导出锚点（门、墙面段、屋檐线）——由生成器 socket 提供。
3. **建筑不规则度**（生成器参数，不是村落代码）：`sag`（屋脊/梁中段下垂量）、`lean`（墙体整体倾斜）、`jitter_m`（木梁位置与截面随机）、`overhang_m`（上层出挑）、`thatch_thickness_m` + `thatch_edge_noise`、`moss`（朝上表面苔藓混合强度）、`bevel_m`。在 `village_gen` 的 recipe 层实现，作为 MeshRecipe 的可选字段。
4. **贴花/污渍**：投影贴花（盒体投影到预通道深度，前向主通道里按世界位置采样贴花图集），规则：墙脚潮湿带、门口磨损、屋檐下滴水痕；图集来自 CC0 扫描（ambientCG decals）。
5. **验收**：同一套规则在雪山寺院示例里也能工作（换道具标签与密度），不改代码。

### R-4a 交接（2026-11-24，已完成；R-4b 建筑风格同轮接入数据）

- **能力**：道具库 `assets/props/manifest.json`（哈希锁定，配方或 CC0 GLB）；散布规则字段 `tags`、`anchor`、`density_per_100m2`、`density_map`、`cluster`、`align`、`yaw_jitter_deg`、`min_spacing_m`、`ground_snap`、`tilt_to_slope`、`seed`、`region_m`、`offset_m`、`band_m`、`step_m`、`mount_height_m`、`door_gap_m`、`max_instances`；`buildings[].style`；`water`。线状锚点按“长度 × (1 m + band_m)”计面积；簇中心先过密度图再展开。房屋锚点由补丁导出（地面矩形 + 门朝向），散布模块不含村落代码。
- **证据**：`docs/research/renders/08-props/`（27/32/29）、`08-props/monastery/`。
- **R-3 缺口清单更新**：第 1 项（散布、`species: pine`）已解决；`rock-boulder-01` 已能从道具库解析；第 2 项中寺院建筑、道路地形、聚落仍缺。
- **仍缺**：贴花（第 4 项）；布料褶皱/悬垂；散布 impostor；道具没有按坡度或地面材质选件（只按锚点和标签）；`under_eave` 不检查窗户/门楣遮挡；村落里手摆的推车、水井、树仍写在 `outdoor_world.rs`。

### R-5 重排：时间重建 / 超分阶段（所有者 2026-11-24 19:09 提出，接口统一、后端可插拔）

- **R-5a（先做，WGSL 参考路径）**：共享输入（Halton 投影抖动、预通道扩展出运动向量、深度、曝光、反应/透明遮罩）；渲染比例（50/59/67/77/100%）与输出分辨率分离，按比例设 mip 偏置；后处理拆成超分前（光照、雾）和超分后（bloom、色调映射、原生分辨率 UI）；WGSL TAA（100%）与 TAAU（<100%）：YCoCg 邻域裁剪、深度/速度去遮挡、防闪烁、RCAS 式锐化；自动曝光与每镜头 LUT。所有像素测试、scene-gate 评分与基线走这条路径。
- **R-5b（第二）**：MetalFX Temporal（以及作为廉价选项的 Spatial），经 wgpu 的原生 Metal 互操作接入；本机可验收，与 WGSL 路径同样对比。
- **R-5c（推迟）**：NVIDIA 上的 DLSS，经原生 Vulkan/DX12 互操作，feature 开关、默认关闭；SDK 为专有，不提交二进制，只写获取方式；没有 NVIDIA 测试机前标记 not_run，不声称可用。
- **选择与记录**：后端由数据/配置选择，不可用时自动回退 WGSL；所选后端和渲染比例写进截图元数据与帧时报告（render_profile 与 execution_path 分开记录）。
- **待 ADR 决定**：MSAA 与时间重建的关系——只在 WGSL 100% 路径保留 MSAA，或在启用时间后端时关闭 MSAA、植被改用哈希/抖动 alpha 由时间累积消除；两种都实测。
- **验收**：67% 渲染比例下英雄镜头接近原生（给出感知指标和植被、屋檐、水面的并排裁剪）；风动草和风车叶在短序列里无明显拖影；2560×1440 输出帧时明显下降；MetalFX 与 WGSL 路径同法对比。
- **顺序**：R-2、R-3、R-4 之后做 R-5a，然后 R-5b；R-5c 等 NVIDIA 硬件。

### R-6 交接（2026-11-24）：真实扫描资产成为默认路径

- **资产**：`tools/fetch_model_assets.py`（只读 Poly Haven API 元数据先算总量、超预算拒绝下载；逐文件 MD5 校验；新建临时目录暂存；只拷出 API 列出的文件，`.gltf` 里引用的每个 URI 必须在列表内；不执行任何下载内容）。25 个 CC0 模型（glTF + 1k 贴图）存于 `assets/models/<id>/`，`assets/models/manifest.json`（`rge-model-library/0.1`）记录来源 URL、许可、作者、尺寸、面数、标签与每个文件的 SHA-256。草叶/草穗图集 Foliage006、Foliage002（ambientCG）进 PBR 库（`card:grass`、`card:weeds`）。本票互联网下载合计约 77.6 MB（模型 71.6 + 透明度遮罩 0.5 + 图集 5.5，另有约 1 MB 元数据）。
- **道具库**：`assets/props/manifest.json` 新增 `{"model": id, "node": piece}` 来源（哈希由模型库逐文件锁定，`footprint_m` 可省略、取导入包围盒的 80%）。按标签选件时扫描件优先：某标签只要有可加载的扫描件，同标签的配方件就不再参与；扫描件不覆盖的标签（草捆、柴垛、木板、麻袋、推车、晾布、栅栏、水井）仍用配方，配方保留为后备与草模。
- **导入器缺口（均在 agf-assets 通用修复）**：
  1. 外部 URI：`model::load` 早已通过读取回调支持 `.bin`/贴图，但客户端回调一律拒绝；现由 `ModelLibrary::load` 按清单解析每个 URI 并校验 SHA-256（未列出或越界路径拒绝）。
  2. 多网格/多节点：扫描“套装”把多件放在同一文件的多个根节点（`shrub_02` 4 丛、`rock_moss_set_02` 7 块、`wooden_barrels_01` 19 件）。新增 `LoadOptions.root_node`（只导入该子树，保留旋转缩放、去掉世界平移）与 `root_mesh_nodes`。
  3. 缺切线：旧实现为每个三角形展开顶点（顶点数 ×3），遇到 UV 退化三角形直接报错 `normal map has degenerate UV triangle`（扫描网格常见）。改为按索引逐顶点累积切线，退化三角形不贡献，手性由累积副切线决定，索引保留。
  4. 透明度：Poly Haven glTF 的基色是 JPG，镂空植物丢失 alpha；抓取工具额外取 `Alpha` 图（PNG），导入时合入基色 alpha（`alpha_mask`）。
  5. 尺度/朝向：glTF 规范为 Y 向上、米制，Poly Haven 遵守，不做轴向/单位换算；导入后平移包围盒使模型 XZ 居中、底面 y = 0（`ground_mesh`）。测试比对酒桶高度与源站公布尺寸。
  6. 植被着色：镂空双面材质标为 foliage（风动、透射、冠层遮蔽）；前景着色器从 `uv1.x` 读遮蔽，扫描件没有第二套 UV（全黑），导入时写入自下而上 0.55→1 的遮蔽斜坡。
  7. LOD：`lod.rs` 顶点聚类（网格 + 法线六向分桶，保留簇内最接近均值的原顶点，包围盒不变），三级约 1、1/4、1/16 面数；不是二次误差简化，最粗级会有 UV 接缝拖拽。
  8. 未处理：`KHR_texture_transform`（本批资产都没用到，未实现）；`KHR_materials_specular`（`ceramic_pot` 使用但非必需，忽略）；Poly Haven 把 ARM 图作为 metallicRoughness 引用、没有 `occlusionTexture`，R 通道 AO 因此不被使用（不靠文件名猜测）；贴图上限仍是 8192²。
- **植被**：可用的 CC0 树模型都超预算（`fir_tree_01` 487 MB、`pine_tree_01` 958 MB、`tree_small_02` 101 MB、`fir_sapling` 25 MB），树仍用生成器：近景 LOD 叶片卡由 320 张改为 820 张、边长 0.6 倍，2/3 的卡以叶柄边贴在枝条点上、上方向沿枝条（外偏、略朝天），扫描叶图集的法线随叶片旋转合成进卡片法线贴图（`leaf_card_maps`）；透明度来自图集 opacity。图集没有透射图（LeafSet016/027 无 translucency），透射仍是着色器近似。草：`grass_cards.rs` 用扫描草叶/草穗图集合成草丛卡（颜色、透明度、法线随叶旋转），三片交叉竖卡；世界文件 `generator: grass`（`meadow`/`reed`）散布；有草卡规则时补丁里的 GPU 平面芦苇带去掉、草地叶片减到 1.4 万作底层（barley 保留）。
- **城堡崖**：`patches[].relief`（椭圆抬升 + `above_m` 只抬原本高出水面的部分，崖面变陡、河岸不动），补丁内全部摆放随之移动；`castle-cliff-faces`、`castle-face-rocks`、`castle-cliff-rubble` 三条规则把扫描崖面/巨石/苔石按坡度贴到城堡四周（`tilt_to_slope`，新字段 `overlap_obstacles` 允许与补丁里的树和石头相交）。散布统计新增按原因的拒绝计数（`rejected`）。
- **建筑**：墙脚扫描碎石（`wall-base-stones`）、扫描木桶/木箱/陶罐/水桶/长凳/梯子/杂草沿墙与门口；补丁手摆的 120 块岸石改用扫描巨石与苔石（中级 LOD）。晾布改为 `mesh_gen` 新形状 `cloth`：两钉点间悬链线下垂、向下加深的竖褶、确定性皱纹噪声、下摆外翻，双面。
- **需要贴花的位置（渲染 crate 本轮不动，只记录）**：墙脚潮湿带与泥溅；门槛/台阶磨损；屋檐下滴水痕；木梁与灰泥交界的污渍；推车与长凳下地面的泥/草屑；城堡墙面苔藓与水痕；码头木板的水线。
- **需要渲染侧处理（交给负责人）**：镂空卡片的 mip 覆盖率保持（`mips.rs` 按 alpha 覆盖率缩放各级 alpha，或改用 alpha-to-coverage 加覆盖率保持），否则草卡和叶卡在远处变稀、变薄；扫描件 ARM 中的 AO 若要使用需要材质约定。
- **CC0 库补不了的类别**：中世纪木构/半木结构房屋整栋、茅草屋整栋、城堡/城墙整体（Poly Haven `modular_fort_01` 是殖民时期堡垒，10.6 MB，未取）、木推车/手推车（只有工业金属推车）、草捆/干草堆、麻布袋（只有青色化肥袋）、石台阶、风车、码头木栈（`modular_wooden_pier` 未评估）、成树（体积超预算）。这些要靠文本生成 3D / 图生 3D 服务（整栋房屋、推车、草捆、麻袋、台阶这类有明确参考图的硬表面道具）或图像生成服务出参考与贴图；本票未注册、未调用任何付费或外部生成服务。

### P-2 交接（2026-11-24）：表面风化与投影贴花

- **能力**（通用、数据驱动，见 08 §8.3e、12 §6.3）：世界文件新增 `weathering`（污垢：物体底部以上高度 + 预通道曲率凹陷 + 遮蔽；朝上面苔藓；湿度与平地积水）与 `decals`（图集文件、按散布锚点的规则、显式条目）；`buildings[].style.plaster_tint_jitter` / `plaster_wall_variation`。渲染侧：预通道深度驱动的 16×16 瓦片贴花列表（计算通道，确定性，上限 31/瓦片）+ 主通道按世界坐标采样图集；模型、原始盒体、地形三条材质路径共用 `surface_shade`。CPU 侧确定性摆放（规则 id 哈希 + 规则种子 + 世界种子），`Scatterer::anchor_spans` / `door_spans` 把散布锚点公开给叠加类系统。
- **资产**：4 套 ambientCG Leaking 贴花进 PBR 库（`decal:*`，哈希锁定，11.3 MB）；图集 `assets/decals/atlas.json`（8 层：扫描贴花 4、扫描砂砾 + 程序化斑块 2、纯色程序化 2）。
- **雪山寺院复验**：同一份 `weathering` + `decals` 块原样放进 `snow-monastery.world.json`，不改代码即生效（路边泥、岩石/松树上的苔藓与污垢）；寺院没有建筑（无聚落系统），墙/门/屋檐规则放置 0 个——这是既有缺口，不是贴花缺口。
- **引擎缺口（本票发现）**：
  1. 墙锚点矩形取的是 0.7–1.8 m 平面图带的外包络，与真实墙面可差 1 m 以上；墙贴花盒体只能加深（3.6 m）并内移（`offset_m: -0.8`），会顺带投到墙前 1 m 内的道具。需要生成器导出真实墙面（socket 或墙段多边形）。
  2. `under_eave` 只有一个固定 `mount_height_m`，不知道每栋楼的檐口高度（村落里 3–5.5 m 不等），滴水痕只能取折中高度；需要生成器导出檐口线。
  3. 污垢高度项以实例包围盒底为基准；整片合并的大网格（城堡崖、补丁地形上的大件）底部很低，高度项失效。通用解法：给表面通道一张近场地面高度图，按“离地高度”算。
  4. Leaking 系列贴图以弱 alpha 为主、颜色很暗，直接 alpha 混合几乎看不见；只能 `multiply` + 大 `tint`。图集条目应能声明“建议混合方式与色调”，免得每个世界文件重调。
  5. 没有视差遮蔽：PBR 库不含任何高度/位移贴图（Poly Haven 只取了 albedo/nor_gl/arm）。要做 POM 需先扩 `fetch_pbr_assets.py` 取 `disp`/`Displacement`（1k JPG 每套约 0.3–1 MB），本票按要求跳过。
  6. 瓦片上限 31：前景墙 + 远山同处一个瓦片时深度切片很长，可能占满列表并按数据顺序截断；需要时改为双深度区间（近/远两半）或簇。
  7. 积水只按坡度 + 噪声，不知道地面材质层（草地上也会出水坑）；需要表面规则能按地形层限制（如只在 `terrain:road`）。
  8. 苔藓与污垢是全局规则 + 接收者位，没有按材质的开关（只有金属度 > 0.5 的材质自动排除）；需要材质级 `weathering` 系数。

### 资产来源决定（所有者 2026-11-24 23:49Z）与 P-7 / P-8

- **决定**：“先不引入，继续现有做法”。不接外部生成服务、付费接口、购买的资产包，也不在 NVIDIA 机器上部署生成模型；仓库只收 CC0。允许本地、可脚本化、许可干净的离线格式转换和 LOD 工具，需在 docs/07 记录，新依赖从简。
- **影响**：轮廓/几何（目前 4–6 分）只能靠引擎自己的生成器和已有的 CC0 扫描来提升。之后评分仍按参考图如实打分，并在评语中注明这一约束。
- **P-8 树木（B 档，已开工，工作树 `p8-trees`）**：用生长规则生成骨架（空间殖民或带向性的 L 系统，管道模型半径），树种预设写成数据；更多更小的叶卡，季节/色相由数据着色；树皮纹理密度恒定；LOD 链加八面体 impostor（加载时烘焙、按哈希缓存）；预留风的层级权重。
- **P-7 模块化建筑套件（A 档设计，冻结；P-2 合入后由 B 档实施，因为两者都改 `building_style`）**：
  1. **套件数据** `assets/kits/<kit>.kit.json`（`rge-kit/0.1`）：套件件 = 程序化截面/轮廓（不是导入网格），引用 PBR 库材质。件类型：`beam`（截面尺寸、倒角、端面年轮用端面 UV）、`infill_panel`（厚度、边缘破损噪声、凹入梁面的深度）、`plinth_course`（逐块石头：尺寸分布、灰缝宽深、每块独立 UV 偏移与旋转，取自扫描石材）、`thatch`（分层厚度、檐口参差、屋脊卷、屋脊压条）、`roof_tiles`、`opening`（门窗：墙体真实开洞，侧壁/窗台/门楣有进深，木板门/百叶件）、`jetty`（上层出挑和托梁）、`brace`、`chimney`、`ashlar_course`/`crenellation`/`buttress`（城堡）、`plank`/`wheel`/`straw_bundle`（推车、栅栏、草垛）。
  2. **装配**：`village_gen`/建筑生成器读取 `buildings[].kit` + 现有 `style`（sag、lean、jitter、overhang、bevel、moss、seed），按墙面网格布梁（框架规则：立柱间距、横梁层、斜撑模式由数据给出），在梁格之间填板，基座按层砌石，屋顶按屋型铺茅草或瓦。每个实例由种子决定变化。不写村落常量。
  3. **表面深度**：墙、石材和茅草使用扫描高度图。近处用 P-2 的视差遮蔽，hero 距离内对基座石块和茅草檐口做真实几何位移（细分到上限），远处退回 LOD。
  4. **城堡**：同一机制的 `castle` 套件（方石层、垛口、扶壁、塔楼圆柱分段、风化），由世界文件中的城堡 footprint 和塔位驱动。
  5. **主题替换**：寺院示例使用另一个套件文件（石墙、木檐、瓦顶），不改代码。
  6. **LOD**：套件件按距离合并为整栋代理网格（在 `lod.rs` 上做），远处用 impostor（复用 P-8 的烘焙）。
  7. **验收**：三个英雄镜头里的房屋与城堡对照参考图并排比较；墙面有梁的厚度、门窗有进深、檐口参差；在寺院示例上换套件验证；原生帧时不回退（用合并后的 LOD 抵消）；CPU 测试覆盖确定性装配、开洞不穿模、套件 schema。
### P-8 交接（2026-11-24）：生长规则树、impostor 与树种数据

- **能力**：`agf-assets::tree_growth`（空间殖民 / 轮生 L 系统骨架，向地性、向光性、顶端优势、管道模型半径，按数据的树冠包络；簇卡/针叶枝卡；调色板 part + 每簇色码；根部外扩、分叉过渡、按周长的树皮 UV；LOD 0/1/2 树冠代理；`uv1.y` 风动层级权重）；`agf-assets::impostor`（CPU 确定性烘焙的上半球八面体 impostor：反照率、物体空间法线 + 深度，按内容哈希缓存）；`agf-render` `impostor.wgsl` 独立管线（三帧混合、平面重投影、深度修正着色点、阴影/预通道）与植被互补抖动交叉淡入；世界文件 `trees`、`patches[].trees`、散布 `generator: tree` 树种；`agf tree-sheet`、`agf scene-gate --tree-ablation`。说明见 08 §8.3g。
- **数据**：rivervale 打开 summer/autumn/birch/conifer 四个树位（东岸秋树中混入松树）；雪山寺院松树改为生长树 + impostor。
- **证据**：`docs/research/renders/p8-trees/`（前后英雄镜头与并排图、`tree-sheet.jpg` 联系表、`p8-cost.json` 成本表、寺院截图）。
- **剩余缺口**：
  1. 性能：GPU 全程被其他客户端占满（ioreg 利用率 97–100 %），在这种条件下树的边际在三个英雄镜头上仍比改前多约 3–5 ms（见 08 §8.3g 成本表），“英雄镜头不变慢”**未达成**。主要来自中远景的树冠代理（镂空双层壳的过度绘制）、impostor 的片元着色（6 次取样 + 完整 PBR）和四个阴影级联里的全部树 LOD。下一步：阴影级联用更粗的 LOD（需要渲染器支持每形状的阴影网格）、代理壳改成不透明内核 + 镂空外壳、impostor 片元降级（远处单帧、去掉透射）、在 GPU 空闲时重测。
  2. 风动：只存了层级权重，没有动画；现有植被风仍按高度弯曲，会让新树整体摆动而不是分级摆动。
  3. impostor 只投射公告牌阴影（穿过球心朝向太阳），树下阴影形状近似；没有深度写入（`frag_depth`），与地形相交处按平面裁切。
  4. 树冠代理是镂空椭球壳，近看呈“泡泡”，只适合 45–70 m；树种参数没有按真实测量标定（叶簇大小、分枝角为目测）。
  5. 叶卡由扫描叶图集合成（每变体一张），没有真实的枝叶扫描卡；背光透射仍是着色器近似（图集无透射图）。
  6. 首次构建 rivervale 需要约 10–15 s 生成与烘焙（之后 impostor 命中缓存，网格仍每进程生成约 5 s）；`ui_host` 的旧村落路径仍用旧骨架树。
  7. 柳树预设只在联系表里验证，没有放进任何世界。

### P-7 交接（2026-11-25）：模块化建筑套件

- **能力**：建筑由套件数据装配，不再用手写预设。
  - 数据格式：`assets/kits/<kit>.kit.json`，schema `rge-kit/0.1`，见 `schemas/rge-kit-v0.1.schema.json`，说明在 04 §11.3b。
  - 件类型：beam、brace、infill_panel、plinth_course、ashlar_course、thatch、roof_tiles、opening、jetty、chimney、crenellation、buttress、eave、banner。
  - 世界文件：`buildings[].kit` + `form` + 原有 `style`；`settlements[]` 沿路摆放建筑（新增 `center_m`、`setback_m`、`seed`）。
  - 代码：`agf-assets::kit*` 共 8 个模块；`agf-client::kit_buildings` 负责材质绑定、LOD 切换和聚落摆放；新增 `agf kit-sheet` 和 `agf scene-gate --object-ablation`。
  - 开洞是真洞：木构由门窗立筋和上下横梁围成，砌体的层线对齐洞口边缘；墙面规划写进报告，测试检查开洞不压构件、填板铺满墙框。
- **G-TEX 接口**（按协调方要求，未合并 `claude/gentex-trial`）：
  - 套件材质可写 `set`（库 id，优先）或 `role`；`AGF_PBR_OVERLAY` 按角色覆盖，套件不用改。
  - `trim` 修边贴图条表（index、v0/v1、tag）；梁、门楣、窗台、门框可指向某条，沿 U 平铺。只有修边材质绑定了贴图才启用。
  - `opening.card` 镂空图片卡（alpha；parallax 暂按 alpha 画，报告里记 `parallax_cards_not_run`）。开洞进深不变，图片不可用时回到建模几何。
  - 贴花锚点：墙脚、门槛、檐口线、梁与灰泥交界线，从实际几何导出（`RivervaleWorld::decal_anchors()`）。P-2 的贴花放置还没改为读取这些锚点。
- **数据**：
  - rivervale：6 栋房子（`timber_village` 与 `thatched_cottage`）和城堡（`castle`，form 给出外院、4 座塔、旗帜）。
  - 雪山寺院：3 种建筑由 `monastery` 套件生成，沿朝圣路摆 9 栋，另加镜头 `monastery-kit`。
- **证据**：`docs/research/renders/p7-kits/`，包括前后并排图、`kit-sheet.jpg`、寺院截图、`p7-cost.json`、`critique.md`。评分：小巷 30 → 31，城堡 36 → 37，湖边 32 → 34。
- **剩余缺口**：
  1. LOD2：`lod.rs` 的顶点聚类在套件的薄几何（砌体面、填板）上打出空洞（联系表实测），所以 LOD2 改用原生的 `Detail::Far` 装配：每面木墙一张填充面。没有做 impostor：砌体代理已经很轻（城堡约 2 万三角形），大平墙的 impostor 视差不好。
  2. 近景位移只做在几何上：石块细分加噪声、茅草檐口参差。PBR 库没有高度图，视差遮蔽（P-2）没有接入。
  3. 地基不平整：陡坡上的建筑靠埋入和外露地基处理，没有平整地面或做挡土台阶（寺院镜头里能看到）。
  4. 缺少的形体：拱券（门洞、城门、窗）、雕花梁头与牛腿、曲线和弯梁、不规则老化变形（只有整体下垂和倾斜）、L 形和多翼平面（只支持矩形主体加外院加塔）、老虎窗、山墙封檐木雕。
  5. 茅草偏暗、层次过于规整；苔藓只做了贴片，没有沿流水的条纹。
  6. 城堡比旧模型少了尖顶窗、门楼拱和金色顶饰。
  7. 补丁内建筑的位置、朝向仍写在 `outdoor_world.rs` 里（旧坐标，属 D-4 的迁移工作）；套件只替换同 id 的建筑。
  8. 修边贴图与镂空卡要等 G-TEX 的生成资产进入库；目前没有 CC0 修边贴图，仓库里的套件没有开启这两项（只用测试数据验证过）。
  9. 帧时：见 `p7-cost.json`，测量时 GPU 被其他进程共用，数字是上限。


### P-3 交接（间接光 / 辐照度探针体，2026-11-25）

已交付：数据驱动的探针体（`gi.volumes[]` / `gi.auto`，默认关闭）、光栅化体素场景 + 计算着色器探针追踪（L1 辐照度 + 八面体距离矩）、摊销与按需重烘、着色查表替换天空 SH9（docs/08 §8.3h、ADR-021）。rivervale 用 `gi.auto`，雪山寺院用一个显式贴地体，都只改数据。

剩余缺口（按对画面的影响排序）：
1. **体素分辨率**：一个体素盒覆盖全部体，4 194 304 体素上限把 rivervale 的自动体（约 182 × 42 × 182 m）拉到约 0.7 m 一格。灌木、芦苇、蕨类这类低矮植被被体素化成团块，近地探针被过度遮挡，草和芦苇在 GI 下偏暗。需要：每个体自己的体素盒（或嵌套/级联体素），或按体素覆盖率给出部分不透明度。
2. **植被透光**：冠层按每米 0.25 的统计放行，叶卡着色跳过可见性项；冠层下仍明显偏暗（城堡镜头读起来更有体积，湖边芦苇偏暗）。需要：叶卡的真实透射进入烘焙（体素里记录覆盖率而不是 0/1），以及冠层内部的散射近似。
3. **点光源与自发光不进烘焙**：灯笼、发光窗户只有直接光，不产生反弹；黄昏小巷的暖色反弹因此只来自天空和低角度太阳。需要：烘焙命中点累加 `SceneLightingExt.lights`（无阴影或体素可见性），体素记录自发光。
4. **小巷曝光**：GI 去掉了“整片天空照亮所有表面”的过亮环境光，小巷整体变暗；本票把 `hero_alley.exposure_bias_ev` 从 −0.6 改为 +0.4（镜头数据，已在评语里写明），同时保留旧曝光下的 GI 图。长期应改为自动曝光按镜头开启。
5. **阴影来源依赖相机**：命中点的阳光可见性在阴影级联覆盖范围内（相机 150 m）用级联，范围外用体素步进；相机移动不触发重烘。需要：覆盖体的静态阴影图（单独的正交级联）以去掉相机依赖。
6. **探针移位**：没有 DDGI relocation，落在墙里、树干里的探针直接判无效（rivervale 约 14 %）。需要：按最近命中把探针推出几何体。
7. **SSGI**：短程屏幕空间反弹（本票可选项）未做，小尺度颜色渗透（墙脚、推车下）仍缺。
8. **烘焙成本**：rivervale 全量收敛（3 次扫描，约 1.5 万探针）在共用 GPU 下为数秒；交互中改时段会以每帧 64 个探针重扫（约 700 帧）。需要：按相机距离排序的优先级、或时段变化时只重算直射项。

### P-3b 交接（探针级联，2026-11-25）

- **能力**：相机居中的 3 级探针级联（三维纹理、硬件三线性、GTAO 通道半分辨率查表）、环形滚动增量更新、天空可见度与非天空辐射分项、自发光体素与点光源进入烘焙、无效探针由偏暗邻居填补（不移位）。数据开关 `gi.enabled`，rivervale 与雪山寺院目前为 `false`。
- **为什么默认关**：合并后的英雄镜头里，小巷与湖边开启后变暗、看不到暖色反弹；只有城堡变好（见 `docs/research/renders/p3b-gi/critique.md`）。
- **剩余缺口**：
  1. 光源：小巷的暖色反弹要靠 P-7b 的亮窗（材质自发光，已自动进体素）和溢出点光源（已进烘焙，上限 16 盏，与着色同一列表）。P-7b 合入后复评，不需要改 GI 代码。
  2. 薄墙防漏光用“偏暗邻居填补”，墙的亮侧 1 个探针间距内略暗；没有每探针可见度项（漏光测试 0.27 % 通过，按要求未加）。
  3. impostor 树不进体素（只影响最粗一级）；天空颜色变化时被天空照亮的反弹不更新；体素按级联对齐 4 格，相机快速移动时近处级联会频繁重新体素化。
  4. 成本：查表在 CPU 高负载的计时窗口里在噪声内，未能证实 ≤ 0.5 ms；单个探针追踪约 25–30 µs，摊销 1 ms 只够每帧 32 个探针，相机移动或阳光转动后的重烘很慢。需要：降低追踪成本（更少射线、远处级联更粗的步进、命中点着色简化），并在真正空闲的机器上复测。

### P-10 交接（蒙皮生成角色与生物动作，2026-11-25）

- **能力**：生成资产导入保留 skin 和 clip（包装节点归一化，`merge_clips` 合并其他文件的 clip，贴图上限 4096、8K 原件留在 records），支持蒙皮 LOD；按资产存放骨架映射，auto-mapper 只看拓扑和位置；数据驱动的飞行，以及 perch / takeoff / flap / glide / dive / land 状态机（可循环，支持脚部 IK、任意 actor 缩放、`wing_phase`）；路径跟随（协调转弯倾斜）；clip 调度与 root motion；控制器移动（`set_locomotion` 按速度混合 idle/walk/run，`set_action` 处理单次动作）；look-at；挂点、握点和锚点；蒙皮运动矢量接入 TAA。统一入口为 `agf_assets::actor_rig::load` 和 `agf_core::actor_motion::{MotionDesc, ActorMotion}`。
- **数据**：`assets/rigs/*.skeleton.json`（wyvern、fighter，已复审）、`fighter_hero_rig.sockets.json`（hand_r、hip_l_sheath、forearm_l_shield、back_shield、head、belt_helmet）、`tripo_props.grips.json`、`assets/motion/wyvern_flight.json`、`wyvern_routine.json`。
- **接入状态**：P-4 的 `ActorDesc.motion` / `attach` 仍是占位类型。我方给出的接法（约 15 行）已经发给协调方；P-10 分支没有合并 P-4，因为 P-4 基于旧的 realism-2，冲突不在本票范围内。P-13 用 `ActorMotion::set_locomotion`、`set_action`、`set_look_target`。
- **剩余缺口**：
  1. 用飞行 rig 摆出的栖息姿势：收翼靠肩部、肘部、腕部的旋转和指链合拢完成，膜面在肘部附近有挤压；对比图见 `wyvern_perch_compare.jpg`。需要时可以用 `variants` 换成单独生成的栖息网格，在 takeoff 混合的中点切换。栖息 rig（24 joints，avian 拓扑，无指链）目前 auto-mapper 不支持（报 “no head chain”），该网格只能作为静态网格变体使用。
  2. 只有有 palette 的 mesh 写运动矢量：移动的刚体（附件道具）仍靠邻域裁剪；附件道具跟随的是 CPU 姿态，不写运动矢量。
  3. 走路着地时左脚平均 0.35 m/s（右脚 0.10 m/s），来自 clip 本身；没有做踩点锁定 IK。turn clip 未接入，没有原地转身。
  4. 8K 贴图没有 mip 流式加载。
  5. auto-mapper 对多头、多尾、avian 无指翼只列进 unassigned 和 notes，或者直接报错，需要人工写映射文件。

### D-5 交接（2026-11-25）：树种预设与调参（纯数据）

- **数据**：
  - `examples/worlds/rivervale.world.json`：精调 `summer-oak`（抬高 `crown_base: 0.32`、不规则展枝 `crown_profile`、阳光橄榄绿调色板）、`autumn-maple`（压低 `crown_base: 0.21`、多层不规则 `crown_profile`、深赭红/焦橙/金黄琥珀/晚秋橄榄绿调色板）、新增 `autumn-amber` 金黄秋叶树种与城堡坡面混交散布规则、`birch`（加宽分层树冠与更亮银白树皮）、`shore-pine`（更深暗针叶与 `lod1_ratio: 4.0` 改善中景稀疏感），以及 `lakeside-willow` 物种与河岸散布规则 `lakeside-willows`。
  - `examples/worlds/snow-monastery.world.json`：精调 `alpine-pine`（窄尖防积雪塔冠、下垂轮枝、冷蓝绿针叶）并新增高海拔风塑矮松 `timberline-pine` 及 `timberline-pines` 散布规则（2060–2260 m 林线带）。
- **证据**：`docs/research/renders/d5-tree-presets/`（基于 P-7 `claude/realism-2` 重渲的 `before/`、`after/`、三张 `side-by-side-hero_*.jpg`、`tree-sheet-{before,after}.{jpg,json}`、`monastery/`、`critique.md`）。
- **绕路与引擎缺口记录**：
  1. `patches[].trees` 仅有 `summer`/`autumn`/`birch`/`conifer` 四个硬编码槽位，没有 `willow` 或多树种加权槽位；因此 `lakeside-willow` 与城堡坡面的金黄/晚绿混交树种只能通过独立的 `scatter` 规则（`generator: tree`）放置。
  2. `agf tree-sheet --world` 不传 `--species` 时仍固定渲染内置 5 预设名而非世界文件 `trees.species` 键列表，调用时必须显式传 `--species`。
### D-1 交接（2026-11-24）：表面风化/贴花收口与鹅卵石 POM

- **能力与补齐**（在 P-2 交接分支合并 `claude/realism-2` 基础上完成）：
  1. **CC0 高度图与有界视差遮蔽（POM）**：扩展 `tools/fetch_pbr_assets.py --update-height` 抓取并 SHA-256 锁定 Poly Haven `cobblestone_floor_04` `Displacement`（`assets/pbr/cobble/height.jpg`，179.6 KB，CC0）；`agf-assets::pbr_library` 将高度图打入 `arm.a`（无新增绑定/显存）；`agf-world/0.1` 新增可选字段 `weathering.parallax`（默认 `scale_m: 0.0` 关闭）；`outdoor.wgsl` 在道路/鹅卵石层实现 2..16 步线性 + 1 步割线细化、按视距与掠射角淡出的 POM，`--surface-skip 2` 可消融。
  2. **墙体湿痕、边缘噪声侵蚀与地形层限定**：修正 P-2 中 `multiply` 混合 `tint` 过亮问题并加入 0.36 暗化下限，保持暮光石基座石块/灰缝对比度；贴花盒边与 `damp_rise` 上缘引入多频噪声侵蚀（消除矩形轮廓与平直湿痕带）；将积水与 `road_edge` 贴花按地形道路层权重 `road_weight` 限定，草地不再出现镜面积水或硬边泥块；瓦片上限降至 15 并加屏幕尺寸剔除（< 8 px）与精确重叠诊断。
  3. **跨世界复验**：`rivervale.world.json` 与 `snow-monastery.world.json` 均通过数据启用，零代码改动运行渲染并产图（`docs/research/renders/d1-surface-dirt/`，含近距掠射角 `pom-grazing-ab.jpg`）。
- **剩余权宜措施与待解缺口**：
  1. 建筑生成器尚未导出真实墙面与檐口线，墙贴花仍需 `2.8 m` 盒深 + `offset_m: -0.7`，屋檐滴水仍按双层/单层高度拆成两条规则（`eave-drips` / `cottage-eave-drips`）；待 P-7 模块化套件导出真实墙段与檐口线后替代。
  2. 高度污垢仍按实例包围盒底计算（整片合并崖面需地面高度图）；POM 目前仅覆盖地面鹅卵石层且在英雄镜头距离下较细微（建筑墙体/石基座留待 P-7）。
  3. 本轮交错消融计时在主机 GPU 外部占用 40% → 87% 条件下完成，数字仍受竞争波动，合入前建议在 GPU 空闲窗口复测确认 ≤ 1.5 ms 目标。


### P-4 交接（体积云、景深、展示场景与龙的例程，2026-11-25）

- **能力**：数据驱动的球壳体积云层（`clouds`；CPU 生成可平铺 Perlin-Worley / Worley / 均衡天气图 / 蓝噪声，四分之一像素步进，云距离重投影的时间累积，深度感知上采样合成在 TAA 之前，云阴影图进 `shadow_at`，空气透视作用于云）；相机在层上、层内、层下都成立。薄透镜景深（相机 `focal_length_mm / aperture_f / focus_distance_m`）。模型材质表面扩展（薄表面透射、细节法线、镜面遮蔽、带噪声与凹处遮罩的光泽涂层）。`actors[]`（模型、变换、路径、clip、材质覆盖，接 P-10 的 `motion` / `attach`）、`agf-routine/0.1` 循环例程、相机挂接（orbit / chase）、相机关键帧路径、世界文件 `extends` / `append`、`agf capture`（路径或单相机 → 编号帧 → 本机 ffmpeg 编 MP4）。全部默认关闭，关闭时逐字节不变。
- **展示数据**：`examples/worlds/skyreach.world.json`（云海之上、龙）、`examples/worlds/castle-dragon.world.json`（继承 rivervale；云层 1.1–1.8 km、更高的远景环山体、16 m 龙、94 s 例程：栖息 18 s → 起飞 → 爬升入云 → 云上滑翔盘旋 → 俯冲 → 道路旁低空掠过 → 缓慢扑翼降落）、`examples/clouds/fair-weather-cumulus.clouds.json`（`scene-gate --clouds` 叠加用）。
- **绕路与仍缺**：
  1. 龙的姿态状态（栖息 / 起降）来自 P-10；例程只给位置、朝向、坡度与状态名。没有逐物体的“下洗气流”风源（ag/w1-wind-sway 在做），低空掠过目前只是位置数据。
  2. 云的时间累积在步进分辨率上用云的平均距离重投影；云自身随风移动不进运动向量，快速平移时靠方差裁剪去拖影，没有逐像素云速度。
  3. 云内（相机在层中）是同一条步进路径，没有单独的近场雾化；进出云层时近处密度靠步进抖动 + 累积平滑，没有专门的“白化”曲线。
  4. 演员对云的阴影用包围球近似（`actor_shadow`），不是真实轮廓；物理上千米外的龙影以半影为主，强度是数据。
  5. 帧时：skyreach 1440p 整帧中位数 13.3 ms（共用 GPU、TAA 开）；云的边际在噪声里（ablation 1.4 / 2.9 ms 最好帧差），需要协调方安排的安静窗口重测才能确认 ≤ 3 ms。
  6. `scene-gate` 一次只有一个时间点；多时间点的例程关键帧要么多次运行，要么用 `capture`。序列文件（`sequence`）只做到“相机路径 + 例程 + 单相机”三件套，镜头切换与时间轴事件留给 P-13 的播放器。


### P-9 交接（城堡重设计、群落方案与镜头构图，2026-11-25）

- **能力（全部是数据，引擎代码不含场景内容）**：
  - `rge-compound/0.1`（ADR-029，docs/04 §11.3c）：
    - 选址：山脊轴与崖侧。
    - 崖体地形印记 `relief[].crag`，世界构建器会把方案的 relief 施加到地形上。
    - 院墙沿等高线，保留内凹角；台地逐级抬高。
    - 塔的高度与屋型多样；主堡贴崖，带楼梯塔、挑台塔与前置低楼；大厅沿山脊。
    - 道路绕开建筑，外围有栅栏。
    - 规则逐条报告，包括从世界相机做的透视天际线。
    - 工具：`agf compound plan|check|ground`。
  - 装配：
    - `compounds[]` 由套件装配；`modules`、`whole_model` 接生成模块，塔、门楼、木门同样支持。
    - 其他字段：`families`、`cliff_dressing`、`road_surface`（含 `fence`）、`palisade_role`、`replaces`、`stone_grade`。
    - 世界顶层：`props[]`、`clearings[]`、`relief[]`、`windmills[]`、`wildlife.flocks[]`。
  - 构图（docs/08 §8.3k）：
    - 相机字段 `composition`，含 `elements[]` 参考框；`corridor` 是视线走廊工具。
    - `agf shot lint|search`：CPU 代理，带逐元素 IoU 与可见比例。
    - scene-gate 在 GPU 上测量：预通道深度 + 分类重画。
  - 风化（ADR-030）：
    - 接手 D-1：位用 `REALISM_SURFACE_ON` 与 `REALISM_CURVATURE_ON`；GI 烘焙通道不读贴花与屏幕凹度；表面绑定 12–17，云影 18。
    - `weathering.growth`：北向苔藓、雨痕、大尺度起伏。
    - 贴花图片移到包目录 `code2-support/rge/packs/d1-surface-decals`。
  - 材质家族：Lab 统计匹配到锚点模块，套件件按锚点着色；报告写在 `gate.json` 的 `world.material_families`。
  - 鸟群：boids，三种翼位共享网格实例绘制。
  - 生成模型库：接受带 `generated_from` 的生成条目；修复了此前只收 CC0 导致生成模块从未加载的问题。
- **证据**（`docs/research/renders/p9-castle/`）：
  - 方案图：`plan-top.jpg`、`plan-view-*.jpg`、`plan-report.json`。
  - 风格表：`module-references.jpg`、`module-references-aged.jpg`；概念图 `concept-v2.jpg`。
  - 旧镜头：`before/`。
  - 概念对照：`concept-match-v1-sheet.jpg`、`concept-match-v2-sheet.jpg`；amax 渲染在 `concept-v1-amax/`、`concept-v2-amax/`。
- **剩余缺口（按对画面的影响排序）**：
  1. 光照与曝光已交给 LIGHT-1。
  2. 左上框景阔叶树缺失：单树散布规则被视线走廊清掉了，需要“框景树”例外或显式树放置。
  3. 远景城堡整模型悬在崖上：落地高度要取足迹内最低地面。
  4. 套件幕墙在家族着色后偏紫：屋顶与石材在同一张贴图里，统计是整张图混合的，需要按家族掩膜（区分石与板岩）。木门也被并进了石材家族。
  5. 风车叶仍出上边太多。
  6. 鸟群在画框之外。
  7. 道路带偏暗。
  8. 栅栏仍是程序化占位：Tripo 调用被本地权限检查拒绝，参考图已就绪。
  9. 世界空间三平面细节（石材、板岩）未做。
  10. Metal 终版渲染未做。
  11. P-13 出生点未对接。
  12. 自动元素检查交给 G-GATE。
