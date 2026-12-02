# `fx-godrays-volfog` 引擎修复、去噪性能与门禁取证（Bevy v0.20.1 VolumetricFog 移植）

- **主机 / 后端**：`leehowpc`（Windows 11, NVIDIA GeForce RTX 5080, 驱动 `621.40`）/ `DX12`
- **基座**：`origin/claude/realism-2`（`7480e123`）
- **受测引擎提交**：`16f009b2`（在 `ffae2406` 基础上将默认步数调整为 `half / 32`，并修复 Cell 2 右侧测试云层 `6 km` 提前截断导致的水平亮断层）
- **美术目标参考**：机位 106，`claude/showcase-fx@b7f22e84` 的 0002 概念图（1942×809）。仅用于目检构图，不是引擎回片或像素基线。
- **摘要与哈希**：[summary.json](summary.json)

机位 106 审图看三处：左上树冠右侧的云隙是光束起点；数道柔边光束斜向右下，在左侧远山前的薄雾中渐隐；中心主城堡和右侧风车保持清楚，不被光束盖住。原图留在源提交，无需把该分支并入本车道即可查看：

```sh
git show b7f22e84:docs/research/showcase-fx/showcase-fx-0002-target-reference.jpg > /tmp/showcase-fx-0002-target-reference.jpg
```

## 1. 受保护文件修改清单（相对基座 `7480e123`，修正初版误报）

> 初版文档曾误写“未修改 `shader_hot.rs`”，现已更正。相对 `origin/claude/realism-2`（`7480e123`），本分支共修改 **2 个**受保护文件，其余受保护文件均为 **0 行改动**：

| 受保护文件 | 相对 `7480e123` 变更 | 原因与合规说明 |
| --- | --- | --- |
| `crates/agf-render/src/shader_hot.rs` | `+33 / -1` | 末尾只增注册 `ShaderUnit::SunShafts`（继承自 `fx-godrays-c1`），并在加入半分辨率双边管线后将 `required_entries` 扩至全部 8 个入口（`shaft_vs`、`shaft_fs`、`shaft_msaa_fs`、`shaft_half_fs`、`shaft_half_msaa_fs`、`shaft_bilateral_fs`、`shaft_upsample_fs`、`shaft_upsample_msaa_fs`）。`020` 作业验证 `all_units_compose_and_validate_with_naga` 通过。**R1（`cold_source` 单源编译）按 15:05Z 评审要求延后至 `cold_source` 合入 `origin/claude/realism-2` 后执行。** |
| `crates/agf-client/src/world_hot.rs` | `+200 / -3` | 按重构评审 **R2** 显式分级 `atmosphere.valley_fog` 与 `atmosphere.scattering.sun_shafts`：结构/开关/管线参数（`valley_fog.enabled` 与 `sun_shafts.{enabled,method,steps,resolution,debug_view}`）归入 `RebuildTier::TerrainCached`；其余 24 个纯数值参数归入 `RebuildTier::UniformOnly`。全部 30 个字段纳入 `c1_world_diff_gate` 的 `≠ NoOp` 覆盖（`020` 通过）。 |
| `crates/rge-script/**`、`crates/agf-client/src/play/script_bridge.rs`、`crates/agf-client/src/resident_session.rs`、`Cargo.toml`、`Cargo.lock`、`.cargo/**`、`tools/build-baseline/**`、`scripts/types/rge.d.luau` | `0 / 0` | 零改动。 |

## 2. 去噪、云层连续性与时域稳定对照（项 2 + 项 (c)）

[去噪与零鬼影 6 格实拍对照](grain-ghosting-before-after.jpg)（作业 `20261127-113323-23035-fx-godrays-volfog-3b6667`，`sun_shafts_gpu::bevy_volumetric_fog_cloud_gaps_project_slanted_shafts_beyond_csm`，`16f009b2`，默认 `half / 32` 步，1× 与 4× MSAA 均通过）：

- **实现方案**：默认启用半分辨率体渲染链路（`sun_shafts.resolution = "half"`、`steps = 32`）：半分辨率 MRT 步进（2×2 min 深度 + 线性视图深度 `R32Float` + 半分辨率像素间距 IGN 抖动）→ 3×3 深度感知跨双边滤波（天空与几何间权重为 `0`，消除跨边界渗漏）→ 全分辨率 2×2 双边上采样（附最近深度回退，并在同一通道合成 `valley_fog`）。体渲染全程无帧间历史，开启时域抗锯齿（Temporal/TAA ON）时零鬼影。
- **项 (c) Cell 2 右侧云层水平亮断层定位与修复**（[Cell 2 云层截断前后对照与右侧地平线放大](cell2-cloud-truncation-before-after.jpg)）：
  - **结论**：Cell 2 的右侧云层截断来自测试单元自身配置的 `max_distance_m = 6 km`，并非引擎缺陷。
  - **根因**：`ffae2406` 在 `sun_shafts_gpu.rs` 测试云层中将 `max_distance_m` 设为 `6_000 m`，导致 `clouds.wgsl` 在仰角 `~2.0°`（屏幕行 `y = 67..69`）处提前截断云层步进，露出下方较亮的蓝灰天际带（右侧近地平线 `y = 66..78` 的 `max(B - R)` 骤跳至 **`+19.6`**），形成扇贝状水平亮断层。
  - **修复**：不修改 `clouds.wgsl`（保持 8 机位默认关闭 0 px 与单引擎切片边界），在 `sun_shafts_gpu.rs` 将测试云层恢复为默认 `max_distance_m = 80_000 m`（超过 `0°` 地平线壳层出口 `~66.7 km`，全视口零截断），配 `march_steps = 256`、`shape_scale_m = 420 m`、`density = 0.030`、`detail_strength = 0.0`。右侧近地平线 `max(B - R)` 从 **`+19.6` 降至 `-1.14`**，云层无缝延展至地平线且保持 `0` 孤立白点。
- **6 格目检说明**：
  1. **Cell 8 BEFORE（Temporal OFF，旧全分辨率 + 未优化低云）**：上半天空云层可见明显孤立白点噪点（30 个孤立白点，`grain = 1.87`），底部为远距斜射云隙光束。
  2. **Cell 8 AFTER（Temporal OFF，默认 `half / 32` + 双边滤波 + `80 km` 无截断云层）**：上半天空平滑无白点（孤立白点降至 **0**，`grain 1.87 → 0.89`），右侧云层连续延展至地平线无水平亮断层（`max(B - R) = -1.14`），左半远距云隙斜射光束清晰连贯。
  3. **VolFog 16-step RAW（Temporal OFF，`jitter = 1.0`，纯体积光未滤波）**：16 步 IGN 抖动在蓝天中呈可见高频斜向颗粒（`grain = 2.61`）。
  4. **VolFog 16-step BILATERAL（Temporal OFF，`jitter = 1.0`，半分辨率双边 + 深度上采样）**：同 16 步参数下光束平滑自然，颗粒度下降 **4.1×**（`grain 2.61 → 0.64`）。
  5. **Temporal ON — 镜头右摇后（WGSL TAA 启用，`yaw = π → π + 0.25 rad`）**：大角度镜头转动后云层与斜射光束边缘锐利，无拖尾或双影。
  6. **Cold Start — 同目标机位（无历史参考帧）**：与左图 Temporal ON 转动帧几乎完全重合（整帧 `mean_abs = 1.101 / 255`，**0 鬼影**）。

## 3. RTX 5080（DX12）1080p 与 4K 体积雾 GPU 耗时实测

作业 `20261127-104458-71241-fx-godrays-volfog-3b6667`（`volfog_gpu_perf_1080p_and_4k`，使用硬件 DX12 `TIMESTAMP_QUERY` 通道计时器 `PassProfiler`，全视口室外 CSM + 云层最坏覆盖场景，1× MSAA，连续 5 帧取中位数）：

| 分辨率 | 模式（`resolution`） | 步数（`steps`） | March (ms) | Bilateral (ms) | Upsample (ms) | **VolFog 合计 (ms)** | 整帧 GPU Span (ms) | 相对 Full-64 加速 |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **1080p** (`1920×1080`) | `half`（默认，半分辨率双边） | 32 | 0.204 | 0.013 | 0.029 | **0.247** | 1.372 | 5.7× |
| **1080p** (`1920×1080`) | `half`（默认，半分辨率双边） | 48 | 0.297 | 0.013 | 0.029 | **0.340** | 1.452 | 4.2× |
| **1080p** (`1920×1080`) | `half`（默认，半分辨率双边） | 64 | 0.389 | 0.013 | 0.029 | **0.431** | 1.531 | 3.3× |
| **1080p** (`1920×1080`) | `full`（全分辨率直算） | 64 | 1.413 | 0.000 | 0.000 | **1.413** | 2.553 | 1.0× |
| **4K** (`3840×2160`) | `half`（默认，半分辨率双边） | 32 | 0.750 | 0.045 | 0.145 | **0.940** | 4.333 | 5.9× |
| **4K** (`3840×2160`) | `half`（默认，半分辨率双边） | 48 | 1.091 | 0.045 | 0.141 | **1.278** | 4.671 | 4.4× |
| **4K** (`3840×2160`) | `half`（默认，半分辨率双边） | 64 | 1.430 | 0.045 | 0.140 | **1.616** | 5.022 | 3.4× |
| **4K** (`3840×2160`) | `full`（全分辨率直算） | 64 | 5.562 | 0.000 | 0.000 | **5.562** | 8.985 | 1.0× |

> 已按 16:25Z 评审结论将引擎默认配置设为 **`resolution = "half"`、`steps = 32`**（1080p **0.247 ms**，4K **0.940 ms**）。

## 4. GPU 体积雾与调试视图实拍（12 宫格，已更新 Cell 8–12）

[GPU 调试视图拼图](gpu-debug-sheet.jpg)（Cell 1–7 源自 `011` `20261127-093734-19369`，Cell 8–11 源自 `021` `20261127-113323-23035`，Cell 12 汇总 RTX 5080 实测与默认 `half / 32`；1×/4× MSAA 及 WGSL 热改冷启动均通过）：

1. **Canopy CSM OFF**：均匀深蓝底色，无散射雾。
2. **Canopy CSM ON（Bevy VolFog + FogVolume AABB）**：三条顶板间透出两道清晰的暖色垂直光柱，阴影区暗沉分离，右侧 AABB 之外完全保持原始底色（0 漏雾）。
3. **Canopy Debug Visibility**：体积内呈现明暗交替的灰阶垂直光带与纯黑阴影带，右侧体积外为深蓝灰未命中标记。
4. **Canopy Debug Occlusion Mask**：受光缝隙为亮绿、遮挡板下为深红，边缘带平滑黄边，右侧体积外为深蓝灰。
5. **Canopy Debug Inscatter**：纯黑背景上仅保留两道孤立暖色光柱，右侧体积外为严格纯黑 `[0, 0, 0]`。
6. **Canopy Debug Cascade**：有界测试场景体积内为红色（Cascade 0），右侧体积外为深蓝灰。
7. **Screen-Space Corona + Depth Mask**：中上部太阳光晕径向衰减平滑，前景矩形遮挡体切出锐利纯黑剪影，底部远角渐黑。
8. **Cloud Gaps >150m ON（半分辨率双边去噪）**：室外天空与体积云层下方，可见从左上云隙向右下斜射至地平线的多道清晰光束，上半云层零孤立白点，右侧无洗灰。
9. **Cloud Gaps Debug Visibility**：远距左谷 `FogVolume`（`z ∈ [-900, -200]`，超出 150 m CSM 范围）内可见左上至右下斜向明暗云隙光带，右侧与地平线下方清晰裁止。
10. **Cloud Gaps Debug Inscatter**：纯黑底上仅显示左上向右下斜射的暖色云隙光束，右侧体积外严格纯黑 `[0, 0, 0]`。
11. **Cloud Gaps Debug Cascade**：远距左谷 `FogVolume` 内为青色（索引 4，表示超越 CSM 后平滑接力至云影体步进），体积外为深蓝灰。
12. **RTX 5080 1080p/4K 性能摘要**：与第 3 节完全对应。

## 5. `world_hot` 热改与冷启动 GPU 逐像素一致（R2）及 CPU/Naga 门禁

- **`019`（`ffae2406`，`cargo test -p agf-client --test volfog_hot_gpu`，作业 `20261127-105242-82505`，DX12，2/2 PASS）**：
  - `valley_fog_hot_edit_and_toggle_match_cold_start`（1× 与 4× MSAA）：通过 `ResidentSession` 对 `atmosphere.valley_fog` 执行 OFF→ON（`terrain_cached`）、数值热改（`uniform_only`）、ON→OFF（`terrain_cached`），每步渲染像素与对应冷启动像素 **SHA-256 逐字节一致**。
  - `sun_shafts_hot_edit_and_toggle_match_cold_start`（1× 与 4× MSAA）：通过 `ResidentSession` 对 `atmosphere.scattering.sun_shafts` 执行 OFF→ON（`terrain_cached`）、数值热改（`uniform_only`）、结构热改 `steps`+`resolution`（`terrain_cached`）、ON→OFF（`terrain_cached`），每步渲染像素与对应冷启动像素 **SHA-256 逐字节一致**。
- **`020`（`ffae2406`，`leehowpc`，3/3 阶段全过，`exit 0`）**：
  - `shader_hot`（`20261127-110346-63201`）：3/3 PASS，覆盖全部 8 个 `SunShafts` WGSL 入口的 Naga 编译与依赖图校验。
  - `sun_shafts`（`20261127-110615-3845`）：`agf-assets` 1/1 + `agf-client` 2/2 + `agf-render` 3/3 全部通过。
  - `c1_world_diff_gate`（`20261127-110735-26550`）：1/1 PASS，全部 30 个 `valley_fog` / `sun_shafts` 字段均验证 `≠ NoOp` 与目标档位。

## 6. 默认关闭 8 机位逐像素对照（`aba50cde` vs `7480e123`）

**通过：8/8 机位 0 变化像素（`max_abs = 0`，原始无损 PNG 的 SHA-256 逐张一致）。** 基座与候选均在 `leehowpc / DX12` 的同一不含私有资产隔离工作树（`pixel_twin_assets_absent: true`）以 640×480、1× MSAA 渲染。后续 `33aeab6c..ffae2406` 未改动 `crates/agf-render/src/lib.rs` 中默认关闭的短路跳过条件（`if shafts_on || valley_on` 为假时完全跳过 `SunShaftsPass::encode`），且 `019` 已在 `ffae2406` 上额外验证 1×/4× MSAA 的 ON→OFF 切换与冷启动关闭帧 SHA-256 逐字节一致。

| 世界 | 机位 | 变化像素 | 最大／平均差 | 作业 ID（基座 / 候选） |
| --- | --- | ---: | ---: | --- |
| Castle Dragon | `castle_road` | 0 | 0 / 0.0 | `083132-32925` / `085742-65159` |
| Castle Dragon | `dragon_orbit` | 0 | 0 / 0.0 | `083132-32925` / `085742-65159` |
| Castle Dragon | `dragon_chase` | 0 | 0 / 0.0 | `083132-32925` / `085742-65159` |
| Castle Dragon | `road_lookup` | 0 | 0 / 0.0 | `083132-32925` / `085742-65159` |
| Rivervale | `concept_castle` | 0 | 0 / 0.0 | `091214-3244` / `091855-9074` |
| Rivervale | `road_approach` | 0 | 0 / 0.0 | `091214-3244` / `091855-9074` |
| Rivervale | `aerial_three_quarter` | 0 | 0 / 0.0 | `091214-3244` / `091855-9074` |
| Rivervale | `dragon_orbit` | 0 | 0 / 0.0 | `091214-3244` / `091855-9074` |

[8 机位默认关闭并排审图](8cam-feature-off-comparison.jpg)（左基座 `7480e123`，右候选 `aba50cde`）已逐张目视检查：八组左右画面完全一致、未见贯穿底边的地形切面。

## 7. 边界与待办说明

- 本工作树不含私有 `.assets` 展示包；`showcase-v6` 橡树冠层与 `concept_castle` 实景光束审图交由带私有包的 `fx-godrays-trial` 合并本引擎提交后在同机 `leehowpc / DX12` 固定曝光渲染，避免任何 `ASSET FALLBACK`。
- 重构评审 **R1（`shader_hot::cold_source` 统一单源编译）** 按 15:05Z 指示延后至 `cold_source` 合入 `origin/claude/realism-2` 后执行。
