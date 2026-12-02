//! CPU tests for contact-hardening soft shadows, world schema validation, and `shader_hot`
//! cold-vs-hot WGSL source byte equality + full naga validation across every registered unit.

use agf_assets::world::{RenderDesc, ShadowDesc, WorldDesc, load_world_bytes, validate_semantics};
use agf_render::{
    Realism, SoftShadows,
    shader_hot::{ComposedUnit, ShaderSourceStore, ShaderUnit, embedded_source},
};

fn cold_lighting_compose(body: &str, group: u32) -> String {
    let abi = embedded_source("abi.wgsl").unwrap();
    let realism_types = embedded_source("realism_types.wgsl").unwrap();
    let surface_types = embedded_source("surface_types.wgsl").unwrap();
    let lighting = embedded_source("lighting.wgsl").unwrap();
    let surface = embedded_source("surface.wgsl").unwrap();
    let gi_voxel = embedded_source("gi_voxel.wgsl").unwrap();
    let prelude = format!("{surface_types}\n{lighting}\n{surface}\n{gi_voxel}")
        .replace("LIGHT_GROUP", &group.to_string());
    format!("{abi}\n{realism_types}\n{prelude}\n{body}")
}

#[test]
fn all_shader_units_hot_and_cold_sources_match_and_validate_with_naga() {
    let store = ShaderSourceStore::default_dir();
    for unit in ShaderUnit::ALL {
        // Full naga parse + ValidationFlags::all() + required entry-point check.
        let composed = store
            .compose_and_validate(unit)
            .unwrap_or_else(|e| panic!("unit {:?} failed naga validation:\n{e}", unit));

        // Verify byte-for-byte equality between hot-assembled WGSL and cold `include_str!` assembly.
        match (unit, composed) {
            (ShaderUnit::Scene, ComposedUnit::Single { source, .. }) => {
                assert_eq!(
                    source,
                    cold_lighting_compose(embedded_source("scene.wgsl").unwrap(), 1),
                    "Scene hot vs cold WGSL mismatch"
                );
            }
            (ShaderUnit::Output, ComposedUnit::Single { source, .. }) => {
                assert_eq!(source, embedded_source("output.wgsl").unwrap());
            }
            (ShaderUnit::Outdoor, ComposedUnit::Single { source, .. }) => {
                let body = format!(
                    "{}\n{}",
                    embedded_source("outdoor.wgsl").unwrap(),
                    embedded_source("terrain_chunks.wgsl").unwrap()
                );
                assert_eq!(
                    source,
                    cold_lighting_compose(&body, 1),
                    "Outdoor hot vs cold WGSL mismatch"
                );
            }
            (ShaderUnit::Models, ComposedUnit::Single { source, .. }) => {
                assert_eq!(
                    source,
                    cold_lighting_compose(embedded_source("model.wgsl").unwrap(), 2),
                    "Models hot vs cold WGSL mismatch"
                );
            }
            (ShaderUnit::Impostor, ComposedUnit::Single { source, .. }) => {
                assert_eq!(
                    source,
                    cold_lighting_compose(embedded_source("impostor.wgsl").unwrap(), 2),
                    "Impostor hot vs cold WGSL mismatch"
                );
            }
            (ShaderUnit::Motion, ComposedUnit::Single { source, .. }) => {
                let cold = format!(
                    "{}\n{}",
                    embedded_source("abi.wgsl").unwrap(),
                    embedded_source("motion.wgsl").unwrap()
                );
                assert_eq!(source, cold);
            }
            (ShaderUnit::Post, ComposedUnit::Single { source, .. }) => {
                assert_eq!(source, embedded_source("post.wgsl").unwrap());
            }
            (ShaderUnit::Exposure, ComposedUnit::Single { source, .. }) => {
                assert_eq!(source, embedded_source("exposure.wgsl").unwrap());
            }
            (ShaderUnit::Atmosphere, ComposedUnit::Single { source, .. }) => {
                assert_eq!(source, embedded_source("atmosphere.wgsl").unwrap());
            }
            (ShaderUnit::Clouds, ComposedUnit::Single { source, .. }) => {
                assert_eq!(
                    source,
                    cold_lighting_compose(embedded_source("clouds.wgsl").unwrap(), 1),
                    "Clouds hot vs cold WGSL mismatch"
                );
            }
            (ShaderUnit::Dof, ComposedUnit::Single { source, .. }) => {
                assert_eq!(source, embedded_source("dof.wgsl").unwrap());
            }
            (ShaderUnit::Temporal, ComposedUnit::Single { source, .. }) => {
                assert_eq!(source, embedded_source("temporal.wgsl").unwrap());
            }
            (ShaderUnit::GpuScatter, ComposedUnit::Single { source, .. }) => {
                assert_eq!(source, include_str!("../src/gpu_scatter.wgsl"));
            }
            (ShaderUnit::Smaa, ComposedUnit::Single { source, .. }) => {
                assert_eq!(source, embedded_source("smaa.wgsl").unwrap());
            }
            (ShaderUnit::Fsr1, ComposedUnit::Single { source, .. }) => {
                assert_eq!(source, embedded_source("fsr1.wgsl").unwrap());
            }
            (ShaderUnit::SunShafts, ComposedUnit::Single { source, .. }) => {
                assert_eq!(
                    source,
                    cold_lighting_compose(embedded_source("sun_shafts.wgsl").unwrap(), 1),
                    "SunShafts hot vs cold WGSL mismatch"
                );
            }
            (ShaderUnit::Particles, ComposedUnit::Single { source, .. }) => {
                assert_eq!(
                    source,
                    cold_lighting_compose(embedded_source("particles.wgsl").unwrap(), 1),
                    "Particles hot vs cold WGSL mismatch"
                );
            }
            (ShaderUnit::Vfx, ComposedUnit::Single { source, .. }) => {
                assert_eq!(
                    source,
                    cold_lighting_compose(embedded_source("vfx.wgsl").unwrap(), 1),
                    "Vfx hot vs cold WGSL mismatch"
                );
            }
            (ShaderUnit::Surface, ComposedUnit::Single { source, .. }) => {
                let cold = format!(
                    "{}\n{}\n{}\n{}",
                    embedded_source("abi.wgsl").unwrap(),
                    embedded_source("realism_types.wgsl").unwrap(),
                    embedded_source("surface_types.wgsl").unwrap(),
                    embedded_source("decal_tiles.wgsl").unwrap()
                );
                assert_eq!(source, cold);
            }
            (ShaderUnit::Realism, ComposedUnit::Single { source, .. }) => {
                let gi = embedded_source("gi_sample.wgsl")
                    .unwrap()
                    .replace("GI_GROUP", "1");
                let cold = format!(
                    "{}\n{}\n{}\n{gi}",
                    embedded_source("abi.wgsl").unwrap(),
                    embedded_source("realism_types.wgsl").unwrap(),
                    embedded_source("realism.wgsl").unwrap()
                );
                assert_eq!(source, cold, "Realism hot vs cold WGSL mismatch");
            }
            (
                ShaderUnit::Gi,
                ComposedUnit::Gi {
                    bake,
                    resolve,
                    combine,
                },
            ) => {
                let gi_sample_2 = embedded_source("gi_sample.wgsl")
                    .unwrap()
                    .replace("GI_GROUP", "2");
                let cold_bake = format!(
                    "{}\n{gi_sample_2}",
                    cold_lighting_compose(embedded_source("gi_bake.wgsl").unwrap(), 0)
                );
                let cold_resolve = embedded_source("gi_resolve.wgsl").unwrap();
                let cold_combine = embedded_source("gi_combine.wgsl").unwrap();
                assert_eq!(bake, cold_bake, "Gi::bake hot vs cold WGSL mismatch");
                assert_eq!(resolve, cold_resolve, "Gi::resolve hot vs cold WGSL mismatch");
                assert_eq!(combine, cold_combine, "Gi::combine hot vs cold WGSL mismatch");
            }
            other => panic!("unexpected unit composition: {other:?}"),
        }
    }
}

#[test]
fn soft_shadows_defaults_and_world_schema_validation() {
    let def = SoftShadows::default();
    assert!(!def.enabled);
    assert!(!def.far_terrain_shadows);
    assert!((def.sun_angular_diameter_deg - 0.533).abs() < 1e-4);
    assert!((def.cascade_blend - 0.12).abs() < 1e-6);
    assert!((def.shadow_distance_m - 150.0).abs() < 1e-6);
    assert_eq!(Realism::default().contact_max_distance_m, 0.0);

    // JSON round-trip with empty render.shadows defaults off.
    let parsed: RenderDesc = serde_json::from_str(r#"{"shadows":{}}"#).unwrap();
    let sh = parsed.shadows.unwrap();
    assert!(!sh.enabled);
    assert_eq!(sh.far_terrain_shadows, None);
    assert_eq!(sh.contact_max_distance_m, None);

    // Exercise the same bundled JSON Schema + serde + semantics path as real worlds.
    let path = agf_assets::tools_root().join("examples/worlds/minimal.world.json");
    let raw = std::fs::read_to_string(&path).expect("read minimal.world.json");
    let mut world: WorldDesc = serde_json::from_str(&raw).expect("parse minimal.world.json");
    world.render = Some(RenderDesc {
        shadows: Some(ShadowDesc {
            enabled: true,
            sun_angular_diameter_deg: Some(0.533),
            max_blocker_distance_m: Some(60.0),
            min_filter_texels: Some(1.0),
            max_filter_texels: Some(24.0),
            cascade_blend: Some(0.18),
            shadow_distance_m: Some(180.0),
            far_terrain_shadows: Some(true),
            far_terrain_max_distance_m: Some(6000.0),
            far_terrain_softness: Some(1.0),
            contact_shadows: Some(true),
            contact_length_m: Some(0.5),
            contact_thickness_m: Some(0.3),
            contact_max_distance_m: Some(45.0),
            ..Default::default()
        }),
        ..Default::default()
    });
    validate_semantics(&world).expect("valid soft shadow config must pass");
    let mut input: serde_json::Value = serde_json::from_str(&raw).unwrap();
    input["render"] = serde_json::to_value(world.render.as_ref().unwrap()).unwrap();
    let loaded = load_world_bytes(&serde_json::to_vec(&input).unwrap())
        .expect("the world loader must accept the configured shadow object");
    assert_eq!(
        loaded.render.unwrap().shadows,
        world.render.as_ref().unwrap().shadows
    );
    input["render"]["shadows"]["contact_max_distnce_m"] = 42.into();
    assert!(load_world_bytes(&serde_json::to_vec(&input).unwrap()).is_err());

    // Reject zero angular diameter.
    world.render.as_mut().unwrap().shadows.as_mut().unwrap().sun_angular_diameter_deg = Some(0.0);
    assert!(validate_semantics(&world).is_err());

    // Reject min_filter_texels > max_filter_texels.
    {
        let sh_mut = world.render.as_mut().unwrap().shadows.as_mut().unwrap();
        sh_mut.sun_angular_diameter_deg = Some(0.533);
        sh_mut.min_filter_texels = Some(10.0);
        sh_mut.max_filter_texels = Some(4.0);
    }
    assert!(validate_semantics(&world).is_err());

    // Reject excessive cascade blend.
    {
        let sh_mut = world.render.as_mut().unwrap().shadows.as_mut().unwrap();
        sh_mut.min_filter_texels = Some(1.0);
        sh_mut.max_filter_texels = Some(24.0);
        sh_mut.cascade_blend = Some(0.6);
    }
    assert!(validate_semantics(&world).is_err());
}
