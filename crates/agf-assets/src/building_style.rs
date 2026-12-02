//! Data-driven building irregularity (`BuildingStyle`) applied as a post-pass over the
//! village-generator recipes.
//!
//! Every option defaults to "unchanged"; `apply` returns immediately for a default style so the
//! plain presets stay byte-identical. All randomness comes from `seed` hashed with the part id,
//! so the result does not depend on part order and is fully deterministic.

use crate::mat_gen::MatPreset;
use crate::mesh_gen::{MeshPart, MeshRecipe, ShapeOp};
use crate::village_gen::{
    DetRng, euler_deg_to_quat, mat_pbr, quat_to_yxz_deg, recenter_and_ground, safe_bevel,
};
use glam::{Quat, Vec3};

// Moved to `agf-wb-kit` (WBC kit slice); re-exported so `building_style::` paths stay.
#[deprecated(note = "moved to agf_wb_kit::building_style::BuildingStyle; removed at WBC s6 or showcase S03, whichever comes first")]
pub type BuildingStyle = agf_wb_kit::building_style::BuildingStyle;
/// Which preset family the post-pass is running on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuildingKind {
    TudorHouse,
    ThatchedCottage,
}

/// Number of pieces a ridge-aligned roof part is cut into when it has to bend (odd, so the
/// middle piece sits exactly at mid-span).
const SPAN_PIECES: usize = 9;


fn id_hash(seed: u32, id: &str) -> u32 {
    let mut h = 0x811c_9dc5_u32 ^ seed;
    for b in id.bytes() {
        h ^= u32::from(b);
        h = h.wrapping_mul(0x0100_0193);
    }
    h
}

fn rng_for(seed: u32, id: &str) -> DetRng {
    DetRng::new(id_hash(seed, id))
}

fn quat_of(p: &MeshPart) -> Quat {
    euler_deg_to_quat(p.rot_deg)
}

fn box_size(p: &MeshPart) -> Option<[f32; 3]> {
    match p.shape {
        ShapeOp::Box { size, .. } => Some(size),
        _ => None,
    }
}

fn set_box_size(p: &mut MeshPart, new_size: [f32; 3]) {
    if let ShapeOp::Box { size, bevel } = &mut p.shape {
        *size = new_size;
        *bevel = safe_bevel(new_size, *bevel);
    }
}

/// True for ids produced by the strip / piece splitters (`..._s<digits>`).
fn is_piece(id: &str) -> bool {
    id.rsplit_once("_s")
        .is_some_and(|(_, d)| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
}

fn is_roof_slab(id: &str) -> bool {
    id.starts_with("slate_roof_left")
        || id.starts_with("slate_roof_right")
        || id.starts_with("thatch_slope_")
}

fn is_thatch_slab(id: &str) -> bool {
    id == "thatch_slope_left" || id == "thatch_slope_right"
}

/// Parts that bend with the ridge line (slabs, ridge, rolls, moss patches, and their pieces).
fn is_span_part(id: &str) -> bool {
    is_roof_slab(id)
        || id.starts_with("roof_ridge_beam")
        || id.starts_with("thatch_ridge_bolster")
        || id.starts_with("thatch_eave_roll_")
        || id.starts_with("moss_")
}

fn is_foundation(id: &str) -> bool {
    ["stone_plinth", "front_doorstep", "cottage_plinth", "porch_step"]
        .iter()
        .any(|p| id.starts_with(p))
}

/// Local-space offset from the part origin to its geometric centre (cylinders start at their base).
fn center_offset(p: &MeshPart) -> Vec3 {
    match p.shape {
        ShapeOp::Cylinder { height, .. } => Vec3::new(0.0, height * 0.5, 0.0),
        _ => Vec3::ZERO,
    }
}

fn part_center(p: &MeshPart) -> Vec3 {
    Vec3::from_array(p.pos) + quat_of(p) * center_offset(p)
}

fn set_pose(p: &mut MeshPart, center: Vec3, q: Quat) {
    p.pos = (center - q * center_offset(p)).to_array();
    // Keep the authored Euler angles when the rotation is unchanged (avoids gimbal round-off).
    if !q.abs_diff_eq(quat_of(p), 1e-6) {
        p.rot_deg = quat_to_yxz_deg(q);
    }
}

/// Cut a box along its local Z into `n` slightly overlapping pieces.
fn split_box_z(p: &MeshPart, n: usize) -> Vec<MeshPart> {
    let Some(size) = box_size(p) else {
        return vec![p.clone()];
    };
    let ShapeOp::Box { bevel, .. } = p.shape else {
        return vec![p.clone()];
    };
    let q = quat_of(p);
    let zdir = q * Vec3::Z;
    let piece = size[2] / n as f32;
    (0..n)
        .map(|i| {
            let off = (i as f32 + 0.5) * piece - size[2] * 0.5;
            let mut np = p.clone();
            np.id = format!("{}_s{i}", p.id);
            np.pos = (Vec3::from_array(p.pos) + zdir * off).to_array();
            let ns = [size[0], size[1], piece * 1.06];
            np.shape = ShapeOp::Box {
                size: ns,
                bevel: safe_bevel(ns, bevel.min(0.03)),
            };
            np
        })
        .collect()
}

/// Cut a cylinder along its axis into `n` slightly overlapping pieces.
fn split_cyl(p: &MeshPart, n: usize) -> Vec<MeshPart> {
    let ShapeOp::Cylinder {
        radius_top,
        radius_bottom,
        height,
        segments,
    } = p.shape
    else {
        return vec![p.clone()];
    };
    let axis = quat_of(p) * Vec3::Y;
    let piece = height / n as f32;
    (0..n)
        .map(|i| {
            let f0 = i as f32 / n as f32;
            let f1 = (i + 1) as f32 / n as f32;
            let mut np = p.clone();
            np.id = format!("{}_s{i}", p.id);
            np.pos = (Vec3::from_array(p.pos) + axis * (piece * i as f32)).to_array();
            np.shape = ShapeOp::Cylinder {
                radius_bottom: radius_bottom + (radius_top - radius_bottom) * f0,
                radius_top: radius_top + (radius_bottom - radius_top) * (1.0 - f1),
                height: piece * 1.04,
                segments,
            };
            np
        })
        .collect()
}

fn replace_parts(
    recipe: &mut MeshRecipe,
    pred: impl Fn(&MeshPart) -> bool,
    f: impl Fn(&MeshPart) -> Vec<MeshPart>,
) {
    let old = std::mem::take(&mut recipe.parts);
    for p in old {
        if pred(&p) {
            recipe.parts.extend(f(&p));
        } else {
            recipe.parts.push(p);
        }
    }
}

/// Upper-storey overhang: grow the jettied floor outward (Tudor house).
fn apply_overhang(recipe: &mut MeshRecipe, e: f32) {
    let Some(up) = recipe.parts.iter().find(|p| p.id == "upper_plaster") else {
        return;
    };
    let Some(us) = box_size(up) else { return };
    let (sx, sz) = ((us[0] + 2.0 * e) / us[0], (us[2] + 2.0 * e) / us[2]);
    const PLATES: [&str; 4] = ["jetty_floor_plate", "upper_plaster", "eave_wall_plate", "upper_mid_rail"];
    for p in &mut recipe.parts {
        let id = p.id.as_str();
        let is_slab = id.starts_with("slate_roof_");
        let is_barge = id.starts_with("bargeboard_");
        let upper = PLATES.contains(&id)
            || id.starts_with("uf_")
            || id.starts_with("gable_")
            || id.starts_with("roof_ridge_beam")
            || id.starts_with("corbel_")
            || is_slab
            || is_barge;
        if !upper {
            continue;
        }
        if is_slab || is_barge {
            // Extend along the slope toward the eave; slabs also get deeper along the ridge.
            let pitch = p.rot_deg[2].abs().to_radians().cos().max(0.3);
            let ext = e / pitch;
            if let Some(mut s) = box_size(p) {
                let q = quat_of(p);
                let axis = q * Vec3::X;
                let eave_sign = if p.pos[0] < 0.0 { -1.0 } else { 1.0 };
                let dir = axis * (axis.x * eave_sign).signum();
                s[0] += ext;
                if is_slab {
                    s[2] += 2.0 * e;
                }
                set_box_size(p, s);
                let np = Vec3::from_array(p.pos) + dir * (ext * 0.5);
                p.pos = np.to_array();
            }
            p.pos[2] *= sz;
            continue;
        }
        if PLATES.contains(&id) {
            if let Some(mut s) = box_size(p) {
                s[0] += 2.0 * e;
                s[2] += 2.0 * e;
                set_box_size(p, s);
            }
        } else if id == "gable_plaster" {
            p.scale[0] *= sx;
            p.scale[2] *= sz;
        } else if id == "roof_ridge_beam" {
            if let Some(mut s) = box_size(p) {
                s[2] += 2.0 * e;
                set_box_size(p, s);
            }
        }
        p.pos[0] *= sx;
        p.pos[2] *= sz;
    }
}

struct SlabInfo {
    id: String,
    material: String,
    pos: Vec3,
    q: Quat,
    size: [f32; 3],
    /// Offset of the top surface above the slab centre along the slab normal.
    top: f32,
}

/// Replace each thatch slab by 3 stacked layers cut into strips with a ragged eave line.
fn apply_thatch(recipe: &mut MeshRecipe, extra: f32, noise: f32, seed: u32) {
    const LAYERS: usize = 3;
    let base_parts: Vec<MeshPart> = recipe
        .parts
        .iter()
        .filter(|p| is_thatch_slab(&p.id))
        .cloned()
        .collect();
    if base_parts.is_empty() {
        return;
    }
    let mut out = Vec::new();
    for slab in &base_parts {
        let Some(size) = box_size(slab) else { continue };
        let ShapeOp::Box { bevel, .. } = slab.shape else { continue };
        let q = quat_of(slab);
        let n = q * Vec3::Y;
        let x = q * Vec3::X;
        let eave_sign = if slab.id.ends_with("left") { -1.0_f32 } else { 1.0 };
        let total = size[1] + extra;
        let bottom = Vec3::from_array(slab.pos) - n * (size[1] * 0.5);
        let layer_t = total * 0.58;
        let strip_w = size[2] / SPAN_PIECES as f32;
        for l in 0..LAYERS {
            let off = layer_t * 0.5 + l as f32 * (total - layer_t) / (LAYERS - 1) as f32;
            for s in 0..SPAN_PIECES {
                let id = format!("{}_l{l}_s{s}", slab.id);
                let mut rng = rng_for(seed, &id);
                let cut = rng.f01() * noise + l as f32 * noise * 0.15;
                let bump = (rng.f01() - 0.5) * noise * 0.30;
                let len = (size[0] - cut).max(0.4);
                let z = (s as f32 + 0.5) * strip_w - size[2] * 0.5;
                let zdir = q * Vec3::Z;
                let center = bottom + n * (off + bump) - x * (eave_sign * cut * 0.5) + zdir * z;
                let sz = [len, layer_t, strip_w * 1.06];
                let mut p = slab.clone();
                p.id = id;
                p.pos = center.to_array();
                p.shape = ShapeOp::Box {
                    size: sz,
                    bevel: safe_bevel(sz, bevel),
                };
                out.push(p);
            }
        }
    }
    recipe.parts.retain(|p| !is_thatch_slab(&p.id));
    recipe.parts.extend(out);
    for p in &mut recipe.parts {
        if p.id == "thatch_ridge_bolster" {
            if let ShapeOp::Cylinder { radius_top, radius_bottom, .. } = &mut p.shape {
                *radius_top += extra * 0.4;
                *radius_bottom += extra * 0.4;
            }
            p.pos[1] += extra * 0.5;
        } else if p.id.starts_with("thatch_eave_roll_") {
            if let ShapeOp::Cylinder { radius_top, radius_bottom, .. } = &mut p.shape {
                *radius_top += extra * 0.3;
                *radius_bottom += extra * 0.3;
            }
        }
    }
}

fn collect_slabs(recipe: &MeshRecipe, thatch_extra: f32) -> Vec<SlabInfo> {
    recipe
        .parts
        .iter()
        .filter(|p| is_roof_slab(&p.id))
        .filter_map(|p| {
            let size = box_size(p)?;
            let extra = if is_thatch_slab(&p.id) { thatch_extra } else { 0.0 };
            Some(SlabInfo {
                id: p.id.clone(),
                material: p.material.clone(),
                pos: Vec3::from_array(p.pos),
                q: quat_of(p),
                size,
                top: size[1] * 0.5 + extra,
            })
        })
        .collect()
}

fn apply_moss(recipe: &mut MeshRecipe, slabs: &[SlabInfo], moss: f32, seed: u32) {
    let per_slab = (moss * 10.0).round() as usize;
    if per_slab == 0 {
        return;
    }
    for slab in slabs {
        let (mat_id, preset, tint) = if slab.material == "thatch_roof" {
            ("roof_moss_thatch", MatPreset::ThatchRoof, [0.42, 0.58, 0.24])
        } else {
            ("roof_moss_slate", MatPreset::SlateRoof, [0.48, 0.72, 0.34])
        };
        recipe
            .materials
            .entry(mat_id.to_string())
            .or_insert_with(|| mat_pbr(preset, seed.wrapping_add(7001), 2.0, Some(tint), Some(1.0)));
        for k in 0..per_slab {
            let id = format!("moss_{}_{k}", slab.id);
            let mut rng = rng_for(seed, &id);
            let lx = (rng.f01() - 0.5) * slab.size[0] * 0.86;
            let lz = (rng.f01() - 0.5) * slab.size[2] * 0.9;
            let psize = [
                rng.range(0.5, 1.3) * (0.6 + moss),
                0.035,
                rng.range(0.4, 1.1) * (0.6 + moss),
            ];
            let center = slab.pos + slab.q * Vec3::new(lx, slab.top + 0.012, lz);
            let p = MeshPart {
                id,
                material: mat_id.to_string(),
                pos: center.to_array(),
                rot_deg: quat_to_yxz_deg(slab.q * Quat::from_rotation_y(rng.range(-0.5, 0.5))),
                scale: [1.0; 3],
                repeat: None,
                shape: ShapeOp::Box {
                    size: psize,
                    bevel: safe_bevel(psize, 0.015),
                },
            };
            recipe.parts.push(p);
        }
    }
}

/// Ridge centre `z` and half-length, taken from the roof slabs before they are cut up.
fn roof_span(slabs: &[SlabInfo]) -> (f32, f32) {
    let half = slabs.iter().map(|s| s.size[2] * 0.5).fold(0.0_f32, f32::max);
    if half <= 0.0 {
        return (0.0, 1.0);
    }
    let zc = slabs.iter().map(|s| s.pos.z).sum::<f32>() / slabs.len() as f32;
    (zc, half)
}

fn apply_sag(recipe: &mut MeshRecipe, sag: f32, span: (f32, f32), thatch_split: bool) {
    // Make sure every span part is cut into pieces that can follow the parabola.
    replace_parts(
        recipe,
        |p| {
            let id = p.id.as_str();
            (is_roof_slab(id) && !(thatch_split && is_thatch_slab(id)) && !is_piece(id))
                || id == "roof_ridge_beam"
        },
        |p| split_box_z(p, SPAN_PIECES),
    );
    replace_parts(
        recipe,
        |p| p.id == "thatch_ridge_bolster" || p.id.starts_with("thatch_eave_roll_"),
        |p| split_cyl(p, SPAN_PIECES),
    );
    let (zc, half) = span;
    for p in &mut recipe.parts {
        if !is_span_part(&p.id) {
            continue;
        }
        let q = quat_of(p);
        let c = part_center(p);
        let t = ((c.z - zc) / half).clamp(-1.0, 1.0);
        let dy = -sag * (1.0 - t * t);
        let slope = 2.0 * sag * t / half;
        let theta = -slope.atan();
        let q2 = Quat::from_rotation_x(theta) * q;
        // A world-X tilt of a Y-free Euler rotation with x == 0 or z == 0 is just a bigger x angle
        // (exact; avoids the gimbal round-off of a quaternion round trip near pitch = 90 deg).
        let exact = p.rot_deg[1] == 0.0 && (p.rot_deg[0] == 0.0 || p.rot_deg[2] == 0.0);
        let new_rot = exact.then(|| [p.rot_deg[0] + theta.to_degrees(), 0.0, p.rot_deg[2]]);
        set_pose(p, c + Vec3::new(0.0, dy, 0.0), q2);
        if let Some(r) = new_rot {
            p.rot_deg = r;
        }
    }
}

const STUD_FRONT: [&str; 3] = ["gf_post_", "uf_stud_", "wall_stud_"];
const STUD_SIDE: [&str; 2] = ["uf_side_stud_", "gf_side_post_"];

fn is_stud(id: &str) -> bool {
    STUD_FRONT.iter().chain(STUD_SIDE.iter()).any(|p| id.starts_with(p))
}

fn side_stud(id: &str) -> bool {
    STUD_SIDE.iter().any(|p| id.starts_with(p))
}

fn apply_count(recipe: &mut MeshRecipe, scale: f32, seed: u32) {
    // Half extents of the wall bodies, used to keep added studs on the wall.
    let (mut ext_x, mut ext_z) = (0.0_f32, 0.0_f32);
    for p in &recipe.parts {
        if p.material == "plaster" {
            if let Some(s) = box_size(p) {
                ext_x = ext_x.max(s[0] * 0.5);
                ext_z = ext_z.max(s[2] * 0.5);
            }
        }
    }
    let blockers: Vec<Vec3> = recipe
        .parts
        .iter()
        .filter(|p| p.id.contains("win") || p.id.contains("door"))
        .map(|p| Vec3::from_array(p.pos))
        .collect();
    let studs: Vec<MeshPart> = recipe
        .parts
        .iter()
        .filter(|p| p.material == "dark_timber" && is_stud(&p.id) && box_size(p).is_some())
        .cloned()
        .collect();
    if scale < 1.0 {
        let drop: Vec<String> = studs
            .iter()
            .filter(|p| rng_for(seed, &p.id).f01() >= scale)
            .map(|p| p.id.clone())
            .collect();
        recipe.parts.retain(|p| !drop.contains(&p.id));
        return;
    }
    let extra_rate = scale - 1.0;
    let mut added = Vec::new();
    for stud in &studs {
        let mut rng = rng_for(seed, &stud.id);
        let n = extra_rate.floor() as usize + usize::from(rng.f01() < extra_rate.fract());
        let side = side_stud(&stud.id);
        for k in 0..n {
            let sign = if rng.f01() < 0.5 { -1.0 } else { 1.0 };
            let d = sign * rng.range(0.45, 0.85);
            let mut np = stud.clone();
            np.id = format!("{}_x{k}", stud.id);
            let lim = if side { ext_z } else { ext_x } * 0.88;
            let t = if side { np.pos[2] + d } else { np.pos[0] + d };
            if t.abs() > lim {
                continue;
            }
            if side {
                np.pos[2] = t;
            } else {
                np.pos[0] = t;
            }
            let c = Vec3::from_array(np.pos);
            let blocked = blockers.iter().any(|b| {
                let (tang, norm) = if side {
                    ((b.z - c.z).abs(), (b.x - c.x).abs())
                } else {
                    ((b.x - c.x).abs(), (b.z - c.z).abs())
                };
                tang < 0.7 && norm < 0.6 && (b.y - c.y).abs() < 1.6
            });
            if !blocked {
                added.push(np);
            }
        }
    }
    recipe.parts.extend(added);
}

const JITTER_PREFIXES: [&str; 17] = [
    "gf_post_", "gf_side_post_", "gf_corner_", "uf_corner_", "uf_stud_", "uf_xbrace_",
    "uf_side_stud_", "uf_side_diag_", "corbel_", "gable_strut_", "gable_collar_", "gable_king_",
    "corner_post_", "wall_stud_", "wall_brace_", "porch_brace_", "porch_post_",
];

fn apply_jitter(recipe: &mut MeshRecipe, j: f32, seed: u32) {
    for p in &mut recipe.parts {
        if p.material != "dark_timber" || !JITTER_PREFIXES.iter().any(|x| p.id.starts_with(x)) {
            continue;
        }
        let mut rng = rng_for(seed, &p.id);
        let mut d = |r: f32| (rng.f01() - 0.5) * 2.0 * r;
        let dp = Vec3::new(d(j), d(j * 0.5), d(j));
        let tilt = Vec3::new(d(j * 60.0), 0.0, d(j * 60.0));
        let sec = [d(j * 3.0), d(j * 3.0), d(j * 3.0)];
        p.pos = (Vec3::from_array(p.pos) + dp).to_array();
        if let ShapeOp::Box { size, .. } = p.shape {
            let longest = (0..3).fold(0, |a, i| if size[i] > size[a] { i } else { a });
            let mut ns = size;
            for i in 0..3 {
                if i != longest {
                    ns[i] = size[i] * (1.0 + sec[i]).clamp(0.7, 1.4);
                }
            }
            set_box_size(p, ns);
        }
        let q = Quat::from_rotation_z(tilt.z.to_radians())
            * Quat::from_rotation_x(tilt.x.to_radians())
            * quat_of(p);
        p.rot_deg = quat_to_yxz_deg(q);
    }
}

fn apply_bevel(recipe: &mut MeshRecipe, extra: f32) {
    for p in &mut recipe.parts {
        if p.material == "window_glow" || p.material == "wrought_iron" {
            continue;
        }
        if let ShapeOp::Box { size, bevel } = &mut p.shape {
            *bevel = safe_bevel(*size, *bevel + extra);
        }
    }
}

fn apply_lean(recipe: &mut MeshRecipe, deg: f32, seed: u32) {
    let mut rng = DetRng::new(seed ^ 0x1ea9_0001);
    let sz = if rng.f01() < 0.5 { -1.0 } else { 1.0 };
    let sx = if rng.f01() < 0.5 { -1.0 } else { 1.0 };
    let r = Quat::from_rotation_z((sz * deg).to_radians())
        * Quat::from_rotation_x((sx * deg * 0.5).to_radians());
    for p in &mut recipe.parts {
        if is_foundation(&p.id) {
            continue;
        }
        let q = quat_of(p);
        p.pos = (r * Vec3::from_array(p.pos)).to_array();
        p.rot_deg = quat_to_yxz_deg(r * q);
    }
    for s in &mut recipe.sockets {
        s.pos = (r * Vec3::from_array(s.pos)).to_array();
    }
}

/// Apply `style` to a freshly generated preset recipe and re-ground it.
pub fn apply(recipe: &mut MeshRecipe, style: &agf_wb_kit::building_style::BuildingStyle, kind: BuildingKind) {
    if style.is_identity() {
        return;
    }
    let st = style.sanitized();
    let thatch_on = kind == BuildingKind::ThatchedCottage
        && (st.thatch_thickness_m > 0.0 || st.thatch_edge_noise > 0.0);

    if kind == BuildingKind::TudorHouse && st.overhang_m > 0.0 {
        apply_overhang(recipe, st.overhang_m);
    }
    let extra = if thatch_on { st.thatch_thickness_m } else { 0.0 };
    let slabs = collect_slabs(recipe, extra);
    let span = roof_span(&slabs);
    if thatch_on {
        apply_thatch(recipe, extra, st.thatch_edge_noise, st.seed);
    }
    if st.moss > 0.0 {
        apply_moss(recipe, &slabs, st.moss, st.seed);
    }
    if st.sag_m > 0.0 {
        apply_sag(recipe, st.sag_m, span, thatch_on);
    }
    if st.timber_count_scale != 1.0 {
        apply_count(recipe, st.timber_count_scale, st.seed);
    }
    if st.timber_jitter_m > 0.0 {
        apply_jitter(recipe, st.timber_jitter_m, st.seed);
    }
    if st.bevel_m > 0.0 {
        apply_bevel(recipe, st.bevel_m);
    }
    if st.lean_deg > 0.0 {
        apply_lean(recipe, st.lean_deg, st.seed);
    }
    if st.plaster_tint_jitter > 0.0 || st.plaster_wall_variation > 0.0 {
        apply_plaster(recipe, st.plaster_tint_jitter, st.plaster_wall_variation, st.seed);
    }
    recenter_and_ground(recipe);
}

/// Plaster variation: one building tint (brightness + warm/cool shift) and, per wall part, one
/// of four variants around it. Only the base colour factor changes, so scanned and procedural
/// plaster textures both pick it up; the variant materials share the plaster's texture recipe.
fn apply_plaster(recipe: &mut MeshRecipe, tint_jitter: f32, wall_variation: f32, seed: u32) {
    let plaster: Vec<String> = recipe
        .materials
        .iter()
        .filter(|(_, m)| m.mat_recipe.as_ref().is_some_and(|r| r.preset == MatPreset::TudorPlaster))
        .map(|(k, _)| k.clone())
        .collect();
    let tint_of = |rng: &mut DetRng, amount: f32| -> [f32; 3] {
        let v = 1.0 + (rng.f01() - 0.5) * 2.0 * amount;
        let warm = (rng.f01() - 0.5) * amount;
        [v * (1.0 + warm), v, v * (1.0 - warm)]
    };
    for name in plaster {
        let mut rng = rng_for(seed, &format!("plaster:{name}"));
        let building = tint_of(&mut rng, tint_jitter);
        let base = recipe.materials[&name].clone();
        let scaled = |t: [f32; 3]| {
            let mut m = base.clone();
            for k in 0..3 {
                m.base_color[k] = (base.base_color[k] * building[k] * t[k]).max(0.0);
            }
            m
        };
        if wall_variation <= 0.0 {
            recipe.materials.insert(name.clone(), scaled([1.0; 3]));
            continue;
        }
        let variants: Vec<String> = (0..4).map(|k| format!("{name}_var{k}")).collect();
        for v in &variants {
            let t = tint_of(&mut rng, wall_variation);
            recipe.materials.insert(v.clone(), scaled(t));
        }
        for part in recipe.parts.iter_mut().filter(|p| p.material == name) {
            let k = (id_hash(seed ^ 0x91a5_7e11, &part.id) % 4) as usize;
            part.material = variants[k].clone();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agf_wb_kit::building_style::BuildingStyle;
    use crate::mesh_gen::{audit_glb, build_glb};
    use crate::village_gen::{
        preset_thatched_cottage, preset_thatched_cottage_styled, preset_tudor_house,
        preset_tudor_house_styled,
    };
    use serde_json::json;

    fn weathered() -> BuildingStyle {
        BuildingStyle {
            sag_m: 0.14,
            lean_deg: 1.6,
            timber_jitter_m: 0.04,
            timber_count_scale: 1.5,
            overhang_m: 0.18,
            thatch_thickness_m: 0.2,
            thatch_edge_noise: 0.2,
            moss: 0.6,
            bevel_m: 0.02,
            seed: 7,
            ..Default::default()
        }
    }

    fn y_of(r: &MeshRecipe, id: &str) -> f32 {
        r.parts.iter().find(|p| p.id == id).unwrap_or_else(|| panic!("missing {id}")).pos[1]
    }

    #[test]
    fn default_style_matches_previous_glb_hashes() {
        let gold_t = [
            "sha256:06541e8c1605d069133785a66d084d5d7f09d44f127db13e2d34ab7266b1aa61",
            "sha256:9e694de3b286f1899dc76c7e327e6ddcd744b0b10d5afb12980325e1f3357611",
            "sha256:36593bc227526e2da36875ee209f9cba1886658b304e95eef50d177b624fec4a",
        ];
        let gold_c = [
            "sha256:a2d7017e069cc18c357a4f93ac4bab401ed0e79143ff26bfac296d7101659bb1",
            "sha256:2b8affc27bc7d26790f03c099cbbf0d24351f29697f9c31da329d97979928091",
        ];
        let d = BuildingStyle::default();
        assert!(d.is_identity());
        for (v, g) in gold_t.iter().enumerate() {
            let v = v as u8;
            assert_eq!(build_glb(&preset_tudor_house(v)).unwrap().sha256, *g);
            assert_eq!(build_glb(&preset_tudor_house_styled(v, &d)).unwrap().sha256, *g);
        }
        for (v, g) in gold_c.iter().enumerate() {
            let v = v as u8;
            assert_eq!(build_glb(&preset_thatched_cottage(v)).unwrap().sha256, *g);
            assert_eq!(build_glb(&preset_thatched_cottage_styled(v, &d)).unwrap().sha256, *g);
        }
        // Seed alone is not a style change.
        let seeded = BuildingStyle { seed: 99, ..BuildingStyle::default() };
        assert_eq!(preset_tudor_house_styled(0, &seeded), preset_tudor_house(0));
    }

    #[test]
    fn serde_defaults_fill_missing_fields() {
        let s: BuildingStyle = serde_json::from_str(r#"{"sag_m":0.1}"#).unwrap();
        assert_eq!(s.sag_m, 0.1);
        assert_eq!(s.timber_count_scale, 1.0);
        let none: BuildingStyle = serde_json::from_str("{}").unwrap();
        assert!(none.is_identity());
    }

    #[test]
    fn styled_outputs_are_deterministic_valid_and_distinct() {
        let st = weathered();
        for v in 0..3u8 {
            let a = build_glb(&preset_tudor_house_styled(v, &st)).unwrap();
            let b = build_glb(&preset_tudor_house_styled(v, &st)).unwrap();
            assert_eq!(a.sha256, b.sha256);
            assert!(a.diagnostics.is_empty(), "{:?}", a.diagnostics);
            assert_ne!(a.sha256, build_glb(&preset_tudor_house(v)).unwrap().sha256);
            let audit = audit_glb(&a.glb_bytes).unwrap();
            assert_eq!(audit["valid"], json!(true), "tudor {v} {audit}");
            assert_eq!(audit["grounded"], json!(true));
            assert_eq!(audit["centered_xz"], json!(true));
            assert!(audit["sockets"].as_array().unwrap().iter().any(|s| s["name"] == "chimney_top"));
        }
        for v in 0..2u8 {
            let a = build_glb(&preset_thatched_cottage_styled(v, &st)).unwrap();
            let b = build_glb(&preset_thatched_cottage_styled(v, &st)).unwrap();
            assert_eq!(a.sha256, b.sha256);
            assert!(a.diagnostics.is_empty(), "{:?}", a.diagnostics);
            let audit = audit_glb(&a.glb_bytes).unwrap();
            assert_eq!(audit["valid"], json!(true), "cottage {v} {audit}");
            assert_eq!(audit["grounded"], json!(true));
            assert!(audit["sockets"].as_array().unwrap().iter().any(|s| s["name"] == "chimney_top"));
        }
        let other = BuildingStyle { seed: 8, ..st.clone() };
        assert_ne!(
            build_glb(&preset_tudor_house_styled(0, &st)).unwrap().sha256,
            build_glb(&preset_tudor_house_styled(0, &other)).unwrap().sha256
        );
    }

    #[test]
    fn sag_lowers_ridge_midspan_by_sag_m() {
        let sag = 0.12;
        let st = BuildingStyle { sag_m: sag, ..BuildingStyle::default() };
        let base = preset_tudor_house(0);
        let sagged = preset_tudor_house_styled(0, &st);
        let mid = SPAN_PIECES / 2;
        let d = y_of(&base, "roof_ridge_beam") - y_of(&sagged, &format!("roof_ridge_beam_s{mid}"));
        assert!((d - sag).abs() < 1e-3, "ridge mid drop {d}");
        let end = y_of(&sagged, "roof_ridge_beam_s0");
        let end_drop = y_of(&base, "roof_ridge_beam") - end;
        assert!(end_drop < sag * 0.5, "ridge ends stay up: {end_drop}");
        let c0 = preset_thatched_cottage(0);
        let c1 = preset_thatched_cottage_styled(0, &st);
        let dc = y_of(&c0, "thatch_ridge_bolster") + 0.0
            - (y_of(&c1, &format!("thatch_ridge_bolster_s{mid}")));
        assert!((dc - sag).abs() < 1e-3, "bolster mid drop {dc}");
        assert!(build_glb(&c1).unwrap().diagnostics.is_empty());
    }

    #[test]
    fn options_have_their_expected_geometric_effects() {
        let base = preset_tudor_house(0);
        let n_studs = |r: &MeshRecipe| r.parts.iter().filter(|p| is_stud(&p.id)).count();
        let fewer = preset_tudor_house_styled(
            0,
            &BuildingStyle { timber_count_scale: 0.5, seed: 3, ..Default::default() },
        );
        let more = preset_tudor_house_styled(
            0,
            &BuildingStyle { timber_count_scale: 2.0, seed: 3, ..Default::default() },
        );
        assert!(n_studs(&fewer) < n_studs(&base));
        assert!(n_studs(&more) > n_studs(&base));

        let wide = preset_tudor_house_styled(0, &BuildingStyle { overhang_m: 0.3, ..Default::default() });
        let width = |r: &MeshRecipe| box_size(r.parts.iter().find(|p| p.id == "upper_plaster").unwrap()).unwrap()[0];
        assert!((width(&wide) - width(&base) - 0.6).abs() < 1e-4);

        let moss = preset_thatched_cottage_styled(0, &BuildingStyle { moss: 1.0, seed: 1, ..Default::default() });
        assert!(moss.parts.iter().any(|p| p.id.starts_with("moss_")));
        assert!(moss.materials.contains_key("roof_moss_thatch"));
        let slate = preset_tudor_house_styled(0, &BuildingStyle { moss: 0.5, ..Default::default() });
        assert!(slate.materials.contains_key("roof_moss_slate"));

        let thick = preset_thatched_cottage_styled(
            0,
            &BuildingStyle { thatch_thickness_m: 0.2, thatch_edge_noise: 0.2, ..Default::default() },
        );
        assert!(thick.parts.iter().any(|p| p.id.starts_with("thatch_slope_left_l2_s")));
        let plain = preset_thatched_cottage(0);
        assert!(y_of(&thick, "thatch_ridge_bolster") > y_of(&plain, "thatch_ridge_bolster") + 0.09);
        assert!(
            y_of(&thick, "thatch_slope_left_l2_s4") > y_of(&plain, "thatch_slope_left") + 0.1,
            "top thatch layer sits above the old surface"
        );

        let lean = preset_tudor_house_styled(0, &BuildingStyle { lean_deg: 3.0, ..Default::default() });
        let cx = |r: &MeshRecipe| {
            let p = r.parts.iter().find(|p| p.id == "eave_wall_plate").unwrap();
            (p.pos[0].abs() + p.pos[2].abs(), p.pos[1])
        };
        assert!(cx(&lean).0 > cx(&base).0 + 0.05);

        // Hostile input is clamped, not propagated.
        let nan = BuildingStyle { sag_m: f32::NAN, lean_deg: 1e9, ..Default::default() };
        let r = preset_tudor_house_styled(0, &nan);
        assert!(build_glb(&r).unwrap().diagnostics.is_empty());
    }

    #[test]
    fn plaster_variation_tints_per_building_and_per_wall_deterministically() {
        let base = preset_tudor_house(0);
        let plaster_parts = base.parts.iter().filter(|p| p.material == "plaster").count();
        assert!(plaster_parts >= 3);
        let st = |seed| BuildingStyle { plaster_tint_jitter: 0.2, plaster_wall_variation: 0.15, seed, ..Default::default() };
        let a = preset_tudor_house_styled(0, &st(5));
        assert_eq!(a, preset_tudor_house_styled(0, &st(5)), "deterministic");
        // Every former plaster part now uses a tinted variant of the plaster.
        let variants: std::collections::BTreeSet<&str> =
            a.parts.iter().filter(|p| p.material.starts_with("plaster_var")).map(|p| p.material.as_str()).collect();
        assert_eq!(a.parts.iter().filter(|p| p.material.starts_with("plaster_var")).count(), plaster_parts);
        assert!(variants.len() >= 2, "walls should not all share one variant: {variants:?}");
        let tint = |r: &MeshRecipe, m: &str| r.materials[m].base_color;
        for v in &variants {
            let c = tint(&a, v);
            assert!(c[..3].iter().all(|&x| (0.5..1.5).contains(&x)), "{v}: {c:?}");
            assert_eq!(a.materials[*v].mat_recipe, base.materials["plaster"].mat_recipe, "texture recipe kept");
        }
        // A different building seed gives a different building tint.
        let b = preset_tudor_house_styled(0, &BuildingStyle { plaster_tint_jitter: 0.2, seed: 6, ..Default::default() });
        let c = preset_tudor_house_styled(0, &BuildingStyle { plaster_tint_jitter: 0.2, seed: 7, ..Default::default() });
        assert_ne!(tint(&b, "plaster"), tint(&c, "plaster"));
        assert_ne!(tint(&b, "plaster"), [1.0, 1.0, 1.0, 1.0]);
        // Zero amounts keep the preset untouched.
        assert!(BuildingStyle { seed: 4, ..Default::default() }.is_identity());
        assert!(build_glb(&a).unwrap().diagnostics.is_empty());
    }
}
