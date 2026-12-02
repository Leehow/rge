//! Surface weathering and projected box decals (docs/08 §8.3e).
//!
//! Both are data: [`Weathering`] (world-space height/cavity grime, moss on up-facing surfaces,
//! wetness with puddles) and a [`DecalSet`] (atlas layers + oriented boxes). Everything is off by
//! default; with an empty [`Surface`] the material shaders return before touching anything, so
//! scenes that do not opt in render bit-for-bit as before.
//!
//! Decals follow ADR-018 (forward + thin prepass): the boxes are projected onto the prepass
//! depth by a compute pass that bins them into 16×16-pixel tiles (each tile's prepass depth range
//! is a frustum slab; boxes overlapping it are listed, at most [`MAX_DECALS_PER_TILE`]), and the
//! forward main pass of every opaque material (models, primitive boxes, terrain) walks its tile's
//! list, transforms the pixel's world position into each box and samples the atlas there.
use super::*;
use agf_core::mesh::Image;
use std::hash::{Hash, Hasher};

/// Receiver bit: terrain (mesh and chunked near field).
pub const RECEIVE_TERRAIN: u32 = 1;
/// Receiver bit: models and primitive boxes.
pub const RECEIVE_MODELS: u32 = 2;
/// Screen tile edge in pixels for the decal lists.
pub const DECAL_TILE_PX: u32 = 16;
/// u32 slots per tile (count + indices).
const TILE_STRIDE: u32 = 16;
/// Decals one tile can list (the rest of a crowded tile is dropped in priority order).
pub const MAX_DECALS_PER_TILE: u32 = TILE_STRIDE - 1;
/// Minimum projected diameter in pixels for a decal to survive CPU culling.
const MIN_DECAL_SCREEN_PX: f32 = 8.0;
/// Decals surviving CPU culling per frame (bitmask size in the tile pass).
pub const MAX_VISIBLE_DECALS: usize = 4096;

/// Height + cavity grime: darkens and desaturates low, concave and occluded areas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grime {
    /// 0 = off .. 1 = full.
    pub strength: f32,
    /// Grime fades out this far above the receiving object's base (models only; 0 = no height term).
    pub height_m: f32,
    /// Linear multiply colour at full grime.
    pub color: [f32; 3],
    /// Fraction of the colour that is lost at full grime.
    pub desaturate: f32,
    /// Weight of the prepass curvature cavity term (needs the prepass; computed with GTAO).
    pub cavity: f32,
    /// Weight of `1 - ambient occlusion` (material AO × screen AO).
    pub occlusion: f32,
    /// World-space scale of the breakup noise (metres).
    pub noise_scale_m: f32,
    /// 0 = smooth gradient .. 1 = fully noise-modulated edge.
    pub noise: f32,
    pub receivers: u32,
}
impl Default for Grime {
    fn default() -> Self {
        Self {
            strength: 0.0,
            height_m: 1.0,
            color: [0.55, 0.5, 0.44],
            desaturate: 0.35,
            cavity: 0.8,
            occlusion: 0.5,
            noise_scale_m: 1.6,
            noise: 0.6,
            receivers: RECEIVE_MODELS,
        }
    }
}

/// Moss on up-facing surfaces, broken up by world-space noise (more in cavities).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moss {
    pub strength: f32,
    /// Geometric normal Y where moss starts (fully grown at `full_up` or the legacy midpoint to 1).
    pub min_up: f32,
    pub color: [f32; 3],
    pub roughness: f32,
    pub noise_scale_m: f32,
    /// Fraction of eligible surface covered (0..1).
    pub coverage: f32,
    /// Optional normal-Y upper edge for full moss (`cos(max_slope_deg - slope_blend_deg)`);
    /// `<= 0.0` keeps the legacy `mix(min_up, 1.0, 0.45)` ramp.
    pub full_up: f32,
    /// World-space slope-threshold noise amplitude (degrees; 0 = off).
    pub slope_noise_deg: f32,
    /// Coverage transition feather width (default 0.18).
    pub edge_softness: f32,
    pub receivers: u32,
}
impl Default for Moss {
    fn default() -> Self {
        Self {
            strength: 0.0,
            min_up: 0.55,
            color: [0.09, 0.13, 0.04],
            roughness: 0.9,
            noise_scale_m: 0.9,
            coverage: 0.45,
            full_up: 0.0,
            slope_noise_deg: 0.0,
            edge_softness: 0.18,
            receivers: RECEIVE_MODELS,
        }
    }
}

/// Wet surfaces (darker albedo, lower roughness) and standing water on flat ground.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wetness {
    /// 0 = dry .. 1 = soaked, on every receiver.
    pub amount: f32,
    /// Fraction of flat receiver area under puddles (0 = none).
    pub puddle_coverage: f32,
    pub puddle_scale_m: f32,
    /// Steepest slope that holds water (degrees).
    pub puddle_max_slope_deg: f32,
    pub receivers: u32,
    pub puddle_receivers: u32,
}
impl Default for Wetness {
    fn default() -> Self {
        Self {
            amount: 0.0,
            puddle_coverage: 0.0,
            puddle_scale_m: 5.0,
            puddle_max_slope_deg: 6.0,
            receivers: RECEIVE_MODELS | RECEIVE_TERRAIN,
            puddle_receivers: RECEIVE_TERRAIN,
        }
    }
}

/// Bounded, distance-faded parallax occlusion mapping for height-mapped scanned ground layers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Parallax {
    /// Relief depth in metres (`0.0` = off).
    pub scale_m: f32,
    /// `[start_m, end_m]` view distance over which relief fades to zero.
    pub fade_m: [f32; 2],
    /// Maximum linear search steps (`2..=16`).
    pub steps: u32,
}
impl Default for Parallax {
    fn default() -> Self {
        Self {
            scale_m: 0.0,
            fade_m: [10.0, 24.0],
            steps: 6,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Weathering {
    pub grime: Grime,
    pub moss: Moss,
    pub wetness: Wetness,
    pub parallax: Parallax,
    /// Integration terms for imported/generated models and kit pieces (ADR-030).
    pub growth: Growth,
}

/// Growth that ties models into their site (ADR-030): moss on north faces as well as up faces,
/// vertical rain streaks on steep surfaces (deeper where occluded), and large-scale albedo
/// variation so a wall is not one flat colour. All world-space; no per-asset authoring.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Growth {
    /// 0..1: how much north-facing (-Z) steep surfaces grow moss like up-facing ones.
    pub north: f32,
    /// 0..1 darkening of the vertical rain streaks.
    pub streaks: f32,
    pub streak_scale_m: f32,
    /// 0..1 amplitude of the large-scale albedo variation.
    pub variation: f32,
    pub variation_scale_m: f32,
}
impl Weathering {
    pub fn is_active(&self) -> bool {
        self.grime.strength > 0.0
            || self.moss.strength > 0.0
            || self.growth.streaks > 0.0
            || self.growth.variation > 0.0
            || self.wetness.amount > 0.0
            || self.wetness.puddle_coverage > 0.0
            || self.parallax.scale_m > 0.0
    }
    fn needs_cavity(&self) -> bool {
        self.grime.strength > 0.0 && self.grime.cavity > 0.0
    }
}

/// How a decal combines with the surface albedo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DecalBlend {
    /// `mix(albedo, decal × tint, alpha)`.
    #[default]
    Alpha,
    /// `albedo × mix(1, decal × tint, alpha)` (stains, damp).
    Multiply,
}

/// One projected box decal. The box is `center ± axes[i] * half_size[i]`; the atlas is mapped
/// on local X (u, left to right) and Y (v, top to bottom) and projected along local Z, which
/// points out of the receiving surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Decal {
    pub center: [f32; 3],
    /// Orthonormal box axes (X = u, Y = up in the image, Z = projection axis out of the surface).
    pub axes: [[f32; 3]; 3],
    pub half_size: [f32; 3],
    pub layer: u32,
    pub tint: [f32; 3],
    pub opacity: f32,
    pub blend: DecalBlend,
    /// Surfaces whose normal is within `[0]` degrees of the axis get the full decal, fading to
    /// nothing at `[1]` degrees.
    pub angle_fade_deg: [f32; 2],
    /// Fade out between these view distances (metres); also the CPU cull distance.
    pub distance_fade_m: [f32; 2],
    /// How much the layer's roughness replaces the surface roughness (0..1).
    pub roughness_weight: f32,
    /// Strength of the layer's normal detail (0 = keep the surface normal).
    pub normal_weight: f32,
    /// Wetness the decal adds under its alpha (0..1).
    pub wetness: f32,
    /// Fraction of the width over which the decal fades out at its left/right box edges (0 = hard
    /// edge; masks that tile horizontally need it so neighbours blend instead of seaming).
    pub edge_fade: f32,
    pub receivers: u32,
    /// When true on terrain receivers, fade out where the road layer weight drops (e.g. grass).
    pub road_only: bool,
}
impl Default for Decal {
    fn default() -> Self {
        Self {
            center: [0.0; 3],
            axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            half_size: [0.5; 3],
            layer: 0,
            tint: [1.0; 3],
            opacity: 1.0,
            blend: DecalBlend::Alpha,
            angle_fade_deg: [55.0, 80.0],
            distance_fade_m: [60.0, 90.0],
            roughness_weight: 1.0,
            normal_weight: 0.5,
            wetness: 0.0,
            edge_fade: 0.1,
            receivers: RECEIVE_MODELS | RECEIVE_TERRAIN,
            road_only: false,
        }
    }
}

/// One atlas layer: `albedo` = sRGB colour + linear alpha; `aux` = tangent normal XY (0..1
/// encoded) in RG, roughness in B, roughness weight in A. Every layer has the atlas size.
#[derive(Clone, Debug)]
pub struct DecalLayer {
    pub albedo: Arc<Image>,
    pub aux: Arc<Image>,
}

/// Texture-array atlas (one layer per entry, so mips never bleed between entries).
#[derive(Clone, Debug)]
pub struct DecalAtlas {
    pub layers: Vec<DecalLayer>,
}

#[derive(Clone, Debug)]
pub struct DecalSet {
    pub atlas: Arc<DecalAtlas>,
    /// Applied in order (later decals over earlier ones).
    pub decals: Vec<Decal>,
}

/// Surface settings attached to the renderer (`Renderer::set_surface`).
#[derive(Clone, Debug, Default)]
pub struct Surface {
    pub weathering: Weathering,
    pub decals: Option<Arc<DecalSet>>,
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct SurfaceGpu {
    flags: [u32; 4],
    grime: [f32; 4],
    grime_color: [f32; 4],
    grime_noise: [f32; 4],
    moss: [f32; 4],
    moss_color: [f32; 4],
    wet: [f32; 4],
    receivers: [u32; 4],
    parallax: [f32; 4],
    /// x north-face moss, y streak darkening, z 1 / streak scale m, w variation amplitude.
    growth: [f32; 4],
    /// x 1 / variation scale m, y moss full_up (0 = legacy), z moss slope_noise_rad, w moss edge_softness.
    growth2: [f32; 4],
}
const _: () = assert!(size_of::<SurfaceGpu>() == 176);

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct DecalGpu {
    rows: [[f32; 4]; 3],
    axis_layer: [f32; 4],
    tint: [f32; 4],
    fade: [f32; 4],
    look: [f32; 4],
    bits: [u32; 4],
}
const _: () = assert!(size_of::<DecalGpu>() == 128);

impl DecalGpu {
    fn from_decal(d: &Decal) -> Self {
        let c = glam::Vec3::from(d.center);
        let rows = std::array::from_fn(|i| {
            let a = glam::Vec3::from(d.axes[i]).normalize_or_zero();
            let inv = 0.5 / d.half_size[i].max(1e-4);
            let r = a * inv;
            [r.x, r.y, r.z, -r.dot(c)]
        });
        let z = glam::Vec3::from(d.axes[2]).normalize_or(glam::Vec3::Y);
        let [a0, a1] = d.angle_fade_deg;
        Self {
            rows,
            axis_layer: [z.x, z.y, z.z, d.layer as f32],
            tint: [d.tint[0], d.tint[1], d.tint[2], d.opacity.clamp(0.0, 1.0)],
            fade: [
                a0.to_radians().cos(),
                a1.max(a0 + 0.5).to_radians().cos(),
                d.distance_fade_m[0],
                d.distance_fade_m[1].max(d.distance_fade_m[0] + 0.01),
            ],
            look: [
                f32::from(d.blend == DecalBlend::Multiply),
                d.roughness_weight.clamp(0.0, 1.0),
                d.normal_weight.max(0.0),
                d.wetness.clamp(0.0, 1.0),
            ],
            bits: [
                d.receivers,
                d.edge_fade.clamp(1e-4, 0.5).to_bits(),
                u32::from(d.road_only),
                0,
            ],
        }
    }
}

impl Decal {
    /// Bounding sphere radius.
    fn radius(&self) -> f32 {
        glam::Vec3::from(self.half_size).length()
    }
}

/// Decals the camera can see within their fade distance and above the minimum screen-size
/// threshold, in set order (CPU cull before the GPU tile pass). Pure function so it is
/// unit-testable.
pub(crate) fn cull_decals(
    decals: &[Decal],
    clip: glam::Mat4,
    eye: glam::Vec3,
    viewport_h_px: f32,
) -> Vec<u32> {
    let planes = frustum_planes(clip);
    let proj_y = clip.row(1).truncate().length();
    let mut out = Vec::new();
    for (i, d) in decals.iter().enumerate() {
        let c = glam::Vec3::from(d.center);
        let r = d.radius();
        let dist = c.distance(eye);
        if dist - r > d.distance_fade_m[1] {
            continue;
        }
        if viewport_h_px > 0.0 && proj_y > 0.0 && dist > r {
            let screen_diam_px = (r / dist) * proj_y * viewport_h_px;
            if screen_diam_px < MIN_DECAL_SCREEN_PX {
                continue;
            }
        }
        if planes.iter().any(|p| p.truncate().dot(c) + p.w < -r) {
            continue;
        }
        out.push(i as u32);
        if out.len() >= MAX_VISIBLE_DECALS {
            break;
        }
    }
    out
}

/// Normalised clip planes (Gribb–Hartmann), 0..1 depth.
fn frustum_planes(m: glam::Mat4) -> [glam::Vec4; 6] {
    let r = [m.row(0), m.row(1), m.row(2), m.row(3)];
    let ps = [
        r[3] + r[0],
        r[3] - r[0],
        r[3] + r[1],
        r[3] - r[1],
        r[2],
        r[3] - r[2],
    ];
    ps.map(|p| p / p.truncate().length().max(1e-12))
}

/// GPU state of the decal path: the tile compute pass and the culled index list. The buffers and
/// atlas views the material shaders read live in `Lights` (lighting bind group, bindings 12–17).
pub(crate) struct SurfacePass {
    pipeline: w::ComputePipeline,
    visible: w::Buffer,
    visible_cap: usize,
    group: Option<w::BindGroup>,
    /// Inputs `group` was built from (prepass depth view id, buffer generations).
    group_key: Option<(usize, u64)>,
    uploaded_set: Option<std::sync::Weak<DecalSet>>,
    uploaded_atlas: Option<std::sync::Weak<DecalAtlas>>,
    last_visible: Vec<u32>,
    tiles: [u32; 2],
    last_uniform: Option<SurfaceGpu>,
    generation: u64,
}

fn storage(d: &w::Device, label: &str, bytes: u64) -> w::Buffer {
    d.create_buffer(&w::BufferDescriptor {
        label: Some(label),
        size: bytes.max(16),
        usage: w::BufferUsages::STORAGE | w::BufferUsages::COPY_DST | w::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    })
}

/// Placeholder resources the lighting group binds while no decal set is attached.
pub(crate) struct SurfaceBindings {
    pub uniform: w::Buffer,
    pub decals: w::Buffer,
    pub tiles: w::Buffer,
    pub albedo: w::TextureView,
    pub aux: w::TextureView,
    pub sampler: w::Sampler,
}

/// Lighting-group layout entries of the surface data (bindings 12-17; 11 is the GI resolve).
pub(crate) fn light_entries(entry: impl Fn(u32, w::BindingType) -> w::BindGroupLayoutEntry) -> [w::BindGroupLayoutEntry; 6] {
    let uniform = w::BindingType::Buffer { ty: w::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None };
    let storage = w::BindingType::Buffer { ty: w::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None };
    let array = w::BindingType::Texture {
        sample_type: w::TextureSampleType::Float { filterable: true },
        view_dimension: w::TextureViewDimension::D2Array,
        multisampled: false,
    };
    [
        entry(12, uniform),
        entry(13, storage),
        entry(14, storage),
        entry(15, array),
        entry(16, array),
        entry(17, w::BindingType::Sampler(w::SamplerBindingType::Filtering)),
    ]
}

impl SurfaceBindings {
    /// Bind-group entries matching [`light_entries`].
    pub fn group_entries(&self) -> [w::BindGroupEntry<'_>; 6] {
        [
            w::BindGroupEntry { binding: 12, resource: self.uniform.as_entire_binding() },
            w::BindGroupEntry { binding: 13, resource: self.decals.as_entire_binding() },
            w::BindGroupEntry { binding: 14, resource: self.tiles.as_entire_binding() },
            w::BindGroupEntry { binding: 15, resource: w::BindingResource::TextureView(&self.albedo) },
            w::BindGroupEntry { binding: 16, resource: w::BindingResource::TextureView(&self.aux) },
            w::BindGroupEntry { binding: 17, resource: w::BindingResource::Sampler(&self.sampler) },
        ]
    }

    pub fn new(d: &w::Device, q: &w::Queue) -> Self {
        let uniform = d.create_buffer_init(&w::util::BufferInitDescriptor {
            label: Some("surface uniform"),
            contents: bytemuck::bytes_of(&SurfaceGpu::zeroed()),
            usage: w::BufferUsages::UNIFORM | w::BufferUsages::COPY_DST,
        });
        let one = |rgba: [u8; 4]| Image {
            width: 1,
            height: 1,
            rgba: rgba.to_vec(),
        };
        let albedo = mips::upload_array(
            d,
            q,
            &[&one([255, 255, 255, 0])],
            Format::Rgba8UnormSrgb,
            mips::MipKind::Srgb,
            "decal albedo placeholder",
        );
        let aux = mips::upload_array(
            d,
            q,
            &[&one([128, 128, 255, 0])],
            Format::Rgba8Unorm,
            mips::MipKind::Linear,
            "decal aux placeholder",
        );
        Self {
            uniform,
            decals: storage(d, "decals placeholder", size_of::<DecalGpu>() as u64),
            tiles: storage(d, "decal tiles placeholder", 16),
            albedo,
            aux,
            sampler: d.create_sampler(&w::SamplerDescriptor {
                label: Some("decal atlas"),
                address_mode_u: w::AddressMode::ClampToEdge,
                address_mode_v: w::AddressMode::ClampToEdge,
                mag_filter: w::FilterMode::Linear,
                min_filter: w::FilterMode::Linear,
                mipmap_filter: w::MipmapFilterMode::Linear,
                anisotropy_clamp: 16,
                ..Default::default()
            }),
        }
    }
}

/// What the frame uses (after ablation and mode checks).
#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) struct SurfaceActive {
    pub decals: bool,
    pub weathering: bool,
}
impl SurfaceActive {
    pub fn needs_prepass(&self, surface: &Surface) -> bool {
        self.decals || self.cavity(surface)
    }
    pub fn cavity(&self, surface: &Surface) -> bool {
        self.weathering && surface.weathering.needs_cavity()
    }
}

impl SurfacePass {
    pub fn new(d: &w::Device, cache: Option<&w::PipelineCache>) -> Self {
        let module = d.create_shader_module(w::ShaderModuleDescriptor {
            label: Some("decal tiles"),
            source: w::ShaderSource::Wgsl(
                crate::shader_hot::cold_source(crate::shader_hot::ShaderUnit::Surface)
                    .into_single_source()
                    .into(),
            ),
        });
        let pipeline = d.create_counted_compute_pipeline(&w::ComputePipelineDescriptor {
            label: Some("decal tiles"),
            layout: None,
            module: &module,
            entry_point: Some("build_tiles"),
            compilation_options: Default::default(),
            cache,
        });
        Self {
            pipeline,
            visible: storage(d, "visible decals", 4 * (1 + 256)),
            visible_cap: 256,
            group: None,
            group_key: None,
            uploaded_set: None,
            uploaded_atlas: None,
            last_visible: Vec::new(),
            tiles: [0, 0],
            last_uniform: None,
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
        self.pipeline = d.create_counted_compute_pipeline(&w::ComputePipelineDescriptor {
            label: Some("decal tiles"),
            layout: None,
            module,
            entry_point: Some("build_tiles"),
            compilation_options: Default::default(),
            cache,
        });
        self.group = None;
        self.group_key = None;
    }

    /// Reset cross-frame decal cull/uniform/bind-group caches for a brand-new resident request,
    /// retiring weak handles for dropped decal sets while keeping live sets resident (ABA-safe).
    pub fn reset_for_new_request(&mut self, q: &w::Queue) {
        if self.uploaded_set.as_ref().is_some_and(|w| w.strong_count() == 0) {
            self.uploaded_set = None;
        }
        if self.uploaded_atlas.as_ref().is_some_and(|w| w.strong_count() == 0) {
            self.uploaded_atlas = None;
        }
        self.last_visible.clear();
        q.write_buffer(&self.visible, 0, bytemuck::bytes_of(&0u32));
        self.last_uniform = None;
        self.group = None;
        self.group_key = None;
    }

    /// Upload the decal set (atlas + boxes) and size the tile list for `size`. Returns true when
    /// a buffer or view in `bindings` was replaced (the lighting groups must be rebuilt).
    pub fn prepare(
        &mut self,
        d: &w::Device,
        q: &w::Queue,
        bindings: &mut SurfaceBindings,
        set: &Arc<DecalSet>,
        size: [u32; 2],
    ) -> bool {
        let mut changed = false;
        let same_atlas = self
            .uploaded_atlas
            .as_ref()
            .is_some_and(|w| w.strong_count() > 0 && w.as_ptr() == Arc::as_ptr(&set.atlas));
        if !same_atlas && !set.atlas.layers.is_empty() {
            let albedo: Vec<&Image> = set.atlas.layers.iter().map(|l| &*l.albedo).collect();
            let aux: Vec<&Image> = set.atlas.layers.iter().map(|l| &*l.aux).collect();
            bindings.albedo = mips::upload_array(
                d,
                q,
                &albedo,
                Format::Rgba8UnormSrgb,
                mips::MipKind::Srgb,
                "decal albedo atlas",
            );
            bindings.aux = mips::upload_array(
                d,
                q,
                &aux,
                Format::Rgba8Unorm,
                mips::MipKind::Linear,
                "decal aux atlas",
            );
            self.uploaded_atlas = Some(Arc::downgrade(&set.atlas));
            changed = true;
        }
        let same_set = self
            .uploaded_set
            .as_ref()
            .is_some_and(|w| w.strong_count() > 0 && w.as_ptr() == Arc::as_ptr(set));
        if !same_set {
            let gpu: Vec<DecalGpu> = set.decals.iter().map(DecalGpu::from_decal).collect();
            bindings.decals = d.create_buffer_init(&w::util::BufferInitDescriptor {
                label: Some("decals"),
                contents: if gpu.is_empty() {
                    bytemuck::bytes_of(&ZERO_DECAL)
                } else {
                    bytemuck::cast_slice(&gpu)
                },
                usage: w::BufferUsages::STORAGE,
            });
            self.uploaded_set = Some(Arc::downgrade(set));
            self.last_visible.clear();
            q.write_buffer(&self.visible, 0, bytemuck::bytes_of(&0u32));
            changed = true;
        }
        let tiles = size.map(|v| v.div_ceil(DECAL_TILE_PX));
        if self.tiles != tiles {
            bindings.tiles = storage(
                d,
                "decal tile lists",
                u64::from(tiles[0] * tiles[1] * TILE_STRIDE) * 4,
            );
            self.tiles = tiles;
            changed = true;
        }
        if changed {
            self.generation += 1;
        }
        changed
    }

    /// CPU frustum/distance/screen-size cull into the visible list (re-uploaded only when it changes).
    pub fn cull(
        &mut self,
        d: &w::Device,
        q: &w::Queue,
        set: &DecalSet,
        clip: glam::Mat4,
        eye: glam::Vec3,
        viewport_h_px: f32,
    ) {
        let visible = cull_decals(&set.decals, clip, eye, viewport_h_px);
        if visible == self.last_visible {
            return;
        }
        if visible.len() > self.visible_cap {
            self.visible_cap = visible.len().next_power_of_two();
            self.visible = storage(d, "visible decals", 4 * (1 + self.visible_cap as u64));
            self.generation += 1;
        }
        let mut data = Vec::with_capacity(visible.len() + 1);
        data.push(visible.len() as u32);
        data.extend_from_slice(&visible);
        q.write_buffer(&self.visible, 0, bytemuck::cast_slice(&data));
        self.last_visible = visible;
    }

    /// Bin the visible decals into the tile lists from the prepass depth.
    #[allow(clippy::too_many_arguments)]
    pub fn encode_tiles(
        &mut self,
        d: &w::Device,
        enc: &mut w::CommandEncoder,
        bindings: &SurfaceBindings,
        camera: &w::Buffer,
        realism_uniform: &w::Buffer,
        depth: &w::TextureView,
        mut profiler: Option<&mut super::timing::PassProfiler>,
    ) {
        let key = (depth as *const _ as usize, self.generation);
        if self.group_key != Some(key) {
            let entry = |binding, resource| w::BindGroupEntry { binding, resource };
            self.group = Some(d.create_bind_group(&w::BindGroupDescriptor {
                label: Some("decal tiles"),
                layout: &self.pipeline.get_bind_group_layout(0),
                entries: &[
                    entry(0, camera.as_entire_binding()),
                    entry(1, realism_uniform.as_entire_binding()),
                    entry(2, w::BindingResource::TextureView(depth)),
                    entry(3, bindings.uniform.as_entire_binding()),
                    entry(4, bindings.decals.as_entire_binding()),
                    entry(5, self.visible.as_entire_binding()),
                    entry(6, bindings.tiles.as_entire_binding()),
                ],
            }));
            super::gpu_profile::record_bind_group_create();
            self.group_key = Some(key);
        }
        let scope = profiler.as_mut().and_then(|p| p.scope("decal_tiles"));
        let mut pass = enc.begin_compute_pass(&w::ComputePassDescriptor {
            label: Some("decal tiles"),
            timestamp_writes: profiler.as_ref().and_then(|p| p.compute_writes(scope)),
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, self.group.as_ref().unwrap(), &[]);
        pass.dispatch_workgroups(self.tiles[0], self.tiles[1], 1);
    }

    /// Per-frame surface uniform (skipped when unchanged).
    pub fn write_uniform(
        &mut self,
        q: &w::Queue,
        bindings: &SurfaceBindings,
        surface: &Surface,
        active: SurfaceActive,
    ) {
        let g = &surface.weathering.grime;
        let self_growth = surface.weathering.growth;
        let m = &surface.weathering.moss;
        let wt = &surface.weathering.wetness;
        let p = &surface.weathering.parallax;
        let inv = |s: f32| 1.0 / s.max(1e-3);
        let gpu = SurfaceGpu {
            flags: [
                u32::from(active.decals),
                u32::from(active.weathering),
                self.tiles[0],
                self.tiles[1],
            ],
            grime: [
                g.strength.clamp(0.0, 1.0),
                g.height_m.max(0.0),
                g.cavity.max(0.0),
                g.occlusion.max(0.0),
            ],
            grime_color: [
                g.color[0],
                g.color[1],
                g.color[2],
                g.desaturate.clamp(0.0, 1.0),
            ],
            grime_noise: [inv(g.noise_scale_m), g.noise.clamp(0.0, 1.0), 0.0, 0.0],
            moss: [
                m.strength.clamp(0.0, 1.0),
                m.min_up.clamp(-1.0, 0.999),
                inv(m.noise_scale_m),
                m.coverage.clamp(0.0, 1.0),
            ],
            moss_color: [
                m.color[0],
                m.color[1],
                m.color[2],
                m.roughness.clamp(0.04, 1.0),
            ],
            wet: [
                wt.amount.clamp(0.0, 1.0),
                wt.puddle_coverage.clamp(0.0, 1.0),
                inv(wt.puddle_scale_m),
                wt.puddle_max_slope_deg.clamp(0.0, 89.0).to_radians().cos(),
            ],
            receivers: [g.receivers, m.receivers, wt.receivers, wt.puddle_receivers],
            parallax: [
                p.scale_m.clamp(0.0, 0.25),
                p.fade_m[0].max(0.0),
                p.fade_m[1].max(p.fade_m[0] + 0.1),
                p.steps.clamp(2, 16) as f32,
            ],
            growth: [
                self_growth.north.clamp(0.0, 1.0),
                self_growth.streaks.clamp(0.0, 1.0),
                inv(self_growth.streak_scale_m),
                self_growth.variation.clamp(0.0, 1.0),
            ],
            growth2: [
                inv(self_growth.variation_scale_m),
                m.full_up.clamp(0.0, 1.0),
                m.slope_noise_deg.clamp(0.0, 45.0).to_radians(),
                m.edge_softness.clamp(0.01, 1.0),
            ],
        };
        if self.last_uniform != Some(gpu) {
            q.write_buffer(&bindings.uniform, 0, bytemuck::bytes_of(&gpu));
            self.last_uniform = Some(gpu);
        }
    }
}

/// Per-frame decal overlap diagnostics (computed from the tile lists + prepass depth).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DecalOverlapStats {
    pub visible_decals: usize,
    pub tile_max: u32,
    pub tile_mean: f32,
    pub pixel_max: u32,
    pub pixel_mean_all: f32,
    pub pixel_mean_covered: f32,
    pub covered_fraction: f32,
}

impl SurfacePass {
    /// Read back the decal tile list + prepass depth and compute exact per-tile and per-pixel
    /// overlapping decal counts for the last rendered frame (diagnostic use; not called per frame).
    pub(crate) fn read_overlap_stats(
        &self,
        gpu: &Graphics,
        bindings: &SurfaceBindings,
        set: &DecalSet,
        depth_tex: &w::Texture,
        render_size: [u32; 2],
        inv_vp: glam::Mat4,
    ) -> Result<DecalOverlapStats> {
        let [tw, th] = self.tiles;
        if tw == 0 || th == 0 {
            return Ok(DecalOverlapStats::default());
        }
        let tile_words = (tw * th * TILE_STRIDE) as usize;
        let tile_bytes = (tile_words * 4) as u64;
        let tile_rb = gpu.device.create_buffer(&w::BufferDescriptor {
            label: Some("decal tiles readback"),
            size: tile_bytes,
            usage: w::BufferUsages::COPY_DST | w::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let [w_px, h_px] = render_size;
        let row_bytes = (w_px * 4).div_ceil(w::COPY_BYTES_PER_ROW_ALIGNMENT)
            * w::COPY_BYTES_PER_ROW_ALIGNMENT;
        let depth_bytes = u64::from(row_bytes) * u64::from(h_px);
        let depth_rb = gpu.device.create_buffer(&w::BufferDescriptor {
            label: Some("decal depth readback"),
            size: depth_bytes,
            usage: w::BufferUsages::COPY_DST | w::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        enc.copy_buffer_to_buffer(&bindings.tiles, 0, &tile_rb, 0, tile_bytes);
        enc.copy_texture_to_buffer(
            w::TexelCopyTextureInfo {
                texture: depth_tex,
                mip_level: 0,
                origin: w::Origin3d::ZERO,
                aspect: w::TextureAspect::DepthOnly,
            },
            w::TexelCopyBufferInfo {
                buffer: &depth_rb,
                layout: w::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row_bytes),
                    rows_per_image: Some(h_px),
                },
            },
            w::Extent3d {
                width: w_px,
                height: h_px,
                depth_or_array_layers: 1,
            },
        );
        let ticket = gpu.queue.submit([enc.finish()]);
        let (tx1, rx1) = mpsc::channel();
        let (tx2, rx2) = mpsc::channel();
        tile_rb
            .slice(..)
            .map_async(w::MapMode::Read, move |r| {
                let _ = tx1.send(r);
            });
        depth_rb
            .slice(..)
            .map_async(w::MapMode::Read, move |r| {
                let _ = tx2.send(r);
            });
        gpu.wait(ticket)?;
        rx1.recv_timeout(Duration::from_secs(10))??;
        rx2.recv_timeout(Duration::from_secs(10))??;
        let tiles_data: Vec<u32> = {
            let m = tile_rb.slice(..).get_mapped_range()?;
            bytemuck::cast_slice(&m).to_vec()
        };
        let depth_data: Vec<u8> = {
            let m = depth_rb.slice(..).get_mapped_range()?;
            m.to_vec()
        };
        tile_rb.unmap();
        depth_rb.unmap();

        let gpu_decals: Vec<DecalGpu> = set.decals.iter().map(DecalGpu::from_decal).collect();
        let num_tiles = (tw * th) as usize;
        let mut tile_max = 0u32;
        let mut tile_sum = 0u64;
        for t in 0..num_tiles {
            let c = tiles_data[t * TILE_STRIDE as usize].min(MAX_DECALS_PER_TILE);
            tile_max = tile_max.max(c);
            tile_sum += u64::from(c);
        }
        let mut pixel_max = 0u32;
        let mut pixel_sum = 0u64;
        let mut non_sky = 0u64;
        let mut covered = 0u64;
        let stride_row = row_bytes as usize;
        let wf = w_px as f32;
        let hf = h_px as f32;
        for y in 0..h_px {
            let ty = y / DECAL_TILE_PX;
            let row = &depth_data[y as usize * stride_row..y as usize * stride_row + w_px as usize * 4];
            let depths: &[f32] = bytemuck::cast_slice(row);
            let ndc_y = 1.0 - ((y as f32 + 0.5) / hf) * 2.0;
            for x in 0..w_px {
                let d = depths[x as usize];
                if !(d < 1.0) {
                    continue;
                }
                non_sky += 1;
                let tx = x / DECAL_TILE_PX;
                let base = ((ty * tw + tx) * TILE_STRIDE) as usize;
                let count = tiles_data[base].min(MAX_DECALS_PER_TILE) as usize;
                if count == 0 {
                    continue;
                }
                let ndc_x = ((x as f32 + 0.5) / wf) * 2.0 - 1.0;
                let clip = inv_vp * glam::Vec4::new(ndc_x, ndc_y, d, 1.0);
                if clip.w.abs() <= 1e-6 {
                    continue;
                }
                let p = clip.truncate() / clip.w;
                let mut hit = 0u32;
                for k in 0..count {
                    let idx = tiles_data[base + 1 + k] as usize;
                    if let Some(dg) = gpu_decals.get(idx) {
                        let lx = dg.rows[0][0] * p.x + dg.rows[0][1] * p.y + dg.rows[0][2] * p.z + dg.rows[0][3];
                        let ly = dg.rows[1][0] * p.x + dg.rows[1][1] * p.y + dg.rows[1][2] * p.z + dg.rows[1][3];
                        let lz = dg.rows[2][0] * p.x + dg.rows[2][1] * p.y + dg.rows[2][2] * p.z + dg.rows[2][3];
                        if lx.abs() <= 0.5 && ly.abs() <= 0.5 && lz.abs() <= 0.5 {
                            hit += 1;
                        }
                    }
                }
                if hit > 0 {
                    covered += 1;
                    pixel_max = pixel_max.max(hit);
                    pixel_sum += u64::from(hit);
                }
            }
        }
        Ok(DecalOverlapStats {
            visible_decals: self.last_visible.len(),
            tile_max,
            tile_mean: tile_sum as f32 / num_tiles.max(1) as f32,
            pixel_max,
            pixel_mean_all: pixel_sum as f32 / non_sky.max(1) as f32,
            pixel_mean_covered: if covered > 0 {
                pixel_sum as f32 / covered as f32
            } else {
                0.0
            },
            covered_fraction: covered as f32 / non_sky.max(1) as f32,
        })
    }
}

const ZERO_DECAL: DecalGpu = DecalGpu {
    rows: [[0.0; 4]; 3],
    axis_layer: [0.0; 4],
    tint: [0.0; 4],
    fade: [0.0; 4],
    look: [0.0; 4],
    bits: [0; 4],
};

/// Hash of everything a cached UI viewport frame depends on in the surface settings.
pub(crate) fn surface_key(surface: &Surface, h: &mut impl Hasher) {
    surface
        .decals
        .as_ref()
        .map_or(0, |s| Arc::as_ptr(s) as usize)
        .hash(h);
    format!("{:?}", surface.weathering).hash(h);
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::{Mat4, Vec3};

    #[test]
    fn gpu_rows_map_the_box_to_the_unit_cube() {
        let d = Decal {
            center: [2.0, 1.0, -3.0],
            axes: [[0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]],
            half_size: [1.5, 0.5, 0.25],
            ..Default::default()
        };
        let g = DecalGpu::from_decal(&d);
        let local = |p: Vec3| {
            Vec3::new(
                Vec3::from_slice(&g.rows[0][..3]).dot(p) + g.rows[0][3],
                Vec3::from_slice(&g.rows[1][..3]).dot(p) + g.rows[1][3],
                Vec3::from_slice(&g.rows[2][..3]).dot(p) + g.rows[2][3],
            )
        };
        assert!(local(Vec3::new(2.0, 1.0, -3.0)).length() < 1e-6);
        // +X axis end (world +Z by 1.5) maps to local x = 0.5.
        assert!((local(Vec3::new(2.0, 1.0, -1.5)) - Vec3::new(0.5, 0.0, 0.0)).length() < 1e-5);
        assert!((local(Vec3::new(1.75, 1.5, -3.0)) - Vec3::new(0.0, 0.5, 0.5)).length() < 1e-5);
        assert_eq!(&g.axis_layer[..3], &[-1.0, 0.0, 0.0]);
    }

    #[test]
    fn cull_keeps_visible_decals_in_set_order_and_drops_far_or_behind() {
        let proj = Mat4::perspective_rh(1.0, 1.0, 0.1, 500.0);
        let view = Mat4::look_at_rh(Vec3::ZERO, Vec3::NEG_Z, Vec3::Y);
        let clip = proj * view;
        let at = |z: f32, x: f32| Decal {
            center: [x, 0.0, z],
            ..Default::default()
        };
        let decals = [
            at(-10.0, 0.0),
            at(10.0, 0.0),
            at(-200.0, 0.0),
            at(-20.0, 0.0),
            at(-5.0, 40.0),
        ];
        assert_eq!(cull_decals(&decals, clip, Vec3::ZERO, 1080.0), vec![0, 3]);
    }

    #[test]
    fn cull_drops_tiny_subpixel_decals_by_screen_size() {
        let proj = Mat4::perspective_rh(1.0, 1.0, 0.1, 500.0);
        let view = Mat4::look_at_rh(Vec3::ZERO, Vec3::NEG_Z, Vec3::Y);
        let clip = proj * view;
        let decals = [
            Decal {
                center: [0.0, 0.0, -50.0],
                half_size: [1.5, 1.5, 0.5],
                distance_fade_m: [80.0, 120.0],
                ..Default::default()
            },
            Decal {
                center: [0.0, 0.0, -50.0],
                half_size: [0.05, 0.05, 0.05],
                distance_fade_m: [80.0, 120.0],
                ..Default::default()
            },
        ];
        assert_eq!(cull_decals(&decals, clip, Vec3::ZERO, 1440.0), vec![0]);
    }
}
