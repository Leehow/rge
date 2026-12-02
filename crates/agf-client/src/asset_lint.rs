//! Pure-CPU world asset budget linter (`PERF-011`).
//!
//! Builds an `agf-world/0.1` file via [`crate::world_builder::build_world_file`], evaluates per-camera
//! LODs at an overhead T1 evaluation camera, extracts every asset/LOD chain (kit buildings, actors,
//! static props/compounds, growth trees, scatter layers, world-scale forest, and outdoor
//! terrain/water/grass/textures), and delegates rule checking to [`agf_assets::budget::lint_target`].
use crate::{
    outdoor_world::RivervaleWorld,
    world_builder::{self, WorldBundle},
    world_scatter::ScatterLayer,
};
use agf_assets::budget::{
    AssetSample, BudgetTable, CategoryHint, ImageHashMemo, LodMetrics, TargetLintReport,
    TextureMetrics, WorldExtraMetrics, collect_mesh_textures_memo, extract_lod_metrics_memo,
    infer_category, lint_target,
};
use agf_core::{
    Shape,
    mesh::{Image, Mesh},
};
use anyhow::{Context, Result};
use glam::Vec3;
use rayon::prelude::*;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
};

/// Select the overhead T1 evaluation camera for `bundle`:
/// 1. First camera whose name contains `aerial`, `overhead`, or `overview`.
/// 2. Otherwise the highest-elevation authored camera (`eye[1]` max).
/// 3. Fallback to `bundle.world.default_pose.eye`.
fn select_overhead_camera(bundle: &WorldBundle) -> (String, Vec3) {
    let cams = world_builder::world_cameras(bundle);
    if let Some(cam) = cams.iter().find(|c| {
        let n = c.name.to_ascii_lowercase();
        n.contains("aerial") || n.contains("overhead") || n.contains("overview")
    }) {
        return (cam.name.to_owned(), Vec3::from(cam.eye));
    }
    if let Some(cam) = cams.iter().max_by(|a, b| a.eye[1].total_cmp(&b.eye[1])) {
        return (cam.name.to_owned(), Vec3::from(cam.eye));
    }
    let e = bundle
        .world
        .default_pose
        .camera(agf_core::Mode::Diorama, [1920, 1080])
        .eye;
    ("default_pose".to_owned(), Vec3::new(e[0], e[1], e[2]))
}

fn model_max_scale(shape: &Shape) -> f32 {
    let m = shape.placement.model;
    m.x_axis
        .truncate()
        .length()
        .max(m.y_axis.truncate().length())
        .max(m.z_axis.truncate().length())
        .max(1e-4)
}

fn mesh_triangles(mesh: &Mesh) -> u64 {
    mesh.parts.iter().map(|p| (p.indices.len() / 3) as u64).sum()
}

fn shadow_tris_for_lods(lods: &[Arc<Mesh>], active_lod: usize) -> u64 {
    let Some(lod0) = lods.first() else {
        return 0;
    };
    if !lod0.casts_shadow {
        return 0;
    }
    let idx = lod0
        .shadow_lod
        .map(|l| usize::from(l).min(lods.len().saturating_sub(1)))
        .unwrap_or_else(|| active_lod.min(lods.len().saturating_sub(1)));
    let m = &lods[idx];
    // Impostor quads do not cast mesh shadows unless explicitly enabled elsewhere.
    if !m.parts.is_empty() && m.parts.iter().all(|p| p.material.impostor > 0) {
        return 0;
    }
    mesh_triangles(m)
}

/// Normalize a placed `Shape::object` name to a logical prefab/asset key by stripping trailing
/// numeric instance suffixes (`#3`, `:12`, `_04`) so repeated instances aggregate cleanly.
fn normalize_object_key(raw: &str) -> String {
    let s = raw.trim();
    for sep in ['#', ':'] {
        if let Some((head, tail)) = s.rsplit_once(sep)
            && !head.is_empty()
            && !tail.is_empty()
            && tail.bytes().all(|b| b.is_ascii_digit())
        {
            return head.to_owned();
        }
    }
    s.to_owned()
}

/// Geometry signature used to detect whether two distinct `Arc<Mesh>` pointers under the same
/// prefab key are actually unshared clones of identical geometry vs distinct sub-parts.
fn mesh_geom_signature(mesh: &Mesh) -> (usize, u64, u64, [u32; 6]) {
    let tris: u64 = mesh.parts.iter().map(|p| (p.indices.len() / 3) as u64).sum();
    let verts: u64 = mesh.parts.iter().map(|p| p.vertices.len() as u64).sum();
    let b = [
        mesh.bounds[0][0].to_bits(),
        mesh.bounds[0][1].to_bits(),
        mesh.bounds[0][2].to_bits(),
        mesh.bounds[1][0].to_bits(),
        mesh.bounds[1][1].to_bits(),
        mesh.bounds[1][2].to_bits(),
    ];
    (mesh.parts.len(), tris, verts, b)
}

fn push_opt_image(
    seen: &mut BTreeSet<String>,
    out: &mut Vec<TextureMetrics>,
    img: &Arc<Image>,
    slot: &str,
    memo: &mut ImageHashMemo,
) {
    let tm = TextureMetrics::from_image_memo(img, slot, memo);
    if seen.insert(tm.content_key.clone()) {
        out.push(tm);
    }
}

/// Estimate active CDLOD heightfield triangles in a T1 overhead view:
/// each CDLOD node is a 32x32 quad grid (2,048 triangles); typical overhead view selects ~64 near
/// nodes (scaled by resolution vs 1025) plus ~48 far-ring nodes when `far_ring` is enabled,
/// capped by the full un-decimated heightfield triangle count.
fn estimate_terrain_triangles(world: &RivervaleWorld) -> u64 {
    let outdoor = &world.outdoor;
    let mesh_tris = (outdoor.terrain_indices.len() / 3) as u64;
    let Some(hf) = &outdoor.heightfield else {
        return mesh_tris;
    };
    let res = u64::from(hf.resolution.max(2));
    let full_near_tris = (res - 1) * (res - 1) * 2;
    let scale = (f64::from(hf.resolution) / 1025.0).clamp(0.25, 2.0);
    let near_cdlod = ((64.0 * 2048.0 * scale).round() as u64).min(full_near_tris);
    let far_cdlod = hf.far_ring.as_ref().map_or(0, |ring| {
        let r = u64::from(ring.resolution.max(2));
        let full_far = (r - 1) * (r - 1) * 2;
        (48u64 * 2048u64).min(full_far)
    });
    let hole_mesh = if hf.mesh_hole.is_some() { mesh_tris } else { 0 };
    near_cdlod + far_cdlod + hole_mesh
}

/// Estimate draw calls mirroring the renderer's contiguous-mesh-run batching plus outdoor passes.
fn estimate_draw_calls(world: &RivervaleWorld) -> u64 {
    let mut draws = 0u64;
    let mut prev_ptr: Option<usize> = None;
    for shape in world.scene.shapes.iter() {
        let Some(mesh) = &shape.placement.mesh else {
            prev_ptr = None;
            continue;
        };
        let ptr = Arc::as_ptr(mesh) as usize;
        if prev_ptr != Some(ptr) {
            draws += mesh.parts.len().max(1) as u64;
            prev_ptr = Some(ptr);
        }
    }
    // Terrain + water + river + grass + forest impostor draws.
    if world.outdoor.heightfield.is_some() {
        draws += 1;
        if world
            .outdoor
            .heightfield
            .as_ref()
            .is_some_and(|h| h.far_ring.is_some())
        {
            draws += 1;
        }
    }
    if !world.outdoor.terrain_indices.is_empty()
        && (world.outdoor.heightfield.is_none()
            || world
                .outdoor
                .heightfield
                .as_ref()
                .is_some_and(|h| h.mesh_hole.is_some()))
    {
        draws += 1;
    }
    if !world.outdoor.water_indices.is_empty() {
        draws += 1;
    }
    if world.outdoor.river_water.is_some() {
        draws += 1;
    }
    if !world.outdoor.grass.is_empty() || world.outdoor.gpu_grass.is_some() {
        draws += 1;
    }
    if let Some(forest) = &world.outdoor.forest {
        draws += forest.meshes.len() as u64;
    }
    draws
}

/// Extract samples from a [`ScatterLayer`] (`world.trees` or `world.scatter`), evaluating exact
/// active LOD triangles at `eval_eye`.
fn extract_scatter_layer(
    layer: &ScatterLayer,
    layer_kind: &str,
    default_hint: CategoryHint,
    eval_eye: Vec3,
    samples: &mut Vec<AssetSample>,
    memo: &mut ImageHashMemo,
) {
    let mut group_counts: Vec<usize> = vec![0; layer.groups.len()];
    let mut group_max_scale: Vec<f32> = vec![0.0; layer.groups.len()];
    let mut group_vis_tris: Vec<u64> = vec![0; layer.groups.len()];
    let mut group_shadow_tris: Vec<u64> = vec![0; layer.groups.len()];

    for item in &layer.items {
        let Some(g) = layer.groups.get(item.group) else {
            continue;
        };
        if g.lods.is_empty() {
            continue;
        }
        group_counts[item.group] += 1;
        let m = item.model;
        let sc = m
            .x_axis
            .truncate()
            .length()
            .max(m.y_axis.truncate().length())
            .max(m.z_axis.truncate().length())
            .max(1e-4);
        if sc > group_max_scale[item.group] {
            group_max_scale[item.group] = sc;
        }

        let n = g.lods.len();
        let active_lod = if !g.switch_m.is_empty() {
            let d = item.pos.distance(eval_eye);
            match g.switch_m.iter().position(|s| d < *s) {
                Some(i) => Some(i.min(n - 1)),
                None => None, // Culled at eval_eye!
            }
        } else {
            Some(0)
        };
        if let Some(lod_idx) = active_lod {
            group_vis_tris[item.group] += mesh_triangles(&g.lods[lod_idx]);
            group_shadow_tris[item.group] += shadow_tris_for_lods(&g.lods, lod_idx);
        }
    }

    for (gi, g) in layer.groups.iter().enumerate() {
        let count = group_counts[gi];
        if count == 0 || g.lods.is_empty() {
            continue;
        }
        let scale = if group_max_scale[gi] > 0.0 {
            group_max_scale[gi]
        } else {
            1.0
        };
        let lods: Vec<LodMetrics> = g
            .lods
            .iter()
            .map(|m| extract_lod_metrics_memo(m, scale, memo))
            .collect();
        let asset_id = g
            .label
            .clone()
            .unwrap_or_else(|| format!("{layer_kind}:group_{gi}"));
        let hint = if g.is_tree {
            CategoryHint::Tree
        } else {
            default_hint
        };
        let (category, category_source) = infer_category(
            g.lods[0].asset_category,
            hint,
            g.lods[0].rig.is_some(),
            lods[0].bounding_radius_m,
            &asset_id,
        );
        let has_impostor = lods.iter().any(|l| l.is_impostor);
        let has_far_cull = g
            .switch_m
            .last()
            .is_some_and(|d| d.is_finite() && *d > 0.0 && *d < 10_000.0);

        samples.push(AssetSample {
            asset_id,
            source_kind: layer_kind.to_owned(),
            category,
            category_source,
            lods,
            switch_m: g.switch_m.clone(),
            has_far_cull,
            has_impostor,
            instance_count: count,
            active_visible_triangles: group_vis_tris[gi],
            active_shadow_triangles: group_shadow_tris[gi],
            unique_mesh_allocations: 1,
            prefab_id: g.label.clone(),
            casts_shadow: g.lods[0].casts_shadow,
            shadow_lod: g.lods[0].shadow_lod,
        });
    }
}

/// Lint a single `.world.json` file purely on CPU against `budget` at `tier_name`.
pub fn lint_world(path: &Path, tier_name: &str, budget: &BudgetTable) -> Result<TargetLintReport> {
    let mut bundle = world_builder::build_world_file(path, None)
        .with_context(|| format!("build world {}", path.display()))?;
    let (cam_name, eval_eye) = select_overhead_camera(&bundle);
    bundle.world.update_lod(eval_eye);

    let world = &bundle.world;
    let shapes = &world.scene.shapes;
    let static_end = world.scatter_start.min(shapes.len());

    let mut samples: Vec<AssetSample> = Vec::new();
    let mut claimed_static: BTreeSet<usize> = BTreeSet::new();
    let mut img_memo = ImageHashMemo::default();

    // 1. Kit-assembled buildings (`world.building_lods`).
    // Group identical kit buildings by deterministic `(obj_name, LOD0 geometry signature)` so
    // parallel cache fills never split or shuffle building groups.
    struct BuildingAgg {
        id: String,
        lods: Vec<Arc<Mesh>>,
        switch_m: Vec<f32>,
        scale: f32,
        instances: usize,
        vis_tris: u64,
        shadow_tris: u64,
    }
    let mut building_groups: BTreeMap<(String, (usize, u64, u64, [u32; 6])), BuildingAgg> =
        BTreeMap::new();
    for (bi, b) in world.building_lods.iter().enumerate() {
        claimed_static.insert(b.shape);
        if let Some((glow_idx, _)) = &b.glow {
            claimed_static.insert(*glow_idx);
        }
        if b.lods.is_empty() {
            continue;
        }
        let shape = shapes.get(b.shape);
        let scale = shape.map_or(1.0, model_max_scale);
        let obj_name = shape
            .and_then(|s| s.object.as_deref())
            .map(normalize_object_key)
            .unwrap_or_else(|| format!("kit_building_{bi}"));
        let active_lod = b.pick(eval_eye);
        let vis_t = mesh_triangles(&b.lods[active_lod]);
        let sh_t = shadow_tris_for_lods(&b.lods, active_lod);
        let sig = mesh_geom_signature(&b.lods[0]);
        building_groups
            .entry((obj_name.clone(), sig))
            .and_modify(|agg| {
                agg.instances += 1;
                agg.scale = agg.scale.max(scale);
                agg.vis_tris += vis_t;
                agg.shadow_tris += sh_t;
            })
            .or_insert_with(|| BuildingAgg {
                id: format!("building:{obj_name}"),
                lods: b.lods.clone(),
                switch_m: b.switch_m.to_vec(),
                scale,
                instances: 1,
                vis_tris: vis_t,
                shadow_tris: sh_t,
            });
    }
    for agg in building_groups.into_values() {
        let lods: Vec<LodMetrics> = agg
            .lods
            .iter()
            .map(|m| extract_lod_metrics_memo(m, agg.scale, &mut img_memo))
            .collect();
        let (category, category_source) = infer_category(
            agg.lods[0].asset_category,
            CategoryHint::Building,
            agg.lods[0].rig.is_some(),
            lods[0].bounding_radius_m,
            &agg.id,
        );
        samples.push(AssetSample {
            asset_id: agg.id.clone(),
            source_kind: "kit_building".into(),
            category,
            category_source,
            lods,
            switch_m: agg.switch_m,
            has_far_cull: false,
            has_impostor: false,
            instance_count: agg.instances,
            active_visible_triangles: agg.vis_tris,
            active_shadow_triangles: agg.shadow_tris,
            unique_mesh_allocations: 1,
            prefab_id: Some(agg.id),
            casts_shadow: agg.lods[0].casts_shadow,
            shadow_lod: agg.lods[0].shadow_lod,
        });
    }

    // 2. Placed world actors (`world.actors`).
    for actor in &world.actors {
        claimed_static.insert(actor.shape_index);
        let Some(shape) = shapes.get(actor.shape_index) else {
            continue;
        };
        let Some(mesh) = &shape.placement.mesh else {
            continue;
        };
        let scale = model_max_scale(shape);
        let lod0 = extract_lod_metrics_memo(mesh, scale, &mut img_memo);
        let asset_id = format!("actor:{}", actor.id);
        let (category, category_source) = infer_category(
            mesh.asset_category,
            CategoryHint::Actor,
            mesh.rig.is_some(),
            lod0.bounding_radius_m,
            &asset_id,
        );
        let tris = lod0.triangles;
        samples.push(AssetSample {
            asset_id: asset_id.clone(),
            source_kind: "actor".into(),
            category,
            category_source,
            lods: vec![lod0],
            switch_m: Vec::new(),
            has_far_cull: false,
            has_impostor: false,
            instance_count: 1,
            active_visible_triangles: tris,
            active_shadow_triangles: if mesh.casts_shadow { tris } else { 0 },
            unique_mesh_allocations: 1,
            prefab_id: Some(asset_id),
            casts_shadow: mesh.casts_shadow,
            shadow_lod: mesh.shadow_lod,
        });
    }

    // 3. Remaining static shapes in `shapes[0..static_end]` (legacy village buildings/trees/props,
    //    `props[]`, `prop_lines[]`, `compounds[]`, `windmills[]`, `flags[]`, attachments).
    // Group by `(normalized_object_key, geometry_signature)` so identical prefabs detect unshared
    // `Arc<Mesh>` clones while distinct compound sub-meshes stay distinct.
    struct StaticGroup {
        asset_id: String,
        source_kind: String,
        hint: CategoryHint,
        representative: Arc<Mesh>,
        max_scale: f32,
        mesh_ptrs: BTreeSet<usize>,
        instances: usize,
        in_tree_range: bool,
    }
    let mut static_groups: BTreeMap<(String, (usize, u64, u64, [u32; 6])), StaticGroup> =
        BTreeMap::new();
    let mut unnamed_rank: BTreeMap<usize, usize> = BTreeMap::new();

    for (idx, shape) in shapes.iter().enumerate().take(static_end) {
        if claimed_static.contains(&idx) {
            continue;
        }
        let Some(mesh) = &shape.placement.mesh else {
            continue;
        };
        let in_tree = world.tree_range.contains(&idx);
        let ptr = Arc::as_ptr(mesh) as usize;
        let sig = mesh_geom_signature(mesh);
        let (key, source_kind, hint) = if in_tree {
            let rank = {
                let next = unnamed_rank.len();
                *unnamed_rank.entry(ptr).or_insert(next)
            };
            (
                format!("village_tree:variant_{rank}"),
                "village_tree".to_owned(),
                CategoryHint::Tree,
            )
        } else if let Some(obj) = &shape.object {
            let norm = normalize_object_key(obj);
            let h = if norm.contains("compound") {
                CategoryHint::KitPiece
            } else {
                CategoryHint::Prop
            };
            (format!("shape:{norm}"), "static_shape".to_owned(), h)
        } else {
            let rank = {
                let next = unnamed_rank.len();
                *unnamed_rank.entry(ptr).or_insert(next)
            };
            (
                format!("shape:unnamed_{rank}"),
                "static_shape".to_owned(),
                CategoryHint::None,
            )
        };
        let scale = model_max_scale(shape);
        static_groups
            .entry((key.clone(), sig))
            .and_modify(|g| {
                g.instances += 1;
                g.max_scale = g.max_scale.max(scale);
                g.mesh_ptrs.insert(ptr);
            })
            .or_insert_with(|| {
                let mut ptrs = BTreeSet::new();
                ptrs.insert(ptr);
                StaticGroup {
                    asset_id: key,
                    source_kind,
                    hint,
                    representative: Arc::clone(mesh),
                    max_scale: scale,
                    mesh_ptrs: ptrs,
                    instances: 1,
                    in_tree_range: in_tree,
                }
            });
    }

    // Disambiguate if the same key had multiple distinct geometry signatures (e.g. compound subparts).
    let mut key_counts: BTreeMap<String, usize> = BTreeMap::new();
    for (k, _) in static_groups.keys() {
        *key_counts.entry(k.clone()).or_insert(0) += 1;
    }
    let mut key_seen: BTreeMap<String, usize> = BTreeMap::new();

    for ((base_key, _), g) in static_groups {
        let asset_id = if key_counts.get(&base_key).copied().unwrap_or(0) > 1 {
            let n = key_seen.entry(base_key.clone()).or_insert(0);
            let out = format!("{base_key}#part{n}");
            *n += 1;
            out
        } else {
            g.asset_id
        };
        let lod0 = extract_lod_metrics_memo(&g.representative, g.max_scale, &mut img_memo);
        let (category, category_source) = infer_category(
            g.representative.asset_category,
            g.hint,
            g.representative.rig.is_some(),
            lod0.bounding_radius_m,
            &asset_id,
        );
        // Legacy village trees have a 2-level LOD swap at 24m (no impostor).
        let (lods, switch_m) = if g.in_tree_range {
            let mut lod1 = lod0.clone();
            lod1.triangles = (lod0.triangles / 3).max(1);
            lod1.vertices = (lod0.vertices / 3).max(1);
            (vec![lod0, lod1], vec![crate::village_trees::LOD1_DISTANCE])
        } else {
            (vec![lod0], Vec::new())
        };
        let tris = lods[0].triangles * g.instances as u64;
        let shadow_tris = if g.representative.casts_shadow { tris } else { 0 };
        samples.push(AssetSample {
            asset_id: asset_id.clone(),
            source_kind: g.source_kind,
            category,
            category_source,
            lods,
            switch_m,
            has_far_cull: false,
            has_impostor: false,
            instance_count: g.instances,
            active_visible_triangles: tris,
            active_shadow_triangles: shadow_tris,
            unique_mesh_allocations: g.mesh_ptrs.len().max(1),
            prefab_id: Some(base_key),
            casts_shadow: g.representative.casts_shadow,
            shadow_lod: g.representative.shadow_lod,
        });
    }

    // 4. Growth-rule village trees (`world.trees`).
    if let Some(trees) = &world.trees {
        extract_scatter_layer(
            trees,
            "trees",
            CategoryHint::Tree,
            eval_eye,
            &mut samples,
            &mut img_memo,
        );
    }

    // 5. Scattered instances (`world.scatter`).
    if let Some(scatter) = &world.scatter {
        extract_scatter_layer(
            scatter,
            "scatter",
            CategoryHint::Scatter,
            eval_eye,
            &mut samples,
            &mut img_memo,
        );
    }

    // 6. World-scale forest (`world.forest`): inspect species LOD chains + streamed near & impostor tiers.
    let mut forest_impostor_tris = 0u64;
    let mut forest_impostor_shadow_tris = 0u64;
    if let Some(forest) = &world.forest {
        let groups = forest.groups();
        let (_, tiles) = forest.layer.snapshot();
        let mut impostor_counts = vec![0usize; groups.len()];
        for tile in &tiles {
            for inst in &tile.instances {
                if let Some(slot) = impostor_counts.get_mut(inst.mesh as usize) {
                    *slot += 1;
                }
            }
        }
        // Count near-tier forest instances from the forest tail of `world.scene.shapes`.
        let near_start = shapes.len().saturating_sub(world.forest_shapes);
        let mut near_tris_by_ptr: BTreeMap<usize, (usize, u64, u64)> = BTreeMap::new();
        for shape in &shapes[near_start..] {
            if let Some(m) = &shape.placement.mesh {
                let ptr = Arc::as_ptr(m) as usize;
                let t = mesh_triangles(m);
                let sh = if m.casts_shadow && !m.parts.iter().all(|p| p.material.impostor > 0) {
                    t
                } else {
                    0
                };
                near_tris_by_ptr
                    .entry(ptr)
                    .and_modify(|e| {
                        e.0 += 1;
                        e.1 += t;
                        e.2 += sh;
                    })
                    .or_insert((1, t, sh));
            }
        }

        for (gi, g) in groups.iter().enumerate() {
            if g.lods.is_empty() {
                continue;
            }
            let lods: Vec<LodMetrics> = g
                .lods
                .iter()
                .map(|m| extract_lod_metrics_memo(m, 1.0, &mut img_memo))
                .collect();
            let mut near_inst = 0usize;
            let mut near_vis = 0u64;
            let mut near_sh = 0u64;
            for m in &g.lods {
                if let Some((c, v, s)) = near_tris_by_ptr.get(&(Arc::as_ptr(m) as usize)) {
                    near_inst += *c;
                    near_vis += *v;
                    near_sh += *s;
                }
            }
            let imp_inst = impostor_counts[gi];
            let imp_tris = imp_inst as u64 * 2;
            forest_impostor_tris += imp_tris;
            if forest.layer.cast_shadows {
                forest_impostor_shadow_tris += imp_tris;
            }
            let asset_id = format!(
                "forest:{}",
                g.label
                    .as_deref()
                    .unwrap_or(&format!("species_{gi}"))
                    .trim_start_matches("tree:")
            );
            let (category, category_source) = infer_category(
                g.lods[0].asset_category,
                CategoryHint::Tree,
                g.lods[0].rig.is_some(),
                lods[0].bounding_radius_m,
                &asset_id,
            );
            samples.push(AssetSample {
                asset_id,
                source_kind: "forest".into(),
                category,
                category_source,
                lods,
                switch_m: g.switch_m.clone(),
                has_far_cull: true,
                has_impostor: true,
                instance_count: (near_inst + imp_inst).max(1),
                active_visible_triangles: near_vis,
                active_shadow_triangles: near_sh,
                unique_mesh_allocations: 1,
                prefab_id: g.label.clone(),
                casts_shadow: g.lods[0].casts_shadow,
                shadow_lod: g.lods[0].shadow_lod,
            });
        }
    }

    // 7. Outdoor extra textures, heightfields, HDRI, decals, terrain, water, grass.
    let mut seen_extra_tex: BTreeSet<String> = BTreeSet::new();
    let mut extra_textures = Vec::new();
    if let Some(layers) = &world.outdoor.terrain_layers {
        for (i, img) in layers.albedo.iter().enumerate() {
            push_opt_image(&mut seen_extra_tex, &mut extra_textures, img, &format!("terrain_albedo_{i}"), &mut img_memo);
        }
        for (i, img) in layers.normal.iter().enumerate() {
            push_opt_image(&mut seen_extra_tex, &mut extra_textures, img, &format!("terrain_normal_{i}"), &mut img_memo);
        }
        for (i, img) in layers.arm.iter().enumerate() {
            push_opt_image(&mut seen_extra_tex, &mut extra_textures, img, &format!("terrain_arm_{i}"), &mut img_memo);
        }
    }
    if let Some(hf) = &world.outdoor.heightfield
        && let Some(canopy) = &hf.canopy
    {
        for (i, img) in canopy.albedo.iter().enumerate() {
            push_opt_image(&mut seen_extra_tex, &mut extra_textures, img, &format!("canopy_albedo_{i}"), &mut img_memo);
        }
        for (i, img) in canopy.normal_height.iter().enumerate() {
            push_opt_image(&mut seen_extra_tex, &mut extra_textures, img, &format!("canopy_normal_{i}"), &mut img_memo);
        }
    }
    if let Some(decals) = &world.surface.decals {
        for (i, layer) in decals.atlas.layers.iter().enumerate() {
            push_opt_image(&mut seen_extra_tex, &mut extra_textures, &layer.albedo, &format!("decal_albedo_{i}"), &mut img_memo);
            push_opt_image(&mut seen_extra_tex, &mut extra_textures, &layer.aux, &format!("decal_aux_{i}"), &mut img_memo);
        }
    }
    if let Some(forest) = &world.outdoor.forest {
        for m in &forest.meshes {
            for t in collect_mesh_textures_memo(m, &mut img_memo) {
                if seen_extra_tex.insert(t.content_key.clone()) {
                    extra_textures.push(t);
                }
            }
        }
    }

    // Non-Image GPU textures: R32Float heightfields, canopy masks, river wetness, Rgba16Float sky HDRI.
    let mut extra_raw_bytes = 0u64;
    if let Some(hf) = &world.outdoor.heightfield {
        extra_raw_bytes += (hf.heights.len() * 4) as u64;
        if let Some(ring) = &hf.far_ring {
            extra_raw_bytes += (ring.heights.len() * 4) as u64;
        }
        if let Some(wet) = &hf.river_wetness {
            extra_raw_bytes += wet.mask.len() as u64;
        }
        if let Some(canopy) = &hf.canopy {
            extra_raw_bytes += (canopy.near_mask.len() * 4) as u64;
            if let Some(fm) = &canopy.far_mask {
                extra_raw_bytes += (fm.len() * 4) as u64;
            }
        }
    }
    if let Some(hdri) = &world.outdoor.sky_hdri {
        extra_raw_bytes += hdri.rgba16f.len() as u64;
    }

    let terrain_triangles = estimate_terrain_triangles(world);
    let water_triangles = (world.outdoor.water_indices.len() / 3) as u64
        + world
            .outdoor
            .river_water
            .as_ref()
            .map_or(0, |r| (r.indices.len() / 3) as u64);
    // Each grass instance renders a 3-segment blade (~5 triangles).
    let grass_triangles = world.outdoor.grass.len() as u64 * 5;

    let extra = WorldExtraMetrics {
        eval_camera_name: cam_name,
        eval_camera_eye: eval_eye.to_array(),
        terrain_triangles,
        water_triangles,
        grass_triangles,
        forest_impostor_triangles: forest_impostor_tris,
        forest_impostor_shadow_triangles: forest_impostor_shadow_tris,
        estimated_draw_calls: estimate_draw_calls(world),
        extra_texture_vram_bytes: extra_raw_bytes,
        extra_texture_vram_bc7_bytes: extra_raw_bytes,
        extra_textures,
    };

    let target_id = path
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_suffix(".world.json"))
        .unwrap_or(&bundle.desc.id);

    lint_target(
        target_id,
        "world",
        &path.display().to_string(),
        tier_name,
        budget,
        &samples,
        &extra,
        bundle.diagnostics,
    )
}

/// Canonical SHA-256 fingerprint of every field in a [`agf_assets::world::WorldDesc`] that can
/// affect meshes, LODs, textures, HDRI, instances, lighting glow meshes, massing overrides,
/// evaluation camera, or asset-policy resolution. Two worlds with identical fingerprints are
/// guaranteed to produce identical asset/budget metrics (differing only in `target_id` and `path`).
fn world_asset_fingerprint(path: &Path) -> Result<[u8; 32]> {
    let desc = agf_assets::world::load_world(path)
        .with_context(|| format!("load world {}", path.display()))?;
    let base_dir = path.parent().unwrap_or(Path::new("."));
    let canon_dir = crate::cache_check::canonical_path(base_dir);
    let resolved_policy = agf_assets::asset_resolve::Policy::for_world_desc(base_dir, &desc)?;
    let payload = serde_json::json!({
        "base_dir": canon_dir,
        "policy": &resolved_policy.policy,
        "terrain": &desc.terrain,
        "layers": &desc.layers,
        "scatter": &desc.scatter,
        "roads": &desc.roads,
        "settlements": &desc.settlements,
        "sky_preset": desc.sky.as_ref().map(|s| &s.preset),
        "sky_hdri": desc.sky.as_ref().and_then(|s| s.hdri.as_ref()),
        "patches": &desc.patches,
        "cameras": &desc.cameras,
        "buildings": &desc.buildings,
        "water": &desc.water,
        "flags": &desc.flags,
        "render_massing": desc.render.as_ref().and_then(|r| r.massing.as_ref()),
        "weathering": &desc.weathering,
        "weather_families": &desc.weather_families,
        "decals": &desc.decals,
        "trees": &desc.trees,
        "forest": &desc.forest,
        "ground": &desc.ground,
        "model_libraries": &desc.model_libraries,
        "prop_lines": &desc.prop_lines,
        "compounds": &desc.compounds,
        "relief": &desc.relief,
        "clearings": &desc.clearings,
        "props": &desc.props,
        "windmills": &desc.windmills,
        "wildlife": &desc.wildlife,
        "actors": &desc.actors,
        "gpu_scatter": &desc.gpu_scatter,
    });
    let bytes = serde_json::to_vec(&payload)?;
    Ok(Sha256::digest(&bytes).into())
}

fn world_target_id(path: &Path) -> String {
    path.file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_suffix(".world.json"))
        .unwrap_or("world")
        .to_owned()
}

/// Lint a batch of `.world.json` files cleanly in parallel using the global Rayon pool,
/// deduplicating worlds that share an identical canonical asset fingerprint so atmosphere/shader
/// variants do not redundantly rebuild the same geometry and textures.
pub fn lint_worlds_batch(
    paths: &[PathBuf],
    tier_name: &str,
    budget: &BudgetTable,
) -> Result<Vec<TargetLintReport>> {
    if paths.len() <= 1 {
        return paths
            .iter()
            .map(|p| lint_world(p, tier_name, budget))
            .collect();
    }

    // Group input indices by canonical asset fingerprint (preserving deterministic input order).
    let mut fp_groups: BTreeMap<[u8; 32], Vec<usize>> = BTreeMap::new();
    for (idx, path) in paths.iter().enumerate() {
        let fp = world_asset_fingerprint(path)?;
        fp_groups.entry(fp).or_default().push(idx);
    }

    let unique_reps: Vec<([u8; 32], usize)> = fp_groups
        .iter()
        .map(|(fp, indices)| (*fp, indices[0]))
        .collect();

    // Build & lint all unique asset worlds in parallel on the shared global Rayon thread pool.
    let rep_results: Vec<([u8; 32], Result<TargetLintReport>)> = unique_reps
        .into_par_iter()
        .map(|(fp, rep_idx)| (fp, lint_world(&paths[rep_idx], tier_name, budget)))
        .collect();

    let mut rep_by_fp: BTreeMap<[u8; 32], TargetLintReport> = BTreeMap::new();
    for (fp, res) in rep_results {
        rep_by_fp.insert(fp, res?);
    }

    let mut ordered: Vec<Option<TargetLintReport>> = vec![None; paths.len()];
    for (fp, indices) in fp_groups {
        let base = rep_by_fp.remove(&fp).expect("representative report");
        for (pos, &idx) in indices.iter().enumerate() {
            let mut rep = base.clone();
            if pos > 0 {
                let tid = world_target_id(&paths[idx]);
                rep.target_id = tid.clone();
                rep.path = paths[idx].display().to_string();
                for v in &mut rep.violations {
                    if v.asset_id == format!("world:{}", base.target_id) {
                        v.asset_id = format!("world:{tid}");
                    }
                    v.target = tid.clone();
                }
            }
            ordered[idx] = Some(rep);
        }
    }

    Ok(ordered.into_iter().map(Option::unwrap).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lint_minimal_world_produces_valid_t1_report() {
        let path = agf_assets::tools_root().join("examples/worlds/minimal.world.json");
        let rep = lint_world(&path, "T1", agf_assets::budget::default_budget())
            .expect("lint minimal world");
        assert_eq!(rep.target_id, "minimal");
        assert_eq!(rep.target_kind, "world");
        assert_eq!(rep.tier, "T1");
        assert!(rep.budget_summary.visible_triangles_pass);
        assert!(rep.budget_summary.texture_vram_pass);
    }

    #[test]
    fn lint_worlds_batch_deduplicates_identical_asset_worlds_cleanly() {
        let root = agf_assets::tools_root();
        let a = root.join("examples/worlds/smoke-chimney-close.world.json");
        let b = root.join("examples/worlds/smoke-chimney-close-on.world.json");
        let batch = lint_worlds_batch(&[a.clone(), b.clone()], "T1", agf_assets::budget::default_budget())
            .expect("lint batch");
        assert_eq!(batch.len(), 2);
        assert_eq!(batch[0].target_id, "smoke-chimney-close");
        assert_eq!(batch[1].target_id, "smoke-chimney-close-on");
        assert_eq!(
            batch[0].budget_summary.visible_triangles,
            batch[1].budget_summary.visible_triangles
        );
    }
}
