# FX-GODRAYS 0003：默认关闭像素回归

desk `012` 在 leehowpc / DX12 上对干净提交 `6d6e33c2` 执行默认 release 构建和固定八机位，比较冻结基准 `15486f47` 的同名 1280×720 PNG。作业 `20261126-165909-25556-fx-godrays-c1-a45b68`，退出码 0，desk 为 `ok`（八组均成功计算）；**0 px 门禁未通过：8/8 有差异。** 像素计数以任一 RGB 通道改变为准，均值按全部像素和通道计算。

| 世界 / 机位 | 变化像素 | 占比 | 最大通道差 | 平均通道差 |
| --- | ---: | ---: | ---: | ---: |
| `rivervale/concept_castle` | 840,296 | 91.18% | 183 | 10.41687 |
| `rivervale/road_approach` | 740,133 | 80.31% | 201 | 14.67773 |
| `rivervale/aerial_three_quarter` | 737,910 | 80.07% | 140 | 8.81326 |
| `rivervale/dragon_orbit` | 744,641 | 80.80% | 182 | 10.79259 |
| `castle-dragon/castle_road` | 916,795 | 99.48% | 197 | 41.38501 |
| `castle-dragon/dragon_orbit` | 881,312 | 95.63% | 196 | 34.71525 |
| `castle-dragon/dragon_chase` | 878,459 | 95.32% | 238 | 28.87751 |
| `castle-dragon/road_lookup` | 908,772 | 98.61% | 197 | 37.35146 |

[同机位并排图](comparison.jpg)（左基准、右候选）；本目录的八张单帧 JPEG 均为候选，q88、未用于计算。[PNG 哈希及数据](summary.json)。原始 PNG、闸门清单和日志留在 desk 请求 `012` 与冻结基准目录，不入库。

已目视核对八组并排图：Rivervale 的城堡与河谷可辨，森林从橙红转为偏绿，路边镜头右侧山坡与前景树挡住部分城堡；Castle Dragon 的贴近机位明显改变了城墙、塔楼和前景，候选的 `castle_road` 顶部裁切塔楼，`castle_road` 和 `road_lookup` 底部露出大片地基裸岩，未看到贯穿画面底边的地形切面。这些是精简资产下的回归图，不是 1014 展示验收图。

这次比较跨过城堡 C1 底座，不是仅切换光束的实验。固定两世界都未配置 `sun_shafts`，渲染器仅在开关启用时编码光束 pass（`crates/agf-render/src/lib.rs:2330`、`:2681`）。`15486f47 → 835994c4` 已改变 Rivervale 的树种、灌木和城堡 plan；Castle Dragon 又继承 Rivervale（`examples/worlds/castle-dragon.world.json:2`）。光束分支 `835994c4 → 6d6e33c2` 未改两份固定世界或固定相机文件。可确认跨版本整栈不等像素，不能从本次数据判定光束分支自身是否引入差异。要归因，应由 desk 用同一 leehowpc/DX12、固定 PNG 机位和精简资产对比纯 C1 `835994c4` 与光束分支；保留正式基准，不自动接受或更换。
