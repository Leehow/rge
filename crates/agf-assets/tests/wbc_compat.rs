#![deny(deprecated, unfulfilled_lint_expectations)]

#[test]
fn wbc_compat_legacy_modules_diagnose_at_the_module_boundary() {
    #[expect(deprecated)]
    use agf_assets::lod;
    #[expect(deprecated)]
    use agf_assets::scatter;
    #[expect(deprecated)]
    use agf_assets::kit_build;

    fn same_type<T>(_: Option<T>, _: Option<T>) {}
    same_type(None::<scatter::ScatterWorld<'static>>, None::<agf_wb_scatter::ScatterWorld<'static>>);
    same_type(None::<kit_build::DecalAnchors>, None::<agf_wb_kit::kit_build::DecalAnchors>);
    assert_eq!(
        std::any::type_name_of_val(&lod::chain),
        std::any::type_name_of_val(&agf_wb_kit::lod::chain)
    );
}

#[test]
#[expect(deprecated)]
fn wbc_compat_legacy_impostor_settings_diagnose_and_keep_constructor_and_pattern() {
    use agf_assets::impostor::ImpostorSettings as LegacySettings;

    let s: agf_wb_impostor::ImpostorSettings = LegacySettings { frames: 2, frame_px: 16 };
    let LegacySettings { frames, frame_px } = s;
    assert_eq!((frames, frame_px), (2, 16));
}

#[test]
#[expect(deprecated)]
fn wbc_compat_legacy_heightfield_diagnoses_and_keeps_type_identity() {
    use agf_assets::terrain_gen::Heightfield as LegacyHeightfield;

    let h: agf_geom::Heightfield = LegacyHeightfield {
        resolution: 2, size_m: 1.0, heights: vec![0.0; 4],
    };
    assert_eq!(h.heights.len(), 4);
}

#[test]
#[expect(deprecated)]
fn wbc_compat_legacy_building_style_diagnoses_and_keeps_type_identity() {
    use agf_assets::building_style::BuildingStyle as LegacyStyle;

    let style: agf_wb_kit::BuildingStyle = LegacyStyle::default();
    assert!(style.is_identity());
}

#[test]
fn wbc_compat_keeps_enum_namespaces_function_items_and_assets_owned_apis() {
    use agf_assets::kit::TowerRoof::Cone;
    use agf_assets::world::RampMode::*;

    let _: agf_wb_kit::kit::TowerRoof = Cone;
    let _: agf_wb_ground::RampMode = Both;
    assert_eq!(agf_assets::world::apply_relief(&[], 0.0, 0.0, 1.0), 1.0);
    assert_eq!(
        std::any::type_name_of_val(&agf_assets::world::apply_relief),
        std::any::type_name_of_val(&agf_wb_ground::apply_relief)
    );

    let _ = agf_assets::kit::load_kit;
    let _ = |desc: &agf_wb_terrain::TerrainDesc, path: &std::path::Path| {
        agf_assets::terrain_gen::cached_heightfield(desc, path)
    };
    let _ = agf_assets::impostor::cached_bake;
    let _ = agf_assets::building_style::apply;
    let _: Option<agf_assets::world::WorldDesc> = None;
    let _: Option<agf_geom::Heightfield> = None;
    let _: Option<agf_wb_impostor::ImpostorSettings> = None;
    let _: Option<agf_wb_kit::BuildingStyle> = None;
}

#[test]
fn wbc_compat_only_the_legacy_constant_diagnoses() {
    #[expect(deprecated)]
    const LEGACY_VERSION: u32 = agf_assets::impostor::BAKE_VERSION;
    assert_eq!(LEGACY_VERSION, agf_wb_impostor::BAKE_VERSION);
}
