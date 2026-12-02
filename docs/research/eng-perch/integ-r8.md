# ENG-PERCH R8：无资产集成（提交 1）

基线 `81f81740`；只移植 `f06c46c3` 的相关源码及隔离场景数据，以 `bf94c20f` 为支撑脚坐标契约的来源。不合并来源分支，不把模型、贴图、模型库清单或生成动作加入 Git。`perch_acts.rs` 本提交保持单文件，让下一提交可以独立审阅纯移动。

## 运行时

- [例程](../../../crates/agf-core/src/routine.rs)将 `segments[].perch_actions` 编译为例程时间；[客户端](../../../crates/agf-client/src/actors.rs)保留显式 `motion.perch_actions` 的优先级。缺省和空列表都不创建动作层。`anchors[].support_at_m` 是可选的世界空间支撑点，不覆盖路线锚点或模型 pivot。
- [片段加载](../../../crates/agf-assets/src/actor_rig.rs)查找 rig 已有名字、外部动作 JSON 或内置动作。独立动作以 metadata 指定全时段承重脚；普通 rig clip 无该 metadata，由映射选择公共支撑脚。当前架构沿用基线的循环状态驱动，不引入另一分支的连续飞行控制器。仅在 Perch 状态叠加相对首帧的平移／旋转增量。
- [坐标调用边界](../../../crates/agf-core/src/actor_motion.rs)：模型摆位为 M，世界支撑点 P 只经一次 M⁻¹ 送到驱动；仅足部网格顶点经由反归一化 D 和 inverse bind。[飞行驱动](../../../crates/agf-core/src/flight.rs)在动作合成之后解支撑腿，够不到时保留误差，不把误差转给根、脸或挠头爪。关闭时继续旧脚 IK。与 [Unreal 两骨 IK 的效应器参考空间](https://dev.epicgames.com/documentation/en-us/unreal-engine/animation-blueprint-two-bone-ik-in-unreal-engine)和 [Unity 的三关节链目标](https://docs.unity.cn/Packages/com.unity.animation.rigging%401.3/manual/constraints/TwoBoneIKConstraint.html)对照，本实现明确分开目标转换与链求解；不启用骨长伸缩或身体补偿。
- [动作烘焙与检测](../../../crates/agf-core/src/perch_acts/mod.rs)和[刚性两骨 IK](../../../crates/agf-core/src/two_bone_ik.rs)可独立调用。内置 `head_scratch_r7` 仍是 R7，R8 的帽石拟合和尾部调整是隔离审阅样例，不是生产内置动作。动作长度超出 Perch 状态时不在后续非 Perch 状态应用；本提交不重新定义例程跨段及全局偏移合同。

## 审阅样例

`perch_acts_bake` 可单独运行；`perch_castle_review`（包含 `r8_grounding` 模块）和 `perch_ik_review` 只在 `--features review` 时编译。R8 示例命令（在构建机上，经 desk 执行）：

```text
cargo run --offline --locked --release -p agf-client --features review --example perch_castle_review -- OUT wyvern_rig_v2.glb r8_shot_b LIBRARY
```

`LIBRARY` 是 PC 上 0109 已有主堡模型库目录（作业输出内的 `runs/blender-a-0109-blender/library`），也可设 `AGF_PERCH_REVIEW_LIBRARY`，显式路径优先。R7/R8 的 B 镜头模式锁定 0109 的清单 SHA-256 `b56268feb8d444333425c80cdd6191dbd039398b3d7a32b2bc2fc64d9fca1a1e`，再逐个校验主堡条目文件，包括与此前相同的几何缓冲 `54c42cca8db5701fba2235e2f4c87d51ad094b7533f98787d76cfbaef65c825d`。缺库、清单不符、模型文件不符均直接报错退出；没有备用库或替代主堡。旧的非 B 通用诊断使用其单独锁定的 showcase-kit 库。

[隔离世界](../../../examples/worlds/headscratch-r8-shot-b-review.world.json)中的相机描述与 `bcfbcdfd` 的 007h B 条目完全一致：eye `[-14.346, 21.511, 127.057]`，target `[53.1, 94.2, -37.6]`，248.5 mm / 24 mm。处理样例也读同一个描述；接触和动作条带从固定机位原图裁切，不再另挪近机位。隔离场景不复制成片的全世界、sky 与色调配置，不等价于正式镜头实拍。

### 条件 2：独立 Actor Motion Schema 支持 `perch_actions`

`agf-actor-motion-v0.1` 对应 Rust 的 `MotionDesc`（`actors[].motion`）。动作数组可省略或为空；每项必填 `clip` 和驱动循环时间 `at_s`，淡入、淡出默认各 0.35 s，速度默认 1.0。运行时仍负责解析 clip、检查动作时间重叠，以及在数组非空时要求 `flight`。这不是例程片段使用的 `start_s`，也不改变世界 Schema 对 `motion` 的验证范围。

[`actor_motion_schema_accepts_optional_perch_actions`](../../../crates/agf-assets/tests/actor_motion_schema.rs) 使用实际独立 Schema 与 `MotionDesc`，覆盖字段缺省、空数组、最小和完整条目、Rust 默认值及序列化，并拒绝不合法类型、缺少必填字段、越界数字及例程专用字段。合并后的 leehowpc 定向回归和 CLI 构建由 desk 派发；此前作业不覆盖该 Schema。

### 条件 4：审阅模型库文件缺失或 SHA-256 不符时明确失败

R7/R8 的 B 镜头在世界构建前验证固定清单及主堡条目。缺文件时给出文件路径和明确的 missing 诊断；SHA-256 不符时保留 `ASSET_HASH_MISMATCH`、文件路径以及实际和预期摘要。任一错误都中止审阅，不启用备用库或替代主堡。

[`perch_review_library`](../../../crates/agf-client/tests/perch_review_library.rs) 的两个用例共用样例实际调用的预检函数，仅用临时目录：`perch_review_library_missing_mesh_fails_explicitly` 删除几何缓冲；`perch_review_library_mesh_sha256_mismatch_fails_explicitly` 改写同长度缓冲、保留原始清单和摘要。两者先确认完整夹具能通过预检，不依赖真实模型库或 GPU。

desk 010、011 均实测同一干净提交 `2d9f5dd45ea1cba302f17cc874ab8df5419ad1fa`（源码树 `887f71681e9d3c2ae085ce9dc0167cd85607991b`，leehowpc / Windows 11，`dev-opt`，启用 `agf-client/review`）。

| 请求 | leehowpc 作业 ID | 实测结果 |
| --- | --- | --- |
| 010 | `20261129-065047-80769-integ-eng-perch-b9ce27` | `agf-client --no-run` 退出 0，生成 `perch_review_library` 测试可执行文件；未运行测试 |
| 011 | `20261129-065047-80978-integ-eng-perch-b9ce27` | `--test perch_review_library perch_review_library_` 退出 0；上述两个用例各通过一次，0 失败、0 忽略、0 过滤 |

证据路径相对于 desk 的 ENG-PERCH-INTEG 车道目录：

| 证据 | SHA-256 |
| --- | --- |
| `submit-results/010.json` | `e83543c3b24a7d8245e40de7ca66e0a9b81afc167d3b7e3a928ef3c5f3a048c3` |
| `submit-results/010-9cj4iatm/test-compile.log` | `d24095651094e5b6af9e0d68b0fa3847b59305108c621667d7171c07830cf50c` |
| `submit-results/011.json` | `fefd0b85f1379fc2e1ab91f78a61e0c915e3c1be0852f7545a744b9641cb79c1` |
| `submit-results/011-4eblag9m/test-1.log` | `cf3be7330a97cc99ffb0fddecaaed8ea19ca18a50963ac785dcaf3f39042da73` |

010–011 只验证条件 4 的编译和 CPU 错误路径，不运行真实主堡模型库、渲染或正式集成门禁。下文 007–009 及对应审查补丁仍指较早的引擎候选，不包含本条件的后续变更。

## NEW-WORLDS

- `examples/worlds/headscratch-r8-shot-b-review.world.json`

## 初次移植的验证

- 静态检查：Rust 源文件由 `rustfmt --emit stdout` 解析；Cargo 离线元数据显示两个 GPU 审阅入口由 `review` 隔离；核对 007h B 相机 JSON 和 0109 清单摘要；`git diff --check` 无错误。
- desk 请求 001–003 在初次移植提交 `ff347348` 上全数退出 0；随后的模块拆分提交 `006ac421` 在请求 004–006 中报 E0599。恢复 `anyhow::Context` 导入后重新执行原验证，见下方。
- `perch_routine_maps_action_time_and_support_without_overriding_explicit_actions` 检查客户端段内时间转换与支撑点读取。

## 条件 (b)：飞行驱动只对世界支撑点 P 应用一次 M⁻¹

- **直接覆盖**：[`perch_action_world_contact_hits_cap_without_moving_the_body`](../../../crates/agf-core/src/actor_motion.rs#L620)（`crates/agf-core/src/actor_motion.rs:620`）使用非单位、偏移的 AABB 和有平移、旋转及缩放的模型摆位 M。它将世界帽石点 P 传给 [`set_perch_contact`](../../../crates/agf-core/src/actor_motion.rs#L485)，由该入口以 M⁻¹ 转换一次；[`flight.rs:578`](../../../crates/agf-core/src/flight.rs#L578) 接收已转换的目标，[`flight.rs:1044`](../../../crates/agf-core/src/flight.rs#L1044) 在动作叠加后用它锁承重脚。用例再把蒙皮后的脚底映回世界空间，与原始 P 比较，断言 181 个可达样本的最大误差 ≤ 1 mm；两个不可达样本验证根骨、头部及左脚踝不受补偿。
- **相关回归，不直接覆盖条件 (b)**：[`flight_perch_actions_zero_diff_when_empty_and_blends_when_active`](../../../crates/agf-core/src/actor_motion.rs#L727)（`crates/agf-core/src/actor_motion.rs:727`）直接调用驱动，对照空动作列表的逐位等价及启用 R7 后相对首帧的平移、旋转叠加；它不设置世界支撑点，也不验证 M⁻¹ 或 1 mm 门槛。

leehowpc 008.1（`20261129-055216-61136-integ-eng-perch-b9ce27`）中两项均通过。直接覆盖用例在 181 个合成可达样本上的最大接触误差为 **0.009 mm**（门槛 **1 mm**）；两个不可达样本的最大额外根骨位移为 **0.000000 m**（日志精度）。

## 拆分修复后复验

007–009 已在 leehowpc（Windows 11 原生，`dev-opt`）完成：CLI 构建通过，`perch` 与 `two_bone_ik` 定向测试无失败，启用 `review` 的测试目标编译通过但未运行。各阶段与回执退出码均为 0；实测对象是同一干净引擎候选 `d7a04f88c2fbb831847789cb62f9014e52fce3e3`，Git 源码树 `324942fe1a58ca5790b934112b64b3f4598c9288`，而非后续文档提交。

| 请求 | 验证 | leehowpc 作业 ID | 实测结果 |
| --- | --- | --- | --- |
| 007 | `agf-cli` 构建 | `20261129-055216-61135-integ-eng-perch-b9ce27` | 通过 |
| 008.1 | client/core 库测试，`perch` | `20261129-055216-61136-integ-eng-perch-b9ce27` | client 1、core 22 项通过；0 失败、0 忽略 |
| 008.2 | client/core 库测试，`two_bone_ik` | `20261129-060242-2345-integ-eng-perch-b9ce27` | client 无匹配，core 6 项通过；0 失败、0 忽略 |
| 009 | client，`review` 特性，`--no-run` | `20261129-055234-68754-integ-eng-perch-b9ce27` | 编译通过，日志列出 13 个测试可执行文件，未运行 |

两组过滤器有重叠，计数不相加。条件 (b) 的接触误差见上节；计数和数值在记录精度上与拆分前 001–003 一致。

原始回执与日志保存在 desk 的 ENG-PERCH-INTEG 车道；下列路径相对于车道目录。各回执的 `jobs[].record` 指向对应的原始 PC 作业记录。

| 日志 | SHA-256 |
| --- | --- |
| `submit-results/007-kj5zfw3z/build.log` | `8fef9a4a37bab27ced910fed72b5682f2dcdeb2d3a84f350006b98f205619090` |
| `submit-results/008-jfy5nkai/test-1.log` | `c51f7babbdc238959e3b35ecc5f0b4011b94f8fb48b6063db527397e98e3ded0` |
| `submit-results/008-jfy5nkai/test-2.log` | `e092401dcdbbc3217b71f1157dd640aae08e97d16f6767fd2c489ac42dfa0a67` |
| `submit-results/009-c0onrqo4/test-compile.log` | `59241b61d3daacbecc191a9698cb9baf267fdd8beb7e8cad6d9f5ad0c003aec2` |

### 重现累计引擎审查补丁

以下命令从原始基线与实测候选的 Git 对象重建历史审查补丁，仅包含 `crates/` 和根目录 `Cargo.*`（18 个文件，+12,848 / −16）。这不是当前分支或合并后的完整差异。

```sh
git diff --binary --full-index -M 81f81740bac9784c23b1e4bf2c422f61241c507c d7a04f88c2fbb831847789cb62f9014e52fce3e3 -- crates/ 'Cargo.*' > /tmp/integ-r8.diff
shasum -a 256 /tmp/integ-r8.diff
```

SHA-256：`093f39cb8f629565ba3c03ebfcda51a3b845e7e23decfcf2d8f7d6eca174f609`。重建输出与原审查文件逐字节相同；原文件在已验证候选树上通过 `git apply --check --reverse`。

该结果仅覆盖构建和定向回归。007–009 均未渲染、没有图片；R8 实景验收、正式 DX12 无私包 release 八机位像素门禁和 Vulkan 未运行，本批证据不替代它们。补丁待 refactor 审查；正式合并由 desk 处理。
