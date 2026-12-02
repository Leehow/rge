# ENG-ROCK 042–044：材质位布局验证通过

已发布候选为 `claude/eng-rock@31eb086f48060712dcd7d4b4540252c42ab79605`。三份请求、回执和 LPC 记录一致；PC 同步树为 `1a6e39586de4b230816e8fafa26c206223f4cd41`，未提交文件数为 0；记录的 INTEG 基座为 `441fcc97011e0c4b0e4e555d497cfef2e3d93b59`。环境：leehowpc / 原生 Windows 11，记录后端为 DX12；本批未申请 GPU 槽，也没有做渲染读回。

| 请求 | PC 作业 ID | 退出码 | 实跑结果 | Cargo 构建／测试本体 | 提交到回执 |
| --- | --- | ---: | --- | ---: | ---: |
| 042 | `20261128-210033-86411-eng-rock-c1cfa4` | 0 | 构建完成 | 51.58 s | 177.399 s |
| 043 | `20261128-210033-86413-eng-rock-c1cfa4` | 0 | 75 通过，0 失败，0 忽略，0 过滤 | 1.52 s | 447.743 s |
| 044 | `20261128-210033-86412-eng-rock-c1cfa4` | 0 | 1 通过，0 失败，0 忽略，74 过滤 | 0.03 s | 321.587 s |

```sh
cargo build --locked -p agf-client -p agf-cli --profile dev-opt
cargo test --offline --locked -p agf-render --profile dev-opt --lib
cargo test --offline --locked -p agf-render --profile dev-opt --lib material_flags_w_match_wgsl
```

043 全量库测试包含 [Rust 与 WGSL 位布局一致性测试](../../../../crates/agf-render/src/abi.rs#L221)。044 用同一提交点名复验该测试，确实执行 1 项而非过滤后空跑。提交到回执的时间包含调度、同步和编译等开销，不是渲染性能数据。

三作业均无输出图像；本次无 JPEG、对照图或像素门禁结果，不复用旧图冒充新证据。未修改引擎、测试、场景或基线。

## 证据 SHA-256

路径相对于支持目录的 `logs/`。未将原始运行记录复制进仓库。

| 证据 | SHA-256 |
| --- | --- |
| `desk/lanes/eng-rock/submit-requests/042.json` | `4e005e54acb1fb36c9bef1d60dd09a1ca0650ed6a24ac1d8f065694500aa9dd0` |
| `desk/lanes/eng-rock/submit-results/042.json` | `d6db0ad4315a34639720af304fcffd63ee0c7d24e2cd874595907464287897d4` |
| `desk/lanes/eng-rock/submit-results/042-u3ade4v3/build.log` | `93a24e370f7d6b0ff877e0157e564ebc77ad96d86cdd24ee53ccac15c531690f` |
| `lpc-out/20261128-210033-86411-eng-rock-c1cfa4/lpc-run.json` | `bec18d9eb64bb90463a4463b98db29eca2349f2305af8ff169ce0948c35f21f0` |
| `desk/lanes/eng-rock/submit-requests/043.json` | `ac1cf7efa50602e416a22d0c3fe6a77a58d62bb7556f2ed2ed2f484946020a72` |
| `desk/lanes/eng-rock/submit-results/043.json` | `867a25c1bfeddd0be5c0040e0a289c0c4acf76d7590c122f301d58c364ea5c0b` |
| `desk/lanes/eng-rock/submit-results/043-1_cqb556/test-1.log` | `ea6cc2397595d98a6b0a57f476e054e1f37cb7916f5f5d3d6226e433b746449b` |
| `lpc-out/20261128-210033-86413-eng-rock-c1cfa4/lpc-run.json` | `81942640b91ca0bc46ed8a3ffc3989ad1d56edb2da8c138feddea6cc2c46937b` |
| `desk/lanes/eng-rock/submit-requests/044.json` | `ad3fa74cc3f2fac83ab8b7d34beaec305d0c3f58ae2327fe721e17534259c6a1` |
| `desk/lanes/eng-rock/submit-results/044.json` | `fdba879881eab6d59f717d1ea0d876378bb68f6339da0c6ddbbac9717416bd8f` |
| `desk/lanes/eng-rock/submit-results/044-pddghka5/test-1.log` | `62c6a4f302d2f5cc678aa4983154405695486e58319b71a3ee26d31501c9fe9e` |
| `lpc-out/20261128-210033-86412-eng-rock-c1cfa4/lpc-run.json` | `c20e57b386b6b9ad9479faaeac5df364a4d89b944c897c035ed91c707ca30984` |

## INTEG 交接

正式门禁应使用已验证的代码 SHA `31eb086f48060712dcd7d4b4540252c42ab79605`，不是后续纯文档提交。前次记录中 `e0dc5960` 的引擎合并差异仍需按 desk 规则由协调员与重构线程确认（`git show --cc e0dc5960 -- crates/` 在 `crates/agf-client/src/world_builder.rs` 测试模块有输出；本次未确认已有审批）。由 desk/INTEG 在实际集成栈顶审查并执行完整工作区测试对照、DX12 同机无私包八机位严格 0 px、Luau 检验和独占 UI 性能。此处不宣称门禁已启动或通过；amax/Vulkan 仍未验证。
