---
name: rge-ui-design
description: Build rge-ui screens that look decent without a mockup — write a brief, pick a screen archetype, fill slots with kit components and built-in icons, then render and fix until `rge-ui-preview` scores ≥ 90 with no errors. New screens are written in Luau (`.ui.luau`, hot-reloads); `.ui.json` still works. Use for any new or changed UI screen.
---

# rge UI 设计技能（给 agy / Codex / grok / Claude）

**一句话**：不要自己设计。写简报 → 选原型 → 往插槽里放组件 → 渲染自查 → 按提示改。
界面好不好看由主题和组件决定，你只负责"放什么信息、哪个最重要"。

## 1 工作流（按顺序，不要跳步）

0. **写简报 `brief`**（v2，相当于 DESIGN.md，写在文件顶层）：

   ```json
   "brief": {
     "job": "这屏玩家要完成什么（一句话）",
     "primary": "最主要那个操作的按钮文字",
     "mood": "风格词，如 中世纪 羊皮纸",
     "density": "compact | comfortable | spacious",
     "p1": ["必须首屏可见的节点 id"],
     "p3": ["次要区域 id"]
   }
   ```

   - 写了 `mood` 就不用再写 `theme`，kit 按下表自动选包。
   - 评分会检查三件事：主按钮文字是否对上 `primary`；`p1` 是否首屏可见；`p3` 是否太抢眼。

1. **定主题**：从需求里找风格词，按下表选包。不确定就用 `clean-light`。

   | 需求里的词 | 主题 | 写法 |
   | --- | --- | --- |
   | 中世纪、羊皮纸、领主、王国、奇幻、经营、东方、武侠 | 羊皮纸 | `"theme": "kit:parchment"` |
   | 暗黑、哥特、恐怖、克苏鲁、夜晚 | 墨色暗 | `"theme": "kit:ink-dark"` |
   | 科幻、赛博、太空、战术 HUD | 科幻 | `"theme": "kit:hud-sci"` |
   | 简洁、现代、工具、编辑器、设置、后台 | 清爽 | `"theme": "kit:clean-light"` |

   换主色：`"kit:parchment?accent=%239c2a1f"`；暗色：`?mode=dark`；更紧凑：`?density=compact`。
   有设计稿时：`agf theme.extract_palette` 取色，填进 `?accent=…&neutral=…`。

2. **选原型**（整屏骨架，自带比例和边框）：

   | 原型 | 插槽 | 用于 |
   | --- | --- | --- |
   | `SimDashboard` | `topbar` `left` `center` `bottom` `right` | 模拟、经营、策略主界面 |
   | `MapFocus` | `topbar` + `top_left` `top_right` `bottom_left` `bottom_right` `top_center` `bottom_center` | 地图为主 |
   | `TacticalHud` | `top` `party` `hotbar` `log` `top_right` | BG3 式战术 |
   | `Menu` | `title` `subtitle` `items` `footer` `scene` | 主菜单、暂停 |
   | `Settings` | `title` `sections[{id,label,children}]` | 设置页 |
   | `Dialogue` | `speaker` `text` `choices` `portrait` | 剧情对话 |

3. **列信息**：每个插槽要放哪些信息，按重要性排序。每个区域最多 **一个** `primary` 按钮。

4. **填组件**：只用下面的组件。缺组件就在项目里用 `kit.define` 拼一个（见 §2.5），通用的再加到 `crates/rge-ui/luau/kit.luau`。不要在页面里手搓样式。

5. **自查**：
   ```
   RGE_UI_FONT_DIRS=<字体目录> rge-ui-preview screen.ui.json --out shot.png \
       --sizes 1280x720,1920x1080 --review review.json [--viewport-image map.png]
   ```
   - 先打开 `shot.png` 看一眼。
   - 再按终端里的 `fix:` 行改；同样的内容在 `review.json` 的 `fixes` 里，每条都写到"元素 + 属性 + 值"。
   - 有参考图（用户截图、竞品截图）时加 `--compare ref.png`：左边参考、右边你的渲染。先列出差异，再改。
   - 改完后按六项自查一遍：层级、对比、平衡、一致、对齐、邻近。
   **完成标准：每个尺寸 score ≥ 90 且 errors = 0。** 最多 4 轮；第 4 轮还不过就交出截图和 review.json，说明卡在哪。

## 2 组件速查

所有组件写成 `{ "use": "名字", ...props }`。间距 props（`gap`、`padding`）填**刻度档**（`3` = 12px），不是像素。

| 组 | 组件 | 主要 props |
| --- | --- | --- |
| 布局 | `Stack`(纵) `Inline`(横) `Grid` `Spacer` `Divider` `ScrollArea` | `gap` `align` `justify` `wrap` `columns` `fill` |
| 容器 | `Panel` `Card` `Section` `Inset` | Panel: `title` `subtitle` `actions[]` `footer[]` `variant: framed/plain`；Card: `overline` `title` `subtitle` `meta` `badge` `variant: default/selected/flat` `action` |
| 文字 | `Heading`(level 1-4) `Text` `Label` `Caption` `Overline` | `text` `tone: secondary/muted/accent/danger/success/warning` `size: xs/sm/lg/xl` `weight: medium/strong` |
| 操作 | `Button` `IconButton` `ButtonGroup` `Toolbar` | `text` `icon` `action` `variant: primary/secondary/outline/ghost/danger` `size: sm/md/lg` `block` |
| 输入 | `Tabs` `Select` `Switch`/`Checkbox` `Slider` `TextField` `Field` | `label` `help` `value` `items` `active` `min/max/step/unit` `checked` `placeholder` |
| 展示 | `Badge`/`Tag` `Dot` `Stat` `KeyValue` `Progress` `Avatar` `Icon` `EmptyState` | `tone` `solid` `items: [["键","值"]]` `delta` `value_text` |
| 列表 | `List` `ListItem` | List: `scroll` `variant: rows`（密集列表用行 + 分隔线，不用卡片）；ListItem: `icon` `overline` `title` `subtitle` `meta` `badge` `leading` `trailing` `priority: urgent/normal/read` `variant: default/unread/alert/selected/plain` `action` |
| 数值 | `Breakdown` | `title` `items: [["名目", 数值], …]` `unit` `total` `total_label`：显示"这个数怎么来的"，正数绿、负数红、自动合计 |
| 提醒 | `AlertStack`（或原型的 `alerts: [...]`） | 每项 `text` `tone: danger/warning/info` `icon` `count` `action` `tooltip`，浮在地图右上角 |
| 浮层 | `InfoCard`/`Popover` `Dialog` `Toast` | `title` `aside` `subtitle` `text` `items` `actions[]` |
| 外壳 | `TopBar` `ResourceBar` `LayerBar` `Hotbar` `Viewport` | TopBar: `title` `subtitle` `resources[{label,icon,value}]` `actions[]`（`"|"` 是分隔线）；资源带 `icon` 时名称自动进悬停提示；LayerBar: `label` `items` `active` `right[]` |

**内置图标**（矢量、随主题着色。`icon` 属性可用于 Button、IconButton、资源、Stat、Badge、ListItem、AlertStack，也可单独写 `{ "use": "Icon", "name": "coin" }`）：

`coin` `grain` `paper` `people` `crown` `seal` `scroll` `mail` `calendar` `clock` `sun` `sword` `shield` `flag` `map` `road` `eye` `scale` `quill` `bell` `warning` `info` `check` `close` `plus` `minus` `chevron-right` `chevron-left` `chevron-down` `chevron-up` `arrow-right` `search` `settings` `house` `castle` `star` `heart` `bolt` `play` `forward` `book` `layers` `user` `anchor` `chart` `d20` `inbox` `send` `more` `menu` `tree`

- 不在表里的名字按文字字形画（兼容旧写法）。
- 首屏图标不超过 40 个。

悬停提示 `tooltip` 支持 `[b]…[/b]`、`[gold]…[/gold]`、`[red]`、`[green]`、`[muted]`，颜色自动跟主题。

所有组件都可以设尺寸：`width` `height` `min_width` `max_width` `flex_grow` `fill: true`。
数据绑定照旧：`bind_text` `bind_visible` `bind_value` `bind_checked` `bind_progress`。

## 2.5 用 Luau 写界面（推荐，2026-12-01 起）

架构：**Rust 是底座**（节点、布局、绘制、主题与颜色角色、矢量图标、lint/评分），**界面全在 Luau**：组件库 `crates/rge-ui/luau/kit.luau`、屏幕原型、项目组件、具体界面。改 `.luau` 文件即热更新，不用重新编译。

```lua
-- screen.ui.luau
local kit = require("@kit")
require("./components/court")          -- 项目组件（同目录内的相对路径）

local letters = { { kind = "审计急报", title = "西南海湾镇账目与实报不符", state = "urgent" }, … }
local inbox = {}
for i, l in ipairs(letters) do
    table.insert(inbox, kit.Dispatch({ id = "letter_" .. i, kind = l.kind, title = l.title, state = l.state }))
end

return kit.doc({
    brief = { job = "…", primary = "颁布税率法案", mood = "中世纪 羊皮纸", p1 = { "inbox" } },
    theme = "kit:parchment",
    root = kit.SimDashboard({ left = { kit.Panel({ id = "inbox", title = "收件箱",
        children = { kit.List({ variant = "rows", scroll = true, children = inbox }) } }) }, … }),
})
```

- `kit.<组件>{...}` 和 JSON 的 `{ "use": "组件", ... }` 完全等价；`kit.doc{}` 自动设 `rge-ui/0.2`。
- 数据驱动：用循环、表、函数从数据生成列表，别复制粘贴 10 个节点。
- **项目组件**：`kit.define("名字", function(node, p) return kit.ListItem({...}) end)`，返回 kit 组件或原始节点；之后像内置组件一样用（`kit.名字{...}` 或 JSON 里 `"use"`）。`p.str/str_or/get/b/f/id` 读 props。复制宿主传来的表用 `kit.copy(t)`（不要 `table.clone`）。
- 想让评分看到主按钮，主按钮要写成 `kit.Button{ variant = "primary", ... }` 节点（可以作为 prop 传给项目组件）。
- JSON 界面也能用项目组件：顶层写 `"modules": ["./components/court"]`。
- 沙盒：没有 `os`/`io`/`debug`/`loadstring`；`require` 只认 `@kit` 和文档目录内的 `./相对路径`；有内存和步数上限（死循环会报错而不是卡死）。
- 改组件库本身：设 `RGE_UI_KIT_DIR=<目录>`（里面放 `kit.luau`）后，运行中的界面直接热更新；不设则用编译进去的版本。
- 预览、评分命令不变：`rge-ui-preview screen.ui.luau --out shot.png --review review.json`。

## 3 十条规矩

1. 一屏一个焦点。强调色（primary）只给最主要的那个操作和"当前选中"。
2. 告警用 `tone: danger` / `variant: alert`，不要用 primary 色表示危险。
3. 列表项用 `ListItem`（或包一层 ListItem 的项目组件），别拼字符串；"人口 2520 人 | 粮价 100 文" 这种写成 `KeyValue` 或 `InfoCard.items`。
4. 同类东西长一样：同一个列表里的项用同一种 variant（未读/告警除外）。
5. 标题用 `Heading` 或 `Panel.title`，别把正文加粗当标题。
6. 长列表 `List` 加 `"scroll": true`，放在 `Panel` 里会自动撑满。
7. 次要操作用 `secondary` / `outline` / `ghost`；顶栏里的按钮会自动变成深色外壳样式。
8. 不写颜色、不写像素间距、不写字号。真的必须写，用 `$token`（`$space.3`、`$text.lg`、`$surface.raised`）。
9. 真要越界：`"style_unsafe": { …, "reason": "为什么" }`。没有 reason 会扣分。
10. 先删再加：信息多就分 `Tabs` 或折到 `Section`，不要缩小字号硬塞。

## 3.5 禁止项（"AI 味"清单，lint 会抓）

- **不用 emoji**：用内置图标。（EMOJI_IN_TEXT）
- **不用占位文案**：lorem、xxx、TODO、测试文本、张三李四、Acme。写贴合游戏的假数据：地名、人名、数额、日期。（PLACEHOLDER_TEXT）
- **不写营销套话**：赋能、一站式、极致、无缝、开启……之旅、Elevate、Seamless。写"动词 + 对象"，比如"颁布政令"。（AI_COPY）
- **卡片不堆墙**：同一处 5 张以上同级卡片要改成 `List variant: rows`。（CARD_WALL）
- **卡片不套卡片**：内层用 `Inset` 或行。（CARD_IN_CARD）
- **资源要有图标**：只有字的资源栏扫一眼抓不住。（ICONLESS_RESOURCES）
- **不做视觉噱头**：渐变大横幅、三张等宽"特性卡"一排、霓虹光晕、纯黑纯白、旋转加载圈都不要。加载用进度条或骨架。
- **紧急事项要提出来**：放进 `alerts` 浮在地图上，别只埋在列表里。

## 4 严格模式

文件写 `"schema_version": "rge-ui/0.2"` 即开启：裸颜色、离刻度的间距/字号/圆角、拼错的样式键都是 **error**。新界面一律用 0.2。

## 5 范例

- `examples/ui-kit/lord-council.ui.luau` + `components/court.luau` —— 领主议事沙盘（Luau 写法全套：数据驱动收件箱、项目组件、简报、图标、行式列表、提醒栈、数值拆解）
- `examples/ui-kit/main-menu.ui.json` / `settings.ui.json` / `tactical-hud.ui.json` / `dialogue.ui.json`
- 主题切换看效果：`--theme examples/ui-kit/themes/<pack>.theme.json`

展开后的真实节点树：设 `RGE_UI_DUMP_EXPANDED=out.json` 再跑一次预览。

## 6 反例（不要这样）

- 每张卡片都用朱红 2px 边框 → 红色失去含义（用 `List variant: rows` + `priority: urgent` 的左侧竖条）。
- 收件箱 6 张一样重的卡片 → 行式列表；急件 `urgent`，已读 `read`（自动变灰）。
- 资源栏写"银 8672 文" → `{ "label": "库银", "icon": "coin", "value": "8672 文" }`。
- 顶栏 14 个按钮三种样式 → 用 `ButtonGroup` 分组 + `"|"` 分隔，最多一个 primary。
- 标题和正文同字号同字重 → `Panel.title` 自动是 h3，正文默认 base。
- 下拉/滑条用系统默认样式 → 用 `Select` / `Slider`，随主题。
