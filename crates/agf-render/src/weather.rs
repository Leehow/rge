//! Weathering stack of the model shader (`weather.wgsl`, docs/08 §8.3w). The data lives in
//! `agf_core::weather`; the packed layers are one small uniform per material in the mesh
//! weather-only group (group 3, binding [`BINDING`], `WeatherGpu`, 144 B). The default mesh
//! material group and `MaterialGpu` layout are unchanged. Only masked draws add the
//! read-only vertex mask stream to the weather group.
use bytemuck::{Pod, Zeroable};

pub(crate) const GROUP: u32 = 3;
/// Binding of `WeatherGpu` in the weather-only group.
pub(crate) const BINDING: u32 = 0;
pub(crate) const MASK_BINDING: u32 = 1;

/// `agf_core::weather::WeatherLayers::pack`, as `weather.wgsl` reads it.
#[repr(C, align(16))]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct WeatherGpu {
    pub layers: [[f32; 4]; 9],
}

impl From<&agf_core::weather::WeatherLayers> for WeatherGpu {
    fn from(w: &agf_core::weather::WeatherLayers) -> Self {
        Self { layers: w.pack() }
    }
}

const _: () = assert!(size_of::<WeatherGpu>() == 144);

/// Derive only the opt-in module from the ordinary model source, preserving one skinning
/// and lighting implementation. Reject missing/ambiguous splice points on shader hot reload.
pub(crate) fn variant_source(default: &str, weather: &str) -> Result<String, String> {
    let mut source = default.to_owned();
    for (anchor, replacement) in [
        (
            "@location(6) base_y:f32};",
            "@location(6) base_y:f32,@location(7) wx:vec4f,@location(8) masks:vec4f};",
        ),
        (
            "@vertex fn vertex(obj:ObjectVertex, @location(7) pos:vec3f,@location(8) normal:vec3f,@location(9) uv:vec2f,@location(10) joints:vec4u,@location(11) weights:vec4f,@location(12) tangent:vec4f,@location(13) uv1:vec2f)->Output {",
            "fn vertex_weather(obj:ObjectVertex,pos:vec3f,normal:vec3f,uv:vec2f,joints:vec4u,weights:vec4f,tangent:vec4f,uv1:vec2f,masks:vec4f)->Output {",
        ),
        (
            "return Output(camera.view_proj*world,uv,n,tint,world.xyz,vec4f(t,tangent.w),uv1,m[3].y);",
            "return Output(camera.view_proj*world,uv,n,tint,world.xyz,vec4f(t,tangent.w),uv1,m[3].y,weather_vertex(m,skinned),masks);",
        ),
        (
            "surface_shade(&sf,in.world,n_geom,in.p.xy,dpx,dpy,SURFACE_MODELS,in.base_y,ao*screen_ao.x,1.0);",
            "weather_model_surface(&sf,in,n_geom,dpx,dpy,ao,screen_ao.x);",
        ),
    ] {
        if source.matches(anchor).count() != 1 {
            return Err(format!("weather model splice must occur once: {anchor}"));
        }
        source = source.replacen(anchor, replacement, 1);
    }
    source.push('\n');
    source.push_str(weather);
    Ok(source)
}

pub(crate) fn model_shader_source() -> String {
    let default =
        super::shader_hot::cold_source(super::shader_hot::ShaderUnit::Models).into_single_source();
    variant_source(&default, include_str!("weather.wgsl"))
        .expect("embedded model weather splice points")
}

pub(crate) fn model_multibounce_shader_source() -> String {
    let default =
        super::shader_hot::cold_source(super::shader_hot::ShaderUnit::Models).into_single_source();
    let multibounce =
        super::shader_hot::multibounce_source(&default, include_str!("lighting_vbao.wgsl"))
            .expect("embedded model multibounce splice point");
    variant_source(&multibounce, include_str!("weather.wgsl"))
        .expect("embedded model weather splice points")
}

#[cfg(any(test, feature = "shader-hot"))]
pub(crate) fn hot_source(
    store: &super::shader_hot::ShaderSourceStore,
    default: &str,
) -> Result<String, String> {
    let source = variant_source(default, &store.read_file("weather.wgsl")?)?;
    super::shader_hot::validate_wgsl_entries(
        "models weather",
        &source,
        &[
            "vertex_weather_masked",
            "vertex_weather_unmasked",
            "fragment",
            "fragment_stable",
        ],
    )?;
    Ok(source)
}

#[cfg(test)]
mod tests {
    use wgpu::naga;

    #[test]
    fn weather_uniform_binding_matches_the_shader() {
        let src = include_str!("weather.wgsl");
        assert!(src.contains(&format!(
            "@group({}) @binding({}) var<uniform> weather_gpu: WeatherGpu;",
            super::GROUP,
            super::BINDING
        )));
        assert!(src.contains(&format!(
            "@group({}) @binding({}) var<storage, read> weather_mask_stream: array<u32>;",
            super::GROUP,
            super::MASK_BINDING
        )));
        assert!(
            !include_str!("abi.wgsl").contains("weather"),
            "MaterialGpu ABI must stay unchanged"
        );
    }

    #[test]
    fn composed_model_shader_validates() {
        for (label, src) in [
            ("models weather", super::model_shader_source()),
            ("models weather multibounce", super::model_multibounce_shader_source()),
        ] {
            let module = naga::front::wgsl::parse_str(&src)
                .unwrap_or_else(|e| panic!("{label}:\n{}", e.emit_to_string(&src)));
            let info = naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::all(),
            )
            .validate(&module)
            .unwrap_or_else(|e| panic!("{label}:\n{}", e.emit_to_string(&src)));
            for entry in [
                "vertex_weather_masked",
                "vertex_weather_unmasked",
                "fragment",
                "fragment_stable",
            ] {
                assert!(
                    module.entry_points.iter().any(|ep| ep.name == entry),
                    "{label}: missing entry point `{entry}`"
                );
            }
            #[cfg(target_os = "linux")]
            {
                // Also verify SPIR-V lowering (Vulkan on Linux): catches naga back/spv panics on CPU.
                let (module, info) = naga::back::pipeline_constants::process_overrides(
                    &module,
                    &info,
                    None,
                    &Default::default(),
                )
                .unwrap_or_else(|e| panic!("{label}: override processing failed: {e}"));
                let spv = naga::back::spv::write_vec(
                    &module,
                    &info,
                    &naga::back::spv::Options::default(),
                    None,
                )
                .unwrap_or_else(|e| panic!("{label}: SPIR-V lowering failed: {e}"));
                assert!(!spv.is_empty());
            }
            let _ = info;
        }
    }

    #[test]
    fn weather_model_hot_source_matches_cold_and_validates() {
        use crate::shader_hot::{ShaderSourceStore, ShaderUnit};
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        for store in [
            ShaderSourceStore::new(src.as_path()),
            ShaderSourceStore::new(src.join("__shader_hot_no_disk_sources__")),
        ] {
            let default = store
                .compose_and_validate(ShaderUnit::Models)
                .unwrap()
                .into_single_source();
            assert_eq!(
                super::hot_source(&store, &default).unwrap(),
                super::model_shader_source()
            );
            let multibounce = store.compose_multibounce(&default).unwrap();
            assert_eq!(
                super::hot_source(&store, &multibounce).unwrap(),
                super::model_multibounce_shader_source()
            );
        }
    }
}
