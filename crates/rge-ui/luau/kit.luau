--!nonstrict
-- rge UI Kit, written in Luau.
--
-- Split of responsibilities:
--   Rust (rge-ui)  : node primitives, layout, painting, input state, theme generation (colour roles,
--                    spacing/type scales, style classes), vector icon paths, design lint + review.
--   Luau (this file): every component and screen archetype — how a Panel, a ListItem or a
--                    SimDashboard is put together from primitives. Projects add or override
--                    components with `kit.define`, and screens are plain `.ui.luau` files.
--
-- A kit node is a table with `use = "<Name>"`. `kit.<Name>{...}` just tags a props table, so a
-- screen stays declarative (the design lint reads it as written); `kit.expand` turns the whole tree
-- into primitive nodes. Spacing/size values are emitted as `$token` strings that Rust resolves
-- against the active theme, so this file never needs the theme itself.

local kit = {}

--- Shallow copy that also works on host-made arrays (which carry a protected metatable).
local function copy(t)
	local out = {}
	for k, v in pairs(t) do
		out[k] = v
	end
	return out
end
kit.copy = copy


-- ── Registry ────────────────────────────────────────────────────────────────

local builders: { [string]: (any, any) -> any } = {}
local order: { string } = {}
kit.ARCHETYPES = { "SimDashboard", "MapFocus", "Menu", "Settings", "Dialogue", "TacticalHud" }

--- Register (or replace) a component. `fn(props, ctx)` returns a node (kit or primitive).
function kit.define(name: string, fn)
	if builders[name] == nil then
		table.insert(order, name)
	end
	builders[name] = fn
	kit[name] = function(props)
		props = props or {}
		props.use = name
		return props
	end
end

function kit.names()
	local out = copy(order)
	return out
end

-- Expansion settings set by the host per document (pack-dependent defaults).
local env = { ornate = false, kit_theme = true }
function kit.configure(opts)
	for k, v in pairs(opts or {}) do
		env[k] = v
	end
end

-- ── Small helpers ───────────────────────────────────────────────────────────

local function isarray(t)
	return type(t) == "table" and (#t > 0 or next(t) == nil)
end

local function numstr(x)
	if type(x) == "number" then
		if x == math.floor(x) and math.abs(x) < 1e15 then
			return string.format("%d", x)
		end
		return tostring(x)
	end
	return tostring(x)
end

-- Props view: top-level keys, then `props`.
local function P(node)
	local p = {}
	function p.get(k)
		local v = node[k]
		if v == nil and type(node.props) == "table" then
			v = node.props[k]
		end
		return v
	end
	function p.str(k)
		local v = p.get(k)
		if v == nil then
			return nil
		end
		if type(v) == "string" then
			return v
		end
		if type(v) == "number" or type(v) == "boolean" then
			return numstr(v)
		end
		return nil
	end
	function p.str_or(k, d)
		return p.str(k) or d
	end
	function p.f(k)
		local v = p.get(k)
		if type(v) == "number" then
			return v
		end
		if type(v) == "string" then
			return tonumber(v)
		end
		return nil
	end
	function p.b(k)
		return p.get(k) == true
	end
	function p.id()
		return p.str("id") or ""
	end
	return p
end

local function n(id, kind, class)
	local m = { id = id, kind = kind }
	if class and class ~= "" then
		m.class = class
	end
	return m
end

local function text(id, class, t)
	local m = n(id, "text", class)
	m.text = t
	return m
end

local function with_children(m, kids)
	if #kids > 0 then
		m.children = kids
	end
	return m
end

local function style(m)
	if m.style == nil then
		m.style = {}
	end
	return m.style
end

local function pass(src, dst, keys)
	for _, k in ipairs(keys) do
		local v = src[k]
		if v == nil and type(src.props) == "table" then
			v = src.props[k]
		end
		if v ~= nil then
			dst[k] = v
		end
	end
end

local function extend(a, b)
	for _, x in ipairs(b) do
		table.insert(a, x)
	end
	return a
end

local function tone_text(tone)
	if tone == nil or tone == "" or tone == "default" or tone == "primary" then
		return ""
	end
	return " k-text--" .. tone
end

local SPACE = {
	["0"] = true, ["0.5"] = true, ["1"] = true, ["1.5"] = true, ["2"] = true, ["3"] = true, ["4"] = true,
	["5"] = true, ["6"] = true, ["8"] = true, ["10"] = true, ["12"] = true, ["16"] = true,
}

--- Spacing step (`3`, `"3"`, `"space.3"`, `"$space.3"`) → `$space.N` token.
local function sp(v, default)
	local key
	if type(v) == "number" then
		key = numstr(v)
	elseif type(v) == "string" then
		key = v:gsub("^%$", ""):gsub("^space%.", "")
	else
		key = default
	end
	if not SPACE[key] then
		key = default
	end
	return "$space." .. key
end
kit.sp = sp

local PASS_COMMON = { "visible", "bind_visible", "tooltip", "disabled", "states", "layers", "foreground_layers" }
local SIZING = {
	"width", "height", "min_width", "min_height", "max_width", "max_height", "flex_grow", "flex_shrink",
	"position", "left", "right", "top", "bottom", "align_self", "z_index",
}

local function apply_sizing(src, dst)
	local p = P(src)
	local sizing = {}
	local any = false
	for _, k in ipairs(SIZING) do
		local v = p.get(k)
		-- Only scalars are sizing; tables under `left`/`right`/… are slot props.
		if type(v) == "number" or type(v) == "string" then
			sizing[k] = v
			any = true
		end
	end
	if p.b("fill") then
		sizing.flex_grow = 1
		sizing.flex_shrink = 1
		sizing.min_height = 0
		sizing.min_width = 0
		any = true
	end
	if type(src.style_unsafe) == "table" then
		for k, v in pairs(src.style_unsafe) do
			if k ~= "reason" then
				sizing[k] = v
				any = true
			end
		end
	end
	if type(src.style) == "table" then
		for k, v in pairs(src.style) do
			sizing[k] = v
			any = true
		end
	end
	if any then
		local s = style(dst)
		for k, v in pairs(sizing) do
			s[k] = v
		end
	end
end

local function finish(node, out)
	pass(node, out, PASS_COMMON)
	apply_sizing(node, out)
	return out
end

-- ── Expansion core ──────────────────────────────────────────────────────────

local counter = 0
local function fresh_id(hint)
	counter += 1
	local h = string.lower((hint or "n"):gsub("[^%w]", ""))
	return "k" .. h .. "_" .. counter
end

local DEFAULT_CLASS = {
	text = "k-text",
	rich_text = "k-text",
	button = "k-btn k-btn--secondary",
	input = "k-input",
	slider = "k-slider",
	switch = "k-switch",
	tab_bar = "k-tabs",
	progress_bar = "k-progress",
	scroll = "k-scroll",
}

local expand
local active_local_components = nil

expand = function(v)
	if type(v) ~= "table" or isarray(v) then
		return v
	end
	local m = v
	if m.id == nil or m.id == "" then
		m.id = fresh_id(m.use or m.kind)
	end
	local name = m.use
	if type(name) == "string" then
		local b = builders[name]
		if b ~= nil then
			local ok, out = pcall(b, m, P(m))
			if not ok then
				error(string.format("%s#%s > %s", name, m.id, tostring(out)), 0)
			end
			if type(out) == "table" and out.use ~= nil then
				if m._row and out._row == nil then
					out._row = true
				end
				out = expand(out)
			end
			return finish(m, out)
		elseif type(active_local_components) ~= "table" or active_local_components[name] == nil then
			local names = table.concat(order, ", ")
			error(string.format("unknown kit component `%s` (available: %s)", name, names), 0)
		end
	end
	if env.kit_theme and m.class == nil then
		local kind = m.kind or "box"
		local has_color = type(m.style) == "table" and m.style.color ~= nil
		local c = DEFAULT_CLASS[kind]
		if c and not ((kind == "text" or kind == "rich_text") and has_color) then
			m.class = c
		end
	end
	if type(m.children) == "table" then
		local out = {}
		for _, c in ipairs(m.children) do
			table.insert(out, expand(c))
		end
		m.children = out
	end
	return m
end
kit.expand = expand

--- Expand a whole document table in place (root only; other fields untouched).
function kit.expand_document(doc)
	counter = 0
	local prev = active_local_components
	active_local_components = type(doc.components) == "table" and doc.components or nil
	local ok, err = pcall(function()
		if type(doc.root) == "table" then
			doc.root = expand(doc.root)
		end
	end)
	active_local_components = prev
	if not ok then
		error(err, 0)
	end
	return doc
end

--- Slot prop → list of nodes. Strings become text nodes with `text_class`; "|" is a divider.
local function slot(v, id, text_class)
	if v == nil then
		return {}
	end
	local items
	if type(v) == "table" and isarray(v) then
		items = v
	else
		items = { v }
	end
	local out = {}
	for i, it in ipairs(items) do
		local idx = i - 1
		if it == "|" then
			table.insert(out, n(id .. ".sep" .. idx, "box", "k-divider-v"))
		elseif type(it) == "string" then
			table.insert(out, text(id .. ".t" .. idx, text_class, it))
		elseif type(it) == "table" then
			if it.id == nil then
				it.id = id .. "." .. idx
			end
			table.insert(out, expand(it))
		else
			table.insert(out, text(id .. ".t" .. idx, text_class, numstr(it)))
		end
	end
	return out
end
kit.slot = slot

local function children(node, id)
	return slot(node.children, id, "k-text")
end

--- A slot that may be a props table for a default component (no `use`/`kind`), a node or a list.
local function slot_as(v, id, default_use)
	if type(v) == "table" and not isarray(v) and v.use == nil and v.kind == nil then
		local o = copy(v)
		o.use = default_use
		if o.id == nil then
			o.id = id
		end
		return { expand(o) }
	end
	return slot(v, id, "k-text")
end

--- Icon primitive: Rust turns it into a vector icon (known name) or a text glyph.
local function icon(id, name, size, text_class)
	return { id = id, kind = "icon", icon = name, icon_size = size, icon_class = text_class or "" }
end
kit.icon_node = icon

local function btn_text_class(variant)
	if variant == "primary" or variant == "danger" then
		return "k-text--on-accent"
	elseif variant == "outline" then
		return "k-text--accent"
	elseif variant == "ghost" then
		return "k-text--secondary"
	elseif variant == "chrome" or variant == "chrome-ghost" then
		return "k-text--on-chrome"
	end
	return ""
end

local function size_text(size)
	if size == "sm" then
		return "k-text--xs"
	elseif size == "lg" then
		return "k-text--base"
	end
	return "k-text--sm"
end

local function badge_from(v, id)
	local t, tone, solid, o = "", "neutral", false, nil
	if type(v) == "table" then
		o = v
		t = (v.text ~= nil and numstr(v.text)) or (v.label ~= nil and numstr(v.label)) or ""
		tone = v.tone or "neutral"
		solid = v.solid == true
	else
		t = numstr(v)
	end
	local cls = "k-badge"
	if tone ~= "neutral" then
		cls ..= solid and (" k-badge--solid-" .. tone) or (" k-badge--" .. tone)
	end
	local m = n(id, "row", cls)
	local tcls
	if tone == "neutral" then
		tcls = "k-text k-text--xs k-medium k-text--secondary"
	elseif solid then
		tcls = "k-text k-text--xs k-medium k-text--on-accent"
	else
		tcls = "k-text k-text--xs k-medium k-text--" .. tone
	end
	local kids = {}
	if o then
		pass(o, m, { "bind_visible", "visible", "tooltip" })
		if type(o.icon) == "string" then
			table.insert(kids, icon(id .. ".i", o.icon, 12, tcls))
		end
	end
	if t ~= "" then
		table.insert(kids, text(id .. ".t", tcls, t))
	end
	return with_children(m, kids)
end

local function field_wrap(id, label, control, help, inline)
	local m = n(id, inline and "row" or "column", inline and "k-field-row" or "k-field")
	local kids = {}
	if label and label ~= "" then
		table.insert(kids, text(id .. ".label", "k-label", label))
	end
	table.insert(kids, control)
	if help then
		table.insert(kids, text(id .. ".help", "k-caption", help))
	end
	if inline then
		style(m).justify_content = "space_between"
	end
	return with_children(m, kids)
end

local function fmt_num(x)
	if x == math.floor(x) then
		return string.format("%d", x)
	end
	return string.format("%.1f", x)
end

--- Re-style already-expanded nodes inside dark chrome bars.
local CHROME_KEEP = {
	["k-text--on-accent"] = true, ["k-text--on-chrome"] = true, ["k-text--chrome-accent"] = true,
	["k-text--chrome-muted"] = true, ["k-text--danger"] = true, ["k-text--warning"] = true,
	["k-text--success"] = true, ["k-text--info"] = true,
}
local function chrome_text_class(c)
	if c:find("k-text--secondary", 1, true) or c:find("k-text--muted", 1, true) then
		return (c:gsub("k%-text%-%-secondary", "k-text--on-chrome"):gsub("k%-text%-%-muted", "k-text--chrome-muted"))
	elseif c:find("k-text--accent", 1, true) then
		return (c:gsub("k%-text%-%-accent", "k-text--chrome-accent"))
	end
	for w in c:gmatch("%S+") do
		if CHROME_KEEP[w] then
			return c
		end
	end
	return c .. " k-text--on-chrome"
end

local function to_chrome(nodes)
	local function walk(v)
		if type(v) ~= "table" then
			return
		end
		local c = v.class
		if v.kind == "icon" then
			v.icon_class = chrome_text_class(v.icon_class or "")
		elseif type(c) == "string" then
			if c:find("k-btn--secondary", 1, true) then
				v.class = c:gsub("k%-btn%-%-secondary", "k-btn--chrome")
			elseif c:find("k-btn--ghost", 1, true) then
				v.class = c:gsub("k%-btn%-%-ghost", "k-btn--chrome-ghost")
			elseif c:find("k-divider-v", 1, true) and not c:find("--chrome", 1, true) then
				v.class = c .. " k-divider-v--chrome"
			elseif c:sub(1, 6) == "k-text" or c:sub(1, 7) == "k-icon " then
				v.class = chrome_text_class(c)
			end
		end
		if type(v.children) == "table" then
			for _, ch in ipairs(v.children) do
				walk(ch)
			end
		end
	end
	for _, x in ipairs(nodes) do
		walk(x)
	end
	return nodes
end

-- ── Layout ──────────────────────────────────────────────────────────────────

local function stack(node, p, row)
	local id = p.id()
	local m = n(id, row and "row" or "column", "")
	local s = style(m)
	s.gap = sp(p.get("gap"), row and "2" or "3")
	if p.get("padding") ~= nil then
		s.padding = sp(p.get("padding"), "0")
	end
	s.align_items = p.str_or("align", row and "center" or "stretch")
	if p.str("justify") then
		s.justify_content = p.str("justify")
	end
	if p.b("wrap") then
		s.flex_wrap = true
	end
	s.flex_shrink = 0
	return with_children(m, children(node, id))
end
kit.define("Stack", function(node, p)
	return stack(node, p, false)
end)
kit.define("Inline", function(node, p)
	return stack(node, p, true)
end)

kit.define("Spacer", function(node, p)
	local m = n(p.id(), "box", "k-fill")
	style(m).pointer_events = "none"
	return m
end)

kit.define("Divider", function(node, p)
	local id = p.id()
	local variant = p.str("variant") or ((env.ornate and not p.b("vertical")) and "ornate" or "default")
	if p.b("vertical") then
		return n(id, "box", p.b("chrome") and "k-divider-v k-divider-v--chrome" or "k-divider-v")
	elseif variant == "ornate" then
		local m = n(id, "row", "")
		local s = style(m)
		s.align_items = "center"
		s.gap = "$space.2"
		s.flex_shrink = 0
		s.width = "100%"
		return with_children(m, {
			n(id .. ".l", "box", "k-rule-line"),
			n(id .. ".o", "box", "k-ornament"),
			n(id .. ".r", "box", "k-rule-line"),
		})
	end
	return n(id, "box", variant == "strong" and "k-divider k-divider--strong" or "k-divider")
end)

kit.define("ScrollArea", function(node, p)
	local id = p.id()
	local m = n(id, "scroll", "k-scroll")
	if p.get("gap") ~= nil then
		style(m).gap = sp(p.get("gap"), "2")
	end
	return with_children(m, children(node, id))
end)

kit.define("Grid", function(node, p)
	local id = p.id()
	local m = n(id, "grid", "")
	local s = style(m)
	s.columns = math.floor(p.f("columns") or 2)
	s.gap = sp(p.get("gap"), "3")
	s.flex_shrink = 0
	return with_children(m, children(node, id))
end)

-- ── Containers ──────────────────────────────────────────────────────────────

local function panel(node, p, is_panel)
	local id = p.id()
	local variant = p.str_or("variant", "framed")
	local m = n(id, "column", is_panel and ("k-panel k-panel--" .. variant) or "k-section")
	local kids = {}
	local actions = slot(p.get("actions"), id .. ".actions", "k-caption")
	local title = p.str("title")
	if title then
		local head = n(id .. ".head", "row", "k-panel-header")
		local titles = { text(id .. ".title", is_panel and "k-h3" or "k-h4", title) }
		if p.str("subtitle") then
			table.insert(titles, text(id .. ".subtitle", "k-caption", p.str("subtitle")))
		end
		local tcol = n(id .. ".titles", "column", "k-fill")
		style(tcol).gap = "$space.0.5"
		local hk = { with_children(tcol, titles) }
		if #actions > 0 then
			table.insert(hk, with_children(n(id .. ".actionsrow", "row", "k-toolbar"), actions))
		end
		style(head).align_items = "center"
		table.insert(kids, with_children(head, hk))
		if is_panel then
			table.insert(kids, expand({ use = "Divider", id = id .. ".rule" }))
		end
	end
	local body = children(node, id .. ".body")
	if is_panel then
		-- `scroll = true` keeps long bodies from running into the footer.
		local b = p.b("scroll") and n(id .. ".body", "scroll", "k-panel-body k-panel-body--scroll")
			or n(id .. ".body", "column", "k-panel-body")
		table.insert(kids, with_children(b, body))
	else
		extend(kids, body)
	end
	local footer = slot(p.get("footer"), id .. ".footer", "k-caption")
	if #footer > 0 then
		table.insert(kids, with_children(n(id .. ".footer", "row", "k-panel-footer"), footer))
	end
	return with_children(m, kids)
end
kit.define("Panel", function(node, p)
	return panel(node, p, true)
end)
kit.define("Section", function(node, p)
	return panel(node, p, false)
end)

kit.define("Card", function(node, p)
	local id = p.id()
	local variant = p.str_or("variant", "default")
	local cls = "k-card"
	if variant ~= "default" then
		cls ..= " k-card--" .. variant
	end
	if p.get("action") ~= nil and variant == "default" then
		cls ..= " k-card--interactive"
	end
	local m = n(id, "column", cls)
	pass(node, m, { "action", "toggle_target" })
	local kids = {}
	if p.str("overline") then
		table.insert(kids, text(id .. ".overline", "k-overline", p.str("overline")))
	end
	if p.str("title") then
		local title = text(id .. ".title", "k-h4", p.str("title"))
		if p.get("badge") ~= nil then
			local row = n(id .. ".titlerow", "row", "")
			local s = style(row)
			s.gap = "$space.2"
			s.align_items = "center"
			table.insert(kids, with_children(row, { title, badge_from(p.get("badge"), id .. ".badge") }))
		else
			table.insert(kids, title)
		end
	end
	if p.str("subtitle") then
		table.insert(kids, text(id .. ".subtitle", "k-text k-text--sm k-text--secondary", p.str("subtitle")))
	end
	extend(kids, children(node, id))
	if p.str("meta") then
		table.insert(kids, text(id .. ".meta", "k-caption", p.str("meta")))
	end
	return with_children(m, kids)
end)

kit.define("Inset", function(node, p)
	local id = p.id()
	return with_children(n(id, "column", "k-inset"), children(node, id))
end)

-- ── Text ────────────────────────────────────────────────────────────────────

local HEADINGS = { "k-h1", "k-h2", "k-h3", "k-h4" }
kit.define("Heading", function(node, p)
	local level = math.clamp(math.floor(p.f("level") or 2), 1, 4)
	local m = n(p.id(), "text", HEADINGS[level] .. tone_text(p.str_or("tone", "")))
	m.text = p.str_or("text", "")
	pass(node, m, { "bind_text" })
	return m
end)

local function textlike(base)
	return function(node, p)
		local cls = base
		if p.str("size") then
			cls ..= " k-text--" .. p.str("size")
		end
		cls ..= tone_text(p.str_or("tone", ""))
		local w = p.str("weight")
		if w == "strong" or w == "bold" or w == "semibold" then
			cls ..= " k-strong"
		elseif w == "medium" then
			cls ..= " k-medium"
		end
		local a = p.str("align")
		if a == "center" then
			cls ..= " k-text--center"
		elseif a == "right" then
			cls ..= " k-text--right"
		end
		local m = n(p.id(), p.b("rich") and "rich_text" or "text", cls)
		m.text = p.str_or("text", "")
		pass(node, m, { "bind_text" })
		return m
	end
end
kit.define("Text", textlike("k-text"))
kit.define("Label", textlike("k-label"))
kit.define("Caption", textlike("k-caption"))
kit.define("Overline", textlike("k-overline"))

-- ── Actions ─────────────────────────────────────────────────────────────────

local function button(node, p, icon_only)
	local id = p.id()
	local variant = p.str_or("variant", icon_only and "ghost" or "secondary")
	local size = p.str_or("size", "md")
	local cls = "k-btn k-btn--" .. variant
	if size ~= "md" then
		cls ..= " k-btn--" .. size
	end
	if icon_only then
		cls ..= " k-btn--icon k-btn--icon-" .. size
	end
	if p.b("block") then
		cls ..= " k-btn--block"
	end
	local m = n(id, "button", cls)
	pass(node, m, { "action", "toggle_target", "bind_text" })
	local label = p.str("text") or p.str("label")
	local ic = p.str("icon")
	local isz = (size == "sm" and 14) or (size == "lg" and 18) or 16
	local col = btn_text_class(variant)
	if ic and icon_only then
		if p.str("label") and m.tooltip == nil then
			m.tooltip = p.str("label")
		end
		return with_children(m, { icon(id .. ".icon", ic, isz + 2, col) })
	elseif ic and label then
		return with_children(m, {
			icon(id .. ".icon", ic, isz, col),
			text(id .. ".label", "k-text " .. col .. " k-medium " .. size_text(size), label),
		})
	elseif label then
		-- The painter centres leaf button text; left-aligned rows carry the label as a child.
		local st = node.style
		if type(st) == "table" and st.justify_content == "start" then
			return with_children(m, { text(id .. ".label", "k-text " .. col .. " k-medium " .. size_text(size), label) })
		end
		m.text = label
	end
	return m
end
kit.define("Button", function(node, p)
	return button(node, p, false)
end)
kit.define("IconButton", function(node, p)
	return button(node, p, true)
end)

local function toolbar(gap)
	return function(node, p)
		local id = p.id()
		local m = n(id, "row", "k-toolbar")
		if gap then
			style(m).gap = gap
		end
		return with_children(m, children(node, id))
	end
end
kit.define("Toolbar", toolbar(nil))
kit.define("ButtonGroup", toolbar("$space.1"))

-- ── Inputs ──────────────────────────────────────────────────────────────────

kit.define("Tabs", function(node, p)
	local m = n(p.id(), "tab_bar", "k-tabs")
	local tabs = {}
	for i, it in ipairs(p.get("items") or {}) do
		if type(it) == "string" then
			table.insert(tabs, { id = "t" .. (i - 1), label = it })
		else
			table.insert(tabs, it)
		end
	end
	local a = p.get("active")
	if a ~= nil then
		m.active_tab = type(a) == "number" and ("t" .. numstr(a)) or tostring(a)
	end
	m.tabs = tabs
	pass(node, m, { "action" })
	if p.str("size") == "sm" then
		local s = style(m)
		s.height = "$size.sm"
		s.font_size = "$text.xs"
	end
	return m
end)

kit.define("Select", function(node, p)
	local id = p.id()
	local small = p.str("size") == "sm"
	local m = n(id, "button", small and "k-select k-select--sm" or "k-select")
	pass(node, m, { "action" })
	local vt = n(id .. ".value", "text", small and "k-text k-text--xs" or "k-text k-text--sm")
	vt.text = p.str("value") or p.str("placeholder") or ""
	pass(node, vt, { "bind_text" })
	local sel = with_children(m, { vt, text(id .. ".chev", "k-icon", "▾") })
	if p.str("label") then
		return field_wrap(id, p.str("label"), sel, p.str("help"), p.b("inline"))
	end
	return sel
end)

local function switch(node, p)
	local id = p.id()
	local sw = n(id .. ".control", "switch", "k-switch")
	pass(node, sw, { "checked", "bind_checked", "action" })
	local kids = { sw }
	if p.str("label") then
		table.insert(kids, text(id .. ".label", "k-text k-text--sm", p.str("label")))
	end
	if p.str("help") then
		table.insert(kids, text(id .. ".help", "k-caption", p.str("help")))
	end
	return with_children(n(id, "row", "k-field-row"), kids)
end
kit.define("Switch", switch)
kit.define("Checkbox", switch)

kit.define("Slider", function(node, p)
	local id = p.id()
	local s = n(id .. ".control", "slider", "k-slider")
	pass(node, s, { "value", "min", "max", "step", "bind_value", "action" })
	local kids = { s }
	if p.get("value") ~= nil or p.get("unit") ~= nil then
		local v = p.get("value")
		local vt = n(id .. ".valuetext", "text", "k-text k-text--sm k-numeric")
		vt.text = (v ~= nil and numstr(v) or "") .. p.str_or("unit", "")
		pass(node, vt, { "bind_text" })
		table.insert(kids, with_children(n(id .. ".valuebox", "row", "k-value-box"), { vt }))
	end
	local row = with_children(n(id .. ".row", "row", "k-field-row"), kids)
	if p.str("label") then
		return field_wrap(id, p.str("label"), row, p.str("help"), false)
	end
	row.id = id
	return row
end)

kit.define("TextField", function(node, p)
	local id = p.id()
	local i = n(id .. ".input", "input", "k-input")
	pass(node, i, { "placeholder", "multiline", "bind_text", "action" })
	if p.str("value") then
		i.text = p.str("value")
	end
	if p.str("label") then
		return field_wrap(id, p.str("label"), i, p.str("help"), false)
	end
	i.id = id
	return i
end)

kit.define("Field", function(node, p)
	local id = p.id()
	local body = children(node, id .. ".body")
	local inner = #body == 1 and body[1] or with_children(n(id .. ".body", "column", "k-field"), body)
	return field_wrap(id, p.str_or("label", ""), inner, p.str("help"), p.b("inline"))
end)

-- ── Display ─────────────────────────────────────────────────────────────────

local function badge(node, p)
	return badge_from(node, p.id())
end
kit.define("Badge", badge)
kit.define("Tag", badge)

kit.define("Dot", function(node, p)
	return n(p.id(), "box", "k-dot k-dot--" .. p.str_or("tone", "accent"))
end)

kit.define("Stat", function(node, p)
	local id = p.id()
	local cap = text(id .. ".label", "k-caption", p.str_or("label", ""))
	local head = cap
	if p.str("icon") then
		local r = n(id .. ".head", "row", "")
		local s = style(r)
		s.gap = "$space.1"
		s.align_items = "center"
		head = with_children(r, { icon(id .. ".icon", p.str("icon"), 14, "k-text--muted"), cap })
	end
	local v = n(id .. ".value", "text", "k-stat-value")
	v.text = p.str_or("value", "—")
	pass(node, v, { "bind_text" })
	local kids = { head, v }
	local d = p.str("delta")
	if d then
		local tone = p.str("tone")
		if not tone then
			local neg = d:sub(1, 1) == "-" or d:sub(1, 3) == "−" or d:sub(1, 3) == "↓"
			tone = neg and "danger" or "success"
		end
		table.insert(kids, text(id .. ".delta", "k-text k-text--xs k-medium k-text--" .. tone, d))
	end
	return with_children(n(id, "column", "k-stat"), kids)
end)

kit.define("KeyValue", function(node, p)
	local id = p.id()
	local kids = {}
	for i, it in ipairs(p.get("items") or {}) do
		local idx = i - 1
		local k, v, tone, bind = "", "", nil, nil
		if type(it) == "table" and isarray(it) then
			k = it[1] ~= nil and numstr(it[1]) or ""
			v = it[2] ~= nil and numstr(it[2]) or ""
		elseif type(it) == "table" then
			k = numstr(it.key or it.label or "")
			v = it.value ~= nil and numstr(it.value) or ""
			tone = it.tone
			bind = it.bind_text
		else
			k = numstr(it)
		end
		local vt = n(id .. "." .. idx .. ".v", "text", "k-text k-text--sm k-numeric" .. tone_text(tone or ""))
		vt.text = v
		if bind ~= nil then
			vt.bind_text = bind
		end
		table.insert(kids, with_children(n(id .. "." .. idx, "column", "k-kv-item"), {
			text(id .. "." .. idx .. ".k", "k-caption", k),
			vt,
		}))
	end
	return with_children(n(id, "row", "k-kv"), kids)
end)

kit.define("Progress", function(node, p)
	local id = p.id()
	local tone = p.str_or("tone", "accent")
	local bar = n(id .. ".bar", "progress_bar", tone == "accent" and "k-progress" or ("k-progress k-progress--" .. tone))
	pass(node, bar, { "value", "bind_progress" })
	if p.str("label") then
		local head = n(id .. ".head", "row", "")
		style(head).justify_content = "space_between"
		local hk = { text(id .. ".label", "k-label", p.str("label")) }
		if p.str("value_text") then
			table.insert(hk, text(id .. ".valuetext", "k-text k-text--sm k-numeric", p.str("value_text")))
		end
		return with_children(n(id, "column", "k-field"), { with_children(head, hk), bar })
	end
	bar.id = id
	return bar
end)

kit.define("Avatar", function(node, p)
	local id = p.id()
	local m = n(id, "row", "k-avatar")
	if p.str("image") then
		m.image = p.str("image")
		style(m).fit = "cover"
		return m
	end
	local t = p.str_or("text", "")
	if t == "" then
		t = "?"
	end
	local second = utf8.offset(t, 2)
	local initial = second and t:sub(1, second - 1) or t
	return with_children(m, { text(id .. ".t", "k-text k-text--sm k-strong k-text--accent", initial) })
end)

kit.define("Icon", function(node, p)
	local tone = p.str_or("tone", "")
	local name = p.str("name") or p.str("glyph") or p.str("icon") or "◆"
	local sz = p.str("size")
	local size = (sz == "sm" and 14) or (sz == "lg" and 20) or (sz == "xl" and 24) or 16
	local cls = tone == "" and "k-text--secondary" or (tone_text(tone):gsub("^ ", ""))
	return icon(p.id(), name, size, cls)
end)

kit.define("EmptyState", function(node, p)
	local id = p.id()
	local kids = { text(id .. ".title", "k-h4 k-text--center", p.str_or("title", "暂无内容")) }
	if p.str("text") then
		table.insert(kids, text(id .. ".text", "k-caption k-text--center", p.str("text")))
	end
	extend(kids, slot(p.get("actions"), id .. ".actions", "k-caption"))
	return with_children(n(id, "column", "k-empty"), kids)
end)

--- Victoria 3 style: where a number comes from.
kit.define("Breakdown", function(node, p)
	local id = p.id()
	local kids = {}
	if p.str("title") then
		table.insert(kids, text(id .. ".title", "k-label", p.str("title")))
	end
	local unit = p.str_or("unit", "")
	local sum, all_numeric = 0, true
	for i, it in ipairs(p.get("items") or {}) do
		local idx = i - 1
		local label, val, tone
		if type(it) == "table" and isarray(it) then
			label, val = numstr(it[1] or ""), it[2]
		elseif type(it) == "table" then
			label, val, tone = numstr(it.label or ""), it.value, it.tone
		end
		if label ~= nil then
			local num = type(val) == "number" and val
				or (type(val) == "string" and tonumber((val:gsub("−", "-"):gsub("%+", ""):gsub("^%s+", ""))))
				or nil
			local shown
			if type(val) == "number" then
				shown = (val > 0 and "+" or (val < 0 and "−" or "")) .. fmt_num(math.abs(val)) .. unit
			else
				shown = val ~= nil and numstr(val) or ""
			end
			if num then
				sum += num
			else
				all_numeric = false
			end
			if not tone then
				tone = (num and num > 0 and "success") or (num and num < 0 and "danger") or "secondary"
			end
			table.insert(kids, with_children(n(id .. "." .. idx, "row", "k-breakdown-row"), {
				text(id .. "." .. idx .. ".k", "k-text k-text--sm k-text--secondary", label),
				text(id .. "." .. idx .. ".v", "k-text k-text--sm k-numeric k-text--" .. tone, shown),
			}))
		end
	end
	local total = p.str("total") or (all_numeric and (fmt_num(sum) .. unit)) or nil
	if total then
		table.insert(kids, n(id .. ".rule", "box", "k-divider"))
		table.insert(kids, with_children(n(id .. ".total", "row", "k-breakdown-row"), {
			text(id .. ".total.k", "k-text k-text--sm k-strong", p.str_or("total_label", "合计")),
			text(id .. ".total.v", "k-text k-text--sm k-numeric", total),
		}))
	end
	return with_children(n(id, "column", "k-breakdown"), kids)
end)

-- ── Lists ───────────────────────────────────────────────────────────────────

kit.define("List", function(node, p)
	local id = p.id()
	local scroll = p.b("scroll") or (p.get("scroll") == nil and p.b("fill"))
	local rows = p.str("variant") == "rows"
	local base = scroll and "k-scroll" or "k-list"
	local m = n(id, scroll and "scroll" or "column", rows and (base .. " k-list--rows") or base)
	if p.get("gap") ~= nil then
		style(m).gap = sp(p.get("gap"), "2")
	end
	if not rows then
		return with_children(m, children(node, id))
	end
	-- Rows: mark component children as rows (project components that wrap a ListItem pass the
	-- mark on, see `expand`) and put a hairline divider between them.
	for _, it in ipairs(node.children or {}) do
		if type(it) == "table" and type(it.use) == "string" then
			it._row = true
		end
	end
	local out = {}
	for i, c in ipairs(children(node, id)) do
		if i > 1 then
			table.insert(out, n(id .. ".div" .. (i - 1), "box", "k-divider"))
		end
		table.insert(out, c)
	end
	return with_children(m, out)
end)

kit.define("ListItem", function(node, p)
	local id = p.id()
	local row = p.b("_row")
	local variant = p.str_or("variant", "default")
	local priority = p.str_or("priority", variant == "alert" and "urgent" or "normal")
	if priority == "urgent" and variant == "default" then
		variant = "alert"
	end
	local read = priority == "read"
	local cls = row and "k-list-row" or "k-list-item"
	if variant == "selected" or variant == "plain" then
		cls ..= " k-list-item--" .. variant
	end
	if not row and priority == "urgent" then
		cls ..= " k-list-item--urgent"
	end
	local m = n(id, "row", cls)
	pass(node, m, { "action", "toggle_target" })
	local kids = {}
	if row then
		local rail = (priority == "urgent" and "k-rail k-rail--danger")
			or (variant == "unread" and "k-rail k-rail--accent")
			or "k-rail"
		table.insert(kids, n(id .. ".rail", "box", rail))
	end
	local lead_tone = nil
	if not row and variant == "unread" then
		lead_tone = "accent"
	elseif not row and variant == "alert" then
		lead_tone = "danger"
	end
	if p.str("icon") then
		local tone = (priority == "urgent" and "k-text--danger") or (read and "k-text--muted") or "k-text--secondary"
		table.insert(kids, with_children(n(id .. ".leadbox", "column", "k-list-item-icon"), {
			icon(id .. ".icon", p.str("icon"), 18, tone),
		}))
	elseif p.get("leading") ~= nil then
		table.insert(kids, with_children(n(id .. ".leadbox", "column", "k-list-item-lead"),
			slot(p.get("leading"), id .. ".lead", "k-icon")))
	elseif lead_tone then
		table.insert(kids, with_children(n(id .. ".leadbox", "column", "k-list-item-lead"), {
			n(id .. ".dot", "box", "k-dot k-dot--" .. lead_tone),
		}))
	end
	local body = {}
	if p.str("overline") then
		table.insert(body, text(id .. ".overline", variant == "alert" and "k-overline k-text--danger" or "k-overline", p.str("overline")))
	end
	if p.str("title") then
		local tcls = (read and "k-text k-text--secondary")
			or ((variant == "unread" or variant == "alert") and "k-text k-strong")
			or "k-text k-medium"
		table.insert(body, text(id .. ".title", tcls, p.str("title")))
	end
	if p.str("subtitle") then
		table.insert(body, text(id .. ".subtitle", read and "k-text k-text--sm k-text--muted" or "k-text k-text--sm k-text--secondary", p.str("subtitle")))
	end
	extend(body, children(node, id .. ".body"))
	if p.str("meta") then
		table.insert(body, text(id .. ".meta", "k-caption", p.str("meta")))
	end
	table.insert(kids, with_children(n(id .. ".main", "column", "k-list-item-body"), body))
	local trailing = slot(p.get("trailing"), id .. ".trail", "k-caption")
	if p.get("badge") ~= nil then
		table.insert(trailing, 1, badge_from(p.get("badge"), id .. ".badge"))
	end
	if #trailing > 0 then
		local t = n(id .. ".trailbox", "column", "")
		local s = style(t)
		s.align_items = "end"
		s.gap = "$space.1"
		s.flex_shrink = 0
		table.insert(kids, with_children(t, trailing))
	end
	return with_children(m, kids)
end)

-- ── Overlays ────────────────────────────────────────────────────────────────

local function overlay_card(node, p, max_width)
	local id = p.id()
	local m = n(id, "column", "k-overlay")
	if max_width then
		style(m).max_width = max_width
	end
	local kids = {}
	if p.str("title") or p.get("aside") ~= nil then
		local head = n(id .. ".head", "row", "k-panel-header")
		local hk = { text(id .. ".title", "k-h4", p.str_or("title", "")) }
		if p.str("aside") then
			table.insert(hk, text(id .. ".aside", "k-caption", p.str("aside")))
		end
		style(head).align_items = "center"
		table.insert(kids, with_children(head, hk))
	end
	if p.str("subtitle") then
		table.insert(kids, text(id .. ".subtitle", "k-text k-text--sm k-text--secondary", p.str("subtitle")))
	end
	if p.str("text") then
		table.insert(kids, text(id .. ".text", "k-text k-text--sm", p.str("text")))
	end
	if p.get("items") ~= nil then
		table.insert(kids, expand({ use = "KeyValue", id = id .. ".kv", items = p.get("items") }))
	end
	extend(kids, children(node, id))
	local actions = slot(p.get("actions"), id .. ".actions", "k-caption")
	if #actions > 0 then
		local r = n(id .. ".actionsrow", "row", "k-toolbar")
		style(r).justify_content = "end"
		table.insert(kids, with_children(r, actions))
	end
	return with_children(m, kids)
end
kit.define("InfoCard", function(node, p)
	return overlay_card(node, p, nil)
end)
kit.define("Popover", function(node, p)
	return overlay_card(node, p, nil)
end)
kit.define("Toast", function(node, p)
	return overlay_card(node, p, 420)
end)

kit.define("Dialog", function(node, p)
	local id = p.id()
	local scrim = n(id, "stack", "k-scrim")
	local s = style(scrim)
	s.position = "absolute"
	s.left, s.top, s.right, s.bottom = 0, 0, 0, 0
	s.align_items = "center"
	s.justify_content = "center"
	s.z_index = 100
	local inner = copy(node)
	inner.use = "InfoCard"
	inner.id = id .. ".box"
	inner.style = nil
	inner.style_unsafe = nil
	for _, k in ipairs(SIZING) do
		inner[k] = nil
	end
	local box = expand(inner)
	local bs = style(box)
	bs.width = p.f("width") or 440
	bs.align_self = "center"
	bs.padding = { "$space.5", "$space.6" }
	bs.gap = "$space.3"
	-- The scrim covers the screen; sizing props belong to the box above.
	local out = with_children(scrim, { box })
	node.width = nil
	return out
end)

-- ── App chrome / HUD ────────────────────────────────────────────────────────

kit.define("TopBar", function(node, p)
	local id = p.id()
	local kids = {}
	if p.str("title") then
		local tt = n(id .. ".title", "text", "k-topbar-title")
		tt.text = p.str("title")
		pass(node, tt, { "bind_text" })
		table.insert(kids, tt)
	end
	if p.get("subtitle") ~= nil then
		extend(kids, slot(p.get("subtitle"), id .. ".sub", "k-text k-text--sm k-text--on-chrome"))
	end
	if p.get("resources") ~= nil then
		table.insert(kids, n(id .. ".sep0", "box", "k-divider-v k-divider-v--chrome"))
		table.insert(kids, expand({ use = "ResourceBar", id = id .. ".res", items = p.get("resources") }))
	end
	table.insert(kids, n(id .. ".spacer", "box", "k-fill"))
	local actions = to_chrome(slot(p.get("actions"), id .. ".actions", "k-text k-text--on-chrome"))
	if #actions > 0 then
		table.insert(kids, with_children(n(id .. ".actions", "row", "k-toolbar"), actions))
	end
	return with_children(n(id, "row", "k-topbar"), kids)
end)

kit.define("ResourceBar", function(node, p)
	local id = p.id()
	local m = n(id, "row", "k-toolbar")
	style(m).gap = "$space.4"
	local kids = {}
	for i, o in ipairs(p.get("items") or {}) do
		local idx = i - 1
		local label = o.label ~= nil and numstr(o.label) or ""
		local v = n(id .. "." .. idx .. ".v", "text", "k-resource-value")
		v.text = o.value ~= nil and numstr(o.value) or ""
		if o.bind_text ~= nil then
			v.bind_text = o.bind_text
		end
		local rk = {}
		if type(o.icon) == "string" then
			table.insert(rk, icon(id .. "." .. idx .. ".i", o.icon, 16, "k-resource-label k-text--chrome-accent"))
		end
		-- Game convention (CK3/Anno): icon + number on the bar, the name lives in the tooltip.
		local show_label = o.icon == nil or o.show_label == true
		if show_label then
			table.insert(rk, text(id .. "." .. idx .. ".k", "k-resource-label", label))
		end
		table.insert(rk, v)
		local item = n(id .. "." .. idx, "row", "k-resource")
		local tip = o.tooltip ~= nil and numstr(o.tooltip) or label
		if tip ~= "" and (not show_label or o.tooltip ~= nil) then
			item.tooltip = tip
		end
		table.insert(kids, with_children(item, rk))
	end
	return with_children(m, kids)
end)

kit.define("LayerBar", function(node, p)
	local id = p.id()
	local kids = {}
	if p.str("label") then
		table.insert(kids, text(id .. ".label", "k-text k-text--sm k-text--chrome-accent k-medium", p.str("label")))
	end
	local active = p.get("active")
	for i, it in ipairs(p.get("items") or {}) do
		local idx = i - 1
		local iid, label, action, is_active
		if type(it) == "string" then
			iid, label, is_active = "l" .. idx, it, false
		elseif type(it) == "table" then
			iid = it.id ~= nil and numstr(it.id) or ("l" .. idx)
			label = it.label ~= nil and numstr(it.label) or ""
			action = it.action
			is_active = it.active == true
		end
		if iid then
			local on = is_active or active == iid or active == idx
			local b = n(id .. "." .. iid, "button", on and "k-chip k-chip--chrome k-chip--active" or "k-chip k-chip--chrome")
			b.text = label
			b.action = action or ("layer." .. iid)
			table.insert(kids, b)
		end
	end
	table.insert(kids, n(id .. ".spacer", "box", "k-fill"))
	extend(kids, to_chrome(slot(p.get("right"), id .. ".right", "k-text k-text--sm k-text--chrome-muted")))
	return with_children(n(id, "row", "k-bottombar"), kids)
end)

kit.define("Hotbar", function(node, p)
	local id = p.id()
	local m = n(id, "row", "k-overlay")
	local s = style(m)
	s.padding = "$space.2"
	s.gap = "$space.1.5"
	local kids = {}
	for i, o in ipairs(p.get("slots") or {}) do
		local b = n(id .. "." .. (i - 1), "button", "k-btn k-btn--secondary k-btn--icon")
		local st = style(b)
		st.width = 48
		st.height = 48
		st.font_size = "$text.xl"
		b.text = o.icon ~= nil and numstr(o.icon) or ""
		if o.label ~= nil then
			b.tooltip = o.label
		end
		if o.action ~= nil then
			b.action = o.action
		end
		table.insert(kids, b)
	end
	return with_children(m, kids)
end)

--- CK3/Victoria style: urgent things float over the map as pills, not buried in a list.
kit.define("AlertStack", function(node, p)
	local id = p.id()
	local kids = {}
	for i, it in ipairs(p.get("items") or {}) do
		local idx = i - 1
		local o = type(it) == "string" and { text = it } or it
		local tone = o.tone or "warning"
		local b = n(id .. "." .. idx, "button", "k-alert k-alert--" .. tone)
		b.action = o.action or ("alert." .. idx)
		if o.tooltip ~= nil then
			b.tooltip = o.tooltip
		end
		local default_icon = ((tone == "danger" or tone == "warning") and "warning") or (tone == "success" and "check") or "info"
		local bk = {
			icon(id .. "." .. idx .. ".i", o.icon or default_icon, 16, "k-text--" .. tone),
			text(id .. "." .. idx .. ".t", "k-text k-text--sm k-medium", o.text ~= nil and numstr(o.text) or ""),
		}
		if o.count ~= nil then
			table.insert(bk, with_children(n(id .. "." .. idx .. ".c", "row", "k-alert-count"), {
				text(id .. "." .. idx .. ".c.t", "k-text k-text--xs k-strong k-text--on-accent", numstr(o.count)),
			}))
		end
		table.insert(kids, with_children(b, bk))
	end
	return with_children(n(id, "column", "k-alerts"), kids)
end)

local CORNERS = {
	{ "top_left", { left = "$space.3", top = "$space.3" } },
	{ "top_right", { right = "$space.3", top = "$space.3" } },
	{ "bottom_left", { left = "$space.3", bottom = "$space.3" } },
	{ "bottom_right", { right = "$space.3", bottom = "$space.3" } },
	{ "top_center", { left = 0, right = 0, top = "$space.3" } },
	{ "bottom_center", { left = 0, right = 0, bottom = "$space.3" } },
	{ "center", { left = 0, right = 0, top = 0, bottom = 0 } },
}

--- Overlay slots inside a Viewport (corners, edges, centre) plus `alerts`.
local function overlays(node, id)
	local p = P(node)
	local slots = {}
	for _, c in ipairs(CORNERS) do
		slots[c[1]] = p.get(c[1])
	end
	local alerts = p.get("alerts")
	if alerts ~= nil then
		local stack = { use = "AlertStack", id = id .. ".alerts", items = alerts }
		local tr = slots.top_right
		if tr == nil then
			slots.top_right = { stack }
		elseif type(tr) == "table" and isarray(tr) then
			local l = { stack }
			extend(l, tr)
			slots.top_right = l
		else
			slots.top_right = { stack, tr }
		end
	end
	local out = {}
	for _, c in ipairs(CORNERS) do
		local name, pos = c[1], c[2]
		local v = slots[name]
		if v ~= nil then
			local kids = slot(v, id .. "." .. name, "k-text")
			local holder = n(id .. "." .. name, "column", "")
			local s = style(holder)
			s.position = "absolute"
			for k, x in pairs(pos) do
				s[k] = x
			end
			s.gap = "$space.2"
			s.pointer_events = "auto"
			if name:sub(-6) == "center" then
				s.align_items = "center"
				s.justify_content = name == "center" and "center" or "start"
			elseif name:sub(-5) == "right" then
				s.align_items = "end"
			else
				s.align_items = "start"
			end
			table.insert(out, with_children(holder, kids))
		end
	end
	return out
end

kit.define("Viewport", function(node, p)
	local id = p.id()
	local vp = n(id .. ".view", "viewport", "")
	vp.viewport_scene = p.str_or("scene", "main")
	local s = style(vp)
	s.width = "100%"
	s.height = "100%"
	local kids = { vp }
	extend(kids, overlays(node, id))
	return with_children(n(id, "stack", "k-viewport-frame"), kids)
end)

-- ── Screen archetypes ───────────────────────────────────────────────────────

local function fill_single(v)
	if #v == 1 and type(v[1]) == "table" then
		local s = style(v[1])
		if s.flex_grow == nil then
			s.flex_grow = 1
		end
		if s.min_height == nil then
			s.min_height = 0
		end
	end
	return v
end

local function root(id, kind)
	local m = n(id, kind, "k-root")
	local s = style(m)
	s.width = "100%"
	s.height = "100%"
	return m
end

--- Top bar + [left | viewport over layer bar | right], framed by the app chrome colour.
kit.define("SimDashboard", function(node, p)
	local id = p.id()
	local r = root(id, "column")
	style(r).background = "$chrome.bg"
	local kids = slot_as(p.get("topbar"), id .. ".topbar", "TopBar")
	local main = n(id .. ".main", "row", "")
	local ms = style(main)
	ms.flex_grow = 1
	ms.min_height = 0
	ms.padding = { 0, "$space.2", "$space.2", "$space.2" }
	ms.gap = "$space.2"
	ms.align_items = "stretch"
	local cols = {}
	local function side(sid, pct, min, max, kk)
		local c = n(sid, "column", "")
		local s = style(c)
		s.width = pct
		s.min_width = min
		s.max_width = max
		s.flex_shrink = 0
		s.min_height = 0
		s.gap = "$space.2"
		return with_children(c, fill_single(kk))
	end
	local left = slot(p.get("left"), id .. ".left", "k-text")
	if #left > 0 then
		table.insert(cols, side(id .. ".left", "26%", 260, p.f("left_width") or 340, left))
	end
	local center = n(id .. ".center", "column", "")
	local cs = style(center)
	cs.flex_grow = 1
	cs.min_width = 0
	cs.min_height = 0
	cs.gap = 0
	-- Top-level `alerts` float over the map (top-right of the viewport).
	local csrc = p.get("center")
	local alerts = p.get("alerts")
	if alerts ~= nil then
		if csrc == nil then
			csrc = { alerts = alerts }
		elseif type(csrc) == "table" and not isarray(csrc) and csrc.use == nil and csrc.kind == nil then
			csrc = copy(csrc)
			if csrc.alerts == nil then
				csrc.alerts = alerts
			end
		end
	end
	local ck = fill_single(slot_as(csrc, id .. ".view", "Viewport"))
	if #ck == 0 then
		ck = fill_single({ expand({ use = "Viewport", id = id .. ".view" }) })
	end
	local bottom = slot_as(p.get("bottom"), id .. ".bottom", "LayerBar")
	if #bottom > 0 and type(ck[1]) == "table" then
		-- The viewport frame keeps its top corners; the bar under it reads as one unit.
		style(ck[1]).radius = { "$radius.lg", "$radius.lg", 0, 0 }
	end
	extend(ck, bottom)
	table.insert(cols, with_children(center, ck))
	local right = slot(p.get("right"), id .. ".right", "k-text")
	if #right > 0 then
		table.insert(cols, side(id .. ".right", "28%", 280, p.f("right_width") or 380, right))
	end
	table.insert(kids, with_children(main, cols))
	return with_children(r, kids)
end)

--- Full-screen world with floating panels in the corners (max ~3 open at once).
kit.define("MapFocus", function(node, p)
	local id = p.id()
	local r = root(id, "column")
	local kids = slot_as(p.get("topbar"), id .. ".topbar", "TopBar")
	local vp = { use = "Viewport", id = id .. ".view", scene = p.str_or("scene", "main") }
	for _, k in ipairs({ "top_left", "top_right", "bottom_left", "bottom_right", "top_center", "bottom_center", "center", "alerts" }) do
		if p.get(k) ~= nil then
			vp[k] = p.get(k)
		end
	end
	local v = expand(vp)
	v.class = ""
	local s = style(v)
	s.flex_grow = 1
	s.min_height = 0
	table.insert(kids, v)
	return with_children(r, kids)
end)

--- Title screen / pause menu: centred panel of large block buttons over a backdrop.
kit.define("Menu", function(node, p)
	local id = p.id()
	local r = root(id, "column")
	local rs = style(r)
	rs.align_items = "center"
	rs.justify_content = "center"
	local kids = {}
	if p.str("scene") then
		local v = n(id .. ".bg", "viewport", "")
		v.viewport_scene = p.str("scene")
		local s = style(v)
		s.position = "absolute"
		s.left, s.top, s.right, s.bottom = 0, 0, 0, 0
		table.insert(kids, v)
	end
	local panel = n(id .. ".panel", "column", "k-panel k-panel--framed")
	local ps = style(panel)
	ps.width = p.f("width") or 380
	ps.padding = { "$space.8", "$space.6" }
	ps.gap = "$space.3"
	local pk = { text(id .. ".title", "k-h1 k-text--center", p.str_or("title", "")) }
	if p.str("subtitle") then
		table.insert(pk, text(id .. ".subtitle", "k-text k-text--sm k-text--secondary k-text--center", p.str("subtitle")))
	end
	table.insert(pk, expand({ use = "Divider", id = id .. ".rule" }))
	for i, it in ipairs(p.get("items") or {}) do
		local o = type(it) == "string" and { text = it } or copy(it)
		o.use = o.use or "Button"
		o.id = o.id or (id .. ".item" .. (i - 1))
		o.size = o.size or "lg"
		if o.block == nil then
			o.block = true
		end
		if i == 1 and o.variant == nil then
			o.variant = "primary"
		end
		table.insert(pk, expand(o))
	end
	if p.str("footer") then
		table.insert(pk, text(id .. ".footer", "k-caption k-text--center", p.str("footer")))
	end
	table.insert(kids, with_children(panel, pk))
	return with_children(r, kids)
end)

--- Settings: category list on the left, sections of fields on the right.
kit.define("Settings", function(node, p)
	local id = p.id()
	local r = root(id, "column")
	local rs = style(r)
	rs.padding = "$space.6"
	rs.gap = "$space.4"
	local kids = { text(id .. ".title", "k-h1", p.str_or("title", "设置")) }
	local nav = n(id .. ".nav", "column", "k-panel k-panel--plain")
	local ns = style(nav)
	ns.width = 220
	ns.flex_shrink = 0
	ns.align_self = "start"
	ns.gap = "$space.1"
	ns.padding = "$space.2"
	local navk, body = {}, {}
	for i, sec in ipairs(p.get("sections") or {}) do
		local sid = sec.id ~= nil and numstr(sec.id) or ("s" .. (i - 1))
		local label = sec.label or ""
		table.insert(navk, expand({
			use = "Button", id = id .. ".nav." .. sid, text = label,
			variant = i == 1 and "secondary" or "ghost", block = true,
			action = "settings.section." .. sid,
			style = { justify_content = "start", text_align = "left" },
		}))
		local sn = copy(sec)
		sn.use = "Panel"
		sn.id = id .. ".sec." .. sid
		sn.title = label
		sn.label = nil
		table.insert(body, expand(sn))
	end
	local row = n(id .. ".row", "row", "")
	local s = style(row)
	s.gap = "$space.4"
	s.flex_grow = 1
	s.min_height = 0
	s.align_items = "stretch"
	local scroll = n(id .. ".body", "scroll", "k-scroll")
	local ss = style(scroll)
	ss.gap = "$space.4"
	ss.max_width = 820
	table.insert(kids, with_children(row, { with_children(nav, navk), with_children(scroll, body) }))
	return with_children(r, kids)
end)

--- Story dialogue over the world: portrait + speaker + line, then numbered choices.
kit.define("Dialogue", function(node, p)
	local id = p.id()
	local r = root(id, "stack")
	style(r).background = "$chrome.bg"
	local v = n(id .. ".view", "viewport", "")
	v.viewport_scene = p.str_or("scene", "main")
	local vs = style(v)
	vs.width = "100%"
	vs.height = "100%"
	local box = n(id .. ".box", "column", "k-overlay")
	local bs = style(box)
	bs.position = "absolute"
	bs.left = "12%"
	bs.right = "12%"
	bs.bottom = "$space.6"
	bs.padding = { "$space.4", "$space.5" }
	bs.gap = "$space.3"
	local head = n(id .. ".head", "row", "")
	local hs = style(head)
	hs.gap = "$space.3"
	hs.align_items = "start"
	local speaker = p.str_or("speaker", "")
	local avatar = expand({ use = "Avatar", id = id .. ".avatar", text = speaker, image = p.get("portrait"),
		style = { width = 56, height = 56, radius = 28 } })
	local lines = n(id .. ".lines", "column", "k-fill")
	style(lines).gap = "$space.1"
	local line = n(id .. ".line", "text", "k-text k-text--lg")
	line.text = p.str_or("text", "")
	if p.get("bind_text") ~= nil then
		line.bind_text = p.get("bind_text")
	end
	local bk = { with_children(head, { avatar, with_children(lines, {
		text(id .. ".speaker", "k-h4 k-text--accent", speaker), line,
	}) }) }
	local choices = p.get("choices") or {}
	if #choices > 0 then
		table.insert(bk, expand({ use = "Divider", id = id .. ".rule" }))
		for i, c in ipairs(choices) do
			local t, a
			if type(c) == "string" then
				t, a = c, "dialogue.choice." .. (i - 1)
			else
				t, a = c.text or "", c.action or ("dialogue.choice." .. (i - 1))
			end
			table.insert(bk, expand({ use = "Button", id = id .. ".choice" .. (i - 1), variant = "ghost", block = true,
				text = i .. ". " .. t, action = a, style = { justify_content = "start", text_align = "left" } }))
		end
	end
	return with_children(r, { v, with_children(box, bk) })
end)

--- BG3-style tactical HUD: party left, turn banner top, hotbar bottom, log bottom-right.
kit.define("TacticalHud", function(node, p)
	local id = p.id()
	local vp = { use = "Viewport", id = id .. ".view", scene = p.str_or("scene", "main") }
	vp.top_center = p.get("top")
	vp.top_left = p.get("party")
	local h = p.get("hotbar")
	if h ~= nil then
		vp.bottom_center = (type(h) == "table" and isarray(h)) and { use = "Hotbar", slots = h } or h
	end
	vp.bottom_right = p.get("log")
	vp.top_right = p.get("top_right")
	local v = expand(vp)
	v.class = "k-root"
	local s = style(v)
	s.width = "100%"
	s.height = "100%"
	s.radius = 0
	s.border_width = 0
	return v
end)

--- Build a document table: `kit.doc{ brief = {...}, root = kit.SimDashboard{...} }`.
function kit.doc(t)
	t.schema_version = t.schema_version or "rge-ui/0.2"
	return t
end

return kit
