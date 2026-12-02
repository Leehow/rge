# AGF 渲染 交互与资产实施规范

设计版本 0.2（自研渲染版）　编写日期 2026 年 11 月 21 日

协议仍为 `agf/0.1`，内容仍为 `agf-content/0.1`；版本号没有因换渲染器而改变。

本文件定义 AGF 首版表现能力、资源导入边界、Agent 制作资产的流程，以及可执行的验收条件。目标是让 Codex 能实现一个原生桌面表现层：同一份后端可见状态和同一份录制，分别用 2D 地图与 3D 地图展示，支持鼠标交互和中文游戏 UI。本文是实现要求，文中的性能预算、导入功能和验收项尚不代表已实现或已通过。

协议字段以 `schemas/agf-v0.1.schema.json` 和协议文档为准；项目、资产清单、表现配置及 recipe 的字段以配套 content schema 为准。CLI 的精确命令、参数、退出码和 JSON 返回值由 Agent 接口文档统一定义。本文不另行创造第二套文件格式或命令语法。

## 1 固定技术决策与包边界

### 1.1 首版技术路线

首版使用 Rust + wgpu + WGSL 自研渲染器；winit 提供原生窗口和平台事件，egui、egui-winit、egui-wgpu 提供原生玩家 UI 接入，glam 提供数学运算，gltf/image 等库负责公共格式解析。AGF 自己拥有场景表现、资源生命周期、绘制队列、渲染 pass、材质、动画、拾取和截图的实现。没有可视化编辑器依赖，也不使用 WebView/HTML 作为玩家界面。

wgpu 提供跨图形 API 的设备、队列、资源和命令能力，不替 AGF 决定游戏场景与渲染结构。[S1] wgpu 30.0.2、egui 系列 0.37.0、winit 0.30.13 是本次查阅时的候选；M0 仍必须验证兼容 feature、工具链、原生窗口与离屏渲染，再提交 Cargo.lock。游戏 UI 与场景渲染共用一个 Device/Queue；egui-wgpu 使用格式明确的末级合成目标，避免颜色空间误用。[S2][S3]

自研范围从 wgpu 之上开始。首版不重写 Vulkan/Metal/DX12 绑定，不另建通用 ECS、反射语言、可视化材质图或渲染图编译器。使用类型明确的 Rust 数据与固定 pass 列表，先得到可调试、可测量的实现；实验功能按 [08 自研渲染器](08-renderer.md) 扩展。

### 1.2 六个生产 crate 的职责

| crate | 与本规范相关的职责 | 必须保持的限制 |
| --- | --- | --- |
| `agf-protocol` | 可序列化协议类型、消息校验与稳定标识 | 不依赖 egui、wgpu 或图形设备 |
| `agf-core` | ViewStore、状态归约、可见状态查询、纯数据表现解析和交互语义 | 不保存 GPU 句柄；不要求窗口或 GPU |
| `agf-assets` | manifest、recipe、导入、标准化、缓存、lint、资源打包 | 离线数据工作可独立运行；不承担游戏规则 |
| `agf-render` | wgpu 设备、GPU 资源、WGSL、绘制队列、pass、离屏目标和 readback | 不发业务命令，不读后端连接，不依赖窗口事件 |
| `agf-client` | winit 生命周期、网络、egui、输入路由、相机控制及 core/render 整合 | UI 通过 render 提供的单一 GPU context 和最终目标绘制 |
| `agf-cli` | 将用户或 Agent 的请求交给各服务，汇总结构化结果 | 不复制导入、渲染和协议业务逻辑 |

另设开发测试包 `agf-testkit`，承载夹具、虚拟时钟、故障注入和验收 runner；它不进入玩家运行的必需依赖。离线 lint 和协议回放不能因为模块关系而初始化 GPU。模块级所有权和逐帧接口见 02 与 08，测试方法见 09。

## 2 首版范围

### 2.1 必须实现的表现

| 领域 | 首个可发布版本必须交付 | 明确的后续能力 |
| --- | --- | --- |
| 2D 地图 | 原生正俯视、有限正方格地图、静态图层、sprite、角色 token、逐帧动画 | 六边格、等距 tile importer、无限地图与复杂骨骼 2D 动画 |
| 3D 地图 | 有限平面或室内地图、GLB 模型、基础 PBR、方向光、阴影、正交或透视相机 | 大世界地形、自动 streaming、虚拟纹理、复杂全局光照 |
| 共用交互 | 单选、Shift 多选、悬停、地图位置输入、后端动作、自由文本意图 | 框选、复杂 RTS 编队操作、编辑器 gizmo、任意手势系统 |
| 游戏 UI | 中文叙事、输入框、对象详情、列表、动作、状态、提示 | 通用网页布局、任意运行时组件代码、可视化 UI 编辑器 |
| 动画 | Sprite clip、GLB 静态模型、简单 node/skin clip 播放 | IK、布料、通用动画重定向、复杂 blend tree |
| 资产 | 受限公共格式导入、符号资产 ID、生成 recipe、lint、预览 | 所有公共资产格式的无损导入 |
| 自动化 | 数据验证、无窗口渲染截图、固定场景回放、结构化报告 | 全自动判定美术风格优劣 |

同一后端不必使用 ECS，也不必知道 wgpu。客户端只消费当前观察者被允许看到的状态。展示动画、本地相机、UI 状态和选择状态由客户端持有；规则、骰子、物品增减、移动合法性与世界事实始终由后端持有。

### 2.2 2D 与 3D 一致性的含义

必须准备一个示例后端或录制，其中至少包含角色、可交互对象、移动、对象状态变化、叙事和可见性变化。使用 content schema 中的 `2d` 与 `3d` 两套表现配置播放同一份输入，证明对象身份、后端命令、可见状态和最终 ViewStore 一致；它们分别对应正俯视地图和 3D 桌面地图。

允许两个模式分别启动。首版不要求运行中无缝切换、不要求同时显示两个窗口，也不要求由 2D 图片自动产生 3D 模型。切换表现配置不会改变后端规则或生成第二套存档。

### 2.3 素材缺失与暂未加载

已经通过清单验证但尚在异步加载的资源，可以显示稳定占位形状和加载状态。资产缺失、引用错误和不支持的导入特性必须产生结构化错误；不得把“永远显示占位符”算作该资产验收成功。

开发运行可以在非关键装饰资产失败后继续显示诊断。发布验证或固定测试场景中的必需资源失败，必须使该场景验收失败。两种行为要由明确运行模式决定，不可随机忽略。

## 3 地图坐标与资产坐标

### 3.1 唯一逻辑地图坐标

后端可见对象使用 `pose {u,v,h,yaw_rad}`，其 Schema 类型为 `MapPose`。其中 `u/v/h` 是逻辑地图位置，`yaw_rad` 是朝向；只需要位置的消息使用 `MapPosition {u,v,h}`。

- `u`：向右或向东为正。
- `v`：向下或向南为正。
- `h`：高度向上为正。
- `yaw_rad`：绕 3D 世界 +Y 轴的右手旋转弧度。

场景必须明确 `meters_per_map_unit` 与 `pixels_per_map_unit`。图像像素不等于游戏距离，地图格数也不自动等于米。TRPG 可以在适配层把一格映射为特定距离；客户端不自行解释游戏规则中的速度、射程或行动点。

| 表现 | 映射约定 |
| --- | --- |
| 3D | `(x,y,z)=(u,h,v) × meters_per_map_unit`，地面为 XZ 平面，Y 向上 |
| 2D | `(x,y)=(u,-v) × pixels_per_map_unit`，sprite 排序深度单独计算 |
| 正方格中心 | `u=grid.origin.u+(col+0.5)×cell_size`、`v=grid.origin.v+(row+0.5)×cell_size` |
| 屏幕坐标 | 左上角为原点，x 向右、y 向下；包含 viewport 偏移与 DPI 换算 |
| 指针到地图 | 必须使用当前相机、viewport 和逆映射，不允许由窗口大小硬编码比例 |

默认 `yaw_rad=0` 对应地图 +v，即 3D +Z；`+π/2` 对应 +u。2D sprite 的规范零朝向为地图下方，其 XY 渲染平面的 `rotation_z` 与 `yaw_rad` 同号。模型或贴图原始前向由资产标准化或 prefab 根变换修正；sprite 方向图集按同一角度约定选帧。

所有位置、尺度和旋转必须是有限数值。零尺度、负尺度或极端尺度是否接受由 content schema 和 lint 明确；首版对可交互运行时对象默认只接受正尺度。非法数据不得传入 GPU 矩阵后才报错。

### 3.2 2D 深度不是后端高度

2D 渲染顺序按显式图层、图层内排序规则、脚点位置和稳定标识确定。固定地面层、对象层、遮挡层、标记层分别处理。不能将后端 `h` 直接写成 sprite 的 Z 并期望同时解决楼层、遮挡和排序。

角色与竖立物件默认以脚点为 anchor。`v` 较大的角色在相同对象层内位于前面；同位置使用稳定对象 ID 消除闪烁。地图楼层是内容中的可见楼层选择或明确场景关系，不由 Z 缓冲隐式推断。

### 3.3 glTF 与导出工具

glTF 采用右手坐标、+Y 向上和米单位；其节点名称不保证唯一。[S5] AGF importer 保留 glTF 的规范坐标，不隐式加一套引擎前向变换。来自 Blender 等作者工具的差异在导出或 prefab 根修正中处理一次；cook 报告记录坐标处理过程。

坐标验收资产必须非对称：带标号轴、只在一侧的门、明确正面箭头。仅用立方体验收不能发现左右镜像或前后颠倒。

带骨骼或动画的资产不得盲目应用所有根变换。优先把比例、pivot 和朝向修正在表现 wrapper 上，保留源骨架和 inverse bind 数据。源资产始终保留，标准化结果单独输出。

### 3.4 尺寸 pivot 与变换顺序

`VisualBinding.size=[width,height,depth]` 表示目标包围盒尺寸，单位为场景 map unit，不是无量纲 scale。2D 读取 width/height，第三分量固定为 1；3D 读取三个分量。目标尺寸是模型根修正和对象 yaw 之前的本地尺寸。

`pivot` 是源包围盒内的归一化 anchor，每个分量在 0 到 1 之间。3D 默认 `[0.5,0,0.5]` 即底面中心；2D 默认 `[0.5,0,0]` 即底边中心，第三分量不参与平面计算。2D 的归一化 Y 从底部向顶部增加，不是图片的 y 向下坐标。

源 anchor 计算为 `source_min + pivot × source_extent`。3D 的目标尺寸乘 `meters_per_map_unit` 后，与源模型的米制包围盒比较得到 `Sfit`；2D 的目标尺寸乘 `pixels_per_map_unit`，再与图片或当前帧的像素尺寸比较。源包围盒某轴零厚度时，只允许目标该轴也为 0，不做除零缩放。蒙皮角色的三个缩放比例必须一致；不能通过非均匀拉伸让动画骨架迁就错误目标尺寸。

`root_rotation_rad` 按 X、Y、Z 顺序应用；列向量约定下为 `Rz × Ry × Rx`。最终 3D 变换按以下顺序组合：

`T(anchor) × Ry(yaw_rad + state.rotation_offset_rad) × Rroot × Sfit × T(-source_anchor)`。

2D 使用对应的 Z 轴平面旋转；其 root rotation 的 X/Y 分量必须为 0。省略的 state rotation 视为 0。资产根朝向只修正一次，动画在上述展示根的 child 内播放。

若 atlas 帧声明 `pivot_px`，它是当前帧内从左上角开始、x 向右 y 向下的像素 anchor，优先于 binding 的归一化 pivot；先转换成渲染平面的本地坐标再计算变换，不把两种 pivot 叠加。没有帧 anchor 时使用 binding pivot。

## 4 表现对象与自有资源生命周期

### 4.1 稳定 ID 映射

客户端维护稳定 `ViewEntity.id` 到自有 `PresentationNode` 及其绘制子项的映射。可视对象通过 `object_id` 关联后端逻辑对象；一个游戏对象可拥有身体、图标、文字、选择环等多个可视 child。`PresentationHandle {slot,generation}` 与 GPU 资源句柄都是瞬时运行时标识，不得写入协议、资源包、存档或外部 Agent 返回值。内部可以将 `ViewEntity.id` 称为 view ID，但不能因此在 wire 数据中新造 `view_id` 或 `subject_id` 字段。

GLB 加载产生的 mesh child 必须回溯到其所属 view root。点击角色衣服或房屋窗户时，发出的仍是该可视对象对应的稳定目标；只有 content 明确声明的独立子对象才能成为独立交互目标。

### 4.2 更新与销毁

ViewStore 接受协议更新后，客户端在帧边界生成表现差异：创建、更新、移除和可见性变化。采用按稳定 ID 的增量 reconcile，不得每收到一个 patch 就重建整个场景。

渲染器不得阻塞协议接收等待资产加载。表现 root 可以先创建，资源完成后替换其展示 child。场景切换、对象删除和视图重置后，异步加载结果必须检查当前场景代次和对象存活状态，禁止把过期资源重新挂回已经删除的对象。

对象移除必须同时清理：渲染 child、选择、悬停、目标提示、正在播放的对象效果、拾取代理和关联 UI 详情。引用计数仍被其他对象使用的共享资源不应被提前释放。

### 4.3 静态地图与后端对象

地图包可以包含公开的地板、墙壁、植被等静态表现内容。与规则有关的门锁、物品、NPC、隐藏通道或剧情线索由后端提供状态与可见性；不能根据贴图颜色、文件名或 object name 猜测其规则含义。

内容版本 0.1 的 `SceneDefinition.map_asset_id` 专指 2D tilemap，可以为 null。3D 默认根据 `bounds` 生成地面平面，室内墙体与其他静态模型由 `decorations` 引用 prefab。动态门、NPC 和物品由 ViewEntity 创建。两种模式共用场景 ID 与坐标，但不要求用一个地图源文件自动推导全部 2D/3D 美术。

规则上的阻挡区和客户端的拾取代理是不同概念。静态地图中的对象属性可以用于作者标记和适配器映射，但不自动成为移动合法性的权威依据。

## 5 2D 渲染实现要求

### 5.1 Tilemap

首版 Tiled importer 输出 AGF 内部地图数据，再由客户端生成分块 mesh。首版固定每块 32×32 格；后续可通过版本化导入设置调整。固定测试和 cook 报告必须记录该值，不能向既有 project schema 私自添加字段。

禁止为每个地面 tile 创建独立表现对象或独立 draw call。按“图层 × chunk × 材质或 atlas”组织 mesh 与资源句柄；空格不生成 quad；重复 tileset 共用纹理。变更时仅重建受影响的 chunk。摄像机视锥之外的 chunk 必须能够被裁剪。

复杂竖立物件和动态角色不必烘焙进地面 chunk，它们可以是独立 sprite。图层有透明遮挡时，绘制顺序与鼠标命中顺序必须一致。不能因为批处理把本应在角色后面的树冠画到前面。

### 5.2 Sprite 与 atlas

支持独立 PNG 和 PNG 加帧清单，使用 `Asset.image` 的 `sampler`、`frames` 与 `clips`。帧的 `rect_px=[x,y,width,height]` 以源图左上为原点；`pivot_px` 是可选的帧内 anchor；`duration_ms` 是该帧持续时间。`clips` 的键是逻辑 clip ID，值中的 `frame_ids` 决定帧序。没有 frames 表示整张静态图片；有 frames 但没有活动 clip 时使用清单第一帧。首版不支持旋转帧和自动裁边帧；遇到这类源数据必须转换为支持形式，或明确报不支持。

语义 lint 必须拒绝 width/height 为 0、rect 超出源图、pivot 超出当前帧、重复 frame ID 和 clip 引用不存在帧。JSON Schema 校验通过并不能代替这些依赖真实图像尺寸的检查。

像素画可使用 nearest；手绘或普通 UI 图片可使用 linear。采样方式是资产或材质属性，不设全局强制 nearest。Atlas 生成应有 padding 和边缘扩展，避免缩放时采到邻格颜色。

透明度的导入和渲染约定必须一致。Cook 时检查图像维度、alpha、颜色空间和边缘，不得靠修改源素材掩盖 straight/premultiplied alpha 使用错误。

### 5.3 2D 相机

必须支持平移、鼠标指向位置缩放、重置视图和地图边界限制。缩放前后鼠标下的地图位置应保持稳定；UI 占据的区域不能被计算成地图 viewport。支持窗口缩放与高 DPI，不能出现显示正常但点击偏移。

## 6 3D 渲染实现要求

### 6.1 默认画面

使用 AGF 自研的 metallic-roughness 正向渲染管线，具体 BRDF、目标格式、曝光与 pass 顺序由 08 固定。示例场景包含地面、墙或建筑、至少一个模型对象、一盏方向光、基础环境照明和方向光阴影。默认质量档追求清晰稳定，不以光线追踪、路径追踪或高级全局光照作为首版依赖。

同一静态模型的多次实例共享 mesh、材质和纹理句柄。不要为每棵树或每张椅子重复加载相同 GLB。首版实现 CPU 视锥裁剪、共享资源和相邻兼容项批处理；保留一个关闭这些优化的参考执行路径用于差分测试。GPU driven 绘制可以独立实验，不能让基础场景依赖它。

### 6.2 相机

至少有一种策略地图相机：平移、缩放、绕目标旋转、受限俯仰、重置。支持正交斜俯视和透视配置；实施时可以共用控制器，但不能让相机滚转到不可操作状态。

相机的夹角、缩放与边界由 content profile 定义。地图平面点选优先求射线与地面平面的交点；室内对象点选使用代理体。首版不要求完整相机物理碰撞系统或精细 mesh raycast。

相机 `distance`、`ortho_height`、`near` 和 `far` 都是 map unit，3D 乘 `meters_per_map_unit`、2D 乘 `pixels_per_map_unit`；`fov_y_rad` 为透视相机的垂直视野弧度。`near < far`、有效 FOV、缩放上下界和俯仰上下界必须经过语义检查。`controls` 的具体字段以 content schema 为准。

场景 lint 还必须检查 profile 约束：2D 相机只能是 orthographic；2D binding 的第三尺寸为 1、root rotation 的 X/Y 为 0，pick 只能是 rect/circle、alpha 或 ignore；3D pick 只能是 box/capsule 或 ignore。每种被项目使用的 profile 必须至少有一台相机，不能仅凭 cameras 数量满足要求就认为两种模式均可运行。

3D 相机的 yaw/pitch 表示望向 focus 的方向：零 yaw 朝 +v，负 pitch 向下看。方向为 `(sin(yaw)×cos(pitch), sin(pitch), cos(yaw)×cos(pitch))`，相机位置为 `focus - direction×distance`，随后转换到 3D 米制世界。2D 正俯视相机采用固定平面朝向，不将 3D orbit 公式套在 2D sprite 的 XY 平面。

### 6.3 材质与模型能力

支持基础 metallic-roughness PBR、base color、normal、metallic/roughness、AO、emissive 纹理，以及 opaque、mask、blend。需要的纹理必须被清单依赖追踪，法线和材质通道读取方式应按 glTF 约定。

Base color 和 emissive 以颜色数据处理；normal、metallic、roughness、AO 作为线性数值数据。开发者不得通过随意提高灯光强度来掩盖错误颜色空间。

GLB 内的摄像机和灯光默认不作为游戏活动相机或全局灯光启用。客户端的相机和环境由场景配置管理；若未来需要导入模型灯光，应作为明确能力启用，不能由任意公共资产悄悄修改整个场景。

### 6.4 glTF 核心子集的实施合同

首版必须支持三角形 primitive、索引与无索引 mesh、scene/node 层级、静态 matrix 或 TRS、dense 和 sparse accessor、外部或内嵌 PNG/JPEG、核心 metallic-roughness 与 `KHR_materials_unlit`。整数索引及 joint 数据在 cook 时转为内部固定表示；byte offset、stride、bufferView/accessor 边界和 normalized 规则必须验证。data URI 只接受受预算约束的内嵌字节；外部 URI 只允许项目内相对路径，运行时不自动下载远程纹理。

材质支持 `TEXCOORD_0` 与 `TEXCOORD_1`，严格读取每张纹理声明的 texCoord；遇到更高 UV 集、morph target、非三角形 primitive、压缩扩展或多组权重，不静默降级为成功。可导出转换后的源文件再导入。法线缺失时可生成三角面法线并复制顶点；要求法线贴图但缺 tangent 时，由固定版本 tangent 生成算法在 cook 阶段生成并记录结果；退化 UV 导致无法生成时明确失败。

简单 skin 首版支持 `JOINTS_0`/`WEIGHTS_0`，每顶点最多四个权重，每个 skin 最多 128 个 joint。总权重为 0、负权重、非有限权重及非法 joint index 必须失败；四个分量中的单个零权重合法（例如 [1,0,0,0]）。其余按总和规范化并在报告中注明。额外权重集需要显式转换，禁止静默丢弃。Node TRS 动画支持 STEP、LINEAR、CUBICSPLINE；旋转插值及 cubic tangent 的时间缩放按 glTF 约定，矩阵动画和 morph animation 明确不支持。普通静态节点可包含负 determinant 变换，必须正确处理法线、切线 handedness 与 front face；skin 的负/非均匀 scale 在首版拒绝，建议离线整理。

该子集是 AGF 的首版产品合同；公共格式中合法但超出子集的文件仍应返回具体的不支持诊断。蒙皮矩阵、动画抽样、材质 shader 与固定测试样本见 08，不能停留在“调用 gltf crate 加载模型”。

### 6.5 动画权威边界

后端提供的对象位置挂在 presentation root；模型、骨架和效果是其 child。动画不得直接改写权威 root 或向后端伪造移动完成。

持久视觉状态映射到循环 clip 或静态 pose；一次性表现事件触发一次性动画、浮字或音效。重连后恢复当前状态，不重播已经消费的攻击、骰子和开门表现事件。移动插值是显示策略，不能据此批准原本被后端拒绝的移动。

首版支持一个清晰的 clip mapping、循环、一次性播放、速度和结束后的 fallback。缺 clip 必须有可诊断的 fallback，不允许凭模型名模糊匹配动画。复杂混合树、IK、重定向和 root motion 驱动世界移动不属于首个可发布版本。

`VisualState.clip` 与 `Presentation.clip` 都引用逻辑 clip ID。GLB 通过 `Asset.gltf.clips[clip_id].animation_index` 映射到唯一动画，sprite 通过 `Asset.image.clips[clip_id].frame_ids` 映射到帧序。GLB 场景由 `Asset.gltf.scene_index` 选择，所有索引在 cook 时验证。

持久状态的 `loop` 默认 true、`speed` 默认 1；`loop=false` 时，播放结束进入有效 `fallback_state`，未声明则保持末帧。Fallback 只改变本地展示，不修改后端 `state`；下次权威状态变化重新按新状态解析。Fallback 引用必须存在且不得形成自动循环。一次性 Presentation 动画播放结束后回到当前权威状态的展示。

## 7 鼠标拾取与输入

### 7.1 输入路由

同一次指针动作按以下优先级路由：模态 UI、普通 UI 捕获、地图。必须由一个统一入口决定事件归属，而不是让 egui 和多个地图系统各自读取原始按钮后重复处理。

UI 文本输入获得焦点时，WASD、删除、空格等游戏快捷键不能继续控制地图。输入法处于 composition 阶段时，回车只负责输入法确认；仅在 composition 结束后的明确提交动作发送自由文本意图。

悬停和本地高亮不需要每帧询问后端。可用动作来自已收到的后端状态或协议定义的查询，不通过客户端的关键词匹配发明动作。

### 7.2 2D 命中

命中可以使用显式 pick shape，或 sprite 的有效不透明区域。若使用 alpha-aware picking，透明像素不应挡住下层目标。简化 pick shape 必须通过 profile 显式选择，不能与画面差异过大而没有说明。

候选结果按交互层、可见绘制次序、脚点排序和稳定 ID 排序。绘制在前的交互对象通常优先；装饰对象可以声明不参与交互。地图格选择使用逻辑格坐标，不用 sprite quad 命中结果近似推导。

### 7.3 3D 命中

首版采用简单代理：2D 为 rect/circle，3D 为 box/capsule；sprite 还可使用 alpha 命中。`pick.mode` 明确为 `proxy`、`alpha` 或 `ignore`，`pick.behavior` 区分 `target`、`block` 与 `passthrough`。可交互对象默认 opt-in，装饰可以 ignore；不要求对所有静态模型做精细 mesh raycast。精细 mesh raycast 可在后续用作调试或特殊资产能力，不计入首版必需项。

代理尺寸与 offset 均为 map unit，处于已经规范化的展示本地坐标；offset 按 x/y/z 顺序，2D 只用 x/y。`offset` 指代理几何中心相对于对象 anchor 的位移，不自动继承图片或模型的 pivot。因此底部中心 anchor 的矩形或箱体通常使用 `offset.y=height/2`。代理尺寸与 offset 不再乘模型的 `Sfit`，以免重复放大。代理随对象 yaw 和当前状态旋转，但不重复执行仅用于修正源资产朝向的 root rotation。rect 的 size 是 `[width,height]`，circle 是 `[radius]`，box 是 `[width,height,depth]`，capsule 是 `[radius,total_height]`；capsule 要求 total_height 不小于两倍 radius。各 shape 的数组长度与范围按 schema 校验。

AGF 实现 CPU 代理拾取，作为生产默认值及测试参考。代理与视觉资源分开存储，隐藏对象先过滤；复杂 mesh 的 CPU 顶点无需为点选长期驻留。GPU ID picking 是可选实验，必须保留对象身份、帧版本与遮挡规则的对照检查，不能用异步读回的旧像素直接发送命令。

### 7.4 操作语义

| 操作 | 首版默认行为 |
| --- | --- |
| 单击对象 | 本地选择并显示已知详情；不自动执行“攻击”“开门”等规则动作 |
| 单击空地 | 取消选择，或将该位置作为当前明确交互模式的参数 |
| Shift 单击 | 增减选择；只对允许多选的对象生效 |
| 框选 | 后续可选能力；若实现，选择可见、可选且投影 anchor 在矩形内的对象 |
| 右键 | 显示或调用 profile 绑定且由后端声明的目标操作；不硬编码游戏语义 |
| 拖拽 | 达到拖拽阈值后取消 click；拖 UI 不传递给地图 |
| 悬停 | 本地提示与高亮；隐藏对象不进入候选 |
| 点击目标后移除 | 清空失效引用，后续提交不得误指向复用的运行时 slot |

移动范围、路径和攻击范围若来自后端，客户端可以渲染。客户端自行计算的临时几何辅助只能标成预览，不能覆盖后端判定。首版不引入完整物理引擎解决纯点选地图问题。

### 7.5 可见性

先按当前观察者的可见状态过滤，再创建或更新拾取候选。视觉上隐藏但仍可被点击、悬停或通过详情面板发现的对象，属于错误。

战争迷雾是画面效果；隐藏事实仍需由后端过滤。不能把完整隐藏 NPC 列表放进前端，再认为盖一层雾便实现了数据隔离。静态公开地图资源和带剧情秘密的动态对象描述必须分开组织。

## 8 egui 游戏界面

### 8.1 首版模板

UI 使用有类型的有限模板，不接受后端下发可执行脚本或任意 Rust/HTML。至少实现叙事日志、自由文本输入、对象详情、物品列表、动作表单、连接与加载状态、错误提示。

自由文本是正式输入通道。动作按钮用于对象交互和参数填写，不能取代 TRPG 的自由叙述，也不能把所有玩法限制为一组预先枚举的剧情选项。

后端字段与显示标签通过稳定字段 ID 绑定；禁止依据中文文字包含“打开”“检查”等词决定程序行为。中文是默认展示语言，字符串应集中管理，不散落在规则分支中。

### 8.2 中文与可用性

必须打包可分发的 CJK 字体并保留来源/许可信息，完成字体回退配置。至少验证中英文混排、标点、长段落换行、滚动日志、复制粘贴、选区、输入法预编辑和提交。

项目用 `ui.font_asset_ids` 指定有序字体回退，用 `ui.scale` 与 `ui.theme` 配置显示。没有自定义字体时可采用引擎内置中文字体；正式打包必须包括该字体及其来源许可。自定义字体按普通 font 资产登记，不能依赖只在开发者机器上存在的系统字体。

省略可选 `Project.ui` 时，默认字体列表为空（使用内置中文字体）、scale 为 1、theme 为 dark。最终生效配置应能通过诊断查询，不依赖开发者的系统主题或字体配置。

字体及输入支持不能只靠英文 CI 截图声明完成。Windows 和 macOS 至少各有一次中文 IME 实机记录；Linux 在支持矩阵中声明实际测试的桌面会话。未实测的平台应标未验证。

UI 显示缩放与窗口 DPI 分开处理。最小窗口下必须能提交输入、关闭详情和看到连接状态；不能出现按钮落到屏幕外而无滚动入口。

## 9 公共资产导入支持矩阵

“支持导入”表示 importer 有明确子集、错误和测试素材。底层库能打开某个后缀，不等于 AGF 已支持该格式全部功能。

| 格式或能力 | 首版处理方式 | 必须实施的限制 |
| --- | --- | --- |
| PNG | 直接导入 | 尺寸、通道、alpha、采样方式与预算检查 |
| JPEG | 直接导入不透明图片或贴图 | 不将其用于需要透明背景的 token |
| TTF/OTF 字体 | 导入并验证可供原生 UI 使用 | 中文字形覆盖、来源/许可与可复现字体字节；彩色字体特性须独立验证 |
| WAV PCM16 | 基础非空间音效 | 单/双声道、8–48 kHz、片段≤30秒；设备输出按02第12节，其他编码离线转换 |
| PNG 加 atlas 清单 | 直接导入受限子集 | 矩形帧、pivot、duration、clip；不支持旋转/裁边帧 |
| Tiled `.tmj`、`.tsj` | 必须支持 | 有限 orthogonal、整数数组 tile data、单图片 tileset、多图层、rectangle/point objects |
| Tiled GID | 必须正确支持 | 空格、firstgid、多 tileset、水平/垂直/对角翻转 |
| Tiled infinite、hex、isometric、压缩 data、template、image collection | 后续 | 报不支持及字段位置；禁止静默少画一部分 |
| TMX、TSX | 首版离线转 JSON | 不要求运行时实现另一套 XML importer |
| GLB/glTF 2.0 | 必须支持核心子集 | 三角形 mesh、scene/node、基础 PBR、PNG/JPEG 纹理、简单 node/skin animation |
| glTF 扩展 | allowlist | 支持列表写进 importer；required 扩展未支持必须失败 |
| Draco、meshopt、BasisU 等压缩扩展 | 首版转换或明确拒绝 | 不因容器后缀是 GLB 就绕过检查 |
| SVG、WebP、PSD、Aseprite | 离线转换或后续 | 收敛到受支持 PNG 与帧清单 |
| FBX、OBJ、USD、Blend | 离线转 GLB | 转换器不作为玩家运行时依赖 |
| LDtk | 后续 | 不在首版同时维护两套完整地图 importer |
| Unity/Unreal 专有项目包 | 不直接支持 | 通过实际可行的源工具导出流程接入 |

Tiled 的 tile ID 高四位保存翻转信息，空格为 0；GID 只在一张地图内全局。Importer 必须先处理 flags，再决定对应 tileset 和局部 tile index。有限地图与 infinite chunks 不是同一种存储结构。[S7][S8]

首版扩展 allowlist 只承诺 `KHR_materials_unlit`；其余扩展逐项通过转换或后续实现接入。`extensionsRequired` 中未支持的项必须失败；仅列在 `extensionsUsed` 的未知项，只有核心 fallback 有效时才允许带警告导入，报告必须列出忽略项。AGF 的支持矩阵独立于解析库声称能读出的结构，不能因 gltf crate 可反序列化便宣称完整支持。[S5][S6]

### 9.1 错误与检查

导入错误必须至少带资产 ID、阶段、稳定错误代码、源相对路径、字段或子资源位置和可执行的修复建议。具体返回包结构由 CLI 文档统一。

至少区分：格式无法解析、格式版本不支持、地图功能不支持、glTF required 扩展不支持、依赖缺失、引用越界、非法数值、atlas 帧越界、动画选择器不存在、重复或含糊 selector、超出声明预算。

超预算可以是警告或错误，但由 profile 明确决定。改变该策略时需要更新验收记录；不能让同一素材在本机警告、CI 默认失败而不解释。

## 10 资产身份与构建

### 10.1 符号 ID

游戏协议、表现配置和场景只引用符号 `asset_id`。磁盘位置、缓存文件名、GLB scene selector 和纹理依赖由资产清单解析，不在后端消息中发送任意本机路径。

资产 ID 保持稳定，构建产物 hash 随内容变化。同一个角色可以绑定两个不同 asset ID，分别用于 2D 和 3D；每套表现配置选择明确变体，不按目录名猜测。

### 10.2 必要元数据

每个导入资产记录来源、作者或提供方、source URL（若有）、许可标识或附带许可文件、源文件 hash、生成或转换工具及版本。程序化原创资源也应标记生成器和 recipe。

手写 source manifest 保存 asset_id、source、provenance 与导入配置。解析后的递归依赖、生成器或转换器实际版本、recipe hash、包围盒、面数、纹理估算、cook key 和最终产物 hash 写入机器生成的 cook 报告，不要求作者在 source schema 中手工重复维护。清单中的源 hash 与报告中的派生 hash 分别描述输入和输出。

这些字段用于追溯、重新构建和打包 attribution，不要求引擎实现法律推断系统。来源不明时明确标未知，发布检查按项目设定处理，不自动把所有公共下载当作 CC0。

### 10.3 构建缓存与原子性

Cook key 必须覆盖源文件字节、递归依赖 hash、规范化 recipe、导入器版本和目标 profile。清单路径变化但内容一致时可以复用内容；任何实际依赖变化必须导致缓存失效。

构建写入独立临时目录，全部导入、lint 和产物检查成功后原子发布。失败保持旧产物可用，不覆盖原始来源，也不写半完成清单。

图形资源共享基于 cooked identity；清单更新后，客户端按新 hash 加载并替换，仍被旧对象使用的资源在安全生命周期后释放。热重载失败时保留旧画面并显示错误，不能变成无说明黑屏。

### 10.4 资产选择器

GLB 需要指定可加载 scene；动画和子 mesh 如需选择，必须在构建阶段验证。名称可能重复，因此不能仅凭名字进行模糊匹配。选择器应使用清单定义的唯一位置，并与源内容 hash 一起追踪。

任何带有“door”“enemy”“health”等字符串的资源名都没有自动游戏语义。后端 `object_id`、表现状态和视觉资产之间的绑定必须来自结构化配置。

## 11 Agent 制作资产

### 11.1 首版两种内置 recipe

首版 recipe 类型固定包含 `builtin.token` 和 `builtin.house`。它们必须无需 Blender 或联网即可运行。

| recipe | 输出与最低能力 | 验收重点 |
| --- | --- | --- |
| `builtin.token` | 生成透明 PNG token；可设置大小、主色、边框和 circle/square 轮廓 | alpha 正确、中心/pivot 稳定、参数改变能得到对应变化 |
| `builtin.house` | 生成受支持 GLB；参数控制宽深高、屋顶比例与材料配色，明确正面与地面原点 | 单位、bounds、法线、简单材质、正面标识、重复构建一致 |

参数的精确名字、默认值和范围使用配套 content schema，本文不另外规定平行格式。生成器输出受支持标准资产，不输出只有特定编辑器能打开的私有对象。

Token 参数为 `size_px`、`shape`、`fill_color`、`border_color`、`border_px`；size 与 border 为像素，颜色为 `#RRGGBB` sRGB，内部不透明、轮廓之外透明。要求 `2×border_px < size_px`，禁止靠超宽边框把图形全部覆盖。House 参数为 `width_m`、`depth_m`、`wall_height_m`、`roof_height_m`、`wall_color`、`roof_color`；线性尺寸是米，最终放入场景时按 VisualBinding 目标尺寸处理。两种 recipe 的 `generator_version` 为字符串 `"1"`，seed 被记录；当前不使用随机性的生成器也不得因时间戳或随机 ID 改变产物字节。

生成房屋不自动产生可进入房间、可开锁门或物品容器。若游戏需要这些规则对象，适配层和内容作者另外定义后端 `object_id` 与表现绑定。

### 11.2 构建与反馈闭环

Agent 工作流是：创建或修改 recipe，构建，依据 build report 构造 manifest 条目，通过普通 import 登记到本地工作项目，check/cook，lint，预览，读取报告与图片，再修改并重新执行相关步骤。`lint` 和 `preview` 按已经登记的 asset_id 工作，不能安排在首次登记之前。构建不会自动修改 manifest；本地登记也不等于完成验证或进入可发布资源包。所有步骤使用 05 定义的 CLI，操作不要求鼠标点击编辑器。

Lint 至少输出格式兼容、依赖完整性、包围盒、triangle 数或像素尺寸、材质/纹理数、纹理内存估算、pivot/朝向、动画 clip、许可元数据完整性。法线或 UV 检查需区分确实错误与该资产不需要 UV 的合法情况。

3D 预览包含正面、侧面、背面、顶部和斜俯视。背景、灯光、地面、比例尺和相机由固定 preview profile 决定。2D 预览至少有深浅背景对照，便于发现透明边缘问题。

预览必须使用 AGF 实际运行时渲染；外部工具效果图可以作为附加参考，不能代替游戏内截图验收。发布包只包含已经完成必要 lint 与预览验收的资产；本地开发登记允许在预览前进行。

### 11.3 可选 Blender 适配器

Blender 只作为离线制作工具。Agent 可以编写受版本控制的 Python generator，独立后台运行并导出 GLB，然后通过普通资产 import 接入 AGF。它不占用 首版内置 recipe 的 generator 枚举；内置枚举仍只有 `builtin.token` 与 `builtin.house`。外部脚本固定 Blender 版本、参数、输入和退出码；用参数数组启动进程，不能把自然语言参数直接拼成 shell 命令。[S9]

运行时不携带 Python 或 Blender。用户没有安装 Blender 时，内置两种 recipe 仍可用；环境检查应报告外部 Blender 能力不可用。独立脚本的运行失败不应妨碍正常 GLB 导入或其他 recipe。

### 11.3a 导入的扫描资产与程序化树木

户外场景使用的扫描 PBR 材质属于“导入且 hash 锁定的数据资产”：`assets/pbr/manifest.json`（schema `rge-pbr-library/0.1`）登记 13 套 CC0 材质（Poly Haven、ambientCG，共 43 MB），每个文件有 SHA-256，加载时逐个校验；由 `tools/fetch_pbr_assets.py` 按 `assets/pbr/sources.json` 获取，加载器为 `crates/agf-assets/src/pbr_library.rs`，未新增 crate（图像解码器原已存在）。角色分三类：`mat:*` 绑定村落材质预设（`crates/agf-client/src/scanned_materials.rs` 在加载时按扫描的物理平铺尺寸重算米制 UV，并做按角色的反照率调色），`terrain:*` 供地形层，`leaf:*` 供树叶卡片。`AGF_PBR_LIBRARY=off` 强制回到 `mat_gen` 程序化预设，作为确定性回退。P-2 增加 `decal:*` 角色的 4 套 ambientCG 贴花（Leaking001/005/007/009，CC0，1K JPG，含 Opacity，下载合计 11.3 MB），由贴花图集 `assets/decals/atlas.json`（`rge-decal-atlas/0.1`，见 08 §8.3e）引用；图集条目也可把普通扫描套件配上程序化遮罩（斑块、上返潮带）。

树木由 `crates/agf-assets/src/tree_gen.rs` 程序化生成：向树冠吸引点生长分枝骨架，扫掠渐细树皮管，放置 alpha test 叶簇卡片（用扫描叶图集合成；图集缺失时用程序化叶），树冠遮蔽按顶点存储，输出 2 级 LOD（LOD1 在 24 m 以外，由 `RivervaleWorld::update_lod` / `crates/agf-client/src/village_trees.rs` 按相机切换）。

### 11.3b 模块化建筑套件（P-7，`rge-kit/0.1`）

建筑由引擎生成器从**套件数据**装配，不导入整栋网格。套件文件是 `assets/kits/<kit>.kit.json`，schema 为 `schemas/rge-kit-v0.1.schema.json`，解析与语义校验在 `crates/agf-assets/src/kit.rs`。随仓库提供四个套件：`timber_village`（暗色半木结构、出挑上层、石基、石板瓦）、`thatched_cottage`（白灰泥、圆石基、厚茅草）、`castle`（方石、垛口、扶壁、塔楼、幕墙）、`monastery`（毛石墙、木檐、瓦顶）。

**套件的组成**

- `materials`：材质名 → `{role | set, color, tint, roughness, metallic, emissive, variants, tint_jitter, alpha_cutoff}`。`role` 绑定 PBR 库角色（`mat:*`），`set` 直接指定库中的套件 id，二者都有时 `set` 优先；叠加库（`AGF_PBR_OVERLAY`，见 G-TEX 试验）按角色覆盖时不需要改套件。没有库时用 `color`。`variants` 和 `tint_jitter` 让同一材质的件分到几个色调档，产生逐件的颜色差异。件的代码里不出现任何 CC0 套件 id，id 全部来自套件 JSON。
- `pieces`：按 `type` 区分的件。都是程序化截面或轮廓，不是导入网格。
  - `beam`、`brace`：截面 `section_m`、倒角、逐件 UV 偏移与旋转、端面年轮 UV 比例；可选 `trim` 指向修边贴图的一条。
  - `infill_panel`：凹入梁面的深度、边缘破损噪声与带宽、中心鼓起。
  - `plinth_course`、`ashlar_course`：逐块石头。参数有层高范围、石长范围、深度、灰缝宽和深、圆角、近景位移（每块封顶为最小半尺寸的 1/4）、外凸与旋转抖动、逐块 UV 偏移、转角石放大系数。
  - `thatch`：分层厚度、层数、檐口参差的长度和单簇宽度、屋脊卷半径、屋脊压条宽度、表面起伏。
  - `roof_tiles`：瓦片尺寸、厚度、搭接比例、位置和角度抖动、脊瓦半径、底板材质。
  - `opening`：`door`、`window` 或 `slit`。墙上真实开洞，侧壁、窗台、门楣都有进深。还包括内嵌窗框与直棂、横棂、菱形铅条、木板门扇与百叶、斜开的箭窗内侧、开洞里的暗色内部面；`frame_trim`、`sill_trim`、`lintel_trim` 可指向修边条；`card` 用镂空图片卡代替门扇、窗扇和百叶。
  - `jetty`：上层出挑。出挑量、托梁件与间距、挑檐底板、角部斜撑。
  - `chimney`：用哪种石层砌、截面、高出屋脊的高度，位置为 `gable`（山墙外）或 `ridge`（穿屋脊），帽石和烟囱帽。
  - `crenellation`：胸墙高、垛高、垛宽、垛口宽、厚度、压顶石、挑出的牛腿带。
  - `buttress`：宽、深、间距、收分级数、高度比例。
  - `eave`：椽头间距、斜撑与间隔、封檐板。
  - `banner`：尺寸、褶皱。
- `assembly`：哪个件承担哪个部位。`wall`、`upper_wall` 取 `timber_frame` 或 `masonry`；另有 post、rail、stud、brace、infill、masonry、plinth、roof、barge、door、window、slit、jetty、chimney、crenellation、buttress、eave、banner、tower、tower_roof，以及苔藓材质 `moss`。
- `framing`（木构墙）：目标立柱间距、横梁高度（层高的比例）、每开间立筋数、每开间斜撑样式循环（`none`、`rising`、`falling`、`chevron`、`cross`、`knee`）、山墙立筋间距。
- `trim`（可选修边贴图）：`{material, u_repeat_m, strips:[{index, v:[v0,v1], tag}]}`。挂了 `trim` 标签的梁、门楣、窗台、门框，把横截面映射到该条的 v0–v1，沿长度在 U 方向平铺。只有修边材质确实绑定到贴图时才启用，否则回到自身材质。
- `defaults`：`BuildingForm` 的默认值。`lod.switch_m` 是 LOD0→LOD1、LOD1→LOD2 的切换距离。

**世界文件接口**：`buildings[]` 增加 `kit` 和 `form`。`form` 逐字段覆盖套件默认值，字段有 `footprint_m`、`floors`、`storey_height_m`、`plinth_height_m`、`foundation_depth_m`、`roof`（gable、hip、pyramid、flat）、`roof_pitch_deg`、`eave_overhang_m`、`verge_overhang_m`、`jetty`、`door_offset_m`、`window_spacing_m`、`chimney`、`buttresses`、`banners`、`slits_per_wall`、`towers[]`（`at_m`、`radius_m`、`height_m`、`roof`、`cone_ratio`）、`bailey`（`footprint_m`、`wall_height_m`、`wall_thickness_m`、`keep_offset_m`、`gate_m`）。原有的 `style`（sag、lean、jitter、count、overhang、thatch、moss、bevel、seed）照常生效，每个实例的变化都由种子决定。

- 补丁里同 id 的旧预设改由套件装配，位置沿用补丁原位，比例为 1，落地高度取足迹四角和中心地面的平均值。
- 新增的 `settlements[]` 系统按道路摆放建筑：`count` 栋，间距 `spacing_m`，左右交替，正门朝路。可选 `center_m`、`setback_m`、`seed`。`assets` 指 `buildings[]` 的 id，每个实例另取种子。

**装配**（`kit_build.rs`）按以下步骤进行：

1. 每层四面墙先排开洞：门、窗、箭窗，留出边距，随机少数窗不开，按 `lit_fraction` 点亮部分窗、按概率加百叶。
2. 木构墙由 `kit_frame.rs` 规划：先排地梁、顶梁和角柱；在开洞两侧加门窗立筋，开洞上下加横梁，开洞因此是被构件围住的真洞；剩余跨度按立柱间距分开间；每个开间按样式放立筋加横梁，或放斜撑；最后在构件之间的凸多边形里填板（斜撑处按带状裁切，山墙处按椽线裁切）。
3. 砌体墙由 `kit_masonry.rs` 逐层砌石。层线会对齐到开洞的上下边，所以开洞两侧是切齐的石块；转角按奇偶层交替咬合；灰缝面退在石面后方。塔楼是闭合圆弧路径，用同一套逻辑。
4. 屋顶由 `kit_roof.rs` 按屋型（双坡、四坡、攒尖、平顶）生成坡面，再按件铺茅草（分层、檐口参差、山墙收边、屋脊斜接、屋脊卷、锯齿压条）或瓦（逐行搭接、抖动、脊瓦和戗脊瓦、底板和檐底），并加椽头、斜撑、封檐板、博风板。平顶加垛口和石面。
5. 其余部件：出挑托梁和挑檐底板、烟囱、扶壁、旗帜、塔楼（锥顶或垛口顶）、幕墙和城门。
6. 最后按 `style` 施加屋脊下垂、整体倾斜和苔藓。

**LOD**：一次装配就合并成一个网格（每种材质一个部件）。LOD1 是 `Detail::Proxy` 代理：平的石面（同一组开洞的相邻层合并成一个四边形）、单层茅草板、瓦面底板、不出小配件。LOD2 是 `Detail::Far`：在 LOD1 基础上，每面木墙只用一张填充面放在构件后面。`lod.rs` 的顶点聚类在这类薄几何上会打出空洞（实测，见 P-7 交接），所以只作为扫描道具的 LOD 路径保留。`RivervaleWorld::update_lod` 按相机距离换网格，同时更新形状的 min/max。

**贴花锚点**：装配时从真实几何导出贴花锚点，类型为 `DecalAnchors`：

- `wall_base`：首层墙脚，有石基时在石基外面
- `thresholds`：门槛
- `under_eave`：檐口线，法线朝下、朝外
- `beam_plaster`：填板和梁的交界线

`RivervaleWorld::decal_anchors()` 给出世界坐标。场景报告的 `world.decal_anchor_lines` 记录总数。

**工具**：`agf kit-sheet [--world FILE] [--kits a,b] --out PATH` 生成联系表，每个套件一行：件的展示（`kit_gallery.rs`）、三个变体、LOD1、LOD2。`agf scene-gate --object-ablation id,…` 测量指定物体的边际帧时。

**P-7b 追加**

- **窗内光**：`opening.interior` 字段如下：
  - `lit_material`、`dark_material`：亮窗和暗窗房间面的材质，亮窗材质的 `emissive` 就是室内光的颜色乘强度。
  - `depth_m`：房间进深。
  - `lit_fraction`：亮窗比例，按建筑种子逐窗决定。
  - `lit_below_sun_deg`：时段开关，太阳高度低于此值才点亮。数值取自光照预设的太阳高度，默认 22°：黄昏、黎明亮，白天暗。
  - `spill`：窗外暖光，含颜色、强度、范围和每栋数量。

  墙后是一个浅房间盒，透过窗格和铅条可以看到。亮的房间单独拆成每栋一个形状，`set_time_of_day` 在亮、暗两个网格间切换，并在最低的几扇亮窗外加点光源。`update_lod` 只保留离相机最近的 `MAX_DYNAMIC_LIGHTS` 盏灯。半透明玻璃试过：渲染器的混合路径会把窗后面的房间整片遮掉，所以有室内的窗不再加玻璃面。
- **材质 AO 强度**：`materials[].occlusion` 调扫描贴图里烘焙 AO 的强度。茅草用 0.45，配合提亮的 tint，并让最上一层用较亮的色调档、下层偏暗。
- **覆盖文件**：`AGF_KIT_OVERRIDE=<file>`，schema 为 `rge-kit-override/0.1`，内容 `{"kits": {"<id>": <RFC 7386 merge patch>}}`。加载套件时把补丁合并进去，`assets/kits` 本身不改。示例 `examples/overrides/gentex-detail.kit-override.json` 给梁、门楣、窗台挂修边条，给门、窗、百叶挂镂空卡。
- **生成资产叠加库**：`AGF_PBR_OVERLAY=<dir>`。库中 `set` id 和 `role` 都优先于 `assets/pbr`。`generated-private` 许可的套件必须带 `generated_from` 来源记录才被接受。叠加库由 `tools/pack_generated_overlay.py` 从 G-TEX 原图打包，放在仓库之外；没有叠加库时套件回到建模几何。
- **镂空卡新增字段**：`card.shutter_halves`：百叶图里左右两扇各占一半，左扇取左半；`card.when_lit`：默认 false，亮窗保留建模窗框，好让房间透出来。

### 11.3c 设防群落方案（P-9，`rge-compound/0.1`）

城堡、修道院和有城墙的镇先由数据生成**平面方案**，再由套件装配（ADR-029）。规格文件 `examples/compounds/<id>.compound.json` 只写“要什么”，方案文件 `<id>.plan.json` 是 `agf compound plan` 的输出，世界文件用 `compounds[]` 引用方案。Schema 是 `schemas/rge-compound-v0.1.schema.json`，方案器在 `crates/agf-assets/src/compound.rs`，CPU 制图在 `compound_draw.rs`，装配在 `crates/agf-client/src/compound_build.rs`。

**规格（`spec`）**

- `site`：搜索圆（`search_center_m`、`search_radius_m`）或 `fixed_center_m`；`ridge_deg`（缺省为高地的主轴）、`cliff_side`（缺省取更陡的一侧）；`crag` 是方案请求的地形：沿山脊的崖体（半长、半宽、抬升、向进路的偏移、崖侧与缓坡侧的落差带、进路端的鞍部、边缘岩块噪声）。
- `approach.from_m`：进路起点，外门朝它；`inner_gate_turn_deg` 让内门偏转，进路在外院里拐弯。
- `wards[]`（由外向内，每个院一个台地）：名义半径、墙高、墙厚、垛墙、`elongation`（沿山脊的长宽比）、`shift_m`（沿山脊向进路端移动，低院因此向坡下伸长）、`outline_tolerance_m`（轮廓简化容差；等高线上比它深的凹凸都保留，包括内凹角）。
- `towers`：间距、半径、高出墙顶的范围、屋顶权重（圆锥、四角攒尖、垛口平顶）、方塔比例。
- `buildings[]`：`role`（keep、hall、chapel、gatehouse、service、windmill、dwelling）、院、占地、檐高、屋顶与坡度、`place`（`highest`、`along_wall`、`any`、`cliff_edge`、`along_ridge`）、老虎窗数、`module`（生成模块名）、`annexes`（楼梯塔、角部挑台塔、前置低楼）。
- `outworks`：栅栏离外墙的距离、高度、覆盖弧段。
- `silhouette`：轮廓规则（见下）和 `views`（世界相机名）。

**方案器**（按种子确定，同一规格在同一地形上逐字节相同）：

1. 在搜索圆里按突出度减去顶面起伏选崖顶或山嘴；定山脊方向（指向进路端）与崖侧。
2. 把 `crag` 请求变成 `relief[].crag` 地形印记，后面的一切都在印记后的地面上规划。
3. 每个院：沿山脊的椭圆在地面上取低分位高度作等高线，沿射线找到地面跌破它的位置（轻度平滑，保留凹凸）；内院与外院保持间隔。Douglas–Peucker 只保留比容差深的折点，长段按间距插入中间塔。
4. 台地高度：院内地面的中位并逐级抬高；建筑落在自然地面上（地基沉到最低角，由基座外的灌木与岩块遮住边缘）。
5. 门：外门在朝进路的那段墙上，内门偏转；门内留出通道，道路在建筑周围绕行。
6. 塔：位于折点与间隔点，半径、高度、屋顶按种子变化。
7. 建筑：主堡贴崖侧（偏离中心），大厅沿山脊，其余沿墙或空地。
8. 轮廓层级：主堡为主体量，2–3 个次体量（内院的塔优先），其余为小体量；相邻塔顶高差不足时只调小塔，必要时缩短屋顶（不低于屋型下限）。
9. 墙：塔与塔之间的直墙，每 2 m 一个采样，墙基在地面上，墙顶按整米台阶随坡升降，并保持高出墙内地面一道垛墙。
10. 附属体量：楼梯塔（高出垛墙、带尖顶）、挑台塔（悬挑在檐口下）、前置低楼（朝内门的一面）。
11. 外围栅栏沿外墙外侧、朝进路的弧段，木门在道路上。

**规则报告**（`report.rules`，`agf compound check` 复核）：`dominant_mass`（有主堡时它必须是主体量，且高出次高者 `dominant_min_ratio` 倍）、`secondary_masses`、`adjacent_towers_differ`、`stepped_terraces`、`roofs_break_skyline`（从每个 `views` 相机做透视，坡顶尖要同时高出体量与地形天际线）、`ridge_aspect`、`outline_asymmetry`（与沿山脊、沿法线两条轴的镜像各求 1−IoU，取小值）、`reentrant_corners`、`keep_off_centre`，以及墙基与地面的最大偏差 `wall_ground_error_m`。放不下的建筑列入 `unplaced`，不会静默丢掉。

**工具**：`agf compound plan <spec> --world <w> [--out plan.json] [--draw dir] [--seed n]` 输出方案、俯视图（山影 + 1 m 等高线、台地、墙、塔按屋型着色、建筑按用途着色、道路、栅栏、山脊轴）、进路方向的正交立面，以及每个 `views` 相机的透视轮廓图（远景地形、崖体、体量、近景地面，天际线上的坡顶尖标红）。`agf compound check <plan> --world <w>` 报告规则并检查方案能否从规格复现。

**装配**（`compound_build.rs`）：每段墙按墙顶台阶切块，块是无门的垛口砌体（`form.door = false`），埋到该段最低地面以下；内门处放带城门的块，外门处放门楼；圆塔是套件塔件包住藏在里面的核心块；方塔、主堡、大厅、礼拜堂、门楼是套件块（屋型来自方案）；服务建筑用 `service_kit`。每件都有套件的 LOD 链。形状的物体 id 为 `<compound>/<part>`，构图主体可以直接写整个群落的 id。`compounds[].replaces` 隐去补丁里被替代的物体（例如旧城堡），并清掉外院内的补丁树。方案请求的 `relief` 由世界构建器施加在近场与补丁上；世界文件顶层的 `relief[]` 也可以直接放崖体（远处城堡的崖就是第二个群落自己的请求）。

**其他世界数据**：`windmills[]`（石塔 + 转动的风车叶，沿用村庄生成器）；`wildlife.flocks[]`（boids 鸟群，见 docs/08 §8.3k）。

**材质家族与落地检查**（P-9 的通用部分，`crates/agf-client/src/material_family.rs`、`world_builder.rs`）：
- 材质家族：`compounds[].families.<name>` 指定一个锚点模块（`anchor`），其余成员（`members`，空 = 全部模块）的底色贴图在 CIE Lab 里按逐通道均值与标准差移向锚点（`strength` 混合，保留局部细节）；拉伸超过 `max_stretch` 的模块只报告为离群，不硬拉。`target_srgb` 给出家族目标色，锚点也调过去、只保留其对比度。`measure` / `protect` 用模型库清单里的 `material_families` 掩膜名决定哪些纹素参与统计、哪些纹素不动。`delight`（0..1）先去掉烘焙进底色的大尺度明暗。`kit: true` 时群落的套件件按锚点均值着色，色域钳制（`kit_max_chroma`、`kit_hue_deg`），`kit_hints` 按提示色分出本家族的套件纹素。`world_members` 把世界里的 `windmills[]` 等库模型拉进同一家族（重新加载一份再调，不改共享缓存）。没有 `families` 时模块仍走共享缓存，画面不变。
- 反照率区间判定：家族写 `albedo_band`（中位线性亮度区间，与 `tools/albedo_lint.py`、`examples/lighting/albedo-bands.json` 同一量）时，每个调过色的模块报告 `median_linear_y_after` 与 `albedo_band_pass`。
- 报告：`stats.material_families`（每个家族的锚点 Lab、目标 Lab、逐模块前后 ΔE 与区间判定、套件件的着色与色度色相）。
- 落地检查（所有世界）：props、风车与群落里的库模块和整体模型，逐个比较底面与足迹下 5×5 网格的地面。`float_m` 是底面减最低地面，超过 `grounding.float_tol_m`（默认 0.25）算悬空；`buried_m` 是最高地面减底面，超过 `grounding.bury_max_m`（默认 6）算埋得过深。结果写在 `stats.grounding`，有失败时加一条诊断。这里只合入检查本身；P-9 把 props、风车、整体模型改坐到足迹最低地面的放置改动仍在 P-9 分支。

**P-9b 补充（概念图对照 v3）**：
- 进场路：`approach.gate_toward_m` 决定外门、山脊进场端、栅栏弧与木门朝向，路仍从 `from_m` 起；`approach.via_m` 是路经过的点（蜿蜒的进场路）。
- 崖面岩石坡度规则：`cliff_dressing.slope`（`slope_deg`、`region_m`、`spacing_m`、`height_m`、`face_toward_m`/`min_facing`、`proud_m`、`sink_m`、`ward_margin_m`、`road_clear_m`、`min_ground_m`）。在群落地面的陡面上按抖动网格放岩石：按目标高度缩放，+Z 转向下坡方向，向外推出 `proud_m`，坐在岩石下坡半边的最低地面。外院与路带留空。物体 id `<compound>/cliff-rock#s<k>`。
- 生成栅栏：`modules.palisade_segment` 与可选的 `modules.palisade_gate_post`。段沿方案栅栏线按弧长摆放，相邻段重叠约 8%，长轴顺线，坐在线向两端与中点的最低地面；木门处留口，两根门柱夹住木门。物体 id `<compound>/palisade#k`、`<compound>/palisade-post#k`。没有 `palisade_segment` 时仍可用程序化占位 `palisade_role`。
- 材质家族：`families.<name>` 可以写 `target_srgb`（家族目标色，锚点也被调过去，只保留锚点的对比度）、`measure` / `protect`（库清单 `material_families` 掩膜的家族名：哪些纹素参与统计，哪些纹素不动）。
- 套件着色在 CIE Lab 里做色域钳制：着色后的均值取锚点的亮度；色度不超过 `kit_max_chroma`，色相落在 `kit_hue_deg` 之外时色度压向中性；三个通道整体缩放，不再逐通道各自截断（逐通道截断正是偏紫的原因）。`kit_hints` 把套件图集纹素按最近的提示色分类，只用本家族的纹素算套件均值。每件套件的 ΔE 前后、色度与色相写进 `gate.json` 的 `world.material_families[].kit_pieces`。
- 整体模型（远景城堡）坐在自身足迹下的最低地面，不再用台地高度。

### 11.3d 建筑方案与参数化套件（BLENDER-ARCH，`rge-arch-plan/0.1`、`rge-arch-kit/0.1`）

专业流程的顺序：先画方案、白模，再用共享尺寸拼接的模块化套件和少数共享材质装出来。`rge-compound/0.1`（§11.3c）是方案器自己生成方案；本节是 **agent 直接写的方案**，按真实尺寸，由引擎装配、由 Blender 任务按方案出件。引擎 crate 里没有城堡专用代码：院、幕墙（砌体或木栅）、塔、门、建筑、道路、开口同样服务城墙、栅栏和房屋，城堡的具体内容都在数据里。

**方案**（`schemas/rge-arch-plan-v0.1.schema.json`，`crates/agf-assets/src/arch_plan.rs`；例子 `examples/arch/`）：
- 坐标是世界米，引擎轴：平面 `[x, z]`，y 向上。
- `materials`：至多六个共享材质槽（`stone`、`trim`、`roof`、`timber`…），每槽一个 PBR 集与**一个世界尺寸**；可写 `target_srgb_median`（实测目标中位色，如概念图墙面），任务据此算每通道一个线性增益。
- `masonry`：砌层高、转角石尺寸、灰缝宽与深。
- `openings`：门、城门、窗、箭孔的尺寸与类型（决定人体尺度检查的范围）。
- `profiles`：墙截面：墙高（地面到游道）、墙厚、垛墙（高、厚、垛宽、垛口宽、垛口深、压顶）、勒脚斜坡、勒脚石带、叠涩、基础深度、材质与修边槽。
- `wards`（由哪道闭合墙围成，内院写 `inside`）、`walls`（外墙面线的折线，`inside` 写院在行进方向的左或右；`walk_m` 每段游道高，`stairs`、`access`）、`towers`（圆、方、D 形；在墙的折点 `at_vertex` 或沿段 `at_edge`；半径、外凸 `projection_m`、高出游道 `rise_m`、屋顶、箭孔、通院门）、`gates`（在墙上的位置、开口、门楼块、可选侧塔、所接道路）、`buildings`（`role` 是自由字符串；占地、檐高、屋顶、`against` 靠哪道墙、`high_point`）、`roads`、`rules`（阈值）。
- `agf arch resolve <plan> --world W [--out]` 从世界地面（含所有群落印记）取样：每个墙折点与每段最低地面、塔与建筑的足迹最低点、未写的游道高（段内最高地面加墙高，向上取整到 0.25 m）。

**结构检查**（`agf arch lint <plan> [--world W] [--kit kit.json]`，`arch_lint.rs` 与 `arch_kit.rs`）。缺输入的项记 `not_run`，不算通过：
- 方案项：`closed_loops`（院墙闭合、不自交、内院在外院内）；`towers_on_wall_line`；`corner_and_run_flanking`（转角超过 `corner_deg` 必须有塔，塔/门之间的墙不超过 `max_run_m`）；`tower_clearance`（塔身间隙 ≥ 6 m，内外院之间也查）；`tower_tiers`（半径取套件档位 2/2.5/3/3.5/4 m，高出游道取整米）；`gate_on_road`；`buildings_placed`（在院内、贴墙、互不重叠、不压塔）；`human_scale`（开口、游道宽 ≥ 1 m、垛高 1.6–2.4 m、垛口窗台 0.8–1.3 m、砌层 0.15–0.6 m）；`walk_continuous_reachable`（游道高差只在塔或楼梯处变化，从院内楼梯、门或塔门可达每段）；`keep_on_high_point`。
- 套件项：`kit_covers_plan`；`seams`（墙端截面全部落在塔身内，嵌入不超过 `max_embed_m`）；`texel_density_uniform`（每个材质各件的 p95/p5 与名义密度）；`grounded`（墙件与塔基件的底不高于足迹下的最低地面）。

**装配在引擎**（`arch_kit.rs`，`agf arch assemble`）：
1. `--needs out.json`：方案需要的件清单（`rge-arch-needs/0.1`，按参数去重，id 由参数推出），以及尚无件类型的方案元素（`pending`，不静默丢掉）。
2. Blender 任务 `arch-kit` 按清单出件（docs/12 §9.7），写 `kit.json`（`rge-arch-kit/0.1`：每件的类型、参数、库模型 id、局部包围盒、各 LOD 三角形、实测纹素密度）与模型库。
3. `--kit kit.json --out props.json`：把件放成世界 `props[]`（带绝对 `y_m`）。墙段在 1 m 网格上用 8/4/2/1 m 模块贪心铺满，多出的不足 1 m 平分到两端，插进塔身；无塔折点按斜接量延长。塔是“塔基（基础 + 勒脚 + 石带）+ 4/2/1 m 塔身段 + 塔顶（叠涩垛口或檐口）+ 屋顶”的叠放，墙与塔都不缩放。

**木栅**（`construction: palisade` + `palisade`）：按方案的线、柱径、柱距、削尖长度、内侧横档高度与逐柱随机（高度、倾斜）由 `arch-kit` 用木材材质生成，和墙一样走 1 m 模块；每个模块单独取两端地面（解析后的折点地面插值），柱尖在高的一端上方 `height_m`，柱脚至少埋 `footing_m`，坡上的木栅因此跟着地形走（作者在地形折处加折点）。Tripo 栅栏件只作外观参考。检查：柱高 2–6 m、柱径 0.12–0.5 m、柱间缝 < 8 cm。

**v3 补充**：
- **场地整形**（`agf arch site <plan> --world W`）：
  - 方案生成地形印记，写成世界 `relief[]`：
    - 每个院一个 `plateau`（院墙多边形外扩到塔脚，取院的 `level_m`，外院肩宽 5 m，内院 3 m 做成陡坎）；
    - 每条道路一个坡道，按弧长线性爬到门所在院的标高。
  - 地形先按印记整形；整形后的陡带交给 ROCK 摆崖面件。
  - 基础件封顶 2 m：再深就是 `grounded` 不通过，提示抬高地形或改方案，不许更高的基础。
- **道路**：
  - `max_grade_deg`，默认 11°。
  - `agf arch resolve` 沿路每 2 m 取地面，生成 `profile_m`。
  - `reachable_from_road` 检查同时看坡度（任意 6 m 段）和路宽（≥ 2.5 m）。
- **新检查**：
  - `no_exposed_ends`：开放墙段必须止于塔或门。
  - `towers_swallow_walls`：墙在塔处的内侧面必须仍在塔身里；细塔要往内移，或者加粗。
  - 塔身间隙：同一道墙上的塔 ≥ 6 m，不同墙（内外院）之间 ≥ 4 m。
- **新件类型**：
  - `gatehouse`：双半圆塔、尖拱门洞、拱石、吊闸、门扇、垛口顶；`gateway` 不带塔。墙段在门块处断开，两侧各插入 0.3 m。
  - `building`：隅石、勒脚、束带、带斜面窗洞和琢石窗套的门窗、扶壁、叠涩垛墙，内收四坡顶或两坡顶加烟囱，可选角楼（`bartizans`）和楼梯塔（`stair_turret`）。
  - `windmill`：方案 `windmills[]` 给出塔身半径、高、帽、风叶（数量、长、宽、横档数、角度）。
  - 每种都有对应的 `*_footing` 基础件。
- **共享贴图**：
  - 件导出为 `.gltf` + `.bin`，贴图放在库的 `_shared/`，URI 写 `../_shared/<名>`。
  - 模型库清单顶层 `shared` 只锁一次哈希。
  - v3 全城堡 79 种件，库共 94 MB，其中共享贴图 83 MB；v2 是 13 种件就 209 MB。
- **非 CC0 素材**：材质槽的 `note` 写明 `DEMO-ONLY`（Fab 账户内素材）时，库清单的许可证字段会注明不可再分发。这类贴图只放仓库外（`.assets/fab`、`records/`），不进 git，也不进公开包。

**设防规则（`rules.fortress`，`arch_fortress.rs`）**：

规则取自真实的山嘴和山顶城堡：盖亚尔城堡、卡尔施泰因、上科尼斯堡；塔与门的做法参照皮埃尔丰和库西，见 Viollet-le-Duc 的《建筑辞典》。规则按数据检查，任何方案都可以打开；镇墙、房屋这类方案不打开。检查项如下：
- `tiers_step_up`：院沿 `inside` 链一级比一级高（≥ 3 m）；主堡在最内一院，且在最高处。
- `keep_far_from_gate`：主堡到主门的距离 ≥ 主门到最远墙点距离的 70%。
- `gates_staggered`：院与院之间的门偏离主门轴线（侧移 ≥ 6 m，或夹角 ≥ 25°）。
- `approach_under_walls`：道路至少 40% 的长度在墙外 25 m 以内，并且先经过一道外门（木栅门或外堡门）。
- `towers_flank`：塔身凸出墙面 ≥ 1 m，高出游道 ≥ 3 m；主门附近的塔不小于塔半径的中位数。
- `proportions`：幕墙高 8–12 m、厚 2–3 m；塔从脚到顶 15–25 m（容差 ±2 m）；主堡 25–35 m。
- `functional_buildings`：大厅和礼拜堂贴内墙（内侧、外侧都算）；下院有厨房、马厩、水井；有一处便门。
- `roof_by_type`：圆塔用锥顶或垛口平顶，方塔用四角攒尖、四坡或垛口平顶，大厅、礼拜堂、厨房、马厩用坡顶。
- `gatehouse_defences`：主门是门楼，带吊闸和吊桥坑。
- `open_edges_on_walls`：墙上不建的边（`open_edges`，相邻院共用的那段墙）必须落在另一道墙上。

**方案的配套能力**：
- 幕墙线从岩缘求出：`agf arch contour --world W --seed x,z --level h` 沿射线找地面跌破某标高的位置，再化简成多边形。
- 壕沟：`ditches[]` 由场地整形挖下去，吊桥跨在上面。
- 院与院可以相邻：外院把与内院共用的边标为 `open_edges`，不再建一遍。
- 方案用 `template` 字段记录所仿的城堡、出处和取舍理由。

**第三方套件接口**：方案的 `kit_map` 指向 `rge-arch-kitmap/0.1` 映射文件。文件里按件 id 或 `kind:<类型>` 给出替代模型，以及它在件坐标下的包围盒。装配时，映射到的件换用该模型，位置与生成件完全相同，其余件照常用生成件。`ModelLibrary` 对库共享贴图只解码一次，所有模型拿到同一个 `Arc<Image>`；渲染器按这个指针只上传一份 GPU 贴图。v3 首次整城渲染时 79 件各自解码 4K 贴图，导致 GPU device lost，这样改后不再重复。

**导航数据**（交互合同 §10.8，`arch_nav.rs`，`agf arch assemble --nav nav.json`，`rge-arch-nav/0.1`）：可走表面（游道条带、塔顶平台、院地面、道路）与连接（院内楼梯 `access`、游道折点的楼梯 `stairs`、游道进塔的门、塔的通院门、城门；门和城门 `toggle: true`）。套件 `kit.json` 每件另写件坐标下的可走面（`walkable`），碰撞代理是单独的 `_col.glb`。检查 `reachable_from_road` 在所有开关打开时，从道路经连接图走到每个可走面；真正的导航网格可达（坡度、净空）由 NAV 道（claude/tactical-nav）用这份文件烘焙后判定，在那之前记 `not_run`。

**碰撞外壳**：LOD0 三角网格对物理太重。`kit.json` 每件写 `hulls`（件坐标下的 `box` {min, max}、`cylinder`/`cone` {center_xz, radius, y}；墙件分勒脚、墙身、垛墙三个盒，塔件是圆柱，屋顶是圆锥），`agf arch assemble --kit` 把它们移到道具坐标（模型包围盒 x/z 中心、y 底）写进世界 `props[].hulls`。物理（RAPIER 道，`agf-core/src/play/collision.rs`）有外壳时优先用外壳，没有才退回三角网格；可走面见上面的导航数据。另有每件的 `_col.glb` 低模代理。

**风化遮罩**：按全引擎约定 `agf-weather-masks/0.1`（WEATHER 制定，§11.3w，claude/weather 8d7fc1a）。套件每件 LOD 网格把遮罩烘成 `COLOR_0` RGBA（Blender 浮点角点色，导出不做 sRGB 变换）：R 凸棱磨损、G 凹角锐度（未烘 AO，记 not_run）、B 离地高度（件的地线 y 处 1 → 2.5 m 处 0；屋顶和上段塔身没有地线，B 记 0）、A 雨痕源（法线 y < -0.5 的挑出面角点向正下方投射，3 m 内衰减，半宽 0.35 m）。模型库条目写 `"weather_masks": {"carrier": "COLOR_0", "height_ref_m": 2.5}`（`ModelEntry.weather_masks`；另有可选 `weather_protect` 材质名表）；碰撞件 `_col.glb` 不带遮罩。旧的 `TEXCOORD_1` / `_MASKS` 与 `uv1_role` 已作废。着色器读取归 WEATHER/LIGHT-2，本道只产出数据。

件的局部坐标：墙件沿 +X 从 0 到长度，外墙面在 z = 0，院在 +Z，y = 0 是基础底；塔件以 Y 轴为中心，y = 0 在件底，-Z 朝院外。风化不烘进贴图：引擎的世界空间风化（苔藓朝上与朝北、墙脚污渍、垛口下雨痕）直接作用；每个角点另带 `COLOR_0` 遮罩（上一段），供着色器使用。

### 11.3w 模型风化顶点遮罩（`agf-weather-masks/0.1`）

模型库条目显式声明 `weather_masks: {"carrier":"COLOR_0","height_ref_m":2.5}` 后，glTF `COLOR_0` 的 RGBA 才作为凸棱磨损、凹处/AO、墙脚高度梯度和雨痕源；RGB 数据的缺省 A 为 0。遮罩按 primitive 存成可选的独立 RGBA8 顶点流，蒙皮和静态网格均可用；不占蒙皮权重或 UV1，LOD 必须随代表顶点保留对应的遮罩。glTF 材质的 `extras.agf_weather = "protect"` 或条目的 `weather_protect` 精确材质名可保护材质槽不受风化族覆盖。

使用 `agf assets lint-masks --input FILE [--height-ref M] [--mask-image FILE]` 核查三角形边长（有遮罩的部件最长边不得大于 0.75 m）；未烘焙或过粗有明确错误。离线核查用的 RGBA 图在顶点 UV 上采样，不能覆盖已有 `COLOR_0`。

### 11.4 外部 AI 生成

可选图像或 3D 生成服务产物通过同一导入管线接入。记录 provider、模型标识、可提供的生成参数和产物 hash，保留实际输出。不能声称只保存 prompt 与 seed 就能永久重建相同结果。

来源为 hash 锁定的导入数据资产（见 11.3a）同样是被接受的来源；程序化生成保持为回退路径，不因导入资产而移除。

首版不内置 LLM 调用，不要求 API key，不实现自动复杂角色拓扑、绑定和动画重定向。Agent 也可以只组合公共资产或修改参数；这些路径具有同等地位。

## 12 数据验证与无窗口渲染

### 12.1 两种无界面运行

| 模式 | GPU | 用途 |
| --- | --- | --- |
| 数据验证与协议回放 | 不需要 | schema、ViewStore、不变量、引用、recipe 与导入检查 |
| 无窗口渲染与截图 | 需要可用图形 adapter | 验证画面、相机、材质、UI、拾取与视觉回归 |

离屏模式不创建窗口，不等于不运行 GPU。窗口与离屏共用 agf-render 的 frame preparation、场景 pass、颜色转换和最终 UI 合成；仅末端选择呈现到 Surface 或将 final_sdr 复制到 staging buffer。没有可用 adapter 应报告 GPU 不可用；wgpu 的 noop 测试后端不执行图形计算，不能用来证明画面正确。[S1][S13]

可以在 CI 使用软件 adapter 做正确性 smoke test，但报告必须标明软件渲染；不得用其性能数字替代 M1 Max 或 RTX 5080 实机结果。

### 12.2 Ready 条件

截图前至少满足：所需源资产和递归依赖完成、scene child 已实例化、指定表现配置已应用、相机与 viewport 固定、所需渲染 pipeline 可用、表现时间或动画帧固定。随后允许有限 warm-up；最后还必须等待目标帧的 UI 合成、GPU copy 与 mapping 完成，不能把“已提交 GPU 命令”当成截图已完成。[S13][S14]

固定 sleep 不是 ready 判断。超时必须报告卡在哪个阶段以及仍未完成的资产或 pipeline。成功截图返回文件、尺寸、相机、presentation time、场景版本、adapter/backend 与资源诊断摘要。

### 12.3 视觉回归

同一平台和固定图形环境可以做有容差的图片比较；跨 Metal、Vulkan、DX12 不承诺逐像素一致。基线应记录分辨率、质量档、驱动、依赖锁定版本和资产 hash。

必须结合结构化断言：对象是否存在、world/map→screen 投影是否正确、选择目标是否正确、包围盒是否在视野内、必需资产是否 loaded。漂亮截图不能证明命令被正确发送，也不能替代协议测试。

## 13 性能测量要求

本节定义测量方法和优化目标，不宣称预先达成性能。

| 项目 | 固定方法 |
| --- | --- |
| 构建 | release；记录 Git commit、Cargo.lock hash 与 feature 集合 |
| 图形环境 | 记录 OS、adapter、backend、驱动、分辨率和质量档 |
| 2D 场景 | 使用 `06-implementation.md` 的 `bench_2d_small`；不另建一套验收负载 |
| 3D 场景 | 使用 `06-implementation.md` 的 `bench_3d_small`；三角形、材质、阴影以该 fixture 为准 |
| 帧时间 | 记录 p50/p95/p99，区分可获得的 CPU/GPU 时序；不可用字段标 unavailable |
| 输入延迟 | 点击到本地高亮与命令到权威更新分别测量 |
| 加载 | 冷缓存、暖缓存分别报告，并包含资源总字节数 |
| 内存 | CPU RSS 和引擎追踪 GPU allocation 分开；后者不能标成准确系统显存总量 |

所有负载、时间预算、预热和采样时长均以 `06-implementation.md` 的性能验收章节为唯一权威定义。本文只补充图形测量含义，不设第二套阈值。实施阶段在 M1 Max 与 RTX 5080 上记录真实基线；没跑过的平台不得声称通过。

优化顺序：减少无意义每帧工作，复用资源，限制交互候选，分块裁剪与增量更新，再依据 profiler 决定是否需要更复杂 GPU 路线。后端人口数不等于前端可视对象数；社会模拟应先提供区域聚合和可见对象，不把全部人口逐个创建为前端绘制对象。

## 14 实验与验收清单

以下编号可直接作为测试或验收报告 ID。每项记录所用场景、命令或操作、预期、实际和证据路径；确实不具备图形环境时标阻塞，不假造截图。

### 14.1 坐标与地图

| ID | 实验 | 通过条件 |
| --- | --- | --- |
| RA-001 | 加载带轴标与非对称门的测试地图 | 2D/3D 的东南方向、米/像素尺度一致，无镜像 |
| RA-002 | 点选首格、边界格和地图外部 | 格索引、中心坐标和外部拒绝结果准确 |
| RA-003 | 缩放窗口、调整 DPI、移动 egui 面板 | 相同画面对象仍命中正确 object_id，无 viewport 偏移 |
| RA-004 | 鼠标指向一格并滚轮缩放 | 鼠标下地图位置在浮点容差内保持稳定 |
| RA-005 | Tiled 多 tileset 加 H/V/对角翻转 fixture | 图案与固定参考一致，无 GID 越界 |
| RA-006 | 导入 infinite 或 hex fixture | 明确错误含功能和位置，不产出残缺成功地图 |
| RA-007 | 检查 `bench_2d_small` 地面地图实体数 | 地面按 chunk/material 组织，不为每个 tile 生成独立表现对象或 draw call |

### 14.2 交互与 UI

| ID | 实验 | 通过条件 |
| --- | --- | --- |
| RA-010 | 单击重叠对象和透明 sprite 空洞 | 命中顺序与声明的可见/交互顺序一致 |
| RA-011 | 点击 GLB 的不同 mesh child | 均映射到正确稳定 ViewEntity.id/object_id |
| RA-012 | 点击 UI 后的地图对象 | UI 捕获时无地图命令；非捕获区可正常点选 |
| RA-013 | 按下对象后拖动，再释放 | 只出现拖拽语义，不额外发送 click |
| RA-014 | 单选、Shift 增减选择 | 只含可见可选对象，顺序稳定；框选不计首版必需验收 |
| RA-015 | 悬停或选中对象随后被删除/隐藏 | 选择、hover、详情和命令目标全部失效 |
| RA-016 | 输入中文并用回车确认候选词 | 预编辑期间不提交意图，确认后只按明确提交触发一次 |
| RA-017 | 中英文长文、复制粘贴与最小窗口 | 无方框缺字，日志可滚动，输入及提交按钮可达 |
| RA-018 | 输入框聚焦时按游戏快捷键 | 不移动相机、不删除地图对象、不重复处理按键 |

### 14.3 资源与生成

| ID | 实验 | 通过条件 |
| --- | --- | --- |
| RA-020 | 同参数两次构建 builtin.token 与 builtin.house | 规范化产物 hash 一致，缓存第二次命中 |
| RA-021 | 仅改变房屋宽度或 token 颜色 | 对应视觉与报告字段变化，其他无关参数不漂移 |
| RA-022 | 改动依赖纹理后重建 | cook key 变化，客户端更新新纹理 |
| RA-023 | 构建失败与热重载失败 | 旧资产仍可用，无半成品发布，报告指出失败阶段 |
| RA-024 | GLB 缺贴图、无效 scene/clip、未支持 required 扩展 | 每项均明确失败，不以黑材质或静态替代掩盖 |
| RA-025 | 相同模型放置 100 次 | 资源句柄共享，模型内容不重复加载 100 份 |
| RA-026 | Blender 未安装 | 两个 builtin recipe 可用；环境检查报告外部 Blender 不可用，已存在 GLB 仍可导入 |
| RA-027 | 外部生成素材导入 | 保存实际产物 hash 与来源，离线重开仍可加载 |
| RA-028 | 缺少 3D 变体 | 明确缺失诊断，不能宣称自动完成 2D 转 3D |

### 14.4 状态一致性与离屏

| ID | 实验 | 通过条件 |
| --- | --- | --- |
| RA-030 | 同一 trace 分别运行 2D 与 3D | 最终 ViewStore、object_id 集和命令语义一致 |
| RA-031 | 播放移动动画后收到后端拒绝或修正 | 表现回到权威状态，不反向污染 ViewStore |
| RA-032 | 重连到一次性事件之后的 snapshot | 恢复持久状态，不重复播放已消费事件 |
| RA-033 | 资产加载中切换场景 | 旧任务完成后不能把对象生成到新场景 |
| RA-034 | 无窗口截图固定相机与固定时间 | 必需资源 ready 后产生正确尺寸图片和完整报告 |
| RA-035 | 无 GPU 环境运行数据验证 | 数据验证成功运行；截图单独报告 GPU 不可用 |
| RA-036 | 无效或永不就绪资产截图 | 有界超时并列出未完成项，不无限等待 |
| RA-037 | 固定性能 fixture 测量 | 输出真实 p50/p95/p99 与硬件信息，未测字段不伪造 |

## 15 官方参考来源

以下资料用于确认基础能力和格式约束，访问日期为 2026 年 11 月 21 日。AGF 的子集、默认行为与验收要求是本设计的工程决策。M0 应记录实际锁定版本；实现不得混用不同版本 API 示例。

- S1 [wgpu 30.0.2 官方 Rust API](https://docs.rs/wgpu/30.0.2/wgpu/)
- S2 [egui-wgpu crate 与依赖](https://docs.rs/crate/egui-wgpu/latest)
- S3 [egui-wgpu Renderer](https://docs.rs/egui-wgpu/latest/egui_wgpu/struct.Renderer.html)
- S4 [winit IME 事件](https://docs.rs/winit/latest/winit/event/enum.Ime.html)
- S5 [Khronos glTF 2.0 规范](https://registry.khronos.org/glTF/specs/2.0/glTF-2.0.html)
- S6 [Khronos glTF Schema](https://github.com/KhronosGroup/glTF/tree/main/specification/2.0/schema)
- S7 [Tiled JSON Map Format](https://doc.mapeditor.org/en/stable/reference/json-map-format/)
- S8 [Tiled Global Tile IDs](https://doc.mapeditor.org/en/stable/reference/global-tile-ids/)
- S9 [Blender 命令行参数](https://docs.blender.org/manual/en/5.0/advanced/command_line/arguments.html)
- S13 [wgpu Buffer 的 map/readback 生命周期](https://docs.rs/wgpu/latest/wgpu/struct.Buffer.html)
- S14 [wgpu Device 的 polling 与错误处理](https://docs.rs/wgpu/30.0.2/wgpu/struct.Device.html)
