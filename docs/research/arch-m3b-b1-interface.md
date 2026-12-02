# ARCH-M3B · B1 离线生成规则 Luau 迁移接口设计（设计稿，待审阅）

- 工单：ARCH-M3B B1（refactor thread TICKETS 09:45Z；对照 `docs/handoff/arch-m3-map.md` §2/§4/§5 与 `docs/research/wbc-stage-keys.md`）。
- 状态：**仅接口设计，未实现代码，未提交构建／渲染作业**。重构线程审阅批准并由 desk 转达后才进入实现。
- 基线：`claude/arch-m3b-b1` @ `7480e123`（`claude/realism-2` C1 合入基线）。本文所有代码路径与行号均对照 `7480e123` 核实；WBC 分阶段键与 crate 拆分图对照 `claude/arch-m1-packfp` @ `00f08183` 的 `docs/research/wbc-stage-keys.md`。
- 版本边界：不升级 wire `agf/0.1`、content `agf-content/0.1`、test `agf-test/0.1`；本设计稿不改动 `Cargo.toml` / `Cargo.lock`（新增 crate 的合并时机按 NOTICE 11:14Z/11:17Z 由协调人排程，见 §8 D2）。

---

## 0 摘要

1. **职责边界（先定什么迁、什么留）**：离线生成中只有**声明式策略选择**（选资产、选变体、排布顺序、沿路槽位/间距/侧别/朝向意图、样式参数、预览机位表、显式布置槽位）进入 Luau；**地形/侵蚀、路面几何、地面采样（`GroundField`）、防重叠碰撞、网格/LOD/GLB 组装、风化变形（`building_style::apply`）、texel/grounding 审计、文件 IO 与场景发布**全部留在 Rust 内核。
2. **与 `wbc-stage-keys.md` crate 拆分图对齐，绝不引入循环依赖或污染纯 Rust 阶段闭包**：现有四个纯 Rust 阶段 crate（`agf-wb-terrain` / `agf-wb-scatter` / `agf-wb-impostor` / `agf-wb-kit`）**零依赖 `mlua` 与任何脚本 crate**。从 `rge-script` 抽离无 UI/无协议/无 `agf-assets` 的薄叶 crate `rge-script-core`（仅含 `ScriptRng`、有界 JSON↔Luau 转换、确定性标准库加固与无状态 `GenHost`），并在 M4 拆分图中并行增加一个薄阶段 crate `agf-wb-gen`（依赖 `agf-geom` + `agf-wb-ground` + `rge-script-core`）。Luau 只产出带标签联合体的声明式计划，经 Rust 校验后以纯数据喂给下游 `agf-wb-kit` / `agf-wb-scatter` 或 `agf-client` 放置层，完整保留 **early cutoff**。
3. **WBC 缓存键与隔离不变量**：凡走 Luau 生成规则的阶段，其匹配 WBC 键必须同时包含 **Luau 规则文件内容 SHA-256**（`LuauRuleRef.content_sha256`）与 **`rge-script` 宿主版本**（`ScriptHostVersion` + `code_key("agf-wb-gen")` 覆盖的 `rge-script-core` 与 `Cargo.lock` 中 `mlua` 版本）。`GenHost` 每次调用仅接收**显式传入的纯数据输入**与**固定种子的调用级 `ScriptRng`**，不实例化 `HostState`，无全局/跨调用/世界外状态，禁用 `os`/`io`/`debug`/`rge.world`/`math.randomseed` 及任意文件 `require`。
4. **多形态返回值全部采用带标签联合体（tagged union）**：遵循 `docs/13-scripting.md` §5.3（`1efb5cb4` 确立的规范），Luau 侧使用 `--!strict` 单例字符串标签联合类型，Rust 侧使用 `#[serde(tag = "kind"|"status", rename_all = "snake_case")]` + `#[serde(deny_unknown_fields)]`，拒绝宽泛可选字段表。
5. **双路径与验收契约**：后续实现默认关闭开关、保持旧 Rust 路径不变；Luau 路径置于显式开关之后。所有影响世界产物的切片（B3–B4 settlement、B5 village house 及远期规则）须同时满足：旧 Rust 路径与 Luau 等价规则产出**逐字节一致的 `world_digest`**（`crates/agf-client/src/world_digest.rs:128`）、**8 镜头 0 px**（基线 `7480e123`，amax/Vulkan pack-free）以及 `AGF_WBC_AUDIT=1` 零不匹配。

---

## 1 范围与切片全景：CX2 §5 B 线与 WBC 阶段的对应

CX2 迁移地图（`docs/handoff/arch-m3-map.md` §5）将离线预览、布置与世界/资产生成拆为 **B1–B5**（另含暂后的 `scatter` / `kit` / `compound`）。其中 B1–B2 属于独立离线预览/室内布置（不经过 `build_world_in_with` 和室外 WBC），B3–B5 属于世界构建与 `agf-wb-kit` 链路（直接决定 `world_digest`、WBC 缓存键与 8 镜头像素）。

为避免按切片反复重改公共接缝，本接口设计一次定义**共享的 M3B 离线生成底座（`GenHost` + `LuauRuleRef` + WBC 键扩展）**，并给出 **B1、B2、B3–B4、B5** 四组具体 Rust 内核签名与 Luau 带标签联合体，同时明确远期 `scatter-rule` 与 `kit-building`/`compound` 的对齐方式：

| 切片（CX2 §5） | 当前代码入口（`7480e123`） | 迁移进 Luau 的决策 | 保留在 Rust 内核的计算 | 是否进入 `world_digest` / WBC |
|---|---|---|---|---|
| **B1 · Creative 转台计划** | `crates/agf-client/src/creative.rs:597-775` (`preview_mesh_turntable`) | 选 preset 与参数、2×2（或 N×M）机位名/视角/距离倍率表 | GLB 文件读取与权限、`mesh_gen::build_glb`/`audit_glb`、`model::load`、包围盒与台座、相机 clamp、GPU 绘制与拼图写盘、MCP 返回契约 | 否（离线 MCP 预览，不进 WBC；复用同一 `GenHost` 与 tagged-union 校验） |
| **B2 · Archive 场景布置** | `crates/agf-client/src/creative.rs:215-416` (`enrich_dungeon_scene`) | 显式目标场景判定（取代 `creative.rs:224` 盒子尺寸启发式）、书架槽位替换表、地板/柱/火盆/方尖碑变换、VFX 提示与灯光预设选择 | `dungeon_meshes()` 网格缓存、`Shape` 构造（`passthrough`/矩阵/bounds）、原子应用与未匹配零改动、UI/Agent 共用入口 | 否（室内场景增强，不进室外 WBC） |
| **B3–B4 · 沿路 Settlement 规划** | `crates/agf-client/src/kit_buildings.rs:574-695` (`place_settlements_with`)；由 `world_builder.rs:1300-1318` 调用 | 资产轮换、沿路槽位/弧长、左右侧别、退线（setback）、朝向意图、实例 seed 派生、缺资产/无 kit 的跳过原因 | 道路几何查询（`road_frame`/`nearest_s`）、`agf-wb-kit` 组装与真实 `footprint`、邻居重叠判定（`0.85*(r1+r2)`）、`GroundField` 五点座高（`seat_height`）、`Shape`/`BuildingLod`/`Glow`/`BuildingAnchor` 发布与整批原子拒绝 | **是**：进入 `world_digest`、`BuildingAnchor`（下游 `agf-wb-scatter` 与 `forest` 输入）及 `agf-wb-gen` → `agf-wb-kit` WBC 链路 |
| **B5 · 村屋变体与样式** | `crates/agf-assets/src/village_gen.rs:574-650, 1207-1270`；`building_style.rs:28-117, 669-708`；由 `outdoor_world.rs:1210-1278` 调用 | Tudor **或** Thatched Cottage 的外形尺寸、挑檐/墙高、烟囱侧别、基础材质 tint、基础 seed 与 `BuildingStyle` 风格参数选择 | `MeshPart`/`ShapeOp` 构造、`safe_bevel`、`recenter_and_ground`、`chimney_top` 挂点、`BuildingStyle::sanitized()` 与 `building_style::apply` 全部风化变形、GLB 编译与审计 | **是**：进入 `agf-wb-kit`（`wbc-stage-keys.md` §3）与 Rivervale/城堡世界 `world_digest`、8 镜头 0 px |
| **远期（不进本批）· Scatter / Kit / Compound** | `crates/agf-assets/src/scatter.rs:395`、`crates/agf-client/src/world_scatter.rs:721`、`crates/agf-client/src/compound_build.rs:310, 397` | 规则权重/过滤策略、塔/开口高层意图 | 泊松/线锚采样、全局占位网格、地形坡度/高度、门窗框架避让、砌体/屋顶/网格、碰撞与道路可达性 | **是**：通过同一 `agf-wb-gen` 计划阶段经 early cutoff 喂给 `agf-wb-scatter` / `agf-wb-kit` |
| **永不迁入 Luau** | `terrain_gen.rs`、`impostor.rs`、`world_builder.rs` 烘焙与发布、`kit_mesh.rs`、`kit_openings.rs` | 无 | 高度场噪声/侵蚀/远环/缝合/水网格、impostor CPU 光栅化、逐顶点几何、纹理绑定、材质族调色、grounding lint | 保持 100% 纯 Rust |

---

## 2 与 `wbc-stage-keys.md` 对齐的 Crate 拆分图

### 2.1 为什么 `agf-wb-*` 不能直接依赖现有 `rge-script`

在 `7480e123` 中，`crates/rge-script/Cargo.toml:7-17` 依赖 `agf-assets`、`agf-core`、`agf-protocol`、`rge-ui` 与 `mlua`。如果 `agf-wb-kit` 或 `agf-wb-scatter` 依赖 `rge-script`：

1. **产生 Cargo 环依赖**：`agf-assets → agf-wb-kit → rge-script → agf-assets`。
2. **破坏 `wbc-stage-keys.md` R1 隔离原则**：`agf-core`、`agf-protocol`、`rge-ui` 的任何改动都会通过 `cargo metadata` 闭包使离线生成缓存全部失效。
3. **违反 R2/R3**：运行时 `rge-script` 包含 `HostState`、`CallbackRegistry`、文件轮询热重载与 `SystemTime`（`crates/rge-script/src/module.rs:12, 168-171`），不得进入阶段 crate。

实查 `crates/rge-script/src/rng.rs:1-139` 与 `crates/rge-script/src/value.rs:1-60` 确认：`ScriptRng` 仅依赖 `serde`，`value.rs` 仅依赖 `mlua` 与 `serde_json`，`bindings.rs:669-710` 的确定性 `tostring`/`string.format` 加固逻辑同样零 `agf-*` 依赖。因此可以干净拆出纯叶 crate **`rge-script-core`**，并在 `wbc-stage-keys.md` §3 的拆分图中新增并行阶段 crate **`agf-wb-gen`**。

### 2.2 目标 Crate 依赖图（对齐 `wbc-stage-keys.md` §3）

```mermaid
flowchart TD
  geom["agf-geom (leaf)<br/>Mesh/Part/Material/Image, Heightfield,<br/>Obstacle/Polyline/BuildingAnchor, Digest&lt;T&gt;"]
  ground["agf-wb-ground<br/>GroundField, relief_at, builtin patches,<br/>pure road_frame / nearest_s"]
  sc_core["rge-script-core (new leaf, no agf-*/ui deps)<br/>ScriptRng, bounded JSON&lt;-&gt;Luau, hardened stdlib,<br/>GenHost, GEN_HOST_VERSION, LuauRuleRef"]

  terrain["agf-wb-terrain (pure Rust)<br/>terrain_gen + build_terrain/stamp/water_grid"]
  scatter["agf-wb-scatter (pure Rust)<br/>scatter.rs + per-rule sampling"]
  imp["agf-wb-impostor (pure Rust)<br/>impostor.rs CPU bake"]
  kit["agf-wb-kit (pure Rust)<br/>kit*, building_style, village_gen kernels,<br/>mat_gen, mesh_gen (no GLB IO), lod"]
  gen["agf-wb-gen (new stage crate)<br/>Luau generation rule stages + strict validators<br/>(gen-settlement, gen-village-variant, future gen-*)"]

  keys["agf-wbc-keys (build.rs only)<br/>cargo metadata -&gt; per-stage code keys"]
  core["agf-core (sim, animation, flight ...)"]
  assets["agf-assets (rest)<br/>WorldDesc + re-exports, packs/roles, GLB IO, forest ..."]
  script["rge-script (runtime host)<br/>HostState, hot reload, rge.* API v0"]
  client["agf-client<br/>WBC store/LRU/audit, GenRuleSwitch orchestration,<br/>placement, creative preview/decor"]
  render["agf-render (WGSL, pipelines)"]

  ground --> geom
  terrain --> geom
  terrain --> ground
  scatter --> geom
  scatter --> ground
  imp --> geom
  kit --> geom

  gen --> geom
  gen --> ground
  gen --> sc_core

  core --> geom
  assets --> core
  assets --> terrain
  assets --> scatter
  assets --> imp
  assets --> kit
  assets --> gen

  script --> sc_core
  script --> core
  script --> assets

  client --> assets
  client --> keys
  client --> render
  client --> script
  render --> core
```

**图上不变量核对（对照 `wbc-stage-keys.md` R1–R5）**：

- **R1 阶段 crate 互不依赖**：`agf-wb-terrain`、`agf-wb-scatter`、`agf-wb-impostor`、`agf-wb-kit`、`agf-wb-gen` 五个阶段 crate 之间**无任何 Cargo 依赖边**。改动 `rge-script-core` 或 `agf-wb-gen` **绝不会**使 `terrain` / `scatter` / `impostor` / `kit` 的 `code_key(S)` 失效。
- **Early cutoff 保留**：`agf-wb-gen` 输出的是可序列化、可求摘要的规范化计划（如 `SettlementPlan`、`VillageVariantPlan`）。下游 `agf-wb-kit` / `agf-wb-scatter` 的 `Input` 只消费计划展开后的确定性参数或摘要：当 Luau 规则文本变化（例如注释/重构）但产出相同计划时，仅 `agf-wb-gen` miss，下游 `kit-building` 与 `scatter-rule` **全部命中**。
- **R2 纯数据入口**：`agf-wb-gen` 实现同样的 `Stage` trait（`Input: Serialize + DeserializeOwned`），不接收 `&dyn Fn` 回调，也不访问 `WorldDesc` 整表。
- **R3 无环境读取**：`agf-wb-gen` 与 `rge-script-core` 不读磁盘文件、不读环境变量、不读 `SystemTime`、不持全局可变缓存；Luau 规则文本由 `agf-client` 在调用前读入内存，作为 `LuauRuleSource`（附 `content_sha256`）显式传入。`clippy.toml` `disallowed-methods` 守卫（`wbc-stage-keys.md` §8 D6）同样适用于 `rge-script-core` 与 `agf-wb-gen`。
- **R4 无阶段 Cargo feature**：`rge-script-core` 与 `agf-wb-gen` 均不声明 `[features]`；`rge-script-core` 对 `mlua` 固定启用 `["luau", "vendored"]`，由 `Cargo.lock` 与 `manifests` 纳入 `code_key("agf-wb-gen")`。
- **M4 拆分前的平滑落地路径**：在协调人开启根 `Cargo.toml` 新增 crate 窗口之前（见 §8 D2），`GenHost`、`LuauRuleRef`、`ScriptHostVersion` 可先作为无 `HostState` 子模块放在 `crates/rge-script/src/gen_host.rs`，Rust 内核与适配层放在现有 `agf-assets` / `agf-client`，保持本文全部公开类型与函数签名不变；M4 拆分时仅做文件搬迁，零接口变更。

---

## 3 离线生成宿主 `GenHost`、固定种子 RNG 与 WBC 缓存键

### 3.1 `rge-script` 宿主版本与规则文件内容哈希

```rust
/// 宿主版本四元组：进入 agf-wb-gen 的 code_key 与所有 Luau 生成块的 Input 头。
pub const GEN_HOST_VERSION: &str = "rge-script-gen/0.1";
pub const VM_ENGINE_TAG: &str = "mlua-0.12.3-luau-vendored";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScriptHostVersion {
    /// 离线生成宿主契约版本（语义变更即递增）。
    pub gen_host_version: String,
    /// 父级 rge-script schema 版本（对齐 crates/rge-script/src/api_schema.rs:6）。
    pub script_api_version: String,
    /// rge-script-core / rge-script crate 版本（CARGO_PKG_VERSION）。
    pub crate_version: String,
    /// vendored Luau/mlua 引擎标识（与 Cargo.lock 一致）。
    pub vm_engine: String,
}

/// 参与 WBC block_key 哈希的规则引用（不含源码本体，避免重复大串进索引，但绑定内容哈希）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LuauRuleRef {
    /// 仓库相对逻辑标识（如 "scripts/gen/settlement_default.luau" 或 "builtin:settlement_default"）。
    /// 禁止包含本机绝对路径。
    pub rule_id: String,
    /// 被调用的导出函数名（如 "plan_settlement"）。
    pub entrypoint: String,
    /// 规则文件 UTF-8 原文字节的小写十六进制 SHA-256（64 hex chars）。
    pub content_sha256: String,
    /// 执行该规则的 rge-script 宿主版本。
    pub host_version: ScriptHostVersion,
}

/// 传给 GenHost 执行的内存源码载体；构造时自动校验 content_sha256 == sha256(source)。
#[derive(Debug, Clone)]
pub struct LuauRuleSource {
    pub rule_ref: LuauRuleRef,
    pub source: Arc<str>,
}
```

### 3.2 WBC 阶段键公式（扩展 `wbc-stage-keys.md` §4.1–§4.3）

1. **编译期代码键 `code_key("agf-wb-gen")`**（由 `agf-wbc-keys/build.rs` 计算）：
   沿用 `wbc-stage-keys.md` §4.1 的 canonical JSON 格式，`closure("agf-wb-gen")` 自动覆盖：
   - `agf-wb-gen`、`rge-script-core`、`agf-wb-ground`、`agf-geom` 各自 `src_hash(p)`；
   - `cargo_lock`（锁定 `mlua` 及 vendored Luau C++ 版本）；
   - `manifests`、`toolchain`、`build`、`features: {}`；
   - 并在顶层显式附加 `"script_host_version": GEN_HOST_VERSION`（使宿主契约号在编译期键中显式可见，防静默漂移）。
2. **运行期块键 `block_key`**（对齐 `wbc-stage-keys.md` §4.2）：
   ```
   input_hash = SHA-256( canonical(Stage::Input) )
   block_key  = SHA-256( code_key("agf-wb-gen") ‖ "/" ‖ block_kind ‖ "/" ‖ input_hash )
   ```
   其中每个 `agf-wb-gen` 块的 `Stage::Input` **必须包含**（且按 `BTreeMap`/`Vec` 确定性序列化，遇 NaN 返回 `None` 走 miss 且不写盘）：
   - `rule: LuauRuleRef`（含 `rule_id`、`entrypoint`、`content_sha256`、`host_version`）；
   - `seed: u64`（本次调用的固定 RNG 种子，明确来源，如 `world_seed` / `settlement.seed` / `style.seed`）；
   - `limits: GenLimits`（内存上限与 step 上限；避免不同上限下 OOM/截断行为混用缓存）；
   - `os_backend: (OS, ARCH)`（纯 CPU 阶段不依赖 WGPU 后端，或沿用统一 `os_backend` 公共头）；
   - 该规则显式所需的领域输入（见 §4 各切片 `Input` 结构体，不含整份 `WorldDesc`）。
3. **新增 WBC 块表（并入 `wbc-stage-keys.md` §4.3）**：

| 块 kind | 所在 crate | 粒度 | `Input` 关键字段 | `Output` | 下游衔接（early cutoff） |
|---|---|---|---|---|---|
| `gen-settlement` | `agf-wb-gen` | 每个 `SettlementDesc` 1 块 | `rule: LuauRuleRef`；`seed: u64`；`SettlementPlanInput`（单个 `SettlementDesc` + 对应 `RoadDesc` 几何 + 涉及的 `BuildingSummary` 列表，含预解析 `footprint_m` 与 `has_kit`）；`limits` | 校验后的 `SettlementPlan`（含 `Digest<SettlementPlan>`） | 喂给 `agf-client` 放置层与 `agf-wb-kit` (`kit-building`)；规则文本变但计划不变时 `kit-building` 全部命中 |
| `gen-village-variant` | `agf-wb-gen` | 每栋村屋定义 1 块 | `rule: LuauRuleRef`；`seed: u64`；`VillageVariantInput`（建筑 id、family 提示、基础 variant 索引、基础 `BuildingStyle`）；`limits` | 校验后的 `VillageVariantPlan`（`TudorParams`/`ThatchParams` + 校验后的 `BuildingStyle`） | 喂给 `agf-wb-kit` 的 `build_tudor_house_kernel` / `build_thatched_cottage_kernel`；计划不变时网格缓存直接命中 |
| `gen-scatter-plan`（远期） | `agf-wb-gen` | 每条脚本化 scatter 规则 1 块 | `rule: LuauRuleRef`；`seed: u64`；`rule_desc` + `variants` 摘要 + `bounds`；`limits` | 校验后的 `ScatterRulePatch` / 规范化 `ScatterDesc` | 喂给 `agf-wb-scatter` (`scatter-rule`)；沿用既有 `occupied_out` 链 |

**默认 Rust 路径零污染**：当开关为 `GenRuleSwitch::RustDefault`（默认）时，不调用 `agf-wb-gen`，既有的 `terrain-base` / `terrain-shaped` / `scatter-rule` / `impostor` / `kit-building` 块键**逐位不变**。

### 3.3 `GenHost` 隔离与固定种子 RNG 合同

```rust
/// 离线生成脚本资源上限（确定性；纳入 Stage::Input）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GenLimits {
    pub memory_limit_bytes: usize,   // 默认 16 * 1024 * 1024
    pub max_interrupt_steps: u64,    // 默认 500_000
    pub max_output_nodes: usize,     // 默认 16_384（对齐 value.rs:10）
    pub max_output_bytes: usize,     // 默认 1024 * 1024（对齐 value.rs:11）
}

/// 纯函数、无世界外状态的离线 Luau 生成执行器。
pub struct GenHost { /* 仅持有隔离 Luau VM 配置与 limits；不持有 HostState */ }

impl GenHost {
    pub fn new(limits: GenLimits) -> Result<Self>;

    /// 在全新隔离环境中加载 `rule` 并调用 `rule.rule_ref.entrypoint(input, rng)`。
    ///
    /// 隔离保证：
    /// 1. 校验 sha256(rule.source) == rule.rule_ref.content_sha256。
    /// 2. 每次调用使用独立冻结环境与独立固定种子 `ScriptRng::from_seed(seed)`；
    ///    模块顶层加载期不暴露 rng，模块表在加载后冻结（set_readonly(true)），
    ///    防止一次调用向后续调用泄漏可变闭包或模块级状态。
    /// 3. 输入与返回值均经有界 JSON<->Luau 转换，拒绝 NaN/Inf/函数/userdata/循环引用。
    pub fn run_rule<I, O>(
        &self,
        rule: &LuauRuleSource,
        seed: u64,
        input: &I,
    ) -> Result<O>
    where
        I: Serialize,
        O: DeserializeOwned;
}
```

**沙箱白名单与禁用清单**：

- **允许的只读标准库**：`_VERSION`、`assert`、`error`、`ipairs`、`next`、`pairs`、`pcall`、`xpcall`、`rawequal`、`rawget`、`rawlen`、`rawset`、`select`、`tonumber`、`tostring`（沿用 `bindings.rs:669` 剥离堆指针地址）、`type`、`typeof`、`unpack`、`getmetatable`、`setmetatable`、`math`（移除 `math.random` 与 `math.randomseed`！强制一切随机性走显式参数 `rng`）、`string`（沿用 `bindings.rs:684` 拒绝 `%p`）、`table`、`bit32`、`utf8`、`vector`、`buffer`。
- **明确移除／禁止**：`os`、`io`、`debug`、`coroutine`、`gcinfo`、`collectgarbage`、`getfenv`、`setfenv`、`loadstring`、`dofile`、`loadfile`、`newproxy`，以及全部运行时 `rge.*`（`rge.time` / `rge.input` / `rge.entity` / `rge.camera` / `rge.world` / `rge.ui` / `rge.audio` / `rge.geom.build_mesh` / `on_frame` / `on_event` / `emit`）。
- **`require` 限制**：M3B v0.1 仅允许 `require("@rge_gen")` 返回极小只读纯工具表 `RgeGenStd`（`host_version`、`assert`、`assert_eq`、`wrap_u32(a)`、`f32(x)`），拒绝任何外部模块或文件路径，确保单个 `content_sha256` 覆盖 100% 被执行代码（见 §8 D5）。
- **固定种子 RNG（显式第二参数 `rng: GenRng`）**：
  - 由 Rust 以完整 `u64` 种子初始化 `ScriptRng::from_seed(seed)`（SplitMix64 + Xoshiro256** + FNV-1a fork，见 `crates/rge-script/src/rng.rs:17-138`），避免 `u64` 经 Luau IEEE-754 `f64`（仅精确到 `2^53 - 1`）截断（见 §8 D4）。
  - Luau 侧方法（`scripts/types/rge_gen.d.luau`，`--!strict`）：
    ```luau
    --!strict
    export type GenRng = {
        next_u32: (self: GenRng) -> number,
        next_f32: (self: GenRng) -> number,
        next_f64: (self: GenRng) -> number,
        range_f32: (self: GenRng, lo: number, hi: number) -> number,
        range_f64: (self: GenRng, lo: number, hi: number) -> number,
        int: (self: GenRng, lo: number, hi: number) -> number,
        fork: (self: GenRng, tag: string) -> GenRng,
    }

    export type RgeGenStd = {
        host_version: string,
        assert: (cond: any, message: string?) -> (),
        assert_eq: (actual: any, expected: any, message: string?) -> (),
        --- 精确 u32 截断（等价 Rust wrapping_add/wrapping_mul 后取低 32 位）。
        wrap_u32: (x: number) -> number,
        --- IEEE-754 binary32 舍入（用于需要与 Rust f32 逐位对齐的规则）。
        f32: (x: number) -> number,
    }
    ```
  - **遍历确定性约束**：脚本必须使用 `ipairs` 或数值循环 `1..#list` 消耗 `rng` 与生成有序列表；禁止依赖 `pairs()` 哈希表遍历顺序决定输出或抽样次序。

---

## 4 各切片接口详设：迁移决策、Rust 内核签名与 Luau 带标签联合体

所有切片的 Luau 返回类型统一遵循 `docs/13-scripting.md` §5.3：
- 顶层返回值使用 `status` 标签联合体（如 `"ok"` / `"skip"` / `"reject"`）；
- 内部多形态子项使用 `kind` 标签联合体；
- Rust 侧全部标注 `#[serde(tag = "...", rename_all = "snake_case")]` 与 `#[serde(deny_unknown_fields)]`，并在校验器中检查有限性（禁止 `NaN`/`Inf`）、范围、白名单 ID 与唯一性，任何非法字段导致整批原子拒绝。

---

### 4.1 切片 B1：Creative 转台计划（`crates/agf-client/src/creative.rs:597-775`）

#### 迁移决策边界
- **迁入 Luau / 声明式计划**：从参数中选择目标（GLB 标识或内置 preset 及参数）、网格排布（列/行、单格像素尺寸）与有序观察机位列表（机位名、yaw/pitch、FOV、距离倍率）。
- **留在 Rust 内核**：GLB 磁盘读取权限、`mesh_gen::preset_*` / `build_glb` / `audit_glb`、`agf_assets::model::load`、真实包围盒与台座 `Scene`、相机参数安全夹紧（`near`/`far`/pitch）、GPU `Renderer::draw`/`capture`、接触表拼图、输出写盘与 MCP JSON 返回格式。

#### Rust 数据结构与内核签名

```rust
/// 传给转台计划规则的只读输入（无文件路径写权，无 Renderer 引用）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TurntablePlanInput {
    pub requested_glb: Option<String>,
    pub requested_preset: Option<String>,
    pub requested_param: Option<f64>,
    pub allowed_presets: Vec<String>, // ["brazier", "gothic_pillar", "arcane_obelisk", "dungeon_floor"]
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum TurntableSubject {
    Glb { path_id: String },
    Preset { preset: String, param: Option<f64> },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TurntableViewSpec {
    pub name: String,
    pub yaw_rad: f32,
    pub pitch_rad: f32,
    pub fov_y_rad: f32,
    pub distance_scale: f32,
    pub min_distance_m: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TurntableGrid {
    pub cols: u32,
    pub rows: u32,
    pub tile_px: u32,
}

/// Luau 规则原始返回（带标签联合体）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum TurntablePlanResult {
    Ok {
        grid: TurntableGrid,
        subject: TurntableSubject,
        views: Vec<TurntableViewSpec>,
    },
    Reject {
        reason: String,
    },
}

/// 经 Rust 校验后的可执行转台计划（不含 GPU handle 或未授权路径）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TurntablePlan {
    pub grid: TurntableGrid,
    pub subject: TurntableSubject,
    pub views: Vec<TurntableViewSpec>,
}

// Rust 内核函数签名（crates/agf-client/src/creative.rs）
pub fn plan_mesh_turntable_rust(input: &TurntablePlanInput) -> Result<TurntablePlan>;
pub fn validate_turntable_plan(
    input: &TurntablePlanInput,
    raw: TurntablePlanResult,
) -> Result<TurntablePlan>;
pub fn execute_mesh_turntable(
    renderer: &mut Renderer,
    plan: &TurntablePlan,
    out_path: &Path,
) -> Result<serde_json::Value>;
```

**校验不变量**：
- `subject = Glb { path_id }` 时，`path_id` 必须严格等于 `input.requested_glb`（防止脚本伪造读取任意本地文件！）。
- `subject = Preset { preset, .. }` 时，`preset` 必须在 `input.allowed_presets` 内，且 `param`（若有）有限且在合法正区间内。
- `grid.cols * grid.rows >= views.len()`、`1 <= views.len() <= 16`、`64 <= tile_px <= 1024`；每个 `view` 的 `yaw_rad`/`pitch_rad`/`fov_y_rad`/`distance_scale`/`min_distance_m` 有限且在安全范围内，且 `name` 非空不重复。

#### Luau 严格类型定义（`--!strict`）

```luau
--!strict
export type TurntablePlanInput = {
	requested_glb: string?,
	requested_preset: string?,
	requested_param: number?,
	allowed_presets: { string },
}

export type TurntableSubject =
	| { kind: "glb", path_id: string }
	| {
		kind: "preset",
		preset: "brazier" | "gothic_pillar" | "arcane_obelisk" | "dungeon_floor",
		param: number?,
	}

export type TurntableGrid = {
	cols: number,
	rows: number,
	tile_px: number,
}

export type TurntableViewSpec = {
	name: string,
	yaw_rad: number,
	pitch_rad: number,
	fov_y_rad: number,
	distance_scale: number,
	min_distance_m: number,
}

export type TurntablePlanResult =
	| { status: "ok", grid: TurntableGrid, subject: TurntableSubject, views: { TurntableViewSpec } }
	| { status: "reject", reason: string }

-- 导出签名：plan_turntable(input: TurntablePlanInput, rng: GenRng): TurntablePlanResult
```

---

### 4.2 切片 B2：Archive 场景布置计划（`crates/agf-client/src/creative.rs:215-416`）

#### 迁移决策边界
- **迁入 Luau / 声明式计划**：明确按 `scene_id` 与只读槽位清单决定是否装饰（彻底消除 `creative.rs:224` 按盒子尺寸猜 Archive Room 的启发式），选择书架替换槽位、地面/柱/火盆/方尖碑放置列表、火焰 VFX 锚点与灯光 rig 预设。
- **留在 Rust 内核**：`dungeon_meshes()` 网格生成与缓存、`Mat4` / `Shape` 组装、`passthrough` 渲染属性、火焰挂点高度计算（`meshes.brazier_flame_y`）、原子写入 `Scene`（校验失败或 `skip` 时原 `Scene` 零改动）、`ui_host.rs` 与 `agent_session.rs` 共用入口。

#### Rust 数据结构与内核签名

```rust
/// 场景中可用于装饰匹配的只读槽位视图（不暴露 Mesh/GPU handle）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SceneSlotView {
    pub shape_index: usize,
    pub object_id: Option<String>,
    pub has_mesh: bool,
    pub size_m: [f32; 3],
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecorPlanInput {
    pub scene_id: String,
    pub slots: Vec<SceneSlotView>,
    pub allowed_assets: Vec<String>, // ["bookcase", "floor", "pillar", "brazier", "obelisk"]
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DecorOp {
    ReplaceSlot {
        shape_index: usize,
        asset: String,
        color: [f32; 4],
    },
    PlaceMesh {
        object_id: Option<String>,
        asset: String,
        pos: [f32; 3],
        scale: f32,
        yaw_rad: f32,
        color: [f32; 4],
        passthrough: bool,
        align_top_y: Option<f32>, // 如地板 0.02 - fmax[1]，避免脚本读取 mesh bounds
    },
    SpawnVfx {
        vfx: String,              // "brazier_flame"
        anchor_object_id: String, // 必须指向本计划中已放置的 brazier
        offset_y_m: f32,
        scale: f32,
        seed: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum DecorPlanResult {
    Apply {
        rig_preset: String, // "archive_dungeon"
        ops: Vec<DecorOp>,
    },
    Skip {
        reason: String,
    },
    Reject {
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DecorPlan {
    pub rig_preset: String,
    pub ops: Vec<DecorOp>,
}

// Rust 内核函数签名（crates/agf-client/src/creative.rs）
pub fn plan_archive_decor_rust(input: &DecorPlanInput) -> Result<Option<DecorPlan>>;
pub fn validate_decor_plan(
    input: &DecorPlanInput,
    raw: DecorPlanResult,
) -> Result<Option<DecorPlan>>;
pub fn apply_decor_plan(
    scene: &mut Scene,
    plan: &DecorPlan,
) -> Result<DungeonCreativeRig>;
```

#### Luau 严格类型定义（`--!strict`）

```luau
--!strict
export type SceneSlotView = {
	shape_index: number,
	object_id: string?,
	has_mesh: boolean,
	size_m: { number },
}

export type DecorPlanInput = {
	scene_id: string,
	slots: { SceneSlotView },
	allowed_assets: { string },
}

export type DecorOp =
	| {
		kind: "replace_slot",
		shape_index: number,
		asset: "bookcase",
		color: { number },
	}
	| {
		kind: "place_mesh",
		object_id: string?,
		asset: "floor" | "pillar" | "brazier" | "obelisk",
		pos: { number },
		scale: number,
		yaw_rad: number,
		color: { number },
		passthrough: boolean,
		align_top_y: number?,
	}
	| {
		kind: "spawn_vfx",
		vfx: "brazier_flame",
		anchor_object_id: string,
		offset_y_m: number,
		scale: number,
		seed: number,
	}

export type DecorPlanResult =
	| { status: "apply", rig_preset: "archive_dungeon", ops: { DecorOp } }
	| { status: "skip", reason: string }
	| { status: "reject", reason: string }

-- 导出签名：plan_decor(input: DecorPlanInput, rng: GenRng): DecorPlanResult
```

---

### 4.3 切片 B3–B4：沿路 Settlement 规划（`crates/agf-client/src/kit_buildings.rs:574-695`）— 首个 WBC 联动世界生成接缝

#### 现状耦合分析（`7480e123`）
在 `crates/agf-client/src/kit_buildings.rs:597-695` 中，`place_settlements_with` 依次执行：
1. 按 `s.along_road` 查道路，算总长 `total` 与中心弧长 `sc`（`nearest_s`）；
2. 对 `k in 0..s.count`：取 `asset = s.assets[k % len]`、查 `buildings[]` 与 `desc.kit`、算 `along`、取 `(p, t) = road_frame(&pts, along)`、交替 `side = ±1`、派生 `style.seed`；
3. 调用 `kit_building_with_mode` 组装 `KitLods` 并读 `kb.footprint = [w, d]`（注意：`kit_buildings.rs:362, 462` 显示 `footprint` 只取决于 `kit_build::resolve(&kit, form)`，与 `style.seed` 和网格构建无关！）；
4. 算中心 `c`、半径 `radius` 并与 `taken` 判重（`< (r + radius) * 0.85` 跳过）；
5. 算 `face = -left * side`、`yaw = face.x.atan2(face.y)`、五点座高 `seat_height(ground, c, yaw, [w*0.5, d*0.5])`；
6. 输出 `Shape`、`BuildingLod`、`Glow`、`BuildingAnchor`（供后续 `world_forest` 与 `agf-wb-scatter` 消费）与 `stats`。

#### 迁移决策边界
- **迁入 Luau（B4；B3 先保留 Rust 计划生产者完成接缝重构）**：
  - 资产轮换与筛选、缺资产/无 kit 的跳过决策；
  - 沿路位置策略（居中均匀槽位或自定义弧长）、左右侧别交替策略、退线距离（`setback_m`）、门朝向意图（面向道路/背向道路/自定义偏航）以及实例 `style_seed` 派生。
- **留在 Rust 内核（`agf-wb-ground` + `agf-wb-kit` + `agf-client` 放置器）**：
  - 道路折线几何查询（`road_total_length`、`road_nearest_s`、`road_frame` 搬入 `agf-wb-ground`）；
  - `footprint` 预解析（`kit_build::resolve`）与完整 `KitLods` 网格组装（`agf-wb-kit` 的 `kit-building` WBC 块）；
  - 世界坐标 XZ 计算、跨实例/跨 settlement 的邻居重叠拒绝（`taken`）、`GroundField` 五点 `seat_height`；
  - `Shape` / `BuildingLod` / `Glow` / `BuildingAnchor` / `diagnostics` / `stats` 的最终构建与整批原子拒绝。

#### Rust 数据结构与内核签名

```rust
/// 道路与建筑摘要：由 Rust 预计算并显式传入 agf-wb-gen（零闭包、零全局查找）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoadSummary {
    pub id: String,
    pub points: Vec<[f32; 2]>,
    pub width_m: f32,
    pub total_length_m: f32,
    /// settlement.center_m 投影到道路上的弧长（若未给 center_m 则为 total_length_m * 0.5）。
    pub center_s_m: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildingAssetSummary {
    pub id: String,
    pub has_kit: bool,
    /// 若 has_kit == true，由 kit_build::resolve 预解析的 [width_m, depth_m]；否则 None。
    pub footprint_m: Option<[f32; 2]>,
    pub base_style_seed: u32,
}

/// 传给 Luau `plan_settlement(input, rng)` 的纯领域输入（与 Luau `SettlementPlanInput` 逐字段对应）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettlementPlanInput {
    pub settlement_id: String,
    pub count: u32,
    pub spacing_m: f32,
    pub default_setback_m: f32,
    pub settlement_seed: u32,
    pub assets: Vec<String>,
    pub road: RoadSummary,
    /// 按 id 排序的可用建筑目录摘要（使用 BTreeMap 保证规范化序列化）。
    pub buildings: BTreeMap<String, BuildingAssetSummary>,
}

/// agf-wb-gen `gen-settlement` 阶段输入（实现 `Stage::Input`；WBC 块键哈希全部字段）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettlementStageInput {
    pub rule: LuauRuleRef,
    pub seed: u64,
    pub limits: GenLimits,
    pub os_arch: (String, String),
    pub payload: SettlementPlanInput,
}

/// 沿路位置：带标签联合体同时支持逐位 f32 等价的居中槽位与任意弧长规则（见 §8 D3）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum RoadPosSpec {
    /// Rust 内核按 (center_s_m + slot_offset * spacing_m).clamp(0.0, total) 以 f32 计算，
    /// 保证与旧 Rust 路径 0 ULP 逐位一致。
    CenteredSlot { slot_offset: f32, spacing_m: f32 },
    /// 规则显式指定沿路弧长（m），由 Rust 内核 clamp 到 [0.0, total_length_m]。
    AlongM { s_m: f32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoadSide {
    Left,  // +1.0
    Right, // -1.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum FacingSpec {
    TowardRoad,
    AwayFromRoad,
    YawRad { yaw_rad: f32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettlementSkipReason {
    UnknownAsset,
    MissingKit,
    RuleFiltered,
}

/// 单条候选决策（带标签联合体）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SettlementDecision {
    Place {
        instance_index: u32,
        object_id: String,
        asset_id: String,
        road_pos: RoadPosSpec,
        side: RoadSide,
        setback_m: f32,
        facing: FacingSpec,
        style_seed: u32,
    },
    Skip {
        instance_index: u32,
        asset_id: String,
        reason: SettlementSkipReason,
    },
}

/// Luau 规则原始返回（带标签联合体）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum SettlementPlanResult {
    Ok {
        settlement_id: String,
        decisions: Vec<SettlementDecision>,
    },
    Reject {
        reason: String,
    },
}

/// 经 Rust 校验通过的确定性计划（agf-wb-gen `gen-settlement` 阶段输出）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SettlementPlan {
    pub settlement_id: String,
    pub requested: u32,
    pub decisions: Vec<SettlementDecision>,
}

// ---------- 纯 Rust 内核函数签名 ----------

// 1. agf-wb-ground：纯道路几何内核（替代 kit_buildings.rs:542-569 私有函数）
pub fn road_total_length(points: &[[f32; 2]]) -> f32;
pub fn road_nearest_s(points: &[[f32; 2]], p: [f32; 2]) -> f32;
pub fn road_frame(points: &[[f32; 2]], s_m: f32) -> ([f32; 2], [f32; 2]);

// 2. agf-wb-gen：Rust 默认计划生产者（B3）与 Luau 计划校验器（B4）
pub fn plan_settlement_rust(
    settlement: &SettlementDesc,
    road: &RoadSummary,
    buildings: &BTreeMap<String, BuildingAssetSummary>,
) -> SettlementPlan;

pub fn validate_settlement_plan(
    input: &SettlementPlanInput,
    raw: SettlementPlanResult,
) -> Result<SettlementPlan>;

/// Stage 实现：输入含 LuauRuleRef + seed + RoadSummary + BuildingAssetSummary，输出 SettlementPlan。
pub struct GenSettlementStage; // impl Stage for GenSettlementStage

// 3. agf-client（kit_buildings.rs）：纯执行内核，消费已校验计划 + GroundField（替代 &dyn Fn）
pub fn execute_settlement_plans(
    plans: &[SettlementPlan],
    roads: &[RoadDesc],
    buildings: &[BuildingDesc],
    ground: &GroundField,
    first_shape: usize,
    massing: bool,
    diagnostics: &mut Vec<String>,
) -> Result<Placed>;
```

**整批校验不变量（`validate_settlement_plan`）**：
- `settlement_id == input.settlement_id`；`decisions.len() <= MAX_SETTLEMENT_DECISIONS`（如 `input.count.max(1) * 4` 封顶 4096）。
- 每个 `Place`：`asset_id` 必须存在于 `input.buildings` 且 `has_kit == true`；`object_id` 非空且在当前计划内唯一；`setback_m` 有限且在 `[0.0, 200.0]`；`road_pos` 与 `facing` 数值均有限。
- 任意一条不合法 -> 整批返回 `Err(...)`，**绝不部分写入 `Placed` / `world.scene.shapes` / `world.anchors`**。

#### Luau 严格类型定义（`--!strict`）

```luau
--!strict
export type RoadSummary = {
	id: string,
	points: { { number } },
	width_m: number,
	total_length_m: number,
	center_s_m: number,
}

export type BuildingAssetSummary = {
	id: string,
	has_kit: boolean,
	footprint_m: { number }?,
	base_style_seed: number,
}

export type SettlementPlanInput = {
	settlement_id: string,
	count: number,
	spacing_m: number,
	default_setback_m: number,
	settlement_seed: number,
	assets: { string },
	road: RoadSummary,
	buildings: { [string]: BuildingAssetSummary },
}

export type RoadPosSpec =
	| { kind: "centered_slot", slot_offset: number, spacing_m: number }
	| { kind: "along_m", s_m: number }

export type FacingSpec =
	| { kind: "toward_road" }
	| { kind: "away_from_road" }
	| { kind: "yaw_rad", yaw_rad: number }

export type SettlementDecision =
	| {
		kind: "place",
		instance_index: number,
		object_id: string,
		asset_id: string,
		road_pos: RoadPosSpec,
		side: "left" | "right",
		setback_m: number,
		facing: FacingSpec,
		style_seed: number,
	}
	| {
		kind: "skip",
		instance_index: number,
		asset_id: string,
		reason: "unknown_asset" | "missing_kit" | "rule_filtered",
	}

export type SettlementPlanResult =
	| { status: "ok", settlement_id: string, decisions: { SettlementDecision } }
	| { status: "reject", reason: string }

-- 导出签名：plan_settlement(input: SettlementPlanInput, rng: GenRng): SettlementPlanResult
```

---

### 4.4 切片 B5：村屋变体与样式选择（`village_gen.rs` + `building_style.rs`）

#### 迁移决策边界
- **迁入 Luau**：按建筑标识、family（`tudor_house` 或 `thatched_cottage`）、变体索引与 `rng`，决定外形比例（宽、深、台基高、层高、山墙高、挑檐）、烟囱侧别、基础材质色调、材质 `seed_base` 与 `BuildingStyle` 参数。
- **留在 Rust 内核（`agf-wb-kit`）**：所有 `MeshPart`/`ShapeOp` 装配、`safe_bevel`、`"chimney_top"` 挂点、`recenter_and_ground`、`BuildingStyle::sanitized()` 与 `building_style::apply`（屋脊下垂、整体倾斜、木构抖动/数量、挑檐、茅草分层、苔藓、墙体色差），以及 `agf-assets` 的 GLB 编译与审计。**禁止向 Luau 暴露部件名称前缀或可绕过 `sanitized()` 的逐部件变形**。

#### Rust 数据结构与内核签名

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChimneySide {
    Left,  // -1.0
    Right, // +1.0
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum TintSpec {
    Default,
    Rgb { rgb: [f32; 3] },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VillageFamily {
    TudorHouse,
    ThatchedCottage,
}

/// 传给 Luau `plan_village_variant(input, rng)` 的纯领域输入（与 Luau `VillageVariantInput` 逐字段对应）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VillageVariantInput {
    pub building_id: String,
    pub family: VillageFamily,
    pub variant: u8,
    pub base_style: BuildingStyle,
}

/// agf-wb-gen `gen-village-variant` 阶段输入（实现 `Stage::Input`；WBC 块键哈希全部字段）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VillageVariantStageInput {
    pub rule: LuauRuleRef,
    pub seed: u64,
    pub limits: GenLimits,
    pub os_arch: (String, String),
    pub payload: VillageVariantInput,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TudorParams {
    pub width_m: f32,
    pub depth_m: f32,
    pub plinth_h_m: f32,
    pub ground_floor_h_m: f32,
    pub upper_floor_h_m: f32,
    pub gable_h_m: f32,
    pub jetty_overhang_m: f32,
    pub chimney_side: ChimneySide,
    pub plaster_tint: TintSpec,
    pub seed_base: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThatchParams {
    pub width_m: f32,
    pub depth_m: f32,
    pub plinth_h_m: f32,
    pub wall_h_m: f32,
    pub gable_h_m: f32,
    pub chimney_side: ChimneySide,
    pub thatch_tint: TintSpec,
    pub seed_base: u32,
}

/// 带标签联合体：不同建筑家族字段严格分离，无共用可选字段。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum VillageVariantSpec {
    TudorHouse {
        params: TudorParams,
        style: BuildingStyle,
    },
    ThatchedCottage {
        params: ThatchParams,
        style: BuildingStyle,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum VillageVariantResult {
    Ok { spec: VillageVariantSpec },
    Reject { reason: String },
}

/// 经 Rust 校验且 style 已过 BuildingStyle::sanitized() 的确定性计划。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VillageVariantPlan {
    pub building_id: String,
    pub spec: VillageVariantSpec,
}

// ---------- 纯 Rust 内核函数签名 ----------

// 1. agf-wb-kit（village_gen.rs）：参数化纯几何内核，不依赖 Luau
//    既有 preset_tudor_house_styled(v, style) 退化为构造固定 TudorParams 后调用本函数，
//    保持 default_style_matches_previous_glb_hashes 逐字节不变。
pub fn build_tudor_house_kernel(
    params: &TudorParams,
    style: &BuildingStyle,
) -> Result<MeshRecipe>;

pub fn build_thatched_cottage_kernel(
    params: &ThatchParams,
    style: &BuildingStyle,
) -> Result<MeshRecipe>;

// 2. agf-wb-gen：Rust 默认计划生产者与 Luau 校验器
pub fn plan_village_variant_rust(
    building_id: &str,
    family: VillageFamily,
    variant: u8,
    base_style: &BuildingStyle,
) -> VillageVariantPlan;

pub fn validate_village_variant_plan(
    input: &VillageVariantInput,
    raw: VillageVariantResult,
) -> Result<VillageVariantPlan>;

pub struct GenVillageVariantStage; // impl Stage for GenVillageVariantStage
```

**校验不变量（`validate_village_variant_plan` 与几何内核双重把关）**：
- 返回的 `spec` 家族必须匹配 `input.family`（防止 Tudor 槽位被替换成茅草屋破坏世界契约）。
- 所有尺寸有限且在物理合法区间：`width_m ∈ [3.0, 16.0]`、`depth_m ∈ [3.0, 14.0]`、`plinth_h_m ∈ [0.2, 2.0]`、`ground_floor_h_m / upper_floor_h_m / wall_h_m ∈ [1.6, 5.0]`、`gable_h_m ∈ [0.8, 6.0]`；Tudor 满足 `0.0 <= jetty_overhang_m <= min(width_m, depth_m) * 0.2`（保证 `gf_w`/`gf_d` 严格为正）。
- `TintSpec::Rgb { rgb }` 每分量有限且在 `[0.2, 2.0]`。
- `style` 在校验阶段即归约（或要求等于）`style.sanitized()`，几何内核内再次通过 `building_style::apply` 执行 `sanitized()`。

#### Luau 严格类型定义（`--!strict`）

```luau
--!strict
export type TintSpec =
	| { kind: "default" }
	| { kind: "rgb", rgb: { number } }

export type BuildingStyle = {
	sag_m: number,
	lean_deg: number,
	timber_jitter_m: number,
	timber_count_scale: number,
	overhang_m: number,
	thatch_thickness_m: number,
	thatch_edge_noise: number,
	moss: number,
	bevel_m: number,
	plaster_tint_jitter: number,
	plaster_wall_variation: number,
	seed: number,
}

export type TudorParams = {
	width_m: number,
	depth_m: number,
	plinth_h_m: number,
	ground_floor_h_m: number,
	upper_floor_h_m: number,
	gable_h_m: number,
	jetty_overhang_m: number,
	chimney_side: "left" | "right",
	plaster_tint: TintSpec,
	seed_base: number,
}

export type ThatchParams = {
	width_m: number,
	depth_m: number,
	plinth_h_m: number,
	wall_h_m: number,
	gable_h_m: number,
	chimney_side: "left" | "right",
	thatch_tint: TintSpec,
	seed_base: number,
}

export type VillageVariantInput = {
	building_id: string,
	family: "tudor_house" | "thatched_cottage",
	variant: number,
	base_style: BuildingStyle,
}

export type VillageVariantSpec =
	| { kind: "tudor_house", params: TudorParams, style: BuildingStyle }
	| { kind: "thatched_cottage", params: ThatchParams, style: BuildingStyle }

export type VillageVariantResult =
	| { status: "ok", spec: VillageVariantSpec }
	| { status: "reject", reason: string }

-- 导出签名：plan_village_variant(input: VillageVariantInput, rng: GenRng): VillageVariantResult
```

---

### 4.5 远期预留：`scatter-rule` 与 `kit-building` / `compound` 的统一对齐（不进本批）

待 B1–B5 验证通过后，若需要外移 `scatter` 规则策略或 `kit`/`compound` 开口与塔布局意图，沿用完全相同的接缝，不改 `wbc-stage-keys.md` crate 边界：
- **`scatter-rule`**：`agf-wb-gen` 运行 `plan_scatter_rule(input, rng) -> ScatterRulePlanResult`（tagged union：`use_rule` / `skip` / `reject`），经 Rust 校验后产出标准 `ScatterDesc` + 权重覆盖，交由纯 Rust `agf-wb-scatter` 执行采样、碰撞与 `occupied_out` 串联。
- **`kit-building` / `compound`**：`agf-wb-gen` 运行 `plan_kit_form(input, rng) -> KitFormPlanResult`（tagged union：`ok { form, style }` / `reject`），经 `kit::validate_form` 校验后交由纯 Rust `agf-wb-kit` 组装 `KitLods`；移动塔位置仍不重建网格。

---

## 5 开关、默认行为与失败语义（约束 3）

### 5.1 显式开关（默认关闭，走旧 Rust 路径）

在 `crates/agf-client/src/world_builder.rs:801` 的 `BuildOptions` 上增加加法字段（默认 `GenRuleSwitch::RustDefault`）：

```rust
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum GenRuleSwitch {
    /// 默认路径：完全走既有 Rust 生成实现，不启动 GenHost，不改任何现有 WBC 键。
    #[default]
    RustDefault,
    /// 显式开启 Luau 生成规则：按域绑定已加载的 LuauRuleSource（未绑定的域仍走 RustDefault）。
    Luau(LuauGenRules),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LuauGenRules {
    pub settlement: Option<LuauRuleSource>,
    pub village_variant: Option<LuauRuleSource>,
    pub limits: GenLimits,
}
```

Creative 工具（B1/B2）在独立 `CreativeOptions` 上采用同类 `GenRuleSwitch`，默认仍走 Rust 路径。

### 5.2 失败与原子性规则

1. **显式开启 Luau 时失败即中止（fail-closed）**：当调用方显式请求 `GenRuleSwitch::Luau` 且规则出现语法错误、超时/超内存、非法 tagged union 或 Rust 校验拒绝时，直接返回 `Err` 并终止该构建阶段；**绝不静默回退到 Rust 路径**而谎称 Luau 路径通过。
2. **零部分发布**：校验必须在写入 `world.scene.shapes`、`world.building_lods`、`world.anchors` 或 `Scene` 之前整体完成；任何单项错误都保持原状态不变。
3. **热重载（resident session）隔离**：若未来在常驻会话中重载离线生成规则，复用与 `world_hot.rs` 相同的原子提交语义——新规则加载或校验失败时保留上一份已发布的有效世界快照与上一版规则，不留半构建场景。

---

## 6 与既有 `rge-script` M2/M3A 的边界对照

| 维度 | 运行时宿主 `rge-script::ScriptHost`（M2 / M3A Play） | 离线生成宿主 `rge-script-core::GenHost`（M3B） |
|---|---|---|
| 所在层次 | `agf-client` 运行时帧循环 | `agf-wb-gen` 离线构建阶段（无帧循环、无事件队列） |
| 可访问 API | `rge.*`（`time`/`input`/`entity`/`camera`/`world`/`geom`/`ui`/`audio`/`log`/`rng`） | 仅冻结纯 stdlib + `require("@rge_gen")` + 显式参数 `(input, rng)` |
| 状态模型 | 模块持 `state`、`on_reload(old_state)`、事务性 `HostState` | 严格无状态纯调用，模块表加载后冻结，跨调用零状态 |
| RNG 来源 | 按模块名 fork 的 `HostState.rng` | 每次调用显式传入的固定种子 `ScriptRng::from_seed(seed)` |
| 缓存键耦合 | 不参与 WBC | `LuauRuleRef.content_sha256` + `ScriptHostVersion` + `code_key("agf-wb-gen")` 共同进入 WBC 块键 |
| 返回形状 | `docs/13-scripting.md` §5.3 带标签联合体 | 同一 §5.3 带标签联合体规范 + `#[serde(deny_unknown_fields)]` |

---

## 7 后续实现验收契约（批准后执行）

本设计稿**不宣称任何构建或实测通过**；待重构线程批准实施后，每一切片按以下判据验收：

1. **静态类型门禁（CPU）**：所有新增 `.d.luau` 与 `.luau` 规则文件通过 `tools/check_luau.sh --require`（amax `luau-analyze 0.748`，`--!strict` 零错误）。
2. **CPU 等价与隔离单测**：
   - **B1（Creative 转台）**：Rust 默认计划与 Luau 等价规则产出完全一致的 `TurntablePlan`；非法预设、伪造 GLB 路径、越界 tile/视角提前拒绝；既有 `agf-cli/src/mcp.rs` 候选测试保持通过。
   - **B2（Archive 布置）**：Archive 场景下新旧路径 `Shape` 列表（ID、矩阵、`passthrough`、bounds）、`base_vfx`、`lighting_ext` 逐项一致；非 Archive 场景走 `skip` 负控制，零修改。
   - **B3–B4（Settlement）**：在 `snow-monastery.world.json`（含 `settlements[0]`、`pilgrim-path` 与 3 类 kit 建筑）及 `kit_buildings::tests::settlements_place_buildings_facing_the_road_with_lods` 夹具上，对比 `RustDefault` 与 `Luau(bundled_settlement)`：
     - `SettlementPlan` 逐字段一致；
     - `Placed`（`shapes`、`lods`、`anchors`、`stats`）、`diagnostics` 与整世界 `world_digest`（`world_digest.rs:128`）**逐字节一致**；
     - 跨进程构建 digest 一致；坏候选（重复 ID、NaN setback、未知资产）整批拒绝且零部分发布。
   - **B5（Village Variant）**：
     - `default_style_matches_previous_glb_hashes` 保持原默认 GLB SHA-256 逐位不变；
     - `RustDefault` 与 `Luau(bundled_village)` 对全部 Tudor(0/1/2) / Cottage(0/1) 及带 `BuildingStyle` 样本产出完全一致的 `MeshRecipe`、GLB SHA-256、材槽、`chimney_top` 挂点与包围盒；
     - Rivervale 场景 `world_digest` **逐字节一致**。
   - **WBC 键与沙箱隔离测试**：
     - 改 1 字节 `.luau` 规则 -> `content_sha256` 变化，仅对应 `agf-wb-gen` 块 miss；若计划输出不变，下游 `kit-building` / `scatter-rule` 全部 hit（early cutoff）；
     - 改 `GEN_HOST_VERSION` -> `agf-wb-gen` 块 miss，`terrain-*` / `impostor` 100% hit；
     - 脚本内访问 `os`、`io`、`debug`、`rge`、`math.random`、`math.randomseed`、`require("foo")`、或尝试修改模块顶层状态 -> 全部确定性报错；
     - 开 `AGF_WBC_AUDIT=1` 审计，`mismatched == 0`。
   - **工作区测试失败名单**：按名称对比 `logs/desk/amax-failures-baseline.txt`，零新增失败。
3. **GPU / 8 镜头 0 px 门禁（amax / Vulkan / GPU1，pack-free 工作树，基线 `7480e123`）**：
   - B3–B4 与 B5 落地时，在 amax 上对默认 `RustDefault` 与 `Luau(bundled)` 分别跑配对 `pixel-diff`（`base_commit = 7480e123`）：
     - 两条路径均达到 **8 镜头 0 px**；
     - 两条路径的 `world_digest` 逐字节一致；
     - 提交复核 JPEG 与带 `host=amax backend=vulkan` 标注的对照表到 `docs/research/renders/arch-m3b/`。
   - DX12 记为 `pending (leehowpc offline)`，按 NOTICE 05:36Z 不阻塞合入，待 leehowpc 回归后补跑。

---

## 8 待重构线程审阅定夺的点

- **D1 · 批准后的首批实现顺序**：按 CX2 §5 顺序先做 `GenHost` 底座 + B1（Creative 转台，0.5 天）+ B2（Archive 布置），再做 B3–B4（Settlement）与 B5（Village 变体）；或者鉴于 B3–B4/B5 直接打通 WBC 键、`world_digest` 与 8 镜头 0 px，请确认是否先合 `GenHost` + B1（低风险验证 tagged union 与沙箱），再紧接 B3–B4 与 B5，还是直接优先做 B3–B4 / B5。
- **D2 · `rge-script-core` / `agf-wb-gen` 拆 crate 时机**：根 `Cargo.toml` / `Cargo.lock` 改动需由协调人排程（NOTICE 11:14Z/11:17Z，同 `wbc-stage-keys.md` §8 D7）。提议在 M4 拆 crate 窗口打开前，先以 `crates/rge-script/src/gen_host.rs`（无 `HostState`）落地相同签名，待 M4 与 `wbc-stage-keys` 同窗迁出 `rge-script-core` 与 `agf-wb-gen`；若审阅希望直接一步建新 crate，请指示合并窗口。
- **D3 · Settlement 沿路位置 `f32`/`f64` 逐位一致**：Luau 数值为 `f64`，旧 Rust `kit_buildings.rs:629` 按 `f32` 计算 `along`。本文用 `RoadPosSpec::CenteredSlot` 与 `RoadPosSpec::AlongM` 两个带标签分支兼顾“0 ULP 逐位一致”与“任意弧长脚本扩展”；请确认采用该设计（而非仅暴露 `along_m` 并在 Luau 中手动调 `rge_gen.f32()`）。
- **D4 · `u64` 种子跨 Luau `f64` 边界**：`world_seed: u64` 与 `ScatterDesc.seed: Option<u64>` 可能超过 `2^53 - 1`。本文固定由 Rust 以完整 `u64` 构造调用级 `ScriptRng` 作为 `rng` 参数传入，不在 Luau 侧对 `u64` 做浮点算术，仅将天然 `u32` 字段（`settlement.seed`、`BuildingStyle.seed`）以数值暴露并提供 `wrap_u32`。请确认。
- **D5 · 单文件规则 vs 多文件 `require`**：M3B v0.1 禁止任意文件 `require`（仅开放 `@rge_gen`），保证单哈希 `LuauRuleRef.content_sha256` 100% 完备。若后续需要共享 Luau 规则库，再将 `LuauRuleRef` 扩展为有序 `BTreeMap<module_id, content_sha256>` 的预加载包。请确认 v0.1 保持单文件。
- **D6 · 非 WBC 切片（B1/B2）的规则哈希记录**：B1/B2 不进 WBC，但执行日志与返回 JSON 中同样记录 `rule_id`、`content_sha256` 与 `gen_host_version`，保证离线复现可追溯。请确认无异议。
