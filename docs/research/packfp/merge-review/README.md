# PACKFP 合并审查：0d8be1d9

合并提交 `0d8be1d9` 将 realism-2 基线 `0e4867d3` 合入 `claude/arch-m1-packfp-only`（合并前为 `60397b18`）。[原始 combined diff](merge-0d8be1d9-cc.diff) 按字节保留，包括其中的历史进展记录。

- `crates/agf-client/src/resident_session.rs`（冲突）：保留 M1b 的 v2 会话、GPU 票据让出与重建统计，并接入 PACKFP 检查和报告，使 `scene_gate` 即使在世界 JSON 未变或 `reload_world: false` 时也能在进入 GPU 前刷新已变更的资产包。
- `crates/agf-client/src/world_hot.rs`（结果不同于两个父提交）：让磁盘重载和 `scene_gate` 共用 `apply_world_json_with_pack_check`，将世界 JSON 差异与资产包指纹变化纳入同一次重建。
- `crates/agf-client/tests/pack_fingerprints.rs`（结果不同于两个父提交）：用既有 PBR fixture 覆盖 `reload_world` 为真和为假的情形，验证相机文件读取失败前资产包已刷新、计数已更新，且热更新后的世界摘要与冷建一致。
