# SMAA 同步 81f81740 后的定向验证（006–008）

被测合并提交：`1883af48b32692780a17b115a3d043ce341fb89f`（第二父提交 `81f81740bac9784c23b1e4bf2c422f61241c507c`）。三份 desk 请求、六个实际作业均在 leehowpc / Windows 11 使用 `dev-opt`，实际提交一致，均退出 0。

| 回件 | 构建 / 过滤器 | 实际结果 | PC 作业 ID |
| --- | --- | --- | --- |
| 006 | 构建 `agf-client`、`agf-cli` | 通过，Cargo 1m 57s | `20261129-030934-65314-integ-bevy-smaa-port-57e2aa` |
| 007.1 | `smaa` | client 1、render 3 通过 | `20261129-030935-65528-integ-bevy-smaa-port-57e2aa` |
| 007.2 | `all_units_compose_and_validate_with_naga` | render 1 通过 | `20261129-035547-33633-integ-bevy-smaa-port-57e2aa` |
| 007.3 | `hot_composed_sources_match_cold_embedded_and_validate_with_naga` | render 1 通过 | `20261129-035752-87535-integ-bevy-smaa-port-57e2aa` |
| 007.4 | `shader_hot_assembled_sources_are_byte_identical_to_cold_builds_and_validate` | render 1 通过 | `20261129-040246-17228-integ-bevy-smaa-port-57e2aa` |
| 008 | `smaa_resident_off_high_off_matches_cold` | DX12 GPU 实际读回，1 项通过，测试本体 96.89 s | `20261129-030934-65301-integ-bevy-smaa-port-57e2aa` |

006：`cargo build --locked -p agf-client -p agf-cli --profile dev-opt`。007：`cargo test --offline --locked -p agf-render -p agf-client --profile dev-opt --features agf-render/shader-hot,agf-client/shader-hot --lib --no-fail-fast <过滤器>`，7 项通过、0 失败、0 忽略；未命中的测试不计入。008：`cargo test --offline --locked -p agf-render --profile dev-opt --test ui_gpu smaa_resident_off_high_off_matches_cold -- --nocapture`。007 和 008 都先独立编译测试（`--no-run`）；008 随后执行原生测试二进制。

## DX12 实际读回

同一 161×113 合成斜边场景，各路径相对于自身全新默认 Off 基准的 RGBA 差异像素：

| 路径 | 初始 Off | High | 恢复 Off |
| --- | ---: | ---: | ---: |
| 直接绘制 | 0 | 218 | 0 |
| UI 视口 | 0 | 218 | 0 |

High 确实改变像素，两次 Off 均与冷启逐字节相同。008 只在内存读回；三个回件均无文件输出，未产生可供目检或制作对照图的截图。该结果不代替正式八机位零差、原生窗口或主观画质验收。

## 原始凭据

路径相对于 desk 车道目录 `lanes/BEVY-SMAA-INTEG/`；原始文件不入库。

| 回件 / 日志 | SHA-256 |
| --- | --- |
| `submit-results/006.json` | `9c5c156493b5348b59704b11982d8333193d40ceac9cf27a886628d88824f8c0` |
| `submit-results/007.json` | `763d2da1c29338eb06352073ab3dc498e58afe32083b711df30b2f9dc86f39e4` |
| `submit-results/008.json` | `f6d60838f6c7bb2106d5dc2b68da2133a63894c57c4efcf6e22db21c3318042b` |
| `submit-results/006-8bprfkdv/build.log` | `81cac08f1119441fe60e2c171622f3fb68a928f24af53772f692d8413a71f642` |
| `submit-results/007-4r9850f_/test-1.log` | `5a97277d85f9d0aaf6a7b1d963d30b31e6f5c09b0c5e80602dd8a1fe2db94ce1` |
| `submit-results/007-4r9850f_/test-2.log` | `b24eb16cad0228a11f046789dea32fce4fba7b526936db1f91f7adf0c3bb77b2` |
| `submit-results/007-4r9850f_/test-3.log` | `8103e4d5117227fcf390ec6a03683b7a59f0ca68936e12d561dc061323dd5bbd` |
| `submit-results/007-4r9850f_/test-4.log` | `5f0ff54d5aea43997976fb70d5b40ee5469ffee31fcbe795f820517ae55f3ff3` |
| `submit-results/008-teqa2xfn/test-1.log` | `65ff3321851cea0407f239a625dd4a554b481c489ee900e91bc7ff823b5e97a0` |

## 同步后交接

定向验证通过，正式 INTEG 门禁和合入仍未完成。desk 需对实际集成树执行 release / DX12 同机无包默认 Off 八机位 0 px、工作区失败名对照、严格 Luau、独占 UI 性能；Vulkan 待验证。合并提交的 `git show --cc -- crates/` 非空（`crates/agf-assets/src/world.rs`、`crates/agf-client/src/scene_gate.rs`），按 desk 规则，快进前须由协调员与 refactor 确认。
