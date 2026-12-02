# P-14 世界尺度森林：证据

渲染全部来自 amax 渲染通道（NVIDIA RTX 3090，Vulkan，2560×1440，4×MSAA，release），不是 M1 Max，帧时只作相对比较。Metal 渲染见文末。

| 文件 | 内容 |
| --- | --- |
| `chase_t79_before.jpg` / `chase_t79_after.jpg` | 所有者 1:19 那一帧：castle-dragon 世界、`dragon_chase` 机位、`--time-s 79`（返程段，龙在村落上空飞向城堡）。前 = 同一代码、rivervale 去掉 `forest` 段（分支 `claude/realism-2-p14-evidence-before`）；后 = P-4 + P-14 合并（分支 `claude/realism-2-p14-evidence`）。 |
| `chase_t79_after.coverage.jpg` | 同一帧的森林覆盖分类图（洋红 = 森林群系里读作裸地，黄 = 冠层，深灰 = 非森林）。 |
| `cloud_gap_before.jpg` / `cloud_gap_after.jpg` | 云海之上（`cloud_top`，约 2 km 高）透过云隙往下看。 |
| `castle_road_before.jpg` / `castle_road_after.jpg` | 城堡路面向远处。 |
| `rivervale_forest_*.jpg` | rivervale（`examples/scene-gate/forest.cameras.json`）：返程高视角、overview_day（高处）、盘子边缘（近层）、地平线、2 km 高俯视。 |
| `rivervale_forest_return_leg.coverage.jpg` | 返程高视角的覆盖分类图。 |
| `rivervale.gate.json` | 含 `forest_coverage`、`--forest-ablation` 分层成本与每层计数、构建报告（掩膜、物种、冠层颜色统计、密度环）。 |
| `castle-dragon-{before,after}.gate.json` | 追逐镜头的门禁报告。 |
| `snow-monastery.gate.json`、`monastery_*.jpg` | 雪山寺院针叶林。 |

复现：`logs/amax-render.sh <branch> scene-gate --world <world> [--cameras examples/scene-gate/forest.cameras.json] --forest-coverage [--forest-ablation --profile-cams ...] --out DIR`。
