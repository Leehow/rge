# ARCH-M2 证据记录（0012-guide-typecheck）

- 车道：`ARCH-M2`（分支 `claude/arch-m2-script`，基线 `fe7813ef`，上一提交 `a78f8e73`）
- 主机：`leehowpc`（Windows 11, native）
- 性质：纯文档与静态类型检查任务（不涉及引擎 Rust 源码、渲染管线或 GPU 作业）。

## 实测命令与结果

1. **`tools/check_luau.sh --require` 对 `origin/claude/arch-cx3-luau`（`c037ac3c`）草稿做严格类型检查**
   - 检查对象（从 `c037ac3c` 临时检出到 `examples/scripts/` 后校验，校验完已清理，未污染 `claude/arch-m2-script`）：
     - `examples/scripts/point_and_click.luau`（136 行，`--!strict`）
     - `examples/scripts/camera_director.luau`（125 行，`--!strict`）
     - 同时覆检本分支已有 `examples/scripts/castle_dragon_routine.luau` 与类型定义 `scripts/types/rge.d.luau`
   - 作业 ID：`20261126-090941-70458-arch-m2-ba4486`（`--no-gpu`, `prio=0`, CPU 槽 `cpu1.lock`, `lpc_threads=6`）
   - 命令：`C:\Progra~1\Git\bin\bash.exe -c "LUAU_ANALYZE=/e/rge/tools/luau/0.748/luau-analyze.exe bash tools/check_luau.sh --require"`
   - 实测结果：**`exit 0`**（`run_seconds=1`, `total_seconds=1577`, `run.log` 为空，**0 错误 / 0 警告**）。
   - 说明：按车道隔离约束未修改 `ARCH-CX3` 的工作树、分支或报告目录，类型检查结论（0 错误）同步写入 [docs/handoff/arch-m2.report.md](../../../handoff/arch-m2.report.md) 供协调者与 `ARCH-CX3` 查阅。

2. **文档与包完整性校验**
   - `docs/13-scripting.md`：Markdown 围栏闭合检查与局部相对链接校验全过（0 broken links）。
   - `python3 tools/validate_contract.py`：PASS（2 schemas, 23 positive, 10 negative, 7 trace messages）。
   - `python3 tools/validate_test_specs.py`：passed（10 suites, 13 cases, 11 negative rejected）。
   - `bash -n tools/check_luau.sh tools/verify_local.sh`：PASS（`exit 0`）。

## 未执行项

- `scripts/tests/arch_cx3_examples.rs` 的 `cargo test` 编译与运行：`not_run`（本工单范围仅要求编写 `docs/13-scripting.md` 与用 `luau-analyze.exe` 对 CX3 草稿跑类型检查；Rust 集成测试由集成窗口或后续 `ARCH-M2b` 合并后执行）。
- GPU / 渲染作业：`not_run`（纯文档与静态检查任务，无任何视觉或渲染变更）。
