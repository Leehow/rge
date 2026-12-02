--!strict
-- Bundled ARCH-M3B B1 offline generation rule: Creative mesh turntable plan.
--
-- Pure declarative decision rule: selects subject (authorized GLB or allowlisted preset)
-- and discrete turntable grid/view specifications. All geometry, bounding-box framing,
-- camera clamping, GLB I/O, and GPU rendering remain in Rust (`agf-client::creative`).

local rge_gen = require("@rge_gen")

type GenRng = rge_gen.GenRng

export type AngleSpec =
	| { kind: "quarter_turn", turns: number }
	| { kind: "rad", rad: number }

export type TurntablePlanInput = {
	requested_glb: string?,
	requested_preset: string?,
	requested_param: number?,
	allowed_presets: { string },
}

export type TurntableSubject =
	| { kind: "glb", path_id: string }
	| {
		kind: "preset",
		preset: "brazier" | "gothic_pillar" | "arcane_obelisk" | "dungeon_floor",
		param: number?,
	}

export type TurntableGrid = {
	cols: number,
	rows: number,
	tile_px: number,
}

export type TurntableViewSpec = {
	name: string,
	yaw: AngleSpec,
	pitch_rad: number,
	fov_y_rad: number,
	distance_scale: number,
	min_distance_m: number,
}

export type TurntablePlanResult =
	| { status: "ok", grid: TurntableGrid, subject: TurntableSubject, views: { TurntableViewSpec } }
	| { status: "reject", reason: string }

local function is_allowed_preset(allowed: { string }, name: string): boolean
	for _, entry in ipairs(allowed) do
		if entry == name then
			return true
		end
	end
	return false
end

local function narrow_preset(
	name: string
): ("brazier" | "gothic_pillar" | "arcane_obelisk" | "dungeon_floor")?
	if name == "brazier" then
		return "brazier"
	elseif name == "gothic_pillar" then
		return "gothic_pillar"
	elseif name == "arcane_obelisk" then
		return "arcane_obelisk"
	elseif name == "dungeon_floor" then
		return "dungeon_floor"
	end
	return nil
end

local DEFAULT_GRID: TurntableGrid = {
	cols = 2,
	rows = 2,
	tile_px = 512,
}

local DEFAULT_VIEWS: { TurntableViewSpec } = {
	{
		name = "iso_front",
		yaw = { kind = "rad", rad = 0.65 },
		pitch_rad = -0.45,
		fov_y_rad = 0.72,
		distance_scale = 2.25,
		min_distance_m = 1.8,
	},
	{
		name = "front",
		yaw = { kind = "quarter_turn", turns = 0 },
		pitch_rad = -0.22,
		fov_y_rad = 0.72,
		distance_scale = 2.25,
		min_distance_m = 1.8,
	},
	{
		name = "side",
		yaw = { kind = "quarter_turn", turns = 1 },
		pitch_rad = -0.22,
		fov_y_rad = 0.72,
		distance_scale = 2.25,
		min_distance_m = 1.8,
	},
	{
		name = "iso_back",
		yaw = { kind = "rad", rad = 2.45 },
		pitch_rad = -0.52,
		fov_y_rad = 0.72,
		distance_scale = 2.25,
		min_distance_m = 1.8,
	},
}

local M = {}

function M.plan_turntable(input: TurntablePlanInput, _rng: GenRng): TurntablePlanResult
	rge_gen.assert(rge_gen.host_version == "rge-script-gen/0.1", "unexpected GenHost version")

	local subject: TurntableSubject
	if input.requested_glb ~= nil then
		local glb_path: string = input.requested_glb
		if glb_path == "" then
			return { status = "reject", reason = "requested_glb must not be empty" }
		end
		subject = {
			kind = "glb",
			path_id = glb_path :: string,
		}
	else
		local requested = if input.requested_preset ~= nil then input.requested_preset else "brazier"
		if not is_allowed_preset(input.allowed_presets, requested) then
			return { status = "reject", reason = "unknown mesh preset `" .. requested .. "`" }
		end
		local narrowed = narrow_preset(requested)
		if narrowed == nil then
			return { status = "reject", reason = "unknown mesh preset `" .. requested .. "`" }
		end
		subject = {
			kind = "preset",
			preset = narrowed,
			param = input.requested_param,
		}
	end

	return {
		status = "ok",
		grid = DEFAULT_GRID,
		subject = subject,
		views = DEFAULT_VIEWS,
	}
end

return M
