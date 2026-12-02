# ASSET-POLICY-EXTENDS：按世界 `extends` 链解析资产策略与 PACKFP 指纹联动

- 分支：`claude/asset-policy-extends`（基线 `origin/claude/realism-2` `7480e123`）
- INTEG 顺位：紧接 `PACKFP` 之后、`M3B B1/B2` 之前

## 变更摘要

1. **`agf-assets::world` 记录完整 `extends` 链**：
   - 新增 `WorldChainEntry { dir, world_id, path }` 与 `resolve_extends_with_chain`，按根祖先到叶子子世界的顺序返回完整继承链。
   - `WorldDesc` 新增 `#[serde(skip)] pub extends_chain: Vec<WorldChainEntry>` 与 `WorldDesc::policy_chain(base_dir)`；`load_world` 自动填充继承链，`load_world_bytes` 回退为单元素 `(base_dir, desc.id)`。
2. **`agf-assets::asset_resolve` 沿 `extends` 链合并资产策略并覆盖整条链指纹**：
   - 新增 `ResolvedPolicy { policy, source, files, watched_paths, fingerprint }`、`Policy::for_world_chain`、`Policy::for_world_desc`、`Policy::watched_paths_for_chain` 与 `Policy::fingerprint_chain`。
   - 从根祖先到叶子依次加载 `<dir>/<world_id>.asset-policy.json`（若某目录在整条链上没有任何世界专属策略文件，则回退 `<dir>/asset-policy.json`，避免目录默认文件反向覆盖父世界专属策略）。
   - 子策略逐项覆盖父策略同名项：顶层显式字段覆盖父级，未写字段继承父级；`roles` 按角色名合并，同名角色由子策略整体替换（允许用 `{}` 重置父级角色规则），其余父级角色保持继承。
   - `fingerprint` 与 `watched_paths` 覆盖链上所有生效与候选策略文件（含文件内容字节与存在状态），修改、新建或删除链上任意策略文件均会改变指纹。
   - 保留 `Policy::for_world(dir, world_id)` 兼容接口。
3. **`agf-client` 与 `agf-cli` 接入策略链与失效机制**：
   - `WorldAssets::for_world` / `WorldAssets::for_project_chain` 使用完整 `extends` 链；`WorldAssets::fingerprint()` 改为纳入整条策略链的内容指纹 `policy_fingerprint`，从而直接驱动 `world_scatter::build_scatter_incremental` 缓存失效。
   - `world_builder::build_world_in_with`、`world_hot::HotWorld`（含 `load_file`、`reload_from_disk`、`apply_scatter_updates`）及 `agf-cli` `agf assets resolve --world` 均切换为按 `extends` 链解析策略；`HotWorld::reload_from_disk` 在链上任意策略文件变更、创建或删除时触发 `RebuildTier::TerrainCached` 重建。

## 与 PACKFP 合并时的衔接说明（INTEG 位于 PACKFP 之后）

本分支基于 `origin/claude/realism-2`（`7480e123`），尚未包含 `origin/claude/arch-m1-packfp` 引入的 `PackFingerprintTable`。在 INTEG 先合并 `PACKFP`、再合并本分支时，`crates/agf-client/src/world_hot.rs` 中 `PackFingerprintTable` 只需复用本分支已在 `agf-assets::asset_resolve` 提供的公开 API 即可完成联动：

1. `PackFingerprintTable` 保存 `policy_chain: Vec<(PathBuf, String)>`（由 `desc.policy_chain(base_dir)` 传入，替代单一 `world_id`）。
2. `capture_project_and_packs` 用 `Policy::watched_paths_for_chain(&policy_chain)` 将链上每个候选策略文件加入 `proj_files`（保持 `size + mtime` 快速 stat 检查）。
3. `capture_project_and_packs` 用 `Policy::fingerprint_chain(&policy_chain)`（或 `Policy::for_world_chain(&policy_chain)` 逐文件散列 `resolved.files`）写入 `proj_h`，确保链上任意策略文件修改/新增/删除均使 `project` 条目失效并触发 `world_build_cache` 与常驻会话重建。

## 对 `claude/ground`（`3a0feb32` / `0c42c9a3`）临时 `examples/worlds/castle-dragon.asset-policy.json` 的核查结论

当前基线 `7480e123` 中不存在 `examples/worlds/castle-dragon.asset-policy.json`。经核查 `origin/claude/ground:examples/worlds/castle-dragon.asset-policy.json`（引入于 `3a0feb32`，`0c42c9a3` 保持不变）与 `examples/worlds/rivervale.asset-policy.json` 的差异：

- **重复项（合并本分支后无需保留）**：`allow_licenses: ["CC0-1.0"]`、`roles["tree:oak"]`、`roles["prop:weed"]`、`roles["prop:fern"]` 与 `rivervale.asset-policy.json` 完全一致，本分支合并后将通过 `castle-dragon.world.json -> extends: rivervale.world.json` 自动继承。
- **与父策略存在实质差异的条目**：`claude/ground` 额外增加了：
  - `"tree:birch": { "accept": ["tree:broadleaf"] }`
  - `"tree:willow": { "accept": ["tree:broadleaf"] }`
  其 `note` 写明该文件是为 `GROUND terraces review on 7480e123 ... with zero procedural fallback`（绕过审阅渲染时的 `ASSET FALLBACK` 拦截）而加；而父策略 `rivervale.asset-policy.json` 明确注明 `"birch and autumn keep the growth-rule presets"`（刻意保留白桦/垂柳的程序化生长树）。
- **合并后处理建议**：
  - 若 `castle-dragon` 遵循 `rivervale` 的设计语义（白桦/垂柳继续走生长树预设），应在合并后**直接删除** `claude/ground` 上的临时 `examples/worlds/castle-dragon.asset-policy.json`。
  - 若 `castle-dragon` 确实有意覆盖白桦与垂柳以接受 `tree:broadleaf` 扫描树（例如满足零 procedural fallback 审阅约束），则应将其**精简为仅包含覆盖差量**的最小策略文件（仅保留 `roles.tree:birch` 与 `roles.tree:willow`，删除与 `rivervale.asset-policy.json` 重复的 `allow_licenses`、`tree:oak`、`prop:weed`、`prop:fern`）。

## 测试覆盖

- `agf-assets`：
  - `world::tests::castle_dragon_extends_rivervale_with_clouds_dragon_and_rigs`（校验 `castle-dragon` 2 层与 `castle-demo` 3 层 `extends_chain`）
  - `asset_resolve::tests::castle_dragon_extends_rivervale_policy_and_pins_tree_oak_to_procedural`（实仓 `castle-dragon` 子策略继承 `rivervale` 并固定 `tree:oak` 为程序化，以及 3 层 `castle-demo` 传递继承）
  - `asset_resolve::tests::child_world_without_dedicated_policy_inherits_parent_policy_and_resolves_tree_oak`（测试 1：无子策略文件的 2/3 层夹具世界自动继承父策略并解析 `tree:oak`）
  - `asset_resolve::tests::child_policy_overrides_parent_same_named_entries_along_extends_chain`（测试 2）
  - `asset_resolve::tests::changing_any_policy_file_on_chain_changes_fingerprint`（测试 3）
- `agf-client`：
  - `world_assets::tests::castle_dragon_without_dedicated_policy_does_not_fall_back_on_tree_oak`（测试 1：真实 `InstalledPack` + `WorldAssets::tree_species` 端到端）
  - `world_assets::tests::changing_any_policy_file_on_extends_chain_invalidates_world_assets_and_scatter_cache`（测试 3：`WorldAssets::fingerprint()` + `build_scatter_incremental` 缓存失效）
  - `world_hot::tests::hot_world_reload_invalidates_when_any_policy_file_on_extends_chain_changes`（测试 3：`HotWorld::reload_from_disk` 端到端）
- `agf-cli`：
  - `assets::tests::resolve_merges_parent_and_child_policy_for_castle_dragon`（CLI `agf assets resolve --world` 校验 `castle-dragon` 合并 `rivervale -> castle-dragon` 并固定 `tree:oak`）
  - `assets::tests::resolve_inherits_parent_policy_without_dedicated_child_file`（CLI 无子策略文件的夹具世界继承父策略）

## 验证记录

在 `leehowpc`（Windows 11 / RTX 5080 / DX12）上针对提交 `ab69ec2c3880d25957b66903af5305097ba116cf` 通过 desk 请求完成变更 crate（`agf-assets`、`agf-client`、`agf-cli`）及全部直接反向依赖（`agf-render`、`rge-script`、`agf-testkit`）的门禁测试（lpc 自动拆分 `--no-run` 编译与运行两阶段）：

| 请求 | 作业 ID | 范围 | 结果 | 对照 `pc-failures-baseline.txt` |
| --- | --- | --- | --- | --- |
| `001` | `20261127-125058-68688-asset-policy-extends-fd80a5` | `agf-assets` + `agf-client` + `agf-cli`（过滤 `policy`，含集成测试编译） | **exit 0**：`agf-assets` 5/5、`agf-cli` 1/1、`agf-client` 4/4（10 passed / 0 failed） | 0 失败（全绿） |
| `002` | `20261127-125058-68649-asset-policy-extends-fd80a5` | `agf-assets` + `agf-client` + `agf-render` + `rge-script`（`--lib --no-fail-fast`） | `agf-assets` 190 passed / 1 failed；`agf-client` 97 passed / 17 failed；`agf-render` 58 passed / 0 failed；`rge-script` 4 passed / 0 failed（exit 101） | **新增 0 失败**（18 项失败全部为基线已知：`default_catalog_lists_every_library` + 17 项 `live_hall`/`live_ui`） |
| `003` | `20261127-125058-68666-asset-policy-extends-fd80a5` | `agf-cli` + `agf-testkit` + `rge-script`（全目标 `--no-fail-fast`） | `agf-cli` 15 passed / 1 failed；`agf-testkit` 0 failed；`rge-script` 31 passed / 0 failed（exit 101） | **新增 0 失败**（1 项失败为基线已知：`resolve_reports_every_world_role_with_missing_advice`） |

说明：
- 全工作区及 8 机位像素门禁按车道规则留待 INTEG 统一执行（位于 `PACKFP` 之后、`M3B B1/B2` 之前）。
- Mac 侧未执行编译、测试或渲染。

