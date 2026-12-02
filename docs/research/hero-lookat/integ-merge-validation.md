# Hero look-at：合并 `81f81740` 后的 PC 验证（007 / 008）

车道 `claude/integ-hero-lookat` 的合并候选为 `0a44ec2296522380ed034c55718782b55f7e97a3`，Git tree `09f3c3363522559b972b9900ab499902eb2cfe4b`，第二父提交及对照基座为 `81f81740bac9784c23b1e4bf2c422f61241c507c`。请求、desk 回执、LPC 记录与 Git 身份一致；两个作业均在 leehowpc（Windows 11）使用该干净快照，未持有 GPU 槽。记录的 DX12 是默认后端，不是渲染实测。

| 请求 | 实际命令 | PC 作业 ID | 结果 |
| --- | --- | --- | --- |
| 007 | `cargo build --locked -p agf-client -p agf-cli --profile dev-opt` | `20261129-031027-88408-integ-hero-lookat-port-658a89` | 退出 0；Cargo 3m 04s，desk 端到端 1470.905 s |
| 008 | `cargo test --offline --locked -p agf-core -p agf-assets -p agf-client --profile dev-opt --lib --no-fail-fast` | `20261129-031028-88527-integ-hero-lookat-port-658a89` | 退出 101；465 通过、18 失败、12 忽略，desk 端到端 2566.907 s |

008 三个库均完成且未筛选：assets 203/1/5，client 135/17/7，core 127/0/0（通过/失败/忽略）。用 desk 的 `test-failures.py` 提取完整的测试目标名和用例名，与 `ac13bff1` 基线清单逐项比较：18 个失败全部属于已知项，新增 **0**；基线中唯一未出现的 `agf-bin assets::tests::resolve_reports_every_world_role_with_missing_advice` 不在本次库测试范围，不能算恢复。三库并非全绿。

`test-1.log:529` 明确记录 `world_hot::tests::actor_look_at_resident_round_trip_matches_cold ... ok`；合并后的实测覆盖了 A→B→A 驻留往返、冷热场景摘要/角度/关节矩阵一致、旧求解器释放。这是合并候选自身的结果，不是从 005/006 沿用的结论。

下一步移交 desk：以获准的基座/候选对照执行默认关闭时的无私包 `world_digest.all` 和 DX12/release 八机位解码 PNG 零差，按[门禁输入](integ-refactor-conditions.md#分开运行的两类-gate)记录并清空双方外部资产环境变量。007h 启用注视独立审片，使用既定输入、资产和灯光，B 机位保持批准参数。若集成前基座已移动，由 desk 确认并在实际合并候选上取证。007/008 均未生成图像，因此没有缩略图或对比图。正式全工作区、Luau、独占 UI 性能和 Vulkan 不属于本次实测。

## 原始证据 SHA-256

下列为支持目录中相对于 `logs/` 的路径；`desk/lanes/HERO-LOOKAT-INTEG/` 下的凭据保留在该车道。

| 凭据 | SHA-256 |
| --- | --- |
| `desk/lanes/HERO-LOOKAT-INTEG/submit-results/007.json` | `a537429ae25d68a797c52d2459e016a27f61d3d5fd58bb082ce2946985e59b61` |
| `desk/lanes/HERO-LOOKAT-INTEG/submit-results/007-j7myxd26/build.log` | `d61b1942ac3e0f192af1abff465e32f72bfa9a4eb6afa5b8b0f822fe121f6ddf` |
| `lpc-out/20261129-031027-88408-integ-hero-lookat-port-658a89/lpc-run.json` | `944e3d2061754a0121ca2e44a7eb0550e8c8619a86afc9a3e1c330bbabf4f279` |
| `desk/lanes/HERO-LOOKAT-INTEG/submit-results/008.json` | `9c7f2f1c6af5d3dc14b05b6a9ccdab97e293e526747709a78e6145c2f74b7b34` |
| `desk/lanes/HERO-LOOKAT-INTEG/submit-results/008-r4b4ev4k/test-1.log` | `d8e185bfba609e2e70fdc045a3d333f85533f9f418567caa549c72516944cede` |
| `lpc-out/20261129-031028-88527-integ-hero-lookat-port-658a89/lpc-run.json` | `ff0768ba7a028b5dc5fa5c89ab4f00796fc135f52330ffa2013215bfdb7fb33a` |
| `desk/pc-failures-baseline.txt` | `e09ebbf32a7576813271e31236377e89b745e641e8415b01898f32f2608ec242` |
