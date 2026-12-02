--!nonstrict
-- 领主议事沙盘 — a screen written in Luau. Rust draws it; this file only says what is on screen.
-- Edit and save: the host hot-reloads it (and ./components/court.luau) without a rebuild.
local kit = require("@kit")
require("./components/court")

local letters = {
	{ kind = "审计急报", title = "西南海湾镇账目与实报不符", from = "审计官", eta = "路程 1 日", state = "urgent", id = 3 },
	{ kind = "地方呈报", title = "东北原麦乡第 1 期地情账卷", from = "东北原麦乡管事", eta = "路程 2 日", state = "unread", id = 1 },
	{ kind = "地方呈报", title = "东南河修道院镇地情账卷", from = "修道院镇管事", eta = "路程 2 日", state = "unread", id = 2 },
	{ kind = "传闻申诉", title = "麦乡佃户联名申诉粮价", from = "佃户代表", eta = "已拆封", state = "read", id = 5 },
	{ kind = "地方呈报", title = "东北谷集市镇地情账卷", from = "集市镇管事", eta = "已拆封", state = "read", id = 4 },
}

local inbox = {}
local unread = 0
for _, l in ipairs(letters) do
	if l.state ~= "read" then
		unread += 1
	end
	table.insert(inbox, kit.Dispatch({
		kind = l.kind, title = l.title, from = l.from, eta = l.eta, state = l.state,
		action = "inbox.open:" .. l.id,
	}))
end

return kit.doc({
	title = "领主议事沙盘",
	brief = {
		job = "领主每天在这屏读廷臣文书、看沙盘、起草并颁布政令",
		primary = "颁布税率法案",
		mood = "中世纪 领主 羊皮纸 文书",
		density = "comfortable",
		p1 = { "inbox", "app.view", "edicts" },
		p3 = { "layers" },
	},
	root = kit.SimDashboard({
		id = "app",
		topbar = {
			title = "西北港堡领主",
			subtitle = "第 2 年 · 秋季第 58 日 · 12°C",
			resources = {
				{ label = "朝会倒计时", icon = "calendar", value = "35 日" },
				{ label = "库银", icon = "coin", value = "8672 文", bind_text = "res.silver" },
				{ label = "存粮", icon = "grain", value = "0" },
				{ label = "公文纸", icon = "paper", value = "240" },
				{ label = "直辖人口", icon = "people", value = "2520" },
			},
			actions = {
				kit.ButtonGroup({ children = {
					kit.Button({ text = "推进", icon = "play", variant = "primary", size = "sm", action = "time.advance" }),
					kit.Button({ text = "+1 日", size = "sm", action = "time.1d" }),
					kit.Button({ text = "+7 日", size = "sm", action = "time.7d" }),
					kit.Button({ text = "下季", icon = "forward", size = "sm", action = "time.season" }),
				} }),
				"|",
				kit.Button({ text = "总览", icon = "map", variant = "ghost", size = "sm", action = "view.overview" }),
				kit.Button({ text = "宫廷 9", icon = "crown", variant = "ghost", size = "sm", action = "view.court" }),
				kit.IconButton({ icon = "settings", label = "复盘与设置", size = "sm", action = "view.replay" }),
			},
		},
		alerts = {
			{ text = "西南海湾镇账目不符", tone = "danger", icon = "scale", action = "inbox.open:3",
				tooltip = "[b]审计急报[/b]\n实收与地情账卷差 [red]412 文[/red]，审计官请求调阅。" },
			{ text = "存粮告罄", tone = "warning", icon = "grain", count = 2, action = "view.grain",
				tooltip = "两处直辖地存粮为 0，[gold]下季[/gold]前需调拨或开仓。" },
		},
		left = {
			kit.Panel({
				id = "inbox", title = "廷臣文书案头", subtitle = "收件箱 · " .. unread .. " 份未拆封",
				actions = { kit.Button({ text = "全部入账", variant = "outline", size = "sm", action = "inbox.open_all" }) },
				children = {
					kit.Tabs({ id = "inbox_tabs", size = "sm", items = { "全部", "未拆封", "账卷", "申诉", "急报" }, active = 0 }),
					kit.List({ id = "inbox_list", variant = "rows", scroll = true, children = inbox }),
				},
				footer = {
					kit.Switch({ id = "auto_open", label = "总管自动归档", checked = false }),
					kit.Spacer(),
					kit.Button({ text = "拆封最新", icon = "inbox", size = "sm", action = "inbox.open_latest" }),
				},
			}),
		},
		center = {
			scene = "main",
			bottom_left = {
				kit.InfoCard({ id = "place_card", title = "西北港堡 · 直辖领", aside = "驻地实时",
					subtitle = "来源：开局地籍调查卷（Extenta）",
					items = { { "人口", "2520 人" }, { "粮价", "100 文" }, { "饥户", "0 户" }, { "欠缴", "—" } },
					width = 340 }),
			},
		},
		bottom = {
			id = "layers",
			label = "沙盘图层",
			items = { "地形与季节", "已知粮价", "商路与阻滞", "情报鲜度", "税权与欠缴", "审计与冲突" },
			active = 0,
		},
		right = {
			kit.Panel({
				id = "edicts", title = "政令起草与用印台", subtitle = "书吏誊写后遣信使沿路送达", scroll = true,
				children = {
					kit.Tabs({ id = "edict_tabs", size = "sm", items = { "税赋", "审计", "赈济", "历法" }, active = 0 }),
					kit.Select({ id = "target", label = "受令地", value = "西北海湾镇（直辖领）", action = "edict.target" }),
					kit.EdictSection({ id = "tax", title = "税率与关津费",
						children = {
							kit.Select({ id = "tax_kind", value = "地税（千分比）", action = "edict.tax_kind" }),
							kit.Slider({ id = "tax_rate", value = 120, min = 0, max = 300, unit = "‰" }),
							kit.Breakdown({ id = "tax_forecast", title = "预计每季税入", unit = " 文", items = {
								{ "地税 120‰", 3120 }, { "关津费", 860 }, { "欠缴折损", -420 }, { "修道院豁免", -300 },
							} }),
						},
						button = kit.Button({ text = "颁布税率法案", icon = "seal", variant = "primary", block = true, action = "edict.tax",
							tooltip = "宣令法案（Statuta · Voce Preconia）\n须抵埠后待宣令日口头宣读生效" }),
					}),
					kit.Divider(),
					kit.EdictSection({ id = "assize", title = "面包 / 麦酒公定限价",
						children = {
							kit.Switch({ id = "assize_on", label = "启用限价", checked = true }),
							kit.Slider({ id = "assize_price", value = 135, min = 50, max = 300, unit = " 文" }),
						},
						button = kit.Button({ text = "颁布公定麦价令", variant = "outline", action = "edict.assize" }),
					}),
					kit.Divider(),
					kit.Inline({ id = "corvee", justify = "space_between", children = {
						kit.Switch({ id = "corvee_on", label = "农忙强制出工令", checked = true }),
						kit.Button({ text = "下发", icon = "send", size = "sm", action = "edict.corvee" }),
					} }),
				},
				footer = {
					kit.Icon({ name = "road", tone = "muted" }),
					kit.Text({ text = "在途与已颁政令 0", size = "sm", tone = "secondary" }),
				},
			}),
		},
	}),
})
