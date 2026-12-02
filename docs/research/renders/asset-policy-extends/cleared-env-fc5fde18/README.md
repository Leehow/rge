# Castle-dragon · 清空资产环境变量的正式门禁基线提案（`fc5fde18`）

**提案，待协调员审阅，未冻结、未替换正式基线。** 本提案基于 desk 在 `leehowpc`（Windows 11 / RTX 5080 / DX12 / `release` / `standard_v1` 4× MSAA / `1280×720` 无损 PNG）上执行的正式清空环境变量配对门禁（`ape2-pre-fc5fde18`），两侧均清空并打印了 `AGF_PACK_DIR`、`AGF_PROJECT_ASSETS`、`AGF_DECAL_ATLAS`。

- **Rivervale 对照（4 机位 + 4 张 composition，共 8 张 PNG）**：全部 **`0 / 921,600 px`** 变化。
- **Castle-dragon（4 机位，921,600 px）**：**`castle_road` 238 px**、**`dragon_chase` 3,797 px**、**`dragon_orbit` 566 px**、**`road_lookup` 268 px**。

总览对比页：[4 机位前后/热图总览](comparison-sheet.jpg)（1480×1262，已目视确认四个机位主体完整可见、无前景遮挡、热图仅呈现局部零星地被/边缘差异）。

## 为何与 006 提案（`12 / 846 / 8 / 63 px`）不一致

经逐项核对 `ape2-pre-fc5fde18` 与 `oak-pinned-006` 的 `gate.json`、日志与原始 PNG，**差异原因不是资产环境变量或资产根不同，而是 006 与正式门禁的捕获规格不同（分辨率/画幅比 + MSAA）**：

1. **已排除资产环境/资产根差异**：
   - 尽管 `ape2-pre-fc5fde18` 两侧明确清空并打印了 `AGF_PACK_DIR`、`AGF_PROJECT_ASSETS`、`AGF_DECAL_ATLAS`（均不在 `ASSET-ENV-BEGIN..END` 输出中），但 `examples/worlds/assets.lock.json` 通过固定路径锁定 `pack:vegetation@0.1.0`（在 Windows 上经 junction 解析到共享目录），且两侧项目资产根均缺同一批 6 件未安装道具。
   - **实测核对结果**：`ape2-pre-fc5fde18` 与 `006` 的资产清单（23 件锁定植被 + 6 件未安装道具）、**全部 48 条角色解析记录（变更前后均 0 差异）**、以及**全部 20 条散布规则的实例数（`7,033 → 7,192`，逐条完全一致）**全部一字不差。因此清空三项环境变量并未改变任何树种、地被或散布放置。
2. **主因一：`1280×720`（16:9，921,600 px）vs `640×480`（4:3，307,200 px）**：
   - 两侧垂直视角（`fov_y_rad`）完全一致。正式门禁的 `1280×720` 不仅是总像素数的 **3.0×**（中央 4:3 区域 `x ∈ [160, 1120)` 为 **2.25×** 像素面积），还多出左右两侧 **33.3% 水平视野（16:9 侧翼：`x < 160` 与 `x ≥ 1120`）**，这些外围边缘在 006 的 4:3 画面中被完全裁切掉。
   - 空间统计证实，正式门禁的绝大部分差异像素落在这两块 16:9 侧翼内：**50.9%–77.9%** 的变化像素（以及 `dragon_chase` 中 **79.5%**、`castle_road` 中 **82.4%** 的 `Δ≥5` 像素）都在 4:3 视口之外——例如 `dragon_chase` 右上边缘河岸/草地的一簇暖色变化在 4:3 画面中完全不可见；而 `dragon_chase` 中央 4:3 区域的变化像素为 1,866 px，正好约等于 006 的 846 px 乘以 2.25× 面积比（1,904 px）。
3. **主因二：`4× MSAA`（`standard_v1`）vs `1× MSAA`（006 使用 `--samples 1`）**：
   - 正式门禁使用默认 4× MSAA，新增地被/花草/苔藓的亚像素覆盖与抗锯齿边缘会扩散到更多相邻像素，表现为大量低幅值（`ΔRGB = 1–4`）边缘像素：`castle_road` 221/238（92.9%）、`dragon_orbit` 540/566（95.4%）、`road_lookup` 238/268（88.8%）、`dragon_chase` 2,221/3,797（58.5%）均为 `Δ1–4`。
   - 此外，`dragon_orbit` 在 16:9 + 4× MSAA 下的平均测光略有不同（`0.1912` vs 006 的 `0.1846`，自动曝光系数 `0.3869` vs `0.4007`），但在本次正式门禁配对内，基准与候选四个机位的 `auto_exposure.factor` **全部逐值相等**，无全屏曝光偏移。

## 正式门禁清空环境变量证据与像素统计

- **硬件与配置**：`leehowpc` / Windows 11 / `NVIDIA GeForce RTX 5080`（驱动 `621.40`）/ `DX12`，`release` / `optimized` / `standard_v1 (4x MSAA, no temporal AA)` / `1280×720` 无损 PNG。
- **环境变量验证**：`base.log` 与 `cand.log` 的 `ASSET-ENV-BEGIN..END` 均只含 `AGF_ASSET_CACHE`、`AGF_ASSET_PATH`、`AGF_BUILD_COMMIT`、`AGF_BUILD_DIRTY`、`AGF_BUILD_TREE`、`AGF_GENERATED_LIBRARY`，确认 `AGF_PACK_DIR`、`AGF_PROJECT_ASSETS`、`AGF_DECAL_ATLAS` 均未设置。
- **相机与灯光**：两侧四个机位的 `eye`、`target`、`fov_y_rad`、`light`（场景太阳方位 145.8°、高度 47.9°、5534 K）、`time_of_day`、`grade`、`auto_exposure` 设置及实测曝光系数 `factor` 均逐项一致。

### Castle-dragon 四机位（`921,600 px`）

| 机位（三联图） | 变化像素 / 921,600 | 占比 | `Δ1–4` / `Δ≥5` | 最大 RGB 差 | 均值差 | 16:9 侧翼占比（`Δ≥5` 侧翼） | 006 历史值（640×480 1×） | 目视核对 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| [castle_road](castle_road.jpg) | **238** | 0.0258% | 221 / 17 | 45 | 0.000365 | 183 (76.9%) / 14 | 12 | 正面城墙、塔楼与红旗完整清晰，下方岩壁不遮主立面；热图几乎全黑，仅左右下缘有极少量散点。 |
| [dragon_chase](dragon_chase.jpg) | **3,797** | 0.4120% | 2,221 / 1,576 | 77 | 0.033184 | 1,931 (50.9%) / 1,253 | 846 | 俯视主堡、内庭与周边林带清晰无遮挡；主要暖色差异集中在右上 16:9 边缘河岸草坡，城内及近墙仅零星小点，无树冠替换。 |
| [dragon_orbit](dragon_orbit.jpg) | **566** | 0.0614% | 540 / 26 | 31 | 0.000516 | 441 (77.9%) / 14 | 8 | 主塔、雉堞与屋顶居中完整无遮挡，无全屏曝光差；热图仅左下及左缘树丛/地被处有少量紫色弱差。 |
| [road_lookup](road_lookup.jpg) | **268** | 0.0291% | 238 / 30 | 33 | 0.000595 | 197 (73.5%) / 21 | 63 | 城堡天际线、正面石墙与悬崖完整清晰，左下树冠与右下岩石位于下缘不遮主体；仅边缘岩坡处有微小散点。 |

三联图由 `1280×720` 原图缩放至 640×360 面板（总宽 1960 ≤ 2000 px，JPEG q=88）；右侧热图为 2×2 块最大绝对 RGB 通道差（黑 = 0，紫 = 1–4，暖色 = ≥5），表中像素计数均基于原始未压缩 `1280×720` PNG 计算。

### Rivervale 对照（`921,600 px`）

| 机位 | 常规 PNG 变化像素 | `*-composition.png` 变化像素 |
| --- | ---: | ---: |
| `concept_castle` | 0 | 0 |
| `road_approach` | 0 | 0 |
| `aerial_three_quarter` | 0 | 0 |
| `dragon_orbit` | 0 | 0 |

## 角色解析与散布变化（48 条上下文）

- 策略链：`default` → `examples/worlds/rivervale.asset-policy.json -> examples/worlds/castle-dragon.asset-policy.json`（引入 `allow_licenses: ["CC0-1.0"]` 与 Rivervale 地被规则，同时将 Castle-dragon 的 `tree:oak` 固定为 `["procedural"]`）。
- 48 条 `(role, context)` 中仅 5 条发生实际模型集合变化：
  - `tree:oak`（8 条，含秋色别名）：两侧均选中程序化 `oak`（候选由默认顺序回退变为显式 `["procedural"]`），**无树冠更换**。
  - `prop:fern`（3 条：`crag-ledge-shrubs`、`meadow-undergrowth`、`wall-undergrowth`）：在 4 个扫描 fern 基础上继承 Rivervale 的 `also: ["ground:moss"]`，新增 `moss_01`。
  - `prop:weed`（2 条：`meadow-undergrowth`、`wall-undergrowth`）：在扫描 weed/nettle 基础上继承 Rivervale 的 `also: ["ground:flower"]`，新增 `celandine_01`、`dandelion_01`、`periwinkle_plant`、`shrub_sorrel_01`。
  - 其余 35 条来源与入选列表不变。
- 总散布实例 **`7,033 → 7,192`**（直接受影响规则：`crag-ledge-shrubs` 69→78、`meadow-undergrowth` 563→647、`wall-undergrowth` 94→113；因共享占用格导致后续规则微调：`meadow-grass` 5541→5583、`shore-reeds` 450→455、`lakeside-willows` 0→1、`wall-base-stones` 40→39；其余规则不变）。
- 资产边界说明：两侧均加载锁定包 `pack:vegetation@0.1.0`（23 件，0 缺失），且 `examples/worlds/.assets` 均缺同一批 6 件锁定道具（`picke_dirty_01`、`rusted_spade_01`、`wooden_broom`、`wooden_bucket_02`、`wooden_lantern_01`、`wooden_stool_02`）；日志中 `missing:` 仅出现在策略声明的程序化角色（`tree:oak`、`tree:birch`、`tree:willow` 及 7 项 Rivervale 声明的程序化散布角色）。本提案为清空环境变量后的 pack-free 门禁基线对照，不冒充私有资产全齐的视觉展示验收。

## 来源作业与离线复算

| 角色 | 实测代码 | leehowpc 作业 ID | PC 原件目录 |
| --- | --- | --- | --- |
| 基准 | `fc5fde1847beb00cb10c8eeea18426d8600f689b`（树 `97b92080195e69f08d2fbd342616e83e1ad22804`） | `20261128-014807-35933-m1b-base-6d2ce8` | `E:/rge/jobs/20261128-014807-35933-m1b-base-6d2ce8/`（`runs/ape2/{rivervale,castle-dragon}`） |
| 候选 | `fc5fde18` + 合并 `eb53b0e5`（树 `37c3f0468ae74fc4ed94db73811aea4492aae780`） | `20261128-015407-23560-integ-ape2-pre-f801ed` | `E:/rge/jobs/20261128-015407-23560-integ-ape2-pre-f801ed/`（`runs/ape2/{rivervale,castle-dragon}`） |

说明：后续针对工作区单测失败的提交仅修改 `#[cfg(test)]` 单元测试与提案文档，未改动任何非测试引擎代码、世界文件或资产策略文件，因此渲染像素与本表一致，待 desk 重跑正式门禁复验。

完整原图/gate/日志 SHA-256、环境变量记录与 48 条角色解析保存在 [measurements.json](measurements.json)。离线复算命令：

```sh
python3 -B docs/research/renders/asset-policy-extends/cleared-env-fc5fde18/compare.py \
  <ape2-pre-fc5fde18-evidence-dir> \
  docs/research/renders/asset-policy-extends/cleared-env-fc5fde18
```
