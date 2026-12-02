use super::*;
use crate::animation::{Clip, Curve, Interpolation, Property, Rig};
use crate::skeleton::auto_map;
use glam::{Quat, Vec3, Vec4};

/// A small humanoid facing +Z: root, pelvis, three spine joints, neck, head (+ end), arms with
/// two-joint fingers, legs thigh/knee/ankle/toe/toe-end. `leg`, `arm`, `torso` scale lengths.
fn humanoid(leg: f32, arm: f32, torso: f32) -> Rig {
    let mut j: Vec<(Option<usize>, Vec3)> = Vec::new();
    let mut add = |p: Option<usize>, v: Vec3| {
        j.push((p, v));
        j.len() - 1
    };
    let hip_h = 0.9 * leg;
    let root = add(None, Vec3::ZERO);
    let pelvis = add(Some(root), Vec3::new(0.0, hip_h, 0.0));
    let s1 = add(Some(pelvis), Vec3::new(0.0, hip_h + 0.15 * torso, 0.0));
    let s2 = add(Some(s1), Vec3::new(0.0, hip_h + 0.3 * torso, 0.0));
    let chest = add(Some(s2), Vec3::new(0.0, hip_h + 0.45 * torso, 0.0));
    let neck = add(Some(chest), Vec3::new(0.0, hip_h + 0.55 * torso, 0.0));
    let head = add(Some(neck), Vec3::new(0.0, hip_h + 0.65 * torso, 0.0));
    add(Some(head), Vec3::new(0.0, hip_h + 0.85 * torso, 0.0));
    for s in [1.0f32, -1.0] {
        let y = hip_h + 0.45 * torso;
        let cl = add(Some(chest), Vec3::new(0.08 * s, y, 0.0));
        let up = add(Some(cl), Vec3::new(0.18 * s, y, 0.0));
        let fo = add(Some(up), Vec3::new((0.18 + 0.28 * arm) * s, y, 0.0));
        let ha = add(Some(fo), Vec3::new((0.18 + 0.54 * arm) * s, y, 0.0));
        for k in 0..2 {
            let f1 = add(Some(ha), Vec3::new((0.18 + 0.6 * arm) * s, y, 0.03 * k as f32 - 0.015));
            add(Some(f1), Vec3::new((0.18 + 0.65 * arm) * s, y, 0.03 * k as f32 - 0.015));
        }
    }
    for s in [1.0f32, -1.0] {
        let th = add(Some(pelvis), Vec3::new(0.1 * s, hip_h - 0.02, 0.0));
        let kn = add(Some(th), Vec3::new(0.1 * s, hip_h * 0.5, 0.01));
        let an = add(Some(kn), Vec3::new(0.1 * s, 0.08 * leg, 0.0));
        let to = add(Some(an), Vec3::new(0.1 * s, 0.02, 0.12 * leg));
        add(Some(to), Vec3::new(0.1 * s, 0.02, 0.18 * leg));
    }
    crate::synthetic_rig::from_joints(&j)
}

/// A walk-like clip: the pelvis travels +Z 1 m per second, thighs and knees swing.
fn add_walk(rig: &mut Rig) -> usize {
    let map = auto_map(rig, "src").unwrap().resolve(rig).unwrap();
    let n = 31;
    let times: Vec<f32> = (0..n).map(|i| i as f32 / 30.0).collect();
    let mut curves = Vec::new();
    let base = rig.nodes[map.pelvis].translation;
    curves.push(Curve {
        node: map.pelvis,
        property: Property::Translation,
        interpolation: Interpolation::Linear,
        times: times.clone(),
        values: times.iter().map(|t| (base + Vec3::new(0.0, 0.03 * (t * 12.566).sin(), *t)).extend(0.0)).collect(),
    });
    for (side, ph) in [(0, 0.0f32), (1, std::f32::consts::PI)] {
        let l = &map.legs[side];
        let rot = |f: &dyn Fn(f32) -> Quat| times.iter().map(|t| Vec4::from_array(f(*t).to_array())).collect::<Vec<_>>();
        curves.push(Curve { node: l[0], property: Property::Rotation, interpolation: Interpolation::Linear, times: times.clone(), values: rot(&|t| Quat::from_rotation_x(0.45 * (6.283 * t + ph).sin())) });
        curves.push(Curve { node: l[1], property: Property::Rotation, interpolation: Interpolation::Linear, times: times.clone(), values: rot(&|t| Quat::from_rotation_x(0.6 * (0.5 + 0.5 * (6.283 * t + ph).cos()))) });
    }
    rig.clips.push(Clip { name: "walk".into(), duration: 1.0, curves });
    rig.clips.len() - 1
}

fn resolve(rig: &Rig) -> crate::skeleton::Resolved {
    auto_map(rig, "x").unwrap().resolve(rig).unwrap()
}

#[test]
fn rest_pose_maps_to_rest_pose() {
    let src = humanoid(1.0, 1.0, 1.0);
    // Destination: other proportions and a twisted rest (non-identity local rotations).
    let mut dst = humanoid(1.3, 0.8, 1.2);
    let map = auto_map(&dst, "dst").unwrap();
    for n in dst.nodes.iter_mut().skip(2) {
        n.rotation = Quat::from_rotation_y(0.4) * Quat::from_rotation_z(0.2);
    }
    let (sm, dm) = (resolve(&src), map.resolve(&dst).unwrap());
    let r = Retarget::new(&src, &sm, &dst, &dm, RetargetOptions::default()).unwrap();
    let out = r.pose(&src.rest_pose());
    for (a, b) in out.0.iter().zip(dst.rest_pose().0.iter()) {
        assert!(a.r.angle_between(b.r) < 1e-3, "{:?} vs {:?}", a.r, b.r);
        assert!(a.t.distance(b.t) < 1e-4);
    }
}

#[test]
fn rotations_do_not_depend_on_bone_lengths_and_root_motion_scales_with_legs() {
    let mut src = humanoid(1.0, 1.0, 1.0);
    let walk = add_walk(&mut src);
    let sm = resolve(&src);
    for (leg, arm, torso) in [(1.4, 0.7, 1.1), (0.6, 1.3, 0.8)] {
        let dst = humanoid(leg, arm, torso);
        let dm = resolve(&dst);
        let r = Retarget::new(&src, &sm, &dst, &dm, RetargetOptions::default()).unwrap();
        assert!((r.leg_ratio / leg - 1.0).abs() < 0.02, "{} vs {leg}", r.leg_ratio);
        for t in [0.0, 0.3, 0.71] {
            let sp = r.src_pose(walk, t);
            let out = r.pose(&sp);
            let (ws, wd) = (world_rotations(&src, &sp), world_rotations(&dst, &out));
            for &(d, s) in &r.pairs {
                assert!(ws[s].angle_between(wd[d]) < 1e-3, "joint {d} at {t}");
            }
        }
        let (_, rep) = r.clip(walk, "walk").unwrap();
        assert!((rep.root_displacement[2] - r.leg_ratio).abs() < 1e-3, "{:?}", rep.root_displacement);
        assert_eq!(rep.flipped_joints, 0);
    }
}

#[test]
fn facing_is_carried_into_the_destination_frame() {
    let mut src = humanoid(1.0, 1.0, 1.0);
    let walk = add_walk(&mut src);
    let sm = resolve(&src);
    // Destination: the same body turned to face +X (rotate every rest position about Y).
    let mut dst = humanoid(1.0, 1.0, 1.0);
    let turn = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
    for n in &mut dst.nodes {
        n.translation = turn * n.translation;
        n.local = glam::Mat4::from_translation(n.translation);
    }
    let dm = resolve(&dst);
    assert!(dm.forward.distance(Vec3::X) < 1e-3, "{}", dm.forward);
    let r = Retarget::new(&src, &sm, &dst, &dm, RetargetOptions::default()).unwrap();
    let (_, rep) = r.clip(walk, "walk").unwrap();
    assert!((rep.root_displacement[0] - 1.0).abs() < 1e-3 && rep.root_displacement[2].abs() < 1e-3, "{:?}", rep.root_displacement);
    assert_eq!(rep.flipped_joints, 0);
}

#[test]
fn contact_ik_pins_sliding_feet_without_flipping_knees() {
    // Source: pelvis travels, the left leg is fixed relative to it, so the left ankle slides
    // slowly along the ground: a contact that leaks 0.2 m/s.
    let mut src = humanoid(1.0, 1.0, 1.0);
    let sm = resolve(&src);
    let times: Vec<f32> = (0..31).map(|i| i as f32 / 30.0).collect();
    let base = src.nodes[sm.pelvis].translation;
    src.clips.push(Clip {
        name: "slide".into(),
        duration: 1.0,
        curves: vec![Curve { node: sm.pelvis, property: Property::Translation, interpolation: Interpolation::Linear, times: times.clone(), values: times.iter().map(|t| (base + Vec3::Z * 0.2 * t).extend(0.0)).collect() }],
    });
    let dst = humanoid(1.2, 1.0, 1.0);
    let dm = resolve(&dst);
    let opts = RetargetOptions { foot_contact: true, ..Default::default() };
    let r = Retarget::new(&src, &sm, &dst, &dm, opts).unwrap();
    let (clip, rep) = r.clip(0, "slide").unwrap();
    assert!(rep.contact_frames[0] > 25, "{rep:?}");
    assert!(rep.slip_max_before_ik > 0.007, "{rep:?}");
    assert!(rep.slip_max < 1e-3, "{rep:?}");
    assert_eq!(rep.flipped_joints, 0);
    assert!(rep.max_rotation_jump_excess_deg < 10.0, "{rep:?}");
    // Emitted keys are unit quaternions with a continuous sign.
    for c in clip.curves.iter().filter(|c| c.property == Property::Rotation) {
        for w in c.values.windows(2) {
            assert!((w[0].length() - 1.0).abs() < 1e-3 && w[0].dot(w[1]) >= 0.0);
        }
    }
}

#[test]
fn limb_alignment_maps_a_t_pose_source_onto_an_a_pose_destination() {
    let src = humanoid(1.0, 1.0, 1.0);
    let sm = resolve(&src);
    // Destination: same body with the arms lowered 70 degrees in the rest pose (an A-pose).
    let mut dst = humanoid(1.1, 0.9, 1.0);
    let map = auto_map(&dst, "dst").unwrap();
    let dm0 = map.resolve(&dst).unwrap();
    for side in 0..2 {
        let up = dm0.arms[side].as_ref().unwrap().0[1];
        let sign = if side == 0 { -1.0 } else { 1.0 };
        dst.nodes[up].rotation = Quat::from_rotation_z(sign * 70f32.to_radians());
    }
    let dm = map.resolve(&dst).unwrap();
    let dir = |rig: &Rig, pose: &crate::animation::Pose, a: usize, b: usize| {
        let p = rig.world(pose);
        (p[b].w_axis.truncate() - p[a].w_axis.truncate()).normalize()
    };
    for align in [false, true] {
        let opts = RetargetOptions { align_limbs: align, ..Default::default() };
        let r = Retarget::new(&src, &sm, &dst, &dm, opts).unwrap();
        let out = r.pose(&src.rest_pose());
        for side in 0..2 {
            let (sa, da) = (&sm.arms[side].as_ref().unwrap().0, &dm.arms[side].as_ref().unwrap().0);
            let want = if align { dir(&src, &src.rest_pose(), sa[1], sa[2]) } else { dir(&dst, &dst.rest_pose(), da[1], da[2]) };
            let got = dir(&dst, &out, da[1], da[2]);
            assert!(got.angle_between(want) < 1e-2, "align {align} side {side}: {got} vs {want}");
        }
        // Legs and spine are untouched by the arm rest difference.
        assert!(out.0[dm.pelvis].r.angle_between(dst.rest_pose().0[dm.pelvis].r) < 1e-3);
    }
}

#[test]
fn two_bone_ik_matches_canonical_accuracy_and_preserves_ankle_world_rotation() {
    // 1. Humanoid leg: reachable goal and exact full extension preserve ankle world rotation.
    let rig = humanoid(1.2, 1.0, 1.0);
    let dm = resolve(&rig);
    let chain = [dm.legs[0][0], dm.legs[0][1], dm.legs[0][2]];
    let mut base = rig.rest_pose();
    base.0[chain[2]].r = (Quat::from_rotation_x(0.25) * Quat::from_rotation_y(-0.15)).normalize();
    let orig_ankle_w = world_rotations(&rig, &base)[chain[2]];
    let p0 = positions(&rig, &base);
    let (l1, l2) = (p0[chain[0]].distance(p0[chain[1]]), p0[chain[1]].distance(p0[chain[2]]));

    // Reachable target.
    let mut pose = base.clone();
    let target = p0[chain[2]] + Vec3::new(0.02, 0.12, -0.15);
    two_bone_ik(&rig, &mut pose, chain, target, dm.forward);
    let p = positions(&rig, &pose);
    assert!(p[chain[2]].distance(target) < 2e-5, "{} vs {target}", p[chain[2]]);
    assert!((p[chain[0]].distance(p[chain[1]]) - l1).abs() < 2e-5);
    assert!((p[chain[1]].distance(p[chain[2]]) - l2).abs() < 2e-5);
    assert!(world_rotations(&rig, &pose)[chain[2]].angle_between(orig_ankle_w) < 1e-4);

    // Exact full extension (no 0.9999 reach truncation bias).
    let mut ext_pose = base.clone();
    let ext_dir = Vec3::new(0.0, -0.95, -0.31225).normalize();
    let ext_target = p0[chain[0]] + ext_dir * (l1 + l2);
    two_bone_ik(&rig, &mut ext_pose, chain, ext_target, dm.forward);
    let pe = positions(&rig, &ext_pose);
    assert!(
        pe[chain[2]].distance(ext_target) < 2e-5,
        "full extension err: {} vs {ext_target}",
        pe[chain[2]]
    );
    assert!(world_rotations(&rig, &ext_pose)[chain[2]].angle_between(orig_ankle_w) < 1e-4);

    // 2. Straight limb with intermediate thigh/shin twist joints: `forward` picks bend plane,
    // exact 180-degree opposite target resolves accurately, and ankle world rotation holds.
    let twist_rig = crate::synthetic_rig::from_joints(&[
        (None, Vec3::new(0.0, 1.0, 0.0)),     // 0: hip
        (Some(0), Vec3::new(0.0, 0.75, 0.0)), // 1: thigh twist
        (Some(1), Vec3::new(0.0, 0.5, 0.0)),  // 2: knee (straight)
        (Some(2), Vec3::new(0.0, 0.25, 0.0)), // 3: shin twist
        (Some(3), Vec3::new(0.0, 0.0, 0.0)),  // 4: ankle
    ]);
    let mut base_tw = twist_rig.rest_pose();
    base_tw.0[4].r = (Quat::from_rotation_x(0.35) * Quat::from_rotation_y(-0.2)).normalize();
    let orig_tw_ankle = world_rotations(&twist_rig, &base_tw)[4];

    let mut bent = base_tw.clone();
    let bent_target = Vec3::new(0.0, 0.3, 0.1);
    two_bone_ik(&twist_rig, &mut bent, [0, 2, 4], bent_target, Vec3::Z);
    let pb = positions(&twist_rig, &bent);
    assert!(pb[4].distance(bent_target) < 2e-5, "{} vs {bent_target}", pb[4]);
    assert!(pb[2].z > 0.2, "straight limb must bend toward +forward: {:?}", pb[2]);
    assert!((pb[0].distance(pb[2]) - 0.5).abs() < 2e-5);
    assert!((pb[2].distance(pb[4]) - 0.5).abs() < 2e-5);
    assert!(
        world_rotations(&twist_rig, &bent)[4].angle_between(orig_tw_ankle) < 1e-4,
        "ankle world rotation drifted across shin twist joint"
    );

    // Exact 180-degree opposite target (+Y at full reach from initial -Y straight limb).
    let mut opp = base_tw;
    let opp_target = Vec3::new(0.0, 2.0, 0.0);
    two_bone_ik(&twist_rig, &mut opp, [0, 2, 4], opp_target, Vec3::Z);
    let po = positions(&twist_rig, &opp);
    assert!(po[4].distance(opp_target) < 2e-5, "{} vs {opp_target}", po[4]);
    assert!(world_rotations(&twist_rig, &opp)[4].angle_between(orig_tw_ankle) < 1e-4);
}
