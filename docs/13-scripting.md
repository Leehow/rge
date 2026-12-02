# 13 RGE Luau 脚本编写指南（给 Agent 的 `rge-script` 使用手册）

> **适用范围**：`crates/rge-script`（API v0 / `rge-script/0.1`，内嵌 `mlua 0.12.3` + `Luau 0.748`）、`scripts/types/rge.d.luau` 与 `tools/check_luau.sh`。  
> **接线状态说明**：`rge-script` 宿主 crate 与纯 CPU `HostState` / `ScriptReplaySession` 已完成编译与单测；`agf-client` play 循环的接入（默认关闭的 feature `script` 与 `agf play --script`）由后续 `ARCH-M2b` 完成，不自动假定实机窗口或 GPU 表现已接通。

---

## 1 定位、沙箱与权威边界

RGE 将**玩法编排、镜头导演、本地 UI 联动、音频与动画触发**上移到沙箱化 Luau 脚本层，而将**物理/飞行积分、样条计算、网格构建、渲染、与后端权威状态管理**保留在 Rust 内核：

1. **后端拥有权威事实（[02](02-architecture.md)、[03](03-protocol.md)）**：外部规则后端拥有可见事实、权限与存档；TRPG 自由文本必须原样发送，不能用脚本菜单或关键词规则替代。脚本不得伪造 `/replica` 下的权威状态，只能通过 `rge.world.get("/replica/...")` 只读观测经 `ScriptReplaySession` 镜像的已提交协议事实。
2. **文件入口与严格模式**：所有脚本首行必须声明 `--!strict`，并通过模块别名导入宿主绑定：
   ```lua
   --!strict
   local rge = require("@rge")
   ```
   - 静态分析阶段，`require("@rge")` 由 `.luaurc` 解析到自动生成的 [`scripts/types/rge.d.luau`](../scripts/types/rge.d.luau)。
   - 运行时，全局 `rge` 表及所有子命名空间均已 `set_readonly(true)` 冻结；沙箱化 `require` 仅允许 `"@rge"` 或 `"rge"`，传入任何其他模块名或路径都会抛出运行时错误。
3. **沙箱隔离与资源限额（[crates/rge-script/src/lib.rs](../crates/rge-script/src/lib.rs)）**：
   - 全局启用 `Lua::sandbox(true)`，并构造显式最小白名单只读基表（冻结 `_G`、标准库与 `rge`，移除 `os`/`gcinfo`/`collectgarbage`/`getfenv`/`setfenv`/`debug`/`loadstring`/`dofile`/`loadfile`/`newproxy`）。
   - 所有脚本加载入口强制 `ChunkMode::Text`，拒绝预编译字节码注入。
   - 每个模块拥有独立环境表（元表 `__index` 直接指向冻结白名单基表而非可写主线程代理，且 `__metatable = "locked"`），模块内隐式全局赋值与局部覆盖不会污染其他模块。
   - 默认堆内存上限：`32 MiB`（`ScriptConfig::memory_limit_bytes`）。
   - 单 tick 总步数熔断：`250,000` 次 VM 中断步（`ScriptConfig::max_interrupt_steps`，同一 tick 内全部 `on_frame` 与级联 `on_event` 共享预算，超限抛出 `SCRIPT_STEP_LIMIT`）。
   - 单 tick 事件派发预算：默认最多 `8` 轮 / `1,024` 条事件（`max_event_passes` / `max_events_per_tick`），超限显式报错 `SCRIPT_EVENT_LIMIT`（绝不静默漏发）；原生宿主资源（网格/routine/实体/回调/日志/UI/音频/事件队列、JSON 节点/字节数、JSON Pointer 段数）均有硬上限（`SCRIPT_RESOURCE_LIMIT`），所有浮点入口统一拒绝 `NaN`/`±Inf`。
4. **坐标与单位约定**：
   - 世界空间为米制、`+Y` 向上；`Vec3` 为 `{ x, y, z }`（支持 3 元素数组 `{ 1, 2, 3 }`、`{ x = 1, y = 2, z = 3 }` 或 Luau 原生 `Vector`）。
   - `rge.entity` 的 `rotation_deg` 为 `[yaw, pitch, roll]`（**角度制**）。
   - `rge.geom.sample_routine` 返回的 `yaw`、`pitch`、`bank` 为**弧度制**，且 `segment` 为 **1-based** 索引（参考 [`examples/scripts/castle_dragon_routine.luau`](../examples/scripts/castle_dragon_routine.luau) 中乘以 `180.0 / math.pi` 传入 `set_transform`）。

---

## 2 API v0 速查（`rge-script/0.1`）

以下签名与 [`scripts/types/rge.d.luau`](../scripts/types/rge.d.luau) 及 [`crates/rge-script/src/bindings.rs`](../crates/rge-script/src/bindings.rs) 保持一一对应，共 1 个版本常量、7 个顶层函数与 10 个子命名空间（合计 76 个 API 函数）。

### 2.1 顶层成员与事件总线

| 符号 | 签名 / 值 | 行为与约束 |
|---|---|---|
| `rge.api_version` | `string` | 常量 `"rge-script/0.1"` |
| `rge.on_frame` | `(cb: (dt_s: number, time_s: number) -> ()) -> number` | 注册每帧回调，返回回调 ID；无论顶层还是运行期注册均经 RAII 归属当前模块，热重载按原槽位替换 |
| `rge.off_frame` | `(id: number) -> boolean` | 注销当前模块拥有的每帧回调（禁止跨模块注销） |
| `rge.on_event` | `(name: string, cb: (payload: any) -> ()) -> number` | 订阅命名事件（`name == "*"` 监听全部）；每位订阅者接收独立反序列化载荷，互不污染 |
| `rge.off_event` | `(id: number) -> boolean` | 注销当前模块拥有的事件订阅（禁止跨模块注销） |
| `rge.emit` | `(name: string, payload: any?) -> ()` | 将 JSON 兼容事件推入待派发队列；单 tick 超出 `max_event_passes`/`max_events_per_tick` 显式抛 `SCRIPT_EVENT_LIMIT` |
| `rge.assert` | `(cond: any, message: string?) -> ()` | 假值（`nil`/`false`）时抛出确定性 Luau 运行时错误 |
| `rge.assert_eq` | `(actual: any, expected: any, message: string?) -> ()` | 按 `lua_to_json` 转换后的 JSON 结构比较相等性 |

### 2.2 `rge.time`（模拟时钟）

| 函数 | 签名 | 说明 |
|---|---|---|
| `now` | `() -> number` | 当前模拟时间（秒） |
| `dt` | `() -> number` | 当前步长（秒） |
| `tick` | `() -> number` | 来自 `agf_core::Clock` 的固定 tick 计数 |
| `frame` | `() -> number` | 帧计数器 |
| `info` | `() -> TimeInfo` | `{ tick, seed, tick_hz, time_s, dt_s, frame }` |

### 2.3 `rge.input`（输入帧与场景拾取）

| 函数 | 签名 | 说明 |
|---|---|---|
| `held` | `(action: string) -> boolean` | 动作在当前 tick 是否处于按住状态 |
| `pressed` | `(action: string) -> boolean` | 动作在当前 tick 是否刚按下（上升沿） |
| `move_xy` | `() -> Vec2` | 相机空间移动向量 `{ x, y }`（长度 `<= 1`） |
| `look` | `() -> Vec2` | 本 tick 累积视角旋转 `{ yaw_rad, pitch_rad }` |
| `zoom` | `() -> number` | 滚轮缩放增量 |
| `pointer` | `() -> Vec2` | 当前指针物理像素坐标 `{ x, y }` |
| `pick_world` | `(px: number?, py: number?) -> PickHit?` | 在像素 `(px, py)`（默认当前 `pointer`）拾取最近可见场景形状；返回 `{ object?, cell?, min, max }` 或 `nil` |
| `pick_ground` | `(px: number?, py: number?) -> Vec2?` | 与地面平面 `y = 0` 求交，返回 `{ u, v }`（对应世界 X/Z）或 `nil` |

### 2.4 `rge.entity`（实体与角色编排）

| 函数 | 签名 | 说明与默认值 |
|---|---|---|
| `spawn` | `(desc: SpawnDesc) -> string` | 生成实体并返回 `id`；省略 `id` 时自动分配 `ent_N`；`scale` 支持标量或 `Vec3`（默认 `{1,1,1}`） |
| `despawn` | `(id: string) -> boolean` | 移除实体，存在则返回 `true` |
| `exists` | `(id: string) -> boolean` | 实体是否存在 |
| `list` | `() -> { string }` | 返回按字典序排序的存活实体 ID 列表（确定性） |
| `get_transform` | `(id: string) -> Transform?` | 返回 `{ position, rotation_deg, scale }`，缺失返回 `nil` |
| `set_transform` | `(id: string, pos: Vec3, rot_deg: Vec3?, scale: Vec3?) -> ()` | 立即设置变换，并清除当前挂起的 `move_to` |
| `move_to` | `(id: string, target: Vec3, speed_mps: number) -> ()` | 逐 tick 直线移动到 `target`（要求 `speed_mps >= 0` 且有限）；移动期间自动更新 `yaw_deg`，到达容差为 `dist <= step + 1e-5` |
| `play_anim` | `(id: string, req: AnimRequest) -> ()` | 请求播放片段 `{ clip, speed?=1.0, looping?=true, fade_s?=0.2 }` |
| `stop_anim` | `(id: string) -> ()` | 停止实体当前动画请求 |
| `attach` | `(id: string, req: AttachRequest) -> ()` | 挂载道具到骨骼插槽 `{ socket, model, grip_pos?, grip_rot_deg?, grip_scale?=1.0 }` |
| `detach` | `(id: string, socket: string) -> boolean` | 从插槽卸下道具 |
| `set_state` | `(id: string, state: string) -> ()` | 设置逻辑运动状态（如 `perch`/`takeoff`/`flap`/`glide`/`dive`/`land`） |
| `get_state` | `(id: string) -> string?` | 读取逻辑运动状态，未设置或实体不存在返回 `nil` |

### 2.5 `rge.camera`（机位、插值、跟随与关键帧序列）

| 函数 | 签名 | 说明与默认值 |
|---|---|---|
| `get` | `(name: string?) -> CameraPose?` | 按名字读取机位；省略 `name` 时返回当前激活相机姿态 |
| `set` | `(name: string, pose: CameraPose) -> ()` | 写入/创建命名相机并将其设为激活相机 |
| `lerp` | `(a: CameraPose, b: CameraPose, alpha: number) -> CameraPose` | 线性插值，`alpha` 自动钳位至 `[0, 1]` |
| `follow` | `(spec: CameraFollowSpec) -> ()` | `kind` 仅限 `"orbit" \| "chase" \| "track"`；默认 `distance_m=20.0`, `height_m=5.0`, `yaw_deg=0.0`, `orbit_deg_s=0.0`, `look_ahead_s=0.0` |
| `clear_follow` | `() -> ()` | 清除跟随绑定 |
| `define_sequence` | `(name: string, keys: { CameraKey }) -> ()` | 注册向心 Catmull-Rom 关键帧序列；至少 2 帧且 `t` 严格递增 |
| `sample_sequence` | `(name: string, t: number) -> CameraPose` | 在 `t` 秒处采样序列 |

### 2.6 `rge.world`（JSON Pointer 读写与昼夜时刻）

| 函数 | 签名 | 说明 |
|---|---|---|
| `get` | `(pointer: string) -> any` | 按 RFC 6901 JSON Pointer 读取（需以 `/` 开头，或 `""` / `"/"` 取根，上限 64 段）；`/replica/...` 读取只读权威投影，路径缺失返回 `nil` |
| `set` | `(pointer: string, value: any) -> number` | 写入 JSON Pointer 位置，递增并返回新 `world_revision`；禁止覆写根（`""`/`"/"`）与 `/replica/...`（抛 `SCRIPT_AUTHORITY_VIOLATION`） |
| `revision` | `() -> number` | 当前世界修改版本号 |
| `time_of_day` | `() -> number` | 当前时刻 `[0, 24)`（初始 `12.0`） |
| `set_time_of_day` | `(hours: number) -> ()` | 设置时刻（须有限，自动按 `24.0` 取欧氏余数） |

### 2.7 `rge.geom`（Rust 几何生成与样条/Routine 内核）

| 函数 | 签名 | 说明 |
|---|---|---|
| `build_mesh` | `(recipe: { [string]: any }) -> MeshBuildSummary` | 调用 `agf_assets::mesh_gen::build_glb`，返回 `{ handle, sha256, triangles, bounds_min, bounds_max }`（`sha256` 带 `"sha256:"` 前缀共 71 字符） |
| `preset_mesh` | `(preset: string, size: number?) -> MeshBuildSummary` | 内置预设：`preset` 仅限 `"brazier" \| "pillar" \| "obelisk" \| "slab"`；`size` 默认 `1.0`（须有限且 `> 0`，后三者下限 `0.5`） |
| `free_mesh` | `(handle: string) -> boolean` | 显式释放已构建网格句柄并回收宿主 GLB 内存 |
| `compile_routine` | `(desc: RoutineDesc) -> string` | 编译 `agf-routine/0.1` 轨迹（省略 `schema` 时自动补 `"agf-routine/0.1"`），返回句柄 |
| `free_routine` | `(handle: string) -> boolean` | 显式释放已编译 routine 句柄（热重载重建时务必释放旧句柄，避免泄漏） |
| `sample_routine` | `(handle: string, t: number) -> RoutinePose` | 采样弧长参数化轨迹；`yaw`/`pitch`/`bank` 为弧度，`segment` 为 1-based |
| `routine_period` | `(handle: string) -> number` | 返回闭环总时长（秒） |
| `routine_timeline` | `(handle: string) -> { RoutineTimelineItem }` | 返回有序 `{ state, start_s, duration_s }` 列表 |
| `catmull_rom` | `(p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3, u: number) -> Vec3` | 在 `u in [0, 1]` 处求值向心 Catmull-Rom |
| `distance` | `(a: Vec3, b: Vec3) -> number` | 两点欧氏距离（米） |
| `lerp3` | `(a: Vec3, b: Vec3, t: number) -> Vec3` | `Vec3` 线性插值 |

### 2.8 `rge.ui`（声明式界面桥接）

| 函数 | 签名 | 说明 |
|---|---|---|
| `set_data` | `(key: string, value: any) -> ()` | 写入绑定 UI 数据键（JSON 兼容） |
| `get_data` | `(key: string) -> any` | 读取绑定 UI 数据键，不存在返回 `nil` |
| `set_text` | `(id: string, text: string) -> ()` | 入队 `UiPatch::SetText` |
| `set_visible` | `(id: string, visible: boolean) -> ()` | 入队 `UiPatch::SetVisible` |
| `toast` | `(text: string, duration_s: number?) -> ()` | 推送通知（默认 `3.0s`，下限 `0.1s`） |
| `emit_action` | `(id: string, action: string?) -> ()` | 向宿主输出语义 `UiAction::Click` |
| `poll_actions` | `() -> { UiActionEvent }` | **排空并返回**全部待处理入站 `UiAction` 事件 |

### 2.9 `rge.audio`（确定性音频命令队列）

| 函数 | 签名 | 说明与钳位 |
|---|---|---|
| `play` | `(clip_id: string, opts: AudioPlayOptions?) -> number` | 返回音轨句柄；默认 `bus="sfx", volume=1.0, pitch=1.0, looping=false`；`volume` 钳位 `[0, 2]`，`pitch` 钳位 `[0.1, 4.0]` |
| `stop` | `(handle: number) -> ()` | 停止句柄对应的音频 |
| `set_bus_volume` | `(bus: string, volume: number) -> ()` | 设置混音总线音量（钳位 `[0, 2]`） |
| `bus_volume` | `(bus: string) -> number` | 读取总线音量（`master`/`sfx`/`music` 默认 `1.0`） |

### 2.10 `rge.log` 与 `rge.rng`

- **`rge.log`**：`debug(msg)`、`info(msg)`、`warn(msg)`、`error(msg)`，写入带当前 `tick` 的确定性日志缓冲。
- **`rge.rng`**：`seed() -> number`、`next_u32() -> number`、`next_f32() -> number`、`range(lo, hi) -> number`（`[lo, hi)`，若 `hi <= lo` 返回 `lo`）、`int(lo, hi) -> number`（`[lo, hi]` 闭区间）。同时 `math.random` 已被覆写走同一个引擎 PRNG，`math.randomseed` 被禁用。

### 2.11 核心类型别名（摘自 `rge.d.luau`）

- `Vec2 = { number }`、`Vec3 = { number }`
- `Transform = { position: Vec3, rotation_deg: Vec3, scale: Vec3 }`
- `CameraPose = { eye: Vec3, target: Vec3, fov_deg: number?, focal_length_mm: number?, time_of_day: number? }`
- `CameraFollowSpec = { kind: string, actor: string, distance_m: number?, height_m: number?, yaw_deg: number?, orbit_deg_s: number?, look_ahead_s: number?, eye_m: Vec3? }`
- `CameraKey = { t: number, eye: Vec3, target: Vec3, focal_length_mm: number?, fov_deg: number? }`
- `PickHit = { object: string?, cell: Vec2?, min: Vec3, max: Vec3 }`
- `UiActionEvent = { kind: string, id: string?, action: string?, target: string?, visible: boolean?, text: string?, value: number?, checked: boolean? }`
- `ScriptModule = { state: { [string]: any }?, on_init: ((state: any) -> ())?, on_reload: ((old_state: any) -> any)?, on_frame: ((dt_s: number, time_s: number, state: any) -> ())?, on_event: ((name: string, payload: any, state: any) -> ())?, [string]: any }`

---

## 3 热重载约定（`{ state, on_reload(old_state) }`）

每个脚本模块建议返回一张满足 `ScriptModule` 契约的表：

```lua
--!strict
local rge = require("@rge")

export type MyState = {
	ticks: number,
	routine_handle: string,
}

local M = {
	state = {
		ticks = 0,
		routine_handle = "",
	} :: MyState,
}

function M.on_init(st: MyState)
	-- 仅首次 load_module / load_file 时调用一次
	st.routine_handle = rge.geom.compile_routine(...)
end

function M.on_reload(old_state: MyState): MyState
	-- 热重载时调用：重建句柄/序列，迁移长期状态，丢弃过时瞬态意图
	local handle = rge.geom.compile_routine(...)
	return {
		ticks = old_state.ticks or 0,
		routine_handle = handle,
	}
end

function M.on_frame(dt_s: number, time_s: number, st: MyState)
	st.ticks += 1
end

return M
```

### 宿主原子热重载语义（[`crates/rge-script/src/module.rs`](../crates/rge-script/src/module.rs)）

1. **变更检测与失败去重**：`ScriptHost::poll_hot_reload()` 计算磁盘文件的 SHA-256；若与当前版本或上次失败哈希（`last_failed_sha256`）一致，返回 `ReloadOutcome::Unchanged`，不对坏文件重复刷日志。
2. **暂存环境编译与求值**：新代码在全新隔离沙箱 `module#staging@vN` 中以 `ChunkMode::Text` 加载，允许返回 `table` 或 `nil`（纯 `rge.on_frame` 模块与首次加载对称）。
3. **真事务快照与状态迁移**：
   - 重载前对宿主全部可写状态（实体、world JSON、各模块 RNG 流、UI/音频/事件队列、routine/mesh 表）做事务快照，并对 `old_state` 做深拷贝（不走有损 JSON 往返）后传入 `on_reload(old_state)`。快照不复制元表；如果旧状态的键或值含函数等不能独立复制的值，拒绝重载并保留旧模块。函数应留在模块导出或局部作用域，不存进迁移状态。
   - 若新模块定义了 `on_reload(old_state)`：返回非 `nil` 时采用返回值，返回 `nil` 时沿用迁移后的 `old_state` 快照。
   - 若未定义 `on_reload`：保留活的 `old_state` 快照（不被新模块的默认 `M.state` 覆盖丢失）。
4. **错误原子回滚**：编译错误、顶层执行错、`on_reload` 抛错或步数/内存/资源超限时，丢弃暂存回调、恢复回调 ID 分配位置并回滚宿主写入（包括已修改的嵌套 `old_state`、实体、world、RNG、被 `poll_actions` 消费的 UI 队列等），原模块版本和回调保持不变（宿主可追加一条失败诊断）（返回 `ReloadOutcome::RolledBack`）。
5. **原位回调切换与无墙钟日志**：读取模块字段触发的元方法与直接调用使用同一归属作用域，候选模块的元方法也只登记暂存回调。提交时逐一替换原回调槽位，额外回调追加在该模块最后一个旧槽位之后；写入 `host.logs` 的重载记录仅含版本号与内容 SHA-256 前缀，不含墙钟耗时（`elapsed_ms` 仅留在 `ReloadOutcome` 诊断返回值中）。

---

## 4 确定性规则与回放（Determinism & Replay）

`ScriptReplaySession`（[`crates/rge-script/src/replay.rs`](../crates/rge-script/src/replay.rs)）将 `agf-core::Replica`、`InputRecording` 与 `ScriptHost` 绑定在同一个 `Clock::seed` 下并对运行结果做 SHA-256 摘要校验。编写确定性脚本须遵守：

1. **只用引擎按模块分叉 PRNG**：使用 `rge.rng.*` 或沙箱覆写的 `math.random(...)`（底层按模块名 `ScriptRng::fork` 独立分叉 Xoshiro256** + Lemire 拒绝采样，模块间随机抽取互不干扰，详见 [`crates/rge-script/src/rng.rs`](../crates/rge-script/src/rng.rs)）。严禁调用 `math.randomseed`（已被禁用并抛错）。
2. **无非确定性标准库与指针地址泄漏**：沙箱已移除 `os`（`os.clock`/`os.time`/`os.date`）、`gcinfo`、`debug`、`getfenv`/`setfenv`；`tostring(table/fn)` 不输出裸堆地址，`string.format("%p", ...)` 被禁用；时间推进一律使用 `on_frame(dt_s, time_s, st)` 参数或 `rge.time.now()` / `rge.time.tick()`（`step_tick` 与 `step_dt` 统一单调口径）。
3. **保持遍历顺序稳定**：多模块在 `ScriptHost` 内按模块名 `BTreeMap` 字典序调度；`rge.entity.list()` 返回排序后的 ID 数组。对自定义字典表使用 `pairs()` 时，不要把依赖随机哈希迭代顺序的副作用直接写入状态或事件流。
4. **保持状态与载荷 JSON 干净**（[`crates/rge-script/src/value.rs`](../crates/rge-script/src/value.rs)）：
   - `state`、事件载荷、`rge.world.set`、`rge.ui.set_data` 必须可被 `lua_to_json` 转换：
     - 禁止 `NaN` / `+inf` / `-inf`（会直接报错）。
     - 禁止函数、userdata、循环引用表或超过 64 层嵌套的表。
     - 空表 `{}` 序列化为 JSON 对象 `{}`；连续 `1..n` 整数键表序列化为 JSON 数组 `[...]`；混杂键表报错（键仅支持字符串或整数/有限数）。
5. **同一输入与同一种子必得同摘要**：`ReplayReport::digest_sha256` 覆盖 `seed`、`tick`、`time_s`、`rng_draws`、`entities`、`cameras`、`world_json`、`ui_data`、`audio_commands`、`logs`、`emitted_events` 与 `replica`。

---

## 5 `tools/check_luau.sh` 与类型定义工具链

### 5.1 `.luaurc` 配置与类型生成

- 自动生成类型文件：[`scripts/types/rge.d.luau`](../scripts/types/rge.d.luau) 由 [`crates/rge-script/src/api_schema.rs`](../crates/rge-script/src/api_schema.rs) 生成，**禁止手改**。
- 修改 Rust API 声明后同步与校验：
  ```bash
  # 重新生成 scripts/types/rge.d.luau
  cargo run --locked -p rge-script --bin gen_luau_defs
  # 校验是否与 Rust 声明逐字节一致
  cargo run --locked -p rge-script --bin gen_luau_defs -- --check
  ```
- `.luaurc` 别名解析：仓库根目录、[`scripts/.luaurc`](../scripts/.luaurc) 与 [`examples/scripts/.luaurc`](../examples/scripts/.luaurc) 均已设置 `"languageMode": "strict"` 与 `"aliases": { "rge": ".../scripts/types/rge.d" }`。若在其他新目录添加 `.luau` 文件，请确保该目录或其父目录有匹配的 `.luaurc` 别名配置。

### 5.2 运行 `tools/check_luau.sh`

[`tools/check_luau.sh`](../tools/check_luau.sh) 兼容 `luau-analyze`（使用 `--mode=strict` / `.luaurc`）与 `luau-lsp`（使用 `analyze --force-strict-mode --defs=...`）：

```bash
# 检查 scripts/ 与 examples/scripts/ 下全部 .luau 文件（缺分析器时返回 77 记为 not_run）
bash tools/check_luau.sh

# 强制要求分析器存在（缺分析器时返回 1 失败）
bash tools/check_luau.sh --require

# 仅检查指定文件
bash tools/check_luau.sh --require examples/scripts/point_and_click.luau examples/scripts/camera_director.luau
```

在未将 `luau-analyze` 加入 `PATH` 的计算节点（如 `leehowpc`）上，通过环境变量 `LUAU_ANALYZE` 传入完整可执行路径（不要把本机绝对路径写死进仓库脚本）：

```bash
LUAU_ANALYZE=/e/rge/tools/luau/0.748/luau-analyze.exe bash tools/check_luau.sh --require
```

- 退出码：`0` = 全部通过；`1` = 类型/语法错误或 `--require` 下缺失分析器；`77` = 分析器未安装（`not_run`）。
- [`tools/verify_local.sh`](../tools/verify_local.sh) 已自动串联 `bash tools/check_luau.sh`。

### 5.3 多形态返回值使用带标签的联合类型

当一个函数可能返回不同结构的表时，用单例字符串字段标记各分支，不要用一个带可选字段的宽泛表来表示所有情况。以 [Play 切镜导演](../examples/scripts/play_camera_director.luau) 为例：

```luau
type Choice = { mode: "player" } | { mode: "follow" | "cinematic", slot: number, id: string }
```

`"player"` 分支不需要 `slot` 或 `id`；`"follow"` 和 `"cinematic"` 的字段结构相同，可以共用一个分支，但二者都必须提供 `slot` 和 `id`。先检查 `mode`，再读取该分支的字段。仅当类型确实需要表达只读访问时才使用 `read` 修饰符，并用项目指定的分析器和求解器验证；不要把它作为表字段的默认写法。

---

## 6 常见错误与排查清单

| 现象 / 报错 | 根因 | 修正方式 |
|---|---|---|
| `Unknown type 'rge.Vec3'` / `require("@rge")` 找不到模块 | 所在目录或上级缺少 `.luaurc` 的 `"rge"` 别名，或路径层级不对 | 核对 `.luaurc` 中 `"rge"` 到 `scripts/types/rge.d` 的相对路径 |
| 使用 `declare` 语法导致 `luau-analyze 0.748` 报错 | 官方 `luau-analyze` 不支持 `luau-lsp` 专有的 `declare` 全局声明块 | 使用 `local rge = require("@rge")` 与标准 `export type` 模块导出 |
| `Type 'string?' could not be converted into 'string'` | 对 `PickHit.object`、`CameraPose?`、`state.selected` 等可空值未判空直接使用 | 先用 `if hit then ...` / `if id ~= nil then ...` 缩窄类型再传递 |
| 用 `{}` 初始化带必填字段的模块表报严格类型冲突 | Luau `--!strict` 对空表推断为 `{}` 而非目标导出类型 | 显式标注类型，或直接以完整字段字面量初始化 `local M: MyModule = { ... }` |
| `sandboxed require only allows '@rge'` | 试图 `require("os")`、`require("./helper")` 等 | 所有引擎能力经 `require("@rge")` 访问；跨文件辅助需内联或经 Rust 宿主加载多模块 |
| 修改 `_G`、`math.*`、`rge.*` 报 readonly 错误 | `Lua::sandbox(true)` 与 `rge.set_readonly(true)` 禁止写全局表 | 将模块私有状态放入局部表或 `M.state` |
| 热重载后新状态被旧逻辑/闭包保留，或返回 `nil` 触发回滚 | 回调函数捕获了模块级局部变量而非读取 `st` 参数；或热重载源码未 `return M` | 统一从 `on_frame(dt_s, time_s, st)` 的 `st` 参数读写状态；模块末尾务必 `return M` |
| 实体朝向与旋转角差 57 倍（约 `180/pi`） | 混淆弧度与角度：`sample_routine` 返回弧度，`set_transform` 接收 `rotation_deg` | 传入 `set_transform` 前乘以 `180.0 / math.pi` |
| `sample_routine` 的 `segment` 与 Rust `RoutinePose` 差 1 | Luau 侧将 `segment` 转为 1-based 下标，Rust 内部为 0-based | 脚本内按 `1..N` 比较；与 Rust 对齐检查时注意 `rust_segment + 1` |
| `rge.ui.poll_actions()` 拿不到按钮事件 | 另一脚本或函数提前调用了 `poll_actions()` 排空了队列 | 每个会话保持单一 UI 动作轮询入口，必要时通过 `rge.emit(...)` 分发 |
| `non-finite number` / `SCRIPT_STEP_LIMIT` | 除以零产生 `NaN`/`Inf` 写入 `state`/`world`；或循环未收敛 | 在除数前做容差守卫；确保循环有明确上界 |
