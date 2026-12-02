//! Build the demo's collision world from the loaded scene (ADR-028, ADR-032): terrain as a Rapier
//! heightfield, deep water as body-only barriers, placed models as triangle meshes (buildings at
//! their full-detail LOD), tree trunks as cylinders. Per-object data can switch a model to its
//! bounding box, drop it, cut holes in its mesh or add boxes. Canopies and leaf cards are not
//! body colliders; their boxes are kept for the camera rule.
use super::config::CollisionDesc;
use crate::outdoor_world::RivervaleWorld;
use agf_core::play::collision::{CollisionWorld, Ground, Hole, world_aabb};
use glam::Vec3;
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn matches(pattern: &str, id: &str) -> bool {
    match pattern.strip_suffix('*') {
        Some(p) => id.starts_with(p),
        None => pattern == id,
    }
}

/// Object id family for reports: the id up to its first `#` or `:`.
fn family(id: &str) -> &str {
    id.split(['#', ':']).next().unwrap_or(id)
}

pub struct Built {
    pub collision: CollisionWorld,
    /// Foliage canopies (world AABBs above the trunk): soft for the body, solid for the camera.
    pub canopies: Vec<(Vec3, Vec3)>,
    pub report: Value,
}

pub fn build(world: &RivervaleWorld, ground: &dyn Ground, desc: &CollisionDesc, wade_depth_m: f32, skip_actor_shapes: &[usize]) -> Built {
    let t0 = std::time::Instant::now();
    let mut cw = CollisionWorld::new();
    cw.add_terrain(ground, desc.region, desc.cell_m);
    let water = cw.add_water(ground, desc.region, desc.cell_m.max(0.5), wade_depth_m);
    let terrain_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let [x0, z0, x1, z1] = desc.region;
    let lod0: BTreeMap<usize, _> = world.building_lods.iter().map(|b| (b.shape, b.lods.first().cloned())).collect();
    let mut families: BTreeMap<String, [usize; 3]> = BTreeMap::new();
    let mut tris = 0usize;
    let mut canopies = Vec::new();
    let r = desc.trunk_radius_m;
    for (i, s) in world.scene.shapes.iter().enumerate() {
        if skip_actor_shapes.contains(&i) {
            continue;
        }
        let id = s.object.as_deref().unwrap_or("");
        // Colliders remember their scene shape: tactical picking skips faded occluders.
        cw.set_owner(Some(i));
        let fam = family(id).to_owned();
        let entry = families.entry(fam.clone()).or_default();
        entry[0] += 1;
        if desc.exclude.iter().any(|p| matches(p, id)) {
            continue;
        }
        let (lo, hi) = world_aabb(s.placement.model, s.min, s.max);
        if hi.x < x0 || lo.x > x1 || hi.z < z0 || lo.z > z1 {
            continue;
        }
        // Foliage-bearing models (trees, bushes): the body only meets a trunk cylinder; low
        // bushes are soft; the canopy is solid for the camera only. Branch triangles would
        // otherwise fence the character in.
        if let Some(m) = &s.placement.mesh
            && m.parts.iter().any(|p| p.material.foliage)
        {
            if hi.y - lo.y > 2.5 {
                canopies.push((Vec3::new(lo.x, lo.y + (hi.y - lo.y) * 0.3, lo.z), hi));
                let c = (lo + hi) * 0.5;
                cw.add_trunk(Vec3::new(c.x, lo.y, c.z), r, (hi.y - lo.y).min(4.0), &fam);
                entry[1] += 1;
            }
            continue;
        }
        let ov = desc.overrides.iter().find(|o| o.matches(id));
        let mode = ov.and_then(|o| o.mode.as_deref()).unwrap_or("mesh");
        if mode == "none" {
            continue;
        }
        if desc.trunks.iter().any(|p| matches(p, id)) {
            let c = (lo + hi) * 0.5;
            cw.add_trunk(Vec3::new(c.x, lo.y, c.z), r, (hi.y - lo.y).min(4.0), &fam);
            entry[1] += 1;
            continue;
        }
        if (hi.x - lo.x).max(hi.z - lo.z) < desc.min_footprint_m {
            continue;
        }
        let holes: Vec<Hole> = ov.map(|o| o.holes.clone()).unwrap_or_default();
        let mesh = lod0.get(&i).cloned().flatten().or_else(|| s.placement.mesh.clone());
        match (mode, mesh) {
            ("box", _) | (_, None) => cw.add_box(lo, hi, &fam),
            (_, Some(m)) => tris += cw.add_mesh(&m, s.placement.model, s.min, s.max, &holes, &fam),
        }
        entry[1] += 1;
        entry[2] += 1;
    }
    cw.set_owner(None);
    for o in &desc.overrides {
        for b in &o.boxes {
            cw.add_box(Vec3::from(b[0]), Vec3::from(b[1]), &o.object);
        }
    }
    let report = json!({
        "engine": "rapier3d 0.36.1",
        "heightfield_spacing_m": desc.cell_m,
        "colliders": cw.collider_count(),
        "collider_kinds": cw.kind_counts(),
        "water_barriers": water,
        "plain_meshes_without_internal_edge_fix": cw.plain_meshes,
        "canopies": canopies.len(),
        "triangles": tris,
        "terrain_ms": terrain_ms,
        "build_ms": t0.elapsed().as_secs_f64() * 1000.0,
        "objects": families.iter().filter(|(_, v)| v[1] > 0).map(|(k, v)| (k.clone(), json!({"shapes": v[0], "proxied": v[1], "mesh": v[2]}))).collect::<serde_json::Map<_, _>>(),
        "ignored": families.iter().filter(|(_, v)| v[1] == 0).map(|(k, v)| (k.clone(), json!(v[0]))).collect::<serde_json::Map<_, _>>(),
    });
    Built { collision: cw, canopies, report }
}
