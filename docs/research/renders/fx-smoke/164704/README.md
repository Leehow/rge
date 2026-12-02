# FX-SMOKE · 010–013 验证摘要

实测候选为干净的 `claude/fx-smoke-c1@42e940ced28c2f281b65b78b53ae9304dc1a5ee1`，主机 leehowpc（Windows 11）；GPU 用例使用 DX12、RTX 5080、驱动 621.40。此目录只保留诊断用审阅 JPEG、摘要和 [SHA-256](sha256.json)，不是展示验收或新基线。

| 请求 | 作业 ID | 退出码 | 实测 |
| --- | --- | ---: | --- |
| 010 默认构建 | `20261126-164725-44546-fx-smoke-c1-c35c2c` | 0 | `cargo build --locked -p agf-client -p agf-cli`；Cargo dev 23.09 s，merge = build 通过 |
| 011 CPU | `20261126-164725-44405-fx-smoke-c1-c35c2c` | 0 | `cargo test --offline --locked -p agf-core -p agf-assets -p agf-client -p agf-render --lib ambient_particle -- --nocapture`；5 过、0 失败、0 忽略、392 过滤 |
| 012 GPU | `20261126-164725-44406-fx-smoke-c1-c35c2c` | 0 | `cargo test --offline --locked -p agf-render --features gpu-tests,shader-hot --test ambient_particles_gpu ambient_particles_hot_equals_cold -- --ignored --nocapture`；1 过、0 失败、0 忽略，测试 53.52 s |
| 013 固定像素对照 | `20261126-164725-44473-fx-smoke-c1-c35c2c` | 0 | Desk `pixel-baseline` 比较完成；相对 `15486f47` 的零像素门禁 **未通过（0/8）** |

011 按 crate 为 assets 1、client 1、core 2、render 1，覆盖 opt-in 世界 Schema、预热和草风向、系统预算与固定步进，以及粒子 WGSL 的热冷源码字节一致、Naga 解析与校验。012 在 160×96、4×MSAA 离屏读回中，烟被不透明墙完全挡住时全帧差为 **0 px**；墙前交界的中心红通道为 **83 / 108 / 163**（无烟／软边／硬边）；修改 WGSL 确实改变像素，热编辑和冷启动的帧差为 **0 px**。此测试没有输出图像。

## 013 · 两世界八机位，默认关烟

1280×720、4×MSAA、解码 PNG RGB，未以 JPEG 计算。每格为「变动像素 / 最大通道差 / 全帧逐通道平均差（0–255）」；右列是用同样定义在既有 PNG 上本地复核的结果。两世界都不声明粒子配置。

| 世界／机位 | 候选 vs 固定基线 `15486f47` | 未加烟 C1 `835994c4` vs 固定基线 | 候选 vs 未加烟 C1 |
| --- | ---: | ---: | ---: |
| rivervale / concept_castle | 840296 / 183 / 10.41687 | 840287 / 183 / 10.41713 | 2330 / 4 / 0.00320 |
| rivervale / road_approach | 740133 / 201 / 14.67773 | 740151 / 201 / 14.67693 | 905 / 5 / 0.00137 |
| rivervale / aerial_three_quarter | 737910 / 140 / 8.81326 | 737875 / 140 / 8.81279 | 1674 / 36 / 0.00142 |
| rivervale / dragon_orbit | 744641 / 182 / 10.79259 | 744641 / 182 / 10.79651 | 4326 / 5 / 0.00801 |
| castle-dragon / castle_road | 916795 / 197 / 41.38501 | 916795 / 197 / 41.38222 | 3275 / 4 / 0.00399 |
| castle-dragon / dragon_orbit | 881312 / 196 / 34.71525 | 881309 / 196 / 34.71526 | 518 / 24 / 0.00031 |
| castle-dragon / dragon_chase | 878459 / 238 / 28.87751 | 878410 / 238 / 28.87349 | 15668 / 46 / 0.02348 |
| castle-dragon / road_lookup | 908772 / 197 / 37.35146 | 908772 / 197 / 37.34934 | 2599 / 4 / 0.00313 |

未加烟 C1 的两次采集（`20261126-153130-42253-integ-c1-pix0-cd4e27`、`20261126-140520-60066-integ-c1-pix`）有相同的干净引擎提交、leehowpc／DX12、卡与驱动、相同机位和分辨率，且两次八张 PNG 的 SHA-256 逐一相同。大幅偏离旧基线在加入烟之前就已出现；不能把它算给烟雾切片。

C1 与 013 的两份 `gate.json` 都显示，门口散布的 `prop:bucket` 候选从仅 `scan-bucket` 变为 `wooden_bucket_02` 加 `scan-bucket`；这是输入资产不一致的实证，不表示剩余像素的原因已经隔离。另查无烟但带默认关闭风场的兄弟分支 `1a96946a`（FX-WIND 005，作业 `20261126-155433-5202-fx-wind-c1-4dbe15`）：和 013 有 6 个机位 PNG 字节相同，仅 rivervale 的 aerial_three_quarter / dragon_orbit 各差 2 / 1 px，最大 7 / 10。它不是未改引擎的同资产对照，不能替代零差门禁。013 自身仍有树角色（例如 `tree:birch`）回退记录；这些图片仅用于诊断固定像素门禁失败，不能作为无回退的展示证据。

## 已目检的审阅图

[八机位对照板](comparison.jpg)（1960×1320，JPEG q88）：每个机位左为 `15486f47`，右为 `42e940ce`，主机和后端已标注。两版主要可见差在城堡轮廓、岩基和林地色调，不是开烟/关烟画面。以下候选 JPEG 均为 1280×720；没有改变原 PNG。

| 候选图 | 目检 |
| --- | --- |
| [rivervale / concept_castle](rivervale-concept_castle.jpg) | 主堡与左右塔大体可见，右侧前景斜坡遮住部分坡脚，画面底部没有明显的地图外切边。 |
| [rivervale / road_approach](rivervale-road_approach.jpg) | 城堡位于左下，路堑斜坡和前景树遮住下半部；底右是近景土坡，不是清晰的全堡展示构图。 |
| [rivervale / aerial_three_quarter](rivervale-aerial_three_quarter.jpg) | 鸟瞰下城堡、林地与河道完整可读，前景不遮主体，底边没有明显地形切面。 |
| [rivervale / dragon_orbit](rivervale-dragon_orbit.jpg) | 城堡在底部，塔顶清楚、城堡下部出框；无遮挡的远侧林地占画面大半。 |
| [castle-dragon / castle_road](castle-dragon-castle_road.jpg) | 近景外墙和圆塔正对镜头，上缘切去部分主堡，底部可见裸岩及其网格状表面。 |
| [castle-dragon / dragon_orbit](castle-dragon-dragon_orbit.jpg) | 塔群和外墙近景清楚，主堡上部被构图裁掉，右侧屋顶入画，底部主要是墙基。 |
| [castle-dragon / dragon_chase](castle-dragon-dragon_chase.jpg) | 高位俯视内院和塔群，前景城墙挡住部分下层，主塔顶出框，底部是墙基和植被。 |
| [castle-dragon / road_lookup](castle-dragon-road_lookup.jpg) | 仰看城堡正面、塔顶和旗帜，右侧塔部分出框，底部裸岩与网格状岩基明显。 |

原始候选 PNG 与两份 `gate.json` 留在 leehowpc 的作业工作树输出 `runs/fx-smoke-013-pixel-baseline/` 及 desk 拉回目录（见 013 回执）；未把原图或原始 JSON 带入 Git。未提交或接受任何基线变更。

下一步：由 INTEG 在其干净的 `claude/realism-2-castle-stack@835994c4` 上，按 013 的资产集合（含锁定的 `wooden_bucket_02`）和同一 leehowpc/DX12 参数补一份 `pixel-baseline`，再以八张无损 PNG 逐帧对照 013。旧基线变动是否接受由 INTEG 单独决定。正式 480p 仍在等待 C1 兼容的 showcase 场景；本项不发 480p 或 4K。
