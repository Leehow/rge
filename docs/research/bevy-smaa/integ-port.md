# SMAA 1x 独立移植 · 003641

基座：`441fcc97011e0c4b0e4e555d497cfef2e3d93b59`（工单指定的 `claude/realism-2`）；候选分支：`claude/integ-bevy-smaa`。源：`claude/bevy-smaa@5ebcc8d811ec7fbb394dc312eac8345dfa00b246`。原切片起点 `33145473` 是 `31e95977` 的直接子提交；用 `git show` 核对原切片的变化，用 `git log --first-parent 31e95977..5ebcc8d8` 筛出后续本车道提交。没有把两个分支 tip 直接做整树覆盖，也没有合并源分支。

## 源提交取舍

表中 Assets、Client、Render、CLI 分别简写 `crates/agf-{assets,client,render,cli}/src/`。

| 源 SHA | Subject | crates 文件 | 移植 | 原因 |
| --- | --- | --- | --- | --- |
| `31e95977` | world_hot: classify showcase WorldDesc/RenderDesc fields (conservative tiers) | Client: `world_hot.rs` | 否 | 旧基座、不是 SMAA；保留集成基座自己的结构分类。 |
| `33145473` | smaa: port Bevy 0.20.1 SMAA 1x, default off | Assets: `world.rs`；Client: `play/app.rs`、`resident_session.rs`、`scene_gate.rs`、`shot_look.rs`、`world_builder.rs`、`world_hot.rs`；Render: `lib.rs`、`shader_hot.rs`、`smaa.rs`、`smaa.wgsl`、两份 `smaa_*_lut.bin` | 是，适配 | 基座的 `world_builder.rs` 测试初始化已用 `..Default::default()`，无需改；保留基座已有的 GPU Scatter 注册及热冷测试。 |
| `ea68bda0` | smaa: add high-preset copies for ON/OFF frames | — | 否 | 两份世界副本是旧车道取样输入，不是引擎依赖；不带入旧 Showcase 世界。 |
| `25902fcc` | smaa: use the wgpu mipmap filter enum | Render: `smaa.rs` | 是 | 锁定的 wgpu 30 使用 `MipmapFilterMode`。 |
| `342ebed3` | docs: record SMAA targeted validation | — | 否 | 旧车道验证记录。 |
| `bca7e33d` | docs: record leehowpc workspace-test disk refusal | — | 否 | 旧车道作业记录。 |
| `9cf33787` | play: apply the world SMAA preset on offscreen capture | Client: `play/app.rs` | 是 | 补齐 replay capture，与窗口准备路径读同一世界字段。 |
| `ccc3563d` | docs: record the reaped workspace-test | — | 否 | 旧车道作业记录。 |
| `48b17904` | docs: record dev-opt for lane tests and renders | — | 否 | 采用当前 desk 的 `dev-opt`，不导入旧记录。 |
| `5ec4d7dc` | Merge d59df8146570e4a52856f515ceac2a53084565d6 into claude/bevy-smaa (conflicts resolved by lane worker) | 整树合并，非 SMAA 文件清单 | 否 | `d59df814` 已是 `441fcc97` 的祖先；不重放合并的旧基座或冲突结果。 |
| `dcb23c54` | Fix SMAA compilation after the renderer merge | Render: `lib.rs`、`shader_hot.rs`、`smaa.rs` | 是 | resident reset 的完整解构与统一的热/冷入口元数据在目标基座同样适用。 |
| `1877b361` | Restore shader validation test imports after the SMAA merge | Render: `lib.rs` | 否 | 修补源合并的测试上下文；目标基座已使用 `cold_source`/共享验证器，且不存在这里修复的 terrain 断言块。SMAA 已纳入目标基座的冷、热验证循环。 |
| `a6aff2f8` | Record SMAA post-merge shader verification | — | 否 | 旧车道验证记录。 |
| `eb4f940e` | Check terrain bindings per shader entry point | Render: `terrain_chunks.rs` | 否 | 只修旧车道的地形测试。目标基座没有该测试，且 canopy 绑定为 6/7/8，不适用原断言的 5/6；它不是 SMAA 的依赖。另针对新增的 SMAA shader 检查独立绑定集合，不改目标基座 terrain 布局或限制。 |
| `6ad7e989` | Record leehowpc terrain binding budget verification | — | 否 | 旧车道验证记录。 |
| `dbaa7d77` | Record first SMAA package test results | — | 否 | 旧车道验证记录。 |
| `82def3ed` | Record SMAA client verification on leehowpc | — | 否 | 旧车道验证记录。 |
| `8215a8ba` | Record SMAA CLI and script test results on leehowpc | — | 否 | 旧车道验证记录。 |
| `d88650f9` | Fix weather mask lint resolving external glTF buffers | CLI: `assets.rs` | 否 | Weather 独立 CLI 修复，与 SMAA 无关。 |
| `5ebcc8d8` | Record SMAA lane Windows retest and strict Luau check | — | 否 | 旧车道验证记录，不算当前候选结果。 |

## 依赖与目标适配

- **未发现独立 SMAA 所需但基座缺失的前置。** `encode_scene_to` 已经在同一 SDR 目标运行色调映射或 blit，之后才合成 UI。现有 wgpu 30 已支持从 view 获取所属纹理与 SDR copy；注册只在 `GpuScatter` 后追加，未改公共注册／合成算法。SMAA 不调用 Bloom 特有 API，不需要提前合入 10b 或任何 Showcase-world slice 才能准备候选。正式门禁和合入顺序由 desk 决定。
- 原切片在共享 encoder 里总是复制 `targets.final_tex`，但 `draw_rge_ui` 的目的地是另一个 SDR view。移植时让 SMAA 从收到的 `target.texture()` 复制到临时纹理，再向同一个 view 写回；只给视口纹理补 COPY_SRC 标记，预设改变时使视口缓存失效。窗口、离屏、原生 UI 视口仍使用同一渲染路径。
- [SMAA 原版 HLSL](https://github.com/iryoku/smaa/blob/master/SMAA.hlsl)明确分隔亮度边缘、权重和邻域处理，并说明非 sRGB 视图用于边缘探测、纯 gamma 邻域混合可运行但与线性混合不同。[Bevy 后处理示例](https://github.com/bevyengine/bevy/blob/main/examples/shader_advanced/custom_post_processing.rs)也显式使用当前视口的源和目的视图；它用 ping-pong，本移植保留源切片的先复制再写回，而不是导入 Bevy 的管线。配光、天气、地形、模型、Bloom 和 Cargo 依赖未改。
- 缺省或显式 `off` 不编码 SMAA，不分配新的 SMAA 中间纹理；开启时为独立后处理新增纹理，不占用地形／模型的纹理槽。不能把源码检查替代像素零差。源提交的 WGSL 和两份 LUT 原样保留；见 `THIRD_PARTY.md`。

## 验证及评审

- [integ-port.diff](integ-port.diff) 是相对 `441fcc97` 的 `crates/` 与 `Cargo.*` 完整评审 diff，含新增 LUT 的二进制补丁。世界 Schema、许可和文档变更可另查候选提交。
- 本地：Rust 语法解析、Schema JSON 解码、`git diff --check`、LUT/WGSL 与源 blob 字节对比、现有世界/Cargo/地形模型等范围核对通过；阅读版由生成器重建。未在 Mac 构建、运行测试或渲染。
- 所测候选：`96795504654d84c6ae618e4d9b110f62301f82ab`。leehowpc 请求 001 的 `dev-opt` CLI 构建退出 0；请求 002 开启 `shader-hot` 对 render/client 的 7 个过滤器实际运行 15 个不同测试，全部通过。见[作业、真实计数与日志哈希](193901-autocollect.md)。待 refactor 审阅此候选与原始评审补丁。
- Refactor 审阅候选后，再由 desk 执行正式 INTEG：同主机、DX12、release、无资产包的默认关闭八机位配对（逐镜头 0 px）、工作区失败名对照、严格 Luau 与独占 UI 性能。启用效果、原生 UI 画面和 Vulkan 均未实测；此工单无新渲染图。
