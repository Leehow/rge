# 10 机器可读测试合同与示例

## 1 本章的地位和交付范围

本章定义 Agent 与 `agf-testkit` 之间的测试合同，避免测试只能藏在人工操作步骤或 Rust 测试函数中。测试目标、输入、完成屏障、预期值和证据都应有可读取的形式。测试框架消费这些合同，不需要 Agent 临时生成脚本、修改运行中的内存，或猜测什么时候截图。

产品设计版本为 **v0.2**；本章新增格式为 **`agf-test/0.1`**。游戏线协议仍为 `agf/0.1`，内容仍为 `agf-content/0.1`，三者独立演进。

本设计包已经包含并实际验证的是：

- `schemas/agf-test-v0.1.schema.json`：Draft 2020-12 Schema。
- `examples/tests/fixtures/`：11 个待实现 fixture provider 的合同，包含现有源文件引用及 SHA-256。
- `examples/tests/valid/`：10 个 suite，共 13 个 case；另有 1 份明确标记 `not_run` 的报告。
- `examples/tests/baselines/`：1 份 `planned` 图像基线元数据，无伪造截图或批准记录。
- `examples/tests/invalid/`：11 个必须被拒绝的测试合同坏例。
- `tools/validate_test_specs.py`：已经可以运行的规格校验器。

`agf test run`、Rust fixture providers、GPU 离屏渲染、窗口自动化和真正的图像比较器都属于后续实现任务。当前 Python 脚本通过，表示这些文件的结构、引用、hash、屏障声明和报告规则相互一致；**不表示 13 个引擎测试已经运行或通过**。实际报告单独记录 `engine_tests_run=false`、`gpu_tests_run=false` 和已批准图像基线数 0。

测试分层、改动路由、运行预算和发布资格以 [09 测试体系](09-testing.md) 为准；GPU 和捕获语义以 [08 自研渲染器](08-renderer.md) 为准；本章是 JSON 字段及步骤语义的唯一权威。

## 2 文件类型、路径和身份

Schema 接受四种根文档，每一种对象都限制 `additionalProperties:false`。

| `kind` | 作用 | 本包示例 |
|---|---|---|
| `suite` | 执行环境、所需能力、case 与有序步骤 | `examples/tests/valid/02-door-2d.json` |
| `fixture` | 被测试的固定场景或协议事件源及其版本、源文件 | `examples/tests/fixtures/fx.door.json` |
| `capture_baseline` | 图像比较身份、阈值、屏蔽区域、批准状态与来源证据 | `examples/tests/baselines/door-2d-planned.json` |
| `run_report` | 与确切 suite 对应的一次执行结果 | `examples/tests/valid/11-not-run-report.json` |

所有 `path` 均相对于**测试项目根目录**；本包的根目录是同时包含 `schemas/`、`examples/`、`tools/` 的 `AGF_Codex_Kit/`。不相对于 JSON 所在目录，不根据当前进程工作目录猜测。`agf test` 必须从明确的测试项目根启动，当前工作目录即测试根，不扫描父目录。`--suite` 可为相对或绝对路径，但规范化后必须位于这个根内；绝对 suite 路径不改变根。所有示例命令都在本包根目录运行。禁止绝对路径、`..`、反斜杠及符号链接逃逸。

每个 case 的 `fixture` 必须包含 `id`、`path`、`sha256`。hash 为被引用 fixture JSON **原始文件字节**的 SHA-256，表示成 `sha256:` 加 64 个小写十六进制字符。fixture 的每个源文件也独立列出原始字节 hash；换行或空格变化会使 hash 改变，这是有意的。不要通过跨语言浮点 JSON 重序列化计算这些身份。

fixture 声明 `provider`、`provider_version=1`、支持的 mode/profile 和 `implementation_status`。当前所有 fixture 的状态都是 `planned`。实现时必须在 Rust provider registry 中登记相同 provider/version、实际加载并校验源文件；把 JSON 字段改成 `implemented` 不能替代 provider 的存在和执行证据。provider 缺失或尚未交付时，case 是 `blocked`，不能返回一个空场景然后报告通过。

同一 suite 的 case ID 唯一，capture ID 在同一 case 内唯一。suite 的 hash 和路径写入 run report，报告必须枚举其全部 case，不能省略未通过的 case。后来修改 suite 后，旧报告仍然属于旧的 hash；不能把旧报告嫁接到新目标。

## 3 执行环境与能力

`suite.execution` 必须完整声明以下字段。

| 字段 | 语义 |
|---|---|
| `mode` | `cpu_replay`、`offscreen_gpu` 或 `window` |
| `profile` | 游戏表现维度：`2d` 或 `3d` |
| `render_profile` | 固定画质：`reference_v1` 或 `standard_v1`，定义见 08 |
| `execution_path` | 同画质的实现路径：`reference` 或 `optimized` |
| `viewport.width/height` | 真实渲染目标的物理像素尺寸，1–8192 |
| `viewport.scale_factor` | UI 逻辑像素到物理像素的缩放系数 |
| `seed` | 32 位无符号随机种子 |
| `tick_hz` | 虚拟时钟频率；示例统一 60 Hz |

`profile`、`render_profile`、`execution_path` 是三个不同的轴。例如 `3d + reference_v1 + optimized` 表示 3D、参考画质、优化后的批次路径；它应该与 `3d + reference_v1 + reference` 比较。不能将 `reference_v1` 与 `standard_v1` 的不同抗锯齿结果当成优化回归。

所有执行使用注入的虚拟时钟。动画时间只由 `advance_ticks` 前进，不依赖机器运行快慢、系统时间或真实网络延迟。资产读取和 GPU 完成属于异步外部条件，按明确屏障等待；等待期间泵送所需 I/O 与设备事件，但不偷偷推进动画时间。故障和输入在步骤边界进入正式队列。所有计数值使用 JSON 整数 token；`1.0` 不作为整数编码接受。

`requires` 是 suite 和 case 两层能力集合的并集，全部都是该 case 的前置要求。v0.1 的能力名为：

| 能力 | 证明范围 |
|---|---|
| `cpu_core` | 纯数据 reducer、协议和测试驱动可运行 |
| `gpu_render` | 实际 GPU 或明确标识的软件 GPU 可创建、提交和完成渲染；设备类型另记录 |
| `window` | 能创建并接收事件的原生窗口与有效 Surface |
| `capture_rgba8` | 能从真实提交结果读回并编码 RGBA8 PNG |
| `msaa4` | 此画质实际使用的颜色、深度格式及 resolve 组合支持 4x MSAA |
| `input_router` | 注入事件进入正式 UI/地图输入路由 |
| `fault_injection` | fixture 可在指定边界触发已登记故障 |
| `os_ime_manual` | 有人工操作真实操作系统输入法的验收条件 |

`cpu_replay` 不能声明图形捕获或 GPU 屏障；`offscreen_gpu` 和 `window` 必须要求 `gpu_render`；窗口模式另要求 `window`。`standard_v1` 的图形执行必须要求 `msaa4`。能力缺失产生 `blocked` 并写明原因；不能把 `standard_v1` 静默降成 1x MSAA 后沿用原标签。软件 GPU 能验证部分功能，但其设备信息不能伪装为硬件 GPU，也不能满足真机性能与发布平台资格。

## 4 步骤语义与完成屏障

自动 case 的 `steps` 顺序执行。有限步骤集合只表达测试行为，不执行任意代码。没有 shell、eval、任意 HTTP URL、任意 Rust 函数名或脚本注入功能。

| `op` | 完成条件与约束 |
|---|---|
| `load_trace` | 校验 fixture 源文件身份，按原始次序提交其 JSONL 信封；使用正式解码/reducer；不绕过 seq/revision 校验 |
| `await` | 等待指定 barrier；达到 `deadline_ms` 仍不满足则中止本 case，并保存未完成的任务、资产、seq、revision、GPU submission 状态 |
| `advance_ticks` | 恰好推进 `count` 个虚拟 tick，按相同调度边界更新动画与局部表现 |
| `input` | 注入有类型的输入事件，进入正式输入路由；等待该事件的本地处理回执及对应inspect提交后完成，不承诺后端命令已经执行 |
| `inject_fault` | 由匹配的 fixture provider 触发一种故障，等待该故障完成处理并出现恰好一次预期诊断；固定 10 秒上限，记录超时分类 |
| `capture` | 对当前已提交帧发起捕获；在该捕获自己的 GPU copy/map 完成后保存 PNG 和同帧状态，不仅仅返回一个文件名 |
| `assert` | 从本步骤一致的 inspect 快照或已命名 capture 读取实际值；不存在字段、类型不符、未找到 capture 均为失败 |

`await.barrier` 有以下五种形式。

| `kind` | 条件 |
|---|---|
| `stream_seq` | 已**成功应用**的 seq 至少为 `at_least`；收到字节不算完成 |
| `view_revision` | 已原子提交的视图 revision 至少为 `at_least` |
| `assets_ready` | 当前活动内容事务要求的资产完成解码/cook/GPU 上传；已失败的资源不能被占位符掩盖 |
| `scene_ready` | 权威副本、当前场景、所需资产、字体、所需 pipeline、相机和 UI 均已准备；就绪代数可读 |
| `gpu_idle` | driver用当前虚拟tick和已准备场景驱动一次render_once，提交该目标帧并等待完成；依据wgpu通知，不等待未来capture请求来触发帧 |

`scene_ready` 不表示未来任何内容变动都自动完成。切换场景、提交新的资源事务、重建影响当前画面的 pipeline 后，driver 重新检查对应代数。`gpu_idle` 不是永久为真：`input`、`advance_ticks`、`load_trace` 或 `inject_fault` 之后必须重新建立屏障。

**`capture` 前必须有 `scene_ready`，且最后一次可能改动画面的步骤之后必须有 `gpu_idle`。** 规格校验器已拒绝“没有屏障直接截图”的坏例。实际 runner 还必须复核代数、frame ID 和提交状态，防止在复杂异步路径中使用陈旧的就绪标记。门动作示例在revision达到1后重新执行scene_ready，再执行gpu_idle；GPU完成不能替代新资源加载完成。capture的copy/map有独立完成等待，前一gpu_idle不依赖capture才能触发，避免循环等待。

capture 读取 `final_sdr`，即 08 定义的最终 SDR 字节目标，包含此 case 所启用的游戏 UI。其 RGBA8 内容使用 sRGB 编码；读回路径不得再次 gamma 编码。窗口模式与离屏模式共用同一场景和最终合成代码，窗口呈现步骤位于其后；不以桌面截屏作为算法正确性 oracle。

每次 capture 的 `capture.json` 与 `semantic.json` 必须引用同一 `frame_id`、`epoch`（会话或 fixture）、`scene_generation`、应用后的 `seq`/`revision`、content generation、pipeline generation、seed、virtual tick、viewport 和三个执行轴。没有后端的解析色块场景使用明确的本地 fixture epoch、seq=0/revision=0，不能伪造真实会话。capture step 期间固定住这一帧的 render packet 与 inspect 快照；后续网络消息留到下一步。

## 5 输入注入的范围

`input.event` 首版只有以下五类：

- `pointer_click`：`button`、`shift` 和一个 `position`；position 为物理像素或 `object_anchor`。
- `focus_control`：聚焦 `intent_input` 或 `map_view`。
- `text_commit`：向当前焦点控件提交已经完成输入法组合的文本。
- `key`：`Enter`、`Escape` 或物理 `W` 键事件及 Shift 状态。
- `invoke_action`：调用已展示动作的 UI action handler，动作 ID 必须确实来自当前可见动作数据。

`object_anchor` 指 fixture 独立登记的内部测试锚点，不是 prefab 的脚底或地图原点。每个登记包含 object_id、唯一 view_id 和约定的局部点；door_mock 登记 `door-study → view-door`，2D 使用拾取代理中心的局部偏移 `(0,0.6)` 地图单位，3D 使用局部偏移 `(0,1.1,0)`（渲染坐标XYZ、单位为地图单位），经过对象同一朝向变换后定位。测试驱动从当前frame的已注册锚点使用真实相机投影到物理像素，再走与鼠标一致的命中检测和UI捕获。这个点独立于picker算法与其返回值，不能通过扫描附近像素寻找一个会命中的点。

没有注册锚点、同一个object有多个view且没有唯一登记、锚点在屏幕外时明确失败。锚点被UI或其它对象遮挡时，按真实遮挡结果断言；不能直接执行 `selection.insert(object_id)`，也不能返回输入的object_id来冒充命中。

`invoke_action` 证明动作 handler 到协议的连通；它不证明动作按钮在画面上的位置或可点击区域正确。需要验证 UI 命中时，新增使用物理像素 `pointer_click` 的 case，仍走同一输入路由。

`text_commit` 接受完整字符串，保留 Unicode 内容及空白；不执行关键词分类。单独的物理 `W` 键事件不自动生成一个文本字符，文本产生由独立 `text_commit` 表达。自动路由 case 先提交中文文本，再注入物理 W 键，检查地图没有响应，然后用 Enter 提交原始文本。它不能证明拼音组合、候选窗口或剪贴板由 OS 正确实现；这些由 `manual_ime` case 验收。

UI 的自动路由同时观测焦点、地图点击计数、地图实际消费的键事件计数、相机焦点和命令目标。本包文本 case 在 W 事件后推进3个虚拟tick，并断言地图消费键计数仍为0、camera focus仍为 `[6,4,0]`；它验证地图没有因键穿透而移动，不能只以“没有新的map click”作替代。

## 6 稳定 inspect 视图

测试不得引用临时 ECS ID、wgpu handle 地址、HashMap 迭代位置或 GUI 内部控件索引。以下字段由测试接口明确导出；它们是只读状态，不提供修改世界的后门。

| JSON Pointer | 类型及含义 |
|---|---|
| `/semantic/seq`、`/semantic/revision` | 已应用的协议计数 |
| `/semantic/ready` | 同步状态允许发出游戏命令 |
| `/semantic/scene_id` | 当前逻辑场景 ID |
| `/semantic/selection` | 按 object_id 字节序排序、去重后的选中对象数组 |
| `/semantic/visible_object_ids` | 当前已授权可见对象 ID 集合的规范顺序 |
| `/semantic/entities_by_object/<object_id>/state` | 对应逻辑对象的表现状态；同一对象多 view 时必须一致或明确报错，不取任意一个 |
| `/semantic/command_count` | 本 case 中创建的不同 command_id 数量，重复发送同 ID 不重复计数 |
| `/semantic/narration_commit_count` | 不同 message_id 的最终叙事提交数 |
| `/semantic/presentation_effect_count` | 实际触发的非 replay 瞬时效果数 |
| `/input/last_intent_text` | 最后一个 intent 命令的原始文本；没有命令时为 null |
| `/input/map_click_count` | 真正由地图处理的点击计数 |
| `/input/map_key_count` | 真正由地图处理的键事件计数 |
| `/input/map_camera_focus` | 当前相机焦点，按 `[u,v,h]` 返回地图单位坐标 |
| `/input/focus_control` | `intent_input`、`map_view` 或 null |
| `/input/last_command_target_ids` | 最近行动命令的逻辑对象目标数组 |
| `/render/frame_id`、`/render/device_epoch` | 本次运行的帧和设备代数 |
| `/render/pipeline_generation`、`/render/draw_count` | 当前提交路径的 pipeline 代数和实际 draw 调用数 |
| `/render/uncaptured_gpu_error_count` | 没被已声明 scope 捕获的 GPU 错误总数，正常用例必须为 0 |
| `/render/readback/width` | 最近已完成 capture 的真实宽度 |
| `/render/readback/padded_bytes_per_row` | GPU buffer copy 使用的每行跨度 |
| `/render/readback/png_bytes_per_row` | 去除 padding 后编码 PNG 的 RGBA8 原始行字节数 |
| `/assets/active_generation`、`/assets/reload_failures` | 活动资源事务代数与失败计数 |
| `/diagnostics/codes` | 本 case 从开始到当前步骤的结构化诊断码序列 |

JSON Pointer 的转义遵循 RFC 6901：对象 ID 中的 `~` 写为 `~0`，`/` 写为 `~1`。实现需先解 `~1`，再解 `~0`；错误转义如 `~2` 必须拒绝。只读字段使用允许列表；未知路径是合同错误，而不是默认返回 null。[来源：RFC 6901](https://www.rfc-editor.org/rfc/rfc6901)

`entities_by_object` 是测试观测投影，不改变 wire schema 中实体数组和多 view 关系。若后端故意让同一对象的多个 view 表示不同状态，应按需求新增明确聚合观测合同，不能隐藏歧义。协议对象 ID 的稳定性仍由 03 约束。

## 7 断言、数值和图像比较

首版断言集合为：

| `assertion.kind` | 合同 |
|---|---|
| `eq` | 实际值与 `expected` 类型和值一致；数组顺序有定义；不做字符串/数字隐式转换 |
| `approx` | 仅用于数值；`abs(actual-expected) <= abs_tolerance + rel_tolerance * abs(expected)`；NaN/Infinity 一律失败 |
| `contains` | 实际值是数组，必须含有与 `expected` 类型和值相同的元素；不用于字符串模糊匹配 |
| `pixel_rgba8` | 从已完成 capture 的物理像素读取 RGBA8，四通道逐一满足绝对误差上限 |
| `image_diff` | 依据已批准 baseline 的比较设置，输出实际图、参考图、差异图与区域统计 |

等值断言允许 scalar 或 scalar 数组；首版不加入任意对象递归比较表达式、正则脚本、SQL 查询或 JavaScript 条件。需要更多状态时新增稳定 inspect 字段并提供正反例，不让测试依赖内部布局。

### 7.1 解析色块

`linear_gray_patch` 走 2D 或直接 SDR 转换输入路径，关闭 UI、光照、曝光变化和色调映射，线性亮度 0.5 经 sRGB 编码后约为 188。`alpha_overlap_patch` 采用不透明蓝背景和 alpha=0.5 的红色前景，预乘混合得到线性 `(0.5,0,0.5,1)`，期望约 `(188,0,188,255)`。这两个期望由标准转换关系推导，不能从当前 shader 截一张图作为自己的真值。

3D 画质若使用固定 tone mapping，其场景线性亮度必须先经过该曲线；不能拿 3D 亮度 0.5 无条件套用 188。这里的 fixture 明确绕开那一步，以单独定位 SDR 编码与 alpha 合成。[来源：W3C sRGB 转换参考](https://www.w3.org/TR/css-color-4/#color-conversion-code)

色块样本远离边界，首版每通道允许 ±1 的量化误差。测试失败时检查：是否漏编码或重复编码、纹理采样色彩空间、alpha 是否重复预乘、是否意外启用了 tone mapping。不要自动将阈值扩大到容纳 128 与 188 的差异。

### 7.2 257 像素捕获

RGBA8 宽度为 257 时，紧凑行字节数为 `257*4=1028`；使用 256 字节对齐的 buffer-texture copy 时，行跨度为 1280。编码 PNG 前应逐行只取前 1028 字节，不包含后续 padding。此 case 刻意使用非 64 倍数宽度，避免“只用 1920 宽截图”掩盖常见错误。[来源：wgpu COPY_BYTES_PER_ROW_ALIGNMENT](https://docs.rs/wgpu/latest/wgpu/constant.COPY_BYTES_PER_ROW_ALIGNMENT.html)

这里验证的是 buffer copy/readback；不能把这一规则错误套到具有不同限制的 `Queue::write_texture` 上传路径。

### 7.3 基线身份与比较

baseline 稳定 key 为 `case_id + profile + render_profile + platform_class + viewport`。它没有把 engine commit、content hash、shader hash 塞进 key；这些字段属于来源证据和缓存失效依据。每改一次 shader 就换一把“没有旧基线”的 key，会绕开回归检测。

`produced_by_execution_path` 记录基线由 reference 还是 optimized 生成，但算法差分应在相同画质下进行；对 optimized 的正确性比较可以引用 reference 产生的基线。平台资格类的拆分见 09；不能把某台机器的一张图当成所有 GPU 的逐像素真值。

比较在 PNG 解码后的 sRGB8 值上进行，不比较 PNG 文件压缩字节。v0.1 `comparison` 定义：未遮罩像素的四通道归一化值用于 RMSE；若某像素任一通道的绝对差大于 `outlier_channel_delta`，该像素计入 outlier；outlier fraction 的分母是未遮罩像素数。RMSE 和 outlier fraction 必须同时不超限。alpha 不是可以默认忽略的通道。

默认示例的 RMSE≤0.01、outlier fraction≤0.005、channel delta=8 只是基线的初始候选值，需要针对固定 fixture 和真实平台校准、冻结并审核；它们不是证明任何画面正确的通用阈值。遮罩必须有矩形边界、原因和负责人，且不能超出图像。面积限制、禁止遮住交互目标及基线批准流程以 09 为准。

`approval_status=planned` 的元数据不能被 `image_diff` 当作已批准基线使用。规格校验可以允许其存在；真正运行比较时必须 `blocked`，直到捕获、审阅并正式批准。当前包的 planned 基线没有图片路径、图片 hash 或批准记录。

## 8 故障注入与诊断合同

首版 fault ID 有且只有四种。故障只在测试构建的 fixture registry 可用，玩家运行时不接受后端传来的这些指令。

| fault | provider | 恰好一次的预期诊断 | 必须保留的事实 |
|---|---|---|---|
| `invalid_patch_unknown_remove` | `atomic_bad_patch` | `UNKNOWN_VIEW_ENTITY` | 前面有效 op 也不得提交；门仍 closed，revision 保持 0，进入重同步 |
| `transport_disconnect_duplicate_replay` | `reconnect_duplicate` | `TRANSPORT_DISCONNECTED` | 不重复日志和瞬时效果；收到新的 live sync_complete 后才恢复 Ready |
| `asset_reload_invalid` | `asset_reload_invalid` | `ASSET_RELOAD_FAILED` | active generation 保持上一有效值，错误候选不能部分替换画面 |
| `shader_bad_binding` | `shader_bad_binding` | `SHADER_VALIDATION_FAILED` | 错误在 scope 中捕获；保留上一 pipeline generation；未捕获 GPU 错误为 0 |

`inject_fault.expected_diagnostic` 必须与该 fault 固定映射一致，且后续步骤显式断言 diagnostic 出现。runner 记录触发位置、candidate generation、错误 scope 和对应 case。出现预期诊断不意味着其它错误被许可；其余 GPU validation error、panic、非预期日志级 error 仍使 case 失败。

`inject_fault` 的完成点是故障已被正式执行路径处理，并产生相应状态及诊断。不能在发出损坏消息后立即读取旧状态得出“事务正确”的假结论。若已具备 provider 和设备，但代码路径在 10 秒上限内不完成，应记 `failed` 并保存因果链；只有前置能力缺失才用 `blocked`。

重连 fixture 的实际事件序列是：先处理现有 happy trace 至 seq=7/revision=2，故障触发断线，重放 seq=3..7（`delivery=replay`），最后发新的 live sync_complete seq=8。已有 seq 一律去重，瞬时效果总计仍为 1。进一步覆盖“断在 patch 的半个 UTF-8 字符处”“旧 sync_complete 位于重放尾部”等网络故障，按 09 加入额外 provider，而不是修改此固定案例的事件含义。

## 9 Fixture provider 的具体落地要求

同一 fixture 的场景控制和断言 oracle 分开实现。provider 负责给出输入，不允许读取当前渲染结果再倒推断言期望。以下是首版 provider version 1 的固定内容；新增变体另起 provider version 或 fixture ID。

| provider | 需要实现的固定行为 |
|---|---|
| `trace_happy_path` | 加载现有 7 行 trace，终点 seq=7/revision=2，门 open；不创建 GPU |
| `door_mock` | 使用现有项目、prefab、snapshot 和 sync_complete；收到 `door.open` 后才发布开门 patch；记录原始 intent 及 command targets；不能在客户端点击时直接改变门 |
| `overlap_pick` | 2D 正交、640×480、每地图单位 64 像素、焦点地图原点；两个 2×2 map-unit 的居中方块完全重叠；back layer=0、front layer=1；均 target，中心点击命中 `obj-front` |
| `occlusion_pick` | 3D 单位1米，camera eye=(0,1,6)、focus=(0,1,0)、Y up、FOV=π/3、near=0.1、far=100；尺寸(2,2,1)的前方 box 中心(0,1,2)且 behavior=block，后方同尺寸中心(0,1,0)且 behavior=target；中心点击 selection 为空 |
| `linear_gray_patch` | 整幅填充线性灰0.5，2D SDR合成路径，无UI；中心解析色值及宽257 readback检查 |
| `alpha_overlap_patch` | 同上但用蓝底+半透明红覆盖；前景的输入颜色为非预乘 RGBA，渲染路径只预乘一次 |
| `atomic_bad_patch` | 初始化到 seq=2/revision=0；使用已有坏例构造整个失败事务；没有半更新 |
| `reconnect_duplicate` | 采用第8节精确事件序列；传输故障必须经过连接状态机 |
| `asset_reload_invalid` | 有效内容事务设为 generation=1；下一候选在准备阶段失败；正式画面继续引用 generation=1 |
| `shader_bad_binding` | 已有效 sprite pipeline generation=1；尝试不匹配绑定的候选 pipeline；错误 scope 消费后只产生声明的结构化诊断 |
| `manual_ime` | 有真实窗口、已登记并有许可记录的 CJK 字体、地图和原生输入框；操作系统输入法由人操作 |

procedural fixture 的固定几何常量位于 provider version 1 的测试代码及本合同中，不能从生产场景 loader 的当前结果“生成预期”。发生不可兼容变化时修改 version 和 hash、说明原因，并检查是否只是在适配错误实现。

旧内容示例的 `ui.font_asset_ids` 当前为空，按05使用客户端分发的默认 CJK 字体。`door_mock` 窗口和 `manual_ime` provider 可以复用该字体，但报告仍需记录实际加载的字体来源、许可证与 hash。只有默认和显式配置字体均不可用时，才按缺能力或内容加载错误处理；不能用缺字方框截图充数。

## 10 结果状态、聚合与退出码

run report 记录 `suite_id`、`suite_path`、`suite_sha256`、三个执行轴、实际环境、每个 case 的 required 标志、状态、执行断言数和 artifact hash。case 名单必须与引用 suite 完全一致。自动通过的 case 必须执行至少 suite 声明的全部断言数量，并提供实际证据；人工通过必须附 reviewer 记录。

| 状态 | 含义 |
|---|---|
| `passed` | 已真正执行，并满足全部断言或人工清单 |
| `failed` | 条件具备且已执行，结果违反合同，包括超时、GPU错误、断言差异 |
| `blocked` | 缺必要能力、provider、设备或已批准基线，无法完成验证 |
| `skipped` | 非必需 case 因预先批准的原因不执行，必须有 review record；必需 case 不能 skipped |
| `not_run` | 尚未开始执行；设计包样例使用此状态 |

suite `passed` 要求所有必需 case 均 `passed`；其余只允许 `passed` 或有批准记录的非必需 `skipped`。任意真实失败使 suite `failed`；存在未解决的 blocked 或部分未执行使 suite `blocked`；全部未执行时为 `not_run`。不能通过去掉 GPU case、把 required 改 false 或过滤结果来让同一 suite 变绿。

`engine_executed=false` 的 report 中不能有任何 passed case。GPU通过报告必须给出 OS、真实设备、图形 backend 与实现 commit；驱动信息尽力读取，API确实不可得时允许 `driver=null`，但必须提供非空 `driver_unavailable_reason`，不能捏造版本；还要满足所需 capabilities。声称用了窗口但实际只有软件离屏适配器，是报告错误。

CLI 保持 [05 Agent 工具](05-agent-tooling.md) 的退出码，不创建另一套：0 成功；2 参数/Schema；3 缺文件或依赖；4 后端连接/同步；5 GPU/图形/窗口；6 hash 冲突；7 测试或性能断言失败；8 内部错误。单个 case 的 blocked 原因决定对应非零码；同一批有多个失败时，先将完整 report 写盘，再返回具有明确优先级的码：内部错误8→已执行断言失败7→hash6→图形5→连接4→文件3→参数2。报告才是每个 case 的最终说明，不能只看一个汇总退出码。

## 11 CLI 与证据目录合同

以下命令是实施阶段必须提供的接口，当前设计包没有声称它们已存在：

```bash
agf test plan --changed-files reports/changed-files.txt --json
agf test run --suite examples/tests/valid/06-color-readback.json --out reports/color-readback --json
agf test replay --bundle reports/failure-001 --out reports/replay-001 --json
agf test baseline propose --run reports/color-readback --out reports/proposal-001 --json
agf test baseline accept --proposal reports/proposal-001/proposal.json --review-record reports/review-001.json --json
```

`--changed-files` 为仓库相对路径的 UTF-8 一行一条清单，包含新增、删除以及 rename 两侧路径。plan 应输出所选 case、依赖原因、估算时间、执行模式和缺失能力，不立即改动基线。新增未知目录、Schema、依赖锁文件或测试路由表变化必须走 09 的保守升级规则。

`--out` 是一次运行的独立证据包目录，至少有 `run.json`、`environment.json`、`steps.jsonl`、`diagnostics.jsonl`。需要可重放时，在包内按原测试根相对结构镜像复制引用输入，例如 `examples/tests/valid/...`、fixture及源文件；run.json中的suite/fixture引用指向这些副本，capture等artifact路径相对于包根。不要递归复制主run.json自身或整个reports目录。只有元数据而没有必需输入字节的目录必须标记为 metadata-only，不能称为可重放bundle。图形 case 另保存 `captures/<capture_id>.png`、`captures/<capture_id>.json` 和同帧 semantic snapshot；失败时保存 diff、消息 trace、输入事件、虚拟时钟、随机种子、资源/pipeline 代数与最小复现入口。

replay 将 bundle 作为独立解析根，不依赖原始工作目录；必须先核对 bundle 的 source hashes、工具版本和能力；不能静默使用工作区“看起来相同”的新文件。缺少 GPU 的机器仍可重放语义部分，但其图形部分保持 blocked。最小化操作应保留导致故障的协议因果前提，不允许删除 snapshot、seq关联或错误的上下文之后产生一个不同故障，再声称原问题已复现。

baseline propose 只生成审阅候选及对比证据；accept 必须引用明确的 review record 并保留原基线版本。新图不覆盖旧图后再让测试发现“它们相同”。测试框架不应为了自动修复CI而自行接受本次失败截图。`planned` fixture 不得出现在 passed case 中；仅将 implementation_status 改写为 implemented 仍不足以通过实际 runner 的 provider registry 检查。

## 12 当前规格验证与下一步实施

在本包根目录执行以下命令即可复核已交付的规格文件：

```bash
python3 tools/validate_contract.py
python3 tools/validate_test_specs.py
```

第一个命令校验既有 wire/content 合同、正反例和参考 trace；第二个命令检查新增测试 Schema、11 个 fixture 的真实引用/hash、10 个 suite 的 13 个 case、planned baseline、未执行报告，以及 11 个坏例。第二个报告写入 `examples/tests/SPEC_VALIDATION_REPORT.json`。

11 个坏例分别证明：错误 JSON Pointer 被拒绝、未知可执行 step 被拒绝、缺就绪屏障的截图被拒绝、fixture hash 错误被拒绝、GPU模式漏能力声明被拒绝、必需case blocked却汇总passed被拒绝、没有图片与审核记录的approved基线被拒绝、重复case ID被拒绝、planned provider却报告passed被拒绝、执行断言数少于suite声明却报告passed被拒绝。

这些检查可立即减少 Codex 从错误规格出发实现的概率。真正实现 runner 时，应先让“故意错误的渲染/故意丢失的对象/故意重复的命令”导致相应测试失败，再连接生产路径；只有 checker 能识别目标故障，测试通过才有含义。09 中的故障探针与基线审阅仍是必需门槛。

来源核对日期：2026-11-21。外部来源仅用于 JSON Pointer、sRGB 转换与 wgpu copy 对齐事实；case IDs、字段、阈值、状态机及运行流程是本项目设计决定，不能被误读成相关库自带的功能。

附加编码坏例将 deadline_ms 写成 10000.0，规格校验器按 AGF 的整数 token 合同拒绝；这一限制只作用于 Schema 中的 integer 字段，不会把浮点期望值或一般 number 字段一并禁止。
