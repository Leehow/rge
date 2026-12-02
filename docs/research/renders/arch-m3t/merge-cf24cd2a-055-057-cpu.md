# ARCH-M3T · 同步 cf24cd2a 后的 leehowpc 复验（055–057）

desk 请求、结果和 PC 原始记录均指向 `claude/arch-m3t-nav@dee96f7c550fdb53fd3576edd58ef63042281382`、tree `40f25bf008e0ef804290cba219a1b21b193ff514`。合并第二父提交为 `cf24cd2ad71cdc59b59041d910fa9c343c5ae360`。三项作业均在 leehowpc（Windows 11 原生）运行，PC 快照无脏文件，Rust 为 `rustc 1.100.0 (0ef1bc386 2026-11-09)`。记录中的默认后端是 DX12，但三项均未取得 GPU 锁，也没有渲染。

## 实测结果

| 请求 | leehowpc 作业 ID | 实际命令 | 退出码、结果与耗时 |
| --- | --- | --- | --- |
| 055 | `20261128-165029-55744-arch-m3t-8f4dfb` | `cargo build --locked -p agf-client -p agf-cli --profile dev-opt` | **0**；默认特性构建通过，无编译警告。Cargo **1 分 47 秒**；PC 命令 108 秒，PC 作业合计 172 秒，desk 请求合计 584.281 秒。 |
| 056 | `20261128-165029-55558-arch-m3t-8f4dfb` | `cargo test --offline --locked -p agf-client --profile dev-opt --features script --lib tactical -- --nocapture` | **0**；**37 通过、0 失败、0 忽略、115 项被过滤**，测试本体 **0.21 秒**。先加 `--no-run` 预编译（Cargo **3 分 37 秒**，PC 218 秒），释放构建槽后执行（PC 1 秒）；PC 合计 309 秒，desk 合计 400.408 秒。 |
| 057 | `20261128-165029-55557-arch-m3t-8f4dfb` | `tools/check_luau.sh --require`（Windows 包装指定 `luau-analyze 0.748`） | **0**；原始运行日志 0 字节，**0 诊断**。PC 命令 1 秒，PC 合计 3 秒，desk 合计 18.336 秒。 |

- T3 地面光标回放：17 帧一致，Luau 调用 4 次，近／远为 3.341／8.926 m。
- T5 录制回放：46,032 字节逐字节一致，菜单／合法性调用 2／17 次；经 HUD 输入的回放：39 帧一致、68,109 字节，调用 36／17 次。策略覆盖及拒绝无效输出的负控制通过。
- 与上一合并提交的 053 逐名核对，37 个通过项完全相同；过滤数从 110 变为 115，不对被过滤测试作通过判断。056 仍报告两处既有的 `unused_must_use` 警告（`crates/agf-client/src/play/script_bridge.rs:105,122`）；预编译和运行阶段打印的是同两处警告。

## 原件与 SHA-256

以下路径相对于 desk 根目录；`../lpc-out/` 是从 PC 拉回的原件。通过作业 ID 和完整提交与 desk 结果交叉核对。

| 原件 | SHA-256 |
| --- | --- |
| `lanes/ARCH-M3T/submit-requests/055.json` | `90d6f2e5c6ea6667faa8049e5ffb2ad40b340946bcef890cfe8cfdec66a84398` |
| `lanes/ARCH-M3T/submit-results/055.json` | `7211586d086aaa1f9cdda03c0e9006c6847e15b02ad1b21fa4c9d24a6d227fe4` |
| `lanes/ARCH-M3T/submit-results/055-5iuk2e6q/build.log` | `3d65ecf3e9ab5c47a4490723813a3b9c48dcae819a8da4604fd763bae1f2a060` |
| `../lpc-out/20261128-165029-55744-arch-m3t-8f4dfb/lpc-run.json` | `9c9caf054d3ed00cdde82561f1946cdc65d63d2d71055c76a2cbe76fb44c8612` |
| `../lpc-out/20261128-165029-55744-arch-m3t-8f4dfb/run.log` | `c43ce5ca597651d55ae68b3600e749e025361b804324e779d48ed44080a8918e` |
| `lanes/ARCH-M3T/submit-requests/056.json` | `44f517f962e0022d380551151e5acb5e5ce7baac9b844801c0fedfa7dbba0b09` |
| `lanes/ARCH-M3T/submit-results/056.json` | `7246ee76da7817dc70a89cbdd2f997644fb0671e3368d530a80ed2a682f655f8` |
| `lanes/ARCH-M3T/submit-results/056-z97gk63_/test-1.log` | `17912edd65178a08b81d321ab2b333200e87bd55b30d543272694e36bcd77ffa` |
| `../lpc-out/20261128-165029-55558-arch-m3t-8f4dfb/lpc-run.json` | `8da888b388985300d05569075cc96dbc7b532152e31f512ae228abf0d2a970f9` |
| `../lpc-out/20261128-165029-55558-arch-m3t-8f4dfb/run.log` | `1bc7e1b710d56e348862f7365409242e06acd12bcddd59a64dcd2ea15c15f068` |
| `lanes/ARCH-M3T/submit-requests/057.json` | `5a77d618ee69413f48f6613ede9f999ae4ba8db26c22fd2a477e3bd813e646dc` |
| `lanes/ARCH-M3T/submit-results/057.json` | `2c4a6823d55a9cfe0592e10f9593f8ea29eea3689e02b763dbcae3e39bd37352` |
| `lanes/ARCH-M3T/submit-results/057-jpgn66h5/luau-analyze.log` | `93bbb8fe44ff6cfcabef758ff6a08dc3ee2140d2c7f1240f167ecf207a6f4565` |
| `../lpc-out/20261128-165029-55557-arch-m3t-8f4dfb/lpc-run.json` | `bfa565b0e4581f5775e995b42865d22eafb8223653b929d19f9fbc99cb7ef010` |
| `../lpc-out/20261128-165029-55557-arch-m3t-8f4dfb/run.log` | `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855` |

## 验证边界和移交

本批无渲染作业，未生成图像，不制作 JPEG 或对照图；原生窗口与真实外部后端未验收。这批结果只证明车道提交的构建与 CPU／Luau 复验，不能替代 INTEG 5t 在独立候选上执行的工作区失败名单对照、同机 DX12 八机位零像素差异、带脚本的战术测试与严格 Luau 检查。INTEG 只摘取许可清单内的提交和证据，不整支合并车道；本轮不追加或重复提交 PC 作业。
