//! Perspective silhouette analysis and lint for `rge-arch-plan/0.1` plans.
//!
//! Renders the resolved plan's 3D massing geometry (curtain wall edges, towers, roofs, gates,
//! buildings and keep) through an exact perspective Z-buffer for each showcase camera and measures:
//! - number of distinct height tiers readable in the silhouette (outer / middle / inner / keep);
//! - share of the castle's visible height covered by the front curtain wall (<= ~1/3);
//! - visible height fraction of behind buildings and towers above the front curtain (>= 50%);
//! - skyline variation: longest horizontal flat run as a share of castle width (<= 15%) and
//!   normalized skyline standard deviation;
//! - largest screen-area share of any single curtain wall edge (<= 50%) and longest unbroken
//!   camera-facing curtain run;
//! - keep dominance (highest point on the skyline, off-centre).
//!
//! Pure CPU, deterministic, data-driven (nothing names a specific castle or world).
use crate::arch_kit;
use crate::arch_lint::LintReport;
use crate::arch_plan::{self as ap, ArchPlan, Construction, GateKind, RoofKind, SilhouetteRules, TowerShape};
use glam::{Mat4, Vec3, Vec4};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const RASTER_W: usize = 360;
const RASTER_H: usize = 202;

/// Perspective camera for silhouette evaluation (matches `agf-world/0.1` `CameraDesc`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShowcaseCamera {
    pub name: String,
    pub eye: [f64; 3],
    pub target: [f64; 3],
    pub fov_y_rad: f64,
    pub aspect: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ElemKind {
    Curtain,
    Tower,
    Gate,
    Building,
    Keep,
}

#[derive(Debug, Clone)]
struct ElemMeta {
    id: String,
    tier: usize,
    kind: ElemKind,
    is_front_curtain: bool,
    center: Vec3,
    edge_len_m: f64,
    outward_xz: [f64; 2],
}

#[derive(Debug, Clone)]
struct Tri {
    v: [Vec3; 3],
    elem: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CameraSilhouetteMetrics {
    pub camera: String,
    pub castle_pixels: u32,
    pub castle_bbox_frac: [f64; 4],
    pub visible_tiers: usize,
    pub tier_pixel_shares: BTreeMap<String, f64>,
    pub tier_peak_y_frac: BTreeMap<String, f64>,
    pub front_wall_height_share: f64,
    pub front_wall_height_p75: f64,
    pub behind_visible_median: f64,
    pub behind_visible_min: f64,
    pub max_flat_skyline_share: f64,
    pub skyline_height_std: f64,
    pub max_single_wall_area_share: f64,
    pub max_single_wall_id: String,
    pub max_unbroken_facing_curtain_m: f64,
    pub keep_x_frac: Option<f64>,
    pub keep_is_highest: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub landing_anchors_visible: BTreeMap<String, bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SilhouetteReport {
    pub cameras: Vec<CameraSilhouetteMetrics>,
}

fn r4(x: f64) -> f64 {
    (x * 10000.0).round() / 10000.0
}

/// Ward nesting depth along the `inside` chain (outermost = 0, middle = 1, inner = 2, ...).
pub fn ward_tier(p: &ArchPlan, ward_id: &str) -> usize {
    let mut depth = 0usize;
    let mut cur = Some(ward_id);
    while let Some(c) = cur {
        if depth > p.wards.len() {
            break;
        }
        cur = p.wards.iter().find(|w| w.id == c).and_then(|w| w.inside.as_deref());
        if cur.is_some() {
            depth += 1;
        }
    }
    depth
}

fn wall_tier(p: &ArchPlan, wall_id: &str) -> usize {
    p.wards.iter().find(|wd| wd.wall == wall_id).map_or(0, |wd| ward_tier(p, &wd.id))
}

fn tier_label(p: &ArchPlan, tier: usize, keep_tier: usize) -> String {
    if tier == keep_tier {
        return format!("tier{tier}:keep");
    }
    if let Some(wd) = p.wards.iter().find(|wd| ward_tier(p, &wd.id) == tier) {
        format!("tier{tier}:{}", wd.id)
    } else {
        format!("tier{tier}")
    }
}

fn push_quad(tris: &mut Vec<Tri>, a: Vec3, b: Vec3, c: Vec3, d: Vec3, elem: u32) {
    tris.push(Tri { v: [a, b, c], elem });
    tris.push(Tri { v: [a, c, d], elem });
}

fn push_box(tris: &mut Vec<Tri>, center: Vec3, ex: Vec3, ez: Vec3, hx: f32, hy_lo: f32, hy_hi: f32, hz: f32, elem: u32) {
    let p = |sx: f32, y: f32, sz: f32| center + ex * (sx * hx) + ez * (sz * hz) + Vec3::Y * y;
    let b0 = p(-1.0, hy_lo, -1.0);
    let b1 = p(1.0, hy_lo, -1.0);
    let b2 = p(1.0, hy_lo, 1.0);
    let b3 = p(-1.0, hy_lo, 1.0);
    let t0 = p(-1.0, hy_hi, -1.0);
    let t1 = p(1.0, hy_hi, -1.0);
    let t2 = p(1.0, hy_hi, 1.0);
    let t3 = p(-1.0, hy_hi, 1.0);
    push_quad(tris, b0, b1, t1, t0, elem);
    push_quad(tris, b1, b2, t2, t1, elem);
    push_quad(tris, b2, b3, t3, t2, elem);
    push_quad(tris, b3, b0, t0, t3, elem);
    push_quad(tris, t0, t1, t2, t3, elem);
    push_quad(tris, b3, b2, b1, b0, elem);
}

fn push_prism(tris: &mut Vec<Tri>, cx: f32, cz: f32, r: f32, y0: f32, y1: f32, sides: usize, yaw_off: f32, elem: u32) {
    let mut bot = Vec::with_capacity(sides);
    let mut top = Vec::with_capacity(sides);
    for k in 0..sides {
        let a = yaw_off + std::f32::consts::TAU * (k as f32) / (sides as f32);
        let x = cx + r * a.cos();
        let z = cz + r * a.sin();
        bot.push(Vec3::new(x, y0, z));
        top.push(Vec3::new(x, y1, z));
    }
    let ctop = Vec3::new(cx, y1, cz);
    for k in 0..sides {
        let n = (k + 1) % sides;
        push_quad(tris, bot[k], bot[n], top[n], top[k], elem);
        tris.push(Tri { v: [top[k], top[n], ctop], elem });
    }
}

fn push_cone(tris: &mut Vec<Tri>, cx: f32, cz: f32, r: f32, y0: f32, y1: f32, sides: usize, yaw_off: f32, elem: u32) {
    let apex = Vec3::new(cx, y1, cz);
    let mut ring = Vec::with_capacity(sides);
    for k in 0..sides {
        let a = yaw_off + std::f32::consts::TAU * (k as f32) / (sides as f32);
        ring.push(Vec3::new(cx + r * a.cos(), y0, cz + r * a.sin()));
    }
    for k in 0..sides {
        let n = (k + 1) % sides;
        tris.push(Tri { v: [ring[k], ring[n], apex], elem });
    }
}

fn push_gable_or_hip(tris: &mut Vec<Tri>, center: Vec3, ex: Vec3, ez: Vec3, hx: f32, hz: f32, y0: f32, rh: f32, hip: bool, elem: u32) {
    let p = |x: f32, y: f32, z: f32| center + ex * x + ez * z + Vec3::Y * y;
    let c0 = p(-hx, y0, -hz);
    let c1 = p(hx, y0, -hz);
    let c2 = p(hx, y0, hz);
    let c3 = p(-hx, y0, hz);
    let ridge_half = if hip { (hx - hz * 0.7).max(0.15) } else { hx };
    let r0 = p(-ridge_half, y0 + rh, 0.0);
    let r1 = p(ridge_half, y0 + rh, 0.0);
    push_quad(tris, c0, c1, r1, r0, elem);
    push_quad(tris, c2, c3, r0, r1, elem);
    tris.push(Tri { v: [c3, c0, r0], elem });
    tris.push(Tri { v: [c1, c2, r1], elem });
}

fn build_scene(p: &ArchPlan) -> (Vec<ElemMeta>, Vec<Tri>, usize) {
    let max_ward_tier = p.wards.iter().map(|w| ward_tier(p, &w.id)).max().unwrap_or(0);
    let keep_tier = max_ward_tier + 1;
    let mut metas = Vec::new();
    let mut tris = Vec::new();

    // 1. Masonry curtain wall edges.
    for w in &p.walls {
        let Some(pr) = p.profiles.get(&w.profile) else { continue };
        if pr.construction != Construction::Masonry {
            continue;
        }
        let tier = wall_tier(p, &w.id);
        let ward_lvl = p.wards.iter().find(|wd| wd.wall == w.id).and_then(|wd| wd.level_m).unwrap_or(0.0);
        let parapet_h = pr.parapet.as_ref().map_or(0.0, |pa| pa.height_m);
        let edges = ap::edge_count(w);
        for e in 0..edges {
            if w.open_edges.contains(&e) {
                continue;
            }
            let (a, b) = ap::edge(w, e);
            let len = ap::dist(a, b);
            if len < 0.1 {
                continue;
            }
            let d = [(b[0] - a[0]) / len, (b[1] - a[1]) / len];
            let n_in = ap::inward(w, e);
            let gmin = w.edge_ground_min_m.as_ref().and_then(|g| g.get(e).copied()).unwrap_or(ward_lvl);
            let walk = w.walk_m.as_ref().and_then(|wk| wk.get(e).copied()).unwrap_or(ward_lvl + pr.height_m);
            let base_y = (gmin - 0.5).min(walk - 1.0);
            let top_y = walk + parapet_h;
            let mid_x = (a[0] + b[0]) * 0.5 + n_in[0] * pr.thickness_m * 0.5;
            let mid_z = (a[1] + b[1]) * 0.5 + n_in[1] * pr.thickness_m * 0.5;
            let elem = metas.len() as u32;
            metas.push(ElemMeta {
                id: format!("{}#{e}", w.id),
                tier,
                kind: ElemKind::Curtain,
                is_front_curtain: tier == 0,
                center: Vec3::new(mid_x as f32, ((base_y + top_y) * 0.5) as f32, mid_z as f32),
                edge_len_m: len,
                outward_xz: [-n_in[0], -n_in[1]],
            });
            let ex = Vec3::new(d[0] as f32, 0.0, d[1] as f32);
            let ez = Vec3::new(n_in[0] as f32, 0.0, n_in[1] as f32);
            push_box(
                &mut tris,
                Vec3::new(mid_x as f32, 0.0, mid_z as f32),
                ex,
                ez,
                (len * 0.5) as f32,
                base_y as f32,
                top_y as f32,
                (pr.thickness_m * 0.5) as f32,
                elem,
            );
        }
    }

    // 2. Towers.
    for t in &p.towers {
        let Some(pr) = p.profiles.get(&t.profile) else { continue };
        let c = ap::tower_at(p, t);
        let tier = t.wall.as_deref().map_or(0, |wid| wall_tier(p, wid));
        let mut walk = f64::MIN;
        let mut ward_lvl = 0.0;
        if let Some(w) = t.wall.as_deref().and_then(|id| ap::wall(p, id)) {
            ward_lvl = p.wards.iter().find(|wd| wd.wall == w.id).and_then(|wd| wd.level_m).unwrap_or(0.0);
            if let Some(wk) = &w.walk_m {
                let edges = ap::edge_count(w);
                let adj: Vec<usize> = match (t.at_vertex, t.at_edge) {
                    (Some(v), _) => [(v + edges - 1) % edges, v % edges].into_iter().filter(|e| *e < edges && (w.closed || (*e + 1 == v || *e == v))).collect(),
                    (_, Some(a)) => vec![(a.floor() as usize).min(edges - 1)],
                    _ => vec![],
                };
                for e in adj {
                    walk = walk.max(wk[e]);
                }
            } else {
                walk = ward_lvl + p.profiles.get(&w.profile).map_or(8.0, |wp| wp.height_m);
            }
        }
        if walk == f64::MIN {
            walk = t.ground_m.unwrap_or(ward_lvl) + pr.height_m;
        }
        let base_y = t.ground_m.unwrap_or(ward_lvl) - 0.5;
        let wall_top = walk + t.rise_m;
        let roof_h = if t.roof.kind == RoofKind::Crenellated { 0.0 } else { t.roof.height_m };
        let elem = metas.len() as u32;
        metas.push(ElemMeta {
            id: t.id.clone(),
            tier,
            kind: ElemKind::Tower,
            is_front_curtain: false,
            center: Vec3::new(c[0] as f32, ((base_y + wall_top + roof_h) * 0.5) as f32, c[1] as f32),
            edge_len_m: 0.0,
            outward_xz: [0.0, 0.0],
        });
        let (sides, yaw_off) = match t.shape {
            TowerShape::Square => (4, std::f32::consts::FRAC_PI_4),
            TowerShape::Round | TowerShape::D => (12, 0.0),
        };
        let r = match t.shape {
            TowerShape::Square => (t.radius_m * std::f64::consts::SQRT_2) as f32,
            _ => t.radius_m as f32,
        };
        push_prism(&mut tris, c[0] as f32, c[1] as f32, r, base_y as f32, wall_top as f32, sides, yaw_off, elem);
        if roof_h > 0.05 {
            match (t.shape, t.roof.kind) {
                (TowerShape::Square, RoofKind::Gable | RoofKind::Hip) => {
                    let s = (t.radius_m + t.roof.overhang_m) as f32;
                    push_gable_or_hip(
                        &mut tris,
                        Vec3::new(c[0] as f32, 0.0, c[1] as f32),
                        Vec3::X,
                        Vec3::Z,
                        s,
                        s,
                        wall_top as f32,
                        roof_h as f32,
                        t.roof.kind == RoofKind::Hip,
                        elem,
                    );
                }
                _ => {
                    let rr = r + t.roof.overhang_m as f32;
                    push_cone(&mut tris, c[0] as f32, c[1] as f32, rr, wall_top as f32, (wall_top + roof_h) as f32, sides, yaw_off, elem);
                }
            }
        }
    }

    // 3. Masonry Gates / Gatehouses.
    for g in &p.gates {
        let Some(w) = ap::wall(p, &g.wall) else { continue };
        let Some(pr) = p.profiles.get(&w.profile) else { continue };
        if pr.construction != Construction::Masonry {
            continue;
        }
        let tier = wall_tier(p, &w.id);
        let ward_lvl = p.wards.iter().find(|wd| wd.wall == w.id).and_then(|wd| wd.level_m).unwrap_or(0.0);
        let e = (g.at_edge.floor() as usize).min(ap::edge_count(w) - 1);
        let (a, b) = ap::edge(w, e);
        let len = ap::dist(a, b).max(1e-6);
        let d = [(b[0] - a[0]) / len, (b[1] - a[1]) / len];
        let n_in = ap::inward(w, e);
        let pos = ap::along(w, g.at_edge);
        let bm = arch_kit::gate_block(p, g);
        let walk = w.walk_m.as_ref().and_then(|wk| wk.get(e).copied()).unwrap_or(ward_lvl + pr.height_m);
        let gmin = w.edge_ground_min_m.as_ref().and_then(|gr| gr.get(e).copied()).unwrap_or(ward_lvl);
        let base_y = gmin - 0.5;
        let top_y = walk + g.rise_m + pr.parapet.as_ref().map_or(1.5, |pa| pa.height_m);
        let elem = metas.len() as u32;
        let mid_x = pos[0] + n_in[0] * bm[0] * 0.35;
        let mid_z = pos[1] + n_in[1] * bm[0] * 0.35;
        metas.push(ElemMeta {
            id: g.id.clone(),
            tier,
            kind: ElemKind::Gate,
            is_front_curtain: false,
            center: Vec3::new(mid_x as f32, ((base_y + top_y) * 0.5) as f32, mid_z as f32),
            edge_len_m: 0.0,
            outward_xz: [-n_in[0], -n_in[1]],
        });
        let ex = Vec3::new(d[0] as f32, 0.0, d[1] as f32);
        let ez = Vec3::new(n_in[0] as f32, 0.0, n_in[1] as f32);
        push_box(
            &mut tris,
            Vec3::new(mid_x as f32, 0.0, mid_z as f32),
            ex,
            ez,
            (bm[1] * 0.5) as f32,
            base_y as f32,
            top_y as f32,
            (bm[0] * 0.5) as f32,
            elem,
        );
        if let Some(fl) = &g.flankers {
            for s in [-1.0f64, 1.0] {
                let fx = pos[0] + d[0] * (bm[1] * 0.5) * s - n_in[0] * fl.projection_m.max(0.0);
                let fz = pos[1] + d[1] * (bm[1] * 0.5) * s - n_in[1] * fl.projection_m.max(0.0);
                let ft = walk + fl.rise_m;
                push_prism(&mut tris, fx as f32, fz as f32, fl.radius_m as f32, base_y as f32, ft as f32, 10, 0.0, elem);
                if fl.roof.kind != RoofKind::Crenellated && fl.roof.height_m > 0.05 {
                    push_cone(&mut tris, fx as f32, fz as f32, (fl.radius_m + fl.roof.overhang_m) as f32, ft as f32, (ft + fl.roof.height_m) as f32, 10, 0.0, elem);
                }
            }
        } else if g.kind == GateKind::Gatehouse {
            let fr = (bm[1] * 0.24).clamp(1.8, 3.0);
            for s in [-1.0f64, 1.0] {
                let fx = pos[0] + d[0] * (bm[1] * 0.42) * s - n_in[0] * 1.0;
                let fz = pos[1] + d[1] * (bm[1] * 0.42) * s - n_in[1] * 1.0;
                push_prism(&mut tris, fx as f32, fz as f32, fr as f32, base_y as f32, (top_y + 1.5) as f32, 10, 0.0, elem);
            }
        }
    }

    // 4. Buildings (including summit keep).
    for b in &p.buildings {
        let ward_lvl = p.wards.iter().find(|wd| wd.id == b.ward).and_then(|wd| wd.level_m).unwrap_or(0.0);
        let base_y = b.ground_m.unwrap_or(ward_lvl);
        let eave_y = base_y + b.height_m;
        let roof_h = if b.roof.kind == RoofKind::Crenellated { 0.0 } else { b.roof.height_m };
        let tier = if b.high_point { keep_tier } else { ward_tier(p, &b.ward) };
        let kind = if b.high_point { ElemKind::Keep } else { ElemKind::Building };
        let elem = metas.len() as u32;
        metas.push(ElemMeta {
            id: b.id.clone(),
            tier,
            kind,
            is_front_curtain: false,
            center: Vec3::new(b.at_m[0] as f32, ((base_y + eave_y + roof_h) * 0.5) as f32, b.at_m[1] as f32),
            edge_len_m: 0.0,
            outward_xz: [0.0, 0.0],
        });
        let a = b.yaw_deg.to_radians();
        let ex = Vec3::new(a.cos() as f32, 0.0, a.sin() as f32);
        let ez = Vec3::new(-a.sin() as f32, 0.0, a.cos() as f32);
        let hx = (b.footprint_m[0] * 0.5) as f32;
        let hz = (b.footprint_m[1] * 0.5) as f32;
        let c = Vec3::new(b.at_m[0] as f32, 0.0, b.at_m[1] as f32);
        if b.shape.as_deref() == Some("round") {
            let r = hx.max(hz);
            push_prism(&mut tris, c.x, c.z, r, base_y as f32, eave_y as f32, 16, 0.0, elem);
            if roof_h > 0.05 {
                push_cone(&mut tris, c.x, c.z, r + b.roof.overhang_m as f32, eave_y as f32, (eave_y + roof_h) as f32, 16, 0.0, elem);
            }
        } else {
            push_box(&mut tris, c, ex, ez, hx, base_y as f32, eave_y as f32, hz, elem);
            if roof_h > 0.05 {
                let ov = b.roof.overhang_m as f32;
                match b.roof.kind {
                    RoofKind::Gable => push_gable_or_hip(&mut tris, c, ex, ez, hx + ov, hz + ov, eave_y as f32, roof_h as f32, false, elem),
                    RoofKind::Hip => push_gable_or_hip(&mut tris, c, ex, ez, hx + ov, hz + ov, eave_y as f32, roof_h as f32, true, elem),
                    RoofKind::Pyramid | RoofKind::Cone | RoofKind::Hoarding => {
                        let r = (hx.hypot(hz) + ov) as f32;
                        push_cone(&mut tris, c.x, c.z, r, eave_y as f32, (eave_y + roof_h) as f32, 4, (a as f32) + std::f32::consts::FRAC_PI_4, elem);
                    }
                    RoofKind::Crenellated => {}
                }
            }
            if let Some(sp) = &b.spire {
                let sc = c + ex * (sp.offset_x_m as f32);
                let sy0 = (eave_y + if b.roof.kind == RoofKind::Crenellated { 0.0 } else { b.roof.height_m }) as f32;
                let sr = sp.radius_m as f32;
                let bh = sp.belfry_height_m as f32;
                if bh > 0.05 {
                    push_prism(&mut tris, sc.x, sc.z, sr, sy0 - 0.6, sy0 + bh, 8, 0.0, elem);
                }
                push_cone(&mut tris, sc.x, sc.z, sr + 0.15, sy0 + bh, sy0 + bh + sp.height_m as f32, 8, 0.0, elem);
            }
            if b.bartizans > 0 {
                let tr = (hx.min(hz) * 0.24).clamp(0.9, 1.8);
                for (sx, sz) in [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].into_iter().take(b.bartizans as usize) {
                    let q = c + ex * (sx * hx) + ez * (sz * hz);
                    push_prism(&mut tris, q.x, q.z, tr, (eave_y - 3.0) as f32, (eave_y + 1.8) as f32, 8, 0.0, elem);
                    push_cone(&mut tris, q.x, q.z, tr + 0.2, (eave_y + 1.8) as f32, (eave_y + 4.4) as f32, 8, 0.0, elem);
                }
            }
            if b.stair_turret {
                if b.roof.kind == RoofKind::Crenellated {
                    let tr = (hx.min(hz) * 0.24).clamp(1.2, 1.85);
                    let q = c + ex * (hx + 0.15) - ez * (hz + 0.15);
                    let pa_h = b.parapet.as_ref().map_or(0.0, |pa| pa.height_m);
                    let th = (eave_y + pa_h + 3.6) as f32;
                    push_prism(&mut tris, q.x, q.z, tr, base_y as f32, th, 10, 0.0, elem);
                    push_cone(&mut tris, q.x, q.z, tr + 0.25, th, th + 3.8, 10, 0.0, elem);
                } else {
                    let tr = (hx.min(hz) * 0.28).clamp(1.1, 2.0);
                    let q = c + ex * hx + ez * (hz * 0.65);
                    push_prism(&mut tris, q.x, q.z, tr, base_y as f32, (eave_y + 2.4) as f32, 10, 0.0, elem);
                    push_cone(&mut tris, q.x, q.z, tr + 0.25, (eave_y + 2.4) as f32, (eave_y + 5.6) as f32, 10, 0.0, elem);
                }
            }
        }
    }

    (metas, tris, keep_tier)
}

/// Clip a view-space triangle against `z <= -near` (right-handed camera looking down -Z).
fn clip_near(v: [Vec3; 3], near: f32) -> Vec<[Vec3; 3]> {
    let inside = |p: Vec3| p.z <= -near;
    let mut poly = Vec::with_capacity(4);
    for i in 0..3 {
        let a = v[i];
        let b = v[(i + 1) % 3];
        let ia = inside(a);
        let ib = inside(b);
        if ia {
            poly.push(a);
        }
        if ia != ib {
            let t = (-near - a.z) / (b.z - a.z);
            poly.push(a + (b - a) * t);
        }
    }
    if poly.len() < 3 {
        Vec::new()
    } else if poly.len() == 3 {
        vec![[poly[0], poly[1], poly[2]]]
    } else {
        vec![[poly[0], poly[1], poly[2]], [poly[0], poly[2], poly[3]]]
    }
}

fn edge_fn(a: [f32; 2], b: [f32; 2], p: [f32; 2]) -> f32 {
    (p[0] - a[0]) * (b[1] - a[1]) - (p[1] - a[1]) * (b[0] - a[0])
}

/// Evaluate perspective silhouette metrics for one camera.
pub fn evaluate_camera(p: &ArchPlan, cam: &ShowcaseCamera) -> CameraSilhouetteMetrics {
    let (metas, tris, keep_tier) = build_scene(p);
    let eye = Vec3::new(cam.eye[0] as f32, cam.eye[1] as f32, cam.eye[2] as f32);
    let target = Vec3::new(cam.target[0] as f32, cam.target[1] as f32, cam.target[2] as f32);
    let view = Mat4::look_at_rh(eye, target, Vec3::Y);
    let near = 0.5f32;
    let far = 2000.0f32;
    let proj = Mat4::perspective_rh(cam.fov_y_rad as f32, cam.aspect as f32, near, far);

    // Castle centre (to distinguish front-facing outer curtain walls from rear outer walls).
    let castle_center = if metas.is_empty() {
        Vec3::ZERO
    } else {
        metas.iter().fold(Vec3::ZERO, |a, m| a + m.center) / (metas.len() as f32)
    };
    let cam_to_center = (castle_center - eye).normalize_or_zero();

    let mut zbuf = vec![f32::INFINITY; RASTER_W * RASTER_H];
    let mut ebuf = vec![u32::MAX; RASTER_W * RASTER_H];

    // Also track unoccluded vertical screen span per element so we can measure visible share of behind elements.
    let mut elem_unoccluded_y: Vec<(f32, f32)> = vec![(f32::INFINITY, f32::NEG_INFINITY); metas.len()];

    for tri in &tris {
        let vv = [
            view.transform_point3(tri.v[0]),
            view.transform_point3(tri.v[1]),
            view.transform_point3(tri.v[2]),
        ];
        for ct in clip_near(vv, near) {
            let mut sp = [[0.0f32; 3]; 3];
            for k in 0..3 {
                let c: Vec4 = proj * Vec4::new(ct[k].x, ct[k].y, ct[k].z, 1.0);
                let inv_w = 1.0 / c.w.max(1e-6);
                let ndc_x = c.x * inv_w;
                let ndc_y = c.y * inv_w;
                let ndc_z = c.z * inv_w;
                sp[k] = [
                    (ndc_x * 0.5 + 0.5) * (RASTER_W as f32),
                    (0.5 - ndc_y * 0.5) * (RASTER_H as f32),
                    ndc_z,
                ];
                let ey = &mut elem_unoccluded_y[tri.elem as usize];
                ey.0 = ey.0.min(sp[k][1].clamp(0.0, (RASTER_H - 1) as f32));
                ey.1 = ey.1.max(sp[k][1].clamp(0.0, (RASTER_H - 1) as f32));
            }
            let min_x = sp[0][0].min(sp[1][0]).min(sp[2][0]).floor().max(0.0) as usize;
            let max_x = sp[0][0].max(sp[1][0]).max(sp[2][0]).ceil().min((RASTER_W - 1) as f32) as usize;
            let min_y = sp[0][1].min(sp[1][1]).min(sp[2][1]).floor().max(0.0) as usize;
            let max_y = sp[0][1].max(sp[1][1]).max(sp[2][1]).ceil().min((RASTER_H - 1) as f32) as usize;
            if min_x > max_x || min_y > max_y {
                continue;
            }
            let a = [sp[0][0], sp[0][1]];
            let b = [sp[1][0], sp[1][1]];
            let c = [sp[2][0], sp[2][1]];
            let area = edge_fn(a, b, c);
            if area.abs() < 1e-5 {
                continue;
            }
            let inv_area = 1.0 / area;
            for py in min_y..=max_y {
                for px in min_x..=max_x {
                    let pt = [px as f32 + 0.5, py as f32 + 0.5];
                    let w0 = edge_fn(b, c, pt) * inv_area;
                    let w1 = edge_fn(c, a, pt) * inv_area;
                    let w2 = edge_fn(a, b, pt) * inv_area;
                    if w0 >= -1e-4 && w1 >= -1e-4 && w2 >= -1e-4 {
                        let z = w0 * sp[0][2] + w1 * sp[1][2] + w2 * sp[2][2];
                        let idx = py * RASTER_W + px;
                        if z >= 0.0 && z <= 1.0 && z < zbuf[idx] {
                            zbuf[idx] = z;
                            ebuf[idx] = tri.elem;
                        }
                    }
                }
            }
        }
    }

    // Aggregate metrics from the rasterized buffer.
    let mut total_px = 0u32;
    let mut x_min = RASTER_W;
    let mut x_max = 0usize;
    let mut y_min = RASTER_H;
    let mut y_max = 0usize;
    let mut col_top = vec![RASTER_H; RASTER_W];
    let mut col_front_top = vec![RASTER_H; RASTER_W];
    let mut tier_px: BTreeMap<usize, u32> = BTreeMap::new();
    let mut tier_min_y: BTreeMap<usize, usize> = BTreeMap::new();
    let mut elem_px = vec![0u32; metas.len()];
    let mut elem_vis_y: Vec<(usize, usize)> = vec![(RASTER_H, 0); metas.len()];
    let mut keep_top_xy: Option<(usize, usize)> = None;

    // Identify which outer-curtain edges are on the camera-facing/front side of the castle.
    let is_front_edge: Vec<bool> = metas
        .iter()
        .map(|m| {
            if !m.is_front_curtain {
                return false;
            }
            let d_elem = (m.center - eye).dot(cam_to_center);
            let d_center = (castle_center - eye).dot(cam_to_center);
            let to_cam = [eye.x as f64 - m.center.x as f64, eye.z as f64 - m.center.z as f64];
            let l = (to_cam[0].hypot(to_cam[1])).max(1e-6);
            let dot = (m.outward_xz[0] * to_cam[0] + m.outward_xz[1] * to_cam[1]) / l;
            d_elem <= d_center + 6.0 || dot > 0.1
        })
        .collect();

    for py in 0..RASTER_H {
        for px in 0..RASTER_W {
            let e = ebuf[py * RASTER_W + px];
            if e == u32::MAX {
                continue;
            }
            let ei = e as usize;
            let m = &metas[ei];
            total_px += 1;
            x_min = x_min.min(px);
            x_max = x_max.max(px);
            y_min = y_min.min(py);
            y_max = y_max.max(py);
            col_top[px] = col_top[px].min(py);
            if is_front_edge[ei] {
                col_front_top[px] = col_front_top[px].min(py);
            }
            *tier_px.entry(m.tier).or_insert(0) += 1;
            let ty = tier_min_y.entry(m.tier).or_insert(RASTER_H);
            *ty = (*ty).min(py);
            elem_px[ei] += 1;
            elem_vis_y[ei].0 = elem_vis_y[ei].0.min(py);
            elem_vis_y[ei].1 = elem_vis_y[ei].1.max(py);
            if m.kind == ElemKind::Keep && keep_top_xy.is_none_or(|(_, ky)| py < ky) {
                keep_top_xy = Some((px, py));
            }
        }
    }

    if total_px == 0 || x_max <= x_min || y_max <= y_min {
        return CameraSilhouetteMetrics {
            camera: cam.name.clone(),
            castle_pixels: 0,
            castle_bbox_frac: [0.0; 4],
            visible_tiers: 0,
            tier_pixel_shares: BTreeMap::new(),
            tier_peak_y_frac: BTreeMap::new(),
            front_wall_height_share: 1.0,
            front_wall_height_p75: 1.0,
            behind_visible_median: 0.0,
            behind_visible_min: 0.0,
            max_flat_skyline_share: 1.0,
            skyline_height_std: 0.0,
            max_single_wall_area_share: 0.0,
            max_single_wall_id: String::new(),
            max_unbroken_facing_curtain_m: 0.0,
            keep_x_frac: None,
            keep_is_highest: false,
            landing_anchors_visible: BTreeMap::new(),
        };
    }

    let castle_w = (x_max - x_min + 1) as f64;
    let castle_h = (y_max - y_min + 1) as f64;

    // Distinct visible height tiers (>= 0.8% of castle pixels and >= 12 pixels).
    let min_tier_px = ((total_px as f64) * 0.008).max(12.0) as u32;
    let mut tier_pixel_shares = BTreeMap::new();
    let mut tier_peak_y_frac = BTreeMap::new();
    let mut visible_tiers = 0usize;
    for (&t, &px) in &tier_px {
        let lbl = tier_label(p, t, keep_tier);
        tier_pixel_shares.insert(lbl.clone(), r4(px as f64 / total_px as f64));
        if let Some(&my) = tier_min_y.get(&t) {
            tier_peak_y_frac.insert(lbl, r4(my as f64 / RASTER_H as f64));
        }
        if px >= min_tier_px {
            visible_tiers += 1;
        }
    }

    // Front curtain wall height share: median & p75 across columns where the front curtain is visible.
    let mut front_shares = Vec::new();
    for px in x_min..=x_max {
        if col_front_top[px] < RASTER_H {
            let s = ((y_max as f64 - col_front_top[px] as f64) / castle_h).clamp(0.0, 1.0);
            front_shares.push(s);
        }
    }
    front_shares.sort_by(f64::total_cmp);
    let front_wall_height_share = if front_shares.is_empty() { 0.0 } else { front_shares[front_shares.len() / 2] };
    let front_wall_height_p75 = if front_shares.is_empty() { 0.0 } else { front_shares[(front_shares.len() * 3) / 4] };

    // Behind buildings & towers (tier >= 1) visible height fraction above occlusion.
    let mut behind_ratios = Vec::new();
    for (ei, m) in metas.iter().enumerate() {
        if m.tier < 1 || !matches!(m.kind, ElemKind::Tower | ElemKind::Building | ElemKind::Keep) {
            continue;
        }
        let (uy0, uy1) = elem_unoccluded_y[ei];
        let uh = (uy1 - uy0) as f64;
        if uh < 8.0 || elem_px[ei] < 10 {
            continue;
        }
        let vh = (elem_vis_y[ei].1.saturating_sub(elem_vis_y[ei].0) + 1) as f64;
        behind_ratios.push((vh / uh).clamp(0.0, 1.0));
    }
    behind_ratios.sort_by(f64::total_cmp);
    let behind_visible_median = if behind_ratios.is_empty() { 1.0 } else { behind_ratios[behind_ratios.len() / 2] };
    let behind_visible_min = behind_ratios.first().copied().unwrap_or(1.0);

    // Skyline profile & flat runs across castle columns.
    let mut sky_vals = Vec::with_capacity(x_max - x_min + 1);
    for px in x_min..=x_max {
        if col_top[px] < RASTER_H {
            sky_vals.push(col_top[px] as f64);
        }
    }
    let flat_tol = (0.02 * castle_h).max(1.5);
    let mut longest_flat = 0usize;
    for i in 0..sky_vals.len() {
        let (mut lo, mut hi) = (sky_vals[i], sky_vals[i]);
        let mut j = i;
        while j < sky_vals.len() {
            lo = lo.min(sky_vals[j]);
            hi = hi.max(sky_vals[j]);
            if hi - lo > flat_tol {
                break;
            }
            j += 1;
        }
        longest_flat = longest_flat.max(j - i);
    }
    let max_flat_skyline_share = longest_flat as f64 / castle_w.max(1.0);

    let norm_sky: Vec<f64> = sky_vals.iter().map(|&y| ((y_max as f64 - y) / castle_h).clamp(0.0, 1.0)).collect();
    let mean = norm_sky.iter().sum::<f64>() / norm_sky.len().max(1) as f64;
    let var = norm_sky.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / norm_sky.len().max(1) as f64;
    let skyline_height_std = var.sqrt();

    // Single wall edge screen area share & longest unbroken camera-facing curtain run.
    let mut max_single_wall_area_share = 0.0f64;
    let mut max_single_wall_id = String::new();
    let mut max_unbroken_facing_curtain_m = 0.0f64;
    for (ei, m) in metas.iter().enumerate() {
        if m.kind != ElemKind::Curtain {
            continue;
        }
        let share = elem_px[ei] as f64 / total_px as f64;
        if share > max_single_wall_area_share {
            max_single_wall_area_share = share;
            max_single_wall_id = m.id.clone();
        }
        if elem_px[ei] >= 12 {
            let to_cam = [eye.x as f64 - m.center.x as f64, eye.z as f64 - m.center.z as f64];
            let l = to_cam[0].hypot(to_cam[1]).max(1e-6);
            let dot = (m.outward_xz[0] * to_cam[0] + m.outward_xz[1] * to_cam[1]) / l;
            if dot > 0.25 {
                max_unbroken_facing_curtain_m = max_unbroken_facing_curtain_m.max(m.edge_len_m);
            }
        }
    }

    let keep_x_frac = keep_top_xy.map(|(kx, _)| r4((kx.saturating_sub(x_min)) as f64 / castle_w.max(1.0)));
    let keep_is_highest = keep_top_xy.is_some_and(|(_, ky)| (ky as f64) <= (y_min as f64) + (0.03 * castle_h).max(2.0));

    // Visibility of declared surface anchors (e.g. dragon landing pad on keep top):
    // elevated cameras (>= 8 deg depression) check direct sightline onto the flat deck surface;
    // low/horizon cameras check unobstructed sightline to the landing space just above the parapet.
    let mut landing_anchors_visible = BTreeMap::new();
    for anc in &p.anchors {
        let Some(pos) = ap::anchor_world_pos(p, anc) else {
            landing_anchors_visible.insert(anc.id.clone(), false);
            continue;
        };
        let host_b = anc.on.as_deref().and_then(|id| p.buildings.iter().find(|b| b.id == id));
        let yaw = host_b.map_or(anc.yaw_deg, |b| b.yaw_deg).to_radians();
        let (c_y, s_y) = (yaw.cos(), yaw.sin());
        let parapet_h = host_b.and_then(|b| b.parapet.as_ref()).map_or(0.0, |pa| pa.height_m);
        let hdist = (cam.eye[0] - pos[0]).hypot(cam.eye[2] - pos[2]).max(1e-6);
        let depress_deg = (cam.eye[1] - pos[1]).atan2(hdist).to_degrees();
        let probe_dy = if depress_deg >= 8.0 {
            0.35
        } else {
            // Account for upward perspective over the host's own front parapet (still below a pitched roof).
            parapet_h + 0.5 + ((-depress_deg).max(0.0).to_radians().tan() * 4.0).min(2.2)
        };
        let samples = [
            [0.0, 0.0],
            [-0.35 * anc.usable_size_m[0], -0.35 * anc.usable_size_m[1]],
            [0.35 * anc.usable_size_m[0], -0.35 * anc.usable_size_m[1]],
            [0.35 * anc.usable_size_m[0], 0.35 * anc.usable_size_m[1]],
            [-0.35 * anc.usable_size_m[0], 0.35 * anc.usable_size_m[1]],
        ];
        let mut vis = false;
        for [ox, oz] in samples {
            let wx = (pos[0] + ox * c_y - oz * s_y) as f32;
            let wy = (pos[1] + probe_dy) as f32;
            let wz = (pos[2] + ox * s_y + oz * c_y) as f32;
            let vp = view.transform_point3(Vec3::new(wx, wy, wz));
            if vp.z >= -near {
                continue;
            }
            let cp: Vec4 = proj * Vec4::new(vp.x, vp.y, vp.z, 1.0);
            if cp.w <= 1e-6 {
                continue;
            }
            let ndc_x = cp.x / cp.w;
            let ndc_y = cp.y / cp.w;
            let ndc_z = cp.z / cp.w;
            if !(-1.0..=1.0).contains(&ndc_x) || !(-1.0..=1.0).contains(&ndc_y) || !(0.0..=1.0).contains(&ndc_z) {
                continue;
            }
            let px = (((ndc_x * 0.5 + 0.5) * (RASTER_W as f32)).floor() as usize).min(RASTER_W - 1);
            let py = (((0.5 - ndc_y * 0.5) * (RASTER_H as f32)).floor() as usize).min(RASTER_H - 1);
            let zb = zbuf[py * RASTER_W + px];
            let unoccluded = if !zb.is_finite() {
                true
            } else {
                let d_buf = (near * far) / (far - zb * (far - near)).max(1e-6);
                let d_pt = -vp.z;
                d_pt <= d_buf + 0.6
            };
            if unoccluded {
                vis = true;
                break;
            }
        }
        landing_anchors_visible.insert(anc.id.clone(), vis);
    }

    CameraSilhouetteMetrics {
        camera: cam.name.clone(),
        castle_pixels: total_px,
        castle_bbox_frac: [
            r4(x_min as f64 / RASTER_W as f64),
            r4(y_min as f64 / RASTER_H as f64),
            r4((x_max + 1) as f64 / RASTER_W as f64),
            r4((y_max + 1) as f64 / RASTER_H as f64),
        ],
        visible_tiers,
        tier_pixel_shares,
        tier_peak_y_frac,
        front_wall_height_share: r4(front_wall_height_share),
        front_wall_height_p75: r4(front_wall_height_p75),
        behind_visible_median: r4(behind_visible_median),
        behind_visible_min: r4(behind_visible_min),
        max_flat_skyline_share: r4(max_flat_skyline_share),
        skyline_height_std: r4(skyline_height_std),
        max_single_wall_area_share: r4(max_single_wall_area_share),
        max_single_wall_id,
        max_unbroken_facing_curtain_m: r4(max_unbroken_facing_curtain_m),
        keep_x_frac,
        keep_is_highest,
        landing_anchors_visible,
    }
}

/// Lint the silhouette of `p` across `cameras`, pushing structured checks into `report`.
pub fn lint_silhouette(p: &ArchPlan, cameras: &[ShowcaseCamera], rules: &SilhouetteRules, report: &mut LintReport) -> SilhouetteReport {
    if cameras.is_empty() {
        for rule in [
            "silhouette_tiers",
            "silhouette_front_wall_share",
            "silhouette_skyline_variation",
            "silhouette_single_wall_area",
            "silhouette_keep_dominance",
        ] {
            report.not_run(rule, "no showcase cameras given (--world / --cameras / rules.silhouette.cameras)");
        }
        return SilhouetteReport { cameras: Vec::new() };
    }

    let metrics: Vec<CameraSilhouetteMetrics> = cameras.iter().map(|c| evaluate_camera(p, c)).collect();

    // 1. Visible tiers.
    let mut bad = Vec::new();
    for m in &metrics {
        if m.castle_pixels < 100 {
            bad.push(format!("{}: castle barely in frame ({} px)", m.camera, m.castle_pixels));
        } else if m.visible_tiers < rules.min_tiers {
            bad.push(format!(
                "{}: only {} visible height tiers (want >= {}); shares={:?}",
                m.camera, m.visible_tiers, rules.min_tiers, m.tier_pixel_shares
            ));
        }
    }
    let min_seen = metrics.iter().map(|m| m.visible_tiers).min().unwrap_or(0);
    report.push(
        "silhouette_tiers",
        bad,
        format!("{} camera(s), min {} visible height tiers (want >= {})", metrics.len(), min_seen, rules.min_tiers),
    );

    // 2. Front curtain wall share & behind buildings visibility.
    let mut bad = Vec::new();
    for m in &metrics {
        if m.front_wall_height_share > rules.max_front_wall_height_share {
            bad.push(format!(
                "{}: front curtain covers {:.1}% of castle height (max {:.1}%)",
                m.camera,
                m.front_wall_height_share * 100.0,
                rules.max_front_wall_height_share * 100.0
            ));
        }
        if m.behind_visible_median < rules.min_behind_visible_share {
            bad.push(format!(
                "{}: behind buildings/towers median visible height is {:.1}% (want >= {:.1}%)",
                m.camera,
                m.behind_visible_median * 100.0,
                rules.min_behind_visible_share * 100.0
            ));
        }
    }
    let worst_front = metrics.iter().map(|m| m.front_wall_height_share).fold(0.0f64, f64::max);
    let worst_behind = metrics.iter().map(|m| m.behind_visible_median).fold(1.0f64, f64::min);
    report.push(
        "silhouette_front_wall_share",
        bad,
        format!("worst front curtain {:.1}% of height, min behind median visible {:.1}%", worst_front * 100.0, worst_behind * 100.0),
    );

    // 3. Skyline variation (flat run & std).
    let mut bad = Vec::new();
    for m in &metrics {
        if m.max_flat_skyline_share > rules.max_flat_skyline_share {
            bad.push(format!(
                "{}: flat skyline run is {:.1}% of castle width (max {:.1}%)",
                m.camera,
                m.max_flat_skyline_share * 100.0,
                rules.max_flat_skyline_share * 100.0
            ));
        }
        if m.skyline_height_std < rules.min_skyline_std {
            bad.push(format!(
                "{}: skyline height std {:.3} below min {:.3} (too flat)",
                m.camera, m.skyline_height_std, rules.min_skyline_std
            ));
        }
    }
    let worst_flat = metrics.iter().map(|m| m.max_flat_skyline_share).fold(0.0f64, f64::max);
    let min_std = metrics.iter().map(|m| m.skyline_height_std).fold(f64::INFINITY, f64::min);
    report.push(
        "silhouette_skyline_variation",
        bad,
        format!("worst flat skyline run {:.1}% of width, min std {:.3}", worst_flat * 100.0, min_std),
    );

    // 4. Single wall area share & unbroken camera-facing curtain run.
    let mut bad = Vec::new();
    for m in &metrics {
        if m.max_single_wall_area_share > rules.max_single_wall_area_share {
            bad.push(format!(
                "{}: single wall `{}` fills {:.1}% of castle screen area (max {:.1}%)",
                m.camera,
                m.max_single_wall_id,
                m.max_single_wall_area_share * 100.0,
                rules.max_single_wall_area_share * 100.0
            ));
        }
        if m.max_unbroken_facing_curtain_m > p.rules.max_run_m {
            bad.push(format!(
                "{}: camera-facing unbroken curtain {:.1} m exceeds tower spacing {:.1} m",
                m.camera, m.max_unbroken_facing_curtain_m, p.rules.max_run_m
            ));
        }
    }
    let worst_area = metrics.iter().map(|m| m.max_single_wall_area_share).fold(0.0f64, f64::max);
    report.push(
        "silhouette_single_wall_area",
        bad,
        format!("worst single wall {:.1}% of castle screen area (max {:.1}%)", worst_area * 100.0, rules.max_single_wall_area_share * 100.0),
    );

    // 5. Keep dominance & off-centre summit on the skyline.
    let mut bad = Vec::new();
    let mut seen_off_centre = BTreeSet::new();
    for m in &metrics {
        if !m.keep_is_highest {
            bad.push(format!("{}: keep is not the highest silhouette peak", m.camera));
        }
        if let Some(kx) = m.keep_x_frac
            && !(0.45..=0.55).contains(&kx)
        {
            seen_off_centre.insert(m.camera.clone());
        }
    }
    if rules.keep_off_centre && let Some(first) = metrics.first() {
        if first.keep_x_frac.is_none_or(|kx| (0.45..=0.55).contains(&kx)) {
            bad.push(format!(
                "{}: keep summit is dead-centre on the primary view (x_frac={:?}; want off-centre)",
                first.camera, first.keep_x_frac
            ));
        }
    }
    report.push(
        "silhouette_keep_dominance",
        bad,
        format!("keep highest on all {} camera(s), off-centre on {}", metrics.len(), seen_off_centre.len()),
    );

    // 6. Landing anchor visibility across showcase cameras (when anchors are declared).
    if !p.anchors.is_empty() {
        let mut bad = Vec::new();
        for anc in &p.anchors {
            for m in &metrics {
                if !m.landing_anchors_visible.get(&anc.id).copied().unwrap_or(false) {
                    bad.push(format!("{}: landing anchor `{}` is occluded or out of frame", m.camera, anc.id));
                }
            }
        }
        report.push(
            "landing_anchor_visible",
            bad,
            format!("{} landing anchor(s) visible on all {} camera(s)", p.anchors.len(), metrics.len()),
        );
    }

    SilhouetteReport { cameras: metrics }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arch_plan;

    fn sample_layered_plan() -> ArchPlan {
        let v: serde_json::Value = serde_json::from_str(include_str!("../../../examples/arch/rivervale-castle.arch.json")).unwrap();
        let mut p = arch_plan::from_value(v).unwrap();
        arch_plan::resolve(&mut p, &|_, _| 20.0, "flat");
        p
    }

    #[test]
    fn flat_single_wall_box_fails_layered_silhouette_rules() {
        // Construct a minimal 1-ward flat curtain wall facing the camera with no towers/tiers.
        let mut p = sample_layered_plan();
        p.wards.truncate(1);
        p.wards[0].level_m = Some(15.0);
        p.walls = vec![ap::WallRun {
            id: p.wards[0].wall.clone(),
            profile: "outer".into(),
            closed: true,
            points_m: vec![[0.0, 0.0], [50.0, 0.0], [50.0, -30.0], [0.0, -30.0]],
            inside: ap::Side::Left,
            open_edges: vec![],
            hoarding_edges: None,
            gallery_edges: None,
            walk_m: Some(vec![25.0; 4]),
            stairs: vec![],
            access: vec![0.5],
            ground_m: Some(vec![15.0; 4]),
            edge_ground_min_m: Some(vec![15.0; 4]),
        }];
        p.towers.clear();
        p.gates.clear();
        p.buildings.clear();
        let cam = ShowcaseCamera {
            name: "front".into(),
            eye: [25.0, 18.0, 80.0],
            target: [25.0, 20.0, 0.0],
            fov_y_rad: 35.0f64.to_radians(),
            aspect: 16.0 / 9.0,
        };
        let mut r = LintReport::new(&p.id);
        let rep = lint_silhouette(&p, &[cam], &SilhouetteRules::default(), &mut r);
        assert!(!r.pass, "flat single wall must fail silhouette lint");
        let m = &rep.cameras[0];
        assert_eq!(m.visible_tiers, 1);
        assert!(m.max_flat_skyline_share > 0.7, "expected flat skyline, got {}", m.max_flat_skyline_share);
        assert!(m.max_single_wall_area_share > 0.7, "expected single wall dominating, got {}", m.max_single_wall_area_share);
    }

    #[test]
    fn rivervale_v5_passes_layered_silhouette_rules_on_all_four_cameras() {
        let v: serde_json::Value = serde_json::from_str(include_str!("../../../examples/arch/rivervale-castle.arch.json")).unwrap();
        let mut p = arch_plan::from_value(v).unwrap();
        // Sample the retaining-wall ward levels generated by `arch_site::stamps` over the crag base.
        let stamps = crate::arch_site::stamps(&p, &|_, _| 26.0, 5.0).unwrap();
        let plateaus: Vec<(Vec<[f64; 2]>, f64)> = stamps
            .iter()
            .filter_map(|r| r.plateau.as_ref().map(|pl| (pl.polygon_m.clone(), pl.level_m)))
            .collect();
        let stepped = |x: f64, z: f64| -> f64 {
            let mut h = 26.0;
            for (poly, lvl) in &plateaus {
                if crate::arch_lint::point_in(poly, [x, z]) {
                    h = *lvl;
                }
            }
            h
        };
        arch_plan::resolve(&mut p, &stepped, "stepped");
        let rules = p.rules.silhouette.clone().expect("plan carries silhouette rules");
        let cams = vec![
            ShowcaseCamera { name: "concept_castle".into(), eye: [-16.626, 22.557, 138.35], target: [30.207, 40.5, 27.868], fov_y_rad: 32.0f64.to_radians(), aspect: 16.0 / 9.0 },
            ShowcaseCamera { name: "road_approach".into(), eye: [17.94, 17.19, 84.92], target: [50.0, 50.0, -22.0], fov_y_rad: 38.0f64.to_radians(), aspect: 16.0 / 9.0 },
            ShowcaseCamera { name: "aerial_three_quarter".into(), eye: [182.0, 128.0, 82.0], target: [50.0, 52.0, -24.0], fov_y_rad: 40.0f64.to_radians(), aspect: 16.0 / 9.0 },
            ShowcaseCamera { name: "dragon_orbit".into(), eye: [-58.0, 96.0, 62.0], target: [50.0, 56.0, -24.0], fov_y_rad: 40.0f64.to_radians(), aspect: 16.0 / 9.0 },
        ];
        let mut r = LintReport::new(&p.id);
        let rep = lint_silhouette(&p, &cams, &rules, &mut r);
        let failed: Vec<_> = r.checks.iter().filter(|c| c.status == "fail").collect();
        assert!(failed.is_empty(), "silhouette lint failed: {failed:#?}\nmetrics: {rep:#?}");
        assert_eq!(rep.cameras.len(), 4);
    }

    #[test]
    fn s02_landing_anchor_visibility_passes_flat_deck_and_fails_hip_roof() {
        let mut p = arch_plan::from_bytes(include_bytes!("../../../examples/arch/s02-roof-and-landing.arch.json")).unwrap();
        arch_plan::resolve(&mut p, &|_, _| 0.0, "flat");
        let rules = SilhouetteRules::default();
        let cams = vec![
            ShowcaseCamera {
                name: "aerial_three_quarter".into(),
                eye: [120.0, 95.0, 60.0],
                target: [41.0, 29.25, -10.0],
                fov_y_rad: 40.0f64.to_radians(),
                aspect: 16.0 / 9.0,
            },
            ShowcaseCamera {
                name: "horizon_approach".into(),
                eye: [-30.0, 20.0, 90.0],
                target: [41.0, 28.0, -10.0],
                fov_y_rad: 36.0f64.to_radians(),
                aspect: 16.0 / 9.0,
            },
        ];
        let mut r = LintReport::new(&p.id);
        let rep = lint_silhouette(&p, &cams, &rules, &mut r);
        for m in &rep.cameras {
            assert_eq!(
                m.landing_anchors_visible.get("dragon_landing"),
                Some(&true),
                "flat deck anchor hidden on {}",
                m.camera
            );
        }
        assert_eq!(
            r.checks.iter().find(|c| c.rule == "landing_anchor_visible").unwrap().status,
            "pass"
        );

        // Putting a pitched hip roof over the keep must occlude the landing deck from the elevated camera.
        let mut roofed = p.clone();
        let keep = roofed.buildings.iter_mut().find(|b| b.id == "keep").unwrap();
        keep.roof.kind = RoofKind::Hip;
        keep.roof.height_m = 8.0;
        let mut r2 = LintReport::new(&roofed.id);
        let rep2 = lint_silhouette(&roofed, &cams, &rules, &mut r2);
        let aerial = rep2.cameras.iter().find(|c| c.camera == "aerial_three_quarter").unwrap();
        assert_eq!(
            aerial.landing_anchors_visible.get("dragon_landing"),
            Some(&false),
            "hip roof should occlude elevated aerial deck view"
        );
        assert_eq!(
            r2.checks.iter().find(|c| c.rule == "landing_anchor_visible").unwrap().status,
            "fail"
        );
    }
}
