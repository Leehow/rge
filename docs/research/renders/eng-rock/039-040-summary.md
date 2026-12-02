# ENG-ROCK：039 构建通过，040 入口校验失败

两份请求及实跑阶段都指向已推送的 `claude/eng-rock@e0dc5960dee4ff9f440087c9185935386e8c531b`，第二父提交是 `441fcc97011e0c4b0e4e555d497cfef2e3d93b59`。主机 leehowpc / Windows / DX12，配置 `dev-opt`。回执耗时含等待，不是性能数据。

| 请求 / 阶段 | PC 作业 ID | 退出码 | 实测结果 | 阶段 / 请求耗时 |
| --- | --- | ---: | --- | --- |
| 039 / build | `20261128-190018-43471-eng-rock-c1cfa4` | 0 | `agf-client` 与 `agf-cli` 构建成功；Cargo 报 12m 00s | 1108.332 / 1113.692 s |
| 040 / test-1 | `20261128-190019-43566-eng-rock-c1cfa4` | 101 | 两个目标编译成功；库目标实跑 1 项：0 通过、1 失败、0 忽略、73 过滤，测试进程报告 0.26 s | 1623.703 / 1629.462 s |
| 040 / test-2 | 无 | — | 地形过渡带 GPU 测试未执行；desk 在第一阶段失败后停止 | — |

039 请求命令为 `cargo build --locked -p agf-client -p agf-cli --profile dev-opt`。040 的第一阶段先加 `--no-run` 编译，再执行：

```sh
cargo test --offline --locked -p agf-render --profile dev-opt --features shader-hot,gpu-tests --lib --test terrain_chunks_gpu all_shader_hot_units_match_cold_build_bytes_and_validate
```

未执行的第二阶段使用相同参数，将过滤器换为 `terrain_blend_height_and_slope_noise_modify_transition_band`。编出该 GPU 测试二进制或日志显示拿到 GPU 锁，都不等于已运行该测试。

## 失败定位

- [冷构建测试的 GpuScatter 夹具](../../../../crates/agf-render/src/lib.rs#L4075)仍要求 `main_grass` 与 `clamp_indirect`，此文件与第一父提交的 Git blob 相同。
- [S2 WGSL](../../../../crates/agf-render/src/gpu_scatter.wgsl#L361)、[运行时管线](../../../../crates/agf-render/src/gpu_scatter.rs#L397)及[热加载登记](../../../../crates/agf-render/src/shader_hot.rs#L346)都使用 `count_tiles`、`prefix_sum_tiles`、`emit_tiles`；WGSL 与热加载登记文件和第二父提交的 blob 相同。
- 040 在冷构建夹具的校验步骤报 ``gpu_scatter: missing required WGSL entry point `main_grass```，尚未走到该单元的冷热源码与入口精确对比。因此已确定的阻断是合并后旧测试夹具与 S2 入口不一致；不能由此推断 GPU 散布运行失败。

## 原始证据 SHA-256

相对路径以支持目录的 `logs/` 为根。回执没有输出图：本轮只归档摘要和哈希，无新 JPEG、并排图或像素计数。037/038 的通过和旧候选的 12 张零差 PNG 不能替代本提交的实测。

| 证据 | SHA-256 |
| --- | --- |
| `desk/lanes/eng-rock/submit-requests/039.json` | `75a9dd9c93604d6dc83cdf090ce7fb8b4ce4fd7a3ea4bc0ae1b5765a6c2cbf13` |
| `desk/lanes/eng-rock/submit-requests/040.json` | `2c599e4007ea479f4e8848d7690a4e924fc4d4853045a1f6d678ecbe0c939ded` |
| `desk/lanes/eng-rock/submit-results/039.json` | `698f5954c528cfc709dbb01c7f5e657035b64914f9758f40da5beac33abcc147` |
| `desk/lanes/eng-rock/submit-results/040.json` | `384a6cfbfd7fcc5dd2fc1ea1acec717f81ea4cb607e230e3aa6298d9cb18aeb1` |
| `desk/lanes/eng-rock/submit-results/039-ci1nbr8v/build.log` | `325015b1b0054a266fc60e5c81e89760e1e3bad6d47cf91ee3292d770ade7bd7` |
| `desk/lanes/eng-rock/submit-results/040-ykekl7gr/test-1.log` | `33b022623fdd3b8f926ec52fc709a046a3c5790bb1fe7fb90330d0b2eb30486a` |
| `lpc-out/20261128-190018-43471-eng-rock-c1cfa4/lpc-run.json` | `e6fcc81c49feff9a811983c4b65ee009346e2c57c0430479be16a999d37c34b3` |
| `lpc-out/20261128-190019-43566-eng-rock-c1cfa4/lpc-run.json` | `3da69538709afaeb4a9c83b83a835c0b1ae9507dcec7cdd9b19f79ab8119e4aa` |

本次是收件工单，不改实现或测试、不重投。下一修复工单应同步冷夹具的 S2 入口，保留源码字节相等、入口相等及 Naga 校验；在修正提交上重新跑两个过滤器，通过后再流转 INTEG。正式工作区、同机同资产八机位零差、Luau 和独占 UI 门禁未在本轮执行。
