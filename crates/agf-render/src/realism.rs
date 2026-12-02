//! Realism core (ADR-018, docs/08 §8.3b items 1–4): a single-sample depth + normal prepass,
//! half-resolution GTAO with screen-space contact shadows, and sky image-based lighting baked from
//! the analytic outdoor sky. Everything is driven by [`Realism`] data and defaults to off, so
//! scenes that do not opt in render exactly as before.
use super::*;
use glam::{Mat4, Vec3};
use std::hash::{Hash, Hasher};

/// Half-res AO texture: r = ambient occlusion, g = contact shadow, b = view depth (m).
pub(crate) const AO_FORMAT: Format = Format::Rgba16Float;
/// Prepass normal target: world-space octahedral normal.
pub(crate) const PREPASS_NORMAL: Format = Format::Rg16Float;
pub(crate) const ENV_FORMAT: Format = Format::Rgba16Float;
/// Edge of the baked sky cube faces.
pub const ENV_SIZE: u32 = 128;
/// GGX-prefiltered mips in the sampled sky cube (roughness = mip / (ENV_MIPS - 1)).
pub const ENV_MIPS: u32 = 6;
/// Full mip chain of the unfiltered source cube (128 .. 1).
const SRC_MIPS: u32 = 8;
/// Source mip used for the SH9 projection (16x16 per face).
const SH_MIP: u32 = 3;

/// Realism-core switches and parameters (part of [`Atmosphere`]). All features default to off.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Realism {
    /// Half-resolution ground-truth ambient occlusion on ambient/indirect light only.
    pub gtao: bool,
    /// World-space GTAO search radius in metres.
    pub gtao_radius_m: f32,
    /// Exponent applied to the AO term (1 = physical).
    pub gtao_intensity: f32,
    /// View distance beyond which AO fades out (metres).
    pub gtao_max_distance_m: f32,
    /// Visibility-bitmask AO (Bevy v0.20.1 SSAO) with normal-aware spatial denoise; default off.
    pub vbao: bool,
    /// Assumed constant occluder thickness in metres for VBAO (Bevy default 0.25).
    pub vbao_thickness_m: f32,
    /// Jimenez 2016 multi-bounce diffuse AO; requires active VBAO and defaults off.
    pub ao_multibounce: bool,
    /// Screen-space contact shadows multiplied into the direct sun shadow term.
    pub contact_shadows: bool,
    /// Maximum contact-shadow ray length toward the sun (metres).
    pub contact_length_m: f32,
    /// Depth thickness an occluder is assumed to have (metres).
    pub contact_thickness_m: f32,
    /// View distance beyond which contact shadows fade out (metres; `0.0` = unbounded legacy).
    pub contact_max_distance_m: f32,
    /// Sky image-based lighting (SH9 diffuse + GGX-prefiltered specular) baked from the outdoor
    /// sky; replaces the two-colour hemisphere (which stays the fallback). Needs an outdoor sky.
    pub sky_ibl: bool,
    pub ibl_diffuse: f32,
    pub ibl_specular: f32,
}
impl Default for Realism {
    fn default() -> Self {
        Self {
            gtao: false,
            gtao_radius_m: 1.5,
            gtao_intensity: 1.0,
            gtao_max_distance_m: 250.0,
            vbao: false,
            vbao_thickness_m: 0.25,
            ao_multibounce: false,
            contact_shadows: false,
            contact_length_m: 0.6,
            contact_thickness_m: 0.35,
            contact_max_distance_m: 0.0,
            sky_ibl: false,
            ibl_diffuse: 1.0,
            ibl_specular: 1.0,
        }
    }
}
impl Realism {
    /// Every realism-core feature on with the default parameters.
    pub fn all() -> Self {
        Self {
            gtao: true,
            contact_shadows: true,
            sky_ibl: true,
            ..Self::default()
        }
    }
    pub(crate) fn needs_prepass(&self) -> bool {
        self.gtao || self.vbao || self.contact_shadows
    }
    pub(crate) fn hash_into(&self, h: &mut impl Hasher) {
        [self.gtao, self.contact_shadows, self.sky_ibl].hash(h);
        for v in [
            self.gtao_radius_m,
            self.gtao_intensity,
            self.gtao_max_distance_m,
            self.contact_length_m,
            self.contact_thickness_m,
            self.contact_max_distance_m,
            self.ibl_diffuse,
            self.ibl_specular,
        ] {
            v.to_bits().hash(h);
        }
        if self.vbao {
            // Preserve the legacy cache key when the optional settings have no effect.
            self.vbao.hash(h);
            self.vbao_thickness_m.to_bits().hash(h);
            self.ao_multibounce.hash(h);
        }
    }
}

// `RealismGpu.bits[0]`: named feature bits and the pass type (docs/08 §8.3i). Mirrored in
// `realism_types.wgsl`; `realism_bits_match_wgsl` checks both lists. A new realism switch takes
// a new bit here; never put a new meaning into a `flags` lane.
/// Probe-cascade GI is resolved this frame (P-3b, ADR-021).
pub(crate) const REALISM_GI_ON: u32 = 1 << 0;
/// Surface decals / weathering are active (D-1 / P-9).
#[allow(dead_code)] // allocated for a pass/feature that has not landed yet
pub(crate) const REALISM_SURFACE_ON: u32 = 1 << 1;
/// A curvature / concavity term is available to material shaders (D-1 / P-9).
#[allow(dead_code)] // allocated for a pass/feature that has not landed yet
pub(crate) const REALISM_CURVATURE_ON: u32 = 1 << 2;
/// Bits 4–5: what kind of pass reads this uniform (one value, not independent bits).
pub(crate) const REALISM_PASS_SHIFT: u32 = 4;
pub(crate) const REALISM_PASS_MASK: u32 = 0b11 << REALISM_PASS_SHIFT;
/// The player / capture frame (the same draw path for both).
pub(crate) const REALISM_PASS_MAIN: u32 = 0 << REALISM_PASS_SHIFT;
/// Planar reflection pass (water, D-2).
#[allow(dead_code)] // allocated for a pass/feature that has not landed yet
pub(crate) const REALISM_PASS_PLANAR: u32 = 1 << REALISM_PASS_SHIFT;
/// GI bake: terrain voxel raster and probe trace. No screen-space inputs are valid.
pub(crate) const REALISM_PASS_GI_BAKE: u32 = 2 << REALISM_PASS_SHIFT;
/// Offline environment / probe capture (cube faces); not the player screenshot path.
#[allow(dead_code)] // allocated for a pass/feature that has not landed yet
pub(crate) const REALISM_PASS_CAPTURE: u32 = 3 << REALISM_PASS_SHIFT;
/// Bits that no feature owns yet: bit 3 and bits 6–31 (`bits[1..4]` are reserved whole).
#[allow(dead_code)] // allocated for a pass/feature that has not landed yet
pub(crate) const REALISM_RESERVED_MASK: u32 =
    !(REALISM_GI_ON | REALISM_SURFACE_ON | REALISM_CURVATURE_ON | REALISM_PASS_MASK);

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct RealismGpu {
    /// x = screen AO, y = contact shadows, z = sky IBL; w is retired (was P-3b GI; always 0).
    flags: [u32; 4],
    /// w is consumed only by the VBAO module: assumed occluder thickness (m).
    ao: [f32; 4],
    contact: [f32; 4],
    ibl: [f32; 4],
    origin: [f32; 4],
    forward: [f32; 4],
    viewport: [f32; 4],
    screen: [f32; 4],
    sun: [f32; 4],
    /// x = `REALISM_*` bits (features + pass type); yzw reserved (0).
    bits: [u32; 4],
}
const _: () = assert!(size_of::<RealismGpu>() == 160);

/// What the main pass may use this frame.
#[derive(Clone, Copy, Default)]
pub(crate) struct ActiveFeatures {
    pub ao: bool,
    pub vbao: bool,
    pub contact: bool,
    pub ibl: bool,
    /// Probe-cascade GI resolved in the GTAO pass (ADR-021), with its specular occlusion.
    pub gi: Option<f32>,
    /// Prepass curvature cavity in the AO texture's alpha (surface weathering, §8.3e).
    pub cavity: bool,
    /// Surface weathering or decals are active this frame (`REALISM_SURFACE_ON`).
    pub surface: bool,
}

/// Per-target screen-space resources (allocated only once a scene enables AO/contact shadows).
pub(crate) struct ScreenTargets {
    size: [u32; 2],
    pub depth: w::TextureView,
    pub normal: w::TextureView,
    ao_raw: w::TextureView,
    pub ao_blur: w::TextureView,
    /// Half-res probe GI (rgb bounce, a sky visibility), second target of the GTAO pass.
    pub gi_half: w::TextureView,
    ao_group: w::BindGroup,
    blur_group: w::BindGroup,
    vbao_groups: Option<(w::BindGroup, w::BindGroup)>,
}

struct VbaoPipelines {
    resolve: w::RenderPipeline,
    denoise: w::RenderPipeline,
    gi_layout: w::BindGroupLayout,
}

impl VbaoPipelines {
    fn deferred(
        d: &w::Device,
        source: String,
        cache: Option<&w::PipelineCache>,
    ) -> super::lazy::LazyPipeline<Self> {
        let d = d.clone();
        let cache = cache.cloned();
        super::lazy::LazyPipeline::new("VBAO resolve and denoise pipelines", move || {
            let module = d.create_shader_module(w::ShaderModuleDescriptor {
                label: Some("VBAO resolve and denoise"),
                source: w::ShaderSource::Wgsl(source.as_str().into()),
            });
            let resolve = fullscreen_pipeline_mrt(
                &d,
                &module,
                "vbao_fs",
                &[AO_FORMAT, AO_FORMAT],
                cache.as_ref(),
            );
            let denoise =
                fullscreen_pipeline(&d, &module, "vbao_blur_fs", AO_FORMAT, cache.as_ref());
            let gi_layout = resolve.get_bind_group_layout(1);
            Self {
                resolve,
                denoise,
                gi_layout,
            }
        })
    }
}

pub(crate) struct RealismPass {
    gtao_pipe: w::RenderPipeline,
    vbao: super::lazy::LazyPipeline<VbaoPipelines>,
    blur_pipe: w::RenderPipeline,
    downsample_pipe: w::RenderPipeline,
    prefilter_pipe: w::RenderPipeline,
    sh_pipe: w::ComputePipeline,
    pub targets: Option<ScreenTargets>,
    /// Scene colour before water (allocated once a scene enables water SSR/refraction).
    pub scene_copy: Option<SceneCopy>,
    copy_down_pipe: w::RenderPipeline,
    copy_sampler: w::Sampler,
    /// `[mip][face]` render views of the unfiltered sky cube.
    src_faces: Vec<Vec<w::TextureView>>,
    /// Bind group sampling source mip `m` (single-mip cube view) for the downsample to `m + 1`.
    downsample_groups: Vec<w::BindGroup>,
    prefilter_group: w::BindGroup,
    sh_group: w::BindGroup,
    /// `[mip][face]` render views of the prefiltered cube owned by `Lights`.
    env_faces: Vec<Vec<w::TextureView>>,
    ibl_key: Option<u64>,
    last_uniform: Option<RealismGpu>,
    #[cfg(feature = "shader-hot")]
    src: w::Texture,
    #[cfg(feature = "shader-hot")]
    sampler: w::Sampler,
}

fn cube_face_views(tex: &w::Texture, mips: u32) -> Vec<Vec<w::TextureView>> {
    (0..mips)
        .map(|m| {
            (0..6)
                .map(|f| {
                    tex.create_view(&w::TextureViewDescriptor {
                        label: Some("cube face"),
                        dimension: Some(w::TextureViewDimension::D2),
                        base_mip_level: m,
                        mip_level_count: Some(1),
                        base_array_layer: f,
                        array_layer_count: Some(1),
                        ..Default::default()
                    })
                })
                .collect()
        })
        .collect()
}

fn fullscreen_pipeline_mrt(
    d: &w::Device,
    module: &w::ShaderModule,
    fragment: &str,
    formats: &[Format],
    cache: Option<&w::PipelineCache>,
) -> w::RenderPipeline {
    let targets: Vec<_> = formats
        .iter()
        .map(|&format| {
            Some(w::ColorTargetState {
                format,
                blend: None,
                write_mask: w::ColorWrites::ALL,
            })
        })
        .collect();
    d.create_counted_render_pipeline(&w::RenderPipelineDescriptor {
        label: Some(fragment),
        layout: None,
        vertex: w::VertexState {
            module,
            entry_point: Some("fullscreen_vs"),
            buffers: &[],
            compilation_options: Default::default(),
        },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(w::FragmentState {
            module,
            entry_point: Some(fragment),
            compilation_options: Default::default(),
            targets: &targets,
        }),
        multiview_mask: None,
        cache,
    })
}

fn fullscreen_pipeline(
    d: &w::Device,
    module: &w::ShaderModule,
    fragment: &str,
    format: Format,
    cache: Option<&w::PipelineCache>,
) -> w::RenderPipeline {
    d.create_counted_render_pipeline(&w::RenderPipelineDescriptor {
        label: Some(fragment),
        layout: None,
        vertex: w::VertexState {
            module,
            entry_point: Some("fullscreen_vs"),
            buffers: &[],
            compilation_options: Default::default(),
        },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(w::FragmentState {
            module,
            entry_point: Some(fragment),
            compilation_options: Default::default(),
            targets: &[Some(w::ColorTargetState {
                format,
                blend: None,
                write_mask: w::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache,
    })
}

fn single_pass<'a>(
    enc: &'a mut w::CommandEncoder,
    label: &str,
    view: &w::TextureView,
    timestamp_writes: Option<w::RenderPassTimestampWrites<'_>>,
) -> w::RenderPass<'a> {
    enc.begin_render_pass(&w::RenderPassDescriptor {
        label: Some(label),
        timestamp_writes,
        color_attachments: &[Some(w::RenderPassColorAttachment {
            view,
            resolve_target: None,
            depth_slice: None,
            ops: w::Operations {
                load: w::LoadOp::Clear(w::Color::BLACK),
                store: w::StoreOp::Store,
            },
        })],
        ..Default::default()
    })
}

fn ao_resolve_group(
    d: &w::Device,
    layout: &w::BindGroupLayout,
    camera: &w::Buffer,
    lights: &lighting::Lights,
    depth: &w::TextureView,
    normal: &w::TextureView,
) -> w::BindGroup {
    d.create_bind_group(&w::BindGroupDescriptor {
        label: Some("AO resolve inputs"),
        layout,
        entries: &[
            w::BindGroupEntry {
                binding: 0,
                resource: camera.as_entire_binding(),
            },
            w::BindGroupEntry {
                binding: 1,
                resource: lights.realism_uniform.as_entire_binding(),
            },
            w::BindGroupEntry {
                binding: 2,
                resource: w::BindingResource::TextureView(depth),
            },
            w::BindGroupEntry {
                binding: 3,
                resource: w::BindingResource::TextureView(normal),
            },
            w::BindGroupEntry {
                binding: 10,
                resource: lights.sh_buffer.as_entire_binding(),
            },
        ],
    })
}

impl RealismPass {
    pub fn new(d: &w::Device, lights: &lighting::Lights, cache: Option<&w::PipelineCache>) -> Self {
        let module = d.create_shader_module(w::ShaderModuleDescriptor {
            label: Some("realism core"),
            source: w::ShaderSource::Wgsl(
                crate::shader_hot::cold_source(crate::shader_hot::ShaderUnit::Realism)
                    .into_single_source()
                    .into(),
            ),
        });
        let gtao_pipe = fullscreen_pipeline_mrt(d, &module, "gtao_fs", &[AO_FORMAT, AO_FORMAT], cache);
        let blur_pipe = fullscreen_pipeline(d, &module, "blur_fs", AO_FORMAT, cache);
        let vbao = VbaoPipelines::deferred(d, super::shader_hot::cold_vbao_source(), cache);
        let downsample_pipe = fullscreen_pipeline(d, &module, "downsample_fs", ENV_FORMAT, cache);
        let prefilter_pipe = fullscreen_pipeline(d, &module, "prefilter_fs", ENV_FORMAT, cache);
        let copy_down_pipe = fullscreen_pipeline(d, &module, "copy_down_fs", LINEAR, cache);
        let copy_sampler = d.create_sampler(&w::SamplerDescriptor {
            label: Some("scene copy downsample"),
            mag_filter: w::FilterMode::Linear,
            min_filter: w::FilterMode::Linear,
            ..Default::default()
        });
        let sh_pipe = d.create_counted_compute_pipeline(&w::ComputePipelineDescriptor {
            label: Some("sky SH9 projection"),
            layout: None,
            module: &module,
            entry_point: Some("sh_project"),
            compilation_options: Default::default(),
            cache,
        });
        let src = d.create_texture(&w::TextureDescriptor {
            label: Some("sky IBL source cube"),
            size: w::Extent3d {
                width: ENV_SIZE,
                height: ENV_SIZE,
                depth_or_array_layers: 6,
            },
            mip_level_count: SRC_MIPS,
            sample_count: 1,
            dimension: w::TextureDimension::D2,
            format: ENV_FORMAT,
            usage: Usage::TEXTURE_BINDING | Usage::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let sampler = d.create_sampler(&w::SamplerDescriptor {
            label: Some("sky IBL bake"),
            mag_filter: w::FilterMode::Linear,
            min_filter: w::FilterMode::Linear,
            mipmap_filter: w::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let cube_group = |pipe: &w::RenderPipeline, view: &w::TextureView| {
            d.create_bind_group(&w::BindGroupDescriptor {
                label: Some("sky IBL source"),
                layout: &pipe.get_bind_group_layout(0),
                entries: &[
                    w::BindGroupEntry {
                        binding: 5,
                        resource: w::BindingResource::TextureView(view),
                    },
                    w::BindGroupEntry {
                        binding: 6,
                        resource: w::BindingResource::Sampler(&sampler),
                    },
                ],
            })
        };
        let downsample_groups = (0..SRC_MIPS - 1)
            .map(|m| {
                let view = src.create_view(&w::TextureViewDescriptor {
                    dimension: Some(w::TextureViewDimension::Cube),
                    base_mip_level: m,
                    mip_level_count: Some(1),
                    ..Default::default()
                });
                cube_group(&downsample_pipe, &view)
            })
            .collect();
        let full_src = src.create_view(&w::TextureViewDescriptor {
            dimension: Some(w::TextureViewDimension::Cube),
            ..Default::default()
        });
        let prefilter_group = cube_group(&prefilter_pipe, &full_src);
        let sh_faces = src.create_view(&w::TextureViewDescriptor {
            dimension: Some(w::TextureViewDimension::D2Array),
            base_mip_level: SH_MIP,
            mip_level_count: Some(1),
            ..Default::default()
        });
        let sh_group = d.create_bind_group(&w::BindGroupDescriptor {
            label: Some("sky SH9"),
            layout: &sh_pipe.get_bind_group_layout(0),
            entries: &[
                w::BindGroupEntry {
                    binding: 7,
                    resource: w::BindingResource::TextureView(&sh_faces),
                },
                w::BindGroupEntry {
                    binding: 8,
                    resource: lights.sh_buffer.as_entire_binding(),
                },
            ],
        });
        Self {
            gtao_pipe,
            vbao,
            blur_pipe,
            downsample_pipe,
            prefilter_pipe,
            sh_pipe,
            targets: None,
            scene_copy: None,
            copy_down_pipe,
            copy_sampler,
            src_faces: cube_face_views(&src, SRC_MIPS),
            downsample_groups,
            prefilter_group,
            sh_group,
            env_faces: cube_face_views(&lights.env_texture, ENV_MIPS),
            ibl_key: None,
            last_uniform: None,
            #[cfg(feature = "shader-hot")]
            src,
            #[cfg(feature = "shader-hot")]
            sampler,
        }
    }

    #[cfg(feature = "shader-hot")]
    pub fn rebuild_pipelines(
        &mut self,
        d: &w::Device,
        module: &w::ShaderModule,
        vbao_source: String,
        lights: &lighting::Lights,
        cache: Option<&w::PipelineCache>,
    ) {
        self.gtao_pipe = fullscreen_pipeline_mrt(d, module, "gtao_fs", &[AO_FORMAT, AO_FORMAT], cache);
        self.vbao = VbaoPipelines::deferred(d, vbao_source, cache);
        self.blur_pipe = fullscreen_pipeline(d, module, "blur_fs", AO_FORMAT, cache);
        self.downsample_pipe = fullscreen_pipeline(d, module, "downsample_fs", ENV_FORMAT, cache);
        self.prefilter_pipe = fullscreen_pipeline(d, module, "prefilter_fs", ENV_FORMAT, cache);
        self.copy_down_pipe = fullscreen_pipeline(d, module, "copy_down_fs", LINEAR, cache);
        self.sh_pipe = d.create_counted_compute_pipeline(&w::ComputePipelineDescriptor {
            label: Some("sky SH9 projection"),
            layout: None,
            module,
            entry_point: Some("sh_project"),
            compilation_options: Default::default(),
            cache,
        });
        let cube_group = |pipe: &w::RenderPipeline, view: &w::TextureView| {
            d.create_bind_group(&w::BindGroupDescriptor {
                label: Some("sky IBL source"),
                layout: &pipe.get_bind_group_layout(0),
                entries: &[
                    w::BindGroupEntry {
                        binding: 5,
                        resource: w::BindingResource::TextureView(view),
                    },
                    w::BindGroupEntry {
                        binding: 6,
                        resource: w::BindingResource::Sampler(&self.sampler),
                    },
                ],
            })
        };
        self.downsample_groups = (0..SRC_MIPS - 1)
            .map(|m| {
                let view = self.src.create_view(&w::TextureViewDescriptor {
                    dimension: Some(w::TextureViewDimension::Cube),
                    base_mip_level: m,
                    mip_level_count: Some(1),
                    ..Default::default()
                });
                cube_group(&self.downsample_pipe, &view)
            })
            .collect();
        let full_src = self.src.create_view(&w::TextureViewDescriptor {
            dimension: Some(w::TextureViewDimension::Cube),
            ..Default::default()
        });
        self.prefilter_group = cube_group(&self.prefilter_pipe, &full_src);
        let sh_faces = self.src.create_view(&w::TextureViewDescriptor {
            dimension: Some(w::TextureViewDimension::D2Array),
            base_mip_level: SH_MIP,
            mip_level_count: Some(1),
            ..Default::default()
        });
        self.sh_group = d.create_bind_group(&w::BindGroupDescriptor {
            label: Some("sky SH9"),
            layout: &self.sh_pipe.get_bind_group_layout(0),
            entries: &[
                w::BindGroupEntry {
                    binding: 7,
                    resource: w::BindingResource::TextureView(&sh_faces),
                },
                w::BindGroupEntry {
                    binding: 8,
                    resource: lights.sh_buffer.as_entire_binding(),
                },
            ],
        });
        self.targets = None;
        self.scene_copy = None;
        self.ibl_key = None;
    }

    /// Allocate the prepass/AO targets for `size`. Returns true when the AO view changed (the
    /// lighting bind groups must then be rebuilt).
    pub fn ensure_targets(
        &mut self,
        d: &w::Device,
        size: [u32; 2],
        camera: &w::Buffer,
        lights: &lighting::Lights,
    ) -> bool {
        if self.targets.as_ref().is_some_and(|t| t.size == size) {
            return false;
        }
        let half = [size[0].div_ceil(2), size[1].div_ceil(2)];
        let view = |s, f, u, l| texture(d, s, f, u, l).create_view(&Default::default());
        let rt = Usage::RENDER_ATTACHMENT | Usage::TEXTURE_BINDING;
        // COPY_SRC: the temporal stage keeps this frame's depth for disocclusion tests.
        let depth = view(size, DEPTH, rt | Usage::COPY_SRC, "prepass depth");
        let normal = view(size, PREPASS_NORMAL, rt, "prepass normal");
        let ao_raw = view(half, AO_FORMAT, rt, "GTAO raw");
        let ao_blur = view(half, AO_FORMAT, rt, "GTAO blurred");
        let gi_half = view(half, AO_FORMAT, rt, "GI half-res resolve");
        let ao_group = ao_resolve_group(
            d,
            &self.gtao_pipe.get_bind_group_layout(0),
            camera,
            lights,
            &depth,
            &normal,
        );
        let blur_group = d.create_bind_group(&w::BindGroupDescriptor {
            label: Some("GTAO blur"),
            layout: &self.blur_pipe.get_bind_group_layout(0),
            entries: &[w::BindGroupEntry {
                binding: 4,
                resource: w::BindingResource::TextureView(&ao_raw),
            }],
        });
        self.targets = Some(ScreenTargets {
            size,
            depth,
            normal,
            ao_raw,
            ao_blur,
            gi_half,
            ao_group,
            blur_group,
            vbao_groups: None,
        });
        true
    }

    /// Write the realism uniform for this frame (skipped when unchanged).
    #[allow(clippy::too_many_arguments)]
    pub fn write_uniform(
        &mut self,
        q: &w::Queue,
        lights: &lighting::Lights,
        settings: &Realism,
        active: ActiveFeatures,
        camera: &Camera,
        viewport: [u32; 4],
        size: [u32; 2],
        temporal: [f32; 2],
    ) {
        let [x, y, width, height] = viewport.map(|v| v as f32);
        let clip = Mat4::from_cols_array(&camera.matrix());
        let inv = clip.inverse();
        let near_c = inv.project_point3(Vec3::new(0.0, 0.0, 0.0));
        let far_c = inv.project_point3(Vec3::new(0.0, 0.0, 1.0));
        let forward = (far_c - near_c).normalize_or(Vec3::NEG_Z);
        let perspective = camera.eye[3] > 0.5;
        let origin = if perspective {
            Vec3::new(camera.eye[0], camera.eye[1], camera.eye[2])
        } else {
            near_c
        };
        // Screen pixels covered by one metre across the view at depth 1 (perspective) or anywhere
        // (orthographic), measured along the screen x axis.
        let right = (inv.project_point3(Vec3::new(1.0, 0.0, 0.5))
            - inv.project_point3(Vec3::new(-1.0, 0.0, 0.5)))
        .normalize_or(Vec3::X);
        let a = origin + forward;
        let pa = clip.project_point3(a);
        let pb = clip.project_point3(a + right * 0.01);
        let px_per_m = ((pb.x - pa.x) * 0.5 * width).abs() / 0.01;
        let sun = lights.sun_dir;
        let gpu = RealismGpu {
            flags: [
                u32::from(active.ao),
                u32::from(active.contact),
                u32::from(active.ibl),
                // Lane w retired (§8.3i); curvature rides on REALISM_CURVATURE_ON.
                0,
            ],
            ao: [
                settings.gtao_radius_m.max(0.01),
                settings.gtao_intensity.max(0.0),
                settings.gtao_max_distance_m.max(1.0),
                if active.vbao {
                    settings.vbao_thickness_m.max(0.01)
                } else {
                    0.0
                },
            ],
            contact: [
                settings.contact_length_m.max(0.0),
                settings.contact_thickness_m.max(0.001),
                temporal[0],
                temporal[1],
            ],
            ibl: [
                settings.ibl_diffuse.max(0.0),
                settings.ibl_specular.max(0.0),
                (ENV_MIPS - 1) as f32,
                active.gi.unwrap_or(0.0),
            ],
            origin: [origin.x, origin.y, origin.z, f32::from(perspective)],
            forward: [forward.x, forward.y, forward.z, px_per_m],
            viewport: [x, y, width, height],
            screen: [
                size[0] as f32,
                size[1] as f32,
                size[0].div_ceil(2) as f32,
                size[1].div_ceil(2) as f32,
            ],
            sun: [sun[0], sun[1], sun[2], settings.contact_max_distance_m.max(0.0)],
            bits: [
                if active.gi.is_some() { REALISM_GI_ON } else { 0 }
                    | if active.surface { REALISM_SURFACE_ON } else { 0 }
                    | if active.cavity { REALISM_CURVATURE_ON } else { 0 }
                    | REALISM_PASS_MAIN,
                0,
                0,
                0,
            ],
        };
        if self.last_uniform != Some(gpu) {
            q.write_buffer(&lights.realism_uniform, 0, bytemuck::bytes_of(&gpu));
            // The GI bake (terrain voxel raster, probe trace) sees the same frame with its own
            // pass type, so screen-space consumers can tell it apart.
            let mut bake = gpu;
            bake.bits[0] = (bake.bits[0] & !REALISM_PASS_MASK) | REALISM_PASS_GI_BAKE;
            q.write_buffer(&lights.realism_bake_uniform, 0, bytemuck::bytes_of(&bake));
            self.last_uniform = Some(gpu);
        }
    }

    /// Prepare ON-only bindings once per screen target, after its textures exist.
    pub fn prepare_vbao(
        &mut self,
        d: &w::Device,
        camera: &w::Buffer,
        lights: &lighting::Lights,
    ) -> &w::BindGroupLayout {
        let pipes = self.vbao.get();
        let t = self.targets.as_mut().expect("VBAO screen targets");
        t.vbao_groups.get_or_insert_with(|| {
            let resolve = ao_resolve_group(
                d,
                &pipes.resolve.get_bind_group_layout(0),
                camera,
                lights,
                &t.depth,
                &t.normal,
            );
            let vbao_blur_group = d.create_bind_group(&w::BindGroupDescriptor {
                label: Some("VBAO denoise"),
                layout: &pipes.denoise.get_bind_group_layout(0),
                entries: &[
                    w::BindGroupEntry {
                        binding: 1,
                        resource: lights.realism_uniform.as_entire_binding(),
                    },
                    w::BindGroupEntry {
                        binding: 3,
                        resource: w::BindingResource::TextureView(&t.normal),
                    },
                    w::BindGroupEntry {
                        binding: 4,
                        resource: w::BindingResource::TextureView(&t.ao_raw),
                    },
                ],
            });
            (resolve, vbao_blur_group)
        });
        &pipes.gi_layout
    }

    /// Half-res GTAO + contact shadows from the prepass, then the bilateral blur.
    pub fn encode_gtao(
        &self,
        enc: &mut w::CommandEncoder,
        gi_group: &w::BindGroup,
        use_vbao: bool,
        profiler: Option<&mut timing::PassProfiler>,
    ) {
        let Some(t) = &self.targets else {
            return;
        };
        let (resolve, resolve_group, blur, blur_group) = if use_vbao {
            let pipes = self.vbao.get();
            let (resolve_group, denoise_group) = t.vbao_groups.as_ref().expect("VBAO prepared");
            (&pipes.resolve, resolve_group, &pipes.denoise, denoise_group)
        } else {
            (&self.gtao_pipe, &t.ao_group, &self.blur_pipe, &t.blur_group)
        };
        let (scope, scope_blur, profiler) = match profiler {
            Some(p) => {
                let s = p.scope("gtao");
                let sb = p.scope("gtao_blur");
                (s, sb, Some(&*p))
            }
            None => (None, None, None),
        };
        {
            let target = |view| {
                Some(w::RenderPassColorAttachment {
                    view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: w::Operations {
                        load: w::LoadOp::Clear(w::Color::BLACK),
                        store: w::StoreOp::Store,
                    },
                })
            };
            let mut pass = enc.begin_render_pass(&w::RenderPassDescriptor {
                label: Some("GTAO + contact shadows + GI resolve"),
                timestamp_writes: profiler.and_then(|p| p.writes(scope)),
                color_attachments: &[target(&t.ao_raw), target(&t.gi_half)],
                ..Default::default()
            });
            pass.set_pipeline(resolve);
            pass.set_bind_group(0, resolve_group, &[]);
            pass.set_bind_group(1, gi_group, &[]);
            pass.draw(0..3, 0..1);
            super::gpu_profile::record_draw(super::gpu_profile::DrawKind::Post, 1, 1);
        }
        let mut pass = single_pass(
            enc,
            "GTAO blur",
            &t.ao_blur,
            profiler.and_then(|p| p.writes(scope_blur)),
        );
        pass.set_pipeline(blur);
        pass.set_bind_group(0, blur_group, &[]);
        pass.draw(0..3, 0..1);
        super::gpu_profile::record_draw(super::gpu_profile::DrawKind::Post, 1, 1);
    }

    pub fn gtao_gi_layout(&self) -> w::BindGroupLayout {
        self.gtao_pipe.get_bind_group_layout(1)
    }

    /// Reset cross-frame realism caches (baked sky IBL key and cached uniform) for a brand-new
    /// resident request. Screen-space prepass/GTAO/blur/scene-copy targets have no temporal
    /// history and are cleared (`LoadOp::Clear`) on every frame.
    pub fn reset_for_new_request(&mut self) {
        self.ibl_key = None;
        self.last_uniform = None;
    }

    pub fn ibl_valid(&self, key: u64) -> bool {
        self.ibl_key == Some(key)
    }

    /// Bake the sky into the source cube (`draw_face` renders one face), build its mip chain,
    /// GGX-prefilter into the lighting cube and project SH9 irradiance.
    pub fn bake_ibl(
        &mut self,
        enc: &mut w::CommandEncoder,
        key: u64,
        mut profiler: Option<&mut timing::PassProfiler>,
        mut draw_face: impl FnMut(&mut w::RenderPass<'_>, u32),
    ) {
        let scope = profiler.as_mut().and_then(|p| p.scope("ibl_bake"));
        let begin_ts = scope.map(|(b, _)| b);
        let end_ts = scope.map(|(_, e)| e);
        for f in 0..6u32 {
            let ts = if f == 0 {
                profiler.as_ref().zip(begin_ts).map(|(p, b)| w::RenderPassTimestampWrites {
                    query_set: &p.queries,
                    beginning_of_pass_write_index: Some(b),
                    end_of_pass_write_index: None,
                })
            } else {
                None
            };
            let mut pass = single_pass(enc, "sky IBL face", &self.src_faces[0][f as usize], ts);
            draw_face(&mut pass, f);
            super::gpu_profile::record_draw(super::gpu_profile::DrawKind::Post, 1, 1);
        }
        for m in 1..SRC_MIPS {
            for f in 0..6u32 {
                let mut pass = single_pass(
                    enc,
                    "sky IBL downsample",
                    &self.src_faces[m as usize][f as usize],
                    None,
                );
                pass.set_pipeline(&self.downsample_pipe);
                pass.set_bind_group(0, &self.downsample_groups[(m - 1) as usize], &[]);
                let inst = f + 6 * m;
                pass.draw(0..3, inst..inst + 1);
                super::gpu_profile::record_draw(super::gpu_profile::DrawKind::Post, 1, 1);
            }
        }
        for m in 0..ENV_MIPS {
            for f in 0..6u32 {
                let mut pass = single_pass(
                    enc,
                    "sky IBL prefilter",
                    &self.env_faces[m as usize][f as usize],
                    None,
                );
                pass.set_pipeline(&self.prefilter_pipe);
                pass.set_bind_group(0, &self.prefilter_group, &[]);
                let inst = f + 6 * m;
                pass.draw(0..3, inst..inst + 1);
                super::gpu_profile::record_draw(super::gpu_profile::DrawKind::Post, 1, 1);
            }
        }
        let mut pass = enc.begin_compute_pass(&w::ComputePassDescriptor {
            label: Some("sky SH9"),
            timestamp_writes: profiler.as_ref().zip(end_ts).map(|(p, e)| w::ComputePassTimestampWrites {
                query_set: &p.queries,
                beginning_of_pass_write_index: None,
                end_of_pass_write_index: Some(e),
            }),
        });
        pass.set_pipeline(&self.sh_pipe);
        pass.set_bind_group(0, &self.sh_group, &[]);
        pass.dispatch_workgroups(9, 1, 1);
        drop(pass);
        self.ibl_key = Some(key);
    }
}

/// Mips in the scene colour copy sampled by water (full res .. 1/8).
pub(crate) const SCENE_COPY_MIPS: u32 = 4;

/// Copy of the HDR scene colour taken after opaque geometry, terrain and sky and before
/// translucent parts and water (docs/08 §8.3b item 5), with a short box-filtered mip chain.
pub(crate) struct SceneCopy {
    size: [u32; 2],
    pub texture: w::Texture,
    /// All mips (water samples this).
    pub view: w::TextureView,
    /// Single-mip render/resolve views.
    mips: Vec<w::TextureView>,
    /// Bind group sampling mip `m` for the downsample into `m + 1`.
    down_groups: Vec<w::BindGroup>,
    down_pipe: w::RenderPipeline,
}

impl SceneCopy {
    pub fn mip0(&self) -> &w::TextureView {
        &self.mips[0]
    }

    /// Build mips 1.. from mip 0 (written by the resolve or a texture copy).
    pub fn encode_mips(&self, enc: &mut w::CommandEncoder) {
        for m in 1..self.mips.len() {
            let mut pass = single_pass(enc, "scene copy mip", &self.mips[m], None);
            pass.set_pipeline(&self.down_pipe);
            pass.set_bind_group(0, &self.down_groups[m - 1], &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

impl RealismPass {
    /// Allocate the scene colour copy for `size`. Returns true when it was (re)created.
    pub fn ensure_scene_copy(&mut self, d: &w::Device, size: [u32; 2]) -> bool {
        if self.scene_copy.as_ref().is_some_and(|c| c.size == size) {
            return false;
        }
        let mips = SCENE_COPY_MIPS.min(32 - size[0].max(size[1]).leading_zeros());
        let texture = d.create_texture(&w::TextureDescriptor {
            label: Some("scene colour copy"),
            size: w::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: mips,
            sample_count: 1,
            dimension: w::TextureDimension::D2,
            format: LINEAR,
            usage: Usage::RENDER_ATTACHMENT | Usage::TEXTURE_BINDING | Usage::COPY_DST,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let mip_views: Vec<_> = (0..mips)
            .map(|m| {
                texture.create_view(&w::TextureViewDescriptor {
                    label: Some("scene copy mip"),
                    base_mip_level: m,
                    mip_level_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        let layout = self.copy_down_pipe.get_bind_group_layout(0);
        let down_groups = mip_views[..mip_views.len() - 1]
            .iter()
            .map(|v| {
                d.create_bind_group(&w::BindGroupDescriptor {
                    label: Some("scene copy downsample"),
                    layout: &layout,
                    entries: &[
                        w::BindGroupEntry {
                            binding: 6,
                            resource: w::BindingResource::Sampler(&self.copy_sampler),
                        },
                        w::BindGroupEntry {
                            binding: 9,
                            resource: w::BindingResource::TextureView(v),
                        },
                    ],
                })
            })
            .collect();
        self.scene_copy = Some(SceneCopy {
            size,
            texture,
            view,
            mips: mip_views,
            down_groups,
            down_pipe: self.copy_down_pipe.clone(),
        });
        true
    }
}

/// Prepass pipeline: the caller's vertex stage, a fragment writing the octahedral normal, single
/// sample depth (LessEqual, write).
#[allow(clippy::too_many_arguments)]
pub(crate) fn prepass_pipeline(
    d: &w::Device,
    layout: Option<&w::PipelineLayout>,
    module: &w::ShaderModule,
    vertex: &str,
    fragment: &str,
    buffers: &[Option<w::VertexBufferLayout<'_>>],
    cull_mode: Option<w::Face>,
    cache: Option<&w::PipelineCache>,
) -> w::RenderPipeline {
    prepass_pipeline_with_vertex_constants(
        d, layout, module, vertex, fragment, buffers, cull_mode, &[], cache,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn prepass_pipeline_with_vertex_constants(
    d: &w::Device,
    layout: Option<&w::PipelineLayout>,
    module: &w::ShaderModule,
    vertex: &str,
    fragment: &str,
    buffers: &[Option<w::VertexBufferLayout<'_>>],
    cull_mode: Option<w::Face>,
    constants: &[(&str, f64)],
    cache: Option<&w::PipelineCache>,
) -> w::RenderPipeline {
    d.create_counted_render_pipeline(&w::RenderPipelineDescriptor {
        label: Some(fragment),
        layout,
        vertex: w::VertexState {
            module,
            entry_point: Some(vertex),
            buffers,
            compilation_options: w::PipelineCompilationOptions { constants, ..Default::default() },
        },
        primitive: w::PrimitiveState {
            cull_mode,
            ..Default::default()
        },
        depth_stencil: Some(w::DepthStencilState {
            format: DEPTH,
            depth_write_enabled: Some(true),
            depth_compare: Some(w::CompareFunction::LessEqual),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: Some(w::FragmentState {
            module,
            entry_point: Some(fragment),
            compilation_options: Default::default(),
            targets: &[Some(w::ColorTargetState {
                format: PREPASS_NORMAL,
                blend: None,
                write_mask: w::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use wgpu::naga;

    const RUST_BITS: [(&str, u32); 10] = [
        ("REALISM_GI_ON", REALISM_GI_ON),
        ("REALISM_SURFACE_ON", REALISM_SURFACE_ON),
        ("REALISM_CURVATURE_ON", REALISM_CURVATURE_ON),
        ("REALISM_PASS_SHIFT", REALISM_PASS_SHIFT),
        ("REALISM_PASS_MASK", REALISM_PASS_MASK),
        ("REALISM_PASS_MAIN", REALISM_PASS_MAIN),
        ("REALISM_PASS_PLANAR", REALISM_PASS_PLANAR),
        ("REALISM_PASS_GI_BAKE", REALISM_PASS_GI_BAKE),
        ("REALISM_PASS_CAPTURE", REALISM_PASS_CAPTURE),
        ("REALISM_RESERVED_MASK", REALISM_RESERVED_MASK),
    ];

    /// `realism_types.wgsl` as naga sees it (with the `realism` uniform its helpers read).
    fn wgsl_module() -> naga::Module {
        let src = format!(
            "{}\n@group(0) @binding(0) var<uniform> realism: RealismGpu;\n",
            include_str!("realism_types.wgsl")
        );
        let module = naga::front::wgsl::parse_str(&src).expect("realism_types.wgsl parses");
        naga::valid::Validator::new(Default::default(), naga::valid::Capabilities::empty())
            .validate(&module)
            .expect("realism_types.wgsl validates");
        module
    }

    #[test]
    fn realism_bits_match_wgsl() {
        let module = wgsl_module();
        let mut wgsl: Vec<(String, u32)> = module
            .constants
            .iter()
            .filter_map(|(_, c)| {
                let name = c.name.clone()?;
                name.starts_with("REALISM_").then(|| {
                    match module.global_expressions[c.init] {
                        naga::Expression::Literal(naga::Literal::U32(v)) => (name, v),
                        ref e => panic!("{name} is not a u32 literal: {e:?}"),
                    }
                })
            })
            .collect();
        wgsl.sort();
        let mut rust: Vec<(String, u32)> = RUST_BITS
            .iter()
            .map(|&(n, v)| (n.to_string(), v))
            .collect();
        rust.sort();
        assert_eq!(wgsl, rust, "REALISM_* constants differ between realism.rs and realism_types.wgsl");
    }

    #[test]
    fn realism_bits_are_disjoint() {
        let features = [REALISM_GI_ON, REALISM_SURFACE_ON, REALISM_CURVATURE_ON];
        let mut seen = REALISM_PASS_MASK | REALISM_RESERVED_MASK;
        for b in features {
            assert_eq!(b.count_ones(), 1);
            assert_eq!(seen & b, 0, "bit {b:#x} reused");
            seen |= b;
        }
        assert_eq!(seen, u32::MAX, "every bit is owned or reserved");
        assert_eq!(REALISM_PASS_MASK & REALISM_RESERVED_MASK, 0);
        let passes = [
            REALISM_PASS_MAIN,
            REALISM_PASS_PLANAR,
            REALISM_PASS_GI_BAKE,
            REALISM_PASS_CAPTURE,
        ];
        for (i, p) in passes.iter().enumerate() {
            assert_eq!(p & !REALISM_PASS_MASK, 0);
            assert_eq!(p >> REALISM_PASS_SHIFT, i as u32);
        }
    }

    #[test]
    fn realism_gpu_layout_matches_wgsl() {
        let module = wgsl_module();
        let (members, span) = module
            .types
            .iter()
            .find_map(|(_, t)| match (&t.name, &t.inner) {
                (Some(n), naga::TypeInner::Struct { members, span }) if n == "RealismGpu" => {
                    Some((members.clone(), *span))
                }
                _ => None,
            })
            .expect("RealismGpu in WGSL");
        assert_eq!(span as usize, size_of::<RealismGpu>());
        let bits = members.iter().find(|m| m.name.as_deref() == Some("bits")).unwrap();
        assert_eq!(bits.offset as usize, std::mem::offset_of!(RealismGpu, bits));
        let flags = members.iter().find(|m| m.name.as_deref() == Some("flags")).unwrap();
        assert_eq!(flags.offset as usize, std::mem::offset_of!(RealismGpu, flags));
    }
}
