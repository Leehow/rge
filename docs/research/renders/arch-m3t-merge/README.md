# INTEG 0044d / 0044e · 默认构建八机位二分与默认像素基线迁移说明

**基线迁移裁定（INTEG 0044e，重构线程 `TICKETS` 22:45Z + 协调者审图批准）：默认像素基线由 `15486f47` 迁移至 `claude/arch-m3t-t2-merge` 最终合并头（旧基线 `15486f47` 保留于 `logs/desk/pixel-baseline/15486f47/`）。**

- **二分结论**：Rivervale 4/4 零差（SHA-256 与 `15486f47` 逐字节一致）；Castle Dragon 4/4 的非零差异 100% 来自 T2（`f6cfd6b4`）本身，与合并候选 `85ef30cd` 逐字节一致（0 像素差，PNG SHA-256 全部相同）。
- **已接受的两处 T2 视觉变化**：
  1. 栖停飞龙翼位略压低、更贴近庭院地面（`crates/agf-core/src/flight.rs:846,856,723-726` 足部 IK 与默认翼姿修正，`castle-dragon/dragon_chase`）。
  2. 散播树木进入 LOD 渐隐带时树干同步应用不透明遮挡淡出屏门抖动（`crates/agf-render/src/model.wgsl:91,157`，ADR-035，`castle_road` / `dragon_orbit` / `dragon_chase` / `road_lookup`）。
- **新基线安装流程**：在本分支最终合并头（完成 A1 重冻结提交 `2ac65891` 及本基线说明提交后）提交一次 desk `pixel-baseline` 请求；desk 将其产出的 8 张 1280×720 无损 PNG 安装至 `logs/desk/pixel-baseline/<head8>/` 并切换 `PIXEL_BASE_COMMIT`（保留旧 `15486f47`）。

在 `leehowpc / DX12`（RTX 5080，1280 × 720 无损 PNG，无私有资产包，与基线 `15486f47` 资产解析完全一致）上，对干净提交 `85ef30cd` 与 T2 父提交 `f6cfd6b4` 逐机位比对：

| 世界 / 机位 | `85ef30cd` vs `15486f47` 改变像素 | 最大通道差 | 平均通道差 | `85ef30cd` vs T2 `f6cfd6b4` | 根因归属 |
| --- | ---: | ---: | ---: | --- | --- |
| rivervale / concept_castle | 0 | 0 | 0.00000 | —（与基线 SHA-256 相同） | 零差通过 |
| rivervale / road_approach | 0 | 0 | 0.00000 | —（与基线 SHA-256 相同） | 零差通过 |
| rivervale / aerial_three_quarter | 0 | 0 | 0.00000 | —（与基线 SHA-256 相同） | 零差通过 |
| rivervale / dragon_orbit | 0 | 0 | 0.00000 | —（与基线 SHA-256 相同） | 零差通过 |
| castle-dragon / castle_road | 1,130 | 115 | 0.00303 | **0 px（SHA-256 相同）** | T2 `model.wgsl:91,157` 树干 LOD 渐变抖动 |
| castle-dragon / dragon_orbit | 373 | 64 | 0.00063 | **0 px（SHA-256 相同）** | T2 `model.wgsl:91,157` 树干 LOD 渐变抖动 |
| castle-dragon / dragon_chase | 11,531（1.251%） | 147 | 0.09995 | **0 px（SHA-256 相同）** | T2 `flight.rs:846,856,723-726` 栖停龙姿/足部 IK 修复 + `model.wgsl:91,157` 树干渐变 |
| castle-dragon / road_lookup | 1,770 | 100 | 0.00303 | **0 px（SHA-256 相同）** | T2 `model.wgsl:91,157` 树干 LOD 渐变抖动 |

## 逐机位前 / 后 / 差异对照页（已由协调者审阅接受）

每张对照页均为 1920 × 840 JPEG（质量 88），上排为全画幅「基线 `15486f47`｜候选 `85ef30cd`（== T2 `f6cfd6b4`）｜8× 差异放大」，下排为差异主区域局部放大与品红掩码叠加：

- [`t2-diff-castle_road.jpg`](t2-diff-castle_road.jpg)：城堡主体完整可见、下缘无露土地形截面；前景秋叶树冠遮挡城墙底部；差异全部集中在左右两侧进入 LOD 渐隐带的秋树树干/枝条线（1,130 px，max 115）。
- [`t2-diff-dragon_orbit.jpg`](t2-diff-dragon_orbit.jpg)：城堡主塔与周围塔楼主体清晰可见（顶塔尖略触上缘），无地形横截面；差异仅位于左下角秋树树干 LOD 渐隐带（373 px，max 64）。
- [`t2-diff-dragon_chase.jpg`](t2-diff-dragon_chase.jpg)：主塔、庭院与栖停飞龙清晰可见，无地形横截面；主差异块为中庭栖停飞龙右翼略压低/更贴近庭院地面及对应阴影（T2 `flight.rs:846,856,723-726` 栖停龙姿与足部 IK 修正），另有左右下角秋树树干 LOD 渐隐带零星差异（合计 11,531 px，max 147）。
- [`t2-diff-road_lookup.jpg`](t2-diff-road_lookup.jpg)：城堡主体清晰可见、前景秋叶树冠位于下缘、无地形横截面；差异全部集中在左右两侧秋树树干 LOD 渐隐带（1,770 px，max 100）。

既有 8 机位合集对照页 [`comparison.jpg`](comparison.jpg) 亦保留。全部原始 PNG 的 SHA-256、作业 ID 与数值见 [`pixel-summary.json`](pixel-summary.json)。按 `INTEG 0044e` 裁定，默认像素基线由 `15486f47` 迁至本分支最终合并头，旧基线 `15486f47` 保留备查。
