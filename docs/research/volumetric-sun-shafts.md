# 太阳体积光：实现前调研

**目标。** 在低密度介质中显示树冠与城堡实际遮挡形成的光束，不把现有距离雾调亮来假造光柱。按[采用优先 ADR-034](../07-decisions-sources.md#8-采用优先决策表adr-034)对照现成算法；不引入整套引擎，不移植上游代码。

| 一手实现 | 确认的做法 | 对 AGF 世界空间原型的取舍 |
| --- | --- | --- |
| [Bevy v0.18.1 WGSL](https://raw.githubusercontent.com/bevyengine/bevy/v0.18.1/crates/bevy_pbr/src/volumetric_fog/volumetric_fog.wgsl)（[MIT](https://github.com/bevyengine/bevy/blob/v0.18.1/LICENSE-MIT) / [Apache-2.0](https://github.com/bevyengine/bevy/blob/v0.18.1/LICENSE-APACHE)） | 用雾体边界及场景深度确定步进区间；每个世界坐标样本重查太阳级联阴影；沿视线累积入散射与衰减。 | 采用同一算法结构，保留 AGF 自己的深度和阴影约定。原型只有太阳和一层可控介质，不需要 Bevy 的雾体实体、聚簇局部灯或三维密度贴图。 |
| [Godot Forward+ 体积雾 shader](https://raw.githubusercontent.com/godotengine/godot/master/servers/rendering/renderer_rd/shaders/environment/volumetric_fog_process.glsl#L367)（[MIT](https://github.com/godotengine/godot/blob/master/LICENSE.txt)） | 在视锥体素内计算密度和散射；从方向光阴影 atlas 求可见度，Henyey–Greenstein 项控制方向性；[沿 Z 积分并写入三维 fog map](https://raw.githubusercontent.com/godotengine/godot/master/servers/rendering/renderer_rd/shaders/environment/volumetric_fog_process.glsl#L754)。 | 证实可见度应在介质内求值而非直接复用表面阴影。暂不引入三维存储、注光及重投影；若实测逐像素步进成本过高、或多个雾体/灯需要共享注光，再评估 froxel。 |

**本地接法。** [现有光照 shader](../../crates/agf-render/src/lighting.wgsl)已拥有太阳方向和颜色、四级阴影矩阵、深度数组及比较采样器；现有表面阴影还含法线偏移与多次 PCSS 查询。这些表面专用操作不适用于每个介质样本：体积样本没有法线，按其位置选择级联，使用一次比较采样及与阴影覆盖对应的边界处理即可。以有限距离/高度限制积分，且遇到可见场景深度就停止；每段按 Beer 透射率和正向散射累积，在线性 HDR 合成 `T × 场景颜色 + 累积入散射`，之后才做曝光和色调映射。保持低光学厚度，不加大面积环境雾；旧场景显式绕过体积路径。现有大气空气透视和体积云不是地物遮挡驱动的太阳雾，不拿它们替代本功能。

**验收。** 先做 `concept_castle` 的 480p PNG，同一机、后端、机位、1014 光照下对照关闭/开启；看光束与树冠及塔的遮挡是否一致、近景和城堡是否仍清晰、是否出现条带或边缘漏光。若 1014 几何方向不适合，用单独镜头光照变体做同机位对照，不改默认光。固定八相机关闭效果时须各自为 0 个变化像素。本文给出设计和判据，不代表任何画面已经渲染或审查。

## 旧分支世界空间原型与移植边界

- 核查协调方案 `claude/showcase-fx@2c7ffce4` §2：LIGHT‑2 `2a12512f` 的雾诊断和早晚预设不查询体积样本阴影，D‑6 `d8940e3c` 主要改远山/天色，CLOUDS `01c47e19` 改云自身结构/自阴影；不移植这些分支。实际复用 HEAD 的阴影贴图、级联选择约定、可选的云透射值和云合成的固定管线混合方式。
- 使用主 pass 透视深度（[WGSL 深度纹理](https://www.w3.org/TR/WGSL/#depth-texture-types)、[WebGPU multisample 约束](https://www.w3.org/TR/webgpu/#texture-creation)）；1× 按原深度表面截止，4× 取最近覆盖样本，宁可少算薄边的雾也不让背景光透过轮廓。透明且不写深度的物体不终止积分；没有新深度衰减或对现有空气透视介质的重参数化。局地介质是独立的有界薄层，非在行星大气上重复积分同一个介质。
- 首轮逐输出级场景像素步进（TAA 启用时是内部渲染分辨率），8–64 步按数据配置，不做跨帧历史或模糊上采样。若测到不足，应先量出 480p 局部遮挡与质量，再考虑按深度上采样的半分辨率版本；不凭此设计宣称性能。
- 初始 1014 候选不改变太阳与背景；理论初值在 145 m 全程维持基准密度时，透射率下界约 `exp(-0.0015 × 145) = 0.80`，实际在高处／边界淡出或较近几何前会更高。可见性与饱和度仍需实际 PNG 判定；只有 1014 等机位实拍确认光束不足，才另制侧逆光变体。

## C1 接续：先复用，再接线（0001b）

- 基线为 `835994c4`。协调方案锁定 `claude/showcase-fx@2c7ffce4` 的 `docs/handoff/showcase-fx-plan.md` §2–4。C1 上 `lighting.wgsl` 已有 `shadow_at` 与云阴影透射采样：优先复用这一套，不移植三个候选分支的整套大气或光照改动。开云时，`replace_clouds:false` 和薄雾只是场景输入；表面云影不能代替介质中的光束。
- 旧分支 `ddcf27e5` 已有可移植的 v2 原型：`crates/agf-render/src/sun_shafts.wgsl` 的深度重建、阴影比较与积分，`crates/agf-render/tests/sun_shafts_gpu.rs` 的深度、遮挡与关闭对照，以及 `examples/worlds/showcase-v6-sun-shafts.world.json` 的启用覆盖。不要照搬旧 `lib.rs` 或旧注册逻辑；这三项是移植输入，不是 C1 的实现或验证证据。
- 后续工单指定 v1 先走屏幕空间。[GPU Gems 3 §13](https://developer.nvidia.com/gpugems/gpugems3/part-ii-light-and-shadows/chapter-13-volumetric-light-scattering-post-process) 的遮挡遮罩和径向采样适合作为小成本近似，不会恢复视口外的遮挡；太阳出画时可沿投影方向继续采样，越界部分衰减，不能把边缘钳制为一道亮边。v2 再复用上述原型的世界空间可见度与深度截止；[Frostbite 的体积光实现](https://advances.realtimerendering.com/s2015/index.html) 表明可在介质中求光的可见度再沿视线积分，不必为本镜头一并引入三维体素网格。两种方案用相同镜头和灯各自对照，不把 v1 的径向遮罩判为真实世界空间遮挡。
- 未来 C1 引擎接线只在注册表末尾追加新 shader/pipeline；热编辑和冷启动需产生相同像素。新增世界字段默认关，C1 世界差异分类不得返回 NoOp；固定八机位关闭时每机位须为 0 个变化像素。实际接线、场景数据移植和 480p 取证留给后续工单。

## C1 原型移植（0001c）

- 把 v2 的世界空间算法独立接回 C1，不拿旧渲染入口覆盖已有热加载或绑定注册。阴影和云透射读 C1 光照组；一个注册模块含 1×/4× 两个片段入口，它们只访问各自静态引用的深度绑定，符合 [WGSL 资源接口](https://www.w3.org/TR/WGSL/#resource-interface) 和 [WebGPU 管线入口验证](https://www.w3.org/TR/webgpu/#validating-gpuprogrammablestage)。像素散射与深度裁剪共享。v1 的屏幕空间效果还未实现，本次 v2 不跳过后续顺序。
- C1 目前在按 `atmosphere` 粒度比较世界描述；新增字段已用测试覆盖非 NoOp。该版本沿用既有环境重设路径，未修改 `world_hot.rs`。世界字段分级及世界热编辑/冷启动的集成门禁待 ARCH-M1-C1 后确认；本次 shader 热编辑/冷启动测试不等同于这项门禁。
- [showcase 1014 场景原件](../../examples/worlds/showcase-v6.world.json)保持原样；`c02768a4` 的初始体积光覆盖只增加自身字段。C1 目前不识别原件中的地面覆盖、模型库列表、道具线、天气材质族，以及部分相机布景、画面风格和天空亮度字段。未删除这些字段、放宽校验或引入另一分支的引擎。原件留作数据移植输入，待场景栈具备实际能力后再评估同机 480p 结果。

## 0002：屏幕空间 v1 与两套同机位对照

- 依据 [GPU Gems 3 §13](https://developer.nvidia.com/gpugems/gpugems3/part-ii-light-and-shadows/chapter-13-volumetric-light-scattering-post-process) 做径向散射近似：投影方向光后沿径向累加光源遮罩，使用不透明深度做遮罩，按采样距离衰减。屏外仍向真实投影采样，越界贡献为零；太阳在相机背面时不合成。云的遮罩复用云底交点对应的太阳柱透射图，**不是**相机射线穿云积分。当前像素的深度限制近处薄雾的光程，MSAA 使用最近样本。与 [Frostbite 体积光](https://advances.realtimerendering.com/s2015/index.html) 的空间可见度不同，v1 无法重建画面外遮挡；已有世界空间原型保留为另一方法。
- v1 进入 0001c 已追加在末尾的 `SunShafts` 后处理通道，复用同一 1×/4× 管线、注册模块和热更入口；没有再增加一层后处理、改已有注册表或改世界热更逻辑。旧数据没有 `sun_shafts` 则仍关闭，已有原型数据省略 `method` 仍走世界空间。仅在 v1 显式启用时进入径向采样。
- [共用试镜云层](../../examples/worlds/showcase-v6-shaft-clouds.world.json)保留 HDRI 和 1014 的灯架，显式 `replace_clouds:false`。云层高 150–225 m、40% 覆盖，固定无风以让 A/B 保持同一云相。用 106 的视线与 1014 的太阳方向投到云底，在粗略天气噪声排名上选择 seed 65；估计城堡瞄点太阳柱排名 0.49，左谷横向五点 0.73、0.82、0.46、0.17、0.21（云覆盖阈值 0.60）。这只检验候选云隙布置，未测三维云密度、真实透射或最终可见光束。局部介质约从 14 m 高度衰减，视线距离限 145 m，最大光学厚度约 0.19；不是全局加雾。
- 106 下，原件 1014 的太阳朝向与镜头前方的点积约 −0.32，径向 v1 无有效正向投影。因此 1014 用世界空间原型做 [关](../../examples/worlds/showcase-v6-shaft-clouds.world.json)／[开](../../examples/worlds/showcase-v6-sun-shafts.world.json)；获批的独立侧逆光灯架用 v1 [关](../../examples/worlds/showcase-v6-shafts-side-back-off.world.json)／[开](../../examples/worlds/showcase-v6-shafts-side-back.world.json)。后者仅变灯架角度及方法，预测光源归一化画面位置约 (0.23, 0.27)，左上参考；没有改默认 1014 或任何机位。判定算法应比较每组内的开与关，不用不同灯之间的像素差冒充散射验证。
- 四份覆盖的新增字段通过静态 Schema 校验；完整解析后都仍继承 showcase 原件的同一 12 处 C1 合同错误。完整场景渲染 `blocked`，在兼容底座及真实资产就绪前不提交已知会失败的试镜。不使用旧引擎，也不删场景字段换取渲染。同一提交的 CPU、GPU 请求在交接后提交；8 机位 feature-off 对照仍由独立工单执行。

## Bevy v0.20.1 `volumetric_fog` 移植与远距云隙接力（`fx-godrays-volfog`）

- **橡树验证 v2 全画洗灰根因**：
  1. `oak_shaft_proof` 在距离 16 m 的橡树后线性步进至 80 m，80% 样本落在无树冠遮挡的开阔空气中，且旧版 `sun_shafts.wgsl` 缺乏 `FogVolume` 6 平面 AABB 裁切与光程自衰减（`exp(-sigma_t * bounding_radius)`），叠加宽相位（`g = 0.55`）后整片背景线性入散射达 `[0.324, 0.201, 0.100]`，洗灰城堡而淹没树冠缝隙对比。
  2. 旧版 CSM 查询存在结构缺陷：用欧氏距离 `t` 而非相机视空间 Z 选择级联；越界级联直接返回 `1.0`（全亮）而非回退粗级联后越界归零；缺少沿太阳方向的 `shadow_depth_bias`；等距步进在近处 0–18 m 级联采样不足。
  3. 屏幕空间 `shaft_radial_mask` 在无云影时对整个天空半球返回 `1.0`，未收束至日轮光晕锥，且缺少 IGN 抖动。
  4. `crates/agf-render/src/lib.rs` 存在深度存储缺陷：开启 `valley_fog` 而关闭 `sun_shafts` 时主 pass 丢弃了 `targets.depth`。
- **移植与扩展实现**：
  - 按 [THIRD_PARTY.md](../../THIRD_PARTY.md) 记录的 MIT/Apache-2.0 许可移植 Bevy v0.20.1 `bevy_pbr::volumetric_fog` 至 [sun_shafts.rs](../../crates/agf-render/src/sun_shafts.rs) 与 [sun_shafts.wgsl](../../crates/agf-render/src/sun_shafts.wgsl)：6 平面世界空间 `FogVolume` AABB 裁切、视空间 Z 级联选择与粗级联回退（无云影时越界归零，日侧近平面前 `ndc.z < 0` 判为无遮挡 `1.0`）、Beer–Lambert 消光与入散射自衰减、Henyey–Greenstein 相位（`g ∈ [-0.95, 0.95]`）、近场聚焦步长（`near_focus`）与 IGN 抖动、以及四种诊断视图（`visibility` / `occlusion_mask` / `cascade` / `inscatter`）。
  - 对齐美术目标参考 `claude/showcase-fx@b7f22e84`（[0002 目标参考图](../showcase-fx/showcase-fx-0002-target-reference.jpg) 中左上云隙斜射入左侧远山前谷雾的光束）：在开启云影（`clouds.shadows`）时，允许体积步进突破 `SHADOW_DISTANCE = 150 m`（`max_distance_m` 上限扩至 `4000 m`），在 Cascade 3 末尾平滑过渡至云影贴图 `shaft_cloud_vis()` 体步进（`Cascade` 调试视图以青色标示）；关闭云影时仍严格限制在 CSM 覆盖内并保持越界归零。
  - 修复屏幕空间 `shaft_radial_mask` 日轮光晕锥收束与 IGN 抖动，并修复 `lib.rs` 的深度存储条件；默认启用半分辨率 IGN 抖动步进 + 3×3 跨双边滤波 + 2×2 深度感知双边上采样（默认 `sun_shafts.resolution = "half"`、`steps = 32`，可选 `"full"`），在关闭时域抗锯齿时单帧将 16 步体积颗粒降低 4.1×（`2.61 → 0.64`）、将 Cell 8 孤立白点清零（`30 → 0`）并保持右侧云层无缝衔接至地平线，开启时域抗锯齿时因无体渲染历史而零鬼影（镜头摇移 vs 冷启动 `mean_abs = 1.10`）。
  - **受保护文件改动**：相对 `origin/claude/realism-2`（`7480e123`）修改 2 个受保护文件：`crates/agf-render/src/shader_hot.rs`（`+33/-1`，末尾只增 `ShaderUnit::SunShafts` 及全部 8 个入口；R1 `cold_source` 待合入 `realism-2` 后接入）与 `crates/agf-client/src/world_hot.rs`（`+200/-3`，按 R2 将 `valley_fog` 与 `sun_shafts` 全部 30 个字段显式分级为 `TerrainCached` / `UniformOnly` 并纳入 `c1_world_diff_gate`）。其余受保护文件零改动。
- **实测门禁与 RTX 5080 性能**：见 [fx-godrays-volfog 取证目录](renders/fx-godrays-volfog/README.md)（`leehowpc / DX12`，默认 `half` 32/48/64 步耗时：**1080p `0.247 / 0.340 / 0.431 ms`**、**4K `0.940 / 1.278 / 1.616 ms`**，较 `full` 64 步提速 **3.3×–5.9×**；`volfog_hot_gpu` 1×/4× MSAA 冷热像素 SHA-256 全一致；`shader_hot`/`sun_shafts`/`c1_world_diff_gate` 与 `luau-analyze` 全过；默认关闭 8/8 机位 0 变化像素）。
