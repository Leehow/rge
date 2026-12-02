# 远景环阴影内洞 · 021201

固定候选 `ab419b06dbd891e187d5a9d2b3296ae16e054fba`，修复前基线 `b4eabd2a0ce28e551f73871a5532adb615db6fd5`。只验收这个阴影修复；未改动 engine、世界、机位和比较基线。

## 合成场景：真实 GPU 回归

[007 运行摘要](007-summary.json)：amax / Linux / Vulkan / GPU0（RTX 3090），4 通过、0 失败、1 性能用例忽略。洞内与停用远景环投影相比为 **0 RGB 像素**变化；接缝内的中心像素 RGB 通道和为有远景环投影 **178**、停用后 **359**。热关闭裁剪后 **16,384 / 16,384** 像素变暗；恢复裁剪后 RGBA 与冷启动逐像素相同。WGSL 热/冷源码一致及 Naga 验证通过。

## 场景 PNG 对照

两组的基线和候选均为 amax / Linux / Vulkan / 同一物理 GPU1（RTX 3090）、无私包、640×480、1 sample。以解码后的原始 PNG 作差分，数值为「改变的 RGB 像素数 / 最大通道绝对差 / 全图通道平均绝对差（0–255）」。统计用 Pillow/NumPy，另独立用 desk 的 sips/BMP 路径核对。审阅 JPEG 以 Q88 生成；指标不从 JPEG 计算。两组不证明私包完整场景、龙演员、DX12 或后续 INTEG 合并后的画面。

原始回执 `008` 的基线回收失败，`009` 的候选回收失败（均为回收退出 20，已确认两个远端渲染的退出码为 0）。原始回执不改写；PNG 从对应远端作业原样取回，`008` 只补跑缺失的候选侧。摘要记录各远端 job ID、原件与 SHA-256。

### Rivervale · 008

| 同机位对照 | 改变像素 / 最大 / 平均 | 目检、差异位置 |
| --- | ---: | --- |
| [concept_castle](008-concept_castle-compare.jpg) | 7,283 / 86 / 1.07045 | 正面主堡基本完整，右侧树冠遮住少量墙脚；底边是地表而非截面。右下坡脚的一大片暗影消失，主堡、天空和远山不变。 |
| [road_approach](008-road_approach-compare.jpg) | 81,463 / 117 / 13.14545 | 主塔和城墙可见，正面下部被前景树冠遮住，右侧近坡占画面较多；底边是连续坡面。候选移除了右坡和近处树冠上的整片暗带，坡上的数块局部投影仍可见。 |
| [aerial_three_quarter](008-aerial_three_quarter-compare.jpg) | 0 / 0 / 0.00000 | 河谷与近端主堡基本完整，前景未遮主堡，后方山堡碰顶；底边是地表，无截面。前后无差异。 |
| [dragon_orbit](008-dragon_orbit-compare.jpg) | 2,092 / 27 / 0.02081 | 林海、河岸和主堡上半部清楚，城堡下段被画框裁切，树木没有挡住主体上半部；无龙、无底部地形截面。只在右下城脚坡面小片变亮。 |

三个有差异的镜头，亮度上升像素分别为 **7,283 / 81,461 / 2,087**，下降分别为 **0 / 2 / 5**；全部机位的自动曝光因子、相机和光照记录前后相同。用像素差定位后，差异集中在近处坡面和低处植被，没有天空或远景整体偏移。结合候选只修改阴影投射路径（并抽取了原样的内洞判断）和 007 的按开关复现实验，这支持「移除被隐藏的远景地形投影」的归因；不能用这些静态相机证明每个级联都无缝，也不等于画面或构图验收。

### Castle Dragon · 009

四个镜头均为 **0 / 0 / 0.00000**，无差异区域；两侧自动曝光因子也相同。缺少龙模型，两侧均跳过龙，且在各自版本内 orbit 和 chase 的 RGB 哈希相同，实际只有三个不同视图。

| 同机位对照 | 目检（前后相同） |
| --- | --- |
| [castle_road](009-castle_road-compare.jpg) | 城堡中下段、城门方向和崖坡可见，上部主楼和两侧塔被画框裁切，左下灌木不遮主立面；底边是地表，不是地形截面。 |
| [dragon_orbit](009-dragon_orbit-compare.jpg) | 河谷上方的主堡大多入画，右侧附塔被画框裁切，前景没有挡住主堡；底边是河与坡，无地形截面，无龙。 |
| [dragon_chase](009-dragon_chase-compare.jpg) | 与 orbit 同一画面：河谷、主堡和右缘裁切一致，无龙，无底部地形截面。 |
| [road_lookup](009-road_lookup-compare.jpg) | 大部分是天空，城堡只有下缘一座塔顶入画；无前景遮挡、无底部地形截面。仅用于像素回归，不作为城堡构图交付。 |

## 008/009 差分复核与基线迁移掩膜（TICKETS 08:25Z 准入）

- **重构裁决（2026-11-27 08:25Z）**：`ab419b06` 获准以**基线迁移（baseline move）**合入；新基线由 INTEG 从合并后的候选 HEAD 采集。
- **INTEG 候选报告**：[shadow-soft-ab419b06-candidate.report.md](../../../../handoff/shadow-soft-ab419b06-candidate.report.md)。
- **Rivervale 四机位零阈值差分掩膜**：[baseline-masks/README.md](baseline-masks/README.md)（[四机位掩膜总览图](baseline-masks/008-rivervale-4cam-masks-overview.jpg)、[掩膜结构化摘要](baseline-masks/mask-summary.json)、[掩膜哈希](baseline-masks/masks-sha256.tsv)）：
  - `concept_castle`：[二值掩膜 PNG](baseline-masks/008-concept_castle-diff-mask.png) · [三联叠加图](baseline-masks/008-concept_castle-mask-sheet.jpg)（7,283 px，仅右下近坡）
  - `road_approach`：[二值掩膜 PNG](baseline-masks/008-road_approach-diff-mask.png) · [三联叠加图](baseline-masks/008-road_approach-mask-sheet.jpg)（81,463 px，仅右近坡与前景树冠，真实树影保留 1,556 px / 1,238 px 零差黑洞）
  - `aerial_three_quarter`：[二值掩膜 PNG](baseline-masks/008-aerial_three_quarter-diff-mask.png) · [三联叠加图](baseline-masks/008-aerial_three_quarter-mask-sheet.jpg)（0 px，全黑）
  - `dragon_orbit`：[二值掩膜 PNG](baseline-masks/008-dragon_orbit-diff-mask.png) · [三联叠加图](baseline-masks/008-dragon_orbit-mask-sheet.jpg)（2,092 px，仅底边右下近坡弧缘）
- **有符号热图与局部裁图复核**：[八机位有符号热图、五张覆盖全部非零像素的前后裁图，以及道路机位阴影归因](diff-review/README.md)。

## 原件及审阅决定

- [008 原件与逐机位摘要](008-summary.json)；[009 原件与逐机位摘要](009-summary.json)；[审阅图 SHA-256](review-sha256.tsv)。
- 按 TICKETS 08:25Z 裁决，本组对照与四机位差分掩膜随 [INTEG 候选报告](../../../../handoff/shadow-soft-ab419b06-candidate.report.md) 一并提交：Rivervale 仅原伪暗带变化且 Castle Dragon 保持 0 px；本分支不直接改写正式基线，新基线由 INTEG 从合并后的候选 HEAD 采集，不替代合并候选自己的门禁。
- 记录里的原始 PNG、gate 和日志路径相对于 desk；仓库只存审阅 JPEG、精简摘要与哈希。
- 单轮作业的 `run_seconds` 基线→候选分别为 Rivervale **63→269 s**、Castle Dragon **112→186 s**。这是整次 scene-gate 时间（共享机、先后两次、未锁定缓存状态），不是逐帧 GPU 时间；差距应留给 INTEG 在等缓存同负载下排查，不能据此定量归责至某个 pass，也不能声称性能不变。
