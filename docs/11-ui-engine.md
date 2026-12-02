# 11 RGE 声明式界面渲染引擎设计（v0.3）

设计版本 0.3（Rust + wgpu + Taffy + Cosmic-Text）　编写日期 2026 年 11 月 23 日

## 1 定位与核心思想

本模块将 `rge` 扩展为**面向 AI 资产与 Coding Agent 的原生声明式界面渲染引擎（RGE UI）**。它不引入 WebView / HTML / 完整游戏引擎，而是基于既有 `wgpu` + `winit` 原生底座，提供：

1. **高自由度“美术优先”合成模型**：AI 生成的 2D 边框、毛边纸面、不规则按钮、图标表、立绘与贴图不再被挤进死板的纯色矩形，而是通过**三盒分离**（排版盒 / 视觉溢出区 / 命中区）与**可叠层绘制栈**（SDF 圆角渐变、解析高斯阴影、九宫格 9-Slice、Alpha 遮罩、局部 WGSL 片段特效）自然呈现。
2. **2D/3D 视口一等公民化**：既有 `agf-render` 的 2D/3D 场景不再被硬编码左侧栏挤占，而是作为 `<Viewport>` 节点嵌在 UI 树任意位置（全屏打底、小地图、角色预览窗或分屏），支持 `<WorldAnchor>` 将 HUD 钉在世界坐标。
3. **AI 资产到可用 UI 的确定性加工桥接**：内置 `defringe`（去抠图杂边）、`slice_sheet`（自动切分图标/立绘表）、`infer_9slice`（自动推断九宫格切线）、`extract_palette`（从设计稿提取主题色板）。
4. **Coding Agent 视觉与结构双诊断闭环**：提供 `ui.render`（离屏渲染 + 多状态拼图 + 布局/九宫格/溢出调试叠加图）、`ui.inspect`（结构化排版与可读性异常检测）、`ui.diff_mockup`（对标 AI 设计稿的差异图与对齐指标）以及 `ui.simulate`（语义交互回放）。

既有协议 `agf/0.1`、内容 `agf-content/0.1` 与测试合同 `agf-test/0.1` 保持兼容不变。`egui` 在过渡期保留为调试/兼容层，正式界面能力由 `rge-ui` + `agf-render::ui` 承担。

## 2 Crate 分工与所有权

| Crate / 模块 | 职责 | 约束 |
|---|---|---|
| `crates/rge-ui` | 声明式文档模型（`UiDocument` / `Theme`）、样式解析与状态派生、Taffy Flexbox/Grid 布局、Cosmic-Text 中文排版、三盒命中（含 Alpha Mask）、焦点/滚动/IME 状态机、Transition 补间、扁平 `DisplayList` 与 `inspect()` 诊断 | **纯 CPU，零 `wgpu` / `winit` / `egui` 依赖**；可在无 GPU 环境完整单测 |
| `crates/agf-render/src/ui/` | GPU 界面渲染器：`Quad(SDF)`、`Shadow`、`Image/NineSlice/Mask`、`GlyphAtlas`、`CustomShader` 5 条轻量化 instanced WGSL 管线，复用 `Graphics`、`final_sdr` 与 `capture()` | 不拥有业务规则；坏自定义 WGSL 必须被验证作用域拦截并保留旧有效管线 |
| `crates/agf-assets/src/ui_tools.rs` | AI 美术资产确定性后处理：`defringe`、`slice_sheet`、`infer_9slice`、`extract_palette` | 纯 CPU 确定性算法，不依赖外部在线 AI API |
| `crates/agf-cli` | 将 `asset.*` 与 `ui.*` 命令通过同一服务暴露给命令行和 `agf agent stdio` | 返回 `agf-tool/0.1` 结构化 JSON 信封 |
| `crates/agf-client` | 原生窗口壳、热重载监听、winit 指针/滚轮/键盘/原生 IME 路由到 `rge-ui` | 窗口呈现与离屏捕获共用完全相同的渲染管线 |

## 3 核心渲染原语与三盒模型

### 3.1 三盒分离

每个 `UiNode` 在布局后具备三个独立边界：

- **`layout_rect`**：由 `taffy` 根据 Flexbox / Grid / Absolute 规则精确算出，驱动父子排版与滚动范围。
- **`visual_rect`**：`layout_rect` 向外扩展 `visual_outset: [top, right, bottom, left]` 后的绘制区域，允许雕花边角、毛边羊皮纸、外发光与柔和投影自然越界而不破坏布局。
- **`hit_shape`**：命中判定形状，支持：
  - `rect` / `rounded`（默认跟随 `layout_rect` 与圆角）
  - `circle`（圆形徽章/头像）
  - `alpha_mask`（按关联贴图与 `alpha_threshold` 在像素级判定命中）
  - `none`（`pointer_events: "none"`，穿透到下层节点或底层 `<Viewport>`）

### 3.2 节点绘制栈（`PaintLayer`）

节点按顺序渲染背景/材质层，再渲染文本/图像内容与子节点，最后渲染前景装饰层：

1. **`Shadow`**：解析高斯圆角矩形投影（误差函数近似），单实例直接绘制，无需离屏模糊 pass。
2. **`Quad`**：SDF 圆角矩形，支持纯色、线性渐变、四边圆角、独立描边颜色与宽度、平滑抗锯齿。
3. **`Image` / `NineSlice`**：支持整图、图集子矩形（`uv_rect` 或像素 `src_rect`）、等比填充/裁切（`cover / contain / stretch`）、九宫格拉伸（`slice: [t, r, b, l]` + 可选边缘缩放系数）、圆角裁剪、Alpha 遮罩贴图（`mask_image`）、色调染色（`tint`）、以及去饱和/亮度调整（用于单图多态派生）。
4. **`CustomShader`**：绑定命名 WGSL 片段特效（例如流光描边、冷却扇形、灼烧边缘），传入统一均匀缓冲 `UiShaderUniforms { rect, viewport, pointer, time, state_flags, params }` 与可选绑定纹理。
5. **`Glyph`**：按物理像素缩放比（`scale_factor`）通过 `cosmic-text` 塑形与光栅化，动态打入单通道/RGBA 字形图集（shelf packer），支持文字阴影与高清中英文混排。
6. **`Viewport`**：将已渲染的 2D/3D 世界纹理直接作为矩形区域合成进 UI 树，支持圆角与裁剪，点击穿透至世界拾取器。

### 3.3 单图多态派生与过渡动画

节点可定义 `states`（`hover`、`active`、`focus`、`disabled`）局部样式覆盖（颜色、亮度、去饱和度、位移 `translate`、缩放 `scale`、透明度、阴影增强、自定义 shader 参数），配合 `transition_ms` 实现丝滑的交互微反馈，无需为每个交互状态重新生成一张容易风格漂移的 AI 贴图。

## 4 声明式文档与主题格式（`rge-ui/0.1`）

界面由两份可独立热重载的 JSON 文档驱动（外加可选 `.ui.wgsl`）：

- **主题文档（`.theme.json`）**：定义字体链（`fonts`）、颜色/数值变量（`tokens`）、贴图与图集注册表（`images`）、命名自定义着色器（`shaders`）及可复用样式类（`classes`）。
- **界面文档（`.ui.json`）**：声明 `schema_version: "rge-ui/0.1"`、默认设计分辨率与 `root` 节点树。每个节点支持 `id`、`kind`（`box / row / column / stack / text / image / button / input / scroll / viewport / world_anchor`）、`class`（可组合多个样式类）、内联 `style`、`layers`、`states`、`text`、`image`、`children` 与 `action`（点击/输入提交时发出的语义事件标识）。

样式解析优先级：`Theme defaults` → `classes`（按声明顺序合并）→ `node.style` → `states[active/hover/focus/disabled]`，并支持 `$token_name` 颜色与数值引用。

## 5 Coding Agent 接口合同

所有命令同时支持 CLI 与 `agf agent stdio`，返回标准 `agf-tool/0.1` JSON：

| 命令 | 参数 | 产出与用途 |
|---|---|---|
| `asset.defringe` | `source`, `out`, `trim?` | 消除 AI 抠图边缘杂色并可选裁去透明留白 |
| `asset.slice_sheet` | `source`, `out`, `mode` (`grid`/`components`), `cols?`, `rows?`, `min-area?` | 自动切分 AI 图标/立绘表并输出切片清单 JSON |
| `asset.infer_9slice` | `source`, `out?` | 推断九宫格安全边距 `[top, right, bottom, left]` 并可选输出切线参考图 |
| `theme.extract_palette` | `source`, `out?` | 提取设计稿主色/强调色/可读文字色 Token |
| `ui.inspect` | `ui`, `theme?`, `width?`, `height?`, `scale?`, `hover?`, `active?` | 纯 CPU 排版并返回所有节点的 `layout_rect`、`visual_rect`、溢出/截断/重叠/对比度诊断 |
| `ui.render` | `ui`, `theme?`, `out`, `width?`, `height?`, `scale?`, `debug?`, `hover?`, `active?`, `time?`, `scene-project?`, `scene-snapshot?`, `scene-profile?` | 真实 GPU 离屏渲染 PNG，可选叠加 `layout,9slice,overflow,hit` 诊断层，并同帧写入 `inspect.json` |
| `ui.diff_mockup` | `actual`, `reference`, `out` | 输出实机图 vs AI 设计稿的并排图、差异热力图及分区域 RMSE/MAE/色彩偏差指标 |
| `ui.simulate` | `ui`, `theme?`, `script`, `out`, `width?`, `height?` | 按语义步骤执行 `hover / click / type / scroll / wait`，记录事件流与关键帧截图 |

## 6 战术点击模式的 UI 接口（`agf-interaction/0.1`）

玩家 UI（热键栏、头像、提示、光标、右键菜单、操作卡）由 TACTICAL-UI 线（`ag/tactical-ui`）用 egui 做；它只通过 `agf_core::tactical` 的公开接口读写，接口清单见 docs/research/interaction-contract.md §11：`TacticalSim::ui_state()`（选择、队伍、悬停信息、光标种类、瞄准状态、回合、走/跑开关）、`actions_of` / `context_actions`（动作列表）、`TacticalInput::Ui { request: UiRequest }`（选择、进入/取消瞄准、选菜单动作、切换走路、高亮、结束回合、回中）和事件总线 `sim.bus.drain()`（含 `ui:click`、`footstep:<surface>`、动作 `sfx:*` 等具名音效事件）。UI 请求与键鼠事件走同一录制/回放路径。

## 7 UI Kit（默认不丑，2026-12-01）

没有设计稿时用 UI Kit：`"theme": "kit:<parchment|ink-dark|clean-light|hud-sci>"` 生成完整主题（OKLCH 色板 → 语义颜色角色、间距/字号/圆角刻度、全部样式类），`"use": "<组件>"` 在加载期展开为普通节点，`"schema_version": "rge-ui/0.2"` 开启严格模式与设计 lint。Rust 底座（主题、颜色角色、刻度、图标、lint，`$token` 解析）在 `crates/rge-ui/src/kit/`；组件库与屏幕原型是 Luau：`crates/rge-ui/luau/kit.luau`（`include_str!` 内嵌，`RGE_UI_KIT_DIR` 可覆盖以热改）。界面可直接写成 `.ui.luau`（返回文档表，`kit.Panel{...}`、`kit.define` 自定义组件、`require("./x")`），宿主监视脚本和它 require 的所有模块，改动即热更新。沙盒 VM 见 `kit/luau.rs`。CPU 预览与评分在 `crates/rge-ui-raster`（`rge-ui-preview`）。agent 用法见 `docs/agents/skills/rge-ui-design/SKILL.md`，设计见 `docs/handoff/ui/UI_DESIGN_v1.md`。`rge-ui/0.1` 文档行为不变。
