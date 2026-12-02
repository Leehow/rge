# ARCH-M2 证据记录（0010-first-build）

- 车道：`ARCH-M2`（分支 `claude/arch-m2-script`，基线 `fe7813ef`）
- 主机：`leehowpc`（Windows 11, native, `rustc 1.100.0 (0ef1bc386 2026-11-09)`）
- 性质：纯 CPU、纯加法 Luau 脚本宿主 crate（`crates/rge-script`），不改动渲染管线或视觉输出；按约束在 4K 展示批交付前未提交 GPU/渲染作业。

## 实测命令与结果

1. **`tools/check_luau.sh --require`（`luau-analyze 0.748 --mode=strict`）**
   - 作业 ID：`20261126-073412-3290-arch-m2-ba4486`（`--no-gpu --prio 3`，CPU 槽 `cpu1.lock`）
   - 结果：`exit 0`（`run=1s`, `total=11s`），`scripts/types/rge.d.luau` 与 `examples/scripts/castle_dragon_routine.luau` 均 0 错误。
2. **首次依赖解锁与冷编（发现并定位 3 处编译错误 + 1 处警告）**
   - 作业 ID：`20261126-073521-6853-arch-m2-ba4486`（`--no-gpu --prio 3`，`build2.lock`）
   - 锁定：`mlua 0.12.3`（`luau, vendored`）子树 8 个包纯加法写入 `Cargo.lock`（+101/-0 行，0 个既有包升级），全量依赖含 `luau0-src 0.24.1+luau748` C++ 编译通过（`run=138s`）。
3. **修复后最终 `--locked` 全量测试与类型定义一致性检查**
   - 作业 ID：`20261126-081130-31896-arch-m2-ba4486`（`--no-gpu --prio 3`，fast-eligible `build.lock`）
   - 命令：`cargo test --locked -p rge-script && cargo run --locked -p rge-script --bin gen_luau_defs -- --check`
   - 结果：`exit 0`（编译 `5.01s`，0 warnings，`run=6s`，`total=241s`）：
     - `unittests src/lib.rs`：3 passed, 0 failed（0.00s）
     - `tests/castle_dragon_routine.rs`：1 passed, 0 failed（0.18s，2820 帧全循环逐帧对齐 + 900 tick + 热重载）
     - `tests/determinism_replay.rs`：2 passed, 0 failed（0.04s）
     - `tests/hot_reload.rs`：2 passed, 0 failed（0.01s）
     - `tests/sandbox_and_api.rs`：3 passed, 0 failed（0.14s）
     - `gen_luau_defs --check`：`ok: .../scripts/types/rge.d.luau is up to date (13218 bytes)`
4. **合同与脚本校验**
   - `python3 tools/validate_contract.py`：PASS（2 schemas, 23 positive, 10 negative）
   - `python3 tools/validate_test_specs.py`：passed（10 suites, 13 cases, 11 negative rejected）
   - `bash -n tools/check_luau.sh tools/verify_local.sh`：PASS

## 未执行项

- GPU / 视觉渲染：`not_run`（本 crate 纯 CPU 无视觉输出，且 4K 展示批交付前禁止提交 GPU 作业）。

详见交接报告：[docs/handoff/arch-m2.report.md](../../../handoff/arch-m2.report.md)。
