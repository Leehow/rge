//! Instanced alpha-only soft particles from c2e2bb4f, after HDR clouds.
use super::*;
use agf_core::particles::{
    sim::RenderParticle,
    sprites::{SPRITE_PX, mip_chain, smoke},
};

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct InstanceGpu {
    data: [[f32; 4]; 4],
}

const ATTRS: [w::VertexAttribute; 4] =
    w::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4];

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct FrameGpu {
    view_proj: [f32; 16],
    inv_view_proj: [f32; 16],
    eye: [f32; 4],
    right: [f32; 4],
    up: [f32; 4],
    forward: [f32; 4],
    viewport: [f32; 4],
}

pub(crate) struct ParticleCamera {
    pub raster: glam::Mat4,
    pub unjittered: glam::Mat4,
    pub eye: glam::Vec3,
    pub viewport: [u32; 4],
}

pub(crate) struct ParticlePass {
    pipe: w::RenderPipeline,
    frame_layout: w::BindGroupLayout,
    shadow_layout: w::BindGroupLayout,
    frame: w::Buffer,
    sampler: w::Sampler,
    sprite: w::TextureView,
    instances: w::Buffer,
    scratch: Vec<(f32, InstanceGpu)>,
    upload: Vec<InstanceGpu>,
}

fn upload_sprite(d: &w::Device, q: &w::Queue) -> w::TextureView {
    let tex = d.create_texture(&w::TextureDescriptor {
        label: Some("smoke sprite"),
        size: w::Extent3d {
            width: SPRITE_PX,
            height: SPRITE_PX,
            depth_or_array_layers: 1,
        },
        mip_level_count: SPRITE_PX.trailing_zeros() + 1,
        sample_count: 1,
        dimension: w::TextureDimension::D2,
        format: Format::Rgba8Unorm,
        usage: Usage::TEXTURE_BINDING | Usage::COPY_DST,
        view_formats: &[],
    });
    for (mip, data) in mip_chain(&smoke()).iter().enumerate() {
        let px = (SPRITE_PX >> mip).max(1);
        q.write_texture(
            w::TexelCopyTextureInfo {
                texture: &tex,
                mip_level: mip as u32,
                origin: w::Origin3d::ZERO,
                aspect: w::TextureAspect::All,
            },
            data,
            w::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(px * 4),
                rows_per_image: Some(px),
            },
            w::Extent3d {
                width: px,
                height: px,
                depth_or_array_layers: 1,
            },
        );
    }
    tex.create_view(&Default::default())
}

fn shadow_layout(d: &w::Device) -> w::BindGroupLayout {
    d.create_bind_group_layout(&w::BindGroupLayoutDescriptor {
        label: Some("particle sun shadow (vertex)"),
        entries: &[
            w::BindGroupLayoutEntry {
                binding: 0,
                visibility: w::ShaderStages::VERTEX,
                ty: w::BindingType::Buffer {
                    ty: w::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            w::BindGroupLayoutEntry {
                binding: 1,
                visibility: w::ShaderStages::VERTEX,
                ty: w::BindingType::Texture {
                    sample_type: w::TextureSampleType::Depth,
                    view_dimension: w::TextureViewDimension::D2Array,
                    multisampled: false,
                },
                count: None,
            },
            w::BindGroupLayoutEntry {
                binding: 2,
                visibility: w::ShaderStages::VERTEX,
                ty: w::BindingType::Sampler(w::SamplerBindingType::Comparison),
                count: None,
            },
        ],
    })
}

fn frame_layout(d: &w::Device) -> w::BindGroupLayout {
    let vf = w::ShaderStages::VERTEX | w::ShaderStages::FRAGMENT;
    d.create_bind_group_layout(&w::BindGroupLayoutDescriptor {
        label: Some("particle frame"),
        entries: &[
            w::BindGroupLayoutEntry {
                binding: 0,
                visibility: vf,
                ty: w::BindingType::Buffer {
                    ty: w::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            w::BindGroupLayoutEntry {
                binding: 1,
                visibility: w::ShaderStages::FRAGMENT,
                ty: w::BindingType::Texture {
                    sample_type: w::TextureSampleType::Float { filterable: true },
                    view_dimension: w::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            w::BindGroupLayoutEntry {
                binding: 2,
                visibility: w::ShaderStages::FRAGMENT,
                ty: w::BindingType::Sampler(w::SamplerBindingType::Filtering),
                count: None,
            },
            w::BindGroupLayoutEntry {
                binding: 3,
                visibility: w::ShaderStages::FRAGMENT,
                ty: w::BindingType::Texture {
                    sample_type: w::TextureSampleType::Depth,
                    view_dimension: w::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
        ],
    })
}

fn pipeline(
    d: &w::Device,
    shader: &w::ShaderModule,
    lights: &lighting::Lights,
    frame: &w::BindGroupLayout,
    shadow: &w::BindGroupLayout,
    cache: Option<&w::PipelineCache>,
) -> w::RenderPipeline {
    let layout = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
        label: Some("particles"),
        bind_group_layouts: &[Some(frame), Some(&lights.layout), Some(shadow)],
        immediate_size: 0,
    });
    d.create_counted_render_pipeline(&w::RenderPipelineDescriptor {
        label: Some("particles"),
        layout: Some(&layout),
        vertex: w::VertexState {
            module: shader,
            entry_point: Some("vertex"),
            buffers: &[Some(w::VertexBufferLayout {
                array_stride: size_of::<InstanceGpu>() as u64,
                step_mode: w::VertexStepMode::Instance,
                attributes: &ATTRS,
            })],
            compilation_options: Default::default(),
        },
        primitive: w::PrimitiveState {
            cull_mode: None,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(w::FragmentState {
            module: shader,
            entry_point: Some("fragment"),
            compilation_options: Default::default(),
            targets: &[Some(w::ColorTargetState {
                format: LINEAR,
                blend: Some(w::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: w::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache,
    })
}

impl ParticlePass {
    pub fn new(
        d: &w::Device,
        q: &w::Queue,
        shader: &w::ShaderModule,
        lights: &lighting::Lights,
        cache: Option<&w::PipelineCache>,
    ) -> Self {
        let frame_layout = frame_layout(d);
        let shadow_layout = shadow_layout(d);
        let pipe = pipeline(d, shader, lights, &frame_layout, &shadow_layout, cache);
        Self {
            pipe,
            frame_layout,
            shadow_layout,
            frame: d.create_buffer(&w::BufferDescriptor {
                label: Some("particle frame"),
                size: size_of::<FrameGpu>() as u64,
                usage: w::BufferUsages::UNIFORM | w::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            sampler: d.create_sampler(&w::SamplerDescriptor {
                label: Some("smoke sprite"),
                mag_filter: w::FilterMode::Linear,
                min_filter: w::FilterMode::Linear,
                mipmap_filter: w::MipmapFilterMode::Linear,
                ..Default::default()
            }),
            sprite: upload_sprite(d, q),
            instances: d.create_buffer(&w::BufferDescriptor {
                label: Some("particle instances"),
                size: (agf_core::particles::sim::MAX_PARTICLES * size_of::<InstanceGpu>()) as u64,
                usage: w::BufferUsages::VERTEX | w::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            scratch: Vec::new(),
            upload: Vec::new(),
        }
    }

    /// Build separately: the caller installs only after both validation scopes succeed.
    pub fn candidate(
        &self,
        d: &w::Device,
        shader: &w::ShaderModule,
        lights: &lighting::Lights,
        cache: Option<&w::PipelineCache>,
    ) -> w::RenderPipeline {
        pipeline(d, shader, lights, &self.frame_layout, &self.shadow_layout, cache)
    }

    pub fn install(&mut self, pipe: w::RenderPipeline) {
        self.pipe = pipe;
    }

    pub fn prepare(&mut self, q: &w::Queue, list: &[RenderParticle], cam: &ParticleCamera) {
        let inv = cam.unjittered.inverse();
        let near = inv.project_point3(glam::Vec3::ZERO);
        let far = inv.project_point3(glam::Vec3::Z);
        let forward = (far - near).normalize_or(glam::Vec3::NEG_Z);
        let mid = inv.project_point3(glam::Vec3::new(0.0, 0.0, 0.5));
        let right =
            (inv.project_point3(glam::Vec3::new(0.1, 0.0, 0.5)) - mid).normalize_or(glam::Vec3::X);
        let up =
            (inv.project_point3(glam::Vec3::new(0.0, 0.1, 0.5)) - mid).normalize_or(glam::Vec3::Y);
        self.scratch.clear();
        for p in list {
            if p.color[3] <= 0.0 || p.pos_size[3] <= 0.0 {
                continue;
            }
            let pos = glam::Vec3::from_slice(&p.pos_size[..3]);
            let z = (pos - cam.eye).dot(forward);
            if z <= 0.0 {
                continue;
            }
            self.scratch.push((
                z,
                InstanceGpu {
                    data: [p.pos_size, p.vel_rot, p.color, p.shading],
                },
            ));
        }
        // Stable sort: ties retain deterministic emitter/spawn order.
        self.scratch.sort_by(|a, b| b.0.total_cmp(&a.0));
        self.upload.clear();
        self.upload.extend(self.scratch.iter().map(|x| x.1));
        if self.upload.is_empty() {
            return;
        }
        q.write_buffer(&self.instances, 0, bytemuck::cast_slice(&self.upload));
        let gpu = FrameGpu {
            view_proj: cam.raster.to_cols_array(),
            inv_view_proj: cam.raster.inverse().to_cols_array(),
            eye: cam.eye.extend(0.0).to_array(),
            right: right.extend(0.0).to_array(),
            up: up.extend(0.0).to_array(),
            forward: forward.extend(0.0).to_array(),
            viewport: cam.viewport.map(|v| v as f32),
        };
        q.write_buffer(&self.frame, 0, bytemuck::bytes_of(&gpu));
    }

    #[allow(clippy::too_many_arguments)]
    pub fn encode(
        &self,
        d: &w::Device,
        enc: &mut w::CommandEncoder,
        color: &w::TextureView,
        depth: &w::TextureView,
        lights: &lighting::Lights,
        lighting: &w::BindGroup,
        viewport: [u32; 4],
        timestamps: Option<w::RenderPassTimestampWrites<'_>>,
    ) {
        if self.upload.is_empty() {
            return;
        }
        let frame_group = d.create_bind_group(&w::BindGroupDescriptor {
            label: Some("particle frame"),
            layout: &self.frame_layout,
            entries: &[
                w::BindGroupEntry {
                    binding: 0,
                    resource: self.frame.as_entire_binding(),
                },
                w::BindGroupEntry {
                    binding: 1,
                    resource: w::BindingResource::TextureView(&self.sprite),
                },
                w::BindGroupEntry {
                    binding: 2,
                    resource: w::BindingResource::Sampler(&self.sampler),
                },
                w::BindGroupEntry {
                    binding: 3,
                    resource: w::BindingResource::TextureView(depth),
                },
            ],
        });
        let shadow_group = d.create_bind_group(&w::BindGroupDescriptor {
            label: Some("particle sun shadow"),
            layout: &self.shadow_layout,
            entries: &[
                w::BindGroupEntry {
                    binding: 0,
                    resource: lights.params.as_entire_binding(),
                },
                w::BindGroupEntry {
                    binding: 1,
                    resource: w::BindingResource::TextureView(&lights.depth),
                },
                w::BindGroupEntry {
                    binding: 2,
                    resource: w::BindingResource::Sampler(&lights.sampler),
                },
            ],
        });
        let mut pass = enc.begin_render_pass(&w::RenderPassDescriptor {
            label: Some("particles"),
            timestamp_writes: timestamps,
            color_attachments: &[Some(color_attachment(color, w::LoadOp::Load))],
            depth_stencil_attachment: None,
            ..Default::default()
        });
        let [x, y, width, height] = viewport;
        pass.set_viewport(x as f32, y as f32, width as f32, height as f32, 0.0, 1.0);
        pass.set_pipeline(&self.pipe);
        pass.set_bind_group(0, &frame_group, &[]);
        pass.set_bind_group(1, lighting, &[]);
        pass.set_bind_group(2, &shadow_group, &[]);
        pass.set_vertex_buffer(0, self.instances.slice(..));
        let n = self.upload.len() as u32;
        pass.draw(0..6, 0..n);
        super::gpu_profile::record_draw(super::gpu_profile::DrawKind::World, 2, n);
    }
}

fn color_attachment(
    view: &w::TextureView,
    load: w::LoadOp<w::Color>,
) -> w::RenderPassColorAttachment<'_> {
    w::RenderPassColorAttachment {
        view,
        resolve_target: None,
        depth_slice: None,
        ops: w::Operations {
            load,
            store: w::StoreOp::Store,
        },
    }
}
