--!strict
-- Bundled ARCH-M3B B5 offline generation rule: medieval village house variant & style plan.
--
-- Pure declarative decision rule: selects Tudor House (v0/v1/v2) or Thatched Cottage (v0/v1)
-- proportions, discrete architectural layout tags (D3), chimney side, tint spec, material
-- seed_base, and style parameters.
--
-- ARCH-M3B D3 invariant: every `VillageStyleSpec` float field MUST pass through
-- `input.base_style` unchanged with zero Luau float arithmetic. Rust verifies
-- `(v as f32) as f64 == v` on every field and falls back to Rust on any violation.
-- All MeshPart/ShapeOp assembly, beveling, chimney_top socket placement, recenter_and_ground,
-- BuildingStyle::sanitized()/apply weathering, and GLB compilation/auditing remain in Rust
-- (`agf-wb-kit` / `agf-assets`).

local rge_gen = require("@rge_gen")

type GenRng = rge_gen.GenRng

export type ChimneySide = "left" | "right"

export type DefaultTint = {
	kind: "default",
}

export type RgbTint = {
	kind: "rgb",
	rgb: { number },
}

export type TintSpec = DefaultTint | RgbTint

export type VillageFamily = "tudor_house" | "thatched_cottage"

export type TudorDoorLayout = "center" | "offset_left"

export type TudorGableAccent = "standard_attic_window" | "finial_dormer_window"

export type TudorGroundWindowLayout = "twin_flanking" | "single_right"

export type VillageStyleSpec = {
	sag_m: number,
	lean_deg: number,
	timber_jitter_m: number,
	timber_count_scale: number,
	overhang_m: number,
	thatch_thickness_m: number,
	thatch_edge_noise: number,
	moss: number,
	bevel_m: number,
	plaster_tint_jitter: number,
	plaster_wall_variation: number,
	seed: number,
}

export type TudorParams = {
	recipe_name: string,
	width_m: number,
	depth_m: number,
	plinth_h_m: number,
	ground_floor_h_m: number,
	upper_floor_h_m: number,
	gable_h_m: number,
	jetty_overhang_m: number,
	chimney_side: ChimneySide,
	door_layout: TudorDoorLayout,
	gable_accent: TudorGableAccent,
	ground_window_layout: TudorGroundWindowLayout,
	plaster_tint: TintSpec,
	seed_base: number,
}

export type ThatchParams = {
	recipe_name: string,
	width_m: number,
	depth_m: number,
	plinth_h_m: number,
	wall_h_m: number,
	gable_h_m: number,
	chimney_side: ChimneySide,
	thatch_tint: TintSpec,
	seed_base: number,
}

export type VillageVariantInput = {
	building_id: string,
	family: VillageFamily,
	variant: number,
	base_style: VillageStyleSpec,
}

export type TudorVariantSpec = {
	kind: "tudor_house",
	params: TudorParams,
	style: VillageStyleSpec,
}

export type ThatchVariantSpec = {
	kind: "thatched_cottage",
	params: ThatchParams,
	style: VillageStyleSpec,
}

export type VillageVariantSpec = TudorVariantSpec | ThatchVariantSpec

export type VillageVariantResult =
	| { status: "ok", spec: VillageVariantSpec }
	| { status: "reject", reason: string }

local function clone_style(src: VillageStyleSpec): VillageStyleSpec
	return {
		sag_m = src.sag_m,
		lean_deg = src.lean_deg,
		timber_jitter_m = src.timber_jitter_m,
		timber_count_scale = src.timber_count_scale,
		overhang_m = src.overhang_m,
		thatch_thickness_m = src.thatch_thickness_m,
		thatch_edge_noise = src.thatch_edge_noise,
		moss = src.moss,
		bevel_m = src.bevel_m,
		plaster_tint_jitter = src.plaster_tint_jitter,
		plaster_wall_variation = src.plaster_wall_variation,
		seed = src.seed,
	}
end

local function tudor_params_for_variant(v: number): TudorParams
	if v == 0 then
		local tint: DefaultTint = { kind = "default" }
		return {
			recipe_name = "tudor_house_v0",
			width_m = 6.2,
			depth_m = 5.2,
			plinth_h_m = 0.72,
			ground_floor_h_m = 2.45,
			upper_floor_h_m = 2.30,
			gable_h_m = 2.35,
			jetty_overhang_m = 0.35,
			chimney_side = "right",
			door_layout = "center",
			gable_accent = "standard_attic_window",
			ground_window_layout = "twin_flanking",
			plaster_tint = tint,
			seed_base = 1100,
		}
	elseif v == 1 then
		local tint: RgbTint = { kind = "rgb", rgb = { 1.03, 0.98, 0.90 } }
		return {
			recipe_name = "tudor_house_v1",
			width_m = 6.7,
			depth_m = 5.0,
			plinth_h_m = 0.68,
			ground_floor_h_m = 2.50,
			upper_floor_h_m = 2.35,
			gable_h_m = 2.55,
			jetty_overhang_m = 0.38,
			chimney_side = "left",
			door_layout = "center",
			gable_accent = "finial_dormer_window",
			ground_window_layout = "twin_flanking",
			plaster_tint = tint,
			seed_base = 1137,
		}
	else
		local tint: RgbTint = { kind = "rgb", rgb = { 0.96, 0.95, 0.92 } }
		return {
			recipe_name = "tudor_house_v2",
			width_m = 5.6,
			depth_m = 5.4,
			plinth_h_m = 0.78,
			ground_floor_h_m = 2.35,
			upper_floor_h_m = 2.25,
			gable_h_m = 2.25,
			jetty_overhang_m = 0.34,
			chimney_side = "right",
			door_layout = "offset_left",
			gable_accent = "standard_attic_window",
			ground_window_layout = "single_right",
			plaster_tint = tint,
			seed_base = 1174,
		}
	end
end

local function thatch_params_for_variant(v: number): ThatchParams
	if v == 0 then
		local tint: DefaultTint = { kind = "default" }
		return {
			recipe_name = "thatched_cottage_v0",
			width_m = 5.4,
			depth_m = 4.2,
			plinth_h_m = 0.48,
			wall_h_m = 1.92,
			gable_h_m = 2.20,
			chimney_side = "right",
			thatch_tint = tint,
			seed_base = 1400,
		}
	else
		local tint: RgbTint = { kind = "rgb", rgb = { 1.06, 1.01, 0.90 } }
		return {
			recipe_name = "thatched_cottage_v1",
			width_m = 5.8,
			depth_m = 4.0,
			plinth_h_m = 0.52,
			wall_h_m = 1.96,
			gable_h_m = 2.26,
			chimney_side = "left",
			thatch_tint = tint,
			seed_base = 1441,
		}
	end
end

local M = {}

function M.plan_village_variant(input: VillageVariantInput, _rng: GenRng): VillageVariantResult
	rge_gen.assert(rge_gen.host_version == "rge-script-gen/0.1", "unexpected GenHost version")

	local style = clone_style(input.base_style)

	if input.family == "tudor_house" then
		local v = input.variant % 3
		local spec: TudorVariantSpec = {
			kind = "tudor_house",
			params = tudor_params_for_variant(v),
			style = style,
		}
		return {
			status = "ok",
			spec = spec,
		}
	elseif input.family == "thatched_cottage" then
		local v = input.variant % 2
		local spec: ThatchVariantSpec = {
			kind = "thatched_cottage",
			params = thatch_params_for_variant(v),
			style = style,
		}
		return {
			status = "ok",
			spec = spec,
		}
	end

	return {
		status = "reject",
		reason = "unsupported village family",
	}
end

return M
