//! Column-major records exchanged with WGSL. Keep the layout probe in sync.
use super::{Shape, w};
use agf_core::mesh::Material;
use bytemuck::{Pod, Zeroable};
use glam::{Mat3, Mat4, Vec3};

pub const VERSION: u32 = 3;

#[repr(C, align(16))]
#[derive(Clone, Copy, PartialEq, Pod, Zeroable)]
pub(super) struct CameraGpu {
    pub view_proj: [f32; 16],
    pub inverse_view_proj: [f32; 16],
    pub camera_world: [f32; 4],
    pub viewport: [f32; 4],
}
impl CameraGpu {
    pub fn new(matrix: Mat4, eye: [f32; 4], width: u32, height: u32) -> Self {
        let width = width as f32;
        let height = height as f32;
        Self {
            view_proj: matrix.to_cols_array(),
            inverse_view_proj: matrix.inverse().to_cols_array(),
            camera_world: eye,
            viewport: [width, height, 1. / width, 1. / height],
        }
    }
}
#[repr(C, align(16))]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(super) struct ObjectGpu {
    pub world: [f32; 16],
    pub normal: [[f32; 4]; 3],
    pub indices_flags: [u32; 4],
}
impl ObjectGpu {
    pub fn from_shape(shape: &Shape) -> Self {
        let lo = Vec3::from(shape.min);
        let extent = Vec3::from(shape.max) - lo;
        let model = shape.placement.model;
        let world = model * Mat4::from_translation(lo) * Mat4::from_scale(extent);
        // A flat sprite still has a well-defined normal along its omitted axis.
        let normal_extent = Vec3::from(
            extent
                .to_array()
                .map(|v| if v.abs() < 1e-7 { 1. } else { v }),
        );
        let basis = Mat3::from_mat4(model) * Mat3::from_diagonal(normal_extent);
        let normal = if basis.determinant().abs() > 1e-12 {
            basis.inverse().transpose()
        } else {
            Mat3::IDENTITY
        };
        let joints = shape
            .placement
            .mesh
            .as_ref()
            .and_then(|m| m.rig.as_ref())
            .map_or(0, |rig| rig.palette_len() as u32);
        Self {
            world: world.to_cols_array(),
            normal: [normal.x_axis, normal.y_axis, normal.z_axis].map(|v| v.extend(0.).to_array()),
            indices_flags: [0, 0, joints, u32::from(joints != 0)],
        }
    }
}
#[repr(C, align(16))]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(super) struct MaterialGpu {
    pub base_color: [f32; 4],
    pub emissive_roughness: [f32; 4],
    pub metallic_normal_ao_cutoff: [f32; 4],
    pub flags: [u32; 4],
    /// Surface extensions (flags.w bit 10): transmission, thickness, detail tiling, detail strength.
    pub surface_a: [f32; 4],
    /// Transmission colour rgb, specular occlusion (1/0).
    pub surface_b: [f32; 4],
    /// Gloss strength, gloss roughness, gloss variation, variation noise tiling.
    /// With WORLD_BASE_PROJECTION set, surface_a.z carries the shared PBR tiles per metre.
    /// Mask and detail normal presence are `flags.w` bits 11 and 12; detail alpha and projection
    /// use bits 27 and 28.
    pub surface_c: [f32; 4],
}

#[derive(Clone, Copy)]
struct MaterialFlagField {
    shift: u32,
    mask: u32, // Unshifted value mask.
}

impl MaterialFlagField {
    const fn encode(self, value: u32) -> u32 {
        (value & self.mask) << self.shift
    }
}

macro_rules! material_flags_w {
    ($($name:ident: $shift:literal, $mask:literal;)*) => {
        $(const $name: MaterialFlagField = MaterialFlagField { shift: $shift, mask: $mask };)*
        const MATERIAL_FLAGS_W: &[(&str, MaterialFlagField)] = &[
            $((stringify!($name), $name),)*
        ];
    };
}

// MaterialGpu.flags.w ABI. Gaps 6–7 and 29–31 are unallocated.
// WORLD_BASE_PROJECTION owns bit 24; WEATHER_ACTIVE / WEATHER_MASKS own bits 25–26;
// DETAIL_ALBEDO / DETAIL_TRIPLANAR own bits 27–28.
material_flags_w! {
    UNLIT:                  0, 0x01;
    UV1_SLOTS:              1, 0x1f;
    FOLIAGE:                8, 0x01;
    IMPOSTOR_PRESENT:       9, 0x01;
    SURFACE:               10, 0x01;
    SURFACE_MASK_PRESENT:  11, 0x01;
    DETAIL_NORMAL_PRESENT: 12, 0x01;
    WIND_MODE:             13, 0x07;
    IMPOSTOR_FRAMES:       16, 0xff;
    WORLD_BASE_PROJECTION: 24, 0x01;
    WEATHER_ACTIVE:        25, 0x01;
    WEATHER_MASKS:         26, 0x01;
    DETAIL_ALBEDO:         27, 0x01;
    DETAIL_TRIPLANAR:      28, 0x01;
}

const _: () = {
    let mut seen = 0u64;
    let mut i = 0;
    while i < MATERIAL_FLAGS_W.len() {
        let field = MATERIAL_FLAGS_W[i].1;
        assert!(field.shift < u32::BITS && field.mask != 0);
        // Widen before shifting so an out-of-range bit cannot be truncated.
        let bits = (field.mask as u64) << field.shift;
        assert!(bits <= u32::MAX as u64, "material flags.w field exceeds 32 bits");
        assert!(seen & bits == 0, "overlapping material flags.w fields");
        seen |= bits;
        i += 1;
    }
};

impl MaterialGpu {
    pub(super) fn from_model_part(material: &Material, has_masks: bool) -> Self {
        let mut gpu = Self::from(material);
        if !has_masks {
            gpu.flags[3] &= !WEATHER_MASKS.encode(1);
        }
        gpu
    }

    pub(super) fn model_weather_active(&self) -> bool {
        self.flags[3] & WEATHER_ACTIVE.encode(1) != 0
    }
}

impl From<&Material> for MaterialGpu {
    fn from(m: &Material) -> Self {
        let uv1 = m.uv_sets.iter().enumerate().fold(0, |bits, (slot, set)| {
            bits | (u32::from(*set == 1) << slot)
        });
        let sf = &m.surface;
        let on = sf.any();
        let weather_on = m.weather.sanitized().is_active();
        let project = sf.base_triplanar_m.is_finite()
            && sf.base_triplanar_m > 0.0
            && !m.foliage
            && !m.blend
            && m.cutoff < 0.0
            && m.impostor == 0;
        let detail = on && sf.detail_normal.is_some();
        Self {
            surface_a: [
                sf.transmission.max(0.),
                sf.thickness.clamp(0., 1.),
                if project { sf.base_triplanar_m.max(0.05).recip() } else { sf.detail_tiling },
                sf.detail_strength,
            ],
            surface_b: [
                sf.transmission_color[0],
                sf.transmission_color[1],
                sf.transmission_color[2],
                f32::from(u8::from(sf.specular_occlusion)),
            ],
            surface_c: [
                sf.gloss.clamp(0., 1.),
                sf.gloss_roughness.clamp(0.02, 1.),
                sf.gloss_variation.clamp(0., 1.),
                sf.gloss_noise_tiling.max(0.),
            ],
            base_color: m.base,
            emissive_roughness: [m.emissive[0], m.emissive[1], m.emissive[2], m.roughness],
            metallic_normal_ao_cutoff: [m.metallic, m.normal_scale, m.occlusion, m.cutoff],
            flags: [
                u32::from(m.blend),
                u32::from(m.double_sided),
                u32::from(m.maps[0].is_some()),
                UNLIT.encode(u32::from(m.unlit))
                    | UV1_SLOTS.encode(uv1)
                    | FOLIAGE.encode(u32::from(m.foliage))
                    | IMPOSTOR_PRESENT.encode(u32::from(m.impostor > 0))
                    | SURFACE.encode(u32::from(on))
                    | SURFACE_MASK_PRESENT.encode(u32::from(on && sf.mask.is_some()))
                    | DETAIL_NORMAL_PRESENT.encode(u32::from(detail))
                    | WIND_MODE.encode(m.wind_sway as u32)
                    | IMPOSTOR_FRAMES.encode(m.impostor.min(IMPOSTOR_FRAMES.mask))
                    | WORLD_BASE_PROJECTION.encode(u32::from(project))
                    | WEATHER_ACTIVE.encode(u32::from(weather_on))
                    | WEATHER_MASKS.encode(u32::from(weather_on && m.weather.masks))
                    | DETAIL_ALBEDO.encode(u32::from(detail && sf.detail_albedo))
                    | DETAIL_TRIPLANAR.encode(u32::from(detail && sf.detail_triplanar)),
            ],
        }
    }
}
#[repr(C, align(16))]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(super) struct JointGpu {
    pub mesh_local: [f32; 16],
}

const _: () = {
    assert!(size_of::<CameraGpu>() == 160 && std::mem::offset_of!(CameraGpu, camera_world) == 128);
    assert!(size_of::<ObjectGpu>() == 128 && std::mem::offset_of!(ObjectGpu, indices_flags) == 112);
    assert!(size_of::<MaterialGpu>() == 112 && std::mem::offset_of!(MaterialGpu, flags) == 48);
    assert!(size_of::<JointGpu>() == 64);
};
const OBJECT: [w::VertexAttribute; 8] = w::vertex_attr_array![0=>Float32x4,1=>Float32x4,2=>Float32x4,3=>Float32x4,4=>Float32x4,5=>Float32x4,6=>Float32x4,14=>Uint32x4];
const TINT: [w::VertexAttribute; 1] = w::vertex_attr_array![15=>Float32x4];
pub(super) fn vertex_layouts() -> [Option<w::VertexBufferLayout<'static>>; 2] {
    [
        Some(w::VertexBufferLayout {
            array_stride: size_of::<ObjectGpu>() as u64,
            step_mode: w::VertexStepMode::Instance,
            attributes: &OBJECT,
        }),
        Some(w::VertexBufferLayout {
            array_stride: 16,
            step_mode: w::VertexStepMode::Instance,
            attributes: &TINT,
        }),
    ]
}

#[cfg(test)]
mod weather_flags_tests {
    use super::*;

    #[test]
    fn weather_flags_do_not_overlap_material_fields_and_match_wgsl() {
        let mut occupied = 0;
        for (name, field) in MATERIAL_FLAGS_W {
            let bits = field.encode(field.mask);
            assert_eq!(occupied & bits, 0, "{name} overlaps flags.w");
            occupied |= bits;
        }
        let shader = include_str!("weather.wgsl");
        for (name, field) in [("WEATHER_ACTIVE", WEATHER_ACTIVE), ("WEATHER_MASKS", WEATHER_MASKS)] {
            assert!(shader.contains(&format!(
                "const MATERIAL_FLAGS_{name}_MASK: u32 = {:#010x}u;",
                field.encode(1)
            )));
        }
        let mut m = Material {
            wind_sway: agf_core::mesh::WindSway::FlagCloth,
            uv_sets: [1; 5],
            impostor: 127,
            ..Default::default()
        };
        let detail = std::sync::Arc::new(agf_core::mesh::Image {
            width: 1,
            height: 1,
            rgba: vec![128, 128, 255, 255],
        });
        m.surface.detail_normal = Some(detail.clone());
        m.surface.mask = Some(detail);
        let old = MaterialGpu::from(&m).flags[3];
        assert_eq!(old, (0x1f << 1) | (1 << 9) | (7 << 10) | (4 << 13) | (127 << 16));
        assert_eq!(old & (WEATHER_ACTIVE.encode(1) | WEATHER_MASKS.encode(1)), 0);
        m.weather.masks = true;
        assert_eq!(MaterialGpu::from(&m).flags[3], old, "masks alone are not an active family");
        m.weather.lichen = 0.6;
        assert_eq!(MaterialGpu::from(&m).flags[3], old | (1 << 25) | (1 << 26));
        assert_eq!(MaterialGpu::from_model_part(&m, false).flags[3], old | (1 << 25));
        assert_eq!(MaterialGpu::from_model_part(&m, true).flags[3], old | (1 << 25) | (1 << 26));
        m.weather.masks = false;
        assert_eq!(MaterialGpu::from(&m).flags[3], old | (1 << 25));
        m.weather.protect = true;
        assert_eq!(MaterialGpu::from(&m).flags[3], old);
    }
}

#[cfg(test)]
mod material_projection_tests {
    use super::*;
    use agf_core::mesh::{Image, WindSway};
    use std::{collections::BTreeMap, sync::Arc};
    use wgpu::naga;

    #[test]
    fn material_flags_w_match_wgsl() {
        for (file, source) in [
            ("model.wgsl", crate::lighting::shader(include_str!("model.wgsl"), 2)),
            ("impostor.wgsl", crate::lighting::shader(include_str!("impostor.wgsl"), 2)),
            ("weather.wgsl", crate::weather::model_shader_source()),
        ] {
            let module = naga::front::wgsl::parse_str(&source)
                .unwrap_or_else(|err| panic!("{file}: {}", err.emit_to_string(&source)));
            let wgsl: BTreeMap<_, _> = module
                .constants
                .iter()
                .filter_map(|(_, constant)| {
                    let name = constant.name.as_deref()?.strip_prefix("MATERIAL_FLAGS_")?;
                    match module.global_expressions[constant.init] {
                        naga::Expression::Literal(naga::Literal::U32(value)) => {
                            Some((name.to_owned(), value))
                        }
                        ref expr => panic!("{file}: {name} is not a u32 literal: {expr:?}"),
                    }
                })
                .collect();

            let mut rust = BTreeMap::new();
            for &(name, field) in MATERIAL_FLAGS_W {
                let included = match name {
                    "IMPOSTOR_PRESENT" => false, // Packed on the CPU; no shader reads it.
                    "IMPOSTOR_FRAMES" => file == "impostor.wgsl",
                    "WEATHER_ACTIVE" | "WEATHER_MASKS" => file == "weather.wgsl",
                    _ => matches!(file, "model.wgsl" | "weather.wgsl"),
                };
                if included {
                    rust.insert(format!("{name}_MASK"), field.encode(field.mask));
                    if field.mask != 1 {
                        rust.insert(format!("{name}_SHIFT"), field.shift);
                    }
                }
            }
            assert_eq!(
                wgsl, rust,
                "{file}: material flags.w constants differ from abi.rs"
            );
        }
    }

    #[test]
    fn bedrock_projection_is_opt_in_and_opaque_only() {
        let mut material = Material::default();
        let projection_bit = 1 << 24;
        assert_eq!(MaterialGpu::from(&material).flags[3] & projection_bit, 0);
        material.surface.base_triplanar_m = 8.0;
        let projected = MaterialGpu::from(&material);
        assert_ne!(projected.flags[3] & projection_bit, 0);
        assert_eq!((projected.flags[3] >> 13) & 7, 0);
        assert_eq!(projected.surface_a[2], 0.125);
        assert_eq!(projected.surface_c[3], material.surface.gloss_noise_tiling);
        material.cutoff = 0.5;
        assert_eq!(MaterialGpu::from(&material).flags[3] & projection_bit, 0);
        material.cutoff = -1.0;
        material.impostor = 42;
        let impostor = MaterialGpu::from(&material);
        assert_eq!(impostor.flags[3] & projection_bit, 0);
        assert_ne!(impostor.flags[3] & (1 << 9), 0);
        assert_eq!((impostor.flags[3] >> 16) & 255, 42);
        material.impostor = 256;
        assert_eq!((MaterialGpu::from(&material).flags[3] >> 16) & 255, 255);
    }

    #[test]
    fn flag_cloth_wind_does_not_enable_bedrock_projection() {
        let material = Material { wind_sway: WindSway::FlagCloth, ..Material::default() };
        let flags = MaterialGpu::from(&material).flags[3];
        assert_eq!((flags >> 13) & 7, WindSway::FlagCloth as u32);
        assert_eq!(flags & WORLD_BASE_PROJECTION.encode(1), 0);
    }

    fn sample_detail() -> Arc<Image> {
        Arc::new(Image {
            width: 1,
            height: 1,
            rgba: vec![128, 128, 255, 128],
        })
    }

    #[test]
    fn detail_flags_encode_uv_and_triplanar_without_colliding_impostor() {
        let mut m = Material::default();
        m.impostor = 42;
        m.wind_sway = WindSway::FlagCloth;
        m.surface.detail_normal = Some(sample_detail());
        m.surface.detail_tiling = 8.0;
        m.surface.detail_strength = 0.8;
        m.surface.detail_albedo = true;

        let weather_bits = WEATHER_ACTIVE.encode(1) | WEATHER_MASKS.encode(1);
        let uv = MaterialGpu::from(&m);
        assert_ne!(uv.flags[3] & (1 << 10), 0);
        assert_ne!(uv.flags[3] & (1 << 12), 0);
        assert_ne!(uv.flags[3] & DETAIL_ALBEDO.encode(1), 0);
        assert_eq!(uv.flags[3] & DETAIL_TRIPLANAR.encode(1), 0);
        assert_eq!((uv.flags[3] >> 16) & 255, 42);
        assert_eq!((uv.flags[3] >> 13) & 7, WindSway::FlagCloth as u32);
        assert_eq!(uv.flags[3] & (WORLD_BASE_PROJECTION.encode(1) | weather_bits), 0);
        assert_eq!(uv.surface_a[2], 8.0);

        m.surface.detail_triplanar = true;
        m.surface.detail_tiling = 0.5;
        let tri = MaterialGpu::from(&m);
        assert_ne!(tri.flags[3] & DETAIL_TRIPLANAR.encode(1), 0);
        assert_eq!((tri.flags[3] >> 16) & 255, 42);
        assert_eq!((tri.flags[3] >> 13) & 7, WindSway::FlagCloth as u32);
        assert_eq!(tri.flags[3] & (WORLD_BASE_PROJECTION.encode(1) | weather_bits), 0);
        assert_eq!(tri.surface_a[2], 0.5);

        m.surface.detail_normal = None;
        let off = MaterialGpu::from(&m);
        // Setting either mode without a texture must have no byte-level ABI effect.
        m.surface.detail_albedo = false;
        m.surface.detail_triplanar = false;
        assert_eq!(bytemuck::bytes_of(&off), bytemuck::bytes_of(&MaterialGpu::from(&m)));
        assert_eq!(
            off.flags[3] & (DETAIL_NORMAL_PRESENT.encode(1) | DETAIL_ALBEDO.encode(1) | DETAIL_TRIPLANAR.encode(1)),
            0
        );
    }

    #[test]
    fn detail_flags_and_weather_bits_are_independent() {
        let mut m = Material::default();
        m.surface.detail_normal = Some(sample_detail());
        m.surface.detail_tiling = 0.5;
        m.surface.detail_strength = 0.8;

        // Use fixed ABI bits as the oracle, independent of the packing table.
        let detail_mask = (1 << 27) | (1 << 28);
        let weather_mask = (1 << 25) | (1 << 26);
        let other = MaterialGpu::from(&m).flags[3];
        assert_eq!(other & (detail_mask | weather_mask | (1 << 24)), 0);
        for (albedo, triplanar) in [(false, false), (true, false), (false, true), (true, true)] {
            m.surface.detail_albedo = albedo;
            m.surface.detail_triplanar = triplanar;
            let detail = (u32::from(albedo) << 27) | (u32::from(triplanar) << 28);
            let packed = MaterialGpu::from(&m).flags[3];
            assert_eq!(packed, other | detail);
            for weather in 0..=3u32 {
                let w_bits = WEATHER_ACTIVE.encode(weather & 1) | WEATHER_MASKS.encode((weather >> 1) & 1);
                let combined = packed | w_bits;
                assert_eq!(combined & weather_mask, weather << 25);
                assert_eq!(combined & detail_mask, detail);
                assert_eq!(combined & !(weather_mask | detail_mask), other);
            }
        }
    }
}
