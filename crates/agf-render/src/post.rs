use super::*;

const BLOOM_LEVELS: usize = 4;

/// AgX look (Filament `AgxToneMapper::AgxLook`, Apache-2.0; THIRD_PARTY.md): an ASC CDL in AgX's
/// log/sigmoid space, `pow(max(v * slope + offset, 0), power)`, then saturation about the
/// Rec.709 luma of that value, applied after the sigmoid and before the outset. This is the whole
/// grade on the AgX path (docs/08 §8.3l): contrast and saturation are look data, there is no
/// second display-space curve.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AgxLook {
    pub slope: [f32; 3],
    pub offset: [f32; 3],
    pub power: [f32; 3],
    pub saturation: f32,
}

impl AgxLook {
    /// Filament `AgxLook::NONE`.
    pub const BASE: Self = Self { slope: [1.0; 3], offset: [0.0; 3], power: [1.0; 3], saturation: 1.0 };
    /// Filament `AgxLook::PUNCHY`.
    pub const PUNCHY: Self = Self { slope: [1.0; 3], offset: [0.0; 3], power: [1.35; 3], saturation: 1.4 };
    /// Filament `AgxLook::GOLDEN`.
    pub const GOLDEN: Self = Self { slope: [1.0, 0.9, 0.5], offset: [0.0; 3], power: [0.8; 3], saturation: 1.3 };

    pub(crate) fn bits(&self) -> [u32; 10] {
        let mut out = [0u32; 10];
        for (o, v) in out.iter_mut().zip(self.slope.iter().chain(&self.offset).chain(&self.power).chain([&self.saturation])) {
            *o = v.to_bits();
        }
        out
    }
}

impl Default for AgxLook {
    fn default() -> Self {
        Self::BASE
    }
}

/// Opt-in UE5-style HDR Post-Processing configuration (`diorama_hdr` profile).
/// Defaults to `enabled: false` so existing Reinhard `diorama` and `map` outputs remain
/// bit-for-bit identical.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PostFx {
    pub enabled: bool,
    pub exposure: f32,
    pub bloom_threshold: f32,
    pub bloom_intensity: f32,
    pub contrast: f32,
    pub saturation: f32,
    pub temperature: f32,
    pub vignette: f32,
    /// Tonemapper: false = ACES filmic fit (legacy look), true = AgX (hue-stable highlights,
    /// no oversaturated sunlit colours) used by the outdoor world.
    pub agx: bool,
    /// Opt-in Filament AgX look. Unset preserves the legacy AgX tone and display-space grade.
    /// ACES ignores this field.
    pub look: Option<AgxLook>,
}

impl PostFx {
    /// The Filament look actually used by this post chain.
    pub fn agx_look(&self) -> Option<AgxLook> {
        if self.agx { self.look } else { None }
    }
}
impl Default for PostFx {
    fn default() -> Self {
        Self {
            enabled: false,
            exposure: 1.0,
            bloom_threshold: 1.0,
            bloom_intensity: 0.35,
            contrast: 1.05,
            saturation: 1.05,
            temperature: 0.0,
            vignette: 0.22,
            agx: false,
            look: None,
        }
    }
}
impl PostFx {
    /// Tuned UE5-grade HDR diorama preset: Dual-Kawase Bloom + ACES Filmic + cinematic grading.
    pub fn diorama_hdr() -> Self {
        Self {
            enabled: true,
            exposure: 1.15,
            bloom_threshold: 0.95,
            bloom_intensity: 0.45,
            contrast: 1.06,
            saturation: 1.08,
            temperature: 0.04,
            vignette: 0.24,
            agx: false,
            look: None,
        }
    }
    pub(crate) fn key_bits(&self) -> [u32; 20] {
        let look = self.agx_look();
        let l = look.unwrap_or_default().bits();
        [
            u32::from(look.is_some()),
            l[0], l[1], l[2], l[3], l[4], l[5], l[6], l[7], l[8], l[9],
            u32::from(self.enabled),
            self.exposure.to_bits(),
            self.bloom_threshold.to_bits(),
            self.bloom_intensity.to_bits(),
            self.contrast.to_bits(),
            self.saturation.to_bits(),
            self.temperature.to_bits(),
            self.vignette.to_bits(),
            u32::from(self.agx),
        ]
    }
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Pod, Zeroable)]
struct PostParamsGpu {
    bloom_exposure: [f32; 4],
    grade: [f32; 4],
    /// x = 1 auto exposure, y = LUT strength (0 = no LUT), z = exposure bias factor,
    /// w = calibration probe scale (0 = normal output)
    extra: [f32; 4],
    /// AgX look: slope.xyz + saturation, offset.xyz + enabled, power.xyz.
    look_slope_sat: [f32; 4],
    look_offset: [f32; 4],
    look_power: [f32; 4],
}

const _: () = {
    assert!(size_of::<PostParamsGpu>() == 96);
};

/// Per-frame grading inputs of [`PostProcessor::render`] beyond [`PostFx`].
#[derive(Clone, Copy)]
pub(crate) struct PostGrade<'a> {
    pub auto: Option<(&'a crate::grade::AutoExposure, f32)>,
    pub bias_ev: f32,
    pub lut_strength: f32,
    /// > 0: lighting calibration probe output (scene-referred linear times this, no tonemap).
    pub probe_scale: f32,
}

struct BloomPyramid {
    size: [u32; 2],
    target_generation: u64,
    source_key: (u64, u64),
    mips: [w::TextureView; BLOOM_LEVELS],
    bright_bg: w::BindGroup,
    down_bgs: [w::BindGroup; BLOOM_LEVELS - 1],
    up_bgs: [w::BindGroup; BLOOM_LEVELS - 1],
    composite_bg: w::BindGroup,
}

pub(crate) struct PostProcessor {
    bright_pipe: w::RenderPipeline,
    down_pipe: w::RenderPipeline,
    up_pipe: w::RenderPipeline,
    composite_pipe: w::RenderPipeline,
    single_layout: w::BindGroupLayout,
    composite_layout: w::BindGroupLayout,
    sampler: w::Sampler,
    params: w::Buffer,
    pyramid: Option<BloomPyramid>,
    pub(crate) exposure: crate::grade::ExposurePass,
    lut_view: w::TextureView,
    /// Identity of the uploaded LUT (Weak pointer prevents ABA aliasing) and bind-group counter.
    lut_key: Option<std::sync::Weak<crate::grade::Lut3d>>,
    lut_generation: u64,
}

impl PostProcessor {
    pub fn new(d: &w::Device, q: &w::Queue, cache: Option<&w::PipelineCache>) -> Self {
        let shader = d.create_shader_module(w::ShaderModuleDescriptor {
            label: Some("post hdr"),
            source: w::ShaderSource::Wgsl(
                crate::shader_hot::cold_source(crate::shader_hot::ShaderUnit::Post)
                    .into_single_source()
                    .into(),
            ),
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
        let sampler_entry = w::BindGroupLayoutEntry {
            binding: 1,
            visibility: w::ShaderStages::FRAGMENT,
            ty: w::BindingType::Sampler(w::SamplerBindingType::Filtering),
            count: None,
        };
        let uniform_entry = w::BindGroupLayoutEntry {
            binding: 2,
            visibility: w::ShaderStages::FRAGMENT,
            ty: w::BindingType::Buffer {
                ty: w::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let state_entry = w::BindGroupLayoutEntry {
            binding: 4,
            visibility: w::ShaderStages::FRAGMENT,
            ty: w::BindingType::Buffer {
                ty: w::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let lut_entry = w::BindGroupLayoutEntry {
            binding: 5,
            visibility: w::ShaderStages::FRAGMENT,
            ty: w::BindingType::Texture {
                sample_type: w::TextureSampleType::Float { filterable: true },
                view_dimension: w::TextureViewDimension::D3,
                multisampled: false,
            },
            count: None,
        };
        let single_layout = d.create_bind_group_layout(&w::BindGroupLayoutDescriptor {
            label: Some("post single"),
            entries: &[tex_entry(0), sampler_entry, uniform_entry, state_entry],
        });
        let composite_layout = d.create_bind_group_layout(&w::BindGroupLayoutDescriptor {
            label: Some("post composite"),
            entries: &[
                tex_entry(0),
                sampler_entry,
                uniform_entry,
                tex_entry(3),
                state_entry,
                lut_entry,
            ],
        });
        let single_pl = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("post single layout"),
            bind_group_layouts: &[Some(&single_layout)],
            immediate_size: 0,
        });
        let composite_pl = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("post composite layout"),
            bind_group_layouts: &[Some(&composite_layout)],
            immediate_size: 0,
        });

        let make_pipe = |label, entry: &str, pl: &w::PipelineLayout, format, blend| {
            d.create_counted_render_pipeline(&w::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(pl),
                vertex: w::VertexState {
                    module: &shader,
                    entry_point: Some("vs_fullscreen"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(w::FragmentState {
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(w::ColorTargetState {
                        format,
                        blend,
                        write_mask: w::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache,
            })
        };

        let additive = Some(w::BlendState {
            color: w::BlendComponent {
                src_factor: w::BlendFactor::One,
                dst_factor: w::BlendFactor::One,
                operation: w::BlendOperation::Add,
            },
            alpha: w::BlendComponent {
                src_factor: w::BlendFactor::One,
                dst_factor: w::BlendFactor::One,
                operation: w::BlendOperation::Add,
            },
        });

        let bright_pipe = make_pipe("post bright", "bright_pass", &single_pl, LINEAR, None);
        let down_pipe = make_pipe("post down", "downsample", &single_pl, LINEAR, None);
        let up_pipe = make_pipe("post up", "upsample", &single_pl, LINEAR, additive);
        let composite_pipe = make_pipe("post composite", "composite", &composite_pl, FINAL, None);

        let sampler = d.create_sampler(&w::SamplerDescriptor {
            label: Some("post linear"),
            address_mode_u: w::AddressMode::ClampToEdge,
            address_mode_v: w::AddressMode::ClampToEdge,
            mag_filter: w::FilterMode::Linear,
            min_filter: w::FilterMode::Linear,
            ..Default::default()
        });
        let params = d.create_buffer_init(&w::util::BufferInitDescriptor {
            label: Some("post params"),
            contents: bytemuck::bytes_of(&PostParamsGpu::zeroed()),
            usage: w::BufferUsages::UNIFORM | w::BufferUsages::COPY_DST,
        });

        Self {
            bright_pipe,
            down_pipe,
            up_pipe,
            composite_pipe,
            single_layout,
            composite_layout,
            sampler,
            params,
            pyramid: None,
            exposure: crate::grade::ExposurePass::new(d, cache),
            lut_view: crate::grade::upload_lut(d, q, &crate::grade::Lut3d::identity(2)),
            lut_key: None,
            lut_generation: 0,
        }
    }

    #[cfg(feature = "shader-hot")]
    pub fn rebuild_pipelines(
        &mut self,
        d: &w::Device,
        shader: &w::ShaderModule,
        cache: Option<&w::PipelineCache>,
    ) {
        let single_pl = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("post single layout"),
            bind_group_layouts: &[Some(&self.single_layout)],
            immediate_size: 0,
        });
        let composite_pl = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("post composite layout"),
            bind_group_layouts: &[Some(&self.composite_layout)],
            immediate_size: 0,
        });
        let make_pipe = |label, entry: &str, pl: &w::PipelineLayout, format, blend| {
            d.create_counted_render_pipeline(&w::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(pl),
                vertex: w::VertexState {
                    module: shader,
                    entry_point: Some("vs_fullscreen"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(w::FragmentState {
                    module: shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(w::ColorTargetState {
                        format,
                        blend,
                        write_mask: w::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache,
            })
        };
        let additive = Some(w::BlendState {
            color: w::BlendComponent {
                src_factor: w::BlendFactor::One,
                dst_factor: w::BlendFactor::One,
                operation: w::BlendOperation::Add,
            },
            alpha: w::BlendComponent {
                src_factor: w::BlendFactor::One,
                dst_factor: w::BlendFactor::One,
                operation: w::BlendOperation::Add,
            },
        });
        self.bright_pipe = make_pipe("post bright", "bright_pass", &single_pl, LINEAR, None);
        self.down_pipe = make_pipe("post down", "downsample", &single_pl, LINEAR, None);
        self.up_pipe = make_pipe("post up", "upsample", &single_pl, LINEAR, additive);
        self.composite_pipe = make_pipe("post composite", "composite", &composite_pl, FINAL, None);
    }

    /// Reset cross-frame post-processing state (auto-exposure GPU buffer and retired LUT keys)
    /// for a brand-new resident request.
    pub fn reset_for_new_request(&mut self, q: &w::Queue) {
        self.exposure.reset_for_new_request(q);
        if self.lut_key.as_ref().is_some_and(|w| w.strong_count() == 0) {
            self.lut_key = None;
        }
    }

    /// Bind `lut` (uploaded once per distinct table) for the composite.
    pub fn set_lut(&mut self, d: &w::Device, q: &w::Queue, lut: Option<&Arc<crate::grade::Lut3d>>) {
        let Some(lut) = lut else {
            return;
        };
        let same = self
            .lut_key
            .as_ref()
            .is_some_and(|w| w.strong_count() > 0 && w.as_ptr() == Arc::as_ptr(lut));
        if !same {
            self.lut_view = crate::grade::upload_lut(d, q, lut);
            self.lut_key = Some(Arc::downgrade(lut));
            self.lut_generation += 1;
        }
    }

    fn ensure_pyramid(
        &mut self,
        d: &w::Device,
        linear: &w::TextureView,
        size: [u32; 2],
        target_generation: u64,
        source: u64,
    ) {
        let source_key = (source, self.lut_generation);
        if self.pyramid.as_ref().is_some_and(|p| {
            p.size == size && p.target_generation == target_generation && p.source_key == source_key
        }) {
            return;
        }
        let mut w_cur = size[0];
        let mut h_cur = size[1];
        let mips: [w::TextureView; BLOOM_LEVELS] = std::array::from_fn(|level| {
            w_cur = (w_cur / 2).max(1);
            h_cur = (h_cur / 2).max(1);
            texture(
                d,
                [w_cur, h_cur],
                LINEAR,
                Usage::RENDER_ATTACHMENT | Usage::TEXTURE_BINDING,
                &format!("bloom mip {level}"),
            )
            .create_view(&Default::default())
        });
        let single_bg = |label, view: &w::TextureView| {
            d.create_bind_group(&w::BindGroupDescriptor {
                label: Some(label),
                layout: &self.single_layout,
                entries: &[
                    w::BindGroupEntry {
                        binding: 0,
                        resource: w::BindingResource::TextureView(view),
                    },
                    w::BindGroupEntry {
                        binding: 1,
                        resource: w::BindingResource::Sampler(&self.sampler),
                    },
                    w::BindGroupEntry {
                        binding: 2,
                        resource: self.params.as_entire_binding(),
                    },
                    w::BindGroupEntry {
                        binding: 4,
                        resource: self.exposure.state.as_entire_binding(),
                    },
                ],
            })
        };
        let bright_bg = single_bg("post bright bg", linear);
        let down_bgs = std::array::from_fn(|i| single_bg("post down bg", &mips[i]));
        let up_bgs = std::array::from_fn(|i| single_bg("post up bg", &mips[i + 1]));
        let composite_bg = d.create_bind_group(&w::BindGroupDescriptor {
            label: Some("post composite bg"),
            layout: &self.composite_layout,
            entries: &[
                w::BindGroupEntry {
                    binding: 0,
                    resource: w::BindingResource::TextureView(linear),
                },
                w::BindGroupEntry {
                    binding: 1,
                    resource: w::BindingResource::Sampler(&self.sampler),
                },
                w::BindGroupEntry {
                    binding: 2,
                    resource: self.params.as_entire_binding(),
                },
                w::BindGroupEntry {
                    binding: 3,
                    resource: w::BindingResource::TextureView(&mips[0]),
                },
                w::BindGroupEntry {
                    binding: 4,
                    resource: self.exposure.state.as_entire_binding(),
                },
                w::BindGroupEntry {
                    binding: 5,
                    resource: w::BindingResource::TextureView(&self.lut_view),
                },
            ],
        });
        self.pyramid = Some(BloomPyramid {
            size,
            target_generation,
            source_key,
            mips,
            bright_bg,
            down_bgs,
            up_bgs,
            composite_bg,
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        d: &w::Device,
        q: &w::Queue,
        enc: &mut w::CommandEncoder,
        linear: &w::TextureView,
        target: &w::TextureView,
        size: [u32; 2],
        target_generation: u64,
        source: u64,
        fx: PostFx,
        grade: PostGrade<'_>,
        profile: Option<&mut super::timing::PassProfiler>,
    ) {
        let mut profiler = profile;
        self.ensure_pyramid(d, linear, size, target_generation, source);
        if let Some((auto, dt)) = grade.auto {
            self.exposure
                .encode(d, q, enc, linear, size, auto, dt, profiler.as_deref_mut());
        }
        let post_scope = profiler.as_mut().and_then(|p| p.scope("post"));
        let profile = profiler
            .as_deref()
            .zip(post_scope)
            .map(|(p, (b, e))| (&p.queries, b, e));
        let active_look = fx.agx_look();
        let look = active_look.unwrap_or_default();
        let gpu_params = PostParamsGpu {
            bloom_exposure: [fx.exposure, fx.bloom_threshold, fx.bloom_intensity, f32::from(fx.agx)],
            grade: [fx.contrast, fx.saturation, fx.temperature, fx.vignette],
            extra: [
                f32::from(grade.auto.is_some()),
                if self.lut_key.is_some() { grade.lut_strength.clamp(0.0, 1.0) } else { 0.0 },
                grade.bias_ev.exp2(),
                grade.probe_scale.max(0.0),
            ],
            look_slope_sat: [look.slope[0], look.slope[1], look.slope[2], look.saturation],
            look_offset: [look.offset[0], look.offset[1], look.offset[2], f32::from(active_look.is_some())],
            look_power: [look.power[0], look.power[1], look.power[2], 0.0],
        };
        let param_bytes = bytemuck::bytes_of(&gpu_params);
        q.write_buffer(&self.params, 0, param_bytes);
        super::gpu_profile::record_buffer_upload(param_bytes.len() as u64);

        let pyr = self.pyramid.as_ref().unwrap();
        let draw_pass = |enc: &mut w::CommandEncoder,
                         label: &str,
                         dst: &w::TextureView,
                         load: w::LoadOp<w::Color>,
                         pipe: &w::RenderPipeline,
                         bg: &w::BindGroup,
                         stamp: (Option<u32>, Option<u32>)| {
            let mut pass = enc.begin_render_pass(&w::RenderPassDescriptor {
                label: Some(label),
                timestamp_writes: profile.map(|(set, _, _)| w::RenderPassTimestampWrites {
                    query_set: set,
                    beginning_of_pass_write_index: stamp.0,
                    end_of_pass_write_index: stamp.1,
                }).filter(|_| stamp.0.is_some() || stamp.1.is_some()),
                color_attachments: &[Some(color(dst, load))],
                ..Default::default()
            });
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, bg, &[]);
            pass.draw(0..3, 0..1);
            super::gpu_profile::record_draw(super::gpu_profile::DrawKind::Post, 1, 1);
        };

        // 1. Bright-pass extraction (linear -> mip[0])
        draw_pass(
            enc,
            "bloom bright pass",
            &pyr.mips[0],
            w::LoadOp::Clear(w::Color::BLACK),
            &self.bright_pipe,
            &pyr.bright_bg,
            (profile.map(|p| p.1), None),
        );

        // 2. Dual-Kawase 4-level downsample pyramid (mip[0] -> mip[1] -> mip[2] -> mip[3])
        for i in 0..(BLOOM_LEVELS - 1) {
            draw_pass(
                enc,
                "bloom downsample",
                &pyr.mips[i + 1],
                w::LoadOp::Clear(w::Color::BLACK),
                &self.down_pipe,
                &pyr.down_bgs[i],
                (None, None),
            );
        }

        // 3. Dual-Kawase upsample with additive energy accumulation (mip[3] -> mip[2] -> mip[1] -> mip[0])
        for i in (0..(BLOOM_LEVELS - 1)).rev() {
            draw_pass(
                enc,
                "bloom upsample",
                &pyr.mips[i],
                w::LoadOp::Load,
                &self.up_pipe,
                &pyr.up_bgs[i],
                (None, None),
            );
        }

        // 4. Final HDR Bloom + ACES Filmic + Color Grading + Vignette + sRGB encode
        draw_pass(
            enc,
            "post hdr composite",
            target,
            w::LoadOp::Clear(w::Color::BLACK),
            &self.composite_pipe,
            &pyr.composite_bg,
            (None, profile.map(|p| p.2)),
        );
    }
}
