//! Volumetric cloud layer (ADR-025, docs/08 §8.3j): a data-driven layer between two altitudes on
//! a spherical planet shell, ray marched at reduced resolution with blue-noise jitter, lit with
//! a short sun march, a three-octave multiple-scattering approximation (Hillaire 2020) with a
//! dual-lobe Henyey-Greenstein phase, Beer-powder and sky-SH ambient, then aerial perspective.
//! The result is accumulated over frames by reprojecting through the cloud distance and
//! composited onto the HDR scene with a depth-aware upsample against the prepass depth, so
//! terrain peaks and models in front of or inside the layer occlude it correctly. An optional
//! 2D shadow map from the same density field darkens everything lit by the sun below the layer.
//!
//! Off by default ([`CloudLayer::enabled`] = false): no pass runs, no texture is allocated and
//! the lighting uniform's cloud-shadow words stay zero, so frames are byte-identical.
use super::*;
use crate::cloud_noise;
use glam::{Mat4, Vec3};

/// Cloud shadow map format (also the placeholder bound by `Lights`).
pub(crate) const SHADOW_FORMAT: Format = Format::R16Float;
const COLOR_FORMAT: Format = Format::Rgba16Float;
const DIST_FORMAT: Format = Format::Rg32Float;
const SHADOW_SIZE: u32 = 512;

/// Data for the volumetric cloud layer (world file `clouds`, see the schema).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CloudLayer {
    pub enabled: bool,
    /// Layer bottom / top above sea level (world Y = 0), metres.
    pub bottom_m: f32,
    pub top_m: f32,
    /// Fraction of the weather map that holds cloud (0..1).
    pub coverage: f32,
    /// Softness of the coverage threshold in weather-map units (0.02..0.5).
    pub coverage_softness: f32,
    /// Extinction per metre at full density (≈ 0.02–0.08 for cumulus).
    pub density: f32,
    /// 0 = stratus, 0.5 = stratocumulus, 1 = cumulus.
    pub cloud_type: f32,
    /// How far the weather map's type channel moves the type around `cloud_type`.
    pub type_variation: f32,
    /// Tile size of the 2D weather map (coverage + type), metres.
    pub weather_scale_m: f32,
    /// Coverage features across one weather tile.
    pub weather_cells: u32,
    /// Tile size of the 3D base-shape noise, metres.
    pub shape_scale_m: f32,
    /// Tile size of the 3D detail-erosion noise, metres.
    pub detail_scale_m: f32,
    /// Erosion of the base shape's edges by the detail noise (0..1).
    pub detail_strength: f32,
    /// Domain warp of the base-shape lookup by the detail noise, as a fraction of its tile (0 = off).
    pub domain_warp: f32,
    /// Optical depth an actor's shadow sphere adds to the clouds' sun ray (0 = actors cast no
    /// shadow on the clouds).
    pub occluder_shadow: f32,
    /// Cloud density fades in over this distance from the camera (0 = off): a camera flying
    /// through the layer sees thinning fog rather than a hard slab.
    pub near_fade_m: f32,
    /// Debug view: 0 = shaded, 1 = sun transmittance alone, 2 = ambient alone.
    pub debug_view: u32,
    /// How much lower cell rims sit than cell cores (0 = flat-topped deck, 0.7 = domes whose
    /// rims reach 30 % of the layer thickness).
    pub dome_relief: f32,
    /// Wind velocity (x, z) in m/s; the whole field translates with time.
    pub wind_m_s: [f32; 2],
    /// Extra translation of the whole field (x, z) in metres, as if the wind had blown that much
    /// longer. Set by the light rig to put the subject in a gap (docs/08 §8.3l); 0 = none.
    pub field_offset_m: [f32; 2],
    pub seed: u32,
    /// Single-scattering albedo (≈ 0.99 for water clouds).
    pub albedo: f32,
    /// Forward / backward Henyey-Greenstein asymmetry and the backward lobe's weight.
    pub phase_g: [f32; 2],
    pub phase_back_weight: f32,
    /// Multiple-scattering octaves `[a, b, c]`: energy, optical-depth and phase attenuation per
    /// octave (Wrenninge / Hillaire 2020); higher octaves also blend toward isotropic by `1 - c^i`.
    pub multi_scatter: [f32; 3],
    /// Number of multiple-scattering octaves (1..8; 3 = the classic approximation). More
    /// octaves brighten back-scatter views toward a thick cloud's near-Lambertian look.
    pub ms_octaves: u32,
    /// Beer-powder darkening of sun-facing edges seen from the shadow side (0..1).
    pub powder: f32,
    /// Sky-SH ambient strength.
    pub ambient: f32,
    /// Maximum primary march steps (adaptive down to half for short paths).
    pub march_steps: u32,
    /// Sun (light) march steps.
    pub light_steps: u32,
    /// Longest view distance marched (metres).
    pub max_distance_m: f32,
    /// March resolution as a fraction of the render width/height (0.5 = quarter pixels).
    pub march_scale: f32,
    /// Weight of the new frame in the temporal accumulation (1 = none).
    pub temporal_blend: f32,
    /// Cast a 2D shadow map onto everything sunlit below the layer.
    pub shadows: bool,
    /// Shadow darkness (0..1, 1 = physical transmittance).
    pub shadow_strength: f32,
    /// Side of the square area around the camera the shadow map covers (metres).
    pub shadow_extent_m: f32,
    /// Turn off the analytic sky's painted cumulus while the volumetric layer is on.
    pub replace_sky_clouds: bool,
    /// Planet radius for the spherical shell (metres).
    pub planet_radius_m: f32,
}

impl Default for CloudLayer {
    fn default() -> Self {
        Self {
            enabled: false,
            bottom_m: 1500.0,
            top_m: 2600.0,
            coverage: 0.5,
            coverage_softness: 0.18,
            density: 0.04,
            cloud_type: 0.5,
            type_variation: 0.5,
            weather_scale_m: 40_000.0,
            weather_cells: 8,
            shape_scale_m: 4_000.0,
            detail_scale_m: 600.0,
            detail_strength: 0.35,
            dome_relief: 0.0,
            domain_warp: 0.0,
            occluder_shadow: 0.0,
            debug_view: 0,
            near_fade_m: 0.0,
            wind_m_s: [6.0, 2.0],
            field_offset_m: [0.0, 0.0],
            seed: 1,
            albedo: 0.99,
            phase_g: [0.75, -0.25],
            phase_back_weight: 0.3,
            multi_scatter: [0.5, 0.5, 0.5],
            ms_octaves: 3,
            powder: 0.5,
            ambient: 1.0,
            march_steps: 64,
            light_steps: 6,
            max_distance_m: 80_000.0,
            march_scale: 0.5,
            temporal_blend: 0.1,
            shadows: true,
            shadow_strength: 0.85,
            shadow_extent_m: 30_000.0,
            replace_sky_clouds: true,
            planet_radius_m: 6_360_000.0,
        }
    }
}

impl CloudLayer {
    /// True when the layer should render (enabled with a positive thickness and coverage).
    pub fn active(&self) -> bool {
        self.enabled && self.top_m > self.bottom_m && self.coverage > 0.0 && self.density > 0.0
    }
    /// Named cost/quality levels (player quality presets, evidence stills): `low` (quarter-res
    /// march, 40 / 4 steps, longer accumulation), `medium` (the defaults: quarter-res, 64 / 6),
    /// `high` (0.75 scale, 96 / 6), `cinematic` (full res, 128 / 8). Only march parameters
    /// change; the look (shape, lighting) stays the same. Unknown names return false.
    pub fn apply_quality(&mut self, level: &str) -> bool {
        let (scale, steps, light, blend) = match level {
            "low" => (0.5, 40, 4, 0.07),
            "medium" => (0.5, 64, 6, 0.1),
            "high" => (0.75, 96, 6, 0.12),
            "cinematic" => (1.0, 128, 8, 0.2),
            _ => return false,
        };
        self.march_scale = scale;
        self.march_steps = steps;
        self.light_steps = light;
        self.temporal_blend = blend;
        true
    }

    /// March target size for a render size.
    pub fn march_size(&self, render: [u32; 2]) -> [u32; 2] {
        let s = self.march_scale.clamp(0.25, 1.0);
        render.map(|v| ((v as f32 * s).ceil() as u32).max(1))
    }
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn remap(v: f32, lo: f32, hi: f32, nlo: f32, nhi: f32) -> f32 {
    nlo + (v - lo) / (hi - lo).max(1e-5) * (nhi - nlo)
}

/// Trilinear, wrapping lookup of an RGBA8 volume at `uvw` (texel centres at `(i + 0.5) / n`).
fn sample3(vol: &[[u8; 4]], n: u32, uvw: Vec3) -> [f32; 4] {
    let n_i = n as i64;
    let p = uvw * n as f32 - Vec3::splat(0.5);
    let i0 = p.floor();
    let f = p - i0;
    let at = |x: i64, y: i64, z: i64| {
        let w = |v: i64| v.rem_euclid(n_i) as usize;
        vol[(w(z) * n as usize + w(y)) * n as usize + w(x)]
    };
    let (x0, y0, z0) = (i0.x as i64, i0.y as i64, i0.z as i64);
    let mut out = [0.0f32; 4];
    for dz in 0..2 {
        for dy in 0..2 {
            for dx in 0..2 {
                let wgt = (if dx == 1 { f.x } else { 1.0 - f.x })
                    * (if dy == 1 { f.y } else { 1.0 - f.y })
                    * (if dz == 1 { f.z } else { 1.0 - f.z });
                let t = at(x0 + dx, y0 + dy, z0 + dz);
                for c in 0..4 {
                    out[c] += wgt * t[c] as f32 / 255.0;
                }
            }
        }
    }
    out
}

fn sample2(map: &[[u8; 4]], n: u32, uv: [f32; 2]) -> [f32; 4] {
    let n_i = n as i64;
    let (px, py) = (uv[0] * n as f32 - 0.5, uv[1] * n as f32 - 0.5);
    let (x0, y0) = (px.floor() as i64, py.floor() as i64);
    let (fx, fy) = (px - px.floor(), py - py.floor());
    let at = |x: i64, y: i64| {
        map[(y.rem_euclid(n_i) as usize) * n as usize + x.rem_euclid(n_i) as usize]
    };
    let mut out = [0.0f32; 4];
    for (dx, dy, w) in [
        (0, 0, (1.0 - fx) * (1.0 - fy)),
        (1, 0, fx * (1.0 - fy)),
        (0, 1, (1.0 - fx) * fy),
        (1, 1, fx * fy),
    ] {
        let t = at(x0 + dx, y0 + dy);
        for c in 0..4 {
            out[c] += w * t[c] as f32 / 255.0;
        }
    }
    out
}

fn height_gradient(h: f32, kind: f32) -> f32 {
    let stratus = smoothstep(0.0, 0.08, h) * (1.0 - smoothstep(0.18, 0.32, h));
    let strato = smoothstep(0.0, 0.14, h) * (1.0 - smoothstep(0.38, 0.62, h));
    let cumulus = smoothstep(0.0, 0.10, h) * (1.0 - smoothstep(0.62, 0.98, h));
    let a = stratus + (strato - stratus) * (kind * 2.0).clamp(0.0, 1.0);
    a + (cumulus - a) * (kind * 2.0 - 1.0).clamp(0.0, 1.0)
}

impl CloudLayer {
    /// CPU estimate of the layer's extinction (per metre) at `p` and time `seconds`: the
    /// shader's base shape + weather + domes without the detail erosion and domain warp, on a
    /// flat layer. For gameplay / camera logic (is the subject behind cloud?), not rendering.
    pub fn density_cpu(&self, p: Vec3, seconds: f32) -> f32 {
        if !self.active() {
            return 0.0;
        }
        let h = (p.y - self.bottom_m) / (self.top_m - self.bottom_m);
        if h <= 0.0 || h >= 1.0 {
            return 0.0;
        }
        let w = p + Vec3::new(
            self.wind_m_s[0] * seconds + self.field_offset_m[0],
            0.0,
            self.wind_m_s[1] * seconds + self.field_offset_m[1],
        );
        let weather_map = cloud_noise::shared_weather(self.seed, self.weather_cells.clamp(1, 64));
        let inv_w = 1.0 / self.weather_scale_m.max(1.0);
        let weather = sample2(
            &weather_map,
            cloud_noise::WEATHER_SIZE,
            [w.x * inv_w, w.z * inv_w],
        );
        let cov = self.coverage.clamp(0.0, 1.0);
        let soft = self.coverage_softness.clamp(0.02, 0.5);
        let cov_local = smoothstep(1.0 - cov - soft, 1.0 - cov + soft, weather[0]);
        let kind = (self.cloud_type + (weather[1] - 0.5) * self.type_variation).clamp(0.0, 1.0);
        let core = ((weather[0] - (1.0 - cov)) / cov.max(0.05)).clamp(0.0, 1.0);
        let top =
            (1.0 - self.dome_relief.clamp(0.0, 0.95)) + self.dome_relief.clamp(0.0, 0.95) * core;
        let hg = height_gradient(h / top.max(0.05), kind);
        if cov_local * hg <= 0.0 {
            return 0.0;
        }
        let noise = cloud_noise::shared_noise(self.seed);
        let base = sample3(
            &noise.base,
            cloud_noise::BASE_SIZE,
            w / self.shape_scale_m.max(1.0),
        );
        let low = base[1] * 0.625 + base[2] * 0.25 + base[3] * 0.125;
        let d = remap(base[0], low - 1.0, 1.0, 0.0, 1.0).clamp(0.0, 1.0) * hg;
        let d = remap(d, 1.0 - cov_local, 1.0, 0.0, 1.0).clamp(0.0, 1.0) * cov_local;
        d * self.density
    }

    /// Optical depth between `a` and `b` (midpoint rule, `steps` samples).
    pub fn optical_depth_cpu(&self, a: Vec3, b: Vec3, seconds: f32, steps: u32) -> f32 {
        let n = steps.max(1);
        let len = a.distance(b) / n as f32;
        (0..n)
            .map(|i| self.density_cpu(a.lerp(b, (i as f32 + 0.5) / n as f32), seconds) * len)
            .sum()
    }
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
struct CloudGpu {
    inv_view_proj: [f32; 16],
    prev_view_proj: [f32; 16],
    eye_time: [f32; 4],
    layer: [f32; 4],
    scales: [f32; 4],
    cover: [f32; 4],
    wind: [f32; 4],
    phase: [f32; 4],
    ms: [f32; 4],
    steps: [f32; 4],
    size: [f32; 4],
    jitter: [f32; 4],
    sun: [f32; 4],
    shadow: [f32; 4],
    ground: [f32; 4],
    viewport: [f32; 4],
    occluders: [[f32; 4]; 4],
    misc: [f32; 4],
    extra: [f32; 4],
}
const _: () = assert!(size_of::<CloudGpu>() == 128 + 20 * 16);

/// Frame inputs the renderer hands the cloud pass.
pub(crate) struct CloudFrame {
    /// Unjittered view-projection of this frame.
    pub view_proj: Mat4,
    pub eye: Vec3,
    pub forward: Vec3,
    pub seconds: f32,
    pub sun: [f32; 3],
    pub ground: [f32; 3],
    /// World viewport size (the HDR target region the world was drawn into).
    pub render: [u32; 2],
    /// World viewport origin in the render target (pixels).
    pub origin: [u32; 2],
    /// Sphere occluders (centre, radius) shadowing the clouds from the sun.
    pub occluders: [[f32; 4]; 4],
}

struct NoiseTextures {
    seed: u32,
    base: w::TextureView,
    detail: w::TextureView,
    blue: w::TextureView,
}

struct Weather {
    key: (u32, u32),
    view: w::TextureView,
}

struct Targets {
    low: [u32; 2],
    full: [u32; 2],
    depth: w::TextureView,
    cur_color: w::TextureView,
    cur_dist: w::TextureView,
    hist_color: [w::TextureView; 2],
    hist_dist: [w::TextureView; 2],
    march_group: w::BindGroup,
    /// `resolve_groups[k]` reads history `1 - k` and writes `k`.
    resolve_groups: [w::BindGroup; 2],
    /// `composite_groups[k]` reads history `k`.
    composite_groups: [w::BindGroup; 2],
}

pub(crate) struct CloudPass {
    march_pipe: w::RenderPipeline,
    resolve_pipe: w::RenderPipeline,
    composite_pipe: w::RenderPipeline,
    shadow_pipe: w::RenderPipeline,
    march_layout: w::BindGroupLayout,
    resolve_layout: w::BindGroupLayout,
    composite_layout: w::BindGroupLayout,
    shadow_layout: w::BindGroupLayout,
    repeat_sampler: w::Sampler,
    clamp_sampler: w::Sampler,
    uniform: w::Buffer,
    shadow_uniform: w::Buffer,
    noise: Option<NoiseTextures>,
    weather: Option<Weather>,
    targets: Option<Targets>,
    shadow_view: Option<w::TextureView>,
    shadow_group: Option<w::BindGroup>,
    frame: u64,
    write: usize,
    history_valid: bool,
    prev_view_proj: Option<Mat4>,
    prev_pose: Option<(Vec3, Vec3)>,
    last_layer: Option<CloudLayer>,
}

fn layout_entry(binding: u32, ty: w::BindingType) -> w::BindGroupLayoutEntry {
    w::BindGroupLayoutEntry {
        binding,
        visibility: w::ShaderStages::FRAGMENT,
        ty,
        count: None,
    }
}

fn tex(dim: w::TextureViewDimension, filterable: bool) -> w::BindingType {
    w::BindingType::Texture {
        sample_type: w::TextureSampleType::Float { filterable },
        view_dimension: dim,
        multisampled: false,
    }
}

const UNIFORM: w::BindingType = w::BindingType::Buffer {
    ty: w::BufferBindingType::Uniform,
    has_dynamic_offset: false,
    min_binding_size: None,
};
const SAMPLER: w::BindingType = w::BindingType::Sampler(w::SamplerBindingType::Filtering);
const DEPTH_TEX: w::BindingType = w::BindingType::Texture {
    sample_type: w::TextureSampleType::Depth,
    view_dimension: w::TextureViewDimension::D2,
    multisampled: false,
};

#[allow(clippy::too_many_arguments)]
fn pass_pipeline(
    d: &w::Device,
    module: &w::ShaderModule,
    fragment: &str,
    layouts: &[Option<&w::BindGroupLayout>],
    targets: &[Option<w::ColorTargetState>],
    cache: Option<&w::PipelineCache>,
) -> w::RenderPipeline {
    let layout = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
        label: Some(fragment),
        bind_group_layouts: layouts,
        immediate_size: 0,
    });
    d.create_counted_render_pipeline(&w::RenderPipelineDescriptor {
        label: Some(fragment),
        layout: Some(&layout),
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
            entry_point: Some(fragment),
            compilation_options: Default::default(),
            targets,
        }),
        multiview_mask: None,
        cache,
    })
}

fn plain(format: Format) -> Option<w::ColorTargetState> {
    Some(w::ColorTargetState {
        format,
        blend: None,
        write_mask: w::ColorWrites::ALL,
    })
}

fn upload_3d(
    d: &w::Device,
    q: &w::Queue,
    size: u32,
    data: &[[u8; 4]],
    label: &str,
) -> w::TextureView {
    d.create_texture_with_data(
        q,
        &w::TextureDescriptor {
            label: Some(label),
            size: w::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: size,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: w::TextureDimension::D3,
            format: Format::Rgba8Unorm,
            usage: Usage::TEXTURE_BINDING,
            view_formats: &[],
        },
        w::util::TextureDataOrder::LayerMajor,
        bytemuck::cast_slice(data),
    )
    .create_view(&Default::default())
}

fn upload_2d(
    d: &w::Device,
    q: &w::Queue,
    size: u32,
    format: Format,
    data: &[u8],
    label: &str,
) -> w::TextureView {
    d.create_texture_with_data(
        q,
        &w::TextureDescriptor {
            label: Some(label),
            size: w::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: w::TextureDimension::D2,
            format,
            usage: Usage::TEXTURE_BINDING,
            view_formats: &[],
        },
        w::util::TextureDataOrder::LayerMajor,
        data,
    )
    .create_view(&Default::default())
}

/// R2 low-discrepancy sequence (Roberts 2018) for the per-frame blue-noise tile offset.
fn r2(frame: u64) -> [f32; 2] {
    let a = [0.754_877_7_f64, 0.569_840_3_f64];
    [
        (0.5 + a[0] * frame as f64).fract() as f32,
        (0.5 + a[1] * frame as f64).fract() as f32,
    ]
}

impl CloudPass {
    pub fn new(d: &w::Device, lights: &lighting::Lights, cache: Option<&w::PipelineCache>) -> Self {
        let module = d.create_shader_module(w::ShaderModuleDescriptor {
            label: Some("volumetric clouds"),
            source: w::ShaderSource::Wgsl(
                crate::shader_hot::cold_source(crate::shader_hot::ShaderUnit::Clouds)
                    .into_single_source()
                    .into(),
            ),
        });
        use w::TextureViewDimension::{D2, D3};
        let mk = |label: &str, entries: &[w::BindGroupLayoutEntry]| {
            d.create_bind_group_layout(&w::BindGroupLayoutDescriptor {
                label: Some(label),
                entries,
            })
        };
        let march_layout = mk(
            "cloud march",
            &[
                layout_entry(0, UNIFORM),
                layout_entry(1, tex(D3, true)),
                layout_entry(2, tex(D3, true)),
                layout_entry(3, tex(D2, true)),
                layout_entry(4, tex(D2, false)),
                layout_entry(5, SAMPLER),
                layout_entry(6, DEPTH_TEX),
            ],
        );
        let resolve_layout = mk(
            "cloud resolve",
            &[
                layout_entry(0, UNIFORM),
                layout_entry(7, tex(D2, false)),
                layout_entry(8, tex(D2, false)),
                layout_entry(9, tex(D2, true)),
                layout_entry(10, tex(D2, false)),
                layout_entry(11, SAMPLER),
            ],
        );
        let composite_layout = mk(
            "cloud composite",
            &[
                layout_entry(0, UNIFORM),
                layout_entry(6, DEPTH_TEX),
                layout_entry(9, tex(D2, true)),
                layout_entry(10, tex(D2, false)),
            ],
        );
        let shadow_layout = mk(
            "cloud shadow",
            &[
                layout_entry(0, UNIFORM),
                layout_entry(1, tex(D3, true)),
                layout_entry(2, tex(D3, true)),
                layout_entry(3, tex(D2, true)),
                layout_entry(5, SAMPLER),
            ],
        );
        let march_pipe = pass_pipeline(
            d,
            &module,
            "march_fs",
            &[Some(&march_layout), Some(&lights.layout)],
            &[plain(COLOR_FORMAT), plain(DIST_FORMAT)],
            cache,
        );
        let resolve_pipe = pass_pipeline(
            d,
            &module,
            "resolve_fs",
            &[Some(&resolve_layout)],
            &[plain(COLOR_FORMAT), plain(DIST_FORMAT)],
            cache,
        );
        // scene * T + L: src = (L, T), colour factors One / SrcAlpha, destination alpha kept.
        let composite_pipe = pass_pipeline(
            d,
            &module,
            "composite_fs",
            &[Some(&composite_layout)],
            &[Some(w::ColorTargetState {
                format: LINEAR,
                blend: Some(w::BlendState {
                    color: w::BlendComponent {
                        src_factor: w::BlendFactor::One,
                        dst_factor: w::BlendFactor::SrcAlpha,
                        operation: w::BlendOperation::Add,
                    },
                    alpha: w::BlendComponent {
                        src_factor: w::BlendFactor::Zero,
                        dst_factor: w::BlendFactor::One,
                        operation: w::BlendOperation::Add,
                    },
                }),
                write_mask: w::ColorWrites::ALL,
            })],
            cache,
        );
        let shadow_pipe = pass_pipeline(
            d,
            &module,
            "shadow_fs",
            &[Some(&shadow_layout)],
            &[plain(SHADOW_FORMAT)],
            cache,
        );
        let repeat_sampler = d.create_sampler(&w::SamplerDescriptor {
            label: Some("cloud noise"),
            address_mode_u: w::AddressMode::Repeat,
            address_mode_v: w::AddressMode::Repeat,
            address_mode_w: w::AddressMode::Repeat,
            mag_filter: w::FilterMode::Linear,
            min_filter: w::FilterMode::Linear,
            ..Default::default()
        });
        let clamp_sampler = d.create_sampler(&w::SamplerDescriptor {
            label: Some("cloud history"),
            mag_filter: w::FilterMode::Linear,
            min_filter: w::FilterMode::Linear,
            ..Default::default()
        });
        let buf = |label| {
            d.create_buffer(&w::BufferDescriptor {
                label: Some(label),
                size: size_of::<CloudGpu>() as u64,
                usage: w::BufferUsages::UNIFORM | w::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        Self {
            march_pipe,
            resolve_pipe,
            composite_pipe,
            shadow_pipe,
            march_layout,
            resolve_layout,
            composite_layout,
            shadow_layout,
            repeat_sampler,
            clamp_sampler,
            uniform: buf("cloud uniform"),
            shadow_uniform: buf("cloud shadow uniform"),
            noise: None,
            weather: None,
            targets: None,
            shadow_view: None,
            shadow_group: None,
            frame: 0,
            write: 0,
            history_valid: false,
            prev_view_proj: None,
            prev_pose: None,
            last_layer: None,
        }
    }

    /// Drop the accumulated history (camera cut, new shot).
    pub fn reset(&mut self) {
        self.history_valid = false;
        self.prev_view_proj = None;
        self.prev_pose = None;
    }

    /// Reset all temporal/blue-noise/ping-pong counters for a brand-new resident request so the
    /// rendered frame matches a freshly constructed [`Renderer`] bit-for-bit.
    pub fn reset_for_new_request(&mut self) {
        self.frame = 0;
        self.write = 0;
        self.history_valid = false;
        self.prev_view_proj = None;
        self.prev_pose = None;
        self.last_layer = None;
    }

    #[cfg(feature = "shader-hot")]
    pub fn rebuild_pipelines(
        &mut self,
        d: &w::Device,
        module: &w::ShaderModule,
        lights: &lighting::Lights,
        cache: Option<&w::PipelineCache>,
    ) {
        self.march_pipe = pass_pipeline(
            d,
            module,
            "march_fs",
            &[Some(&self.march_layout), Some(&lights.layout)],
            &[plain(COLOR_FORMAT), plain(DIST_FORMAT)],
            cache,
        );
        self.resolve_pipe = pass_pipeline(
            d,
            module,
            "resolve_fs",
            &[Some(&self.resolve_layout)],
            &[plain(COLOR_FORMAT), plain(DIST_FORMAT)],
            cache,
        );
        self.composite_pipe = pass_pipeline(
            d,
            module,
            "composite_fs",
            &[Some(&self.composite_layout)],
            &[Some(w::ColorTargetState {
                format: LINEAR,
                blend: Some(w::BlendState {
                    color: w::BlendComponent {
                        src_factor: w::BlendFactor::One,
                        dst_factor: w::BlendFactor::SrcAlpha,
                        operation: w::BlendOperation::Add,
                    },
                    alpha: w::BlendComponent {
                        src_factor: w::BlendFactor::Zero,
                        dst_factor: w::BlendFactor::One,
                        operation: w::BlendOperation::Add,
                    },
                }),
                write_mask: w::ColorWrites::ALL,
            })],
            cache,
        );
        self.shadow_pipe = pass_pipeline(
            d,
            module,
            "shadow_fs",
            &[Some(&self.shadow_layout)],
            &[plain(SHADOW_FORMAT)],
            cache,
        );
        self.reset();
    }

    /// Upload noise / weather textures for `layer` (cached by seed). Returns true when a texture
    /// changed (bind groups must be rebuilt).
    fn ensure_textures(&mut self, d: &w::Device, q: &w::Queue, layer: &CloudLayer) -> bool {
        let mut changed = false;
        if self.noise.as_ref().is_none_or(|n| n.seed != layer.seed) {
            let n = cloud_noise::shared_noise(layer.seed);
            let blue = upload_2d(
                d,
                q,
                cloud_noise::BLUE_NOISE_SIZE,
                Format::R8Unorm,
                &n.blue,
                "cloud blue noise",
            );
            self.noise = Some(NoiseTextures {
                seed: layer.seed,
                base: upload_3d(d, q, cloud_noise::BASE_SIZE, &n.base, "cloud base shape"),
                detail: upload_3d(d, q, cloud_noise::DETAIL_SIZE, &n.detail, "cloud detail"),
                blue,
            });
            changed = true;
        }
        let key = (layer.seed, layer.weather_cells.clamp(1, 64));
        if self.weather.as_ref().is_none_or(|w| w.key != key) {
            let map = cloud_noise::shared_weather(key.0, key.1);
            self.weather = Some(Weather {
                key,
                view: upload_2d(
                    d,
                    q,
                    cloud_noise::WEATHER_SIZE,
                    Format::Rgba8Unorm,
                    bytemuck::cast_slice(&map),
                    "cloud weather map",
                ),
            });
            changed = true;
        }
        changed
    }

    fn ensure_targets(
        &mut self,
        d: &w::Device,
        low: [u32; 2],
        full: [u32; 2],
        depth: &w::TextureView,
        textures_changed: bool,
    ) {
        if !textures_changed
            && self
                .targets
                .as_ref()
                .is_some_and(|t| t.low == low && t.full == full && &t.depth == depth)
        {
            return;
        }
        let rt = Usage::RENDER_ATTACHMENT | Usage::TEXTURE_BINDING;
        let view = |f, l| texture(d, low, f, rt, l).create_view(&Default::default());
        let cur_color = view(COLOR_FORMAT, "cloud march colour");
        let cur_dist = view(DIST_FORMAT, "cloud march distance");
        let hist_color = [
            view(COLOR_FORMAT, "cloud history A"),
            view(COLOR_FORMAT, "cloud history B"),
        ];
        let hist_dist = [
            view(DIST_FORMAT, "cloud history dist A"),
            view(DIST_FORMAT, "cloud history dist B"),
        ];
        let noise = self.noise.as_ref().expect("cloud noise uploaded");
        let weather = self.weather.as_ref().expect("cloud weather uploaded");
        let tv = w::BindingResource::TextureView;
        let e = |binding, resource| w::BindGroupEntry { binding, resource };
        let march_group = d.create_bind_group(&w::BindGroupDescriptor {
            label: Some("cloud march"),
            layout: &self.march_layout,
            entries: &[
                e(0, self.uniform.as_entire_binding()),
                e(1, tv(&noise.base)),
                e(2, tv(&noise.detail)),
                e(3, tv(&weather.view)),
                e(4, tv(&noise.blue)),
                e(5, w::BindingResource::Sampler(&self.repeat_sampler)),
                e(6, tv(depth)),
            ],
        });
        let resolve_groups = std::array::from_fn(|k| {
            d.create_bind_group(&w::BindGroupDescriptor {
                label: Some("cloud resolve"),
                layout: &self.resolve_layout,
                entries: &[
                    e(0, self.uniform.as_entire_binding()),
                    e(7, tv(&cur_color)),
                    e(8, tv(&cur_dist)),
                    e(9, tv(&hist_color[1 - k])),
                    e(10, tv(&hist_dist[1 - k])),
                    e(11, w::BindingResource::Sampler(&self.clamp_sampler)),
                ],
            })
        });
        let composite_groups = std::array::from_fn(|k| {
            d.create_bind_group(&w::BindGroupDescriptor {
                label: Some("cloud composite"),
                layout: &self.composite_layout,
                entries: &[
                    e(0, self.uniform.as_entire_binding()),
                    e(6, tv(depth)),
                    e(9, tv(&hist_color[k])),
                    e(10, tv(&hist_dist[k])),
                ],
            })
        });
        self.targets = Some(Targets {
            low,
            full,
            depth: depth.clone(),
            cur_color,
            cur_dist,
            hist_color,
            hist_dist,
            march_group,
            resolve_groups,
            composite_groups,
        });
        self.history_valid = false;
    }

    #[allow(clippy::too_many_arguments)]
    fn gpu(
        &self,
        layer: &CloudLayer,
        f: &CloudFrame,
        low: [u32; 2],
        prev: Mat4,
        history: bool,
        shadow: [f32; 4],
    ) -> CloudGpu {
        let jit = temporal::jitter(self.frame, 16);
        let bn = r2(self.frame).map(|v| (v * cloud_noise::BLUE_NOISE_SIZE as f32).floor());
        let wind = [
            layer.wind_m_s[0] * f.seconds + layer.field_offset_m[0],
            layer.wind_m_s[1] * f.seconds + layer.field_offset_m[1],
        ];
        CloudGpu {
            inv_view_proj: f.view_proj.inverse().to_cols_array(),
            prev_view_proj: prev.to_cols_array(),
            eye_time: [f.eye.x, f.eye.y, f.eye.z, f.seconds],
            layer: [
                layer.bottom_m,
                layer.top_m,
                layer.planet_radius_m.max(1000.0),
                layer.max_distance_m.max(100.0),
            ],
            scales: [
                1.0 / layer.shape_scale_m.max(1.0),
                1.0 / layer.detail_scale_m.max(1.0),
                1.0 / layer.weather_scale_m.max(1.0),
                layer.detail_strength.clamp(0.0, 1.0),
            ],
            cover: [
                layer.coverage.clamp(0.0, 1.0),
                layer.density.max(0.0),
                layer.cloud_type.clamp(0.0, 1.0),
                layer.type_variation.clamp(0.0, 2.0),
            ],
            wind: [
                wind[0],
                wind[1],
                (self.frame % 1024) as f32,
                layer.temporal_blend.clamp(0.02, 1.0),
            ],
            phase: [
                layer.phase_g[0].clamp(-0.95, 0.95),
                layer.phase_g[1].clamp(-0.95, 0.95),
                layer.phase_back_weight.clamp(0.0, 1.0),
                layer.powder.clamp(0.0, 1.0),
            ],
            ms: [
                layer.multi_scatter[0].clamp(0.0, 1.0),
                layer.multi_scatter[1].clamp(0.0, 1.0),
                layer.multi_scatter[2].clamp(0.0, 1.0),
                layer.ambient.max(0.0),
            ],
            steps: [
                layer.march_steps.clamp(8, 256) as f32,
                layer.light_steps.clamp(1, 16) as f32,
                layer.coverage_softness.clamp(0.02, 0.5),
                layer.albedo.clamp(0.0, 1.0),
            ],
            size: [
                low[0] as f32,
                low[1] as f32,
                f.render[0] as f32,
                f.render[1] as f32,
            ],
            jitter: [jit[0], jit[1], bn[0], bn[1]],
            sun: [f.sun[0], f.sun[1], f.sun[2], f32::from(history)],
            shadow,
            ground: [
                f.ground[0],
                f.ground[1],
                f.ground[2],
                layer.dome_relief.clamp(0.0, 0.95),
            ],
            viewport: [
                f.origin[0] as f32,
                f.origin[1] as f32,
                f.render[0] as f32,
                f.render[1] as f32,
            ],
            occluders: f.occluders,
            misc: [
                layer.occluder_shadow.max(0.0),
                layer.domain_warp.clamp(0.0, 1.0),
                layer.debug_view.min(2) as f32,
                layer.ms_octaves.clamp(1, 8) as f32,
            ],
            extra: [layer.near_fade_m.max(0.0), 0.0, 0.0, 0.0],
        }
    }

    /// Shadow-map placement for this frame: `(lights words, shadow uniform words)`. The map is
    /// centred on the camera and snapped to whole texels so it does not swim as the camera moves.
    fn shadow_placement(layer: &CloudLayer, eye: Vec3) -> ([[f32; 4]; 2], [f32; 4]) {
        let extent = layer.shadow_extent_m.max(100.0);
        let texel = extent / SHADOW_SIZE as f32;
        let ox = ((eye.x - extent * 0.5) / texel).floor() * texel;
        let oz = ((eye.z - extent * 0.5) / texel).floor() * texel;
        (
            [
                [ox, oz, 1.0 / extent, 1.0],
                [layer.bottom_m, layer.top_m, 0.0, 0.0],
            ],
            [ox, oz, extent, layer.shadow_strength.clamp(0.0, 1.0)],
        )
    }

    /// Before the world pass: upload textures, render the shadow map and return the lighting
    /// words for `Lights::cloud_shadow` plus whether the shadow view changed (rebind lighting).
    pub fn prepare_shadow(
        &mut self,
        d: &w::Device,
        q: &w::Queue,
        enc: &mut w::CommandEncoder,
        layer: &CloudLayer,
        f: &CloudFrame,
        mut profiler: Option<&mut timing::PassProfiler>,
    ) -> ([[f32; 4]; 2], Option<w::TextureView>) {
        let textures_changed = self.ensure_textures(d, q, layer);
        if !layer.shadows {
            return ([[0.0; 4]; 2], None);
        }
        let mut new_view = None;
        if self.shadow_view.is_none() || textures_changed {
            if self.shadow_view.is_none() {
                let v = texture(
                    d,
                    [SHADOW_SIZE; 2],
                    SHADOW_FORMAT,
                    Usage::RENDER_ATTACHMENT | Usage::TEXTURE_BINDING,
                    "cloud shadow map",
                )
                .create_view(&Default::default());
                new_view = Some(v.clone());
                self.shadow_view = Some(v);
            }
            let noise = self.noise.as_ref().expect("noise");
            let weather = self.weather.as_ref().expect("weather");
            let tv = w::BindingResource::TextureView;
            self.shadow_group = Some(d.create_bind_group(&w::BindGroupDescriptor {
                label: Some("cloud shadow"),
                layout: &self.shadow_layout,
                entries: &[
                    w::BindGroupEntry {
                        binding: 0,
                        resource: self.shadow_uniform.as_entire_binding(),
                    },
                    w::BindGroupEntry {
                        binding: 1,
                        resource: tv(&noise.base),
                    },
                    w::BindGroupEntry {
                        binding: 2,
                        resource: tv(&noise.detail),
                    },
                    w::BindGroupEntry {
                        binding: 3,
                        resource: tv(&weather.view),
                    },
                    w::BindGroupEntry {
                        binding: 5,
                        resource: w::BindingResource::Sampler(&self.repeat_sampler),
                    },
                ],
            }));
        }
        let (words, shadow) = Self::shadow_placement(layer, f.eye);
        let mut g = self.gpu(layer, f, [SHADOW_SIZE; 2], Mat4::IDENTITY, false, shadow);
        g.size = [
            SHADOW_SIZE as f32,
            SHADOW_SIZE as f32,
            SHADOW_SIZE as f32,
            SHADOW_SIZE as f32,
        ];
        let bytes = bytemuck::bytes_of(&g);
        q.write_buffer(&self.shadow_uniform, 0, bytes);
        super::gpu_profile::record_buffer_upload(bytes.len() as u64);
        let view = self.shadow_view.as_ref().expect("shadow view");
        let scope = profiler.as_mut().and_then(|p| p.scope("cloud_shadow"));
        let mut pass = enc.begin_render_pass(&w::RenderPassDescriptor {
            label: Some("cloud shadow map"),
            timestamp_writes: profiler.as_ref().and_then(|p| p.writes(scope)),
            color_attachments: &[Some(color(view, w::LoadOp::Clear(w::Color::WHITE)))],
            ..Default::default()
        });
        pass.set_pipeline(&self.shadow_pipe);
        pass.set_bind_group(0, self.shadow_group.as_ref().expect("shadow group"), &[]);
        pass.draw(0..3, 0..1);
        super::gpu_profile::record_draw(super::gpu_profile::DrawKind::Shadow, 1, 1);
        (words, new_view)
    }

    /// After the world pass: march, accumulate and composite the clouds onto `target` (the
    /// resolved HDR scene at render resolution). `depth` is the prepass depth.
    #[allow(clippy::too_many_arguments)]
    pub fn encode(
        &mut self,
        d: &w::Device,
        q: &w::Queue,
        enc: &mut w::CommandEncoder,
        layer: &CloudLayer,
        f: &CloudFrame,
        depth: &w::TextureView,
        target: &w::TextureView,
        lighting_group: &w::BindGroup,
        mut profiler: Option<&mut timing::PassProfiler>,
    ) {
        let textures_changed = self.ensure_textures(d, q, layer);
        let low = layer.march_size(f.render);
        self.ensure_targets(d, low, f.render, depth, textures_changed);
        // History is valid only for the same layer data and a continuous camera.
        if self.last_layer != Some(*layer) {
            self.history_valid = false;
            self.last_layer = Some(*layer);
        }
        let cfg = Temporal::default();
        if let Some(prev) = self.prev_pose
            && temporal::is_cut(prev, (f.eye, f.forward), &cfg)
        {
            self.history_valid = false;
        }
        let prev = self.prev_view_proj.unwrap_or(f.view_proj);
        let g = self.gpu(layer, f, low, prev, self.history_valid, [0.0; 4]);
        let bytes = bytemuck::bytes_of(&g);
        q.write_buffer(&self.uniform, 0, bytes);
        super::gpu_profile::record_buffer_upload(bytes.len() as u64);
        let t = self.targets.as_ref().expect("cloud targets");
        let k = self.write;
        let scope_march = profiler.as_mut().and_then(|p| p.scope("clouds"));
        let scope_resolve = profiler.as_mut().and_then(|p| p.scope("clouds_resolve"));
        let scope_comp = profiler.as_mut().and_then(|p| p.scope("clouds_composite"));
        {
            let mut pass = enc.begin_render_pass(&w::RenderPassDescriptor {
                label: Some("cloud march"),
                timestamp_writes: profiler.as_ref().and_then(|p| p.writes(scope_march)),
                color_attachments: &[
                    Some(color(&t.cur_color, w::LoadOp::Clear(w::Color::BLACK))),
                    Some(color(&t.cur_dist, w::LoadOp::Clear(w::Color::BLACK))),
                ],
                ..Default::default()
            });
            pass.set_pipeline(&self.march_pipe);
            pass.set_bind_group(0, &t.march_group, &[]);
            pass.set_bind_group(1, lighting_group, &[]);
            pass.draw(0..3, 0..1);
            super::gpu_profile::record_draw(super::gpu_profile::DrawKind::Post, 1, 1);
        }
        {
            let mut pass = enc.begin_render_pass(&w::RenderPassDescriptor {
                label: Some("cloud resolve"),
                timestamp_writes: profiler.as_ref().and_then(|p| p.writes(scope_resolve)),
                color_attachments: &[
                    Some(color(&t.hist_color[k], w::LoadOp::Clear(w::Color::BLACK))),
                    Some(color(&t.hist_dist[k], w::LoadOp::Clear(w::Color::BLACK))),
                ],
                ..Default::default()
            });
            pass.set_pipeline(&self.resolve_pipe);
            pass.set_bind_group(0, &t.resolve_groups[k], &[]);
            pass.draw(0..3, 0..1);
            super::gpu_profile::record_draw(super::gpu_profile::DrawKind::Post, 1, 1);
        }
        {
            let mut pass = enc.begin_render_pass(&w::RenderPassDescriptor {
                label: Some("cloud composite"),
                timestamp_writes: profiler.as_ref().and_then(|p| p.writes(scope_comp)),
                color_attachments: &[Some(color(target, w::LoadOp::Load))],
                ..Default::default()
            });
            pass.set_viewport(
                f.origin[0] as f32,
                f.origin[1] as f32,
                f.render[0] as f32,
                f.render[1] as f32,
                0.0,
                1.0,
            );
            pass.set_pipeline(&self.composite_pipe);
            pass.set_bind_group(0, &t.composite_groups[k], &[]);
            pass.draw(0..3, 0..1);
            super::gpu_profile::record_draw(super::gpu_profile::DrawKind::Post, 1, 1);
        }
        self.write = 1 - k;
        self.history_valid = true;
        self.prev_view_proj = Some(f.view_proj);
        self.prev_pose = Some((f.eye, f.forward));
        self.frame += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_layer_is_off_and_march_size_scales() {
        let l = CloudLayer::default();
        assert!(!l.active());
        let on = CloudLayer { enabled: true, ..l };
        assert!(on.active());
        assert_eq!(on.march_size([2560, 1440]), [1280, 720]);
        assert_eq!(
            CloudLayer {
                march_scale: 1.0,
                ..on
            }
            .march_size([33, 17]),
            [33, 17]
        );
        assert!(
            !CloudLayer {
                coverage: 0.0,
                ..on
            }
            .active()
        );
        assert!(
            !CloudLayer {
                top_m: 100.0,
                bottom_m: 200.0,
                ..on
            }
            .active()
        );
    }

    #[test]
    fn quality_levels_only_touch_march_parameters() {
        let base = CloudLayer {
            enabled: true,
            coverage: 0.7,
            ..Default::default()
        };
        let mut hi = base;
        assert!(hi.apply_quality("cinematic"));
        assert_eq!(hi.march_scale, 1.0);
        assert_eq!(
            CloudLayer {
                march_scale: base.march_scale,
                march_steps: base.march_steps,
                light_steps: base.light_steps,
                temporal_blend: base.temporal_blend,
                ..hi
            },
            base
        );
        let mut m = base;
        assert!(m.apply_quality("medium"));
        assert_eq!(m, base);
        assert!(!m.apply_quality("ultra"));
    }

    #[test]
    fn shadow_map_is_centred_and_texel_snapped() {
        let l = CloudLayer {
            enabled: true,
            shadow_extent_m: 5120.0,
            ..Default::default()
        };
        let (w0, s0) = CloudPass::shadow_placement(&l, Vec3::new(100.0, 3000.0, -40.0));
        let texel = 5120.0 / SHADOW_SIZE as f32;
        assert!((w0[0][0] / texel).fract().abs() < 1e-4);
        assert!((s0[0] + 2560.0 - 100.0).abs() <= texel);
        // A sub-texel camera move does not move the map.
        let (w1, _) =
            CloudPass::shadow_placement(&l, Vec3::new(100.0 + texel * 0.3, 3000.0, -40.0));
        assert!(w1[0][0] == w0[0][0] || (w1[0][0] - w0[0][0] - texel).abs() < 1e-3);
        assert_eq!(w0[0][3], 1.0);
        assert_eq!(w0[1][..2], [l.bottom_m, l.top_m]);
    }

    #[test]
    fn cpu_density_is_zero_outside_the_layer_and_grows_with_coverage() {
        let l = CloudLayer {
            enabled: true,
            bottom_m: 1000.0,
            top_m: 1600.0,
            weather_scale_m: 4000.0,
            shape_scale_m: 1500.0,
            ..Default::default()
        };
        assert_eq!(l.density_cpu(Vec3::new(0.0, 900.0, 0.0), 0.0), 0.0);
        assert_eq!(l.density_cpu(Vec3::new(0.0, 1700.0, 0.0), 0.0), 0.0);
        let filled = |c: f32| {
            let l = CloudLayer { coverage: c, ..l };
            let mut hit = 0;
            for i in 0..400 {
                let p = Vec3::new((i % 20) as f32 * 197.0, 1250.0, (i / 20) as f32 * 211.0);
                if l.density_cpu(p, 0.0) > 0.0 {
                    hit += 1;
                }
            }
            hit
        };
        let (lo, hi) = (filled(0.2), filled(0.9));
        assert!(hi > lo, "coverage 0.9 fills {hi}, 0.2 fills {lo}");
        let tau = CloudLayer {
            coverage: 0.95,
            ..l
        }
        .optical_depth_cpu(
            Vec3::new(0.0, 800.0, 0.0),
            Vec3::new(0.0, 1800.0, 0.0),
            0.0,
            64,
        );
        assert!(tau > 0.0);
    }

    #[test]
    fn r2_offsets_cover_the_tile() {
        let mut seen = std::collections::HashSet::new();
        for f in 0..64 {
            let o = r2(f).map(|v| (v * 8.0) as u32);
            seen.insert(o);
        }
        assert!(seen.len() > 40, "R2 offsets cluster: {}", seen.len());
    }
}
