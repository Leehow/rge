//! GPU-driven deterministic world-anchored compute scatter + indirect draw for meadow grass.
//!
//! Default OFF (`OutdoorScene::gpu_grass == None`). When enabled, replaces CPU grass generation
//! (`outdoor.grass` and `generator: "grass"` scatter rules) with a world-aligned 8 m tile compute
//! pass (`gpu_scatter.wgsl`) that samples a compact terrain height + mask field and feeds
//! `OutdoorPass::draw_grass` directly via `RenderPass::draw_indexed_indirect`.
//!
//! **CSM shadows**: neither CPU `OutdoorPass::draw_grass` nor GPU-scatter grass casts CSM shadows
//! in this slice (blades receive CSM shadows + root AO in `outdoor.wgsl::grass_fs`). Adding grass
//! CSM shadow casting in a future slice requires a dedicated per-cascade frustum tile list rather
//! than reusing the main camera frustum.
use crate::gpu_profile::PipelineDeviceExt;
use super::outdoor::GrassInstance;
use super::terrain_chunks::box_in_frustum;
use bytemuck::{Pod, Zeroable};
use glam::{Vec3, Vec4};
use std::hash::{Hash, Hasher};
use std::mem::size_of;
use std::sync::Arc;
use wgpu as w;
use wgpu::util::DeviceExt;

/// World-space tile edge (metres).
pub(crate) const GPU_SCATTER_TILE_M: f32 = 8.0;
const MAX_TILES: usize = 4096;
/// Allowed GPU instance capacity range (`max_instances` clamps into this range).
const MIN_GPU_CAPACITY: u32 = 256;
const MAX_GPU_CAPACITY: u32 = 4_194_304;

/// Compact world-space terrain height + avoidance/biome field baked once on CPU when GPU scatter
/// is enabled (never built or allocated when GPU scatter is OFF).
#[derive(Clone, Debug)]
pub struct GpuScatterField {
    /// World-space bounds `[min_x, min_z, max_x, max_z]` in metres.
    pub rect: [f32; 4],
    /// Texels along X and Z (`heights.len() == width * height`).
    pub width: u32,
    pub height: u32,
    /// Exact world-space ground height `y` per texel (`R32Float`).
    pub heights: Vec<f32>,
    /// Packed `Rgba8Unorm`: `r,g = normal_xz * 0.5 + 0.5`, `b = survival_mask`, `a = biome_hint`.
    pub mask: Vec<[u8; 4]>,
    /// `[min_y, max_y]` across `heights` for conservative tile frustum bounds.
    pub height_range: [f32; 2],
    /// Deterministic 128-bit content hash (FNV-1a pair) for change detection & world digests.
    pub digest: [u64; 2],
}

impl GpuScatterField {
    pub fn new(rect: [f32; 4], width: u32, height: u32, heights: Vec<f32>, mask: Vec<[u8; 4]>) -> Self {
        assert_eq!(heights.len(), (width * height) as usize, "height grid size mismatch");
        assert_eq!(mask.len(), (width * height) as usize, "mask grid size mismatch");
        let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
        for &h in &heights {
            lo = lo.min(h);
            hi = hi.max(h);
        }
        if !lo.is_finite() || !hi.is_finite() {
            lo = 0.0;
            hi = 1.0;
        }
        let digest = field_digest(rect, width, height, &heights, &mask);
        Self {
            rect,
            width,
            height,
            heights,
            mask,
            height_range: [lo, hi],
            digest,
        }
    }
}

impl PartialEq for GpuScatterField {
    fn eq(&self, other: &Self) -> bool {
        self.width == other.width
            && self.height == other.height
            && self.rect.map(f32::to_bits) == other.rect.map(f32::to_bits)
            && self.digest == other.digest
    }
}

fn field_digest(rect: [f32; 4], width: u32, height: u32, heights: &[f32], mask: &[[u8; 4]]) -> [u64; 2] {
    let mut h1 = 0xcbf2_9ce4_8422_2325u64;
    let mut h2 = 0x8422_2325_cbf2_9ce4u64;
    let mut mix = |bytes: &[u8]| {
        for &b in bytes {
            h1 ^= u64::from(b);
            h1 = h1.wrapping_mul(0x0100_0000_01b3);
            h2 = h2.wrapping_mul(0x0100_0000_01b3) ^ u64::from(b).wrapping_add(0x9e);
        }
    };
    for v in rect {
        mix(&v.to_bits().to_le_bytes());
    }
    mix(&width.to_le_bytes());
    mix(&height.to_le_bytes());
    mix(bytemuck::cast_slice(heights));
    mix(bytemuck::cast_slice(mask));
    [h1, h2]
}

/// GPU scatter configuration carried on [`super::outdoor::OutdoorScene`] when opt-in GPU scatter
/// is enabled (`None` = default OFF, legacy CPU path).
#[derive(Clone, Debug)]
pub struct GpuGrassParams {
    pub field: Arc<GpuScatterField>,
    pub density_per_m2: f32,
    pub radius_m: f32,
    pub fade_m: f32,
    pub scale: [f32; 2],
    pub height_scale: [f32; 2],
    pub clumping: f32,
    pub flowers: f32,
    pub min_normal_y: f32,
    pub hue_bias: f32,
    pub water_level: f32,
    pub seed: u32,
    pub max_instances: u32,
}

impl PartialEq for GpuGrassParams {
    fn eq(&self, other: &Self) -> bool {
        self.field == other.field
            && self.density_per_m2.to_bits() == other.density_per_m2.to_bits()
            && self.radius_m.to_bits() == other.radius_m.to_bits()
            && self.fade_m.to_bits() == other.fade_m.to_bits()
            && self.scale.map(f32::to_bits) == other.scale.map(f32::to_bits)
            && self.height_scale.map(f32::to_bits) == other.height_scale.map(f32::to_bits)
            && self.clumping.to_bits() == other.clumping.to_bits()
            && self.flowers.to_bits() == other.flowers.to_bits()
            && self.min_normal_y.to_bits() == other.min_normal_y.to_bits()
            && self.hue_bias.to_bits() == other.hue_bias.to_bits()
            && self.water_level.to_bits() == other.water_level.to_bits()
            && self.seed == other.seed
            && self.max_instances == other.max_instances
    }
}

impl GpuGrassParams {
    pub fn digest_into(&self, feed: &mut dyn FnMut(&[u8])) {
        feed(b"gpu_grass_v1");
        for d in self.field.digest {
            feed(&d.to_le_bytes());
        }
        for f in [
            self.density_per_m2,
            self.radius_m,
            self.fade_m,
            self.scale[0],
            self.scale[1],
            self.height_scale[0],
            self.height_scale[1],
            self.clumping,
            self.flowers,
            self.min_normal_y,
            self.hue_bias,
            self.water_level,
        ] {
            feed(&f.to_bits().to_le_bytes());
        }
        feed(&self.seed.to_le_bytes());
        feed(&self.max_instances.to_le_bytes());
    }

    pub(crate) fn state_hash<H: Hasher>(&self, h: &mut H) {
        self.field.digest.hash(h);
        for f in [
            self.density_per_m2,
            self.radius_m,
            self.fade_m,
            self.scale[0],
            self.scale[1],
            self.height_scale[0],
            self.height_scale[1],
            self.clumping,
            self.flowers,
            self.min_normal_y,
            self.hue_bias,
            self.water_level,
        ] {
            f.to_bits().hash(h);
        }
        self.seed.hash(h);
        self.max_instances.hash(h);
    }
}

#[repr(C, align(16))]
#[derive(Clone, Copy, PartialEq, Pod, Zeroable)]
struct GpuScatterUniforms {
    frustum: [[f32; 4]; 6],
    cam_water: [f32; 4],
    field_rect: [f32; 4],
    field_rect_max: [f32; 4],
    grass_radii: [f32; 4],
    grass_shape: [f32; 4],
    grass_dens: [f32; 4],
    counts: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
pub struct DrawIndexedIndirectGpu {
    pub index_count: u32,
    pub instance_count: u32,
    pub first_index: u32,
    pub base_vertex: i32,
    pub first_instance: u32,
    /// Exact surviving instance count across all visible tiles before `max_instances` clamping.
    pub total_requested: u32,
    /// Exact truncated instance count (`total_requested.saturating_sub(max_instances)`).
    pub overflow_count: u32,
    pub _pad: u32,
}

const _: () = {
    assert!(size_of::<GpuScatterUniforms>() == 208);
    assert!(std::mem::offset_of!(GpuScatterUniforms, cam_water) == 96);
    assert!(std::mem::offset_of!(GpuScatterUniforms, grass_dens) == 176);
    assert!(std::mem::offset_of!(GpuScatterUniforms, counts) == 192);
    assert!(size_of::<DrawIndexedIndirectGpu>() == 32);
};

/// Pure 32-bit unsigned integer PCG32 matching `gpu_scatter.wgsl::pcg32`.
#[cfg(test)]
pub(crate) fn pcg32(v: u32) -> u32 {
    let state = v.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
    let shift = (state >> 28).wrapping_add(4);
    let word = ((state >> shift) ^ state).wrapping_mul(277_803_737);
    (word >> 22) ^ word
}

/// Per-tile integer seed matching `gpu_scatter.wgsl::tile_seed`.
#[cfg(test)]
pub(crate) fn tile_seed_u32(tx: i32, tz: i32, base_seed: u32) -> u32 {
    let hx = pcg32((tx as u32) ^ base_seed.wrapping_mul(0x9E37_79B1));
    pcg32((tz as u32) ^ hx)
}

/// Per-cell integer hash matching `gpu_scatter.wgsl::cell_hash_u32`.
#[cfg(test)]
pub(crate) fn cell_hash_u32(tx: i32, tz: i32, lx: u32, lz: u32, base_seed: u32, salt: u32) -> u32 {
    let ts = tile_seed_u32(tx, tz, base_seed);
    let idx = (lz << 16) | (lx & 0xFFFF);
    pcg32(ts ^ pcg32(idx ^ salt))
}

#[cfg(test)]
fn u24_to_unit(h: u32) -> f32 {
    (h & 0x00FF_FFFF) as f32 * (1.0 / 16_777_216.0)
}

/// Normalized inward-pointing frustum planes (`dot(p.xyz, pos) + p.w >= -radius` in world metres).
fn normalize_frustum(planes: &[Vec4; 6]) -> [[f32; 4]; 6] {
    planes.map(|p| {
        let len = p.truncate().length();
        if len > 1e-6 {
            (p / len).to_array()
        } else {
            p.to_array()
        }
    })
}

/// Deterministically select visible world-space 8 m tiles overlapping `[eye - r, eye + r]` and
/// `rect`, culled against the 6 camera frustum planes and ordered using pure integer millimetre
/// squared distance + `(tz, tx)` tie-breaking (zero float tie-breaking across platforms).
pub(crate) fn select_visible_tiles(
    eye: [f32; 3],
    frustum: &[Vec4; 6],
    rect: [f32; 4],
    height_range: [f32; 2],
    radius_m: f32,
) -> Vec<[i32; 4]> {
    let r = radius_m.max(1.0);
    let x0 = (eye[0] - r).max(rect[0]);
    let x1 = (eye[0] + r).min(rect[2]);
    let z0 = (eye[2] - r).max(rect[1]);
    let z1 = (eye[2] + r).min(rect[3]);
    if x1 <= x0 || z1 <= z0 {
        return Vec::new();
    }
    let tx0 = (x0 / GPU_SCATTER_TILE_M).floor() as i32;
    let tx1 = (x1 / GPU_SCATTER_TILE_M).ceil() as i32;
    let tz0 = (z0 / GPU_SCATTER_TILE_M).floor() as i32;
    let tz1 = (z1 / GPU_SCATTER_TILE_M).ceil() as i32;

    let tile_mm = (GPU_SCATTER_TILE_M * 1000.0) as i64;
    let eye_mm_x = (eye[0] as f64 * 1000.0).round() as i64;
    let eye_mm_z = (eye[2] as f64 * 1000.0).round() as i64;
    let r_mm = (r as f64 * 1000.0).ceil() as i64;
    let r2_mm = r_mm.saturating_mul(r_mm);

    let y_lo = height_range[0] - 0.5;
    let y_hi = height_range[1] + 2.0;

    let mut tiles: Vec<(i64, i32, i32)> = Vec::new();
    for tz in tz0..tz1 {
        let wz0_mm = i64::from(tz) * tile_mm;
        let wz1_mm = wz0_mm + tile_mm;
        let dz_mm = (wz0_mm - eye_mm_z).max(eye_mm_z - wz1_mm).max(0);
        let wz0 = tz as f32 * GPU_SCATTER_TILE_M;
        let wz1 = wz0 + GPU_SCATTER_TILE_M;
        for tx in tx0..tx1 {
            let wx0_mm = i64::from(tx) * tile_mm;
            let wx1_mm = wx0_mm + tile_mm;
            let dx_mm = (wx0_mm - eye_mm_x).max(eye_mm_x - wx1_mm).max(0);
            let d2_mm = dx_mm.saturating_mul(dx_mm).saturating_add(dz_mm.saturating_mul(dz_mm));
            if d2_mm > r2_mm {
                continue;
            }
            let wx0 = tx as f32 * GPU_SCATTER_TILE_M;
            let wx1 = wx0 + GPU_SCATTER_TILE_M;
            if !box_in_frustum(frustum, Vec3::new(wx0, y_lo, wz0), Vec3::new(wx1, y_hi, wz1)) {
                continue;
            }
            tiles.push((d2_mm, tz, tx));
        }
    }
    tiles.sort_unstable();
    tiles.truncate(MAX_TILES);
    tiles.into_iter().map(|(_, tz, tx)| [tx, tz, 0, 0]).collect()
}

/// Grid cells per 8 m tile axis and density survival multiplier for a target density/m².
pub(crate) fn tile_grid_params(density_per_m2: f32, max_n: u32) -> (u32, f32) {
    if density_per_m2 <= 0.0 {
        return (0, 0.0);
    }
    let area = GPU_SCATTER_TILE_M * GPU_SCATTER_TILE_M;
    let target = area * density_per_m2 * 1.15;
    let n = (target.sqrt().ceil() as u32).clamp(1, max_n);
    let cand_density = (n * n) as f32 / area;
    let ratio = (density_per_m2 / cand_density).clamp(0.0, 1.0);
    (n, ratio)
}

/// Smooth monotonic distance density/LOD survival curve matching `gpu_scatter.wgsl::distance_lod_keep`.
#[cfg(test)]
pub(crate) fn distance_lod_keep_cpu(d: f32, fade_m: f32, radius_m: f32) -> f32 {
    if d >= radius_m {
        return 0.0;
    }
    if d <= fade_m {
        return 1.0;
    }
    let t = ((d - fade_m) / (radius_m - fade_m).max(1e-5)).clamp(0.0, 1.0);
    let fade = t * t * (3.0 - 2.0 * t);
    (1.0 - fade).max(0.0).powf(1.65)
}

/// Lazily initialized GPU compute scatter pass owned by `OutdoorPass`.
pub(crate) struct GpuScatterPass {
    bgl: w::BindGroupLayout,
    #[cfg(feature = "shader-hot")]
    pl: w::PipelineLayout,
    count_pipe: w::ComputePipeline,
    prefix_pipe: w::ComputePipeline,
    emit_pipe: w::ComputePipeline,
    uniforms_buf: w::Buffer,
    tiles_buf: w::Buffer,
    tile_meta_buf: w::Buffer,
    tiles_cap: usize,
    instances_buf: w::Buffer,
    instances_cap: u32,
    active_cap: u32,
    indirect_buf: w::Buffer,
    indirect_template: w::Buffer,
    uploaded_field: Option<([u64; 2], w::TextureView, w::TextureView)>,
    bind_group: Option<w::BindGroup>,
    bg_key: Option<([u64; 2], usize, u32)>,
    last_uniforms: Option<GpuScatterUniforms>,
    last_tiles: Vec<[i32; 4]>,
    active_tiles: u32,
    primary_n: u32,
    active: bool,
}

impl GpuScatterPass {
    fn build_pipelines(
        d: &w::Device,
        pl: &w::PipelineLayout,
        shader: &w::ShaderModule,
        cache: Option<&w::PipelineCache>,
    ) -> (w::ComputePipeline, w::ComputePipeline, w::ComputePipeline) {
        let make_pipe = |label, entry| {
            d.create_counted_compute_pipeline(&w::ComputePipelineDescriptor {
                label: Some(label),
                layout: Some(pl),
                module: shader,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache,
            })
        };
        (
            make_pipe("gpu scatter count tiles", "count_tiles"),
            make_pipe("gpu scatter prefix sum tiles", "prefix_sum_tiles"),
            make_pipe("gpu scatter emit tiles", "emit_tiles"),
        )
    }

    pub fn new(
        d: &w::Device,
        grass_blade_index_count: u32,
        initial_capacity: u32,
        shader_override: Option<&w::ShaderModule>,
        cache: Option<&w::PipelineCache>,
    ) -> Self {
        let embedded;
        let shader = match shader_override {
            Some(s) => s,
            None => {
                embedded = d.create_shader_module(w::ShaderModuleDescriptor {
                    label: Some("gpu scatter compute"),
                    source: w::ShaderSource::Wgsl(include_str!("gpu_scatter.wgsl").into()),
                });
                &embedded
            }
        };
        let bgl = d.create_bind_group_layout(&w::BindGroupLayoutDescriptor {
            label: Some("gpu scatter layout"),
            entries: &[
                w::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: w::ShaderStages::COMPUTE,
                    ty: w::BindingType::Buffer {
                        ty: w::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                w::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: w::ShaderStages::COMPUTE,
                    ty: w::BindingType::Buffer {
                        ty: w::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                w::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: w::ShaderStages::COMPUTE,
                    ty: w::BindingType::Texture {
                        sample_type: w::TextureSampleType::Float { filterable: false },
                        view_dimension: w::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                w::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: w::ShaderStages::COMPUTE,
                    ty: w::BindingType::Texture {
                        sample_type: w::TextureSampleType::Float { filterable: false },
                        view_dimension: w::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                w::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: w::ShaderStages::COMPUTE,
                    ty: w::BindingType::Buffer {
                        ty: w::BufferBindingType::Storage { read_only: false },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                w::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: w::ShaderStages::COMPUTE,
                    ty: w::BindingType::Buffer {
                        ty: w::BufferBindingType::Storage { read_only: false },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                w::BindGroupLayoutEntry {
                    binding: 6,
                    visibility: w::ShaderStages::COMPUTE,
                    ty: w::BindingType::Buffer {
                        ty: w::BufferBindingType::Storage { read_only: false },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pl = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("gpu scatter pipeline layout"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let (count_pipe, prefix_pipe, emit_pipe) = Self::build_pipelines(d, &pl, shader, cache);

        let uniforms_buf = d.create_buffer_init(&w::util::BufferInitDescriptor {
            label: Some("gpu scatter uniforms"),
            contents: bytemuck::bytes_of(&GpuScatterUniforms::zeroed()),
            usage: w::BufferUsages::UNIFORM | w::BufferUsages::COPY_DST,
        });
        let tiles_cap = 512usize;
        let tiles_buf = d.create_buffer(&w::BufferDescriptor {
            label: Some("gpu scatter visible tiles"),
            size: (tiles_cap * size_of::<[i32; 4]>()) as u64,
            usage: w::BufferUsages::STORAGE | w::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let tile_meta_buf = d.create_buffer(&w::BufferDescriptor {
            label: Some("gpu scatter tile prefix meta"),
            size: (tiles_cap * size_of::<[u32; 2]>()) as u64,
            usage: w::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let instances_cap = initial_capacity.clamp(MIN_GPU_CAPACITY, MAX_GPU_CAPACITY);
        let instances_buf = d.create_buffer(&w::BufferDescriptor {
            label: Some("gpu scatter grass instances"),
            size: u64::from(instances_cap) * size_of::<GrassInstance>() as u64,
            usage: w::BufferUsages::STORAGE | w::BufferUsages::VERTEX | w::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let init_args = DrawIndexedIndirectGpu {
            index_count: grass_blade_index_count,
            instance_count: 0,
            first_index: 0,
            base_vertex: 0,
            first_instance: 0,
            total_requested: 0,
            overflow_count: 0,
            _pad: 0,
        };
        let indirect_template = d.create_buffer_init(&w::util::BufferInitDescriptor {
            label: Some("gpu scatter indirect template"),
            contents: bytemuck::bytes_of(&init_args),
            usage: w::BufferUsages::COPY_SRC,
        });
        let indirect_buf = d.create_buffer_init(&w::util::BufferInitDescriptor {
            label: Some("gpu scatter indirect args"),
            contents: bytemuck::bytes_of(&init_args),
            usage: w::BufferUsages::STORAGE
                | w::BufferUsages::INDIRECT
                | w::BufferUsages::COPY_DST
                | w::BufferUsages::COPY_SRC,
        });

        Self {
            bgl,
            #[cfg(feature = "shader-hot")]
            pl,
            count_pipe,
            prefix_pipe,
            emit_pipe,
            uniforms_buf,
            tiles_buf,
            tile_meta_buf,
            tiles_cap,
            instances_buf,
            instances_cap,
            active_cap: instances_cap,
            indirect_buf,
            indirect_template,
            uploaded_field: None,
            bind_group: None,
            bg_key: None,
            last_uniforms: None,
            last_tiles: Vec::new(),
            active_tiles: 0,
            primary_n: 0,
            active: false,
        }
    }

    #[cfg(feature = "shader-hot")]
    pub fn rebuild_pipelines(
        &mut self,
        d: &w::Device,
        shader: &w::ShaderModule,
        cache: Option<&w::PipelineCache>,
    ) {
        let (count_pipe, prefix_pipe, emit_pipe) = Self::build_pipelines(d, &self.pl, shader, cache);
        self.count_pipe = count_pipe;
        self.prefix_pipe = prefix_pipe;
        self.emit_pipe = emit_pipe;
    }

    pub fn set_inactive(&mut self) {
        self.active = false;
        self.active_tiles = 0;
    }

    pub fn is_active(&self) -> bool {
        self.active && self.active_tiles > 0 && self.bind_group.is_some()
    }

    fn sync_field(&mut self, d: &w::Device, q: &w::Queue, field: &GpuScatterField) {
        if self
            .uploaded_field
            .as_ref()
            .is_some_and(|(dig, _, _)| *dig == field.digest)
        {
            return;
        }
        let extent = w::Extent3d {
            width: field.width,
            height: field.height,
            depth_or_array_layers: 1,
        };
        let make_tex = |label, format, bytes: &[u8]| {
            let tex = d.create_texture(&w::TextureDescriptor {
                label: Some(label),
                size: extent,
                mip_level_count: 1,
                sample_count: 1,
                dimension: w::TextureDimension::D2,
                format,
                usage: w::TextureUsages::TEXTURE_BINDING | w::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            q.write_texture(
                w::TexelCopyTextureInfo {
                    texture: &tex,
                    mip_level: 0,
                    origin: w::Origin3d::ZERO,
                    aspect: w::TextureAspect::All,
                },
                bytes,
                w::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(4 * field.width),
                    rows_per_image: Some(field.height),
                },
                extent,
            );
            tex.create_view(&Default::default())
        };
        let h_view = make_tex(
            "gpu scatter height field",
            w::TextureFormat::R32Float,
            bytemuck::cast_slice(&field.heights),
        );
        let m_view = make_tex(
            "gpu scatter mask field",
            w::TextureFormat::Rgba8Unorm,
            bytemuck::cast_slice(&field.mask),
        );
        self.uploaded_field = Some((field.digest, h_view, m_view));
        self.bg_key = None;
    }

    pub fn prepare(
        &mut self,
        d: &w::Device,
        q: &w::Queue,
        gpu_grass: &GpuGrassParams,
        eye: [f32; 3],
        frustum: &[Vec4; 6],
    ) {
        let field = &gpu_grass.field;
        if gpu_grass.density_per_m2 <= 0.0 || field.width == 0 || field.height == 0 {
            self.set_inactive();
            return;
        }
        let radius_m = gpu_grass.radius_m.max(1.0);
        let fade_m = gpu_grass.fade_m.clamp(0.0, radius_m);
        let tiles = select_visible_tiles(eye, frustum, field.rect, field.height_range, radius_m);
        if tiles.is_empty() {
            self.set_inactive();
            return;
        }

        self.sync_field(d, q, field);

        let desired_cap = gpu_grass
            .max_instances
            .clamp(MIN_GPU_CAPACITY, MAX_GPU_CAPACITY);
        self.active_cap = desired_cap;
        if desired_cap > self.instances_cap {
            self.instances_cap = desired_cap;
            self.instances_buf = d.create_buffer(&w::BufferDescriptor {
                label: Some("gpu scatter grass instances"),
                size: u64::from(self.instances_cap) * size_of::<GrassInstance>() as u64,
                usage: w::BufferUsages::STORAGE | w::BufferUsages::VERTEX | w::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            });
            self.bg_key = None;
        }

        if tiles.len() > self.tiles_cap {
            self.tiles_cap = tiles.len().next_power_of_two().min(MAX_TILES);
            self.tiles_buf = d.create_buffer(&w::BufferDescriptor {
                label: Some("gpu scatter visible tiles"),
                size: (self.tiles_cap * size_of::<[i32; 4]>()) as u64,
                usage: w::BufferUsages::STORAGE | w::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.tile_meta_buf = d.create_buffer(&w::BufferDescriptor {
                label: Some("gpu scatter tile prefix meta"),
                size: (self.tiles_cap * size_of::<[u32; 2]>()) as u64,
                usage: w::BufferUsages::STORAGE,
                mapped_at_creation: false,
            });
            self.bg_key = None;
            self.last_tiles.clear();
        }
        if self.last_tiles != tiles {
            q.write_buffer(&self.tiles_buf, 0, bytemuck::cast_slice(&tiles));
            self.last_tiles = tiles;
        }

        let (primary_n, primary_ratio) = tile_grid_params(gpu_grass.density_per_m2, 48);
        let r = field.rect;
        let uniforms = GpuScatterUniforms {
            frustum: normalize_frustum(frustum),
            cam_water: [eye[0], eye[1], eye[2], gpu_grass.water_level],
            field_rect: [
                r[0],
                r[1],
                1.0 / (r[2] - r[0]).max(1e-3),
                1.0 / (r[3] - r[1]).max(1e-3),
            ],
            field_rect_max: [
                r[2],
                r[3],
                gpu_grass.min_normal_y.clamp(0.0, 1.0),
                gpu_grass.hue_bias.clamp(-0.5, 0.5),
            ],
            grass_radii: [radius_m, fade_m, gpu_grass.scale[0], gpu_grass.scale[1]],
            grass_shape: [
                gpu_grass.height_scale[0],
                gpu_grass.height_scale[1],
                gpu_grass.clumping.clamp(0.0, 1.0),
                gpu_grass.flowers.clamp(0.0, 1.0),
            ],
            grass_dens: [primary_ratio, GPU_SCATTER_TILE_M, 0.0, 0.0],
            counts: [
                self.last_tiles.len() as u32,
                primary_n,
                self.active_cap,
                gpu_grass.seed ^ 0x5EED,
            ],
        };
        if self.last_uniforms != Some(uniforms) {
            q.write_buffer(&self.uniforms_buf, 0, bytemuck::bytes_of(&uniforms));
            self.last_uniforms = Some(uniforms);
        }

        let key = (field.digest, self.tiles_cap, self.instances_cap);
        if self.bg_key != Some(key)
            && let Some((_, h_view, m_view)) = &self.uploaded_field
        {
            self.bind_group = Some(d.create_bind_group(&w::BindGroupDescriptor {
                label: Some("gpu scatter bg"),
                layout: &self.bgl,
                entries: &[
                    w::BindGroupEntry {
                        binding: 0,
                        resource: self.uniforms_buf.as_entire_binding(),
                    },
                    w::BindGroupEntry {
                        binding: 1,
                        resource: self.tiles_buf.as_entire_binding(),
                    },
                    w::BindGroupEntry {
                        binding: 2,
                        resource: w::BindingResource::TextureView(h_view),
                    },
                    w::BindGroupEntry {
                        binding: 3,
                        resource: w::BindingResource::TextureView(m_view),
                    },
                    w::BindGroupEntry {
                        binding: 4,
                        resource: self.instances_buf.as_entire_binding(),
                    },
                    w::BindGroupEntry {
                        binding: 5,
                        resource: self.indirect_buf.as_entire_binding(),
                    },
                    w::BindGroupEntry {
                        binding: 6,
                        resource: self.tile_meta_buf.as_entire_binding(),
                    },
                ],
            }));
            self.bg_key = Some(key);
        }

        self.active_tiles = self.last_tiles.len() as u32;
        self.primary_n = primary_n;
        self.active = true;
    }

    pub fn encode(
        &self,
        enc: &mut w::CommandEncoder,
        timestamp_writes: Option<w::ComputePassTimestampWrites<'_>>,
    ) {
        if !self.is_active() {
            return;
        }
        let Some(bg) = &self.bind_group else {
            return;
        };
        let indirect_bytes = size_of::<DrawIndexedIndirectGpu>() as u64;
        enc.copy_buffer_to_buffer(&self.indirect_template, 0, &self.indirect_buf, 0, indirect_bytes);
        if self.primary_n == 0 {
            return;
        }
        // Use three explicit compute passes so every backend (including DX12) inserts an
        // explicit UAV memory barrier between `count_tiles`, `prefix_sum_tiles`, and `emit_tiles`.
        let (ts_start, ts_end) = match timestamp_writes {
            Some(ts) => (
                Some(w::ComputePassTimestampWrites {
                    query_set: ts.query_set,
                    beginning_of_pass_write_index: ts.beginning_of_pass_write_index,
                    end_of_pass_write_index: None,
                }),
                Some(w::ComputePassTimestampWrites {
                    query_set: ts.query_set,
                    beginning_of_pass_write_index: None,
                    end_of_pass_write_index: ts.end_of_pass_write_index,
                }),
            ),
            None => (None, None),
        };
        {
            let mut pass = enc.begin_compute_pass(&w::ComputePassDescriptor {
                label: Some("gpu scatter count"),
                timestamp_writes: ts_start,
            });
            pass.set_bind_group(0, bg, &[]);
            pass.set_pipeline(&self.count_pipe);
            pass.dispatch_workgroups(self.active_tiles, 1, 1);
        }
        {
            let mut pass = enc.begin_compute_pass(&w::ComputePassDescriptor {
                label: Some("gpu scatter prefix sum"),
                timestamp_writes: None,
            });
            pass.set_bind_group(0, bg, &[]);
            pass.set_pipeline(&self.prefix_pipe);
            pass.dispatch_workgroups(1, 1, 1);
        }
        {
            let mut pass = enc.begin_compute_pass(&w::ComputePassDescriptor {
                label: Some("gpu scatter emit"),
                timestamp_writes: ts_end,
            });
            pass.set_bind_group(0, bg, &[]);
            pass.set_pipeline(&self.emit_pipe);
            pass.dispatch_workgroups(self.active_tiles, 1, 1);
        }
    }

    pub fn instance_buffer(&self) -> &w::Buffer {
        &self.instances_buf
    }

    pub fn indirect_buffer(&self) -> &w::Buffer {
        &self.indirect_buf
    }

    pub fn active_tile_count(&self) -> u32 {
        self.active_tiles
    }

    /// Blocking readback of the 32-byte indirect draw + overflow diagnostics buffer (tests/tools only).
    pub fn read_indirect_args(&self, d: &w::Device, q: &w::Queue) -> anyhow::Result<DrawIndexedIndirectGpu> {
        let byte_len = size_of::<DrawIndexedIndirectGpu>() as u64;
        let staging = d.create_buffer(&w::BufferDescriptor {
            label: Some("gpu scatter indirect readback"),
            size: byte_len,
            usage: w::BufferUsages::COPY_DST | w::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = d.create_command_encoder(&w::CommandEncoderDescriptor {
            label: Some("gpu scatter indirect readback"),
        });
        enc.copy_buffer_to_buffer(&self.indirect_buf, 0, &staging, 0, byte_len);
        q.submit([enc.finish()]);
        let slice = staging.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(w::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        d.poll(w::PollType::Wait {
            submission_index: None,
            timeout: Some(std::time::Duration::from_secs(10)),
        })?;
        rx.recv_timeout(std::time::Duration::from_secs(10))??;
        let data = slice.get_mapped_range()?;
        let args = *bytemuck::from_bytes::<DrawIndexedIndirectGpu>(&data);
        drop(data);
        staging.unmap();
        Ok(args)
    }

    /// Blocking readback of emitted `GrassInstance` records (diagnostics & GPU tests only).
    pub fn read_instances(&self, d: &w::Device, q: &w::Queue) -> anyhow::Result<Vec<GrassInstance>> {
        let args = self.read_indirect_args(d, q)?;
        let count = args.instance_count.min(self.active_cap).min(self.instances_cap);
        if count == 0 {
            return Ok(Vec::new());
        }
        let byte_len = u64::from(count) * size_of::<GrassInstance>() as u64;
        let staging = d.create_buffer(&w::BufferDescriptor {
            label: Some("gpu scatter instances readback"),
            size: byte_len,
            usage: w::BufferUsages::COPY_DST | w::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = d.create_command_encoder(&w::CommandEncoderDescriptor {
            label: Some("gpu scatter instances readback"),
        });
        enc.copy_buffer_to_buffer(&self.instances_buf, 0, &staging, 0, byte_len);
        q.submit([enc.finish()]);
        let slice = staging.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(w::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        d.poll(w::PollType::Wait {
            submission_index: None,
            timeout: Some(std::time::Duration::from_secs(10)),
        })?;
        rx.recv_timeout(std::time::Duration::from_secs(10))??;
        let data = slice.get_mapped_range()?;
        let out = bytemuck::cast_slice::<u8, GrassInstance>(&data).to_vec();
        drop(data);
        staging.unmap();
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};
    use wgpu::naga;

    /// Pure-CPU deterministic evaluation of a single tile's world-anchored grass cells matching
    /// `gpu_scatter.wgsl` integer hashing (used to verify world anchoring across camera paths).
    fn eval_tile_world_anchored(
        tx: i32,
        tz: i32,
        n: u32,
        base_seed: u32,
        eye: [f32; 3],
        fade_m: f32,
        radius_m: f32,
        ratio: f32,
    ) -> BTreeMap<(u32, u32), [u32; 4]> {
        let mut out = BTreeMap::new();
        let cell_m = GPU_SCATTER_TILE_M / n as f32;
        for lz in 0..n {
            for lx in 0..n {
                let ci_x = tx * n as i32 + lx as i32;
                let ci_z = tz * n as i32 + lz as i32;
                let stagger = if (ci_z & 1) != 0 { 0.5 } else { 0.0 };
                let jx = (u24_to_unit(cell_hash_u32(tx, tz, lx, lz, base_seed, 0x1357)) - 0.5) * 1.35;
                let jz = (u24_to_unit(cell_hash_u32(tx, tz, lx, lz, base_seed, 0x2468)) - 0.5) * 1.35;
                let x = (ci_x as f32 + stagger + 0.5 + jx) * cell_m;
                let z = (ci_z as f32 + 0.5 + jz) * cell_m;
                let d = (x - eye[0]).hypot(z - eye[2]);
                let lod = distance_lod_keep_cpu(d, fade_m, radius_m);
                if lod <= 0.0 {
                    continue;
                }
                if lod < 1.0 && u24_to_unit(cell_hash_u32(tx, tz, lx, lz, base_seed, 0x4C0D)) > lod {
                    continue;
                }
                if u24_to_unit(cell_hash_u32(tx, tz, lx, lz, base_seed, 0x468A)) > ratio {
                    continue;
                }
                let yaw = cell_hash_u32(tx, tz, lx, lz, base_seed, 0x8ACE);
                let hue = cell_hash_u32(tx, tz, lx, lz, base_seed, 0x9BDF);
                out.insert((lx, lz), [x.to_bits(), z.to_bits(), yaw, hue]);
            }
        }
        out
    }

    #[test]
    fn gpu_scatter_wgsl_validates_with_naga_and_stays_inside_default_limits() {
        let src = include_str!("gpu_scatter.wgsl");
        // Verify no float-dependent hash helpers and zero non-deterministic atomic appends remain.
        assert!(!src.contains("sin("), "gpu_scatter.wgsl must not use trig/float hashing");
        assert!(!src.contains("atomicAdd"), "gpu_scatter.wgsl must not use atomicAdd (use deterministic prefix sum)");
        assert!(!src.contains("atomicMin"), "gpu_scatter.wgsl must not use atomicMin (use deterministic prefix sum)");
        assert!(!src.contains("atomic<"), "gpu_scatter.wgsl must be atomic-free for deterministic slot order");
        let module = naga::front::wgsl::parse_str(src)
            .unwrap_or_else(|e| panic!("gpu_scatter.wgsl parse error:\n{}", e.emit_to_string(src)));
        let info = naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap_or_else(|e| panic!("gpu_scatter.wgsl validation error:\n{}", e.emit_to_string(src)));

        for entry in ["count_tiles", "prefix_sum_tiles", "emit_tiles"] {
            assert!(
                module.entry_points.iter().any(|ep| ep.name == entry),
                "missing compute entry point `{entry}`"
            );
        }

        let lim = wgpu::Limits::default();
        for (ep_idx, ep) in module.entry_points.iter().enumerate() {
            let fi = info.get_entry_point(ep_idx);
            let (mut sampled, mut storage_tex, mut samplers, mut uniforms, mut storage_buf) =
                (0u32, 0u32, 0u32, 0u32, 0u32);
            let mut groups = BTreeSet::new();
            for (h, g) in module.global_variables.iter() {
                let Some(rb) = &g.binding else { continue };
                if fi[h].is_empty() {
                    continue;
                }
                groups.insert(rb.group);
                match (&module.types[g.ty].inner, g.space) {
                    (naga::TypeInner::Image { class: naga::ImageClass::Storage { .. }, .. }, _) => storage_tex += 1,
                    (naga::TypeInner::Image { .. }, _) => sampled += 1,
                    (naga::TypeInner::Sampler { .. }, _) => samplers += 1,
                    (_, naga::AddressSpace::Uniform) => uniforms += 1,
                    (_, naga::AddressSpace::Storage { .. }) => storage_buf += 1,
                    _ => {}
                }
            }
            assert!(groups.len() as u32 <= lim.max_bind_groups, "{}: bind groups", ep.name);
            assert!(sampled <= lim.max_sampled_textures_per_shader_stage, "{}: sampled tex", ep.name);
            assert!(storage_tex <= lim.max_storage_textures_per_shader_stage, "{}: storage tex", ep.name);
            assert_eq!(samplers, 0, "{}: expected 0 samplers (textureLoad manual bilinear)", ep.name);
            assert!(uniforms <= lim.max_uniform_buffers_per_shader_stage, "{}: uniforms", ep.name);
            assert!(storage_buf <= lim.max_storage_buffers_per_shader_stage, "{}: storage buf", ep.name);
        }
    }

    #[test]
    fn visible_tile_selection_is_integer_deterministic_and_frustum_culled() {
        let view = glam::Mat4::look_at_rh(Vec3::new(0.0, 10.0, 40.0), Vec3::new(0.0, 5.0, 0.0), Vec3::Y);
        let proj = glam::Mat4::perspective_rh(32.0f32.to_radians(), 16.0 / 9.0, 0.2, 500.0);
        let planes = super::super::terrain_chunks::frustum_planes(proj * view);
        let rect = [-76.0, -76.0, 76.0, 76.0];
        let a = select_visible_tiles([0.0, 10.0, 40.0], &planes, rect, [0.0, 20.0], 110.0);
        let b = select_visible_tiles([0.0, 10.0, 40.0], &planes, rect, [0.0, 20.0], 110.0);
        assert_eq!(a, b);
        assert!(!a.is_empty() && a.len() < 300, "unexpected tile count: {}", a.len());
        // Tiles behind camera (+Z > 48) must be culled.
        assert!(a.iter().all(|t| (t[1] as f32) * GPU_SCATTER_TILE_M <= 48.0));
    }

    #[test]
    fn two_camera_paths_produce_identical_world_anchored_instances_in_overlapping_tiles() {
        let proj = glam::Mat4::perspective_rh(40.0f32.to_radians(), 16.0 / 9.0, 0.2, 500.0);
        let rect = [-76.0, -76.0, 76.0, 76.0];
        let (n, ratio) = tile_grid_params(12.0, 48);
        let base_seed = 42u32 ^ 0x5EED;

        // Camera path A sweeps west -> east looking north across the central valley.
        let path_a = [
            (Vec3::new(-18.0, 8.0, 28.0), Vec3::new(-8.0, 2.0, -10.0)),
            (Vec3::new(-6.0, 8.0, 26.0), Vec3::new(0.0, 2.0, -12.0)),
            (Vec3::new(8.0, 8.0, 24.0), Vec3::new(6.0, 2.0, -14.0)),
        ];
        // Camera path B approaches from south-east -> north-west across the same central tiles.
        let path_b = [
            (Vec3::new(16.0, 10.0, 22.0), Vec3::new(-6.0, 2.0, -8.0)),
            (Vec3::new(4.0, 9.0, 18.0), Vec3::new(-4.0, 2.0, -12.0)),
            (Vec3::new(-10.0, 8.0, 14.0), Vec3::new(4.0, 2.0, -10.0)),
        ];

        // Evaluate overlapping near tiles (within fade_m = 60 m of both paths) and assert exact
        // bit-identical per-cell instances regardless of camera path or tile list ordering.
        let tiles_from = |path: &[(Vec3, Vec3)]| -> BTreeSet<(i32, i32)> {
            let mut set = BTreeSet::new();
            for &(eye, target) in path {
                let planes = super::super::terrain_chunks::frustum_planes(
                    proj * glam::Mat4::look_at_rh(eye, target, Vec3::Y),
                );
                for t in select_visible_tiles(eye.to_array(), &planes, rect, [0.0, 20.0], 110.0) {
                    // Near-zone tiles guaranteed within fade_m for both paths.
                    let cx = (t[0] as f32 + 0.5) * GPU_SCATTER_TILE_M;
                    let cz = (t[1] as f32 + 0.5) * GPU_SCATTER_TILE_M;
                    if (cx - eye.x).hypot(cz - eye.z) < 35.0 {
                        set.insert((t[0], t[1]));
                    }
                }
            }
            set
        };

        let overlap: Vec<(i32, i32)> = tiles_from(&path_a)
            .intersection(&tiles_from(&path_b))
            .copied()
            .collect();
        assert!(
            overlap.len() >= 4,
            "expected substantial tile overlap between paths, got {}",
            overlap.len()
        );

        for (tx, tz) in overlap {
            let inst_a = eval_tile_world_anchored(tx, tz, n, base_seed, path_a[1].0.to_array(), 60.0, 110.0, ratio);
            let inst_b = eval_tile_world_anchored(tx, tz, n, base_seed, path_b[1].0.to_array(), 60.0, 110.0, ratio);
            assert!(!inst_a.is_empty(), "tile ({tx},{tz}) should emit grass");
            assert_eq!(
                inst_a, inst_b,
                "overlapping tile ({tx},{tz}) must produce bit-identical instances across camera paths"
            );
        }

        // Also verify monotonic fade-zone stability: moving closer strictly adds blades without
        // moving or mutating any existing blade.
        let far_eye = [0.0, 10.0, 85.0];
        let near_eye = [0.0, 10.0, 62.0];
        let inst_far = eval_tile_world_anchored(0, 0, n, base_seed, far_eye, 45.0, 110.0, ratio);
        let inst_near = eval_tile_world_anchored(0, 0, n, base_seed, near_eye, 45.0, 110.0, ratio);
        assert!(inst_near.len() >= inst_far.len());
        for (cell, bits) in &inst_far {
            assert_eq!(
                inst_near.get(cell),
                Some(bits),
                "blade at {cell:?} jumped or vanished when camera moved closer"
            );
        }
    }

    #[test]
    fn distance_lod_falloff_matches_cpu_curve_and_culls_far_aerial() {
        let fade_m = 45.0;
        let radius_m = 110.0;
        assert_eq!(distance_lod_keep_cpu(0.0, fade_m, radius_m), 1.0);
        assert_eq!(distance_lod_keep_cpu(45.0, fade_m, radius_m), 1.0);
        let mid = distance_lod_keep_cpu(77.5, fade_m, radius_m);
        assert!((mid - 0.5f32.powf(1.65)).abs() < 1e-4, "mid falloff {mid}");
        assert!(distance_lod_keep_cpu(95.0, fade_m, radius_m) < mid);
        assert_eq!(distance_lod_keep_cpu(110.0, fade_m, radius_m), 0.0);
        // `aerial_three_quarter` eye [182, 128, 82] looking at valley [0..50]: distance > 140 m -> 0.
        let aerial_d = (182.0f32 - 30.0).hypot(82.0 - 0.0);
        assert_eq!(distance_lod_keep_cpu(aerial_d, fade_m, radius_m), 0.0);
    }

    #[test]
    fn tile_grid_params_preserve_nominal_density() {
        let (n, ratio) = tile_grid_params(12.0, 48);
        let eff = (n * n) as f32 / (GPU_SCATTER_TILE_M * GPU_SCATTER_TILE_M) * ratio;
        assert!((eff - 12.0).abs() < 1e-3, "effective density {eff}");
        assert_eq!(tile_grid_params(0.0, 48), (0, 0.0));
    }

    #[test]
    fn deterministic_prefix_sum_allocation_and_overflow_truncation() {
        // Mirror the 3-stage prefix-sum shader (`count_tiles` -> `prefix_sum_tiles` -> `emit_tiles`):
        // tiles are ordered nearest-first, slots are assigned in exact `(tile_idx, local_idx)` order,
        // and overflow drops only the farthest tail deterministically while recording `overflow_count`.
        let tile_cells: Vec<Vec<u32>> = vec![
            vec![1, 0, 1, 1, 0, 1], // tile 0 (nearest): 4 survivors
            vec![0, 0, 0, 0, 0, 0], // tile 1 (empty): 0 survivors
            vec![1, 1, 0, 1, 1, 1], // tile 2: 5 survivors
            vec![1, 1, 1, 1, 0, 0], // tile 3 (farthest): 4 survivors
        ];
        let tile_counts: Vec<u32> = tile_cells.iter().map(|c| c.iter().sum()).collect();
        let mut tile_offsets = vec![0u32; tile_counts.len()];
        let mut running = 0u32;
        for (t, &c) in tile_counts.iter().enumerate() {
            tile_offsets[t] = running;
            running += c;
        }
        assert_eq!(running, 13);
        assert_eq!(tile_offsets, vec![0, 4, 4, 9]);

        let cap = 10u32;
        let instance_count = running.min(cap);
        let overflow_count = running.saturating_sub(cap);
        assert_eq!(instance_count, 10);
        assert_eq!(overflow_count, 3);

        let mut emitted = vec![(0usize, 0usize); instance_count as usize];
        for (t, cells) in tile_cells.iter().enumerate() {
            let mut slot = tile_offsets[t];
            for (local_idx, &alive) in cells.iter().enumerate() {
                if alive != 0 {
                    if slot < cap {
                        emitted[slot as usize] = (t, local_idx);
                    }
                    slot += 1;
                }
            }
        }
        assert_eq!(
            emitted,
            vec![
                (0, 0),
                (0, 2),
                (0, 3),
                (0, 5),
                (2, 0),
                (2, 1),
                (2, 3),
                (2, 4),
                (2, 5),
                (3, 0),
            ],
            "emitted buffer must follow canonical nearest-tile-first (tile_idx, local_idx) order"
        );
    }

    #[test]
    fn slope_ny_16bit_min_reduction_rejects_sharp_ridge_crest() {
        // Two steep opposite ridge faces (40 deg each -> cos(40 deg) = 0.7660):
        // encoding scalar `n_y` in 16-bit `(r, g)` and taking min across the 2x2 footprint never
        // cancels opposite horizontal normals into a false flat crest.
        let encode = |ny: f32| -> [u8; 2] {
            let v = (ny.clamp(0.0, 1.0) * 65535.0).floor() as u16;
            [(v >> 8) as u8, (v & 0xFF) as u8]
        };
        let decode = |rg: [u8; 2]| -> f32 {
            let hi = u32::from(rg[0]);
            let lo = u32::from(rg[1]);
            ((hi << 8) | lo) as f32 / 65535.0
        };
        let steep_ny = 40.0f32.to_radians().cos(); // 0.76604
        let c_west = encode(steep_ny);
        let c_east = encode(steep_ny);
        let min_ny = decode(c_west).min(decode(c_east));
        let limit_34 = 34.0f32.to_radians().cos(); // 0.82904
        assert!(
            min_ny < limit_34 && (min_ny - steep_ny).abs() < 2e-5,
            "ridge crest must stay below 34 deg slope threshold: min_ny={min_ny}, limit={limit_34}"
        );
    }
}
