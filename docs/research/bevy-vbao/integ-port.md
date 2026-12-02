# VBAO 独立移植清单（015815）

基座 `441fcc97011e0c4b0e4e555d497cfef2e3d93b59`，原车道快照
`d1b7a678bb2f88ac040c682256e91227c4ccb57c`。这是移植前审计，不是合并候选。
默认关闭指关闭 VBAO 与多重反弹，不是关闭基座已有的 GTAO、接触阴影或 GI。
只移植独立变更，不合并原车道历史。

## 来源提交 → 目标代码块

下表的行号范围指基座上的锚点；新增符号以名称定位。

| 原提交 | 目标代码块 / 处理 |
| --- | --- |
| `0f19214b` | `crates/agf-render/src/realism.rs`：`Realism` 默认值、`needs_prepass`、`hash_into`、uniform 打包；`realism.wgsl`：`vbao_*`、AO resolve 和法线感知去噪；`tests/realism_gpu.rs`：薄遮挡物、缝隙遮蔽、多重反弹的读回断言；`crates/agf-client/src/world_builder.rs`：`WorldLook`、应用与构建 world look。另有下节所列的调用点、ABI、材质、内容解析和归属说明，不能从首版整文件抄入。 |
| `6dcbafef` | `realism.wgsl` 的 `vbao_acos`、`vbao_update_sectors`：保留精确 acos、无偏 round sector span；同步来源说明。 |
| `fd0de132` | 保留 `realism.rs` 中着色器冷热字节相等和 Naga 校验的意图；原 `lighting.wgsl` 的 uniform 分支已被后续修订且不满足默认像素门禁。基座已有 `shader_hot.rs` 与 `lib.rs` 的通用冷热源码测试，变体需覆盖 OFF 和 ON。 |
| `9d13e03b`、`752486ae` | `realism.rs::encode_gtao` 的 `gtao_blur` profiler 与 `realism_gpu.rs` 的 1080p/4K `#[ignore]` 基准及 `Graphics::connect_for_timing`；不是移植所需的生产接线，不将历史计时当作新候选结果。 |
| `1e9aff49` | `realism.rs` 的 GTAO/VBAO resolve 与去噪分离，`realism.wgsl` 的 `USE_VBAO`、`vbao_blur_fs`，`realism_gpu.rs` 的 VBAO-only 读回；复用输出纹理，不增 pass。关联 `gi.rs` 布局入口、`lib.rs` 调度、`realism_types.wgsl` 标志和 `shader_hot.rs` 入口校验。该提交的共享环境光 uniform 分支保留了标量算式，**但没有消除真实场景像素差，不应原样移植**。 |
| `61d366df`、`8c16d81a` | 前者把 `atmosphere.realism` 加入 world schema（若保留世界配置入口，须与 DTO 同步）；后者是评审 overlay，不进入生产切片。 |
| `f528716a`、`d211ef06` | 前者补 `lib.rs` 着色器单测的 Naga import，按基座现状处理，不机械复制；后者只删 `world_hot.rs` 新测试的过期 `asset_env_lock` 调用，不恢复全局锁。 |
| `b766aa32`、`6855f194`、`51abdf75`、`1e480ead` | 旧分支同步合并，仅用于定位上下文。以基座对最终树的 diff 审计，不搬合并提交。 |
| `eb6d0f1d`、`72a6b935`、`a07e30dc`、`6eead313`、`403c604e`、`34da9e50`、`3552d843`、`0fe73da7`、`fb0d2f1c`、`e11d907d`、`b96d1c87`、`f2d3ee06`、`b4b41101`、`d1b7a678` | 历史证据或文档，不作为生产代码移植；`e11d907d` 是共享照明的单文件消融证据，不含可保留 ON 的生产修复。 |

## 停点：共享管线接线需要 refactor

- 基座的 `crates/agf-render/src/lib.rs:3154` 决定屏幕 AO prepass，`:3196` 调用现有的 `encode_gtao`，`:1000`、`:1660` 持有及热更新 GI 布局。只改 brief 所列四个文件，既无法按源提交接通 VBAO-only 选择，也无法直接调用 `gi.rs:613` 私有的布局定义。单独抄 `WorldLook` 则缺少 `crates/agf-assets/src/world.rs:1525` 对应 DTO、解析校验和 schema。
- 原车道的 OFF/ON 材质源码草案已交 refactor，见该车道 `NEEDS-DESK.md`、`235815-lighting-variant.diff`（SHA-256 `c2dc3e78da19b0095e6388d3528dc03c81be3b49f69db2988dfd3304559b973a`）。它只定义 ON 相对 OFF 的 WGSL 差分；缺少按材质管线选变体、缓存及冷热重载接线。照搬 uniform 分支，或简单恢复旧 shader 却删除 ON，都不能验收。接线需要覆盖普通几何、模型/树替身、Outdoor 地形及分块、草和 PBR 水面，且保留现有布局及 OFF 源码。第三方归属说明必须随实际移植内容更新，不照抄已过时的 bit 3 说明。
- 设计对照：[WGSL 的 override](https://www.w3.org/TR/2026/CRD-WGSL-20260825/#override-declarations) 在管线创建时替换常量；[Bevy 材质管线](https://github.com/bevyengine/bevy/blob/main/crates/bevy_pbr/src/pbr_material.rs) 则按 key 装配编译期 shader definitions。两者支持分开编译变体作为设计方向，但均不保证改过的 WGSL 在 DX12 上保持基座像素。这里以保留 OFF 源码并在目标机复验为准。

## 已知证据与恢复条件

- `git rev-parse <sha>:crates/agf-render/src/lighting.wgsl`：`441fcc97` 和消融使用的 `abc0f7a2` 均为 blob `79340cbc22ee4284c9743307d5399c8e08f46e2d`；`d1b7a678` 与消融前的 `51abdf75` 均为 `b0a910018f8b6ce53574b3bccd645a261e3521f3`。因此新基座仍匹配被恢复的源，原车道顶端仍含有被定位的共享照明变更；这不是新基座的实测像素结论。
- 原车道 `e11d907d:docs/research/renders/bevy-vbao/legacy-lighting-probe/`：DX12、release、1280×720、4× MSAA；仅替换共享光照源码使 `dragon_orbit`、`road_approach` 的 3/2 px 降到 0/0 px。该探针删除 ON，不是修复，也不追查工单单列的 `dragon_orbit (248,672)` 同二进制波动。
- Refactor 明确共享接线归属及作业范围后，再移植上述必要块，生成相对 `441fcc97` 的 `integ-port.diff`（仅 `crates/` 和 `Cargo.*`），对实际候选提交走 desk 的 `submit-after-commit`：`agf-client,agf-cli` dev-opt 构建；`agf-render` dev-opt `realism_gpu`（`gpu-tests,shader-hot`、DX12，常规测试不运行忽略的性能基准）；并检查 ON/OFF 的冷热同源和 Naga 验证。审阅通过后先复验上述两机位，再进入同机 release、pack-free 八机位零差门禁。
- 本次仅审计与停点记录。生产 diff、构建、回归、像素门禁均未发生；没有可以提交验收的候选。

## 041101 · Refactor 修订

- Scene、Outdoor、模型和树替身的 ON 着色器只在对应颜色管线首次被选中时创建；AO resolve/denoise 在首次实际运行 VBAO 时创建。OFF 不创建这些 GPU 模块、管线或独占绑定组。GI 使用各自推断的布局，ON 绑定分别按占位资源或当前 probe 资源延后创建。冷创建沿用当前 `Graphics` 提供的可选 `PipelineCache`；没有缓存设备时仍按原路径运行。
- 热更新保留 ON 源码的 Naga 检查，但 ON 的设备/管线验证发生在首次实际使用新一代变体，不在 OFF 的热更新时预编译。给 ON 替换 fragment module 时保留原 descriptor 的 fragment entry、常量、布局和采样状态。基座还没有 `fragment_stable`；FOLIAGE-STABLE 落地后，用模型及 impostor 的两种 fragment 入口完成四组合设备验证。
- **单独后续工单，不进入本切片**：接通 `realism.rs::RealismPass::rebuild_pipelines` 既有 shader-hot 缓存策略（现用 `None`），明确热更新失效与持久化缓存的关系。本切片只要求两条 VBAO 管线的冷创建转交现有缓存。
- 下列是上一版从基座 `441fcc97` 的装配后 UTF-8 字节记录的 FNV-1a 64 位值，仅为一次性移植证据；GI 条目是 bake。常驻测试比较实际 OFF 模块输入与当前 `cold_source(unit)` 的字节，以及冷/热装配，不再固定这些数值。

| Shader unit | FNV-1a at `441fcc97` |
| --- | --- |
| Scene | `8b60df9bf35e9e8c` |
| Outdoor | `a53118152ff89cb3` |
| Models | `c42503ec98c74f0b` |
| Impostor | `d6823bb1c5985a3e` |
| Clouds | `6b9f89d119a4586c` |
| Vfx | `a2b2ff9f26a61f71` |
| Gi (bake) | `8940130e271b8141` |
| Realism | `7db4d6163de40561` |

刷新后的 [生产审查差分](integ-port.diff) 相对 `441fcc97`，SHA-256
`004ce3b326d737fea8e9ef63b384aadd224b22b156306da24764ebd2d00a20dc`。
