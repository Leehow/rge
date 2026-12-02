use super::clip::{
    CLIP_SCHEMA, MarkerKind, NamedTrack, PerchActClip, PerchActKind, PhaseMarker, PlantedWindow,
    ScratchAnatomy, ScratchEffector,
};
use super::contact::{
    FootLevelGeom, ToeGeom, blend_basis, conform_toe_inline, fit_plane_normal, fit_sole_normal_iter,
    level_face_forward, orthonormal, rotate_world, rotation_arc_with_fallback, search_sole_normal,
    set_world_basis, skin_vertex_rig, solve_two_bone_ik, toe_dominated_verts,
};
use crate::animation::{Interpolation, Pose, Property, Rig};
use crate::skeleton::Resolved;
use anyhow::{Result, ensure};
use glam::{Mat3, Mat4, Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::collections::BTreeMap;

/// Tunable authoring parameters for baking the 4 perch act clips.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PerchActConfig {
    pub sample_hz: f32,
    /// Settled perch body pitch above horizontal (degrees), matching castle-dragon perch.
    pub perch_body_pitch_deg: f32,
    pub perch_neck_s: f32,
    pub perch_tail_droop_deg: f32,
    pub crouch_duration_s: f32,
    pub crouch_depth: f32,
    pub look_duration_s: f32,
    pub scratch_duration_s: f32,
    pub scratch_stroke_hz: f32,
    pub scratch_strokes: usize,
    /// Opt-in larger rake and scratch-side head press for the slower contact beat.
    pub scratch_deliberate: bool,
    /// Opt-in profile delivery scratch (Round 7): near-side wing tucked tight behind the shoulder,
    /// head turned to profile toward the camera side, far hind leg extending in front of the body
    /// for 3 countable strokes at 2.25 Hz.
    pub scratch_profile: bool,
    pub shake_duration_s: f32,
    pub shake_hz: f32,
    pub shake_cycles: f32,
}

impl Default for PerchActConfig {
    fn default() -> Self {
        Self {
            sample_hz: 60.0,
            perch_body_pitch_deg: 22.0,
            perch_neck_s: 0.6,
            perch_tail_droop_deg: 55.0,
            crouch_duration_s: 3.0,
            crouch_depth: 0.42,
            look_duration_s: 5.2,
            scratch_duration_s: 4.4,
            // Four strokes at 4.05 Hz finish in 0.988 s (coordinator: 3–4 scratches inside 1 s).
            scratch_stroke_hz: 4.05,
            scratch_strokes: 4,
            scratch_deliberate: false,
            scratch_profile: false,
            shake_duration_s: 2.0,
            shake_hz: 4.5,
            shake_cycles: 3.75,
        }
    }
}

impl PerchActConfig {
    /// Three legible strokes at natural speed, without changing the default perch bake.
    pub fn deliberate_scratch() -> Self {
        Self {
            scratch_duration_s: 4.67,
            scratch_stroke_hz: 2.4,
            scratch_strokes: 3,
            scratch_deliberate: true,
            ..Self::default()
        }
    }

    /// Profile head-scratch for telephoto tower-top perch delivery (Round 7): near-side wing
    /// folded tight behind the shoulder, head in profile toward the camera side, far hind leg
    /// scratching out in front of the body at 2.25 Hz for 3 strokes inside a 3.90 s window.
    pub fn profile_scratch_r7() -> Self {
        Self {
            perch_body_pitch_deg: 24.0,
            scratch_duration_s: 4.05,
            scratch_stroke_hz: 2.25,
            scratch_strokes: 3,
            scratch_deliberate: true,
            scratch_profile: true,
            ..Self::default()
        }
    }
}

/// Precomputed rig geometry used for settled perch posing, IK, anatomy selection, and linting.
#[derive(Clone, Debug)]
pub struct PerchRigInfo {
    pub map: Resolved,
    pub left: Vec3,
    pub rest_world: Vec<Mat4>,
    pub rest_rot: Vec<Quat>,
    pub parent_basis_inv: Vec<Mat3>,
    pub body_node: usize,
    pub wings: Vec<WingGeom>,
    pub planform: Vec<(usize, Quat)>,
    pub ik_legs: Vec<[usize; 3]>,
    pub leg_reaches: Vec<f32>,
    /// Safe standing hip-height fraction of `leg_reaches[li]` (`<= 0.85`), reduced automatically when
    /// leveling a hanging bind foot shortens the ankle chain reach relative to rest-pose claw reach.
    pub stand_height_ratios: Vec<f32>,
    pub toes: Vec<(usize, Vec<ToeGeom>)>,
    /// Optional ankle sole-plane leveling info per leg (from mesh claw tips when available, else toe tip joints).
    pub foot_levels: Vec<Option<FootLevelGeom>>,
    /// Lower-jaw node (`map.jaw` if mapped, else auto-detected child of `head` positioned below and forward).
    pub jaw_node: Option<usize>,
    pub eyelid_nodes: Vec<usize>,
    pub wingspan: f32,
    pub body_len: f32,
    pub head_radius: f32,
    pub ground_y: f32,
    /// Distance in rig units from `ground_y` (claw bone plane) down to the lowest skinned foot/claw vertex
    /// in the leveled settled perch pose (`0.0` when analyzed without mesh vertices).
    pub sole_pad_rig: f32,
    pub stance: Vec<Vec3>,
    /// Per-leg knee pole (settled `knee - hip`, rig space) for planted legs with a leveled foot, so
    /// the planted leg pose does not depend on the configuration the solve starts from (the
    /// flight driver's legs and a clip's rest legs then reach the same knee plane). Empty until
    /// the settled pose is solved.
    pub knee_poles: Vec<Vec3>,
    /// Per-leg `(toe_joint, local_rotation)` targets that curl each planted claw onto its foot's
    /// lowest point (mesh only). A claw joint is preferred; a whole toe is bent at its root only when
    /// that toe does not carry the IK claw, so neither the IK claw nor the ankle moves. Applied as a
    /// slerp toward the target by the level weight (idempotent at full weight).
    pub toe_conform: Vec<Vec<(usize, Quat)>>,
    pub settled_pose: Pose,
    pub settled_pelvis: Vec3,
    /// Whether this rig info was analyzed for the Round-7 profile head-scratch landmark frame.
    pub scratch_profile: bool,
    /// Two-bone solves the rigid solver refused since the last [`Self::take_ik_refusals`]
    /// (unsupported parent frame or degenerate chain). A refused solve leaves the pose untouched;
    /// analysis and baking fail instead of stretching a limb.
    pub(super) ik_refusals: Cell<usize>,
}

#[derive(Clone, Debug)]
pub struct WingGeom {
    pub arm: Vec<usize>,
    pub fingers: Vec<Vec<usize>>,
    pub lift_axis: Vec3,
    pub sweep_axis: Vec3,
    pub finger_close: Vec<Quat>,
}

/// Quintic smoothstep (C2 continuous, zero velocity and acceleration at ends).
fn smootherstep(u: f32, a: f32, b: f32) -> f32 {
    let x = ((u - a) / (b - a).max(1e-6)).clamp(0.0, 1.0);
    x * x * x * (x * (x * 6.0 - 15.0) + 10.0)
}

fn rotate_rest(rest_rot: &[Quat], pose: &mut Pose, node: usize, q: Quat) {
    let r = rest_rot[node];
    let p = &mut pose.0[node];
    p.r = (p.r * (r.inverse() * q * r)).normalize();
}

/// A scratch trajectory should round off before the leg locks straight, not hit the
/// generic IK solver's hard stop. Use the current segment lengths (the toes may be
/// curled) for the bend reserve and the rest reach to bound overall extension.
pub(super) fn soften_scratch_reach(hip: Vec3, target: Vec3, l1: f32, l2: f32, rest_reach: f32) -> Vec3 {
    let delta = target - hip;
    let dist = delta.length();
    let max_knee_angle = 168.0_f32.to_radians();
    let bend_reach = (l1 * l1 + l2 * l2 - 2.0 * l1 * l2 * max_knee_angle.cos()).sqrt();
    let cap = bend_reach.min(0.995 * rest_reach);
    let half_width = 0.02 * rest_reach;
    let start = cap - half_width;
    if dist <= start || dist <= 1e-6 || half_width <= 1e-6 {
        return target;
    }
    // Integral of 1 - smoothstep: unit slope at start and zero slope at the cap,
    // with no acceleration discontinuity when entering or leaving the transition.
    let u = ((dist - start) / (2.0 * half_width)).min(1.0);
    let eased = start + 2.0 * half_width * (u - u.powi(3) + 0.5 * u.powi(4));
    hip + delta * (eased / dist)
}

impl PerchRigInfo {
    /// Analyze `rig` + `map` and compute the settled perch baseline pose (without mesh vertices).
    pub fn analyze(rig: &Rig, map: Resolved, cfg: &PerchActConfig) -> Result<Self> {
        Self::analyze_with_mesh(rig, None, map, cfg)
    }

    /// Analyze `rig` + optional `mesh` + `map` and compute the settled perch baseline pose.
    /// When `mesh` is supplied, planted foot sole planes are fit to actual skinned talon tips and
    /// `sole_pad_rig` records the exact claw thickness below `ground_y`.
    pub fn analyze_with_mesh(
        rig: &Rig,
        mesh: Option<&crate::mesh::Mesh>,
        map: Resolved,
        cfg: &PerchActConfig,
    ) -> Result<Self> {
        let rest_world = rig.world(&rig.rest_pose());
        let rest_rot: Vec<Quat> = rest_world
            .iter()
            .map(|m| Quat::from_mat3(&orthonormal(Mat3::from_mat4(*m))))
            .collect();
        let parent_basis_inv: Vec<Mat3> = rig
            .nodes
            .iter()
            .map(|n| {
                n.parent
                    .map_or(Mat3::IDENTITY, |p| Mat3::from_mat4(rest_world[p]).inverse())
            })
            .collect();
        let pos = |i: usize| rest_world[i].w_axis.truncate();
        let up = map.up;
        let fwd = map.forward;
        let left = up.cross(fwd).normalize();
        let flat = |v: Vec3| v - up * v.dot(up);
        let body_node = map.root.unwrap_or(map.pelvis);

        // Wings + mirrored planform (matching FlightDriver::new).
        let mut wings = Vec::new();
        for (arm, fingers) in map.wings.iter().flatten() {
            ensure!(!arm.is_empty(), "wing without arm joints");
            let tip = if fingers.is_empty() {
                pos(*arm.last().unwrap())
            } else {
                fingers
                    .iter()
                    .filter_map(|f| f.last())
                    .map(|&i| pos(i))
                    .fold(Vec3::ZERO, |a, b| a + b)
                    / fingers.len().max(1) as f32
            };
            let out = flat(tip - pos(arm[0])).normalize_or_zero();
            ensure!(out.length_squared() > 0.5, "wing has no horizontal span");
            let lift_axis = out.cross(up).normalize();
            let sweep_axis = if up.cross(out).dot(-fwd) >= 0.0 {
                up
            } else {
                -up
            };
            let dirs: Vec<Vec3> = fingers
                .iter()
                .map(|f| (pos(*f.last().unwrap()) - pos(f[0])).normalize_or_zero())
                .collect();
            let mean = dirs
                .iter()
                .fold(Vec3::ZERO, |a, b| a + *b)
                .normalize_or_zero();
            let finger_close = dirs
                .iter()
                .map(|d| {
                    if d.length_squared() > 0.5 && mean.length_squared() > 0.5 {
                        Quat::from_rotation_arc(*d, mean)
                    } else {
                        Quat::IDENTITY
                    }
                })
                .collect();
            wings.push(WingGeom {
                arm: arm.clone(),
                fingers: fingers.clone(),
                lift_axis,
                sweep_axis,
                finger_close,
            });
        }

        // Mirrored planform correction.
        let mut planform = Vec::new();
        if !wings.is_empty() {
            let tip_of = |w: &WingGeom| -> Vec3 {
                if w.fingers.is_empty() {
                    pos(*w.arm.last().unwrap())
                } else {
                    w.fingers
                        .iter()
                        .filter_map(|f| f.last())
                        .map(|&i| pos(i))
                        .fold(Vec3::ZERO, |a, b| a + b)
                        / w.fingers.len().max(1) as f32
                }
            };
            let comps: Vec<(f32, Vec3)> = wings
                .iter()
                .map(|w| {
                    let d = (tip_of(w) - pos(w.arm[0])).normalize_or_zero();
                    let side = d.dot(left).signum();
                    (side, Vec3::new(d.dot(fwd), d.dot(left) * side, d.dot(up)))
                })
                .collect();
            let mean = (comps.iter().fold(Vec3::ZERO, |a, c| a + c.1) / comps.len().max(1) as f32)
                .normalize_or_zero();
            let seg_comps: Vec<(f32, Vec<Vec3>)> = wings
                .iter()
                .zip(&comps)
                .map(|(w, (side, _))| {
                    let mut pts: Vec<Vec3> = w.arm.iter().map(|&j| pos(j)).collect();
                    pts.push(tip_of(w));
                    let segs = pts
                        .windows(2)
                        .map(|p| {
                            let d = (p[1] - p[0]).normalize_or_zero();
                            Vec3::new(d.dot(fwd), d.dot(left) * side, d.dot(up))
                        })
                        .collect();
                    (*side, segs)
                })
                .collect();
            let nseg = seg_comps.iter().map(|s| s.1.len()).min().unwrap_or(0);
            let lvl = Quat::from_rotation_x(-mean.z.atan2(mean.y));
            let seg_mean: Vec<Vec3> = (0..nseg)
                .map(|k| {
                    let v = lvl
                        * (seg_comps.iter().fold(Vec3::ZERO, |a, s| a + s.1[k])
                            / seg_comps.len().max(1) as f32)
                            .normalize_or_zero();
                    Vec3::new(v.x, v.y, v.z * 0.5).normalize_or_zero()
                })
                .collect();
            for (w, (side, _)) in wings.iter_mut().zip(&comps) {
                let to_world = |v: Vec3| fwd * v.x + left * (*side * v.y) + up * v.z;
                let mut pts: Vec<Vec3> = w.arm.iter().map(|&j| pos(j)).collect();
                pts.push(tip_of(w));
                let mut total = Quat::IDENTITY;
                for k in 0..nseg.min(pts.len() - 1) {
                    let d = (pts[k + 1] - pts[k]).normalize_or_zero();
                    if d.length_squared() < 0.5 || seg_mean[k].length_squared() < 0.5 {
                        continue;
                    }
                    let want = (total.inverse() * to_world(seg_mean[k])).normalize();
                    let q = Quat::from_rotation_arc(d, want);
                    planform.push((w.arm[k.min(w.arm.len() - 1)], q));
                    total *= q;
                }
                let m = to_world(lvl * mean);
                let out = (m - up * m.dot(up)).normalize_or_zero();
                if out.length_squared() > 0.5 {
                    w.lift_axis = out.cross(up).normalize();
                    w.sweep_axis = if up.cross(out).dot(-fwd) >= 0.0 {
                        up
                    } else {
                        -up
                    };
                }
            }
        }

        // Balanced two-bone IK legs (same selection rule as FlightDriver).
        let ik_legs: Vec<[usize; 3]> = map
            .legs
            .iter()
            .filter(|l| l.len() >= 3)
            .map(|l| {
                let (a, c) = (pos(l[0]), pos(*l.last().unwrap()));
                let knee = l[1..l.len() - 1]
                    .iter()
                    .copied()
                    .max_by(|x, y| {
                        let bal = |j: usize| pos(j).distance(a).min(pos(j).distance(c));
                        bal(*x).total_cmp(&bal(*y))
                    })
                    .unwrap();
                [l[0], knee, *l.last().unwrap()]
            })
            .collect();
        let leg_reaches: Vec<f32> = ik_legs
            .iter()
            .map(|&[a, b, c]| pos(a).distance(pos(b)) + pos(b).distance(pos(c)))
            .collect();

        // Build node -> palette joint index map (palette[0] = identity, palette[1 + bi] = rig.bindings[bi]).
        let mut node_to_pal: BTreeMap<usize, u16> = BTreeMap::new();
        for (bi, &(ni, _)) in rig.bindings.iter().enumerate() {
            node_to_pal.insert(ni, (bi + 1) as u16);
        }

        // Discover toe chains and anatomical sole planes per foot (so planted feet level flat onto
        // the perch deck and lifted scratching toes can curl naturally).
        let mut children: Vec<Vec<usize>> = vec![Vec::new(); rig.nodes.len()];
        for (i, n) in rig.nodes.iter().enumerate() {
            if let Some(p) = n.parent {
                children[p].push(i);
            }
        }
        let rest_pal = mesh.map(|_| rig.palette_of(&rig.rest_pose()));
        let mut toes = Vec::new();
        let mut foot_levels: Vec<Option<FootLevelGeom>> = Vec::new();
        let mut foot_fit_cache: Vec<Option<(usize, Vec3, Vec<Vec3>, Vec<Vec<Vec3>>)>> = Vec::new();
        for (li, leg) in map.legs.iter().enumerate() {
            let mut list = Vec::new();
            let mut level_geom = None;
            let mut fit_cache = None;
            if let Some(&foot) = leg.iter().rev().find(|&&j| children[j].len() >= 2) {
                let foot_pos = pos(foot);
                let mut tip_pts: Vec<Vec3> = Vec::new();
                let mut toe_verts_all: Vec<Vec<Vec3>> = Vec::new();
                for &c in &children[foot] {
                    let mut ch = vec![c];
                    while let Some(&n) = children[*ch.last().unwrap()].first() {
                        ch.push(n);
                    }
                    let tip_j = *ch.last().unwrap();
                    let d = (pos(tip_j) - foot_pos).normalize_or_zero();
                    if d.length_squared() > 0.5 {
                        list.push(ToeGeom {
                            joints: ch.clone(),
                            curl_axis: d.cross(-up).normalize_or(left),
                        });
                    }
                    // When mesh vertices are available, skin vertices into the true rest pose
                    // (critical when `rest_world * IBM != I`, e.g. repaired bind poses) and collect
                    // each toe's physical mesh vertices so the sole plane fits actual talon bottoms.
                    let mut chosen_tip = pos(tip_j);
                    let mut toe_verts: Vec<Vec3> = Vec::new();
                    if let (Some(m), Some(rpal)) = (mesh, rest_pal.as_ref()) {
                        let toe_pals: Vec<u16> = ch
                            .iter()
                            .filter_map(|tj| node_to_pal.get(tj).copied())
                            .collect();
                        let tip_pal = node_to_pal.get(&tip_j).copied();
                        let mut best_tip_d2 = -1.0f32;
                        let mut best_any_d2 = -1.0f32;
                        let mut fallback_tip = chosen_tip;
                        for part in &m.parts {
                            for v in &part.vertices {
                                let touches_toe = v
                                    .joints
                                    .iter()
                                    .zip(v.weights.iter())
                                    .any(|(&ji, &wt)| wt > 0.25 && toe_pals.contains(&ji));
                                if !touches_toe {
                                    continue;
                                }
                                let p_rig = skin_vertex_rig(rig, rpal, v);
                                toe_verts.push(p_rig);
                                let d2 = p_rig.distance_squared(foot_pos);
                                if d2 > best_any_d2 {
                                    best_any_d2 = d2;
                                    fallback_tip = p_rig;
                                }
                                if let Some(tp) = tip_pal {
                                    let w_tip: f32 = v
                                        .joints
                                        .iter()
                                        .zip(v.weights.iter())
                                        .filter(|&(&ji, _)| ji == tp)
                                        .map(|(_, &w)| w)
                                        .sum();
                                    if w_tip > 0.5 && d2 > best_tip_d2 {
                                        best_tip_d2 = d2;
                                        chosen_tip = p_rig;
                                    }
                                }
                            }
                        }
                        if best_tip_d2 < 0.0 && best_any_d2 >= 0.0 {
                            chosen_tip = fallback_tip;
                        }
                    }
                    tip_pts.push(chosen_tip);
                    toe_verts_all.push(toe_verts);
                }
                let centroid_of = |pts: &[Vec3]| {
                    if pts.is_empty() {
                        foot_pos
                    } else {
                        pts.iter().copied().fold(Vec3::ZERO, |a, b| a + b) / pts.len() as f32
                    }
                };
                // Orient the fitted sole normal dorsally using all toe tips (`centroid - foot_pos`)
                // projected onto the fitted sole plane and into the sagittal plane (`v_plane_sag x left`).
                // Unlike `pos(ik_tip) - foot_pos` (which can point backwards if `auto_map` picks a rear
                // hallux) or `+up` / `foot_pos - centroid`, `v_plane_sag x left` stays strictly dorsal
                // across -60..+170 deg plantarflexion and +-30 deg roll/yaw on multi-toe avian/wyvern feet.
                let ik_tip = leg.last().copied().unwrap_or(foot);
                let centroid = centroid_of(&tip_pts);
                let v_toes = centroid - foot_pos;
                let dorsal_hint = if let Some(n0) = fit_plane_normal(&tip_pts, up) {
                    let v_plane = v_toes - n0 * v_toes.dot(n0);
                    if v_plane.length() > 0.05 * v_toes.length().max(1e-6) {
                        let v_sag = (v_plane - left * v_plane.dot(left)).normalize_or(fwd);
                        v_sag.cross(left).normalize_or(up)
                    } else {
                        (foot_pos - centroid).normalize_or(up)
                    }
                } else {
                    (foot_pos - centroid).normalize_or(up)
                };
                if let Some(n_fit) = fit_sole_normal_iter(&tip_pts, &toe_verts_all, dorsal_hint) {
                    // Foot-body vertices (weighted to the foot node, not to any toe) so the search
                    // can see a heel or metatarsal pad that would hang below the toes.
                    let mut heel_verts: Vec<Vec3> = Vec::new();
                    if let (Some(m), Some(rpal), Some(&foot_pal)) =
                        (mesh, rest_pal.as_ref(), node_to_pal.get(&foot))
                    {
                        let toe_pals: Vec<u16> = list
                            .iter()
                            .flat_map(|t: &ToeGeom| t.joints.iter())
                            .filter_map(|tj| node_to_pal.get(tj).copied())
                            .collect();
                        for part in &m.parts {
                            for v in &part.vertices {
                                let mut on_foot = false;
                                let mut on_toe = false;
                                for (&ji, &wt) in v.joints.iter().zip(v.weights.iter()) {
                                    if wt > 0.25 {
                                        on_foot |= ji == foot_pal;
                                        on_toe |= toe_pals.contains(&ji);
                                    }
                                }
                                if on_foot && !on_toe {
                                    heel_verts.push(skin_vertex_rig(rig, rpal, v));
                                }
                            }
                        }
                    }
                    let searched = if mesh.is_some() {
                        search_sole_normal(
                            foot_pos,
                            &toe_verts_all,
                            &tip_pts,
                            &heel_verts,
                            pos(ik_tip),
                            n_fit,
                        )
                    } else {
                        None
                    };
                    let (n_rest, search) = match searched {
                        Some((n, s)) => (n, Some(s)),
                        None => (n_fit, None),
                    };
                    let foot_basis = orthonormal(Mat3::from_mat4(rest_world[foot]));
                    let sole_normal_local = (foot_basis.transpose() * n_rest).normalize_or(Vec3::Y);
                    let toe_tip_centroid = {
                        let tips: Vec<Vec3> = list
                            .iter()
                            .filter_map(|t| t.joints.last())
                            .map(|&j| pos(j))
                            .collect();
                        if tips.is_empty() {
                            foot_pos
                        } else {
                            tips.iter().copied().sum::<Vec3>() / tips.len() as f32
                        }
                    };
                    let toe_dir_local = foot_basis.transpose() * (toe_tip_centroid - foot_pos);
                    let b_lvl = level_face_forward(
                        foot_basis,
                        sole_normal_local,
                        toe_dir_local,
                        up,
                        fwd,
                        left,
                    );
                    let leveled_foot_offset = if ik_tip != foot {
                        (b_lvl * foot_basis.transpose()) * (pos(ik_tip) - foot_pos)
                    } else {
                        Vec3::ZERO
                    };
                    let ankle_reach = ik_legs
                        .get(li)
                        .filter(|&&[a, b, c]| foot != a && foot != b && foot != c)
                        .map_or(0.0, |&[a, b, _]| {
                            pos(a).distance(pos(b)) + pos(b).distance(foot_pos)
                        });
                    level_geom = Some(FootLevelGeom {
                        foot_node: foot,
                        sole_normal_local,
                        ankle_reach,
                        leveled_foot_offset,
                        planted_basis: None,
                        search,
                        toe_dir_local,
                    });
                    fit_cache = Some((foot, dorsal_hint, tip_pts, toe_verts_all));
                }
            }
            toes.push((li, list));
            foot_levels.push(level_geom);
            foot_fit_cache.push(fit_cache);
        }

        // Detect optional eyelid nodes by standard anatomical naming (none on wyvern_rig_v2).
        let eyelid_nodes: Vec<usize> = rig
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| {
                let low = n.name.to_ascii_lowercase();
                low.contains("eyelid") || low.contains("eye_lid") || low.contains("_lid")
            })
            .map(|(i, _)| i)
            .collect();

        // Detect jaw node: prefer `map.jaw` (unless it is an eyelid node), else find an unassigned
        // child of `map.head` positioned below and forward of the head joint (anatomical lower mandible).
        let jaw_node = map.jaw.filter(|j| !eyelid_nodes.contains(j)).or_else(|| {
            let h = map.head?;
            let hp = pos(h);
            let mut assigned: std::collections::BTreeSet<usize> = std::collections::BTreeSet::new();
            assigned.insert(map.pelvis);
            if let Some(r) = map.root {
                assigned.insert(r);
            }
            assigned.extend(map.spine.iter().copied());
            assigned.extend(map.neck.iter().copied());
            assigned.insert(h);
            assigned.extend(map.tail.iter().copied());
            assigned.extend(eyelid_nodes.iter().copied());
            for l in &map.legs {
                assigned.extend(l.iter().copied());
            }
            for (arm, fingers) in map.wings.iter().flatten() {
                assigned.extend(arm.iter().copied());
                for f in fingers {
                    assigned.extend(f.iter().copied());
                }
            }
            children[h].iter().copied().find(|&c| {
                if assigned.contains(&c) {
                    return false;
                }
                let d = pos(c) - hp;
                let len = d.length();
                len > 1e-4 && d.dot(fwd) > 0.0 && d.dot(-up) > 0.15 * len
            })
        });

        let tips: Vec<Vec3> = wings
            .iter()
            .flat_map(|w| {
                w.fingers
                    .iter()
                    .filter_map(|f| f.last())
                    .map(|&i| pos(i))
                    .collect::<Vec<_>>()
            })
            .collect();
        let mut wingspan = 0.0f32;
        for a in &tips {
            for b in &tips {
                wingspan = wingspan.max(a.distance(*b));
            }
        }
        let mut body_len = 0.0f32;
        for a in [map.head, map.tail.last().copied(), Some(map.pelvis)]
            .into_iter()
            .flatten()
        {
            for b in [map.head, map.tail.last().copied(), Some(map.pelvis)]
                .into_iter()
                .flatten()
            {
                body_len = body_len.max(pos(a).distance(pos(b)));
            }
        }
        let body_len = body_len.max(1e-3);
        let wingspan = if wingspan > 1e-3 { wingspan } else { body_len };

        // Estimate skull/cheek radius from head->snout-end (or head->last-neck) length.
        let head_radius = match map.head {
            Some(h) => {
                let tip_len = children[h]
                    .iter()
                    .map(|&c| pos(c).distance(pos(h)))
                    .fold(0.0f32, f32::max);
                let neck_len = map.neck.last().map_or(0.0, |&n| pos(h).distance(pos(n)));
                let ref_len = tip_len.max(neck_len);
                if ref_len > 1e-4 {
                    (ref_len * 0.85).clamp(0.02 * body_len, 0.12 * body_len)
                } else {
                    0.045 * body_len
                }
            }
            None => 0.045 * body_len,
        };

        let mut info = Self {
            map,
            left,
            rest_world,
            rest_rot,
            parent_basis_inv,
            body_node,
            wings,
            planform,
            ik_legs,
            stand_height_ratios: vec![0.85; leg_reaches.len()],
            leg_reaches,
            toes,
            foot_levels,
            jaw_node,
            eyelid_nodes,
            wingspan,
            body_len,
            head_radius,
            ground_y: 0.0,
            sole_pad_rig: 0.0,
            stance: Vec::new(),
            knee_poles: Vec::new(),
            toe_conform: Vec::new(),
            settled_pose: rig.rest_pose(),
            settled_pelvis: Vec3::ZERO,
            scratch_profile: cfg.scratch_profile,
            ik_refusals: Cell::new(0),
        };

        // Compute un-IK'd settled perch pose first to establish stance spots and ground height.
        let pre_ik = info.base_perch_pose_no_ik(
            rig,
            cfg,
            0.0,
            0.0,
            0.0,
            1.0,
            [1.0, 1.0],
            [0.0, 0.0],
            [0.0, 0.0],
            42.0,
        );
        let w = rig.world(&pre_ik);
        let mut ground_y = f32::INFINITY;
        for &[_, _, c] in &info.ik_legs {
            ground_y = ground_y.min(w[c].w_axis.truncate().dot(up));
        }
        if !ground_y.is_finite() {
            ground_y = 0.0;
        }
        info.ground_y = ground_y;
        info.stance = info
            .ik_legs
            .iter()
            .enumerate()
            .map(|(li, &[a, _, _])| {
                let pa = w[a].w_axis.truncate();
                let reach = info.leg_reaches[li];
                (pa - up * pa.dot(up)) + flat(fwd) * (0.15 * reach) + up * ground_y
            })
            .collect();

        let recompute_stand_ratios = |info: &mut Self| {
            for (li, &[a, _, _]) in info.ik_legs.iter().enumerate() {
                let reach = info.leg_reaches[li].max(1e-6);
                let mut ratio = 0.85f32;
                if let Some(fl) = info.foot_levels.get(li).and_then(|o| *o)
                    && fl.ankle_reach > 1e-4
                {
                    let pa = w[a].w_axis.truncate();
                    let ankle_spot = info.stance[li] - fl.leveled_foot_offset;
                    let d_ank = ankle_spot - pa;
                    let horiz_ank = (d_ank - up * d_ank.dot(up)).length();
                    let max_ank_dy = ((0.88 * fl.ankle_reach).powi(2) - horiz_ank * horiz_ank)
                        .max(0.0)
                        .sqrt();
                    let ankle_h = (-fl.leveled_foot_offset).dot(up);
                    let max_h = ankle_h + max_ank_dy;
                    ratio = (max_h / reach).clamp(0.45, 0.85);
                }
                if let Some(slot) = info.stand_height_ratios.get_mut(li) {
                    *slot = ratio;
                }
            }
        };
        recompute_stand_ratios(&mut info);

        // Apply settled perch foot IK + ankle sole leveling so the baseline pose has flat, planted feet.
        let mut settled = pre_ik.clone();
        info.apply_stance_ik(rig, &mut settled, 0.0, Vec3::ZERO, &[true, true]);
        // Anatomical self-check: verify the horizontal centroid of all toe tips lies forward of the
        // ankle (`dot(fwd) >= 0`). If a sign-flipped sole normal turned the foot backwards, flip the
        // hint, re-fit against true plantar talon bottoms, recompute leveled offsets/ratios, and re-solve.
        let mut flipped_any = false;
        let check_w = rig.world(&settled);
        for (li, leg) in info.map.legs.iter().enumerate() {
            let Some(fl) = info.foot_levels.get(li).and_then(|o| *o) else {
                continue;
            };
            // The mesh search already rejects upside-down soles through the talon term; flipping
            // its result here would undo it.
            if fl.search.is_some() {
                continue;
            }
            let foot_p = check_w[fl.foot_node].w_axis.truncate();
            let mean_toe_dir = info
                .toes
                .get(li)
                .filter(|(_, tlist)| !tlist.is_empty())
                .map(|(_, tlist)| {
                    let sum = tlist
                        .iter()
                        .filter_map(|t| t.joints.last())
                        .fold(Vec3::ZERO, |acc, &tj| acc + check_w[tj].w_axis.truncate());
                    let n = tlist.iter().filter(|t| !t.joints.is_empty()).count().max(1) as f32;
                    sum / n - foot_p
                })
                .unwrap_or_else(|| {
                    let ik_tip = leg.last().copied().unwrap_or(fl.foot_node);
                    check_w[ik_tip].w_axis.truncate() - foot_p
                });
            let mean_flat = mean_toe_dir - up * mean_toe_dir.dot(up);
            if mean_flat.length() > 1e-4
                && mean_flat.dot(fwd) < 0.0
                && let Some((foot, hint, tip_pts, toe_verts_all)) =
                    foot_fit_cache.get(li).and_then(|o| o.as_ref())
                && let Some(n_flipped) = fit_sole_normal_iter(tip_pts, toe_verts_all, -*hint)
            {
                let foot_basis = orthonormal(Mat3::from_mat4(info.rest_world[*foot]));
                let ik_tip = leg.last().copied().unwrap_or(*foot);
                let q_rest_lvl = rotation_arc_with_fallback(n_flipped, up, left);
                let leveled_foot_offset = if ik_tip != *foot {
                    q_rest_lvl
                        * (info.rest_world[ik_tip].w_axis.truncate()
                            - info.rest_world[*foot].w_axis.truncate())
                } else {
                    Vec3::ZERO
                };
                info.foot_levels[li] = Some(FootLevelGeom {
                    foot_node: *foot,
                    sole_normal_local: (foot_basis.transpose() * n_flipped).normalize_or(Vec3::Y),
                    ankle_reach: fl.ankle_reach,
                    leveled_foot_offset,
                    planted_basis: None,
                    search: None,
                    toe_dir_local: fl.toe_dir_local,
                });
                flipped_any = true;
            }
        }
        if flipped_any {
            recompute_stand_ratios(&mut info);
            settled = pre_ik;
            info.apply_stance_ik(rig, &mut settled, 0.0, Vec3::ZERO, &[true, true]);
        }
        let settled_w = rig.world(&settled);
        // Freeze each leveled foot's settled world orientation: every planted frame re-uses it
        // exactly, so the whole foot (not only the IK claw) stays fixed on the deck.
        for fl in info.foot_levels.iter_mut().flatten() {
            fl.planted_basis = Some(orthonormal(Mat3::from_mat4(settled_w[fl.foot_node])));
        }
        info.knee_poles = info
            .ik_legs
            .iter()
            .map(|&[a, b, _]| settled_w[b].w_axis.truncate() - settled_w[a].w_axis.truncate())
            .collect();
        // Conform each planted toe onto its own foot's lowest point without changing foot
        // orientation or knee IK: solve the last segment (claw) alone when sufficient, or solve
        // toe root and last segment inline within joint limits (except on the toe carrying the IK
        // claw, where only the claw joint turns). Both contact targets and non-penetration use
        // vertices dominated by that toe chain's weights so cross-toe bleed cannot stall the solve.
        let mut toe_conform: Vec<Vec<(usize, Quat)>> = vec![Vec::new(); info.ik_legs.len()];
        if let Some(m) = mesh {
            let touches = |v: &crate::mesh::Vertex, pals: &[u16]| {
                v.joints
                    .iter()
                    .zip(v.weights.iter())
                    .any(|(&ji, &wt)| wt > 0.25 && pals.contains(&ji))
            };
            for (li, conform) in toe_conform.iter_mut().enumerate().take(2) {
                let Some(fl) = info.foot_levels.get(li).and_then(|o| *o) else {
                    continue;
                };
                let Some((_, tlist)) = info.toes.get(li) else {
                    continue;
                };
                let foot_pal = node_to_pal.get(&fl.foot_node).copied();
                let toe_pals_per_toe: Vec<Vec<u16>> = tlist
                    .iter()
                    .map(|t| {
                        t.joints
                            .iter()
                            .filter_map(|tj| node_to_pal.get(tj).copied())
                            .collect()
                    })
                    .collect();
                let mut foot_pals: Vec<u16> = foot_pal.into_iter().collect();
                for tp in &toe_pals_per_toe {
                    foot_pals.extend(tp.iter().copied());
                }
                let foot_verts: Vec<&crate::mesh::Vertex> = m
                    .parts
                    .iter()
                    .flat_map(|p| p.vertices.iter())
                    .filter(|v| touches(*v, &foot_pals[..]))
                    .collect();
                if foot_verts.is_empty() {
                    continue;
                }
                let pal0 = rig.palette_of(&settled);
                let deck = foot_verts
                    .iter()
                    .map(|v| skin_vertex_rig(rig, &pal0, v).dot(up))
                    .fold(f32::INFINITY, f32::min);
                let tol = 1e-4 * body_len;
                let shared_slack = 2e-4 * body_len;
                let ik_claw = info.ik_legs[li][2];
                for (ti, t) in tlist.iter().enumerate() {
                    let chain_pals = &toe_pals_per_toe[ti];
                    let other_toe_pals: Vec<u16> = toe_pals_per_toe
                        .iter()
                        .enumerate()
                        .filter(|&(tj, _)| tj != ti)
                        .flat_map(|(_, tp)| tp.iter().copied())
                        .collect();
                    let dom_verts =
                        toe_dominated_verts(&foot_verts, chain_pals, &other_toe_pals, foot_pal);
                    let shared_guard_verts: Vec<&crate::mesh::Vertex> = foot_verts
                        .iter()
                        .copied()
                        .filter(|v| touches(*v, chain_pals))
                        .collect();
                    let allow_root = t.joints.len() >= 2 && !t.joints.contains(&ik_claw);
                    let ops = conform_toe_inline(
                        rig,
                        &settled,
                        fl.foot_node,
                        &t.joints,
                        allow_root,
                        &dom_verts,
                        &shared_guard_verts,
                        up,
                        left,
                        deck,
                        tol,
                        shared_slack,
                    );
                    for (j, axis, a) in ops {
                        if a.abs() > 1e-5 {
                            let w_cur = rig.world(&settled);
                            rotate_world(&mut settled, &w_cur[j], j, Quat::from_axis_angle(axis, a));
                            conform.push((j, settled.0[j].r));
                        }
                    }
                }
            }
        }
        info.toe_conform = toe_conform;
        info.settled_pelvis = settled_w[info.map.pelvis].w_axis.truncate();
        info.settled_pose = settled;

        // If mesh vertices are available, measure the exact claw-mesh thickness below `ground_y`
        // in the leveled settled pose so stages place the physical claw bottoms flush on Y = 0.0.
        if let Some(m) = mesh {
            let pal = rig.palette_of(&info.settled_pose);
            let mut min_y = f32::INFINITY;
            for li in 0..info.ik_legs.len().min(2) {
                let mut foot_pals: Vec<u16> = Vec::new();
                if let Some(fl) = info.foot_levels.get(li).and_then(|o| *o)
                    && let Some(&pid) = node_to_pal.get(&fl.foot_node)
                {
                    foot_pals.push(pid);
                }
                if let Some((_, tlist)) = info.toes.get(li) {
                    for toe in tlist {
                        for &tj in &toe.joints {
                            if let Some(&pid) = node_to_pal.get(&tj) {
                                foot_pals.push(pid);
                            }
                        }
                    }
                }
                if foot_pals.is_empty() {
                    continue;
                }
                for part in &m.parts {
                    for v in &part.vertices {
                        let touches = v
                            .joints
                            .iter()
                            .zip(v.weights.iter())
                            .any(|(&ji, &wt)| wt > 0.25 && foot_pals.contains(&ji));
                        if touches {
                            let pr = skin_vertex_rig(rig, &pal, v);
                            min_y = min_y.min(pr.dot(up));
                        }
                    }
                }
            }
            if min_y.is_finite() {
                info.sole_pad_rig = (info.ground_y - min_y).max(0.0);
            }
        }
        info.ensure_no_ik_refusals("settled perch pose")?;
        Ok(info)
    }

    /// Number of two-bone solves refused since the last call, resetting the count. Callers that
    /// drive [`Self::level_planted_feet`] themselves check this after each frame.
    pub fn take_ik_refusals(&self) -> usize {
        self.ik_refusals.replace(0)
    }

    fn ensure_no_ik_refusals(&self, what: &str) -> Result<()> {
        let refused = self.take_ik_refusals();
        ensure!(
            refused == 0,
            "perch IK refused {refused} two-bone solve(s) for the {what}: a hip, knee or wing joint has a \
             non-uniformly scaled or sheared parent frame, or a degenerate bone; limbs are never stretched"
        );
        Ok(())
    }

    /// One rigid two-bone solve (see [`solve_two_bone_ik`]); a refusal is counted, not hidden.
    pub(super) fn leg_ik(
        &self,
        rig: &Rig,
        pose: &mut Pose,
        chain: [usize; 3],
        target: Vec3,
        pole: Option<(Vec3, f32)>,
    ) {
        if !solve_two_bone_ik(rig, pose, chain, target, self.left, pole) {
            self.ik_refusals.set(self.ik_refusals.get() + 1);
        }
    }

    /// Close (positive degrees) or open the lower jaw relative to its bind pose.
    /// No-op on rigs with no mapped or detected `jaw_node`.
    pub fn apply_jaw_close(&self, pose: &mut Pose, close_deg: f32) {
        if let Some(j) = self.jaw_node
            && close_deg.abs() > 1e-4
        {
            // Rotating about `-left` (+Z on wyvern_rig_v2) raises a +forward lower mandible up toward the snout.
            rotate_rest(
                &self.rest_rot,
                pose,
                j,
                Quat::from_axis_angle(-self.left, close_deg.to_radians()),
            );
        }
    }

    /// Build the perch posture before foot IK (body pitch/roll, wings folded/cleared, S-curve neck,
    /// drooped tail). `neck_s_scale` in `[0..1]` scales the resting S-curve (relaxed to 0 while
    /// curling the neck down for a scratch). `wing_fold_lr` in `[0..1]`, `wing_abduct_deg`
    /// lifts/opens each wing, `wing_sweep_extra_deg` sweeps each shoulder back.
    #[allow(clippy::too_many_arguments)]
    fn base_perch_pose_no_ik(
        &self,
        rig: &Rig,
        cfg: &PerchActConfig,
        extra_pitch_up_deg: f32,
        body_roll_deg: f32,
        body_yaw_deg: f32,
        neck_s_scale: f32,
        wing_fold_lr: [f32; 2],
        wing_abduct_deg: [f32; 2],
        wing_sweep_extra_deg: [f32; 2],
        jaw_close_deg: f32,
    ) -> Pose {
        let mut pose = rig.rest_pose();
        let up = self.map.up;
        let fwd = self.map.forward;
        let left = self.left;

        let pitch_rad = -(cfg.perch_body_pitch_deg + extra_pitch_up_deg).to_radians();
        let roll_rad = body_roll_deg.to_radians();
        let yaw_rad = body_yaw_deg.to_radians();
        let body_rot = Quat::from_axis_angle(up, yaw_rad)
            * Quat::from_axis_angle(fwd, roll_rad)
            * Quat::from_axis_angle(left, pitch_rad);
        rotate_rest(&self.rest_rot, &mut pose, self.body_node, body_rot);

        // Wings: folded along the flanks (or slightly cleared on the scratching side).
        for (wi, w) in self.wings.iter().enumerate() {
            let fold = wing_fold_lr[wi.min(1)].clamp(0.0, 1.0);
            let abduct = wing_abduct_deg[wi.min(1)].to_radians();
            let sweep_extra = wing_sweep_extra_deg[wi.min(1)].to_radians();
            let shoulder_elev = -fold * 50f32.to_radians() + abduct;
            let shoulder_sweep = fold * 55f32.to_radians() + sweep_extra;
            rotate_rest(
                &self.rest_rot,
                &mut pose,
                w.arm[0],
                Quat::from_axis_angle(w.sweep_axis, shoulder_sweep)
                    * Quat::from_axis_angle(w.lift_axis, shoulder_elev),
            );
            let n = w.arm.len();
            if fold > 0.0 && n >= 3 {
                rotate_rest(
                    &self.rest_rot,
                    &mut pose,
                    w.arm[n - 2],
                    Quat::from_axis_angle(w.sweep_axis, -fold * 110f32.to_radians()),
                );
            }
            let wrist = *w.arm.last().unwrap();
            let hand_fold = fold;
            rotate_rest(
                &self.rest_rot,
                &mut pose,
                wrist,
                Quat::from_axis_angle(w.sweep_axis, hand_fold * 120f32.to_radians()),
            );
            for (f, c) in w.fingers.iter().zip(&w.finger_close) {
                rotate_rest(
                    &self.rest_rot,
                    &mut pose,
                    f[0],
                    Quat::IDENTITY.slerp(*c, hand_fold),
                );
            }
        }

        // Apply mirrored wing planform.
        for &(j, q) in &self.planform {
            rotate_rest(&self.rest_rot, &mut pose, j, q);
        }

        // Neck S-curve + head stabilization (matching settled perch; relaxed when curling down).
        let chain: Vec<usize> = self.map.neck.iter().copied().chain(self.map.head).collect();
        if !chain.is_empty() {
            let cancel = body_rot.inverse();
            let share = 1.0 / chain.len() as f32;
            let q_stab = Quat::IDENTITY.slerp(cancel, 0.9 * neck_s_scale.clamp(0.0, 1.0) * share);
            let half = chain.len().div_ceil(2);
            let s_angle = cfg.perch_neck_s * neck_s_scale.clamp(0.0, 1.0) * 32f32.to_radians();
            for (k, &j) in chain.iter().enumerate() {
                let s = if k < half {
                    -s_angle
                } else {
                    s_angle * half as f32 / (chain.len() - half).max(1) as f32
                };
                rotate_rest(
                    &self.rest_rot,
                    &mut pose,
                    j,
                    q_stab * Quat::from_axis_angle(left, s),
                );
            }
        }

        // Tail droop.
        let tn = self.map.tail.len().max(1) as f32;
        let sag = -cfg.perch_tail_droop_deg.to_radians() / tn;
        for &j in &self.map.tail {
            rotate_rest(
                &self.rest_rot,
                &mut pose,
                j,
                Quat::from_axis_angle(left, sag),
            );
        }

        // Close/relax the lower jaw (resting perch keeps mouth closed instead of wide-open roar).
        self.apply_jaw_close(&mut pose, jaw_close_deg);

        pose
    }

    /// Translate `body_node` horizontally so `map.pelvis` lands at `settled_pelvis + desired_horiz`
    /// regardless of where `body_node` sits relative to `pelvis` or how much the body rolled.
    fn shift_pelvis_horiz(&self, rig: &Rig, pose: &mut Pose, desired_horiz_world: Vec3) {
        let up = self.map.up;
        let want = desired_horiz_world - up * desired_horiz_world.dot(up);
        let pelvis_now = rig.world(pose)[self.map.pelvis].w_axis.truncate();
        let cur =
            (pelvis_now - self.settled_pelvis) - up * (pelvis_now - self.settled_pelvis).dot(up);
        let delta = want - cur;
        if delta.length_squared() > 1e-12 {
            pose.0[self.body_node].t += self.parent_basis_inv[self.body_node] * delta;
        }
    }

    /// Anatomy-driven decision: measure whether the left hind foot can comfortably reach a
    /// curled-neck cheek target (`ratio <= 0.98` of two-bone reach), else use the left wing thumb
    /// claw (wrist joint).
    pub fn analyze_scratch_anatomy(&self, rig: &Rig, cfg: &PerchActConfig) -> ScratchAnatomy {
        let up = self.map.up;
        let fwd = self.map.forward;
        let left = self.left;

        let hind_leg_reach = self.leg_reaches.first().copied().unwrap_or(0.0);
        let wing_arm_reach = self.wings.first().map_or(0.0, |w| {
            let n = w.arm.len();
            if n >= 3 {
                let s = self.rest_world[w.arm[n - 3]].w_axis.truncate();
                let e = self.rest_world[w.arm[n - 2]].w_axis.truncate();
                let wr = self.rest_world[w.arm[n - 1]].w_axis.truncate();
                s.distance(e) + e.distance(wr)
            } else if n == 2 {
                self.rest_world[w.arm[0]]
                    .w_axis
                    .truncate()
                    .distance(self.rest_world[w.arm[1]].w_axis.truncate())
            } else {
                0.0
            }
        });

        // Probe the full-contact hind-foot pose. These numbers must match the HeadScratch
        // sample at shift_w = neck_w = 1 (no forward chest dump, pelvis over the planted
        // foot, jaw rolled down into reach, snout pitched up).
        let (probe_pitch, probe_yaw, probe_wfold, probe_wabduct, probe_wsweep) =
            if cfg.scratch_profile {
                (-9.5, -10.0, [0.82, 1.0], [34.0, -4.0], [22.0, 14.0])
            } else {
                (-8.0, 0.0, [0.82, 1.0], [34.0, 6.0], [22.0, 6.0])
            };
        let mut probe = self.base_perch_pose_no_ik(
            rig,
            cfg,
            probe_pitch,
            12.0,
            probe_yaw,
            0.0,
            probe_wfold,
            probe_wabduct,
            probe_wsweep,
            23.0,
        );
        self.apply_curled_neck_for_scratch(
            rig,
            &mut probe,
            1.0,
            1.0,
            0.0,
            0.0,
            ScratchEffector::HindFootLeft,
            cfg.scratch_deliberate,
            cfg.scratch_profile,
        );
        let shift_r = self
            .stance
            .get(1)
            .zip(self.stance.first())
            .map_or(Vec3::ZERO, |(r, l)| {
                let d = *r - *l;
                (d - up * d.dot(up)) * 0.50
            });
        self.shift_pelvis_horiz(rig, &mut probe, shift_r);
        self.apply_stance_ik(rig, &mut probe, 0.14, Vec3::ZERO, &[false, true]);
        // A cocked head swings the jaw point off a short hind leg. Tuck the neck
        // (head orientation held) until that point is back inside the reach gate.
        self.tuck_scratch_jaw_into_reach(rig, &mut probe, 1.0);
        let w = rig.world(&probe);

        let head_j = self
            .map
            .head
            .or(self.map.neck.last().copied())
            .unwrap_or(self.body_node);
        let head_pos = w[head_j].w_axis.truncate();
        let cheek = self.head_cheek_target(&w, head_j, 0.0, 0.0);
        let hip_pos = self
            .ik_legs
            .first()
            .map_or(w[self.body_node].w_axis.truncate(), |l| {
                w[l[0]].w_axis.truncate()
            });
        let hip_to_curled_cheek = hip_pos.distance(cheek);
        let hind_reach_ratio = if hind_leg_reach > 1e-5 {
            hip_to_curled_cheek / hind_leg_reach
        } else {
            f32::INFINITY
        };
        let shoulder_pos = self
            .wings
            .first()
            .and_then(|wg| wg.arm.first().copied())
            .map_or(w[self.body_node].w_axis.truncate(), |j| {
                w[j].w_axis.truncate()
            });
        let shoulder_to_head = shoulder_pos.distance(head_pos);

        // Leave reach headroom for the contact stroke and require a second support leg.
        let effector = if self.ik_legs.len() >= 2 && hind_reach_ratio <= 0.98 {
            ScratchEffector::HindFootLeft
        } else {
            ScratchEffector::WingThumbLeft
        };
        let _ = (fwd, left);

        let dur = cfg.scratch_duration_s;
        let (foot_lift_s, contact_start, down_pad_s): (f32, f32, f32) = if cfg.scratch_profile {
            (0.58, 1.15, 0.72)
        } else {
            (0.65, 1.25, 0.84)
        };
        let (_, contact_end) =
            scratch_stroke_schedule(contact_start, cfg.scratch_stroke_hz, cfg.scratch_strokes);
        ScratchAnatomy {
            effector,
            hind_leg_reach,
            hip_to_curled_cheek,
            hind_reach_ratio,
            wing_arm_reach,
            shoulder_to_head,
            has_eyelids: !self.eyelid_nodes.is_empty(),
            eyelid_nodes: self
                .eyelid_nodes
                .iter()
                .map(|&i| rig.nodes[i].name.clone())
                .collect(),
            stroke_hz: cfg.scratch_stroke_hz,
            stroke_count: cfg.scratch_strokes,
            weight_shift_s: [0.0, foot_lift_s.min(dur * 0.16)],
            contact_window_s: [contact_start, round5(contact_end)],
            foot_lift_s,
            foot_down_s: round5((contact_end + down_pad_s).min(dur - 0.60)),
        }
    }

    /// Cheek/behind-jaw surface center and jaw-to-behind-ear tangent frame in world space for the
    /// left side of the head.
    pub(super) fn head_cheek_frame(&self, world: &[Mat4], head_j: usize) -> (Vec3, Vec3, Vec3) {
        let h_rot = orthonormal(Mat3::from_mat4(world[head_j]))
            * orthonormal(Mat3::from_mat4(self.rest_world[head_j])).inverse();
        let h_pos = world[head_j].w_axis.truncate();
        let h_left = (h_rot * self.left).normalize_or(self.left);
        let h_up = (h_rot * self.map.up).normalize_or(self.map.up);
        let h_fwd = (h_rot * self.map.forward).normalize_or(self.map.forward);
        let r = self.head_radius;
        if self.scratch_profile {
            // Profile scratch: contact sits just outside the left jaw / cheek contour (+1.18 r)
            // so the lower shin clears skull_core (>= 0.05 m) while the raised far hind leg and
            // curled talons extend cleanly in front of the head silhouette in the profile plane.
            let base = h_pos + h_left * (1.18 * r) - h_up * (0.32 * r) - h_fwd * (0.02 * r);
            let tangent = (-h_fwd * 0.56 + h_up * 0.828).normalize();
            return (base, tangent, h_left);
        }
        // Jaw / horn-root contact sits on the scratch side of the skull, just below and behind
        // the jaw hinge, outside the skull core. Kept close to the previous cheek so the hind
        // foot stays inside its reach.
        let base = h_pos + h_left * (1.12 * r) - h_up * (0.28 * r) - h_fwd * (0.10 * r);
        // Stroke tangent runs along behind the jaw (+fwd, -up) back-and-up to behind the ear (-fwd, +up).
        let tangent = (-h_fwd * 0.72 + h_up * 0.69).normalize();
        (base, tangent, h_left)
    }

    pub(super) fn scratch_claw_position(&self, world: &[Mat4], effector: ScratchEffector) -> Vec3 {
        match effector {
            ScratchEffector::HindFootLeft => self
                .ik_legs
                .first()
                .map_or(Vec3::ZERO, |l| world[l[2]].w_axis.truncate()),
            ScratchEffector::WingThumbLeft => self
                .wings
                .first()
                .and_then(|wg| wg.arm.last().copied())
                .map_or(Vec3::ZERO, |j| world[j].w_axis.truncate()),
        }
    }

    /// World-space cheek contact target on the left side of the head (outside the skull core,
    /// right behind the jaw) plus `stroke_offset` along the jaw-to-behind-ear arc and
    /// `press_in` (0..1) subtle skin contact modulation.
    fn head_cheek_target(
        &self,
        world: &[Mat4],
        head_j: usize,
        stroke_offset: f32,
        press_in: f32,
    ) -> Vec3 {
        let (base, tangent, h_left) = self.head_cheek_frame(world, head_j);
        let r = self.head_radius;
        // Follow cheek curvature gently outward at the extremes so a 16-24 cm stroke glides over
        // the behind-jaw-to-ear contour without ever cutting into the skull core.
        let curve_out = 0.08 * r * stroke_offset * stroke_offset - 0.025 * r * press_in;
        base + tangent * (stroke_offset * 0.30 * r) + h_left * curve_out
    }

    /// Bend the neck a little farther so the jaw shell actually enters the hind-foot reach.
    /// The head's world orientation is restored after each nudge, so the snout-up pitch and
    /// the side roll stay on the authored values. `gain` is 1 at the full curl and 0 while
    /// the neck is still lifting into the pose. Partial gain blends that full curl; it does
    /// not take a shorter step, so the played clip does not stair-step by 4°.
    fn tuck_scratch_jaw_into_reach(&self, rig: &Rig, pose: &mut Pose, gain: f32) {
        if gain <= 1e-3 {
            return;
        }
        let mut solved = pose.clone();
        self.tuck_scratch_jaw_full(rig, &mut solved);
        if gain >= 1.0 - 1e-4 {
            *pose = solved;
            return;
        }
        // Neck and head are the only joints the full curl edits.
        *pose = pose.blend(&solved, gain);
    }

    fn tuck_scratch_jaw_full(&self, rig: &Rig, pose: &mut Pose) {
        let Some(leg) = self.ik_legs.first() else {
            return;
        };
        let Some(head_j) = self.map.head else {
            return;
        };
        let reach = self.leg_reaches.first().copied().unwrap_or(0.0);
        if reach <= 1e-4 || self.map.neck.is_empty() {
            return;
        }
        // With the head basis held, the cheek moves exactly with the head origin.
        // Solve for that origin (hip minus the fixed cheek offset), not for a
        // rotation of the skull toward the hip. The existing foot IK then follows
        // the tilted cheek without stretching a limb or moving the support foot.
        let gate = 0.96 * reach;
        let initial = rig.world(pose);
        let head_basis = orthonormal(Mat3::from_mat4(initial[head_j]));
        let hip = initial[leg[0]].w_axis.truncate();
        let head = initial[head_j].w_axis.truncate();
        let target = hip - (self.head_cheek_target(&initial, head_j, 0.0, 0.0) - head);
        let joint_cap = 40.0_f32.to_radians(); // retain margin under the 42° bake lint
        let step_cap = 6.0_f32.to_radians();

        // Fixed proximal-to-distal sweeps. A saturated or ineffective joint
        // must not end the solve: another vertebra may have leverage left.
        for _ in 0..8 {
            let mut improved = false;
            for &j in &self.map.neck {
                if j == head_j {
                    continue;
                }
                let w = rig.world(pose);
                let head = w[head_j].w_axis.truncate();
                let error = head.distance(target);
                if error <= gate + 1e-5 * reach {
                    return;
                }
                let origin = w[j].w_axis.truncate();
                let arm = head - origin;
                let goal = target - origin;
                let ab = arm.length() * goal.length();
                let Some(axis) = arm.cross(goal).try_normalize() else {
                    continue;
                };
                if ab <= 1e-10 {
                    continue;
                }
                let angle = (arm.dot(goal) / ab).clamp(-1.0, 1.0).acos();
                // Stop on the reachable sphere instead of pulling all the way
                // to the hip. If this joint alone cannot reach it, turn toward
                // the closest point on this joint's sphere.
                let remaining = ((arm.length_squared() + goal.length_squared() - gate * gate)
                    / (2.0 * ab))
                    .clamp(-1.0, 1.0)
                    .acos();
                let step = (angle - remaining).clamp(0.0, step_cap);
                if step <= 1e-5 {
                    continue;
                }
                let saved = pose.0[j].r;
                let rest = rig.nodes[j].rotation;
                rotate_world(pose, &w[j], j, Quat::from_axis_angle(axis, step));
                let trial = pose.0[j].r;
                let from_rest = 2.0 * rest.dot(trial).abs().clamp(0.0, 1.0).acos();
                if from_rest > joint_cap {
                    pose.0[j].r = rest.slerp(trial, joint_cap / from_rest).normalize();
                }
                let w2 = rig.world(pose);
                let next_error = w2[head_j].w_axis.truncate().distance(target);
                if next_error >= error - 1e-6 * reach {
                    pose.0[j].r = saved;
                    continue;
                }
                // Compensate each accepted parent rotation so the head tilt
                // and snout direction remain independent of the reach solve.
                set_world_basis(pose, &w2, head_j, head_basis);
                improved = true;
            }
            if !improved {
                return;
            }
        }
    }

    /// Bend the neck toward the raised hind foot and roll the head onto that side, like a bird
    /// scratching with one leg. The jaw drops into reach; the snout pitches up so it does not
    /// peck the parapet. `press_base` (0..1) and `sway_rhythm` (-1..+1) bob the head with the strokes.
    fn apply_curled_neck_for_scratch(
        &self,
        rig: &Rig,
        pose: &mut Pose,
        reach_w: f32,
        torso_pitch_w: f32,
        press_base: f32,
        sway_rhythm: f32,
        effector: ScratchEffector,
        deliberate: bool,
        profile: bool,
    ) {
        if reach_w <= 1e-5 && torso_pitch_w <= 1e-5 {
            return;
        }
        let up = self.map.up;
        let fwd = self.map.forward;
        let left = self.left;
        let neck = &self.map.neck;
        let n_len = neck.len();
        let n = n_len.max(1) as f32;
        if let Some(&chest) = self.map.spine.last() {
            let (chest_yaw, chest_pitch, chest_roll) = match effector {
                // Turn the chest left toward the raised foot. In profile mode keep the yaw modest
                // so the head presents a clean profile toward the camera side while still bringing
                // the jaw within far-hind-foot reach.
                ScratchEffector::HindFootLeft if profile => {
                    (10.0 * reach_w, 11.0 * torso_pitch_w, 0.0)
                }
                ScratchEffector::HindFootLeft => (20.0 * reach_w, 9.0 * torso_pitch_w, 0.0),
                ScratchEffector::WingThumbLeft => (
                    8.0 * reach_w + 0.8 * sway_rhythm,
                    2.0 * torso_pitch_w,
                    -0.5 * sway_rhythm,
                ),
            };
            rotate_rest(
                &self.rest_rot,
                pose,
                chest,
                Quat::from_axis_angle(up, chest_yaw.to_radians())
                    * Quat::from_axis_angle(left, chest_pitch.to_radians())
                    * Quat::from_axis_angle(fwd, chest_roll.to_radians()),
            );
        }
        let last_neck = n_len.saturating_sub(1);
        for (k, &j) in neck.iter().enumerate() {
            let upper_w = if k == last_neck {
                1.0
            } else if k + 1 == last_neck {
                0.45
            } else {
                0.0
            };
            let (base_yaw, base_pitch, base_roll) = match effector {
                ScratchEffector::HindFootLeft if profile => {
                    if n_len >= 4 {
                        // Modest left yaw (+30 deg across neck + 10 deg chest - 10 deg pelvis)
                        // presents a clean profile toward the camera side in Shot B while keeping
                        // the jaw squarely inside far-hind-foot reach (<= 0.96).
                        let u = k as f32 / (n_len - 1) as f32;
                        let yaw_k = if k == last_neck {
                            5.0
                        } else if k + 1 == last_neck {
                            7.0
                        } else {
                            9.0
                        } * (4.0 / n);
                        let pitch_k = if k == last_neck {
                            -16.0
                        } else if k + 1 == last_neck {
                            6.0
                        } else if k == 0 {
                            28.0
                        } else {
                            24.0
                        } * (4.0 / n);
                        let roll_k = if k == last_neck {
                            -18.0
                        } else if k + 1 == last_neck {
                            -14.0
                        } else {
                            -4.0 - 2.0 * u
                        } * (4.0 / n);
                        (yaw_k, pitch_k, roll_k)
                    } else {
                        let yaw_tot = (36.0f32).min(18.0 * n);
                        let pitch_tot = (46.0f32).min(18.0 * n);
                        let roll_tot = (-14.0f32).max(-5.0 * n);
                        (yaw_tot / n, pitch_tot / n, roll_tot / n)
                    }
                }
                ScratchEffector::HindFootLeft => {
                    if n_len >= 4 {
                        // Same left yaw and downward sweep that keeps the jaw inside hind-foot
                        // reach. Extra roll tips the scratch side of the face down; the head
                        // pitch (below) lifts the snout so it does not follow the jaw into the
                        // parapet. Per-joint angle stays under the 42 deg neck limit.
                        let u = k as f32 / (n_len - 1) as f32;
                        let yaw_k = if k == last_neck {
                            10.0
                        } else if k + 1 == last_neck {
                            18.0
                        } else if k == 0 {
                            24.0
                        } else {
                            22.0
                        } * (4.0 / n);
                        let pitch_k = if k == last_neck {
                            -16.0
                        } else if k + 1 == last_neck {
                            6.0
                        } else if k == 0 {
                            26.0
                        } else {
                            22.0
                        } * (4.0 / n);
                        // Upper-neck roll cocks the whole head to the side. It lives on the
                        // vertebrae that still have room under the 42 deg joint cap. The head
                        // joint itself stays near zero roll so its jaw point does not swing
                        // off the short hind leg.
                        let roll_k = if k == last_neck {
                            -22.0
                        } else if k + 1 == last_neck {
                            -16.0
                        } else {
                            -4.0 - 2.0 * u
                        } * (4.0 / n);
                        (yaw_k, pitch_k, roll_k)
                    } else {
                        let yaw_tot = (76.0f32).min(24.0 * n);
                        let pitch_tot = (48.0f32).min(18.0 * n);
                        let roll_tot = (-14.0f32).max(-5.0 * n);
                        (yaw_tot / n, pitch_tot / n, roll_tot / n)
                    }
                }
                ScratchEffector::WingThumbLeft => (
                    (38.0f32).min(20.0 * n) / n,
                    (26.0f32).min(18.0 * n) / n,
                    (-14.0f32).max(-10.0 * n) / n,
                ),
            };
            let pitch = (base_pitch * reach_w + 1.0 * upper_w * sway_rhythm).to_radians();
            let yaw = (base_yaw * reach_w + 1.0 * upper_w * sway_rhythm).to_radians();
            let roll = (base_roll * reach_w - 1.1 * upper_w * sway_rhythm).to_radians();
            let q = Quat::from_axis_angle(up, yaw)
                * Quat::from_axis_angle(left, pitch)
                * Quat::from_axis_angle(fwd, roll);
            rotate_rest(&self.rest_rot, pose, j, q);
        }
        if let Some(h) = self.map.head {
            // The hind-foot pose lifts the snout off the parapet; its final side tilt is
            // authored relative to the body, not inferred from the local Euler angles.
            let (h_yaw_base, h_pitch_base, h_roll_base, yaw_sway, pitch_sway, roll_sway) =
                match effector {
                    // In profile mode lift the snout slightly more so it reads level/proud in
                    // silhouette without ever diving past the 12 deg snout-pitch lint.
                    ScratchEffector::HindFootLeft if profile => (2.0, -47.0, -8.0, 0.0, 2.5, -3.6),
                    // Pitch lifts the snout. Roll stays small; the side cock is the neck roll above.
                    ScratchEffector::HindFootLeft => (2.0, -40.0, -8.0, 0.0, 2.5, -3.6),
                    ScratchEffector::WingThumbLeft => (13.0, 9.0, -12.0, 2.8, 2.0, -3.6),
                };
            let turn_into_claw = if deliberate { 5.0 * press_base } else { 0.0 };
            let h_yaw = (h_yaw_base * reach_w + 2.0 * press_base + yaw_sway * sway_rhythm
                + turn_into_claw)
                .to_radians();
            let h_pitch =
                (h_pitch_base * reach_w + 2.0 * press_base + pitch_sway * sway_rhythm).to_radians();
            let h_roll =
                (h_roll_base * reach_w - 4.5 * press_base + roll_sway * sway_rhythm).to_radians();
            let q = Quat::from_axis_angle(up, h_yaw)
                * Quat::from_axis_angle(left, h_pitch)
                * Quat::from_axis_angle(fwd, h_roll);
            rotate_rest(&self.rest_rot, pose, h, q);
            if effector == ScratchEffector::HindFootLeft {
                let world = rig.world(pose);
                let relative = |j: usize| {
                    orthonormal(Mat3::from_mat4(world[j]))
                        * orthonormal(Mat3::from_mat4(self.rest_world[j])).transpose()
                };
                let body_up = relative(self.body_node) * up;
                let head = relative(h);
                let head_fwd = (head * fwd).normalize();
                let head_up = head * up;
                let up_ref = (body_up - head_fwd * head_fwd.dot(body_up)).normalize_or(body_up);
                let left_ref = up_ref.cross(head_fwd);
                let roll = (-head_up.dot(left_ref)).atan2(head_up.dot(up_ref));
                // Negative roll lowers the scratch-side cheek. Twist about the actual
                // forward axis so the snout direction is unchanged. The reach tuck below
                // follows this orientation before the scratching leg solves to the cheek.
                // Bias the swing to the scratch side without spending extra reach
                // on a deeper roll than the motion needs.
                let base_tilt = if deliberate { -21.5 } else { -18.5 };
                let target = (base_tilt - 4.5 * press_base - 3.6 * sway_rhythm).to_radians();
                let twist = target - roll;
                rotate_world(
                    pose,
                    &world[h],
                    h,
                    Quat::from_axis_angle(head_fwd, twist.sin().atan2(twist.cos()) * reach_w),
                );
            }
        }
    }

    /// Evaluate a single act at time `t` in `[0, duration]`.
    fn sample_act_pose(
        &self,
        rig: &Rig,
        cfg: &PerchActConfig,
        act: PerchActKind,
        anatomy: Option<&ScratchAnatomy>,
        t: f32,
    ) -> Pose {
        let up = self.map.up;
        let fwd = self.map.forward;
        let left = self.left;

        match act {
            PerchActKind::Crouch => {
                let d = cfg.crouch_duration_s;
                // Smooth anticipation -> deep crouch -> steady tension hold -> smooth recovery
                // (1.07 s ramps keep body pitch rate <= 15 deg/s and accel <= 45 deg/s^2).
                let down = smootherstep(t, 0.08, 1.15);
                let up_rec = smootherstep(t, 1.85, d - 0.08);
                let c = (down * (1.0 - up_rec)).clamp(0.0, 1.0);
                // Smooth forward pitch (22 deg -> 13.5 deg) while gathering deep onto the haunches.
                let pitch_delta = -8.5 * c;
                // Subtle wing tuck lift so folded wing tips never dip toward the perch surface.
                let wing_abduct = [10.0 * c, 10.0 * c];
                let wing_sweep = [6.0 * c, 6.0 * c];
                let mut pose = self.base_perch_pose_no_ik(
                    rig,
                    cfg,
                    pitch_delta,
                    0.0,
                    0.0,
                    1.0,
                    [1.0, 1.0],
                    wing_abduct,
                    wing_sweep,
                    42.0 - 2.0 * c,
                );
                // Neck extends slightly forward-low while keeping the gaze level/alert.
                let neck_n = self.map.neck.len().max(1) as f32;
                for (k, &j) in self.map.neck.iter().enumerate() {
                    let s = if k < self.map.neck.len() / 2 {
                        16.0
                    } else {
                        -12.0
                    };
                    rotate_rest(
                        &self.rest_rot,
                        &mut pose,
                        j,
                        Quat::from_axis_angle(left, (s * c / neck_n * 2.0).to_radians()),
                    );
                }
                if let Some(h) = self.map.head {
                    rotate_rest(
                        &self.rest_rot,
                        &mut pose,
                        h,
                        Quat::from_axis_angle(left, (-6.0 * c).to_radians()),
                    );
                }
                // Tail lifts slightly to counterbalance the lowered chest.
                let tn = self.map.tail.len().max(1) as f32;
                for &j in &self.map.tail {
                    rotate_rest(
                        &self.rest_rot,
                        &mut pose,
                        j,
                        Quat::from_axis_angle(left, (18.0 * c / tn).to_radians()),
                    );
                }
                // Shift CoM slightly forward over the toes during the crouch while keeping feet locked.
                let reach = self.leg_reaches.first().copied().unwrap_or(0.15);
                let fwd_shift = fwd * (0.06 * reach * c);
                self.apply_stance_ik(
                    rig,
                    &mut pose,
                    cfg.crouch_depth * c,
                    fwd_shift,
                    &[true, true],
                );
                pose
            }

            PerchActKind::LookAround => {
                // Distinct saccadic turns separated by crisp holds (zero-velocity plateaus):
                // 0.00..0.30 settled
                // 0.30..0.95 turn left (+44 deg yaw, +6 deg pitch up, +7 deg roll tilt)
                // 0.95..2.05 HOLD left (1.10 s hold)
                // 2.05..2.90 sweep across to right (-40 deg yaw, -6 deg pitch down, -6 deg roll tilt)
                // 2.90..3.95 HOLD right (1.05 s hold)
                // 3.95..4.95 smooth return to center
                // 4.95..5.20 settled
                let s1 = smootherstep(t, 0.30, 0.95);
                let s2 = smootherstep(t, 2.05, 2.90);
                let s3 = smootherstep(t, 3.95, 4.95);

                let yaw_deg = 44.0 * s1 - 84.0 * s2 + 40.0 * s3;
                let pitch_deg = -6.0 * s1 + 12.0 * s2 - 6.0 * s3; // negative = look slightly up
                let roll_deg = 7.0 * s1 - 13.0 * s2 + 6.0 * s3;

                // Subtle upper-body yaw & weight shift toward the look direction (feet stay planted!).
                let body_yaw = yaw_deg * 0.14;
                let body_roll = -yaw_deg * 0.04;
                let mut pose = self.base_perch_pose_no_ik(
                    rig,
                    cfg,
                    0.8 * (std::f32::consts::TAU * 0.25 * t).sin()
                        * smootherstep(t, 0.0, 0.3)
                        * (1.0 - smootherstep(t, 4.9, 5.2)),
                    body_roll,
                    body_yaw,
                    1.0,
                    [1.0, 1.0],
                    [0.0, 0.0],
                    [0.0, 0.0],
                    42.0,
                );
                // Distribute look across spine chest + neck + head (more yaw in upper neck & head).
                if let Some(&chest) = self.map.spine.last() {
                    rotate_rest(
                        &self.rest_rot,
                        &mut pose,
                        chest,
                        Quat::from_axis_angle(up, (yaw_deg * 0.12).to_radians()),
                    );
                }
                let n = self.map.neck.len();
                let neck_share = 0.50;
                for (k, &j) in self.map.neck.iter().enumerate() {
                    let w = (k as f32 + 1.0) / ((n * (n + 1)) as f32 * 0.5).max(1.0);
                    let q = Quat::from_axis_angle(up, (yaw_deg * neck_share * w).to_radians())
                        * Quat::from_axis_angle(left, (pitch_deg * 0.55 * w).to_radians())
                        * Quat::from_axis_angle(fwd, (roll_deg * 0.4 * w).to_radians());
                    rotate_rest(&self.rest_rot, &mut pose, j, q);
                }
                if let Some(h) = self.map.head {
                    let q = Quat::from_axis_angle(up, (yaw_deg * 0.38).to_radians())
                        * Quat::from_axis_angle(left, (pitch_deg * 0.45).to_radians())
                        * Quat::from_axis_angle(fwd, (roll_deg * 0.6).to_radians());
                    rotate_rest(&self.rest_rot, &mut pose, h, q);
                }
                // Gentle tail counterbalance away from the turn.
                let tn = self.map.tail.len().max(1) as f32;
                for &j in &self.map.tail {
                    rotate_rest(
                        &self.rest_rot,
                        &mut pose,
                        j,
                        Quat::from_axis_angle(up, (-yaw_deg * 0.25 / tn).to_radians()),
                    );
                }
                let reach = self.leg_reaches.first().copied().unwrap_or(0.15);
                let lat_shift = left * (yaw_deg / 44.0 * 0.04 * reach);
                self.apply_stance_ik(rig, &mut pose, 0.0, lat_shift, &[true, true]);
                pose
            }

            PerchActKind::HeadScratch => {
                let anat = anatomy
                    .cloned()
                    .unwrap_or_else(|| self.analyze_scratch_anatomy(rig, cfg));
                let dur = cfg.scratch_duration_s;
                let t_shift_end = anat.foot_lift_s; // 0.65 s: weight shift completes BEFORE lift
                let t_contact_start = anat.contact_window_s[0]; // 1.25 s
                let t_contact_end = anat.contact_window_s[1];
                let t_foot_down = anat.foot_down_s;

                // Weight shift finishes before the foot lifts. The rise starts at the clip head
                // so the support roll does not share its steepest slope with the chest yaw.
                // Holds until the foot is back down, then recenters over
                // [t_foot_down + 0.05 .. dur - 0.10].
                let shift_w = smootherstep(t, 0.0, t_shift_end - 0.03)
                    * (1.0 - smootherstep(t, t_foot_down + 0.05, dur - 0.10));

                // Left wing opens EARLY with the weight shift to brace for balance and clears the
                // left hind leg throughout; stays clear until after foot_down + recentering.
                let wing_brace_w = smootherstep(t, 0.04, t_shift_end - 0.08)
                    * (1.0 - smootherstep(t, t_foot_down + 0.08, dur - 0.08));

                // Neck curl and the torso bow stay wide. A yawed chest turns a body roll into
                // tail-to-neck pitch, and the 60 Hz accel stencil trips on a short ramp.
                // `neck_w` is still 1 through the whole contact window.
                let neck_fall_end = (t_foot_down + 0.85).min(dur - 0.15);
                let neck_w = smootherstep(t, 0.10, t_contact_start - 0.05)
                    * (1.0 - smootherstep(t, t_contact_end + 0.08, neck_fall_end));
                let torso_pitch_w = if cfg.scratch_profile {
                    smootherstep(t, 0.0, t_contact_start + 0.16)
                        * (1.0 - smootherstep(t, t_contact_end - 0.04, dur - 0.08))
                } else {
                    smootherstep(t, 0.0, t_contact_start + 0.07)
                        * (1.0 - smootherstep(t, t_contact_end, (dur - 0.35).max(t_foot_down + 0.45)))
                };

                // Unequal scratch strokes (first two strong, then lighter; half-beat pause then two
                // more) along jaw to behind the ear, plus lagged rhythmic after-shocks.
                let contact_env = smootherstep(t, t_contact_start - 0.08, t_contact_start + 0.04)
                    * (1.0 - smootherstep(t, t_contact_end - 0.04, t_contact_end + 0.08));
                let (stroke_offset, press_pulse, sway_rhythm) =
                    eval_scratch_rhythm(t, t_contact_start, anat.stroke_hz, anat.stroke_count);
                // Enlarge the rake, not the contact pulse or the body recoil. Keep the
                // original jaw-side turnaround so the lifted-foot transition stays smooth.
                let stroke_offset = if cfg.scratch_profile {
                    -0.45 + (stroke_offset + 0.45) * 1.22
                } else if cfg.scratch_deliberate {
                    -0.45 + (stroke_offset + 0.45) * 1.12
                } else {
                    stroke_offset
                };
                let (_, _, body_aftershock) = eval_scratch_rhythm(
                    t - 0.040,
                    t_contact_start,
                    anat.stroke_hz,
                    anat.stroke_count,
                );
                let (_, _, wing_aftershock) = eval_scratch_rhythm(
                    t - 0.032,
                    t_contact_start,
                    anat.stroke_hz,
                    anat.stroke_count,
                );

                // Head presses into the claw throughout contact and sways +-3-5 deg with the rhythm.
                let head_press_base = contact_env * (0.60 + 0.40 * press_pulse);
                let head_sway = contact_env * sway_rhythm;

                // Body clearly shifts over and leans onto the right support foot (+right = -left).
                // Positive roll around +forward tilts the torso RIGHT onto the planted right leg.
                let stance_delta = if self.stance.len() >= 2 {
                    let d = self.stance[1] - self.stance[0];
                    d - up * d.dot(up)
                } else {
                    -left * (0.08 * self.body_len)
                };
                let desired_pelvis_shift = match anat.effector {
                    // Shift the pelvis onto the planted foot before and during the one-leg scratch.
                    ScratchEffector::HindFootLeft => stance_delta * (0.50 * shift_w),
                    ScratchEffector::WingThumbLeft => stance_delta * (0.22 * shift_w),
                };
                let (body_roll, roll_shock) = match anat.effector {
                    // Lean the torso onto the planted right leg. A forward-axis twist projects
                    // into spine pitch while the chest is yawed: the full stroke wave measured
                    // 65 deg/s^2. 0.68 keeps the recoil above the 0.5° aftershock floor.
                    ScratchEffector::HindFootLeft => (12.0 * shift_w, 0.68 * body_aftershock),
                    ScratchEffector::WingThumbLeft => (5.5 * shift_w + 1.2 * body_aftershock, 0.0),
                };
                // Keep the chest drop that brings the jaw into hind-foot reach. Snout clearance
                // is the head pitch, not a taller body. After-shock stays in body_roll.
                let body_pitch_delta = match anat.effector {
                    ScratchEffector::HindFootLeft if cfg.scratch_profile => -9.5 * torso_pitch_w,
                    ScratchEffector::HindFootLeft => -8.0 * torso_pitch_w,
                    ScratchEffector::WingThumbLeft => -2.0 * torso_pitch_w,
                };
                let body_yaw_delta = if cfg.scratch_profile
                    && anat.effector == ScratchEffector::HindFootLeft
                {
                    -10.0 * shift_w
                } else {
                    0.0
                };

                // Keep both wings folded behind the shoulders so they never cover the head, neck,
                // or raised left hind leg silhouette; tuck the left wing slightly higher and back
                // so the folded forearm clears both torso and raised shin (>= 3 cm) across real
                // and synthetic wyvern rigs.
                let (wing_fold_l, wing_abduct_l, wing_sweep_l) = match anat.effector {
                    ScratchEffector::HindFootLeft if cfg.scratch_profile => (
                        1.0 - 0.18 * wing_brace_w,
                        34.0 * wing_brace_w + 1.5 * wing_aftershock,
                        22.0 * wing_brace_w,
                    ),
                    ScratchEffector::HindFootLeft => (
                        1.0 - 0.18 * wing_brace_w,
                        34.0 * wing_brace_w + 1.5 * wing_aftershock,
                        22.0 * wing_brace_w,
                    ),
                    ScratchEffector::WingThumbLeft => (
                        1.0 - 0.55 * wing_brace_w,
                        28.0 * wing_brace_w + 2.0 * wing_aftershock,
                        -38.0 * wing_brace_w,
                    ),
                };
                let wing_fold_r = 1.0;
                let (wing_abduct_r, wing_sweep_r) = if cfg.scratch_profile {
                    (-4.0 * shift_w - 0.8 * wing_aftershock, 14.0 * shift_w)
                } else {
                    (6.0 * shift_w - 1.0 * wing_aftershock, 6.0 * shift_w)
                };

                // Mouth starts closed (42 deg), relaxes half-open (~23 deg) during active scratching,
                // and closes cleanly again as the foot sets down.
                let jaw_close_deg = 42.0 - 19.0 * contact_env;

                let neck_s_scale = match anat.effector {
                    ScratchEffector::HindFootLeft => 1.0 - neck_w,
                    ScratchEffector::WingThumbLeft => 1.0 - 0.5 * neck_w,
                };
                let mut pose = self.base_perch_pose_no_ik(
                    rig,
                    cfg,
                    body_pitch_delta,
                    body_roll,
                    body_yaw_delta,
                    neck_s_scale,
                    [wing_fold_l, wing_fold_r],
                    [wing_abduct_l, wing_abduct_r],
                    [wing_sweep_l, wing_sweep_r],
                    jaw_close_deg,
                );
                // Apply the recoil about the already pitched forward axis, so it cannot
                // oscillate the body's forward direction at the scratch frequency.
                rotate_rest(
                    &self.rest_rot,
                    &mut pose,
                    self.body_node,
                    Quat::from_axis_angle(fwd, roll_shock.to_radians()),
                );

                // Tail clearly counterbalances to the RIGHT (+up rotates -fwd toward +right) and lifts
                // off the deck, with a small travelling after-shock wave in the same scratch rhythm.
                let tn = self.map.tail.len().max(1) as f32;
                let tail_cb_yaw = match anat.effector {
                    ScratchEffector::HindFootLeft => 42.0 * shift_w,
                    ScratchEffector::WingThumbLeft => 20.0 * shift_w,
                };
                let tail_cb_lift = match anat.effector {
                    ScratchEffector::HindFootLeft => 14.0 * shift_w,
                    ScratchEffector::WingThumbLeft => 6.0 * shift_w,
                };
                for (k, &j) in self.map.tail.iter().enumerate() {
                    let frac = (k as f32 + 0.5) / tn;
                    let lag_s = 0.045 + 0.065 * frac;
                    let (_, _, tail_shock) = eval_scratch_rhythm(
                        t - lag_s,
                        t_contact_start,
                        anat.stroke_hz,
                        anat.stroke_count,
                    );
                    let shock_gain = 0.6 + 0.8 * frac;
                    let yaw_deg = (tail_cb_yaw + 6.0 * shock_gain * tail_shock) / tn;
                    let lift_deg = (tail_cb_lift + 2.8 * shock_gain * tail_shock) / tn;
                    rotate_rest(
                        &self.rest_rot,
                        &mut pose,
                        j,
                        Quat::from_axis_angle(up, yaw_deg.to_radians())
                            * Quat::from_axis_angle(left, lift_deg.to_radians()),
                    );
                }

                // Curl neck & head toward the scratching side + rhythmic sway & press-in during contact.
                self.apply_curled_neck_for_scratch(
                    rig,
                    &mut pose,
                    neck_w,
                    torso_pitch_w,
                    head_press_base,
                    head_sway,
                    anat.effector,
                    cfg.scratch_deliberate,
                    cfg.scratch_profile,
                );

                // Optional eyelid half-close if the rig actually has eyelid bones (with gentle rhythmic squint).
                if !self.eyelid_nodes.is_empty() {
                    let lid_deg = if cfg.scratch_deliberate {
                        (12.0 + 20.0 * press_pulse) * contact_env
                    } else {
                        28.0 * contact_env + 4.0 * press_pulse * contact_env
                    };
                    for &lid in &self.eyelid_nodes {
                        rotate_rest(
                            &self.rest_rot,
                            &mut pose,
                            lid,
                            Quat::from_axis_angle(left, lid_deg.to_radians()),
                        );
                    }
                }

                // Solve pelvis-referenced weight shift + stance IK: right foot ALWAYS planted;
                // left foot planted outside [foot_lift_s, foot_down_s].
                let left_lifted = anat.effector == ScratchEffector::HindFootLeft
                    && t > t_shift_end
                    && t < t_foot_down;
                let crouch_val = match anat.effector {
                    ScratchEffector::HindFootLeft => {
                        (0.14 * shift_w + 0.012 * body_aftershock).max(0.0)
                    }
                    ScratchEffector::WingThumbLeft => {
                        (0.04 * shift_w + 0.008 * body_aftershock).max(0.0)
                    }
                };
                self.shift_pelvis_horiz(rig, &mut pose, desired_pelvis_shift);
                // Let the pose height constraint crossfade independently of the contact mask:
                // it is still the two-foot height right at lift-off and again at set-down.
                let left_support = if left_lifted {
                    1.0 - smootherstep(t, t_shift_end, t_shift_end + 0.22)
                        * (1.0 - smootherstep(t, t_foot_down - 0.22, t_foot_down))
                } else {
                    0.0
                };
                self.apply_stance_ik_with_release(
                    rig,
                    &mut pose,
                    crouch_val,
                    Vec3::ZERO,
                    &[!left_lifted, true],
                    left_support,
                );
                // Reach tuck follows the last part of the neck curl. Gain 1 matches the
                // probe; a partial gain blends that curl instead of stepping the neck.
                if anat.effector == ScratchEffector::HindFootLeft {
                    let tuck_w = smootherstep(neck_w, 0.82, 1.0);
                    self.tuck_scratch_jaw_into_reach(rig, &mut pose, tuck_w);
                }

                // Solve the active scratching limb!
                let head_j = self
                    .map
                    .head
                    .or(self.map.neck.last().copied())
                    .unwrap_or(self.body_node);
                match anat.effector {
                    ScratchEffector::HindFootLeft if left_lifted && !self.ik_legs.is_empty() => {
                        let w = rig.world(&pose);
                        let cheek_target =
                            self.head_cheek_target(&w, head_j, stroke_offset, press_pulse);
                        let stance_spot = self.stance[0];
                        // Smooth 3-stage foot trajectory: lift -> contact scratch -> lower back to stance spot.
                        let lift_u = smootherstep(t, t_shift_end, t_contact_start);
                        let lower_u = smootherstep(t, t_contact_end, t_foot_down);
                        let reach_u = (lift_u * (1.0 - lower_u)).clamp(0.0, 1.0);
                        // Outward + upward clearance arc during transit so foot clears torso & perch cleanly.
                        let transit = (4.0 * reach_u * (1.0 - reach_u)).clamp(0.0, 1.0);
                        let arc_off = left * (0.20 * anat.hind_leg_reach * transit)
                            + up * (0.14 * anat.hind_leg_reach * transit);
                        let mut foot_target = stance_spot.lerp(cheek_target, reach_u) + arc_off;
                        // Guarantee foot never dips below perch surface during lift/set-down.
                        let min_y = self.ground_y;
                        let cur_y = foot_target.dot(up);
                        if cur_y < min_y {
                            foot_target += up * (min_y - cur_y);
                        }
                        // Smoothly cross-fade left ankle sole-plane leveling out at lift-off and
                        // back in before touchdown so the ankle never pops across contact transitions.
                        let ankle_lvl_w = 1.0
                            - smootherstep(t, t_shift_end, t_shift_end + 0.25)
                                * (1.0 - smootherstep(t, t_foot_down - 0.25, t_foot_down));
                        // Curl before IK: if the chain ends at a claw, curling
                        // after solving moves the very point that was constrained.
                        if let Some((_, leg_toes)) = self.toes.first() {
                            let curl = if cfg.scratch_profile {
                                (22.0 * reach_u + 20.0 * press_pulse).to_radians()
                            } else {
                                (32.0 * reach_u + 12.0 * press_pulse).to_radians()
                            };
                            for toe in leg_toes {
                                for &tj in &toe.joints {
                                    rotate_rest(
                                        &self.rest_rot,
                                        &mut pose,
                                        tj,
                                        Quat::from_axis_angle(toe.curl_axis, curl),
                                    );
                                }
                            }
                        }
                        let leg = self.ik_legs[0];
                        let fl_left = self.foot_levels.first().and_then(|o| *o);
                        let pole = if cfg.scratch_profile {
                            (left * 0.68 + fwd * 0.64 + up * 0.35).normalize()
                        } else {
                            (left * 0.72 + fwd * 0.58 + up * 0.38).normalize()
                        };
                        let pole_w = smootherstep(reach_u, 0.0, 0.45);
                        let soften_target = |pose: &Pose| {
                            let world = rig.world(pose);
                            let [hip, knee, claw] = leg.map(|j| world[j].w_axis.truncate());
                            soften_scratch_reach(
                                hip,
                                foot_target,
                                hip.distance(knee),
                                knee.distance(claw),
                                self.leg_reaches[0],
                            )
                        };
                        if let Some(fl) = fl_left {
                            // Same solver as the planted path (rigid `[hip, knee, ankle]` chain with the
                            // foot at an explicit world basis), so lift-off and set-down are continuous:
                            // at `ankle_lvl_w = 1` and the stance spot this reproduces the planted pose.
                            // The foot basis blends from the orientation the leg carries (its own local
                            // rotation under the solved parents) to the frozen planted basis.
                            let foot = fl.foot_node;
                            self.apply_toe_conform(&mut pose, 0, ankle_lvl_w);
                            let carried_local = pose.0[foot].r;
                            let b_full = self.full_planted_basis(&rig.world(&pose), &fl);
                            // Knee plane: first the planted pole (as the planted solve), then a
                            // `pole_w` share of the remaining twist toward the scratch pole; later
                            // passes keep that plane. `pole_w = 0` reproduces the planted pose.
                            let planted_pole = self
                                .knee_poles
                                .first()
                                .copied()
                                .filter(|p| p.length_squared() > 1e-12);
                            for iter in 0..4 {
                                pose.0[foot].r = carried_local;
                                let world = rig.world(&pose);
                                let b_free = orthonormal(Mat3::from_mat4(world[foot]));
                                let b_target = blend_basis(b_free, b_full, ankle_lvl_w);
                                let ft = soften_target(&pose);
                                let pole_pass = match (iter, planted_pole) {
                                    (0, Some(p0)) => Some((p0, 1.0)),
                                    (0, None) | (1, Some(_)) => Some((pole, pole_w)),
                                    _ => None,
                                };
                                self.place_foot_with_basis(
                                    rig, &mut pose, leg, &fl, ft, b_target, pole_pass,
                                );
                            }
                        } else {
                            let ft = soften_target(&pose);
                            self.leg_ik(rig, &mut pose, leg, ft, Some((pole, pole_w)));
                        }
                    }
                    ScratchEffector::WingThumbLeft => {
                        let reach_u = smootherstep(t, t_shift_end, t_contact_start)
                            * (1.0 - smootherstep(t, t_contact_end, t_foot_down));
                        if reach_u > 1e-4
                            && let Some(wing) = self.wings.first()
                            && wing.arm.len() >= 3
                        {
                            let n = wing.arm.len();
                            let chain = [wing.arm[n - 3], wing.arm[n - 2], wing.arm[n - 1]];
                            let w = rig.world(&pose);
                            let cur_tip = w[chain[2]].w_axis.truncate();
                            let cheek_target =
                                self.head_cheek_target(&w, head_j, stroke_offset, press_pulse);
                            let target = cur_tip.lerp(cheek_target, reach_u);
                            let pole = (left * 0.85 - up * 0.45 - fwd * 0.25).normalize();
                            let pole_w = smootherstep(reach_u, 0.0, 0.45);
                            self.leg_ik(rig, &mut pose, chain, target, Some((pole, pole_w)));
                        }
                    }
                    _ => {}
                }
                pose
            }

            PerchActKind::HeadShake => {
                // 4-5 Hz (default 4.5 Hz), 3-4 cycles (default 3.75 -> 3.5 cycles > 4 deg), decaying, mostly roll, neck follows!
                let d = cfg.shake_duration_s;
                let t_start = 0.22f32;
                let active_dur = cfg.shake_cycles / cfg.shake_hz; // ~0.833 s
                let t_end = (t_start + active_dur).min(d - 0.15);

                // Slight anticipation cock before shake starts, then crisp ramp-in and exponential decay.
                let antic = smootherstep(t, 0.04, 0.16) * (1.0 - smootherstep(t, 0.16, 0.28));
                let body_brace =
                    smootherstep(t, 0.06, 0.24) * (1.0 - smootherstep(t, t_end + 0.05, d - 0.10));
                // Slow torso pitch brace envelope so body pitch accel stays <= 35 deg/s^2 (< 60 limit).
                let body_brace_pitch =
                    smootherstep(t, 0.04, 0.55) * (1.0 - smootherstep(t, t_end + 0.05, d - 0.06));

                // Subtle shoulder/wing bristle during the shake.
                let shake_env_body = if t > t_start && t < t_end + 0.10 {
                    let dt_s = t - t_start;
                    let attack = smootherstep(dt_s, 0.0, 0.06);
                    let decay = (-2.1 * dt_s).exp();
                    let fade_out = 1.0 - smootherstep(t, t_end - 0.12, t_end + 0.10);
                    attack * decay * fade_out
                } else {
                    0.0
                };
                let body_roll = -3.5
                    * shake_env_body
                    * (std::f32::consts::TAU * cfg.shake_hz * (t - t_start) - 0.6).sin();
                let wing_bristle = 5.5
                    * shake_env_body
                    * (std::f32::consts::TAU * cfg.shake_hz * (t - t_start) - 0.8).sin();

                let mut pose = self.base_perch_pose_no_ik(
                    rig,
                    cfg,
                    -1.2 * body_brace_pitch,
                    body_roll,
                    0.0,
                    1.0,
                    [1.0 - 0.08 * body_brace, 1.0 - 0.08 * body_brace],
                    [wing_bristle, -wing_bristle],
                    [0.0, 0.0],
                    42.0,
                );

                // Travelling wave: head leads roll shake and neck vertebrae follow with progressive
                // phase lag and graded amplitude down to the chest so the whole neck reads organically.
                let shake_signal = |t_local: f32| -> f32 {
                    if t_local <= 0.0 || t_local >= active_dur {
                        return 0.0;
                    }
                    let attack = smootherstep(t_local, 0.0, 0.05);
                    let decay = (-2.05 * t_local).exp();
                    let fade = 1.0 - smootherstep(t_local, active_dur - 0.14, active_dur);
                    attack * decay * fade * (std::f32::consts::TAU * cfg.shake_hz * t_local).sin()
                };

                let n = self.map.neck.len();
                // Neck follows head: upper neck lags slightly behind head, lower neck lags more,
                // with graded amplitude so head roll leads clearly and neck whips organically behind.
                for (k, &j) in self.map.neck.iter().enumerate() {
                    let dist_from_head = (n - k) as f32;
                    let lag_s = 0.032 * dist_from_head;
                    let s = shake_signal(t - t_start - lag_s);
                    let amp_frac = (k as f32 + 1.0) / (n as f32 + 1.0);
                    let roll_deg = 14.0 * amp_frac * s + 3.0 * amp_frac * antic;
                    let yaw_deg = 3.0 * amp_frac * s;
                    let pitch_deg = 2.0 * body_brace / n.max(1) as f32;
                    let q = Quat::from_axis_angle(fwd, roll_deg.to_radians())
                        * Quat::from_axis_angle(up, yaw_deg.to_radians())
                        * Quat::from_axis_angle(left, pitch_deg.to_radians());
                    rotate_rest(&self.rest_rot, &mut pose, j, q);
                }
                if let Some(h) = self.map.head {
                    let s = shake_signal(t - t_start);
                    let roll_deg = 36.0 * s + 8.0 * antic;
                    let yaw_deg = 7.0 * s;
                    let pitch_deg = 2.0 * s.abs() + 4.0 * antic;
                    let q = Quat::from_axis_angle(fwd, roll_deg.to_radians())
                        * Quat::from_axis_angle(up, yaw_deg.to_radians())
                        * Quat::from_axis_angle(left, pitch_deg.to_radians());
                    rotate_rest(&self.rest_rot, &mut pose, h, q);
                }
                if let Some(&chest) = self.map.spine.last() {
                    let s = shake_signal(t - t_start - 0.10);
                    rotate_rest(
                        &self.rest_rot,
                        &mut pose,
                        chest,
                        Quat::from_axis_angle(fwd, (4.5 * s).to_radians()),
                    );
                }

                self.apply_stance_ik(rig, &mut pose, 0.03 * body_brace, Vec3::ZERO, &[true, true]);
                pose
            }
        }
    }
}

fn round5(v: f32) -> f32 {
    (v * 100_000.0).round() / 100_000.0
}

/// Build the unequal-stroke schedule (`(start_s, end_s, amplitude)`) and contact end time.
/// First two strokes are strong (`1.00`, `0.94`), followed by lighter strokes (`0.72`..`0.65`)
/// with a natural half-beat pause before the final two strokes when `stroke_count >= 5`.
pub(crate) fn scratch_stroke_schedule(
    contact_start: f32,
    stroke_hz: f32,
    stroke_count: usize,
) -> (Vec<(f32, f32, f32)>, f32) {
    let n = stroke_count.max(1);
    let period = 1.0 / stroke_hz.max(0.5);
    let pause_before = if n >= 5 { Some(n - 2) } else { None };
    let mut t = contact_start;
    let mut strokes = Vec::with_capacity(n);
    for k in 0..n {
        if pause_before == Some(k) {
            t += 0.5 * period;
        }
        let amp = match k {
            0 => 1.00,
            1 => 0.94,
            2 => 0.72,
            3 => {
                if n == 4 {
                    0.68
                } else {
                    0.76
                }
            }
            4 => 0.65,
            _ => 0.60,
        };
        strokes.push((t, t + period, amp));
        t += period;
    }
    (strokes, t)
}

/// Evaluate the scratch stroke waveform at `t`:
/// - `stroke_offset`: `-0.45` near jaw at rest/pause, sweeping to `-0.45 + 1.45 * amp` behind ear
///   with zero velocity at stroke boundaries and across the half-beat pause.
/// - `press_pulse`: `[0, amp]` smooth cheek press-in pulse.
/// - `sway_rhythm`: bipolar `[-0.81 * amp, +0.81 * amp]` rhythmic drive for head sway & after-shocks.
fn eval_scratch_rhythm(
    t: f32,
    contact_start: f32,
    stroke_hz: f32,
    stroke_count: usize,
) -> (f32, f32, f32) {
    let (strokes, _) = super::scratch_stroke_schedule(contact_start, stroke_hz, stroke_count);
    for &(s0, s1, amp) in &strokes {
        if t >= s0 && t <= s1 {
            let u = ((t - s0) / (s1 - s0).max(1e-6)).clamp(0.0, 1.0);
            let rake = 0.5 * (1.0 - (std::f32::consts::TAU * u).cos());
            let stroke_offset = -0.45 + 1.45 * amp * rake;
            let press_pulse = amp * rake;
            let sway_rhythm = amp
                * (std::f32::consts::TAU * u).sin()
                * (0.25 + 0.75 * (std::f32::consts::PI * u).sin());
            return (stroke_offset, press_pulse, sway_rhythm);
        }
    }
    (-0.45, 0.0, 0.0)
}

/// Bake one independent perched act clip into a standalone [`PerchActClip`] (without mesh vertices).
pub fn bake_perch_act(
    rig: &Rig,
    map: Resolved,
    act: PerchActKind,
    asset: &str,
    skeleton_map_path: &str,
    cfg: &PerchActConfig,
) -> Result<PerchActClip> {
    bake_perch_act_with_mesh(rig, None, map, act, asset, skeleton_map_path, cfg)
}

/// Bake one independent perched act clip using optional `mesh` vertices so planted feet level
/// flat against their physical talon-tip sole planes.
pub fn bake_perch_act_with_mesh(
    rig: &Rig,
    mesh: Option<&crate::mesh::Mesh>,
    map: Resolved,
    act: PerchActKind,
    asset: &str,
    skeleton_map_path: &str,
    cfg: &PerchActConfig,
) -> Result<PerchActClip> {
    let info = PerchRigInfo::analyze_with_mesh(rig, mesh, map, cfg)?;
    let duration_s = match act {
        PerchActKind::Crouch => cfg.crouch_duration_s,
        PerchActKind::LookAround => cfg.look_duration_s,
        PerchActKind::HeadScratch => cfg.scratch_duration_s,
        PerchActKind::HeadShake => cfg.shake_duration_s,
    };
    let anatomy = if act == PerchActKind::HeadScratch {
        Some(info.analyze_scratch_anatomy(rig, cfg))
    } else {
        None
    };

    let hz = cfg.sample_hz.max(30.0);
    let steps = (duration_s * hz).round().max(2.0) as usize;
    let mut times = Vec::with_capacity(steps + 1);
    let mut poses = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = if i == steps {
            duration_s
        } else {
            i as f32 / hz
        };
        times.push(round5(t));
        poses.push(info.sample_act_pose(rig, cfg, act, anatomy.as_ref(), t));
    }
    info.ensure_no_ik_refusals(&format!("`{}` bake", act.as_str()))?;

    // Build named tracks for every joint that differs from the bind pose; collapse constant tracks
    // to 2 endpoints `[0, duration]` so files stay compact while dynamic tracks keep full 60 Hz fidelity.
    let mut tracks = Vec::new();
    for (ni, node) in rig.nodes.iter().enumerate() {
        if node.name.is_empty() {
            continue;
        }
        // Translation track.
        let t_diff = poses
            .iter()
            .any(|p| p.0[ni].t.distance(node.translation) > 1e-5);
        if t_diff {
            let t_const = poses
                .iter()
                .all(|p| p.0[ni].t.distance(poses[0].0[ni].t) <= 1e-6);
            if t_const {
                let v = poses[0].0[ni].t;
                tracks.push(NamedTrack {
                    node: node.name.clone(),
                    property: Property::Translation,
                    interpolation: Interpolation::Linear,
                    times: vec![0.0, round5(duration_s)],
                    values: vec![
                        [round5(v.x), round5(v.y), round5(v.z), 0.0],
                        [round5(v.x), round5(v.y), round5(v.z), 0.0],
                    ],
                });
            } else {
                tracks.push(NamedTrack {
                    node: node.name.clone(),
                    property: Property::Translation,
                    interpolation: Interpolation::Linear,
                    times: times.clone(),
                    values: poses
                        .iter()
                        .map(|p| {
                            let v = p.0[ni].t;
                            [round5(v.x), round5(v.y), round5(v.z), 0.0]
                        })
                        .collect(),
                });
            }
        }

        // Rotation track (sign-continuous quaternion hemisphere so slerp always takes the short arc).
        let r_diff = poses
            .iter()
            .any(|p| p.0[ni].r.dot(node.rotation).abs() < 0.999999);
        if r_diff {
            let r_const = poses
                .iter()
                .all(|p| p.0[ni].r.dot(poses[0].0[ni].r).abs() >= 0.9999995);
            if r_const {
                let q = poses[0].0[ni].r.normalize();
                let a = [round5(q.x), round5(q.y), round5(q.z), round5(q.w)];
                tracks.push(NamedTrack {
                    node: node.name.clone(),
                    property: Property::Rotation,
                    interpolation: Interpolation::Linear,
                    times: vec![0.0, round5(duration_s)],
                    values: vec![a, a],
                });
            } else {
                let mut prev_q = poses[0].0[ni].r.normalize();
                let mut vals = Vec::with_capacity(poses.len());
                for p in &poses {
                    let mut q = p.0[ni].r.normalize();
                    if q.dot(prev_q) < 0.0 {
                        q = -q;
                    }
                    prev_q = q;
                    vals.push([round5(q.x), round5(q.y), round5(q.z), round5(q.w)]);
                }
                tracks.push(NamedTrack {
                    node: node.name.clone(),
                    property: Property::Rotation,
                    interpolation: Interpolation::Linear,
                    times: times.clone(),
                    values: vals,
                });
            }
        }
    }

    // Planted-foot windows & phase/contact markers.
    let (planted_windows, markers) =
        build_markers_and_contacts(act, duration_s, anatomy.as_ref(), cfg);

    Ok(PerchActClip {
        schema: CLIP_SCHEMA.to_string(),
        name: format!("dragon_perch_{}", act.as_str()),
        act,
        asset: asset.to_string(),
        skeleton_map: skeleton_map_path.to_string(),
        duration_s,
        sample_hz: hz,
        looping: false,
        ground_y_rig: round5(info.ground_y),
        stance_rig: info
            .stance
            .iter()
            .map(|v| [round5(v.x), round5(v.y), round5(v.z)])
            .collect(),
        scratch_anatomy: anatomy,
        planted_windows,
        markers,
        tracks,
    })
}

fn build_markers_and_contacts(
    act: PerchActKind,
    dur: f32,
    anatomy: Option<&ScratchAnatomy>,
    cfg: &PerchActConfig,
) -> (Vec<PlantedWindow>, Vec<PhaseMarker>) {
    match act {
        PerchActKind::Crouch => (
            vec![
                PlantedWindow {
                    foot: 0,
                    start_s: 0.0,
                    end_s: dur,
                },
                PlantedWindow {
                    foot: 1,
                    start_s: 0.0,
                    end_s: dur,
                },
            ],
            vec![
                PhaseMarker {
                    time_s: 0.08,
                    label: "CROUCH_START".into(),
                    kind: MarkerKind::Phase,
                },
                PhaseMarker {
                    time_s: 1.15,
                    label: "HOLD_START".into(),
                    kind: MarkerKind::HoldStart,
                },
                PhaseMarker {
                    time_s: 1.85,
                    label: "HOLD_END".into(),
                    kind: MarkerKind::HoldEnd,
                },
                PhaseMarker {
                    time_s: dur - 0.08,
                    label: "RECOVERED".into(),
                    kind: MarkerKind::Phase,
                },
            ],
        ),
        PerchActKind::LookAround => (
            vec![
                PlantedWindow {
                    foot: 0,
                    start_s: 0.0,
                    end_s: dur,
                },
                PlantedWindow {
                    foot: 1,
                    start_s: 0.0,
                    end_s: dur,
                },
            ],
            vec![
                PhaseMarker {
                    time_s: 0.30,
                    label: "TURN_LEFT".into(),
                    kind: MarkerKind::Phase,
                },
                PhaseMarker {
                    time_s: 0.95,
                    label: "HOLD_L_START".into(),
                    kind: MarkerKind::HoldStart,
                },
                PhaseMarker {
                    time_s: 2.05,
                    label: "HOLD_L_END".into(),
                    kind: MarkerKind::HoldEnd,
                },
                PhaseMarker {
                    time_s: 2.90,
                    label: "HOLD_R_START".into(),
                    kind: MarkerKind::HoldStart,
                },
                PhaseMarker {
                    time_s: 3.95,
                    label: "HOLD_R_END".into(),
                    kind: MarkerKind::HoldEnd,
                },
                PhaseMarker {
                    time_s: 4.95,
                    label: "CENTER".into(),
                    kind: MarkerKind::Phase,
                },
            ],
        ),
        PerchActKind::HeadScratch => {
            let anat = anatomy.expect("scratch anatomy");
            let mut planted = vec![PlantedWindow {
                foot: 1,
                start_s: 0.0,
                end_s: dur,
            }];
            if anat.effector == ScratchEffector::HindFootLeft {
                planted.push(PlantedWindow {
                    foot: 0,
                    start_s: 0.0,
                    end_s: anat.foot_lift_s - 0.02,
                });
                planted.push(PlantedWindow {
                    foot: 0,
                    start_s: anat.foot_down_s + 0.02,
                    end_s: dur,
                });
            } else {
                planted.push(PlantedWindow {
                    foot: 0,
                    start_s: 0.0,
                    end_s: dur,
                });
            }
            let mut markers = vec![
                PhaseMarker {
                    time_s: 0.05,
                    label: "WEIGHT_SHIFT".into(),
                    kind: MarkerKind::WeightShift,
                },
                PhaseMarker {
                    time_s: anat.foot_lift_s,
                    label: "FOOT_LIFT".into(),
                    kind: MarkerKind::FootLift,
                },
                PhaseMarker {
                    time_s: anat.contact_window_s[0],
                    label: "CLAW_CONTACT".into(),
                    kind: MarkerKind::ClawContactStart,
                },
            ];
            let (strokes, _) = scratch_stroke_schedule(
                anat.contact_window_s[0],
                anat.stroke_hz,
                anat.stroke_count,
            );
            for (k, &(s0, s1, _)) in strokes.iter().enumerate() {
                let tp = 0.5 * (s0 + s1);
                markers.push(PhaseMarker {
                    time_s: round5(tp),
                    label: format!("STROKE_{}", k + 1),
                    kind: MarkerKind::ClawStrokePeak,
                });
            }
            markers.push(PhaseMarker {
                time_s: anat.contact_window_s[1],
                label: "CONTACT_END".into(),
                kind: MarkerKind::ClawContactEnd,
            });
            markers.push(PhaseMarker {
                time_s: anat.foot_down_s,
                label: "FOOT_DOWN".into(),
                kind: MarkerKind::FootDown,
            });
            markers.push(PhaseMarker {
                time_s: round5(dur - 0.10),
                label: "RECENTERED".into(),
                kind: MarkerKind::Phase,
            });
            (planted, markers)
        }
        PerchActKind::HeadShake => {
            let t_start = 0.22;
            let mut markers = vec![
                PhaseMarker {
                    time_s: 0.04,
                    label: "ANTIC".into(),
                    kind: MarkerKind::Phase,
                },
                PhaseMarker {
                    time_s: t_start,
                    label: "SHAKE_START".into(),
                    kind: MarkerKind::Phase,
                },
            ];
            let cycles = cfg.shake_cycles.floor() as usize;
            for k in 0..cycles {
                let tp = t_start + (k as f32 + 0.25) / cfg.shake_hz;
                markers.push(PhaseMarker {
                    time_s: round5(tp),
                    label: format!("CYCLE_{}", k + 1),
                    kind: MarkerKind::ShakePeak,
                });
            }
            markers.push(PhaseMarker {
                time_s: round5(dur - 0.12),
                label: "SETTLED".into(),
                kind: MarkerKind::Phase,
            });
            (
                vec![
                    PlantedWindow {
                        foot: 0,
                        start_s: 0.0,
                        end_s: dur,
                    },
                    PlantedWindow {
                        foot: 1,
                        start_s: 0.0,
                        end_s: dur,
                    },
                ],
                markers,
            )
        }
    }
}
