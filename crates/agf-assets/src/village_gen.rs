//! Procedural medieval outdoor village, castle keep, rotating windmill, lakeside pier & rowboat,
//! arched stone bridge, market props, shoreline boulders, and lush summer/autumn 3D tree presets
//! (`agf-mesh/0.1`).
//!
//! Every preset builds deterministically via [`crate::mesh_gen::build_glb`], embeds seamless
//! procedural PBR textures from [`crate::mat_gen`], rests cleanly grounded at `y = 0`, is centered
//! on the XZ origin, and passes [`crate::mesh_gen::audit_glb`] with zero diagnostics.

use crate::building_style::{self, BuildingKind};
use agf_wb_kit::building_style::BuildingStyle;
use crate::mat_gen::{MatPreset, MatRecipe};
use crate::mesh_gen::{MeshMaterialSpec, MeshPart, MeshRecipe, RepeatSpec, ShapeOp, SocketSpec};
use glam::{EulerRot, Mat4, Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::f64::consts::PI;

const MAT_TEX_SIZE: u32 = 128;

/// Deterministic splitmix32 PRNG for repeatable organic variation in trees and boulders.
pub(crate) struct DetRng {
    state: u32,
}

impl DetRng {
    pub(crate) fn new(seed: u32) -> Self {
        Self {
            state: seed ^ 0x9e37_79b9,
        }
    }

    fn next_u32(&mut self) -> u32 {
        self.state = self.state.wrapping_add(0x9e37_79b9);
        let mut z = self.state;
        z = (z ^ (z >> 16)).wrapping_mul(0x85eb_ca6b);
        z = (z ^ (z >> 13)).wrapping_mul(0xc2b2_ae35);
        z ^ (z >> 16)
    }

    /// Uniform float in `[0.0, 1.0)`.
    pub(crate) fn f01(&mut self) -> f32 {
        (self.next_u32() >> 8) as f32 * (1.0 / 16_777_216.0)
    }

    /// Uniform float in `[lo, hi]`.
    pub(crate) fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.f01()
    }
}

pub(crate) fn mat_pbr(
    preset: MatPreset,
    seed: u32,
    tile_scale: f32,
    base_tint: Option<[f32; 3]>,
    roughness_scale: Option<f32>,
) -> MeshMaterialSpec {
    MeshMaterialSpec {
        base_color: [1.0, 1.0, 1.0, 1.0],
        metallic: 1.0,
        roughness: 1.0,
        emissive: [0.0; 3],
        mat_recipe: Some(MatRecipe {
            preset,
            size: MAT_TEX_SIZE,
            seed,
            base_tint,
            emissive_tint: None,
            roughness_scale,
            metallic_override: None,
            tile_scale: Some(tile_scale),
        }),
    }
}

fn mat_window_glow(seed: u32, tile_scale: f32, hdr_boost: f32) -> MeshMaterialSpec {
    MeshMaterialSpec {
        base_color: [1.0, 1.0, 1.0, 1.0],
        metallic: 1.0,
        roughness: 1.0,
        emissive: [hdr_boost, hdr_boost * 0.88, hdr_boost * 0.72],
        mat_recipe: Some(MatRecipe {
            preset: MatPreset::WarmWindowGlow,
            size: MAT_TEX_SIZE,
            seed,
            base_tint: None,
            emissive_tint: Some([1.0, 0.66, 0.24]),
            roughness_scale: None,
            metallic_override: None,
            tile_scale: Some(tile_scale),
        }),
    }
}

fn mat_solid(
    base_color: [f32; 4],
    metallic: f32,
    roughness: f32,
    emissive: [f32; 3],
) -> MeshMaterialSpec {
    MeshMaterialSpec {
        base_color,
        metallic,
        roughness,
        emissive,
        mat_recipe: None,
    }
}

#[inline]
pub(crate) fn safe_bevel(size: [f32; 3], bevel: f32) -> f32 {
    if bevel <= 0.0 {
        0.0
    } else {
        bevel.min(size[0].min(size[1]).min(size[2]) * 0.40)
    }
}

fn box_part(
    id: impl Into<String>,
    material: impl Into<String>,
    pos: [f32; 3],
    size: [f32; 3],
    bevel: f32,
) -> MeshPart {
    MeshPart {
        id: id.into(),
        material: material.into(),
        pos,
        rot_deg: [0.0; 3],
        scale: [1.0; 3],
        repeat: None,
        shape: ShapeOp::Box {
            size,
            bevel: safe_bevel(size, bevel),
        },
    }
}

fn rot_box_part(
    id: impl Into<String>,
    material: impl Into<String>,
    pos: [f32; 3],
    rot_deg: [f32; 3],
    size: [f32; 3],
    bevel: f32,
) -> MeshPart {
    MeshPart {
        id: id.into(),
        material: material.into(),
        pos,
        rot_deg,
        scale: [1.0; 3],
        repeat: None,
        shape: ShapeOp::Box {
            size,
            bevel: safe_bevel(size, bevel),
        },
    }
}

#[allow(clippy::too_many_arguments)]
fn cyl_part(
    id: impl Into<String>,
    material: impl Into<String>,
    pos: [f32; 3],
    rot_deg: [f32; 3],
    radius_top: f32,
    radius_bottom: f32,
    height: f32,
    segments: u32,
) -> MeshPart {
    MeshPart {
        id: id.into(),
        material: material.into(),
        pos,
        rot_deg,
        scale: [1.0; 3],
        repeat: None,
        shape: ShapeOp::Cylinder {
            radius_top,
            radius_bottom,
            height,
            segments,
        },
    }
}

fn lathe_part(
    id: impl Into<String>,
    material: impl Into<String>,
    pos: [f32; 3],
    rot_deg: [f32; 3],
    profile: Vec<[f32; 2]>,
    segments: u32,
    close_caps: bool,
) -> MeshPart {
    MeshPart {
        id: id.into(),
        material: material.into(),
        pos,
        rot_deg,
        scale: [1.0; 3],
        repeat: None,
        shape: ShapeOp::Lathe {
            profile,
            segments,
            close_caps,
        },
    }
}

fn extrude_part(
    id: impl Into<String>,
    material: impl Into<String>,
    pos: [f32; 3],
    rot_deg: [f32; 3],
    polygon: Vec<[f32; 2]>,
    depth: f32,
) -> MeshPart {
    MeshPart {
        id: id.into(),
        material: material.into(),
        pos,
        rot_deg,
        scale: [1.0; 3],
        repeat: None,
        shape: ShapeOp::Extrude { polygon, depth },
    }
}

pub(crate) fn quat_to_yxz_deg(q: Quat) -> [f32; 3] {
    let (ry, rx, rz) = q.normalize().to_euler(EulerRot::YXZ);
    [rx.to_degrees(), ry.to_degrees(), rz.to_degrees()]
}

/// Compute `YXZ` Euler degrees that rotate local `+Y` to point along `dir`.
fn y_axis_rot_deg(dir: Vec3) -> [f32; 3] {
    let d = dir.normalize_or_zero();
    if d.length_squared() < 0.5 {
        return [0.0; 3];
    }
    let pitch = d.y.clamp(-1.0, 1.0).acos();
    let horiz = d.x.hypot(d.z);
    let yaw = if horiz > 1e-6 { d.x.atan2(d.z) } else { 0.0 };
    [pitch.to_degrees(), yaw.to_degrees(), 0.0]
}

/// Box timber strut spanning cleanly from `p0` to `p1` with cross-section `(width, depth)`.
fn beam_between(
    id: impl Into<String>,
    material: impl Into<String>,
    p0: Vec3,
    p1: Vec3,
    width: f32,
    depth: f32,
) -> MeshPart {
    let delta = p1 - p0;
    let len = delta.length().max(0.02);
    let mid = (p0 + p1) * 0.5;
    let size = [width, len, depth];
    rot_box_part(id, material, mid.to_array(), y_axis_rot_deg(delta), size, 0.0)
}

/// Tapered cylindrical branch/trunk segment starting at `p0` and ending at `p1`.
#[allow(clippy::too_many_arguments)]
fn branch_between(
    id: impl Into<String>,
    material: impl Into<String>,
    p0: Vec3,
    p1: Vec3,
    radius_bottom: f32,
    radius_top: f32,
    segments: u32,
) -> MeshPart {
    let delta = p1 - p0;
    let len = delta.length().max(0.02);
    cyl_part(
        id,
        material,
        p0.to_array(),
        y_axis_rot_deg(delta),
        radius_top,
        radius_bottom,
        len,
        segments,
    )
}

/// Add a medieval timber-framed glowing window on a wall facing `+Z`, `-Z`, `+X`, or `-X`.
#[allow(clippy::too_many_arguments)]
fn push_framed_window(
    parts: &mut Vec<MeshPart>,
    prefix: &str,
    center: [f32; 3],
    width: f32,
    height: f32,
    facing_x: bool,
    out_sign: f32,
    window_mat: &str,
    timber_mat: &str,
) {
    let glass_thick = 0.06;
    let frame_bar = 0.075;
    let frame_depth = 0.11;
    let sill_depth = 0.16;

    if facing_x {
        let x_glass = center[0] + out_sign * 0.015;
        let x_frame = center[0] + out_sign * 0.035;
        let x_sill = center[0] + out_sign * 0.055;
        parts.push(box_part(
            format!("{prefix}_pane"),
            window_mat,
            [x_glass, center[1], center[2]],
            [glass_thick, height, width],
            0.0,
        ));
        parts.push(box_part(
            format!("{prefix}_lintel"),
            timber_mat,
            [x_frame, center[1] + height * 0.5 + frame_bar * 0.45, center[2]],
            [frame_depth, frame_bar * 1.15, width + frame_bar * 2.4],
            0.0,
        ));
        parts.push(box_part(
            format!("{prefix}_sill"),
            timber_mat,
            [x_sill, center[1] - height * 0.5 - frame_bar * 0.45, center[2]],
            [sill_depth, frame_bar * 1.1, width + frame_bar * 2.8],
            0.0,
        ));
        for (tag, sz) in [("l", -1.0_f32), ("r", 1.0_f32)] {
            parts.push(box_part(
                format!("{prefix}_jamb_{tag}"),
                timber_mat,
                [x_frame, center[1], center[2] + sz * (width * 0.5 + frame_bar * 0.45)],
                [frame_depth, height + frame_bar * 0.2, frame_bar],
                0.0,
            ));
        }
    } else {
        let z_glass = center[2] + out_sign * 0.015;
        let z_frame = center[2] + out_sign * 0.035;
        let z_sill = center[2] + out_sign * 0.055;
        parts.push(box_part(
            format!("{prefix}_pane"),
            window_mat,
            [center[0], center[1], z_glass],
            [width, height, glass_thick],
            0.0,
        ));
        parts.push(box_part(
            format!("{prefix}_lintel"),
            timber_mat,
            [center[0], center[1] + height * 0.5 + frame_bar * 0.45, z_frame],
            [width + frame_bar * 2.4, frame_bar * 1.15, frame_depth],
            0.0,
        ));
        parts.push(box_part(
            format!("{prefix}_sill"),
            timber_mat,
            [center[0], center[1] - height * 0.5 - frame_bar * 0.45, z_sill],
            [width + frame_bar * 2.8, frame_bar * 1.1, sill_depth],
            0.0,
        ));
        for (tag, sx) in [("l", -1.0_f32), ("r", 1.0_f32)] {
            parts.push(box_part(
                format!("{prefix}_jamb_{tag}"),
                timber_mat,
                [center[0] + sx * (width * 0.5 + frame_bar * 0.45), center[1], z_frame],
                [frame_bar, height + frame_bar * 0.2, frame_depth],
                0.0,
            ));
        }
    }
}

fn det_cos_sin(step: u32, total: u32) -> (f32, f32) {
    let angle = 2.0 * PI * (step as f64) / (total as f64);
    let c = angle.cos() as f32;
    let s = angle.sin() as f32;
    let snap = |x: f32| if x.abs() < 1e-6 { 0.0 } else { x };
    (snap(c), snap(s))
}

pub(crate) fn euler_deg_to_quat(rot_deg: [f32; 3]) -> Quat {
    let rx = (rot_deg[0] as f64).to_radians() as f32;
    let ry = (rot_deg[1] as f64).to_radians() as f32;
    let rz = (rot_deg[2] as f64).to_radians() as f32;
    Quat::from_euler(EulerRot::YXZ, ry, rx, rz).normalize()
}

/// Compute exact transformed bounds of a [`MeshRecipe`] directly from its primitive math
/// (matching [`crate::mesh_gen::build_glb`] without baking textures).
fn compute_recipe_bounds(recipe: &MeshRecipe) -> (Vec3, Vec3) {
    let mut bmin = Vec3::splat(f32::INFINITY);
    let mut bmax = Vec3::splat(f32::NEG_INFINITY);

    let mut visit_pt = |world: Mat4, p: Vec3| {
        let wp = world.transform_point3(p);
        bmin = bmin.min(wp);
        bmax = bmax.max(wp);
    };

    for part in &recipe.parts {
        let base_t = Mat4::from_scale_rotation_translation(
            Vec3::from_array(part.scale),
            euler_deg_to_quat(part.rot_deg),
            Vec3::from_array(part.pos),
        );

        let mut transforms = Vec::new();
        if let Some(rep) = &part.repeat {
            for k in 0..rep.count {
                let kf = k as f32;
                let step_scale = Vec3::new(
                    rep.step_scale[0].powi(k as i32),
                    rep.step_scale[1].powi(k as i32),
                    rep.step_scale[2].powi(k as i32),
                );
                let step_rot = euler_deg_to_quat([
                    rep.step_rot_deg[0] * kf,
                    rep.step_rot_deg[1] * kf,
                    rep.step_rot_deg[2] * kf,
                ]);
                let step_pos = Vec3::from_array(rep.step_pos) * kf;
                transforms
                    .push(Mat4::from_scale_rotation_translation(step_scale, step_rot, step_pos) * base_t);
            }
        } else {
            transforms.push(base_t);
        }

        for world in transforms {
            match &part.shape {
                ShapeOp::Box { size, bevel } => {
                    let hx = size[0] * 0.5;
                    let hy = size[1] * 0.5;
                    let hz = size[2] * 0.5;
                    let b = bevel.min(hx.min(hy).min(hz) * 0.45).max(0.0);
                    if b <= 1e-5 {
                        for &sx in &[-1.0_f32, 1.0] {
                            for &sy in &[-1.0_f32, 1.0] {
                                for &sz in &[-1.0_f32, 1.0] {
                                    visit_pt(world, Vec3::new(sx * hx, sy * hy, sz * hz));
                                }
                            }
                        }
                    } else {
                        let (ix, iy, iz) = (hx - b, hy - b, hz - b);
                        for &sx in &[-1.0_f32, 1.0] {
                            for &sy in &[-1.0_f32, 1.0] {
                                for &sz in &[-1.0_f32, 1.0] {
                                    visit_pt(world, Vec3::new(sx * hx, sy * iy, sz * iz));
                                    visit_pt(world, Vec3::new(sx * ix, sy * hy, sz * iz));
                                    visit_pt(world, Vec3::new(sx * ix, sy * iy, sz * hz));
                                }
                            }
                        }
                    }
                }
                ShapeOp::Cylinder {
                    radius_top,
                    radius_bottom,
                    height,
                    segments,
                } => {
                    for s in 0..*segments {
                        let (c, sn) = det_cos_sin(s, *segments);
                        visit_pt(world, Vec3::new(*radius_bottom * c, 0.0, -*radius_bottom * sn));
                        visit_pt(world, Vec3::new(*radius_top * c, *height, -*radius_top * sn));
                    }
                }
                ShapeOp::Lathe {
                    profile, segments, ..
                } => {
                    for &[r, y] in profile {
                        if r <= 1e-6 {
                            visit_pt(world, Vec3::new(0.0, y, 0.0));
                        } else {
                            for s in 0..*segments {
                                let (c, sn) = det_cos_sin(s, *segments);
                                visit_pt(world, Vec3::new(r * c, y, -r * sn));
                            }
                        }
                    }
                }
                ShapeOp::Sphere {
                    radius,
                    rings,
                    segments,
                } => {
                    for r in 0..=*rings {
                        let phi = PI * (r as f64) / (*rings as f64);
                        let sin_p = phi.sin() as f32;
                        let cos_p = phi.cos() as f32;
                        for s in 0..*segments {
                            let (c, sn) = det_cos_sin(s, *segments);
                            let n = Vec3::new(sin_p * c, cos_p, -sin_p * sn).normalize_or_zero();
                            visit_pt(world, n * *radius);
                        }
                    }
                }
                ShapeOp::Extrude { polygon, depth } => {
                    let hz = *depth * 0.5;
                    for &[px, py] in polygon {
                        visit_pt(world, Vec3::new(px, py, -hz));
                        visit_pt(world, Vec3::new(px, py, hz));
                    }
                }
                ShapeOp::Cloth { width, drop, fold_depth, wrinkle, .. } => {
                    // Conservative box: folds, flare and wrinkles stay within this depth.
                    let hz = fold_depth * 2.0 + wrinkle + 0.01;
                    for &sx in &[-0.5_f32, 0.5] {
                        for &(y, z) in &[(0.0, -hz), (0.0, hz), (-*drop, -hz), (-*drop, hz)] {
                            visit_pt(world, Vec3::new(sx * width, y, z));
                        }
                    }
                }
                ShapeOp::Column { radius, height, .. } => {
                    let hw = *radius * 1.325;
                    for &sx in &[-1.0_f32, 1.0] {
                        for &sz in &[-1.0_f32, 1.0] {
                            visit_pt(world, Vec3::new(sx * hw, 0.0, sz * hw));
                            visit_pt(world, Vec3::new(sx * hw, *height, sz * hw));
                        }
                    }
                }
            }
        }
    }

    (bmin, bmax)
}

/// Ground `min_y = 0.0` and center XZ bounds around `(0.0, 0.0)` while preserving exact socket
/// offsets relative to the mesh geometry.
pub(crate) fn recenter_and_ground(recipe: &mut MeshRecipe) {
    let (bmin, bmax) = compute_recipe_bounds(recipe);
    if !bmin.is_finite() || !bmax.is_finite() {
        return;
    }
    let dx = -((bmin.x + bmax.x) * 0.5);
    let dy = -bmin.y;
    let dz = -((bmin.z + bmax.z) * 0.5);
    let snap = |v: f32| {
        let q = (v * 10_000.0).round() / 10_000.0;
        if q.abs() < 1e-6 { 0.0 } else { q }
    };
    let shift = [snap(dx), snap(dy), snap(dz)];
    if shift == [0.0, 0.0, 0.0] {
        return;
    }
    for part in &mut recipe.parts {
        part.pos[0] += shift[0];
        part.pos[1] += shift[1];
        part.pos[2] += shift[2];
    }
    for sock in &mut recipe.sockets {
        sock.pos[0] += shift[0];
        sock.pos[1] += shift[1];
        sock.pos[2] += shift[2];
    }
}

/// Authentic 2-story medieval half-timbered Tudor village house (`~6.2m x 5.2m x 7.8m`).
///
/// Features a fieldstone masonry foundation plinth, warm lime plaster ground floor, overhanging
/// 2nd-story jetty supported by angled oak corbel brackets, full proud dark-oak skeleton with
/// X-braces, steep pitched slate gable roof, dark oak doorway with awning, warm glowing mullioned
/// windows, and a stone side chimney with a `"chimney_top"` socket.
///
/// Side of the house where the stone chimney stack sits (ARCH-M3B B5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChimneySide {
    Left,
    Right,
}

impl ChimneySide {
    #[inline]
    pub fn sign(self) -> f32 {
        match self {
            Self::Left => -1.0,
            Self::Right => 1.0,
        }
    }
}

/// Optional material tint specification (ARCH-M3B B5).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum TintSpec {
    Default,
    Rgb { rgb: [f32; 3] },
}

impl TintSpec {
    #[inline]
    pub fn as_option(self) -> Option<[f32; 3]> {
        match self {
            Self::Default => None,
            Self::Rgb { rgb } => Some(rgb),
        }
    }
}

/// Medieval village preset family supported by the B5 variant planner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VillageFamily {
    TudorHouse,
    ThatchedCottage,
}

/// Discrete front doorway horizontal layout for Tudor houses (ARCH-M3B D3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TudorDoorLayout {
    Center,
    OffsetLeft,
}

impl TudorDoorLayout {
    #[inline]
    pub fn door_x(self) -> f32 {
        match self {
            Self::Center => 0.0,
            Self::OffsetLeft => -0.75,
        }
    }
}

/// Discrete front gable accent for Tudor houses (ARCH-M3B D3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TudorGableAccent {
    StandardAtticWindow,
    FinialDormerWindow,
}

/// Discrete ground-floor front window layout for Tudor houses (ARCH-M3B D3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TudorGroundWindowLayout {
    TwinFlanking,
    SingleRight,
}

/// Declarative proportion and architectural layout parameters for [`build_tudor_house_kernel`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TudorParams {
    pub recipe_name: String,
    pub width_m: f32,
    pub depth_m: f32,
    pub plinth_h_m: f32,
    pub ground_floor_h_m: f32,
    pub upper_floor_h_m: f32,
    pub gable_h_m: f32,
    pub jetty_overhang_m: f32,
    pub chimney_side: ChimneySide,
    pub door_layout: TudorDoorLayout,
    pub gable_accent: TudorGableAccent,
    pub ground_window_layout: TudorGroundWindowLayout,
    pub plaster_tint: TintSpec,
    pub seed_base: u32,
}

/// Declarative proportion and architectural parameters for [`build_thatched_cottage_kernel`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThatchParams {
    pub recipe_name: String,
    pub width_m: f32,
    pub depth_m: f32,
    pub plinth_h_m: f32,
    pub wall_h_m: f32,
    pub gable_h_m: f32,
    pub chimney_side: ChimneySide,
    pub thatch_tint: TintSpec,
    pub seed_base: u32,
}

/// Default Rust parameter table for Tudor house variants `0..3` (wraps mod 3).
pub fn default_tudor_params(variant: u8) -> TudorParams {
    match variant % 3 {
        0 => TudorParams {
            recipe_name: "tudor_house_v0".into(),
            width_m: 6.2_f32,
            depth_m: 5.2_f32,
            plinth_h_m: 0.72_f32,
            ground_floor_h_m: 2.45_f32,
            upper_floor_h_m: 2.30_f32,
            gable_h_m: 2.35_f32,
            jetty_overhang_m: 0.35_f32,
            chimney_side: ChimneySide::Right,
            door_layout: TudorDoorLayout::Center,
            gable_accent: TudorGableAccent::StandardAtticWindow,
            ground_window_layout: TudorGroundWindowLayout::TwinFlanking,
            plaster_tint: TintSpec::Default,
            seed_base: 1100,
        },
        1 => TudorParams {
            recipe_name: "tudor_house_v1".into(),
            width_m: 6.7_f32,
            depth_m: 5.0_f32,
            plinth_h_m: 0.68_f32,
            ground_floor_h_m: 2.50_f32,
            upper_floor_h_m: 2.35_f32,
            gable_h_m: 2.55_f32,
            jetty_overhang_m: 0.38_f32,
            chimney_side: ChimneySide::Left,
            door_layout: TudorDoorLayout::Center,
            gable_accent: TudorGableAccent::FinialDormerWindow,
            ground_window_layout: TudorGroundWindowLayout::TwinFlanking,
            plaster_tint: TintSpec::Rgb {
                rgb: [1.03, 0.98, 0.90],
            },
            seed_base: 1137,
        },
        _ => TudorParams {
            recipe_name: "tudor_house_v2".into(),
            width_m: 5.6_f32,
            depth_m: 5.4_f32,
            plinth_h_m: 0.78_f32,
            ground_floor_h_m: 2.35_f32,
            upper_floor_h_m: 2.25_f32,
            gable_h_m: 2.25_f32,
            jetty_overhang_m: 0.34_f32,
            chimney_side: ChimneySide::Right,
            door_layout: TudorDoorLayout::OffsetLeft,
            gable_accent: TudorGableAccent::StandardAtticWindow,
            ground_window_layout: TudorGroundWindowLayout::SingleRight,
            plaster_tint: TintSpec::Rgb {
                rgb: [0.96, 0.95, 0.92],
            },
            seed_base: 1174,
        },
    }
}

/// Default Rust parameter table for thatched cottage variants `0..2` (wraps mod 2).
pub fn default_thatch_params(variant: u8) -> ThatchParams {
    if variant % 2 == 0 {
        ThatchParams {
            recipe_name: "thatched_cottage_v0".into(),
            width_m: 5.4_f32,
            depth_m: 4.2_f32,
            plinth_h_m: 0.48_f32,
            wall_h_m: 1.92_f32,
            gable_h_m: 2.20_f32,
            chimney_side: ChimneySide::Right,
            thatch_tint: TintSpec::Default,
            seed_base: 1400,
        }
    } else {
        ThatchParams {
            recipe_name: "thatched_cottage_v1".into(),
            width_m: 5.8_f32,
            depth_m: 4.0_f32,
            plinth_h_m: 0.52_f32,
            wall_h_m: 1.96_f32,
            gable_h_m: 2.26_f32,
            chimney_side: ChimneySide::Left,
            thatch_tint: TintSpec::Rgb {
                rgb: [1.06, 1.01, 0.90],
            },
            seed_base: 1441,
        }
    }
}

/// `variant` (`0`, `1`, `2`) varies house proportions, gable silhouette, plaster tone, and chimney
/// placement.
pub fn preset_tudor_house(variant: u8) -> MeshRecipe {
    preset_tudor_house_styled(variant, &BuildingStyle::default())
}

/// [`preset_tudor_house`] with weathering / irregularity options (`BuildingStyle::default()` is
/// byte-identical to the plain preset).
pub fn preset_tudor_house_styled(variant: u8, style: &BuildingStyle) -> MeshRecipe {
    build_tudor_house_kernel(&default_tudor_params(variant), style)
}

/// Pure Rust parameterized geometry kernel for half-timbered Tudor houses (ARCH-M3B B5).
///
/// Consumes validated [`TudorParams`] and [`BuildingStyle`]; calling this with
/// [`default_tudor_params`] and [`BuildingStyle::default`] produces byte-identical golden GLBs.
pub fn build_tudor_house_kernel(params: &TudorParams, style: &BuildingStyle) -> MeshRecipe {
    let w = params.width_m;
    let d = params.depth_m;
    let plinth_h = params.plinth_h_m;
    let gf_h = params.ground_floor_h_m;
    let uf_h = params.upper_floor_h_m;
    let gable_h = params.gable_h_m;
    let jetty_ov = params.jetty_overhang_m;
    let chim_side = params.chimney_side.sign();
    let plaster_tint = params.plaster_tint.as_option();
    let seed_base = params.seed_base;
    let mut materials = BTreeMap::new();
    materials.insert(
        "fieldstone".into(),
        mat_pbr(MatPreset::FieldstoneWall, seed_base + 1, 2.0, None, None),
    );
    materials.insert(
        "plaster".into(),
        mat_pbr(MatPreset::TudorPlaster, seed_base + 2, 2.0, plaster_tint, None),
    );
    materials.insert(
        "dark_timber".into(),
        mat_pbr(MatPreset::DarkTimber, seed_base + 3, 2.0, None, None),
    );
    materials.insert(
        "slate_roof".into(),
        mat_pbr(MatPreset::SlateRoof, seed_base + 4, 2.0, None, None),
    );
    materials.insert("window_glow".into(), mat_window_glow(seed_base + 5, 1.0, 2.6));
    materials.insert(
        "wrought_iron".into(),
        mat_solid([0.14, 0.14, 0.16, 1.0], 0.88, 0.46, [0.0; 3]),
    );

    let mut parts = Vec::new();
    let gf_w = w - 2.0 * jetty_ov;
    let gf_d = d - 2.0 * jetty_ov;
    let gf_y0 = plinth_h;
    let gf_y1 = gf_y0 + gf_h;
    let uf_y0 = gf_y1;
    let uf_y1 = uf_y0 + uf_h;
    let hw = w * 0.5;
    let hd = d * 0.5;
    let hgw = gf_w * 0.5;
    let hgd = gf_d * 0.5;

    // 1. Fieldstone foundation plinth grounded at y = 0.0
    parts.push(box_part(
        "stone_plinth",
        "fieldstone",
        [0.0, plinth_h * 0.5, 0.0],
        [gf_w + 0.16, plinth_h, gf_d + 0.16],
        0.04,
    ));
    // Stone entry doorstep on +Z front
    let door_x = params.door_layout.door_x();
    parts.push(box_part(
        "front_doorstep",
        "fieldstone",
        [door_x, 0.13, hgd + 0.34],
        [1.46, 0.26, 0.58],
        0.025,
    ));
    parts.push(box_part(
        "front_doorstep_upper",
        "fieldstone",
        [door_x, 0.36, hgd + 0.22],
        [1.30, 0.22, 0.34],
        0.02,
    ));

    // 2. Ground floor lime plaster body
    parts.push(box_part(
        "ground_plaster",
        "plaster",
        [0.0, gf_y0 + gf_h * 0.5, 0.0],
        [gf_w, gf_h, gf_d],
        0.015,
    ));

    // Ground floor DarkTimber skeleton (proud +0.04m of plaster)
    let beam_t = 0.16;
    let proud = 0.045;
    // Horizontal sill & jetty belt beams
    parts.push(box_part(
        "gf_sill_beam",
        "dark_timber",
        [0.0, gf_y0 + 0.07, 0.0],
        [gf_w + proud * 2.0, 0.15, gf_d + proud * 2.0],
        0.015,
    ));
    parts.push(box_part(
        "gf_belt_beam",
        "dark_timber",
        [0.0, gf_y1 - 0.06, 0.0],
        [gf_w + proud * 2.2, 0.18, gf_d + proud * 2.2],
        0.015,
    ));

    // Ground floor corner & intermediate vertical posts
    for (xi, sx) in [-1.0_f32, 1.0].into_iter().enumerate() {
        for (zi, sz) in [-1.0_f32, 1.0].into_iter().enumerate() {
            parts.push(box_part(
                format!("gf_corner_{xi}_{zi}"),
                "dark_timber",
                [sx * (hgw + 0.01), gf_y0 + gf_h * 0.5, sz * (hgd + 0.01)],
                [beam_t + 0.04, gf_h + 0.04, beam_t + 0.04],
                0.0,
            ));
        }
    }
    // Mid vertical uprights on front/back and side ground walls
    for (tag, sz) in [("f", 1.0_f32), ("b", -1.0_f32)] {
        for (k, frac) in [-0.36_f32, 0.36].into_iter().enumerate() {
            parts.push(box_part(
                format!("gf_post_{tag}_{k}"),
                "dark_timber",
                [frac * gf_w, gf_y0 + gf_h * 0.5, sz * (hgd + proud * 0.4)],
                [beam_t * 0.85, gf_h, beam_t * 0.65],
                0.0,
            ));
        }
    }
    for (tag, sx) in [("l", -1.0_f32), ("r", 1.0_f32)] {
        parts.push(box_part(
            format!("gf_side_post_{tag}"),
            "dark_timber",
            [sx * (hgw + proud * 0.4), gf_y0 + gf_h * 0.5, 0.0],
            [beam_t * 0.65, gf_h, beam_t * 0.85],
            0.0,
        ));
    }

    // 3. Overhanging 2nd-story jetty + angled DarkTimber corbel brackets!
    parts.push(box_part(
        "jetty_floor_plate",
        "dark_timber",
        [0.0, uf_y0 + 0.11, 0.0],
        [w + 0.10, 0.22, d + 0.10],
        0.02,
    ));
    parts.push(box_part(
        "upper_plaster",
        "plaster",
        [0.0, uf_y0 + 0.18 + (uf_h - 0.18) * 0.5, 0.0],
        [w, uf_h - 0.18, d],
        0.015,
    ));
    parts.push(box_part(
        "eave_wall_plate",
        "dark_timber",
        [0.0, uf_y1 - 0.06, 0.0],
        [w + proud * 2.4, 0.17, d + proud * 2.4],
        0.016,
    ));
    parts.push(box_part(
        "upper_mid_rail",
        "dark_timber",
        [0.0, uf_y0 + uf_h * 0.46, 0.0],
        [w + proud * 1.9, 0.12, d + proud * 1.9],
        0.012,
    ));

    // Angled corbel brackets supporting the overhanging jetty on front, back, and sides
    let brk_y0 = uf_y0 - 0.62;
    let brk_y1 = uf_y0 + 0.06;
    for (tag, sz) in [("f", 1.0_f32), ("b", -1.0_f32)] {
        for (i, bx) in [-hgw + 0.15, -hgw * 0.38, hgw * 0.38, hgw - 0.15]
            .into_iter()
            .enumerate()
        {
            parts.push(beam_between(
                format!("corbel_{tag}_{i}"),
                "dark_timber",
                Vec3::new(bx, brk_y0, sz * (hgd - 0.02)),
                Vec3::new(bx, brk_y1, sz * (hd - 0.04)),
                0.13,
                0.14,
            ));
        }
    }
    for (tag, sx) in [("l", -1.0_f32), ("r", 1.0_f32)] {
        for (i, bz) in [-hgd + 0.25, 0.0, hgd - 0.25].into_iter().enumerate() {
            parts.push(beam_between(
                format!("corbel_{tag}_{i}"),
                "dark_timber",
                Vec3::new(sx * (hgw - 0.02), brk_y0, bz),
                Vec3::new(sx * (hw - 0.04), brk_y1, bz),
                0.14,
                0.13,
            ));
        }
    }

    // Upper floor vertical posts & diagonal X-braces (classic Tudor timber framing!)
    let u_mid = uf_y0 + uf_h * 0.5;
    for (xi, sx) in [-1.0_f32, 1.0].into_iter().enumerate() {
        for (zi, sz) in [-1.0_f32, 1.0].into_iter().enumerate() {
            parts.push(box_part(
                format!("uf_corner_{xi}_{zi}"),
                "dark_timber",
                [sx * (hw + 0.01), u_mid, sz * (hd + 0.01)],
                [beam_t + 0.04, uf_h + 0.04, beam_t + 0.04],
                0.0,
            ));
        }
    }
    // Front & back vertical bays + X-bracing in flanking bays
    let bay_x = hw * 0.34;
    for (tag, sz) in [("f", 1.0_f32), ("b", -1.0_f32)] {
        let z_face = sz * (hd + proud * 0.45);
        for (k, px) in [-bay_x, bay_x].into_iter().enumerate() {
            parts.push(box_part(
                format!("uf_stud_{tag}_{k}"),
                "dark_timber",
                [px, u_mid, z_face],
                [beam_t * 0.85, uf_h, beam_t * 0.65],
                0.0,
            ));
        }
        // Iconic Tudor X-brace timbers on left & right upper bays
        let y_bot = uf_y0 + 0.20;
        let y_top = uf_y1 - 0.10;
        for (side_tag, x0, x1) in [("l", -hw + 0.08, -bay_x), ("r", bay_x, hw - 0.08)] {
            parts.push(beam_between(
                format!("uf_xbrace_{tag}_{side_tag}_a"),
                "dark_timber",
                Vec3::new(x0, y_bot, z_face),
                Vec3::new(x1, y_top, z_face),
                0.11,
                0.09,
            ));
            parts.push(beam_between(
                format!("uf_xbrace_{tag}_{side_tag}_b"),
                "dark_timber",
                Vec3::new(x1, y_bot, z_face),
                Vec3::new(x0, y_top, z_face),
                0.11,
                0.09,
            ));
        }
    }
    // Side walls vertical uprights + diagonal chevron braces
    for (tag, sx) in [("l", -1.0_f32), ("r", 1.0_f32)] {
        let x_face = sx * (hw + proud * 0.45);
        for (k, pz) in [-hd * 0.34, hd * 0.34].into_iter().enumerate() {
            parts.push(box_part(
                format!("uf_side_stud_{tag}_{k}"),
                "dark_timber",
                [x_face, u_mid, pz],
                [beam_t * 0.65, uf_h, beam_t * 0.85],
                0.0,
            ));
        }
        parts.push(beam_between(
            format!("uf_side_diag_{tag}_a"),
            "dark_timber",
            Vec3::new(x_face, uf_y0 + 0.20, -hd + 0.08),
            Vec3::new(x_face, uf_y1 - 0.10, -hd * 0.34),
            0.09,
            0.11,
        ));
        parts.push(beam_between(
            format!("uf_side_diag_{tag}_b"),
            "dark_timber",
            Vec3::new(x_face, uf_y0 + 0.20, hd - 0.08),
            Vec3::new(x_face, uf_y1 - 0.10, hd * 0.34),
            0.09,
            0.11,
        ));
    }

    // 4. Steep pitched gable roof (Extrude gable prism + overhanging SlateRoof slabs + ridge + bargeboards)
    let gable_y0 = uf_y1;
    let ridge_y = gable_y0 + gable_h;
    parts.push(extrude_part(
        "gable_plaster",
        "plaster",
        [0.0, gable_y0, 0.0],
        [0.0; 3],
        vec![[-hw, 0.0], [hw, 0.0], [0.0, gable_h]],
        d,
    ));
    // Timber framing on front & back triangular gables (king post + collar tie + diagonals)
    for (tag, sz) in [("f", 1.0_f32), ("b", -1.0_f32)] {
        let z_g = sz * (hd + proud * 0.5);
        parts.push(box_part(
            format!("gable_king_{tag}"),
            "dark_timber",
            [0.0, gable_y0 + gable_h * 0.5, z_g],
            [0.14, gable_h - 0.08, 0.10],
            0.012,
        ));
        parts.push(box_part(
            format!("gable_collar_{tag}"),
            "dark_timber",
            [0.0, gable_y0 + gable_h * 0.44, z_g],
            [w * 0.56, 0.13, 0.10],
            0.012,
        ));
        for (st, sx) in [("l", -1.0_f32), ("r", 1.0_f32)] {
            parts.push(beam_between(
                format!("gable_strut_{tag}_{st}"),
                "dark_timber",
                Vec3::new(sx * hw * 0.52, gable_y0 + 0.04, z_g),
                Vec3::new(0.0, gable_y0 + gable_h * 0.46, z_g),
                0.10,
                0.09,
            ));
        }
    }

    // Overhanging pitched SlateRoof slabs
    let roof_eave_x = 0.52_f32;
    let roof_eave_z = 0.54_f32;
    let roof_thick = 0.22_f32;
    let pitch_rad = gable_h.atan2(hw);
    let pitch_deg = pitch_rad.to_degrees();
    let slope_len = (hw + roof_eave_x) / pitch_rad.cos() + 0.14;
    let roof_d = d + 2.0 * roof_eave_z;
    let run_center = (slope_len * 0.5 - 0.06) * pitch_rad.cos();
    let rise_center = (slope_len * 0.5 - 0.06) * pitch_rad.sin();
    let n_off_x = pitch_rad.sin() * (roof_thick * 0.5);
    let n_off_y = pitch_rad.cos() * (roof_thick * 0.5);

    parts.push(rot_box_part(
        "slate_roof_left",
        "slate_roof",
        [-run_center - n_off_x, ridge_y - rise_center + n_off_y, 0.0],
        [0.0, 0.0, pitch_deg],
        [slope_len, roof_thick, roof_d],
        0.025,
    ));
    parts.push(rot_box_part(
        "slate_roof_right",
        "slate_roof",
        [run_center + n_off_x, ridge_y - rise_center + n_off_y, 0.0],
        [0.0, 0.0, -pitch_deg],
        [slope_len, roof_thick, roof_d],
        0.025,
    ));
    // Heavy timber ridge beam & gable bargeboards
    parts.push(box_part(
        "roof_ridge_beam",
        "dark_timber",
        [0.0, ridge_y + roof_thick * 0.62, 0.0],
        [0.24, 0.24, roof_d + 0.16],
        0.03,
    ));
    for (tag, sz) in [("f", 1.0_f32), ("b", -1.0_f32)] {
        let bz = sz * (hd + roof_eave_z - 0.05);
        parts.push(rot_box_part(
            format!("bargeboard_{tag}_l"),
            "dark_timber",
            [-run_center - n_off_x * 0.5, ridge_y - rise_center + n_off_y * 0.4, bz],
            [0.0, 0.0, pitch_deg],
            [slope_len + 0.06, 0.20, 0.12],
            0.015,
        ));
        parts.push(rot_box_part(
            format!("bargeboard_{tag}_r"),
            "dark_timber",
            [run_center + n_off_x * 0.5, ridge_y - rise_center + n_off_y * 0.4, bz],
            [0.0, 0.0, -pitch_deg],
            [slope_len + 0.06, 0.20, 0.12],
            0.015,
        ));
    }

    // Variant 1 accent: decorative timber gable dormer peak on front roof
    if params.gable_accent == TudorGableAccent::FinialDormerWindow {
        let dorm_y = gable_y0 + 0.55;
        parts.push(box_part(
            "gable_finial_post",
            "dark_timber",
            [0.0, ridge_y + 0.42, hd + roof_eave_z - 0.05],
            [0.14, 0.72, 0.14],
            0.02,
        ));
        push_framed_window(
            &mut parts,
            "gable_attic_win",
            [0.0, dorm_y, hd],
            0.72,
            0.84,
            false,
            1.0,
            "window_glow",
            "dark_timber",
        );
    } else {
        push_framed_window(
            &mut parts,
            "gable_attic_win",
            [0.0, gable_y0 + gable_h * 0.30, hd],
            0.66,
            0.74,
            false,
            1.0,
            "window_glow",
            "dark_timber",
        );
    }

    // 5. Recessed Dark Oak Front Doorway & Timber Awning
    let door_h = 1.98;
    let door_w = 1.06;
    let door_y = gf_y0 + door_h * 0.5;
    let z_gf_front = hgd;
    parts.push(box_part(
        "front_door_panel",
        "dark_timber",
        [door_x, door_y, z_gf_front + 0.02],
        [door_w, door_h, 0.09],
        0.01,
    ));
    parts.push(box_part(
        "door_frame_top",
        "dark_timber",
        [door_x, gf_y0 + door_h + 0.07, z_gf_front + 0.06],
        [door_w + 0.32, 0.16, 0.18],
        0.015,
    ));
    for (tag, sx) in [("l", -1.0_f32), ("r", 1.0_f32)] {
        parts.push(box_part(
            format!("door_jamb_{tag}"),
            "dark_timber",
            [door_x + sx * (door_w * 0.5 + 0.08), door_y, z_gf_front + 0.06],
            [0.16, door_h, 0.18],
            0.015,
        ));
    }
    // Iron hinge straps across oak door
    for (k, hy) in [gf_y0 + 0.52, gf_y0 + 1.48].into_iter().enumerate() {
        parts.push(box_part(
            format!("door_hinge_{k}"),
            "wrought_iron",
            [door_x - 0.12, hy, z_gf_front + 0.075],
            [0.68, 0.06, 0.025],
            0.005,
        ));
    }
    // Timber awning hood over front doorway
    let awn_y = gf_y0 + door_h + 0.28;
    parts.push(rot_box_part(
        "door_awning_roof",
        "slate_roof",
        [door_x, awn_y, z_gf_front + 0.44],
        [22.0, 0.0, 0.0],
        [1.64, 0.11, 0.88],
        0.018,
    ));
    for (tag, sx) in [("l", -1.0_f32), ("r", 1.0_f32)] {
        parts.push(beam_between(
            format!("door_awning_brk_{tag}"),
            "dark_timber",
            Vec3::new(door_x + sx * 0.64, gf_y0 + door_h - 0.35, z_gf_front + 0.04),
            Vec3::new(door_x + sx * 0.64, awn_y - 0.12, z_gf_front + 0.72),
            0.10,
            0.10,
        ));
    }

    // 6. Warm Glowing Mullioned Windows on Ground & Upper Floors
    let gf_win_y = gf_y0 + gf_h * 0.56;
    if params.ground_window_layout == TudorGroundWindowLayout::SingleRight {
        push_framed_window(
            &mut parts,
            "gf_win_front_r",
            [1.05, gf_win_y, z_gf_front],
            1.02,
            1.05,
            false,
            1.0,
            "window_glow",
            "dark_timber",
        );
    } else {
        for (tag, wx) in [("l", -hgw * 0.62), ("r", hgw * 0.62)] {
            push_framed_window(
                &mut parts,
                &format!("gf_win_front_{tag}"),
                [wx, gf_win_y, z_gf_front],
                0.92,
                1.02,
                false,
                1.0,
                "window_glow",
                "dark_timber",
            );
        }
    }
    // Upper floor front glowing bay windows
    let uf_win_y = uf_y0 + uf_h * 0.56;
    push_framed_window(
        &mut parts,
        "uf_win_front_c",
        [0.0, uf_win_y, hd],
        1.28,
        1.14,
        false,
        1.0,
        "window_glow",
        "dark_timber",
    );
    // Upper floor rear & side windows for 360-degree village warmth
    push_framed_window(
        &mut parts,
        "uf_win_back_c",
        [0.0, uf_win_y, -hd],
        1.10,
        1.04,
        false,
        -1.0,
        "window_glow",
        "dark_timber",
    );
    let side_win_x = -chim_side * hw;
    push_framed_window(
        &mut parts,
        "uf_win_side",
        [side_win_x, uf_win_y, 0.0],
        1.02,
        1.04,
        true,
        -chim_side,
        "window_glow",
        "dark_timber",
    );
    push_framed_window(
        &mut parts,
        "gf_win_side",
        [-chim_side * hgw, gf_win_y, 0.0],
        0.92,
        0.98,
        true,
        -chim_side,
        "window_glow",
        "dark_timber",
    );

    // 7. Tall Fieldstone Side Chimney Stack + chimney_top socket
    let chim_x = chim_side * (hw - 0.10);
    let chim_z = -0.35_f32;
    let chim_base_h = uf_y0 + 0.25;
    let chim_top_y = ridge_y + 0.92;
    let chim_shaft_h = chim_top_y - chim_base_h - 0.22;
    parts.push(box_part(
        "chimney_hearth_base",
        "fieldstone",
        [chim_x, chim_base_h * 0.5, chim_z],
        [0.98, chim_base_h, 1.24],
        0.04,
    ));
    parts.push(box_part(
        "chimney_shaft",
        "fieldstone",
        [chim_x, chim_base_h + chim_shaft_h * 0.5, chim_z],
        [0.74, chim_shaft_h, 0.88],
        0.035,
    ));
    parts.push(box_part(
        "chimney_cap",
        "fieldstone",
        [chim_x, chim_top_y - 0.11, chim_z],
        [0.92, 0.22, 1.06],
        0.03,
    ));
    parts.push(cyl_part(
        "chimney_flue_pot",
        "fieldstone",
        [chim_x, chim_top_y, chim_z],
        [0.0; 3],
        0.16,
        0.20,
        0.24,
        12,
    ));

    let mut recipe = MeshRecipe {
        name: params.recipe_name.clone(),
        materials,
        parts,
        sockets: vec![SocketSpec {
            name: "chimney_top".into(),
            pos: [chim_x, chim_top_y + 0.26, chim_z],
            rot_deg: [0.0; 3],
        }],
    };
    recenter_and_ground(&mut recipe);
    building_style::apply(&mut recipe, style, BuildingKind::TudorHouse);
    recipe
}

/// Cozy lakeside single-story medieval thatched-roof cottage (`~5.4m x 4.2m x 4.65m`).
///
/// Features a fieldstone plinth, half-timbered cream lime plaster walls, rustic timber porch posts,
/// thick golden-straw overhanging pitched thatch roof with rounded ridge bolster, warm glowing
/// leaded windows, and a rugged stone hearth chimney with a `"chimney_top"` socket.
pub fn preset_thatched_cottage(variant: u8) -> MeshRecipe {
    preset_thatched_cottage_styled(variant, &BuildingStyle::default())
}

/// [`preset_thatched_cottage`] with weathering / irregularity options (`BuildingStyle::default()`
/// is byte-identical to the plain preset).
pub fn preset_thatched_cottage_styled(variant: u8, style: &BuildingStyle) -> MeshRecipe {
    build_thatched_cottage_kernel(&default_thatch_params(variant), style)
}

/// Pure Rust parameterized geometry kernel for lakeside thatched cottages (ARCH-M3B B5).
///
/// Consumes validated [`ThatchParams`] and [`BuildingStyle`]; calling this with
/// [`default_thatch_params`] and [`BuildingStyle::default`] produces byte-identical golden GLBs.
pub fn build_thatched_cottage_kernel(params: &ThatchParams, style: &BuildingStyle) -> MeshRecipe {
    let w = params.width_m;
    let d = params.depth_m;
    let plinth_h = params.plinth_h_m;
    let wall_h = params.wall_h_m;
    let gable_h = params.gable_h_m;
    let chim_side = params.chimney_side.sign();
    let thatch_tint = params.thatch_tint.as_option();
    let seed_base = params.seed_base;
    let mut materials = BTreeMap::new();
    materials.insert(
        "fieldstone".into(),
        mat_pbr(MatPreset::FieldstoneWall, seed_base + 1, 2.0, None, None),
    );
    materials.insert(
        "plaster".into(),
        mat_pbr(MatPreset::TudorPlaster, seed_base + 2, 2.0, None, None),
    );
    materials.insert(
        "dark_timber".into(),
        mat_pbr(MatPreset::DarkTimber, seed_base + 3, 2.0, None, None),
    );
    materials.insert(
        "thatch_roof".into(),
        mat_pbr(MatPreset::ThatchRoof, seed_base + 4, 2.0, thatch_tint, None),
    );
    materials.insert("window_glow".into(), mat_window_glow(seed_base + 5, 1.0, 2.8));

    let mut parts = Vec::new();
    let hw = w * 0.5;
    let hd = d * 0.5;
    let wall_y0 = plinth_h;
    let wall_y1 = wall_y0 + wall_h;
    let ridge_y = wall_y1 + gable_h;

    // 1. Stone foundation plinth & doorstep
    parts.push(box_part(
        "cottage_plinth",
        "fieldstone",
        [0.0, plinth_h * 0.5, 0.0],
        [w + 0.16, plinth_h, d + 0.16],
        0.04,
    ));
    parts.push(box_part(
        "porch_step",
        "fieldstone",
        [0.0, 0.12, hd + 0.52],
        [1.76, 0.24, 0.92],
        0.025,
    ));

    // 2. Lime plaster walls & rustic DarkTimber half-timbering
    parts.push(box_part(
        "cottage_walls",
        "plaster",
        [0.0, wall_y0 + wall_h * 0.5, 0.0],
        [w, wall_h, d],
        0.015,
    ));
    parts.push(box_part(
        "wall_sill_beam",
        "dark_timber",
        [0.0, wall_y0 + 0.06, 0.0],
        [w + 0.08, 0.13, d + 0.08],
        0.014,
    ));
    parts.push(box_part(
        "wall_eave_beam",
        "dark_timber",
        [0.0, wall_y1 - 0.06, 0.0],
        [w + 0.10, 0.15, d + 0.10],
        0.014,
    ));
    // Corner posts + intermediate vertical timber framing
    for (xi, sx) in [-1.0_f32, 1.0].into_iter().enumerate() {
        for (zi, sz) in [-1.0_f32, 1.0].into_iter().enumerate() {
            parts.push(box_part(
                format!("corner_post_{xi}_{zi}"),
                "dark_timber",
                [sx * (hw + 0.01), wall_y0 + wall_h * 0.5, sz * (hd + 0.01)],
                [0.17, wall_h + 0.04, 0.17],
                0.015,
            ));
        }
    }
    for (tag, sz) in [("f", 1.0_f32), ("b", -1.0_f32)] {
        for (k, frac) in [-0.34_f32, 0.34].into_iter().enumerate() {
            parts.push(box_part(
                format!("wall_stud_{tag}_{k}"),
                "dark_timber",
                [frac * w, wall_y0 + wall_h * 0.5, sz * (hd + 0.02)],
                [0.13, wall_h, 0.10],
                0.012,
            ));
        }
        // Rustic diagonal corner braces
        for (st, sx) in [("l", -1.0_f32), ("r", 1.0_f32)] {
            parts.push(beam_between(
                format!("wall_brace_{tag}_{st}"),
                "dark_timber",
                Vec3::new(sx * (hw - 0.04), wall_y0 + 0.10, sz * (hd + 0.025)),
                Vec3::new(sx * (hw * 0.68), wall_y1 - 0.10, sz * (hd + 0.025)),
                0.10,
                0.08,
            ));
        }
    }

    // 3. Cozy wooden doorway & lakeside rustic porch posts with thatch porch hood
    let door_h = 1.72;
    let door_w = 0.94;
    parts.push(box_part(
        "cottage_door",
        "dark_timber",
        [0.0, wall_y0 + door_h * 0.5, hd + 0.02],
        [door_w, door_h, 0.09],
        0.01,
    ));
    parts.push(box_part(
        "cottage_door_header",
        "dark_timber",
        [0.0, wall_y0 + door_h + 0.06, hd + 0.05],
        [door_w + 0.28, 0.14, 0.16],
        0.014,
    ));
    let porch_z = hd + 0.82;
    for (tag, sx) in [("l", -0.74_f32), ("r", 0.74_f32)] {
        parts.push(cyl_part(
            format!("porch_post_{tag}"),
            "dark_timber",
            [sx, 0.20, porch_z],
            [0.0; 3],
            0.075,
            0.09,
            wall_y1 - 0.16,
            8,
        ));
        parts.push(beam_between(
            format!("porch_brace_{tag}"),
            "dark_timber",
            Vec3::new(sx, wall_y1 - 0.58, porch_z),
            Vec3::new(sx * 0.45, wall_y1 - 0.04, porch_z),
            0.08,
            0.08,
        ));
    }
    parts.push(box_part(
        "porch_lintel",
        "dark_timber",
        [0.0, wall_y1 - 0.02, porch_z],
        [1.76, 0.14, 0.14],
        0.015,
    ));
    // Thick slanted golden thatch porch canopy
    parts.push(rot_box_part(
        "porch_thatch_hood",
        "thatch_roof",
        [0.0, wall_y1 + 0.18, hd + 0.52],
        [20.0, 0.0, 0.0],
        [2.05, 0.28, 1.24],
        0.085,
    ));

    // 4. Thick overhanging pitched golden ThatchRoof gable + rounded ridge cap
    parts.push(extrude_part(
        "cottage_gable_plaster",
        "plaster",
        [0.0, wall_y1, 0.0],
        [0.0; 3],
        vec![[-hw, 0.0], [hw, 0.0], [0.0, gable_h]],
        d,
    ));
    for (tag, sz) in [("f", 1.0_f32), ("b", -1.0_f32)] {
        parts.push(box_part(
            format!("gable_king_{tag}"),
            "dark_timber",
            [0.0, wall_y1 + gable_h * 0.5, sz * (hd + 0.025)],
            [0.12, gable_h - 0.08, 0.09],
            0.01,
        ));
    }

    let roof_ov_x = 0.68_f32;
    let roof_ov_z = 0.58_f32;
    let thatch_thick = 0.36_f32;
    let pitch_rad = gable_h.atan2(hw);
    let pitch_deg = pitch_rad.to_degrees();
    let slope_len = (hw + roof_ov_x) / pitch_rad.cos() + 0.18;
    let roof_d = d + 2.0 * roof_ov_z;
    let run_c = (slope_len * 0.5 - 0.08) * pitch_rad.cos();
    let rise_c = (slope_len * 0.5 - 0.08) * pitch_rad.sin();
    let n_x = pitch_rad.sin() * (thatch_thick * 0.5);
    let n_y = pitch_rad.cos() * (thatch_thick * 0.5);

    // Generously beveled thick golden reed slabs so silhouette looks plush and bundled
    parts.push(rot_box_part(
        "thatch_slope_left",
        "thatch_roof",
        [-run_c - n_x, ridge_y - rise_c + n_y, 0.0],
        [0.0, 0.0, pitch_deg],
        [slope_len, thatch_thick, roof_d],
        0.11,
    ));
    parts.push(rot_box_part(
        "thatch_slope_right",
        "thatch_roof",
        [run_c + n_x, ridge_y - rise_c + n_y, 0.0],
        [0.0, 0.0, -pitch_deg],
        [slope_len, thatch_thick, roof_d],
        0.11,
    ));
    // Rounded horizontal thatch ridge bolster running along Z
    parts.push(cyl_part(
        "thatch_ridge_bolster",
        "thatch_roof",
        [0.0, ridge_y + thatch_thick * 0.62, -roof_d * 0.5],
        [90.0, 0.0, 0.0],
        0.27,
        0.27,
        roof_d,
        12,
    ));
    // Eave shadow rolls along left & right roof drips
    let eave_x = hw + roof_ov_x;
    let eave_y = wall_y1 - roof_ov_x * pitch_rad.tan() + 0.06;
    for (tag, sx) in [("l", -1.0_f32), ("r", 1.0_f32)] {
        parts.push(cyl_part(
            format!("thatch_eave_roll_{tag}"),
            "thatch_roof",
            [sx * eave_x, eave_y, -roof_d * 0.5],
            [90.0, 0.0, 0.0],
            0.16,
            0.16,
            roof_d,
            8,
        ));
    }

    // 5. Warm glowing leaded cottage windows
    let win_y = wall_y0 + wall_h * 0.56;
    for (tag, wx) in [("l", -hw * 0.64), ("r", hw * 0.64)] {
        push_framed_window(
            &mut parts,
            &format!("cottage_win_f_{tag}"),
            [wx, win_y, hd],
            0.84,
            0.86,
            false,
            1.0,
            "window_glow",
            "dark_timber",
        );
    }
    push_framed_window(
        &mut parts,
        "cottage_win_back",
        [0.0, win_y, -hd],
        1.04,
        0.86,
        false,
        -1.0,
        "window_glow",
        "dark_timber",
    );
    push_framed_window(
        &mut parts,
        "cottage_win_side",
        [-chim_side * hw, win_y, 0.0],
        0.90,
        0.84,
        true,
        -chim_side,
        "window_glow",
        "dark_timber",
    );
    push_framed_window(
        &mut parts,
        "cottage_loft_win",
        [0.0, wall_y1 + gable_h * 0.34, hd],
        0.58,
        0.62,
        false,
        1.0,
        "window_glow",
        "dark_timber",
    );

    // 6. Rugged stone hearth chimney + chimney_top socket
    let chim_x = chim_side * (hw - 0.14);
    let chim_z = -0.32_f32;
    let hearth_h = wall_y1 + 0.20;
    let chim_top_y = ridge_y + 0.78;
    let shaft_h = chim_top_y - hearth_h - 0.18;
    parts.push(box_part(
        "cottage_hearth_base",
        "fieldstone",
        [chim_x, hearth_h * 0.5, chim_z],
        [0.98, hearth_h, 1.18],
        0.045,
    ));
    parts.push(box_part(
        "cottage_chimney_shaft",
        "fieldstone",
        [chim_x, hearth_h + shaft_h * 0.5, chim_z],
        [0.72, shaft_h, 0.84],
        0.035,
    ));
    parts.push(box_part(
        "cottage_chimney_cap",
        "fieldstone",
        [chim_x, chim_top_y - 0.09, chim_z],
        [0.88, 0.18, 1.00],
        0.025,
    ));

    let mut recipe = MeshRecipe {
        name: params.recipe_name.clone(),
        materials,
        parts,
        sockets: vec![SocketSpec {
            name: "chimney_top".into(),
            pos: [chim_x, chim_top_y + 0.05, chim_z],
            rot_deg: [0.0; 3],
        }],
    };
    recenter_and_ground(&mut recipe);
    building_style::apply(&mut recipe, style, BuildingKind::ThatchedCottage);
    recipe
}

/// Dramatic cliffside medieval stone castle keep (`~13.0m x 11.0m x 13.5m`).
///
/// Includes a heavy fieldstone bastion terrace, crenellated curtain walls with repeated battlement
/// merlons, a towering central square keep with parapet and stair turret, two cylindrical flanking
/// corner watchtowers with conical slate spires, an arched dark-oak portcullis gateway, tall
/// crimson war-banners draped down the keep & curtain walls, and a `"banner_peak"` socket.
pub fn preset_castle_keep() -> MeshRecipe {
    let mut materials = BTreeMap::new();
    materials.insert(
        "fieldstone".into(),
        mat_pbr(MatPreset::FieldstoneWall, 2101, 3.0, None, None),
    );
    materials.insert(
        "dark_stone".into(),
        mat_pbr(
            MatPreset::FieldstoneWall,
            2102,
            2.0,
            Some([0.78, 0.78, 0.80]),
            None,
        ),
    );
    materials.insert(
        "slate_roof".into(),
        mat_pbr(MatPreset::SlateRoof, 2103, 2.0, None, None),
    );
    materials.insert(
        "dark_timber".into(),
        mat_pbr(MatPreset::DarkTimber, 2104, 2.0, None, None),
    );
    materials.insert("window_glow".into(), mat_window_glow(2105, 1.0, 2.8));
    materials.insert(
        "crimson_banner".into(),
        mat_solid([0.65, 0.08, 0.08, 1.0], 0.0, 0.88, [0.0; 3]),
    );
    materials.insert(
        "gilded_bronze".into(),
        mat_solid([0.78, 0.58, 0.22, 1.0], 0.88, 0.34, [0.0; 3]),
    );
    materials.insert(
        "wrought_iron".into(),
        mat_solid([0.15, 0.15, 0.17, 1.0], 0.90, 0.44, [0.0; 3]),
    );

    let mut parts = Vec::new();
    let base_w = 12.6_f32;
    let base_d = 10.6_f32;
    let base_h = 2.0_f32;
    let cw_w = 11.4_f32;
    let cw_d = 9.4_f32;
    let cw_h = 4.2_f32; // y = 2.0..6.2
    let cw_y0 = base_h;
    let cw_y1 = cw_y0 + cw_h;
    let cw_thick = 0.92_f32;

    // 1. Heavy fieldstone fortress bastion foundation grounded at y = 0.0
    parts.push(box_part(
        "bastion_base",
        "dark_stone",
        [0.0, base_h * 0.5, 0.0],
        [base_w, base_h, base_d],
        0.10,
    ));
    // Courtyard inner stone deck
    parts.push(box_part(
        "courtyard_floor",
        "dark_stone",
        [0.0, base_h + 0.08, 0.0],
        [cw_w - 0.6, 0.18, cw_d - 0.6],
        0.02,
    ));

    // 2. Perimeter curtain walls + projecting parapet cornice + repeated battlement merlons
    let hcw = cw_w * 0.5;
    let hcd = cw_d * 0.5;
    // Left & right curtain walls
    for (tag, sx) in [("l", -1.0_f32), ("r", 1.0_f32)] {
        parts.push(box_part(
            format!("curtain_wall_{tag}"),
            "fieldstone",
            [sx * (hcw - cw_thick * 0.5), cw_y0 + cw_h * 0.5, 0.0],
            [cw_thick, cw_h, cw_d - 1.2],
            0.04,
        ));
        parts.push(box_part(
            format!("curtain_cornice_{tag}"),
            "dark_stone",
            [sx * (hcw - cw_thick * 0.5), cw_y1 + 0.10, 0.0],
            [cw_thick + 0.24, 0.20, cw_d - 1.0],
            0.03,
        ));
        parts.push(MeshPart {
            id: format!("curtain_merlons_{tag}"),
            material: "fieldstone".into(),
            pos: [sx * (hcw - 0.22), cw_y1 + 0.56, -3.15],
            rot_deg: [0.0; 3],
            scale: [1.0; 3],
            repeat: Some(RepeatSpec {
                count: 6,
                step_pos: [0.0, 0.0, 1.26],
                step_rot_deg: [0.0; 3],
                step_scale: [1.0; 3],
            }),
            shape: ShapeOp::Box {
                size: [0.46, 0.72, 0.70],
                bevel: 0.0,
            },
        });
    }
    // Rear curtain wall (-Z)
    parts.push(box_part(
        "curtain_wall_back",
        "fieldstone",
        [0.0, cw_y0 + cw_h * 0.5, -(hcd - cw_thick * 0.5)],
        [cw_w - 1.2, cw_h, cw_thick],
        0.04,
    ));
    parts.push(box_part(
        "curtain_cornice_back",
        "dark_stone",
        [0.0, cw_y1 + 0.10, -(hcd - cw_thick * 0.5)],
        [cw_w - 1.0, 0.20, cw_thick + 0.24],
        0.03,
    ));
    parts.push(MeshPart {
        id: "curtain_merlons_back".into(),
        material: "fieldstone".into(),
        pos: [-3.90, cw_y1 + 0.56, -(hcd - 0.22)],
        rot_deg: [0.0; 3],
        scale: [1.0; 3],
        repeat: Some(RepeatSpec {
            count: 7,
            step_pos: [1.30, 0.0, 0.0],
            step_rot_deg: [0.0; 3],
            step_scale: [1.0; 3],
        }),
        shape: ShapeOp::Box {
            size: [0.72, 0.72, 0.46],
            bevel: 0.0,
        },
    });
    // Front curtain wall flanking the arched portcullis gatehouse (+Z)
    let front_z = hcd - cw_thick * 0.5;
    for (tag, sx) in [("l", -1.0_f32), ("r", 1.0_f32)] {
        parts.push(box_part(
            format!("curtain_wall_front_{tag}"),
            "fieldstone",
            [sx * 3.35, cw_y0 + cw_h * 0.5, front_z],
            [3.20, cw_h, cw_thick],
            0.04,
        ));
        parts.push(box_part(
            format!("curtain_cornice_front_{tag}"),
            "dark_stone",
            [sx * 3.35, cw_y1 + 0.10, front_z],
            [3.40, 0.20, cw_thick + 0.24],
            0.03,
        ));
    }
    // Front curtain wall merlons via RepeatSpec
    parts.push(MeshPart {
        id: "curtain_merlons_front".into(),
        material: "fieldstone".into(),
        pos: [-3.90, cw_y1 + 0.56, hcd - 0.22],
        rot_deg: [0.0; 3],
        scale: [1.0; 3],
        repeat: Some(RepeatSpec {
            count: 7,
            step_pos: [1.30, 0.0, 0.0],
            step_rot_deg: [0.0; 3],
            step_scale: [1.0; 3],
        }),
        shape: ShapeOp::Box {
            size: [0.72, 0.72, 0.46],
            bevel: 0.0,
        },
    });

    // 3. Arched Dark Oak Portcullis Gateway on +Z front wall
    let gate_hw = 1.12_f32;
    let spring_y = 2.05_f32;
    let arch_r = gate_hw;
    let arch_top_y = cw_h + 0.72;
    let pier_w = 0.78_f32;
    let mut arch_poly = vec![
        [gate_hw, 0.0],
        [gate_hw + pier_w, 0.0],
        [gate_hw + pier_w, arch_top_y],
        [-(gate_hw + pier_w), arch_top_y],
        [-(gate_hw + pier_w), 0.0],
        [-gate_hw, 0.0],
        [-gate_hw, spring_y],
    ];
    let arch_segs = 8u32;
    for i in 1..=arch_segs {
        let theta = std::f32::consts::PI * (1.0 - i as f32 / arch_segs as f32);
        arch_poly.push([arch_r * theta.cos(), spring_y + arch_r * theta.sin()]);
    }
    parts.push(extrude_part(
        "gatehouse_arch",
        "fieldstone",
        [0.0, cw_y0, front_z + 0.22],
        [0.0; 3],
        arch_poly,
        1.25,
    ));
    // Stone entry ramp leading up to gatehouse threshold
    parts.push(box_part(
        "gate_bridge_ramp",
        "dark_stone",
        [0.0, base_h * 0.5, front_z + 0.92],
        [2.70, base_h, 0.88],
        0.05,
    ));
    // Recessed dark oak gate doors
    parts.push(box_part(
        "portcullis_oak_door",
        "dark_timber",
        [0.0, cw_y0 + 1.60, front_z - 0.14],
        [gate_hw * 2.04, 3.20, 0.16],
        0.015,
    ));
    // Wrought-iron portcullis vertical & horizontal grate bars
    parts.push(MeshPart {
        id: "portcullis_vbars".into(),
        material: "wrought_iron".into(),
        pos: [-0.84, cw_y0 + 1.65, front_z + 0.18],
        rot_deg: [0.0; 3],
        scale: [1.0; 3],
        repeat: Some(RepeatSpec {
            count: 5,
            step_pos: [0.42, 0.0, 0.0],
            step_rot_deg: [0.0; 3],
            step_scale: [1.0; 3],
        }),
        shape: ShapeOp::Box {
            size: [0.07, 2.90, 0.07],
            bevel: 0.0,
        },
    });
    parts.push(MeshPart {
        id: "portcullis_hbars".into(),
        material: "wrought_iron".into(),
        pos: [0.0, cw_y0 + 0.65, front_z + 0.18],
        rot_deg: [0.0; 3],
        scale: [1.0; 3],
        repeat: Some(RepeatSpec {
            count: 5,
            step_pos: [0.0, 0.52, 0.0],
            step_rot_deg: [0.0; 3],
            step_scale: [1.0; 3],
        }),
        shape: ShapeOp::Box {
            size: [gate_hw * 1.92, 0.07, 0.07],
            bevel: 0.0,
        },
    });

    // 4. Two Cylindrical Flanking Corner Watchtowers with Conical Slate Spires (+2 rear bastions)
    let tower_r = 1.48_f32;
    let tower_h = 8.40_f32;
    let tower_top = tower_h;
    let spire_h = 3.25_f32;
    for (tag, sx) in [("fl", -1.0_f32), ("fr", 1.0_f32)] {
        let tx = sx * (hcw - 0.10);
        let tz = hcd - 0.10;
        parts.push(cyl_part(
            format!("watchtower_drum_{tag}"),
            "fieldstone",
            [tx, 0.0, tz],
            [0.0; 3],
            tower_r * 0.94,
            tower_r * 1.08,
            tower_h,
            16,
        ));
        // Flared corbelled stone machicolation parapet collar
        parts.push(lathe_part(
            format!("watchtower_corbel_{tag}"),
            "dark_stone",
            [tx, tower_top - 0.45, tz],
            [0.0; 3],
            vec![
                [tower_r * 0.93, 0.0],
                [tower_r * 1.12, 0.35],
                [tower_r * 1.12, 0.82],
                [tower_r * 0.88, 0.82],
            ],
            16,
            true,
        ));
        // Conical SlateRoof turret spire
        parts.push(lathe_part(
            format!("watchtower_spire_{tag}"),
            "slate_roof",
            [tx, tower_top + 0.34, tz],
            [0.0; 3],
            vec![
                [tower_r * 1.24, 0.0],
                [tower_r * 0.94, spire_h * 0.32],
                [tower_r * 0.48, spire_h * 0.68],
                [0.0, spire_h],
            ],
            16,
            true,
        ));
        // Gilded iron spire finial
        parts.push(cyl_part(
            format!("watchtower_finial_{tag}"),
            "gilded_bronze",
            [tx, tower_top + 0.34 + spire_h - 0.08, tz],
            [0.0; 3],
            0.02,
            0.07,
            0.55,
            8,
        ));
        // Glowing narrow watchtower arrow-slit window
        push_framed_window(
            &mut parts,
            &format!("tower_slit_{tag}"),
            [tx, 6.2, tz + tower_r * 0.96],
            0.34,
            0.96,
            false,
            1.0,
            "window_glow",
            "dark_stone",
        );
    }

    // Rear corner square-turret bastions for commanding 360-degree castle silhouette
    let rear_t_h = 7.4_f32;
    for (tag, sx) in [("bl", -1.0_f32), ("br", 1.0_f32)] {
        let tx = sx * (hcw - 0.15);
        let tz = -(hcd - 0.15);
        parts.push(box_part(
            format!("rear_bastion_{tag}"),
            "fieldstone",
            [tx, rear_t_h * 0.5, tz],
            [2.45, rear_t_h, 2.45],
            0.08,
        ));
        parts.push(box_part(
            format!("rear_bastion_cap_{tag}"),
            "dark_stone",
            [tx, rear_t_h + 0.14, tz],
            [2.72, 0.28, 2.72],
            0.04,
        ));
        parts.push(lathe_part(
            format!("rear_bastion_roof_{tag}"),
            "slate_roof",
            [tx, rear_t_h + 0.28, tz],
            [0.0, 45.0, 0.0],
            vec![[1.96, 0.0], [1.22, 1.05], [0.0, 2.35]],
            4,
            true,
        ));
    }

    // 5. Towering Central Square Keep (`y = 2.0..11.8`, crowned with battlements & roof turret to 13.5m)
    let keep_w = 5.4_f32;
    let keep_d = 4.9_f32;
    let keep_z = -0.55_f32;
    let keep_y0 = base_h;
    let keep_h = 9.5_f32;
    let keep_y1 = keep_y0 + keep_h; // 11.5m
    parts.push(box_part(
        "central_keep_body",
        "fieldstone",
        [0.0, keep_y0 + keep_h * 0.5, keep_z],
        [keep_w, keep_h, keep_d],
        0.08,
    ));
    // Heavy stone corner buttress pilasters up the keep
    for (xi, sx) in [-1.0_f32, 1.0].into_iter().enumerate() {
        for (zi, sz) in [-1.0_f32, 1.0].into_iter().enumerate() {
            parts.push(box_part(
                format!("keep_buttress_{xi}_{zi}"),
                "dark_stone",
                [
                    sx * (keep_w * 0.5 + 0.08),
                    keep_y0 + keep_h * 0.48,
                    keep_z + sz * (keep_d * 0.5 + 0.08),
                ],
                [0.64, keep_h * 0.96, 0.64],
                0.05,
            ));
        }
    }
    // Corbelled parapet ledge around keep crown
    parts.push(box_part(
        "keep_parapet_ledge",
        "dark_stone",
        [0.0, keep_y1 + 0.18, keep_z],
        [keep_w + 0.56, 0.36, keep_d + 0.56],
        0.04,
    ));
    // Keep battlement merlons via RepeatSpec on all 4 sides
    for (tag, sz) in [("f", 1.0_f32), ("b", -1.0_f32)] {
        parts.push(MeshPart {
            id: format!("keep_merlons_{tag}"),
            material: "fieldstone".into(),
            pos: [-2.30, keep_y1 + 0.72, keep_z + sz * (keep_d * 0.5 + 0.06)],
            rot_deg: [0.0; 3],
            scale: [1.0; 3],
            repeat: Some(RepeatSpec {
                count: 5,
                step_pos: [1.15, 0.0, 0.0],
                step_rot_deg: [0.0; 3],
                step_scale: [1.0; 3],
            }),
            shape: ShapeOp::Box {
                size: [0.68, 0.78, 0.44],
                bevel: 0.0,
            },
        });
    }
    for (tag, sx) in [("l", -1.0_f32), ("r", 1.0_f32)] {
        parts.push(MeshPart {
            id: format!("keep_merlons_{tag}"),
            material: "fieldstone".into(),
            pos: [sx * (keep_w * 0.5 + 0.06), keep_y1 + 0.72, keep_z - 1.65],
            rot_deg: [0.0; 3],
            scale: [1.0; 3],
            repeat: Some(RepeatSpec {
                count: 4,
                step_pos: [0.0, 0.0, 1.10],
                step_rot_deg: [0.0; 3],
                step_scale: [1.0; 3],
            }),
            shape: ShapeOp::Box {
                size: [0.44, 0.78, 0.66],
                bevel: 0.0,
            },
        });
    }
    // Keep upper pitched slate roof & spire turret crowning 13.5m
    let turret_base_y = keep_y1 + 0.34;
    parts.push(lathe_part(
        "keep_slate_hip_roof",
        "slate_roof",
        [0.0, turret_base_y, keep_z],
        [0.0, 45.0, 0.0],
        vec![[3.15, 0.0], [1.90, 0.85], [0.0, 1.68]],
        4,
        true,
    ));
    let banner_peak_y = turret_base_y + 1.68 + 0.65;
    parts.push(cyl_part(
        "keep_crown_flagpole",
        "gilded_bronze",
        [0.0, turret_base_y + 1.55, keep_z],
        [0.0; 3],
        0.03,
        0.06,
        0.78,
        8,
    ));

    // Narrow glowing lancet windows on keep front & flanks
    for (k, wx) in [-1.35_f32, 1.35].into_iter().enumerate() {
        push_framed_window(
            &mut parts,
            &format!("keep_lancet_f_{k}"),
            [wx, 9.55, keep_z + keep_d * 0.5],
            0.46,
            1.32,
            false,
            1.0,
            "window_glow",
            "dark_stone",
        );
    }
    for (tag, sx) in [("l", -1.0_f32), ("r", 1.0_f32)] {
        push_framed_window(
            &mut parts,
            &format!("keep_lancet_{tag}"),
            [sx * keep_w * 0.5, 9.55, keep_z],
            0.46,
            1.28,
            true,
            sx,
            "window_glow",
            "dark_stone",
        );
    }

    // 6. Tall Hanging Crimson War-Banners (draped down central keep & curtain wall!)
    let banner_poly = |hw_b: f32, h_b: f32| -> Vec<[f32; 2]> {
        vec![
            [-hw_b, 0.0],
            [0.0, h_b * 0.16],
            [hw_b, 0.0],
            [hw_b, h_b],
            [-hw_b, h_b],
        ]
    };
    // Hero royal crimson banner on keep front
    let kb_z = keep_z + keep_d * 0.5 + 0.08;
    parts.push(extrude_part(
        "keep_hero_banner",
        "crimson_banner",
        [0.0, 6.95, kb_z],
        [0.0; 3],
        banner_poly(0.62, 3.65),
        0.05,
    ));
    parts.push(box_part(
        "keep_banner_rod",
        "gilded_bronze",
        [0.0, 10.62, kb_z + 0.02],
        [1.56, 0.09, 0.10],
        0.015,
    ));
    // Twin flanking crimson war-banners on front curtain wall beside the gatehouse
    for (tag, sx) in [("l", -1.0_f32), ("r", 1.0_f32)] {
        let bx = sx * 3.10;
        let bz = hcd + 0.08;
        parts.push(extrude_part(
            format!("curtain_banner_{tag}"),
            "crimson_banner",
            [bx, 2.75, bz],
            [0.0; 3],
            banner_poly(0.46, 2.85),
            0.05,
        ));
        parts.push(box_part(
            format!("curtain_banner_rod_{tag}"),
            "gilded_bronze",
            [bx, 5.62, bz + 0.02],
            [1.18, 0.08, 0.09],
            0.012,
        ));
    }

    let mut recipe = MeshRecipe {
        name: "castle_keep".into(),
        materials,
        parts,
        sockets: vec![SocketSpec {
            name: "banner_peak".into(),
            pos: [0.0, banner_peak_y, keep_z],
            rot_deg: [0.0; 3],
        }],
    };
    recenter_and_ground(&mut recipe);
    recipe
}

/// Medieval hillside windmill tower with tapered octagonal fieldstone base, timber-framed upper
/// smock body, curved wooden cap dome, doorway & warm glowing windows, and an exact `"sail_hub"`
/// socket at `[0.0, 7.2, 1.35]` ready to mount [`preset_windmill_sails`].
pub fn preset_windmill_tower() -> MeshRecipe {
    let mut materials = BTreeMap::new();
    materials.insert(
        "fieldstone".into(),
        mat_pbr(MatPreset::FieldstoneWall, 3101, 2.0, None, None),
    );
    materials.insert(
        "plaster".into(),
        mat_pbr(MatPreset::TudorPlaster, 3102, 2.0, None, None),
    );
    materials.insert(
        "dark_timber".into(),
        mat_pbr(MatPreset::DarkTimber, 3103, 2.0, None, None),
    );
    materials.insert(
        "slate_roof".into(),
        mat_pbr(MatPreset::SlateRoof, 3104, 2.0, None, None),
    );
    materials.insert("window_glow".into(), mat_window_glow(3105, 1.0, 2.7));
    materials.insert(
        "wrought_iron".into(),
        mat_solid([0.15, 0.15, 0.17, 1.0], 0.90, 0.45, [0.0; 3]),
    );

    let mut parts = vec![
        // 1. Symmetric grounded circular stone foundation plinth (radius 2.25 -> defines XZ bounds [-2.25, +2.25])
        cyl_part(
            "mill_stone_plinth",
            "fieldstone",
            [0.0, 0.0, 0.0],
            [0.0; 3],
            2.18,
            2.25,
            0.42,
            16,
        ),
        // 2. Tapered octagonal fieldstone lower base (y = 0.40..3.65)
        cyl_part(
            "mill_stone_base",
            "fieldstone",
            [0.0, 0.40, 0.0],
            [0.0, 22.5, 0.0],
            1.64,
            2.06,
            3.25,
            8,
        ),
        // 3. Timber gallery waist collar ring & bracket trim (y = 3.55..3.92)
        lathe_part(
            "mill_waist_collar",
            "dark_timber",
            [0.0, 3.55, 0.0],
            [0.0; 3],
            vec![
                [1.60, 0.0],
                [1.88, 0.14],
                [1.92, 0.30],
                [1.62, 0.36],
            ],
            16,
            true,
        ),
        // 4. Tapered octagonal lime-plaster upper smock body (y = 3.85..6.88)
        cyl_part(
            "mill_upper_smock",
            "plaster",
            [0.0, 3.85, 0.0],
            [0.0, 22.5, 0.0],
            1.22,
            1.60,
            3.03,
            8,
        ),
        // Timber belt rings hugging the upper smock body
        lathe_part(
            "mill_mid_belt",
            "dark_timber",
            [0.0, 5.25, 0.0],
            [0.0; 3],
            vec![[1.40, 0.0], [1.48, 0.04], [1.48, 0.18], [1.38, 0.22]],
            16,
            true,
        ),
        lathe_part(
            "mill_cap_curb_ring",
            "dark_timber",
            [0.0, 6.72, 0.0],
            [0.0; 3],
            vec![[1.20, 0.0], [1.36, 0.10], [1.36, 0.24], [1.18, 0.28]],
            16,
            true,
        ),
    ];
    for k in 0..8 {
        let ang = (k as f32 * 45.0 + 22.5).to_radians();
        let p0 = Vec3::new(1.58 * ang.cos(), 3.88, -1.58 * ang.sin());
        let p1 = Vec3::new(1.22 * ang.cos(), 6.82, -1.22 * ang.sin());
        parts.push(beam_between(
            format!("smock_corner_rib_{k}"),
            "dark_timber",
            p0,
            p1,
            0.11,
            0.11,
        ));
    }

    // 5. Curved wooden/slate cap dome (y = 6.92..8.65)
    parts.push(lathe_part(
        "mill_cap_dome",
        "slate_roof",
        [0.0, 6.90, 0.0],
        [0.0; 3],
        vec![
            [1.42, 0.0],
            [1.44, 0.24],
            [1.30, 0.62],
            [0.98, 1.06],
            [0.52, 1.44],
            [0.14, 1.66],
            [0.0, 1.76],
        ],
        16,
        true,
    ));
    // Cap finial spire
    parts.push(cyl_part(
        "mill_cap_finial",
        "dark_timber",
        [0.0, 8.58, 0.0],
        [0.0; 3],
        0.03,
        0.09,
        0.52,
        8,
    ));

    // Front wooden windshaft hub housing protruding cleanly along +Z to exact z = 1.35 at y = 7.20!
    parts.push(box_part(
        "windshaft_dormer_hood",
        "dark_timber",
        [0.0, 7.28, 0.88],
        [0.64, 0.66, 0.82],
        0.04,
    ));
    parts.push(cyl_part(
        "windshaft_axle",
        "dark_timber",
        [0.0, 7.20, 0.72],
        [90.0, 0.0, 0.0],
        0.16,
        0.19,
        0.65,
        12,
    ));
    parts.push(cyl_part(
        "windshaft_iron_collar",
        "wrought_iron",
        [0.0, 7.20, 1.24],
        [90.0, 0.0, 0.0],
        0.18,
        0.18,
        0.11,
        12,
    ));

    // Rear angled wooden tail-pole brace (kept strictly inside z >= -2.18 so XZ center remains exact (0,0))
    parts.push(beam_between(
        "mill_tail_pole",
        "dark_timber",
        Vec3::new(0.0, 7.12, -1.05),
        Vec3::new(0.0, 4.10, -2.12),
        0.11,
        0.11,
    ));

    // 6. Small rustic oak doorway (+Z, tucked within z <= 2.12) & warm glowing windows
    parts.push(box_part(
        "mill_door_panel",
        "dark_timber",
        [0.0, 1.28, 1.94],
        [0.92, 1.72, 0.14],
        0.015,
    ));
    parts.push(box_part(
        "mill_door_lintel",
        "dark_timber",
        [0.0, 2.20, 1.97],
        [1.20, 0.15, 0.22],
        0.018,
    ));
    for (tag, sx) in [("l", -0.52_f32), ("r", 0.52_f32)] {
        parts.push(box_part(
            format!("mill_door_jamb_{tag}"),
            "dark_timber",
            [sx, 1.28, 1.96],
            [0.14, 1.72, 0.20],
            0.015,
        ));
    }
    push_framed_window(
        &mut parts,
        "mill_win_mid_front",
        [0.0, 4.72, 1.44],
        0.64,
        0.74,
        false,
        1.0,
        "window_glow",
        "dark_timber",
    );
    push_framed_window(
        &mut parts,
        "mill_win_upper_side",
        [1.36, 5.75, 0.0],
        0.58,
        0.68,
        true,
        1.0,
        "window_glow",
        "dark_timber",
    );
    push_framed_window(
        &mut parts,
        "mill_win_lower_side",
        [-1.78, 2.25, 0.0],
        0.62,
        0.72,
        true,
        -1.0,
        "window_glow",
        "dark_timber",
    );

    let mut recipe = MeshRecipe {
        name: "windmill_tower".into(),
        materials,
        parts,
        sockets: vec![SocketSpec {
            name: "sail_hub".into(),
            pos: [0.0, 7.2, 1.35],
            rot_deg: [0.0; 3],
        }],
    };
    recenter_and_ground(&mut recipe);
    recipe
}

/// Symmetrical 4-arm medieval windmill sails rotor (`radius = 3.4m`) designed to spin live around Z!
///
/// Grounded cleanly at `y = 0.0` with its axle hub centered at `(0.0, 3.4, 0.0)` and emitted as a
/// `"hub_center"` glTF socket so the engine translates `-hub_center` before applying Z rotation.
pub fn preset_windmill_sails() -> MeshRecipe {
    let mut materials = BTreeMap::new();
    materials.insert(
        "dark_timber".into(),
        mat_pbr(MatPreset::DarkTimber, 3201, 2.0, None, None),
    );
    materials.insert(
        "sail_canvas".into(),
        mat_solid([0.86, 0.82, 0.72, 1.0], 0.0, 0.88, [0.0; 3]),
    );
    materials.insert(
        "wrought_iron".into(),
        mat_solid([0.16, 0.16, 0.18, 1.0], 0.90, 0.45, [0.0; 3]),
    );

    let mut parts = Vec::new();
    let r = 3.40_f32;
    let hub_y = r;

    // Central wooden hub & iron axle bands centered at (0.0, hub_y, 0.0) symmetric along Z in [-0.36, +0.36]
    parts.push(cyl_part(
        "rotor_hub_drum",
        "dark_timber",
        [0.0, hub_y, -0.36],
        [90.0, 0.0, 0.0],
        0.28,
        0.28,
        0.72,
        12,
    ));
    parts.push(cyl_part(
        "rotor_hub_band_f",
        "wrought_iron",
        [0.0, hub_y, 0.18],
        [90.0, 0.0, 0.0],
        0.30,
        0.30,
        0.10,
        12,
    ));
    parts.push(cyl_part(
        "rotor_hub_band_b",
        "wrought_iron",
        [0.0, hub_y, -0.28],
        [90.0, 0.0, 0.0],
        0.30,
        0.30,
        0.10,
        12,
    ));

    // 4 symmetrical windmill sail arms rotated 0, 90, 180, 270 deg around Z centered at (0, hub_y, 0)
    let sail_pitch = Quat::from_rotation_y(13.0_f32.to_radians());
    for arm in 0..4u32 {
        let arm_rad = (arm as f32 * 90.0).to_radians();
        let arm_q = Quat::from_rotation_z(arm_rad);
        let sail_q = arm_q * sail_pitch;
        let to_world = |local: Vec3| -> [f32; 3] {
            let p = arm_q * local + Vec3::new(0.0, hub_y, 0.0);
            p.to_array()
        };

        // Main heavy oak stock spar from hub to exact radius r
        parts.push(rot_box_part(
            format!("arm_{arm}_spar"),
            "dark_timber",
            to_world(Vec3::new(0.0, r * 0.5, 0.0)),
            quat_to_yxz_deg(arm_q),
            [0.14, r, 0.14],
            0.018,
        ));

        // Outer longitudinal sail rail offset along +X in arm frame
        let sail_start = 0.72_f32;
        let sail_end = r - 0.12;
        let sail_len = sail_end - sail_start;
        let sail_mid_y = (sail_start + sail_end) * 0.5;
        let sail_w = 0.84_f32;

        // Angled cream weathered canvas sail cloth panel
        let canvas_local = sail_pitch * Vec3::new(sail_w * 0.52, sail_mid_y, 0.0);
        parts.push(rot_box_part(
            format!("arm_{arm}_canvas"),
            "sail_canvas",
            to_world(canvas_local),
            quat_to_yxz_deg(sail_q),
            [sail_w, sail_len - 0.10, 0.035],
            0.008,
        ));

        // Outer wooden lattice border bar parallel to main spar
        let rail_local = sail_pitch * Vec3::new(sail_w + 0.04, sail_mid_y, 0.03);
        parts.push(rot_box_part(
            format!("arm_{arm}_rail"),
            "dark_timber",
            to_world(rail_local),
            quat_to_yxz_deg(sail_q),
            [0.065, sail_len, 0.065],
            0.008,
        ));

        // 5 transverse lattice cross-bars bracing the canvas panel
        for b in 0..5u32 {
            let t = b as f32 / 4.0;
            let bar_y = sail_start + t * sail_len;
            let bar_local = sail_pitch * Vec3::new(sail_w * 0.52, bar_y, 0.035);
            parts.push(rot_box_part(
                format!("arm_{arm}_bar_{b}"),
                "dark_timber",
                to_world(bar_local),
                quat_to_yxz_deg(sail_q),
                [sail_w + 0.10, 0.06, 0.06],
                0.008,
            ));
        }
    }

    let mut recipe = MeshRecipe {
        name: "windmill_sails".into(),
        materials,
        parts,
        sockets: vec![SocketSpec {
            name: "hub_center".into(),
            pos: [0.0, hub_y, 0.0],
            rot_deg: [0.0; 3],
        }],
    };
    recenter_and_ground(&mut recipe);
    recipe
}

/// Weathered lakeside wooden pier (`~2.4m wide x 7.5m long`) with repeated deck planks, longitudinal
/// stringers, deep vertical timber pilings (`y = 0..1.74` deck height), mooring bollards with rope
/// collars, and a hanging brass/iron pier lantern post with a `"lantern"` socket.
pub fn preset_wooden_pier() -> MeshRecipe {
    let mut materials = BTreeMap::new();
    materials.insert(
        "dark_timber".into(),
        mat_pbr(MatPreset::DarkTimber, 4101, 2.0, None, None),
    );
    materials.insert(
        "weathered_deck".into(),
        mat_pbr(
            MatPreset::DarkTimber,
            4102,
            2.0,
            Some([1.28, 1.24, 1.18]),
            Some(1.06),
        ),
    );
    materials.insert(
        "hemp_rope".into(),
        mat_pbr(MatPreset::ThatchRoof, 4103, 2.0, Some([0.92, 0.88, 0.78]), None),
    );
    materials.insert(
        "wrought_iron".into(),
        mat_solid([0.16, 0.15, 0.16, 1.0], 0.90, 0.44, [0.0; 3]),
    );
    materials.insert(
        "brass_lantern".into(),
        mat_solid([0.74, 0.54, 0.22, 1.0], 0.86, 0.36, [0.0; 3]),
    );
    materials.insert(
        "lantern_glass".into(),
        mat_solid([1.0, 0.78, 0.36, 1.0], 0.0, 0.18, [5.5, 3.6, 1.3]),
    );

    let mut parts = Vec::new();
    let pier_w = 2.40_f32;
    let pier_len = 7.50_f32;
    let deck_y = 1.66_f32;
    let plank_thick = 0.08_f32;

    // 1. Repeated individual weathered timber deck planks across 7.5m length
    let plank_count = 26u32;
    let plank_step = pier_len / plank_count as f32;
    let plank_z0 = -pier_len * 0.5 + plank_step * 0.5;
    parts.push(MeshPart {
        id: "pier_deck_planks".into(),
        material: "weathered_deck".into(),
        pos: [0.0, deck_y + plank_thick * 0.5, plank_z0],
        rot_deg: [0.0; 3],
        scale: [1.0; 3],
        repeat: Some(RepeatSpec {
            count: plank_count,
            step_pos: [0.0, 0.0, plank_step],
            step_rot_deg: [0.0; 3],
            step_scale: [1.0; 3],
        }),
        shape: ShapeOp::Box {
            size: [pier_w, plank_thick, plank_step * 0.86],
            bevel: 0.012,
        },
    });

    // 2. Longitudinal heavy timber stringers & edge curb rails
    for (tag, sx) in [("l", -0.96_f32), ("c", 0.0_f32), ("r", 0.96_f32)] {
        parts.push(box_part(
            format!("pier_stringer_{tag}"),
            "dark_timber",
            [sx, deck_y - 0.11, 0.0],
            [0.16, 0.22, pier_len - 0.16],
            0.018,
        ));
    }
    for (tag, sx) in [("l", -(pier_w * 0.5 - 0.06)), ("r", pier_w * 0.5 - 0.06)] {
        parts.push(box_part(
            format!("pier_curb_{tag}"),
            "dark_timber",
            [sx, deck_y + plank_thick + 0.045, 0.0],
            [0.11, 0.09, pier_len - 0.06],
            0.014,
        ));
    }

    // 3. Deep vertical timber pilings (y = 0.0 up through deck) + transverse cross-beams & braces
    let piling_zs = [-3.35_f32, -1.68, 0.0, 1.68, 3.35];
    let piling_x = 1.06_f32;
    for (i, &pz) in piling_zs.iter().enumerate() {
        // Transverse cross-beam tying each pair of pilings
        parts.push(box_part(
            format!("pier_crossbeam_{i}"),
            "dark_timber",
            [0.0, deck_y - 0.28, pz],
            [pier_w + 0.18, 0.18, 0.18],
            0.016,
        ));
        // Diagonal underwater/waterline sway brace
        if i == 0 || i == 2 || i == 4 {
            parts.push(beam_between(
                format!("pier_brace_{i}"),
                "dark_timber",
                Vec3::new(-piling_x, 0.55, pz),
                Vec3::new(piling_x, deck_y - 0.30, pz),
                0.10,
                0.10,
            ));
        }

        for (tag, sx) in [("l", -piling_x), ("r", piling_x)] {
            let is_lantern_post = i == 4 && tag == "r";
            let is_bollard = i == 0 || i == 2 || i == 4;
            let h = if is_lantern_post {
                3.65
            } else if is_bollard {
                2.28
            } else {
                deck_y
            };
            parts.push(cyl_part(
                format!("pier_piling_{i}_{tag}"),
                "dark_timber",
                [sx, 0.0, pz],
                [0.0; 3],
                0.125,
                0.145,
                h,
                10,
            ));

            // Coiled hemp mooring rope around front/end bollards
            if is_bollard && !is_lantern_post {
                parts.push(lathe_part(
                    format!("mooring_rope_{i}_{tag}"),
                    "hemp_rope",
                    [sx, 1.94, pz],
                    [0.0; 3],
                    vec![
                        [0.125, 0.0],
                        [0.175, 0.04],
                        [0.180, 0.12],
                        [0.175, 0.19],
                        [0.125, 0.23],
                    ],
                    12,
                    true,
                ));
            }
        }
    }

    // 4. Hanging Brass & Iron Pier Lantern on front-right corner post (`+X, +Z`)
    let post_x = piling_x;
    let post_z = piling_zs[4];
    let arm_y = 3.50_f32;
    let lantern_x = post_x - 0.42;
    let lantern_y = arm_y - 0.32;
    let lantern_z = post_z;
    // Horizontal gallows arm pointing inward over the pier deck (stays strictly inside pier X bounds!)
    parts.push(box_part(
        "lantern_arm",
        "dark_timber",
        [post_x - 0.24, arm_y, post_z],
        [0.64, 0.10, 0.10],
        0.012,
    ));
    parts.push(beam_between(
        "lantern_arm_brace",
        "dark_timber",
        Vec3::new(post_x - 0.04, arm_y - 0.42, post_z),
        Vec3::new(post_x - 0.42, arm_y - 0.02, post_z),
        0.075,
        0.075,
    ));
    parts.push(cyl_part(
        "lantern_chain",
        "wrought_iron",
        [lantern_x, lantern_y + 0.16, lantern_z],
        [0.0; 3],
        0.02,
        0.02,
        0.16,
        8,
    ));
    parts.push(lathe_part(
        "lantern_cap",
        "brass_lantern",
        [lantern_x, lantern_y + 0.09, lantern_z],
        [0.0; 3],
        vec![[0.17, 0.0], [0.12, 0.07], [0.03, 0.13], [0.0, 0.16]],
        8,
        true,
    ));
    parts.push(cyl_part(
        "lantern_glow_core",
        "lantern_glass",
        [lantern_x, lantern_y - 0.13, lantern_z],
        [0.0; 3],
        0.11,
        0.095,
        0.23,
        8,
    ));
    parts.push(cyl_part(
        "lantern_base",
        "brass_lantern",
        [lantern_x, lantern_y - 0.19, lantern_z],
        [0.0; 3],
        0.12,
        0.09,
        0.06,
        8,
    ));

    let mut recipe = MeshRecipe {
        name: "wooden_pier".into(),
        materials,
        parts,
        sockets: vec![SocketSpec {
            name: "lantern".into(),
            pos: [lantern_x, lantern_y, lantern_z],
            rot_deg: [0.0; 3],
        }],
    };
    recenter_and_ground(&mut recipe);
    recipe
}

/// Gracefully tapered medieval wooden rowboat (`~3.05m long x 1.24m beam`) with planked hull,
/// flared curved strakes, gunwales, pointed bow stem, 2 wooden bench thwarts, and a pair of
/// resting wooden oars.
pub fn preset_rowboat() -> MeshRecipe {
    let mut materials = BTreeMap::new();
    materials.insert(
        "hull_wood".into(),
        mat_pbr(MatPreset::DarkTimber, 4201, 2.0, Some([1.18, 1.08, 0.96]), None),
    );
    materials.insert(
        "trim_wood".into(),
        mat_pbr(MatPreset::DarkTimber, 4202, 2.0, Some([0.86, 0.80, 0.72]), None),
    );
    materials.insert(
        "oar_wood".into(),
        mat_pbr(MatPreset::DarkTimber, 4203, 2.0, Some([1.55, 1.42, 1.22]), None),
    );

    let mut parts = Vec::new();

    // 1. External keel beam grounded cleanly on y = 0.0
    parts.push(box_part(
        "boat_keel",
        "trim_wood",
        [0.0, 0.045, 0.02],
        [0.10, 0.09, 2.55],
        0.015,
    ));

    // 2. Tapered wooden hull bottom floor (2D boat outline in XY extruded along Z, rotated -90° around X -> XZ)
    let floor_outline = vec![
        [0.0, 1.32],
        [-0.25, 0.90],
        [-0.42, 0.34],
        [-0.44, -0.26],
        [-0.36, -0.88],
        [-0.22, -1.28],
        [0.22, -1.28],
        [0.36, -0.88],
        [0.44, -0.26],
        [0.42, 0.34],
        [0.25, 0.90],
    ];
    parts.push(extrude_part(
        "boat_floor_hull",
        "hull_wood",
        [0.0, 0.12, 0.0],
        [-90.0, 0.0, 0.0],
        floor_outline,
        0.09,
    ));

    // 3. Flared left & right hull strakes curving from narrow floor up to wide gunwale rim (genuine hollow interior!)
    // Station waypoints (x_half_bottom, x_half_top, z, y_top) from stern to bow
    let stations: [(f32, f32, f32, f32); 6] = [
        (0.22, 0.34, -1.28, 0.54),
        (0.36, 0.50, -0.88, 0.49),
        (0.44, 0.59, -0.26, 0.46),
        (0.42, 0.57, 0.34, 0.48),
        (0.25, 0.38, 0.90, 0.54),
        (0.02, 0.03, 1.48, 0.64),
    ];

    for seg in 0..(stations.len() - 1) {
        let (xb0, xt0, z0, yt0) = stations[seg];
        let (xb1, xt1, z1, yt1) = stations[seg + 1];
        for (side_tag, sx) in [("port", -1.0_f32), ("stbd", 1.0_f32)] {
            // Lower chine strake & upper sheer strake
            for tier in 0..2 {
                let f_lo = if tier == 0 { 0.0_f32 } else { 0.48_f32 };
                let f_hi = if tier == 0 { 0.52_f32 } else { 1.0_f32 };
                let y_lo0 = 0.10 + (yt0 - 0.10) * f_lo;
                let y_hi0 = 0.10 + (yt0 - 0.10) * f_hi;
                let y_lo1 = 0.10 + (yt1 - 0.10) * f_lo;
                let y_hi1 = 0.10 + (yt1 - 0.10) * f_hi;

                let x_lo0 = sx * (xb0 + (xt0 - xb0) * f_lo);
                let x_hi0 = sx * (xb0 + (xt0 - xb0) * f_hi);
                let x_lo1 = sx * (xb1 + (xt1 - xb1) * f_lo);
                let x_hi1 = sx * (xb1 + (xt1 - xb1) * f_hi);

                let mid_lo = Vec3::new((x_lo0 + x_lo1) * 0.5, (y_lo0 + y_lo1) * 0.5, (z0 + z1) * 0.5);
                let mid_hi = Vec3::new((x_hi0 + x_hi1) * 0.5, (y_hi0 + y_hi1) * 0.5, (z0 + z1) * 0.5);
                let center = (mid_lo + mid_hi) * 0.5;

                let along_z = Vec3::new((x_lo1 + x_hi1 - x_lo0 - x_hi0) * 0.5, (y_lo1 + y_hi1 - y_lo0 - y_hi0) * 0.5, z1 - z0);
                let len_z = along_z.length() + 0.06;
                let up_vec = mid_hi - mid_lo;
                let strake_h = up_vec.length() + 0.03;

                let z_dir = along_z.normalize();
                let x_approx = Vec3::new(sx, 0.0, 0.0);
                let y_dir = (up_vec - z_dir * up_vec.dot(z_dir)).normalize();
                let mut x_dir = y_dir.cross(z_dir).normalize();
                if x_dir.dot(x_approx) < 0.0 {
                    x_dir = -x_dir;
                }
                let rot_mat = glam::Mat3::from_cols(x_dir, y_dir, z_dir);
                let q = Quat::from_mat3(&rot_mat);

                parts.push(rot_box_part(
                    format!("hull_{side_tag}_s{seg}_t{tier}"),
                    "hull_wood",
                    center.to_array(),
                    quat_to_yxz_deg(q),
                    [0.055, strake_h, len_z],
                    0.01,
                ));
            }

            // Curved timber gunwale cap rail crowning each segment
            let p0 = Vec3::new(sx * xt0, yt0 + 0.02, z0);
            let p1 = Vec3::new(sx * xt1, yt1 + 0.02, z1);
            parts.push(beam_between(
                format!("gunwale_{side_tag}_{seg}"),
                "trim_wood",
                p0,
                p1,
                0.085,
                0.075,
            ));
        }
    }

    // 4. Pointed curved bow stem post (+Z) & angled stern transom board (-Z)
    parts.push(beam_between(
        "bow_stem_post",
        "trim_wood",
        Vec3::new(0.0, 0.08, 1.24),
        Vec3::new(0.0, 0.70, 1.50),
        0.10,
        0.12,
    ));
    parts.push(rot_box_part(
        "stern_transom",
        "hull_wood",
        [0.0, 0.34, -1.30],
        [-14.0, 0.0, 0.0],
        [0.64, 0.46, 0.07],
        0.015,
    ));

    // 5. Interior floor ribs & two wooden bench thwarts + bow triangular seat
    for (k, rz) in [-0.72_f32, -0.22, 0.28, 0.72].into_iter().enumerate() {
        let rw = if rz.abs() < 0.4 { 0.80 } else { 0.62 };
        parts.push(box_part(
            format!("hull_rib_{k}"),
            "trim_wood",
            [0.0, 0.175, rz],
            [rw, 0.045, 0.055],
            0.008,
        ));
    }
    parts.push(box_part(
        "bench_thwart_aft",
        "trim_wood",
        [0.0, 0.37, -0.52],
        [1.02, 0.05, 0.28],
        0.012,
    ));
    parts.push(box_part(
        "bench_thwart_mid",
        "trim_wood",
        [0.0, 0.37, 0.22],
        [1.04, 0.05, 0.28],
        0.012,
    ));
    parts.push(box_part(
        "bow_seat_deck",
        "trim_wood",
        [0.0, 0.41, 0.94],
        [0.54, 0.05, 0.42],
        0.012,
    ));

    // 6. Pair of resting wooden oars angled neatly inside the rowboat
    for (tag, sx, z_shift) in [("l", -0.22_f32, -0.04_f32), ("r", 0.22_f32, 0.04_f32)] {
        let grip = Vec3::new(sx * 0.72, 0.44, -0.96 + z_shift);
        let tip = Vec3::new(sx * 1.12, 0.45, 0.88 + z_shift);
        let shaft_end = grip.lerp(tip, 0.76);
        parts.push(branch_between(
            format!("oar_shaft_{tag}"),
            "oar_wood",
            grip,
            shaft_end,
            0.022,
            0.026,
            8,
        ));
        let blade_mid = shaft_end.lerp(tip, 0.5);
        let blade_dir = (tip - shaft_end).normalize();
        let blade_len = (tip - shaft_end).length() + 0.06;
        parts.push(rot_box_part(
            format!("oar_blade_{tag}"),
            "oar_wood",
            blade_mid.to_array(),
            y_axis_rot_deg(blade_dir),
            [0.125, blade_len, 0.024],
            0.006,
        ));
    }

    let mut recipe = MeshRecipe {
        name: "wooden_rowboat".into(),
        materials,
        parts,
        sockets: Vec::new(),
    };
    recenter_and_ground(&mut recipe);
    recipe
}

/// Gracefully arched medieval fieldstone river bridge (`~10.0m span x 3.2m wide`) with genuine
/// open arched stone span (`Extrude`), cobblestone humped roadway deck, projecting voussoir arch
/// trim, beveled low stone parapets, and corner stone piers.
pub fn preset_stone_bridge() -> MeshRecipe {
    let mut materials = BTreeMap::new();
    materials.insert(
        "fieldstone".into(),
        mat_pbr(MatPreset::FieldstoneWall, 5101, 3.0, None, None),
    );
    materials.insert(
        "cobble_road".into(),
        mat_pbr(
            MatPreset::DungeonFlagstone,
            5102,
            3.0,
            Some([1.15, 1.12, 1.06]),
            None,
        ),
    );
    materials.insert(
        "coping_stone".into(),
        mat_pbr(
            MatPreset::FieldstoneWall,
            5103,
            2.0,
            Some([0.86, 0.84, 0.80]),
            None,
        ),
    );

    let mut parts = Vec::new();
    let half_span = 5.0_f32;
    let bridge_w = 3.20_f32;
    let arch_rx = 3.35_f32;
    let arch_ry = 1.62_f32;
    let deck_y = |x: f32| -> f32 {
        let u = (x / half_span).clamp(-1.0, 1.0);
        1.10 + 0.98 * (u * std::f32::consts::FRAC_PI_2).cos()
    };

    // 1. Main arched stone bridge span polygon in XY extruded along Z (real open arch underneath!)
    let mut span_poly: Vec<[f32; 2]> = Vec::new();
    span_poly.push([-half_span, 0.0]);
    span_poly.push([-arch_rx, 0.0]);
    let arch_steps = 12u32;
    for i in 1..arch_steps {
        let theta = std::f32::consts::PI * (1.0 - i as f32 / arch_steps as f32);
        span_poly.push([arch_rx * theta.cos(), arch_ry * theta.sin()]);
    }
    span_poly.push([arch_rx, 0.0]);
    span_poly.push([half_span, 0.0]);
    let deck_steps = 10u32;
    for i in 0..=deck_steps {
        let x = half_span - (2.0 * half_span) * (i as f32 / deck_steps as f32);
        span_poly.push([x, deck_y(x)]);
    }
    parts.push(extrude_part(
        "bridge_stone_arch_body",
        "fieldstone",
        [0.0, 0.0, 0.0],
        [0.0; 3],
        span_poly,
        bridge_w,
    ));

    // 2. Cobblestone humped roadway slabs & low beveled stone parapets along both sides
    let road_segs = 6u32;
    let seg_dx = (2.0 * half_span) / road_segs as f32;
    let parapet_h = 0.78_f32;
    let parapet_t = 0.34_f32;
    let parapet_z = bridge_w * 0.5 - parapet_t * 0.5;

    for i in 0..road_segs {
        let x0 = -half_span + i as f32 * seg_dx;
        let x1 = x0 + seg_dx;
        let y0 = deck_y(x0);
        let y1 = deck_y(x1);
        let xm = (x0 + x1) * 0.5;
        let ym = (y0 + y1) * 0.5;
        let seg_len = (x1 - x0).hypot(y1 - y0) + 0.08;
        let tilt_deg = (y1 - y0).atan2(x1 - x0).to_degrees();

        parts.push(rot_box_part(
            format!("bridge_cobble_deck_{i}"),
            "cobble_road",
            [xm, ym + 0.02, 0.0],
            [0.0, 0.0, tilt_deg],
            [seg_len, 0.14, bridge_w - parapet_t * 1.8],
            0.02,
        ));

        for (tag, sz) in [("f", 1.0_f32), ("b", -1.0_f32)] {
            parts.push(rot_box_part(
                format!("bridge_parapet_{tag}_{i}"),
                "fieldstone",
                [xm, ym + parapet_h * 0.5, sz * parapet_z],
                [0.0, 0.0, tilt_deg],
                [seg_len, parapet_h, parapet_t],
                0.03,
            ));
            parts.push(rot_box_part(
                format!("bridge_coping_{tag}_{i}"),
                "coping_stone",
                [xm, ym + parapet_h + 0.06, sz * parapet_z],
                [0.0, 0.0, tilt_deg],
                [seg_len + 0.04, 0.13, parapet_t + 0.10],
                0.025,
            ));
        }
    }

    // 3. Projecting stone voussoir ring blocks framing both arch elevations
    let voussoirs = 9u32;
    for i in 0..voussoirs {
        let t = (i as f32 + 0.5) / voussoirs as f32;
        let theta = std::f32::consts::PI * (1.0 - t);
        let vx = (arch_rx + 0.12) * theta.cos();
        let vy = (arch_ry + 0.12) * theta.sin();
        let rot_z = (theta - std::f32::consts::FRAC_PI_2).to_degrees();
        for (tag, sz) in [("f", 1.0_f32), ("b", -1.0_f32)] {
            parts.push(rot_box_part(
                format!("arch_voussoir_{tag}_{i}"),
                "coping_stone",
                [vx, vy, sz * (bridge_w * 0.5 + 0.04)],
                [0.0, 0.0, rot_z],
                [0.44, 0.30, 0.16],
                0.025,
            ));
        }
    }

    // 4. Four corner stone abutment piers & two central crown keystone piers
    for (xi, px) in [-4.72_f32, 0.0, 4.72].into_iter().enumerate() {
        let base_y = deck_y(px);
        let is_end = px.abs() > 1.0;
        let pier_h = if is_end { parapet_h + 0.34 } else { parapet_h + 0.24 };
        let pier_w = if is_end { 0.62 } else { 0.52 };
        for (zi, sz) in [-1.0_f32, 1.0].into_iter().enumerate() {
            parts.push(box_part(
                format!("bridge_pier_{xi}_{zi}"),
                "coping_stone",
                [px, base_y + pier_h * 0.5 - 0.04, sz * (parapet_z + 0.03)],
                [pier_w, pier_h, pier_w],
                0.04,
            ));
            parts.push(box_part(
                format!("bridge_pier_cap_{xi}_{zi}"),
                "coping_stone",
                [px, base_y + pier_h + 0.04, sz * (parapet_z + 0.03)],
                [pier_w + 0.14, 0.14, pier_w + 0.14],
                0.03,
            ));
        }
    }

    let mut recipe = MeshRecipe {
        name: "stone_bridge".into(),
        materials,
        parts,
        sockets: Vec::new(),
    };
    recenter_and_ground(&mut recipe);
    recipe
}

/// Medieval cobblestone & fieldstone village well (`~2.2m wide x 3.15m tall`) with hollow circular
/// stone curb (`Lathe`), recessed dark water surface, twin timber roof posts, wooden windlass
/// roller with iron crank & hanging oak bucket, and a pitched slate-shingle canopy roof.
pub fn preset_village_well() -> MeshRecipe {
    let mut materials = BTreeMap::new();
    materials.insert(
        "fieldstone".into(),
        mat_pbr(MatPreset::FieldstoneWall, 6101, 2.0, None, None),
    );
    materials.insert(
        "dark_timber".into(),
        mat_pbr(MatPreset::DarkTimber, 6102, 2.0, None, None),
    );
    materials.insert(
        "slate_roof".into(),
        mat_pbr(MatPreset::SlateRoof, 6103, 2.0, None, None),
    );
    materials.insert(
        "hemp_rope".into(),
        mat_pbr(MatPreset::ThatchRoof, 6104, 2.0, Some([0.92, 0.88, 0.78]), None),
    );
    materials.insert(
        "wrought_iron".into(),
        mat_solid([0.16, 0.16, 0.18, 1.0], 0.90, 0.42, [0.0; 3]),
    );
    materials.insert(
        "well_water".into(),
        mat_solid([0.05, 0.13, 0.18, 1.0], 0.0, 0.12, [0.0; 3]),
    );

    let mut parts = Vec::new();

    // 1. Stepped circular stone apron base grounded at y = 0.0
    parts.push(cyl_part(
        "well_apron_base",
        "fieldstone",
        [0.0, 0.0, 0.0],
        [0.0; 3],
        1.06,
        1.12,
        0.12,
        16,
    ));

    // 2. Hollow circular stone well curb with molded stone coping rim (Lathe)
    parts.push(lathe_part(
        "well_stone_curb",
        "fieldstone",
        [0.0, 0.10, 0.0],
        [0.0; 3],
        vec![
            [0.84, 0.0],
            [0.82, 0.72],
            [0.92, 0.76],
            [0.92, 0.88],
            [0.56, 0.88],
            [0.56, 0.20],
        ],
        16,
        false,
    ));
    // Dark glistening water disc recessed inside the well shaft
    parts.push(cyl_part(
        "well_water_disc",
        "well_water",
        [0.0, 0.34, 0.0],
        [0.0; 3],
        0.57,
        0.57,
        0.04,
        12,
    ));

    // 3. Twin timber roof support posts with knee braces
    let post_x = 0.74_f32;
    let post_y0 = 0.84_f32;
    let post_top = 2.34_f32;
    let post_h = post_top - post_y0;
    for (tag, sx) in [("l", -1.0_f32), ("r", 1.0_f32)] {
        parts.push(box_part(
            format!("well_post_{tag}"),
            "dark_timber",
            [sx * post_x, post_y0 + post_h * 0.5, 0.0],
            [0.14, post_h, 0.14],
            0.015,
        ));
        parts.push(beam_between(
            format!("well_brace_{tag}"),
            "dark_timber",
            Vec3::new(sx * post_x, post_top - 0.42, 0.0),
            Vec3::new(sx * (post_x - 0.42), post_top - 0.02, 0.0),
            0.09,
            0.09,
        ));
    }
    // Cross tie beam crowning posts
    parts.push(box_part(
        "well_tie_beam",
        "dark_timber",
        [0.0, post_top - 0.04, 0.0],
        [post_x * 2.0 + 0.34, 0.14, 0.16],
        0.015,
    ));

    // 4. Wooden windlass roller, coiled rope, iron crank handle & hanging oak bucket
    let windlass_y = 1.66_f32;
    parts.push(cyl_part(
        "well_windlass_roller",
        "dark_timber",
        [-post_x, windlass_y, 0.0],
        [0.0, 0.0, -90.0],
        0.085,
        0.085,
        post_x * 2.0,
        12,
    ));
    parts.push(cyl_part(
        "well_rope_coil",
        "hemp_rope",
        [-0.24, windlass_y, 0.0],
        [0.0, 0.0, -90.0],
        0.115,
        0.115,
        0.48,
        12,
    ));
    // Hanging rope down to oak bucket
    parts.push(cyl_part(
        "well_hanging_rope",
        "hemp_rope",
        [0.0, 1.18, 0.0],
        [0.0; 3],
        0.018,
        0.018,
        windlass_y - 1.18,
        8,
    ));
    parts.push(lathe_part(
        "well_oak_bucket",
        "dark_timber",
        [0.0, 0.90, 0.0],
        [0.0; 3],
        vec![[0.13, 0.0], [0.17, 0.28], [0.14, 0.28], [0.11, 0.04]],
        12,
        true,
    ));
    // Wrought-iron crank handle on +X post (within canopy footprint)
    parts.push(box_part(
        "crank_axle",
        "wrought_iron",
        [post_x + 0.12, windlass_y, 0.0],
        [0.14, 0.04, 0.04],
        0.005,
    ));
    parts.push(box_part(
        "crank_arm",
        "wrought_iron",
        [post_x + 0.18, windlass_y + 0.11, 0.0],
        [0.04, 0.24, 0.04],
        0.005,
    ));
    parts.push(box_part(
        "crank_grip",
        "dark_timber",
        [post_x + 0.27, windlass_y + 0.21, 0.0],
        [0.18, 0.045, 0.045],
        0.008,
    ));

    // 5. Pitched small SlateRoof shingle canopy
    let canopy_w = 2.16_f32;
    let canopy_d = 1.72_f32;
    let canopy_gable_h = 0.78_f32;
    let ridge_y = post_top + canopy_gable_h;
    let pitch_rad = canopy_gable_h.atan2(canopy_d * 0.5);
    let pitch_deg = pitch_rad.to_degrees();
    let slope_len = (canopy_d * 0.5 + 0.22) / pitch_rad.cos() + 0.08;
    let roof_t = 0.12_f32;
    let run_c = (slope_len * 0.5 - 0.04) * pitch_rad.cos();
    let rise_c = (slope_len * 0.5 - 0.04) * pitch_rad.sin();
    let n_z = pitch_rad.sin() * (roof_t * 0.5);
    let n_y = pitch_rad.cos() * (roof_t * 0.5);

    // Triangular timber gable ends on ±X
    for (tag, sx) in [("l", -1.0_f32), ("r", 1.0_f32)] {
        parts.push(extrude_part(
            format!("well_gable_{tag}"),
            "dark_timber",
            [sx * (post_x + 0.02), post_top, 0.0],
            [0.0, 90.0, 0.0],
            vec![
                [-canopy_d * 0.46, 0.0],
                [canopy_d * 0.46, 0.0],
                [0.0, canopy_gable_h],
            ],
            0.10,
        ));
    }
    // Front (+Z) and back (-Z) pitched SlateRoof slopes
    parts.push(rot_box_part(
        "well_roof_front",
        "slate_roof",
        [0.0, ridge_y - rise_c + n_y, run_c + n_z],
        [pitch_deg, 0.0, 0.0],
        [canopy_w, roof_t, slope_len],
        0.018,
    ));
    parts.push(rot_box_part(
        "well_roof_back",
        "slate_roof",
        [0.0, ridge_y - rise_c + n_y, -(run_c + n_z)],
        [-pitch_deg, 0.0, 0.0],
        [canopy_w, roof_t, slope_len],
        0.018,
    ));
    parts.push(box_part(
        "well_ridge_beam",
        "dark_timber",
        [0.0, ridge_y + 0.08, 0.0],
        [canopy_w + 0.12, 0.14, 0.14],
        0.02,
    ));

    let mut recipe = MeshRecipe {
        name: "village_well".into(),
        materials,
        parts,
        sockets: Vec::new(),
    };
    recenter_and_ground(&mut recipe);
    recipe
}

/// Rustic medieval 2-wheeled wooden handcart (`~1.6m wide x 2.9m long`) loaded with an oak barrel,
/// slatted wooden market crate, and terracotta ceramic jar.
pub fn preset_wooden_cart() -> MeshRecipe {
    let mut materials = BTreeMap::new();
    materials.insert(
        "cart_wood".into(),
        mat_pbr(MatPreset::DarkTimber, 6201, 2.0, Some([1.22, 1.12, 0.98]), None),
    );
    materials.insert(
        "barrel_oak".into(),
        mat_pbr(MatPreset::DarkTimber, 6202, 2.0, Some([0.92, 0.84, 0.72]), None),
    );
    materials.insert(
        "wrought_iron".into(),
        mat_solid([0.16, 0.16, 0.18, 1.0], 0.90, 0.44, [0.0; 3]),
    );
    materials.insert(
        "terracotta".into(),
        mat_solid([0.62, 0.30, 0.16, 1.0], 0.0, 0.78, [0.0; 3]),
    );

    let mut parts = Vec::new();
    let wheel_r = 0.50_f32;
    let wheel_x = 0.76_f32;
    let axle_y = wheel_r;
    let bed_y = axle_y + 0.10;

    // 1. Two spoked iron-rimmed wooden wheels resting cleanly on y = 0.0
    for (tag, sx) in [("l", -1.0_f32), ("r", 1.0_f32)] {
        let wx = sx * wheel_x;
        // Wrought-iron outer tire ring (Lathe rotated 90° around Z so axis is X)
        parts.push(lathe_part(
            format!("wheel_tire_{tag}"),
            "wrought_iron",
            [wx - 0.045, axle_y, 0.0],
            [0.0, 0.0, -90.0],
            vec![
                [wheel_r - 0.025, 0.0],
                [wheel_r, 0.0],
                [wheel_r, 0.09],
                [wheel_r - 0.025, 0.09],
            ],
            16,
            false,
        ));
        // Thick wooden felloe wheel rim
        parts.push(lathe_part(
            format!("wheel_rim_{tag}"),
            "cart_wood",
            [wx - 0.04, axle_y, 0.0],
            [0.0, 0.0, -90.0],
            vec![
                [wheel_r - 0.095, 0.0],
                [wheel_r - 0.02, 0.0],
                [wheel_r - 0.02, 0.08],
                [wheel_r - 0.095, 0.08],
            ],
            16,
            false,
        ));
        // Central wheel hub
        parts.push(cyl_part(
            format!("wheel_hub_{tag}"),
            "cart_wood",
            [wx - 0.09, axle_y, 0.0],
            [0.0, 0.0, -90.0],
            0.10,
            0.10,
            0.18,
            12,
        ));
        // 8 radial wooden spokes inside each wheel
        for s in 0..4u32 {
            let deg = s as f32 * 45.0;
            parts.push(rot_box_part(
                format!("wheel_spoke_{tag}_{s}"),
                "cart_wood",
                [wx, axle_y, 0.0],
                [deg, 0.0, 0.0],
                [0.045, (wheel_r - 0.05) * 2.0, 0.05],
                0.008,
            ));
        }
    }

    // 2. Axle beam, chassis frame rails, repeated deck planks, slatted side rails & front pull shafts
    parts.push(box_part(
        "cart_axle",
        "cart_wood",
        [0.0, axle_y, 0.0],
        [wheel_x * 2.0 + 0.24, 0.11, 0.11],
        0.015,
    ));
    let bed_w = 1.24_f32;
    let bed_len = 1.82_f32;
    let bed_z = -0.10_f32;
    // Longitudinal frame rails extending forward into twin pull shafts
    for (tag, sx) in [("l", -0.50_f32), ("r", 0.50_f32)] {
        parts.push(box_part(
            format!("cart_rail_{tag}"),
            "cart_wood",
            [sx, bed_y - 0.03, 0.42],
            [0.09, 0.09, 2.86],
            0.012,
        ));
        // Front parking rest legs supporting the handcart cleanly on y = 0.0
        parts.push(box_part(
            format!("cart_prop_leg_{tag}"),
            "cart_wood",
            [sx, (bed_y - 0.04) * 0.5, 0.72],
            [0.08, bed_y - 0.04, 0.08],
            0.01,
        ));
    }
    // Repeated transverse flatbed planks
    parts.push(MeshPart {
        id: "cart_bed_planks".into(),
        material: "cart_wood".into(),
        pos: [0.0, bed_y + 0.03, bed_z - bed_len * 0.5 + 0.13],
        rot_deg: [0.0; 3],
        scale: [1.0; 3],
        repeat: Some(RepeatSpec {
            count: 7,
            step_pos: [0.0, 0.0, 0.26],
            step_rot_deg: [0.0; 3],
            step_scale: [1.0; 3],
        }),
        shape: ShapeOp::Box {
            size: [bed_w, 0.055, 0.23],
            bevel: 0.008,
        },
    });

    // Side & rear slatted walls
    let side_h = 0.50_f32;
    for (tag, sx) in [("l", -1.0_f32), ("r", 1.0_f32)] {
        let rx = sx * (bed_w * 0.5 - 0.04);
        for (k, sz) in [-0.88_f32, -0.10, 0.68].into_iter().enumerate() {
            parts.push(box_part(
                format!("cart_stake_{tag}_{k}"),
                "cart_wood",
                [rx, bed_y + side_h * 0.5, sz],
                [0.065, side_h, 0.065],
                0.008,
            ));
        }
        for (tier, dy) in [0.18_f32, 0.40].into_iter().enumerate() {
            parts.push(box_part(
                format!("cart_slat_{tag}_{tier}"),
                "cart_wood",
                [rx, bed_y + dy, bed_z],
                [0.045, 0.13, bed_len],
                0.008,
            ));
        }
    }
    // Rear tailgate slats
    for (tier, dy) in [0.18_f32, 0.40].into_iter().enumerate() {
        parts.push(box_part(
            format!("cart_tailgate_{tier}"),
            "cart_wood",
            [0.0, bed_y + dy, bed_z - bed_len * 0.5 + 0.04],
            [bed_w - 0.06, 0.13, 0.045],
            0.008,
        ));
    }

    // 3. Market Cargo: Coopered Oak Barrel + Wooden Crate + Terracotta Ceramic Jar!
    let cargo_y = bed_y + 0.06;
    // Coopered bulging oak barrel with iron hoops
    let bx = -0.26_f32;
    let bz = -0.34_f32;
    parts.push(lathe_part(
        "cargo_oak_barrel",
        "barrel_oak",
        [bx, cargo_y, bz],
        [0.0; 3],
        vec![
            [0.24, 0.0],
            [0.29, 0.20],
            [0.31, 0.42],
            [0.29, 0.64],
            [0.24, 0.82],
        ],
        16,
        true,
    ));
    for (k, hy) in [0.16_f32, 0.64].into_iter().enumerate() {
        parts.push(cyl_part(
            format!("barrel_hoop_{k}"),
            "wrought_iron",
            [bx, cargo_y + hy, bz],
            [0.0; 3],
            0.30,
            0.30,
            0.045,
            16,
        ));
    }
    // Slatted wooden market crate
    parts.push(rot_box_part(
        "cargo_crate",
        "cart_wood",
        [0.28, cargo_y + 0.26, 0.24],
        [0.0, 12.0, 0.0],
        [0.52, 0.52, 0.56],
        0.02,
    ));
    // Hand-thrown terracotta amphora/ceramic jar
    parts.push(lathe_part(
        "cargo_terracotta_jar",
        "terracotta",
        [0.26, cargo_y, -0.52],
        [0.0; 3],
        vec![
            [0.11, 0.0],
            [0.19, 0.18],
            [0.21, 0.34],
            [0.14, 0.48],
            [0.09, 0.56],
            [0.12, 0.63],
            [0.08, 0.63],
        ],
        12,
        true,
    ));

    let mut recipe = MeshRecipe {
        name: "wooden_cart".into(),
        materials,
        parts,
        sockets: Vec::new(),
    };
    recenter_and_ground(&mut recipe);
    recipe
}

/// Lush broadleaf oak tree (`~6.8..7.8m tall`) with flared gnarled roots, curved segmented
/// `RoughBark` trunk splitting into 4 angled boughs, and 15 asymmetrically layered organic canopy
/// foliage clusters!
///
/// Set `autumn = true` for blazing crimson/burnt-orange/amber-gold river-valley autumn foliage, or
/// `autumn = false` for deep forest emerald & sunlit olive summer foliage.
pub fn preset_oak_tree(autumn: bool, seed: u32) -> MeshRecipe {
    let mut rng = DetRng::new(seed ^ if autumn { 0x55aa_1234 } else { 0x33cc_5678 });

    let mut materials = BTreeMap::new();
    materials.insert(
        "bark".into(),
        mat_pbr(MatPreset::RoughBark, seed.wrapping_add(11), 2.0, None, None),
    );
    if autumn {
        // Subtle per-tree autumn palette lean (crimson-rich, burnt-orange, or radiant amber-gold)
        let lean = rng.f01();
        let main_tint = if lean < 0.33 {
            Some([1.06, 0.86, 0.78]) // deeper crimson-scarlet lean
        } else if lean < 0.66 {
            Some([1.02, 1.00, 0.94]) // classic fiery burnt-orange
        } else {
            Some([1.08, 1.12, 0.86]) // radiant golden-amber lean
        };
        let sun_tint = Some([1.14, 1.08, 0.88]);
        materials.insert(
            "canopy_main".into(),
            mat_pbr(
                MatPreset::LeafCanopyAutumn,
                seed.wrapping_add(23),
                2.0,
                main_tint,
                None,
            ),
        );
        materials.insert(
            "canopy_sun".into(),
            mat_pbr(
                MatPreset::LeafCanopyAutumn,
                seed.wrapping_add(37),
                2.0,
                sun_tint,
                None,
            ),
        );
    } else {
        let shade = rng.range(0.92, 1.06);
        materials.insert(
            "canopy_main".into(),
            mat_pbr(
                MatPreset::LeafCanopyEmerald,
                seed.wrapping_add(23),
                2.0,
                Some([shade * 0.96, shade, shade * 0.96]),
                None,
            ),
        );
        materials.insert(
            "canopy_sun".into(),
            mat_pbr(
                MatPreset::LeafCanopyEmerald,
                seed.wrapping_add(37),
                2.0,
                Some([shade * 1.12, shade * 1.14, shade * 0.92]),
                None,
            ),
        );
    }

    let mut parts = Vec::new();
    let trunk_h = rng.range(3.3, 4.0);
    let r_base = rng.range(0.36, 0.43);

    // 1. Broad flared gnarled root collar & 4 grounded root buttress spurs
    parts.push(lathe_part(
        "oak_root_flare",
        "bark",
        [0.0, 0.0, 0.0],
        [0.0, rng.range(0.0, 45.0), 0.0],
        vec![
            [r_base * 1.75, 0.0],
            [r_base * 1.38, 0.34],
            [r_base * 1.06, 0.82],
            [r_base * 0.96, 1.05],
        ],
        8,
        true,
    ));
    for k in 0..4u32 {
        let ang = (k as f32 * 90.0 + rng.range(-18.0, 18.0)).to_radians();
        let root_reach = r_base * rng.range(2.15, 2.75);
        parts.push(branch_between(
            format!("oak_root_spur_{k}"),
            "bark",
            Vec3::new(ang.cos() * root_reach, 0.02, ang.sin() * root_reach),
            Vec3::new(ang.cos() * r_base * 0.45, rng.range(0.68, 0.92), ang.sin() * r_base * 0.45),
            r_base * 0.36,
            r_base * 0.56,
            6,
        ));
    }

    // 2. Gently curved 3-segment gnarled RoughBark trunk rising to crown fork
    let p0 = Vec3::new(0.0, 0.85, 0.0);
    let p1 = Vec3::new(rng.range(-0.14, 0.14), trunk_h * 0.56, rng.range(-0.14, 0.14));
    let p2 = Vec3::new(
        p1.x + rng.range(-0.16, 0.16),
        trunk_h,
        p1.z + rng.range(-0.16, 0.16),
    );
    parts.push(branch_between(
        "oak_trunk_lower",
        "bark",
        p0,
        p1,
        r_base,
        r_base * 0.82,
        8,
    ));
    parts.push(branch_between(
        "oak_trunk_upper",
        "bark",
        p1 - Vec3::new(0.0, 0.12, 0.0),
        p2,
        r_base * 0.84,
        r_base * 0.64,
        8,
    ));

    // 3. Four sturdy angled oak primary boughs + two secondary upper limbs
    let mut bough_tips = Vec::with_capacity(4);
    let base_az = rng.range(0.0, 360.0);
    for b in 0..4u32 {
        let az = (base_az + b as f32 * 90.0 + rng.range(-18.0, 18.0)).to_radians();
        let spread = rng.range(1.45, 2.05);
        let rise = rng.range(1.15, 1.75);
        let start = p2 - Vec3::new(0.0, rng.range(0.10, 0.42), 0.0);
        let tip = Vec3::new(
            p2.x + az.cos() * spread,
            p2.y + rise,
            p2.z + az.sin() * spread,
        );
        parts.push(branch_between(
            format!("oak_bough_{b}"),
            "bark",
            start,
            tip,
            r_base * 0.46,
            r_base * 0.22,
            6,
        ));
        bough_tips.push((az, tip));
    }
    // Two upper interior scaffold limbs
    for s in 0..2u32 {
        let az = (base_az + 45.0 + s as f32 * 180.0 + rng.range(-25.0, 25.0)).to_radians();
        let tip = Vec3::new(
            p2.x + az.cos() * rng.range(0.65, 1.15),
            p2.y + rng.range(1.85, 2.40),
            p2.z + az.sin() * rng.range(0.65, 1.15),
        );
        parts.push(branch_between(
            format!("oak_upper_limb_{s}"),
            "bark",
            p2 - Vec3::new(0.0, 0.10, 0.0),
            tip,
            r_base * 0.34,
            r_base * 0.16,
            6,
        ));
    }

    // 4. 15 Asymmetrically Layered Organic Foliage Clusters (3 tiers: outer skirt, billowing mid, sunlit crown)
    let push_foliage_lobe = |parts: &mut Vec<MeshPart>,
                             id: String,
                             mat: &str,
                             center: Vec3,
                             rx: f32,
                             ry: f32,
                             rz: f32,
                             rot: [f32; 3]| {
        parts.push(MeshPart {
            id,
            material: mat.into(),
            pos: center.to_array(),
            rot_deg: rot,
            scale: [rx, ry, rz],
            repeat: None,
            shape: ShapeOp::Sphere {
                radius: 1.0,
                rings: 6,
                segments: 10,
            },
        });
    };

    // Tier A: 5 wide oblate outer bough skirt clusters (perched around the 4 main boughs + 1 asymmetric spur)
    for (i, &(az, tip)) in bough_tips.iter().enumerate() {
        let rx = rng.range(1.18, 1.55);
        let ry = rng.range(0.76, 1.02);
        let rz = rng.range(1.12, 1.48);
        let pos = tip + Vec3::new(az.cos() * 0.30, rng.range(0.05, 0.32), az.sin() * 0.30);
        push_foliage_lobe(
            &mut parts,
            format!("oak_skirt_{i}"),
            "canopy_main",
            pos,
            rx,
            ry,
            rz,
            [rng.range(-12.0, 12.0), rng.range(0.0, 360.0), rng.range(-12.0, 12.0)],
        );
    }
    let extra_az = (base_az + 42.0).to_radians();
    push_foliage_lobe(
        &mut parts,
        "oak_skirt_4".into(),
        "canopy_main",
        Vec3::new(
            p2.x + extra_az.cos() * rng.range(1.35, 1.80),
            p2.y + rng.range(0.95, 1.40),
            p2.z + extra_az.sin() * rng.range(1.35, 1.80),
        ),
        rng.range(1.05, 1.38),
        rng.range(0.74, 0.96),
        rng.range(1.02, 1.32),
        [rng.range(-14.0, 14.0), rng.range(0.0, 360.0), rng.range(-14.0, 14.0)],
    );

    // Tier B: 6 billowing mid-crown clusters bridging boughs and filling volume organically
    for i in 0..6u32 {
        let az = (base_az + 24.0 + i as f32 * 60.0 + rng.range(-16.0, 16.0)).to_radians();
        let dist = rng.range(0.72, 1.48);
        let pos = Vec3::new(
            p2.x + az.cos() * dist,
            p2.y + rng.range(1.65, 2.35),
            p2.z + az.sin() * dist,
        );
        let mat = if i % 2 == 0 { "canopy_sun" } else { "canopy_main" };
        push_foliage_lobe(
            &mut parts,
            format!("oak_mid_{i}"),
            mat,
            pos,
            rng.range(1.00, 1.42),
            rng.range(0.82, 1.15),
            rng.range(0.96, 1.38),
            [rng.range(-16.0, 16.0), rng.range(0.0, 360.0), rng.range(-16.0, 16.0)],
        );
    }

    // Tier C: 4 sunlit asymmetric upper crown puffs giving rich painterly silhouette peaks
    for i in 0..4u32 {
        let az = (base_az + i as f32 * 90.0 + rng.range(-25.0, 25.0)).to_radians();
        let dist = if i == 0 { rng.range(0.0, 0.35) } else { rng.range(0.45, 0.95) };
        let y_off = if i == 0 { rng.range(2.65, 3.10) } else { rng.range(2.35, 2.85) };
        let pos = Vec3::new(p2.x + az.cos() * dist, p2.y + y_off, p2.z + az.sin() * dist);
        push_foliage_lobe(
            &mut parts,
            format!("oak_crown_{i}"),
            "canopy_sun",
            pos,
            rng.range(0.82, 1.24),
            rng.range(0.74, 1.05),
            rng.range(0.80, 1.20),
            [rng.range(-18.0, 18.0), rng.range(0.0, 360.0), rng.range(-18.0, 18.0)],
        );
    }

    let mut recipe = MeshRecipe {
        name: if autumn {
            format!("oak_tree_autumn_{seed}")
        } else {
            format!("oak_tree_summer_{seed}")
        },
        materials,
        parts,
        sockets: Vec::new(),
    };
    recenter_and_ground(&mut recipe);
    recipe
}

/// Tall slender pale-barked lakeside birch tree (`~8.0..9.2m tall`) with creamy speckled birch
/// bark, graceful slightly curved trunk, upward-reaching delicate branches, and 14 airy layered
/// emerald-lime crown foliage clusters.
pub fn preset_birch_tree(seed: u32) -> MeshRecipe {
    let mut rng = DetRng::new(seed ^ 0x7799_beef);

    let mut materials = BTreeMap::new();
    // Pale cream-grey speckled silver birch bark derived from RoughBark fissures & plates
    materials.insert(
        "birch_bark".into(),
        mat_pbr(
            MatPreset::RoughBark,
            seed.wrapping_add(51),
            2.0,
            Some([13.5, 19.5, 27.5]),
            Some(0.95),
        ),
    );
    let tone = rng.range(0.94, 1.08);
    materials.insert(
        "birch_leaf_main".into(),
        mat_pbr(
            MatPreset::LeafCanopyEmerald,
            seed.wrapping_add(67),
            2.0,
            Some([tone * 1.08, tone * 1.15, tone * 0.94]),
            None,
        ),
    );
    materials.insert(
        "birch_leaf_sun".into(),
        mat_pbr(
            MatPreset::LeafCanopyEmerald,
            seed.wrapping_add(83),
            2.0,
            Some([tone * 1.24, tone * 1.26, tone * 0.92]),
            None,
        ),
    );

    let mut parts = Vec::new();
    let total_trunk = rng.range(6.4, 7.3);
    let r_base = rng.range(0.18, 0.22);

    // 1. Subtle pale-barked root flare grounded at y = 0.0
    parts.push(lathe_part(
        "birch_root_flare",
        "birch_bark",
        [0.0, 0.0, 0.0],
        [0.0; 3],
        vec![[r_base * 1.65, 0.0], [r_base * 1.18, 0.36], [r_base, 0.78]],
        8,
        true,
    ));

    // 2. Slender gracefully curved 4-segment pale birch trunk
    let sway_x = rng.range(-0.22, 0.22);
    let sway_z = rng.range(-0.22, 0.22);
    let pts = [
        Vec3::new(0.0, 0.70, 0.0),
        Vec3::new(sway_x * 0.45, total_trunk * 0.36, sway_z * 0.45),
        Vec3::new(sway_x * 0.95, total_trunk * 0.68, sway_z * 0.95),
        Vec3::new(
            sway_x * 0.72 + rng.range(-0.12, 0.12),
            total_trunk,
            sway_z * 0.72 + rng.range(-0.12, 0.12),
        ),
    ];
    let radii = [r_base, r_base * 0.78, r_base * 0.56, r_base * 0.32];
    for i in 0..3 {
        parts.push(branch_between(
            format!("birch_trunk_{i}"),
            "birch_bark",
            pts[i] - Vec3::new(0.0, 0.08, 0.0),
            pts[i + 1],
            radii[i],
            radii[i + 1],
            8,
        ));
    }

    // 3. Five delicate upward-reaching birch branches starting along mid-to-upper trunk
    let base_az = rng.range(0.0, 360.0);
    let mut branch_tips = Vec::with_capacity(5);
    for b in 0..5u32 {
        let t = 0.46 + (b as f32 / 4.0) * 0.42;
        let seg_f = t * 3.0;
        let idx = (seg_f.floor() as usize).min(2);
        let local_t = seg_f - idx as f32;
        let origin = pts[idx].lerp(pts[idx + 1], local_t);
        let az = (base_az + b as f32 * 137.5 + rng.range(-15.0, 15.0)).to_radians();
        let spread = rng.range(0.85, 1.45) * (1.15 - t * 0.45);
        let rise = rng.range(0.95, 1.45);
        let tip = Vec3::new(
            origin.x + az.cos() * spread,
            origin.y + rise,
            origin.z + az.sin() * spread,
        );
        let r0 = r_base * (0.42 - t * 0.16);
        parts.push(branch_between(
            format!("birch_branch_{b}"),
            "birch_bark",
            origin,
            tip,
            r0.max(0.045),
            0.028,
            6,
        ));
        branch_tips.push((az, tip));
    }

    // 4. 14 Airy layered emerald-lime foliage clusters in graceful slender lakeside silhouette
    let push_lobe = |parts: &mut Vec<MeshPart>,
                     id: String,
                     mat: &str,
                     center: Vec3,
                     scale: [f32; 3],
                     rot: [f32; 3]| {
        parts.push(MeshPart {
            id,
            material: mat.into(),
            pos: center.to_array(),
            rot_deg: rot,
            scale,
            repeat: None,
            shape: ShapeOp::Sphere {
                radius: 1.0,
                rings: 6,
                segments: 10,
            },
        });
    };

    // 5 clusters perched gracefully near each delicate branch tip
    for (i, &(az, tip)) in branch_tips.iter().enumerate() {
        let pos = tip + Vec3::new(az.cos() * 0.22, rng.range(0.05, 0.28), az.sin() * 0.22);
        let mat = if i >= 2 { "birch_leaf_sun" } else { "birch_leaf_main" };
        push_lobe(
            &mut parts,
            format!("birch_branch_lobe_{i}"),
            mat,
            pos,
            [rng.range(0.78, 1.12), rng.range(0.68, 0.96), rng.range(0.76, 1.08)],
            [rng.range(-15.0, 15.0), rng.range(0.0, 360.0), rng.range(-15.0, 15.0)],
        );
    }

    // 6 airy mid-upper vertical crown clusters weaving around the pale upper trunk
    for i in 0..6u32 {
        let frac = i as f32 / 5.0;
        let az = (base_az + 60.0 + i as f32 * 112.0 + rng.range(-18.0, 18.0)).to_radians();
        let y = total_trunk * (0.56 + frac * 0.44) + rng.range(-0.15, 0.20);
        let dist = rng.range(0.45, 1.05) * (1.0 - frac * 0.35);
        let trunk_ref = pts[2].lerp(pts[3], frac);
        let pos = Vec3::new(trunk_ref.x + az.cos() * dist, y, trunk_ref.z + az.sin() * dist);
        let mat = if i % 2 == 1 { "birch_leaf_sun" } else { "birch_leaf_main" };
        push_lobe(
            &mut parts,
            format!("birch_mid_lobe_{i}"),
            mat,
            pos,
            [rng.range(0.74, 1.08), rng.range(0.72, 1.04), rng.range(0.72, 1.06)],
            [rng.range(-16.0, 16.0), rng.range(0.0, 360.0), rng.range(-16.0, 16.0)],
        );
    }

    // 3 tapered crowning sunlit apex puffs reaching ~8.2..9.2m
    for i in 0..3u32 {
        let az = (base_az + i as f32 * 120.0 + rng.range(-20.0, 20.0)).to_radians();
        let dist = if i == 2 { rng.range(0.0, 0.22) } else { rng.range(0.32, 0.62) };
        let y = total_trunk + if i == 2 { rng.range(1.10, 1.45) } else { rng.range(0.55, 0.92) };
        let pos = Vec3::new(pts[3].x + az.cos() * dist, y, pts[3].z + az.sin() * dist);
        let r = if i == 2 { rng.range(0.62, 0.82) } else { rng.range(0.72, 0.95) };
        push_lobe(
            &mut parts,
            format!("birch_apex_{i}"),
            "birch_leaf_sun",
            pos,
            [r, r * rng.range(1.05, 1.28), r * rng.range(0.90, 1.10)],
            [rng.range(-14.0, 14.0), rng.range(0.0, 360.0), rng.range(-14.0, 14.0)],
        );
    }

    let mut recipe = MeshRecipe {
        name: format!("birch_tree_{seed}"),
        materials,
        parts,
        sockets: Vec::new(),
    };
    recenter_and_ground(&mut recipe);
    recipe
}

/// Craggy, faceted, asymmetric river/shore mossy granite boulder (`~1.7..2.4m wide x 1.0..1.4m tall`)
/// composed of 4 overlapping angular sculpted stone lobes.
pub fn preset_boulder(seed: u32) -> MeshRecipe {
    let mut rng = DetRng::new(seed ^ 0x4b01_d37a);

    let mut materials = BTreeMap::new();
    // Cool mossy river granite tint (~[0.46, 0.47, 0.44] sRGB)
    let shade = rng.range(0.90, 1.08);
    materials.insert(
        "river_granite".into(),
        mat_pbr(
            MatPreset::FieldstoneWall,
            seed.wrapping_add(91),
            0.5,
            Some([shade * 0.88, shade * 0.97, shade * 1.04]),
            Some(0.96),
        ),
    );
    materials.insert(
        "mossy_granite".into(),
        mat_pbr(
            MatPreset::FieldstoneWall,
            seed.wrapping_add(107),
            0.5,
            Some([shade * 0.78, shade * 0.96, shade * 0.82]),
            Some(1.02),
        ),
    );

    let mut parts = Vec::new();
    let main_r = rng.range(0.78, 1.02);
    let main_h = rng.range(0.98, 1.32);

    // 1. Primary craggy faceted core rock (7-sided irregular Lathe with broad grounded base)
    parts.push(MeshPart {
        id: "boulder_core".into(),
        material: "river_granite".into(),
        pos: [0.0, 0.0, 0.0],
        rot_deg: [rng.range(-5.0, 5.0), rng.range(0.0, 360.0), rng.range(-5.0, 5.0)],
        scale: [rng.range(0.92, 1.18), 1.0, rng.range(0.84, 1.12)],
        repeat: None,
        shape: ShapeOp::Lathe {
            profile: vec![
                [main_r * 0.92, 0.0],
                [main_r * 1.08, main_h * 0.24],
                [main_r * 0.96, main_h * 0.56],
                [main_r * 0.68, main_h * 0.84],
                [main_r * 0.30, main_h * 0.98],
                [0.0, main_h],
            ],
            segments: 8,
            close_caps: true,
        },
    });

    // 2. Four overlapping angular beveled rock shoulders / waterline outcrops
    let base_az = rng.range(0.0, 360.0);
    for k in 0..4u32 {
        let az = (base_az + k as f32 * 90.0 + rng.range(-20.0, 20.0)).to_radians();
        let dist = main_r * rng.range(0.42, 0.78);
        let sx = rng.range(0.68, 1.16);
        let sy = rng.range(0.48, 0.92);
        let sz = rng.range(0.64, 1.08);
        let mat = if k % 2 == 0 {
            "mossy_granite"
        } else {
            "river_granite"
        };

        if k == 2 {
            // Faceted hexagonal flanking outcrop
            parts.push(MeshPart {
                id: format!("boulder_lobe_{k}"),
                material: mat.into(),
                pos: [az.cos() * dist, 0.0, az.sin() * dist],
                rot_deg: [rng.range(-8.0, 8.0), rng.range(0.0, 360.0), rng.range(-8.0, 8.0)],
                scale: [rng.range(0.85, 1.15), 1.0, rng.range(0.80, 1.12)],
                repeat: None,
                shape: ShapeOp::Lathe {
                    profile: vec![
                        [sx * 0.52, 0.0],
                        [sx * 0.64, sy * 0.36],
                        [sx * 0.46, sy * 0.78],
                        [0.0, sy],
                    ],
                    segments: 7,
                    close_caps: true,
                },
            });
        } else {
            // Generously chamfered angular granite shoulder block
            let size = [sx, sy, sz];
            parts.push(rot_box_part(
                format!("boulder_lobe_{k}"),
                mat,
                [az.cos() * dist, sy * 0.46, az.sin() * dist],
                [rng.range(-14.0, 14.0), rng.range(0.0, 360.0), rng.range(-14.0, 14.0)],
                size,
                sx.min(sy).min(sz) * 0.28,
            ));
        }
    }

    let mut recipe = MeshRecipe {
        name: format!("shore_boulder_{seed}"),
        materials,
        parts,
        sockets: Vec::new(),
    };
    recenter_and_ground(&mut recipe);
    recipe
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh_gen::{audit_glb, build_glb};
    use anyhow::bail;
    use serde_json::json;

    fn verify_preset(label: &str, recipe: MeshRecipe, required_sockets: &[&str]) -> usize {
        // Verify JSON IR round-trip fidelity
        let json_str = serde_json::to_string(&recipe).unwrap();
        let reparsed: MeshRecipe = serde_json::from_str(&json_str).unwrap();
        assert_eq!(recipe, reparsed, "{label} JSON IR round-trip mismatch");

        let built1 = build_glb(&recipe)
            .unwrap_or_else(|e| panic!("{label} build_glb failed: {e}"));
        let built2 = build_glb(&reparsed)
            .unwrap_or_else(|e| panic!("{label} second build_glb failed: {e}"));
        assert_eq!(
            built1.sha256, built2.sha256,
            "{label} SHA-256 must be deterministic"
        );
        assert_eq!(built1.glb_bytes, built2.glb_bytes);
        assert!(
            built1.diagnostics.is_empty(),
            "{label} build diagnostics must be empty, got: {:?}",
            built1.diagnostics
        );
        assert!(
            built1.triangles >= 250 && built1.triangles <= 3_500,
            "{label} triangle count {} outside crisp budget (250..=3500)",
            built1.triangles
        );

        let audit = audit_glb(&built1.glb_bytes)
            .unwrap_or_else(|e| panic!("{label} audit_glb failed: {e}"));
        assert_eq!(audit["valid"], json!(true), "{label} audit valid");
        assert_eq!(audit["grounded"], json!(true), "{label} must be grounded at y=0, audit={audit}");
        assert_eq!(audit["centered_xz"], json!(true), "{label} must be centered XZ, audit={audit}");
        assert_eq!(audit["has_normals"], json!(true), "{label} has_normals");
        assert_eq!(audit["has_uvs"], json!(true), "{label} has_uvs");
        assert_eq!(audit["has_tangents"], json!(true), "{label} has_tangents");
        let diags = audit["diagnostics"].as_array().unwrap();
        assert!(
            diags.is_empty(),
            "{label} audit diagnostics must be empty, got: {diags:?}"
        );

        // Decode cleanly with crate::model::load
        let decoded = crate::model::load(&built1.glb_bytes, Some(0), |uri| {
            bail!("unexpected external URI `{uri}` in standalone GLB")
        })
        .unwrap_or_else(|e| panic!("{label} model::load failed: {e}"));
        assert!(!decoded.parts.is_empty(), "{label} decoded mesh must have parts");
        assert!(
            decoded.bounds[0][1].abs() <= 0.002,
            "{label} decoded min_y={} not grounded",
            decoded.bounds[0][1]
        );

        // Verify required sockets exist with valid finite coordinates
        let sock_list = audit["sockets"].as_array().unwrap();
        for &req in required_sockets {
            let sock = sock_list
                .iter()
                .find(|s| s["name"] == req)
                .unwrap_or_else(|| {
                    panic!("{label} missing required socket `{req}`, found: {sock_list:?}")
                });
            let pos = sock["pos"].as_array().unwrap();
            assert_eq!(pos.len(), 3);
            for c in pos {
                assert!(c.as_f64().unwrap().is_finite(), "{label} socket `{req}` non-finite pos");
            }
        }

        built1.triangles
    }

    #[test]
    fn all_medieval_village_presets_build_audit_decode_and_repeat_deterministically() {
        let cases: Vec<(&str, MeshRecipe, Vec<&str>)> = vec![
            ("tudor_house_v0", preset_tudor_house(0), vec!["chimney_top"]),
            ("tudor_house_v1", preset_tudor_house(1), vec!["chimney_top"]),
            ("tudor_house_v2", preset_tudor_house(2), vec!["chimney_top"]),
            ("thatched_cottage_v0", preset_thatched_cottage(0), vec!["chimney_top"]),
            ("thatched_cottage_v1", preset_thatched_cottage(1), vec!["chimney_top"]),
            ("castle_keep", preset_castle_keep(), vec!["banner_peak"]),
            ("windmill_tower", preset_windmill_tower(), vec!["sail_hub"]),
            ("windmill_sails", preset_windmill_sails(), vec!["hub_center"]),
            ("wooden_pier", preset_wooden_pier(), vec!["lantern"]),
            ("rowboat", preset_rowboat(), vec![]),
            ("stone_bridge", preset_stone_bridge(), vec![]),
            ("village_well", preset_village_well(), vec![]),
            ("wooden_cart", preset_wooden_cart(), vec![]),
            ("oak_tree_summer", preset_oak_tree(false, 101), vec![]),
            ("oak_tree_autumn", preset_oak_tree(true, 202), vec![]),
            ("birch_tree", preset_birch_tree(303), vec![]),
            ("boulder", preset_boulder(404), vec![]),
        ];

        for (label, recipe, sockets) in cases {
            let tris = verify_preset(label, recipe, &sockets);
            eprintln!("[village_gen] {label:<22} -> {tris} tris (PASS)");
        }
    }

    #[test]
    fn windmill_tower_and_sails_sockets_align_for_live_z_rotation() {
        let tower = build_glb(&preset_windmill_tower()).unwrap();
        let tower_audit = audit_glb(&tower.glb_bytes).unwrap();
        let sail_hub = tower_audit["sockets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["name"] == "sail_hub")
            .expect("windmill_tower must expose sail_hub socket");
        let hub_pos = sail_hub["pos"].as_array().unwrap();
        assert!((hub_pos[0].as_f64().unwrap() - 0.0).abs() < 1e-3);
        assert!((hub_pos[1].as_f64().unwrap() - 7.2).abs() < 1e-3);
        assert!((hub_pos[2].as_f64().unwrap() - 1.35).abs() < 1e-3);

        let sails = build_glb(&preset_windmill_sails()).unwrap();
        let sails_audit = audit_glb(&sails.glb_bytes).unwrap();
        let hub_center = sails_audit["sockets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["name"] == "hub_center")
            .expect("windmill_sails must expose hub_center socket");
        let c_pos = hub_center["pos"].as_array().unwrap();
        let mid_y = ((sails.bounds_min[1] + sails.bounds_max[1]) * 0.5) as f64;
        assert!(c_pos[0].as_f64().unwrap().abs() < 1e-3);
        assert!(
            (c_pos[1].as_f64().unwrap() - mid_y).abs() < 1e-3,
            "hub_center y={} must match vertical midpoint {}",
            c_pos[1],
            mid_y
        );
        assert!(c_pos[2].as_f64().unwrap().abs() < 1e-3);
    }

    #[test]
    fn tree_and_boulder_seeds_produce_distinct_grounded_variations() {
        let oak_a = build_glb(&preset_oak_tree(false, 1)).unwrap();
        let oak_b = build_glb(&preset_oak_tree(false, 2)).unwrap();
        let oak_aut = build_glb(&preset_oak_tree(true, 1)).unwrap();
        assert_ne!(oak_a.sha256, oak_b.sha256);
        assert_ne!(oak_a.sha256, oak_aut.sha256);

        let birch_a = build_glb(&preset_birch_tree(10)).unwrap();
        let birch_b = build_glb(&preset_birch_tree(20)).unwrap();
        assert_ne!(birch_a.sha256, birch_b.sha256);
        assert!(
            birch_a.bounds_max[1] > 7.4,
            "birch tree should be tall and slender, got height={}",
            birch_a.bounds_max[1]
        );

        let rock_a = build_glb(&preset_boulder(7)).unwrap();
        let rock_b = build_glb(&preset_boulder(8)).unwrap();
        assert_ne!(rock_a.sha256, rock_b.sha256);
    }

    #[test]
    fn foliage_and_bark_materials_match_summer_autumn_and_birch_palettes() {
        let avg_rgb = |preset_recipe: &MeshRecipe, mat_key: &str| -> [f32; 3] {
            let mr = preset_recipe.materials[mat_key]
                .mat_recipe
                .as_ref()
                .expect("expected procedural MatRecipe");
            let baked = crate::mat_gen::bake_material(mr).unwrap();
            let img = crate::model::image(&baked.albedo_png).unwrap();
            let n = (img.width * img.height) as f32;
            let mut sum = [0.0_f32; 3];
            for px in img.rgba.as_chunks::<4>().0 {
                sum[0] += px[0] as f32;
                sum[1] += px[1] as f32;
                sum[2] += px[2] as f32;
            }
            [sum[0] / n, sum[1] / n, sum[2] / n]
        };

        let summer_oak = preset_oak_tree(false, 11);
        let autumn_oak = preset_oak_tree(true, 11);
        let birch = preset_birch_tree(11);

        let summer_leaf = avg_rgb(&summer_oak, "canopy_main");
        assert!(
            summer_leaf[1] > summer_leaf[0] + 25.0 && summer_leaf[1] > summer_leaf[2] + 25.0,
            "summer oak canopy must be lush emerald green, got avg sRGB {summer_leaf:?}"
        );

        let autumn_leaf = avg_rgb(&autumn_oak, "canopy_main");
        assert!(
            autumn_leaf[0] > autumn_leaf[1] + 40.0 && autumn_leaf[0] > autumn_leaf[2] * 2.5,
            "autumn oak canopy must be blazing orange/crimson, got avg sRGB {autumn_leaf:?}"
        );

        let oak_bark = avg_rgb(&summer_oak, "bark");
        let birch_bark = avg_rgb(&birch, "birch_bark");
        let oak_luma = 0.299 * oak_bark[0] + 0.587 * oak_bark[1] + 0.114 * oak_bark[2];
        let birch_luma = 0.299 * birch_bark[0] + 0.587 * birch_bark[1] + 0.114 * birch_bark[2];
        assert!(
            birch_luma > oak_luma + 80.0 && birch_luma > 140.0,
            "birch bark ({birch_luma:.1}) must be visibly pale cream-grey compared to oak bark ({oak_luma:.1})"
        );
    }
}
