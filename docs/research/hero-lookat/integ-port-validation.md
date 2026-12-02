# Hero look-at：独立移植候选的 PC 验证

已验证候选 `2a321e795bd447247b1b3ae24e3d2699b0f4f43d`，树 `e0d4a042b8789eb821c27e606fab4f65701a9c7c`，基线 `441fcc97`。两次作业都记录了相同候选及 0 个脏文件。环境为 leehowpc / Windows 11 / `dev-opt`；包装器登记的默认后端为 DX12，但这批作业只构建和跑库测试，没有 GPU 渲染。

| 请求 | 实际命令 | 作业 ID | 结果 |
| --- | --- | --- | --- |
| 001 | `cargo build --locked -p agf-client -p agf-cli --profile dev-opt` | `20261128-193812-44869-integ-hero-lookat-port-658a89` | 退出 0；Cargo 编译 14m14s，desk 端到端 2228.318s |
| 002 | `cargo test --offline --locked -p agf-core -p agf-assets -p agf-client --profile dev-opt --lib --no-fail-fast look` | `20261128-193812-44868-integ-hero-lookat-port-658a89` | 退出 0；Cargo 测试编译 2m33s（另用 `--no-run` 阶段），desk 端到端 2503.549s |

| 库 | 通过 | 失败 | 忽略 | 被筛掉 |
| --- | ---: | ---: | ---: | ---: |
| agf-assets | 1 | 0 | 1 | 204 |
| agf-client | 9 | 0 | 0 | 140 |
| agf-core | 6 | 0 | 0 | 113 |
| 合计 | 16 | 0 | 1 | 457 |

过滤器按名称匹配，16 个通过中包含 4 个相邻但非注视专项的用例。忽略项为 `actor_rig::tests::fighter_head_stays_rigid_with_auto_soft_and_look_at`，没有运行。其余注视专项覆盖 Schema/加载校验、目标骨及偏移、身体 idle 保持、缺省和零权重姿态、限位、平滑及确定性跳时。

## 原始凭据 SHA-256

回执及日志由 desk 保留在 HERO-LOOKAT-INTEG 的 `submit-results`，作业记录按作业 ID 查找。这里不复制原始日志。

| 请求 | 凭据 | SHA-256 |
| --- | --- | --- |
| 001 | `001.json` | `20008566678a63fe7dfb23fb0cc3abd9cc41b985ca052d02a5cec98fd4ba2d9a` |
| 001 | `build.log` | `3870cffdc3dcde2fd37f3e62bf764e9994329cadf5cf42990c9654d81b6b5070` |
| 001 | `lpc-run.json` | `489e0788fe0769748176a74caba39cb09edf31f634c1af9e89bfd5182c7a1f9b` |
| 002 | `002.json` | `8b83e727a49c33fa2154e169e920657abf92ab72ae9e34760bbfc7fbf367026b` |
| 002 | `test-1.log` | `43a84bc0f1392c6010a6075fd9035095c23ad18bcf84b7e6cc710fe1a279f52c` |
| 002 | `lpc-run.json` | `5a2c4d91eb3d2bf57026ff053b1d9ab76e7459e101a3ee1e8e011b6af3f1e65a` |

等待器先前的 `STALLED` 回执保留；desk 已将其确认为排队误判。本次读取正式回执和完成日志，没有重跑。两项通过不代表 refactor 审查、全工作区、默认关闭八机位零像素差、Luau、独占 UI 性能或 Vulkan 门禁已通过。没有新渲染图可归档；旧基座单机位结果不计入本次验证。
