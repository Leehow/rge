# 默认关闭的光束：与 C1 的逐像素对照

**通过：8/8 个机位 0 px。** C1 基座 `835994c40f6e277d878788beba668b83c9c67093` 与候选 `06952f829ba7a7b732b4267f229cfb2e4d665281` 都在 leehowpc / DX12 的同一个不含私有资产的隔离工作树运行。两份固定世界均未设置 `sun_shafts`，世界与 Rivervale 相机表在两个提交间未改变。

| 世界 | 机位 | 变化像素 | 最大／平均 RGB 通道差 |
| --- | --- | ---: | ---: |
| Castle Dragon | `castle_road` | 0 | 0 / 0.0 |
| Castle Dragon | `dragon_orbit` | 0 | 0 / 0.0 |
| Castle Dragon | `dragon_chase` | 0 | 0 / 0.0 |
| Castle Dragon | `road_lookup` | 0 | 0 / 0.0 |
| Rivervale | `concept_castle` | 0 | 0 / 0.0 |
| Rivervale | `road_approach` | 0 | 0 / 0.0 |
| Rivervale | `aerial_three_quarter` | 0 | 0 / 0.0 |
| Rivervale | `dragon_orbit` | 0 | 0 / 0.0 |

desk `013`（Castle Dragon 世界内嵌机位）和 `014`（Rivervale，`examples/scene-gate/showcase-sky-review.cameras.json`）分别构建默认 release，并在基座和候选上执行 `AGF_CAPTURE_PNG=1 … scene-gate --size 640x480 --samples 1 --no-ablation --profile-frames 0`。四个 PC 作业均退出 0。原始 PNG 独立解码复算与 desk 一致，八组前后原始 PNG 的 SHA-256 也逐组相同。[摘要、作业 ID 及原始 PNG 哈希](summary.json)；[并排审图（左基座，右候选）](comparison.jpg)。JPEG 供审阅，非计量输入。

已目视检查全部并排图：Castle Dragon 的两张地面近景可辨塔楼与外墙，`castle_road` 裁去部分塔尖，`castle_road` 和 `road_lookup` 底部露出裸岩；`dragon_orbit` 和 `dragon_chase` 近距离看塔楼及院落，并非全堡构图。Rivervale 的两张俯拍可辨城堡、河谷与森林，`dragon_orbit` 在底缘裁去城堡一部分；`road_approach` 右坡和前景树遮住部分城堡，`concept_castle` 的城堡主体与远山可辨。未见贯穿底边的地形切面。

这是精简资产、640×480、1× 下与指定 C1 的关闭回归，不替代主线冻结基准或 1014 场景的光束开启审图。未更换基准、未用 1014 场景出图。
