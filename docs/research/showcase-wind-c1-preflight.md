# FX-WIND 0001b｜C1 移植预检

协调方案：`claude/showcase-fx@2c7ffce4:docs/handoff/showcase-fx-plan.md` 的「风」和「合并预演与保护边界」。只移植 W‑1 的必要功能，不合入旧分支；本工单不改生产引擎、Schema、世界或注册表。

## 版本与切片

- 风来源：`ag/w1-wind-sway@d9a847a4`。它与 `4f71c728`、C1 `835994c4` 的共同祖先均为 `c75a9d73`；`git rev-list --left-right --count` 分别为 `171 8` 与 `273 8`。协调方案记录的是旧展示分支上的整支试合（22 个冲突），不是 C1 实测冲突数。
- `9d5be3c8`：取环境风采样、草／模型／布边位移与权重；按 C1 现有主绘制、深度、阴影及运动路径逐处接合，不覆盖共享渲染文件。`4c1a0ae8` 的材质开关依赖前一提交的 `MaterialSway` 与作者权重入口；不能只搬三行然后默认所有导入树都会动。
- **打包边界**：`9d5be3c8:crates/agf-core/src/wind.rs` 的 `WindGpu` 是 64 B、四组 `vec4`；`71d8c631` 的修复针对含前后帧 emitter 数组的 848 B 版本。只采用其显式传递缓冲区／偏移的做法（若需要），不套用该补丁或扩大 ABI。排除 `00d57e3d` 的下洗、尾流和爆发特效；与烟车道共用一个风采样器。斜向阵风的回卷须在乘方向后逐分量处理，CPU/GPU 同口径，并查回卷前后的连续性。
- C1 没有 `examples/worlds/showcase-v6.world.json`。0001c 再从 `88b7bf3f` 搬场景及必要的引用数据，不搬旧引擎。保留 106 机位和 1014 光照；先由资产侧拆出独立转子并验证局部轴点，不能靠 `windmills[].model` 的速度字段让整模转起来。

## 默认输出与接线边界

- 未启用统一风时保留 C1 已有 `outdoor.wgsl::grass_vs` 与 `model.wgsl::foliage_wind` 的行为，包括原有摆动。不得复用 `outdoor.wgsl` 中已供 IBL 云量使用的 `water_refr.z`。按 [ADR-025](../07-decisions-sources.md) 保留现有数据驱动云层和默认关闭的约束。
- C1 已有 `shader_hot.rs` 的 Outdoor/Models/Clouds 组合及 `world_hot.rs::classify_world_diff`。移植不能覆盖已有注册和重建逻辑；确需新 shader/pipeline 时只在许可的注册位置追加，若需要改加载或生命周期逻辑则交 refactor 方。新增风字段默认关闭，分级先按完整重建，待 ARCH-M1-C1 落地后由维护方接入；只有能证明无需重建的纯 uniform 变化才进 uniform 层。测试要证明变更不是 NoOp，且热改与冷启动像素相同。
- [Godot 的全局和逐实例参数示例](https://godotengine.org/article/godot-40-gets-global-and-instance-shader-uniforms/) 支持共享风向、强度，保留各类素材的响应差异；[Crytek 的植被实现](https://developer.nvidia.com/gpugems/gpugems3/part-iii-rendering/chapter-16-vegetation-procedural-animation-and-shading-crysis) 将受风向控制的主弯与权重控制的细节弯分开。二者支持窄移植，并不要求带入旧分支的局部风源、渲染 ABI 或外部引擎。

验收顺序：先验证默认关闭的八机位 **0 px**，再以 LEEHOWPC / DX12 同机位跑 **854×480、4×MSAA PNG**，目视查主体、前景和底边并排除资产回退。先核对缺包诊断再认领图片；不把旧 Vulkan W‑1 图片或上一工单缺件图当作对照。烟测经协调方看过前不跑 4K。本工单以上验收均 **not_run**。
