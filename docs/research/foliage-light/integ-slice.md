# Foliage-light 引擎切片移植

基于 `5fabb096`，按代码块移植 `ad7767e4^..8bf414a3` 与关联修正
`77af8436`、`24c14568`、`300b8d0c`、`215d7a6c`、`e5c30e4f`、`2fdc318b`、`d46e1813`。
没有合并源分支，也没有移入 `f1e9a7ac` 或 `3db0be6d` 的合并结果。
`d3f6b63b` 的引擎计数器另作一条提交；不引入原分支的试拍资产或 profiling 世界 overlay。

## 生产路径与兼容性

- `crates/agf-assets/src/world.rs` / `schemas/agf-world-v0.1.schema.json`：`trees.foliage_lighting`
  缺省关闭。参数走既有世界验证，wire / content 版本不变。
- `crates/agf-client/src/world_hot.rs::classify_world_diff`：只改 foliage lighting 时原位更新
  `Atmosphere`，不重建树或重绑材质；树种、变体、LOD、季节和季节映射仍为结构改动。
  `outdoor_world.rs::set_time_of_day` 保留该设置。
- `crates/agf-render/src/foliage_light.rs::sources`：只为开启路径追加 uniform 尾部和专用照明；
  默认模型、impostor、地形及共享 WGSL 保持 `5fabb096` 的原字节。启用时沿用同一个生产
  `fragment_stable` 与样本遮罩代码，稳定覆盖不启用硬件 alpha-to-coverage。
  热更新先验证两份开启候选的 WGSL，未命中的替换锚点明确报错，不静默降级。
- `lighting.rs::ColorPipelines` 从与主线相同的描述符延迟构造专用颜色 PSO，按
  `select_foliage(multibounce, foliage)` 选择。网格、树 billboard、普通地形和近/远 chunk
  都选同样的 VBAO 轴。仅在该 draw 首次需要时建 PSO；改变叶片漫反射的 AO 仍使用主线
  `ssao_multibounce`，不把该校正重复用于镜面或直射。既有 shadow / prepass / GI 管线不变。
- `lighting.rs`：向既有 uniform buffer 增加 64 字节尾部。仅 foliage 词变化时写该尾部；
  默认关闭时没有专用 GPU shader / PSO，但仍保留 CPU 变体源和描述符及 uniform 尾部。
  关闭源逐字节断言、统一布局 Naga 验证、生产像素读回分别负责不同层次的验证。

依据：[W3C WebGPU sample masking](https://www.w3.org/TR/2026/CRD-webgpu-20260109/#sample-masking)
区分 shader sample mask 与硬件 A2C；[wgpu PipelineCompilationOptions](https://docs.rs/wgpu/latest/wgpu/struct.PipelineCompilationOptions.html)
规定 override 随 pipeline stage 提交。移植把原 entry point、MSAA 和 override 一起保留，
仅替换开启变体的 fragment module；没有改动覆盖算法。

## 计数器成本与解释

`crates/agf-render/src/gpu_profile.rs::PipelineDeviceExt` 的两个入口各在实际
`wgpu::Device::create_*_pipeline` 调用后进行一次 `AtomicU64::fetch_add(Relaxed)`；
常驻帧的 draw / bind / select 已初始化的 pipeline 时没有原子增量或采样工作。
冷启动、首个 lazy draw、热更及资源按需创建的帧，成本是每次引擎 pipeline 创建的一次
松序原子 RMW（计数总是可用，非计时测量）。计数不代表驱动内部 PSO、活对象或依赖库内部创建。
`crates/agf-client/src/scene_gate.rs::first_readback_gpu_profile` 仅在每次 scene-gate 首张
still readback 后、JPEG/PNG 编码和后续相机前读两次 relaxed 原子并获取一次 wgpu allocator
report；不增加 GPU draw 或 readback，不进每帧 profile loop。后端不支持 allocator report 时
记录 null，不伪造显存。数值是进程累计 / allocator 快照，跨运行归因需要新进程；未实测开销。

## 主线测试逐项处置

| 源分支相对基线删除或改动的测试 | 本切片处置及覆盖 |
| --- | --- |
| `realism_gpu::vbao_darkens_crevice_and_reduces_thin_occluder_halo` | 原样保留；检测凹部、细遮挡光晕和 VBAO→GTAO 恢复，不能由 foliage 测试替代。 |
| `realism_gpu::multibounce_ao_lifts_and_warms_occluded_crevice` | 原样保留；检测反弹后的亮度、色温、round trip 及 VBAO 禁用时的兼容性。 |
| `realism_gpu::vbao_round_trip_matches_a_cold_off_renderer` | 原样保留；检测新 renderer 与恢复 OFF 的精确像素。 |
| `realism_gpu::render_scene`（上述三个测试的 helper） | 原样保留；继续驱动原测试。 |
| `impostor_gpu::vbao_foliage_pipeline_matrix_draws_model_and_impostor` | 保留原测试名和全部可见性断言；抽出共用夹具，原测试保持 foliage-light OFF。新 `stable_vbao_foliage_light_combination` 跑 ON 的全部四组合，并用每线程计时记录确认两种 VBAO 状态均只在实际绘制时各建一次专用 PSO。 |
| `impostor_gpu::foliage_coverage_gpu_mask_partition_sweeps_tint_alpha` | 保留 1×/4×/8× compute sweep 和全部整数 oracle；追加 1×/4× 生产 impostor draw，逐 alpha 比较 lighting OFF/ON 的遮罩帧，并验证 resolve 值与 tie 规则。 |

源 `dedicated_pipelines_match_cold_pixels` 完整保留并同时覆盖两组配置：
`foliage_lighting_hot_dedicated_pipelines_match_cold_pixels`（`1×`、`stable_foliage=false`）与
`foliage_lighting_hot_stable_dedicated_pipelines_match_cold_pixels`（`4×`、`stable_foliage=true`）。
适配当前共享 fragment 入口和独立 WGSL 组合后，仍逐单元检查惰性重建、可见差异以及 hot/cold RGBA 精确相等。
`foliage_lighting_cpu` 补齐 `ShaderUnit::GpuScatter` 分支；`foliage_light.rs` 热更与 CPU 单测改用
`validate_wgsl_entries` 校验开启变体保留 `fragment_stable` 等入口，并显式断言默认源不含开启照明符号。
没有删除任何基线断言或接受新 baseline。

## 验证状态

- `860e232a`：`001.json`（leehowpc `dev-opt` `agf-client`/`agf-cli` 构建，job
  `20261129-082420-11503-integ-foliage-light-c3fe75`）通过（`exit_code: 0`）。
- 本次补齐 `GpuScatter` 匹配、`(4, true)` 热更像素校验和入口点断言后的新 HEAD 仍待 desk 串行执行
  `002`–`008` 定向测试及完整 INTEG 门禁（工作区按名对照、8 机位 + 4 构图 DX12 0 px、Luau、独占 `ui_perf`、
  世界 digest）；本说明不是最终通过记录。
- 本切片无新世界，不包含旧分支的试拍证据。

## NEW-WORLDS
