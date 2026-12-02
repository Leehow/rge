# ARCH-M3A · A1 切镜差分基线证据（0001-a1-camera-baseline）

- 车道：`ARCH-M3A`（分支 `claude/arch-m3a-play`，已通过 `git merge --no-ff` 合入 `claude/arch-m2b-bridge` `c71e07bd`）
- 主机：`leehowpc`（Windows 11, native, `rustc 1.100.0`）
- 性质：纯 CPU 切镜差分基线（零渲染、零 GPU 调用），沿真实 Play 输入路径 `RawInput -> InputMapper -> PlayerSim -> Session::after_step -> Session::present / camera() / pose()` 冻结 C/V/缺机位/双键/零 tick/多 tick/变分组回放记录与首分歧比较器；完全保留既有 Rust 执行路径，未改动 `Cargo.toml`、`Cargo.lock`、`agf-render` 或 WGSL。

## 1. 实测作业与命令（host=leehowpc，prio=0，纯 CPU）

- **作业 ID**：`20261126-104346-70446-arch-m3a-0947bc`（`--no-gpu --prio 0`，`buildfast.lock`，**0 warnings**，`exit 0`，总耗时 159 s）
  1. `cargo test --locked -p agf-core play::`：**32 passed / 0 failed**（`0.05s`，含新增 `play::sim::tests::pressed_edges_record_tick_order_zero_tick_frames_and_camera_input_gate`）
  2. `cargo test --locked -p agf-client --lib play::`（默认关闭 `script`）：**3 passed / 0 failed**（`0.01s`，含 `checked_in_play_file_parses_and_validates`、`bad_quality_is_rejected`、`parse_script_and_ticks_options`）
  3. `cargo test --locked -p agf-client --test play_camera_baseline -- --nocapture`（默认关闭 `script`）：**4 passed / 0 failed**（`12.79s`）
  4. `cargo test --locked -p agf-client --features script --lib play::`：**3 passed / 0 failed**（`0.01s`）
  5. `cargo test --locked -p agf-client --features script --test play_camera_baseline -- --nocapture`：**4 passed / 0 failed**（`13.18s`，所有冻结摘要与默认特性逐字节一致）
- **合同与卫生检查**：
  - `python3 tools/validate_contract.py`：PASS（2 schemas / 23 positive / 10 negative）
  - `python3 tools/validate_test_specs.py`：passed（10 suites / 13 cases / 11 negative rejected）
  - 冻结 JSON 证据零本机绝对路径校验：PASS

## 2. 冻结输入与 9 份基线轨迹摘要

固定输入录制：`examples/play/camera-switch-baseline.input.json`（`agf-input-recording/0.1`，120 Hz，64 ticks，SHA-256 = `263d096efaa060fbb2cd3fa2292f51c3171103d471cabeb118d1f6e4fb9af188`）。

结构化索引：`docs/research/renders/arch-m3a/a1-baseline/summary.json`

| 冻结轨迹文件 | 分组方式 | 批数（0-tick / 多-tick） | 边沿数 | 机位诊断 | 访问模式 | 当前 SHA-256（前 16 位；括号为原 A1） |
|---|---|---:|---:|---:|---|---|
| `a1-baseline/synthetic-fixed1.json` | `fixed:1` | 64（0 / 0） | 18 | 0 | 全部 6 种（`player` + 2 follow + 3 cinematic） | `34dbb50528d226b6`（原 `db0bc0f146f4e3fd`） |
| `a1-baseline/synthetic-fixed2.json` | `fixed:2` | 32（0 / 32） | 18 | 0 | 全部 6 种 | `bf0ac75d6a85e4fd`（原 `7d15f3dacf68280e`） |
| `a1-baseline/synthetic-fixed4.json` | `fixed:4` | 16（0 / 16） | 18 | 0 | 全部 6 种 | `e3ac0ec0bd8dd600`（原 `13aa5c80ddd444fd`） |
| `a1-baseline/synthetic-mixed-zero-multi.json` | `mixed:zero_and_multi` | 35（13 / 18） | 18 | 0 | 全部 6 种 | `bca04fcc3bd20f42`（原 `6bc179973d504214`） |
| `a1-baseline/synthetic-live-dt.json` | `live_dt:subtick_and_multi` | 7（3 / 3） | 4 | 0 | `player`, `follow:dragon_chase`, `cinematic:castle_road` | `848aaf6fd4e4b44b`（原 `1c6774ce9a2f375f`） |
| `a1-baseline/negative-partial-missing.json` | `fixed:1` | 64（0 / 0） | 18 | 2 | `player`, `follow:dragon_orbit`, `cinematic:castle_road` | `fd02b4b80584e28e`（原 `6ab008955d8596bf`） |
| `a1-baseline/negative-no-follow.json` | `fixed:1` | 64（0 / 0） | 18 | 1 | `player`, `cinematic:castle_road` | `8053850a71ec91a4`（原 `443e4b23d654c790`） |
| `a1-baseline/negative-no-cinematic.json` | `fixed:1` | 64（0 / 0） | 18 | 1 | `player`, `follow:dragon_chase` | `95cb81da7c6ffebf`（原 `cd2b0e23fc5f8c0e`） |
| `a1-baseline/negative-no-cameras.json` | `fixed:1` | 64（0 / 0） | 18 | 0 | `player` | `99cfd49799881d2f`（原 `538eae42c1927d8a`） |

## 3. 关键语义合同实测锁定

1. **重复一致性**：`fixed:1`、`fixed:2`、`fixed:4`、`mixed:zero_and_multi` 与 `live_dt:subtick_and_multi` 各自在两个独立 `Session` 实例上重复运行，SHA-256 摘要与 `diff_camera_baselines(..., PoseTolerance::EXACT)` 逐位一致；且默认特性与 `--features script` 构建产出完全相同的摘要。
2. **同 tick 双键（C+V）**：tick 40 同时按下 `KeyC` 与 `KeyV`，`InputMapper` 按 `BTreeSet` 字典序输出 `[(40, "cycle_cinematic"), (40, "toggle_camera")]`，在同一次 `Session::after_step` 中依次执行 `player -> cinematic:castle_road -> player`。
3. **批生效点与下一 tick 相机控制（§4.2）**：tick 44 按 `KeyC`、tick 45 按 `KeyV` 并输入 `MouseMotion(45, 0)`：
   - `fixed:1`：batch 44 结束后切至 `follow:dragon_chase`；batch 45 执行时 `camera_input_during_batch = false`，`player_orbit.yaw_rad` 变化为 `0.0 rad`，批末切至 `cinematic:castle_road`。
   - `fixed:2`：batch 22 覆盖 ticks `44..46`，整批执行期间 `camera_input_during_batch = true`，`player_orbit.yaw_rad` 变化为 `-0.1178097 rad`（`-6.75°`），批末 `after_step` 依次消费 `[(44, "toggle_camera"), (45, "cycle_cinematic")]` 后落到 `cinematic:castle_road`。
4. **零 tick 帧与实时间累加器**：
   - `mixed:zero_and_multi` 含 13 个 `ticks_run == 0` 批，均满足 `start_tick == end_tick`、`tick_edges == []`、`mode_before == mode_after`。
   - `live_dt:subtick_and_multi` 经 `Session::push` + `Session::advance(dt)` 验证 `dt = 0.002 s` / `0.003 s`（0 ticks）期间待处理按键留在 `pending` 不提前触发，跨过 `1/120 s` 后在 tick 0 准确触发，随后 `dt = 0.025 s` 单批运行 3 ticks。
5. **缺机位 / 无机位负控制与差分器负控制**：
   - 部分缺机位过滤坏条目并记录 `camera_modes.follow` / `camera_modes.cinematic` 诊断。
   - 缺全量 follow 时 `C` 在 `player` 保持 `player`（`camera_input = true`），在 `cinematic` 按 `C` 回到 `player`。
   - 缺全量 cinematic 时 `V` 在 `player` 保持 `player`，在 `follow:dragon_chase` 按 `V` **保持 `follow:dragon_chase`**（不误退回 `player`）。
   - 无任何配置机位时全程保持 `player` 且 `camera_input = true`，同时 `tick_edges` 仍完整记录 18 次按键边沿。
   - `camera_baseline_diff_detects_first_divergence` 验证修改边沿、模式、`camera_input` 或超出容差的 pose 时，`diff_camera_baselines` 精确报告首个分歧批与字段。

## 4. 未执行项

- GPU 渲染截图与原生交互窗口：`not_run`（按 `arch-m3-map.md` §2/§5，A1 为纯 CPU 切镜差分基线，不调用渲染器、不用截图作为 CPU 判据）。

## 5. T2 Rapier 落点高度重冻结记录（INTEG 0044d / 0044e）

- **批准来源**：重构线程 `TICKETS` 22:45Z（`INTEG 0044e` 裁定允许重冻结）。
- **变化来源**：T2（`f6cfd6b4`）将旧 2.5D `ColumnGrid` 替换为 Rapier3D `CollisionWorld` / `KinematicCharacterController`（`crates/agf-core/src/play/controller.rs:20,171-198,290-296,371-379`、`crates/agf-client/src/play/session.rs:177-193`）。在平地高度场落点时 `init pos.y≈5.96e-8`（batch 0/1 稳态收敛 `pos.y≈1.00e-4`），经跟随平滑进入 `player_orbit.eye.y`，在 batch 1 产生 `+1.001e-5 m`（`2.3700597 -> 2.3700697`）垂直偏移，9 份轨迹 `max |Δeye.y| = 8.3e-5 m`、`max |Δeye.x,z| = 0.0 m`。
- **不变合同**：全部 `mode_before` / `mode_after` / `active_camera_id` / `tick_edges` / `camera_input_during_batch` / `next_camera_input` / `batch_applied_actions` / `hero_hidden` 与容差（`PoseTolerance::DEFAULT = 1e-5`、`PoseTolerance::EXACT = 0.0`）完全不变；Luau 切镜导演与 Rust 原生路径在 `PoseTolerance::EXACT` 及 `digest_sha256` 下保持逐字节一致。
- **重冻结证据**：9 份轨迹 JSON 已于已推送提交 `85ef30cd`（未改写历史）经 `AGF_WRITE_CAMERA_BASELINE_DIR`（`leehowpc` 作业 `20261126-162152-80998-arch-m3t-t2-merge-7b758b`）重冻结，对照定位作业为 T2 独立 `20261126-154742-55253-arch-m3t-t2-merge-7b758b` 与 A2 独立 `20261126-160510-73092-arch-m3t-t2-merge-7b758b`。
