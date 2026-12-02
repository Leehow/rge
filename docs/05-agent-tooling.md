# 05 Agent 工具、观测与内容合同

## 1 制作工作流

Agent 的最小工作闭环为：读取 Schema 和项目 → 修改文本内容或生成资产 → 执行静态检查 → 生成可复现预览 → 运行交互测试 → 比较状态与性能 → 保留可审查的修改。开发者可以全程不用场景编辑器。

CLI 操作两类资源，必须分清：一类是本地项目内容，如 prefab、地图装饰、主题和资产；另一类是经后端授权的游戏行为，如移动、交谈、交易。修改场景装饰不等于在 TRPG 后端创建 NPC；真实 NPC、物品和规则对象必须通过后端已有的内容入口或游戏命令创建。不得用开发工具直接改写客户端状态来伪装游戏行为成功。

首版不运行内置大模型，不管理提示词代理，不要求任何 LLM API key。Agent 是调用工具的外部开发者。MCP 可以以后包装相同 command handler；首版先把 CLI 的输入、输出、错误和退出码做稳定。

## 2 命令语法

下列 `agf` 命令是待实现的产品接口。交付包当前可运行的内容校验脚本另见 README；不能把这些目标命令描述为已经安装。

| 命令 | 核心参数 | 成功结果 |
| --- | --- | --- |
| `agf doctor` | `--json` | 工具链、图形适配器、中文字体、可选 Blender 的实际能力报告 |
| `agf project init` | `--path DIR --template map-rpg` | 创建具有 2D/3D profile 的最小项目和内置示例资产 |
| `agf project check` | `--project FILE --json` | Schema、符号引用、坐标、资产依赖和来源检查 |
| `agf asset inspect` | `--source FILE --json` | 类型、哈希、尺寸、节点、clip、扩展与依赖，仅读取 |
| `agf asset import` | `--project FILE --source FILE --entry FILE --json` | 验证并复制源文件，登记一个 AssetManifest 条目 |
| `agf asset build` | `--project FILE --recipe FILE --json` | 执行允许的内置 recipe，生成 PNG 或 GLB 及构建报告 |
| `agf asset cook` | `--project FILE [--asset-id ID] --json` | 生成带内容哈希的运行时资产和索引，原子发布 |
| `agf asset lint` | `--project FILE [--asset-id ID] --json` | 检查已登记及已构建资产，不修改文件 |
| `agf asset preview` | `--project FILE --asset-id ID --profile 2d或3d --out DIR --json` | 2D 透明底预览或 3D 多视角预览，加结构化质量报告 |
| `agf scene replace` | `--project FILE --scene-id ID --source-file FILE --expect-sha256 HASH --json` | 用校验通过的新 SceneDefinition 原子替换一个场景文件 |
| `agf run` | `--project FILE --profile 2d或3d [--watch]` | 打开原生客户端，连接配置中的后端 |
| `agf capture` | `--project FILE --snapshot FILE --profile 2d或3d --camera ID --out DIR --json` | 固定逻辑状态的离屏图片和 inspection 报告 |
| `agf replay` | `--trace FILE --json` | 无 GPU 重放消息，输出末尾 revision、状态摘要和错误 |
| `agf test plan` | `--changed-files FILE --json` | 根据变更路径、依赖和共享合同返回必测 suite、原因、所需设备及未覆盖风险 |
| `agf test run` | `--suite FILE --out DIR --json` | 按 agf-test/0.1 运行案例，生成状态、语义断言、trace 与按能力要求产生的截图 |
| `agf test replay` | `--bundle DIR --out DIR --json` | 重放失败证据；校验版本/内容/能力，无法精确复现时明确说明 |
| `agf test baseline propose` | `--run DIR --out DIR --json` | 生成旧图、新图、差异、原因与指标候选；不更新已接受基线 |
| `agf test baseline accept` | `--proposal FILE --review-record FILE --json` | 校验审查记录及绑定 hash 后接受明确范围的基线，保留历史 |
| `agf bench` | `--project FILE --case bench_2d_small或bench_3d_small或bench_sync或bench_session --out DIR --json` | 按 06 的唯一基准定义产生逐帧数据和汇总 |
| `agf package` | `--project FILE --target TARGET --out DIR --json` | 组装客户端及必要内容，生成资产来源清单 |

表中“或”表示枚举选择，实际参数分别为 `2d`、`3d`、`bench_2d_small`、`bench_3d_small`、`bench_sync`、`bench_session`，不是含汉字的 shell 参数。路径用独立参数传入；不要把用户提供的路径拼成 shell 字符串执行。

`asset import --entry` 读取符合 content Schema 中 `Asset` 定义的单项 JSON。条目中的 source.path 是复制后相对项目根的目标位置，source.sha256 是期望的源内容哈希；使用 inspect 获得。导入必须检查哈希并在目标已存在且内容不同时报冲突。它不自动选择一个未知资产的许可，也不覆盖源文件。复杂格式先经外部工具转换到支持的格式，再导入。

`asset build` 只生成产物与 build report；Agent 随后使用报告构造或更新 manifest，再执行 cook。这样构建步骤不会在未审查元数据时悄悄改变项目引用。内置 recipe 只允许 `builtin.token`、`builtin.house`。Blender 脚本由外部开发流程执行，其 GLB 产物走普通导入。

`scene replace` 的 expected hash 指原场景文件的原始 UTF-8 字节 SHA-256，格式为 `sha256:...`。目标内容变化时返回 `CONTENT_CONFLICT`，不能覆盖他人修改；跨文件修改先由 Agent 在 git 工作区完成，再执行整体 check。首版不实现自定义多文件事务数据库。

## 3 统一输出和退出码

普通一次性命令在 `--json` 模式下只向 stdout 写一个最终 JSON 对象；进度和诊断写 stderr。长期 `run --json` 使用带 `kind` 字段的 NDJSON，一行一个完整 JSON，第一行报告进程启动，最后一行报告退出。不要把彩色日志混入 JSON 输出。

```json
{
  "schema_version": "agf-tool/0.1",
  "ok": false,
  "command": "project.check",
  "errors": [
    {
      "code": "ASSET_NOT_FOUND",
      "file": "prefabs.json",
      "pointer": "/prefabs/1/profiles/3d/asset_id",
      "message": "所引用的资产不存在",
      "related_id": "prop.door",
      "retryable": false
    }
  ],
  "warnings": [],
  "artifacts": [],
  "metrics": {}
}
```

报告使用 `errors`、`warnings` 数组和 `artifacts` 路径清单；`ok=true` 必须意味着该命令的所有必需步骤完成。单个资源失败时整体不得无条件报告成功。`pointer` 是 JSON Pointer；全局错误可省略 file、pointer、related_id。错误码稳定，message 默认中文。

| 退出码 | 含义 | Agent 下一步 |
| --- | --- | --- |
| 0 | 成功 | 继续下一阶段 |
| 2 | 参数、Schema 或内容错误 | 根据错误位置修正输入 |
| 3 | 文件或资源不存在、依赖不满足 | 修复引用或补全资源 |
| 4 | 后端连接或同步失败 | 检查状态和日志，不重做未知游戏行为 |
| 5 | 没有可用 GPU、图形能力或窗口系统 | 可继续纯数据工作，不能宣称视觉验收通过 |
| 6 | 内容 hash 冲突 | 重新读取并合并内容 |
| 7 | 测试或性能门禁不通过 | 读取断言与指标，修正后重跑相关测试 |
| 8 | 运行时内部错误 | 保留最小复现与日志 |

主要错误族包括 `SCHEMA_INVALID`、`COUNTER_INTEGER_ENCODING`、`CONTENT_CONFLICT`、`ASSET_NOT_FOUND`、`ASSET_LOAD_FAILED`、`UNSUPPORTED_ASSET_FEATURE`、`UNSUPPORTED_MAP_FEATURE`、`INVALID_COORDINATE`、`STREAM_GAP`、`REVISION_MISMATCH`、`GPU_UNAVAILABLE`、`READINESS_TIMEOUT`。具体协议拒绝码见 03。未知错误也必须含稳定的上层 code 与诊断详情。

## 4 文件和符号解析

`project.agf.json` 所在目录就是项目根。其 `asset_manifest`、`prefab_catalog`、`scene_files` 以及这些文件中 source.path 均相对项目根解析，而不是相对各自文件夹解析。仓库中的 `examples/content/project.agf.json` 是最小有效例子。

相对路径必须使用 `/`，不得包含绝对路径、盘符、`..`、NUL、换行或符号链接逃逸。所有文件名在大小写折叠后也必须唯一，避免 Windows、macOS 与 Linux 之间出现不同解析结果。读取时先进行路径规范化，再检查最终 canonical path 位于项目根以内；不能只用字符串前缀检查。

资产由 `asset_id` 引用，prefab 由 `prefab_id` 定义，ViewEntity.prefab 指向该键。SceneDefinition.map_asset_id 在 v0.1 专用于 2D tilemap；3D 以 scene bounds 生成基础地面，并加载 decorations 与后端实体。项目名、文件名、界面显示标签都不能冒充稳定 ID。

规则与优先级为：

- **wire 格式**以 `schemas/agf-v0.1.schema.json` 为准；顺序、权限、原子性等语义以 03 为准。
- **内容格式**以 `schemas/agf-content-v0.1.schema.json` 为准；空间、导入与变换语义以 02、04 和本节为准。
- **产品范围与验收**以 01 和 06 为准。不得为了通过 Schema 而删掉产品要求。
- 检测到规范、Schema 与示例互相冲突时，先报告并用最小修订使其一致；不得任选一个解释后掩盖另一个。

Schema 使用 Draft 2020-12。实现应缓存本地 Schema 和 `$id` 映射，禁止校验时从网络下载 `$ref`。既有两个 `$id` 为 `urn:agf:wire:0.1` 与 `urn:agf:content:0.1`。公开数据不包含 renderer 的序列化 GPU 类型。新增测试格式使用 `urn:agf:test:0.1`，独立于前两个格式。

Rust DTO 是实际 codec；Schema 约束数据形状，语义 validator 约束跨字段关系。首版可手写 DTO 并对照已冻结 Schema；后续如使用 schemars，必须显式检查生成物差异，不能让自动生成覆盖既定协议。

## 5 内容字段的补充语义

### 5.1 Project

必需字段为 schema_version、kind、project_id、title、locale、asset_manifest、prefab_catalog、scene_files、default_scene_id、default_profile 和 backend。`ui` 为可选对象，缺省是 `font_asset_ids=[]`、`scale=1`、`theme=dark`。空字体列表表示使用随客户端分发的已许可中文默认字体，不表示可以假设操作系统自带合适字体。

backend.url 只接受 HTTP/HTTPS URL；明文 HTTP 默认仅允许 loopback。本机示例使用 4317 作为可覆盖默认端口，端口冲突时报告错误，不能占用或关闭未知进程。token_env 只保存环境变量名称，不把认证 token 写进项目或截图报告。

### 5.2 AssetManifest 与导入描述

Asset.source 为 `file` 或 `builtin`。file 必须含 source.path 和 source.sha256；builtin 只引用打包的 token、cube、plane、house。`asset_type=image` 必须给出 image 导入对象；`asset_type=gltf` 必须给出 gltf 导入对象。空 frames 表示整张图片，空 clips 表示没有动画。

image.frames 的 `rect_px=[x,y,width,height]` 使用图片左上角原点，x 向右、y 向下；宽高必须大于零且矩形不超出源图片。`pivot_px` 相对当前帧左上角，必须在帧内；若提供它，则代替 prefab.pivot 的 2D 锚点，不能两次叠加偏移。image.clips 按逻辑 clip_id 映射 `frame_ids`，每帧时长读取 frames.duration_ms。

gltf.scene_index 和动画 animation_index 必须实际存在。gltf.clips 将逻辑 clip_id 映射到唯一 animation_index；VisualState.clip 和一次性 animate 事件都用逻辑 clip_id，不直接猜测可能重名的源动画名称。引用缺失或有 required extension 不支持时必须明确失败。

生成器版本、依赖 hash、归一化步骤、导入器版本、目标 profile、产物 hash、警告等写入机器生成的 build/cook report，避免维护两份互相漂移的手写 metadata。provenance 保存来源、作者、许可和署名要求；示例使用 `LicenseRef-Project-Original` 表示项目原创来源，发布前应落实为项目自己的明确许可文件。

### 5.3 Prefab 与变换

每个首版 prefab 必须同时包含 `profiles.2d` 和 `profiles.3d`。这是一项首版示例与通用内容的约束；未来仅单模式项目可通过新的内容版本扩展，当前不能以缺失 profile 作为“支持 2D/3D”。

VisualBinding.size 是 `[width,height,depth]` 的目标显示包围盒尺寸，单位为 map unit，不是缩放倍率。2D 第三项固定为 1；3D 根据已归一化源包围盒进行轴向 fit。若源某轴零厚度，该轴目标尺寸只能为零。骨骼角色必须保持各非零轴相同缩放比，防止意外变形。

pivot 为源包围盒中的归一化锚点 `[0..1]`。3D 底部中心为 `[0.5,0,0.5]`，2D 底部中心为 `[0.5,0,0]`。root_rotation_rad 顺序为先 X、再 Y、再 Z；使用列向量时为 `Rz * Ry * Rx`。3D 根变换为 `T(anchor) * Ry(yaw + state_rotation) * Rroot * Sfit * T(-source_pivot)`；2D 使用对应的 Z 轴旋转。资产导入完成的坐标修正不得在这里重复施加。

拾取代理的 size/offset 都是 map unit，offset 为对象视觉 anchor 下的局部 xyz。rect 为 `[宽,高]`，circle 为 `[半径]`，box 为 `[宽,高,深]`，capsule 为 `[半径,总高度]`。代理几何以自身中心为原点；底部 anchor 的 box/rect 需要 offset.y 等于高度的一半，不能默认都填零。capsule 总高不得小于直径。

mode=alpha 只适用于 2D，threshold 用源纹理 alpha，忽略边框和选中高亮；mode=ignore 不产生拾取命中。behavior=target 产生候选目标，block 消费命中并挡住后层，passthrough 允许继续检查后层。最终游戏目标仍要求 `pickable=true` 且有 object_id；视觉遮挡和目标授权是两件事。

VisualState 缺省 `loop=true`、`speed=1`、白色 tint 与零 rotation_offset。fallback_state 只能指向同一 binding.states 中的键，并且不得形成环。没有 clip 的状态依然有效，如示例门通过非对称形状、旋转和颜色区分开闭。丢失 clip 时显示静态最终状态并给出资源诊断，不能因此改变后端逻辑。

### 5.4 Scene 和相机

bounds 必须满足 min_u < max_u、min_v < max_v。至少有一个 2D 正交相机和一个 3D 相机。camera 的 distance、ortho_height、near、far 均为 map unit，3D 乘 meters_per_map_unit，2D 的平面跨度乘 pixels_per_map_unit。near 必须小于 far，controls 各 min 小于等于 max；focus 不随 profile 改变含义。

3D 相机的 yaw/pitch 表示望向 focus 的方向：`d=(sin(yaw)*cos(pitch), sin(pitch), cos(yaw)*cos(pitch))`，相机位置为 `focus-d*distance`。负 pitch 表示向下看，零 yaw 朝 +v。透视相机使用 fov_y_rad；正交相机使用 ortho_height，另一项保留但不参与投影。2D 固定俯视，orbit 的 yaw/pitch 不改变地图轴向。

Scene.environment 未提供时采用示例中的灰色清屏、环境亮度 100、方向光 15000 lux、yaw 0.7、pitch -0.8 和开启阴影；这些是项目默认画质配置，不是物理精确性承诺。玩家偏好可关闭阴影；性能测试必须固定配置。2D 渲染忽略 3D 光照并保留清屏颜色。

### 5.5 Recipe

两种 recipe 都固定 `generator_version="1"` 并记录 seed。token 参数为 size_px、shape、fill_color、border_color、border_px；border_px 必须小于 size_px/2。house 参数为 width_m、depth_m、wall_height_m、roof_height_m、wall_color、roof_color；形状为矩形墙体加双坡屋顶，原点位于底部中心，+Y 向上，+Z 为正面。不自动生成房间规则、可进入区域、门交互或碰撞判定。

内置几何与光栅生成器只使用参数和 seed；相同工具版本、相同输入重复执行应输出相同文件 hash。首版避免生成时间戳、随机 UUID 等非确定字段。外部 AI 图片/模型则保留实际产物、模型与参数、来源和 hash，不承诺同一提示词可再次得到同一文件。

### 5.6 角色化资产：查询、导入与项目锁文件（ADR-023，2026-11-25）

引擎提供角色要求、解析顺序和导入工具；资产归项目所有，由 agent 自己查找、声明许可后导入。引擎不列第三方来源。细节见 docs/12 §8，这里只写命令合同。

| 命令 | 作用 | 联网 |
|---|---|---|
| `agf assets roles [ROLE]` | 角色词表与要求（`assets/roles/asset-roles.json`） | 否 |
| `agf assets search [QUERY...] [--project DIR] [--source S]` | 已安装候选：项目导入、随引擎扫描、生成资产、引擎生成器 | 否 |
| `agf assets resolve --world FILE` | 世界用到的每个角色在当前策略下的选择与 `missing:` 建议，不建几何 | 否 |
| `agf assets import --project DIR --id ID --role ROLE --license ID --source URL (--input PATH \| --fetch-list FILE \| --url X.glb) [--yes]` | 取得 → 读 glTF → 按角色处理（LOD、卡片、impostor、风权重）→ 校验要求与许可白名单 → 装入 `<project>/.assets/<id>/`，写锁文件 | 仅 URL 输入且带 `--yes` |
| `agf assets fetch --all --project DIR [--yes]` | 按锁文件重新取得输入、重处理、逐文件核对产物哈希 | 缓存缺失且带 `--yes` |
| `agf pack build <项目目录 \| 清单.json> [--out DIR\|X.tar]` | 确定性构建 `agf-pack/0.1` 包（默认输出 `AGF_PACK_DIR`），过再分发闸门，生成 `LICENSES.md` | 否 |
| `agf pack add <目录 \| pack.json \| https URL> --project DIR [--yes]` | 显式安装：报体积、校验全部哈希、锁文件记 `pack:<id>@<version>` | 仅 URL 且带 `--yes` |
| `agf pack verify (--project DIR \| 包目录)` | 逐文件校验包与项目导入 | 否 |
| `agf pack list [--project DIR]` | 项目引用的包与本机已有的包 | 否 |
| `agf demo <world> [--yes] [--out DIR] [--no-render]` | 补装示例项目的包与导入，再渲染英雄镜头 | 需要时且带 `--yes` |

- `--license` 必填，由 agent 按来源页核实后声明，工具从不推断；不在项目 `allow_licenses` 里的许可在导入时拒绝（`LICENSE_NOT_ALLOWED`）。
- 下载前先输出计划（文件数、MB、未知大小数）；没有 `--yes` 只输出计划、不下载。下载进机器缓存 `AGF_ASSET_CACHE`（默认 `~/Library/Caches/agf/assets`，`<host>/<path>` 布局）。
- 失败码：角色要求不满足 `ROLE_REQUIREMENTS_NOT_MET`（附逐条违规与实测值），处理结果与锁文件不一致 `NOT_REPRODUCIBLE`，输入哈希不符 `ASSET_HASH_MISMATCH`。
- 锁文件 `<project>/assets.lock.json`（当前 `rge-project-assets/0.2`）入 git；`.assets/` 不入 git。项目包引用统一由 `agf_assets::project_assets::ProjectAssets::open` 解析，热重载也使用它返回的监听路径。相对路径以 `AGF_PROJECT_ASSETS` 或项目 `asset_dir` 为根；机器本地路径只查记录位置。仅旧版 `rge-project-assets/0.1` 的机器本地路径在记录位置缺少包清单时可回退到 `AGF_PACK_DIR/<目录名>`；仍须匹配包引用及清单 SHA-256。新版不回退：请在记录位置安装锁定的包，或有意更新锁定记录。构建报告 `stats.asset_resolution` 与世界诊断给出每个角色的来源、原因和缺口。
- 包构建失败码：许可或生成器不在再分发表里 `unknown to the redistribution gate`；包校验失败 `pack.verify` 返回 `ok:false`、退出码 7。
- 导入工具在 `tools/asset-import`（独立 crate，meshoptimizer 绑定只在它的 Cargo.lock 里，不进引擎依赖）；`agf assets import/fetch` 依次找 `AGF_ASSET_IMPORT_BIN`、`agf` 同目录的 `asset-import`、否则 `cargo run --release` 该工具。

## 6 内容 hash 与 cook 的边界

`content_hash` 用于握手识别同一份逻辑内容，不等于程序版本，也不等于一张渲染截图的 hash。v0.1 的 `agf-content-sha256-v1` 算法按以下步骤实施：

1. 收集 asset manifest、prefab catalog、所有 scene 文件，以及其中 `source.kind=file` 的递归源文件依赖；去重并按 UTF-8 路径字节升序排列。
2. 不包含 project.agf.json 中的 URL、认证环境变量、默认 profile、窗口偏好；project_id 在握手中单独校验。未被 manifest 引用的 recipe、缓存、日志和临时文件也不进入集合。
3. 对每个原始文件字节计算 SHA-256。索引前缀为 ASCII `AGF-CONTENT-1` 加换行。
4. 每条索引写入 `relative_path + NUL + lowercase_hex_sha256 + LF`，最后对整个索引字节计算 SHA-256，结果以 `sha256:` 前缀表示。
5. 提交 content.lock，记录算法名、路径和每个文件 hash；发行校验另对 cooked 文件做完整性检查。

采用文件原始字节意味着修改空白也会改变 hash，这是允许的。首版不要求 Python、Rust、JavaScript 对任意浮点 JSON 进行完全一致的“语义规范化”。跨语言适配器读取 content.lock 就能使用相同 hash。

cook cache key 包含源与所有递归依赖 hash、导入配置、工具版本、目标 profile 及必要的构建选项。目标平台相关纹理或 GPU 缓存使用不同 key。源、产物、登记内容三者分开保存；先写临时输出，校验成功后原子更新索引。生成失败保持上一份可用产物，不能留下半包资源。

## 7 观测与视觉验证

### 7.1 可观察状态

每个可截图 frame 绑定 `{frame_id, session_id, epoch, scene_generation, seq, revision, tick, content_generation, viewport, profile, render_profile, execution_path}`。运行中 `inspect` 读取同一 frame stamp 的数据，不能拼接前一帧的 UI 与后一帧的 selection。开发接口公开如下只读内容：

| 视图 | 必需内容 | 用途 |
|---|---|---|
| replica | session/epoch/seq/revision、对象 ID 和状态、命令状态 | 判断后端更新是否已应用 |
| presentation | profile、相机、对象变换、屏幕包围框与可见性 | 判断坐标、映射或布局是否错误 |
| interaction | hover、selection、pick 候选及阻挡原因、最近输入所属控件 | 判断没点中、点错或 UI 穿透 |
| ui | 稳定 widget_id、rect、enabled、focus、composition 状态 | 自动点击和焦点断言；不是完整 UI 实现内部树 |
| assets | 依赖 ID、hash、CPU/GPU readiness、generation、失败阶段 | 定位异步资源或热重载问题 |
| render | draw/batch 数、三角形、逻辑资源字节、pipeline key、GPU errors、capture 状态 | 定位绘制错误与资源回归 |

CLI 当前规格不新增一个开放网络调试端口。runner 进程内通过 `Inspector` 接口取数据；`capture`/`test run` 将结果写入文件。长期运行的控制协议将来再设计，不能默认对远程客户端开放测试状态写入。

### 7.2 捕获完成合同


一次 capture 的结果是图片加 inspection.json。后者至少记录引擎版本、content_hash、fixture hash、profile、scene_id、camera_id、分辨率、固定时间、可见对象 ID、各对象屏幕包围框、资源状态与错误。这样 Agent 不仅能看图，还能知道目标是否真的加载、是否可点选。

渲染就绪条件是：必要资产及递归依赖 Ready、场景实例化完成、相机矩阵和布局更新完成、相关 pipeline 不再编译、GPU upload 和本次渲染提交已完成，UI 绘制及所有 readback 完成。预热帧只用于管线/资源准备，不能替代 readiness 屏障，也不能悄悄推进测试固定 tick。每个等待都有上限和错误信息。超时返回 `READINESS_TIMEOUT` 及阻塞对象；禁止用固定 sleep 后截图代替这些条件。

GPU 能力检查与纯数据检查分别报告。`project check`、`replay` 和 protocol/core 测试不依赖 GPU；`capture`、asset preview、交互截图和 bench 必须实际获得图形适配器。没有 GPU 时不生成“看起来像游戏”的替代图片冒充渲染输出。

首次视觉回归采用明确对象检查与少量人工/Agent 图像检查，再对同一硬件和渲染配置建立容差基线。跨 Metal/Vulkan/DX12 不要求逐像素一致；必须验证对象身份、布局、交互与不透明/透明状态一致。截图只是证据之一，不能替代状态断言。

## 8 交互测试如何执行

自研版使用 Rust testkit 加严格的 `agf-test/0.1` 声明式测试合同，字段与执行语义见 [10](10-test-contracts.md)。它不是任意脚本虚拟机：步骤与断言是有限类型，不执行 JSON 中的 Rust、shell、JS 或任意表达式。低层数学、GPU ABI 等测试继续用 Rust 测试代码，不硬塞进 JSON。

测试环境启动符合正式 HTTP/SSE 协议的示例后端，并在客户端注入与真实输入共用的 pointer/key 事件。不能直接调用业务处理函数来证明“鼠标点击通过”。

固定案例先让相机把 MapPosition 投影到屏幕，再在对应像素注入鼠标按下与抬起；检查完整命中路径、选中 object_id 和发出的 PlayerCommand。UI 自动化映射注册稳定的控件 ID、屏幕矩形、enabled 与焦点状态，例如 `intent-input` 和 `action/door.open`。测试点击该控件的实际矩形，而不是绕过 UI 直接发送命令。

输入测试至少覆盖：2D 与 3D 点击同一扇门产生同一逻辑目标；菜单处理后端拒绝；UI 遮挡下的点击不穿透；Shift 多选逻辑对象去重；文字原样送达；重复提交不重复执行；角色正在动画时拾取仍映射正确。IME 的中文候选输入、组合回车和原生窗口焦点，需要在真实目标操作系统上补一次手动 smoke，自动注入字符串不能证明 IME 正确。

测试中的 mock 后端只实现明确的测试状态机，例如门开闭、移动和接收文字；必须标为 demo。不得把基于特定词语的 mock 响应当作真实 TRPG 规则与开放叙事能力。

## 9 Codex 的一次迭代应交付什么

一次工作块应有四项相互关联的结果：实现文件、覆盖该变更实际风险的测试、可重复执行命令、简短证据。协议修改需要 Schema 与正反 fixture；交互修改需要输入到命令的 trace；资产修改需要 recipe 或来源、lint、预览；性能修改需要同一场景下前后数据。

先根据变更影响运行足以覆盖当前风险的快速集合，结果充分后停止扩测；在 06、09 定义的里程碑和发布阶段再运行相关完整门禁。机器状态统一为 `passed`、`failed`、`blocked`、`skipped`、`not_run`，不把能力缺失或没有运行过的项目写成通过。

将阶段结果写入 `docs/progress.md`：当前里程碑、已通过任务 ID、执行命令、产物路径、剩余问题和下一步。遇到没有网络、GPU、真实后端或目标平台时，先完成不依赖它的工作，并留下可复现的阻断信息。不要凭空改掉验收范围，也不要在只完成骨架时宣称首个产品版本完成。


## 10 测试命令的执行合同

`test plan --changed-files` 读取一个 UTF-8 文件，每行一个仓库相对路径，已删除的文件也列出旧路径，重命名同时列出旧/新路径。路径来源可以是 git diff；命令不替用户提交代码。影响映射覆盖生产源码、shader、内容、schema、依赖锁、构建脚本和测试本身；未知目录、重命名不能自动落到“无测试”。规划输出列出为什么选中、为什么排除、最小能力、预计耗时来源以及发布仍需补充的矩阵。

`agf test` 从测试项目根目录执行，当前工作目录就是明确的测试根；`test run` 的 suite 路径相对这个根解析，绝对 suite 路径不改变根且必须规范化到根内。suite 内引用路径遵守第 10 章定义，不自动扫描父目录。运行目录必须是新目录或显式继续同一次 run；不同运行不能覆盖成同一个“通过记录”。每个 case 独立初始化可见状态、资源引用与时钟，按执行范围可复用 Device 但不得共享未清理 selection、命令账本和隐式随机状态。失败优先落盘证据，随后有序清理。退出码与本章第 3 节保持一致。

`--json` 的工具包裹对象保持 `agf-tool/0.1`。完整 `agf-test/0.1` run report 作为 artifact，包裹中 `ok=true` 只在所有必需 case 真正通过、没有必需能力缺失时成立。出现实际断言失败用退出码 7；只有 GPU/window 缺失阻止运行用 5；参数/schema 用 2；需要文件/能力依赖缺失用 3。报告保留每项原因，不能仅靠最终退出码区分所有失败。

`test replay` 校验 suite、消息、资源、shader、配置、工具链和 adapter 记录。语义重放可以在不同 GPU 上运行；图像重放应按相同设备类别基线或按规定容差比较。外部真实服务未被录制、OS 输入法、driver crash 等不能承诺完整重放。原输入与脱敏版本分别标记，删减必要字段导致行为变更时不能宣称相同复现。

`baseline propose` 只生成候选，包括改变的 case、旧/新图与 mask、图像指标、语义与 GPU 校验结果、内容/实现/hash、差异原因和审批状态。`baseline accept` 的 review record 必须引用这个 proposal hash、审查人或独立审查任务、判断理由和接受范围；不能把“我重新生成的图像与自己相同”作为接受理由。细则与初次建立基线见 09、10。该约束是实现产品的质量门禁，不要求用户为每次正常运行或内容编辑另行批准。

## 11 失败分类与修复入口

| 现象 | 先查的证据 | 建议归属 |
|---|---|---|
| 权威 state 不对 | snapshot/patch、seq/revision、原子拒绝报告 | protocol/core 或 backend adapter |
| state 正确而模型位置错 | MapPose、pivot、source bbox、CPU model matrix、相机 | core/assets |
| CPU draw list 正确而图像缺失 | resource generation、pipeline validation、draw统计、attachments | render |
| 场景画面对而点击目标错 | UI capture、ray、pick候选顺序、object映射 | client input/core picking |
| 仅部分平台图像异常 | backend/driver、feature/limit、shader ABI、色彩路径 | render/platform |
| 仅截图错、窗口对 | final_sdr stamp、copy extent、row padding、map完成时刻 | capture |
| 仅随机失败 | 固定seed/tick、晚到任务generation、网络调度、共享测试残留 | concurrency/test isolation |

失败包的最小化过程先保留失败类别与关键断言，再减少对象、消息、资产和输入。必须维护协议顺序前置条件，不能删掉 snapshot 或 sync_complete 后把一种新错误当作原错误。原始 bundle 始终保留；最小化失败不影响原失败报告。Agent 应以证据缩小修改范围，而非同时改 renderer、协议和测试阈值。


## 12 可复现 capture 的参数补充

`agf capture` 可接受 `--tick N --seed N --render-profile reference_v1|standard_v1 --execution-path reference|optimized`。省略时固定 tick=0、seed=0、reference_v1、reference；它是开发可复现截图的默认值。`agf run` 的默认玩家画质为 standard_v1、optimized；不支持时报告能力并允许显式选择 reference_v1，不静默换档。两条路径在报告中保留实际设置。

离线 capture 输入一个有效的 view.snapshot envelope，只读取它的可见 View；不连接后端、不允许提交行动，也不假冒已经获得 online Ready。render readiness 与 session Ready 分开。若要测试真实同步/输入，使用 test runner 或 run 连接正式适配器。capture 在固定 tick 编码帧，等待上传/管线/提交完成再写文件，预热不改变固定动画时间。

GPU capture 证据另含 device_epoch、target_generation 和对应 submission 标识；相同 tick 仍可能有不同 frame_id，不能用 tick 单独关联截图。`agf run` 和 `agf asset preview` 也接受 `--render-profile` 与 `--execution-path`；preview 作为开发预览默认 reference_v1/reference，并报告明确配置。
