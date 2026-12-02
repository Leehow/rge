use super::bake::{PerchActConfig, PerchRigInfo};
use super::clip::{PerchActClip, PerchActKind, ScratchEffector};
use super::contact::{orthonormal, skin_vertex_rig};
use crate::animation::{Pose, Rig};
use crate::skeleton::Resolved;
use anyhow::{Context, Result};
use glam::{Mat3, Mat4, Vec3};
use serde::{Deserialize, Serialize};

/// Forward-most head/jaw point in rig space. The merlon clearance lint uses this as the snout
/// tip. Without head-weighted vertices, falls back to the head bone plus `1.8 * head_radius`
/// along the posed head forward.
pub fn head_snout_tip_rig(
    rig: &Rig,
    mesh: &crate::mesh::Mesh,
    info: &PerchRigInfo,
    pose: &Pose,
) -> Vec3 {
    let head = info
        .map
        .head
        .or(info.map.neck.last().copied())
        .unwrap_or(info.body_node);
    let world = rig.world(pose);
    let h_rot = orthonormal(Mat3::from_mat4(world[head]))
        * orthonormal(Mat3::from_mat4(info.rest_world[head])).inverse();
    let fwd = (h_rot * info.map.forward).normalize_or(info.map.forward);
    let origin = world[head].w_axis.truncate();
    let fallback = origin + fwd * (1.8 * info.head_radius.max(0.05));
    let pal_of = |node: usize| -> Option<usize> {
        rig.bindings
            .iter()
            .position(|(n, _)| *n == node)
            .map(|i| i + 1)
    };
    let Some(head_pal) = pal_of(head) else {
        return fallback;
    };
    let jaw_pal = info.jaw_node.and_then(pal_of);
    let pal = rig.palette_of(pose);
    let mut best_d = f32::NEG_INFINITY;
    let mut best = fallback;
    for part in &mesh.parts {
        for v in &part.vertices {
            let mut wt = 0.0f32;
            for k in 0..4 {
                let ji = v.joints[k] as usize;
                if ji == head_pal || jaw_pal == Some(ji) {
                    wt += v.weights[k];
                }
            }
            if wt < 0.55 {
                continue;
            }
            let p = skin_vertex_rig(rig, &pal, v);
            let d = (p - origin).dot(fwd);
            if d > best_d {
                best_d = d;
                best = p;
            }
        }
    }
    best
}

impl PerchRigInfo {
    /// Lint's claw-to-cheek distance in metres at an already sampled pose.
    /// This measures the effector joint to the rig-defined cheek landmark, not
    /// nearest surface distance between the skinned meshes.
    pub fn scratch_claw_to_cheek_m(
        &self,
        rig: &Rig,
        pose: &Pose,
        effector: ScratchEffector,
        actor_scale: f32,
    ) -> f32 {
        let world = rig.world(pose);
        let head_j = self
            .map
            .head
            .or(self.map.neck.last().copied())
            .unwrap_or(self.body_node);
        let (cheek, _, _) = self.head_cheek_frame(&world, head_j);
        self.scratch_claw_position(&world, effector).distance(cheek) * actor_scale
    }
}

// ============================================================================
// Perch-Act Lints (planted foot speed, claw-to-head distance, limb limits,
// no self-intersection, plus act-specific behavioral assertions)
// ============================================================================

/// Lint thresholds for perched act clips (world metres at `actor_scale`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PerchActLintLimits {
    /// Maximum allowed planted foot speed (m/s) — brief: `< 0.05 m/s`.
    pub max_planted_foot_speed_m_s: f32,
    /// Maximum vertical error of a planted foot from the perch surface (m).
    pub max_foot_surface_err_m: f32,
    /// Maximum foot penetration below perch surface (m, positive magnitude).
    pub max_foot_below_m: f32,
    /// Maximum hip-to-foot ratio over two-bone leg reach (no hyperextension).
    pub max_hip_foot_ratio: f32,
    /// Allowed knee/hock interior bend angle range (degrees).
    pub knee_angle_deg_range: [f32; 2],
    /// Maximum per-vertebra neck angular deviation from bind/perch (degrees).
    pub max_neck_joint_deg: f32,
    /// Maximum joint second-difference pose pop (fraction of wingspan per 60 Hz sample).
    pub max_pose_pop_spans: f32,
    /// Maximum seam mismatch at t=0 and t=duration vs settled perch pose (fraction of wingspan).
    pub max_seam_err_spans: f32,
    /// Claw-to-cheek surface distance ceiling during head scratch (fraction of head radius;
    /// e.g. 0.45 means claw sits within 0.45 * head_radius of the cheek surface).
    pub max_claw_to_cheek_head_radii: f32,
    /// Minimum claw-to-head-bone distance (fraction of head radius; prevents piercing skull core).
    pub min_claw_to_skull_head_radii: f32,
    /// Minimum required clearance (m) between non-adjacent limb capsules (`>= 0` = no intersection).
    pub min_self_clearance_m: f32,
    /// Maximum body pitch rate (deg/s) matching `anim_lint` v7/v8 non-flare gate (`<= 30.0`).
    pub max_body_pitch_rate_deg_s: f32,
    /// Maximum 0.05 s body pitch acceleration (deg/s^2) matching `anim_lint` v8 R1 gate (`<= 60.0`).
    pub max_body_pitch_accel_deg_s2: f32,
}

impl Default for PerchActLintLimits {
    fn default() -> Self {
        Self {
            max_planted_foot_speed_m_s: 0.05,
            max_foot_surface_err_m: 0.02,
            max_foot_below_m: 0.005,
            max_hip_foot_ratio: 1.005,
            knee_angle_deg_range: [20.0, 172.0],
            max_neck_joint_deg: 42.0,
            max_pose_pop_spans: 0.03,
            max_seam_err_spans: 0.005,
            max_claw_to_cheek_head_radii: 0.45,
            min_claw_to_skull_head_radii: 0.65,
            min_self_clearance_m: 0.03,
            max_body_pitch_rate_deg_s: 30.0,
            max_body_pitch_accel_deg_s2: 60.0,
        }
    }
}

/// Per-frame trace of a perched act clip (for CPU joint-curve plots and inspection).
#[derive(Clone, Debug, Serialize)]
pub struct PerchActSample {
    pub t: f32,
    pub pelvis_dy_m: f32,
    pub weight_shift_m: f32,
    pub body_pitch_deg: f32,
    pub body_roll_deg: f32,
    pub head_yaw_deg: f32,
    pub head_pitch_deg: f32,
    pub head_roll_deg: f32,
    pub neck_mid_roll_deg: f32,
    pub tail_yaw_deg: f32,
    pub foot_l_h_m: f32,
    pub foot_r_h_m: f32,
    pub foot_l_speed_m_s: f32,
    pub foot_r_speed_m_s: f32,
    pub claw_to_cheek_m: f32,
    pub claw_to_head_m: f32,
    pub claw_h_m: f32,
    pub stroke_tangent_m: f32,
    pub min_clearance_m: f32,
    pub min_clearance_pair: String,
    pub left_planted: bool,
    pub right_planted: bool,
    pub claw_contact: bool,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct ScratchMetrics {
    pub effector: String,
    pub has_eyelids: bool,
    pub weight_shift_before_lift: bool,
    pub weight_shift_peak_m: f32,
    pub min_claw_to_cheek_m: f32,
    pub mean_contact_claw_to_cheek_m: f32,
    pub min_claw_to_skull_m: f32,
    pub head_radius_m: f32,
    pub stroke_count: usize,
    pub stroke_hz_measured: f32,
    pub stroke_peak_times_s: Vec<f32>,
    pub stroke_travels_m: Vec<f32>,
    pub mean_stroke_travel_m: f32,
    pub max_stroke_travel_m: f32,
    pub first_two_stronger: bool,
    pub head_press_roll_deg: f32,
    pub head_roll_sway_amp_deg: f32,
    /// Smallest |head roll| during the contact window (degrees). A bird scratch holds a side tilt.
    pub head_side_tilt_deg: f32,
    /// Largest head pitch during contact (degrees, positive = snout down relative to the body).
    pub head_pitch_max_deg: f32,
    /// Contact-window length (seconds). Four quick scratches must finish inside 1 s.
    pub stroke_burst_s: f32,
    pub body_aftershock_deg: f32,
    pub tail_counterbalance_deg: f32,
    pub tail_aftershock_deg: f32,
    pub foot_return_err_m: f32,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct ShakeMetrics {
    pub head_roll_peak_deg: f32,
    pub head_roll_rms_deg: f32,
    pub head_yaw_rms_deg: f32,
    pub head_pitch_rms_deg: f32,
    pub roll_dominance_ratio: f32,
    pub measured_hz: f32,
    pub measured_cycles: f32,
    pub peak_decay_ratio: f32,
    pub neck_follow_lag_s: f32,
    pub neck_follow_ratio: f32,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct LookAroundMetrics {
    pub head_yaw_range_deg: f32,
    pub hold_count: usize,
    pub hold_durations_s: Vec<f32>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct CrouchMetrics {
    pub max_hip_drop_m: f32,
    pub max_hip_drop_leg_frac: f32,
    pub hold_duration_s: f32,
}

#[derive(Clone, Debug, Serialize)]
pub struct PerchActLintReport {
    pub name: String,
    pub act: PerchActKind,
    pub duration_s: f32,
    pub sample_count: usize,
    pub actor_scale: f32,
    pub pass: bool,
    pub failures: Vec<String>,
    pub worst_planted_foot_speed_m_s: f32,
    pub worst_foot_surface_err_m: f32,
    pub min_foot_h_m: f32,
    pub worst_hip_foot_ratio: f32,
    pub min_knee_angle_deg: f32,
    pub max_knee_angle_deg: f32,
    pub worst_neck_joint_deg: f32,
    pub worst_pose_pop_spans: f32,
    /// Clip time (s) and joint name of the worst pose pop.
    pub worst_pose_pop_t_s: f32,
    pub worst_pose_pop_joint: String,
    pub worst_body_pitch_rate_deg_s: f32,
    pub worst_body_pitch_accel_deg_s2: f32,
    pub seam_start_spans: f32,
    pub seam_end_spans: f32,
    pub min_self_clearance_m: f32,
    pub worst_clearance_pair: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crouch: Option<CrouchMetrics>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub look_around: Option<LookAroundMetrics>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head_scratch: Option<ScratchMetrics>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head_shake: Option<ShakeMetrics>,
}

/// Shortest distance between two 3D line segments `a0-a1` and `b0-b1`.
fn segment_segment_distance(a0: Vec3, a1: Vec3, b0: Vec3, b1: Vec3) -> f32 {
    let u = a1 - a0;
    let v = b1 - b0;
    let w = a0 - b0;
    let a = u.dot(u);
    let b = u.dot(v);
    let c = v.dot(v);
    let d = u.dot(w);
    let e = v.dot(w);
    let denom = a * c - b * b;
    let (mut sn, mut sd);
    let (mut tn, mut td);
    if denom < 1e-8 {
        sn = 0.0;
        sd = 1.0;
        tn = e;
        td = c;
    } else {
        sd = denom;
        td = denom;
        sn = b * e - c * d;
        tn = a * e - b * d;
        if sn < 0.0 {
            sn = 0.0;
            tn = e;
            td = c;
        } else if sn > sd {
            sn = sd;
            tn = e + b;
            td = c;
        }
    }

    if tn < 0.0 {
        tn = 0.0;
        if -d < 0.0 {
            sn = 0.0;
        } else if -d > a {
            sn = sd;
        } else {
            sn = -d;
            sd = a;
        }
    } else if tn > td {
        tn = td;
        if -d + b < 0.0 {
            sn = 0.0;
        } else if -d + b > a {
            sn = sd;
        } else {
            sn = -d + b;
            sd = a;
        }
    }

    let sc = if sn.abs() < 1e-8 {
        0.0
    } else {
        sn / sd.max(1e-8)
    };
    let tc = if tn.abs() < 1e-8 {
        0.0
    } else {
        tn / td.max(1e-8)
    };
    (w + sc * u - tc * v).length()
}

struct Capsule {
    name: &'static str,
    group: u8, // capsules in the same group (or adjacent groups) are not tested against each other
    a: Vec3,
    b: Vec3,
    r: f32,
}

fn self_clearance_check(info: &PerchRigInfo, world: &[Mat4], scale: f32) -> (f32, String) {
    let pt = |j: usize| world[j].w_axis.truncate() * scale;
    let r_body = 0.036 * info.body_len * scale;
    let r_limb = 0.015 * info.body_len * scale;
    let r_wing = 0.016 * info.body_len * scale;
    let r_head = 0.65 * info.head_radius * scale;

    // Groups: 0=torso, 1=head, 2=left_leg_lower, 3=right_leg_lower, 4=left_wing_outer, 5=right_wing_outer, 6=tail
    let mut caps = Vec::new();
    if let Some(&chest) = info.map.spine.last() {
        caps.push(Capsule {
            name: "torso",
            group: 0,
            a: pt(info.map.pelvis),
            b: pt(chest),
            r: r_body,
        });
    }
    if let Some(head) = info.map.head {
        caps.push(Capsule {
            name: "skull_core",
            group: 1,
            a: pt(head),
            b: pt(head),
            r: r_head,
        });
    }
    for (li, leg) in info.ik_legs.iter().enumerate() {
        let g = if li == 0 { 2 } else { 3 };
        let name = if li == 0 {
            "leg_l_lower"
        } else {
            "leg_r_lower"
        };
        caps.push(Capsule {
            name,
            group: g,
            a: pt(leg[1]),
            b: pt(leg[2]),
            r: r_limb,
        });
    }
    for (wi, wing) in info.wings.iter().enumerate() {
        if wing.arm.len() >= 3 {
            let n = wing.arm.len();
            let g = if wi == 0 { 4 } else { 5 };
            let name = if wi == 0 {
                "wing_l_forearm"
            } else {
                "wing_r_forearm"
            };
            caps.push(Capsule {
                name,
                group: g,
                a: pt(wing.arm[n - 2]),
                b: pt(wing.arm[n - 1]),
                r: r_wing,
            });
        }
    }
    if info.map.tail.len() >= 4 {
        let mid = info.map.tail[info.map.tail.len() / 2];
        let tip = *info.map.tail.last().unwrap();
        caps.push(Capsule {
            name: "tail_outer",
            group: 6,
            a: pt(mid),
            b: pt(tip),
            r: r_limb,
        });
    }

    let mut min_clear = f32::INFINITY;
    let mut worst_pair = String::from("none");
    for i in 0..caps.len() {
        for j in (i + 1)..caps.len() {
            let (ca, cb) = (&caps[i], &caps[j]);
            if ca.group == cb.group {
                continue;
            }
            // Skip structurally adjacent pairs (torso vs adjacent tail root already uses tail_outer).
            let d = segment_segment_distance(ca.a, ca.b, cb.a, cb.b) - (ca.r + cb.r);
            if d < min_clear {
                min_clear = d;
                worst_pair = format!("{}-{}", ca.name, cb.name);
            }
        }
    }
    if !min_clear.is_finite() {
        min_clear = 1.0;
    }
    (min_clear, worst_pair)
}

/// Lint a loaded independent [`PerchActClip`] by compiling it into an [`crate::animation::Clip`],
/// sampling it purely via [`Rig::sample_clip`] at 60 Hz, and verifying all physical and behavioral rules.
pub fn lint_perch_act(
    rig: &Rig,
    map: Resolved,
    clip: &PerchActClip,
    actor_scale: f32,
    cfg: &PerchActConfig,
    limits: &PerchActLintLimits,
) -> Result<(PerchActLintReport, Vec<PerchActSample>)> {
    lint_perch_act_with_mesh(rig, None, map, clip, actor_scale, cfg, limits)
}

/// Lint a loaded independent [`PerchActClip`] using optional `mesh` vertices (matching
/// [`super::bake_perch_act_with_mesh`] seam and sole-plane baseline).
pub fn lint_perch_act_with_mesh(
    rig: &Rig,
    mesh: Option<&crate::mesh::Mesh>,
    map: Resolved,
    clip: &PerchActClip,
    actor_scale: f32,
    cfg: &PerchActConfig,
    limits: &PerchActLintLimits,
) -> Result<(PerchActLintReport, Vec<PerchActSample>)> {
    let info = PerchRigInfo::analyze_with_mesh(rig, mesh, map, cfg)?;
    let rig_clip = clip.to_rig_clip(rig)?;
    let mut eval_rig = rig.clone();
    eval_rig.driver = None;
    eval_rig.clips = vec![rig_clip];

    let settled_world = eval_rig.world(&info.settled_pose);
    let settled_pelvis = settled_world[info.map.pelvis].w_axis.truncate();
    let settled_pts: Vec<Vec3> = eval_rig
        .bindings
        .iter()
        .map(|&(j, _)| settled_world[j].w_axis.truncate())
        .collect();
    let joints: Vec<usize> = eval_rig.bindings.iter().map(|&(j, _)| j).collect();

    let up = info.map.up;
    let fwd = info.map.forward;
    let left = info.left;
    let head_j = info
        .map
        .head
        .or(info.map.neck.last().copied())
        .unwrap_or(info.body_node);
    let neck_mid_j = info
        .map
        .neck
        .get(info.map.neck.len() / 2)
        .copied()
        .unwrap_or(head_j);
    let span_m = info.wingspan * actor_scale;
    let head_r_m = info.head_radius * actor_scale;

    let dt = 1.0 / 60.0;
    let n_steps = (clip.duration_s / dt).round().max(2.0) as usize;
    let mut samples = Vec::with_capacity(n_steps + 1);

    let is_planted = |foot: usize, t: f32| -> bool {
        clip.planted_windows
            .iter()
            .any(|w| w.foot == foot && t >= w.start_s && t <= w.end_s)
    };
    let in_contact = |t: f32| -> bool {
        clip.scratch_anatomy
            .as_ref()
            .is_some_and(|a| t >= a.contact_window_s[0] && t <= a.contact_window_s[1])
    };

    let mut worst_planted_foot_speed_m_s = 0.0f32;
    let mut worst_foot_surface_err_m = 0.0f32;
    let mut min_foot_h_m = f32::INFINITY;
    let mut worst_hip_foot_ratio = 0.0f32;
    let mut min_knee_angle_deg = 180.0f32;
    let mut max_knee_angle_deg = 0.0f32;
    let mut worst_neck_joint_deg = 0.0f32;
    let mut worst_pose_pop_spans = 0.0f32;
    let mut worst_pose_pop_t_s = 0.0f32;
    let mut worst_pose_pop_joint = String::new();
    let mut worst_body_pitch_rate_deg_s = 0.0f32;
    let mut worst_body_pitch_accel_deg_s2 = 0.0f32;
    let mut min_self_clearance_m = f32::INFINITY;
    let mut worst_clearance_pair = String::from("none");

    // Spine axis matching `anim_lint.rs` (`tail_root -> neck_base` when aligned with rig forward).
    let spine_axis_nodes = {
        let a = info.map.tail.first().copied().unwrap_or(info.map.pelvis);
        let b = info
            .map
            .neck
            .first()
            .copied()
            .or(info.map.spine.last().copied());
        b.and_then(|b| {
            let d = (info.rest_world[b].w_axis.truncate() - info.rest_world[a].w_axis.truncate())
                .normalize_or_zero();
            (d.dot(fwd) > 30f32.to_radians().cos()).then_some((a, b))
        })
    };
    let mut axis_pitch_hist: Vec<f32> = Vec::with_capacity(n_steps + 1);
    let mut node_pitch_hist: Vec<f32> = Vec::with_capacity(n_steps + 1);

    let mut prev_pts: Option<Vec<Vec3>> = None;
    let mut prev2_pts: Option<Vec<Vec3>> = None;
    let mut prev_foot_pos: [Option<Vec3>; 2] = [None, None];
    let mut prev_planted: [bool; 2] = [false, false];

    let mut seam_start_spans = 0.0f32;
    let mut seam_end_spans = 0.0f32;

    let effector = clip
        .scratch_anatomy
        .as_ref()
        .map_or(ScratchEffector::HindFootLeft, |a| a.effector);

    for step in 0..=n_steps {
        let t = if step == n_steps {
            clip.duration_s
        } else {
            step as f32 * dt
        };
        let mut pose = eval_rig.rest_pose();
        eval_rig.sample_clip(0, t, &mut pose);
        let w = eval_rig.world(&pose);

        let cur_pts: Vec<Vec3> = joints.iter().map(|&j| w[j].w_axis.truncate()).collect();
        if step == 0 {
            seam_start_spans = cur_pts
                .iter()
                .zip(&settled_pts)
                .map(|(a, b)| a.distance(*b))
                .fold(0.0f32, f32::max)
                / info.wingspan.max(1e-6);
        }
        if step == n_steps {
            seam_end_spans = cur_pts
                .iter()
                .zip(&settled_pts)
                .map(|(a, b)| a.distance(*b))
                .fold(0.0f32, f32::max)
                / info.wingspan.max(1e-6);
        }
        if let (Some(p1), Some(p2)) = (&prev_pts, &prev2_pts) {
            let (pop_k, pop) = cur_pts
                .iter()
                .zip(p1)
                .zip(p2)
                .map(|((a, b), c)| (*a - 2.0 * *b + *c).length())
                .enumerate()
                .fold(
                    (0usize, 0.0f32),
                    |acc, (k, v)| if v > acc.1 { (k, v) } else { acc },
                );
            let pop = pop / info.wingspan.max(1e-6);
            if pop > worst_pose_pop_spans {
                worst_pose_pop_spans = pop;
                worst_pose_pop_t_s = t;
                worst_pose_pop_joint = eval_rig.nodes[joints[pop_k]].name.clone();
            }
        }

        // Body orientation & pelvis motion.
        let body_rot = orthonormal(Mat3::from_mat4(w[info.body_node]))
            * orthonormal(Mat3::from_mat4(info.rest_world[info.body_node])).inverse();
        let body_fwd = (body_rot * fwd).normalize();
        let body_up = (body_rot * up).normalize();
        let body_left = body_up.cross(body_fwd).normalize_or(left);
        let body_pitch_deg = body_fwd.dot(up).clamp(-1.0, 1.0).asin().to_degrees();
        let axis_pitch_deg = match spine_axis_nodes {
            Some((a, b)) => {
                let d = (w[b].w_axis.truncate() - w[a].w_axis.truncate()).normalize_or(body_fwd);
                d.dot(up).clamp(-1.0, 1.0).asin().to_degrees()
            }
            None => body_pitch_deg,
        };
        node_pitch_hist.push(body_pitch_deg);
        axis_pitch_hist.push(axis_pitch_deg);
        if node_pitch_hist.len() >= 2 {
            let n = node_pitch_hist.len();
            let r_node = (node_pitch_hist[n - 1] - node_pitch_hist[n - 2]).abs() / dt;
            let r_axis = (axis_pitch_hist[n - 1] - axis_pitch_hist[n - 2]).abs() / dt;
            worst_body_pitch_rate_deg_s = worst_body_pitch_rate_deg_s.max(r_node).max(r_axis);
        }
        if node_pitch_hist.len() >= 7 {
            let n = node_pitch_hist.len();
            let h3 = 3.0 * dt;
            let a_node = (node_pitch_hist[n - 1] - 2.0 * node_pitch_hist[n - 4]
                + node_pitch_hist[n - 7])
                .abs()
                / (h3 * h3);
            let a_axis = (axis_pitch_hist[n - 1] - 2.0 * axis_pitch_hist[n - 4]
                + axis_pitch_hist[n - 7])
                .abs()
                / (h3 * h3);
            worst_body_pitch_accel_deg_s2 = worst_body_pitch_accel_deg_s2.max(a_node).max(a_axis);
        }
        let up_ref = (up - body_fwd * body_fwd.dot(up)).normalize_or(up);
        let left_ref = up_ref.cross(body_fwd).normalize_or(body_left);
        let body_roll_deg = (-body_up.dot(left_ref))
            .atan2(body_up.dot(up_ref))
            .to_degrees();

        let pelvis_now = w[info.map.pelvis].w_axis.truncate();
        let pelvis_dy_m = (pelvis_now - settled_pelvis).dot(up) * actor_scale;
        // Weight shift positive toward right stance foot (-left).
        let weight_shift_m = (pelvis_now - settled_pelvis).dot(-left) * actor_scale;

        // Head orientation relative to body frame.
        let head_rot = orthonormal(Mat3::from_mat4(w[head_j]))
            * orthonormal(Mat3::from_mat4(info.rest_world[head_j])).inverse();
        let hf = (head_rot * fwd).normalize();
        let hu = (head_rot * up).normalize();
        let hl = hu.cross(hf).normalize_or(body_left);
        let head_yaw_deg = hf.dot(body_left).atan2(hf.dot(body_fwd)).to_degrees();
        let head_pitch_deg = (-hf.dot(body_up)).clamp(-1.0, 1.0).asin().to_degrees();
        let h_up_ref = (body_up - hf * hf.dot(body_up)).normalize_or(body_up);
        let h_left_ref = h_up_ref.cross(hf).normalize_or(hl);
        let head_roll_deg = (-hu.dot(h_left_ref)).atan2(hu.dot(h_up_ref)).to_degrees();

        // Mid-neck roll relative to body frame (for verifying neck follow-through in head shake).
        let nm_rot = orthonormal(Mat3::from_mat4(w[neck_mid_j]))
            * orthonormal(Mat3::from_mat4(info.rest_world[neck_mid_j])).inverse();
        let nm_f = (nm_rot * fwd).normalize();
        let nm_u = (nm_rot * up).normalize();
        let nm_up_ref = (body_up - nm_f * nm_f.dot(body_up)).normalize_or(body_up);
        let nm_left_ref = nm_up_ref.cross(nm_f).normalize_or(body_left);
        let neck_mid_roll_deg = (-nm_u.dot(nm_left_ref))
            .atan2(nm_u.dot(nm_up_ref))
            .to_degrees();

        // Distal tail lateral yaw relative to body frame (+deg = swung RIGHT to counterbalance).
        let tail_yaw_deg = if !info.map.tail.is_empty() {
            let ti = info.map.tail[(info.map.tail.len() * 3) / 4];
            let tv = w[ti].w_axis.truncate() - pelvis_now;
            let tv_flat = (tv - body_up * tv.dot(body_up)).normalize_or(-body_fwd);
            tv_flat
                .dot(-body_left)
                .atan2(tv_flat.dot(-body_fwd))
                .to_degrees()
        } else {
            0.0
        };

        // Per-joint neck limit check (deviation from rest local rotation).
        for &nj in &info.map.neck {
            let dq = eval_rig.nodes[nj].rotation.inverse() * pose.0[nj].r;
            let ang = 2.0 * dq.w.abs().clamp(0.0, 1.0).acos();
            worst_neck_joint_deg = worst_neck_joint_deg.max(ang.to_degrees());
        }

        // Leg kinematics, planted foot speeds, and surface contact.
        let mut foot_h = [0.0f32; 2];
        let mut foot_spd = [0.0f32; 2];
        let planted_now = [is_planted(0, t), is_planted(1, t)];
        for (li, &[a, b, c]) in info.ik_legs.iter().enumerate().take(2) {
            let (pa, pb, pc) = (
                w[a].w_axis.truncate(),
                w[b].w_axis.truncate(),
                w[c].w_axis.truncate(),
            );
            let ratio = pa.distance(pc) / info.leg_reaches[li].max(1e-6);
            worst_hip_foot_ratio = worst_hip_foot_ratio.max(ratio);
            let v1 = (pa - pb).normalize_or_zero();
            let v2 = (pc - pb).normalize_or_zero();
            if v1.length_squared() > 0.5 && v2.length_squared() > 0.5 {
                let knee_deg = v1.dot(v2).clamp(-1.0, 1.0).acos().to_degrees();
                min_knee_angle_deg = min_knee_angle_deg.min(knee_deg);
                max_knee_angle_deg = max_knee_angle_deg.max(knee_deg);
            }
            let h_m = (pc.dot(up) - clip.ground_y_rig) * actor_scale;
            foot_h[li] = h_m;
            min_foot_h_m = min_foot_h_m.min(h_m);
            if planted_now[li] {
                worst_foot_surface_err_m = worst_foot_surface_err_m.max(h_m.abs());
            }
            if let Some(prev_p) = prev_foot_pos[li] {
                let spd = pc.distance(prev_p) * actor_scale / dt;
                foot_spd[li] = spd;
                if planted_now[li] && prev_planted[li] {
                    worst_planted_foot_speed_m_s = worst_planted_foot_speed_m_s.max(spd);
                }
            }
            prev_foot_pos[li] = Some(pc);
            prev_planted[li] = planted_now[li];
        }

        // Claw-to-cheek & claw-to-head-bone distance (for head scratch).
        let claw_pos = info.scratch_claw_position(&w, effector);
        let (cheek_pt, cheek_tangent, _) = info.head_cheek_frame(&w, head_j);
        let claw_to_cheek_m = claw_pos.distance(cheek_pt) * actor_scale;
        let claw_to_head_m = claw_pos.distance(w[head_j].w_axis.truncate()) * actor_scale;
        let claw_h_m = (claw_pos.dot(up) - clip.ground_y_rig) * actor_scale;
        let stroke_tangent_m = (claw_pos - cheek_pt).dot(cheek_tangent) * actor_scale;

        // Self-intersection clearance check across non-adjacent limb capsules.
        let (clr_m, clr_pair) = self_clearance_check(&info, &w, actor_scale);
        if clr_m < min_self_clearance_m {
            min_self_clearance_m = clr_m;
            worst_clearance_pair = clr_pair.clone();
        }

        samples.push(PerchActSample {
            t,
            pelvis_dy_m,
            weight_shift_m,
            body_pitch_deg,
            body_roll_deg,
            head_yaw_deg,
            head_pitch_deg,
            head_roll_deg,
            neck_mid_roll_deg,
            tail_yaw_deg,
            foot_l_h_m: foot_h[0],
            foot_r_h_m: foot_h[1],
            foot_l_speed_m_s: foot_spd[0],
            foot_r_speed_m_s: foot_spd[1],
            claw_to_cheek_m,
            claw_to_head_m,
            claw_h_m,
            stroke_tangent_m,
            min_clearance_m: clr_m,
            min_clearance_pair: clr_pair,
            left_planted: planted_now[0],
            right_planted: planted_now[1],
            claw_contact: in_contact(t),
        });

        prev2_pts = prev_pts.take();
        prev_pts = Some(cur_pts);
    }

    let mut failures = Vec::new();
    if worst_planted_foot_speed_m_s >= limits.max_planted_foot_speed_m_s {
        failures.push(format!(
            "planted foot speed {:.4} m/s >= {:.3} m/s",
            worst_planted_foot_speed_m_s, limits.max_planted_foot_speed_m_s
        ));
    }
    if worst_foot_surface_err_m > limits.max_foot_surface_err_m {
        failures.push(format!(
            "planted foot surface error {:.4} m > {:.3} m",
            worst_foot_surface_err_m, limits.max_foot_surface_err_m
        ));
    }
    if min_foot_h_m < -limits.max_foot_below_m {
        failures.push(format!(
            "foot penetrated perch surface: min_h={:.4} m < -{:.4} m",
            min_foot_h_m, limits.max_foot_below_m
        ));
    }
    if worst_hip_foot_ratio > limits.max_hip_foot_ratio {
        failures.push(format!(
            "leg hyperextended: hip_foot_ratio={:.4} > {:.3}",
            worst_hip_foot_ratio, limits.max_hip_foot_ratio
        ));
    }
    if min_knee_angle_deg < limits.knee_angle_deg_range[0]
        || max_knee_angle_deg > limits.knee_angle_deg_range[1]
    {
        failures.push(format!(
            "knee angle [{:.1}, {:.1}] deg outside [{:.1}, {:.1}] deg",
            min_knee_angle_deg,
            max_knee_angle_deg,
            limits.knee_angle_deg_range[0],
            limits.knee_angle_deg_range[1]
        ));
    }
    if worst_neck_joint_deg > limits.max_neck_joint_deg {
        failures.push(format!(
            "neck joint angle {:.1} deg > {:.1} deg limit",
            worst_neck_joint_deg, limits.max_neck_joint_deg
        ));
    }
    if worst_pose_pop_spans > limits.max_pose_pop_spans {
        failures.push(format!(
            "pose pop {:.5} spans > {:.3} spans (span={:.2} m) at t={:.3} s on {}",
            worst_pose_pop_spans,
            limits.max_pose_pop_spans,
            span_m,
            worst_pose_pop_t_s,
            worst_pose_pop_joint
        ));
    }
    if worst_body_pitch_rate_deg_s > limits.max_body_pitch_rate_deg_s {
        failures.push(format!(
            "body pitch rate {:.1} deg/s > {:.1} deg/s",
            worst_body_pitch_rate_deg_s, limits.max_body_pitch_rate_deg_s
        ));
    }
    if worst_body_pitch_accel_deg_s2 > limits.max_body_pitch_accel_deg_s2 {
        failures.push(format!(
            "body pitch accel {:.1} deg/s^2 > {:.1} deg/s^2",
            worst_body_pitch_accel_deg_s2, limits.max_body_pitch_accel_deg_s2
        ));
    }
    if seam_start_spans > limits.max_seam_err_spans || seam_end_spans > limits.max_seam_err_spans {
        failures.push(format!(
            "perch seam error start={:.5} end={:.5} spans > {:.4}",
            seam_start_spans, seam_end_spans, limits.max_seam_err_spans
        ));
    }
    if min_self_clearance_m < limits.min_self_clearance_m {
        failures.push(format!(
            "self-intersection detected: {} clearance={:.4} m < {:.3} m",
            worst_clearance_pair, min_self_clearance_m, limits.min_self_clearance_m
        ));
    }

    // Act-specific behavioral checks.
    let mut crouch_m = None;
    let mut look_m = None;
    let mut scratch_m = None;
    let mut shake_m = None;

    match clip.act {
        PerchActKind::Crouch => {
            let max_drop = samples
                .iter()
                .map(|s| -s.pelvis_dy_m)
                .fold(0.0f32, f32::max);
            let leg_reach_m = info.leg_reaches.first().copied().unwrap_or(0.15) * actor_scale;
            let frac = max_drop / leg_reach_m.max(1e-4);
            let hold_samples = samples
                .iter()
                .filter(|s| -s.pelvis_dy_m >= 0.85 * max_drop)
                .count();
            let hold_s = hold_samples as f32 * dt;
            if frac < 0.12 {
                failures.push(format!("crouch hip drop {:.3} of leg reach < 0.12", frac));
            }
            if hold_s < 0.45 {
                failures.push(format!("crouch hold {:.2} s < 0.45 s", hold_s));
            }
            crouch_m = Some(CrouchMetrics {
                max_hip_drop_m: max_drop,
                max_hip_drop_leg_frac: frac,
                hold_duration_s: hold_s,
            });
        }
        PerchActKind::LookAround => {
            let lo = samples
                .iter()
                .map(|s| s.head_yaw_deg)
                .fold(f32::INFINITY, f32::min);
            let hi = samples
                .iter()
                .map(|s| s.head_yaw_deg)
                .fold(f32::NEG_INFINITY, f32::max);
            let range = hi - lo;
            // Count contiguous hold plateaus: |yaw| >= 20 deg and |dyaw/dt| < 4 deg/s for >= 0.5 s.
            let mut holds = Vec::new();
            let mut cur_len = 0usize;
            for w in samples.windows(2) {
                let rate = (w[1].head_yaw_deg - w[0].head_yaw_deg).abs() / dt;
                if w[1].head_yaw_deg.abs() >= 20.0 && rate < 4.0 {
                    cur_len += 1;
                } else {
                    if cur_len as f32 * dt >= 0.50 {
                        holds.push(cur_len as f32 * dt);
                    }
                    cur_len = 0;
                }
            }
            if cur_len as f32 * dt >= 0.50 {
                holds.push(cur_len as f32 * dt);
            }
            if range < 60.0 {
                failures.push(format!("look-around yaw range {:.1} deg < 60 deg", range));
            }
            if holds.len() < 2 {
                failures.push(format!("look-around holds {} < 2", holds.len()));
            }
            look_m = Some(LookAroundMetrics {
                head_yaw_range_deg: range,
                hold_count: holds.len(),
                hold_durations_s: holds,
            });
        }
        PerchActKind::HeadScratch => {
            let anat = clip
                .scratch_anatomy
                .as_ref()
                .context("head_scratch clip missing scratch_anatomy")?;
            let contact_samples: Vec<&PerchActSample> =
                samples.iter().filter(|s| s.claw_contact).collect();
            let min_cheek = contact_samples
                .iter()
                .map(|s| s.claw_to_cheek_m)
                .fold(f32::INFINITY, f32::min);
            let mean_cheek = if contact_samples.is_empty() {
                f32::INFINITY
            } else {
                contact_samples
                    .iter()
                    .map(|s| s.claw_to_cheek_m)
                    .sum::<f32>()
                    / contact_samples.len() as f32
            };
            let min_skull = contact_samples
                .iter()
                .map(|s| s.claw_to_head_m)
                .fold(f32::INFINITY, f32::min);
            // Weight shift must reach >= 70% of its peak BEFORE foot lift.
            let peak_shift = samples
                .iter()
                .map(|s| s.weight_shift_m)
                .fold(0.0f32, f32::max);
            let shift_at_lift = samples
                .iter()
                .min_by(|a, b| {
                    (a.t - anat.foot_lift_s)
                        .abs()
                        .total_cmp(&(b.t - anat.foot_lift_s).abs())
                })
                .map_or(0.0, |s| s.weight_shift_m);
            let weight_shift_before_lift = peak_shift > 0.05 && shift_at_lift >= 0.70 * peak_shift;

            // Count scratch strokes & per-stroke jaw-to-behind-ear travel from `stroke_tangent_m`.
            let osc_series: Vec<(f32, f32)> = samples
                .iter()
                .filter(|s| {
                    s.t >= anat.contact_window_s[0] - 0.05 && s.t <= anat.contact_window_s[1] + 0.05
                })
                .map(|s| (s.t, s.stroke_tangent_m))
                .collect();
            let mut peaks: Vec<(f32, f32)> = Vec::new();
            // The slower beat has a wider rake. Measure its adjacent valleys
            // over half a period rather than clipping both sides at 160 ms.
            let valley_window_s = if cfg.scratch_deliberate {
                0.55 / cfg.scratch_stroke_hz
            } else {
                0.16
            };
            for w in osc_series.windows(3) {
                if w[1].1 > w[0].1 && w[1].1 >= w[2].1 {
                    let lo_before = osc_series
                        .iter()
                        .filter(|&&(ts, _)| ts >= w[1].0 - valley_window_s && ts <= w[1].0)
                        .map(|&(_, v)| v)
                        .fold(f32::INFINITY, f32::min);
                    let lo_after = osc_series
                        .iter()
                        .filter(|&&(ts, _)| ts >= w[1].0 && ts <= w[1].0 + valley_window_s)
                        .map(|&(_, v)| v)
                        .fold(f32::INFINITY, f32::min);
                    let travel = w[1].1 - 0.5 * (lo_before + lo_after);
                    if travel >= 0.12 * head_r_m
                        && peaks.last().is_none_or(|&(tp, _)| w[1].0 - tp >= 0.14)
                    {
                        peaks.push((w[1].0, travel));
                    }
                }
            }
            let stroke_travels_m: Vec<f32> = peaks.iter().map(|&(_, tr)| tr).collect();
            let mean_stroke_travel_m = if stroke_travels_m.is_empty() {
                0.0
            } else {
                stroke_travels_m.iter().sum::<f32>() / stroke_travels_m.len() as f32
            };
            let max_stroke_travel_m = stroke_travels_m.iter().copied().fold(0.0f32, f32::max);
            let first_two_stronger = if stroke_travels_m.len() >= 3 {
                let first2 = 0.5 * (stroke_travels_m[0] + stroke_travels_m[1]);
                let rest =
                    stroke_travels_m[2..].iter().sum::<f32>() / (stroke_travels_m.len() - 2) as f32;
                first2 > rest * 1.10
            } else {
                false
            };
            let measured_hz = if peaks.len() >= 2 {
                let gaps: Vec<f32> = peaks.windows(2).map(|w| w[1].0 - w[0].0).collect();
                let mean_gap = gaps.iter().sum::<f32>() / gaps.len() as f32;
                1.0 / mean_gap.max(1e-4)
            } else {
                0.0
            };

            // Measure head press-in roll, rhythmic head sway, and body/tail after-shocks during active contact.
            let steady_contact: Vec<&PerchActSample> = samples
                .iter()
                .filter(|s| {
                    s.t >= anat.contact_window_s[0] + 0.04 && s.t <= anat.contact_window_s[1] - 0.04
                })
                .collect();
            let head_press_roll = contact_samples
                .iter()
                .map(|s| s.head_roll_deg.abs())
                .fold(0.0f32, f32::max);
            let half_range = |f: fn(&PerchActSample) -> f32| -> f32 {
                if steady_contact.len() < 2 {
                    return 0.0;
                }
                let lo = steady_contact
                    .iter()
                    .map(|s| f(s))
                    .fold(f32::INFINITY, f32::min);
                let hi = steady_contact
                    .iter()
                    .map(|s| f(s))
                    .fold(f32::NEG_INFINITY, f32::max);
                0.5 * (hi - lo)
            };
            let head_roll_sway_amp_deg = half_range(|s| s.head_roll_deg);
            let body_aftershock_deg = half_range(|s| s.body_roll_deg);
            let tail_aftershock_deg = half_range(|s| s.tail_yaw_deg);
            let tail_counterbalance_deg = samples
                .iter()
                .filter(|s| s.t >= anat.foot_lift_s && s.t <= anat.foot_down_s)
                .map(|s| s.tail_yaw_deg)
                .fold(0.0f32, f32::max);

            // Measure left foot return error right after `foot_down_s`.
            let foot_return_err_m = if !info.ik_legs.is_empty() && !clip.stance_rig.is_empty() {
                let mut pose = eval_rig.rest_pose();
                eval_rig.sample_clip(0, (anat.foot_down_s + 0.05).min(clip.duration_s), &mut pose);
                let w = eval_rig.world(&pose);
                let p = w[info.ik_legs[0][2]].w_axis.truncate();
                p.distance(Vec3::from(clip.stance_rig[0])) * actor_scale
            } else {
                0.0
            };

            let max_cheek_m = limits.max_claw_to_cheek_head_radii * head_r_m;
            let min_skull_m = limits.min_claw_to_skull_head_radii * head_r_m;
            if !weight_shift_before_lift {
                failures.push(format!(
                    "weight shift must precede foot lift: at_lift={:.3} m vs peak={:.3} m",
                    shift_at_lift, peak_shift
                ));
            }
            if anat.effector == ScratchEffector::HindFootLeft && clip.stance_rig.len() >= 2 {
                let stance_w_m = Vec3::from(clip.stance_rig[0])
                    .distance(Vec3::from(clip.stance_rig[1]))
                    * actor_scale;
                let min_shift_m = 0.35 * stance_w_m;
                if peak_shift < min_shift_m {
                    failures.push(format!(
                        "weight shift too shallow for lifted hind leg: {:.3} m < {:.3} m (0.35 * stance)",
                        peak_shift, min_shift_m
                    ));
                }
                if !info.map.tail.is_empty() && tail_counterbalance_deg < 10.0 {
                    failures.push(format!(
                        "tail counterbalance too small: {:.1} deg < 10.0 deg",
                        tail_counterbalance_deg
                    ));
                }
            }
            if mean_cheek > max_cheek_m {
                failures.push(format!(
                    "claw-to-cheek mean distance {:.3} m > {:.3} m ({:.2} head_r)",
                    mean_cheek, max_cheek_m, limits.max_claw_to_cheek_head_radii
                ));
            }
            if min_skull < min_skull_m {
                failures.push(format!(
                    "claw pierced skull core: min_dist={:.3} m < {:.3} m ({:.2} head_r)",
                    min_skull, min_skull_m, limits.min_claw_to_skull_head_radii
                ));
            }
            let side_tilt_deg = if contact_samples.is_empty() {
                0.0
            } else {
                contact_samples
                    .iter()
                    .map(|s| {
                        if cfg.scratch_deliberate {
                            -s.head_roll_deg
                        } else {
                            s.head_roll_deg.abs()
                        }
                    })
                    .fold(f32::INFINITY, f32::min)
            };
            let head_pitch_max_deg = if contact_samples.is_empty() {
                0.0
            } else {
                contact_samples
                    .iter()
                    .map(|s| s.head_pitch_deg)
                    .fold(f32::NEG_INFINITY, f32::max)
            };
            let stroke_burst_s = anat.contact_window_s[1] - anat.contact_window_s[0];
            if anat.effector == ScratchEffector::HindFootLeft {
                let min_side_tilt_deg = if cfg.scratch_deliberate { 20.0 } else { 3.0 };
                if side_tilt_deg < min_side_tilt_deg {
                    failures.push(format!(
                        "head not tilted to the scratch side: min roll {side_tilt_deg:.1} deg < {min_side_tilt_deg} deg"
                    ));
                }
                if head_pitch_max_deg > 12.0 {
                    failures.push(format!(
                        "snout dives during scratch: head pitch {:.1} deg > 12 deg (positive is down)",
                        head_pitch_max_deg
                    ));
                }
            }
            if !(3..=4).contains(&peaks.len()) {
                failures.push(format!(
                    "head_scratch stroke count {} outside 3..=4",
                    peaks.len()
                ));
            }
            let (max_burst_s, expected_hz, min_travel_head_radii) = if cfg.scratch_deliberate {
                (1.5, 2.0..=2.5, 0.37)
            } else {
                (1.0, 3.5..=4.5, 0.25)
            };
            if stroke_burst_s > max_burst_s {
                failures.push(format!(
                    "head_scratch burst {stroke_burst_s:.3} s > {max_burst_s} s"
                ));
            }
            if !expected_hz.contains(&measured_hz) {
                failures.push(format!(
                    "head_scratch stroke frequency {measured_hz:.2} Hz outside {expected_hz:?} Hz"
                ));
            }
            if mean_stroke_travel_m < min_travel_head_radii * head_r_m {
                failures.push(format!(
                    "head_scratch stroke travel too small: mean {:.3} m < {:.3} m ({min_travel_head_radii} head_r)",
                    mean_stroke_travel_m,
                    min_travel_head_radii * head_r_m
                ));
            }
            if max_stroke_travel_m > 0.55 * head_r_m {
                failures.push(format!(
                    "head_scratch stroke travel too large: max {:.3} m > {:.3} m (0.55 head_r)",
                    max_stroke_travel_m,
                    0.55 * head_r_m
                ));
            }
            if !first_two_stronger {
                failures.push(format!(
                    "head_scratch strokes should have first two stronger than later strokes: {:?}",
                    stroke_travels_m
                ));
            }
            if head_press_roll < 5.0 {
                failures.push(format!(
                    "head does not press into claw: max roll {:.1} deg < 5 deg",
                    head_press_roll
                ));
            }
            if head_roll_sway_amp_deg < 2.5 {
                failures.push(format!(
                    "head frozen during scratch: roll sway +- {:.2} deg < 2.5 deg",
                    head_roll_sway_amp_deg
                ));
            }
            if body_aftershock_deg < 0.4 {
                failures.push(format!(
                    "body rhythmic after-shock too small: {:.2} deg < 0.4 deg",
                    body_aftershock_deg
                ));
            }
            if !info.map.tail.is_empty() && tail_aftershock_deg < 0.4 {
                failures.push(format!(
                    "tail rhythmic after-shock too small: {:.2} deg < 0.4 deg",
                    tail_aftershock_deg
                ));
            }
            if foot_return_err_m > 0.02 {
                failures.push(format!(
                    "foot return error {:.4} m > 0.02 m",
                    foot_return_err_m
                ));
            }

            scratch_m = Some(ScratchMetrics {
                effector: format!("{:?}", anat.effector),
                has_eyelids: anat.has_eyelids,
                weight_shift_before_lift,
                weight_shift_peak_m: peak_shift,
                min_claw_to_cheek_m: min_cheek,
                mean_contact_claw_to_cheek_m: mean_cheek,
                min_claw_to_skull_m: min_skull,
                head_radius_m: head_r_m,
                stroke_count: peaks.len(),
                stroke_hz_measured: measured_hz,
                stroke_peak_times_s: peaks.iter().map(|&(t, _)| t).collect(),
                stroke_travels_m,
                mean_stroke_travel_m,
                max_stroke_travel_m,
                first_two_stronger,
                head_press_roll_deg: head_press_roll,
                head_roll_sway_amp_deg,
                head_side_tilt_deg: side_tilt_deg,
                head_pitch_max_deg,
                stroke_burst_s,
                body_aftershock_deg,
                tail_counterbalance_deg,
                tail_aftershock_deg,
                foot_return_err_m,
            });
        }
        PerchActKind::HeadShake => {
            // Measure shake AC motion (deviation from the settled perch pose at t=0) so resting
            // neck pitch does not mask the roll-dominant oscillation.
            let base = samples.first().cloned();
            let base_roll = base.as_ref().map_or(0.0, |s| s.head_roll_deg);
            let base_yaw = base.as_ref().map_or(0.0, |s| s.head_yaw_deg);
            let base_pitch = base.as_ref().map_or(0.0, |s| s.head_pitch_deg);
            let active: Vec<&PerchActSample> = samples
                .iter()
                .filter(|s| s.t >= 0.22 && s.t <= 1.25)
                .collect();
            let rms_delta = |f: fn(&PerchActSample) -> f32, ref_v: f32| -> f32 {
                if active.is_empty() {
                    return 0.0;
                }
                (active.iter().map(|s| (f(s) - ref_v).powi(2)).sum::<f32>() / active.len() as f32)
                    .sqrt()
            };
            let roll_rms = rms_delta(|s| s.head_roll_deg, base_roll);
            let yaw_rms = rms_delta(|s| s.head_yaw_deg, base_yaw);
            let pitch_rms = rms_delta(|s| s.head_pitch_deg, base_pitch);
            let roll_peak = active
                .iter()
                .map(|s| (s.head_roll_deg - base_roll).abs())
                .fold(0.0f32, f32::max);
            let dom_ratio = roll_rms / yaw_rms.max(pitch_rms).max(1e-3);

            // Detect alternating positive/negative extrema of head_roll_deg (half-cycles).
            let mut extrema: Vec<(f32, f32)> = Vec::new();
            for w in active.windows(3) {
                let (a, b, c) = (
                    w[0].head_roll_deg - base_roll,
                    w[1].head_roll_deg - base_roll,
                    w[2].head_roll_deg - base_roll,
                );
                let is_max = b > a && b >= c && b > 4.0;
                let is_min = b < a && b <= c && b < -4.0;
                if is_max || is_min {
                    if extrema.last().is_none_or(|&(tp, _)| w[1].t - tp >= 0.06) {
                        extrema.push((w[1].t, b.abs()));
                    }
                }
            }
            let cycles = extrema.len() as f32 * 0.5;
            let hz = if extrema.len() >= 2 {
                let half_gaps: Vec<f32> = extrema.windows(2).map(|w| w[1].0 - w[0].0).collect();
                let mean_half = half_gaps.iter().sum::<f32>() / half_gaps.len() as f32;
                0.5 / mean_half.max(1e-4)
            } else {
                0.0
            };
            let decay_ratio = if extrema.len() >= 3 {
                extrema.last().unwrap().1 / extrema[0].1.max(1e-3)
            } else {
                1.0
            };

            // Measure neck follow-through: cross-correlation lag of neck_mid_roll behind head_roll.
            let neck_peak = active
                .iter()
                .map(|s| s.neck_mid_roll_deg.abs())
                .fold(0.0f32, f32::max);
            let neck_ratio = neck_peak / roll_peak.max(1e-3);
            let mut best_lag_steps = 0i32;
            let mut best_corr = f32::NEG_INFINITY;
            for lag in -6..=10 {
                let mut sum = 0.0f32;
                for i in 0..active.len() {
                    let j = i as i32 + lag;
                    if j >= 0 && (j as usize) < active.len() {
                        sum += active[i].head_roll_deg * active[j as usize].neck_mid_roll_deg;
                    }
                }
                if sum > best_corr {
                    best_corr = sum;
                    best_lag_steps = lag;
                }
            }
            let neck_lag_s = best_lag_steps as f32 * dt;

            if !(4.0..=5.0).contains(&hz) {
                failures.push(format!(
                    "head_shake frequency {:.2} Hz outside 4.0..=5.0 Hz",
                    hz
                ));
            }
            if !(3.0..=4.5).contains(&cycles) {
                failures.push(format!("head_shake cycles {:.2} outside 3..=4", cycles));
            }
            if dom_ratio < 2.0 {
                failures.push(format!(
                    "head_shake not mostly roll: dominance ratio {:.2} < 2.0",
                    dom_ratio
                ));
            }
            if decay_ratio >= 0.55 {
                failures.push(format!(
                    "head_shake does not decay enough: last/first peak {:.2} >= 0.55",
                    decay_ratio
                ));
            }
            if neck_lag_s <= 0.0 || neck_ratio < 0.20 {
                failures.push(format!(
                    "neck does not follow head shake: lag={:.3} s, ratio={:.2}",
                    neck_lag_s, neck_ratio
                ));
            }

            shake_m = Some(ShakeMetrics {
                head_roll_peak_deg: roll_peak,
                head_roll_rms_deg: roll_rms,
                head_yaw_rms_deg: yaw_rms,
                head_pitch_rms_deg: pitch_rms,
                roll_dominance_ratio: dom_ratio,
                measured_hz: hz,
                measured_cycles: cycles,
                peak_decay_ratio: decay_ratio,
                neck_follow_lag_s: neck_lag_s,
                neck_follow_ratio: neck_ratio,
            });
        }
    }

    let report = PerchActLintReport {
        name: clip.name.clone(),
        act: clip.act,
        duration_s: clip.duration_s,
        sample_count: samples.len(),
        actor_scale,
        pass: failures.is_empty(),
        failures,
        worst_planted_foot_speed_m_s,
        worst_foot_surface_err_m,
        min_foot_h_m,
        worst_hip_foot_ratio,
        min_knee_angle_deg,
        max_knee_angle_deg,
        worst_neck_joint_deg,
        worst_pose_pop_spans,
        worst_pose_pop_t_s,
        worst_pose_pop_joint,
        worst_body_pitch_rate_deg_s,
        worst_body_pitch_accel_deg_s2,
        seam_start_spans,
        seam_end_spans,
        min_self_clearance_m,
        worst_clearance_pair,
        crouch: crouch_m,
        look_around: look_m,
        head_scratch: scratch_m,
        head_shake: shake_m,
    };
    Ok((report, samples))
}
