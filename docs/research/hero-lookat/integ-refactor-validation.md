# Hero look-at：refactor 候选 PC 回执（003 / 004）

候选 `519b919fc314a02c186ced8f3d2da0725d5d0a55`，Git tree `655648b8196f299bcd8b5661035f0aeb7b1f5e26`，基座 `441fcc97`。两条作业均记录为 leehowpc / Windows 11、零脏文件。作业记录的默认图形后端是 DX12，但这是构建及库测试，不是 DX12 渲染验证。

| 请求 | 实际命令 | PC 作业 ID | 结果 |
| --- | --- | --- | --- |
| 003 | `cargo build --locked -p agf-client -p agf-cli --profile dev-opt` | `20261128-212215-12806-integ-hero-lookat-port-658a89` | 退出 0；Cargo 1m10s；desk 端到端 722.492s |
| 004 | `cargo test --offline --locked -p agf-core -p agf-assets -p agf-client --profile dev-opt --lib --no-fail-fast` | `20261128-212215-12704-integ-hero-lookat-port-658a89` | 编译成功，测试退出 101；450 通过、19 失败、9 忽略；desk 端到端 540.083s |

004 分库：assets 为 201/1/5，client 为 129/18/4，core 为 120/0/0（通过/失败/忽略）。三个 crate 均未按名称筛选，未运行 CLI 测试。相对 desk 的 `ac13bff1` 已知失败清单，18 个失败名称重合（1 个资产目录、16 个 live_hall、1 个 live_ui）；清单上另 1 个 CLI 用例不在此次命令范围内，不计为恢复。目标环与参数范围、目标骨的基础动画采样、固定时刻三种查询顺序和亚 Hz 取样均通过。忽略的 fighter 骨架测试未运行。

## 唯一新增失败：驻留往返未进入重载

`agf-client-lib world_hot::tests::actor_look_at_resident_round_trip_matches_cold` 在首次冷加载后取样时，查不到 `hero`，于 [world_hot.rs:2489](../../../crates/agf-client/src/world_hot.rs#L2489) 对 None 解包。尚未执行 A→B→A、旧求解器释放、digest 与矩阵逐位等值断言。

源码与资产可解释该现象：测试复制的 `Knight.glb` JSON chunk 声明了外部图片 `knight_texture.png`；`hero` 设置了 `motion`，走 [actor_rig.rs:38](../../../crates/agf-assets/src/actor_rig.rs#L38) 的自包含 GLB 路径。该路径拒绝外部 URI，而 [actors.rs:724](../../../crates/agf-client/src/actors.rs#L724) 记录加载错误并跳过 actor。PC 日志只记录了缺失 actor 的 panic，未打印加载诊断。只复制 PNG 不会改变自包含检查。

**下一步**：在独立修复工单中改用自包含的小型蒙皮 GLB fixture，并让缺失 actor 时输出诊断；不变更生产加载策略或减弱断言。修复提交后先用 desk 定向验证驻留往返，再复跑三库门禁。两者通过才启动认可基座上的 pack-free DX12/release digest 与八机位零差，以及单独的 007h 启用审片。本工单没有渲染输出，不提交图片；没有提交下游渲染请求，也未将旧候选的结果算入本次。

## 原始证据 SHA-256

回执及日志保存在对应的 desk lane 和作业记录目录；下列路径均为相对路径。

| 凭据 | SHA-256 |
| --- | --- |
| `submit-results/003.json` | `e8c27e24912d8cf710c4bf3203d0db051304bf778cb1f6423f5dab2e9ca11462` |
| `submit-results/003-dw7bbods/build.log` | `8201b1a79af21cae0c36911d41a7e3b158bc55f41ddef906891db69726b52dd0` |
| 003 `lpc-run.json` | `4c420d5cfa984a68d49feca5af3f7bf5fd26c273f9a3b349cf7c998ffa4f719a` |
| `submit-results/004.json` | `a3ac4563cc93dd6af917527f6ca60f4f3548f92d27172fb84fc7932a02083a20` |
| `submit-results/004-ee2k8j2q/test-1.log` | `3135ca94051f3c8ff825237c4ef56e764c436ba2bc1c90303faea895b8706d85` |
| 004 `lpc-run.json` | `525ce49db9a93a8ca2c72601868f91ffb13e82dd5c1e5fdf418bd8e7a67c09ba` |
| `pc-failures-baseline.txt` | `e09ebbf32a7576813271e31236377e89b745e641e8415b01898f32f2608ec242` |
