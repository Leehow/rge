# 补缺资产来源可行性（2026-11-24）

范围：整栋中世纪木构/茅草屋、城堡/城墙、推车、风车、成树。CC0 库补不了这些（见 `world-requirements-2026-11-24.md` R-6：CC0 扫描树 0.5–1 GB 一棵，超预算）。本文只做调研，没有安装、注册、下载或调用任何服务。凡是我不确定的，标"需核实"。

## 现有导入路径能接什么

- 只读 glTF/GLB（`gltf` crate，`model.rs`）：三角形图元，不带 morph target；外部 .bin 和贴图通过 manifest 解析；缺切线时自动生成；支持 `KHR_materials_unlit`、`KHR_materials_specular`；支持按根节点名选件（`pieces`）。
- `model_library.rs` 的 manifest（`rge-model-library/0.1`）强制 `license == "CC0-1.0"`，每个文件 SHA-256 锁定，记录来源 URL、作者、尺寸、面数、标签、`extensions_used`。
- 已有 `ground_mesh`（落地）、`mark_foliage`、`merge_alpha`（alpha 遮罩合并）。
- 缺的：FBX/OBJ 导入、自动 LOD/impostor、尺度归一化（现在只读 `dimensions_m`）、非 CC0 许可字段、来源溯源字段（模型名/版本/prompt/seed）。这些在下面每一项里按需列出。

## 1. 本地开源生成（用户的 NVIDIA 机器：amax / leehow-pc，不用本机 Mac）

- 做法：图像生成（SDXL/FLUX 类）出参考图和贴图，再用图生 3D（TripoSR、Hunyuan3D 2.x、TRELLIS 等开源模型）出网格。具体版本和权重许可需核实。
- 质量预期：道具（推车、草捆、麻袋、石阶）可用但偏软，需要手修；整栋房屋、城墙：形体大致对，但屋面、梁架、门窗结构不可靠，UV 通常是烘焙的图集，贴图分辨率低、带光照烘焙。不要期待可直接当主角（hero）资产。
- 显存/吞吐（粗估，需核实）：图生 3D 形状 8–16 GB，带纹理 16–24 GB；leehow-pc（RTX 5080，16 GB）能跑多数，amax 更宽裕。单件几十秒到几分钟，可批量挑选。
- 许可：权重许可各不相同，有的限制地域或超大规模商用（需核实 Hunyuan3D、TRELLIS、FLUX 的具体条款）；输出归属一般归使用者，但许可条款里常有限制，入库前逐模型读。
- 导入需要：输出是 GLB/OBJ，网格通常是密三角面、无干净拓扑，需要减面（decimate）+ 重烘焙法线/PBR；要加 `generator`/model/seed/prompt 字段；许可字段要放宽到 manifest 的"允许列表"而不是只认 CC0。
- 风险：许可不清、质量不稳、重复性依赖 seed；整栋建筑做不好。

## 2. 付费文/图生 3D API

- 例子（仅示意，条款需核实）：Meshy、Tripo、Rodin（Hyper3D）等。
- 质量：道具/单体物件最好；整栋建筑同样偏弱，常有屋顶/墙面糊在一起的问题；PBR 贴图可导出，部分提供四边面重拓扑和 UV，但质量参差。
- 费用模型：按生成次数/积分计费，单件通常几美元以内，批量几十件在可承受范围（具体价格需核实）；有的订阅档才给商用许可。
- 许可：商用权通常取决于套餐；是否允许把输出放进开源/公开仓库再分发需核实，这是关键限制。
- 导入需要：GLB 即可，与方案 1 相同的减面/LOD/尺度归一化；manifest 增加 `provider`、`plan`、`prompt`、`generated_at`、`terms_url`/条款快照。
- 风险：服务条款变化、账号/付费需要用户决定、输出不可复现；仓库再分发许可是最大不确定项。

## 3. 购买资产包

- 来源：Sketchfab、Fab（原 Unreal/Quixel 市场）、CGTrader、TurboSquid、itch.io、Synty 一类低多边形包。有现成的中世纪木构屋、风车、城墙、推车，质量远高于生成。
- 许可：多数商用许可允许"嵌入产品"，但**禁止原始文件再分发**（把素材放进公开 repo 通常违规）；个别（如部分 CC-BY、CC0 的 itch.io 包）允许。引擎若只发布渲染结果、素材不入公开仓库，则可行；入库方式（私有 repo/Git LFS/不入库）需核实并由所有者定。
- 格式：FBX/OBJ 居多，也有 GLB；需要 FBX→GLB 离线转换（Blender 脚本，非运行时）；Fab/Quixel 的部分条款还限制用于第三方引擎（需核实）。
- 导入需要：转换脚本、贴图重打包（ORM → 引擎的 PBR 布局）、尺度归一化、LOD；manifest 加 `license_type`、`purchase_receipt_ref`、`redistributable: false`，并让导入器对非可再分发资产拒绝入公开仓库。
- 风险：许可是否允许 repo 入库；风格不统一；一次性成本。

## 4. 扫描 trim sheet 模块化套件（引擎生成器拼装）

- 做法：从 CC0 扫描（Poly Haven / ambientCG）取横梁木、灰泥、石基、茅草等 PBR，做成 trim sheet 和 tiling 材质；墙段、梁、柱、屋面、茅草檐口等模块由 `mesh_gen`/`village_gen` 拼成整栋；茅草用卡片+厚度壳。
- 工作量：最大——要做模块库、接缝规则、屋面几何、柱梁节点、UV 布局。但一次做好，之后所有房屋、城墙、风车塔身都能复用。
- 质量上限：取决于模块细节（倒角、梁头、檐口、不规则程度）；做得好可以到 hero 级近景，因为贴图是真扫描；上限不依赖生成模型的随机性。
- 契合度：最符合 engine-first 原则（资产来自程序化+真扫描，哈希锁定、CC0 干净、可复现）。
- 导入需要：几乎不需要新格式；需要 trim sheet 的 manifest 条目（`trim_sheet` 类型、UV 条带坐标、世界尺度 `texel_density`）和 LOD（模块天然可合批）；不涉及再分发问题。
- 风险：人力大、需要美术判断；仍需 3D 道具（推车、风车翼）补充。

## 对比一览

| | 整栋建筑 | 小道具 | 许可/再分发 | 成本 | 可复现 |
|---|---|---|---|---|---|
| 1 本地生成 | 弱 | 中 | 需逐模型核实 | GPU 时间 | seed 可复现 |
| 2 付费 API | 弱 | 中到好 | 需核实仓库再分发 | 按量付费 | 不可复现 |
| 3 购买资产包 | 强 | 强 | 常禁再分发 | 一次性 | 是 |
| 4 trim 套件 | 中到强（有上限） | 弱 | 干净（CC0） | 人力 | 是 |

## 推荐顺序

1. 整栋/大件（房屋、城墙、风车）走方案 4 为主线，必要时用方案 3 买一套**许可明确**的包做对照/参考，不进公开仓库。
2. 小道具（推车、草捆、麻袋、石阶）走方案 1（本地生成+手修），因为零成本、无外部账号；质量不够再用方案 2 单件补。
3. 树继续用生成器；贴图/参考图用本地图像生成。

三行建议：
- 主线做 trim sheet 模块套件（方案 4），符合 engine-first 且许可干净。
- 道具用本地 NVIDIA 机生成+减面（方案 1），付费 API 仅作补充，购买包仅作参考或私有使用。
- 先用 2–3 件样例（一栋木构屋、一辆推车）跑完整导入链路再扩量。

## 所有者需要决定

1. 仓库是否公开/可再分发？这决定方案 2、3 能否入库，以及 manifest 是否放宽到"非 CC0 但可用"。
2. 是否接受非 CC0 许可进库（若接受：新增 `license_type`/`redistributable` 字段，放宽 `load_manifest` 的 CC0 检查）。
3. 是否授权付费（API 订阅/资产购买）和注册账号；预算上限。
4. 是否在 amax/leehow-pc 上部署开源生成模型（需下载权重，受 tomo3d 流量规则约束，须先确认流量批次）。
5. 是否批准新增 FBX/OBJ 离线转换脚本和自动 LOD/impostor 工具（建议只做离线，运行时仍只读 GLB）。


## Decision (owner, 2026-11-24 23:49Z)

"先不引入，继续现有做法": no external generation services, paid APIs, purchased packs or locally deployed generation models for now; CC0 only in the repo. Offline, local, scriptable, licence-clean format conversion and LOD tooling is allowed if recorded in docs/07. Silhouette work continues with engine generators: P-7 modular building kits from scanned trim, P-8 procedural trees (see world-requirements-2026-11-24.md).
