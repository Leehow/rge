//! Skinned motion vectors (ADR-026, docs/08 §8.3c): a velocity target written after the
//! prepass for meshes with a joint palette, from the previous frame's palette and object
//! transform. The temporal resolve uses it where written and falls back to camera
//! reprojection of the depth elsewhere.
use super::*;

/// Velocity target format: rg = uv motion (current - previous), b = written flag.
pub(crate) const MOTION: Format = Format::Rgba16Float;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct MotionGpu {
    pub cur_vp: [f32; 16],
    pub prev_vp: [f32; 16],
}

pub(crate) fn layouts(d: &w::Device) -> [w::BindGroupLayout; 2] {
    let storage = |binding| w::BindGroupLayoutEntry {
        binding,
        visibility: w::ShaderStages::VERTEX,
        ty: w::BindingType::Buffer { ty: w::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None },
        count: None,
    };
    let uniform = |binding| w::BindGroupLayoutEntry {
        binding,
        visibility: w::ShaderStages::VERTEX,
        ty: w::BindingType::Buffer { ty: w::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
        count: None,
    };
    [
        d.create_bind_group_layout(&w::BindGroupLayoutDescriptor { label: Some("motion pose"), entries: &[uniform(0), storage(1), storage(2), uniform(3)] }),
        d.create_bind_group_layout(&w::BindGroupLayoutDescriptor { label: Some("motion previous objects"), entries: &[storage(0)] }),
    ]
}

pub(crate) fn pipeline(
    d: &w::Device,
    layouts: &[w::BindGroupLayout; 2],
    vertex: w::VertexBufferLayout<'_>,
    cache: Option<&w::PipelineCache>,
) -> w::RenderPipeline {
    let module = d.create_shader_module(w::ShaderModuleDescriptor {
        label: Some("skinned motion vectors"),
        source: w::ShaderSource::Wgsl(
            crate::shader_hot::cold_source(crate::shader_hot::ShaderUnit::Motion)
                .into_single_source()
                .into(),
        ),
    });
    pipeline_from_module(d, &module, layouts, vertex, cache)
}

pub(crate) fn pipeline_from_module(
    d: &w::Device,
    module: &w::ShaderModule,
    layouts: &[w::BindGroupLayout; 2],
    vertex: w::VertexBufferLayout<'_>,
    cache: Option<&w::PipelineCache>,
) -> w::RenderPipeline {
    let layout = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
        label: Some("skinned motion vectors"),
        bind_group_layouts: &[Some(&layouts[0]), Some(&layouts[1])],
        immediate_size: 0,
    });
    let [objects, tints] = abi::vertex_layouts();
    d.create_counted_render_pipeline(&w::RenderPipelineDescriptor {
        label: Some("skinned motion vectors"),
        layout: Some(&layout),
        vertex: w::VertexState { module, entry_point: Some("vertex"), buffers: &[objects, tints, Some(vertex)], compilation_options: Default::default() },
        primitive: Default::default(),
        depth_stencil: Some(w::DepthStencilState {
            format: DEPTH,
            depth_write_enabled: Some(false),
            depth_compare: Some(w::CompareFunction::LessEqual),
            stencil: Default::default(),
            // The prepass wrote this surface with a different shader; pull toward the camera so
            // the same surface passes and anything behind stays hidden.
            bias: w::DepthBiasState { constant: -8, slope_scale: -2.0, clamp: 0.0 },
        }),
        multisample: Default::default(),
        fragment: Some(w::FragmentState {
            module,
            entry_point: Some("fragment"),
            compilation_options: Default::default(),
            targets: &[Some(w::ColorTargetState { format: MOTION, blend: None, write_mask: w::ColorWrites::ALL })],
        }),
        multiview_mask: None,
        cache,
    })
}

/// The velocity target (render resolution) and its zero fallback.
pub(crate) struct MotionTarget {
    pub size: [u32; 2],
    pub texture: w::Texture,
    pub view: w::TextureView,
}
impl MotionTarget {
    pub fn new(d: &w::Device, size: [u32; 2]) -> Self {
        let texture = d.create_texture(&w::TextureDescriptor {
            label: Some("motion vectors"),
            size: w::Extent3d { width: size[0].max(1), height: size[1].max(1), depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: w::TextureDimension::D2,
            format: MOTION,
            usage: w::TextureUsages::RENDER_ATTACHMENT | w::TextureUsages::TEXTURE_BINDING | w::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        Self { size, texture, view }
    }
}
