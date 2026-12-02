//! GPU feature-ON vs feature-OFF review of S2+S2b perch acts in `castle-dragon` (`dragon_orbit`
//! plus a perch close-up) with `wyvern_rig_v2` on the gatehouse roof.
//!
//! Usage: cargo run --release -p agf-client --features review --example perch_castle_review
//!        -- OUT wyvern_rig_v2.glb r8_shot_b PATH_TO_MODEL_LIBRARY

use agf_client::{
    Mode, Shape,
    outdoor_world::RivervaleWorld,
    scene_gate::GateCamera,
    shot_look, startup, world_builder,
};
use agf_core::{
    Placement,
    animation::{Pose, PoseDriver, Rig},
    flight::{FlightDriver, FlightParams, FlightState, StateKey},
    mesh::Mesh,
    perch_acts::{
        PerchActClip, PerchActConfig, PerchActKind, PerchActLintLimits, PerchRigInfo,
        ScratchEffector, bake_perch_act_with_mesh, head_snout_tip_rig, lint_perch_act_with_mesh,
        measure_foot_mesh_contact,
    },
    skeleton::SkeletonMap,
};
use agf_render::{AutoExposure, Renderer, Temporal};
use anyhow::{Context, Result, bail, ensure};
use glam::{Mat3, Mat4, Vec3};
use image::{Rgb, RgbImage, codecs::jpeg::JpegEncoder};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

#[path = "perch_castle_review/r8_grounding.rs"]
mod r8_grounding;
#[path = "perch_castle_review/review_library.rs"]
mod review_library;

const SIZE: [u32; 2] = [1280, 720];
const LOOP_SIZE: [u32; 2] = [854, 480];
const LOOP_FPS: u32 = 24;
const LOOP_SECONDS: u32 = 3;
const CONTACT_FPS: u32 = 20;
const CONTACT_FRAMES: u32 = 24;
const R7_SHOT_B_FPS: u32 = 24;
const R7_SHOT_B_FRAMES: u32 = 36;
const R7_SHOT_B_STILL_T: f32 = 1.375;
const STILL_T: f32 = 1.80;
const SIDE_MARGIN: f32 = 0.15;
/// Round-6 contact review camera (`scratch_contact`): eye-to-subject distances tried, per-edge
/// margin and minimum/target height share for the head + scratching limb, and the minimum share
/// of open sky in the coarse band around them.
const CONTACT_DISTANCES_M: [f32; 3] = [8.0, 10.0, 12.0];
const CONTACT_MARGIN: f32 = 0.05;
const CONTACT_MIN_FILL: f32 = 0.40;
const CONTACT_TARGET_FILL: f32 = 0.62;
const CONTACT_MIN_SKY: f32 = 0.95;
const CONTACT_RASTER: [usize; 2] = [192, 108];
const CONTACT_RING_PX: usize = 6;
const CONTACT_NEAR_M: f32 = 0.1;
const MIN_SIDE_TILT_DEG: f64 = 15.0;
const WORLD_PATH: &str = "examples/worlds/castle-dragon.world.json";
const SHOWCASE_MANIFEST_SHA256: &str =
    "fdc50f4eb4a3d4c24dc34bc46af8aa22a4b3508f1ae36971e9d830d15a30fcd2";
const DONJON_MANIFEST_SHA256: &str =
    "b56268feb8d444333425c80cdd6191dbd039398b3d7a32b2bc2fc64d9fca1a1e";
const DONJON_ID: &str = "castle_flat_top_donjon";
const TARGET_SIZE_M: f32 = 16.0;
const WORLD_TIME_S: f32 = 4.0;
/// Flat crenellated stone roof of `gatehouse` in `rivervale-castle.plan.json` (9 m x 6 m deck,
/// unobstructed from `dragon_orbit` with the keep rising behind).
const PERCH_XZ: [f32; 2] = [54.87, 1.25];
const PERCH_FALLBACK_Y: f32 = 26.88;
const PERCH_YAW_DEG: f32 = -15.0;

const WYVERN_V2_SKELETON_JSON: &str = r#"{
  "schema": "agf-skeleton-map/0.1",
  "asset": "wyvern_rig_v2",
  "kind": "winged",
  "forward": [1.0, 0.0, 0.0],
  "up": [0.0, 1.0, 0.0],
  "root": "tripo::Root",
  "pelvis": "tripo::Spine_0",
  "spine": ["tripo::Spine_0", "tripo::Spine_1"],
  "neck": ["bone_3", "bone_4", "bone_5", "bone_6"],
  "head": "bone_7",
  "jaw": null,
  "wing_l": {
    "arm": ["bone_9", "bone_10", "bone_11", "bone_12"],
    "fingers": [["bone_13", "bone_14"], ["bone_15", "bone_16"]]
  },
  "wing_r": {
    "arm": ["tripo::Spine_2", "bone_19", "bone_20", "bone_21"],
    "fingers": [["bone_22", "bone_23"], ["bone_24", "bone_25"]]
  },
  "leg_l": [
    "tripo::0_Left_Limb_0",
    "tripo::0_Left_Limb_1",
    "tripo::0_Left_Limb_2",
    "tripo::0_Left_Limb_3",
    "rigfix::L_Toe1_Toe",
    "rigfix::L_Toe1_Claw"
  ],
  "leg_r": [
    "bone_35",
    "tripo::0_Right_Limb_0",
    "tripo::0_Right_Limb_1",
    "tripo::0_Right_Limb_2",
    "rigfix::R_Toe1_Toe",
    "rigfix::R_Toe1_Claw"
  ],
  "tail": [
    "bone_41", "bone_42", "tripo::Tail_0", "tripo::Tail_1", "tripo::Tail_2",
    "tripo::Tail_3", "tripo::Tail_4", "tripo::Tail_5", "tripo::Tail_6",
    "tripo::Tail_7", "tripo::Tail_8", "tripo::Tail_9", "tripo::Tail_10",
    "tripo::Tail_11", "tripo::Tail_12"
  ],
  "unassigned": [
    "bone_8",
    "rigfix::L_Toe0_Toe", "rigfix::L_Toe0_Claw",
    "rigfix::R_Toe0_Toe", "rigfix::R_Toe0_Claw",
    "rigfix::L_Toe2_Toe", "rigfix::L_Toe2_Claw",
    "rigfix::R_Toe2_Toe", "rigfix::R_Toe2_Claw",
    "rigfix::L_Toe3_Toe", "rigfix::L_Toe3_Claw",
    "rigfix::R_Toe3_Toe", "rigfix::R_Toe3_Claw"
  ],
  "proposed_by": "wyvern_v2 reviewed preset",
  "reviewed": true
}"#;

#[derive(Debug)]
struct SharedPoseDriver(Arc<Mutex<Pose>>);

impl PoseDriver for SharedPoseDriver {
    fn drive(&self, _rig: &Rig, _seconds: f32, pose: &mut Pose) {
        if let Ok(guard) = self.0.lock() {
            *pose = guard.clone();
        }
    }
}

fn resolve_model(name: &str) -> Result<PathBuf> {
    let direct = PathBuf::from(name);
    if direct.is_file() {
        return Ok(direct);
    }
    let mut dirs = vec![PathBuf::from("."), PathBuf::from("examples/worlds")];
    if let Ok(extra) = std::env::var("AGF_ASSET_PATH") {
        let sep = if cfg!(windows) { ';' } else { ':' };
        for raw in extra.split(sep).filter(|s| !s.is_empty()) {
            let p = PathBuf::from(raw);
            dirs.push(p.join("models"));
            dirs.push(p);
        }
    }
    let mut candidates = vec![name.to_owned()];
    if !name.ends_with(".glb") && !name.ends_with(".gltf") {
        candidates.push(format!("{name}.glb"));
    }
    for dir in &dirs {
        for cand in &candidates {
            let p = dir.join(cand);
            if p.is_file() {
                return Ok(p);
            }
        }
    }
    bail!("could not locate {name} ({candidates:?}) in {dirs:?} (set AGF_ASSET_PATH)")
}

fn apply_world(renderer: &mut Renderer, world: &RivervaleWorld) {
    renderer.set_clouds(world.clouds);
    renderer.set_cloud_occluders(&world.actor_spheres());
    renderer.set_outdoor(Some(Arc::clone(&world.outdoor)));
    renderer.set_surface(world.surface.clone());
    renderer.environment = Some(world.environment);
    renderer.clear_rgba = [0.02, 0.03, 0.05, 1.0];
    renderer.set_lighting_ext(world.lighting_ext.clone());
    renderer.set_post_fx(world.post_fx);
    renderer.set_vfx(world.base_vfx.clone());
}

fn ray_triangle_y_any(px: f32, pz: f32, a: Vec3, b: Vec3, c: Vec3) -> Option<f32> {
    let v0x = b.x - a.x;
    let v0z = b.z - a.z;
    let v1x = c.x - a.x;
    let v1z = c.z - a.z;
    let det = v0x * v1z - v1x * v0z;
    if det.abs() <= 1e-8 {
        return None;
    }
    let dx = px - a.x;
    let dz = pz - a.z;
    let u = (dx * v1z - v1x * dz) / det;
    let v = (v0x * dz - dx * v0z) / det;
    if u >= -1e-4 && v >= -1e-4 && (u + v) <= 1.0 + 1e-4 {
        Some(a.y + u * (b.y - a.y) + v * (c.y - a.y))
    } else {
        None
    }
}

/// Scan the `gatehouse` mesh (or nearby castle shapes) on a 0.35 m XZ grid to find the centre
/// and exact surface Y of the widest flat horizontal stone deck (radius >= 1.2 m, relief < 0.25 m).
fn find_flat_gatehouse_deck(shapes: &[Shape], hint_xz: [f32; 2]) -> (Vec3, Value) {
    let mut tris: Vec<([Vec3; 3], f32, f32, f32, f32)> = Vec::new();
    let mut matched_ids: Vec<String> = Vec::new();
    let (rx_min, rx_max) = (hint_xz[0] - 8.0, hint_xz[0] + 8.0);
    let (rz_min, rz_max) = (hint_xz[1] - 8.0, hint_xz[1] + 8.0);
    for s in shapes {
        if s.object.as_deref() == Some("dragon") {
            continue;
        }
        let Some(mesh) = &s.placement.mesh else {
            continue;
        };
        let is_gate = s
            .object
            .as_deref()
            .is_some_and(|id| id.ends_with("/gatehouse"));
        let lo = Vec3::from(s.min);
        let sz = Vec3::from(s.max) - lo;
        let mut bx_min = f32::INFINITY;
        let mut bx_max = f32::NEG_INFINITY;
        let mut by_min = f32::INFINITY;
        let mut by_max = f32::NEG_INFINITY;
        let mut bz_min = f32::INFINITY;
        let mut bz_max = f32::NEG_INFINITY;
        for cx in [lo.x, lo.x + sz.x] {
            for cy in [lo.y, lo.y + sz.y] {
                for cz in [lo.z, lo.z + sz.z] {
                    let wp = s.placement.model.transform_point3(Vec3::new(cx, cy, cz));
                    bx_min = bx_min.min(wp.x);
                    bx_max = bx_max.max(wp.x);
                    by_min = by_min.min(wp.y);
                    by_max = by_max.max(wp.y);
                    bz_min = bz_min.min(wp.z);
                    bz_max = bz_max.max(wp.z);
                }
            }
        }
        if !is_gate
            && (bx_max < rx_min
                || bx_min > rx_max
                || bz_max < rz_min
                || bz_min > rz_max
                || by_max < 16.0
                || by_min > 32.0)
        {
            continue;
        }
        if let Some(id) = &s.object {
            matched_ids.push(id.clone());
        }
        for part in &mesh.parts {
            for tri in part.indices.chunks_exact(3) {
                let Some(va) = part.vertices.get(tri[0] as usize) else { continue };
                let Some(vb) = part.vertices.get(tri[1] as usize) else { continue };
                let Some(vc) = part.vertices.get(tri[2] as usize) else { continue };
                let a = s.placement.model.transform_point3(lo + sz * Vec3::from(va.position));
                let b = s.placement.model.transform_point3(lo + sz * Vec3::from(vb.position));
                let c = s.placement.model.transform_point3(lo + sz * Vec3::from(vc.position));
                let tmin_x = a.x.min(b.x).min(c.x);
                let tmax_x = a.x.max(b.x).max(c.x);
                let tmin_z = a.z.min(b.z).min(c.z);
                let tmax_z = a.z.max(b.z).max(c.z);
                if tmax_x < rx_min || tmin_x > rx_max || tmax_z < rz_min || tmin_z > rz_max {
                    continue;
                }
                tris.push(([a, b, c], tmin_x, tmax_x, tmin_z, tmax_z));
            }
        }
    }

    let step = 0.35f32;
    let nx = ((rx_max - rx_min) / step).ceil() as usize + 1;
    let nz = ((rz_max - rz_min) / step).ceil() as usize + 1;
    let mut grid = vec![f32::NEG_INFINITY; nx * nz];
    for ix in 0..nx {
        let px = rx_min + ix as f32 * step;
        for iz in 0..nz {
            let pz = rz_min + iz as f32 * step;
            let mut best_y = f32::NEG_INFINITY;
            for &([a, b, c], tmin_x, tmax_x, tmin_z, tmax_z) in &tris {
                if px < tmin_x - 1e-3 || px > tmax_x + 1e-3 || pz < tmin_z - 1e-3 || pz > tmax_z + 1e-3 {
                    continue;
                }
                if let Some(y) = ray_triangle_y_any(px, pz, a, b, c)
                    && (18.0..=30.0).contains(&y)
                    && y > best_y
                {
                    best_y = y;
                }
            }
            grid[ix * nz + iz] = best_y;
        }
    }

    // Score each grid cell by the largest flat disk radius (relief < 0.20 m) centred on it.
    let mut best_score = (0usize, f32::NEG_INFINITY);
    let mut best_pos = Vec3::new(hint_xz[0], PERCH_FALLBACK_Y, hint_xz[1]);
    let max_r_cells: i32 = 8; // up to 2.8 m radius
    for ix in 3..nx.saturating_sub(3) {
        let px = rx_min + ix as f32 * step;
        for iz in 3..nz.saturating_sub(3) {
            let pz = rz_min + iz as f32 * step;
            let y0 = grid[ix * nz + iz];
            if !y0.is_finite() || y0 < 20.0 || y0 > 28.5 {
                continue;
            }
            let mut flat_r = 0usize;
            for r in 1..=max_r_cells {
                let mut ok = true;
                let r2 = r * r;
                for dx in -r..=r {
                    for dz in -r..=r {
                        if dx * dx + dz * dz > r2 {
                            continue;
                        }
                        let jx = ix as i32 + dx;
                        let jz = iz as i32 + dz;
                        if jx < 0 || jz < 0 || jx >= nx as i32 || jz >= nz as i32 {
                            ok = false;
                            break;
                        }
                        let y = grid[jx as usize * nz + jz as usize];
                        if !y.is_finite() || (y - y0).abs() > 0.20 {
                            ok = false;
                            break;
                        }
                    }
                    if !ok {
                        break;
                    }
                }
                if ok {
                    flat_r = r as usize;
                } else {
                    break;
                }
            }
            // Prefer widest flat stone deck; break ties by proximity to hint_xz.
            let dist = ((px - hint_xz[0]).powi(2) + (pz - hint_xz[1]).powi(2)).sqrt();
            let score = (flat_r, -dist);
            if flat_r >= 3 && score > best_score {
                best_score = score;
                best_pos = Vec3::new(px, y0, pz);
            }
        }
    }

    let diag = json!({
        "matched_shapes": matched_ids.len(),
        "scanned_tris": tris.len(),
        "flat_radius_cells": best_score.0,
        "flat_radius_m": best_score.0 as f32 * step,
        "fallback_used": best_score.0 == 0,
    });
    (best_pos, diag)
}

/// Retain 1:1 speed during contact and compress the approach/recovery. The
/// quadratic ramps meet contact at unit speed, and playback wraps at the
/// baked clip's settled seam rather than jumping between two in-flight poses.
fn loop_time(frame: u32, duration: f32, [start, end]: [f32; 2]) -> f32 {
    let play = LOOP_SECONDS as f32;
    let t = frame as f32 / LOOP_FPS as f32;
    let stretch = (play - (end - start)) / (duration - (end - start));
    let enter = start * stretch;
    let leave = enter + (end - start);
    if t < enter {
        let u = (enter - t) / enter;
        start - (enter - t) - (start - enter) * u * u
    } else if t < leave {
        start + (t - enter)
    } else {
        let u = (t - leave) / (play - leave);
        end + (t - leave) + (duration - end - (play - leave)) * u * u
    }
}

/// A contiguous, centered slice of the contact window, at unit playback speed.
fn contact_frame_time(frame: u32, [start, end]: [f32; 2]) -> f32 {
    (start + end) * 0.5
        + (frame as f32 - (CONTACT_FRAMES - 1) as f32 * 0.5) / CONTACT_FPS as f32
}

/// Bounds in side-camera coordinates (right, up, toward the eye), before perspective.
/// Use the same normalized vertex palette and shape transform as the renderer.
fn extend_pose_bounds(
    shape: &Shape,
    rig: &Rig,
    pose: &Pose,
    basis: Mat3,
    lo: &mut Vec3,
    hi: &mut Vec3,
) {
    let mesh = shape.placement.mesh.as_ref().expect("perched mesh");
    let palette = rig.palette_of(pose);
    let origin = Vec3::from(shape.min);
    let extent = Vec3::from(shape.max) - origin;
    let world_to_axes = basis.transpose();
    for v in mesh.parts.iter().flat_map(|p| &p.vertices) {
        let p = Vec3::from(v.position);
        let mut point = Vec3::ZERO;
        let mut total = 0.0;
        for (&j, w) in v.joints.iter().zip(v.weights) {
            if w > 0.0 {
                point += palette[usize::from(j).min(palette.len() - 1)].transform_point3(p) * w;
                total += w;
            }
        }
        let p = if total > 1e-5 { point / total } else { p };
        let axes = world_to_axes * shape.placement.model.transform_point3(origin + extent * p);
        *lo = lo.min(axes);
        *hi = hi.max(axes);
    }
}

fn side_fit(
    cam: &mut GateCamera,
    basis: Mat3,
    lo: Vec3,
    hi: Vec3,
    clip: (f32, f32),
    pose_count: u32,
) -> Result<Value> {
    let centre = (hi + lo) * 0.5;
    let half = (hi - lo) * 0.5;
    let focus = basis * centre;
    let aspect = (SIZE[0] as f32 / SIZE[1] as f32).min(LOOP_SIZE[0] as f32 / LOOP_SIZE[1] as f32);
    let tan_y = (cam.fov_y_rad * 0.5).tan();
    // Fit the conservative box at its nearest depth, leaving >=15% of the
    // corresponding viewport dimension at each edge, with subpixel slack.
    let usable = 1.0 - 2.0 * (SIDE_MARGIN + 0.005);
    let depth = (half.y.max(half.x / aspect) / (tan_y * usable)).max(clip.0 + 0.1);
    let distance = depth + half.z;
    cam.target = focus.to_array();
    cam.eye = (focus + basis.z_axis * distance).to_array();
    let mut margin = Vec3::splat(0.5);
    for size in [SIZE, LOOP_SIZE] {
        let matrix = Mat4::from_cols_array(
            &cam.pose_range(clip.0, clip.1)
                .camera(Mode::Diorama, size)
                .matrix(),
        );
        for x in [lo.x, hi.x] {
            for y in [lo.y, hi.y] {
                for z in [lo.z, hi.z] {
                    let q = matrix.project_point3(basis * Vec3::new(x, y, z));
                    ensure!(
                        q.is_finite() && (0.0..=1.0).contains(&q.z),
                        "side view clips the posed box in depth"
                    );
                    margin = margin.min((Vec3::ONE - q.abs()) * 0.5);
                }
            }
        }
    }
    ensure!(
        margin.x >= SIDE_MARGIN && margin.y >= SIDE_MARGIN,
        "side view misses the 15% frame margin: {margin:?}"
    );
    Ok(json!({
        "distance_m": distance,
        "pose_count": pose_count,
        "required_per_edge_fraction": SIDE_MARGIN,
        "projected_per_edge_fraction_xy": [margin.x, margin.y],
    }))
}

/// Nodes at or below any of `roots` (`rig.order` lists parents before children).
fn subtree_mask(rig: &Rig, roots: &[usize]) -> Vec<bool> {
    let mut inside = vec![false; rig.nodes.len()];
    for &r in roots {
        if let Some(slot) = inside.get_mut(r) {
            *slot = true;
        }
    }
    for &i in &rig.order {
        if let Some(p) = rig.nodes[i].parent
            && inside[p]
        {
            inside[i] = true;
        }
    }
    inside
}

/// Per-vertex skin weight bound to `nodes` (palette slot 0 is the identity, slot `j` is binding `j - 1`).
fn vertex_shares(rig: &Rig, mesh: &Mesh, nodes: &[bool]) -> Vec<f32> {
    mesh.parts
        .iter()
        .flat_map(|p| &p.vertices)
        .map(|v| {
            v.joints
                .iter()
                .zip(v.weights)
                .map(|(&j, w)| {
                    let j = usize::from(j);
                    let inside = j >= 1
                        && rig
                            .bindings
                            .get(j - 1)
                            .is_some_and(|&(n, _)| nodes.get(n).copied().unwrap_or(false));
                    if inside && w > 0.0 { w } else { 0.0 }
                })
                .sum::<f32>()
        })
        .collect()
}

/// Posed world-space vertices, with the same palette and shape transform as [`extend_pose_bounds`].
fn skinned_world_points(shape: &Shape, rig: &Rig, pose: &Pose) -> Vec<Vec3> {
    let mesh = shape.placement.mesh.as_ref().expect("perched mesh");
    let palette = rig.palette_of(pose);
    let origin = Vec3::from(shape.min);
    let extent = Vec3::from(shape.max) - origin;
    mesh.parts
        .iter()
        .flat_map(|p| &p.vertices)
        .map(|v| {
            let p = Vec3::from(v.position);
            let mut point = Vec3::ZERO;
            let mut total = 0.0;
            for (&j, w) in v.joints.iter().zip(v.weights) {
                if w > 0.0 {
                    point +=
                        palette[usize::from(j).min(palette.len() - 1)].transform_point3(p) * w;
                    total += w;
                }
            }
            let p = if total > 1e-5 { point / total } else { p };
            shape.placement.model.transform_point3(origin + extent * p)
        })
        .collect()
}

/// A pinhole view with the renderer's conventions (`look_at_rh`, world +Y up, vertical FOV).
#[derive(Clone, Copy, Debug)]
struct LookView {
    eye: Vec3,
    right: Vec3,
    up: Vec3,
    fwd: Vec3,
    tan_x: f32,
    tan_y: f32,
}

impl LookView {
    fn new(eye: Vec3, fwd: Vec3, tan_y: f32, aspect: f32) -> Self {
        let fwd = fwd.normalize();
        let right = fwd.cross(Vec3::Y).normalize();
        let up = right.cross(fwd);
        Self {
            eye,
            right,
            up,
            fwd,
            tan_x: tan_y * aspect,
            tan_y,
        }
    }

    /// (right, up, forward depth) relative to the eye.
    fn local(&self, p: Vec3) -> Vec3 {
        let r = p - self.eye;
        Vec3::new(r.dot(self.right), r.dot(self.up), r.dot(self.fwd))
    }

    /// True when every point lies outside one frustum plane (near, right, left, top, bottom).
    fn culled(&self, pts: impl IntoIterator<Item = Vec3>) -> bool {
        let mut all = [true; 5];
        for c in pts {
            let outside = [
                c.z < CONTACT_NEAR_M,
                c.x > self.tan_x * c.z,
                -c.x > self.tan_x * c.z,
                c.y > self.tan_y * c.z,
                -c.y > self.tan_y * c.z,
            ];
            for (a, o) in all.iter_mut().zip(outside) {
                *a &= o;
            }
        }
        all.contains(&true)
    }

    /// Pixel position and inverse depth of a local point in front of the near plane.
    fn screen(&self, c: Vec3, [w, h]: [usize; 2]) -> (f32, f32, f32) {
        let x = (c.x / c.z / self.tan_x * 0.5 + 0.5) * w as f32;
        let y = (0.5 - c.y / c.z / self.tan_y * 0.5) * h as f32;
        (x, y, 1.0 / c.z)
    }

    fn ray(&self, px: f32, py: f32, [w, h]: [usize; 2]) -> Vec3 {
        let nx = (px / w as f32 - 0.5) * 2.0 * self.tan_x;
        let ny = (0.5 - py / h as f32) * 2.0 * self.tan_y;
        (self.fwd + self.right * nx + self.up * ny).normalize()
    }
}

/// Keep the nearest inverse depth per covered pixel centre (no face culling).
fn fill_triangle(buf: &mut [f32], [w, h]: [usize; 2], v: [(f32, f32, f32); 3]) {
    let [(x0, y0, z0), (x1, y1, z1), (x2, y2, z2)] = v;
    let area = (x1 - x0) * (y2 - y0) - (x2 - x0) * (y1 - y0);
    if !area.is_finite() || area.abs() < 1e-9 {
        return;
    }
    let min_x = x0.min(x1).min(x2).floor().max(0.0) as usize;
    let max_x = x0.max(x1).max(x2).ceil().min(w as f32).max(0.0) as usize;
    let min_y = y0.min(y1).min(y2).floor().max(0.0) as usize;
    let max_y = y0.max(y1).max(y2).ceil().min(h as f32).max(0.0) as usize;
    for py in min_y..max_y {
        let sy = py as f32 + 0.5;
        for px in min_x..max_x {
            let sx = px as f32 + 0.5;
            let w0 = ((x1 - sx) * (y2 - sy) - (x2 - sx) * (y1 - sy)) / area;
            let w1 = ((x2 - sx) * (y0 - sy) - (x0 - sx) * (y2 - sy)) / area;
            let w2 = 1.0 - w0 - w1;
            if w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0 {
                let inv = w0 * z0 + w1 * z1 + w2 * z2;
                let slot = &mut buf[py * w + px];
                if inv > *slot {
                    *slot = inv;
                }
            }
        }
    }
}

/// Rasterize one world triangle into a coarse inverse-depth buffer, clipped at the near plane.
fn raster_triangle(buf: &mut [f32], size: [usize; 2], view: &LookView, tri: [Vec3; 3]) {
    let c = tri.map(|p| view.local(p));
    if view.culled(c) {
        return;
    }
    let mut poly = [Vec3::ZERO; 4];
    let mut n = 0;
    for i in 0..3 {
        let (a, b) = (c[i], c[(i + 1) % 3]);
        let (a_in, b_in) = (a.z >= CONTACT_NEAR_M, b.z >= CONTACT_NEAR_M);
        if a_in {
            poly[n] = a;
            n += 1;
        }
        if a_in != b_in {
            poly[n] = a.lerp(b, (CONTACT_NEAR_M - a.z) / (b.z - a.z));
            n += 1;
        }
    }
    if n < 3 {
        return;
    }
    let s = poly.map(|p| view.screen(p, size));
    for k in 1..n - 1 {
        fill_triangle(buf, size, [s[0], s[k], s[k + 1]]);
    }
}

/// World-space static geometry kept for the review-camera search.
struct WorldTris {
    lo: Vec3,
    hi: Vec3,
    verts: Vec<Vec3>,
    tris: Vec<[u32; 3]>,
}

fn collect_world_tris(shapes: &[Shape], centre: Vec3, radius: f32, min_top_y: f32) -> Vec<WorldTris> {
    let mut out = Vec::new();
    for s in shapes {
        if matches!(s.object.as_deref(), Some("dragon" | "dragon_perched")) {
            continue;
        }
        let Some(mesh) = &s.placement.mesh else {
            continue;
        };
        if mesh.rig.is_some() {
            continue;
        }
        let lo = Vec3::from(s.min);
        let sz = Vec3::from(s.max) - lo;
        let verts: Vec<Vec3> = mesh
            .parts
            .iter()
            .flat_map(|p| &p.vertices)
            .map(|v| s.placement.model.transform_point3(lo + sz * Vec3::from(v.position)))
            .collect();
        let (wlo, whi) = verts.iter().fold(
            (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
            |(a, b), &p| (a.min(p), b.max(p)),
        );
        if !wlo.is_finite() || !whi.is_finite() || whi.y < min_top_y {
            continue;
        }
        let dx = (centre.x.clamp(wlo.x, whi.x) - centre.x).abs();
        let dz = (centre.z.clamp(wlo.z, whi.z) - centre.z).abs();
        if dx.hypot(dz) > radius {
            continue;
        }
        let mut tris = Vec::new();
        let mut base = 0u32;
        for part in &mesh.parts {
            let n = part.vertices.len() as u32;
            for t in part.indices.chunks_exact(3) {
                if t.iter().all(|&i| i < n) {
                    tris.push([base + t[0], base + t[1], base + t[2]]);
                }
            }
            base += n;
        }
        out.push(WorldTris {
            lo: wlo,
            hi: whi,
            verts,
            tris,
        });
    }
    out
}

fn box_corners(lo: Vec3, hi: Vec3) -> [Vec3; 8] {
    std::array::from_fn(|i| {
        Vec3::new(
            if i & 1 == 0 { lo.x } else { hi.x },
            if i & 2 == 0 { lo.y } else { hi.y },
            if i & 4 == 0 { lo.z } else { hi.z },
        )
    })
}

/// Coarse-raster coverage of the subject in one pose.
struct MaskStats {
    subject_px: usize,
    visible_px: usize,
    occluded_px: usize,
    ring_px: usize,
    ring_sky: Vec<usize>,
    /// Band pixels outside the head/limb, including the rest of the dragon.
    outline_px: usize,
}

/// Square (Chebyshev) dilation by `r` pixels, as two separable passes.
fn dilate(mask: &[bool], [w, h]: [usize; 2], r: usize) -> Vec<bool> {
    let mut rows = vec![false; w * h];
    for y in 0..h {
        for x in 0..w {
            let (a, b) = (x.saturating_sub(r), (x + r).min(w - 1));
            rows[y * w + x] = (a..=b).any(|xx| mask[y * w + xx]);
        }
    }
    let mut out = vec![false; w * h];
    for y in 0..h {
        let (a, b) = (y.saturating_sub(r), (y + r).min(h - 1));
        for x in 0..w {
            out[y * w + x] = (a..=b).any(|yy| rows[yy * w + x]);
        }
    }
    out
}

fn mask_stats(subject: &[f32], dragon: &[f32], world: &[f32], [w, h]: [usize; 2]) -> MaskStats {
    let mut st = MaskStats {
        subject_px: 0,
        visible_px: 0,
        occluded_px: 0,
        ring_px: 0,
        ring_sky: Vec::new(),
        outline_px: 0,
    };
    for i in 0..w * h {
        if subject[i] > 0.0 {
            st.subject_px += 1;
            if world[i] > subject[i] {
                st.occluded_px += 1;
            } else if subject[i] >= dragon[i] * 0.9999 {
                st.visible_px += 1;
            }
        }
    }
    let covered: Vec<bool> = subject.iter().map(|&d| d > 0.0).collect();
    let band = dilate(&covered, [w, h], CONTACT_RING_PX);
    for i in 0..w * h {
        if !band[i] || covered[i] {
            continue;
        }
        st.outline_px += 1;
        if dragon[i] > 0.0 {
            continue;
        }
        st.ring_px += 1;
        if world[i] == 0.0 {
            st.ring_sky.push(i);
        }
    }
    st
}

/// Aim at the centre of the points' angular extent, then choose the vertical FOV that gives
/// the target fill while keeping the per-edge margin. Returns the view and the tangent extent
/// `[u_min, u_max, v_min, v_max]`.
fn fit_subject(eye: Vec3, toward: Vec3, pts: &[Vec3], aspect: f32) -> Option<(LookView, [f32; 4])> {
    let extent = |view: &LookView| -> Option<[f32; 4]> {
        let mut e = [f32::INFINITY, f32::NEG_INFINITY, f32::INFINITY, f32::NEG_INFINITY];
        for &p in pts {
            let c = view.local(p);
            if c.z < 0.5 {
                return None;
            }
            let (u, v) = (c.x / c.z, c.y / c.z);
            e = [e[0].min(u), e[1].max(u), e[2].min(v), e[3].max(v)];
        }
        Some(e)
    };
    let mut view = LookView::new(eye, toward, 1.0, aspect);
    for _ in 0..4 {
        let [u0, u1, v0, v1] = extent(&view)?;
        let dir = view.fwd + view.right * (0.5 * (u0 + u1)) + view.up * (0.5 * (v0 + v1));
        view = LookView::new(eye, dir, 1.0, aspect);
    }
    let e = extent(&view)?;
    let [u0, u1, v0, v1] = e;
    let usable = 1.0 - 2.0 * (CONTACT_MARGIN + 0.01);
    let tan_y = ((v1 - v0) * 0.5 / CONTACT_TARGET_FILL)
        .max(v0.abs().max(v1.abs()) / usable)
        .max(u0.abs().max(u1.abs()) / (aspect * usable));
    Some((LookView::new(eye, view.fwd, tan_y, aspect), e))
}

struct ContactCandidate {
    azimuth_deg: f32,
    elevation_deg: f32,
    distance_m: f32,
    view: LookView,
    fill: f32,
    sky: f32,
    outline_sky: f32,
    visible: f32,
    limb_visible: f32,
    occluded: f32,
    ring_px: usize,
    ring_sky: Vec<usize>,
    terrain_hits: Option<usize>,
}

impl ContactCandidate {
    fn passes(&self) -> bool {
        self.sky >= CONTACT_MIN_SKY
            && self.visible >= 0.85
            && self.limb_visible >= 0.80
            && self.occluded <= 0.01
    }

    fn score(&self) -> f32 {
        let preference = 0.002 * (self.azimuth_deg - 50.0).abs()
            + 0.006 * (self.elevation_deg + 24.0).abs()
            + 0.02 * (self.distance_m - 10.0).abs();
        3.0 * self.sky + 6.0 * self.outline_sky + 1.5 * self.visible + 2.0 * self.limb_visible
            - 4.0 * self.occluded
            - preference
            + if self.passes() { 10.0 } else { 0.0 }
    }

    fn json(&self) -> Value {
        json!({
            "azimuth_from_forward_deg": self.azimuth_deg,
            "elevation_deg": self.elevation_deg,
            "distance_m": self.distance_m,
            "fov_y_deg": (2.0 * self.view.tan_y.atan()).to_degrees(),
            "subject_fill_y": self.fill,
            "sky_ring_fraction": self.sky,
            "outline_sky_fraction": self.outline_sky,
            "self_visible_fraction": self.visible,
            "limb_visible_fraction": self.limb_visible,
            "world_occluded_fraction": self.occluded,
            "ring_px": self.ring_px,
            "terrain_hits": self.terrain_hits,
            "passes": self.passes(),
            "score": self.score(),
        })
    }
}

/// Candidate indices, best score first.
fn rank_candidates(c: &[ContactCandidate]) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..c.len()).collect();
    idx.sort_by(|&a, &b| c[b].score().total_cmp(&c[a].score()));
    idx
}

/// Round-6 review camera: 8–12 m from the head + raised scratching limb, below them looking
/// up, the pair filling >= 40% of the frame height with >= 5% margins, and the band around
/// their silhouette clear of buildings and terrain. A coarse CPU raster of the gathered static
/// geometry ranks candidate eyes; the tail and the rest of the body may leave the frame.
#[allow(clippy::too_many_arguments)]
fn frame_contact_low_angle(
    cam: &mut GateCamera,
    bundle: &world_builder::WorldBundle,
    shape: &Shape,
    rig: &Rig,
    head_root: usize,
    limb_root: usize,
    tail: &[usize],
    poses: &[Pose],
    animal_fwd: Vec3,
    animal_left: Vec3,
    clip: (f32, f32),
) -> Result<Value> {
    let started = std::time::Instant::now();
    let mesh = shape.placement.mesh.as_ref().context("perched mesh")?;
    let share = |roots: &[usize]| vertex_shares(rig, mesh, &subtree_mask(rig, roots));
    let head_share = share(&[head_root][..]);
    let limb_share = share(&[limb_root][..]);
    let tail_share = share(tail);
    let is_subject: Vec<bool> = head_share
        .iter()
        .zip(&limb_share)
        .map(|(h, l)| h + l >= 0.5)
        .collect();
    let subject_idx: Vec<usize> = (0..is_subject.len()).filter(|&i| is_subject[i]).collect();
    ensure!(
        subject_idx.len() >= 32 && poses.len() >= 2,
        "review camera has {} head/limb vertices over {} poses",
        subject_idx.len(),
        poses.len()
    );
    let mut tris = Vec::new();
    let mut base = 0u32;
    for part in &mesh.parts {
        for t in part.indices.chunks_exact(3) {
            tris.push([base + t[0], base + t[1], base + t[2]]);
        }
        base += part.vertices.len() as u32;
    }
    let tri_subject: Vec<bool> = tris
        .iter()
        .map(|t| t.iter().filter(|&&i| is_subject[i as usize]).count() >= 2)
        .collect();
    let tri_limb: Vec<bool> = tris
        .iter()
        .map(|t| t.iter().filter(|&&i| limb_share[i as usize] >= 0.5).count() >= 2)
        .collect();
    let skinned: Vec<Vec<Vec3>> = poses
        .iter()
        .map(|p| skinned_world_points(shape, rig, p))
        .collect();
    let subject_pts: Vec<Vec3> = skinned
        .iter()
        .flat_map(|pts| subject_idx.iter().map(move |&i| pts[i]))
        .collect();
    let search_pts: Vec<Vec3> = subject_pts.iter().step_by(3).copied().collect();
    let (lo, hi) = subject_pts.iter().fold(
        (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
        |(a, b), &p| (a.min(p), b.max(p)),
    );
    let focus = (lo + hi) * 0.5;
    let aspect = (SIZE[0] as f32 / SIZE[1] as f32).min(LOOP_SIZE[0] as f32 / LOOP_SIZE[1] as f32);
    let world = collect_world_tris(&bundle.world.scene.shapes, focus, 400.0, lo.y - 12.0);
    let world_tri_count: usize = world.iter().map(|w| w.tris.len()).sum();
    let raster_poses = [0, poses.len() / 2, poses.len() - 1];
    let px = CONTACT_RASTER[0] * CONTACT_RASTER[1];

    let mut candidates = Vec::new();
    let mut evaluated = 0usize;
    for az_step in 0..24 {
        let azimuth_deg = az_step as f32 * 15.0 - 90.0;
        for elevation_deg in [-14.0_f32, -22.0, -30.0, -38.0, -46.0] {
            for distance_m in CONTACT_DISTANCES_M {
                evaluated += 1;
                let (az, el) = (azimuth_deg.to_radians(), elevation_deg.to_radians());
                let plane = animal_fwd * az.cos() + animal_left * az.sin();
                let back = plane * el.cos() + Vec3::Y * el.sin();
                let eye = focus + back * distance_m;
                if eye.y < bundle.terrain(eye.x, eye.z) + 2.0 {
                    continue;
                }
                let Some((view, e)) = fit_subject(eye, -back, &search_pts, aspect) else {
                    continue;
                };
                let fill = (e[3] - e[2]) / (2.0 * view.tan_y);
                if fill < CONTACT_MIN_FILL + 0.02 || view.fwd.y < 5.0_f32.to_radians().sin() {
                    continue;
                }
                let mut world_buf = vec![0.0_f32; px];
                for w in &world {
                    if view.culled(box_corners(w.lo, w.hi).map(|p| view.local(p))) {
                        continue;
                    }
                    for t in &w.tris {
                        let tri = t.map(|i| w.verts[i as usize]);
                        raster_triangle(&mut world_buf, CONTACT_RASTER, &view, tri);
                    }
                }
                let mut cand = ContactCandidate {
                    azimuth_deg,
                    elevation_deg,
                    distance_m,
                    view,
                    fill,
                    sky: 1.0,
                    outline_sky: 1.0,
                    visible: 1.0,
                    limb_visible: 1.0,
                    occluded: 0.0,
                    ring_px: 0,
                    ring_sky: Vec::new(),
                    terrain_hits: None,
                };
                for (k, &pi) in raster_poses.iter().enumerate() {
                    let pts = &skinned[pi];
                    let mut subject_buf = vec![0.0_f32; px];
                    let mut dragon_buf = vec![0.0_f32; px];
                    let mut limb_buf = vec![0.0_f32; px];
                    for ((t, &is_subj), &is_limb) in tris.iter().zip(&tri_subject).zip(&tri_limb) {
                        let tri = t.map(|i| pts[i as usize]);
                        raster_triangle(&mut dragon_buf, CONTACT_RASTER, &view, tri);
                        if is_subj {
                            raster_triangle(&mut subject_buf, CONTACT_RASTER, &view, tri);
                        }
                        if is_limb {
                            raster_triangle(&mut limb_buf, CONTACT_RASTER, &view, tri);
                        }
                    }
                    let (limb_px, limb_front) = (0..px)
                        .filter(|&i| limb_buf[i] > 0.0)
                        .fold((0usize, 0usize), |(n, front), i| {
                            let ok = limb_buf[i] >= dragon_buf[i] * 0.9999
                                && world_buf[i] <= limb_buf[i];
                            (n + 1, front + usize::from(ok))
                        });
                    cand.limb_visible = cand
                        .limb_visible
                        .min(limb_front as f32 / limb_px.max(1) as f32);
                    let st = mask_stats(&subject_buf, &dragon_buf, &world_buf, CONTACT_RASTER);
                    let n = st.subject_px.max(1) as f32;
                    let sky = st.ring_sky.len() as f32 / st.ring_px.max(1) as f32;
                    cand.sky = cand.sky.min(sky);
                    cand.outline_sky = cand
                        .outline_sky
                        .min(st.ring_sky.len() as f32 / st.outline_px.max(1) as f32);
                    cand.visible = cand.visible.min(st.visible_px as f32 / n);
                    cand.occluded = cand.occluded.max(st.occluded_px as f32 / n);
                    if k == 0 {
                        cand.ring_px = st.ring_px;
                        cand.ring_sky = st.ring_sky;
                    }
                }
                candidates.push(cand);
            }
        }
    }
    ensure!(
        !candidates.is_empty(),
        "no review camera candidate frames the head and scratching limb"
    );
    // Terrain is a heightfield outside the shape list: march the still pose's sky ring rays
    // for the best-ranked candidates and fold any hit back into their sky fraction.
    for &i in rank_candidates(&candidates).iter().take(16) {
        let c = &mut candidates[i];
        let mut hits = 0;
        for &p in &c.ring_sky {
            let (x, y) = (p % CONTACT_RASTER[0], p / CONTACT_RASTER[0]);
            let dir = c.view.ray(x as f32 + 0.5, y as f32 + 0.5, CONTACT_RASTER);
            let mut t = 0.5_f32;
            while t < 4000.0 {
                let q = c.view.eye + dir * t;
                if q.y > 1500.0 {
                    break;
                }
                if q.y < bundle.terrain(q.x, q.z) {
                    hits += 1;
                    break;
                }
                t = t * 1.03 + 0.25;
            }
        }
        let clear = c.ring_sky.len() - hits;
        c.sky = c.sky.min(clear as f32 / c.ring_px.max(1) as f32);
        c.outline_sky *= clear as f32 / c.ring_sky.len().max(1) as f32;
        c.terrain_hits = Some(hits);
    }
    let ranked: Vec<usize> = rank_candidates(&candidates)
        .into_iter()
        .filter(|&i| candidates[i].terrain_hits.is_some())
        .collect();
    let best = &candidates[ranked[0]];
    let view = best.view;
    cam.eye = view.eye.to_array();
    cam.target = (view.eye + view.fwd * best.distance_m).to_array();
    cam.fov_y_rad = 2.0 * view.tan_y.atan();

    // Verify with the renderer's own matrices on every posed head/limb vertex.
    let mut ndc = [f32::INFINITY, f32::NEG_INFINITY, f32::INFINITY, f32::NEG_INFINITY];
    for size in [SIZE, LOOP_SIZE] {
        let matrix = Mat4::from_cols_array(
            &cam.pose_range(clip.0, clip.1)
                .camera(Mode::Diorama, size)
                .matrix(),
        );
        for &p in &subject_pts {
            let q = matrix.project_point3(p);
            ensure!(
                q.is_finite() && (0.0..=1.0).contains(&q.z),
                "review camera clips the head/limb in depth"
            );
            ndc = [ndc[0].min(q.x), ndc[1].max(q.x), ndc[2].min(q.y), ndc[3].max(q.y)];
        }
    }
    let margins = [
        (ndc[0] + 1.0) * 0.5,
        (1.0 - ndc[3]) * 0.5,
        (1.0 - ndc[1]) * 0.5,
        (ndc[2] + 1.0) * 0.5,
    ];
    let fill = (ndc[3] - ndc[2]) * 0.5;
    let eye_to = |p: &Vec3| p.distance(view.eye);
    let (nearest, farthest) = subject_pts
        .iter()
        .map(eye_to)
        .fold((f32::INFINITY, 0.0_f32), |(a, b), d| (a.min(d), b.max(d)));
    ensure!(
        margins.iter().all(|&m| m >= CONTACT_MARGIN) && fill >= CONTACT_MIN_FILL,
        "review camera misses the head/limb framing: margins {margins:?}, fill {fill}"
    );
    ensure!(
        (CONTACT_DISTANCES_M[0]..=CONTACT_DISTANCES_M[2]).contains(&best.distance_m),
        "review camera distance {} m outside 8–12 m",
        best.distance_m
    );
    // Still pose: per-part height share and how much of the non-tail body stays in frame.
    let still_matrix = Mat4::from_cols_array(
        &cam.pose_range(clip.0, clip.1)
            .camera(Mode::Diorama, SIZE)
            .matrix(),
    );
    let span_y = |part: &[f32]| {
        let (a, b) = part
            .iter()
            .zip(&skinned[0])
            .filter(|(s, _)| **s >= 0.5)
            .map(|(_, &p)| still_matrix.project_point3(p).y)
            .fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), y| (a.min(y), b.max(y)));
        ((b - a) * 0.5).max(0.0)
    };
    let (body_in, body_total) = tail_share
        .iter()
        .zip(&skinned[0])
        .filter(|(s, _)| **s < 0.5)
        .fold((0usize, 0usize), |(n, total), (_, &p)| {
            let q = still_matrix.project_point3(p);
            let inside = q.x.abs() <= 1.0 && q.y.abs() <= 1.0 && (0.0..=1.0).contains(&q.z);
            (n + usize::from(inside), total + 1)
        });
    let name = |n: usize| rig.nodes.get(n).map(|node| node.name.clone());
    Ok(json!({
        "method": "low_angle_head_limb_search",
        "subject": {
            "head_root": name(head_root),
            "limb_root": name(limb_root),
            "vertices": subject_idx.len(),
            "poses": poses.len(),
            "focus_m": focus.to_array(),
        },
        "required": {
            "distance_m": [CONTACT_DISTANCES_M[0], CONTACT_DISTANCES_M[2]],
            "per_edge_margin": CONTACT_MARGIN,
            "min_subject_fill_y": CONTACT_MIN_FILL,
            "min_sky_ring_fraction": CONTACT_MIN_SKY,
        },
        "distance_m": best.distance_m,
        "nearest_subject_m": nearest,
        "farthest_subject_m": farthest,
        "azimuth_from_forward_deg": best.azimuth_deg,
        "elevation_deg": best.elevation_deg,
        "pitch_up_deg": view.fwd.y.asin().to_degrees(),
        "eye_below_subject_min_m": lo.y - view.eye.y,
        "eye_below_subject_max_m": hi.y - view.eye.y,
        "fov_y_deg": cam.fov_y_rad.to_degrees(),
        "subject_fill_y": fill,
        "subject_margins_ltrb": margins,
        "still_head_fill_y": span_y(&head_share[..]),
        "still_limb_fill_y": span_y(&limb_share[..]),
        "still_non_tail_vertices_in_frame": body_in as f32 / body_total.max(1) as f32,
        "chosen": best.json(),
        "chosen_passes_sky_visibility": best.passes(),
        "candidates": {
            "evaluated": evaluated,
            "framed": candidates.len(),
            "passing_raster": candidates.iter().filter(|c| c.passes()).count(),
            "top": ranked.iter().take(6).map(|&i| candidates[i].json()).collect::<Vec<_>>(),
            "all": candidates.iter().map(ContactCandidate::json).collect::<Vec<_>>(),
        },
        "raster": {
            "size": CONTACT_RASTER,
            "ring_px": CONTACT_RING_PX,
            "poses": raster_poses,
            "world_shapes": world.len(),
            "world_tris": world_tri_count,
            "dragon_tris": tris.len(),
        },
        "search_ms": started.elapsed().as_millis() as u64,
    }))
}

fn ray_triangle(eye: Vec3, dir: Vec3, [a, b, c]: [Vec3; 3]) -> Option<f32> {
    let ab = b - a;
    let ac = c - a;
    let p = dir.cross(ac);
    let det = ab.dot(p);
    if det.abs() < 1e-7 {
        return None;
    }
    let rel = eye - a;
    let u = rel.dot(p) / det;
    let q = rel.cross(ab);
    let v = dir.dot(q) / det;
    let t = ac.dot(q) / det;
    (u >= 0.0 && v >= 0.0 && u + v <= 1.0 && t > 0.0).then_some(t)
}

/// Trace the marked brown pixels in the archived 1280×720 side still, using its own
/// camera and building LOD. Report geometry and terrain overlap, not a visual verdict.
fn old_side_object_probe(
    cam: &GateCamera,
    clip: (f32, f32),
    bundle: &world_builder::WorldBundle,
) -> Value {
    let eye = Vec3::from(cam.eye);
    let inverse = agf_client::shot_proxy::view_proj(cam, SIZE, clip.0, clip.1).inverse();
    let samples = [[403, 212], [425, 226], [455, 257]];
    let rays = samples.map(|[x, y]| {
        let x = 2.0 * (x as f32 + 0.5) / SIZE[0] as f32 - 1.0;
        let y = 1.0 - 2.0 * (y as f32 + 0.5) / SIZE[1] as f32;
        (inverse.project_point3(Vec3::new(x, y, 0.0)) - eye).normalize()
    });
    let shapes = &bundle.world.scene.shapes;
    let mut hits = [None::<(f32, usize)>; 3];
    for (i, s) in shapes.iter().enumerate() {
        let Some(mesh) = &s.placement.mesh else {
            continue;
        };
        if mesh.rig.is_some() {
            continue;
        }
        let world = |p: [f32; 3]| {
            let lo = Vec3::from(s.min);
            s.placement
                .model
                .transform_point3(lo + (Vec3::from(s.max) - lo) * Vec3::from(p))
        };
        for part in &mesh.parts {
            for tri in part.indices.chunks_exact(3) {
                let verts =
                    [tri[0], tri[1], tri[2]].map(|j| world(part.vertices[j as usize].position));
                for (hit, dir) in hits.iter_mut().zip(rays) {
                    if let Some(t) = ray_triangle(eye, dir, verts)
                        && t >= clip.0
                        && t <= 150.0
                        && hit.is_none_or(|(best, _)| t < best)
                    {
                        *hit = Some((t, i));
                    }
                }
            }
        }
    }
    json!(std::array::from_fn::<_, 3, _>(|i| {
        let Some((t, index)) = hits[i] else {
            return json!({"pixel": samples[i], "hit": null});
        };
        let s = &shapes[index];
        let p = eye + t * rays[i];
        let origin = s.placement.model.transform_point3(Vec3::ZERO);
        let lo = Vec3::from(s.min);
        let extent = Vec3::from(s.max) - lo;
        let mut terrain_delta = [f32::INFINITY, f32::NEG_INFINITY];
        for v in s
            .placement
            .mesh
            .as_ref()
            .unwrap()
            .parts
            .iter()
            .flat_map(|p| &p.vertices)
        {
            let wp = s
                .placement
                .model
                .transform_point3(lo + extent * Vec3::from(v.position));
            let delta = wp.y - bundle.terrain(wp.x, wp.z);
            terrain_delta[0] = terrain_delta[0].min(delta);
            terrain_delta[1] = terrain_delta[1].max(delta);
        }
        json!({
            "pixel": samples[i],
            "object": s.object,
            "hit_m": p.to_array(),
            "ray_distance_m": t,
            "model_origin_m": origin.to_array(),
            "before_camera_scatter_tail": index < bundle.world.scatter_start,
            "model_origin_minus_terrain_m": origin.y - bundle.terrain(origin.x, origin.z),
            "vertex_height_minus_terrain_range_m": terrain_delta,
        })
    }))
}

fn capture_rgb(renderer: &Renderer, expected_size: [u32; 2]) -> Result<RgbImage> {
    let cap = renderer.capture()?;
    ensure!(
        cap.size == expected_size,
        "unexpected capture size {:?} != {:?}",
        cap.size,
        expected_size
    );
    Ok(RgbImage::from_fn(expected_size[0], expected_size[1], |x, y| {
        let i = ((y * cap.size[0] + x) * 4) as usize;
        Rgb([cap.pixels[i], cap.pixels[i + 1], cap.pixels[i + 2]])
    }))
}

fn save_jpg(img: &RgbImage, path: &Path) -> Result<()> {
    let mut f = std::io::BufWriter::new(std::fs::File::create(path)?);
    JpegEncoder::new_with_quality(&mut f, 90).encode_image(img)?;
    Ok(())
}

fn pixel_diff_stats(a: &RgbImage, b: &RgbImage) -> Value {
    let mut changed = 0usize;
    let mut max_abs = 0u8;
    let mut sum_abs = 0u64;
    for (pa, pb) in a.pixels().zip(b.pixels()) {
        let dr = pa[0].abs_diff(pb[0]);
        let dg = pa[1].abs_diff(pb[1]);
        let db = pa[2].abs_diff(pb[2]);
        let m = dr.max(dg).max(db);
        if m > 0 {
            changed += 1;
            max_abs = max_abs.max(m);
            sum_abs += u64::from(dr) + u64::from(dg) + u64::from(db);
        }
    }
    let total = (a.width() as usize) * (a.height() as usize);
    json!({
        "changed_pixels": changed,
        "total_pixels": total,
        "max_abs": max_abs,
        "mean_abs": (sum_abs as f64) / (total as f64 * 3.0),
    })
}

/// Closest point on triangle `abc` to `p` (Ericson).
fn closest_on_triangle(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Vec3 {
    let ab = b - a;
    let ac = c - a;
    let ap = p - a;
    let d1 = ab.dot(ap);
    let d2 = ac.dot(ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = p - b;
    let d3 = ab.dot(bp);
    let d4 = ac.dot(bp);
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return a + ab * v;
    }
    let cp = p - c;
    let d5 = ab.dot(cp);
    let d6 = ac.dot(cp);
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return a + ac * w;
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return b + (c - b) * w;
    }
    let denom = 1.0 / (va + vb + vc);
    let v = vb * denom;
    let w = vc * denom;
    a + ab * v + ac * w
}

/// Gatehouse parapet / merlon triangles: above the walk deck and below a storey, near the perch.
fn gatehouse_merlon_tris(shapes: &[Shape], perch: Vec3, deck_y: f32) -> Vec<[Vec3; 3]> {
    let mut tris = Vec::new();
    let y0 = deck_y + 0.28;
    let y1 = deck_y + 2.40;
    for s in shapes {
        let is_gate = s
            .object
            .as_deref()
            .is_some_and(|id| id.ends_with("/gatehouse"));
        if !is_gate {
            continue;
        }
        let Some(mesh) = &s.placement.mesh else {
            continue;
        };
        let lo = Vec3::from(s.min);
        let sz = Vec3::from(s.max) - lo;
        for part in &mesh.parts {
            for tri in part.indices.chunks_exact(3) {
                let Some(va) = part.vertices.get(tri[0] as usize) else {
                    continue;
                };
                let Some(vb) = part.vertices.get(tri[1] as usize) else {
                    continue;
                };
                let Some(vc) = part.vertices.get(tri[2] as usize) else {
                    continue;
                };
                let a = s
                    .placement
                    .model
                    .transform_point3(lo + sz * Vec3::from(va.position));
                let b = s
                    .placement
                    .model
                    .transform_point3(lo + sz * Vec3::from(vb.position));
                let c = s
                    .placement
                    .model
                    .transform_point3(lo + sz * Vec3::from(vc.position));
                let mid = (a + b + c) / 3.0;
                if mid.y < y0 || mid.y > y1 {
                    continue;
                }
                if (mid.x - perch.x).hypot(mid.z - perch.z) > 8.0 {
                    continue;
                }
                tris.push([a, b, c]);
            }
        }
    }
    tris
}

fn point_merlon_distance(p: Vec3, tris: &[[Vec3; 3]]) -> f32 {
    let mut best = f32::INFINITY;
    for &[a, b, c] in tris {
        let d = closest_on_triangle(p, a, b, c).distance(p);
        if d < best {
            best = d;
        }
    }
    best
}

/// Minimum distance from the snout tip (and a point part-way back along the snout) to the
/// gatehouse merlons, over the scratch contact window. Coordinator gate: `>= 0.05 m`.
fn snout_merlon_clearance(
    rig: &Rig,
    mesh: &Mesh,
    info: &PerchRigInfo,
    compiled: &agf_core::animation::Clip,
    rest: &Pose,
    model: Mat4,
    merlons: &[[Vec3; 3]],
    t0: f32,
    t1: f32,
) -> (f32, Vec3) {
    let head = info
        .map
        .head
        .or(info.map.neck.last().copied())
        .unwrap_or(info.body_node);
    let mut t = t0;
    let mut best = f32::INFINITY;
    let mut at = Vec3::ZERO;
    while t <= t1 + 1e-4 {
        let mut pose = rest.clone();
        PerchActClip::sample_compiled_into(compiled, t.min(compiled.duration), &mut pose);
        let tip_rig = head_snout_tip_rig(rig, mesh, info, &pose);
        let w = rig.world(&pose);
        let head_rig = w[head].w_axis.truncate();
        for p_rig in [tip_rig, tip_rig.lerp(head_rig, 0.35)] {
            let p = model.transform_point3(p_rig);
            let d = point_merlon_distance(p, merlons);
            if d < best {
                best = d;
                at = p;
            }
        }
        t += 0.10;
    }
    (best, at)
}

fn contact_json(rig: &Rig, mesh: &Mesh, info: &PerchRigInfo, pose: &Pose, scale: f32) -> Value {
    let centre = info.stance.iter().copied().sum::<Vec3>() / info.stance.len().max(1) as f32;
    let deck = Vec3::new(centre.x, info.ground_y - info.sole_pad_rig, centre.z);
    let model = Mat4::from_scale(Vec3::splat(scale)) * Mat4::from_translation(-deck);
    let contacts = measure_foot_mesh_contact(rig, mesh, info, pose, model);
    Value::Array(
        contacts
            .iter()
            .enumerate()
            .map(|(li, c)| {
                json!({
                    "leg": li,
                    "gap_m": c.gap_m,
                    "penetration_m": c.penetration_m,
                    "toe_min_y_m": c.toe_min_y_m,
                    "toe_spread_m": c.toe_spread_m,
                    "front_toe_forward_dot": c.front_toe_forward_dot,
                })
            })
            .collect(),
    )
}

fn verified_review_library(path: &Path, shot_b: bool) -> Result<String> {
    let (expected, model) = if shot_b {
        (DONJON_MANIFEST_SHA256, Some(DONJON_ID))
    } else {
        (SHOWCASE_MANIFEST_SHA256, None)
    };
    let (path, hash) = review_library::verify(path, expected, model)?;
    // SAFETY: this standalone executable has not spawned its renderer or asset workers yet.
    let library_path = std::env::join_paths([path])?;
    unsafe {
        std::env::set_var("AGF_MODULE_LIBRARY", library_path);
        std::env::remove_var("AGF_GENERATED_LIBRARY");
    }
    Ok(hash)
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [out, rest @ ..] = args.as_slice() else {
        bail!("usage: perch_castle_review OUT [MODEL [scratch_loop|scratch_contact|r7_shot_b|r8_shot_b [LIBRARY]]]");
    };
    let model_name = rest.first().map_or("wyvern_rig_v2.glb", String::as_str);
    let scratch_mode = rest.get(1).map(String::as_str);
    ensure!(
        rest.len() <= 3 && scratch_mode.is_none_or(|mode| matches!(
            mode, "scratch_loop" | "scratch_contact" | "r7_shot_b" | "r8_shot_b"
        )),
        "usage: perch_castle_review OUT [MODEL [scratch_loop|scratch_contact|r7_shot_b|r8_shot_b [LIBRARY]]]"
    );
    let library = rest.get(2).map(PathBuf::from)
        .or_else(|| std::env::var_os("AGF_PERCH_REVIEW_LIBRARY").map(PathBuf::from))
        .context("review model library is required: pass LIBRARY or set AGF_PERCH_REVIEW_LIBRARY")?;
    let r7_shot_b = scratch_mode == Some("r7_shot_b");
    let r8_shot_b = scratch_mode == Some("r8_shot_b");
    let library_manifest = verified_review_library(&library, r7_shot_b || r8_shot_b)?;
    if r8_shot_b {
        return r8_grounding::run(Path::new(out), model_name, &library_manifest);
    }
    let out = PathBuf::from(out);
    let scratch_loop_only = scratch_mode.is_some();
    let contact_review = scratch_mode == Some("scratch_contact");
    std::fs::create_dir_all(&out)?;

    // 1. Load wyvern_rig_v2, run S2+S2b PerchRigInfo + bake Crouch & HeadScratch.
    let model_path = resolve_model(&model_name)?;
    let bytes = std::fs::read(&model_path)
        .with_context(|| format!("read {}", model_path.display()))?;
    let mut dragon_mesh = agf_assets::model::load(&bytes, Some(0), |u| {
        bail!("external resource `{u}` unsupported")
    })?;
    // Apply castle-dragon.world.json dragon surface materials for realistic PBR shading.
    for part in &mut dragon_mesh.parts {
        part.material.metallic = (part.material.metallic * 0.15).clamp(0.0, 1.0);
        part.material.surface.specular_occlusion = true;
        part.material.surface.transmission = 0.6;
        part.material.surface.transmission_color = [1.0, 0.45, 0.3];
        part.material.surface.thickness = 0.1;
        part.material.surface.gloss = 0.3;
        part.material.surface.gloss_roughness = 0.2;
        part.material.surface.gloss_variation = 0.7;
        part.material.surface.gloss_noise_tiling = 40.0;
    }

    let map = SkeletonMap::from_json(WYVERN_V2_SKELETON_JSON.as_bytes())?;
    let [lo, hi] = dragon_mesh.bounds;
    let scale = TARGET_SIZE_M / (Vec3::from(hi) - Vec3::from(lo)).max_element().max(1e-6);
    let cfg = if r7_shot_b {
        PerchActConfig::profile_scratch_r7()
    } else if contact_review {
        PerchActConfig::deliberate_scratch()
    } else {
        PerchActConfig::default()
    };
    let still_t = if r7_shot_b { R7_SHOT_B_STILL_T } else { STILL_T };

    let (
        info,
        off_pose,
        on_crouch_pose,
        on_scratch_pose,
        scratch_compiled,
        scratch_contact,
        scratch_effector,
        scratch_anatomy_json,
        scratch_lint_json,
        rest_pose,
    ) = {
        let rig = dragon_mesh.rig.as_ref().context("dragon model has no rig")?;
        let info = PerchRigInfo::analyze_with_mesh(
            rig,
            Some(&dragon_mesh),
            map.resolve(rig)?,
            &cfg,
        )?;

        // Feature OFF: pre-S2 procedural FlightDriver perch pose (no perch_acts / S2b toe conform).
        let base_fp = FlightParams {
            flap_hz: 0.9,
            flap_amplitude_deg: 30.0,
            dihedral_deg: 12.0,
            ..FlightParams::default()
        };
        let flight = FlightDriver::new(rig, map.resolve(rig)?, base_fp.clone())?
            .with_states(
                vec![StateKey {
                    state: FlightState::Perch,
                    at_s: 0.0,
                    blend_s: 0.0,
                }],
                None,
            )?
            .with_perch_idles(Vec::new(), 1);
        flight.set_ground(Some(info.ground_y));
        let mut off = rig.rest_pose();
        flight.drive(rig, 5.0, &mut off);

        // Feature ON #1: S2+S2b Crouch (t = 1.50 s, both feet planted & S2b toe-conformed).
        let crouch_clip = bake_perch_act_with_mesh(
            rig,
            Some(&dragon_mesh),
            map.resolve(rig)?,
            PerchActKind::Crouch,
            "wyvern_rig_v2",
            "wyvern_v2",
            &cfg,
        )?;
        let crouch_compiled = crouch_clip.to_rig_clip(rig)?;
        let mut on_crouch = rig.rest_pose();
        PerchActClip::sample_compiled_into(&crouch_compiled, 1.50, &mut on_crouch);

        // Feature ON #2: S2+S2b HeadScratch (t = STILL_T, right foot S2b-conformed, left foot scratching).
        let mut scratch_clip = bake_perch_act_with_mesh(
            rig,
            Some(&dragon_mesh),
            map.resolve(rig)?,
            PerchActKind::HeadScratch,
            "wyvern_rig_v2",
            "wyvern_v2",
            &cfg,
        )?;
        if r7_shot_b {
            scratch_clip.name = "head_scratch_r7".to_owned();
        }
        let (scratch_rep, _) = lint_perch_act_with_mesh(
            rig,
            Some(&dragon_mesh),
            map.resolve(rig)?,
            &scratch_clip,
            scale,
            &cfg,
            &PerchActLintLimits::default(),
        )?;
        let scratch_anatomy = scratch_clip
            .scratch_anatomy
            .as_ref()
            .context("HeadScratch bake did not report scratch anatomy")?;
        let scratch_contact = scratch_anatomy.contact_window_s;
        let scratch_effector = scratch_anatomy.effector;
        let scratch_anatomy_json = serde_json::to_value(&scratch_clip.scratch_anatomy)?;
        let scratch_lint_json = json!({
            "pass": scratch_rep.pass,
            "failures": scratch_rep.failures,
            "knee_angle_deg": [scratch_rep.min_knee_angle_deg, scratch_rep.max_knee_angle_deg],
            "worst_pose_pop_spans": scratch_rep.worst_pose_pop_spans,
            "seam_start_spans": scratch_rep.seam_start_spans,
            "seam_end_spans": scratch_rep.seam_end_spans,
            "worst_body_pitch_rate_deg_s": scratch_rep.worst_body_pitch_rate_deg_s,
            "worst_body_pitch_accel_deg_s2": scratch_rep.worst_body_pitch_accel_deg_s2,
            "worst_planted_foot_speed_m_s": scratch_rep.worst_planted_foot_speed_m_s,
            "min_self_clearance_m": scratch_rep.min_self_clearance_m,
            "head_scratch": scratch_rep.head_scratch,
        });
        let scratch_compiled = scratch_clip.to_rig_clip(rig)?;
        if r7_shot_b {
            std::fs::write(
                out.join("wyvern_head_scratch_r7.perch-act.json"),
                scratch_clip.to_json_pretty()?,
            )?;
            let glb = agf_assets::anim_glb::clip_glb(&bytes, &scratch_compiled)?;
            std::fs::write(out.join("wyvern_head_scratch_r7.glb"), glb)?;

        }
        let mut on_scratch = rig.rest_pose();
        PerchActClip::sample_compiled_into(&scratch_compiled, still_t, &mut on_scratch);
        let rest_pose = rig.rest_pose();

        (
            info,
            off,
            on_crouch,
            on_scratch,
            scratch_compiled,
            scratch_contact,
            scratch_effector,
            scratch_anatomy_json,
            scratch_lint_json,
            rest_pose,
        )
    };

    let contact_off = {
        let rig = dragon_mesh.rig.as_ref().unwrap();
        contact_json(rig, &dragon_mesh, &info, &off_pose, scale)
    };
    let contact_crouch = {
        let rig = dragon_mesh.rig.as_ref().unwrap();
        contact_json(rig, &dragon_mesh, &info, &on_crouch_pose, scale)
    };
    let contact_scratch = {
        let rig = dragon_mesh.rig.as_ref().unwrap();
        contact_json(rig, &dragon_mesh, &info, &on_scratch_pose, scale)
    };

    let pose_cell = Arc::new(Mutex::new(off_pose.clone()));
    if let Some(rig) = dragon_mesh.rig.as_mut() {
        rig.driver = Some(Arc::new(SharedPoseDriver(Arc::clone(&pose_cell))));
    }
    let dragon_mesh = Arc::new(dragon_mesh);

    // 2. Build castle-dragon world & renderer (same pipeline as agf scene-gate).
    let renderer_job = (!agf_render::gpu_ticket::configured())
        .then(|| startup::spawn_renderer(SIZE, 1));
    let world_path = if r7_shot_b { r8_grounding::WORLD } else { WORLD_PATH };
    let mut bundle = world_builder::build_world_file(Path::new(world_path), None)?;
    if r7_shot_b {
        r8_grounding::donjon(&bundle)?;
    }
    let cameras = world_builder::world_cameras(&bundle);
    let clip = world_builder::clip_planes(&bundle);
    let render_desc = bundle.desc.render.clone();
    let world_kf = bundle
        .desc
        .sky
        .as_ref()
        .and_then(|s| s.light_rig.as_ref())
        .and_then(|r| r.rig.key_to_fill);
    let gi_settings = bundle.gi.clone();
    bundle.world.animate(WORLD_TIME_S);

    // Hide any pre-existing buried dragon actor shape so only our perched dragon renders.
    {
        let mut shapes: Vec<Shape> = bundle.world.scene.shapes.to_vec();
        for s in &mut shapes {
            if s.object.as_deref() == Some("dragon") {
                s.placement.model = Mat4::from_scale(Vec3::ZERO);
            }
        }
        bundle.world.scene.shapes = Arc::from(shapes);
    }

    // Find the perch surface: keep top rim for r7_shot_b, flat gatehouse deck otherwise.
    let (perch_pos, deck_diag) = if r7_shot_b {
        (r8_grounding::ANCHOR, json!({"source": "fixed merlon anchor"}))
    } else {
        find_flat_gatehouse_deck(&bundle.world.scene.shapes, PERCH_XZ)
    };
    let centre = info.stance.iter().copied().sum::<Vec3>() / info.stance.len().max(1) as f32;
    let deck = Vec3::new(centre.x, info.ground_y - info.sole_pad_rig, centre.z);
    let rest_yaw = map.forward[0].atan2(map.forward[2]);
    let perch_yaw_deg = match scratch_mode {
        // Shot B tower-top yaw.
        Some("r7_shot_b") => 30.0_f32,
        // See the scratching side from the west; the old north-side view aimed
        // into the ward's tall masonry directly behind the actor.
        Some("scratch_contact") => -147.0_f32,
        Some(_) => -62.0,
        None => PERCH_YAW_DEG,
    };
    let dragon_model = Mat4::from_translation(perch_pos)
        * Mat4::from_rotation_y(perch_yaw_deg.to_radians() - rest_yaw)
        * Mat4::from_scale(Vec3::splat(scale))
        * Mat4::from_translation(-deck);
    let dragon_shape = Shape {
        placement: Placement {
            mesh: Some(Arc::clone(&dragon_mesh)),
            model: dragon_model,
            ..Default::default()
        },
        min: lo,
        max: hi,
        color: [1.0; 4],
        object: Some("dragon_perched".to_owned()),
        cell: None,
    };

    let base_orbit: GateCamera = cameras
        .into_iter()
        .find(|c| c.name == if r7_shot_b { "dragon_visit_pov" } else { "dragon_orbit" })
        .context("dragon_orbit camera missing from castle-dragon.world.json")?;
    let orbit_angle = (6.0f32 * WORLD_TIME_S).to_radians();

    let mut cam_orbit = base_orbit.clone();
    let orbit_target = perch_pos + Vec3::new(0.0, 2.8, 0.0);
    cam_orbit.target = orbit_target.to_array();
    cam_orbit.eye = (orbit_target
        + Vec3::new(orbit_angle.sin() * 45.0, 8.0, orbit_angle.cos() * 45.0))
    .to_array();
    cam_orbit.rig = None;

    let mut cam_close = base_orbit;
    cam_close.name = "perch_closeup";
    let close_target = perch_pos + Vec3::new(0.0, 1.6, 0.0);
    cam_close.target = close_target.to_array();
    cam_close.eye = (close_target
        + Vec3::new(orbit_angle.sin() * 13.0, 5.8, orbit_angle.cos() * 13.0))
    .to_array();
    cam_close.fov_y_rad = 36.0f32.to_radians();
    cam_close.rig = None;
    let (n_frames, fps) = if r7_shot_b {
        (R7_SHOT_B_FRAMES, R7_SHOT_B_FPS)
    } else if contact_review {
        (CONTACT_FRAMES, CONTACT_FPS)
    } else {
        (LOOP_FPS * LOOP_SECONDS, LOOP_FPS)
    };
    let frame_clip_time = |frame| {
        if r7_shot_b {
            let start = (scratch_contact[0] - 0.10).max(0.0);
            (start + frame as f32 / R7_SHOT_B_FPS as f32).min(scratch_compiled.duration)
        } else if contact_review {
            contact_frame_time(frame, scratch_contact)
        } else {
            loop_time(frame, scratch_compiled.duration, scratch_contact)
        }
    };
    let (side_framing, old_side_probe) = if scratch_loop_only {
        let [start, end] = scratch_contact;
        ensure!(
            0.0 < start && start < end && end < scratch_compiled.duration
                && end - start < LOOP_SECONDS as f32,
            "contact window {scratch_contact:?} cannot fit the review loop"
        );
        let yaw = perch_yaw_deg.to_radians() - rest_yaw;
        let animal_fwd = Vec3::new(yaw.cos(), 0.0, -yaw.sin());
        let animal_left = Vec3::new(-yaw.sin(), 0.0, -yaw.cos());
        cam_close.name = "perch_side";
        let rig = dragon_mesh
            .rig
            .as_ref()
            .context("dragon model has no rig")?;
        if r7_shot_b {
            cam_close = r8_grounding::frozen_camera(&bundle)?;
            (json!({"mode": "007h_b_frozen"}), Value::Null)
        } else if contact_review {
            // Still first, then every rendered contact frame.
            let mut poses = vec![on_scratch_pose.clone()];
            for i in 0..n_frames {
                let mut pose = rest_pose.clone();
                PerchActClip::sample_compiled_into(
                    &scratch_compiled,
                    frame_clip_time(i),
                    &mut pose,
                );
                poses.push(pose);
            }
            let head = info
                .map
                .head
                .or(info.map.neck.last().copied())
                .unwrap_or(info.body_node);
            let limb = match scratch_effector {
                ScratchEffector::HindFootLeft => info.map.legs[0].first().copied(),
                ScratchEffector::WingThumbLeft => info.map.wings[0]
                    .as_ref()
                    .and_then(|(arm, _)| arm.first().copied()),
            }
            .context("scratching limb is not in the skeleton map")?;
            let mut framing = frame_contact_low_angle(
                &mut cam_close,
                &bundle,
                &dragon_shape,
                rig,
                head,
                limb,
                &info.map.tail,
                &poses,
                animal_fwd,
                animal_left,
                clip,
            )?;
            framing["eye_above_deck_m"] = json!(cam_close.eye[1] - perch_pos.y);
            (framing, Value::Null)
        } else {
            let aim = perch_pos + Vec3::Y * 3.6 + animal_fwd * 0.5;
            let side = animal_left * 7.2 + animal_fwd * 3.4;
            cam_close.target = aim.to_array();
            cam_close.eye =
                (aim + animal_left * 7.2 + animal_fwd * 3.4 + Vec3::Y * 0.55).to_array();
            cam_close.fov_y_rad = 32.0_f32.to_radians();
            bundle.world.update_lod(Vec3::from(cam_close.eye));
            let probe = old_side_object_probe(&cam_close, clip, &bundle);
            let side = (side + animal_fwd * 1.4).normalize();
            let back = (side + Vec3::Y * 0.46).normalize();
            let right = Vec3::Y.cross(back).normalize();
            let basis = Mat3::from_cols(right, back.cross(right), back);
            let mut lo = Vec3::splat(f32::INFINITY);
            let mut hi = Vec3::splat(f32::NEG_INFINITY);
            for pose in [&off_pose, &on_scratch_pose] {
                extend_pose_bounds(&dragon_shape, rig, pose, basis, &mut lo, &mut hi);
            }
            for i in 0..n_frames {
                let mut pose = rest_pose.clone();
                PerchActClip::sample_compiled_into(
                    &scratch_compiled,
                    frame_clip_time(i),
                    &mut pose,
                );
                extend_pose_bounds(&dragon_shape, rig, &pose, basis, &mut lo, &mut hi);
            }
            ensure!(
                lo.is_finite() && hi.is_finite(),
                "side camera has no finite posed mesh bounds"
            );
            let mut framing = side_fit(&mut cam_close, basis, lo, hi, clip, n_frames + 2)?;
            framing["azimuth_from_forward_deg"] =
                json!(back.dot(animal_left).atan2(back.dot(animal_fwd)).to_degrees());
            framing["elevation_deg"] = json!(back.y.asin().to_degrees());
            framing["eye_above_deck_m"] = json!(cam_close.eye[1] - perch_pos.y);
            (framing, probe)
        }
    } else {
        (Value::Null, Value::Null)
    };

    let mut world = bundle.world;

    let (snout_merlon_m, snout_merlon_at) = if scratch_loop_only {
        let merlons = gatehouse_merlon_tris(&world.scene.shapes, perch_pos, perch_pos.y);
        let rig = dragon_mesh.rig.as_ref().context("dragon model has no rig")?;
        let (t0, t1) = scratch_anatomy_json
            .get("contact_window_s")
            .and_then(|v| v.as_array())
            .and_then(|a| {
                Some((
                    a.first()?.as_f64()? as f32,
                    a.get(1)?.as_f64()? as f32,
                ))
            })
            .unwrap_or((1.25, 2.24));
        let (dist, at) = snout_merlon_clearance(
            rig,
            &dragon_mesh,
            &info,
            &scratch_compiled,
            &rest_pose,
            dragon_model,
            &merlons,
            t0,
            t1,
        );
        (
            json!({
                "min_distance_m": dist,
                "threshold_m": 0.05,
                "merlon_tris": merlons.len(),
                "closest_snout_m": at.to_array(),
                "contact_window_s": [t0, t1],
                "pass": dist >= 0.05 && merlons.len() > 32,
            }),
            dist,
        )
    } else {
        (Value::Null, f32::INFINITY)
    };

    let renderer_job = renderer_job.unwrap_or_else(|| startup::spawn_renderer(SIZE, 1));
    let (adapter, mut renderer) = startup::join_renderer(renderer_job)?;
    renderer.set_temporal(Temporal {
        enabled: false,
        ..Temporal::default()
    });
    let auto_exposure = AutoExposure {
        enabled: false,
        ..AutoExposure::default()
    };
    renderer.set_auto_exposure(auto_exposure);
    renderer.set_gi(gi_settings);

    let exposure_desc = render_desc.as_ref().and_then(|r| r.auto_exposure.clone());
    let mut luts = shot_look::Luts::default();
    let full = [0, 0, SIZE[0], SIZE[1]];

    let mut camera_reports = serde_json::Map::new();
    let cams_to_render: Vec<GateCamera> = if scratch_loop_only {
        vec![cam_close.clone()]
    } else {
        vec![cam_orbit, cam_close.clone()]
    };
    for cam in cams_to_render {
        if world.time_of_day != cam.time {
            world.set_time_of_day(cam.time);
        }
        world.update_lod(Vec3::from(cam.eye));
        // Append our perched dragon shape AFTER update_lod so scatter tail updates never drop it.
        let mut shapes: Vec<Shape> = world.scene.shapes.iter().cloned().collect();
        shapes.retain(|s| s.object.as_deref() != Some("dragon_perched"));
        shapes.push(dragon_shape.clone());
        world.scene.shapes = Arc::from(shapes);

        apply_world(&mut renderer, &world);
        let grade = shot_look::grade_for(Some(&cam), true, &mut luts)?;
        {
            let l = grade.lut.as_deref().map(|l| (l, grade.lut_strength));
            let kf = world_kf.map_or([3.0, 5.0], |b| [b[0] as f32, b[1] as f32]);
            let grey = shot_look::incident_grey(
                world.environment.illuminance,
                0.5 * (kf[0] + kf[1]),
                &world.post_fx,
            );
            renderer.set_auto_exposure(shot_look::exposure_for_view(
                auto_exposure,
                exposure_desc.as_ref(),
                &world.post_fx,
                l,
                Some((grey, 0.18)),
            ));
        }
        renderer.set_grade(grade);
        renderer.set_depth_of_field(cam.dof.unwrap_or_default());
        renderer.time_seconds = WORLD_TIME_S;
        renderer.camera = Some(cam.pose_range(clip.0, clip.1).camera(Mode::Diorama, SIZE));

        // Converge GI once with the perched dragon present.
        *pose_cell.lock().unwrap() = on_scratch_pose.clone();
        let _ = renderer.gi_converge(&world.scene, Mode::Diorama, full, 400)?;

        let mut shots: Vec<(&str, RgbImage)> = Vec::new();
        let tags: Vec<(&str, &Pose)> = if scratch_loop_only {
            vec![("off", &off_pose), ("on_scratch", &on_scratch_pose)]
        } else {
            vec![
                ("off", &off_pose),
                ("on_crouch", &on_crouch_pose),
                ("on_scratch", &on_scratch_pose),
            ]
        };
        for (tag, pose) in tags {
            *pose_cell.lock().unwrap() = pose.clone();
            renderer.reset_temporal_history();
            let ticket = renderer.draw(&world.scene, Mode::Diorama, full, false, None, None)?;
            renderer.gpu.wait(ticket)?;
            let img = capture_rgb(&renderer, SIZE)?;
            let fname = format!("{}_{tag}.jpg", cam.name);
            save_jpg(&img, &out.join(&fname))?;
            shots.push((tag, img));
        }

        let mut cam_entry = json!({
            "eye": cam.eye,
            "target": cam.target,
            "fov_y_rad": cam.fov_y_rad,
        });
        if let Some((_, img_crouch)) = shots.iter().find(|(t, _)| *t == "on_crouch") {
            let d = pixel_diff_stats(&shots[0].1, img_crouch);
            ensure!(
                d["changed_pixels"].as_u64().unwrap_or(0) > 0,
                "{}: off vs on_crouch produced 0 changed pixels",
                cam.name
            );
            cam_entry["diff_off_vs_on_crouch"] = d;
        }
        if let Some((_, img_scratch)) = shots.iter().find(|(t, _)| *t == "on_scratch") {
            let d = pixel_diff_stats(&shots[0].1, img_scratch);
            ensure!(
                d["changed_pixels"].as_u64().unwrap_or(0) > 0,
                "{}: off vs on_scratch produced 0 changed pixels",
                cam.name
            );
            cam_entry["diff_off_vs_on_scratch"] = d;
        }
        camera_reports.insert(cam.name.to_owned(), cam_entry);
    }

    let mut loop_meta = Value::Null;
    if scratch_loop_only {
        let frames_dir = out.join("loop_frames");
        std::fs::create_dir_all(&frames_dir)?;
        renderer.resize(LOOP_SIZE)?;
        let loop_vp = [0, 0, LOOP_SIZE[0], LOOP_SIZE[1]];
        renderer.camera = Some(
            cam_close
                .pose_range(clip.0, clip.1)
                .camera(Mode::Diorama, LOOP_SIZE),
        );
        let rig = dragon_mesh.rig.as_ref().context("dragon model has no rig")?;
        let measure_mm = |pose: &Pose| -> Result<f32> {
            let mm = 1000.0 * info.scratch_claw_to_cheek_m(rig, pose, scratch_effector, scale);
            ensure!(
                mm.is_finite() && mm >= 0.0,
                "invalid claw-to-cheek distance: {mm}"
            );
            Ok(mm)
        };
        let still_claw_to_cheek_mm = measure_mm(&on_scratch_pose)?;
        let mut frame_claw_to_cheek_mm = Vec::with_capacity(n_frames as usize);
        for i in 0..n_frames {
            let clip_t = frame_clip_time(i);
            let mut p = rest_pose.clone();
            PerchActClip::sample_compiled_into(&scratch_compiled, clip_t, &mut p);
            frame_claw_to_cheek_mm.push(measure_mm(&p)?);
            *pose_cell.lock().unwrap() = p;
            renderer.reset_temporal_history();
            let ticket =
                renderer.draw(&world.scene, Mode::Diorama, loop_vp, false, None, None)?;
            renderer.gpu.wait(ticket)?;
            let img = capture_rgb(&renderer, LOOP_SIZE)?;
            save_jpg(&img, &frames_dir.join(format!("frame_{i:03}.jpg")))?;
        }
        loop_meta = json!({
            "size": LOOP_SIZE,
            "fps": fps,
            "mode": scratch_mode,
            "duration_s": n_frames as f32 / fps as f32,
            "frames": n_frames,
            "clip_t_start_s": frame_clip_time(0),
            "clip_t_end_s": frame_clip_time(n_frames - 1),
            "clip_wrap_t_s": scratch_compiled.duration,
            "clip_contact_window_s": scratch_contact,
            "frame_clip_times_s": (0..n_frames).map(frame_clip_time).collect::<Vec<_>>(),
            "frame_claw_to_cheek_mm": frame_claw_to_cheek_mm,
            "on_still": {"clip_t_s": still_t, "claw_to_cheek_mm": still_claw_to_cheek_mm},
        });
    }

    let commit = std::env::var("AGF_BUILD_COMMIT").unwrap_or_else(|_| "unknown".to_owned());
    let backend = format!("{:?}", adapter.backend).to_lowercase();
    let metrics = json!({
        "commit": commit,
        "world": world_path,
        "model": model_name,
        "skeleton_map": "wyvern_v2",
        "backend": backend,
        "adapter": adapter.name,
        "driver": adapter.driver,
        "size": SIZE,
        "world_time_s": WORLD_TIME_S,
        "perch": {
            "tower_id": if r7_shot_b { "keep_top" } else { "gatehouse" },
            "position_m": perch_pos.to_array(),
            "yaw_deg": perch_yaw_deg,
            "deck_scan": deck_diag,
        },
        "scratch_anatomy": scratch_anatomy_json,
        "scratch_lint": scratch_lint_json,
        "foot_contact": {
            "off": contact_off,
            "on_crouch": contact_crouch,
            "on_scratch": contact_scratch,
        },
        "cameras": camera_reports,
        "scratch_loop": loop_meta,
        "snout_merlon": snout_merlon_m,
        "side_framing": side_framing,
        "old_side_object_probe": old_side_probe,
        "module_library_manifest_sha256": library_manifest,
        "scatter_stats": bundle.stats.get("scatter"),
        "world_diagnostics": bundle.diagnostics,
    });
    std::fs::write(
        out.join("metrics.json"),
        serde_json::to_vec_pretty(&metrics)?,
    )?;
    println!("{}", serde_json::to_string_pretty(&metrics)?);
    if scratch_loop_only {
        if !r7_shot_b {
            let dist = snout_merlon_at;
            let tris = metrics["snout_merlon"]["merlon_tris"].as_u64().unwrap_or(0);
            ensure!(
                tris > 32 && dist >= 0.05,
                "snout must stay >= 0.05 m from gatehouse merlons, got {:.4} m over {tris} merlon tris ({})",
                dist,
                metrics["snout_merlon"]
            );
        }
        ensure!(
            metrics["scratch_lint"]["pass"].as_bool() == Some(true),
            "HeadScratch lint failed on the review rig: {}",
            metrics["scratch_lint"]["failures"]
        );
        let side_tilt = metrics["scratch_lint"]["head_scratch"]["head_side_tilt_deg"]
            .as_f64()
            .unwrap_or(0.0);
        let min_tilt = if contact_review || r7_shot_b {
            20.0
        } else {
            MIN_SIDE_TILT_DEG
        };
        ensure!(
            side_tilt >= min_tilt,
            "HeadScratch min contact side tilt {side_tilt:.2}° < {min_tilt:.0}°"
        );
        let effector = metrics["scratch_anatomy"]["effector"]
            .as_str()
            .unwrap_or("");
        let reach_ratio = metrics["scratch_anatomy"]["hind_reach_ratio"]
            .as_f64()
            .unwrap_or(f64::INFINITY);
        ensure!(
            effector == "hind_foot_left" && reach_ratio <= 0.98_f32 as f64,
            "HeadScratch must scratch with the hind foot at <= 0.98 reach, got {effector} ({reach_ratio})"
        );
        let strokes = metrics["scratch_lint"]["head_scratch"]["stroke_count"].as_u64();
        let expected = if contact_review || r7_shot_b { 3 } else { 4 };
        ensure!(
            strokes == Some(expected),
            "expected {expected} measured strokes, got {strokes:?}"
        );
        if contact_review || r7_shot_b {
            let first = frame_clip_time(0);
            let last = frame_clip_time(n_frames - 1);
            let [start, end] = scratch_contact;
            if contact_review {
                ensure!(
                    start <= first && last <= end,
                    "review frames leave the contact window"
                );
            }
            let peaks = metrics["scratch_lint"]["head_scratch"]["stroke_peak_times_s"]
                .as_array()
                .context("missing measured stroke peaks")?;
            ensure!(
                peaks.len() == expected as usize
                    && peaks.iter().all(|peak| {
                        peak.as_f64()
                            .is_some_and(|t| (f64::from(first)..=f64::from(last)).contains(&t))
                    }),
                "review frames do not span all measured stroke peaks: {peaks:?}"
            );
        }
    }
    Ok(())
}
