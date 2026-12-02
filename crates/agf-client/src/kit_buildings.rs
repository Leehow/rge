//! World-file buildings assembled from kits (`buildings[].kit` + `form` + `style`): mesh LOD
//! chains with scanned PBR sets bound per kit material role, cached per process, plus the
//! per-camera LOD swap and the settlement placer (`settlements[]` along a road).
use agf_assets::{
    kit::load_kit as load_kit_asset,
    pbr_library::Library,
    world::{BuildingDesc, RoadDesc, SettlementDesc},
};
use agf_core::{Placement, Shape, mesh::Mesh};
use agf_geom::BuildingAnchor;
use agf_wb_kit::{building_style::BuildingStyle, kit::{self, BuildingForm, Kit}, kit_build, kit_mesh};
use anyhow::{Context, Result, ensure};
use glam::{Mat4, Vec2, Vec3};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock},
};

/// An assembled building: LOD meshes (index 0 nearest) with materials bound.
#[derive(Debug)]
pub struct KitLods {
    pub lods: Vec<Arc<Mesh>>,
    pub switch_m: [f32; 2],
    /// Ground-floor footprint `[w, d]` (m).
    pub footprint: [f32; 2],
    pub report: Value,
    /// Decal anchors from the assembled geometry (building-local).
    pub decal_anchors: Arc<kit_build::DecalAnchors>,
    /// Lit window interiors, drawn as their own shape so they can follow the time of day.
    pub glow: Option<Arc<Glow>>,
}

/// The lit-window interiors of a building: an emissive and a dark version of the same mesh,
/// the sun gate, and the spill lights in building-local space.
#[derive(Debug)]
pub struct Glow {
    pub lit: Arc<Mesh>,
    pub dark: Arc<Mesh>,
    pub lit_below_sun_deg: f32,
    pub lights: Vec<agf_render::PointLight>,
}

impl Glow {
    pub fn is_lit(&self, sun_altitude_deg: f32) -> bool {
        sun_altitude_deg < self.lit_below_sun_deg
    }
}

/// A placed kit building whose mesh is swapped per camera distance.
#[derive(Clone, Debug)]
pub struct BuildingLod {
    pub shape: usize,
    pub lods: Vec<Arc<Mesh>>,
    pub switch_m: [f32; 2],
    pub center: Vec3,
    pub decal_anchors: Arc<kit_build::DecalAnchors>,
    /// The building's lit-window shape and its glow data.
    pub glow: Option<(usize, Arc<Glow>)>,
}

/// Switch every building's window interiors for the sun altitude and return the spill lights
/// of the lit ones (world space).
pub fn apply_glow(
    shapes: &mut [Shape],
    lods: &[BuildingLod],
    sun_altitude_deg: f32,
) -> Vec<agf_render::PointLight> {
    let mut lights = Vec::new();
    for b in lods {
        let Some((idx, g)) = &b.glow else { continue };
        let lit = g.is_lit(sun_altitude_deg);
        if let Some(sh) = shapes.get_mut(*idx) {
            sh.placement.mesh = Some(Arc::clone(if lit { &g.lit } else { &g.dark }));
        }
        if lit && let Some(sh) = shapes.get(b.shape) {
            let m = sh.placement.model;
            for l in &g.lights {
                lights.push(agf_render::PointLight {
                    pos: m.transform_point3(Vec3::from(l.pos)).to_array(),
                    ..*l
                });
            }
        }
    }
    lights
}

/// The glow shape of a building placed with `model` (starts dark).
pub fn glow_shape(g: &Glow, model: Mat4, object: &str) -> Shape {
    let [min, max] = g.dark.bounds;
    Shape {
        placement: Placement {
            mesh: Some(Arc::clone(&g.dark)),
            model,
            ..Default::default()
        },
        min,
        max,
        color: [1.0; 4],
        object: Some(format!("{object}:windows")),
        cell: None,
    }
}

impl BuildingLod {
    pub fn pick(&self, eye: Vec3) -> usize {
        let d = self.center.distance(eye);
        let i = if d < self.switch_m[0] {
            0
        } else if d < self.switch_m[1] {
            1
        } else {
            2
        };
        i.min(self.lods.len() - 1)
    }
}

/// Swap every building's mesh for `eye`; true when something changed.
pub fn apply_lod(shapes: &mut [Shape], lods: &[BuildingLod], eye: Vec3) -> bool {
    let mut changed = false;
    for b in lods {
        let want = &b.lods[b.pick(eye)];
        if let Some(sh) = shapes.get_mut(b.shape)
            && !sh
                .placement
                .mesh
                .as_ref()
                .is_some_and(|m| Arc::ptr_eq(m, want))
        {
            // Shapes place the mesh's unit cube by `min`/`max`, so they follow the LOD's bounds.
            sh.placement.mesh = Some(Arc::clone(want));
            sh.min = want.bounds[0];
            sh.max = want.bounds[1];
            changed = true;
        }
    }
    changed
}

fn kit_cache() -> &'static Mutex<HashMap<String, Arc<Kit>>> {
    static C: OnceLock<Mutex<HashMap<String, Arc<Kit>>>> = OnceLock::new();
    C.get_or_init(Default::default)
}

pub fn load_kit(id: &str) -> Result<Arc<Kit>> {
    if let Some(k) = kit_cache().lock().unwrap().get(id) {
        return Ok(Arc::clone(k));
    }
    let k = Arc::new(load_kit_asset(id)?);
    kit_cache()
        .lock()
        .unwrap()
        .insert(id.to_owned(), Arc::clone(&k));
    Ok(k)
}

/// The library set a kit material binds: its `set` id first, else its `role`.
fn material_set(
    lib: &Library,
    m: &kit::KitMaterial,
) -> Result<Option<(String, Arc<agf_assets::pbr_library::PbrSet>)>> {
    if let Some(id) = &m.set
        && let Some(set) = lib.set(id, crate::scanned_materials::MATERIAL_TEXTURE_SIZE)?
    {
        return Ok(Some((m.role.clone().unwrap_or_default(), set)));
    }
    if let Some(role) = &m.role
        && let Some(set) = lib.role(role, crate::scanned_materials::MATERIAL_TEXTURE_SIZE)?
    {
        return Ok(Some((role.clone(), set)));
    }
    Ok(None)
}

/// Kit materials that bind to a texture set (role-less materials count: they need none, but
/// trim sheets and cut-out cards must bind to be used).
fn available(kit: &Kit) -> Result<std::collections::BTreeSet<String>> {
    let mut out = std::collections::BTreeSet::new();
    let lib = Library::shared();
    for (name, m) in &kit.materials {
        let textured = match lib {
            Some(lib) => material_set(lib, m)?.is_some(),
            None => false,
        };
        if textured || (m.role.is_none() && m.set.is_none()) {
            out.insert(name.clone());
        }
    }
    // Trim sheets and cards are images: a role-less fallback colour does not count.
    if let Some(t) = &kit.trim
        && !lib.is_some_and(|l| {
            material_set(l, &kit.materials[&t.material])
                .ok()
                .flatten()
                .is_some()
        })
    {
        out.remove(&t.material);
    }
    for p in kit.pieces.values() {
        if let kit::Piece::Opening(o) = p
            && let Some(c) = &o.card
        {
            for mname in std::iter::once(&c.material).chain(&c.shutter_material) {
                if !lib.is_some_and(|l| {
                    material_set(l, &kit.materials[mname])
                        .ok()
                        .flatten()
                        .is_some()
                }) {
                    out.remove(mname);
                }
            }
        }
    }
    Ok(out)
}

/// Bind each part's kit material (set id or role, tinted per variant). Role-less materials
/// (glass, iron, void) keep their fallback colour. Returns the number bound.
fn bind(kit: &Kit, mesh: &mut Mesh, slots: &[kit_mesh::Slot]) -> Result<usize> {
    let Some(lib) = Library::shared() else {
        return Ok(0);
    };
    let mut n = 0;
    for (part, slot) in mesh.parts.iter_mut().zip(slots) {
        let mat = &kit.materials[&slot.material];
        let Some((role, set)) = material_set(lib, mat)? else {
            continue;
        };
        let emissive = part.material.emissive;
        let cutoff = part.material.cutoff;
        crate::scanned_materials::bind_part(
            part,
            &set,
            crate::scanned_materials::graded_albedo(&role, &set),
            1.0 / set.world_size_m,
        );
        part.material.base = [slot.tint[0], slot.tint[1], slot.tint[2], 1.0];
        part.material.emissive = emissive;
        part.material.cutoff = cutoff;
        if let Some(o) = mat.occlusion {
            part.material.occlusion = o.clamp(0.0, 1.0);
        }
        // Trim sheets and cut-out cards carry 0..1 UVs (not metres).
        if kit
            .trim
            .as_ref()
            .is_some_and(|t| t.material == slot.material)
            || mat.alpha_cutoff.is_some()
        {
            for v in &mut part.vertices {
                v.uv = [v.uv[0] * set.world_size_m, v.uv[1] * set.world_size_m];
            }
        }
        n += 1;
    }
    Ok(n)
}

fn lods_cache() -> &'static Mutex<HashMap<String, Arc<KitLods>>> {
    static C: OnceLock<Mutex<HashMap<String, Arc<KitLods>>>> = OnceLock::new();
    C.get_or_init(Default::default)
}

/// Assemble (or fetch) the building `kit` + `form` + `style`.
pub fn kit_building(
    kit_id: &str,
    form: &BuildingForm,
    style: &BuildingStyle,
) -> Result<Arc<KitLods>> {
    kit_building_with_mode(kit_id, form, style, false)
}

/// Assemble (or fetch) a kit building, optionally in untextured massing mode (`massing = true`:
/// skips texel-density lint, scanned PBR texture binding and window glow; textured builds keep
/// every lint and material untouched).
pub fn kit_building_with_mode(
    kit_id: &str,
    form: &BuildingForm,
    style: &BuildingStyle,
    massing: bool,
) -> Result<Arc<KitLods>> {
    let key = format!(
        "{kit_id}|m={}|{}|{}",
        u8::from(massing),
        serde_json::to_string(form)?,
        serde_json::to_string(style)?
    );
    if let Some(hit) = lods_cache().lock().unwrap().get(&key) {
        return Ok(Arc::clone(hit));
    }
    let kit = load_kit(kit_id)?;
    let start = std::time::Instant::now();
    let input = agf_wb_kit::KitBuildingInput {
        kit: (*kit).clone(),
        form: form.clone(),
        style: style.clone(),
        available: if massing { None } else { Some(available(&kit)?) },
        skip_texel_lint: massing,
        massing,
    };
    let built = agf_wb_kit::run_kit_building(&input)
        .with_context(|| format!("assemble kit `{kit_id}`"))?;
    let mut lods = Vec::with_capacity(built.lods.len());
    let mut tris = Vec::with_capacity(built.lods.len());
    for (mut mesh, slots) in built.lods {
        if !massing {
            bind(&kit, &mut mesh, &slots)?;
        }
        tris.push(
            mesh.parts
                .iter()
                .map(|p| p.indices.len() / 3)
                .sum::<usize>(),
        );
        lods.push(Arc::new(mesh));
    }
    let report = json!({
        "kit": kit_id,
        "triangles_per_lod": tris,
        "pieces": built.report.pieces,
        "trim_used": built.report.trim_used,
        "cut_out_cards": built.report.cards,
        "parallax_cards_not_run": built.report.parallax_not_run,
        "decal_anchors": {
            "wall_base": built.report.decal_anchors.wall_base.len(),
            "thresholds": built.report.decal_anchors.thresholds.len(),
            "under_eave": built.report.decal_anchors.under_eave.len(),
            "beam_plaster": built.report.decal_anchors.beam_plaster.len(),
        },
        "assemble_ms": (start.elapsed().as_secs_f64() * 10000.0).round() / 10.0,
    });
    let glow = built.glow.map(|g| {
        Arc::new(Glow {
            lit: Arc::new(g.lit),
            dark: Arc::new(g.dark),
            lit_below_sun_deg: g.lit_below_sun_deg,
            lights: g
                .lights
                .into_iter()
                .map(|l| agf_render::PointLight {
                    pos: l.pos,
                    range: l.range,
                    color: l.color,
                    intensity: l.intensity,
                    flicker_hz: l.flicker_hz,
                    flicker_amp: l.flicker_amp,
                    seed: l.seed,
                    spot_dir: [0.0, -1.0, 0.0],
                    spot_cos_outer: -1.0,
                    spot_cos_inner: -1.0,
                })
                .collect(),
        })
    });
    let out = Arc::new(KitLods {
        lods,
        switch_m: built.switch_m,
        footprint: built.footprint,
        report,
        decal_anchors: Arc::new(built.report.decal_anchors),
        glow,
    });
    lods_cache().lock().unwrap().insert(key, Arc::clone(&out));
    Ok(out)
}

/// The kit building for a world-file building entry (`None` without `kit`).
pub fn for_desc(b: &BuildingDesc) -> Result<Option<Arc<KitLods>>> {
    for_desc_with(b, false)
}

/// [`for_desc`] with an explicit massing-mode flag.
pub fn for_desc_with(b: &BuildingDesc, massing: bool) -> Result<Option<Arc<KitLods>>> {
    match &b.kit {
        Some(k) => Ok(Some(
            kit_building_with_mode(k, &b.form.clone().unwrap_or_default(), &b.style, massing)
                .with_context(|| format!("building `{}`", b.id))?,
        )),
        None => Ok(None),
    }
}

/// Ground height for a footprint: the mean of its corners and centre (the plinth and
/// foundation cover the downhill side, uphill buries a little).
pub fn seat_height(ground: &dyn Fn(f32, f32) -> f32, c: Vec2, yaw: f32, half: [f32; 2]) -> f32 {
    let (s, co) = yaw.sin_cos();
    let mut sum = ground(c.x, c.y);
    for (sx, sz) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        let (lx, lz) = (sx * half[0], sz * half[1]);
        sum += ground(c.x + lx * co + lz * s, c.y - lx * s + lz * co);
    }
    sum / 5.0 - 0.03
}

/// A building shape at `pos` / `yaw` (LOD0 mesh).
pub fn shape(k: &KitLods, pos: Vec3, yaw: f32, object: String) -> Shape {
    let mesh = Arc::clone(&k.lods[0]);
    let [min, max] = mesh.bounds;
    Shape {
        placement: Placement {
            mesh: Some(mesh),
            model: Mat4::from_translation(pos) * Mat4::from_rotation_y(yaw),
            ..Default::default()
        },
        min,
        max,
        color: [1.0; 4],
        object: Some(object),
        cell: None,
    }
}

/// World-space decal anchors of every placed kit building, by object id.
pub fn world_decal_anchors(
    shapes: &[Shape],
    lods: &[BuildingLod],
) -> Vec<(String, kit_build::DecalAnchors)> {
    lods.iter()
        .filter_map(|b| {
            let sh = shapes.get(b.shape)?;
            Some((
                sh.object.clone().unwrap_or_default(),
                b.decal_anchors.transformed(sh.placement.model),
            ))
        })
        .collect()
}

/// Placed settlement buildings.
#[derive(Default)]
pub struct Placed {
    pub shapes: Vec<Shape>,
    pub lods: Vec<BuildingLod>,
    pub anchors: Vec<BuildingAnchor>,
    pub stats: Vec<Value>,
}

/// Lay out `settlements[]`: `count` buildings every `spacing_m` along the road, alternating
/// sides, fronts facing the road, assets cycling through the named kit buildings; each
/// instance gets its own seed. `first_shape` is the index the first shape will have.
pub fn place_settlements(
    settlements: &[SettlementDesc],
    roads: &[RoadDesc],
    buildings: &[BuildingDesc],
    ground: &dyn Fn(f32, f32) -> f32,
    first_shape: usize,
    diagnostics: &mut Vec<String>,
) -> Result<Placed> {
    place_settlements_with(settlements, roads, buildings, ground, first_shape, false, diagnostics)
}

/// [`place_settlements`] with an explicit massing-mode flag (pure Rust default path).
pub fn place_settlements_with(
    settlements: &[SettlementDesc],
    roads: &[RoadDesc],
    buildings: &[BuildingDesc],
    ground: &dyn Fn(f32, f32) -> f32,
    first_shape: usize,
    massing: bool,
    diagnostics: &mut Vec<String>,
) -> Result<Placed> {
    let (placed, _) = place_settlements_with_rules(
        settlements,
        roads,
        buildings,
        ground,
        first_shape,
        massing,
        &crate::world_gen::GenRuleSwitch::RustDefault,
        diagnostics,
    )?;
    Ok(placed)
}

/// [`place_settlements_with`] using the ARCH-M3B B3–B4 dual-path planner (`RustDefault` or
/// `Luau` with D3 exact-`f32` validation and automatic Rust fallback).
#[allow(clippy::too_many_arguments)]
pub fn place_settlements_with_rules(
    settlements: &[SettlementDesc],
    roads: &[RoadDesc],
    buildings: &[BuildingDesc],
    ground: &dyn Fn(f32, f32) -> f32,
    first_shape: usize,
    massing: bool,
    settlement_rule: &crate::world_gen::GenRuleSwitch,
    diagnostics: &mut Vec<String>,
) -> Result<(Placed, Vec<crate::world_gen::GenRuleProvenance>)> {
    let mut inputs = Vec::with_capacity(settlements.len());
    let mut plans = Vec::with_capacity(settlements.len());
    let mut provenances = Vec::with_capacity(settlements.len());
    let mut staged_diags = Vec::new();

    for s in settlements {
        let input = crate::world_gen::settlement_input_from_world(s, roads, buildings)?;
        let (plan, prov) = crate::world_gen::plan_settlement_with_switch(
            &input,
            settlement_rule,
            &mut staged_diags,
        )?;
        inputs.push(input);
        plans.push(plan);
        provenances.push(prov);
    }

    let placed = execute_settlement_plans(
        &plans,
        &inputs,
        buildings,
        ground,
        first_shape,
        massing,
        &mut staged_diags,
    )?;
    diagnostics.extend(staged_diags);
    Ok((placed, provenances))
}

/// Pure Rust B3 execution kernel consuming validated [`crate::world_gen::SettlementPlan`]s.
///
/// Owns all road polyline evaluation, kit LOD assembly, neighbour overlap rejection, 5-point
/// ground seating, and atomic diagnostic publication.
pub fn execute_settlement_plans(
    plans: &[crate::world_gen::SettlementPlan],
    inputs: &[crate::world_gen::SettlementPlanInput],
    buildings: &[BuildingDesc],
    ground: &dyn Fn(f32, f32) -> f32,
    first_shape: usize,
    massing: bool,
    diagnostics: &mut Vec<String>,
) -> Result<Placed> {
    use crate::world_gen::{FacingSpec, RoadPosSpec, SettlementDecision, SettlementSkipReason, road};

    ensure!(
        plans.len() == inputs.len(),
        "settlement plan count ({}) != input count ({})",
        plans.len(),
        inputs.len()
    );
    let mut out = Placed::default();
    let mut staged_diags = Vec::new();
    let mut taken: Vec<(Vec2, f32)> = Vec::new();

    for (plan, input) in plans.iter().zip(inputs) {
        let r = &input.road;
        ensure!(
            plan.road_id == r.id,
            "settlement `{}` road_id mismatch: plan has `{}`, input has `{}`",
            plan.settlement_id,
            plan.road_id,
            r.id
        );
        let mut placed = 0_u32;
        for dec in &plan.decisions {
            match dec {
                SettlementDecision::Skip {
                    instance_index,
                    asset_id,
                    reason,
                } => match reason {
                    SettlementSkipReason::UnknownAsset => staged_diags.push(format!(
                        "settlement `{}`: asset `{asset_id}` is not a `buildings[]` entry; skipped",
                        plan.settlement_id
                    )),
                    SettlementSkipReason::MissingKit => staged_diags.push(format!(
                        "settlement `{}`: building `{asset_id}` has no kit; skipped",
                        plan.settlement_id
                    )),
                    SettlementSkipReason::RuleFiltered => staged_diags.push(format!(
                        "settlement `{}`: instance {instance_index} (`{asset_id}`) filtered by rule; skipped",
                        plan.settlement_id
                    )),
                },
                SettlementDecision::Place {
                    instance_index,
                    object_id,
                    asset_id,
                    road_pos,
                    side,
                    setback_m,
                    facing,
                    style_seed,
                } => {
                    let desc = buildings
                        .iter()
                        .find(|b| &b.id == asset_id)
                        .with_context(|| format!("missing building `{asset_id}`"))?;
                    let kit_id = desc
                        .kit
                        .as_deref()
                        .with_context(|| format!("building `{asset_id}` missing kit"))?;

                    let along = match *road_pos {
                        RoadPosSpec::CenteredSlot {
                            slot_index,
                            slot_count,
                            spacing_m,
                        } => (r.center_s_m
                            + (slot_index as f32 - (slot_count - 1) as f32 * 0.5) * spacing_m)
                            .clamp(0.0, r.total_length_m),
                        RoadPosSpec::AlongM { s_m } => s_m.clamp(0.0, r.total_length_m),
                    };
                    let (p, t) = road::road_frame(&r.points, along);
                    let side_sign = side.sign();
                    let left = Vec2::new(-t.y, t.x);
                    let mut style = desc.style.clone();
                    style.seed = *style_seed;
                    let kb = kit_building_with_mode(
                        kit_id,
                        &desc.form.clone().unwrap_or_default(),
                        &style,
                        massing,
                    )?;
                    let [w, d] = kb.footprint;
                    let c = p + left * side_sign * (r.width_m * 0.5 + *setback_m + d * 0.5);
                    let radius = 0.5 * (w * w + d * d).sqrt();
                    if taken
                        .iter()
                        .any(|(q, rad)| q.distance(c) < (rad + radius) * 0.85)
                    {
                        staged_diags.push(format!(
                            "settlement `{}`: instance {instance_index} overlaps a neighbour; skipped",
                            plan.settlement_id
                        ));
                        continue;
                    }
                    taken.push((c, radius));
                    let (face, yaw) = match *facing {
                        FacingSpec::TowardRoad => {
                            let f = -left * side_sign;
                            (f, f.x.atan2(f.y))
                        }
                        FacingSpec::AwayFromRoad => {
                            let f = left * side_sign;
                            (f, f.x.atan2(f.y))
                        }
                        FacingSpec::CustomYaw { yaw } => {
                            let y = yaw.to_rad();
                            (Vec2::new(y.sin(), y.cos()), y)
                        }
                    };
                    let y = seat_height(ground, c, yaw, [w * 0.5, d * 0.5]);
                    let pos = Vec3::new(c.x, y, c.y);
                    let bshape = shape(&kb, pos, yaw, object_id.clone());
                    let base = first_shape + out.shapes.len();
                    let glow = kb.glow.as_ref().map(|g| (base + 1, Arc::clone(g)));
                    out.lods.push(BuildingLod {
                        shape: base,
                        lods: kb.lods.clone(),
                        switch_m: kb.switch_m,
                        center: pos + Vec3::Y * 3.0,
                        decal_anchors: Arc::clone(&kb.decal_anchors),
                        glow,
                    });
                    let model = bshape.placement.model;
                    out.shapes.push(bshape);
                    if let Some(g) = &kb.glow {
                        out.shapes.push(glow_shape(g, model, object_id));
                    }
                    out.anchors.push(BuildingAnchor {
                        id: object_id.clone(),
                        center: [c.x, c.y],
                        yaw,
                        half: [w * 0.5, d * 0.5],
                        door_dir: Some([face.x, face.y]),
                    });
                    placed += 1;
                }
            }
        }
        out.stats.push(json!({
            "settlement": plan.settlement_id,
            "placed": placed,
            "requested": plan.requested,
        }));
    }
    ensure!(out.shapes.len() >= out.lods.len(), "settlement bookkeeping");
    diagnostics.extend(staged_diags);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settlements_place_buildings_facing_the_road_with_lods() -> Result<()> {
        let roads: Vec<RoadDesc> = serde_json::from_value(
            json!([{"id": "r", "points": [[-100, 0], [100, 0]], "width_m": 4}]),
        )?;
        let buildings: Vec<BuildingDesc> = serde_json::from_value(json!([
            {"id": "hall", "kit": "monastery", "style": {"seed": 3}},
            {"id": "cell", "kit": "monastery", "form": {"footprint_m": [5, 4], "floors": 1}}
        ]))?;
        let settlements: Vec<SettlementDesc> = serde_json::from_value(
            json!([{"id": "s", "along_road": "r", "count": 4, "spacing_m": 18, "assets": ["hall", "cell", "ghost"]}]),
        )?;
        let flat = |_x: f32, _z: f32| 2.0;
        let mut diags = Vec::new();
        let p = place_settlements(&settlements, &roads, &buildings, &flat, 10, &mut diags)?;
        assert!(diags.iter().any(|d| d.contains("ghost")));
        assert_eq!(p.lods.len(), 3);
        for (a, l) in p.anchors.iter().zip(&p.lods) {
            // Fronts face the road (z = 0): door direction points toward it.
            assert!(
                a.center[1].signum() * a.door_dir.unwrap()[1] < -0.99,
                "{a:?}"
            );
            assert!(a.center[1].abs() > 2.0 + 3.0);
            assert!(l.lods.len() >= 2 && l.shape >= 10);
            assert_eq!(l.pick(l.center), 0);
            assert_eq!(l.pick(l.center + Vec3::X * 1000.0), l.lods.len() - 1);
        }
        // Instances of the same asset differ (per-instance seed).
        assert!(!Arc::ptr_eq(
            &p.shapes[0].placement.mesh.clone().unwrap(),
            &p.shapes[2].placement.mesh.clone().unwrap()
        ));
        Ok(())
    }
}
