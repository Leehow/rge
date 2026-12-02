//! Generic world builder: an `agf-world/0.1` file becomes a renderable outdoor bundle
//! ([`RivervaleWorld`]-compatible) with chunked near-field terrain, a far ring with real
//! mountains, snow and surface rules from the layer list, water bodies below
//! `terrain.water_level_m`, time-of-day lighting and aerial perspective.
//!
//! Nothing here is specific to a scene. Authored content that is not yet data enters through
//! `patches[].source = "builtin:<name>"` (see [`builtin_patch`]); the patch owns the ground
//! inside its rect (its own mesh terrain, water and placements) and its height function is
//! blended into the generated terrain around it.
use crate::outdoor_world::{self, PatchOptions, RivervaleWorld, TimeOfDay};
use agf_assets::{
    terrain_gen,
    world::{AerialPerspectiveDesc, CameraDesc, WaterDesc, WorldDesc},
};
use agf_core::mesh::grounding::{LintAsset, footprint_ground, grounding_lint, legacy_footprint_ground};
use agf_geom::{BuildingAnchor, Heightfield, Obstacle, Polyline};
use agf_wb_scatter::{LayerDesc, ScatterWorld};
use agf_render::{
    AerialPerspective, Atmosphere, FarMaterialLayer, GiCascade, GiSettings, OutdoorScene,
    OutdoorSky, OutdoorWater, RiverWaterMesh, RiverWaterVertex, TerrainFarMaterial, TerrainFarRing,
    TerrainHeightfield, TerrainRiverWetness, TerrainSnowRule, TerrainSurfaceRule, WaterVertex,
};
use agf_wb_river::{RiverChannel, RiverSurfaceMesh};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{collections::HashMap, path::Path, sync::Arc, time::Instant};

/// Loaded equirectangular HDRI sky background attached to [`WorldLook`].
#[derive(Clone, Debug, PartialEq)]
pub struct LoadedSkyHdri {
    pub preset: Option<String>,
    pub path: String,
    pub hdri: Arc<agf_render::SkyHdri>,
    pub analysis: agf_assets::hdri::HdriAnalysis,
    /// Manual yaw override (degrees); `None` rotates yaw so the HDRI sun matches the active sun azimuth.
    pub manual_rotation_deg: Option<f64>,
    pub align_sun: bool,
    pub exposure_ev: f64,
    pub target_sky_luminance: Option<f64>,
    pub ambient_tint_strength: f32,
    pub replace_clouds: bool,
}

/// World-file settings re-applied on top of a time-of-day preset.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WorldLook {
    pub water_level: f32,
    pub aerial: Option<AerialPerspectiveDesc>,
    pub water: Option<WaterDesc>,
    /// `sky.sun_elevation_deg` / `sky.sun_azimuth_deg` overrides.
    pub sun_elevation_deg: Option<f64>,
    pub sun_azimuth_deg: Option<f64>,
    /// `atmosphere.ground_color` override (lower-hemisphere ambient / IBL).
    pub ground_color: Option<[f32; 3]>,
    /// `sky.zenith_color` / `sky.horizon_color` overrides.
    pub zenith_color: Option<[f32; 3]>,
    pub horizon_color: Option<[f32; 3]>,
    pub sun_disc_deg: Option<f64>,
    /// Key colour from the light rig's `key_cct_k` (linear, luminance 1): the direct sun and the
    /// sky's sun tint.
    pub sun_color: Option<[f32; 3]>,
    /// Key illuminance (lux) from the light rig's `key_illuminance_lux`.
    pub sun_illuminance_lux: Option<f32>,
    /// `atmosphere.scattering` (docs/08 §8.3o): the physically based sky and aerial perspective.
    pub scattering: Option<agf_render::AtmosphereScattering>,
    /// `atmosphere.valley_fog`: shared low-altitude mist for near and distant terrain.
    pub valley_fog: agf_render::ValleyFog,
    /// `atmosphere.realism`: optional screen-space AO overrides (VBAO, multi-bounce AO).
    pub realism: Option<agf_assets::world::RealismDesc>,
    /// `sky.hdri` (SKY-HDRI): equirectangular visible sky + upper-hemisphere ambient tint.
    pub sky_hdri: Option<LoadedSkyHdri>,
    /// Resolved, enabled `render.look` (shared by cold builds and uniform hot edits).
    pub agx_look: Option<agf_render::AgxLook>,
    /// Time-of-day preset the world's `sky` sun/sky overrides belong to (`None` = apply to every
    /// time of day, used by per-camera `light_rig` overrides).
    pub sun_preset: Option<TimeOfDay>,
    /// `render.shadows`: resolved PCSS / cascade-blend / far-terrain-shadow GPU uniforms (default off).
    pub soft_shadows: agf_render::SoftShadows,
    /// Optional `render.shadows` descriptor for screen-space contact shadow overrides on `Realism`.
    pub shadow_desc: Option<agf_assets::world::ShadowDesc>,
}

impl WorldLook {
    /// Whether the world's `sky` sun direction / colour / illuminance overrides apply to `tod`.
    /// World-level `sky` overrides belong to `sky.preset` (so switching to GoldenHour / Dawn /
    /// Night keeps that preset's low sun and lights kit windows); per-camera `light_rig` sets
    /// `sun_preset = None` and applies unconditionally.
    pub fn sun_overrides_apply(&self, tod: TimeOfDay) -> bool {
        self.sun_preset.is_none_or(|p| p == tod)
    }

    /// Apply a solved light rig: sun direction and (when the rig names one) key colour.
    /// When an HDRI sky with `align_sun` is loaded, keep the elevation locked to the HDRI sun
    /// so the analytic sun stays aligned with the sun visible in the HDRI.
    pub fn set_rig(&mut self, sun: agf_assets::light_rig::SolvedSun, rig: &agf_assets::light_rig::LightRigDesc) {
        self.sun_azimuth_deg = Some(sun.azimuth_deg);
        self.sun_elevation_deg = Some(
            self.sky_hdri
                .as_ref()
                .filter(|h| h.align_sun)
                .map_or(sun.elevation_deg, |h| h.analysis.sun_elevation_deg),
        );
        if let Some(k) = rig.key_cct_k {
            self.sun_color = Some(agf_assets::light_rig::cct_to_linear_rgb(k));
        }
        if let Some(l) = rig.key_illuminance_lux {
            self.sun_illuminance_lux = Some(l as f32);
        }
    }

    /// Resolve the active [`agf_render::SkyHdri`] for `tod` and `env`, updating yaw if the HDRI
    /// auto-aligns its sun azimuth to the active sun azimuth.
    pub fn apply_sky_hdri(&self, tod: TimeOfDay, env: &agf_render::Environment) -> Option<Arc<agf_render::SkyHdri>> {
        if !self.sun_overrides_apply(tod) {
            return None;
        }
        let loaded = self.sky_hdri.as_ref()?;
        let desired_yaw = match (loaded.align_sun, loaded.manual_rotation_deg) {
            (_, Some(rot_deg)) => (rot_deg as f32).to_radians(),
            (true, None) => env.azimuth - (loaded.analysis.sun_azimuth_deg as f32).to_radians(),
            (false, None) => 0.0,
        };
        if (desired_yaw - loaded.hdri.yaw_rad).abs() < 1e-6 {
            Some(Arc::clone(&loaded.hdri))
        } else {
            Some(Arc::new(agf_render::SkyHdri {
                width: loaded.hdri.width,
                height: loaded.hdri.height,
                rgba16f: loaded.hdri.rgba16f.clone(),
                digest: loaded.hdri.digest,
                yaw_rad: desired_yaw,
                vertical_offset_rad: loaded.hdri.vertical_offset_rad,
                radiance_scale: loaded.hdri.radiance_scale,
                ambient_tint: loaded.hdri.ambient_tint,
                ambient_tint_enabled: loaded.hdri.ambient_tint_enabled,
            }))
        }
    }

    /// Override the preset's water level and add aerial perspective whose in-scatter colours
    /// come from the preset's sky, so distant terrain fades into the sky behind it.
    pub fn apply(&self, tod: TimeOfDay, sky: &OutdoorSky, water: &mut OutdoorWater, atm: &mut Atmosphere) {
        water.level = self.water_level;
        if let Some(w) = &self.water {
            if let Some(c) = w.shallow_color {
                water.shallow_color = c;
            }
            if let Some(c) = w.deep_color {
                water.deep_color = c;
            }
            if let Some(c) = w.absorption {
                water.absorption = c;
            }
            if let Some(c) = w.scatter_color {
                water.scatter_color = c;
            }
            if let Some(r) = w.reflection_strength {
                water.reflection_strength = r;
            }
            if let Some(r) = w.wave_strength {
                water.wave_strength = r;
            }
        }
        if let Some(a) = &self.aerial {
            atm.aerial = aerial_from_desc(a, sky, self.water_level);
        }
        if let Some(g) = self.ground_color {
            atm.ground_color = g;
        }
        if self.sun_overrides_apply(tod)
            && let Some(c) = self.sun_color
        {
            atm.sun_color = c;
        }
        if let Some(sc) = self.scattering {
            atm.scattering = sc;
        }
        atm.valley_fog = self.valley_fog;
        if let Some(r) = &self.realism {
            if let Some(v) = r.gtao {
                atm.realism.gtao = v;
            }
            if let Some(v) = r.gtao_radius_m {
                atm.realism.gtao_radius_m = v;
            }
            if let Some(v) = r.gtao_intensity {
                atm.realism.gtao_intensity = v;
            }
            if let Some(v) = r.gtao_max_distance_m {
                atm.realism.gtao_max_distance_m = v;
            }
            if let Some(v) = r.vbao {
                atm.realism.vbao = v;
            }
            if let Some(v) = r.vbao_thickness_m {
                atm.realism.vbao_thickness_m = v;
            }
            if let Some(v) = r.ao_multibounce {
                atm.realism.ao_multibounce = v;
            }
        }
        apply_shadow_realism_overrides(self.shadow_desc.as_ref(), &mut atm.realism);
    }

    /// Apply non-static world look overrides (water, aerial perspective, valley fog, realism,
    /// shadows, sun disc) on top of a continuous 24h ephemeris evaluation without pinning sun
    /// direction or static daytime HDRI.
    pub fn apply_continuous(
        &self,
        sky: &mut OutdoorSky,
        night_factor: f32,
        use_moon_key: bool,
        water: &mut OutdoorWater,
        atm: &mut Atmosphere,
    ) {
        if let Some(d) = self.sun_disc_deg {
            sky.sun_disc_deg = d as f32;
        }
        water.level = self.water_level;
        if let Some(w) = &self.water {
            if let Some(c) = w.shallow_color {
                water.shallow_color = c;
            }
            if let Some(c) = w.deep_color {
                water.deep_color = c;
            }
            if let Some(c) = w.absorption {
                water.absorption = c;
            }
            if let Some(c) = w.scatter_color {
                water.scatter_color = c;
            }
            if let Some(r) = w.reflection_strength {
                water.reflection_strength = r;
            }
            if let Some(r) = w.wave_strength {
                water.wave_strength = r;
            }
        }
        if let Some(a) = &self.aerial {
            atm.aerial = aerial_from_desc(a, sky, self.water_level);
        }
        if let Some(g) = self.ground_color {
            let day_w = (1.0 - night_factor).clamp(0.0, 1.0);
            for i in 0..3 {
                atm.ground_color[i] = atm.ground_color[i] + (g[i] - atm.ground_color[i]) * day_w;
            }
        }
        if !use_moon_key
            && let Some(sc) = self.scattering
        {
            atm.scattering = sc;
        } else {
            atm.scattering.enabled = false;
        }
        atm.valley_fog = self.valley_fog;
        if let Some(r) = &self.realism {
            if let Some(v) = r.gtao {
                atm.realism.gtao = v;
            }
            if let Some(v) = r.gtao_radius_m {
                atm.realism.gtao_radius_m = v;
            }
            if let Some(v) = r.gtao_intensity {
                atm.realism.gtao_intensity = v;
            }
            if let Some(v) = r.gtao_max_distance_m {
                atm.realism.gtao_max_distance_m = v;
            }
            if let Some(v) = r.vbao {
                atm.realism.vbao = v;
            }
            if let Some(v) = r.vbao_thickness_m {
                atm.realism.vbao_thickness_m = v;
            }
            if let Some(v) = r.ao_multibounce {
                atm.realism.ao_multibounce = v;
            }
        }
        apply_shadow_realism_overrides(self.shadow_desc.as_ref(), &mut atm.realism);
    }

    /// Sky colour overrides on the preset's analytic sky (before `apply`, whose aerial
    /// perspective takes its in-scatter colours from the sky).
    pub fn apply_sky(&self, tod: TimeOfDay, sky: &mut OutdoorSky) {
        if let Some(d) = self.sun_disc_deg {
            sky.sun_disc_deg = d as f32;
        }
        if !self.sun_overrides_apply(tod) {
            return;
        }
        if let Some(c) = self.zenith_color {
            sky.zenith_color = c;
        }
        if let Some(c) = self.horizon_color {
            sky.horizon_color = c;
        }
        if let Some(c) = self.sun_color {
            sky.sun_color = c;
        }
    }

    /// Sun direction overrides on the preset's environment (`Environment.elevation` is the
    /// negated angle above the horizon).
    pub fn apply_environment(&self, tod: TimeOfDay, env: &mut agf_render::Environment) {
        if !self.sun_overrides_apply(tod) {
            return;
        }
        if let Some(e) = self.sun_elevation_deg {
            env.elevation = -(e as f32).to_radians();
        }
        if let Some(a) = self.sun_azimuth_deg {
            env.azimuth = (a as f32).to_radians();
        }
        if let Some(l) = self.sun_illuminance_lux {
            env.illuminance = l;
        }
    }
}

/// Resolve `render.shadows` into renderer [`agf_render::SoftShadows`]. Absent or disabled keeps
/// the legacy 3×3 PCF path bit-for-bit.
pub fn soft_shadows_from_desc(desc: Option<&agf_assets::world::ShadowDesc>) -> agf_render::SoftShadows {
    let mut s = agf_render::SoftShadows::default();
    let Some(d) = desc else {
        return s;
    };
    s.enabled = d.enabled;
    if let Some(v) = d.sun_angular_diameter_deg {
        s.sun_angular_diameter_deg = v as f32;
    }
    if let Some(v) = d.max_blocker_distance_m {
        s.max_blocker_distance_m = v as f32;
    }
    if let Some(v) = d.min_filter_texels {
        s.min_filter_texels = v as f32;
    }
    if let Some(v) = d.max_filter_texels {
        s.max_filter_texels = v as f32;
    }
    if let Some(v) = d.cascade_blend {
        s.cascade_blend = v as f32;
    }
    if let Some(v) = d.shadow_distance_m {
        s.shadow_distance_m = v as f32;
    }
    if let Some(v) = d.far_terrain_shadows {
        s.far_terrain_shadows = v;
    }
    if let Some(v) = d.far_terrain_max_distance_m {
        s.far_terrain_max_distance_m = v as f32;
    }
    if let Some(v) = d.far_terrain_softness {
        s.far_terrain_softness = v as f32;
    }
    s
}

/// Apply optional per-world screen-space contact shadow overrides from `render.shadows`.
pub fn apply_shadow_realism_overrides(
    desc: Option<&agf_assets::world::ShadowDesc>,
    realism: &mut agf_render::Realism,
) {
    let Some(d) = desc else {
        return;
    };
    if let Some(v) = d.contact_shadows {
        realism.contact_shadows = v;
    }
    if let Some(v) = d.contact_length_m {
        realism.contact_length_m = v as f32;
    }
    if let Some(v) = d.contact_thickness_m {
        realism.contact_thickness_m = v as f32;
    }
    if let Some(v) = d.contact_max_distance_m {
        realism.contact_max_distance_m = v as f32;
    }
}

pub(crate) fn world_foliage_lighting(desc: &WorldDesc) -> agf_render::FoliageLighting {
    desc.trees
        .as_ref()
        .and_then(|t| t.foliage_lighting.as_ref())
        .map(foliage_lighting_from_desc)
        .unwrap_or_default()
}

/// World `trees.foliage_lighting` -> renderer [`agf_render::FoliageLighting`].
pub fn foliage_lighting_from_desc(d: &agf_assets::world::FoliageLightingDesc) -> agf_render::FoliageLighting {
    let mut f = agf_render::FoliageLighting {
        enabled: d.enabled,
        ..Default::default()
    };
    if let Some(v) = d.transmission_strength {
        f.transmission_strength = v as f32;
    }
    if let Some(v) = d.transmission_distortion {
        f.transmission_distortion = v as f32;
    }
    if let Some(v) = d.transmission_power {
        f.transmission_power = v as f32;
    }
    if let Some(v) = d.transmission_wrap {
        f.transmission_wrap = v as f32;
    }
    if let Some(v) = d.thickness_extinction {
        f.thickness_extinction = v as f32;
    }
    if let Some(v) = d.transmission_tint {
        f.transmission_tint = v;
    }
    if let Some(v) = d.shadow_transmission_floor {
        f.shadow_transmission_floor = v as f32;
    }
    if let Some(v) = d.screen_ao_weight {
        f.screen_ao_weight = v as f32;
    }
    if let Some(v) = d.canopy_sky_up_bias {
        f.canopy_sky_up_bias = v as f32;
    }
    if let Some(v) = d.canopy_sky_transmission {
        f.canopy_sky_transmission = v as f32;
    }
    if let Some(v) = d.canopy_ao_floor {
        f.canopy_ao_floor = v as f32;
    }
    if let Some(v) = d.canopy_shell_power {
        f.canopy_shell_power = v as f32;
    }
    f
}

/// World sun from `sky.light_rig`: solved against the named camera (eye -> target) or the main
/// approach (`approach[0] -> approach[1]`, the direction a player walks and looks).
pub fn world_rig_sun(
    desc: &WorldDesc,
    rig: &agf_assets::light_rig::WorldLightRigDesc,
) -> Result<agf_assets::light_rig::SolvedSun> {
    let (from, to) = match (&rig.camera, &rig.approach) {
        (Some(name), None) => {
            let c = desc.cameras.iter().find(|c| &c.name == name).with_context(|| format!("no camera `{name}`"))?;
            ([c.eye[0].unwrap_or(0.0), c.eye[2].unwrap_or(0.0)], [c.target[0], c.target[2]])
        }
        (None, Some([a, b])) => (*a, *b),
        _ => bail!("name exactly one of `camera` or `approach`"),
    };
    agf_assets::light_rig::solve(from, to, &rig.rig).context("view has no horizontal direction")
}

/// Sun visibility through the cloud layer at `p` (1 = clear; `shadow_strength` applied; 1 when
/// the layer casts no shadow).
pub fn cloud_sun_visibility(clouds: &agf_render::CloudLayer, p: glam::Vec3, sun: glam::Vec3, seconds: f32) -> f32 {
    if !clouds.active() || !clouds.shadows || sun.y <= 0.02 || p.y >= clouds.top_m {
        return 1.0;
    }
    let a = p + sun * ((clouds.bottom_m - p.y).max(0.0) / sun.y);
    let b = p + sun * ((clouds.top_m - p.y) / sun.y);
    let t = (-clouds.optical_depth_cpu(a, b, seconds, 48)).exp();
    1.0 - clouds.shadow_strength.clamp(0.0, 1.0) * (1.0 - t)
}

/// Light rig `subject_in_sun` (docs/08 §8.3l): the smallest drift of the cloud field along the
/// wind (`dt` seconds of extra wind, up to 30 min) after which the subject and five points on a
/// circle of `radius` around it all see the sun (visibility >= 0.95). Returns `(dt, offset,
/// worst visibility)`; `None` when the wind is calm or no gap is found.
pub fn cloud_gap_offset(
    clouds: &agf_render::CloudLayer,
    subject: glam::Vec3,
    radius: f32,
    sun: glam::Vec3,
    seconds: f32,
) -> Option<(f32, [f32; 2], f32)> {
    let wind = glam::Vec2::from(clouds.wind_m_s);
    if !clouds.active() || !clouds.shadows || wind.length() < 0.1 {
        return None;
    }
    let pts: Vec<glam::Vec3> = std::iter::once(subject)
        .chain((0..5).map(|k| {
            let a = k as f32 * std::f32::consts::TAU / 5.0;
            subject + glam::Vec3::new(a.cos(), 0.0, a.sin()) * radius
        }))
        .collect();
    let base = clouds.field_offset_m;
    (0..=900).map(|i| i as f32 * 2.0).find_map(|dt| {
        let mut l = *clouds;
        l.field_offset_m = [base[0] + wind.x * dt, base[1] + wind.y * dt];
        let worst = pts.iter().map(|p| cloud_sun_visibility(&l, *p, sun, seconds)).fold(1.0f32, f32::min);
        (worst >= 0.95).then_some((dt, l.field_offset_m, worst))
    })
}

/// Resolve the same authored profile for both foreground mist and distant terrain.
pub(crate) fn valley_fog_from_world(desc: &WorldDesc) -> agf_render::ValleyFog {
    let defaults = agf_render::ValleyFog::default();
    let Some(fog) = desc.atmosphere.as_ref().and_then(|a| a.valley_fog.as_ref()) else {
        return defaults;
    };
    agf_render::ValleyFog {
        enabled: fog.enabled,
        base_height_m: fog.base_height_m.unwrap_or(defaults.base_height_m),
        scale_height_m: fog.scale_height_m.unwrap_or(defaults.scale_height_m),
        extinction_per_m: fog.extinction_per_m.unwrap_or(defaults.extinction_per_m),
        start_m: fog.start_m.unwrap_or(defaults.start_m),
        anisotropy: fog.anisotropy.unwrap_or(defaults.anisotropy),
    }
}

/// In-scatter colours from the sky the analytic sky shader draws (`eval_sky` scales the preset
/// colours by 0.62): Rayleigh = the low sky (horizon a quarter of the way to the zenith, the
/// light a horizontal view ray gathers), Mie = a brighter, greyer version of the horizon.
/// `atmosphere.scattering` → the renderer's medium (absent fields keep Earth's values).
pub fn scattering_from_desc(d: &agf_assets::world::ScatteringDesc) -> agf_render::AtmosphereScattering {
    let mut a = agf_render::AtmosphereScattering::earth(d.enabled);
    if let Some(s) = &d.sun_shafts {
        let defaults = a.sun_shafts;
        let debug_view = match s.debug_view {
            None | Some(agf_assets::world::SunShaftDebugView::None) => agf_render::VolumetricDebugView::None,
            Some(agf_assets::world::SunShaftDebugView::Visibility) => agf_render::VolumetricDebugView::Visibility,
            Some(agf_assets::world::SunShaftDebugView::OcclusionMask) => agf_render::VolumetricDebugView::OcclusionMask,
            Some(agf_assets::world::SunShaftDebugView::Cascade) => agf_render::VolumetricDebugView::Cascade,
            Some(agf_assets::world::SunShaftDebugView::Inscatter) => agf_render::VolumetricDebugView::Inscatter,
        };
        a.sun_shafts = agf_render::SunShafts {
            enabled: s.enabled,
            screen_space: s.method == Some(agf_assets::world::SunShaftMethod::ScreenSpace),
            extinction_per_m: s.extinction_per_m.unwrap_or(defaults.extinction_per_m),
            base_height_m: s.base_height_m.unwrap_or(defaults.base_height_m),
            scale_height_m: s.scale_height_m.unwrap_or(defaults.scale_height_m),
            max_distance_m: s.max_distance_m.unwrap_or(defaults.max_distance_m),
            anisotropy: s.anisotropy.unwrap_or(defaults.anisotropy),
            albedo: s.albedo.unwrap_or(defaults.albedo),
            steps: s.steps.unwrap_or(defaults.steps),
            absorption: s.absorption,
            scattering: s.scattering,
            density_factor: s.density_factor.unwrap_or(defaults.density_factor),
            fog_color: s.fog_color.unwrap_or(defaults.fog_color),
            light_tint: s.light_tint.unwrap_or(defaults.light_tint),
            light_intensity: s.light_intensity.unwrap_or(defaults.light_intensity),
            ambient_color: s.ambient_color.unwrap_or(defaults.ambient_color),
            ambient_intensity: s.ambient_intensity.unwrap_or(defaults.ambient_intensity),
            jitter: s.jitter.unwrap_or(defaults.jitter),
            shadow_depth_bias: s.shadow_depth_bias.unwrap_or(defaults.shadow_depth_bias),
            near_focus: s.near_focus.unwrap_or(defaults.near_focus),
            volume_bounds: s.volume_min.zip(s.volume_max).map(|(lo, hi)| [lo, hi]),
            debug_view,
            half_res: s.resolution != Some(agf_assets::world::SunShaftResolution::Full),
        };
    }
    let km = |v: f64| (v * 1000.0) as f32;
    let per_km = |v: f64| (v / 1000.0) as f32;
    if let Some(r) = d.planet_radius_km {
        a.bottom_radius_m = km(r);
    }
    a.top_radius_m = a.bottom_radius_m + km(d.atmosphere_height_km.unwrap_or(100.0));
    if let Some(v) = d.sea_level_m {
        a.sea_level_m = v as f32;
    }
    if let Some(c) = d.ground_albedo {
        a.ground_albedo = c;
    }
    if let Some(c) = d.rayleigh_scattering_per_km {
        a.rayleigh_scattering = c.map(per_km);
    }
    if let Some(v) = d.rayleigh_scale_height_km {
        a.rayleigh_scale_height_m = km(v);
    }
    if let Some(v) = d.mie_scattering_per_km {
        a.mie_scattering = per_km(v);
    }
    if let Some(v) = d.mie_absorption_per_km {
        a.mie_absorption = per_km(v);
    }
    if let Some(v) = d.mie_scale_height_km {
        a.mie_scale_height_m = km(v);
    }
    if let Some(v) = d.mie_g {
        a.mie_g = v as f32;
    }
    if let Some(c) = d.ozone_absorption_per_km {
        a.ozone_absorption = c.map(per_km);
    }
    if let Some(v) = d.ozone_center_km {
        a.ozone_center_m = km(v);
    }
    if let Some(v) = d.ozone_width_km {
        a.ozone_width_m = km(v);
    }
    if let Some(v) = d.aerial_max_distance_km {
        a.aerial_max_distance_m = km(v);
    }
    if let Some(r) = d.sun_illuminance_at {
        a.sun_reference = match r {
            agf_assets::world::SunIlluminanceAt::Ground => agf_render::SunReference::Ground,
            agf_assets::world::SunIlluminanceAt::Space => agf_render::SunReference::Space,
        };
    }
    if let Some(v) = d.sun_disc_radiance_cap {
        a.sun_disc_radiance_cap = v as f32;
    }
    a
}

pub fn aerial_from_desc(a: &AerialPerspectiveDesc, sky: &OutdoorSky, water_level: f32) -> AerialPerspective {
    let low_sky: [f32; 3] = std::array::from_fn(|i| (sky.horizon_color[i] * 0.75 + sky.zenith_color[i] * 0.25) * 0.62);
    let horizon = sky.horizon_color.map(|c| c * 0.62);
    let grey = (horizon[0] + horizon[1] + horizon[2]) / 3.0;
    AerialPerspective {
        enabled: a.enabled,
        rayleigh_per_m: AerialPerspective::SEA_LEVEL_RAYLEIGH.map(|v| v * a.rayleigh_scale as f32),
        mie_per_m: (a.mie_per_km / 1000.0) as f32,
        rayleigh_scale_height_m: a.rayleigh_scale_height_m as f32,
        mie_scale_height_m: a.mie_scale_height_m as f32,
        reference_height_m: a.reference_height_m.map_or(water_level, |h| h as f32),
        mie_g: a.mie_g as f32,
        rayleigh_color: low_sky,
        mie_color: horizon.map(|c| (c * 0.6 + grey * 0.4) * 1.1),
        sun_glow: a.sun_glow as f32 * 0.04,
        start_m: a.start_m as f32,
    }
}

/// Authored terrain content compiled into the client (transitional until it is data).
struct BuiltinPatch {
    /// Serializable patch identifier (pure ground height lives in `agf-wb-ground`).
    kind: agf_wb_ground::BuiltinPatchKind,
    /// Content (shapes, mesh terrain, water, grass, lights) for a time of day.
    build: fn(TimeOfDay, &PatchOptions, &mut Vec<String>) -> Result<RivervaleWorld>,
}

fn builtin_patch(source: &str) -> Result<BuiltinPatch> {
    let Some(kind) = agf_wb_ground::BuiltinPatchKind::from_source(source) else {
        bail!("unknown terrain patch source `{source}` (known: builtin:rivervale-village)");
    };
    let build = match kind {
        agf_wb_ground::BuiltinPatchKind::RivervaleVillage => outdoor_world::build_rivervale_world_with_diagnostics,
    };
    Ok(BuiltinPatch { kind, build })
}

struct ActivePatch {
    river: Option<Arc<RiverChannel>>,
    ground: agf_wb_ground::GroundPatch,
    build: fn(TimeOfDay, &PatchOptions, &mut Vec<String>) -> Result<RivervaleWorld>,
}

impl ActivePatch {
    fn rect(&self) -> [f32; 4] {
        self.ground.rect
    }

    /// The patch's exact ground including the world file's relief.
    fn height(&self, x: f32, z: f32) -> f32 {
        let y = self.ground.height(x, z);
        self.river.as_ref().map_or(y, |r| r.height(x, z, y))
    }

    fn inside_distance(&self, x: f32, z: f32) -> f32 {
        self.ground.inside_distance(x, z)
    }
}

fn active_patch(desc: &WorldDesc, extra_relief: &[agf_wb_ground::ReliefDesc]) -> Result<Option<ActivePatch>> {
    Ok(match desc.patches.first() {
        Some(p) => {
            let builtin = builtin_patch(&p.source)?;
            let rect = p.rect_m.map(|v| v as f32);
            let mesh_rect = builtin.kind.mesh_rect();
            ensure!(
                rect == mesh_rect,
                "patch `{}` rect_m {:?} must match the extent of `{}` {:?}",
                p.id,
                rect,
                p.source,
                mesh_rect
            );
            let mut relief = p.relief.clone();
            relief.extend(extra_relief.iter().cloned());
            Some(ActivePatch {
                river: None,
                ground: agf_wb_ground::GroundPatch {
                    kind: builtin.kind,
                    rect,
                    blend: [p.blend_m[0] as f32, p.blend_m[1] as f32],
                    relief,
                },
                build: builtin.build,
            })
        }
        None => None,
    })
}

/// Terrain stamps beyond a patch's own relief: the world's `relief` plus the relief every
/// compound plan in `compounds[]` requests (skipping `exclude`, the compound being re-planned).
pub fn world_relief(desc: &WorldDesc, base_dir: &Path, exclude: Option<&str>) -> Result<Vec<agf_wb_ground::ReliefDesc>> {
    let mut out = desc.relief.clone();
    for c in &desc.compounds {
        if Some(c.id.as_str()) == exclude {
            continue;
        }
        let plan = agf_assets::compound::load_plan(base_dir.join(&c.plan)).with_context(|| format!("compounds `{}`", c.id))?;
        out.extend(plan.relief.iter().cloned());
    }
    Ok(out)
}

/// The natural ground of a world without building it (no meshes, no water clamp): the patch's
/// exact height inside its rect, the generated near field outside. CPU tools (compound site
/// analysis, the composition proxy) sample terrain through this.
pub struct GroundSampler {
    near: Heightfield,
    patch: Option<ActivePatch>,
    pub water_level: f32,
}

impl GroundSampler {
    pub fn height(&self, x: f32, z: f32) -> f32 {
        world_ground(&self.near, self.patch.as_ref(), x, z)
    }
}

/// Ground sampler for a world description (the near heightfield comes from the shared cache).
/// `exclude_compound` leaves out that compound's own terrain stamps (used when re-planning it).
pub fn ground_sampler(desc: &WorldDesc, base_dir: &Path, exclude_compound: Option<&str>) -> Result<GroundSampler> {
    let relief = world_relief(desc, base_dir, exclude_compound)?;
    let mut near = terrain_gen::cached_heightfield(&desc.terrain, cache_dir()).context("near-field terrain")?;
    let mut patch = active_patch(desc, &relief)?;
    if let Some(d) = &desc.terrain.river {
        let river = Arc::new(RiverChannel::new(d));
        near = agf_wb_terrain::stage::shape_terrain_with_river(
            near, &desc.terrain, &relief, patch.as_ref().map(|p| &p.ground), Some(&river),
        ).near;
        if let Some(p) = &mut patch {
            p.river = Some(river);
        }
    } else {
        agf_wb_terrain::stamp_heightfield(&mut near, &relief);
    }
    Ok(GroundSampler {
        near,
        patch,
        water_level: desc.terrain.water_level_m as f32,
    })
}

/// One world's ordered module libraries and mesh cache. Keeping this local to the build
/// also keeps demo usage, weathering families, and duplicate model IDs isolated between worlds.
struct ModuleLibrary<'a> {
    libs: Vec<agf_assets::model_library::ModelLibrary>,
    cache: HashMap<String, Arc<agf_core::mesh::Mesh>>,
    demo_used: std::collections::BTreeSet<String>,
    weather_families: Option<&'a agf_core::weather::WeatherFamilies>,
    weather_matched: std::collections::BTreeSet<String>,
}

impl ModuleLibrary<'static> {
    #[cfg(test)]
    fn open(
        dirs: impl IntoIterator<Item = std::path::PathBuf>,
        diagnostics: &mut Vec<String>,
    ) -> Self {
        Self::new(dirs.into_iter().filter_map(|dir| Self::open_dir(&dir, diagnostics)).collect())
    }

    fn open_dir(dir: &Path, diagnostics: &mut Vec<String>) -> Option<agf_assets::model_library::ModelLibrary> {
        match agf_assets::model_library::ModelLibrary::open(dir) {
            Ok(lib) => Some(lib),
            Err(e) => {
                diagnostics.push(format!("model library {} not opened: {e:#}; skipped", dir.display()));
                None
            }
        }
    }

    fn new(libs: Vec<agf_assets::model_library::ModelLibrary>) -> Self {
        Self {
            libs,
            cache: Default::default(),
            demo_used: Default::default(),
            weather_families: None,
            weather_matched: Default::default(),
        }
    }

    fn with_weather_families<'a>(
        self,
        weather_families: Option<&'a agf_core::weather::WeatherFamilies>,
    ) -> ModuleLibrary<'a> {
        ModuleLibrary {
            libs: self.libs,
            cache: self.cache,
            demo_used: self.demo_used,
            weather_families,
            weather_matched: self.weather_matched,
        }
    }
}

impl ModuleLibrary<'_> {
    fn lib_for(&self, id: &str) -> Option<&agf_assets::model_library::ModelLibrary> {
        self.libs.iter().find(|l| l.manifest.models.contains_key(id))
    }

    fn load_owned(&mut self, id: &str) -> Result<agf_core::mesh::Mesh> {
        let lib = self.lib_for(id).with_context(|| format!("model `{id}` not found in the world or environment libraries"))?;
        let demo_only = lib.manifest.demo_only;
        let mesh = lib.load_with_weather(id, None, self.weather_families)?;
        if demo_only {
            self.demo_used.insert(id.to_owned());
        }
        if self.weather_families.and_then(|f| f.model_family(id)).is_some() {
            self.weather_matched.insert(id.to_owned());
        }
        Ok(mesh)
    }

    fn load(&mut self, id: &str) -> Result<Arc<agf_core::mesh::Mesh>> {
        if let Some(m) = self.cache.get(id) {
            return Ok(Arc::clone(m));
        }
        let mesh = Arc::new(self.load_owned(id)?);
        self.cache.insert(id.to_owned(), Arc::clone(&mesh));
        Ok(mesh)
    }
}

fn uses_s03_placement(desc: &WorldDesc) -> bool {
    !desc.model_libraries.is_empty()
        || !desc.prop_lines.is_empty()
        || desc.grounding.as_ref().is_some_and(|g| !g.embedded.is_empty())
        || desc.props.iter().any(|p| {
            p.tree.is_some() || p.asset.is_some() || p.variant.is_some() || p.height_m.is_some()
                || p.tilt_deg != [0.0, 0.0] || is_local_model(p.model.as_deref())
        })
        || desc.cameras.iter().flat_map(|cam| &cam.frame_dressing).any(|f| {
            f.asset.is_some() || f.variant.is_some() || is_local_model(f.model.as_deref())
        })
}

fn is_local_model(id: Option<&str>) -> bool {
    id.is_some_and(|id| id.starts_with("./") || id.starts_with("../"))
}

/// Explicit filesystem entries retain world-relative semantics. A pack reference is never
/// interpreted as a path; only ProjectAssets may resolve it.
pub(crate) fn world_model_library_dirs(base_dir: &Path, specs: &[String]) -> impl Iterator<Item = std::path::PathBuf> {
    specs.iter().filter(|spec| !spec.starts_with("pack:")).map(move |spec| base_dir.join(spec))
}

fn open_world_model_libraries(
    base_dir: &Path, specs: &[String], project: Option<&agf_assets::project_assets::ProjectAssets>,
    host_dirs: impl IntoIterator<Item = std::path::PathBuf>, diagnostics: &mut Vec<String>,
) -> ModuleLibrary<'static> {
    use agf_assets::model_library::ModelLibrary;
    let mut seen = std::collections::HashSet::new();
    let mut libs = Vec::new();
    for spec in specs {
        if spec.starts_with("pack:") {
            let locked = project.context("project has no assets.lock.json").and_then(|p| p.world_model_pack(spec));
            match locked {
                Ok(lib) if seen.insert(lib.dir.clone()) => libs.push(ModelLibrary::from_parts(lib.dir.clone(), lib.manifest.clone())),
                Ok(_) => {}
                Err(e) => diagnostics.push(format!("model_libraries: `{spec}` unavailable: {e:#}; skipped")),
            }
        } else {
            let dir = base_dir.join(spec);
            if seen.insert(dir.clone()) {
                libs.extend(ModuleLibrary::open_dir(&dir, diagnostics));
            }
        }
    }
    for dir in host_dirs {
        if seen.insert(dir.clone()) {
            libs.extend(ModuleLibrary::open_dir(&dir, diagnostics));
        }
    }
    ModuleLibrary::new(libs)
}

pub(crate) fn read_weather_families(
    desc: &WorldDesc,
    base_dir: &Path,
    massing: bool,
) -> Result<Option<agf_core::weather::WeatherFamilies>> {
    let Some(file) = desc.weather_families.as_deref().filter(|_| !massing) else {
        return Ok(None);
    };
    let root = base_dir.canonicalize().context("weather_families: world directory")?;
    let rel = file.strip_prefix("./").unwrap_or(file);
    let bytes = agf_assets::project::read_local(&root, rel)
        .with_context(|| format!("weather_families: read {file}"))?;
    let families: agf_core::weather::WeatherFamilies = serde_json::from_slice(&bytes)
        .with_context(|| format!("weather_families: parse {file}"))?;
    families.validate().map_err(anyhow::Error::msg)
        .with_context(|| format!("weather_families: validate {file}"))?;
    Ok(Some(families))
}

/// Albedo lint band verdict on a harmonised module row (median linear Y after the regrade).
fn band_check(row: &mut Value, band: Option<[f64; 2]>) {
    if let (Some(b), Some(y)) = (band, row["median_linear_y_after"].as_f64()) {
        row["albedo_band"] = json!(b);
        row["albedo_band_pass"] = json!(y >= b[0] && y <= b[1]);
    }
}

/// A world-placed library model regraded into a compound's family (masked by its library family
/// mask the same way as the modules).
fn family_member(libraries: &mut ModuleLibrary<'_>, m: &Arc<agf_core::mesh::Mesh>, model_id: &str, id: &str, target: crate::material_family::LabStats, fd: &agf_assets::world::FamilyDesc) -> (Arc<agf_core::mesh::Mesh>, Value) {
    use crate::material_family::Select;
    let mask = libraries.lib_for(model_id).and_then(|l| family_mask(l, model_id));
    let (measure, apply) = match &mask {
        Some(mk) => (
            Select { mask: Some(mk), include: mk.indices(&fd.measure), exclude: mk.indices(&fd.protect) },
            Select { mask: Some(mk), include: Vec::new(), exclude: mk.indices(&fd.protect) },
        ),
        None => (Select::all(), Select::all()),
    };
    // An owned copy to regrade (the cached library mesh stays as it is for other users).
    let Ok(mut mesh) = libraries.load_owned(model_id) else {
        return (Arc::clone(m), json!({"module": id, "status": "reload_failed"}));
    };
    let mut row = crate::material_family::harmonise_full(id, &mut mesh, target, fd.strength as f32, fd.max_stretch as f32, &measure, &apply, fd.delight as f32);
    band_check(&mut row, fd.albedo_band);
    row["masked"] = json!(mask.is_some());
    (Arc::new(mesh), row)
}

/// The family label mask of a library model (`material_families.mask` in the manifest,
/// written by `agf gen3d-building families`), if it has one.
fn family_mask(lib: &agf_assets::model_library::ModelLibrary, id: &str) -> Option<crate::material_family::FamilyMask> {
    let manifest: Value = serde_json::from_slice(&std::fs::read(lib.dir.join("manifest.json")).ok()?).ok()?;
    let mf = manifest.get("models")?.get(id)?.get("material_families")?;
    let file = mf.get("mask")?.as_str()?;
    let bytes = lib.read(id, file).ok()?;
    let img = image::load_from_memory(&bytes).ok()?.to_rgba8();
    let names = mf
        .get("families")?
        .as_array()?
        .iter()
        .filter_map(|f| Some((f.get("index")?.as_u64()? as u8, f.get("name")?.as_str()?.to_owned())))
        .collect();
    Some(crate::material_family::FamilyMask { labels: agf_core::mesh::Image { width: img.width(), height: img.height(), rgba: img.into_raw() }, names })
}

/// Module keys from `declared_modules` that `place_compound` can actually place for `plan`
/// given `skip_parts` and whether a `whole_model` loaded. Unplaced modules skip loading,
/// mask decoding, delight and harmonisation.
fn compound_placed_modules(
    plan: &agf_assets::compound::CompoundPlan,
    skip_parts: &[String],
    declared_modules: &std::collections::BTreeMap<String, String>,
    has_whole: bool,
) -> std::collections::BTreeSet<String> {
    let mut needed = std::collections::BTreeSet::new();
    if has_whole || declared_modules.is_empty() {
        return needed;
    }
    let skip = |part: &str| skip_parts.iter().any(|s| s == part);
    if !skip("towers") {
        for t in &plan.towers {
            let key = match t.shape {
                agf_assets::compound::TowerShape::Round => "round_tower",
                agf_assets::compound::TowerShape::Square => "square_tower",
            };
            if declared_modules.contains_key(key) {
                needed.insert(key.to_owned());
            }
        }
    }
    if !skip("timber_gate") && plan.timber_gate.is_some() && declared_modules.contains_key("timber_gate") {
        needed.insert("timber_gate".to_owned());
    }
    if !skip("palisade") && plan.palisade.len() >= 2 && declared_modules.contains_key("palisade_segment") {
        needed.insert("palisade_segment".to_owned());
        if plan.timber_gate.is_some() && declared_modules.contains_key("palisade_gate_post") {
            needed.insert("palisade_gate_post".to_owned());
        }
    }
    if !skip("buildings") {
        for bp in &plan.buildings {
            if let Some(m) = &bp.module
                && declared_modules.contains_key(m)
            {
                needed.insert(m.clone());
            }
        }
    }
    needed
}

fn family_harmonises_module(name: &str, fd: &agf_assets::world::FamilyDesc) -> bool {
    let is_anchor = name == fd.anchor;
    if is_anchor {
        fd.target_srgb.is_some()
    } else {
        fd.members.is_empty() || fd.members.iter().any(|m| m == name)
    }
}

fn make_family_select<'a>(
    mask: Option<&'a crate::material_family::FamilyMask>,
    fd: &agf_assets::world::FamilyDesc,
    include: bool,
) -> crate::material_family::Select<'a> {
    match mask {
        Some(m) => crate::material_family::Select {
            mask: Some(m),
            include: if include { m.indices(&fd.measure) } else { Vec::new() },
            exclude: m.indices(&fd.protect),
        },
        None => crate::material_family::Select::all(),
    }
}

/// A built world plus what the scene gate needs to place cameras.
pub struct WorldBundle {
    pub desc: WorldDesc,
    pub(crate) weather_families: Option<agf_core::weather::WeatherFamilies>,
    pub world: RivervaleWorld,
    pub near: Arc<Heightfield>,
    pub water_level: f32,
    pub has_far_ring: bool,
    patch: Option<ActivePatch>,
    pub(crate) river: Option<Arc<RiverChannel>>,
    pub stats: Value,
    /// Things in the world file the engine could not honour (reported, not fatal).
    pub diagnostics: Vec<String>,
    /// Directory relative data paths (density maps, LUTs) resolve against.
    pub base_dir: std::path::PathBuf,
    /// Irradiance probe volumes from the world file's `gi` section (off when absent).
    pub gi: GiSettings,
    /// Per-rule scatter cache for incremental scatter layer hot-edits.
    pub scatter_cache: crate::world_scatter::ScatterRuleCache,
    /// Whether the near-field heightfield came from the hash cache (memory or disk).
    pub terrain_cache_hit: bool,
}

impl WorldBundle {
    /// Ground height for camera placement: the patch's exact height inside its rect, the
    /// near field elsewhere; never below the water surface.
    pub fn ground(&self, x: f32, z: f32) -> f32 {
        let level = self.river.as_ref().and_then(|r| r.water_at(x, z))
            .map_or(self.water_level, |l| l.max(self.water_level));
        self.terrain(x, z).max(level)
    }

    /// Terrain height without the water clamp (the demo controller blocks deep water itself).
    pub fn terrain(&self, x: f32, z: f32) -> f32 {
        world_ground(&self.near, self.patch.as_ref(), x, z)
    }
}

fn world_ground(near: &Heightfield, patch: Option<&ActivePatch>, x: f32, z: f32) -> f32 {
    match patch {
        Some(p) if p.inside_distance(x, z) > 0.0 => p.height(x, z),
        _ => near.height_at(x, z),
    }
}

fn render_river_surface(mesh: RiverSurfaceMesh) -> RiverWaterMesh {
    RiverWaterMesh {
        vertices: mesh.vertices.into_iter().map(|v| RiverWaterVertex {
            pos: v.pos,
            depth: v.depth,
            shore_dist: v.shore_dist,
            flow: v.flow,
            river: if v.directional_cues { 3.0 } else { 1.0 } + v.rapid,
        }).collect(),
        indices: mesh.indices,
    }
}

/// Camera hour -> lighting preset bucket (day / golden / night / dawn).
pub fn time_for_hours(h: f64) -> TimeOfDay {
    TimeOfDay::from_hour(h as f32)
}

pub(crate) fn sky_preset_time(preset: Option<&str>, diagnostics: &mut Vec<String>) -> TimeOfDay {
    match preset {
        None | Some("day") | Some("alpine-clear") => TimeOfDay::Daylight,
        Some("golden") | Some("golden_hour") | Some("sunset") | Some("dusk") => TimeOfDay::GoldenHour,
        Some("night") | Some("midnight") | Some("starlight") | Some("moonlit") => TimeOfDay::Night,
        Some("dawn") | Some("misty_dawn") | Some("morning") => TimeOfDay::MistyDawn,
        Some(other) => {
            diagnostics.push(format!("sky.preset `{other}` unknown; using `day`"));
            TimeOfDay::Daylight
        }
    }
}

fn apply_layer_rules(target: &mut FarMaterialLayer, l: &LayerDesc) {
    let r = &l.rules;
    if let Some([lo, hi]) = r.height_m {
        target.height_m = [lo as f32, hi as f32];
    }
    if let Some(b) = r.blend_m {
        target.height_blend_m = b as f32;
    }
    if let Some([lo, hi]) = r.slope_deg {
        target.slope_deg = [lo as f32, hi as f32];
    }
    if let Some(sb) = r.slope_blend_deg {
        target.slope_blend_deg = sb as f32;
    } else if r.slope_deg.is_some()
        && let Some(b) = r.blend_m
        && r.height_m.is_none()
    {
        target.slope_blend_deg = (b as f32).clamp(2.0, 20.0);
    }
    if let Some(n) = &r.noise {
        target.noise_freq_per_km = n.frequency_per_km as f32;
        if let Some(s) = n.strength {
            target.noise_strength = s as f32;
        }
    }
    if let Some(ab) = r.aspect_bias {
        target.aspect_bias = ab as f32;
    }
    if let Some(cb) = r.concavity_bias {
        target.concavity_bias = cb as f32;
    }
    if let Some(m) = &l.material {
        if let Some(a) = m.albedo {
            target.albedo = a;
        }
        if let Some(a2) = m.albedo_secondary {
            target.albedo_secondary = a2;
        }
        if let Some(rg) = m.roughness {
            target.roughness = rg;
        }
        if let Some(ns) = m.normal_strength {
            target.normal_strength = ns;
        }
        if let Some(ds) = m.detail_scale_m {
            target.detail_scale_m = ds;
        }
    }
}

/// Map the world's `layers` and optional `forest` section onto the chunked terrain's surface rule
/// and data-driven far-terrain material layers (`grass`, `forest`, `rock`, `snow`).
pub(crate) fn surface_rule(
    layers: &[LayerDesc],
    forest: Option<&agf_assets::forest::ForestDesc>,
    water_level: f64,
    far_ring: Option<&agf_wb_terrain::FarRing>,
    diagnostics: &mut Vec<String>,
) -> TerrainSurfaceRule {
    let mut rule = TerrainSurfaceRule::default();
    let cos = |deg: f64| deg.to_radians().cos() as f32;

    let mut fm = TerrainFarMaterial {
        // A procedural far ring and the old altitude/slope fields are not opt-ins.
        enabled: far_ring.is_some_and(|ring| {
            ring.heightmap.is_some()
                || layers.iter().any(|l| {
                    matches!(
                        l.role.as_str(),
                        "terrain:grass" | "terrain:forest" | "terrain:rock" | "terrain:bedrock" | "terrain:snow"
                    ) && (l.role == "terrain:forest"
                        || l.material.is_some()
                        || l.rules.slope_blend_deg.is_some()
                        || l.rules.aspect_bias.is_some()
                        || l.rules.concavity_bias.is_some()
                        || l.rules.noise.as_ref().is_some_and(|n| n.strength.is_some()))
                })
        }),
        ..TerrainFarMaterial::default()
    };
    // Optional layers stay off unless declared by `layers[]` (or derived from `forest.biomes`).
    fm.forest.enabled = false;
    fm.snow.enabled = false;
    let mut rock_has_height = false;
    let mut grass_has_height = false;
    let mut explicit_forest = false;

    for l in layers {
        let r = &l.rules;
        match l.role.as_str() {
            "terrain:rock" | "terrain:bedrock" => {
                if let Some([lo, _]) = r.slope_deg {
                    let soft = r.blend_m.unwrap_or(8.0).clamp(2.0, 45.0);
                    rule.rock_normal_y = [cos((lo + soft).min(90.0)), cos(lo)];
                }
                if let Some(sn) = r.slope_noise_deg {
                    rule.rock_slope_noise_deg = (sn as f32).clamp(0.0, 45.0);
                    if rule.rock_slope_noise_deg > 0.0 {
                        rule.height_blend = true;
                    }
                } else if let Some(n) = &r.noise {
                    rule.rock_slope_noise_deg = ((1.0 - n.threshold.abs()) * 12.0).clamp(0.0, 45.0) as f32;
                    rule.rock_noise_scale_m = (1000.0 / n.frequency_per_km.max(1e-3)).clamp(0.5, 500.0) as f32;
                    if rule.rock_slope_noise_deg > 0.0 {
                        rule.height_blend = true;
                    }
                }
                if let Some(ns) = r.noise_scale_m {
                    rule.rock_noise_scale_m = (ns as f32).clamp(0.5, 500.0);
                }
                if let Some(es) = r.edge_softness {
                    rule.edge_softness = (es as f32).clamp(0.02, 1.0);
                    rule.height_blend = true;
                }
                if let Some([lo, _]) = r.height_m {
                    rule.rock_above_m = Some([lo as f32, r.blend_m.unwrap_or(80.0) as f32]);
                    rock_has_height = true;
                }
                fm.rock.enabled = true;
                apply_layer_rules(&mut fm.rock, l);
            }
            "terrain:sand" => {
                if let Some([_, hi]) = r.height_m {
                    rule.sand_above_water_m = (hi - water_level).max(0.0) as f32;
                }
                if let Some(b) = r.blend_m {
                    rule.sand_fade_m = b as f32;
                }
            }
            "terrain:snow" => {
                let Some([lo, _]) = r.height_m else {
                    diagnostics.push(format!("layer `{}`: snow needs height_m", l.id));
                    continue;
                };
                let blend = r.blend_m.unwrap_or(100.0);
                let max_slope = r.slope_deg.map_or(50.0, |s| s[1]);
                rule.snow = Some(TerrainSnowRule {
                    height_m: lo as f32,
                    blend_m: blend as f32,
                    normal_y: [cos(max_slope), cos((max_slope - 12.0).max(0.0))],
                    noise_m: (blend * 0.8) as f32,
                    ..TerrainSnowRule::default()
                });
                fm.snow.enabled = true;
                apply_layer_rules(&mut fm.snow, l);
            }
            "terrain:grass" => {
                fm.grass.enabled = true;
                grass_has_height = r.height_m.is_some();
                apply_layer_rules(&mut fm.grass, l);
            }
            "terrain:forest" => {
                explicit_forest = true;
                fm.forest.enabled = true;
                apply_layer_rules(&mut fm.forest, l);
            }
            other => diagnostics.push(format!(
                "layer `{}`: role `{other}` has no slot in the chunked terrain's surface rule (grass/sand/forest/rock/snow); ignored",
                l.id
            )),
        }
        if r.noise.is_some()
            && !matches!(
                l.role.as_str(),
                "terrain:snow" | "terrain:rock" | "terrain:bedrock" | "terrain:grass" | "terrain:forest"
            )
        {
            diagnostics.push(format!("layer `{}`: noise breakup is not applied by the chunked surface rule", l.id));
        }
    }

    // When a world declares `forest.biomes` without an explicit `terrain:forest` layer, derive the
    // far-terrain forest altitude/slope envelope from those biomes while respecting `terrain:rock` cliffs.
    if !explicit_forest
        && let Some(f) = forest
        && !f.biomes.is_empty()
    {
        let mut h_lo = f32::INFINITY;
        let mut h_hi = f32::NEG_INFINITY;
        let mut h_blend = 0.0f32;
        let mut s_hi = 0.0f32;
        for b in &f.biomes {
            if let Some([lo, hi]) = b.height_m {
                h_lo = h_lo.min(lo as f32);
                h_hi = h_hi.max(hi as f32);
            }
            h_blend = h_blend.max(b.height_blend_m as f32);
            s_hi = s_hi.max(b.slope_deg[1] as f32);
        }
        fm.forest.enabled = true;
        if h_lo.is_finite() && h_hi.is_finite() && h_lo < h_hi {
            fm.forest.height_m = [h_lo, h_hi];
        } else {
            fm.forest.height_m = [(water_level + 1.0) as f32, (water_level + 1300.0) as f32];
        }
        if h_blend > 0.0 {
            fm.forest.height_blend_m = h_blend;
        }
        if s_hi > 0.0 {
            // Cap far forest slope near the rock cliff band so steep mountain cliffs stay exposed rock.
            let rock_cap = fm.rock.slope_deg[0] + 10.0;
            fm.forest.slope_deg = [0.0, s_hi.min(rock_cap)];
        }
    }

    // If `terrain:rock` did not specify an alpine altitude band, start alpine rock just below the
    // snow line when snow is present (otherwise keep rock strictly slope-driven).
    if !rock_has_height {
        if fm.snow.enabled {
            let alpine_start = (fm.snow.height_m[0] - 120.0).max(water_level as f32 + 50.0);
            fm.rock.height_m = [alpine_start, 10_000.0];
            fm.rock.height_blend_m = fm.snow.height_blend_m.max(180.0);
        } else {
            fm.rock.height_m = [10_000.0, 10_000.0];
        }
    }
    if !grass_has_height && fm.snow.enabled {
        fm.grass.height_m = [
            (water_level - 10.0) as f32,
            (fm.snow.height_m[0] + 80.0).max(water_level as f32 + 200.0),
        ];
    }

    rule.far_material = fm;
    rule
}

/// Growth-tree species for the patch's tree slots (`patches[].trees`), built with the world's
/// `trees` settings.
fn patch_trees(desc: &WorldDesc, assets: &crate::world_assets::WorldAssets) -> Result<HashMap<String, Arc<crate::tree_species::Species>>> {
    let mut out = HashMap::new();
    let Some(p) = desc.patches.first() else { return Ok(out) };
    let lod = desc.trees.as_ref().map(|t| crate::tree_species::TreeLod::from_desc(&t.lod)).unwrap_or_default();
    let variants = desc.trees.as_ref().map_or(3, |t| t.variants);
    for (slot, id) in &p.trees {
        out.insert(slot.clone(), assets.tree_species(&format!("patch tree slot `{slot}`"), desc.trees.as_ref(), id, variants, &lod)?);
    }
    Ok(out)
}

pub fn cache_dir() -> std::path::PathBuf {
    agf_assets::tools_root().join("target/world-cache")
}

/// Options controlling how a world is built. Default builds the full textured world with every
/// material and texel-density lint active.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BuildOptions {
    /// Override `world.render.massing`: `Some(true)` forces untextured flat-grey massing mode,
    /// `Some(false)` forces textured mode, `None` follows the world file's `render.massing`.
    pub massing: Option<bool>,
    /// Linear reflectance override (0..1) when massing mode is active.
    pub massing_grey: Option<f32>,
    /// Matte roughness override (0..1) when massing mode is active.
    pub massing_roughness: Option<f32>,
}

/// Resolve active massing `(linear_grey, roughness)` from CLI options and world `render.massing`.
pub fn resolve_massing(desc: &WorldDesc, opts: BuildOptions) -> Option<(f32, f32)> {
    let md = desc.render.as_ref().and_then(|r| r.massing.as_ref());
    let enabled = match opts.massing {
        Some(v) => v,
        None => md.is_some_and(|m| m.enabled),
    };
    if !enabled {
        return None;
    }
    let grey = opts
        .massing_grey
        .unwrap_or_else(|| md.map_or(agf_assets::world::DEFAULT_MASSING_GREY, |m| m.grey) as f32)
        .clamp(0.02, 0.98);
    let roughness = opts
        .massing_roughness
        .unwrap_or_else(|| md.map_or(agf_assets::world::DEFAULT_MASSING_ROUGHNESS, |m| m.roughness) as f32)
        .clamp(0.05, 1.0);
    Some((grey, roughness))
}

/// Replace an image's RGB channels with one flat sRGB grey while preserving alpha (for cutout
/// foliage cards, impostor atlases and canopy tiles in massing mode).
pub(crate) fn flatten_image_flat_grey(img: &agf_core::mesh::Image, grey_linear: f32) -> agf_core::mesh::Image {
    let g = (grey_linear.clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0).round() as u8;
    let mut rgba = img.rgba.clone();
    for px in rgba.chunks_exact_mut(4) {
        px[0] = g;
        px[1] = g;
        px[2] = g;
    }
    agf_core::mesh::Image {
        width: img.width,
        height: img.height,
        rgba,
    }
}

/// Clone `mesh` with every part material overridden to one flat matte grey (no PBR maps, no
/// emissive, no surface extensions; cutout/impostor alpha silhouettes preserved).
pub(crate) fn flatten_mesh_flat_grey(mesh: &agf_core::mesh::Mesh, grey_linear: f32, roughness: f32) -> agf_core::mesh::Mesh {
    let parts = mesh
        .parts
        .iter()
        .map(|p| {
            let mut m = p.material.clone();
            let keep_imp_normal = if m.impostor > 0 { m.maps[0].clone() } else { None };
            m.maps = [keep_imp_normal, None, None, None];
            m.emissive = [0.0; 3];
            m.metallic = 0.0;
            m.roughness = roughness;
            m.occlusion = 1.0;
            m.normal_scale = 1.0;
            m.surface = agf_core::mesh::SurfaceParams::default();
            if m.cutoff >= 0.0 || m.blend || m.impostor > 0 {
                if let Some(tex) = &m.texture {
                    m.texture = Some(Arc::new(flatten_image_flat_grey(tex, grey_linear)));
                    m.base = [1.0, 1.0, 1.0, m.base[3]];
                } else {
                    m.base = [grey_linear, grey_linear, grey_linear, m.base[3]];
                }
            } else {
                m.texture = None;
                m.base = [grey_linear, grey_linear, grey_linear, m.base[3]];
            }
            agf_core::mesh::Part {
                weather_masks: p.weather_masks.clone(),
                vertices: p.vertices.clone(),
                indices: p.indices.clone(),
                material: m,
            }
        })
        .collect();
    agf_core::mesh::Mesh {
        rig: mesh.rig.clone(),
        parts,
        bounds: mesh.bounds,
        casts_shadow: mesh.casts_shadow,
        shadow_lod: mesh.shadow_lod,
        asset_category: mesh.asset_category,
    }
}

fn flat_terrain_layers(grey_linear: f32, roughness: f32) -> Arc<agf_render::TerrainLayers> {
    let g = (grey_linear.clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0).round() as u8;
    let r = (roughness.clamp(0.05, 1.0) * 255.0).round() as u8;
    let tile = |px: [u8; 4]| {
        let mut rgba = Vec::with_capacity(4 * 4 * 4);
        for _ in 0..16 {
            rgba.extend_from_slice(&px);
        }
        Arc::new(agf_core::mesh::Image { width: 4, height: 4, rgba })
    };
    let a = tile([g, g, g, 255]);
    let n = tile([128, 128, 255, 255]);
    let arm = tile([255, r, 0, 255]);
    Arc::new(agf_render::TerrainLayers {
        albedo: vec![Arc::clone(&a); agf_render::TERRAIN_LAYER_COUNT],
        normal: vec![Arc::clone(&n); agf_render::TERRAIN_LAYER_COUNT],
        arm: vec![Arc::clone(&arm); agf_render::TERRAIN_LAYER_COUNT],
        world_size_m: [1.0; agf_render::TERRAIN_LAYER_COUNT],
        bedrock: false,
        bedrock_keep: [0.0; 4],
    })
}

/// Override every material in `world` (shapes, building LODs, trees, scatter, terrain, water) to
/// one flat matte grey and clear decorative grass, weathering/decals, VFX and coloured lanterns.
pub fn apply_massing_materials(world: &mut RivervaleWorld, grey_linear: f32, roughness: f32) {
    let mut memo: HashMap<usize, Arc<agf_core::mesh::Mesh>> = HashMap::new();
    let mut flat = |m: &Arc<agf_core::mesh::Mesh>| -> Arc<agf_core::mesh::Mesh> {
        let key = Arc::as_ptr(m) as usize;
        Arc::clone(memo.entry(key).or_insert_with(|| Arc::new(flatten_mesh_flat_grey(m, grey_linear, roughness))))
    };

    let mut shapes = world.scene.shapes.to_vec();
    for s in &mut shapes {
        if let Some(m) = &mut s.placement.mesh {
            *m = flat(m);
        }
        s.color = [1.0, 1.0, 1.0, s.color[3]];
    }
    world.scene.shapes = Arc::from(shapes);

    for b in &mut world.building_lods {
        for m in &mut b.lods {
            *m = flat(m);
        }
        b.glow = None;
    }
    world.tree_range = 0..0;

    for layer_opt in [&mut world.trees, &mut world.scatter] {
        if let Some(arc) = layer_opt {
            let mut layer = (**arc).clone();
            for g in &mut layer.groups {
                for m in &mut g.lods {
                    *m = flat(m);
                }
            }
            for it in &mut layer.items {
                it.tint = [1.0, 1.0, 1.0, it.tint[3]];
            }
            *arc = Arc::new(layer);
        }
    }

    let mut outdoor = (*world.outdoor).clone();
    outdoor.terrain_layers = Some(flat_terrain_layers(grey_linear, roughness));
    outdoor.grass.clear();
    if let Some(hf) = &outdoor.heightfield {
        let mut h = (**hf).clone();
        h.surface.snow = None;
        outdoor.heightfield = Some(Arc::new(h));
    }
    let w_shallow = [grey_linear * 0.85; 3];
    let w_deep = [grey_linear * 0.62; 3];
    let w_scatter = [grey_linear * 0.70; 3];
    outdoor.water.shallow_color = w_shallow;
    outdoor.water.deep_color = w_deep;
    outdoor.water.scatter_color = w_scatter;
    outdoor.water.absorption = [0.25, 0.25, 0.25];
    outdoor.water.wave_strength = 0.04;
    outdoor.revision = outdoor.revision.wrapping_add(1);
    world.outdoor = Arc::new(outdoor);

    if let Some(look) = &mut world.look {
        let w = look.water.get_or_insert_with(WaterDesc::default);
        w.shallow_color = Some(w_shallow);
        w.deep_color = Some(w_deep);
        w.scatter_color = Some(w_scatter);
        w.absorption = Some([0.25, 0.25, 0.25]);
        w.wave_strength = Some(0.04);
    }

    world.surface = agf_render::Surface::default();
    world.village_lantern_spots.clear();
    world.all_lights.clear();
    world.lighting_ext.lights.clear();
    world.base_vfx.clear();
    world.scatter_eye_reset();
}

/// Build the world described by `path`. `tod` = `None` uses the world's sky preset.
pub fn build_world_file(path: &Path, tod: Option<TimeOfDay>) -> Result<WorldBundle> {
    build_world_file_with(path, tod, BuildOptions::default())
}

/// [`build_world_file`] with explicit build options (e.g. massing mode).
pub fn build_world_file_with(path: &Path, tod: Option<TimeOfDay>, opts: BuildOptions) -> Result<WorldBundle> {
    build_world_file_with_gen(path, tod, opts, &crate::world_gen::WorldGenRules::default())
}

/// [`build_world_file_with`] with explicit ARCH-M3B B3–B5 offline generation rule switches.
pub fn build_world_file_with_gen(
    path: &Path,
    tod: Option<TimeOfDay>,
    opts: BuildOptions,
    gen_rules: &crate::world_gen::WorldGenRules,
) -> Result<WorldBundle> {
    let desc = agf_assets::world::load_world(path)?;
    build_world_in_with_gen(desc, tod, path.parent().unwrap_or(Path::new(".")), opts, gen_rules)
}

pub fn build_world(desc: WorldDesc, tod: Option<TimeOfDay>) -> Result<WorldBundle> {
    build_world_in_with(desc, tod, Path::new("."), BuildOptions::default())
}

pub fn build_world_with(desc: WorldDesc, tod: Option<TimeOfDay>, opts: BuildOptions) -> Result<WorldBundle> {
    build_world_in_with(desc, tod, Path::new("."), opts)
}

/// [`build_world_with`] with explicit ARCH-M3B B3–B5 offline generation rule switches.
pub fn build_world_with_gen(
    desc: WorldDesc,
    tod: Option<TimeOfDay>,
    opts: BuildOptions,
    gen_rules: &crate::world_gen::WorldGenRules,
) -> Result<WorldBundle> {
    build_world_in_with_gen(desc, tod, Path::new("."), opts, gen_rules)
}

/// Load and attach `sky.hdri` (if configured in `desc.sky`) onto `look`, matching `build_world_in`.
pub(crate) fn apply_world_sky_hdri(
    desc: &WorldDesc,
    base_dir: &Path,
    look: &mut WorldLook,
    diagnostics: &mut Vec<String>,
) -> Result<()> {
    let Some(hdri_desc) = desc.sky.as_ref().and_then(|s| s.hdri.as_ref()) else {
        return Ok(());
    };
    let preset_cfg = match hdri_desc.preset.as_deref() {
        Some(name) => Some(agf_assets::hdri::resolve_hdri_preset(name)?),
        None => None,
    };
    let path_str = hdri_desc
        .path
        .clone()
        .or_else(|| preset_cfg.as_ref().map(|p| p.path.clone()))
        .context("sky.hdri requires `preset` or `path`")?;
    let rotation_deg = hdri_desc.rotation_deg.or_else(|| preset_cfg.as_ref().and_then(|p| p.rotation_deg));
    let exposure_ev = hdri_desc.exposure_ev.or_else(|| preset_cfg.as_ref().and_then(|p| p.exposure_ev)).unwrap_or(0.0);
    let target_sky_luminance = hdri_desc.target_sky_luminance.or_else(|| preset_cfg.as_ref().and_then(|p| p.target_sky_luminance));
    let align_sun = hdri_desc.align_sun.or_else(|| preset_cfg.as_ref().and_then(|p| p.align_sun)).unwrap_or(true);
    let ambient_tint_enabled = hdri_desc.ambient_tint.or_else(|| preset_cfg.as_ref().and_then(|p| p.ambient_tint)).unwrap_or(true);
    let ambient_tint_strength = hdri_desc
        .ambient_tint_strength
        .or_else(|| preset_cfg.as_ref().and_then(|p| p.ambient_tint_strength))
        .unwrap_or(1.0)
        .clamp(0.0, 1.0) as f32;
    let replace_clouds = hdri_desc.replace_clouds.or_else(|| preset_cfg.as_ref().and_then(|p| p.replace_clouds)).unwrap_or(true);
    let vertical_offset_deg = hdri_desc.vertical_offset_deg.or_else(|| preset_cfg.as_ref().and_then(|p| p.vertical_offset_deg)).unwrap_or(0.0);

    let resolved = agf_assets::hdri::resolve_hdri_path(&path_str, base_dir)?;
    let (img, digest) = agf_assets::hdri::load_hdr_file(&resolved)?;
    let analysis = agf_assets::hdri::analyze(&img);
    let effective_tint = agf_assets::hdri::apply_ambient_tint_strength(analysis.sky_ambient_tint, ambient_tint_strength);
    let effective_cct = agf_assets::light_rig::linear_rgb_to_cct(effective_tint.map(f64::from));
    let ev_scale = 2.0f64.powf(exposure_ev);
    let norm_scale = match target_sky_luminance {
        Some(target) if analysis.upper_hemi_mean_luminance > 1e-6 => {
            target / analysis.upper_hemi_mean_luminance as f64
        }
        _ => 1.0,
    };
    let radiance_scale = (norm_scale * ev_scale) as f32;
    let yaw_deg = if align_sun {
        look.sun_elevation_deg = Some(analysis.sun_elevation_deg);
        if let Some(rot) = rotation_deg {
            look.sun_azimuth_deg = Some((analysis.sun_azimuth_deg + rot).rem_euclid(360.0));
            rot
        } else if let Some(target_az) = look.sun_azimuth_deg {
            (target_az - analysis.sun_azimuth_deg).rem_euclid(360.0)
        } else {
            look.sun_azimuth_deg = Some(analysis.sun_azimuth_deg);
            0.0
        }
    } else {
        rotation_deg.unwrap_or(0.0)
    };
    let rgba16f = agf_assets::hdri::to_rgba16f_bytes(&img, agf_assets::hdri::DEFAULT_RADIANCE_CAP);
    let hdri = Arc::new(agf_render::SkyHdri {
        width: img.width,
        height: img.height,
        rgba16f,
        digest,
        yaw_rad: (yaw_deg as f32).to_radians(),
        vertical_offset_rad: (vertical_offset_deg as f32).to_radians(),
        radiance_scale,
        ambient_tint: effective_tint,
        ambient_tint_enabled,
    });
    diagnostics.push(format!(
        "sky.hdri: {} (preset={:?}, {}x{}, sun az={:.1}deg el={:.1}deg, yaw={:.1}deg, scale={:.4}, mean_lum={:.4}, strength={:.2}, tint=[{:.4},{:.4},{:.4}] cct={:.0}K)",
        path_str,
        hdri_desc.preset.as_deref().unwrap_or("-"),
        img.width,
        img.height,
        analysis.sun_azimuth_deg,
        analysis.sun_elevation_deg,
        yaw_deg,
        radiance_scale,
        analysis.upper_hemi_mean_luminance,
        ambient_tint_strength,
        effective_tint[0],
        effective_tint[1],
        effective_tint[2],
        effective_cct.unwrap_or(0.0),
    ));
    look.sky_hdri = Some(LoadedSkyHdri {
        preset: hdri_desc.preset.clone(),
        path: path_str,
        hdri,
        analysis,
        manual_rotation_deg: rotation_deg,
        align_sun,
        exposure_ev,
        target_sky_luminance,
        ambient_tint_strength,
        replace_clouds,
    });
    Ok(())
}

/// Build `desc`; relative data paths (density maps) resolve against `base_dir`.
pub fn build_world_in(desc: WorldDesc, tod: Option<TimeOfDay>, base_dir: &Path) -> Result<WorldBundle> {
    build_world_in_with(desc, tod, base_dir, BuildOptions::default())
}

/// Resolve the same look for a cold build and a resident uniform edit.
pub(crate) fn resolve_world_look(
    desc: &WorldDesc,
    base_dir: &Path,
    sky_tod: TimeOfDay,
    diagnostics: &mut Vec<String>,
) -> Result<WorldLook> {
    let shadow_desc = desc.render.as_ref().and_then(|r| r.shadows.clone());
    let mut look = WorldLook {
        water_level: desc.terrain.water_level_m as f32,
        aerial: desc
            .atmosphere
            .as_ref()
            .and_then(|a| a.aerial_perspective.clone()),
        water: desc.water.clone(),
        sun_elevation_deg: desc.sky.as_ref().and_then(|s| s.sun_elevation_deg),
        sun_azimuth_deg: desc.sky.as_ref().and_then(|s| s.sun_azimuth_deg),
        ground_color: desc.atmosphere.as_ref().and_then(|a| a.ground_color),
        zenith_color: desc.sky.as_ref().and_then(|s| s.zenith_color),
        horizon_color: desc.sky.as_ref().and_then(|s| s.horizon_color),
        sun_disc_deg: desc.sky.as_ref().and_then(|s| s.sun_disc_deg),
        sun_color: None,
        sun_illuminance_lux: None,
        scattering: desc
            .atmosphere
            .as_ref()
            .and_then(|a| a.scattering.as_ref())
            .map(scattering_from_desc),
        valley_fog: valley_fog_from_world(desc),
        realism: desc.atmosphere.as_ref().and_then(|a| a.realism.clone()),
        sky_hdri: None,
        agx_look: desc
            .render
            .as_ref()
            .and_then(|r| r.look.as_ref())
            .filter(|look| look.enabled)
            .map(crate::shot_look::agx_look)
            .transpose()?,
        sun_preset: Some(sky_tod),
        soft_shadows: soft_shadows_from_desc(shadow_desc.as_ref()),
        shadow_desc,
    };
    if let Some(rig) = desc.sky.as_ref().and_then(|s| s.light_rig.as_ref()) {
        match world_rig_sun(desc, rig) {
            Ok(sun) => look.set_rig(sun, &rig.rig),
            Err(e) => diagnostics.push(format!("sky.light_rig: {e}")),
        }
    }
    apply_world_sky_hdri(desc, base_dir, &mut look, diagnostics)?;
    Ok(look)
}

/// [`build_world_in`] with explicit build options (e.g. untextured massing mode).
pub fn build_world_in_with(desc: WorldDesc, tod: Option<TimeOfDay>, base_dir: &Path, build_opts: BuildOptions) -> Result<WorldBundle> {
    build_world_in_with_gen(desc, tod, base_dir, build_opts, &crate::world_gen::WorldGenRules::default())
}

fn contract_only_diagnostics(desc: &WorldDesc) -> Vec<String> {
    fn record(out: &mut Vec<String>, path: &str, slice: &str) {
        out.push(format!("{path}: contract-only, consumed by {slice}"));
    }

    // These subtrees have no runtime consumer at all. Walk their serialized field names,
    // keeping scalar arrays (vectors, ranges, lists of IDs) together as a single field.
    // Optional absent values are skipped; defaults inside an enabled block are effective values.
    fn fields(value: &Value, path: &str, emit: &mut impl FnMut(&str)) {
        match value {
            Value::Object(map) => {
                for (key, value) in map {
                    fields(value, &format!("{path}.{key}"), emit);
                }
            }
            Value::Null => {}
            Value::Array(items) if items.is_empty() => {}
            _ => emit(path),
        }
    }

    let mut out = Vec::new();
    if let Some(render) = &desc.render {
        if let Some(shadows) = &render.shadows {
            for (path, present) in [
                ("render.shadows.resolution", shadows.resolution.is_some()),
                ("render.shadows.max_distance_m", shadows.max_distance_m.is_some()),
                ("render.shadows.pcss", shadows.pcss.is_some()),
            ] {
                if present {
                    record(&mut out, path, "S05");
                }
            }
        }
    }
    if desc.atmosphere.as_ref().and_then(|a| a.scattering.as_ref()).is_some_and(|s| s.sky_exposure_ev.is_some()) {
        record(&mut out, "atmosphere.scattering.sky_exposure_ev", "S06");
    }
    if let Some(clouds) = &desc.clouds {
        // The old renderer consumes the existing 0..=1 range; the new portion is clamped.
        if clouds.type_value().ok().flatten().is_some_and(|v| v > 1.0) {
            record(&mut out, "clouds.cloud_type", "S08");
        }
        if clouds.curl_strength.is_some() {
            record(&mut out, "clouds.curl_strength", "S08");
        }
        if clouds.lighting.as_ref().is_some_and(|l| l.sun_scale.is_some()) {
            record(&mut out, "clouds.lighting.sun_scale", "S08");
        }
    }
    if let Some(ground) = &desc.ground {
        fields(&json!(ground), "ground", &mut |path| {
            // CPU map loading, bake and placement arrive before world assembly and GPU controls.
            let slice = if path.starts_with("ground.layers.")
                || path.starts_with("ground.grass.turf.")
                || matches!(
                    path,
                    "ground.rect_m" | "ground.road.width_m" | "ground.road.replace_ribbons"
                        | "ground.road.rut_depth_m" | "ground.tint.strength"
                        | "ground.grass.radius_m" | "ground.grass.fade_m"
                        | "ground.grass.draw_budget" | "ground.grass.blade_albedo_linear"
                        | "ground.detail_normal" | "ground.detail_fade_m" | "ground.hex_tiling"
                )
            {
                "S10"
            } else {
                "S09"
            };
            record(&mut out, path, slice);
        });
    }
    out
}

/// [`build_world_in_with`] with explicit ARCH-M3B B3–B5 offline generation rule switches.
pub fn build_world_in_with_gen(
    desc: WorldDesc,
    tod: Option<TimeOfDay>,
    base_dir: &Path,
    build_opts: BuildOptions,
    gen_rules: &crate::world_gen::WorldGenRules,
) -> Result<WorldBundle> {
    build_world_in_with_ring(desc, tod, base_dir, build_opts, gen_rules, &terrain_gen::generate_far_ring)
}

fn build_world_in_with_ring(
    desc: WorldDesc,
    tod: Option<TimeOfDay>,
    base_dir: &Path,
    build_opts: BuildOptions,
    gen_rules: &crate::world_gen::WorldGenRules,
    make_ring: &dyn Fn(&agf_assets::world::TerrainDesc, &Heightfield) -> Option<Heightfield>,
) -> Result<WorldBundle> {
    let _span = agf_core::timing::span("world: build");
    let massing_cfg = resolve_massing(&desc, build_opts);
    let massing = massing_cfg.is_some();
    let mut diagnostics = contract_only_diagnostics(&desc);
    let s03_placement = uses_s03_placement(&desc);
    let line_props: Vec<_> = desc.prop_lines.iter().flat_map(|line| line.expand()).collect();
    let weather_families = read_weather_families(&desc, base_dir, massing)?;
    // Roles resolve over the project's policy chain (`extends` root-to-leaf) and imports.
    let assets = crate::world_assets::WorldAssets::for_world(base_dir, &desc)?;
    let mut libraries = open_world_model_libraries(
        base_dir, &desc.model_libraries, assets.project.as_ref(),
        agf_assets::model_library::module_library_dirs(), &mut diagnostics,
    )
    .with_weather_families(weather_families.as_ref());
    let t = &desc.terrain;
    let water_level = t.water_level_m as f32;
    let sky_tod = sky_preset_time(desc.sky.as_ref().map(|s| s.preset.as_str()), &mut diagnostics);
    let tod_override = tod;
    let tod = tod.unwrap_or(sky_tod);
    ensure!(desc.patches.len() <= 1, "at most one terrain patch is supported, got {}", desc.patches.len());

    let start = Instant::now();
    let (near, terrain_cache_hit) =
        terrain_gen::cached_heightfield_with_status(t, cache_dir()).context("near-field terrain")?;
    let near_ms = start.elapsed().as_secs_f64() * 1000.0;

    // Authored patch: its exact heights inside the rect (sunk under its own mesh beyond an exact
    // margin), fading into the generated terrain over blend_m outside.
    let extra_relief = world_relief(&desc, base_dir, None)?;
    let mut patch = active_patch(&desc, &extra_relief)?;
    let river = t.river.as_ref().map(|d| Arc::new(RiverChannel::new(d)));

    let start = Instant::now();
    // Shape and stitch the ungraded patch and near field before carving, once per output.
    // Decode any external far-ring DEM here so `agf-wb-terrain` stays pure CPU with zero file IO.
    let far_dem = t
        .far_ring
        .as_ref()
        .and_then(|r| r.heightmap.as_ref())
        .map(|hm| terrain_gen::load_far_ring_dem(hm, Some(base_dir)))
        .transpose()?;
    let dem_ring = |td: &agf_assets::world::TerrainDesc, nf: &Heightfield| {
        if let Some(dem) = far_dem.as_ref() {
            agf_wb_terrain::generate_far_ring_with_dem(td, nf, Some(dem))
        } else {
            make_ring(td, nf)
        }
    };
    let shaped = agf_wb_terrain::stage::shape_terrain_heightfields_with_river_and_ring(
        near,
        t,
        &extra_relief,
        patch.as_ref().map(|p| &p.ground),
        river.as_deref(),
        &dem_ring,
    );
    if let Some(p) = &mut patch {
        p.river = river.clone();
    }
    let exclude_patch: Vec<[f32; 4]> = patch.iter().map(ActivePatch::rect).collect();
    let mut water_vertices = Vec::new();
    let mut water_indices = Vec::new();
    let water_near_counts = agf_wb_terrain::build_world_water_grid_into(
        t.water_level_m as f32,
        &shaped.near,
        shaped.ring.as_ref(),
        &exclude_patch,
        &mut water_vertices,
        &mut water_indices,
        |pos, depth, shore_dist, flow, lily_mask| WaterVertex {
            pos,
            depth,
            shore_dist,
            flow,
            lily_mask,
        },
    );
    let terrain_assembly_ms = start.elapsed().as_secs_f64() * 1000.0;
    if let Some(warning) = shaped.seam_warning {
        diagnostics.push(warning);
    }
    let seam_m = shaped.seam_m;
    let near = Arc::new(shaped.near);
    let ring = shaped.ring.map(Arc::new);

    let half = near.size_m * 0.5;
    let mut hf = TerrainHeightfield::new(near.size_m, near.resolution, [-half, -half], Arc::new(near.heights.clone()));
    hf.far_ring = ring.as_ref().map(|r| TerrainFarRing {
        size_m: r.size_m,
        resolution: r.resolution,
        heights: Arc::new(r.heights.clone()),
    });
    hf.mesh_hole = patch.as_ref().map(ActivePatch::rect);
    hf.river_wetness = shaped.river_wetness.zip(t.river.as_ref()).map(|(mask, desc)| TerrainRiverWetness {
        mask: Arc::new(mask),
        level_m: desc.level_m,
    });
    hf.surface = surface_rule(&desc.layers, desc.forest.as_ref(), t.water_level_m, t.far_ring.as_ref(), &mut diagnostics);

    let river_water = river.as_ref().map(|river| {
        render_river_surface(river.surface_mesh(|x, z| world_ground(&near, patch.as_ref(), x, z)))
    });
    let look = resolve_world_look(&desc, base_dir, sky_tod, &mut diagnostics)?;
    let gpu_scatter_on = desc.gpu_scatter_enabled();
    let opts = PatchOptions {
        river: river.clone(),
        styles: desc.buildings.iter().map(|b| (b.id.clone(), b.style.clone())).collect(),
        relief: desc.patches.first().map(|p| p.relief.iter().chain(&extra_relief).cloned().collect()).unwrap_or_default(),
        grass_cards: !gpu_scatter_on
            && desc.scatter.iter().any(|r| {
                matches!(&r.source, Some(agf_wb_scatter::ScatterSource::Generator { generator, .. }) if generator == "grass")
            }),
        skip_grass: gpu_scatter_on,
        trees: patch_trees(&desc, &assets)?,
        kits: {
            let mut kits = HashMap::new();
            for b in &desc.buildings {
                if let Some(k) = crate::kit_buildings::for_desc_with(b, massing)? {
                    kits.insert(b.id.clone(), k);
                }
            }
            kits
        },
        village_variant_rule: gen_rules.village_variant.clone(),
    };
    let has_far_ring = ring.is_some();
    let world = match &patch {
        Some(p) => {
            let mut w = (p.build)(tod, &opts, &mut diagnostics)?;
            let placed: Vec<&str> = w.scene.shapes.iter().filter_map(|s| s.object.as_deref()).collect();
            for b in &desc.buildings {
                if !placed.contains(&b.id.as_str()) {
                    diagnostics.push(format!("buildings: `{}` is not placed by the patch; style ignored", b.id));
                }
            }
            let mut o = (*w.outdoor).clone();
            let base_v = o.water_vertices.len();
            let base_i = o.water_indices.len();
            let base = base_v as u32;
            o.water_vertices.extend(water_vertices);
            o.water_indices.extend(water_indices.into_iter().map(|i| i + base));
            o.water_near_counts =
                has_far_ring.then_some((base_v + water_near_counts.0, base_i + water_near_counts.1));
            o.river_water = river_water;
            o.heightfield = Some(Arc::new(hf));
            o.revision = o.revision.wrapping_add(1);
            w.outdoor = Arc::new(o);
            w.look = Some(look);
            w.set_time_of_day(tod);
            w
        }
        None => {
            let outdoor = OutdoorScene {
                water_vertices,
                water_indices,
                water_near_counts: has_far_ring.then_some(water_near_counts),
                river_water,
                terrain_layers: if massing { None } else { crate::scanned_materials::terrain_layers()? },
                heightfield: Some(Arc::new(hf)),
                revision: 1,
                ..OutdoorScene::default()
            };
            RivervaleWorld::bare(outdoor, [-half, -half, half, half], tod, look)
        }
    };
    if !desc.roads.is_empty() {
        diagnostics.push(format!("roads: {} road(s) used as scatter anchors only (no road terrain yet)", desc.roads.len()));
    }
    // Settlements: kit buildings laid out along their roads (before scatter, which avoids them).
    let mut world = world;
    if let Some(dc) = desc.day_cycle {
        world.day_cycle = dc;
    }
    world.lighting_ext.atmosphere.foliage_lighting = world_foliage_lighting(&desc);
    world.lighting_ext.atmosphere.valley_fog = valley_fog_from_world(&desc);
    if world.day_cycle.enabled && tod_override.is_none() {
        world.set_hour(world.day_cycle.start_hour);
    }
    if let Some(wind) = &desc.wind {
        Arc::make_mut(&mut world.outdoor).wind = Some(wind.field());
    }
    // An explicit layer role enables metre-space bedrock. It reuses terrain:rock from the
    // same scan library, without changing TERRAIN-BLEND slope/height rules or other layers.
    // The projected face is BEDROCK_MESH_FACE_M, not the scan tile. Steep ground past
    // BEDROCK_KNOLL_FAR_M of the first compound site returns to the non-cliff splat.
    let bedrock = if !massing && desc.layers.iter().any(|layer| layer.role == "terrain:bedrock") {
        let set = agf_assets::pbr_library::Library::shared()
            .map(|lib| lib.role("terrain:rock", crate::scanned_materials::TERRAIN_TEXTURE_SIZE))
            .transpose()?
            .flatten();
        match (set, world.outdoor.terrain_layers.as_deref()) {
            (Some(set), Some(layers)) => {
                let layers = crate::scanned_materials::terrain_layers_using_bedrock(layers, &set);
                Arc::make_mut(&mut world.outdoor).terrain_layers = Some(layers);
                Some(set)
            }
            _ => {
                diagnostics.push("terrain:bedrock requested but scanned terrain layers not installed; legacy surface kept".to_owned());
                None
            }
        }
    } else {
        None
    };
    let mut settlement_stats = Value::Null;
    if !desc.settlements.is_empty() {
        let patch_ref = patch.as_ref();
        let ground = |x: f32, z: f32| match patch_ref {
            Some(p) if p.inside_distance(x, z) > 0.0 => p.height(x, z),
            _ => near.height_at(x, z),
        };
        let first = world.scene.shapes.len();
        let (placed, _settlement_prov) = crate::kit_buildings::place_settlements_with_rules(
            &desc.settlements,
            &desc.roads,
            &desc.buildings,
            &ground,
            first,
            massing,
            &gen_rules.settlement,
            &mut diagnostics,
        )?;
        let mut shapes = world.scene.shapes.to_vec();
        shapes.extend(placed.shapes);
        world.scene.shapes = Arc::from(shapes);
        world.scatter_start = world.scene.shapes.len();
        world.building_lods.extend(placed.lods);
        // Re-apply the time of day so the new buildings' windows and lights follow it.
        if world.day_cycle.enabled && tod_override.is_none() {
            world.set_hour(world.day_cycle.start_hour);
        } else {
            let tod_now = world.time_of_day;
            world.set_time_of_day(tod_now);
        }
        world.anchors.buildings.extend(placed.anchors);
        settlement_stats = json!(placed.stats);
    }
    // Compounds: assembled from their plans with the kits; replaced patch objects are hidden and
    // patch trees inside the outer ward are cleared.
    let mut compound_stats = Vec::new();
    let mut family_report: Vec<Value> = Vec::new();
    let mut frame_dressed: Vec<Value> = Vec::new();
    // World windmills / props that join a compound's material family: id -> (family, target, desc).
    let mut world_family: HashMap<String, (String, crate::material_family::LabStats, agf_assets::world::FamilyDesc)> = HashMap::new();
    // Placed library assets checked by the grounding lint: model props, prop lines, windmills,
    // model frame dressing, and the compounds' library models (modules, whole models).
    // Wide-crowned trees seat by their trunk footprint.
    let mut lint_ids: Vec<String> = desc
        .props
        .iter()
        .chain(&line_props)
        .filter(|p| !s03_placement || p.model.is_some())
        .map(|p| p.id.clone())
        .chain(desc.windmills.iter().map(|w| w.id.clone()))
        .collect();
    lint_ids.extend(
        desc.cameras
            .iter()
            .flat_map(|c| c.frame_dressing.iter().filter(|f| !s03_placement || f.model.is_some()).map(|f| f.id.clone())),
    );
    for c in &desc.compounds {
        let start = Instant::now();
        let plan = agf_assets::compound::load_plan(base_dir.join(&c.plan)).with_context(|| format!("compounds `{}`", c.id))?;
        if bedrock.is_some() && c.whole_model.is_none() {
            if let Some(layers) = Arc::make_mut(&mut world.outdoor).terrain_layers.as_mut() {
                let layers = Arc::make_mut(layers);
                // First placed compound wins. A zero span means the fade is still off.
                if layers.bedrock_keep[3] <= layers.bedrock_keep[2] {
                    layers.bedrock_keep = [
                        plan.site.center_m[0] as f32,
                        plan.site.center_m[1] as f32,
                        crate::scanned_materials::BEDROCK_KNOLL_NEAR_M,
                        crate::scanned_materials::BEDROCK_KNOLL_FAR_M,
                    ];
                }
            }
        }
        let patch_ref = patch.as_ref();
        let ground = |x: f32, z: f32| match patch_ref {
            Some(p) if p.inside_distance(x, z) > 0.0 => p.height(x, z),
            _ => near.height_at(x, z),
        };
        let mut modules = std::collections::BTreeMap::new();
        let mut kit_tints: Vec<(String, crate::material_family::LabStats, agf_assets::world::FamilyDesc)> = Vec::new();
        let mut whole = None;
        let skip_part = |part: &str| c.skip_parts.iter().any(|s| s == part);
        if !c.modules.is_empty() || c.whole_model.is_some() {
            match libraries.libs.as_slice() {
                [_, ..] => {
                    if let Some(id) = &c.whole_model {
                        match libraries.load(id) {
                            Ok(m) => whole = Some(m),
                            Err(e) => diagnostics.push(format!("compounds `{}`: whole model `{id}` not loaded: {e:#}; kit assembly kept", c.id)),
                        }
                    }
                    let placed_modules = compound_placed_modules(&plan, &c.skip_parts, &c.modules, whole.is_some());
                    // In massing mode or when no families are declared, reuse cached library meshes
                    // and skip material-family harmonisation and albedo-band lints.
                    if c.families.is_empty() || massing {
                        for name in &placed_modules {
                            let id = &c.modules[name];
                            match libraries.load(id) {
                                Ok(m) => {
                                    modules.insert(name.clone(), m);
                                }
                                Err(e) => diagnostics.push(format!("compounds `{}`: module `{name}` ({id}) not loaded: {e:#}; kit assembly kept", c.id)),
                            }
                        }
                    } else {
                        // Owned meshes only for modules that will actually be placed, so skipped
                        // parts never incur GLB decode, mask decode, delight or harmonise cost.
                        let mut owned: std::collections::BTreeMap<String, agf_core::mesh::Mesh> = std::collections::BTreeMap::new();
                        for name in &placed_modules {
                            let id = &c.modules[name];
                            match libraries.load_owned(id) {
                                Ok(m) => {
                                    owned.insert(name.clone(), m);
                                }
                                Err(e) => diagnostics.push(format!("compounds `{}`: module `{name}` ({id}) not loaded: {e:#}; kit assembly kept", c.id)),
                            }
                        }
                        // Library family masks (G-IMPORT `material_families`), lazily loaded only
                        // for modules that are harmonised or measured as an anchor.
                        let mut masks: std::collections::BTreeMap<String, Option<crate::material_family::FamilyMask>> = std::collections::BTreeMap::new();
                        let ensure_mask = |name: &str,
                                           masks: &mut std::collections::BTreeMap<String, Option<crate::material_family::FamilyMask>>,
                                           libraries: &ModuleLibrary<'_>| {
                            if !masks.contains_key(name) {
                                let loaded = c
                                    .modules
                                    .get(name)
                                    .and_then(|id| libraries.lib_for(id).and_then(|l| family_mask(l, id)));
                                masks.insert(name.to_owned(), loaded);
                            }
                        };
                        for (fam, fd) in &c.families {
                            use crate::material_family::stats_select;
                            let active_placed: Vec<String> = owned
                                .keys()
                                .filter(|name| family_harmonises_module(name, fd))
                                .cloned()
                                .collect();
                            let active_world_members: Vec<&String> = fd
                                .world_members
                                .iter()
                                .filter(|wm| desc.windmills.iter().any(|w| &w.id == *wm && w.model.is_some()))
                                .collect();
                            let needs_std = !active_placed.is_empty() || !active_world_members.is_empty();
                            if !needs_std && !fd.kit {
                                continue;
                            }
                            let target_lab = fd.target_srgb.map(|t| {
                                crate::material_family::to_lab(t.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8))
                            });
                            // When a family has no placed members and no active world members, it
                            // is only consumed by `kit_tints`, which reads `anchor.mean` only.
                            if !needs_std
                                && let Some(mean) = target_lab
                            {
                                if c.modules.get(&fd.anchor).and_then(|id| libraries.lib_for(id)).is_some() {
                                    let anchor = crate::material_family::LabStats { mean, std: [0.0; 3] };
                                    kit_tints.push((fam.clone(), anchor, fd.clone()));
                                } else {
                                    diagnostics.push(format!("compounds `{}`: family `{fam}` anchor `{}` has no base texture", c.id, fd.anchor));
                                }
                                continue;
                            }
                            ensure_mask(&fd.anchor, &mut masks, &libraries);
                            let anchor_measured = if let Some(m) = owned.get(&fd.anchor) {
                                let sel = make_family_select(masks.get(&fd.anchor).and_then(|o| o.as_ref()), fd, true);
                                let t = crate::material_family::base_textures(m);
                                stats_select(&t.iter().map(|x| x.as_ref()).collect::<Vec<_>>(), &sel)
                            } else if let Some(anchor_id) = c.modules.get(&fd.anchor) {
                                match libraries.load(anchor_id) {
                                    Ok(m) => {
                                        let sel = make_family_select(masks.get(&fd.anchor).and_then(|o| o.as_ref()), fd, true);
                                        let t = crate::material_family::base_textures(&m);
                                        stats_select(&t.iter().map(|x| x.as_ref()).collect::<Vec<_>>(), &sel)
                                    }
                                    Err(e) => {
                                        diagnostics.push(format!("compounds `{}`: module `{}` ({anchor_id}) not loaded: {e:#}; kit assembly kept", c.id, fd.anchor));
                                        None
                                    }
                                }
                            } else {
                                None
                            };
                            let Some(anchor_measured) = anchor_measured else {
                                diagnostics.push(format!("compounds `{}`: family `{fam}` anchor `{}` has no base texture", c.id, fd.anchor));
                                continue;
                            };
                            // The family's colour: the declared target (contrast from the anchor), else the anchor.
                            let anchor = match target_lab {
                                Some(mean) => crate::material_family::LabStats { mean, std: anchor_measured.std },
                                None => anchor_measured,
                            };
                            let mut rows = Vec::new();
                            for name in &active_placed {
                                ensure_mask(name, &mut masks, &libraries);
                                let Some(mesh) = owned.get_mut(name) else { continue };
                                let is_anchor = name == &fd.anchor;
                                let mask_ref = masks.get(name).and_then(|o| o.as_ref());
                                let measure = make_family_select(mask_ref, fd, true);
                                let apply = make_family_select(mask_ref, fd, false);
                                let mut row = crate::material_family::harmonise_full(
                                    name,
                                    mesh,
                                    anchor,
                                    fd.strength as f32,
                                    fd.max_stretch as f32,
                                    &measure,
                                    &apply,
                                    fd.delight as f32,
                                );
                                band_check(&mut row, fd.albedo_band);
                                row["masked"] = json!(mask_ref.is_some());
                                row["anchor"] = json!(is_anchor);
                                rows.push(row);
                            }
                            family_report.push(json!({
                                "compound": c.id, "family": fam, "anchor": fd.anchor,
                                "anchor_lab_measured": anchor_measured.mean, "family_lab_target": anchor.mean,
                                "measure": fd.measure, "protect": fd.protect, "modules": rows,
                            }));
                            if fd.kit {
                                kit_tints.push((fam.clone(), anchor, fd.clone()));
                            }
                            for wm in active_world_members {
                                world_family.insert(wm.clone(), (format!("{}/{fam}", c.id), anchor, fd.clone()));
                            }
                        }
                        for (name, m) in owned {
                            modules.insert(name, Arc::new(m));
                        }
                    }
                }
                [] => diagnostics.push(format!("compounds `{}`: modules named but no model library could be opened; kit assembly kept", c.id)),
            }
        }
        let cliff = c.cliff_dressing.as_ref().filter(|_| whole.is_none() && !skip_part("cliff")).and_then(|cd| {
            let rocks: Vec<_> = cd.models.iter().filter_map(|id| match libraries.load(id) {
                Ok(m) => Some(match bedrock.as_deref() {
                    Some(set) => crate::scanned_materials::bedrock_mesh(&m, set),
                    None => m,
                }),
                Err(e) => {
                    diagnostics.push(format!("compounds `{}`: cliff rock `{id}` not loaded: {e:#}", c.id));
                    None
                }
            }).collect();
            (!rocks.is_empty()).then(|| (cd.clone(), rocks))
        });
        let road = c.road_surface.as_ref().filter(|_| whole.is_none() && !skip_part("road")).and_then(|rs| {
            let lib = agf_assets::pbr_library::Library::shared()?;
            let set = match lib.role(&rs.role, 1024) {
                Ok(Some(s)) => s,
                _ => {
                    diagnostics.push(format!("compounds `{}`: road role `{}` not in the PBR library; no road surface", c.id, rs.role));
                    return None;
                }
            };
            let mut part = agf_core::mesh::Part { weather_masks: None, vertices: Vec::new(), indices: Vec::new(), material: Default::default() };
            crate::scanned_materials::bind_part(&mut part, &set, crate::scanned_materials::graded_albedo(&rs.role, &set), 1.0);
            let mut material = part.material;
            // Metre UVs -> texture repeats.
            let repeat = 1.0 / set.world_size_m.max(0.1);
            let patch_ref = patch.as_ref();
            let g = |x: f32, z: f32| match patch_ref {
                Some(p) if p.inside_distance(x, z) > 0.0 => p.height(x, z),
                _ => near.height_at(x, z),
            };
            material.roughness = 1.0;
            crate::compound_build::road_ribbon(&plan.road, rs.width_m as f32, repeat, &g, material, format!("{}/road", c.id))
        });
        let palisade = c.palisade_role.as_ref().filter(|_| whole.is_none() && !skip_part("palisade")).and_then(|role| {
            let lib = agf_assets::pbr_library::Library::shared()?;
            let set = lib.role(role, 1024).ok().flatten()?;
            let mut part = agf_core::mesh::Part { weather_masks: None, vertices: Vec::new(), indices: Vec::new(), material: Default::default() };
            crate::scanned_materials::bind_part(&mut part, &set, crate::scanned_materials::graded_albedo(role, &set), 1.0);
            let patch_ref = patch.as_ref();
            let g = |x: f32, z: f32| match patch_ref {
                Some(p) if p.inside_distance(x, z) > 0.0 => p.height(x, z),
                _ => near.height_at(x, z),
            };
            let h = plan.spec.outworks.as_ref().map_or(3.2, |o| o.palisade_height_m) as f32;
            crate::compound_build::log_palisade(&plan.palisade, h, 1.0 / set.world_size_m.max(0.1), &g, part.material, plan.spec.seed, format!("{}/palisade", c.id))
        });
        let road_fence = c.road_surface.as_ref().filter(|_| whole.is_none() && !skip_part("road_fence")).and_then(|rs| rs.fence.as_ref()).and_then(|f| {
            let lib = agf_assets::pbr_library::Library::shared()?;
            let lookup_role = if s03_placement && f.role == "mat:weathered_timber" { "mat:dark_timber" } else { f.role.as_str() };
            let grade_role = if s03_placement && f.role == "mat:dark_timber" { "mat:weathered_timber" } else { f.role.as_str() };
            let set = lib.role(lookup_role, 1024).ok().flatten()?;
            let mut part = agf_core::mesh::Part { weather_masks: None, vertices: Vec::new(), indices: Vec::new(), material: Default::default() };
            crate::scanned_materials::bind_part(&mut part, &set, crate::scanned_materials::graded_albedo(grade_role, &set), 1.0);
            let patch_ref = patch.as_ref();
            let g = |x: f32, z: f32| match patch_ref {
                Some(p) if p.inside_distance(x, z) > 0.0 => p.height(x, z),
                _ => near.height_at(x, z),
            };
            crate::compound_build::rail_fence(&plan.road, f.side_m as f32, f.length_m as f32, 1.0 / set.world_size_m.max(0.1), &g, part.material, plan.spec.seed + 7, format!("{}/road-fence", c.id), s03_placement)
        });
        let kits = crate::compound_build::CompoundKits {
            stone: c.kit.clone().unwrap_or_else(|| "castle".into()),
            service: c.service_kit.clone().unwrap_or_else(|| "timber_village".into()),
            style: c.style.clone(),
            modules,
            whole,
            cliff,
            road,
            palisade,
            road_fence,
            skip: c.skip_parts.clone(),
            massing,
        };
        let mut shapes = world.scene.shapes.to_vec();
        let tail = shapes.split_off(world.scatter_start.min(shapes.len()));
        for s in shapes.iter_mut().filter(|s| s.object.as_ref().is_some_and(|o| c.replaces.iter().any(|r| o == r || o.starts_with(&format!("{r}:")) || o.starts_with(&format!("{r}#"))))) {
            s.placement.mesh = None;
            s.min = [0.0; 3];
            s.max = [0.0; 3];
            s.color[3] = 0.0;
        }
        let hidden: Vec<usize> = (0..shapes.len()).filter(|&i| shapes[i].color[3] == 0.0 && shapes[i].placement.mesh.is_none()).collect();
        world.building_lods.retain(|l| !hidden.contains(&l.shape));
        world.anchors.buildings.retain(|a| !c.replaces.contains(&a.id));
        let mut placed = crate::compound_build::place_compound(&plan, &kits, &ground, shapes.len(), s03_placement)?;
        // Library models of the compound (modules, the whole model) join the grounding lint.
        {
            let lib_ptrs: Vec<usize> = kits.modules.values().chain(kits.whole.iter()).map(|m| Arc::as_ptr(m) as usize).collect();
            for s in &placed.shapes {
                if let (Some(m), Some(o)) = (&s.placement.mesh, &s.object)
                    && lib_ptrs.contains(&(Arc::as_ptr(m) as usize))
                {
                    lint_ids.push(o.clone());
                }
            }
        }
        // Kit pieces join the family: tint each kit mesh so its base-colour mean meets the anchor.
        if let Some((fam, anchor, fd)) = kit_tints.first().cloned() {
            let mut cache: Vec<(usize, [f32; 3])> = Vec::new();
            let mut kit_rows: Vec<Value> = Vec::new();
            let module_ptrs: Vec<usize> = kits.modules.values().map(|m| Arc::as_ptr(m) as usize).collect();
            for s in placed.shapes.iter_mut() {
                let Some(m) = &s.placement.mesh else { continue };
                let ptr = Arc::as_ptr(m) as usize;
                if module_ptrs.contains(&ptr) {
                    continue;
                }
                let tint = match cache.iter().find(|(p, _)| *p == ptr) {
                    Some((_, t)) => *t,
                    None => {
                        use crate::material_family as mf;
                        let t = mf::base_textures(m);
                        let refs: Vec<&agf_core::mesh::Image> = t.iter().map(|x| x.as_ref()).collect();
                        // Kit atlases mix stone, slate and timber: measure the family's own texels.
                        let st = mf::stats_by_hint(&refs, &fd.kit_hints, &fam).or_else(|| mf::stats(&refs));
                        let tint = match st {
                            Some(st) => {
                                let (tint, lab) = mf::tint_to_clamped(st, anchor, fd.kit_max_chroma as f32, fd.kit_hue_deg.map(|v| v as f32));
                                let (c0, h0) = mf::chroma_hue(st.mean);
                                let (c1, h1) = mf::chroma_hue(lab);
                                let r1 = |v: f32| (v * 10.0).round() / 10.0;
                                kit_rows.push(json!({
                                    "kit_piece": s.object.clone(), "lab_mean_before": st.mean.map(r1), "lab_mean_after": lab.map(r1),
                                    "delta_e_before": r1(mf::delta_e(st.mean, anchor.mean)), "delta_e_after": r1(mf::delta_e(lab, anchor.mean)),
                                    "chroma_hue_before": [r1(c0), r1(h0)], "chroma_hue_after": [r1(c1), r1(h1)], "tint": tint.map(|v| (v * 1000.0).round() / 1000.0),
                                    "measured_by_hint": fd.kit_hints.contains_key(&fam),
                                }));
                                tint
                            }
                            None => [1.0; 3],
                        };
                        cache.push((ptr, tint));
                        tint
                    }
                };
                for k in 0..3 {
                    s.color[k] *= tint[k];
                }
            }
            family_report.push(json!({"compound": c.id, "family": fam, "kit_pieces": kit_rows}));
        }
        if let Some(g) = c.stone_grade {
            for s in placed.shapes.iter_mut() {
                for k in 0..3 {
                    s.color[k] *= g[k];
                }
            }
        }
        shapes.extend(placed.shapes);
        world.scatter_start = shapes.len();
        shapes.extend(tail);
        world.scene.shapes = Arc::from(shapes);
        world.building_lods.extend(placed.lods);
        world.anchors.buildings.extend(placed.anchors);
        if let (Some(trees), Some(outer)) = (&world.trees, plan.terraces.first()) {
            let poly = &outer.polygon_m;
            let mut layer = (**trees).clone();
            let before = layer.items.len();
            layer.items.retain(|it| {
                let p = [it.pos.x as f64, it.pos.z as f64];
                !agf_assets::compound::inside(poly, p) && !poly.iter().any(|q| ((q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2)).sqrt() < 3.0)
            });
            let cleared = before - layer.items.len();
            world.trees = Some(Arc::new(layer));
            compound_stats.push(json!({"id": c.id, "trees_cleared": cleared}));
        }
        compound_stats.push(json!({"id": c.id, "placed": placed.stats, "build_ms": (start.elapsed().as_secs_f64() * 1000.0).round()}));
    }
    if !desc.compounds.is_empty() {
        // Rebuild the per-camera tail from the (filtered) layers on the next update.
        let mut shapes = world.scene.shapes.to_vec();
        shapes.truncate(world.scatter_start);
        if let Some(t) = &world.trees {
            shapes.extend(t.shapes(None));
        }
        if let Some(s) = &world.scatter {
            shapes.extend(s.shapes(None));
        }
        world.scene.shapes = Arc::from(shapes);
    }
    // Clearings: scatter avoids them (obstacles) and the patch's trees inside them go. Camera
    // view corridors become clearings along their segments (so patch, scatter and forest stay clear).
    let mut clearings = desc.clearings.clone();
    for cam in &desc.cameras {
        let Some(cor) = &cam.corridor else { continue };
        let (ex, ez) = (cam.eye[0].unwrap_or(0.0), cam.eye[2].unwrap_or(0.0));
        let mut ends = vec![cor.to_m.unwrap_or([cam.target[0], cam.target[2]])];
        ends.extend(cor.also_to_m.iter().copied());
        for e in ends {
            let len = ((e[0] - ex).powi(2) + (e[1] - ez).powi(2)).sqrt();
            let n = (len / (cor.width_m * 0.4)).ceil().max(1.0) as usize;
            for k in 0..=n {
                let t = k as f64 / n as f64;
                // Widen toward the far end: the corridor is a view cone, not a tube.
                clearings.push([ex + (e[0] - ex) * t, ez + (e[1] - ez) * t, cor.width_m * (0.35 + 0.65 * t)]);
            }
        }
    }
    if !clearings.is_empty() {
        let desc_clearings = &clearings;
        for c in desc_clearings {
            world.anchors.obstacles.push(Obstacle { center: [c[0] as f32, c[1] as f32], yaw: 0.0, half: [c[2] as f32 * 0.8; 2] });
        }
        if let Some(trees) = &world.trees {
            let mut layer = (**trees).clone();
            layer.items.retain(|it| !clearings.iter().any(|c| ((it.pos.x as f64 - c[0]).powi(2) + (it.pos.z as f64 - c[1]).powi(2)).sqrt() < c[2]));
            world.trees = Some(Arc::new(layer));
            let mut shapes = world.scene.shapes.to_vec();
            shapes.truncate(world.scatter_start);
            if let Some(t) = &world.trees {
                shapes.extend(t.shapes(None));
            }
            world.scene.shapes = Arc::from(shapes);
        }
    }
    if let (Some(r), Some(trees)) = (&river, &world.trees) {
        let mut layer = (**trees).clone();
        let before = layer.items.len();
        layer.items.retain(|it| {
            r.water_at(it.pos.x, it.pos.z).is_none() && r.wetness(it.pos.x, it.pos.z) <= 0.35
        });
        if layer.items.len() != before {
            world.trees = Some(Arc::new(layer));
            let mut shapes = world.scene.shapes.to_vec();
            shapes.truncate(world.scatter_start);
            if let Some(t) = &world.trees {
                shapes.extend(t.shapes(None));
            }
            world.scene.shapes = Arc::from(shapes);
        }
    }
    // Vertex positions in `Mesh` are unit-box normalised ([0, 1]); real model-space metres live
    // in `m.bounds` (`lo[1]..hi[1]`). Map through `bounds` so `height_m` computes the true scale.
    let mesh_y_span = |m: &agf_core::mesh::Mesh| -> (f32, f32) {
        let lo_y = m.bounds[0][1];
        let hi_y = m.bounds[1][1];
        let span = hi_y - lo_y;
        let mut vmin = f32::INFINITY;
        let mut vmax = f32::NEG_INFINITY;
        for part in &m.parts {
            for v in &part.vertices {
                vmin = vmin.min(v.position[1]);
                vmax = vmax.max(v.position[1]);
            }
        }
        if vmin.is_finite() && vmax.is_finite() && vmax > vmin && span > 1e-4 {
            (lo_y + vmin * span, lo_y + vmax * span)
        } else {
            (lo_y, hi_y)
        }
    };
    let mut local_models: HashMap<String, Arc<agf_core::mesh::Mesh>> = HashMap::new();
    let mut resolve_placed_mesh = |ctx: &str, model: Option<&str>, tree: Option<&str>, asset: Option<&str>, variant: Option<usize>| -> Result<(Arc<agf_core::mesh::Mesh>, bool)> {
        match (model, tree, asset) {
            (Some(m), None, None) => {
                let mesh = if m.starts_with("./") || m.starts_with("../") {
                    if let Some(cached) = local_models.get(m) {
                        Arc::clone(cached)
                    } else {
                        let loaded = Arc::new(crate::actors::load_gltf(&base_dir.join(m))?);
                        local_models.insert(m.to_owned(), Arc::clone(&loaded));
                        loaded
                    }
                } else {
                    libraries.load(m)?
                };
                Ok((mesh, false))
            }
            (None, Some(t), None) => {
                let lod = desc.trees.as_ref().map(|t| crate::tree_species::TreeLod::from_desc(&t.lod)).unwrap_or_default();
                let vi = variant.unwrap_or(0);
                ensure!(vi < 8, "{ctx}: tree variant {vi} is outside 0..8");
                let sp = assets.tree_species(ctx, desc.trees.as_ref(), t, vi as u32 + 1, &lod)?;
                Ok((Arc::clone(&sp.variants.get(vi).context("tree species has no variant")?.lods[0]), true))
            }
            (None, None, Some(a)) => Ok((assets.tree_asset(ctx, a, variant)?, true)),
            _ => Err(anyhow::anyhow!("give exactly one of `model`, `tree`, and `asset`")),
        }
    };
    // Props: ground local glTF assets, module-library models, resolved tree species, or explicit tree assets.
    if !desc.props.is_empty() || !line_props.is_empty() {
        let mut shapes = world.scene.shapes.to_vec();
        let tail = shapes.split_off(world.scatter_start.min(shapes.len()));
        for p in desc.props.iter().chain(&line_props) {
            let (x, z) = (p.at_m[0] as f32, p.at_m[1] as f32);
            let yaw = (p.yaw_deg as f32).to_radians();
            match resolve_placed_mesh(&format!("prop `{}`", p.id), p.model.as_deref(), p.tree.as_deref(), p.asset.as_deref(), p.variant) {
                Ok((m, is_tree)) => {
                    let (ylo, yhi) = mesh_y_span(&m);
                    let scale = p.height_m.map_or(p.scale, |h| h / (yhi - ylo).max(0.1) as f64) as f32;
                    let inset = if is_tree { 0.85 } else { 0.0 };
                    let sample = if s03_placement { footprint_ground } else { legacy_footprint_ground };
                    let (gmin, _) = sample(&m, x, z, yaw, scale, &|gx, gz| match patch.as_ref() {
                        Some(pa) if pa.inside_distance(gx, gz) > 0.0 => pa.height(gx, gz),
                        _ => near.height_at(gx, gz),
                    }, if s03_placement { inset } else { 1.0 });
                    let [lo, hi] = m.bounds;
                    let base = if !s03_placement {
                        p.y_m.map_or(gmin - p.sink_m as f32, |y| y as f32)
                    } else if is_tree {
                        p.y_m.map_or(gmin - p.sink_m as f32, |y| y as f32) - ylo * scale
                    } else {
                        p.y_m.map_or(gmin - p.sink_m as f32 - lo[1] * scale, |y| y as f32 - lo[1] * scale)
                    };
                    let mut shape = crate::compound_build::model_shape(&m, glam::Vec3::new(x, base, z), yaw, scale, p.id.clone());
                    if p.tilt_deg != [0.0, 0.0] {
                        let tilt = glam::Mat4::from_rotation_x((p.tilt_deg[0] as f32).to_radians()) * glam::Mat4::from_rotation_z((p.tilt_deg[1] as f32).to_radians());
                        shape.placement.model = glam::Mat4::from_translation(glam::Vec3::new(x, base, z))
                            * glam::Mat4::from_rotation_y(yaw)
                            * tilt
                            * glam::Mat4::from_scale(glam::Vec3::splat(scale));
                    }
                    shapes.push(shape);
                    let r = if is_tree { 1.5 } else { 0.5 * (hi[0] - lo[0]).max(hi[2] - lo[2]) * scale };
                    world.anchors.obstacles.push(Obstacle { center: [x, z], yaw: 0.0, half: [r, r] });
                }
                Err(e) => diagnostics.push(format!("props `{}`: not placed: {e:#}", p.id)),
            }
        }
        world.scatter_start = shapes.len();
        shapes.extend(tail);
        world.scene.shapes = Arc::from(shapes);
    }
    // Frame dressing: assets placed relative to a camera's frustum (after corridors and clearings,
    // so they are never cleared, and before forest, so forest trees avoid their trunks).
    for cam in &desc.cameras {
        if cam.frame_dressing.is_empty() {
            continue;
        }
        let (Some(ex), Some(ez)) = (cam.eye[0], cam.eye[2]) else {
            diagnostics.push(format!("cameras `{}`: frame_dressing needs eye x and z", cam.name));
            continue;
        };
        let mut shapes = world.scene.shapes.to_vec();
        let tail = shapes.split_off(world.scatter_start.min(shapes.len()));
        for fd in &cam.frame_dressing {
            let [x, z] = fd.position([ex, ez], [cam.target[0], cam.target[2]], cam.fov_y_rad());
            let yaw = (fd.yaw_deg as f32).to_radians();
            match resolve_placed_mesh(&format!("frame dressing `{}`", fd.id), fd.model.as_deref(), fd.tree.as_deref(), fd.asset.as_deref(), fd.variant) {
                Ok((m, is_tree)) => {
                    let sample_ground = |gx, gz| match patch.as_ref() {
                        Some(pa) if pa.inside_distance(gx, gz) > 0.0 => pa.height(gx, gz),
                        _ => near.height_at(gx, gz),
                    };
                    // Preserve the offsets of existing framing shots. The explicit asset,
                    // variant or file routes opt into base-band seating and forest exclusion.
                    let legacy = fd.asset.is_none() && fd.variant.is_none()
                        && !is_local_model(fd.model.as_deref());
                    let (lo_y, hi_y) = if legacy { (m.bounds[0][1], m.bounds[1][1]) } else { mesh_y_span(&m) };
                    let scale = fd.height_m.map_or(fd.scale, |h| h / (hi_y - lo_y).max(0.1) as f64) as f32;
                    let (gmin, _) = if legacy {
                        legacy_footprint_ground(&m, x as f32, z as f32, yaw, scale, &sample_ground, 0.35)
                    } else {
                        footprint_ground(&m, x as f32, z as f32, yaw, scale, &sample_ground, if is_tree { 0.85 } else { 0.35 })
                    };
                    let base_y = if legacy { gmin - fd.sink_m as f32 } else { gmin - lo_y * scale - fd.sink_m as f32 };
                    shapes.push(crate::compound_build::model_shape(&m, glam::Vec3::new(x as f32, base_y, z as f32), yaw, scale, fd.id.clone()));
                    if !legacy {
                        let r = if is_tree { 1.5 } else { 1.0 };
                        world.anchors.obstacles.push(Obstacle { center: [x as f32, z as f32], yaw: 0.0, half: [r, r] });
                    }
                    let mut row = json!({
                        "camera": cam.name,
                        "id": fd.id,
                        "at_m": [(x * 10.0).round() / 10.0, (z * 10.0).round() / 10.0],
                        "scale": scale,
                    });
                    if !legacy {
                        row["ground_y_m"] = json!(gmin);
                    }
                    frame_dressed.push(row);
                }
                Err(e) => diagnostics.push(format!("cameras `{}`: frame dressing `{}` not placed: {e:#}", cam.name, fd.id)),
            }
        }
        world.scatter_start = shapes.len();
        shapes.extend(tail);
        world.scene.shapes = Arc::from(shapes);
    }
    for wm in &desc.windmills {
        let (x, z) = (wm.at_m[0] as f32, wm.at_m[1] as f32);
        let y = match patch.as_ref() {
            Some(p) if p.inside_distance(x, z) > 0.0 => p.height(x, z),
            _ => near.height_at(x, z),
        };
        let yaw = (wm.yaw_deg as f32).to_radians();
        let model = wm.model.as_ref().and_then(|id| match libraries.load(id) {
            Ok(m) => Some(match world_family.get(&wm.id) {
                Some((fam, target, fd)) => {
                    let (m2, row) = family_member(&mut libraries, &m, id, &wm.id, *target, fd);
                    family_report.push(json!({"family": fam, "world_member": row}));
                    m2
                }
                None => m,
            }),
            Err(e) => {
                diagnostics.push(format!("windmills `{}`: model `{id}` not loaded: {e:#}; generator windmill used", wm.id));
                None
            }
        });
        match model {
            Some(m) => {
                // The library model is normalised to its real height; `scale` multiplies it.
                let mut shapes = world.scene.shapes.to_vec();
                let tail = shapes.split_off(world.scatter_start.min(shapes.len()));
                // Seat on the lowest ground under the tower's base (no floating downhill edge).
                let sample = if s03_placement { footprint_ground } else { legacy_footprint_ground };
                let (gmin, _) = sample(&m, x, z, yaw, wm.scale as f32, &|x, z| match patch.as_ref() {
                    Some(p) if p.inside_distance(x, z) > 0.0 => p.height(x, z),
                    _ => near.height_at(x, z),
                }, if s03_placement { 0.0 } else { 0.5 });
                shapes.push(crate::compound_build::model_shape(&m, glam::Vec3::new(x, gmin - 0.3, z), yaw, wm.scale as f32, wm.id.clone()));
                world.scatter_start = shapes.len();
                shapes.extend(tail);
                world.scene.shapes = Arc::from(shapes);
                world.anchors.obstacles.push(Obstacle { center: [x, z], yaw: 0.0, half: [4.0, 4.0] });
            }
            None => world.add_windmill(x, y, z, yaw, wm.scale as f32, wm.speed as f32, &wm.id)?,
        }
    }
    // Wildlife: bird shapes go just before the per-camera tail so LOD/scatter rebuilds keep them.
    if let Some(w) = &desc.wildlife {
        let mut shapes = world.scene.shapes.to_vec();
        let mut at = world.scatter_start.min(shapes.len());
        for f in &w.flocks {
            let flock = agf_core::flock::Flock::new(crate::wildlife::flock_params(f));
            let birds = crate::wildlife::bird_shapes(&flock, &f.id);
            let n = birds.len();
            shapes.splice(at..at, birds);
            world.flocks.push(crate::wildlife::FlockView { id: f.id.clone(), flock, first_shape: at });
            at += n;
        }
        world.scatter_start = at;
        world.scene.shapes = Arc::from(shapes);
    }
    if patch.is_none() && desc.settlements.is_empty() && !desc.buildings.is_empty() {
        diagnostics.push("buildings: given but nothing places them (no patch and no settlements)".into());
    }

    // Actors: placed models (authored content, kept ahead of the per-camera scatter tail).
    if !desc.actors.is_empty() {
        let first = world.scene.shapes.len();
        let (placed, actors) = crate::actors::build_actors(&desc.actors, base_dir, first, &mut diagnostics);
        let mut shapes = world.scene.shapes.to_vec();
        shapes.extend(placed);
        world.scene.shapes = Arc::from(shapes);
        world.scatter_start = world.scene.shapes.len();
        world.actors = actors;
    }
    crate::world_wind::install(&mut world, desc.wind.as_ref(), &desc.flags, &mut diagnostics);
    if let Some(c) = &desc.clouds {
        world.clouds = cloud_layer(c)?;
    }
    if world.look.as_ref().and_then(|l| l.sky_hdri.as_ref()).is_some_and(|h| h.replace_clouds) && world.clouds.enabled {
        world.clouds.enabled = false;
        diagnostics.push("sky.hdri: volumetric clouds suppressed (replace_clouds=true)".into());
    }
    // World light rig with `subject_in_sun`: drift the cloud field so the rig's subject (the
    // named camera's target, or the end of the approach) starts in sun.
    if let Some(rig) = desc.sky.as_ref().and_then(|s| s.light_rig.as_ref()).filter(|r| r.rig.subject_in_sun)
        && let Ok(sun) = world_rig_sun(&desc, rig)
    {
        let subject = match (&rig.camera, &rig.approach) {
            (Some(name), _) => desc.cameras.iter().find(|c| &c.name == name).map(|c| glam::Vec3::from(c.target.map(|v| v as f32))),
            (None, Some([_, b])) => Some(glam::Vec3::new(b[0] as f32, 10.0, b[1] as f32)),
            _ => None,
        };
        let toward = glam::Vec3::from(sun.toward().map(|v| v as f32));
        if let Some(p) = subject {
            match cloud_gap_offset(&world.clouds, p, rig.rig.subject_radius_m.unwrap_or(25.0) as f32, toward, 0.0) {
                Some((dt, off, _)) => {
                    world.clouds.field_offset_m = off;
                    diagnostics.push(format!("sky.light_rig: clouds drifted {dt:.0} s along the wind to put the subject in sun"));
                }
                None => diagnostics.push("sky.light_rig: no cloud gap over the subject within 30 min of wind".into()),
            }
        }
    }

    // World-scale forest (P-14), after compounds, clearings, view corridors, props, frame
    // dressing, windmills and actors so it avoids all of them: masks, species and canopy tiles from
    // the biome rules, clear of the patch and of every placed building; the canopy joins the
    // chunked terrain and the impostor tier the outdoor scene.
    let forest = match &desc.forest {
        Some(f) => {
            let start = Instant::now();
            let mut clear: Vec<agf_assets::forest::ClearRect> = Vec::new();
            for b in &world.anchors.buildings {
                let (s, c) = b.yaw.sin_cos();
                let ex = b.half[0] * c.abs() + b.half[1] * s.abs();
                let ez = b.half[0] * s.abs() + b.half[1] * c.abs();
                let r = [b.center[0] - ex, b.center[1] - ez, b.center[0] + ex, b.center[1] + ez];
                clear.push(agf_assets::forest::ClearRect { rect: r, margin_m: 4.0, ramp_m: 25.0 });
            }
            // Authored camera standpoints stay open (a ground camera must not stand inside a tree).
            for c in &desc.cameras {
                if let (Some(x), Some(z)) = (c.eye[0], c.eye[2]) {
                    let (x, z) = (x as f32, z as f32);
                    clear.push(agf_assets::forest::ClearRect { rect: [x - 4.0, z - 4.0, x + 4.0, z + 4.0], margin_m: 4.0, ramp_m: 20.0 });
                }
            }
            // Obstacles (wells, rocks, kept-open clearings) stay free of trees too.
            for o in &world.anchors.obstacles {
                let r = o.half[0].hypot(o.half[1]);
                let rect = [o.center[0] - r, o.center[1] - r, o.center[0] + r, o.center[1] + r];
                clear.push(agf_assets::forest::ClearRect { rect, margin_m: 1.0, ramp_m: 15.0 });
            }
            if let Some(r) = &river {
                for rect in r.forest_clear_rects() {
                    clear.push(agf_assets::forest::ClearRect { rect, margin_m: 1.5, ramp_m: 8.0 });
                }
            }
            let fw = crate::world_forest::ForestWorld::build(
                f,
                crate::world_forest::ForestInputs {
                    world: &desc,
                    assets: &assets,
                    near: Arc::clone(&near),
                    far: ring.clone(),
                    patch_rects: patch.iter().map(ActivePatch::rect).collect(),
                    clear,
                    massing: massing_cfg,
                },
            )
            .context("forest")?;
            let fw = Arc::new(fw);
            let mut o = (*world.outdoor).clone();
            if let Some(h) = &o.heightfield {
                let mut h = (**h).clone();
                h.canopy = Some(fw.canopy.clone());
                o.heightfield = Some(Arc::new(h));
            }
            o.forest = Some(Arc::clone(&fw.layer));
            o.revision = o.revision.wrapping_add(1);
            world.outdoor = Arc::new(o);
            world.forest = Some(Arc::clone(&fw));
            world.scatter_eye_reset();
            Some((fw, start.elapsed().as_secs_f64() * 1000.0))
        }
        None => None,
    };

    // Scatter: rules run against the exact ground (patch inside its rect), the patch's buildings,
    // obstacles and lanes, and the world's roads.
    let mut scatter_stats = Value::Null;
    let mut roads: Vec<Polyline> = desc
        .roads
        .iter()
        .map(|r| Polyline { points: r.points.iter().map(|p| [p[0] as f32, p[1] as f32]).collect(), half_width: r.width_m as f32 * 0.5 })
        .collect();
    roads.extend(world.anchors.roads.iter().cloned());
    let patch_ground = patch.as_ref().map(|p| &p.ground);
    let ground = |x: f32, z: f32| world_ground(&near, patch.as_ref(), x, z);
    let margin = near.cell_m() * 2.0;
    let mut scatter_cache = crate::world_scatter::ScatterRuleCache::default();
    let has_river_stones = river.as_ref().is_some_and(|r| r.has_stones());
    if !desc.scatter.is_empty() || has_river_stones {
        let start = Instant::now();
        let (mut layer, stats, diags) = if !desc.scatter.is_empty() {
            let sw = ScatterWorld {
                height: &ground,
                bounds: [-half + margin, -half + margin, half - margin, half - margin],
                water_level: Some(water_level),
                layers: &desc.layers,
                buildings: &world.anchors.buildings,
                roads: &roads,
                obstacles: &world.anchors.obstacles,
            };
            let (l, st, d, _) = crate::world_scatter::build_scatter_incremental_with_options(
                &desc.scatter,
                sw,
                t.seed,
                base_dir,
                desc.trees.as_ref(),
                &assets,
                &mut scatter_cache,
                gpu_scatter_on,
            )?;
            (l, st, d)
        } else {
            (crate::world_scatter::ScatterLayer::default(), json!([]), Vec::new())
        };
        let stones = crate::world_scatter::add_configured_river_stones(
            &mut layer, river.as_deref(), &ground,
        )?;
        diagnostics.extend(diags);
        scatter_stats = json!({
            "rules": stats,
            "instances": layer.items.len(),
            "build_ms": (start.elapsed().as_secs_f64() * 10000.0).round() / 10.0,
        });
        if let Some((placements, instances)) = stones {
            scatter_stats["river_stone_placements"] = json!(placements);
            scatter_stats["river_stones"] = json!(instances);
        }
        world.set_scatter(layer);
    }
    let gpu_scatter_stats = if gpu_scatter_on && !massing {
        let start = Instant::now();
        let field = build_gpu_scatter_field(
            &desc,
            patch_ground,
            &ground,
            [-half + margin, -half + margin, half - margin, half - margin],
            water_level,
            &roads,
            &world.anchors.buildings,
            &world.anchors.obstacles,
        );
        let field_px = [field.width, field.height];
        let field_rect = field.rect;
        let params = gpu_grass_params(&desc, field, water_level);
        let mut o = (*world.outdoor).clone();
        o.grass.clear();
        o.gpu_grass = Some(params);
        o.revision = o.revision.wrapping_add(1);
        world.outdoor = Arc::new(o);
        Some(json!({
            "enabled": true,
            "field_px": field_px,
            "field_rect": field_rect,
            "build_ms": (start.elapsed().as_secs_f64() * 10.0).round() / 10.0,
        }))
    } else {
        None
    };
    diagnostics.extend(assets.diagnostics());
    let gi = gi_settings(desc.gi.as_ref());
    // Surface weathering + decals (docs/08 §8.3e): skipped in untextured massing mode.
    let surface_stats = if massing {
        world.surface = agf_render::Surface::default();
        json!({"status": "not_run", "reason": "massing mode"})
    } else {
        let sw = ScatterWorld {
            height: &ground,
            bounds: [-half + margin, -half + margin, half - margin, half - margin],
            water_level: Some(water_level),
            layers: &desc.layers,
            buildings: &world.anchors.buildings,
            roads: &roads,
            obstacles: &world.anchors.obstacles,
        };
        let (surface, stats) = crate::world_surface::build_surface(
            &desc,
            sw,
            &ground,
            t.seed,
            base_dir,
            assets.project.as_ref(),
        )?;
        world.surface = surface;
        stats
    };
    if let Some((grey, roughness)) = massing_cfg {
        apply_massing_materials(&mut world, grey, roughness);
    }
    if !massing {
        if let Some(particles) = &desc.particles {
            world.authored_particles =
                crate::world_particles::resolve_authored(particles, base_dir, world.outdoor.wind_dir)?;
            world.particles = crate::world_particles::build(particles, base_dir, world.outdoor.wind_dir)?
                .map(|p| Arc::new(std::sync::Mutex::new(p)));
        }
        if let Some(sfx) = &desc.season_fx {
            let anchor = desc
                .cameras
                .first()
                .map(|c| {
                    let x = c.eye[0].unwrap_or(c.target[0]) as f32;
                    let z = c.eye[2].unwrap_or(c.target[2]) as f32;
                    let y = c.eye[1].map_or_else(|| c.target[1] as f32, |v| v as f32);
                    glam::Vec3::new(x, y, z)
                })
                .unwrap_or(glam::Vec3::new(0.0, 12.0, 0.0));
            world.set_season_particle_anchor(anchor);
            world.set_season_state(sfx.resolve(), sfx.cycle_length_s.max(0.0), sfx.particles);
        }
    }
    let grounding_report = {
        let patch_ref = patch.as_ref();
        let g = |x: f32, z: f32| match patch_ref {
            Some(p) if p.inside_distance(x, z) > 0.0 => p.height(x, z),
            _ => near.height_at(x, z),
        };
        // Footing bottoms (`<id>/footing` kit blocks under hero modules), world y.
        let footings: std::collections::HashMap<String, f32> = world
            .scene
            .shapes
            .iter()
            .filter_map(|s| {
                if !s03_placement {
                    return None;
                }
                let parent = s.object.as_ref()?.strip_suffix("/footing")?.to_owned();
                let lo = (0..8)
                    .map(|k| {
                        let c = glam::Vec3::new(if k & 1 == 0 { s.min[0] } else { s.max[0] }, if k & 2 == 0 { s.min[1] } else { s.max[1] }, if k & 4 == 0 { s.min[2] } else { s.max[2] });
                        s.placement.model.transform_point3(c).y
                    })
                    .fold(f32::INFINITY, f32::min);
                Some((parent, lo))
            })
            .collect();
        let assets: Vec<LintAsset> = world
            .scene
            .shapes
            .iter()
            .filter_map(|s| {
                let o = s.object.as_ref()?;
                if !lint_ids.contains(o) {
                    return None;
                }
                let m = s.placement.mesh.as_ref()?;
                let (scale, rot, pos) = s.placement.model.to_scale_rotation_translation();
                let (yaw, _, _) = rot.to_euler(glam::EulerRot::YXZ);
                let base = pos.y + m.bounds[0][1] * scale.y;
                Some((o.clone(), glam::Vec3::new(pos.x, base, pos.z), yaw, scale.x, Arc::clone(m), footings.get(o).copied()))
            })
            .collect();
        let gs = desc.grounding.clone().unwrap_or_default();
        let r = grounding_lint(&assets, &g, gs.float_tol_m as f32, gs.bury_max_m as f32, &gs.embedded, !s03_placement);
        if r.fail > 0 {
            diagnostics.push(format!("grounding: {} placed asset(s) float or are buried beyond tolerance (stats.grounding)", r.fail));
        }
        r
    };
    let weather_matched = libraries.weather_matched.len();
    let demo_used = std::mem::take(&mut libraries.demo_used);
    drop(libraries);
    let stats = json!({
        "world": desc.id,
        "mode": if massing { "massing" } else { "textured" },
        "massing": massing_cfg.map(|(grey, roughness)| json!({
            "enabled": true,
            "grey": (grey as f64 * 1000.0).round() / 1000.0,
            "roughness": (roughness as f64 * 1000.0).round() / 1000.0,
            "material_lints": "not_run",
            "texel_lints": "not_run",
        })),
        "asset_resolution": assets.report(),
        "near_field": {"size_m": near.size_m, "resolution": near.resolution, "generate_or_cache_ms": (near_ms * 10.0).round() / 10.0},
        "terrain_assembly_ms": (terrain_assembly_ms * 10.0).round() / 10.0,
        "far_ring": ring.as_ref().map(|r| json!({"size_m": r.size_m, "resolution": r.resolution, "seam_error_m": seam_m,
            "max_height_m": r.heights.iter().cloned().fold(f32::MIN, f32::max),
            "peaks": ring_peaks(r, 8, 3000.0)})),
        "patch": desc.patches.first().map(|p| &p.source),
        "water_triangles": world.outdoor.water_triangle_count(),
        "aerial_perspective": look_enabled(&world),
        "clouds": world.clouds.active(),
        "actors": world.actors.iter().map(|a| &a.id).collect::<Vec<_>>(),
        "scatter": scatter_stats,
        "gi": gi.enabled.then(|| json!({"cascades": gi.resolved_cascades().iter().map(|c| json!({"spacing_m": c.spacing_m, "dims": c.dims})).collect::<Vec<_>>()})),
        "settlements": settlement_stats,
        "kit_buildings": world.building_lods.len(),
        "compounds": compound_stats,
        "material_families": family_report,
        "weather_families": desc.weather_families.as_deref().map(|file| json!({
            "file": file, "enabled": weather_families.is_some(),
            "matched_models": weather_matched,
        })),
        "frame_dressing": frame_dressed,
        "grounding": grounding_report,
        "prop_line_pieces": line_props.len(),
        "demo_only_models": demo_used,
        "decal_anchor_lines": world.decal_anchors().iter().map(|(_, a)| a.wall_base.len() + a.thresholds.len() + a.under_eave.len() + a.beam_plaster.len()).sum::<usize>(),
        "surface": surface_stats,
        "trees": crate::tree_species::built_species().iter().chain(crate::scanned_trees::built().iter()).map(|s| s.report()).collect::<Vec<_>>(),
        "diagnostics": diagnostics,
    });
    let mut stats = stats;
    if let Some((f, ms)) = &forest {
        let mut r = f.report.clone();
        r["build_ms"] = json!((ms * 10.0).round() / 10.0);
        stats["forest"] = r;
    }
    if let Some(gs) = gpu_scatter_stats {
        stats["gpu_scatter"] = gs;
    }
    let base_dir = base_dir.to_path_buf();
    Ok(WorldBundle {
        desc,
        weather_families,
        world,
        near,
        water_level,
        has_far_ring,
        patch,
        river,
        stats,
        diagnostics,
        base_dir,
        gi,
        scatter_cache,
        terrain_cache_hit,
    })
}

/// Convert `WorldDesc::gpu_scatter` (or default parameters when enabled via `scatter[].gpu_scatter`)
/// into renderer [`agf_render::GpuGrassParams`] bound to a baked [`agf_render::GpuScatterField`].
/// Shared between cold world build and `world_hot` uniform updates so `hot == cold` bit-for-bit.
pub fn gpu_grass_params(
    desc: &WorldDesc,
    field: Arc<agf_render::GpuScatterField>,
    water_level: f32,
) -> agf_render::GpuGrassParams {
    let g = desc.gpu_scatter.clone().unwrap_or_default();
    let seed = if g.seed != 0 {
        g.seed
    } else {
        desc.terrain.seed as u32
    };
    let mut radius_m = g.radius_m as f32;
    let mut fade_m = g.fade_m as f32;
    let mut min_normal_y = g.min_normal_y as f32;
    if desc.gpu_scatter.is_none() {
        if let Some(lod_max) = desc
            .scatter
            .iter()
            .filter(|r| crate::world_scatter::rule_skipped_for_gpu_scatter(r, true))
            .filter_map(|r| r.lod_distances_m.last().copied())
            .reduce(f64::max)
        {
            radius_m = (lod_max as f32).max(10.0);
            fade_m = (radius_m * 0.6).min(fade_m);
        }
        // Derive slope threshold from skipped meadow grass rules when world.gpu_scatter is absent.
        if let Some(max_slope_deg) = desc
            .scatter
            .iter()
            .filter(|r| crate::world_scatter::rule_skipped_for_gpu_scatter(r, true))
            .filter_map(|r| r.constraints.slope_deg.map(|s| s[1]))
            .reduce(f64::min)
        {
            min_normal_y = max_slope_deg.to_radians().cos().clamp(0.0, 1.0) as f32;
        }
    }
    agf_render::GpuGrassParams {
        field,
        density_per_m2: g.density_per_m2 as f32,
        radius_m,
        fade_m: fade_m.min(radius_m),
        scale: g.scale.map(|v| v as f32),
        height_scale: g.height_scale.map(|v| v as f32),
        clumping: g.clumping as f32,
        flowers: g.flowers as f32,
        min_normal_y,
        hue_bias: g.hue_bias as f32,
        water_level,
        seed,
        max_instances: g.max_instances,
    }
}

#[allow(clippy::too_many_arguments)]
fn build_gpu_scatter_field(
    desc: &WorldDesc,
    patch: Option<&agf_wb_ground::GroundPatch>,
    ground: &dyn Fn(f32, f32) -> f32,
    fallback_bounds: [f32; 4],
    water_level: f32,
    roads: &[Polyline],
    buildings: &[BuildingAnchor],
    obstacles: &[Obstacle],
) -> Arc<agf_render::GpuScatterField> {
    let rect = desc
        .gpu_scatter
        .as_ref()
        .and_then(|g| g.region_m)
        .map(|r| r.map(|v| v as f32))
        .or_else(|| {
            let mut union: Option<[f32; 4]> = None;
            for r in &desc.scatter {
                if crate::world_scatter::is_grass_scatter_rule(r)
                    && let Some(reg) = r.region_m
                {
                    let reg = reg.map(|v| v as f32);
                    union = Some(match union {
                        Some(u) => [u[0].min(reg[0]), u[1].min(reg[1]), u[2].max(reg[2]), u[3].max(reg[3])],
                        None => reg,
                    });
                }
            }
            union
        })
        .or_else(|| patch.map(|p| p.rect))
        .unwrap_or(fallback_bounds);

    let span_x = (rect[2] - rect[0]).max(1.0);
    let span_z = (rect[3] - rect[1]).max(1.0);
    let width = ((span_x / 0.35).ceil() as u32).clamp(64, 512);
    let height = ((span_z / 0.35).ceil() as u32).clamp(64, 512);
    let dx = span_x / (width - 1) as f32;
    let dz = span_z / (height - 1) as f32;
    // Match CPU `Scatterer::normal` finite difference step (`e = 0.5 m`).
    let eps = 0.5f32;

    // Union of CPU grass scatter rules' height constraints (e.g. meadow-grass [0.6, 40], shore-reeds [0.06, 1.1]).
    // When every grass scatter rule constrains height_m, enforce the union upper/lower bounds on the field mask.
    let grass_rules: Vec<_> = desc
        .scatter
        .iter()
        .filter(|r| crate::world_scatter::is_grass_scatter_rule(r))
        .collect();
    let height_band: Option<[f32; 2]> = if !grass_rules.is_empty()
        && grass_rules.iter().all(|r| r.constraints.height_m.is_some())
    {
        let mut lo = f32::INFINITY;
        let mut hi = f32::NEG_INFINITY;
        for r in &grass_rules {
            if let Some([a, b]) = r.constraints.height_m {
                lo = lo.min(a as f32);
                hi = hi.max(b as f32);
            }
        }
        Some([lo, hi])
    } else {
        None
    };

    let mut heights = Vec::with_capacity((width * height) as usize);
    let mut mask = Vec::with_capacity((width * height) as usize);

    let seg_dist_sq = |px: f32, pz: f32, a: [f32; 2], b: [f32; 2]| -> f32 {
        let abx = b[0] - a[0];
        let abz = b[1] - a[1];
        let len2 = abx * abx + abz * abz;
        if len2 <= 1e-8 {
            return (px - a[0]).powi(2) + (pz - a[1]).powi(2);
        }
        let t = (((px - a[0]) * abx + (pz - a[1]) * abz) / len2).clamp(0.0, 1.0);
        let cx = a[0] + abx * t;
        let cz = a[1] + abz * t;
        (px - cx).powi(2) + (pz - cz).powi(2)
    };
    let in_obb = |px: f32, pz: f32, c: [f32; 2], yaw: f32, half: [f32; 2], pad: f32| -> bool {
        let rx = px - c[0];
        let rz = pz - c[1];
        let (s, cs) = yaw.sin_cos();
        let lx = rx * cs + rz * s;
        let lz = -rx * s + rz * cs;
        lx.abs() < half[0] + pad && lz.abs() < half[1] + pad
    };

    for iz in 0..height {
        let z = rect[1] + iz as f32 * dz;
        for ix in 0..width {
            let x = rect[0] + ix as f32 * dx;
            let y = ground(x, z);
            heights.push(y);

            let hx0 = ground(x - eps, z);
            let hx1 = ground(x + eps, z);
            let hz0 = ground(x, z - eps);
            let hz1 = ground(x, z + eps);
            let n = glam::Vec3::new(hx0 - hx1, 2.0 * eps, hz0 - hz1).normalize_or(glam::Vec3::Y);
            // Pack `n.y` directly as 16-bit floored fixed point into `(r, g)` so ridge crests
            // never cancel opposite horizontal normal components into false flat normals.
            let ny_u16 = (n.y.clamp(0.0, 1.0) * 65535.0).floor() as u16;
            let ny_hi = (ny_u16 >> 8) as u8;
            let ny_lo = (ny_u16 & 0xFF) as u8;

            let mut surv = 1.0f32;
            let in_patch = patch.is_some_and(|p| p.inside_distance(x, z) > 0.0);
            if let Some([h_lo, h_hi]) = height_band {
                let eff_lo = if in_patch { h_lo.min(water_level + 0.06) } else { h_lo };
                if y < eff_lo || y > h_hi {
                    surv = 0.0;
                }
            }
            if surv > 0.0 && in_patch {
                let rw = outdoor_world::road_weight(x, z);
                if rw > 0.20 {
                    surv = 0.0;
                } else if rw > 0.12 {
                    surv *= 1.0 - (rw - 0.12) / 0.08;
                }
            }
            if surv > 0.0 {
                for rd in roads {
                    let hw = rd.half_width + 0.25;
                    let hw2 = hw * hw;
                    for seg in rd.points.windows(2) {
                        if seg_dist_sq(x, z, seg[0], seg[1]) < hw2 {
                            surv = 0.0;
                            break;
                        }
                    }
                    if surv <= 0.0 {
                        break;
                    }
                }
            }
            if surv > 0.0 {
                for b in buildings {
                    if in_obb(x, z, b.center, b.yaw, b.half, 0.25) {
                        surv = 0.0;
                        break;
                    }
                }
            }
            if surv > 0.0 {
                for o in obstacles {
                    if in_obb(x, z, o.center, o.yaw, o.half, 0.10) {
                        surv = 0.0;
                        break;
                    }
                }
            }
            if surv > 0.0 {
                for cl in &desc.clearings {
                    let r = cl[2] as f32;
                    if (x - cl[0] as f32).powi(2) + (z - cl[1] as f32).powi(2) < r * r {
                        surv = 0.0;
                        break;
                    }
                }
            }
            let surv_u8 = (surv.clamp(0.0, 1.0) * 255.0).round() as u8;
            let biome_u8 = if y < water_level + 0.52 {
                220u8
            } else if in_patch && x < -18.0 && z < 2.0 && y > 2.8 {
                140u8
            } else {
                0u8
            };
            mask.push([ny_hi, ny_lo, surv_u8, biome_u8]);
        }
    }

    Arc::new(agf_render::GpuScatterField::new(
        rect, width, height, heights, mask,
    ))
}

/// The world file's `gi` section as renderer settings (absent: off; unset fields: defaults).
pub fn gi_settings(desc: Option<&agf_assets::world::GiDesc>) -> GiSettings {
    let mut s = GiSettings::default();
    let Some(d) = desc else {
        return s;
    };
    s.enabled = d.enabled;
    s.cascades = d.cascades.iter().map(|c| GiCascade { spacing_m: c.spacing_m as f32, dims: c.dims }).collect();
    let set_u = |dst: &mut u32, v: Option<u32>| {
        if let Some(v) = v {
            *dst = v;
        }
    };
    let set_f = |dst: &mut f32, v: Option<f64>| {
        if let Some(v) = v {
            *dst = v as f32;
        }
    };
    set_u(&mut s.rays_per_probe, d.rays_per_probe);
    set_u(&mut s.bounces, d.bounces);
    set_u(&mut s.probes_per_frame, d.probes_per_frame);
    set_u(&mut s.voxels_per_probe, d.voxels_per_probe);
    set_f(&mut s.max_ray_m, d.max_ray_m);
    set_f(&mut s.normal_bias, d.normal_bias);
    set_f(&mut s.view_bias, d.view_bias);
    set_f(&mut s.intensity, d.intensity);
    set_f(&mut s.foliage_density_per_m, d.foliage_density_per_m);
    set_f(&mut s.sun_rebake_deg, d.sun_rebake_deg);
    set_f(&mut s.specular_occlusion, d.specular_occlusion);
    if let Some(v) = d.emissive {
        s.emissive = v;
    }
    if let Some(v) = d.point_lights {
        s.point_lights = v;
    }
    s
}

/// The `n` highest summits of a heightfield at least `min_sep_m` apart, as `[x, height, z]`
/// (camera placement aid recorded in the world stats).
pub fn ring_peaks(h: &Heightfield, n: usize, min_sep_m: f32) -> Vec<[f32; 3]> {
    let res = h.resolution as usize;
    let cell = h.size_m / (res - 1) as f32;
    let mut order: Vec<usize> = (0..res * res).step_by(1).collect();
    order.sort_by(|&a, &b| h.heights[b].total_cmp(&h.heights[a]));
    let mut out: Vec<[f32; 3]> = Vec::new();
    for i in order {
        let p = [(i % res) as f32 * cell - h.size_m * 0.5, h.heights[i], (i / res) as f32 * cell - h.size_m * 0.5];
        if out.iter().all(|q| ((q[0] - p[0]).powi(2) + (q[2] - p[2]).powi(2)).sqrt() >= min_sep_m) {
            out.push(p);
            if out.len() == n {
                break;
            }
        }
    }
    out
}

/// Engine cloud layer from the world file's `clouds` section (unset fields keep the defaults).
pub fn cloud_layer(c: &agf_assets::world_cinematic::CloudsDesc) -> Result<agf_render::CloudLayer> {
    let mut l = agf_render::CloudLayer { enabled: c.enabled.unwrap_or(true), ..Default::default() };
    l.bottom_m = c.altitude_m[0] as f32;
    l.top_m = c.altitude_m[1] as f32;
    let set = |dst: &mut f32, v: Option<f64>| {
        if let Some(v) = v {
            *dst = v as f32;
        }
    };
    set(&mut l.coverage, c.coverage);
    set(&mut l.coverage_softness, c.coverage_softness);
    set(&mut l.density, c.density_per_km.map(|v| v / 1000.0));
    // The authored contract also names cumulonimbus; this renderer still uses the 0..=1 profile.
    set(&mut l.cloud_type, c.type_value()?.map(|value| value.min(1.0)));
    set(&mut l.type_variation, c.type_variation);
    set(&mut l.shape_scale_m, c.shape_scale_m);
    set(&mut l.detail_scale_m, c.detail_scale_m);
    set(&mut l.detail_strength, c.detail_strength);
    set(&mut l.dome_relief, c.dome_relief);
    set(&mut l.domain_warp, c.domain_warp);
    set(&mut l.occluder_shadow, c.actor_shadow);
    if let Some(w) = c.wind_m_s {
        l.wind_m_s = w.map(|v| v as f32);
    }
    if let Some(s) = c.seed {
        l.seed = s;
    }
    if let Some(w) = &c.weather {
        set(&mut l.weather_scale_m, w.scale_m);
        if let Some(n) = w.cells {
            l.weather_cells = n;
        }
    }
    if let Some(li) = &c.lighting {
        set(&mut l.albedo, li.albedo);
        if let Some(g) = li.phase_g {
            l.phase_g = g.map(|v| v as f32);
        }
        set(&mut l.phase_back_weight, li.phase_back_weight);
        if let Some(m) = li.multi_scatter {
            l.multi_scatter = m.map(|v| v as f32);
        }
        set(&mut l.powder, li.powder);
        if let Some(n) = li.ms_octaves {
            l.ms_octaves = n.clamp(1, 8);
        }
        set(&mut l.ambient, li.ambient);
    }
    if let Some(q) = &c.quality {
        if let Some(level) = &q.level {
            ensure!(l.apply_quality(level), "clouds.quality.level `{level}` is not low|medium|high|cinematic");
        }
        if let Some(n) = q.march_steps {
            l.march_steps = n;
        }
        if let Some(n) = q.light_steps {
            l.light_steps = n;
        }
        set(&mut l.max_distance_m, q.max_distance_m);
        set(&mut l.march_scale, q.march_scale);
        set(&mut l.near_fade_m, q.near_fade_m);
        l.debug_view = match q.debug_view.as_deref() {
            None | Some("off") => 0,
            Some("sun_transmittance") => 1,
            Some("ambient") => 2,
            Some(o) => bail!("clouds.quality.debug_view `{o}` is not off|sun_transmittance|ambient"),
        };
        set(&mut l.temporal_blend, q.temporal_blend);
    }
    if let Some(s) = &c.shadows {
        if let Some(e) = s.enabled {
            l.shadows = e;
        }
        set(&mut l.shadow_strength, s.strength);
        set(&mut l.shadow_extent_m, s.extent_m);
    }
    if let Some(k) = c.keep_sky_clouds {
        l.replace_sky_clouds = !k;
    }
    Ok(l)
}

fn look_enabled(w: &RivervaleWorld) -> bool {
    w.lighting_ext.atmosphere.aerial.enabled
}

/// Near/far clip planes for a world: 30 km with a far ring (docs/08 §8.3a), or three quarters of
/// a larger ring's size so its whole extent stays inside the frustum.
pub fn clip_planes(bundle: &WorldBundle) -> (f32, f32) {
    match bundle.desc.terrain.far_ring.as_ref().filter(|_| bundle.has_far_ring) {
        Some(r) => (0.2, (r.size_m as f32 * 0.75).max(30_000.0)),
        None => (0.1, 2_000.0),
    }
}

/// Depth of field from a camera's lens data (only when it gives an aperture).
pub fn camera_dof(c: &CameraDesc, eye: [f32; 3]) -> Option<agf_render::DepthOfField> {
    let aperture = c.aperture_f?;
    let sensor = c.sensor_height_mm.unwrap_or(agf_assets::world::DEFAULT_SENSOR_HEIGHT_MM);
    let focal = c.focal_length_mm.unwrap_or_else(|| sensor * 0.5 / (c.fov_y_rad() * 0.5).tan());
    let target = c.target.map(|v| v as f32);
    let dist = ((0..3).map(|i| (target[i] - eye[i]).powi(2)).sum::<f32>()).sqrt();
    Some(agf_render::DepthOfField {
        enabled: true,
        focal_length_mm: focal as f32,
        aperture_f: aperture as f32,
        focus_distance_m: c.focus_distance_m.map_or(dist, |f| f as f32),
        sensor_height_mm: sensor as f32,
        ..Default::default()
    })
}

/// Gate cameras from the world file (`eye[1] == null` snaps to ground + `eye_height_m`).
pub fn world_cameras(bundle: &WorldBundle) -> Vec<crate::scene_gate::GateCamera> {
    bundle
        .desc
        .cameras
        .iter()
        .map(|c: &CameraDesc| {
            let (x, z) = (c.eye[0].unwrap_or(0.0) as f32, c.eye[2].unwrap_or(0.0) as f32);
            let y = match c.eye[1] {
                Some(y) => y as f32,
                None => bundle.ground(x, z) + c.eye_height_m.unwrap_or(agf_assets::world::DEFAULT_EYE_HEIGHT_M) as f32,
            };
            let day_cycle_on = bundle.desc.day_cycle.as_ref().is_some_and(|d| d.enabled);
            let hour = if day_cycle_on {
                c.time_of_day
                    .map(|h| h as f32)
                    .or(Some(bundle.world.day_cycle.start_hour))
            } else {
                None
            };
            crate::scene_gate::GateCamera {
                name: Box::leak(c.name.clone().into_boxed_str()),
                time: c.time_of_day.map_or(bundle.world.time_of_day, time_for_hours),
                hour,
                eye: [x, y, z],
                target: c.target.map(|v| v as f32),
                fov_y_rad: c.fov_y_rad() as f32,
                hero: c.hero,
                exposure_bias_ev: c.exposure_bias_ev.unwrap_or(0.0) as f32,
                lut: c.lut.as_ref().map(|p| bundle.base_dir.join(p)),
                lut_strength: c.lut_strength.unwrap_or(1.0) as f32,
                composition: c.composition.clone(),
                dof: camera_dof(c, [x, y, z]),
                rig: c.rig.clone(),
                light_rig: c.light_rig.clone(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s03_world_model_libraries_are_ordered_and_report_only_successful_demo_loads() -> Result<()> {
        use sha2::{Digest, Sha256};
        let tmp = tempfile::tempdir()?;
        let base = tmp.path().join("examples/worlds");
        let pp = tmp.path().join(".assets/packs/loose/models");
        let fallback = tmp.path().join("fallback");
        let bytes = include_bytes!("../../../examples/ground/scale-figure-1p8m.gltf");
        let hash = format!("{:x}", Sha256::digest(bytes));
        let write_library = |dir: &Path, demo_only: bool, ids: &[&str]| -> Result<()> {
            let mut models = serde_json::Map::new();
            for &id in ids {
                let model_dir = dir.join(id);
                std::fs::create_dir_all(&model_dir)?;
                if !demo_only || id != "missing-bytes" {
                    std::fs::write(model_dir.join("model.gltf"), bytes)?;
                }
                models.insert(id.to_owned(), json!({
                    "source": "fixture", "source_url": "https://example.invalid/fixture",
                    "license": if demo_only { "LicenseRef-Fab-Standard" } else { "CC0-1.0" },
                    "author": "fixture", "gltf": "model.gltf",
                    "files": {"model.gltf": {"bytes": bytes.len(), "sha256": hash}}
                }));
            }
            let mut manifest = json!({"schema": "rge-model-library/0.1", "models": models});
            if demo_only {
                manifest["demo_only"] = json!(true);
            }
            std::fs::write(dir.join("manifest.json"), serde_json::to_vec(&manifest)?)?;
            Ok(())
        };
        write_library(&pp, true, &["shared", "missing-bytes"])?;
        write_library(&fallback, false, &["shared", "fallback-only", "missing-bytes"])?;
        let mut diagnostics = Vec::new();
        let mut libs = ModuleLibrary::open([tmp.path().join("missing"), pp.clone(), fallback.clone()], &mut diagnostics);
        assert_eq!(diagnostics.len(), 1);
        assert!(libs.load("missing-bytes").is_err(), "broken override must not silently load a different asset");
        assert!(libs.demo_used.is_empty());
        let shared = libs.load("shared")?;
        assert!(Arc::ptr_eq(&shared, &libs.load("shared")?));
        libs.load("fallback-only")?;
        std::fs::write(pp.join("shared/model.gltf"), b"wrong bytes")?;
        let mut tampered = ModuleLibrary::open([pp.clone()], &mut Vec::new());
        assert!(format!("{:#}", tampered.load("shared").unwrap_err()).contains("ASSET_HASH_MISMATCH"));
        assert!(tampered.demo_used.is_empty());
        std::fs::write(pp.join("shared/model.gltf"), bytes)?;
        assert_eq!(libs.demo_used.into_iter().collect::<Vec<_>>(), ["shared".to_string()]);
        let mut next_world = ModuleLibrary::open([fallback], &mut Vec::new());
        assert!(!Arc::ptr_eq(&shared, &next_world.load("shared")?));
        assert!(next_world.demo_used.is_empty());

        // Build through production resolution, not only the standalone lookup.
        std::fs::create_dir_all(&base)?;
        std::fs::write(base.join("figure.gltf"), bytes)?;
        let mut world = small_world_json();
        let pack = base.join(".assets/locked");
        let payload = pack.join("assets/locked-only");
        std::fs::create_dir_all(&payload)?;
        std::fs::write(payload.join("model.gltf"), bytes)?;
        let raw = serde_json::to_vec(&json!({
            "schema": "agf-pack/0.1", "id": "fixture", "version": "0.1.0",
            "visibility": "public", "compat": {"engine_min": "0.0.0", "engine_max_exclusive": "99.0.0", "schemas": {}},
            "roles": {"prop:crate": ["locked-only"]}, "data": {}, "redistribution": {}, "totals": {},
            "assets": {"locked-only": {
                "role": "prop:crate", "license": "CC0-1.0", "source": "fixture",
                "redistribution": "allowed", "bytes": bytes.len(), "provenance": {},
                "library": {"source": "fixture", "source_url": "https://example.invalid/fixture",
                    "license": "CC0-1.0", "author": "fixture", "gltf": "model.gltf",
                    "files": {"model.gltf": {"bytes": bytes.len(), "sha256": hash}}}
            }}
        }))?;
        std::fs::write(pack.join("pack.json"), &raw)?;
        std::fs::write(base.join("assets.lock.json"), serde_json::to_vec(&json!({
            "schema": "rge-project-assets/0.1", "assets": {}, "packs": {"pack:fixture@0.1.0": {
                "from": "locked", "path": "locked", "pack_sha256": format!("{:x}", Sha256::digest(&raw)),
                "bytes": raw.len()
            }}
        }))?)?;
        world["model_libraries"] = json!([
            "pack:loose", "pack:fixture", "../../.assets/packs/loose/models", "../../fallback"
        ]);
        world["props"] = json!([
            {"id": "shared-prop", "model": "shared", "at_m": [8, 8]},
            {"id": "locked-prop", "model": "locked-only", "at_m": [10, 8]},
            {"id": "tall-prop", "model": "./figure.gltf", "height_m": 3.6, "at_m": [12, 8]},
            {"id": "bad-prop", "model": "missing-bytes", "at_m": [14, 8]},
        ]);
        world["prop_lines"] = json!([
            {"id": "stones", "models": ["fallback-only"], "points_m": [[0, 2], [5, 2]], "spacing_m": 2}
        ]);
        world["cameras"][0]["frame_dressing"] = json!([
            {"id": "edge", "model": "./figure.gltf", "frame_x": 0.2, "distance_m": 9, "height_m": 3.6}
        ]);
        let desc = agf_assets::world::load_world_bytes(&serde_json::to_vec(&world)?)?;
        let built = build_world_in(desc, None, &base)?;
        assert_eq!(built.stats["demo_only_models"], json!(["shared"]));
        assert_eq!(built.stats["prop_line_pieces"], 3);
        assert!(built.diagnostics.iter().any(|d| d.contains("`pack:loose`") && d.contains("not in project lock")));
        let shapes = &built.world.scene.shapes;
        let tall = shapes.iter().find(|s| s.object.as_deref() == Some("tall-prop")).context("local prop")?;
        let measured = tall.placement.model.transform_vector3(glam::Vec3::Y * (tall.max[1] - tall.min[1])).length();
        assert!((measured - 3.6).abs() < 1e-5);
        assert_eq!(built.stats["frame_dressing"][0]["id"], "edge");
        assert!(shapes.iter().any(|s| s.object.as_deref() == Some("stones#2")));
        assert!(shapes.iter().any(|s| s.object.as_deref() == Some("locked-prop")));
        assert!(!shapes.iter().any(|s| s.object.as_deref() == Some("bad-prop")));
        assert!(built.diagnostics.iter().any(|d| d.contains("bad-prop") && d.contains("not placed")));

        Ok(())
    }

    #[test]
    fn s03_tracked_examples_select_the_expected_placement_route() -> Result<()> {
        let dir = agf_assets::tools_root().join("examples/worlds");
        let mut paths: Vec<_> = std::fs::read_dir(dir)?
            .map(|e| e.map(|e| e.path()))
            .collect::<std::io::Result<_>>()?;
        paths.sort();
        let mut legacy = 0;
        let mut chimney_legacy = 0;
        let mut saw_valley_fog_legacy = false;
        let mut opt_in = Vec::new();
        for path in paths {
            let Some(name) = path.file_name().and_then(|n| n.to_str()).filter(|n| n.ends_with(".world.json")) else {
                continue;
            };
            let desc = agf_assets::world::load_world(&path).with_context(|| format!("loading {name}"))?;
            let enabled = uses_s03_placement(&desc);
            println!("{name}: {}", if enabled { "S03" } else { "legacy" });
            if enabled {
                opt_in.push(name.to_owned());
            } else {
                if matches!(name, "smoke-chimney-close.world.json" | "smoke-chimney-close-on.world.json") {
                    chimney_legacy += 1;
                }
                if name == "rivervale-valley-fog.world.json" {
                    saw_valley_fog_legacy = true;
                }
                legacy += 1;
            }
        }
        assert!(legacy > 0);
        assert_eq!(
            chimney_legacy, 2,
            "smoke-chimney-close worlds must remain on legacy placement"
        );
        assert!(
            saw_valley_fog_legacy,
            "rivervale-valley-fog.world.json must remain on legacy placement"
        );
        assert_eq!(
            opt_in,
            [
                "showcase-v6-autumn.world.json",
                "showcase-v6-night.world.json",
                "showcase-v6-shaft-clouds.world.json",
                "showcase-v6-shafts-side-back-off.world.json",
                "showcase-v6-shafts-side-back.world.json",
                "showcase-v6-smoke-106-off.world.json",
                "showcase-v6-smoke-106-on.world.json",
                "showcase-v6-smoke-on.world.json",
                "showcase-v6-sun-shafts.world.json",
                "showcase-v6-winter-night.world.json",
                "showcase-v6-winter.world.json",
                "showcase-v6.world.json",
            ]
            .map(str::to_owned),
        );
        Ok(())
    }

    #[test]
    fn sun_shafts_are_independent_of_planetary_scattering() {
        let parsed: agf_assets::world::ScatteringDesc = serde_json::from_value(
            serde_json::json!({"sun_shafts":{"enabled":true,"extinction_per_m":0.0015,"steps":48}}),
        ).unwrap();
        let medium = scattering_from_desc(&parsed);
        assert!(!medium.enabled);
        assert!(medium.sun_shafts.enabled);
        assert!(!medium.sun_shafts.screen_space);
        assert_eq!(medium.sun_shafts.steps, 48);
        assert_eq!(medium.sun_shafts.extinction_per_m, 0.0015);
        assert_eq!(medium.sun_shafts.scale_height_m, agf_render::SunShafts::default().scale_height_m);
        assert!(!scattering_from_desc(&Default::default()).sun_shafts.enabled);
    }

    #[test]
    fn gi_section_maps_to_renderer_settings() {
        use agf_assets::world::GiDesc;
        let desc: GiDesc = serde_json::from_value(json!({
            "cascades": [{"spacing_m": 0.75, "dims": [24, 16, 24]}, {"spacing_m": 3, "dims": [32, 16, 32]}],
            "bounces": 2, "probes_per_frame": 128, "sun_rebake_deg": 5, "point_lights": false
        }))
        .unwrap();
        let s = gi_settings(Some(&desc));
        assert!(s.enabled && !s.point_lights && s.emissive);
        assert_eq!((s.bounces, s.probes_per_frame, s.sun_rebake_deg), (2, 128, 5.0));
        assert_eq!(s.resolved_cascades()[0], GiCascade { spacing_m: 0.75, dims: [24, 16, 24] });
        let off: GiDesc = serde_json::from_value(json!({"enabled": false})).unwrap();
        let s = gi_settings(Some(&off));
        assert!(!s.enabled && s.resolved_cascades().len() == 3);
        assert!(!gi_settings(None).enabled);
    }

    fn small_world_json() -> Value {
        json!({
            "schema": "agf-world/0.1",
            "id": "small",
            "terrain": {
                "size_m": 512, "resolution": 129, "seed": 4, "base_height_m": 20,
                "noise": [{"kind": "fbm", "frequency_per_km": 3, "amplitude_m": 30, "octaves": 4}],
                "water_level_m": 8,
                "far_ring": {"size_m": 4096, "resolution": 129, "blend_m": 400,
                    "mountains": [{"kind": "ridged", "frequency_per_km": 0.8, "amplitude_m": 1500, "octaves": 5}],
                    "mountain_rise_m": [600, 1800]}
            },
            "layers": [
                {"id": "rock", "role": "terrain:rock", "rules": {"slope_deg": [35, 90]}},
                {"id": "snow", "role": "terrain:snow", "rules": {"height_m": [900, 5000], "slope_deg": [0, 45], "blend_m": 120}},
                {"id": "scree", "role": "terrain:gravel"}
            ],
            "sky": {"preset": "golden"},
            "atmosphere": {"aerial_perspective": {"enabled": true}},
            "cameras": [{"name": "c", "eye": [0, null, 0], "target": [100, 30, 100], "fov_deg": 50, "time_of_day": 9}]
        })
    }

    fn small_world() -> WorldDesc {
        agf_assets::world::load_world_bytes(&serde_json::to_vec(&small_world_json()).unwrap()).unwrap()
    }

    fn pending_fields(bundle: &WorldBundle) -> Vec<&str> {
        let mut fields: Vec<_> = bundle.diagnostics.iter().map(String::as_str)
            .filter(|d| d.contains(": contract-only, consumed by ")).collect();
        fields.sort_unstable();
        fields
    }

    #[test]
    fn s01_build_world_reports_exactly_the_contract_only_fields() -> Result<()> {
        let mut world = small_world_json();
        let fixture: Value = serde_json::from_str(include_str!("../tests/fixtures/s01-world-fields.json"))?;
        world.as_object_mut().unwrap().extend(fixture.as_object().unwrap().clone());
        world["props"] = json!([
            {"id": "tree", "tree": "pine", "variant": 0, "height_m": 4, "at_m": [2, 3]},
            {"id": "asset", "asset": "sample-tree", "tilt_deg": [4, 0], "at_m": [4, 5]},
            {"id": "local", "model": "./sample.glb", "at_m": [6, 7]}
        ]);
        world["grounding"] = json!({"embedded": ["sample"]});
        world["cameras"][0]["frame_dressing"] = json!([
            {"id": "edge", "asset": "sample-tree", "variant": 0, "frame_x": 0.2, "distance_m": 9},
        ]);
        world["atmosphere"]["scattering"] = json!({"sky_exposure_ev": 0});
        world["clouds"] = json!({
            "enabled": false, "altitude_m": [800, 1600], "cloud_type": "cumulonimbus",
            "curl_strength": 0, "lighting": {"sun_scale": 1}
        });
        world["render"]["shadows"]["pcss"] = json!(false);

        let desc = agf_assets::world::load_world_bytes(&serde_json::to_vec(&world)?)?;
        let root = tempfile::tempdir()?;
        std::fs::write(root.path().join("test-weather.json"), r#"{"families":{"test":{"lichen":0.4}}}"#)?;
        let built = build_world_in(desc, None, root.path())?;
        assert_eq!(built.stats["weather_families"]["enabled"], true);
        let mut expected: Vec<_> = include_str!("../tests/fixtures/s01-contract-diagnostics.txt").lines().collect();
        expected.sort_unstable();
        assert_eq!(pending_fields(&built), expected);
        let shadows = &built.world.look.as_ref().unwrap().soft_shadows;
        assert_eq!(shadows.sun_angular_diameter_deg, 0.6);
        assert!(!shadows.enabled);
        world["render"]["shadows"]["pcss"] = json!(true);
        let staged = agf_assets::world::load_world_bytes(&serde_json::to_vec(&world)?)?;
        assert!(!soft_shadows_from_desc(staged.render.as_ref().unwrap().shadows.as_ref()).enabled,
            "S05 pcss must not drive the current renderer");
        assert_eq!(built.stats["diagnostics"], json!(built.diagnostics));

        // All-empty optional blocks and old, still-consumed cloud types are silent.
        let mut empty = small_world();
        empty.render = Some(serde_json::from_value(json!({"look": {}, "shadows": {}}))?);
        empty.grounding = Some(serde_json::from_value(json!({"embedded": []}))?);
        empty.clouds = Some(serde_json::from_value(json!({
            "enabled": false, "altitude_m": [800, 1600], "cloud_type": 1.0, "lighting": {}
        }))?);
        assert!(pending_fields(&build_world(empty, None)?).is_empty());
        Ok(())
    }

    #[test]
    fn s01_default_showcase_worlds_have_no_contract_only_diagnostics() -> Result<()> {
        let dir = agf_assets::tools_root().join("examples/worlds");
        for world in ["rivervale.world.json", "castle-dragon.world.json"] {
            let built = build_world_file(&dir.join(world), None)?;
            let pending = pending_fields(&built);
            assert!(pending.is_empty(), "{world}: {pending:?}");
        }
        Ok(())
    }

    #[test]
    fn river_surface_keeps_local_indices_and_flow_encoding() {
        for (directional_cues, encoded) in [(false, 1.5), (true, 3.5)] {
            let v = agf_wb_river::RiverSurfaceVertex {
                pos: [3.0, 4.0, 5.0], depth: 2.0, shore_dist: -0.1,
                flow: [1.2, 0.1], directional_cues, rapid: 0.5,
            };
            let river = render_river_surface(RiverSurfaceMesh {
                vertices: vec![v; 3], indices: vec![2, 0, 1],
            });
            assert_eq!(river.indices, [2, 0, 1]);
            assert_eq!(river.vertices, [RiverWaterVertex {
                pos: v.pos, depth: v.depth, shore_dist: v.shore_dist,
                flow: v.flow, river: encoded,
            }; 3]);
        }
    }

    #[test]
    fn river_builds_one_ground_and_water_profile_for_the_world() -> Result<()> {
        let mut d = small_world();
        d.terrain.far_ring = None;
        d.terrain.noise.clear();
        d.terrain.river = Some(agf_assets::world::RiverDesc {
            centerline_m: vec![[-40.0, 0.0], [40.0, 0.0]],
            level_m: 12.0,
            half_width_m: 8.0,
            depth_m: 2.0,
            bank_width_m: 8.0,
            flow_mps: 1.5,
            flow_cues: false,
            bank_vegetation: None,
            stones: None,
            rapids: vec![],
        });
        let b = build_world_with(d, None, BuildOptions { massing: Some(true), ..BuildOptions::default() })?;
        assert_eq!(b.terrain(0.0, 0.0), 10.0);
        assert_eq!(b.ground(0.0, 0.0), 12.0);
        assert_eq!(b.ground(0.0, 32.0), 20.0);
        assert_eq!(b.water_level, 8.0, "the legacy sea level must not change");
        let o = &b.world.outdoor;
        let hf = o.heightfield.as_ref().unwrap();
        let mid = hf.resolution as usize / 2;
        let wetness = hf.river_wetness.as_ref().unwrap();
        assert_eq!(wetness.mask[mid * hf.resolution as usize + mid], 255);
        assert_eq!(wetness.level_m, 12.0);
        let river = o.river_water.as_ref().expect("enabled river ribbon");
        assert!(!river.indices.is_empty());
        assert!(
            river.indices.iter().all(|&i| river.vertices[i as usize].pos[1] == wetness.level_m),
            "terrain wetness and river vertices must share the same water plane"
        );
        assert!(river.vertices.iter().all(|v| v.river == 1.0));
        Ok(())
    }

    #[test]
    fn river_corridor_reaches_world_forest_exclusions() -> Result<()> {
        let mut d = small_world();
        d.terrain.size_m = 128.0;
        d.terrain.resolution = 129;
        d.terrain.far_ring = None;
        d.terrain.noise.clear();
        d.terrain.water_level_m = 0.0;
        d.cameras.clear();
        d.trees = Some(serde_json::from_value(json!({
            "variants": 1, "lod": {"distances_m": [15, 30, 45], "impostor": {"frames": 4, "frame_px": 32}}
        }))?);
        d.forest = Some(serde_json::from_value(json!({
            "biomes": [{"id": "pines", "species": {"pine": 1}, "spacing_m": 7}],
            "coverage": {"threshold": 0.1, "clearing_frequency_per_km": 0},
            "tiers": {"tile_m": 32, "near_m": 40, "impostor_m": 90, "fade_m": 30},
            "canopy": {"tile_m": 16, "texel_m": 0.5}
        }))?);
        let options = BuildOptions { massing: Some(true), ..BuildOptions::default() };
        let off = build_world_with(d.clone(), None, options)?;
        d.terrain.river = Some(agf_assets::world::RiverDesc {
            centerline_m: vec![[-24.0, 0.0], [24.0, 0.0]],
            level_m: 12.0, half_width_m: 4.0, depth_m: 2.0, bank_width_m: 3.0,
            flow_mps: 1.5, flow_cues: false, bank_vegetation: None, stones: None, rapids: vec![],
        });
        let on = build_world_with(d, None, options)?;
        let density = |w: &WorldBundle| w.world.forest.as_ref().unwrap().near_mask.sample(0.0, 0.0).unwrap()[0];
        assert!(on.terrain(0.0, 0.0) > on.water_level + 0.3, "legacy water alone would not exclude trees");
        assert!(density(&off) > 0.0, "control point must support forest");
        assert_eq!(density(&on), 0.0, "river clear rects must reach the forest mask");
        Ok(())
    }

    #[test]
    fn bedrock_role_preserves_the_terrain_blend_rule() {
        let mut desc = small_world();
        desc.layers[0].rules.slope_noise_deg = Some(9.);
        desc.layers[0].rules.edge_softness = Some(0.4);
        let mut legacy_diagnostics = Vec::new();
        let legacy = surface_rule(&desc.layers, None, 8., None, &mut legacy_diagnostics);
        desc.layers[0].role = "terrain:bedrock".to_owned();
        let mut bedrock_diagnostics = Vec::new();
        let bedrock = surface_rule(&desc.layers, None, 8., None, &mut bedrock_diagnostics);
        assert_eq!(bedrock, legacy);
        assert_eq!(bedrock_diagnostics, legacy_diagnostics);
        assert!(bedrock.height_blend);
    }

    #[test]
    fn sun_shafts_world_edit_is_not_a_noop() {
        use crate::world_hot::{classify_world_diff, RebuildTier};
        let base = small_world();
        let mut candidate = base.clone();
        candidate.atmosphere.as_mut().unwrap().scattering = Some(
            serde_json::from_value(json!({"sun_shafts": {"enabled": true}})).unwrap(),
        );
        let diff = classify_world_diff(&base, &candidate);
        assert_eq!(diff.tier, RebuildTier::TerrainCached);
        assert_eq!(diff.changed_fields, ["atmosphere"]);
        let world_space = candidate.clone();
        // Pure numeric medium edits stay UniformOnly.
        {
            let shafts = candidate
                .atmosphere.as_mut().unwrap()
                .scattering.as_mut().unwrap()
                .sun_shafts.as_mut().unwrap();
            shafts.absorption = Some(0.25);
            shafts.scattering = Some(0.35);
            shafts.density_factor = Some(0.01);
            shafts.volume_min = Some([-30.0, 0.0, 90.0]);
            shafts.volume_max = Some([10.0, 40.0, 145.0]);
        }
        let diff = classify_world_diff(&world_space, &candidate);
        assert_eq!(diff.tier, RebuildTier::UniformOnly);
        assert_eq!(diff.changed_fields, ["atmosphere"]);
        // Omitted diagnostics keep their renderer default even with the effect enabled.
        let numeric = candidate.clone();
        let scatter = numeric.atmosphere.as_ref().unwrap().scattering.as_ref().unwrap();
        let built = scattering_from_desc(scatter).sun_shafts;
        assert!(built.enabled);
        assert_eq!(built.debug_view, agf_render::VolumetricDebugView::None);

        // Explicit diagnostics alone escalate to TerrainCached.
        {
            let shafts = candidate
                .atmosphere.as_mut().unwrap()
                .scattering.as_mut().unwrap()
                .sun_shafts.as_mut().unwrap();
            shafts.debug_view = Some(agf_assets::world::SunShaftDebugView::Visibility);
        }
        let diff = classify_world_diff(&numeric, &candidate);
        assert_eq!(diff.tier, RebuildTier::TerrainCached);
        assert_eq!(diff.changed_fields, ["atmosphere"]);
        let scatter = candidate.atmosphere.as_ref().unwrap().scattering.as_ref().unwrap();
        let built = scattering_from_desc(scatter).sun_shafts;
        assert!(!built.screen_space);
        assert_eq!(built.absorption, Some(0.25));
        assert_eq!(built.scattering, Some(0.35));
        assert_eq!(built.volume_bounds, Some([[-30.0, 0.0, 90.0], [10.0, 40.0, 145.0]]));
        assert_eq!(built.debug_view, agf_render::VolumetricDebugView::Visibility);
        // Method alone is still structural.
        let diagnostics = candidate.clone();
        candidate
            .atmosphere.as_mut().unwrap()
            .scattering.as_mut().unwrap()
            .sun_shafts.as_mut().unwrap()
            .method = Some(agf_assets::world::SunShaftMethod::ScreenSpace);
        let diff = classify_world_diff(&diagnostics, &candidate);
        assert_eq!(diff.tier, RebuildTier::TerrainCached);
        let scatter = candidate.atmosphere.unwrap().scattering.unwrap();
        assert!(scattering_from_desc(&scatter).sun_shafts.screen_space);
    }

    #[test]
    fn valley_fog_reaches_cold_world_and_survives_time_of_day() -> Result<()> {
        let base = small_world();
        let mut candidate = base.clone();
        let a = candidate.atmosphere.as_mut().unwrap();
        a.scattering = Some(serde_json::from_value(json!({"enabled": true}))?);
        let no_valley = candidate.clone();
        candidate.atmosphere.as_mut().unwrap().valley_fog = Some(serde_json::from_value(json!({
            "enabled": true, "base_height_m": 14.0, "start_m": 180.0
        }))?);

        use crate::world_hot::{classify_world_diff, RebuildTier};
        let diff = classify_world_diff(&no_valley, &candidate);
        assert_ne!(diff.tier, RebuildTier::None);
        assert_eq!(diff.changed_fields, ["atmosphere"]);
        assert_eq!(valley_fog_from_world(&base), agf_render::ValleyFog::default());

        let expected = agf_render::ValleyFog {
            enabled: true,
            base_height_m: 14.0,
            start_m: 180.0,
            ..Default::default()
        };
        let mut world = build_world(candidate, None)?.world;
        for tod in [TimeOfDay::GoldenHour, TimeOfDay::Daylight] {
            world.set_time_of_day(tod);
            let atm = world.lighting_ext.atmosphere;
            assert_eq!(atm.valley_fog, expected);
            assert!(atm.scattering.enabled);
        }
        Ok(())
    }

    #[test]
    fn builds_generic_world_with_far_ring_snow_water_and_aerial() -> Result<()> {
        let b = build_world(small_world(), None)?;
        let hf = b.world.outdoor.heightfield.as_ref().expect("heightfield");
        let ring = hf.far_ring.as_ref().expect("far ring");
        assert!(ring.heights.iter().cloned().fold(f32::MIN, f32::max) > 900.0, "mountains rise");
        assert!(hf.mesh_hole.is_none());
        let snow = hf.surface.snow.expect("snow rule from the layer list");
        assert_eq!(snow.height_m, 900.0);
        assert!(hf.surface.rock_normal_y[1] < 0.83);
        assert!(b.diagnostics.iter().any(|d| d.contains("terrain:gravel")));
        assert!(b.stats["terrain_assembly_ms"].as_f64().unwrap() >= 0.0);
        assert!(b.stats["far_ring"].get("generate_ms").is_none());
        assert!(b.stats["far_ring"]["seam_error_m"].as_f64().unwrap() < 0.01);
        assert_eq!(b.world.time_of_day, TimeOfDay::GoldenHour);
        assert!(b.world.lighting_ext.atmosphere.aerial.enabled);
        assert_eq!(b.world.outdoor.water.level, 8.0);
        // Aerial perspective and water level survive a time-of-day switch.
        let mut w = b.world.clone();
        w.set_time_of_day(TimeOfDay::Daylight);
        assert!(w.lighting_ext.atmosphere.aerial.enabled && w.outdoor.water.level == 8.0);
        let cams = world_cameras(&b);
        assert_eq!(cams[0].time, TimeOfDay::Daylight);
        assert!((cams[0].eye[1] - (b.ground(0.0, 0.0) + 1.7)).abs() < 1e-3);
        Ok(())
    }

    #[test]
    fn far_ring_world_digest_matches_serial_and_parallel() -> Result<()> {
        let mut desc = small_world();
        let mut outdoor_digests = Vec::new();
        for droplets in [0, 1_024] {
            desc.terrain.far_ring.as_mut().unwrap().erosion = Some(agf_assets::world::Erosion {
                droplets,
                ..Default::default()
            });
            let build = |threads| -> Result<serde_json::Value> {
                let bundle = build_world_in_with_ring(
                    desc.clone(),
                    None,
                    Path::new("."),
                    BuildOptions::default(),
                    &crate::world_gen::WorldGenRules::default(),
                    &|terrain, near| terrain_gen::generate_far_ring_with_threads(terrain, near, threads),
                )?;
                assert!(bundle.has_far_ring, "far ring must reach the built world");
                Ok(crate::world_digest::world_digest(&bundle.world))
            };
            let serial = build(1)?;
            let parallel = build(4)?;
            assert_eq!(serial, parallel, "far-ring world digest for {droplets} droplets");
            println!("far_ring_world_digest: droplets={droplets} serial={} parallel={}", serial["all"], parallel["all"]);
            outdoor_digests.push(serial["outdoor"].clone());
        }
        assert_ne!(outdoor_digests[0], outdoor_digests[1], "erosion must affect the fixture");
        Ok(())
    }

    #[test]
    fn worlds_without_forest_are_unchanged() -> Result<()> {
        let b = build_world(small_world(), None)?;
        let hf = b.world.outdoor.heightfield.as_ref().expect("heightfield");
        assert!(hf.canopy.is_none() && b.world.outdoor.forest.is_none() && b.world.forest.is_none());
        assert!(b.stats.get("forest").is_none());
        assert!(serde_json::to_value(&b.desc)?.get("forest").is_none());
        Ok(())
    }

    #[test]
    fn forest_tiers_share_one_mask_and_respect_exclusions() -> Result<()> {
        let mut d = small_world();
        d.trees = Some(serde_json::from_value(json!({"variants": 1, "lod": {"distances_m": [15, 30, 45], "impostor": {"frames": 4, "frame_px": 32}}}))?);
        d.roads = serde_json::from_value(json!([{"id": "r", "points": [[-300, 10], [300, 30]], "width_m": 6}]))?;
        d.forest = Some(serde_json::from_value(json!({
            "biomes": [{"id": "pines", "species": {"pine": 1}, "spacing_m": 7, "height_m": [8, 400]}],
            "coverage": {"threshold": 0.3, "clearing_frequency_per_km": 0},
            "tiers": {"tile_m": 32, "near_m": 40, "impostor_m": 200, "fade_m": 60},
            "canopy": {"tile_m": 16, "texel_m": 0.25}
        }))?);
        let mut b = build_world(d.clone(), None)?;
        let f = Arc::clone(b.world.forest.as_ref().expect("forest"));
        let hf = b.world.outdoor.heightfield.as_ref().expect("heightfield");
        let canopy = hf.canopy.as_ref().expect("terrain canopy");
        // The far tier reads exactly the mask the trees are placed from.
        assert_eq!(canopy.near_mask.as_slice(), f.near_mask.texels.as_slice());
        assert_eq!(canopy.far_mask.as_ref().unwrap().as_slice(), f.far_mask.as_ref().unwrap().texels.as_slice());
        assert_eq!(canopy.fade_m, [140.0, 200.0]);
        assert!(Arc::ptr_eq(b.world.outdoor.forest.as_ref().unwrap(), &f.layer));
        assert!(b.stats["forest"]["mask"]["near_mean_density"].as_f64().unwrap() > 0.1, "{}", b.stats["forest"]);
        let eye = glam::Vec3::new(0.0, b.ground(0.0, 0.0) + 25.0, 0.0);
        b.world.update_lod(eye);
        assert!(b.world.forest_shapes > 0, "near tier draws full trees");
        let imp = f.layer.instance_count();
        assert!(imp > b.world.forest_shapes, "impostor tier holds more trees ({imp})");
        // Every tree of every streamed tile: on forest ground, off the road and the water.
        let road = Polyline { points: vec![[-300.0, 10.0], [300.0, 30.0]], half_width: 3.0 };
        for kz in -6..6 {
            for kx in -6..6 {
                for t in f.tile_trees([kx, kz]) {
                    let [x, y, z] = t.pos;
                    assert!(f.near_mask.sample(x, z).unwrap()[0] > 0.0);
                    assert!(y >= 8.3, "tree under water");
                    assert!(agf_assets::forest::road_distance(std::slice::from_ref(&road), [x, z]) >= 5.0, "tree on the road band");
                }
            }
        }
        // Deterministic: a rebuilt world places the same trees.
        let b2 = build_world(d, None)?;
        let f2 = b2.world.forest.as_ref().unwrap();
        assert_eq!(f.tile_trees([1, -2]), f2.tile_trees([1, -2]));
        // Hiding the trees empties both tree tiers (coverage gate baseline).
        f.set_trees_visible(false);
        b.world.scatter_eye_reset();
        b.world.update_lod(eye);
        assert_eq!((b.world.forest_shapes, f.layer.instance_count()), (0, 0));
        Ok(())
    }

    /// Prints the forest report and a coarse map of the near-field mask (tuning aid).
    #[test]
    #[ignore]
    fn print_forest_mask() -> Result<()> {
        let path = std::env::var("AGF_FOREST_WORLD").unwrap_or_else(|_| "examples/worlds/rivervale.world.json".into());
        let b = build_world_file(&agf_assets::tools_root().join(path), None)?;
        let f = b.world.forest.as_ref().expect("forest");
        println!("{}", serde_json::to_string_pretty(&b.stats["forest"]["density_rings"])?);
        for (x, z) in [(0.0, 200.0), (200.0, 0.0), (-200.0, -150.0), (150.0, -250.0), (-250.0, 250.0), (400.0, 400.0)] {
            println!("{}", f.debug_point(x, z));
        }
        let m = &f.near_mask;
        let n = m.resolution as usize;
        let ramp = [' ', '.', ':', '-', '=', '+', '*', '#', '%', '@'];
        for row in (0..n).step_by(n / 48) {
            let line: String = (0..n).step_by(n / 96).map(|c| ramp[(m.texels[row * n + c][0] as usize * 9 / 255).min(9)]).collect();
            println!("{line}");
        }
        Ok(())
    }

    #[test]
    fn rivervale_world_file_declares_the_village_patch_and_far_ring() -> Result<()> {
        let d = agf_assets::world::load_world(agf_assets::tools_root().join("examples/worlds/rivervale.world.json"))?;
        assert_eq!(d.patches[0].source, "builtin:rivervale-village");
        let p = builtin_patch(&d.patches[0].source)?;
        assert_eq!(d.patches[0].rect_m.map(|v| v as f32), p.kind.mesh_rect());
        let ring = d.terrain.far_ring.as_ref().unwrap();
        // Ring texels land on the near field's edge (exact seam).
        let cells = (ring.resolution - 1) as f64 * d.terrain.size_m / ring.size_m;
        assert_eq!(cells, cells.round());
        assert!(d.cameras.iter().filter(|c| c.hero).count() == 3);
        assert!(builtin_patch("builtin:nope").is_err());
        Ok(())
    }

    #[test]
    fn scatter_rules_build_instances_with_lod_and_cull() -> Result<()> {
        let mut d = small_world();
        let rules = json!([
            {"id": "pines", "source": {"generator": "tree", "params": {"species": "pine"}}, "density_per_ha": 40,
             "region_m": [-120, -120, 120, 120], "constraints": {"min_distance_m": 4}, "scale": [0.8, 1.2], "lod_distances_m": [30, 60, 90]},
            {"id": "rocks", "source": {"asset": "rock-boulder-01"}, "density_per_ha": 20, "region_m": [-120, -120, 120, 120], "tilt_to_slope": true},
            {"id": "ghost", "source": {"generator": "tree", "params": {"species": "palm"}}, "density_per_ha": 1}
        ]);
        d.scatter = serde_json::from_value(rules)?;
        let b = build_world(d, None)?;
        let s = &b.stats["scatter"]["rules"];
        let pines = s["pines"]["instances"].as_u64().unwrap();
        assert!(pines > 20 && s["rocks"]["instances"].as_u64().unwrap() > 5, "{s}");
        assert!(b.diagnostics.iter().any(|x| x.contains("scatter `ghost`")));
        let layer = b.world.scatter.as_ref().expect("scatter layer");
        // Initial shapes: every instance (coarsest LOD); a camera culls far trees and keeps
        // equal meshes adjacent.
        assert_eq!(b.world.scene.shapes.len() - b.world.scatter_start, layer.items.len());
        let mut w = b.world.clone();
        w.update_lod(glam::Vec3::new(0.0, b.ground(0.0, 0.0) + 2.0, 0.0));
        let tail = &w.scene.shapes[w.scatter_start..];
        assert!(tail.len() < layer.items.len(), "far pines are culled");
        let ptrs: Vec<usize> = tail.iter().map(|s| Arc::as_ptr(s.placement.mesh.as_ref().unwrap()) as usize).collect();
        // Grouped: each mesh occupies one contiguous run (order is by group rank, not address).
        let mut seen = std::collections::HashSet::new();
        assert!(ptrs.iter().enumerate().all(|(i, p)| (i > 0 && ptrs[i - 1] == *p) || seen.insert(*p)), "instances grouped by mesh");
        Ok(())
    }

    #[test]
    fn rivervale_exports_building_anchors_for_wall_props() -> Result<()> {
        let b = build_world_file(&agf_assets::tools_root().join("examples/worlds/rivervale.world.json"), None)?;
        // Six village houses (3 Tudor + 3 lakeside cottages; `cliffside-castle-keep` was never a
        // village house anchor and is now replaced by the `rivervale-castle` compound) plus the
        // compound's pieces.
        let (compound, village): (Vec<_>, Vec<_>) = b.world.anchors.buildings.iter().partition(|a| a.id.starts_with("rivervale-castle/") || a.id.starts_with("rivervale-far-castle/"));
        assert_eq!(village.len(), 6, "{:?}", village.iter().map(|a| &a.id).collect::<Vec<_>>());
        assert!(compound.len() > 30, "compound pieces {}", compound.len());
        assert!(!b.world.anchors.buildings.iter().any(|a| a.id == "cliffside-castle-keep"));
        for a in &village {
            assert!(a.half[0] > 1.5 && a.half[1] > 1.5 && a.half[0] < 6.0 && a.half[1] < 6.0, "{a:?}");
        }
        let s = &b.stats["scatter"]["rules"];
        for id in ["door-clutter", "wall-clutter", "eave-cloth", "lane-fences"] {
            assert!(s[id]["instances"].as_u64().unwrap() > 0, "{id}: {s}");
        }
        assert!(b.diagnostics.iter().all(|d| !d.contains("style ignored")), "{:?}", b.diagnostics);
        assert_eq!(b.world.outdoor.water.reflection_strength, 0.92);
        // Kit windows follow the time of day: lit interiors and light pools at golden hour,
        // dark in bright day (gate from kit data).
        let glows: Vec<_> = b.world.building_lods.iter().filter_map(|l| l.glow.clone()).collect();
        assert!(!glows.is_empty(), "kit buildings with lit windows");
        let lit_meshes = |w: &RivervaleWorld| glows.iter().filter(|(i, g)| Arc::ptr_eq(w.scene.shapes[*i].placement.mesh.as_ref().unwrap(), &g.lit)).count();
        let mut w = b.world.clone();
        w.set_time_of_day(TimeOfDay::GoldenHour);
        let golden_lights = w.all_lights.len();
        assert_eq!(lit_meshes(&w), glows.len());
        w.set_time_of_day(TimeOfDay::Daylight);
        assert_eq!(lit_meshes(&w), 0);
        assert!(w.all_lights.len() < golden_lights, "spill lights only while lit");
        Ok(())
    }

    #[test]
    fn camera_hours_bucket_into_presets() {
        assert_eq!(time_for_hours(6.0), TimeOfDay::MistyDawn);
        assert_eq!(time_for_hours(12.0), TimeOfDay::Daylight);
        assert_eq!(time_for_hours(17.5), TimeOfDay::GoldenHour);
    }

    #[test]
    fn massing_mode_overrides_materials_to_flat_grey_and_skips_texel_and_material_lints() -> Result<()> {
        // 1. Data-driven render.massing in world JSON overrides all materials to one flat grey.
        let mut d = small_world();
        d.render = Some(agf_assets::world::RenderDesc {
            massing: Some(agf_assets::world::MassingDesc {
                enabled: true,
                grey: 0.45,
                roughness: 0.9,
            }),
            ..Default::default()
        });
        let b = build_world(d, None)?;
        assert_eq!(b.stats["mode"], "massing");
        assert_eq!(b.stats["massing"]["material_lints"], "not_run");
        assert_eq!(b.stats["massing"]["texel_lints"], "not_run");
        assert_eq!(b.stats["surface"]["status"], "not_run");
        assert!(b.world.outdoor.grass.is_empty());
        let tl = b.world.outdoor.terrain_layers.as_ref().expect("flat grey terrain layers");
        let expected_srgb = (0.45f32.powf(1.0 / 2.2) * 255.0).round() as u8;
        assert_eq!(tl.albedo.len(), agf_render::TERRAIN_LAYER_COUNT);
        for img in &tl.albedo {
            assert!(img.rgba.chunks_exact(4).all(|px| px == [expected_srgb, expected_srgb, expected_srgb, 255]));
        }

        // 2. Rivervale v5 base world (which keeps `cliffside-castle-keep` with kit `castle`) builds
        // cleanly in massing mode via CLI BuildOptions without running texel/material lints, and
        // every mesh material is flattened to the exact same grey.
        let v5_path = agf_assets::tools_root().join("examples/worlds/rivervale-arch-v5-base.world.json");
        let grey = 0.42f32;
        let rough = 0.88f32;
        let g_u8 = (grey.powf(1.0 / 2.2) * 255.0).round() as u8;
        let bv5 = build_world_file_with(
            &v5_path,
            None,
            BuildOptions {
                massing: Some(true),
                massing_grey: Some(grey),
                massing_roughness: Some(rough),
            },
        )?;
        assert_eq!(bv5.stats["mode"], "massing");
        assert!(bv5.desc.buildings.iter().any(|b| b.id == "cliffside-castle-keep"));
        assert!(bv5.stats["material_families"].as_array().unwrap().is_empty());
        assert!(bv5.world.outdoor.grass.is_empty());
        assert!(bv5.world.lighting_ext.lights.is_empty());
        for s in bv5.world.scene.shapes.iter() {
            assert_eq!([s.color[0], s.color[1], s.color[2]], [1.0, 1.0, 1.0]);
            if let Some(m) = &s.placement.mesh {
                for p in &m.parts {
                    let mat = &p.material;
                    assert_eq!(mat.metallic, 0.0);
                    assert!((mat.roughness - rough).abs() < 1e-6);
                    assert_eq!(mat.emissive, [0.0; 3]);
                    if mat.cutoff < 0.0 && !mat.blend && mat.impostor == 0 {
                        assert!(mat.texture.is_none());
                        assert!(mat.maps.iter().all(|x| x.is_none()));
                        assert!((mat.base[0] - grey).abs() < 1e-6 && (mat.base[1] - grey).abs() < 1e-6 && (mat.base[2] - grey).abs() < 1e-6);
                    } else if let Some(tex) = &mat.texture {
                        assert!(tex.rgba.chunks_exact(4).all(|px| px[0] == g_u8 && px[1] == g_u8 && px[2] == g_u8));
                    }
                }
            }
        }
        if let Some(forest) = &bv5.world.forest {
            for img in &forest.canopy.albedo {
                assert!(img.rgba.chunks_exact(4).all(|px| px[0] == g_u8 && px[1] == g_u8 && px[2] == g_u8));
            }
            for m in &forest.layer.meshes {
                for p in &m.parts {
                    if let Some(tex) = &p.material.texture {
                        assert!(tex.rgba.chunks_exact(4).all(|px| px[0] == g_u8 && px[1] == g_u8 && px[2] == g_u8));
                    }
                }
            }
        }
        Ok(())
    }

    #[test]
    fn world_look_sun_overrides_follow_their_preset() {
        let mut look = WorldLook {
            water_level: 0.0,
            aerial: None,
            water: None,
            sun_elevation_deg: Some(37.0),
            sun_azimuth_deg: Some(80.0),
            ground_color: None,
            zenith_color: None,
            horizon_color: None,
            sun_disc_deg: Some(0.5),
            sun_color: Some([1.0, 0.9, 0.8]),
            sun_illuminance_lux: Some(48_000.0),
            scattering: None,
            valley_fog: agf_render::ValleyFog::default(),
            realism: None,
            sky_hdri: None,
            agx_look: None,
            sun_preset: Some(TimeOfDay::Daylight),
            soft_shadows: agf_render::SoftShadows::default(),
            shadow_desc: None,
        };
        let mut env = agf_render::Environment { azimuth: 0.0, elevation: -0.26, illuminance: 22_000.0, ambient: 40.0, shadows: true };
        look.apply_environment(TimeOfDay::GoldenHour, &mut env);
        assert!((env.elevation - -0.26).abs() < 1e-6, "golden hour keeps its low sun");
        assert!((env.illuminance - 22_000.0).abs() < 1e-3);
        look.apply_environment(TimeOfDay::Daylight, &mut env);
        assert!(((-env.elevation).to_degrees() - 37.0).abs() < 1e-4);
        assert!((env.illuminance - 48_000.0).abs() < 1e-3);
        // Per-camera light_rig clears sun_preset so it overrides any time of day.
        look.sun_preset = None;
        look.sun_elevation_deg = Some(4.0);
        look.apply_environment(TimeOfDay::GoldenHour, &mut env);
        assert!(((-env.elevation).to_degrees() - 4.0).abs() < 1e-4);
    }

    #[test]
    fn atmosphere_realism_overrides_apply_and_default_off() {
        let sky = OutdoorSky::default();
        let mut water = OutdoorWater::default();
        let mut atm = Atmosphere {
            realism: agf_render::Realism::all(),
            ..Default::default()
        };
        assert!(!atm.realism.vbao && !atm.realism.ao_multibounce);
        assert!(atm.realism.contact_shadows);
        let look = WorldLook {
            water_level: 0.0,
            aerial: None,
            water: None,
            sun_elevation_deg: None,
            sun_azimuth_deg: None,
            ground_color: None,
            zenith_color: None,
            horizon_color: None,
            sun_disc_deg: None,
            sun_color: None,
            sun_illuminance_lux: None,
            scattering: None,
            valley_fog: agf_render::ValleyFog::default(),
            realism: Some(agf_assets::world::RealismDesc {
                vbao: Some(true),
                vbao_thickness_m: Some(0.3),
                ao_multibounce: Some(true),
                ..Default::default()
            }),
            sky_hdri: None,
            agx_look: None,
            sun_preset: None,
            soft_shadows: agf_render::SoftShadows::default(),
            shadow_desc: Some(agf_assets::world::ShadowDesc {
                contact_shadows: Some(false),
                contact_length_m: Some(0.42),
                ..Default::default()
            }),
        };
        look.apply(TimeOfDay::Daylight, &sky, &mut water, &mut atm);
        assert!(atm.realism.gtao);
        assert!(atm.realism.vbao);
        assert!((atm.realism.vbao_thickness_m - 0.3).abs() < 1e-6);
        assert!(atm.realism.ao_multibounce);
        assert!(!atm.realism.contact_shadows);
        assert!((atm.realism.contact_length_m - 0.42).abs() < 1e-6);
    }

    #[test]
    fn compound_placed_modules_respects_skip_parts_and_whole_model() -> Result<()> {
        let plan_path = agf_assets::tools_root().join("examples/compounds/rivervale-castle.plan.json");
        let plan = agf_assets::compound::load_plan(&plan_path)?;
        let declared: std::collections::BTreeMap<String, String> = [
            ("keep", "m_keep"),
            ("great_hall", "m_hall"),
            ("gatehouse", "m_gatehouse"),
            ("round_tower", "m_round"),
            ("square_tower", "m_square"),
            ("timber_gate", "m_tgate"),
            ("palisade_segment", "m_pseg"),
            ("palisade_gate_post", "m_ppost"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();

        let all = compound_placed_modules(&plan, &[], &declared, false);
        assert_eq!(all.len(), 8, "all declared modules placed when nothing is skipped: {all:?}");

        let skip_showcase: Vec<String> = ["curtain", "towers", "buildings", "palisade", "road_fence"]
            .into_iter()
            .map(String::from)
            .collect();
        let showcase_only = compound_placed_modules(&plan, &skip_showcase, &declared, false);
        assert_eq!(
            showcase_only.into_iter().collect::<Vec<_>>(),
            vec!["timber_gate".to_owned()],
            "showcase-v6 skip_parts should only require timber_gate"
        );

        let whole_only = compound_placed_modules(&plan, &[], &declared, true);
        assert!(whole_only.is_empty(), "whole_model replaces all compound modules");

        let mut without_seg = declared.clone();
        without_seg.remove("palisade_segment");
        let no_post = compound_placed_modules(&plan, &[], &without_seg, false);
        assert!(
            !no_post.contains("palisade_gate_post"),
            "palisade_gate_post is unused without palisade_segment"
        );
        Ok(())
    }

    #[test]
    fn family_harmonises_module_matches_anchor_and_members() -> Result<()> {
        let fd_with_target: agf_assets::world::FamilyDesc = serde_json::from_value(json!({
            "anchor": "keep",
            "members": ["round_tower"],
            "target_srgb": [0.66, 0.61, 0.52]
        }))?;
        assert!(family_harmonises_module("keep", &fd_with_target));
        assert!(family_harmonises_module("round_tower", &fd_with_target));
        assert!(!family_harmonises_module("timber_gate", &fd_with_target));

        let fd_no_target: agf_assets::world::FamilyDesc = serde_json::from_value(json!({
            "anchor": "keep",
            "members": []
        }))?;
        assert!(!family_harmonises_module("keep", &fd_no_target));
        assert!(family_harmonises_module("any_other", &fd_no_target));
        Ok(())
    }

    #[test]
    fn assembly_compounds_skips_unplaced_modules_and_preserves_kit_tint() -> Result<()> {
        use sha2::{Digest, Sha256};
        let tmp = tempfile::tempdir()?;
        let lib_dir = tmp.path().join("lib");
        let gate_dir = lib_dir.join("gate_mod");
        std::fs::create_dir_all(&gate_dir)?;
        let mut gltf: Value = serde_json::from_slice(include_bytes!("../../../examples/ground/scale-figure-1p8m.gltf"))?;
        let uv_zero_b64 = "A".repeat(256); // 192 zero bytes = 24 * VEC2 f32
        gltf["buffers"].as_array_mut().unwrap().push(json!({
            "uri": format!("data:application/octet-stream;base64,{uv_zero_b64}"),
            "byteLength": 192
        }));
        gltf["bufferViews"].as_array_mut().unwrap().push(json!({
            "buffer": 1, "byteOffset": 0, "byteLength": 192, "target": 34962
        }));
        gltf["accessors"].as_array_mut().unwrap().push(json!({
            "bufferView": 3, "componentType": 5126, "count": 24, "type": "VEC2"
        }));
        gltf["meshes"][0]["primitives"][0]["attributes"]["TEXCOORD_0"] = json!(3);
        gltf["images"] = json!([{"uri": "albedo.png"}]);
        gltf["textures"] = json!([{"source": 0}]);
        gltf["materials"][0]["pbrMetallicRoughness"]["baseColorTexture"] = json!({"index": 0});
        let gltf_bytes = serde_json::to_vec(&gltf)?;
        std::fs::write(gate_dir.join("model.gltf"), &gltf_bytes)?;

        let mut albedo = image::RgbaImage::new(8, 8);
        for px in albedo.pixels_mut() {
            *px = image::Rgba([180, 140, 100, 255]);
        }
        let mut albedo_bytes = Vec::new();
        albedo.write_to(&mut std::io::Cursor::new(&mut albedo_bytes), image::ImageFormat::Png)?;
        std::fs::write(gate_dir.join("albedo.png"), &albedo_bytes)?;

        let mut mask = image::RgbaImage::new(8, 8);
        for px in mask.pixels_mut() {
            *px = image::Rgba([1, 0, 0, 255]);
        }
        let mut mask_bytes = Vec::new();
        mask.write_to(&mut std::io::Cursor::new(&mut mask_bytes), image::ImageFormat::Png)?;
        std::fs::write(gate_dir.join("mask.png"), &mask_bytes)?;

        let sha = |b: &[u8]| format!("{:x}", Sha256::digest(b));
        // Unplaced modules (`keep_mod`, `tower_mod`) are declared in the manifest without on-disk
        // glTF/mask files so any accidental load or family_mask call would emit a failure diagnostic.
        let manifest = json!({
            "schema": "rge-model-library/0.1",
            "models": {
                "gate_mod": {
                    "source": "fixture",
                    "source_url": "https://example.invalid/gate",
                    "license": "CC0-1.0",
                    "author": "fixture",
                    "gltf": "model.gltf",
                    "files": {
                        "model.gltf": {"bytes": gltf_bytes.len(), "sha256": sha(&gltf_bytes)},
                        "albedo.png": {"bytes": albedo_bytes.len(), "sha256": sha(&albedo_bytes)},
                        "mask.png": {"bytes": mask_bytes.len(), "sha256": sha(&mask_bytes)}
                    },
                    "material_families": {
                        "mask": "mask.png",
                        "families": [{"index": 1, "name": "castle_timber"}]
                    }
                },
                "keep_mod": {
                    "source": "fixture",
                    "source_url": "https://example.invalid/keep",
                    "license": "CC0-1.0",
                    "author": "fixture",
                    "gltf": "missing.gltf",
                    "files": {
                        "missing.gltf": {"bytes": 1, "sha256": "0000000000000000000000000000000000000000000000000000000000000000"}
                    }
                },
                "tower_mod": {
                    "source": "fixture",
                    "source_url": "https://example.invalid/tower",
                    "license": "CC0-1.0",
                    "author": "fixture",
                    "gltf": "missing.gltf",
                    "files": {
                        "missing.gltf": {"bytes": 1, "sha256": "0000000000000000000000000000000000000000000000000000000000000000"}
                    }
                }
            }
        });
        std::fs::write(lib_dir.join("manifest.json"), serde_json::to_vec(&manifest)?)?;

        let plan_src = agf_assets::tools_root().join("examples/compounds/rivervale-castle.plan.json");
        let plan_dst = tmp.path().join("castle.plan.json");
        std::fs::copy(&plan_src, &plan_dst)?;

        let world_path = tmp.path().join("skip-test.world.json");
        let world_json = json!({
            "schema": "agf-world/0.1",
            "id": "skip-compound-test",
            "terrain": {
                "size_m": 256,
                "resolution": 65,
                "seed": 7,
                "base_height_m": 10,
                "noise": [],
                "water_level_m": 0
            },
            "layers": [{"id": "meadow", "role": "terrain:grass"}],
            "model_libraries": ["lib"],
            "compounds": [{
                "id": "rivervale-castle",
                "plan": "castle.plan.json",
                "modules": {
                    "keep": "keep_mod",
                    "round_tower": "tower_mod",
                    "timber_gate": "gate_mod"
                },
                "families": {
                    "castle_stone": {
                        "anchor": "keep",
                        "members": ["round_tower"],
                        "strength": 0.95,
                        "max_stretch": 2.0,
                        "kit": true,
                        "target_srgb": [0.66, 0.61, 0.52],
                        "measure": ["castle_stone"],
                        "delight": 0.6,
                        "world_members": ["unused-windmill"]
                    },
                    "castle_timber": {
                        "anchor": "timber_gate",
                        "members": [],
                        "strength": 0.95,
                        "max_stretch": 2.0,
                        "target_srgb": [0.42, 0.34, 0.25],
                        "measure": ["castle_timber"],
                        "delight": 0.5
                    }
                },
                "skip_parts": ["curtain", "towers", "buildings", "palisade", "road_fence"]
            }]
        });
        std::fs::write(&world_path, serde_json::to_vec(&world_json)?)?;

        let built = build_world_file(&world_path, None)?;
        for d in &built.diagnostics {
            assert!(
                !d.contains("keep_mod") && !d.contains("tower_mod") && !d.contains("anchor `keep`"),
                "unplaced module was unexpectedly loaded or measured: {d}"
            );
        }
        let fams = built.stats["material_families"].as_array().unwrap();
        let timber = fams
            .iter()
            .find(|r| r["family"] == "castle_timber")
            .unwrap_or_else(|| panic!("placed timber_gate family must be harmonised; fams={fams:?}; diagnostics={:?}", built.diagnostics));
        let rows = timber["modules"].as_array().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["module"], "timber_gate");
        assert_eq!(rows[0]["masked"], true);
        assert_eq!(rows[0]["delight"], 0.5);
        assert!(
            !fams.iter().any(|r| r["family"] == "castle_stone" && r.get("modules").is_some()),
            "unplaced castle_stone modules must not be harmonised: {fams:?}"
        );
        // `kit_tints` still runs using `castle_stone`'s `target_srgb` without decoding `keep_mod`.
        assert!(
            fams.iter().any(|r| r["family"] == "castle_stone" && r.get("kit_pieces").is_some()),
            "castle_stone kit_tints report must stay active: {fams:?}"
        );
        Ok(())
    }

    #[test]
    fn far_terrain_layers_map_data_driven_rules_and_materials() -> Result<()> {
        // World with explicit terrain:grass, terrain:forest, terrain:rock, terrain:snow + materials.
        let mut d = small_world();
        d.layers = serde_json::from_value(json!([
            {
                "id": "alpine-meadow",
                "role": "terrain:grass",
                "rules": {"height_m": [10, 950], "slope_deg": [0, 28], "blend_m": 120, "slope_blend_deg": 7},
                "material": {"albedo": [0.11, 0.18, 0.06], "normal_strength": 0.35, "detail_scale_m": 80}
            },
            {
                "id": "montane-woods",
                "role": "terrain:forest",
                "rules": {"height_m": [20, 1150], "slope_deg": [0, 36], "blend_m": 150, "noise": {"frequency_per_km": 2.5, "threshold": 0.4, "strength": 0.7}},
                "material": {"albedo": [0.03, 0.07, 0.03], "albedo_secondary": [0.09, 0.12, 0.04], "normal_strength": 0.8}
            },
            {
                "id": "granite-cliff",
                "role": "terrain:rock",
                "rules": {"height_m": [900, 6000], "slope_deg": [32, 90], "blend_m": 200, "slope_blend_deg": 9},
                "material": {"albedo": [0.15, 0.15, 0.16], "roughness": 0.9, "detail_scale_m": 140}
            },
            {
                "id": "summit-snow",
                "role": "terrain:snow",
                "rules": {"height_m": [1100, 6000], "slope_deg": [0, 40], "blend_m": 180},
                "material": {"albedo": [0.80, 0.84, 0.90], "roughness": 0.6}
            }
        ]))?;
        let ring: agf_wb_terrain::FarRing = serde_json::from_value(json!({
            "size_m": 4096, "resolution": 129
        }))?;
        let mut diag = Vec::new();
        let rule = surface_rule(&d.layers, None, d.terrain.water_level_m, Some(&ring), &mut diag);
        assert!(diag.is_empty(), "all four far-terrain roles accepted without diagnostics: {diag:?}");
        let fm = rule.far_material;
        assert!(fm.enabled);
        assert!(fm.grass.enabled && fm.forest.enabled && fm.rock.enabled && fm.snow.enabled);
        assert_eq!(fm.grass.height_m, [10.0, 950.0]);
        assert_eq!(fm.grass.slope_deg, [0.0, 28.0]);
        assert_eq!(fm.grass.detail_scale_m, 80.0);
        assert_eq!(fm.forest.height_m, [20.0, 1150.0]);
        assert_eq!(fm.forest.noise_freq_per_km, 2.5);
        assert_eq!(fm.forest.noise_strength, 0.7);
        assert_eq!(fm.rock.height_m, [900.0, 6000.0]);
        assert_eq!(fm.rock.slope_deg, [32.0, 90.0]);
        assert_eq!(fm.snow.height_m, [1100.0, 6000.0]);
        assert_eq!(fm.snow.albedo, [0.80, 0.84, 0.90]);

        // World without terrain:forest or forest section leaves far forest disabled;
        // world with forest.biomes derives far forest altitude/slope capped against rock cliffs.
        let r_bare = surface_rule(&small_world().layers, None, 8.0, Some(&ring), &mut Vec::new());
        assert!(!r_bare.far_material.enabled, "legacy rings do not enable new shading");
        assert!(!r_bare.far_material.forest.enabled);
        assert!(r_bare.far_material.snow.enabled);

        let rv = agf_assets::world::load_world(agf_assets::tools_root().join("examples/worlds/rivervale.world.json"))?;
        let r_rv = surface_rule(&rv.layers, rv.forest.as_ref(), rv.terrain.water_level_m, Some(&ring), &mut Vec::new());
        assert!(!r_rv.far_material.enabled, "a legacy forest biome is not an opt-in");
        assert!(r_rv.far_material.forest.enabled);
        assert!(r_rv.far_material.forest.slope_deg[1] <= r_rv.far_material.rock.slope_deg[0] + 10.0);
        assert!(r_rv.far_material.rock.height_m[0] < r_rv.far_material.snow.height_m[0]);
        Ok(())
    }
}
