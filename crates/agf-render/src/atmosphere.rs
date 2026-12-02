//! Physically based sky and aerial perspective (docs/08 §8.3o, ADR-037): Hillaire 2020's LUT
//! pipeline ported from Bevy v0.19.1 (`bevy_pbr::atmosphere`, MIT OR Apache-2.0, THIRD_PARTY.md).
//!
//! Four compute passes fill
//! - the transmittance LUT (256×128, optical depth to the top of the atmosphere per height and
//!   zenith angle; Bruneton's parameterisation),
//! - the multiple-scattering LUT (32×32, Hillaire's isotropic infinite-order approximation),
//! - the sky-view LUT (400×200, sky radiance around the camera, horizon-dense latitude mapping),
//! - the aerial-view volume (32×32×32 froxels over the camera frustum, log in-scattering),
//!
//! all in radiance per unit top-of-atmosphere sun illuminance. The sky pass, the sky IBL bake
//! (so the SH9 fill and reflections), every lit surface's aerial perspective, the volumetric
//! clouds' aerial perspective and the fog colours read these, and the direct sun's colour and
//! illuminance at the camera come from the same transmittance (CPU mirror below), so the sky,
//! the sunlit cloud tops and the terrain share one source.
//!
//! Units (LIGHT-1, docs/08 §8.3l): the light rig's lux is the direct sun at the ground by
//! default ([`SunReference::Ground`]); the top-of-atmosphere illuminance is that divided by the
//! luminance of the transmittance toward the sun. Engine radiance = nits / 10000, engine
//! illuminance = lux / 10000.
//!
//! Off by default ([`AtmosphereScattering::enabled`] = false): no pass runs and the shaders keep
//! the analytic sky and the closed-form aerial perspective, byte-identical to before.
use super::*;
use glam::{Mat4, Vec3};
use std::hash::{Hash, Hasher};

pub(crate) const LUT_FORMAT: Format = Format::Rgba16Float;
pub const TRANSMITTANCE_SIZE: [u32; 2] = [256, 128];
pub const MULTISCATTERING_SIZE: [u32; 2] = [32, 32];
pub const SKY_VIEW_SIZE: [u32; 2] = [400, 200];
pub const AERIAL_SIZE: [u32; 3] = [32, 32, 32];
const TRANSMITTANCE_SAMPLES: u32 = 40;
const MULTISCATTERING_SAMPLES: u32 = 20;
const SKY_VIEW_SAMPLES: u32 = 24;
const AERIAL_SAMPLES_PER_SLICE: u32 = 10;
/// Rec. 709 luminance weights (linear sRGB).
const LUMA: [f64; 3] = [0.2126, 0.7152, 0.0722];

/// What the sun illuminance (`Environment::illuminance`, the light rig's `key_illuminance_lux`)
/// means when the atmosphere is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum SunReference {
    /// Direct sun at the camera after the atmosphere (the rig's key, LIGHT-1 calibration).
    #[default]
    Ground,
    /// Sun above the atmosphere (≈ 128 000 lux for Earth); the ground value follows from the
    /// transmittance, so a low sun dims and reddens by itself.
    Space,
}

/// Atmosphere medium and planet (world file `atmosphere.scattering`). Defaults are Hillaire
/// 2020's Earth (the values Bevy's `Atmosphere::EARTH` carried up to 0.18).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AtmosphereScattering {
    pub enabled: bool,
    pub bottom_radius_m: f32,
    pub top_radius_m: f32,
    /// World Y of the planet surface (the atmosphere's altitude 0).
    pub sea_level_m: f32,
    /// Lambertian albedo of the planet below (multiple scattering, sky below the horizon).
    pub ground_albedo: [f32; 3],
    /// Rayleigh scattering per metre at sea level (linear sRGB primaries).
    pub rayleigh_scattering: [f32; 3],
    pub rayleigh_scale_height_m: f32,
    /// Mie scattering / absorption per metre at sea level.
    pub mie_scattering: f32,
    pub mie_absorption: f32,
    pub mie_scale_height_m: f32,
    /// Cornette-Shanks asymmetry.
    pub mie_g: f32,
    /// Ozone absorption per metre at the peak of its tent profile.
    pub ozone_absorption: [f32; 3],
    pub ozone_center_m: f32,
    pub ozone_width_m: f32,
    /// Far end of the aerial-view volume (its slices are linear in distance).
    pub aerial_max_distance_m: f32,
    pub sun_reference: SunReference,
    /// Upper bound on the solar-disc radiance in engine units (half-float headroom and bloom;
    /// the physical disc is ~10⁴ times brighter than the sky).
    pub sun_disc_radiance_cap: f32,
    /// Optional near-field aerosol, independent of the planetary LUTs.
    pub sun_shafts: super::SunShafts,
}

impl Default for AtmosphereScattering {
    fn default() -> Self {
        Self::earth(false)
    }
}

impl AtmosphereScattering {
    pub const fn earth(enabled: bool) -> Self {
        Self {
            enabled,
            bottom_radius_m: 6_360_000.0,
            top_radius_m: 6_460_000.0,
            sea_level_m: 0.0,
            ground_albedo: [0.3; 3],
            rayleigh_scattering: [5.802e-6, 13.558e-6, 33.1e-6],
            rayleigh_scale_height_m: 8_000.0,
            mie_scattering: 3.996e-6,
            mie_absorption: 0.444e-6,
            mie_scale_height_m: 1_200.0,
            mie_g: 0.8,
            ozone_absorption: [0.650e-6, 1.881e-6, 0.085e-6],
            ozone_center_m: 25_000.0,
            ozone_width_m: 30_000.0,
            aerial_max_distance_m: 32_000.0,
            sun_reference: SunReference::Ground,
            sun_disc_radiance_cap: 2_000.0,
            sun_shafts: super::SunShafts::DEFAULT,
        }
    }

    pub(crate) fn hash_into(&self, h: &mut impl Hasher) {
        self.enabled.hash(h);
        self.sun_reference.hash(h);
        for v in self
            .ground_albedo
            .into_iter()
            .chain(self.rayleigh_scattering)
            .chain(self.ozone_absorption)
            .chain([
                self.bottom_radius_m,
                self.top_radius_m,
                self.sea_level_m,
                self.rayleigh_scale_height_m,
                self.mie_scattering,
                self.mie_absorption,
                self.mie_scale_height_m,
                self.mie_g,
                self.ozone_center_m,
                self.ozone_width_m,
                self.aerial_max_distance_m,
                self.sun_disc_radiance_cap,
            ])
        {
            v.to_bits().hash(h);
        }
    }

    /// Hash of what the transmittance and multiple-scattering LUTs depend on.
    fn medium_key(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.hash_into(&mut h);
        h.finish()
    }

    /// Extinction per metre at `altitude_m` (CPU mirror of `medium_at` in atmosphere.wgsl).
    pub fn extinction(&self, altitude_m: f64) -> [f64; 3] {
        let alt = altitude_m.max(0.0);
        let rho_r = (-alt / self.rayleigh_scale_height_m.max(1.0) as f64).exp();
        let rho_m = (-alt / self.mie_scale_height_m.max(1.0) as f64).exp();
        let half = (self.ozone_width_m as f64 * 0.5).max(1.0);
        let rho_o = (1.0 - (alt - self.ozone_center_m as f64).abs() / half).max(0.0);
        let mie = (self.mie_scattering + self.mie_absorption) as f64 * rho_m;
        std::array::from_fn(|i| {
            self.rayleigh_scattering[i] as f64 * rho_r + mie + self.ozone_absorption[i] as f64 * rho_o
        })
    }

    /// Optical depth from altitude `altitude_m` along a ray with zenith cosine `mu` to the top of
    /// the atmosphere, or `None` when the ray hits the planet. Midpoint rule with `samples` steps.
    pub fn optical_depth(&self, altitude_m: f64, mu: f64, samples: u32) -> Option<[f64; 3]> {
        let rb = self.bottom_radius_m as f64;
        let rt = self.top_radius_m as f64;
        let r = rb + altitude_m.max(0.0);
        let mu = mu.clamp(-1.0, 1.0);
        if mu < 0.0 && r * r * (mu * mu - 1.0) + rb * rb >= 0.0 {
            return None;
        }
        let t_max = (-r * mu + (r * r * (mu * mu - 1.0) + rt * rt).max(0.0).sqrt()).max(0.0);
        let n = samples.max(1);
        let dt = t_max / n as f64;
        let mut depth = [0.0; 3];
        for i in 0..n {
            let t = (i as f64 + 0.5) * dt;
            let rr = (t * t + 2.0 * r * mu * t + r * r).sqrt();
            let e = self.extinction(rr - rb);
            for c in 0..3 {
                depth[c] += e[c] * dt;
            }
        }
        Some(depth)
    }

    /// Transmittance from `altitude_m` toward zenith cosine `mu` (0 when the planet blocks it).
    pub fn transmittance(&self, altitude_m: f64, mu: f64) -> [f64; 3] {
        self.optical_depth(altitude_m, mu, 2048)
            .map_or([0.0; 3], |d| d.map(|v| (-v).exp()))
    }

    /// The direct sun at a camera `eye_y` (world) for the sun direction and the illuminance of
    /// `env` (lux, interpreted by `sun_reference`).
    pub fn sun(&self, sun_dir: Vec3, illuminance_lux: f32, eye_y: f32) -> AtmosphereSun {
        let altitude_m = (eye_y - self.sea_level_m).max(1.0) as f64;
        let t = self.transmittance(altitude_m, sun_dir.normalize_or(Vec3::Y).y as f64);
        let y = LUMA[0] * t[0] + LUMA[1] * t[1] + LUMA[2] * t[2];
        // Below about 5 % transmitted luminance (sun at or under the horizon) the colour is
        // undefined; keep it finite and let the illuminance go to zero.
        let y_safe = y.max(0.05);
        let (toa_lux, ground_lux) = match self.sun_reference {
            SunReference::Ground => (illuminance_lux as f64 / y_safe, illuminance_lux as f64 * (y / y_safe).min(1.0)),
            SunReference::Space => (illuminance_lux as f64, illuminance_lux as f64 * y),
        };
        AtmosphereSun {
            transmittance: t.map(|v| v as f32),
            color: t.map(|v| (v / y_safe) as f32),
            toa_engine: (toa_lux / 10_000.0) as f32,
            ground_engine: (ground_lux / 10_000.0) as f32,
            altitude_m: altitude_m as f32,
        }
    }
}

/// The direct sun derived from the atmosphere for one frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AtmosphereSun {
    /// Transmittance from the top of the atmosphere to the camera along the sun direction.
    pub transmittance: [f32; 3],
    /// Luminance-normalised sun colour at the camera (white sun above the atmosphere).
    pub color: [f32; 3],
    /// Sun illuminance above the atmosphere, engine units (lux / 10000).
    pub toa_engine: f32,
    /// Direct sun illuminance at the camera, engine units.
    pub ground_engine: f32,
    /// Camera altitude above `sea_level_m` (≥ 1 m).
    pub altitude_m: f32,
}

/// Everything one frame of the atmosphere passes and its consumers need.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AtmosphereFrame {
    pub params: AtmosphereScattering,
    pub sun: AtmosphereSun,
    pub sun_dir: Vec3,
    pub eye: Vec3,
    /// Unjittered view-projection the aerial-view volume is built for.
    pub view_proj: Mat4,
}

impl AtmosphereFrame {
    pub fn new(params: AtmosphereScattering, env: &Environment, camera: &agf_core::Camera) -> Self {
        let sun_dir = env.sun_dir();
        let eye = Vec3::new(camera.eye[0], camera.eye[1], camera.eye[2]);
        Self {
            params,
            sun: params.sun(sun_dir, env.illuminance, eye.y),
            sun_dir,
            eye,
            view_proj: Mat4::from_cols_array(&camera.matrix()),
        }
    }

    /// Words for the lighting group's `dynamic_lights.atmos` (lighting.wgsl
    /// `apply_aerial_lut`): `[view-proj columns ×4] [sun TOA rgb, on] [eye, max distance]
    /// [βR rgb, sea level] [Mie extinction, HR, HM, slices]`.
    pub(crate) fn lighting_words(&self) -> [[f32; 4]; 8] {
        let p = &self.params;
        let c = self.view_proj.to_cols_array_2d();
        let toa = self.sun.toa_engine;
        let r = p.rayleigh_scattering;
        [
            c[0],
            c[1],
            c[2],
            c[3],
            [toa, toa, toa, 1.0],
            [self.eye.x, self.eye.y, self.eye.z, p.aerial_max_distance_m.max(1.0)],
            [r[0], r[1], r[2], p.sea_level_m],
            [
                p.mie_scattering + p.mie_absorption,
                p.rayleigh_scale_height_m.max(1.0),
                p.mie_scale_height_m.max(1.0),
                AERIAL_SIZE[2] as f32,
            ],
        ]
    }

    /// Hash of what the baked sky IBL depends on (camera altitude quantised to 50 m so a moving
    /// camera does not re-bake every frame).
    pub(crate) fn ibl_hash(&self, h: &mut impl Hasher) {
        self.params.hash_into(h);
        self.sun.toa_engine.to_bits().hash(h);
        ((self.sun.altitude_m / 50.0).round() as i32).hash(h);
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct AtmosphereLutGpu {
    rayleigh: [f32; 4],
    mie: [f32; 4],
    ozone: [f32; 4],
    geo: [f32; 4],
    albedo: [f32; 4],
    sun: [f32; 4],
    inv_view_proj: [f32; 16],
    eye: [f32; 4],
    counts: [u32; 4],
}

const _: () = assert!(size_of::<AtmosphereLutGpu>() == 192);

impl AtmosphereLutGpu {
    fn new(f: &AtmosphereFrame) -> Self {
        let p = &f.params;
        let r = p.rayleigh_scattering;
        let a = p.ground_albedo;
        let o = p.ozone_absorption;
        Self {
            rayleigh: [r[0], r[1], r[2], 1.0 / p.rayleigh_scale_height_m.max(1.0)],
            mie: [p.mie_scattering, p.mie_absorption, 1.0 / p.mie_scale_height_m.max(1.0), p.mie_g.clamp(-0.99, 0.99)],
            ozone: [o[0], o[1], o[2], p.ozone_center_m],
            geo: [p.bottom_radius_m, p.top_radius_m.max(p.bottom_radius_m + 1000.0), p.ozone_width_m * 0.5, f.sun.altitude_m],
            albedo: [a[0], a[1], a[2], p.aerial_max_distance_m.max(1.0)],
            sun: [f.sun_dir.x, f.sun_dir.y, f.sun_dir.z, AERIAL_SAMPLES_PER_SLICE as f32],
            inv_view_proj: f.view_proj.inverse().to_cols_array(),
            eye: [f.eye.x, f.eye.y, f.eye.z, p.sea_level_m],
            counts: [TRANSMITTANCE_SAMPLES, MULTISCATTERING_SAMPLES, SKY_VIEW_SAMPLES, 0],
        }
    }
}

/// GPU side: the four LUT passes and their textures.
pub(crate) struct AtmospherePass {
    uniform: w::Buffer,
    transmittance: w::Texture,
    pub(crate) sky_view_view: w::TextureView,
    pub(crate) aerial_view: w::TextureView,
    /// Linear, repeat in u (azimuth), clamp in v: the sky-view LUT's sampler.
    pub(crate) sky_sampler: w::Sampler,
    pipes: [w::ComputePipeline; 4],
    groups: [w::BindGroup; 4],
    medium_key: Option<u64>,
    #[cfg(feature = "shader-hot")]
    t_view: w::TextureView,
    #[cfg(feature = "shader-hot")]
    m_view: w::TextureView,
    #[cfg(feature = "shader-hot")]
    lut_sampler: w::Sampler,
}

impl AtmospherePass {
    pub(crate) fn new(d: &w::Device, cache: Option<&w::PipelineCache>) -> Self {
        let module = d.create_shader_module(w::ShaderModuleDescriptor {
            label: Some("atmosphere LUTs"),
            source: w::ShaderSource::Wgsl(
                crate::shader_hot::cold_source(crate::shader_hot::ShaderUnit::Atmosphere)
                    .into_single_source()
                    .into(),
            ),
        });
        let usage = Usage::TEXTURE_BINDING | Usage::STORAGE_BINDING | Usage::COPY_SRC;
        let tex2 = |[w_, h]: [u32; 2], label| {
            d.create_texture(&w::TextureDescriptor {
                label: Some(label),
                size: w::Extent3d { width: w_, height: h, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: w::TextureDimension::D2,
                format: LUT_FORMAT,
                usage,
                view_formats: &[],
            })
        };
        let transmittance = tex2(TRANSMITTANCE_SIZE, "atmosphere transmittance LUT");
        let multiscattering = tex2(MULTISCATTERING_SIZE, "atmosphere multiple-scattering LUT");
        let sky_view = tex2(SKY_VIEW_SIZE, "atmosphere sky-view LUT");
        let aerial = d.create_texture(&w::TextureDescriptor {
            label: Some("atmosphere aerial-view volume"),
            size: w::Extent3d {
                width: AERIAL_SIZE[0],
                height: AERIAL_SIZE[1],
                depth_or_array_layers: AERIAL_SIZE[2],
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: w::TextureDimension::D3,
            format: LUT_FORMAT,
            usage,
            view_formats: &[],
        });
        let view = |t: &w::Texture| t.create_view(&Default::default());
        let (t_view, m_view, s_view, a_view) = (view(&transmittance), view(&multiscattering), view(&sky_view), view(&aerial));
        let uniform = d.create_buffer(&w::BufferDescriptor {
            label: Some("atmosphere LUT uniform"),
            size: size_of::<AtmosphereLutGpu>() as u64,
            usage: w::BufferUsages::UNIFORM | w::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let lut_sampler = d.create_sampler(&w::SamplerDescriptor {
            label: Some("atmosphere LUT"),
            mag_filter: w::FilterMode::Linear,
            min_filter: w::FilterMode::Linear,
            ..Default::default()
        });
        let sky_sampler = d.create_sampler(&w::SamplerDescriptor {
            label: Some("atmosphere sky-view"),
            address_mode_u: w::AddressMode::Repeat,
            mag_filter: w::FilterMode::Linear,
            min_filter: w::FilterMode::Linear,
            ..Default::default()
        });
        let pipe = |entry: &str| {
            d.create_counted_compute_pipeline(&w::ComputePipelineDescriptor {
                label: Some(entry),
                layout: None,
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache,
            })
        };
        let pipes = ["transmittance_main", "multiscattering_main", "sky_view_main", "aerial_main"].map(pipe);
        use w::BindingResource as R;
        let make = |p: &w::ComputePipeline, label: &str, out: (u32, &w::TextureView), inputs: bool, ms: bool| {
            let mut entries = vec![
                w::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() },
                w::BindGroupEntry { binding: out.0, resource: R::TextureView(out.1) },
            ];
            if inputs {
                entries.push(w::BindGroupEntry { binding: 1, resource: R::TextureView(&t_view) });
                entries.push(w::BindGroupEntry { binding: 3, resource: R::Sampler(&lut_sampler) });
            }
            if ms {
                entries.push(w::BindGroupEntry { binding: 2, resource: R::TextureView(&m_view) });
            }
            d.create_bind_group(&w::BindGroupDescriptor {
                label: Some(label),
                layout: &p.get_bind_group_layout(0),
                entries: &entries,
            })
        };
        let groups = [
            make(&pipes[0], "atmosphere transmittance", (10, &t_view), false, false),
            make(&pipes[1], "atmosphere multiscattering", (11, &m_view), true, false),
            make(&pipes[2], "atmosphere sky-view", (12, &s_view), true, true),
            make(&pipes[3], "atmosphere aerial-view", (13, &a_view), true, true),
        ];
        Self {
            uniform,
            transmittance,
            sky_view_view: s_view,
            aerial_view: a_view,
            sky_sampler,
            pipes,
            groups,
            medium_key: None,
            #[cfg(feature = "shader-hot")]
            t_view,
            #[cfg(feature = "shader-hot")]
            m_view,
            #[cfg(feature = "shader-hot")]
            lut_sampler,
        }
    }

    #[cfg(feature = "shader-hot")]
    pub(crate) fn rebuild_pipelines(
        &mut self,
        d: &w::Device,
        module: &w::ShaderModule,
        cache: Option<&w::PipelineCache>,
    ) {
        let pipe = |entry: &str| {
            d.create_counted_compute_pipeline(&w::ComputePipelineDescriptor {
                label: Some(entry),
                layout: None,
                module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache,
            })
        };
        let pipes = [
            "transmittance_main",
            "multiscattering_main",
            "sky_view_main",
            "aerial_main",
        ]
        .map(pipe);
        use w::BindingResource as R;
        let make = |p: &w::ComputePipeline,
                    label: &str,
                    out: (u32, &w::TextureView),
                    inputs: bool,
                    ms: bool| {
            let mut entries = vec![
                w::BindGroupEntry {
                    binding: 0,
                    resource: self.uniform.as_entire_binding(),
                },
                w::BindGroupEntry {
                    binding: out.0,
                    resource: R::TextureView(out.1),
                },
            ];
            if inputs {
                entries.push(w::BindGroupEntry {
                    binding: 1,
                    resource: R::TextureView(&self.t_view),
                });
                entries.push(w::BindGroupEntry {
                    binding: 3,
                    resource: R::Sampler(&self.lut_sampler),
                });
            }
            if ms {
                entries.push(w::BindGroupEntry {
                    binding: 2,
                    resource: R::TextureView(&self.m_view),
                });
            }
            d.create_bind_group(&w::BindGroupDescriptor {
                label: Some(label),
                layout: &p.get_bind_group_layout(0),
                entries: &entries,
            })
        };
        self.groups = [
            make(&pipes[0], "atmosphere transmittance", (10, &self.t_view), false, false),
            make(&pipes[1], "atmosphere multiscattering", (11, &self.m_view), true, false),
            make(&pipes[2], "atmosphere sky-view", (12, &self.sky_view_view), true, true),
            make(&pipes[3], "atmosphere aerial-view", (13, &self.aerial_view), true, true),
        ];
        self.pipes = pipes;
        self.medium_key = None;
    }

    /// Reset the cached atmosphere medium key for a brand-new resident request so transmittance
    /// and multiple-scattering LUTs are freshly computed (sky-view and aerial-view already rebuild
    /// every frame).
    pub(crate) fn reset_for_new_request(&mut self) {
        self.medium_key = None;
    }

    /// Fill the LUTs for this frame: transmittance + multiple scattering when the medium
    /// changed, sky-view and aerial-view every frame (sun and camera move).
    pub(crate) fn encode(
        &mut self,
        q: &w::Queue,
        enc: &mut w::CommandEncoder,
        f: &AtmosphereFrame,
        mut profiler: Option<&mut super::timing::PassProfiler>,
    ) {
        let gpu_u = AtmosphereLutGpu::new(f);
        let bytes = bytemuck::bytes_of(&gpu_u);
        q.write_buffer(&self.uniform, 0, bytes);
        super::gpu_profile::record_buffer_upload(bytes.len() as u64);
        let key = f.params.medium_key();
        let scope = profiler.as_mut().and_then(|p| p.scope("atmosphere"));
        let mut pass = enc.begin_compute_pass(&w::ComputePassDescriptor {
            label: Some("atmosphere LUTs"),
            timestamp_writes: profiler.as_ref().and_then(|p| p.compute_writes(scope)),
        });
        let groups = |n: u32, k: u32| n.div_ceil(k);
        if self.medium_key != Some(key) {
            pass.set_pipeline(&self.pipes[0]);
            pass.set_bind_group(0, &self.groups[0], &[]);
            pass.dispatch_workgroups(groups(TRANSMITTANCE_SIZE[0], 8), groups(TRANSMITTANCE_SIZE[1], 8), 1);
            pass.set_pipeline(&self.pipes[1]);
            pass.set_bind_group(0, &self.groups[1], &[]);
            pass.dispatch_workgroups(MULTISCATTERING_SIZE[0], MULTISCATTERING_SIZE[1], 1);
            self.medium_key = Some(key);
        }
        pass.set_pipeline(&self.pipes[2]);
        pass.set_bind_group(0, &self.groups[2], &[]);
        pass.dispatch_workgroups(groups(SKY_VIEW_SIZE[0], 8), groups(SKY_VIEW_SIZE[1], 8), 1);
        pass.set_pipeline(&self.pipes[3]);
        pass.set_bind_group(0, &self.groups[3], &[]);
        pass.dispatch_workgroups(groups(AERIAL_SIZE[0], 8), groups(AERIAL_SIZE[1], 8), 1);
    }

    /// Read the transmittance LUT back (tests: GPU LUT against the CPU mirror).
    pub(crate) fn read_transmittance(&self, gpu: &Graphics) -> Result<Vec<[f32; 4]>> {
        let [width, height] = TRANSMITTANCE_SIZE;
        let row = (width * 8).next_multiple_of(w::COPY_BYTES_PER_ROW_ALIGNMENT);
        let d = &gpu.device;
        let buffer = d.create_buffer(&w::BufferDescriptor {
            label: Some("atmosphere transmittance readback"),
            size: (row * height) as u64,
            usage: w::BufferUsages::COPY_DST | w::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = d.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            self.transmittance.as_image_copy(),
            w::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: w::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(height) },
            },
            w::Extent3d { width, height, depth_or_array_layers: 1 },
        );
        let submission = gpu.queue.submit([enc.finish()]);
        let slice = buffer.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(w::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        gpu.wait(submission)?;
        rx.recv().context("transmittance readback channel")?.context("transmittance readback map")?;
        let data = slice.get_mapped_range()?;
        let mut out = Vec::with_capacity((width * height) as usize);
        for y in 0..height {
            let line = &data[(y * row) as usize..(y * row + width * 8) as usize];
            for px in line.chunks_exact(8) {
                out.push(std::array::from_fn(|c| half_to_f32(u16::from_le_bytes([px[c * 2], px[c * 2 + 1]]))));
            }
        }
        drop(data);
        buffer.unmap();
        Ok(out)
    }
}

/// Bruneton's transmittance-LUT texture coordinate for altitude and zenith cosine (CPU mirror of
/// `transmittance_r_mu_to_uv`, for tests that look the GPU LUT up).
pub fn transmittance_uv(p: &AtmosphereScattering, altitude_m: f64, mu: f64) -> [f64; 2] {
    let rb = p.bottom_radius_m as f64;
    let rt = p.top_radius_m as f64;
    let r = rb + altitude_m;
    let h = (rt * rt - rb * rb).sqrt();
    let rho = (r * r - rb * rb).max(0.0).sqrt();
    let d = (-r * mu + (r * r * (mu * mu - 1.0) + rt * rt).max(0.0).sqrt()).max(0.0);
    let (d_min, d_max) = (rt - r, rho + h);
    [(d - d_min) / (d_max - d_min), rho / h]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Closed-form zenith optical depth at sea level: ∫ exp(-h/H) dh over 0..100 km is
    /// H (1 - e^{-100 km / H}); the ozone tent integrates to absorption × half width.
    fn zenith_reference(p: &AtmosphereScattering) -> [f64; 3] {
        let top = (p.top_radius_m - p.bottom_radius_m) as f64;
        let hr = p.rayleigh_scale_height_m as f64;
        let hm = p.mie_scale_height_m as f64;
        let col_r = hr * (1.0 - (-top / hr).exp());
        let col_m = hm * (1.0 - (-top / hm).exp());
        let col_o = p.ozone_width_m as f64 * 0.5;
        std::array::from_fn(|i| {
            let d = p.rayleigh_scattering[i] as f64 * col_r
                + (p.mie_scattering + p.mie_absorption) as f64 * col_m
                + p.ozone_absorption[i] as f64 * col_o;
            (-d).exp()
        })
    }

    #[test]
    fn transmittance_zenith_matches_closed_form() {
        let p = AtmosphereScattering::earth(true);
        let t = p.transmittance(0.0, 1.0);
        let r = zenith_reference(&p);
        for c in 0..3 {
            assert!((t[c] - r[c]).abs() < 2e-4, "channel {c}: {} vs {}", t[c], r[c]);
        }
        // Hillaire's Earth: about 0.940 / 0.868 / 0.762 straight up.
        assert!((r[0] - 0.9404).abs() < 1e-3 && (r[1] - 0.8676).abs() < 1e-3 && (r[2] - 0.7623).abs() < 1e-3, "{r:?}");
    }

    #[test]
    fn transmittance_horizon_matches_chapman() {
        // Horizontal ray from sea level: optical depth = β · H · Ch(x, 90°) with the Chapman
        // grazing-incidence value Ch ≈ sqrt(π x / 2) (1 + 1/(8x)), x = (R + 0) / H. Ozone is
        // checked separately by brute force, so take it out here.
        let mut p = AtmosphereScattering::earth(true);
        p.ozone_absorption = [0.0; 3];
        let d = p.optical_depth(0.0, 0.0, 200_000).unwrap();
        let ch = |h: f64| {
            let x = p.bottom_radius_m as f64 / h;
            (std::f64::consts::PI * x / 2.0).sqrt() * (1.0 + 1.0 / (8.0 * x))
        };
        let hr = p.rayleigh_scale_height_m as f64;
        let hm = p.mie_scale_height_m as f64;
        for c in 0..3 {
            let want = p.rayleigh_scattering[c] as f64 * hr * ch(hr) + (p.mie_scattering + p.mie_absorption) as f64 * hm * ch(hm);
            assert!((d[c] / want - 1.0).abs() < 0.01, "channel {c}: {} vs Chapman {}", d[c], want);
        }
        // Earth's horizon is strongly reddened: blue optical depth ≈ 9.8, red ≈ 2.1.
        assert!(d[2] > 9.0 && d[2] < 10.5 && d[0] > 1.8 && d[0] < 2.4, "{d:?}");
        // The default sample count used for the sun agrees with the converged integral.
        let t = p.transmittance(0.0, 0.0);
        for c in 0..3 {
            assert!((t[c] / (-d[c]).exp() - 1.0).abs() < 0.01, "channel {c}");
        }
    }

    #[test]
    fn below_horizon_is_dark_and_sun_scales_follow_the_reference() {
        let p = AtmosphereScattering::earth(true);
        assert_eq!(p.transmittance(10.0, -0.2), [0.0; 3]);
        let dir = Vec3::new(0.0, 37f32.to_radians().sin(), -37f32.to_radians().cos());
        let s = p.sun(dir, 48_000.0, 20.0);
        // Ground reference: the rig's lux is what reaches the camera.
        assert!((s.ground_engine - 4.8).abs() < 1e-4, "{s:?}");
        let y = 0.2126 * s.color[0] + 0.7152 * s.color[1] + 0.0722 * s.color[2];
        assert!((y - 1.0).abs() < 1e-4 && s.color[0] > s.color[1] && s.color[1] > s.color[2], "{s:?}");
        assert!(s.toa_engine > s.ground_engine);
        let mut space = p;
        space.sun_reference = SunReference::Space;
        let s2 = space.sun(dir, 120_000.0, 20.0);
        assert!((s2.toa_engine - 12.0).abs() < 1e-4 && s2.ground_engine < 12.0 && s2.ground_engine > 8.0, "{s2:?}");
    }

    #[test]
    fn transmittance_uv_round_trip() {
        let p = AtmosphereScattering::earth(true);
        // zenith from the ground is u = 0, v = 0; the grazing horizon from the ground u = 1.
        let [u, v] = transmittance_uv(&p, 0.0, 1.0);
        assert!(u.abs() < 1e-9 && v.abs() < 1e-9);
        let [u, _] = transmittance_uv(&p, 0.0, 0.0);
        assert!((u - 1.0).abs() < 1e-6, "{u}");
    }
}
