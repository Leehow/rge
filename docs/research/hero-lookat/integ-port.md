# Hero look-at：realism-2 独立移植

目标车道：`claude/integ-hero-lookat`，工单固定基线 `441fcc97`。源提交的唯一父节点是 `9661a53b`；仅搬运这两个提交之间的 `crates/` 与 `schemas/` 文件差分，没有合入源分支、其 showcase-engine 历史或其他切片。

| 源提交 | 提交标题 | crates 文件 | 已移植？ | 原因 |
| --- | --- | --- | --- | --- |
| `c91aaf3a` | agf-client/core/assets: wire actors[].look_at for world-cinematic actors | `agf-assets/src/world_cinematic.rs`、`agf-client/src/actors.rs`、`agf-core/src/actor_motion.rs`、`agf-core/src/look_at.rs` | 是 | 唯一获准的实现与测试增量；同时原样移植 `schemas/agf-actor-motion-v0.1.schema.json` 和 `schemas/agf-world-v0.1.schema.json`。 |
| `04300d48` | hero-lookat: add 0-px pixel-diff review evidence for look_at engine slice | 无 | 否，引用原证据 | 只含旧基座的图与报告，不是本集成候选的证据。原提交的 `docs/research/renders/hero-lookat/pixel-diff-006/summary.json` 记录 leehowpc/DX12、无私有包、`overview_day` 的单机位无损 PNG 0 像素差。 |

## 依赖和默认行为

- 未发现目标基线缺少的依赖。演员世界描述及加载、骨架映射、合成骨架、`Rig::pose/world`、ActorMotion、LookAt、routine/path、脚本位姿覆盖均已在 `441fcc97`。补丁只发生行偏移；将源补丁反向应用于六个候选文件的临时副本，逐个与基线 blob 比较，全部字节一致。无 Cargo、世界/资产、渲染器或 shader 改动，无需 showcase-world、WEATHER 或其他车道切片。
- 新的世界级 `actors[].look_at` 默认缺省，只有显式配置才接上目标；内容文件未变。源测试覆盖目标骨骼/偏移、idle 不改、限位、平滑、权重 0 和跳时确定性。
- **审查重点**：源补丁也改变了共用 LookAt 求解器，以及 `motion` 存在但不驱动身体时的 `clip` 选择。旧的玩法路径可以主动给 `motion.look_at` 设置目标（见 `crates/agf-client/src/play/session.rs:216`）；这不是新字段默认关闭所能覆盖的路径。旧基座的单机位结果不证明所有未配置新字段的玩法姿态字节一致。本文保留精确源切片，将这一差异交 refactor 审查，不用旧结果代替本候选的 0 px 门禁。

## 审查和验证

- [引擎审查差分](integ-port.diff) 用 `git diff --no-ext-diff --binary 441fcc97 -- crates 'Cargo.*'` 生成。Schema 在同一候选中，另见 `git diff 441fcc97 -- schemas`。
- 本轮通过 `git diff --check`、源增量反向应用后与基线逐文件 `cmp`，以及两个 Schema 的 JSON/可选字段静态检查；没有在 Mac 编译、运行 Rust 测试或渲染。
- leehowpc 等 runner 发布本次提交后发起：001 为 `dev-opt` 构建（`agf-client`、`agf-cli`）；002 为 `dev-opt` 定向库测试（`agf-core`、`agf-assets`、`agf-client`，过滤 `look`，与源车道同一筛选）。两项均已完成，见[实测结果和凭据](integ-port-validation.md)。refactor 审查后由 desk 运行正式默认关闭像素门禁；本车道不自行合并。

## 007h 诊断复验

- 新增 `hero_lookat_007h_yaw_limit_telemetry`：在英雄绑定姿势上驱动目标越过 60° yaw 限位并跨越背后的 ±180° 接缝；检查确实触限、无反转或跳变、求解器与实际头颈输出均在 ±60° 内。此测试只产出遥测，不渲染。
- eye movement not separately verified (rig has no eye bones; eye columns are a head-direction proxy).

## NEW-WORLDS

- `examples/worlds/diag/hero-lookat-review.world.json`
