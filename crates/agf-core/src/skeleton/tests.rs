use super::*;
use crate::synthetic_rig::winged;

#[test]
fn auto_mapper_finds_roles_on_a_synthetic_winged_skeleton() {
    let (rig, ids) = winged();
    let m = auto_map(&rig, "synthetic").unwrap();
    let n = |i: usize| format!("j{i}");
    assert_eq!(m.kind, "winged");
    assert!((Vec3::from(m.forward) - Vec3::Z).length() < 1e-3, "{:?}", m.forward);
    assert_eq!(m.pelvis, n(ids.pelvis));
    assert_eq!(m.head.as_deref(), Some(n(ids.head).as_str()));
    assert_eq!(m.neck.len(), 2);
    let wl = m.wing_l.as_ref().unwrap();
    let wr = m.wing_r.as_ref().unwrap();
    assert_eq!(wl.arm, ids.wing_l.map(n).to_vec());
    assert_eq!(wr.arm, ids.wing_r.map(n).to_vec());
    // Asymmetric: three fingers on the left, two on the right; each chain ends at a tip.
    assert_eq!(wl.fingers.len(), 3);
    assert_eq!(wr.fingers.len(), 2);
    for (f, t) in wl.fingers.iter().zip(&ids.tips_l) {
        assert_eq!(f.last().unwrap(), &n(*t));
    }
    assert_eq!(m.tail, ids.tail.iter().map(|i| n(*i)).collect::<Vec<_>>());
    assert_eq!(m.leg_l, ids.legs[0].iter().map(|i| n(*i)).collect::<Vec<_>>());
    assert_eq!(m.leg_r, ids.legs[1].iter().map(|i| n(*i)).collect::<Vec<_>>());
    assert!(!m.reviewed);
    // Round trip through JSON and resolve.
    let back = SkeletonMap::from_json(&serde_json::to_vec(&m).unwrap()).unwrap();
    assert_eq!(back, m);
    let r = back.resolve(&rig).unwrap();
    assert_eq!(r.wings[0].as_ref().unwrap().1.len(), 3);
    assert_eq!(r.tail, ids.tail);
}

#[test]
fn mapping_does_not_depend_on_joint_names_and_detects_a_biped() {
    let (mut rig, _) = winged();
    // Renaming every joint changes nothing but the names in the map.
    for (i, n) in rig.nodes.iter_mut().enumerate() {
        n.name = format!("bone_{}", 1000 - i);
    }
    let m = auto_map(&rig, "renamed").unwrap();
    assert_eq!(m.kind, "winged");
    assert_eq!(m.tail.len(), 6);

    // Upright biped: hips, spine up to the head, arms with hands, legs down, toes forward (+Z).
    let mut j: Vec<(Option<usize>, Vec3)> = Vec::new();
    let mut add = |p: Option<usize>, v: [f32; 3]| {
        j.push((p, Vec3::from(v)));
        j.len() - 1
    };
    let hips = add(None, [0.0, 1.0, 0.0]);
    let s = add(Some(hips), [0.0, 1.2, 0.0]);
    let chest = add(Some(s), [0.0, 1.4, 0.0]);
    let neck = add(Some(chest), [0.0, 1.55, 0.0]);
    let head = add(Some(neck), [0.0, 1.65, 0.0]);
    add(Some(head), [0.0, 1.8, 0.0]);
    for x in [0.2f32, -0.2] {
        let sh = add(Some(chest), [x, 1.45, 0.0]);
        let ua = add(Some(sh), [x * 2.0, 1.45, 0.0]);
        let la = add(Some(ua), [x * 3.0, 1.45, 0.0]);
        let hand = add(Some(la), [x * 4.0, 1.45, 0.0]);
        for k in 0..3 {
            let f = add(Some(hand), [x * 4.3, 1.45, 0.03 * k as f32]);
            add(Some(f), [x * 4.5, 1.45, 0.03 * k as f32]);
        }
        let ul = add(Some(hips), [x * 0.5, 0.95, 0.0]);
        let ll = add(Some(ul), [x * 0.5, 0.5, 0.0]);
        let foot = add(Some(ll), [x * 0.5, 0.08, 0.0]);
        add(Some(foot), [x * 0.5, 0.02, 0.15]);
    }
    let rig = crate::synthetic_rig::from_joints(&j);
    let m = auto_map(&rig, "biped").unwrap();
    assert_eq!(m.kind, "humanoid");
    assert!((Vec3::from(m.forward) - Vec3::Z).length() < 1e-3, "{:?}", m.forward);
    assert_eq!(m.arm_l.as_ref().unwrap().fingers.len(), 3);
    // left = up x forward = +X.
    assert_eq!(m.arm_l.as_ref().unwrap().arm[0], format!("j{}", 6));
    assert_eq!(m.leg_l.len(), 4);
    assert!(m.tail.is_empty());
    assert_eq!(m.head.as_deref(), Some(format!("j{head}").as_str()));
}

#[test]
fn resolve_rejects_unknown_joints() {
    let (rig, _) = winged();
    let mut m = auto_map(&rig, "x").unwrap();
    m.tail.push("nope".into());
    assert!(m.resolve(&rig).is_err());
}
