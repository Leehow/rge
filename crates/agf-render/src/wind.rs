use super::w;
use agf_core::wind::{GUST_TEX_SIZE, WindField, WindGpu};
use w::util::DeviceExt;

/// One ambient field shared by all vertex consumers on this device.
pub(super) struct Resources {
    texture: w::Texture,
    bindings: Bindings,
    seed: Option<u64>,
    previous_time: Option<f64>,
    packed: WindGpu,
}

impl Resources {
    const EXTENT: w::Extent3d = w::Extent3d {
        width: GUST_TEX_SIZE,
        height: GUST_TEX_SIZE,
        depth_or_array_layers: 1,
    };

    pub fn new(d: &w::Device) -> Self {
        let uniform = d.create_buffer_init(&w::util::BufferInitDescriptor {
            label: Some("ambient wind"),
            contents: &WindGpu::zeroed().to_bytes(),
            usage: w::BufferUsages::UNIFORM | w::BufferUsages::COPY_DST,
        });
        let texture = d.create_texture(&w::TextureDescriptor {
            label: Some("ambient wind gust tile"),
            size: Self::EXTENT,
            mip_level_count: 1,
            sample_count: 1,
            dimension: w::TextureDimension::D2,
            format: w::TextureFormat::Rgba8Unorm,
            usage: w::TextureUsages::TEXTURE_BINDING | w::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let sampler = d.create_sampler(&w::SamplerDescriptor {
            address_mode_u: w::AddressMode::Repeat,
            address_mode_v: w::AddressMode::Repeat,
            mag_filter: w::FilterMode::Linear,
            min_filter: w::FilterMode::Linear,
            ..Default::default()
        });
        Self {
            bindings: Bindings {
                uniform,
                view,
                sampler,
            },
            texture,
            seed: None,
            previous_time: None,
            packed: WindGpu::zeroed(),
        }
    }

    pub fn layout(first: u32) -> [w::BindGroupLayoutEntry; 3] {
        let entry = |binding, ty| w::BindGroupLayoutEntry {
            binding,
            ty,
            visibility: w::ShaderStages::VERTEX,
            count: None,
        };
        [
            entry(
                first,
                w::BindingType::Buffer {
                    ty: w::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: w::BufferSize::new(64),
                },
            ),
            entry(
                first + 1,
                w::BindingType::Texture {
                    sample_type: w::TextureSampleType::Float { filterable: true },
                    view_dimension: w::TextureViewDimension::D2,
                    multisampled: false,
                },
            ),
            entry(
                first + 2,
                w::BindingType::Sampler(w::SamplerBindingType::Filtering),
            ),
        ]
    }

    pub fn entries(&self, first: u32) -> [w::BindGroupEntry<'_>; 3] {
        self.bindings.entries(first)
    }

    pub fn bindings(&self) -> Bindings {
        self.bindings.clone()
    }

    /// Drop previous-frame phase without discarding the seed-keyed texture or GPU bindings.
    pub fn reset_for_new_request(&mut self) {
        self.previous_time = None;
    }

    pub fn update(&mut self, q: &w::Queue, field: Option<WindField>, seconds: f32) {
        let packed = if let Some(field) = field.filter(|f| !f.is_calm()) {
            if self.seed != Some(field.seed) {
                let tile = field.gust_texture();
                q.write_texture(
                    self.texture.as_image_copy(),
                    &tile.rgba,
                    w::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(4 * tile.size),
                        rows_per_image: Some(tile.size),
                    },
                    Self::EXTENT,
                );
                self.seed = Some(field.seed);
                self.previous_time = None;
            }
            let now = f64::from(seconds);
            let previous = self.previous_time.replace(now).unwrap_or(now);
            field.uniform_step(now, previous)
        } else {
            self.previous_time = None;
            WindGpu::zeroed()
        };
        if packed != self.packed {
            q.write_buffer(&self.bindings.uniform, 0, &packed.to_bytes());
            self.packed = packed;
        }
    }
}

#[derive(Clone)]
pub(super) struct Bindings {
    uniform: w::Buffer,
    view: w::TextureView,
    sampler: w::Sampler,
}

impl Bindings {
    pub fn entries(&self, first: u32) -> [w::BindGroupEntry<'_>; 3] {
        [
            w::BindGroupEntry {
                binding: first,
                resource: self.uniform.as_entire_binding(),
            },
            w::BindGroupEntry {
                binding: first + 1,
                resource: w::BindingResource::TextureView(&self.view),
            },
            w::BindGroupEntry {
                binding: first + 2,
                resource: w::BindingResource::Sampler(&self.sampler),
            },
        ]
    }
}
