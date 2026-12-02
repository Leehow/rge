# Hero look-at：驻留夹具修复后 PC 复验（005 / 006）

候选 `c4c356e4ba352354d69a99260a53011d66448da0`，Git tree `129127b260afa9857d9200e4ab6c760c09fe9298`，基座 `441fcc97011e0c4b0e4e555d497cfef2e3d93b59`。两个 LPC 回执均记录同一干净快照、leehowpc / Windows 11 和 `dev-opt`；记录的默认后端为 DX12，但这两次为 CPU 库测试，未持有 GPU 槽，不是 DX12 渲染证据。

| 请求 | 实际命令 | PC 作业 ID | 结果 |
| --- | --- | --- | --- |
| 005 | `cargo test --offline --locked -p agf-client --profile dev-opt --lib actor_look_at_resident_round_trip_matches_cold` | `20261128-224654-97708-integ-hero-lookat-port-658a89` | 退出 0；1 通过、0 失败、0 忽略、150 筛掉；用例 2.98 s，desk 端到端 378.500 s |
| 006 | `cargo test --offline --locked -p agf-core -p agf-assets -p agf-client --profile dev-opt --lib --no-fail-fast` | `20261128-225459-90897-integ-hero-lookat-port-658a89` | 退出 101；451 通过、18 失败、9 忽略；desk 端到端 522.443 s |

006 三个库均完成且未筛选：assets 201/1/5，client 130/17/4，core 120/0/0（通过/失败/忽略）。用 desk 的 `test-failures.py` 从日志提取带目标名的失败项，与 `ac13bff1` 清单及 [004 回执](integ-refactor-validation.md) 逐名比较：

- 18 个失败都在清单内（1 个资产目录、16 个 live_hall、1 个 live_ui），新增 **0**。清单中的 CLI 用例 `agf-bin assets::tests::resolve_reports_every_world_role_with_missing_advice` 不在本次范围，不能算恢复。
- 相比 004，唯一移出的失败是 `agf-client-lib world_hot::tests::actor_look_at_resident_round_trip_matches_cold`。005 定向和 006 三库日志都明确显示该用例为 `ok`，所以这次验证了 A→B→A 的场景摘要、注视角、关节矩阵与冷加载一致，以及旧求解器释放。004 的失败记录原样保留。

本轮的通过判定仅指驻留回归及三库相对清单无新增失败；三库并非全绿。没有 GPU 输出或可审片图像，没有改动生产代码、资产或基线。下一步由 desk 在认可基座上按[门禁输入](integ-refactor-conditions.md#分开运行的两类-gate)做默认关闭时的 pack-free `world_digest.all` 与 DX12/release 八机位 PNG 零差，再按批准的 007h 输入和资产独立审片。正式全工作区、Luau、独占 UI 性能门禁仍由 desk 执行；Vulkan 未验证。

## 原始证据 SHA-256

`submit-results/` 路径相对于 desk 车道目录；`lpc-out/` 路径相对于支持目录的 `logs/`。失败基线相对于 desk 目录。

| 凭据 | SHA-256 |
| --- | --- |
| `submit-results/005.json` | `fb9f2cdbda0f1da63e58e1d30df73a43d64da4c7cd425441420357c73ab22e6f` |
| `submit-results/005-xs0_6lct/test-1.log` | `13ae067b7807cea5ce3645fbbb81715820c955b1460ebb479ee35059cbd790f9` |
| `lpc-out/20261128-224654-97708-integ-hero-lookat-port-658a89/lpc-run.json` | `b73a70a75fe275782e0bcc20725b0d758232ca63fb1e43a73e2d9b8593583196` |
| `submit-results/006.json` | `16af29a561af550cb900d9aac4eac9e7abb8baa0427e727dd2ab418b309cac13` |
| `submit-results/006-t0v0dtlt/test-1.log` | `0ff3f2237de80958478b86bcafe0e1ad2cedd91427527469491ae43250ae417d` |
| `lpc-out/20261128-225459-90897-integ-hero-lookat-port-658a89/lpc-run.json` | `3f4c9752413acbc4b4dc94560aa55e607bc9b92db594abe72bbe38b294417a43` |
| `pc-failures-baseline.txt` | `e09ebbf32a7576813271e31236377e89b745e641e8415b01898f32f2608ec242` |
