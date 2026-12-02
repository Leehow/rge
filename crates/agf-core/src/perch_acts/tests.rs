use super::bake::soften_scratch_reach;
use super::contact::{
    conform_toe_inline, lowest_above_deck, orthonormal, rotate_world, search_sole_normal,
    solve_two_bone_ik, toe_dominated_verts,
};
use super::{
    PerchActClip, PerchActConfig, PerchActKind, PerchActLintLimits, PerchRigInfo, ScratchEffector,
    bake_perch_act, bake_perch_act_with_mesh, lint_perch_act, lint_perch_act_with_mesh,
    measure_foot_mesh_contact,
};
use crate::animation::{Pose, Property, Rig};
use crate::skeleton::auto_map;
use crate::synthetic_rig::{from_joints, winged};
use glam::{Mat3, Mat4, Quat, Vec3};

#[test]
fn scratch_reach_reserves_knee_bend_and_caps_curled_toe_extension() {
    // A curl may lengthen the knee-to-claw chord even though no bone scaled.
    // Check both the straight-rest chord and the longer, curled chord.
    let hip = Vec3::new(1.0, 2.0, 3.0);
    let dir = Vec3::new(1.0, -2.0, 3.0).normalize();
    for l2 in [0.6_f32, 0.64] {
        let within = hip + 0.85 * dir;
        assert_eq!(soften_scratch_reach(hip, within, 0.4, l2, 1.0), within);
        let far = hip + 1.1 * dir;
        let limited = soften_scratch_reach(hip, far, 0.4, l2, 1.0) - hip;
        let dist = limited.length();
        let knee_deg = ((0.4_f32.powi(2) + l2 * l2 - dist * dist) / (2.0 * 0.4 * l2))
            .clamp(-1.0, 1.0)
            .acos()
            .to_degrees();
        assert!(dist <= 0.99501, "extension cap lost: {dist}");
        assert!(knee_deg <= 168.01, "bend reserve lost: {knee_deg}");
        assert!(limited.normalize().dot(dir) > 0.99999);
    }
}

#[test]
fn all_four_perch_acts_bake_roundtrip_and_pass_lints_on_synthetic_winged() {
    let (rig, _) = winged();
    let map = auto_map(&rig, "synthetic_winged").unwrap();
    let cfg = PerchActConfig::default();
    let limits = PerchActLintLimits::default();
    let actor_scale = 4.0; // ~15 m wingspan dragon scale

    for act in PerchActKind::ALL {
        let resolved = map.resolve(&rig).unwrap();
        let clip = bake_perch_act(
            &rig,
            resolved,
            act,
            "synthetic_winged",
            "synthetic.json",
            &cfg,
        )
        .unwrap();
        let json = clip.to_json_pretty().unwrap();
        let reloaded = PerchActClip::from_json(json.as_bytes()).unwrap();
        assert_eq!(reloaded.act, act);
        assert!(!reloaded.tracks.is_empty());

        let resolved2 = map.resolve(&rig).unwrap();
        let (rep, samples) =
            lint_perch_act(&rig, resolved2, &reloaded, actor_scale, &cfg, &limits).unwrap();
        assert!(
            rep.pass,
            "act {:?} failed lints: {:?}\nreport={:#?}",
            act, rep.failures, rep
        );
        assert!(samples.len() > 60);
        assert!(rep.worst_planted_foot_speed_m_s < 0.05);
    }
}

#[test]
fn short_legged_winged_rig_automatically_selects_wing_thumb_claw() {
    // Build a winged rig with a long torso and short hind legs so hind foot cannot reach head.
    let mut j: Vec<(Option<usize>, Vec3)> = Vec::new();
    let mut add = |p: Option<usize>, v: [f32; 3]| {
        j.push((p, Vec3::from(v)));
        j.len() - 1
    };
    let root = add(None, [0.0, 1.0, 0.0]);
    let pelvis = add(Some(root), [0.0, 1.0, 0.02]);
    let s1 = add(Some(pelvis), [0.0, 1.0, 0.65]);
    let chest = add(Some(s1), [0.0, 1.0, 1.30]);
    let n0 = add(Some(chest), [0.0, 1.08, 1.50]);
    let n1 = add(Some(n0), [0.0, 1.16, 1.70]);
    let head = add(Some(n1), [0.0, 1.22, 1.90]);
    let _head_end = add(Some(head), [0.0, 1.22, 2.05]);
    // Left & right wings with generous arm reach from chest.
    let sl = add(Some(chest), [0.15, 1.05, 1.30]);
    let el = add(Some(sl), [0.60, 1.05, 1.25]);
    let wl = add(Some(el), [1.10, 1.05, 1.20]);
    for (a, b) in [
        ([1.3, 1.05, 1.3], [1.8, 1.05, 1.4]),
        ([1.3, 1.05, 1.0], [1.7, 1.05, 0.8]),
    ] {
        let f = add(Some(wl), a);
        add(Some(f), b);
    }
    let sr = add(Some(chest), [-0.15, 1.05, 1.30]);
    let er = add(Some(sr), [-0.60, 1.05, 1.25]);
    let wr = add(Some(er), [-1.10, 1.05, 1.20]);
    for (a, b) in [
        ([-1.3, 1.05, 1.3], [-1.8, 1.05, 1.4]),
        ([-1.3, 1.05, 1.0], [-1.7, 1.05, 0.8]),
    ] {
        let f = add(Some(wr), a);
        add(Some(f), b);
    }
    // Short hind legs (cannot reach head 1.9 units ahead).
    for x in [0.15f32, -0.15] {
        let a = add(Some(pelvis), [x, 0.95, -0.05]);
        let b = add(Some(a), [x * 1.1, 0.80, -0.12]);
        let _c = add(Some(b), [x * 1.1, 0.65, -0.18]);
    }
    let mut prev = pelvis;
    for k in 0..5 {
        prev = add(Some(prev), [0.0, 1.0, -0.25 - 0.2 * k as f32]);
    }
    let rig = from_joints(&j);
    let map = auto_map(&rig, "short_leg_wyvern").unwrap();
    let cfg = PerchActConfig::default();
    let clip = bake_perch_act(
        &rig,
        map.resolve(&rig).unwrap(),
        PerchActKind::HeadScratch,
        "short_leg",
        "s.json",
        &cfg,
    )
    .unwrap();
    let anat = clip.scratch_anatomy.as_ref().unwrap();
    assert_eq!(anat.effector, ScratchEffector::WingThumbLeft);
}

#[test]
fn eyelid_rig_records_and_animates_half_closed_eyelids() {
    let (mut rig, ids) = winged();
    let lid_idx = rig.nodes.len();
    let head_t = Vec3::new(0.03, 0.03, 0.05);
    rig.nodes.push(crate::animation::Node {
        name: "eyelid_l".into(),
        parent: Some(ids.head),
        local: Mat4::from_translation(head_t),
        translation: head_t,
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    });
    rig.order.push(lid_idx);
    let map = auto_map(&rig, "eyelid_winged").unwrap();
    let cfg = PerchActConfig::default();
    let clip = bake_perch_act(
        &rig,
        map.resolve(&rig).unwrap(),
        PerchActKind::HeadScratch,
        "eyelid_winged",
        "e.json",
        &cfg,
    )
    .unwrap();
    let anat = clip.scratch_anatomy.as_ref().unwrap();
    assert!(anat.has_eyelids);
    assert_eq!(anat.eyelid_nodes, vec!["eyelid_l"]);
    assert!(
        clip.tracks
            .iter()
            .any(|t| t.node == "eyelid_l" && t.property == Property::Rotation)
    );
}

#[test]
fn wyvern_proportioned_hind_foot_scratch_satisfies_reviewer_metrics() {
    // Synthetic winged rig matching wyvern_rig_v2 proportions (root below pelvis, long hind legs
    // that comfortably reach the curled cheek, 4-vertebra neck, 8-joint tail) at 16 m dragon scale.
    let mut j: Vec<(Option<usize>, Vec3)> = Vec::new();
    let mut add = |p: Option<usize>, v: [f32; 3]| {
        j.push((p, Vec3::from(v)));
        j.len() - 1
    };
    let root = add(None, [0.0, 0.0, 0.0]);
    let pelvis = add(Some(root), [0.0, 2.0, 0.0]);
    let chest = add(Some(pelvis), [0.0, 2.15, 0.85]);
    let n0 = add(Some(chest), [0.0, 2.35, 1.25]);
    let n1 = add(Some(n0), [0.0, 2.55, 1.65]);
    let n2 = add(Some(n1), [0.0, 2.75, 2.05]);
    let n3 = add(Some(n2), [0.0, 2.95, 2.45]);
    let head = add(Some(n3), [0.0, 3.05, 2.85]);
    let _snout = add(Some(head), [0.0, 3.05, 3.50]);
    // Left & right wings.
    let sl = add(Some(chest), [0.45, 2.25, 0.80]);
    let el = add(Some(sl), [1.80, 2.35, 0.65]);
    let wl = add(Some(el), [3.40, 2.45, 0.50]);
    for (a, b) in [
        ([4.6, 2.45, 0.8], [6.4, 2.45, 1.1]),
        ([4.4, 2.45, 0.0], [5.8, 2.45, -0.6]),
    ] {
        let f = add(Some(wl), a);
        add(Some(f), b);
    }
    let sr = add(Some(chest), [-0.45, 2.25, 0.80]);
    let er = add(Some(sr), [-1.80, 2.35, 0.65]);
    let wr = add(Some(er), [-3.40, 2.45, 0.50]);
    for (a, b) in [
        ([-4.6, 2.45, 0.8], [-6.4, 2.45, 1.1]),
        ([-4.4, 2.45, 0.0], [-5.8, 2.45, -0.6]),
    ] {
        let f = add(Some(wr), a);
        add(Some(f), b);
    }
    // Long wyvern hind legs (~2.05 m reach, ~1.20 m stance width).
    for x in [0.60f32, -0.60] {
        let a = add(Some(pelvis), [x, 1.90, -0.05]);
        let b = add(Some(a), [x * 1.05, 1.05, -0.55]);
        let _c = add(Some(b), [x * 1.02, 0.05, -0.25]);
    }
    let mut prev = pelvis;
    for k in 0..8 {
        prev = add(
            Some(prev),
            [0.0, 1.95 - 0.08 * k as f32, -0.55 - 0.55 * k as f32],
        );
    }
    let rig = from_joints(&j);
    let map = auto_map(&rig, "wyvern_prop").unwrap();
    let cfg = PerchActConfig::default();
    let limits = PerchActLintLimits::default();
    let clip = bake_perch_act(
        &rig,
        map.resolve(&rig).unwrap(),
        PerchActKind::HeadScratch,
        "wyvern_prop",
        "w.json",
        &cfg,
    )
    .unwrap();
    let (rep, _samples) =
        lint_perch_act(&rig, map.resolve(&rig).unwrap(), &clip, 1.0, &cfg, &limits).unwrap();
    assert!(
        rep.pass,
        "wyvern_prop scratch failed lints: {:?}\n{:#?}",
        rep.failures, rep
    );
    assert!(
        rep.min_self_clearance_m >= 0.03,
        "clearance {:.4} < 0.03 m",
        rep.min_self_clearance_m
    );
    let sm = rep.head_scratch.as_ref().unwrap();
    assert_eq!(sm.effector, "HindFootLeft");
    assert!(
        sm.weight_shift_peak_m >= 0.45,
        "weight shift {:.3} < 0.45 m",
        sm.weight_shift_peak_m
    );
    assert!(
        sm.mean_stroke_travel_m >= 0.15 && sm.max_stroke_travel_m <= 0.28,
        "stroke travels {:?}",
        sm.stroke_travels_m
    );
    assert!(
        sm.first_two_stronger,
        "first two strokes not stronger: {:?}",
        sm.stroke_travels_m
    );
    assert!(
        sm.head_roll_sway_amp_deg >= 2.5 && sm.head_roll_sway_amp_deg <= 8.0,
        "head sway {:.2} deg",
        sm.head_roll_sway_amp_deg
    );
    assert!(
        sm.head_side_tilt_deg >= 15.0,
        "side tilt {:.1} deg",
        sm.head_side_tilt_deg
    );
    assert!(
        sm.head_pitch_max_deg <= 12.0,
        "snout pitch {:.1} deg",
        sm.head_pitch_max_deg
    );
    assert!(
        (3..=4).contains(&sm.stroke_count) && sm.stroke_burst_s <= 1.0,
        "strokes {} burst {:.3} s",
        sm.stroke_count, sm.stroke_burst_s
    );
    assert!(
        sm.body_aftershock_deg >= 0.5,
        "body aftershock {:.2} deg",
        sm.body_aftershock_deg
    );
    assert!(
        sm.tail_counterbalance_deg >= 12.0,
        "tail counterbalance {:.2} deg",
        sm.tail_counterbalance_deg
    );
    assert!(
        sm.tail_aftershock_deg >= 0.5,
        "tail aftershock {:.2} deg",
        sm.tail_aftershock_deg
    );
}

/// The pre-S2 private solver (`d8eab5ba`), kept only as a reference for the replacement.
fn legacy_two_bone_ik(
    rig: &Rig,
    pose: &mut Pose,
    chain: [usize; 3],
    target: Vec3,
    fallback: Vec3,
    pole_dir: Option<(Vec3, f32)>,
) {
    let [a, b, c] = chain;
    let pos = |w: &[Mat4], i: usize| w[i].w_axis.truncate();
    let world = rig.world(pose);
    let (pa, pb, pc) = (pos(&world, a), pos(&world, b), pos(&world, c));
    let (l1, l2) = (pa.distance(pb), pb.distance(pc));
    let min_d = (l1 - l2).abs() + 1e-4;
    let max_d = (l1 + l2 - 1e-4).max(min_d + 1e-4);
    let dist = pa.distance(target).clamp(min_d, max_d);
    let cur = pa.distance(pc).clamp(min_d, max_d);
    let n = (pb - pa).cross(pc - pb).normalize_or(fallback);
    let angle_for = |d: f32| {
        ((l1 * l1 + l2 * l2 - d * d) / (2.0 * l1 * l2))
            .clamp(-1.0, 1.0)
            .acos()
    };
    rotate_world(
        pose,
        &world[b],
        b,
        Quat::from_axis_angle(n, angle_for(cur) - angle_for(dist)),
    );
    let world = rig.world(pose);
    let (cur_dir, tgt_dir) = ((pos(&world, c) - pa).normalize(), (target - pa).normalize());
    rotate_world(
        pose,
        &world[a],
        a,
        Quat::from_rotation_arc(cur_dir, tgt_dir),
    );
    if let Some((pole, blend)) = pole_dir {
        let world = rig.world(pose);
        let (pa, pb, pc) = (pos(&world, a), pos(&world, b), pos(&world, c));
        let axis = (pc - pa).normalize();
        let cb = ((pb - pa) - axis * (pb - pa).dot(axis)).normalize();
        let wb = (pole - axis * pole.dot(axis)).normalize();
        let twist = cb.cross(wb).dot(axis).atan2(cb.dot(wb)) * blend;
        rotate_world(pose, &world[a], a, Quat::from_axis_angle(axis, twist));
    }
}

fn bent_leg() -> Rig {
    // Pelvis, hip, knee (bent forward), ankle, toe: legs hang along -Y, left = +X, fwd = +Z.
    from_joints(&[
        (None, Vec3::new(0.0, 1.2, 0.0)),
        (Some(0), Vec3::new(0.2, 1.1, 0.0)),
        (Some(1), Vec3::new(0.22, 0.62, 0.18)),
        (Some(2), Vec3::new(0.24, 0.1, 0.02)),
        (Some(3), Vec3::new(0.24, 0.05, 0.12)),
    ])
}

#[test]
fn rigid_ik_adapter_matches_legacy_solver_where_the_bend_plane_is_determined() {
    // With a full-weight pole the final knee plane is fixed by the pole alone, and without a pole
    // an in-plane target keeps the current plane, so both solvers must agree exactly there.
    let rig = bent_leg();
    let chain = [1, 2, 3];
    let rest = rig.rest_pose();
    let w0 = rig.world(&rest);
    let hip = w0[1].w_axis.truncate();
    let plane_n = (w0[2].w_axis.truncate() - hip)
        .cross(w0[3].w_axis.truncate() - hip)
        .normalize();
    let pole = Vec3::new(0.3, 0.1, 1.0).normalize();
    let mut cases = Vec::new();
    for k in 0..12 {
        let f = k as f32 / 11.0;
        let dir = Vec3::new(0.25 * (f - 0.5), -1.0, 0.6 * (0.5 - f)).normalize();
        let target = hip + dir * (0.45 + 0.45 * f);
        cases.push((target, Some((pole, 1.0))));
        let in_plane = target - plane_n * (target - hip).dot(plane_n);
        cases.push((in_plane, None));
    }
    for (target, pole_dir) in cases {
        let (mut new, mut old) = (rest.clone(), rest.clone());
        assert!(solve_two_bone_ik(
            &rig,
            &mut new,
            chain,
            target,
            Vec3::X,
            pole_dir
        ));
        legacy_two_bone_ik(&rig, &mut old, chain, target, Vec3::X, pole_dir);
        let (wn, wo) = (rig.world(&new), rig.world(&old));
        // Joint positions only: the two solvers distribute axial bone twist differently.
        for j in [2, 3] {
            let (a, b) = (wn[j].w_axis.truncate(), wo[j].w_axis.truncate());
            assert!(
                a.distance(b) < 2e-4,
                "joint {j} for {target} / {pole_dir:?}: {a} vs legacy {b}"
            );
        }
        assert!(wn[3].w_axis.truncate().distance(target) < 1e-4);
    }
}

#[test]
fn straight_leg_without_pole_folds_its_knee_about_the_left_axis() {
    // A fully straight chain has no bend plane to carry; like the legacy solver the knee must
    // fold about `left` (+X) toward +Z (forward), not toward an arbitrary perpendicular.
    let rig = from_joints(&[
        (None, Vec3::new(0.0, 1.0, 0.0)),
        (Some(0), Vec3::new(0.0, 0.5, 0.0)),
        (Some(1), Vec3::ZERO),
    ]);
    let mut pose = rig.rest_pose();
    let target = Vec3::new(0.0, 0.3, 0.0);
    assert!(solve_two_bone_ik(
        &rig,
        &mut pose,
        [0, 1, 2],
        target,
        Vec3::X,
        None
    ));
    let w = rig.world(&pose);
    let (knee, tip) = (w[1].w_axis.truncate(), w[2].w_axis.truncate());
    assert!(tip.distance(target) < 1e-5, "tip {tip}");
    assert!(knee.z > 0.3 && knee.x.abs() < 1e-5, "knee {knee}");
    assert!(
        (knee.distance(Vec3::Y) - 0.5).abs() < 1e-5 && (tip.distance(knee) - 0.5).abs() < 1e-5
    );
}

#[test]
fn sheared_leg_parent_refuses_perch_analysis_instead_of_stretching() {
    // A non-uniformly scaled pelvis makes every hip parent frame non-rigid: the rigid solver
    // refuses, the pose is never stretched toward the deck, and analysis reports why.
    let (mut rig, ids) = winged();
    let p = &mut rig.nodes[ids.pelvis];
    p.scale = Vec3::new(1.0, 1.6, 1.0);
    p.local = Mat4::from_scale_rotation_translation(p.scale, p.rotation, p.translation);
    let map = auto_map(&rig, "sheared_winged").unwrap();
    let err =
        PerchRigInfo::analyze(&rig, map.resolve(&rig).unwrap(), &PerchActConfig::default())
            .expect_err("sheared hip parents must be refused");
    assert!(format!("{err:#}").contains("refused"), "{err:#}");
    let err = bake_perch_act(
        &rig,
        map.resolve(&rig).unwrap(),
        PerchActKind::Crouch,
        "s",
        "s.json",
        &PerchActConfig::default(),
    )
    .expect_err("bake must not succeed on a refused rig");
    assert!(format!("{err:#}").contains("refused"), "{err:#}");
}

#[test]
fn jaw_auto_detection_closes_in_perch_and_relaxes_during_scratch() {
    let (mut rig, ids) = winged();
    let jaw_idx = rig.nodes.len();
    // Place mandible child forward (+Z in synthetic winged) and below (-Y) head.
    let jaw_t = Vec3::new(0.0, -0.05, 0.06);
    rig.nodes.push(crate::animation::Node {
        name: "lower_mandible".into(),
        parent: Some(ids.head),
        local: Mat4::from_translation(jaw_t),
        translation: jaw_t,
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    });
    rig.order.push(jaw_idx);
    let mut map = auto_map(&rig, "jaw_winged").unwrap();
    // Force `jaw: None` to exercise geometry-based auto-detection (like wyvern_rig_v2's bone_8).
    map.jaw = None;
    let cfg = PerchActConfig::default();
    let info = PerchRigInfo::analyze(&rig, map.resolve(&rig).unwrap(), &cfg).unwrap();
    assert_eq!(info.jaw_node, Some(jaw_idx));

    let crouch = bake_perch_act(
        &rig,
        map.resolve(&rig).unwrap(),
        PerchActKind::Crouch,
        "j",
        "j.json",
        &cfg,
    )
    .unwrap();
    let scratch = bake_perch_act(
        &rig,
        map.resolve(&rig).unwrap(),
        PerchActKind::HeadScratch,
        "j",
        "j.json",
        &cfg,
    )
    .unwrap();
    let p_crouch = crouch.sample_pose_via_rig(&rig, 0.0).unwrap();
    let p_scratch_mid = scratch.sample_pose_via_rig(&rig, 1.8).unwrap();
    let ang_of = |q: Quat| 2.0 * q.w.abs().clamp(0.0, 1.0).acos().to_degrees();
    let a_closed = ang_of(p_crouch.0[jaw_idx].r);
    let a_scratch = ang_of(p_scratch_mid.0[jaw_idx].r);
    assert!(
        a_closed >= 38.0,
        "expected closed perch jaw >= 38 deg, got {a_closed:.1}"
    );
    assert!(
        a_scratch >= 18.0 && a_scratch <= 28.0,
        "expected relaxed half-open scratch jaw in 18..28 deg, got {a_scratch:.1}"
    );
}

#[test]
fn foot_sole_leveling_flattens_tilted_toes_onto_perch_plane() {
    let (mut rig, ids) = winged();
    // Attach 4 tilted toes under the left foot joint (`ids.legs[0][2]`).
    let foot = ids.legs[0][2];
    let toe_offsets = [
        Vec3::new(0.05, -0.02, 0.08),
        Vec3::new(-0.04, -0.08, 0.06),
        Vec3::new(0.03, -0.05, -0.05),
        Vec3::new(-0.05, -0.09, -0.03),
    ];
    let mut toe_nodes = Vec::new();
    for (k, off) in toe_offsets.into_iter().enumerate() {
        let idx = rig.nodes.len();
        rig.nodes.push(crate::animation::Node {
            name: format!("l_toe_{k}"),
            parent: Some(foot),
            local: Mat4::from_translation(off),
            translation: off,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        });
        rig.order.push(idx);
        toe_nodes.push(idx);
    }
    let map = auto_map(&rig, "toed_winged").unwrap();
    let cfg = PerchActConfig::default();
    let info = PerchRigInfo::analyze(&rig, map.resolve(&rig).unwrap(), &cfg).unwrap();
    let w = rig.world(&info.settled_pose);
    let ys: Vec<f32> = toe_nodes
        .iter()
        .map(|&j| w[j].w_axis.truncate().y)
        .collect();
    let spread = ys.iter().copied().fold(f32::NEG_INFINITY, f32::max)
        - ys.iter().copied().fold(f32::INFINITY, f32::min);
    assert!(
        spread < 0.02,
        "expected leveled toes to lie near one horizontal plane (spread < 0.02), got {spread:.4} ({ys:?})"
    );
}

#[test]
fn sole_search_recovers_flat_talons_from_flipped_or_tilted_fit() {
    // A 4-toed foot (3 front toes + rear hallux) whose true sole normal is tilted 50 deg, with
    // curved claws (tip lowest), dorsal knuckles and a heel pad above the sole. Starting from an
    // upside-down or 70 deg-off least-squares fit, the search must return the true normal.
    let frame =
        Quat::from_rotation_x(50f32.to_radians()) * Quat::from_rotation_z(-20f32.to_radians());
    let n_true = frame * Vec3::Y;
    let foot_pos = Vec3::new(0.3, 0.8, -0.1);
    let to_world = |p: Vec3| foot_pos + frame * p;
    let sole_h = -0.05;
    let mut toe_verts = Vec::new();
    let mut tips = Vec::new();
    for (k, yaw_deg) in [30.0f32, 0.0, -30.0, 180.0].into_iter().enumerate() {
        let dir = Quat::from_rotation_y(yaw_deg.to_radians()) * Vec3::Z;
        let len = if k == 3 {
            0.06
        } else {
            0.09 + 0.01 * (k == 1) as i32 as f32
        };
        let tip = to_world(dir * len + Vec3::Y * sole_h);
        let verts = vec![
            to_world(dir * (0.5 * len) + Vec3::Y * (sole_h + 0.003)),
            to_world(dir * (0.8 * len) + Vec3::Y * (sole_h + 0.004)),
            to_world(dir * (0.6 * len) + Vec3::Y * (sole_h + 0.025)),
            tip,
        ];
        toe_verts.push(verts);
        tips.push(tip);
    }
    let heel: Vec<Vec3> = [-0.02f32, 0.0, 0.02]
        .iter()
        .flat_map(|&x| [sole_h + 0.02, sole_h + 0.06].map(|y| to_world(Vec3::new(x, y, -0.01))))
        .collect();
    let claw = tips[1];
    for n_fit in [
        -n_true,
        Quat::from_rotation_z(70f32.to_radians()) * n_true,
        n_true,
    ] {
        let (n, stats) =
            search_sole_normal(foot_pos, &toe_verts, &tips, &heel, claw, n_fit).unwrap();
        let err_deg = n.dot(n_true).clamp(-1.0, 1.0).acos().to_degrees();
        assert!(
            err_deg < 2.0,
            "search returned {err_deg:.2} deg off the true sole normal (fit {n_fit:?}, {stats:?})"
        );
        assert!(
            stats.best_spread < 0.003,
            "toes not flat after search: {stats:?}"
        );
        assert!(
            !stats.heel_lowest,
            "heel must stay above the toes: {stats:?}"
        );
        assert!(
            (stats.ankle_h + sole_h).abs() < 0.003,
            "ankle height {:.4} != {:.4}",
            stats.ankle_h,
            -sole_h
        );
    }
}

#[test]
fn foot_sole_leveling_uses_rest_skinned_mesh_with_non_identity_ibm() {
    let (mut rig, ids) = winged();
    // Attach 4 toes under each foot (`k == 1` is a 2-segment front middle toe so `auto_map`
    // deterministically extends both leg chains to the front middle claw, matching `wyvern_rig_v2`):
    // - Left foot (li = 0): tilted raw unskinned vertices (+55 deg) corrected back by non-identity IBM.
    // - Right foot (li = 1): rest-pose foot hanging 115 deg past vertical (> 90 deg plantarflexion),
    //   where both `n_dorsal.dot(up) < 0` and `n_dorsal.dot(foot - centroid) < 0`.
    let toe_tips_local = [
        Vec3::new(0.05, -0.04, 0.07),
        Vec3::new(0.00, -0.04, 0.10), // longest front middle toe (2 segments: toe -> claw)
        Vec3::new(-0.05, -0.04, 0.07),
        Vec3::new(0.00, -0.04, -0.06), // rear hallux
    ];
    // Rotate right foot's bind pose 115 deg plantarflexed about +X (`left` in synthetic winged,
    // where `fwd = +Z`, `up = +Y`, `left = +X`, so +115 deg pitches +Z toes down and backwards).
    let hang_right = Quat::from_rotation_x(115f32.to_radians());
    let right_foot = ids.legs[1][2];
    rig.nodes[right_foot].rotation = hang_right;
    rig.nodes[right_foot].local = Mat4::from_scale_rotation_translation(
        rig.nodes[right_foot].scale,
        rig.nodes[right_foot].rotation,
        rig.nodes[right_foot].translation,
    );

    let mut toe_claws: [Vec<usize>; 2] = [Vec::new(), Vec::new()];
    for (li, leg) in ids.legs.iter().enumerate() {
        let foot = leg[2];
        let sx = if li == 0 { 1.0 } else { -1.0 };
        for (k, tip_off) in toe_tips_local.into_iter().enumerate() {
            let tip_s = Vec3::new(tip_off.x * sx, tip_off.y, tip_off.z);
            if k == 1 {
                let mid = tip_s * 0.6;
                let rem = tip_s - mid;
                let toe_idx = rig.nodes.len();
                rig.nodes.push(crate::animation::Node {
                    name: format!("foot{li}_toe_{k}"),
                    parent: Some(foot),
                    local: Mat4::from_translation(mid),
                    translation: mid,
                    rotation: Quat::IDENTITY,
                    scale: Vec3::ONE,
                });
                rig.order.push(toe_idx);
                let claw_idx = rig.nodes.len();
                rig.nodes.push(crate::animation::Node {
                    name: format!("foot{li}_claw_{k}"),
                    parent: Some(toe_idx),
                    local: Mat4::from_translation(rem),
                    translation: rem,
                    rotation: Quat::IDENTITY,
                    scale: Vec3::ONE,
                });
                rig.order.push(claw_idx);
                toe_claws[li].push(claw_idx);
            } else {
                let claw_idx = rig.nodes.len();
                rig.nodes.push(crate::animation::Node {
                    name: format!("foot{li}_claw_{k}"),
                    parent: Some(foot),
                    local: Mat4::from_translation(tip_s),
                    translation: tip_s,
                    rotation: Quat::IDENTITY,
                    scale: Vec3::ONE,
                });
                rig.order.push(claw_idx);
                toe_claws[li].push(claw_idx);
            }
        }
    }

    // Bind every node so `auto_map` sees the full skinned skeleton, while giving left-foot
    // claws a 55 deg raw-mesh offset compensated by a non-identity `rest_world * IBM`.
    let rest_w = rig.world(&rig.rest_pose());
    let bogus_left = Mat4::from_rotation_x(55f32.to_radians());
    let left_foot_p = rest_w[ids.legs[0][2]].w_axis.truncate();
    let left_raw_xform =
        Mat4::from_translation(left_foot_p) * bogus_left * Mat4::from_translation(-left_foot_p);

    rig.skinned = true;
    rig.bindings = (0..rig.nodes.len())
        .map(|ni| (ni, rest_w[ni].inverse()))
        .collect();
    let mut vertices = Vec::new();
    for li in 0..2 {
        let raw_xform = if li == 0 {
            left_raw_xform
        } else {
            Mat4::IDENTITY
        };
        let foot_mat = Mat3::from_mat4(rest_w[ids.legs[li][2]]);
        // True plantar talon tip lies slightly below (`-foot_local_up`) each claw joint, plus a
        // dorsal knuckle vertex above (`+foot_local_up`) to ensure plane fitting picks the plantar tips.
        let local_up_w = (foot_mat * Vec3::Y).normalize_or(Vec3::Y);
        for &cj in &toe_claws[li] {
            rig.bindings[cj] = (cj, rest_w[cj].inverse() * raw_xform.inverse());
            let pal_id = (cj + 1) as u16;
            let tip_rest = rest_w[cj].w_axis.truncate();
            for dy in [-0.015f32, 0.018f32] {
                let p_rest = tip_rest + local_up_w * dy;
                let p_raw = raw_xform.transform_point3(p_rest);
                vertices.push(crate::mesh::Vertex {
                    position: p_raw.to_array(),
                    normal: [0.0, 1.0, 0.0],
                    uv: [0.0, 0.0],
                    uv1: [0.0, 0.0],
                    tangent: [1.0, 0.0, 0.0, 1.0],
                    joints: [pal_id, 0, 0, 0],
                    weights: [1.0, 0.0, 0.0, 0.0],
                });
            }
        }
    }
    rig.normalize = Mat4::IDENTITY;
    rig.denormalize = Mat4::IDENTITY;
    let mesh = crate::mesh::Mesh {
        rig: Some(rig.clone()),
        parts: vec![crate::mesh::Part {
            weather_masks: None,
            vertices,
            indices: vec![],
            material: crate::mesh::Material::default(),
        }],
        bounds: [[-1.0, -1.0, -1.0], [1.0, 1.0, 1.0]],
        ..Default::default()
    };

    let map = auto_map(&rig, "repaired_ibm_winged").unwrap();
    let cfg = PerchActConfig::default();
    let info =
        PerchRigInfo::analyze_with_mesh(&rig, Some(&mesh), map.resolve(&rig).unwrap(), &cfg)
            .unwrap();
    let feet_center = (info.stance[0] + info.stance[1]) * 0.5;
    let deck_ref = Vec3::new(
        feet_center.x,
        info.ground_y - info.sole_pad_rig,
        feet_center.z,
    );
    let model = Mat4::from_translation(-deck_ref);
    let contact = measure_foot_mesh_contact(&rig, &mesh, &info, &info.settled_pose, model);
    for (li, c) in contact.iter().enumerate() {
        assert!(
            c.gap_m < 0.015 && c.penetration_m < 0.015,
            "foot {li} must sit flush on Y=0 despite non-identity IBM / >90 deg hang: gap={:.4} pen={:.4} toes={:?}",
            c.gap_m,
            c.penetration_m,
            c.toe_min_y_m
        );
        assert!(
            c.toe_spread_m < 0.02,
            "foot {li} toes must sit coplanar on Y=0: spread={:.4} toes={:?}",
            c.toe_spread_m,
            c.toe_min_y_m
        );
        assert!(
            c.front_toe_forward_dot > 0.5,
            "foot {li} front claw must point forward (not flipped upside-down): forward_dot={:.3}",
            c.front_toe_forward_dot
        );
    }
}

#[test]
fn foot_sole_leveling_hanging_and_mirrored_leg_pass_all_acts() {
    // Verify a 4-toed winged rig whose right leg has both a 115 deg hanging bind foot AND a
    // negative-scale mirrored hip still bakes & passes all 60 Hz lints (no knee lock or foot lift)
    // while keeping both feet flat, coplanar, and forward-facing on Y = 0.
    let (mut rig, ids) = winged();
    // Shape both legs into a digitigrade wyvern hock (hip -> back hock -> forward ankle) so
    // the front middle claw (`k == 1`) is the farthest leaf from the hip on both sides, matching
    // `wyvern_rig_v2`, while giving the right leg a mirrored hip (`scale.x = -1`) and 115 deg hang.
    for (li, leg) in ids.legs.iter().enumerate() {
        let sx = if li == 0 { 1.0 } else { -1.0 };
        let knee = leg[1];
        let foot = leg[2];
        rig.nodes[knee].translation = Vec3::new(0.03 * sx, -0.25, -0.17);
        rig.nodes[knee].local = Mat4::from_translation(rig.nodes[knee].translation);
        rig.nodes[foot].translation = Vec3::new(0.015 * sx, -0.20, 0.20);
        rig.nodes[foot].local = Mat4::from_translation(rig.nodes[foot].translation);
    }
    let right_hip = ids.legs[1][0];
    let right_knee = ids.legs[1][1];
    let right_foot = ids.legs[1][2];

    // Mirror right hip along local X (`scale.x = -1`), adjusting child local translations so world
    // positions match the symmetric skeleton.
    rig.nodes[right_hip].scale = Vec3::new(-1.0, 1.0, 1.0);
    rig.nodes[right_hip].local = Mat4::from_scale_rotation_translation(
        rig.nodes[right_hip].scale,
        rig.nodes[right_hip].rotation,
        rig.nodes[right_hip].translation,
    );
    for &ni in &[right_knee, right_foot] {
        rig.nodes[ni].translation.x = -rig.nodes[ni].translation.x;
        rig.nodes[ni].local = Mat4::from_scale_rotation_translation(
            rig.nodes[ni].scale,
            rig.nodes[ni].rotation,
            rig.nodes[ni].translation,
        );
    }
    // Hang right foot 115 deg plantarflexed about local +X (`left` = +X in winged(), under X-mirror).
    rig.nodes[right_foot].rotation = Quat::from_rotation_x(115f32.to_radians());
    rig.nodes[right_foot].local = Mat4::from_scale_rotation_translation(
        rig.nodes[right_foot].scale,
        rig.nodes[right_foot].rotation,
        rig.nodes[right_foot].translation,
    );

    let toe_tips_local = [
        Vec3::new(0.05, -0.04, 0.07),
        Vec3::new(0.00, -0.04, 0.11),
        Vec3::new(-0.05, -0.04, 0.07),
        Vec3::new(0.00, -0.04, -0.05),
    ];
    let mut toe_claws: [Vec<usize>; 2] = [Vec::new(), Vec::new()];
    for (li, leg) in ids.legs.iter().enumerate() {
        let foot = leg[2];
        for (k, tip_off) in toe_tips_local.into_iter().enumerate() {
            if k == 1 {
                let mid = tip_off * 0.6;
                let rem = tip_off - mid;
                let toe_idx = rig.nodes.len();
                rig.nodes.push(crate::animation::Node {
                    name: format!("mfoot{li}_toe_{k}"),
                    parent: Some(foot),
                    local: Mat4::from_translation(mid),
                    translation: mid,
                    rotation: Quat::IDENTITY,
                    scale: Vec3::ONE,
                });
                rig.order.push(toe_idx);
                let claw_idx = rig.nodes.len();
                rig.nodes.push(crate::animation::Node {
                    name: format!("mfoot{li}_claw_{k}"),
                    parent: Some(toe_idx),
                    local: Mat4::from_translation(rem),
                    translation: rem,
                    rotation: Quat::IDENTITY,
                    scale: Vec3::ONE,
                });
                rig.order.push(claw_idx);
                toe_claws[li].push(claw_idx);
            } else {
                let claw_idx = rig.nodes.len();
                rig.nodes.push(crate::animation::Node {
                    name: format!("mfoot{li}_claw_{k}"),
                    parent: Some(foot),
                    local: Mat4::from_translation(tip_off),
                    translation: tip_off,
                    rotation: Quat::IDENTITY,
                    scale: Vec3::ONE,
                });
                rig.order.push(claw_idx);
                toe_claws[li].push(claw_idx);
            }
        }
    }
    let rest_w = rig.world(&rig.rest_pose());
    rig.skinned = true;
    rig.bindings = (0..rig.nodes.len())
        .map(|ni| (ni, rest_w[ni].inverse()))
        .collect();
    let mut vertices = Vec::new();
    for li in 0..2 {
        let foot_mat = Mat3::from_mat4(rest_w[ids.legs[li][2]]);
        let local_up_w = (foot_mat * Vec3::Y).normalize_or(Vec3::Y);
        for &cj in &toe_claws[li] {
            let pal_id = (cj + 1) as u16;
            let tip_rest = rest_w[cj].w_axis.truncate();
            for dy in [-0.015f32, 0.018f32] {
                let p_rest = tip_rest + local_up_w * dy;
                vertices.push(crate::mesh::Vertex {
                    position: p_rest.to_array(),
                    normal: [0.0, 1.0, 0.0],
                    uv: [0.0, 0.0],
                    uv1: [0.0, 0.0],
                    tangent: [1.0, 0.0, 0.0, 1.0],
                    joints: [pal_id, 0, 0, 0],
                    weights: [1.0, 0.0, 0.0, 0.0],
                });
            }
        }
    }
    rig.normalize = Mat4::IDENTITY;
    rig.denormalize = Mat4::IDENTITY;
    let mesh = crate::mesh::Mesh {
        rig: Some(rig.clone()),
        parts: vec![crate::mesh::Part {
            weather_masks: None,
            vertices,
            indices: vec![],
            material: crate::mesh::Material::default(),
        }],
        bounds: [[-1.0, -1.0, -1.0], [1.0, 1.0, 1.0]],
        ..Default::default()
    };

    let map = auto_map(&rig, "mirrored_hanging_winged").unwrap();
    let cfg = PerchActConfig::default();
    let limits = PerchActLintLimits::default();
    let info =
        PerchRigInfo::analyze_with_mesh(&rig, Some(&mesh), map.resolve(&rig).unwrap(), &cfg)
            .unwrap();
    let feet_center = (info.stance[0] + info.stance[1]) * 0.5;
    let deck_ref = Vec3::new(
        feet_center.x,
        info.ground_y - info.sole_pad_rig,
        feet_center.z,
    );
    let contact = measure_foot_mesh_contact(
        &rig,
        &mesh,
        &info,
        &info.settled_pose,
        Mat4::from_translation(-deck_ref),
    );
    for (li, c) in contact.iter().enumerate() {
        assert!(
            c.gap_m < 0.015
                && c.penetration_m < 0.015
                && c.toe_spread_m < 0.02
                && c.front_toe_forward_dot > 0.5,
            "mirrored hanging foot {li} failed contact check: gap={:.4} pen={:.4} spread={:.4} fwd={:.3} toes={:?}",
            c.gap_m,
            c.penetration_m,
            c.toe_spread_m,
            c.front_toe_forward_dot,
            c.toe_min_y_m
        );
    }
    for act in PerchActKind::ALL {
        let clip = bake_perch_act_with_mesh(
            &rig,
            Some(&mesh),
            map.resolve(&rig).unwrap(),
            act,
            "mirrored_hanging_winged",
            "synthetic.json",
            &cfg,
        )
        .unwrap();
        let (rep, _) = lint_perch_act_with_mesh(
            &rig,
            Some(&mesh),
            map.resolve(&rig).unwrap(),
            &clip,
            4.0,
            &cfg,
            &limits,
        )
        .unwrap();
        assert!(
            rep.pass,
            "act {:?} failed on mirrored+115deg hanging rig: {:?} (knee=[{:.1},{:.1}], surf_err={:.4}, spd={:.4})",
            act,
            rep.failures,
            rep.min_knee_angle_deg,
            rep.max_knee_angle_deg,
            rep.worst_foot_surface_err_m,
            rep.worst_planted_foot_speed_m_s
        );
    }
}

#[test]
fn toe_conform_inline_solves_cross_weighted_high_toe_with_root_and_claw() {
    // Reproduce root-cause-r5's exact failure mode: a 4-toed foot where toe 3 is elevated high
    // enough that bending the claw alone cannot reach the deck (requires inline root + claw
    // bend), AND an already-planted neighbour vertex carries small cross-toe bleed weight
    // (0.01) onto toe 3's root and claw. Foot orientation and hip/knee must stay unchanged.
    let (mut rig, ids) = winged();
    let foot_specs = [
        // 2-segment toes: (root_offset_from_foot, claw_offset_from_root, claw_tip_y_offset)
        (Vec3::new(0.04, -0.02, 0.05), Vec3::new(0.01, -0.02, 0.04), -0.012f32),
        (Vec3::new(0.00, -0.02, 0.06), Vec3::new(0.00, -0.02, 0.05), -0.012f32), // longest (IK toe)
        (Vec3::new(-0.04, -0.02, 0.05), Vec3::new(-0.01, -0.02, 0.04), -0.012f32),
        // Toe 3 raised high on the right foot (+0.075 above the other toes' plane) so claw
        // alone (45 deg on 0.025 tip lever => ~0.018 drop) cannot reach deck without root bend.
        (Vec3::new(-0.02, 0.018, -0.045), Vec3::new(0.00, 0.017, -0.035), -0.012f32),
    ];
    let mut toe_chains: [Vec<(usize, usize)>; 2] = [Vec::new(), Vec::new()];
    for (li, leg) in ids.legs.iter().enumerate() {
        let foot = leg[2];
        let sx = if li == 0 { 1.0 } else { -1.0 };
        for (k, &(r_off, c_off, _)) in foot_specs.iter().enumerate() {
            let r_off = if li == 0 && k == 3 {
                Vec3::new(r_off.x * sx, -0.02, r_off.z)
            } else {
                Vec3::new(r_off.x * sx, r_off.y, r_off.z)
            };
            let c_off = if li == 0 && k == 3 {
                Vec3::new(c_off.x * sx, -0.02, c_off.z)
            } else {
                Vec3::new(c_off.x * sx, c_off.y, c_off.z)
            };
            let rj = rig.nodes.len();
            rig.nodes.push(crate::animation::Node {
                name: format!("cw_f{li}_toe{k}_root"),
                parent: Some(foot),
                local: Mat4::from_translation(r_off),
                translation: r_off,
                rotation: Quat::IDENTITY,
                scale: Vec3::ONE,
            });
            rig.order.push(rj);
            let cj = rig.nodes.len();
            rig.nodes.push(crate::animation::Node {
                name: format!("cw_f{li}_toe{k}_claw"),
                parent: Some(rj),
                local: Mat4::from_translation(c_off),
                translation: c_off,
                rotation: Quat::IDENTITY,
                scale: Vec3::ONE,
            });
            rig.order.push(cj);
            toe_chains[li].push((rj, cj));
        }
    }
    let rest_w = rig.world(&rig.rest_pose());
    rig.skinned = true;
    rig.bindings = (0..rig.nodes.len())
        .map(|ni| (ni, rest_w[ni].inverse()))
        .collect();

    let mut vertices = Vec::new();
    for li in 0..2 {
        // Add a heel pad vertex weighted to the foot node at the coplanar toe deck level so
        // `search_sole_normal` keeps the foot sole level rather than tilting back onto toe 3.
        let foot_node = ids.legs[li][2];
        let foot_pal = (foot_node + 1) as u16;
        let foot_pos = rest_w[foot_node].w_axis.truncate();
        for off in [
            Vec3::new(0.03, -0.052, -0.03),
            Vec3::new(-0.03, -0.052, -0.03),
            Vec3::new(0.0, 0.02, 0.0),
        ] {
            vertices.push(crate::mesh::Vertex {
                position: (foot_pos + off).to_array(),
                normal: [0.0, 1.0, 0.0],
                uv: [0.0, 0.0],
                uv1: [0.0, 0.0],
                tangent: [1.0, 0.0, 0.0, 1.0],
                joints: [foot_pal, 0, 0, 0],
                weights: [1.0, 0.0, 0.0, 0.0],
            });
        }
        let toe2_claw_pal = (toe_chains[li][2].1 + 1) as u16;
        let toe3_root_pal = (toe_chains[li][3].0 + 1) as u16;
        let toe3_claw_pal = (toe_chains[li][3].1 + 1) as u16;
        for (k, &(rj, cj)) in toe_chains[li].iter().enumerate() {
            let r_pal = (rj + 1) as u16;
            let c_pal = (cj + 1) as u16;
            let r_pos = rest_w[rj].w_axis.truncate();
            let c_pos = rest_w[cj].w_axis.truncate();
            let tip_dy = foot_specs[k].2;
            // Toe root pad + knuckle vertices dominated by r_pal.
            for dy in [-0.010f32, 0.012f32] {
                vertices.push(crate::mesh::Vertex {
                    position: (r_pos + Vec3::Y * dy).to_array(),
                    normal: [0.0, 1.0, 0.0],
                    uv: [0.0, 0.0],
                    uv1: [0.0, 0.0],
                    tangent: [1.0, 0.0, 0.0, 1.0],
                    joints: [r_pal, 0, 0, 0],
                    weights: [1.0, 0.0, 0.0, 0.0],
                });
            }
            // Claw tip + dorsal vertices dominated by c_pal (with 0.01 bleed on toe 2 for toe 3).
            let tip_dir = (c_pos - r_pos).normalize_or(Vec3::Z);
            for off in [Vec3::Y * tip_dy + tip_dir * 0.025, Vec3::Y * 0.014] {
                let (j_arr, w_arr) = if li == 1 && k == 3 {
                    ([c_pal, r_pal, toe2_claw_pal, 0], [0.85, 0.14, 0.01, 0.0])
                } else if li == 1 && k == 2 {
                    // Already-planted neighbour vertex with 0.01 bleed from toe 3!
                    ([c_pal, toe3_root_pal, toe3_claw_pal, 0], [0.98, 0.01, 0.01, 0.0])
                } else {
                    ([c_pal, 0, 0, 0], [1.0, 0.0, 0.0, 0.0])
                };
                vertices.push(crate::mesh::Vertex {
                    position: (c_pos + off).to_array(),
                    normal: [0.0, 1.0, 0.0],
                    uv: [0.0, 0.0],
                    uv1: [0.0, 0.0],
                    tangent: [1.0, 0.0, 0.0, 1.0],
                    joints: j_arr,
                    weights: w_arr,
                });
            }
        }
    }
    rig.normalize = Mat4::IDENTITY;
    rig.denormalize = Mat4::IDENTITY;
    let mesh = crate::mesh::Mesh {
        rig: Some(rig.clone()),
        parts: vec![crate::mesh::Part {
            weather_masks: None,
            vertices,
            indices: vec![],
            material: crate::mesh::Material::default(),
        }],
        bounds: [[-1.0, -1.0, -1.0], [1.0, 1.0, 1.0]],
        ..Default::default()
    };

    let map = auto_map(&rig, "cross_weighted_toes").unwrap();
    let cfg = PerchActConfig::default();
    let info =
        PerchRigInfo::analyze_with_mesh(&rig, Some(&mesh), map.resolve(&rig).unwrap(), &cfg)
            .unwrap();

    // Foot orientation must still match frozen planted_basis, and right foot toe spread must
    // collapse well below 0.01 despite the 0.01 cross-toe bleed weight.
    let feet_center = (info.stance[0] + info.stance[1]) * 0.5;
    let deck_ref = Vec3::new(
        feet_center.x,
        info.ground_y - info.sole_pad_rig,
        feet_center.z,
    );
    let contact = measure_foot_mesh_contact(
        &rig,
        &mesh,
        &info,
        &info.settled_pose,
        Mat4::from_translation(-deck_ref),
    );
    let right = &contact[1];
    assert!(
        right.toe_spread_m < 0.01,
        "inline root+claw conform must lower cross-weighted high toe onto deck: spread={:.4} toes={:?}",
        right.toe_spread_m,
        right.toe_min_y_m
    );
    assert!(
        right.penetration_m < 0.002,
        "inline conform must not push foot through deck: pen={:.4}",
        right.penetration_m
    );
    let non_ik_roots = [toe_chains[1][0].0, toe_chains[1][2].0, toe_chains[1][3].0];
    assert!(
        info.toe_conform[1]
            .iter()
            .any(|&(j, _)| non_ik_roots.contains(&j)),
        "expected at least one right-foot toe root joint to be conformed inline: {:?}",
        info.toe_conform[1]
    );

    // Direct fixed-foot-orientation check on toe 3: drop the deck below claw-only reach so
    // root + claw must be solved inline while ignoring the 0.01 cross-weighted neighbour.
    let right_foot = ids.legs[1][2];
    let (rj3, cj3) = toe_chains[1][3];
    let r3_pal = (rj3 + 1) as u16;
    let c3_pal = (cj3 + 1) as u16;
    let foot_pal = (right_foot + 1) as u16;
    let other_pals: Vec<u16> = [0, 1, 2]
        .into_iter()
        .flat_map(|k| [(toe_chains[1][k].0 + 1) as u16, (toe_chains[1][k].1 + 1) as u16])
        .collect();
    let all_verts: Vec<&crate::mesh::Vertex> =
        mesh.parts.iter().flat_map(|p| p.vertices.iter()).collect();
    let dom3 = toe_dominated_verts(&all_verts, &[r3_pal, c3_pal], &other_pals, Some(foot_pal));
    let rest_pose = rig.rest_pose();
    let h0 = lowest_above_deck(&rig, &rest_pose, &dom3, Vec3::Y, 0.0);
    // 0.025 below h0 exceeds claw-only reach (~0.010) while remaining inside 45 deg root+claw reach.
    let deck_target = h0 - 0.025;
    let claw_only = conform_toe_inline(
        &rig,
        &rest_pose,
        right_foot,
        &[rj3, cj3],
        false,
        &dom3,
        &[],
        Vec3::Y,
        Vec3::X,
        deck_target,
        1e-4,
        2e-4,
    );
    let mut p_claw = rest_pose.clone();
    for (j, ax, a) in claw_only {
        let w_cur = rig.world(&p_claw);
        rotate_world(&mut p_claw, &w_cur[j], j, Quat::from_axis_angle(ax, a));
    }
    let gap_claw = lowest_above_deck(&rig, &p_claw, &dom3, Vec3::Y, deck_target);
    assert!(
        gap_claw > 0.008,
        "fixture must exceed claw-only reach, got residual gap {gap_claw:.4}"
    );
    let inline_ops = conform_toe_inline(
        &rig,
        &rest_pose,
        right_foot,
        &[rj3, cj3],
        true,
        &dom3,
        &[],
        Vec3::Y,
        Vec3::X,
        deck_target,
        1e-4,
        2e-4,
    );
    assert!(
        inline_ops.iter().any(|&(j, _, _)| j == rj3),
        "inline solve must rotate toe root joint: {inline_ops:?}"
    );
    let mut p_inline = rest_pose.clone();
    for (j, ax, a) in inline_ops {
        let w_cur = rig.world(&p_inline);
        rotate_world(&mut p_inline, &w_cur[j], j, Quat::from_axis_angle(ax, a));
    }
    let gap_inline = lowest_above_deck(&rig, &p_inline, &dom3, Vec3::Y, deck_target);
    assert!(
        gap_inline >= -1e-4 && gap_inline < 0.002,
        "inline root+claw solve must land on deck without penetration, got {gap_inline:.5}"
    );
}

#[test]
fn level_planted_feet_traced_reports_all_phases_and_matches_untraced() {
    let (rig, _ids) = winged();
    let map = auto_map(&rig, "traced_winged").unwrap();
    let cfg = PerchActConfig::default();
    let info = PerchRigInfo::analyze(&rig, map.resolve(&rig).unwrap(), &cfg).unwrap();

    let mut p_plain = info.settled_pose.clone();
    let mut p_traced = info.settled_pose.clone();
    // Perturb pelvis slightly to mimic a blended clip-fade transition.
    p_plain.0[info.body_node].t += Vec3::new(0.01, 0.02, -0.01);
    p_traced.0[info.body_node].t += Vec3::new(0.01, 0.02, -0.01);

    info.level_planted_feet(&rig, &mut p_plain, &[true, true], &[1.0, 1.0]);
    let traces = info.level_planted_feet_traced(&rig, &mut p_traced, &[true, true], &[1.0, 1.0]);

    assert_eq!(p_plain, p_traced, "traced and untraced locks must produce identical poses");
    assert_eq!(traces.len(), info.ik_legs.len());
    for tr in &traces {
        assert!(tr.planted && !tr.ik_refused);
        assert!(
            tr.ik_residual_rig < 1e-4,
            "expected sub-1e-4 IK residual, got {}",
            tr.ik_residual_rig
        );
        assert!(
            tr.claw_error_after_reset_rig < 1e-4,
            "expected sub-1e-4 claw error after reset, got {}",
            tr.claw_error_after_reset_rig
        );
        assert!(
            tr.claw_error_after_toe_conform_rig < 1e-4,
            "expected sub-1e-4 claw error after toe conform, got {}",
            tr.claw_error_after_toe_conform_rig
        );
    }
}

#[test]
fn solve_two_bone_ik_preserves_hinge_plane_without_knee_twist() {
    let (rig, ids) = winged();
    let chain = [ids.legs[0][0], ids.legs[0][1], ids.legs[0][2]];
    let [a, b, c] = chain;
    let base = rig.rest_pose();
    let w0 = rig.world(&base);
    let u0 = (w0[b].w_axis.truncate() - w0[a].w_axis.truncate()).normalize();
    let v0 = (w0[c].w_axis.truncate() - w0[b].w_axis.truncate()).normalize();
    let n0 = u0.cross(v0).normalize();
    // Target lifted forward and laterally with a tilted pole to force a large bend-plane swing.
    let target = w0[a].w_axis.truncate() + Vec3::new(0.28, -0.32, 0.14);
    let pole = Some((Vec3::new(0.6, 0.5, 0.6).normalize(), 1.0));

    let mut p_ref = base.clone();
    assert!(crate::two_bone_ik::solve(&rig, &mut p_ref, chain, target, pole, 1.0));
    let w_ref = rig.world(&p_ref);

    let mut p_hinge = base.clone();
    assert!(solve_two_bone_ik(&rig, &mut p_hinge, chain, target, Vec3::Z, pole));
    let w_hinge = rig.world(&p_hinge);

    // Joint positions must match `two_bone_ik::solve` to sub-1e-5.
    for j in chain {
        let err = w_hinge[j].w_axis.truncate().distance(w_ref[j].w_axis.truncate());
        assert!(err < 1e-5, "joint {j} position mismatch vs two_bone_ik::solve: {err}");
    }

    // Mid joint delta in world space must be a pure rotation about `n0` (zero axial twist).
    let dq_local = base.0[b].r.inverse() * p_hinge.0[b].r;
    let (axis_local, angle) = dq_local.to_axis_angle();
    if angle > 1e-4 {
        let b_world = orthonormal(Mat3::from_mat4(w0[b]));
        let axis_world = (b_world * axis_local).normalize();
        assert!(
            axis_world.dot(n0).abs() > 0.9999,
            "knee delta must stay on hinge normal n0={n0:?}, got axis={axis_world:?} angle={angle}"
        );
    }
}

#[test]
fn profile_scratch_r7_bakes_passes_lints_and_keeps_profile_and_wing_clear() {
    let mut j: Vec<(Option<usize>, Vec3)> = Vec::new();
    let mut add = |p: Option<usize>, v: [f32; 3]| {
        j.push((p, Vec3::from(v)));
        j.len() - 1
    };
    let root = add(None, [0.0, 0.0, 0.0]);
    let pelvis = add(Some(root), [0.0, 2.0, 0.0]);
    let chest = add(Some(pelvis), [0.0, 2.15, 0.85]);
    let n0 = add(Some(chest), [0.0, 2.35, 1.25]);
    let n1 = add(Some(n0), [0.0, 2.55, 1.65]);
    let n2 = add(Some(n1), [0.0, 2.75, 2.05]);
    let n3 = add(Some(n2), [0.0, 2.95, 2.45]);
    let head = add(Some(n3), [0.0, 3.05, 2.85]);
    let _snout = add(Some(head), [0.0, 3.05, 3.50]);
    let sl = add(Some(chest), [0.45, 2.25, 0.80]);
    let el = add(Some(sl), [1.80, 2.35, 0.65]);
    let wl = add(Some(el), [3.40, 2.45, 0.50]);
    for (a, b) in [
        ([4.6, 2.45, 0.8], [6.4, 2.45, 1.1]),
        ([4.4, 2.45, 0.0], [5.8, 2.45, -0.6]),
    ] {
        let f = add(Some(wl), a);
        add(Some(f), b);
    }
    let sr = add(Some(chest), [-0.45, 2.25, 0.80]);
    let er = add(Some(sr), [-1.80, 2.35, 0.65]);
    let wr = add(Some(er), [-3.40, 2.45, 0.50]);
    for (a, b) in [
        ([-4.6, 2.45, 0.8], [-6.4, 2.45, 1.1]),
        ([-4.4, 2.45, 0.0], [-5.8, 2.45, -0.6]),
    ] {
        let f = add(Some(wr), a);
        add(Some(f), b);
    }
    for x in [0.60f32, -0.60] {
        let a = add(Some(pelvis), [x, 1.90, -0.05]);
        let b = add(Some(a), [x * 1.05, 1.05, -0.55]);
        let _c = add(Some(b), [x * 1.02, 0.05, -0.25]);
    }
    let mut prev = pelvis;
    for k in 0..8 {
        prev = add(
            Some(prev),
            [0.0, 1.95 - 0.08 * k as f32, -0.55 - 0.55 * k as f32],
        );
    }
    let rig = from_joints(&j);
    let map = auto_map(&rig, "wyvern_prop_r7").unwrap();
    let cfg = PerchActConfig::profile_scratch_r7();
    let limits = PerchActLintLimits::default();
    let clip = bake_perch_act(
        &rig,
        map.resolve(&rig).unwrap(),
        PerchActKind::HeadScratch,
        "wyvern_prop_r7",
        "w.json",
        &cfg,
    )
    .unwrap();
    let (rep, samples) =
        lint_perch_act(&rig, map.resolve(&rig).unwrap(), &clip, 1.0, &cfg, &limits).unwrap();
    assert!(
        rep.pass,
        "profile_scratch_r7 failed lints: {:?}\n{:#?}",
        rep.failures, rep
    );
    let sm = rep.head_scratch.as_ref().unwrap();
    assert_eq!(sm.effector, "HindFootLeft");
    assert_eq!(sm.stroke_count, 3);
    assert!(
        (2.0..=2.5).contains(&sm.stroke_hz_measured),
        "stroke hz {:.2} outside 2.0..=2.5",
        sm.stroke_hz_measured
    );
    assert!(clip.duration_s <= 4.10, "clip duration {:.2} > 4.10 s", clip.duration_s);
    // Verify head stays in profile (modest yaw, not curled 95+ deg back).
    let mid_yaw = samples
        .iter()
        .filter(|s| s.claw_contact)
        .map(|s| s.head_yaw_deg)
        .sum::<f32>()
        / samples.iter().filter(|s| s.claw_contact).count().max(1) as f32;
    assert!(
        mid_yaw > 10.0 && mid_yaw < 78.0,
        "expected profile head yaw 10..78 deg, got {mid_yaw:.1}"
    );
}
