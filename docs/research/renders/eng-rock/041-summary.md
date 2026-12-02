# ENG-ROCK 041：S2 夹具修正后的两项定向回归通过

Desk 请求及两份实跑记录均指向已推送的 `claude/eng-rock@1e92d8fe389aa2e7b2bb28fdea8318838f610c29`（无未提交源改动，集成基座 `441fcc97011e0c4b0e4e555d497cfef2e3d93b59`）。环境：leehowpc / Windows 11 / DX12 / RTX 5080，`dev-opt`。本次只收件和归档，不修改引擎、测试、场景或基线。

| 阶段 | PC 作业 ID | 退出码 | 实跑结果 | 测试耗时 |
| --- | --- | ---: | --- | ---: |
| test-1 | `20261128-201613-76892-eng-rock-c1cfa4` | 0 | 渲染库 1 通过，0 失败，0 忽略；库 73 项及集成目标 3 项被过滤 | 0.43 s |
| test-2 | `20261128-201757-14886-eng-rock-c1cfa4` | 0 | 地形 GPU 集成目标 1 通过，0 失败，0 忽略；集成目标 2 项及库 74 项被过滤 | 48.33 s |

Desk 对两项均先执行同参数的 `--no-run` 编译，再分别执行：

```sh
cargo test --offline --locked -p agf-render --profile dev-opt --features shader-hot,gpu-tests --lib --test terrain_chunks_gpu all_shader_hot_units_match_cold_build_bytes_and_validate
cargo test --offline --locked -p agf-render --profile dev-opt --features shader-hot,gpu-tests --lib --test terrain_chunks_gpu terrain_blend_height_and_slope_noise_modify_transition_band
```

- 第一项越过了 [040 的旧入口失败点](039-040-summary.md)，通过了 [冷热入口和 WGSL 逐字节相等、磁盘及内嵌两种加载路径的 Naga 校验](../../../../crates/agf-render/src/lib.rs#L3973)。
- 第二项实际初始化渲染器并读回 256×192 的合成地形，在启用高度混合和坡度噪声后，通过“超过 400 个像素的至少一个 RGB 通道变化大于 2”的断言；切回默认后 RGBA 不同字节数为 **0**。日志没有打印精确的变化像素数，不能把阈值当实测值。[测试与断言](../../../../crates/agf-render/tests/terrain_chunks_gpu.rs#L422)。
- 请求总耗时 252.219 s（含排队与编译等开销），不作性能结论。回执无输出文件，GPU 测试只在内存读回，没有可缩小或评审的 JPEG。这不是正式八机位像素门禁，也不替代真实场景验收。

## 证据 SHA-256

路径相对于支持目录的 `logs/`。

| 证据 | SHA-256 |
| --- | --- |
| `desk/lanes/eng-rock/submit-requests/041.json` | `9bee59765672301912f94f197ebf578d93d811079d7d45488e7fd67d20c359e9` |
| `desk/lanes/eng-rock/submit-results/041.json` | `17e75c3443e466dd56da0f76192bb35b72a7164d242a632df5cafb5d0fea6025` |
| `desk/lanes/eng-rock/submit-results/041-icytun3b/test-1.log` | `b825baed3dc0f0b17a4e7c5047f2f45f856fa3951a175c33184433c9664f2eaf` |
| `desk/lanes/eng-rock/submit-results/041-icytun3b/test-2.log` | `113cb40b2c89a72b6ac9fd7fef45caf8a51c5fb27700b5c727f16134a14cc4bd` |
| `lpc-out/20261128-201613-76892-eng-rock-c1cfa4/lpc-run.json` | `537142cec3c2695cb449172c47171111dc361a24b6310f06bd401f085a834f41` |
| `lpc-out/20261128-201757-14886-eng-rock-c1cfa4/lpc-run.json` | `fb7a78159a2c753ee28914031e517c7a1047ff5799e63e098e376f21207fee5e` |

## INTEG 交接

候选代码 SHA 为 `1e92d8fe389aa2e7b2bb28fdea8318838f610c29`，不是随后生成的纯证据提交。请协调员和重构线程先审查 `git show --cc e0dc5960dee4ff9f440087c9185935386e8c531b -- crates/`；该命令输出非空，合并差异块出现在 `crates/agf-client/src/world_builder.rs` 的测试模块。审查通过后由 INTEG 按当时的栈顶运行正式门禁；本轮未执行完整工作区检验、DX12 同机八机位严格零差、Luau、独占 UI 性能或 amax/Vulkan。
