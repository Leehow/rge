use agf_assets::forest::{ForestDesc, ForestField};

fn round_two_belts() -> ForestDesc {
    let patch: serde_json::Value = serde_json::from_str(include_str!(
        "../../../examples/forest/trees-treeline-r2.patch.json"
    ))
    .unwrap();
    let forest: ForestDesc = serde_json::from_value(patch["forest"].clone()).unwrap();
    forest.validate().unwrap();
    forest
}

#[test]
fn round_two_leaves_crag_works_and_concept_foreground_open() {
    let desc = round_two_belts();
    let field = ForestField::new(&desc, 20261124, 0.0, &[], &[[-80.0, -80.0, 80.0, 80.0]]);
    // These are world coordinates, not camera-relative: a tile must reject the same
    // positions no matter which of the two showcase cameras streams it.
    for (x, z, y) in [
        (83.65, -17.43, 45.0), // middle terrace's east vertex, outside the village patch
        (81.34, -56.90, 13.77), // neck ditch east end, outside the village patch
        (26.29, 91.92, 17.31), // upper end of the windmill pad ramp
        (-16.63, 138.35, 20.06), // concept camera stand
    ] {
        assert!(
            field.hard_excluded(x, z, y),
            "expected an open site at ({x}, {z})"
        );
    }
    let rear = (120.81, -170.5);
    assert!(!field.hard_excluded(rear.0, rear.1, 45.0));
    assert!(field.exclusion(rear.0, rear.1, f32::INFINITY) > 0.9);
}

#[test]
fn round_two_blends_woodland_belts_without_planting_snow_or_cliffs() {
    let desc = round_two_belts();
    let field = ForestField::new(&desc, 20261124, 0.0, &[], &[]);
    let weights = |height, slope| field.biome_weights(225.0, -215.0, height, slope, 0.0);
    let low = weights(16.0, 10.0);
    let hill = weights(150.0, 17.0);
    let high = weights(680.0, 12.0);
    assert!(low[0] > low[1]);
    assert!(hill[1] > 0.95 && hill[0] == 0.0);
    assert!(high[1] == 0.0 && high[2] > 0.55 && high[2] < hill[1]);
    assert_eq!(weights(1000.0, 0.0), [0.0; 3]);
    assert_eq!(weights(150.0, 35.0), [0.0; 3]);
    assert!(desc.biomes[2].spacing_m > desc.biomes[1].spacing_m);
    assert!(desc.biomes[2].scale[1] < desc.biomes[1].scale[1]);
}
