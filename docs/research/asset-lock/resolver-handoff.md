# Asset Lock · 解析入口与兼容移除票

- 项目锁定包只经 `agf_assets::project_assets::ProjectAssets::open` 解析。冷构建使用打开的包；热重载监听该结果中的包文件与 `pack_manifest_watches`，不自行搜索目录。锁定包的引用或清单 SHA-256 不匹配时，即使包仓库里有同名包也不会替换它。
- 贴花图集只经 `agf_assets::surface::resolve_atlas_path` 选择：世界显式路径 → `AGF_DECAL_ATLAS` → 项目资产根的 `packs/d1-surface-decals/decals/atlas.json` → 旧 `tools_root/assets/decals/atlas.json`。选中项目包时同时返回它的 `pbr/`。进入旧路径分支会输出诊断；图集缺失时客户端仍按既有行为记录 `not_run`。D1 后续接入该入口并删除自己的目录扫描，FX River B 使用同一入口；本工单不改这两条下游车道。
- **移除票 ASSET-LOCK-REMOVE-LEGACY-DECAL-ROOT**：D1 接入统一解析器、FX River B 接入完成，且 desk 首次确认目标机和打包布局都能从项目贴花包或显式路径加载图集、不再依赖旧路径后，由 D1/asset-lock 接续删除 `tools_root/assets/decals` 分支及其诊断。届时缺图集应直接报告安装位置；保留 pack-free 的无贴花路径，不改变像素基线。
