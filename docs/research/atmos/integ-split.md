# ATMOS-3 集成拆分

基座 `441fcc97`；从 `ed2b4662` 的树（实现来源 `fe867937`）只移植下列独立行为。每一行与它自己的直接父提交比较，不能用整批 ATMOS 的对照替代。

| 提交 | 行为与实现位置 | 哪些世界／机位可能变化；什么必须不变 |
| --- | --- | --- |
| C1 `3285a43e` | `crates/agf-assets/src/terrain_gen.rs`：沿近远环边界扩散残差，侵蚀后恢复接缝；另测串行／并行摘要。 | 启用 `terrain.far_ring` 且能看到受影响远环的机位，例如 Rivervale 高处远景；所有有远环的世界逐一要求 `near` 等于父提交，`minimal` 要求完整摘要相等。 |
| C2 `4f065ca4` | `crates/agf-render/src/outdoor.wgsl`：按屏幕足迹过滤远水波浪、焦散、泡沫。 | 仅可见水面超过足迹阈值的像素可能变，例如 Rivervale `hero_lakeside`；以实测覆盖为准，近水及非水区域须 0 px。 |
| C3（父 `4f065ca4`） | `crates/agf-render/src/lib.rs`：有效 HDRI 隐藏旧手绘积云；没有活动体积云时以 `sky.cloud_coverage` 驱动天空 IBL 的云量。 | 只影响当帧有 `OutdoorScene::sky_hdri` 的 Diorama 机位，能影响间接光／反射，不限于天空可见的像素。Rivervale、继承它的 Castle Dragon 和显式 HDRI 变体是候选；以各镜头实际生效的 HDRI 为准。无有效 HDRI 的同场景机位和无 HDRI 世界（如 Snow Monastery、Skyreach）须全帧 0 px。 |

## C1：近场／远环内容摘要（desk 门禁 `atmos3-digest`）

- 使用已有 `world_digest` 的输入覆盖与编码。原 `all` 和分项维持原字节顺序，默认 API 不增加字段。显式分区时，`ring` 只含 `OutdoorScene.heightfield.far_ring` 的尺寸、分辨率和完整高度数组；无环为 `null`。 `near` 仍包括形状、散布、LOD、灯光及其余原有 outdoor 内容，包含 **接缝拼合后的近场高度、全部水面顶点与索引**。即使这些数据受远环影响，也不能用掩掉它们来通过门禁。 `near_outdoor` 用于定位。此门禁只覆盖现有摘要可见的数据，不证明未入摘要的运行态、GPU 或像素相同。
- 首次 stdout 对照的两侧均退出 0，但各有一条记录被作业日志打断；结果为 **INVALID**，不拼接、不计通过或失败。正式重做使用更新后的基线 `5fabb09600e3edd0343e9e397f07ced56d696325` 与 desk 固定的同基座 C1 快照（只含 C1 远环修正，不含 C2/C3）。两侧叠加同一探针源码补丁，仅包含 `crates/agf-render/src/outdoor.rs`、`crates/agf-client/src/world_digest.rs`、`crates/agf-client/tests/world_build_determinism.rs`；记录两侧完整 SHA、探针补丁 SHA-256、同一资产配置与作业 ID。
- 每侧以独立子进程调用正式 CPU 构建器。按项目 `extends` 合并逻辑枚举全部有环世界，另加 `minimal`。desk 为两侧分别设置 `AGF_ATMOS3_DIGEST_DIR=runs/atmos3-digest-base`、`runs/atmos3-digest-c1`；相对路径从源码根解析，输出目录必须不存在。对 `examples/worlds/<name>.world.json`，产物为该目录下的 `<name>.world.json`，内容为单个 UTF-8 JSON 对象：`world`（仓库相对路径）、`digest`（原摘要对象、字段不变）、`asset_diagnostics`（原 builder 诊断）。子进程写入、flush、sync 并关闭；父进程只从文件复读校验，不从 stdout 取数。
- 由 desk 更新文件比较器，并在独立副本 smoke 验证；现有读日志脚本仅适用于旧格式，不能用于验收。两侧退出码必须为 0，且回收的文件要全部可解析，世界集合要覆盖两侧按相同规则枚举的相同完整集合。核查同一资产集及诊断；必需资产缺失或相同回退不是通过。保留两侧原始 JSON、日志和退出码。比较器应保留所有世界的 `near`、`ring`、`all` 和分项：完整且满足判据为 PASS，完整但有不允许的差异为 FAIL，否则 INVALID。远环可变但不强制变化，`minimal` 的 `near == all` 是单侧自检，跨侧还必须比较原完整 `all`。

### 010 分区回归实测

- 探针 `763c00e23f18b078ce796bbb253b5b267c9e7d42`（干净树）；leehowpc / Windows，CPU 测试（回执的 DX12 为主机默认后端）。作业 `20261129-021022-81800-integ-atmos-3-37fda3` 退出 0；`atmos3_digest_partition` 实测 1 通过、0 失败、0 忽略、3 筛除，测试用时 0.88 s。先用同一 package/profile/target/filter 加 `--no-run` 编译，再执行：

  ```sh
  cargo test --offline --locked -p agf-client --profile dev-opt --test world_build_determinism atmos3_digest_partition -- --nocapture
  ```

- SHA-256：010 submit 回执 `f23413d0b9504167ad4da6dc114b14b93e38aa85264a16bd1689bb21a8679af7`；测试日志 `5cf62f5ec5660b6bc31aa838897e28bfa4e24741a5440767d07bc82f7ff593ea`；主机回执 `17561a19cb71b869fa86e2ca6408efdbd9880d54f38a5c061f97bb017030692b`；上文三个文件的探针补丁 `2b0e0b47ced0ea20943983d387e0a50c908015ebd8ffdc6d043c2098847f5584`。
- 010 没有运行 `atmos3_digest_side`，无逐世界行、GPU 读回或图像。desk 另有以同一基线和 C1 为输入的旧摘要作业，但其记录的快照比各自原提交只多两个 `.desk-digest/` 脚本，没有上述探针；不能用于本门禁。**C1 近场／远环门禁仍待执行。**

## C3：HDRI、手绘积云和天空 IBL（desk 门禁 `atmos3-c3`）

1. 客户端把描述里的 `sky.hdri` 解析为当帧的 `OutdoorScene::sky_hdri`；时段可使其不生效。既有 `sky.hdri.replace_clouds=true` 抑制体积云的规则不改。
2. Diorama 每帧先判定活动体积云和有效 HDRI，再写天空参数。有效 HDRI 或活动体积云要求替换时，旧手绘积云的可见覆盖率为 0。替换覆盖率由**活动体积云优先**取其覆盖率；没有活动体积云且 HDRI 生效时，取解析天空 `sky.cloud_coverage`；两者都没有时走原路径。替换覆盖率限制在 `[0,1]`，并进入已有的天空 IBL 烘焙键。未隐藏手绘积云时，烘焙仍沿用原解析天空路径；HDRI 背景不改成 IBL 烘焙贴图。
3. `sky_hdri_cloud_coverage_precedence` 固定以上覆盖率优先级、无 HDRI 路径和边界值。GPU 测试 `resident_sky_hdri_aba_matches_cold` 用同一世界、相机、时间和单采样：A 为 HDRI，B 为解析天空，同一 resident renderer 热改 A→B→A；分别和独立冷建的 A、B 做无损 RGB 对照，三对都要求 0 px，冷建 A/B 必须确实不同。这不是 C3 与父提交的逐机位门禁。
4. desk 逐机位比较 C3 与 `4f065ca4`；以实拍证据区分有效 HDRI 与无 HDRI 镜头。变化图和同机位对照交协调员审阅，审阅后再在 TICKETS 登记复冻；未执行、未审阅不能写作通过。

本切片的 `lib.rs` 改动**不是** shader 清单或 Naga 导入；不移植 `terrain_chunks.wgsl` 的 HDRI 地平线混合、天气登记或场景调校。现有 `world_builder.rs` 的 `WorldLook` 测试构造已初始化 `sky_hdri: None`，不重复修改，也不纳入旧分支独立的镜头断言。

[Filament 的预滤光照与独立 skybox](https://google.github.io/filament/dup/building.html)支持背景与光照可以分开处理；[Blender 的 World Environment](https://docs.blender.org/manual/en/4.0/render/lights/world.html)则例示两者也可以由同一环境着色器驱动。AGF 延用其独立的解析天空烘焙与 HDRI 背景绑定；这两个先例不决定本项目的云率优先级或像素期望。

### C3 无 HDRI 像素回归

- 已对归档的 C2/C3 PNG 重新按解码 RGB 比较：Skyreach 三机位和 Snow Monastery 三机位为 0 px；Snow Monastery `valley-wide` 单点 `(1263,644)` 从 `(114,118,124)` 变为 `(114,118,125)`。归档的五次 C2 同二进制重拍在该坐标都是 `(114,118,124)`。
- C3 唯一的生产改动让 Diorama 帧经过共享云设置助手。代码追踪显示，无有效 HDRI 时原助手算出的两个输入与 C2 等价，没有证据表明 WGSL 或上传云量发生变化；导致像素变化的底层机制尚未确认。修订恢复 C2 的两条原赋值，仅在有效 HDRI 时覆盖。CPU 断言覆盖无 HDRI 原值保留（含负零位模式），以及 HDRI 存在时的体积云优先级和限幅。
- 对照固定 C2 `4f065ca4` 与修订提交，在同一 leehowpc DX12、release、无私有包、1280×720、4× MSAA、原世界镜头及时间条件下捕获无损 PNG。复跑 Skyreach 和 Snow Monastery 原七机位，所有配对须为 0 px；`valley-wide` 还须保留 C2 的原坐标值。另跑 resident A→B→A，确认有效 HDRI 的行为仍在。两项验证互不替代；不更改基线或阈值。
- 修订 `0d8110ad` 的 leehowpc [011–013 回执和审图](../renders/atmos-3/c3-fix/validation.md)已收集：构建、73 项渲染库测试、DX12 单采样驻留对照通过。原 4× MSAA 七机位对照仍需 desk 执行，不能据此关闭 1 px 回归或复冻。

## C2：远水抗锯齿（desk 门禁 `atmos3-c2`）

只移植 `ed2b4662` 中 `outdoor.wgsl` 的水面 AA：波浪法线的四频带衰减及相应反射／高光、焦散和岸边泡沫滤波。`terrain_chunks.wgsl::chunk_fade` 是远环地形与 HDRI 地平线的混合，与水面 AA 无关，不进入 C2。C2 必须与其**直接父提交**（C1，`3285a43e`）对照，而不是与 C1 之前的地形基线对照。

### 以水面深度和投影足迹分区

- 这里的 AA 起点不是固定的世界米数。按当前镜头、视角和分辨率，令 `fw = max(length(dpdx(world).xz), length(dpdy(world).xz))`（米／像素）。最早起点是泡沫最高频带的 `F = 0.75 / (2.5 * 2.03³) ≈ 0.03586 m/px`；波浪最高频带从 `0.25 / 6.10` 开始，焦散从 `0.25` 开始，泡沫整体强度从 `0.5` 开始。水沿镜头深度跨越 AA 起点的位置由投影决定；不将河床深度、浅水、岸线或手绘矩形当作近水。
- 同一 leehowpc / DX12、release、无私有资产的父／候选 PNG 配对；锁定世界、相机、分辨率、固定 tick、水面和照明配置。单采样运行专用门禁，关闭 TAA/TAAU、bloom、自动曝光及带邻域扩散的后处理，避免由后处理把远水差异传播到近水陆地。保留常规多机位渲染证据，但不要把它与单采样遮罩混用。至少选一张同时看到近水和远水的镜头（可从 Rivervale 的 `lakeside` 开始，实际覆盖由计数确认）。
- 同镜头、同绘制尺寸额外捕获可见水面的 coverage、线性视深和 `fw`（探针必须复用水面光栅化、深度测试及遮挡，含顶点位移，并在同一片元四元组上计算导数）。水面不写入供 SSR／折射读取的预通道深度，不能直接用那张深度贴图当水面的深度遮罩。用实际水面贡献定义 coverage：深度测试通过、最终对颜色有非零贡献的水片元；完全被遮挡的水不计入。记录父／候选覆盖并对齐水面几何深度和足迹；若无法归类，不得静默丢弃该像素。若出现多层水面，需为所有有贡献的片元保留分类；允许区不能覆盖任何有近水贡献的像素。
- `near = 有可见水贡献且任一该片元 fw <= F`；`far = 有可见水贡献且其片元均 fw > F`；`non_water = 无可见水贡献`。掩码来自覆盖／深度和投影足迹，不从颜色差反推。比较解码后的无损 RGB，任一通道不同即记 1 px：**near 变化 = 0，non_water 变化 = 0，所有变化像素都在 far**。主水面镜头应有非空 near 和 far；至少一个固定镜头应有可观测的 far 差异，否则没有验证滤波实际生效。逐镜头保留三类像素总数和变化数、最大通道差、遮罩／差分图、成对原 PNG 与同镜头 JPEG 对照。无水机位须为全帧零差。
- 现有 CPU 着色器测试可以检查冷热源码字节相等和 Naga 合法性，但不能取得水面深度或证明像素不变；缺实拍或无非空有效掩码时，门禁保持未验证，不接受新基线。

[WGSL 导数规范](https://www.w3.org/TR/WGSL/#derivatives)要求在一致控制流中求屏幕导数；此处在水片元入口求值。[PBRT 的程序噪声实现](https://pbr-book.org/3ed-2018/Texture/Noise)同样用屏幕微分逐频带衰减，但其频率参数不同；两者只支持实现思路，不替代本项目逐像素验收。
