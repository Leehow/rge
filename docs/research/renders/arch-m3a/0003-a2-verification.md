# ARCH-M3A A2 · 真实 Castle 追逐机位验收

**状态：运行入口、差分工具及测试已写；Rust 构建、真实资产测量和 GPU 渲染尚未执行。**

A2 交接见 [0002](0002-a2-code.md)。本次复用原有 `dragon-chase-30s.input.json`（SHA-256 `2f4ac64f5bb493a98dc808cecdd668c80e9dc92d5d2501a7ee1b576075ad4985`）。它在 tick 3599 注入 C，最终读 tick 3600 的实际激活机位，不直接设置 Play 模式，也不把静态 `scene-gate` 的同名机位冒充脚本回放。M2b 旧记录的 7.052895 m 是同刻**命名机位**的眼位差，不能当作这次已激活机位的实测结果。

## 接手人执行（leehowpc）

1. 从同一干净提交依次执行以下 CPU 测试。无脚本特性和启用特性的切镜测试分别跑，后者也验证桥接、重载和完整例程对照。不要用跳过失败断言的方式推进图证。

   ```sh
   lpc-run.sh --no-gpu "$WORKTREE" cargo test --locked -p rge-script
   lpc-run.sh --no-gpu "$WORKTREE" cargo test --locked -p agf-client --test play_camera_baseline -- --nocapture
   lpc-run.sh --no-gpu "$WORKTREE" cargo test --locked -p agf-client --features script --test play_camera_baseline --test play_script_bridge -- --nocapture
   ```

2. 用两个相同的 release 构建参数走 CPU 回放后离屏读回；右路唯一场景输入差异为指定巨龙脚本。取新的一对结果目录，避免复用上次的文件。执行主机需已有真实 Castle 资产；本票不下载。两条命令都不创建窗口。这里选用相同的 `high`、1280×720、无时间累积和单帧即时曝光；这不是原生窗口帧历史、HUD 或性能证据。离屏方案遵循 [wgpu 的无 surface 读回示例](https://github.com/gfx-rs/wgpu-rs/blob/master/examples/capture/main.rs)，实际实现使用 AGF 的 Play 帧准备、Renderer 和现有 JPEG 读回，不引入外部引擎。

   ```sh
   lpc-run.sh --gpu --backend dx12 --cpu-prep --pull "$A2_RUN/rust" "$RESULT/rust" "$WORKTREE" \
     cargo run --locked --release -p agf-cli --features script --bin agf -- \
     play examples/play/castle-demo.play.json --inspect --replay examples/play/dragon-chase-30s.input.json \
     --ticks 3600 --size 1280x720 --quality high --capture-dir "$A2_RUN/rust" --out "$A2_RUN/rust/inspect.json"

   lpc-run.sh --gpu --backend dx12 --cpu-prep --pull "$A2_RUN/script" "$RESULT/script" "$WORKTREE" \
     cargo run --locked --release -p agf-cli --features script --bin agf -- \
     play examples/play/castle-demo.play.json --inspect --replay examples/play/dragon-chase-30s.input.json \
     --ticks 3600 --size 1280x720 --quality high --capture-dir "$A2_RUN/script" --out "$A2_RUN/script/inspect.json" \
     --script examples/scripts/castle_dragon_routine.luau
   ```

   `WORKTREE` 指本车道 checkout；`RESULT` 指新建的本地回传目录；`A2_RUN` 是每对作业独有的、以 `runs/` 开头的远程相对路径（例如 `runs/arch-m3a-a2-001`）；`lpc-run.sh` 用 desk 已有的包装器。先看两个 `.lpc/lpc-run.json`，确认 exit 0、同一干净提交、同主机和 DX12；保留作业 ID。如 GPU 不可用，显式换成 `--no-gpu` 且**两个**命令均去掉 `--capture-dir`，可以独立验证数值，图证仍为 `not_run`。

3. 从 job record 填入 `A2_COMMIT`、`RUST_JOB`、`SCRIPT_JOB`。用已有 Pillow 的本地 Python 做图证整理：

   ```sh
   python3 tools/verify_play_chase.py "$RESULT/rust/inspect.json" "$RESULT/script/inspect.json" \
     --out docs/research/renders/arch-m3a --commit "$A2_COMMIT" --host leehowpc --backend dx12 \
     --rust-job "$RUST_JOB" --script-job "$SCRIPT_JOB" --images
   ```

   两路必须在真实 `castle-demo` 的 3600 tick 选中 `follow:dragon_chase`，hero 已加载，龙在 `flap` 且分别来自 `routine`/`script`。眼位和目标分别以三维欧氏距离判定，各须 **< 0.01 m**，FOV 必须完全相同。目标为 **0 m**；摘要单独标记是否精确相等，不把阈值内的非零写成零。CPU-only 时不加 `--images`，用 `--backend cpu`，输出到独立目录以免覆盖图证摘要。

4. 目检两个 JPEG 与同机位盖章对照：确认画面非空、主体真实可见、两边一致，若画面有差异，报告而非变更视觉基线。提交 `a2-summary.json`（含输入报告 SHA-256、相机误差、作业 ID）、两张 review JPEG 和 `a2-comparison.jpg`；原始 `inspect.json`、`.lpc/` 与其他大文件留在作业目录。对照图标记「待目检」不等同验收通过。原生交互窗口仍需独立会话验证。
