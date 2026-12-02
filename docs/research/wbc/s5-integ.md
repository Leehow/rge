# WBC Slice 5 INTEG 审查

WBC 分支为 `claude/arch-wbc-s5-impostor`，实测候选为 `1167080fe7d9d646bb3b803948b25503556f8bd9`。合并提交 `14f6a82f` 的两个父提交为 WBC `33b87988e29791073eedcb5e080fd4fa354b3f37` 和 realism-2 `d59df8146570e4a52856f515ceac2a53084565d6`。合并由 runner 完成并发布。按协调顺序在 PACKFP 后进入 INTEG。

## 引擎提交

范围为 `d59df814..1167080f` 中修改 `crates/`、`Cargo.toml` 或 `Cargo.lock` 的非合并提交，按从旧到新排列。行数只统计这些路径，启用 Git 重命名检测，每行与该提交的父提交比较。作为审查基准，候选树与 `d59df814` 的净差量为 76 个文件、+13,294 / −11,009 行（包含合并结果，不是下表逐项相加）。

| SHA | 提交标题 | 新增行 | 删除行 |
| --- | --- | ---: | ---: |
| `043bc0448a0286ffce3bc3f9ae9eea96bef88f1f` | Extract agf-geom leaf crate (WBC slice 1, pure move) | 268 | 78 |
| `1adee67dbb3105c809e713df4ab709193368a7ec` | Extract agf-wb-ground and agf-wb-terrain crates (WBC slice 2) | 2247 | 1525 |
| `fa1c223948f405d9dfbc832c519c8683195c2c09` | Rename agf-wb-terrain::gen to terrain_gen for edition 2024 | 3 | 3 |
| `0794604af4cb8f62bc45c23454461cb78075d40d` | Fix world_builder patch rect test and remove unused gradient_noise re-export | 1 | 2 |
| `4c757885c3962779b34bd45a94027c458fdab30f` | feat(wbc): extract pure agf-wb-kit stage crate (WBC kit slice) | 8408 | 7885 |
| `54e232efe88fcac9532d6e82288f4ce1449cbf01` | fix(agf-wb-kit): drop Clone derive on KitGlowOutput (Mesh is Debug, not Clone) | 1 | 1 |
| `f182be3ffb8b5d80d211c34cf47909318dab6cb0` | fix(agf-wb-kit): resolve all 15 clippy -D warnings findings without allows | 88 | 55 |
| `f308354a2f61ad30ee06cac32647d202e5cc66cb` | feat(wbc): extract pure agf-wb-scatter stage crate (WBC slice 4) | 1282 | 906 |
| `3ef3bb7afb6e20926abe2c479d2e274eb450418d` | fix(agf-geom): derive Serialize/Deserialize on BuildingAnchor, Obstacle, Polyline | 4 | 3 |
| `2491f7e3c388a7e6fd664c9f57b6d2deaa114317` | feat(wbc): extract pure agf-wb-impostor stage crate (WBC slice 5) | 831 | 582 |
| `129900633f46d2e2bf13bd853ef62d2c24af23bf` | fix(agf-wb-impostor): name the rendered frame type | 5 | 2 |
| `d1492d1b1724b78f7dc81ffb064022d5d4dde980` | fix(impostor): preserve projected alpha coverage through minification | 223 | 36 |
| `50973d65369205ea1e637dc1291771b68d3d8c2f` | fix(agf-wb-impostor): use as_chunks for fixed-size RGBA8 slices | 4 | 4 |
| `1167080fe7d9d646bb3b803948b25503556f8bd9` | Fix WBC cloth wind sway import after merge | 2 | 2 |

## 合并解决与审查重点

- `agf-assets` 保留 kit mesh 的兼容重导出及原测试。上游旗布的 `HangingCloth` 材质标记与两面顶点 `uv1` 写入落在 [agf-wb-kit 的实际实现](../../../crates/agf-wb-kit/src/kit_mesh.rs#L749)。
- [world_builder](../../../crates/agf-client/src/world_builder.rs#L343) 保留 `BuiltinPatchKind` 与 `GroundPatch`，构建调用使用上游带诊断的入口，同一 `diagnostics` 缓冲区接收离线生成诊断。
- 五个拆分切片覆盖 geometry、ground/terrain、kit、scatter、impostor。`d1492d1b` 还改变 impostor 的烘焙与 mip alpha 覆盖，应单独评审其视觉影响。既有 GPU 对照见[覆盖率证据](../renders/arch-m1-packfp/README.md)，使用临时扫描橡树策略，适用于记录中的两侧提交和资产设置。

## 当前验证

- 两项 leehowpc 作业均运行于合并提交 `14f6a82fe31750750ca0e9f34a8d1321705c2ed9`。047（`20261128-094216-21191-arch-m1-packfp-42d2c5`）执行 `cargo build --locked -p agf-client -p agf-cli --profile dev-opt`，退出 101。048（`20261128-094216-21190-arch-m1-packfp-42d2c5`）在六个阶段 crate 的 `dev-opt` 测试编译阶段退出 101，未执行测试。两项均报 `E0433`，kit 拆分后仍引用了 `agf_core::mesh::WindSway`。
- 合并提交上的 D6 Clippy（`20261128-100124-6410-arch-m1-packfp-42d2c5`）也因同一 E0433 退出 101。修复提交 `1167080f` 改从 kit 已依赖的 `agf-geom` 导入原枚举，不改变旗布风摆行为或 lint 规则。

以下复验均在 leehowpc（原生 Windows 11）对同一干净候选 `1167080f` 执行。六个 crate 为 `agf-geom`、`agf-wb-ground`、`agf-wb-terrain`、`agf-wb-kit`、`agf-wb-scatter`、`agf-wb-impostor`。

| 验证 | 实际命令范围 | PC 作业 ID | 结果 |
| --- | --- | --- | --- |
| 049 构建 | `cargo build --locked -p agf-client -p agf-cli --profile dev-opt` | `20261128-101555-93832-arch-m1-packfp-42d2c5` | 退出 0；Cargo 构建 2 分 18 秒 |
| 050 六 crate 测试 | `cargo test --locked`（上述六 crate，`--profile dev-opt`；先 `--no-run`，再执行） | `20261128-110112-70470-arch-m1-packfp-42d2c5` | 退出 0；29 通过、0 失败、1 忽略（`terrain_gen::tests::terrain_perf`）、0 过滤 |
| D6 六 crate Clippy | `cargo clippy --offline --locked`（上述六 crate，`--all-targets -- -D warnings`） | `20261128-110145-79825-arch-m1-packfp-42d2c5` | 退出 0；Cargo 2.21 秒 |

D6 作业 ID 以原始运行记录中的命令、完整 SHA 和退出码为准；`110112-70470` 是 050 测试，不是 Clippy。上述是候选分支的构建、CPU 测试和 lint 证据，不是 INTEG 验收。审查与 INTEG 门禁待 desk 在 PACKFP 后执行；历史扫描橡树 GPU 对照不替代同候选的集成像素门禁。

## 同步已合入的 PACKFP（`cc8101c9`）

- 对预合并 WBC HEAD `90e5af5e`，以 `cc8101c9..90e5af5e` 重新核对 `crates/`、`Cargo.toml` 和 `Cargo.lock`：上表 14 个 WBC 独有非合并引擎提交不变。以上游 `cc8101c9` 为基准，已解决的合并工作树在同一范围内的净差量为 76 个文件、+13,294 / −11,009 行（启用重命名检测）。PACKFP 上游提交不计入 WBC 清单。
- 冲突仅在 `docs/progress.md`；两侧历史完整保留，无手工引擎改动。新合并候选的 leehowpc `dev-opt` 构建（请求 `051`）和六 crate D6 Clippy 待 runner 推送后执行，INTEG 尚未验收。
