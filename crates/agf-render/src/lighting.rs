use super::*;
use glam::{Mat4, Vec3};
use std::hash::{Hash, Hasher};

/// Shadow map resolution per cascade.
pub const RES: u32 = 2048;
/// Cascaded shadow maps for outdoor worlds; bounded scenes use only cascade 0 (whole-scene fit).
pub const CASCADES: usize = 4;
/// Outdoor shadow distance (m) covered by the cascades.
pub const SHADOW_DISTANCE: f32 = 150.0;
pub const MAX_DYNAMIC_LIGHTS: usize = 16;

/// Physically based contact-hardening soft shadows (PCSS), cascade blend, and far terrain
/// heightfield shadows. Disabled by default so existing scenes render bit-for-bit identically.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SoftShadows {
    /// Enable contact-hardening PCSS (blocker search + world-space variable Vogel-disk PCF).
    pub enabled: bool,
    /// Authored angular diameter in (0, 10] degrees (physical sun ≈ `0.533`).
    pub sun_angular_diameter_deg: f32,
    /// Maximum world-space blocker–receiver distance used to size the blocker search window (m).
    pub max_blocker_distance_m: f32,
    /// Minimum PCF filter radius in shadow-map texels (contact floor).
    pub min_filter_texels: f32,
    /// Maximum PCF filter radius in shadow-map texels (cache-footprint cap).
    pub max_filter_texels: f32,
    /// Fraction of each cascade range blended into the next cascade (`0.0..=0.35`, legacy `0.12`).
    pub cascade_blend: f32,
    /// Maximum outdoor distance covered by the 4 shadow cascades in metres (legacy `150.0`).
    pub shadow_distance_m: f32,
    /// Raymarch terrain heightfields (near field & far ring) for soft distant mountain shadows.
    pub far_terrain_shadows: bool,
    /// Maximum march distance for far heightfield terrain shadows in metres.
    pub far_terrain_max_distance_m: f32,
    /// Penumbra softness multiplier for far heightfield terrain shadows.
    pub far_terrain_softness: f32,
}

impl Default for SoftShadows {
    fn default() -> Self {
        Self {
            enabled: false,
            sun_angular_diameter_deg: 0.533,
            max_blocker_distance_m: 60.0,
            min_filter_texels: 1.0,
            max_filter_texels: 28.0,
            cascade_blend: 0.12,
            shadow_distance_m: SHADOW_DISTANCE,
            far_terrain_shadows: false,
            far_terrain_max_distance_m: 6000.0,
            far_terrain_softness: 1.0,
        }
    }
}
/// Lighting bindings visible to the GI probe trace.
/// 8 and 12: the cloud shadow map and its sampler (`shadow_at`).
const TRACE_BINDINGS: [u32; 8] = [0, 1, 2, 5, 8, 9, 10, 18];

pub fn shader(body: &str, group: u32) -> String {
    format!(
        "{}\n{}\n{}\n{body}",
        include_str!("abi.wgsl"),
        include_str!("realism_types.wgsl"),
        concat!(
            include_str!("surface_types.wgsl"),
            "\n",
            include_str!("lighting.wgsl"),
            "\n",
            include_str!("surface.wgsl"),
            "\n",
            include_str!("gi_voxel.wgsl")
        )
        .replace("LIGHT_GROUP", &group.to_string())
    )
}

/// Color-only variant; prepass, shadows and GI keep their existing pipelines.
pub(crate) struct ColorPipelines {
    off: w::RenderPipeline,
    multibounce: Option<super::lazy::LazyPipeline>,
    foliage: Option<[super::lazy::LazyPipeline; 2]>,
}

impl ColorPipelines {
    pub(crate) fn new(
        device: &w::Device,
        desc: w::RenderPipelineDescriptor<'_>,
        multibounce: Option<&super::shader_hot::LazyShader>,
    ) -> Self {
        Self::new_with_foliage(device, desc, multibounce, None)
    }

    pub(crate) fn new_with_foliage(
        device: &w::Device,
        desc: w::RenderPipelineDescriptor<'_>,
        multibounce: Option<&super::shader_hot::LazyShader>,
        foliage: Option<&super::foliage_light::Shaders>,
    ) -> Self {
        let off = device.create_counted_render_pipeline(&desc);
        let foliage = foliage.map(|shaders| {
            let label = match desc.label {
                Some("textured mesh") => "textured mesh foliage pipeline",
                Some("tree impostor") => "tree impostor foliage pipeline",
                Some("outdoor terrain") => "outdoor terrain foliage pipeline",
                Some("terrain_chunk_fs") => "near chunk foliage pipeline",
                Some("terrain_far_fs") => "far chunk foliage pipeline",
                _ => "foliage color pipeline",
            };
            std::array::from_fn(|i| Self::defer(device, desc.clone(), shaders[i].clone(), label))
        });
        let multibounce = multibounce.cloned().map(|on| Self::defer(device, desc, on, "VBAO color pipeline"));
        Self { off, multibounce, foliage }
    }

    /// Own the descriptor inputs borrowed from the OFF factory. Only the fragment
    /// module changes; the entry point (including any foliage variant) is preserved.
    fn defer(
        device: &w::Device,
        desc: w::RenderPipelineDescriptor<'_>,
        on: super::shader_hot::LazyShader,
        name: &'static str,
    ) -> super::lazy::LazyPipeline {
        let device = device.clone();
        let label = desc.label.map(str::to_owned);
        let layout = desc.layout.cloned();
        let cache = desc.cache.cloned();
        let vertex_module = desc.vertex.module.clone();
        let vertex_entry = desc.vertex.entry_point.map(str::to_owned);
        let buffers: Vec<_> = desc
            .vertex
            .buffers
            .iter()
            .map(|buffer| {
                buffer
                    .as_ref()
                    .map(|b| (b.array_stride, b.step_mode, b.attributes.to_vec()))
            })
            .collect();
        let constants = |opts: &w::PipelineCompilationOptions<'_>| {
            opts.constants
                .iter()
                .map(|&(name, value)| (name.to_owned(), value))
                .collect::<Vec<_>>()
        };
        let vertex_constants = constants(&desc.vertex.compilation_options);
        let vertex_zero = desc
            .vertex
            .compilation_options
            .zero_initialize_workgroup_memory;
        let fragment = desc.fragment.expect("color pipeline fragment");
        let fragment_entry = fragment.entry_point.map(str::to_owned);
        let fragment_constants = constants(&fragment.compilation_options);
        let fragment_zero = fragment
            .compilation_options
            .zero_initialize_workgroup_memory;
        let targets = fragment.targets.to_vec();
        let primitive = desc.primitive;
        let multisample = desc.multisample;
        let depth_stencil = desc.depth_stencil;
        let multiview_mask = desc.multiview_mask;
        super::lazy::LazyPipeline::new(name, move || {
            let buffers: Vec<_> = buffers
                .iter()
                .map(|buffer| {
                    buffer
                        .as_ref()
                        .map(
                            |(array_stride, step_mode, attributes)| w::VertexBufferLayout {
                                array_stride: *array_stride,
                                step_mode: *step_mode,
                                attributes,
                            },
                        )
                })
                .collect();
            let vertex_constants: Vec<_> = vertex_constants
                .iter()
                .map(|(k, v)| (k.as_str(), *v))
                .collect();
            let fragment_constants: Vec<_> = fragment_constants
                .iter()
                .map(|(k, v)| (k.as_str(), *v))
                .collect();
            device.create_counted_render_pipeline(&w::RenderPipelineDescriptor {
                label: label.as_deref(),
                layout: layout.as_ref(),
                vertex: w::VertexState {
                    module: &vertex_module,
                    entry_point: vertex_entry.as_deref(),
                    compilation_options: w::PipelineCompilationOptions {
                        constants: &vertex_constants,
                        zero_initialize_workgroup_memory: vertex_zero,
                    },
                    buffers: &buffers,
                },
                primitive,
                depth_stencil: depth_stencil.clone(),
                multisample,
                fragment: Some(w::FragmentState {
                    module: on.get(),
                    entry_point: fragment_entry.as_deref(),
                    compilation_options: w::PipelineCompilationOptions {
                        constants: &fragment_constants,
                        zero_initialize_workgroup_memory: fragment_zero,
                    },
                    targets: &targets,
                }),
                cache: cache.as_ref(),
                multiview_mask,
            })
        })
    }

    pub(crate) fn select_foliage(&self, multibounce: bool, foliage: bool) -> &w::RenderPipeline {
        if foliage {
            self.foliage.as_ref().expect("foliage pipeline missing")[usize::from(multibounce)].get()
        } else {
            self.select(multibounce)
        }
    }

    pub(crate) fn select(&self, multibounce: bool) -> &w::RenderPipeline {
        if multibounce {
            self.multibounce
                .as_ref()
                .expect("no multi-bounce pipeline for this draw")
                .get()
        } else {
            &self.off
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Environment {
    pub azimuth: f32,
    pub elevation: f32,
    pub illuminance: f32,
    pub ambient: f32,
    pub shadows: bool,
}
impl Environment {
    /// Unit direction toward the sun.
    pub fn sun_dir(&self) -> Vec3 {
        let (y, c) = self.azimuth.sin_cos();
        let (s, p) = self.elevation.sin_cos();
        Vec3::new(-y * p, -s, -c * p).normalize()
    }
}
impl Default for Environment {
    fn default() -> Self {
        Self {
            azimuth: 0.7,
            elevation: -0.8,
            illuminance: 15000.,
            ambient: 100.,
            shadows: true,
        }
    }
}

/// Dynamic omnidirectional point light or spotlight.
/// When `spot_cos_outer <= -0.99`, it behaves as an omnidirectional point light;
/// otherwise it illuminates a smooth cone around `spot_dir`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointLight {
    pub pos: [f32; 3],
    pub range: f32,
    pub color: [f32; 3],
    pub intensity: f32,
    pub flicker_hz: f32,
    pub flicker_amp: f32,
    pub seed: u32,
    pub spot_dir: [f32; 3],
    pub spot_cos_outer: f32,
    pub spot_cos_inner: f32,
}
impl Default for PointLight {
    fn default() -> Self {
        Self {
            pos: [0.0; 3],
            range: 8.0,
            color: [1.0, 0.9, 0.75],
            intensity: 5.0,
            flicker_hz: 0.0,
            flicker_amp: 0.0,
            seed: 0,
            spot_dir: [0.0, -1.0, 0.0],
            spot_cos_outer: -1.0,
            spot_cos_inner: -1.0,
        }
    }
}
impl PointLight {
    pub fn omni(pos: [f32; 3], range: f32, color: [f32; 3], intensity: f32) -> Self {
        Self {
            pos,
            range,
            color,
            intensity,
            ..Default::default()
        }
    }
    pub fn has_flicker(&self) -> bool {
        self.flicker_hz > 0.0 && self.flicker_amp > 0.0 && self.intensity > 0.0 && self.range > 0.0
    }
}

/// Hemisphere sky/ground ambient + environment specular reflection + exponential height fog.
/// Defaults to disabled (`hemi_enabled: false`, `fog_density: 0.0`) so existing scenes render
/// bit-for-bit identically.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Atmosphere {
    pub hemi_enabled: bool,
    pub sky_color: [f32; 3],
    pub ground_color: [f32; 3],
    pub env_spec_strength: f32,
    pub fog_color: [f32; 3],
    pub fog_density: f32,
    pub fog_height_falloff: f32,
    pub fog_start: f32,
    /// Linear sun colour multiplying the directional light (white keeps legacy scenes unchanged).
    pub sun_color: [f32; 3],
    /// Strength of sun-coloured forward in-scattering added to fog toward the sun.
    pub sun_inscatter: f32,
    /// Screen-space AO, contact shadows and sky IBL (all off by default).
    pub realism: super::realism::Realism,
    /// Distance-based aerial perspective applied after the height fog (off by default).
    pub aerial: AerialPerspective,
    /// Physically based sky + aerial perspective (docs/08 §8.3o, off by default). When on it
    /// replaces `aerial`, colours the fog, and sets the sun's colour and ground illuminance.
    pub scattering: super::atmosphere::AtmosphereScattering,
    /// Physically based foliage lighting: thin-sheet leaf transmission + canopy sky light
    /// (off by default so existing scenes render bit-for-bit identically).
    pub foliage_lighting: FoliageLighting,
    pub valley_fog: super::ValleyFog,
}

/// Physically based foliage lighting (thin-sheet leaf transmission + canopy sky light).
///
/// Combines a Barré-Brisebois & Bouchard (2011) normal-distorted forward-scattering lobe,
/// two-sided wrapped thin-sheet diffuse transmission with Beer-Lambert optical-thickness
/// attenuation and chlorophyll spectral tinting, plus porous canopy sky-light preservation on
/// outer/upward-facing rim leaves. Default is disabled (`enabled: false`) so existing worlds
/// stay bit-for-bit identical.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FoliageLighting {
    pub enabled: bool,
    /// Overall strength of direct sunlight transmitted through thin leaves.
    pub transmission_strength: f32,
    /// Normal distortion shifting the forward-scattering lobe toward `-N` (`0..1`).
    pub transmission_distortion: f32,
    /// Exponent of the forward-scattering lobe `pow(saturate(dot(V, -H)), power)`.
    pub transmission_power: f32,
    /// View-independent wrapped thin-sheet diffuse transmission weight.
    pub transmission_wrap: f32,
    /// Beer-Lambert optical thickness extinction `exp(-(1 - shell) * extinction)`.
    pub thickness_extinction: f32,
    /// Linear chlorophyll transmittance tint multiplying leaf albedo (warm yellow-green).
    pub transmission_tint: [f32; 3],
    /// Minimum multi-layer transmittance through self-shadowed canopy (`0..1`).
    pub shadow_transmission_floor: f32,
    /// Share of screen-space GTAO / contact shadow kept on outer foliage rim cards (`0..1`).
    pub screen_ao_weight: f32,
    /// Upward sky-hemisphere normal blend on outer canopy rim leaves (`0..1`).
    pub canopy_sky_up_bias: f32,
    /// Overhead sky light transmitted through thin outer leaves.
    pub canopy_sky_transmission: f32,
    /// Interior canopy self-occlusion floor (`0..1`).
    pub canopy_ao_floor: f32,
    /// Exponent shaping canopy shell openness `uv1.x` into thin outer rim vs dense core.
    pub canopy_shell_power: f32,
}

impl Default for FoliageLighting {
    fn default() -> Self {
        Self {
            enabled: false,
            transmission_strength: 2.5,
            transmission_distortion: 0.60,
            transmission_power: 2.5,
            transmission_wrap: 0.85,
            thickness_extinction: 3.0,
            transmission_tint: [1.85, 1.35, 0.18],
            shadow_transmission_floor: 0.09,
            screen_ao_weight: 0.42,
            canopy_sky_up_bias: 0.58,
            canopy_sky_transmission: 0.38,
            canopy_ao_floor: 0.24,
            canopy_shell_power: 3.0,
        }
    }
}

impl FoliageLighting {
    fn hash_into(&self, h: &mut impl Hasher) {
        self.enabled.hash(h);
        for v in self.transmission_tint.into_iter().chain([
            self.transmission_strength,
            self.transmission_distortion,
            self.transmission_power,
            self.transmission_wrap,
            self.thickness_extinction,
            self.shadow_transmission_floor,
            self.screen_ao_weight,
            self.canopy_sky_up_bias,
            self.canopy_sky_transmission,
            self.canopy_ao_floor,
            self.canopy_shell_power,
        ]) {
            v.to_bits().hash(h);
        }
    }

    /// Packed GPU words (`DynamicLightsGpu.foliage`); all zero when disabled.
    fn gpu(&self) -> [[f32; 4]; 4] {
        if !self.enabled {
            return [[0.0; 4]; 4];
        }
        [
            [
                1.0,
                self.transmission_strength.max(0.0),
                self.transmission_distortion.clamp(0.0, 1.0),
                self.transmission_power.clamp(0.25, 32.0),
            ],
            [
                self.transmission_wrap.max(0.0),
                self.thickness_extinction.max(0.0),
                self.shadow_transmission_floor.clamp(0.0, 1.0),
                self.screen_ao_weight.clamp(0.0, 1.0),
            ],
            [
                self.transmission_tint[0].max(0.0),
                self.transmission_tint[1].max(0.0),
                self.transmission_tint[2].max(0.0),
                self.canopy_sky_up_bias.clamp(0.0, 1.0),
            ],
            [
                self.canopy_sky_transmission.max(0.0),
                self.canopy_ao_floor.clamp(0.0, 1.0),
                self.canopy_shell_power.clamp(0.25, 8.0),
                0.0,
            ],
        ]
    }
}

/// Aerial perspective (docs/08 §8.3a): single-scattering extinction and in-scattering along the
/// view ray through an exponential Rayleigh + Mie atmosphere, applied by every lit surface
/// (terrain incl. the far ring, models, foliage, grass, water) in `apply_atmosphere`.
///
/// `colour * T + inscatter * (1 - T)` with per-channel `T = exp(-(βR·LR + βM·LM))`, where `L` is
/// the density-weighted path length (closed form for a straight ray through `exp(-h/H)`), so
/// blue fades first (Rayleigh) and contrast drops with distance (Mie). The Rayleigh in-scatter
/// radiance should be the sky's horizon colour so distant terrain melts into the sky behind it;
/// the Mie in-scatter adds a sun-coloured Henyey-Greenstein glow towards the sun.
/// With `enabled == false` shading is bit-for-bit unchanged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AerialPerspective {
    pub enabled: bool,
    /// Rayleigh scattering per metre at `reference_height_m` (sea level ≈ 5.8e-6, 13.5e-6, 33.1e-6).
    pub rayleigh_per_m: [f32; 3],
    /// Mie (haze) extinction per metre at `reference_height_m`.
    pub mie_per_m: f32,
    pub rayleigh_scale_height_m: f32,
    pub mie_scale_height_m: f32,
    /// Height (world Y) where the densities above apply.
    pub reference_height_m: f32,
    /// Henyey-Greenstein asymmetry of the Mie phase function.
    pub mie_g: f32,
    /// Linear radiance the Rayleigh in-scatter converges to (the sky's horizon colour).
    pub rayleigh_color: [f32; 3],
    /// Linear radiance of the Mie in-scatter away from the sun.
    pub mie_color: [f32; 3],
    /// Sun colour × normalised HG phase (1 = isotropic) added to the Mie in-scatter.
    pub sun_glow: f32,
    /// No aerial perspective closer than this distance (metres).
    pub start_m: f32,
}

impl AerialPerspective {
    pub const SEA_LEVEL_RAYLEIGH: [f32; 3] = [5.8e-6, 13.5e-6, 33.1e-6];
}

impl Default for AerialPerspective {
    fn default() -> Self {
        Self {
            enabled: false,
            rayleigh_per_m: Self::SEA_LEVEL_RAYLEIGH,
            mie_per_m: 2.0e-5,
            rayleigh_scale_height_m: 8000.0,
            mie_scale_height_m: 1200.0,
            reference_height_m: 0.0,
            mie_g: 0.76,
            rayleigh_color: [0.37, 0.45, 0.53],
            mie_color: [0.45, 0.47, 0.50],
            sun_glow: 0.04,
            start_m: 0.0,
        }
    }
}

impl AerialPerspective {
    fn hash_into(&self, h: &mut impl Hasher) {
        self.enabled.hash(h);
        for v in self
            .rayleigh_per_m
            .into_iter()
            .chain(self.rayleigh_color)
            .chain(self.mie_color)
            .chain([
                self.mie_per_m,
                self.rayleigh_scale_height_m,
                self.mie_scale_height_m,
                self.reference_height_m,
                self.mie_g,
                self.sun_glow,
                self.start_m,
            ])
        {
            v.to_bits().hash(h);
        }
    }

    /// GPU words: `[βR rgb, on] [βM, g, HR, HM] [Rayleigh colour, ref height] [Mie colour, glow]
    /// [start, 0, 0, 0]`; all zero when disabled.
    fn gpu(&self) -> [[f32; 4]; 5] {
        if !self.enabled {
            return [[0.0; 4]; 5];
        }
        let r = self.rayleigh_per_m.map(|v| v.max(0.0));
        let c = self.rayleigh_color;
        let m = self.mie_color;
        [
            [r[0], r[1], r[2], 1.0],
            [
                self.mie_per_m.max(0.0),
                self.mie_g.clamp(-0.99, 0.99),
                self.rayleigh_scale_height_m.max(1.0),
                self.mie_scale_height_m.max(1.0),
            ],
            [c[0], c[1], c[2], self.reference_height_m],
            [m[0], m[1], m[2], self.sun_glow.max(0.0)],
            [self.start_m.max(0.0), 0.0, 0.0, 0.0],
        ]
    }
}

impl Default for Atmosphere {
    fn default() -> Self {
        Self {
            hemi_enabled: false,
            sky_color: [0.16, 0.22, 0.36],
            ground_color: [0.08, 0.06, 0.05],
            env_spec_strength: 0.35,
            fog_color: [0.04, 0.06, 0.10],
            fog_density: 0.0,
            fog_height_falloff: 0.35,
            fog_start: 4.0,
            sun_color: [1.0; 3],
            sun_inscatter: 0.0,
            realism: Default::default(),
            aerial: AerialPerspective::default(),
            scattering: Default::default(),
            foliage_lighting: FoliageLighting::default(),
            valley_fog: Default::default(),
        }
    }
}

/// Extended UE5-style dynamic lighting & atmosphere settings attached to `Renderer`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SceneLightingExt {
    pub lights: Vec<PointLight>,
    pub atmosphere: Atmosphere,
}
impl SceneLightingExt {
    pub fn has_flicker(&self) -> bool {
        self.lights.iter().any(PointLight::has_flicker)
    }
    pub(crate) fn state_hash(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.lights.len().hash(&mut h);
        for l in &self.lights {
            for v in l.pos {
                v.to_bits().hash(&mut h);
            }
            l.range.to_bits().hash(&mut h);
            for v in l.color {
                v.to_bits().hash(&mut h);
            }
            l.intensity.to_bits().hash(&mut h);
            l.flicker_hz.to_bits().hash(&mut h);
            l.flicker_amp.to_bits().hash(&mut h);
            l.seed.hash(&mut h);
            for v in l.spot_dir {
                v.to_bits().hash(&mut h);
            }
            l.spot_cos_outer.to_bits().hash(&mut h);
            l.spot_cos_inner.to_bits().hash(&mut h);
        }
        let a = &self.atmosphere;
        a.hemi_enabled.hash(&mut h);
        for v in a.sky_color {
            v.to_bits().hash(&mut h);
        }
        for v in a.ground_color {
            v.to_bits().hash(&mut h);
        }
        a.env_spec_strength.to_bits().hash(&mut h);
        for v in a.fog_color {
            v.to_bits().hash(&mut h);
        }
        a.fog_density.to_bits().hash(&mut h);
        a.fog_height_falloff.to_bits().hash(&mut h);
        a.fog_start.to_bits().hash(&mut h);
        for v in a.sun_color {
            v.to_bits().hash(&mut h);
        }
        a.sun_inscatter.to_bits().hash(&mut h);
        a.realism.hash_into(&mut h);
        a.aerial.hash_into(&mut h);
        a.scattering.hash_into(&mut h);
        a.foliage_lighting.hash_into(&mut h);
        let valley = a.valley_fog;
        if valley.active() {
            for value in [
                valley.extinction_per_m, valley.base_height_m, valley.scale_height_m,
                valley.start_m, valley.anisotropy,
            ] {
                value.to_bits().hash(&mut h);
            }
        }
        let shafts = a.scattering.sun_shafts;
        if shafts.active() {
            shafts.screen_space.hash(&mut h);
            shafts.half_res.hash(&mut h);
            shafts.steps.hash(&mut h);
            shafts.debug_view.hash(&mut h);
            shafts.absorption.map(f32::to_bits).hash(&mut h);
            shafts.scattering.map(f32::to_bits).hash(&mut h);
            for value in [
                shafts.extinction_per_m, shafts.base_height_m, shafts.scale_height_m,
                shafts.max_distance_m, shafts.anisotropy, shafts.albedo,
                shafts.density_factor, shafts.light_intensity, shafts.ambient_intensity,
                shafts.jitter, shafts.shadow_depth_bias, shafts.near_focus,
            ]
            .into_iter()
            .chain(shafts.fog_color)
            .chain(shafts.light_tint)
            .chain(shafts.ambient_color)
            {
                value.to_bits().hash(&mut h);
            }
            if let Some([lo, hi]) = shafts.volume_bounds {
                1u8.hash(&mut h);
                for value in lo.into_iter().chain(hi) {
                    value.to_bits().hash(&mut h);
                }
            }
        }
        h.finish()
    }
}

/// Lighting uniform: CASCADES clip matrices, sun, eye, factors, split distances, texel sizes,
/// depth spans, PCSS soft params, far terrain params, temporal frame, and opt-in season_a/season_b.
const PARAMS_FLOATS: usize = CASCADES * 16 + 44;

#[repr(C, align(16))]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuLight {
    pos_range: [f32; 4],
    color_intensity: [f32; 4],
    spot_dir_outer: [f32; 4],
    spot_inner_flags: [f32; 4],
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Pod, Zeroable)]
struct DynamicLightsGpu {
    lights: [GpuLight; MAX_DYNAMIC_LIGHTS],
    sky_spec: [f32; 4],
    ground_hemi: [f32; 4],
    fog_color_density: [f32; 4],
    fog_params: [f32; 4],
    counts: [u32; 4],
    /// rgb = sun colour, w = sun in-scatter strength (valid when `counts.w != 0`).
    sun_color: [f32; 4],
    /// Aerial perspective, see [`AerialPerspective::gpu`].
    aerial: [[f32; 4]; 5],
    /// Cloud shadow map placement (`Lights::cloud_shadow`); all zero = off.
    cloud_shadow: [[f32; 4]; 2],
    /// Physically based aerial perspective (`AtmosphereFrame::lighting_words`); zero = off.
    atmos: [[f32; 4]; 8],
    /// Physically based foliage lighting (`FoliageLighting::gpu`); all zero = off.
    foliage: [[f32; 4]; 4],
}

const FOLIAGE_GPU_OFFSET: usize = std::mem::offset_of!(DynamicLightsGpu, foliage);

const _: () = {
    assert!(size_of::<GpuLight>() == 64);
    assert!(size_of::<DynamicLightsGpu>() == 1424);
    assert!(FOLIAGE_GPU_OFFSET == 1360);
    assert!(size_of::<DynamicLightsGpu>() - FOLIAGE_GPU_OFFSET == 64);
    assert!(std::mem::offset_of!(DynamicLightsGpu, sky_spec) == 1024);
    assert!(std::mem::offset_of!(DynamicLightsGpu, counts) == 1088);
};

#[inline]
fn hash_u32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    x
}

/// Deterministic multi-harmonic smooth flicker evaluator for fire, torches, and magical lights.
pub fn eval_flicker(seconds: f32, hz: f32, amp: f32, seed: u32) -> f32 {
    if hz <= 0.0 || amp <= 0.0 {
        return 1.0;
    }
    let to_rad = |s: u32| (hash_u32(s) as f32 / u32::MAX as f32) * std::f32::consts::TAU;
    let p1 = to_rad(seed ^ 0x9e37_79b9);
    let p2 = to_rad(seed.wrapping_mul(0x85eb_ca6b) ^ 0xc2b2_ae35);
    let p3 = to_rad(seed.wrapping_mul(0x27d4_eb2d) ^ 0x1656_67b1);
    let w = seconds * hz * std::f32::consts::TAU;
    let wave =
        0.55 * (w + p1).sin() + 0.30 * (w * 1.732 + p2).sin() + 0.15 * (w * 2.813 + p3).sin();
    (1.0 + amp * wave).max(0.05)
}

pub struct Lights {
    visibility_view: w::TextureView,
    visibility_texture: w::Texture,
    visibility_uniform: w::Buffer,
    visibility: Option<Arc<agf_core::visibility::VisibilityGrid>>,
    dynamic_uniform: w::Buffer,
    last_dynamic: DynamicLightsGpu,
    /// Sampled view of all cascades (`texture_depth_2d_array`).
    pub depth: w::TextureView,
    /// Per-cascade render-target views.
    pub depth_layers: [w::TextureView; CASCADES],
    /// Per-cascade shadow camera uniforms (CameraGpu), bound by every caster pipeline.
    pub matrices: [w::Buffer; CASCADES],
    /// Cascades rendered this frame (1 for bounded scenes, `CASCADES` outdoors).
    pub active_cascades: usize,
    /// Light clip matrix per cascade, used to cull casters per cascade.
    pub cascade_clips: [Mat4; CASCADES],
    pub layout: w::BindGroupLayout,
    pub params: w::Buffer,
    pub sampler: w::Sampler,
    pub bounds: [[f32; 3]; 2],
    pub clip: [f32; 16],
    /// Direction toward the sun used by the most recent `update`.
    pub sun_dir: [f32; 3],
    /// Half-res screen AO/contact texture bound at binding 6 (1x1 placeholder until enabled).
    pub ao_view: w::TextureView,
    /// Prefiltered sky radiance cube (`realism::ENV_MIPS` GGX mips) bound at binding 7.
    pub env_texture: w::Texture,
    pub(crate) env_view: w::TextureView,
    pub(crate) env_sampler: w::Sampler,
    /// `RealismGpu` uniform (binding 9) and SH9 sky irradiance (binding 10, written by compute).
    pub realism_uniform: w::Buffer,
    /// The same uniform with pass type `REALISM_PASS_GI_BAKE`, bound at binding 9 by the GI
    /// terrain voxel raster and the probe trace.
    pub realism_bake_uniform: w::Buffer,
    pub sh_buffer: w::Buffer,
    /// Half-res probe-cascade resolve (binding 11: rgb bounce, a sky visibility; ADR-021),
    /// written by the GTAO pass; a 1x1 placeholder until the realism targets exist.
    pub gi_half: w::TextureView,
    /// Orthographic voxelisation cameras, slot = cascade × 3 + axis (`CameraGpu`).
    pub gi_cameras: [w::Buffer; super::gi::GI_CAMERA_SLOTS],
    /// The lighting bindings the probe trace uses (0, 1, 2, 5, 9, 10: sun, shadow cascades,
    /// dynamic lights, realism flags, sky SH9), so its pipeline stays within the texture limit.
    pub trace_layout: w::BindGroupLayout,
    /// Voxel bake bindings 20-22 alone (models, primitive boxes).
    pub gi_voxel_layout: w::BindGroupLayout,
    /// The lighting group plus bindings 20-22 (terrain bake: it reuses the terrain shading).
    pub gi_raster_layout: w::BindGroupLayout,
    /// Surface weathering uniform, decal boxes, tile lists and atlas (bindings 11–16, §8.3e).
    pub surface: super::surface::SurfaceBindings,
    /// Cloud shadow map bound at binding 18 (1x1 white placeholder until clouds cast shadows).
    pub cloud_shadow_view: w::TextureView,
    /// `[origin x, origin z, 1 / extent, on] [bottom, top, 0, 0]`, written with the dynamic
    /// lights; zero = no cloud shadow (shading unchanged).
    pub cloud_shadow: [[f32; 4]; 2],
    /// Aerial-view volume bound at binding 19 (`AtmospherePass`; a 1x1x1 placeholder until set).
    pub(crate) aerial_view: w::TextureView,
    /// This frame's physically based atmosphere (None = off: analytic sky, closed-form aerial).
    pub(crate) atmos: Option<super::atmosphere::AtmosphereFrame>,
}
impl Lights {
    pub fn new(d: &w::Device, q: &w::Queue) -> Self {
        let depth_tex = d.create_texture(&w::TextureDescriptor {
            label: Some("cascaded shadow maps"),
            size: w::Extent3d {
                width: RES,
                height: RES,
                depth_or_array_layers: CASCADES as u32,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: w::TextureDimension::D2,
            format: DEPTH,
            usage: Usage::TEXTURE_BINDING | Usage::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let depth = depth_tex.create_view(&w::TextureViewDescriptor {
            dimension: Some(w::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let depth_layers = std::array::from_fn(|i| {
            depth_tex.create_view(&w::TextureViewDescriptor {
                dimension: Some(w::TextureViewDimension::D2),
                base_array_layer: i as u32,
                array_layer_count: Some(1),
                ..Default::default()
            })
        });
        // Linear compare filtering gives a bilinear 2x2 PCF per tap.
        let sampler = d.create_sampler(&w::SamplerDescriptor {
            label: Some("shadow compare"),
            compare: Some(w::CompareFunction::LessEqual),
            mag_filter: w::FilterMode::Linear,
            min_filter: w::FilterMode::Linear,
            ..Default::default()
        });
        let buffer = |size| {
            d.create_buffer(&w::BufferDescriptor {
                label: Some("directional lighting"),
                size,
                usage: w::BufferUsages::UNIFORM | w::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        // Compute too: the probe bake (gi_bake.wgsl) includes the lighting prelude at group 0.
        let entry = |binding, ty| w::BindGroupLayoutEntry {
            binding,
            ty,
            visibility: w::ShaderStages::FRAGMENT | w::ShaderStages::COMPUTE,
            count: None,
        };
        // The wire grid is bounded to 256x256. Reuse one 64 KiB texture
        // across scene generations so the model and primitive bind groups stay valid.
        let visibility_texture = texture(
            d,
            [256, 256],
            Format::R8Uint,
            Usage::TEXTURE_BINDING | Usage::COPY_DST,
            "visibility grid",
        );
        let dynamic_uniform = d.create_buffer_init(&w::util::BufferInitDescriptor {
            label: Some("dynamic lights and atmosphere"),
            contents: bytemuck::bytes_of(&DynamicLightsGpu::zeroed()),
            usage: w::BufferUsages::UNIFORM | w::BufferUsages::COPY_DST,
        });
        let mut light_entries = vec![
            entry(
                0,
                w::BindingType::Buffer {
                    ty: w::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
            ),
            entry(
                1,
                w::BindingType::Texture {
                    sample_type: w::TextureSampleType::Depth,
                    view_dimension: w::TextureViewDimension::D2Array,
                    multisampled: false,
                },
            ),
            entry(
                2,
                w::BindingType::Sampler(w::SamplerBindingType::Comparison),
            ),
            entry(
                3,
                w::BindingType::Texture {
                    sample_type: w::TextureSampleType::Uint,
                    view_dimension: w::TextureViewDimension::D2,
                    multisampled: false,
                },
            ),
            entry(
                4,
                w::BindingType::Buffer {
                    ty: w::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
            ),
            entry(
                5,
                w::BindingType::Buffer {
                    ty: w::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
            ),
            entry(
                6,
                w::BindingType::Texture {
                    sample_type: w::TextureSampleType::Float { filterable: true },
                    view_dimension: w::TextureViewDimension::D2,
                    multisampled: false,
                },
            ),
            entry(
                7,
                w::BindingType::Texture {
                    sample_type: w::TextureSampleType::Float { filterable: true },
                    view_dimension: w::TextureViewDimension::Cube,
                    multisampled: false,
                },
            ),
            entry(8, w::BindingType::Sampler(w::SamplerBindingType::Filtering)),
            entry(
                9,
                w::BindingType::Buffer {
                    ty: w::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
            ),
            entry(
                10,
                w::BindingType::Buffer {
                    ty: w::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
            ),
        ];
        light_entries.extend(super::gi::light_entries(entry));
        // Surface weathering + decals (§8.3e): bindings 12-17 (11 is the GI resolve).
        light_entries.extend(super::surface::light_entries(entry));
        // Volumetric cloud shadow map (ADR-025): binding 18 (12-17 are the surface data).
        light_entries.push(entry(
            18,
            w::BindingType::Texture {
                sample_type: w::TextureSampleType::Float { filterable: true },
                view_dimension: w::TextureViewDimension::D2,
                multisampled: false,
            },
        ));
        // Physically based aerial-view volume (docs/08 §8.3o): binding 19.
        light_entries.push(entry(
            19,
            w::BindingType::Texture {
                sample_type: w::TextureSampleType::Float { filterable: true },
                view_dimension: w::TextureViewDimension::D3,
                multisampled: false,
            },
        ));
        let layout = d.create_bind_group_layout(&w::BindGroupLayoutDescriptor {
            label: Some("light and shadow"),
            entries: &light_entries,
        });
        let trace_entries: Vec<_> = light_entries
            .iter()
            .filter(|e| TRACE_BINDINGS.contains(&e.binding))
            .copied()
            .collect();
        let trace_layout = d.create_bind_group_layout(&w::BindGroupLayoutDescriptor {
            label: Some("GI trace lighting"),
            entries: &trace_entries,
        });
        let voxel_entries = super::gi::voxel_entries();
        let gi_voxel_layout = d.create_bind_group_layout(&w::BindGroupLayoutDescriptor {
            label: Some("GI voxel bake"),
            entries: &voxel_entries,
        });
        let raster_entries: Vec<_> = light_entries
            .iter()
            .chain(&voxel_entries)
            .copied()
            .collect();
        let gi_raster_layout = d.create_bind_group_layout(&w::BindGroupLayoutDescriptor {
            label: Some("GI terrain bake"),
            entries: &raster_entries,
        });
        let ao_view = texture(
            d,
            [1, 1],
            super::realism::AO_FORMAT,
            Usage::TEXTURE_BINDING | Usage::RENDER_ATTACHMENT,
            "screen AO placeholder",
        )
        .create_view(&Default::default());
        let env_texture = d.create_texture(&w::TextureDescriptor {
            label: Some("sky IBL prefiltered cube"),
            size: w::Extent3d {
                width: super::realism::ENV_SIZE,
                height: super::realism::ENV_SIZE,
                depth_or_array_layers: 6,
            },
            mip_level_count: super::realism::ENV_MIPS,
            sample_count: 1,
            dimension: w::TextureDimension::D2,
            format: super::realism::ENV_FORMAT,
            usage: Usage::TEXTURE_BINDING | Usage::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let env_view = env_texture.create_view(&w::TextureViewDescriptor {
            dimension: Some(w::TextureViewDimension::Cube),
            ..Default::default()
        });
        let env_sampler = d.create_sampler(&w::SamplerDescriptor {
            label: Some("sky IBL"),
            mag_filter: w::FilterMode::Linear,
            min_filter: w::FilterMode::Linear,
            mipmap_filter: w::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let realism_buffer = |label| {
            d.create_buffer(&w::BufferDescriptor {
                label: Some(label),
                size: size_of::<super::realism::RealismGpu>() as u64,
                usage: w::BufferUsages::UNIFORM | w::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let realism_uniform = realism_buffer("realism uniform");
        let realism_bake_uniform = realism_buffer("realism uniform (GI bake)");
        let sh_buffer = d.create_buffer(&w::BufferDescriptor {
            label: Some("sky SH9 irradiance"),
            size: 9 * 16,
            usage: w::BufferUsages::UNIFORM | w::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let cloud_shadow_view = texture(
            d,
            [1, 1],
            super::clouds::SHADOW_FORMAT,
            Usage::TEXTURE_BINDING | Usage::RENDER_ATTACHMENT,
            "cloud shadow placeholder",
        )
        .create_view(&Default::default());
        Self {
            gi_half: texture(
                d,
                [1, 1],
                super::realism::AO_FORMAT,
                Usage::TEXTURE_BINDING | Usage::RENDER_ATTACHMENT,
                "GI half-res placeholder",
            )
            .create_view(&Default::default()),
            gi_cameras: std::array::from_fn(|_| buffer(size_of::<super::abi::CameraGpu>() as u64)),
            gi_voxel_layout,
            gi_raster_layout,
            trace_layout,
            visibility_view: visibility_texture.create_view(&Default::default()),
            visibility_texture,
            visibility_uniform: buffer(32),
            visibility: None,
            dynamic_uniform,
            last_dynamic: DynamicLightsGpu::zeroed(),
            depth,
            depth_layers,
            sampler,
            layout,
            matrices: std::array::from_fn(|_| buffer(size_of::<super::abi::CameraGpu>() as u64)),
            active_cascades: 1,
            cascade_clips: [Mat4::IDENTITY; CASCADES],
            params: buffer(PARAMS_FLOATS as u64 * 4),
            bounds: [[0.; 3]; 2],
            clip: Mat4::IDENTITY.to_cols_array(),
            sun_dir: [0.0, 1.0, 0.0],
            ao_view,
            env_texture,
            env_view,
            env_sampler,
            realism_uniform,
            realism_bake_uniform,
            sh_buffer,
            surface: super::surface::SurfaceBindings::new(d, q),
            cloud_shadow_view,
            cloud_shadow: [[0.0; 4]; 2],
            aerial_view: d
                .create_texture(&w::TextureDescriptor {
                    label: Some("aerial-view placeholder"),
                    size: w::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: w::TextureDimension::D3,
                    format: super::atmosphere::LUT_FORMAT,
                    usage: Usage::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&Default::default()),
            atmos: None,
        }
    }
    pub fn group(&self, d: &w::Device, layout: &w::BindGroupLayout) -> w::BindGroup {
        d.create_bind_group(&w::BindGroupDescriptor {
            label: Some("lighting"),
            layout,
            entries: &self.entries(&self.realism_uniform),
        })
    }
    /// The subset of the lighting group the probe trace binds (`trace_layout`).
    pub fn trace_group(&self, d: &w::Device) -> w::BindGroup {
        let entries: Vec<_> = self
            .entries(&self.realism_bake_uniform)
            .into_iter()
            .filter(|e| TRACE_BINDINGS.contains(&e.binding))
            .collect();
        d.create_bind_group(&w::BindGroupDescriptor {
            label: Some("GI trace lighting"),
            layout: &self.trace_layout,
            entries: &entries,
        })
    }
    /// The lighting group plus the GI voxel bake bindings (terrain bake pipelines).
    pub fn gi_raster_group(
        &self,
        d: &w::Device,
        voxel: [w::BindingResource<'_>; 3],
    ) -> w::BindGroup {
        let mut entries = self.entries(&self.realism_bake_uniform);
        entries.extend(super::gi::voxel_group_entries(voxel));
        d.create_bind_group(&w::BindGroupDescriptor {
            label: Some("GI terrain bake"),
            layout: &self.gi_raster_layout,
            entries: &entries,
        })
    }
    /// Every lighting binding, with `realism` (main or GI-bake pass type) at binding 9.
    fn entries<'a>(&'a self, realism: &'a w::Buffer) -> Vec<w::BindGroupEntry<'a>> {
        let mut out = vec![
            w::BindGroupEntry {
                binding: 0,
                resource: self.params.as_entire_binding(),
            },
            w::BindGroupEntry {
                binding: 1,
                resource: w::BindingResource::TextureView(&self.depth),
            },
            w::BindGroupEntry {
                binding: 2,
                resource: w::BindingResource::Sampler(&self.sampler),
            },
            w::BindGroupEntry {
                binding: 3,
                resource: w::BindingResource::TextureView(&self.visibility_view),
            },
            w::BindGroupEntry {
                binding: 4,
                resource: self.visibility_uniform.as_entire_binding(),
            },
            w::BindGroupEntry {
                binding: 5,
                resource: self.dynamic_uniform.as_entire_binding(),
            },
            w::BindGroupEntry {
                binding: 6,
                resource: w::BindingResource::TextureView(&self.ao_view),
            },
            w::BindGroupEntry {
                binding: 7,
                resource: w::BindingResource::TextureView(&self.env_view),
            },
            w::BindGroupEntry {
                binding: 8,
                resource: w::BindingResource::Sampler(&self.env_sampler),
            },
            w::BindGroupEntry {
                binding: 9,
                resource: realism.as_entire_binding(),
            },
            w::BindGroupEntry {
                binding: 10,
                resource: self.sh_buffer.as_entire_binding(),
            },
            w::BindGroupEntry {
                binding: 11,
                resource: w::BindingResource::TextureView(&self.gi_half),
            },
            w::BindGroupEntry {
                binding: 18,
                resource: w::BindingResource::TextureView(&self.cloud_shadow_view),
            },
            w::BindGroupEntry {
                binding: 19,
                resource: w::BindingResource::TextureView(&self.aerial_view),
            },
        ];
        out.extend(self.surface.group_entries());
        out
    }
    pub fn set_visibility(
        &mut self,
        q: &w::Queue,
        next: Option<&Arc<agf_core::visibility::VisibilityGrid>>,
    ) -> Result<()> {
        if self.visibility.as_ref() == next {
            return Ok(());
        }
        let mut params = [0f32; 8];
        if let Some(grid) = next {
            let [w, h] = grid.size;
            ensure!(
                (1..=256).contains(&w)
                    && (1..=256).contains(&h)
                    && grid.cells.len() == (w * h) as usize
                    && grid.cell_size.is_finite()
                    && grid.cell_size > 0.
                    && grid.origin.into_iter().all(f32::is_finite),
                "invalid GPU visibility grid"
            );
            params[..5].copy_from_slice(&[
                grid.origin[0],
                grid.origin[1],
                grid.cell_size,
                w as f32,
                h as f32,
            ]);
            q.write_texture(
                self.visibility_texture.as_image_copy(),
                &grid.cells,
                w::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(w),
                    rows_per_image: Some(h),
                },
                w::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
        }
        q.write_buffer(&self.visibility_uniform, 0, bytemuck::cast_slice(&params));
        self.visibility = next.cloned();
        Ok(())
    }

    /// Reset cross-frame lighting state (visibility grid cache/uniform, cloud shadow placement,
    /// atmosphere frame, cached cascade/bounds metadata) for a brand-new resident request.
    pub fn reset_for_new_request(&mut self, q: &w::Queue) {
        self.visibility = None;
        q.write_buffer(&self.visibility_uniform, 0, bytemuck::cast_slice(&[0f32; 8]));
        self.cloud_shadow = [[0.0; 4]; 2];
        self.atmos = None;
        self.active_cascades = 1;
        self.cascade_clips = [Mat4::IDENTITY; CASCADES];
        self.bounds = [[0.; 3]; 2];
        self.clip = Mat4::IDENTITY.to_cols_array();
        self.sun_dir = [0.0, 1.0, 0.0];
    }
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        q: &w::Queue,
        scene: &Scene,
        environment: Option<Environment>,
        ext: Option<(&SceneLightingExt, &[PointLight])>,
        outdoor_bounds: Option<[[f32; 3]; 2]>,
        camera: Camera,
        seconds: f32,
        soft: SoftShadows,
        temporal_frame: f32,
        season: agf_core::season::SeasonState,
    ) {
        let env = environment.unwrap_or_default();
        let sun = env.sun_dir();
        self.sun_dir = sun.to_array();
        let casts = environment.is_some() && env.shadows;
        let mut matrices = [Mat4::IDENTITY; CASCADES];
        // Bounded scenes: one whole-scene cascade that covers every view distance.
        let mut splits = [f32::MAX; CASCADES];
        let mut texel = [0.0f32; CASCADES];
        let mut depth_span = [1.0f32; CASCADES];
        let mut cascades = 1;
        if casts {
            let orient = Mat4::look_to_rh(
                Vec3::ZERO,
                -sun,
                if sun.y.abs() > 0.999 {
                    Vec3::Z
                } else {
                    Vec3::Y
                },
            );
            let mut lo = Vec3::splat(f32::INFINITY);
            let mut hi = Vec3::splat(f32::NEG_INFINITY);
            let mut include = |v: Vec3| {
                let t = orient.transform_point3(v);
                lo = lo.min(t);
                hi = hi.max(t);
            };
            for x in [scene.bounds[0], scene.bounds[2]] {
                for z in [scene.bounds[1], scene.bounds[3]] {
                    include(Vec3::new(x, 0., z));
                }
            }
            if let Some([t_min, t_max]) = outdoor_bounds {
                for x in [t_min[0], t_max[0]] {
                    for y in [t_min[1], t_max[1]] {
                        for z in [t_min[2], t_max[2]] {
                            include(Vec3::new(x, y, z));
                        }
                    }
                }
            }
            for shape in scene.shapes.iter() {
                let model = shape.placement.model;
                let low = Vec3::from(shape.min);
                let size = Vec3::from(shape.max) - low;
                let mut bounds = |bone: Mat4| {
                    for x in [0., 1.] {
                        for y in [0., 1.] {
                            for z in [0., 1.] {
                                include(model.transform_point3(
                                    low + size * bone.transform_point3(Vec3::new(x, y, z)),
                                ));
                            }
                        }
                    }
                };
                if let Some(r) = shape.placement.mesh.as_ref().and_then(|m| m.rig.as_ref()) {
                    for m in r.palette(shape.placement.playback, seconds) {
                        bounds(m)
                    }
                } else {
                    bounds(Mat4::IDENTITY)
                }
            }
            lo -= Vec3::ONE;
            hi += Vec3::ONE;
            if let Some([t_min, t_max]) = outdoor_bounds {
                const MAX_OUTDOOR_SPAN: f32 = 140.0;
                let half = MAX_OUTDOOR_SPAN * 0.5;
                if hi.x - lo.x > MAX_OUTDOOR_SPAN || hi.y - lo.y > MAX_OUTDOOR_SPAN {
                    let inv = Mat4::from_cols_array(&camera.matrix()).inverse();
                    let near_c = inv.project_point3(Vec3::new(0.0, 0.0, 0.0));
                    let far_c = inv.project_point3(Vec3::new(0.0, 0.0, 0.85));
                    let dir = (far_c - near_c).normalize_or(Vec3::NEG_Z);
                    let eye = if camera.eye[3] > 0.5 {
                        Vec3::new(camera.eye[0], camera.eye[1], camera.eye[2])
                    } else {
                        (Vec3::from(t_min) + Vec3::from(t_max)) * 0.5
                    };
                    let world_focus =
                        (eye + dir * 28.0).clamp(Vec3::from(t_min), Vec3::from(t_max));
                    let lf = orient.transform_point3(world_focus);
                    if hi.x - lo.x > MAX_OUTDOOR_SPAN {
                        lo.x = lo.x.max(lf.x - half);
                        hi.x = hi.x.min(lf.x + half);
                        if hi.x - lo.x < 10.0 {
                            lo.x = lf.x - half;
                            hi.x = lf.x + half;
                        }
                    }
                    if hi.y - lo.y > MAX_OUTDOOR_SPAN {
                        lo.y = lo.y.max(lf.y - half);
                        hi.y = hi.y.min(lf.y + half);
                        if hi.y - lo.y < 10.0 {
                            lo.y = lf.y - half;
                            hi.y = lf.y + half;
                        }
                    }
                }
            }
            let span = hi - lo;
            let center = (lo + hi) * 0.5;
            let cx = (center.x / span.x * RES as f32).round() * span.x / RES as f32;
            let cy = (center.y / span.y * RES as f32).round() * span.y / RES as f32;
            let matrix = Mat4::orthographic_rh(
                cx - span.x / 2.,
                cx + span.x / 2.,
                cy - span.y / 2.,
                cy + span.y / 2.,
                -hi.z,
                -lo.z,
            ) * orient;
            self.bounds = [lo.to_array(), hi.to_array()];
            matrices[0] = matrix;
            texel[0] = span.x.max(span.y) / RES as f32;
            depth_span[0] = (hi.z - lo.z).max(1e-3);
            if outdoor_bounds.is_some() && camera.eye[3] > 0.5 {
                // Cascades: practical split scheme over the camera frustum, each slice fitted
                // with a bounding sphere (rotation-stable size) whose centre snaps to whole
                // shadow texels in light space so edges do not shimmer as the camera moves.
                let inv = Mat4::from_cols_array(&camera.matrix()).inverse();
                let eye = Vec3::new(camera.eye[0], camera.eye[1], camera.eye[2]);
                let ndc = [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)];
                let near_pts = ndc.map(|(x, y)| inv.project_point3(Vec3::new(x, y, 0.0)));
                let far_pts = ndc.map(|(x, y)| inv.project_point3(Vec3::new(x, y, 1.0)));
                let fwd = ((far_pts[0] + far_pts[2]) * 0.5 - (near_pts[0] + near_pts[2]) * 0.5)
                    .normalize_or(Vec3::NEG_Z);
                let near_d = (near_pts[0] - eye).dot(fwd).max(0.01);
                let far_d = (far_pts[0] - eye).dot(fwd).max(near_d + 1.0);
                let shadow_dist = if soft.enabled || soft.shadow_distance_m != SHADOW_DISTANCE {
                    soft.shadow_distance_m.clamp(10.0, 2000.0)
                } else {
                    SHADOW_DISTANCE
                };
                let max_d = shadow_dist.min(far_d);
                let lambda = 0.82;
                let split_at = |i: usize| {
                    let f = i as f32 / CASCADES as f32;
                    let log = near_d * (max_d / near_d).powf(f);
                    let uni = near_d + (max_d - near_d) * f;
                    lambda * log + (1.0 - lambda) * uni
                };
                let point_at = |k: usize, d: f32| {
                    let t = ((d - near_d) / (far_d - near_d)).clamp(0.0, 1.0);
                    near_pts[k].lerp(far_pts[k], t)
                };
                for c in 0..CASCADES {
                    let (d0, d1) = (split_at(c), split_at(c + 1));
                    let corners: Vec<Vec3> = (0..4)
                        .flat_map(|k| [point_at(k, d0), point_at(k, d1)])
                        .collect();
                    let centre = corners.iter().copied().sum::<Vec3>() / corners.len() as f32;
                    let radius = corners
                        .iter()
                        .map(|p| p.distance(centre))
                        .fold(0.0f32, f32::max);
                    let radius = (radius * 16.0).ceil() / 16.0;
                    let texel_size = 2.0 * radius / RES as f32;
                    let lc = orient.transform_point3(centre);
                    let sx = (lc.x / texel_size).round() * texel_size;
                    let sy = (lc.y / texel_size).round() * texel_size;
                    matrices[c] = Mat4::orthographic_rh(
                        sx - radius,
                        sx + radius,
                        sy - radius,
                        sy + radius,
                        -hi.z - 2.0,
                        -lo.z + 2.0,
                    ) * orient;
                    splits[c] = d1;
                    texel[c] = texel_size;
                    depth_span[c] = (hi.z - lo.z + 4.0).max(1e-3);
                }
                cascades = CASCADES;
            }
        }
        self.active_cascades = cascades;
        self.cascade_clips = matrices;
        self.clip = matrices[0].to_cols_array();
        for (c, m) in matrices.iter().enumerate() {
            let shadow_camera = super::abi::CameraGpu::new(*m, [sun.x, sun.y, sun.z, 0.], RES, RES);
            q.write_buffer(&self.matrices[c], 0, bytemuck::bytes_of(&shadow_camera));
        }
        let mut data = [0.; PARAMS_FLOATS];
        for (c, m) in matrices.iter().enumerate() {
            data[c * 16..c * 16 + 16].copy_from_slice(&m.to_cols_array());
        }
        let o = CASCADES * 16;
        // With the physically based atmosphere the direct sun is what reaches the camera.
        let sun_e = self.atmos.map_or(env.illuminance / 10000., |f| f.sun.ground_engine);
        data[o..o + 4].copy_from_slice(&[sun.x, sun.y, sun.z, sun_e]);
        data[o + 4..o + 8].copy_from_slice(&camera.eye);
        data[o + 8..o + 12].copy_from_slice(&[
            env.ambient / 1000.,
            f32::from(casts),
            f32::from(environment.is_some()),
            seconds,
        ]);
        data[o + 12..o + 16].copy_from_slice(&splits);
        data[o + 16..o + 20].copy_from_slice(&texel);
        data[o + 20..o + 24].copy_from_slice(&depth_span);
        let tan_half_sun = if soft.enabled {
            (soft.sun_angular_diameter_deg.clamp(0.05, 10.0).to_radians() * 0.5).tan()
        } else {
            0.0
        };
        let min_tex = soft.min_filter_texels.clamp(0.0, 64.0);
        let max_tex = soft.max_filter_texels.clamp(min_tex.max(0.5), 64.0);
        data[o + 24..o + 28].copy_from_slice(&[
            tan_half_sun,
            soft.max_blocker_distance_m.clamp(1.0, 2000.0),
            min_tex,
            max_tex,
        ]);
        data[o + 28..o + 32].copy_from_slice(&[
            f32::from(soft.far_terrain_shadows),
            soft.far_terrain_max_distance_m.clamp(50.0, 32000.0),
            soft.far_terrain_softness.clamp(0.1, 20.0),
            soft.cascade_blend.clamp(0.0, 0.35),
        ]);
        data[o + 32..o + 36].copy_from_slice(&[temporal_frame, 0.0, 0.0, 0.0]);
        let (season_a, season_b) = season.gpu_words();
        data[o + 36..o + 40].copy_from_slice(&season_a);
        data[o + 40..o + 44].copy_from_slice(&season_b);
        q.write_buffer(&self.params, 0, bytemuck::cast_slice(&data));

        // Pack up to 16 dynamic lights (merging VFX lights + scene dynamic lights) + atmosphere
        let mut gpu_dyn = DynamicLightsGpu::zeroed();
        if let Some((lighting_ext, vfx_lights)) = ext {
            let mut active: Vec<(PointLight, f32)> = Vec::new();
            for l in vfx_lights.iter().chain(lighting_ext.lights.iter()) {
                if l.intensity > 0.0 && l.range > 0.0 {
                    let eff =
                        l.intensity * eval_flicker(seconds, l.flicker_hz, l.flicker_amp, l.seed);
                    if eff > 0.0 {
                        active.push((*l, eff));
                    }
                }
            }
            if active.len() > MAX_DYNAMIC_LIGHTS {
                active.sort_by(|a, b| (b.1 * b.0.range).total_cmp(&(a.1 * a.0.range)));
                active.truncate(MAX_DYNAMIC_LIGHTS);
            }
            for (slot, (l, eff_intensity)) in active.iter().enumerate() {
                let dir = Vec3::from(l.spot_dir).normalize_or(Vec3::NEG_Y);
                gpu_dyn.lights[slot] = GpuLight {
                    pos_range: [l.pos[0], l.pos[1], l.pos[2], l.range],
                    color_intensity: [l.color[0], l.color[1], l.color[2], *eff_intensity],
                    spot_dir_outer: [dir.x, dir.y, dir.z, l.spot_cos_outer],
                    spot_inner_flags: [l.spot_cos_inner, 0.0, 0.0, 0.0],
                };
            }
            let atmo = &lighting_ext.atmosphere;
            let hemi = atmo.hemi_enabled;
            let fog = atmo.fog_density > 0.0;
            gpu_dyn.sky_spec = [
                atmo.sky_color[0],
                atmo.sky_color[1],
                atmo.sky_color[2],
                atmo.env_spec_strength.max(0.0),
            ];
            gpu_dyn.ground_hemi = [
                atmo.ground_color[0],
                atmo.ground_color[1],
                atmo.ground_color[2],
                f32::from(hemi),
            ];
            gpu_dyn.fog_color_density = [
                atmo.fog_color[0],
                atmo.fog_color[1],
                atmo.fog_color[2],
                atmo.fog_density.max(0.0),
            ];
            gpu_dyn.fog_params = [
                atmo.fog_height_falloff.max(0.0),
                atmo.fog_start.max(0.0),
                0.0,
                0.0,
            ];
            gpu_dyn.counts = [active.len() as u32, u32::from(hemi), u32::from(fog), 1];
            gpu_dyn.sun_color = [
                atmo.sun_color[0],
                atmo.sun_color[1],
                atmo.sun_color[2],
                atmo.sun_inscatter.max(0.0),
            ];
            gpu_dyn.aerial = atmo.aerial.gpu();
            gpu_dyn.foliage = atmo.foliage_lighting.gpu();
            if let Some(f) = &self.atmos {
                // One source: the sun's colour is the atmosphere's transmittance at the camera.
                gpu_dyn.sun_color[..3].copy_from_slice(&f.sun.color);
                gpu_dyn.atmos = f.lighting_words();
            }
        }
        gpu_dyn.cloud_shadow = self.cloud_shadow;
        // A foliage-only edit leaves the rest of the lighting uniform resident.
        let (prefix, foliage) = bytemuck::bytes_of(&gpu_dyn).split_at(FOLIAGE_GPU_OFFSET);
        let (last_prefix, last_foliage) =
            bytemuck::bytes_of(&self.last_dynamic).split_at(FOLIAGE_GPU_OFFSET);
        if prefix != last_prefix {
            q.write_buffer(&self.dynamic_uniform, 0, bytemuck::bytes_of(&gpu_dyn));
        } else if foliage != last_foliage {
            q.write_buffer(&self.dynamic_uniform, FOLIAGE_GPU_OFFSET as u64, foliage);
        }
        self.last_dynamic = gpu_dyn;
    }
}

pub fn shadow_pipeline(
    d: &w::Device,
    shader: &w::ShaderModule,
    buffers: &[Option<w::VertexBufferLayout<'_>>],
    layout: Option<&w::PipelineLayout>,
    mask: bool,
    cache: Option<&w::PipelineCache>,
) -> w::RenderPipeline {
    shadow_pipeline_with_vertex_constants(d, shader, buffers, layout, mask, &[], cache)
}

pub(super) fn shadow_pipeline_with_vertex_constants(
    d: &w::Device,
    shader: &w::ShaderModule,
    buffers: &[Option<w::VertexBufferLayout<'_>>],
    layout: Option<&w::PipelineLayout>,
    mask: bool,
    constants: &[(&str, f64)],
    cache: Option<&w::PipelineCache>,
) -> w::RenderPipeline {
    d.create_counted_render_pipeline(&w::RenderPipelineDescriptor {
        label: Some("shadow caster"),
        layout,
        vertex: w::VertexState {
            module: shader,
            entry_point: Some("vertex"),
            buffers,
            compilation_options: w::PipelineCompilationOptions { constants, ..Default::default() },
        },
        primitive: Default::default(),
        depth_stencil: Some(w::DepthStencilState {
            format: DEPTH,
            depth_write_enabled: Some(true),
            depth_compare: Some(w::CompareFunction::LessEqual),
            stencil: Default::default(),
            bias: w::DepthBiasState {
                constant: 2,
                slope_scale: 2.,
                clamp: 0.,
            },
        }),
        multisample: Default::default(),
        fragment: mask.then_some(w::FragmentState {
            module: shader,
            entry_point: Some("shadow_fragment"),
            targets: &[],
            compilation_options: Default::default(),
        }),
        multiview_mask: None,
        cache,
    })
}

#[cfg(test)]
mod foliage_layout_tests {
    use super::*;

    #[test]
    fn foliage_lighting_dynamic_uniform_matches_wgsl_layout() {
        use wgpu::naga;
        let baseline = shader(include_str!("impostor.wgsl"), 2);
        let [source, _] = super::super::foliage_light::sources(
            super::super::shader_hot::ShaderUnit::Impostor,
            &baseline, include_str!("lighting_foliage.wgsl"), include_str!("lighting_vbao.wgsl"),
        ).unwrap();
        let module = naga::front::wgsl::parse_str(&source).expect("parse lighting WGSL");
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .expect("validate lighting WGSL");
        let (_, ty) = module
            .types
            .iter()
            .find(|(_, ty)| ty.name.as_deref() == Some("DynamicLightsGpu"))
            .expect("DynamicLightsGpu WGSL type");
        let naga::TypeInner::Struct { members, span } = &ty.inner else {
            panic!("DynamicLightsGpu is not a WGSL struct");
        };
        let tail = members.last().expect("DynamicLightsGpu must have members");
        assert_eq!(tail.name.as_deref(), Some("foliage"));
        assert_eq!(tail.offset as usize, FOLIAGE_GPU_OFFSET);
        assert_eq!(*span as usize, size_of::<DynamicLightsGpu>());
        let naga::TypeInner::Array { size: naga::ArraySize::Constant(count), stride, .. } =
            &module.types[tail.ty].inner
        else {
            panic!("foliage must be a fixed-size WGSL array");
        };
        assert_eq!(count.get(), 4);
        assert_eq!(*stride, 16);
    }

    #[test]
    fn season_lighting_data_tail_matches_wgsl_layout() {
        use wgpu::naga;
        let source = shader(include_str!("model.wgsl"), 2);
        let module = naga::front::wgsl::parse_str(&source).expect("parse lighting WGSL");
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .expect("validate lighting WGSL");
        let (_, ty) = module
            .types
            .iter()
            .find(|(_, ty)| ty.name.as_deref() == Some("LightingData"))
            .expect("LightingData WGSL type");
        let naga::TypeInner::Struct { members, span } = &ty.inner else {
            panic!("LightingData is not a WGSL struct");
        };
        assert_eq!(*span as usize, PARAMS_FLOATS * 4);
        let n = members.len();
        assert_eq!(members[n - 2].name.as_deref(), Some("season_a"));
        assert_eq!(members[n - 1].name.as_deref(), Some("season_b"));
        assert_eq!(members[n - 2].offset as usize, (PARAMS_FLOATS - 8) * 4);
        assert_eq!(members[n - 1].offset as usize, (PARAMS_FLOATS - 4) * 4);
    }
}
