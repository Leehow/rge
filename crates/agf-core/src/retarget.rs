//! Humanoid retargeting: clips from one skeleton to another through their skeleton maps
//! (`agf-skeleton-map/0.1` roles, [`crate::skeleton`]).
//!
//! Design references (no code taken): ozz-animation (MIT) for the pipeline shape (sample local
//! transforms at a fixed rate, local-to-model, work in model space, back to local, emit keys);
//! three.js `SkeletonUtils.retarget` (MIT) for the per-bone bind offset and hip handling.
//!
//! Per sample:
//! 1. Sample the source clip (local), compose model-space rotations and positions.
//! 2. Rotations. Every mapped destination joint `d` paired with source joint `s` gets
//!    `W_d(t) = A * W_s(t) * O_d`, `O_d = (A * W_s(ref))^-1 * W_d(rest)`: the bind-to-bind offset
//!    makes the source reference pose map exactly onto the destination rest pose, and every
//!    source rotation away from it is applied in the destination frame. With `align_limbs` the
//!    destination side of the offset is first swung bone by bone (limbs: arm, finger and leg
//!    chains) so its bone directions match the source reference: a T-pose source then maps to a
//!    T-posed destination even when the destination rest is an A-pose. `A` turns the source
//!    character frame (map forward/up) into the destination one. Bone lengths never enter, so
//!    the result does not depend on them. The reference is the source rest pose, or a frame of
//!    a source clip (`--src-ref`, e.g. a T-pose clip when the two rests differ).
//! 3. Chains of different lengths pair by normalised position along the chain; an unpaired
//!    destination joint keeps its rest local rotation.
//! 4. Hips: `P_d(t) = P_d(rest) + A * (P_s(t) - P_s(ref)) * k`, `k` = destination / source leg
//!    length (thigh + shin): root motion and hips height offsets both scale with the legs.
//! 5. Optional foot contacts: source contacts (ankle or toe low and slow) are kept by pinning
//!    that destination point at its mid-contact position with two-bone IK (thigh/shin; a toe
//!    pin moves the ankle target by the same offset), the foot keeping its retargeted world
//!    rotation. Ankle and toe pins of one contact come from the same (flat-foot) sample; the
//!    correction fades out over `contact_blend` swing samples on either side.
use crate::animation::{Clip, Curve, Interpolation, Pose, Property, Rig};
use crate::skeleton::Resolved;
use anyhow::{Result, ensure};
use glam::{Mat3, Quat, Vec3, Vec4};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetargetOptions {
    /// Output key rate (Hz).
    #[serde(default = "d_hz")]
    pub sample_hz: f32,
    /// Source reference pose: `(clip index, time)`; `None` = source rest pose.
    #[serde(default)]
    pub src_reference: Option<(usize, f32)>,
    /// Override the leg-length ratio used for root motion and hips height.
    #[serde(default)]
    pub root_scale: Option<f32>,
    /// Swing every destination limb bone onto the source reference bone direction (rests that
    /// differ, e.g. a T-pose source and an A-pose destination). Off: the source reference maps
    /// exactly onto the destination rest pose.
    #[serde(default)]
    pub align_limbs: bool,
    /// Keep source foot contacts with leg IK.
    #[serde(default)]
    pub foot_contact: bool,
    /// Contact: ankle within this many source leg lengths of its lowest height...
    #[serde(default = "d_ch")]
    pub contact_height: f32,
    /// ...and slower than this many source leg lengths per second (horizontal).
    #[serde(default = "d_cv")]
    pub contact_speed: f32,
    /// IK fade-out over the swing samples before and after a contact (samples).
    #[serde(default = "d_blend")]
    pub contact_blend: usize,
}
fn d_hz() -> f32 {
    30.0
}
fn d_ch() -> f32 {
    0.06
}
fn d_cv() -> f32 {
    1.2
}
fn d_blend() -> usize {
    2
}
impl Default for RetargetOptions {
    fn default() -> Self {
        Self { sample_hz: d_hz(), src_reference: None, root_scale: None, align_limbs: false, foot_contact: false, contact_height: d_ch(), contact_speed: d_cv(), contact_blend: d_blend() }
    }
}

/// Per-clip quality numbers (destination model units unless noted).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ClipReport {
    pub name: String,
    pub duration_s: f32,
    pub samples: usize,
    /// Source contact frames per foot (ankle or toe planted).
    pub contact_frames: [usize; 2],
    /// Planted-ankle horizontal movement per sample during source contacts (max, mean), before
    /// and after contact IK.
    pub slip_max: f32,
    pub slip_mean: f32,
    pub slip_max_before_ik: f32,
    /// Largest IK pin correction applied (distance moved).
    pub ik_max_correction: f32,
    /// Knee / elbow bends whose direction disagrees with the source (count of samples).
    pub flipped_joints: usize,
    /// Largest per-sample jump of any destination local rotation minus the source's (degrees).
    pub max_rotation_jump_excess_deg: f32,
    /// Hips travel over the clip (destination frame).
    pub root_displacement: [f32; 3],
}

/// A prepared source -> destination retargeter.
pub struct Retarget<'a> {
    pub src: &'a Rig,
    pub dst: &'a Rig,
    sm: &'a Resolved,
    dm: &'a Resolved,
    opts: RetargetOptions,
    /// Source -> destination frame rotation.
    pub frame: Quat,
    /// `(dst joint, src joint)` rotation pairs.
    pub pairs: Vec<(usize, usize)>,
    offsets: Vec<Quat>,
    /// Destination / source leg length.
    pub leg_ratio: f32,
    src_leg: f32,
    src_ref_hips: Vec3,
    dst_rest_hips: Vec3,
    dst_rest: Pose,
    dst_rest_wq: Vec<Quat>,
    /// Leg chains `[thigh, knee, ankle]` per side (src, dst); elbows `[upper, fore, hand]`.
    legs: [Option<([usize; 3], [usize; 3])>; 2],
    arms: [Option<([usize; 3], [usize; 3])>; 2],
}

/// Pair chain `d` with chain `s` by normalised position; duplicates are dropped.
fn pair_chain(d: &[usize], s: &[usize], out: &mut Vec<(usize, usize)>) {
    if d.is_empty() || s.is_empty() {
        return;
    }
    let mut last = None;
    for (i, &dj) in d.iter().enumerate() {
        let k = if d.len() == 1 { 0 } else { ((i as f32) * (s.len() - 1) as f32 / (d.len() - 1) as f32).round() as usize };
        if last == Some(k) {
            continue;
        }
        last = Some(k);
        out.push((dj, s[k]));
    }
}

fn basis(fwd: Vec3, up: Vec3) -> Mat3 {
    let up = up.normalize();
    let f = (fwd - up * fwd.dot(up)).normalize();
    Mat3::from_cols(up.cross(f), up, f)
}

/// Model-space rotations of `pose` (uniform scale assumed, as the importer enforces).
pub fn world_rotations(rig: &Rig, pose: &Pose) -> Vec<Quat> {
    let mut w = vec![Quat::IDENTITY; rig.nodes.len()];
    for &i in &rig.order {
        let l = pose.0[i].r;
        w[i] = rig.nodes[i].parent.map_or(l, |p| w[p] * l).normalize();
    }
    w
}

fn positions(rig: &Rig, pose: &Pose) -> Vec<Vec3> {
    rig.world(pose).iter().map(|m| m.w_axis.truncate()).collect()
}

fn leg_len(rig: &Rig, legs: &[Vec<usize>; 2]) -> f32 {
    let p = positions(rig, &rig.rest_pose());
    let mut sum = 0.0;
    let mut n = 0;
    for l in legs {
        if l.len() >= 3 {
            sum += p[l[0]].distance(p[l[1]]) + p[l[1]].distance(p[l[2]]);
            n += 1;
        }
    }
    if n > 0 { sum / n as f32 } else { 0.0 }
}

fn three(v: &[usize]) -> Option<[usize; 3]> {
    (v.len() >= 3).then(|| [v[0], v[1], v[2]])
}
/// Arm chain without the clavicle: the last three joints (upper arm, forearm, hand).
fn arm3(v: &[usize]) -> Option<[usize; 3]> {
    (v.len() >= 3).then(|| [v[v.len() - 3], v[v.len() - 2], v[v.len() - 1]])
}

impl<'a> Retarget<'a> {
    pub fn new(src: &'a Rig, sm: &'a Resolved, dst: &'a Rig, dm: &'a Resolved, opts: RetargetOptions) -> Result<Self> {
        ensure!(opts.sample_hz > 0.0 && opts.sample_hz.is_finite(), "sample_hz must be positive");
        let frame = Quat::from_mat3(&(basis(dm.forward, dm.up) * basis(sm.forward, sm.up).transpose())).normalize();
        let mut pairs = vec![(dm.pelvis, sm.pelvis)];
        let strip = |v: &[usize], p: usize| v.iter().copied().filter(|j| *j != p).collect::<Vec<_>>();
        pair_chain(&strip(&dm.spine, dm.pelvis), &strip(&sm.spine, sm.pelvis), &mut pairs);
        pair_chain(&dm.neck, &sm.neck, &mut pairs);
        if let (Some(d), Some(s)) = (dm.head, sm.head) {
            pairs.push((d, s));
        }
        if let (Some(d), Some(s)) = (dm.jaw, sm.jaw) {
            pairs.push((d, s));
        }
        pair_chain(&dm.tail, &sm.tail, &mut pairs);
        // Limb bones for rest alignment: (pair index, child pair indices).
        let mut segments: Vec<(usize, Vec<usize>)> = Vec::new();
        let chain = |pairs: &mut Vec<(usize, usize)>, segments: &mut Vec<(usize, Vec<usize>)>, d: &[usize], s: &[usize]| -> std::ops::Range<usize> {
            let at = pairs.len();
            pair_chain(d, s, pairs);
            for i in at..pairs.len().saturating_sub(1) {
                segments.push((i, vec![i + 1]));
            }
            at..pairs.len()
        };
        for side in 0..2 {
            if let (Some(d), Some(s)) = (&dm.arms[side], &sm.arms[side]) {
                let arm = chain(&mut pairs, &mut segments, &d.0, &s.0);
                let mut roots = Vec::new();
                for (fd, fs) in d.1.iter().zip(&s.1) {
                    let f = chain(&mut pairs, &mut segments, fd, fs);
                    if !f.is_empty() {
                        roots.push(f.start);
                    }
                }
                if !arm.is_empty() && !roots.is_empty() {
                    segments.push((arm.end - 1, roots));
                }
            }
            chain(&mut pairs, &mut segments, &dm.legs[side], &sm.legs[side]);
        }
        ensure!(pairs.iter().map(|p| p.0).collect::<std::collections::BTreeSet<_>>().len() == pairs.len(), "skeleton map assigns a joint to two roles");

        let mut src_ref = src.rest_pose();
        if let Some((c, t)) = opts.src_reference {
            ensure!(c < src.clips.len(), "src reference clip {c} not in the source rig");
            src.sample_clip(c, t, &mut src_ref);
        }
        let s_ref_wq = world_rotations(src, &src_ref);
        let dst_rest = dst.rest_pose();
        let dst_rest_wq = world_rotations(dst, &dst_rest);
        // Destination reference: the rest pose, or (align_limbs) the rest with every limb bone
        // swung onto the source reference bone direction, so a T-pose source maps to a T-posed
        // destination even when the destination rest is an A-pose.
        let mut dst_ref_wq: Vec<Quat> = pairs.iter().map(|&(d, _)| dst_rest_wq[d]).collect();
        if opts.align_limbs {
            let (ps, pd) = (positions(src, &src_ref), positions(dst, &dst_rest));
            for (i, kids) in &segments {
                let mean = |p: &[Vec3], f: &dyn Fn(usize) -> usize, j: usize| kids.iter().map(|k| (p[f(*k)] - p[j]).normalize_or_zero()).sum::<Vec3>().normalize_or_zero();
                let dd = mean(&pd, &|k| pairs[k].0, pairs[*i].0);
                let ds = frame * mean(&ps, &|k| pairs[k].1, pairs[*i].1);
                if dd.length_squared() > 0.5 && ds.length_squared() > 0.5 {
                    dst_ref_wq[*i] = (Quat::from_rotation_arc(dd, ds) * dst_ref_wq[*i]).normalize();
                }
            }
        }
        let offsets = pairs.iter().enumerate().map(|(k, &(_, s))| ((frame * s_ref_wq[s]).inverse() * dst_ref_wq[k]).normalize()).collect();
        let (ls, ld) = (leg_len(src, &sm.legs), leg_len(dst, &dm.legs));
        ensure!(ls > 1e-6 && ld > 1e-6, "both maps need legs (thigh, knee, ankle) for hips scaling");
        let leg_ratio = opts.root_scale.unwrap_or(ld / ls);
        let src_ref_hips = positions(src, &src_ref)[sm.pelvis];
        let dst_rest_hips = positions(dst, &dst_rest)[dm.pelvis];
        let legs = [0, 1].map(|i| three(&sm.legs[i]).zip(three(&dm.legs[i])));
        let arms = [0, 1].map(|i| {
            let s = sm.arms[i].as_ref().and_then(|a| arm3(&a.0));
            let d = dm.arms[i].as_ref().and_then(|a| arm3(&a.0));
            s.zip(d)
        });
        Ok(Self { src, dst, sm, dm, opts, frame, pairs, offsets, leg_ratio, src_leg: ls, src_ref_hips, dst_rest_hips, dst_rest, dst_rest_wq, legs, arms })
    }

    /// Source pose of `clip` at `t`.
    pub fn src_pose(&self, clip: usize, t: f32) -> Pose {
        let mut p = self.src.rest_pose();
        self.src.sample_clip(clip, t, &mut p);
        p
    }

    /// Retarget one source pose (no contact IK).
    pub fn pose(&self, src_pose: &Pose) -> Pose {
        let swq = world_rotations(self.src, src_pose);
        let mut target: Vec<Option<Quat>> = vec![None; self.dst.nodes.len()];
        for (k, &(d, s)) in self.pairs.iter().enumerate() {
            target[d] = Some((self.frame * swq[s] * self.offsets[k]).normalize());
        }
        let mut out = self.dst_rest.clone();
        let mut wq = vec![Quat::IDENTITY; self.dst.nodes.len()];
        for &i in &self.dst.order {
            let parent = self.dst.nodes[i].parent.map(|p| wq[p]);
            match target[i] {
                Some(w) => {
                    out.0[i].r = parent.map_or(w, |p| (p.inverse() * w).normalize());
                    wq[i] = w;
                }
                None => wq[i] = parent.map_or(out.0[i].r, |p| (p * out.0[i].r).normalize()),
            }
        }
        // Hips position.
        let sp = positions(self.src, src_pose)[self.sm.pelvis];
        let want = self.dst_rest_hips + self.frame * ((sp - self.src_ref_hips) * self.leg_ratio);
        self.set_world_position(&mut out, self.dm.pelvis, want);
        out
    }

    fn set_world_position(&self, pose: &mut Pose, joint: usize, want: Vec3) {
        let parent = self.dst.nodes[joint].parent.map_or(glam::Mat4::IDENTITY, |p| self.dst.world(pose)[p]);
        pose.0[joint].t = parent.inverse().transform_point3(want);
    }

    /// Sample times of `clip` at the output rate (always including 0 and the end).
    pub fn times(&self, clip: usize) -> Vec<f32> {
        let d = self.src.clips[clip].duration;
        let n = ((d * self.opts.sample_hz).round() as usize).max(1);
        (0..=n).map(|i| d * i as f32 / n as f32).collect()
    }

    /// Contact points per foot: the ankle and (when both maps have one) the toe/ball joint, as
    /// `(side, src joint, dst joint)`.
    fn contact_points(&self) -> Vec<(usize, usize, usize)> {
        let mut out = Vec::new();
        for side in 0..2 {
            let Some((s, d)) = self.legs[side] else { continue };
            out.push((side, s[2], d[2]));
            if let (Some(&ts), Some(&td)) = (self.sm.legs[side].get(3), self.dm.legs[side].get(3)) {
                out.push((side, ts, td));
            }
        }
        out
    }

    /// Source contact flags per contact point ([`Self::contact_points`]) per sample: the point
    /// is within `contact_height` of its lowest height and moves slower than `contact_speed`
    /// (forward difference) horizontally.
    pub fn contacts(&self, clip: usize, times: &[f32]) -> Vec<Vec<bool>> {
        let pos: Vec<Vec<Vec3>> = times.iter().map(|&t| positions(self.src, &self.src_pose(clip, t))).collect();
        let up = self.sm.up;
        self.contact_points()
            .iter()
            .map(|&(_, j, _)| {
                let h: Vec<f32> = pos.iter().map(|p| p[j].dot(up)).collect();
                let floor = h.iter().copied().fold(f32::INFINITY, f32::min);
                (0..times.len())
                    .map(|i| {
                        let (a, b) = if i + 1 < times.len() { (i, i + 1) } else { (i - 1, i) };
                        let dt = (times[b] - times[a]).max(1e-6);
                        let mut v = pos[b][j] - pos[a][j];
                        v -= up * v.dot(up);
                        h[i] - floor < self.opts.contact_height * self.src_leg && v.length() / dt < self.opts.contact_speed * self.src_leg
                    })
                    .collect()
            })
            .collect()
    }

    /// Retarget `clip` into a destination clip named `name`, with its quality report.
    pub fn clip(&self, clip: usize, name: &str) -> Result<(Clip, ClipReport)> {
        ensure!(clip < self.src.clips.len(), "clip {clip} not in the source rig");
        let times = self.times(clip);
        let src_poses: Vec<Pose> = times.iter().map(|&t| self.src_pose(clip, t)).collect();
        let mut poses: Vec<Pose> = src_poses.iter().map(|p| self.pose(p)).collect();
        let points = self.contact_points();
        let contacts = self.contacts(clip, &times);
        // Slip: horizontal movement of each contact point between consecutive contact samples.
        let slip = |poses: &[Pose]| -> (f32, f32) {
            let mut mx = 0f32;
            let (mut sum, mut n) = (0.0, 0);
            let pos: Vec<Vec<Vec3>> = poses.iter().map(|q| positions(self.dst, q)).collect();
            for (k, &(_, _, j)) in points.iter().enumerate() {
                for i in 1..pos.len() {
                    if contacts[k][i] && contacts[k][i - 1] {
                        let mut d = pos[i][j] - pos[i - 1][j];
                        d -= self.dm.up * d.dot(self.dm.up);
                        mx = mx.max(d.length());
                        sum += d.length();
                        n += 1;
                    }
                }
            }
            (mx, if n > 0 { sum / n as f32 } else { 0.0 })
        };
        let (before, _) = slip(&poses);
        let mut ik_max = 0f32;
        if self.opts.foot_contact {
            for side in 0..2 {
                let Some((_, d)) = self.legs[side] else { continue };
                // This foot's points: ankle first, then the toe (if mapped).
                let mine: Vec<usize> = (0..points.len()).filter(|k| points[*k].0 == side).collect();
                let any: Vec<bool> = (0..times.len()).map(|i| mine.iter().any(|k| contacts[*k][i])).collect();
                for (a, b) in runs(&any) {
                    // One pin frame for the whole foot: the first sample with every point down
                    // (flat foot), else the middle of the run; both pins come from it, so they
                    // agree (the foot is rigid).
                    let pf = (a..=b).find(|&i| mine.iter().all(|k| contacts[*k][i])).unwrap_or((a + b) / 2);
                    let pp = positions(self.dst, &poses[pf]);
                    let mut shifts = Vec::new();
                    for i in a..=b {
                        let p = positions(self.dst, &poses[i]);
                        // Toe down: pivot about it; else the ankle pin.
                        let k = *mine.iter().rev().find(|k| contacts[**k][i]).unwrap();
                        let j = points[k].2;
                        let shift = pp[j] - p[j];
                        ik_max = ik_max.max(shift.length());
                        two_bone_ik(self.dst, &mut poses[i], d, p[d[2]] + shift, self.dm.forward);
                        shifts.push(shift);
                    }
                    // Fade the correction out over the swing samples around the run.
                    let n = self.opts.contact_blend;
                    for e in 1..=n {
                        let w = 1.0 - e as f32 / (n as f32 + 1.0);
                        for (i, shift) in [(a.checked_sub(e), shifts[0]), (b.checked_add(e).filter(|i| *i < times.len()), *shifts.last().unwrap())] {
                            if let Some(i) = i.filter(|i| !any[*i]) {
                                let p = positions(self.dst, &poses[i]);
                                two_bone_ik(self.dst, &mut poses[i], d, p[d[2]] + shift * w, self.dm.forward);
                            }
                        }
                    }
                }
            }
        }
        let (mx, mean) = slip(&poses);
        let report = ClipReport {
            name: name.into(),
            duration_s: self.src.clips[clip].duration,
            samples: times.len(),
            contact_frames: [0, 1].map(|side| (0..times.len()).filter(|&i| points.iter().zip(&contacts).any(|(p, c)| p.0 == side && c[i])).count()),
            slip_max: mx,
            slip_mean: mean,
            slip_max_before_ik: before,
            ik_max_correction: ik_max,
            flipped_joints: self.flips(&src_poses, &poses),
            max_rotation_jump_excess_deg: self.jump_excess(&src_poses, &poses),
            root_displacement: {
                let p0 = positions(self.dst, &poses[0])[self.dm.pelvis];
                let p1 = positions(self.dst, poses.last().unwrap())[self.dm.pelvis];
                (p1 - p0).to_array()
            },
        };
        Ok((self.emit(name, &times, &poses), report))
    }

    /// Keys: rotations of every paired / IK-touched joint, the hips translation.
    fn emit(&self, name: &str, times: &[f32], poses: &[Pose]) -> Clip {
        let mut joints: Vec<usize> = self.pairs.iter().map(|p| p.0).collect();
        for (_, d) in self.legs.iter().flatten() {
            joints.extend_from_slice(d);
        }
        joints.sort_unstable();
        joints.dedup();
        let mut curves = Vec::new();
        for &j in &joints {
            let mut prev = Quat::IDENTITY;
            let values = poses
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    let mut q = p.0[j].r;
                    if i > 0 && q.dot(prev) < 0.0 {
                        q = -q;
                    }
                    prev = q;
                    Vec4::from_array(q.to_array())
                })
                .collect();
            curves.push(Curve { node: j, property: Property::Rotation, interpolation: Interpolation::Linear, times: times.to_vec(), values });
        }
        curves.push(Curve {
            node: self.dm.pelvis,
            property: Property::Translation,
            interpolation: Interpolation::Linear,
            times: times.to_vec(),
            values: poses.iter().map(|p| p.0[self.dm.pelvis].t.extend(0.0)).collect(),
        });
        Clip { name: name.into(), duration: *times.last().unwrap_or(&0.0), curves }
    }

    /// Knee / elbow bend direction against the source, in each body's own side axis.
    fn flips(&self, src: &[Pose], dst: &[Pose]) -> usize {
        let side_s = self.sm.up.cross(self.sm.forward).normalize();
        let side_d = self.dm.up.cross(self.dm.forward).normalize();
        let bend = |rig: &Rig, pose: &Pose, c: [usize; 3], axis: Vec3, ref_q: Quat| -> Option<f32> {
            let p = positions(rig, pose);
            let (u, l) = ((p[c[1]] - p[c[0]]).normalize_or_zero(), (p[c[2]] - p[c[1]]).normalize_or_zero());
            if u.angle_between(l) < 15f32.to_radians() {
                return None;
            }
            // Measure in the body frame (pelvis rotation removed) so turning does not count.
            Some((ref_q.inverse() * u.cross(l)).dot(axis))
        };
        let mut n = 0;
        for (s, d) in src.iter().zip(dst) {
            let sq = world_rotations(self.src, s)[self.sm.pelvis] * world_rotations(self.src, &self.src.rest_pose())[self.sm.pelvis].inverse();
            let dq = world_rotations(self.dst, d)[self.dm.pelvis] * self.dst_rest_wq[self.dm.pelvis].inverse();
            for (sc, dc) in self.legs.iter().chain(&self.arms).flatten() {
                if let (Some(a), Some(b)) = (bend(self.src, s, *sc, side_s, sq), bend(self.dst, d, *dc, side_d, dq))
                    && a.abs() > 0.1
                    && b.abs() > 0.1
                    && a.signum() != b.signum()
                {
                    n += 1;
                }
            }
        }
        n
    }

    fn jump_excess(&self, src: &[Pose], dst: &[Pose]) -> f32 {
        let mut worst = 0f32;
        for i in 1..dst.len() {
            for &(d, s) in &self.pairs {
                let jd = dst[i].0[d].r.angle_between(dst[i - 1].0[d].r);
                let js = src[i].0[s].r.angle_between(src[i - 1].0[s].r);
                worst = worst.max((jd - js).to_degrees());
            }
        }
        worst
    }
}

/// Contiguous `true` runs as inclusive index ranges.
fn runs(v: &[bool]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = None;
    for (i, &c) in v.iter().enumerate() {
        match (c, start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                out.push((s, i - 1));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        out.push((s, v.len() - 1));
    }
    out
}

/// Analytic two-bone IK: move `chain[2]` (ankle) to `target` by rotating `chain[0]` (thigh) and
/// `chain[1]` (knee) in their current bend plane; the ankle keeps its world rotation.
/// `forward` picks the bend plane when the limb is straight.
///
/// Delegates the rigid two-bone solve to [`crate::two_bone_ik::solve`] and counter-rotates
/// `chain[2]` so the tip keeps its incoming world rotation across any intermediate twist joints.
pub fn two_bone_ik(rig: &Rig, pose: &mut Pose, chain: [usize; 3], target: Vec3, forward: Vec3) {
    if pose.0.len() != rig.nodes.len() || chain.iter().any(|&j| j >= rig.nodes.len()) {
        return;
    }
    let w = rig.world(pose);
    let orig_tip_world = world_rotations(rig, pose)[chain[2]];
    let a = w[chain[0]].w_axis.truncate();
    let b = w[chain[1]].w_axis.truncate();
    let c = w[chain[2]].w_axis.truncate();
    let (upper, lower) = (b - a, c - b);
    let (l1, l2) = (upper.length(), lower.length());
    let straight = upper.cross(lower).length() <= 1e-6 * l1 * l2;
    let pole = (straight && forward.is_finite()).then_some((forward, 1.0));
    if !crate::two_bone_ik::solve(rig, pose, chain, target, pole, 1.0) {
        return;
    }
    let after_wq = world_rotations(rig, pose);
    let tip_parent = rig.nodes[chain[2]]
        .parent
        .map_or(Quat::IDENTITY, |p| after_wq[p]);
    pose.0[chain[2]].r = (tip_parent.inverse() * orig_tip_world).normalize();
}

#[cfg(test)]
mod tests;
