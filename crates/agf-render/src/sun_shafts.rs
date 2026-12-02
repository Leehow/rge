//! Depth-bounded volumetric fog / sun shafts and valley fog in the shared linear-HDR aerosol pass.
//!
//! World-space volumetric fog algorithm (6-plane AABB slab raytracing, per-step CSM shadow-map
//! raymarch, Beer-Lambert extinction + in-scatter attenuation, Henyey-Greenstein phase function,
//! interleaved-gradient-noise jitter, and `VolumetricFog` / `FogVolume` parameters) ported from
//! Bevy v0.20.1 (`https://github.com/bevyengine/bevy`, `crates/bevy_pbr/src/volumetric_fog/`,
//! `crates/bevy_light/src/volumetric.rs`), dual-licensed MIT OR Apache-2.0 (used under MIT; full
//! notice in `THIRD_PARTY.md`).
use super::*;

/// Diagnostic visualization modes for volumetric fog / sun shafts (`Default::default()` = `None`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum VolumetricDebugView {
    #[default]
    None = 0,
    /// Weighted mean per-step sun visibility along the view ray (0 = shadowed, 1 = lit).
    Visibility = 1,
    /// World-space shadow occlusion mask (R = shadowed, G = lit, B = depth-clipped) or
    /// screen-space radial light-source occlusion mask.
    OcclusionMask = 2,
    /// Dominant shadow source sampled along the ray
    /// (R = c0, G = c1, B = c2, Y = c3, C = cloud-shadow beyond CSM, M = OOB).
    Cascade = 3,
    /// Isolated in-scattered radiance alone on black (no scene background).
    Inscatter = 4,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SunShafts {
    pub enabled: bool,
    /// Low-end fallback: GPU Gems 3 ch.13 screen-space radial light scattering.
    pub screen_space: bool,
    /// Legacy combined extinction coefficient (m^-1) when `absorption` and `scattering` are unset.
    pub extinction_per_m: f32,
    pub base_height_m: f32,
    pub scale_height_m: f32,
    pub max_distance_m: f32,
    /// Henyey-Greenstein scattering asymmetry `g` in [-0.95, 0.95].
    pub anisotropy: f32,
    /// Single-scattering albedo in [0, 1] when `absorption` and `scattering` are unset.
    pub albedo: f32,
    pub steps: u32,
    /// Bevy `FogVolume` absorption coefficient (overrides `(1 - albedo) * extinction_per_m`).
    pub absorption: Option<f32>,
    /// Bevy `FogVolume` scattering coefficient (overrides `albedo * extinction_per_m`).
    pub scattering: Option<f32>,
    /// Bevy `FogVolume` density multiplier (default 1.0 for legacy `extinction_per_m`).
    pub density_factor: f32,
    /// Bevy `FogVolume` linear fog color tint.
    pub fog_color: [f32; 3],
    /// Bevy `FogVolume` linear directional-light tint.
    pub light_tint: [f32; 3],
    /// Bevy `FogVolume` directional-light intensity multiplier.
    pub light_intensity: f32,
    /// Bevy `VolumetricFog` linear ambient light color.
    pub ambient_color: [f32; 3],
    /// Bevy `VolumetricFog` ambient light intensity (default 0.0 so distant subjects stay crisp).
    pub ambient_intensity: f32,
    /// Interleaved-gradient-noise jitter strength in [0, 1] step fraction (Bevy `jitter`).
    pub jitter: f32,
    /// World-space offset along the sun direction before CSM lookup (metres, Bevy `shadow_depth_bias`).
    pub shadow_depth_bias: f32,
    /// Near-cascade step concentration in [0, 1] (0 = uniform steps, 0.5 = quadratic blend).
    pub near_focus: f32,
    /// Optional explicit world-space `FogVolume` AABB `[min, max]` (Bevy 6-plane slab bounds).
    pub volume_bounds: Option<[[f32; 3]; 2]>,
    /// Optional diagnostic visualization view (`None` in normal rendering).
    pub debug_view: VolumetricDebugView,
    /// Run world-space raymarch at half resolution with 3x3 depth-aware bilateral blur and
    /// full-res depth-aware bilateral upsample (default true: eliminates single-frame IGN grain
    /// with zero temporal ghosting and cuts 4K GPU cost by ~3-4x).
    pub half_res: bool,
}

impl Default for SunShafts {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl SunShafts {
    pub(crate) const DEFAULT: Self = Self {
        enabled: false,
        screen_space: false,
        extinction_per_m: 0.001,
        base_height_m: 0.0,
        scale_height_m: 45.0,
        max_distance_m: 140.0,
        anisotropy: 0.45,
        albedo: 0.9,
        steps: 32,
        absorption: None,
        scattering: None,
        density_factor: 1.0,
        fog_color: [1.0, 1.0, 1.0],
        light_tint: [1.0, 1.0, 1.0],
        light_intensity: 1.0,
        ambient_color: [1.0, 1.0, 1.0],
        ambient_intensity: 0.0,
        jitter: 1.0,
        shadow_depth_bias: 0.0,
        near_focus: 0.5,
        volume_bounds: None,
        debug_view: VolumetricDebugView::None,
        half_res: true,
    };

    /// Resolve `(sigma_s, sigma_a)` in m^-1 from either explicit Bevy `FogVolume` coefficients
    /// or the legacy `(extinction_per_m, albedo)` pair.
    pub fn effective_coefficients(self) -> (f32, f32) {
        let density = if self.density_factor.is_finite() {
            self.density_factor.clamp(0.0, 10.0)
        } else {
            0.0
        };
        if self.absorption.is_some() || self.scattering.is_some() {
            let s = self
                .scattering
                .filter(|v| v.is_finite())
                .unwrap_or(0.0)
                .clamp(0.0, 1.0);
            let a = self
                .absorption
                .filter(|v| v.is_finite())
                .unwrap_or(0.0)
                .clamp(0.0, 1.0);
            ((s * density).clamp(0.0, 1.0), (a * density).clamp(0.0, 1.0))
        } else {
            let ext = if self.extinction_per_m.is_finite() {
                self.extinction_per_m.clamp(0.0, 0.1) * density
            } else {
                0.0
            };
            let alb = if self.albedo.is_finite() {
                self.albedo.clamp(0.0, 1.0)
            } else {
                0.0
            };
            (ext * alb, ext * (1.0 - alb))
        }
    }

    pub(crate) fn active(self) -> bool {
        if !self.enabled {
            return false;
        }
        if self.debug_view != VolumetricDebugView::None {
            return true;
        }
        let (sigma_s, sigma_a) = self.effective_coefficients();
        (sigma_s + sigma_a) > 0.0
    }
}

/// One low-altitude medium for near mist and distant basins.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ValleyFog {
    pub enabled: bool,
    pub base_height_m: f32,
    pub scale_height_m: f32,
    pub extinction_per_m: f32,
    pub start_m: f32,
    pub anisotropy: f32,
}

impl Default for ValleyFog {
    fn default() -> Self {
        Self {
            enabled: false,
            base_height_m: 0.0,
            scale_height_m: 45.0,
            extinction_per_m: 0.001,
            start_m: 0.0,
            anisotropy: 0.45,
        }
    }
}

impl ValleyFog {
    pub(crate) fn active(self) -> bool {
        self.enabled && self.extinction_per_m.is_finite() && self.extinction_per_m > 0.0
    }
}

/// Six inward-facing plane equations `(N, -N·Q)` for an axis-aligned world-space volume
/// (ported from Bevy `volumetric_fog/render.rs::get_far_planes`).
pub(crate) fn aabb_slab_planes(min: [f32; 3], max: [f32; 3]) -> [[f32; 4]; 6] {
    [
        [1.0, 0.0, 0.0, -min[0]],
        [-1.0, 0.0, 0.0, max[0]],
        [0.0, 1.0, 0.0, -min[1]],
        [0.0, -1.0, 0.0, max[1]],
        [0.0, 0.0, 1.0, -min[2]],
        [0.0, 0.0, -1.0, max[2]],
    ]
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ShaftFrame {
    inv_view_proj: [f32; 16],
    view_proj: [f32; 16],
    far_planes: [[f32; 4]; 6],
    cam_forward_radius: [f32; 4],
    viewport: [f32; 4],
    medium: [f32; 4],
    phase: [f32; 4],
    tint_jitter: [f32; 4],
    ambient_bias: [f32; 4],
    controls: [f32; 4],
    valley: [f32; 4],
    valley_phase: [f32; 4],
}

const _: () = {
    assert!(size_of::<ShaftFrame>() == 368);
};

fn half_tex(d: &w::Device, size: [u32; 2], format: w::TextureFormat, label: &str) -> w::TextureView {
    d.create_texture(&w::TextureDescriptor {
        label: Some(label),
        size: w::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: w::TextureDimension::D2,
        format,
        usage: w::TextureUsages::RENDER_ATTACHMENT | w::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    })
    .create_view(&Default::default())
}

struct HalfTargets {
    size: [u32; 2],
    raw: w::TextureView,
    blur: w::TextureView,
    depth_z: w::TextureView,
    bilateral_group: w::BindGroup,
}

pub(crate) struct SunShaftsPass {
    depth_binding: u32,
    layout: w::BindGroupLayout,
    bilateral_layout: w::BindGroupLayout,
    upsample_layout: w::BindGroupLayout,
    pipeline: w::RenderPipeline,
    half_pipeline: w::RenderPipeline,
    bilateral_pipeline: w::RenderPipeline,
    upsample_pipeline: w::RenderPipeline,
    uniform: w::Buffer,
    depth_group: Option<(w::TextureView, w::BindGroup)>,
    half_targets: Option<HalfTargets>,
    upsample_group: Option<(w::TextureView, [u32; 2], w::BindGroup)>,
}

impl SunShaftsPass {
    pub fn new(
        d: &w::Device,
        lights: &w::BindGroupLayout,
        multisampled: bool,
        cache: Option<&w::PipelineCache>,
    ) -> Self {
        let source = shader_hot::cold_source(shader_hot::ShaderUnit::SunShafts).into_single_source();
        let module = d.create_shader_module(w::ShaderModuleDescriptor {
            label: Some("sun shafts"),
            source: w::ShaderSource::Wgsl(source.into()),
        });
        Self::from_module(d, lights, multisampled, &module, cache)
    }

    pub fn from_module(
        d: &w::Device,
        lights: &w::BindGroupLayout,
        multisampled: bool,
        module: &w::ShaderModule,
        cache: Option<&w::PipelineCache>,
    ) -> Self {
        let (depth_binding, direct_entry, half_entry, upsample_entry) = if multisampled {
            (2, "shaft_msaa_fs", "shaft_half_msaa_fs", "shaft_upsample_msaa_fs")
        } else {
            (1, "shaft_fs", "shaft_half_fs", "shaft_upsample_fs")
        };
        let uniform_entry = w::BindGroupLayoutEntry {
            binding: 0,
            visibility: w::ShaderStages::FRAGMENT,
            ty: w::BindingType::Buffer {
                ty: w::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: w::BufferSize::new(size_of::<ShaftFrame>() as u64),
            },
            count: None,
        };
        let depth_entry = w::BindGroupLayoutEntry {
            binding: depth_binding,
            visibility: w::ShaderStages::FRAGMENT,
            ty: w::BindingType::Texture {
                sample_type: w::TextureSampleType::Depth,
                view_dimension: w::TextureViewDimension::D2,
                multisampled,
            },
            count: None,
        };
        let tex_entry = |binding| w::BindGroupLayoutEntry {
            binding,
            visibility: w::ShaderStages::FRAGMENT,
            ty: w::BindingType::Texture {
                sample_type: w::TextureSampleType::Float { filterable: false },
                view_dimension: w::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = d.create_bind_group_layout(&w::BindGroupLayoutDescriptor {
            label: Some("sun shafts frame"),
            entries: &[uniform_entry, depth_entry],
        });
        let bilateral_layout = d.create_bind_group_layout(&w::BindGroupLayoutDescriptor {
            label: Some("volfog bilateral"),
            entries: &[uniform_entry, tex_entry(3), tex_entry(4)],
        });
        let upsample_layout = d.create_bind_group_layout(&w::BindGroupLayoutDescriptor {
            label: Some("volfog upsample"),
            entries: &[uniform_entry, depth_entry, tex_entry(3), tex_entry(4)],
        });

        let hdr_blend = Some(w::BlendState {
            color: w::BlendComponent {
                src_factor: w::BlendFactor::One,
                dst_factor: w::BlendFactor::SrcAlpha,
                operation: w::BlendOperation::Add,
            },
            alpha: w::BlendComponent {
                src_factor: w::BlendFactor::Zero,
                dst_factor: w::BlendFactor::One,
                operation: w::BlendOperation::Add,
            },
        });
        let hdr_target = [Some(w::ColorTargetState {
            format: LINEAR,
            blend: hdr_blend,
            write_mask: w::ColorWrites::ALL,
        })];

        let pl = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("sun shafts"),
            bind_group_layouts: &[Some(&layout), Some(lights)],
            immediate_size: 0,
        });
        let pipeline = d.create_counted_render_pipeline(&w::RenderPipelineDescriptor {
            label: Some("sun shafts"),
            layout: Some(&pl),
            vertex: w::VertexState {
                module,
                entry_point: Some("shaft_vs"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(w::FragmentState {
                module,
                entry_point: Some(direct_entry),
                compilation_options: Default::default(),
                targets: &hdr_target,
            }),
            multiview_mask: None,
            cache,
        });

        let half_pipeline = d.create_counted_render_pipeline(&w::RenderPipelineDescriptor {
            label: Some("volfog half march"),
            layout: Some(&pl),
            vertex: w::VertexState {
                module,
                entry_point: Some("shaft_vs"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(w::FragmentState {
                module,
                entry_point: Some(half_entry),
                compilation_options: Default::default(),
                targets: &[
                    Some(w::ColorTargetState {
                        format: LINEAR,
                        blend: None,
                        write_mask: w::ColorWrites::ALL,
                    }),
                    Some(w::ColorTargetState {
                        format: w::TextureFormat::R32Float,
                        blend: None,
                        write_mask: w::ColorWrites::ALL,
                    }),
                ],
            }),
            multiview_mask: None,
            cache,
        });

        let bilateral_pl = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("volfog bilateral"),
            bind_group_layouts: &[Some(&bilateral_layout)],
            immediate_size: 0,
        });
        let bilateral_pipeline = d.create_counted_render_pipeline(&w::RenderPipelineDescriptor {
            label: Some("volfog bilateral"),
            layout: Some(&bilateral_pl),
            vertex: w::VertexState {
                module,
                entry_point: Some("shaft_vs"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(w::FragmentState {
                module,
                entry_point: Some("shaft_bilateral_fs"),
                compilation_options: Default::default(),
                targets: &[Some(w::ColorTargetState {
                    format: LINEAR,
                    blend: None,
                    write_mask: w::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache,
        });

        let upsample_pl = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("volfog upsample"),
            bind_group_layouts: &[Some(&upsample_layout), Some(lights)],
            immediate_size: 0,
        });
        let upsample_pipeline = d.create_counted_render_pipeline(&w::RenderPipelineDescriptor {
            label: Some("volfog upsample"),
            layout: Some(&upsample_pl),
            vertex: w::VertexState {
                module,
                entry_point: Some("shaft_vs"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(w::FragmentState {
                module,
                entry_point: Some(upsample_entry),
                compilation_options: Default::default(),
                targets: &hdr_target,
            }),
            multiview_mask: None,
            cache,
        });

        let uniform = d.create_buffer(&w::BufferDescriptor {
            label: Some("sun shafts frame"),
            size: size_of::<ShaftFrame>() as u64,
            usage: w::BufferUsages::UNIFORM | w::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            depth_binding,
            layout,
            bilateral_layout,
            upsample_layout,
            pipeline,
            half_pipeline,
            bilateral_pipeline,
            upsample_pipeline,
            uniform,
            depth_group: None,
            half_targets: None,
            upsample_group: None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn encode(
        &mut self,
        d: &w::Device,
        q: &w::Queue,
        enc: &mut w::CommandEncoder,
        cfg: Option<SunShafts>,
        valley: ValleyFog,
        viewport: [u32; 4],
        view_proj: glam::Mat4,
        eye: glam::Vec3,
        depth: &w::TextureView,
        hdr: &w::TextureView,
        lights: &w::BindGroup,
        profiler: Option<&mut timing::PassProfiler>,
    ) {
        if self.depth_group.as_ref().is_none_or(|(v, _)| v != depth) {
            let group = d.create_bind_group(&w::BindGroupDescriptor {
                label: Some("sun shafts frame"),
                layout: &self.layout,
                entries: &[
                    w::BindGroupEntry {
                        binding: 0,
                        resource: self.uniform.as_entire_binding(),
                    },
                    w::BindGroupEntry {
                        binding: self.depth_binding,
                        resource: w::BindingResource::TextureView(depth),
                    },
                ],
            });
            self.depth_group = Some((depth.clone(), group));
        }
        let vp_u32 = viewport;
        let viewport = viewport.map(|n| n as f32);
        let shafts_on = cfg.is_some();
        let cfg = cfg.unwrap_or_default();
        let inv_vp = view_proj.inverse();
        let near_c = inv_vp.project_point3(glam::Vec3::new(0.0, 0.0, 0.0));
        let far_c = inv_vp.project_point3(glam::Vec3::new(0.0, 0.0, 1.0));
        let cam_fwd = (far_c - near_c).normalize_or(glam::Vec3::NEG_Z);
        let max_dist = cfg.max_distance_m.clamp(5.0, 4000.0);
        let scale_h = cfg.scale_height_m.clamp(1.0, 1000.0);
        let base_h = cfg.base_height_m.clamp(-10000.0, 10000.0);
        let (far_planes, bounding_radius, explicit_vol) = match cfg.volume_bounds {
            Some([lo, hi])
                if lo[0] < hi[0]
                    && lo[1] < hi[1]
                    && lo[2] < hi[2]
                    && lo.into_iter().chain(hi).all(f32::is_finite) =>
            {
                let half = (glam::Vec3::from(hi) - glam::Vec3::from(lo)) * 0.5;
                (aabb_slab_planes(lo, hi), half.length(), 1.0)
            }
            _ => {
                // Camera-anchored fallback volume for worlds without an explicit FogVolume AABB.
                let lo = [eye.x - max_dist, eye.y - max_dist, eye.z - max_dist];
                let hi = [eye.x + max_dist, eye.y + max_dist, eye.z + max_dist];
                let radius = (max_dist * 0.5).min(scale_h * 2.0);
                (aabb_slab_planes(lo, hi), radius, 0.0)
            }
        };
        let (sigma_s, sigma_a) = cfg.effective_coefficients();
        let light_scale = cfg.light_intensity.clamp(0.0, 10.0);
        let tint = [
            cfg.fog_color[0].clamp(0.0, 1.0) * cfg.light_tint[0].clamp(0.0, 1.0) * light_scale,
            cfg.fog_color[1].clamp(0.0, 1.0) * cfg.light_tint[1].clamp(0.0, 1.0) * light_scale,
            cfg.fog_color[2].clamp(0.0, 1.0) * cfg.light_tint[2].clamp(0.0, 1.0) * light_scale,
        ];
        let amb_scale = cfg.ambient_intensity.clamp(0.0, 5.0);
        let ambient = [
            cfg.ambient_color[0].clamp(0.0, 1.0) * amb_scale,
            cfg.ambient_color[1].clamp(0.0, 1.0) * amb_scale,
            cfg.ambient_color[2].clamp(0.0, 1.0) * amb_scale,
        ];
        let g = ShaftFrame {
            inv_view_proj: inv_vp.to_cols_array(),
            view_proj: view_proj.to_cols_array(),
            far_planes,
            cam_forward_radius: [cam_fwd.x, cam_fwd.y, cam_fwd.z, bounding_radius],
            viewport,
            medium: [sigma_s, base_h, 1.0 / scale_h, max_dist],
            phase: [
                cfg.anisotropy.clamp(-0.95, 0.95),
                sigma_a,
                if shafts_on {
                    cfg.steps.clamp(8, 128) as f32
                } else {
                    0.0
                },
                if cfg.screen_space { 1.0 } else { 0.0 },
            ],
            tint_jitter: [tint[0], tint[1], tint[2], cfg.jitter.clamp(0.0, 1.0)],
            ambient_bias: [
                ambient[0],
                ambient[1],
                ambient[2],
                cfg.shadow_depth_bias.clamp(0.0, 2.0),
            ],
            controls: [
                cfg.near_focus.clamp(0.0, 1.0),
                cfg.debug_view as u32 as f32,
                explicit_vol,
                0.0,
            ],
            valley: if valley.active() {
                [
                    valley.extinction_per_m.clamp(0.0, 0.01),
                    valley.base_height_m.clamp(-10_000.0, 10_000.0),
                    valley.scale_height_m.clamp(1.0, 1_000.0).recip(),
                    valley.start_m.clamp(0.0, 100_000.0),
                ]
            } else {
                [0.0; 4]
            },
            valley_phase: [valley.anisotropy.clamp(0.0, 0.85), 0.0, 0.0, 0.0],
        };
        q.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&g));

        let use_half = shafts_on
            && cfg.half_res
            && !cfg.screen_space
            && matches!(
                cfg.debug_view,
                VolumetricDebugView::None | VolumetricDebugView::Inscatter
            );
        let mut profiler = profiler;
        if use_half {
            let half_size = [vp_u32[2].div_ceil(2).max(1), vp_u32[3].div_ceil(2).max(1)];
            if self.half_targets.as_ref().is_none_or(|t| t.size != half_size) {
                let raw = half_tex(d, half_size, LINEAR, "volfog raw");
                let blur = half_tex(d, half_size, LINEAR, "volfog blur");
                let depth_z = half_tex(d, half_size, w::TextureFormat::R32Float, "volfog depth");
                let bilateral_group = d.create_bind_group(&w::BindGroupDescriptor {
                    label: Some("volfog bilateral"),
                    layout: &self.bilateral_layout,
                    entries: &[
                        w::BindGroupEntry {
                            binding: 0,
                            resource: self.uniform.as_entire_binding(),
                        },
                        w::BindGroupEntry {
                            binding: 3,
                            resource: w::BindingResource::TextureView(&raw),
                        },
                        w::BindGroupEntry {
                            binding: 4,
                            resource: w::BindingResource::TextureView(&depth_z),
                        },
                    ],
                });
                self.half_targets = Some(HalfTargets {
                    size: half_size,
                    raw,
                    blur,
                    depth_z,
                    bilateral_group,
                });
                self.upsample_group = None;
            }
            let ht = self.half_targets.as_ref().expect("volfog half targets");
            if self
                .upsample_group
                .as_ref()
                .is_none_or(|(v, sz, _)| v != depth || *sz != half_size)
            {
                let group = d.create_bind_group(&w::BindGroupDescriptor {
                    label: Some("volfog upsample"),
                    layout: &self.upsample_layout,
                    entries: &[
                        w::BindGroupEntry {
                            binding: 0,
                            resource: self.uniform.as_entire_binding(),
                        },
                        w::BindGroupEntry {
                            binding: self.depth_binding,
                            resource: w::BindingResource::TextureView(depth),
                        },
                        w::BindGroupEntry {
                            binding: 3,
                            resource: w::BindingResource::TextureView(&ht.blur),
                        },
                        w::BindGroupEntry {
                            binding: 4,
                            resource: w::BindingResource::TextureView(&ht.depth_z),
                        },
                    ],
                });
                self.upsample_group = Some((depth.clone(), half_size, group));
            }
            let depth_group = &self.depth_group.as_ref().expect("shaft depth group").1;
            let upsample_group = &self.upsample_group.as_ref().expect("upsample group").2;
            let [hw, hh] = [half_size[0] as f32, half_size[1] as f32];

            // Pass 1: half-res raymarch + linear view-Z MRT.
            {
                let scope = profiler.as_deref_mut().and_then(|p| p.scope("volfog march"));
                let mut pass = enc.begin_render_pass(&w::RenderPassDescriptor {
                    label: Some("volfog march"),
                    timestamp_writes: profiler.as_deref().and_then(|p| p.writes(scope)),
                    color_attachments: &[
                        Some(color(&ht.raw, w::LoadOp::Clear(w::Color::TRANSPARENT))),
                        Some(color(&ht.depth_z, w::LoadOp::Clear(w::Color::TRANSPARENT))),
                    ],
                    ..Default::default()
                });
                pass.set_viewport(0.0, 0.0, hw, hh, 0.0, 1.0);
                pass.set_pipeline(&self.half_pipeline);
                pass.set_bind_group(0, depth_group, &[]);
                pass.set_bind_group(1, lights, &[]);
                pass.draw(0..3, 0..1);
            }
            // Pass 2: 3x3 depth-aware cross-bilateral filter at half-res.
            {
                let scope = profiler
                    .as_deref_mut()
                    .and_then(|p| p.scope("volfog bilateral"));
                let mut pass = enc.begin_render_pass(&w::RenderPassDescriptor {
                    label: Some("volfog bilateral"),
                    timestamp_writes: profiler.as_deref().and_then(|p| p.writes(scope)),
                    color_attachments: &[Some(color(
                        &ht.blur,
                        w::LoadOp::Clear(w::Color::TRANSPARENT),
                    ))],
                    ..Default::default()
                });
                pass.set_viewport(0.0, 0.0, hw, hh, 0.0, 1.0);
                pass.set_pipeline(&self.bilateral_pipeline);
                pass.set_bind_group(0, &ht.bilateral_group, &[]);
                pass.draw(0..3, 0..1);
            }
            // Pass 3: full-res depth-aware bilateral upsample & HDR composite (+ valley fog).
            {
                let scope = profiler
                    .as_deref_mut()
                    .and_then(|p| p.scope("volfog upsample"));
                let mut pass = enc.begin_render_pass(&w::RenderPassDescriptor {
                    label: Some("volfog upsample"),
                    timestamp_writes: profiler.as_deref().and_then(|p| p.writes(scope)),
                    color_attachments: &[Some(color(hdr, w::LoadOp::Load))],
                    ..Default::default()
                });
                let [x, y, width, height] = viewport;
                pass.set_viewport(x, y, width, height, 0.0, 1.0);
                pass.set_pipeline(&self.upsample_pipeline);
                pass.set_bind_group(0, upsample_group, &[]);
                pass.set_bind_group(1, lights, &[]);
                pass.draw(0..3, 0..1);
            }
            return;
        }

        let group = &self.depth_group.as_ref().expect("shaft depth group").1;
        let label = if shafts_on { "sun shafts" } else { "valley fog" };
        let scope = profiler.as_deref_mut().and_then(|p| p.scope(label));
        let mut pass = enc.begin_render_pass(&w::RenderPassDescriptor {
            label: Some(label),
            timestamp_writes: profiler.as_deref().and_then(|p| p.writes(scope)),
            color_attachments: &[Some(color(hdr, w::LoadOp::Load))],
            ..Default::default()
        });
        let [x, y, width, height] = viewport;
        pass.set_viewport(x, y, width, height, 0.0, 1.0);
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, group, &[]);
        pass.set_bind_group(1, lights, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effective_coefficients_handle_legacy_and_bevy_modes() {
        let def = SunShafts::default();
        assert!(!def.enabled && def.half_res && def.steps == 32);

        let legacy = SunShafts {
            enabled: true,
            extinction_per_m: 0.002,
            albedo: 0.8,
            ..Default::default()
        };
        let (s, a) = legacy.effective_coefficients();
        assert!((s - 0.0016).abs() < 1e-6 && (a - 0.0004).abs() < 1e-6);

        let bevy = SunShafts {
            enabled: true,
            absorption: Some(0.3),
            scattering: Some(0.3),
            density_factor: 0.01,
            ..Default::default()
        };
        let (s, a) = bevy.effective_coefficients();
        assert!((s - 0.003).abs() < 1e-6 && (a - 0.003).abs() < 1e-6);
    }

    #[test]
    fn aabb_slab_planes_point_inward() {
        let planes = aabb_slab_planes([-10.0, 2.0, 5.0], [10.0, 20.0, 25.0]);
        let inside = glam::Vec3::new(0.0, 10.0, 15.0);
        let outside = glam::Vec3::new(15.0, 10.0, 15.0);
        assert!(planes.iter().all(|p| glam::Vec3::new(p[0], p[1], p[2]).dot(inside) + p[3] > 0.0));
        assert!(planes.iter().any(|p| glam::Vec3::new(p[0], p[1], p[2]).dot(outside) + p[3] < 0.0));
    }
}
