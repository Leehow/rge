# Showcase D1 · leehowpc 构建与定向测试

**候选 `c877675b551a59f0bd1a8eb685bfaec432693251` 构建通过，八组定向测试共 48 个不同用例通过，0 失败、0 忽略。** 回执、LPC 来源记录和日志一致：快照为干净的 `claude/showcase-d1`，主机为 leehowpc / Windows 11，配置为 `dev-opt`。按日志中完整用例名去重，八组没有重叠。DX12 只是该主机记录的默认后端，本批没有运行 GPU 验证。

- **001**：实际命令 `cargo build --locked -p agf-client -p agf-cli --profile dev-opt`（不带 `--offline`）。退出 0，Cargo 报 6 分 39 秒；desk 总耗时 7,847.153 秒，含排队。
- **002**：desk 拒绝 `invalid filters`（过滤项中的 `::` 不在允许字符集内）；未启动 PC 作业，无退出码、测试数。
- **003**：002 的替代请求；各阶段实际命令为 `cargo test --offline --locked -p agf-assets --profile dev-opt --lib <filter>`。请求在 2026-11-29 09:09:20 UTC 返回 `ok`，desk 总耗时 10,001.410 秒，含排队。上一工单的 `TIMEOUT` 是取回执的等待超时，不是 003 的最终执行状态；本轮没有重提。

| 请求／阶段 | 过滤项 | leehowpc 作业 ID | 退出码 | 通过／失败／忽略 | 未匹配过滤项 |
| --- | --- | --- | ---: | ---: | ---: |
| 001／build | — | `20261128-231139-95087-showcase-d1-eeb5ba` | 0 | — | — |
| 003／test-1 | `asset_pack` | `20261129-012241-52571-showcase-d1-eeb5ba` | 0 | 3／0／0 | 205 |
| 003／test-2 | `project_assets` | `20261129-014325-4828-showcase-d1-eeb5ba` | 0 | 6／0／0 | 202 |
| 003／test-3 | `surface` | `20261129-015901-94875-showcase-d1-eeb5ba` | 0 | 10／0／0 | 198 |
| 003／test-4 | `pbr_library` | `20261129-021527-13558-showcase-d1-eeb5ba` | 0 | 5／0／0 | 203 |
| 003／test-5 | `props` | `20261129-023733-62935-showcase-d1-eeb5ba` | 0 | 6／0／0 | 202 |
| 003／test-6 | `arch_lint` | `20261129-024950-70082-showcase-d1-eeb5ba` | 0 | 2／0／0 | 206 |
| 003／test-7 | `compound` | `20261129-025511-1562-showcase-d1-eeb5ba` | 0 | 9／0／0 | 199 |
| 003／test-8 | `forest` | `20261129-030421-29922-showcase-d1-eeb5ba` | 0 | 7／0／0 | 201 |

## 原始凭据与 SHA-256

请求及回执保存在 desk 的 `lanes/SHOWCASE-D1/` 下。构建日志为 `submit-results/001-he3gf82h/build.log`；八份测试日志为 `submit-results/003-5lwlql7o/test-1.log` 至 `test-8.log`。回执的 `jobs[].record` 指向各作业的原始 `lpc-run.json`，按上表作业 ID 对应。未复制原始日志入库。

| 编号 | `submit-requests/NNN.json` SHA-256 | `submit-results/NNN.json` SHA-256 |
| --- | --- | --- |
| 001 | `442a2f2474fd6d1672a0d881a6593ea388734d9e124ab341a3079d86a809d0e4` | `4e0143bfbf7e3d8a6f010fe724832928ede8519ba78b3af7755478130182768a` |
| 002 | `2afc66778873d0ea12fe9f40eb450da850ac64a30ebee8807bdbfc2f7c1bbddd` | `18c588e1670ac680cdfba52bc865061c185076fcac9c49756ae63a4d1604ddea` |
| 003 | `40a5ab272e6c0dfe7344626fd41dc9db9f6398573a13b81bf368e45fa7f1a01e` | `b3464da2abf01bdaa91c0cfed0b27078c7c75e864f1baba6f8abb422501dd178` |

| 请求／阶段 | 日志 SHA-256 | LPC 记录 SHA-256 |
| --- | --- | --- |
| 001／build | `bdcc9a53c97bb22f384efa673d862bdcf6fcceb38ca8a021c487d4df49710078` | `1f440bd64d76efa2de7a96827d04a4718c6726f811aa09854d41b75ecfa066cd` |
| 003／test-1 | `4975f3c06d2b7b00bac861330086e14ed8d39f8bb789cd6061f60c956c61c0ce` | `f72c0b944df33ae783efb1766f0c21c3b67b529bc3b7d1d33509cf8f7c7f5391` |
| 003／test-2 | `f787b8ddfaead8630202acbc7ec3ec269af4b23c07b3dd80c6531dbc46d2fd9f` | `0261c001dd5cb2e742a7816d7b636267f50689f0f1f59691039c5934028689b2` |
| 003／test-3 | `ac0c900417a1b9078ae316bea2dd90416738640f91707ea108d194dbb2828633` | `4af575d3f59524b596f9ab3e7889c797158306ed162a02dd530c7c819633cffa` |
| 003／test-4 | `4dd48bb24588863bc74415c88c67dc26d41cf77f4b2d3180fc6798d9aca8c993` | `fdbcbdff43ce7605fc3ff3b1c66b2db68c681b3463c1ca29d25f78860a644038` |
| 003／test-5 | `13818933da43de9f53b12693dd67372593ce72b46de8df48dfbac2f09525adff` | `c12a48ebc6b4de28652fea52df7488393737ec65b5847019e78de9cf0f51d3c1` |
| 003／test-6 | `c3d06d5dcb08a9ed499bf570f959bc60e7d55527a170cf711ebf21f3e35e25bd` | `902cf84ee40a935a44d078dfb58e9c9b75f72559ab079b7ed508b6214a584b91` |
| 003／test-7 | `0a4df08e94e9ceee3b702011c3f5b9a29a2a43d562b8a0c7a7191aee06bae0a5` | `a3758f6bcfd4beefe9ae4f743755ea57bf7bcbb998115c2aba5b4ac901a6a658` |
| 003／test-8 | `ba4d6f43ec341f9310226a49b2bef5b3ee94b83fee9aa133ea2014481e1d15de` | `8b6cfbdbd778cdc464ceb59af58e2ca09b129ede41c6adec741251a268d7e94e` |

## 未验证与交接

- `arch_lint` 的两例均针对旧 Rivervale 计划，不是新版生产 Showcase 建筑 lint；有条件测试报 `ok` 不单独证明私包已安装或加载。生产重建仍依赖 S02 Schema 和 D3 生成工具。没有启动场景渲染，无 JPEG、比较图、像素结论或基线修改。
- 取回执后用 `git ls-remote` 核对，`claude/realism-2` 在 `81f81740bac9784c23b1e4bf2c422f61241c507c`，不包含 D1 基座 `0ab1f31d`；在旧主线至该远端头的差量中，项目资产、PBR、贴花解析器与世界贴花调用文件无修改。请协调员和 refactor 先审查并集成资产锁，由 desk 再同步本车道，按实际合并 SHA 跑 PC 构建和相关门禁。本轮不为旧 SHA 补投作业，不合并 Showcase 源分支。
