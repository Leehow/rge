//! CPU tests for foliage lighting config and shader_hot cold==hot source equality + naga validation.
use agf_render::{
    Atmosphere, FoliageLighting, SceneLightingExt,
    shader_hot::{ComposedUnit, ShaderSourceStore, ShaderUnit},
};

fn cold_compose_lighting(body: &str, group: u32) -> String {
    let prelude = concat!(
        include_str!("../src/surface_types.wgsl"),
        "\n",
        include_str!("../src/lighting.wgsl"),
        "\n",
        include_str!("../src/surface.wgsl"),
        "\n",
        include_str!("../src/gi_voxel.wgsl")
    )
    .replace("LIGHT_GROUP", &group.to_string());
    format!(
        "{}\n{}\n{prelude}\n{body}",
        include_str!("../src/abi.wgsl"),
        include_str!("../src/realism_types.wgsl"),
    )
}

#[test]
fn shader_hot_assembled_sources_match_cold_build_byte_for_byte_and_validate() {
    let store = ShaderSourceStore::default_dir();
    for unit in ShaderUnit::ALL {
        let composed = store
            .compose_and_validate(unit)
            .unwrap_or_else(|e| panic!("unit {:?} failed naga parse+validate:\n{e}", unit));

        match (unit, composed) {
            (ShaderUnit::Scene, ComposedUnit::Single { source, .. }) => {
                assert_eq!(source, cold_compose_lighting(include_str!("../src/scene.wgsl"), 1));
            }
            (ShaderUnit::Output, ComposedUnit::Single { source, .. }) => {
                assert_eq!(source, include_str!("../src/output.wgsl"));
            }
            (ShaderUnit::Outdoor, ComposedUnit::Single { source, .. }) => {
                let expected = cold_compose_lighting(
                    concat!(
                        include_str!("../src/outdoor.wgsl"),
                        "\n",
                        include_str!("../src/terrain_chunks.wgsl")
                    ),
                    1,
                );
                assert_eq!(source, expected);
            }
            (ShaderUnit::Models, ComposedUnit::Single { source, .. }) => {
                assert_eq!(source, cold_compose_lighting(include_str!("../src/model.wgsl"), 2));
            }
            (ShaderUnit::Impostor, ComposedUnit::Single { source, .. }) => {
                assert_eq!(source, cold_compose_lighting(include_str!("../src/impostor.wgsl"), 2));
            }
            (ShaderUnit::Motion, ComposedUnit::Single { source, .. }) => {
                let expected = format!(
                    "{}\n{}",
                    include_str!("../src/abi.wgsl"),
                    include_str!("../src/motion.wgsl")
                );
                assert_eq!(source, expected);
            }
            (ShaderUnit::Post, ComposedUnit::Single { source, .. }) => {
                assert_eq!(source, include_str!("../src/post.wgsl"));
            }
            (ShaderUnit::Exposure, ComposedUnit::Single { source, .. }) => {
                assert_eq!(source, include_str!("../src/exposure.wgsl"));
            }
            (ShaderUnit::Atmosphere, ComposedUnit::Single { source, .. }) => {
                assert_eq!(source, include_str!("../src/atmosphere.wgsl"));
            }
            (ShaderUnit::Clouds, ComposedUnit::Single { source, .. }) => {
                assert_eq!(source, cold_compose_lighting(include_str!("../src/clouds.wgsl"), 1));
            }
            (ShaderUnit::Dof, ComposedUnit::Single { source, .. }) => {
                assert_eq!(source, include_str!("../src/dof.wgsl"));
            }
            (ShaderUnit::Temporal, ComposedUnit::Single { source, .. }) => {
                assert_eq!(source, include_str!("../src/temporal.wgsl"));
            }
            (ShaderUnit::Vfx, ComposedUnit::Single { source, .. }) => {
                assert_eq!(source, cold_compose_lighting(include_str!("../src/vfx.wgsl"), 1));
            }
            (ShaderUnit::Surface, ComposedUnit::Single { source, .. }) => {
                let expected = format!(
                    "{}\n{}\n{}\n{}",
                    include_str!("../src/abi.wgsl"),
                    include_str!("../src/realism_types.wgsl"),
                    include_str!("../src/surface_types.wgsl"),
                    include_str!("../src/decal_tiles.wgsl")
                );
                assert_eq!(source, expected);
            }
            (ShaderUnit::Realism, ComposedUnit::Single { source, .. }) => {
                let expected = format!(
                    "{}\n{}\n{}\n{}",
                    include_str!("../src/abi.wgsl"),
                    include_str!("../src/realism_types.wgsl"),
                    include_str!("../src/realism.wgsl"),
                    include_str!("../src/gi_sample.wgsl").replace("GI_GROUP", "1")
                );
                assert_eq!(source, expected);
            }
            (ShaderUnit::Gi, ComposedUnit::Gi { bake, resolve, combine }) => {
                let expected_bake = format!(
                    "{}\n{}",
                    cold_compose_lighting(include_str!("../src/gi_bake.wgsl"), 0),
                    include_str!("../src/gi_sample.wgsl").replace("GI_GROUP", "2")
                );
                assert_eq!(bake, expected_bake);
                assert_eq!(resolve, include_str!("../src/gi_resolve.wgsl"));
                assert_eq!(combine, include_str!("../src/gi_combine.wgsl"));
            }
            (ShaderUnit::GpuScatter, ComposedUnit::Single { source, .. }) => {
                assert_eq!(source, include_str!("../src/gpu_scatter.wgsl"));
            }
            (ShaderUnit::Smaa, ComposedUnit::Single { source, .. }) => {
                assert_eq!(source, include_str!("../src/smaa.wgsl"));
            }
            (ShaderUnit::Fsr1, ComposedUnit::Single { source, .. }) => {
                assert_eq!(source, include_str!("../src/fsr1.wgsl"));
            }
            (ShaderUnit::SunShafts, ComposedUnit::Single { source, .. }) => {
                assert_eq!(
                    source,
                    cold_compose_lighting(include_str!("../src/sun_shafts.wgsl"), 1)
                );
            }
            (ShaderUnit::Particles, ComposedUnit::Single { source, .. }) => {
                assert_eq!(source, cold_compose_lighting(include_str!("../src/particles.wgsl"), 1));
            }
            (other, _) => panic!("unexpected composed variant for {other:?}"),
        }
    }
}

#[test]
fn foliage_lighting_defaults_off_and_updates_scene_lighting_equality() {
    let default_fl = FoliageLighting::default();
    assert!(!default_fl.enabled);
    let a = SceneLightingExt::default();
    let b = SceneLightingExt {
        atmosphere: Atmosphere {
            foliage_lighting: FoliageLighting {
                enabled: true,
                ..Default::default()
            },
            ..Default::default()
        },
        ..Default::default()
    };
    assert_ne!(a, b);
}
