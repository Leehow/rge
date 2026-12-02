# SMAA 1x 评审修订 · leehowpc 回件 003–005

被测提交为 `claude/integ-bevy-smaa@60c36516a4219d47265e5cfe0d221341e1f81233`，车道基座为 `441fcc97`。三个请求、六条 PC 作业记录及各作业日志均对应同一完整提交；Windows/leehowpc，`dev-opt`，所有退出码均为 0。

| 回件 | 构建 / 过滤器 | 实际结果 | PC 作业 ID |
| --- | --- | --- | --- |
| 003 | 构建 `agf-cli` | 通过，Cargo 1m 08s | `20261128-210116-4214-integ-bevy-smaa-port-57e2aa` |
| 004.1 | `smaa` | client 1、render 3 通过 | `20261128-210117-4579-integ-bevy-smaa-port-57e2aa` |
| 004.2 | `all_units_compose_and_validate_with_naga` | render 1 通过 | `20261128-212040-74469-integ-bevy-smaa-port-57e2aa` |
| 004.3 | `hot_composed_sources_match_cold_embedded_and_validate_with_naga` | render 1 通过 | `20261128-212228-17184-integ-bevy-smaa-port-57e2aa` |
| 004.4 | `shader_hot_assembled_sources_are_byte_identical_to_cold_builds_and_validate` | render 1 通过 | `20261128-212438-69472-integ-bevy-smaa-port-57e2aa` |
| 005 | `smaa_resident_off_high_off_matches_cold` | DX12 实际读回，1 通过，93.89 s（测试本体） | `20261128-210116-4215-integ-bevy-smaa-port-57e2aa` |

004 共 7 项通过，0 失败、0 忽略；未命中的测试不计入。003 执行 `cargo build --locked -p agf-cli --profile dev-opt`。004 执行 `cargo test --offline --locked -p agf-render -p agf-client --profile dev-opt --features agf-render/shader-hot,agf-client/shader-hot --lib --no-fail-fast <过滤器>`。005 执行 `cargo test --offline --locked -p agf-render --profile dev-opt --test ui_gpu smaa_resident_off_high_off_matches_cold -- --nocapture`。测试作业均先单独编译（`--no-run`）。

005：在 161×113 的斜边立方体场景中，每条路径以全新 Renderer 的默认 Off 作基准，对 RGBA 逐像素比较；UI 路径保留热视口缓存。

| 绘制路径 | 初始 Off | High | 恢复 Off |
| --- | ---: | ---: | ---: |
| 直接绘制 | 0 px | 218 px | 0 px |
| UI 视口 | 0 px | 218 px | 0 px |

两次 Off 都与对应基准逐字节一致；High 非零排除了未执行 SMAA 的空过。这只证明定向回归，不等于正式八机位零差或主观画质验收。三个回件均无图像输出，005 只在内存读回像素；没有生成或引用替代图。

## 原始凭据

路径相对于 desk 车道目录 `lanes/BEVY-SMAA-INTEG/`；日志不入库。

| 回件 / 日志 | SHA-256 |
| --- | --- |
| `submit-results/003.json` | `31fa407963762b0cf89de47da1e4dd711f153b549752a19dfa137dbad769eb5a` |
| `submit-results/004.json` | `1757014b70a32b5b922293a41f6124585ac9d68fdd05cd8d61738b5f503738e0` |
| `submit-results/005.json` | `83a5a5eee3c57528cd89aa4398e0f8ffa9649896ad21b54445ef2d2ec8f97eef` |
| `submit-results/003-kuf8wnyh/build.log` | `28658b9f33b69fc127779a57d57247f487612f2524eb6c47e119a7cfe8000566` |
| `submit-results/004-94jtkx6f/test-1.log` | `68fd3a073543d40cf61950e6126f4bce8e23607315d0cf33491530ca15d54c90` |
| `submit-results/004-94jtkx6f/test-2.log` | `2ef8451eef3416542ae68064fc2e410d8518b98599369279c6419d367d718bb8` |
| `submit-results/004-94jtkx6f/test-3.log` | `b6f23cd7e63a4a55b8e6efea70d4704d7395765bbd06d9c34a95570649a4f261` |
| `submit-results/004-94jtkx6f/test-4.log` | `42d1731ca6315524b8538892a379ac8f29e5e057b09c61df8caf2920a059b222` |
| `submit-results/005-_8fqz9kh/test-1.log` | `78260eb609c80865f03386c09b78aeba0f25bb091a2b22571e0569ce4aa1d9df` |

## 交接

评审修订的定向验证通过；由 desk 对实际集成树执行正式门禁，不需要再次提交评审。release/DX12 同机无包八机位默认 Off 的 0 px、工作区失败名对照、严格 Luau、独占 UI 性能均未在本工单执行；Vulkan 待验证。本轮只新增验证记录，没有修改引擎代码、重新提交 PC 作业或合并分支。
