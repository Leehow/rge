//! Modular architecture kit (`rge-arch-kit/0.1`) and its assembly from a plan.
//!
//! Order of work (docs/04 §11.3d): the engine reads a resolved plan and lists the pieces it
//! needs ([`requests`], `agf arch assemble --needs`); the Blender job `arch-kit` builds exactly
//! those pieces on the plan's shared dimensions and materials and writes a kit manifest
//! ([`ArchKit`]) plus a model library; the engine then places the pieces along the plan
//! ([`assemble`]) as ordinary world props, and lints the seams, texel density and grounding
//! ([`lint_kit`]). Assembly lives here, not in Blender, so one set of rules serves the runtime,
//! the gates and the reports.
//!
//! Piece frames (engine axes, metres): a wall piece runs along local +X from 0 to its length,
//! the outer face is the plane z = 0 and the ward is toward +Z, y = 0 is the bottom of its
//! footing. Tower pieces are centred on the local Y axis with y = 0 at their bottom; local -Z
//! faces out of the ward. Pieces snap on whole metres; nothing is scaled at placement.
use crate::arch_lint::{Check, LintReport};
use crate::arch_plan::{self as ap, ArchPlan, Construction, RoofKind, TowerShape};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub const ARCH_KIT_SCHEMA: &str = "rge-arch-kit/0.1";
pub const NEEDS_SCHEMA: &str = "rge-arch-needs/0.1";
/// Wall module lengths (m), longest first; runs are tiled greedily on the 1 m grid.
pub const WALL_MODULES_M: [u32; 4] = [8, 4, 2, 1];
/// Tower radius tiers the kit builds (m); plans pick from these (discrete tiers read as a
/// designed hierarchy, survey S1). Includes 4.5 m thick corner drum towers.
pub const TOWER_RADIUS_TIERS_M: [f64; 6] = [2.0, 2.5, 3.0, 3.5, 4.0, 4.5];
/// Tower body segment heights (m), tallest first (the half metre lets every stack start within
/// 0.5 m below its ground, so world-space weathering measured from the piece base lands at the
/// ground line).
pub const TOWER_SEGMENTS_M: [f64; 4] = [4.0, 2.0, 1.0, 0.5];

/// Round up to the next half metre.
fn ceil_half(x: f64) -> f64 {
    (x * 2.0 - 1e-9).ceil() / 2.0
}

/// One piece the plan needs, with every parameter that shapes it (the id is derived from them).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PieceRequest {
    pub id: String,
    pub kind: String,
    pub params: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Needs {
    pub schema: String,
    pub plan: String,
    pub pieces: Vec<PieceRequest>,
    /// Plan elements no piece kind covers yet (listed, never dropped silently).
    pub pending: Vec<String>,
}

/// The kit manifest the Blender job writes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArchKit {
    pub schema: String,
    pub plan: String,
    /// Model-library directory (relative to the manifest) holding one model per piece.
    pub library: String,
    pub materials: BTreeMap<String, KitMaterial>,
    pub pieces: BTreeMap<String, KitPiece>,
    #[serde(default)]
    pub tool: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KitMaterial {
    pub pbr: String,
    pub world_size_m: f64,
    pub texture_px: u32,
    /// Nominal density: texture_px / world_size_m.
    pub texel_density_px_per_m: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KitPiece {
    pub kind: String,
    pub params: Value,
    /// Library model id.
    pub model: String,
    /// Local bounds `[min, max]` (m), in the piece frame.
    pub bounds_m: [[f64; 3]; 2],
    /// Triangles of LOD0, LOD1, LOD2.
    pub triangles: Vec<u64>,
    pub files: BTreeMap<String, String>,
    /// Measured texel density per material slot: `[p5, median, p95]` px/m over its triangles.
    pub texel_density: BTreeMap<String, [f64; 3]>,
    /// End sections of a wall piece (local x = 0 and x = length): `[z_min, z_max]` per end, and
    /// the highest y at the ends; towers carry `radius_m`.
    #[serde(default)]
    pub section: Value,
    /// Surfaces meant to be walked, in the piece frame (`[{kind, polygon_m}]`, contract §10.8).
    #[serde(default)]
    pub walkable: Value,
    /// Simple collision shapes in the piece frame (`box`, `cylinder`, `cone`), preferred by
    /// physics over the LOD0 triangles.
    #[serde(default)]
    pub hulls: Value,
}

/// A placed piece (`id` is a world-file id: `<plan>.<element>.<k>`): world position of the piece origin, yaw (engine kit yaw: local +X maps to
/// `(cos, -sin)`, local +Z to `(sin, cos)`), and the world prop it becomes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Placement {
    pub id: String,
    pub piece: String,
    pub origin_m: [f64; 3],
    pub yaw_deg: f64,
    /// Plan element it belongs to (wall edge, tower).
    pub element: String,
}

fn yaw_for(dir: [f64; 2]) -> f64 {
    // Local +X along `dir`: (cos y, -sin y) = dir.
    (-dir[1]).atan2(dir[0])
}

fn rotate(yaw: f64, v: [f64; 3]) -> [f64; 3] {
    let (s, c) = yaw.sin_cos();
    [v[0] * c + v[2] * s, v[1], -v[0] * s + v[2] * c]
}

fn r3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

fn wall_piece_id(profile: &str, len: u32, h: f64, hoarding: bool, gallery: bool) -> String {
    let mut s = format!("wall-{profile}-l{len}-h{}", fmt_m(h));
    if hoarding {
        s.push_str("-hd");
    }
    if gallery {
        s.push_str("-gal");
    }
    s
}

fn run_piece(l: &EdgeLayout, profile: &str, len: u32) -> (String, &'static str) {
    if l.palisade {
        (format!("palisade-{profile}-l{len}-h{}", fmt_m(l.height)), "palisade")
    } else {
        (wall_piece_id(profile, len, l.height, l.hoarding, l.gallery), "wall")
    }
}

fn footing_piece_id(profile: &str, len: u32, h: u32) -> String {
    format!("footing-{profile}-l{len}-h{h}")
}

fn tower_prefix(t: &ap::Tower) -> String {
    let shape = match t.shape {
        TowerShape::Round => "round",
        TowerShape::Square => "square",
        TowerShape::D => "d",
    };
    format!("tower-{shape}-r{}-{}", fmt_m(t.radius_m), t.profile)
}

fn fmt_m(x: f64) -> String {
    let s = format!("{:.2}", x);
    s.trim_end_matches('0').trim_end_matches('.').replace('.', "p")
}

/// The fixed heights of a tower's base (batter + base course, from the ground line) and top
/// (corbels + parapet or eave); the footing below the ground line is its own piece.
fn tower_base_h(pr: &ap::WallProfile) -> u32 {
    (pr.batter_m.map_or(0.0, |b| b[0]) + pr.base_course_m).ceil().max(1.0) as u32
}

fn footing_h(pr: &ap::WallProfile) -> u32 {
    pr.footing_m.ceil().max(1.0) as u32
}

fn tower_top_h(pr: &ap::WallProfile, roof: RoofKind, hoarding: bool) -> u32 {
    match roof {
        RoofKind::Crenellated => (pr.parapet.as_ref().map_or(1.8, |p| p.height_m) + pr.corbels_m.map_or(0.0, |c| c[1])).ceil() as u32,
        RoofKind::Hoarding => (pr.hoarding.as_ref().map_or(2.0, |h| h.height_m) + 0.9).ceil() as u32,
        // Keep the gallery and its 0.88 m knee braces in the crown piece without
        // changing the eave level (tower_layout shortens the body by the same amount).
        _ if hoarding => (pr.hoarding.as_ref().map_or(1.8, |h| h.height_m) + 1.0).ceil() as u32,
        _ => 1,
    }
}

/// How the engine builds one wall edge: start/end along the edge (m from vertex a), the piece
/// lengths in order, footing bottom and wall-walk level.
#[derive(Debug, Clone, PartialEq)]
pub struct EdgeLayout {
    pub wall: String,
    pub edge: usize,
    pub start: f64,
    pub modules: Vec<u32>,
    /// Bottom of the wall pieces: at most 0.5 m below the edge's lowest ground (palisade: the
    /// sunk post feet).
    pub base_y: f64,
    /// Wall pieces from `base_y` to the walk (half metres); palisade: to the post tips.
    pub height: f64,
    /// Footing pieces under the wall pieces (whole metres; 0 for palisades).
    pub footing_h: u32,
    /// Outer-face cut at each end: how far the run reaches into a tower at a / b (m, from the
    /// tower's surface along the line), `None` at an untowered vertex.
    pub ends: [Option<String>; 2],
    /// Timber palisade run (pieces of kind `palisade`, nothing to walk on).
    pub palisade: bool,
    /// Cantilevered outer timber hoarding enabled on this wall edge.
    pub hoarding: bool,
    /// Covered inner wall-walk timber gallery enabled on this wall edge.
    pub gallery: bool,
}

/// How far a wall run reaches into a gate block (m).
pub const GATE_EMBED_M: f64 = 0.3;

/// Gate block `[depth through the wall, width along it]` (m).
pub fn gate_block(p: &ArchPlan, g: &ap::Gate) -> [f64; 2] {
    g.block_m.unwrap_or_else(|| {
        let w = p.openings.get(&g.opening).map_or(3.2, |o| o.width_m);
        let t = ap::wall(p, &g.wall).and_then(|w| p.profiles.get(&w.profile)).map_or(2.4, |pr| pr.thickness_m);
        [t + 1.0, w + 3.0]
    })
}

/// Distance from a tower centre, along the wall line, at which a wall section spanning `z0..z1`
/// (z < 0: batter foot and corbelled parapet standing out beyond the outer face) is still wholly
/// inside the tower body (no visible gap).
fn reach_inside_span(t: &ap::Tower, z0: f64, z1: f64) -> f64 {
    // Tower centre sits `projection - radius` outward of the outer face line.
    let cz = -(t.projection_m - t.radius_m);
    let r = t.radius_m;
    match t.shape {
        TowerShape::Square => r,
        _ => {
            let worst = (z1 - cz).abs().max((cz - z0).abs());
            // 5 cm short of the exact chord, so rounding never leaves a sliver of gap.
            ((r * r - worst * worst).max(0.0).sqrt() - 0.05).max(0.0)
        }
    }
}

/// How far a profile's section stands out beyond the outer face line (batter foot, corbels, hoarding).
fn section_out(pr: &ap::WallProfile, has_hoarding: bool) -> f64 {
    let base = pr.batter_m.map_or(0.0, |b| b[1]).max(pr.corbels_m.map_or(0.0, |c| c[2]));
    if has_hoarding {
        base.max(pr.hoarding.as_ref().map_or(0.0, |h| h.projection_m + 0.25))
    } else {
        base
    }
}

/// How far a profile's section reaches inward from the outer face line (wall thickness + gallery eave).
fn section_in(pr: &ap::WallProfile, has_gallery: bool) -> f64 {
    pr.thickness_m + if has_gallery && pr.gallery.is_some() { 0.20 } else { 0.0 }
}

fn edge_has_hoarding(w: &ap::WallRun, pr: &ap::WallProfile, e: usize) -> bool {
    pr.hoarding.is_some() && w.hoarding_edges.as_ref().map_or(true, |es| es.contains(&e))
}

fn edge_has_gallery(w: &ap::WallRun, pr: &ap::WallProfile, e: usize) -> bool {
    pr.gallery.is_some() && w.gallery_edges.as_ref().map_or(true, |es| es.contains(&e))
}

fn towers_at_vertex<'a>(p: &'a ArchPlan, w: &ap::WallRun, v: usize) -> Option<&'a ap::Tower> {
    let n = w.points_m.len();
    p.towers.iter().find(|t| t.wall.as_deref() == Some(w.id.as_str()) && t.at_vertex.is_some_and(|x| x % n == v % n))
}

/// Layout of every masonry wall edge. Needs a resolved plan (walk levels and ground).
pub fn wall_layout(p: &ArchPlan) -> Result<Vec<EdgeLayout>> {
    let mut out = Vec::new();
    for w in &p.walls {
        let pr = p.profiles.get(&w.profile).context("profile")?;
        let palisade = pr.construction == Construction::Palisade;
        let walk = w.walk_m.as_ref().with_context(|| format!("wall `{}`: walk levels unresolved (agf arch resolve)", w.id))?;
        let gmin = w.edge_ground_min_m.as_ref().with_context(|| format!("wall `{}`: ground unresolved (agf arch resolve)", w.id))?;
        let n = w.points_m.len();
        for e in 0..ap::edge_count(w) {
            if w.open_edges.contains(&e) {
                continue;
            }
            let (a, b) = ap::edge(w, e);
            let len = ap::dist(a, b);
            let hoarding = !palisade && edge_has_hoarding(w, pr, e);
            let gallery = !palisade && edge_has_gallery(w, pr, e);
            let mut cut = [0.0f64; 2];
            let mut ends: [Option<String>; 2] = [None, None];
            for (k, v) in [e, (e + 1) % n].into_iter().enumerate() {
                if let Some(t) = towers_at_vertex(p, w, v) {
                    // Into the tower: stop where the wall is still wholly inside its body.
                    cut[k] = reach_inside_span(t, -section_out(pr, hoarding), section_in(pr, gallery));
                    ends[k] = Some(t.id.clone());
                } else {
                    // Untowered vertex: run past it by the mitre so the outer corner closes.
                    let turn = |v: usize| -> f64 {
                        if !w.closed && (v == 0 || v == n - 1) {
                            return 0.0;
                        }
                        let (p0, q, r) = (w.points_m[(v + n - 1) % n], w.points_m[v], w.points_m[(v + 1) % n]);
                        let a1 = (q[1] - p0[1]).atan2(q[0] - p0[0]);
                        let a2 = (r[1] - q[1]).atan2(r[0] - q[0]);
                        let mut d = a2 - a1;
                        while d > std::f64::consts::PI {
                            d -= std::f64::consts::TAU;
                        }
                        while d < -std::f64::consts::PI {
                            d += std::f64::consts::TAU;
                        }
                        d.abs()
                    };
                    cut[k] = if palisade { 0.0 } else { -(pr.thickness_m * (turn(v) * 0.5).tan()) };
                }
            }
            // Gates take their block out of the run: the run stops `GATE_EMBED_M` inside the
            // gate block on each side, so the joint hides in the gatehouse.
            let mut spans: Vec<(f64, f64, [Option<String>; 2])> = vec![(cut[0], len - cut[1], ends.clone())];
            {
                for g in p.gates.iter().filter(|g| g.wall == w.id && (g.at_edge.floor() as usize).min(ap::edge_count(w) - 1) == e) {
                    let gs = (g.at_edge - e as f64) * len;
                    let half = gate_block(p, g)[1] * 0.5 - GATE_EMBED_M;
                    spans = spans
                        .into_iter()
                        .flat_map(|(s0, s1, en)| {
                            let mut v = Vec::new();
                            if s0 < gs - half {
                                v.push((s0, s1.min(gs - half), [en[0].clone(), Some(format!("gate:{}", g.id))]));
                            }
                            if s1 > gs + half {
                                v.push(((gs + half).max(s0), s1, [Some(format!("gate:{}", g.id)), en[1].clone()]));
                            }
                            v
                        })
                        .collect();
                }
            }
            for (s0, s1, ends) in spans {
                let free = s1 - s0;
                ensure!(free > 0.0, "wall `{}` edge {e}: towers and gates leave no room ({len:.2} m edge)", w.id);
                let total = free.ceil() as u32;
                let over = total as f64 - free;
                // Overshoot hides in a tower body; at a gate the run stops exactly.
                let start = match (&ends[0], &ends[1]) {
                    (Some(a), _) if a.starts_with("gate:") => s0,
                    (_, Some(b)) if b.starts_with("gate:") => s0 - over,
                    _ => s0 - over * 0.5,
                };
                let mut modules = Vec::new();
                let mut left = total;
                for m in WALL_MODULES_M {
                    while left >= m {
                        modules.push(m);
                        left -= m;
                    }
                }
                if palisade {
                    // Posts follow the ground: one layout per module, its foot on the lower of
                    // the ground at its two ends (interpolated between the resolved vertices),
                    // its tips `height_m` above the higher one.
                    let g = w.ground_m.as_ref().with_context(|| format!("wall `{}`: ground unresolved", w.id))?;
                    let (ga, gb) = (g[e], g[(e + 1) % n]);
                    let at = |s: f64| ga + (gb - ga) * (s / len).clamp(0.0, 1.0);
                    let mut s = start;
                    for (k, m) in modules.iter().enumerate() {
                        let (g0, g1) = (at(s), at(s + *m as f64));
                        let top = g0.max(g1) + pr.height_m;
                        let height = (top - (g0.min(g1) - pr.footing_m)).ceil();
                        let ends = [if k == 0 { ends[0].clone() } else { None }, if k + 1 == modules.len() { ends[1].clone() } else { None }];
                        out.push(EdgeLayout { wall: w.id.clone(), edge: e, start: s, modules: vec![*m], base_y: top - height, height, footing_h: 0, ends, palisade, hoarding: false, gallery: false });
                        s += *m as f64;
                    }
                    continue;
                }
                // Wall pieces start at the ground line (within 0.5 m below it); a footing piece
                // goes under each, so world weathering measured from a piece's base reaches the
                // ground.
                let height = ceil_half(walk[e] - gmin[e]).max(1.0);
                out.push(EdgeLayout { wall: w.id.clone(), edge: e, start, modules, base_y: walk[e] - height, height, footing_h: footing_h(pr), ends, palisade, hoarding, gallery });
            }
        }
    }
    Ok(out)
}

/// The tower stack: footing bottom, base piece, body segments, top, roof.
#[derive(Debug, Clone, PartialEq)]
pub struct TowerLayout {
    pub tower: String,
    pub center: [f64; 2],
    /// Bottom of the base piece: within 0.5 m below the ground under the tower.
    pub base_y: f64,
    pub base_h: u32,
    pub segments: Vec<f64>,
    pub top_h: u32,
    /// Footing piece under the base (whole metres).
    pub footing_h: u32,
    /// Outward direction (unit, plan) the slits and the base batter face.
    pub out: [f64; 2],
}

pub fn tower_layout(p: &ArchPlan) -> Result<Vec<TowerLayout>> {
    let mut out = Vec::new();
    for t in &p.towers {
        let pr = p.profiles.get(&t.profile).context("profile")?;
        let ground = t.ground_m.with_context(|| format!("tower `{}`: ground unresolved (agf arch resolve)", t.id))?;
        // Highest adjoining walk.
        let mut walk = f64::MIN;
        let mut outward = [0.0, -1.0];
        if let Some(w) = t.wall.as_deref().and_then(|id| ap::wall(p, id)) {
            let wk = w.walk_m.as_ref().context("walk unresolved")?;
            let edges = ap::edge_count(w);
            let adj: Vec<usize> = match (t.at_vertex, t.at_edge) {
                (Some(v), _) => [(v + edges - 1) % edges, v % edges].into_iter().filter(|e| *e < edges && (w.closed || (*e + 1 == v || *e == v))).collect(),
                (_, Some(a)) => vec![(a.floor() as usize).min(edges - 1)],
                _ => vec![],
            };
            for e in &adj {
                walk = walk.max(wk[*e]);
            }
            let n: Vec<[f64; 2]> = adj.iter().map(|e| ap::inward(w, *e)).collect();
            let s = n.iter().fold([0.0, 0.0], |a, b| [a[0] + b[0], a[1] + b[1]]);
            let l = (s[0] * s[0] + s[1] * s[1]).sqrt().max(1e-9);
            outward = [-s[0] / l, -s[1] / l];
        }
        ensure!(walk > f64::MIN, "tower `{}`: free-standing towers need a walk level (not supported yet)", t.id);
        let top = walk + t.rise_m;
        let base_h = tower_base_h(pr);
        let top_h = tower_top_h(pr, t.roof.kind, t.hoarding);
        let body = ceil_half(top - ground - base_h as f64 - top_h as f64).max(0.0);
        let mut segments = Vec::new();
        let mut left = body;
        for m in TOWER_SEGMENTS_M {
            while left >= m - 1e-9 {
                segments.push(m);
                left -= m;
            }
        }
        let base_y = top - (base_h as f64 + body + top_h as f64);
        out.push(TowerLayout { tower: t.id.clone(), center: ap::tower_at(p, t), base_y, base_h, segments, top_h, footing_h: footing_h(pr), out: outward });
    }
    Ok(out)
}

/// A gate block placed on its wall: origin on the outer-face line at the gate, yaw with local
/// +Z into the ward, base at the ground line (within 0.5 m) and height to the wall-walk.
#[derive(Debug, Clone, PartialEq)]
pub struct GateLayout {
    pub gate: String,
    pub origin: [f64; 2],
    pub yaw: f64,
    pub base_y: f64,
    pub height: f64,
    pub params: Value,
}

pub fn gate_layout(p: &ArchPlan) -> Result<Vec<GateLayout>> {
    let mut out = Vec::new();
    for g in &p.gates {
        let w = ap::wall(p, &g.wall).context("gate wall")?;
        let e = (g.at_edge.floor() as usize).min(ap::edge_count(w) - 1);
        let (a, b) = ap::edge(w, e);
        let len = ap::dist(a, b);
        let d = [(b[0] - a[0]) / len, (b[1] - a[1]) / len];
        let n_in = ap::inward(w, e);
        let mut yaw = yaw_for(d);
        let z = rotate(yaw, [0.0, 0.0, 1.0]);
        if z[0] * n_in[0] + z[2] * n_in[1] < 0.0 {
            yaw = yaw_for([-d[0], -d[1]]);
        }
        let walk = w.walk_m.as_ref().context("walk unresolved")?[e];
        let gr = w.ground_m.as_ref().context("ground unresolved")?;
        let t = g.at_edge - e as f64;
        let ground = gr[e] + (gr[(e + 1) % w.points_m.len()] - gr[e]) * t;
        let height = ceil_half(walk - ground).max(3.0);
        let o = p.openings.get(&g.opening).context("gate opening")?;
        let mut params = json!({
            "kind": g.kind, "profile": w.profile, "block_m": gate_block(p, g), "rise_m": g.rise_m,
            "height_m": height, "opening_m": [o.width_m, o.height_m], "head": o.head,
            "flankers": g.flankers.as_ref().map(|f| json!({"shape": f.shape, "radius_m": f.radius_m, "projection_m": f.projection_m, "rise_m": f.rise_m, "roof": f.roof})),
            "roof": g.roof,
            "portcullis": g.portcullis,
            "drawbridge_pit_m": g.drawbridge_pit_m,
        });
        if let Some(flag) = &g.flag {
            params["flag"] = serde_json::to_value(flag)?;
        }
        out.push(GateLayout { gate: g.id.clone(), origin: ap::along(w, g.at_edge), yaw, base_y: walk - height, height, params });
    }
    Ok(out)
}

/// A building placed on the plan: centre, yaw (local +X along the long axis), base at the
/// lowest ground under the footprint (within 0.5 m), height from there to the eave.
#[derive(Debug, Clone, PartialEq)]
pub struct BuildingLayout {
    pub building: String,
    pub center: [f64; 2],
    pub yaw: f64,
    pub base_y: f64,
    pub params: Value,
}

pub fn building_layout(p: &ArchPlan) -> Result<Vec<BuildingLayout>> {
    let mut out = Vec::new();
    for b in &p.buildings {
        let ground = b.ground_m.with_context(|| format!("building `{}`: ground unresolved", b.id))?;
        let base_y = (ground * 2.0).floor() / 2.0;
        let a = b.yaw_deg.to_radians();
        let mut v = serde_json::to_value(b)?;
        v["height_m"] = json!(ceil_half(b.height_m + (ground - base_y)));
        out.push(BuildingLayout { building: b.id.clone(), center: b.at_m, yaw: yaw_for([a.cos(), a.sin()]), base_y, params: v });
    }
    Ok(out)
}

/// Every piece the plan needs (deduplicated, stable order), and what is not covered yet.
pub fn requests(p: &ArchPlan) -> Result<Needs> {
    let mut pieces: BTreeMap<String, PieceRequest> = BTreeMap::new();
    let mut add = |id: String, kind: &str, params: Value| {
        pieces.entry(id.clone()).or_insert(PieceRequest { id, kind: kind.into(), params });
    };
    for l in wall_layout(p)? {
        let w = ap::wall(p, &l.wall).unwrap();
        for m in &l.modules {
            let (id, kind) = run_piece(&l, &w.profile, *m);
            let params = if kind == "wall" {
                json!({"profile": w.profile, "length_m": m, "height_m": l.height, "hoarding": l.hoarding, "gallery": l.gallery})
            } else {
                json!({"profile": w.profile, "length_m": m, "height_m": l.height})
            };
            add(id, kind, params);
            if l.footing_h > 0 {
                add(footing_piece_id(&w.profile, *m, l.footing_h), "footing", json!({"profile": w.profile, "length_m": m, "height_m": l.footing_h}));
            }
        }
    }
    for (t, l) in p.towers.iter().zip(tower_layout(p)?) {
        let pre = tower_prefix(t);
        let common = json!({"shape": t.shape, "radius_m": t.radius_m, "profile": t.profile});
        let with = |extra: Value| {
            let mut v = common.clone();
            v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            v
        };
        add(format!("{pre}-footing-h{}", l.footing_h), "tower_footing", with(json!({"height_m": l.footing_h})));
        let base_id = if t.ward_door { format!("{pre}-base-h{}-wd", l.base_h) } else { format!("{pre}-base-h{}", l.base_h) };
        add(base_id, "tower_base", with(json!({"height_m": l.base_h, "ward_door": t.ward_door})));
        for s in &l.segments {
            let slits = if *s >= 4.0 && t.slits > 0 { 1 } else { 0 };
            add(format!("{pre}-body-h{}-s{slits}", fmt_m(*s)), "tower_body", with(json!({"height_m": s, "slits": slits})));
        }
        let rk = t.roof.kind;
        let has_hoarding = t.hoarding || rk == RoofKind::Hoarding;
        let top_id = if t.hoarding && rk != RoofKind::Hoarding {
            format!("{pre}-top-{}-h{}-hd", roof_name(rk), l.top_h)
        } else {
            format!("{pre}-top-{}-h{}", roof_name(rk), l.top_h)
        };
        add(top_id, "tower_top", with(json!({"height_m": l.top_h, "roof": rk, "hoarding": has_hoarding})));
        if rk != RoofKind::Crenellated && t.roof.height_m > 0.0 {
            let roof_id = if has_hoarding && rk != RoofKind::Hoarding {
                format!("{pre}-roof-{}-h{}-o{}-hd", roof_name(rk), fmt_m(t.roof.height_m), fmt_m(t.roof.overhang_m))
            } else {
                format!("{pre}-roof-{}-h{}-o{}", roof_name(rk), fmt_m(t.roof.height_m), fmt_m(t.roof.overhang_m))
            };
            add(
                roof_id,
                "tower_roof",
                with(json!({"roof": rk, "roof_height_m": t.roof.height_m, "overhang_m": t.roof.overhang_m, "material": t.roof.material, "hoarding": has_hoarding})),
            );
        }
    }
    for g in gate_layout(p)? {
        add(format!("gate-{}", g.gate), "gatehouse", g.params.clone());
        add(format!("gate-{}-footing", g.gate), "gate_footing", json!({"block_m": g.params["block_m"], "height_m": 2, "profile": g.params["profile"]}));
    }
    for b in building_layout(p)? {
        add(format!("bldg-{}", b.building), "building", b.params.clone());
        add(format!("bldg-{}-footing", b.building), "building_footing", json!({"footprint_m": b.params["footprint_m"], "height_m": 2, "material": b.params["material"]}));
    }
    for m in &p.windmills {
        add(format!("windmill-{}", m.id), "windmill", serde_json::to_value(m)?);
        add(format!("windmill-{}-footing", m.id), "windmill_footing", json!({"radius_m": m.radius_m[0] + 0.3, "height_m": 2, "material": m.material}));
    }
    let pending: Vec<String> = Vec::new();
    Ok(Needs { schema: NEEDS_SCHEMA.into(), plan: p.id.clone(), pieces: pieces.into_values().collect(), pending })
}

fn roof_name(k: RoofKind) -> &'static str {
    match k {
        RoofKind::Cone => "cone",
        RoofKind::Pyramid => "pyramid",
        RoofKind::Gable => "gable",
        RoofKind::Hip => "hip",
        RoofKind::Crenellated => "crenellated",
        RoofKind::Hoarding => "hoarding",
    }
}

/// Place the kit along the plan.
pub fn assemble(p: &ArchPlan) -> Result<Vec<Placement>> {
    let mut out = Vec::new();
    for l in wall_layout(p)? {
        let w = ap::wall(p, &l.wall).unwrap();
        let (a, b) = ap::edge(w, l.edge);
        let len = ap::dist(a, b);
        let d = [(b[0] - a[0]) / len, (b[1] - a[1]) / len];
        let n_in = ap::inward(w, l.edge);
        // Local +Z must point into the ward: yaw from +X = d gives +Z = (sin, cos) rotated; flip
        // the run direction when that is outward.
        let mut yaw = yaw_for(d);
        let z_world = rotate(yaw, [0.0, 0.0, 1.0]);
        let flip = z_world[0] * n_in[0] + z_world[2] * n_in[1] < 0.0;
        let mut s = l.start;
        for m in &l.modules {
            let piece = run_piece(&l, &w.profile, *m).0;
            // With a flipped frame the piece runs from s + m back to s.
            let (origin_s, dir) = if flip { (s + *m as f64, [-d[0], -d[1]]) } else { (s, d) };
            yaw = yaw_for(dir);
            let origin = [r3(a[0] + d[0] * origin_s), r3(l.base_y), r3(a[1] + d[1] * origin_s)];
            out.push(Placement {
                id: format!("{}.{}-e{}.{}", p.id, w.id, l.edge, (s * 100.0).round() as i64),
                piece,
                origin_m: origin,
                yaw_deg: r3(yaw.to_degrees()),
                element: format!("{}#{}", w.id, l.edge),
            });
            if l.footing_h > 0 {
                out.push(Placement {
                    id: format!("{}.{}-e{}.{}.f", p.id, w.id, l.edge, (s * 100.0).round() as i64),
                    piece: footing_piece_id(&w.profile, *m, l.footing_h),
                    origin_m: [origin[0], r3(l.base_y - l.footing_h as f64), origin[2]],
                    yaw_deg: r3(yaw.to_degrees()),
                    element: format!("{}#{}", w.id, l.edge),
                });
            }
            s += *m as f64;
        }
    }
    for g in gate_layout(p)? {
        let o = [r3(g.origin[0]), r3(g.base_y), r3(g.origin[1])];
        out.push(Placement { id: format!("{}.gate-{}", p.id, g.gate), piece: format!("gate-{}", g.gate), origin_m: o, yaw_deg: r3(g.yaw.to_degrees()), element: g.gate.clone() });
        out.push(Placement { id: format!("{}.gate-{}.f", p.id, g.gate), piece: format!("gate-{}-footing", g.gate), origin_m: [o[0], r3(g.base_y - 2.0), o[2]], yaw_deg: r3(g.yaw.to_degrees()), element: g.gate.clone() });
    }
    for b in building_layout(p)? {
        let o = [r3(b.center[0]), r3(b.base_y), r3(b.center[1])];
        out.push(Placement { id: format!("{}.bldg-{}", p.id, b.building), piece: format!("bldg-{}", b.building), origin_m: o, yaw_deg: r3(b.yaw.to_degrees()), element: b.building.clone() });
        out.push(Placement { id: format!("{}.bldg-{}.f", p.id, b.building), piece: format!("bldg-{}-footing", b.building), origin_m: [o[0], r3(b.base_y - 2.0), o[2]], yaw_deg: r3(b.yaw.to_degrees()), element: b.building.clone() });
    }
    for m in &p.windmills {
        let g = m.ground_m.with_context(|| format!("windmill `{}`: ground unresolved", m.id))?;
        let base = (g * 2.0).floor() / 2.0;
        let f = m.facing_deg.to_radians();
        // Local -Z (the sails) faces `facing`: +Z = -facing = (sin y, cos y).
        let yaw = (-f.cos()).atan2(-f.sin());
        let o = [r3(m.at_m[0]), r3(base), r3(m.at_m[1])];
        out.push(Placement { id: format!("{}.windmill-{}", p.id, m.id), piece: format!("windmill-{}", m.id), origin_m: o, yaw_deg: r3(yaw.to_degrees()), element: m.id.clone() });
        out.push(Placement { id: format!("{}.windmill-{}.f", p.id, m.id), piece: format!("windmill-{}-footing", m.id), origin_m: [o[0], r3(base - 2.0), o[2]], yaw_deg: r3(yaw.to_degrees()), element: m.id.clone() });
    }
    for (t, l) in p.towers.iter().zip(tower_layout(p)?) {
        let pre = tower_prefix(t);
        // Local -Z faces out of the ward: +Z along -out.
        let yaw = (-l.out[0]).atan2(-l.out[1]);
        let mut y = l.base_y;
        let mut put = |piece: String, y: f64, k: usize| {
            out.push(Placement { id: format!("{}.{}.{k}", p.id, t.id), piece, origin_m: [r3(l.center[0]), r3(y), r3(l.center[1])], yaw_deg: r3(yaw.to_degrees()), element: t.id.clone() });
        };
        put(format!("{pre}-footing-h{}", l.footing_h), y - l.footing_h as f64, 90);
        let base_id = if t.ward_door { format!("{pre}-base-h{}-wd", l.base_h) } else { format!("{pre}-base-h{}", l.base_h) };
        put(base_id, y, 0);
        y += l.base_h as f64;
        for (k, s) in l.segments.iter().enumerate() {
            let slits = if *s >= 4.0 && t.slits > 0 { 1 } else { 0 };
            put(format!("{pre}-body-h{}-s{slits}", fmt_m(*s)), y, k + 1);
            y += *s;
        }
        let rk = t.roof.kind;
        let has_hoarding = t.hoarding || rk == RoofKind::Hoarding;
        let top_id = if t.hoarding && rk != RoofKind::Hoarding {
            format!("{pre}-top-{}-h{}-hd", roof_name(rk), l.top_h)
        } else {
            format!("{pre}-top-{}-h{}", roof_name(rk), l.top_h)
        };
        put(top_id, y, l.segments.len() + 1);
        y += l.top_h as f64;
        if rk != RoofKind::Crenellated && t.roof.height_m > 0.0 {
            let roof_id = if has_hoarding && rk != RoofKind::Hoarding {
                format!("{pre}-roof-{}-h{}-o{}-hd", roof_name(rk), fmt_m(t.roof.height_m), fmt_m(t.roof.overhang_m))
            } else {
                format!("{pre}-roof-{}-h{}-o{}", roof_name(rk), fmt_m(t.roof.height_m), fmt_m(t.roof.overhang_m))
            };
            put(roof_id, y, l.segments.len() + 2);
        }
    }
    Ok(out)
}

/// Third-party kit mapping (`rge-arch-kitmap/0.1`): models from another library standing in for
/// generated pieces. Keys are piece ids (`wall-outer-l8-h9`) or `kind:<kind>` (`kind:tower_roof`);
/// each entry names the model and its bounds in the piece frame (so the assembler can place it
/// exactly where the generated piece would stand). The seam for a ready-made castle kit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KitMap {
    pub schema: String,
    #[serde(default)]
    pub pieces: BTreeMap<String, MappedPiece>,
    /// Hero models standing in for whole plan elements (a building, tower or gate by id): the
    /// element's generated pieces except its footings give way to one model fitted to the plan
    /// ([`crate::arch_hero`]).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub elements: BTreeMap<String, crate::arch_hero::HeroMap>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MappedPiece {
    pub model: String,
    pub bounds_m: [[f64; 3]; 2],
    /// Uniform scale the mapped model is placed at, and its yaw relative to the piece frame.
    #[serde(default = "d_one")]
    pub scale: f64,
    #[serde(default)]
    pub yaw_offset_deg: f64,
    #[serde(default)]
    pub note: String,
}

fn d_one() -> f64 {
    1.0
}

impl KitMap {
    pub fn lookup(&self, piece: &str, kind: &str) -> Option<&MappedPiece> {
        self.pieces.get(piece).or_else(|| self.pieces.get(&format!("kind:{kind}")))
    }
}

pub fn kit_map_from_bytes(bytes: &[u8]) -> Result<KitMap> {
    let m: KitMap = serde_json::from_slice(bytes).context("decode kit map")?;
    ensure!(m.schema == "rge-arch-kitmap/0.1", "unsupported kit map schema {}", m.schema);
    Ok(m)
}

/// World props (`agf-world/0.1` `props[]`) for placements: the engine recentres a library model
/// on its bounds and rests it on y = 0, so the prop goes at the world position of the piece's
/// bounds centre (x/z) and bounds bottom (y), with the piece's yaw and no scale.
pub fn props(kit: &ArchKit, placements: &[Placement]) -> Result<Vec<Value>> {
    props_mapped(kit, None, placements)
}

/// [`props`] with an optional third-party mapping: mapped pieces use the mapped model and bounds.
pub fn props_mapped(kit: &ArchKit, map: Option<&KitMap>, placements: &[Placement]) -> Result<Vec<Value>> {
    let heroes = map.map_or(&BTreeMap::new(), |m| &m.elements).clone();
    placements
        .iter()
        .filter(|pl| {
            // A hero element keeps only its footings from the kit.
            !heroes.contains_key(&pl.element) || kit.pieces.get(&pl.piece).is_some_and(|k| k.kind.ends_with("footing"))
        })
        .map(|pl| {
            let piece = kit.pieces.get(&pl.piece).with_context(|| format!("kit has no piece `{}` (rebuild the kit from the current needs)", pl.piece))?;
            let mapped = map.and_then(|m| m.lookup(&pl.piece, &piece.kind));
            let [lo, hi] = mapped.map_or(piece.bounds_m, |m| m.bounds_m);
            let c = [(lo[0] + hi[0]) * 0.5, lo[1], (lo[2] + hi[2]) * 0.5];
            let yaw = pl.yaw_deg.to_radians();
            let w = rotate(yaw, c);
            let mut prop = json!({
                "id": pl.id,
                "model": mapped.map_or(piece.model.as_str(), |m| m.model.as_str()),
                "at_m": [r3(pl.origin_m[0] + w[0]), r3(pl.origin_m[2] + w[2])],
                "y_m": r3(pl.origin_m[1] + w[1]),
                "yaw_deg": r3(pl.yaw_deg + mapped.map_or(0.0, |m| m.yaw_offset_deg)),
            });
            if let Some(m) = mapped.filter(|m| (m.scale - 1.0).abs() > 1e-9) {
                prop["scale"] = json!(m.scale);
            }
            let hulls = prop_hulls(&piece.hulls, c);
            if !hulls.is_empty() {
                prop["hulls"] = Value::Array(hulls);
            }
            Ok(prop)
        })
        .collect()
}

/// Piece-frame hulls moved into the prop frame (the library recentres a model on its bounds:
/// x/z centre and y bottom `c`).
fn prop_hulls(hulls: &Value, c: [f64; 3]) -> Vec<Value> {
    let sub3 = |v: &Value| -> Value {
        let a: Vec<f64> = v.as_array().map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
        if a.len() == 3 { json!([r3(a[0] - c[0]), r3(a[1] - c[1]), r3(a[2] - c[2])]) } else { v.clone() }
    };
    hulls
        .as_array()
        .map(|hs| {
            hs.iter()
                .map(|h| {
                    let mut h = h.clone();
                    if let Some(b) = h.get_mut("box") {
                        b["min"] = sub3(&b["min"]);
                        b["max"] = sub3(&b["max"]);
                    }
                    for k in ["cylinder", "cone"] {
                        if let Some(cy) = h.get_mut(k) {
                            let xz: Vec<f64> = cy["center_xz"].as_array().map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
                            if xz.len() == 2 {
                                cy["center_xz"] = json!([r3(xz[0] - c[0]), r3(xz[1] - c[2])]);
                            }
                            let y: Vec<f64> = cy["y"].as_array().map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
                            if y.len() == 2 {
                                cy["y"] = json!([r3(y[0] - c[1]), r3(y[1] - c[1])]);
                            }
                        }
                    }
                    h
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn kit_from_bytes(bytes: &[u8]) -> Result<ArchKit> {
    let k: ArchKit = serde_json::from_slice(bytes).context("decode arch kit")?;
    if k.schema != ARCH_KIT_SCHEMA {
        bail!("unsupported arch kit schema {}", k.schema);
    }
    Ok(k)
}

/// Kit rules: seams at wall ends (towers and mitred corners), texel density per material,
/// grounding of every placed piece. `ground` is the world ground.
pub fn lint_kit(p: &ArchPlan, kit: &ArchKit, placements: &[Placement], ground: Option<&dyn Fn(f64, f64) -> f64>, report: &mut LintReport) -> Result<()> {
    lint_kit_with(p, kit, placements, ground, false, report)
}

/// [`lint_kit`] with an explicit massing flag: when `skip_texel` is true (massing mode),
/// `texel_density_uniform` is recorded as `not_run` while all structural checks still run.
pub fn lint_kit_with(
    p: &ArchPlan,
    kit: &ArchKit,
    placements: &[Placement],
    ground: Option<&dyn Fn(f64, f64) -> f64>,
    skip_texel: bool,
    report: &mut LintReport,
) -> Result<()> {
    let rules = &p.rules;
    // Every placed piece exists, and the kit was built for this plan.
    let missing: Vec<String> = placements.iter().filter(|pl| !kit.pieces.contains_key(&pl.piece)).map(|pl| format!("piece `{}` missing from the kit", pl.piece)).collect();
    report.push("kit_covers_plan", missing, format!("{} placement(s) of {} piece kind(s)", placements.len(), kit.pieces.len()));

    // Seams: a wall end inside a tower must have its whole end section inside the body (gap) and
    // reach no deeper than max_embed past the surface on its line (embed).
    let mut bad = Vec::new();
    let mut worst_gap = f64::MIN;
    let mut worst_embed: f64 = 0.0;
    let outs: BTreeMap<String, [f64; 2]> = tower_layout(p)?.into_iter().map(|t| (t.tower, t.out)).collect();
    for l in wall_layout(p)? {
        let w = ap::wall(p, &l.wall).unwrap();
        let pr = &p.profiles[&w.profile];
        let (a, b) = ap::edge(w, l.edge);
        let len = ap::dist(a, b);
        let end_s = [l.start, l.start + l.modules.iter().sum::<u32>() as f64];
        for (k, tid) in l.ends.iter().enumerate() {
            let Some(tid) = tid else { continue };
            let Some(t) = p.towers.iter().find(|t| &t.id == tid) else { continue };
            let c = ap::tower_at(p, t);
            // The end section from the kit (z extent at the end), else the profile.
            let piece_id = if k == 0 { l.modules.first() } else { l.modules.last() }.map(|m| run_piece(&l, &w.profile, *m).0);
            let (z0, z1) = piece_id
                .and_then(|id| kit.pieces.get(&id))
                .map_or((0.0, pr.thickness_m), |kp| (kp.bounds_m[0][2], kp.bounds_m[1][2]));
            let s = if k == 0 { end_s[0] } else { end_s[1] };
            let d = [(b[0] - a[0]) / len, (b[1] - a[1]) / len];
            let n_in = ap::inward(w, l.edge);
            let mut gap = f64::MIN;
            for z in [z0, z1, (z0 + z1) * 0.5] {
                let q = [a[0] + d[0] * s + n_in[0] * z, a[1] + d[1] * s + n_in[1] * z];
                let g = match t.shape {
                    TowerShape::Square => {
                        // Square towers face their outward direction: measure in that frame.
                        let o = outs.get(tid.as_str()).copied().unwrap_or([0.0, -1.0]);
                        let v = [q[0] - c[0], q[1] - c[1]];
                        let (along_out, across) = (v[0] * o[0] + v[1] * o[1], v[0] * -o[1] + v[1] * o[0]);
                        along_out.abs().max(across.abs()) - t.radius_m
                    }
                    _ => ap::dist(q, c) - t.radius_m,
                };
                gap = gap.max(g);
            }
            // Embed: how far the end sits inside the surface along the line.
            let on_line = [a[0] + d[0] * s, a[1] + d[1] * s];
            let embed = t.radius_m - ap::dist(on_line, c);
            worst_gap = worst_gap.max(gap);
            worst_embed = worst_embed.max(embed);
            if gap > rules.max_gap_m {
                bad.push(format!("{}#{} end {k}: {gap:.3} m gap at tower `{tid}`", w.id, l.edge));
            }
            if embed > rules.max_embed_m {
                bad.push(format!("{}#{} end {k}: embedded {embed:.2} m into tower `{tid}` (max {})", w.id, l.edge, rules.max_embed_m));
            }
        }
    }
    report.push("seams", bad, format!("worst gap {:.3} m, deepest embed {:.2} m", if worst_gap == f64::MIN { 0.0 } else { worst_gap }, worst_embed));

    // Texel density: per material, the spread of medians across pieces and within pieces.
    // Not run in untextured massing mode; textured builds keep the rule unchanged.
    if skip_texel {
        report.not_run("texel_density_uniform", "massing mode: material and texel lints skipped");
    } else {
        let mut bad = Vec::new();
        let mut per_mat: BTreeMap<&str, Vec<[f64; 3]>> = BTreeMap::new();
        for kp in kit.pieces.values() {
            for (m, d) in &kp.texel_density {
                per_mat.entry(m.as_str()).or_default().push(*d);
            }
        }
        let mut summary = Vec::new();
        for (m, ds) in &per_mat {
            let lo = ds.iter().map(|d| d[0]).fold(f64::MAX, f64::min);
            let hi = ds.iter().map(|d| d[2]).fold(f64::MIN, f64::max);
            let mut med: Vec<f64> = ds.iter().map(|d| d[1]).collect();
            med.sort_by(f64::total_cmp);
            let mid = med[med.len() / 2];
            summary.push(format!("{m} {mid:.0} px/m (p5 {lo:.0}, p95 {hi:.0})"));
            if hi / lo.max(1e-9) > rules.texel_spread {
                bad.push(format!("material `{m}`: texel density p95/p5 = {:.2} (max {})", hi / lo.max(1e-9), rules.texel_spread));
            }
            if let Some(km) = kit.materials.get(*m)
                && (mid / km.texel_density_px_per_m - 1.0).abs() > 0.1
            {
                bad.push(format!("material `{m}`: median {mid:.0} px/m vs nominal {:.0}", km.texel_density_px_per_m));
            }
        }
        report.push("texel_density_uniform", bad, summary.join("; "));
    }

    // Grounding: every piece that starts a stack (wall pieces, tower bases) reaches the ground
    // under its whole footprint.
    match ground {
        None => report.not_run("grounded", "no world ground given (--world)"),
        Some(g) => {
            let mut bad = Vec::new();
            let mut worst = f64::MIN;
            for pl in placements {
                let Some(kp) = kit.pieces.get(&pl.piece) else { continue };
                if !(kp.kind.ends_with("footing") || kp.kind == "palisade") {
                    continue;
                }
                let [lo, hi] = kp.bounds_m;
                let yaw = pl.yaw_deg.to_radians();
                let mut lowest_ground = f64::MAX;
                // Round pieces (towers, windmills) stand on their disc, not on the bounding square.
                let round = kp.section.get("radius_m").is_some() || kp.kind.starts_with("windmill");
                for i in 0..=4 {
                    for j in 0..=4 {
                        if round && ((i as f64 - 2.0).powi(2) + (j as f64 - 2.0).powi(2)).sqrt() > 2.0 + 1e-9 {
                            continue;
                        }
                        let lx = lo[0] + (hi[0] - lo[0]) * i as f64 / 4.0;
                        let lz = lo[2] + (hi[2] - lo[2]) * j as f64 / 4.0;
                        let w = rotate(yaw, [lx, 0.0, lz]);
                        lowest_ground = lowest_ground.min(g(pl.origin_m[0] + w[0], pl.origin_m[2] + w[2]));
                    }
                }
                let float = pl.origin_m[1] + lo[1] - lowest_ground;
                worst = worst.max(float);
                if float > rules.max_float_m {
                    bad.push(format!("`{}`: ground drops {float:.2} m below its {} m footing: raise the terrain (`agf arch site`) or change the plan; no taller footings", pl.id, crate::arch_site::MAX_FOOTING_M));
                }
            }
            report.push("grounded", bad, format!("highest base above ground {worst:.2} m (negative = footing below ground)"));
        }
    }
    Ok(())
}

/// Lint report as JSON with a summary line per check.
pub fn report_json(r: &LintReport) -> Value {
    json!({
        "kind": "arch_lint",
        "plan": r.plan,
        "pass": r.pass,
        "checks": r.checks.iter().map(|c: &Check| json!({"rule": c.rule, "status": c.status, "detail": c.detail, "items": c.items})).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{arch_lint, arch_plan};

    fn evidence(ground: f64) -> ArchPlan {
        let v: Value = serde_json::from_str(include_str!("../../../examples/arch/evidence-run.arch.json")).unwrap();
        let mut p = arch_plan::from_value(v).unwrap();
        arch_plan::resolve(&mut p, &|_, _| ground, "flat");
        p
    }

    #[test]
    fn arch_roof_dressing_requests_preserve_tower_roofs_and_flag_hosts() {
        let mut v: Value = serde_json::from_str(include_str!("../../../examples/arch/s02-roof-and-landing.arch.json")).unwrap();
        let flag = json!({
            "at_xz_m": [0.0, 2.0], "pole_height_m": 4.8, "cloth_size_m": [3.0, 1.4],
            "yaw_deg": 12.0, "pole_material": "timber", "cloth_material": "timber",
        });
        let gate = v["gates"].as_array_mut().unwrap().iter_mut().find(|g| g["id"] == "main-gate").unwrap();
        gate.as_object_mut().unwrap().remove("roof");
        gate["flag"] = flag.clone();
        let parapet = v["profiles"]["tower"]["parapet"].clone();
        let keep = v["buildings"].as_array_mut().unwrap().iter_mut().find(|b| b["id"] == "keep").unwrap();
        keep["roof"] = json!({"kind": "crenellated"});
        keep["parapet"] = parapet;
        keep["flag"] = flag.clone();
        v["profiles"]["outer"]["inner_rail"] = json!({"material": "timber", "height_m": 1.1, "post_spacing_m": 1.8});
        let mut p = arch_plan::from_value(v).unwrap();
        arch_plan::resolve(&mut p, &|_, _| 15.0, "flat");
        let i = p.towers.iter().position(|t| t.id == "outer-s2").unwrap();
        let tower_eave = |l: &TowerLayout| l.base_y + f64::from(l.base_h + l.top_h) + l.segments.iter().sum::<f64>();
        let before = tower_eave(&tower_layout(&p).unwrap()[i]);
        p.towers[i].hoarding = true;
        let after = &tower_layout(&p).unwrap()[i];
        assert_eq!(after.top_h, 3);
        assert!((before - tower_eave(after)).abs() < 1e-9);
        let needs = requests(&p).unwrap();
        for (id, kind) in [("gate-main-gate", "gatehouse"), ("bldg-keep", "building")] {
            let req = needs.pieces.iter().find(|q| q.id == id && q.kind == kind).unwrap();
            assert_eq!(req.params["flag"], flag);
        }
        let placed = assemble(&p).unwrap();
        for kind in ["tower_top", "tower_roof"] {
            let req = needs.pieces.iter().find(|q| q.kind == kind && q.params["hoarding"] == true).unwrap();
            assert_eq!(req.params["roof"], "gable");
            assert!(placed.iter().any(|q| q.element == "outer-s2" && q.piece == req.id));
        }
        p.gates.iter_mut().find(|g| g.id == "main-gate").unwrap().flag.as_mut().unwrap().at_xz_m = [100.0, 0.0];
        assert!(arch_plan::validate(&p).unwrap_err().to_string().contains("flagpole must be on the roof deck"));
    }

    #[test]
    fn evidence_plan_lints_clean_and_tiles_on_the_grid() {
        let p = evidence(10.0);
        let r = arch_lint::lint_plan(&p, &TOWER_RADIUS_TIERS_M);
        let failed: Vec<_> = r.checks.iter().filter(|c| c.status == "fail").collect();
        assert!(failed.is_empty(), "{failed:#?}");
        let walls = wall_layout(&p).unwrap();
        assert_eq!(walls.len(), 1);
        let l = &walls[0];
        // Walk 8 m over flat ground at 10 m: the wall pieces stand on the ground line, with a
        // 2 m footing piece (1.5 m rounded up) under them.
        assert_eq!(l.height, 8.0);
        assert!((l.base_y - 10.0).abs() < 1e-9);
        assert_eq!(l.footing_h, 2);
        let covered = l.modules.iter().sum::<u32>() as f64;
        let w = &p.walls[0];
        let len = arch_plan::dist(w.points_m[0], w.points_m[1]);
        // Towers at both ends: the run starts and stops inside their bodies (the rounding
        // overshoot, under 1 m, split between them) - no exposed end.
        let (r0, r1) = (reach_inside_span(&p.towers[0], -0.5, 2.4), reach_inside_span(&p.towers[1], -0.5, 2.4));
        assert!(l.start <= r0 + 1e-9 && l.start >= r0 - 1.0, "start {} reach {r0}", l.start);
        assert!(l.start + covered >= len - r1 - 1e-9 && l.start + covered <= len - r1 + 1.0, "end {} len {len} reach {r1}", l.start + covered);
        let needs = requests(&p).unwrap();
        assert!(needs.pieces.iter().any(|n| n.kind == "tower_roof"));
        assert!(needs.pending.is_empty());
        let placed = assemble(&p).unwrap();
        // Wall pieces face into the ward.
        let first = &placed[0];
        let z = rotate(first.yaw_deg.to_radians(), [0.0, 0.0, 1.0]);
        let n = arch_plan::inward(w, 0);
        assert!(z[0] * n[0] + z[2] * n[1] > 0.99, "local +Z must point into the ward, got {z:?} vs {n:?}");
        // Tower stack is contiguous and tops out at walk + rise (+ roof).
        let tl = &tower_layout(&p).unwrap()[0];
        let top = tl.base_y + (tl.base_h + tl.top_h) as f64 + tl.segments.iter().sum::<f64>();
        assert!(tl.base_y <= 10.0 && tl.base_y > 9.5 - 1e-9, "tower base {}", tl.base_y);
        assert!((top - 22.0).abs() < 1e-9, "tower masonry top {top}");
    }

    #[test]
    fn lint_catches_a_tower_off_the_line_and_a_low_crenel() {
        let mut p = evidence(0.0);
        p.towers[0].projection_m = 9.0;
        p.profiles.get_mut("curtain").unwrap().parapet.as_mut().unwrap().crenel_height_m = 1.5;
        let r = arch_lint::lint_plan(&p, &TOWER_RADIUS_TIERS_M);
        let failed: Vec<&str> = r.checks.iter().filter(|c| c.status == "fail").map(|c| c.rule.as_str()).collect();
        assert!(failed.contains(&"towers_on_wall_line"), "{failed:?}");
        assert!(failed.contains(&"human_scale"), "{failed:?}");
    }

    #[test]
    fn props_place_bounds_centres() {
        let p = evidence(0.0);
        let placed = assemble(&p).unwrap();
        let mut kit = ArchKit { schema: ARCH_KIT_SCHEMA.into(), plan: p.id.clone(), library: "library".into(), materials: BTreeMap::new(), pieces: BTreeMap::new(), tool: Value::Null };
        for pl in &placed {
            kit.pieces.entry(pl.piece.clone()).or_insert(KitPiece {
                kind: "wall".into(),
                params: Value::Null,
                model: pl.piece.clone(),
                bounds_m: [[0.0, 0.0, -0.5], [8.0, 11.9, 2.4]],
                triangles: vec![3, 2, 1],
                files: BTreeMap::new(),
                texel_density: BTreeMap::new(),
                section: Value::Null,
                walkable: Value::Null,
                hulls: json!([{"box": {"min": [0.0, 0.0, -0.5], "max": [8.0, 11.0, 2.4]}}]),
            });
        }
        let props = props(&kit, &placed).unwrap();
        assert_eq!(props.len(), placed.len());
        let y = props[0]["y_m"].as_f64().unwrap();
        assert!((y - placed[0].origin_m[1]).abs() < 1e-9);
        // Hulls arrive in the prop frame: bounds centre x/z (4, 0.95) and bottom y (0).
        let b = &props[0]["hulls"][0]["box"];
        assert_eq!(b["min"], json!([-4.0, 0.0, -1.45]));
        assert_eq!(b["max"], json!([4.0, 11.0, 1.45]));
    }

    #[test]
    fn lint_kit_massing_skips_texel_density_only() {
        let v: Value = serde_json::from_str(include_str!("../../../examples/arch/rivervale-castle.arch.json")).unwrap();
        let mut p = arch_plan::from_value(v).unwrap();
        arch_plan::resolve(&mut p, &|_, _| 20.0, "flat");
        let placed = assemble(&p).unwrap();
        let mut kit = ArchKit {
            schema: ARCH_KIT_SCHEMA.into(),
            plan: p.id.clone(),
            library: ".".into(),
            materials: BTreeMap::from([(
                "stone".into(),
                KitMaterial {
                    pbr: "mat:stone".into(),
                    world_size_m: 2.0,
                    texture_px: 1024,
                    texel_density_px_per_m: 512.0,
                },
            )]),
            pieces: BTreeMap::new(),
            tool: Value::Null,
        };
        for pl in &placed {
            kit.pieces.entry(pl.piece.clone()).or_insert_with(|| KitPiece {
                kind: "wall_run".into(),
                params: Value::Null,
                model: pl.piece.clone(),
                bounds_m: [[0.0, 0.0, 0.0], [4.0, 10.0, 2.0]],
                triangles: vec![12],
                files: BTreeMap::new(),
                // Intentionally bad texel spread (p95/p5 = 4.0 > 1.3).
                texel_density: BTreeMap::from([("stone".into(), [200.0, 512.0, 800.0])]),
                section: Value::Null,
                walkable: Value::Null,
                hulls: Value::Null,
            });
        }
        // Textured lint fails texel_density_uniform.
        let mut r_tex = LintReport::new(&p.id);
        lint_kit(&p, &kit, &placed, Some(&|_, _| 20.0), &mut r_tex).unwrap();
        let tex_check = r_tex.checks.iter().find(|c| c.rule == "texel_density_uniform").unwrap();
        assert_eq!(tex_check.status, "fail");
        // Massing lint skips texel_density_uniform (not_run) while keeping structural checks active.
        let mut r_mass = LintReport::new(&p.id);
        lint_kit_with(&p, &kit, &placed, Some(&|_, _| 20.0), true, &mut r_mass).unwrap();
        let mass_check = r_mass.checks.iter().find(|c| c.rule == "texel_density_uniform").unwrap();
        assert_eq!(mass_check.status, "not_run");
        assert!(r_mass.checks.iter().any(|c| c.rule == "kit_covers_plan" && c.status == "pass"));
        assert!(r_mass.checks.iter().any(|c| c.rule == "seams" && c.status != "not_run"));
    }

    #[test]
    fn castle_roofs_showcase_plan_lints_and_requests_all_roof_and_timber_kinds() {
        let v: Value = serde_json::from_str(include_str!("../../../examples/arch/castle-roofs-showcase.arch.json")).unwrap();
        let mut p = arch_plan::from_value(v).unwrap();
        arch_plan::resolve(&mut p, &|_, _| 10.0, "flat");
        let r = arch_lint::lint_plan(&p, &TOWER_RADIUS_TIERS_M);
        let failed: Vec<_> = r.checks.iter().filter(|c| c.status == "fail").collect();
        assert!(failed.is_empty(), "{failed:#?}");
        let needs = requests(&p).unwrap();
        assert!(needs.pending.is_empty(), "{:?}", needs.pending);
        let ids: Vec<&str> = needs.pieces.iter().map(|pc| pc.id.as_str()).collect();
        // All four parametric tower-top forms on BOTH round and square towers.
        for shape in ["round", "square"] {
            assert!(ids.iter().any(|id| id.starts_with(&format!("tower-{shape}-")) && id.contains("-roof-cone-")), "missing {shape} cone roof: {ids:?}");
            assert!(ids.iter().any(|id| id.starts_with(&format!("tower-{shape}-")) && id.contains("-roof-hip-")), "missing {shape} hip roof: {ids:?}");
            assert!(ids.iter().any(|id| id.starts_with(&format!("tower-{shape}-")) && id.contains("-top-crenellated-")), "missing {shape} crenellated top: {ids:?}");
            assert!(ids.iter().any(|id| id.starts_with(&format!("tower-{shape}-")) && id.contains("-top-hoarding-")), "missing {shape} hoarding gallery top: {ids:?}");
            assert!(ids.iter().any(|id| id.starts_with(&format!("tower-{shape}-")) && id.contains("-roof-hoarding-")), "missing {shape} hoarding gallery roof: {ids:?}");
        }
        assert!(ids.iter().any(|id| id.ends_with("-wd")), "missing ward-door tower base: {ids:?}");
        assert!(needs.pieces.iter().any(|pc| pc.kind == "building" && pc.params.get("gallery").is_some()), "missing hall gallery");
        // Verify canonical castle_stone reference matches assets/materials/castle_stone.json (no per-lane tinting/scaling).
        let stone = &p.materials["stone"];
        assert_eq!(stone.material_def.as_deref(), Some("assets/materials/castle_stone.json"));
        let canonical: Value = serde_json::from_str(include_str!("../../../assets/materials/castle_stone.json")).unwrap();
        assert!((stone.world_size_m - canonical["world_size_m"].as_f64().unwrap()).abs() < 1e-9);
        assert_eq!(stone.normal_strength, canonical["normal_strength"].as_f64());
        assert_eq!(stone.roughness_floor, canonical["roughness_floor"].as_f64());
        assert!(stone.tint.is_none() && stone.target_srgb_median.is_none() && stone.r#macro.is_none());
        // Verify trim is graded to the canonical dressed_trim_cc0 neutral limestone target (no bright yellow contrast).
        let trim = &p.materials["trim"];
        let trim_def = &canonical["dressed_trim_cc0"];
        let trim_tgt: Vec<f64> = trim_def["target_srgb_median"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect();
        assert_eq!(trim.target_srgb_median, Some([trim_tgt[0], trim_tgt[1], trim_tgt[2]]));
        assert_eq!(trim.normal_strength, trim_def["normal_strength"].as_f64());
        assert_eq!(trim.roughness_floor, trim_def["roughness_floor"].as_f64());
        // Verify selective hoardings: only marked outer front wall edge (edge 0) and exactly 2 towers carry hoardings;
        // all other curtain runs remain open stone crenellations.
        let layouts = wall_layout(&p).unwrap();
        assert_eq!(layouts.len(), 8);
        for l in &layouts {
            assert_eq!(l.hoarding, l.edge == 0, "edge {} hoarding mismatch", l.edge);
            assert!(!l.gallery, "edge {} should stay open crenellated without inner wall gallery", l.edge);
        }
        assert!(ids.iter().any(|id| id.starts_with("wall-curtain-") && id.ends_with("-hd")), "missing hoarding wall piece: {ids:?}");
        assert!(ids.iter().any(|id| id.starts_with("wall-curtain-") && !id.ends_with("-hd") && !id.ends_with("-gal")), "missing open-crenellated wall piece: {ids:?}");
        let hoarding_towers = p.towers.iter().filter(|t| t.hoarding || t.roof.kind == RoofKind::Hoarding).count();
        assert_eq!(hoarding_towers, 2, "expected exactly 2 towers with hoardings");
    }

    #[test]
    fn wall_hoarding_edges_validation_checks_bounds_and_profile() {
        let mut p = evidence(10.0);
        // Out-of-range edge fails validation.
        p.walls[0].hoarding_edges = Some(vec![0]);
        assert!(arch_plan::validate(&p).is_err(), "hoarding_edges without profile.hoarding must fail");
        p.profiles.get_mut("curtain").unwrap().hoarding = Some(ap::Hoarding {
            projection_m: 0.85,
            height_m: 2.1,
            roof_height_m: 0.95,
            bracket_spacing_m: 1.3,
            material: "timber".into(),
            roof_material: "roof".into(),
        });
        assert!(arch_plan::validate(&p).is_ok());
        p.walls[0].hoarding_edges = Some(vec![99]);
        assert!(arch_plan::validate(&p).is_err(), "out-of-range hoarding_edges index must fail");
        // Empty list cleanly turns off hoarding on all edges even when profile.hoarding is present.
        p.walls[0].hoarding_edges = Some(vec![]);
        assert!(arch_plan::validate(&p).is_ok());
        let layouts = wall_layout(&p).unwrap();
        assert!(layouts.iter().all(|l| !l.hoarding));
    }
}

#[cfg(test)]
mod palisade_tests {
    use super::*;
    use crate::arch_plan;

    #[test]
    fn palisade_posts_follow_the_ground_module_by_module() {
        let v: Value = serde_json::from_str(include_str!("../../../examples/arch/rivervale-castle.arch.json")).unwrap();
        let mut p = arch_plan::from_value(v).unwrap();
        // A slope along x: 0.5 m per metre.
        arch_plan::resolve(&mut p, &|x, _| x * 0.5, "slope");
        let lay: Vec<_> = wall_layout(&p).unwrap().into_iter().filter(|l| l.palisade).collect();
        assert!(!lay.is_empty());
        for l in &lay {
            assert_eq!(l.modules.len(), 1);
            let pr = &p.profiles["palisade"];
            // Tips stand height_m above the higher end; the foot is at least footing_m below the lower end.
            let w = arch_plan::wall(&p, &l.wall).unwrap();
            let (a, b) = arch_plan::edge(w, l.edge);
            let d = [(b[0] - a[0]) / arch_plan::dist(a, b), (b[1] - a[1]) / arch_plan::dist(a, b)];
            let x0 = a[0] + d[0] * l.start;
            let x1 = a[0] + d[0] * (l.start + l.modules[0] as f64);
            let top = l.base_y + l.height;
            assert!((top - (x0.max(x1) * 0.5 + pr.height_m)).abs() < 0.3, "tips {top} at x {x0}..{x1}");
            assert!(l.base_y <= x0.min(x1) * 0.5 - pr.footing_m + 1e-9);
        }
        let needs = requests(&p).unwrap();
        assert!(needs.pieces.iter().any(|n| n.kind == "palisade"));
        assert!(!needs.pending.iter().any(|s| s.contains("palisade")));
        let placed = assemble(&p).unwrap();
        let mut ids = std::collections::BTreeSet::new();
        assert!(placed.iter().all(|pl| ids.insert(pl.id.clone())), "placement ids unique");
    }
}

#[cfg(test)]
mod glb_tests {
    /// Kit GLBs carry a custom `_MASKS` attribute; the importer must accept it (glTF allows
    /// application-specific attributes prefixed with `_`). Runs when the evidence kit is present.
    #[test]
    fn kit_glb_with_custom_attribute_imports() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.assets/arch-kit/evidence-run/library/arch_evidence-run_wall-curtain-l4-h11/arch_evidence-run_wall-curtain-l4-h11.glb");
        let Ok(bytes) = std::fs::read(&p) else { return };
        let m = crate::model::load_with(&bytes, &crate::model::LoadOptions::default(), |_| anyhow::bail!("no external files")).unwrap();
        assert!(!m.parts.is_empty());
    }
}
