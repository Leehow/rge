# Castle-dragon 基线重冻结（APE3）

**协调员已于 2026-11-28 09:46Z 批准（车道审阅包 `c8217c51`）。** 仅重冻结 Castle-dragon 四个机位：目视仅见少量地被变化，城堡不变；变化最大的 `dragon_chase` 为 3,797 / 921,600 px（约 0.41%）。Rivervale 四机位及四张 composition 均为 **0 px**，继续使用原基线。未改阈值或遮罩。

[四机位总览](comparison-sheet.jpg) · [像素统计、源文件 SHA-256 与解析变化](measurements.json)

## 补记：为什么这是纠正而非回归

重冻结提交 `ac2a546c` 已推送；此处补记其策略依据。Castle-dragon 的世界 `extends` 指向 Rivervale 父世界；解析先读父策略 `examples/worlds/rivervale.asset-policy.json`，再按角色应用子策略 `examples/worlds/castle-dragon.asset-policy.json`。子策略只覆盖 `tree:oak`，用 `order: ["procedural"]` 固定程序化 oak；两侧八处 oak 均未更换模型。父策略其余角色仍生效：`prop:fern` 通过 `ground:moss` 新增 `moss_01`，`prop:weed` 通过 `ground:flower` 新增 `celandine_01`、`dandelion_01`、`periwinkle_plant`、`shrub_sorrel_01`。

APE3 的 `{base,cand}/castle-dragon/gate.json` 记录以下实例数（原默认策略 → 合并策略）：

| 散布规则 | Before | After |
| --- | ---: | ---: |
| `crag-ledge-shrubs` | 69 | 78 |
| `meadow-undergrowth` | 563 | 647 |
| `wall-undergrowth` | 94 | 113 |
| `meadow-grass` | 5,541 | 5,583 |
| `shore-reeds` | 450 | 455 |
| `lakeside-willows` | 0 | 1 |
| `wall-base-stones` | 40 | 39 |
| **全场** | **7,033** | **7,192** |

其余 13 条规则实例数不变。观测到的少量地被像素变化正是父子策略正确合并后的预期结果：这是对 Castle-dragon 基线的纠正，不是渲染回归。Rivervale 对照保持 0 px；门禁未做逐角色像素归因。

## 已批准的 Castle-dragon 基线身份

以下是 `ape3-pre-7a416175/cand/castle-dragon/` 四张原始 PNG 的文件 SHA-256，直接从候选 PNG 原始字节计算，不使用审阅 JPEG。仓库不跟踪正式像素基线 PNG；此处记录获批样本的身份，不替换 desk 管理的基线文件。合并后的候选仍需由 INTEG 复跑正式门禁。

| 候选 PNG | SHA-256 |
| --- | --- |
| `castle_road.png` | `7c779489cc6f50df827aad419482988f89776f0ecde5682080b8027cb2948d66` |
| `dragon_chase.png` | `530e0e94845c6892a8fa30dcfba51c2f146cc880fb7ace6628af09fba13d558a` |
| `dragon_orbit.png` | `a82832bcf3bff955a6d32177898cd8c4381c6304af4d41bf99c4dd9c66147106` |
| `road_lookup.png` | `4f1b79951eda4b3e1b5c08382939e81fc48bc77e5d8df2b7da8513fec93495e8` |


## 对照来源

正式门禁证据目录：`desk/lanes/integ/evidence/ape3-pre-7a416175/`（相对于 logs）。三联图自 `{base,cand}/castle-dragon/<camera>.png` 解码，未用门禁 JPEG 做像素统计。两侧均为 leehowpc / RTX 5080（621.40）/ DX12 / release / 1280×720 / 4× MSAA。运行日志的 `ASSET-ENV-BEGIN…END` 显示 `AGF_PACK_DIR`、`AGF_PROJECT_ASSETS`、`AGF_DECAL_ATLAS` 均未设置；两侧机位、灯光、分级和自动曝光一致。

| 阶段 | 源身份 | PC 作业（两个作业均 exit 0） |
| --- | --- | --- |
| Before | `7a416175e94288c28b26d52897aa6c324da5bab0` 干净树 | `20261128-033047-36514-m1b-base-6d2ce8` |
| After | `7a416175` 加车道输入 `7fd20cf1478d39da6789b120520cfe318d68dc14`；desk 捕获的是未提交集成快照，`gate.json` 记录树 `723030ff1c551b85c166477809fa674483bdaac0` | `20261128-033509-17425-integ-ape3-pre-748b54` |

PC 原 PNG 位于上述各作业的 `runs/ape3/castle-dragon/` 输出；同时保留 `runs/ape3/rivervale/` 对照。两侧资产清单一致，锁定植被包均加载 23 件；项目资产清单均报告同六项外围道具未从本次捕获使用的根加载。这组图只供指定正式门禁的同条件基线审阅，不证明私有完整资产场景已验收，也不代表植被包未加载。

## 四机位差异与目视复核

变化像素为原 PNG 中任一 RGB 通道不同的像素；无阈值或遮罩。三联图从左到右为前、后、差异（展示时取每个 2×2 区块的最大 RGB 差：黑色 0、紫色 1–4、暖色 ≥5）。四机位变化数与上一轮 `ape2-pre-fc5fde18` 门禁一致。

| 机位 / 三联图 | 变化 / 921,600 px | 最大 RGB 差 | 门禁记录的候选列表变化角色¹ | 目视复核 |
| --- | ---: | ---: | --- | --- |
| [castle_road](castle_road.jpg) | 238（0.0258%） | 45 | `prop:fern` / `prop:weed` | 城墙主立面与红旗清楚；主堡顶端沿用原构图裁切，下缘露出地层和岩壁，差异零散。 |
| [dragon_chase](dragon_chase.jpg) | 3,797（0.4120%） | 77 | `prop:fern` / `prop:weed` | 俯视镜头的内庭和主要塔楼清楚，主塔顶部出框；最强差异集中在右上边缘的河岸草坡。 |
| [dragon_orbit](dragon_orbit.jpg) | 566（0.0614%） | 31 | `prop:fern` / `prop:weed` | 近景侧墙、塔楼和红旗占据画面主体，部分屋顶依原构图出框；差异以左下边缘弱变化为主。 |
| [road_lookup](road_lookup.jpg) | 268（0.0291%） | 33 | `prop:fern` / `prop:weed` | 正面城墙与主堡天际线清楚；下部露出地层与岩壁，差异多在画面下部。 |

¹ 两份 `gate.json` 的角色决策是共享的世界级清单，并未给机位或单个变化像素标注角色。两侧 48 条记录中，仅这两个角色的入选模型发生变化。四行列出的是各机位共同适用的角色变化，不表示每个机位都实测到两个角色各自贡献的像素；未运行逐角色消融。

| 角色 | 进入候选的新增模型 | 变化的散布规则（两侧实例数，按规则统计） |
| --- | --- | --- |
| `prop:fern`（3 处） | `moss_01` | `crag-ledge-shrubs` 69→78；`meadow-undergrowth` 563→647；`wall-undergrowth` 94→113 |
| `prop:weed`（2 处） | `celandine_01`、`dandelion_01`、`periwinkle_plant`、`shrub_sorrel_01` | `meadow-undergrowth`、`wall-undergrowth`（与上一行共享规则，不重复累计） |

八处 `tree:oak` 两侧仍选择同一个程序化 `oak`；候选显式固定来源，不是本次画面中发生模型替换的角色。全场散布 7,033→7,192。总览与四张三联图均已目视核对。

## 复算

复用上一轮对照脚本；在仓库根目录运行（`GATE_EVIDENCE` 指向上文的门禁目录）：

```sh
python3 -B docs/research/renders/asset-policy-extends/cleared-env-fc5fde18/compare.py \
  "$GATE_EVIDENCE" "$OUTPUT" --cand-ref 7fd20cf1
jq 'del(.printed_agf_env, .asset_inventory, .scatter_rule_instances) |
  .resolution_rows |= map(select(.before.source != .after.source or .before.chosen != .after.chosen))' \
  "$OUTPUT/measurements.json"
```

第二条保留有变化的角色与复核所需统计，省略环境主体路径及未变清单；原门禁日志与 JSON 未修改。
