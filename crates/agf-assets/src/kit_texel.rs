//! Re-exported from `agf-wb-kit::kit_texel` (WBC kit slice).
pub use agf_wb_kit::kit_texel::*;

#[cfg(test)]
mod tests {
    use agf_wb_kit::kit_texel::*;
    use glam::Vec3;
    use crate::kit::{load_kit, shipped_kit_ids};
    use agf_wb_kit::kit::BuildingForm;
    use agf_wb_kit::kit_build::{Detail, assemble};
    use agf_wb_kit::kit_mesh::{Frame, KitMesh, UvXf};

    #[test]
    fn a_part_at_another_scale_than_its_role_fails_and_stone_has_no_end_grain() {
        let kit = load_kit("castle").unwrap();
        let unit = UvXf { end_scale: 1.0, ..Default::default() };
        // A wall-run block and a lintel of the same role (`mat:fieldstone_wall`).
        let build = |lintel_scale: f32| {
            let mut m = KitMesh::new(&kit);
            let wall = m.slot("ashlar", 0);
            m.chamfer_box(wall, &Frame::world(), Vec3::new(2.0, 1.0, 0.3), 0.0, unit);
            let lintel = m.slot("ashlar_dark", 0);
            let f = Frame { o: Vec3::new(0.0, 2.0, 0.0), ..Frame::world() };
            m.chamfer_box(lintel, &f, Vec3::new(0.6, 0.15, 0.3), 0.02, unit);
            let (mut mesh, slots) = m.finish();
            for (p, s) in mesh.parts.iter_mut().zip(&slots) {
                if s.material == "ashlar_dark" {
                    for v in &mut p.vertices {
                        v.uv = [v.uv[0] * lintel_scale, v.uv[1] * lintel_scale];
                    }
                }
            }
            lint(&kit, &mesh, &slots)
        };
        let ok = build(1.0);
        assert!(failures("castle", &ok).is_empty(), "{ok:?}");
        assert!(ok.iter().all(|e| (e.uv_per_m - 1.0).abs() < 0.05), "metre UVs measure 1 UV/m: {ok:?}");
        // The sheet v3 finding: stones at 0.34 of the wall run's density.
        let bad = build(0.34);
        let f = failures("castle", &bad);
        assert_eq!(f.len(), 1, "{bad:?}");
        assert!(f[0].contains("ashlar_dark"), "{f:?}");
        // Lintels and sills take their end-face scale from the material: none for stone.
        assert_eq!(KitMesh::new(&kit).end_grain("ashlar_dark"), 1.0);
        assert_eq!(load_kit("timber_village").unwrap().materials["timber"].end_grain_scale, Some(0.4));
    }

    #[test]
    fn every_shipped_kit_maps_its_library_parts_at_the_wall_density() {
        let mut bad = Vec::new();
        for id in shipped_kit_ids().unwrap() {
            let kit = load_kit(&id).unwrap();
            let (g, gs, _) = agf_wb_kit::kit_gallery::gallery(&kit, 1).unwrap();
            let ge = lint(&kit, &g, &gs);
            println!("{id} gallery: {}", serde_json::to_string(&ge).unwrap());
            bad.extend(failures(&format!("{id} (gallery)"), &ge));
            let (b, bs, r) = assemble(&kit, &BuildingForm::default(), &Default::default(), Detail::Full).unwrap();
            println!("{id} building: {}", serde_json::to_string(&r.texel).unwrap());
            assert_eq!(r.texel, lint(&kit, &b, &bs));
            bad.extend(failures(&id, &r.texel));
        }
        assert!(bad.is_empty(), "{bad:#?}");
    }
}
