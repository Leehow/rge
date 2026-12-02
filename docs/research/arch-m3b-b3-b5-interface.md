# ARCH-M3B · B3–B5 离线生成接口与 D3 实施说明

- 审批状态：**已批准（coordinator 16:43Z，工单 `165100-b3b5-approved-d3`）**，附加 **D3 精确 `f32` 透传裁决**；在 WBC 0005 阶段 crate 合入前按 D2 零 `Cargo.toml` / `Cargo.lock` 改动原则以独立可搬迁模块落地生产实现。
- **D3 裁决（coordinator 16:43Z）**：
  - Luau 返回的浮点字段（`AngleSpec::Rad`、`RoadPosSpec::AlongM`、`RoadPosSpec::CenteredSlot.spacing_m`、`setback_m`、以及 `VillageStyleSpec` 全部 11 个浮点字段）**只能原样透传作者给定值，禁止在 Luau 侧做任何浮点算术**。
  - Rust 侧在 `f64 -> f32` 窄化之前对每个原始 `f64` 严格校验 `v.is_finite() && (v as f32) as f64 == v`（`is_d3_exact_f32` / `check_d3_exact_f32`）；不满足则**整批拒绝 Luau 产出并回落至纯 Rust 默认规划器**（记录诊断与 `GenRuleProvenance { backend: "rust_fallback", fallback_reason: Some(...) }`，零部分写入）。
- 生产模块落位（零 `Cargo.toml` / `Cargo.lock` 改动，后续 WBC 0005 合入后纯文件搬迁）：
  - `crates/rge-script/src/gen_host.rs`：`is_exact_f32` / `checked_d3_exact_f32`（零 `agf-*` 依赖，随 `rge-script-core` 搬迁）；
  - `crates/agf-assets/src/village_gen.rs`：纯 Rust 参数化几何内核 `build_tudor_house_kernel` / `build_thatched_cottage_kernel` 与 DTO（`default_tudor_params` / `default_thatch_params`，5 个黄金 GLB SHA-256 逐字节不变）；
  - `crates/agf-client/src/world_gen.rs`：`road` 纯折线核（待迁 `agf-wb-ground::road`）、B3–B5 Raw `f64` 边界与 D3 校验器、双路径开关 `GenRuleSwitch` / `WorldGenRules`（默认 `RustDefault`，Luau 违规拒绝并回落 Rust）与 WBC 阶段键规范化（待迁 `agf-wb-gen`）；
  - `crates/agf-client/src/{kit_buildings,outdoor_world,world_builder}.rs`：B3–B4 `execute_settlement_plans` / `place_settlements_with_rules`、B5 `PatchOptions.village_variant_rule` + early-cutoff 网格缓存、`build_world_*_with_gen`（默认 `RustDefault` 0 px / 逐字节等价）。
- 基线对照：
  - `claude/arch-m3b-b1` @ `da481325`（基于 `claude/realism-2` @ `7480e123`）；
  - WBC 0005 实际已落地的切片接口：`origin/claude/arch-wbc-s1-geom`（`agf-geom`）与 `origin/claude/arch-wbc-s2-terrain`（`agf-wb-ground` / `agf-wb-terrain`），以及 `origin/claude/arch-m1-packfp:docs/research/wbc-stage-keys.md`。

---

## 1 相对 `arch-m3b-b1-interface.md`（`71e667ee`）的五项代码级细化

在按真实源码逐行核查 `kit_buildings.rs`、`village_gen.rs`、`building_style.rs`、`outdoor_world.rs`、`world_builder.rs` 以及 WBC slice 1/2 实际 crate 后，发现初版设计稿在 B3–B5 接入前必须修正以下 5 处耦合/精度隐患：

| # | 发现点（实际代码依据） | 初版设计稿缺口 | 本次细化方案 |
|---|---|---|---|
| **R1** | `crates/agf-assets/src/village_gen.rs:663, 978-1010, 1073-1099, 1188, 1537` | `TudorParams` 仅包含尺寸/烟囱/色调，遗漏了 `v = variant % 3` 驱动的 **4 处结构与命名分支**：`door_x`（`v == 2` 为 `-0.75`）、山墙老虎窗/尖顶柱（`v == 1`）、首层前窗布局（`v == 2` 单右窗 vs 两侧对称窗）及 `MeshRecipe.name`（`tudor_house_v{v}` / `thatched_cottage_v{v}`）。若不纳入，无法与 `default_style_matches_previous_glb_hashes` 保持 0 字节差异。 | 为 `TudorParams` 增加 3 个 D3 离散枚举（`TudorDoorLayout`、`TudorGableAccent`、`TudorGroundWindowLayout`）与 `recipe_name`；为 `ThatchParams` 增加 `recipe_name`。坐标常量 `-0.75_f32`、`±hgw * 0.62` 等全部留在 Rust 几何内核。 |
| **R2** | D3 裁决（Luau 仅返回整数槽位或离散意图标签）与 `crates/agf-client/src/kit_buildings.rs:629` | 初版 `RoadPosSpec::CenteredSlot { slot_offset: f32, spacing_m: f32 }` 仍要求 Luau 在 `f64` 中计算 `k - (count - 1) * 0.5`（偶数 `count` 时为半整数浮点）。 | 改为纯整数槽位 `RoadPosSpec::CenteredSlot { slot_index: u32, slot_count: u32, spacing_m: f32 }`；Rust 内核执行原式 `(center_s_m + (slot_index as f32 - (slot_count - 1) as f32 * 0.5) * spacing_m).clamp(0.0, total)`，彻底消除 Luau 侧浮点算术并保证 0 ULP。同时将 `FacingSpec::YawRad` 统一为 `FacingSpec::CustomYaw { yaw: AngleSpec }`，与 B1/B2 的 `AngleSpec` 契约一致。 |
| **R3** | WBC `wbc-stage-keys.md` R1（阶段 crate 互不依赖） | `BuildingStyle` 在 WBC slice 5 中迁入 `agf-wb-kit`；若 `agf-wb-gen` 直接引用 `agf_wb_kit::BuildingStyle`，会产生 `agf-wb-gen -> agf-wb-kit` 跨阶段依赖，违反 R1 并破坏缓存隔离。 | 在 `agf-wb-gen` 定义纯数据 DTO `VillageStyleSpec`（12 个标量字段，零依赖 `agf-wb-kit`，自带与 `BuildingStyle::sanitized()` 逐位一致的校验与归约）；在 `agf-assets`/`agf-client` 编排层做零开销 `From`/`Into` 转换，**无需修改 WBC 0005 的 `agf-geom` 或 `agf-wb-kit`**。 |
| **R4** | `crates/agf-client/src/outdoor_world.rs:1019-1024, 1210-1278` | `outdoor_world` 的 `styled()` 闭包在 `BuildingStyle::is_identity()` 时直接复用默认缓存网格；若开启 B5 Luau 规则且规则改变了尺寸/色调/烟囱侧别，即便 `base_style` 为默认也必须执行规则。 | `RustDefault` 保持原缓存快速路径零变更；开启 `GenRuleSwitch::Luau` 的 `village_variant` 域时，对全部 6 栋村屋（`tudor-tavern` / `tudor-smithy` / `tudor-manor` / `lakeside-cottage-south` / `lakeside-cottage-north` / `fisherman-cottage`）调用 `gen-village-variant` 阶段，并以 `VillageVariantPlan` 内容哈希做 early-cutoff 网格缓存键。 |
| **R5** | WBC slice 1/2 实际接口（`agf-geom` / `agf-wb-ground`）与 `kit_buildings.rs:542-569` | `origin/claude/arch-wbc-s2-terrain:crates/agf-wb-ground/src/lib.rs` 目前仅导出 `crag`/`noise`/`patch`/`relief`/`rivervale`，尚无道路折线几何函数；同时 `kit_buildings.rs:614` 在 `count > 0 && assets.is_empty()` 时会触发除零 panic。 | 规划在 B3 接入时向 `agf-wb-ground` 增补无 IO、无状态的纯模块 `agf_wb_ground::road`（`road_total_length`、`road_nearest_s`、`road_frame`）；同时在 `SettlementPlanInput` 构建与 `validate_settlement_plan` 中显式拒绝 `count > 0 && assets.is_empty()` 与非法 `slot_index >= slot_count`。 |

---

## 2 与 WBC 0005 阶段 crate 的精确对接图

待 WBC 0005 切片 1–6 合入 `claude/realism-2` 后，M3B 仅新增 2 个薄 crate（`rge-script-core` 与 `agf-wb-gen`）并向 `agf-wb-ground` 追加纯 `road` 模块、向 `agf-wb-kit` 暴露参数化 `build_tudor_house_kernel` / `build_thatched_cottage_kernel`：

| Crate | 变更内容（仅在 WBC 0005 合入后的后续实施票中执行） | R1–R5 隔离核查 |
|---|---|---|
| `rge-script-core`（从 `rge-script` 纯文件搬迁） | `rng.rs`、`value.rs`、`gen_host.rs`（当前已验证零 `agf-*` / `rge-ui` / `HostState` 依赖） | `#![forbid(unsafe_code)]`、`clippy.toml` 禁用 `fs`/`env`/`SystemTime`、无 `[features]` |
| `agf-wb-ground`（WBC slice 2 已有） | 新增纯 `pub mod road`（`road_total_length` / `road_nearest_s` / `road_frame`） | 仅依赖 `agf-geom` + `glam`；零 IO；两线程逐位一致 |
| `agf-wb-gen`（新增并行阶段 crate） | `settlement`（`SettlementPlanInput`/`SettlementPlan`/`GenSettlementStage`）、`village_variant`（`VillageVariantInput`/`VillageVariantPlan`/`VillageStyleSpec`/`GenVillageVariantStage`）与严格校验器 | 仅依赖 `agf-geom`、`agf-wb-ground`、`rge-script-core`；**绝不依赖** `agf-wb-terrain`/`scatter`/`impostor`/`kit`、`agf-core`、`agf-assets`、`agf-client` |
| `agf-wb-kit`（WBC slice 5） | `village_gen.rs` 拆出 `build_tudor_house_kernel(&TudorParams, &BuildingStyle)` 与 `build_thatched_cottage_kernel(&ThatchParams, &BuildingStyle)`；`preset_*_styled` 退化为固定默认参数调用内核 | 保持 100% 纯 Rust、零 `mlua` 依赖；5 个黄金 GLB SHA-256 逐字节不变 |
| `agf-wbc-keys`（WBC slice 2） | 增加 `AGF_WBC_CODE_GEN`（覆盖 `closure("agf-wb-gen")` + `Cargo.lock` + `GEN_HOST_VERSION`） | 改动 `rge-script-core`/`agf-wb-gen` 绝不使 `terrain`/`scatter`/`impostor`/`kit` 失效 |
| `agf-client` | `BuildOptions.gen_rules: GenRuleSwitch`（默认 `RustDefault`）；`kit_buildings::execute_settlement_plans` 消费 `SettlementPlan` + `&GroundField`；`outdoor_world` 接入 B5 双路径开关 | 默认路径零改动；开启 `Luau` 路径 fail-closed、零部分发布 |

---

## 3 细化后的 B3–B4 沿路 Settlement 契约（`gen-settlement`）

### 3.1 Rust 数据结构与纯内核签名

```rust
/// D3 离散角度（与 B1/B2 creative.rs 完全同构，后续统一收拢到 rge-script-core / agf-wb-gen）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum AngleSpec {
    QuarterTurn { turns: i32 },
    Rad { rad: f32 },
}

/// 沿路位置：CenteredSlot 仅传纯整数槽位，彻底消除 Luau 侧 f64 浮点位置算术（D3）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum RoadPosSpec {
    /// Rust 内核执行：
    /// `(road.center_s_m + (slot_index as f32 - (slot_count - 1) as f32 * 0.5) * spacing_m)
    ///     .clamp(0.0, road.total_length_m)`
    /// 与旧 kit_buildings.rs:629 0 ULP 逐位一致。
    CenteredSlot {
        slot_index: u32,
        slot_count: u32,
        spacing_m: f32,
    },
    /// 规则显式指定沿路弧长（m），由 Rust 内核 clamp 到 [0.0, total_length_m]。
    AlongM { s_m: f32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoadSide {
    Left,  // +1.0
    Right, // -1.0
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum FacingSpec {
    TowardRoad,
    AwayFromRoad,
    CustomYaw { yaw: AngleSpec },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettlementSkipReason {
    UnknownAsset,
    MissingKit,
    RuleFiltered,
}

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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum SettlementPlanResult {
    Ok {
        settlement_id: String,
        /// Luau 空表 `{}` 经 `lua_to_json` 转为 JSON `{}`，因此列表字段需支持空对象反序列化为空 `Vec`
        /// （同时拒绝非空对象，保持 fail-closed）。
        #[serde(deserialize_with = "deserialize_luau_vec")]
        decisions: Vec<SettlementDecision>,
    },
    Reject {
        reason: String,
    },
}
```

### 3.2 `style_seed` 32 位回绕与 diagnostics 对齐规则

1. **精确 `u32` 回绕（D4 兼容）**：
   旧 Rust 路径为 `base_style_seed.wrapping_add(settlement_seed).wrapping_add(k.wrapping_mul(7919))`。
   参考规则 `scripts/gen/settlement_default.luau` 使用：
   ```luau
   rge_gen.wrap_u32(rge_gen.wrap_u32(b.base_style_seed + input.settlement_seed) + rge_gen.wrap_u32(k * 7919))
   ```
   每一步加法操作数均不超过 `2 * (2^32 - 1) = 8,589,934,590 << 2^53 - 1`，在 `u32::MAX` 边界下仍与 Rust `wrapping_add`/`wrapping_mul` 100% 逐位一致。
2. **整批原子校验（`validate_settlement_plan`）**：
   - `settlement_id == input.settlement_id`；
   - `input.count > 0 && input.assets.is_empty()` 拒绝；
   - `decisions.len() <= (input.count.max(1) as usize * 4).min(4096)`；
   - 每条 `Place`：
     - `object_id` 非空、长度 `<= 128`、在本计划内唯一；
     - `asset_id` 存在于 `input.buildings` 且 `has_kit == true`；
     - `setback_m` 有限且在 `[0.0, 200.0]`；
     - `CenteredSlot` 满足 `slot_count >= 1`、`slot_index < slot_count`、`spacing_m` 有限且在 `[0.0, 1000.0]`；`AlongM` 满足 `s_m` 有限且在 `[-1000.0, road.total_length_m + 1000.0]`；
     - `CustomYaw` 满足 `AngleSpec::validate()`；
   - 每条 `Skip`：`asset_id` 非空。
   - 任意一条违规 -> 整批 `Err`，零部分写入 `Placed` / `Scene` / `anchors` / `diagnostics`。
3. **`diagnostics` 文本逐字对齐**：
   - `Skip { reason: UnknownAsset, .. }` -> `settlement \`{id}\`: asset \`{asset_id}\` is not a \`buildings[]\` entry; skipped`
   - `Skip { reason: MissingKit, .. }` -> `settlement \`{id}\`: building \`{asset_id}\` has no kit; skipped`
   - `Skip { reason: RuleFiltered, .. }` -> `settlement \`{id}\`: instance {instance_index} (\`{asset_id}\`) filtered by rule; skipped`

---

## 4 细化后的 B5 村屋变体与样式契约（`gen-village-variant`）

### 4.1 R1 隔离的纯数据 `VillageStyleSpec` 与 D3 离散布局枚举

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

/// D3 离散布局意图：取代 village_gen.rs:663/978/1073 的隐式 `v == 1 / v == 2` 分支。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TudorDoorLayout {
    Center,     // door_x = 0.0
    OffsetLeft, // door_x = -0.75
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TudorGableAccent {
    StandardAtticWindow, // v == 0 | 2
    FinialDormerWindow,  // v == 1
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TudorGroundWindowLayout {
    TwinFlanking, // v == 0 | 1: ±hgw * 0.62
    SingleRight,  // v == 2: single window at x = 1.05
}

/// 与 agf_assets::building_style::BuildingStyle 字段 1:1 对应的纯数据 DTO（零依赖 agf-wb-kit）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VillageStyleSpec {
    pub sag_m: f32,
    pub lean_deg: f32,
    pub timber_jitter_m: f32,
    pub timber_count_scale: f32,
    pub overhang_m: f32,
    pub thatch_thickness_m: f32,
    pub thatch_edge_noise: f32,
    pub moss: f32,
    pub bevel_m: f32,
    pub plaster_tint_jitter: f32,
    pub plaster_wall_variation: f32,
    pub seed: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TudorParams {
    pub recipe_name: String,
    pub width_m: f32,
    pub depth_m: f32,
    pub plinth_h_m: f32,
    pub ground_floor_h_m: f32,
    pub upper_floor_h_m: f32,
    pub gable_h_m: f32,
    pub jetty_overhang_m: f32,
    pub chimney_side: ChimneySide,
    pub door_layout: TudorDoorLayout,
    pub gable_accent: TudorGableAccent,
    pub ground_window_layout: TudorGroundWindowLayout,
    pub plaster_tint: TintSpec,
    pub seed_base: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThatchParams {
    pub recipe_name: String,
    pub width_m: f32,
    pub depth_m: f32,
    pub plinth_h_m: f32,
    pub wall_h_m: f32,
    pub gable_h_m: f32,
    pub chimney_side: ChimneySide,
    pub thatch_tint: TintSpec,
    pub seed_base: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum VillageVariantSpec {
    TudorHouse {
        params: TudorParams,
        style: VillageStyleSpec,
    },
    ThatchedCottage {
        params: ThatchParams,
        style: VillageStyleSpec,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum VillageVariantResult {
    Ok { spec: VillageVariantSpec },
    Reject { reason: String },
}
```

### 4.2 校验不变量与黄金 GLB 约束

- 返回的 `spec` 家族必须严格匹配 `input.family`（拒绝跨家族替换）。
- `recipe_name` 必须为非空安全 ASCII 标识（`[a-zA-Z0-9_-]`，长度 `1..=64`）。
- 物理区间全部有限且受限：
  - `width_m ∈ [3.0, 16.0]`、`depth_m ∈ [3.0, 14.0]`、`plinth_h_m ∈ [0.2, 2.0]`、`gable_h_m ∈ [0.8, 6.0]`；
  - Tudor：`ground_floor_h_m ∈ [1.6, 5.0]`、`upper_floor_h_m ∈ [1.6, 5.0]`、`0.0 <= jetty_overhang_m <= min(width_m, depth_m) * 0.2`；
  - Thatch：`wall_h_m ∈ [1.6, 5.0]`；
  - `TintSpec::Rgb { rgb }` 每通道有限且在 `[0.2, 2.0]`；
  - `style` 的 11 个浮点字段必须有限且已在合法范围内（拒绝 NaN/Inf 及越界值；下游 `building_style::apply` 仍执行双重 `sanitized()` 兜底）。
- 对 Tudor `0/1/2` 与 Thatched Cottage `0/1`（默认样式），经 `scripts/gen/village_variant_default.luau` 产出的 `VillageVariantPlan` 喂给参数化内核后，GLB SHA-256 必须逐字节命中 `crates/agf-assets/src/building_style.rs:784-792` 的全部 5 个黄金哈希。

---

## 5 WBC 阶段键规范化与 Early Cutoff 合同

对于 `gen-settlement` 与 `gen-village-variant` 两个 `agf-wb-gen` 块：

```text
stage_input_hash = SHA-256( canonical_json_no_nan(StageInput) )
block_key        = SHA-256( code_key("agf-wb-gen") || "/" || block_kind || "/" || stage_input_hash )
plan_digest      = SHA-256( canonical_json_no_nan(ValidatedPlan) )
```

其中 `StageInput` 覆盖：
1. `rule: LuauRuleRef`（含 `rule_id`、`entrypoint`、`content_sha256`、`host_version`）；
2. `seed: u64`（完整 64 位种子，Rust 侧持有，不以原始整数进入 Luau）；
3. `limits: GenLimits`；
4. `os_arch: (OS, ARCH)`；
5. `payload`（`SettlementPlanInput` 或 `VillageVariantInput`；`BTreeMap` 有序键；**必须在 `serde_json::to_value` 之前经严格 `FiniteFloatValidator` 扫描 `f32`/`f64`**，防止 `serde_json` 将 `NaN`/`Inf` 静默转为 `null`，确保任何非有限浮点均返回 `None` 拒绝写缓存）。

**Early Cutoff 保证**：
- 规则文件改注释/重排局部变量 -> `content_sha256` 变 -> `block_key` miss -> 重新运行 `GenHost` 并校验；
- 若产出的 `ValidatedPlan` 相同 -> `plan_digest` 逐字节不变 -> 下游 `kit-building` 与 `scatter-rule` 全部命中；
- 改动 `GEN_HOST_VERSION` 或 `GenLimits` -> 仅 `agf-wb-gen` 块 miss，不影响 `terrain-*` / `impostor` / 未变化输出的下游块。

---

## 6 本票交付的参考脚本与测试脚手架清单

| 文件 | 角色 |
|---|---|
| `scripts/gen/settlement_default.luau` | `--!strict` B4 沿路 Settlement 默认参考规则（通过 `tools/check_luau.sh --require`） |
| `scripts/gen/village_variant_default.luau` | `--!strict` B5 村屋变体默认参考规则（通过 `tools/check_luau.sh --require`） |
| `crates/rge-script/tests/b3_b5_gen_scaffolding.rs` | `rge-script` 侧 B3–B5 契约与脚手架测试：双 `.luau` 规则 `GenHost` 端到端执行、校验器负控制（未知字段/越界/NaN/跨家族/重复 ID/缺 kit/空 assets/D4 原始 `u64`）、`u32::MAX` 种子回绕、`VillageStyleSpec::sanitized()` 与 `BuildingStyle::sanitized()` 对齐、WBC 阶段键敏感度与 early cutoff、`std::thread::scope` 双线程逐位一致（WBC D6）、以及 5 个黄金村屋预设与风化样式参数等价测试 |
| `crates/agf-client/tests/b3_b5_settlement_scaffolding.rs` | `agf-client` 侧 B3–B4 真实世界夹具脚手架测试：在 `examples/worlds/snow-monastery.world.json`（含 `settlements[0]`、`pilgrim-path` 与 3 类 monastery kit）与 `kit_buildings::tests` 夹具上，验证 Rust 计划路径及（`--features script` 下）`scripts/gen/settlement_default.luau` 经 `GenHost` 产出的 `SettlementPlan` 与现有 `kit_buildings::place_settlements_with` 的坐标、朝向、座高、LOD 链、锚点、`diagnostics` 与 `stats` 逐项一致 |

---

## 7 后续接续路线（WBC 0005 合入后 & B-CLEAN）

1. **WBC 0005 阶段 crate 合入后（B3–B5 实施票）**：
   - 按 §2 抽离 `rge-script-core` 与 `agf-wb-gen`，补入 `agf-wb-ground::road`、`agf-wb-kit::village_gen::build_*_kernel` 与 `agf-wbc-keys` 的 `AGF_WBC_CODE_GEN`；
   - 将本票脚手架中的契约结构体与校验器直接升格为 `agf-wb-gen` 生产模块，接入 `world_builder.rs` / `kit_buildings.rs` / `outdoor_world.rs` 的 `GenRuleSwitch`（默认 `RustDefault`）；
   - 执行全量 `world_digest` 逐字节等价、`AGF_WBC_AUDIT=1` 零不匹配与 8 镜头配对 0 px 门禁。
2. **B-CLEAN（在 B1/B2 走完一轮 INTEG 后单独立票）**：
   - 将 `crates/agf-client/src/creative.rs` 中 B1/B2 默认路径切换为 Luau 规则；
   - 删除 `creative.rs` 中重复的 Rust 策略代码（`plan_mesh_turntable_rust` / `plan_archive_decor_rust` 策略分支），仅保留校验器与纯 Rust 执行内核函数（`validate_*` / `execute_mesh_turntable` / `apply_decor_plan`）。
