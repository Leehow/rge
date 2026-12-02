//! Opt-in rigid two-bone IK in the same scene space as [Rig::world].

use glam::{DQuat, DVec3, Mat3, Mat4, Quat, Vec3};

use crate::animation::{Pose, Rig};

/// Move the end of a three-joint chain toward `target` without stretching it.
/// The middle joint and tip must descend from the preceding joint; intermediate
/// nodes are allowed. The pole is a scene-space direction from the chain root,
/// with an optional fractional turn from the existing bend toward that direction.
///
/// Only the root and middle local rotations change. Weight zero is an exact
/// no-op. Intermediate weights interpolate the goal from the current tip before
/// solving; they do not blend an already solved pose back toward the input.
/// Returns false, leaving the pose unchanged, for unsupported or invalid inputs
/// (including degenerate bones and non-uniform/sheared rotating parent frames).
pub fn solve(
    rig: &Rig,
    pose: &mut Pose,
    [root, mid, tip]: [usize; 3],
    target: Vec3,
    pole: Option<(Vec3, f32)>,
    weight: f32,
) -> bool {
    if weight == 0.0 {
        return true;
    }
    if !(0.0..=1.0).contains(&weight)
        || !target.is_finite()
        || pole.is_some_and(|(dir, w)| !dir.is_finite() || !(0.0..=1.0).contains(&w))
        || pose.0.len() != rig.nodes.len()
        || !descends_from(rig, mid, root)
        || !descends_from(rig, tip, mid)
    {
        return false;
    }
    let world = rig.world(pose);
    let parent = |joint: usize| rig.nodes[joint].parent.map_or(Mat4::IDENTITY, |p| world[p]);
    let (Some(root_parent), Some(mid_parent)) =
        (rigid_basis(parent(root)), rigid_basis(parent(mid)))
    else {
        return false;
    };
    for joint in [root, mid] {
        let trs = pose.0[joint];
        let node = &rig.nodes[joint];
        // Rig::world retains the exact glTF matrix until a node is edited.
        if !trs.r.is_normalized()
            || (trs.t == node.translation
                && trs.r == node.rotation
                && trs.s == node.scale
                && !node.local.abs_diff_eq(trs.matrix(), 1e-5))
        {
            return false;
        }
    }

    let a = world[root].w_axis.truncate();
    let upper = (world[mid].w_axis.truncate() - a).as_dvec3();
    let lower = (world[tip].w_axis.truncate() - world[mid].w_axis.truncate()).as_dvec3();
    let (l1, l2) = (upper.length(), lower.length());
    if !l1.is_finite() || !l2.is_finite() || l1 == 0.0 || l2 == 0.0 {
        return false;
    }
    let current = upper + lower;
    let goal = current.lerp(target.as_dvec3() - a.as_dvec3(), f64::from(weight));
    let goal_len = goal.length();
    let old_axis = current
        .try_normalize()
        .unwrap_or_else(|| (upper / l1).any_orthonormal_vector());
    let axis = goal.try_normalize().unwrap_or(old_axis);
    let d = goal_len.clamp((l1 - l2).abs(), l1 + l2);

    // Transport the current knee plane with the tip direction, then apply the
    // optional pole twist. Solve the triangle in f64 to avoid cancellation at
    // the inner and outer reach boundaries.
    let carried = shortest_arc(old_axis, axis) * upper;
    let project = |v: DVec3| {
        let plane = v - axis * v.dot(axis);
        (plane.length() > v.length() * 1e-6).then(|| plane.normalize())
    };
    let pole_bend = pole
        .filter(|&(_, w)| w > 0.0)
        .and_then(|(p, w)| project(p.as_dvec3()).map(|bend| (bend, f64::from(w))));
    let bend = project(carried)
        .or_else(|| pole_bend.map(|(bend, _)| bend))
        .unwrap_or_else(|| axis.any_orthonormal_vector());
    let bend = if let Some((desired, w)) = pole_bend {
        let angle = bend.cross(desired).dot(axis).atan2(bend.dot(desired));
        DQuat::from_axis_angle(axis, angle * w) * bend
    } else {
        bend
    };
    let along = if d == 0.0 {
        0.0
    } else {
        ((d * d + (l1 - l2) * (l1 + l2)) / (2.0 * d)).clamp(-l1, l1)
    };
    let height = ((l1 - along) * (l1 + along)).max(0.0).sqrt();
    let new_upper = axis * along + bend * height;
    let new_lower = axis * (d - along) - bend * height;

    let (Some(new_upper), Some(new_lower)) = (new_upper.try_normalize(), new_lower.try_normalize())
    else {
        return false;
    };
    let root_delta = shortest_arc(upper / l1, new_upper);
    let mid_delta = shortest_arc(root_delta * (lower / l2), new_lower).as_quat();
    let root_delta = root_delta.as_quat();
    let apply = |joint: usize, frame: Mat3, delta: Quat| {
        // World rotation conjugated into parent space, including reflections;
        // conjugation of a proper rotation by a reflection is still proper.
        let local = frame.transpose() * Mat3::from_quat(delta) * frame;
        (Quat::from_mat3(&local) * pose.0[joint].r).normalize()
    };
    let root_r = apply(root, root_parent, root_delta);
    let mid_r = apply(mid, Mat3::from_quat(root_delta) * mid_parent, mid_delta);
    if !root_r.is_finite() || !mid_r.is_finite() {
        return false;
    }
    pose.0[root].r = root_r;
    pose.0[mid].r = mid_r;
    true
}

fn shortest_arc(from: DVec3, to: DVec3) -> DQuat {
    let cross = from.cross(to);
    let sin = cross.length();
    let cos = from.dot(to);
    if sin > 1e-12 {
        DQuat::from_axis_angle(cross / sin, sin.atan2(cos))
    } else if cos < 0.0 {
        DQuat::from_axis_angle(from.any_orthonormal_vector(), std::f64::consts::PI)
    } else {
        DQuat::IDENTITY
    }
}

fn descends_from(rig: &Rig, node: usize, ancestor: usize) -> bool {
    if node == ancestor {
        return false;
    }
    let mut cursor = node;
    for _ in 0..rig.nodes.len() {
        let Some(parent) = rig.nodes.get(cursor).and_then(|n| n.parent) else {
            return false;
        };
        if parent == ancestor {
            return parent < rig.nodes.len();
        }
        cursor = parent;
    }
    false
}

fn rigid_basis(matrix: Mat4) -> Option<Mat3> {
    let Mat3 {
        x_axis: x,
        y_axis: y,
        z_axis: z,
    } = Mat3::from_mat4(matrix);
    let scale = x.length();
    if !matrix.is_finite() || !scale.is_normal() {
        return None;
    }
    let (x, y, z) = (x / scale, y / scale, z / scale);
    let eps = 1e-5;
    if (y.length_squared() - 1.0).abs() > eps
        || (z.length_squared() - 1.0).abs() > eps
        || x.dot(y).abs() > eps
        || x.dot(z).abs() > eps
        || y.dot(z).abs() > eps
        || !y.is_finite()
        || !z.is_finite()
    {
        return None;
    }
    let y = (y - x * x.dot(y)).normalize();
    let normal = x.cross(y);
    let z = if normal.dot(z) < 0.0 { -normal } else { normal };
    Some(Mat3::from_cols(x, y, z))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::animation::{Node, Trs};

    fn chain(scale: Vec3, last: Vec3) -> Rig {
        let nodes = [
            (Vec3::ZERO, scale),
            (Vec3::ZERO, Vec3::ONE),
            (Vec3::X, Vec3::ONE),
            (last, Vec3::ONE),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (t, s))| {
            let trs = Trs {
                t,
                s,
                r: Quat::IDENTITY,
            };
            Node {
                name: i.to_string(),
                parent: i.checked_sub(1),
                local: trs.matrix(),
                translation: t,
                rotation: trs.r,
                scale: s,
            }
        })
        .collect();
        Rig {
            nodes,
            order: (0..4).collect(),
            bindings: vec![],
            clips: vec![],
            normalize: Mat4::IDENTITY,
            denormalize: Mat4::IDENTITY,
            skinned: false,
            driver: None,
            soft: None,
        }
    }

    fn point(world: &[Mat4], joint: usize) -> Vec3 {
        world[joint].w_axis.truncate()
    }

    fn near(actual: Vec3, expected: Vec3) {
        assert!(actual.abs_diff_eq(expected, 2e-5), "{actual} != {expected}");
    }

    #[test]
    fn default_off_leaves_pose_bitwise_untouched() {
        let rig = chain(Vec3::ONE, -Vec3::Y);
        let mut pose = rig.rest_pose();
        let before = pose.clone();
        assert!(solve(
            &rig,
            &mut pose,
            [1, 2, 3],
            Vec3::Y,
            Some((Vec3::Z, 1.0)),
            0.0
        ));
        assert_eq!(pose, before);
    }

    #[test]
    fn reachable_goal_at_fractional_weight_with_mirrored_parent() {
        let rig = chain(Vec3::new(-1.0, 1.0, 1.0), -Vec3::Y);
        let mut pose = rig.rest_pose();
        let before = pose.clone();
        let target = Vec3::new(0.0, -1.5, 0.25);
        let old_tip = point(&rig.world(&pose), 3);
        assert!(solve(
            &rig,
            &mut pose,
            [1, 2, 3],
            target,
            Some((Vec3::Z, 1.0)),
            0.5
        ));
        let world = rig.world(&pose);
        let mid = point(&world, 2);
        let tip = point(&world, 3);
        near(tip, old_tip.lerp(target, 0.5));
        assert!(mid.z > 0.5);
        assert!((mid.length() - 1.0).abs() < 2e-5);
        assert!((mid.distance(tip) - 1.0).abs() < 2e-5);
        for (actual, original) in pose.0.iter().zip(before.0) {
            assert_eq!((actual.t, actual.s), (original.t, original.s));
        }
    }

    #[test]
    fn clamps_both_reach_limits_and_handles_coincident_tip() {
        let rig = chain(Vec3::ONE, -0.5 * Vec3::Y);
        for (target, expected) in [
            (8.0 * Vec3::Y, 1.5 * Vec3::Y),
            (0.1 * Vec3::Y, 0.5 * Vec3::Y),
        ] {
            let mut pose = rig.rest_pose();
            assert!(solve(&rig, &mut pose, [1, 2, 3], target, None, 1.0));
            near(point(&rig.world(&pose), 3), expected);
        }

        let rig = chain(Vec3::ONE, -Vec3::X);
        let mut pose = rig.rest_pose();
        assert!(solve(&rig, &mut pose, [1, 2, 3], Vec3::ZERO, None, 1.0));
        near(point(&rig.world(&pose), 3), Vec3::ZERO);
    }

    #[test]
    fn near_opposite_target_and_collinear_pole_are_finite_and_precise() {
        let rig = chain(Vec3::ONE, -Vec3::Y);
        let mut pose = rig.rest_pose();
        let goal = Vec3::new(-1.0, 1.0002, 0.0);
        assert!(solve(
            &rig,
            &mut pose,
            [1, 2, 3],
            goal,
            Some((goal, 1.0)),
            1.0
        ));
        near(point(&rig.world(&pose), 3), goal);
    }

    #[test]
    fn rejects_shear_or_bad_chain_without_partial_edits() {
        let rig = chain(Vec3::new(1.0, 2.0, 1.0), -Vec3::Y);
        let mut pose = rig.rest_pose();
        let before = pose.clone();
        assert!(!solve(&rig, &mut pose, [1, 2, 3], Vec3::Y, None, 1.0));
        assert!(!solve(&rig, &mut pose, [3, 2, 1], Vec3::Y, None, 1.0));
        assert_eq!(pose, before);
    }

    fn chain_from_offsets(offsets: &[(Vec3, Quat)]) -> Rig {
        let nodes = offsets
            .iter()
            .enumerate()
            .map(|(i, &(t, r))| {
                let trs = Trs {
                    t,
                    s: Vec3::ONE,
                    r,
                };
                Node {
                    name: i.to_string(),
                    parent: i.checked_sub(1),
                    local: trs.matrix(),
                    translation: t,
                    rotation: r,
                    scale: Vec3::ONE,
                }
            })
            .collect();
        Rig {
            nodes,
            order: (0..offsets.len()).collect(),
            bindings: vec![],
            clips: vec![],
            normalize: Mat4::IDENTITY,
            denormalize: Mat4::IDENTITY,
            skinned: false,
            driver: None,
            soft: None,
        }
    }

    #[test]
    fn full_extension_full_fold_pole_alignment_and_twist_joint_accuracy() {
        // Unequal bone lengths: both l1 > l2 and l2 > l1 across exact/near full extension,
        // exact/near full fold, and exact 180-degree opposite targets.
        for (l1, l2) in [(1.0f32, 0.6f32), (0.6f32, 1.0f32)] {
            let rig = chain_from_offsets(&[
                (Vec3::ZERO, Quat::IDENTITY),
                (Vec3::ZERO, Quat::IDENTITY),
                (Vec3::new(l1, 0.0, 0.0), Quat::IDENTITY),
                (Vec3::new(0.0, -l2, 0.0), Quat::IDENTITY),
            ]);
            let min_r = (l1 - l2).abs();
            let max_r = l1 + l2;
            let rest_tip = point(&rig.world(&rig.rest_pose()), 3);
            for (target, expected) in [
                (Vec3::new(0.0, -max_r, 0.0), Vec3::new(0.0, -max_r, 0.0)),
                (
                    Vec3::new(0.0, -(max_r - 1e-4), 0.0),
                    Vec3::new(0.0, -(max_r - 1e-4), 0.0),
                ),
                (Vec3::new(0.0, min_r, 0.0), Vec3::new(0.0, min_r, 0.0)),
                (
                    Vec3::new(0.0, min_r + 1e-4, 0.0),
                    Vec3::new(0.0, min_r + 1e-4, 0.0),
                ),
                (-rest_tip, -rest_tip),
            ] {
                let mut pose = rig.rest_pose();
                assert!(solve(&rig, &mut pose, [1, 2, 3], target, None, 1.0));
                let world = rig.world(&pose);
                let root = point(&world, 1);
                let mid = point(&world, 2);
                let tip = point(&world, 3);
                near(tip, expected);
                assert!((mid.distance(root) - l1).abs() < 2e-5);
                assert!((tip.distance(mid) - l2).abs() < 2e-5);
            }
        }

        // Pole alignment: full pole weight aligns the knee plane with the projected pole;
        // fractional pole weight turns partway without moving the solved tip.
        let rig = chain(Vec3::ONE, -Vec3::Y);
        let target = Vec3::new(0.0, -1.2, 0.0);
        let axis = target.normalize();
        for pole_dir in [Vec3::Z, Vec3::new(1.0, 0.3, 1.0), Vec3::NEG_Z] {
            let mut pose = rig.rest_pose();
            assert!(solve(
                &rig,
                &mut pose,
                [1, 2, 3],
                target,
                Some((pole_dir, 1.0)),
                1.0
            ));
            let world = rig.world(&pose);
            let mid = point(&world, 2);
            let tip = point(&world, 3);
            near(tip, target);
            let knee_plane = (mid - axis * mid.dot(axis)).normalize();
            let pole_plane = (pole_dir - axis * pole_dir.dot(axis)).normalize();
            assert!(
                knee_plane.dot(pole_plane) > 0.9999,
                "pole_dir {pole_dir}: knee_plane {knee_plane} vs pole_plane {pole_plane}"
            );
        }

        // Intermediate twist joint between root (1) and mid (3) with a non-identity rotation.
        let rig = chain_from_offsets(&[
            (Vec3::ZERO, Quat::IDENTITY),
            (Vec3::ZERO, Quat::IDENTITY),
            (Vec3::new(0.5, 0.0, 0.0), Quat::from_rotation_x(0.4)),
            (Vec3::new(0.5, 0.0, 0.0), Quat::IDENTITY),
            (Vec3::new(0.0, -0.8, 0.0), Quat::IDENTITY),
        ]);
        let mut pose = rig.rest_pose();
        let target = Vec3::new(0.4, -1.1, 0.3);
        assert!(solve(
            &rig,
            &mut pose,
            [1, 3, 4],
            target,
            Some((Vec3::Z, 1.0)),
            1.0
        ));
        let world = rig.world(&pose);
        let root = point(&world, 1);
        let mid = point(&world, 3);
        let tip = point(&world, 4);
        near(tip, target);
        assert!((mid.distance(root) - 1.0).abs() < 2e-5);
        assert!((tip.distance(mid) - 0.8).abs() < 2e-5);
    }
}
