use crate::gpu_profile::PipelineDeviceExt;
use super::{FINAL, Graphics, color, texture};
use anyhow::{Context, Result, bail};
use bytemuck::{Pod, Zeroable};
use rge_ui::{
    BlendMode, Color, DisplayList, DrawCommand, GlyphKey, ImageFit, Radius, Rect, TextEngine, Theme,
};
use std::collections::HashMap;
use std::num::NonZeroU64;
use std::path::Path;
use wgpu as w;

const ATLAS_SIZE: u32 = 2048;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct QuadUniforms {
    rect: [f32; 4],
    radius: [f32; 4],
    clip_rect: [f32; 4],
    clip_radius: [f32; 4],
    color_from: [f32; 4],
    color_to: [f32; 4],
    border_color: [f32; 4],
    meta: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ShadowUniforms {
    rect: [f32; 4],
    radius: [f32; 4],
    clip_rect: [f32; 4],
    clip_radius: [f32; 4],
    color: [f32; 4],
    meta: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ImageUniforms {
    rect: [f32; 4],
    radius: [f32; 4],
    clip_rect: [f32; 4],
    clip_radius: [f32; 4],
    uv_rect: [f32; 4],
    slice_px: [f32; 4],
    slice_meta: [f32; 4],
    tint: [f32; 4],
    filter: [f32; 4],
    meta: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GlyphGlobals {
    viewport: [f32; 4],
    clip_rect: [f32; 4],
    clip_radius: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GlyphInstance {
    rect: [f32; 4],
    uv_rect: [f32; 4],
    color: [f32; 4],
    is_color: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct CustomShaderUniforms {
    rect: [f32; 4],
    radius: [f32; 4],
    clip_rect: [f32; 4],
    clip_radius: [f32; 4],
    viewport_time: [f32; 4],
    pointer_state: [f32; 4],
    params: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct VectorUniforms {
    rect: [f32; 4],
    clip_rect: [f32; 4],
    clip_radius: [f32; 4],
    color_from: [f32; 4],
    color_to: [f32; 4],
    geom: [f32; 4],
    extra: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct BlurUniforms {
    dir_texel: [f32; 4],
    params: [f32; 4],
}

struct BlurTargets {
    size: [u32; 2],
    _tex_a: w::Texture,
    view_a: w::TextureView,
    _tex_b: w::Texture,
    view_b: w::TextureView,
}

impl BlurTargets {
    fn new(d: &w::Device, full_size: [u32; 2]) -> Self {
        let size = [(full_size[0] / 2).max(1), (full_size[1] / 2).max(1)];
        let usage = w::TextureUsages::RENDER_ATTACHMENT | w::TextureUsages::TEXTURE_BINDING;
        let tex_a = texture(d, size, FINAL, usage, "rge-ui blur H");
        let view_a = tex_a.create_view(&Default::default());
        let tex_b = texture(d, size, FINAL, usage, "rge-ui blur V");
        let view_b = tex_b.create_view(&Default::default());
        Self {
            size,
            _tex_a: tex_a,
            view_a,
            _tex_b: tex_b,
            view_b,
        }
    }
}

struct DynamicUniformPool {
    stride: usize,
    elem_size: u64,
    cpu: Vec<u8>,
    buffer: w::Buffer,
    capacity: usize,
    label: &'static str,
}

impl DynamicUniformPool {
    fn new(d: &w::Device, elem_size: usize, align: u32, label: &'static str) -> Self {
        let stride = elem_size.next_multiple_of(align.max(16) as usize);
        let capacity = 64;
        let buffer = d.create_buffer(&w::BufferDescriptor {
            label: Some(label),
            size: (stride * capacity) as u64,
            usage: w::BufferUsages::UNIFORM | w::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            stride,
            elem_size: elem_size as u64,
            cpu: Vec::with_capacity(stride * capacity),
            buffer,
            capacity,
            label,
        }
    }
    fn clear(&mut self) {
        self.cpu.clear();
    }
    fn push<T: Pod>(&mut self, val: &T) -> u32 {
        let offset = self.cpu.len();
        let bytes = bytemuck::bytes_of(val);
        self.cpu.extend_from_slice(bytes);
        self.cpu.resize(offset + self.stride, 0);
        offset as u32
    }
    /// Uploads staged CPU uniforms; returns true if the underlying GPU buffer was reallocated.
    fn upload(&mut self, d: &w::Device, q: &w::Queue) -> bool {
        if self.cpu.is_empty() {
            return false;
        }
        let needed_slots = self.cpu.len() / self.stride;
        let mut reallocated = false;
        if needed_slots > self.capacity {
            self.capacity = needed_slots.next_power_of_two();
            self.buffer = d.create_buffer(&w::BufferDescriptor {
                label: Some(self.label),
                size: (self.stride * self.capacity) as u64,
                usage: w::BufferUsages::UNIFORM | w::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            crate::gpu_profile::record_buffer_create(0);
            reallocated = true;
        }
        q.write_buffer(&self.buffer, 0, &self.cpu);
        crate::gpu_profile::record_buffer_upload(self.cpu.len() as u64);
        reallocated
    }
    fn binding(&self) -> w::BindingResource<'_> {
        w::BindingResource::Buffer(w::BufferBinding {
            buffer: &self.buffer,
            offset: 0,
            size: NonZeroU64::new(self.elem_size),
        })
    }
}

struct GlyphAtlas {
    texture: w::Texture,
    view: w::TextureView,
    entries: HashMap<GlyphKey, [f32; 4]>,
    cursor_x: u32,
    cursor_y: u32,
    shelf_h: u32,
    used_pixels: u64,
    clears_this_frame: u32,
}

impl GlyphAtlas {
    fn new(d: &w::Device, q: &w::Queue) -> Self {
        let tex = texture(
            d,
            [ATLAS_SIZE, ATLAS_SIZE],
            w::TextureFormat::Rgba8Unorm,
            w::TextureUsages::TEXTURE_BINDING | w::TextureUsages::COPY_DST,
            "rge-ui glyph atlas",
        );
        // Clear to transparent
        let zero = vec![0u8; 4 * 4];
        q.write_texture(
            tex.as_image_copy(),
            &zero,
            w::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(8),
                rows_per_image: Some(2),
            },
            w::Extent3d {
                width: 2,
                height: 2,
                depth_or_array_layers: 1,
            },
        );
        let view = tex.create_view(&Default::default());
        Self {
            texture: tex,
            view,
            entries: HashMap::new(),
            cursor_x: 1,
            cursor_y: 1,
            shelf_h: 0,
            used_pixels: 0,
            clears_this_frame: 0,
        }
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.cursor_x = 1;
        self.cursor_y = 1;
        self.shelf_h = 0;
        self.used_pixels = 0;
        self.clears_this_frame = self.clears_this_frame.saturating_add(1);
    }

    fn occupancy(&self) -> f64 {
        let total = u64::from(ATLAS_SIZE) * u64::from(ATLAS_SIZE);
        (self.used_pixels as f64 / total as f64).clamp(0.0, 1.0)
    }

    fn take_clears(&mut self) -> u32 {
        std::mem::take(&mut self.clears_this_frame)
    }

    fn get_or_upload(
        &mut self,
        q: &w::Queue,
        key: GlyphKey,
        text: &TextEngine,
    ) -> Option<[f32; 4]> {
        if let Some(uv) = self.entries.get(&key) {
            return Some(*uv);
        }
        let bmp = text.glyph_bitmap(&key)?;
        if bmp.width == 0 || bmp.height == 0 {
            return None;
        }
        if self.cursor_x + bmp.width + 2 > ATLAS_SIZE {
            self.cursor_x = 1;
            self.cursor_y += self.shelf_h + 2;
            self.shelf_h = 0;
        }
        if self.cursor_y + bmp.height + 2 > ATLAS_SIZE {
            self.clear();
            if bmp.width + 2 > ATLAS_SIZE || bmp.height + 2 > ATLAS_SIZE {
                return None;
            }
        }
        let x = self.cursor_x;
        let y = self.cursor_y;
        self.cursor_x += bmp.width + 2;
        self.shelf_h = self.shelf_h.max(bmp.height);

        let rgba: Vec<u8> = if bmp.is_color {
            bmp.data.clone()
        } else {
            let mut out = Vec::with_capacity(bmp.data.len() * 4);
            for &a in &bmp.data {
                out.extend_from_slice(&[255, 255, 255, a]);
            }
            out
        };
        q.write_texture(
            w::TexelCopyTextureInfo {
                texture: &self.texture,
                mip_level: 0,
                origin: w::Origin3d { x, y, z: 0 },
                aspect: w::TextureAspect::All,
            },
            &rgba,
            w::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bmp.width * 4),
                rows_per_image: Some(bmp.height),
            },
            w::Extent3d {
                width: bmp.width,
                height: bmp.height,
                depth_or_array_layers: 1,
            },
        );
        crate::gpu_profile::record_texture_upload(rgba.len() as u64);
        self.used_pixels = self
            .used_pixels
            .saturating_add(u64::from(bmp.width + 2) * u64::from(bmp.height + 2));
        let inv = 1.0 / ATLAS_SIZE as f32;
        let uv = [
            x as f32 * inv,
            y as f32 * inv,
            bmp.width as f32 * inv,
            bmp.height as f32 * inv,
        ];
        self.entries.insert(key, uv);
        Some(uv)
    }
}

struct LoadedImage {
    _texture: w::Texture,
    view: w::TextureView,
    size: [u32; 2],
    source_path: String,
}

enum RecordedOp {
    Scissor([u32; 4]),
    BlurSnapshot {
        radius_px: f32,
    },
    BackdropGlass {
        offset: u32,
    },
    Quad {
        offset: u32,
    },
    Shadow {
        offset: u32,
    },
    Vector {
        offset: u32,
    },
    ImageCached {
        offset: u32,
        blend: BlendMode,
        key: (Option<String>, Option<String>),
    },
    ImageTransient {
        offset: u32,
        blend: BlendMode,
        bind_group: w::BindGroup,
    },
    CustomShader {
        offset: u32,
        shader_id: String,
        key: Option<String>,
    },
    Glyphs {
        global_offset: u32,
        instance_range: std::ops::Range<u32>,
    },
}

pub struct UiRenderer {
    quad_pipe: w::RenderPipeline,
    quad_layout: w::BindGroupLayout,
    quad_pool: DynamicUniformPool,
    quad_bg: w::BindGroup,

    shadow_pipe: w::RenderPipeline,
    shadow_layout: w::BindGroupLayout,
    shadow_pool: DynamicUniformPool,
    shadow_bg: w::BindGroup,

    image_pipes: [w::RenderPipeline; 3], // Normal, Additive, Multiply
    image_layout: w::BindGroupLayout,
    image_pool: DynamicUniformPool,

    glyph_pipe: w::RenderPipeline,
    glyph_layout: w::BindGroupLayout,
    glyph_pool: DynamicUniformPool,
    glyph_bg: w::BindGroup,
    glyph_atlas: GlyphAtlas,
    glyph_instances: Vec<GlyphInstance>,
    glyph_vbuf: w::Buffer,
    glyph_vcap: usize,

    custom_layout: w::BindGroupLayout,
    custom_pipe_layout: w::PipelineLayout,
    custom_pool: DynamicUniformPool,
    custom_shaders: HashMap<String, (String, w::RenderPipeline)>,

    vector_pipe: w::RenderPipeline,
    vector_layout: w::BindGroupLayout,
    vector_pool: DynamicUniformPool,
    vector_bg: w::BindGroup,

    blur_pipe: w::RenderPipeline,
    blur_layout: w::BindGroupLayout,
    blur_ubuf_h: w::Buffer,
    blur_ubuf_v: w::Buffer,
    blur_targets: Option<BlurTargets>,

    linear_sampler: w::Sampler,
    white_view: w::TextureView,
    images: HashMap<String, LoadedImage>,
    image_bgs: HashMap<(Option<String>, Option<String>), w::BindGroup>,
    custom_bgs: HashMap<Option<String>, w::BindGroup>,
}

fn alpha_blend() -> w::BlendState {
    w::BlendState {
        color: w::BlendComponent {
            src_factor: w::BlendFactor::SrcAlpha,
            dst_factor: w::BlendFactor::OneMinusSrcAlpha,
            operation: w::BlendOperation::Add,
        },
        alpha: w::BlendComponent {
            src_factor: w::BlendFactor::One,
            dst_factor: w::BlendFactor::OneMinusSrcAlpha,
            operation: w::BlendOperation::Add,
        },
    }
}

fn blend_for(mode: BlendMode) -> w::BlendState {
    match mode {
        BlendMode::Normal => alpha_blend(),
        BlendMode::Additive => w::BlendState {
            color: w::BlendComponent {
                src_factor: w::BlendFactor::SrcAlpha,
                dst_factor: w::BlendFactor::One,
                operation: w::BlendOperation::Add,
            },
            alpha: w::BlendComponent {
                src_factor: w::BlendFactor::Zero,
                dst_factor: w::BlendFactor::One,
                operation: w::BlendOperation::Add,
            },
        },
        BlendMode::Multiply => w::BlendState {
            color: w::BlendComponent {
                src_factor: w::BlendFactor::Dst,
                dst_factor: w::BlendFactor::OneMinusSrcAlpha,
                operation: w::BlendOperation::Add,
            },
            alpha: w::BlendComponent {
                src_factor: w::BlendFactor::One,
                dst_factor: w::BlendFactor::OneMinusSrcAlpha,
                operation: w::BlendOperation::Add,
            },
        },
    }
}

fn dyn_uniform_entry(binding: u32, size: usize) -> w::BindGroupLayoutEntry {
    w::BindGroupLayoutEntry {
        binding,
        visibility: w::ShaderStages::VERTEX_FRAGMENT,
        ty: w::BindingType::Buffer {
            ty: w::BufferBindingType::Uniform,
            has_dynamic_offset: true,
            min_binding_size: NonZeroU64::new(size as u64),
        },
        count: None,
    }
}

fn tex_entry(binding: u32) -> w::BindGroupLayoutEntry {
    w::BindGroupLayoutEntry {
        binding,
        visibility: w::ShaderStages::FRAGMENT,
        ty: w::BindingType::Texture {
            sample_type: w::TextureSampleType::Float { filterable: true },
            view_dimension: w::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn sampler_entry(binding: u32) -> w::BindGroupLayoutEntry {
    w::BindGroupLayoutEntry {
        binding,
        visibility: w::ShaderStages::FRAGMENT,
        ty: w::BindingType::Sampler(w::SamplerBindingType::Filtering),
        count: None,
    }
}

impl UiRenderer {
    pub fn new(d: &w::Device, q: &w::Queue, cache: Option<&w::PipelineCache>) -> Self {
        let align = d.limits().min_uniform_buffer_offset_alignment;
        let linear_sampler = d.create_sampler(&w::SamplerDescriptor {
            label: Some("rge-ui linear sampler"),
            address_mode_u: w::AddressMode::ClampToEdge,
            address_mode_v: w::AddressMode::ClampToEdge,
            mag_filter: w::FilterMode::Linear,
            min_filter: w::FilterMode::Linear,
            ..Default::default()
        });

        let white_tex = texture(
            d,
            [1, 1],
            w::TextureFormat::Rgba8Unorm,
            w::TextureUsages::TEXTURE_BINDING | w::TextureUsages::COPY_DST,
            "rge-ui white 1x1",
        );
        q.write_texture(
            white_tex.as_image_copy(),
            &[255, 255, 255, 255],
            w::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4),
                rows_per_image: Some(1),
            },
            w::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
        let white_view = white_tex.create_view(&Default::default());

        // 1. Quad pipeline
        let quad_layout = d.create_bind_group_layout(&w::BindGroupLayoutDescriptor {
            label: Some("rge-ui quad layout"),
            entries: &[dyn_uniform_entry(0, size_of::<QuadUniforms>())],
        });
        let quad_pl = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("rge-ui quad pl"),
            bind_group_layouts: &[Some(&quad_layout)],
            immediate_size: 0,
        });
        let quad_sm = d.create_shader_module(w::ShaderModuleDescriptor {
            label: Some("rge-ui quad shader"),
            source: w::ShaderSource::Wgsl(include_str!("quad.wgsl").into()),
        });
        let quad_pipe = simple_ui_pipeline(d, &quad_pl, &quad_sm, "quad", alpha_blend(), &[], cache);
        let quad_pool = DynamicUniformPool::new(d, size_of::<QuadUniforms>(), align, "ui quads");
        let quad_bg = d.create_bind_group(&w::BindGroupDescriptor {
            label: Some("rge-ui quad bg"),
            layout: &quad_layout,
            entries: &[w::BindGroupEntry {
                binding: 0,
                resource: quad_pool.binding(),
            }],
        });

        // 2. Shadow pipeline
        let shadow_layout = d.create_bind_group_layout(&w::BindGroupLayoutDescriptor {
            label: Some("rge-ui shadow layout"),
            entries: &[dyn_uniform_entry(0, size_of::<ShadowUniforms>())],
        });
        let shadow_pl = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("rge-ui shadow pl"),
            bind_group_layouts: &[Some(&shadow_layout)],
            immediate_size: 0,
        });
        let shadow_sm = d.create_shader_module(w::ShaderModuleDescriptor {
            label: Some("rge-ui shadow shader"),
            source: w::ShaderSource::Wgsl(include_str!("shadow.wgsl").into()),
        });
        let shadow_pipe = simple_ui_pipeline(d, &shadow_pl, &shadow_sm, "shadow", alpha_blend(), &[], cache);
        let shadow_pool =
            DynamicUniformPool::new(d, size_of::<ShadowUniforms>(), align, "ui shadows");
        let shadow_bg = d.create_bind_group(&w::BindGroupDescriptor {
            label: Some("rge-ui shadow bg"),
            layout: &shadow_layout,
            entries: &[w::BindGroupEntry {
                binding: 0,
                resource: shadow_pool.binding(),
            }],
        });

        // 3. Image / 9-Slice / Mask pipeline (3 blend modes)
        let image_layout = d.create_bind_group_layout(&w::BindGroupLayoutDescriptor {
            label: Some("rge-ui image layout"),
            entries: &[
                dyn_uniform_entry(0, size_of::<ImageUniforms>()),
                tex_entry(1),
                tex_entry(2),
                sampler_entry(3),
            ],
        });
        let image_pl = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("rge-ui image pl"),
            bind_group_layouts: &[Some(&image_layout)],
            immediate_size: 0,
        });
        let image_sm = d.create_shader_module(w::ShaderModuleDescriptor {
            label: Some("rge-ui image shader"),
            source: w::ShaderSource::Wgsl(include_str!("image.wgsl").into()),
        });
        let image_pipes = [BlendMode::Normal, BlendMode::Additive, BlendMode::Multiply].map(|m| {
            simple_ui_pipeline(d, &image_pl, &image_sm, "image", blend_for(m), &[], cache)
        });
        let image_pool = DynamicUniformPool::new(d, size_of::<ImageUniforms>(), align, "ui images");

        // 4. Glyph pipeline
        let glyph_layout = d.create_bind_group_layout(&w::BindGroupLayoutDescriptor {
            label: Some("rge-ui glyph layout"),
            entries: &[
                dyn_uniform_entry(0, size_of::<GlyphGlobals>()),
                tex_entry(1),
                sampler_entry(2),
            ],
        });
        let glyph_pl = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("rge-ui glyph pl"),
            bind_group_layouts: &[Some(&glyph_layout)],
            immediate_size: 0,
        });
        let glyph_sm = d.create_shader_module(w::ShaderModuleDescriptor {
            label: Some("rge-ui glyph shader"),
            source: w::ShaderSource::Wgsl(include_str!("glyph.wgsl").into()),
        });
        let glyph_attrs = w::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32];
        let glyph_vlayout = [Some(w::VertexBufferLayout {
            array_stride: size_of::<GlyphInstance>() as u64,
            step_mode: w::VertexStepMode::Instance,
            attributes: &glyph_attrs,
        })];
        let glyph_pipe = simple_ui_pipeline(
            d,
            &glyph_pl,
            &glyph_sm,
            "glyph",
            alpha_blend(),
            &glyph_vlayout,
            cache,
        );
        let glyph_pool =
            DynamicUniformPool::new(d, size_of::<GlyphGlobals>(), align, "ui glyph globals");
        let glyph_atlas = GlyphAtlas::new(d, q);
        let glyph_bg = d.create_bind_group(&w::BindGroupDescriptor {
            label: Some("rge-ui glyph bg"),
            layout: &glyph_layout,
            entries: &[
                w::BindGroupEntry {
                    binding: 0,
                    resource: glyph_pool.binding(),
                },
                w::BindGroupEntry {
                    binding: 1,
                    resource: w::BindingResource::TextureView(&glyph_atlas.view),
                },
                w::BindGroupEntry {
                    binding: 2,
                    resource: w::BindingResource::Sampler(&linear_sampler),
                },
            ],
        });
        let glyph_vcap = 1024;
        let glyph_vbuf = d.create_buffer(&w::BufferDescriptor {
            label: Some("rge-ui glyph instances"),
            size: (glyph_vcap * size_of::<GlyphInstance>()) as u64,
            usage: w::BufferUsages::VERTEX | w::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        // 5. Custom UI shader layout
        let custom_layout = d.create_bind_group_layout(&w::BindGroupLayoutDescriptor {
            label: Some("rge-ui custom layout"),
            entries: &[
                dyn_uniform_entry(0, size_of::<CustomShaderUniforms>()),
                tex_entry(1),
                sampler_entry(2),
            ],
        });
        let custom_pipe_layout = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("rge-ui custom pl"),
            bind_group_layouts: &[Some(&custom_layout)],
            immediate_size: 0,
        });
        let custom_pool = DynamicUniformPool::new(
            d,
            size_of::<CustomShaderUniforms>(),
            align,
            "ui custom shaders",
        );

        // 6. Analytical Vector (Arc / Progress Ring / Line Segment) pipeline
        let vector_layout = d.create_bind_group_layout(&w::BindGroupLayoutDescriptor {
            label: Some("rge-ui vector layout"),
            entries: &[dyn_uniform_entry(0, size_of::<VectorUniforms>())],
        });
        let vector_pl = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("rge-ui vector pl"),
            bind_group_layouts: &[Some(&vector_layout)],
            immediate_size: 0,
        });
        let vector_sm = d.create_shader_module(w::ShaderModuleDescriptor {
            label: Some("rge-ui vector shader"),
            source: w::ShaderSource::Wgsl(include_str!("vector.wgsl").into()),
        });
        let vector_pipe = simple_ui_pipeline(d, &vector_pl, &vector_sm, "vector", alpha_blend(), &[], cache);
        let vector_pool =
            DynamicUniformPool::new(d, size_of::<VectorUniforms>(), align, "ui vectors");
        let vector_bg = d.create_bind_group(&w::BindGroupDescriptor {
            label: Some("rge-ui vector bg"),
            layout: &vector_layout,
            entries: &[w::BindGroupEntry {
                binding: 0,
                resource: vector_pool.binding(),
            }],
        });

        // 7. Half-res separable BackdropBlur pipeline
        let blur_layout = d.create_bind_group_layout(&w::BindGroupLayoutDescriptor {
            label: Some("rge-ui blur layout"),
            entries: &[
                w::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: w::ShaderStages::FRAGMENT,
                    ty: w::BindingType::Buffer {
                        ty: w::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: NonZeroU64::new(size_of::<BlurUniforms>() as u64),
                    },
                    count: None,
                },
                tex_entry(1),
                sampler_entry(2),
            ],
        });
        let blur_pl = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("rge-ui blur pl"),
            bind_group_layouts: &[Some(&blur_layout)],
            immediate_size: 0,
        });
        let blur_sm = d.create_shader_module(w::ShaderModuleDescriptor {
            label: Some("rge-ui blur shader"),
            source: w::ShaderSource::Wgsl(include_str!("blur.wgsl").into()),
        });
        let blur_pipe = simple_ui_pipeline(d, &blur_pl, &blur_sm, "blur", w::BlendState::REPLACE, &[], cache);
        let blur_ubuf_h = d.create_buffer(&w::BufferDescriptor {
            label: Some("rge-ui blur H ubuf"),
            size: size_of::<BlurUniforms>() as u64,
            usage: w::BufferUsages::UNIFORM | w::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let blur_ubuf_v = d.create_buffer(&w::BufferDescriptor {
            label: Some("rge-ui blur V ubuf"),
            size: size_of::<BlurUniforms>() as u64,
            usage: w::BufferUsages::UNIFORM | w::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Self {
            quad_pipe,
            quad_layout,
            quad_pool,
            quad_bg,
            shadow_pipe,
            shadow_layout,
            shadow_pool,
            shadow_bg,
            image_pipes,
            image_layout,
            image_pool,
            glyph_pipe,
            glyph_layout,
            glyph_pool,
            glyph_bg,
            glyph_atlas,
            glyph_instances: Vec::new(),
            glyph_vbuf,
            glyph_vcap,
            custom_layout,
            custom_pipe_layout,
            custom_pool,
            custom_shaders: HashMap::new(),
            vector_pipe,
            vector_layout,
            vector_pool,
            vector_bg,
            blur_pipe,
            blur_layout,
            blur_ubuf_h,
            blur_ubuf_v,
            blur_targets: None,
            linear_sampler,
            white_view,
            images: HashMap::new(),
            image_bgs: HashMap::new(),
            custom_bgs: HashMap::new(),
        }
    }

    pub fn sync_theme_assets(
        &mut self,
        gpu: &Graphics,
        theme: &Theme,
        base_dir: &Path,
        force_reload: bool,
    ) -> Result<()> {
        for (id, asset) in &theme.images {
            let full = base_dir.join(&asset.path);
            let key = full.to_string_lossy().into_owned();
            if !force_reload
                && self
                    .images
                    .get(id)
                    .is_some_and(|loaded| loaded.source_path == key)
            {
                continue;
            }
            if !full.is_file() {
                continue;
            }
            let img = image::open(&full)
                .with_context(|| format!("decode UI image `{id}` from {}", full.display()))?
                .to_rgba8();
            let (w, h) = img.dimensions();
            let tex = texture(
                &gpu.device,
                [w, h],
                w::TextureFormat::Rgba8Unorm,
                w::TextureUsages::TEXTURE_BINDING | w::TextureUsages::COPY_DST,
                id,
            );
            gpu.queue.write_texture(
                tex.as_image_copy(),
                img.as_raw(),
                w::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(w * 4),
                    rows_per_image: Some(h),
                },
                tex.size(),
            );
            let view = tex.create_view(&Default::default());
            self.images.insert(
                id.clone(),
                LoadedImage {
                    _texture: tex,
                    view,
                    size: [w, h],
                    source_path: key,
                },
            );
            self.image_bgs.clear();
            self.custom_bgs.clear();
        }

        for (id, shader_asset) in &theme.shaders {
            if !force_reload && self.custom_shaders.contains_key(id) {
                continue;
            }
            let full = base_dir.join(&shader_asset.path);
            if !full.is_file() {
                continue;
            }
            let body = std::fs::read_to_string(&full)
                .with_context(|| format!("read UI shader `{id}` from {}", full.display()))?;
            if !force_reload
                && self
                    .custom_shaders
                    .get(id)
                    .is_some_and(|(src, _)| src == &body)
            {
                continue;
            }
            self.compile_custom_shader(&gpu.device, id, &body)?;
        }
        Ok(())
    }

    pub fn compile_custom_shader(&mut self, d: &w::Device, id: &str, body: &str) -> Result<()> {
        let full_src = format!("{}\n{body}", include_str!("custom_header.wgsl"));
        let scope = d.push_error_scope(w::ErrorFilter::Validation);
        let module = d.create_shader_module(w::ShaderModuleDescriptor {
            label: Some(id),
            source: w::ShaderSource::Wgsl(full_src.into()),
        });
        if let Some(err) = pollster::block_on(scope.pop()) {
            bail!("UI_SHADER_VALIDATION_FAILED `{id}`: {err}");
        }
        let scope = d.push_error_scope(w::ErrorFilter::Validation);
        let pipe = simple_ui_pipeline(
            d,
            &self.custom_pipe_layout,
            &module,
            id,
            alpha_blend(),
            &[],
            None,
        );
        if let Some(err) = pollster::block_on(scope.pop()) {
            bail!("UI_SHADER_PIPELINE_FAILED `{id}`: {err}");
        }
        self.custom_shaders
            .insert(id.to_owned(), (body.to_owned(), pipe));
        Ok(())
    }

    /// Encodes all UI commands onto `target_view` (`FINAL = Rgba8Unorm`).
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        d: &w::Device,
        q: &w::Queue,
        enc: &mut w::CommandEncoder,
        target_view: &w::TextureView,
        target_size: [u32; 2],
        clear: Option<Color>,
        display: &DisplayList,
        text_engine: &TextEngine,
        viewports: &HashMap<String, (&w::TextureView, [u32; 2])>,
    ) {
        self.render_profiled(
            d,
            q,
            enc,
            target_view,
            target_size,
            clear,
            display,
            text_engine,
            viewports,
            None,
        );
    }

    /// Encodes all UI commands with optional GPU pass-boundary timestamp profiling.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_profiled(
        &mut self,
        d: &w::Device,
        q: &w::Queue,
        enc: &mut w::CommandEncoder,
        target_view: &w::TextureView,
        target_size: [u32; 2],
        clear: Option<Color>,
        display: &DisplayList,
        text_engine: &TextEngine,
        viewports: &HashMap<String, (&w::TextureView, [u32; 2])>,
        mut profiler: Option<&mut crate::timing::PassProfiler>,
    ) {
        let scale = display.scale_factor.max(0.5);
        let vw = target_size[0] as f32;
        let vh = target_size[1] as f32;

        self.quad_pool.clear();
        self.shadow_pool.clear();
        self.image_pool.clear();
        self.glyph_pool.clear();
        self.custom_pool.clear();
        self.vector_pool.clear();
        self.glyph_instances.clear();

        let full_clip = (Rect::new(0., 0., vw, vh), Radius::ZERO);
        let mut clip_stack = vec![full_clip];

        // Pass 1: stage all uniforms & glyph instances, build pending draw list
        enum Staged {
            Scissor([u32; 4]),
            BlurSnapshot {
                radius_px: f32,
            },
            BackdropGlass {
                offset: u32,
            },
            Quad {
                offset: u32,
            },
            Shadow {
                offset: u32,
            },
            Vector {
                offset: u32,
            },
            Image {
                offset: u32,
                blend: BlendMode,
                image_id: Option<String>,
                viewport_key: Option<String>,
                mask_id: Option<String>,
            },
            CustomShader {
                offset: u32,
                shader_id: String,
                image_id: Option<String>,
            },
            Glyphs {
                global_offset: u32,
                range: std::ops::Range<u32>,
            },
        }
        let mut staged: Vec<Staged> = Vec::with_capacity(display.commands.len());
        let mut blur_dirty = true;
        let mut uses_blur = false;

        let to_scissor = |r: Rect| -> [u32; 4] {
            let x0 = (r.x.floor() as i64).clamp(0, target_size[0] as i64) as u32;
            let y0 = (r.y.floor() as i64).clamp(0, target_size[1] as i64) as u32;
            let x1 = (r.right().ceil() as i64).clamp(x0 as i64, target_size[0] as i64) as u32;
            let y1 = (r.bottom().ceil() as i64).clamp(y0 as i64, target_size[1] as i64) as u32;
            [x0, y0, (x1 - x0).max(1), (y1 - y0).max(1)]
        };

        for cmd in &display.commands {
            let (clip_rect, clip_radius) = *clip_stack.last().unwrap();
            match cmd {
                DrawCommand::PushClip { rect, radius } => {
                    let phys = scale_rect(*rect, scale);
                    let next_r = clip_rect.intersect(phys);
                    let next_rad = scale_radius(*radius, scale);
                    clip_stack.push((next_r, next_rad));
                    staged.push(Staged::Scissor(to_scissor(next_r)));
                }
                DrawCommand::PopClip => {
                    if clip_stack.len() > 1 {
                        clip_stack.pop();
                    }
                    let (cur_r, _) = *clip_stack.last().unwrap();
                    staged.push(Staged::Scissor(to_scissor(cur_r)));
                }
                DrawCommand::Shadow {
                    rect,
                    radius,
                    color: col,
                    offset,
                    blur,
                    spread,
                } => {
                    let s_rect = Rect::new(
                        (rect.x + offset[0] - spread) * scale,
                        (rect.y + offset[1] - spread) * scale,
                        (rect.w + spread * 2.).max(0.) * scale,
                        (rect.h + spread * 2.).max(0.) * scale,
                    );
                    let sigma = (blur * 0.5 * scale).max(0.75);
                    let pad = sigma * 3.0 + 2.0;
                    let off = self.shadow_pool.push(&ShadowUniforms {
                        rect: [s_rect.x, s_rect.y, s_rect.w, s_rect.h],
                        radius: scale_radius(*radius, scale).0,
                        clip_rect: [clip_rect.x, clip_rect.y, clip_rect.w, clip_rect.h],
                        clip_radius: clip_radius.0,
                        color: col.to_array(),
                        meta: [vw, vh, sigma, pad],
                    });
                    staged.push(Staged::Shadow { offset: off });
                }
                DrawCommand::BackdropBlur { rect, radius, blur } => {
                    uses_blur = true;
                    if blur_dirty {
                        staged.push(Staged::BlurSnapshot {
                            radius_px: (*blur * scale).clamp(2., 48.),
                        });
                        blur_dirty = false;
                    }
                    let r = scale_rect(*rect, scale);
                    let off = self.image_pool.push(&ImageUniforms {
                        rect: [r.x, r.y, r.w, r.h],
                        radius: scale_radius(*radius, scale).0,
                        clip_rect: [clip_rect.x, clip_rect.y, clip_rect.w, clip_rect.h],
                        clip_radius: clip_radius.0,
                        uv_rect: [r.x / vw, r.y / vh, r.w / vw, r.h / vh],
                        slice_px: [0.; 4],
                        slice_meta: [vw, vh, scale, 0.],
                        tint: [1., 1., 1., 1.],
                        filter: [0., 1., 1., 0.],
                        meta: [vw, vh, 0., 0.],
                    });
                    staged.push(Staged::BackdropGlass { offset: off });
                }
                DrawCommand::Arc {
                    rect,
                    start_deg,
                    sweep_deg,
                    thickness,
                    color_from,
                    color_to,
                    rounded_caps,
                } => {
                    let r = scale_rect(*rect, scale);
                    let off = self.vector_pool.push(&VectorUniforms {
                        rect: [r.x, r.y, r.w, r.h],
                        clip_rect: [clip_rect.x, clip_rect.y, clip_rect.w, clip_rect.h],
                        clip_radius: clip_radius.0,
                        color_from: color_from.to_array(),
                        color_to: color_to.to_array(),
                        geom: [
                            start_deg.to_radians(),
                            sweep_deg.to_radians(),
                            *thickness * scale,
                            if *rounded_caps { 1. } else { 0. },
                        ],
                        extra: [vw, vh, 0., *thickness * scale],
                    });
                    staged.push(Staged::Vector { offset: off });
                }
                DrawCommand::Line {
                    p0,
                    p1,
                    thickness,
                    color_from,
                    color_to,
                } => {
                    let x0 = p0[0] * scale;
                    let y0 = p0[1] * scale;
                    let x1 = p1[0] * scale;
                    let y1 = p1[1] * scale;
                    let min_x = x0.min(x1);
                    let min_y = y0.min(y1);
                    let max_x = x0.max(x1);
                    let max_y = y0.max(y1);
                    let off = self.vector_pool.push(&VectorUniforms {
                        rect: [min_x, min_y, (max_x - min_x).max(1.), (max_y - min_y).max(1.)],
                        clip_rect: [clip_rect.x, clip_rect.y, clip_rect.w, clip_rect.h],
                        clip_radius: clip_radius.0,
                        color_from: color_from.to_array(),
                        color_to: color_to.to_array(),
                        geom: [x0, y0, x1, y1],
                        extra: [vw, vh, 1., *thickness * scale],
                    });
                    staged.push(Staged::Vector { offset: off });
                }
                DrawCommand::Quad {
                    rect,
                    radius,
                    color: col,
                    gradient_to,
                    gradient_angle_deg,
                    border_width,
                    border_color,
                } => {
                    let r = scale_rect(*rect, scale);
                    // Large backdrop dimmers (e.g. modal overlays) invalidate prior glass blur snapshots
                    if r.w * r.h > vw * vh * 0.5 && col.a > 0.1 {
                        blur_dirty = true;
                    }
                    let to = gradient_to.unwrap_or(*col);
                    let off = self.quad_pool.push(&QuadUniforms {
                        rect: [r.x, r.y, r.w, r.h],
                        radius: scale_radius(*radius, scale).0,
                        clip_rect: [clip_rect.x, clip_rect.y, clip_rect.w, clip_rect.h],
                        clip_radius: clip_radius.0,
                        color_from: col.to_array(),
                        color_to: to.to_array(),
                        border_color: border_color.to_array(),
                        meta: [
                            vw,
                            vh,
                            border_width * scale,
                            gradient_angle_deg.to_radians(),
                        ],
                    });
                    staged.push(Staged::Quad { offset: off });
                }
                DrawCommand::Image {
                    rect,
                    image_id,
                    src_rect,
                    mask_image,
                    radius,
                    tint,
                    nine_slice,
                    fit,
                    blend,
                    filter,
                } => {
                    let r = scale_rect(*rect, scale);
                    let tex_size = self
                        .images
                        .get(image_id)
                        .map(|i| i.size)
                        .unwrap_or([1, 1]);
                    let (uv_rect, src_w, src_h) = if let Some([sx, sy, sw, sh]) = src_rect {
                        (
                            [
                                sx / tex_size[0] as f32,
                                sy / tex_size[1] as f32,
                                sw / tex_size[0] as f32,
                                sh / tex_size[1] as f32,
                            ],
                            *sw,
                            *sh,
                        )
                    } else {
                        ([0., 0., 1., 1.], tex_size[0] as f32, tex_size[1] as f32)
                    };
                    let (slice_px, slice_scale, tile_center) = if let Some(ns) = nine_slice {
                        (
                            [ns.top, ns.right, ns.bottom, ns.left],
                            ns.scale * scale,
                            if ns.tile_center { 1. } else { 0. },
                        )
                    } else {
                        ([0.; 4], scale, 0.)
                    };
                    let fit_code = match fit {
                        ImageFit::Stretch => 0.,
                        ImageFit::Contain => 1.,
                        ImageFit::Cover => 2.,
                        ImageFit::Tile => 3.,
                    };
                    let is_multiply = if matches!(blend, BlendMode::Multiply) { 1. } else { 0. };
                    let has_mask = mask_image
                        .as_ref()
                        .is_some_and(|m| self.images.contains_key(m));
                    let off = self.image_pool.push(&ImageUniforms {
                        rect: [r.x, r.y, r.w, r.h],
                        radius: scale_radius(*radius, scale).0,
                        clip_rect: [clip_rect.x, clip_rect.y, clip_rect.w, clip_rect.h],
                        clip_radius: clip_radius.0,
                        uv_rect,
                        slice_px,
                        slice_meta: [src_w, src_h, slice_scale, if has_mask { 1. } else { 0. }],
                        tint: tint.to_array(),
                        filter: [filter.grayscale, filter.brightness, filter.contrast, is_multiply],
                        meta: [vw, vh, fit_code, tile_center],
                    });
                    staged.push(Staged::Image {
                        offset: off,
                        blend: *blend,
                        image_id: Some(image_id.clone()),
                        viewport_key: None,
                        mask_id: mask_image.clone(),
                    });
                }
                DrawCommand::Viewport {
                    rect,
                    radius,
                    scene_key,
                    ..
                } => {
                    if let Some((_, vp_size)) = viewports.get(scene_key) {
                        let r = scale_rect(*rect, scale);
                        let off = self.image_pool.push(&ImageUniforms {
                            rect: [r.x, r.y, r.w, r.h],
                            radius: scale_radius(*radius, scale).0,
                            clip_rect: [clip_rect.x, clip_rect.y, clip_rect.w, clip_rect.h],
                            clip_radius: clip_radius.0,
                            uv_rect: [0., 0., 1., 1.],
                            slice_px: [0.; 4],
                            slice_meta: [vp_size[0] as f32, vp_size[1] as f32, scale, 0.],
                            tint: [1., 1., 1., 1.],
                            filter: [0., 1., 1., 0.],
                            meta: [vw, vh, 2., 0.], // Cover fit preserves world aspect cleanly
                        });
                        staged.push(Staged::Image {
                            offset: off,
                            blend: BlendMode::Normal,
                            image_id: None,
                            viewport_key: Some(scene_key.clone()),
                            mask_id: None,
                        });
                        blur_dirty = true;
                    }
                }
                DrawCommand::CustomShader {
                    rect,
                    radius,
                    shader_id,
                    image_id,
                    time,
                    pointer_norm,
                    state_flags,
                    params,
                } => {
                    if self.custom_shaders.contains_key(shader_id) {
                        let r = scale_rect(*rect, scale);
                        let off = self.custom_pool.push(&CustomShaderUniforms {
                            rect: [r.x, r.y, r.w, r.h],
                            radius: scale_radius(*radius, scale).0,
                            clip_rect: [clip_rect.x, clip_rect.y, clip_rect.w, clip_rect.h],
                            clip_radius: clip_radius.0,
                            viewport_time: [vw, vh, scale, *time],
                            pointer_state: [pointer_norm[0], pointer_norm[1], *state_flags as f32, 0.],
                            params: *params,
                        });
                        staged.push(Staged::CustomShader {
                            offset: off,
                            shader_id: shader_id.clone(),
                            image_id: image_id.clone(),
                        });
                    }
                }
                DrawCommand::Text {
                    origin,
                    scale: t_scale,
                    glyphs,
                    shadow_color,
                    shadow_offset,
                } => {
                    let start = self.glyph_instances.len() as u32;
                    let ox = (origin[0] * t_scale).round();
                    let oy = (origin[1] * t_scale).round();
                    if let Some(scol) = shadow_color {
                        let sx = (shadow_offset[0] * t_scale).round();
                        let sy = (shadow_offset[1] * t_scale).round();
                        for g in glyphs {
                            if let Some(uv) = self.glyph_atlas.get_or_upload(q, g.key, text_engine) {
                                self.glyph_instances.push(GlyphInstance {
                                    rect: [
                                        (ox + g.x + sx).round(),
                                        (oy + g.y + sy).round(),
                                        g.width as f32,
                                        g.height as f32,
                                    ],
                                    uv_rect: uv,
                                    color: scol.to_array(),
                                    is_color: 0.,
                                });
                            }
                        }
                    }
                    for g in glyphs {
                        if let Some(uv) = self.glyph_atlas.get_or_upload(q, g.key, text_engine) {
                            self.glyph_instances.push(GlyphInstance {
                                rect: [
                                    (ox + g.x).round(),
                                    (oy + g.y).round(),
                                    g.width as f32,
                                    g.height as f32,
                                ],
                                uv_rect: uv,
                                color: g.color.to_array(),
                                is_color: if g.is_color { 1. } else { 0. },
                            });
                        }
                    }
                    let end = self.glyph_instances.len() as u32;
                    if end > start {
                        let global_offset = self.glyph_pool.push(&GlyphGlobals {
                            viewport: [vw, vh, 0., 0.],
                            clip_rect: [clip_rect.x, clip_rect.y, clip_rect.w, clip_rect.h],
                            clip_radius: clip_radius.0,
                        });
                        staged.push(Staged::Glyphs {
                            global_offset,
                            range: start..end,
                        });
                    }
                }
            }
        }

        // Upload staged uniform buffers and recreate persistent bind groups if grown
        if self.quad_pool.upload(d, q) {
            self.quad_bg = d.create_bind_group(&w::BindGroupDescriptor {
                label: Some("rge-ui quad bg"),
                layout: &self.quad_layout,
                entries: &[w::BindGroupEntry {
                    binding: 0,
                    resource: self.quad_pool.binding(),
                }],
            });
        }
        if self.shadow_pool.upload(d, q) {
            self.shadow_bg = d.create_bind_group(&w::BindGroupDescriptor {
                label: Some("rge-ui shadow bg"),
                layout: &self.shadow_layout,
                entries: &[w::BindGroupEntry {
                    binding: 0,
                    resource: self.shadow_pool.binding(),
                }],
            });
        }
        if self.image_pool.upload(d, q) {
            self.image_bgs.clear();
        }
        if self.custom_pool.upload(d, q) {
            self.custom_bgs.clear();
        }
        if self.vector_pool.upload(d, q) {
            self.vector_bg = d.create_bind_group(&w::BindGroupDescriptor {
                label: Some("rge-ui vector bg"),
                layout: &self.vector_layout,
                entries: &[w::BindGroupEntry {
                    binding: 0,
                    resource: self.vector_pool.binding(),
                }],
            });
        }
        if uses_blur {
            let expected = [(target_size[0] / 2).max(1), (target_size[1] / 2).max(1)];
            if self.blur_targets.as_ref().is_none_or(|b| b.size != expected) {
                self.blur_targets = Some(BlurTargets::new(d, target_size));
            }
        }
        if self.glyph_pool.upload(d, q) {
            self.glyph_bg = d.create_bind_group(&w::BindGroupDescriptor {
                label: Some("rge-ui glyph bg"),
                layout: &self.glyph_layout,
                entries: &[
                    w::BindGroupEntry {
                        binding: 0,
                        resource: self.glyph_pool.binding(),
                    },
                    w::BindGroupEntry {
                        binding: 1,
                        resource: w::BindingResource::TextureView(&self.glyph_atlas.view),
                    },
                    w::BindGroupEntry {
                        binding: 2,
                        resource: w::BindingResource::Sampler(&self.linear_sampler),
                    },
                ],
            });
        }

        if !self.glyph_instances.is_empty() {
            if self.glyph_instances.len() > self.glyph_vcap {
                self.glyph_vcap = self.glyph_instances.len().next_power_of_two();
                self.glyph_vbuf = d.create_buffer(&w::BufferDescriptor {
                    label: Some("rge-ui glyph instances"),
                    size: (self.glyph_vcap * size_of::<GlyphInstance>()) as u64,
                    usage: w::BufferUsages::VERTEX | w::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                crate::gpu_profile::record_buffer_create(0);
            }
            let glyph_bytes = bytemuck::cast_slice(&self.glyph_instances);
            q.write_buffer(&self.glyph_vbuf, 0, glyph_bytes);
            crate::gpu_profile::record_buffer_upload(glyph_bytes.len() as u64);
        }
        crate::gpu_profile::record_ui_atlas(
            self.glyph_atlas.occupancy(),
            self.glyph_atlas.entries.len() as u32,
            self.glyph_atlas.take_clears(),
        );

        // Resolve bind groups for images / viewports / custom shaders using persistent caches
        let ops: Vec<RecordedOp> = staged
            .into_iter()
            .map(|s| match s {
                Staged::Scissor(r) => RecordedOp::Scissor(r),
                Staged::BlurSnapshot { radius_px } => RecordedOp::BlurSnapshot { radius_px },
                Staged::BackdropGlass { offset } => RecordedOp::BackdropGlass { offset },
                Staged::Quad { offset } => RecordedOp::Quad { offset },
                Staged::Shadow { offset } => RecordedOp::Shadow { offset },
                Staged::Vector { offset } => RecordedOp::Vector { offset },
                Staged::Image {
                    offset,
                    blend,
                    image_id,
                    viewport_key,
                    mask_id,
                } => {
                    if let Some(vp_key) = viewport_key.as_deref()
                        && let Some((vp_view, _)) = viewports.get(vp_key)
                    {
                        crate::gpu_profile::record_bind_group_create();
                        let bg = d.create_bind_group(&w::BindGroupDescriptor {
                            label: Some("rge-ui viewport bg"),
                            layout: &self.image_layout,
                            entries: &[
                                w::BindGroupEntry {
                                    binding: 0,
                                    resource: self.image_pool.binding(),
                                },
                                w::BindGroupEntry {
                                    binding: 1,
                                    resource: w::BindingResource::TextureView(vp_view),
                                },
                                w::BindGroupEntry {
                                    binding: 2,
                                    resource: w::BindingResource::TextureView(&self.white_view),
                                },
                                w::BindGroupEntry {
                                    binding: 3,
                                    resource: w::BindingResource::Sampler(&self.linear_sampler),
                                },
                            ],
                        });
                        RecordedOp::ImageTransient {
                            offset,
                            blend,
                            bind_group: bg,
                        }
                    } else {
                        let key = (image_id, mask_id);
                        if !self.image_bgs.contains_key(&key) {
                            let base_view = key
                                .0
                                .as_deref()
                                .and_then(|id| self.images.get(id).map(|img| &img.view))
                                .unwrap_or(&self.white_view);
                            let mask_view = key
                                .1
                                .as_deref()
                                .and_then(|id| self.images.get(id).map(|img| &img.view))
                                .unwrap_or(&self.white_view);
                            let bg = d.create_bind_group(&w::BindGroupDescriptor {
                                label: Some("rge-ui cached image bg"),
                                layout: &self.image_layout,
                                entries: &[
                                    w::BindGroupEntry {
                                        binding: 0,
                                        resource: self.image_pool.binding(),
                                    },
                                    w::BindGroupEntry {
                                        binding: 1,
                                        resource: w::BindingResource::TextureView(base_view),
                                    },
                                    w::BindGroupEntry {
                                        binding: 2,
                                        resource: w::BindingResource::TextureView(mask_view),
                                    },
                                    w::BindGroupEntry {
                                        binding: 3,
                                        resource: w::BindingResource::Sampler(&self.linear_sampler),
                                    },
                                ],
                            });
                            self.image_bgs.insert(key.clone(), bg);
                        }
                        RecordedOp::ImageCached { offset, blend, key }
                    }
                }
                Staged::CustomShader {
                    offset,
                    shader_id,
                    image_id,
                } => {
                    if !self.custom_bgs.contains_key(&image_id) {
                        let tex_view = image_id
                            .as_deref()
                            .and_then(|id| self.images.get(id).map(|img| &img.view))
                            .unwrap_or(&self.white_view);
                        let bg = d.create_bind_group(&w::BindGroupDescriptor {
                            label: Some("rge-ui cached custom bg"),
                            layout: &self.custom_layout,
                            entries: &[
                                w::BindGroupEntry {
                                    binding: 0,
                                    resource: self.custom_pool.binding(),
                                },
                                w::BindGroupEntry {
                                    binding: 1,
                                    resource: w::BindingResource::TextureView(tex_view),
                                },
                                w::BindGroupEntry {
                                    binding: 2,
                                    resource: w::BindingResource::Sampler(&self.linear_sampler),
                                },
                            ],
                        });
                        self.custom_bgs.insert(image_id.clone(), bg);
                    }
                    RecordedOp::CustomShader {
                        offset,
                        shader_id,
                        key: image_id,
                    }
                }
                Staged::Glyphs {
                    global_offset,
                    range,
                } => RecordedOp::Glyphs {
                    global_offset,
                    instance_range: range,
                },
            })
            .collect();

        // Prepare glass bind group referencing blur_targets.view_b when BackdropBlur is used
        let glass_bg = self.blur_targets.as_ref().map(|bt| {
            crate::gpu_profile::record_bind_group_create();
            d.create_bind_group(&w::BindGroupDescriptor {
                label: Some("rge-ui backdrop glass bg"),
                layout: &self.image_layout,
                entries: &[
                    w::BindGroupEntry {
                        binding: 0,
                        resource: self.image_pool.binding(),
                    },
                    w::BindGroupEntry {
                        binding: 1,
                        resource: w::BindingResource::TextureView(&bt.view_b),
                    },
                    w::BindGroupEntry {
                        binding: 2,
                        resource: w::BindingResource::TextureView(&self.white_view),
                    },
                    w::BindGroupEntry {
                        binding: 3,
                        resource: w::BindingResource::Sampler(&self.linear_sampler),
                    },
                ],
            })
        });

        // Pass 2: execute GPU render passes (splitting cleanly on BlurSnapshot barriers)
        let mut first_pass = true;
        let mut cur_scissor = [0, 0, target_size[0], target_size[1]];
        let mut op_idx = 0;

        while op_idx <= ops.len() {
            // Find next BlurSnapshot barrier
            let seg_end = ops[op_idx..]
                .iter()
                .position(|o| matches!(o, RecordedOp::BlurSnapshot { .. }))
                .map(|p| op_idx + p)
                .unwrap_or(ops.len());

            if first_pass || seg_end > op_idx {
                let load = if first_pass {
                    first_pass = false;
                    match clear {
                        Some(c) => w::LoadOp::Clear(w::Color {
                            r: f64::from(c.r),
                            g: f64::from(c.g),
                            b: f64::from(c.b),
                            a: f64::from(c.a),
                        }),
                        None => w::LoadOp::Load,
                    }
                } else {
                    w::LoadOp::Load
                };
                let scope_ui = profiler.as_mut().and_then(|p| p.scope("ui_pass"));
                let mut pass = enc.begin_render_pass(&w::RenderPassDescriptor {
                    label: Some("rge-ui pass"),
                    timestamp_writes: profiler.as_ref().and_then(|p| p.writes(scope_ui)),
                    color_attachments: &[Some(color(target_view, load))],
                    ..Default::default()
                });
                pass.set_scissor_rect(cur_scissor[0], cur_scissor[1], cur_scissor[2], cur_scissor[3]);

                for op in &ops[op_idx..seg_end] {
                    match op {
                        RecordedOp::Scissor(r) => {
                            cur_scissor = *r;
                            pass.set_scissor_rect(r[0], r[1], r[2], r[3]);
                        }
                        RecordedOp::Shadow { offset } => {
                            pass.set_pipeline(&self.shadow_pipe);
                            pass.set_bind_group(0, &self.shadow_bg, &[*offset]);
                            pass.draw(0..6, 0..1);
                            crate::gpu_profile::record_draw(crate::gpu_profile::DrawKind::Ui, 2, 1);
                        }
                        RecordedOp::Quad { offset } => {
                            pass.set_pipeline(&self.quad_pipe);
                            pass.set_bind_group(0, &self.quad_bg, &[*offset]);
                            pass.draw(0..6, 0..1);
                            crate::gpu_profile::record_draw(crate::gpu_profile::DrawKind::Ui, 2, 1);
                        }
                        RecordedOp::Vector { offset } => {
                            pass.set_pipeline(&self.vector_pipe);
                            pass.set_bind_group(0, &self.vector_bg, &[*offset]);
                            pass.draw(0..6, 0..1);
                            crate::gpu_profile::record_draw(crate::gpu_profile::DrawKind::Ui, 2, 1);
                        }
                        RecordedOp::BackdropGlass { offset } => {
                            if let Some(bg) = &glass_bg {
                                pass.set_pipeline(&self.image_pipes[0]);
                                pass.set_bind_group(0, bg, &[*offset]);
                                pass.draw(0..6, 0..1);
                                crate::gpu_profile::record_draw(crate::gpu_profile::DrawKind::Ui, 2, 1);
                            }
                        }
                        RecordedOp::ImageCached { offset, blend, key } => {
                            let idx = match blend {
                                BlendMode::Normal => 0,
                                BlendMode::Additive => 1,
                                BlendMode::Multiply => 2,
                            };
                            if let Some(bg) = self.image_bgs.get(key) {
                                pass.set_pipeline(&self.image_pipes[idx]);
                                pass.set_bind_group(0, bg, &[*offset]);
                                pass.draw(0..6, 0..1);
                                crate::gpu_profile::record_draw(crate::gpu_profile::DrawKind::Ui, 2, 1);
                            }
                        }
                        RecordedOp::ImageTransient {
                            offset,
                            blend,
                            bind_group,
                        } => {
                            let idx = match blend {
                                BlendMode::Normal => 0,
                                BlendMode::Additive => 1,
                                BlendMode::Multiply => 2,
                            };
                            pass.set_pipeline(&self.image_pipes[idx]);
                            pass.set_bind_group(0, bind_group, &[*offset]);
                            pass.draw(0..6, 0..1);
                            crate::gpu_profile::record_draw(crate::gpu_profile::DrawKind::Ui, 2, 1);
                        }
                        RecordedOp::CustomShader {
                            offset,
                            shader_id,
                            key,
                        } => {
                            if let Some((_, pipe)) = self.custom_shaders.get(shader_id)
                                && let Some(bg) = self.custom_bgs.get(key)
                            {
                                pass.set_pipeline(pipe);
                                pass.set_bind_group(0, bg, &[*offset]);
                                pass.draw(0..6, 0..1);
                                crate::gpu_profile::record_draw(crate::gpu_profile::DrawKind::Ui, 2, 1);
                            }
                        }
                        RecordedOp::Glyphs {
                            global_offset,
                            instance_range,
                        } => {
                            pass.set_pipeline(&self.glyph_pipe);
                            pass.set_bind_group(0, &self.glyph_bg, &[*global_offset]);
                            pass.set_vertex_buffer(0, self.glyph_vbuf.slice(..));
                            let n = instance_range.end.saturating_sub(instance_range.start);
                            pass.draw(0..6, instance_range.clone());
                            crate::gpu_profile::record_draw(crate::gpu_profile::DrawKind::Ui, 2, n);
                        }
                        RecordedOp::BlurSnapshot { .. } => unreachable!(),
                    }
                }
            }

            if seg_end >= ops.len() {
                break;
            }
            if let RecordedOp::BlurSnapshot { radius_px } = ops[seg_end]
                && let Some(bt) = &self.blur_targets
            {
                let h_params = BlurUniforms {
                    dir_texel: [1.0, 0.0, 1.0 / vw, 1.0 / vh],
                    params: [radius_px, 0., 0., 0.],
                };
                let v_params = BlurUniforms {
                    dir_texel: [0.0, 1.0, 1.0 / bt.size[0] as f32, 1.0 / bt.size[1] as f32],
                    params: [radius_px, 0., 0., 0.],
                };
                let hb = bytemuck::bytes_of(&h_params);
                let vb = bytemuck::bytes_of(&v_params);
                q.write_buffer(&self.blur_ubuf_h, 0, hb);
                q.write_buffer(&self.blur_ubuf_v, 0, vb);
                crate::gpu_profile::record_buffer_upload((hb.len() + vb.len()) as u64);

                crate::gpu_profile::record_bind_group_create();
                let bg_h = d.create_bind_group(&w::BindGroupDescriptor {
                    label: Some("rge-ui blur H bg"),
                    layout: &self.blur_layout,
                    entries: &[
                        w::BindGroupEntry {
                            binding: 0,
                            resource: self.blur_ubuf_h.as_entire_binding(),
                        },
                        w::BindGroupEntry {
                            binding: 1,
                            resource: w::BindingResource::TextureView(target_view),
                        },
                        w::BindGroupEntry {
                            binding: 2,
                            resource: w::BindingResource::Sampler(&self.linear_sampler),
                        },
                    ],
                });
                crate::gpu_profile::record_bind_group_create();
                let bg_v = d.create_bind_group(&w::BindGroupDescriptor {
                    label: Some("rge-ui blur V bg"),
                    layout: &self.blur_layout,
                    entries: &[
                        w::BindGroupEntry {
                            binding: 0,
                            resource: self.blur_ubuf_v.as_entire_binding(),
                        },
                        w::BindGroupEntry {
                            binding: 1,
                            resource: w::BindingResource::TextureView(&bt.view_a),
                        },
                        w::BindGroupEntry {
                            binding: 2,
                            resource: w::BindingResource::Sampler(&self.linear_sampler),
                        },
                    ],
                });
                let scope_h = profiler.as_mut().and_then(|p| p.scope("ui_blur_h"));
                let scope_v = profiler.as_mut().and_then(|p| p.scope("ui_blur_v"));
                {
                    let mut p = enc.begin_render_pass(&w::RenderPassDescriptor {
                        label: Some("rge-ui blur H"),
                        timestamp_writes: profiler.as_ref().and_then(|pr| pr.writes(scope_h)),
                        color_attachments: &[Some(color(&bt.view_a, w::LoadOp::Clear(w::Color::BLACK)))],
                        ..Default::default()
                    });
                    p.set_pipeline(&self.blur_pipe);
                    p.set_bind_group(0, &bg_h, &[]);
                    p.draw(0..3, 0..1);
                    crate::gpu_profile::record_draw(crate::gpu_profile::DrawKind::Ui, 1, 1);
                }
                {
                    let mut p = enc.begin_render_pass(&w::RenderPassDescriptor {
                        label: Some("rge-ui blur V"),
                        timestamp_writes: profiler.as_ref().and_then(|pr| pr.writes(scope_v)),
                        color_attachments: &[Some(color(&bt.view_b, w::LoadOp::Clear(w::Color::BLACK)))],
                        ..Default::default()
                    });
                    p.set_pipeline(&self.blur_pipe);
                    p.set_bind_group(0, &bg_v, &[]);
                    p.draw(0..3, 0..1);
                    crate::gpu_profile::record_draw(crate::gpu_profile::DrawKind::Ui, 1, 1);
                }
            }
            op_idx = seg_end + 1;
        }
    }
}

fn simple_ui_pipeline(
    d: &w::Device,
    layout: &w::PipelineLayout,
    module: &w::ShaderModule,
    label: &str,
    blend: w::BlendState,
    buffers: &[Option<w::VertexBufferLayout<'_>>],
    cache: Option<&w::PipelineCache>,
) -> w::RenderPipeline {
    d.create_counted_render_pipeline(&w::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: w::VertexState {
            module,
            entry_point: Some("vs_main"),
            buffers,
            compilation_options: Default::default(),
        },
        primitive: w::PrimitiveState::default(),
        depth_stencil: None,
        multisample: w::MultisampleState::default(),
        fragment: Some(w::FragmentState {
            module,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(w::ColorTargetState {
                format: FINAL,
                blend: Some(blend),
                write_mask: w::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache,
    })
}

fn scale_rect(r: Rect, s: f32) -> Rect {
    Rect::new(r.x * s, r.y * s, r.w * s, r.h * s)
}

fn scale_radius(r: Radius, s: f32) -> Radius {
    Radius(r.0.map(|v| v * s))
}

/// Convenience helper for uploading an existing RGBA8 buffer as a standalone GPU TextureView
/// (for instance, embedding a static rendered scene backdrop as a `<Viewport>` texture).
pub fn upload_viewport_texture(
    d: &w::Device,
    q: &w::Queue,
    width: u32,
    height: u32,
    rgba: &[u8],
    label: &str,
) -> (w::Texture, w::TextureView) {
    let tex = texture(
        d,
        [width, height],
        FINAL,
        w::TextureUsages::TEXTURE_BINDING | w::TextureUsages::COPY_DST,
        label,
    );
    q.write_texture(
        tex.as_image_copy(),
        rgba,
        w::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width * 4),
            rows_per_image: Some(height),
        },
        tex.size(),
    );
    let view = tex.create_view(&Default::default());
    (tex, view)
}
