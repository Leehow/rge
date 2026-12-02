//! Re-exported from `agf-wb-kit::kit_build` (WBC kit slice).
pub use agf_wb_kit::kit_build::*;

#[cfg(test)]
mod tests {
    use agf_wb_kit::kit_build::*;
    use agf_wb_kit::building_style::BuildingStyle;
    use crate::kit::{self, load_kit};
    use agf_wb_kit::kit::{BuildingForm, TowerForm, TowerRoof};
    use agf_wb_kit::kit_frame;
    use agf_core::mesh::Mesh;
    use anyhow::Result;

    fn style(seed: u32) -> BuildingStyle {
        BuildingStyle {
            sag_m: 0.12,
            lean_deg: 1.2,
            timber_jitter_m: 0.04,
            timber_count_scale: 1.2,
            overhang_m: 0.1,
            thatch_thickness_m: 0.1,
            thatch_edge_noise: 0.2,
            moss: 0.4,
            bevel_m: 0.01,
            seed,
            ..BuildingStyle::default()
        }
    }

    fn tris(m: &Mesh) -> usize {
        m.parts.iter().map(|p| p.indices.len() / 3).sum()
    }

    #[test]
    fn assembly_is_deterministic_and_seed_varies_it() -> Result<()> {
        let kit = load_kit("timber_village")?;
        let form = BuildingForm::default();
        let (a, _, ra) = assemble(&kit, &form, &style(7), Detail::Full)?;
        let (b, _, _) = assemble(&kit, &form, &style(7), Detail::Full)?;
        let (c, _, _) = assemble(&kit, &form, &style(8), Detail::Full)?;
        assert_eq!(a.bounds, b.bounds);
        let pos = |m: &Mesh| {
            m.parts
                .iter()
                .flat_map(|p| p.vertices.iter().map(|v| v.position))
                .collect::<Vec<_>>()
        };
        assert_eq!(pos(&a), pos(&b), "same seed, same mesh");
        assert_ne!(pos(&a), pos(&c), "another seed varies the building");
        assert!(
            ra.pieces["infill_panel"] > 10 && ra.pieces["opening"] >= 3,
            "{:?}",
            ra.pieces
        );
        Ok(())
    }

    #[test]
    fn openings_never_cross_members_and_infill_fills_the_frame() -> Result<()> {
        for id in ["timber_village", "thatched_cottage"] {
            let kit = load_kit(id)?;
            for seed in 0..12 {
                for over in [
                    BuildingForm::default(),
                    BuildingForm {
                        footprint_m: Some([7.5, 5.2]),
                        floors: Some(2),
                        jetty: Some(true),
                        ..Default::default()
                    },
                ] {
                    let (_, _, r) = assemble(&kit, &over, &style(seed), Detail::Full)?;
                    assert!(!r.walls.is_empty());
                    for (name, plan) in &r.walls {
                        if let Err(e) = kit_frame::checks::check_plan(plan) {
                            panic!("{id} seed {seed} {name}: {e}");
                        }
                    }
                }
            }
        }
        Ok(())
    }

    #[test]
    fn masonry_openings_are_holes_in_the_courses() -> Result<()> {
        let kit = load_kit("monastery")?;
        let (_, _, r) = assemble(&kit, &BuildingForm::default(), &style(3), Detail::Full)?;
        assert!(
            r.masonry_openings
                .iter()
                .map(|(_, o)| o.len())
                .sum::<usize>()
                >= 3,
            "{:?}",
            r.masonry_openings
        );
        assert!(r.pieces["ashlar_stone"] > 100, "{:?}", r.pieces);
        Ok(())
    }

    #[test]
    fn every_shipped_kit_assembles_with_lods() -> Result<()> {
        for id in kit::shipped_kit_ids()? {
            let kit = load_kit(&id)?;
            let b = build_lods(&kit, &BuildingForm::default(), &style(11))?;
            let t: Vec<usize> = b.lods.iter().map(|(m, _)| tris(m)).collect();
            assert!(b.lods.len() >= 2, "{id}");
            assert!(t[1] * 2 < t[0], "{id}: proxy must be much lighter {t:?}");
            if t.len() > 2 {
                assert!(t[2] <= t[1], "{id}: {t:?}");
            }
            for (m, s) in &b.lods {
                assert_eq!(m.parts.len(), s.len(), "{id}: slots parallel to parts");
                // Proxies keep the full building's extent (same placement swaps cleanly).
                for k in 0..3 {
                    assert!(
                        (m.bounds[0][k] - b.lods[0].0.bounds[0][k]).abs() < 0.6
                            && (m.bounds[1][k] - b.lods[0].0.bounds[1][k]).abs() < 0.6,
                        "{id} {:?} vs {:?}",
                        m.bounds,
                        b.lods[0].0.bounds
                    );
                }
            }
            assert!(t[0] < 600_000, "{id}: near-field triangle budget {t:?}");
        }
        Ok(())
    }

    #[test]
    fn castle_form_drives_towers_and_bailey() -> Result<()> {
        let kit = load_kit("castle")?;
        let over = BuildingForm {
            towers: Some(vec![TowerForm {
                at_m: [-6.0, 5.0],
                radius_m: 2.0,
                height_m: 12.0,
                roof: TowerRoof::Cone,
                cone_ratio: 2.0,
            }]),
            ..Default::default()
        };
        let (m, _, r) = assemble(&kit, &over, &style(1), Detail::Full)?;
        assert_eq!(r.pieces.get("tower"), Some(&1));
        assert!(r.pieces["crenellation"] > 20);
        // The tower reaches past the cone: top of the mesh above the tower height.
        assert!(m.bounds[1][1] > 12.0);
        assert!(
            m.bounds[0][0] < -7.9,
            "tower at x = -6 with r = 2 extends the bounds: {:?}",
            m.bounds
        );
        Ok(())
    }

    /// Trim sheet and cut-out cards are used from kit data when their materials are available,
    /// and fall back to built geometry otherwise; decal anchors follow the geometry.
    #[test]
    fn trim_cards_and_decal_anchors() -> Result<()> {
        let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(
            kit::kits_dir().join("timber_village.kit.json"),
        )?)?;
        v["materials"]["trim"] =
            serde_json::json!({"set": "generated_trim", "color": [0.2, 0.15, 0.1]});
        v["materials"]["door_card"] = serde_json::json!({"set": "generated_door", "color": [0.2, 0.15, 0.1], "alpha_cutoff": 0.5});
        v["trim"] = serde_json::json!({"material": "trim", "u_repeat_m": 1.5, "strips": [
            {"index": 0, "v": [0.0, 0.2], "tag": "carved_beam"}, {"index": 3, "v": [0.6, 0.75], "tag": "sill"}]});
        v["pieces"]["post"]["trim"] = "carved_beam".into();
        v["pieces"]["window"]["sill_trim"] = "sill".into();
        v["pieces"]["door"]["card"] = serde_json::json!({"material": "door_card", "mode": "alpha"});
        let kit = kit::parse_kit(&serde_json::to_vec(&v)?)?;
        let form = BuildingForm {
            floors: Some(1),
            ..Default::default()
        };
        let (m, slots, r) = assemble(&kit, &form, &style(4), Detail::Full)?;
        assert!(r.trim_used && r.cards == 1, "{} {}", r.trim_used, r.cards);
        let ti = slots
            .iter()
            .position(|s| s.material == "trim")
            .expect("trim slot");
        assert!(
            m.parts[ti]
                .vertices
                .iter()
                .all(|v| (-1e-4..=0.75 + 1e-4).contains(&v.uv[1]))
        );
        assert!(slots.iter().any(|s| s.material == "door_card"));
        assert_eq!(
            m.parts[slots
                .iter()
                .position(|s| s.material == "door_card")
                .unwrap()]
            .material
            .cutoff,
            0.5
        );
        // Without the images: built geometry, no trim slot.
        let opts = AssembleOptions {
            available: Some(
                kit.materials
                    .keys()
                    .filter(|k| *k != "trim" && *k != "door_card")
                    .cloned()
                    .collect(),
            ),
            ..Default::default()
        };
        let (_, slots2, r2) = assemble_with(&kit, &form, &style(4), Detail::Full, &opts)?;
        assert!(!r2.trim_used && r2.cards == 0 && !slots2.iter().any(|s| s.material == "trim"));
        // Anchors: four wall feet at the ground, one threshold on the front at the sill top,
        // two eave lines above the walls, junction lines on the panels.
        let a = &r.decal_anchors;
        assert_eq!(a.wall_base.len(), 4);
        assert!(
            a.wall_base.iter().all(|l| l.a[1].abs() < 0.2),
            "{:?}",
            a.wall_base
        );
        assert_eq!(a.thresholds.len(), 1);
        let t = a.thresholds[0];
        let f = resolve(&kit, &form)?;
        assert!(
            t.normal[2] > 0.9
                && (t.a[2] - f.d * 0.5).abs() < 0.3
                && t.a[1] > f.plinth
                && t.a[1] < f.plinth + 0.4,
            "{t:?}"
        );
        assert_eq!(a.under_eave.len(), 2);
        assert!(
            a.under_eave
                .iter()
                .all(|l| l.a[1] > f.plinth + f.storey - 1.0 && l.normal[1] < 0.0)
        );
        assert!(a.beam_plaster.len() > 40);
        Ok(())
    }

    #[test]
    fn massing_mode_skips_texel_lint_while_textured_keeps_it() -> Result<()> {
        let kit = load_kit("castle")?;
        let form: BuildingForm = serde_json::from_value(serde_json::json!({
            "footprint_m": [7.4, 6.2],
            "floors": 3,
            "storey_height_m": 3.6,
            "foundation_depth_m": 4.0,
            "banners": 2,
            "slits_per_wall": 2,
            "bailey": {
                "footprint_m": [14.6, 12.2],
                "wall_height_m": 5.6,
                "wall_thickness_m": 1.1,
                "keep_offset_m": [0.0, -1.8],
                "gate_m": [2.4, 3.2]
            }
        }))?;
        let st = style(17);
        // Textured mode: texel lint runs and still enforces the band untouched.
        let (_, _, r_tex) = assemble_with(&kit, &form, &st, Detail::Full, &AssembleOptions::default())?;
        assert!(!r_tex.texel.is_empty(), "textured mode must run texel lint");
        // Massing mode: texel lint is not run and build_lods_with succeeds without loosening any rule.
        let massing_opts = AssembleOptions { available: None, skip_texel_lint: true };
        let built = build_lods_with(&kit, &form, &st, &massing_opts)?;
        assert!(built.report.texel.is_empty(), "massing mode must not run texel lint");
        assert!(!built.lods.is_empty());
        Ok(())
    }
}
