//! SMAA 1x (Jimenez et al. 2012) after tonemap, before UI. Default [`SmaaPreset::Off`]:
//! Skips SMAA drawing and does not allocate any of its intermediate textures.
//! The area and search lookups are the Bevy v0.20.1 KTX2 payloads, decoded once and embedded.
//! They are this pass's own textures, not slots in the terrain or model binding budget.
use super::*;

/// Quality of the SMAA 1x post pass. `Off` skips the pass.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SmaaPreset {
    #[default]
    Off,
    /// Threshold 0.15, 4 search steps, no diagonal or corner detection.
    Low,
    /// Threshold 0.1, 8 search steps, no diagonal or corner detection.
    Medium,
    /// Threshold 0.1, 16 search steps, 8 diagonal steps, corner rounding 25. Bevy's default.
    High,
    /// Threshold 0.05, 32 search steps, 16 diagonal steps, corner rounding 25.
    Ultra,
}

/// Numbers the shader reads. `None` for [`SmaaPreset::Off`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SmaaQuality {
    pub threshold: f32,
    pub max_search_steps: u32,
    pub max_search_steps_diag: u32,
    pub corner_rounding_norm: f32,
    pub diag: bool,
    pub corner: bool,
}

impl SmaaPreset {
    /// `off | low | medium | high | ultra`. Anything else is an error.
    pub fn parse(name: &str) -> anyhow::Result<Self> {
        Ok(match name {
            "off" => Self::Off,
            "low" => Self::Low,
            "medium" => Self::Medium,
            "high" => Self::High,
            "ultra" => Self::Ultra,
            other => anyhow::bail!(
                "render.smaa: unknown `{other}` (off, low, medium, high, ultra)"
            ),
        })
    }

    /// Bevy `SmaaPreset::shader_defs` plus the preset constants in `smaa.wesl`.
    pub fn quality(self) -> Option<SmaaQuality> {
        Some(match self {
            Self::Off => return None,
            Self::Low => SmaaQuality {
                threshold: 0.15,
                max_search_steps: 4,
                max_search_steps_diag: 0,
                corner_rounding_norm: 0.0,
                diag: false,
                corner: false,
            },
            Self::Medium => SmaaQuality {
                threshold: 0.1,
                max_search_steps: 8,
                max_search_steps_diag: 0,
                corner_rounding_norm: 0.0,
                diag: false,
                corner: false,
            },
            Self::High => SmaaQuality {
                threshold: 0.1,
                max_search_steps: 16,
                max_search_steps_diag: 8,
                corner_rounding_norm: 0.25,
                diag: true,
                corner: true,
            },
            Self::Ultra => SmaaQuality {
                threshold: 0.05,
                max_search_steps: 32,
                max_search_steps_diag: 16,
                corner_rounding_norm: 0.25,
                diag: true,
                corner: true,
            },
        })
    }
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Pod, Zeroable)]
struct SmaaGpu {
    rt_metrics: [f32; 4],
    quality: [f32; 4],
    flags: [f32; 4],
}

struct Targets {
    size: [u32; 2],
    color: w::TextureView,
    edges: w::TextureView,
    blend: w::TextureView,
}

pub(crate) struct SmaaPass {
    cold_cache: Option<w::PipelineCache>,
    edge: Option<w::RenderPipeline>,
    weight: Option<w::RenderPipeline>,
    neighborhood: Option<w::RenderPipeline>,
    group0: w::BindGroupLayout,
    group1: w::BindGroupLayout,
    sampler: w::Sampler,
    uniform: w::Buffer,
    placeholder: Option<w::TextureView>,
    area: Option<w::TextureView>,
    search: Option<w::TextureView>,
    targets: Option<Targets>,
}

impl SmaaPass {
    pub fn new(d: &w::Device, cache: Option<&w::PipelineCache>) -> Self {
        let tex = |binding| w::BindGroupLayoutEntry {
            binding,
            visibility: w::ShaderStages::FRAGMENT,
            ty: w::BindingType::Texture {
                sample_type: w::TextureSampleType::Float { filterable: true },
                view_dimension: w::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let group0 = d.create_bind_group_layout(&w::BindGroupLayoutDescriptor {
            label: Some("smaa group0"),
            entries: &[
                tex(0),
                w::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: w::ShaderStages::VERTEX_FRAGMENT,
                    ty: w::BindingType::Buffer {
                        ty: w::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                w::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: w::ShaderStages::FRAGMENT,
                    ty: w::BindingType::Sampler(w::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let group1 = d.create_bind_group_layout(&w::BindGroupLayoutDescriptor {
            label: Some("smaa group1"),
            entries: &[tex(0), tex(1), tex(2), tex(3)],
        });
        let sampler = d.create_sampler(&w::SamplerDescriptor {
            label: Some("smaa"),
            mag_filter: w::FilterMode::Linear,
            min_filter: w::FilterMode::Linear,
            mipmap_filter: w::MipmapFilterMode::Nearest,
            address_mode_u: w::AddressMode::ClampToEdge,
            address_mode_v: w::AddressMode::ClampToEdge,
            address_mode_w: w::AddressMode::ClampToEdge,
            ..Default::default()
        });
        Self {
            cold_cache: cache.cloned(),
            edge: None,
            weight: None,
            neighborhood: None,
            group0,
            group1,
            sampler,
            uniform: d.create_buffer(&w::BufferDescriptor {
                label: Some("smaa uniform"),
                size: size_of::<SmaaGpu>() as u64,
                usage: w::BufferUsages::UNIFORM | w::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            placeholder: None,
            area: None,
            search: None,
            targets: None,
        }
    }

    fn build_pipelines(
        &mut self,
        d: &w::Device,
        module: &w::ShaderModule,
        cache: Option<&w::PipelineCache>,
    ) {
        let layout = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("smaa"),
            bind_group_layouts: &[Some(&self.group0), Some(&self.group1)],
            immediate_size: 0,
        });
        let pipe = |vs: &str, fs: &str, format: Format| {
            d.create_counted_render_pipeline(&w::RenderPipelineDescriptor {
                label: Some(fs),
                layout: Some(&layout),
                vertex: w::VertexState {
                    module,
                    entry_point: Some(vs),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(w::FragmentState {
                    module,
                    entry_point: Some(fs),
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
        };
        self.edge = Some(pipe(
            "edge_detection_vertex_main",
            "luma_edge_detection_fragment_main",
            Format::Rg8Unorm,
        ));
        self.weight = Some(pipe(
            "blending_weight_calculation_vertex_main",
            "blending_weight_calculation_fragment_main",
            FINAL,
        ));
        self.neighborhood = Some(pipe(
            "neighborhood_blending_vertex_main",
            "neighborhood_blending_fragment_main",
            FINAL,
        ));
    }

    fn ensure_pipelines(&mut self, d: &w::Device) {
        if self.edge.is_some() {
            return;
        }
        let module = d.create_shader_module(w::ShaderModuleDescriptor {
            label: Some("smaa"),
            source: w::ShaderSource::Wgsl(
                crate::shader_hot::cold_source(crate::shader_hot::ShaderUnit::Smaa)
                    .into_single_source()
                    .into(),
            ),
        });
        let cache = self.cold_cache.clone();
        self.build_pipelines(d, &module, cache.as_ref());
    }

    #[cfg(feature = "shader-hot")]
    pub fn rebuild_pipelines(
        &mut self,
        d: &w::Device,
        module: &w::ShaderModule,
        cache: Option<&w::PipelineCache>,
    ) {
        self.build_pipelines(d, module, cache);
    }

    fn ensure_luts(&mut self, d: &w::Device, q: &w::Queue) {
        if self.area.is_some() {
            return;
        }
        let area = texture(
            d,
            [160, 560],
            Format::Rg8Unorm,
            Usage::TEXTURE_BINDING | Usage::COPY_DST,
            "smaa area lut",
        );
        upload_tight(q, &area, include_bytes!("smaa_area_lut.bin"), 160, 560, 2);
        let search = texture(
            d,
            [64, 16],
            Format::R8Unorm,
            Usage::TEXTURE_BINDING | Usage::COPY_DST,
            "smaa search lut",
        );
        upload_tight(q, &search, include_bytes!("smaa_search_lut.bin"), 64, 16, 1);
        let placeholder = texture(
            d,
            [1, 1],
            FINAL,
            Usage::TEXTURE_BINDING | Usage::COPY_DST,
            "smaa placeholder",
        );
        upload_tight(q, &placeholder, &[0, 0, 0, 255], 1, 1, 4);
        self.area = Some(area.create_view(&Default::default()));
        self.search = Some(search.create_view(&Default::default()));
        self.placeholder = Some(placeholder.create_view(&Default::default()));
    }

    fn ensure_targets(&mut self, d: &w::Device, size: [u32; 2]) {
        if self.targets.as_ref().is_some_and(|t| t.size == size) {
            return;
        }
        let color = texture(
            d,
            size,
            FINAL,
            Usage::TEXTURE_BINDING | Usage::COPY_DST,
            "smaa color",
        );
        let edges = texture(
            d,
            size,
            Format::Rg8Unorm,
            Usage::TEXTURE_BINDING | Usage::RENDER_ATTACHMENT,
            "smaa edges",
        );
        let blend = texture(
            d,
            size,
            FINAL,
            Usage::TEXTURE_BINDING | Usage::RENDER_ATTACHMENT,
            "smaa blend",
        );
        self.targets = Some(Targets {
            size,
            color: color.create_view(&Default::default()),
            edges: edges.create_view(&Default::default()),
            blend: blend.create_view(&Default::default()),
        });
    }

    /// Copy the tonemapped image in `target`, then edge, weight and neighborhood.
    /// The neighborhood pass writes the result back into the same view.
    /// [`SmaaPreset::Off`] allocates nothing.
    #[allow(clippy::too_many_arguments)]
    pub fn encode(
        &mut self,
        d: &w::Device,
        q: &w::Queue,
        enc: &mut w::CommandEncoder,
        target: &w::TextureView,
        size: [u32; 2],
        preset: SmaaPreset,
        mut profiler: Option<&mut super::timing::PassProfiler>,
    ) -> anyhow::Result<()> {
        let Some(quality) = preset.quality() else {
            return Ok(());
        };
        if size[0] == 0 || size[1] == 0 {
            return Ok(());
        }
        self.ensure_pipelines(d);
        self.ensure_luts(d, q);
        self.ensure_targets(d, size);
        let (width, height) = (size[0] as f32, size[1] as f32);
        let gpu = SmaaGpu {
            rt_metrics: [1.0 / width, 1.0 / height, width, height],
            quality: [
                quality.threshold,
                quality.max_search_steps as f32,
                quality.max_search_steps_diag as f32,
                quality.corner_rounding_norm,
            ],
            flags: [
                if quality.diag { 1.0 } else { 0.0 },
                if quality.corner { 1.0 } else { 0.0 },
                0.0,
                0.0,
            ],
        };
        let bytes = bytemuck::bytes_of(&gpu);
        q.write_buffer(&self.uniform, 0, bytes);
        super::gpu_profile::record_buffer_upload(bytes.len() as u64);
        let (color_view, edges_view, blend_view) = {
            let targets = self.targets.as_ref().unwrap();
            enc.copy_texture_to_texture(
                target.texture().as_image_copy(),
                targets.color.texture().as_image_copy(),
                w::Extent3d {
                    width: size[0],
                    height: size[1],
                    depth_or_array_layers: 1,
                },
            );
            (targets.color.clone(), targets.edges.clone(), targets.blend.clone())
        };
        let area = self.area.clone().unwrap();
        let search = self.search.clone().unwrap();
        let placeholder = self.placeholder.clone().unwrap();
        let group0 = self.bind_group0(d, &color_view);
        let edges_group = self.bind_group1(d, &placeholder, &area, &search, &placeholder);
        let weight_group = self.bind_group1(d, &edges_view, &area, &search, &placeholder);
        let blend_group = self.bind_group1(d, &placeholder, &area, &search, &blend_view);
        let edge = self.edge.as_ref().unwrap();
        let weight = self.weight.as_ref().unwrap();
        let neighborhood = self.neighborhood.as_ref().unwrap();
        let s_edge = profiler.as_mut().and_then(|p| p.scope("smaa_edge"));
        let s_weight = profiler.as_mut().and_then(|p| p.scope("smaa_weight"));
        let s_blend = profiler.as_mut().and_then(|p| p.scope("smaa_blend"));
        let prof_ref = profiler.as_deref();
        Self::pass(
            enc,
            "smaa edges",
            edge,
            &group0,
            &edges_group,
            &edges_view,
            prof_ref.and_then(|p| p.writes(s_edge)),
        );
        Self::pass(
            enc,
            "smaa weights",
            weight,
            &group0,
            &weight_group,
            &blend_view,
            prof_ref.and_then(|p| p.writes(s_weight)),
        );
        Self::pass(
            enc,
            "smaa blend",
            neighborhood,
            &group0,
            &blend_group,
            target,
            prof_ref.and_then(|p| p.writes(s_blend)),
        );
        Ok(())
    }

    fn bind_group0(&self, d: &w::Device, color: &w::TextureView) -> w::BindGroup {
        super::gpu_profile::record_bind_group_create();
        d.create_bind_group(&w::BindGroupDescriptor {
            label: Some("smaa group0"),
            layout: &self.group0,
            entries: &[
                w::BindGroupEntry {
                    binding: 0,
                    resource: w::BindingResource::TextureView(color),
                },
                w::BindGroupEntry {
                    binding: 1,
                    resource: self.uniform.as_entire_binding(),
                },
                w::BindGroupEntry {
                    binding: 2,
                    resource: w::BindingResource::Sampler(&self.sampler),
                },
            ],
        })
    }

    fn bind_group1(
        &self,
        d: &w::Device,
        edges: &w::TextureView,
        area: &w::TextureView,
        search: &w::TextureView,
        blend: &w::TextureView,
    ) -> w::BindGroup {
        super::gpu_profile::record_bind_group_create();
        d.create_bind_group(&w::BindGroupDescriptor {
            label: Some("smaa group1"),
            layout: &self.group1,
            entries: &[
                w::BindGroupEntry {
                    binding: 0,
                    resource: w::BindingResource::TextureView(edges),
                },
                w::BindGroupEntry {
                    binding: 1,
                    resource: w::BindingResource::TextureView(area),
                },
                w::BindGroupEntry {
                    binding: 2,
                    resource: w::BindingResource::TextureView(search),
                },
                w::BindGroupEntry {
                    binding: 3,
                    resource: w::BindingResource::TextureView(blend),
                },
            ],
        })
    }

    fn pass(
        enc: &mut w::CommandEncoder,
        label: &str,
        pipe: &w::RenderPipeline,
        group0: &w::BindGroup,
        group1: &w::BindGroup,
        view: &w::TextureView,
        timestamp_writes: Option<w::RenderPassTimestampWrites<'_>>,
    ) {
        let mut pass = enc.begin_render_pass(&w::RenderPassDescriptor {
            label: Some(label),
            timestamp_writes,
            color_attachments: &[Some(color(view, w::LoadOp::Clear(w::Color::BLACK)))],
            ..Default::default()
        });
        pass.set_pipeline(pipe);
        pass.set_bind_group(0, group0, &[]);
        pass.set_bind_group(1, group1, &[]);
        pass.draw(0..3, 0..1);
        super::gpu_profile::record_draw(super::gpu_profile::DrawKind::Post, 1, 1);
    }
}

/// `write_texture` requires a 256-byte row stride. The embedded LUTs are tightly packed.
fn upload_tight(q: &w::Queue, tex: &w::Texture, tight: &[u8], width: u32, height: u32, bpp: u32) {
    let row = (width * bpp) as usize;
    let padded = row.div_ceil(256) * 256;
    let mut buf = vec![0u8; padded * height as usize];
    for y in 0..height as usize {
        let src = y * row;
        let dst = y * padded;
        buf[dst..dst + row].copy_from_slice(&tight[src..src + row]);
    }
    q.write_texture(
        w::TexelCopyTextureInfo {
            texture: tex,
            mip_level: 0,
            origin: w::Origin3d::ZERO,
            aspect: w::TextureAspect::All,
        },
        &buf,
        w::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(padded as u32),
            rows_per_image: Some(height),
        },
        w::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smaa_preset_defaults_off_and_matches_bevy_quality() {
        assert_eq!(SmaaPreset::default(), SmaaPreset::Off);
        assert!(SmaaPreset::Off.quality().is_none());
        let low = SmaaPreset::Low.quality().unwrap();
        assert!((low.threshold - 0.15).abs() < 1e-6);
        assert_eq!(low.max_search_steps, 4);
        assert!(!low.diag && !low.corner);
        let medium = SmaaPreset::Medium.quality().unwrap();
        assert!((medium.threshold - 0.1).abs() < 1e-6);
        assert_eq!(medium.max_search_steps, 8);
        assert!(!medium.diag && !medium.corner);
        let high = SmaaPreset::High.quality().unwrap();
        assert!((high.threshold - 0.1).abs() < 1e-6);
        assert_eq!((high.max_search_steps, high.max_search_steps_diag), (16, 8));
        assert!((high.corner_rounding_norm - 0.25).abs() < 1e-6);
        assert!(high.diag && high.corner);
        let ultra = SmaaPreset::Ultra.quality().unwrap();
        assert!((ultra.threshold - 0.05).abs() < 1e-6);
        assert_eq!((ultra.max_search_steps, ultra.max_search_steps_diag), (32, 16));
        assert!(ultra.diag && ultra.corner);
        assert_eq!(SmaaPreset::parse("off").unwrap(), SmaaPreset::Off);
        assert_eq!(SmaaPreset::parse("high").unwrap(), SmaaPreset::High);
        assert!(SmaaPreset::parse("SMAA").is_err());
    }

    #[test]
    fn smaa_luts_are_the_decoded_bevy_payloads() {
        let area = include_bytes!("smaa_area_lut.bin");
        let search = include_bytes!("smaa_search_lut.bin");
        assert_eq!(area.len(), 160 * 560 * 2);
        assert_eq!(search.len(), 64 * 16);
        assert!(area.iter().any(|b| *b != 0));
        assert!(search.iter().any(|b| *b != 0));
    }

    #[test]
    fn smaa_shader_uses_only_its_post_process_bindings() {
        let module = w::naga::front::wgsl::parse_str(include_str!("smaa.wgsl")).unwrap();
        let mut bindings: Vec<_> = module
            .global_variables
            .iter()
            .filter_map(|(_, var)| var.binding.map(|b| (b.group, b.binding)))
            .collect();
        bindings.sort_unstable();
        assert_eq!(bindings, [(0, 0), (0, 1), (0, 2), (1, 0), (1, 1), (1, 2), (1, 3)]);
    }
}
