# Showcase S01：合并后 PC 构建与定向回归

实测提交：`claude/showcase-s01@142664fecaa6d6331d0324600636b4fc8b287116`，Git 树 `ec5f3025cc950768f23c5e22b829aff60734cf22`，合入基座 `abc0f7a294cae2b5fd9df2f3cba4665cfb752478`。leehowpc / Windows 11，`dev-opt`；DX12 是环境配置，本批没有 GPU 票据或渲染输出。

| 请求 / 阶段 | PC 作业 ID | Desk 阶段耗时 / 退出码 | 实测（通过 / 失败 / 忽略） |
| --- | --- | --- | --- |
| 012 / build | `20261128-153401-24006-showcase-s01-3070c0` | 309.969 s / 0 | 构建通过，Cargo 3m 17s |
| 013 / test-1 | `20261128-153401-24028-showcase-s01-3070c0` | 971.207 s / 0 | 12 / 0 / 0 |
| 013 / test-2 | `20261128-155012-97638-showcase-s01-3070c0` | 103.491 s / 0 | 1 / 0 / 0 |
| 013 / test-3 | `20261128-155155-36411-showcase-s01-3070c0` | 97.156 s / 0 | 1 / 0 / 0 |
| 013 / test-4 | `20261128-155333-71660-showcase-s01-3070c0` | 173.283 s / 0 | 18 / 0 / 0 |

请求端到端：012 为 311.971 s，013 为 1347.150 s。四次过滤共计 32 次通过、0 失败、0 忽略；按用例名去重为 28 项，不含名称过滤掉的用例。日志确认正式加载器解析了 18 个示例世界（7 个含继承），自比较均为 `None` 且无变更字段。S01 冷热一致性、父子资产策略、C1 世界差异、PBR 子进程原地换包、GPU 散布启停／重建与 uniform 热冷逐位一致均通过；GPU 散布的这些结果是 CPU 世界构建回归，不是 GPU 图像验证。

## 命令

```sh
cargo build --locked -p agf-client -p agf-cli --profile dev-opt
cargo test --offline --locked -p agf-assets -p agf-cli -p agf-client --profile dev-opt --no-fail-fast s01_ -- --nocapture
cargo test --offline --locked -p agf-assets -p agf-cli -p agf-client --profile dev-opt --no-fail-fast resolve_merges_parent_and_child_policy_for_castle_dragon -- --nocapture
cargo test --offline --locked -p agf-assets -p agf-cli -p agf-client --profile dev-opt --no-fail-fast c1_world_diff_gate -- --nocapture
cargo test --offline --locked -p agf-assets -p agf-cli -p agf-client --profile dev-opt --no-fail-fast world_hot -- --nocapture
```

## 凭据哈希

| Desk 原始凭据 | SHA-256 |
| --- | --- |
| 012 回执 | `1c5455ce8becc6fe705423dcfaf3024e0e8df9814284a816c4b92ab72e71206f` |
| 012 / build 日志 | `479b178516d4ab398045233aa551946f7108091ad942c45f42c705f7dc0ed18f` |
| 012 / build lpc-run.json | `139e62dc22c86f03d87dc31cdddcceaf34f0d9a118260f4923613c9358666ff9` |
| 013 回执 | `4c7959a105dd07ddbd7fe28b73e5238dda4653a5f74e2d018372113071ab7961` |
| 013 / test-1 日志 | `cea96be8d142258a305387354213cd21126819d7fbab0b328831c871d50eee38` |
| 013 / test-1 lpc-run.json | `15575632d14bedf1df89412d4448a5f2c22e27772f4a5f5d2421cb80a9121b38` |
| 013 / test-2 日志 | `36b363bd844fbe67c950dfff1645dce668faafdb706953ff49f20b0cc3d745ca` |
| 013 / test-2 lpc-run.json | `7f8c0906a4d8f7f4fd113bd23c5fe0229e5fad0eb4dd422242b68d2e4eb10efd` |
| 013 / test-3 日志 | `85d076e31ece47f070323d38a909987c275b0239a189b837918b7ce94d936fdb` |
| 013 / test-3 lpc-run.json | `015ab597a35b232538dcf472ae3a14518bd0e85916f1944d1d3dd71e0574ac6b` |
| 013 / test-4 日志 | `f89d2ac426bac3ef77f62563144f984f878351b11cf78d6b05bf660a3299e55c` |
| 013 / test-4 lpc-run.json | `ce35d36a14c2d502e4dee00a1f300499818950780cc4023fb9339dfc1bcfdba2` |

## 正式门禁

人工解冲突仍为 **PENDING-REVIEW**：合并提交在 `crates/agf-client/src/world_hot.rs` 有非空 combined diff，尚未见协调员与 refactor 线程针对 `142664fe` 的批准。由 desk 审查，并以 `abc0f7a2` 为基座执行正式全工作区失败名单逐名对照、同机 DX12 / release / 无私有包八机位 0 px、`tools/check_luau.sh --require`、`AGF_EXCLUSIVE_SLOT=1` 的 UI 性能门禁。旧基座图像不作为本批证据；本批无 JPEG 或同镜位比较图可交付。amax/Vulkan 未验证，不快进 INTEG，不开启 S02。
