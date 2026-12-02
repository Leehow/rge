# Asset Lock · INTEG 解析器切片

基线：`81f81740`，候选分支：`claude/integ-asset-lock`。只移植下列解析器改动，不合并或 cherry-pick 资产车道／showcase 分支。

## 来源与适配

| 来源 | 纳入内容与基线适配 |
| --- | --- |
| `99ed7b59` | 保留以项目资产目录解析相对包路径的前置逻辑、覆盖默认／覆盖根与哈希失败的 Rust 测试、示例植被包的相对 `from`／`path`。不带入独立 Python 仓库扫描工具；它不参与引擎解析。 |
| `c03201e7` | 保留项目贴花包、包作用域 PBR 清单与基础库的混合读取、哈希校验及夹具测试；客户端将已打开的项目资产传给世界表面构建并区分图集缓存键。基线已具备接受文件路径的 PBR 清单加载器；将这个共享的内部函数沿用最终源版名称 `read_manifest`，保留基线的公开 `load_manifest_file`，不增加第二套加载器。`world_builder.rs` 只调整基线 `build_world_in_with_gen` 中的表面调用，不移植源分支的世界生成实现。 |
| `0ab1f31d` | 保留锁 0.2、旧锁 0.1 与既有包的兼容、解析器提供的热重载监听路径、图集统一选择与旧路径诊断、Blender provenance 写入兼容，以及源测试。项目解析器按最终源版落地；基线已有的 `Lockfile.sets` 和 `demo_only: false` 原样保留，基线旧的相对路径回退测试按源版替换为带旧版清单的机器本地路径夹具，并验证新版/相对锁不回退。`world_hot.rs` 只应用源提交的三个解析相关差分，保留基线的其他 diff 分类和回归测试。项目锁 Schema 之外无版本轴改动。 |

对照 [Rust Path 的 `has_root`、`join` 语义](https://doc.rust-lang.org/std/path/struct.Path.html#method.has_root)，此处保留源版的 Windows 根相对路径规则，不改成仅接受绝对路径。机器本地锁只有在旧版且清单缺失时才可回退；引用或清单哈希不匹配不回退。贴花优先级和后续移除条件见[解析器交接](resolver-handoff.md)。

## 不纳入

- `678140eb` 的 Rivervale 柳树策略、`2bd5617e` 的七项程序化散布策略均不是解析器依赖，不移植。没有新增世界或变更世界策略。
- `735c72c9` 的源车道实测记录和三笔源提交的历史进度段落不移植，避免把其他提交的证据归给本候选。
- 不修改资产二进制、私有包、依赖、基线或 D1 / FX River B 下游车道。示例锁只改已有植被包的两个路径字段与锁版本，不改包引用、哈希或大小。

## 验证边界

### leehowpc 回执：2026-11-29

实际验证对象为干净候选 `268b55b86ec6c5c7c046c54be4839cf4e55508e7`（Git tree `d596812b2fadf52ffa63746d925e172a7267985e`），Windows 11 / `dev-opt`。三个请求、六个子作业全部退出 0：

| 请求 | 命令或测试筛选 | 作业 ID | 实测 |
| --- | --- | --- | --- |
| 001 | `cargo build --locked -p agf-client -p agf-cli --profile dev-opt` | `20261129-054917-92325-integ-asset-lock-210901` | 通过；Cargo 输出 44.10 s（不含排队） |
| 002 | `agf-assets --lib project_assets` | `20261129-054916-92098-integ-asset-lock-210901` | 6 通过 |
| 002 | `agf-assets --lib asset_pack` | `20261129-055301-81052-integ-asset-lock-210901` | 3 通过 |
| 002 | `agf-assets --lib surface` | `20261129-060334-21863-integ-asset-lock-210901` | 10 通过 |
| 003 | `agf-client --lib world_assets` | `20261129-054916-92110-integ-asset-lock-210901` | 4 通过 |
| 003 | `agf-client --lib missing_locked_asset_pack_watch_uses_resolved_asset_root` | `20261129-055925-24973-integ-asset-lock-210901` | 1 通过 |

五组测试共 24 个不同的测试名，0 失败、0 ignored。请求、回执、日志和运行记录的 [SHA-256 清单](integ-268b55b8-sha256.tsv) 以支持目录的 `logs/` 为路径根。

- 示例锁测试检查了锁内的元数据，但 `picke_dirty_01`、`rusted_spade_01`、`wooden_broom`、`wooden_bucket_02`、`wooden_lantern_01`、`wooden_stool_02` 的实际文件未安装，逐文件读取和校验为 `not_run`。
- 图集选路与包内哈希夹具通过；安装态测试走了旧路径回退，日志无 `atlas layer` 输出，不能证明真实安装图集已构建。三个请求都是 CPU 构建／测试，没有 GPU 作业、渲染输出或可缩图的前后对照。
- 正式 INTEG 四门禁和适用的 digest 仍由值班台在协调员评审后执行；本记录不代表正式门禁通过或已合入。

### 实装资产回执：installed-pack-113000

leehowpc 的三个 `dev-opt` 作业在干净候选 `b8ea38ab757e0060c4e35ee4208b2bafb9bc1be5` 上执行，均退出 0；项目资产根由 `AGF_PROJECT_ASSETS` 指向 PC 实装库，场景作业清空了 `AGF_DECAL_ATLAS`，未显式指定图集。

| 检查 | 作业 ID | 决定性输出 |
| --- | --- | --- |
| `agf-client --lib world_assets` | `20261129-064728-6077-integ-asset-lock-210901` | `1-world_assets.log:23`：`test result: ok. 4 passed; 0 failed`。 |
| `agf-assets --lib surface` | `20261129-064934-52447-integ-asset-lock-210901` | `2-surface.log:50–57,66`：`installed_atlas_parses_and_builds_when_present ... atlas layer damp_band`，其后还有 `damp_green`、`damp_rise`、`drip_a`、`drip_b`、`grime`、`mud`、`wear`；`test result: ok. 10 passed; 0 failed`。 |
| Rivervale `scene-gate --only hero_castle`（RTX 5080 / DX12） | `20261129-065325-38542-integ-asset-lock-210901` | `3-scene-gate.log:1766–1778,2247,6289–6304` 与 `pull/gate.json`：`"ref": "pack:vegetation@0.1.0"`，项目根下 `packs/vegetation-0.1.0` 含 23 项，`missing` 和 `pack_problems` 为空；`"source": "shore-pine <- imported pine_tree_01"`；图集来自项目根下 `packs/d1-surface-decals/decals/atlas.json`，8 层，`"decals": 1377`。 |

唯一的 `falling back to legacy` 出自 `2-surface.log:48` 的临时夹具 `default_atlas_prefers_explicit_then_project_pack_then_legacy`，不是实装路径。场景中的程序化角色提示不是锁包缺件。Desk 12:01Z 复核确认实装选路条件已满足；单机位结果不替代新提交上的四项 INTEG 门禁或世界 digest。

原始证据路径以支持目录的 `logs/` 为根；只归档引用及 SHA-256，不提交原始日志或渲染产物：

```text
76547b3ef1bebae2ead636509a69ba300d5fcff7e619a4007449c86918f16b8f  desk/lanes/ASSET-LOCK-INTEG/installed-pack-113000.receipt.md
6736b79e2b8e1705394cf636c69cb5b6d79609408d12e9bfbce143595d2ff5cd  desk/lanes/ASSET-LOCK-INTEG/installed-pack-113000/1-world_assets.log
fa5f4787cd7075a197ad057cf8e4865cb9a09d155151e6729884a1730170febe  desk/lanes/ASSET-LOCK-INTEG/installed-pack-113000/2-surface.log
c19f432da681c803f36f218edad394e8c4548024f04024a4da32888c5e2ea61a  desk/lanes/ASSET-LOCK-INTEG/installed-pack-113000/3-scene-gate.log
d21ebe1cb69944e8fb91e32d60cf3b7cd8cfbcb3773ef86004b81aa509bfc572  desk/lanes/ASSET-LOCK-INTEG/installed-pack-113000/pull/gate.json
```

## NEW-WORLDS
