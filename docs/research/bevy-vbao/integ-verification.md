# VBAO 独立移植：leehowpc 验证记录

本记录区分初版 `0d383d2fb26594101cd6a94903d13d2bac3a44e8`（tree `7445634e3b8bdb88065d3659ec69c3ce11aabbe6`）和延迟创建版 `e35e6cc0205a267e03936d54ed66c93472ecfd7f`（tree `d77e2f3b1bc63103d2e543d0dc0aae4bc6844038`）。两版都基于 `441fcc97011e0c4b0e4e555d497cfef2e3d93b59`。环境为 leehowpc / Windows 11 / dev-opt；GPU 作业使用 DX12，006 的 GPU 锁记录 NVIDIA GeForce RTX 5080。下列外部证据路径相对桌面车道 `BEVY-VBAO-INTEG`，原始日志未纳入仓库。

## 合并基座 `81f81740` 后：007–011

五份回执均为 `status=ok`，顶层与七个阶段的退出码均为 0。原始运行记录确认阶段实际使用车道提交 `77289a8ada69914792993adc3febbd6e5b7d54e6`、tree `2be0d4c104d28e986c6eac5bb332cf25c0914f69`、干净快照。构建和测试均在 leehowpc / Windows 11 / dev-opt；GPU 阶段为 DX12 / RTX 5080。回执中的 `jobs[].record` 指向各作业的原始运行记录。

| 请求 / 阶段 | 作业 ID | 实测结果（通过 / 失败 / 忽略 / 过滤） | 车道日志 |
| --- | --- | --- | --- |
| 007 | `20261129-031045-95845-integ-bevy-vbao-port-8bc4e2` | `agf-client`、`agf-cli` 构建成功 | `submit-results/007-j3vv88wy/build.log:244` |
| 008 / 1 | `20261129-031045-95848-integ-bevy-vbao-port-8bc4e2` | `vbao_`：3 / 0 / 0 / 79 | `submit-results/008-f5op2xxt/test-1.log:62` |
| 008 / 2 | `20261129-040842-73378-integ-bevy-vbao-port-8bc4e2` | `realism_bits`：2 / 0 / 0 / 80 | `submit-results/008-f5op2xxt/test-2.log:51` |
| 008 / 3 | `20261129-041336-3152-integ-bevy-vbao-port-8bc4e2` | `all_units_compose_and_validate_with_naga`：1 / 0 / 0 / 81 | `submit-results/008-f5op2xxt/test-3.log:82` |
| 009 | `20261129-031045-95847-integ-bevy-vbao-port-8bc4e2` | `atmosphere_realism_overrides_apply_and_default_off`：1 / 0 / 0 / 151 | `submit-results/009-otma_ky6/test-1.log:43` |
| 010 | `20261129-031045-95846-integ-bevy-vbao-port-8bc4e2` | `impostor_gpu`：4 / 0 / 1 / 0；`realism_gpu`：6 / 0 / 0 / 0 | `submit-results/010-npd27y27/test-1.log:420`、`:432` |
| 011 | `20261129-031045-95844-integ-bevy-vbao-port-8bc4e2` | `coarse_far_ring_casts_outside_but_not_inside_near_field_hole`：1 / 0 / 0 / 2 | `submit-results/011-ufrlehfg/test-1.log:508` |

007 的命令是 `cargo build --locked -p agf-client -p agf-cli --profile dev-opt`。008 的三个过滤词分别执行 `cargo test --offline --locked -p agf-render --profile dev-opt --lib <filter>`；009 在 `agf-client` 上用同一形式执行表中唯一过滤词。010、011 使用 `cargo test --offline --locked -p agf-render --profile dev-opt --features gpu-tests,shader-hot`，分别追加 `--test realism_gpu --test impostor_gpu -- --nocapture` 和 `--test terrain_chunks_gpu coarse_far_ring_casts_outside_but_not_inside_near_field_hole -- --nocapture`。桌面日志保留各测试的编译与执行阶段。

010 固定 4× MSAA、关闭覆盖 mip，分别绘制模型和树替身。下表单位是相对空场读回的**有覆盖块数**，不是变化像素或画质评分（日志第 396–416 行）。

| 稳定植被 | VBAO | 模型 | 树替身 |
| --- | --- | ---: | ---: |
| OFF | OFF | 1564 | 1637 |
| OFF | ON | 1564 | 1637 |
| ON | OFF | 1624 | 1676 |
| ON | ON | 1624 | 1677 |

GTAO 保持开启时，VBAO + 多重反弹令 ON 帧确实变化；往返的两张 OFF 帧均逐字节匹配独立的冷启动 OFF renderer。树替身风特化测试 `forest_impostor_wind_specialization_matches_cold_start` 是本次未执行的一个 ignored 用例。011 的裁剪版在近场洞内与无远景投影者相差 **0 px**；边界投影保留（中心 RGB 和为阴影 180、受光 361）。禁用裁剪的热更反例产生 16,384 个更暗像素；恢复着色器后冷热帧相同（日志第 503–505 行及测试断言）。这里的 0 px 只属于该测试夹具。

这些结果只覆盖构建、定向单元测试和 GPU 内存读回，无落盘图像，不提供审阅 JPEG 或前后对照图。合并冲突仍为 **PENDING-REVIEW**（见[审查记录](merge-review/81f81740.md)）；待协调员与重构负责人审查，由 INTEG 执行正式同机 DX12 / release / pack-free 默认关闭八机位零差门禁及其余门禁。未改正式基线，Vulkan 未执行。

### 007–011 证据 SHA-256

| 材料 | SHA-256 |
| --- | --- |
| `submit-results/007.json` | `716cd29405641b31d124ed1e93d5a785b5c5b34688eef2898ede450e095abd27` |
| `submit-results/007-j3vv88wy/build.log` | `bbd72cfceaccd06b8e573fcb43b012cae8b0ca04198c4c2bd9ae7b0c6116b286` |
| `submit-results/008.json` | `69b2b96c5ada4b31f681d52f6f32821eff0cd42a51590b5338e00a84e7562c3a` |
| `submit-results/008-f5op2xxt/test-1.log` | `4c45f34be47a1402b5f5429c82ce0c3fc4b7a78e207b1529dfeb0b3f1c3eb098` |
| `submit-results/008-f5op2xxt/test-2.log` | `847bf1cf15fde6a0ab1366ee910df52f365e46ca032be545afa5bc7967e3143b` |
| `submit-results/008-f5op2xxt/test-3.log` | `dbfc45b692d6d54cb4c835d90751ad814626e1c9c44b15346130a8dca7c5bb4a` |
| `submit-results/009.json` | `eea1b9bfbc0234dc18d0dc3afd097bebe537b43224a51a44520ced80b5141605` |
| `submit-results/009-otma_ky6/test-1.log` | `ab26b22298921dfdbdd7b1b14bf4711e85629e6f7b1b2b3fde60298f31966f9c` |
| `submit-results/010.json` | `70812010d4b5c849698b921cd79c928d9a776bc6e91501d92f192facd4a3bbab` |
| `submit-results/010-npd27y27/test-1.log` | `75faccb3b185d72cfa633146dd64044a56c9754f04924e91e101d1ea672af4bc` |
| `submit-results/011.json` | `f5beb013fd05b05dfd02f9a4094ee8b134317a8b9b08a226d8fe189f33b7d779` |
| `submit-results/011-ufrlehfg/test-1.log` | `403a5961c2ec4e439a445ddbb514203c615a7d678b2586449963e3b2db46faf2` |

## 延迟创建版：004–006

| 请求 | 作业 ID | 结果 | 证据 |
| --- | --- | --- | --- |
| 004 | `20261128-231351-50510-integ-bevy-vbao-port-8bc4e2` | 退出 0，`agf-client`、`agf-cli` 构建成功 | `submit-results/004-ljmvtkyi/build.log:140` |
| 005 | `20261128-231351-50509-integ-bevy-vbao-port-8bc4e2` | 退出 0，3 通过 / 0 失败 / 0 忽略 / 72 过滤 | `submit-results/005-18flf_f_/test-1.log:58` |
| 006 | `20261128-231351-50770-integ-bevy-vbao-port-8bc4e2` | 退出 0，6 通过 / 0 失败 / 0 忽略 / 0 过滤 | `submit-results/006-csaqmwxg/test-1.log:384` |

004 运行 `cargo build --locked -p agf-client -p agf-cli --profile dev-opt`；005 运行 `cargo test --offline --locked -p agf-render --profile dev-opt --lib vbao_`；006 先用 `cargo test --no-run --offline --locked -p agf-render --profile dev-opt --features gpu-tests,shader-hot --test realism_gpu` 编译，再对原生测试程序传入 `--nocapture` 执行。各结果 JSON 均为 `status=ok`，实际阶段提交均为上述完整 `e35e6cc0`。

005 检查默认 OFF 装配字节不变、环境光函数唯一性、ON 冷热装配及 Naga 校验。006 中，GTAO 保持启用，VBAO+多重反弹令 ON framebuffer 确实改变，切换前后的 OFF 帧均逐字节匹配独立的 cold OFF renderer；另外五个 GPU 测试覆盖 GTAO、接触阴影、天空 IBL、多重反弹和 VBAO 薄遮挡/缝隙。006 的 harness 内运行 72.15 秒，不是渲染性能基准。测试为内存读回，004–006 无图像产物，不能据此宣称八机位零差或交付场景比较图。

## 初版：001–003

- 001：`20261128-224654-96712-integ-bevy-vbao-port-8bc4e2`，同一 dev-opt 构建退出 0（`submit-results/001-2r775am9/build.log`）。
- 002：`agf-render` 与 `agf-client --lib` 的过滤测试。渲染库 `vbao_` 2 通过（`20261128-224654-96640-integ-bevy-vbao-port-8bc4e2`），`shader_hot_assembled_sources` 1 通过（`20261128-225731-49930-integ-bevy-vbao-port-8bc4e2`）；客户端均未匹配。随后 `realism_bits` 因工作树有改动在起作业前被拒，`atmosphere_realism` 未到达。002 顶层 `failed`，不是整单通过（`submit-results/002.json`、`submit-results/002-zysy9r0f/`）。
- 003：`20261128-224654-96695-integ-bevy-vbao-port-8bc4e2`，dev-opt/DX12 `realism_gpu` 5 通过 / 0 失败 / 0 忽略 / 0 过滤（`submit-results/003-ivd52wyv/test-1.log`）。不以初版证据替代后继提交验证。

## SHA-256

| 材料 | SHA-256 |
| --- | --- |
| `submit-results/001.json` | `08628d68be379328cdf20eef6042ac2bca0771c6d471c4112dca4ff95c4bcc77` |
| `submit-results/002.json` | `20f5751d8ea0564b6ca729016a4c23544bd9c4d8825086a281e318839cc527d4` |
| `submit-results/003.json` | `a8269dab9a5f9dbf47e765687608fcaf5f3819836bec785f6edb137c8658989b` |
| `submit-results/004.json` | `e83315b586e81cb50170eb780117b407b69315b1aea033ebd7976e09c5387e04` |
| `submit-results/005.json` | `bb364db4cc83ebacb13876147c1170c0f6c108fde672ac48b2c7c5620fab1ff3` |
| `submit-results/006.json` | `bf042f6e3e0c0a82803f6ac4a30d1de9e3e14717ac90896f61c4a747129707f9` |
| `submit-results/004-ljmvtkyi/build.log` | `8bc2afbb68af2f8f87059194d0eb8ab3892e3f44a2ca4ab2d60612dcb96d20ad` |
| `submit-results/005-18flf_f_/test-1.log` | `a3631e73146debdfd36f3403c32012c825e8984551e3d7e844b128a9e7fefec1` |
| `submit-results/006-csaqmwxg/test-1.log` | `70884bfc9b8d8aa58a9c615e8afbc91ca34fce2646ecaeb193533bf09564b0ae` |
| `0d383d2f:docs/research/bevy-vbao/integ-port.diff` | `24ce0b1eaba4958153e0549dede9407c0ab311ebd2b7d804ce5ba2801c3817f9` |
| [当前生产审查差分](integ-port.diff) | `004ce3b326d737fea8e9ef63b384aadd224b22b156306da24764ebd2d00a20dc` |

## 004–006 收集时的历史交接

初次收集时 `git ls-remote` 确认远端 `claude/realism-2` 仍为 `441fcc97`，不含 FOLIAGE-STABLE 移植。桌面先完成 FOLIAGE-STABLE 集成，再将含该功能的主线合入本车道。合并后的候选需通过构建、补齐 `realism_bits` 和 `atmosphere_realism`，验证模型与树替身的 `stable_foliage × vbao` 四组合，然后执行同机 DX12 / release / pack-free 默认 OFF 八机位比较（各 0 changed pixels）；届时归档审阅图、比较图及哈希。未改基线，未验证 Vulkan。
