//! Color-only specialization. The legacy WGSL is passed verbatim to the OFF pipelines.
use super::shader_hot::{self, LazyShader, ShaderUnit};
use wgpu as w;

pub(crate) type Shaders = [LazyShader; 2];
const EXTRA: &str = include_str!("lighting_foliage.wgsl");
const VBAO: &str = include_str!("lighting_vbao.wgsl");

fn replace_one(source: String, from: &str, to: &str) -> Result<String, String> {
    if source.matches(from).count() != 1 {
        return Err(format!("foliage specialization expected one occurrence of {from:?}"));
    }
    Ok(source.replacen(from, to, 1))
}

pub(crate) fn sources(
    unit: ShaderUnit,
    baseline: &str,
    extra: &str,
    vbao: &str,
) -> Result<[String; 2], String> {
    // Transform only lighting: both coverage entry points, sample masks, probes,
    // vertices, shadow and prepass helpers retain their mainline source.
    let source = replace_one(
        baseline.to_owned(),
        "atmos: array<vec4f, 8>,",
        "atmos: array<vec4f, 8>,\n    foliage: array<vec4f, 4>,",
    )?;
    let source = match unit {
        ShaderUnit::Models => replace_one(
            source,
            "    rgb=shade_pbr(in.world,sf.n,sf.albedo,metal,sf.rough,leaf_ao,emission);\n    if foliage {rgb+=foliage_transmission(in.world,n,albedo)*mix(0.35,1.,in.uv1.x);}",
            "    if foliage {
        let mat_trans_on=surf && mat.surface_a.x>0.;
        let mt=select(0.,mat.surface_a.x*mask.r,mat_trans_on);
        let mth=select(0.5,mat.surface_a.y,mat_trans_on);
        let mtc=select(vec3f(1.),mat.surface_b.rgb,mat_trans_on);
        rgb=shade_foliage_pbr(in.world,sf.n,sf.albedo,metal,sf.rough,ao,emission,in.uv1.x,mt,mth,mtc);
    } else {
        rgb=shade_pbr(in.world,sf.n,sf.albedo,metal,sf.rough,leaf_ao,emission);
    }",
        ).and_then(|s| replace_one(
            s, "if mat.surface_a.x>0. {rgb+=thin_transmission(",
            "if mat.surface_a.x>0. && !foliage {rgb+=thin_transmission(",
        ))?,
        ShaderUnit::Impostor => replace_one(
            source,
            " var rgb=shade_pbr(surf,n,albedo,0.,rough,1.,vec3f(0.));\n rgb+=foliage_transmission(surf,n,albedo)*0.8;",
            " var rgb=shade_foliage_pbr(surf,n,albedo,0.,rough,1.,vec3f(0.),0.85,0.,0.5,vec3f(1.));",
        )?,
        ShaderUnit::Outdoor => replace_one(
            source,
            "return foliage_transmission(world, n, albedo) * 0.8 * terrain_canopy.a;",
            "return foliage_sun_transmission(world, n, albedo, 0.8, 0.0, 0.5, vec3f(1.0)) * 0.8 * terrain_canopy.a;",
        )?,
        _ => return Err(format!("{} has no foliage variant", unit.name())),
    };
    let vbao_source = shader_hot::multibounce_source(&source, vbao)?;
    let vbao_extra = replace_one(
        extra.to_owned(),
        "let diff_ao = vec3f(ao);",
        "let diff_ao = ssao_multibounce(ao, base_color);",
    )?;
    Ok([format!("{source}\n{extra}"), format!("{vbao_source}\n{vbao_extra}")])
}

fn lazy(d: &w::Device, [off, on]: [String; 2]) -> Shaders {
    [
        shader_hot::lazy_shader(d, "foliage lighting", off),
        shader_hot::lazy_shader(d, "foliage lighting + VBAO", on),
    ]
}

pub(crate) fn cold(d: &w::Device, unit: ShaderUnit) -> Shaders {
    let baseline = shader_hot::cold_source(unit).into_single_source();
    lazy(d, sources(unit, &baseline, EXTRA, VBAO).expect("embedded foliage lighting sources"))
}

#[cfg(feature = "shader-hot")]
pub(crate) fn hot(
    d: &w::Device,
    store: &shader_hot::ShaderSourceStore,
    unit: ShaderUnit,
    baseline: &str,
) -> Result<Shaders, String> {
    let candidates = sources(
        unit,
        baseline,
        &store.read_file("lighting_foliage.wgsl")?,
        &store.read_file("lighting_vbao.wgsl")?,
    )?;
    let entries: &[&str] = match unit {
        ShaderUnit::Models | ShaderUnit::Impostor => &["fragment", "fragment_stable"],
        ShaderUnit::Outdoor => &["terrain_fs", "terrain_chunk_fs", "terrain_far_fs"],
        _ => &[],
    };
    for candidate in &candidates {
        shader_hot::validate_wgsl_entries("foliage lighting hot", candidate, entries)?;
    }
    Ok(lazy(d, candidates))
}

#[cfg(test)]
mod tests {
    use super::*;
    use shader_hot::ShaderSourceStore;

    #[test]
    fn foliage_lighting_cpu_default_source_equals_baseline_and_hot_cold_validate() {
        let store = ShaderSourceStore::new(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        );
        for (unit, body, light_group, frozen_hash) in [
            (ShaderUnit::Models, include_str!("model.wgsl"), 2, 0x9a39769f113fb8a7u64),
            (ShaderUnit::Impostor, include_str!("impostor.wgsl"), 2, 0xeaced80cc8ad6342u64),
            (ShaderUnit::Outdoor, concat!(include_str!("outdoor.wgsl"), "\n", include_str!("terrain_chunks.wgsl")), 1, 0x657d628773b57d58u64),
        ] {
            let baseline = crate::lighting::shader(body, light_group);
            let shader_hot::ComposedUnit::Single {
                source: cold,
                required_entries,
                ..
            } = shader_hot::cold_source(unit)
            else {
                unreachable!("expected single WGSL module for {}", unit.name());
            };
            let hot = store.compose_and_validate(unit).unwrap().into_single_source();
            assert_eq!(cold.as_bytes(), baseline.as_bytes(), "{}", unit.name());
            assert_eq!(hot.as_bytes(), cold.as_bytes(), "{}", unit.name());
            assert!(!cold.contains("shade_foliage_pbr"), "{} default source must omit foliage PBR", unit.name());
            assert!(!cold.contains("foliage_sun_transmission"), "{} default source must omit foliage transmission", unit.name());
            assert!(!cold.contains("foliage: array<vec4f, 4>"), "{} default source must omit foliage uniform tail", unit.name());
            // FNV-1a from the independently assembled WGSL blobs after ATMOS-3 C2 + SHOWCASE-S04 + eng-far-terrain on 8d245ed1.
            let fingerprint = cold.bytes().fold(0xcbf29ce484222325u64, |hash, byte| {
                (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
            });
            assert_eq!(fingerprint, frozen_hash, "{} default source changed", unit.name());
            let lit = sources(unit, &cold, EXTRA, VBAO).unwrap();
            assert_eq!(
                lit,
                sources(
                    unit, &hot, &store.read_file("lighting_foliage.wgsl").unwrap(),
                    &store.read_file("lighting_vbao.wgsl").unwrap(),
                ).unwrap(),
            );
            for (multibounce, source) in lit.iter().enumerate() {
                assert!(source.contains("fn shade_foliage_pbr("));
                assert_eq!(source.contains("fn ssao_multibounce("), multibounce != 0);
                shader_hot::validate_wgsl_entries(unit.name(), source, required_entries).unwrap();
            }
        }
    }
}
