# ATMOS-3 C3 修订：leehowpc 验证

请求、desk 回执与主机记录均指向干净的修订树 `0d8110adcdc5f83e61388a2d908ca9e918dbe2af`。平台为 leehowpc / Windows 11；作业均用 `dev-opt`。原始命令、路径与 SHA-256 见 [validation.json](validation.json)。

| 请求 | 作业 ID | 实测 |
| --- | --- | --- |
| 011 | `20261129-030209-75237-integ-atmos-3-37fda3` | `agf-client`、`agf-cli` 构建成功，退出 0。 |
| 012 | `20261129-030209-75236-integ-atmos-3-37fda3` | `agf-render --lib` 73 通过、0 失败、0 忽略；云覆盖率优先级与冷热 WGSL 一致性/Naga 校验通过。 |
| 013 | `20261129-030209-75293-integ-atmos-3-37fda3` | `resident_sky_hdri_aba_matches_cold` 在 DX12 / RTX 5080（驱动 621.40）实跑，1 通过、0 失败、0 忽略、4 筛除，退出 0。 |

## 013 无损像素对照

`horizon` 固定机位、320×180、单采样、4 秒，使用测试生成的 HDRI。测试回执记录驻留 renderer 未让出 GPU（`yield_count=0`）。从原 PNG 独立解码 RGB，任一通道不同记为 1 px：

| 对照 | 变化像素 | 最大 RGB 单通道差 |
| --- | ---: | ---: |
| 冷建 A（HDRI 开） vs 冷建 B（HDRI 关） | 34,280 / 57,600 | 92 |
| 驻留 A1 vs 冷建 A | 0 | 0 |
| 驻留 B vs 冷建 B | 0 | 0 |
| 驻留 A2 vs 冷建 A | 0 | 0 |

另将 013 的五张 PNG 和原 C3 `df46f87f` 的 009 同夹具逐张比较，5/5 为 0 px。[前后同机位审图](horizon-before-after.jpg)上下两排均完整显示主体（天空与地平线），前景未遮挡；JPEG 不参与计数。013 五张复核图：

- [冷建 A](cold_a.jpg)：暖色 HDRI 天空与下方草地完整可见。
- [冷建 B](cold_b.jpg)：关闭 HDRI 后，蓝灰天空、薄云和远山清楚可见。
- [驻留 A1](resident_a1.jpg)：初始暖色天空和草地地平线没有遮挡。
- [驻留 B](resident_b.jpg)：热关后蓝灰云带和远山轮廓完整显示。
- [驻留 A2](resident_a2.jpg)：热恢复后回到暖色天空，完整地平线可见。

PC 原件位于 013 作业工作目录的 `runs/ATMOS-3-013-test-1/`，含五张 PNG 与 `parity.json`。

**门禁边界：** 009 与 013 是小型单采样同夹具对照，不是 C2 `4f065ca4` 对 C3 修订的 release、4× MSAA 无 HDRI 门禁。原七机位及 `valley-wide (1263,644)` 坐标待 desk 复测；本次未关闭回归、未改基线、未复冻、未合并。
