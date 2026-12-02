//! Irradiance probe cascades (P-3 / P-3b, ADR-021, docs/08 §8.3h): diffuse indirect light without
//! hardware ray tracing.
//!
//! * **Cascades**: up to [`GI_MAX_CASCADES`] camera-centred probe grids on the world lattice
//!   `cell × spacing` (default 1 m / 4 m / 16 m). Probes are stored toroidally (texel = cell mod
//!   dims), so when the camera crosses a cell only the newly exposed slab is traced.
//! * **Voxel scene** per cascade (box = probe box + margin, voxel = spacing / `voxels_per_probe`,
//!   re-rasterised when the box snaps to a new 4-cell position or the scene changes): opaque
//!   models and boxes along x, y, z (albedo, normal, foliage, emission), terrain from above
//!   through its own shading path into a height/albedo map. Integer accumulators: deterministic.
//! * **Trace** (compute, `gi_bake.wgsl`): per listed probe a spherical-Fibonacci ray set through
//!   the voxel cascades; stored terms are (a) L1 sky visibility, relit by the current sky at
//!   lookup, and (b + c) L1 non-sky radiance: sun bounce with shadow-cascade / voxel visibility,
//!   emissive voxels (lit windows), point lights with a voxel shadow ray, and the previous bounce.
//!   (b + c) are re-traced when the sun moves past `sun_rebake_deg`, lights or the scene change;
//!   (a) never needs a re-trace for a sky change. Probes inside geometry relocate along the
//!   freest ray direction; `gi_combine.wgsl` fills any probe still invalid or unbaked from its
//!   valid neighbours, so the hardware trilinear lookup never reads black.
//! * **Lookup**: four RGBA16F 3D textures per cascade, hardware trilinear with normal and view
//!   bias, resolved at half resolution inside the GTAO pass and upsampled in the material
//!   shaders with the AO pass's depth-aware weights: ambient = sky SH9 × visibility + bounce.
use super::*;
use glam::{IVec3, Mat4, Vec3, Vec4};
use std::collections::VecDeque;
use std::hash::{Hash, Hasher};

pub const GI_MAX_CASCADES: usize = 3;
pub const GI_CAMERA_SLOTS: usize = GI_MAX_CASCADES * 3;
pub const GI_MAX_RAYS: u32 = 256;
/// Probes per axis per cascade.
pub const GI_MAX_DIM: u32 = 64;
/// Voxels per cascade (the shared accumulator takes 24 bytes per voxel).
pub const GI_MAX_VOXELS: u64 = 1 << 22;
const PROBE_FORMAT: Format = Format::Rgba16Float;
/// Probes per frame while `GiPass::converge` is set (offline captures).
const CONVERGE_BUDGET: u32 = 4096;
/// The voxel box moves in steps of this many probe cells.
const VOXEL_SNAP: i32 = 4;
/// Probe cells of voxel margin below/around the probe box (`[snap - MARGIN, snap + dims + MARGIN + SNAP)`).
const VOXEL_MARGIN: i32 = 4;

/// One camera-centred cascade: probe spacing and probes per axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GiCascade {
    pub spacing_m: f32,
    pub dims: [u32; 3],
}

/// Irradiance probe settings (`Renderer::set_gi`). Off by default; with `enabled == false` the
/// renderer allocates nothing and shading is bit-for-bit unchanged.
#[derive(Clone, Debug, PartialEq)]
pub struct GiSettings {
    pub enabled: bool,
    /// Finest first; empty = [`GiSettings::default_cascades`].
    pub cascades: Vec<GiCascade>,
    /// Rays per probe (multiple of 32, 64..=256).
    pub rays_per_probe: u32,
    /// Full sweeps after a reset (sweep k adds the k-th bounce).
    pub bounces: u32,
    /// Probes traced per frame (amortised update).
    pub probes_per_frame: u32,
    /// Voxel size = spacing / this.
    pub voxels_per_probe: u32,
    /// Longest probe ray; misses count as open sky.
    pub max_ray_m: f32,
    /// Lookup bias along the normal / toward the viewer, in units of the cascade spacing.
    pub normal_bias: f32,
    pub view_bias: f32,
    pub intensity: f32,
    /// Foliage voxels stop a ray with probability 1 - exp(-density × voxel size).
    pub foliage_density_per_m: f32,
    /// Re-trace the bounce terms once the sun has moved this far (degrees).
    pub sun_rebake_deg: f32,
    /// Sky specular scaled toward the probes' sky visibility (0..1).
    pub specular_occlusion: f32,
    /// Emissive voxels (lit windows, glowing props) light the bake.
    pub emissive: bool,
    /// Scene point lights (lanterns) light the bake, with a voxel shadow ray.
    pub point_lights: bool,
    /// Cascade edge fade in probe cells.
    pub fade_cells: f32,
}

impl Default for GiSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            cascades: Vec::new(),
            rays_per_probe: 128,
            bounces: 3,
            probes_per_frame: 32,
            voxels_per_probe: 3,
            max_ray_m: 64.0,
            normal_bias: 0.3,
            view_bias: 0.3,
            intensity: 1.0,
            foliage_density_per_m: 0.25,
            sun_rebake_deg: 2.0,
            specular_occlusion: 1.0,
            emissive: true,
            point_lights: true,
            fade_cells: 2.0,
        }
    }
}

impl GiSettings {
    pub fn default_cascades() -> Vec<GiCascade> {
        vec![
            GiCascade {
                spacing_m: 1.0,
                dims: [32, 32, 32],
            },
            GiCascade {
                spacing_m: 4.0,
                dims: [32, 32, 32],
            },
            GiCascade {
                spacing_m: 16.0,
                dims: [32, 16, 32],
            },
        ]
    }
    pub fn active(&self) -> bool {
        self.enabled
    }
    /// The cascades actually used (defaults, caps and validity applied).
    pub fn resolved_cascades(&self) -> Vec<GiCascade> {
        let src = if self.cascades.is_empty() {
            Self::default_cascades()
        } else {
            self.cascades.clone()
        };
        src.into_iter()
            .take(GI_MAX_CASCADES)
            .filter(|c| c.spacing_m.is_finite() && c.spacing_m > 0.0)
            .map(|c| GiCascade {
                spacing_m: c.spacing_m,
                dims: c.dims.map(|d| d.clamp(4, GI_MAX_DIM)),
            })
            .collect()
    }
    fn rays(&self) -> u32 {
        (self.rays_per_probe.clamp(64, GI_MAX_RAYS) / 32) * 32
    }
    fn layout_hash(&self, h: &mut impl Hasher) {
        for c in self.resolved_cascades() {
            c.spacing_m.to_bits().hash(h);
            c.dims.hash(h);
        }
        self.voxels_per_probe.hash(h);
    }
    fn trace_hash(&self, h: &mut impl Hasher) {
        self.rays().hash(h);
        self.bounces.hash(h);
        [self.emissive, self.point_lights].hash(h);
        for x in [self.max_ray_m, self.foliage_density_per_m] {
            x.to_bits().hash(h);
        }
    }
}

// ---- CPU cascade bookkeeping (unit tested) -------------------------------------------------

/// Minimum-corner world cell of a cascade centred on `cam`.
pub fn cascade_origin(cam: Vec3, spacing: f32, dims: [u32; 3]) -> IVec3 {
    (cam / spacing).floor().as_ivec3() - IVec3::from_array(dims.map(|d| d as i32)) / 2
}

/// Toroidal texel of a world cell.
pub fn texel_of(cell: IVec3, dims: IVec3) -> IVec3 {
    cell.rem_euclid(dims)
}

/// World cell stored in `texel` for a box starting at `origin`.
pub fn cell_of(texel: IVec3, origin: IVec3, dims: IVec3) -> IVec3 {
    origin + (texel - origin).rem_euclid(dims)
}

/// Cells of the box at `new` that were not in the box at `old` (all of it when `old` is None), in
/// z, y, x order.
pub fn exposed_cells(old: Option<IVec3>, new: IVec3, dims: IVec3) -> Vec<IVec3> {
    let mut out = Vec::new();
    for z in 0..dims.z {
        for y in 0..dims.y {
            for x in 0..dims.x {
                let c = new + IVec3::new(x, y, z);
                let inside_old = old
                    .is_some_and(|o| (c - o).cmpge(IVec3::ZERO).all() && (c - o).cmplt(dims).all());
                if !inside_old {
                    out.push(c);
                }
            }
        }
    }
    out
}

/// The voxel box of a cascade: probe cells `[snap - M, snap + dims + M + SNAP)` with the origin
/// snapped down to multiples of [`VOXEL_SNAP`] cells.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VoxelBox {
    pub min: [f32; 3],
    pub voxel_m: f32,
    pub dims: [u32; 3],
    /// Snapped probe-cell origin the box was built for.
    pub snap: [i32; 3],
}

pub fn voxel_box(origin: IVec3, c: &GiCascade, voxels_per_probe: u32) -> VoxelBox {
    let snap = origin.div_euclid(IVec3::splat(VOXEL_SNAP)) * VOXEL_SNAP;
    let vpp = voxels_per_probe.clamp(1, 8);
    let mut voxel = c.spacing_m / vpp as f32;
    let cells =
        IVec3::from_array(c.dims.map(|d| d as i32)) + IVec3::splat(2 * VOXEL_MARGIN + VOXEL_SNAP);
    let size = cells.as_vec3() * c.spacing_m;
    let mut dims = (size / voxel).ceil().as_uvec3();
    while dims.x as u64 * dims.y as u64 * dims.z as u64 > GI_MAX_VOXELS {
        voxel *= 1.05;
        dims = (size / voxel).ceil().as_uvec3();
    }
    let min = (snap - IVec3::splat(VOXEL_MARGIN)).as_vec3() * c.spacing_m;
    VoxelBox {
        min: min.to_array(),
        voxel_m: voxel,
        dims: dims.to_array(),
        snap: snap.to_array(),
    }
}

// ---- CPU references of the shader maths (unit tests) ---------------------------------------

/// Ray `i` of `n` (spherical Fibonacci), as `gi_fib_dir` in gi_bake.wgsl.
pub fn fib_dir(i: u32, n: u32) -> [f32; 3] {
    let y = 1.0 - (2.0 * i as f32 + 1.0) / n as f32;
    let r = (1.0 - y * y).max(0.0).sqrt();
    let phi = i as f32 * 2.399_963_2;
    [phi.cos() * r, y, phi.sin() * r]
}

/// L1 projection stored by the bake: per channel `c` with irradiance / π = `c · (1, n)`.
#[cfg_attr(not(test), allow(dead_code))]
pub fn project_l1(radiance: impl Fn([f32; 3]) -> [f32; 3], rays: u32) -> [[f32; 4]; 3] {
    let mut acc = [[0.0f32; 4]; 3];
    for i in 0..rays {
        let d = fib_dir(i, rays);
        let l = radiance(d);
        for c in 0..3 {
            acc[c][0] += l[c];
            for k in 0..3 {
                acc[c][k + 1] += 2.0 * d[k] * l[c];
            }
        }
    }
    acc.map(|c| c.map(|v| v / rays as f32))
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn eval_l1(c: &[[f32; 4]; 3], n: [f32; 3]) -> [f32; 3] {
    c.map(|v| (v[0] + v[1] * n[0] + v[2] * n[1] + v[3] * n[2]).max(0.0))
}

// ---- GPU records ------------------------------------------------------------------------------

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
struct CascadeGpu {
    origin: [f32; 4],
    dims: [f32; 4],
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
struct GiGpu {
    counts: [u32; 4],
    bias: [f32; 4],
    cascades: [CascadeGpu; GI_MAX_CASCADES],
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
struct VoxCascadeGpu {
    min: [f32; 4],
    size: [f32; 4],
    dims: [u32; 4],
    map: [u32; 4],
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
struct BakeGpu {
    vox: [VoxCascadeGpu; GI_MAX_CASCADES],
    counts: [u32; 4],
    params: [f32; 4],
    probes: [u32; 4],
    bases: [u32; 4],
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
struct VoxelGpu {
    box_min: [f32; 4],
    dims: [u32; 4],
    height: [f32; 4],
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
struct CombineGpu {
    dims: [i32; 4],
    origin: [i32; 4],
}

/// Voxel bake entries 20-22 (`gi_voxel.wgsl`), fragment stage.
pub(crate) fn voxel_entries() -> Vec<w::BindGroupLayoutEntry> {
    let buffer = |binding, ty| w::BindGroupLayoutEntry {
        binding,
        visibility: w::ShaderStages::FRAGMENT,
        ty: w::BindingType::Buffer {
            ty,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    };
    vec![
        buffer(20, w::BufferBindingType::Storage { read_only: false }),
        buffer(21, w::BufferBindingType::Uniform),
        buffer(22, w::BufferBindingType::Storage { read_only: false }),
    ]
}

pub(crate) fn voxel_group_entries(r: [w::BindingResource<'_>; 3]) -> [w::BindGroupEntry<'_>; 3] {
    let [a, b, c] = r;
    [
        w::BindGroupEntry {
            binding: 20,
            resource: a,
        },
        w::BindGroupEntry {
            binding: 21,
            resource: b,
        },
        w::BindGroupEntry {
            binding: 22,
            resource: c,
        },
    ]
}

/// Lighting-group entry 11 (half-res GI resolve sampled by the material shaders).
pub(crate) fn light_entries(
    entry: impl Fn(u32, w::BindingType) -> w::BindGroupLayoutEntry,
) -> [w::BindGroupLayoutEntry; 1] {
    [entry(
        11,
        w::BindingType::Texture {
            sample_type: w::TextureSampleType::Float { filterable: true },
            view_dimension: w::TextureViewDimension::D2,
            multisampled: false,
        },
    )]
}

/// What the bake reports (`Renderer::gi_stats`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GiStats {
    pub cascades: Vec<GiCascade>,
    pub probes: usize,
    pub voxel_boxes: Vec<VoxelBox>,
    /// GPU memory held by the probes and the voxel scene (bytes).
    pub gpu_bytes: u64,
    /// Completed sweeps since the last reset, per cascade.
    pub sweeps: Vec<u32>,
    pub converged: bool,
    pub voxelizations: u64,
    pub probes_traced: u64,
    /// Probes marked inside geometry at the last readback (`None` until read).
    pub dirty_probes: usize,
    pub voxel_shapes: usize,
}

struct CascadeState {
    c: GiCascade,
    dims: IVec3,
    base: u32,
    origin: Option<IVec3>,
    vbox: Option<VoxelBox>,
    voxel_base: u32,
    column_base: u32,
    /// Cells exposed by scrolling (or a reset), traced before the sweep continues.
    dirty: VecDeque<IVec3>,
    /// Texels whose GPU state must be cleared this frame.
    reset: Vec<u32>,
    cursor: u32,
    sweeps: u32,
    revoxelize: bool,
    textures: [w::Texture; 4],
    combine_uniform: w::Buffer,
    combine_group: Option<w::BindGroup>,
    reset_buffer: w::Buffer,
    voxel_uniform: w::Buffer,
    resolve_uniform: w::Buffer,
}

impl CascadeState {
    fn count(&self) -> u32 {
        (self.dims.x * self.dims.y * self.dims.z) as u32
    }
}

struct Resources {
    cascades: Vec<CascadeState>,
    probes: u32,
    accum: w::Buffer,
    packed: w::Buffer,
    map: w::Buffer,
    probe_state: w::Buffer,
    list: w::Buffer,
    trace_group: w::BindGroup,
    lookup_trace: w::BindGroup,
    lookup_ao: w::BindGroup,
    lookup_views: Vec<w::TextureView>,
    lookup_vbao: std::sync::OnceLock<w::BindGroup>,
    resolve_group_layout: w::BindGroupLayout,
}

/// Inputs of one frame's GI work.
pub(crate) struct GiFrame<'a> {
    pub scene: &'a Scene,
    pub instances: Option<&'a Instances>,
    pub models: &'a models::Models,
    pub outdoor: &'a outdoor::OutdoorPass,
    pub outdoor_scene: Option<&'a Arc<OutdoorScene>>,
    /// Camera position the cascades centre on.
    pub eye: Vec3,
    /// Direction toward the sun and a hash of the lights the trace uses besides it.
    pub sun_dir: Vec3,
    pub light_key: u64,
    /// GI this frame (false: Map mode, no sun environment, or the ablation bit).
    pub sample: bool,
}

pub(crate) struct GiPass {
    settings: GiSettings,
    trace_pipe: w::ComputePipeline,
    trace_layout: w::BindGroupLayout,
    lookup_layout: w::BindGroupLayout,
    gtao_layout: w::BindGroupLayout,
    resolve_pipe: w::ComputePipeline,
    resolve_layout: w::BindGroupLayout,
    combine_pipe: w::ComputePipeline,
    reset_pipe: w::ComputePipeline,
    combine_layout: w::BindGroupLayout,
    box_pipe: w::RenderPipeline,
    box_cameras: [w::BindGroup; GI_CAMERA_SLOTS],
    #[cfg(feature = "shader-hot")]
    box_camera_layout: w::BindGroupLayout,
    target: w::TextureView,
    trace_lighting: w::BindGroup,
    bake_uniform: w::Buffer,
    gi_uniform: w::Buffer,
    sampler: w::Sampler,
    placeholder_ao: w::BindGroup,
    placeholder: w::TextureView,
    placeholder_vbao: std::sync::OnceLock<w::BindGroup>,
    res: Option<Resources>,
    layout_key: Option<u64>,
    geometry_key: Option<u64>,
    light_key: Option<u64>,
    baked_sun: Option<Vec3>,
    has_data: bool,
    /// A complete sweep exists since the last reset: hits may read the previous bounce.
    seeded: bool,
    last_gpu: Option<GiGpu>,
    /// Offline captures: large budget, and a full reset before converging.
    pub converge: bool,
    force_reset: bool,
    /// Profiling: restart the sweeps as soon as they finish (amortised bake cost).
    pub continuous: bool,
    stats: GiStats,
}

fn uniform_buffer(d: &w::Device, size: usize, label: &str) -> w::Buffer {
    d.create_buffer(&w::BufferDescriptor {
        label: Some(label),
        size: size as u64,
        usage: w::BufferUsages::UNIFORM | w::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn storage(d: &w::Device, size: u64, extra: w::BufferUsages, label: &str) -> w::Buffer {
    d.create_buffer(&w::BufferDescriptor {
        label: Some(label),
        size: size.max(16),
        usage: w::BufferUsages::STORAGE | extra,
        mapped_at_creation: false,
    })
}

fn compute_entry(binding: u32, ty: w::BindingType) -> w::BindGroupLayoutEntry {
    w::BindGroupLayoutEntry {
        binding,
        visibility: w::ShaderStages::COMPUTE,
        ty,
        count: None,
    }
}

fn buffer_ty(ty: w::BufferBindingType) -> w::BindingType {
    w::BindingType::Buffer {
        ty,
        has_dynamic_offset: false,
        min_binding_size: None,
    }
}

fn probe_texture(d: &w::Device, dims: [u32; 3], label: &str) -> w::Texture {
    d.create_texture(&w::TextureDescriptor {
        label: Some(label),
        size: w::Extent3d {
            width: dims[0],
            height: dims[1],
            depth_or_array_layers: dims[2],
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: w::TextureDimension::D3,
        format: PROBE_FORMAT,
        usage: Usage::TEXTURE_BINDING | Usage::STORAGE_BINDING,
        view_formats: &[],
    })
}

/// Orthographic camera looking along `axis` (0 = x, 1 = y, 2 = z) mapping the voxel box onto a
/// viewport of the other two voxel counts.
fn axis_camera(b: &VoxelBox, axis: usize) -> (Mat4, [u32; 2]) {
    let size = [0, 1, 2].map(|k| b.dims[k] as f32 * b.voxel_m);
    let (u, v) = match axis {
        0 => (2, 1),
        1 => (0, 2),
        _ => (0, 1),
    };
    let unit = |i: usize| [Vec4::X, Vec4::Y, Vec4::Z][i];
    let rows = [
        unit(u) * (2.0 / size[u]) + Vec4::W * (-2.0 * b.min[u] / size[u] - 1.0),
        unit(v) * (2.0 / size[v]) + Vec4::W * (-2.0 * b.min[v] / size[v] - 1.0),
        unit(axis) * (1.0 / size[axis]) + Vec4::W * (-b.min[axis] / size[axis]),
        Vec4::W,
    ];
    (
        Mat4::from_cols(rows[0], rows[1], rows[2], rows[3]).transpose(),
        [b.dims[u], b.dims[v]],
    )
}

fn shape_box(s: &Shape) -> (Vec3, Vec3) {
    let m = s.placement.model;
    let lo = Vec3::from(s.min);
    let hi = Vec3::from(s.max);
    let mut a = Vec3::splat(f32::INFINITY);
    let mut b = Vec3::splat(f32::NEG_INFINITY);
    for x in [lo.x, hi.x] {
        for y in [lo.y, hi.y] {
            for z in [lo.z, hi.z] {
                let p = m.transform_point3(Vec3::new(x, y, z));
                a = a.min(p);
                b = b.max(p);
            }
        }
    }
    (a, b)
}

/// Voxelisation pipeline: the caller's vertex stage, no depth, no culling, single sample.
pub(crate) fn voxel_pipeline(
    d: &w::Device,
    layout: &w::PipelineLayout,
    module: &w::ShaderModule,
    vertex: &str,
    fragment: &str,
    buffers: &[Option<w::VertexBufferLayout<'_>>],
    cache: Option<&w::PipelineCache>,
) -> w::RenderPipeline {
    voxel_pipeline_with_fragment_constants(d, layout, module, vertex, fragment, buffers, cache, &[])
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn voxel_pipeline_with_fragment_constants(
    d: &w::Device,
    layout: &w::PipelineLayout,
    module: &w::ShaderModule,
    vertex: &str,
    fragment: &str,
    buffers: &[Option<w::VertexBufferLayout<'_>>],
    cache: Option<&w::PipelineCache>,
    constants: &[(&str, f64)],
) -> w::RenderPipeline {
    d.create_counted_render_pipeline(&w::RenderPipelineDescriptor {
        label: Some(fragment),
        layout: Some(layout),
        vertex: w::VertexState {
            module,
            entry_point: Some(vertex),
            buffers,
            compilation_options: Default::default(),
        },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(w::FragmentState {
            module,
            entry_point: Some(fragment),
            compilation_options: w::PipelineCompilationOptions { constants, ..Default::default() },
            targets: &[Some(w::ColorTargetState {
                format: VOXEL_TARGET,
                blend: None,
                write_mask: w::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache,
    })
}

/// Render target format of the voxelisation passes (only the fragment side effects matter).
pub(crate) const VOXEL_TARGET: Format = Format::R8Unorm;
const VOXEL_TARGET_SIZE: u32 = 1024;

fn lookup_entries() -> Vec<w::BindGroupLayoutEntry> {
    let vis = w::ShaderStages::COMPUTE | w::ShaderStages::FRAGMENT;
    let mut e = vec![
        w::BindGroupLayoutEntry {
            binding: 0,
            visibility: vis,
            ty: buffer_ty(w::BufferBindingType::Uniform),
            count: None,
        },
        w::BindGroupLayoutEntry {
            binding: 1,
            visibility: vis,
            ty: w::BindingType::Sampler(w::SamplerBindingType::Filtering),
            count: None,
        },
    ];
    for b in 2..14 {
        e.push(w::BindGroupLayoutEntry {
            binding: b,
            visibility: vis,
            ty: w::BindingType::Texture {
                sample_type: w::TextureSampleType::Float { filterable: true },
                view_dimension: w::TextureViewDimension::D3,
                multisampled: false,
            },
            count: None,
        });
    }
    e
}

impl GiPass {
    pub fn new(
        d: &w::Device,
        lights: &lighting::Lights,
        geometry: &w::ShaderModule,
        gtao_layout: w::BindGroupLayout,
        cache: Option<&w::PipelineCache>,
    ) -> Self {
        let (bake, resolve, combine) =
            crate::shader_hot::cold_source(crate::shader_hot::ShaderUnit::Gi).into_gi_sources();
        let bake_module = d.create_shader_module(w::ShaderModuleDescriptor {
            label: Some("GI probe trace"),
            source: w::ShaderSource::Wgsl(bake.into()),
        });
        let resolve_module = d.create_shader_module(w::ShaderModuleDescriptor {
            label: Some("GI voxel resolve"),
            source: w::ShaderSource::Wgsl(resolve.into()),
        });
        let combine_module = d.create_shader_module(w::ShaderModuleDescriptor {
            label: Some("GI combine"),
            source: w::ShaderSource::Wgsl(combine.into()),
        });
        let ro = buffer_ty(w::BufferBindingType::Storage { read_only: true });
        let rw = buffer_ty(w::BufferBindingType::Storage { read_only: false });
        let uniform = buffer_ty(w::BufferBindingType::Uniform);
        let trace_layout = d.create_bind_group_layout(&w::BindGroupLayoutDescriptor {
            label: Some("GI trace"),
            entries: &[
                compute_entry(0, uniform),
                compute_entry(1, ro),
                compute_entry(2, ro),
                compute_entry(3, ro),
                compute_entry(4, rw),
                compute_entry(5, rw),
                compute_entry(6, rw),
            ],
        });
        let lookup_layout = d.create_bind_group_layout(&w::BindGroupLayoutDescriptor {
            label: Some("GI lookup"),
            entries: &lookup_entries(),
        });
        let trace_pl = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("GI trace"),
            bind_group_layouts: &[
                Some(&lights.trace_layout),
                Some(&trace_layout),
                Some(&lookup_layout),
            ],
            immediate_size: 0,
        });
        let compute = |layout: &w::PipelineLayout, module: &w::ShaderModule, entry: &str| {
            d.create_counted_compute_pipeline(&w::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(layout),
                module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache,
            })
        };
        let trace_pipe = compute(&trace_pl, &bake_module, "gi_trace");
        let resolve_layout = d.create_bind_group_layout(&w::BindGroupLayoutDescriptor {
            label: Some("GI voxel resolve"),
            entries: &[
                compute_entry(0, uniform),
                compute_entry(1, ro),
                compute_entry(2, rw),
            ],
        });
        let resolve_pl = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("GI voxel resolve"),
            bind_group_layouts: &[Some(&resolve_layout)],
            immediate_size: 0,
        });
        let resolve_pipe = compute(&resolve_pl, &resolve_module, "gi_resolve");
        let st = |binding| {
            compute_entry(
                binding,
                w::BindingType::StorageTexture {
                    access: w::StorageTextureAccess::WriteOnly,
                    format: PROBE_FORMAT,
                    view_dimension: w::TextureViewDimension::D3,
                },
            )
        };
        let combine_layout = d.create_bind_group_layout(&w::BindGroupLayoutDescriptor {
            label: Some("GI combine"),
            entries: &[
                compute_entry(0, uniform),
                compute_entry(1, ro),
                compute_entry(2, ro),
                compute_entry(3, rw),
                st(4),
                st(5),
                st(6),
                st(7),
                compute_entry(8, ro),
            ],
        });
        let combine_pl = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("GI combine"),
            bind_group_layouts: &[Some(&combine_layout)],
            immediate_size: 0,
        });
        let combine_pipe = compute(&combine_pl, &combine_module, "gi_combine");
        let reset_pipe = compute(&combine_pl, &combine_module, "gi_reset");
        let box_camera_layout = d.create_bind_group_layout(&w::BindGroupLayoutDescriptor {
            label: Some("GI box camera"),
            entries: &[w::BindGroupLayoutEntry {
                binding: 0,
                visibility: w::ShaderStages::VERTEX | w::ShaderStages::FRAGMENT,
                ty: uniform,
                count: None,
            }],
        });
        let box_pl = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("GI box voxel"),
            bind_group_layouts: &[Some(&box_camera_layout), Some(&lights.gi_voxel_layout)],
            immediate_size: 0,
        });
        let box_pipe = voxel_pipeline(
            d,
            &box_pl,
            geometry,
            "vertex",
            "gi_voxel_fs",
            &abi::vertex_layouts(),
            cache,
        );
        let box_cameras = std::array::from_fn(|slot| {
            d.create_bind_group(&w::BindGroupDescriptor {
                label: Some("GI box camera"),
                layout: &box_camera_layout,
                entries: &[w::BindGroupEntry {
                    binding: 0,
                    resource: lights.gi_cameras[slot].as_entire_binding(),
                }],
            })
        });
        let target = texture(
            d,
            [VOXEL_TARGET_SIZE, VOXEL_TARGET_SIZE],
            VOXEL_TARGET,
            Usage::RENDER_ATTACHMENT,
            "GI voxel raster target",
        )
        .create_view(&Default::default());
        let sampler = d.create_sampler(&w::SamplerDescriptor {
            label: Some("GI probes (toroidal)"),
            address_mode_u: w::AddressMode::Repeat,
            address_mode_v: w::AddressMode::Repeat,
            address_mode_w: w::AddressMode::Repeat,
            mag_filter: w::FilterMode::Linear,
            min_filter: w::FilterMode::Linear,
            ..Default::default()
        });
        let gi_uniform = d.create_buffer_init(&w::util::BufferInitDescriptor {
            label: Some("GI cascades uniform"),
            contents: bytemuck::bytes_of(&GiGpu::default()),
            usage: w::BufferUsages::UNIFORM | w::BufferUsages::COPY_DST,
        });
        let placeholder =
            probe_texture(d, [1, 1, 1], "GI placeholder").create_view(&Default::default());
        let views: Vec<&w::TextureView> = (0..12).map(|_| &placeholder).collect();
        let placeholder_ao = lookup_group(d, &gtao_layout, &gi_uniform, &sampler, &views);
        Self {
            settings: GiSettings::default(),
            trace_pipe,
            trace_layout,
            lookup_layout,
            gtao_layout,
            resolve_pipe,
            resolve_layout,
            combine_pipe,
            reset_pipe,
            combine_layout,
            box_pipe,
            box_cameras,
            #[cfg(feature = "shader-hot")]
            box_camera_layout,
            target,
            trace_lighting: lights.trace_group(d),
            bake_uniform: uniform_buffer(d, size_of::<BakeGpu>(), "GI bake uniform"),
            gi_uniform,
            sampler,
            placeholder_ao,
            placeholder,
            placeholder_vbao: Default::default(),
            res: None,
            layout_key: None,
            geometry_key: None,
            light_key: None,
            baked_sun: None,
            has_data: false,
            seeded: false,
            last_gpu: None,
            converge: false,
            force_reset: false,
            continuous: false,
            stats: GiStats::default(),
        }
    }

    pub fn settings(&self) -> &GiSettings {
        &self.settings
    }

    pub fn set_settings(&mut self, s: GiSettings) {
        if s != self.settings {
            self.settings = s;
            self.light_key = None;
        }
    }

    pub fn stats(&self) -> Option<&GiStats> {
        self.res.as_ref().map(|_| &self.stats)
    }

    #[cfg(feature = "shader-hot")]
    pub fn rebuild_pipelines(
        &mut self,
        d: &w::Device,
        bake_module: &w::ShaderModule,
        resolve_module: &w::ShaderModule,
        combine_module: &w::ShaderModule,
        lights: &lighting::Lights,
        cache: Option<&w::PipelineCache>,
    ) {
        let trace_pl = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("GI trace"),
            bind_group_layouts: &[
                Some(&lights.trace_layout),
                Some(&self.trace_layout),
                Some(&self.lookup_layout),
            ],
            immediate_size: 0,
        });
        let compute = |layout: &w::PipelineLayout, module: &w::ShaderModule, entry: &str| {
            d.create_counted_compute_pipeline(&w::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(layout),
                module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache,
            })
        };
        let resolve_pl = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("GI voxel resolve"),
            bind_group_layouts: &[Some(&self.resolve_layout)],
            immediate_size: 0,
        });
        let combine_pl = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("GI combine"),
            bind_group_layouts: &[Some(&self.combine_layout)],
            immediate_size: 0,
        });
        self.trace_pipe = compute(&trace_pl, bake_module, "gi_trace");
        self.resolve_pipe = compute(&resolve_pl, resolve_module, "gi_resolve");
        self.combine_pipe = compute(&combine_pl, combine_module, "gi_combine");
        self.reset_pipe = compute(&combine_pl, combine_module, "gi_reset");
        self.light_key = None;
    }

    #[cfg(feature = "shader-hot")]
    pub fn rebuild_box_pipeline(
        &mut self,
        d: &w::Device,
        geometry: &w::ShaderModule,
        lights: &lighting::Lights,
        cache: Option<&w::PipelineCache>,
    ) {
        let box_pl = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("GI box voxel"),
            bind_group_layouts: &[
                Some(&self.box_camera_layout),
                Some(&lights.gi_voxel_layout),
            ],
            immediate_size: 0,
        });
        self.box_pipe = voxel_pipeline(
            d,
            &box_pl,
            geometry,
            "vertex",
            "gi_voxel_fs",
            &abi::vertex_layouts(),
            cache,
        );
    }

    #[cfg(feature = "shader-hot")]
    pub fn update_ao_layout(&mut self, d: &w::Device, gtao_layout: w::BindGroupLayout) {
        self.gtao_layout = gtao_layout;
        self.placeholder_ao = lookup_group(
            d,
            &self.gtao_layout,
            &self.gi_uniform,
            &self.sampler,
            &[&self.placeholder; 12],
        );
        self.placeholder_vbao.take();
        self.res = None;
        self.layout_key = None;
    }

    /// Pipeline-exclusive group 1, initialized for VBAO only on an ON frame.
    pub fn ao_group(
        &self,
        d: &w::Device,
        vbao_layout: Option<&w::BindGroupLayout>,
    ) -> &w::BindGroup {
        match (vbao_layout, &self.res) {
            (None, Some(r)) => &r.lookup_ao,
            (None, None) => &self.placeholder_ao,
            (Some(layout), Some(r)) => r.lookup_vbao.get_or_init(|| {
                let views: Vec<_> = r.lookup_views.iter().collect();
                lookup_group(d, layout, &self.gi_uniform, &self.sampler, &views)
            }),
            (Some(layout), None) => self.placeholder_vbao.get_or_init(|| {
                lookup_group(
                    d,
                    layout,
                    &self.gi_uniform,
                    &self.sampler,
                    &[&self.placeholder; 12],
                )
            }),
        }
    }

    pub fn specular_occlusion(&self) -> f32 {
        self.settings.specular_occlusion.clamp(0.0, 1.0)
    }

    pub fn set_continuous(&mut self, on: bool) {
        if self.continuous && !on {
            self.stats.converged = true;
            if let Some(r) = &mut self.res {
                for c in &mut r.cascades {
                    c.cursor = 0;
                }
            }
        }
        self.continuous = on;
    }

    /// Start a deterministic converge: the next frame resets every probe.
    pub fn begin_converge(&mut self) {
        self.converge = true;
        self.force_reset = true;
    }

    /// Reset all GI accumulation, probe history, revoxelization flags, and bake counters for a
    /// brand-new resident request while keeping allocated cascade GPU buffers reusable when the
    /// layout matches.
    pub fn reset_for_new_request(&mut self) {
        self.geometry_key = None;
        self.light_key = None;
        self.baked_sun = None;
        self.has_data = false;
        self.seeded = false;
        self.last_gpu = None;
        self.converge = false;
        self.force_reset = true;
        self.continuous = false;
        if let Some(r) = &mut self.res {
            for c in &mut r.cascades {
                c.origin = None;
                c.vbox = None;
                c.dirty.clear();
                c.reset.clear();
                c.cursor = 0;
                c.sweeps = 0;
                c.revoxelize = true;
            }
        }
        self.stats.voxel_boxes.clear();
        self.stats.sweeps.clear();
        self.stats.converged = false;
        self.stats.voxelizations = 0;
        self.stats.probes_traced = 0;
        self.stats.dirty_probes = 0;
        self.stats.voxel_shapes = 0;
    }

    pub fn converged(&self) -> bool {
        self.res.is_none() || self.stats.converged
    }

    fn release(&mut self) {
        self.res = None;
        self.layout_key = None;
        self.geometry_key = None;
        self.light_key = None;
        self.has_data = false;
        self.stats = GiStats::default();
    }

    fn write_uniform(&mut self, q: &w::Queue, sample: bool) {
        let mut gpu = GiGpu::default();
        if let Some(r) = &self.res {
            let s = &self.settings;
            gpu.counts = [
                r.cascades.len() as u32,
                u32::from(sample && self.has_data),
                0,
                0,
            ];
            gpu.bias = [
                s.normal_bias.max(0.0),
                s.view_bias.max(0.0),
                s.intensity.max(0.0),
                0.0,
            ];
            for (c, g) in r.cascades.iter().zip(&mut gpu.cascades) {
                let o = c.origin.unwrap_or(IVec3::ZERO).as_vec3() * c.c.spacing_m;
                *g = CascadeGpu {
                    origin: [o.x, o.y, o.z, c.c.spacing_m],
                    dims: [
                        c.dims.x as f32,
                        c.dims.y as f32,
                        c.dims.z as f32,
                        s.fade_cells.max(0.01),
                    ],
                };
            }
        }
        if self.last_gpu != Some(gpu) {
            q.write_buffer(&self.gi_uniform, 0, bytemuck::bytes_of(&gpu));
            self.last_gpu = Some(gpu);
        }
    }

    fn allocate(&mut self, d: &w::Device) {
        let cascades = self.settings.resolved_cascades();
        let vpp = self.settings.voxels_per_probe;
        let mut probes = 0u32;
        let mut voxels = 0u64;
        let mut columns = 0u64;
        let mut max_voxels = 0u64;
        let mut states = Vec::new();
        for (k, c) in cascades.iter().enumerate() {
            let dims = IVec3::from_array(c.dims.map(|v| v as i32));
            let vb = voxel_box(IVec3::ZERO, c, vpp);
            let nv = vb.dims.iter().map(|&v| v as u64).product::<u64>();
            // Column bases stay 256-byte aligned (storage-buffer binding offsets).
            let ncol = (vb.dims[0] as u64 * vb.dims[2] as u64).div_ceil(64) * 64;
            let textures = std::array::from_fn(|i| {
                probe_texture(d, c.dims, ["GI vis", "GI r", "GI g", "GI b"][i])
            });
            let n = c.dims.iter().product::<u32>();
            states.push(CascadeState {
                c: *c,
                dims,
                base: probes,
                origin: None,
                vbox: None,
                voxel_base: voxels as u32,
                column_base: columns as u32,
                dirty: VecDeque::new(),
                reset: Vec::new(),
                cursor: 0,
                sweeps: 0,
                revoxelize: true,
                textures,
                combine_uniform: uniform_buffer(d, size_of::<CombineGpu>(), "GI combine uniform"),
                combine_group: None,
                reset_buffer: storage(d, n as u64 * 4, w::BufferUsages::COPY_DST, "GI reset list"),
                voxel_uniform: uniform_buffer(d, size_of::<VoxelGpu>(), "GI voxel uniform"),
                resolve_uniform: uniform_buffer(d, 32, "GI resolve uniform"),
            });
            let _ = k;
            probes += n;
            voxels += nv;
            columns += ncol;
            max_voxels = max_voxels.max(nv);
        }
        let accum = storage(
            d,
            max_voxels * 24,
            w::BufferUsages::COPY_DST,
            "GI voxel accumulators",
        );
        let packed = storage(d, voxels * 8, w::BufferUsages::empty(), "GI voxels");
        let map = storage(d, columns * 4, w::BufferUsages::COPY_DST, "GI terrain maps");
        let probe_vis = storage(
            d,
            probes as u64 * 16,
            w::BufferUsages::empty(),
            "GI probe visibility",
        );
        let probe_rad = storage(
            d,
            probes as u64 * 48,
            w::BufferUsages::empty(),
            "GI probe radiance",
        );
        let probe_state = storage(
            d,
            probes as u64 * 16,
            w::BufferUsages::COPY_SRC,
            "GI probe state",
        );
        let list = storage(
            d,
            CONVERGE_BUDGET.max(self.settings.probes_per_frame) as u64 * 16,
            w::BufferUsages::COPY_DST,
            "GI probe list",
        );
        for st in &mut states {
            let views: [w::TextureView; 4] =
                std::array::from_fn(|i| st.textures[i].create_view(&Default::default()));
            st.combine_group = Some(d.create_bind_group(&w::BindGroupDescriptor {
                label: Some("GI combine"),
                layout: &self.combine_layout,
                entries: &[
                    w::BindGroupEntry {
                        binding: 0,
                        resource: st.combine_uniform.as_entire_binding(),
                    },
                    w::BindGroupEntry {
                        binding: 1,
                        resource: probe_vis.as_entire_binding(),
                    },
                    w::BindGroupEntry {
                        binding: 2,
                        resource: probe_rad.as_entire_binding(),
                    },
                    w::BindGroupEntry {
                        binding: 3,
                        resource: probe_state.as_entire_binding(),
                    },
                    w::BindGroupEntry {
                        binding: 4,
                        resource: w::BindingResource::TextureView(&views[0]),
                    },
                    w::BindGroupEntry {
                        binding: 5,
                        resource: w::BindingResource::TextureView(&views[1]),
                    },
                    w::BindGroupEntry {
                        binding: 6,
                        resource: w::BindingResource::TextureView(&views[2]),
                    },
                    w::BindGroupEntry {
                        binding: 7,
                        resource: w::BindingResource::TextureView(&views[3]),
                    },
                    w::BindGroupEntry {
                        binding: 8,
                        resource: st.reset_buffer.as_entire_binding(),
                    },
                ],
            }));
        }
        let trace_group = d.create_bind_group(&w::BindGroupDescriptor {
            label: Some("GI trace"),
            layout: &self.trace_layout,
            entries: &[
                w::BindGroupEntry {
                    binding: 0,
                    resource: self.bake_uniform.as_entire_binding(),
                },
                w::BindGroupEntry {
                    binding: 1,
                    resource: packed.as_entire_binding(),
                },
                w::BindGroupEntry {
                    binding: 2,
                    resource: map.as_entire_binding(),
                },
                w::BindGroupEntry {
                    binding: 3,
                    resource: list.as_entire_binding(),
                },
                w::BindGroupEntry {
                    binding: 4,
                    resource: probe_vis.as_entire_binding(),
                },
                w::BindGroupEntry {
                    binding: 5,
                    resource: probe_rad.as_entire_binding(),
                },
                w::BindGroupEntry {
                    binding: 6,
                    resource: probe_state.as_entire_binding(),
                },
            ],
        });
        let placeholder =
            probe_texture(d, [1, 1, 1], "GI placeholder").create_view(&Default::default());
        let mut views: Vec<w::TextureView> = Vec::new();
        for k in 0..GI_MAX_CASCADES {
            for i in 0..4 {
                views.push(match states.get(k) {
                    Some(st) => st.textures[i].create_view(&Default::default()),
                    None => placeholder.clone(),
                });
            }
        }
        let refs: Vec<&w::TextureView> = views.iter().collect();
        let lookup_trace = lookup_group(
            d,
            &self.lookup_layout,
            &self.gi_uniform,
            &self.sampler,
            &refs,
        );
        let lookup_ao = lookup_group(d, &self.gtao_layout, &self.gi_uniform, &self.sampler, &refs);
        let gpu_bytes =
            probes as u64 * (16 + 48 + 16 + 4 * 8) + voxels * 8 + columns * 4 + max_voxels * 24;
        self.stats = GiStats {
            cascades: cascades.clone(),
            probes: probes as usize,
            gpu_bytes,
            voxelizations: self.stats.voxelizations,
            probes_traced: self.stats.probes_traced,
            ..Default::default()
        };
        self.res = Some(Resources {
            cascades: states,
            probes,
            accum,
            packed,
            map,
            probe_state,
            list,
            trace_group,
            lookup_trace,
            lookup_ao,
            lookup_views: views,
            lookup_vbao: Default::default(),
            resolve_group_layout: self.resolve_layout.clone(),
        });
        self.has_data = false;
        self.last_gpu = None;
        self.force_reset = true;
    }

    /// One frame of GI work, encoded before the prepass/GTAO pass that resolves the lookup.
    #[allow(clippy::too_many_arguments)]
    pub fn encode(
        &mut self,
        d: &w::Device,
        q: &w::Queue,
        enc: &mut w::CommandEncoder,
        lights: &lighting::Lights,
        f: GiFrame<'_>,
        mut profiler: Option<&mut super::timing::PassProfiler>,
    ) -> Result<bool> {
        if !self.settings.active() {
            if self.res.is_some() {
                self.release();
            }
            return Ok(false);
        }
        if !f.sample {
            self.write_uniform(q, false);
            return Ok(false);
        }
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.settings.layout_hash(&mut h);
        let layout_key = h.finish();
        if self.layout_key != Some(layout_key) {
            self.allocate(d);
            self.layout_key = Some(layout_key);
            self.geometry_key = None;
        }
        // Scene geometry the voxels come from (terrain identity, not the sky).
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (Arc::as_ptr(&f.scene.shapes) as *const () as usize).hash(&mut h);
        if let Some(o) = f.outdoor_scene {
            o.heightfield
                .as_ref()
                .map(|f| Arc::as_ptr(f) as usize)
                .hash(&mut h);
            o.terrain_vertices.len().hash(&mut h);
            o.terrain_indices.len().hash(&mut h);
        }
        let geometry_key = h.finish();
        let mut restart = false;
        if self.geometry_key != Some(geometry_key) {
            self.geometry_key = Some(geometry_key);
            if let Some(r) = &mut self.res {
                for c in &mut r.cascades {
                    c.revoxelize = true;
                }
            }
            restart = true;
        }
        let mut h = std::collections::hash_map::DefaultHasher::new();
        f.light_key.hash(&mut h);
        self.settings.trace_hash(&mut h);
        let light_key = h.finish();
        let sun_moved = self.baked_sun.is_none_or(|s| {
            s.dot(f.sun_dir).clamp(-1.0, 1.0).acos().to_degrees() > self.settings.sun_rebake_deg
        });
        if self.light_key != Some(light_key) || sun_moved {
            self.light_key = Some(light_key);
            self.baked_sun = Some(f.sun_dir);
            restart = true;
        }
        let hard_reset = std::mem::take(&mut self.force_reset);
        let res = self.res.as_mut().context("GI resources")?;
        // Scroll every cascade to the camera; newly exposed cells are traced first.
        for c in &mut res.cascades {
            let origin = cascade_origin(f.eye, c.c.spacing_m, c.c.dims);
            let old = if hard_reset { None } else { c.origin };
            if old != Some(origin) {
                for cell in exposed_cells(old, origin, c.dims) {
                    let t = texel_of(cell, c.dims);
                    c.reset
                        .push(c.base + ((t.z * c.dims.y + t.y) * c.dims.x + t.x) as u32);
                    c.dirty.push_back(cell);
                }
                c.origin = Some(origin);
            }
            if hard_reset {
                c.dirty.clear();
                c.reset.clear();
                for cell in exposed_cells(None, origin, c.dims) {
                    let t = texel_of(cell, c.dims);
                    c.reset
                        .push(c.base + ((t.z * c.dims.y + t.y) * c.dims.x + t.x) as u32);
                    c.dirty.push_back(cell);
                }
                c.sweeps = 0;
                c.cursor = 0;
            } else if restart {
                c.sweeps = 0;
                c.cursor = 0;
            }
            let vb = voxel_box(origin, &c.c, self.settings.voxels_per_probe);
            if c.vbox.map(|b| b.snap) != Some(vb.snap) {
                c.vbox = Some(vb);
                c.revoxelize = true;
            }
        }
        if hard_reset {
            self.has_data = false;
            self.seeded = false;
        }
        if restart || hard_reset {
            self.stats.converged = false;
        }
        self.voxelize(d, q, enc, lights, &f, profiler.as_deref_mut());
        self.trace(q, enc, profiler);
        self.write_uniform(q, true);
        Ok(self.has_data)
    }

    fn voxelize(
        &mut self,
        d: &w::Device,
        q: &w::Queue,
        enc: &mut w::CommandEncoder,
        lights: &lighting::Lights,
        f: &GiFrame<'_>,
        mut profiler: Option<&mut super::timing::PassProfiler>,
    ) {
        let Some(r) = &mut self.res else {
            return;
        };
        let shapes = &f.scene.shapes;
        let boxes: Vec<(Vec3, Vec3)> = if r.cascades.iter().any(|c| c.revoxelize) {
            shapes.iter().map(shape_box).collect()
        } else {
            return;
        };
        let mut voxel_shapes = 0;
        for (k, c) in r.cascades.iter_mut().enumerate() {
            if !c.revoxelize {
                continue;
            }
            c.revoxelize = false;
            let Some(vb) = c.vbox else {
                continue;
            };
            let nv = vb.dims.iter().map(|&v| v as u64).product::<u64>();
            let ncol = vb.dims[0] as u64 * vb.dims[2] as u64;
            let lo = Vec3::from(vb.min);
            let hi = lo + Vec3::from(vb.dims.map(|v| v as f32)) * vb.voxel_m;
            let size_y = vb.dims[1] as f32 * vb.voxel_m;
            q.write_buffer(
                &c.voxel_uniform,
                0,
                bytemuck::bytes_of(&VoxelGpu {
                    box_min: [vb.min[0], vb.min[1], vb.min[2], vb.voxel_m],
                    dims: [vb.dims[0], vb.dims[1], vb.dims[2], 0],
                    height: [65535.0 / size_y, 0.0, 0.0, 0.0],
                }),
            );
            q.write_buffer(
                &c.resolve_uniform,
                0,
                bytemuck::cast_slice(&[
                    vb.dims[0],
                    vb.dims[1],
                    vb.dims[2],
                    nv as u32,
                    c.voxel_base,
                    0,
                    0,
                    0,
                ]),
            );
            for axis in 0..3 {
                let (m, size) = axis_camera(&vb, axis);
                let centre = (lo + hi) * 0.5;
                let cam =
                    abi::CameraGpu::new(m, [centre.x, centre.y, centre.z, 0.0], size[0], size[1]);
                q.write_buffer(
                    &lights.gi_cameras[k * 3 + axis],
                    0,
                    bytemuck::bytes_of(&cam),
                );
            }
            enc.clear_buffer(&r.accum, 0, Some(nv * 24));
            let map_slice = w::BufferBinding {
                buffer: &r.map,
                offset: c.column_base as u64 * 4,
                size: std::num::NonZeroU64::new(ncol * 4),
            };
            enc.clear_buffer(
                &r.map,
                c.column_base as u64 * 4,
                Some(ncol.div_ceil(64) * 64 * 4),
            );
            let voxel_group = d.create_bind_group(&w::BindGroupDescriptor {
                label: Some("GI voxel bake"),
                layout: &lights.gi_voxel_layout,
                entries: &voxel_group_entries([
                    r.accum.as_entire_binding(),
                    c.voxel_uniform.as_entire_binding(),
                    w::BindingResource::Buffer(map_slice.clone()),
                ]),
            });
            let raster_group = lights.gi_raster_group(
                d,
                [
                    r.accum.as_entire_binding(),
                    c.voxel_uniform.as_entire_binding(),
                    w::BindingResource::Buffer(map_slice),
                ],
            );
            let inside: Vec<bool> = boxes
                .iter()
                .map(|(a, b)| a.cmple(hi).all() && b.cmpge(lo).all())
                .collect();
            voxel_shapes += inside.iter().filter(|&&v| v).count();
            let nodes = {
                let rect = [lo.x, lo.z, hi.x, hi.z];
                let nodes = f.outdoor.gi_chunk_nodes(rect);
                (!nodes.is_empty()).then(|| {
                    let b = d.create_buffer_init(&w::util::BufferInitDescriptor {
                        label: Some("GI terrain nodes"),
                        contents: bytemuck::cast_slice(&nodes),
                        usage: w::BufferUsages::VERTEX,
                    });
                    (b, nodes.len() as u32)
                })
            };
            for axis in 0..3 {
                let (_, size) = axis_camera(&vb, axis);
                let scope = profiler.as_mut().and_then(|p| p.scope("gi_voxel"));
                let mut pass = enc.begin_render_pass(&w::RenderPassDescriptor {
                    label: Some("GI voxelise"),
                    timestamp_writes: profiler.as_ref().and_then(|p| p.writes(scope)),
                    color_attachments: &[Some(color(
                        &self.target,
                        w::LoadOp::Clear(w::Color::BLACK),
                    ))],
                    ..Default::default()
                });
                pass.set_viewport(0.0, 0.0, size[0] as f32, size[1] as f32, 0.0, 1.0);
                if let Some(inst) = f.instances {
                    pass.set_vertex_buffer(0, inst.objects.slice(..));
                    pass.set_vertex_buffer(1, inst.tints.slice(..));
                    for run in instance_runs(shapes, |i| inside[i], true) {
                        let shape = &shapes[run.start];
                        let range = run.start as u32..run.end as u32;
                        if let Some(model) = &shape.placement.mesh {
                            let _ = f.models.draw_voxel(
                                &mut pass,
                                model,
                                range,
                                k * 3 + axis,
                                &voxel_group,
                            );
                        } else {
                            pass.set_pipeline(&self.box_pipe);
                            pass.set_bind_group(0, &self.box_cameras[k * 3 + axis], &[]);
                            pass.set_bind_group(1, &voxel_group, &[]);
                            let n = range.end.saturating_sub(range.start);
                            pass.draw(0..36, range);
                            super::gpu_profile::record_draw(super::gpu_profile::DrawKind::Post, 12, n);
                        }
                    }
                }
                if axis == 1 && f.outdoor_scene.is_some() {
                    f.outdoor.draw_terrain_gi(
                        &mut pass,
                        k,
                        &raster_group,
                        nodes.as_ref().map(|(b, n)| (b, *n)),
                    );
                }
            }
            super::gpu_profile::record_bind_group_create();
            let resolve_group = d.create_bind_group(&w::BindGroupDescriptor {
                label: Some("GI voxel resolve"),
                layout: &r.resolve_group_layout,
                entries: &[
                    w::BindGroupEntry {
                        binding: 0,
                        resource: c.resolve_uniform.as_entire_binding(),
                    },
                    w::BindGroupEntry {
                        binding: 1,
                        resource: r.accum.as_entire_binding(),
                    },
                    w::BindGroupEntry {
                        binding: 2,
                        resource: r.packed.as_entire_binding(),
                    },
                ],
            });
            let groups = nv.div_ceil(64) as u32;
            let scope = profiler.as_mut().and_then(|p| p.scope("gi_voxel_resolve"));
            let mut pass = enc.begin_compute_pass(&w::ComputePassDescriptor {
                label: Some("GI voxel resolve"),
                timestamp_writes: profiler.as_ref().and_then(|p| p.compute_writes(scope)),
            });
            pass.set_pipeline(&self.resolve_pipe);
            pass.set_bind_group(0, &resolve_group, &[]);
            pass.dispatch_workgroups(groups.min(65535), groups.div_ceil(65535), 1);
            drop(pass);
            self.stats.voxelizations += 1;
        }
        self.stats.voxel_shapes = voxel_shapes;
        self.stats.voxel_boxes = r.cascades.iter().filter_map(|c| c.vbox).collect();
    }

    fn trace(
        &mut self,
        q: &w::Queue,
        enc: &mut w::CommandEncoder,
        mut profiler: Option<&mut super::timing::PassProfiler>,
    ) {
        let Some(r) = &mut self.res else {
            return;
        };
        let s = &self.settings;
        // Per-cascade uniform (written once: reset count + box) and resets of exposed cells.
        for c in &mut r.cascades {
            let origin = c.origin.unwrap_or(IVec3::ZERO);
            q.write_buffer(
                &c.combine_uniform,
                0,
                bytemuck::bytes_of(&CombineGpu {
                    dims: [c.dims.x, c.dims.y, c.dims.z, c.base as i32],
                    origin: [origin.x, origin.y, origin.z, c.reset.len() as i32],
                }),
            );
            if c.reset.is_empty() {
                continue;
            }
            q.write_buffer(&c.reset_buffer, 0, bytemuck::cast_slice(&c.reset));
            let scope = profiler.as_mut().and_then(|p| p.scope("gi_reset"));
            let mut pass = enc.begin_compute_pass(&w::ComputePassDescriptor {
                label: Some("GI reset"),
                timestamp_writes: profiler.as_ref().and_then(|p| p.compute_writes(scope)),
            });
            pass.set_pipeline(&self.reset_pipe);
            pass.set_bind_group(0, c.combine_group.as_ref().expect("combine group"), &[]);
            pass.dispatch_workgroups((c.reset.len() as u32).div_ceil(64), 1, 1);
            drop(pass);
            c.reset.clear();
        }
        // This frame's probe list: exposed cells first (finest cascade first), then the sweeps.
        let budget = if self.converge {
            CONVERGE_BUDGET
        } else {
            s.probes_per_frame.max(1)
        };
        let bounces = s.bounces.max(1);
        let mut list: Vec<[i32; 4]> = Vec::new();
        for (k, c) in r.cascades.iter_mut().enumerate() {
            while (list.len() as u32) < budget {
                let Some(cell) = c.dirty.pop_front() else {
                    break;
                };
                list.push([cell.x, cell.y, cell.z, k as i32 | (1 << 8)]);
            }
        }
        let done = |c: &CascadeState| c.sweeps >= bounces && c.dirty.is_empty();
        let mut k = 0;
        let mut idle = 0;
        while (list.len() as u32) < budget && idle < r.cascades.len() {
            let n = r.cascades.len();
            let c = &mut r.cascades[k % n];
            k += 1;
            if !c.dirty.is_empty() || (done(c) && !self.continuous) {
                idle += 1;
                continue;
            }
            idle = 0;
            let take = (budget - list.len() as u32)
                .min(c.count() - c.cursor)
                .min(budget / n as u32 + 1);
            let origin = c.origin.unwrap_or(IVec3::ZERO);
            for i in c.cursor..c.cursor + take {
                let t = IVec3::new(
                    i as i32 % c.dims.x,
                    (i as i32 / c.dims.x) % c.dims.y,
                    i as i32 / (c.dims.x * c.dims.y),
                );
                let cell = cell_of(t, origin, c.dims);
                list.push([cell.x, cell.y, cell.z, (k - 1) as i32 % n as i32]);
            }
            c.cursor += take;
            if c.cursor >= c.count() {
                c.cursor = 0;
                c.sweeps += 1;
                if self.continuous && c.sweeps >= bounces {
                    c.sweeps = 1;
                }
            }
        }
        if !list.is_empty() {
            q.write_buffer(&r.list, 0, bytemuck::cast_slice(&list));
            let mut bake = BakeGpu::default();
            for (i, c) in r.cascades.iter().enumerate() {
                if let Some(vb) = c.vbox {
                    let size = vb.dims.map(|v| v as f32 * vb.voxel_m);
                    bake.vox[i] = VoxCascadeGpu {
                        min: [vb.min[0], vb.min[1], vb.min[2], vb.voxel_m],
                        size: [size[0], size[1], size[2], 65535.0 / size[1]],
                        dims: [vb.dims[0], vb.dims[1], vb.dims[2], c.voxel_base],
                        map: [c.column_base, 1, 0, 0],
                    };
                }
                bake.bases[i] = c.base;
            }
            bake.counts = [
                r.cascades.len() as u32,
                s.rays(),
                u32::from(s.emissive) | (u32::from(s.point_lights) << 1),
                u32::from(self.seeded),
            ];
            bake.params = [
                s.max_ray_m.max(1.0),
                s.foliage_density_per_m.max(0.0),
                1.0,
                0.0,
            ];
            bake.probes = [list.len() as u32, 0, 0, 0];
            q.write_buffer(&self.bake_uniform, 0, bytemuck::bytes_of(&bake));
            let scope_trace = profiler.as_mut().and_then(|p| p.scope("gi_trace"));
            let mut pass = enc.begin_compute_pass(&w::ComputePassDescriptor {
                label: Some("GI trace"),
                timestamp_writes: profiler.as_ref().and_then(|p| p.compute_writes(scope_trace)),
            });
            pass.set_pipeline(&self.trace_pipe);
            pass.set_bind_group(0, &self.trace_lighting, &[]);
            pass.set_bind_group(1, &r.trace_group, &[]);
            pass.set_bind_group(2, &r.lookup_trace, &[]);
            pass.dispatch_workgroups(list.len() as u32, 1, 1);
            drop(pass);
            self.stats.probes_traced += list.len() as u64;
            // Refresh every cascade's textures (cheap: one thread per probe).
            for c in &r.cascades {
                let scope_comb = profiler.as_mut().and_then(|p| p.scope("gi_combine"));
                let mut pass = enc.begin_compute_pass(&w::ComputePassDescriptor {
                    label: Some("GI combine"),
                    timestamp_writes: profiler.as_ref().and_then(|p| p.compute_writes(scope_comb)),
                });
                pass.set_pipeline(&self.combine_pipe);
                pass.set_bind_group(0, c.combine_group.as_ref().expect("combine group"), &[]);
                pass.dispatch_workgroups(
                    (c.dims.x as u32).div_ceil(4),
                    (c.dims.y as u32).div_ceil(4),
                    (c.dims.z as u32).div_ceil(4),
                );
            }
            self.has_data = true;
        }
        if r.cascades.iter().all(|c| c.sweeps >= 1) {
            self.seeded = true;
        }
        self.stats.sweeps = r.cascades.iter().map(|c| c.sweeps).collect();
        self.stats.converged = r
            .cascades
            .iter()
            .all(|c| c.sweeps >= bounces && c.dirty.is_empty());
    }

    /// Probe states read back from the GPU (`[offset xyz, state]` per probe; diagnostics).
    pub fn readback_states(&self, gpu: &Graphics) -> Result<Option<Vec<[f32; 4]>>> {
        let Some(r) = &self.res else {
            return Ok(None);
        };
        let size = r.probes as u64 * 16;
        let staging = gpu.device.create_buffer(&w::BufferDescriptor {
            label: Some("GI readback"),
            size,
            usage: w::BufferUsages::COPY_DST | w::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        enc.copy_buffer_to_buffer(&r.probe_state, 0, &staging, 0, size);
        let ticket = gpu.queue.submit([enc.finish()]);
        let (tx, rx) = mpsc::channel();
        staging.slice(..).map_async(w::MapMode::Read, move |m| {
            let _ = tx.send(m);
        });
        gpu.wait(ticket)?;
        rx.recv_timeout(Duration::from_secs(10))??;
        let data = staging.slice(..).get_mapped_range()?;
        let out: Vec<[f32; 4]> = bytemuck::cast_slice(&data).to_vec();
        drop(data);
        staging.unmap();
        Ok(Some(out))
    }
}

fn lookup_group(
    d: &w::Device,
    layout: &w::BindGroupLayout,
    uniform: &w::Buffer,
    sampler: &w::Sampler,
    views: &[&w::TextureView],
) -> w::BindGroup {
    let mut entries = vec![
        w::BindGroupEntry {
            binding: 0,
            resource: uniform.as_entire_binding(),
        },
        w::BindGroupEntry {
            binding: 1,
            resource: w::BindingResource::Sampler(sampler),
        },
    ];
    for (i, v) in views.iter().enumerate() {
        entries.push(w::BindGroupEntry {
            binding: 2 + i as u32,
            resource: w::BindingResource::TextureView(v),
        });
    }
    d.create_bind_group(&w::BindGroupDescriptor {
        label: Some("GI lookup"),
        layout,
        entries: &entries,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cascades_scroll_toroidally_and_expose_only_new_cells() {
        let dims = IVec3::new(8, 4, 8);
        let o = cascade_origin(Vec3::new(10.2, 3.0, -5.5), 1.0, [8, 4, 8]);
        assert_eq!(o, IVec3::new(6, 1, -10));
        // Every cell of the box maps to a distinct texel, and back.
        let mut seen = std::collections::HashSet::new();
        for c in exposed_cells(None, o, dims) {
            let t = texel_of(c, dims);
            assert!(seen.insert(t));
            assert_eq!(cell_of(t, o, dims), c);
        }
        assert_eq!(seen.len(), 256);
        // Moving one cell in +x exposes exactly one 4 x 8 slab, at the new far side.
        let o2 = o + IVec3::X;
        let new = exposed_cells(Some(o), o2, dims);
        assert_eq!(new.len(), 32);
        assert!(new.iter().all(|c| c.x == o2.x + 7));
        // ... whose texels are the ones the departed slab used.
        let freed: std::collections::HashSet<_> = (0..4)
            .flat_map(|y| (0..8).map(move |z| texel_of(IVec3::new(o.x, o.y + y, o.z + z), dims)))
            .collect();
        assert!(new.iter().all(|c| freed.contains(&texel_of(*c, dims))));
        // A cut further than the box exposes everything; deterministic order.
        assert_eq!(
            exposed_cells(Some(o), o + IVec3::splat(100), dims).len(),
            256
        );
        assert_eq!(
            exposed_cells(Some(o), o2, dims),
            exposed_cells(Some(o), o2, dims)
        );
    }

    #[test]
    fn voxel_boxes_snap_cover_the_probes_and_respect_the_cap() {
        let c = GiCascade {
            spacing_m: 1.0,
            dims: [32, 32, 32],
        };
        for o in [IVec3::new(-16, -16, -16), IVec3::new(-13, 2, 7)] {
            let b = voxel_box(o, &c, 3);
            assert!(b.dims.iter().map(|&d| d as u64).product::<u64>() <= GI_MAX_VOXELS);
            let size = b.dims.map(|d| d as f32 * b.voxel_m);
            for k in 0..3 {
                // Probes [o, o + dims) lie inside with at least one cell of margin on both sides.
                let lo = o[k] as f32 * c.spacing_m;
                let hi = (o[k] + 31) as f32 * c.spacing_m;
                assert!(
                    b.min[k] <= lo - c.spacing_m && b.min[k] + size[k] >= hi + c.spacing_m,
                    "{k} {b:?}"
                );
                assert_eq!(b.snap[k].rem_euclid(VOXEL_SNAP), 0);
            }
        }
        // The box only moves when the origin crosses a snap step.
        assert_eq!(
            voxel_box(IVec3::new(4, 0, 0), &c, 3).snap,
            voxel_box(IVec3::new(7, 0, 0), &c, 3).snap
        );
        assert_ne!(
            voxel_box(IVec3::new(7, 0, 0), &c, 3).snap,
            voxel_box(IVec3::new(8, 0, 0), &c, 3).snap
        );
        // Huge voxel counts grow the voxel instead.
        let big = voxel_box(
            IVec3::ZERO,
            &GiCascade {
                spacing_m: 1.0,
                dims: [64, 64, 64],
            },
            8,
        );
        assert!(big.dims.iter().map(|&d| d as u64).product::<u64>() <= GI_MAX_VOXELS);
        assert!(big.voxel_m > 1.0 / 8.0);
    }

    #[test]
    fn settings_resolve_defaults_and_caps() {
        let s = GiSettings::default();
        assert!(!s.active());
        let c = s.resolved_cascades();
        assert_eq!(c.len(), 3);
        assert_eq!(
            [c[0].spacing_m, c[1].spacing_m, c[2].spacing_m],
            [1.0, 4.0, 16.0]
        );
        let s = GiSettings {
            cascades: vec![
                GiCascade {
                    spacing_m: 2.0,
                    dims: [200, 1, 32]
                };
                5
            ],
            ..Default::default()
        };
        let c = s.resolved_cascades();
        assert_eq!(c.len(), GI_MAX_CASCADES);
        assert_eq!(c[0].dims, [GI_MAX_DIM, 4, 32]);
        assert_eq!(
            GiSettings {
                rays_per_probe: 1000,
                ..Default::default()
            }
            .rays(),
            256
        );
        assert_eq!(
            GiSettings {
                rays_per_probe: 100,
                ..Default::default()
            }
            .rays(),
            96
        );
    }

    #[test]
    fn l1_projection_of_constant_and_directional_radiance() {
        let c = project_l1(|_| [0.5, 1.0, 2.0], 256);
        for n in [[0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, -1.0]] {
            let e = eval_l1(&c, n);
            for (k, want) in [0.5, 1.0, 2.0].into_iter().enumerate() {
                assert!((e[k] - want).abs() < 1e-3 * want, "{e:?}");
            }
        }
        // Upper-hemisphere sky (also the sky-visibility term of an open probe over ground):
        // exact (1 + n.y) / 2.
        let c = project_l1(|d| [f32::from(d[1] > 0.0); 3], 256);
        for (n, want) in [
            ([0.0, 1.0, 0.0], 1.0),
            ([0.0, -1.0, 0.0], 0.0),
            ([1.0, 0.0, 0.0], 0.5),
        ] {
            let e = eval_l1(&c, n)[0];
            assert!((e - want).abs() < 0.02, "n {n:?}: {e} vs {want}");
        }
        let c = project_l1(|d| [d[0].max(0.0).powi(8); 3], 256);
        let toward = eval_l1(&c, [1.0, 0.0, 0.0])[0];
        let side = eval_l1(&c, [0.0, 1.0, 0.0])[0];
        let away = eval_l1(&c, [-1.0, 0.0, 0.0])[0];
        assert!(
            toward > side && side > away && away == 0.0,
            "{toward} {side} {away}"
        );
        assert!((side - 1.0 / 18.0).abs() < 0.005, "{side}");
        assert!((toward - (1.0 / 18.0 + 0.1)).abs() < 0.005, "{toward}");
    }

    #[test]
    fn axis_cameras_map_the_box_to_clip_space() {
        let b = VoxelBox {
            min: [-2.0, 1.0, 3.0],
            voxel_m: 0.5,
            dims: [8, 4, 16],
            snap: [0; 3],
        };
        for axis in 0..3 {
            let (m, size) = axis_camera(&b, axis);
            let hi = Vec3::from(b.min) + Vec3::new(4.0, 2.0, 8.0);
            let lo = m.project_point3(Vec3::from(b.min));
            let hi = m.project_point3(hi);
            assert!(
                (lo - Vec3::new(-1.0, -1.0, 0.0)).abs().max_element() < 1e-5,
                "{axis} {lo}"
            );
            assert!(
                (hi - Vec3::new(1.0, 1.0, 1.0)).abs().max_element() < 1e-5,
                "{axis} {hi}"
            );
            assert_eq!(size[0] * size[1] * b.dims[axis], 8 * 4 * 16);
        }
    }
}
