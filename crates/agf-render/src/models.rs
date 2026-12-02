use super::*;
use agf_core::mesh::{Image, Mesh};
use std::{collections::HashMap, sync::{OnceLock, Weak}};
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ModelVertex {
    position: [f32; 3],
    normal: [f32; 3],
    uv: [f32; 2],
    joints: [u16; 4],
    weights: [f32; 4],
    tangent: [f32; 4],
    uv1: [f32; 2],
}
const VERTEX: [w::VertexAttribute; 7] = w::vertex_attr_array![7=>Float32x3,8=>Float32x3,9=>Float32x2,10=>Uint16x4,11=>Float32x4,12=>Float32x4,13=>Float32x2];
// Stock model draws already occupy all 16 default WebGPU vertex attribute locations (0..=15):
// 8 in OBJECT (0..=6, 14), 1 in TINT (15), and 7 in VERTEX (7..=13). Keeping ModelVertex at
// 80 B and reading optional weather masks from group 3 binding 1 preserves stock vertex layouts
// and stays within wgpu::Limits::default().max_vertex_attributes (16).
const _: () = {
    assert!(size_of::<ModelVertex>() == 80);
    assert!(VERTEX.len() == 7);
};
struct Part {
    vertices: w::Buffer,
    indices: w::Buffer,
    count: u32,
    uniform: w::Buffer,
    weather: Option<WeatherMaterial>,
    weather_masks: Option<w::Buffer>,
    material: w::BindGroup,
    blend: bool,
    foliage: bool,
    /// Hemi-octahedral impostor quad (drawn with the `impostor.wgsl` pipelines).
    impostor: bool,
}
struct Uploaded {
    // Keep the CPU identity allocated until retirement, even after the last strong reference.
    source: Weak<Mesh>,
    parts: Vec<Part>,
}
pub(super) fn validate_upload(mesh: &Mesh, limits: &w::Limits) -> Result<()> {
    if let Some(rig) = &mesh.rig {
        ensure!(
            (rig.bindings.len() as u64)
                < limits.max_storage_buffer_binding_size / size_of::<abi::JointGpu>() as u64,
            "ASSET_GPU_LIMIT: joint palette exceeds device binding limit"
        );
    }
    for (index, part) in mesh.parts.iter().enumerate() {
        ensure!(
            part.vertices.len() as u64 <= limits.max_buffer_size / size_of::<ModelVertex>() as u64
                && part.indices.len() as u64 <= limits.max_buffer_size / size_of::<u32>() as u64,
            "ASSET_GPU_LIMIT: part {index} geometry exceeds device buffer limit"
        );
        ensure!(
            part.weather_masks.as_ref().is_none_or(|m| m.len() == part.vertices.len()),
            "ASSET_GPU_DATA: part {index} weather mask count does not match vertex count"
        );
        if let Some(masks) = &part.weather_masks {
            ensure!(
                masks.len() as u64
                    <= limits.max_storage_buffer_binding_size / size_of::<[u8; 4]>() as u64,
                "ASSET_GPU_LIMIT: part {index} weather mask stream exceeds device binding limit"
            );
        }
        for image in std::iter::once(&part.material.texture)
            .chain(&part.material.maps)
            .flatten()
        {
            ensure!(
                image.width > 0
                    && image.height > 0
                    && image.width <= limits.max_texture_dimension_2d
                    && image.height <= limits.max_texture_dimension_2d,
                "ASSET_GPU_LIMIT: part {index} texture {}x{} exceeds valid dimensions (max {})",
                image.width,
                image.height,
                limits.max_texture_dimension_2d
            );
            let pixels = u64::from(image.width) * u64::from(image.height);
            ensure!(
                pixels.checked_mul(4) == Some(image.rgba.len() as u64),
                "ASSET_GPU_DATA: part {index} texture size mismatch"
            );
        }
    }
    Ok(())
}
type PoseKey = (usize, Option<(usize, u32, u32, bool)>);
fn pose_key(mesh: &Arc<Mesh>, play: Option<agf_core::animation::Playback>) -> PoseKey {
    (
        Arc::as_ptr(mesh) as usize,
        play.map(|p| (p.clip, p.speed.to_bits(), p.start.to_bits(), p.looping)),
    )
}
struct Palette {
    source: Weak<Mesh>,
    play: Option<agf_core::animation::Playback>,
    buffer: w::Buffer,
    group: w::BindGroup,
    shadow: [w::BindGroup; lighting::CASCADES],
    /// Previous frame's palette (motion vectors) and the last written `(seconds bits, joints)`.
    prev: w::Buffer,
    motion: w::BindGroup,
    last: std::sync::Mutex<Option<(u32, Vec<abi::JointGpu>)>>,
}
fn camera_group(
    d: &w::Device,
    layout: &w::BindGroupLayout,
    camera: &w::Buffer,
    palette: &w::Buffer,
    frame: &w::Buffer,
    wind: &[w::BindGroupEntry<'_>; 3],
) -> w::BindGroup {
    d.create_bind_group(&w::BindGroupDescriptor {
        label: Some("mesh pose"),
        layout,
        entries: &[[
            w::BindGroupEntry {
                binding: 0,
                resource: camera.as_entire_binding(),
            },
            w::BindGroupEntry {
                binding: 1,
                resource: palette.as_entire_binding(),
            },
            w::BindGroupEntry {
                binding: 2,
                resource: frame.as_entire_binding(),
            },
        ].as_slice(), wind.as_slice()].concat(),
    })
}
pub(super) struct Models {
    shadow: w::RenderPipeline,
    /// GI voxel bake (ADR-021): opaque and alpha-tested parts into the voxel accumulators.
    voxel: super::lazy::LazyPipeline,
    voxel_camera: [w::BindGroup; super::gi::GI_CAMERA_SLOTS],
    /// Realism prepass: opaque and alpha-tested parts, single sample.
    prepass: w::RenderPipeline,
    shadow_camera: [w::BindGroup; lighting::CASCADES],
    lighting: w::BindGroup,
    pipelines: [lighting::ColorPipelines; 3],
    weather: WeatherPipelines,
    impostor: ImpostorPipelines,
    camera: w::BindGroup,
    camera_layout: w::BindGroupLayout,
    frame: w::Buffer,
    wind: super::wind::Bindings,
    palettes: HashMap<PoseKey, Palette>,
    material_layout: w::BindGroupLayout,
    uploaded: HashMap<usize, MeshHandle>,
    resident: super::residency::MeshSlots<Uploaded>,
    foliage: super::FoliageOptions,
    textures: HashMap<(usize, super::mips::MipKind), (Weak<Image>, w::TextureView)>,
    white: w::TextureView,
    /// `[trilinear 16x anisotropic, nearest]` shared by every material.
    samplers: [w::Sampler; 2],
    /// Skinned motion vectors (ADR-026): layouts, pipeline and the camera pair uniform.
    motion_layouts: [w::BindGroupLayout; 2],
    motion_pipe: w::RenderPipeline,
    motion_uniform: w::Buffer,
    samples: u32,
}
fn upload_image(d: &w::Device, q: &w::Queue, img: &Image, kind: super::mips::MipKind) -> w::TextureView {
    use super::mips::MipKind;
    let format = match kind {
        MipKind::Srgb | MipKind::Cutout { .. } | MipKind::Impostor { .. } => Format::Rgba8UnormSrgb,
        _ => Format::Rgba8Unorm,
    };
    super::mips::upload_2d(d, q, img, format, kind, "material texture")
}

fn material_mip_kind(m: &agf_core::mesh::Material, slot: usize, foliage: super::FoliageOptions) -> super::mips::MipKind {
    use super::mips::MipKind;
    let alpha = if m.impostor > 0 { 1.0 } else { m.base[3] };
    let cutoff = ((m.cutoff / alpha) * 255.0).ceil() as u8;
    match slot {
        0 if foliage.coverage_mips && m.impostor > 0 => MipKind::Impostor { frames: m.impostor, cutoff },
        1 if foliage.coverage_mips && m.impostor > 0 => MipKind::ImpostorNormal { frames: m.impostor },
        0 if foliage.coverage_mips && m.foliage && !m.blend && m.cutoff > 0.0 && m.cutoff <= alpha => MipKind::Cutout { cutoff },
        0 | 4 => MipKind::Srgb,
        1 | 6 => MipKind::Normal,
        _ => MipKind::Linear,
    }
}

#[test]
fn foliage_coverage_mip_selection_is_independent_of_stable_masks() {
    use super::mips::MipKind;
    use agf_core::mesh::Material;
    let cutout = Material { foliage: true, cutoff: 0.5, ..Material::default() };
    let atlas = Material { impostor: 4, cutoff: 0.5, ..Material::default() };
    for stable_foliage in [false, true] {
        for coverage_mips in [false, true] {
            let options = super::FoliageOptions { stable_foliage, coverage_mips };
            assert_eq!(
                material_mip_kind(&cutout, 0, options),
                if coverage_mips { MipKind::Cutout { cutoff: 128 } } else { MipKind::Srgb },
            );
            assert_eq!(
                material_mip_kind(&atlas, 0, options),
                if coverage_mips { MipKind::Impostor { frames: 4, cutoff: 128 } } else { MipKind::Srgb },
            );
            assert_eq!(
                material_mip_kind(&atlas, 1, options),
                if coverage_mips { MipKind::ImpostorNormal { frames: 4 } } else { MipKind::Normal },
            );
        }
    }
}

/// Main, depth/normal prepass and shadow must all use the same vertex specialization.
struct ImpostorPipelines {
    module: w::ShaderModule,
    multibounce_module: super::shader_hot::LazyShader,
    foliage_shaders: super::foliage_light::Shaders,
    layout: w::PipelineLayout,
    shadow_layout: w::PipelineLayout,
    samples: u32,
    stable_foliage: bool,
    cache: Option<w::PipelineCache>,
    legacy: ImpostorWindPipelines,
    ambient: Option<ImpostorWindPipelines>,
    use_ambient: bool,
}

struct ImpostorWindPipelines {
    main: lighting::ColorPipelines,
    prepass: w::RenderPipeline,
    shadow: w::RenderPipeline,
}

impl ImpostorPipelines {
    #[allow(clippy::too_many_arguments)]
    fn new(
        d: &w::Device,
        module: w::ShaderModule,
        multibounce_module: super::shader_hot::LazyShader,
        foliage_shaders: super::foliage_light::Shaders,
        layout: w::PipelineLayout,
        shadow_layout: w::PipelineLayout,
        samples: u32,
        stable_foliage: bool,
        cache: Option<&w::PipelineCache>,
    ) -> Self {
        let legacy = Self::build(
            d,
            &module,
            &multibounce_module,
            &foliage_shaders,
            &layout,
            &shadow_layout,
            samples,
            false,
            stable_foliage,
            cache,
        );
        Self {
            module,
            multibounce_module,
            foliage_shaders,
            layout,
            shadow_layout,
            samples,
            stable_foliage,
            cache: cache.cloned(),
            legacy,
            ambient: None,
            use_ambient: false,
        }
    }

    fn select(&mut self, d: &w::Device, ambient: bool) {
        if ambient && self.ambient.is_none() {
            self.ambient = Some(Self::build(
                d,
                &self.module,
                &self.multibounce_module,
                &self.foliage_shaders,
                &self.layout,
                &self.shadow_layout,
                self.samples,
                true,
                self.stable_foliage,
                self.cache.as_ref(),
            ));
        }
        self.use_ambient = ambient;
    }

    fn selected(&self) -> &ImpostorWindPipelines {
        if self.use_ambient {
            self.ambient.as_ref().expect("ambient impostor pipelines selected before creation")
        } else {
            &self.legacy
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn build(
        d: &w::Device,
        module: &w::ShaderModule,
        multibounce_module: &super::shader_hot::LazyShader,
        foliage_shaders: &super::foliage_light::Shaders,
        layout: &w::PipelineLayout,
        shadow_layout: &w::PipelineLayout,
        samples: u32,
        ambient: bool,
        stable_foliage: bool,
        cache: Option<&w::PipelineCache>,
    ) -> ImpostorWindPipelines {
        let constants = [("IMPOSTOR_AMBIENT_WIND", if ambient { 1.0 } else { 0.0 })];
        let constants = constants.as_slice();
        let [objects, tints] = abi::vertex_layouts();
        let buffers = [
            objects,
            tints,
            Some(w::VertexBufferLayout {
                array_stride: size_of::<ModelVertex>() as u64,
                step_mode: w::VertexStepMode::Vertex,
                attributes: &VERTEX,
            }),
        ];
        let main = lighting::ColorPipelines::new_with_foliage(d, w::RenderPipelineDescriptor {
            label: Some("tree impostor"),
            layout: Some(layout),
            vertex: w::VertexState {
                module,
                entry_point: Some("vertex"),
                buffers: &buffers,
                compilation_options: w::PipelineCompilationOptions { constants, ..Default::default() },
            },
            primitive: Default::default(),
            multisample: w::MultisampleState {
                count: samples,
                alpha_to_coverage_enabled: samples > 1 && !stable_foliage,
                ..Default::default()
            },
            depth_stencil: Some(w::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(true),
                depth_compare: Some(w::CompareFunction::Less),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            fragment: Some(w::FragmentState {
                module,
                entry_point: Some(if stable_foliage { "fragment_stable" } else { "fragment" }),
                compilation_options: w::PipelineCompilationOptions {
                    constants: &[("ALPHA_TO_COVERAGE", if samples > 1 { 1.0 } else { 0.0 })],
                    ..Default::default()
                },
                targets: &[Some(w::ColorTargetState {
                    format: LINEAR,
                    blend: None,
                    write_mask: w::ColorWrites::ALL,
                })],
            }),
            cache,
            multiview_mask: None,
        }, Some(multibounce_module), Some(foliage_shaders));
        let prepass = super::realism::prepass_pipeline_with_vertex_constants(
            d,
            Some(shadow_layout),
            module,
            "vertex",
            "prepass_fragment",
            &buffers,
            None,
            constants,
            cache,
        );
        let shadow = lighting::shadow_pipeline_with_vertex_constants(
            d, module, &buffers, Some(shadow_layout), true, constants, cache,
        );
        ImpostorWindPipelines { main, prepass, shadow }
    }
}

// Forward pipeline descriptor for opt-in weather variants (matching stock color pipelines,
// including stable foliage coverage). Shadow, depth, motion and voxel passes keep stock layouts.
#[allow(clippy::too_many_arguments)]
fn model_pipeline(
    d: &w::Device,
    layout: &w::PipelineLayout,
    shader: &w::ShaderModule,
    entry: &str,
    buffers: &[Option<w::VertexBufferLayout<'_>>],
    kind: usize,
    samples: u32,
    stable_foliage: bool,
    cache: Option<&w::PipelineCache>,
) -> w::RenderPipeline {
    // Alpha-to-coverage is enabled only on the multisampled opaque depth-writing pipeline
    // when legacy foliage coverage is active; stable foliage uses sample_mask instead.
    let a2c = kind == 1 && samples > 1;
    d.create_render_pipeline(&w::RenderPipelineDescriptor {
        label: Some("textured mesh"),
        layout: Some(layout),
        vertex: w::VertexState {
            module: shader,
            entry_point: Some(entry),
            buffers,
            compilation_options: Default::default(),
        },
        primitive: Default::default(),
        multisample: w::MultisampleState {
            count: samples,
            alpha_to_coverage_enabled: a2c && !stable_foliage,
            ..Default::default()
        },
        depth_stencil: (kind != 0).then_some(w::DepthStencilState {
            format: DEPTH,
            depth_write_enabled: Some(kind == 1),
            depth_compare: Some(w::CompareFunction::Less),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        fragment: Some(w::FragmentState {
            module: shader,
            entry_point: Some(if stable_foliage { "fragment_stable" } else { "fragment" }),
            compilation_options: w::PipelineCompilationOptions {
                constants: &[("ALPHA_TO_COVERAGE", if a2c { 1.0 } else { 0.0 })],
                ..Default::default()
            },
            targets: &[Some(w::ColorTargetState {
                format: LINEAR,
                blend: (kind != 1).then_some(w::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: w::ColorWrites::ALL,
            })],
        }),
        cache,
        multiview_mask: None,
    })
}

struct WeatherMaterial {
    uniform: w::Buffer,
    group: w::BindGroup,
}

// Like the optional AO variants, the weather modules and individual forward pipelines are
// created on first use. Unmasked draws use a zero-valued entry point, not a dummy stream.
struct WeatherPipelines {
    device: w::Device,
    samples: u32,
    stable_foliage: bool,
    cache: Option<w::PipelineCache>,
    base_groups: [w::BindGroupLayout; 3],
    groups: [OnceLock<w::BindGroupLayout>; 2],
    layouts: [OnceLock<w::PipelineLayout>; 2],
    /// `[multibounce_off, multibounce_on]` compiled lazily on first weathered draw.
    modules: [OnceLock<w::ShaderModule>; 2],
    /// `[masked][kind][multibounce]` created lazily on first use.
    pipelines: [[[OnceLock<w::RenderPipeline>; 2]; 3]; 2],
    #[cfg(feature = "shader-hot")]
    sources: Option<[String; 2]>,
}

impl WeatherPipelines {
    fn new(
        d: &w::Device,
        samples: u32,
        stable_foliage: bool,
        cache: Option<&w::PipelineCache>,
        base_groups: [&w::BindGroupLayout; 3],
    ) -> Self {
        Self {
            device: d.clone(),
            samples,
            stable_foliage,
            cache: cache.cloned(),
            base_groups: base_groups.map(|group| (*group).clone()),
            groups: Default::default(),
            layouts: Default::default(),
            modules: Default::default(),
            pipelines: Default::default(),
            #[cfg(feature = "shader-hot")]
            sources: None,
        }
    }

    fn group(&self, masked: bool) -> &w::BindGroupLayout {
        self.groups[usize::from(masked)].get_or_init(|| {
            let mut entries = vec![w::BindGroupLayoutEntry {
                binding: super::weather::BINDING,
                visibility: w::ShaderStages::FRAGMENT,
                ty: w::BindingType::Buffer {
                    ty: w::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }];
            if masked {
                entries.push(w::BindGroupLayoutEntry {
                    binding: super::weather::MASK_BINDING,
                    visibility: w::ShaderStages::VERTEX,
                    ty: w::BindingType::Buffer {
                        ty: w::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: w::BufferSize::new(size_of::<[u8; 4]>() as u64),
                    },
                    count: None,
                });
            }
            self.device.create_bind_group_layout(&w::BindGroupLayoutDescriptor {
                label: Some("model weather layers"),
                entries: &entries,
            })
        })
    }

    fn material(
        &self,
        weather: &super::weather::WeatherGpu,
        masks: Option<&w::Buffer>,
    ) -> WeatherMaterial {
        let uniform = self.device.create_buffer_init(&w::util::BufferInitDescriptor {
            label: Some("material weather"),
            contents: bytemuck::bytes_of(weather),
            usage: w::BufferUsages::UNIFORM | w::BufferUsages::COPY_DST,
        });
        let mut entries = vec![w::BindGroupEntry {
            binding: super::weather::BINDING,
            resource: uniform.as_entire_binding(),
        }];
        if let Some(masks) = masks {
            entries.push(w::BindGroupEntry {
                binding: super::weather::MASK_BINDING,
                resource: masks.as_entire_binding(),
            });
        }
        let group = self.device.create_bind_group(&w::BindGroupDescriptor {
            label: Some("material weather"),
            layout: self.group(masks.is_some()),
            entries: &entries,
        });
        WeatherMaterial { uniform, group }
    }

    fn pipeline(&self, masked: bool, kind: usize, multibounce: bool) -> &w::RenderPipeline {
        let mb = multibounce && kind != 0;
        self.pipelines[usize::from(masked)][kind][usize::from(mb)].get_or_init(|| {
            let d = &self.device;
            let layout = self.layouts[usize::from(masked)].get_or_init(|| {
                let [camera, material, lights] = &self.base_groups;
                d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
                    label: Some("mesh weather"),
                    bind_group_layouts: &[
                        Some(camera),
                        Some(material),
                        Some(lights),
                        Some(self.group(masked)),
                    ],
                    immediate_size: 0,
                })
            });
            let shader = self.modules[usize::from(mb)].get_or_init(|| {
                let cold = || {
                    if mb {
                        super::weather::model_multibounce_shader_source()
                    } else {
                        super::weather::model_shader_source()
                    }
                };
                #[cfg(feature = "shader-hot")]
                let source = self
                    .sources
                    .as_ref()
                    .map(|s| s[usize::from(mb)].clone())
                    .unwrap_or_else(cold);
                #[cfg(not(feature = "shader-hot"))]
                let source = cold();
                d.create_shader_module(w::ShaderModuleDescriptor {
                    label: Some(if mb { "mesh weather multi-bounce" } else { "mesh weather" }),
                    source: w::ShaderSource::Wgsl(source.into()),
                })
            });
            let [objects, tints] = abi::vertex_layouts();
            let buffers = [objects, tints, Some(model_vertex_layout())];
            let entry = if masked {
                "vertex_weather_masked"
            } else {
                "vertex_weather_unmasked"
            };
            model_pipeline(
                d,
                layout,
                shader,
                entry,
                &buffers,
                kind,
                self.samples,
                self.stable_foliage,
                self.cache.as_ref(),
            )
        })
    }
}

fn model_vertex_layout() -> w::VertexBufferLayout<'static> {
    w::VertexBufferLayout {
        array_stride: size_of::<ModelVertex>() as u64,
        step_mode: w::VertexStepMode::Vertex,
        attributes: &VERTEX,
    }
}

impl Models {
    pub(super) fn resident_albedo_texture(
        &self,
        material: &agf_core::mesh::Material,
    ) -> Option<&w::Texture> {
        let image = material.texture.as_ref()?;
        let key = (Arc::as_ptr(image) as usize, material_mip_kind(material, 0, self.foliage));
        self.textures.get(&key).map(|(_, view)| view.texture())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new(
        d: &w::Device,
        q: &w::Queue,
        matrix: &w::Buffer,
        samples: u32,
        lights: &lighting::Lights,
        epoch: u64,
        wind: &super::wind::Resources,
        foliage: super::FoliageOptions,
        cache: Option<&w::PipelineCache>,
    ) -> Self {
        let (shader, multibounce) =
            super::shader_hot::cold_lighting_pair(d, super::shader_hot::ShaderUnit::Models);
        let foliage_shaders = super::foliage_light::cold(d, super::shader_hot::ShaderUnit::Models);
        let uniform = |binding, visibility| w::BindGroupLayoutEntry {
            binding,
            visibility,
            ty: w::BindingType::Buffer {
                ty: w::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let camera_layout = d.create_bind_group_layout(&w::BindGroupLayoutDescriptor {
            label: Some("mesh camera"),
            entries: &[[
                uniform(0, w::ShaderStages::VERTEX),
                w::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: w::ShaderStages::VERTEX,
                    ty: w::BindingType::Buffer {
                        ty: w::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                // Shared frame constants: wind in vertex stages, foliage coverage in fragments.
                uniform(2, w::ShaderStages::VERTEX_FRAGMENT),
            ].as_slice(), &super::wind::Resources::layout(3)].concat(),
        });
        let tex_entry = |binding| w::BindGroupLayoutEntry {
            binding,
            visibility: w::ShaderStages::FRAGMENT,
            ty: w::BindingType::Texture {
                sample_type: w::TextureSampleType::Float { filterable: true },
                view_dimension: w::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let material_layout = d.create_bind_group_layout(&w::BindGroupLayoutDescriptor {
            label: Some("mesh material"),
            entries: &[
                tex_entry(0),
                tex_entry(3),
                tex_entry(4),
                tex_entry(5),
                tex_entry(6),
                // Surface extensions: R transmission / G gloss mask, tangent detail normal.
                tex_entry(7),
                tex_entry(8),
                w::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: w::ShaderStages::FRAGMENT,
                    ty: w::BindingType::Sampler(w::SamplerBindingType::Filtering),
                    count: None,
                },
                uniform(2, w::ShaderStages::VERTEX | w::ShaderStages::FRAGMENT),
            ],
        });
        let identity = d.create_buffer_init(&w::util::BufferInitDescriptor {
            label: Some("identity pose"),
            contents: bytemuck::cast_slice(&glam::Mat4::IDENTITY.to_cols_array()),
            usage: w::BufferUsages::STORAGE,
        });
        let frame = d.create_buffer(&w::BufferDescriptor {
            label: Some("model frame constants"),
            size: 16,
            usage: w::BufferUsages::UNIFORM | w::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let camera = camera_group(d, &camera_layout, matrix, &identity, &frame, &wind.entries(3));
        let shadow_camera = std::array::from_fn(|c| {
            camera_group(d, &camera_layout, &lights.matrices[c], &identity, &frame, &wind.entries(3))
        });
        let voxel_camera = std::array::from_fn(|a| {
            camera_group(d, &camera_layout, &lights.gi_cameras[a], &identity, &frame, &wind.entries(3))
        });
        let lighting = lights.group(d, &lights.layout);
        let shadow_layout = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("shadow material"),
            bind_group_layouts: &[Some(&camera_layout), Some(&material_layout)],
            immediate_size: 0,
        });
        let layout = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("mesh"),
            bind_group_layouts: &[
                Some(&camera_layout),
                Some(&material_layout),
                Some(&lights.layout),
            ],
            immediate_size: 0,
        });
        let [objects, tints] = abi::vertex_layouts();
        let vertex = model_vertex_layout();
        let shadow = lighting::shadow_pipeline(
            d,
            &shader,
            &[objects.clone(), tints.clone(), Some(vertex.clone())],
            Some(&shadow_layout),
            true,
            cache,
        );
        let prepass = super::realism::prepass_pipeline(
            d,
            Some(&shadow_layout),
            &shader,
            "vertex",
            "prepass_fragment",
            &[objects.clone(), tints.clone(), Some(vertex.clone())],
            None,
            cache,
        );
        let voxel_layout = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("mesh GI voxel"),
            bind_group_layouts: &[
                Some(&camera_layout),
                Some(&material_layout),
                Some(&lights.gi_voxel_layout),
            ],
            immediate_size: 0,
        });
        // GI voxelisation pipeline: created on first use (GI is off in most worlds; docs/09).
        let voxel = {
            let (d, shader, objects, tints, vertex, cache_owned) = (
                d.clone(),
                shader.clone(),
                objects.clone(),
                tints.clone(),
                vertex.clone(),
                cache.cloned(),
            );
            super::lazy::LazyPipeline::new("mesh gi voxel pipeline", move || {
                super::gi::voxel_pipeline(
                    &d,
                    &voxel_layout,
                    &shader,
                    "vertex",
                    "gi_voxel_fs",
                    &[objects.clone(), tints.clone(), Some(vertex.clone())],
                    cache_owned.as_ref(),
                )
            })
        };
        // Alpha-to-coverage on the opaque depth-writing pipeline when multisampled: opaque
        // materials output alpha 1 (full coverage), foliage cards get anti-aliased cutout edges.
        let a2c = |kind: i32| kind == 1 && samples > 1;
        let pipelines = [0, 1, 2].map(|kind| {
            lighting::ColorPipelines::new_with_foliage(d, w::RenderPipelineDescriptor {
                label: Some("textured mesh"),
                layout: Some(&layout),
                vertex: w::VertexState {
                    module: &shader,
                    entry_point: Some("vertex"),
                    buffers: &[objects.clone(), tints.clone(), Some(vertex.clone())],
                    compilation_options: Default::default(),
                },
                primitive: Default::default(),
                multisample: w::MultisampleState {
                    count: samples,
                    alpha_to_coverage_enabled: a2c(kind) && !foliage.stable_foliage,
                    ..Default::default()
                },
                depth_stencil: (kind != 0).then_some(w::DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(kind == 1),
                    depth_compare: Some(w::CompareFunction::Less),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                fragment: Some(w::FragmentState {
                    module: &shader,
                    entry_point: Some(if foliage.stable_foliage { "fragment_stable" } else { "fragment" }),
                    compilation_options: w::PipelineCompilationOptions {
                        constants: &[("ALPHA_TO_COVERAGE", if a2c(kind) { 1.0 } else { 0.0 })],
                        ..Default::default()
                    },
                    targets: &[Some(w::ColorTargetState {
                        format: LINEAR,
                        blend: (kind != 1).then_some(w::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        write_mask: w::ColorWrites::ALL,
                    })],
                }),
                cache,
                multiview_mask: None,
            }, (kind != 0).then_some(&multibounce), (kind != 0).then_some(&foliage_shaders))
        });
        let weather = WeatherPipelines::new(
            d,
            samples,
            foliage.stable_foliage,
            cache,
            [&camera_layout, &material_layout, &lights.layout],
        );
        let (impostor_shader, impostor_multibounce) =
            super::shader_hot::cold_lighting_pair(d, super::shader_hot::ShaderUnit::Impostor);
        let impostor = ImpostorPipelines::new(
            d,
            impostor_shader,
            impostor_multibounce,
            super::foliage_light::cold(d, super::shader_hot::ShaderUnit::Impostor),
            layout,
            shadow_layout,
            samples,
            foliage.stable_foliage,
            cache,
        );
        let motion_layouts = super::motion::layouts(d);
        let motion_pipe = super::motion::pipeline(d, &motion_layouts, vertex.clone(), cache);
        let motion_uniform = d.create_buffer(&w::BufferDescriptor {
            label: Some("motion cameras"),
            size: size_of::<super::motion::MotionGpu>() as u64,
            usage: w::BufferUsages::UNIFORM | w::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            motion_layouts,
            motion_pipe,
            motion_uniform,
            samples,
            foliage,
            shadow,
            voxel,
            voxel_camera,
            prepass,
            impostor,
            shadow_camera,
            lighting,
            pipelines,
            weather,
            camera,
            camera_layout,
            frame,
            wind: wind.bindings(),
            palettes: HashMap::new(),
            material_layout,
            uploaded: HashMap::new(),
            resident: super::residency::MeshSlots::new(epoch),
            textures: HashMap::new(),
            samplers: [
                super::mips::material_sampler(d, false),
                super::mips::material_sampler(d, true),
            ],
            white: upload_image(
                d,
                q,
                &Image {
                    width: 1,
                    height: 1,
                    rgba: vec![255; 4],
                },
                super::mips::MipKind::Srgb,
            ),
        }
    }
    pub fn mesh_handle(&self, mesh: &Arc<Mesh>) -> Result<MeshHandle> {
        self.uploaded
            .get(&(Arc::as_ptr(mesh) as usize))
            .copied()
            .context("mesh is not resident")
    }
    pub fn part_count(&self, handle: MeshHandle) -> Result<usize> {
        Ok(self.resident.get(handle)?.parts.len())
    }
    pub fn resource_counts(&self) -> [usize; 3] {
        [
            self.uploaded.len(),
            self.textures.len(),
            self.palettes.len(),
        ]
    }
    /// Hot-update the material uniform buffer of an already-resident mesh part without re-uploading
    /// geometry or textures. Returns `true` if the mesh part was resident and updated.
    pub fn update_material_uniform(
        &mut self,
        q: &w::Queue,
        mesh: &Arc<Mesh>,
        part_index: usize,
        material: &agf_core::mesh::Material,
    ) -> bool {
        let key = Arc::as_ptr(mesh) as usize;
        let Some(&handle) = self.uploaded.get(&key) else {
            return false;
        };
        let Ok(uploaded) = self.resident.get_mut(handle) else {
            return false;
        };
        let Some(part) = uploaded.parts.get_mut(part_index) else {
            return false;
        };
        let params = abi::MaterialGpu::from_model_part(material, part.weather_masks.is_some());
        q.write_buffer(&part.uniform, 0, bytemuck::bytes_of(&params));
        part.foliage = material.foliage;
        part.impostor = material.impostor > 0;
        if !part.impostor && params.model_weather_active() {
            let layers = super::weather::WeatherGpu::from(&material.weather);
            if let Some(weather) = &part.weather {
                q.write_buffer(&weather.uniform, 0, bytemuck::bytes_of(&layers));
            } else {
                part.weather = Some(self.weather.material(&layers, part.weather_masks.as_ref()));
            }
        } else {
            part.weather = None;
        }
        part.blend = material.blend;
        true
    }
    #[cfg(feature = "shader-hot")]
    pub fn rebuild_model_pipelines(
        &mut self,
        d: &w::Device,
        shader: &w::ShaderModule,
        multibounce: &super::shader_hot::LazyShader,
        foliage_shaders: &super::foliage_light::Shaders,
        lights: &lighting::Lights,
        cache: Option<&w::PipelineCache>,
    ) {
        let samples = self.samples;
        let shadow_layout = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("shadow material"),
            bind_group_layouts: &[Some(&self.camera_layout), Some(&self.material_layout)],
            immediate_size: 0,
        });
        let layout = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("mesh"),
            bind_group_layouts: &[
                Some(&self.camera_layout),
                Some(&self.material_layout),
                Some(&lights.layout),
            ],
            immediate_size: 0,
        });
        let [objects, tints] = abi::vertex_layouts();
        let vertex = model_vertex_layout();
        self.shadow = lighting::shadow_pipeline(
            d,
            shader,
            &[objects.clone(), tints.clone(), Some(vertex.clone())],
            Some(&shadow_layout),
            true,
            cache,
        );
        self.prepass = super::realism::prepass_pipeline(
            d,
            Some(&shadow_layout),
            shader,
            "vertex",
            "prepass_fragment",
            &[objects.clone(), tints.clone(), Some(vertex.clone())],
            None,
            cache,
        );
        let voxel_layout = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("mesh GI voxel"),
            bind_group_layouts: &[
                Some(&self.camera_layout),
                Some(&self.material_layout),
                Some(&lights.gi_voxel_layout),
            ],
            immediate_size: 0,
        });
        self.voxel = {
            let (d, shader, objects, tints, vertex, cache_owned) = (
                d.clone(),
                shader.clone(),
                objects.clone(),
                tints.clone(),
                vertex.clone(),
                cache.cloned(),
            );
            super::lazy::LazyPipeline::new("mesh gi voxel pipeline", move || {
                super::gi::voxel_pipeline(
                    &d,
                    &voxel_layout,
                    &shader,
                    "vertex",
                    "gi_voxel_fs",
                    &[objects.clone(), tints.clone(), Some(vertex.clone())],
                    cache_owned.as_ref(),
                )
            })
        };
        let a2c = |kind: i32| kind == 1 && samples > 1;
        self.pipelines = [0, 1, 2].map(|kind| {
            lighting::ColorPipelines::new_with_foliage(d, w::RenderPipelineDescriptor {
                label: Some("textured mesh"),
                layout: Some(&layout),
                vertex: w::VertexState {
                    module: shader,
                    entry_point: Some("vertex"),
                    buffers: &[objects.clone(), tints.clone(), Some(vertex.clone())],
                    compilation_options: Default::default(),
                },
                primitive: Default::default(),
                multisample: w::MultisampleState {
                    count: samples,
                    alpha_to_coverage_enabled: a2c(kind) && !self.foliage.stable_foliage,
                    ..Default::default()
                },
                depth_stencil: (kind != 0).then_some(w::DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(kind == 1),
                    depth_compare: Some(w::CompareFunction::Less),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                fragment: Some(w::FragmentState {
                    module: shader,
                    entry_point: Some(if self.foliage.stable_foliage { "fragment_stable" } else { "fragment" }),
                    compilation_options: w::PipelineCompilationOptions {
                        constants: &[("ALPHA_TO_COVERAGE", if a2c(kind) { 1.0 } else { 0.0 })],
                        ..Default::default()
                    },
                    targets: &[Some(w::ColorTargetState {
                        format: LINEAR,
                        blend: (kind != 1).then_some(w::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        write_mask: w::ColorWrites::ALL,
                    })],
                }),
                cache,
                multiview_mask: None,
            }, (kind != 0).then_some(multibounce), (kind != 0).then_some(foliage_shaders))
        });
    }

    #[cfg(feature = "shader-hot")]
    pub fn set_weather_sources(
        &mut self,
        off: String,
        multibounce: String,
        cache: Option<&w::PipelineCache>,
    ) {
        self.weather.sources = Some([off, multibounce]);
        self.weather.cache = cache.cloned();
        self.weather.modules = Default::default();
        self.weather.pipelines = Default::default();
    }

    #[cfg(feature = "shader-hot")]
    pub fn rebuild_impostor_pipelines(
        &mut self,
        d: &w::Device,
        module: &w::ShaderModule,
        multibounce: &super::shader_hot::LazyShader,
        foliage_shaders: &super::foliage_light::Shaders,
        lights: &lighting::Lights,
        cache: Option<&w::PipelineCache>,
    ) {
        let samples = self.samples;
        let shadow_layout = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("shadow material"),
            bind_group_layouts: &[Some(&self.camera_layout), Some(&self.material_layout)],
            immediate_size: 0,
        });
        let layout = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("mesh"),
            bind_group_layouts: &[
                Some(&self.camera_layout),
                Some(&self.material_layout),
                Some(&lights.layout),
            ],
            immediate_size: 0,
        });
        let mut replacement = ImpostorPipelines::new(
            d,
            module.clone(),
            multibounce.clone(),
            foliage_shaders.clone(),
            layout,
            shadow_layout,
            samples,
            self.foliage.stable_foliage,
            cache,
        );
        // Validate a previously used ambient variant inside the hot-reload error scope.
        if self.impostor.ambient.is_some() {
            replacement.select(d, true);
            replacement.use_ambient = self.impostor.use_ambient;
        }
        self.impostor = replacement;
    }

    pub fn set_impostor_wind(&mut self, d: &w::Device, ambient: bool) {
        self.impostor.select(d, ambient);
    }
    #[cfg(feature = "shader-hot")]
    pub fn rebuild_motion_pipeline(
        &mut self,
        d: &w::Device,
        module: &w::ShaderModule,
        cache: Option<&w::PipelineCache>,
    ) {
        let vertex = model_vertex_layout();
        self.motion_pipe =
            super::motion::pipeline_from_module(d, module, &self.motion_layouts, vertex, cache);
    }
    pub fn prepare(
        &mut self,
        d: &w::Device,
        q: &w::Queue,
        matrix: &w::Buffer,
        light: &[w::Buffer; lighting::CASCADES],
        shapes: &[Shape],
    ) -> Result<()> {
        let mut used = std::collections::HashSet::new();
        let limits = d.limits();
        for mesh in shapes.iter().filter_map(|s| s.placement.mesh.as_ref()) {
            let key = Arc::as_ptr(mesh) as usize;
            if used.insert(key) && !self.uploaded.contains_key(&key) {
                validate_upload(mesh, &limits)?;
            }
        }
        self.textures
            .retain(|_, (source, _)| source.strong_count() > 0);
        let mut poses = std::collections::HashSet::new();
        for shape in shapes {
            let Some(mesh) = &shape.placement.mesh else {
                continue;
            };
            if let Some(rig) = &mesh.rig {
                let play = shape.placement.playback;
                let key = pose_key(mesh, play);
                poses.insert(key);
                self.palettes.entry(key).or_insert_with(|| {
                    let new_palette = |label| {
                        d.create_buffer(&w::BufferDescriptor {
                            label: Some(label),
                            size: 64 * rig.palette_len() as u64,
                            usage: w::BufferUsages::STORAGE | w::BufferUsages::COPY_DST,
                            mapped_at_creation: false,
                        })
                    };
                    let buffer = new_palette("joint palette");
                    let prev = new_palette("previous joint palette");
                    let motion = d.create_bind_group(&w::BindGroupDescriptor {
                        label: Some("motion pose"),
                        layout: &self.motion_layouts[0],
                        entries: &[
                            w::BindGroupEntry { binding: 0, resource: matrix.as_entire_binding() },
                            w::BindGroupEntry { binding: 1, resource: buffer.as_entire_binding() },
                            w::BindGroupEntry { binding: 2, resource: prev.as_entire_binding() },
                            w::BindGroupEntry { binding: 3, resource: self.motion_uniform.as_entire_binding() },
                        ],
                    });
                    let group = camera_group(d, &self.camera_layout, matrix, &buffer, &self.frame, &self.wind.entries(3));
                    let shadow = std::array::from_fn(|c| {
                        camera_group(d, &self.camera_layout, &light[c], &buffer, &self.frame, &self.wind.entries(3))
                    });
                    Palette {
                        source: Arc::downgrade(mesh),
                        play,
                        buffer,
                        group,
                        shadow,
                        prev,
                        motion,
                        last: std::sync::Mutex::new(None),
                    }
                });
            }
            let key = Arc::as_ptr(mesh) as usize;
            if self.uploaded.contains_key(&key) {
                continue;
            }
            let mut parts = Vec::new();
            for part in &mesh.parts {
                let m = &part.material;
                // Slots 0..5 = base, normal, metal-rough, occlusion, emissive; 5 = surface mask
                // (linear), 6 = detail normal (normal class).
                let views: Vec<_> = std::iter::once(&m.texture)
                    .chain(&m.maps)
                    .chain([&m.surface.mask, &m.surface.detail_normal])
                    .enumerate()
                    .map(|(slot, image)| {
                        if let Some(img) = image {
                            // A shared image can require different cutoffs or atlas layouts.
                            let kind = material_mip_kind(m, slot, self.foliage);
                            let key = (Arc::as_ptr(img) as usize, kind);
                            self.textures
                                .entry(key)
                                .or_insert_with(|| {
                                    (Arc::downgrade(img), upload_image(d, q, img, kind))
                                })
                                .1
                                .clone()
                        } else {
                            self.white.clone()
                        }
                    })
                    .collect();
                let sampler = if m.nearest {
                    &self.samplers[1]
                } else {
                    &self.samplers[0]
                };
                // Keep nonempty streams resident even while layers are off: a material-only
                // reload can enable them without replacing the geometry.
                let weather_masks = part.weather_masks.as_ref().filter(|masks| !masks.is_empty())
                    .map(|masks| d.create_buffer_init(&w::util::BufferInitDescriptor {
                        label: Some("model weather mask vertices"),
                        contents: bytemuck::cast_slice(masks),
                        usage: w::BufferUsages::STORAGE,
                    }));
                let params = abi::MaterialGpu::from_model_part(m, weather_masks.is_some());
                let uniform = d.create_buffer_init(&w::util::BufferInitDescriptor {
                    label: Some("material factors"),
                    contents: bytemuck::bytes_of(&params),
                    usage: w::BufferUsages::UNIFORM | w::BufferUsages::COPY_DST,
                });
                let weather = (m.impostor == 0 && params.model_weather_active())
                    .then(|| self.weather.material(
                        &super::weather::WeatherGpu::from(&m.weather),
                        weather_masks.as_ref(),
                    ));
                let material = d.create_bind_group(&w::BindGroupDescriptor {
                    label: Some("base color material"),
                    layout: &self.material_layout,
                    entries: &[
                        w::BindGroupEntry {
                            binding: 0,
                            resource: w::BindingResource::TextureView(&views[0]),
                        },
                        w::BindGroupEntry {
                            binding: 1,
                            resource: w::BindingResource::Sampler(sampler),
                        },
                        w::BindGroupEntry {
                            binding: 3,
                            resource: w::BindingResource::TextureView(&views[1]),
                        },
                        w::BindGroupEntry {
                            binding: 4,
                            resource: w::BindingResource::TextureView(&views[2]),
                        },
                        w::BindGroupEntry {
                            binding: 5,
                            resource: w::BindingResource::TextureView(&views[3]),
                        },
                        w::BindGroupEntry {
                            binding: 6,
                            resource: w::BindingResource::TextureView(&views[4]),
                        },
                        w::BindGroupEntry {
                            binding: 7,
                            resource: w::BindingResource::TextureView(&views[5]),
                        },
                        w::BindGroupEntry {
                            binding: 8,
                            resource: w::BindingResource::TextureView(&views[6]),
                        },
                        w::BindGroupEntry {
                            binding: 2,
                            resource: uniform.as_entire_binding(),
                        },
                    ],
                });
                let verts: Vec<_> = part
                    .vertices
                    .iter()
                    .map(|v| ModelVertex {
                        position: v.position,
                        normal: v.normal,
                        uv: v.uv,
                        joints: v.joints,
                        weights: v.weights,
                        tangent: v.tangent,
                        uv1: v.uv1,
                    })
                    .collect();
                let vertices = d.create_buffer_init(&w::util::BufferInitDescriptor {
                    label: Some("model vertices"),
                    contents: bytemuck::cast_slice(&verts),
                    usage: w::BufferUsages::VERTEX,
                });
                let indices = d.create_buffer_init(&w::util::BufferInitDescriptor {
                    label: Some("model indices"),
                    contents: bytemuck::cast_slice(&part.indices),
                    usage: w::BufferUsages::INDEX,
                });
                parts.push(Part {
                    vertices,
                    indices,
                    count: part.indices.len() as u32,
                    uniform,
                    weather,
                    weather_masks,
                    material,
                    blend: m.blend,
                    foliage: m.foliage,
                    impostor: m.impostor > 0,
                });
            }
            let handle = self.resident.insert(Uploaded {
                source: Arc::downgrade(mesh),
                parts,
            })?;
            self.uploaded.insert(key, handle);
        }
        self.palettes.retain(|k, _| poses.contains(k));
        self.uploaded.retain(|key, handle| {
            if used.contains(key) {
                true
            } else {
                self.resident.retire(*handle);
                false
            }
        });
        Ok(())
    }
    /// Reset cross-frame skinned motion-vector history and retire dead weak residency entries
    /// from dropped worlds while keeping live shared meshes/textures resident.
    pub fn reset_for_new_request(&mut self) {
        self.textures
            .retain(|_, (source, _)| source.strong_count() > 0);
        self.palettes
            .retain(|_, p| p.source.strong_count() > 0);
        for palette in self.palettes.values() {
            *palette.last.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
        let resident = &mut self.resident;
        self.uploaded.retain(|_, handle| {
            let alive = resident
                .get(*handle)
                .is_ok_and(|u| u.source.strong_count() > 0);
            if !alive {
                resident.retire(*handle);
            }
            alive
        });
    }
    /// Frame constants: time, forest fade band, and the foliage coverage controls.
    pub fn animate(&self, q: &w::Queue, seconds: f32, forest_fade: [f32; 2], coverage_probe: Option<bool>) {
        let samples = if self.foliage.stable_foliage { self.samples } else { 0 };
        let probe = coverage_probe.map_or(0, |white| 1 + u32::from(white));
        let foliage = (samples | (probe << 4)) as f32;
        let frame_vals = [seconds, forest_fade[0], forest_fade[1], foliage];
        let frame_bytes = bytemuck::cast_slice(&frame_vals);
        q.write_buffer(&self.frame, 0, frame_bytes);
        super::gpu_profile::record_buffer_upload(frame_bytes.len() as u64);
        for palette in self.palettes.values() {
            if let Some(mesh) = palette.source.upgrade()
                && let Some(rig) = &mesh.rig
            {
                let matrices: Vec<_> = rig
                    .palette(palette.play, seconds)
                    .iter()
                    .map(|m| abi::JointGpu {
                        mesh_local: m.to_cols_array(),
                    })
                    .collect();
                let mat_bytes = bytemuck::cast_slice(&matrices);
                q.write_buffer(&palette.buffer, 0, mat_bytes);
                super::gpu_profile::record_buffer_upload(mat_bytes.len() as u64);
                // Previous palette for motion vectors: the pose of the previous draw time. A
                // redraw at the same time (and the first frame) has no motion.
                let mut last = palette.last.lock().unwrap_or_else(|e| e.into_inner());
                let stamp = seconds.to_bits();
                match last.as_ref() {
                    Some((t, before)) if *t != stamp => {
                        let b = bytemuck::cast_slice(before);
                        q.write_buffer(&palette.prev, 0, b);
                        super::gpu_profile::record_buffer_upload(b.len() as u64);
                    }
                    _ => {
                        q.write_buffer(&palette.prev, 0, mat_bytes);
                        super::gpu_profile::record_buffer_upload(mat_bytes.len() as u64);
                    }
                }
                *last = Some((stamp, matrices));
            }
        }
    }
    /// Camera pair for the motion pass (current and previous unjittered view-projection).
    pub fn set_motion_cameras(&self, q: &w::Queue, cur: glam::Mat4, prev: glam::Mat4) {
        let gpu = super::motion::MotionGpu { cur_vp: cur.to_cols_array(), prev_vp: prev.to_cols_array() };
        let b = bytemuck::bytes_of(&gpu);
        q.write_buffer(&self.motion_uniform, 0, b);
        super::gpu_profile::record_buffer_upload(b.len() as u64);
    }
    /// Bind group over the previous frame's object transforms (instance index order).
    pub fn motion_objects(&self, d: &w::Device, prev_objects: &w::Buffer) -> w::BindGroup {
        super::gpu_profile::record_bind_group_create();
        d.create_bind_group(&w::BindGroupDescriptor {
            label: Some("motion previous objects"),
            layout: &self.motion_layouts[1],
            entries: &[w::BindGroupEntry { binding: 0, resource: prev_objects.as_entire_binding() }],
        })
    }
    /// Draw a skinned mesh's opaque parts into the motion target; `false` (nothing drawn) for
    /// meshes without a joint palette.
    pub fn draw_motion(
        &self,
        pass: &mut w::RenderPass<'_>,
        model: &Arc<Mesh>,
        play: Option<agf_core::animation::Playback>,
        range: std::ops::Range<u32>,
    ) -> Result<bool> {
        let Some(palette) = self.palettes.get(&pose_key(model, play)) else {
            return Ok(false);
        };
        pass.set_pipeline(&self.motion_pipe);
        pass.set_bind_group(0, &palette.motion, &[]);
        for p in &self.resident.get(self.mesh_handle(model)?)?.parts {
            if p.blend || p.impostor {
                continue;
            }
            pass.set_vertex_buffer(2, p.vertices.slice(..));
            pass.set_index_buffer(p.indices.slice(..), w::IndexFormat::Uint32);
            let n = range.end.saturating_sub(range.start);
            pass.draw_indexed(0..p.count, 0, range.clone());
            super::gpu_profile::record_draw(
                super::gpu_profile::DrawKind::Prepass,
                u64::from(p.count / 3),
                n,
            );
        }
        Ok(true)
    }
    pub fn cast(
        &self,
        pass: &mut w::RenderPass<'_>,
        model: &Arc<Mesh>,
        play: Option<agf_core::animation::Playback>,
        range: std::ops::Range<u32>,
        cascade: usize,
    ) -> Result<()> {
        pass.set_bind_group(
            0,
            self.palettes
                .get(&pose_key(model, play))
                .map_or(&self.shadow_camera[cascade], |p| &p.shadow[cascade]),
            &[],
        );
        let n = range.end.saturating_sub(range.start);
        for p in &self.resident.get(self.mesh_handle(model)?)?.parts {
            if p.blend {
                continue;
            }
            pass.set_pipeline(if p.impostor { &self.impostor.selected().shadow } else { &self.shadow });
            pass.set_bind_group(1, &p.material, &[]);
            pass.set_vertex_buffer(2, p.vertices.slice(..));
            pass.set_index_buffer(p.indices.slice(..), w::IndexFormat::Uint32);
            pass.draw_indexed(0..p.count, 0, range.clone());
            super::gpu_profile::record_draw(
                super::gpu_profile::DrawKind::Shadow,
                u64::from(p.count / 3),
                n,
            );
        }
        Ok(())
    }
    pub fn set_lighting(&mut self, group: w::BindGroup) {
        self.lighting = group;
    }
    /// Opaque and alpha-tested parts into the GI voxel bake with camera `slot` (cascade × 3 +
    /// axis; bind pose). Impostor quads are skipped: they are view-dependent cards, and trees far
    /// enough to be impostors only reach the coarsest cascade (their occlusion is left out).
    pub fn draw_voxel(
        &self,
        pass: &mut w::RenderPass<'_>,
        model: &Arc<Mesh>,
        range: std::ops::Range<u32>,
        slot: usize,
        group: &w::BindGroup,
    ) -> Result<()> {
        pass.set_pipeline(self.voxel.get());
        pass.set_bind_group(0, &self.voxel_camera[slot], &[]);
        pass.set_bind_group(2, group, &[]);
        let n = range.end.saturating_sub(range.start);
        for p in &self.resident.get(self.mesh_handle(model)?)?.parts {
            if p.blend || p.impostor {
                continue;
            }
            pass.set_bind_group(1, &p.material, &[]);
            pass.set_vertex_buffer(2, p.vertices.slice(..));
            pass.set_index_buffer(p.indices.slice(..), w::IndexFormat::Uint32);
            pass.draw_indexed(0..p.count, 0, range.clone());
            super::gpu_profile::record_draw(
                super::gpu_profile::DrawKind::Post,
                u64::from(p.count / 3),
                n,
            );
        }
        Ok(())
    }
    /// Opaque and alpha-tested parts into the realism prepass (blended parts are skipped).
    pub fn draw_prepass(
        &self,
        pass: &mut w::RenderPass<'_>,
        model: &Arc<Mesh>,
        play: Option<agf_core::animation::Playback>,
        range: std::ops::Range<u32>,
    ) -> Result<()> {
        pass.set_bind_group(
            0,
            self.palettes
                .get(&pose_key(model, play))
                .map_or(&self.camera, |p| &p.group),
            &[],
        );
        let n = range.end.saturating_sub(range.start);
        for p in &self.resident.get(self.mesh_handle(model)?)?.parts {
            if p.blend {
                continue;
            }
            pass.set_pipeline(if p.impostor { &self.impostor.selected().prepass } else { &self.prepass });
            pass.set_bind_group(1, &p.material, &[]);
            pass.set_vertex_buffer(2, p.vertices.slice(..));
            pass.set_index_buffer(p.indices.slice(..), w::IndexFormat::Uint32);
            pass.draw_indexed(0..p.count, 0, range.clone());
            super::gpu_profile::record_draw(
                super::gpu_profile::DrawKind::Prepass,
                u64::from(p.count / 3),
                n,
            );
        }
        Ok(())
    }
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &self,
        pass: &mut w::RenderPass<'_>,
        model: &Arc<Mesh>,
        play: Option<agf_core::animation::Playback>,
        range: std::ops::Range<u32>,
        mode: Mode,
        transparent: bool,
        multibounce: bool,
        foliage_lighting: bool,
    ) -> Result<()> {
        let parts = &self.resident.get(self.mesh_handle(model)?)?.parts;
        let n = range.end.saturating_sub(range.start);
        let mut counted_inst = false;
        for p in parts {
            if mode == Mode::Diorama && p.blend != transparent {
                continue;
            }
            // Impostors need the depth attachment; the map pass has none (they are skipped).
            if p.impostor && mode == Mode::Map {
                continue;
            }
            if !counted_inst {
                let lod = if p.impostor { 3 } else { 0 };
                super::gpu_profile::record_world_instances(lod, n);
                counted_inst = true;
            }
            let kind = if mode == Mode::Map { 0 } else if p.blend { 2 } else { 1 };
            if p.impostor {
                pass.set_pipeline(
                    self.impostor
                        .selected()
                        .main
                        .select_foliage(multibounce, foliage_lighting),
                );
            } else if let Some(weather) = &p.weather {
                pass.set_pipeline(self.weather.pipeline(
                    p.weather_masks.is_some(),
                    kind,
                    multibounce,
                ));
                pass.set_bind_group(super::weather::GROUP, &weather.group, &[]);
            } else {
                pass.set_pipeline(
                    self.pipelines[kind].select_foliage(multibounce, foliage_lighting && p.foliage),
                );
            }
            pass.set_bind_group(
                0,
                self.palettes
                    .get(&pose_key(model, play))
                    .map_or(&self.camera, |p| &p.group),
                &[],
            );
            pass.set_bind_group(2, &self.lighting, &[]);
            pass.set_bind_group(1, &p.material, &[]);
            pass.set_vertex_buffer(2, p.vertices.slice(..));
            pass.set_index_buffer(p.indices.slice(..), w::IndexFormat::Uint32);
            pass.draw_indexed(0..p.count, 0, range.clone());
            super::gpu_profile::record_draw(
                super::gpu_profile::DrawKind::World,
                u64::from(p.count / 3),
                n,
            );
        }
        Ok(())
    }
}
