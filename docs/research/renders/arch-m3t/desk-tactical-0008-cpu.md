# ARCH-M3T · desk-tactical-0008 战术 CPU 复验

Desk 作业 `20261128-190852-55625-integ-m3t-c-96690a` 实际运行于 leehowpc（Windows 11 原生）。尽管作业名包含 `integ-m3t-c`，原始 `lpc-run.json` 记录的是 detached `HEAD`、提交 `3ba0cbdd10b0e0fe4fb3c46ceb85f57b62ef53dc`、tree `df5d4908b1678d6f8abc12a5ee6354132a2c94c4`、`dirty=0`、`is_integ_commit=false`。提交与 tree 均与车道 `claude/arch-m3t-nav` 的 `3ba0cbdd` 一致；本次结果不算 INTEG 5t 独立摘取候选的验收。

## 实测结果

```sh
cargo test --offline --locked --profile dev-opt -p agf-client -p agf-core --features agf-client/script tactical
```

| 测试目标 | 通过 | 失败 | 忽略 | 过滤 | 测试本体 |
| --- | ---: | ---: | ---: | ---: | ---: |
| `agf-client` 库 | 37 | 0 | 0 | 115 | 0.27 秒 |
| `agf-core` 库 | 33 | 0 | 0 | 89 | 0.65 秒 |

作业退出 **0**，合计 **70 通过、0 失败**。其他测试目标未匹配任何用例，不计通过。与请求 059 的原始日志按测试名比较，059 的 37 项通过用例在本次全部通过。T3/T5 回放与负控制用例通过；本命令没有 `--nocapture`，本次日志未打印帧数、字节数或调用计数。编译与运行阶段均打印 `crates/agf-client/src/play/script_bridge.rs:105,122` 两处既有 `unused_must_use` 警告，不是四处独立警告。

PC 记录：预编译 421 秒、执行 4 秒、作业合计 514 秒；desk 提交结果另记 3,125 秒。两者不是同一计时口径。作业未占 GPU 锁，无渲染、无图像产物。独立候选的工作区失败名单对照、DX12 八机位零像素差异、带脚本战术测试及严格 Luau 检查不由本作业签收；原生窗口、IME 与真实外部后端亦未验证。

## 原件与 SHA-256

路径相对 desk 根目录；`../lpc-out/` 为 PC 拉回副本。

| 原件 | SHA-256 |
| --- | --- |
| `lanes/ARCH-M3T/submit-results/desk-tactical-0008.json` | `36944b32f758b1f1f3ca499a5f2b9248f92c5c306d73b3ba00565a6d8129935a` |
| `lanes/ARCH-M3T/submit-results/desk-tactical-0008.log` | `cbc7f550b3794eea913931d6ec155573fae1829bf5c57c0837d0ca1cdf416184` |
| `../lpc-out/20261128-190852-55625-integ-m3t-c-96690a/lpc-run.json` | `15d195f4b19782e71b38fe7a49eadd1a192b90da535b7262fef98d1af6687389` |
| `../lpc-out/20261128-190852-55625-integ-m3t-c-96690a/build.log` | `3217146e46a15e7dd3d42d75076b376534f708d40a7e0d4d7cfa50f6a6e770c4` |
| `../lpc-out/20261128-190852-55625-integ-m3t-c-96690a/run.log` | `97553092ebb6a12e2f9f0aebcb38cb536cfb074e60174862660456dcd83461ee` |
| `../lpc-out/20261128-190852-55625-integ-m3t-c-96690a/job.log` | `c06d71b01fb54b3d2190e0cf8abc380b85d2262243c5b218f37be3ef26851623` |
