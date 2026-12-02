# Hero look-at：refactor 条件及 desk 门禁输入

## 行为合同

- `actors[].look_at.target` 必须是解析后同一世界中的 actor ID；拒绝自指和任意长度的循环（无论是否指定骨骼）。合法的多级目标链仍可用。
- `bone` 从目标的基础动画姿态取样：保留 clip、clip mix、locomotion 或 flight 等原有身体动画，跳过目标自身的 look-at 层；再应用目标 world transform 和世界空间偏移。目标未指定骨骼或骨骼解析失败时仍按原逻辑取目标中心。运行时切断姿态求值对其他注视求解器的依赖，不靠递归深度兜底；驻留替换后旧 solver 不应被回调持有。
- `tick_hz ∈ (0, 240]`（包括小于 1 的正数）、`smooth_s ≥ 0`（0 即即时）、`weight ∈ [0, 1]`。Yaw、对称 pitch 及各方向 pitch 覆盖限位均在 `(0°, 180°]`。Yaw give-up 不得小于 yaw 限位；pitch give-up 不得小于生效的上/下限位中较大的那个；give-up 仍不超过 180°。跨字段和目标 ID 关系由 Rust 校验，不依赖 JSON Schema 表达。
- `classify_world_diff` 单列 `actors[].look_at`，对每个 actor ID 比较；仅改这个层时不同时标 `actors`。仍走 `TerrainCached`，因为目标绑定和固定 tick 历史必须随 actor bundle 重建。驻留测试实际改磁盘上的 world，A→B→A 后逐次与新载入的 bundle 比较场景 digest、角度与关节 palette；也检查旧 solver 已释放。对没有本字段的输入，旧的 actor diff 分类和绑定路径保持不变。

实现对照：[Godot 的 SkeletonModifier3D](https://docs.godotengine.org/en/stable/classes/class_skeletonmodifier3d.html) 将修饰放在 AnimationMixer 之后，支持区分基础动画与修改后姿态；AGF 特意在 target 端读取前者。[Rust Mutex](https://doc.rust-lang.org/std/sync/struct.Mutex.html#method.lock) 不保证同线程第二次锁能返回；所以 schema/加载期拒绝环与运行时不进入目标 solver 各自保留。

## 分开运行的两类 gate

| 用途 | 世界／输入 | 机位和判定 |
| --- | --- | --- |
| 默认关闭，不改现有基线 | `examples/worlds/rivervale.world.json`；使用 `examples/scene-gate/showcase-sky-review.cameras.json` | `concept_castle`、`road_approach`、`aerial_three_quarter`、`dragon_orbit` |
| 默认关闭，不改现有基线 | `examples/worlds/castle-dragon.world.json` | `castle_road`、`dragon_orbit`、`dragon_chase`、`road_lookup` |
| 启用注视，供协调员审片（不进默认关闭像素对） | 007h 产线输入：以 `examples/worlds/showcase-v6-dragon-visit.world.json` 为底板、由拍摄脚本生成临时 world；`hero.look_at` 指向 `dragon/head`。原脚本快照 `4729b189` 的 `tools/capture_dragon_visit_007b.py:20` 注入此字段，007h 经 007g/007f 复用该步骤。 | A：`cam_107` / path `dragon_visit`，重点看主角头颈随龙转动；B：`dragon_visit_pov`；C：`dragon_visit_departure`；另有 B 独立特写 `dragon_visit_b_close_review`，不进母版。后三者也是同一启用注视的拍摄输入，不当作未启用控制。机位、时间和资产戳见 `claude/shot-dragon-visit-wind` 的 `docs/research/shot-dragon-visit/engine/007h-4k/capture-summary.json`。 |

- 集成分支已有的生产 world JSON 未发现顶层 actor 注视字段；没有为审片复制拍摄专用数据，也没有合入镜头分支。旧玩法的 `motion.look_at` 仍见 `castle-demo.world.json`、`castle-tactical.world.json`（在 `append.actors`）；`castle-demo.play.json` 与 `castle-tactical-demo.play.json` 的 `hero.look_at_actor` 是旧玩法接线，不是电影 world 顶层字段。此轮收紧了共用求解参数，因此不拿默认关闭八镜证明所有旧玩法姿态不变。
- 默认关闭对照：如需合并，先由 desk 在认可的 realism-2 基座上出候选。两侧使用相同输入、场景时刻、leehowpc / DX12 / release 及 pack-free 环境（打印并清空 `AGF_PACK_DIR`、`AGF_PROJECT_ASSETS`、`AGF_DECAL_ATLAS`）。比较同世界 `world_digest.all` 及八机位解码 PNG，要求 digest 相同、改动像素为 0；按工单只作首轮，不因失败反复跑或改基线。启用审片应另用各镜头的已批准输入、资产和灯光，避免裸底板/首帧掩盖平滑跟踪。
- 本项实现与测试已写；leehowpc 003（`dev-opt` 构建）与 004（`dev-opt` 三库测试）由 runner 发布提交后投递。候选 `519b919f` 的 [PC 回执](integ-refactor-validation.md) 已收齐：构建通过，三库测试有一个基线外失败（驻留 fixture 在冷加载后找不到主角）。该用例通过前，不启动 digest、像素和启用审片。旧候选 001–002 结果不沿用为本提交结果。
