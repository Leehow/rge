# Showcase S01 合并审查：GPU Scatter S1 基座 `abc0f7a2`

合并前车道：`claude/showcase-s01@c9510ae0`；合入：`abc0f7a294cae2b5fd9df2f3cba4665cfb752478`。合并提交由 runner 完成。**此合并在 `crates/` 中有人工解冲突，须由协调员与 refactor 线程共同审查；审查通过前保持 PENDING-REVIEW，不得快进 INTEG。**

| 位置 | 合并决策与理由 |
| --- | --- |
| [`world_hot.rs:173`](../../../../crates/agf-client/src/world_hot.rs#L173) | 同时保留 S01 的世界合同字段和基座的 `gpu_scatter`。GPU 散布启用状态（含逐规则启用）、范围和实例上限变化需要结构重建；纯参数调整走 uniform 路径。S01 保留 massing/shadows 的结构分类和 AgX look 的 uniform 分类，未恢复基座只看 massing 的旧 helper；massing 的冷构建回退仍包括 GPU 散布变化。 |
| [`world_hot.rs:3556`](../../../../crates/agf-client/src/world_hot.rs#L3556)、[`world_hot.rs:3823`](../../../../crates/agf-client/src/world_hot.rs#L3823) | GPU 散布新增测试在自动拼接后留下了一个对 `pbr_env_lock` 的悬空引用。S01 在 `22eba799` 已将 PBR fixture 的环境覆写和缓存失效移到独立子进程，原锁及读方已删除；新增测试本身不写环境，仅移除这条读锁语句。保留 uniform 与结构重建的冷热对照及其全部断言；不恢复共享进程环境写入。 |
| [`progress.md:3`](../../../progress.md#L3) | 按原顺序保留车道的 S01 历史记录，再接入基座的 GPU Scatter S1 记录。旧基座的通过证据不视为本次合并证据。 |

合并后交给 leehowpc 的 `dev-opt` 构建和定向测试须绑定同一个 runner 推送的合并 SHA：`012` 构建 `agf-client` / `agf-cli`；`013` 执行 S01、策略继承、C1 世界差异与 `world_hot` 过滤。当前仅完成文本和三方差异检查，未获得 PC 作业结果。正式全工作区失败名单、DX12 八机位零像素差、Luau、独占 UI 性能仍由 desk 执行；Vulkan 未验证。
