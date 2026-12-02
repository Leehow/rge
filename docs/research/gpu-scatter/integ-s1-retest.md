# GPUSCATTER-S1：冷源登记与冷热一致性修复的 leehowpc 复验

请求 003–005 实测同一干净提交 `661219c40b743449e82b4aea1d0aed45c1810788`（源码树 `b451a16a3efb59638a89d1dee9a17fdf483f0f6f`），均正常结束。此前 `2699c00d` 构建时的 E0004 在修复提交上不再出现。测试机为 leehowpc / Windows / RTX 5080，记录的默认后端是 DX12；本轮未取得 GPU 作业锁，不能据此认定实际 DX12 渲染通过。

| 请求 · 阶段 | 作业 ID | 实际命令 | desk 阶段耗时 | 退出码及结果 |
| --- | --- | --- | ---: | --- |
| 003 · build | `20261128-125133-33374-integ-gpu-scatter-s1-e31a29` | `cargo build --locked -p agf-client -p agf-cli --profile dev-opt` | 175.690 s | 0；编译通过；未运行测试 |
| 004 · test-1 | `20261128-125133-33274-integ-gpu-scatter-s1-e31a29` | `cargo test --offline --locked -p agf-assets -p agf-client --profile dev-opt gpu_scatter` | 111.043 s | 0；4 通过 / 0 失败 / 1 忽略 / 358 筛除 |
| 004 · test-2 | `20261128-125324-72295-integ-gpu-scatter-s1-e31a29` | `cargo test --offline --locked -p agf-assets -p agf-client --profile dev-opt world_hot` | 408.898 s | 0；15 通过 / 0 失败 / 0 忽略 / 348 筛除 |
| 005 · test-1 | `20261128-125133-33607-integ-gpu-scatter-s1-e31a29` | `cargo test --offline --locked -p agf-render --profile dev-opt --lib all_units_compose_and_validate_with_naga` | 433.383 s | 0；1 通过 / 0 失败 / 0 忽略 / 69 筛除 |

请求总耗时（含排队等）：003 **177.759 s**，004 **521.880 s**，005 **435.775 s**。测试先用同一过滤加 `--no-run` 编译，再实际执行；表中的筛除数按各测试目标加总，`gpu_scatter` 与 `world_hot` 有两项重叠，不能将两行视为不重复的用例数。

- `gpu_scatter` 验证默认关闭及配置校验、散布阶段跳过 CPU 草并将开关计入阶段键，以及热改分类和冷热构建一致性。真实 GPU 用例 `gpu_scatter_s1_world_anchored_lod_and_hot_parity` 按 `#[ignore]` 跳过，不计通过。
- `world_hot` 的 15 项均通过，包括 PBR 资产热更和继承链策略变化。
- `all_units_compose_and_validate_with_naga` 通过：逐单元校验冷源、磁盘热源和内嵌回退，并比较 WGSL 字节及入口元数据。这是着色器静态校验，不是 GPU 执行。

三个请求均无图像输出（`output_paths: []`）；没有本轮原图、缩小版或前后对照可归档。

## 原始凭据

以下路径相对于支持目录 `logs/`。每个作业同目录另有完整 `run.log`。

| 路径 | SHA-256 |
| --- | --- |
| `desk/lanes/GPUSCATTER-S1/submit-results/003.json` | `e1ae83b87ffa7590c5ef1beaa593c2263c77b14aa5b2b315808966946fc99872` |
| `desk/lanes/GPUSCATTER-S1/submit-results/003-1r9ja7yn/build.log` | `1a0ab6cfa65613b6c656b7a0662b367d1e62319f8e61cd0072c2d7e1f001eceb` |
| `lpc-out/20261128-125133-33374-integ-gpu-scatter-s1-e31a29/lpc-run.json` | `d4f1c9fde56d0f07ad0f31b469fd8067e347227ed9c88c153d8334e7f965e3a6` |
| `desk/lanes/GPUSCATTER-S1/submit-results/004.json` | `f49a014c3974ad9a116ae99349a1a6e19dc31f605d7725129ea0ee3eda5cfc64` |
| `desk/lanes/GPUSCATTER-S1/submit-results/004-xbpkf514/test-1.log` | `5e47041d98c8924c8dcdd764abdd7cbaa97d74a9ca2611d90c4d48f5f95098b2` |
| `lpc-out/20261128-125133-33274-integ-gpu-scatter-s1-e31a29/lpc-run.json` | `b05518894a97db6e68f67083b28f5538b0de89608f5dccc3842e5a772d145f3c` |
| `desk/lanes/GPUSCATTER-S1/submit-results/004-xbpkf514/test-2.log` | `6eacbc74d313bace404e3ccd2ce41fbe2ba8401cf5915058bdf3f8190d533e12` |
| `lpc-out/20261128-125324-72295-integ-gpu-scatter-s1-e31a29/lpc-run.json` | `14d0f772e34774012f70988a314c87129892f092875f44d65534bd89314e67fc` |
| `desk/lanes/GPUSCATTER-S1/submit-results/005.json` | `aa19136da51708580b850389ef7776ba725f92f08341103284ad4b8672793589` |
| `desk/lanes/GPUSCATTER-S1/submit-results/005-yb_s4q48/test-1.log` | `66f166f47d4f8842a1a5acdd7e7f57abcbdefc0ba21163348baeadc014becfa4` |
| `lpc-out/20261128-125133-33607-integ-gpu-scatter-s1-e31a29/lpc-run.json` | `4c7297026cf5998ac5e12be01c4f9a5da23327276f6f77a2e0cb424f13ed4d3a` |

## 006 渲染库全量复验

INTEG 在 `1e9c4868` 的 workspace 门禁中观察到 1 项新增失败：冷热 WGSL 一致性测试未处理 `GpuScatter` 的 `Single` 形式。修复提交 `7c2ddae7ee7601523d989379a747339be9ba6dcd` 只补该测试分支，不改生产代码、WGSL 或默认关闭设置。

desk 请求 `006` 在 leehowpc（Windows 11；默认后端 DX12）执行该干净提交，源码树 `ee6fe2ad1e01b74e13cadb975908e3e4a7184938`，作业 `20261128-133924-53362-integ-gpu-scatter-s1-e31a29`。先编译再运行：

```sh
cargo test --no-run --offline --locked -p agf-render --profile dev-opt --lib
cargo test --offline --locked -p agf-render --profile dev-opt --lib
```

退出码 0：**70 通过、0 失败、0 忽略、0 筛除**。原失败项 `shader_validation::shader_hot_assembled_sources_are_byte_identical_to_cold_builds_and_validate` 和 `shader_hot::tests::all_units_compose_and_validate_with_naga` 均通过。测试进程用时 1.34 s，desk 请求用时 141.590 s（含排队等）。该作业未持有 GPU 锁，未运行渲染或像素比对，无图像可归档。

| desk 请求或作业的原始凭据 | SHA-256 |
| --- | --- |
| 请求 `006.json` 的结果 | `96b5b4497ae18a7c1df4e20077cfc5458539e31a9d7a7d01620cdaebb5715fba` |
| 请求阶段记录 `test-1.log` | `2c4ee96d6d71fead7734a62ffad4f601a1ac8a32febdd17902025141fff0b014` |
| 作业记录 `lpc-run.json` | `3d5734fadbe49d69246d06f434cefe710388fd74bc3539b2f0a4bf84f2b38ea8` |
| 作业测试日志 `run.log` | `17b5d308f0c98011d9fab0216806177e9e33537052d4ad2e61788aea9ce85112` |

## 待 desk 执行的 INTEG 门禁

在包含 `7c2ddae7ee7601523d989379a747339be9ba6dcd` 的集成候选上执行 workspace 相对 `ac13bff1` 的失败名单比较（要求 0 新失败）、默认关闭且清空私有资产环境的同机 DX12 release 八机位差分（要求 0 px）、`tools/check_luau.sh --require`、独占 `ui_perf`（10 ms）。amax/Vulkan 仍待验证；本次不是门禁通过或已合并的记录。
