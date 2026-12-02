--!strict
-- Pure tactical action-menu candidate composition and target-legality policy.
-- Rust owns ray picking, collision checks, intent lifecycle, command submission, and execution.
-- This module only returns the ordered candidate action IDs and target-legality verdicts.

type TargetKind = "single" | "self" | "ground_point" | "cone" | "circle"
type PickKind = "actor" | "object" | "ground" | "blocked" | "none"

type ActionSummary = {
	id: string,
	target: TargetKind,
	range_m: number,
	available: boolean,
	verbs: { string },
}

type ContextMenuRequest = {
	actor_id: string,
	target_id: string,
	target_verbs: { string },
	target_hostile: boolean,
	actions: { ActionSummary },
}

type ContextMenuChoice = { kind: "empty" } | { kind: "actions", action_ids: { string } }

type TargetProbe = {
	actor_id: string,
	action: ActionSummary,
	interact_range_m: number,
	max_height_delta_m: number,
	pick_kind: PickKind,
	target_id: string?,
	target_verbs: { string },
	target_hostile: boolean,
	has_point: boolean,
	distance_xz_m: number?,
	height_delta_m: number?,
	arc_clear: boolean?,
}

type TargetLegality =
	{ status: "valid" }
	| { status: "invalid" }
	| { status: "invalid_reason", reason: string }

local function list_contains(list: { string }, needle: string): boolean
	for _, value in ipairs(list) do
		if value == needle then
			return true
		end
	end
	return false
end

local function action_answers_verbs(action: ActionSummary, verbs: { string }): boolean
	if #action.verbs == 0 then
		return list_contains(verbs, action.id)
	end
	for _, verb in ipairs(action.verbs) do
		if list_contains(verbs, verb) then
			return true
		end
	end
	return false
end

local function compose_context_menu(req: ContextMenuRequest): ContextMenuChoice
	local selected: { string } = {}
	for _, action in ipairs(req.actions) do
		if action.target ~= "self" and action_answers_verbs(action, req.target_verbs) then
			table.insert(selected, action.id)
		end
	end
	if #selected == 0 then
		return { kind = "empty" }
	end
	return { kind = "actions", action_ids = selected }
end

local function check_target_legality(probe: TargetProbe): TargetLegality
	local kind = probe.action.target
	if kind == "self" then
		return { status = "valid" }
	end

	if kind == "single" then
		local target_id = probe.target_id
		if target_id == nil or target_id == probe.actor_id then
			return { status = "invalid" }
		end
		if action_answers_verbs(probe.action, probe.target_verbs) then
			return { status = "valid" }
		end
		return { status = "invalid_reason", reason = "not a valid target" }
	end

	if kind == "ground_point" then
		local distance_xz_m = probe.distance_xz_m
		local height_delta_m = probe.height_delta_m
		local arc_clear = probe.arc_clear
		if not probe.has_point or distance_xz_m == nil or height_delta_m == nil or arc_clear == nil then
			return { status = "invalid" }
		end
		local range_m = if probe.action.range_m > 0 then probe.action.range_m else probe.interact_range_m
		if distance_xz_m <= range_m and arc_clear and height_delta_m < probe.max_height_delta_m then
			return { status = "valid" }
		end
		if distance_xz_m > range_m then
			return {
				status = "invalid_reason",
				reason = string.format("out of range (%.1f m > %.1f m)", distance_xz_m, range_m),
			}
		end
		if not arc_clear then
			return { status = "invalid_reason", reason = "blocked" }
		end
		return { status = "invalid" }
	end

	if kind == "cone" or kind == "circle" then
		if probe.has_point then
			return { status = "valid" }
		end
		return { status = "invalid" }
	end

	return { status = "invalid" }
end

return {
	compose_context_menu = compose_context_menu,
	check_target_legality = check_target_legality,
}
