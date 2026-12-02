//! CPU-only geometry export for a clay review of an assembled architecture plan.
//! Uses the same ground sampler and model loader as arch lint / world placement.
//! Exports:
//! - sampled terrain heightfield around the site;
//! - all massing props with semantic tier/category metadata for per-camera mask lint;
//! - cliff rock outcrops (real cliff kit assets from AGF_GENERATED_LIBRARY when available);
//! - approach road strip ribbon conforming to the ground;
//! - two 1.8 m scale figures (at main gate threshold and on summit keep top);
//! - rock-summit and front-wall-foot reference points for vertical-drama measurement.
use agf_assets::{
    arch_plan::{self as ap, ArchPlan},
    arch_silhouette::ward_tier,
    model_library::ModelLibrary,
    world::load_world,
};
use agf_client::world_builder::{ground_sampler, world_rig_sun};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{fs, path::Path};

fn classify_prop(prop_id: &str, plan: Option<&ArchPlan>) -> (usize, &'static str, bool) {
    let suffix = prop_id.split_once('.').map(|(_, s)| s).unwrap_or(prop_id);
    if suffix.starts_with("bldg-") {
        let bid = suffix.trim_start_matches("bldg-");
        if let Some(p) = plan
            && let Some(b) = p.buildings.iter().find(|b| b.id == bid)
        {
            if b.high_point {
                let max_t = p.wards.iter().map(|w| ward_tier(p, &w.id)).max().unwrap_or(0);
                return (max_t + 1, "keep", false);
            }
            return (ward_tier(p, &b.ward), "building", false);
        }
        if bid == "keep" {
            return (3, "keep", false);
        }
        return (1, "building", false);
    }
    if suffix.starts_with("tower-") {
        let tid = suffix.trim_start_matches("tower-");
        if let Some(p) = plan
            && let Some(t) = p.towers.iter().find(|t| t.id == tid)
        {
            let tier = t
                .wall
                .as_deref()
                .and_then(|wid| p.wards.iter().find(|wd| wd.wall == wid))
                .map_or(0, |wd| ward_tier(p, &wd.id));
            return (tier, "tower", false);
        }
        let tier = if tid.starts_with("inner") { 2 } else if tid.starts_with("mid") { 1 } else { 0 };
        return (tier, "tower", false);
    }
    if suffix.starts_with("gate-") {
        let gid = suffix.trim_start_matches("gate-");
        if let Some(p) = plan
            && let Some(g) = p.gates.iter().find(|g| g.id == gid)
        {
            let tier = p.wards.iter().find(|wd| wd.wall == g.wall).map_or(0, |wd| ward_tier(p, &wd.id));
            return (tier, "gate", false);
        }
        let tier = if gid.starts_with("inner") { 2 } else if gid.starts_with("mid") { 1 } else { 0 };
        return (tier, "gate", false);
    }
    if suffix.starts_with("palisade") {
        return (0, "palisade", false);
    }
    // Wall spans: `<wall_id>-e<edge>.<idx>`
    if let Some((wname, _)) = suffix.rsplit_once("-e") {
        if let Some(p) = plan {
            if let Some(wd) = p.wards.iter().find(|wd| wd.wall == wname) {
                let tier = ward_tier(p, &wd.id);
                return (tier, if tier == 0 { "front_wall" } else { "curtain" }, tier == 0);
            }
            return (0, "curtain", false);
        }
        if wname.contains("inner") {
            return (2, "curtain", false);
        } else if wname.contains("middle") {
            return (1, "curtain", false);
        }
        return (0, "front_wall", true);
    }
    (0, "curtain", false)
}

fn build_road_strip(points: &[[f64; 2]], width_m: f64, ground: &dyn Fn(f32, f32) -> f32) -> Option<Value> {
    if points.len() < 2 {
        return None;
    }
    let mut dense: Vec<[f64; 2]> = Vec::new();
    for seg in points.windows(2) {
        let len = ap::dist(seg[0], seg[1]);
        let steps = (len / 1.0).ceil().max(1.0) as usize;
        for k in 0..steps {
            let t = k as f64 / steps as f64;
            dense.push([seg[0][0] + (seg[1][0] - seg[0][0]) * t, seg[0][1] + (seg[1][1] - seg[0][1]) * t]);
        }
    }
    if let Some(&last) = points.last() {
        dense.push(last);
    }
    let hw = width_m * 0.5;
    let mut vertices: Vec<[f32; 3]> = Vec::new();
    let mut triangles: Vec<[u32; 3]> = Vec::new();
    for i in 0..dense.len() {
        let prev = dense[i.saturating_sub(1)];
        let next = dense[(i + 1).min(dense.len() - 1)];
        let dx = next[0] - prev[0];
        let dz = next[1] - prev[1];
        let l = dx.hypot(dz).max(1e-6);
        let nx = -dz / l;
        let nz = dx / l;
        let p = dense[i];
        let lx = (p[0] + nx * hw) as f32;
        let lz = (p[1] + nz * hw) as f32;
        let rx = (p[0] - nx * hw) as f32;
        let rz = (p[1] - nz * hw) as f32;
        let yc = ground(p[0] as f32, p[1] as f32);
        let yl = ground(lx, lz).max(yc - 0.5) + 0.14;
        let yr = ground(rx, rz).max(yc - 0.5) + 0.14;
        vertices.push([lx, yl, lz]);
        vertices.push([rx, yr, rz]);
        // Skirt verts sunk 0.4 m into slope so edges never float on steep turns.
        vertices.push([lx, yl - 0.55, lz]);
        vertices.push([rx, yr - 0.55, rz]);
        if i > 0 {
            let a = ((i - 1) * 4) as u32;
            let b = (i * 4) as u32;
            // Top road surface
            triangles.push([a, a + 1, b + 1]);
            triangles.push([a, b + 1, b]);
            // Left skirt
            triangles.push([a + 2, a, b]);
            triangles.push([a + 2, b, b + 2]);
            // Right skirt
            triangles.push([a + 1, a + 3, b + 3]);
            triangles.push([a + 1, b + 3, b + 1]);
        }
    }
    Some(json!({"id": "approach_road_strip", "vertices": vertices, "triangles": triangles}))
}

fn seg_dist(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
    let l2 = dx * dx + dz * dz;
    let t = if l2 < 1e-12 { 0.0 } else { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dz) / l2).clamp(0.0, 1.0) };
    ap::dist(p, [a[0] + dx * t, a[1] + dz * t])
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    ensure!(
        args.len() == 5 || args.len() == 6,
        "usage: arch_clay_export WORLD LIBRARY CAMERAS_CSV OUT [PLAN_JSON]"
    );
    let path = Path::new(&args[1]);
    let world = load_world(path)?;
    let ground = ground_sampler(&world, path.parent().context("world parent")?, None)?;
    let lib = ModelLibrary::open(&args[2])?;
    let plan: Option<ArchPlan> = if args.len() == 6 {
        let bytes = std::fs::read(&args[5]).with_context(|| format!("read {}", args[5]))?;
        let mut p = ap::from_bytes(&bytes).with_context(|| format!("arch plan {}", args[5]))?;
        if p.resolved.is_none() {
            ap::resolve(&mut p, &|x, z| ground.height(x as f32, z as f32) as f64, &args[1]);
        }
        Some(p)
    } else {
        None
    };

    // High resolution across the crag and surrounding valley, thinning the far ground.
    let half = world.terrain.size_m as f32 / 2.;
    let mut axis = Vec::new();
    let mut x = -half;
    while x < half {
        axis.push(x);
        x += if (-256. ..256.).contains(&x) { 1. } else { 8. };
    }
    axis.push(half);
    let heights: Vec<_> = axis.iter().flat_map(|&z| axis.iter().map(|&x| ground.height(x, z)).collect::<Vec<_>>()).collect();

    let mut objects = Vec::new();
    for p in &world.props {
        let Some(model_id) = p.model.as_deref() else {
            continue;
        };
        if lib.entry(model_id).is_err() {
            continue;
        }
        let mesh = lib.load(model_id, None)?;
        let x = p.at_m[0] as f32;
        let z = p.at_m[1] as f32;
        let y = p.y_m.map(|y| y as f32).unwrap_or_else(|| ground.height(x, z) - p.sink_m as f32);
        let m = glam::Mat4::from_translation(glam::Vec3::new(x, y, z))
            * glam::Mat4::from_rotation_y(p.yaw_deg.to_radians() as f32)
            * glam::Mat4::from_scale(glam::Vec3::splat(p.scale as f32));
        let lo = glam::Vec3::from_array(mesh.bounds[0]);
        let extent = glam::Vec3::from_array(mesh.bounds[1]) - lo;
        let mut vertices = Vec::new();
        let mut triangles = Vec::new();
        for part in &mesh.parts {
            let offset = vertices.len() as u32;
            vertices.extend(part.vertices.iter().map(|v| m.transform_point3(lo + extent * glam::Vec3::from_array(v.position)).to_array()));
            triangles.extend(part.indices.chunks_exact(3).map(|t| [offset + t[0], offset + t[1], offset + t[2]]));
        }
        let (tier, category, is_front_wall) = classify_prop(&p.id, plan.as_ref());
        objects.push(json!({
            "id": p.id,
            "tier": tier,
            "category": category,
            "is_front_wall": is_front_wall,
            "vertices": vertices,
            "triangles": triangles,
        }));
    }
    ensure!(!objects.is_empty(), "no massing geometry");

    // Broken cliff rock outcrops from the world's cliff_dressing library (when AGF_GENERATED_LIBRARY is present)
    // placed deterministically on steep exposed crag faces outside the ward interiors & roads.
    let mut rocks = Vec::new();
    let gen_lib = std::env::var("AGF_GENERATED_LIBRARY")
        .ok()
        .and_then(|dir| ModelLibrary::open(&dir).ok());
    if let (Some(glib), Some(p)) = (&gen_lib, &plan) {
        let cliff_models: Vec<String> = world
            .compounds
            .iter()
            .filter_map(|c| c.cliff_dressing.as_ref())
            .flat_map(|cd| cd.models.iter().cloned())
            .filter(|id| glib.entry(id).is_ok())
            .collect();
        if !cliff_models.is_empty() {
            let loaded: Vec<_> = cliff_models.iter().filter_map(|id| glib.load(id, None).ok().map(|m| (id.clone(), m))).collect();
            let ward_polys: Vec<&Vec<[f64; 2]>> = p
                .wards
                .iter()
                .filter_map(|wd| ap::wall(p, &wd.wall).map(|w| &w.points_m))
                .collect();
            let mut bbox = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
            for poly in &ward_polys {
                for q in *poly {
                    bbox = [bbox[0].min(q[0]), bbox[1].min(q[1]), bbox[2].max(q[0]), bbox[3].max(q[1])];
                }
            }
            let mut hash_idx = 0u64;
            let step = 8.5f64;
            let mut gx = bbox[0] - 14.0;
            while gx <= bbox[2] + 14.0 {
                let mut gz = bbox[1] - 14.0;
                while gz <= bbox[3] + 14.0 {
                    hash_idx = hash_idx.wrapping_mul(6364136223846793005).wrapping_add(1442695041);
                    let jx = gx + (((hash_idx >> 16) & 255) as f64 / 255.0 - 0.5) * 3.5;
                    let jz = gz + (((hash_idx >> 24) & 255) as f64 / 255.0 - 0.5) * 3.5;
                    let eps = 1.5f32;
                    let dhx = (ground.height(jx as f32 + eps, jz as f32) - ground.height(jx as f32 - eps, jz as f32)) / (2.0 * eps);
                    let dhz = (ground.height(jx as f32, jz as f32 + eps) - ground.height(jx as f32, jz as f32 - eps)) / (2.0 * eps);
                    let slope_deg = dhx.hypot(dhz).atan().to_degrees();
                    let h = ground.height(jx as f32, jz as f32);
                    let in_ward = ward_polys.iter().any(|poly| agf_assets::arch_lint::point_in(poly, [jx, jz]));
                    let on_road = p.roads.iter().any(|r| r.points_m.windows(2).any(|s| seg_dist([jx, jz], s[0], s[1]) < r.width_m * 0.5 + 3.2));
                    if slope_deg >= 26.0 && h >= 4.0 && !in_ward && !on_road && rocks.len() < 110 {
                        let (mid, mesh) = &loaded[(hash_idx as usize) % loaded.len()];
                        let lo = glam::Vec3::from_array(mesh.bounds[0]);
                        let extent = glam::Vec3::from_array(mesh.bounds[1]) - lo;
                        let target_h = 6.5 + (((hash_idx >> 32) & 255) as f32 / 255.0) * 5.0;
                        let scale = (target_h / extent.y.max(1.0)).clamp(0.45, 2.2);
                        // Face rock outward down the fall line (-grad).
                        let fall_yaw = (-dhx).atan2(-dhz) + ((((hash_idx >> 40) & 255) as f32 / 255.0 - 0.5) * 0.5);
                        let y = h - target_h * 0.42;
                        let m = glam::Mat4::from_translation(glam::Vec3::new(jx as f32, y, jz as f32))
                            * glam::Mat4::from_rotation_y(fall_yaw)
                            * glam::Mat4::from_scale(glam::Vec3::splat(scale));
                        let mut vertices = Vec::new();
                        let mut triangles = Vec::new();
                        for part in &mesh.parts {
                            let offset = vertices.len() as u32;
                            vertices.extend(part.vertices.iter().map(|v| m.transform_point3(lo + extent * glam::Vec3::from_array(v.position)).to_array()));
                            triangles.extend(part.indices.chunks_exact(3).map(|t| [offset + t[0], offset + t[1], offset + t[2]]));
                        }
                        rocks.push(json!({"id": format!("cliff_{}_{}", rocks.len(), mid), "vertices": vertices, "triangles": triangles}));
                    }
                    gz += step;
                }
                gx += step;
            }
        }
    }

    // Road strip ribbon (world concept-approach + plan approach road).
    let mut road_strips = Vec::new();
    let mut combined_road: Vec<[f64; 2]> = Vec::new();
    if let Some(r) = world.relief.iter().find(|r| r.id == "concept-approach")
        && let Some(ramp) = &r.ramp
    {
        for q in &ramp.path_m {
            combined_road.push([q[0], q[1]]);
        }
    }
    if let Some(p) = &plan {
        for road in &p.roads {
            let mut pts = combined_road.clone();
            for &q in &road.points_m {
                if pts.last().is_none_or(|&l| ap::dist(l, q) > 0.5) {
                    pts.push(q);
                }
            }
            if let Some(strip) = build_road_strip(&pts, road.width_m, &|x, z| ground.height(x, z)) {
                road_strips.push(strip);
            }
        }
    }

    // Two 1.8 m scale figures (main gate entrance + keep top) & rock vertical-drama anchors.
    let mut scale_figures = Vec::new();
    let mut site_metrics = json!({});
    if let Some(p) = &plan {
        if let Some(mg) = p.gates.iter().find(|g| g.kind == ap::GateKind::Gatehouse).or_else(|| p.gates.first())
            && let Some(w) = ap::wall(p, &mg.wall)
        {
            let pos = ap::along(w, mg.at_edge);
            let e = (mg.at_edge.floor() as usize).min(ap::edge_count(w) - 1);
            let n_in = ap::inward(w, e);
            let fx = pos[0] - n_in[0] * 3.0;
            let fz = pos[1] - n_in[1] * 3.0;
            let fy = ground.height(fx as f32, fz as f32) as f64;
            scale_figures.push(json!({
                "id": "figure_main_gate",
                "height_m": 1.8,
                "at_m": [fx, fy, fz],
                "facing_xz": [n_in[0], n_in[1]],
            }));
        }
        if let Some(keep) = p.buildings.iter().find(|b| b.high_point) {
            let ky = keep.ground_m.unwrap_or_else(|| ground.height(keep.at_m[0] as f32, keep.at_m[1] as f32) as f64);
            let top_y = ky + keep.height_m;
            let a = keep.yaw_deg.to_radians();
            // Place at the front-facing corner of the donjon parapet deck so it reads clearly in silhouette.
            let fx = keep.at_m[0] + a.cos() * (keep.footprint_m[0] * 0.35);
            let fz = keep.at_m[1] + a.sin() * (keep.footprint_m[0] * 0.35);
            scale_figures.push(json!({
                "id": "figure_keep_top",
                "height_m": 1.8,
                "at_m": [fx, top_y, fz],
                "facing_xz": [-0.3902, 0.9207],
            }));
        }
        // Front wall foot & crag rock summit (before buildings) for rendered rock-drama check.
        let mut front_foot: Option<[f64; 3]> = None;
        if let Some(outer_wd) = p.wards.iter().find(|wd| wd.inside.is_none())
            && let Some(w) = ap::wall(p, &outer_wd.wall)
        {
            let mut best_y = f64::MAX;
            for e in 0..ap::edge_count(w) {
                if w.open_edges.contains(&e) {
                    continue;
                }
                let (a, b) = ap::edge(w, e);
                let mx = 0.5 * (a[0] + b[0]);
                let mz = 0.5 * (a[1] + b[1]);
                let h = ground.height(mx as f32, mz as f32) as f64;
                if h < best_y {
                    best_y = h;
                    front_foot = Some([mx, h, mz]);
                }
            }
        }
        let mut rock_summit: Option<[f64; 3]> = None;
        if let Some(keep) = p.buildings.iter().find(|b| b.high_point) {
            let h = ground.height(keep.at_m[0] as f32, keep.at_m[1] as f32) as f64;
            rock_summit = Some([keep.at_m[0], h, keep.at_m[1]]);
        }
        // Also check inner ward max ground for rock summit.
        if let Some(inner_wd) = p.wards.iter().max_by_key(|wd| ward_tier(p, &wd.id))
            && let Some(w) = ap::wall(p, &inner_wd.wall)
        {
            for q in &w.points_m {
                let h = ground.height(q[0] as f32, q[1] as f32) as f64;
                if rock_summit.is_none_or(|s| h > s[1]) {
                    rock_summit = Some([q[0], h, q[1]]);
                }
            }
        }
        let mut valley_hs = Vec::new();
        for gz in [15.0f32, 25.0, 35.0, 45.0, 55.0] {
            for gx in [5.0f32, 15.0, 25.0, 35.0, 45.0] {
                valley_hs.push((ground.height(gx, gz) as f64).max(0.0));
            }
        }
        valley_hs.sort_by(f64::total_cmp);
        let valley_y = valley_hs[valley_hs.len() / 4];
        site_metrics = json!({
            "front_wall_foot_m": front_foot,
            "rock_summit_m": rock_summit,
            "valley_floor_y_m": (valley_y * 100.0).round() / 100.0,
        });
    }

    let mut cameras = Vec::new();
    for name in args[3].split(',') {
        let c = world.cameras.iter().find(|c| c.name == name).context("missing camera")?;
        let x = c.eye[0].context("eye x")?;
        let z = c.eye[2].context("eye z")?;
        let y = c.eye[1].unwrap_or_else(|| ground.height(x as f32, z as f32) as f64 + c.eye_height_m.unwrap_or(1.7));
        cameras.push(json!({"name": name, "eye": [x, y, z], "target": c.target, "fov_y_rad": c.fov_y_rad()}));
    }
    let sky = world.sky.as_ref().context("missing sky")?;
    let sun = world_rig_sun(&world, sky.light_rig.as_ref().context("missing light rig")?)?;
    fs::write(
        &args[4],
        serde_json::to_vec(&json!({
            "axis": axis,
            "heights": heights,
            "objects": objects,
            "rocks": rocks,
            "road_strips": road_strips,
            "scale_figures": scale_figures,
            "site_metrics": site_metrics,
            "cameras": cameras,
            "sun_toward": sun.toward(),
        }))?,
    )?;
    Ok(())
}
