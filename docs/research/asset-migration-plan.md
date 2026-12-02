# A-MIGRATE 计划：第三方资产迁出引擎树（ADR-023）

状态：计划（2026-11-25），实施待 P-7b、P-3b 变基到当前 `claude/realism-2` 之后，单独分支 `claude/asset-migrate`。

## 原则
引擎树只保留代码、Schema、工具和自制测试夹具；不维护现成来源推荐清单（agent 自行查找，所有者 2026-11-25 04:53Z）。第三方资产（扫描材质、模型、图集、生成资产）属于使用它的项目，由项目锁文件描述、按需拉取。哈希不变，渲染不变；不改写 git 历史、不强推（旧提交仍含这些文件；是否清理历史是所有者另行决定的事）。

## 迁出去向：资产包（ADR-024）
迁出的扫描材质与模型不只是散落在缓存里，而是打成资产包 `base-surfaces-props`（`agf-pack/0.1`）；A-LIB 处理好的扫描树与地被进 `vegetation` 包，套件材质与通过闸门的生成资产进 `medieval-village` 包。rivervale 与雪山寺院示例项目的锁文件写 `pack:<id>@<版本>` 引用它们。包暂存在 `code2-support/rge/packs/`，不进 git、不发布；公开托管需所有者另建仓库。引擎仓库只留包格式、构建、加载与校验工具。

## 迁出清单（约 122 MB）
| 路径 | 内容 | 体积 | 去向 |
|---|---|---|---|
| `assets/pbr/*`（18 套：bark、castle_stone、cliff、cobble、forest_floor、grass、grass_strands、grass_weeds、hessian、leaves_autumn、leaves_summer、linen、needles、plaster、roof_slate、shore、thatch、timber） | ambientCG / Poly Haven CC0 扫描 | 53 MB | rivervale、snow-monastery 项目锁文件 + 机器缓存 |
| `assets/models/*`（25 个：boulder_01 … wooden_ladder） | Poly Haven CC0 glTF + 1k 贴图 | 69 MB | 同上 |
| `assets/pbr/manifest.json`、`assets/models/manifest.json`、`sources.json` | 清单 | <0.1 MB | 转为示例项目锁文件（来源 URL 只作为该项目的出处记录，不是引擎推荐） |

## 保留在引擎树
- `assets/fonts/`（DroidSansFallbackFull，Apache-2.0，UI 引擎的 CJK 回退字体，运行时依赖，NOTICE 随附）。
- `assets/icons/`（自制应用图标）。
- `assets/kits/`（自写的套件数据，非第三方资产）。
- `assets/props/manifest.json` 里的**配方**条目（自写）；其中引用扫描模型的条目改为按角色/标签解析，扫描件来自项目资产库。

## 代码与路径
- `pbr_library::default_dir`、`model_library::default_dir`、`props.rs` 的默认目录：从 `tools_root()/assets/...` 改为“项目资产库（项目根 `.assets/` 或 `AGF_ASSET_CACHE`，默认 `~/Library/Caches/agf/assets`）”，环境变量 `AGF_PBR_LIBRARY`、`AGF_MODEL_LIBRARY` 继续可用。
- 解析顺序与策略文件沿用 A-LIB（`claude/asset-library`）的设计；A-MIGRATE 在 A-LIB 合入后落地，复用其 `agf assets fetch` 与锁文件。
- `tools/fetch_pbr_assets.py`、`fetch_model_assets.py`、`lock_props.py` 合并进 `agf assets fetch`（或保留为它调用的后端），目标目录参数化。

## 测试影响
| 测试 | 现状 | 迁移后 |
|---|---|---|
| `pbr_library::manifest_hashes_lock_every_file_when_library_is_present` | 已是“库存在才跑” | 改为对自制 2×2 夹具集跑；另加“项目锁文件 + 缓存存在时校验”集成测试（无缓存时 not_run 并写明） |
| `pbr_library::tampered_bytes_are_rejected` | 自制字节 | 不变 |
| `model_library::every_model_file_is_hash_locked_cc0_and_verifies` | 依赖 25 个模型 | 改为自制小 glTF 夹具（程序化写出的立方体 + 贴图）；真实库校验移到 `agf assets verify --project` |
| `model_library::scanned_models_import_grounded_with_real_scale` | 依赖 wine_barrel 尺寸 | 用自制夹具验证落地/尺度逻辑；真实尺寸核对移到项目验证 |
| `props::every_prop_is_hash_locked_and_builds_within_its_footprint`、`tag_rules_prefer_scans…` | 依赖模型库 | 配方部分照跑；扫描件部分改为夹具库 |
| `world_scatter`、`kit_sheet`、`tree_species`、`village_trees`、`scanned_materials` | 运行时读默认库 | 库缺失时走程序化回退（已有 `AGF_PBR_LIBRARY=off` 路径），测试断言回退与诊断 |
| GPU 像素测试 / 基线 | 不读扫描库（需核实） | 不变；若有依赖改夹具 |
| `scene-gate`、`tools/verify_local.sh` | 读默认库 | 先 `agf assets fetch --project examples/worlds/rivervale` 到缓存（显示体积，已拉取则跳过），报告写明来源与是否联网 |

## 验收
- 引擎树 `assets/` 不再含第三方载荷；`git ls-files assets` 只剩字体、图标、套件、配方清单。
- 无网络、无缓存时 `cargo test --locked --workspace` 与 gpu-tests 通过（夹具 + 回退）。
- 有缓存时三个英雄镜头与迁移前逐像素一致（或在同一二进制重跑噪声内），哈希逐一相同。
- 文档：docs/04、05、12 §7、ADR-023、Antigravity 交接规则。
