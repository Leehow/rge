//! Synthetic skeletons for tests and examples (generic joint names `j<n>`, identity rest
//! rotations, skinned with `inverse_bind = world^-1`).
use crate::animation::{Node, Rig};
use glam::{Mat4, Quat, Vec3};

/// Build a rig from `(parent, world position)` joints in parent-first order.
pub fn from_joints(joints: &[(Option<usize>, Vec3)]) -> Rig {
    let nodes: Vec<Node> = joints
        .iter()
        .enumerate()
        .map(|(i, (parent, p))| {
            let t = parent.map_or(*p, |q| *p - joints[q].1);
            Node {
                name: format!("j{i}"),
                parent: *parent,
                local: Mat4::from_translation(t),
                translation: t,
                rotation: Quat::IDENTITY,
                scale: Vec3::ONE,
            }
        })
        .collect();
    Rig {
        skinned: true,
        bindings: joints.iter().enumerate().map(|(i, (_, p))| (i, Mat4::from_translation(-*p))).collect(),
        order: (0..nodes.len()).collect(),
        nodes,
        clips: Vec::new(),
        normalize: Mat4::IDENTITY,
        denormalize: Mat4::IDENTITY,
        driver: None,
        soft: None,
    }
}

/// Named indices of [`winged`].
pub struct WingedIds {
    pub pelvis: usize,
    pub head: usize,
    pub wing_l: [usize; 3],
    pub wing_r: [usize; 3],
    /// Finger tips (left wing has three fingers, right wing two: the wings are asymmetric).
    pub tips_l: Vec<usize>,
    pub tips_r: Vec<usize>,
    pub tail: Vec<usize>,
    pub legs: [Vec<usize>; 2],
}

/// A small winged creature facing +Z (left = +X): spine, neck and head, asymmetric wings with
/// finger chains, two hind legs and a six-joint tail.
pub fn winged() -> (Rig, WingedIds) {
    let mut j: Vec<(Option<usize>, Vec3)> = Vec::new();
    let mut add = |parent: Option<usize>, p: [f32; 3]| {
        j.push((parent, Vec3::from(p)));
        j.len() - 1
    };
    let root = add(None, [0.0, 1.0, 0.0]);
    let pelvis = add(Some(root), [0.0, 1.0, 0.02]);
    let s1 = add(Some(pelvis), [0.0, 1.0, 0.3]);
    let chest = add(Some(s1), [0.0, 1.0, 0.6]);
    let n0 = add(Some(chest), [0.0, 1.1, 0.8]);
    let n1 = add(Some(n0), [0.0, 1.2, 1.0]);
    let head = add(Some(n1), [0.0, 1.25, 1.2]);
    let _head_end = add(Some(head), [0.0, 1.25, 1.35]);
    let sl = add(Some(chest), [0.15, 1.05, 0.6]);
    let el = add(Some(sl), [0.6, 1.05, 0.55]);
    let wl = add(Some(el), [1.1, 1.05, 0.5]);
    let mut tips_l = Vec::new();
    for (a, b) in [([1.3, 1.05, 0.6], [1.8, 1.05, 0.7]), ([1.35, 1.05, 0.4], [1.9, 1.05, 0.2]), ([1.2, 1.05, 0.3], [1.5, 1.05, 0.0])] {
        let f = add(Some(wl), a);
        tips_l.push(add(Some(f), b));
    }
    let sr = add(Some(chest), [-0.15, 1.05, 0.62]);
    let er = add(Some(sr), [-0.62, 1.05, 0.55]);
    let wr = add(Some(er), [-1.15, 1.05, 0.48]);
    let mut tips_r = Vec::new();
    for (a, b) in [([-1.35, 1.05, 0.55], [-1.95, 1.05, 0.5]), ([-1.3, 1.05, 0.3], [-1.7, 1.05, 0.0])] {
        let f = add(Some(wr), a);
        tips_r.push(add(Some(f), b));
    }
    let mut legs = [Vec::new(), Vec::new()];
    for (side, x) in [(0, 0.15f32), (1, -0.15)] {
        let a = add(Some(pelvis), [x, 0.95, -0.05]);
        let b = add(Some(a), [x * 1.2, 0.7, -0.2]);
        let c = add(Some(b), [x * 1.3, 0.5, -0.35]);
        legs[side] = vec![a, b, c];
    }
    let mut tail = Vec::new();
    let mut prev = pelvis;
    for k in 0..6 {
        prev = add(Some(prev), [0.0, 1.0, -0.3 - 0.2 * k as f32]);
        tail.push(prev);
    }
    let rig = from_joints(&j);
    (rig, WingedIds { pelvis, head, wing_l: [sl, el, wl], wing_r: [sr, er, wr], tips_l, tips_r, tail, legs })
}
