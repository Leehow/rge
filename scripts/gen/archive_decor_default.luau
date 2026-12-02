--!strict
-- Bundled ARCH-M3B B2 offline generation rule: Archive Room scene decoration plan.
--
-- Pure declarative decision rule: selects whether to decorate based on explicit `scene_id`,
-- chooses shelf placeholder slot replacements by integer `shape_index`, and emits discrete
-- mesh/VFX placement intents. All mesh caching, matrix/bounds math, alignment offsets,
-- flame socket height computation, and atomic scene application stay in Rust.

local rge_gen = require("@rge_gen")

type GenRng = rge_gen.GenRng

export type AngleSpec =
	| { kind: "quarter_turn", turns: number }
	| { kind: "rad", rad: number }

export type SceneSlotView = {
	shape_index: number,
	object_id: string?,
	has_mesh: boolean,
	size_m: { number },
	shelf_placeholder: boolean,
}

export type DecorPlanInput = {
	scene_id: string,
	slots: { SceneSlotView },
	allowed_assets: { string },
}

export type PlaceMeshAsset = "floor" | "pillar" | "brazier" | "obelisk"

export type ReplaceSlotOp = {
	kind: "replace_slot",
	shape_index: number,
	asset: "bookcase",
	color: { number },
}

export type PlaceMeshOp = {
	kind: "place_mesh",
	object_id: string?,
	asset: PlaceMeshAsset,
	pos: { number },
	scale: number,
	yaw: AngleSpec,
	color: { number },
	passthrough: boolean,
	align_top_y: number?,
}

export type SpawnVfxOp = {
	kind: "spawn_vfx",
	vfx: "brazier_flame",
	anchor_object_id: string,
	offset_y_m: number,
	scale: number,
	seed: number,
}

export type DecorOp = ReplaceSlotOp | PlaceMeshOp | SpawnVfxOp

export type DecorPlanResult =
	| { status: "apply", rig_preset: "archive_dungeon", ops: { DecorOp } }
	| { status: "skip", reason: string }
	| { status: "reject", reason: string }

local PILLAR_SPOTS: { { id: string, pos: { number }, turns: number } } = {
	{ id = "gothic-pillar-0", pos = { 10.65, 0.0, 20.65 }, turns = 0 },
	{ id = "gothic-pillar-1", pos = { 25.35, 0.0, 20.65 }, turns = 1 },
	{ id = "gothic-pillar-2", pos = { 10.65, 0.0, 29.35 }, turns = -1 },
	{ id = "gothic-pillar-3", pos = { 25.35, 0.0, 29.35 }, turns = 2 },
}

local BRAZIER_SPOTS: { { id: string, pos: { number }, yaw_rad: number, seed: number } } = {
	{ id = "dungeon-brazier-0", pos = { 16.0, 0.0, 25.4 }, yaw_rad = 0.0, seed = 101 },
	{ id = "dungeon-brazier-1", pos = { 20.5, 0.0, 25.4 }, yaw_rad = 1.1, seed = 202 },
}

local M = {}

function M.plan_decor(input: DecorPlanInput, _rng: GenRng): DecorPlanResult
	rge_gen.assert(rge_gen.host_version == "rge-script-gen/0.1", "unexpected GenHost version")

	if input.scene_id ~= "east-archive" then
		return {
			status = "skip",
			reason = "scene_id `" .. input.scene_id .. "` is not east-archive",
		}
	end

	local ops: { DecorOp } = {}

	-- 0. Replace untextured shelf placeholder slots with sculpted oak/bronze bookcases.
	for _, slot in ipairs(input.slots) do
		if slot.shelf_placeholder then
			local op: ReplaceSlotOp = {
				kind = "replace_slot",
				shape_index = slot.shape_index,
				asset = "bookcase",
				color = { 1.0, 1.0, 1.0, 1.0 },
			}
			table.insert(ops, op)
		end
	end

	-- 1. Procedural PBR flagstone slab aligned 2 cm above y=0 (Rust computes 0.02 - fmax[1]).
	local floor_op: PlaceMeshOp = {
		kind = "place_mesh",
		object_id = nil :: string?,
		asset = "floor",
		pos = { 18.0, 0.0, 25.0 },
		scale = 1.0,
		yaw = { kind = "quarter_turn", turns = 0 } :: AngleSpec,
		color = { 1.18, 1.08, 0.94, 1.0 },
		passthrough = true,
		align_top_y = 0.02 :: number?,
	}
	table.insert(ops, floor_op)

	-- 2. Four fluted Gothic stone pillars framing the vault corners.
	for _, spot in ipairs(PILLAR_SPOTS) do
		local op: PlaceMeshOp = {
			kind = "place_mesh",
			object_id = spot.id :: string?,
			asset = "pillar",
			pos = spot.pos,
			scale = 0.96,
			yaw = { kind = "quarter_turn", turns = spot.turns } :: AngleSpec,
			color = { 1.0, 1.0, 1.0, 1.0 },
			passthrough = false,
			align_top_y = nil :: number?,
		}
		table.insert(ops, op)
	end

	-- 3. Two hammered-bronze braziers with socket-mounted flame VFX.
	for _, spot in ipairs(BRAZIER_SPOTS) do
		local mesh_op: PlaceMeshOp = {
			kind = "place_mesh",
			object_id = spot.id :: string?,
			asset = "brazier",
			pos = spot.pos,
			scale = 1.35,
			yaw = { kind = "rad", rad = spot.yaw_rad } :: AngleSpec,
			color = { 1.0, 1.0, 1.0, 1.0 },
			passthrough = false,
			align_top_y = nil :: number?,
		}
		table.insert(ops, mesh_op)

		local vfx_op: SpawnVfxOp = {
			kind = "spawn_vfx",
			vfx = "brazier_flame",
			anchor_object_id = spot.id,
			offset_y_m = 0.04,
			scale = 1.25,
			seed = spot.seed,
		}
		table.insert(ops, vfx_op)
	end

	-- 4. Arcane runic obsidian obelisk in the eastern sanctuary.
	local obelisk_op: PlaceMeshOp = {
		kind = "place_mesh",
		object_id = "arcane-obelisk" :: string?,
		asset = "obelisk",
		pos = { 24.4, 0.0, 24.4 },
		scale = 1.08,
		yaw = { kind = "rad", rad = 0.35 } :: AngleSpec,
		color = { 1.0, 1.0, 1.0, 1.0 },
		passthrough = false,
		align_top_y = nil :: number?,
	}
	table.insert(ops, obelisk_op)

	return {
		status = "apply",
		rig_preset = "archive_dungeon",
		ops = ops,
	}
end

return M
