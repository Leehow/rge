# GPU Scatter S2：合并候选构建与定向回归

实测候选：`claude/integ-gpu-scatter-s2@88d617bfdca82ab4671fb4c88f5bb5833fe7a807`（tree `3529fee13ceed401c14a92eab281eab8c4e5cfb7`），父提交 `abc0f7a2` 与 `c818a6c0`。三份 leehowpc Windows 回执、阶段日志的提交及源码树一致，均为干净快照。日志的 DX12 标签是平台默认后端；三个作业均走非 GPU 队列。

| 请求 | leehowpc 作业 ID | 命令 | 退出码 | 实测 | 请求端到端 |
| --- | --- | --- | ---: | --- | ---: |
| 001 | `20261128-143530-49777-integ-gpu-scatter-s2-63e778` | `cargo build --locked -p agf-client -p agf-cli --profile dev-opt` | 0 | 构建完成；Cargo 10.26 s | 2074.157 s |
| 002 | `20261128-143529-49544-integ-gpu-scatter-s2-63e778` | `cargo test --offline --locked -p agf-render --profile dev-opt --lib` | 0 | 72 通过 / 0 失败 / 0 忽略 / 0 筛除；测试 1.07 s | 1071.100 s |
| 003 | `20261128-143529-49620-integ-gpu-scatter-s2-63e778` | `cargo test --offline --locked -p agf-client -p agf-assets --profile dev-opt gpu_scatter` | 0 | 4 通过 / 0 失败 / 2 忽略 / 358 筛除 | 1969.675 s |

002 的以下两项都实际通过，覆盖 S2 合并涉及的冷热着色器一致性和 Naga 校验：

- `shader_validation::shader_hot_assembled_sources_are_byte_identical_to_cold_builds_and_validate`
- `shader_hot::tests::hot_composed_sources_match_cold_embedded_and_validate_with_naga`

003 的 4 项通过来自 agf-assets（1）与 agf-client（3）。`gpu_scatter_s1_world_anchored_lod_and_hot_parity`、`gpu_scatter_s2_determinism_scale_and_slope_parity` 已编译但被忽略，不能算 GPU 通过。

## 原始凭据 SHA-256

回执和阶段日志保留在 desk 的 GPUSCATTER-S2 请求回收目录，LPC 记录按上表作业 ID 查找。三项均未输出渲染或像素对照，不复制[来源分支的历史 JPG](../renders/gpu-scatter/)作为本候选证据。

| 凭据 | SHA-256 |
| --- | --- |
| 001.json | `4dd563140be8478f9a0ae942c2fa473e4e08315ce64a9585999eb765b17fde77` |
| 001 阶段日志 | `baaef9f3144a19cadfdfa6559a8625f38676732dc7e1b9dcfa71281204d618db` |
| 001 LPC 记录 | `0633d61a6654090694759d073c79b5c5aba739c4e73d4d0d4609a0e20e9ea903` |
| 002.json | `51f05a487bd0e73a472b1f43375ccf310aa23d3fd000b8d068a5f2c8ae7bd36a` |
| 002 阶段日志 | `e4c6e927aab104845111518b6e45df1a96d6296b59731faafead18e750475911` |
| 002 LPC 记录 | `523053d263e3a6b14dce4f290a0fb523edb6f6bfcdaac1ab3212c0bbf8c604d1` |
| 003.json | `a9fa204452d8b72791f6ecce27dd8923fbc15c3ea564901eb07c4b26b59596bd` |
| 003 阶段日志 | `d3fadb98b4fdb5cac48273e427f42006b23758433180b87c8e1993b248a435f7` |
| 003 LPC 记录 | `913d577398d1dd652133add3dd30c88d085ec68de7ea2c7063f55281ceefb988` |

## Showcase S01 合并后复验

实测合并候选：`claude/integ-gpu-scatter-s2@441fcc97011e0c4b0e4e555d497cfef2e3d93b59`（tree `8b6991862cec19e8163a88f135a109987afce915`），父提交 `65cb74eb` 与 `cf24cd2a`。004–006 的请求、阶段回执、LPC 记录与本地 Git 候选一致；三项均为 leehowpc / Windows 11 的干净快照，未申请 GPU。LPC 标记的 DX12 是平台默认后端，不是渲染结果。

| 请求 | leehowpc 作业 ID | 命令 | 退出码 | 实测 | 阶段 / 请求端到端 |
| --- | --- | --- | ---: | --- | ---: |
| 004 | `20261128-165046-62526-integ-gpu-scatter-s2-63e778` | `cargo build --locked -p agf-client -p agf-cli --profile dev-opt` | 0 | Cargo 构建完成，2m 57s | 322.749 / 324.790 s |
| 005 | `20261128-165046-62527-integ-gpu-scatter-s2-63e778` | `cargo test --offline --locked -p agf-render --profile dev-opt --lib` | 0 | 72 通过 / 0 失败 / 0 忽略 / 0 筛除；测试 0.96 s | 646.615 / 648.631 s |
| 006 | `20261128-165046-62525-integ-gpu-scatter-s2-63e778` | `cargo test --offline --locked -p agf-client -p agf-assets --profile dev-opt gpu_scatter` | 0 | 4 通过 / 0 失败 / 2 忽略 / 368 筛除；其中两个库测试二进制分别耗时 0.02 s、2.22 s | 506.368 / 508.361 s |

005 的 `shader_validation::shader_hot_assembled_sources_are_byte_identical_to_cold_builds_and_validate`、`shader_hot::tests::hot_composed_sources_match_cold_embedded_and_validate_with_naga` 和 `gpu_scatter::tests::gpu_scatter_wgsl_validates_with_naga_and_stays_inside_default_limits` 均实际通过。006 的 4 项通过来自 agf-assets（1，含默认关闭断言）及 agf-client（3，含冷热等价和切换重建）；`gpu_scatter_s1_world_anchored_lod_and_hot_parity` 与 `gpu_scatter_s2_determinism_scale_and_slope_parity` 已编译但未执行。三份回执均无渲染产物，不能为该候选归档 JPEG 或像素对照；历史图不替代新证据。

### 复验凭据 SHA-256

原始回执与阶段日志在 desk 的 GPUSCATTER-S2 请求回收目录，LPC 记录按作业 ID 查找。

| 请求 | 回执 SHA-256 | 阶段日志 SHA-256 | LPC 记录 SHA-256 |
| --- | --- | --- | --- |
| 004 | `5dad9b8b9f4b0ccb8b9a9a8468126593c545226dda6c2ed09ddb2622be01e984` | `3f723aba9b23b928a62a61a8ddad253dad541479ed21674bf3fc49b793b2fdce` | `473d7239f96308d8e2b11e9acba9fdc52deffd9b1419ea401e9ca3086df51a0e` |
| 005 | `02fd76aa27d8ecb2a4bd06fcca5a27dbb31161dd8b049f2ad48dafa2042e998f` | `685a4541881305f8a8da93b431032fb7e4d829ccb98e7d66765ab74035e7e269` | `6d189c3825cd5fe40ee9f94ceb39412b0308375c7cc6e23a9922f84bf5b777be` |
| 006 | `060e6f8601d09922c380d654e5ed681b8feab2dc818daf6945951b8e1a75446d` | `ec96bc7b19f9fac01cab683ec2f5df95c6f48ecc2282416e159c05d2fdf16282` | `875f8ef642c5d82b4efa8af3a897ceff2b6ad769e0c023609009118f1aa971d1` |

## 同步 realism-2 81f81740 后复验

实测候选：`claude/integ-gpu-scatter-s2@cf4163b2a0a87fb32fb0bc64225872c9553df3a1`（tree `7e0e3c2e466494e16ad33f6d7cb258515d2d1ef8`，父提交 `ea7d991f`、`81f81740`）。请求、回执、阶段日志和 LPC 记录均对应同一干净快照。三个作业均在 leehowpc / Windows 11 以 `dev-opt` 完成，未申请 GPU；DX12 仅是平台默认后端标签。

| 请求 | leehowpc 作业 ID | 实际命令 | 退出码 | 实测 | 阶段 / 请求端到端 |
| --- | --- | --- | ---: | --- | ---: |
| 007 | `20261129-030918-57851-integ-gpu-scatter-s2-63e778` | `cargo build --locked -p agf-client -p agf-cli --profile dev-opt` | 0 | Cargo 构建完成，31.24 s | 1430.691 / 1432.808 s |
| 008 | `20261129-030918-57904-integ-gpu-scatter-s2-63e778` | `cargo test --offline --locked -p agf-render --profile dev-opt --lib` | 0 | 79 通过 / 0 失败 / 0 忽略 / 0 筛除；测试 1.07 s | 2100.338 / 2102.485 s |
| 009 | `20261129-030918-57794-integ-gpu-scatter-s2-63e778` | `cargo test --offline --locked -p agf-client -p agf-assets --profile dev-opt gpu_scatter` | 0 | 4 通过 / 0 失败 / 2 忽略 / 380 筛除；资产库、客户端库分别用时 0.01 s、2.58 s | 850.043 / 852.064 s |

008 中两项冷热着色器逐字节一致性并经 Naga 验证的测试均通过，独立的散布 WGSL Naga 校验也通过。009 的 4 项覆盖默认关闭、开关切换重建、缓存阶段键与冷热等价；`gpu_scatter_s1_world_anchored_lod_and_hot_parity` 和 `gpu_scatter_s2_determinism_scale_and_slope_parity` 已编译但未运行，不计为真实 GPU 通过。三份回执均无渲染输出，不归档旧图片充作本轮证据。

### 007–009 凭据 SHA-256

| 请求 | 回执 SHA-256 | 阶段日志 SHA-256 | LPC 记录 SHA-256 |
| --- | --- | --- | --- |
| 007 | `3ab99fa49ab3d9ffce0364f73f7ddf1d7e81410909fc9dd5dfc0444ddd08139d` | `6c80847edc2cee5c9c1ecb9896b81092c1b24a6880377cf933b7c90937ba8a39` | `8f79b69abe4a714c4a2c1d17eb59e2c18f70c5af6ffaffb7c76d96bad2d91aa9` |
| 008 | `298759757b92dc45c9b035351539620d2ab1afee46ce64c2598bf67c4664ddd9` | `94d5fc50836e20eb4a28bb2df4e325f74c820255a5edffcf36518ce720dfef55` | `efc9be8295dfb1b3d188dd0ca162893c2757f83ca2ee29b8f82550c942c3ec69` |
| 009 | `644353ff46b930e0209c31077f454d3708acc7a5f8f87bfe40c41f7d69d05b16` | `a768458941135591282eeb2a26a0efaed884244b146c4ea8962c844e64b8f0fe` | `935723973bed9f1a00f38f030e44e5e4926e952a26e42f828fd32d627ca3e75f` |

## 正式门禁与历史合入

S2 源码已随 `441fcc97` 合入 `claude/realism-2`，并由 `81f81740` 继承。desk 的历史落地记录（2026-11-28 23:04:47Z）记录 `441fcc97` 相对 `cf24cd2a` 的 workspace 19 个既有失败、0 新增，以及八机位 0 px；这些是历史集成结果，不是 007–009 在 `cf4163b2` 上重跑的门禁。

正式门禁由 desk/INTEG 核对：workspace 按 `ac13bff1` 逐名比较、默认关闭且清空 `AGF_PACK_DIR`/`AGF_PROJECT_ASSETS`/`AGF_DECAL_ATLAS` 的同机 DX12 release 八机位像素比较、Luau、CPU 安静时的独占 `ui_perf`（10 ms），以及新增的逐世界 digest（双方退出 0、世界集合相同才有效）。007–009 不替代这些门禁，也不验证 Vulkan。
