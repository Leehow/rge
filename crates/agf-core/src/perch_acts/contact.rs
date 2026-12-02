use super::bake::PerchRigInfo;
use crate::animation::{Pose, Rig};
use crate::mesh::Mesh;
use anyhow::{Result, ensure};
use glam::{Mat3, Mat4, Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Precomputed foot-sole plane geometry for leveling a planted foot onto the perch surface.
#[derive(Clone, Copy, Debug)]
pub struct FootLevelGeom {
    /// Ankle / foot-root node whose children branch into toes.
    pub foot_node: usize,
    /// Unit sole-plane normal (pointing upward toward `+up`) expressed in `foot_node`'s rest orthonormal frame.
    pub sole_normal_local: Vec3,
    /// Rigid two-bone reach `|knee - hip| + |foot_node - knee|` when `foot_node` lies strictly
    /// between `knee` and `ik_tip`, else `0.0`.
    pub ankle_reach: f32,
    /// Rest-leveled world-space offset from `foot_node` to `ik_tip` (when the sole lies flat on `+up`).
    pub leveled_foot_offset: Vec3,
    /// Rig-space orthonormal basis of `foot_node` in the settled, leveled perch pose. A planted foot
    /// is held at exactly this world orientation (no per-frame re-leveling drift, no toe slide);
    /// `None` until the settled pose has been solved.
    pub planted_basis: Option<Mat3>,
    /// Mesh-driven sole orientation search statistics (`None` when analyzed without mesh vertices).
    pub search: Option<SoleSearchStats>,
    /// Ankle-to-toe-tip-centroid direction in `foot_node`'s rest orthonormal frame; a leveled foot
    /// is turned about `up` so this points forward (`Vec3::ZERO` when unknown).
    pub toe_dir_local: Vec3,
}

/// Result of the skinned-mesh sole orientation search for one foot (rig units).
#[derive(Clone, Copy, Debug, Default)]
pub struct SoleSearchStats {
    /// Toe lowest-point spread (foot-body vertices included in the deck minimum) along the
    /// least-squares fitted normal.
    pub fit_spread: f32,
    /// Same spread along the chosen sole normal.
    pub best_spread: f32,
    /// Angle between the fitted and the chosen sole normal (degrees).
    pub turn_deg: f32,
    /// Ankle (`foot_node`) height above the lowest foot vertex when the sole is level.
    pub ankle_h: f32,
    /// IK claw joint height above the lowest foot vertex when the sole is level.
    pub claw_pad: f32,
    /// Root-mean-square height of each toe's claw tip above that toe's lowest vertex.
    pub talon_rms: f32,
    /// Whether the lowest foot vertex belongs to the foot body instead of a toe.
    pub heel_lowest: bool,
}

/// Per-phase trace of one planted leg lock inside [`PerchRigInfo::level_planted_feet_traced`].
/// Used to diagnose transition residuals (e.g. clip fade-out) across blended pose, ankle target,
/// rigid two-bone IK residual, foot-orientation reset, and toe-conform steps.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FootLockPhaseTrace {
    pub leg: usize,
    pub planted: bool,
    pub level_weight: f32,
    pub extra_body_drop_rig: f32,
    pub blended_hip_rig: [f32; 3],
    pub blended_knee_rig: [f32; 3],
    pub blended_ankle_rig: [f32; 3],
    pub blended_claw_rig: [f32; 3],
    pub foot_offset_rig: [f32; 3],
    pub ankle_target_rig: [f32; 3],
    pub hip_to_ankle_target_rig: f32,
    pub chain_reach_rig: f32,
    pub ankle_after_ik_rig: [f32; 3],
    pub ik_residual_rig: f32,
    pub ik_refused: bool,
    pub claw_before_reset_rig: [f32; 3],
    pub claw_after_reset_rig: [f32; 3],
    pub claw_after_toe_conform_rig: [f32; 3],
    pub claw_target_rig: [f32; 3],
    pub claw_error_after_reset_rig: f32,
    pub claw_error_after_toe_conform_rig: f32,
}

/// Measured world-space skinned-mesh contact for one foot against a `Y = 0` perch deck.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FootContactSample {
    /// Lowest skinned vertex Y across the foot's ankle and toe/claw joints (m; `< 0` = penetration, `> 0` = gap).
    pub min_mesh_y_m: f32,
    /// Vertical gap above the deck (`min_mesh_y_m.max(0.0)`), in metres.
    pub gap_m: f32,
    /// Vertical penetration below the deck (`(-min_mesh_y_m).max(0.0)`), in metres.
    pub penetration_m: f32,
    /// Lowest skinned vertex Y per toe chain (metres above deck).
    pub toe_min_y_m: Vec<f32>,
    /// Max-minus-min vertical spread across the foot's toe lowest-Y samples (metres).
    pub toe_spread_m: f32,
    /// Cosine between the foot's ankle-to-front-claw vector and creature forward (`> 0` = pointing forward, `< 0` = flipped backwards).
    pub front_toe_forward_dot: f32,
    /// World-space position of the IK claw joint (`ik_leg[2]`, metres).
    pub claw_bone_world_m: [f32; 3],
}


#[derive(Clone, Debug)]
pub struct ToeGeom {
    pub joints: Vec<usize>,
    pub curl_axis: Vec3,
}

pub(super) fn orthonormal(m: Mat3) -> Mat3 {
    let x = m.x_axis.normalize_or_zero();
    let y = (m.y_axis - x * x.dot(m.y_axis)).normalize_or_zero();
    let z = x.cross(y);
    let z = if z.dot(m.z_axis) < 0.0 { -z } else { z };
    Mat3::from_cols(x, y, z)
}

pub(super) fn rotate_world(pose: &mut Pose, world: &Mat4, node: usize, q: Quat) {
    let p = &mut pose.0[node];
    let w = Mat3::from_mat4(*world);
    // Strip the node's own scale signs and conjugate via orthogonal matrix `B^T * Q * B`
    // so the local delta stays a proper rotation (`det = +1`) even under mirrored ancestors.
    let sx = if p.s.x < 0.0 { -1.0 } else { 1.0 };
    let sy = if p.s.y < 0.0 { -1.0 } else { 1.0 };
    let sz = if p.s.z < 0.0 { -1.0 } else { 1.0 };
    let b = orthonormal(Mat3::from_cols(w.x_axis * sx, w.y_axis * sy, w.z_axis * sz));
    let local_delta = Quat::from_mat3(&(b.transpose() * Mat3::from_quat(q) * b));
    p.r = (p.r * local_delta).normalize();
}

/// Shortest-arc rotation from `from` to `to`, using `fallback_axis` when vectors are nearly anti-parallel
/// so 180-degree corrections pitch cleanly in the sagittal plane instead of rolling about an arbitrary axis.
pub(super) fn rotation_arc_with_fallback(from: Vec3, to: Vec3, fallback_axis: Vec3) -> Quat {
    let a = from.normalize_or_zero();
    let b = to.normalize_or_zero();
    if a.length_squared() < 0.5 || b.length_squared() < 0.5 {
        return Quat::IDENTITY;
    }
    if a.dot(b) < -0.999 {
        Quat::from_axis_angle(fallback_axis.normalize_or(Vec3::X), std::f32::consts::PI)
    } else {
        Quat::from_rotation_arc(a, b)
    }
}

/// Set `node`'s world orientation to the orthonormal rig-space basis `target` (same handedness as
/// the node's current world basis), leaving its world position unchanged.
pub(super) fn set_world_basis(pose: &mut Pose, world: &[Mat4], node: usize, target: Mat3) {
    let cur = orthonormal(Mat3::from_mat4(world[node]));
    let q = Quat::from_mat3(&orthonormal(target * cur.transpose())).normalize();
    rotate_world(pose, &world[node], node, q);
}

/// Rotate world basis `from` toward `to` by fraction `w` (`0` = `from`, `1` = `to`).
pub(super) fn blend_basis(from: Mat3, to: Mat3, w: f32) -> Mat3 {
    if w >= 1.0 - 1e-4 {
        return to;
    }
    if w <= 1e-4 {
        return from;
    }
    let q_rel = Quat::from_mat3(&orthonormal(to * from.transpose())).normalize();
    orthonormal(Mat3::from_quat(Quat::IDENTITY.slerp(q_rel, w)) * from)
}

/// Level a foot basis (sole normal `n_local` to `up` by the shortest arc), then, if its toes point
/// more than 20 deg away from `fwd` in the horizontal plane, turn it about `up` so they point
/// straight forward. The yaw of a leveled foot is otherwise an accident of its bind pose (a foot
/// hanging past vertical levels with its toes backwards).
pub(super) fn level_face_forward(
    b: Mat3,
    n_local: Vec3,
    toe_dir_local: Vec3,
    up: Vec3,
    fwd: Vec3,
    left: Vec3,
) -> Mat3 {
    let n = (b * n_local).normalize_or(up);
    let lvl = orthonormal(Mat3::from_quat(rotation_arc_with_fallback(n, up, left)) * b);
    let d = lvl * toe_dir_local;
    let dh = d - up * d.dot(up);
    let fh = fwd - up * fwd.dot(up);
    if dh.length_squared() < 1e-10 || fh.length_squared() < 1e-10 {
        return lvl;
    }
    let ang = dh.cross(fh).dot(up).atan2(dh.dot(fh));
    if ang.abs() <= 20f32.to_radians() {
        return lvl;
    }
    orthonormal(Mat3::from_axis_angle(up, ang) * lvl)
}

/// Maximum per-joint conform angle (degrees) for toe root and claw tip conform.
const MAX_TOE_CONFORM_DEG: f32 = 45.0;

/// Sum of positive skinning weights of `v` onto palette joints in `pals`.
fn vertex_palette_weight(v: &crate::mesh::Vertex, pals: &[u16]) -> f32 {
    v.joints
        .iter()
        .zip(v.weights.iter())
        .filter(|&(&ji, &wt)| wt > 0.0 && pals.contains(&ji))
        .map(|(_, &wt)| wt)
        .sum()
}

/// Select foot vertices dominated by one toe chain's weights so cross-toe bleed (`> 0.001` onto an
/// adjacent already-planted toe) neither hides this toe's height error nor prematurely triggers
/// non-penetration. Includes every vertex where this toe chain carries `> 0.25` of total weight
/// and at least as much weight as all other toes combined (so shared toe+foot vertices measured by
/// [`measure_foot_mesh_contact`] stay guarded), falling back to any joint `> 0.25`.
pub(super) fn toe_dominated_verts<'a>(
    foot_verts: &[&'a crate::mesh::Vertex],
    chain_pals: &[u16],
    other_toe_pals: &[u16],
    _foot_pal: Option<u16>,
) -> Vec<&'a crate::mesh::Vertex> {
    if chain_pals.is_empty() {
        return Vec::new();
    }
    let mut dominated = Vec::new();
    let mut touches = Vec::new();
    for &v in foot_verts {
        let w_tot: f32 = v.weights.iter().copied().filter(|&w| w > 0.0).sum();
        if w_tot <= 1e-6 {
            continue;
        }
        let w_this = vertex_palette_weight(v, chain_pals);
        let w_other = vertex_palette_weight(v, other_toe_pals);
        if w_this > 0.25 * w_tot && w_this >= w_other {
            dominated.push(v);
        }
        if v.joints
            .iter()
            .zip(v.weights.iter())
            .any(|(&ji, &wt)| wt > 0.25 && chain_pals.contains(&ji))
        {
            touches.push(v);
        }
    }
    if !dominated.is_empty() {
        dominated
    } else {
        touches
    }
}

/// Lowest height of `verts` above `deck` along `up` under `pose`.
#[cfg(test)]
pub(super) fn lowest_above_deck(
    rig: &Rig,
    pose: &Pose,
    verts: &[&crate::mesh::Vertex],
    up: Vec3,
    deck: f32,
) -> f32 {
    let pal = rig.palette_of(pose);
    verts
        .iter()
        .map(|v| skin_vertex_rig(rig, &pal, v).dot(up))
        .fold(f32::INFINITY, f32::min)
        - deck
}

/// Evaluate `(target_low, guard_margin)` above `deck` for `pose`: `target_low` is the lowest
/// `dom_verts` height above `deck`; `guard_margin` is the minimum over `dom_verts` (`>= 0`) and
/// `shared_guard_verts` (`>= -shared_slack`) so shared webbing vertices with substantial weight
/// cannot be pushed centimeters through the deck.
#[allow(clippy::too_many_arguments)]
fn eval_toe_contact_and_guard(
    rig: &Rig,
    pose: &Pose,
    dom_verts: &[&crate::mesh::Vertex],
    shared_guard_verts: &[&crate::mesh::Vertex],
    up: Vec3,
    deck: f32,
    shared_slack: f32,
) -> (f32, f32) {
    let pal = rig.palette_of(pose);
    let dom_low = dom_verts
        .iter()
        .map(|v| skin_vertex_rig(rig, &pal, v).dot(up))
        .fold(f32::INFINITY, f32::min)
        - deck;
    let shared_margin = if shared_guard_verts.is_empty() {
        f32::INFINITY
    } else {
        shared_guard_verts
            .iter()
            .map(|v| skin_vertex_rig(rig, &pal, v).dot(up))
            .fold(f32::INFINITY, f32::min)
            - (deck - shared_slack)
    };
    (dom_low, dom_low.min(shared_margin))
}

/// Best non-penetrating single-joint angle in `[-max_deg, +max_deg]` about `axis` through `joint`.
/// Returns `Some((angle_rad, target_low_above_deck))` where `guard_margin >= 0.0` (zero
/// penetration on `dom_verts`, and at most `shared_slack` on `shared_guard_verts`): prefers the
/// smallest `|angle|` that brings `dom_verts` down to `deck` (`<= tol`), and if `deck` is
/// unreachable within `±max_deg`, returns the valid angle that minimizes `target_low_above_deck`.
#[allow(clippy::too_many_arguments)]
fn conform_single_joint(
    rig: &Rig,
    pose: &Pose,
    w0: &[Mat4],
    joint: usize,
    axis: Vec3,
    dom_verts: &[&crate::mesh::Vertex],
    shared_guard_verts: &[&crate::mesh::Vertex],
    up: Vec3,
    deck: f32,
    tol: f32,
    shared_slack: f32,
    max_deg: f32,
    step_deg: f32,
    bisect_iters: usize,
) -> Option<(f32, f32)> {
    if dom_verts.is_empty() {
        return None;
    }
    let eval = |ang: f32| -> (f32, f32) {
        let mut p = pose.clone();
        if ang.abs() > 0.0 {
            rotate_world(&mut p, &w0[joint], joint, Quat::from_axis_angle(axis, ang));
        }
        eval_toe_contact_and_guard(rig, &p, dom_verts, shared_guard_verts, up, deck, shared_slack)
    };
    let (low0, guard0) = eval(0.0);
    if guard0 >= 0.0 && low0 <= tol {
        return Some((0.0, low0));
    }

    let n_steps = (max_deg / step_deg).ceil().max(1.0) as i32;
    if guard0 < 0.0 {
        // Starting below guard: find smallest angle that restores `guard >= 0`.
        let mut best: Option<(f32, f32)> = None;
        for sign in [1.0f32, -1.0] {
            let mut prev_a = 0.0f32;
            for k in 1..=n_steps {
                let a = sign * (k as f32 * step_deg).min(max_deg).to_radians();
                let (_, g) = eval(a);
                if g >= 0.0 {
                    let (mut lo, mut hi) = (prev_a, a);
                    for _ in 0..bisect_iters {
                        let mid = 0.5 * (lo + hi);
                        if eval(mid).1 >= 0.0 {
                            hi = mid;
                        } else {
                            lo = mid;
                        }
                    }
                    let (h_hi, g_hi) = eval(hi);
                    if g_hi >= 0.0 && best.is_none_or(|(ba, _)| hi.abs() < ba.abs()) {
                        best = Some((hi, h_hi.max(0.0)));
                    }
                    break;
                }
                prev_a = a;
            }
        }
        return best;
    }

    // Starting above deck (`guard0 >= 0`, `low0 > tol`): stop at first `guard <= 0` crossing and
    // bisect back to the last non-penetrating angle; otherwise return closest valid angle.
    let mut best_touch: Option<(f32, f32)> = None;
    let mut best_close: (f32, f32) = (0.0, low0);
    for sign in [1.0f32, -1.0] {
        let mut prev_a = 0.0f32;
        for k in 1..=n_steps {
            let a = sign * (k as f32 * step_deg).min(max_deg).to_radians();
            let (h, g) = eval(a);
            if g <= 0.0 {
                let (mut lo, mut hi) = (prev_a, a);
                for _ in 0..bisect_iters {
                    let mid = 0.5 * (lo + hi);
                    if eval(mid).1 <= 0.0 {
                        hi = mid;
                    } else {
                        lo = mid;
                    }
                }
                let (h_lo, g_lo) = eval(lo);
                if g_lo >= -1e-6 {
                    let h_clamped = h_lo.max(0.0);
                    if h_clamped <= tol {
                        if best_touch.is_none_or(|(ba, _)| lo.abs() < ba.abs()) {
                            best_touch = Some((lo, h_clamped));
                        }
                    } else if h_clamped < best_close.1 {
                        best_close = (lo, h_clamped);
                    }
                }
                break;
            }
            if h < best_close.1 {
                best_close = (a, h);
            }
            prev_a = a;
        }
    }
    best_touch.or(Some(best_close))
}

/// Solve one toe chain's root joint and last (claw) joint inline within `±MAX_TOE_CONFORM_DEG`
/// without altering foot orientation or knee IK. Uses `dom_verts` (vertices dominated by this toe
/// chain) for contact targeting and non-penetration, plus `shared_guard_verts` (vertices with
/// substantial `> 0.15` weight on this toe) with `shared_slack` so adjacent toes are never pushed
/// through the deck.
///
/// Returns `Vec<(joint_idx, axis, angle_rad)>` to apply in order (root before claw).
#[allow(clippy::too_many_arguments)]
pub(super) fn conform_toe_inline(
    rig: &Rig,
    pose: &Pose,
    foot_node: usize,
    joints: &[usize],
    allow_root: bool,
    dom_verts: &[&crate::mesh::Vertex],
    shared_guard_verts: &[&crate::mesh::Vertex],
    up: Vec3,
    left: Vec3,
    deck: f32,
    tol: f32,
    shared_slack: f32,
) -> Vec<(usize, Vec3, f32)> {
    let Some(&cj) = joints.last() else {
        return Vec::new();
    };
    if dom_verts.is_empty() {
        return Vec::new();
    }
    let (low0, guard0) =
        eval_toe_contact_and_guard(rig, pose, dom_verts, shared_guard_verts, up, deck, shared_slack);
    if guard0 >= 0.0 && low0 <= tol {
        return Vec::new();
    }
    let w0 = rig.world(pose);
    let foot_p = w0[foot_node].w_axis.truncate();
    let claw_axis_at = |w: &[Mat4]| -> Vec3 {
        let cpos = w[cj].w_axis.truncate();
        let ppos = rig.nodes[cj]
            .parent
            .map_or(foot_p, |p| w[p].w_axis.truncate());
        (cpos - ppos).cross(up).normalize_or(left)
    };
    let claw_axis0 = claw_axis_at(&w0);

    // Stage 1: try bending the claw (last segment) alone first (testing the mesh-farthest axis as
    // fallback if a skewed bind claw leaves a significant gap).
    let mut best_claw_axis = claw_axis0;
    let mut single = conform_single_joint(
        rig,
        pose,
        &w0,
        cj,
        claw_axis0,
        dom_verts,
        shared_guard_verts,
        up,
        deck,
        tol,
        shared_slack,
        MAX_TOE_CONFORM_DEG,
        1.0,
        24,
    );
    if single.is_none_or(|(_, h)| h > 20.0 * tol) {
        let pal0_s1 = rig.palette_of(pose);
        let cpos = w0[cj].w_axis.truncate();
        if let Some(far_c) = dom_verts
            .iter()
            .map(|v| skin_vertex_rig(rig, &pal0_s1, v))
            .max_by(|a, b| a.distance_squared(cpos).total_cmp(&b.distance_squared(cpos)))
            && let Some(alt_c) = (far_c - cpos).cross(up).try_normalize()
            && alt_c.dot(claw_axis0).abs() < 0.96
            && let Some((a_alt, h_alt)) = conform_single_joint(
                rig,
                pose,
                &w0,
                cj,
                alt_c,
                dom_verts,
                shared_guard_verts,
                up,
                deck,
                tol,
                shared_slack,
                MAX_TOE_CONFORM_DEG,
                1.0,
                24,
            )
            && single.is_none_or(|(_, h0)| h_alt < h0 - tol)
        {
            best_claw_axis = alt_c;
            single = Some((a_alt, h_alt));
        }
    }
    if let Some((a_c, h_c)) = single
        && h_c <= tol
    {
        return if a_c.abs() > 1e-5 {
            vec![(cj, best_claw_axis, a_c)]
        } else {
            Vec::new()
        };
    }

    if !allow_root || joints.len() < 2 {
        if let Some((a_c, h_c)) = single
            && h_c < low0 - tol * 0.5
            && a_c.abs() > 1e-5
        {
            return vec![(cj, best_claw_axis, a_c)];
        }
        return Vec::new();
    }

    // Stage 2: solve toe root (`rj`) and last segment (`cj`) inline within joint limits.
    // Try the anatomical bone-direction pitch axis first; if a significant gap remains (e.g. a
    // skewed bind toe whose lowest mesh tip sits off the bone axis), also test the axis toward
    // the farthest dominated mesh vertex and keep the better non-penetrating solution.
    let rj = joints[0];
    let rj_pos = w0[rj].w_axis.truncate();
    let toe_vec = w0[cj].w_axis.truncate() - rj_pos;
    let primary_root_axis = toe_vec
        .cross(up)
        .try_normalize()
        .or_else(|| (rj_pos - foot_p).cross(up).try_normalize())
        .unwrap_or(left);

    let pal0 = rig.palette_of(pose);
    let far_vert = dom_verts
        .iter()
        .map(|v| skin_vertex_rig(rig, &pal0, v))
        .max_by(|a, b| {
            a.distance_squared(rj_pos)
                .total_cmp(&b.distance_squared(rj_pos))
        });
    let alt_root_axis = far_vert.and_then(|vp| {
        let ax = (vp - rj_pos).cross(up).try_normalize()?;
        (ax.dot(primary_root_axis).abs() < 0.96).then_some(ax)
    });

    let is_better = |cand: (f32, f32, f32, Vec3), cur: (f32, f32, f32, Vec3)| -> bool {
        let (cr, cc, ch, _) = cand;
        let (br, bc, bh, _) = cur;
        let c_hit = ch <= tol;
        let b_hit = bh <= tol;
        if c_hit && b_hit {
            (cr.abs() + 0.35 * cc.abs()) < (br.abs() + 0.35 * bc.abs())
        } else if c_hit != b_hit {
            c_hit
        } else {
            ch < bh - 1e-6
                || ((ch - bh).abs() <= 1e-6
                    && (cr.abs() + 0.35 * cc.abs()) < (br.abs() + 0.35 * bc.abs()))
        }
    };

    let solve_for_axis =
        |root_axis: Vec3, init_best: (f32, f32, f32, Vec3)| -> (f32, f32, f32, Vec3) {
            let mut best = init_best;
            let eval_root =
                |a_r: f32, claw_step_deg: f32, bisect_iters: usize| -> Option<(f32, f32, f32, Vec3)> {
                    let mut p_r = pose.clone();
                    if a_r.abs() > 0.0 {
                        rotate_world(&mut p_r, &w0[rj], rj, Quat::from_axis_angle(root_axis, a_r));
                    }
                    let w_r = rig.world(&p_r);
                    let c_ax = claw_axis_at(&w_r);
                    let (a_c, h) = conform_single_joint(
                        rig,
                        &p_r,
                        &w_r,
                        cj,
                        c_ax,
                        dom_verts,
                        shared_guard_verts,
                        up,
                        deck,
                        tol,
                        shared_slack,
                        MAX_TOE_CONFORM_DEG,
                        claw_step_deg,
                        bisect_iters,
                    )?;
                    Some((a_r, a_c, h, c_ax))
                };

            let mut best_root_deg = 0.0f32;
            let coarse_steps = (MAX_TOE_CONFORM_DEG / 2.5).round() as i32;
            for k in -coarse_steps..=coarse_steps {
                let deg = (k as f32 * 2.5).clamp(-MAX_TOE_CONFORM_DEG, MAX_TOE_CONFORM_DEG);
                if let Some(cand) = eval_root(deg.to_radians(), 5.0, 14)
                    && is_better(cand, best)
                {
                    best = cand;
                    best_root_deg = deg;
                }
            }
            for (half_win, step, claw_step, bisect) in
                [(2.5f32, 0.5f32, 2.0f32, 18usize), (0.6, 0.1, 1.0, 22)]
            {
                let center = best_root_deg;
                let n = (half_win / step).round() as i32;
                for k in -n..=n {
                    let deg = (center + k as f32 * step)
                        .clamp(-MAX_TOE_CONFORM_DEG, MAX_TOE_CONFORM_DEG);
                    if let Some(cand) = eval_root(deg.to_radians(), claw_step, bisect)
                        && is_better(cand, best)
                    {
                        best = cand;
                        best_root_deg = deg;
                    }
                }
            }
            best
        };

    let init_best: (f32, f32, f32, Vec3) = single.map_or(
        (0.0, 0.0, low0, best_claw_axis),
        |(ac, hc)| (0.0, ac, hc, best_claw_axis),
    );
    let mut chosen_axis = primary_root_axis;
    let mut best = solve_for_axis(primary_root_axis, init_best);
    if best.2 > tol * 20.0
        && let Some(alt_ax) = alt_root_axis
    {
        let cand = solve_for_axis(alt_ax, init_best);
        if is_better(cand, best) {
            best = cand;
            chosen_axis = alt_ax;
        }
    }

    let (best_r, best_c, best_h, best_c_ax) = best;
    if best_h >= low0 - tol * 0.5 {
        return Vec::new();
    }
    let mut ops = Vec::new();
    if best_r.abs() > 1e-5 {
        ops.push((rj, chosen_axis, best_r));
    }
    if best_c.abs() > 1e-5 {
        ops.push((cj, best_c_ax, best_c));
    }
    ops
}

/// Choose a foot's sole normal from its rest-skinned mesh by direct search over all directions.
/// Positions are rig-space rest positions; heights are measured along the candidate normal.
/// Minimizes (a) each toe's lowest point above the foot's lowest point (toes and foot body
/// together, so a heel-down tilt is penalized), (b) each toe's claw tip above that toe's lowest
/// point (talons touch the deck, which rejects upside-down solutions), and (c) a weak pull toward
/// the least-squares fit `n_fit`, with the ankle kept above the sole.
pub(super) fn search_sole_normal(
    foot_pos: Vec3,
    toe_verts: &[Vec<Vec3>],
    tips: &[Vec3],
    heel_verts: &[Vec3],
    claw: Vec3,
    n_fit: Vec3,
) -> Option<(Vec3, SoleSearchStats)> {
    let toes: Vec<(Vec<Vec3>, Vec3)> = toe_verts
        .iter()
        .zip(tips)
        .filter(|(vs, _)| !vs.is_empty())
        .map(|(vs, &tip)| (vs.iter().map(|&v| v - foot_pos).collect(), tip - foot_pos))
        .collect();
    if toes.len() < 3 || n_fit.length_squared() < 0.5 {
        return None;
    }
    let heel: Vec<Vec3> = heel_verts.iter().map(|&v| v - foot_pos).collect();
    let foot_len = toes.iter().map(|(_, t)| t.length()).sum::<f32>() / toes.len() as f32;
    if foot_len <= 1e-6 {
        return None;
    }
    let n_fit = n_fit.normalize();
    // Returns (cost, spread, deck, talon_rms, heel_lowest).
    let eval = |n: Vec3, reg_w: f32| -> (f32, f32, f32, f32, bool) {
        let mut lows = Vec::with_capacity(toes.len());
        let mut talon = 0.0f32;
        for (vs, tip) in &toes {
            let low = vs.iter().map(|v| v.dot(n)).fold(f32::INFINITY, f32::min);
            talon += (tip.dot(n) - low).powi(2);
            lows.push(low);
        }
        let toe_min = lows.iter().copied().fold(f32::INFINITY, f32::min);
        let heel_low = heel.iter().map(|v| v.dot(n)).fold(f32::INFINITY, f32::min);
        let deck = toe_min.min(heel_low);
        let spread_cost: f32 = lows.iter().map(|l| (l - deck).powi(2)).sum();
        let spread = lows.iter().copied().fold(f32::NEG_INFINITY, f32::max) - deck;
        let ankle_h = -deck;
        let min_ankle = 0.05 * foot_len;
        let pen = if ankle_h < min_ankle {
            10.0 * (min_ankle - ankle_h).powi(2)
        } else {
            0.0
        };
        let ang = n.dot(n_fit).clamp(-1.0, 1.0).acos();
        let reg = reg_w * foot_len * foot_len * ang * ang;
        let cost = spread_cost + 0.5 * talon + pen + reg;
        (
            cost,
            spread,
            deck,
            (talon / toes.len() as f32).sqrt(),
            heel_low < toe_min,
        )
    };
    // Global Fibonacci-sphere scan (~3.2 deg spacing) with a weak pull toward the fit to pick the
    // basin, then local tangent-grid refinements; the last ones drop the pull so it cannot tilt
    // the final sole away from the geometric optimum.
    const REG_W: f32 = 0.005;
    let mut best_n = n_fit;
    let mut best_c = eval(n_fit, REG_W).0;
    let samples = 4000usize;
    let golden = std::f32::consts::PI * (3.0 - 5.0f32.sqrt());
    for i in 0..samples {
        let y = 1.0 - 2.0 * (i as f32 + 0.5) / samples as f32;
        let r = (1.0 - y * y).max(0.0).sqrt();
        let th = golden * i as f32;
        let n = Vec3::new(r * th.cos(), y, r * th.sin());
        let c = eval(n, REG_W).0;
        if c < best_c {
            best_c = c;
            best_n = n;
        }
    }
    let passes = [
        (1.2f32, REG_W, false),
        (0.3, REG_W, false),
        (0.3, 0.0, true),
        (0.075, 0.0, false),
        (0.02, 0.0, false),
    ];
    for (step_deg, reg_w, rescore) in passes {
        if rescore {
            best_c = eval(best_n, reg_w).0;
        }
        let center = best_n;
        let t1 = center.any_orthonormal_vector();
        let t2 = center.cross(t1);
        let step = step_deg.to_radians().tan();
        for a in -5i32..=5 {
            for b in -5i32..=5 {
                let n = (center + t1 * (a as f32 * step) + t2 * (b as f32 * step)).normalize();
                let c = eval(n, reg_w).0;
                if c < best_c {
                    best_c = c;
                    best_n = n;
                }
            }
        }
    }
    let (_, fit_spread, _, _, _) = eval(n_fit, 0.0);
    let (_, best_spread, deck, talon_rms, heel_lowest) = eval(best_n, 0.0);
    let stats = SoleSearchStats {
        fit_spread,
        best_spread,
        turn_deg: best_n.dot(n_fit).clamp(-1.0, 1.0).acos().to_degrees(),
        ankle_h: -deck,
        claw_pad: (claw - foot_pos).dot(best_n) - deck,
        talon_rms,
        heel_lowest,
    };
    Some((best_n, stats))
}

/// Rigid two-bone IK of `[root, mid, tip]` toward `target` through [`crate::two_bone_ik::solve`]:
/// bones never stretch and only the root and mid local rotations change. With `pole_dir =
/// Some((dir, blend))` the bend plane turns from its current plane toward `dir` by `blend`
/// (0..1), so the knee does not pop at lift-off or set-down. A chain whose bend plane is
/// degenerate (straight) and has no pole bends its knee toward `lower x fallback_normal`, i.e. it
/// folds about `fallback_normal` (the creature's `left` axis) in the sagittal plane.
///
/// Returns false, leaving the pose unchanged, when the solver refuses the chain (non-uniformly
/// scaled or sheared rotating parent frame, degenerate bone, invalid target). Callers count the
/// refusal and fail the bake; there is no stretching fallback.
pub(super) fn solve_two_bone_ik(
    rig: &Rig,
    pose: &mut Pose,
    chain: [usize; 3],
    target: Vec3,
    fallback_normal: Vec3,
    pole_dir: Option<(Vec3, f32)>,
) -> bool {
    let [a, b, c] = chain;
    let world = rig.world(pose);
    let pos = |w: &[Mat4], i: usize| w[i].w_axis.truncate();
    let (pa, pb, pc) = (pos(&world, a), pos(&world, b), pos(&world, c));
    let (upper, lower) = (pb - pa, pc - pb);
    let (l1, l2) = (upper.length(), lower.length());
    let straight = upper.cross(lower).length() <= 1e-6 * l1 * l2;
    // Keep target strictly inside `( |l1 - l2|, l1 + l2 )` when saturated so `two_bone_ik::solve`
    // never collapses the knee to 180 deg (`height = 0`), which would erase the bend plane on the
    // next pass of an iterative foot solve. Reachable targets pass through untouched.
    let safe_target = if l1 > 1e-6 && l2 > 1e-6 && target.is_finite() {
        let min_d = (l1 - l2).abs() + 1e-4;
        let max_d = (l1 + l2 - 1e-4).max(min_d + 1e-4);
        let d_vec = target - pa;
        let dist = d_vec.length();
        if dist > max_d && dist > 1e-6 {
            pa + d_vec * (max_d / dist)
        } else if dist < min_d && dist > 1e-6 {
            pa + d_vec * (min_d / dist)
        } else {
            target
        }
    } else {
        target
    };
    let pole = match pole_dir {
        Some((dir, blend)) if blend > 1e-4 => Some((dir, blend.min(1.0))),
        _ if straight => lower
            .normalize_or_zero()
            .cross(fallback_normal)
            .try_normalize()
            .map(|d| (d, 1.0)),
        _ => None,
    };
    let orig_a = pose.0[a].r;
    let orig_b = pose.0[b].r;
    if !crate::two_bone_ik::solve(rig, pose, chain, safe_target, pole, 1.0) {
        return false;
    }
    // Re-express the exact rigid two-bone positions solved by `two_bone_ik::solve` with a pure
    // hinge bend at `mid` (`b`) and all bend-plane alignment on `root` (`a`). Keeping the knee
    // twist-free prevents carried child foot orientations (`b_free`) from spinning across
    // multi-pass scratch-leg solves.
    if !straight {
        let post_a = pose.0[a].r;
        let post_b = pose.0[b].r;
        let after = rig.world(pose);
        let (new_upper, new_lower) = (
            pos(&after, b) - pos(&after, a),
            pos(&after, c) - pos(&after, b),
        );
        if let (Some(u0), Some(v0), Some(u1), Some(v1)) = (
            upper.try_normalize(),
            lower.try_normalize(),
            new_upper.try_normalize(),
            new_lower.try_normalize(),
        ) && let (Some(n0), Some(n1)) = (u0.cross(v0).try_normalize(), u1.cross(v1).try_normalize())
        {
            let ang0 = u0.cross(v0).dot(n0).atan2(u0.dot(v0));
            let ang1 = u1.cross(v1).dot(n1).atan2(u1.dot(v1));
            let f0 = Mat3::from_cols(u0, n0, u0.cross(n0));
            let f1 = Mat3::from_cols(u1, n1, u1.cross(n1));
            let q_root = Quat::from_mat3(&orthonormal(f1 * f0.transpose())).normalize();
            if q_root.is_finite() {
                pose.0[a].r = orig_a;
                pose.0[b].r = orig_b;
                rotate_world(pose, &world[b], b, Quat::from_axis_angle(n0, ang1 - ang0));
                rotate_world(pose, &world[a], a, q_root);
                let check = rig.world(pose);
                let tol = 1e-3 * (l1 + l2).max(1e-3);
                if pos(&check, b).distance(pos(&after, b)) > tol
                    || pos(&check, c).distance(pos(&after, c)) > tol
                {
                    pose.0[a].r = post_a;
                    pose.0[b].r = post_b;
                }
            }
        }
    }
    true
}

/// Fit a unit plane normal to `pts` (`len >= 3`), oriented so `normal.dot(up_hint) >= 0`.
/// Uses symmetric 3x3 covariance Jacobi eigen-decomposition to return the smallest-variance eigenvector.
pub(super) fn fit_plane_normal(pts: &[Vec3], up_hint: Vec3) -> Option<Vec3> {
    if pts.len() < 3 {
        return None;
    }
    let mean = pts.iter().copied().fold(Vec3::ZERO, |a, b| a + b) / pts.len() as f32;
    let mut a = [[0.0f64; 3]; 3];
    for &p in pts {
        let d = [
            f64::from(p.x - mean.x),
            f64::from(p.y - mean.y),
            f64::from(p.z - mean.z),
        ];
        for r in 0..3 {
            for c in 0..3 {
                a[r][c] += d[r] * d[c];
            }
        }
    }
    let mut v = [[1.0f64, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    for _ in 0..24 {
        let (mut p_i, mut q_i, mut best) = (0usize, 1usize, a[0][1].abs());
        for (i, j) in [(0, 2), (1, 2)] {
            if a[i][j].abs() > best {
                best = a[i][j].abs();
                p_i = i;
                q_i = j;
            }
        }
        if best < 1e-12 {
            break;
        }
        let tau = (a[q_i][q_i] - a[p_i][p_i]) / (2.0 * a[p_i][q_i]);
        let t = if tau >= 0.0 {
            1.0 / (tau + (1.0 + tau * tau).sqrt())
        } else {
            -1.0 / (-tau + (1.0 + tau * tau).sqrt())
        };
        let c = 1.0 / (1.0 + t * t).sqrt();
        let s = t * c;
        let app = a[p_i][p_i];
        let aqq = a[q_i][q_i];
        let apq = a[p_i][q_i];
        a[p_i][p_i] = app - t * apq;
        a[q_i][q_i] = aqq + t * apq;
        a[p_i][q_i] = 0.0;
        a[q_i][p_i] = 0.0;
        for r in 0..3 {
            if r != p_i && r != q_i {
                let arp = a[r][p_i];
                let arq = a[r][q_i];
                a[r][p_i] = c * arp - s * arq;
                a[p_i][r] = a[r][p_i];
                a[r][q_i] = s * arp + c * arq;
                a[q_i][r] = a[r][q_i];
            }
        }
        for r in 0..3 {
            let vrp = v[r][p_i];
            let vrq = v[r][q_i];
            v[r][p_i] = c * vrp - s * vrq;
            v[r][q_i] = s * vrp + c * vrq;
        }
    }
    let min_col = (0..3)
        .min_by(|&i, &j| a[i][i].total_cmp(&a[j][j]))
        .unwrap_or(0);
    let mut n = Vec3::new(
        v[0][min_col] as f32,
        v[1][min_col] as f32,
        v[2][min_col] as f32,
    )
    .normalize_or_zero();
    if n.length_squared() < 0.5 {
        return None;
    }
    if n.dot(up_hint) < 0.0 {
        n = -n;
    }
    Some(n)
}

/// Iteratively refine a foot's sole-plane normal against each toe's lowest skinned vertex along
/// the current dorsal normal, keeping orientation aligned with `dorsal_hint`.
pub(super) fn fit_sole_normal_iter(
    tip_pts: &[Vec3],
    toe_verts_all: &[Vec<Vec3>],
    dorsal_hint: Vec3,
) -> Option<Vec3> {
    let mut n = fit_plane_normal(tip_pts, dorsal_hint)?;
    if toe_verts_all.iter().filter(|vs| !vs.is_empty()).count() >= 3 {
        for _ in 0..4 {
            let contact_pts: Vec<Vec3> = toe_verts_all
                .iter()
                .zip(tip_pts)
                .map(|(vs, &fallback)| {
                    vs.iter()
                        .copied()
                        .min_by(|a, b| a.dot(n).total_cmp(&b.dot(n)))
                        .unwrap_or(fallback)
                })
                .collect();
            if let Some(n_new) = fit_plane_normal(&contact_pts, dorsal_hint) {
                n = n_new;
            }
        }
    }
    Some(n)
}

/// Skin a single vertex from normalized mesh space into rig space via `rig.palette_of(pose)` + `rig.denormalize`.
pub(super) fn skin_vertex_rig(rig: &Rig, pal: &[Mat4], v: &crate::mesh::Vertex) -> Vec3 {
    let p_norm = Vec3::from(v.position);
    let mut skinned_norm = Vec3::ZERO;
    let mut w_sum = 0.0f32;
    for k in 0..4 {
        let w = v.weights[k];
        if w > 0.0 {
            let ji = (v.joints[k] as usize).min(pal.len().saturating_sub(1));
            skinned_norm += pal[ji].transform_point3(p_norm) * w;
            w_sum += w;
        }
    }
    if w_sum > 1e-5 {
        skinned_norm /= w_sum;
    } else {
        skinned_norm = p_norm;
    }
    rig.denormalize.transform_point3(skinned_norm)
}

impl PerchRigInfo {
    /// Level each planted foot onto the horizontal perch plane (`up`) and lock its IK claw tip on
    /// `self.stance[li]`. A fully weighted foot takes its frozen settled world orientation
    /// (`FootLevelGeom::planted_basis`); `level_weights < 1` blend toward it from the orientation
    /// the leg currently carries. The claw is then placed by one exact solve of the rigid
    /// `[hip, knee, ankle]` chain (see [`Self::place_foot_with_basis`]), so ankle rotations never
    /// shrink segment `l2`, lock the knee, or leave an iteration residual that creeps per frame.
    pub fn level_planted_feet(
        &self,
        rig: &Rig,
        pose: &mut Pose,
        planted: &[bool],
        level_weights: &[f32],
    ) {
        self.level_planted_feet_inner(rig, pose, planted, level_weights, None);
    }

    /// Identical to [`Self::level_planted_feet`], returning per-leg phase diagnostics (blended
    /// pose, ankle target, IK residual, claw position after foot-orientation reset and toe conform).
    pub fn level_planted_feet_traced(
        &self,
        rig: &Rig,
        pose: &mut Pose,
        planted: &[bool],
        level_weights: &[f32],
    ) -> Vec<FootLockPhaseTrace> {
        let mut traces = Vec::with_capacity(self.ik_legs.len());
        self.level_planted_feet_inner(rig, pose, planted, level_weights, Some(&mut traces));
        traces
    }

    fn level_planted_feet_inner(
        &self,
        rig: &Rig,
        pose: &mut Pose,
        planted: &[bool],
        level_weights: &[f32],
        mut traces: Option<&mut Vec<FootLockPhaseTrace>>,
    ) {
        let up = self.map.up;
        // If an external driver (e.g. FlightDriver perch) placed the pelvis higher than the rigid
        // `[hip, knee, ankle]` reach allows once the foot is flat, smoothly lower the body by only
        // the shortfall so both feet stay flush on the perch without locking the knee straight.
        let mut extra_drop = 0.0f32;
        let w_init = rig.world(pose);
        for (li, &leg) in self.ik_legs.iter().enumerate() {
            let is_planted = planted.get(li).copied().unwrap_or(false);
            let lw = level_weights
                .get(li)
                .copied()
                .unwrap_or(if is_planted { 1.0 } else { 0.0 })
                .clamp(0.0, 1.0);
            if !is_planted || lw <= 1e-4 {
                continue;
            }
            if let Some(fl) = self.foot_levels.get(li).and_then(|o| *o)
                && fl.ankle_reach > 1e-4
                && fl.foot_node != leg[0]
                && fl.foot_node != leg[1]
                && fl.foot_node != leg[2]
            {
                let pa = w_init[leg[0]].w_axis.truncate();
                let ankle_spot = self.stance[li] - fl.leveled_foot_offset;
                let d_ank = ankle_spot - pa;
                let horiz_ank = (d_ank - up * d_ank.dot(up)).length();
                let max_dy = ((0.94 * fl.ankle_reach).powi(2) - horiz_ank * horiz_ank)
                    .max(0.0)
                    .sqrt();
                let cur_dy = (pa - ankle_spot).dot(up);
                if cur_dy > max_dy {
                    extra_drop = extra_drop.max((cur_dy - max_dy) * lw);
                }
            }
        }
        if extra_drop > 1e-5 {
            pose.0[self.body_node].t -= self.parent_basis_inv[self.body_node] * (up * extra_drop);
        }

        for (li, &leg) in self.ik_legs.iter().enumerate() {
            let is_planted = planted.get(li).copied().unwrap_or(false);
            let lw = level_weights
                .get(li)
                .copied()
                .unwrap_or(if is_planted { 1.0 } else { 0.0 })
                .clamp(0.0, 1.0);
            let foot_idx = self
                .foot_levels
                .get(li)
                .and_then(|o| *o)
                .map_or(leg[2], |fl| fl.foot_node);
            let mut tr = traces.as_ref().map(|_| FootLockPhaseTrace {
                leg: li,
                planted: is_planted,
                level_weight: lw,
                extra_body_drop_rig: extra_drop,
                blended_hip_rig: w_init[leg[0]].w_axis.truncate().to_array(),
                blended_knee_rig: w_init[leg[1]].w_axis.truncate().to_array(),
                blended_ankle_rig: w_init[foot_idx].w_axis.truncate().to_array(),
                blended_claw_rig: w_init[leg[2]].w_axis.truncate().to_array(),
                claw_target_rig: self.stance[li].to_array(),
                ..FootLockPhaseTrace::default()
            });
            if !is_planted {
                if let (Some(list), Some(tr)) = (traces.as_deref_mut(), tr) {
                    list.push(tr);
                }
                continue;
            }
            let Some(fl) = self
                .foot_levels
                .get(li)
                .and_then(|o| *o)
                .filter(|_| lw > 1e-4)
            else {
                let ref_before = self.ik_refusals.get();
                self.leg_ik(rig, pose, leg, self.stance[li], None);
                if let (Some(list), Some(mut tr)) = (traces.as_deref_mut(), tr) {
                    let w_after = rig.world(pose);
                    let claw = w_after[leg[2]].w_axis.truncate();
                    tr.ankle_target_rig = self.stance[li].to_array();
                    tr.ankle_after_ik_rig = claw.to_array();
                    tr.ik_residual_rig = claw.distance(self.stance[li]);
                    tr.ik_refused = self.ik_refusals.get() > ref_before;
                    tr.claw_before_reset_rig = claw.to_array();
                    tr.claw_after_reset_rig = claw.to_array();
                    tr.claw_after_toe_conform_rig = claw.to_array();
                    tr.claw_error_after_reset_rig = tr.ik_residual_rig;
                    tr.claw_error_after_toe_conform_rig = tr.ik_residual_rig;
                    list.push(tr);
                }
                continue;
            };
            self.apply_toe_conform(pose, li, lw);
            let w0 = rig.world(pose);
            let b_free = orthonormal(Mat3::from_mat4(w0[fl.foot_node]));
            let b_target = blend_basis(b_free, self.full_planted_basis(&w0, &fl), lw);
            let pole = self.knee_poles.get(li).map(|&p| (p, lw));
            self.place_foot_with_basis_traced(
                rig,
                pose,
                leg,
                &fl,
                self.stance[li],
                b_target,
                pole,
                tr.as_mut(),
            );
            if let (Some(list), Some(mut tr)) = (traces.as_deref_mut(), tr) {
                let w_end = rig.world(pose);
                let claw_end = w_end[leg[2]].w_axis.truncate();
                tr.claw_after_toe_conform_rig = claw_end.to_array();
                tr.claw_error_after_toe_conform_rig = claw_end.distance(self.stance[li]);
                list.push(tr);
            }
        }
    }

    /// Restore leg `li`'s planted toe joints to their settled/conformed rotations: slerp every toe
    /// joint on leg `li` toward its settled target (including [`PerchRigInfo::toe_conform`]) by
    /// `w` (exact at `w = 1`), so external drivers that bend intermediate toe joints cannot alter
    /// the ankle-to-claw offset or flip the planted foot.
    pub(super) fn apply_toe_conform(&self, pose: &mut Pose, li: usize, w: f32) {
        if w <= 1e-4 {
            return;
        }
        let w = w.min(1.0);
        if let Some((_, tlist)) = self.toes.get(li) {
            for t in tlist {
                for &j in &t.joints {
                    if let Some(settled_trs) = self.settled_pose.0.get(j) {
                        let p = &mut pose.0[j];
                        p.r = p.r.slerp(settled_trs.r, w).normalize();
                    }
                }
            }
        }
        for &(j, target) in self.toe_conform.get(li).map_or(&[][..], |c| c.as_slice()) {
            let p = &mut pose.0[j];
            p.r = p.r.slerp(target, w).normalize();
        }
    }

    /// World basis a fully planted foot takes: the frozen settled orientation when known, else its
    /// current orientation leveled by the shortest arc and turned to face forward.
    pub(super) fn full_planted_basis(&self, world: &[Mat4], fl: &FootLevelGeom) -> Mat3 {
        if let Some(b) = fl.planted_basis {
            return b;
        }
        let b = orthonormal(Mat3::from_mat4(world[fl.foot_node]));
        level_face_forward(
            b,
            fl.sole_normal_local,
            fl.toe_dir_local,
            self.map.up,
            self.map.forward,
            self.left,
        )
    }

    /// Put `leg`'s IK claw exactly on `claw_target` with `fl.foot_node` at world basis `b_target`.
    /// When the foot node lies strictly inside the chain, the claw offset is fixed by `b_target`
    /// alone, so one analytic two-bone solve of the rigid `[hip, knee, ankle]` chain is exact: no
    /// iteration residual that would make a planted claw creep from frame to frame.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn place_foot_with_basis(
        &self,
        rig: &Rig,
        pose: &mut Pose,
        leg: [usize; 3],
        fl: &FootLevelGeom,
        claw_target: Vec3,
        b_target: Mat3,
        pole: Option<(Vec3, f32)>,
    ) {
        self.place_foot_with_basis_traced(rig, pose, leg, fl, claw_target, b_target, pole, None);
    }

    #[allow(clippy::too_many_arguments)]
    fn place_foot_with_basis_traced(
        &self,
        rig: &Rig,
        pose: &mut Pose,
        leg: [usize; 3],
        fl: &FootLevelGeom,
        claw_target: Vec3,
        b_target: Mat3,
        pole: Option<(Vec3, f32)>,
        mut trace: Option<&mut FootLockPhaseTrace>,
    ) {
        let foot = fl.foot_node;
        let ref_before = self.ik_refusals.get();
        let (ankle_target, target_node) = if foot != leg[0] && foot != leg[1] && foot != leg[2] {
            let w = rig.world(pose);
            set_world_basis(pose, &w, foot, b_target);
            let w = rig.world(pose);
            let foot_off = w[leg[2]].w_axis.truncate() - w[foot].w_axis.truncate();
            let ankle_target = claw_target - foot_off;
            if let Some(tr) = trace.as_deref_mut() {
                let pa = w[leg[0]].w_axis.truncate();
                let pb = w[leg[1]].w_axis.truncate();
                let pf = w[foot].w_axis.truncate();
                tr.foot_offset_rig = foot_off.to_array();
                tr.ankle_target_rig = ankle_target.to_array();
                tr.hip_to_ankle_target_rig = pa.distance(ankle_target);
                tr.chain_reach_rig = pa.distance(pb) + pb.distance(pf);
            }
            self.leg_ik(rig, pose, [leg[0], leg[1], foot], ankle_target, pole);
            (ankle_target, foot)
        } else {
            if let Some(tr) = trace.as_deref_mut() {
                let w = rig.world(pose);
                let pa = w[leg[0]].w_axis.truncate();
                let pb = w[leg[1]].w_axis.truncate();
                let pc = w[leg[2]].w_axis.truncate();
                tr.ankle_target_rig = claw_target.to_array();
                tr.hip_to_ankle_target_rig = pa.distance(claw_target);
                tr.chain_reach_rig = pa.distance(pb) + pb.distance(pc);
            }
            self.leg_ik(rig, pose, leg, claw_target, pole);
            (claw_target, leg[2])
        };
        let w = rig.world(pose);
        if let Some(tr) = trace.as_deref_mut() {
            let end_pos = w[target_node].w_axis.truncate();
            tr.ankle_after_ik_rig = end_pos.to_array();
            tr.ik_residual_rig = end_pos.distance(ankle_target);
            tr.ik_refused = self.ik_refusals.get() > ref_before;
            tr.claw_before_reset_rig = w[leg[2]].w_axis.truncate().to_array();
        }
        set_world_basis(pose, &w, foot, b_target);
        if let Some(tr) = trace {
            let w_after = rig.world(pose);
            let claw_after = w_after[leg[2]].w_axis.truncate();
            tr.claw_after_reset_rig = claw_after.to_array();
            tr.claw_error_after_reset_rig = claw_after.distance(claw_target);
        }
    }

    /// Position the body vertically (with crouch) and laterally (`body_shift_world`), then solve
    /// exact two-bone IK and ankle sole-plane leveling for every planted foot so planted foot world
    /// velocity stays < 0.005 m/s and claws sit flat on the perch deck.
    pub(super) fn apply_stance_ik(
        &self,
        rig: &Rig,
        pose: &mut Pose,
        crouch: f32,
        body_shift_world: Vec3,
        planted: &[bool],
    ) {
        self.apply_stance_ik_with_release(rig, pose, crouch, body_shift_world, planted, 0.0);
    }

    /// Keep some of the airborne left leg's height constraint during lift and return, without
    /// planting that foot or changing the right foot's anchor.
    pub(super) fn apply_stance_ik_with_release(
        &self,
        rig: &Rig,
        pose: &mut Pose,
        crouch: f32,
        body_shift_world: Vec3,
        planted: &[bool],
        left_support: f32,
    ) {
        if self.ik_legs.is_empty() {
            return;
        }
        let up = self.map.up;
        // Apply horizontal shift first so vertical hip cap accounts for the shifted horizontal offset.
        let horiz_shift = body_shift_world - up * body_shift_world.dot(up);
        if horiz_shift.length_squared() > 1e-12 {
            pose.0[self.body_node].t += self.parent_basis_inv[self.body_node] * horiz_shift;
        }

        let world = rig.world(pose);
        let pos = |w: &[Mat4], i: usize| w[i].w_axis.truncate();
        let mut vshift = f32::INFINITY;
        let mut released_left_shift = None;
        for (li, &[a, _, _]) in self.ik_legs.iter().enumerate() {
            let is_planted = planted.get(li).copied().unwrap_or(false);
            if !(is_planted || li == 0 && left_support > 0.0) {
                continue;
            }
            let pa = pos(&world, a);
            let reach = self.leg_reaches[li];
            let stand_r = self.stand_height_ratios.get(li).copied().unwrap_or(0.85);
            let mut want = (stand_r - 0.35 * crouch.clamp(0.0, 1.0)).max(0.28) * reach;
            let spot = self.stance[li];
            let dvec = spot - pa;
            let horiz = (dvec - up * dvec.dot(up)).length();
            let max_h = ((0.94 * reach).powi(2) - horiz * horiz).max(0.0).sqrt();
            want = want.min(max_h.max(0.28 * reach));
            if let Some(fl) = self.foot_levels.get(li).and_then(|o| *o)
                && fl.ankle_reach > 1e-4
            {
                let ankle_spot = spot - fl.leveled_foot_offset;
                let d_ank = ankle_spot - pa;
                let horiz_ank = (d_ank - up * d_ank.dot(up)).length();
                let max_ank_dy = ((0.93 * fl.ankle_reach).powi(2) - horiz_ank * horiz_ank)
                    .max(0.0)
                    .sqrt();
                let ankle_h = (-fl.leveled_foot_offset).dot(up);
                want = want.min((ankle_h + max_ank_dy).max(0.28 * reach));
            }
            let cur_h = pa.dot(up) - self.ground_y;
            let shift = (want - cur_h).clamp(-reach, reach);
            if is_planted {
                vshift = vshift.min(shift);
            } else {
                released_left_shift = Some(shift);
            }
        }
        if vshift.is_finite() {
            if let Some(shift) = released_left_shift {
                vshift += (shift - vshift).min(0.0) * left_support;
            }
            pose.0[self.body_node].t +=
                self.parent_basis_inv[self.body_node] * (up * (vshift + body_shift_world.dot(up)));
        }

        self.level_planted_feet(rig, pose, planted, &[1.0, 1.0]);
    }
}

/// Measure world-space skinned-mesh foot contact against a `Y = 0` perch surface for both feet.
/// Returns `[left, right]` with lowest skinned vertex Y, gap, penetration, per-toe lowest Y, and
/// IK claw bone world coordinates.
pub fn measure_foot_mesh_contact(
    rig: &Rig,
    mesh: &crate::mesh::Mesh,
    info: &PerchRigInfo,
    pose: &Pose,
    model: Mat4,
) -> [FootContactSample; 2] {
    let pal = rig.palette_of(pose);
    let world = rig.world(pose);
    let mut node_to_pal: BTreeMap<usize, u16> = BTreeMap::new();
    for (bi, &(ni, _)) in rig.bindings.iter().enumerate() {
        node_to_pal.insert(ni, (bi + 1) as u16);
    }

    let mut out = [FootContactSample::default(), FootContactSample::default()];
    for (li, sample) in out.iter_mut().enumerate() {
        if let Some(&[_, _, c]) = info.ik_legs.get(li) {
            sample.claw_bone_world_m = model
                .transform_point3(world[c].w_axis.truncate())
                .to_array();
        }
        let mut foot_pals: Vec<u16> = Vec::new();
        if let Some(fl) = info.foot_levels.get(li).and_then(|o| *o)
            && let Some(&pid) = node_to_pal.get(&fl.foot_node)
        {
            foot_pals.push(pid);
        }
        let mut toe_pals: Vec<Vec<u16>> = Vec::new();
        if let Some((_, tlist)) = info.toes.get(li) {
            for toe in tlist {
                let mut tp = Vec::new();
                for &tj in &toe.joints {
                    if let Some(&pid) = node_to_pal.get(&tj) {
                        foot_pals.push(pid);
                        tp.push(pid);
                    }
                }
                toe_pals.push(tp);
            }
        }
        let mut min_y = f32::INFINITY;
        let mut toe_min = vec![f32::INFINITY; toe_pals.len()];
        if !foot_pals.is_empty() {
            for part in &mesh.parts {
                for v in &part.vertices {
                    let touches_foot = v
                        .joints
                        .iter()
                        .zip(v.weights.iter())
                        .any(|(&ji, &wt)| wt > 0.25 && foot_pals.contains(&ji));
                    if !touches_foot {
                        continue;
                    }
                    let wp = model.transform_point3(skin_vertex_rig(rig, &pal, v));
                    min_y = min_y.min(wp.y);
                    for (ti, tp) in toe_pals.iter().enumerate() {
                        let touches_toe = v
                            .joints
                            .iter()
                            .zip(v.weights.iter())
                            .any(|(&ji, &wt)| wt > 0.25 && tp.contains(&ji));
                        if touches_toe {
                            toe_min[ti] = toe_min[ti].min(wp.y);
                        }
                    }
                }
            }
        }
        if !min_y.is_finite() {
            min_y = sample.claw_bone_world_m[1];
        }
        sample.min_mesh_y_m = min_y;
        sample.gap_m = min_y.max(0.0);
        sample.penetration_m = (-min_y).max(0.0);
        sample.toe_min_y_m = toe_min.into_iter().filter(|y| y.is_finite()).collect();
        sample.toe_spread_m = if sample.toe_min_y_m.len() >= 2 {
            let lo = sample
                .toe_min_y_m
                .iter()
                .copied()
                .fold(f32::INFINITY, f32::min);
            let hi = sample
                .toe_min_y_m
                .iter()
                .copied()
                .fold(f32::NEG_INFINITY, f32::max);
            hi - lo
        } else {
            0.0
        };
        sample.front_toe_forward_dot = if let Some(fl) = info.foot_levels.get(li).and_then(|o| *o) {
            let fwd_w = model.transform_vector3(info.map.forward);
            let fwd_h = Vec3::new(fwd_w.x, 0.0, fwd_w.z).normalize_or_zero();
            let foot_w = model.transform_point3(world[fl.foot_node].w_axis.truncate());
            let tip_w = info
                .toes
                .get(li)
                .filter(|(_, tlist)| !tlist.is_empty())
                .map(|(_, tlist)| {
                    let sum = tlist
                        .iter()
                        .filter_map(|t| t.joints.last())
                        .fold(Vec3::ZERO, |acc, &tj| {
                            acc + model.transform_point3(world[tj].w_axis.truncate())
                        });
                    let n = tlist.iter().filter(|t| !t.joints.is_empty()).count().max(1) as f32;
                    sum / n
                })
                .or_else(|| {
                    info.ik_legs
                        .get(li)
                        .filter(|&&[_, _, c]| c != fl.foot_node)
                        .map(|&[_, _, c]| model.transform_point3(world[c].w_axis.truncate()))
                });
            if let Some(tw) = tip_w {
                let d = tw - foot_w;
                let dir_h = Vec3::new(d.x, 0.0, d.z).normalize_or_zero();
                if fwd_h.length_squared() > 0.5 && dir_h.length_squared() > 0.5 {
                    dir_h.dot(fwd_h)
                } else {
                    1.0
                }
            } else {
                1.0
            }
        } else {
            1.0
        };
    }
    out
}

#[derive(Debug)]
struct SolePoint {
    /// Full skin weights, with positions premultiplied by the inverse-bind matrices.
    bindings: Vec<(Option<usize>, Vec3, f32)>,
}

impl SolePoint {
    fn position(&self, world: &[Mat4]) -> Vec3 {
        let (p, w) = self
            .bindings
            .iter()
            .fold((Vec3::ZERO, 0.0), |(v, w), &(node, p, weight)| {
                (
                    v + node.map_or(p, |n| world[n].transform_point3(p)) * weight,
                    w + weight,
                )
            });
        p / w
    }
}

#[derive(Debug)]
pub(crate) struct SupportFoot {
    chain: [usize; 3],
    ankle_xz: Vec3,
    sole: Vec<SolePoint>,
    contact: Option<usize>,
}

impl SupportFoot {
    pub(crate) fn new(rig: &Rig, mesh: Option<&Mesh>, leg: &[usize], up: Vec3) -> Result<Self> {
        ensure!(leg.len() >= 3, "perch action requires a mapped support leg");
        // Branched feet use the ankle rather than just one mapped toe/claw.
        let end = (2..leg.len())
            .rev()
            .find(|&i| {
                rig.nodes
                    .iter()
                    .filter(|n| n.parent == Some(leg[i]))
                    .take(2)
                    .count()
                    == 2
            })
            .unwrap_or(leg.len() - 1);
        let rest = rig.world(&rig.rest_pose());
        let pos = |i: usize| rest[i].w_axis.truncate();
        let ankle = leg[end];
        let axis = (pos(ankle) - pos(leg[0])).normalize_or_zero();
        let off = |i: usize| (pos(i) - pos(leg[0])).cross(axis).length_squared();
        let knee = *leg[1..end]
            .iter()
            .max_by(|&&a, &&b| off(a).total_cmp(&off(b)))
            .unwrap();
        let mut foot = vec![false; rig.nodes.len()];
        for &i in &rig.order {
            foot[i] = i == ankle || rig.nodes[i].parent.is_some_and(|p| foot[p]);
        }
        let sole: Vec<_> = mesh
            .into_iter()
            .flat_map(|m| &m.parts)
            .flat_map(|p| &p.vertices)
            .filter_map(|v| {
                let source = rig.denormalize.transform_point3(Vec3::from(v.position));
                let mut foot_weight = 0.0;
                let mut sum = 0.0;
                let bindings = v
                    .joints
                    .iter()
                    .zip(&v.weights)
                    .filter_map(|(&joint, &weight)| {
                        if weight <= 0.0 {
                            return None;
                        }
                        sum += weight;
                        let binding = usize::from(joint)
                            .checked_sub(1)
                            .and_then(|j| rig.bindings.get(j));
                        if let Some(&(node, inverse_bind)) = binding {
                            if foot[node] {
                                foot_weight += weight;
                            }
                            Some((Some(node), inverse_bind.transform_point3(source), weight))
                        } else {
                            Some((None, source, weight))
                        }
                    })
                    .collect();
                (foot_weight > 0.25 * sum).then_some(SolePoint { bindings })
            })
            .collect();
        ensure!(
            mesh.is_none() || !sole.is_empty(),
            "no skinned support-sole vertices for perch action"
        );
        let ankle_xz = pos(ankle) - up * pos(ankle).dot(up);
        let contact = sole
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| {
                a.position(&rest)
                    .dot(up)
                    .total_cmp(&b.position(&rest).dot(up))
            })
            .map(|(i, _)| i);
        Ok(Self {
            chain: [leg[0], knee, ankle],
            ankle_xz,
            sole,
            contact,
        })
    }

    fn height(&self, world: &[Mat4], up: Vec3) -> f32 {
        self.sole
            .iter()
            .map(|p| p.position(world).dot(up))
            .min_by(f32::total_cmp)
            .unwrap_or_else(|| world[self.chain[2]].w_axis.truncate().dot(up))
    }

    pub(crate) fn lock(
        &self,
        rig: &Rig,
        pose: &mut Pose,
        up: Vec3,
        ground: f32,
        support: Option<Vec3>,
        weight: f32,
    ) {
        let [_, _, ankle] = self.chain;
        let world = rig.world(pose);
        let pos = world[ankle].w_axis.truncate();
        let flat = |p: Vec3| p - up * p.dot(up);
        // A fixed material vertex supplies the horizontal lock on a narrow cap. The lowest
        // point of the full patch (which can change with toe curl) supplies its height.
        let lock_point = |world: &[Mat4]| {
            if let Some(i) = self.contact.filter(|_| support.is_some()) {
                self.sole[i].position(world)
            } else {
                world[ankle].w_axis.truncate()
            }
        };
        let initial_xz = flat(lock_point(&world));
        let xz = initial_xz.lerp(support.map_or(self.ankle_xz, flat), weight);
        let initial_height = self.height(&world, up);
        let height = initial_height + weight * (ground - initial_height);
        let target = pos + (xz - initial_xz) + up * (height - initial_height);
        let orientation = world[ankle].to_scale_rotation_translation().1;
        // The leg solver clamps to reach; do not move the body to close any sole residual.
        if crate::two_bone_ik::solve(rig, pose, self.chain, target, None, 1.0) {
            let solved = rig.world(pose)[ankle].to_scale_rotation_translation().1;
            pose.0[ankle].r = (pose.0[ankle].r * solved.inverse() * orientation).normalize();
        }
    }
}
