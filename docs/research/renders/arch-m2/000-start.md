# ARCH-M2 证据记录（000-start）

- 车道：`ARCH-M2`（分支 `claude/arch-m2-script`，基线 `fe7813ef`）
- 性质：纯 CPU、纯加法 Luau 脚本宿主 crate（`crates/rge-script`），不改动渲染管线或视觉输出；按 brief 约束在 4K 展示批交付前不提交 GPU/渲染作业，不生成替代截图。

## 已执行本地检查
- `python3 tools/validate_contract.py`：PASS
- `python3 tools/validate_test_specs.py`：passed
- `bash -n tools/check_luau.sh tools/verify_local.sh`：PASS
- `api_schema.rs` ↔ `scripts/types/rge.d.luau` 逐字节一致性与 `bindings.rs` 注册覆盖率：PASS（13,070 bytes, 10 namespaces, 72 functions）
- `examples/scripts/castle_dragon_routine.luau` ↔ `examples/worlds/castle-dragon.routine.json` 锚点/段/时长/路径点一致性：PASS
- `bash tools/check_luau.sh`：`not_run`（exit 77，`luau-analyze` 未安装）

## 未执行 / 阻断项
- `cargo test -p rge-script`（leehowpc `--no-gpu`）：**blocked**，等待 `AMAX-LANE 0077d` 将 `mlua 0.12.2`（`features = ["luau", "vendored"]`）及其传递依赖补入离线 registry，并由集成窗口更新 `Cargo.lock`。
- `luau-analyze --strict`：**not_run**，等待部署 Luau `0.748` 二进制。
- GPU / 视觉渲染：**not_run**（本项无视觉变更且 4K 展示批交付前禁止 GPU 作业）。

详见交接报告：[docs/handoff/arch-m2.report.md](../../../handoff/arch-m2.report.md)。
