# 12 RGE Agent 原生全感官创作管线设计（v0.2 · 三方架构评审收敛版）

> **状态**：Draft v0.2（已完成 **Antigravity × Claude Fable (`claude-fable-5-2`) × Codex Astra (`gpt-6.2-astra`)** 三方对照源码的只读架构评审，待用户确认最终取舍后再进入实施）  
> **边界约束**：严守 `AGENTS.md`（纯 Rust + `wgpu` + `WGSL` + `winit`；保持既有 6 生产 crate 边界与 `agf/0.1`、`agf-content/0.1`、`agf-test/0.1` 兼容；不悄悄改默认视觉基线；未实测性能指标一律标 `not_run`）。

---

## 1 源码底座实查与首版草案修正点

对照仓库真实源码，三方一致确认以下 5 项前置现实约束（v0.1 草案已据此全部收口）：

1. **现有 PBR 与阴影底座需先重构抽离**（`crates/agf-render/src/model.wgsl:42-56`）：
   - 当前环境光项 `rgb * ambient * (1.0 - metal) * ao` 会导致**纯金属在阴影区全黑**；BRDF 全段内联在 `model.wgsl` 片元中，必须在引入多灯前先抽出共享 `shade()` 到 `lighting.wgsl`，并统一主渲染与 `shadow_fragment` 语义。
2. **光照单位定标与战争迷雾防信息泄露**（`lighting.rs:290-293`、`lighting.wgsl:21-28`、`model.wgsl:50`）：
   - 现有太阳光 `illuminance / 10000`、环境光 `ambient / 1000`，新增点光源前必须先定标统一物理/线性强度尺度，再谈 `bloom_threshold`。
   - **关键安全约束（Codex Astra 指出）**：当前 `visibility_at` 只在片元末尾乘 RGB；若引入动态点光、局部阴影与跨像素 HDR Bloom，**迷雾中未探索区的火盆/敌人光源可能照亮可见墙面导致情报泄露**。因此点光源、粒子与 Bloom 必须受已授权可见度严格裁剪，并用“隐藏区有/无火盆”成对同条件捕获验证零泄露。
3. **默认视觉基线不可漂移**（`output.wgsl:8-11`）：
   - `map` 与 `diorama` 现有色调映射和 alpha 编码承担了全部既有 3D baseline；ACES Filmic + Bloom 必须作为**新增可选 `render_profile`**（如 `diorama_hdr`），默认路径不动，有意变更基线走 baseline proposal 流程。
4. **`recipe.rs` 骨架与跨平台哈希确定性**（`crates/agf-assets/src/recipe.rs:126,155`）：
   - 当前仅硬编码 `if image { token } else { house }`，且 `house` 只写 `POSITION` 无 UV/法线/切线。升级前需先建立 **generator 注册表**；引入 `lathe`/圆柱/噪声后，超越函数必须走纯 Rust `libm` 且落盘顶点按固定网格量化，避免不同平台 `libm` 尾数差异导致 `recipe.rs` SHA-256 冲突误报。
5. **严守 `agf/0.1` wire 与 6-crate 边界**（`agf-v0.1.schema.json:821`、`crates/agf-client/src/audio.rs:77`）：
   - 现行 `agf/0.1` 的 effect `kind` 仅含 `animate / float_text / camera_focus / sound`，不含 `vfx_cue / music_mood / lighting_preset`。
   - 首版零改 wire 路线：**SFX 烘焙为现有 `Clip` WAV 直接走 `sound`**；VFX/瞬态灯通过 **content 侧表现绑定表**挂载到已授权可见对象的状态或 `sound`/`animate` 事件；持续性 `music_mood` 要么由已可见场景状态派生，要么后续单独评审 `agf/0.2` 扩展。
   - 首版不新增第 7 个生产 crate（不违反 6-crate 约束）：纯 CPU 合成/乐谱烘焙先放在 `agf-assets` 子模块，播放混音放在 `agf-client::audio`。

---

## 2 四大创作域收敛方案

### 2.1 光照、大气与后处理（先收敛，后扩展）
- **砍掉首版过度设计**：去掉“伪 Forward+ 64 灯循环”、去掉“点光源 4 宫格阴影（全向点光需 6 面立方体）”、去掉“与 4× MSAA 冲突的 SSAO”。
- **首版精炼配置**：
  - **16 盏动态点/聚光灯 Uniform 数组（~1 KB）** + 距离窗提前退出；首版点光无阴影（或仅允许聚光灯单视锥投影）；光源闪烁在 **CPU 侧按整数 tick 确定性求值**。
  - **半球环境光 + 金属环境高光近似**（修复纯金属阴影全黑问题）。
  - **线性/高度大气雾**（与 `R8Uint` 战争迷雾安全协同）。
  - **可选 `diorama_hdr` profile**：Exposure 曝光 + Dual-Kawase HDR Bloom + ACES Filmic 色调映射。

### 2.2 Agent 3D 建模与 PBR 材质贴图
- **表达层裁决**：**有界声明式 JSON IR（`*.mesh.json`）作为唯一规范**，**不内嵌 Rhai/Lua 脚本**（Agent 本身就是宿主脚本生成器），**不做通用 3D 网格布尔 CSG**。
- **首版建模原语**：稳定构件 `id`、`lathe(profile)`、带 2D 孔轮廓 `extrude(bevel)`、`wall_with_opening`、`repeat(count, step_transform)`、`mirror`、`group`（kitbash 组合，明确区别于封闭实体布尔）、自动法线/UV/切线烘焙；**挂点 `sockets` 直接落盘为标准 glTF 空节点（含父节点、位置与朝向）**，不发明旁路格式。
- **外部 GLB 桥**：提供 `normalize-glb`（按米制缩放、脚底居中归零、补算缺失法线/切线、硬三角形预算门控）。
- **材质贴图务实路线**：**放弃“单张 albedo 自动猜金属度/粗糙度”和“盲 Sobel 抽法线”**（会把画在图里的光影二次计入）。改为 Agent 显式声明 PBR 材质类别/粗糙度/金属度标量 + 可选显式高度图 + triplanar 标志；自定义 `*.mat.wgsl` 延后至主 pass 与 `shadow_fragment` 覆盖率语义统一后再开放。

### 2.3 粒子与特效系统（确定性优先于盲目上 Compute）
- **核心裁决**：**首版不上 GPU Compute + Indirect Draw，不做依赖 4× MSAA 深度回读的 Soft Particles**。
- **首版方案**：**无状态闭式解析粒子 `f(seed, emitter_id, spawn_index, tick)`**（CPU 生成有界出生表，按整数 `tick` 直接解析求位置/尺寸/HDR 颜色，普通 Instanced Billboard 绘制；混合模式先支持无需排序的 `Additive` 与 `Premultiplied`）+ 地面法阵贴花。
  - 天然满足 **O(1) 任意 `seek(t)`、倒序截帧、分镜图与玩家窗口同路径**，且彻底避开 Android Adreno / Linux llvmpipe 的 Compute 兼容雷区。
  - **重要细节**：多时刻分镜预览（`ticks: [0, 10, 20, 40, 60]`）时必须**静默音频与外部事件**，防止一次爆炸重播 6 遍。
  - 未来有真实碰撞/丝带拖尾需求时，再按需引入“固定步进 + 检查点重放”或 GPU Compute（并以实测性能收益为准）。

### 2.4 Agent 乐谱与程序化音效
- **混合音色 + 离线烘焙优先**：
  - **程序化短音效（`*.sfx.json`）**：减法/FM/Karplus-Strong 拨弦/滤波噪声包络 → 构建期纯 Rust DSP 离线烘焙为标准 **PCM16 WAV `Clip`**（变体按 `event_id` 哈希选取），**直接复用现有 `agf/0.1` `sound` 通道与 16 并发去重混音器**。
  - **符号乐谱（`*.score.json`）**：小节/拍子/调式/和弦/复用动机 + 纵向情绪分轨（`explore`/`tension`/`combat`）与横向段落。首版**离线烘焙成分轨 PCM stems**（另设独立音乐类型，不放宽短音效 `audio.rs:69` 的 30 秒限制），运行时做零分配流式播放、增益斜坡与小节量化切换——探针测到的就是玩家听到的同一份 PCM。
  - **音色包治理**：SF2 音色库**不打进二进制**，作为带 `provenance` 逐样本许可溯源的 `agf-content` 资产管理（首版先验 2–3 个明确 CC0 音色即可）。
  - **二期实时音频线程架构（预留）**：统一单音频流、控制线程经 SPSC 无锁环发定长 POD 指令（按设备采样帧调度切换）、旧资源经回程环交回控制线程释放（严防最后一份 `Arc` 在音频回调析构）、静音/停止走保留通道。
  - **声学探针去主观化 + 人类试听关卡**：不硬编码“小二度/三全音报错”，只输出客观事实（LUFS、True Peak、削波数、三频能量、循环接缝跳变 dB、每小节音符密度/音域/同拍音程表）+ 波形/频谱图；同时保留 **`rge_audio_play` 人类试听确认关卡**（指标合格不等于好听）。

---

## 3 被补齐的三大 Agent 自主迭代基础设施（三方共鸣核心）

1. **不可变候选版本与原子发布（Candidate Revision）**：每次 `rge_build_candidate` 写入不可变候选 manifest（源、依赖、编译器版本、产物哈希），校验失败只报精确错误且**绝不破坏当前玩家可用版本**；全部验收通过后再原子切换活动 revision（修补 `recipe.rs` 资产与报告两步写入之间的撕裂窗口）。
2. **可反查到源码位置的统一诊断**：所有探针（3D/光照/VFX/音频）统一返回 `{ code, source_id, pointer (JSON Pointer), observed, limit }`，并支持从像素/声学异常反指可编辑参数（例如“右墙亮区由 `brazier.light` 贡献 → `/lights/brazier/intensity`”、“轮廓自交 → `/profile/3`”、“削波 → `track=drums, bar=4`”）。
3. **同条件 A/B 对照 + 局部 ROI 验收**：预览记录固定绑定 `revision / scene / camera / visibility / seed / tick / render_profile / execution_path`，支持指定**目标区域（target ROI）**与**保护区域（protected ROI）**（如“火盆旁石墙亮度提升，且迷雾外区域与 HUD 像素零变化”），避免全屏直方图被大块黑色背景稀释。

---

## 4 统一 MCP 精简接口形态（避免工具爆炸）

不把 `agf mcp` 从 12 个膨胀到 25+ 个，而是收敛为 **5 个跨域通用动词**（复用现有 UI 会话并按文档类型解耦分发）：

```text
1. rge_build_candidate(project, base_revision, source_edits)
   -> candidate_revision, artifact_hashes, diagnostics[{code, source_id, pointer, observed, limit}]

2. rge_preview(candidate_revision, compare_to?, scene, camera, ticks?, views?, roi_target?, roi_protect?, probes)
   -> revision, render_profile, execution_path, measurements[], artifacts[], diagnostics[], timings_ms
   （长任务可异步返回可取消 job_id，避免阻塞 stdio 循环）

3. rge_promote(candidate_revision) / rge_undo()
   -> 原子发布或回滚活动版本（UI 热修仍沿用现有 rge_patch / rge_undo）

4. rge_audio_play(candidate_revision | asset_id)
   -> 触发本机试听（供人类听感验收）

5. 既有 rge_open / rge_snapshot / rge_visual_probe / rge_screenshot / rge_act 保持 100% 兼容
```

---

## 5 最小垂直切片（MVP）与分阶段路线

> **三方对“第一刀”的微小分歧与融合**：
> - **Claude Fable** 主张首刀用 `normalize-glb` 导入火把（最快拿到好看模型，把参数化建模排到最后）；
> - **Codex Astra** 主张首刀做“最小 `lathe` 可调火盆”（立刻端到端验通“Agent 改几何 → 挂点跟随 → 点光打墙 → 同条件 A/B 局部验证”）。
> - **融合建议**：`recipe` 注册表下同时落一个 ~150 行的最小 `lathe` 生成器 **和** `normalize-glb` 入口，围绕**同一座“地牢火盆/火把”**分三刀递进验收：

| 阶段 | 交付切片 | 硬验收标准（全在真实仓库跑通） |
|---|---|---|
| **Slice 0（底座）** | `lighting.wgsl` 抽出共享 `shade()`（含金属环境高光修复）+ `recipe.rs` generator 注册表 + 不可变 candidate manifest 与 JSON Pointer 诊断框架 | 既有 68 项测试零回归，默认 `diorama`/`map` 基线零漂移 |
| **Slice 1（火盆 + 点光 + A/B 探针）** | 最小 `lathe` 配方（含 `libm` 量化、自动 UV/切线、glTF `flame` 空节点挂点）+ `normalize-glb` + 16 灯 Uniform 管线（先挂 1 盏 CPU 确定性闪烁无阴影点光）+ 可选 `diorama_hdr`（曝光 + Bloom）+ `rge_build_candidate` / `rge_preview` 局部 ROI A/B | ① 同输入复建 GLB SHA-256 一致；② 加宽盆口后 `flame` 挂点自动跟随；③ 调高灯强目标墙面线性 HDR 亮度按预期提升；④ **隐藏区有/无火盆成对捕获证实零迷雾泄露**；⑤ 非法轮廓报错精准到点且旧版仍可渲染 |
| **Slice 2（同火盆火星 + 噼啪音效）** | 无状态闭式解析火焰/火星粒子（按整数 `tick` O(1) 寻址、2×3 分镜图静音捕获）+ `*.sfx.json` 烘焙 PCM16 WAV 走现有 `sound` cue + 声学探针 | ① 6 帧分镜无音频重播、无跨帧漂移；② 火星精准从 `flame` 挂点升起并触发 Bloom；③ 噼啪声复用现有 `Clip` 去重与静音，试听通过 |
| **Slice 3（乐谱配乐 + 丰富建模与特效）** | `*.score.json` 符号乐谱 → 离线分轨 PCM stems + 小节量化情绪淡入淡出 + 2–3 个 CC0 溯源音色；按真实创作痛点补齐 `extrude`（带孔墙体）、地面法阵贴花与雾效 | 完整 30 秒地牢探索↔战斗配乐循环接缝零爆音、LUFS/峰值达标且经人工试听确认 |

## 6 场景质量门槛（Scene quality gate）与默认场景工作流（2026-11-24 加入）

UI 视觉探针分（`rge_visual_probe`）只衡量界面布局与文字对比度，**不能**作为 3D 场景完成的依据。场景工作一律走下面的流程，并以场景质量门槛为完成标准。

### 6.1 默认工作流

1. **设计师一句话**：例如“秋日湖边的中世纪村落，城堡立在河湾岩崖上”。
2. **美术简报 + 参考图**：把参考图放进 `docs/research/reference/`，写清色板、时段、材质清单、镜头表（每个英雄镜头的机位与想表达的读图）。
3. **资产清单，逐件注明来源**：`library`（CC0 扫描库，记录在 `assets/pbr/manifest.json`，含来源 URL、许可证、作者、物理尺寸、每个文件的 SHA-256）、`generated`（程序生成器，如 `agf_assets::tree_gen`，给出种子与参数）、`procedural`（`mat_gen` 噪声预设，仅作无资产时的确定性兜底）。导入资产以“哈希锁定”保证确定性，不要求从代码再生成。
4. **白模**：先摆地形、主体建筑、视线走廊，用固定机位确认构图。
5. **英雄镜头迭代**：每轮用 `agf scene-gate` 在固定机位、固定分辨率（默认 2560×1440、4×MSAA、release）出图，与参考图并排看，按下表打分，写 `docs/research/renders/NN-*/critique.md`（分数、证据、前三个缺陷），下一轮只修前三个缺陷中最便宜且收益最大的。至少 3 轮。
6. **性能门槛**：同一工具记录稳态帧时（连续出帧吞吐，5 轮交错取中位数与最好值）和各组件消融边际成本；目标 ≤ 16.6 ms。共享 GPU 有其他负载时必须注明，不能把受干扰的数字当作通过。

### 6.2 评分表（每项 0–10，参考图定义为 10）

| 轴 | 看什么 |
|---|---|
| 轮廓 / 几何细节 | 树、屋、岩的剪影是否自然，有无下垂、倒角、杂物，是否“方盒”“棒棒糖” |
| 材质 | 物理尺度、纹理分辨率、有无摩尔纹/拉伸，是否像真实表面 |
| 光照与阴影 | 阴影精度、接触暗部、环境光层次、暖冷对比 |
| 密度 | 植被、岩石、道具的数量与分布是否可信 |
| 大气 | 雾、远景、天空、空气透视是否统一可信 |
| 水 | 颜色、反射、折射、岸线 |

文档与报告中不得自称“UE5 级”，除非评分表支持（各轴接近参考图）。2026-11-24 Phase 0 的三轮结果为 16 → 28 → 29 → 31 / 60，证据见 `docs/research/renders/00-baseline` 至 `03-phase0-third`。

### 6.3 工具

`agf scene-gate --world PATH`：改从 `agf-world/0.1` 世界文件构建（地形 + 远景环 + 积雪 + 水体 + 空气透视 + 世界文件里的机位，`time_of_day` 小时按 <7.5 黎明 / ≥16 黄昏 / 其余白天映射到光照预设；远平面 30 km、近平面 0.2 m）；尚未数据化的内容通过 `patches[].source = "builtin:<name>"` 接入（目前只有 `builtin:rivervale-village`：村落网格地形、水面、全部摆放、灯光，矩形内由它负责，外面与生成地形在 `blend_m` 内过渡）。不加 `--world` 时仍是旧村落构建器与旧机位表，旧轮次可比。世界文件有 `gi` 段时（docs/08 §8.3h），每个镜头截图前先用 `Renderer::gi_converge` 把探针体烘焙到收敛（确定性），`gate.json` 记录 `gi`（实际探针、网格、体素盒、显存、诊断）与每镜头 `gi_bake`；`--skip 256` 出无 GI 的 A/B 图，消融项 `gi_probes` 与 `gi_bake_amortized_ms` 记录查表边际与持续重扫的附加帧时；`--gi-dump` 写出探针位置与 L1 系数。世界里无法落实的字段（无散布/道路/聚落系统、表面规则没有的层角色、远景环网格不对齐）以诊断写进 `gate.json.world.diagnostics`。

**表面风化与贴花字段（`agf-world/0.1`，08 §8.3e）**。全部可选，缺省为关；`gate.json.world.surface` 报告每条规则的放置数、拒绝原因、每条规则第一个贴花的中心与投影轴、墙锚点矩形，供 agent 检查摆放：

- `weathering.grime`：`strength`（0–1，必填）、`height_m`（物体底部以上多高内有污垢，默认 1）、`color`（线性乘色）、`desaturate`、`cavity`（预通道曲率凹陷权重）、`occlusion`（1−AO 权重）、`noise_scale_m`、`noise`（0 平滑 – 1 全噪声边）、`receivers`（`["models","terrain"]` 子集，默认 models）。
- `weathering.moss`：`strength`（必填）、`max_slope_deg`（多陡以内长苔藓，默认约 57°）、`color`、`roughness`、`noise_scale_m`、`coverage`、`receivers`（默认 models）。
- `weathering.wetness`：`amount`（全局湿度）、`puddle_coverage`、`puddle_scale_m`、`puddle_max_slope_deg`、`receivers`（默认两者）、`puddle_receivers`（默认 terrain）。
- `weathering.parallax`：`scale_m`（0–0.25，默认 0 关闭）、`fade_m`（`[起始距离, 淡出距离]`，默认 `[10, 24]`）、`steps`（2–16，默认 6）。驱动高度图打包在 `arm.a` 的扫描地面层（如 `terrain:cobble`）做有界、按视距淡出的视差遮蔽映射（POM）。
- `decals.atlas`：图集文件（相对世界文件；默认 `assets/decals/atlas.json`，schema `rge-decal-atlas/0.1`：`layer_size` 与条目 `{pbr 或 color, mask: "opacity" | "full" | {kind: blotch|band, coverage, softness, frequency, seed}, roughness?}`，`pbr` 引用 `assets/pbr/manifest.json` 中哈希锁定的套件）。自带条目：`damp_band`、`damp_green`（ambientCG Leaking009/007，墙脚上返潮）、`drip_a`、`drip_b`（Leaking001/005，自上而下的污痕）、`mud`、`wear`（扫描砂砾 + 斑块遮罩）、`grime`（乘色污渍）、`damp_rise`（程序化上返潮带 + 潮线）。
- `decals.rules[]`：`id`、`anchor`（与散布相同：`terrain` | `building_wall` | `building_door` | `under_eave` | `road_edge`）、`atlas`（条目 id 列表，均匀选）、`size_m`（墙：宽×高×深；地面：宽×长×深）、`density_per_100m2` 与 `step_m` 二选一（`step_m` 只用于线锚点，每段按 `round(长/步长)` 均分）、`projection`（`wall` | `ground`，默认墙/屋檐为 wall，其余 ground）、`scale`、`offset_m`（盒中心离锚线向外的距离，负值向内）、`lift_m`（墙盒底边离地；屋檐为盒顶相对 `mount_height_m`）、`mount_height_m`、`door_width_m`、`yaw_jitter_deg`、`min_spacing_m`、`region_m`、`max_instances`、`seed`，以及外观字段。
- 外观字段（规则与显式条目共用）：`tint`、`tint_jitter`、`opacity`（区间）、`blend`（`alpha` | `multiply`）、`angle_fade_deg`（默认 [55, 80]）、`distance_fade_m`（默认 [60, 90]）、`roughness_weight`、`normal_weight`、`wetness`、`edge_fade`（左右边缘淡出占宽度比例，默认 0.1）、`receivers`（墙投影默认 models，地面默认 terrain）。
- `decals.items[]`：`atlas`、`position`（`[x, null, z]` 贴地）、`normal`（投影轴，默认朝上）、`rotation_deg`、`size_m` 与外观字段。
- `buildings[].style.plaster_tint_jitter` / `plaster_wall_variation`（0–0.25）：每栋/每面墙灰泥色差，由风格 `seed` 决定。
- 确定性：每条规则用 `FNV(id) ^ seed·φ ^ rotl(terrain.seed, 29)` 起自己的随机流，增删别的规则不移动它的贴花（单测覆盖）。
- 已知用法要点：墙锚点矩形是平面图带的外包络，墙盒要有 3–4 m 深并 `offset_m` 内移；Leaking 系列贴图本身很淡、以 alpha 为主，用 `multiply` + 大 `tint`（让 `贴图色 × tint ≈ 0.4–0.6`）得到可见的污渍。

`agf scene-gate [--out DIR] [--size WxH] [--only cam,...] [--profile-frames N] [--profile-cams cam,...]`：渲染户外村落的 8 个固定机位（5 个高位旧机位 + 3 个对照参考图的平视英雄机位），写 `gate.json`（机位、适配器、帧时、消融）与 JPEG（q92）。消融通过 `Renderer::profile_skip` 跳过单个组件实现；Apple TBDR GPU 上 render pass 时间戳会重叠，因此不用时间戳做分项归因（`Renderer::enable_pass_profiler` 仍提供，供其他 GPU 使用）。

树（P-8，08 §8.3g）：世界文件 `trees.species` 写树种（`{"preset": oak|birch|pine|willow|autumn_broadleaf, ...参数覆盖}`，字段见 schema `$defs/TreeSpecies`），`trees.variants`、`trees.lod.{distances_m, cull_m, impostor.{frames, frame_px, fade_m}}`；`patches[].trees` 把补丁树位（`summer`/`autumn`/`birch`/`conifer`）映射到树种；散布规则 `generator: "tree"` 用 `params.species`（可选 `params.variants`）。`agf tree-sheet --out PATH [--species ...] [--world FILE]` 出树种转台联系表；`agf scene-gate --tree-ablation` 给出“去掉全部树”的边际耗时与按 LOD 的实例/卡数。impostor 图集缓存在 `target/world-cache/impostors/`。

## 7 生成类资产来源与 agent 能力分级（2026-11-25 加入）

所有者决定：引擎的创作流程不能假定当前驱动它的 coding agent 会生图。有些 agent 自带图像生成（如 Codex CLI 的图像工具），有些不带（如 Claude Code）。

### 7.1 能力探测

- 资产流水线执行“需要图像”的步骤之前，先查当前 agent 的能力声明 `image_generation: native | external | none`。会用到图像的步骤包括：
  - 图生 3D 的参考图
  - 叶片/枝条图集
  - 污渍、苔藓贴花
  - 饰边贴图
  - 招牌和布料花纹
  - 场景概念图
- 能力不靠猜测或名字匹配。由 agent 在工具调用里声明，或由用户在项目配置里写明。
- `native`：agent 直接生图，按 7.3 记录来源。
- `external`：调用已配置的外部 coding CLI 生图，例如非交互的 `codex exec`。只做一次性调用，不让它修改仓库，输出落在暂存目录，再经导入工具入库。
- `none`：流水线不静默跳过，也不用程序化占位冒充。它要做两件事：
  1. 告诉用户这一步需要图像。
  2. 建议用户用支持生图的 coding CLI 辅助，或者自己提供图片。

  在得到图像之前，该资产保持“待补”状态。

### 7.2 本地生成模型

- 图生 3D 模型（如混元 3D、TRELLIS）属于另一类能力 `asset_generation_3d`。它们跑在局域网 GPU 机器上，不在驱动引擎的 Mac 上跑。
- 试验结论见分支 `claude/gen3d-trial` 的 `docs/research/gen3d-trial/report.md`：
  - 道具、容器、小件、岩石、中小建筑适用。
  - 建筑优先走“引擎网格 + 模型上贴图”的混合方案。
  - 树和植被继续用引擎生成器。

### 7.3 来源记录

- 生成的图像和模型都不是 CC0，入独立库（如 `assets/generated/`）。
- 清单字段 `source = generated`、`generated_from` 记录：
  - 工具与版本
  - 模型与权重版本
  - 提示词或参考图
  - 种子
  - 日期
  - 许可
- 保留原始文件。
- 进入正式构建之前，所有者要先确定许可策略。

## 8 资产角色、解析顺序与项目自有资产（A-LIB，2026-11-25 加入）

原则（ADR-023）：**引擎提供角色要求、解析顺序和导入工具；资产归项目所有，由 agent 自己去找、自己声明许可后导入。** 引擎不维护第三方来源清单，不推荐具体资产 id 或 URL（推荐会过期，agent 自己会查）。

### 8.1 角色与要求（数据）

- 角色 id 为 `<kind>:<name>`：`tree:pine`、`ground:flower`、`rock:boulder`、`prop:barrel`、`building:castle`、`surface:cobble`、`decal:wall_damp`、`foliage_atlas:leaf_summer`、`character:guard`。name 是开放的（树种、道具类别……）。
- 每个 kind 的要求写在 `assets/roles/asset-roles.json`（`rge-asset-roles/0.1`，`agf assets roles [ROLE]` 可查）：接受的格式、上轴与单位、合理高度、每级 LOD 三角形预算、贴图上限、必需贴图、透明度要求（`foliage`：镂空部分必须有不透明度来源）、处理后体积上限、处理方式（`vegetation` / `model` / 本版导入器暂不支持的 `unsupported`）和回退。
- 许可钩子：许可由导入的 agent 显式声明（`--license`，从不猜测），项目策略的 `allow_licenses` 决定哪些许可可用；导入时和解析时都检查。

### 8.2 解析顺序与策略

- 世界文件只写角色，不写文件：树种解析为 `tree:<preset>`，标签规则的每个标签为 `prop:<tag>`，草规则为 `ground:<species>`。
- 默认顺序：`scanned`（已装的现成资产：项目导入 + 迁移前仍随引擎的 CC0 扫描）→ `generated`（带 `generated_from` 的生成资产）→ `procedural`（引擎生成器：生长树预设、草丛、道具配方、建筑套件）。同一来源内先试请求的角色，再试策略里的 `accept` 替代角色。
- 项目策略 `<project>/<world_id>.asset-policy.json` 或 `<project>/asset-policy.json`（`rge-asset-policy/0.1`，Schema `schemas/rge-asset-policy-v0.1.schema.json`）：全局或按角色 `order` 重排、`forbid_sources` 禁用来源、`allow_licenses` 许可白名单、`prefer`/`forbid` 候选 id、`accept`（替代角色）、`also`（并入其他角色的候选）、`match_height`（现成树按请求的树种高度缩放，默认开）。`AGF_ASSET_POLICY=<file>|default` 覆盖，用于消融对照。
- 构建报告：`stats.asset_resolution`（scene-gate 的 `gate.json` → `world`）逐角色记录上下文、选中的来源和 id、原因、被跳过的候选及原因（许可不在白名单、锁定但未安装、文件缺失……）。没有现成或生成资产填上的角色给出不点名来源的建议，并写进世界诊断，例如：
  `missing: tree:oak; needs gltf/glb with base_color, alpha for cut-out foliage, height 1–45 m, +Y up, metres, ≤60000 tris LOD0, ≤15 MB processed, licence in project allow-list [CC0-1.0]; find a ready-made asset (check its licence) and `agf assets import` it, or generate one; using procedural `oak``

### 8.3 项目锁文件与资产目录

- `<project>/assets.lock.json`（当前 `rge-project-assets/0.2`，入 git；旧版解析见 [05](05-agent-tooling.md)）：每个资产记录角色、附加角色、agent 声明的许可与来源、作者、导入时间；输入文件的来源（URL 或本地路径）、SHA-256 与大小；透明度遮罩配对；处理工具、版本与全部设置；导入时对角色要求的校验结果；处理产物的 `rge-model-library/0.1` 条目（每个输出文件的 SHA-256、各变体的 LOD 节点与三角形数、离线烘焙的 impostor、风权重约定）。
- 安装目录 `<project>/.assets/<id>/`（gitignore；`AGF_PROJECT_ASSETS` 可改）。引擎只通过锁文件里的哈希读这些文件。
- 机器缓存 `AGF_ASSET_CACHE`（默认 `~/Library/Caches/agf/assets`），下载按 `<cache>/<host>/<path>` 存放，`fetch --all` 与重复导入不再联网。
- 有锁文件没文件的项目：构建时每个缺失资产成为诊断（附 `agf assets fetch --all --project <dir>`），对应角色回退到下一个来源。`fetch --all` 重新取得输入、校验输入哈希、按记录的设置重新处理，任何产物哈希不一致即拒绝（处理是单线程确定性的）。

### 8.4 导入处理

- `agf assets import --project DIR --id ID --role ROLE --license ID --source URL (--input PATH | --fetch-list FILE | --url X.glb) [--alpha TEX=MASK]... [--also-role R]... [--tag T]... [--variants N] [--lod0 N] [--impostor FxPX] [--yes]`。多文件资产用 fetch list（`{"entry", "files": {rel: {"url", "bytes"}}, "alpha": {tex: mask}}`），由 agent 自己从来源处整理。下载前打印计划体积，没有 `--yes` 只出计划。
- 树（`vegetation`）：glTF 每个根节点是一个变体；木质部分用二次误差简化（meshoptimizer，带法线/UV 权重）；扫描枝叶（每棵上百万三角形的针叶/叶片几何）改写成卡片：按网格聚类（单元大小按预算搜索）、每簇按面积加权 PCA 定卡片平面与尺寸，少量代表簇正交光栅化进共享图集（2×2 超采样、按源贴图和遮罩做 alpha 测试、切线空间法线），每张卡用长宽比最接近的原型；`uv1` 按生长树约定写遮蔽与风权重（扫描件无骨架：trunk=(高度/树高)²、branch=离树干轴距离/冠幅半径、leaf=卡片外缘 1，记为 `uv1y-height-radial-fallback`）；每个变体用引擎 P-8 的 `impostor::bake` 从 LOD0（按运行时加载方式重新读回）烘焙半八面体 impostor。
- 其他网格（`model`）：不透明部分二次误差简化，镂空部分先锁边界简化、再按连通分量剔除并按 1/√保留率放大幸存分量，保持覆盖面积。
- 校验：格式、高度、各级三角形、贴图尺寸、必需贴图、镂空部分是否都有不透明度来源、impostor、体积；不满足就失败，不写锁文件。

### 8.5 查询

- `agf assets search [QUERY...] [--project DIR] [--source S]`：只列已安装的候选（项目导入、随引擎的扫描、生成资产、引擎生成器），按 id/名称/角色/标签匹配，`tree:` 列出所有树角色。每行给 id、来源、库、角色、标签、许可、作者、来源页、体积、各级三角形、是否已安装。
- `agf assets resolve --world FILE`：不建几何，列出世界用到的每个角色在当前策略下选中什么、缺什么。

### 8.6 资产包（ADR-024，`agf-pack/0.1`）

- 包是处理好、引擎可直接加载的资产目录（可另出确定性 `.tar`）：`<id>-<version>/pack.json`、`LICENSES.md`、`assets/<资产>/…`（与项目 `.assets/` 逐字节相同的处理结果：LOD 链、impostor、叶片图集、贴图）、`data/…`（如生长树预设，可直接作 `trees.species` 条目）。
- `pack.json`：包 id、版本、引擎兼容范围 `[engine_min, engine_max_exclusive)` 与所用 Schema（model library、roles、project assets、world）；按角色索引的资产；每个资产的角色/标签、体积、每个文件 SHA-256、许可、来源页、作者、来源输入（URL + SHA-256）与处理设置、生成资产的 `generated_from`；再分发结论（各许可计数、带标记的资产、被闸门排除的资产）。不写时间戳、键有序、文件原样拷贝，所以同输入同哈希。
- 再分发闸门 `assets/roles/redistribution.json`（精确 id 查表，不推断）：CC0 可入；Tripo 输出可入但标“生成资产，公开前确认条款”；混元 3D 输出不进公开包，`visibility: private` 的包可含；Codex 生成图可入并标为生成；表里没有的许可或生成器一律拒绝构建。`LICENSES.md` 由清单生成，列出需署名的资产。
- 构建：包清单 `tools/packs/<id>.pack-list.json`（`agf-pack-list/0.1`：id、版本、可见性、来源项目与选择器 `tree:`/`ground:flower`/`id:x`/`tag:x`、内置数据集 `tree-growth-presets`）。包的来源是“创作项目”，例如 `examples/packs/vegetation/`：它的锁文件在 git 里记录全部来源与处理设置，`.assets/` 不入 git，可用 `agf assets fetch --all` 重建。`base-surfaces-props`（A-MIGRATE）和 `medieval-village`（P-7b 之后）只需再写一个清单文件。
- 安装：`agf pack add <目录|pack.json|https URL>` 显式执行，先报体积，校验全部哈希，在项目锁文件 `packs` 下记 `pack:<id>@<version>`（来源、安装目录、`pack.json` 的 SHA-256、字节数）。URL 包下载到 `AGF_ASSET_CACHE/packs/`，需 `--yes`。引擎从不隐式装包。
- 解析：已装包与项目自己的导入同属现成层（`scanned`；带 `generated_from` 的包内资产归 `generated` 层），候选库名 `pack:<id>@<version>`。包目录缺失或 `pack.json` 与记录的哈希不符时，构建报告与世界诊断写明，并提示重新 `agf pack add`。
- 构建出的包放在仓库外（`code2-support/rge/packs/`），不进 git、不发布。
- 演示：`agf demo rivervale [--yes] [--out DIR]` 检查并补装示例锁文件引用的包与项目导入（需下载时不带 `--yes` 只出计划），再按解析顺序渲染三个英雄镜头。

## 9 Blender 离线工坊（BLENDER-BRIDGE，ADR-038，原 ADR-032，2026-11-25 加入）

所有者：“在 leehowpc 安装一个 blender，然后我们看看我们的引擎怎么能和 blender 深度合作”。Blender 成为 agent 的离线工坊：做引擎不做的离线工作（路径追踪参考、烘焙、资产整理），结果以文件回到引擎。

### 9.1 边界

- Blender（GPL-3.0-or-later）只作为独立进程运行。引擎经 `agf blender` 运行器和文件交互：glTF/GLB 进，EXR/PFM/PNG 与 JSON 报告出。不链接、不拷贝 Blender 代码。
- 导入 `bpy` 的脚本只在 `tools/blender-bridge/`（自带 `LICENSE` = GPL-3.0 全文，脚本有 SPDX 头）；引擎 crate 不引用它们。Blender 产出的文件归项目所有。
- `THIRD_PARTY.md` 记 Blender 为外部工具。安装记录（版本、路径、校验和、Cycles 设备）在仓库外的 `code2-support/rge/logs/blender-lpc.md`：leehowpc 上的 Blender 4.5.17 LTS 便携版，Cycles OptiX 可用 RTX 5080。

### 9.2 运行器 `agf blender`

```text
agf blender probe [--host FILE] [--blender EXE]
agf blender <job> --spec job.json [--out DIR] [--host FILE] [--blender EXE] [--project DIR] [--no-cache] [--gpu-wait S]
```

- 规范 `agf-blender-job/0.1`：`{"schema", "job", "inputs": {文件名: 路径}, "params": {...}}`。输入路径相对规范文件所在目录；任务脚本看到的是 `in/<文件名>` 与 `in/job.json`，写 `out/`，必须写 `out/report.json`。
- 主机：`--blender EXE`（本机）或主机文件（`--host`，否则 `AGF_BLENDER_HOST`）：`{"mode": "local", "blender": ...}` 或 `{"mode": "ssh", "target", "ssh_options", "blender", "work_dir", "os": "windows"|"posix"}`（ssh 模式先 scp 输入、远端运行、再 scp 回 `out/`）；也认 `AGF_BLENDER`。示例在 `tools/blender-bridge/hosts/`。在 leehowpc 计算车道里（`lpc-run.sh`，原生 Windows）运行器与 Blender 同机，用 `hosts/leehowpc-local.json`。
- 缓存：键 = sha256(运行器版本、任务名、规范化参数（键排序）、每个输入的 SHA-256、脚本 SHA-256、`Blender X.Y.Z` 版本行、设备)。目录 `AGF_BLENDER_CACHE`，否则 `AGF_ASSET_CACHE/blender`，否则用户缓存目录。命中时复制已存输出，不启动 Blender。缓存先写 `.partial` 再改名，半截结果不会被当成命中。
- GPU 礼让：设备为 GPU 时先查 `nvidia-smi`，利用率 ≥40 % 或显存 ≥60 % 视为他人在用，等待（`--gpu-wait`，默认 900 s）后放弃；Blender 以低优先级运行（Windows `BELOW_NORMAL_PRIORITY_CLASS`，posix `nice -n 10`）。
- 报告 `out/runner.json`（`agf-blender-run/0.1`）：缓存键与命中、工具与版本、脚本路径与哈希、规范哈希、输入与输出哈希、设备、主机、开始时的 GPU 状态、用时、日志尾。`out/blender.log` 是完整日志。
- 来源：`--project DIR` 把这次运行记入 `<DIR>/assets.lock.json` 的 `tool_runs["blender:<job>:<键前 12 位>"]`（工具版本、脚本与哈希、规范/输入/输出哈希、设备）。导入工具与包构建按 JSON 值改写锁文件，这一键会保留。

### 9.3 能力分级

与 §7 的图像能力同法：`agf blender probe` 报 `capability.offline_dcc = blender | none`，附 Blender 版本、GPU 状态、可用与计划中的任务。`none`（没配主机或连不上）时，需要 Blender 的步骤不静默跳过，也不用别的东西冒充：告诉用户这一步需要 Blender 主机，该产物保持“待补”。agent 规划前先查这一项，不按名字猜。

### 9.4 任务 `reference-render`（路径追踪参考）

`agf blender reference-render --spec tools/blender-bridge/specs/hero_castle.reference-render.json --host tools/blender-bridge/hosts/leehowpc-local.json --out DIR`

1. 引擎侧：`agf scene-gate --world W --only C --calibrate on --blender-export DIR/engine/export ...`。在该镜头的光照 rig、LOD 和散布都解好之后导出（`crates/agf-client/src/blender_export.rs`）：
   - `scene.glb`：所有网格实例与 PBR 材质（底色 × 实例色、粗糙度、金属度、法线贴图、alpha 模式）、方块形状、地形（作者网格、分块高度场、远景环；逐顶点反照率取各扫描地形层的平均色，按层权重、坡度岩石规则混合）、水面。
   - `view.json`（`agf-blender-view/0.1`）：相机、太阳（方向、照度、颜色、引擎辐亮度 = lux/10000）、天空参数、本镜头曝光链（自动曝光因子、偏置、后处理 exposure、LUT）、校准球位置、导出清单。清单逐项写明**没导出**的东西：草、impostor、蒙皮网格、体积云、大气透视、贴花/风化/地形贴图细节。
   - `engine_linear.pfm` 与 `engine_linear_noshadow.pfm`：引擎自己的帧，取后处理校准探针（色调映射前，已乘全部曝光），合并两次 8 位捕获（0.25 与 1/32 两档）；后者关掉阳光阴影图。
2. Blender 侧（`jobs/reference-render.py`，Cycles）：
   - 导入 GLB，地形材质接顶点色。
   - 相机按垂直视场角放置。
   - 太阳灯强度 = 引擎直射辐亮度，角径 0.545°。
   - 天空用 Nishita 物理天空，去掉其日盘。天空强度按“它自己的日盘在朝阳平面上的照度 = 引擎主光照度”缩放，所以天空与太阳的比例是物理的。Nishita 的方位约定不靠假设：用带红/绿标记的全景小图实测，再验证。
   - 主渲染输出辐亮度、深度、法线（换回引擎轴）、漫反射色。另做一次只有太阳、零反弹的直接漫反射（用于阴影形状），一次带灰/白校准球的渲染（读主辅光比，规则同引擎 lighting_lint：亮面 n·l > 0.7，暗面 n·l < -0.25，去掉掠射边缘）。
3. 比较（`crates/agf-client/src/blender_compare.rs`）：两边都用同一条 CPU 色调路径（`agf_render::tone::display`，不含泛光与暗角）。
   - 线性域：Cycles 辐亮度乘引擎曝光链。
   - 掩膜都取自 Cycles 几何通道：天空、构图主体框、朝阳面。
   - 亮度表：画面中位数与 p5、主体中位数与 p95/p25、天空中位数与 p99 高光、天空饱和度、线性中位数、灰球主辅光比。
   - 阴影形状：引擎按开/关阴影图比值 < 0.6，Cycles 按太阳直射 / (k·n·l) < 0.5，给出 IoU 与各自独有比例，`shadow_masks.png` 上色显示。
   - 逐像素 EV 差图 `diff_ev.png`：蓝 = 引擎更暗，红 = 引擎更亮，±2 EV 饱和。附按区域的中位数。
   - 为了同类比较，引擎帧按规范关掉草（`--skip 8`）和体积云（`specs/clouds-off.json`）；大气透视无法单独关，在报告里记为差异来源。

### 9.5 版本固定、安装与验证

- **唯一版本设置**：`tools/blender-bridge/blender.json`（`agf-blender-pin/0.1`）写工坊用的 Blender 版本和 Windows 安装布局（`E:\\rge\\tools\\blender-{version}-windows-x64\\blender.exe`）。主机文件可以不写 `blender`，路径由它推出。
- 运行器每次先读 `blender --version`。版本与固定的不同就拒绝运行，除非加 `--any-version`（只给安装验证用）。版本号与构建哈希写进 `runner.json` 的 `tool`，并写进锁文件 `tool_runs` 的 `tool_version` / `tool_build_hash`。
- **安装**：`agf blender install --zip blender-X.Y.Z-windows-x64.zip --sha256 blender-X.Y.Z.sha256 [--dest DIR] [--spec specs/install-verify.json]`。
  - 运行器不下载：下载要在计量网络上先经所有者批准。
  - 按官方 `.sha256` 清单校验 zip，解到固定版本旁边，从不覆盖。
  - 核对新 `blender --version`，再用新版本跑 `install-verify` 任务。
  - 通过后改 `blender.json` 的 `version` 就切换过去。
- **`install-verify` 任务**（`jobs/install-verify.py`）：
  - 对每个蒙皮资产（规范里是双足飞龙 wyvern 与战士 fighter，`.assets/blender-verify/`，不入 git）做 glTF 导入→导出往返，按 glTF 文件比较：关节名与父子、逆绑定矩阵与静止姿势（相对误差 ≤1e-3）、逐顶点权重（按位置最近邻配对，L1 ≤0.02 的比例 ≥99.9 %）、材质（系数、贴图槽、alpha 模式）。
  - 再渲染一帧 Cycles，必须真的用上 OptiX 且画面不空。
  - 任何一项不过，`report.json` 的 `ok` 为 false，并写明是哪一项。
- **脚本跨版本**：4.5 与 5.x API 有差异时改脚本，不把版本退回去。已处理两处：
  - 多层 EXR 与视频输出：5.x 用 `media_type`，4.x 用 `file_format`。
  - 单次散射物理天空：4.x 叫 `NISHITA`，后续版本改名。

### 9.6 写新任务（给其他 worker）

- 一个任务 = `tools/blender-bridge/jobs/<job>.py` 一个文件（GPL 头，只用 `bpy` 与 Blender 自带的 numpy/OpenImageIO）。
- 读 `--spec in/job.json`：`params` 原样来自规范，`inputs` 是文件名或目录名，相对 `in/`。目录输入按内容哈希（排序后的“相对路径 + 文件哈希”）。
- 写 `--out`，必须写 `out/report.json`，`ok` 表示任务自己的检查是否通过。
- 失败时以非零退出（`sys.exit(3)`）并打印 traceback。运行器把完整日志存在 `out/blender.log`，失败时报日志尾。
- 不在脚本里下载、不写 `out/` 以外的地方、不开窗口。设备参数 `device: GPU|CPU`：GPU 任务受运行器的 GPU 礼让约束，并在 lpc 车道的 GPU 锁内运行。
- 产物要进引擎时，走与其他来源相同的闸门（导入工具的角色要求校验、包的再分发闸门），不另开后门。

### 9.7 小工具任务

- `turntable`：任意资产（glTF/GLB/FBX/OBJ）在中性光下拍 N 个环绕视角加顶视、正视，拼成一张 `sheet.png`，供 agent 目视判断。报告附尺寸（米）、三角形数、材质与贴图清单。中性光 = 均匀灰天空 + 一盏柔和主光，AgX 视图。
- `encode-video`：图像序列（目录输入）用 Blender 自带的 FFmpeg 编成 H.264 MP4。`agf capture` 在 PATH 上找不到 `ffmpeg`/`ffmpeg.exe` 时自动调用它；连 Blender 也没有时，报告写明“需要任务 encode-video（offline_dcc = none）”，只留帧。

- `arch-kit`（BLENDER-ARCH）：按 `agf arch assemble --needs` 的清单生成建筑件（墙模块、塔基、塔身段、塔顶、屋顶），共享材质按方案的世界尺寸投影（纹素密度一致），每件出 LOD0–2 与碰撞代理 GLB，写模型库清单、`kit.json` 与报告（三角形、实测纹素密度、石材在该尺寸下的砌层高）。几何在 `jobs/lib_arch.py`，以引擎坐标构建。见 docs/04 §11.3d。

### 9.8 计划中的任务（尚未实现）

运行器的 `planned` 列表，按需逐个加脚本，不预先做：

- `retarget-bake`：动作重定向并烘焙到我们的骨架映射。
- `asset-prep`：导入资产的清理、比例/轴向、UV、LOD 预处理。
- `pose-author`：在 Blender 里摆姿势或关键帧，导出 glTF。
- `scene-round-trip`：引擎场景 → Blender 编辑 → 回写世界数据。
- `generators`：几何节点类程序化生成器。
- `light-bake`：光照/AO 烘焙到贴图，或作为探针参考。
