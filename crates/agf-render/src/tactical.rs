//! Tactical overlay pass (interaction contract §10.7): soft-edged ground indicators (path
//! ribbons, rings, range and area templates, the jump arc) built on the CPU by
//! `agf_core::tactical::indicators`, and selection outlines. Outlines render each group's
//! shapes through the models' own prepass pipeline (same skinning, same alpha test) into a
//! private depth mask, then a full-screen pass draws the silhouette edge and a faint fill where
//! the shape is hidden behind the scene. Everything lands in the final display-referred target
//! after post, before the egui UI. No game rule or decal system is involved.
use crate::gpu_profile::PipelineDeviceExt;
use agf_core::tactical::indicators::OverlayMesh;
use wgpu::{self as w, util::DeviceExt};

/// One outline group: shapes (scene indices) and a display-referred colour.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OutlineGroup {
    pub shapes: Vec<usize>,
    pub color: [f32; 4],
    /// Edge width in output pixels.
    pub width_px: f32,
    /// Fill alpha (times `color.a`) where the shape is behind other geometry.
    pub occluded_alpha: f32,
}

/// What the overlay pass draws this frame.
#[derive(Clone, Debug, Default)]
pub struct TacticalOverlay {
    pub meshes: Vec<OverlayMesh>,
    pub outlines: Vec<OutlineGroup>,
    /// Indicator alpha where the scene hides them.
    pub occluded_alpha: f32,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Vertex {
    pos: [f32; 3],
    uv: [f32; 2],
    color: [f32; 4],
    style: u32,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniform {
    view_proj: [f32; 16],
    out_size: [f32; 2],
    render_size: [f32; 2],
    color: [f32; 4],
    params: [f32; 4],
}

pub(crate) struct TacticalPass {
    mesh_pipe: w::RenderPipeline,
    outline_pipe: w::RenderPipeline,
    dummy_depth: w::TextureView,
    mask: Option<([u32; 2], w::TextureView, w::TextureView)>,
}

/// Per-frame inputs the renderer hands over.
pub(crate) struct Frame<'a> {
    pub view_proj: glam::Mat4,
    pub out_size: [u32; 2],
    pub render_size: [u32; 2],
    pub scene_depth: Option<&'a w::TextureView>,
    pub seconds: f32,
}

fn blend_target(format: w::TextureFormat) -> [Option<w::ColorTargetState>; 1] {
    [Some(w::ColorTargetState { format, blend: Some(w::BlendState::PREMULTIPLIED_ALPHA_BLENDING), write_mask: w::ColorWrites::ALL })]
}

impl TacticalPass {
    pub fn new(d: &w::Device, format: w::TextureFormat, cache: Option<&w::PipelineCache>) -> Self {
        let shader = d.create_shader_module(w::ShaderModuleDescriptor { label: Some("tactical overlay"), source: w::ShaderSource::Wgsl(include_str!("tactical.wgsl").into()) });
        let attrs = w::vertex_attr_array![0 => Float32x3, 1 => Float32x2, 2 => Float32x4, 3 => Uint32];
        let layout = w::VertexBufferLayout { array_stride: std::mem::size_of::<Vertex>() as u64, step_mode: w::VertexStepMode::Vertex, attributes: &attrs };
        let targets = blend_target(format);
        let mesh_pipe = d.create_counted_render_pipeline(&w::RenderPipelineDescriptor {
            label: Some("tactical indicators"),
            layout: None,
            vertex: w::VertexState { module: &shader, entry_point: Some("vs_mesh"), buffers: &[Some(layout)], compilation_options: Default::default() },
            primitive: w::PrimitiveState { cull_mode: None, ..Default::default() },
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(w::FragmentState { module: &shader, entry_point: Some("fs_mesh"), compilation_options: Default::default(), targets: &targets }),
            multiview_mask: None,
            cache,
        });
        let outline_pipe = d.create_counted_render_pipeline(&w::RenderPipelineDescriptor {
            label: Some("tactical outline"),
            layout: None,
            vertex: w::VertexState { module: &shader, entry_point: Some("vs_full"), buffers: &[], compilation_options: Default::default() },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(w::FragmentState { module: &shader, entry_point: Some("fs_outline"), compilation_options: Default::default(), targets: &targets }),
            multiview_mask: None,
            cache,
        });
        let dummy_depth = d
            .create_texture(&w::TextureDescriptor {
                label: Some("tactical dummy depth"),
                size: w::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: w::TextureDimension::D2,
                format: w::TextureFormat::Depth32Float,
                usage: w::TextureUsages::TEXTURE_BINDING | w::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            })
            .create_view(&Default::default());
        Self { mesh_pipe, outline_pipe, dummy_depth, mask: None }
    }

    /// The outline mask targets at render size: (normal colour attachment the prepass pipeline
    /// writes, depth mask).
    pub fn mask_targets(&mut self, d: &w::Device, size: [u32; 2]) -> (&w::TextureView, &w::TextureView) {
        if self.mask.as_ref().is_none_or(|m| m.0 != size) {
            let tex = |format, usage, label| {
                d.create_texture(&w::TextureDescriptor {
                    label: Some(label),
                    size: w::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: w::TextureDimension::D2,
                    format,
                    usage,
                    view_formats: &[],
                })
                .create_view(&Default::default())
            };
            let normal = tex(crate::realism::PREPASS_NORMAL, w::TextureUsages::RENDER_ATTACHMENT, "tactical outline normal");
            let depth = tex(w::TextureFormat::Depth32Float, w::TextureUsages::RENDER_ATTACHMENT | w::TextureUsages::TEXTURE_BINDING, "tactical outline mask");
            self.mask = Some((size, normal, depth));
        }
        let m = self.mask.as_ref().unwrap();
        (&m.1, &m.2)
    }

    fn group(&self, d: &w::Device, pipe: &w::RenderPipeline, uniform: &Uniform, scene: &w::TextureView, mask: &w::TextureView) -> w::BindGroup {
        let buf = d.create_buffer_init(&w::util::BufferInitDescriptor { label: Some("tactical uniform"), contents: bytemuck::bytes_of(uniform), usage: w::BufferUsages::UNIFORM });
        let layout = pipe.get_bind_group_layout(0);
        // Auto layouts keep only the bindings an entry point uses.
        let mut entries = vec![w::BindGroupEntry { binding: 0, resource: buf.as_entire_binding() }, w::BindGroupEntry { binding: 1, resource: w::BindingResource::TextureView(scene) }];
        if std::ptr::eq(pipe, &self.outline_pipe) {
            entries.push(w::BindGroupEntry { binding: 2, resource: w::BindingResource::TextureView(mask) });
        }
        d.create_bind_group(&w::BindGroupDescriptor { label: Some("tactical overlay"), layout: &layout, entries: &entries })
    }

    fn uniform(f: &Frame, color: [f32; 4], params: [f32; 4]) -> Uniform {
        Uniform { view_proj: f.view_proj.to_cols_array(), out_size: f.out_size.map(|v| v as f32), render_size: f.render_size.map(|v| v as f32), color, params }
    }

    /// Draw one outline group's composite (the mask must hold this group's shapes).
    #[allow(clippy::too_many_arguments)]
    pub fn encode_outline(
        &self,
        d: &w::Device,
        enc: &mut w::CommandEncoder,
        target: &w::TextureView,
        f: &Frame,
        g: &OutlineGroup,
        mut profiler: Option<&mut super::timing::PassProfiler>,
    ) {
        let Some((_, _, mask)) = &self.mask else { return };
        let scale = f.render_size[0] as f32 / f.out_size[0].max(1) as f32;
        let u = Self::uniform(f, g.color, [(g.width_px * scale).max(1.0), g.occluded_alpha, f.scene_depth.is_some() as u32 as f32, f.seconds]);
        let group = self.group(d, &self.outline_pipe, &u, f.scene_depth.unwrap_or(&self.dummy_depth), mask);
        super::gpu_profile::record_bind_group_create();
        let scope = profiler.as_mut().and_then(|p| p.scope("tactical_outline"));
        let mut pass = enc.begin_render_pass(&w::RenderPassDescriptor {
            label: Some("tactical outline"),
            timestamp_writes: profiler.as_ref().and_then(|p| p.writes(scope)),
            color_attachments: &[Some(w::RenderPassColorAttachment { view: target, resolve_target: None, depth_slice: None, ops: w::Operations { load: w::LoadOp::Load, store: w::StoreOp::Store } })],
            ..Default::default()
        });
        pass.set_pipeline(&self.outline_pipe);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
        super::gpu_profile::record_draw(super::gpu_profile::DrawKind::Post, 1, 1);
    }

    /// Draw the indicator meshes.
    #[allow(clippy::too_many_arguments)]
    pub fn encode_meshes(
        &self,
        d: &w::Device,
        enc: &mut w::CommandEncoder,
        target: &w::TextureView,
        f: &Frame,
        o: &TacticalOverlay,
        mut profiler: Option<&mut super::timing::PassProfiler>,
    ) {
        let mut verts: Vec<Vertex> = Vec::new();
        let mut idx: Vec<u32> = Vec::new();
        for m in &o.meshes {
            let base = verts.len() as u32;
            verts.extend(m.verts.iter().map(|v| Vertex { pos: v.pos, uv: v.uv, color: v.color, style: v.style }));
            idx.extend(m.indices.iter().map(|i| i + base));
        }
        if idx.is_empty() {
            return;
        }
        let vbytes = bytemuck::cast_slice(&verts);
        let ibytes = bytemuck::cast_slice(&idx);
        let vb = d.create_buffer_init(&w::util::BufferInitDescriptor { label: Some("tactical vertices"), contents: vbytes, usage: w::BufferUsages::VERTEX });
        let ib = d.create_buffer_init(&w::util::BufferInitDescriptor { label: Some("tactical indices"), contents: ibytes, usage: w::BufferUsages::INDEX });
        super::gpu_profile::record_buffer_create(vbytes.len() as u64);
        super::gpu_profile::record_buffer_create(ibytes.len() as u64);
        let u = Self::uniform(f, [1.0; 4], [1.0, o.occluded_alpha, f.scene_depth.is_some() as u32 as f32, f.seconds]);
        let group = self.group(d, &self.mesh_pipe, &u, f.scene_depth.unwrap_or(&self.dummy_depth), &self.dummy_depth);
        super::gpu_profile::record_bind_group_create();
        let scope = profiler.as_mut().and_then(|p| p.scope("tactical_meshes"));
        let mut pass = enc.begin_render_pass(&w::RenderPassDescriptor {
            label: Some("tactical indicators"),
            timestamp_writes: profiler.as_ref().and_then(|p| p.writes(scope)),
            color_attachments: &[Some(w::RenderPassColorAttachment { view: target, resolve_target: None, depth_slice: None, ops: w::Operations { load: w::LoadOp::Load, store: w::StoreOp::Store } })],
            ..Default::default()
        });
        pass.set_pipeline(&self.mesh_pipe);
        pass.set_bind_group(0, &group, &[]);
        pass.set_vertex_buffer(0, vb.slice(..));
        pass.set_index_buffer(ib.slice(..), w::IndexFormat::Uint32);
        pass.draw_indexed(0..idx.len() as u32, 0, 0..1);
        super::gpu_profile::record_draw(
            super::gpu_profile::DrawKind::Post,
            (idx.len() / 3) as u64,
            1,
        );
    }
}
