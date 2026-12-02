# ENG-ROCK 045–047：合并后的 PC 构建与定向回归

候选为 `claude/eng-rock@7fd3ad689048073a61abcbd760ec709e34003b0a`，第二父为 `81f81740bac9784c23b1e4bf2c422f61241c507c`。三份请求、回执和五份 LPC 记录均核对到同一候选；PC 同步树为 `f0386ec6f4651a3b3bc080d6743bed4cd2f87dea`，未提交文件数为 0。环境：leehowpc / 原生 Windows 11 / DX12 / RTX 5080（驱动 621.40）/ `dev-opt`。045–046 未持有 GPU 槽；047 三阶段均使用 GPU 槽运行原生测试二进制。

| 请求 | PC 作业 ID | 退出码 | 实跑结果 | 测试本体 / Cargo 构建 |
| --- | --- | ---: | --- | ---: |
| 045 | `20261129-031014-82856-eng-rock-c1cfa4` | 0 | 客户端与 CLI 构建完成 | 337 s |
| 046 | `20261129-031014-82855-eng-rock-c1cfa4` | 0 | 82 通过，0 失败，0 忽略，0 过滤 | 0.98 s |
| 047 / 1 | `20261129-055032-21407-eng-rock-c1cfa4` | 0 | `terrain_blend_height_and_slope_noise_modify_transition_band`：1 通过 | 32.36 s |
| 047 / 2 | `20261129-060942-61542-eng-rock-c1cfa4` | 0 | `coarse_far_ring_casts_outside_but_not_inside_near_field_hole`：1 通过 | 20.54 s |
| 047 / 3 | `20261129-062203-42481-eng-rock-c1cfa4` | 0 | `far_heightfield_shadows_darken_distant_mountain_valley`：1 通过 | 35.88 s |

```sh
cargo build --locked -p agf-client -p agf-cli --profile dev-opt
cargo test --offline --locked -p agf-render --profile dev-opt --features shader-hot --lib
cargo test --offline --locked -p agf-render --profile dev-opt --features shader-hot,gpu-tests --test terrain_chunks_gpu --test soft_shadows_gpu <过滤器>
```

046 包含冷热着色器逐字节一致性、Naga 校验、材质位布局、法线 alpha 高度打包及片元入口不读取高度纹理等具名测试。047 每一过滤器在对应二进制中实跑 1 项，无失败或忽略；另一二进制的零项匹配不是通过数。045、046 及 047 恢复轮的提交到回执分别为 4082.886、6448.023、2687.967 秒，其中含调度与构建等开销，不是渲染性能。

047 首轮前两项分别在作业 `20261129-031015-83144-eng-rock-c1cfa4` 和 `20261129-050301-7293-eng-rock-c1cfa4` 退出 0，分别实跑 1 项，53.68 s、19.40 s。第三项 `20261129-051047-281-eng-rock-c1cfa4` 在等待构建槽时被调度台切换调度器的排空操作中断，没有测试结论。调度台于 10:50:30 UTC 恢复原请求；上表的 047 三项均来自恢复后同一份完整回执，不混用首轮结果。

本批没有输出审查图；未执行八机位像素门禁或改变其基线。正式 INTEG 使用实测代码 SHA，而非此纯记录提交；引擎合并审查、既有像素诊断暂缓以及正式整合门禁均由调度台处理。完整工作区对照、正式八机位无私包严格零差、Luau、独占 UI 性能及 amax/Vulkan 不由本批证据证明。

## 证据 SHA-256

路径相对于支持目录的 `logs/`；不将原始日志复制进仓库。

| 证据 | SHA-256 |
| --- | --- |
| `desk/lanes/eng-rock/submit-requests/045.json` | `77b66eca28fdac8df41d7854e324e2201ba0bf207ddfc230954f44945aa1e513` |
| `desk/lanes/eng-rock/submit-results/045.json` | `5334543fb1d89d7de50a08534c14febb5c0ef79792845e3e11f6ed100b34eeee` |
| `desk/lanes/eng-rock/submit-results/045-lrqribdz/build.log` | `e25a35341804837a9003d1eb1f4da8da9619510a15300ba5a6aba9d45ffa43ad` |
| `lpc-out/20261129-031014-82856-eng-rock-c1cfa4/lpc-run.json` | `98f8afc860ebed0b4368f6a7325af3fd887f0936e8b14753d8f8a3dee62b1110` |
| `desk/lanes/eng-rock/submit-requests/046.json` | `15f530f38e8f2118ef0bc6711ce71692fb1d96480a195c82bdf224a26e7e05b7` |
| `desk/lanes/eng-rock/submit-results/046.json` | `0f26fe9a4886dd60b1b746ecbaf140a14b9a52ddb477687e957bd6f71e453c30` |
| `desk/lanes/eng-rock/submit-results/046-zms0wzrl/test-1.log` | `d36e5e4a08a25a28f6070ad903601fe6ce8ce50b46e28867441bf63f9fdd7c12` |
| `lpc-out/20261129-031014-82855-eng-rock-c1cfa4/lpc-run.json` | `62eeed543ea37d4a792a7984df775265085ce64970882a3a28e53d59bc6f82de` |
| `desk/lanes/eng-rock/submit-requests/047.json` | `89af6fc3133969d1cea11382dd0b495f754841ad0982179b13a2f38bf4b8bfb6` |
| `desk/lanes/eng-rock/submit-results/047.json` | `27b369ff4d59802686d67d0cb78af05638a6aacb14e943ef7a3254dd79ff2648` |
| `desk/lanes/eng-rock/submit-results/047-joqtd2qu/test-1.log` | `c9e319300d73ff0aa23b76d81f4a0add34e4b7cff71aa6d2a6d7ab7a5a2b16a1` |
| `lpc-out/20261129-055032-21407-eng-rock-c1cfa4/lpc-run.json` | `8a78cecaec6ad9b3723f26d7051636ecb6b0f89becfcfbe69f471acb8fd4d5ad` |
| `desk/lanes/eng-rock/submit-results/047-joqtd2qu/test-2.log` | `461818e8cf0b49543bb1601dbe8bde4742b3cad3ab9fa7dabb3854af05a0b7be` |
| `lpc-out/20261129-060942-61542-eng-rock-c1cfa4/lpc-run.json` | `72feb7407968407431d6cba0843af10e8797d60a4a090e850363d6624137ce00` |
| `desk/lanes/eng-rock/submit-results/047-joqtd2qu/test-3.log` | `193e042deb7582fcf8ecc3422d440713b9e8ebd676e8f507c3d697b4a1f1de47` |
| `lpc-out/20261129-062203-42481-eng-rock-c1cfa4/lpc-run.json` | `be5b95057b187fd6c6f6b91cfb2bdf2acd971ce725decf6e24a0f888b6415e69` |
| `desk/lanes/eng-rock/submit-results/047-_rj804n5/test-1.log` | `32dd00681383e16d0d326b8edfcff8d4e9a6c45bf3e623febc7e3eff92323b45` |
| `desk/lanes/eng-rock/submit-results/047-_rj804n5/test-2.log` | `c742bb934d21b28632e9a5e47ee2f814fafa4e928f5338ee72073309eee49c0e` |
| `desk/lanes/eng-rock/submit-results/047-_rj804n5/test-3.log` | `9dd06b3c9394d22a4222f9ce703b32b11f62d2440d8d45e56b1bbba2e322aa30` |
