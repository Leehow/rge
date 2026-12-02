//! ARCH-M3B B3–B5 production integration & D3 exact-`f32` accept/reject/fallback test suite.
//!
//! Exercises the real production modules:
//! - `agf_assets::village_gen::{build_tudor_house_kernel, build_thatched_cottage_kernel}`
//! - `agf_client::world_gen` (D3 exact-`f32` check `(v as f32) as f64 == v`, B3–B5 planners,
//!   validators, dual-path switches with reject-and-fallback to Rust, WBC stage-key helpers)
//! - `agf_client::kit_buildings::{place_settlements_with, place_settlements_with_rules, execute_settlement_plans}`
//! - `agf_client::outdoor_world::build_rivervale_world_with_diagnostics`
//! - `agf_client::world_builder::build_world_file_with_gen`
//! - `agf_client::world_digest::world_digest`

use agf_wb_kit::building_style::BuildingStyle;
use agf_assets::mesh_gen::build_glb;
use agf_assets::village_gen::{
    VillageFamily, preset_thatched_cottage, preset_thatched_cottage_styled, preset_tudor_house,
    preset_tudor_house_styled,
};
use agf_assets::world::{BuildingDesc, RoadDesc, SettlementDesc, WorldDesc};
use agf_client::kit_buildings::{
    Placed, execute_settlement_plans, place_settlements_with,
};
#[cfg(feature = "script")]
use agf_client::kit_buildings::place_settlements_with_rules;
#[cfg(feature = "script")]
use agf_client::outdoor_world::{
    PatchOptions, TimeOfDay, build_rivervale_world_with_diagnostics,
};
#[cfg(feature = "script")]
use agf_client::world_builder::{BuildOptions, build_world_file_with_gen};
#[cfg(feature = "script")]
use agf_client::world_digest::world_digest;
use agf_client::world_gen::{
    AngleSpecRaw, FacingSpecRaw, RoadPosSpecRaw, RoadSide, SettlementDecisionRaw,
    SettlementPlanInput, SettlementPlanResult, VillageStyleSpec, VillageVariantInput,
    VillageVariantResult, VillageVariantSpecRaw, check_d3_exact_f32, execute_village_variant_plan,
    is_d3_exact_f32, plan_settlement_rust, plan_village_variant_rust, settlement_input_from_world,
    validate_settlement_plan, validate_village_variant_plan,
};
#[cfg(feature = "script")]
use agf_client::world_gen::{
    GenRuleSwitch, WorldGenLuauRule, WorldGenRules, plan_settlement_with_switch,
    plan_village_variant_with_switch,
};
use anyhow::Result;
use serde_json::json;
#[cfg(feature = "script")]
use std::collections::HashMap;
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn weathered_style() -> BuildingStyle {
    BuildingStyle {
        sag_m: 0.14,
        lean_deg: 1.6,
        timber_jitter_m: 0.04,
        timber_count_scale: 1.5,
        overhang_m: 0.18,
        thatch_thickness_m: 0.2,
        thatch_edge_noise: 0.2,
        moss: 0.6,
        bevel_m: 0.02,
        plaster_tint_jitter: 0.12,
        plaster_wall_variation: 0.08,
        seed: 7,
    }
}

fn assert_placed_bit_identical(label: &str, legacy: &Placed, planned: &Placed) {
    assert_eq!(legacy.shapes.len(), planned.shapes.len(), "{label}: shape count");
    for (i, (a, b)) in legacy.shapes.iter().zip(&planned.shapes).enumerate() {
        assert_eq!(a.object, b.object, "{label}: shape[{i}].object");
        assert_eq!(
            a.placement.model.to_cols_array().map(f32::to_bits),
            b.placement.model.to_cols_array().map(f32::to_bits),
            "{label}: shape[{i}].model"
        );
        assert_eq!(
            a.min.map(f32::to_bits),
            b.min.map(f32::to_bits),
            "{label}: shape[{i}].min"
        );
        assert_eq!(
            a.max.map(f32::to_bits),
            b.max.map(f32::to_bits),
            "{label}: shape[{i}].max"
        );
        assert_eq!(
            a.color.map(f32::to_bits),
            b.color.map(f32::to_bits),
            "{label}: shape[{i}].color"
        );
        assert_eq!(
            a.placement.mesh.as_ref().map(|m| m.parts.len()),
            b.placement.mesh.as_ref().map(|m| m.parts.len()),
            "{label}: shape[{i}].mesh parts"
        );
    }

    assert_eq!(legacy.lods.len(), planned.lods.len(), "{label}: lod count");
    for (i, (a, b)) in legacy.lods.iter().zip(&planned.lods).enumerate() {
        assert_eq!(a.shape, b.shape, "{label}: lod[{i}].shape");
        assert_eq!(
            a.switch_m.map(f32::to_bits),
            b.switch_m.map(f32::to_bits),
            "{label}: lod[{i}].switch_m"
        );
        assert_eq!(
            a.center.to_array().map(f32::to_bits),
            b.center.to_array().map(f32::to_bits),
            "{label}: lod[{i}].center"
        );
        assert_eq!(a.lods.len(), b.lods.len(), "{label}: lod[{i}].lods.len");
        assert_eq!(a.glow.is_some(), b.glow.is_some(), "{label}: lod[{i}].glow");
    }

    assert_eq!(legacy.anchors.len(), planned.anchors.len(), "{label}: anchor count");
    for (i, (a, b)) in legacy.anchors.iter().zip(&planned.anchors).enumerate() {
        assert_eq!(a.id, b.id, "{label}: anchor[{i}].id");
        assert_eq!(
            a.center.map(f32::to_bits),
            b.center.map(f32::to_bits),
            "{label}: anchor[{i}].center"
        );
        assert_eq!(a.yaw.to_bits(), b.yaw.to_bits(), "{label}: anchor[{i}].yaw");
        assert_eq!(
            a.half.map(f32::to_bits),
            b.half.map(f32::to_bits),
            "{label}: anchor[{i}].half"
        );
        assert_eq!(
            a.door_dir.map(|d| d.map(f32::to_bits)),
            b.door_dir.map(|d| d.map(f32::to_bits)),
            "{label}: anchor[{i}].door_dir"
        );
    }

    assert_eq!(legacy.stats, planned.stats, "{label}: stats");
}

#[test]
fn b3_rust_settlement_plan_matches_legacy_on_fixture_and_snow_monastery() -> Result<()> {
    // 1. Synthetic fixture exercising unknown_asset + missing_kit + overlap + uneven ground.
    let roads: Vec<RoadDesc> = serde_json::from_value(json!([
        {"id": "r", "points": [[-100, 0], [0, 12], [100, 0]], "width_m": 4}
    ]))?;
    let buildings: Vec<BuildingDesc> = serde_json::from_value(json!([
        {"id": "hall", "kit": "monastery", "style": {"seed": 3}},
        {"id": "cell", "kit": "monastery", "form": {"footprint_m": [5, 4], "floors": 1}},
        {"id": "plain_barn"}
    ]))?;
    let settlements: Vec<SettlementDesc> = serde_json::from_value(json!([
        {
            "id": "s",
            "along_road": "r",
            "count": 5,
            "spacing_m": 18,
            "assets": ["hall", "cell", "ghost", "plain_barn"],
            "seed": 17
        }
    ]))?;
    let sloped_ground = |x: f32, z: f32| 2.0 + x * 0.015 - z * 0.01;

    let mut legacy_diags = Vec::new();
    let legacy = place_settlements_with(
        &settlements,
        &roads,
        &buildings,
        &sloped_ground,
        10,
        true,
        &mut legacy_diags,
    )?;

    let inputs: Vec<SettlementPlanInput> = settlements
        .iter()
        .map(|s| settlement_input_from_world(s, &roads, &buildings))
        .collect::<Result<_>>()?;
    let plans = inputs
        .iter()
        .map(plan_settlement_rust)
        .collect::<Result<Vec<_>>>()?;
    let mut planned_diags = Vec::new();
    let planned = execute_settlement_plans(
        &plans,
        &inputs,
        &buildings,
        &sloped_ground,
        10,
        true,
        &mut planned_diags,
    )?;

    assert_eq!(legacy_diags, planned_diags);
    assert_placed_bit_identical("synthetic-fixture", &legacy, &planned);

    // 2. Real world fixture: examples/worlds/snow-monastery.world.json.
    let world_text =
        std::fs::read_to_string(repo_root().join("examples/worlds/snow-monastery.world.json"))?;
    let world: WorldDesc = serde_json::from_str(&world_text)?;
    let alpine_ground = |x: f32, z: f32| 1950.0 + (x * 0.005).sin() * 4.0 + (z * 0.004).cos() * 3.0;

    let mut sm_legacy_diags = Vec::new();
    let sm_legacy = place_settlements_with(
        &world.settlements,
        &world.roads,
        &world.buildings,
        &alpine_ground,
        24,
        true,
        &mut sm_legacy_diags,
    )?;

    let sm_inputs: Vec<SettlementPlanInput> = world
        .settlements
        .iter()
        .map(|s| settlement_input_from_world(s, &world.roads, &world.buildings))
        .collect::<Result<_>>()?;
    let sm_plans = sm_inputs
        .iter()
        .map(plan_settlement_rust)
        .collect::<Result<Vec<_>>>()?;
    let mut sm_planned_diags = Vec::new();
    let sm_planned = execute_settlement_plans(
        &sm_plans,
        &sm_inputs,
        &world.buildings,
        &alpine_ground,
        24,
        true,
        &mut sm_planned_diags,
    )?;

    assert_eq!(sm_legacy_diags, sm_planned_diags);
    assert_eq!(sm_planned.lods.len(), 9);
    assert_placed_bit_identical("snow-monastery-rust", &sm_legacy, &sm_planned);

    Ok(())
}

#[test]
fn d3_rust_validators_accept_exact_f32_and_reject_non_f32_f64() -> Result<()> {
    // Direct predicate checks for D3: (v as f32) as f64 == v.
    for v32 in [0.0_f32, -0.0, 0.14, 0.65, 3.2, 14.3, 42.7, 1.5, -0.75] {
        let v64 = f64::from(v32);
        assert!(is_d3_exact_f32(v64));
        assert_eq!(check_d3_exact_f32(v64, "exact")?.to_bits(), v32.to_bits());
    }
    for bad in [
        0.1_f64,
        0.14_f64,
        0.65_f64,
        3.2_f64,
        10.3_f64,
        std::f64::consts::FRAC_PI_3,
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
    ] {
        assert!(!is_d3_exact_f32(bad));
        assert!(check_d3_exact_f32(bad, "non_exact").is_err());
    }

    // Settlement validator accept/reject on AngleSpec::Rad, AlongM, setback_m, spacing_m.
    let roads: Vec<RoadDesc> = serde_json::from_value(json!([
        {"id": "r", "points": [[0, 0], [100, 0]], "width_m": 4}
    ]))?;
    let buildings: Vec<BuildingDesc> = serde_json::from_value(json!([
        {"id": "hall", "kit": "monastery"}
    ]))?;
    let settlements: Vec<SettlementDesc> = serde_json::from_value(json!([
        {"id": "s", "along_road": "r", "count": 1, "spacing_m": 14.3, "setback_m": 3.2, "assets": ["hall"]}
    ]))?;
    let input = settlement_input_from_world(&settlements[0], &roads, &buildings)?;

    let mk_place = |road_pos: RoadPosSpecRaw, setback_m: f64, facing: FacingSpecRaw| {
        SettlementPlanResult::Ok {
            settlement_id: "s".into(),
            decisions: vec![SettlementDecisionRaw::Place {
                instance_index: 0,
                object_id: "hall#0".into(),
                asset_id: "hall".into(),
                road_pos,
                side: RoadSide::Left,
                setback_m,
                facing,
                style_seed: 1,
            }],
        }
    };

    // Exact f32 widened to f64 -> ACCEPTED.
    assert!(
        validate_settlement_plan(
            &input,
            mk_place(
                RoadPosSpecRaw::AlongM {
                    s_m: f64::from(42.3_f32),
                },
                f64::from(3.2_f32),
                FacingSpecRaw::CustomYaw {
                    yaw: AngleSpecRaw::Rad {
                        rad: f64::from(0.65_f32),
                    },
                },
            ),
        )
        .is_ok()
    );

    // Non-f32 f64 on AngleSpec::Rad -> REJECTED.
    assert!(
        validate_settlement_plan(
            &input,
            mk_place(
                RoadPosSpecRaw::AlongM {
                    s_m: f64::from(42.3_f32),
                },
                f64::from(3.2_f32),
                FacingSpecRaw::CustomYaw {
                    yaw: AngleSpecRaw::Rad { rad: 0.65_f64 },
                },
            ),
        )
        .is_err()
    );

    // Non-f32 f64 on AlongM -> REJECTED.
    assert!(
        validate_settlement_plan(
            &input,
            mk_place(
                RoadPosSpecRaw::AlongM { s_m: 42.3_f64 },
                f64::from(3.2_f32),
                FacingSpecRaw::TowardRoad,
            ),
        )
        .is_err()
    );

    // Non-f32 f64 on setback_m -> REJECTED.
    assert!(
        validate_settlement_plan(
            &input,
            mk_place(
                RoadPosSpecRaw::CenteredSlot {
                    slot_index: 0,
                    slot_count: 1,
                    spacing_m: f64::from(14.3_f32),
                },
                3.2_f64,
                FacingSpecRaw::TowardRoad,
            ),
        )
        .is_err()
    );

    // Non-f32 f64 on CenteredSlot.spacing_m -> REJECTED.
    assert!(
        validate_settlement_plan(
            &input,
            mk_place(
                RoadPosSpecRaw::CenteredSlot {
                    slot_index: 0,
                    slot_count: 1,
                    spacing_m: 14.3_f64,
                },
                f64::from(3.2_f32),
                FacingSpecRaw::TowardRoad,
            ),
        )
        .is_err()
    );

    // VillageStyleSpec: exact f32 accepted; every single one of 11 fields rejects non-f32 f64.
    let style = weathered_style();
    let v_in = VillageVariantInput::new("tudor-0", VillageFamily::TudorHouse, 0, &style);
    let exact_raw_style = VillageStyleSpec::from(&style).to_raw();
    assert!(
        validate_village_variant_plan(
            &v_in,
            VillageVariantResult::Ok {
                spec: VillageVariantSpecRaw::TudorHouse {
                    params: agf_assets::village_gen::default_tudor_params(0),
                    style: exact_raw_style.clone(),
                },
            },
        )
        .is_ok()
    );

    let mutators: [(&str, fn(&mut agf_client::world_gen::VillageStyleSpecRaw)); 11] = [
        ("sag_m", |s| s.sag_m = 0.14_f64),
        ("lean_deg", |s| s.lean_deg = 1.6_f64),
        ("timber_jitter_m", |s| s.timber_jitter_m = 0.04_f64),
        ("timber_count_scale", |s| s.timber_count_scale = 1.3_f64),
        ("overhang_m", |s| s.overhang_m = 0.18_f64),
        ("thatch_thickness_m", |s| s.thatch_thickness_m = 0.2_f64),
        ("thatch_edge_noise", |s| s.thatch_edge_noise = 0.2_f64),
        ("moss", |s| s.moss = 0.6_f64),
        ("bevel_m", |s| s.bevel_m = 0.02_f64),
        ("plaster_tint_jitter", |s| s.plaster_tint_jitter = 0.12_f64),
        ("plaster_wall_variation", |s| s.plaster_wall_variation = 0.08_f64),
    ];
    for (field, mutate) in mutators {
        let mut bad_style = exact_raw_style.clone();
        mutate(&mut bad_style);
        let err = validate_village_variant_plan(
            &v_in,
            VillageVariantResult::Ok {
                spec: VillageVariantSpecRaw::TudorHouse {
                    params: agf_assets::village_gen::default_tudor_params(0),
                    style: bad_style,
                },
            },
        )
        .expect_err(&format!("VillageStyleSpec.{field} non-f32 f64 must reject"));
        let msg = format!("{err:#}");
        assert!(
            msg.contains("D3 exact-f32") && msg.contains(field),
            "expected D3 error naming `{field}`, got: {msg}"
        );
    }

    Ok(())
}

#[test]
fn b5_kernel_matches_all_five_golden_glb_hashes_and_weathered_presets() -> Result<()> {
    let gold_tudor = [
        "sha256:06541e8c1605d069133785a66d084d5d7f09d44f127db13e2d34ab7266b1aa61",
        "sha256:9e694de3b286f1899dc76c7e327e6ddcd744b0b10d5afb12980325e1f3357611",
        "sha256:36593bc227526e2da36875ee209f9cba1886658b304e95eef50d177b624fec4a",
    ];
    let gold_cottage = [
        "sha256:a2d7017e069cc18c357a4f93ac4bab401ed0e79143ff26bfac296d7101659bb1",
        "sha256:2b8affc27bc7d26790f03c099cbbf0d24351f29697f9c31da329d97979928091",
    ];

    let default_style = BuildingStyle::default();
    let weathered = weathered_style();

    for v in 0..3u8 {
        let in_def = VillageVariantInput::new(format!("t-{v}"), VillageFamily::TudorHouse, v, &default_style);
        let plan_def = plan_village_variant_rust(&in_def);
        let recipe_def = execute_village_variant_plan(&plan_def);
        assert_eq!(recipe_def, preset_tudor_house(v));
        assert_eq!(build_glb(&recipe_def)?.sha256, gold_tudor[v as usize]);

        let in_w = VillageVariantInput::new(format!("t-{v}"), VillageFamily::TudorHouse, v, &weathered);
        let plan_w = plan_village_variant_rust(&in_w);
        assert_eq!(
            execute_village_variant_plan(&plan_w),
            preset_tudor_house_styled(v, &weathered)
        );
    }

    for v in 0..2u8 {
        let in_def =
            VillageVariantInput::new(format!("c-{v}"), VillageFamily::ThatchedCottage, v, &default_style);
        let plan_def = plan_village_variant_rust(&in_def);
        let recipe_def = execute_village_variant_plan(&plan_def);
        assert_eq!(recipe_def, preset_thatched_cottage(v));
        assert_eq!(build_glb(&recipe_def)?.sha256, gold_cottage[v as usize]);

        let in_w =
            VillageVariantInput::new(format!("c-{v}"), VillageFamily::ThatchedCottage, v, &weathered);
        let plan_w = plan_village_variant_rust(&in_w);
        assert_eq!(
            execute_village_variant_plan(&plan_w),
            preset_thatched_cottage_styled(v, &weathered)
        );
    }

    Ok(())
}

#[cfg(feature = "script")]
#[test]
fn b4_luau_settlement_rule_parity_and_d3_reject_fallback_on_snow_monastery() -> Result<()> {
    let world_path = repo_root().join("examples/worlds/snow-monastery.world.json");
    let world_text = std::fs::read_to_string(&world_path)?;
    let world: WorldDesc = serde_json::from_str(&world_text)?;
    let alpine_ground = |x: f32, z: f32| 1950.0 + (x * 0.005).sin() * 4.0 + (z * 0.004).cos() * 3.0;

    // 1. Legacy Rust vs Bundled Luau via production `place_settlements_with_rules`.
    let mut legacy_diags = Vec::new();
    let legacy = place_settlements_with(
        &world.settlements,
        &world.roads,
        &world.buildings,
        &alpine_ground,
        24,
        true,
        &mut legacy_diags,
    )?;

    let bundled_switch = GenRuleSwitch::Luau(WorldGenLuauRule::bundled_settlement(2026_1127));
    let mut luau_diags = Vec::new();
    let (luau_placed, provs) = place_settlements_with_rules(
        &world.settlements,
        &world.roads,
        &world.buildings,
        &alpine_ground,
        24,
        true,
        &bundled_switch,
        &mut luau_diags,
    )?;

    assert_eq!(legacy_diags, luau_diags);
    assert_placed_bit_identical("snow-monastery-luau", &legacy, &luau_placed);
    assert_eq!(provs.len(), world.settlements.len());
    assert_eq!(provs[0].backend, "luau");
    assert!(provs[0].fallback_reason.is_none());

    // 2. D3 accept test: Luau passes through non-dyadic author f32 (AlongM + setback_m + exact Rad) unchanged.
    let mut test_s = world.settlements[0].clone();
    test_s.count = 1;
    test_s.setback_m = Some(3.2_f32 as f64);
    test_s.spacing_m = 14.3_f32 as f64;
    let test_in = settlement_input_from_world(&test_s, &world.roads, &world.buildings)?;
    let pass_through_rule = WorldGenLuauRule::new(
        "builtin:d3_accept_passthrough",
        "plan_settlement",
        r##"
local M = {}
function M.plan_settlement(input, _rng)
    local asset_id = input.assets[1]
    return {
        status = "ok",
        settlement_id = input.settlement_id,
        decisions = {{
            kind = "place",
            instance_index = 0,
            object_id = asset_id .. "#0",
            asset_id = asset_id,
            road_pos = { kind = "along_m", s_m = input.road.center_s_m },
            side = "left",
            setback_m = input.default_setback_m,
            facing = { kind = "custom_yaw", yaw = { kind = "rad", rad = 0.5 } },
            style_seed = 7,
        }}
    }
end
return M
"##,
        1,
    );
    let (accepted_plan, accepted_prov) =
        agf_client::world_gen::try_plan_settlement_luau(&test_in, &pass_through_rule)?;
    assert_eq!(accepted_prov.backend, "luau");
    assert_eq!(accepted_plan.decisions.len(), 1);

    // 3. D3 reject + automatic Rust fallback for AngleSpec::Rad, AlongM, setback_m, spacing_m.
    let d3_bad_rules: [(&str, &str); 4] = [
        (
            "d3_bad_angle_rad",
            r#"
            return { status = "ok", settlement_id = input.settlement_id, decisions = {{
                kind = "place", instance_index = 0, object_id = "bad#0", asset_id = input.assets[1],
                road_pos = { kind = "along_m", s_m = input.road.center_s_m },
                side = "left", setback_m = input.default_setback_m,
                facing = { kind = "custom_yaw", yaw = { kind = "rad", rad = 0.65 } }, style_seed = 1
            }}}
            "#,
        ),
        (
            "d3_bad_along_m",
            r#"
            return { status = "ok", settlement_id = input.settlement_id, decisions = {{
                kind = "place", instance_index = 0, object_id = "bad#0", asset_id = input.assets[1],
                road_pos = { kind = "along_m", s_m = input.road.center_s_m + 0.1 },
                side = "left", setback_m = input.default_setback_m,
                facing = { kind = "toward_road" }, style_seed = 1
            }}}
            "#,
        ),
        (
            "d3_bad_setback",
            r#"
            return { status = "ok", settlement_id = input.settlement_id, decisions = {{
                kind = "place", instance_index = 0, object_id = "bad#0", asset_id = input.assets[1],
                road_pos = { kind = "centered_slot", slot_index = 0, slot_count = 1, spacing_m = input.spacing_m },
                side = "left", setback_m = input.default_setback_m + 0.1,
                facing = { kind = "toward_road" }, style_seed = 1
            }}}
            "#,
        ),
        (
            "d3_bad_spacing",
            r#"
            return { status = "ok", settlement_id = input.settlement_id, decisions = {{
                kind = "place", instance_index = 0, object_id = "bad#0", asset_id = input.assets[1],
                road_pos = { kind = "centered_slot", slot_index = 0, slot_count = 1, spacing_m = input.spacing_m + 0.1 },
                side = "left", setback_m = input.default_setback_m,
                facing = { kind = "toward_road" }, style_seed = 1
            }}}
            "#,
        ),
    ];

    let base_in = settlement_input_from_world(&world.settlements[0], &world.roads, &world.buildings)?;
    let rust_plan = plan_settlement_rust(&base_in)?;

    for (name, body) in d3_bad_rules {
        let src = format!(
            "local M = {{}}\nfunction M.plan_settlement(input, _rng)\n{body}\nend\nreturn M"
        );
        let rule = WorldGenLuauRule::new(format!("builtin:{name}"), "plan_settlement", src, 9);

        // Strict try_plan_settlement_luau MUST reject with D3 error.
        let err = agf_client::world_gen::try_plan_settlement_luau(&base_in, &rule)
            .expect_err(&format!("`{name}` must be rejected"));
        assert!(
            format!("{err:#}").contains("D3 exact-f32"),
            "`{name}` expected D3 error, got: {err:#}"
        );

        // Dual-path plan_settlement_with_switch MUST reject AND fall back to Rust cleanly.
        let mut sw_diags = Vec::new();
        let (fb_plan, fb_prov) = plan_settlement_with_switch(
            &base_in,
            &GenRuleSwitch::Luau(rule.clone()),
            &mut sw_diags,
        )?;
        assert_eq!(fb_plan, rust_plan, "`{name}` fallback plan must equal Rust");
        assert_eq!(fb_prov.backend, "rust_fallback");
        assert!(
            fb_prov
                .fallback_reason
                .as_deref()
                .is_some_and(|r| r.contains("D3 exact-f32")),
            "`{name}` fallback_reason missing D3 detail: {:?}",
            fb_prov.fallback_reason
        );
        assert!(sw_diags.iter().any(|d| d.contains("falling back to Rust")));

        // End-to-end `place_settlements_with_rules` produces bit-identical output to legacy Rust.
        let mut e2e_diags = Vec::new();
        let (e2e_placed, e2e_provs) = place_settlements_with_rules(
            &world.settlements,
            &world.roads,
            &world.buildings,
            &alpine_ground,
            24,
            true,
            &GenRuleSwitch::Luau(rule),
            &mut e2e_diags,
        )?;
        assert_eq!(e2e_provs[0].backend, "rust_fallback");
        assert!(e2e_diags.iter().any(|d| d.contains("falling back to Rust")));
        assert_placed_bit_identical(name, &legacy, &e2e_placed);
    }

    // 4. Full world_digest parity on snow-monastery (massing mode): RustDefault == Luau(bundled) == Luau(d3_bad -> fallback).
    let massing_opts = BuildOptions {
        massing: Some(true),
        massing_grey: Some(0.42),
        massing_roughness: Some(0.88),
    };
    let d_rust = world_digest(
        &build_world_file_with_gen(&world_path, None, massing_opts, &WorldGenRules::default())?
            .world,
    );
    let d_luau = world_digest(
        &build_world_file_with_gen(
            &world_path,
            None,
            massing_opts,
            &WorldGenRules {
                settlement: bundled_switch,
                village_variant: GenRuleSwitch::RustDefault,
            },
        )?
        .world,
    );
    assert_eq!(d_luau["all"], d_rust["all"], "snow-monastery world_digest must match");

    let bad_setback_rule = WorldGenLuauRule::new(
        "builtin:d3_bad_world_settlement",
        "plan_settlement",
        r#"
local M = {}
function M.plan_settlement(input, _rng)
    return { status = "ok", settlement_id = input.settlement_id, decisions = {{
        kind = "place", instance_index = 0, object_id = "bad#0", asset_id = input.assets[1],
        road_pos = { kind = "centered_slot", slot_index = 0, slot_count = 1, spacing_m = input.spacing_m },
        side = "left", setback_m = input.default_setback_m + 0.1,
        facing = { kind = "toward_road" }, style_seed = 1
    }}}
end
return M
"#,
        1,
    );
    let fb_bundle = build_world_file_with_gen(
        &world_path,
        None,
        massing_opts,
        &WorldGenRules {
            settlement: GenRuleSwitch::Luau(bad_setback_rule),
            village_variant: GenRuleSwitch::RustDefault,
        },
    )?;
    assert!(
        fb_bundle
            .diagnostics
            .iter()
            .any(|d| d.contains("D3 exact-f32") && d.contains("falling back to Rust"))
    );
    assert_eq!(
        world_digest(&fb_bundle.world)["all"],
        d_rust["all"],
        "snow-monastery D3 fallback world_digest must equal RustDefault"
    );

    Ok(())
}

#[cfg(feature = "script")]
#[test]
fn b5_luau_village_variant_parity_and_d3_reject_fallback_on_rivervale() -> Result<()> {
    let bundled = WorldGenLuauRule::bundled_village_variant(77);
    let weathered = weathered_style();

    // 1. Direct B5 Luau rule accepts all 11 weathered VillageStyleSpec fields passed through unchanged
    //    and matches golden GLB / styled preset byte-for-byte.
    for family in [VillageFamily::TudorHouse, VillageFamily::ThatchedCottage] {
        let count = match family {
            VillageFamily::TudorHouse => 3,
            VillageFamily::ThatchedCottage => 2,
        };
        for v in 0..count {
            for style in [&BuildingStyle::default(), &weathered] {
                let input = VillageVariantInput::new(format!("b5-{v}"), family, v, style);
                let rust_plan = plan_village_variant_rust(&input);
                let (luau_plan, prov) =
                    agf_client::world_gen::try_plan_village_variant_luau(&input, &bundled)?;
                assert_eq!(prov.backend, "luau");
                assert_eq!(luau_plan, rust_plan);
                assert_eq!(
                    build_glb(&execute_village_variant_plan(&luau_plan))?.sha256,
                    build_glb(&execute_village_variant_plan(&rust_plan))?.sha256
                );
            }
        }
    }

    // 2. Every single one of the 11 VillageStyleSpec fields rejects Luau arithmetic AND falls back to Rust.
    let style_fields = [
        "sag_m",
        "lean_deg",
        "timber_jitter_m",
        "timber_count_scale",
        "overhang_m",
        "thatch_thickness_m",
        "thatch_edge_noise",
        "moss",
        "bevel_m",
        "plaster_tint_jitter",
        "plaster_wall_variation",
    ];
    let probe_in = VillageVariantInput::new("tudor-tavern", VillageFamily::TudorHouse, 0, &weathered);
    let expected_rust = plan_village_variant_rust(&probe_in);

    for field in style_fields {
        let src = format!(
            r#"
local M = {{}}
function M.plan_village_variant(input, _rng)
    local st = {{
        sag_m = input.base_style.sag_m,
        lean_deg = input.base_style.lean_deg,
        timber_jitter_m = input.base_style.timber_jitter_m,
        timber_count_scale = input.base_style.timber_count_scale,
        overhang_m = input.base_style.overhang_m,
        thatch_thickness_m = input.base_style.thatch_thickness_m,
        thatch_edge_noise = input.base_style.thatch_edge_noise,
        moss = input.base_style.moss,
        bevel_m = input.base_style.bevel_m,
        plaster_tint_jitter = input.base_style.plaster_tint_jitter,
        plaster_wall_variation = input.base_style.plaster_wall_variation,
        seed = input.base_style.seed,
    }}
    st.{field} = st.{field} + 0.01
    return {{
        status = "ok",
        spec = {{
            kind = "tudor_house",
            params = {{
                recipe_name = "tudor_house_v0", width_m = 6.2, depth_m = 5.2,
                plinth_h_m = 0.72, ground_floor_h_m = 2.45, upper_floor_h_m = 2.30,
                gable_h_m = 2.35, jetty_overhang_m = 0.35, chimney_side = "right",
                door_layout = "center", gable_accent = "standard_attic_window",
                ground_window_layout = "twin_flanking", plaster_tint = {{ kind = "default" }},
                seed_base = 1100
            }},
            style = st,
        }}
    }}
end
return M
"#
        );
        let bad_rule = WorldGenLuauRule::new(
            format!("builtin:b5_d3_bad_{field}"),
            "plan_village_variant",
            src,
            3,
        );

        let err = agf_client::world_gen::try_plan_village_variant_luau(&probe_in, &bad_rule)
            .expect_err(&format!("`{field}` Luau arithmetic must reject"));
        let msg = format!("{err:#}");
        assert!(
            msg.contains("D3 exact-f32") && msg.contains(field),
            "expected D3 error naming `{field}`, got: {msg}"
        );

        let mut diags = Vec::new();
        let (fb_plan, fb_prov) = plan_village_variant_with_switch(
            &probe_in,
            &GenRuleSwitch::Luau(bad_rule),
            &mut diags,
        );
        assert_eq!(fb_plan, expected_rust);
        assert_eq!(fb_prov.backend, "rust_fallback");
        assert!(
            fb_prov
                .fallback_reason
                .as_deref()
                .is_some_and(|r| r.contains("D3 exact-f32") && r.contains(field))
        );
        assert!(diags.iter().any(|d| d.contains("falling back to Rust")));
    }

    // 3. Full Rivervale village world_digest parity (both unstyled AND weathered styles!):
    //    RustDefault == Luau(bundled) == Luau(d3_bad -> fallback).
    let mut styles = HashMap::new();
    styles.insert("tudor-tavern".to_string(), weathered.clone());
    styles.insert("lakeside-cottage-south".to_string(), weathered);

    let rust_opts = PatchOptions {
        styles: styles.clone(),
        ..PatchOptions::default()
    };
    let mut rust_diags = Vec::new();
    let rust_world =
        build_rivervale_world_with_diagnostics(TimeOfDay::Daylight, &rust_opts, &mut rust_diags)?;
    let rust_digest = world_digest(&rust_world);
    assert!(rust_diags.is_empty());

    let luau_opts = PatchOptions {
        styles: styles.clone(),
        village_variant_rule: GenRuleSwitch::Luau(bundled),
        ..PatchOptions::default()
    };
    let mut luau_diags = Vec::new();
    let luau_world =
        build_rivervale_world_with_diagnostics(TimeOfDay::Daylight, &luau_opts, &mut luau_diags)?;
    assert!(luau_diags.is_empty(), "bundled B5 Luau should have no fallback diags: {luau_diags:?}");
    assert_eq!(
        world_digest(&luau_world)["all"],
        rust_digest["all"],
        "Rivervale B5 Luau world_digest must match RustDefault"
    );

    let bad_rivervale_rule = WorldGenLuauRule::new(
        "builtin:b5_d3_bad_rivervale",
        "plan_village_variant",
        r#"
local M = {}
function M.plan_village_variant(input, _rng)
    local st = {
        sag_m = input.base_style.sag_m + 0.01,
        lean_deg = input.base_style.lean_deg,
        timber_jitter_m = input.base_style.timber_jitter_m,
        timber_count_scale = input.base_style.timber_count_scale,
        overhang_m = input.base_style.overhang_m,
        thatch_thickness_m = input.base_style.thatch_thickness_m,
        thatch_edge_noise = input.base_style.thatch_edge_noise,
        moss = input.base_style.moss,
        bevel_m = input.base_style.bevel_m,
        plaster_tint_jitter = input.base_style.plaster_tint_jitter,
        plaster_wall_variation = input.base_style.plaster_wall_variation,
        seed = input.base_style.seed,
    }
    if input.family == "tudor_house" then
        return { status = "ok", spec = {
            kind = "tudor_house",
            params = {
                recipe_name = "tudor_house_v0", width_m = 6.2, depth_m = 5.2,
                plinth_h_m = 0.72, ground_floor_h_m = 2.45, upper_floor_h_m = 2.30,
                gable_h_m = 2.35, jetty_overhang_m = 0.35, chimney_side = "right",
                door_layout = "center", gable_accent = "standard_attic_window",
                ground_window_layout = "twin_flanking", plaster_tint = { kind = "default" },
                seed_base = 1100
            },
            style = st,
        }}
    else
        return { status = "ok", spec = {
            kind = "thatched_cottage",
            params = {
                recipe_name = "thatched_cottage_v0", width_m = 5.4, depth_m = 4.2,
                plinth_h_m = 0.48, wall_h_m = 1.92, gable_h_m = 2.20,
                chimney_side = "right", thatch_tint = { kind = "default" },
                seed_base = 1400
            },
            style = st,
        }}
    end
end
return M
"#,
        5,
    );
    let fb_opts = PatchOptions {
        styles,
        village_variant_rule: GenRuleSwitch::Luau(bad_rivervale_rule),
        ..PatchOptions::default()
    };
    let mut fb_diags = Vec::new();
    let fb_world =
        build_rivervale_world_with_diagnostics(TimeOfDay::Daylight, &fb_opts, &mut fb_diags)?;
    assert_eq!(fb_diags.len(), 6, "all 6 village buildings should log D3 fallback: {fb_diags:?}");
    assert!(
        fb_diags
            .iter()
            .all(|d| d.contains("D3 exact-f32") && d.contains("falling back to Rust")),
        "expected D3 fallback on all 6 village buildings: {fb_diags:?}"
    );
    assert_eq!(
        world_digest(&fb_world)["all"],
        rust_digest["all"],
        "Rivervale B5 D3 fallback world_digest must match RustDefault"
    );

    Ok(())
}
