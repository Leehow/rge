# 08 自研渲染器实施设计

设计版本 0.2（Rust + wgpu）　2026 年 11 月 21 日

本章规定自研渲染器的首个完整实现。图形库负责设备和跨 API 命令；AGF 自己定义帧数据、资源、着色、绘制顺序、交互代理、诊断和验证接口。实现者应能逐项实现以下合同，再由测试 runner 自动收集证据。所有预算与验证项是设计要求，不是已经完成的 GPU 实测。

本章与 04 分工：04 是作者可见的内容、坐标、导入和交互合同；本章是执行该合同的 GPU 与运行时设计；09 规定测试分层、平台覆盖与证据要求。协议和 content schema 不暴露 wgpu 类型，也不因换渲染器而升级。

## 1 自研边界与可研究范围

### 1.1 由 AGF 维护的实现

AGF 维护以下模块：表现节点和资源句柄、CPU 到 GPU 数据转换、绘制队列、可见性裁剪、sprite/tile 批处理、静态和蒙皮 mesh、材质与灯光 WGSL、阴影、2D/3D 相机、拾取代理、资源热重载、截图和图形诊断。winit 提供平台窗口与事件，egui 系列提供原生 UI，wgpu 提供设备抽象，gltf/image 提供格式解析。

首版以明确的函数和固定 pass 列表组织渲染。无需先写通用 ECS、自己的 Metal/Vulkan 层、图形脚本语言或渲染图编译器。以后可以研究 GPU 裁剪、间接绘制、地形、特殊风格材质、GPU 模拟和新的 pass；每项研究都有可运行的已有实现作对照。

### 1.2 两个独立维度

| 维度 | 取值 | 含义 |
| --- | --- | --- |
| `render_profile` | `reference_v1`、`standard_v1` | 明确、可版本化的画质和数值默认值 |
| `execution_path` | `reference`、`optimized` | 在相同 profile 下，选择简单逐项执行或经过验证的批次/裁剪优化 |

`reference_v1` 使用单采样、固定灯光/曝光、固定阴影设置，无随机抖动和自适应分辨率。`standard_v1` 首版使用 4× MSAA，其余材质公式与曝光相同；如设备不支持该目标格式和采样数组合，启动时返回明确能力错误，用户可显式选 reference，不隐式改画质却保留原 profile 名称。

参考执行路径使用与优化路径相同的有序绘制项、shader、资源和质量参数，但关闭 CPU 视锥裁剪与实例合批，逐项 draw。优化路径可以少画确定不可见项、将相邻兼容项合批；首版不重排透明对象，不自动改变材质。两条路径的差分用于发现优化错误，不能独立证明共同 shader 正确，因此必须另有解析色块、CPU 变换和材质数值测试。

`experimental:<name>:<revision>` 标识明确启用的研究实现。它必须报告相对哪个已验证 profile 的差异，不自动成为默认值。初期只是 Rust feature 与命名配置，不建立稳定的第三方二进制插件 ABI。

## 2 数据所有权与接口

### 2.1 从状态到绘制

后端消息经 protocol/core 进入权威可见副本。`agf-core` 结合 PrefabCatalog 和局部交互状态，生成纯数据表现描述；`agf-assets` 提供 CPU cooked 数据；`agf-render` 解析资源引用并准备 GPU 帧。`agf-client` 协调 winit、网络、egui、相机和帧调度。

建议内部类型如下。它们是 Rust 内部合同，不是新增 wire 字段；M0 可调整具体泛型/生命周期，但不可改变数据所有权。

| 类型 | 最少内容 | 所有者 |
| --- | --- | --- |
| `PresentationNode` | 稳定 view ID、object ID、prefab/state、显示变换、可见性、pick proxy | core/client 的表现副本 |
| `PreparedScene` | 已解析 mesh/material/sprite 引用、当前动画 pose、静态 chunk、GPU 上传需求 | render |
| `FrameInput` | 02 的 PresentationFrame 与 FrameStamp，另含 frame ID、scene generation、content generation、相机、viewport、profile/path | client/testkit 提供 |
| `DrawItem` | 稳定身份、pass 类别、资源键、对象索引、深度/排序键、bounds | render CPU 阶段 |
| `FrameReport` | 输入版本、资源 ready 状态、draw/triangle 计数、各 pass 耗时、GPU 错误、capture token | render |
| `CaptureTicket` | 目标 frame ID、device epoch、target generation、submission 标识、等待阶段 | render |

表现副本不修改权威 ViewStore。动画、插值、相机和 UI 的变化不会产生业务 patch。网络线程只发送有界数据消息，不直接创建 GPU 对象，也不在 frame 编码期间修改已提取的 DrawItem。

### 2.2 帧边界事务

每帧依次收取已验证权威变更、提交完整内容事务、更新局部输入和动画、提取不可变 FrameInput、准备资源与绘制项、编码场景与 UI、提交、呈现或读回。一个 frame 使用同一 scene generation、content generation 和已应用 revision。后台导入完成的资源只在下一次帧准备时加入，不能令同一对象的几何来自新版本、材质仍来自失效旧版本。

默认单一图形所有者负责设备对象创建、错误 scope 和 Queue 提交。CPU 导入/图片解码可以在线程池运行。初版不要求独立渲染线程；网络、导入和文件监听不得阻塞窗口主循环。将来拆线程时保留相同 FrameInput 和资源消息合同。

### 2.3 UI 与唯一 GPU context

`agf-render` 创建和拥有 `GpuContext`；`agf-client` 的 UI 集成在受限帧阶段借用该 context，创建 egui-wgpu 资源并绘制到 render 提供的 final_sdr view。UI 不请求第二个 Device，不另行 present，不在 frame 中途私自提交业务 compute。

推荐将一帧分为 `prepare_frame`、`encode_scene`、`encode_ui`、`finish_frame` 四个有序步骤。UI pass 结束后才能 copy 截图或提交最终 present；`CaptureTicket` 必须绑定这次完整提交。底层 API 具体借用与 error scope 写法以 M0 锁定版本为准，不能为绕过借用错误把所有对象改成全局可变单例。

## 3 GPU 能力和生命周期

### 3.1 支持目标

正式平台是 macOS arm64/Metal、Windows x86_64/DX12、Linux x86_64/Vulkan。Windows Vulkan 可作为额外诊断路线。初始化记录 OS、adapter 名称/vendor/device、driver 信息（不可得则 null）、backend、请求与实际 features/limits、target 格式及 sample count。

wgpu 文档列出上述原生后端，并规定其深度范围为 0 到 1。[R-S1] 首版不请求 ray tracing、mesh shader、bindless、timestamp query 等额外能力作为必需条件。Timestamp 若支持则启用，不支持时 GPU 时间为 unavailable，CPU 时间不能冒充 GPU 时间。

M0 能力探针至少实际创建目标纹理、深度纹理、基础 pipeline、UI renderer，执行一帧并读回已知色块。仅成功枚举 adapter 不足以证明整条管线可用。

### 3.2 设备和 Surface 状态

设备状态为 `Uninitialized → Ready → Recovering → Ready|Failed`。Surface 另有 `Unavailable`、`Configured`、`Suspended`，其失效不等于 Device 丢失。

| 事件 | 必须行为 |
| --- | --- |
| 零宽或零高、最小化 | 暂停 surface acquire/present，保留逻辑副本；不 configure 0×0 目标 |
| resize、DPI 或地图 viewport 变化 | 合并到帧边界处理，增加 target generation，重建对应尺寸目标；事件到像素转换同时更新 |
| surface outdated | 根据当前非零尺寸重新 configure；失效帧不标呈现成功 |
| surface lost | 重建 Surface，再查询能力并按当前非零尺寸 configure；Device 仍有效时保留其资源，重建失败才进入更高层恢复 |
| surface timeout | 当前帧记录跳过；窗口仍响应；连续异常向上报告，不无限忙循环 |
| device loss | 停止旧提交，所有未完成 capture 标失败，device epoch 增加，使用 CPU cooked 数据重建资源 |
| 内存不足或反复恢复失败 | 结束图形运行并返回结构化诊断；不无限重试分配 |

上述 surface 状态遵循 wgpu 30 的 `CurrentSurfaceTexture`：Suboptimal 可使用当前纹理，但在释放当前 SurfaceTexture 后重新 configure；Occluded 跳过当前窗口帧；Validation 记录对应错误，不当作普通 timeout。任何 configure 都先确保旧 SurfaceTexture 已释放，避免重配时仍持有旧纹理。[R-S9]

首版 device recovery 至多自动尝试一次完整重建；失败进入 Failed，保留报告并允许用户重新启动。恢复后所有 GPU 句柄失效，UI 字体纹理亦重新上传。后端 session 不必因为 GPU 重建而改变；若网络期间已断线，按协议单独同步。模拟 device loss 只验证恢复状态机，不能冒充真实驱动丢失测试。

## 4 资源系统

### 4.1 CPU identity 和 GPU handle

CPU 资产键包含 asset ID、源与依赖 hash、importer version 和 cooked artifact hash。GPU 键还包含 device epoch、用途（例如 base color 与 normal）和格式/采样要求。同一图像用于 sRGB 色彩与线性法线时不能错误复用同一解释方式的 view。

GPU 句柄采用类型明确的 `Handle<T> {slot:u32,generation:u32,device_epoch:u64}`。资源表中的 slot 复用必须增加 generation；整设备重建增加 epoch。读取失效句柄返回诊断或开发占位，不能落到新对象。generation 即将溢出时退役该 slot，不让旧句柄重新有效。

资源状态与 02 统一：CPU 阶段 `Registered → Validating/Cooking → CpuReady`，GPU 阶段 `Queued → Uploading → GpuReady`，任何阶段可进入 Failed。`GpuReady` 至少表示资源与需要的 pipeline 已创建验证、对应上传已排在使用它的提交之前；截图 Ready 还需目标帧完成。GPU resource readiness 与后端同步 Ready 分别记录。

### 4.2 生命周期与上传

首版使用共享资源表与引用计数，static mesh/material/texture 按 cooked identity 共享。使用 `Queue::write_buffer` 等受检查上传路径，不先实现定制显存分配器。动态数据预留容量、几何增长，更新实际变化区间，不每帧重新分配所有 buffer。

记录每个 frame 保留的资源引用以及相关 submission。旧资源可从未来可见表中移除，但在引用它的编码/提交尚未结束时，不主动 destroy 或复用其底层存储；让 wgpu 引用与自有退役队列协同保持生命期。Staging 读回 buffer 完成映射、复制并 unmap 后才能返回池；“固定过两帧”不是安全完成证据。

必须限制待上传字节、cook 任务数与 readback 请求数。满载时返回 busy/排队状态，不能因 Agent 连续 capture 把所有显存耗尽。具体预算由测试环境配置记录，不改变游戏协议队列的合同。

### 4.3 热重载事务

资产或 WGSL 修改产生 candidate generation：CPU 解析与 lint → 创建候选资源/pipeline → error scope 返回无错误 → 在帧边界整体切换。失败保留上一个有效 generation，并报告源文件、行列（可得时）、shader entry point、layout signature 与失败阶段。

切换必须检查当前 scene generation 和资源期待 hash，已取消任务不能重新挂回删除的对象。编译错误后的默认回退是旧有效版本；首次加载失败时开发模式用明确占位，正式测试失败。测试 runner 不允许自动修改 shader 或降低 profile 来“恢复”截图通过。

## 5 CPU 与 WGSL 内存合同

WGSL 对 host-shareable 类型有具体对齐与尺寸规则；Rust `repr(C)` 和 `bytemuck::Pod` 本身不能证明 shader 布局一致。[R-S2] 首版使用显式数组和 padding，避免 Rust bool、平台 usize、裸 Vec3 被直接传入 GPU。

初始布局固定如下，所有矩阵为列主序，类型都是 f32/u32；表中的 offset 和 size 为字节。变更必须增加内部 layout version 并使 pipeline/cache 失效。

| Buffer 类型 | 字段与偏移 | 总 stride |
| --- | --- | --- |
| `CameraGpu` | view_proj mat4@0；inverse_view_proj mat4@64；camera_world vec4@128；viewport vec4@144 | 160 |
| `ObjectGpu` | world mat4@0；normal 三个带 padding 的 vec4 列@64/80/96；索引/flags uvec4@112 | 128 |
| `MaterialGpu` | base_color vec4@0；emissive_xyz/roughness vec4@16；metallic/normal_scale/ao_strength/cutoff vec4@32；flags uvec4@48 | 64 |
| `JointGpu` | mesh-local joint matrix mat4@0 | 64 |

Object flags 的四项为 material index、skin joint offset、skin joint count、feature bits；stable view/object ID 不直接编码成字符串进 GPU。Camera viewport 包含地图 viewport 的 physical width、height、inverse width、inverse height，完整窗口/地图偏移另在 client 输入合同中保存。

首版 group0 放相机/灯光/阴影，group1 放材质和纹理，group2 放对象与 joint 数据。实际 bind layout 的 `min_binding_size`、storage/uniform 类型、visibility 和数量必须与 WGSL 一致。动态 uniform offset 使用设备 limits 中的对齐要求；不把上述 160 字节直接当作动态 offset 步长。

M0/M2 应建立 CPU size/offset 测试、WGSL parse/validate、bind layout 实际创建，以及 GPU sentinel compute/readback：写入可区分值，读取每个字段和矩阵元素，再对照 CPU 期望。只在 Rust 侧检查 `size_of` 不能发现 shader 读取了错误 offset。

## 6 逐帧 pass 和颜色合同

### 6.1 目标与顺序

无论窗口还是离屏，先渲染到 AGF 自己的纹理，再选择末端输出。默认固定 pass 顺序：

1. CPU 提取、动画 pose、draw list、上传与 UI texture 更新。
2. 3D directional shadow pass（环境启用时）。
3. Scene pass：2D 有序 sprite/tile（关闭深度测试/写入），或 3D opaque/mask 后 transparent；其世界片元按 visibility grid 应用迷雾。
4. 世界 overlay：路径、范围、选择环、浮字所需几何；遵守固定遮挡策略。
5. Resolve（如果 MSAA）与显示转换，得到 final_sdr。
6. egui UI pass，覆盖在 final_sdr 上。
7. 可选 capture copy；可选 Surface present pass；提交和异步完成跟踪。

初版不强制深度 prepass，也不建立通用 frame graph。每个 pass 明确读写资源和 load/store 行为；禁止同一个 pass 在未定义读写关系下采样自己的 color attachment。新增 pass 要提交资源关系和测试，不能直接插到列表任意位置。

| 目标 | 格式/含义 | 约束 |
| --- | --- | --- |
| `scene_color` | `Rgba16Float`，线性场景颜色 | sample count 由 profile 固定；需要时 resolve 到同格式单采样纹理 |
| `scene_depth` | `Depth32Float`，0..1 普通深度 | clear=1，opaque/mask compare=Less，写深度；透明不写 |
| `shadow_depth` | `Depth32Float`，单采样 | 非户外场景为单层 2048²（同一深度数组的第 0 层，整场景拟合）；户外世界为 4 级联 × 2048² 深度数组（见 8.3a）；不与主深度复用 |
| `final_sdr` | `Rgba8Unorm`，内容字节已按 sRGB 编码 | 单采样；RENDER_ATTACHMENT、TEXTURE_BINDING、COPY_SRC；截图取这里 |

### 6.2 线性场景和 gamma UI

颜色图像 base color/emissive 使用 sRGB view 采样，结果为线性；法线、metallic、roughness、AO 和 alpha 为线性数据。`#RRGGBB`、tint 和环境 clear_rgb 按作者 sRGB 色值解释，进场景时转换成线性；glTF factor 已为线性，不能再 decode。Alpha 不执行 sRGB 转换。

3D 场景在线性空间求光照、透明混合；2D 世界 sprite 同样在线性空间混合。3D 固定显示曲线为每通道 `mapped=x/(1+x)`（x=max(0,linear_scene)，曝光乘数初始为 1）；2D 为 clamp 到 [0,1]，不套 3D tone map。随后使用标准分段 sRGB 编码函数，写入 **非 sRGB** final_sdr，避免硬件再编码一次。

egui-wgpu 官方 Renderer 优先接受 Rgba8Unorm/Bgra8Unorm 的 gamma 目标。[R-S3] 因此 UI 按其自身 premultiplied/gamma 混合约定直接画到 final_sdr；不要把线性世界 sprite 的 blend/纹理规则复制给 egui。截图验证分别检查世界色块与 UI 色块。

如果 Surface view 是 `*Srgb`，末端 present shader 对 final_sdr 的已编码颜色先做 sRGB decode，再交给 Surface 的硬件 sRGB encode；如果 Surface view 是 Unorm，则直接输出已编码颜色。HDR/广色域输出不在首版基线，Surface 选择 SDR/sRGB gamut。这样截图字节和呈现输入具有同一色彩语义；操作系统显示器色彩管理不由 screenshot hash 代表。

解析色块 `linear_gray_patch` 与 `alpha_overlap_patch` 固定走 2D 显示转换路径：线性 0.5 灰对应约 188 的 sRGB8；红色 alpha=0.5 覆盖不透明蓝色得到线性 (0.5,0,0.5)，对应约 (188,0,188)。它们不经过 3D Reinhard 曲线。

截取的 PNG 标记 sRGB，RGB 保留正确字节；普通完整窗口 capture 最终 alpha 为 1。2D `asset preview` 必须另输出透明 PNG：scene_color 以 (0,0,0,0) 清屏，沿用世界 sprite 的线性预乘混合，显示转换先对 alpha>0 的 RGB 反预乘，再做 sRGB encode，PNG 保存 straight RGBA；alpha=0 时 RGB 固定为 0。该预览不绘制 UI，深浅背景对照图另行合成。透明预览与普通窗口 capture 是同一 renderer 的显式输出模式，不能通过抠除某种背景色制造透明。

## 7 2D 绘制与拾取

### 7.1 有序队列与批次

2D 绘制键为 `(layer,anchor_v,stable_view_id,subitem_index)`，按从后到前执行；静态 ground chunk 在所属层先排。相同位置不以 hash map 遍历或加载完成先后决定顺序。对象当前状态的旋转、tint、frame 和 pivot 在 CPU 提取阶段确定。

Sprite shader 采样 straight-alpha 源颜色，在线性空间乘 tint，再在输出时转为 premultiplied RGB；混合为 color `(One, OneMinusSrcAlpha)`，alpha 同样使用可合成的 premultiplied 规则。不得同时在 cook 和 shader 各做一次 premultiply。透明像素的 RGB 边缘扩展与 alpha 保持分开，不修改点击 alpha。

优化路径只合并绘制队列中相邻且纹理/采样器、blend、shader、scissor 等完全兼容的项。跨透明排序边界不能因使用同一 atlas 而合批重排。Tilemap 按 32×32 chunk 保存稳定绘制项，Tiled flags 在 CPU cook 统一解码；空格不产生 quad。

### 7.2 CPU 参考拾取

输入统一为相对于地图 viewport 的 physical pixel；先处理 UI capture、DPI 和 viewport offset，再逆投影为地图位置。不要让 testkit 直接选择 object ID 后就声称鼠标路径通过。

Proxy 命中使用 04 中明确的 map-unit shape/offset。2D 候选按绘制逆序处理：`passthrough` 不阻挡，`block` 终止继续寻找，`target` 选中对应逻辑对象。Alpha picking 使用源图当前 frame 的 texel alpha、正确 UV/翻转和边界，阈值读取 content 中必填的 `pick.alpha_threshold`（[0,1]，例如 0.1）；代理不参与图形 Sfit 的重复缩放。目标集合先做 observer visibility 过滤。

原始 pointer press、move、release、drag 阈值和 UI focus 路径需要独立用例。用于测试的语义 select 是调试便利 API，只证明选择状态，不能替代端到端鼠标验收。

## 8 3D 渲染与动画

### 8.1 投影、面向和深度

采用右手世界、+Y 上、地图 +v 对应 +Z。view/projection 使用与 wgpu 0..1 深度一致的数学函数；禁止把 OpenGL 的 -1..1 projection 直接上传。顶点 front face 固定为 CCW，正 determinant opaque/mask 默认背面剔除；负 determinant 静态节点应翻转 front-face variant 或 cook 后调整，双面材质不剔除。Normal 使用 inverse-transpose；tangent handedness 处理 determinant 符号。

使用近/远平面、非对称轴标、相机旋转和负 determinant 测试；单个默认立方体不足以覆盖这些错误。CPU 投影/逆投影和拾取射线使用相同已解析相机矩阵，但测试 oracle 必须另用解析点或独立公式验证，以免两个错误函数互相抵消。

### 8.2 材质和灯光公式

首版 metallic-roughness 正向材质使用 GGX NDF、Schlick Fresnel 和 Smith-Schlick 近似遮蔽，固定 epsilon。令 roughness `r=max(0.045,input_r)`、`a=r²`，`NoV/NoL/NoH/VoH` 均为对应方向点积在 [0,1] 的值：

- `F0=mix(vec3(0.04),base_color,metallic)`，`F=F0+(1-F0)*(1-VoH)^5`。
- `D=a² / (π * (NoH²*(a²-1)+1)²)`。
- `k=(r+1)²/8`，`G1(x)=x/(x*(1-k)+k)`，`G=G1(NoV)*G1(NoL)`。
- `specular=D*G*F/max(4*NoV*NoL,1e-5)`。
- `diffuse=(1-F)*(1-metallic)*base_color/π`。

直接光为 `(diffuse+specular)*E_dir*NoL*shadow`。本版显示归一化固定 `E_dir=sun_illuminance_lux/10000`，环境项为 `(ambient_brightness/1000)*base_color*(1-metallic)*AO`；加上线性 emissive 后送入显示转换。这是 AGF 的基础画面归一化，不声称完整物理摄影曝光或环境光积分。没有 IBL 时金属在缺少直接光的方向会暗，后续 IBL 实验必须单独版本化。清空色不经过灯光，只按显示路线转换。

glTF metallic 取纹理 B、roughness 取 G、AO 取 R；factor 相乘，缺失纹理按白或指定中性值。Normal texture 映射到 [-1,1]，X/Y 乘 normalScale 后规范化，使用固定 tangent basis。没有有效 UV 却引用纹理、法线贴图缺有效 tangent 等问题在 cook 阶段解决或失败；不把黑模型留给玩家猜测。[R-S4]

`KHR_materials_unlit` 使用线性 base color/tint，加其定义允许的 alpha 路径，不进行 PBR 光照。它与 2D 的共同颜色测试可用于发现 sRGB 双重变换。

### 8.3 阴影和透明

单方向光、单正交 shadow map（2026-11-24 起为 2048²，即级联深度数组第 0 层；采样改为线性比较 + 3×3 tent PCF），单采样。使用当前可见 caster/receiver world bounds 的 light-space union（包括地图 ground），四周扩展一个 map unit；近远平面包围该 union，中心对齐 shadow texel，空场景采用地面 bounds。方向由 environment 的 sun yaw/pitch 决定；至少验证太阳方位与阴影相反方向。

Shadow depth clear=1，比较 LessEqual；接收端使用固定 3×3 PCF、normal bias 0.005 map unit，depth bias 的初值为 constant=2、slope_scale=2、clamp=0。偏移、PCF 和范围进入 profile fingerprint；改动必须重建基线。实现报告要给出实际光矩阵和 light bounds，便于诊断 acne、peter-panning 与范围裁切。有界场景（如地牢）仍用上述单张整场景阴影图；户外世界改用 8.3a 的级联阴影。

Opaque 与 alpha-mask 写深度；mask 按 glTF alphaCutoff 判定，主 pass、shadow pass 必须用同一 alpha 纹理/阈值。Blend 材质按相机空间深度从远到近、stable ID 打破平局，读深度、不写深度，采用线性 premultiplied 混合；首版 blend 不投射半透明阴影。交叉透明面不能由简单排序完全正确解决，该限制在 asset lint/文档中说明，未来 OIT 可独立实验。

迷雾使用不带 mip 的整数 grid texture，cell flags 区分未探索、已探索未可见和当前可见。`visibility.mode=all` 跳过该项；grid 原点、cell_size 和宽高来自协议状态。世界位置转换回 map 坐标后用 floor 定位，边界外视为未探索。参考 profile 的未探索 RGB 为线性黑，已探索未可见把线性世界 RGB 乘 0.25，当前可见不变；遮罩在 tone map 之前应用，UI 不被遮罩。该效果只隐藏公开地图细节，后端仍必须不下发观察者无权知道的动态事实。Overlay 和 proxy 创建必须使用相同 visibility 策略，不让路径提示泄漏隐藏对象。

### 8.4 动画采样和 skin

CPU 保存 node 层级、rest TRS、clip channel、时间采样和 skin joint 列表。每帧动画时间由 presentation clock 给出，测试使用整数 tick；网络 wall clock 不直接推进 clip。没有动画 channel 的属性维持 rest pose。STEP/LINEAR/CUBICSPLINE 实现均有小型解析夹具，四元数按合法插值规则规范化；一次性动画和 fallback 不修改 ViewStore。

对 mesh node，设其 asset-space 全局矩阵为 `Gmesh`、第 j 个 joint 为 `Gjoint[j]`、inverse bind 为 `IB[j]`。上传 mesh-local joint matrix：

`J[j] = inverse(Gmesh) * Gjoint[j] * IB[j]`。

顶点位置为 `Mwrapper * Gmesh * Σ(weight[j]*J[j]) * source_position`。不能既把 joint 变到 world space，又在 vertex shader 重复乘对象 world。省略 inverse bind 时使用 identity；joint 顺序严格按 skin.joints，不能按节点名称重新排序。[R-S5]

首版拒绝 skin 的非均匀/负尺度，蒙皮 normal 采用相同权重混合 joint 的 3×3 旋转/均匀尺度部分，经过对象 normal matrix 后规范化；CPU 参考按同一明确定义计算。该近似与 LBS 的局限在变形压力夹具中保留，不声称有高质量体积保持。动态 skin bounds 采用保守联合：cook 为每个 joint 保存其非零权重顶点的 bind-space AABB；逐帧将各 AABB 的角点按对应 joint 与 world 变换，再取 union。非负归一化 LBS 权重保证顶点位于这些变换结果的凸包内，因此可用该 union 包围；不能仅测试三个抽样时刻便声称整个 clip bounds 保守。暂未实现该 bounds 的 skin 不做视锥裁剪，shadow bounds 采用全部 joint 变换后的整 mesh bind AABB union 作较宽回退，避免 bind-pose AABB 把动作或阴影裁掉。

### 8.5 3D 拾取及可选 GPU ID

默认 CPU ray 对 box/capsule 代理相交；选择最近可交互命中，按 `target/block/passthrough` 和稳定 ID 决定，不依赖 mesh triangle 遍历顺序。地面输入由射线与声明地图平面相交，平行、相机后方或 bounds 外结果明确为无命中。

GPU ID picking 只作为额外执行路径：同帧生成稳定的 draw-ID→view/object 映射，ID=0 为空；readback 必须携带 frame ID、scene generation、revision、相机/viewport hash。返回时若对象已删除、scene 已切换或输入对应版本已失效，不提交旧目标。由于 proxy 与真实像素命中语义不同，实验必须显式声明按代理或按可见 mesh 取 ID，不能无声替换生产默认语义。

### 8.3a 户外世界渲染路径

以下仅用于挂载 `OutdoorScene` 的户外世界；有界场景保持上文路径。

- **纹理过滤**：所有材质/模型纹理上传时在 CPU 构建完整 mip 链（sRGB 在线性光下平均，法线贴图平均后重新规范化），采样为三线性 + 16x 各向异性；nearest（像素风）材质不做缩小过滤。代码在 `crates/agf-render/src/mips.rs`、`models.rs`。
- **级联阴影**：4 级联 × 2048² 深度数组；practical 分割、包围球拟合、texel 对齐，采样为 3×3 tent 的双线性比较，级联间混合，按级联裁剪 caster。代码在 `lighting.rs`、`lighting.wgsl`。
- **地形层**：`OutdoorScene.terrain_layers` 含 5 层（草/路/沙/林/岩），1024² 2D 数组纹理带 mip。地面层用 XZ 平面采样，并以旋转的第二次采样去平铺；岩石在陡坡用三平面 + whiteout 法线（修复旧悬崖拉伸）；层间按高度混合，并有宏观变化。未绑定层时保留程序化生物群系。代码在 `outdoor.rs`、`outdoor.wgsl`（`terrain_layered`）。
- **植被材质路径**：`Material.foliage` 标记双面、顶点着色器风动（帧 uniform 在 group 0，使阴影 caster 同步摆动）、太阳透射，以及 4x MSAA 下的 alpha-to-coverage。
- **太阳色与散射雾**：`Atmosphere.sun_color`、`sun_inscatter`（朝向太阳的太阳色雾）；地形/水/模型共用同一雾模型（村落预设把户外空气雾设为 0）；天空在不透明几何之后绘制。
- **AgX**：`PostFx.agx` 保持既有 AgX/ACES 选择；户外预设的 Filament AgX look 由世界数据显式启用（见 §8.3l）。
- **统一世界编码器**：`crates/agf-render/src/lib.rs` 中原先重复的世界编码合并为一个 `encode_world_into_linear`，`draw` 与 `draw_rge_ui` 共用。
- **分块地形（CDLOD）**：`OutdoorScene.heightfield: Option<Arc<TerrainHeightfield>>`（边长、分辨率、最小角世界 XZ、`R32Float` 高度，可选远景环 `far_ring`，以近场中心为中心）。存在时替代三角网格地形绘制与投影。一个 32×32 网格实例化到 CPU 每帧四叉树选出的节点：节点尺寸逐级减半、LOD 距离逐级加倍（`TerrainLod.range_factor` 默认 5，低于约 4.5 时单测可测出裂缝），按节点 min/max 高度金字塔做视锥剔除；顶点着色器 `textureLoad` 手工双线性采样高度，并按 CDLOD 规则把奇数顶点形变到偶数邻点，相邻级别无裂缝（`terrain_chunks.rs` 单测在 CPU 上逐条共享边验证）。法线由 CPU 预计算为 `Rgba8Snorm` 纹理，片元逐像素采样。远景环用同一路径、自己的纹理：近场范围（内缩一个远景 texel 形成重叠）内 discard，外缘按半径淡入天空并在末端丢弃（只有与洞或外缘相交的补丁走带 discard 的着色器，见 §8.3d）；有远景环时天空 shader 的绘制山脉层关闭。片元与网格地形共用 `terrain_shade`（扫描层或程序化），没有逐顶点权重时用通用规则（`TerrainSurfaceRule`：水面以上一定高度内为沙，陡坡为岩，其余为草）。阴影：每个级联按其光视锥独立选节点，默认粗一级（`shadow_lod_shift=1`）。调试计数 `Renderer::terrain_chunk_stats()`。代码在 `terrain_chunks.rs`、`terrain_chunks.wgsl`。
- **作者网格地形洞（`TerrainHeightfield.mesh_hole`）**：给出 XZ 矩形时，近场在矩形内 discard（选点跳过完全落在洞内的节点，片元用与远景环相同的切洞着色器），场景自带的三角网格地形（`OutdoorScene.terrain_vertices`）照常绘制、投影、进预通道，与分块地形并存；未设置时仍按上文由分块地形替代网格地形。洞内高度应跟随网格（世界构建器在边缘 8 格内取精确高度、更里面下沉 3 m，避免隐藏的高度场给网格投影）。
- **积雪规则（`TerrainSurfaceRule.snow`）**：分块地形（近场与远景环）按高度（起始高度 + 过渡带，噪声抖动雪线）和坡度（法线 Y 区间）混入雪（数据给反照率），粗糙度提到 0.6、法线向几何法线收 60%。默认无雪。分块地形的岩石层另按视距（25–250 m）混入约 11 倍大的三平面平铺，减轻公里尺度山体上的扫描重复（只作用于分块地形，网格地形逐位不变）。
- **空气透视（`Atmosphere.aerial: AerialPerspective`，默认关闭）**：在 `apply_atmosphere` 的高度雾之后，对视线做单次散射：Rayleigh（每通道 β，海平面 5.8/13.5/33.1 ×10⁻⁶ m⁻¹ 乘倍率）+ Mie（灰色 β），密度按 `exp(-(y - 参考高度)/H)` 指数衰减，直线路径的密度加权长度用闭式 `len·ρ(y0)·(1-e^{-Δy/H})/(Δy/H)`；`T = exp(-(βR·LR + βM·LM))`，`颜色·T + 内散射·(1-T)`，内散射按两种介质光学厚度加权：Rayleigh 取天空低空颜色（世界构建器用预设的地平线/天顶色按天空 shader 的 0.62 缩放求得，远山因此融进其后的天空），Mie 取更亮更灰的地平线色并加太阳色 × 归一化 Henyey-Greenstein 相函数（朝太阳的光晕）。地形（近场与远景环）、模型、叶卡、草、水都经 `apply_atmosphere`，天空本身不加。关闭时着色逐位不变（GPU 测试覆盖）；远处偏蓝、对比降低由 `tests/aerial_perspective_gpu.rs` 验证。
- **远视距深度**：深度约定不变（`Depth32Float`、0..1、LessEqual、非反向 Z）。30 km 远平面配 near ≥ 1 m：20 km 处的深度分辨率约数十米量级，远山之间相距公里级，不产生可见 z-fighting；近场与远景环靠 discard 分区而不是共面重叠。near 更小（如 0.2 m）时远处误差按 1/near 放大，届时再评估反向 Z。
- **pass 剖析与消融**：`Renderer::profile_skip` 可跳过指定 pass，`Renderer::terrain_profile_skip` 做地形细分消融（§8.3d）；`agf scene-gate` 以连续吞吐 + 消融给出分 pass 耗时。耗时在 GPU 被其他进程占用时测得，数字只作相对参考；场景质量门禁与流程见 `12-agent-creative-pipeline.md` §6。

世界文件驱动（`agf-world/0.1` → 渲染数据，客户端 `world_builder.rs`）：近场高度由 agf-assets 的噪声 + 侵蚀生成并按参数哈希缓存（`target/world-cache/`，缓存键不含远景环）；远景环由 `terrain_gen::generate_far_ring` 用同一噪声在近场外生成，在 `blend_m` 内从近场边缘高度过渡，并加上按半径从 `mountain_rise_m[0]` 增长到 `[1]` 的山脉噪声层（映射到 `[0, 振幅]`）；随后 `stitch_near_to_ring` 把近场外缘（默认两个远景格）拼到远景环的插值上，网格对齐时接缝误差为 0（单测），不对齐时为厘米级并给出诊断。`terrain.water_level_m` 以下生成水面网格（近场细、远景环粗，作者补丁内由补丁自带水面）。

未实现（下一阶段）：平面水面反射。TAA/TAAU、自动曝光与每镜头 LUT 见 §8.3c（R-5a，默认关闭）。GTAO、接触阴影与天空 IBL 已按 §8.3b 1–4 实现，水面 SSR 与折射按 §8.3b 5 实现（均默认关闭，户外村落预设打开）。旧 SSAO 已移除的结论不变。


### 8.3b 写实核心（第二批，设计已冻结，见 ADR-018）

1. **预通道**：单采样 `Depth32Float` + `Rg16Float` 视空间法线（八面体编码），与主通道同一相机；不透明模型、alpha 测试叶卡（LOD1 网格）、地形。主通道深度仍由 MSAA 主通道自己写，不复用（MSAA 与单采样不兼容）。
2. **GTAO**：半分辨率，每像素 2 个切片 × 4 步，半径以米为单位（默认 1.5 m），输出 R8 遮蔽 + 时间/空间降噪（4×4 双边模糊，深度权重）后上采样；主通道材质 AO 与它相乘，只作用于环境光项（不压直射光）。
3. **接触阴影**：沿太阳方向在深度缓冲里步进 16 步、最长 0.6 m，乘到直射阴影上，弥补级联阴影的纹素偏移造成的“漂浮”。
4. **天空 IBL**：时段或天空参数变化时，把解析天空（含远山层关闭）渲染到 128² 立方图，预滤波 6 级 GGX 镜面 mip，投影 SH9 漫反射；替换现有两色半球环境光（`Atmosphere.hemi_*` 作为无 IBL 时的回退）。
5. **SSR + 平面回退（水面）**：水面片元在预通道深度里做层次步进反射，失败时回退到天空 IBL；折射按水深偏移采样场景颜色副本。
6. **TAA**：亚像素抖动 + 运动向量（静态场景用相机重投影即可，动画物体先不写运动向量，接受轻微拖影），邻域裁剪；之后 MSAA 可降到 1× 或保留。
7. **自动曝光 + LUT**：亮度直方图（计算或降采样链）→ 平滑曝光；每个镜头可选 3D LUT（数据文件）。

全部参数都是数据（world/scene 描述或 PostFx/Atmosphere 字段），不写村落专用值。

**1–4 实现状态**（`crates/agf-render/src/realism.rs`、`realism.wgsl`、`realism_types.wgsl`）：
- 开关与参数在 `Atmosphere.realism: Realism`（`gtao`、`gtao_radius_m` 默认 1.5、`gtao_intensity`、`gtao_max_distance_m`、`contact_shadows`、`contact_length_m` 默认 0.6、`contact_thickness_m`、`sky_ibl`、`ibl_diffuse`、`ibl_specular`），全部默认关闭；关闭时主通道着色与旧版逐位相同（GPU 测试覆盖）。仅 Diorama 模式生效；IBL 需要 `OutdoorScene` 的解析天空。
- 预通道：需要 GTAO 或接触阴影时，在主通道前画单采样 `Depth32Float` + `Rg16Float` 八面体法线。法线存**世界空间**（偏离上文“视空间”：屏幕空间算法全部用逆 view-projection 在世界空间重建，省掉单独的视矩阵；编码与精度相同）。覆盖：不透明模型（叶卡按材质 cutoff 做 alpha 测试，跳过半透明部件）、原始盒体、网格地形、分块地形近场（远景环不进预通道，超出任何 AO/接触半径）。草与水不进。复用各自顶点着色器，新增 `prepass_fragment` / `terrain_prepass_fs` / `terrain_chunk_prepass_fs`。
- GTAO：半分辨率全屏片元通道，2 切片 × 每侧 4 步（二次分布），XeGTAO 的余弦加权弧积分与距离衰减，4×4 交错噪声；4×4 深度加权模糊；结果纹理 `Rgba16Float`（AO、接触阴影、视深）。主通道片元用 `realism_begin(frag_xy, world)` 按屏幕位置取 4 个半分辨率纹素，双线性 × 深度相似权重上采样（4×MSAA 下按像素中心着色），AO 只乘进 `shade_pbr_ambient`（环境/间接项），模型、地形、草、叶卡共用。
- 接触阴影：与 GTAO 同一通道（半分辨率），沿太阳方向在预通道深度里步进 16 步、最长 `contact_length_m`，厚度容差 `contact_thickness_m`，命中后按射线末段淡出，乘到 `shade_pbr` 的直射阴影项（盒体着色同样）。
- 天空 IBL：天空键（`OutdoorSky` 参数、太阳方向、`Atmosphere.ground_color`、是否有远景环）变化时重烘：解析天空（不含日盘与日冕，太阳是直射光；地平线以下混到 `ground_color`；绘制山脉层按 §8.3a 规则——有远景环时关闭）渲到 128² 源立方图并降采样完整 mip，GGX 预滤波到 6 级 mip（滤波重要性采样，64 样本），计算着色器以 16² mip 投影 SH9（预乘 Â_l/π）。打开后替换两色半球环境光与反射方向的天/地混合；`Atmosphere.hemi_*` 仍是关闭 IBL 时的回退。水面反射改为取预滤波立方图 mip 0（不再逐像素求解析天空）。云随时间漂移不触发重烘。
- 消融：`profile_skip` 64 = 预通道 + GTAO + 接触阴影，128 = IBL 查询（回退半球）；`agf scene-gate` 的 PARTS 已包含这两项，`--skip MASK` 可按掩码出 A/B 截图。

**5 实现状态**（水面 SSR + 折射；`outdoor.rs`、`outdoor.wgsl` 的 `water_fs`、`realism.rs` 的 `SceneCopy`、`lib.rs` 的 `encode_world_into_linear`）：
- 数据在 `OutdoorWater`：`ssr`、`ssr_steps`（默认 28，钳到 4..=64）、`ssr_max_distance_m`（80）、`ssr_thickness_m`（0.6）、`refraction`、`refraction_strength`（0.12 m / 单位法线倾斜 / 米水深，水深上限 2 m）、`absorption`（每米 RGB 消光）、`scatter_color`（深水散射色）。两项默认关闭；关闭时不拆主通道、不分配场景副本，水面着色与旧版逐位相同（GPU 测试覆盖）。
- 场景颜色副本：任一水面效果开启时主通道拆成两段：第一段画地形、不透明模型、草、天空；4×MSAA 时第一段直接 resolve 到副本 mip 0（`Rgba16Float`、4 级 mip，盒式降采样），单采样时用纹理拷贝；第二段 Load 颜色/深度继续画半透明部件、水、VFX，最后 resolve 到 `scene color`。半透明部件不在副本里（不会出现在反射/折射中）。
- 预通道：水面效果开启时即使 GTAO/接触阴影关闭也画预通道（GTAO 不跑）；分块地形此时把远景环也画进预通道（同样的近场洞与外缘裁剪），以便湖面反射远山与折射取到水深。水与草不进预通道。
- SSR：世界空间沿反射方向做二次分布的线性步进（近密远疏），每步投影到屏幕与预通道深度比较，厚度测试为 `ssr_thickness_m + 步长`，命中后 5 次二分细化；按视口边缘、距离（最后 40%）、朝向相机的射线与粗糙度淡出；未命中回退到原有天空反射（开 IBL 时为预滤波立方图，否则解析天空）。步进用的法线朝竖直方向收 60%（完整波浪法线会把命中打散成噪点），回退方向仍用完整法线。偏离 §8.3b 原文“层次步进”：本版为线性 + 二分，没有深度金字塔。
- 折射：按波浪法线 × 水深偏移场景副本采样点；偏移点的深度若在水面之前则退回不偏移。水深来自预通道深度重建的河床点（水面 y − 河床 y），预通道无内容（天空）时退回顶点水深。透射 `T = exp(−absorption × (视线路径 + 竖直水深))`（后者近似阳光下行），颜色 `副本 × T + scatter × 日照 × (1 − T)`，焦散乘 T；岸边泡沫与 alpha 用同一重建水深。折射开启时水面不透明（3 cm 软边），泡沫自己做 0.18 m 边缘淡入。
- 已知限制：副本颜色已含一次雾，水面再加一次（近似，村落雾很淡）；SSR 看不到草（不在预通道）和屏幕外物体；无平面反射回退（成本是整场景再画一次，下一步视需要做低分辨率版）。
- 消融：`profile_skip` 16（水 + VFX）或 64（预通道）同时关闭水面屏幕效果与主通道拆分。

### 8.3c 时间重建 / 超分阶段（R-5a，见 ADR-019）

一个接口、可插拔后端：输入是渲染分辨率的抖动 HDR 颜色与预通道深度，输出是输出分辨率的 HDR 图，再进后处理。代码在 `crates/agf-render/src/temporal.rs`、`temporal.wgsl`（时间阶段），`grade.rs`、`exposure.wgsl`、`post.rs`/`post.wgsl`（曝光与 LUT）。全部默认关闭；关闭时（含非默认参数）帧逐字节不变（GPU 测试覆盖）。

- **数据**：`Renderer::set_temporal(Temporal)`：`enabled`、`backend`（`Wgsl` 本票；`MetalFx` 为 R-5b、`Dlss` 为 R-5c，本构建不可用时自动回退 WGSL 并在 `TemporalStatus.fallback_reason` 写明）、`render_scale`（钳到 0.5..=1，调校/测试档位 50/59/67/77/100 %）、`history_blend`（历史上限，默认 0.1）、`clip_gamma`（1.25）、`sharpness`（RCAS 0..1，默认 0.35）、`hashed_alpha`、`cut_distance_m`/`cut_angle_deg`（镜头切换判定）、`disocclusion_blend`。世界文件 `render.temporal`（`backend` 含 `off`、`render_scale`、`sharpness`、`history_blend`、`warmup_frames`）与 `render.auto_exposure`；相机 `exposure_bias_ev`、`lut`（相对世界文件的 `.cube`）、`lut_strength`。
- **共享输入**：Halton(2,3) 亚像素抖动只加在写入相机 uniform 的投影上（剔除、半透明排序、级联阴影用未抖动矩阵）；相位数 ≈ 8/scale²（8..32）。渲染比例与输出尺寸分离：世界 HDR/MSAA/深度目标与预通道、GTAO、场景副本按渲染尺寸分配，后处理与 UI 按输出尺寸；纹理 LOD 偏置 `log2(scale)` 经 `RealismGpu.contact.z` 送到模型材质（`textureSampleBias`）和扫描地形层（梯度乘 `2^bias`）。时间阶段开启时总是画预通道（含远景环），其深度用于相机重投影与去遮挡；上一帧深度拷到 `temporal previous depth`。
- **运动向量**：由深度做相机重投影（3×3 最近深度膨胀到前景）。偏离 R-5a 原文“预通道输出逐像素运动向量”：没有单独的速度目标；风动植被、草、风车叶、船等自己运动的物体没有逐物体运动，靠邻域裁剪去拖影（裁剪框随屏幕速度收紧）。逐物体速度要给预通道加第二个颜色目标并让每条顶点路径算上一帧位置（风动需上一帧时间，模型需上一帧变换），列为后续。水与草不进预通道，其重投影用其下的地形深度。
- **WGSL 解析**（TAA 100 %、TAAU < 100 %）：当前估计取离输出像素中心最近的渲染样本（距离按输出像素计），置信权重 `exp(-2 d²)`；历史 alpha 存累计权重（上限 `1/history_blend - 1`），混合系数 = 当前权重 / (累计 + 当前权重)，所以 100 % 时收敛到像素内抖动样本的均值（近似盒式超采样），低于 100 % 时只有落在附近的样本有分量。历史用 5 次双线性的 Catmull-Rom 取样；YCoCg 3×3 均值 ± γσ 与最小/最大取交的盒子做裁剪（Playdead 式向中心裁剪）；按上一帧深度在 2×2 内找同一表面，距离超过 `0.05 m + 3 % × 视距` 判为去遮挡（混合系数至少 `disocclusion_blend`、累计清零）；最终混合按 `1/(1+亮度)` 加权防闪烁；重投影出屏、镜头切换（眼点跳变 > 3 m 或视向变化 > 20°）、显式 `reset_temporal_history()`、尺寸或比例变化时重置历史。之后 RCAS 式锐化（在可逆色调映射域上做，限制 -0.1875 × 强度）写到输出分辨率的 `temporal resolved`，后处理读取它。
- **MSAA 关系**（ADR-019，两案实测见该行与 `docs/research/renders/09-temporal/`）：保留 4× MSAA 主通道 + 时间阶段（植被继续用 alpha-to-coverage）；1× 渲染器时植被改用哈希 alpha（`coverage` 与逐帧交错梯度噪声比较），由时间累积消除，作为可选的低成本路径（当前受既有 1× 植被卡片底色缺陷影响，未采用）。
- **后处理拆分**：超分前 = 主通道光照、雾、空气透视、水面；超分后 = 自动曝光、bloom、色调映射、调色、暗角、LUT、UI（原生分辨率）。
- **自动曝光**：对后处理输入（输出分辨率）每隔约 1/640 尺寸取样做 64 桶 log2 亮度直方图（-14..6 EV，纯黑不计），去掉最暗 `low_fraction`（10 %）与最亮 `1 - high_fraction`（10 %）后求平均对数亮度；目标系数 `key / 平均亮度`（key 默认 0.18，钳到 `2^min_ev..2^max_ev`）；按 `speed_up`/`speed_down` 在对数域指数逼近，`instant` 每帧直接取目标（离线截图用；scene-gate 总是 instant）。系数乘在 bloom 提取和合成的场景亮度上，再乘镜头曝光偏置 `2^exposure_bias_ev`；两者关闭时乘数恰为 1。
- **LUT**：`Lut3d::parse_cube`（`LUT_3D_SIZE`、`DOMAIN_MIN/MAX`、`TITLE`，拒绝 1D），上传为 `Rgba16Float` 3D 纹理（x=R，y=G，z=B），在 sRGB 编码后按纹素中心三线性查表，按 `lut_strength` 混合。数据：`examples/luts/dusk_alley.cube`（低调暖：压暗中间调、压脚、琥珀高光、棕色低饱和暗部）与 `neutral_day.cube`（以中灰为不动点的轻 S 曲线、饱和 +5 %），由 `tools/make_grade_luts.py` 生成。
- **记录**：`Renderer::temporal_status()`（请求/实际后端、回退原因、渲染/输出尺寸、MSAA、哈希 alpha、mip 偏置、抖动相位、历史帧数）。scene-gate 的 `gate.json` 中 `render_profile`（画质设定）与 `temporal.status`（实际执行路径）分开记录，并写每个镜头的 grade 与曝光。`--warmup N`（开启时间阶段默认 32）在每个镜头重置历史后以静止时间先画 N 帧再截图；`--sequence N` 截连续动画帧检查拖影。
- **`draw_rge_ui`**：同一路径；开启时间阶段或自动曝光时不再按场景键缓存视口帧。
- **测试**：`temporal.rs` 单测（Halton 值、抖动居中与覆盖四象限、抖动矩阵精确平移像素、重投影与 CPU 投影一致、静止相机零运动、渲染尺寸与 mip 偏置、镜头切换、后端回退）；`grade.rs` 单测（.cube 解析、恒等 LUT、两份 LUT 的范围/单调/色调）；`tests/temporal_gpu.rs`（1× 渲染器：静态场景 TAA 与 4×4 超采样参考的边缘误差 1.85 vs 无 AA 5.52（8 位均值）；TAAU 67 % 3.49 < 原生无 AA；移开的盒子 8 帧后无残影；亮暗相差 64 倍的同一场景自动曝光后平均亮度差 < 12 %、系数比 ≈ 64、平滑模式逐步逼近；恒等 LUT 逐像素差 ≤ 1；关闭设置逐字节不变；不可用后端回退并报告）。

### 8.3d 地形性能（P-1）

世界文件路径（rivervale，2560×1440、4×MSAA、TAA 100 %、release、M1 Max）先剖析后改。证据与原始数字在 `docs/research/renders/p1-terrain-perf/`（`p1-terrain-perf.json`、前后图、并排图、远山条纹裁剪）。GPU 始终与用户的 agf-client 窗口（PID 714，未停）和系统进程共用：ioreg 利用率运行前约 23–28 %，部分时段 95–100 %；新旧二进制交替运行，取最好帧与中位数，数字只作相对比较。

**剖析工具**：`agf scene-gate --terrain-ablation [--profile-rounds N]` 在原有 pass 消融之外加地形消融（`Renderer::terrain_profile_skip`，`TERRAIN_*` 常量）：远景环主视图、近场主视图、地形进预通道、远景环进预通道、地形进阴影、远景环进阴影、地形着色换平色，以及着色内部的程序噪声 / 层纹理 / 光照。gate.json 另记中位数边际与 `terrain_chunks`（含走 discard 的补丁数 `cut`）。

**改前边际（ms，7 轮最好帧之差，castle / lakeside；alley 这一轮噪声过大不列）**：天空+地形 14.4 / 16.6，其中地形分层着色 13.9 / 14.7、远景环主视图 6.3 / 7.2、近场主视图 2.3 / 1.2；地形进预通道 0.5 / 0.6（远景环 0.4 / 0.4）、地形阴影 0.2 / 0.5（远景环 0.3 / 0.6）。结论：瓶颈是片元着色，不是几何、LOD、预通道或阴影。原因有二：（1）有作者网格洞时近场、以及整个远景环都用带 `discard` 的管线，Apple TBDR 对这类管线不做隐藏面消除，被房屋、树、近处地形挡住的远山与近场片元都完整着色；（2）分层着色本身重（每层 3 次取样、两层去平铺、岩石三平面 ×2、5 个 fbm4、光照），其中噪声、纹理、光照的单项消融分别约 1.5–4、1.4–3.5、0.5–2.6 ms，其余是寄存器压力。

**改动**（全部通用，无场景常数）：
1. 按补丁分 discard：CPU 选点时判断补丁盒是否与洞矩形相交或超出外缘半径，只有这些补丁（rivervale 主视图约 15 / 125）走 `terrain_far_fs` / `terrain_far_prepass_fs`；其余用无 discard 的 `terrain_chunk_fs`（远景环外缘淡入天空移到这里，对无淡出的场为空操作）。每个场另带 `flags.x` 决定是否取屏幕空间 AO/接触阴影，保持旧行为（只有无洞近场取）。单这一项 castle 30.4 → 22.4 ms、alley 25.5 → 18.0 ms（同一轮）。
2. 按足迹滤波的噪声 `fbm4_filtered(p, fw)`：每个八度在像素足迹从 0.75 到 3 个格点单位时淡到均值 0.5，超过后跳过；区间按 8×8 盒式超采样参考拟合（`tests/noise_filter_gpu.rs`，足迹 ≥ 0.3 时误差都低于点采样，≥ 2 时低于其 60 %，方差随足迹单调下降）；细足迹时与 `fbm4` 逐位相同。用于宏观变化、干斑、去平铺遮罩、雪线抖动。
3. 按 LOD 取层：地面层每像素覆盖 0.25–0.5 个平铺时淡到该层末级 mip 均值（两次取样、不取法线贴图），完全淡出后不取纹理；去平铺遮罩饱和为 0 或 1 时只取用到的那一次；三平面权重 < 2 % 的投影不取样（其余重归一）；岩石过 250 m 只取大平铺；干斑只在草/林地权重 > 0 时算；雪线噪声在高度或坡度上不可能生效时跳过。
4. 远山条纹：岩石大平铺（约 70 m）在 10–16 km 外每块只占 ~10 px，扫描图的水平层理重复成整面山的横纹（旧图 07/11 轮可见）。在每块 30 → 12 px 之间淡到层均值（法线用几何法线），条纹消失；该区域竖直梯度均值减半（见 json）。这是本票唯一有意的画面变化。
5. 五层采样改为具名变量（去掉动态下标数组），结果与改前在无 TAA 截图下逐像素平均差 < 0.01。

**未改及原因**：LOD 范围（`range_factor` 5 已接近 4.5 的裂缝下限，近场主视图几何 < 2 ms）、远景环视平线/遮挡剔除（隐藏面消除恢复后被挡的远景环只剩顶点成本）、阴影级联里跳过远景环（远景环阴影 ≤ 0.7 ms，且低太阳时远山可能真的遮住村落）、预通道里的远景环（≤ 0.7 ms，水面 SSR 与 TAA 重投影需要）。为远处补丁另编一条精简管线（覆盖常量）实测无可测收益，已放弃。

**改后**：交替测量的最好帧 alley 22.9 → 17.2 ms、castle 29.7 → 19.4 ms、lakeside 35.2 → 24.8 ms（中位数 31.9 → 21.0、34.0 → 24.7、37.1 → 27.2）；TAAU 67 % 为 16.2 → 12.9、20.5 → 16.5、25.0 → 19.7 ms。目标“GPU 空闲下三个英雄镜头稳定低于 16.6 ms”在本机共用 GPU 时未达到；改后天空+地形边际约 3–6 ms（两轮合并的最好帧；这两轮利用率在 23–100 % 间波动，边际噪声约 ±2 ms），剩余主要是模型、预通道+GTAO、阴影（主要是模型投影）与水面，不在本票范围。画面（8 位平均绝对差，TAA 截图 / 无 TAA 截图）：alley 0.009 / 0.003、castle 0.27 / 0.25、lakeside 0.05 / 0.02，无像素差超过 16；变化集中在远山（条纹去除）与城堡崖面三平面权重细节。注意：同一二进制两次进程的 TAA 截图偶尔会整体相差约 1.4（时间历史的进程间不确定性，与本票无关），对比以无 TAA 截图为准。

### 8.3e 表面风化与投影贴花（P-2）

数据驱动的通用能力：世界文件 `weathering`、`decals`（字段见 12 §6.3）→ 客户端 `world_surface.rs` → `Renderer::set_surface(Surface)`。默认全关；`Surface::default()` 时材质着色器在 `surface_shade` 第一行返回，帧逐字节不变（GPU 测试覆盖）。代码：`crates/agf-render/src/surface.rs`、`surface.wgsl`、`surface_types.wgsl`、`decal_tiles.wgsl`；CPU 侧 `crates/agf-assets/src/surface.rs`（数据、图集、确定性摆放）。

**接入点**：模型（`model.wgsl`，不透明、非植被、金属度 ≤ 0.5）、原始盒体（`scene.wgsl`）、地形（`outdoor.wgsl` 的 `terrain_layered` 与 `terrain_procedural`，网格地形与分块近场共用）都在光照前调用同一个 `surface_shade(state, world, n_geom, frag, dpx, dpy, receiver, base_y, ao, road_weight)`（地形传入道路层权重 `w1`/`bw.y`，模型传 `1.0`），修改反照率 / 粗糙度 / 法线。草、水、叶卡、半透明部件不接收。资源在光照绑定组 11–16（表面 uniform、贴花盒体 storage、瓦片列表 storage、图集两张 2D 数组纹理、采样器），因此所有材质路径共用，无新增绑定组。

**投影贴花**（ADR-018 前向 + 薄预通道）：
- 盒体：中心、三根正交轴（X = 图像 u，Y = 图像上，Z = 投影轴、指向接收面外）、半尺寸；图集层、色调、不透明度、混合（`alpha` 插值 / `multiply` 乘）、法线夹角淡出、视距淡出、粗糙度权重、法线权重、湿度、边缘淡出（`edge_fade > 0.002` 时用世界空间多频噪声在盒边内侵蚀，地面贴花双向侵蚀、墙面贴花上缘不规则蠕变，避免矩形/平直带轮廓；`edge_fade = 0` 保留精确盒体供覆盖率测试）、接收者位（地形 1 / 模型 2）、`road_only` 位（`road_edge` 锚点自动启用，在地形上按 `road_weight` 淡出，不越界到草地）。`multiply` 混合对单片与累计暗化设下限（0.36），防止暮光石基座压成纯黑带。GPU 记录 128 B（`DecalGpu`）。
- 图集：2D 纹理数组（每个条目一层，避免 mip 串色），`albedo` = sRGB 色 + 线性 alpha，`aux` = 法线 XY + 粗糙度 + 粗糙度权重，CPU 生成完整 mip 链，采样为夹边三线性 + 16× 各向异性，按世界坐标对盒体轴的投影显式求梯度（`textureSampleGrad`）；粗糙度与法线权重均为 0 时跳过 `decal_aux` 采样。
- 每帧：CPU 按视锥、视距淡出终点与最小屏幕尺寸（投影直径 < 8 px 剔除）裁剪（保持数据顺序，最多 `MAX_VISIBLE_DECALS` = 4096）；预通道之后一个计算通道把可见盒体按 16×16 像素瓦片分箱：瓦片内预通道深度的最小/最大值确定一个视锥切片，切片 8 个角变换到盒体局部坐标后取包围盒与单位盒相交（保守）；按可见列表位图（原子或，顺序无关）取前 15 个（`MAX_DECALS_PER_TILE = 15`，`DECAL_TILE_STRIDE = 16`）写入瓦片列表——结果确定、与线程调度无关。主通道片元读自己瓦片的列表，跳过贡献 < 0.015 或累计不透明度 ≥ 0.92 后的贴花。`Renderer::read_decal_overlap()` 提供每瓦片与逐像素精确重叠诊断（写入 `gate.json`）。
- **成本上限的选择**：瓦片列表（不是簇、不是逐绘制列表）。理由：贴花几乎都贴在不透明表面上，预通道深度已经给出每个瓦片真实可见的深度范围，二维瓦片 + 深度范围就能把每像素候选压到个位数，不需要三维簇的深度切分；逐绘制列表对地形这种一次绘制覆盖整屏的接收者无效。每像素最坏 15 次盒体测试（瓦片上限），瓦片构建为 O(瓦片数 × 可见贴花数 / 256)。深度跨度很大的瓦片（前景墙 + 远山）切片很长，可能把上限占满，按数据顺序截断（规则在前、显式在后），见下方缺口。
- 需要预通道：有贴花时即使 GTAO/接触阴影关闭也画预通道（与水面屏幕效果同一路径）。

**风化**（材质参数，按接收者位生效）：
- 污垢：`strength` × max(高度项, 曲率凹陷项, 遮蔽项) × 噪声；高度项按片元相对物体底部（模型实例包围盒底，`m[3].y`）的高度在 `height_m` 内衰减；凹陷项来自预通道法线曲率（GTAO 通道在半分辨率下沿 ±x/±y 取约 0.12 m 外的邻点，`-(Δn·Δp)/|Δp|` 的均值，写入 AO 纹理 alpha 并随双边模糊、深度感知上采样，`RealismGpu.flags.w`）；遮蔽项为 `1 - 材质 AO × 屏幕 AO`。效果为去饱和后乘颜色。
- 苔藓：几何法线 Y 高于 `cos(max_slope_deg)` 的朝上面，世界坐标三八度值噪声按 `coverage` 阈值（凹陷处更易），反照率换为苔藓色、粗糙度提高、法线向几何法线收。
- 湿度：`amount` 全局（反照率 ×(1 − 0.36·湿度)、粗糙度 ×(1 − 0.55·湿度)）；积水：几何法线 Y 高于 `cos(puddle_max_slope_deg)` 的平地上，地形接收者按 `road_weight` 限定在道路/裸地（草地不再出镜面积水），世界 XZ 噪声高于 `1 − puddle_coverage` 处反照率 ×0.45、粗糙度 0.05、法线取几何法线，边缘一圈湿润。贴花也可写湿度（泥、潮痕）。
- 所有噪声按像素足迹淡到均值（同 §8.3d 的滤波原则）。

**灰泥变化**（CPU，建筑风格数据）：`buildings[].style.plaster_tint_jitter`（每栋一个亮度/冷暖色调）与 `plaster_wall_variation`（每个灰泥部件取四个变体之一），由风格 `seed` 决定，只改材质基色因子；扫描材质绑定（`scanned_materials::bind_part`）从此保留配方基色因子（预设恒为 1，无变化）。

**视差遮蔽映射（D-1，默认关闭）**：`Weathering.parallax`（`scale_m` 默认 `0.0` 即关闭、`fade_m`、`steps` 2..=16），世界文件 `weathering.parallax`。`fetch_pbr_assets.py --update-height` 支持为声明 `"height": true` 的 Poly Haven 套件按需抓取并 SHA-256 锁定 `Displacement` 高度图（首套 `cobble` / `cobblestone_floor_04`，目录与哈希锁在 `sources.json` / `manifest.json`，载荷不打入引擎仓库）；`pbr_library` 在本地存在高度图时校验哈希并打包进 `PbrSet.arm` 的 Alpha 通道（未拉取或无高度图时为 `255`，零新增贴图绑定与显存开销）。`outdoor.wgsl` 的 `sample_ground` 在道路/鹅卵石层（`layer == 1`）开启时做有界线性步进（2..16 步）+ 1 步割线细化，并随视距（`fade_m`）与掠射角平滑淡出；`--surface-skip 2`（去风化）或 `scale_m == 0` 时完全跳过，帧逐字节不变。近距掠射角（1.35 m 高、~22° 俯角，`pom-grazing-ab.jpg`）可见鹅卵石缝隙深度位移；在英雄镜头常规距离（`hero_alley` 1.6 m / 62° FOV）下差异较细微，保留为默认关闭的通用能力。

**消融**：`Renderer::surface_profile_skip`（1 贴花、2 风化含 POM）；`agf scene-gate --surface-ablation` 交替测 full / 去贴花 / 去风化 / 都去，`--surface-skip MASK` 出 A/B 截图。

**实测（D-1 PR #4 修订，rivervale，2560×1440、4×MSAA、TAA 关、release、M1 Max；6 轮 × 60 帧交错消融，`docs/research/renders/d1-surface-dirt/`）**：
- 重叠诊断（`read_decal_overlap`）：`hero_alley` 可见贴花 41 个，瓦片最大 11 / 均值 0.55，逐像素最大 6 / 非天空均值 0.391 / 被覆盖像素均值 1.472（覆盖 26.54%）；`hero_castle` 可见 0 个；`hero_lakeside` 可见 107 个，瓦片最大 15 / 均值 0.71，逐像素最大 6 / 非天空均值 0.103 / 覆盖均值 1.867。
- 耗时（测试前后主机 `ioreg` GPU 利用率 40% → 87%，仍存在外部竞争波动，待 GPU 空闲复测确认 ≤ 1.5 ms 目标）：`hero_alley` 全帧最好 36.51 / 中位 42.03 ms，贴花边际 +2.52 / −0.69 ms，风化含 POM +1.63 / −1.35 ms，合计 +5.99 / +3.02 ms；`hero_castle` 全帧 33.33 / 38.94 ms；`hero_lakeside` 全帧 38.32 / 50.80 ms。

**已知缺口**：瓦片上限在深度跨度大的瓦片可能截断；贴花只作用于不透明主通道（水面反射/折射取的场景副本已含贴花；草和半透明部件不接收）；重叠贴花按数据顺序叠加，没有优先级字段；高度污垢以实例包围盒底为基准，整片合并的网格（底部很低）高度项失效（城堡崖等大网格需要地面高度图）；墙锚点矩形是平面图带的外包络，墙贴花盒体仍需 `2.8 m` 盒深与 `offset_m: -0.7`，屋檐贴花仍按 `mount_height_m` 分规则配置（`eave-drips` 4.4 m + `cottage-eave-drips` 3.0 m，待 P-7 导出真实墙/檐线后删除）；目前仅地面鹅卵石层接入 POM，建筑墙体/石基座高度图视差留待 P-7 模块化套件统一接入。

**融合生长（P-9，ADR-030）**：`weathering.growth` 只作用于模型（`receivers` 含 models 的物体）：`north`（0–1）让北向（−Z）陡面像朝上面一样长苔藓（用 `moss` 的颜色、覆盖率与噪声）；`streaks` / `streak_scale_m` 在陡面上叠加竖向拉长的雨痕（反照率乘到 0.66、粗糙度略增，遮蔽越深越重）；`variation` / `variation_scale_m` 是大尺度反照率起伏（一面墙不再是一个颜色）。这些项与 D-1 的离基底高度污渍一起，把生成模块与套件件“种”进场地；逐聚落的石色由 `compounds[].stone_grade` 统一。合并时的位与绑定：凹度只在 `REALISM_CURVATURE_ON` 时由 GTAO 通道写入 AO 纹理的 alpha（`flags.w` 退役）；表面项要求 `REALISM_SURFACE_ON`；贴花与屏幕空间凹度只在 `REALISM_PASS_MAIN` 读取；表面绑定为 12–17（11 是 GI 半分辨率解算）。贴花图集属于包（ADR-024），未安装时 `gate.json` 的 `world.surface.decals_status` 为 `not_run`。

### 8.3g 生长规则树与 impostor（P-8）

资产约束（所有者决定）：不用外部生成服务、不用付费资产、不下载成树（CC0 扫描成树每棵 0.5–1 GB）；只用 `assets/pbr` 里已有的 CC0 扫描图（树皮 `bark`、`leaves_summer`、`leaves_autumn`、`needles`）。树全部由通用生成器产生，树种是数据。

**骨架**（`agf-assets/src/tree_growth.rs`）：两种生长模式共用其后的一切。`colonize` 为空间殖民（Runions 2007）：吸引点按数据给的树冠包络（`crown_shape` 预设 ellipsoid/dome/cone/column，或显式 `crown_profile` 折线，加按种子的 `crown_irregularity` 分瓣）填充；节点朝影响半径内的吸引点生长，方向与上一段方向（`apical_dominance`，也按概率抑制侧芽）、向地性 `gravitropism`（+ 向上、− 下垂）、向光性 `phototropism`（朝局部 +X，树冠也向该侧偏移；摆放时把 +X 转向开阔侧——远离邻树与房屋）混合；杀距内的吸引点被消耗。增量最近点（只测新节点）+ 网格哈希，单棵 30–180 ms。`whorled` 为针叶树的单主干 L 系统：主干、按包络长度的轮生侧枝（中段下垂、梢头上翘）、成对二级侧枝。柳树用 `pendulous` 在梢头加下垂枝。两遍链平滑（分叉、根、梢不动）。完全由 `(参数, 种子)` 决定。

**管道模型**：`r_parent^n = Σ r_child^n`，梢头半径 `tip_radius_m`。给了 `trunk_radius_m` 时求解指数 `n = ln(梢数)/ln(r_trunk/r_tip)`（夹到 1.6–3，残差用整体缩放，关系仍精确），这样细枝保持真实粗细（先前整体缩放会把梢头放粗 3 倍，柳枝成黑线）。

**树皮**：枝链沿“延续子枝”（梢数最多者）扫成管；周向重复数 `round(周长/贴图尺寸)` 每链固定（无接缝），v 按局部周长推进，使纹素密度各向同性、随枝变细保持恒定；子枝从父节点轴线起管并在首环加粗 1.25 倍融入父枝（分叉过渡）；主干首段细分 4 环、下沉 0.3 m，按 `root_flare` × 指数衰减 × `roots` 个板根瓣放大（根部外扩）。管边数按周长/目标边长（LOD0 5 cm，上限 12）。

**叶**：簇卡放在末梢（`clusters_per_tip`）及半径低于 `twig_radius_m` 的细枝（概率 `twig_fill`），上方向 = 枝向（`hang` 混向下垂）+ 噪声，卡面垂直于上方向并朝树冠外侧，按 `orient_noise` 滚转；针叶树用 `sprig` 布局沿细枝铺针叶枝卡（LOD0 交叉成对）。卡片纹理由扫描叶图集合成（`leaf_card_maps`，带图集法线）或直接用针叶图集子矩形，alpha-to-coverage 与覆盖率保持 mip 沿用 §8.3a。颜色：`palette` 每项一个叶子 part（同一张图集、不同基色，例如秋叶的深红/焦橙/琥珀来自同一张枫叶图），按枝（`limb`）连片取色（`palette_coherence`），再加每簇 6 位色码（亮度与冷暖，`hue_jitter`）与每实例色调。法线向树冠椭球法线弯曲（`normal_bend`），冠内遮蔽写入 `uv1.x`；逆光透射沿用已有的 `foliage_transmission`。

**顶点约定**：`uv1.y` 为整数打包 `trunk<<18 | branch<<12 | leaf<<6 | hue`（各 6 位）。`trunk`/`branch`/`leaf` 是留给后续风动批次的层级权重（主干按高度²、枝按离所属主枝起点的距离、叶卡梢端 1/叶柄 0.3），本票不做动画。`model.wgsl` 只在植被材质且 `uv1.y ≥ 64`（叶卡必有叶位）时读低 6 位色码，扫描植物的第二套 UV 不受影响。

**LOD 链**：0 全量；1 保留 1/`lod1_ratio`（默认 6，柳树 3）的卡、边长 ×√ratio（叶面积守恒，上限 3.2 倍），细于 2.2 cm 的枝不扫管、隔点取样；2 树冠网格代理：叶卡按 k-means（最远点初始化）聚成 4–8 瓣，每瓣两层低面数椭球壳，每个面独立平面映射一张叶卡（随机滚转与偏移，镂空保持轮廓碎边），只留主干与主枝；3 impostor。距离由 `trees.lod.distances_m`（村落 20/45/70 m）给出，`cull_m` 外剔除。

**Impostor**（`agf-assets/src/impostor.rs`、`agf-render/src/impostor.wgsl`）：上半球八面体网格 `frames × frames`（默认 8×8、每帧 128 px；村落用 160 px），每帧是包围球的正交视图。烘焙在 CPU 上对 LOD0 做确定性光栅（2×2 超采样，与 GPU 相同的 alpha 测试，色码与冠内遮蔽烘入），输出反照率（alpha = 覆盖率）与物体空间法线 + 视深（alpha）两张图；再用全部帧的深度图估计每个纹素的天空可见度（投到每个视向判断是否被挡，强度 0.75）乘进反照率——网格 LOD 在冠内会被阴影图自遮挡，impostor 只作为公告牌投射/接收，没有这一项时明显偏亮。烘焙不依赖 GPU，缓存键 = 网格内容 + 纹理 + 设置的 SHA-256，写到 `target/world-cache/impostors/<key>.imp`（原子写，与地形缓存同法）；首次构建 rivervale 约 10 s 烘焙，之后命中缓存。绘制：`Material.impostor = frames`（MaterialGpu `flags.w` 第 9 位 + 16–23 位帧数），一个四边形，四个顶点都在包围球心，顶点着色器按眼睛（阴影级联里按太阳方向，`camera_world.w = 0`）把四边形转向观察者，在网格上取包围视向的三帧（重心权重），并把角点重投影到各帧平面（不摆动）；片元按 alpha 加权混合，用烘焙深度把着色点从公告牌平面移到树冠表面（阴影/雾/光照取该点），走 `shade_pbr` + 透射。独立管线（主通道、预通道、阴影），不改 `model.wgsl` 的主体。进入 impostor 前 `fade_m` 内交叉淡入：散布层在过渡带同时发出代理与 impostor，二者 tint.a 互补，`model.wgsl` 植被与 `impostor.wgsl` 用同一屏幕哈希做互补抖动（树皮不参与，带末直接切换）。

**数据**：世界文件 `trees`（`species` → `{"preset": oak|birch|pine|willow|autumn_broadleaf, ...任意参数覆盖}`、`variants`、`lod.{distances_m, cull_m, impostor.{frames, frame_px, fade_m}}`）；`patches[].trees` 把补丁的树位（`summer`/`autumn`/`birch`/`conifer`）映射到树种；散布 `generator: "tree"` 的 `params.species` 取树种或预设（`lod_distances_m` 给 4 个值时覆盖世界 LOD，其他个数时最后一项作剔除距离）。全部字段与说明在 `schemas/agf-world-v0.1.schema.json` 的 `$defs/TreeSpecies`。rivervale 打开四个树位（东岸秋树中混入暗色松，对照参考图城堡湖岸）；雪山寺院的松树改为生长树 + impostor。补丁没有 `trees` 时仍是旧骨架树。

**工具与测试**：`agf tree-sheet --out PATH [--species a,b] [--world FILE]` 出每个预设一行的转台联系表（LOD0 四个角度 + 同一机位的 LOD0/1/2/impostor）；`agf scene-gate --tree-ablation` 加“去掉全部树”的消融与按 LOD 的实例/卡数。CPU 单测：骨架按种子确定、管道模型逐节点成立、各 LOD 卡数与面数递减、`uv1.y` 打包往返、根部外扩、预设覆盖合并、八面体编解码、烘焙确定性与缓存命中、不同网格不同键。GPU 测试 `tests/impostor_gpu.rs`：橡树与松树 5 个视角（含物体旋转与 0.9 rad 俯视），4×4 块覆盖掩膜 IoU 每视角 ≥ 0.75、均值 ≥ 0.82（实测 0.81–0.94）。

**成本表**（rivervale，2560×1440 原生、4×MSAA、TAA 100 %、release；`agf scene-gate --tree-ablation`，每次 5 轮 × 60 帧；改前二进制 = bfe6fc2 只加消融补丁；原始数据与全部 24 次运行在 `docs/research/renders/p8-trees/p8-cost.json`）。**GPU 在 24 次运行中 21 次运行前利用率 97–100 %（PID 714 等未停），同一二进制的最好帧在 16.6–117 ms 之间跳动，部分边际为负，数字只作上界，不足以证明“英雄镜头不变慢”。**

| 镜头 | 全帧最好 改前 / 改后 | 全帧中位 改前 / 改后 | 树边际（中位）改前 / 改后 | 较安静的一对（r8–r9，改后为同配置的第 3 版）树边际 改前 / 改后 | 改后实例（LOD0 / LOD1 / 代理 / impostor） | 改后卡数（LOD0 / LOD1） |
| --- | --- | --- | --- | --- | --- | --- |
| hero_alley | 16.6 / 19.9 | 43.1 / 35.3 | 3.2 / 0.3 | 2.8（r9 为 −18，噪声）/ 7.7–8.0 | 10 / 83 / 157 / 185 | 36 694 / 50 776 |
| hero_castle | 16.7 / 32.4 | 44.8 / 46.4 | 0.6 / 3.0 | −0.4–0.6 / 3.2–3.3 | 0 / 63 / 118 / 236 | 0 / 37 320 |
| hero_lakeside | 23.1 / 40.4 | 51.4 / 52.2 | 4.1 / 5.0 | 3.0–3.3 / 5.7–7.0 | 0 / 67 / 133 / 223 | 0 / 38 951 |

实例数是该机位按距离发出的树（视锥剔除在渲染器里另做；交叉淡入带内同一棵树计两次）；改前是 380 棵旧骨架树（LOD0 820 张卡 < 24 m，其余 150 张）。结论：最安静的成对测量里，新树的边际比旧树多约 3–5 ms（城堡约 +3、湖边约 +3、巷子约 +5），**本票没有达到“不变慢”**。调整过程（均交替测量）：第 1 版 LOD1 保留 1/4 卡、距离 20/50/90 m，树边际中位 6.2–9.9 ms；第 2 版 1/10、16/40/70 m，6.2–8.1 ms，但 20–40 m 的英雄树卡片过粗；第 3 版 1/6、20/45/70 m（现行）3.2–8.0 ms；第 4 版再把 impostor 阴影改为单帧单次取样、代理内层壳只留上半，最后三轮被 100 % 占用淹没，没有可分辨的变化。剩余成本主要在中景代理（镂空双层壳的过度绘制）、impostor 片元（3 帧 × 反照率 + 法线 6 次取样与完整 PBR）以及四个阴影级联里的全部树 LOD；见 world-requirements “P-8 交接”的下一步。

**D-5 预设调参（2026-11-25）**：在不改任何树核心源码的前提下，通过世界文件数据精调了 `rivervale.world.json` 的 5 个树种（`summer-oak`、`autumn-maple`、`birch`、`shore-pine` 及新增并沿河岸散布的 `lakeside-willow`，用自定义 `crown_profile`、更高的 `crown_irregularity`、季节连片调色板与更实的松树 LOD1）和 `snow-monastery.world.json` 的 2 个高山针叶树种（`alpine-pine` 与高海拔风塑矮松 `timberline-pine`）。证据见 `docs/research/renders/d5-tree-presets/`（`tree-sheet-after.jpg`、并排图、`critique.md`）。帧时与消融：not_run（`gate.json` 的 `timings` 为空，留给帧时工单）。卡片数上升（shore-pine LOD0 +49 %、LOD1 +118 %，`lod1_ratio` 6→4；新增 lakeside-willow；寺院 `alpine-pine` `lod1_ratio` 6→4.5），是否恢复 P-8 的 1/6 比例待空闲窗口实测后决定。
### 8.3h 间接光：相机居中的辐照度探针级联（P-3 / P-3b，见 ADR-021）

漫反射间接光，不用硬件光追。代码在 `gi.rs`（设置、级联与环形寻址、体素盒、调度、CPU 参考实现）、`gi_voxel.wgsl`（体素化写入）、`gi_resolve.wgsl`（体素归并）、`gi_bake.wgsl`（探针追踪）、`gi_combine.wgsl`（写 3D 纹理与填补无效探针）、`gi_sample.wgsl`（查表），接线在 `lib.rs::encode_gi`（在 `encode_realism` 里、天空 IBL 烘焙之后调用）、`realism.rs/.wgsl`（GTAO 通道第二个输出）、`lighting.rs/.wgsl`（11 号绑定与 `realism_begin` 上采样）。默认关闭；关闭、开后再关、消融位 256 时画面逐字节不变（GPU 测试覆盖）。

1. **级联**：最多 3 级、以相机为中心，探针在世界格点 `格号 × 间距` 上（默认 1 m / 4 m / 16 m，32×32×32、32×32×32、32×16×32，共 81 920 个）。探针按环形寻址存放（纹素 = 格号 mod 尺寸）：相机跨过一个格子时只有新露出的一片要追踪，其余保留。
2. **体素场景**：每级一个体素盒，覆盖探针盒外加 4 格边距，原点按 4 格对齐（相机每移动 4 格才重新体素化）。体素边长 = 间距 / `voxels_per_probe`（默认 3），每级不超过 4 194 304 个体素（超出则放大体素）。内容：不透明模型与原始盒体沿三轴光栅化，记录反照率、法线、植被标记和**自发光**（材质 emissive × 自发光贴图，亮窗与发光道具由此进入）；impostor 卡片跳过（只在最粗一级附近出现，遮挡略去）；地形从上方走自身着色路径写入高度 + 反照率图。累加器为整数，结果确定。
3. **追踪**：每帧一个探针列表（新露出的格子优先，然后按级联轮流扫描，每帧 `probes_per_frame` 个），每个探针发出固定的球面斐波那契射线（默认 128 条），从所在级联的体素网格出发，出盒后进入下一更粗的级联。存两项 L1：
   - (a) **天空可见度**（未命中 = 1）。不存天空颜色，查表时由当前天空 SH9 重新照亮，所以天气、天空颜色变化不需要重烘。
   - (b+c) **非天空辐射**（辐照度 / π）：命中点的反照率 ×（阳光 × 可见性［阴影级联覆盖处用级联，否则在体素里朝太阳步进］+ 场景点光源［窗口衰减与聚光锥同着色，体素阴影射线］+ 上一轮查表（天空项按可见度的开放方向取样）+ 常量环境光）+ 自发光。阳光转动超过 `sun_rebake_deg`（默认 2°）、灯光或几何变化时重新扫描；第一轮扫描不读上一轮（从下方收敛）。
4. **无效探针**：超过 25 % 背面命中或过半射线在两个体素内命中的探针判为在几何体内，**不移位**（移出薄墙的探针会落在某一侧，把那一侧的光带过墙），由合并通道用 3×3×3 内有效邻居填补，权重 `1/(亮度 + 0.1)²` 偏向较暗的一侧；离正面太近的有效探针向外推开（最多 0.45 间距，只影响射线起点）。没有有效邻居时按开阔天空填。
5. **存储与查表**：每级四张 RGBA16F 三维纹理（可见度 L1、r/g/b L1），重复寻址 + 硬件三线性。查表在 GTAO 通道里以半分辨率进行（预通道深度与法线；法线 0.3 + 视线 0.3 间距偏移；逐级淡出 2 格；所有级联之外为开阔天空），输出 (bounce.rgb, 天空系数)。开天空 IBL 时，天空系数 = SH9(弯曲法线) × 可见度 / SH9(法线)：弯曲法线 = 法线 + 可见度 L1 的方向项，因为可见的那部分天空并不是平均的天空。材质着色在 `realism_begin` 里用 AO 通道的深度权重做 4 点上采样，环境光 = 天空 SH9(逐像素法线) × 天空系数 + bounce，GTAO 照乘；天空镜面按 `specular_occlusion` 乘可见度。
6. **数据**：世界文件 `gi`：`enabled`、`cascades[]`（`spacing_m`、`dims`）、`rays_per_probe`、`bounces`、`probes_per_frame`（默认 32）、`voxels_per_probe`、`max_ray_m`（64）、`normal_bias`、`view_bias`、`intensity`、`foliage_density_per_m`（0.25，植被体素按此统计放行，只部分遮挡）、`sun_rebake_deg`、`specular_occlusion`、`emissive`、`point_lights`。rivervale 与雪山寺院都带 `"gi": {"enabled": false}`：在合并后的英雄镜头里，开启后画面没有变好（见下）。
7. **诊断**：`Renderer::gi_stats()`、`gi_probe_states()`；scene-gate 的 `gate.json.gi`、每镜头 `gi_bake`（收敛帧数、墙钟）、`--gi-dump`（探针有效/无效/移位计数）、`--skip 256`、消融 `gi_probes` 与 `gi_bake_amortized_ms`。`Renderer::gi_converge` 先整体重置再以每帧 4096 个探针收敛，截图确定。

**GPU 测试**（`tests/gi_gpu.rs`，两级 0.5 m / 2 m）：红墙旁白地面 R/G 增益 +0.065（远处 +0.019）；墙心正好落在探针平面上的 0.1 m 薄墙，封闭房间近墙比远处多出的亮度为亮室的 0.27 %（阈值 2 %）；开阔实心地面探针结果与天空 SH9 一致（0.1422 / 0.1422）；关闭、再关、消融位逐字节不变，两个独立渲染器烘焙结果逐字节相同。

**画面**（`docs/research/renders/p3b-gi/`）：城堡镜头的树冠内部与崖面有了体积；小巷与湖边整体变暗，屋檐下、树下与近景推车接近全黑，看不到暖色反弹（合并时 P-7b 的亮窗数据尚未进分支，场景里只有少量灯笼点光源）。所以默认关闭。

**成本**（`docs/research/renders/p3b-gi/p3b-cost.json`；协调方安排的时段，我方其他 GPU 任务已暂停，但 CPU 负载平均 200–537，另有 codexmat / asset-library 的 agf 进程与 ag-d2 测试在跑，ioreg 利用率中位 100 %（含本次运行），全部是上限）：同一二进制交替的 GI 开/关全帧（消融位 256）——alley 最好 51.1 ms、castle 48.8、lakeside 56.8；查表边际最好 / 中位 alley +4.6 / −1.5、castle −3.7 / −6.8、lakeside 0.0 / +3.3 ms，在噪声之内，≤ 0.5 ms 的目标在这种机器状态下既没证实也没否定。摊销重扫在每帧 256 个探针时为 +6.2–8.3 ms（中位），远超 1 ms 目标；按每个探针约 25–30 µs 推算，1 ms 对应约 32 个探针每帧，现为默认值（3 次扫描全量重烘约 7700 帧；scene-gate 收敛用每帧 4096 个）。收敛烘焙（32.8 万次探针追踪）：进程首个镜头 23–33 s（含管线预热），之后 4.5–5 s。显存 107.9 MiB。

**已知限制**：薄墙防漏光依赖“偏暗邻居填补”，会让墙在亮侧 1 个探针间距内略暗；没有每探针可见度项（漏光测试通过，未加）；impostor 树不进体素；点光源最多 16 个（与着色同一列表）；天空颜色变化时 (b+c) 中被天空照亮的反弹不更新。

### 8.3w 模型风化族（WEATHER）

`weather_families` 指向世界目录内的 JSON。库模型按精确 ID、最长模型前缀匹配风化族；族可按 glTF 材质名覆盖某个槽（例如用独立的 slate 族代替石墙族）。不透明槽可选择覆盖基础色而保留法线、粗糙度等贴图，受保护、混合透明、镂空、植被和 impostor 槽不接受该基础色覆盖。白模不加载风化族。没有启用族时走现有表面着色路径。

模型片元着色器在 PBR 照明前计算世界空间宏观色差、逐石块明度、地衣、凹处积垢、磨损、墙脚潮湿、苔藓及浅洗带和雨痕。烘焙遮罩提供位置，材质 AO/反照率提供纹素尺度的信息；没有遮罩时按材质 AO 和模型高度回退，无凸棱磨损。启用的族替代该模型的旧表面风化分支，保留投影贴花；独立的地形风化不变。GI 体素与 impostor 仍使用未风化的表面。

`MaterialGpu` 仍为 112 B；`flags.w` 的 bit 25/26 分别启用风化族和烘焙遮罩。仅风化主通道使用 `WeatherGpu` 144 B uniform（group 3 binding 0），不新增采样纹理。有遮罩的风化分支在同组 binding 1 绑定独立、只读的 RGBA8 流（4 B/顶点），按 mesh part 的 `vertex_index` 读取并归一化，不新增顶点属性；无流分支提供零 RGBA，不声明该绑定、不分配占位缓冲，保留材质 AO 等非烘焙回退。两种风化管线首次使用时创建。关闭时使用原 Models 源和布局；阴影、深度、体素及运动向量不读遮罩，所有路径保留原蒙皮权重。

### 8.3i `RealismGpu` 位域（realism flags 分配规则）

`RealismGpu`（`realism.rs` / `realism_types.wgsl`，光照组 9 号、写实核心组 1 号绑定）在末尾追加 `bits: vec4u`（偏移 144，结构体 144 → 160 字节）。`bits.x` 是具名位，`bits.yzw` 整体保留为 0。

| 位 | 常量（Rust 与 WGSL 同名） | 含义 | 设置方 |
| --- | --- | --- | --- |
| 0 | `REALISM_GI_ON` | 本帧解析了探针级联 GI（P-3b；原 `flags.w`） | `RealismPass::write_uniform` |
| 1 | `REALISM_SURFACE_ON` | 表面贴花 / 风化开启 | D-1 / P-9（未落地） |
| 2 | `REALISM_CURVATURE_ON` | 材质着色可用曲率 / 凹度项 | D-1 / P-9（未落地） |
| 3 | — | 保留 | — |
| 4–5 | `REALISM_PASS_MASK`（`REALISM_PASS_SHIFT` = 4） | 通道类型，单个取值：`REALISM_PASS_MAIN` = 0、`REALISM_PASS_PLANAR` = 16（平面反射，D-2）、`REALISM_PASS_GI_BAKE` = 32、`REALISM_PASS_CAPTURE` = 48（离线环境 / 探针立方体捕获） | 主通道写 MAIN；GI 烘焙见下 |
| 6–31 | `REALISM_RESERVED_MASK`（含第 3 位） | 保留 | — |

- `flags.xyz` 保持原义（屏幕 AO、接触阴影、天空 IBL）；`flags.w` 退役，恒为 0，不再赋予任何含义。
- WGSL 用 `realism_bit(REALISM_GI_ON)`、`realism_pass() == REALISM_PASS_GI_BAKE` 读取。通道类型是一个两位字段，判断时与 `REALISM_PASS_*` 比较，不要当独立位测试。
- GI 烘焙：`Lights.realism_bake_uniform` 与主 uniform 同帧、同内容写入，只把通道类型改为 `REALISM_PASS_GI_BAKE`；地形体素光栅（`gi_raster_group`）和探针追踪（`trace_group`）在 9 号绑定读它。之后的贴花与屏幕空间查表在该通道应跳过。模型 / 盒体素化管线不绑定光照组，不受影响。
- 玩家窗口与离屏截图走同一绘制路径，都写 `REALISM_PASS_MAIN`；`REALISM_PASS_CAPTURE` 只给天空 / 探针一类离线立方体捕获，不用来区分截图。
- 选择追加 `vec4u` 而不是把空闲浮点分量（如 `sun.w`、`ao.w`）bitcast 成 u32：追加不移动任何已有偏移；浮点分量里藏整数既难读又会被下一个需要标量的功能误用；一个 `vec4u` 给出 32 位具名位外加 3 个整字保留，只多 16 字节。
- 单元测试 `realism::tests::realism_bits_match_wgsl` 用 naga 解析 `realism_types.wgsl`，要求两边的 `REALISM_*` 常量集合与取值完全一致；`realism_gpu_layout_matches_wgsl` 核对结构体大小与 `flags`/`bits` 偏移；`realism_bits_are_disjoint` 要求所有位非已分配即保留且互不重叠。

**规则：新的 realism 开关 = 新的具名位（Rust 与 WGSL 各加一个同名常量，更新上表与测试列表），永远不复用或改写已有 lane（`flags.*`、其他 vec4 的空闲分量）。** 新的通道类型只能占用 `REALISM_PASS_MASK` 内尚未定义的值；字段用满时另开保留位并更新本节。

### 8.3k 镜头构图检查与相机搜索（P-9，见 ADR-029）

构图是相机数据的一部分，是 Tier A 质量的可检查项。世界相机（或 `--cameras` 表）可带 `composition`：

| 字段 | 含义 |
| --- | --- |
| `subject` / `anchor` | 物体 id（也匹配 `id#k`、`id/part`、`id:part`）；锚点是允许出上边的物体（如风车） |
| `foreground_max_m` / `background_min_m` | 分层距离：近于前者为前景，远于后者或天空为背景，中间为中景 |
| `foreground_share` / `midground_share` / `background_share` / `subject_share` | 屏占比区间 |
| `subject_sky_edge` | 主体上轮廓有多少比例紧邻天空 |
| `horizon` | 视平线位置（从上往下的比例，由相机算出） |
| `frame_edges` | 至少 `min_edges` 条边（默认左、右、下）在宽 `strip` 的条带里被近景遮挡物（植被、岩石、道具、锚点；不算地面和水面）覆盖 `min_cover` 以上 |
| `top_edge_anchor_only` | 只有锚点可以碰上边，主体不能被上边切掉 |
| `bare_wall_base_max_px` | 墙脚直接落在地面上、前面没有遮挡的最长连续线（按 1280 宽折算） |
| `value_separation_min` | 前/中、中/背景平均亮度差 `|a−b|/max` 的下限 |

`agf_assets::composition::evaluate` 对“逐像素类别 + 深度（+ 亮度）”帧计算全部数值，每项给出通过与否和越界的归一化罚分。两种测量路径：

- **GPU（`agf scene-gate`，默认开启，`--composition off` 关闭）**：用该帧的预通道深度（`Renderer::read_prepass_depth`，线性化为视深），再用只含某一类的场景各重画一次预通道（裸地形、主体、锚点、植被）；某像素的类别就是能在裸地形之前复现该帧深度的那一类。水不进预通道，所以地面低于水位的像素按水面平面深度记为水。亮度取最终输出图。分析分辨率为渲染尺寸的 1/4。镜头报告的 `composition` 写明路径 `gpu_prepass_depth+class_redraws`，并输出类别图 `<camera>-composition.png`。
- **CPU 代理（`agf shot lint|search`）**：把场景中每个形状的三角形（按渲染器同样的“网格归一化到 min/max 盒”变换）光栅到小尺寸类别 + 深度缓冲（植被卡按贴图 alpha 测试，impostor 取卡片中部的树冠形），再对地形（补丁精确高度 0.5 m 网格、近场、远环）与水面做步进。代理不含草、风动与着色，只作排名；终判用 scene-gate。没有亮度，`value_separation` 在代理里记为未评估。

**相机搜索**：`agf shot search --world W --camera NAME [--samples N] [--distance a,b] [--height a,b] [--fov a,b] [--yaw-span deg] [--top N] [--out dir]` 以主体包围盒为中心，在当前机位方位的 ±`yaw-span` 内采样（地面以上 `height`，落在水里时向主体方向退回陆地），目标点在主体上抖动，按罚分排序，再在前四名周围细化；输出可直接粘贴的相机字段、各项检查与代理类别图。rivervale（192×108）每个候选约 0.2 s。

**镜头框景物（`cameras[].frame_dressing[]`）**：相对视锥摆放的资产，例如左上角的框景阔叶树、近景石头。字段 `model`（模块库）或 `tree`（`trees.species` 或预设，取生长树 LOD0），`frame_x`（底部所在的竖直画框线，0 为左边、1 为右边，可以在画外），`distance_m`（离眼睛的水平距离），`height_m` 或 `scale`，`yaw_deg`，`sink_m`，`aspect`（默认 16:9）。它们在视线走廊与 `clearings[]` 之后放置，所以不会被清掉；物体 id 就是 `id`，可以直接作为构图元素。

**地形坡道（`relief[].ramp`）**：`path_m` 是 `[x, z, y]` 折线，y 是剖面高度。`half_width_m` 以内地面取剖面，`shoulder_m` 内平滑过渡回原地面；`shoulder_left_m` / `shoulder_right_m` 可以单侧缩短，做出一侧陡降的鞍部。`mode` 取 `fill`（只填）、`cut`（只挖）或 `both`。坡道在所有抬升与崖体之后作用（`world::apply_relief`），所以能把草地接到崖上的台地。

**落地检查（所有世界）**：props、风车、框景物、群落里的库模块与整体模型，逐个比较底面与足迹下 5×5 网格的地面。`float_m` 是底面减最低地面，超过 `grounding.float_tol_m`（默认 0.25）就算悬空；`buried_m` 是最高地面减底面，超过 `bury_max_m`（默认 6）就算埋得过深。结果写在 `stats.grounding`，有失败时加一条诊断。props、风车与框景物都坐在足迹下的最低地面。

**季节**：`trees.season` 加上 `trees.season_variants[id][season]`。所有树种 id（森林群系、散布、补丁树位、框景物）都按世界季节解析，换季不必改树种表。

**鸟群**：世界数据 `wildlife.flocks[]`（数量、中心、半径、高度带、速度、翼展、种子）。`agf_core::flock` 是固定 1/30 s 步长的 boids（分离、对齐、聚合、游走目标、软边界），从种子确定，时间回退时从头重算，所以每次截图同一时刻的位置相同。三种翼位（上、平、下）各一份共享网格，渲染器按网格合并实例绘制；每只鸟在 `animate` 里只改变换和翼位网格。
### 8.3j 体积云、景深与展示场景（P-4，见 ADR-025）

**体积云层**（`crates/agf-render/src/clouds.rs`、`clouds.wgsl`、`cloud_noise.rs`）。数据在 `Renderer::set_clouds(CloudLayer)`，世界文件 `clouds` 段（schema `$defs/Clouds`）；缺省关闭，关闭时（含零覆盖率）不跑任何 pass、不分配纹理，光照 uniform 的云阴影字为 0，帧逐字节不变（`tests/clouds_gpu.rs`）。仅 Diorama 且有 `OutdoorScene` 时生效。

- **噪声**（CPU 生成、确定、可平铺，进程内按种子缓存）：128³ RGBA8 基形（R = Perlin-Worley：Perlin fBm 以反转 Worley 膨胀；G/B/A = 2×/4×/8× 频率的反转 Worley fBm），32³ RGBA8 细节侵蚀（三个频率的 Worley fBm），512² 天气图（R 覆盖场、G 云型，均做直方图均衡，使数据 `coverage = c` 恰好覆盖天气图面积的 c），64² void-and-cluster 蓝噪声。所有格点随纹理环绕，`sample(p) = sample(p + 1)`。
- **几何**：行星球壳（半径默认 6360 km，球心固定在 `(0, −R, 0)`），层高 `altitude_m = [底, 顶]`（世界 Y 即海拔）。相机在层下、层内、层上三种情况分别求射线段；段终点截到预通道深度（远景环也进预通道）与 `max_distance_m`。地平线处云海按地球曲率下沉。
- **密度**：天气图覆盖率按 `smoothstep(1−c−soft, 1−c+soft)` 得局部覆盖，云型（层云/层积云/积云三条高度剖面插值）由 `cloud_type ± type_variation·(G−0.5)` 决定；基形 `remap(R, GBA fBm − 1, 1)` × 高度剖面，再按局部覆盖 remap 削去；细节噪声按高度在“底部丝缕/顶部团块”间混合后侵蚀边缘（`detail_strength`）。整体随 `wind_m_s × time` 平移。
- **光照**：每个有密度的样本向太阳做 `light_steps` 步（二次间距、跨层厚 1.6 倍）的光学深度；多次散射近似（Wrenninge / Hillaire 2020）三个八度 `Σ aⁱ·exp(−τ·bⁱ)·phase(cosθ, g·cⁱ)`；相函数为双瓣 Henyey-Greenstein（`phase_g = [前向, 后向]`、`phase_back_weight`）；Beer-powder 只在背光方向混入（`powder`）；环境光取天空 SH9 朝上辐照（无 IBL 时用半球天空色），向下混到 `atmosphere.ground_color`；按 Hillaire 2015 的能量守恒步内积分。最后把云当作平均距离处的“表面”做一次 `apply_atmosphere`（高度雾 + 空气透视），只加在云遮挡部分，背后场景已有自己的空气透视。
- **性能路径**：步进分辨率 `march_scale`（默认 0.5 = 四分之一像素），每帧 Halton 亚像素抖动 + 蓝噪声（R2 序列平移）射线起点；自适应步数（短路径一半）、透射率 < 0.005 提前结束。时间累积在步进分辨率上：用云的透射加权平均距离重建世界点，按上一帧未抖动视图投影重投影历史，YCoCg + 透射率 3×3 方差盒（γ = 1.5）向中心裁剪，混合 `temporal_blend`（默认 0.1）；镜头切换（同 §8.3c 判据）、层数据变化、`reset_temporal_history()` 时重置。合成在渲染分辨率：每个步进纹素记录它用来截断射线的场景距离（棋盘格交替取 2×2 内最近/最远，保证轮廓两侧都有代表），全分辨率按双线性 × 对数距离相似度取 4 个纹素，以固定功能混合 `scene·T + L`（One / SrcAlpha）写回 HDR 目标，位于时间阶段之前。所以山峰插进云海、模型在云前都由深度正确遮挡，TAA 再稳定一次。
- **云阴影**：`shadows` 开启时每帧画 512² 阴影图（以相机为中心、按纹素对齐的 `extent_m` 方块，沿太阳方向穿过层的 12 步透射率，按 `strength` 混合）；光照组 binding 12（11 是 GI）+ `DynamicLightsGpu.cloud_shadow`，`shadow_at` 在级联阴影之外乘上它（层以上的点不受影响，层内线性过渡），模型、地形、草、水共用。
- **天空**：`replace_sky_clouds`（世界文件 `keep_sky_clouds: false` 默认）时解析天空的绘制积云覆盖率置 0，IBL 键随之变化。
- **消融**：`profile_skip`（u16）512 = 云（步进、累积、合成、阴影图），1024 = 景深（256 是 GI 探针）；scene-gate PARTS 含 `clouds`、`dof`。

**景深**（`dof.rs`、`dof.wgsl`）：`Renderer::set_depth_of_field(DepthOfField)`；薄透镜 CoC = `f²/(N(S1−f)) · (S2−S1)/S2`，按 `sensor_height_mm` 换算成输出像素（`max_coc_px` 截断）。在时间阶段之后、曝光/bloom/色调映射之前处理 HDR：半分辨率合成颜色 + 带符号 CoC（取 2×2 中最近的），半分辨率黄金角盘采样（`taps`，默认 48；样本自身 CoC 覆盖中心才计入，背景样本上限为中心 CoC，防止清晰前景渗到虚化背景里），全分辨率按每像素 |CoC| 在清晰与模糊间混合。需要后处理链开启；关闭时逐字节不变。已知限制：近景虚化不向外扩散到背景（不是散射式前景），翅膀尖等近处物体只在自身轮廓内变虚。

**材质表面扩展**（`agf_core::mesh::SurfaceParams`，`MaterialGpu` 由 64 增至 112 字节，`flags.w` 第 10/11/12 位）：薄表面透射（背面受光的包裹项 + 朝太阳看的前向瓣，按厚度衰减、透射色着色，遮罩图 R 通道）、细节法线（按基础 UV 平铺 `detail_tiling`，叠到扰动后的切线框）、Lagarde 镜面遮蔽（作用于环境镜面）、光泽涂层（低粗糙度电介质瓣，太阳 + 环境，Fresnel 取走底层能量；遮罩 G 通道 × `gloss_variation` 的 UV 值噪声 × 遮蔽凹处项）。全部默认关闭且有独立开关位，未开启的材质着色不变。世界文件通过 `actors[].materials`（`*` 或部件序号）设置。

**数据**：世界文件新增 `clouds`、`actors[]`（模型、变换、`size_m`、关键帧路径与 `orient_to_path`、动画片段、材质覆盖）、`camera_paths[]`（居中 Catmull-Rom 关键帧，镜头参数继承自 `camera`）；`sky.sun_elevation_deg / sun_azimuth_deg` 覆盖预设太阳方向；`atmosphere.ground_color` 覆盖下半球环境色；相机新增 `focal_length_mm`、`sensor_height_mm`（默认 24）、`aperture_f`（有则开景深）、`focus_distance_m`（默认眼到目标距离），`fov_deg` 与 `focal_length_mm` 二选一。远景环大于 40 km 时远裁剪面取其尺寸的 3/4（否则仍是 30 km）。

**工具**：`agf capture --world W --path NAME [--frames N] [--fps 30] [--size WxH] [--warmup N] [--mp4 on|off]` 按相机路径逐帧渲染编号 JPEG（首帧前预热，其后时间历史连续流动，不在路径中重置），本机 PATH 上有 `ffmpeg` 时编码 H.264 MP4（不安装任何东西），写 `capture.json`。scene-gate 在世界有云时默认预热 32 帧。

**第二轮补充（r2/r3）**：
- **云形与光照新参数**：`dome_relief`（单元核心高、边缘低，形成穹顶与谷）、`domain_warp`（细节噪声对基形查表的域扭曲，掩盖平铺）、光线步进改为锥形采样（6 个固定偏移随距离张开）；`actor_shadow`：最多 4 个演员包围球（`Renderer::set_cloud_occluders`，scene-gate 从 `actors[]` 取）在云的太阳光路上叠加光学深度，龙在云海上投下柔和影子（物理上 1–2 km 外的 12–16 m 物体影子以半影为主，强度是数据）；`quality.debug_view = sun_transmittance | ambient` 只显示一个光照项，用于调亮暗反差。r3 把天空 SH 环境光从 1.2 降到 0.35：r2 的平灰主要是环境光（天空平均辐亮度约 0.5）压过了乘相函数后的太阳项（2.6 × ~0.03）。
- **上采样**：4 个步进纹素都与本像素深度不符（权重和 < 0.2，即细于一个步进纹素的轮廓）时只取深度最接近的一个，不再混合不匹配的纹素（r2 远景里的块状暗斑）。层内点的云阴影改为 `T^(上方柱体占比)`。
- **天空**：`sky.sun_disc_deg`（真实太阳约 0.27°）给出带临边昏暗的小日盘与窄日晕，辐亮度按立体角反比缩放；不设时保持旧的软日盘（逐字节不变）。`sky.zenith_color / horizon_color` 覆盖预设。
- **远景环山体**：从 ag/d6-atmosphere（PR #12）移植 `massif_frequency_per_km / massif_floor`（低频山体包络）、`warp_km`、`power`、远景环 `erosion`；默认值逐位不变，且不进地形缓存键。world stats 记录远景环最高的 8 个山顶（相机构图用）。
- **世界文件继承**：`extends: <相对路径>`（对象逐键合并、数组与标量替换）与 `append: {数组名: [...]}`（拼接到基础世界的数组），在 schema 校验之前展开；相对数据路径按继承文件所在目录解析。`castle-dragon.world.json` 继承 rivervale，只写云层、更高的远景环山体、龙与相机。
- **演员例程**（`agf_core::routine`，`agf-routine/0.1`）：命名锚点（位置 + 朝向）+ 段落（`state`、`duration_s`、`at` 停留或 `from/points/to` 路径、`ease`），按世界时间循环；`Routine::sample(t)` 给出位置、偏航、俯仰（限 `max_pitch_deg`）、协调转弯坡度（`tan = 侧向加速度 / g`，`bank_gain`、`max_bank_deg`）、速度与当前状态名；段落首尾必须连续并闭环（加载时校验）；路径是弧长参数化的 Catmull-Rom，相邻段的控制点互相延伸，切线跨段连续；低速时朝向向锚点朝向过渡。`actors[].routine` 指向例程文件；有 `motion` 时，例程的段名（P-10 的 `perch/takeoff/flap/glide/dive/land`）与时长直接生成 `motion.states` 与 `period_s`（一条时间线），停留段调用 `set_perch_surface` 让脚落在锚点高度。`actors[].pivot = base` 把模型底面中心放到位置上（站立、栖息）。
- **相机挂接**：`cameras[].rig = {kind: orbit|chase, actor, distance_m, height_m, yaw_deg, orbit_deg_s, look_ahead_s}`，按演员在当前时间的位置求眼点与目标（`CameraRigDesc::pose`），scene-gate 与 capture 共用（`GateCamera::at_time`）；`agf capture --camera NAME` 用单个世界相机（固定或挂接）拍整段。

### 8.3m 蒙皮生成角色、骨架映射与程序化生物动作（P-10，见 ADR-026）

**生成资产导入保留蒙皮**（`agf-assets/src/skinned_glb.rs`）：`mesh_gen::normalize_glb` 遇到带 skin 或 animation 的 GLB 时，改走 `normalize_skinned_glb`。原文件的节点图、skin、inverse bind 和 clip 按字节保留；归一化（上轴、按目标高度等比缩放、落地、X/Z 居中）只是新增一个包住原场景根节点的根节点 `agf_normalize`。joint 世界矩阵和蒙皮 mesh 节点的世界矩阵同时带上这个包装变换，`Gjoint * IB * inverse(Gmesh)` 里两者相消，包装变换只作用一次，所以骨架必然跟着 mesh 走；clip 通道是节点局部量，同样不受影响。超过 `max_texture_px` 的贴图按原编码降采样，BIN 重新排布，accessor 的 bufferView 下标不变。报告在静态审计之外增加 `skin` 段（joint 数、inverse bind 数、最大影响数、权重和误差、clip 列表）。`merge_clips` 按 joint 名把同骨架其他 GLB 里的 clip 拷进来（Tripo 每个 clip 单独一个文件）。实测：wyvern 56 joints、85,406 顶点；fighter 65 joints；权重和误差 < 2e-7。

**贴图预算按资产配置**：`model::LoadOptions.max_texture_px` 和库清单的 `max_texture_px` 设置后，任何边长不超过 `TEXTURE_PX_CEILING = 8192` 的贴图都接受，加载时降采样到上限，不再因超过 32 MP 直接拒绝；未设置时保持原预算。8K 的 mip 流式加载本票不做：生成资产的运行时副本默认 4096（`DEFAULT_GENERATED_TEXTURE_PX`），8K 原件保留在 records。

**蒙皮 LOD**（`lod.rs`）：聚类桶的键加入顶点主 joint，不同骨骼的顶点不会合并；保留的代表顶点带着自己的 joints/weights，rig 在每一级共享。

**骨架映射**（`agf-core/src/skeleton.rs`，`agf-skeleton-map/0.1`）：每个资产一份文件，把通用 joint 名映射到语义角色：spine、neck、head、jaw、wing_l/r 与 arm_l/r（`{arm[], fingers[][]}`）、leg_l/r、tail、unassigned，并记录 forward/up、`proposed_by`、`reviewed`。`auto_map` 只看拓扑和 rest 位置，不按名字匹配：骨盆是根下第一个 ≥3 子节点的 joint；子孙最多的分支是上身；“手”是不在头路径上、≥2 个子节点且各自起一条单链的 joint；头尖是上身里手以外最远的叶；向后且 ≥4 节的长链是尾；剩下的是腿；左右按在 `up × forward` 上的投影；直立的身体判为 humanoid。wyvern 和 Mixamo fighter 都能直接得到正确映射（`assets/rigs/*.skeleton.json`）；动作代码只读映射，不出现任何资产的 joint 名。

**程序化飞行**（`agf-core/src/flight.rs`，`FlightParams` 全部是数据）：所有旋转都在生物模型空间（forward/up/left）里写，再共轭到 joint 的 rest 坐标系，因此不依赖 joint 自身的轴约定。扇翅：肩部绕 `outward × up` 升降，周期不对称（下拍占 `downstroke_fraction`，C1 连续），外侧各 joint 按 `wave_lag` 滞后，形成弯曲波。上拍收翼：腕部绕 up 后掠并下屈，指链向平均方向合拢。滑翔：`glide` 让幅度淡出到固定上反角，叠加带种子的小幅修正。身体：与翅膀反向起伏，并随扇翅俯仰；倾斜来自 `bank_deg` 或外部信号。颈/头：在颈链上分摊抵消身体的滚转和俯仰（`head_stabilize`），并朝转弯方向看。尾：阻尼弹簧链，每节绝对角跟随父节，由身体俯仰、竖直加速度和转弯驱动；以固定 tick 从 t = 0 起步进，任意时刻、任意求值顺序得到的姿态逐位相同。

**路径跟随**（`path_follow.rs`）：向心 Catmull-Rom 曲线加弧长表；速度取 `speed_m_s`，没有时取 walk clip 的 root motion 速度；沿切线朝向，用模型自身的 forward 对齐；按协调转弯 `tan φ = v²κ/g` 倾斜并做窗口平滑；步行者用 `level`。

**clip 混合与 root motion**（`clip_mix.rs`）：带 crossfade（smoothstep 权重）的 clip 调度。root motion 取骨盆在一个周期内的水平位移；原地播放时减去其中的线性部分，保留摆动，循环接缝处不跳；actor transform 按积分得到的 clip 速度移动。`foot_slide` 统计着地帧中脚的平均和峰值水平速度。

**飞行状态机**（同在 `flight.rs`）：状态 perch / takeoff / flap / glide / dive / land，`states[{state, at_s, blend_s}]` 加 `period_s`（世界时间按周期取模，长时间运行不漂移，测试中 41 个周期后翼尖位置误差 < 1 mm）。每个状态都是从基础 `FlightParams` 派生出的一组参数（姿态字段：`wing_fold`、`wing_sweep_deg`、`body_pitch_up_deg`、`neck_s`、`tail_droop_deg`、`leg_extend_deg`、`crouch`、`breath_deg`、`head_wander_deg`、`ik_weight`，加上 `downstroke_depth`、`max_body_pitch_deg`）。takeoff 和 land 随状态内的时间变化：takeoff 先下蹲、张翼，再做两次强力下拍，结束在上拍顶点，与后续 flap 衔接；land 是 flare（翼前掠、腿前伸、反向扇翅），65 % 处触地后收翼进入 perch。两个状态的姿态按 slerp 混合，尾部弹簧与 droop 在混合之后统一处理。栖息时脚部做两段骨 IK：膝盖取 rest 中离髋–趾连线最远的关节；先把身体升降到髋部位于腿长 85 % 处（下蹲时更低），再逐腿把趾尖放到地面。地面高度在 rig 空间（`set_ground`，`ActorMotion::set_perch_surface` 用逆 actor 变换换算），任意 actor 缩放下都成立。`wing_phase()`、`time_at_phase()` 给静帧与序列选取上拍顶点。网格变体（`MotionDesc.variants`）：某些状态下显示另一份网格（例如单独生成的栖息网格），切换发生在混合的中点。

**人形移动**（`locomotion.rs`）：`set_locomotion(speed, turn_rate, dt)` 由控制器每 tick 调用一次。idle、walk、run 按速度混合，全部原地播放；步态相位按 速度/混合步幅 推进，因此播放速率跟随速度。run 与 walk 共享归一化相位，用左腿趾高曲线自动对齐相位偏移；没有 run clip 时用 walk × `run_rate` 代替。转弯时上身向内倾。单次动作（`set_action`：跳、攻击）以 crossfade 叠加在移动之上，clip 结束后交还；去掉水平根位移，保留竖直位移。**look-at**（`look_at.rs`）：胸、颈、头分摊转向目标，带偏航/俯仰限位和临界阻尼平滑（固定 tick），超出 `give_up_yaw_deg` 视为不在视野内，头回正；俯仰用平滑饱和（`限位·tanh(角/限位)`，默认上下各 25°，不会顶在限位上），目标高于 `give_up_pitch_deg`（默认 75°）前 20° 内渐出回正，避免对着屋顶上的龙把头仰到极限；可包住任意其他 driver。

**次级运动（C-0，`soft.rs`）**：Tripo 角色是一整块焊接网格，没有布料或头发骨骼。软区域按骨架和 bind 几何自动检测，也可以用 `agf-soft/0.1` 数据覆盖，然后作为额外的 palette 项进入蒙皮：每个软顶点保留原有蒙皮，把份额 `s`（附着处为 0，自由边为 1）交给一个软项 `T(位移) · 锚点 palette 项`。因此上一帧 palette（运动矢量）也覆盖次级运动。

区域有三类：
- `skirt`：骨盆周围一圈摆链。顶点筛选条件是在腿部胶囊半径的 1.3 倍之外、介于膝和骨盆之间，并排除手臂。
- `hair`：头后、颈以上，由头或颈主导的顶点。
- `flutter`：指链之间离骨骼较远的膜面，沿翼面法线做带种子的波动。

摆链求解：verlet，固定 120 Hz tick，段长约束，拉回动画 rest 形状，重力，相对风（`WindSample` trait，签名与 `wind::WindField::sample` 相同）和 actor 自身运动的阻力，并从骨架生成的腿部胶囊里推出来。actor 变换通过 `set_actor_transform` 传入（用于惯性），仿真只向前推进（时间回退或前跳超过 1 s 时复位），相同的求值时间序列结果相同。

实测：fighter 衣摆 1740 个顶点、头发 892 个，共 15 条链；wyvern 膜面 40,331 个顶点、7 个 cell。

**动画事件**（`ActorMotion::events(t0, t1)`、`Locomotion::drain_events()`）：
- 脚着地：按步态相位穿过各腿着地相位来判断。着地相位取自 walk clip 的趾高曲线，并标明是哪只脚。
- 扇翅下拍、起飞（takeoff 进行到 30 %）、着陆（land 进行到 65 %）：都按时间计算，可循环，时间窗口任意切分时结果一致。

**`actors[].motion` / `attach`**（`actor_motion.rs`、`agf-assets/src/actor_rig.rs`）：`MotionDesc{skeleton_map, flight, extra_clips, clips, root_motion, sockets, path}`；`ActorMotion` 给出 rig 的 pose driver 和 actor transform。飞行加路径时由 transform 负责滚转，pose 里只做次级动作。

**挂点与附件**（`attach.rs`）：挂点 = 骨骼名 + 局部偏移（清单 `sockets` 或 `agf-sockets/0.1` 文件）；握点 = 道具自身模型空间里的帧（清单 `grip` 或 `agf-grips/0.1`；约定 +Y 沿道具主轴离开手，+Z 为正面）。道具位置 = `父 placement · 骨骼帧（去掉缩放）· 挂点偏移 · 握点⁻¹`，同一道具可以放进不同挂点（手持与挂在腰侧只是两个挂点）。附件是普通 shape，和其他模型一样投射和接收阴影，每帧由 CPU pose 更新（与 palette 用的是同一个 `Rig::pose`）。未知挂点报 `SOCKET_UNKNOWN`，未知骨骼报 `SOCKET_BONE_MISSING`。

**渲染**：GPU 蒙皮沿用 §8.4 的路径（每个 mesh 的 joint 上限 128，palette 用 storage buffer），主通道、prepass 和阴影级联走同一个顶点函数，蒙皮 mesh 因此会写深度、投射阴影。Rig 上可以挂 `PoseDriver`；palette 按 mesh 身份区分，带 driver 的 rig 由一个 actor 独占。

**蒙皮运动矢量**（`motion.rs`、`motion.wgsl`）：在 prepass 之后、temporal 阶段开启（或设了 `Renderer::motion_vectors`）时，对有 palette 的 mesh 再画一遍。用上一帧的 palette（按绘制时间轮换；同一时间重绘时无运动）和上一帧的对象变换（场景 shape 数不变时为上一次上传的 instance 缓冲，作为 storage 按 instance 下标读取），以 LessEqual 加向相机方向的小深度偏移，对 prepass 深度做只读测试，写入 `Rgba16Float`：rg 为当前减上一帧的无抖动 uv，b 为已写标记。temporal resolve 在已写像素用这个速度，并跳过对它的视差遮挡测试（运动表面不在上一帧深度的位置），其他像素仍用相机重投影。`capture_motion()` 可读回该目标，用于测试和调试图。

**证据**：`docs/research/renders/p10-anim/`。

### 8.3l 世界尺度森林：三层植被（P-14，见 ADR-029）

问题：手工布置的村落补丁（“盘子”）之外只有裸草地，龙追逐镜头里补丁外一直到地平线都是空山。目标：同一套生物群系规则覆盖整个地形，远处哪怕只是贴图也要读作大森林。

**数据**（`agf-world/0.1` 的 `forest`，字段与默认值见 `schemas/agf-world-v0.1.schema.json` 的 `forest` 与 `$defs/ForestBiome`；无 `forest` 的世界完全不变）：
- `biomes[]`（最多 3 个）：树种 → 权重（`trees.species` 或预设，与散布 / 补丁树同一解析，包与生长规则树都适用）、边缘树种 `edge_species`（密度低于 `edge_below` 时接管）、海拔窗口 `height_m`（两侧按 `height_blend_m` 软化，且分界线加噪声，林线不是等高线）、坡度 `slope_deg`、湿度窗口 `moisture`（1 = 水边，按 `moisture_range_m` 衰减并加噪声）、`spacing_m`、`scale`。
- `coverage`：大尺度 fbm 覆盖（`threshold` 越低林越多）、高频噪声做参差林缘、小尺度噪声挖出林中空地、`tone_frequency_per_km` 给相邻林分不同的明暗冷暖。
- `exclude`：道路（硬清空 `roads_m` + 田地带 `fields_m`）、水（`water_m` + 河岸草甸 `meadow_m`）、补丁（`patch_margin_m` + `patch_ramp_m`）、显式矩形；渐变终点按 `ragged_m` 噪声抖动。世界构建器另把已放置的建筑与障碍物（含将来的 `clearings`）作为清空区。
- `tiers`：`tile_m`、`near_m`、`impostor_m`、`fade_m`、`impostor_shadows`；`canopy`：`height_m`、`tile_m`、`texel_m`、`parallax`。

**一次规则求值，三层同源**（`agf-assets/src/forest.rs`）：`ForestField::evaluate` 在每个地面点给出密度、群系混合与林分色调；`bake` 在近场与远景环各自的高度网格上逐点求值（坡度用网格差分，到水距离用两遍 3-4 倒角距离变换），写成 RGBA8 掩膜（r 密度、g/b 群系 1/2 权重、a 色调）。远景层直接读这张掩膜；近层与 impostor 层在同一掩膜上摆树。摆树（`Placement::tile_trees`）：世界坐标抖动网格，单元 = 0.8 × 最小间距，每单元的候选是 (种子, 单元) 的纯函数；保留概率 = 掩膜密度 × (单元/群系间距)²；邻近规则只看其他单元的纯候选（0.55 × 间距内优先级高者胜），所以一块瓦片的树只取决于瓦片键，跨瓦片边界也满足间距；最后按精确规则硬排除（水下、道路 `roads_m` 内、清空区边距内）。实例色 `tree_tint(jitter, tone)` 与冠层烘焙共用，两层颜色分布一致。

**三层**（距离按相机到瓦片盒的三维距离）：
1. **近层（< `near_m`）**：瓦片里的树进每相机的形状尾部（`RivervaleWorld::update_lod`，与散布树同一条路径），用物种的完整网格 LOD 链（LOD0/LOD1/树冠代理/impostor），与“盘子”里的树完全同一资产。
2. **impostor 层（到 `impostor_m`）**：瓦片流入 `OutdoorScene.forest`（`ForestLayer`，内部可变，相机移动不重建场景）。渲染器（`agf-render/src/forest.rs`）按瓦片做视锥 + 外半径剔除，把可见瓦片的实例按网格拼进一个实例缓冲，**每个 impostor 网格一次实例化绘制**（不论多少瓦片），并进预通道与阴影级联（每级联同样拼接）。实例 tint.a = 2 标记森林层：`impostor.wgsl` 在 `[impostor_m - fade_m, impostor_m]`（帧 uniform yz）内按抖动淡出，完全淡出的树塌成一点；顶点着色器加廉价摆动 `impostor_sway`（与 `foliage_wind` 同一阵风律，ag/w1-wind-sway 的风场接入点）。用的是与近层同一张 impostor 图集与着色，两层交接处无可见差异。
3. **冠层（`impostor_m - fade_m` 之后到远景环外缘）**：`TerrainHeightfield.canopy`（`TerrainCanopy`）。每个场带自己的掩膜纹理（绑定 5），共享冠层瓦片数组（6 反照率+覆盖、7 法线+高度、8 重复三线性各向异性采样器）。顶点：`chunk_height` 在淡入带后按 `shell_m × smoothstep(密度) × 淡入 × 世界固定的树冠尺度起伏` 抬高地形（四叉树节点盒按壳高放宽），山脊与天际线成为起伏的树顶轮廓；阴影、预通道、GI 烘焙用同一顶点函数。片元：`chunk_canopy` 采样冠层瓦片（一步视差；两个群系层按掩膜混合），按林分色调调色，并按“稀林只留高冠”（冠高阈值随密度变化）决定覆盖；`apply_canopy` 把冠层反照率 / 法线 / 粗糙度混入地形着色，`canopy_transmission` 加与 impostor 相同的逆光透射；之后照常走 `shade_pbr`、雪、雾与空气透视、云阴影（地形接收什么冠层就接收什么）。林下地面（全部距离）：林地落叶层权重 + 遮蔽 + 反照率压暗。
冠层瓦片（`agf-assets/src/forest_canopy.rs`）由同一批物种 LOD0 的正上方正交视图（`impostor::top_view`，与 impostor 烘焙同一光栅器）按群系的树种权重、间距、缩放、随机朝向与实例色分布盖章合成，按高度取最高者，边缘环绕可平铺；冠间空隙存为暗林下色（冠均色 × 0.3），mip 远看就是森林该有的平均色。构建报告记录每层冠层与每个 impostor 图集的颜色均值 / 标准差。

**调试与门禁**：`TERRAIN_FOREST_DEBUG`（着色掩码位 16）把地形画成分类色：洋红 = 森林群系（密度 ≥ 0.3）但读作裸地，黄 = 冠层覆盖，深灰 = 其他。`agf scene-gate --forest-coverage` 每个镜头渲两帧（有树 / 两个树层都隐藏），`bare_fraction = 有树时洋红像素 / 无树时(洋红 + 黄)`（树只会遮挡地面，所以分母取无树帧），写进 `gate.json` 的 `forest_coverage` 并存两张分类图。`--forest-ablation` 增加 `forest:near_tier`、`forest:impostor_tier`、`forest:canopy`、`forest:far_vegetation`（后两者合计）消融与每层瓦片 / 实例 / 绘制数。`TERRAIN_SKIP_CANOPY`、`TERRAIN_SKIP_FOREST_IMPOSTORS` 为对应消融位。

**测试**：`agf_assets::forest::tests`（瓦片确定性、跨瓦片间距、排除区在掩膜与树上都成立、树密度跟随掩膜、粗细两张掩膜一致、距离变换精度）、`forest_canopy::tests`（确定性、可平铺、颜色保持）、`agf_render::forest::tests`（naga 校验森林涉及的着色器、层计数）、`world_builder::tests::forest_tiers_share_one_mask_and_respect_exclusions`（冠层掩膜与摆树掩膜逐字节相同、近层 / impostor 层均有树、无树在路 / 水上、重建确定、隐藏树后两层为空）与 `worlds_without_forest_are_unchanged`。

**证据与数字**见 `docs/research/renders/p14-forest/`（README 列出每张图与 gate.json）。

### 8.3l 光照设计：灯光 rig、补光、曝光与色调（LIGHT-1）

问题（P-9 概念对照 v1，`docs/research/renders/light1/`）：整帧中位亮度比概念图低约 1.7 档，四分之一像素低于 0.003，城堡阴影面补光约差 5 倍，主光从城堡背后打来。下面的能力都是数据驱动的引擎能力，不是按场景手调。

- **灯光 rig（数据）**：`agf_assets::light_rig`。主光相对一个视角声明：`key_azimuth_deg`（俯视下绕主体的角度，0 = 从相机背后打来的正面光，+ = 相机左侧，±90 侧光，180 逆光）、`key_elevation_deg`、可选 `key_cct_k`（色温，经 Planck 轨迹拟合换成亮度归一的线性 sRGB，作为直射太阳色和天空的太阳色）、可选 `key_to_fill` 带（供 lint）。`solve(eye, target, rig)` 给出引擎约定的太阳方位/高度（朝向太阳的单位向量 `(-sin a·cos e, sin e, -cos a·cos e)`，与 `sky.sun_azimuth_deg` 相同），`describe` 是逆运算（报告现有太阳相对相机在哪）。世界级 `sky.light_rig`：`camera`（按世界文件的某个相机解）或 `approach: [[x,z],[x,z]]`（可玩世界：玩家沿主路走向城门时的视向，例如 rivervale 的城堡路），覆盖 `sun_azimuth_deg`/`sun_elevation_deg`。相机级 `light_rig`：scene-gate 对该镜头单独解太阳（英雄静帧），截完恢复世界太阳。`gate.json` 每个镜头写 `light`（太阳方位/高度、相对相机的主光方位、色温）。
- **主光强度与“主体在阳光里”**：rig 的 `key_illuminance_lux` 设直射太阳照度（引擎辐亮度 = lux/10000，Daylight 预设 26000）；天空补光由天空模型固定，所以这是满足 key-to-fill 带的那个旋钮（rivervale：48000 lux → 灰球 6.5:1）。`subject_in_sun: true`（+ `subject_radius_m`）：解算器用 CPU 云密度（`CloudLayer::optical_depth_cpu`）沿风向把整片云场平移（`CloudLayer::field_offset_m`，等价于云多飘了 dt 秒，只改 CPU 打包的风位移，不改云步进），直到主体及其周围五点的太阳可见度 ≥ 0.95；世界级 rig 以相机目标或进路终点为主体，镜头级 rig 以该镜头目标为主体。v1 的城堡正处在云影里（可见度 0.25），这是“影子不正常、整体发灰”的另一半原因。
- **补光**：阴影面的光 = 天空 SH9 漫反射（`sky_irradiance`，乘 AO）+ GI 探针的反弹（开启时）+ 固定 ambient。天空 IBL 由解析天空烘焙；体积云层开启时屏幕上的手绘积云被隐藏，此前 IBL 也就只烘焙晴空——50 % 云量的天空按晴空给补光。现在 IBL 烘焙时按体积云层的 `coverage` 画手绘积云（`OutdoorPass::ibl_cloud_coverage`，`water_refr.z`，进 IBL key），漫反射 SH 与反射都看到同云量的天空（统计等价，不跑云步进）。
- **曝光**：`render.auto_exposure.target_display` 是显示线性亮度目标（日间外景帧中位 0.10–0.13，rivervale 用 0.115）；`AutoExposure::with_display_target` 用 `tone.rs`（后处理链的 CPU 镜像：曝光、白平衡、AgX/ACES、饱和、对比、sRGB、LUT）二分求反，得到使显示值等于目标的场景值作为 key。配合 `low_fraction`/`high_fraction` 0.45/0.55 即按帧中位测光；`min_ev`/`max_ev` 钳位，窗口路径按 `speed_up/down` 平滑，离线截图 `instant`（scene-gate 总是）所以同 tick 确定。镜头的 LUT 参与求反。曝光与调色的来源统一在 `agf-client/src/shot_look.rs`（`auto_exposure`、`exposure_for_view`、`grade_for`）：离线英雄镜头与 play 的电影机位/玩家机位必须走同一函数（play 侧接入见 progress）。
- **曝光与入射测光的夹持**：`render.auto_exposure.incident_window_ev`：把按帧中位测得的曝光夹在 rig 推出的入射曝光（灰卡正对主光时等于 lint 的 `grey_target`，`shot_look::incident_grey`）±N 档内，满天空或满屏暗林的镜头不会被推离 rig 声明的光（rivervale 0.25 档）。平滑采用 Bevy 自动曝光的 EV 域适应曲线（离目标远时按 `speed_up/down` EV/s 线性，`transition_ev`（1.5）档内指数，ADR-031，`THIRD_PARTY.md`）。
- **色调曲线的趾部**：后处理的对比度原来是显示线性域 `(x - 0.5)·c + 0.5`，c = 1.08 时把所有低于 0.037 的值压成纯黑——这是 v1 里大片纯黑（树、阴影）的直接原因。现在对比度是绕中灰 0.18 的一对幂曲线（下方 `p·(x/p)^c`，上方镜像），斜率在支点为 c，0 与 1 不动，(0,1) 内严格递增，不会压黑也不会提前削顶（`post.wgsl` `grade_contrast` 与 `tone.rs` 同式，单测覆盖）。这改动影响所有开后处理的场景（共享色调代码）。AgX 自身的趾部保留（场景 0.01 → 显示约 0.006）。
- **AgX**：`PostFx.agx` 保持既有 AgX/ACES 选择。只有 `render.look.enabled: true` 才在 AgX 路径使用 Filament 转换和 ASC CDL（`base`/`none`、`punchy`、`golden`，可独立覆盖 slope、offset、power、saturation）；省略或设为 false 时，即使旧世界已留有 look 字段，也保持原先的 AgX 和显示空间对比度/饱和度。启用后不再叠加这两个显示空间参数；逐镜头曝光偏置和 LUT 仍独立生效。
- **光照校准与 lint**：`agf scene-gate --calibrate on|all`（`lighting_lint.rs`）在镜头目标方向、第一表面之前放 18 % 灰球、0.9 白球和铬球（各约画面高 7 %）。测量走后处理的校准探针（`Renderer::lighting_probe_scale`，`post.wgsl` `extra.w`）：输出 色调映射前、所有曝光系数之后 的线性值，不做色调映射、调色、bloom、暗角；只计 prepass 深度等于球面的像素。报告灰球受光面（n·l > 0.7）与背光面（n·l < -0.25）、key-to-fill = 受光/背光、白球受光减背光的主光色温与背光面的补光色温，以及该镜头本身成片的帧中位、p5、纯黑占比；另存 `<shot>-calib.jpg`（带球成片）与 `<shot>-calib-probe.png`。阈值是数据（`examples/lighting/daylight.lint.json`，表见 docs/09 §7.5）。球落在投影阴影里时状态为 `ball_in_cast_shadow`，不判定。可选基岩开启时，`gate.json` 的 `rock_albedo` 用与着色器相同的公式测量岩槽分级后的线性反照率均值，并在超出 `rock_mean_luminance` 时把 `pass` 记为 false；裂缝压暗和光照不计入。
- **植被**：叶卡的阳光透射用 `mix(0.25, 1, 级联阴影) × 云影`（多层叶片仍透过约四分之一的阳光），冠层自遮蔽环境光下限 0.3（`model.wgsl`），树冠内部不再全黑。
- **探针 GI 的现状**：rivervale 开 GI 时阴影面补光减半（灰球 key:fill 6.5 → 14，纯黑 1.2 % → 9 %，`docs/research/renders/light1/gi-ab/`），天空可见度遮挡过强、反弹偏弱；在 GI 负责方修好之前 rivervale 保持 GI 关闭。
- **反照率 lint**：`tools/albedo_lint.py <library>` 读模型库的底色贴图（乘 baseColorFactor，转线性），按 `material_families` 的族掩码逐族统计中位/p5/低于 0.03 的占比与 `baked_shading_ev`（1/32 盒式模糊后 p90/p10 的档数，衡量烘焙进底色的大尺度明暗）；族/模型到区间的映射按精确名字写在 `examples/lighting/albedo-bands.json`。修正走世界的材质层（`compounds[].stone_grade` 等），不改贴图。

### 8.3n 世界尺度森林：三层植被（P-14，见 ADR-036）

问题：手工布置的村落补丁（“盘子”）之外只有裸草地，龙追逐镜头里补丁外一直到地平线都是空山。目标：同一套生物群系规则覆盖整个地形，远处哪怕只是贴图也要读作大森林。

**数据**（`agf-world/0.1` 的 `forest`，字段与默认值见 `schemas/agf-world-v0.1.schema.json` 的 `forest` 与 `$defs/ForestBiome`；无 `forest` 的世界完全不变）：
- `biomes[]`（最多 3 个）：树种 → 权重（`trees.species` 或预设，与散布 / 补丁树同一解析，包与生长规则树都适用）、边缘树种 `edge_species`（密度低于 `edge_below` 时接管）、海拔窗口 `height_m`（两侧按 `height_blend_m` 软化，且分界线加噪声，林线不是等高线）、坡度 `slope_deg`、湿度窗口 `moisture`（1 = 水边，按 `moisture_range_m` 衰减并加噪声）、`spacing_m`、`scale`。
- `coverage`：大尺度 fbm 覆盖（`threshold` 越低林越多）、高频噪声做参差林缘、小尺度噪声挖出林中空地、`tone_frequency_per_km` 给相邻林分不同的明暗冷暖。
- `exclude`：道路（硬清空 `roads_m` + 田地带 `fields_m`）、水（`water_m` + 河岸草甸 `meadow_m`）、补丁（`patch_margin_m` + `patch_ramp_m`）、显式矩形；渐变终点按 `ragged_m` 噪声抖动。世界构建器另把已放置的建筑与障碍物（含将来的 `clearings`）作为清空区。
- `tiers`：`tile_m`、`near_m`、`impostor_m`、`fade_m`、`impostor_shadows`；`canopy`：`height_m`、`tile_m`、`texel_m`、`parallax`。

**一次规则求值，三层同源**（`agf-assets/src/forest.rs`）：`ForestField::evaluate` 在每个地面点给出密度、群系混合与林分色调；`bake` 在近场与远景环各自的高度网格上逐点求值（坡度用网格差分，到水距离用两遍 3-4 倒角距离变换），写成 RGBA8 掩膜（r 密度、g/b 群系 1/2 权重、a 色调）。远景层直接读这张掩膜；近层与 impostor 层在同一掩膜上摆树。摆树（`Placement::tile_trees`）：世界坐标抖动网格，单元 = 0.8 × 最小间距，每单元的候选是 (种子, 单元) 的纯函数；保留概率 = 掩膜密度 × (单元/群系间距)²；邻近规则只看其他单元的纯候选（0.55 × 间距内优先级高者胜），所以一块瓦片的树只取决于瓦片键，跨瓦片边界也满足间距；最后按精确规则硬排除（水下、道路 `roads_m` 内、清空区边距内）。实例色 `tree_tint(jitter, tone)` 与冠层烘焙共用，两层颜色分布一致。

**三层**（距离按相机到瓦片盒的三维距离）：
1. **近层（< `near_m`）**：瓦片里的树进每相机的形状尾部（`RivervaleWorld::update_lod`，与散布树同一条路径），用物种的完整网格 LOD 链（LOD0/LOD1/树冠代理/impostor），与“盘子”里的树完全同一资产。
2. **impostor 层（到 `impostor_m`）**：瓦片流入 `OutdoorScene.forest`（`ForestLayer`，内部可变，相机移动不重建场景）。渲染器（`agf-render/src/forest.rs`）按瓦片做视锥 + 外半径剔除，把可见瓦片的实例按网格拼进一个实例缓冲，**每个 impostor 网格一次实例化绘制**（不论多少瓦片），并进预通道与阴影级联（每级联同样拼接）。实例 tint.a = 2 标记森林层：`impostor.wgsl` 在 `[impostor_m - fade_m, impostor_m]`（帧 uniform yz）内按抖动淡出，完全淡出的树塌成一点；顶点着色器加廉价摆动 `impostor_sway`（与 `foliage_wind` 同一阵风律，ag/w1-wind-sway 的风场接入点）。用的是与近层同一张 impostor 图集与着色，两层交接处无可见差异。
3. **冠层（`impostor_m - fade_m` 之后到远景环外缘）**：`TerrainHeightfield.canopy`（`TerrainCanopy`）。每个场带自己的掩膜纹理（绑定 5），共享冠层瓦片数组（6 反照率+覆盖、7 法线+高度、8 重复三线性各向异性采样器）。顶点：`chunk_height` 在淡入带后按 `shell_m × smoothstep(密度) × 淡入 × 世界固定的树冠尺度起伏` 抬高地形（四叉树节点盒按壳高放宽），山脊与天际线成为起伏的树顶轮廓；阴影、预通道、GI 烘焙用同一顶点函数。片元：`chunk_canopy` 采样冠层瓦片（一步视差；两个群系层按掩膜混合），按林分色调调色，并按“稀林只留高冠”（冠高阈值随密度变化）决定覆盖；`apply_canopy` 把冠层反照率 / 法线 / 粗糙度混入地形着色，`canopy_transmission` 加与 impostor 相同的逆光透射；之后照常走 `shade_pbr`、雪、雾与空气透视、云阴影（地形接收什么冠层就接收什么）。林下地面（全部距离）：林地落叶层权重 + 遮蔽 + 反照率压暗。
冠层瓦片（`agf-assets/src/forest_canopy.rs`）由同一批物种 LOD0 的正上方正交视图（`impostor::top_view`，与 impostor 烘焙同一光栅器）按群系的树种权重、间距、缩放、随机朝向与实例色分布盖章合成，按高度取最高者，边缘环绕可平铺；冠间空隙存为暗林下色（冠均色 × 0.3），mip 远看就是森林该有的平均色。构建报告记录每层冠层与每个 impostor 图集的颜色均值 / 标准差。

**调试与门禁**：`TERRAIN_FOREST_DEBUG`（着色掩码位 16）把地形画成分类色：洋红 = 森林群系（密度 ≥ 0.3）但读作裸地，黄 = 冠层覆盖，深灰 = 其他。`agf scene-gate --forest-coverage` 每个镜头渲两帧（有树 / 两个树层都隐藏），`bare_fraction = 有树时洋红像素 / 无树时(洋红 + 黄)`（树只会遮挡地面，所以分母取无树帧），写进 `gate.json` 的 `forest_coverage` 并存两张分类图。`--forest-ablation` 增加 `forest:near_tier`、`forest:impostor_tier`、`forest:canopy`、`forest:far_vegetation`（后两者合计）消融与每层瓦片 / 实例 / 绘制数。`TERRAIN_SKIP_CANOPY`、`TERRAIN_SKIP_FOREST_IMPOSTORS` 为对应消融位。

**测试**：`agf_assets::forest::tests`（瓦片确定性、跨瓦片间距、排除区在掩膜与树上都成立、树密度跟随掩膜、粗细两张掩膜一致、距离变换精度）、`forest_canopy::tests`（确定性、可平铺、颜色保持）、`agf_render::forest::tests`（naga 校验森林涉及的着色器、层计数）、`world_builder::tests::forest_tiers_share_one_mask_and_respect_exclusions`（冠层掩膜与摆树掩膜逐字节相同、近层 / impostor 层均有树、无树在路 / 水上、重建确定、隐藏树后两层为空）与 `worlds_without_forest_are_unchanged`。

**证据与数字**见 `docs/research/renders/p14-forest/`（README 列出每张图与 gate.json）。

### 8.3o 物理天空与空气透视：Hillaire 2020 LUT（ATMOS，见 ADR-037）

问题：解析天空（天顶/地平两色渐变 + 手调太阳光晕）与太阳、云、雾各自取色，天空发灰（英雄镜头天空饱和度 0.079 对概念图 0.13，天空 p99 0.44 对 0.82）。现在天空、太阳、云的光照与雾都由同一个大气介质算出。全部默认关闭（`AtmosphereScattering::enabled = false`），关闭时逐字节不变（GPU 测试 `atmosphere_gpu`）。

- **介质（数据）**：世界文件 `atmosphere.scattering`（schema 同名）：行星半径 6360 km、大气厚 100 km、海平面世界 Y、地面反照率 0.3；Rayleigh 散射 (5.802, 13.558, 33.1)×10⁻⁶/m、标高 8 km；Mie 散射 3.996×10⁻⁶/m、吸收 0.444×10⁻⁶/m、标高 1.2 km、Cornette-Shanks g = 0.8；臭氧吸收 (0.650, 1.881, 0.085)×10⁻⁶/m、25 km 处帐篷形、全宽 30 km（Hillaire 2020 的地球值）。字段全部可选，缺省即地球。
- **四张表（`atmosphere.rs` / `atmosphere.wgsl`，计算着色器，移植自 Bevy v0.19.1，THIRD_PARTY.md）**：透射率 256×128（Bruneton 参数化，40 步）与多次散射 32×32（64 方向 × 20 步，几何级数）只在介质改变时重算；天空视图 400×200（地平线加密的纬度映射，24 步二次分布，含地面反射）与空气透视体 32×32×32（相机视锥 froxel，按距离线性分片到 `aerial_max_distance_km`（32 km），每片 10 步，对数存储）每帧重算。所有表都是“单位大气层顶太阳照度”下的辐亮度，使用处乘大气层顶照度。
- **单位（与 LIGHT-1/LIGHT-2 一致）**：引擎照度 = lux / 10000，引擎辐亮度 = nits / 10000。`sun_illuminance_at = ground`（缺省）：灯光 rig 的 `key_illuminance_lux` 就是相机处的直射太阳照度（LIGHT-1 的 key:fill 标定不变），大气层顶照度 = 它 / 透射率亮度；`space`：给的是大气层顶照度（地球约 128 000 lux），地面值随太阳高度自然变暗变红。透射率亮度低于 5 % 时按 5 % 计，避免日落时层顶照度发散。
- **太阳（一个来源）**：直射太阳的颜色 = 相机高度处沿太阳方向的透射率按亮度归一（CPU 镜像 `AtmosphereScattering::sun`，与 GPU 透射率表同式，单测对照），写进光照组的 `sun_color` 与 `lighting.sun.w`；开启时取代 rig 的 `key_cct_k`（`gate.json` 的 `light.atmosphere` 记录透射率、色温、层顶与地面照度）。日盘：相机处太阳照度 / 日盘立体角（真实半径 0.2725°，或 `sky.sun_disc_deg`），临边昏暗，上限 `sun_disc_radiance_cap`（引擎单位 2000，半浮点余量与泛光）。
- **天空与 IBL**：`outdoor.wgsl eval_sky_cov` 用天空视图表代替渐变和手调 Mie 光晕；手绘积云与远山的天顶色、地平色、受光白色改为表中的天顶/地平辐亮度与“正对太阳的白色朗伯面”（太阳照度/π）。天空 IBL 烘焙同一函数，所以 SH9 漫反射补光、反射与体积云的环境光（`sky_irradiance`）都来自这张表；IBL 键含介质、层顶照度与相机高度（50 m 量化）。
- **空气透视**：开启时 `apply_atmosphere` 的距离雾由空气透视体给内散射（首片向相机线性淡出，同 Bevy），透射率按同一 Rayleigh+Mie 介质的闭式路径积分（近地短段精确）；取代 `atmosphere.aerial_perspective` 的闭式模型。体积云在其平均距离上调用同一函数。
- **雾**：高度雾的颜色改为同一大气照亮的雾：天空 SH9 上下半球的各向同性份额 + 相机处太阳经 HG(g = 0.6) 前向散射；户外远景雾（`aerial_fog_density`）的颜色取天空视图表在该方向地平线略上方的辐亮度。雾的密度仍是原数据。
- **绑定**：空气透视体在光照组绑定 19（模型管线采样纹理 16 个，正好在默认上限内）；天空视图表与其采样器（u 重复、v 夹紧）在户外组 2 的绑定 9、10（分块地形的场组同号；5–8 是 P-14 的森林掩膜与冠层，合并时由 5、6 改号）。
- **与云的分工**：云的步进与着色归 CLOUD-LOOK（`ag/cloud-look`）；这里只提供输入：`sun_radiance() × lighting.sun.w` 已是大气给出的相机处太阳，`sky_irradiance` 来自由天空视图表烘焙的 IBL，云的空气透视走空气透视体。云层高度（1–2 km）处透射率比地面高约 1–3 %，未单独计入。
- **实测与证据**：`docs/research/renders/atmos/`（leehowpc RTX 5080 DX12；英雄镜头与日落视角前后、天空指标表、回归表），见 progress。

### 8.3p 环境风：转子与旗布

- `wind.rotors[]` 用放置节点 ID 指定一个刚体网格。已有独立帆节点时直接绑定；组合网格可指定 `split_plane_z_tol_m`，装载时把局部 Z 薄片内完整三角形拆为 `<node>.rotor`，塔身保留原 ID。枢轴按局部米指定；拆分失败给出诊断，不修改塔身。只有拆分件停用原整网格 LOD，避免恢复静止帆。
- 每帧转子只写 `base × T(pivot) × R(angle) × T(-pivot)`，包括地面高度、朝向和缩放，不重新生成网格。角度按 30 Hz 绝对时间网格积分：轮毂阵风驱动速度经 1.1 s 低通，再应用 `cut_in_m_s`、`rpm_per_m_s` 和 `max_rpm`。保留试验分支一小时求值上限，不把当前积分成本当作已测性能。在目标风速下，通过帆半径和 RPM 调到约 1.5–2 倍风速；不是所有风速强制同比。
- `flags[]` 缺省为空。`kind: "pole"` 由材质 mode 4 运行 GPU 旗面波，`uv1.x` 是距旗杆的距离比例，0 一侧不动。主绘制、预通道和投影共用顶点入口。 `kind: "banner"` 保留顶部固定的垂布摆动。`motion: "cloth"` 显式启用同一静止网格上的固定步长 CPU 小布料对照，禁用该旗的 shader 位移；无自碰撞；有风时每次求值从 `t - 1 s` 的静止姿势和零速度开始，以 120 Hz 固定步预演至 `t`，使用绝对时间采样风场，不继承上一帧。静风直接复用静止网格。这不是转子动画路径。旗的布置可以使用世界坐标，也可在命名宿主的 AABB 顶部加世界坐标偏移。
- 新配置不改既有草和树的变形公式。缺省无转子/旗，且静风停止新风驱动；视觉恒等与实际旗面可见性由独立 GPU 门禁确认。结构性风/旗配置修改进入整世界重建，复用可用的地形缓存。

### 8.3r SMAA 1x（默认关）

世界字段 `render.smaa` 可取 `off | low | medium | high | ultra`，缺省为 `off`。开启时，共用的 `encode_scene_to` 在色调映射或显示转换之后、UI 合成之前执行亮度边缘检测、混合权重计算和邻域混合。邻域混合使用 `Rgba8Unorm` 的 gamma 编码图像。原生 UI 独立视口和普通帧均复制各自本次写入的 SDR 纹理；预设改变会使原生 UI 的场景缓存失效。

首次启用时按需创建三张全分辨率纹理（SDR 拷贝、RG8 边缘、RGBA8 权重）、两张小查找表（面积 160×560 RG8、搜索 64×16 R8）和一个 1×1 占位纹理。关闭时不调度三遍绘制或创建新中间纹理；已创建的资源可供后续启用复用。不占用地形或模型管线的采样纹理槽。来源与许可见 `THIRD_PARTY.md`。

### 8.3s 统一超分接口与 AMD FSR 1.0 / FSR 2（TAAU）（默认关）

世界字段 `render.upscale` 接受 `{ mode, quality, render_scale, sharpness, fallback }`，缺省或 `mode: "off"` 时不改变原生渲染路径、不创建超分管线、不分配输出分辨率中间纹理。`mode` 可取 `off | fsr1 | fsr2 | dlss | xess | metalfx`，`quality` 可取 `native (100 %) | ultra_quality (77 %) | quality (67 %) | balanced (59 %) | performance (50 %)`，`render_scale` 可覆盖 `[0.5, 1.0]`，`sharpness` 在 `[0, 1]` 内控制 RCAS 锐化强度。

运行时能力与厂商钩子探测（`Renderer::vendor_upscaler_probes` / `upscaler_capabilities` / `probe_upscaler`）按当前后端、厂商、编译特性与外部 SDK 路径如实报告可用性：纯 WGSL 的 `fsr1`（EASU 12-tap 各向异性 Lanczos2 空间上采样 + RCAS，带可逆感知色调映射）与 `fsr2`（纯 WGSL 时间抗锯齿超分 TAAU：Halton 亚像素抖动、深度与蒙皮运动重投影、YCoCg 3×3 方差裁剪、去遮挡与 RCAS，均运行于 HDR 目标之后、景深与色调映射之前，并与 `render.smaa`、4× MSAA 兼容）在 DX12、Vulkan、Metal 全后端可用；尚未链接外部原生 SDK 或系统框架的 `dlss`、`xess`、`metalfx` 保留独立编译门控特性与钩子接口，明确报告 `Unavailable(reason)`，绝不伪造可用。`fallback` 默认 `strict`（门禁中不可用即显式报错，不静默替换）；交互式场景可显式选择 `fsr2`、`fsr1` 或 `off`，并在 `UpscaleStatus.fallback_reason` 记录原因。源码与 MIT 许可见 `THIRD_PARTY.md`。

## 9 截图完成与诊断

### 9.1 必须跨过的完成边界

一次 capture 的状态依次为 `WaitingForResources → FrameEncoded → Submitted → Mapping → Written` 或 Failed。资源 Ready、场景 generation、要求 revision、相机、viewport、presentation tick、pipeline generation 均满足后才编码。UI 先完成合成，随后 copy final_sdr 到 staging buffer；提交该 command buffer 后启动 map，事件循环或离屏 runner 持续有限 polling。

RGBA8 的无 padding 行长为 `width*4`，copy 行长按 `align_up(width*4,256)` 分配；乘法与总字节数检查溢出和预算。wgpu 的 buffer-texture copy 要求 bytes_per_row 按 256 对齐，`Queue::write_texture` 不受此同一约束。[R-S6] 写 PNG 时逐行去除 padding，尺寸不是 64 的倍数也必须正确。

map 成功后读取范围、复制 CPU 字节、释放 BufferView、unmap，才将 staging buffer 还池。映射 buffer 与 GPU 使用互斥；不得依赖“已经 sleep 100 ms”。[R-S7] Capture 超时报告等待阶段和未满足条件；取消、device loss、target generation 变化必须清理请求，并禁止把旧图写入新请求文件。

### 9.2 证据

每张 capture 至少伴随以下信息：fixture/case ID、commit/lock hash、content/cook hash、frame/tick/revision、scene generation、render profile、execution path、viewport physical size/DPI、相机、device epoch、backend/adapter、shader/layout/pipeline fingerprint、资源 ready 列表、GPU error scopes、图片 sha256。

开发检查可输出 normals、depth、shadow、wireframe 替代几何、bounds、pick proxy 等诊断图。它们是旁路证据，不改变正式捕获结果。GPU depth 调试图应通过可控 shader 映射到颜色再读回，不假设所有后端允许任意原始 depth copy。

## 10 错误定位与缓存

Shader/module/pipeline 建立使用 wgpu 的受检查 API、error scope 和 uncaptured-error 回调；首版不使用 unchecked 或 passthrough shader API。[R-S8] 给资源和 pass 加稳定 label，诊断含 asset/shader path、entry、layout version、profile、device epoch 和 frame ID，方便 Agent 定位到修改点。

CPU pipeline cache key 至少包含 WGSL 源 hash/entry、shader feature、vertex layout、bind layout version、target/depth format、sample count、blend/depth/cull 状态。任何一项改变都失效。设备级 GPU pipeline 对象不跨 device epoch 复用；可选驱动二进制缓存要额外绑定 backend、adapter/driver 和 wgpu 版本，并允许删除缓存重新构建。先实现内存 cache，不把跨设备持久 shader cache 当成首版前置任务。

**DX12 着色器编译器（WARMSTART，实测见 09 §10.3）**：wgpu 30 在 DX12 上把 WGSL 经 naga 转 HLSL，再在创建管线的线程上编译；默认 `Dx12Compiler::Auto` 在 PATH 上找不到 `dxcompiler.dll` 时退回 FXC，用 FXC 编我们的管线每次启动约 100 s。`agf_render::instance` 在 Windows 上改用 DXC，查找顺序：`AGF_DXC_DIR`、可执行文件旁、Windows SDK `bin\<ver>\x64`（≥ 10.0.26100，即 DXC 1.8.2502，wgpu 30 的最低版本；`dxil.dll` 负责签名，其目录放到进程 PATH 最前）。SDK 的 `Redist\D3D\x64` 里是 DXC 10.0.19041，太旧，不用；被 wgpu 拒绝的 DXC 会让 DX12 一个适配器都没有，所以先在临时 instance 上探测，不行就退回 FXC 并打一行日志。可再分发 DXC 的情况见 `THIRD_PARTY.md`。`WGPU_DX12_COMPILER` 或 `agf --dx12-compiler fxc|dxc|auto` 可显式覆盖。所选编译器写进 `agf --build-info` 和报告的 `startup.dx12_shader_compiler`；换编译器属于执行路径变化，像素对比只在同一编译器下成立（等价性实测见 09 §10.3）。wgpu 30 的 `PipelineCache` 只有 Vulkan 实现，DX12 的 `create_pipeline_cache` 是空桩，DXIL→GPU 这一步由驱动自己的着色器缓存负责。GI 烘焙管线（网格地形、分块地形、网格体素化）改为首次使用时才创建（`lazy.rs`），绝大多数世界不开 GI。

资源内存报告区分 CPU bytes、GPU 已申请估算值、池内可复用容量与等待退役容量。后两者不等于泄漏；持续增长到退出才释放也不能因为“有引用计数”便判无泄漏。09 的往返场景和 soak 对比稳定状态容量。

## 11 研发扩展合同

每个实验提交包含假设、影响的 pass/资源、启用条件、同功能同质量的对照、正确性 oracle、预期性能指标、已跑环境、关闭方式。先固定一个可复现的输入，再开发实验；修改基线不能替代解释差异。失败时用 feature/配置关闭即可回到正式路径，业务协议和内容 ID 不变。

优先实验方向可以是 instancing、GPU culling、indirect draw、地形分块、特殊材质与风格化 pass、GPU 社会模拟数据可视化。加入 compute pass 时必须声明读写 buffer、producer/consumer 顺序、结果被哪一帧消费和过载策略。

同进程模拟若与 renderer 共用兼容 wgpu、同一 Device/Queue，可通过明确的 typed buffer/view 和所有权合同减少 CPU 往返；由单一提交协调器安排 compute→render 的顺序。不是把任意 wgpu Buffer 或显卡地址放进 JSON。跨进程、跨 Device、跨 API 不承诺零拷贝，首版 SSE 数据合同保持不变。

## 12 渲染实现检查点

R 编号用于实现级证据，与 09 的 G 编号覆盖关系由验收报告记录。每个用例应有独立的故障样本或明确的解析期望。

| ID | 最小测试 | 必须发现的错误 |
| --- | --- | --- |
| R-001 | 已知清屏色、奇数宽 capture | 未完成 GPU 读取、行 padding 或通道顺序错误 |
| R-002 | CPU offset + GPU sentinel | Rust/WGSL layout、矩阵转置、动态 offset 错误 |
| R-003 | 近远平面与非对称轴标 | 错误深度范围、左右/前后翻转 |
| R-004 | 颜色梯度、0.5 alpha 色块、egui 色块 | 双重 sRGB、alpha premultiply 重复或 UI 路线混用 |
| R-005 | 同位置不同 layer 的 sprites | 不稳定排序或不合法合批重排 |
| R-006 | atlas 非方帧、pivot、翻转、alpha 空洞 | frame/pivot/UV 与点击不一致 |
| R-007 | 同 profile reference/optimized | culling、实例索引或 batching 改变可见结果 |
| R-008 | 金属/粗糙度/法线/AO 独立色卡 | glTF 通道、缺省值、normal basis 误读 |
| R-009 | mask 主 pass 与 shadow | 阈值/alpha 路线不一致，镂空被画实 |
| R-010 | 前后两个透明面与遮挡物 | blend 排序、错误深度写入 |
| R-011 | 两 joint 不对称骨架固定三时刻 | inverse bind、joint 顺序、重复 world 变换错误 |
| R-012 | STEP/LINEAR/CUBICSPLINE 小 clip | 时间边界、四元数与 cubic tangent 缩放错误 |
| R-013 | resize、最小化、恢复、DPI 切换 | 0×0 target、旧 viewport、输入偏移 |
| R-014 | 删除对象并复用 slot | 失效 generation 句柄命中新资源 |
| R-015 | 场景切换中完成旧上传 | 过期资源重新生成到当前场景 |
| R-016 | shader 编译失败后修复 | 半提交 candidate、旧有效画面丢失 |
| R-017 | capture 中取消/注入 device loss | 悬挂 map、复用 staging、伪造成功截图 |
| R-018 | 同资产 100 实例反复进出场景 | 重复纹理、CPU/GPU 容量持续增长 |
| R-019 | CPU pick 隐藏/block/passthrough | 看不见的对象可选、点击穿透规则错误 |
| R-020 | reference profile 与 standard profile | 不支持能力被静默降级、报告 profile 不真实 |

## 13 官方参考

访问日期 2026 年 11 月 21 日。这里的 API 和格式事实与 AGF 的设计公式、限制和默认值分开；后者是本项目需要实现并验证的决策。

- R-S1 [wgpu 30.0.2：后端、深度与 Surface 颜色](https://docs.rs/wgpu/30.0.2/wgpu/)
- R-S2 [W3C WGSL：host-shareable 布局与对齐](https://www.w3.org/TR/WGSL/#alignment-and-size)
- R-S3 [egui-wgpu Renderer：目标格式与提交阶段](https://docs.rs/egui-wgpu/latest/egui_wgpu/struct.Renderer.html)
- R-S4 [Khronos metallic-roughness Schema](https://github.com/KhronosGroup/glTF/blob/main/specification/2.0/schema/material.pbrMetallicRoughness.schema.json)
- R-S5 [Khronos skin Schema](https://github.com/KhronosGroup/glTF/blob/main/specification/2.0/schema/skin.schema.json)
- R-S6 [wgpu COPY_BYTES_PER_ROW_ALIGNMENT](https://docs.rs/wgpu/latest/wgpu/constant.COPY_BYTES_PER_ROW_ALIGNMENT.html)
- R-S7 [wgpu Buffer mapping](https://docs.rs/wgpu/latest/wgpu/struct.Buffer.html)
- R-S8 [wgpu Device 错误处理与 shader 创建](https://docs.rs/wgpu/30.0.2/wgpu/struct.Device.html)

- R-S9 [wgpu CurrentSurfaceTexture：Outdated、Lost 与其他结果](https://docs.rs/wgpu/30.0.2/wgpu/enum.CurrentSurfaceTexture.html)
