//! Cheap distance LODs for imported meshes (moved to `agf-wb-kit::lod`, re-exported here).
pub use agf_wb_kit::lod::*;

#[cfg(test)]
mod tests {
    use agf_wb_kit::lod::*;
    use agf_core::mesh::{Material, Mesh, Part, Vertex};
    use glam::Vec3;

    /// A UV sphere in the unit cube, `n` x `n` segments, bounds 2 m.
    fn sphere(n: u32) -> Mesh {
        let mut vertices = Vec::new();
        let mut indices = Vec::new();
        for i in 0..=n {
            let th = std::f32::consts::PI * i as f32 / n as f32;
            for j in 0..=n {
                let ph = std::f32::consts::TAU * j as f32 / n as f32;
                let d = Vec3::new(th.sin() * ph.cos(), th.cos(), th.sin() * ph.sin());
                vertices.push(Vertex {
                    position: (d * 0.5 + 0.5).to_array(),
                    normal: d.to_array(),
                    uv: [j as f32 / n as f32, i as f32 / n as f32],
                    tangent: [1., 0., 0., 1.],
                    uv1: [0.; 2],
                    joints: [0; 4],
                    weights: [1., 0., 0., 0.],
                });
            }
        }
        for i in 0..n {
            for j in 0..n {
                let a = i * (n + 1) + j;
                let b = a + n + 1;
                indices.extend_from_slice(&[a, b, a + 1, a + 1, b, b + 1]);
            }
        }
        Mesh {
            rig: None,
            parts: vec![Part { weather_masks: None, vertices, indices, material: Material::default() }],
            bounds: [[-1.; 3], [1.; 3]],
            ..Default::default()
        }
    }

    #[test]
    fn skinned_lods_keep_rig_joint_indices_and_weights() {
        let mut m = sphere(96);
        // Two bones split at the equator, blended across a band.
        for v in &mut m.parts[0].vertices {
            let y = v.position[1];
            let w = ((y - 0.45) / 0.1).clamp(0.0, 1.0);
            v.joints = [1, 2, 0, 0];
            v.weights = [1.0 - w, w, 0.0, 0.0];
        }
        let (rig, _) = agf_core::synthetic_rig::winged();
        m.rig = Some(rig);
        let originals: Vec<_> = m.parts[0].vertices.iter().map(|v| (v.position.map(f32::to_bits), v.joints, v.weights)).collect();
        let lods = chain(m);
        assert_eq!(lods.len(), 3);
        for l in &lods {
            assert!(l.rig.is_some());
            for v in &l.parts[0].vertices {
                // Every kept vertex is an original vertex with its own skin data.
                let o = originals.iter().find(|o| o.0 == v.position.map(f32::to_bits)).expect("original vertex");
                assert_eq!((o.1, o.2), (v.joints, v.weights));
                assert!((v.weights.iter().sum::<f32>() - 1.0).abs() < 1e-5);
            }
            // No cluster fused vertices of different dominant bones: both bones survive.
            let dom = |v: &agf_core::mesh::Vertex| if v.weights[0] >= v.weights[1] { 1 } else { 2 };
            assert!(l.parts[0].vertices.iter().any(|v| dom(v) == 1) && l.parts[0].vertices.iter().any(|v| dom(v) == 2));
        }
    }

    #[test]
    fn attachments_survive_the_lod_switch() {
        use agf_core::attach::{Frame, SocketDesc};
        let mut m = sphere(96);
        let (rig, ids) = agf_core::synthetic_rig::winged();
        m.rig = Some(rig);
        let mut sockets = std::collections::BTreeMap::new();
        sockets.insert("grip".to_string(), SocketDesc { bone: "j10".into(), offset: Frame { translation: [0.05, 0.0, 0.0], ..Default::default() } });
        let lods = chain(m);
        assert_eq!(lods.len(), 3);
        let at = |l: &Mesh| {
            let rig = l.rig.as_ref().unwrap();
            let s = agf_core::attach::resolve(rig, &sockets, "grip").unwrap();
            let w = rig.world(&rig.pose(None, 0.3));
            agf_core::attach::bone_frame(&w, s.bone) * s.offset
        };
        let base = at(&lods[0]);
        assert_eq!(agf_core::attach::resolve(lods[0].rig.as_ref().unwrap(), &sockets, "grip").unwrap().bone, ids.wing_l[2]);
        for l in &lods[1..] {
            assert!(at(l).abs_diff_eq(base, 1e-6));
        }
    }

}
