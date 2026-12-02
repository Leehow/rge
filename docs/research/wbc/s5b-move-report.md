# WBC s5b：移动与合并审计

审计基准 `cc8101c9`；候选树 `a6adb524`。以下是 **Git 源码审计**，不是 Windows 构建、测试或像素门禁结果。切片没有被证明是纯文本移动：找到了对计时/错误路径、源码 API 和序列化能力的变化；另有来自上游而非 WBC 的旗布风摆与生成诊断。

## 口径

从 `git log --no-merges --format='%h %s' cc8101c9..a6adb524 -- crates` 取清单，排除 desk 的回滚（`903b3278` 改引擎、`a6adb524` 只改文档）。原始覆盖率提交 `d1492d1b` 仍出现在历史清单，单独标示，不计作当前候选功能。每个提交执行：

```sh
git show -M --stat <commit> -- crates Cargo.toml Cargo.lock
git show -M --color=always --color-moved=zebra --color-moved-ws=allow-indentation-change <commit> -- crates Cargo.toml Cargo.lock
```

总量与既有 [s5-integ](s5-integ.md) 表一致。Git 的 zebra 是文本启发式，不是配对或语义证明：同一行可在多处出现，短移动或改了换行的表达式也可能不着色；因此保留新增、删除各自的账，不用两侧最小值伪造匹配数。整文件无内容差异的重命名不贡献 +/− 行。表和附录用以下类别：**径** = 导入、重导出或限定路径，**见** = 可见性，**接** = crate/module、Cargo 和 lint policy 接线，**Lint** = 为 lint/编译调整的改写（不保证 API 等价），**名** = 重命名，**文** = 注释、空行、等价排版/结构行，**测** = 测试及其 fixture，**新** = 新增或替换的生产逻辑、接口和 derive（不等于全新算法）。同时改名和可见性时记为 **见/名**。

| 提交 | Git 总量 | zebra 移动 | 未着色分类 |
| --- | ---: | ---: | --- |
| `043bc044` | +268/−78 | +76/−75 | 径 +9/−0；接 +101/−2；文 +19/−0；测 +62/−0；见 +1/−1 |
| `1adee67d` | +2247/−1525 | +1435/−1429 | 名 +4/−5；径 +53/−7；接 +212/−0；文 +99/−11；新 +207/−61；测 +227/−4；见 +10/−8 |
| `fa1c2239` | +3/−3 | +0/−0 | 名 +3/−3 |
| `0794604a` | +1/−2 | +0/−0 | 径 +0/−1；测 +1/−1 |
| `4c757885` | +8408/−7885 | +7875/−7840 | 径 +29/−6；接 +112/−0；文 +54/−1；新 +101/−34；测 +237/−4 |
| `54e232ef` | +1/−1 | +0/−0 | Lint +1/−1 |
| `f182be3f` | +88/−55 | +4/−4 | Lint +81/−48；文 +2/−2；测 +1/−1 |
| `f308354a` | +1282/−906 | +860/−845 | Lint +49/−38；径 +23/−2；接 +105/−0；文 +70/−12；新 +51/−7；测 +124/−2 |
| `3ef3bb7a` | +4/−3 | +0/−0 | 径 +1/−0；新 +3/−3 |
| `2491f7e3` | +831/−582 | +562/−559 | Lint +1/−1；名 +5/−6；径 +20/−9；接 +105/−0；文 +34/−4；新 +14/−1；测 +88/−2；见/名 +2/−0 |
| `12990063` | +5/−2 | +0/−0 | Lint +3/−2；文 +2/−0 |
| `d1492d1b` | +223/−36 | +0/−0 | 文 +17/−6；新 +154/−30；测 +52/−0 |
| `50973d65` | +4/−4 | +0/−0 | Lint +2/−2；测 +2/−2 |
| `1167080f` | +2/−2 | +0/−0 | 径 +2/−2 |

## 按提交核对行为

下列行号针对所属提交的树；注明父提交时针对该父树。附录列出每条未着色差异，也保留了与运行语义无关的行。

- **`043bc044` — geom。** `agf-core/src/{mesh,animation}.rs` 是内容零差异的重命名。`agf-geom/src/heightfield.rs:17` 的 `at` 改为公有，兼容路径因此也能调用；索引公式没有改变。`heightfield.rs:47–59` 的 SHA256 输入/顺序/hex 不变，短 `hex` helper 是复制，不是缓存键变化。新增依赖和重导出、并行确定性测试不是产品算法。
- **`1adee67d` — ground/terrain。** `agf-wb-ground/src/patch.rs:17–92` 把函数指针换成序列化的 patch kind 和数据：仍只接受同一 source、同一 WORLD_HALF 边界、严格 `inside_distance > 0`；保留 relief 相加与坐标换算。`agf-wb-ground/src/{noise.rs:33–41,relief.rs:3–6,rivervale.rs:197–204}` 合并/迁移等价 noise/smoothstep/relief 表达式，f64 (1e-9) 和 patch f32 (1e-6) 各自保留。`agf-wb-terrain/src/{stage.rs:13–120,water.rs:24–107}` 新增纯 stage/水面 DTO 与接线；stamp 阶段次序、patch 权重/下沉、远环接缝阈值和警告文本、近远水格 cell、排除矩形、顶点字段及索引顺序与父树 `agf-client/src/world_builder.rs:441–458,735–780,1174–1241` 对应。**计时口径变化**：报告顶层 `terrain_assembly_ms` 包含 relief stamp、patch blend、远环生成/拼接和水网格生成。它也出现在无远环的世界中，不含近场加载或后续水顶点格式转换。历史 `far_ring.generate_ms` 只计远环生成和拼接，两者不能直接比较。patch 合法性检查提前到 stamp 前：成功几何不因此变动，但非法输入不再先执行 stamp。水面先产生 CPU DTO 再映射到渲染顶点，多一次转换；不能从源码承诺性能等价。`agf-geom/src/heightfield.rs:4` 新增 Serde；不是更改现有 cache 编解码。另有 stage 及确定性测试、crate/策略接线。
- **`fa1c2239` — edition 2024。** `agf-wb-terrain/src/{lib.rs:10,15,stage.rs:5}` 将模块 `gen` 改名为 `terrain_gen`，同步移文件和引用；修复保留字导致的编译错误，生成函数没有改写。
- **`0794604a` — patch 测试/import。** `agf-client/src/world_builder.rs:2300` 断言仍核对同一个实际 mesh rect，改用 kind 的 getter；`agf-assets/src/terrain_gen.rs:21`（父树）移除未使用的 crate 内重导出。
- **`4c757885` — kit。** **+8,408/−7,885 = +523**。其中 zebra 着色净 +35（+7,875/−7,840；这是着色不平衡，不是 35 行新算法）；未着色净 +488：路径 +23、crate/Cargo/lint 配置 +112（含 69 行 `clippy.toml`）、文档与排版 +53、新 stage/生产接线/derive +67、测试与 fixture +233。测试主要是 stage 跨线程位一致性、Serde、LOD 球 fixture、旧 assets 测试仍可运行。生产接线 `agf-client/src/kit_buildings.rs:298–369` 改用新纯 stage；`agf-wb-kit/src/stage.rs:69–119` 从客户端迁出 mesh partition，同样的槽遍历、bounds、normal/tangent 缩放；`stage.rs:122–210` 保留 LOD、massing 不拆 glow、窗 spill 的排序/限量/点位/闪烁，客户端保持旧 spot 常量、绑定与缓存键。**可观察差别**：增加 Kit、form、style、可用材质集合的复制；glow/dark 构建提前到纹理绑定及 `assemble_ms` 取值前，改变计时范围和异常工作次序；`resolve` 错误现在也套上 assemble 上下文（旧 `kit_buildings.rs:360–362`）。`agf-wb-kit/src/{kit_build.rs:50,kit_build.rs:69,kit_mesh.rs:192}` 增加 Serde 能力，`kit_texel.rs:22` 也从仅 Serialize 新增 Deserialize（对应 derive 被 zebra 标成移动，故不占未着色小计）；`kit_frame.rs:689` 放宽测试 helper 可见性。IO/JSON Schema 检查仍留在 `agf-assets/src/kit.rs:14–33`；新 stage 调用的是已加载的 Kit，不把 Rust DTO 能力当成现有 JSON Schema 放宽。
- **`54e232ef` — 编译修复。** `agf-wb-kit/src/stage.rs:47` 去掉对非 Clone 的 `Mesh` 做无效推导；不动 glow 分支，但公开输出类型不提供 Clone。
- **`f182be3f` — kit Clippy。** `agf-wb-kit/src/kit.rs:519` 的 `Piece::Opening(Box<OpeningPiece>)` 改变 Rust 公开枚举构造 API、内存布局和分配；Serde Box 透明，不改字段及 tag。公开 `KitMesh::beam`（`kit_mesh.rs:459–470`）和 `thatch_ridge`（`kit_roof.rs:534–546`）把端点合成数组，调用顺序与值不变，但旧签名不再接受两个独立参数。其余 `kit_build.rs:261–280,632–749,1692–1702,1823–1839` 的标志重组、`kit_openings.rs:102–110` 的 UV 参数数组、`kit_masonry.rs:162–166` 的别名及分块循环不变更数值或遍历顺序；`as_chunks().0` 与 `chunks_exact` 都丢同一个余块。不能把整个提交描述成 API/性能无变化。
- **`f308354a` — scatter。** `agf-wb-scatter/src/scatter.rs:133–138,275–358` 用 Side 字段替换 tuple，合并 door 判定；+Z/+X/−Z/−X 顺序、total_cmp 决胜与 gap/reach 算式不变。候选种子 hash、yaw、variant、密度/间距默认值的短差异为换行。`agf-wb-scatter/src/stage.rs:18–22` 接替 `agf-client/src/world_builder.rs:1777–1778` 的严格正 inside-distance fallback；`stage.rs:27–77` 是新独立入口，显式前序 footprint 与排序后的拒绝计数，不是把玩家端每条规则改走该入口（玩家仍用 Scatterer）。`scatter.rs:24,32,58,109` 新增 Serde；原显式数据一致性测试外，加了跨线程测试。
- **`3ef3bb7a` — footprint Serde。** `agf-geom/src/footprint.rs:5,17,24` 在 BuildingAnchor、Obstacle、Polyline 上增加新 trait 实现，支持上一切片的输入编解码；现有碰撞代码、字段未改。
- **`2491f7e3` — impostor。** `agf-wb-impostor/src/raster.rs:27,175,482,497` 新增 settings Serde，把三索引分块实现换为等价 `as_chunks`，把 codec 公开并改名。缓存 IO、cache hit、重命名/写入回读仍位于 `agf-assets/src/impostor.rs:19–43`，不改变 bake version 或磁盘格式。`agf-wb-impostor/src/stage.rs:11–29` 新增纯入口，依序调用原 bake 与 key；不是新 raster 算法。测试 fixture 与确定性测试属单独增量。
- **`12990063` — impostor Clippy。** `agf-wb-impostor/src/raster.rs:304–305,316,386` 为相同 tuple 增加私有类型别名；生产类型、输出布局与调用不变。
- **`d1492d1b` — 确实改变视觉，已排除。** `agf-wb-impostor/src/raster.rs:24,158,272–284,329–336` 升 bake version 并改变覆盖 resolve；`agf-geom/src/mesh.rs` 增覆盖整形 helper；`agf-render/src/{mips.rs,models.rs}` 加 atlas 分视角 mip alpha coverage/上传调用，`agf-client/src/world_forest.rs` 加诊断。`903b3278` 的效果核验：拿 `7b8ba83d` blob 作为 ours、`d1492d1b` 作为基准、`d1492d1b^` 作为回退端，`git merge-file -p` 的四个无冲突结果（world_forest、mesh、mips、models）与候选 blob 字节相同；raster 三方与后续 lint 重叠，但候选 raster blob 与 `d1492d1b^` 字节相同。证据文档另由 `a6adb524` 回退。
- **`50973d65` — 覆盖率后续 Clippy。** `agf-wb-impostor/src/raster.rs:280,282,591,599` 的完整 RGBA8 四元组换成数组借用/迭代，忽略同一余块；触及的 coverage 方法及测试已一并回退，不是候选保留的改动。
- **`1167080f` — cloth 导入修复。** `agf-wb-kit/src/kit_mesh.rs:7,776` 改从已有依赖 `agf_geom::mesh` 导入 WindSway，继续赋 `HangingCloth`；解决合并引入的未声明 crate，不改 flags 和 UV。

## 两次合并的父树对照

对两次合并分别执行 `git show --cc <merge> -- crates`、`git diff <merge>^1 <merge> -- crates` 和 `git diff <merge>^2 <merge> -- crates`。另以 `git show --remerge-diff <merge> -- crates` 隔离从机械三方结果偏离的引擎文件。数字是上述父树对照的 `git diff --numstat`：

| 合并 | 父 1 → 合并 | 父 2 → 合并 | 非机械引擎处理 |
| --- | --- | --- | --- |
| `14f6a82f` | `33b87988`：68 文件，+14,229/−949 | `d59df814`：74 文件，+13,212/−11,009 | 下列三处 |
| `7b8ba83d` | `90e5af5e`：10 文件，+2,767/−53 | `cc8101c9`：74 文件，+13,212/−11,009 | 无。引擎 remerge-diff 为空；与 `git diff 7b8ba83d^1...7b8ba83d^2 -- crates` 的稳定 patch-id 相同。 |

`14f6a82f` 的三个 remerge 路径：

1. `agf-assets/src/kit_mesh.rs:1–5` 保留 WBC 重导出与 assets 原测试，不复活上游在旧路径的整份实现。
2. `agf-wb-kit/src/kit_mesh.rs:776,804–811` 把上游旗布 wind variant 和两面顶点的 `uv1` 写入搬到真实绘制实现。这相对 WBC 父树、在风场启用时确实影响旗布表现；相对上游父树是继承同一效果，不是引入另一份 WBC 风算法。合并本身的路径引用编译错误由 `1167080f` 修复。
3. `agf-client/src/world_builder.rs:343–362,1183` 保留 WBC ground kind/build 函数分离，同时用上游的 `build_rivervale_world_with_diagnostics`、传同一 diagnostics vector。该路径保留的是上游离线生成和诊断，非无语义的冲突清理。`agf-client/src/outdoor_world.rs` 引擎补丁属机械上游变化。

候选验收应比较 `cc8101c9` 的同机、同素材、同 profile 像素证据；本报告未执行该门禁。历史 `1167080f` 的通过不能充当 `a6adb524` 或后续弃用提交的验证。

## 未着色逐行索引

同一条目中的连续行压缩为区间；`+` 是提交树的行号，`−` 是第一父提交树的行号。每条未着色行恰好归入一个分类。

### `043bc044`

| 路径 | 未着色行号（分类：区间） |
| --- | --- |
| `Cargo.lock` | 接+: 25,93,105–113 |
| `Cargo.toml` | 接+: 14 |
| `crates/agf-assets/Cargo.toml` | 接+: 13 |
| `crates/agf-assets/src/scatter.rs` | 径+: 20；文+: 19 |
| `crates/agf-assets/src/terrain_gen.rs` | 径+: 21；文+: 20；见-: 369 |
| `crates/agf-core/Cargo.toml` | 接+: 10 |
| `crates/agf-core/src/lib.rs` | 径+: 230,234；接-: 229,233；文+: 229 |
| `crates/agf-geom/Cargo.toml` | 接+: 1–12 |
| `crates/agf-geom/clippy.toml` | 接+: 1–69 |
| `crates/agf-geom/src/footprint.rs` | 文+: 1–2 |
| `crates/agf-geom/src/heightfield.rs` | 径+: 2,57–58；文+: 1,10,16,59；见+: 17 |
| `crates/agf-geom/src/lib.rs` | 径+: 15–16；接+: 8,10–13,19；文+: 1–7,9,14,17；测+: 18,20–80 |

### `1adee67d`

| 路径 | 未着色行号（分类：区间） |
| --- | --- |
| `Cargo.lock` | 接+: 26–27,70–71,165–185 |
| `Cargo.toml` | 接+: 15–16 |
| `crates/agf-assets/Cargo.toml` | 接+: 14–15 |
| `crates/agf-assets/src/terrain_gen.rs` | 名-: 228–230；径+: 4,17–19,21；径-: 6,8；文+: 1–3,14,16,20；文-: 1,5,20,22；测+: 146；测-: 498,541–542,663；见-: 23,43 |
| `crates/agf-assets/src/world.rs` | 名-: 1563；径+: 718,1153；径-: 1322,1405–1406,1552；文+: 717,1152；文-: 1320 |
| `crates/agf-client/Cargo.toml` | 接+: 18–19 |
| `crates/agf-client/src/outdoor_world.rs` | 名-: 121；径+: 33–35,37；径-: 513；文+: 32,36；文-: 510–511,521；见-: 106,127,512,517 |
| `crates/agf-client/src/world_builder.rs` | 文+: 344；文-: 30,351,404；新+: 345,351–357,361–362,366–367,372,376,385,387,392,396–404,428,434,443–448,1085,1095,1097–1102,1111,1116–1128,1151,1745；新-: 352,354,360–370,374–377,383–384,387,400,411,416,420,441,464–465,483–484,735,742,754,1170,1177,1179,1186–1191,1199–1205,1208,1215–1216,1225,1230–1231,1235–1236,1240–1241,1264,1858；见-: 26,29 |
| `crates/agf-geom/src/heightfield.rs` | 新-: 4 |
| `crates/agf-wb-ground/Cargo.toml` | 接+: 1–16 |
| `crates/agf-wb-ground/clippy.toml` | 接+: 1–69 |
| `crates/agf-wb-ground/src/crag.rs` | 径+: 2；文+: 1,204 |
| `crates/agf-wb-ground/src/lib.rs` | 径+: 14–17；接+: 6,8–12,20；文+: 1–5,7,13,18；测+: 19,21–91 |
| `crates/agf-wb-ground/src/noise.rs` | 名+: 33,38；文+: 1–3,37；见+: 4,12 |
| `crates/agf-wb-ground/src/patch.rs` | 径+: 5–7；文+: 1–4,8,15–16,22,30,40–41,48–49,57,64,71,77–78,84；新+: 11,14,18–21,23–29,32–39,42–47,51–56,58,60–63,70,75–76,80–83,85–86,91–92；见+: 65,72 |
| `crates/agf-wb-ground/src/relief.rs` | 径+: 3–5,7,30,113–114,260；文+: 1–2,6,8,28,280 |
| `crates/agf-wb-ground/src/rivervale.rs` | 径+: 2–4,198；文+: 1,5,8,196；见+: 33,48,54,197,202 |
| `crates/agf-wb-terrain/Cargo.toml` | 接+: 1–14 |
| `crates/agf-wb-terrain/clippy.toml` | 接+: 1–69 |
| `crates/agf-wb-terrain/src/desc.rs` | 名+: 92–93；径+: 2；文+: 1,54,85,125,147 |
| `crates/agf-wb-terrain/src/gen.rs` | 径+: 6–9；文+: 1–2,10,331；测+: 332–351,377–378,457 |
| `crates/agf-wb-terrain/src/lib.rs` | 径+: 13–17,19–21,23；接+: 6,8–11,26；文+: 1–5,7,12,18,22,24；测+: 25,27–156 |
| `crates/agf-wb-terrain/src/stage.rs` | 径+: 3,5,8–10,13；文+: 1–2,7,11,32–33,52–53,58–59,63–65,73–74,83–85,116–117；新+: 4,6,34,41–46,55–57,60–62,67–72,76–82,86–103,106,113–115,118–120 |
| `crates/agf-wb-terrain/src/water.rs` | 径+: 2–3；文+: 1,4–5,14,20,70；新+: 6–13,15–19,31,43,71–78,81–91,95–107；见+: 24 |

### `fa1c2239`

| 路径 | 未着色行号（分类：区间） |
| --- | --- |
| `crates/agf-wb-terrain/src/lib.rs` | 名+: 10,15；名-: 9,15 |
| `crates/agf-wb-terrain/src/stage.rs` | 名+: 5；名-: 5 |

### `0794604a`

| 路径 | 未着色行号（分类：区间） |
| --- | --- |
| `crates/agf-assets/src/terrain_gen.rs` | 径-: 21 |
| `crates/agf-client/src/world_builder.rs` | 测+: 2300；测-: 2300 |

### `4c757885`

| 路径 | 未着色行号（分类：区间） |
| --- | --- |
| `Cargo.lock` | 接+: 27,72,177–187 |
| `Cargo.toml` | 接+: 17 |
| `crates/agf-assets/Cargo.toml` | 接+: 16 |
| `crates/agf-assets/src/building_style.rs` | 径+: 16；文+: 15 |
| `crates/agf-assets/src/kit.rs` | 径+: 12；径-: 13；文+: 1,3–4 |
| `crates/agf-assets/src/kit_build.rs` | 径+: 2；径-: 18；文+: 1；新-: 50,69；测+: 8–9；测-: 1869 |
| `crates/agf-assets/src/kit_frame.rs` | 径+: 2；文+: 1；测-: 689–690 |
| `crates/agf-assets/src/kit_gallery.rs` | 径+: 2；文+: 1；测+: 7 |
| `crates/agf-assets/src/kit_masonry.rs` | 径+: 2；文+: 1 |
| `crates/agf-assets/src/kit_mesh.rs` | 径+: 2；文+: 1；文-: 3；新-: 192；测+: 7–9 |
| `crates/agf-assets/src/kit_openings.rs` | 径+: 2；文+: 1 |
| `crates/agf-assets/src/kit_roof.rs` | 径+: 2；文+: 1 |
| `crates/agf-assets/src/kit_texel.rs` | 径+: 2；径-: 14–16；文+: 1；新-: 22；测+: 7 |
| `crates/agf-assets/src/lod.rs` | 径+: 2；径-: 14；文+: 1；测+: 8；测-: 121 |
| `crates/agf-client/Cargo.toml` | 接+: 20 |
| `crates/agf-client/src/kit_buildings.rs` | 新+: 298–301,304,306,308–310,337–352,356–359,363；新-: 53–57,83–84,97–98,356,360,362–364,366,370,414,419,435,446–452,455–458 |
| `crates/agf-wb-kit/Cargo.toml` | 接+: 1–14 |
| `crates/agf-wb-kit/clippy.toml` | 接+: 1–69 |
| `crates/agf-wb-kit/src/building_style.rs` | 文+: 1,3；测+: 101–108 |
| `crates/agf-wb-kit/src/kit.rs` | 径+: 9,11–12；文+: 2,13；测+: 1308,1331 |
| `crates/agf-wb-kit/src/kit_build.rs` | 径+: 18；新+: 50,69；测+: 1865 |
| `crates/agf-wb-kit/src/kit_frame.rs` | 测+: 689 |
| `crates/agf-wb-kit/src/kit_gallery.rs` | 径+: 11；测+: 448 |
| `crates/agf-wb-kit/src/kit_mesh.rs` | 径+: 7；文+: 3；新+: 192；测+: 904 |
| `crates/agf-wb-kit/src/kit_texel.rs` | 径+: 14–15；测+: 129 |
| `crates/agf-wb-kit/src/lib.rs` | 径+: 21–24；接+: 6,8–19；文+: 1–5,7,20,25；测+: 30–205 |
| `crates/agf-wb-kit/src/lod.rs` | 径+: 14；测+: 121–156,178,183 |
| `crates/agf-wb-kit/src/stage.rs` | 径+: 8,14–16,18；文+: 1–7,13,19–20,26–27,32–34,45–46,54–55,57–58,61,66,121,129,141,153,203；新+: 9–12,22–25,30–31,35–38,41–44,47–50,52–53,56,60,62,64–65,69,95,109,122–128,131–132,136,142,145,150–152,161,166,182,190–196,199–202,204–206,208–211 |

### `54e232ef`

| 路径 | 未着色行号（分类：区间） |
| --- | --- |
| `crates/agf-wb-kit/src/stage.rs` | Lint+: 47；Lint-: 47 |

### `f182be3f`

| 路径 | 未着色行号（分类：区间） |
| --- | --- |
| `crates/agf-wb-kit/src/kit.rs` | Lint+: 519；Lint-: 519 |
| `crates/agf-wb-kit/src/kit_build.rs` | Lint+: 261–265,275,277,635–645,726–736,1116,1129,1391,1450,1695–1698,1826–1836；Lint-: 270–271,630,711,1091–1092,1105–1106,1368–1369,1428,1673–1674,1802 |
| `crates/agf-wb-kit/src/kit_frame.rs` | Lint+: 390,406,574,591,646；Lint-: 390–391,407,575–576,593,648–649 |
| `crates/agf-wb-kit/src/kit_gallery.rs` | Lint+: 43,61,64；Lint-: 43 |
| `crates/agf-wb-kit/src/kit_masonry.rs` | Lint+: 165–166,442；Lint-: 165,441 |
| `crates/agf-wb-kit/src/kit_mesh.rs` | Lint+: 462,468,863；Lint-: 462–463,863；文+: 458；文-: 458 |
| `crates/agf-wb-kit/src/kit_openings.rs` | Lint+: 105,107,220,238,493,496,579,582；Lint-: 105–107,221,239,494,497–498 |
| `crates/agf-wb-kit/src/kit_roof.rs` | Lint+: 538,543,712,728,738,768；Lint-: 538–539,712–713,729,739–740,770–771；文+: 533；文-: 533 |
| `crates/agf-wb-kit/src/kit_texel.rs` | Lint+: 48–50；Lint-: 48 |
| `crates/agf-wb-kit/src/lod.rs` | Lint+: 73；Lint-: 73；测+: 172；测-: 172 |

### `f308354a`

| 路径 | 未着色行号（分类：区间） |
| --- | --- |
| `Cargo.lock` | 接+: 28,74,190–201 |
| `Cargo.toml` | 接+: 18 |
| `crates/agf-assets/Cargo.toml` | 接+: 17 |
| `crates/agf-assets/src/scatter.rs` | Lint-: 261–263,269–270,272–273,275,279–283,296–310,313–316,319–320,324–327；径+: 5；径-: 14；文+: 3–4；文-: 99,182,205,239,274,295,385,392,469,472；新-: 23,31,57,105；测-: 593,606 |
| `crates/agf-assets/src/world.rs` | 径+: 721–723；文+: 720,724；文-: 884,896 |
| `crates/agf-client/Cargo.toml` | 接+: 21 |
| `crates/agf-client/src/world_builder.rs` | 新+: 1777–1778；新-: 1777–1778,1781 |
| `crates/agf-client/src/world_scatter.rs` | 径+: 12；径-: 10 |
| `crates/agf-wb-scatter/Cargo.toml` | 接+: 1–15 |
| `crates/agf-wb-scatter/clippy.toml` | 接+: 1–69 |
| `crates/agf-wb-scatter/src/desc.rs` | 径+: 5–6；文+: 1–4,172–175,187–189 |
| `crates/agf-wb-scatter/src/lib.rs` | 径+: 12–14,16–18,20；接+: 6,8–10；文+: 1–5,7,11,15,19；测+: 25–138 |
| `crates/agf-wb-scatter/src/scatter.rs` | Lint+: 133–137,284–291,297,299–308,310,314–318,329–332,335–343,346–347,351–354；径+: 14,17；文+: 1–2,100–103,194–196,219–224,261–262,309,412–414,421–422,499–501,504–505；新+: 24,58,109；测+: 626,639–647 |
| `crates/agf-wb-scatter/src/stage.rs` | 径+: 6,8,10–14；文+: 1–5,9,15–17,24–25,39,42–43,47,49,52–53；新+: 7,18–19,22–23,27–31,34–38,40–41,45–46,48,50–51,54–77 |

### `3ef3bb7a`

| 路径 | 未着色行号（分类：区间） |
| --- | --- |
| `crates/agf-geom/src/footprint.rs` | 径+: 2；新+: 5,17,24；新-: 4,16,23 |

### `2491f7e3`

| 路径 | 未着色行号（分类：区间） |
| --- | --- |
| `Cargo.lock` | 接+: 27,180–191 |
| `Cargo.toml` | 接+: 16 |
| `crates/agf-assets/Cargo.toml` | 接+: 15 |
| `crates/agf-assets/src/impostor.rs` | Lint-: 178；名+: 9,22,29,31,37；名-: 485,500,527,534,536,542；径+: 7–8,12–15；径-: 15–23；文+: 3–5,10；文-: 12–14,24；新-: 30；测+: 49–50,93–97,102–103；测-: 652,657 |
| `crates/agf-wb-impostor/Cargo.toml` | 接+: 1–17 |
| `crates/agf-wb-impostor/clippy.toml` | 接+: 1–69 |
| `crates/agf-wb-impostor/src/lib.rs` | 径+: 11–14,16；接+: 6,8–9,19；文+: 1–5,7,10,15,17；测+: 18,20–53,56–95 |
| `crates/agf-wb-impostor/src/raster.rs` | Lint+: 175；径+: 16–21；文+: 1–2,12–15,273,481,518；新+: 27；测+: 561–563,578；见/名+: 482,497 |
| `crates/agf-wb-impostor/src/stage.rs` | 径+: 6–8；文+: 1–5,9–10,16–17,22–24；新+: 11–13,15,18–21,25–29 |

### `12990063`

| 路径 | 未着色行号（分类：区间） |
| --- | --- |
| `crates/agf-wb-impostor/src/raster.rs` | Lint+: 305,316,386；Lint-: 313,383；文+: 304,306 |

### `d1492d1b`

| 路径 | 未着色行号（分类：区间） |
| --- | --- |
| `crates/agf-client/src/world_forest.rs` | 文+: 225–226；新+: 227–240,268 |
| `crates/agf-geom/src/mesh.rs` | 文+: 3–6,55；新+: 7–54 |
| `crates/agf-render/src/mips.rs` | 文+: 3,17,19,99–100,168,221；文-: 3,95,167；新+: 7,9,18,20,68–69,76,86,102–109,128–167；新-: 7,9,64–65,72,82；测+: 372–402 |
| `crates/agf-render/src/models.rs` | 文-: 142,753–754；新+: 131,142–145,425,751–760,762,766；新-: 131,143–147,427,755–763,765,769 |
| `crates/agf-wb-impostor/src/raster.rs` | 文+: 277–278,286；新+: 16,24,26–27,158,272,279–285,329,336,391,565；新-: 16,24,156,322,377,551；测+: 582–602 |

### `50973d65`

| 路径 | 未着色行号（分类：区间） |
| --- | --- |
| `crates/agf-wb-impostor/src/raster.rs` | Lint+: 280,282；Lint-: 280,282；测+: 591,599；测-: 591,599 |

### `1167080f`

| 路径 | 未着色行号（分类：区间） |
| --- | --- |
| `crates/agf-wb-kit/src/kit_mesh.rs` | 径+: 7,776；径-: 7,776 |

## WBC CPU 世界摘要门禁

在 leehowpc 上分别使用干净的基线工作树（本轮为 `m1b-base@cc8101c9`）和已推送候选，按相同 profile 通过 desk 包装构建 `cargo test --offline --locked -p agf-client --profile dev-opt --test world_build_determinism --no-run --message-format=json`。从每次构建的 `compiler-artifact` 记录提取 `target.name == "world_build_determinism"` 的 `executable`，保留两份实际路径与提交 SHA。将两侧所需资产解析到同一份输入，尤其是两份 Kloofendal HDRI。用候选中的脚本一次运行完整对照（变量分别指向两侧 Windows 工作树及其刚构建的可执行文件）。

```powershell
python "$CandidateRoot/tools/world_digest_gate.py" "$BaseRoot" "$BaseExe" "$CandidateRoot" "$CandidateExe" > world-digest.json
```

脚本递归枚举两侧 `examples/worlds` 的 `*.world.json`，逐个在独立进程执行已有的 `determinism_child`。该入口调用 `build_world_file`，因此按正常路径解析 `extends`。JSON 按相对路径保存两侧的 `all`、五个分项摘要及计数。任何缺世界、构建失败或摘要差异均以非零退出；即使个别世界失败，也继续收集其余世界的结果。当前清单有 17 份世界文件，其中 6 份使用 `extends`。本页尚无 leehowpc 实测回执。

## WBC s5b · 条件验证回收（004–006）

实际执行的是 `6fc8d9cdb98d0128f95ff7e7a07507c27409d719`（Git 树 `6c77ee82150940bd1f33fc94d79c61459ae70d08`，无未提交改动），主机 leehowpc / Windows 11。以下三个作业均为 `dev-opt`，未占 GPU 票据。

| 请求 | 实际命令 | 作业 ID | 退出码与实测 |
| --- | --- | --- | --- |
| 004 | `cargo build --locked -p agf-client -p agf-cli --profile dev-opt` | `20261128-135038-7191-integ-wbc-s5b-af7f5d` | 0；构建通过；Cargo 44.77 秒；desk 127.699 秒 |
| 005 | `cargo test --locked -p agf-geom -p agf-wb-ground -p agf-wb-terrain -p agf-wb-kit -p agf-wb-scatter -p agf-wb-impostor --profile dev-opt` | `20261128-135038-7193-integ-wbc-s5b-af7f5d` | 0；28 通过、0 失败、1 忽略；desk 204.397 秒 |
| 006 | `cargo test --offline --locked -p agf-client --profile dev-opt --lib builds_generic_world_with_far_ring_snow_water_and_aerial` | `20261128-135038-7201-integ-wbc-s5b-af7f5d` | 0；1 通过、0 失败、0 忽略、134 筛除；测试 0.42 秒；desk 323.022 秒 |

005 各 crate 通过数：geom 3、ground 5、terrain 6、kit 7、scatter 5、impostor 2；忽略项为 `terrain_gen::tests::terrain_perf`。006 通过的是 `world_builder::tests::builds_generic_world_with_far_ring_snow_water_and_aerial`，包含新统计键存在和旧统计键缺失的断言。编译、测试及排队耗时都不可代替水阶段计时。

原始凭据 SHA-256：

| 请求 | 回执 JSON | 作业日志 | LPC 原始记录 JSON |
| --- | --- | --- | --- |
| 004 | `96388998936a550bc51f1e8f4d2ddf8cfd6b60251baef39e0d9cdc848638b353` | `d2de7fb6a298abb8200f51900de0d20ebc8b6efdc3b364ffb0d50de597aee107` | `f704abea72993e4caf872896080424adf58d53162a5e26f4a662fedc4f414fd2` |
| 005 | `195c7799d09e062f47c898b36bbb8c9bcdd9eb4e48e0765194bd2698ebd0339e` | `68ed59096ac9502a746e4c4d74984d28d7b6acbce0a0861b2cc9ab29fb2c8839` | `ce11953efa20d129a35d9ac42c85481b339b0efc6e56063b7b609c184e766ca0` |
| 006 | `c6e662ffbd9c15e6f9ea8078021b5f487da6c0ffe2e2530f4197655a13275db9` | `9a865214d78bf344081cb3254723e04ff058eb1c72d27f736855f9447a207b1e` | `8fe794ec965c5a8cf6e89fe09d3058d4b9247645ae4108a8999534af27aee2fd` |

### D6 回执（合并前候选）

Desk 在 leehowpc（Windows 11）对干净候选 `6fc8d9cdb98d0128f95ff7e7a07507c27409d719`（Git 树 `6c77ee82150940bd1f33fc94d79c61459ae70d08`）运行：

```sh
cargo clippy --offline --locked -p agf-geom -p agf-wb-ground -p agf-wb-terrain -p agf-wb-kit -p agf-wb-scatter -p agf-wb-impostor --all-targets -- -D warnings
```

作业 `20261128-140821-79931-wbc-s5b-rev-07d180`，退出码 0，Cargo 24.75 秒，desk 137 秒。回执 `D6-185500.json`、日志 `D6-185500.log`、原始记录 `lpc-run.json` 的 SHA-256 依次为 `96d071e4606b66812ff957782361a4f86d321ec7809952fada29b9d8f56d81fb`、`2192c41211da44aeb43d8e78e02b760fbcec3b5ad0b8d707ba1d9383f4dd731b`、`7a29c6dbf07675d72ba6b0f780f562cedd90dac9238b94393bcd53a906878899`。

此回执不覆盖合并提交 `2d53d9e1`；其中一个被检查的 crate（`agf-wb-scatter`）的源码已在合并中变化。固定候选的 17 世界摘要对照（基线 `cc8101c9`）和 showcase-v6 / rivervale 同机 release CPU 安静窗口水阶段计时仍无最终回执。每世界每侧三次取中位数，候选超过 5% 则须修复复测。本轮没有渲染或像素证据，未判定 INTEG 准入。

### 世界摘要旧基线编译回执

Desk 在 leehowpc（Windows 11，无 GPU 锁）对干净基线 `cc8101c9b439c5b3aa3169eadeb5888247c4536f`（Git 树 `2bef5643f413db702b85773c782cda0dfa6c4007`）运行：

```sh
cargo test --offline --locked -p agf-client --profile dev-opt --test world_build_determinism --no-run --message-format=json
```

作业 `20261128-141038-28498-m1b-base-6d2ce8` 退出 0，Cargo 编译 10 分 52 秒，desk 总计 1970 秒。Cargo JSON 的 `build-finished.success` 为 `true`，确认生成 `world_build_determinism-13367d34cb3526ac.exe`。Desk JSON 的 `test_targets` 为空，但 Cargo 原始 `compiler-artifact` 明确记录了该测试目标和可执行文件。命令未执行测试，也未产出世界摘要。

回执 `digest-base-compile.json`、日志 `digest-base-compile.log` 和原始记录 `lpc-run.json` 的 SHA-256 依次为 `d191e3efafaaa4b8781b1a95e249ca08f2688505c7751a05d763df05d08244be`、`ae663d71112d2b3e02b3fb09371990c24319ddf59302277da5ea1ca8f2b2872f`、`9622fa54b63b6f5ce1f9312c799e835507fef9025c9c90f30e3a1107150d7f01`。

这是旧配对的基线编译；后续准入以 `abc0f7a2` 为基线、`71d4f0fe` 为候选，要求 `examples/worlds` 全量比较为零差异。两套作业的证据不可互换。

## WBC-S5B · GPU 散布验证回收（007–009）

三个请求均指定 `71d4f0fe1428bc51e286ed69edc426bbe5408fa3`（树 `ed595b01e594fb992dc32136b88dc2f9f557eab0`）。leehowpc / Windows 11 的原始作业记录显示，007、009 实际用了干净的 `b53a832352a6bf776fa0cceffb93176cb26f869f`（树 `240971ea55db315158b3e4e7864857cbffdd4ae3`），仅 008 匹配请求。Git 对比显示两提交之间只增加了本页和进展文档的旧基线回执；三份原始记录的引擎、Rust 和 WGSL 源码指纹相同。源码一致不改变回执的提交身份判定。

| 请求 | 实际命令 | 作业 ID | 实测及回执 |
| --- | --- | --- | --- |
| 007 | `cargo build --locked -p agf-client -p agf-cli --profile dev-opt` | `20261128-150714-48340-integ-wbc-s5b-af7f5d` | 实际退出 0，Cargo 2 分钟；desk 303.067 秒，提交不匹配 |
| 008 | `cargo test --locked -p agf-geom -p agf-wb-ground -p agf-wb-terrain -p agf-wb-kit -p agf-wb-scatter -p agf-wb-impostor --profile dev-opt` | `20261128-150714-48308-integ-wbc-s5b-af7f5d` | 退出 0，28 通过、0 失败、1 忽略；desk 106.005 秒，回执通过 |
| 009 | `cargo test --offline --locked -p agf-assets --profile dev-opt --lib gpu_scatter_rule_round_trips` | `20261128-150714-48378-integ-wbc-s5b-af7f5d` | 实际退出 0；具名回归 1 通过、0 失败、180 筛除，测试 0.01 秒；desk 476.895 秒，提交不匹配 |

008 通过数：geom 3、ground 5、terrain 6、kit 7、scatter 5、impostor 2；忽略项为 `terrain_gen::tests::terrain_perf`。009 日志含 16 条兼容入口弃用警告，不是严格 Clippy 结果。原始凭据 SHA-256：

| 请求 | Desk 回执 JSON | 作业日志 | LPC 原始记录 JSON |
| --- | --- | --- | --- |
| 007 | `084c19b37904ad8998ed2c053b4d3d8e6df36318a1ec858a1ee6f10d19e64886` | `af66426346dae8c6c16a12c336450f08c3e32d5804b8861444129a4500323ae3` | `a98691aabfefeaf8cde46bfb5a77c441d4fcbb9832c0576f9b0874dfee3a7b6d` |
| 008 | `9cb553e7045e9022c6f311848d735ae18f35108d32b8f7b13db6082a8858bc9a` | `dfa2062fb23acdaf98f7211a09c1d9954b18fc6e77a5586677b9d72e63611202` | `6020f0e0e58e0b53a9cb4cad3c2a4e06b28d14598064df4199908b92a7316e29` |
| 009 | `e6dc0d17f63585a41586c87a3a57a95e8f7b098aed6c855505adc945fe945c35` | `91d26912dbbd03533630fb54e8c35824cf02570293b76dfc354c27f16d4d7c34` | `95c8926e2c287b7614fa42fda028bda67b33dcf2a2232e628561d7c6eb93c762` |

旧候选 `6fc8d9cd` 的摘要测试编译作业 `20261128-144329-40054-wbc-s5b-rev-07d180` 退出 143，未确认测试产物，也没有世界摘要。指定候选 D6、有相同输入的 17 世界摘要、安静窗口水阶段计时和完整 INTEG 门禁均未取得最终凭据。本轮没有 GPU、图像或像素证据。

## WBC-S5B · D6 与当前摘要基线编译回执

两项由 desk 在 leehowpc / Windows 11 执行；源码均干净，均未占 GPU 锁。以下提交和树身份已用原始作业记录与 Git 核对：

| 回执 | 提交 / Git 树 | 作业 ID | 结果 |
| --- | --- | --- | --- |
| `D6-200800` | `71d4f0fe1428bc51e286ed69edc426bbe5408fa3` / `ed595b01e594fb992dc32136b88dc2f9f557eab0` | `20261128-152255-81623-wbc-s5b-dig-64c9e7` | 严格 Clippy 退出 0，Cargo 17.61 秒，desk 回执 1611 秒（含等待） |
| `digest2-base-compile` | `abc0f7a294cae2b5fd9df2f3cba4665cfb752478` / `6e0ba99d9e026f973d7e187fb7204d342e8898d1` | `20261128-154947-89257-base-abc0f7a2-5d6bec` | 编译退出 0，Cargo 9 分 54 秒，desk 回执 1341 秒（含等待） |

```sh
cargo clippy --offline --locked -p agf-geom -p agf-wb-ground -p agf-wb-terrain -p agf-wb-kit -p agf-wb-scatter -p agf-wb-impostor --all-targets -- -D warnings
cargo test --offline --locked -p agf-client --profile dev-opt --test world_build_determinism --no-run --message-format=json
```

基线回执的 `test_targets` 为空；Cargo 原始日志的 `compiler-artifact` 和 `build-finished.success=true` 确认生成了 `world_build_determinism-13367d34cb3526ac.exe`。这是编译记录，不是摘要测试的执行结果。回收时只有候选编译的中间日志 `digest2-cand-compile.log`，未见最终回执。

原始凭据 SHA-256：

| 回执 | Desk 回执 JSON | 作业日志 | LPC 原始记录 JSON |
| --- | --- | --- | --- |
| `D6-200800` | `d11f1ea66d417a00bb7cc94471612c3f9836c5dd7b976318986cf7fc3b26d4aa` | `11910d834b7723a206994e3883252ff3f38fc17785bb50ca2e8be68cad11916f` | `4c4a6bcc8d6b154fcfdf6def76a8859c6088ef6cf3f2a0cc94e666917f476a7b` |
| `digest2-base-compile` | `7abc609ad69f47191c46c2cca57a56e6b107b7b304406a2d151ec2c3707593a6` | `75d82266f2c7ce1324963b0d38b4d2a34ab00952580c31e104642e5b6acc2102` | `e090fbdaac93171ec92b8fc86153ef1ce4315f760c17c095b8389a85cf0ef72a` |

D6 通过不补齐 007、009 的提交身份，也不代表两侧摘要相同或水阶段性能达标。摘要对比、CPU 安静窗口水阶段计时和完整 INTEG 继续由 desk 执行；本次无 GPU、图像或像素结果。

## WBC-S5B · 摘要候选编译回执

Desk 在 leehowpc / Windows 11 使用干净候选 `71d4f0fe1428bc51e286ed69edc426bbe5408fa3`（Git 树 `ed595b01e594fb992dc32136b88dc2f9f557eab0`）运行 `cargo test --offline --locked -p agf-client --profile dev-opt --test world_build_determinism --no-run --message-format=json`。作业 `20261128-161209-81607-wbc-s5b-dig-64c9e7` 未占 GPU 锁，退出 0，Cargo 9 分 58 秒，desk 回执 679 秒（含等待）。

Cargo 日志的 `compiler-artifact` 确认生成 `world_build_determinism-b1d785cd88125b1b.exe`，`build-finished.success` 为 `true`。基线 `abc0f7a2` 的对应产物为 `world_build_determinism-13367d34cb3526ac.exe`。两项编译命令均指定 `--no-run`。

用 `git ls-tree -r` 枚举两个固定提交的 `examples/worlds/**/*.world.json`，再用 `git show` 解析各世界的顶层 `extends`。两侧文件路径集合相同，各有 18 个世界，其中 7 个使用 `extends`。旧基线 `cc8101c9` 的 17 个世界清单缺少这次新增的 `examples/worlds/rivervale-gpu-scatter.world.json`。全量门禁以当前 18 个世界为准。

| 原始凭据 | SHA-256 |
| --- | --- |
| `digest2-cand-compile.json` | `a51cb681f160d09e64310ab388745194f6ad92a5cc738ee359607faa7140325a` |
| `digest2-cand-compile.log` | `249b138fa3d78d141c907270383e2e439a92a2bbcc44e0ce202d9886d44cc829` |
| `lpc-run.json` | `530bf13c45bd767c4837075bb51f755c228c5c31cfdb4e537c42edfdfa70d6f4` |

双侧对照作业 `20261128-162328-42512-wbc-s5b-dig-64c9e7` 的启动日志记录了候选 `71d4f0fe` 和 CPU 槽分配。车道等待最终回执 480 秒后超时，未取得作业退出码、资产一致性记录或逐世界摘要。与基线的差异数尚待回收。

## WBC-S5B · Showcase S01 合并后回收（010–012）

实测提交 `6f86552289c2ca3f2486141b2218275bef235754`，Git 树 `e165a30ec10eabd1c9456824d5761f530e5381e0`。三份 desk 回执和 LPC 原始记录与请求 SHA 一致，均在 leehowpc / Windows 11 使用干净快照、`dev-opt`、未占 GPU 票据。

| 请求 | 实际命令 | 作业 ID | 退出码与实测 |
| --- | --- | --- | --- |
| 010 | `cargo build --locked -p agf-client -p agf-cli --profile dev-opt` | `20261128-165419-34690-integ-wbc-s5b-af7f5d` | 0；client / CLI 构建通过；Cargo 1 分 31 秒；desk 467.207 秒 |
| 011 | `cargo test --locked -p agf-geom -p agf-wb-ground -p agf-wb-terrain -p agf-wb-kit -p agf-wb-scatter -p agf-wb-impostor --profile dev-opt` | `20261128-165419-34550-integ-wbc-s5b-af7f5d` | 0；28 通过、0 失败、1 忽略；desk 143.320 秒 |
| 012 | `cargo test --offline --locked -p agf-assets --profile dev-opt --lib gpu_scatter_rule_round_trips` | `20261128-165419-34689-integ-wbc-s5b-af7f5d` | 0；1 通过、0 失败、0 忽略、185 筛除；测试 0.01 秒；desk 314.572 秒 |

011：geom 3、ground 5、terrain 6、kit 7、scatter 5、impostor 2；唯一忽略项是 `terrain_gen::tests::terrain_perf`。012 实际运行 `world::tests::gpu_scatter_rule_round_trips`；日志报告 16 条警告，不是 D6 严格 Clippy 结果。desk 耗时包含排队，不是性能测量。

| 请求 | Desk 回执 JSON SHA-256 | 作业日志 SHA-256 | LPC 原始记录 JSON SHA-256 |
| --- | --- | --- | --- |
| 010 | `8be9249dd0ff415fcbd5dd71612df951428cd1868444b4fa19ddd81beb1cd0e6` | `e983781ae397f9bc749f26839750e72d18d5cf775c063310db3f8ebf28415155` | `73b6fc43c2ff7da1a3795f658f79cc1b8d675c8c8d3bb79e14993b161ff00435` |
| 011 | `0d5ccd0f831c6755171b64ddfb6b44ade37ebfa5504ecba6d2382eeaae9e5521` | `04a04ec63ada56b8cd34532ef08a1b903d0be2f68b1a75b8f0317a57f7afbd25` | `1a0c28402135a9f65e2a01139ee0e3fea4a7e4244e69f91ffc81fc5fb9128637` |
| 012 | `19df7dac149b04324b5b9bd22f2b8bf8acee0b13073b2cb3cb897e5bc86d6d04` | `9bec38b099c6ca40fa397dc2102ea08a7c4599ece6d93095aa159b9920871926` | `9183213c4bdc226fc1cc8f4f19e6537f563a5597a271ee92a48bdc9daf7f7cbf` |

### 旧世界摘要最终回执（不覆盖合并后候选）

此前等待超时的 `abc0f7a2` ↔ `71d4f0fe` 作业 `20261128-162328-42512-wbc-s5b-dig-64c9e7` 已退出 1，desk 耗时 1893 秒。18 个世界仅 4 个完成双侧比较（四个 castle 世界，差异数为 0）；其余 14 个基线侧返回 `WinError 2`，日志不能确认缺失的是可执行文件还是其启动所需路径。另有候选侧 `showcase-v6` 返回 101，拒绝 `sky_exposure_ev` 和若干 `frame_dressing` 项的 `asset` / `variant`。未验证两侧资产一致性。回执 `world-digest-200800.json` 的 SHA-256 为 `da72787cbc8c3f3b8aa0083060db898e6d93ae504b81f339a262de0f2778a870`，日志 `world-digest-200800.log` 为 `831c114f5c1a85b2739968c5f777740c58d09b230ac973721aa77fe8c37c37d1`。

不能用部分零差异判为全量通过。新配对 `cf24cd2a` ↔ `6f865522` 的 18 个世界路径及其 Git 文件内容相同，但还没有运行摘要对照。D6、合并审查、安静窗口水阶段计时及 INTEG 门禁均没有本轮通过回执。010–012 不生成图像，本次没有可提交的缩图、对比板或像素差结果。


## WBC-S5B · 合并 GPU Scatter S2 前的 D6 与世界摘要

固定旧配对：基线 `cf24cd2ad71cdc59b59041d910fa9c343c5ae360`，候选 `88a9c2a4987847ce2e8e173334810eb83eee0457`。当前合并提交 `0c2852b2e7ecc38f47e0495ff385817bc33848f6` 已换基座，本节不是当前提交的 D6、摘要或 INTEG 回执。

| 检查 | leehowpc 作业 ID | 实际结果 |
| --- | --- | --- |
| D6 | `20261128-174849-50480-wbc-s5b-dig-64c9e7` | 退出 0；Cargo 10.61 秒，desk 回执 97 秒；干净候选树 `7377b8aef8f94db955067010f9a8e4f230dd592f` |
| 摘要基线 | `20261128-170402-43473-base-cf24cd2a-627687` | 退出 0；18 个世界 |
| 摘要候选 | `20261128-170855-52877-wbc-s5b-dig-64c9e7` | 退出 0；18 个世界 |

D6 实际命令：

```sh
cargo clippy --offline --locked -p agf-geom -p agf-wb-ground -p agf-wb-terrain -p agf-wb-kit -p agf-wb-scatter -p agf-wb-impostor --all-targets -- -D warnings
```

摘要由 desk 在两侧各自的 leehowpc 作业中编译 `world_build_determinism`（`dev-opt`）并调用 `tools/world_digest_gate.py` 的 `read_digest()`；两侧各有一个临时采集目录，原始记录均为 `engine_dirty=0`。对照两个提交的树确认了以下 18 个世界是全量集合（含 `showcase-v6`）；逐项核对原始 JSON 的 `all`：**18 相同，0 不同，0 错误**。两份 JSON 的各有一条 Kloofendal `shapes` 字段被作业日志折行插入换行（候选 38、基线 48）；原始 JSON 并非全字段字面相同，去掉该空白后两字段相同，未改动原始凭据，也未对 `all` 做归一化。

| `examples/worlds/` 下的文件 | 两侧相同的 `all` |
| --- | --- |
| `castle-demo.world.json` | `fdb7a2a5e9e78e56226f0c687f38badac5475ab6ffbba2315dd9f68a5141eb08` |
| `castle-dragon-flightplan.world.json` | `8ce19711f613c3d0281312b515949052a2aff79f0b824b8197593b5a0cf79216` |
| `castle-dragon.world.json` | `5ff580a58ab6b44b56d08a0b586b53781fe048721de06d828bcb8befc429f8c6` |
| `castle-tactical.world.json` | `cb68727dd91a0e4543e7ac4d58c5c18b0d308f0b46e4dacf291b8bf484f6045e` |
| `minimal.world.json` | `b2d4fbb463198f5d5b7a637a90be41254e52d16e51d806c990c7567904e8917c` |
| `rivervale-arch-evidence.world.json` | `350baecd45e342bec5f1e2a8adf4a1f1e7abb0e113c8bfc052a2e60735f4475c` |
| `rivervale-arch-v3-base.world.json` | `97f770693cbabfc202df32412c168e7c3a93a0abd469efae64e8b80c50744131` |
| `rivervale-arch-v3-final.world.json` | `20dc27dd5fd008cdb0aac7a68d9f9319b4cf6da67982ca3feed7682177910412` |
| `rivervale-arch-v3.world.json` | `d7dc2e7d4c57c3b717c12cd792e9e84bae5ac3bb8c98fd31158ba9c7c84b5226` |
| `rivervale-arch-v5-base.world.json` | `a25b9ebf4138c66a8074afe5fed90fd93a6261345fc8b1c5301a6490f0765c7c` |
| `rivervale-arch-v5-massing.world.json` | `bb14c664dac13efcba2ab98be90843a4dc97039e1b83baa0d86ebcb5ee5f97cf` |
| `rivervale-gpu-scatter.world.json` | `e55b2ab7c869121e7ae96cddbbeadaf7a11246f7dfcdbb903f24221b11f579a5` |
| `rivervale-hdri-kloofendal38.world.json` | `dc6c11c2ab7af52751e5c369773bb7bfd1520734303a83ebb41dd6f337fe79f9` |
| `rivervale-hdri-kloofendal48.world.json` | `a066e66e47cc1050df46e42742c9134cc535aaaad3398b1e6e09d1bc0bfa1ed4` |
| `rivervale.world.json` | `a066e66e47cc1050df46e42742c9134cc535aaaad3398b1e6e09d1bc0bfa1ed4` |
| `showcase-v6.world.json` | `bd8df7c6907b17e37df89b5ead8ab175d016ef7ff95cf6a61a3e6e605cc3907e` |
| `skyreach.world.json` | `9079016d624c95edcbead7b005125e2e2fd7979f1b01b3c22927204af48e6220` |
| `snow-monastery.world.json` | `c94347a2209ad5e025b5e81922fd07609f2e1d15e23a9937890a897fe2222f32` |

原始凭据 SHA-256（路径以 desk 车道的 `submit-results/` 为参照；D6 的 `lpc-run.json` 可按上表作业 ID 查找）：

| 凭据 | SHA-256 |
| --- | --- |
| `D6-220900.json` | `ea2194dc13c662a2c6ef2145546f1c5a89cc3f0e7b4ef917011765ebe2d17af8` |
| `D6-220900.log` | `48e841a5fe3700a69640368a85e15a04c54d02023a03a7bd5af3148542072f55` |
| `lpc-run.json` | `8adf2448553d3ced4c298cd75186ab958f6cab3b3494d3ec80069ac09e24b6dc` |
| `world-digest-220900.json` | `386ea58d0de14f8a0377f2679028706c392052c4fc0d4c05ffd65f9072fce870` |
| `base-cf24cd2a.json` | `20ba78b2c9c95b34415a9c0bbaa677b2fa8fbbd1cad3c1bc0220246163f27410` |
| `cand-88a9c2a4.json` | `ac6ca0adf256a45bb26e2552bdaff0a077be71372ccdd20a8271fce414b7104a` |

这是 CPU 证据：无渲染产物、像素对照或 CPU 安静窗口水阶段计时。新配对仍须由 desk 验证。

## WBC-S5B · GPU Scatter S2 合并后回收（013–015）

请求固定候选为 `0c2852b2e7ecc38f47e0495ff385817bc33848f6`，Git 树为 `9f9f80f819bebf73985b1c31bf8ba1b396033b24`。三项作业均在 leehowpc / Windows 11 上用干净快照执行，均未占用 GPU 锁。

| 请求 | 实际命令 | 作业 ID | 实测与判定 |
| --- | --- | --- | --- |
| 013 | `cargo build --locked -p agf-client -p agf-cli --profile dev-opt` | `20261128-180811-69063-integ-wbc-s5b-af7f5d` | SHA 一致，退出 0。Cargo 1 分 28 秒，desk 440.719 秒 |
| 014 | `cargo test --locked -p agf-geom -p agf-wb-ground -p agf-wb-terrain -p agf-wb-kit -p agf-wb-scatter -p agf-wb-impostor --profile dev-opt` | `20261128-180811-69111-integ-wbc-s5b-af7f5d` | 实际 SHA 为 `46506bd7`。退出 0，28 通过、0 失败、1 忽略。编译 0.48 秒，测试阶段 Cargo 0.42 秒，desk 545.190 秒。desk 因作业记录与请求的提交不一致判为 failed |
| 015 | `cargo test --offline --locked -p agf-assets --profile dev-opt --lib gpu_scatter_rule_round_trips` | `20261128-180811-68854-integ-wbc-s5b-af7f5d` | SHA 一致，退出 0。1 通过、0 失败、0 忽略、185 筛除。编译 1 分 11 秒，测试阶段 Cargo 0.76 秒，desk 238.131 秒 |

014 唯一忽略项为 `terrain_gen::tests::terrain_perf`。014 的 desk 回执 `jobs[0].commit` 保留请求值，LPC 原始记录 `source.commit` 和作业日志均为 `46506bd75e3754f18189e05d9a8d0e9a13d125be`，Git 树为 `a2d7babb9e19a2cd87fb3c09695357f54cce895f`。对照 Git 差异，仅有 `docs/progress.md` 和本报告两份文档变化，三个作业的原始记录也给出相同的 engine tree 指纹。014 的计数归于实测提交，仍缺 `0c2852b2` 上的六 crate 有效回执。desk 耗时含等待。

原始凭据 SHA-256。请求位于车道 `submit-requests/`，回执和 Cargo 日志位于 `submit-results/`，LPC 原始记录可按作业 ID 定位。

| 请求 | 请求 JSON | 回执 JSON | 作业日志 | LPC 原始记录 JSON |
| --- | --- | --- | --- | --- |
| 013 | `d324d14a3ce8a600582808fe7d56ce3b21d589c35b3cc1cd0eaf04a149577801` | `4dd210514ce56ca6253505ec576ecd86566323a69a27e59fcc06771ab538210c` | `fa64688b8eb33ed693671359b9d35e04697013882b1cbf952f4d1389023f9bd1` | `d340e61f3aaf3dcbe288355fbb500f06c3a68fdab01228a6eebea4262c6f2da3` |
| 014 | `8881a6307a002ded685f96fbe42b45740dd8c6ba958aa376b94570a99d37fe93` | `beaad17734de544c1fa97fc0b86bf5624d75a393ccf94e6372b580386ea118ce` | `6714ae9508290aaf8c4de36227430dca94195aeefc609eb7bed17f4e87be8a30` | `532caab04a79154822d3cf8c731ab54c5cf20cd8f9b8f8e8303a454eda8d3ad6` |
| 015 | `86eef062dd6c13fd46759ec27bf3a73bff92937574a0484c4b00eb95728b4ed4` | `5fca5e8213d93b961b5871fef29b325d45fe0bab631d6ea240bd1ad79308c010` | `efb4048c3b98ab0051833cb567d6e428b00172df4e8f59850de52664b3235b95` | `316660ac99e90aa5862431124da5a129471a5edafb3f3a03b60f2e1e0446a92c` |

三项均为 CPU 作业，输出路径为空，本次没有缩图、对比板或像素差。按上一工单的交接条件，三项同 SHA 全部通过才进入 INTEG 等待，本次停在 014 的身份核验。当前候选的 D6、世界摘要、DX12 八机位、水阶段计时和完整 INTEG 仍缺本轮有效结果。
