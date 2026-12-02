# SHADOW-SOFT `ab419b06` · Rivervale 四机位逐像素差分掩膜（基线迁移准入证据）

对应重构裁决 **TICKETS 08:25Z（2026-11-27）**：远景环阴影内洞修复 `ab419b06` 获准以**基线迁移（baseline move）**合入，新基线由 INTEG 从合并后的候选 HEAD 采集（本分支不直接改写正式基线）。本目录提供 Rivervale 全部 4 个机位的零阈值精确二值差分掩膜与叠加对照图，证明像素变化严格局限于原远景环伪暗带（近坡与前景树冠），塔楼、天空、曝光因子与真实投射阴影保持不变。

- 原始无损源 PNG：`lanes/shadow-soft/submit-results/008-3q47cbk0/recovered-base/result`（基线 `b4eabd2a`，作业 `20261127-021533-3699-pixel-twin-shadow-soft-7ef93858881e`）与 `lanes/shadow-soft/submit-results/008-3q47cbk0/recovered-candidate`（候选 `ab419b06`，作业 `20261127-022455-36062-pixel-twin-shadow-soft-7ef93858881e`）；两阶段均为 amax / Linux / Vulkan / GPU1（RTX 3090）、无私包、640×480、1 sample。
- 掩膜定义：
  - **精确二值掩膜 PNG**（`008-<camera>-diff-mask.png`，640×480 8-bit 灰度无损）：任意 RGBA 通道非零（`|cand - base| > 0`，零阈值、不过滤 1 级差异）记为纯白 `255`，完全相同记为纯黑 `0`。
  - **三联叠加证明图 JPEG**（`008-<camera>-mask-sheet.jpg`，Q88、长边 `1968 px ≤ 2000`）：左列修复前 `b4eabd2a`，中列零阈值二值掩膜，右列将掩膜以洋红填充（`#FF2A85`）+ 1 px 明黄外轮廓（`#FFE040`）叠加在压暗灰度候选图 `ab419b06` 上，直观核对掩膜与城塔、天空、近坡、树冠和真实阴影的几何边界。

## 四机位总览

- [Rivervale 四机位差分掩膜总览图](008-rivervale-4cam-masks-overview.jpg)（`1488×1684`，Q88）：四行依次为 `concept_castle`、`road_approach`、`aerial_three_quarter`、`dragon_orbit`，每行三列为修复前 / 二值掩膜 / 候选叠加；四镜天空、主堡塔楼与真实投影均无洋红覆盖，底边均无地形截面。

## 逐机位差分掩膜与目检

| 机位 | 改变 RGBA / 总像素（占比） | 最大通道差 | 曝光因子（前 → 后） | 精确 Prepass 重叠（Sky / Subject） | 精确掩膜 / 三联证明图 | 目检结论（主体、遮挡、地形截面与掩膜范围） |
| --- | ---: | ---: | ---: | ---: | --- | --- |
| `concept_castle` | 7,283 / 307,200 (2.37%) | 86 | `0.377393` → `0.377393` (Δ0) | `0 / 9,102` · `0 / 2,636` | [PNG](008-concept_castle-diff-mask.png) · [三联图](008-concept_castle-mask-sheet.jpg) | 主堡正面完整入画，右侧树冠仅略遮墙脚，底边无地形截面；掩膜仅落在右下近坡原伪暗带与坡脚零星边缘，主堡、塔楼、天空与远山全黑不变。 |
| `road_approach` | 81,463 / 307,200 (26.52%) | 117 | `0.377393` → `0.377393` (Δ0) | `0 / 8,387` · `0 / 1,933` | [PNG](008-road_approach-diff-mask.png) · [三联图](008-road_approach-mask-sheet.jpg) | 主塔与城墙可见，前景树冠遮挡下部城墙，底边为连续坡面无地形截面；掩膜严格贴合右侧近坡与前景树冠，坡面多处真实树影在掩膜中形成清晰黑洞（不变），塔楼、天空与上缘未受伪影树冠全黑不变。 |
| `aerial_three_quarter` | 0 / 307,200 (0.00%) | 0 | `0.415551` → `0.415551` (Δ0) | `0 / 0` · `0 / 1,068` | [PNG](008-aerial_three_quarter-diff-mask.png) · [三联图](008-aerial_three_quarter-mask-sheet.jpg) | 近端主堡与河谷清晰无前景遮挡，远山堡碰顶，底边无地形截面；二值掩膜全黑、叠加图无任何洋红像素，前后逐像素 RGBA 完全一致。 |
| `dragon_orbit` | 2,092 / 307,200 (0.68%) | 27 | `0.377393` → `0.377393` (Δ0) | `0 / 0` · `0 / 2,359` | [PNG](008-dragon_orbit-diff-mask.png) · [三联图](008-dragon_orbit-mask-sheet.jpg) | 林海、河道与主堡上部清晰、堡基底部裁切，无前景遮挡主体、无龙、无底边地形截面；掩膜仅出现在底边右下两道近坡伪暗带弧缘，城塔、风车、森林与远景全黑不变。 |

## 关键不变项定量证明

1. **天空与城塔不变**：依据候选 `*-composition.png`（由引擎 GPU 深度 prepass 在精确采样网格 `(x*4+2, y*4+2)` 生成），四个机位 `Sky` 像素改变均为 **0**，`Subject`（主堡与塔楼）精确采样点改变均为 **0**。即便放大为 4×4 像素块，`concept_castle` / `aerial_three_quarter` / `dragon_orbit` 的 `Subject` 重叠仍为 **0**；`road_approach` 仅在前景叶片遮挡低墙轮廓的 4×4 跨界块内出现 192 个叶片边缘像素（186/192 呈绿色主导，其余 6 像素为叶缘暗枝），远离叶片轮廓的主堡内部 `Subject` 块为 **0 / 24,288 px**。
2. **曝光不变**：四机位 `gate.json` 的 `auto_exposure.factor` 前后逐位一致（`delta = 0.0`：`concept_castle`、`road_approach`、`dragon_orbit` 均为 `0.3773934245109558`，`aerial_three_quarter` 为 `0.41555076837539673`）；`alpha` 通道变化均为 **0**。
3. **真实投射阴影不变**：在变化面积最大的 `road_approach` 右侧近坡内，二值掩膜清晰保留多个 0 差黑洞，对应前景树体投在坡面的真实阴影——其中下坡封闭 0 差阴影空洞面积 **1,556 px**（包围盒 `[410, 383, 489, 435)`，核心 `(464, 389)` 居中 5×5 区域 **0 px** 变化、前后均为 RGB `(46, 30, 10)`），下坡右缘真实阴影区 `[580, 390, 640, 445)` 保留 **1,238 px** 零变化，中坡与上缘真实阴影斑同样在二值掩膜中呈现独立黑色缺口。

## 统计摘要与校验哈希

- 结构化摘要：[mask-summary.json](mask-summary.json)（含全部 4 机位源 PNG SHA-256、逐像素统计、精确 prepass 类别重叠、曝光核对与二值掩膜 PNG 往返白像素校验）。
- 产物哈希清单：[masks-sha256.tsv](masks-sha256.tsv)（4 张精确二值掩膜 PNG + 4 张三联证明 JPEG + 1 张四机位总览 JPEG）。
- 上层候选报告：[shadow-soft-ab419b06-candidate.report.md](../../../../../handoff/shadow-soft-ab419b06-candidate.report.md) 与 [ab419b06 验收总索引](../README.md)。
