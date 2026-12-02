//! Assemble a compound plan (`rge-compound/0.1`) from building kits (docs/04 §11.3c).
//!
//! Every curtain run, tower, keep annex and building of the plan becomes a kit building with
//! its LOD chain: curtain runs are door-less crenellated blocks split where the stepped
//! wall-walk changes height, buried to the lowest ground of the run; round towers are the kit's
//! tower piece around a hidden core; square towers, the keep, hall, chapel and gatehouse are kit
//! blocks with the plan's roof. Shapes carry object ids `<compound>/<part>` so composition
//! subjects can name the whole compound. Nothing here is specific to one scene.
use crate::kit_buildings::{BuildingLod, Placed, glow_shape, kit_building_with_mode, shape};
use agf_assets::compound::{AnnexKind, BuildingPlan, CompoundPlan, Role, RoofKind, TowerPlan, TowerShape};
use agf_core::mesh::grounding::{base_footprint, footprint_ground, legacy_footprint_ground};
use agf_geom::BuildingAnchor;
use agf_wb_kit::{building_style::BuildingStyle, kit::{BuildingForm, RoofType, TowerForm, TowerRoof}};
use anyhow::Result;
use glam::{Vec2, Vec3};
use serde_json::json;
use std::sync::Arc;

/// Kits per part of the compound.
#[derive(Clone, Debug)]
pub struct CompoundKits {
    pub stone: String,
    pub service: String,
    pub style: BuildingStyle,
    /// Hero modules by plan module name (generated models; replace the kit assembly).
    pub modules: std::collections::BTreeMap<String, Arc<agf_core::mesh::Mesh>>,
    /// One model for the whole compound (far castle), instead of any kit piece.
    pub whole: Option<Arc<agf_core::mesh::Mesh>>,
    /// Cliff dressing rule and its loaded rock models.
    pub cliff: Option<(agf_assets::world::CliffDressing, Vec<Arc<agf_core::mesh::Mesh>>)>,
    /// The road ribbon shape (built by the caller with the ground material).
    pub road: Option<agf_core::Shape>,
    /// The procedural palisade shape (placeholder for a generated palisade module).
    pub palisade: Option<agf_core::Shape>,
    /// Post-and-rail fence beside the lower road.
    pub road_fence: Option<agf_core::Shape>,
    /// Parts left out (`curtain`, `towers`, `buildings`, `palisade`, `timber_gate`, `cliff`,
    /// `road`, `road_fence`): the compound still shapes the ground, and an architecture plan
    /// (`rge-arch-plan`) can build the structure instead.
    pub skip: Vec<String>,
    /// Untextured massing mode: skip kit texel lint and PBR binding.
    pub massing: bool,
}

/// Procedural post-and-rail fence offset `side` metres to one side of `points` (x, y, z), over
/// the first `length` metres: posts every 2.4 m, two rails, seeded sag and lean.
pub fn rail_fence(points: &[[f64; 3]], side: f32, length: f32, uv_scale: f32, ground: &dyn Fn(f32, f32) -> f32, mut material: agf_core::mesh::Material, seed: u64, object: String, slope_placement: bool) -> Option<agf_core::Shape> {
    use agf_core::mesh::{Mesh, Part, Vertex};
    let mut rng = seed | 1;
    let mut next = || {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        (rng >> 11) as f32 / (1u64 << 53) as f32
    };
    // Fence line: the path offset sideways, resampled every 2.4 m.
    let mut posts: Vec<Vec3> = Vec::new();
    let mut acc = 0.0f32;
    let mut carry = 0.0f32;
    for w in points.windows(2) {
        let (a, c) = (Vec2::new(w[0][0] as f32, w[0][2] as f32), Vec2::new(w[1][0] as f32, w[1][2] as f32));
        let len = a.distance(c);
        if len < 1e-3 {
            continue;
        }
        let t = (c - a) / len;
        let n = Vec2::new(-t.y, t.x) * side;
        let mut s = carry;
        while s <= len && acc + s <= length {
            let p = a + t * s + n;
            posts.push(Vec3::new(p.x, ground(p.x, p.y), p.y));
            s += 2.4;
        }
        carry = s - len;
        acc += len;
        if acc > length {
            break;
        }
    }
    if posts.len() < 2 {
        return None;
    }
    let mut v: Vec<Vertex> = Vec::new();
    let mut idx: Vec<u32> = Vec::new();
    // An axis-aligned-ish box between two points with half sizes (w, h) across.
    // Right-handed frame `(x, y, d)` with `x x y = d` so outward CCW winding matches `nrm`.
    let beam = |a: Vec3, b: Vec3, hw: f32, hh: f32, cap_end: bool, v: &mut Vec<Vertex>, idx: &mut Vec<u32>| {
        let d = (b - a).normalize_or(Vec3::Y);
        let up = if d.y.abs() > 0.9 { Vec3::X } else { Vec3::Y };
        let x = if slope_placement { up.cross(d) } else { d.cross(up) }.normalize() * hw;
        let y = if slope_placement { d.cross(x) } else { x.cross(d) }.normalize() * hh;
        let len = a.distance(b);
        let corners = [-x - y, x - y, x + y, -x + y];
        for k in 0..4 {
            let (c0, c1) = (corners[k], corners[(k + 1) % 4]);
            let nrm = (c0 + c1).normalize();
            let tan = if slope_placement { (c1 - c0).normalize() } else { d };
            let base = v.len() as u32;
            for (p, u, vv) in [(a + c0, 0.0, 0.0), (a + c1, 1.0, 0.0), (b + c1, 1.0, len), (b + c0, 0.0, len)] {
                v.push(Vertex {
                    tangent: [tan.x, tan.y, tan.z, 1.0],
                    uv1: [0.0; 2],
                    joints: [0; 4],
                    weights: [1.0, 0.0, 0.0, 0.0],
                    position: p.to_array(),
                    normal: nrm.to_array(),
                    uv: [u * 0.2 * uv_scale, vv * uv_scale],
                });
            }
            idx.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
        }
        if slope_placement && cap_end {
            let tan = x.normalize();
            let base = v.len() as u32;
            for (p, uv) in [
                (b + corners[0], [0.0, 0.0]),
                (b + corners[1], [0.2 * uv_scale, 0.0]),
                (b + corners[2], [0.2 * uv_scale, 0.2 * uv_scale]),
                (b + corners[3], [0.0, 0.2 * uv_scale]),
            ] {
                v.push(Vertex {
                    tangent: [tan.x, tan.y, tan.z, 1.0],
                    uv1: [0.0; 2],
                    joints: [0; 4],
                    weights: [1.0, 0.0, 0.0, 0.0],
                    position: p.to_array(),
                    normal: d.to_array(),
                    uv,
                });
            }
            idx.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
        }
    };
    for (i, p) in posts.iter().enumerate() {
        let lean = Vec3::new(next() - 0.5, 0.0, next() - 0.5) * 0.08;
        beam(*p - Vec3::Y * 0.3, *p + Vec3::Y * 1.15 + lean, 0.07, 0.07, true, &mut v, &mut idx);
        if let Some(q) = posts.get(i + 1) {
            for hgt in [0.5f32, 0.95] {
                let sag = (next() - 0.5) * 0.08;
                beam(*p + Vec3::Y * hgt, *q + Vec3::Y * (hgt + sag), 0.045, 0.06, false, &mut v, &mut idx);
            }
        }
    }
    material.double_sided = false;
    material.metallic = 0.0;
    let mut parts = vec![Part { weather_masks: None, vertices: v, indices: idx, material }];
    let bounds = agf_core::mesh::normalize_positions(&mut parts);
    let mesh = Arc::new(Mesh { rig: None, parts, bounds, ..Default::default() });
    Some(agf_core::Shape {
        placement: agf_core::Placement { mesh: Some(mesh), model: glam::Mat4::IDENTITY, ..Default::default() },
        min: bounds[0],
        max: bounds[1],
        color: [1.0; 4],
        object: Some(object),
        cell: None,
    })
}

/// Procedural log palisade along `points` (x, ground y, z): sharpened 8-sided logs every
/// ~0.34 m, `height` tall with seeded jitter, sunk 0.4 m. Metre UVs times `uv_scale`.
pub fn log_palisade(points: &[[f64; 3]], height: f32, uv_scale: f32, ground: &dyn Fn(f32, f32) -> f32, mut material: agf_core::mesh::Material, seed: u64, object: String) -> Option<agf_core::Shape> {
    use agf_core::mesh::{Mesh, Part, Vertex};
    let mut rng = seed | 1;
    let mut next = || {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        (rng >> 11) as f32 / (1u64 << 53) as f32
    };
    let mut v: Vec<Vertex> = Vec::new();
    let mut idx: Vec<u32> = Vec::new();
    let vert = |p: Vec3, n: Vec3, uv: [f32; 2]| Vertex { tangent: [1.0, 0.0, 0.0, 1.0], uv1: [0.0; 2], joints: [0; 4], weights: [1.0, 0.0, 0.0, 0.0], position: p.to_array(), normal: n.to_array(), uv };
    for w in points.windows(2) {
        let (a, c) = (Vec2::new(w[0][0] as f32, w[0][2] as f32), Vec2::new(w[1][0] as f32, w[1][2] as f32));
        let len = a.distance(c);
        let n = (len / 0.34).floor().max(1.0) as usize;
        for k in 0..n {
            let p = a + (c - a) * ((k as f32 + 0.5) / n as f32);
            let r = 0.13 + next() * 0.05;
            let h = height * (0.88 + next() * 0.24);
            let tip = 0.35 + next() * 0.25;
            let y0 = ground(p.x, p.y) - 0.4;
            let lean = Vec3::new(next() - 0.5, 0.0, next() - 0.5) * 0.06;
            let base = v.len() as u32;
            const S: usize = 8;
            for i in 0..=S {
                let ang = std::f32::consts::TAU * i as f32 / S as f32;
                let (sa, ca) = ang.sin_cos();
                let nrm = Vec3::new(ca, 0.0, sa);
                let u = i as f32 / S as f32 * std::f32::consts::TAU * r * uv_scale;
                v.push(vert(Vec3::new(p.x, y0, p.y) + nrm * r, nrm, [u, 0.0]));
                v.push(vert(Vec3::new(p.x, y0 + h, p.y) + nrm * r + lean * h, nrm, [u, h * uv_scale]));
            }
            let apex = v.len() as u32;
            v.push(vert(Vec3::new(p.x, y0 + h + tip, p.y) + lean * (h + tip), Vec3::Y, [0.5 * uv_scale, (h + tip) * uv_scale]));
            for i in 0..S as u32 {
                let (b0, t0, b1, t1) = (base + 2 * i, base + 2 * i + 1, base + 2 * i + 2, base + 2 * i + 3);
                idx.extend([b0, t0, b1, b1, t0, t1, t0, apex, t1]);
            }
        }
    }
    if v.is_empty() {
        return None;
    }
    material.double_sided = false;
    material.metallic = 0.0;
    let mut parts = vec![Part { weather_masks: None, vertices: v, indices: idx, material }];
    let bounds = agf_core::mesh::normalize_positions(&mut parts);
    let mesh = Arc::new(Mesh { rig: None, parts, bounds, ..Default::default() });
    Some(agf_core::Shape {
        placement: agf_core::Placement { mesh: Some(mesh), model: glam::Mat4::IDENTITY, ..Default::default() },
        min: bounds[0],
        max: bounds[1],
        color: [1.0; 4],
        object: Some(object),
        cell: None,
    })
}

/// A ribbon of `width` metres draped on `ground` along `points` (x, z), lifted 4 cm, with metre
/// UVs scaled by `uv_scale`, as a shape with object id `object`.
pub fn road_ribbon(points: &[[f64; 3]], width: f32, uv_scale: f32, ground: &dyn Fn(f32, f32) -> f32, mut material: agf_core::mesh::Material, object: String) -> Option<agf_core::Shape> {
    use agf_core::mesh::{Mesh, Part, Vertex};
    // Resample every ~1 m so the ribbon follows the ground.
    let mut pts: Vec<Vec2> = Vec::new();
    for w in points.windows(2) {
        let (a, c) = (Vec2::new(w[0][0] as f32, w[0][2] as f32), Vec2::new(w[1][0] as f32, w[1][2] as f32));
        let n = (a.distance(c) / 1.0).ceil().max(1.0) as usize;
        for k in 0..n {
            pts.push(a + (c - a) * (k as f32 / n as f32));
        }
    }
    if let Some(l) = points.last() {
        pts.push(Vec2::new(l[0] as f32, l[2] as f32));
    }
    pts.dedup_by(|a, b| a.distance(*b) < 0.05);
    if pts.len() < 2 {
        return None;
    }
    let mut v = Vec::new();
    let mut idx: Vec<u32> = Vec::new();
    let mut along = 0.0;
    for i in 0..pts.len() {
        // Central difference: the cross-section bisects the corner, so turns do not fold.
        let t = (pts[(i + 1).min(pts.len() - 1)] - pts[i.saturating_sub(1)]).normalize_or(Vec2::X);
        let side = Vec2::new(-t.y, t.x);
        if i > 0 {
            along += pts[i].distance(pts[i - 1]);
        }
        for (s, u) in [(-0.5f32, 0.0f32), (0.5, 1.0)] {
            let p = pts[i] + side * (s * width);
            // Tangent = direction of increasing u (across the road, toward `side`).
            v.push(Vertex {
                tangent: [side.x, 0.0, side.y, 1.0],
                uv1: [0.0; 2],
                joints: [0; 4],
                weights: [1.0, 0.0, 0.0, 0.0],
                position: [p.x, ground(p.x, p.y) + 0.06, p.y],
                normal: [0.0, 1.0, 0.0],
                uv: [u * width * uv_scale, along * uv_scale],
            });
        }
        if i > 0 {
            // Counter-clockwise seen from above: the face normal agrees with the +Y vertex
            // normal (the old order faced down, so double-sided shading flipped it and the road
            // rendered near black).
            let b = (i as u32 - 1) * 2;
            idx.extend([b, b + 1, b + 2, b + 1, b + 3, b + 2]);
        }
    }
    material.double_sided = true;
    // Ground scans are dielectric; the library binding leaves the metal factor at 1.
    material.metallic = 0.0;
    let mut parts = vec![Part { weather_masks: None, vertices: v, indices: idx, material }];
    let bounds = agf_core::mesh::normalize_positions(&mut parts);
    let mesh = Arc::new(Mesh { rig: None, parts, bounds, ..Default::default() });
    Some(agf_core::Shape {
        placement: agf_core::Placement { mesh: Some(mesh), model: glam::Mat4::IDENTITY, ..Default::default() },
        min: bounds[0],
        max: bounds[1],
        color: [1.0; 4],
        object: Some(object),
        cell: None,
    })
}

/// A model shape: `mesh` (positions normalised to its bounds, grounded at y = 0, centred in xz)
/// at `pos` with kit yaw `yaw` and uniform `scale`.
pub fn model_shape(mesh: &Arc<agf_core::mesh::Mesh>, pos: Vec3, yaw: f32, scale: f32, object: String) -> agf_core::Shape {
    let [min, max] = mesh.bounds;
    agf_core::Shape {
        placement: agf_core::Placement {
            mesh: Some(Arc::clone(mesh)),
            model: glam::Mat4::from_translation(pos) * glam::Mat4::from_rotation_y(yaw) * glam::Mat4::from_scale(Vec3::splat(scale)),
            ..Default::default()
        },
        min,
        max,
        color: [1.0; 4],
        object: Some(object),
        cell: None,
    }
}

/// Kit yaw and uniform scale that fit `mesh` to a plan footprint (`fp` along plan axis `a`),
/// long axis on long axis, model +Z facing `face`.
fn fit_model(mesh: &agf_core::mesh::Mesh, fp: [f32; 2], a: f32, face: Vec2, height: Option<f32>) -> (f32, f32) {
    let [min, max] = mesh.bounds;
    let (ex, ez) = ((max[0] - min[0]).max(0.1), (max[2] - min[2]).max(0.1));
    // The plan's height when given (the silhouette hierarchy is in heights), kept within a
    // factor of the footprint fit so the model never swamps or vanishes in its ward.
    let by_area = ((fp[0] * fp[1]) / (ex * ez)).sqrt();
    let scale = height.map_or(by_area, |h| h / (max[1] - min[1]).max(0.1)).clamp(by_area * 0.7, by_area * 1.8).clamp(0.3, 3.0);
    // Model X on plan x: yaw = -a; model Z on plan x: yaw = pi/2 - a.
    let base = if (ex >= ez) == (fp[0] >= fp[1]) { -a } else { std::f32::consts::FRAC_PI_2 - a };
    let z = |y: f32| Vec2::new(y.sin(), y.cos());
    let yaw = if z(base).dot(face) >= 0.0 { base } else { base + std::f32::consts::PI };
    (yaw, scale)
}

fn q(x: f32, step: f32) -> f32 {
    (x / step).round() * step
}

/// Kit yaw (rotation about +Y; local +Z faces `(sin, cos)`) whose local +Z faces `face`.
fn yaw_facing(face: Vec2) -> f32 {
    face.x.atan2(face.y)
}

struct Builder<'a> {
    id: &'a str,
    kits: &'a CompoundKits,
    first: usize,
    out: Placed,
    tris: usize,
}

impl Builder<'_> {
    fn put(&mut self, kit: &str, form: &BuildingForm, seed: u64, pos: Vec3, yaw: f32, part: &str, anchor: Option<[f32; 2]>) -> Result<()> {
        let mut style = self.kits.style.clone();
        style.seed = style.seed.wrapping_add(seed as u32);
        let kb = kit_building_with_mode(kit, form, &style, self.kits.massing)?;
        self.tris += kb.lods[0].parts.iter().map(|p| p.indices.len() / 3).sum::<usize>();
        let id = format!("{}/{part}", self.id);
        let s = shape(&kb, pos, yaw, id.clone());
        let base = self.first + self.out.shapes.len();
        let glow = kb.glow.as_ref().map(|g| (base + 1, Arc::clone(g)));
        let [w, d] = kb.footprint;
        self.out.lods.push(BuildingLod {
            shape: base,
            lods: kb.lods.clone(),
            switch_m: kb.switch_m,
            center: pos + Vec3::Y * 3.0,
            decal_anchors: Arc::clone(&kb.decal_anchors),
            glow,
        });
        let model = s.placement.model;
        self.out.shapes.push(s);
        if let Some(g) = &kb.glow {
            self.out.shapes.push(glow_shape(g, model, &id));
        }
        if let Some(half) = anchor {
            self.out.anchors.push(BuildingAnchor { id, center: [pos.x, pos.z], yaw, half, door_dir: None });
        } else {
            let _ = (w, d);
        }
        Ok(())
    }
}

fn block_form(footprint: [f32; 2], floors: u32, storey: f32, roof: RoofType, pitch: f32, door: bool) -> BuildingForm {
    // Tall blocks (curtains down a cliff) split into storeys the kit accepts.
    let total = floors as f32 * storey;
    let (floors, storey) = if storey > 10.0 { let n = (total / 8.0).ceil(); (n as u32, total / n) } else { (floors, storey) };
    BuildingForm {
        footprint_m: Some([q(footprint[0], 0.25).max(1.0), q(footprint[1], 0.25).max(1.0)]),
        floors: Some(floors.clamp(1, 8)),
        storey_height_m: Some(q(storey, 0.25).max(1.5)),
        plinth_height_m: Some(0.0),
        foundation_depth_m: Some(2.0),
        roof: Some(roof),
        roof_pitch_deg: Some(pitch.clamp(20.0, 70.0)),
        door: Some(door),
        chimney: Some(false),
        towers: Some(Vec::new()),
        bailey: None,
        ..Default::default()
    }
}

fn round_tower_form(r: f32, height: f32, roof: RoofKind, roof_h: f32, foundation: f32) -> BuildingForm {
    let r = q(r, 0.1);
    let h = q(height, 0.25).clamp(2.0, 40.0);
    BuildingForm {
        footprint_m: Some([q(r * 1.3, 0.1), q(r * 1.3, 0.1)]),
        floors: Some(1),
        storey_height_m: Some((h - 1.5).clamp(1.5, 12.0)),
        plinth_height_m: Some(0.0),
        foundation_depth_m: Some(foundation),
        roof: Some(RoofType::Flat),
        door: Some(false),
        window_spacing_m: Some(0.0),
        slits_per_wall: Some(0),
        banners: Some(0),
        buttresses: Some(false),
        chimney: Some(false),
        towers: Some(vec![TowerForm {
            at_m: [0.0, 0.0],
            radius_m: r,
            height_m: h,
            roof: if roof == RoofKind::Crenellated { TowerRoof::Crenellated } else { TowerRoof::Cone },
            cone_ratio: q((roof_h / r).clamp(1.0, 3.5), 0.1),
        }]),
        bailey: None,
        ..Default::default()
    }
}

fn floors_for(h: f32) -> (u32, f32) {
    let n = (h / 4.0).round().max(1.0) as u32;
    (n, h / n as f32)
}

/// Shapes, LODs and scatter anchors for `plan`. `ground` is the world ground (with the plan's
/// stamps), `first` the scene index of the first shape.
pub fn place_compound(plan: &CompoundPlan, kits: &CompoundKits, ground: &dyn Fn(f32, f32) -> f32, first: usize, slope_placement: bool) -> Result<Placed> {
    let mut b = Builder { id: &plan.spec.id, kits, first, out: Placed::default(), tris: 0 };
    let center = Vec2::new(plan.site.center_m[0] as f32, plan.site.center_m[1] as f32);
    if let Some(mesh) = &kits.whole {
        // The whole compound as one model, sized to the outer ward along the ridge.
        let poly = &plan.terraces[0].polygon_m;
        let r = plan.site.ridge_deg.to_radians() as f32;
        let ext = |d: Vec2| {
            let v: Vec<f32> = poly.iter().map(|p| p[0] as f32 * d.x + p[1] as f32 * d.y).collect();
            v.iter().cloned().fold(f32::MIN, f32::max) - v.iter().cloned().fold(f32::MAX, f32::min)
        };
        let fp = [ext(Vec2::new(r.cos(), r.sin())), ext(Vec2::new(-r.sin(), r.cos()))];
        let ap = (plan.site.approach_deg as f32).to_radians();
        let (yaw, scale) = fit_model(mesh, fp, r, Vec2::new(ap.cos(), ap.sin()), None);
        // Seat on the ground under the model's own footprint (lowest point, so no edge hangs in
        // the air; the terrace level the plan uses for kit pieces is not where this mesh's base is).
        let sample = if slope_placement { footprint_ground } else { legacy_footprint_ground };
        let (low, _) = sample(mesh, center.x, center.y, yaw, scale, ground, 0.15);
        let y = module_y(&mut b, mesh, center, yaw, scale, low - 0.5, "whole", ground, slope_placement)?;
        let pos = Vec3::new(center.x, y, center.y);
        b.out.shapes.push(model_shape(mesh, pos, yaw, scale, format!("{}/whole", plan.spec.id)));
        b.out.anchors.push(BuildingAnchor { id: format!("{}/whole", plan.spec.id), center: [center.x, center.y], yaw, half: [fp[0] * 0.5, fp[1] * 0.5], door_dir: None });
        b.out.stats.push(json!({"compound": plan.spec.id, "whole_model": true, "scale": scale}));
        return Ok(b.out);
    }
    let tower_r = |id: &str| plan.towers.iter().find(|t| t.id == id).map_or(1.5, |t| t.radius_m as f32);

    let skip = |part: &str| kits.skip.iter().any(|s| s == part);
    // Curtain runs.
    for (wi, w) in plan.walls.iter().enumerate().filter(|_| !skip("curtain")) {
        let a = Vec2::new(w.points[0][0] as f32, w.points[0][2] as f32);
        let z = w.points.last().unwrap();
        let c = Vec2::new(z[0] as f32, z[2] as f32);
        let len = a.distance(c);
        if len < 0.5 {
            continue;
        }
        let dir = (c - a) / len;
        let mut out_n = Vec2::new(dir.y, -dir.x);
        if out_n.dot((a + c) * 0.5 - center) < 0.0 {
            out_n = -out_n;
        }
        let yaw = yaw_facing(out_n);
        // Trim into the towers at both ends.
        let (s0, s1) = (tower_r(&w.from_tower) * 0.6, len - tower_r(&w.to_tower) * 0.6);
        let gate = w.gate_at.map(|g| g as f32 * len);
        let is_outer = plan.terraces.first().is_some_and(|t| t.ward == w.ward);
        let n = w.points.len();
        let s_of = |k: usize| len * k as f32 / (n - 1) as f32;
        // Runs of equal wall-walk height.
        let mut k = 0;
        let mut run = 0;
        while k < n - 1 {
            let mut j = k + 1;
            while j < n - 1 && (w.top_m[j] - w.top_m[k]).abs() < 1e-6 {
                j += 1;
            }
            let (r0, r1) = (s_of(k).max(s0), s_of(j).min(s1));
            let top = w.top_m[k] as f32;
            // Leave the gate span to the gatehouse (outer) or a gate block (inner).
            let mut spans = vec![(r0, r1)];
            if let Some(g) = gate {
                let half = if is_outer { 4.0 } else { 2.6 };
                spans = spans
                    .into_iter()
                    .flat_map(|(x0, x1)| {
                        let mut v = Vec::new();
                        if x0 < g - half {
                            v.push((x0, x1.min(g - half)));
                        }
                        if x1 > g + half {
                            v.push(((g + half).max(x0), x1));
                        }
                        v
                    })
                    .collect();
            }
            for (x0, x1) in spans {
                if x1 - x0 < 0.8 {
                    continue;
                }
                let mid = a + dir * ((x0 + x1) * 0.5);
                let low = (0..=8)
                    .map(|i| {
                        let p = a + dir * (x0 + (x1 - x0) * i as f32 / 8.0);
                        ground(p.x, p.y)
                    })
                    .fold(f32::INFINITY, f32::min);
                let base = low - 0.3;
                let h = (top - base - 1.1).max(1.5);
                let form = BuildingForm {
                    slits_per_wall: Some(if x1 - x0 > 6.0 { 1 } else { 0 }),
                    window_spacing_m: Some(0.0),
                    banners: Some(0),
                    buttresses: Some(false),
                    ..block_form([x1 - x0 + 0.3, w.thickness_m as f32], 1, h, RoofType::Flat, 45.0, false)
                };
                b.put(&kits.stone, &form, (wi % 3) as u64, Vec3::new(mid.x, base, mid.y), yaw, &format!("{}-{run}", w.id), Some([(x1 - x0) * 0.5, w.thickness_m as f32 * 0.5]))?;
                run += 1;
            }
            k = j;
        }
        // Inner gate block (the gatehouse building stands on the outer gate).
        if let Some(g) = gate.filter(|_| !is_outer) {
            let p = a + dir * g;
            let base = ground(p.x, p.y) - 0.3;
            let top = w.top_m[((g / len) * (n - 1) as f32).round() as usize] as f32;
            let form = BuildingForm { slits_per_wall: Some(0), window_spacing_m: Some(0.0), banners: Some(1), buttresses: Some(false), ..block_form([5.4, w.thickness_m as f32 + 0.6], 1, (top - base - 1.1).max(4.0), RoofType::Flat, 45.0, true) };
            b.put(&kits.stone, &form, 7, Vec3::new(p.x, base, p.y), yaw, &format!("{}-gate", w.id), Some([2.7, 1.0]))?;
        }
    }

    // Towers.
    for (ti, t) in plan.towers.iter().enumerate().filter(|_| !skip("towers")) {
        place_tower(&mut b, t, center, ti as u64, ground, slope_placement)?;
    }

    // Outworks: the timber gate on the approach road as a module, when one is mapped.
    if let (Some(g), Some(mesh), false) = (plan.timber_gate, kits.modules.get("timber_gate"), skip("timber_gate")) {
        let p = Vec2::new(g[0] as f32, g[2] as f32);
        let ap = (plan.site.approach_deg as f32).to_radians();
        let out = Vec2::new(ap.cos(), ap.sin());
        // Gate span across the road: plan axis perpendicular to the approach.
        let span = (plan.spec.outworks.as_ref().map_or(3.2, |o| o.palisade_height_m) as f32 * 4.0).max(10.0);
        let (yaw, scale) = fit_model(mesh, [span, 4.0], ap + std::f32::consts::FRAC_PI_2, out, Some(plan.spec.outworks.as_ref().map_or(7.0, |o| o.palisade_height_m * 2.2) as f32));
        let y = module_y(&mut b, mesh, p, yaw, scale, ground(p.x, p.y) - 0.3, "timber-gate", ground, slope_placement)?;
        b.out.shapes.push(model_shape(mesh, Vec3::new(p.x, y, p.y), yaw, scale, format!("{}/timber-gate", plan.spec.id)));
        b.out.anchors.push(BuildingAnchor { id: format!("{}/timber-gate", plan.spec.id), center: [p.x, p.y], yaw, half: [span * 0.5, 2.5], door_dir: None });
    }

    // Palisade from generated modules (`modules.palisade_segment`, optional
    // `modules.palisade_gate_post`): overlapping segments following the plan's palisade line,
    // the gap at the timber gate flanked by the posts.
    if let (Some(seg), false) = (kits.modules.get("palisade_segment"), skip("palisade")) {
        place_palisade_modules(&mut b, plan, seg, kits.modules.get("palisade_gate_post"), ground, slope_placement);
    }

    // Cliff dressing: rock models along the cliff-side outer curtain, sunk below its base.
    if let (Some((cd, rocks)), false) = (&kits.cliff, skip("cliff")) {
        let cliff_dir = {
            let r = (plan.site.ridge_deg as f32).to_radians();
            Vec2::new(-r.sin(), r.cos()) * plan.site.cliff_side as f32
        };
        let mut rng = cd.seed.wrapping_add(plan.spec.seed) | 1;
        let mut next = || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            (rng >> 11) as f32 / (1u64 << 53) as f32
        };
        let outer = &plan.terraces[0].ward;
        let mut k = 0;
        for w in plan.walls.iter().filter(|w| &w.ward == outer) {
            let a = Vec2::new(w.points[0][0] as f32, w.points[0][2] as f32);
            let z = w.points.last().unwrap();
            let c = Vec2::new(z[0] as f32, z[2] as f32);
            let len = a.distance(c);
            if len < 1.0 {
                continue;
            }
            let dir = (c - a) / len;
            let mut n = Vec2::new(dir.y, -dir.x);
            if n.dot((a + c) * 0.5 - center) < 0.0 {
                n = -n;
            }
            if n.dot(cliff_dir) < cd.min_facing as f32 {
                continue;
            }
            let count = (len / cd.spacing_m as f32).ceil().max(1.0) as usize;
            for i in 0..count {
                let s = (i as f32 + 0.5 + (next() - 0.5) * 0.6) / count as f32;
                let p = a + (c - a) * s + n * (cd.offset_m as f32 + next() * 1.5);
                let mesh = &rocks[(next() * rocks.len() as f32) as usize % rocks.len()];
                let scale = cd.scale[0] as f32 + (cd.scale[1] - cd.scale[0]) as f32 * next();
                // The rock's top sits `sink_m` below the curtain's ground line: its face hangs
                // down the cliff under the wall instead of standing in front of it.
                let [lo, hi] = mesh.bounds;
                let y = ground(p.x, p.y) - cd.sink_m as f32 - (hi[1] - lo[1]) * scale;
                b.out.shapes.push(model_shape(mesh, Vec3::new(p.x, y, p.y), next() * std::f32::consts::TAU, scale, format!("{}/cliff-rock#{k}", plan.spec.id)));
                k += 1;
            }
        }
    }
    // Slope rule: rocks over the steep faces of the compound's ground.
    if let Some((cd, rocks)) = &kits.cliff
        && let Some(sr) = &cd.slope
        && !skip("cliff")
    {
        place_slope_rocks(&mut b, plan, cd, sr, rocks, ground);
    }
    // Road surface: the plan road as a draped ribbon.
    if let (Some(road), false) = (&kits.road, skip("road")) {
        b.out.shapes.push(road.clone());
    }
    if let (Some(p), false) = (&kits.palisade, skip("palisade")) {
        b.out.shapes.push(p.clone());
    }
    if let (Some(f), false) = (&kits.road_fence, skip("road_fence")) {
        b.out.shapes.push(f.clone());
    }

    // Buildings and their annexes.
    for (bi, bp) in plan.buildings.iter().enumerate().filter(|_| !skip("buildings")) {
        place_building(&mut b, plan, bp, center, bi as u64, ground, slope_placement)?;
    }
    b.out.stats.push(json!({
        "compound": plan.spec.id,
        "pieces": b.out.lods.len(),
        "triangles_lod0": b.tris,
    }));
    Ok(b.out)
}

// Bypass even the model-bounds add/subtract on the legacy route to preserve exact floats.
#[allow(clippy::too_many_arguments)]
fn module_y(b: &mut Builder, mesh: &agf_core::mesh::Mesh, at: Vec2, yaw: f32, scale: f32, y: f32, part: &str, ground: &dyn Fn(f32, f32) -> f32, slope_placement: bool) -> Result<f32> {
    if !slope_placement {
        return Ok(y);
    }
    let offset = mesh.bounds[0][1] * scale;
    Ok(seat_module(b, mesh, at.x, at.y, yaw, scale, y + offset, part, ground)? - offset)
}

/// Uphill ground may cover a hero module's base by this much before the module is raised.
const BURY_ALLOW_M: f32 = 4.5;
/// A footing is built when the downhill ground drops more than this below the module's base.
const FOOTING_MIN_M: f32 = 0.2;

/// Seat a hero module (generated model) on the ground under its base ring
/// ([`base_footprint`]): the plan's `base` is kept unless the uphill ground
/// would bury it by more than [`BURY_ALLOW_M`] (then the module rises), and where the downhill
/// ground falls away a masonry footing `<part>/footing` (stone kit block, no openings) is built
/// from below the lowest ground up into the module, so nothing hangs in the air on a cliff edge
/// or a slope. Returns the (possibly raised) base. The grounding lint reads the footing.
#[allow(clippy::too_many_arguments)]
fn seat_module(b: &mut Builder, mesh: &agf_core::mesh::Mesh, x: f32, z: f32, yaw: f32, scale: f32, base: f32, part: &str, ground: &dyn Fn(f32, f32) -> f32) -> Result<f32> {
    let (gmin, gmax) = footprint_ground(mesh, x, z, yaw, scale, ground, 0.0);
    let base = base.max(gmax - BURY_ALLOW_M);
    if base - gmin > FOOTING_MIN_M {
        let pts = base_footprint(mesh);
        let (mut x0, mut x1, mut z0, mut z1) = (f32::INFINITY, f32::NEG_INFINITY, f32::INFINITY, f32::NEG_INFINITY);
        for p in &pts {
            x0 = x0.min(p[0]);
            x1 = x1.max(p[0]);
            z0 = z0.min(p[1]);
            z1 = z1.max(p[1]);
        }
        let (cu, cv) = ((x0 + x1) * 0.5 * scale, (z0 + z1) * 0.5 * scale);
        let (s, c) = yaw.sin_cos();
        let (wx, wz) = (x + cu * c + cv * s, z - cu * s + cv * c);
        let fp = [((x1 - x0) * scale * 0.9).clamp(1.0, 200.0), ((z1 - z0) * scale * 0.9).clamp(1.0, 200.0)];
        let foot = gmin - 0.5;
        // Parapet (~1.1 m) of the flat top ends just above the module's base, inside the module.
        let h = (base - foot - 0.8).max(1.5);
        let form = BuildingForm {
            slits_per_wall: Some(0),
            window_spacing_m: Some(0.0),
            banners: Some(0),
            buttresses: Some(false),
            ..block_form(fp, 1, h, RoofType::Flat, 45.0, false)
        };
        let stone = b.kits.stone.clone();
        b.put(&stone, &form, 11, Vec3::new(wx, foot, wz), yaw, &format!("{part}/footing"), None)?;
    }
    Ok(base)
}

fn place_palisade_modules(b: &mut Builder, plan: &CompoundPlan, seg: &Arc<agf_core::mesh::Mesh>, post: Option<&Arc<agf_core::mesh::Mesh>>, ground: &dyn Fn(f32, f32) -> f32, slope_placement: bool) {
    let line: Vec<Vec2> = plan.palisade.iter().map(|p| Vec2::new(p[0] as f32, p[2] as f32)).collect();
    if line.len() < 2 {
        return;
    }
    let height = plan.spec.outworks.as_ref().map_or(3.2, |o| o.palisade_height_m) as f32;
    let sink = 0.4;
    let [lo, hi] = seg.bounds;
    // Long axis of the segment model (X or Z) runs along the line.
    let along_z = (hi[2] - lo[2]) >= (hi[0] - lo[0]);
    let scale = (height + sink) / (hi[1] - lo[1]).max(0.1);
    let len = if along_z { hi[2] - lo[2] } else { hi[0] - lo[0] } * scale;
    let overlap = (len * 0.08).max(0.3);
    let step = (len - overlap).max(0.5);
    // Timber gate gap: the span the gate module takes, plus room for the posts.
    let gate = plan.timber_gate.map(|g| Vec2::new(g[0] as f32, g[2] as f32));
    let gate_half = (height * 4.0).max(10.0) * 0.5;
    let post_r = post.map_or(0.0, |m| 0.5 * (m.bounds[1][0] - m.bounds[0][0]).max(m.bounds[1][2] - m.bounds[0][2]) * (height * 2.4 / (m.bounds[1][1] - m.bounds[0][1]).max(0.1)));
    let gap = gate_half + post_r * 2.0;
    // Arc-length walk.
    let mut cum = vec![0.0f32];
    for w in line.windows(2) {
        cum.push(cum.last().unwrap() + w[0].distance(w[1]));
    }
    let total = *cum.last().unwrap();
    let at = |s: f32| -> (Vec2, Vec2) {
        let s = s.clamp(0.0, total);
        let i = cum.windows(2).position(|c| s <= c[1]).unwrap_or(line.len() - 2);
        let t = (s - cum[i]) / (cum[i + 1] - cum[i]).max(1e-6);
        (line[i] + (line[i + 1] - line[i]) * t, (line[i + 1] - line[i]).normalize_or(Vec2::X))
    };
    let mut k = 0;
    let mut skipped = 0;
    let mut s = len * 0.5;
    while s < total + len * 0.25 {
        let (p, dir) = at(s);
        s += step;
        if gate.is_some_and(|g| g.distance(p) < gap + len * 0.5 - overlap) {
            continue;
        }
        // Model long axis onto `dir`: +Z long -> face = dir; +X long -> face = dir rotated 90.
        let yaw = if along_z { yaw_facing(dir) } else { yaw_facing(Vec2::new(-dir.y, dir.x)) };
        let y = if slope_placement {
            // A step taller than three quarters of the segment is its own barrier.
            let (amin, amax) = [-0.5f32, -0.25, 0.0, 0.25, 0.5].iter().map(|t| {
                let q = p + dir * (len * t);
                ground(q.x, q.y)
            }).fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), g| (a.min(g), b.max(g)));
            if amax - amin > height * 0.75 {
                skipped += 1;
                continue;
            }
            let (fmin, _) = footprint_ground(seg, p.x, p.y, yaw, scale, ground, 0.0);
            fmin.min(amin) - sink - lo[1] * scale
        } else {
            // Legacy modules sample only the segment's ends and centre, not its bracing.
            let gmin = [-0.45f32, 0.0, 0.45].iter().map(|t| { let q = p + dir * (len * t); ground(q.x, q.y) }).fold(f32::INFINITY, f32::min);
            gmin - sink
        };
        b.out.shapes.push(model_shape(seg, Vec3::new(p.x, y, p.y), yaw, scale, format!("{}/palisade#{k}", plan.spec.id)));
        k += 1;
    }
    let mut posts = 0;
    if let (Some(post), Some(g)) = (post, gate) {
        let ap = (plan.site.approach_deg as f32).to_radians();
        let out = Vec2::new(ap.cos(), ap.sin());
        let side = Vec2::new(-out.y, out.x);
        let ps = height * 2.4 / (post.bounds[1][1] - post.bounds[0][1]).max(0.1);
        for sgn in [-1.0f32, 1.0] {
            let p = g + side * sgn * (gate_half + post_r);
            let yaw = yaw_facing(out);
            let y = if slope_placement {
                let (gmin, _) = footprint_ground(post, p.x, p.y, yaw, ps, ground, 0.0);
                gmin - sink - post.bounds[0][1] * ps
            } else {
                let (gmin, _) = legacy_footprint_ground(post, p.x, p.y, yaw, ps, ground, 0.3);
                gmin - sink
            };
            b.out.shapes.push(model_shape(post, Vec3::new(p.x, y, p.y), yaw, ps, format!("{}/palisade-post#{posts}", plan.spec.id)));
            posts += 1;
        }
    }
    let mut stats = json!({"compound": plan.spec.id, "palisade_segments": k, "palisade_posts": posts, "segment_length_m": len, "overlap_m": overlap});
    if slope_placement {
        stats["palisade_segments_skipped_steep"] = json!(skipped);
    }
    b.out.stats.push(stats);
}

fn place_slope_rocks(b: &mut Builder, plan: &CompoundPlan, cd: &agf_assets::world::CliffDressing, sr: &agf_assets::world::SlopeDressing, rocks: &[Arc<agf_core::mesh::Mesh>], ground: &dyn Fn(f32, f32) -> f32) {
    let region = sr.region_m.unwrap_or_else(|| {
        plan.relief.iter().map(|r| r.bounds()).fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |a, r| [a[0].min(r[0]), a[1].min(r[1]), a[2].max(r[2]), a[3].max(r[3])])
    });
    let mut rng = cd.seed.wrapping_add(plan.spec.seed).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut next = || {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        (rng >> 11) as f32 / (1u64 << 53) as f32
    };
    let outer = plan.terraces.first().map(|t| t.polygon_m.clone()).unwrap_or_default();
    let road: Vec<Vec2> = plan.road.iter().map(|p| Vec2::new(p[0] as f32, p[2] as f32)).collect();
    let road_dist = |p: Vec2| {
        road.windows(2)
            .map(|w| {
                let d = w[1] - w[0];
                let t = ((p - w[0]).dot(d) / d.length_squared().max(1e-6)).clamp(0.0, 1.0);
                p.distance(w[0] + d * t)
            })
            .fold(f32::MAX, f32::min)
    };
    let (lo, hi) = (sr.slope_deg[0].to_radians().tan() as f32, sr.slope_deg[1].min(89.0).to_radians().tan() as f32);
    let step = sr.spacing_m as f32;
    let mut k = 0usize;
    let mut z = region[1] as f32;
    while z <= region[3] as f32 {
        let mut x = region[0] as f32;
        while x <= region[2] as f32 {
            let p = Vec2::new(x + (next() - 0.5) * step * 0.7, z + (next() - 0.5) * step * 0.7);
            x += step;
            let g = |q: Vec2| ground(q.x, q.y);
            let grad = Vec2::new(g(p + Vec2::X) - g(p - Vec2::X), g(p + Vec2::Y) - g(p - Vec2::Y)) * 0.5;
            let s = grad.length();
            let pick = next();
            let hgt = sr.height_m[0] as f32 + (sr.height_m[1] - sr.height_m[0]) as f32 * next();
            let jit = (next() - 0.5) * 2.0 * (sr.yaw_jitter_deg as f32).to_radians();
            if s < lo || s > hi || g(p) < sr.min_ground_m as f32 {
                continue;
            }
            let pd = [p.x as f64, p.y as f64];
            if !outer.is_empty() && (agf_assets::compound::inside(&outer, pd) || outer.iter().any(|q| ((q[0] - pd[0]).powi(2) + (q[1] - pd[1]).powi(2)).sqrt() < sr.ward_margin_m)) {
                continue;
            }
            if road.len() > 1 && road_dist(p) < sr.road_clear_m as f32 {
                continue;
            }
            // Fall line (downhill, horizontal).
            let fall = -grad / s;
            if let Some(t) = sr.face_toward_m {
                let to = (Vec2::new(t[0] as f32, t[1] as f32) - p).normalize_or_zero();
                if fall.dot(to) < sr.min_facing as f32 {
                    continue;
                }
            }
            let mesh = &rocks[(pick * rocks.len() as f32) as usize % rocks.len()];
            let [mlo, mhi] = mesh.bounds;
            let scale = hgt / (mhi[1] - mlo[1]).max(0.1);
            let depth = (mhi[2] - mlo[2]).max(mhi[0] - mlo[0]) * scale;
            let c = p + fall * sr.proud_m as f32;
            // Seat on the lowest ground under the rock's downhill half so it never floats.
            let base = (0..=4).map(|i| g(c + fall * (depth * 0.5 * i as f32 / 4.0))).fold(f32::INFINITY, f32::min);
            let yaw = yaw_facing(fall) + jit;
            b.out.shapes.push(model_shape(mesh, Vec3::new(c.x, base - sr.sink_m as f32, c.y), yaw, scale, format!("{}/cliff-rock#s{k}", plan.spec.id)));
            k += 1;
        }
        z += step;
    }
    b.out.stats.push(json!({"compound": plan.spec.id, "slope_rocks": k}));
}

fn place_tower(b: &mut Builder, t: &TowerPlan, center: Vec2, seed: u64, ground: &dyn Fn(f32, f32) -> f32, slope_placement: bool) -> Result<()> {
    let at = Vec2::new(t.at_m[0] as f32, t.at_m[1] as f32);
    let face = (at - center).normalize_or(Vec2::Y);
    let base = t.base_m as f32 - 0.4;
    let h = t.wall_top_m as f32 - base;
    let module = match t.shape {
        TowerShape::Round => "round_tower",
        TowerShape::Square => "square_tower",
    };
    if let Some(mesh) = b.kits.modules.get(module).cloned() {
        // Generated tower: scaled to the plan's top (roof included), radius kept near the plan.
        let [min, max] = mesh.bounds;
        let target = (t.top_m as f32 - base).max(4.0);
        let by_h = target / (max[1] - min[1]).max(0.1);
        let by_r = (t.radius_m as f32 * 2.0) / (max[0] - min[0]).max(max[2] - min[2]).max(0.1);
        let scale = by_h.clamp(by_r * 0.7, by_r * 1.8);
        let id = format!("{}/{}", b.id, t.id);
        let yaw = yaw_facing(face);
        let y = module_y(b, &mesh, at, yaw, scale, base - 0.6, &t.id, ground, slope_placement)?;
        b.out.shapes.push(model_shape(&mesh, Vec3::new(at.x, y, at.y), yaw, scale, id.clone()));
        b.tris += mesh.parts.iter().map(|p| p.indices.len() / 3).sum::<usize>();
        b.out.anchors.push(BuildingAnchor { id, center: [at.x, at.y], yaw: 0.0, half: [t.radius_m as f32; 2], door_dir: None });
        return Ok(());
    }
    match t.shape {
        TowerShape::Round => {
            let form = round_tower_form(t.radius_m as f32, h, t.roof, t.roof_height_m as f32, 2.5);
            b.put(&b.kits.stone.clone(), &form, seed % 4, Vec3::new(at.x, base, at.y), yaw_facing(face), &t.id, Some([t.radius_m as f32; 2]))
        }
        TowerShape::Square => {
            let side = t.radius_m as f32 * 2.0;
            let (floors, storey) = floors_for((h - if t.roof == RoofKind::Crenellated { 1.1 } else { 0.0 }).max(3.0));
            let (roof, pitch) = match t.roof {
                RoofKind::Crenellated => (RoofType::Flat, 45.0),
                _ => (RoofType::Pyramid, (t.roof_height_m as f32 / (side * 0.5)).atan().to_degrees()),
            };
            let form = BuildingForm {
                slits_per_wall: Some(1),
                window_spacing_m: Some(0.0),
                banners: Some(0),
                buttresses: Some(false),
                eave_overhang_m: Some(0.25),
                ..block_form([side, side], floors, storey, roof, pitch, false)
            };
            b.put(&b.kits.stone.clone(), &form, seed % 4, Vec3::new(at.x, base, at.y), yaw_facing(face), &t.id, Some([side * 0.5; 2]))
        }
    }
}

fn place_building(b: &mut Builder, plan: &CompoundPlan, bp: &BuildingPlan, center: Vec2, seed: u64, ground: &dyn Fn(f32, f32) -> f32, slope_placement: bool) -> Result<()> {
    let at = Vec2::new(bp.at_m[0] as f32, bp.at_m[1] as f32);
    let a = (bp.yaw_deg as f32).to_radians();
    // Plan local axes: x = (cos a, sin a); kit local +Z must be plan local y = (-sin a, cos a).
    let mut ay = Vec2::new(-a.sin(), a.cos());
    let fp = [bp.footprint_m[0] as f32, bp.footprint_m[1] as f32];
    let base = bp.base_m as f32 - 0.3;
    let eave_h = bp.eave_m as f32 - base;
    let roof_h = (bp.top_m - bp.eave_m) as f32;
    let span = fp[0].min(fp[1]) * 0.5;
    let pitch = (roof_h / span.max(0.1)).atan().to_degrees();
    let half = Some([fp[0] * 0.5, fp[1] * 0.5]);
    // Hero module: the generated model replaces the kit assembly (and its annexes, which the
    // module carries itself).
    if let Some(mesh) = bp.module.as_ref().and_then(|m| b.kits.modules.get(m)).cloned() {
        let face = if bp.role == Role::Gatehouse { (at - center).normalize_or(Vec2::Y) } else { (center - at).normalize_or(Vec2::Y) };
        let (yaw, scale) = fit_model(&mesh, fp, a, face, Some((bp.top_m - bp.base_m) as f32));
        let id = format!("{}/{}", b.id, bp.id);
        let y = module_y(b, &mesh, at, yaw, scale, base - 0.4, &bp.id, ground, slope_placement)?;
        b.out.shapes.push(model_shape(&mesh, Vec3::new(at.x, y, at.y), yaw, scale, id.clone()));
        b.tris += mesh.parts.iter().map(|p| p.indices.len() / 3).sum::<usize>();
        b.out.anchors.push(BuildingAnchor { id, center: [at.x, at.y], yaw, half: [fp[0] * 0.5, fp[1] * 0.5], door_dir: None });
        return Ok(());
    }
    match bp.role {
        Role::Gatehouse => {
            // Gate (+Z) faces out of the compound, toward the approach.
            if ay.dot(at - center) < 0.0 {
                ay = -ay;
            }
            let (floors, storey) = floors_for((eave_h - 1.1).max(4.0));
            let r = (fp[1] * 0.36).clamp(1.6, 2.6);
            let form = BuildingForm {
                banners: Some(2),
                slits_per_wall: Some(1),
                window_spacing_m: Some(0.0),
                buttresses: Some(false),
                towers: Some(vec![
                    TowerForm { at_m: [-fp[0] * 0.5, fp[1] * 0.25], radius_m: r, height_m: q(eave_h + 2.0, 0.25), roof: TowerRoof::Cone, cone_ratio: 2.4 },
                    TowerForm { at_m: [fp[0] * 0.5, fp[1] * 0.25], radius_m: r, height_m: q(eave_h + 3.5, 0.25), roof: TowerRoof::Cone, cone_ratio: 2.2 },
                ]),
                ..block_form(fp, floors, storey, RoofType::Flat, 45.0, true)
            };
            b.put(&b.kits.stone.clone(), &form, seed, Vec3::new(at.x, base, at.y), yaw_facing(ay), &bp.id, half)?;
        }
        Role::Service | Role::Dwelling => {
            let (floors, storey) = floors_for(eave_h.max(2.6));
            let form = BuildingForm {
                footprint_m: Some([q(fp[0], 0.25), q(fp[1], 0.25)]),
                floors: Some(floors.min(2)),
                storey_height_m: Some(q(storey.min(3.2), 0.25)),
                roof: Some(RoofType::Gable),
                roof_pitch_deg: Some(pitch.clamp(35.0, 60.0)),
                ..Default::default()
            };
            b.put(&b.kits.service.clone(), &form, seed, Vec3::new(at.x, base, at.y), yaw_facing(ay), &bp.id, half)?;
        }
        _ => {
            let keep = bp.role == Role::Keep;
            let (floors, storey) = floors_for(eave_h.max(3.0));
            let roof = match bp.roof {
                RoofKind::Gable => RoofType::Gable,
                RoofKind::Hip => RoofType::Hip,
                RoofKind::Pyramidal | RoofKind::Conical => RoofType::Pyramid,
                RoofKind::Crenellated => RoofType::Flat,
            };
            let form = BuildingForm {
                banners: Some(if keep { 2 } else { 0 }),
                slits_per_wall: Some(if keep { 2 } else { 0 }),
                window_spacing_m: Some(if keep { 4.5 } else { 3.2 }),
                buttresses: Some(true),
                eave_overhang_m: Some(0.35),
                ..block_form(fp, floors, storey, roof, pitch, !keep)
            };
            b.put(&b.kits.stone.clone(), &form, seed, Vec3::new(at.x, base, at.y), yaw_facing(ay), &bp.id, half)?;
        }
    }
    for (k, an) in bp.annexes.iter().enumerate() {
        let p = Vec2::new(an.at_m[0] as f32, an.at_m[1] as f32);
        let part = format!("{}/{}{k}", bp.id, match an.kind {
            AnnexKind::StairTurret => "stair",
            AnnexKind::Bartizan => "bartizan",
            AnnexKind::Forebuilding => "forebuilding",
        });
        let face = (p - at).normalize_or(Vec2::Y);
        match (an.kind, an.radius_m, an.footprint_m) {
            (AnnexKind::Forebuilding, _, Some(f)) => {
                let fa = (an.yaw_deg as f32).to_radians();
                let fy = Vec2::new(-fa.sin(), fa.cos());
                let fbase = an.base_m as f32 - 0.3;
                let h = an.wall_top_m as f32 - fbase;
                let (floors, storey) = floors_for(h.max(3.0));
                let fpitch = ((an.top_m - an.wall_top_m) as f32 / (f[1] as f32 * 0.5)).atan().to_degrees();
                let form = BuildingForm { banners: Some(0), slits_per_wall: Some(1), window_spacing_m: Some(3.0), buttresses: Some(false), ..block_form([f[0] as f32, f[1] as f32], floors, storey, RoofType::Gable, fpitch, true) };
                b.put(&b.kits.stone.clone(), &form, seed + 11, Vec3::new(p.x, fbase, p.y), yaw_facing(if fy.dot(p - at) < 0.0 { -fy } else { fy }), &part, None)?;
            }
            (_, Some(r), _) => {
                // Bartizans are corbelled high on the wall: no foundation below their base.
                let corbelled = an.kind == AnnexKind::Bartizan;
                let abase = an.base_m as f32 - if corbelled { 0.0 } else { 0.3 };
                let form = round_tower_form(r as f32, an.wall_top_m as f32 - abase, an.roof, (an.top_m - an.wall_top_m) as f32, if corbelled { 0.0 } else { 2.0 });
                b.put(&b.kits.stone.clone(), &form, seed + 13, Vec3::new(p.x, abase, p.y), yaw_facing(face), &part, None)?;
            }
            _ => {}
        }
    }
    let _ = plan;
    Ok(())
}

#[cfg(test)]
mod ribbon_tests {
    use super::*;

    #[test]
    fn road_ribbon_faces_up_and_tangent_follows_u() {
        let pts = [[0.0, 0.0, 0.0], [10.0, 0.0, 3.0], [18.0, 0.0, 10.0]];
        let s = road_ribbon(&pts, 3.0, 0.5, &|_, _| 2.0, Default::default(), "r".into()).unwrap();
        let mesh = s.placement.mesh.unwrap();
        let p = &mesh.parts[0];
        let pos = |i: u32| Vec3::from(p.vertices[i as usize].position);
        for t in p.indices.chunks(3) {
            let n = (pos(t[1]) - pos(t[0])).cross(pos(t[2]) - pos(t[0]));
            assert!(n.y > 0.0, "triangle faces down: {n:?}");
        }
        // u grows from the first to the second vertex of a cross-section; the tangent points the same way.
        let (a, b) = (&p.vertices[0], &p.vertices[1]);
        let du = Vec3::from(b.position) - Vec3::from(a.position);
        assert!(du.dot(Vec3::new(a.tangent[0], a.tangent[1], a.tangent[2])) > 0.0);
        assert!(b.uv[0] > a.uv[0]);
    }

    #[test]
    fn rail_fence_faces_outward_and_has_valid_tangents() {
        let pts = [[0.0, 0.0, 0.0], [8.0, 0.0, 0.0]];
        let s = rail_fence(&pts, -2.0, 8.0, 1.0, &|_, _| 1.0, Default::default(), 7, "f".into(), true).unwrap();
        let mesh = s.placement.mesh.unwrap();
        let p = &mesh.parts[0];
        let [lo, hi] = mesh.bounds;
        let world_pos = |i: u32| {
            let q = p.vertices[i as usize].position;
            Vec3::new(lo[0] + q[0] * (hi[0] - lo[0]), lo[1] + q[1] * (hi[1] - lo[1]), lo[2] + q[2] * (hi[2] - lo[2]))
        };
        assert!(!p.indices.is_empty());
        for t in p.indices.chunks(3) {
            let (v0, v1, v2) = (world_pos(t[0]), world_pos(t[1]), world_pos(t[2]));
            let gn = (v1 - v0).cross(v2 - v0);
            let vn = Vec3::from(p.vertices[t[0] as usize].normal);
            assert!(gn.dot(vn) > 0.0, "fence triangle wound inside-out: gn={gn:?} vn={vn:?}");
            let tan = Vec3::new(p.vertices[t[0] as usize].tangent[0], p.vertices[t[0] as usize].tangent[1], p.vertices[t[0] as usize].tangent[2]);
            assert!(tan.dot(vn).abs() < 0.05, "fence tangent not orthogonal to normal: tan={tan:?} vn={vn:?}");
        }
    }
}
