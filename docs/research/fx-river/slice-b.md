# FX-RIVER B：从 WBC S5B 接入河道阶段

移植源：`a1253bb3` 的河道逻辑。车道基座：`3d10942f`；固定河道关闭对照：`441fcc97`。此文区分 PC 预检与尚未执行的验收门禁。

| 边界 | 实现 |
| --- | --- |
| `agf-wb-river` | `desc.rs` 持有河道合同、默认值及尺寸校验；`channel.rs` 持有中线、分段索引、横断面、湿度、岸草、清林；`channel/water.rs` 输出局部索引的 CPU 河面；`channel/stones.rs` 计算确定性河石布点。沿用 WBC Clippy 禁用项，不读环境、文件、不持有 GPU 资源。 |
| `agf-wb-terrain` / `agf-assets` | 世界仍以可选 `terrain.river` 序列化；旧 `agf-assets::world` 路径导出类型。未刻蚀高度场的原有缓存键排除 river 输入。地形先叠 relief、融合 patch、缝合远地形，再刻蚀一次并构建水网格。 |
| `agf-client` | 组合一份共享 channel；patch 从未刻蚀的解析地面取样，近场用刻蚀后的高度场。客户端只做河面顶点编码、湿度掩码打包、清林及散布接线、河石资产实例化。散布层独立热重建也走同一河石适配器。 |
| `agf-render` | opt-in 流水、近场湿度和水线；冷热两路注册同一对河道入口。普通水面始终使用原始 32 字节顶点与旧着色器；河面拥有独立顶点和局部索引，按原顺序在普通水面之后绘制。OFF 摘要直接读原缓冲，ON 另加河面与湿度。 |
| 样例 / 摘要 | 两个新样例继承现有 Rivervale，只带河道参数和河面外观，不带旧车道另配的 patch、forest、scatter 或 append。摘要门禁显式区分新增 ON 确定性与跨提交 OFF 等价；其余缺文件仍失败。 |

没有移植 A 的植被覆盖、探针或 mips，也没有移植 D1 atlas 发现逻辑。基座的零参数 `default_atlas_path()` 保持原样。新增工作区包只使用已有依赖，不升级第三方依赖。路径依赖与共享锁文件沿用 [Cargo workspace](https://doc.rust-lang.org/cargo/reference/workspaces.html)，纯阶段复用项目 WBC 的约束；[Clippy 禁用项](https://doc.rust-lang.org/stable/clippy/lint_configuration.html) 和 [Bazel 的可复现输入原则](https://bazel.build/versions/7.2.0/reference/glossary?authuser=0000#hermeticity) 分别印证工具和边界，未引入其他构建系统。

## 证据与后续

- leehowpc 预检（原始提交 `d7645e6a`）：001 的 `agf-cli` `dev-opt` 构建通过；003 的资产、客户端和渲染库过滤测试共 16 项通过，包括 OFF 摘要布局、冷热 WGSL 同源和 Naga 校验。004 的驻留 A→B→A 及移除/恢复对比冷构建通过，但字段分级测试在断言前因完整文档含 `bank_vegetation: null` 被 Schema 拒绝（共 1 通过、1 失败）。夹具已改为从完整文档删键，未改变热编辑 merge-patch 的 `null` 删除语义；006 由 runner 在推送修复后复跑整个集成测试目标。
- 002 的两阶段 crate 测试在 `dev-opt` 下通过：河道 9 项、地形 6 项，0 失败；地形性能用例忽略 1 项。
- 005 的严格 Clippy 退出 101：河面绕序测试的固定三元分组触发 `chunks_exact_to_as_chunks`。该作业快照含两项未提交改动，不能作为干净提交的 D6 回执。改用 `as_chunks::<3>()`，保留绕序阈值并断言索引无余项。007 复验严格 Clippy，008 复跑绕序测试。

### 首批 PC 回执（leehowpc / Windows）

001–004 实跑干净提交 `d7645e6a166fbcebda11bd7ed8536ba59eb947d7`；005 的提交字段相同，但实际快照为 `df32ccb0dc61794186d11496b2b193dd420b8a73`（2 个脏文件）。SHA-256 为对应原始作业日志的哈希。此批均未使用 GPU，没有渲染产物。

| 请求 | 作业 ID | 退出码及结果 | 日志 SHA-256 |
| --- | --- | --- | --- |
| 001 | `20261128-231317-35160-fx-river-b-986fbb` | 0；CLI `dev-opt` 构建，Cargo 5m54s | `6f9da91333968342c2baf2a5835943ba5a3fc59cfab49c14516f353ed44c9ac8` |
| 002 | `20261128-231317-35267-fx-river-b-986fbb` | 0；15 通过，0 失败，1 忽略 | `06f659437f4c2e8085adb0bf237f3d37226ba48123528342ce5a065e8005ba94` |
| 003 | `20261128-231317-35162-fx-river-b-986fbb` | 0；16 通过，0 失败，0 忽略，392 筛除 | `b717935e5bacdb1980aa50bcd41bc995a7993548efda182506749e43f300ffc3` |
| 004 | `20261128-231317-35159-fx-river-b-986fbb` | 101；1 通过，1 失败（完整世界夹具的 Schema 解析），0 忽略 | `68649914617ddfcfcdf190917b0eb1b94a97ce2a3d80e4c23ebe9d5f9ff4554b` |
| 005 | `20261128-231317-35326-fx-river-b-986fbb` | 101；严格 Clippy 报 1 个错误，未运行测试 | `653c95af99315e3ceeeb3be2e8bc4da9a2dc0ac5c693c758c007c0fa11a0b629` |

### 复验 006（leehowpc / Windows）

- 作业 `20261129-013819-67619-fx-river-b-986fbb` 先用 `cargo test --no-run --offline --locked -p agf-client --profile dev-opt --test river_world` 编译，再去掉 `--no-run` 运行完整目标。退出 0；字段分级、驻留 A→B→A 与移除/恢复均通过，共 2 通过、0 失败、0 忽略、0 筛除；用例执行 5.32 秒。日志 SHA-256：`e4fa25cb80bbc5a4a383b7a72e75f4f374ed9b9f871aa88a99c8c8aad2f304f5`。
- 桌面回执状态为 `ok`，提交字段为 `a9b10211ec5fde7baebc80b6e0cd27af75da4354`；原始日志记录实际树 `5b65c3bb9d9fd0733e2faf1b17d4d4a8136ca44a`。Git 树对照确认两处未提交改动：`crates/agf-render/src/outdoor.wgsl` 和 `crates/agf-render/src/terrain_chunks.wgsl`；测试夹具与 `a9b10211` 相同。该快照的测试通过，不能作为干净 `a9b10211` 或 `560e8dbd` 的复验回执。作业未使用 GPU，也没有图像产物。
- 009–011（请求为 `560e8dbd`）均已派发；回收 007–008 时仍未见最终回执。

### 复验 007–008（leehowpc / Windows，回执提交不匹配）

两项都请求 `a9b10211ec5fde7baebc80b6e0cd27af75da4354`。原始运行记录与日志的作业 ID 和退出码相符，但各自记录了不同的干净提交；desk 将两项都标为 `failed`（`LPC record does not match the requested job and commit`）。以下仅记录实际提交上的执行结果，不作为指定提交的正式回执。

| 请求 | 作业 ID | 实际提交 / Git 树 | 实跑结果 | 日志 SHA-256 |
| --- | --- | --- | --- | --- |
| 007 | `20261129-013819-67693-fx-river-b-986fbb` | `7335429b` / `d9b9c5c62e38c966a8bbf934f90716986b27e039` | `cargo clippy --offline --locked -p agf-wb-river -p agf-wb-terrain --all-targets -- -D warnings`，退出 0，Cargo 10.55 秒；未运行测试 | `baba7b4e922f2d420442e98f1d3802b061445a49f34fadfa544de4a36d2dffb1` |
| 008 | `20261129-013819-67734-fx-river-b-986fbb` | `b17526f8` / `caaf07f8296659e5f269aea8b083d929088f2312` | `cargo test --offline --locked -p agf-wb-river --profile dev-opt --lib river_ribbon_tracks_ground_flow_winding_and_local_rapids`，先以 `--no-run` 编译，再运行；退出 0，1 通过、0 失败、0 忽略、8 筛除 | `66bed42bbaffef3069a55d86cd42af25a8ddd87c01c1460539af93e9917ec591` |

Git 对照确认，两个实际提交和请求提交在 `agf-wb-river`、`agf-wb-terrain`、`agf-geom`、根 Cargo 清单和锁文件及 `.cargo` 上无差异；请求提交与实际运行的整树不同。两项均为 CPU 作业，无 GPU 执行或渲染产物。

### 复验 009（leehowpc / Windows，回执提交不匹配）

- 作业 `20261129-014046-34922-fx-river-b-986fbb` 实际执行 `cargo build --locked -p agf-cli --profile dev-opt`，退出 0，Cargo 用时 2 分 27 秒。日志 SHA-256：`8bc7d240e754b7d14ebcf1b59a8e1ecaa4ee8f5642c38a2a3e0b03e577dc92d3`。未执行测试或 GPU 渲染。
- 请求提交为 `560e8dbd3ab4c93ada52c25786893ca3e1ce2bc7`（Git 树 `e23a633ea9a6a2636bd314439af42e86d8335507`）；原始运行记录是干净的 `b17526f85df48632c19d1800f9b5719a79e4ab74`（Git 树 `caaf07f8296659e5f269aea8b083d929088f2312`）。Git 对照只差 `docs/progress.md`、`docs/research/fx-river/slice-b.md`。构建是实际快照上的有效观察，但 desk 因提交不符判为 `failed`；不计作指定提交的正式构建门禁。

### 复验 010（leehowpc / Windows，回执提交不匹配）

- 作业 `20261129-014046-34952-fx-river-b-986fbb` 实际执行 `cargo test --offline --locked -p agf-assets -p agf-client -p agf-render --profile dev-opt --lib river`，退出 0。三个库分别通过 7、7、3 项，共 17 通过、0 失败、0 忽略、391 筛除。覆盖河道可选性、缓存、局部索引和流向编码、散布统计不影响摘要、OFF 单缓冲摘要及河道 WGSL 冷热同源校验。原始运行记录为构建 64 秒、运行 79 秒；本次没有 GPU 执行或图像产物。
- 请求提交为 `560e8dbd3ab4c93ada52c25786893ca3e1ce2bc7`（Git 树 `e23a633ea9a6a2636bd314439af42e86d8335507`）；实跑干净提交为 `472794057babd84ed2fa65a739062aebdaaf1aba`（Git 树 `02004f32acaa788be2840217cae6df07c1e7b76a`）。Git 对照只差本页与 `docs/progress.md`；desk 正式回执仍为 `failed`，不算指定提交通过。日志 SHA-256：`75126823ffbfc44aa430edbb8b2c6e04198dab7e8c556d5cb20c65fad0a96392`；原始运行记录 SHA-256：`98033163a8296ddf5f6d0a4f81f89009208aa2c4ea2ba932fafc0b773a03fd67`。

### 集成验收（未运行）

- 正式摘要运行用同一台 leehowpc、同 `dev-opt`、同资产输入的独立可执行文件，固定基线 `441fcc97`。运行 `tools/world_digest_gate.py --river-slice-b BASE_ROOT BASE_EXE CANDIDATE_ROOT CANDIDATE_EXE`。两份新 ON 世界各运行两个独立进程，同时验证非空河面和湿度；有河石样例还要求已安装网格产生非零实例。无石样例明确要求零河石。OFF 控制在继承声明源删去河道，两侧读取同一个文件；各比较行检查所有分段及 `all`。这是待运行的命令，不是结果。
- refactor 审查、WBC S5B 合入 `claude/realism-2` 并由 desk 同步本车道后，以实际合并 SHA 做 OFF 同主机、同资产 DX12/release 8 机位 + 4 构图首轮 0 px 门禁及河道热冷图形检查。未运行，不交替代图片。
- `bundle.stats.scatter.river_stones` 是报告计数；摘要仍覆盖真实散布实例，不读取该计数。驻留测试用同一场景修改计数并核对生产状态接口的摘要。
