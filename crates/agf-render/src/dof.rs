//! Physically based depth of field (ADR-025, docs/08 §8.3j): thin-lens circle of confusion from
//! the camera's focal length, f-number, sensor and focus distance, a half-resolution
//! golden-angle gather and a full-resolution blend by the per-pixel CoC. Runs on the HDR image
//! after the temporal stage and before exposure / bloom / tone mapping, reading the prepass
//! depth. Off by default (`DepthOfField::enabled`): nothing runs, frames are byte-identical.
use super::*;
use glam::{Mat4, Vec3};

/// Lens and focus of the shot camera.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DepthOfField {
    pub enabled: bool,
    pub focal_length_mm: f32,
    pub aperture_f: f32,
    pub focus_distance_m: f32,
    /// Vertical sensor size (mm) the image height maps to.
    pub sensor_height_mm: f32,
    /// Largest blur radius in output pixels.
    pub max_coc_px: f32,
    /// Gather taps per half-resolution pixel.
    pub taps: u32,
}

impl Default for DepthOfField {
    fn default() -> Self {
        Self {
            enabled: false,
            focal_length_mm: 50.0,
            aperture_f: 4.0,
            focus_distance_m: 10.0,
            sensor_height_mm: 24.0,
            max_coc_px: 24.0,
            taps: 48,
        }
    }
}

impl DepthOfField {
    /// Signed circle-of-confusion diameter in output pixels for an object at `distance_m`
    /// (negative in front of the focus plane), unclamped.
    pub fn coc_px(&self, distance_m: f32, image_height_px: f32) -> f32 {
        self.coc_scale(image_height_px) * (distance_m - self.focus_distance_m)
            / distance_m.max(1e-3)
    }
    /// `f² / (N (S1 − f))` on the sensor, in output pixels per unit of `(S2 − S1) / S2`.
    pub fn coc_scale(&self, image_height_px: f32) -> f32 {
        let f = self.focal_length_mm * 1e-3;
        let s1 = self.focus_distance_m.max(f * 1.01);
        let sensor = (self.sensor_height_mm * 1e-3).max(1e-4);
        f * f / (self.aperture_f.max(0.5) * (s1 - f)) / sensor * image_height_px
    }
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Pod, Zeroable)]
struct DofGpu {
    inv_view_proj: [f32; 16],
    eye: [f32; 4],
    forward: [f32; 4],
    size: [f32; 4],
    params: [f32; 4],
    viewport: [f32; 4],
}

struct Targets {
    size: [u32; 2],
    color: w::TextureView,
    depth: w::TextureView,
    half: w::TextureView,
    blur: w::TextureView,
    out: w::TextureView,
    coc_group: w::BindGroup,
    gather_group: w::BindGroup,
    blend_group: w::BindGroup,
}

pub(crate) struct DofPass {
    coc_pipe: w::RenderPipeline,
    gather_pipe: w::RenderPipeline,
    blend_pipe: w::RenderPipeline,
    layout: w::BindGroupLayout,
    sampler: w::Sampler,
    uniform: w::Buffer,
    placeholder: w::TextureView,
    targets: Option<Targets>,
    /// Bumped when the output view changes (post-chain bind-group cache key).
    pub generation: u64,
}

impl DofPass {
    pub fn new(d: &w::Device, cache: Option<&w::PipelineCache>) -> Self {
        let module = d.create_shader_module(w::ShaderModuleDescriptor {
            label: Some("depth of field"),
            source: w::ShaderSource::Wgsl(
                crate::shader_hot::cold_source(crate::shader_hot::ShaderUnit::Dof)
                    .into_single_source()
                    .into(),
            ),
        });
        let tex = |binding, depth: bool| w::BindGroupLayoutEntry {
            binding,
            visibility: w::ShaderStages::FRAGMENT,
            ty: w::BindingType::Texture {
                sample_type: if depth {
                    w::TextureSampleType::Depth
                } else {
                    w::TextureSampleType::Float { filterable: true }
                },
                view_dimension: w::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = d.create_bind_group_layout(&w::BindGroupLayoutDescriptor {
            label: Some("depth of field"),
            entries: &[
                w::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: w::ShaderStages::FRAGMENT,
                    ty: w::BindingType::Buffer {
                        ty: w::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                tex(1, false),
                tex(2, true),
                tex(3, false),
                tex(4, false),
                w::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: w::ShaderStages::FRAGMENT,
                    ty: w::BindingType::Sampler(w::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pl = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("depth of field"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipe = |entry: &str| {
            d.create_counted_render_pipeline(&w::RenderPipelineDescriptor {
                label: Some(entry),
                layout: Some(&pl),
                vertex: w::VertexState {
                    module: &module,
                    entry_point: Some("fullscreen_vs"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(w::FragmentState {
                    module: &module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(w::ColorTargetState {
                        format: LINEAR,
                        blend: None,
                        write_mask: w::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache,
            })
        };
        let sampler = d.create_sampler(&w::SamplerDescriptor {
            label: Some("dof"),
            mag_filter: w::FilterMode::Linear,
            min_filter: w::FilterMode::Linear,
            ..Default::default()
        });
        let placeholder = texture(d, [1, 1], LINEAR, Usage::TEXTURE_BINDING, "dof placeholder")
            .create_view(&Default::default());
        Self {
            coc_pipe: pipe("coc_fs"),
            gather_pipe: pipe("gather_fs"),
            blend_pipe: pipe("blend_fs"),
            layout,
            sampler,
            uniform: d.create_buffer(&w::BufferDescriptor {
                label: Some("dof uniform"),
                size: size_of::<DofGpu>() as u64,
                usage: w::BufferUsages::UNIFORM | w::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            placeholder,
            targets: None,
            generation: 0,
        }
    }

    #[cfg(feature = "shader-hot")]
    pub fn rebuild_pipelines(
        &mut self,
        d: &w::Device,
        module: &w::ShaderModule,
        cache: Option<&w::PipelineCache>,
    ) {
        let pl = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("depth of field"),
            bind_group_layouts: &[Some(&self.layout)],
            immediate_size: 0,
        });
        let pipe = |entry: &str| {
            d.create_counted_render_pipeline(&w::RenderPipelineDescriptor {
                label: Some(entry),
                layout: Some(&pl),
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
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(w::ColorTargetState {
                        format: LINEAR,
                        blend: None,
                        write_mask: w::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache,
            })
        };
        self.coc_pipe = pipe("coc_fs");
        self.gather_pipe = pipe("gather_fs");
        self.blend_pipe = pipe("blend_fs");
    }

    /// Generation the output will have after `encode` with these inputs.
    pub fn next_generation(
        &self,
        size: [u32; 2],
        color: &w::TextureView,
        depth: &w::TextureView,
    ) -> u64 {
        let same = self
            .targets
            .as_ref()
            .is_some_and(|t| t.size == size && &t.color == color && &t.depth == depth);
        if same {
            self.generation
        } else {
            self.generation + 1
        }
    }

    fn ensure(
        &mut self,
        d: &w::Device,
        size: [u32; 2],
        color: &w::TextureView,
        depth: &w::TextureView,
    ) {
        if self
            .targets
            .as_ref()
            .is_some_and(|t| t.size == size && &t.color == color && &t.depth == depth)
        {
            return;
        }
        let half_size = [size[0].div_ceil(2), size[1].div_ceil(2)];
        let rt = Usage::RENDER_ATTACHMENT | Usage::TEXTURE_BINDING;
        let half = texture(d, half_size, LINEAR, rt, "dof half").create_view(&Default::default());
        let blur = texture(d, half_size, LINEAR, rt, "dof blur").create_view(&Default::default());
        let out = texture(d, size, LINEAR, rt, "dof out").create_view(&Default::default());
        let group = |label, c: &w::TextureView, h: &w::TextureView, b: &w::TextureView| {
            d.create_bind_group(&w::BindGroupDescriptor {
                label: Some(label),
                layout: &self.layout,
                entries: &[
                    w::BindGroupEntry {
                        binding: 0,
                        resource: self.uniform.as_entire_binding(),
                    },
                    w::BindGroupEntry {
                        binding: 1,
                        resource: w::BindingResource::TextureView(c),
                    },
                    w::BindGroupEntry {
                        binding: 2,
                        resource: w::BindingResource::TextureView(depth),
                    },
                    w::BindGroupEntry {
                        binding: 3,
                        resource: w::BindingResource::TextureView(h),
                    },
                    w::BindGroupEntry {
                        binding: 4,
                        resource: w::BindingResource::TextureView(b),
                    },
                    w::BindGroupEntry {
                        binding: 5,
                        resource: w::BindingResource::Sampler(&self.sampler),
                    },
                ],
            })
        };
        let p = &self.placeholder;
        let coc_group = group("dof coc", color, p, p);
        let gather_group = group("dof gather", p, &half, p);
        let blend_group = group("dof blend", color, p, &blur);
        self.targets = Some(Targets {
            size,
            color: color.clone(),
            depth: depth.clone(),
            half,
            blur,
            out,
            coc_group,
            gather_group,
            blend_group,
        });
        self.generation += 1;
    }

    /// Blur `color` (HDR, output size) by depth; returns the view holding the result.
    #[allow(clippy::too_many_arguments)]
    pub fn encode(
        &mut self,
        d: &w::Device,
        q: &w::Queue,
        enc: &mut w::CommandEncoder,
        cfg: &DepthOfField,
        color: &w::TextureView,
        depth: &w::TextureView,
        size: [u32; 2],
        depth_viewport: [u32; 4],
        view_proj: Mat4,
        eye: Vec3,
        forward: Vec3,
        mut profiler: Option<&mut super::timing::PassProfiler>,
    ) -> &w::TextureView {
        self.ensure(d, size, color, depth);
        let g = DofGpu {
            inv_view_proj: view_proj.inverse().to_cols_array(),
            eye: [eye.x, eye.y, eye.z, cfg.focus_distance_m.max(0.01)],
            forward: [
                forward.x,
                forward.y,
                forward.z,
                cfg.coc_scale(size[1] as f32),
            ],
            size: [
                size[0] as f32,
                size[1] as f32,
                size[0].div_ceil(2) as f32,
                size[1].div_ceil(2) as f32,
            ],
            params: [
                cfg.max_coc_px.max(1.0),
                cfg.taps.clamp(8, 128) as f32,
                0.0,
                0.0,
            ],
            viewport: depth_viewport.map(|v| v as f32),
        };
        let bytes = bytemuck::bytes_of(&g);
        q.write_buffer(&self.uniform, 0, bytes);
        super::gpu_profile::record_buffer_upload(bytes.len() as u64);
        let t = self.targets.as_ref().expect("dof targets");
        for (scope_name, label, view, pipe, group) in [
            ("dof_coc", "dof coc", &t.half, &self.coc_pipe, &t.coc_group),
            ("dof_gather", "dof gather", &t.blur, &self.gather_pipe, &t.gather_group),
            ("dof_blend", "dof blend", &t.out, &self.blend_pipe, &t.blend_group),
        ] {
            let scope = profiler.as_mut().and_then(|p| p.scope(scope_name));
            let mut pass = enc.begin_render_pass(&w::RenderPassDescriptor {
                label: Some(label),
                timestamp_writes: profiler.as_ref().and_then(|p| p.writes(scope)),
                color_attachments: &[Some(color_attachment(view))],
                ..Default::default()
            });
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..3, 0..1);
            super::gpu_profile::record_draw(super::gpu_profile::DrawKind::Post, 1, 1);
        }
        &t.out
    }
}

fn color_attachment(view: &w::TextureView) -> w::RenderPassColorAttachment<'_> {
    w::RenderPassColorAttachment {
        view,
        resolve_target: None,
        depth_slice: None,
        ops: w::Operations {
            load: w::LoadOp::Clear(w::Color::BLACK),
            store: w::StoreOp::Store,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coc_follows_the_thin_lens() {
        let d = DepthOfField {
            enabled: true,
            focal_length_mm: 100.0,
            aperture_f: 2.8,
            focus_distance_m: 50.0,
            sensor_height_mm: 24.0,
            ..Default::default()
        };
        // In focus: zero; behind grows toward the infinity limit; in front is negative.
        assert_eq!(d.coc_px(50.0, 1440.0), 0.0);
        let inf = d.coc_px(1.0e9, 1440.0);
        // f^2 / (N (S1 - f)) = 0.01 / (2.8 * 49.9) m = 71.6 um on a 24 mm / 1440 px sensor.
        let expect = 0.01 / (2.8 * 49.9) / 0.024 * 1440.0;
        assert!((inf - expect).abs() < 0.05, "{inf} vs {expect}");
        assert!(d.coc_px(25.0, 1440.0) < 0.0);
        assert!((d.coc_px(25.0, 1440.0) + expect).abs() < 0.05);
        // Stopping down shrinks the blur proportionally.
        let f8 = DepthOfField {
            aperture_f: 8.0,
            ..d
        };
        assert!((f8.coc_px(1.0e9, 1440.0) * 8.0 / 2.8 - inf).abs() < 1e-3);
    }
}
