# ARCH-M3T · 同步 abc0f7a2 后的 leehowpc 复验（052–054）

三份 desk 请求、结果与 PC 原始记录一致：`claude/arch-m3t-nav@c6e9d460762878dec40026b321854ba72ce313f7`，tree `5249cf1e0e7fbec682bb86895b86b57110178923`，合并第二父提交 `abc0f7a294cae2b5fd9df2f3cba4665cfb752478`。所有作业均为 leehowpc Windows 11 原生、干净快照（`dirty_files=0`、`dirty=0`），记录的默认后端为 DX12，但均未拿 GPU 锁（`gpu_lock=false`），不构成 DX12 渲染证据。Rust 工具链为 `rustc 1.100.0 (0ef1bc386 2026-11-09)`。

## 实测结果

| 请求 | leehowpc 作业 ID | 命令 | 结果与耗时 |
| --- | --- | --- | --- |
| 052 | `20261128-143700-85857-arch-m3t-8f4dfb` | `cargo build --locked -p agf-client -p agf-cli --profile dev-opt` | 退出 **0**，默认特性构建成功，0 警告；Cargo 报告 **11 分 53 秒**，PC 作业总计 1,251 秒（含排队），desk 请求总计 1,298.564 秒。 |
| 053 | `20261128-143700-86065-arch-m3t-8f4dfb` | `cargo test --offline --locked -p agf-client --profile dev-opt --features script --lib tactical -- --nocapture`（先用 `--no-run` 编译，再释放构建槽执行） | 退出 **0**；**37 通过、0 失败、0 忽略、110 项被过滤**，测试耗时 0.27 秒；Cargo 预编译 7 分 34 秒，PC 记录编译阶段 455 秒、执行阶段 2 秒，desk 请求总计 1,857.609 秒。 |
| 054 | `20261128-143700-85856-arch-m3t-8f4dfb` | `tools/check_luau.sh --require`（Windows 包装指定 `luau-analyze 0.748`） | 退出 **0**，原始运行日志 0 字节、**0 诊断**；PC 执行 1 秒，desk 请求总计 33.795 秒。 |

- T3 地面光标：17 帧一致，Luau 调用 4 次，近／远分别是 3.341 m／8.926 m。
- T5 录制回放：46,032 字节逐字节一致，菜单／合法性调用分别为 2／17 次。T5 经 HUD 输入的回放：39 帧一致，68,109 字节，菜单／合法性调用分别为 36／17 次；策略覆盖与拒绝无效输出的负控制测试也通过。
- 与历史 T5 请求 049 的通过名单逐名对照，37 项无增缺；049 在 amax，未做跨机器耗时对比。053 的两处既有 `unused_must_use` 警告来自 `crates/agf-client/src/play/script_bridge.rs:105,122`，战术模块无警告。

## 原件与 SHA-256

路径相对于 desk 根目录（`../lpc-out/` 为 PC 拉回的本地证据）。保留原始作业 ID，不将原始日志复制到仓库。

| 原件 | SHA-256 |
| --- | --- |
| `lanes/ARCH-M3T/submit-results/052.json` | `efa5e232908d826dea16a8727bc878179dd9c2bdb84f06e96535c0ba87482ca6` |
| `lanes/ARCH-M3T/submit-results/052-yk16vaai/build.log` | `6f55b2efd14bf6faaf95798537a1d2c5d989ee1d55ac087582e93df7a43d7f56` |
| `../lpc-out/20261128-143700-85857-arch-m3t-8f4dfb/lpc-run.json` | `2310949541765903e35b3d8177d27307a15ad6753f7aa9394fb8c1256b1e3145` |
| `../lpc-out/20261128-143700-85857-arch-m3t-8f4dfb/run.log` | `1e6728d14974b3c2f3310512d67c9c8653dbff2f10be8a1d40c3bde6d51ce89d` |
| `lanes/ARCH-M3T/submit-results/053.json` | `b977dfec24831168b73db1bce6c5e0857b86001e6405d88ef9a36d1cfeed68f9` |
| `lanes/ARCH-M3T/submit-results/053-7xcxr5t5/test-1.log` | `9c07c53ab660d95addd0143ef4a030c657da240439822296dc72924685b2c884` |
| `../lpc-out/20261128-143700-86065-arch-m3t-8f4dfb/lpc-run.json` | `0d942c1e1d9763a62c731c0ec93a6a243e2d4b1078ecaef7d9fa824f2dc1eea6` |
| `../lpc-out/20261128-143700-86065-arch-m3t-8f4dfb/run.log` | `99ef66f2549d3b35c5505e11243c6e67f20fedd7986c4812923209b2b953f4bb` |
| `lanes/ARCH-M3T/submit-results/054.json` | `b3beaaf8066b6ad11341edc5dcfb445de2ebd6f983c061dc7477630b3ef38f0f` |
| `lanes/ARCH-M3T/submit-results/054-vflwev7j/luau-analyze.log` | `25230e2e393605a96147b438dca10be47922579f1b90987055da64887e3603aa` |
| `../lpc-out/20261128-143700-85856-arch-m3t-8f4dfb/lpc-run.json` | `f9ddaf9e6369831f2adcc1d33db9c6009b8caabcbfe188588543a210914013fe` |
| `../lpc-out/20261128-143700-85856-arch-m3t-8f4dfb/run.log` | `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855` |

## 未执行

本工单没有渲染作业，没有 JPEG 或同机位对照；原生窗口、真实外部后端也未验收。052–054 仅证明车道提交的构建和 CPU／Luau 复验，不替代 INTEG 5t 在独立候选上的验证。INTEG 按许可清单挑取 T4/T5 相关提交与证据，不整支合并车道；在候选上运行工作区失败名单对照、同机 DX12 八机位 0 px、带脚本的战术测试与严格 Luau 检查。本轮未重复投单。
