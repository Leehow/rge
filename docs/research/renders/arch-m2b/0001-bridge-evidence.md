# ARCH-M2b 证据记录（0001-bridge-evidence）

- 车道：`ARCH-M2b`（分支 `claude/arch-m2b-bridge`，基于 `claude/arch-m2-script` `a78f8e73` 并合并 `claude/realism-2` `15486f47`）
- 主机：`leehowpc`（Windows 11, native, `rustc 1.100.0`）
- 性质：纯 CPU 桥接实现（`ScriptHost` ↔ `agf-client::play` 循环），Cargo 特性 `script` 默认关闭；不改动 `agf-render`、WGSL、outdoor、terrain 或 scatter。

## 实测命令与结果

1. **`rge-script` + `agf-client`（默认关闭 `script` 与开启 `--features script`）全量 CPU 单元测试与桥接集成测试**
   - 作业 ID：`20261126-095455-67447-arch-m2b-aaaca9`（`--no-gpu --prio 0`，`buildfast.lock`，0 warnings）
   - `cargo test --locked -p rge-script`：**11 passed / 0 failed**（含 `committed_rge_d_luau_matches_rust_api_schema`、`castle_dragon_luau_routine_aligns_frame_by_frame_with_rust_routine`、热重载与沙箱测试）
   - `cargo test --locked -p agf-client --lib play::`（默认 `script` 关闭）：**3 passed / 0 failed**（0.02s；断言未开 `--features script` 时 `--script` 给出清晰错误）
   - `cargo test --locked -p agf-client --features script --lib play::`：**3 passed / 0 failed**（0.02s；断言 `--script` / `--script-seed` / `--ticks` 解析通过）
   - `cargo test --locked -p agf-client --features script --test play_script_bridge -- --nocapture`：**4 passed / 0 failed**（12.30s）：
     - `castle_dragon_script_aligns_with_json_routine_in_play_session`：在 `Session` 上显式清空 `dragon.routine = None` 后由 `examples/scripts/castle_dragon_routine.luau` 驱动，跨完整 94 s 循环 2820 帧（120 Hz / 11280 ticks）与 JSON routine 逐帧对照：
       - `max_pos_err = 0.000000 m`
       - `max_centre_err = 0.000004 m`
       - `max_matrix_err = 0.000002`
       - `max_orbit_eye_err = 0.000000 m`
       - 全部 6 个飞行状态（`perch`/`takeoff`/`flap`/`glide`/`dive`/`land`）逐帧一致，音频事件（`dragon_takeoff`/`dragon_dive_whoosh`/`dragon_land_flare`）与 UI 数据（`dragon.state`）完整触发。
     - `script_bridge_covers_input_picking_camera_world_ui_audio_and_hot_reload`：覆盖 `RawInput` / `pointer` / `pick_ground`、程序化网格实体生成（`rge.geom.preset_mesh` + `rge.entity.spawn` 真实入场景）、`move_to`、`rge.camera.set`、`rge.world.set("/clouds/coverage", 0.77)`、`rge.world.set_time_of_day(18.0)`（→ `GoldenHour`）、`rge.ui.*`（双向 `UiAction` / `UiPatch` / `toast`）、`rge.audio.*`、以及磁盘热重载（v1→v2 耗时 `1.0 ms` 保留状态，语法错误原子回滚至 v2 耗时 `0.2 ms`）。
     - `script_bridge_replay_is_deterministic`：相同 `InputRecording` 与 seed 的两次独立 `Session + ScriptBridge` 运行，SHA-256 摘要逐字节相同。
     - `play_inspect_cli_script_vs_json_alignment`：`play::parse` + `play::inspect --ticks 3600` 下 JSON 与 `--script` 摘要对齐（误差 `< 1e-4`）。

2. **`agf-cli` 默认构建（`script` 关闭）验证**
   - 作业 ID：`20261126-100033-86994-arch-m2b-aaaca9`（`--no-gpu --prio 0`，0 warnings）
   - `cargo test --locked -p agf-cli --bin agf`：编译 0 警告，3 passed；仅既有 `realism-2` 基线已知项 `assets::tests::resolve_reports_every_world_role_with_missing_advice`（`prop:hay`）失败。

3. **真实 `castle-demo` 世界 `--release --features script` CLI 端到端对照**
   - 作业 ID：`20261126-100259-95422-arch-m2b-aaaca9`（`--no-gpu --prio 0`，`exit 0`）
   - `cargo run --release --locked -p agf-cli --features script -- --check-args play examples/play/castle-demo.play.json --script examples/scripts/castle_dragon_routine.luau --inspect --ticks 3600`：PASS
   - `agf play examples/play/castle-demo.play.json --inspect --ticks 3600`（JSON routine）vs `--script examples/scripts/castle_dragon_routine.luau --script-seed 7`（Luau 脚本），真实加载 `wyvern_rig_4k.glb` 与 `fighter_hero_rig_4k.glb` 步进 3600 ticks（`world_t = 30.0000019 s`，`perch -> takeoff -> flap`）：
     - `dragon` 来源：`routine` vs `script`；状态：`flap` vs `flap`
     - `dragon_pos_err_m = 0.000000 m`
     - `dragon_centre_err_m = 0.000000 m`
     - `dragon_model_matrix_max_err = 0.000000`（4×4 模型矩阵逐位一致）
     - `hero` 状态与位置逐位一致；`dragon_orbit`、`road_lookup` 与全部 12 个静态世界机位误差均为 `0.000000 m`
     - `dragon_chase` 机位说明：`CameraRigDesc::place("chase")` 沿曲线对 `t ± 0.25 s` 及 `± 1.5 s` 遮挡窗口采样；脚本瞬时姿态仅作线性速度外推，故 70 m/s 爬升拐弯处 `dragon_chase` 存在 `7.05 m` 机位差（详见 `docs/research/renders/arch-m2b/alignment-summary.json`）。

4. **合同与仓库卫生校验**
   - `python3 tools/validate_contract.py`：PASS（2 schemas / 23 positive / 10 negative）
   - `python3 tools/validate_test_specs.py`：passed（10 suites / 13 cases / 11 negative rejected）
   - 当次任务标识扫描未检出。

## 未执行项

- GPU 渲染截图对比与交互窗口运行：`not_run`（工单要求 CPU 摘要对齐即可，且 leehowpc 非交互 ssh 服务会话按 `lpc-render.md` 禁止拉起 `agf play` 桌面窗口）。

结构化对照数据见：[docs/research/renders/arch-m2b/alignment-summary.json](alignment-summary.json)；完整交接报告见：[docs/handoff/arch-m2b.report.md](../../../handoff/arch-m2b.report.md)。
