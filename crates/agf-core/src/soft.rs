//! Secondary motion for welded generated meshes (C-0, ADR-026): cloth hems, hair, wing
//! membranes. Generated characters have no cloth or hair bones, so soft regions are found from
//! the skeleton and the bind-pose geometry (or given as data), and driven by small simulations
//! whose results enter skinning as extra palette entries:
//!
//! - `skirt`: a ring of pendulum chains around the pelvis (verlet, fixed 120 Hz tick, distance
//!   constraints, pull back to the animated rest shape, gravity, drag against the wind and the
//!   actor's own motion, pushed out of leg capsules built from the skeleton).
//! - `hair`: a few chains behind the head, same solver.
//! - `flutter`: membrane vertices between finger chains ripple along the wing normal with
//!   seeded noise scaled by airspeed.
//!
//! Each soft vertex keeps its skinning but hands a share `s` (0 at the attachment, 1 at the free
//! edge) to one soft entry: `T(displacement) * anchor palette entry`. The previous-frame palette
//! (motion vectors) therefore covers the secondary motion too.
//!
//! The simulation runs forward from the last evaluated time at a fixed tick (a time jump back,
//! or more than a second ahead, resets it to rest), so for the same sequence of evaluation times
//! the result is identical.
use crate::animation::{Rig, SoftBody};
use crate::mesh::Mesh;
use crate::skeleton::Resolved;
use glam::{Mat4, Vec3};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};

/// Wind at a point and time (m/s, gusts included). Matches `agf_core::wind::WindField::sample`.
pub trait WindSample: Send + Sync {
    fn sample(&self, pos: Vec3, t: f32) -> Vec3;
}
/// Constant wind with a slow seeded gust.
pub struct SimpleWind {
    pub velocity: Vec3,
    pub gust: f32,
}
impl WindSample for SimpleWind {
    fn sample(&self, pos: Vec3, t: f32) -> Vec3 {
        let g = (t * 0.7 + pos.x * 0.05).sin() * 0.5 + (t * 1.9 + pos.z * 0.08).sin() * 0.3;
        self.velocity * (1.0 + self.gust * g)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegionKind {
    Skirt,
    Hair,
    Flutter,
}

/// One soft region (`agf-soft/0.1` file or auto-detected).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegionDesc {
    pub kind: RegionKind,
    /// Number of chains (skirt ring, hair strands) or flutter cells (0 = one per finger).
    #[serde(default)]
    pub chains: usize,
    /// Height band of the region as fractions of the model height (override auto-detection).
    #[serde(default)]
    pub y_range: Option<[f32; 2]>,
    /// Vertices must be at least this many leg/bone radii from the bone axes.
    #[serde(default = "radius_scale")]
    pub min_radius_scale: f32,
    /// Spring back to the animated rest shape (1/s^2), damping (1/s), gravity scale, air drag.
    #[serde(default = "stiffness")]
    pub stiffness: f32,
    #[serde(default = "damping")]
    pub damping: f32,
    #[serde(default = "one")]
    pub gravity: f32,
    #[serde(default = "drag")]
    pub drag: f32,
    /// Flutter amplitude (fraction of the membrane span) and frequency (Hz).
    #[serde(default = "flutter_amp")]
    pub amplitude: f32,
    #[serde(default = "flutter_hz")]
    pub frequency_hz: f32,
    /// Scale on every vertex's soft share.
    #[serde(default = "one")]
    pub softness: f32,
}
fn radius_scale() -> f32 {
    1.3
}
fn stiffness() -> f32 {
    30.0
}
fn damping() -> f32 {
    3.0
}
fn one() -> f32 {
    1.0
}
fn drag() -> f32 {
    0.6
}
fn flutter_amp() -> f32 {
    0.015
}
fn flutter_hz() -> f32 {
    3.0
}
impl RegionDesc {
    pub fn new(kind: RegionKind) -> Self {
        serde_json::from_value(serde_json::json!({ "kind": kind })).expect("defaults")
    }
}

/// `agf-soft/0.1`: the regions of an asset (empty `regions` + `auto` = detect from the skeleton).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SoftDesc {
    #[serde(default)]
    pub schema: String,
    #[serde(default = "yes")]
    pub auto: bool,
    #[serde(default)]
    pub regions: Vec<RegionDesc>,
    #[serde(default = "tick")]
    pub tick_hz: f32,
    #[serde(default)]
    pub seed: u32,
}
fn yes() -> bool {
    true
}
fn tick() -> f32 {
    120.0
}
impl Default for SoftDesc {
    fn default() -> Self {
        serde_json::from_value(serde_json::json!({})).expect("defaults")
    }
}

#[derive(Clone, Debug)]
struct Chain {
    /// Anchor joint node and its palette index.
    node: usize,
    palette: usize,
    /// Rest positions of the points in the anchor's bind frame (scene space at bind / anchor
    /// world at bind); point 0 is pinned.
    rest_local: Vec<Vec3>,
    lengths: Vec<f32>,
    /// Soft palette slot of points 1.. (index into the extra entries).
    slots: Vec<usize>,
    region: usize,
}
#[derive(Clone, Debug)]
struct Cell {
    node: usize,
    palette: usize,
    /// Wing-plane normal at bind (in the anchor's bind frame) and span (scene units).
    normal_local: Vec3,
    span: f32,
    slot: usize,
    region: usize,
    phase: f32,
}
#[derive(Clone, Debug)]
struct Capsule {
    a: usize,
    b: usize,
    radius: f32,
}

#[derive(Clone, Debug, Default)]
struct SimState {
    t: Option<f32>,
    /// World positions and previous positions per chain point.
    pos: Vec<Vec<Vec3>>,
    prev: Vec<Vec<Vec3>>,
    last_actor: Option<Mat4>,
    /// Last displacement of every chain point slot (rig space), for reports and tests.
    disp: Vec<Vec3>,
}

pub struct Soft {
    pub desc: SoftDesc,
    regions: Vec<RegionDesc>,
    chains: Vec<Chain>,
    cells: Vec<Cell>,
    capsules: Vec<Capsule>,
    count: usize,
    bind_world: Vec<Mat4>,
    actor: Mutex<Mat4>,
    wind: Mutex<Option<Arc<dyn WindSample>>>,
    state: Mutex<SimState>,
    /// Soft vertex count per region (for reports).
    pub vertices: Vec<usize>,
}
impl std::fmt::Debug for Soft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Soft").field("chains", &self.chains.len()).field("cells", &self.cells.len()).field("vertices", &self.vertices).finish_non_exhaustive()
    }
}

fn seg_dist(p: Vec3, a: Vec3, b: Vec3) -> (f32, Vec3) {
    let ab = b - a;
    let t = ((p - a).dot(ab) / ab.length_squared().max(1e-12)).clamp(0.0, 1.0);
    let c = a + ab * t;
    (p.distance(c), c)
}
fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

impl Soft {
    /// Detect or apply the regions on `mesh` (rebinding soft vertices to new palette slots) and
    /// return the driver to put on `mesh.rig.soft`.
    pub fn attach(mesh: &mut Mesh, map: &Resolved, desc: SoftDesc) -> anyhow::Result<Arc<Soft>> {
        let rig = mesh.rig.as_ref().ok_or_else(|| anyhow::anyhow!("soft regions need a rigged mesh"))?;
        let bind_world = rig.world(&rig.rest_pose());
        let pos = |i: usize| bind_world[i].w_axis.truncate();
        let pal_of = |node: usize| rig.bindings.iter().position(|b| b.0 == node).map(|i| i + 1);
        let up = map.up;
        let fwd = map.forward;
        let left = up.cross(fwd).normalize();
        let lo = Vec3::from(mesh.bounds[0]);
        let ext = Vec3::from(mesh.bounds[1]) - lo;
        let to_scene = |p: [f32; 3]| lo + Vec3::from(p) * ext;
        let height = ext.dot(up).abs().max(1e-6);
        let base_y = lo.dot(up);
        let mut regions = desc.regions.clone();
        if regions.is_empty() && desc.auto {
            if map.arms.iter().any(Option::is_some) && map.legs.iter().all(|l| l.len() >= 3) {
                regions.push(RegionDesc { chains: 12, ..RegionDesc::new(RegionKind::Skirt) });
                // Hair is NOT auto-detected: on a welded mesh "behind the head joint" is mostly
                // the skull, so simulating it deforms the head (seen in the first playable build).
                // Long hair, ponytails or hoods are opted in per asset with an explicit `hair`
                // region and `y_range` in the manifest.
            }
            if map.wings.iter().any(Option::is_some) {
                regions.push(RegionDesc::new(RegionKind::Flutter));
            }
        }
        // Dominant joint node per vertex (palette index -> node).
        let node_of_slot = |slot: u16| rig.bindings.get((slot as usize).wrapping_sub(1)).map(|b| b.0);
        // Leg capsules: hip -> knee -> ankle with radius = median vertex distance of the leg.
        let mut capsules = Vec::new();
        for leg in &map.legs {
            if leg.len() < 3 {
                continue;
            }
            for k in 0..2 {
                let (a, b) = (leg[k], leg[k + 1]);
                let mut d: Vec<f32> = mesh
                    .parts
                    .iter()
                    .flat_map(|p| p.vertices.iter())
                    .filter(|v| node_of_slot(v.joints[0]) == Some(a) && v.weights[0] > 0.6)
                    .map(|v| seg_dist(to_scene(v.position), pos(a), pos(b)).0)
                    .collect();
                d.sort_by(f32::total_cmp);
                let r = d.get(d.len() / 2).copied().unwrap_or(0.05 * height);
                capsules.push(Capsule { a, b, radius: r });
            }
        }
        let mut chains: Vec<Chain> = Vec::new();
        let mut cells: Vec<Cell> = Vec::new();
        let mut count = 0usize;
        // Per vertex: (part, index, slot, share)
        let mut rebind: Vec<(usize, usize, usize, f32)> = Vec::new();
        let mut vertices = vec![0usize; regions.len()];
        for (ri, r) in regions.iter().enumerate() {
            match r.kind {
                RegionKind::Skirt => {
                    let pelvis = map.pelvis;
                    let Some(anchor_pal) = pal_of(pelvis) else { continue };
                    let py = pos(pelvis).dot(up);
                    let knee_y = map.legs.iter().filter_map(|l| l.get(1)).map(|&k| pos(k).dot(up)).fold(py, f32::min);
                    let [y0, y1] = r.y_range.map(|[a, b]| [base_y + a * height, base_y + b * height]).unwrap_or([knee_y - 0.25 * (py - knee_y), py - 0.05 * (py - knee_y)]);
                    let arms: Vec<usize> = map.arms.iter().flatten().flat_map(|(a, f)| a.iter().copied().chain(f.iter().flatten().copied())).collect();
                    let n = r.chains.max(3);
                    let centre = pos(pelvis);
                    let angle = |p: Vec3| {
                        let d = p - centre;
                        d.dot(left).atan2(d.dot(fwd))
                    };
                    let mut cand: Vec<(usize, usize, Vec3)> = Vec::new();
                    for (pi, part) in mesh.parts.iter().enumerate() {
                        for (vi, v) in part.vertices.iter().enumerate() {
                            let p = to_scene(v.position);
                            let y = p.dot(up);
                            if y < y0 || y > y1 || node_of_slot(v.joints[0]).is_some_and(|n| arms.contains(&n)) {
                                continue;
                            }
                            let near = capsules.iter().map(|c| seg_dist(p, pos(c.a), pos(c.b)).0 / c.radius).fold(f32::INFINITY, f32::min);
                            if near >= r.min_radius_scale {
                                cand.push((pi, vi, p));
                            }
                        }
                    }
                    if cand.len() < 16 {
                        continue;
                    }
                    let bottom = cand.iter().map(|c| c.2.dot(up)).fold(f32::INFINITY, f32::min);
                    let top = y1;
                    let first = chains.len();
                    for k in 0..n {
                        let a = std::f32::consts::TAU * k as f32 / n as f32 - std::f32::consts::PI;
                        let dir = fwd * a.cos() + left * a.sin();
                        // Radius from the candidates in this sector near the hem.
                        let near: Vec<f32> = cand
                            .iter()
                            .filter(|c| {
                                let d = (angle(c.2) - a + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
                                d.abs() < std::f32::consts::PI / n as f32
                            })
                            .map(|c| {
                                let d = c.2 - centre;
                                (d - up * d.dot(up)).length()
                            })
                            .collect();
                        let rad = if near.is_empty() { 0.15 * height } else { near.iter().sum::<f32>() / near.len() as f32 };
                        let pts = [top, (top + bottom) * 0.5, bottom].map(|y| centre + dir * rad + up * (y - centre.dot(up)));
                        let inv = bind_world[pelvis].inverse();
                        let rest_local: Vec<Vec3> = pts.iter().map(|p| inv.transform_point3(*p)).collect();
                        let lengths = pts.windows(2).map(|w| w[0].distance(w[1])).collect();
                        chains.push(Chain { node: pelvis, palette: anchor_pal, rest_local, lengths, slots: vec![count, count + 1], region: ri });
                        count += 2;
                    }
                    for (pi, vi, p) in cand {
                        let a = angle(p);
                        let k = (((a + std::f32::consts::PI) / std::f32::consts::TAU * n as f32).round() as usize) % n;
                        let u = ((top - p.dot(up)) / (top - bottom).max(1e-6)).clamp(0.0, 1.0);
                        let c = &chains[first + k];
                        let slot = if u < 0.5 { c.slots[0] } else { c.slots[1] };
                        rebind.push((pi, vi, slot, smooth(u * 1.25) * r.softness));
                        vertices[ri] += 1;
                    }
                }
                RegionKind::Hair => {
                    let Some(head) = map.head else { continue };
                    let Some(anchor_pal) = pal_of(head) else { continue };
                    let neck_y = map.neck.first().map_or(pos(head).dot(up) - 0.05 * height, |&n| pos(n).dot(up));
                    let hp = pos(head);
                    let mut cand = Vec::new();
                    for (pi, part) in mesh.parts.iter().enumerate() {
                        for (vi, v) in part.vertices.iter().enumerate() {
                            let p = to_scene(v.position);
                            let dom = node_of_slot(v.joints[0]);
                            if dom != Some(head) && !map.neck.iter().any(|n| dom == Some(*n)) {
                                continue;
                            }
                            // Behind the head joint and above the neck base.
                            if (p - hp).dot(fwd) < -0.02 * height && p.dot(up) > neck_y {
                                cand.push((pi, vi, p));
                            }
                        }
                    }
                    if cand.len() < 8 {
                        continue;
                    }
                    let top = cand.iter().map(|c| c.2.dot(up)).fold(f32::NEG_INFINITY, f32::max);
                    let bottom = cand.iter().map(|c| c.2.dot(up)).fold(f32::INFINITY, f32::min);
                    let n = r.chains.max(1);
                    let first = chains.len();
                    let lat: Vec<f32> = cand.iter().map(|c| (c.2 - hp).dot(left)).collect();
                    let (lmin, lmax) = lat.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |a, v| (a.0.min(*v), a.1.max(*v)));
                    let back = cand.iter().map(|c| (c.2 - hp).dot(fwd)).fold(0.0, f32::min);
                    for k in 0..n {
                        let l = lmin + (lmax - lmin) * (k as f32 + 0.5) / n as f32;
                        let pts = [top, bottom].map(|y| hp + left * l + fwd * back + up * (y - hp.dot(up)));
                        let inv = bind_world[head].inverse();
                        chains.push(Chain {
                            node: head,
                            palette: anchor_pal,
                            rest_local: pts.iter().map(|p| inv.transform_point3(*p)).collect(),
                            lengths: vec![pts[0].distance(pts[1])],
                            slots: vec![count],
                            region: ri,
                        });
                        count += 1;
                    }
                    for ((pi, vi, p), l) in cand.into_iter().zip(lat) {
                        let k = (((l - lmin) / (lmax - lmin).max(1e-6) * n as f32) as usize).min(n - 1);
                        let u = ((top - p.dot(up)) / (top - bottom).max(1e-6)).clamp(0.0, 1.0);
                        rebind.push((pi, vi, chains[first + k].slots[0], smooth(u) * r.softness));
                        vertices[ri] += 1;
                    }
                }
                RegionKind::Flutter => {
                    for (arm, fingers) in map.wings.iter().flatten() {
                        // Bones of this wing and the plane normal at bind.
                        let bones: Vec<(usize, usize)> = arm
                            .windows(2)
                            .map(|w| (w[0], w[1]))
                            .chain(fingers.iter().flat_map(|f| std::iter::once(*arm.last().unwrap()).chain(f.iter().copied()).collect::<Vec<_>>().windows(2).map(|w| (w[0], w[1])).collect::<Vec<_>>()))
                            .collect();
                        let wrist = *arm.last().unwrap();
                        let shoulder = arm[0];
                        let span = fingers.iter().filter_map(|f| f.last()).map(|&t| pos(t).distance(pos(shoulder))).fold(0.0, f32::max);
                        let a = (pos(wrist) - pos(shoulder)).normalize_or_zero();
                        let tips: Vec<Vec3> = fingers.iter().filter_map(|f| f.last()).map(|&t| pos(t)).collect();
                        let b = tips.iter().fold(Vec3::ZERO, |s, t| s + (*t - pos(wrist))).normalize_or_zero();
                        let mut normal = a.cross(b).normalize_or(up);
                        if normal.dot(up) < 0.0 {
                            normal = -normal;
                        }
                        let members: Vec<usize> = arm.iter().copied().chain(fingers.iter().flatten().copied()).collect();
                        let mut cand = Vec::new();
                        for (pi, part) in mesh.parts.iter().enumerate() {
                            for (vi, v) in part.vertices.iter().enumerate() {
                                let Some(dom) = node_of_slot(v.joints[0]) else { continue };
                                if !members.contains(&dom) {
                                    continue;
                                }
                                let p = to_scene(v.position);
                                let d = bones.iter().map(|(x, y)| seg_dist(p, pos(*x), pos(*y)).0).fold(f32::INFINITY, f32::min);
                                if d > 0.03 * span {
                                    cand.push((pi, vi, dom, d));
                                }
                            }
                        }
                        if cand.is_empty() {
                            continue;
                        }
                        let dmax = cand.iter().map(|c| c.3).fold(0.0, f32::max);
                        // One cell per finger chain root (or the wrist); vertices go to the cell
                        // of their dominant joint's finger.
                        let roots: Vec<usize> = if fingers.is_empty() { vec![wrist] } else { fingers.iter().map(|f| f[0]).collect() };
                        let first = cells.len();
                        for (k, &root) in roots.iter().enumerate() {
                            let Some(p) = pal_of(root) else { continue };
                            let inv = bind_world[root].inverse();
                            cells.push(Cell { node: root, palette: p, normal_local: inv.transform_vector3(normal), span, slot: count, region: ri, phase: k as f32 * 0.37 + first as f32 * 0.21 });
                            count += 1;
                        }
                        for (pi, vi, dom, d) in cand {
                            let k = fingers.iter().position(|f| f.contains(&dom)).unwrap_or(0).min(cells.len() - first - 1);
                            rebind.push((pi, vi, cells[first + k].slot, smooth(d / dmax.max(1e-6)) * r.softness));
                            vertices[ri] += 1;
                        }
                    }
                }
            }
        }
        // Rebind: the soft slot replaces the smallest influence; others scale by (1 - s).
        let base = rig.bindings.len() + 1;
        for (pi, vi, slot, s) in rebind {
            let s = s.clamp(0.0, 1.0);
            if s <= 1e-3 {
                continue;
            }
            let v = &mut mesh.parts[pi].vertices[vi];
            let k = (0..4).min_by(|a, b| v.weights[*a].total_cmp(&v.weights[*b])).unwrap();
            v.weights[k] = 0.0;
            let sum: f32 = v.weights.iter().sum();
            for w in &mut v.weights {
                *w *= (1.0 - s) / sum.max(1e-6);
            }
            v.weights[k] = s;
            v.joints[k] = (base + slot) as u16;
        }
        Ok(Arc::new(Soft {
            desc,
            regions,
            chains,
            cells,
            capsules,
            count,
            bind_world,
            actor: Mutex::new(Mat4::IDENTITY),
            wind: Mutex::new(None),
            state: Mutex::new(SimState::default()),
            vertices,
        }))
    }

    /// World transform of the actor (for inertia and wind); default identity.
    pub fn set_actor_transform(&self, m: Mat4) {
        *self.actor.lock().unwrap_or_else(|e| e.into_inner()) = m;
    }
    /// Last secondary displacement per extra slot (rig space).
    pub fn displacements(&self) -> Vec<Vec3> {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).disp.clone()
    }
    pub fn set_wind(&self, wind: Option<Arc<dyn WindSample>>) {
        *self.wind.lock().unwrap_or_else(|e| e.into_inner()) = wind;
    }

    /// Animated target positions (world) of every chain point.
    fn targets(&self, world: &[Mat4], actor: Mat4) -> Vec<Vec<Vec3>> {
        self.chains
            .iter()
            .map(|c| {
                let m = actor * world[c.node] * self.bind_world[c.node].inverse() * self.bind_world[c.node];
                c.rest_local.iter().map(|p| m.transform_point3(*p)).collect()
            })
            .collect()
    }
}

impl SoftBody for Soft {
    fn count(&self) -> usize {
        self.count
    }
    fn extra(&self, rig: &Rig, world: &[Mat4], palette: &[Mat4], seconds: f32) -> Vec<Mat4> {
        let actor = *self.actor.lock().unwrap_or_else(|e| e.into_inner());
        let wind = self.wind.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let targets = self.targets(world, actor);
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let dt = 1.0 / self.desc.tick_hz.max(30.0);
        let reset = match s.t {
            None => true,
            Some(t0) => seconds < t0 || seconds - t0 > 1.0,
        };
        if reset || s.pos.len() != targets.len() {
            s.pos = targets.clone();
            s.prev = targets.clone();
            s.t = Some(seconds);
            s.last_actor = Some(actor);
        }
        let t0 = s.t.unwrap();
        let steps = ((seconds - t0) / dt).floor() as usize;
        let caps: Vec<(Vec3, Vec3, f32)> = self
            .capsules
            .iter()
            .map(|c| (actor.transform_point3(world[c.a].w_axis.truncate()), actor.transform_point3(world[c.b].w_axis.truncate()), c.radius * actor.x_axis.truncate().length()))
            .collect();
        let up = Vec3::Y;
        for k in 0..steps {
            let tt = t0 + (k + 1) as f32 * dt;
            for (ci, c) in self.chains.iter().enumerate() {
                let r = &self.regions[c.region];
                for i in 1..c.rest_local.len() {
                    let p = s.pos[ci][i];
                    let v = (p - s.prev[ci][i]) / dt;
                    let w = wind.as_ref().map_or(Vec3::ZERO, |w| w.sample(p, tt));
                    let acc = -up * 9.81 * r.gravity * 0.3 + (targets[ci][i] - p) * r.stiffness + (w - v) * r.drag - v * r.damping;
                    let next = p + v * dt + acc * dt * dt;
                    s.prev[ci][i] = p;
                    s.pos[ci][i] = next;
                }
                s.pos[ci][0] = targets[ci][0];
                s.prev[ci][0] = targets[ci][0];
                // Distance constraints (two passes) and capsule push-out.
                for _ in 0..2 {
                    for i in 1..c.rest_local.len() {
                        let a = s.pos[ci][i - 1];
                        let b = s.pos[ci][i];
                        let d = b - a;
                        let len = c.lengths[i - 1];
                        s.pos[ci][i] = a + d.normalize_or(-up) * len;
                    }
                    for i in 1..c.rest_local.len() {
                        for (a, b, rad) in &caps {
                            let (dist, cp) = seg_dist(s.pos[ci][i], *a, *b);
                            if dist < rad * 1.1 {
                                s.pos[ci][i] = cp + (s.pos[ci][i] - cp).normalize_or(-up) * rad * 1.1;
                            }
                        }
                    }
                }
            }
        }
        s.t = Some(t0 + steps as f32 * dt);
        s.last_actor = Some(actor);
        // Extra palette entries: displacement (target -> simulated), brought into the rig's
        // scene space and then the normalised mesh space, applied after the anchor's entry.
        let to_rig = actor.inverse();
        let mut out = vec![Mat4::IDENTITY; self.count];
        s.disp = vec![Vec3::ZERO; self.count];
        for (ci, c) in self.chains.iter().enumerate() {
            for (j, &slot) in c.slots.iter().enumerate() {
                let d = to_rig.transform_vector3(s.pos[ci][j + 1] - targets[ci][j + 1]);
                s.disp[slot] = d;
                out[slot] = rig.normalize * Mat4::from_translation(d) * rig.denormalize * palette[c.palette];
            }
        }
        for c in &self.cells {
            let r = &self.regions[c.region];
            let normal = world[c.node].transform_vector3(c.normal_local).normalize_or(Vec3::Y);
            let x = seconds * r.frequency_hz + c.phase;
            let wave = (x * std::f32::consts::TAU).sin() * 0.6 + (x * 2.3 * std::f32::consts::TAU + 1.3).sin() * 0.4;
            let d = normal * wave * r.amplitude * c.span;
            out[c.slot] = rig.normalize * Mat4::from_translation(d) * rig.denormalize * palette[c.palette];
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::{Material, Part, Vertex};

    /// The synthetic winged rig dressed with a flat membrane between the left fingers.
    fn winged_mesh() -> (Mesh, Resolved) {
        let (rig, ids) = crate::synthetic_rig::winged();
        let map = crate::skeleton::auto_map(&rig, "w").unwrap().resolve(&rig).unwrap();
        let world = rig.world(&rig.rest_pose());
        let slot = |node: usize| (rig.bindings.iter().position(|b| b.0 == node).unwrap() + 1) as u16;
        let mut vertices = Vec::new();
        let tips = [ids.tips_l[0], ids.tips_l[1]];
        let roots: Vec<usize> = tips.iter().map(|t| rig.nodes[*t].parent.unwrap()).collect();
        for k in 0..=10 {
            let f = k as f32 / 10.0;
            let p = world[tips[0]].w_axis.truncate().lerp(world[tips[1]].w_axis.truncate(), f) * 0.7 + world[ids.wing_l[2]].w_axis.truncate() * 0.3;
            vertices.push(Vertex { tangent: [1.0, 0.0, 0.0, 1.0], uv1: [0.0; 2], joints: [slot(roots[0]), 0, 0, 0], weights: [1.0, 0.0, 0.0, 0.0], position: ((p + Vec3::new(2.0, 0.0, 1.0)) / Vec3::new(4.0, 2.0, 3.0)).to_array(), normal: [0.0, 1.0, 0.0], uv: [0.0; 2] });
        }
        let mut rig = rig;
        // Mesh bounds map unit positions to scene space: lo = (-2, 0, -1), extent (4, 2, 3).
        rig.normalize = (Mat4::from_translation(Vec3::new(-2.0, 0.0, -1.0)) * Mat4::from_scale(Vec3::new(4.0, 2.0, 3.0))).inverse();
        rig.denormalize = rig.normalize.inverse();
        let mesh = Mesh { rig: Some(rig), parts: vec![Part { weather_masks: None, vertices, indices: vec![0, 1, 2], material: Material::default() }], bounds: [[-2.0, 0.0, -1.0], [2.0, 2.0, 2.0]], ..Default::default() };
        (mesh, map)
    }

    #[test]
    fn membranes_flutter_through_the_palette_and_weights_stay_normalised() {
        let (mut mesh, map) = winged_mesh();
        let soft = Soft::attach(&mut mesh, &map, SoftDesc::default()).unwrap();
        assert!(soft.vertices.iter().sum::<usize>() > 0, "{soft:?}");
        assert!(mesh.parts[0].vertices.iter().all(|v| (v.weights.iter().sum::<f32>() - 1.0).abs() < 1e-5));
        mesh.rig.as_mut().unwrap().soft = Some(soft.clone());
        let rig = mesh.rig.as_ref().unwrap();
        assert_eq!(rig.palette_len(), rig.bindings.len() + 1 + soft.count());
        let a = rig.palette(None, 0.1);
        let b = rig.palette(None, 0.2);
        assert_eq!(a.len(), rig.palette_len());
        let n = rig.bindings.len() + 1;
        assert!(a[n..].iter().zip(&b[n..]).any(|(x, y)| !x.abs_diff_eq(*y, 1e-6)), "membrane entries must move");
        // The skeleton entries are untouched by the soft layer.
        assert_eq!(&a[..n], &rig.palette_of(&rig.rest_pose())[..]);
    }

    #[test]
    fn chains_lag_while_moving_settle_after_a_stop_and_stay_bounded() {
        let (mut mesh, map) = winged_mesh();
        let mut soft = Soft::attach(&mut mesh, &map, SoftDesc { auto: false, ..SoftDesc::default() }).unwrap();
        assert_eq!(soft.count(), 0);
        let rig = mesh.rig.as_ref().unwrap();
        let world = rig.world(&rig.rest_pose());
        let pelvis = map.pelvis;
        let inv = world[pelvis].inverse();
        let p0 = world[pelvis].w_axis.truncate();
        let s = Arc::get_mut(&mut soft).unwrap();
        s.regions.push(RegionDesc::new(RegionKind::Hair));
        let pal_idx = rig.bindings.iter().position(|b| b.0 == pelvis).unwrap() + 1;
        s.chains.push(Chain { node: pelvis, palette: pal_idx, rest_local: vec![inv.transform_point3(p0), inv.transform_point3(p0 - Vec3::Y * 0.5)], lengths: vec![0.5], slots: vec![0], region: 0 });
        s.count = 1;
        let pal = rig.palette_of(&rig.rest_pose());
        let mut lag = 0.0f32;
        let mut runs = Vec::new();
        for pass in 0..2 {
            let mut trace = Vec::new();
            for i in 0..300 {
                let _ = pass;
                let t = i as f32 / 60.0;
                let local = i as f32 / 60.0;
                let x = if local < 2.0 { local * 3.0 } else { 6.0 };
                soft.set_actor_transform(Mat4::from_translation(Vec3::X * x));
                let e = soft.extra(rig, &world, &pal, t);
                assert!(e[0].is_finite());
                let d = soft.displacements()[0];
                assert!(d.length() < 0.5 + 1e-3, "chain stretched: {d}");
                if (1.0..2.0).contains(&local) {
                    lag = lag.max(-d.x);
                }
                trace.push(d);
            }
            runs.push(trace);
        }
        assert!(lag > 0.01, "the free end must trail while moving: {lag}");
        let end = runs[0].last().unwrap();
        assert!(end.length() < 0.1 * lag + 0.02, "settles after the stop: {end}");
        // Determinism: the same evaluation times (the jump back resets) give the same result.
        assert_eq!(runs[0], runs[1]);
    }
}
