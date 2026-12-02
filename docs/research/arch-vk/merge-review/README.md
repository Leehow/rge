# ARCH-VK 合并审查：`c3ade5d1`

`c3ade5d1` 将 `realism-2` 的 `0e4867d3` 合入 `claude/arch-vk`（合并前为 `1c3bc807`）。[双亲合并差异](merge-c3ade5d1-cc.diff)为原始证据的逐字节副本。以下行号以合并提交为准。

- `crates/agf-cli/src/main.rs:333`、`:377`、`:442`（冲突）：保留全局 `--backend` 和 `--pipeline-cache`；先构造 M1b 的预装、队列、空闲与原子就绪文件配置，再绑定后端和 shader 目录，最后加载世界。
- `crates/agf-client/src/resident_session.rs:59`、`:454`、`:910`、`:1313`、`:1577`（冲突）：按会话后端持票、按 M1b 策略让票或常驻，保留 watchdog 回收后的重建和材质刷新、v2 元数据、跨后端拒绝及捕获后的缓存保存。
- `crates/agf-render/src/gpu_ticket.rs:74`、`:100`、`:150`（冲突）：只复用同后端且 helper 仍存活的票；状态查询和重新取票都清退已退出的 helper。
- `crates/agf-client/src/scene_gate.rs:1141`（自动合并，结果不同于双亲）：保留另一侧的 massing 报告字段，并在构造报告前调用 `save_pipeline_cache`，先保存延迟创建的 Vulkan pipeline 缓存条目。
