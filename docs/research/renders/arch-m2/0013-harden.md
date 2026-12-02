# ARCH-M2 / 0013-harden 实测证据摘要

- **车道 / 分支**：`ARCH-M2` / `claude/arch-m2-script`
- **审读基线**：`claude/arch-cx1-review`（`d08378a9`，`docs/handoff/arch-cx1.review.md`）
- **计算节点**：`host=leehowpc (Windows 11, native)`，`gpu_lock=false`，`prio=0`

## 1. 最终验证作业

- **作业 ID**：`20261126-105120-97492-arch-m2-ba4486`
- **命令**：
  ```
  cmd /c "cargo test --locked -p rge-script --no-fail-fast && cargo run --locked -p rge-script --bin gen_luau_defs -- --check && set LUAU_ANALYZE=/e/rge/tools/luau/0.748/luau-analyze.exe&& C:\Progra~1\Git\bin\bash.exe tools/check_luau.sh --require"
  ```
- **实测结果**：**`exit 0`**（增量编译 `11.90s`，0 warnings，`run_seconds=17`，`total_seconds=49`）
  - `unittests src/lib.rs`：**4 passed / 0 failed**（含真实 `mlua::chunk::Compiler` 字节码拒绝测试、`range_f64(-1e308, 1e308)` 溢出防护测试）
  - `tests/castle_dragon_routine.rs`：**1 passed / 0 failed**（2,820 帧 30 Hz 对齐 + 900 tick + 2 次热重载且 `routines.len() == 1` 无泄漏）
  - `tests/determinism_replay.rs`：**7 passed / 0 failed**（`agf-core` 同种子逐位一致与异种子 RNG 载荷直比、确定性 stdlib 与禁 `%p`/堆地址、按模块分叉 RNG 隔离、含热重载双跑摘要逐位一致、`step_dt`/`step_tick` 混用单调、`/replica` 只读保护、`rge.d.luau` 逐字节一致）
  - `tests/hot_reload.rs`：**6 passed / 0 failed**（热重载迁移与回滚、磁盘 <1s 重载、嵌套 `old_state` + 宿主全副作用真事务回滚对照、`Value::Nil` 对称与无 `on_reload` 保旧态、坏文件轮询去重无日志风暴、RAII 回调归属 + `off_frame`/`off_event` 跨模块拒绝 + 原位保序 + 独立事件载荷）
  - `tests/sandbox_and_api.rs`：**9 passed / 0 failed**（冻结白名单防代理劫持 + 字节码拒绝、独立步数上限、独立内存上限、多回调单 tick 总步数防放大、事件派发预算显式报错与出错不丢队列、原生资源上限与 `free_mesh`/`free_routine` 回收、全浮点入口拒 `NaN`/`±Inf`、`/replica` 只读与禁根覆盖、全量 API v0 覆盖）
  - `gen_luau_defs --check`：**ok**（`scripts/types/rge.d.luau is up to date (13743 bytes)`）
  - `tools/check_luau.sh --require`（`luau-analyze 0.748 --mode=strict`）：**exit 0**（0 错误 / 0 警告）

## 2. 本次修复覆盖项（全部 P0/P1）

| 编号 | 修复内容 | 新增/更新回归测试 |
|---|---|---|
| **S1** | 显式最小白名单只读 `base_env`、`mt.__metatable = "locked"`、剥离 `getfenv`/`setfenv`/`os`/`debug`/`gcinfo`/`collectgarbage`/`loadstring`/`dofile`/`loadfile`/`newproxy`、全部加载入口强制 `ChunkMode::Text` | `bytecode_chunks_are_rejected_by_text_mode`、`sandbox_isolates_modules_freezes_globals_and_blocks_proxy_hijack` |
| **S2** | 单 tick 共享步数预算、单 tick 事件派发轮数/总量显式 `SCRIPT_EVENT_LIMIT` 报错、`VecDeque` 逐条弹出防丢队列、JSON 节点/字节与 Pointer 段数上限、`ResourceLimits` + `free_mesh`/`free_routine`、`castle_dragon_routine.luau` 释放旧 routine、全浮点入口拒 `NaN`/`±Inf`、拆开步数/内存断言 | `step_limit_stops_infinite_loop`、`memory_limit_stops_oom_without_hitting_step_limit`、`per_tick_step_budget_prevents_multi_callback_amplification`、`event_dispatch_budget_errors_explicitly_and_preserves_queue_on_handler_error`、`native_resource_limits_and_explicit_free_apis`、`all_float_entry_points_reject_nan_and_inf`、`castle_dragon_luau_routine_aligns_frame_by_frame_with_rust_routine` |
| **C1** | `deep_clone_lua_value` 深拷贝 `old_state`、`HostState::snapshot_tx`/`restore_tx` 全宿主副作用真事务、`into_function()?.call(())` 对齐 `Value::Nil` 返回、缺 `on_reload` 保留活 `old_state`、`last_failed_sha256` 坏文件轮询去重、加载失败全清理 | `transactional_reload_rollback_leaves_nested_state_and_host_state_bit_identical`、`reload_accepts_nil_return_and_preserves_state_without_on_reload`、`bad_file_polling_deduplicates_errors_without_log_storm` |
| **C2** | `ModuleScopeGuard` RAII 全入口绑定、`rge.off_frame`/`rge.off_event` 注销与跨模块拒权、`commit_staging` 原位保序替换、事件载荷按订阅者独立 `json_to_lua` | `callback_ownership_raii_unregister_order_and_isolated_event_payloads` |
| **C3** | 裁剪 `os`/`gcinfo`/`debug`、确定性 `tostring` 与 `string.format`（禁 `%p` 含方法调用与非原始 `%s`/`%*` 地址）、`range_f64` 极值防溢出、`HostState::module_rngs` 按模块 `fork`、热重载日志去墙钟 `elapsed_ms`、统一 `step_tick`/`step_dt` 单调时钟 | `deterministic_stdlib_blocks_nondeterministic_apis_and_pointer_leaks`、`per_module_forked_rng_isolates_streams_across_modules`、`replay_with_mid_run_hot_reload_produces_bit_identical_digest`、`mixed_step_dt_and_step_tick_clock_is_strictly_monotonic`、`ranges_respect_bounds_including_extreme_f64` |
| **C4** | `HostState.replica_json` 独立只读存储、`world_set_from_script` 拦截 `""`/`"/"`/`/replica`/`/replica/...` 抛 `SCRIPT_AUTHORITY_VIOLATION` | `world_authority_protects_replica_and_forbids_root_overwrite`、`replica_projection_stays_read_only_during_replay` |

## 3. 未执行项

- **GPU / 渲染作业：`not_run`**（纯 CPU 脚本宿主加固，无渲染管线或视觉输出变更）。
