//! Pure-Rust untextured clay massing generator (`agf arch massing`).
//!
//! Converts any resolved `rge-arch-plan/0.1` plan into a hash-locked `rge-model-library/0.1`
//! directory of untextured matte-clay GLB models (walls with battered plinths & merlons,
//! flanking towers with conical/pyramidal/crenellated roofs, gatehouses, palisades, buildings,
//! and summit keep with bartizans/turrets) plus world `props[]` JSON. Used to review layered
//! silhouettes and site-conforming massing in the engine before detailed kit authoring.
use crate::arch_kit;
use crate::arch_plan::{self as ap, ArchPlan, Construction, GateKind, RoofKind, TowerShape};
use crate::mesh_gen::{BuiltMesh, MeshMaterialSpec, MeshPart, MeshRecipe, ShapeOp, build_glb};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;

fn r3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

fn yaw_for(dir: [f64; 2]) -> f64 {
    (-dir[1]).atan2(dir[0])
}

fn rotate(yaw: f64, v: [f64; 3]) -> [f64; 3] {
    let (s, c) = yaw.sin_cos();
    [v[0] * c + v[2] * s, v[1], -v[0] * s + v[2] * c]
}

fn clay_materials() -> BTreeMap<String, MeshMaterialSpec> {
    BTreeMap::from([
        (
            "wall".into(),
            MeshMaterialSpec { base_color: [0.68, 0.66, 0.62, 1.0], metallic: 0.0, roughness: 0.88, emissive: [0.0; 3], mat_recipe: None },
        ),
        (
            "tower".into(),
            MeshMaterialSpec { base_color: [0.62, 0.60, 0.56, 1.0], metallic: 0.0, roughness: 0.88, emissive: [0.0; 3], mat_recipe: None },
        ),
        (
            "keep".into(),
            MeshMaterialSpec { base_color: [0.73, 0.71, 0.67, 1.0], metallic: 0.0, roughness: 0.86, emissive: [0.0; 3], mat_recipe: None },
        ),
        (
            "roof".into(),
            MeshMaterialSpec { base_color: [0.35, 0.37, 0.41, 1.0], metallic: 0.0, roughness: 0.82, emissive: [0.0; 3], mat_recipe: None },
        ),
        (
            "timber".into(),
            MeshMaterialSpec { base_color: [0.46, 0.41, 0.35, 1.0], metallic: 0.0, roughness: 0.90, emissive: [0.0; 3], mat_recipe: None },
        ),
        (
            "landing_pad".into(),
            MeshMaterialSpec { base_color: [0.80, 0.77, 0.71, 1.0], metallic: 0.0, roughness: 0.85, emissive: [0.0; 3], mat_recipe: None },
        ),
        (
            "landing_kerb".into(),
            MeshMaterialSpec { base_color: [0.54, 0.52, 0.48, 1.0], metallic: 0.0, roughness: 0.88, emissive: [0.0; 3], mat_recipe: None },
        ),
    ])
}

fn part_box(id: impl Into<String>, mat: &str, pos: [f32; 3], size: [f32; 3]) -> MeshPart {
    MeshPart { id: id.into(), material: mat.into(), pos, rot_deg: [0.0; 3], scale: [1.0; 3], repeat: None, shape: ShapeOp::Box { size, bevel: 0.0 } }
}

fn part_cyl(id: impl Into<String>, mat: &str, pos: [f32; 3], r_bot: f32, r_top: f32, height: f32, segs: u32, rot_y: f32) -> MeshPart {
    MeshPart {
        id: id.into(),
        material: mat.into(),
        pos,
        rot_deg: [0.0, rot_y, 0.0],
        scale: [1.0; 3],
        repeat: None,
        shape: ShapeOp::Cylinder { radius_top: r_top, radius_bottom: r_bot, height, segments: segs },
    }
}

fn add_gable_roof(parts: &mut Vec<MeshPart>, prefix: &str, mat: &str, length: f32, width: f32, y_eave: f32, roof_h: f32, ov: f32) {
    let hw = width * 0.5 + ov;
    let depth = length + 2.0 * ov;
    // Extrude XY triangle along local Z, then rotate +90 deg about Y so the ridge runs along local +X.
    parts.push(MeshPart {
        id: format!("{prefix}_roof"),
        material: mat.into(),
        pos: [0.0, y_eave, 0.0],
        rot_deg: [0.0, 90.0, 0.0],
        scale: [1.0; 3],
        repeat: None,
        shape: ShapeOp::Extrude { polygon: vec![[-hw, 0.0], [hw, 0.0], [0.0, roof_h]], depth },
    });
}

fn add_hip_roof(parts: &mut Vec<MeshPart>, prefix: &str, mat: &str, length: f32, width: f32, y_eave: f32, roof_h: f32, ov: f32) {
    let l = length + 2.0 * ov;
    let w = width + 2.0 * ov;
    if l <= w + 0.4 {
        let r = (l.hypot(w) * 0.5).max(0.5);
        parts.push(part_cyl(format!("{prefix}_hip"), mat, [0.0, y_eave, 0.0], r, 0.04, roof_h, 4, 45.0));
        return;
    }
    let core = (l - w * 0.85).max(0.4);
    add_gable_roof(parts, &format!("{prefix}_core"), mat, core, w, y_eave, roof_h, 0.0);
    let end_r = w * 0.5 * std::f32::consts::SQRT_2;
    for (k, s) in [(-1.0f32, "a"), (1.0f32, "b")] {
        parts.push(part_cyl(format!("{prefix}_end_{s}"), mat, [k * core * 0.5, y_eave, 0.0], end_r, 0.04, roof_h, 4, 45.0));
    }
}

struct GeneratedModel {
    id: String,
    built: BuiltMesh,
    origin_m: [f64; 3],
    yaw_deg: f64,
    prop_id: String,
}

fn emit_model(out: &mut Vec<GeneratedModel>, id: String, prop_id: String, parts: Vec<MeshPart>, origin_m: [f64; 3], yaw_deg: f64) -> Result<()> {
    if parts.is_empty() {
        return Ok(());
    }
    let recipe = MeshRecipe { name: id.clone(), materials: clay_materials(), parts, sockets: Vec::new() };
    let built = build_glb(&recipe).with_context(|| format!("build massing GLB `{id}`"))?;
    out.push(GeneratedModel { id, built, origin_m, yaw_deg, prop_id });
    Ok(())
}

/// Build an untextured matte-clay model library and world `props.json` for a resolved plan.
pub fn build_massing_library(p: &ArchPlan, out_dir: &Path) -> Result<Value> {
    let lib_dir = out_dir.join("library");
    std::fs::create_dir_all(&lib_dir).with_context(|| format!("create {}", lib_dir.display()))?;

    let mut models = Vec::new();
    let wall_layouts = arch_kit::wall_layout(p)?;

    // 1. Curtain wall edges & palisades (using exact arch_kit wall spans so gates & towers join cleanly).
    for (idx, l) in wall_layouts.iter().enumerate() {
        let w = ap::wall(p, &l.wall).context("wall")?;
        let pr = p.profiles.get(&w.profile).context("profile")?;
        let (a, b) = ap::edge(w, l.edge);
        let edge_len = ap::dist(a, b);
        let d = [(b[0] - a[0]) / edge_len, (b[1] - a[1]) / edge_len];
        let n_in = ap::inward(w, l.edge);
        let mut yaw = yaw_for(d);
        let z_world = rotate(yaw, [0.0, 0.0, 1.0]);
        let flip = z_world[0] * n_in[0] + z_world[2] * n_in[1] < 0.0;
        let span_len: f64 = l.modules.iter().map(|m| *m as f64).sum();
        if span_len < 0.5 {
            continue;
        }
        let (origin_s, dir) = if flip { (l.start + span_len, [-d[0], -d[1]]) } else { (l.start, d) };
        yaw = yaw_for(dir);
        let foot = l.footing_h as f64;
        let origin = [a[0] + d[0] * origin_s, l.base_y - foot, a[1] + d[1] * origin_s];
        let lx = span_len as f32;
        let th = pr.thickness_m as f32;
        let h_body = (l.height + foot) as f32;
        let mut parts = Vec::new();

        if l.palisade {
            // Timber palisade line: spaced vertical pointed posts + horizontal inner rails (not a flat concrete slab).
            let h = l.height as f32;
            let pd = pr.palisade.as_ref().map_or(0.30, |pa| pa.post_diameter_m) as f32;
            let sp = pr.palisade.as_ref().map_or(0.34, |pa| pa.spacing_m).max(0.28) as f32;
            let post_r = (pd * 0.5).max(0.12);
            let mut x = post_r;
            let mut k = 0u32;
            while x < lx && k < 48 {
                parts.push(part_cyl(format!("post_{k}"), "timber", [x, 0.0, post_r], post_r, post_r * 0.85, (h - 0.45).max(0.5), 6, 0.0));
                parts.push(part_cyl(format!("tip_{k}"), "timber", [x, (h - 0.45).max(0.5), post_r], post_r * 0.85, 0.03, 0.45, 6, 0.0));
                x += sp;
                k += 1;
            }
            for (ri, ry) in [0.9f32, (h - 0.9).max(1.6)].into_iter().enumerate() {
                parts.push(part_box(format!("rail_{ri}"), "timber", [lx * 0.5, ry, pd + 0.06], [lx, 0.15, 0.12]));
            }
        } else {
            // Main masonry wall body (from footing bottom up to wall-walk).
            parts.push(part_box("body", "wall", [lx * 0.5, h_body * 0.5, th * 0.5], [lx, h_body, th]));
            // Battered lower plinth on outer face (-Z side).
            if let Some([bh, bout]) = pr.batter_m {
                let bh = bh as f32;
                let bout = bout as f32;
                parts.push(part_box("batter", "wall", [lx * 0.5, (foot as f32) + bh * 0.5, -bout * 0.5], [lx, bh, bout]));
            }
            // Corbel lip & crenellated parapet along the outer edge.
            if let Some(pa) = &pr.parapet {
                let pth = pa.thickness_m as f32;
                let corb_out = pr.corbels_m.map_or(0.0, |c| c[2]) as f32;
                let corb_h = pr.corbels_m.map_or(0.0, |c| c[1]) as f32;
                if corb_out > 0.02 && corb_h > 0.02 {
                    parts.push(part_box("corbel", "wall", [lx * 0.5, h_body - corb_h * 0.5, -corb_out * 0.5], [lx, corb_h, corb_out + pth]));
                }
                let sill_h = (pa.height_m - pa.crenel_height_m).max(0.6) as f32;
                let z_par = -corb_out + pth * 0.5;
                parts.push(part_box("parapet_sill", "wall", [lx * 0.5, h_body + sill_h * 0.5, z_par], [lx, sill_h, pth]));
                let mw = pa.merlon_width_m as f32;
                let cw = pa.crenel_width_m as f32;
                let ch = pa.crenel_height_m as f32;
                let step = (mw + cw).max(0.5);
                let mut x = 0.0f32;
                let mut k = 0u32;
                while x + 0.4 < lx && k < 64 {
                    let w_m = mw.min(lx - x);
                    parts.push(part_box(format!("merlon_{k}"), "wall", [x + w_m * 0.5, h_body + sill_h + ch * 0.5, z_par], [w_m, ch, pth]));
                    x += step;
                    k += 1;
                }
            }
            if l.hoarding
                && let Some(hd) = &pr.hoarding
            {
                let proj = hd.projection_m as f32;
                let hh = hd.height_m as f32;
                parts.push(part_box("hoarding", "timber", [lx * 0.5, h_body + hh * 0.5, -proj * 0.5], [lx, hh, proj]));
            }
        }
        let mid = format!("mass_{}_{}_e{}_{idx}", p.id, w.id, l.edge);
        let pid = format!("{}.{}-e{}.{idx}", p.id, w.id, l.edge);
        emit_model(&mut models, mid, pid, parts, origin, yaw.to_degrees())?;
    }

    // 2. Towers.
    for (t, l) in p.towers.iter().zip(arch_kit::tower_layout(p)?) {
        let pr = p.profiles.get(&t.profile).context("tower profile")?;
        let yaw = (-l.out[0]).atan2(-l.out[1]);
        let foot = l.footing_h as f64;
        let total_masonry = l.base_h as f64 + l.segments.iter().sum::<f64>() + l.top_h as f64 + foot;
        let origin = [l.center[0], l.base_y - foot, l.center[1]];
        let r = t.radius_m as f32;
        let h = total_masonry as f32;
        let mut parts = Vec::new();
        match t.shape {
            TowerShape::Square => {
                let s = r * 2.0;
                parts.push(part_box("shaft", "tower", [0.0, h * 0.5, 0.0], [s, h, s]));
                if let Some([bh, bout]) = pr.batter_m {
                    parts.push(part_box("batter", "tower", [0.0, foot as f32 + bh as f32 * 0.5, 0.0], [s + 2.0 * bout as f32, bh as f32, s + 2.0 * bout as f32]));
                }
                let corb = pr.corbels_m.map_or(0.25, |c| c[2]) as f32;
                parts.push(part_box("crown", "tower", [0.0, h - 0.6, 0.0], [s + 2.0 * corb, 1.2, s + 2.0 * corb]));
                match t.roof.kind {
                    RoofKind::Crenellated => {
                        let s_c = s + 2.0 * corb;
                        for (k, (px, pz)) in [(-0.35, -0.5), (0.35, -0.5), (-0.35, 0.5), (0.35, 0.5), (-0.5, -0.25), (-0.5, 0.25), (0.5, -0.25), (0.5, 0.25)].into_iter().enumerate() {
                            parts.push(part_box(format!("merlon_{k}"), "tower", [px * s_c, h + 0.65, pz * s_c], [1.2, 1.3, 0.6]));
                        }
                    }
                    RoofKind::Gable if t.roof.height_m > 0.05 => {
                        let ov = t.roof.overhang_m as f32 + corb;
                        add_gable_roof(&mut parts, "tower", "roof", s, s, h, t.roof.height_m as f32, ov);
                    }
                    RoofKind::Hip if t.roof.height_m > 0.05 => {
                        let ov = t.roof.overhang_m as f32 + corb;
                        // Slightly elongated hip ridge along local X so hipped square towers read distinctly from pyramids.
                        add_hip_roof(&mut parts, "tower", "roof", s + 0.9, s, h, t.roof.height_m as f32, ov);
                    }
                    RoofKind::Hoarding => {
                        let proj = pr.hoarding.as_ref().map_or(0.95, |hd| hd.projection_m) as f32;
                        let hh = pr.hoarding.as_ref().map_or(2.0, |hd| hd.height_m) as f32;
                        let sh = s + 2.0 * proj;
                        parts.push(part_box("hoarding", "timber", [0.0, h - hh * 0.5, 0.0], [sh, hh, sh]));
                        if t.roof.height_m > 0.05 {
                            add_hip_roof(&mut parts, "tower", "roof", sh, sh, h, t.roof.height_m as f32, t.roof.overhang_m as f32);
                        }
                    }
                    _ if t.roof.height_m > 0.05 => {
                        let ov = t.roof.overhang_m as f32 + corb;
                        let rh = t.roof.height_m as f32;
                        let rr = (r + ov) * std::f32::consts::SQRT_2;
                        parts.push(part_cyl("roof", "roof", [0.0, h, 0.0], rr, 0.05, rh, 4, 45.0));
                    }
                    _ => {}
                }
            }
            TowerShape::D => {
                // True D-shaped flanking tower: semicircular front projecting outward (-Z) + flat back (+Z).
                let corb = pr.corbels_m.map_or(0.25, |c| c[2]) as f32;
                parts.push(part_cyl("shaft_round", "tower", [0.0, 0.0, -r * 0.12], r, r, h, 20, 0.0));
                parts.push(part_box("shaft_back", "tower", [0.0, h * 0.5, r * 0.35], [r * 2.0, h, r * 0.85]));
                if let Some([bh, bout]) = pr.batter_m {
                    parts.push(part_cyl("batter_r", "tower", [0.0, foot as f32, -r * 0.12], r + bout as f32, r, bh as f32, 20, 0.0));
                    parts.push(part_box("batter_b", "tower", [0.0, foot as f32 + bh as f32 * 0.5, r * 0.35], [2.0 * (r + bout as f32), bh as f32, r * 0.85 + bout as f32]));
                }
                parts.push(part_cyl("crown_r", "tower", [0.0, h - 0.7, -r * 0.12], r + corb, r + corb, 0.7, 20, 0.0));
                parts.push(part_box("crown_b", "tower", [0.0, h - 0.35, r * 0.35], [2.0 * (r + corb), 0.7, r * 0.85 + corb]));
                if t.roof.kind == RoofKind::Crenellated {
                    let n = ((std::f32::consts::PI * (r + corb)) / 2.0).round().clamp(5.0, 10.0) as usize;
                    for k in 0..=n {
                        let ang = std::f32::consts::PI * (k as f32) / (n as f32);
                        let mx = (r + corb - 0.25) * ang.cos();
                        let mz = -r * 0.12 - (r + corb - 0.25) * ang.sin();
                        parts.push(MeshPart {
                            id: format!("merlon_f_{k}"),
                            material: "tower".into(),
                            pos: [mx, h + 0.65, mz],
                            rot_deg: [0.0, (ang - std::f32::consts::FRAC_PI_2).to_degrees(), 0.0],
                            scale: [1.0; 3],
                            repeat: None,
                            shape: ShapeOp::Box { size: [1.15, 1.3, 0.55], bevel: 0.0 },
                        });
                    }
                    for (k, mx) in [-0.65 * r, 0.0, 0.65 * r].into_iter().enumerate() {
                        parts.push(part_box(format!("merlon_b_{k}"), "tower", [mx, h + 0.65, r * 0.78], [1.15, 1.3, 0.55]));
                    }
                } else if t.roof.height_m > 0.05 {
                    let ov = t.roof.overhang_m as f32 + corb;
                    let rh = t.roof.height_m as f32;
                    parts.push(part_cyl("roof_r", "roof", [0.0, h, -r * 0.12], r + ov, 0.04, rh, 20, 0.0));
                    add_gable_roof(&mut parts, "roof_b", "roof", r * 0.85, r * 2.0, h, rh * 0.85, ov);
                }
            }
            TowerShape::Round => {
                let segs = 24;
                if let Some([bh, bout]) = pr.batter_m {
                    parts.push(part_cyl("batter", "tower", [0.0, foot as f32, 0.0], r + bout as f32, r, bh as f32, segs, 0.0));
                }
                parts.push(part_cyl("shaft", "tower", [0.0, 0.0, 0.0], r, r, h, segs, 0.0));
                let corb = pr.corbels_m.map_or(0.25, |c| c[2]) as f32;
                parts.push(part_cyl("corbel", "tower", [0.0, h - 1.1, 0.0], r, r + corb, 0.5, segs, 0.0));
                parts.push(part_cyl("crown", "tower", [0.0, h - 0.6, 0.0], r + corb, r + corb, 0.6, segs, 0.0));
                if t.roof.kind == RoofKind::Crenellated {
                    let n = ((std::f32::consts::TAU * (r + corb)) / 2.2).round().clamp(6.0, 16.0) as usize;
                    for k in 0..n {
                        let ang = std::f32::consts::TAU * (k as f32) / (n as f32);
                        let mx = (r + corb - 0.25) * ang.sin();
                        let mz = (r + corb - 0.25) * ang.cos();
                        parts.push(MeshPart {
                            id: format!("merlon_{k}"),
                            material: "tower".into(),
                            pos: [mx, h + 0.65, mz],
                            rot_deg: [0.0, ang.to_degrees(), 0.0],
                            scale: [1.0; 3],
                            repeat: None,
                            shape: ShapeOp::Box { size: [1.2, 1.3, 0.55], bevel: 0.0 },
                        });
                    }
                } else if t.roof.kind == RoofKind::Hoarding {
                    let proj = pr.hoarding.as_ref().map_or(0.95, |hd| hd.projection_m) as f32;
                    let hh = pr.hoarding.as_ref().map_or(2.0, |hd| hd.height_m) as f32;
                    parts.push(part_cyl("hoarding", "timber", [0.0, h - hh, 0.0], r + proj, r + proj, hh, segs, 0.0));
                    if t.roof.height_m > 0.05 {
                        parts.push(part_cyl("roof", "roof", [0.0, h, 0.0], r + proj + t.roof.overhang_m as f32, 0.04, t.roof.height_m as f32, segs, 0.0));
                    }
                } else if t.roof.height_m > 0.05 {
                    let ov = t.roof.overhang_m as f32 + corb;
                    let rh = t.roof.height_m as f32;
                    parts.push(part_cyl("roof", "roof", [0.0, h, 0.0], r + ov, 0.04, rh, segs, 0.0));
                }
            }
        }
        let mid = format!("mass_{}_tower_{}", p.id, t.id);
        let pid = format!("{}.tower-{}", p.id, t.id);
        emit_model(&mut models, mid, pid, parts, origin, yaw.to_degrees())?;
    }

    // 3. Gates / Gatehouses / Barbican.
    for (g, l) in p.gates.iter().zip(arch_kit::gate_layout(p)?) {
        let w = ap::wall(p, &g.wall).context("gate wall")?;
        let pr = p.profiles.get(&w.profile).context("gate profile")?;
        let bm = arch_kit::gate_block(p, g);
        let foot = 2.0f64;
        let origin = [l.origin[0], l.base_y - foot, l.origin[1]];
        let width = bm[1] as f32;
        let depth = bm[0] as f32;
        let h_walk = (l.height + foot) as f32;
        let h_top = (l.height + g.rise_m + foot + pr.parapet.as_ref().map_or(1.5, |pa| pa.height_m)) as f32;
        let op = p.openings.get(&g.opening);
        let ow = op.map_or(3.2, |o| o.width_m) as f32;
        let oh = op.map_or(3.8, |o| o.height_m) as f32;
        let mat = if pr.construction == Construction::Palisade { "timber" } else { "tower" };
        let mut parts = Vec::new();
        let pier_w = ((width - ow) * 0.5).max(0.8);
        let z_mid = depth * 0.35;
        // Left & right piers framing the passage, plus upper gatehouse block above the arch.
        parts.push(part_box("pier_l", mat, [-(ow * 0.5 + pier_w * 0.5), h_top * 0.5, z_mid], [pier_w, h_top, depth]));
        parts.push(part_box("pier_r", mat, [ow * 0.5 + pier_w * 0.5, h_top * 0.5, z_mid], [pier_w, h_top, depth]));
        let lintel_y0 = foot as f32 + oh;
        if h_top > lintel_y0 + 0.4 {
            parts.push(part_box("upper", mat, [0.0, (lintel_y0 + h_top) * 0.5, z_mid], [ow + 0.2, h_top - lintel_y0, depth]));
        }
        if let Some(fl) = &g.flankers {
            let fr = fl.radius_m as f32;
            let fh = h_walk + fl.rise_m as f32;
            let fz = -(fl.projection_m.max(0.0) as f32);
            for (k, s) in [(-1.0f32, "l"), (1.0f32, "r")] {
                let fx = k * width * 0.5;
                parts.push(part_cyl(format!("flank_{s}"), mat, [fx, 0.0, fz], fr, fr, fh, 20, 0.0));
                parts.push(part_cyl(format!("flank_crown_{s}"), mat, [fx, fh - 0.6, fz], fr + 0.25, fr + 0.25, 0.6, 20, 0.0));
                if fl.roof.kind == RoofKind::Crenellated {
                    let n = ((std::f32::consts::TAU * (fr + 0.25)) / 2.0).round().clamp(6.0, 12.0) as usize;
                    for m in 0..n {
                        let ang = std::f32::consts::TAU * (m as f32) / (n as f32);
                        parts.push(MeshPart {
                            id: format!("flank_{s}_merl_{m}"),
                            material: mat.into(),
                            pos: [fx + (fr + 0.05) * ang.sin(), fh + 0.6, fz + (fr + 0.05) * ang.cos()],
                            rot_deg: [0.0, ang.to_degrees(), 0.0],
                            scale: [1.0; 3],
                            repeat: None,
                            shape: ShapeOp::Box { size: [1.0, 1.2, 0.5], bevel: 0.0 },
                        });
                    }
                } else if fl.roof.height_m > 0.05 {
                    parts.push(part_cyl(format!("flank_roof_{s}"), "roof", [fx, fh, fz], fr + 0.25 + fl.roof.overhang_m as f32, 0.04, fl.roof.height_m as f32, 20, 0.0));
                }
            }
            // Crenellated machicolated bridge parapet across the gatehouse center between the twin towers.
            for (k, mx) in [-0.32 * width, 0.0, 0.32 * width].into_iter().enumerate() {
                parts.push(part_box(format!("gate_merl_{k}"), mat, [mx, h_top + 0.6, z_mid - depth * 0.45], [1.1, 1.2, 0.5]));
            }
        } else if g.kind == GateKind::Gatehouse {
            let fr = (width * 0.24).clamp(1.8, 3.0);
            let fh = h_top + 2.0;
            for (k, s) in [(-1.0f32, "l"), (1.0f32, "r")] {
                parts.push(part_cyl(format!("tw_{s}"), mat, [k * width * 0.44, 0.0, -0.9], fr, fr, fh, 18, 0.0));
                parts.push(part_cyl(format!("tw_roof_{s}"), "roof", [k * width * 0.44, fh, -0.9], fr + 0.35, 0.04, fr * 1.9, 18, 0.0));
            }
        }
        if let Some(rf) = &g.roof
            && rf.kind != RoofKind::Crenellated
            && rf.height_m > 0.05
        {
            add_gable_roof(&mut parts, "gate", "roof", width, depth, h_top, rf.height_m as f32, rf.overhang_m as f32);
        }
        let mid = format!("mass_{}_gate_{}", p.id, g.id);
        let pid = format!("{}.gate-{}", p.id, g.id);
        emit_model(&mut models, mid, pid, parts, origin, l.yaw.to_degrees())?;
    }

    // 4. Buildings (Keep, Great Hall, Chapel, Inner Palace, Kitchen, Stable, Well).
    for (b, l) in p.buildings.iter().zip(arch_kit::building_layout(p)?) {
        let foot = 2.0f64;
        let origin = [l.center[0], l.base_y - foot, l.center[1]];
        let bh = l.params["height_m"].as_f64().unwrap_or(b.height_m);
        let h = (bh + foot) as f32;
        let lx = b.footprint_m[0] as f32;
        let lz = b.footprint_m[1] as f32;
        let mat = if b.high_point { "keep" } else { "wall" };
        let mut parts = Vec::new();
        if b.shape.as_deref() == Some("round") {
            let r = lx.max(lz) * 0.5;
            parts.push(part_cyl("body", mat, [0.0, 0.0, 0.0], r, r, h, 24, 0.0));
            if b.roof.kind != RoofKind::Crenellated && b.roof.height_m > 0.05 {
                parts.push(part_cyl("roof", "roof", [0.0, h, 0.0], r + b.roof.overhang_m as f32, 0.05, b.roof.height_m as f32, 24, 0.0));
            }
        } else {
            parts.push(part_box("body", mat, [0.0, h * 0.5, 0.0], [lx, h, lz]));
            let rh = b.roof.height_m as f32;
            let ov = b.roof.overhang_m as f32;
            match b.roof.kind {
                RoofKind::Gable if rh > 0.05 => add_gable_roof(&mut parts, "bldg", "roof", lx, lz, h, rh, ov),
                RoofKind::Hip if rh > 0.05 => add_hip_roof(&mut parts, "bldg", "roof", lx, lz, h, rh, ov),
                RoofKind::Pyramid | RoofKind::Cone if rh > 0.05 => {
                    let r = (lx.hypot(lz) * 0.5) + ov;
                    parts.push(part_cyl("roof", "roof", [0.0, h, 0.0], r, 0.05, rh, 4, 45.0));
                }
                RoofKind::Crenellated => {
                    // Perimeter parapet crown & merlons on keep/flat-topped towers.
                    parts.push(part_box("parapet_crown", mat, [0.0, h + 0.5, 0.0], [lx + 0.4, 1.0, lz + 0.4]));
                    for (k, (sx, sz)) in [(-0.4, -0.5), (0.0, -0.5), (0.4, -0.5), (-0.4, 0.5), (0.0, 0.5), (0.4, 0.5)].into_iter().enumerate() {
                        parts.push(part_box(format!("merlon_{k}"), mat, [sx * lx, h + 1.4, sz * lz], [1.4, 0.9, 0.6]));
                    }
                }
                _ => {}
            }
            if let Some(sp) = &b.spire {
                let sy0 = h + if b.roof.kind == RoofKind::Crenellated { 0.0 } else { b.roof.height_m as f32 };
                let sx = sp.offset_x_m as f32;
                let sr = sp.radius_m as f32;
                let sbh = sp.belfry_height_m as f32;
                if sbh > 0.05 {
                    parts.push(part_cyl("spire_belfry", mat, [sx, sy0 - 0.5, 0.0], sr, sr, sbh + 0.5, 8, 0.0));
                }
                parts.push(part_cyl("spire_cone", "roof", [sx, sy0 + sbh, 0.0], sr + 0.15, 0.03, sp.height_m as f32, 8, 0.0));
            }
            if b.bartizans > 0 {
                let tr = (lx.min(lz) * 0.14).clamp(1.0, 1.8);
                for (k, (sx, sz)) in [(-0.5f32, -0.5f32), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)].into_iter().take(b.bartizans as usize).enumerate() {
                    let bx = sx * lx;
                    let bz = sz * lz;
                    parts.push(part_cyl(format!("bart_{k}"), mat, [bx, h - 3.5, bz], tr * 0.85, tr, 5.2, 14, 0.0));
                    parts.push(part_cyl(format!("bart_roof_{k}"), "roof", [bx, h + 1.7, bz], tr + 0.25, 0.04, tr * 2.2, 14, 0.0));
                }
            }
            if b.stair_turret {
                if b.roof.kind == RoofKind::Crenellated {
                    let tr = (lx.min(lz) * 0.12).clamp(1.2, 1.85);
                    let tx = lx * 0.5 + 0.15;
                    let tz = -(lz * 0.5 + 0.15);
                    let pa_h = b.parapet.as_ref().map_or(0.0, |pa| pa.height_m as f32);
                    let th = h + pa_h + 3.6;
                    parts.push(part_cyl("stair_turret", mat, [tx, 0.0, tz], tr, tr, th, 16, 0.0));
                    parts.push(part_cyl("stair_spire", "roof", [tx, th, tz], tr + 0.25, 0.04, 3.8, 16, 0.0));
                } else {
                    let tr = (lx.min(lz) * 0.18).clamp(1.2, 2.2);
                    let tx = lx * 0.48;
                    let tz = lz * 0.35;
                    let th = h + 2.8;
                    parts.push(part_cyl("stair_turret", mat, [tx, 0.0, tz], tr, tr, th, 16, 0.0));
                    parts.push(part_cyl("stair_spire", "roof", [tx, th, tz], tr + 0.25, 0.04, tr * 2.4, 16, 0.0));
                }
            }
            // Reserved surface anchors hosted on this building: render the flat/ridged stone landing platform
            // directly on the deck so massing renders clearly show the reserved landing area and grip ribs.
            for (ai, anc) in p.anchors.iter().filter(|a| a.on.as_deref() == Some(b.id.as_str())).enumerate() {
                let deck_y = h + if b.parapet.is_some() { 0.25 } else { 0.0 };
                let ax = anc.local_offset_m[0] as f32;
                let ay = deck_y + anc.local_offset_m[1] as f32;
                let az = anc.local_offset_m[2] as f32;
                let uw = anc.usable_size_m[0] as f32;
                let ud = anc.usable_size_m[1] as f32;
                // Flat dressed stone landing slab (0.10 m proud of roof floor).
                parts.push(part_box(format!("anchor_{ai}_pad"), "landing_pad", [ax, ay + 0.05, az], [uw, 0.10, ud]));
                // Low flush perimeter kerb + low stone grip ridges (0.06 m proud, nothing spiky) for talon grip & visual clarity.
                let kw = 0.28f32;
                let kh = 0.06f32;
                let ky = ay + 0.10 + kh * 0.5;
                parts.push(part_box(format!("anchor_{ai}_kerb_s"), "landing_kerb", [ax, ky, az - ud * 0.5 + kw * 0.5], [uw, kh, kw]));
                parts.push(part_box(format!("anchor_{ai}_kerb_n"), "landing_kerb", [ax, ky, az + ud * 0.5 - kw * 0.5], [uw, kh, kw]));
                parts.push(part_box(format!("anchor_{ai}_kerb_w"), "landing_kerb", [ax - uw * 0.5 + kw * 0.5, ky, az], [kw, kh, ud - 2.0 * kw]));
                parts.push(part_box(format!("anchor_{ai}_kerb_e"), "landing_kerb", [ax + uw * 0.5 - kw * 0.5, ky, az], [kw, kh, ud - 2.0 * kw]));
                for (ri, fz) in [-0.24f32, 0.0, 0.24].into_iter().enumerate() {
                    parts.push(part_box(format!("anchor_{ai}_ridge_{ri}"), "landing_kerb", [ax, ky, az + fz * ud], [uw - 1.2, kh, 0.18]));
                }
            }
            for k in 0..b.chimneys.min(4) {
                let t = (k as f32 + 1.0) / (b.chimneys as f32 + 1.0) - 0.5;
                let ch_h = b.roof.height_m as f32 + 1.4;
                parts.push(part_box(format!("chimney_{k}"), mat, [t * lx * 0.7, h + ch_h * 0.5, 0.0], [0.8, ch_h, 0.8]));
            }
        }
        let mid = format!("mass_{}_bldg_{}", p.id, b.id);
        let pid = format!("{}.bldg-{}", p.id, b.id);
        emit_model(&mut models, mid, pid, parts, origin, l.yaw.to_degrees())?;
    }

    // Write library files, hash-locked manifest, and world props.
    let mut manifest_models = BTreeMap::new();
    let mut props = Vec::new();
    for m in &models {
        let mdir = lib_dir.join(&m.id);
        std::fs::create_dir_all(&mdir)?;
        let fname = format!("{}.glb", m.id);
        let fpath = mdir.join(&fname);
        std::fs::write(&fpath, &m.built.glb_bytes)?;
        let lo = m.built.bounds_min.map(|v| v as f64);
        let hi = m.built.bounds_max.map(|v| v as f64);
        let dims = [r3(hi[0] - lo[0]), r3(hi[1] - lo[1]), r3(hi[2] - lo[2])];
        let mut files = BTreeMap::new();
        // ModelLibrary stores the bare hex digest, unlike the mesh-build result.
        let sha_hex = m.built.sha256.strip_prefix("sha256:").unwrap_or(&m.built.sha256);
        files.insert(
            fname.clone(),
            json!({
                "sha256": sha_hex,
                "bytes": m.built.glb_bytes.len() as u64,
            }),
        );
        manifest_models.insert(
            m.id.clone(),
            json!({
                "source": "generated",
                "source_url": "https://agf.local/arch-massing",
                "license": "CC0-1.0",
                "author": "agf arch massing",
                "name": m.id,
                "dimensions_m": dims,
                "polycount": m.built.triangles,
                "resolution": "untextured",
                "gltf": fname,
                "tags": ["arch", "massing"],
                "generated_from": {"tool": "agf arch massing", "plan": p.id},
                "files": files,
            }),
        );
        // ModelLibrary::ground_mesh centres X/Z on bounds centre and shifts min Y to 0.
        let c = [(lo[0] + hi[0]) * 0.5, lo[1], (lo[2] + hi[2]) * 0.5];
        let w = rotate(m.yaw_deg.to_radians(), c);
        props.push(json!({
            "id": m.prop_id,
            "model": m.id,
            "at_m": [r3(m.origin_m[0] + w[0]), r3(m.origin_m[2] + w[2])],
            "y_m": r3(m.origin_m[1] + w[1]),
            "yaw_deg": r3(m.yaw_deg),
        }));
    }

    let manifest = json!({
        "schema": "rge-model-library/0.1",
        "models": manifest_models,
    });
    std::fs::write(lib_dir.join("manifest.json"), serde_json::to_string_pretty(&manifest)? + "\n")?;
    let props_doc = json!({
        "kind": "arch_massing",
        "plan": p.id,
        "library": "library",
        "props": props,
    });
    std::fs::write(out_dir.join("props.json"), serde_json::to_string_pretty(&props_doc)? + "\n")?;
    Ok(json!({
        "kind": "arch_massing",
        "plan": p.id,
        "models": models.len(),
        "props": props.len(),
        "out": out_dir.display().to_string(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{arch_plan, model_library};

    #[test]
    fn massing_library_builds_valid_hash_locked_glbs() {
        let v: Value = serde_json::from_str(include_str!("../../../examples/arch/rivervale-castle.arch.json")).unwrap();
        let mut p = arch_plan::from_value(v).unwrap();
        arch_plan::resolve(&mut p, &|_, _| 20.0, "flat");
        let dir = tempfile::tempdir().unwrap();
        let res = build_massing_library(&p, dir.path()).unwrap();
        assert!(res["models"].as_u64().unwrap() >= 10);
        let lib_dir = dir.path().join("library");
        let manifest = model_library::load_manifest(&lib_dir).unwrap();
        assert_eq!(manifest.models.len(), res["models"].as_u64().unwrap() as usize);
        let lib = model_library::ModelLibrary::open(&lib_dir).unwrap();
        assert_eq!(lib.verify_all().unwrap(), manifest.models.len());
        let first_id = manifest.models.keys().next().unwrap();
        let loaded = lib.load(first_id, None).unwrap();
        assert!(!loaded.parts.is_empty());
    }
}
