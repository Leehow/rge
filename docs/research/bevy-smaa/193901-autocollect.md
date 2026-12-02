# SMAA 1x 独立移植 · leehowpc 验证（193901）

候选 `claude/integ-bevy-smaa@96795504654d84c6ae618e4d9b110f62301f82ab`，直接父提交 `441fcc97011e0c4b0e4e555d497cfef2e3d93b59`。以下均为 leehowpc / Windows 11 的回件，desk 记录后端标记为 DX12；这不是实际 GPU 出图或像素读回的证据。候选工作树和 PC 回传日志中的提交标识一致。

- **001 构建通过**：作业记录命令为 `cargo build --locked -p agf-cli --profile dev-opt`，Cargo 报告 12m 33s；desk 请求耗时 1190.926 s（含排队等开销）。
- **002 定向库测试通过**：各过滤器先 `cargo test --no-run` 编译，再运行 `cargo test --offline --locked -p agf-render -p agf-client --profile dev-opt --features agf-render/shader-hot,agf-client/shader-hot --lib --no-fail-fast <过滤器>`。七个过滤器均至少命中一项；共 **15 个不同测试通过，0 失败，0 忽略**，其中 client 8、render 7。单个 crate 的 0 仅表示无匹配，不算通过用例。desk 请求耗时 2222.789 s（含排队等开销）。

| 请求 / 过滤器 | client 通过 | render 通过 | leehowpc 作业 ID（均 rc=0） | 作业秒数 |
| --- | ---: | ---: | --- | ---: |
| 001 / 构建 `agf-cli` | — | — | `20261128-193913-69675-integ-bevy-smaa-port-57e2aa` | 1188.831 |
| 002.1 / `smaa` | 1 | 3 | `20261128-193913-69691-integ-bevy-smaa-port-57e2aa` | 1727.248 |
| 002.2 / `all_units_compose_and_validate_with_naga` | 0 | 1 | `20261128-200800-87587-integ-bevy-smaa-port-57e2aa` | 87.208 |
| 002.3 / `hot_composed_sources_match_cold_embedded_and_validate_with_naga` | 0 | 1 | `20261128-200927-24646-integ-bevy-smaa-port-57e2aa` | 76.563 |
| 002.4 / `shader_hot_assembled_sources_are_byte_identical_to_cold_builds_and_validate` | 0 | 1 | `20261128-201044-57752-integ-bevy-smaa-port-57e2aa` | 87.415 |
| 002.5 / `composed_shaders_validate` | 0 | 1 | `20261128-201211-92397-integ-bevy-smaa-port-57e2aa` | 91.540 |
| 002.6 / `resident_session` | 5 | 0 | `20261128-201343-28115-integ-bevy-smaa-port-57e2aa` | 73.371 |
| 002.7 / `shot_look` | 2 | 0 | `20261128-201456-50230-integ-bevy-smaa-port-57e2aa` | 77.350 |

`smaa` 组覆盖世界热编辑与默认预设、LUT、后处理独立绑定；其余组覆盖 WGSL 组合和 Naga 验证、热/冷源码逐字节一致、resident session 和 shot look 回归。没有用旧来源分支的结果替代本候选的实测。

## 证据与后续

- 评审补丁：[integ-port.diff](integ-port.diff)，SHA-256 `853d96ba06a880ada3543e1b6db3e72921a0d7eaefebc44f891ca201a3f6d8a2`。对候选执行 `git apply --unidiff-zero --reverse --check` 可反向匹配；此单不更改补丁或引擎代码。整树 diff 空白检查仅报补丁文件自身的末尾空行；排除补丁文件后通过。
- 下表的路径相对于 desk 车道目录 `lanes/BEVY-SMAA-INTEG/`；原始日志与回件不纳入仓库。

| 回件 / 日志 | SHA-256 |
| --- | --- |
| `submit-results/001.json` | `c8443a0f51e8ce035641e2caf8cc447fb05bb0cc67598ac0863de71df0c0f138` |
| `submit-results/002.json` | `a7e0134ce8c15a2086c2b8f208b4bdfd3d569badc192eef7bae6b0303c926050` |
| `submit-results/001-ukt0zj0i/build.log` | `0f62a14a7b1f44c32743d317f99620c8128169835d33866755425a88962e5fd7` |
| `submit-results/002-3x8y87k7/test-1.log` | `b9787ebe8f44e481b434fc75f697c62c5097c453a52b0d0bbaeeaaee6e2ff854` |
| `submit-results/002-3x8y87k7/test-2.log` | `0762ad0bcb3ee8030f858835499ba0aa43396e8097a2ad739f75eb88b8cebd8f` |
| `submit-results/002-3x8y87k7/test-3.log` | `d9f78bfe4db765b1caf4216d4d6e3d0e96e10415d8c9e707729e7ff56bf8dc46` |
| `submit-results/002-3x8y87k7/test-4.log` | `1ceac2d026c70094004372f37441f40a8ea407c2199990fb1d4a03fbe7e41294` |
| `submit-results/002-3x8y87k7/test-5.log` | `9722ab7c8a5b35a64672897009f9e1caa2513f3dc45e348e42b062a0f6677dc5` |
| `submit-results/002-3x8y87k7/test-6.log` | `aca8c72199ffe5dc284cfa6e493e80dbf614589c3a726c08758f78e0fcb0847f` |
| `submit-results/002-3x8y87k7/test-7.log` | `a6d65d613f2b507f3b75ac1c027897675f713154233235dc114e7bdfb8738bb6` |

- 001/002 均无渲染输出，不制造或引用旧图作为本候选的证据。SMAA 启用效果（含原生 UI 独立视口）、默认关闭八机位无损零差、工作区失败名对照、严格 Luau、独占 UI 性能及 Vulkan 均未执行。
- 请 desk 将 `96795504654d84c6ae618e4d9b110f62301f82ab` 与补丁交 refactor 审阅。获批后由 desk 把候选集成到当时的 INTEG 基座，再走正式门禁及合入；不可合并旧 `claude/bevy-smaa`。本验证记录只证明原候选；如集成基座移动，不能代替新集成树的验证。
