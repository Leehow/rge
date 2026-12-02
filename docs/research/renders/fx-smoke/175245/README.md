# FX-SMOKE 175245：关烟与 C1 基准的像素对照

**通过：8/8 机位 0 px。** 基准 `835994c40f6e277d878788beba668b83c9c67093`，候选 `b31074101e7054f7530c9a58dfa66c4dbb90e543`。两个提交的被测世界文件相同，且没有配置烟雾；Rivervale 的独立相机文件在两个提交中的 Git blob 也相同。比较仅针对 C1，不替代旧的 `15486f47` 门禁。

## 执行证据

Desk 请求 014 / 015，类型 `pixel-diff`，`png:true`。每项都先在同一个无私有包的独立工作树 `worktrees/.pixel-twin/fx-smoke` 中采集基准，再采集候选；四阶段 Desk 均记录 `pixel_twin_assets_absent:true`。这是本地检出标志，不是 PC 远端共享资产清单。四份 LPC 记录与场景报告确认了提交、干净树和同一显卡路径：**leehowpc / DX12 / RTX 5080 / 621.40**。比较的是 640×480、单采样的 PNG 解码 RGB，不使用审阅 JPEG；另用 Pillow 复算，八项结果与 Desk 一致。

PC 每阶段执行 `cargo build --release -p agf-cli`，再用 `AGF_CAPTURE_PNG=1` 执行下列命令。输出在两版本间分别带 `-base` 和 `-candidate` 后缀；下面列出基准命令。

```sh
cargo run --release -p agf-cli -- scene-gate --world examples/worlds/castle-dragon.world.json --only castle_road,dragon_orbit,dragon_chase,road_lookup --size 640x480 --samples 1 --no-ablation --profile-frames 0 --out runs/fx-smoke-014-base
cargo run --release -p agf-cli -- scene-gate --world examples/worlds/rivervale.world.json --only concept_castle,road_approach,aerial_three_quarter,dragon_orbit --size 640x480 --samples 1 --no-ablation --profile-frames 0 --cameras examples/scene-gate/showcase-sky-review.cameras.json --out runs/fx-smoke-015-base
```

| 请求 | 阶段 | PC 作业 ID | 退出码 |
| --- | --- | --- | ---: |
| 014 | 基准 | `20261126-175344-33169-pixel-twin-fx-smoke-994e55a6a8cf` | 0 |
| 014 | 候选 | `20261126-183756-76712-pixel-twin-fx-smoke-994e55a6a8cf` | 0 |
| 015 | 基准 | `20261126-184420-47763-pixel-twin-fx-smoke-994e55a6a8cf` | 0 |
| 015 | 候选 | `20261126-185143-32009-pixel-twin-fx-smoke-994e55a6a8cf` | 0 |

## 逐机位结果与目检

| 世界 / 机位 | 变动像素 | 最大 / 平均通道差 | 目检（基准与候选一致） |
| --- | ---: | ---: | --- |
| castle-dragon / castle_road | 0 | 0 / 0 | 正面城墙清楚，中央塔顶裁出，右下岩架遮住部分坡脚。 |
| castle-dragon / dragon_orbit | 0 | 0 / 0 | 贴近侧面塔群，顶部裁切，仍可见塔楼与外墙主体。 |
| castle-dragon / dragon_chase | 0 | 0 / 0 | 俯视庭院与围墙，高塔顶部出框，下缘是林冠而非地形剖面。 |
| castle-dragon / road_lookup | 0 | 0 / 0 | 低角度看红旗和主楼，右下岩坡占前景，城堡大部可见。 |
| rivervale / concept_castle | 0 | 0 / 0 | 远山衬着主堡，右侧有树和坡地，下缘岩面可见。 |
| rivervale / road_approach | 0 | 0 / 0 | 城堡在左下，树冠和右侧陡坡遮挡明显，不是可交付的展示构图。 |
| rivervale / aerial_three_quarter | 0 | 0 / 0 | 斜俯视可见中央城堡、河道和林地，主体无遮挡。 |
| rivervale / dragon_orbit | 0 | 0 / 0 | 林海占上方，城堡上部清楚、下半部被画面下缘裁切。 |

[标注提交和主机的并排对照](comparison.jpg)为 1844×1512、q88；同目录还有八张候选审阅 JPEG、[作业与指标摘要](metrics.json)和 [SHA-256](sha256.json)。原始 PNG、场景报告和 LPC 记录在 Desk 的 `lanes/fx-smoke/submit-results/014-wk2ey7co/` 与 `015-rj_6zrwr/`；远端输出为 `runs/fx-smoke-{014,015}-{base,candidate}/`。无包场景有树角色回退，本组图只作为同条件的像素回归证据，不作为展图交付。

本项没有修改引擎、场景、Schema 或任何像素基准。未验证烟雾开启后的展示效果：按照工单，等 Desk 提供合入 `claude/showcase-world` 的只渲染试用分支，再以 1014 灯光和 `concept_castle` 执行 480p 展示烟雾开／关对照。本轮未提交正式 480p 展图或 4K。
