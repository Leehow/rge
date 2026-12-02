# ARCH-M3T · 034 合并后的构建门禁

- 分支 `claude/arch-m3t-nav`，受测提交 `00a23c6cda71180f0bcffc6b02048664cbe11fc1`，构建快照无未提交改动。两个父提交分别是 `5a9598b0412c856641d399b352e716066a59c7c8` 和 `bde6ddf0ea4277b2293809ead9582ec8931859ec`；该提交包含 T2 `f6cfd6b4` 和集成基线 `4f71c728`。远端车道引用、请求及回传 SHA 一致。
- desk 请求 `034`；作业 `20261126-144720-30859-arch-m3t-8f4dfb`；leehowpc / Windows 11，CPU 作业，未使用 GPU。命令 `cargo build --locked -p agf-client -p agf-cli` **退出 0**；Cargo 报告 `dev` 构建 **43.66 s**，desk 阶段总计 **795.087 s**（含排队、同步及回传，非编译时间）。
- 回传原件位置（相对 desk 根目录）及 SHA-256：

| 原件 | SHA-256 |
| --- | --- |
| `lanes/ARCH-M3T/submit-results/034.json` | `6d668c844c9445be4f9024132511f89c086b294e6560f94fcf457c3cd1988c26` |
| `lanes/ARCH-M3T/submit-results/034-rmipcikh/build.log` | `be407dcec7927cd7c8baa192c07397b1e91ec92cc909754e4929fa819cd49a24` |
| `../lpc-out/20261126-144720-30859-arch-m3t-8f4dfb/lpc-run.json` | `ecf07407e3c3b3f47a6ac3df7c67f433523de23e2dcaabc28e3cce3c8316db99` |

该作业只证明合并提交可构建，不证明 T3 改动通过。没有产出图片；DX12 绘制、离屏 HUD 图像和原生窗口均为 `not_run`。
