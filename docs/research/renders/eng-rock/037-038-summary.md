# ENG-ROCK：037/038 合并后复验

受测提交 `claude/eng-rock@2c0776dd38cb3b422c283421189cb5da436e9f5c`（合入 `abc0f7a2`）。各阶段均在 leehowpc / Windows / DX12 配置、`dev-opt`、干净检出上执行。GPU 阶段使用 RTX 5080，驱动 621.40。耗时取自 desk 回执，阶段耗时包含等待，不是渲染性能指标。

| 请求 / 阶段 | PC 作业 ID | 退出码 | 实测结果 | 阶段耗时 |
| --- | --- | ---: | --- | ---: |
| 037 / build | `20261128-143703-88025-eng-rock-c1cfa4` | 0 | `agf-client`、`agf-cli` 构建成功；Cargo 报 9m 10s；未用 GPU | 945.045 s |
| 038 / test-1 | `20261128-143703-87824-eng-rock-c1cfa4` | 0 | 冷热 WGSL 源与入口一致、Naga 校验：1 通过 / 0 失败 / 0 忽略 / 71 过滤；0.27 s | 290.872 s |
| 038 / test-2 | `20261128-144154-3454-eng-rock-c1cfa4` | 0 | 地形过渡带 GPU 回归：1 通过 / 0 失败 / 0 忽略 / 2 过滤；67.00 s | 829.210 s |

037 请求总耗时 947.329 s；038 为 1122.079 s。038 的非匹配测试二进制各显示 0 项（第一阶段 GPU 目标 3 过滤，第二阶段库目标 72 过滤），未计为通过。GPU 回归验证合成场景开启混合后超过 400 个像素变化、切回默认后同渲染器 RGBA 字节完全复原；日志未输出开启后的精确差异数。

037 执行 `cargo build --locked -p agf-client -p agf-cli --profile dev-opt`。038 对下列过滤器分别先加 `--no-run` 编译，再执行：

```sh
cargo test --offline --locked -p agf-render --profile dev-opt --features shader-hot,gpu-tests --lib --test terrain_chunks_gpu all_shader_hot_units_match_cold_build_bytes_and_validate
cargo test --offline --locked -p agf-render --profile dev-opt --features shader-hot,gpu-tests --lib --test terrain_chunks_gpu terrain_blend_height_and_slope_noise_modify_transition_band
```

## 原始证据 SHA-256

下列相对路径以支持目录的 `logs/` 为根；只归档摘要及哈希，原始记录由 desk 保留。

| 证据 | SHA-256 |
| --- | --- |
| `desk/lanes/eng-rock/submit-requests/037.json` | `dce9c41e7c80f6ae5dd259cfb0aade924cb90be871d8cd7670f72bcf3fcf57f1` |
| `desk/lanes/eng-rock/submit-results/037.json` | `29c2bb496fe7890850eb33a736058903d04d2f47b499dd2c5242ce59eb602814` |
| `desk/lanes/eng-rock/submit-results/037-a2g7rtdj/build.log` | `0ce73399f77ed9f70ff4103a10d50754fcb89eda873f4af1ce5a6883d674922b` |
| `lpc-out/20261128-143703-88025-eng-rock-c1cfa4/lpc-run.json` | `4189ce5a594f77955b3aed0d89c18af79f7bcf34182f0723ce2d7e5ebdd42cbf` |
| `desk/lanes/eng-rock/submit-requests/038.json` | `942f1c1838fef6652c744fd20b8e128828978f10d4099a31880ac898b4e57b0b` |
| `desk/lanes/eng-rock/submit-results/038.json` | `9fd8cba94116164f3d77018d13b2bd6b247281b18d39afa10bd8ad6dfd2e5660` |
| `desk/lanes/eng-rock/submit-results/038-z8ff_gzq/test-1.log` | `8bc411ecdd9c7fc5a701e365d068b5969c04a3938e1869d6a57192d70d019d10` |
| `lpc-out/20261128-143703-87824-eng-rock-c1cfa4/lpc-run.json` | `f521a4f8f3ccb96975e705fe917760d84f0c3ef8a4a0f586e2c313efe27f39ab` |
| `desk/lanes/eng-rock/submit-results/038-z8ff_gzq/test-2.log` | `583db074dc5cd214e0153fb85a715ea6d3c0ed72e855c9e78aff9983e72e25be` |
| `lpc-out/20261128-144154-3454-eng-rock-c1cfa4/lpc-run.json` | `4140d497c2a0b78329e70233b0316d5d4c77cb7710f1ccbf2ae2bd838041b7f9` |

## 尚未验证

本轮只有构建和测试，回执无输出图片；无新 JPEG、并排图或正式像素计数。旧候选的 5 个差异像素不是本轮结果；合成场景恢复到默认也不能替代真实世界八机位严格 0 px。由 INTEG 以其当时栈顶确定正式候选与同机同资产的 pack-free release 基线，并由协调方与重构线程审阅合并冲突差异。此次仅归档文档，不重新提交 PC 作业。
