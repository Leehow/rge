# ARCH-M3T T2 · 003c 战术单测整组复验

- 测试源：`claude/arch-m3t-nav@f6cfd6b4ef020d566d2a8d5fbe9be1df0597f679`，tree `37d9082344f01773a0c55d57172c29193b1a7136`，工作树干净。远端分支、请求、回传记录和本地测试源一致。
- desk 请求 `033`，PC 作业 `20261126-131128-40642-arch-m3t-8f4dfb`，2026-11-26 18:11–18:12 UTC。leehowpc / Windows 11，CPU 作业，未持有 GPU 锁。实际命令：`cargo test --offline --locked -p agf-client --lib tactical -- --nocapture`。
- 结果：**29 通过、0 失败、0 忽略、0 measured、63 过滤，退出 0**。测试程序报告 1.05 s（不含构建或排队）。29 条成功记录的用例名称与 [003b 旧版隔离表](t2-003b-cpu.md) 逐一吻合。本轮不改测试，不需补跑失败用例。
- 完整记录由 desk 的 `lanes/ARCH-M3T/submit-results/033.json` 索引，回传日志为 `lanes/ARCH-M3T/submit-results/033-x04e9w4o/test-1.log`（SHA-256：`b99d11027f987d2df82d58c9a57bd82a6b9bd2a6c21f8b875985388de45556ac`）。PC 作业根下保存 `jobs/20261126-131128-40642-arch-m3t-8f4dfb/{run.log,lpc-run.json}`；本文件仅提交摘要。
- 仅验证了 CPU 单测。DX12 HUD 离屏渲染、对照图和原生窗口烟测均未运行。
