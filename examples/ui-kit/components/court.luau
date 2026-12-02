--!nonstrict
-- Project-level components for the lord's council screen. A project adds its own building blocks
-- with `kit.define`; they compose kit components and are used like built-ins (`use = "Dispatch"`).
local kit = require("@kit")

-- One letter in the clerk's inbox: kind → icon, state → priority.
local KIND_ICON = { ["审计急报"] = "scale", ["地方呈报"] = "scroll", ["传闻申诉"] = "mail" }

kit.define("Dispatch", function(node, p)
	local state = p.str_or("state", "unread") -- urgent | unread | read
	return kit.ListItem({
		id = p.id(),
		icon = KIND_ICON[p.str_or("kind", "")] or "scroll",
		overline = p.str("kind"),
		title = p.str("title"),
		subtitle = p.str("from") .. " · " .. p.str_or("eta", ""),
		priority = state == "urgent" and "urgent" or (state == "read" and "read" or "normal"),
		variant = state == "unread" and "unread" or nil,
		badge = state == "urgent" and { text = "急", tone = "danger" } or nil,
		action = p.get("action"),
	})
end)

-- A titled edict block: controls, then one action button (`button = kit.Button{...}`).
kit.define("EdictSection", function(node, p)
	local kids = kit.copy(node.children or {})
	local b = node.button
	if b then
		-- Accept a ready `kit.Button{...}` node (preferred: review sees the primary in source) or plain props.
		table.insert(kids, b.use and b or kit.Button(b))
	end
	return kit.Section({ id = p.id(), title = p.str("title"), children = kids })
end)

return kit
