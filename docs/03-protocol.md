# 后端协议与会话同步规格

本章沿用 `agf/0.1` wire 合同。设计 v0.2 更换客户端渲染实现，不更改后端消息格式；测试注入与渲染诊断属于开发工具，不能混入后端权威状态。
本文定义 `agf/0.1` 的后端接入契约。它是待实施规格，不代表已有引擎或现有 TRPG 仓库已经提供这些接口。实现者必须先检查实际后端代码，再编写适配器；不得根据项目名称猜测现有路由、数据库结构或事件格式。

文中的“必须”是协议 0.1 的验收条件，“建议”是可以记录理由后调整的工程默认值。具体字段的机器验证以本交付包的 JSON Schema 为准；出现不一致时先修正文档、Schema 和样例，使三者一致，再开始实现。

## 1 协议的范围与权威边界

AGF 接收某位玩家当前可以看到的世界投影，并发送玩家意图。协议不传输完整规则世界，不运行骰子、战斗、经济、任务、导演或大模型推理规则。

| 参与者 | 负责的内容 |
| --- | --- |
| 游戏规则后端 | 游戏事实、行动合法性、身份与控制权、持久存档、规则副作用 |
| 后端适配器 | 将规则世界转换为当前玩家可见的 View；生成稳定对象引用、动作描述、增量、结果和叙事 |
| AGF 核心 | 验证协议、维护 View、管理连接与命令状态、把已验证变化交给表现系统 |
| AGF 客户端 | 地图绘制、相机、选择、拾取、界面、动画、特效、临时叙事文本 |
| 开发 CLI | 构建和验证项目、离线场景修改、开发诊断、截图及测试 |

后端接入的含义是实现本契约或编写适配器，不是把任意后端地址填入配置便可自动运行。

开发 CLI 不能成为游戏规则后门。它可以修改开发项目文件；连接游戏会话时，玩家行为仍须走经过授权的 commands 接口。改变相机和选中对象是本地表现操作，改变生命值、物品归属或行动结果是后端操作。

v0.1 只有一种线上传输：HTTP POST 命令，加 SSE 服务端消息流。一个 session 同时只有一个活动 scene、一个玩家可见 View 和一条活动 SSE 连接。不同时实施 WebSocket、gRPC、共享内存或通用动态插件 ABI。

## 2 标识符与版本

| 字段 | 类型 | 定义 |
| --- | --- | --- |
| protocol | 固定字符串 | v0.1 为 `agf/0.1`，不能用客户端软件版本代替 |
| client_id | 字符串 | 客户端实例标识；一次运行及其重连期间保持稳定，不是身份凭证 |
| session_id | 字符串 | 服务端创建的已授权会话标识，绑定游戏及已验证参与者 |
| epoch | UUID 字符串 | 当前投影视图流的世代；隔离旧世界或旧权限上下文的消息 |
| seq | JSON 安全整数 | 同一 session、同一 epoch 中的服务端消息序号，第一条为 1 |
| revision | JSON 安全整数 | View 的版本，初始为 0，只有提交状态变化才增加 |
| command_id | Id 字符串 | 一次玩家意图的稳定标识；客户端建议生成 UUID，查询和重试不得换 ID |
| entity.id | 字符串 | AGF View 中的可视对象 ID，与渲染器内部实体句柄无关 |
| entity.object_id | 可选字符串 | 后端给出的逻辑对象引用；多个可视对象可以指向同一逻辑对象 |

JSON 安全整数范围固定为 `0..=9007199254740991`。Rust 使用受约束的 `u64` newtype，反序列化和构造时都验证范围；禁止负数、小数、越界数值以及先转 `f64` 再转整数。`seq` 的下限为 1。

`seq`、`revision`、`base_revision`、`observed_revision`、`after_revision`、非 null 的 `applied_revision` 和 `chunk_index` 必须使用普通十进制整数字面量，不能出现小数点或指数记法。例如 `1` 合法，`1.0`、`1e0` 即使数学上等于整数也必须拒绝，返回 `COUNTER_INTEGER_ENCODING`。`chunk_index` 仍遵守其自身的 0 至 4095 上限。JSON Schema 的 integer 判断不足以独立执行这一词法限制；线上编解码必须通过 Serde 的整数反序列化或专门 codec 检查原始数字表示，不能先经 f64 或会规范化数字的通用解析器丢失字面量信息。对应 negative fixture `counter-float-lexeme` 和 `after-revision-float` 必须被拒绝。词法检查只针对这些协议结构位置；业务 args 可以合法使用 revision 等同名字符串键，不得全局递归按键名误判。

本协议选择安全整数以简化跨语言样例，并不允许无界 `u64` 数值直接进入 JSON。任一计数即将耗尽时，在旧范围内发送重同步通知，建立新 epoch，再从 snapshot 的 seq=1、revision=0 开始。除 epoch 之外的通用 Id 长度为 1 至 128 字符，并遵守 Schema 的字符范围；UUID 是新操作 ID 的生成建议，不是通用 Id 的唯一合法形式。

epoch 在后端重启、载入另一世界、玩家可见权限的根上下文改变或计数耗尽时更换。普通断线重连和同一世界的完整快照恢复通常保留 epoch。切换本地 2D/3D profile 不改变 epoch 或 revision。

客户端不能依赖 seq 与 revision 相等：一条动画、结果、流式文本或会话通知会增加 seq，但不会增加 revision。后端模拟 tick 可以作为扩展信息传入，不能替代上述任何计数。

## 3 会话握手与 HTTP 接口

| 方法与路径 | 用途 | 关键行为 |
| --- | --- | --- |
| `POST /v0/sessions` | 建立会话 | 验证身份，选择协议和能力，返回 session_id、epoch 及连接限制 |
| `GET /v0/sessions/{id}/events` | SSE 消息流 | 首次连接发 snapshot；重连按 Last-Event-ID 恢复 |
| `GET /v0/sessions/{id}/events?mode=snapshot` | 强制完整同步 | 在一致性屏障上取得当前快照，再接实时消息 |
| `POST /v0/sessions/{id}/commands` | 提交动作或自由文本 | 返回接受回执；游戏行为结果通过 command.result 返回 |
| `GET /v0/sessions/{id}/commands/{command_id}` | 查询操作状态 | 解决提交响应丢失和重连后的不确定性 |

握手请求 type 为 `session.request`，提交 `client_id`、`protocols:["agf/0.1"]`、`client:{name,version}`、`project_id`、`content_hash` 和 `capabilities`。v0.1 只接受一个已知协议，不必提前实现复杂版本协商。project_id 标识使用的内容项目；具体游戏世界与玩家身份由宿主后端的认证和路由上下文确定，不能只凭客户端填写的项目名授权。

握手返回 type 为 `session.accepted`，包括 protocol、session_id、epoch、content_hash、capabilities、controlled_actor_ids、heartbeat_ms 和 limits。content_hash 必须与当前项目包一致；不一致时拒绝进入 Ready，并报告内容版本不匹配，不能默默用另一套 prefab 继续运行。哈希计算规则见资产与项目打包规格。客户端不能凭自己声明的能力推断服务器支持；controlled_actor_ids 是当前控制集合提示，后端每次执行仍重新验证。

会话必须绑定已验证身份及可访问的游戏。原型本机模式可使用随机生成的本地凭据，并只监听回环地址；该模式须在配置中明确标识为本机开发模式。远程服务的认证由宿主后端负责，AGF 不另外创造一套账号系统。凭据不能放入 URL、录制文件或普通日志。

客户端请求中的 `session_id` 必须与 URL 及凭据对应。`client_id`、`actor_ids`、`object_id` 或任意自报 player 字段都不能取代身份认证。

HTTP 接受回执只代表命令已经被接收和登记，不代表后端游戏行为成功。后端不能为了等待长时间模型输出而一直不返回接受回执；慢任务继续通过 SSE 返回结果和叙事。

建议的 HTTP 状态分类：

| 状态 | 使用场景 |
| --- | --- |
| 201 | 新 session 建立 |
| 202 | 新命令已登记，正在处理 |
| 200 | 查询、重复命令的已有回执或已有结果 |
| 400 | 消息结构、参数类型或协议字段非法 |
| 401 / 403 | 未认证或无权访问，不应无限重试 |
| 409 | command_id 被用于不同操作、epoch 过期或明确的前提冲突 |
| 410 | session 已失效，需重新握手 |
| 413 | 消息超过大小限制 |
| 429 | 请求超过服务端明确的速率或并发限制 |
| 503 | 暂时不能接收新请求，应按服务端提示退避 |

门已锁住、行动失败或骰子检定失败属于规则结果，应通过 `command.result` 表达，不应一律伪装成网络故障。

## 4 服务端消息信封

所有有序服务端消息使用同一信封：

| 字段 | 必须 | 说明 |
| --- | --- | --- |
| protocol | 是 | `agf/0.1` |
| session_id | 是 | 当前已授权会话 |
| epoch | 是 | 当前流世代 |
| seq | 是 | 本消息在此流中的顺序 |
| delivery | 是 | `live` 或 `replay`；仅标识本次发送是否为保留消息补发 |
| type | 是 | 下表六类消息之一 |
| payload | 是 | 与 type 匹配的有类型消息体 |

| type | 消息体职责 | 是否改变 revision |
| --- | --- | --- |
| view.snapshot | 完整替换可见状态，含 `{revision, view}` | 建立或恢复指定 revision |
| view.patch | 原子更新，含 `{base_revision, revision, ops}` | 是，恰好增加 1 |
| presentation | 动画、镜头、音效、浮动提示等一次性表现 | 否 |
| command.result | 某个 command_id 的成功、拒绝或执行失败结果 | 否 |
| narration.delta | 流式文本的临时增量 | 否 |
| session.notice | 同步完成、需要重同步、进度和可恢复通知 | 否 |

`delivery` 是传输元数据。重发同一消息时 seq 和 payload 保持不变，只将 delivery 标成 replay；重复检测依赖消息身份，不比较整个线上包的原始字节。live 表示当前发送，并不授权跳过 seq 或 revision 检查。

核心消息种类未知、字段不符合 Schema 或协议版本不匹配时，客户端应报告结构化协议错误并停止继续应用。v0.1 的 session.notice.code 也按 Schema 中的枚举严格验证，不静默接收未知代码。已知通知只执行它规定的连接或提示行为，不得自行改写 View。扩展只能通过明确的新规格或已协商能力加入，不能把忽略任意未知字段当作兼容机制。

SSE 编码使用 `text/event-stream` 和 UTF-8。每条完整消息的 `id` 为 `epoch:seq`；`data` 为上述 JSON 信封，SSE 的 `event` 固定为 `agf`；具体业务类型只读取 JSON 信封的 type。心跳使用不含业务 data 的 SSE 注释。客户端以完整消息为单位解析，不能把一次网络读取等同于一条消息。

## 5 View 数据模型

完整快照的形状固定为：

```text
view.snapshot.payload
  revision
  view
    scene_id
    entities
    ui
    visibility
    overlays
```

每个 ViewEntity 包含：

| 字段 | 用途 |
| --- | --- |
| id | View 内唯一、稳定的可视对象身份 |
| object_id | 可选后端逻辑对象引用；pickable=true 时必须存在 |
| prefab | 项目资产清单中已声明的 prefab 标识，不是任意磁盘路径或下载地址 |
| pose | `{u, v, h, yaw_rad}` 规范位置与旋转 |
| state | 预声明视觉状态的 Id 字符串，例如 default 或 opened；不得复制完整规则对象 |
| label | 可选玩家可见名称 |
| pickable | 是否参加视觉拾取；不是规则授权标志 |
| actions | 后端当前声明的快捷动作描述 |

`object_id` 与 `id` 不可混淆。地图游戏拾取首先获得 entity.id，再读取 object_id。v0.1 中 pickable=true 必须有 object_id；没有逻辑引用的装饰对象仅显示，不参与玩家游戏目标拾取。开发工具的资产检查可使用视觉 ID，但不能据此绕过后端。向规则后端发送目标时使用后端认可的对象引用，不能把内部场景句柄数值、数组索引或本地碰撞体句柄当成业务目标。

同一个逻辑对象可以对应多个可视对象，例如城镇的建筑、名称标签和旗帜。反过来，大量后台人口也可以只对应一个聚合图标，协议不要求每个规则对象都创建可视实体。

`ui` 包含 log、inspection、inventory、actions、status_text 和 input_enabled；它是数据视图，不是任意可执行组件树。log 最多保留当前窗口的 200 条记录，完整历史属于后端存储。`visibility` 是 all 或有限 grid 模式；`overlays` 是路径线、范围、标记等表现辅助。不能把客户端任意执行的代码塞入这些字段。

grid 模式的单元索引采用行优先 `index=row*width+column`，每个索引必须小于 width*height，visible_cells 必须是 explored_cells 的子集。实体 ID、overlay ID 及日志 message_id 在对应集合中唯一。以上是 Schema 类型验证之外必须实施的语义校验。

## 6 坐标与场景替换

规范坐标使用地图空间 `{u,v,h}`：u 向右或东，v 向下或南，h 是高度。SceneDefinition 声明 `meters_per_map_unit`。

- 3D 世界映射为 `(x,y,z)=(u,h,v)*meters_per_map_unit`。
- 2D 世界 XY 映射为 `(u,-v)*pixels_per_map_unit`。
- 2D 绘制排序、图层和脚点排序独立于逻辑高度。
- `yaw_rad` 是绕 3D +Y 轴的右手弧度旋转；模型根朝向由 prefab 配置补偿。
- 矩形格中心包含 Scene.grid.origin：`u=grid.origin.u+(column+0.5)*cell_size`，`v=grid.origin.v+(row+0.5)*cell_size`。不能假定所有地图原点都是零。

前端只把拾取结果转换成地图目标或逻辑对象引用。是否能移动、距离如何计算、路径是否通行、是否消耗行动点，都由后端决定。前端可以显示后端给出的路径或范围 overlay。

当前 scene_id 改变时，必须通过完整 snapshot 原子替换场景状态，并清除旧场景选择、拾取缓存、局部详情、临时动画和叙事缓冲。若服务端需要主动切换场景，应先发 `session.notice` 的重同步通知，使客户端进入 Synchronizing，再进行新快照同步。不能把不同场景的实体 patch 混在同一个未切换的 View 中。

## 7 Patch 原子性

v0.1 仅使用这些有类型操作：

| 操作 | 语义 |
| --- | --- |
| entity.upsert | 按 id 新建或用完整记录替换 ViewEntity |
| entity.remove | 按 id 删除 ViewEntity |
| ui.replace | 完整替换当前 UI 数据 |
| visibility.replace | 完整替换当前可见性数据 |
| overlay.upsert | 按稳定 ID 新建或替换覆盖层 |
| overlay.remove | 按 ID 删除覆盖层 |

操作字段的精确名称以 Schema 为准。entity.remove 删除未知 ID 时返回 UNKNOWN_VIEW_ENTITY，overlay.remove 删除未知 ID 同样属于引用错误；整批拒绝并重同步，不静默按无操作处理。已经收到过的整条消息在 seq 层去重，因此操作层不需要用重复删除掩盖状态不一致。一次 patch 内操作按数组顺序执行，最终状态必须满足全部不变量。

提交算法：

1. 验证信封、消息大小、操作数量和字段类型。
2. 确认 `base_revision == current_revision`，且 `revision == base_revision + 1`。
3. 在暂存状态或等效事务性变更集合中按顺序执行全部 ops。
4. 检查最终对象 ID、引用、场景归属、数值范围和各模块不变量。
5. 一次性提交最终状态和新 revision，再通知渲染映射与 UI。
6. 任一步失败都保持旧状态、旧 revision，报告错误并请求完整同步。

不允许前半批对象已经出现在画面上，后半批失败后又留下混合状态。实现不必每次复制整张大地图，但对外语义必须等同于整批事务。

资产尚未加载或加载失败，不等同于协议无效。有效 prefab 引用在加载期间显示可拾取占位物；资源错误由资产诊断报告，不能让权威逻辑对象凭空消失。未在项目清单声明的 prefab 则是明确的数据校验错误。

## 8 玩家命令与动作描述

客户端命令包含以下字段：

| 字段 | 定义 |
| --- | --- |
| protocol | `agf/0.1` |
| type | `player.command` |
| session_id | 当前会话，与路由和认证一致 |
| epoch | 玩家发起意图时所在的视图世代 |
| command_id | 本次意图的稳定 Id，建议生成 UUID |
| observed_revision | 玩家发起意图时已经应用的 View 版本 |
| actor_ids | 请求执行行为的后端主体引用，可为空，所有控制权由后端验证 |
| input | action 或 intent 二选一的有类型结构 |

action 的结构为 `{kind:'action', action_id, targets, args}`。动作来自后端当前声明的 ActionDescriptor，包含 action_id、label、target_kind、enabled、可选 disabled_reason 和 fields。fields 使用 key、label、value_type、required，以及适用的 options、minimum、maximum、default；基础类型限定为 string、integer、number、boolean、enum。args 是最多 32 个标量字段的对象；后端必须再次检查参数类型、必填项、范围和枚举取值，不实现任意 JSON Schema 到通用 UI 的映射系统。

targets 元素只有两种：`{kind:'object',object_id}` 或 `{kind:'point',scene_id,position:{u,v,h}}`。target_kind=none 要求无目标，object 要求一个对象目标，point 要求一个地图点目标，selection 要求一个或多个不同的对象目标。对象引用不能用裸字符串目标或 ViewEntity.id 混代。

intent 的结构为 `{kind:'intent', text, context:{selected_object_ids, point?}}`；可选 point 为 `{scene_id,position:{u,v,h}}`。自然语言是正式输入，鼠标选择和地图位置提供上下文。前端不能用硬编码关键字表替代后端意图理解，也不能强制用户先选择有限动作菜单。

`observed_revision` 说明玩家观察到了哪个状态，不意味着任意世界变化都会使操作无效。后端应重验证目标存在性、主体控制权、动作前提及参数。若相关前提已失效，返回具体的拒绝理由或 `STALE_VIEW`；如果变化与本动作无关，可以正常执行。对于确实依赖精确快照的操作，后端可以明确要求重新确认。

客户端可立即显示鼠标选择、等待指示和操作排队状态。它不能提前把扣血、开门、移动完成、物品消耗等规则结果写入权威 View。

### 8.1 战术交互扩展（`agf-interaction/0.1`，增量、可选字段）

版本说明：wire 仍为 `agf/0.1`；以下字段全部可选、只增不改，旧后端不发送、旧客户端忽略即可。能力名 `agf-interaction/0.1`，语义见 docs/research/interaction-contract.md。

快照（`view`）新增：

| 字段 | 形状 | 含义 |
| --- | --- | --- |
| `view.interaction` | `{mode, allow_switch?, party[], turn_mode?}` | 交互模式（`tactical_click` / `third_person`）与可控角色列表（契约中的 `party[]`，即头像栏顺序和 1..N 热键） |
| `view.turn` | `{mode, active_actor?, movement_budget_m?, round?}` | 回合模式、当前行动者、本回合剩余移动距离；全部由后端决定，引擎只显示 |
| `entities[].interactable` | `{verbs[], facts[]?, hostile?}` | 目标提供的动词（第一个是左键默认动作）与悬停提示短事实 |
| `entities[].actions[].tactical` | `{name?, icon?, range_m?, target, area?, cost?, anim?, sound?, effect_hook?, verbs[]?}` | 动作的战术表现：`target` 为 `single`/`self`/`ground_point`/`cone`/`circle`；射程环、范围模板、动画与音效钩子；`cost.available` 与 `disabled_reason` 由后端给出，引擎不计算可用性或效果 |

命令新增 `input.kind = "move"`：`{kind:"move", path:[MapPosition...], gait:"walk"|"run"}`，`actor_ids` 为移动的角色。后端接受、裁剪（如回合制移动预算）或拒绝；裁剪结果由 `command.result` 的 message 与随后的快照/patch 中的实际位置表达。战术动作沿用已有 `kind:"action"`：`action_id` 来自 `actions[]`，单体目标用 `{kind:"object"}`，地面点用 `{kind:"point"}`。`select` 只在本地，不上线。

时序：实时模式下客户端在点击当帧开始本地预测移动，后端结果到达后与之对账（裁剪则改走被批准的终点，拒绝则停下）；回合制下移动等待接受后才开始。重试遵守 §9：重发复用原 `command_id` 与原负载，状态 `unknown` 时先查询，不换新 ID 重做。Rust 实现：`agf_core::tactical::commands`（命令、追踪器、本地演示权威）；`agf_protocol::wire::validate_command` 校验命令形状。

## 9 命令身份 去重与结果恢复

去重作用域为服务端确认的游戏、已验证主体与 command_id。client_id、session_id 或 epoch 变化不能自动将同一意图变成新动作。

服务端顺序必须如下：

1. 验证当前请求确实有权使用该会话并访问该游戏。
2. 按已验证身份与 command_id 查已登记操作。
3. 检查同一 ID 的逻辑负载一致性。逻辑负载包含 actor_ids 和 input；重连路由元数据不应让已登记操作失去身份。
4. 相同负载返回已有回执或结果，不再次执行；负载不同返回 `COMMAND_ID_REUSED`。
5. 对尚未登记的新操作检查 epoch、observed_revision 和实际游戏前提。
6. 原子登记操作身份后再派发后端执行，避免两条并发相同请求都进入规则层。

JSON 对象键的排列不影响逻辑负载一致性；数组顺序按 Schema 定义，不能任意重排。客户端应保存待处理意图的原始结构，重试时不修改操作内容。用户确实要再次做相同动作时才生成新 command_id。

`command.result` 包含 command_id、status、code、message、applied_revision；status 限定为 succeeded、rejected、failed。succeeded 必须给出 applied_revision，拒绝或失败可以为 null。已知成功不代表动画已经播完，动画不能阻塞规则结果确认。applied_revision 指本结果对应的权威 View 版本；仅查询信息而未改变世界的成功动作可以引用当前版本。

接受回执 type 为 command.receipt，status 为 accepted 或 duplicate。查询返回 type 为 command.status，status 为 pending、terminal 或 unknown；terminal 携带完整 CommandResult，pending 和 unknown 的 result 必须为 null。结果不确定由查询状态 unknown 表达，不伪造成一个失败的 command.result。

POST 超时时，客户端不能假定后端未收到请求。先保留原 command_id 并查询；需要重试时仍用原 ID。GET 查不到操作也不意味着旧副作用一定没有发生，尤其在后端重启后。

协议提供稳定命令身份、重复检测与结果查询，不承诺跨任意后端的绝对 exactly-once。需要跨崩溃保证时，适配器或后端必须把去重记录与游戏状态提交放入可靠事务。若实际后端做不到，报告 `unknown`，让玩家或宿主后端处理；不得悄悄换 ID 自动重做。

握手中的 dedup_retention_ms 是终态结果至少保留的时间，从操作进入终态开始计时；尚未完成的操作记录不能因保留窗口到期被驱逐。未完成数量受 max_pending_commands 限制，上限为 32。超过已知去重窗口、遇到后端重启或收到 unknown 后，不允许无条件自动重试；必须先解决结果不确定性。

AGF 表现层不为这一机制引入独立游戏数据库。后端已有持久化方案继续由后端维护。

## 10 连接状态机与续传

客户端状态为 Disconnected、Connecting、Synchronizing、Ready、Reconnecting、Failed、Closed。

| 当前状态 | 事件 | 下一状态与行为 |
| --- | --- | --- |
| Disconnected | 用户连接 | Connecting，提交握手 |
| Connecting | 握手成功 | Synchronizing，建立 SSE |
| Synchronizing | 快照或连续补发完成，收到 sync_complete | Ready，开放游戏命令 |
| Ready | 网络断开或超时 | Reconnecting，保留最后画面但停止依赖旧状态的新命令 |
| Ready | seq 缺口、base_revision 错误、服务端重同步通知 | Synchronizing，关闭旧流并强制 snapshot |
| Reconnecting | 会话仍有效 | Synchronizing，尝试 Last-Event-ID 恢复 |
| 任意非关闭状态 | 不可恢复认证或协议错误 | Failed，显示可操作诊断 |
| 任意状态 | 用户退出 | Closed，释放连接与队列 |

SSE 的 `Last-Event-ID` 为最后一条完整解析并成功应用消息的 `epoch:seq`。只收到字节但尚未应用的消息不能提前作为断点。只有同时持有与断点相匹配的 View 状态时才允许续传；客户端重启后若只保存了 ID 而没有状态，必须请求 snapshot。

所有初次连接、完整快照和断线续传都必须以 delivery=live 的 session.notice code=sync_complete 结束同步阶段。快照可以先显示，但在该通知到达前游戏命令保持禁用。

服务端保留有界续传窗口。建议默认最多 10,000 条消息、64 MiB 或 5 分钟，任一先达到便裁剪。此窗口只是断线恢复缓存，不是规则存档或永久审计日志。

恢复流程：

1. epoch 匹配且断点仍有效：补发 seq+1 起的连续消息，发送 `session.notice` 的 `sync_complete`，再发送实时更新。
2. 断点过期或客户端使用 `mode=snapshot`：在串行投影输出器上取一致快照，为快照分配新的 seq，再从同一屏障接上实时更新。
3. session 已丢失：返回 SESSION_GONE，重新握手；旧操作先查询其身份，禁止作为新动作重发。
4. 新 SSE 连接接管同一 session 时，旧连接及其回调必须失效。客户端可使用本地 connection_generation 丢弃旧任务的迟到回调；它不必进入线上协议。

正常 Ready 状态下只接受 seq=last_seq+1。重复 seq≤last_seq 的消息忽略，不重复追加文本、播放音效或触发回调。seq>last_seq+1 表示出现缺口，必须进入重同步。

唯一例外是显式 Synchronizing 状态中的 snapshot：同 epoch 允许其 seq 跳到当前基线。客户端原子替换 View 和 revision，将 last_seq 设置为该快照序号，再丢弃旧队列。snapshot 的 revision 不得倒退到同 epoch 已知状态之前；若服务端意图恢复更早的世界，必须建立新 epoch。

delivery=replay 的 view.snapshot、view.patch、command.result 和必要会话通知按状态规则应用；presentation 和 narration.delta 默认只推进 seq，不播放、不追加临时正文。最终文字由 UI 日志状态补齐。重放的旧 sync_complete 仅推进 seq，不进入 Ready，也不报错；收到本轮 delivery=live 的 sync_complete 后进入 Ready。先前已播放事件不得因为重连再次播放。

sync_complete 使用现有 session.notice 类型，是同步结束的一条普通有序消息。不能仅等待下一条 live 业务消息来猜恢复完成，因为世界静止时可能一直没有新业务消息。

## 11 一次性表现与流式叙事

presentation 包含 event_id、after_revision、kind、可选目标和表现参数，以及 ttl_ms。kind 首版限定为 animate、float_text、camera_focus、sound；按 kind 读取 target_view_id、clip、text、asset_id、duration_ms 等适用字段。

服务端通常先发送状态变化，再发送表现。对于 after_revision 尚未达到的 live 表现，客户端只允许放入有界等待队列；依赖达到且目标仍有效才播放。ttl_ms 从本地收到完整消息时使用单调时钟计时，依赖等待期间超时便丢弃。delivery=replay 的表现直接跳过，不用 ttl_ms 判断历史新旧。TTL 不改变权威 View，也不代表网络中事件的实际年龄。

门打开必须是 View 中的状态，开门动画只是视觉过渡；角色死亡、掉落物、生命值、任务结果同理。一次性动画超时、丢弃或未重放，不能改变最终规则事实。

运动和动画使用独立的表现变换进行插值，不能反向修改 View 中的规范 pose。对象被移除时，其本地动画和特效引用也必须被清理。

narration.delta 使用 message_id、chunk_index 和 text。chunk_index 从 0 开始，当前 Schema 最大为 4095；单块 text 最多 4096 字符。客户端按消息和块序号去重，不能重复追加重发块；缺少块时不能自行编造缺失文字。最终权威全文通过 patch 写入 UI 或日志状态，并覆盖临时缓冲。

v0.1 重连后可以清空未完成的临时正文，保留“生成中”提示并等待最终状态。若后续要即时恢复半段输出，应增加明确的正文替换语义，不能让客户端用零散后续增量重建未知前缀。

快照必须包含当前 UI 日志窗口内已完成的玩家可见叙事，最多 200 条；单条最终文本最多 16384 字符。更长历史不自动进入 snapshot，由后端保管。一次性 delta 流不是存档；保存完整规则进度仍由后端负责。

## 12 可见性与信息边界

后端适配器必须按当前会话过滤实体、属性、动作、界面和文字。不能把隐藏 NPC 的完整信息发给客户端再设置 pickable=false 或 visibility=false。

对象离开可见范围时，相关详情与旧动作入口必须在同一个状态提交中失效。UI 不能继续显示已经失去访问权的隐藏属性。前端的选中状态和缓存需随之清理。

战争迷雾或黑色覆盖层不等于资源保密。若完整秘密房间已经写进随项目发给客户端的地图文件或纹理，用户仍可读取这些资产。v0.1 保证协议过滤，不承诺已下载资产不可被查看；需要隐藏地图布局时，项目必须拆分资产并由宿主按权限提供，后续再扩展受控分块加载。

## 13 资源限制与背压

默认限制按解码、解压后的内容计算：

| 项目 | v0.1 默认 |
| --- | --- |
| 单 snapshot | 8 MiB |
| 单 patch | 1 MiB |
| 单 patch 操作数 | 不超过 512 |
| 客户端待应用队列 | 最多 256 条消息或 16 MiB，任一先到即触发处理 |
| SSE 心跳 | 每 15 秒一条注释，不占 seq |
| 失联判定 | 45 秒未收到任何有效连接活动 |
| 重连退避 | 0.5 秒开始，指数增加，最大 10 秒并加入抖动 |

表中是默认值；握手可下调消息上限。若握手采用非默认 heartbeat_ms，失联阈值为 max(45000 ms,3*heartbeat_ms)，避免合法慢心跳被提前误判。快照应在独立的受限同步缓冲中构建或解析，不能因为将大快照拆成网络分块而绕过总大小限制。所有超限都返回明确错误，不分配无上限队列。

服务端可以在分配 seq 之前合并尚未发布的位置变化；已经编号的消息不能静默丢掉。客户端持续跟不上时，应停止当前流并恢复最新快照，不能继续显示漏掉更新的混合状态。

模型等待时间不使用 45 秒连接超时来判定失败：只要心跳或进度存在，长任务可以继续。每类操作的业务超时由后端明确声明，结果状态与网络连通状态分开。

渲染帧率与视图发布频率分离。v0.1 不通过 SSE 每帧发送全部世界，也不承诺百万对象 JSON 同步。后续批量实例、地图分块和 GPU 数据通道使用另行协商的能力；不会悄悄改变当前 DTO 含义。

## 14 Rust 实现位置

自研版采用六个生产 crate，测试工具单列；不因本协议额外创建大型服务端框架。

| crate | 本协议相关职责 |
| --- | --- |
| agf-protocol | DTO、标识符、受约束整数、Serde 编解码、Schema、结构化错误 |
| agf-core | View 存储、原子 patch、revision 验证、会话与命令状态机及不依赖渲染器的状态逻辑 |
| agf-assets | prefab/资产引用验证、导入与 cook 诊断 |
| agf-render | 自研 GPU 绘制、资源句柄与占位几何；不处理后端协议状态 |
| agf-client | transport 模块承载 HTTP/SSE；协调表现映射、资源加载、玩家交互与 UI 命令状态展示 |
| agf-cli | 正式命令入口；协调协议校验、回放、示例后端与自动验收 |

网络、模型和资产等待不得阻塞原生窗口主线程。网络任务把已限流的 DTO 放入有界队列，客户端在明确的帧阶段验证并提交状态。

协议记录回放的目标是重建相同规范 View 和命令轨迹。它不自动证明后端规则可复现，也不保证不同 GPU 或驱动产生逐像素相同的截图。

如后续增加同进程适配器，它重用同一 DTO 与状态机，但可以省去 JSON 编解码。共享 Rust 语言并不意味着不同版本或不同 Device 的 wgpu Buffer 可以直接共享。

## 15 协议验收清单

| 编号 | 场景 | 通过条件 |
| --- | --- | --- |
| PRO-01 | 初次握手与快照 | 未收到同步完成前不允许游戏操作；Ready 后 View 完整且 revision 正确 |
| PRO-02 | 连续 patch | 每批 revision 恰好加一；最终状态符合预期 |
| PRO-03 | 半批失败 | patch 前几项合法、最后一项非法，旧状态与 revision 完全保留 |
| PRO-04 | 缺失消息 | 跳过一个 seq，停止应用后续变化并恢复快照 |
| PRO-05 | 重复消息 | 重复 seq 不重复动画、日志、回调或状态变更 |
| PRO-06 | 续传窗口过期 | mode=snapshot 原子接上实时流，没有漏掉屏障后的更新 |
| PRO-07 | 旧连接迟到 | 新连接的状态不会被旧流回调覆盖 |
| PRO-08 | 命令响应丢失 | POST 已受理但客户端超时，原 ID 查询或重试后规则执行计数仍为一次 |
| PRO-09 | ID 复用冲突 | 相同 command_id 换成不同 input，收到明确冲突 |
| PRO-10 | 身份伪造 | 非本会话可控 actor 和不可见 target 被后端拒绝 |
| PRO-11 | 状态独立于动画 | 跳过开门表现后，快照中的门仍显示已打开 |
| PRO-12 | 资产失败 | 已声明资源加载失败时对象仍可识别、可拾取并显示占位诊断 |
| PRO-13 | 叙事中断 | 重复块不重复追加；最终日志覆盖临时文字且只保留一份 |
| PRO-14 | 新 epoch | 旧场景状态、选择、效果和临时叙事不进入新视图 |
| PRO-15 | 队列超限 | 内存和消息数受限，明确重同步，无静默丢状态 |
| PRO-16 | 2D 与 3D | 同一 View 在两种 profile 下拾取到相同 object_id 和动作目标 |
| PRO-17 | JSON 数值边界与词法 | 2^53-1 被接受；越界、负数、1.0 与 1e0 计数被拒绝；counter-float-lexeme 返回 COUNTER_INTEGER_ENCODING |
| PRO-18 | 后端无关性 | 独立 mock 后端与实际已核实的 TRPG 适配器使用同一前端协议，不修改核心规则逻辑 |

实际 TRPG 适配器验收必须记录检查过的仓库、提交、真实接口以及仍缺失的能力。没有访问实际仓库时，交付标记为 mock 已通过、真实适配待核实，不能写成已经接入。

## 16 资料与设计取舍依据

以下来源只支持对应协议事实，项目架构和预算是本规格的设计决定。

- WHATWG HTML Standard，Server-sent events：规定 SSE 的 UTF-8、text/event-stream、事件 ID、Last-Event-ID 等机制。它不提供业务去重事务或本规格的快照语义。https://html.spec.whatwg.org/multipage/server-sent-events.html
- RFC 8259，JSON：说明 JSON 格式和数字精度的互操作边界。本规格据此限制计数为 JSON 安全整数。https://www.rfc-editor.org/rfc/rfc8259
- JSON Schema Draft 2020-12：用于验证协议、配置和工具参数。https://json-schema.org/draft/2020-12
