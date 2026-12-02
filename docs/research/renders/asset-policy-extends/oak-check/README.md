# Castle-dragon：oak 诊断与修订基线提案（未冻结）

**结论：当前三种扫描 broadleaf 不适合作为本场景的 oak 替代。** 在近景几何层已经能看到枝叶稀、绿色弱；到 impostor 和混合冠层后，未参与 GPU 光照的反照率与覆盖率也偏低。因此不需要假设远景法线故障才能解释现象。Castle-dragon 单独将 `tree:oak` 固定为程序化；Rivervale 的 oak、子场景继承的 fern / weed 和 CC0 限制不动。机制本身保留。

## 历史诊断图

| 图 | 目视复核 |
| --- | --- |
| [oak-close.jpg](oak-close.jpg) | `castle_road` 左侧同像素裁切，塔旁树冠清楚：扫描侧有更多露出的枝条和后方地形；程序化侧冠缘大体连续。此图是局部特写，不用于评价整座城堡构图。 |
| [dragon_chase.jpg](dragon_chase.jpg) | 俯视对照中主楼、近侧围墙和庭院清楚，植被未挡住大半主体；扫描侧近墙及后方树群更疏、更偏橄榄棕，程序化侧树冠更绿、更连贯。不是纯远景层隔离图。 |

图像由旧 PC 同机位 1280×720 无损捕获制作，leehowpc / RTX 5080 / DX12 / release / 4× MSAA。扫描侧为作业 `20261127-233933-92978-integ-ape-pre-71890a` 的 `runs/apepre2/castle-dragon`（树 `793b9778`）；程序化侧为 `20261127-222057-37139-integ-a3-pre-523e42` 的 `runs/a3pre/castle-dragon`（树 `a9d5f94a`）。两机位各自曝光因子相同（road 0.377393、chase 0.533715）。该历史对包含 fern / weed 的选择差异，两个项目环境均缺同一批六项外围道具；只用于诊断，不是修订候选或展示验收。原始路径和差异归因见[旧提案](../../../asset-policy-extends/baseline-proposal/README.md)。

## 烘焙测量

每行反照率是 `alpha >= 128` 的 texel 的线性 RGB 算术均值；覆盖率是这些 texel 占整个图集 / 瓦片的比例，不是画面中的树木面积。面积受各树图集包围球和裁切几何影响。亮度 Y 用 0.2126 R + 0.7152 G + 0.0722 B。

| `summer-oak` impostor | 线性 RGB | Y | 覆盖率 |
| --- | --- | ---: | ---: |
| `island_tree_01` | .0622 / .0676 / .0156 | .0627 | 23.75% |
| `island_tree_02` | .0664 / .0696 / .0183 | .0652 | 18.87% |
| `tree_small_02` | .0517 / .0764 / .0255 | .0675 | 21.23% |
| 程序化 0 | .0636 / .1071 / .0121 | .0910 | 38.44% |
| 程序化 1 | .0585 / .0977 / .0108 | .0831 | 40.71% |
| 程序化 2 | .0674 / .1081 / .0127 | .0926 | 35.70% |

| 混合冠层瓦片 | 扫描策略 RGB / 覆盖 | 程序化策略 RGB / 覆盖 |
| --- | --- | --- |
| `valley-broadleaf` | .0900 / .1113 / .0264；85.95% | .0953 / .1599 / .0187；94.41% |
| `montane-conifer`（负对照） | .0698 / .0741 / .0300；78.96% | .0698 / .0741 / .0300；78.96% |
| `riverbank` | .0939 / .1498 / .0206；49.70% | .0938 / .1573 / .0193；51.80% |

两次捕获的四段密度环完全相同；山谷阔叶的 48 m × 48 m 瓦片亮度 Y 从 .1360 降至 .1007（−26.0%），覆盖少 8.46 个百分点。这里的真实瓦片按群系混铺，没有逐模型 ID 或逐模型法线统计。

## 法线检查及边界

- 三套锁定的本地扫描资产和四张相关纹理均逐项核对 SHA-256。读取已随包保存的对象空间 impostor 法线/深度，并用同一反照率遮罩测量。P01–P99 长度均约 0.995–1.005，无全黑/无效单位长度迹象。三个资产的接近正上方的四个视角中，覆盖率分别为 25.11% / 21.71% / 22.26%，正 Y 法线比例为 49.02% / 48.03% / 68.74%。这些不是实际混合瓦片的法线统计；不能用单位长度证明方向都正确。
- 三者均有叶卡切口和切线空间法线贴图。近景 `crates/agf-render/src/model.wgsl:97–117` 会用切线重建并归一化法线；远景 `crates/agf-assets/src/impostor.rs:208–229` 只插值顶点法线、不采样材质法线贴图。保存的 impostor 规格 8×8 / 160 px / bake v2 和场景规格匹配（`crates/agf-client/src/scanned_trees.rs:129–139`），逐资产复算的反照率与覆盖率也匹配 PC 报告。
- 真实冠层从同一 LOD0 走 `impostor::top_view`（`crates/agf-client/src/world_forest.rs:156–182`；`crates/agf-assets/src/impostor.rs:375–378`），盖章用 alpha ≥ 128，并把对象空间法线绕 Y 轴旋转（`crates/agf-assets/src/forest_canopy.rs:203–221`）；impostor 着色阶段也旋转并归一化（`crates/agf-render/src/impostor.wgsl:119–136`）。当前证据说明素材在进入远景光照前就已偏暗、偏稀，但未导出冠层 `normal_height`，没有排除法线差异对远景照明的次要作用。
- 近远景法线贴图处理确有差异。这是单独的材质一致性议题，不是已复现的本次根因。若另开引擎车道，建议在共用烘焙器中插值并重建切线基，以线性采样材质 normal map、应用 normal scale，保持双面 foliage 语义；用带方向已知法线贴图的资产同时验证 LOD0、impostor 和 top-view，再递增 `BAKE_VERSION`、重烘焙锁定包。这个建议和 [glTF 2.0 normalTexture / alphaMode](https://registry.khronos.org/glTF/specs/2.0/glTF-2.0.html#materials) 的语义一致，本车道未修改引擎。

## 修订候选与验收条件

**回收结果：** [004 / 005 同机位单变量诊断](../oak-only-004-005/README.md) 已完成；005 确认仅 oak 入选改变，视觉验收仍因两侧实际素材缺件及 desk 日志判定阻断。下文保留原验收条件，不代表候选已通过。

本项只提案、不接受基线、不进 INTEG。新对照计划用本车道作业 004（继承扫描）和 005（提交后带显式 oak 程序化策略）生成相同四机位的 before / after 图。

004（`20261128-003024-65607-asset-policy-extends-fd80a5`，完整来源见 [scan-repeat-004.json](scan-repeat-004.json)）完成四机位渲染（进程 exit 0）；扫描 oak 解析八处，impostor 和冠层数值与历史扫描侧完全一致。但 desk 的日志门禁把 `missing: tree:birch`（规则中允许的程序化角色）判为失败，gate 同时记录六项未安装外围道具。004 原图保留于 PC / desk 结果，不作为新基线图提交。005 保留作真实策略验证；即使出图，也要在清理资产和 desk 误判后才能作为验收。

四机位保持相同采样、画质、资产集、相机和默认曝光；`compare.py --oak-only` 要求解析选择只有 `tree:oak` 变化，并核查密度环不变。还需从作业记录核对同引擎和资产来源，区分显式程序化和意外回退；若 JPEG 是既有作业输出，不据其计无损像素差。Rivervale 保持原策略，新的 8 机位、无私包、lossless release 门禁由 INTEG 在协调员冻结后决定是否安排。

`eng-perch` r4 的 oak fallback 与本项是同一个角色选择问题的两面：现有目录没有真正的扫描 `tree:oak`。r4 未拿到可接受的亲本角色替代，日志把程序化标为意外回退；本车道继承后选到的 `tree:broadleaf` 虽可用，却不适合 Castle-dragon。显式 pin 只是将本场景的程序化选型记录为有意决策；不主张 r4 已通过或改其车道。

## 复算

从仓库根目录运行：

```sh
python3 docs/research/renders/asset-policy-extends/oak-check/compare.py \
  SCANNED_CAPTURE PROCEDURAL_CAPTURE OUTPUT_DIRECTORY \
  --vegetation-pack INSTALLED_VEGETATION_PACK
```

`oak-measurements.json` 记录输入图、gate 和资产的哈希。省略 `--vegetation-pack` 只做场景报告比较。真实候选回收时在同一命令加 `--oak-only`，输出到单独目录，以保存上述历史诊断。
