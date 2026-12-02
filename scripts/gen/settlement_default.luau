--!strict
-- Bundled ARCH-M3B B4 offline generation rule: roadside Settlement planning.
--
-- Pure declarative decision rule: cycles through `input.assets`, flags missing/non-kit
-- buildings as explicit `skip` decisions, assigns integer `centered_slot` indices,
-- alternating road sides, default setback, `toward_road` facing intent, and exact wrapped
-- u32 per-instance `style_seed`.
--
-- ARCH-M3B D3 invariant: returned floats (`spacing_m`, `setback_m`, `AlongM.s_m`,
-- `AngleSpec::Rad.rad`) MUST pass through author-given `input` values unchanged with zero
-- Luau float arithmetic. Rust verifies `(v as f32) as f64 == v` and falls back to Rust on
-- any violation. All road polyline evaluation, footprint resolution, neighbour overlap
-- rejection, 5-point GroundField seating, kit LOD assembly, and atomic world publication
-- stay in Rust (`agf-wb-ground` / `agf-wb-kit` / `agf-client`).

local rge_gen = require("@rge_gen")

type GenRng = rge_gen.GenRng

export type AngleSpec =
	| { kind: "quarter_turn", turns: number }
	| { kind: "rad", rad: number }

export type RoadSummary = {
	id: string,
	points: { { number } },
	width_m: number,
	total_length_m: number,
	center_s_m: number,
}

export type BuildingAssetSummary = {
	id: string,
	has_kit: boolean,
	footprint_m: { number }?,
	base_style_seed: number,
}

export type SettlementPlanInput = {
	settlement_id: string,
	count: number,
	spacing_m: number,
	default_setback_m: number,
	settlement_seed: number,
	assets: { string },
	road: RoadSummary,
	buildings: { [string]: BuildingAssetSummary },
}

export type CenteredSlotPos = {
	kind: "centered_slot",
	slot_index: number,
	slot_count: number,
	spacing_m: number,
}

export type AlongMPos = {
	kind: "along_m",
	s_m: number,
}

export type RoadPosSpec = CenteredSlotPos | AlongMPos

export type RoadSide = "left" | "right"

export type TowardRoadFacing = {
	kind: "toward_road",
}

export type AwayFromRoadFacing = {
	kind: "away_from_road",
}

export type CustomYawFacing = {
	kind: "custom_yaw",
	yaw: AngleSpec,
}

export type FacingSpec = TowardRoadFacing | AwayFromRoadFacing | CustomYawFacing

export type SettlementSkipReason = "unknown_asset" | "missing_kit" | "rule_filtered"

export type PlaceDecision = {
	kind: "place",
	instance_index: number,
	object_id: string,
	asset_id: string,
	road_pos: RoadPosSpec,
	side: RoadSide,
	setback_m: number,
	facing: FacingSpec,
	style_seed: number,
}

export type SkipDecision = {
	kind: "skip",
	instance_index: number,
	asset_id: string,
	reason: SettlementSkipReason,
}

export type SettlementDecision = PlaceDecision | SkipDecision

export type SettlementPlanResult =
	| { status: "ok", settlement_id: string, decisions: { SettlementDecision } }
	| { status: "reject", reason: string }

local M = {}

function M.plan_settlement(input: SettlementPlanInput, _rng: GenRng): SettlementPlanResult
	rge_gen.assert(rge_gen.host_version == "rge-script-gen/0.1", "unexpected GenHost version")

	local asset_count = #input.assets
	if input.count > 0 and asset_count == 0 then
		return {
			status = "reject",
			reason = "settlement `" .. input.settlement_id .. "` has count > 0 but empty assets list",
		}
	end

	local decisions: { SettlementDecision } = {}

	for k = 0, input.count - 1 do
		local asset_idx = (k % asset_count) + 1
		local asset_id = input.assets[asset_idx]
		local building = input.buildings[asset_id]

		if building == nil then
			local skip_unknown: SkipDecision = {
				kind = "skip",
				instance_index = k,
				asset_id = asset_id,
				reason = "unknown_asset",
			}
			table.insert(decisions, skip_unknown)
		elseif not building.has_kit then
			local skip_no_kit: SkipDecision = {
				kind = "skip",
				instance_index = k,
				asset_id = asset_id,
				reason = "missing_kit",
			}
			table.insert(decisions, skip_no_kit)
		else
			local side: RoadSide = if k % 2 == 0 then "left" else "right"
			local road_pos: CenteredSlotPos = {
				kind = "centered_slot",
				slot_index = k,
				slot_count = input.count,
				spacing_m = input.spacing_m,
			}
			local facing: TowardRoadFacing = {
				kind = "toward_road",
			}
			local base_plus_settlement = rge_gen.wrap_u32(building.base_style_seed + input.settlement_seed)
			local step_term = rge_gen.wrap_u32(k * 7919)
			local style_seed = rge_gen.wrap_u32(base_plus_settlement + step_term)

			local place_dec: PlaceDecision = {
				kind = "place",
				instance_index = k,
				object_id = asset_id .. "#" .. tostring(k),
				asset_id = asset_id,
				road_pos = road_pos,
				side = side,
				setback_m = input.default_setback_m,
				facing = facing,
				style_seed = style_seed,
			}
			table.insert(decisions, place_dec)
		end
	end

	return {
		status = "ok",
		settlement_id = input.settlement_id,
		decisions = decisions,
	}
end

return M
