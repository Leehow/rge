//! Complete 160m x 160m Open-World Medieval Valley Showcase ("Rivervale Village / 溪谷村落"):
//! - Winding sapphire river & village lake with shoreline foam & floating water lilies
//! - 192x192 rolling multi-biome PBR heightfield terrain (meadow, cobblestone lane, wet sand, cliff rock, forest floor)
//! - 32,000+ GPU-instanced wind-swaying grass, lakeside reeds, golden hillside barley, and wildflowers
//! - Authentic medieval half-timbered Tudor houses, lakeside thatched cottages, wooden pier & bobbing rowboat,
//!   arched stone river bridge, 2 live-spinning hillside windmills, cliffside stone castle keep with crimson banners,
//!   village well, campfire hearth, wooden carts, 95+ multi-species summer/autumn trees, and 32 mossy shoreline boulders.

use agf_assets::{
    mesh_gen::{self, MeshRecipe},
    village_gen,
};
use agf_core::{
    Mode, Placement, Scene, Shape,
    camera::{Controls, Focus, Pose, Projection},
    mesh::Mesh,
};
use agf_geom::{BuildingAnchor, Obstacle, Polyline};
use agf_wb_kit::building_style::BuildingStyle;
use agf_render::{
    Atmosphere, Environment, GrassInstance, OutdoorScene, OutdoorSky, OutdoorWater, PointLight,
    PostFx, Realism, SceneLightingExt, TerrainVertex, VfxEffect, WaterVertex,
};
use anyhow::{Result, bail};
use glam::{Mat4, Vec3};
use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, OnceLock},
};

// Moved to `agf-wb-ground::rivervale` (WBC slice 2); re-exported so `outdoor_world::` paths stay unchanged.
pub use agf_wb_ground::rivervale::{
    WATER_LEVEL, WORLD_HALF, height_at, normal_at, patch_height, relief_at, river_channel,
    road_weight, village_lanes,
};
use agf_wb_ground::rivervale::{dist_to_segment, fbm, smoothstep};
/// Number of trees scattered over the valley (curated hero trees included).
const TREE_TARGET: usize = 380;
/// Shoreline/cliff/meadow rocks scattered over the valley.
const BOULDER_TARGET: usize = 120;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeOfDay {
    Daylight,
    GoldenHour,
    Night,
    MistyDawn,
}

impl TimeOfDay {
    pub fn parse(s: &str) -> Self {
        match s.to_lowercase().as_str() {
            "golden" | "golden_hour" | "sunset" | "dusk" => Self::GoldenHour,
            "night" | "midnight" | "starlight" | "moonlit" => Self::Night,
            "dawn" | "misty_dawn" | "morning" => Self::MistyDawn,
            _ => Self::Daylight,
        }
    }

    pub fn label_zh(self) -> &'static str {
        match self {
            Self::Daylight => "晴日午后",
            Self::GoldenHour => "暮金黄昏",
            Self::Night => "星夜月明",
            Self::MistyDawn => "晨雾微光",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Daylight => Self::GoldenHour,
            Self::GoldenHour => Self::Night,
            Self::Night => Self::MistyDawn,
            Self::MistyDawn => Self::Daylight,
        }
    }

    /// Canonical representative 24h clock hour for this preset.
    pub fn default_hour(self) -> f32 {
        match self {
            Self::Daylight => 12.0,
            Self::GoldenHour => 17.5,
            Self::Night => 22.5,
            Self::MistyDawn => 6.5,
        }
    }

    /// Classify a 24h clock hour into the closest coarse [`TimeOfDay`] bucket.
    pub fn from_hour(hours: f32) -> Self {
        let h = hours.rem_euclid(24.0);
        if !(5.0..20.5).contains(&h) {
            Self::Night
        } else if (5.0..9.0).contains(&h) {
            Self::MistyDawn
        } else if (16.0..20.5).contains(&h) {
            Self::GoldenHour
        } else {
            Self::Daylight
        }
    }

    /// Format a 24h clock hour as `HH:MM` (wrapped cleanly into `00:00..23:59`).
    pub fn format_clock(hours: f32) -> String {
        let total_min = (hours.rem_euclid(24.0) * 60.0).round() as u32 % (24 * 60);
        format!("{:02}:{:02}", total_min / 60, total_min % 60)
    }
}

/// Complete lighting, sky, water, atmosphere, and celestial evaluation for a 24h clock hour.
#[derive(Clone, Debug)]
pub struct DayCycleEval {
    pub hour: f32,
    pub time_of_day: TimeOfDay,
    pub sun_dir: [f32; 3],
    pub moon_dir: [f32; 3],
    pub sun_altitude_deg: f32,
    pub moon_altitude_deg: f32,
    pub night_factor: f32,
    pub environment: Environment,
    pub sky: OutdoorSky,
    pub water: OutdoorWater,
    pub atmosphere: Atmosphere,
    pub post_fx: PostFx,
    pub lantern_mult: f32,
    pub use_moon_key: bool,
}

#[inline]
fn lerp_f32(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t.clamp(0.0, 1.0)
}

#[inline]
fn lerp_rgb(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn rotate_y_xz(v: Vec3, yaw_rad: f32) -> Vec3 {
    let (s, c) = yaw_rad.sin_cos();
    Vec3::new(v.x * c - v.z * s, v.y, v.x * s + v.z * c)
}

/// Convert a unit world direction pointing toward the active celestial key light into
/// `(Environment::azimuth, Environment::elevation)` (`Environment::sun_dir()` inverse).
fn env_angles_from_dir(dir: Vec3) -> (f32, f32) {
    let d = dir.normalize_or(Vec3::Y);
    let alt = d.y.clamp(-1.0, 1.0).asin();
    let azimuth = (-d.x).atan2(-d.z);
    (azimuth, -alt)
}

/// Smooth continuous 24h solar & lunar ephemeris.
///
/// - Sunrise occurs around `05:36` (`06:00` sits at `+4.0°`), solar noon peaks at `12:00` (`+54°`),
///   golden sunset passes through `17:45` (`+6.8°`) to `18:24` (`0°`), twilight spans `-12°..+8°`,
///   and an opposite-arc Moon rises near dusk (`~19:00`), peaks near midnight (`+31°`), and sets
///   before dawn (`~05:00`).
/// - When the Sun drops below the horizon, the directional key light smoothly cross-fades to cool
///   silver-blue moonlight without popping or ever producing a zero-length light vector.
pub fn eval_time_of_day_hours(
    hour: f32,
    moon_phase: f32,
    star_intensity: f32,
) -> DayCycleEval {
    eval_time_of_day_hours_with_offset(hour, moon_phase, star_intensity, 0.0)
}

/// Continuous 24h ephemeris with an optional azimuth offset (degrees) applied to the Moon arc.
pub fn eval_time_of_day_hours_with_offset(
    hour: f32,
    moon_phase: f32,
    star_intensity: f32,
    moon_azimuth_offset_deg: f32,
) -> DayCycleEval {
    let h = if hour.is_finite() {
        hour.rem_euclid(24.0)
    } else {
        12.0
    };
    let phase = if moon_phase.is_finite() {
        moon_phase.clamp(0.0, 1.0)
    } else {
        0.5
    };
    let stars = if star_intensity.is_finite() {
        star_intensity.clamp(0.0, 4.0)
    } else {
        1.0
    };
    let moon_az_off = if moon_azimuth_offset_deg.is_finite() {
        moon_azimuth_offset_deg.to_radians()
    } else {
        0.0
    };

    // Spherical astronomy for a 42°N temperate alpine valley in late spring:
    // Sun declination +6° gives sunrise ~05:36, noon +54°, sunset ~18:24.
    // Moon follows the opposite hour angle with declination -17° so it rises around dusk,
    // sits prominently above the castle/mountains around 22:30 (+27.4°), and peaks at 00:00 (+31°).
    let lat = 42.0_f32.to_radians();
    let sun_decl = 6.0_f32.to_radians();
    let moon_decl = -22.5_f32.to_radians();
    let ha = (h - 12.0) * (std::f32::consts::TAU / 24.0);
    let scene_yaw = -28.0_f32.to_radians();

    let celestial_dir = |hour_angle: f32, decl: f32, extra_yaw: f32| -> Vec3 {
        let sin_alt = lat.sin() * decl.sin() + lat.cos() * decl.cos() * hour_angle.cos();
        let east = -decl.cos() * hour_angle.sin();
        let south = lat.cos() * decl.sin() - lat.sin() * decl.cos() * hour_angle.cos();
        rotate_y_xz(Vec3::new(east, sin_alt, south), scene_yaw + extra_yaw).normalize()
    };

    let sun_dir = celestial_dir(ha, sun_decl, 0.0);
    let moon_dir = celestial_dir(ha - std::f32::consts::PI, moon_decl, moon_az_off);
    let sun_alt_deg = sun_dir.y.clamp(-1.0, 1.0).asin().to_degrees();
    let moon_alt_deg = moon_dir.y.clamp(-1.0, 1.0).asin().to_degrees();

    // Smooth atmospheric regimes driven by true solar elevation.
    let day_t = smoothstep(-2.0, 18.0, sun_alt_deg);
    let twilight_t =
        smoothstep(-12.0, -1.0, sun_alt_deg) * (1.0 - smoothstep(2.0, 18.0, sun_alt_deg));
    let night_factor = 1.0 - smoothstep(-12.0, 4.0, sun_alt_deg);
    let moon_blend = 1.0 - smoothstep(-6.0, -1.0, sun_alt_deg);
    let use_moon_key = moon_blend >= 0.5;
    let is_evening = h >= 12.0;

    // Lunar phase illumination: 0/1 = new moon, 0.5 = full moon.
    let phase_illum = 0.5 - 0.5 * (phase * std::f32::consts::TAU).cos();
    let moon_above = smoothstep(-4.0, 10.0, moon_alt_deg);
    let lunar_illum = (0.18 + 0.82 * phase_illum.powf(0.75)) * moon_above;

    // Key directional light smoothly hands off from setting Sun to rising Moon with non-zero length
    // and minimum elevation above the horizon so shadow cascades stay stable through twilight.
    let key_sun = Vec3::new(sun_dir.x, sun_dir.y.max(0.08), sun_dir.z).normalize();
    let key_moon = Vec3::new(moon_dir.x, moon_dir.y.max(0.18), moon_dir.z).normalize();
    let key_blended = key_sun * (1.0 - moon_blend) + key_moon * moon_blend;
    let key_dir = if key_blended.length_squared() > 0.02 {
        key_blended.normalize()
    } else {
        Vec3::new(0.0, 1.0, 0.0)
    };
    let (azimuth, elevation) = env_angles_from_dir(key_dir);

    let sun_lux = 26_000.0 * smoothstep(-3.0, 32.0, sun_alt_deg).powf(0.85)
        + 11_000.0 * twilight_t * smoothstep(-3.0, 6.0, sun_alt_deg);
    let moon_lux = 3_600.0 * lunar_illum * moon_blend;
    let illuminance = (sun_lux * (1.0 - moon_blend) + moon_lux).max(180.0);
    let ambient = lerp_f32(
        lerp_f32(58.0, 42.0, twilight_t),
        12.0 + 6.0 * lunar_illum,
        night_factor,
    );

    // Sky palette: cool cerulean noon, rose-gold dawn, amber-crimson dusk, deep starry indigo night.
    let zenith_noon = [0.10, 0.27, 0.62];
    let zenith_twilight = if is_evening {
        [0.10, 0.17, 0.42]
    } else {
        [0.16, 0.24, 0.48]
    };
    let zenith_night = [0.0010, 0.0024, 0.0085];
    let zenith_color = lerp_rgb(
        lerp_rgb(zenith_noon, zenith_twilight, twilight_t),
        zenith_night,
        night_factor,
    );

    let horizon_noon = [0.60, 0.72, 0.86];
    let horizon_twilight = if is_evening {
        [0.94, 0.56, 0.32]
    } else {
        [0.88, 0.66, 0.60]
    };
    let horizon_night = [0.0036, 0.0078, 0.020];
    let horizon_color = lerp_rgb(
        lerp_rgb(horizon_noon, horizon_twilight, twilight_t),
        horizon_night,
        night_factor,
    );

    let sun_col_day = [1.0, 0.94, 0.84];
    let sun_col_twilight = if is_evening {
        [1.0, 0.68, 0.36]
    } else {
        [1.0, 0.80, 0.60]
    };
    let moon_col = [0.54, 0.70, 1.0];
    let solar_color = lerp_rgb(sun_col_day, sun_col_twilight, twilight_t);
    let key_color = lerp_rgb(solar_color, moon_col, moon_blend);

    let sun_intensity = lerp_f32(11.5, 14.5, twilight_t) * (1.0 - smoothstep(-4.0, 2.0, -sun_alt_deg));
    let star_vis = (1.0 - smoothstep(-11.0, 1.5, sun_alt_deg)) * stars;
    let moon_vis = (0.25 + 0.75 * night_factor) * (0.35 + 0.65 * phase_illum) * moon_above;

    let sky = OutdoorSky {
        zenith_color,
        horizon_color,
        sun_color: key_color,
        sun_intensity: sun_intensity.max(0.0),
        cloud_coverage: lerp_f32(lerp_f32(0.50, 0.54, twilight_t), 0.28, night_factor),
        cloud_speed: lerp_f32(0.012, 0.008, night_factor),
        mountain_tint: lerp_rgb(
            lerp_rgb([0.30, 0.35, 0.44], [0.30, 0.27, 0.36], twilight_t),
            [0.007, 0.011, 0.022],
            night_factor,
        ),
        snow_tint: lerp_rgb(
            lerp_rgb([0.95, 0.97, 1.0], [1.0, 0.84, 0.72], twilight_t),
            [0.045, 0.068, 0.115],
            night_factor,
        ),
        mountain_height: 0.21,
        aerial_fog_density: 0.0,
        aerial_fog_start: lerp_f32(56.0, 44.0, night_factor.max(twilight_t)),
        sun_disc_deg: 0.0,
        night_factor,
        star_intensity: star_vis,
        moon_intensity: moon_vis,
        moon_disc_deg: 1.65,
        moon_dir: moon_dir.to_array(),
        moon_phase: phase,
    };

    let water = OutdoorWater {
        level: WATER_LEVEL,
        shallow_color: lerp_rgb(
            lerp_rgb([0.07, 0.17, 0.16], [0.08, 0.15, 0.14], twilight_t),
            [0.014, 0.032, 0.056],
            night_factor,
        ),
        deep_color: lerp_rgb(
            lerp_rgb([0.015, 0.055, 0.085], [0.02, 0.05, 0.075], twilight_t),
            [0.004, 0.012, 0.028],
            night_factor,
        ),
        wave_strength: lerp_f32(0.20, 0.14, night_factor),
        wave_speed: lerp_f32(0.95, 0.70, night_factor),
        foam_depth: 0.40,
        reflection_strength: lerp_f32(0.72, 0.86, night_factor.max(twilight_t * 0.6)),
        ssr: true,
        refraction: true,
        absorption: [0.38, 0.13, 0.11],
        scatter_color: lerp_rgb(
            [0.015, 0.055, 0.085],
            [0.005, 0.014, 0.032],
            night_factor,
        ),
        ..OutdoorWater::default()
    };

    let atm_sky_day = [0.30, 0.40, 0.56];
    let atm_sky_twilight = if is_evening {
        [0.26, 0.30, 0.42]
    } else {
        [0.34, 0.36, 0.48]
    };
    let atm_sky_night = [0.009, 0.018, 0.048];

    let fog_day = [0.58, 0.66, 0.76];
    let fog_twilight = if is_evening {
        [0.64, 0.50, 0.44]
    } else {
        [0.68, 0.62, 0.66]
    };
    let fog_night = [0.0038, 0.0076, 0.019];

    let atmosphere = Atmosphere {
        hemi_enabled: true,
        sky_color: lerp_rgb(
            lerp_rgb(atm_sky_day, atm_sky_twilight, twilight_t),
            atm_sky_night,
            night_factor,
        ),
        ground_color: lerp_rgb(
            lerp_rgb([0.16, 0.14, 0.10], [0.15, 0.11, 0.08], twilight_t),
            [0.012, 0.016, 0.028],
            night_factor,
        ),
        env_spec_strength: lerp_f32(0.55, 0.62, night_factor.max(twilight_t * 0.5)),
        fog_color: lerp_rgb(
            lerp_rgb(fog_day, fog_twilight, twilight_t),
            fog_night,
            night_factor,
        ),
        fog_density: lerp_f32(
            lerp_f32(0.0024, 0.0038, twilight_t),
            0.0028,
            night_factor,
        ),
        fog_height_falloff: lerp_f32(0.05, 0.065, night_factor.max(twilight_t)),
        fog_start: lerp_f32(40.0, 32.0, twilight_t.max(night_factor * 0.5)),
        sun_color: key_color,
        sun_inscatter: lerp_f32(
            lerp_f32(0.35, 0.65, twilight_t),
            0.22 * lunar_illum,
            night_factor,
        ),
        realism: Realism::all(),
        aerial: Default::default(),
        scattering: Default::default(),
        foliage_lighting: Default::default(),
        valley_fog: Default::default(),
    };

    let post_fx = PostFx {
        enabled: true,
        exposure: lerp_f32(lerp_f32(1.25, 1.30, twilight_t), 1.05, night_factor),
        bloom_threshold: lerp_f32(lerp_f32(1.6, 1.3, twilight_t), 0.95, night_factor),
        bloom_intensity: lerp_f32(lerp_f32(0.12, 0.20, twilight_t), 0.26, night_factor),
        contrast: lerp_f32(1.08, 1.06, night_factor),
        saturation: lerp_f32(1.06, 1.02, night_factor),
        temperature: lerp_f32(
            lerp_f32(0.03, if is_evening { 0.05 } else { 0.01 }, twilight_t),
            -0.04,
            night_factor,
        ),
        vignette: lerp_f32(0.12, 0.20, night_factor.max(twilight_t * 0.5)),
        agx: true,
        look: None,
    };

    // Smooth lantern/brazier ramp: 0.0 at noon -> 1.0 at dusk -> 1.45 at deep night.
    let dusk_ramp = 1.0 - smoothstep(0.0, 18.0, sun_alt_deg);
    let night_boost = 1.0 - smoothstep(-12.0, -1.0, sun_alt_deg);
    let lantern_mult = dusk_ramp + 0.45 * night_boost;

    let _ = day_t;
    DayCycleEval {
        hour: h,
        time_of_day: TimeOfDay::from_hour(h),
        sun_dir: sun_dir.to_array(),
        moon_dir: moon_dir.to_array(),
        sun_altitude_deg: sun_alt_deg,
        moon_altitude_deg: moon_alt_deg,
        night_factor,
        environment: Environment {
            azimuth,
            elevation,
            illuminance,
            ambient,
            shadows: true,
        },
        sky,
        water,
        atmosphere,
        post_fx,
        lantern_mult,
        use_moon_key,
    }
}

#[inline]
fn hash_u32(mut x: u32) -> f32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    (x & 0x00ff_ffff) as f32 / 16_777_215.0
}

/// Cached procedural medieval village & nature GLB meshes decoded once per process.
struct CachedVillageMeshes {
    tudor: [Arc<Mesh>; 3],
    cottage: [Arc<Mesh>; 2],
    castle_keep: Arc<Mesh>,
    windmill_tower: Arc<Mesh>,
    windmill_sail_hub: [f32; 3],
    windmill_sails: Arc<Mesh>,
    windmill_hub_center: [f32; 3],
    pier: Arc<Mesh>,
    pier_lantern: [f32; 3],
    rowboat: Arc<Mesh>,
    bridge: Arc<Mesh>,
    well: Arc<Mesh>,
    cart: Arc<Mesh>,
    oak_green: Vec<Arc<Mesh>>,
    oak_autumn: Vec<Arc<Mesh>>,
    birch: Vec<Arc<Mesh>>,
    trees: crate::village_trees::TreeSet,
    boulder: [Arc<Mesh>; 2],
    brazier: Arc<Mesh>,
    brazier_flame_y: f32,
}

static VILLAGE_MESHES: OnceLock<CachedVillageMeshes> = OnceLock::new();

fn decode_recipe(recipe: &MeshRecipe) -> Result<(Arc<Mesh>, mesh_gen::BuiltMesh)> {
    let built = mesh_gen::build_glb(recipe)?;
    let mut mesh = agf_assets::model::load(&built.glb_bytes, Some(0), |_| {
        bail!("unexpected external buffer in procedural village GLB")
    })?;
    crate::scanned_materials::apply(recipe, &mut mesh)?;
    Ok((Arc::new(mesh), built))
}

fn find_socket(built: &mesh_gen::BuiltMesh, name: &str, fallback: [f32; 3]) -> [f32; 3] {
    built
        .sockets
        .iter()
        .find(|s| s.name == name)
        .map(|s| s.pos)
        .unwrap_or(fallback)
}

fn village_meshes() -> Result<&'static CachedVillageMeshes> {
    if let Some(m) = VILLAGE_MESHES.get() {
        return Ok(m);
    }
    let (tudor0, _) = decode_recipe(&village_gen::preset_tudor_house(0))?;
    let (tudor1, _) = decode_recipe(&village_gen::preset_tudor_house(1))?;
    let (tudor2, _) = decode_recipe(&village_gen::preset_tudor_house(2))?;
    let (cot0, _) = decode_recipe(&village_gen::preset_thatched_cottage(0))?;
    let (cot1, _) = decode_recipe(&village_gen::preset_thatched_cottage(1))?;
    let (castle_keep, _) = decode_recipe(&village_gen::preset_castle_keep())?;
    let (windmill_tower, wt_built) = decode_recipe(&village_gen::preset_windmill_tower())?;
    let windmill_sail_hub = find_socket(&wt_built, "sail_hub", [0.0, 7.2, 1.35]);
    let (windmill_sails, ws_built) = decode_recipe(&village_gen::preset_windmill_sails())?;
    let windmill_hub_center = find_socket(&ws_built, "hub_center", [0.0, 3.4, 0.0]);
    let (pier, pier_built) = decode_recipe(&village_gen::preset_wooden_pier())?;
    let pier_lantern = find_socket(&pier_built, "lantern", [0.0, 2.5, 3.5]);
    let (rowboat, _) = decode_recipe(&village_gen::preset_rowboat())?;
    let (bridge, _) = decode_recipe(&village_gen::preset_stone_bridge())?;
    let (well, _) = decode_recipe(&village_gen::preset_village_well())?;
    let (cart, _) = decode_recipe(&village_gen::preset_wooden_cart())?;
    // Skeleton trees with scanned bark and leaf-cluster cards replace the sphere-lobe presets.
    let trees = crate::village_trees::build_tree_set()?;
    let lod0 = |v: &[crate::village_trees::TreeVariant]| v.iter().map(|t| Arc::clone(&t.lods[0])).collect::<Vec<_>>();
    let (boulder0, _) = decode_recipe(&village_gen::preset_boulder(7))?;
    let (boulder1, _) = decode_recipe(&village_gen::preset_boulder(23))?;
    let (brazier, braz_built) = decode_recipe(&mesh_gen::preset_brazier(0.44))?;
    let brazier_flame_y = find_socket(&braz_built, "flame", [0.0, 0.77, 0.0])[1];

    let _ = VILLAGE_MESHES.set(CachedVillageMeshes {
        tudor: [tudor0, tudor1, tudor2],
        cottage: [cot0, cot1],
        castle_keep,
        windmill_tower,
        windmill_sail_hub,
        windmill_sails,
        windmill_hub_center,
        pier,
        pier_lantern,
        rowboat,
        bridge,
        well,
        cart,
        oak_green: lod0(&trees.summer_oak),
        oak_autumn: lod0(&trees.autumn_oak),
        birch: lod0(&trees.birch),
        trees,
        boulder: [boulder0, boulder1],
        brazier,
        brazier_flame_y,
    });
    Ok(VILLAGE_MESHES.get().unwrap())
}

/// Optional knight character loaded from `examples/archive-room` so our hero can roam the village too!
fn try_load_knight_shapes() -> Vec<Shape> {
    let proj = Path::new("examples/archive-room/project.agf.json");
    let snap = Path::new("examples/archive-room/initial-view.json");
    if let Ok(Some((scene, _, _))) =
        crate::ui_host::load_optional_scene(Some(proj), Some(snap), Mode::Diorama)
    {
        return scene
            .shapes
            .iter()
            .filter(|s| s.object.as_deref() == Some("actor-investigator"))
            .cloned()
            .collect();
    }
    Vec::new()
}

/// Live animated prop handles inside `RivervaleWorld::scene.shapes`.
#[derive(Clone, Debug)]
pub struct AnimatedWindmill {
    pub shape_index: usize,
    pub hub_world: Vec3,
    pub hub_local: Vec3,
    pub tower_yaw: f32,
    pub scale: f32,
    pub speed_rad: f32,
    pub phase: f32,
}

#[derive(Clone, Debug)]
pub struct AnimatedRowboat {
    pub shape_index: usize,
    pub base_pos: Vec3,
    pub base_yaw: f32,
    pub scale: f32,
}

/// Complete live outdoor medieval world bundle ready for `Renderer` and `ui_host` / `agent_session`.
#[derive(Clone)]
pub struct RivervaleWorld {
    pub(crate) particles: Option<Arc<std::sync::Mutex<agf_core::particles::sim::ParticleSystem>>>,
    pub(crate) authored_particles: Option<crate::world_particles::AuthoredParticles>,
    /// Global four-season shading state (default inactive = 0 px diff).
    pub season: agf_core::season::SeasonState,
    /// Full 4-season cycle duration in seconds (`0` = static).
    pub season_cycle_length_s: f32,
    /// Whether built-in seasonal ambient particles (snowflakes/leaves/petals) are synthesized.
    pub season_particles: bool,
    season_particle_anchor: Option<Vec3>,
    season_particle_weights: [f32; 3],
    pub scene: Scene,
    pub outdoor: Arc<OutdoorScene>,
    pub default_pose: Pose,
    pub time_of_day: TimeOfDay,
    /// Continuous 24h world clock hour in `[0, 24)`.
    pub hour: f32,
    /// True when the active lighting/sky was evaluated by the continuous 24h ephemeris (`set_hour`).
    pub continuous_clock: bool,
    /// Opt-in 24h day-night cycle settings (`day_cycle` from world JSON or scripted override).
    pub day_cycle: agf_assets::world::DayCycleDesc,
    pub environment: Environment,
    pub lighting_ext: SceneLightingExt,
    pub post_fx: PostFx,
    pub base_vfx: Vec<VfxEffect>,
    pub hero_start_uv: [f32; 2],
    pub windmills: Vec<AnimatedWindmill>,
    pub(crate) wind_rotors: Vec<crate::world_wind::AnimatedRotor>,
    pub(crate) cloth_flags: Vec<crate::world_wind::ClothFlag>,
    pub rowboat: Option<AnimatedRowboat>,
    /// Contiguous shape range holding the trees (LOD-swapped per camera by `update_lod`).
    pub tree_range: std::ops::Range<usize>,
    pub(crate) village_lantern_spots: Vec<([f32; 3], [f32; 3], f32, f32)>,
    /// World-file overrides (water level, aerial perspective) re-applied on every time-of-day
    /// switch; `None` for the legacy village builder.
    pub look: Option<crate::world_builder::WorldLook>,
    /// Buildings, obstacles and lanes the authored content exports for scatter rules.
    pub anchors: PatchAnchors,
    /// Scattered instances (rebuilt per camera into `scene.shapes[scatter_start..]`).
    pub scatter: Option<Arc<crate::world_scatter::ScatterLayer>>,
    /// Growth-rule village trees (P-8), rebuilt per camera at the start of the same tail.
    pub trees: Option<Arc<crate::world_scatter::ScatterLayer>>,
    /// World-scale forest (P-14): near tiles join the same per-camera tail; impostor tiles
    /// stream into `outdoor.forest`.
    pub forest: Option<Arc<crate::world_forest::ForestWorld>>,
    /// Shapes the forest near tier holds at the end of `scene.shapes`.
    pub forest_shapes: usize,
    pub scatter_start: usize,
    scatter_eye: Option<Vec3>,
    /// Kit-assembled buildings swapped between their LODs per camera (P-7).
    pub building_lods: Vec<crate::kit_buildings::BuildingLod>,
    /// Bird flocks (`wildlife.flocks`), animated in `animate`.
    pub flocks: Vec<crate::wildlife::FlockView>,
    /// Every point light of the current time of day (the renderer takes at most
    /// `MAX_DYNAMIC_LIGHTS`; `update_lod` keeps the ones nearest the camera).
    pub all_lights: Vec<PointLight>,
    /// Surface weathering + projected decals from the world file (docs/08 §8.3e); default off.
    pub surface: agf_render::Surface,
    /// Volumetric cloud layer from the world file (off for the legacy builder).
    pub clouds: agf_render::CloudLayer,
    /// World-file actors (shapes before `scatter_start`), animated along their paths.
    pub actors: Vec<crate::actors::ActorInstance>,
}

/// Geometry authored content exports to the scatter system.
#[derive(Clone, Debug, Default)]
pub struct PatchAnchors {
    pub buildings: Vec<BuildingAnchor>,
    pub obstacles: Vec<Obstacle>,
    pub roads: Vec<Polyline>,
}

/// Options a world file passes to the authored village.
#[derive(Clone, Debug, Default)]
pub struct PatchOptions {
    pub river: Option<Arc<agf_wb_river::RiverChannel>>,
    /// Generator style per building object id.
    pub styles: HashMap<String, BuildingStyle>,
    /// World-file relief (`patches[].relief`) added to the authored ground.
    pub relief: Vec<agf_wb_ground::ReliefDesc>,
    /// The world scatters scanned grass-card tufts: drop the flat GPU reed ribbons and thin the
    /// meadow blades to a low undercoat.
    pub grass_cards: bool,
    /// Opt-in GPU compute grass scatter owns meadow grass: skip CPU `outdoor.grass` generation.
    pub skip_grass: bool,
    /// Growth-rule tree species per village tree slot (`summer`, `autumn`, `birch`, `conifer`;
    /// `patches[].trees`). Empty: the legacy skeleton trees.
    pub trees: HashMap<String, Arc<crate::tree_species::Species>>,
    /// Kit-assembled buildings by object id (`buildings[].kit`); they replace the legacy preset
    /// of that id at its placement.
    pub kits: HashMap<String, Arc<crate::kit_buildings::KitLods>>,
    /// ARCH-M3B B5 offline village variant rule switch (default: pure Rust).
    pub village_variant_rule: crate::world_gen::GenRuleSwitch,
}

impl RivervaleWorld {
    /// Add a windmill (stone tower + turning sails, the village generator's meshes) from the
    /// world file's `windmills[]`, before the per-camera tail. `y` is the ground at its foot.
    pub fn add_windmill(&mut self, x: f32, y: f32, z: f32, yaw: f32, scale: f32, speed: f32, id: &str) -> Result<()> {
        let m = village_meshes()?;
        let mut shapes = self.scene.shapes.to_vec();
        let tail = shapes.split_off(self.scatter_start.min(shapes.len()));
        let mk = |mesh: &Arc<Mesh>, p: Vec3, object: Option<String>| {
            let [min, max] = mesh.bounds;
            Shape {
                placement: Placement { mesh: Some(Arc::clone(mesh)), model: Mat4::from_translation(p) * Mat4::from_rotation_y(yaw) * Mat4::from_scale(Vec3::splat(scale)), ..Default::default() },
                min,
                max,
                color: [1.0; 4],
                object,
                cell: None,
            }
        };
        let base = Vec3::new(x, y - 0.45 * scale, z);
        shapes.push(mk(&m.windmill_tower, base, Some(id.to_owned())));
        let hub_local = Vec3::from(m.windmill_hub_center);
        let hub_world = base + Mat4::from_rotation_y(yaw).transform_vector3(Vec3::from(m.windmill_sail_hub) * scale);
        let sail_idx = shapes.len();
        shapes.push(mk(&m.windmill_sails, hub_world, Some(format!("{id}:sails"))));
        self.windmills.push(AnimatedWindmill { shape_index: sail_idx, hub_world, hub_local, tower_yaw: yaw, scale, speed_rad: speed, phase: 0.7 });
        self.scatter_start = shapes.len();
        shapes.extend(tail);
        self.scene.shapes = Arc::from(shapes);
        self.anchors.obstacles.push(Obstacle { center: [x, z], half: [3.0 * scale, 3.0 * scale], yaw: 0.0 });
        Ok(())
    }
}

/// Ground rectangle of `mesh` (metres, local frame): the XZ extent of its vertices whose height
/// lies in `band` (metres above the mesh's lowest point). Returns `(centre, half extents)`.
pub fn ground_footprint(mesh: &Mesh, band: [f32; 2]) -> Option<([f32; 2], [f32; 2])> {
    let lo = Vec3::from(mesh.bounds[0]);
    let ext = Vec3::from(mesh.bounds[1]) - lo;
    let (mut mn, mut mx) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
    for p in &mesh.parts {
        for v in &p.vertices {
            let q = lo + Vec3::from(v.position) * ext;
            let h = q.y - lo.y;
            if h < band[0] || h > band[1] {
                continue;
            }
            mn = [mn[0].min(q.x), mn[1].min(q.z)];
            mx = [mx[0].max(q.x), mx[1].max(q.z)];
        }
    }
    (mn[0] <= mx[0]).then(|| ([(mn[0] + mx[0]) * 0.5, (mn[1] + mx[1]) * 0.5], [(mx[0] - mn[0]) * 0.5, (mx[1] - mn[1]) * 0.5]))
}

/// World footprint of a placed shape (`model` = translation * yaw * uniform scale).
fn placed_footprint(shape: &Shape, band: [f32; 2]) -> Option<([f32; 2], f32, [f32; 2])> {
    let mesh = shape.placement.mesh.as_ref()?;
    let (scale, rot, t) = shape.placement.model.to_scale_rotation_translation();
    let s = scale.x;
    let fwd = rot * Vec3::Z;
    let yaw = fwd.x.atan2(fwd.z);
    let (c, h) = ground_footprint(mesh, [band[0] / s, band[1] / s])?;
    let cw = t + rot * (Vec3::new(c[0], 0.0, c[1]) * s);
    Some(([cw.x, cw.z], yaw, [h[0] * s, h[1] * s]))
}

impl RivervaleWorld {
    /// Update animated scene shapes for frame `time_secs`.
    pub fn animate(&mut self, time_secs: f32) {
        agf_core::perf_span!("world.animate");
        if self.windmills.is_empty()
            && self.wind_rotors.is_empty()
            && self.cloth_flags.is_empty()
            && self.rowboat.is_none()
            && self.flocks.is_empty()
            && !self.actors.iter().any(|a| a.is_animated())
        {
            return;
        }
        // GI uses the shape collection's allocation identity to detect geometry changes.
        let mut shapes = self.scene.shapes.to_vec();
        crate::wildlife::animate(&mut self.flocks, &mut shapes, time_secs);
        for a in &self.actors {
            a.animate(&mut shapes, time_secs);
        }
        for a in &self.actors {
            agf_core::attach::update(&mut shapes, &a.attachments, time_secs);
        }
        for wm in &self.windmills {
            if let Some(sh) = shapes.get_mut(wm.shape_index) {
                let angle = time_secs * wm.speed_rad + wm.phase;
                sh.placement.model = Mat4::from_translation(wm.hub_world)
                    * Mat4::from_rotation_y(wm.tower_yaw)
                    * Mat4::from_rotation_z(angle)
                    * Mat4::from_scale(Vec3::splat(wm.scale))
                    * Mat4::from_translation(-wm.hub_local);
            }
        }
        let wind = self.outdoor.wind.unwrap_or_default();
        for rotor in &self.wind_rotors {
            rotor.animate(&mut shapes, &wind, f64::from(time_secs));
        }
        for flag in &self.cloth_flags {
            flag.animate(&mut shapes, &wind, time_secs);
        }
        if let Some(boat) = &self.rowboat
            && let Some(sh) = shapes.get_mut(boat.shape_index)
        {
            let bob_y = (time_secs * 1.45).sin() * 0.055;
            let roll = (time_secs * 1.15 + 0.7).sin() * 0.045;
            let pitch = (time_secs * 0.92).cos() * 0.03;
            sh.placement.model = Mat4::from_translation(boat.base_pos + Vec3::new(0.0, bob_y, 0.0))
                * Mat4::from_rotation_y(boat.base_yaw)
                * Mat4::from_rotation_x(pitch)
                * Mat4::from_rotation_z(roll)
                * Mat4::from_scale(Vec3::splat(boat.scale));
        }
        self.scene.shapes = Arc::from(shapes);
    }

    /// Bounding spheres `[x, y, z, r]` of the actors (cloud-shadow occluders), radius at 60 % of
    /// the half-diagonal so a winged silhouette is not over-shadowed.
    pub fn actor_spheres(&self) -> Vec<[f32; 4]> {
        self.actors
            .iter()
            .filter_map(|a| {
                let s = self.scene.shapes.get(a.shape_index)?;
                let (lo, hi) = (Vec3::from(s.min), Vec3::from(s.max));
                let m = s.placement.model;
                let c = m.transform_point3((lo + hi) * 0.5);
                let r = m.transform_vector3((hi - lo) * 0.5).length() * 0.6;
                Some([c.x, c.y, c.z, r])
            })
            .collect()
    }

    /// Pick the tree LOD for each tree from the camera position (cheap when nothing changes).
    pub fn update_lod(&mut self, eye: Vec3) {
        agf_core::perf_span!("world.lod");
        if self.season.active
            && self.season_particles
            && self.season_particle_anchor.is_none_or(|a| a.distance(eye) > 28.0)
        {
            self.season_particle_anchor = Some(eye);
            self.refresh_season_particles(true);
        }
        if self.tree_range.is_empty() && self.scatter.is_none() && self.trees.is_none() && self.forest.is_none() && self.building_lods.is_empty() {
            return;
        }
        let mut shapes = self.scene.shapes.to_vec();
        let mut changed = crate::kit_buildings::apply_lod(&mut shapes, &self.building_lods, eye);
        if self.all_lights.len() > agf_render::MAX_DYNAMIC_LIGHTS {
            let mut l = self.all_lights.clone();
            l.sort_by(|a, b| Vec3::from(a.pos).distance_squared(eye).total_cmp(&Vec3::from(b.pos).distance_squared(eye)));
            l.truncate(agf_render::MAX_DYNAMIC_LIGHTS);
            self.lighting_ext.lights = l;
        }
        if !self.tree_range.is_empty() {
            let Ok(m) = village_meshes() else {
                return;
            };
            changed = crate::village_trees::apply_lod(&mut shapes, self.tree_range.clone(), &m.trees, eye);
        }
        if (self.scatter.is_some() || self.trees.is_some() || self.forest.is_some()) && self.scatter_eye.is_none_or(|e| e.distance(eye) > 2.0) {
            shapes.truncate(self.scatter_start);
            for layer in self.trees.iter().chain(&self.scatter) {
                shapes.extend(layer.shapes(Some(eye)));
            }
            if let Some(f) = &self.forest {
                let near = f.update(eye).shapes(Some(eye));
                self.forest_shapes = near.len();
                shapes.extend(near);
            }
            self.scatter_eye = Some(eye);
            changed = true;
        }
        if changed {
            self.scene.shapes = Arc::from(shapes);
        }
    }

    /// Decal anchors (wall base, thresholds, under-eave lines, beam/plaster junctions) of the
    /// kit-assembled buildings, in world space.
    pub fn decal_anchors(&self) -> Vec<(String, agf_wb_kit::kit_build::DecalAnchors)> {
        crate::kit_buildings::world_decal_anchors(&self.scene.shapes, &self.building_lods)
    }

    /// Rebuild the per-camera tail (scatter, growth trees, forest) on the next `update_lod`.
    pub fn scatter_eye_reset(&mut self) {
        self.scatter_eye = None;
    }

    /// Attach scattered instances (appended after all authored shapes).
    pub fn set_scatter(&mut self, layer: crate::world_scatter::ScatterLayer) {
        let mut shapes = self.scene.shapes.to_vec();
        shapes.truncate(self.scatter_start);
        self.scatter_start = shapes.len();
        if let Some(t) = &self.trees {
            shapes.extend(t.shapes(None));
        }
        shapes.extend(layer.shapes(None));
        self.scene.shapes = Arc::from(shapes);
        self.scatter = Some(Arc::new(layer));
        self.scatter_eye = None;
    }

    /// Switch lighting / sky / fog / lantern intensity cleanly between Daylight, Golden Hour, and Misty Dawn.
    /// A world with no authored content: just `outdoor` (terrain, water, sky) lit by the
    /// time-of-day preset with `look` applied.
    pub fn bare(outdoor: OutdoorScene, bounds: [f32; 4], tod: TimeOfDay, look: crate::world_builder::WorldLook) -> Self {
        let mut world = Self {
            particles: None,
            authored_particles: None,
            season: agf_core::season::SeasonState::default(),
            season_cycle_length_s: 0.0,
            season_particles: false,
            season_particle_anchor: None,
            season_particle_weights: [0.0; 3],
            scene: Scene {
                visibility: None,
                bounds,
                shapes: Arc::from(Vec::new()),
            },
            outdoor: Arc::new(outdoor),
            default_pose: default_pose(),
            time_of_day: tod,
            hour: tod.default_hour(),
            continuous_clock: false,
            day_cycle: agf_assets::world::DayCycleDesc::default(),
            environment: lighting_preset(tod).0,
            lighting_ext: SceneLightingExt::default(),
            post_fx: lighting_preset(tod).4,
            base_vfx: Vec::new(),
            hero_start_uv: [0.0, 0.0],
            windmills: Vec::new(),
            wind_rotors: Vec::new(),
            cloth_flags: Vec::new(),
            rowboat: None,
            tree_range: 0..0,
            village_lantern_spots: Vec::new(),
            look: Some(look),
            anchors: PatchAnchors::default(),
            scatter: None,
            trees: None,
            forest: None,
            forest_shapes: 0,
            scatter_start: 0,
            scatter_eye: None,
            building_lods: Vec::new(),
            flocks: Vec::new(),
            all_lights: Vec::new(),
            surface: agf_render::Surface::default(),
            clouds: Default::default(),
            actors: Vec::new(),
        };
        world.set_time_of_day(tod);
        world
    }

    pub fn set_time_of_day(&mut self, tod: TimeOfDay) {
        self.time_of_day = tod;
        self.hour = tod.default_hour();
        self.continuous_clock = false;
        let (mut env, mut sky, mut water, mut atm, post_fx, lantern_mult) = lighting_preset(tod);
        atm.foliage_lighting = self.lighting_ext.atmosphere.foliage_lighting;
        atm.valley_fog = self.lighting_ext.atmosphere.valley_fog;
        if let Some(look) = &self.look {
            look.apply_sky(tod, &mut sky);
            look.apply(tod, &sky, &mut water, &mut atm);
            look.apply_environment(tod, &mut env);
        }
        // In Night preset the directional key light is Moonlight; keep planetary solar scattering
        // off so the renderer preserves cool silver-blue moonlight and moonlit night aerial fog.
        if tod == TimeOfDay::Night {
            atm.scattering.enabled = false;
        }
        // Kit building window glow must follow true solar altitude (negative at night even though
        // `env.elevation` represents the elevated Moon casting moonlight shadows!).
        let solar_altitude_deg = if tod == TimeOfDay::Night {
            -38.0
        } else {
            (-env.elevation).to_degrees()
        };
        let sky_hdri = self.look.as_ref().and_then(|l| l.apply_sky_hdri(tod, &env));
        self.apply_lighting_state(env, sky, water, atm, post_fx, lantern_mult, solar_altitude_deg, sky_hdri);
    }

    /// Evaluate the smooth continuous 24h solar/lunar ephemeris at `hours` (wrapped into `[0, 24)`)
    /// and update lighting, sky, water, lanterns, and kit building window glow.
    pub fn set_hour(&mut self, hours: f32) {
        let eval = eval_time_of_day_hours_with_offset(
            hours,
            self.day_cycle.moon_phase,
            self.day_cycle.star_intensity,
            self.day_cycle.moon_azimuth_offset_deg,
        );
        self.hour = eval.hour;
        self.time_of_day = eval.time_of_day;
        self.continuous_clock = true;
        let env = eval.environment;
        let mut sky = eval.sky;
        let mut water = eval.water;
        let mut atm = eval.atmosphere;
        let post_fx = eval.post_fx;
        atm.foliage_lighting = self.lighting_ext.atmosphere.foliage_lighting;
        atm.valley_fog = self.lighting_ext.atmosphere.valley_fog;
        if let Some(look) = &self.look {
            look.apply_continuous(&mut sky, eval.night_factor, eval.use_moon_key, &mut water, &mut atm);
        }
        self.apply_lighting_state(
            env,
            sky,
            water,
            atm,
            post_fx,
            eval.lantern_mult,
            eval.sun_altitude_deg,
            None,
        );
    }

    /// Configure continuous cycle speed in seconds per 24h (`<= 0.0` pauses advancing).
    pub fn set_day_cycle(&mut self, day_length_s: f32) {
        let len = if day_length_s.is_finite() {
            day_length_s.max(0.0)
        } else {
            0.0
        };
        self.day_cycle.day_length_s = len;
        self.day_cycle.enabled = len > 0.0;
    }

    /// Advance the continuous 24h clock by `dt_s` simulation seconds when `day_cycle` is enabled
    /// with `day_length_s > 0`. Returns `true` if the clock advanced.
    pub fn advance_day_cycle(&mut self, dt_s: f32) -> bool {
        agf_core::perf_span!("world.day_cycle");
        if !self.day_cycle.enabled
            || self.day_cycle.day_length_s <= 0.0
            || !dt_s.is_finite()
            || dt_s == 0.0
        {
            return false;
        }
        let next = (self.hour + (dt_s / self.day_cycle.day_length_s) * 24.0).rem_euclid(24.0);
        self.set_hour(next);
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_lighting_state(
        &mut self,
        env: Environment,
        sky: OutdoorSky,
        water: OutdoorWater,
        atm: Atmosphere,
        post_fx: PostFx,
        lantern_mult: f32,
        solar_altitude_deg: f32,
        sky_hdri: Option<Arc<agf_render::SkyHdri>>,
    ) {
        self.environment = env;
        self.post_fx = post_fx;
        self.post_fx.look = self.look.as_ref().and_then(|look| look.agx_look);

        let mut lights: Vec<PointLight> = self
            .village_lantern_spots
            .iter()
            .enumerate()
            .map(|(i, &(pos, color, range, base_int))| PointLight {
                pos,
                range,
                color,
                intensity: base_int * lantern_mult,
                flicker_hz: 3.8 + (i % 3) as f32 * 0.9,
                flicker_amp: 0.14,
                seed: 500 + i as u32 * 37,
                spot_dir: [0.0, -1.0, 0.0],
                spot_cos_outer: -1.0,
                spot_cos_inner: -1.0,
            })
            .collect();
        // Kit windows: lit interiors and their light pools follow true solar altitude.
        if !self.building_lods.is_empty() {
            let mut shapes = self.scene.shapes.to_vec();
            lights.extend(crate::kit_buildings::apply_glow(
                &mut shapes,
                &self.building_lods,
                solar_altitude_deg,
            ));
            self.scene.shapes = Arc::from(shapes);
        }
        self.all_lights = lights.clone();
        self.lighting_ext = SceneLightingExt {
            lights,
            atmosphere: atm,
        };

        // Update sky & water on OutdoorScene while preserving geometry & grass buffers.
        let mut next_outdoor = (*self.outdoor).clone();
        next_outdoor.sky = sky;
        next_outdoor.sky_hdri = sky_hdri;
        next_outdoor.water = water;
        next_outdoor.revision = next_outdoor.revision.wrapping_add(1);
        self.outdoor = Arc::new(next_outdoor);
    }

    /// Set the initial spatial anchor for synthesized seasonal ambient particles.
    pub fn set_season_particle_anchor(&mut self, anchor: Vec3) {
        self.season_particle_anchor = Some(anchor);
    }

    /// Apply a full declarative seasonal state (including overrides, cycle length, and particles).
    pub fn set_season_state(
        &mut self,
        state: agf_core::season::SeasonState,
        cycle_length_s: f32,
        particles: bool,
    ) {
        self.season = state;
        self.season_cycle_length_s = if cycle_length_s.is_finite() {
            cycle_length_s.max(0.0)
        } else {
            0.0
        };
        let particles_toggled = self.season_particles != particles;
        self.season_particles = particles;
        self.refresh_season_particles(particles_toggled || !state.active);
    }

    /// Switch directly to a cardinal season (`Spring` / `Summer` / `Autumn` / `Winter`).
    pub fn set_season(&mut self, season: agf_core::season::Season) {
        let mut next = agf_core::season::SeasonState::from_season(season);
        next.snow_altitude_m = self.season.snow_altitude_m;
        next.snow_slope_sharpness = self.season.snow_slope_sharpness;
        next.leaf_tint_strength = self.season.leaf_tint_strength;
        self.season = next;
        self.refresh_season_particles(true);
    }

    /// Smoothly set the continuous seasonal phase in `[0.0, 4.0)` with zero mesh rebuilds.
    pub fn set_season_phase(&mut self, phase: f32) {
        let mut next = agf_core::season::SeasonState::from_phase(phase);
        next.snow_altitude_m = self.season.snow_altitude_m;
        next.snow_slope_sharpness = self.season.snow_slope_sharpness;
        next.leaf_tint_strength = self.season.leaf_tint_strength;
        self.season = next;
        self.refresh_season_particles(false);
    }

    /// Advance the real-time four-season cycle by `dt_s` when `season_cycle_length_s > 0`.
    pub fn advance_season_cycle(&mut self, dt_s: f32) {
        if self.season_cycle_length_s <= 0.0 || !dt_s.is_finite() || dt_s <= 0.0 {
            return;
        }
        let base = if self.season.active {
            self.season.season_phase
        } else {
            agf_core::season::Season::Summer.phase()
        };
        let delta_phase = 4.0 * dt_s / self.season_cycle_length_s;
        self.set_season_phase(base + delta_phase);
    }

    /// Cycle interactively through `Spring -> Summer -> Autumn -> Winter -> Spring`.
    pub fn cycle_season(&mut self) -> agf_core::season::Season {
        let next = if self.season.active {
            self.season.current_season().next()
        } else {
            agf_core::season::Season::Spring
        };
        self.season_particles = true;
        self.set_season(next);
        next
    }

    fn refresh_season_particles(&mut self, force: bool) {
        let target = if self.season.active && self.season_particles {
            [
                self.season.snow_cover.clamp(0.0, 1.0),
                self.season.autumn_foliage.clamp(0.0, 1.0),
                self.season.spring_bloom.clamp(0.0, 1.0),
            ]
        } else {
            [0.0; 3]
        };
        let crossed_threshold = target.iter().zip(self.season_particle_weights).any(|(&a, b)| {
            (a > 0.12) != (b > 0.12)
        });
        let max_delta = target
            .iter()
            .zip(self.season_particle_weights)
            .map(|(&a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        if !force && !crossed_threshold && max_delta < 0.12 {
            return;
        }
        let anchor = self
            .season_particle_anchor
            .unwrap_or(Vec3::new(0.0, 12.0, 0.0));
        let season_opt = (self.season.active && self.season_particles).then_some(&self.season);
        if let Ok(sys) = crate::world_particles::build_combined(
            self.authored_particles.as_ref(),
            season_opt,
            anchor,
            self.outdoor.wind_dir,
            0x5ea5_0401,
        ) {
            self.particles = sys.map(|p| Arc::new(std::sync::Mutex::new(p)));
            self.season_particle_weights = target;
        }
    }
}

fn lighting_preset(
    tod: TimeOfDay,
) -> (
    Environment,
    OutdoorSky,
    OutdoorWater,
    Atmosphere,
    PostFx,
    f32,
) {
    // Art direction (Phase 0): warm sun against a cool sky, one fog model shared by terrain,
    // water and models (outdoor aerial fog off), AgX tonemapping, saturation <= 1.0, albedo kept
    // in a plausible range by the scanned sets. Values tuned against the reference panels.
    match tod {
        TimeOfDay::Daylight => (
            Environment {
                azimuth: 0.72,
                elevation: -0.66,
                illuminance: 26_000.0,
                ambient: 60.0,
                shadows: true,
            },
            OutdoorSky {
                zenith_color: [0.10, 0.27, 0.62],
                horizon_color: [0.60, 0.72, 0.86],
                sun_color: [1.0, 0.94, 0.84],
                sun_intensity: 11.5,
                cloud_coverage: 0.50,
                cloud_speed: 0.012,
                mountain_tint: [0.30, 0.35, 0.44],
                snow_tint: [0.95, 0.97, 1.0],
                mountain_height: 0.21,
                aerial_fog_density: 0.0,
                aerial_fog_start: 56.0,
                sun_disc_deg: 0.0,
                ..OutdoorSky::daylight()
            },
            OutdoorWater {
                level: WATER_LEVEL,
                shallow_color: [0.07, 0.17, 0.16],
                deep_color: [0.015, 0.055, 0.085],
                wave_strength: 0.20,
                wave_speed: 0.95,
                foam_depth: 0.40,
                reflection_strength: 0.72,
                // Screen-space reflections + refraction (docs/08 §8.3b item 5).
                ssr: true,
                refraction: true,
                absorption: [0.38, 0.13, 0.11],
                scatter_color: [0.015, 0.055, 0.085],
                ..OutdoorWater::default()
            },
            Atmosphere {
                hemi_enabled: true,
                sky_color: [0.30, 0.40, 0.56],
                ground_color: [0.16, 0.14, 0.10],
                env_spec_strength: 0.55,
                fog_color: [0.58, 0.66, 0.76],
                fog_density: 0.0024,
                fog_height_falloff: 0.05,
                fog_start: 40.0,
                sun_color: [1.0, 0.93, 0.82],
                sun_inscatter: 0.35,
                realism: Realism::all(),
                aerial: Default::default(),
                scattering: Default::default(),
                foliage_lighting: Default::default(),
                valley_fog: Default::default(),
            },
            PostFx {
                enabled: true,
                exposure: 1.25,
                bloom_threshold: 1.6,
                bloom_intensity: 0.12,
                contrast: 1.08,
                saturation: 1.08,
                temperature: 0.03,
                vignette: 0.12,
                agx: true,
                look: None,
            },
            0.30,
        ),
        TimeOfDay::GoldenHour => (
            Environment {
                azimuth: -0.92,
                elevation: -0.26,
                illuminance: 22_000.0,
                ambient: 40.0,
                shadows: true,
            },
            OutdoorSky {
                zenith_color: [0.12, 0.20, 0.44],
                horizon_color: [0.90, 0.62, 0.42],
                sun_color: [1.0, 0.76, 0.46],
                sun_intensity: 14.0,
                cloud_coverage: 0.52,
                cloud_speed: 0.015,
                mountain_tint: [0.30, 0.26, 0.32],
                snow_tint: [1.0, 0.86, 0.72],
                mountain_height: 0.21,
                aerial_fog_density: 0.0,
                aerial_fog_start: 48.0,
                sun_disc_deg: 0.0,
                ..OutdoorSky::golden_hour()
            },
            OutdoorWater {
                level: WATER_LEVEL,
                shallow_color: [0.08, 0.15, 0.13],
                deep_color: [0.02, 0.05, 0.07],
                wave_strength: 0.20,
                wave_speed: 0.85,
                foam_depth: 0.40,
                reflection_strength: 0.78,
                // Screen-space reflections + refraction (docs/08 §8.3b item 5).
                ssr: true,
                refraction: true,
                absorption: [0.38, 0.13, 0.11],
                scatter_color: [0.02, 0.05, 0.07],
                ..OutdoorWater::default()
            },
            Atmosphere {
                hemi_enabled: true,
                sky_color: [0.26, 0.30, 0.42],
                ground_color: [0.16, 0.11, 0.07],
                env_spec_strength: 0.6,
                fog_color: [0.62, 0.52, 0.46],
                fog_density: 0.0030,
                fog_height_falloff: 0.06,
                fog_start: 36.0,
                sun_color: [1.0, 0.72, 0.44],
                sun_inscatter: 0.7,
                realism: Realism::all(),
                aerial: Default::default(),
                scattering: Default::default(),
                foliage_lighting: Default::default(),
                valley_fog: Default::default(),
            },
            PostFx {
                enabled: true,
                exposure: 1.3,
                bloom_threshold: 1.3,
                bloom_intensity: 0.2,
                contrast: 1.08,
                saturation: 1.04,
                temperature: 0.05,
                vignette: 0.16,
                agx: true,
                look: None,
            },
            1.4,
        ),
        TimeOfDay::MistyDawn => (
            Environment {
                azimuth: 1.28,
                elevation: -0.28,
                illuminance: 14_000.0,
                ambient: 55.0,
                shadows: true,
            },
            OutdoorSky {
                zenith_color: [0.18, 0.26, 0.48],
                horizon_color: [0.76, 0.72, 0.76],
                sun_color: [1.0, 0.86, 0.72],
                sun_intensity: 10.5,
                cloud_coverage: 0.62,
                cloud_speed: 0.010,
                mountain_tint: [0.32, 0.34, 0.44],
                snow_tint: [0.98, 0.92, 0.94],
                mountain_height: 0.19,
                aerial_fog_density: 0.0,
                aerial_fog_start: 22.0,
                sun_disc_deg: 0.0,
                ..OutdoorSky::misty_dawn()
            },
            OutdoorWater {
                level: WATER_LEVEL,
                shallow_color: [0.08, 0.16, 0.17],
                deep_color: [0.03, 0.07, 0.10],
                wave_strength: 0.14,
                wave_speed: 0.72,
                foam_depth: 0.40,
                reflection_strength: 0.78,
                // Screen-space reflections + refraction (docs/08 §8.3b item 5).
                ssr: true,
                refraction: true,
                absorption: [0.38, 0.13, 0.11],
                scatter_color: [0.03, 0.07, 0.10],
                ..OutdoorWater::default()
            },
            Atmosphere {
                hemi_enabled: true,
                sky_color: [0.36, 0.38, 0.50],
                ground_color: [0.14, 0.13, 0.12],
                env_spec_strength: 0.55,
                fog_color: [0.66, 0.65, 0.72],
                fog_density: 0.010,
                fog_height_falloff: 0.10,
                fog_start: 16.0,
                sun_color: [1.0, 0.84, 0.70],
                sun_inscatter: 0.45,
                realism: Realism::all(),
                aerial: Default::default(),
                scattering: Default::default(),
                foliage_lighting: Default::default(),
                valley_fog: Default::default(),
            },
            PostFx {
                enabled: true,
                exposure: 1.3,
                bloom_threshold: 1.3,
                bloom_intensity: 0.22,
                contrast: 1.03,
                saturation: 0.95,
                temperature: -0.01,
                vignette: 0.14,
                agx: true,
                look: None,
            },
            1.1,
        ),
        TimeOfDay::Night => {
            let eval = eval_time_of_day_hours(TimeOfDay::Night.default_hour(), 0.52, 1.0);
            (
                eval.environment,
                eval.sky,
                eval.water,
                eval.atmosphere,
                eval.post_fx,
                eval.lantern_mult,
            )
        }
    }
}

/// Opening perspective vista (also the base pose for scene-gate hero cameras).
pub fn default_pose() -> Pose {
    Pose {
        projection: Projection::Perspective,
        focus: Focus {
            u: 2.0,
            v: 2.0,
            h: 5.0,
        },
        distance: 52.0,
        yaw_rad: 2.98,
        pitch_rad: -0.14,
        ortho_height: 52.0,
        fov_y_rad: 0.68,
        near: 0.25,
        far: 420.0,
        controls: Controls {
            min_distance: 6.0,
            max_distance: 115.0,
            min_ortho_height: 8.0,
            max_ortho_height: 115.0,
            min_pitch_rad: -1.25,
            max_pitch_rad: -0.05,
        },
    }
}

/// Build the complete 160m x 160m Rivervale medieval village open-world scene!
pub fn build_rivervale_world(time_of_day: TimeOfDay) -> Result<RivervaleWorld> {
    build_rivervale_world_with(time_of_day, &PatchOptions::default())
}

/// [`build_rivervale_world`] with world-file options (building styles).
pub fn build_rivervale_world_with(time_of_day: TimeOfDay, opts: &PatchOptions) -> Result<RivervaleWorld> {
    let mut diagnostics = Vec::new();
    build_rivervale_world_with_diagnostics(time_of_day, opts, &mut diagnostics)
}

/// [`build_rivervale_world_with`] collecting any offline generation diagnostics (such as B5 D3
/// Luau rejection/fallback notices).
pub fn build_rivervale_world_with_diagnostics(
    time_of_day: TimeOfDay,
    opts: &PatchOptions,
    diagnostics: &mut Vec<String>,
) -> Result<RivervaleWorld> {
    // Everything below samples the ground through these, so world-file relief moves the terrain
    // mesh and every placed building, tree, rock and grass blade together.
    let river = opts.river.as_deref();
    let height_at = |x: f32, z: f32| {
        let h = patch_height(&opts.relief, x, z);
        river.map_or(h, |r| r.height(x, z, h))
    };
    let normal_at = |x: f32, z: f32| -> [f32; 3] {
        let eps = 0.45;
        let n = Vec3::new(height_at(x - eps, z) - height_at(x + eps, z), 2.0 * eps, height_at(x, z - eps) - height_at(x, z + eps));
        n.normalize_or(Vec3::Y).to_array()
    };
    let m = village_meshes()?;
    // B5 early-cutoff mesh cache keyed by validated `VillageVariantPlan` content digest.
    let mut variant_mesh_cache: HashMap<String, Arc<Mesh>> = HashMap::new();
    let default_style = BuildingStyle::default();
    let mut resolve_village_mesh = |id: &str,
                                    family: village_gen::VillageFamily,
                                    variant: u8,
                                    cached: &Arc<Mesh>|
     -> Result<Arc<Mesh>> {
        match &opts.village_variant_rule {
            crate::world_gen::GenRuleSwitch::RustDefault => match opts.styles.get(id) {
                Some(st) if !st.is_identity() => {
                    let recipe = match family {
                        village_gen::VillageFamily::TudorHouse => {
                            village_gen::preset_tudor_house_styled(variant, st)
                        }
                        village_gen::VillageFamily::ThatchedCottage => {
                            village_gen::preset_thatched_cottage_styled(variant, st)
                        }
                    };
                    Ok(decode_recipe(&recipe)?.0)
                }
                _ => Ok(Arc::clone(cached)),
            },
            crate::world_gen::GenRuleSwitch::Luau(_) => {
                let base_style = opts.styles.get(id).unwrap_or(&default_style);
                let input = crate::world_gen::VillageVariantInput::new(id, family, variant, base_style);
                let (plan, _prov) = crate::world_gen::plan_village_variant_with_switch(
                    &input,
                    &opts.village_variant_rule,
                    diagnostics,
                );
                // Early cutoff: if the validated plan matches the default unstyled preset,
                // reuse the cached preset mesh directly.
                let unstyled_default = crate::world_gen::plan_village_variant_rust(
                    &crate::world_gen::VillageVariantInput::new(id, family, variant, &default_style),
                );
                if plan == unstyled_default {
                    return Ok(Arc::clone(cached));
                }
                if let Some(digest) = crate::world_gen::plan_content_digest(&plan) {
                    if let Some(hit) = variant_mesh_cache.get(&digest) {
                        return Ok(Arc::clone(hit));
                    }
                    let recipe = crate::world_gen::execute_village_variant_plan(&plan);
                    let decoded = decode_recipe(&recipe)?.0;
                    variant_mesh_cache.insert(digest, Arc::clone(&decoded));
                    Ok(decoded)
                } else {
                    let recipe = crate::world_gen::execute_village_variant_plan(&plan);
                    Ok(decode_recipe(&recipe)?.0)
                }
            }
        }
    };

    // 1. Build 192 x 192 continuous multi-biome heightfield terrain (73,728 tris)
    const GRID: u32 = 192;
    let step = (WORLD_HALF * 2.0) / (GRID as f32);
    let verts_per_side = GRID + 1;
    let mut terrain_vertices = Vec::with_capacity((verts_per_side * verts_per_side) as usize);
    let mut terrain_indices = Vec::with_capacity((GRID * GRID * 6) as usize);

    for iz in 0..=GRID {
        let z = -WORLD_HALF + iz as f32 * step;
        let (rcx, rhw) = river_channel(z);
        for ix in 0..=GRID {
            let x = -WORLD_HALF + ix as f32 * step;
            let y = height_at(x, z);
            let n = normal_at(x, z);
            let road = if y > 0.35 { road_weight(x, z) } else { 0.0 };
            let shore = 1.0 - smoothstep(0.0, 1.35, (y - WATER_LEVEL).abs());
            let underwater = if y < WATER_LEVEL { 1.0 } else { 0.0 };
            let river_wet = river.map_or(0.0, |r| r.wetness(x, z));
            let (road, sand) = if river_wet > 0.0 {
                let silt = smoothstep(0.68, 0.98, river_wet);
                (road * (1.0 - silt), (shore.max(underwater).max(silt) * (1.0 - road * (1.0 - silt) * 0.7)).clamp(0.0, 1.0))
            } else {
                (road, (shore.max(underwater) * (1.0 - road * 0.7)).clamp(0.0, 1.0))
            };
            // Autumn/forest humus beneath the eastern riverbank & tree groves
            let forest = (smoothstep(rcx + rhw * 0.5, rcx + rhw + 12.0, x) * 0.65
                + fbm(x * 0.08 + 5.0, z * 0.08 - 3.0, 2) * 0.35)
                * smoothstep(0.6, 2.2, y)
                * (1.0 - road)
                * (1.0 - sand);
            let grass = (1.0 - road - sand - forest).max(0.05);
            let wsum = grass + road + sand + forest;
            let weights = [grass / wsum, road / wsum, sand / wsum, forest / wsum];
            let wetness = (1.0 - smoothstep(-0.2, 0.85, y - WATER_LEVEL)).clamp(0.0, 1.0);
            let wetness = wetness.max(river_wet);
            let ao = (0.72 + 0.28 * n[1]).clamp(0.45, 1.0);
            let macro_var = fbm(x * 0.055 + 17.0, z * 0.055 + 23.0, 3);
            terrain_vertices.push(TerrainVertex {
                pos: [x, y, z],
                normal: n,
                weights,
                extra: [y - WATER_LEVEL, ao, wetness, macro_var],
            });
        }
    }
    for iz in 0..GRID {
        for ix in 0..GRID {
            let i00 = iz * verts_per_side + ix;
            let i10 = i00 + 1;
            let i01 = i00 + verts_per_side;
            let i11 = i01 + 1;
            terrain_indices.extend_from_slice(&[i00, i01, i10, i10, i01, i11]);
        }
    }

    // 2. Build reflective animated water surface mesh covering river channel & village lake
    const WGRID: u32 = 128;
    let wstep = (WORLD_HALF * 2.0) / (WGRID as f32);
    let wv_side = WGRID + 1;
    let mut water_vertices = Vec::with_capacity((wv_side * wv_side) as usize);
    let mut water_indices = Vec::new();
    let mut is_wet = vec![false; (wv_side * wv_side) as usize];

    for iz in 0..=WGRID {
        let z = -WORLD_HALF + iz as f32 * wstep;
        let (rcx, rhw) = river_channel(z);
        for ix in 0..=WGRID {
            let x = -WORLD_HALF + ix as f32 * wstep;
            let th = height_at(x, z);
            let depth = (WATER_LEVEL - th).max(0.0);
            let shore_dist = (rhw - (x - rcx).abs()).max(0.0);
            // Calm village cove near the lakeside cottages & pier spawns floating water lilies!
            let cove_d = ((x - 1.5).powi(2) + (z - 25.0).powi(2)).sqrt();
            let lily_mask = if depth > 0.25 && depth < 2.2 {
                (1.0 - smoothstep(4.5, 15.0, cove_d))
                    * smoothstep(0.35, 0.72, fbm(x * 0.25, z * 0.25, 2))
            } else {
                0.0
            };
            let idx = (iz * wv_side + ix) as usize;
            is_wet[idx] = th < WATER_LEVEL + 0.65;
            water_vertices.push(WaterVertex {
                pos: [x, WATER_LEVEL, z],
                depth,
                shore_dist,
                flow: [0.05, 0.35],
                lily_mask,
            });
        }
    }
    for iz in 0..WGRID {
        for ix in 0..WGRID {
            let i00 = (iz * wv_side + ix) as usize;
            let i10 = i00 + 1;
            let i01 = i00 + wv_side as usize;
            let i11 = i01 + 1;
            if is_wet[i00] || is_wet[i10] || is_wet[i01] || is_wet[i11] {
                water_indices.extend_from_slice(&[
                    i00 as u32,
                    i01 as u32,
                    i10 as u32,
                    i10 as u32,
                    i01 as u32,
                    i11 as u32,
                ]);
            }
        }
    }

    // 3. Place medieval village buildings, castle, windmills, pier, boat, bridge, props, trees & boulders
    let mut shapes: Vec<Shape> = Vec::with_capacity(220);
    let mut footprints: Vec<([f32; 2], f32)> = Vec::new();
    let mut village_lantern_spots: Vec<([f32; 3], [f32; 3], f32, f32)> = Vec::new();
    let mut windmills: Vec<AnimatedWindmill> = Vec::new();
    let mut base_vfx: Vec<VfxEffect> = Vec::new();

    let mut place = |mesh: Arc<Mesh>,
                     x: f32,
                     y: f32,
                     z: f32,
                     scale: f32,
                     yaw: f32,
                     tint: [f32; 4],
                     object: Option<String>,
                     clear_radius: f32|
     -> usize {
        let model = Mat4::from_translation(Vec3::new(x, y, z))
            * Mat4::from_rotation_y(yaw)
            * Mat4::from_scale(Vec3::splat(scale));
        let [min, max] = mesh.bounds;
        let idx = shapes.len();
        shapes.push(Shape {
            placement: Placement {
                mesh: Some(mesh),
                model,
                ..Default::default()
            },
            min,
            max,
            color: tint,
            object,
            cell: None,
        });
        if clear_radius > 0.0 {
            footprints.push(([x, z], clear_radius));
        }
        idx
    };

    // Kit-assembled buildings (world file `buildings[].kit`) replace the legacy preset of the
    // same object id at its placement, at unit scale (the kit form gives real dimensions).
    let mut building_lods: Vec<crate::kit_buildings::BuildingLod> = Vec::new();
    let kit_seat = |id: &str, x: f32, z: f32, yaw: f32| {
        opts.kits.get(id).map(|k| {
            let y = crate::kit_buildings::seat_height(&height_at, glam::Vec2::new(x, z), yaw, [k.footprint[0] * 0.5, k.footprint[1] * 0.5]);
            (Arc::clone(k), y)
        })
    };

    // 3a. Dramatic Cliffside Medieval Stone Castle Keep overlooking the autumn river bend!
    let castle_x = 34.5;
    let castle_z = -18.5;
    let castle_y = height_at(castle_x, castle_z) - 1.20;
    match kit_seat("cliffside-castle-keep", castle_x, castle_z, -0.58) {
        Some((k, y)) => {
            let idx = place(Arc::clone(&k.lods[0]), castle_x, y, castle_z, 1.0, -0.58, [1.0; 4], Some("cliffside-castle-keep".into()), 11.0);
            let glow = k.glow.as_ref().map(|g| (place(Arc::clone(&g.dark), castle_x, y, castle_z, 1.0, -0.58, [1.0; 4], Some("cliffside-castle-keep:windows".into()), 0.0), Arc::clone(g)));
            building_lods.push(crate::kit_buildings::BuildingLod { shape: idx, lods: k.lods.clone(), switch_m: k.switch_m, center: Vec3::new(castle_x, y + 6.0, castle_z), decal_anchors: Arc::clone(&k.decal_anchors), glow });
        }
        None => {
            place(
                Arc::clone(&m.castle_keep),
                castle_x,
                castle_y,
                castle_z,
                1.14,
                -0.58,
                [1.0, 1.0, 1.0, 1.0],
                Some("cliffside-castle-keep".into()),
                11.0,
            );
        }
    }
    village_lantern_spots.push((
        [castle_x - 4.8, castle_y + 4.5, castle_z + 4.5],
        [1.0, 0.68, 0.28],
        16.0,
        14.0,
    ));

    // 3b. Three Authentic 2-Story Half-Timbered Tudor Village Houses around the cobblestone square
    let tudor_specs: &[(usize, f32, f32, f32, f32, &str)] = &[
        (0, -22.5, 11.5, 1.02, 0.55, "tudor-tavern"),
        (1, -17.5, 0.2, 0.96, 0.12, "tudor-smithy"),
        (2, -25.0, 21.0, 0.94, 0.92, "tudor-manor"),
    ];
    for &(var, x, z, sc, yaw, id) in tudor_specs {
        let mut y = height_at(x, z) - 0.35;
        if let Some((k, ky)) = kit_seat(id, x, z, yaw) {
            y = ky;
            let idx = place(Arc::clone(&k.lods[0]), x, y, z, 1.0, yaw, [1.0; 4], Some(id.into()), 4.8);
            let glow = k.glow.as_ref().map(|g| (place(Arc::clone(&g.dark), x, y, z, 1.0, yaw, [1.0; 4], Some(format!("{id}:windows")), 0.0), Arc::clone(g)));
            building_lods.push(crate::kit_buildings::BuildingLod { shape: idx, lods: k.lods.clone(), switch_m: k.switch_m, center: Vec3::new(x, y + 3.0, z), decal_anchors: Arc::clone(&k.decal_anchors), glow });
        } else {
            let mesh = resolve_village_mesh(
                id,
                village_gen::VillageFamily::TudorHouse,
                var as u8,
                &m.tudor[var],
            )?;
            place(
                mesh,
                x,
                y,
                z,
                sc,
                yaw,
                [1.0, 1.0, 1.0, 1.0],
                Some(id.into()),
                4.8,
            );
        }
        // Warm doorway / window spill light onto the cobblestone lane
        village_lantern_spots.push((
            [x + yaw.sin() * 3.6, y + 2.4, z + yaw.cos() * 3.6],
            [1.0, 0.66, 0.26],
            12.0,
            13.0,
        ));
    }

    // 3c. Three Cozy Lakeside Thatched Cottages along the sunny meadow cove (matching bottom-right ref!)
    let cottage_specs: &[(usize, f32, f32, f32, f32, &str)] = &[
        (0, -10.5, 18.8, 0.98, 0.42, "lakeside-cottage-south"),
        (1, -9.2, 6.2, 0.94, 1.05, "lakeside-cottage-north"),
        (0, -17.8, 25.5, 0.90, 0.22, "fisherman-cottage"),
    ];
    for &(var, x, z, sc, yaw, id) in cottage_specs {
        let mut y = height_at(x, z) - 0.28;
        if let Some((k, ky)) = kit_seat(id, x, z, yaw) {
            y = ky;
            let idx = place(Arc::clone(&k.lods[0]), x, y, z, 1.0, yaw, [1.0; 4], Some(id.into()), 4.0);
            let glow = k.glow.as_ref().map(|g| (place(Arc::clone(&g.dark), x, y, z, 1.0, yaw, [1.0; 4], Some(format!("{id}:windows")), 0.0), Arc::clone(g)));
            building_lods.push(crate::kit_buildings::BuildingLod { shape: idx, lods: k.lods.clone(), switch_m: k.switch_m, center: Vec3::new(x, y + 2.5, z), decal_anchors: Arc::clone(&k.decal_anchors), glow });
        } else {
            let mesh = resolve_village_mesh(
                id,
                village_gen::VillageFamily::ThatchedCottage,
                var as u8,
                &m.cottage[var],
            )?;
            place(
                mesh,
                x,
                y,
                z,
                sc,
                yaw,
                [1.0, 1.0, 1.0, 1.0],
                Some(id.into()),
                4.0,
            );
        }
        village_lantern_spots.push((
            [x + yaw.sin() * 2.8, y + 2.0, z + yaw.cos() * 2.8],
            [1.0, 0.68, 0.28],
            10.5,
            10.0,
        ));
    }

    // 3d. Two Live-Rotating Hillside Windmills silhouetted prominently on the grassy northwest ridge!
    let windmill_specs: &[(f32, f32, f32, f32, f32, f32, &str)] = &[
        (-25.5, -8.5, 1.08, 0.30, 0.72, 0.0, "hillside-windmill-1"),
        (-35.5, -16.0, 1.02, 0.18, 0.58, 1.4, "hillside-windmill-2"),
    ];
    for &(x, z, sc, yaw, speed, phase, id) in windmill_specs {
        let y = height_at(x, z) - 0.45;
        place(
            Arc::clone(&m.windmill_tower),
            x,
            y,
            z,
            sc,
            yaw,
            [1.0, 1.0, 1.0, 1.0],
            Some(id.into()),
            3.6,
        );
        let hub_local = Vec3::from(m.windmill_hub_center);
        let hub_offset = Mat4::from_rotation_y(yaw).transform_vector3(Vec3::from(m.windmill_sail_hub) * sc);
        let hub_world = Vec3::new(x, y, z) + hub_offset;
        let sail_idx = place(
            Arc::clone(&m.windmill_sails),
            hub_world.x,
            hub_world.y,
            hub_world.z,
            sc,
            yaw,
            [1.0, 1.0, 1.0, 1.0],
            None,
            0.0,
        );
        windmills.push(AnimatedWindmill {
            shape_index: sail_idx,
            hub_world,
            hub_local,
            tower_yaw: yaw,
            scale: sc,
            speed_rad: speed,
            phase,
        });
    }

    // 3e. Arched Stone Bridge spanning the river narrows at z = -8.0
    let (bridge_cx, _) = river_channel(-8.0);
    place(
        Arc::clone(&m.bridge),
        bridge_cx,
        WATER_LEVEL - 0.15,
        -8.0,
        1.28,
        0.04,
        [1.0, 1.0, 1.0, 1.0],
        Some("river-stone-bridge".into()),
        0.0,
    );

    // 3f. Lakeside Wooden Pier extending into the shimmering bay + Gently Bobbing Rowboat!
    let pier_x = -3.6;
    let pier_z = 22.8;
    let pier_yaw = 1.42; // points east-southeast out into the lake
    let pier_y = WATER_LEVEL - 0.95; // pilings submerged, deck cleanly above water!
    place(
        Arc::clone(&m.pier),
        pier_x,
        pier_y,
        pier_z,
        1.05,
        pier_yaw,
        [1.0, 1.0, 1.0, 1.0],
        Some("lakeside-wooden-pier".into()),
        2.5,
    );
    let lantern_world = Vec3::new(pier_x, pier_y, pier_z)
        + Mat4::from_rotation_y(pier_yaw).transform_vector3(Vec3::from(m.pier_lantern) * 1.05);
    village_lantern_spots.push((
        lantern_world.to_array(),
        [1.0, 0.72, 0.30],
        13.0,
        15.0,
    ));

    let boat_pos = Vec3::new(pier_x + 4.8, WATER_LEVEL - 0.12, pier_z + 2.4);
    let boat_idx = place(
        Arc::clone(&m.rowboat),
        boat_pos.x,
        boat_pos.y,
        boat_pos.z,
        1.05,
        0.55,
        [1.0, 1.0, 1.0, 1.0],
        Some("moored-rowboat".into()),
        0.0,
    );
    let rowboat = Some(AnimatedRowboat {
        shape_index: boat_idx,
        base_pos: boat_pos,
        base_yaw: 0.55,
        scale: 1.05,
    });

    // 3g. Village Square Props: Stone Well, Wooden Handcarts, and Crackling Campfire Brazier!
    let well_x = -16.8;
    let well_z = 11.8;
    place(
        Arc::clone(&m.well),
        well_x,
        height_at(well_x, well_z) - 0.12,
        well_z,
        0.95,
        0.3,
        [1.0, 1.0, 1.0, 1.0],
        Some("village-stone-well".into()),
        2.0,
    );
    for (idx, &(cx, cz, yaw)) in [
        (-19.2f32, 15.6f32, 0.72f32),
        (-13.8, 4.6, -0.45),
    ]
    .iter()
    .enumerate()
    {
        place(
            Arc::clone(&m.cart),
            cx,
            height_at(cx, cz) - 0.05,
            cz,
            0.95,
            yaw,
            [1.0, 1.0, 1.0, 1.0],
            Some(format!("wooden-cart-{idx}")),
            1.8,
        );
    }

    // Village square hearth brazier with live HDR flickering flame!
    let hearth_x = -13.2;
    let hearth_z = 12.6;
    let hearth_y = height_at(hearth_x, hearth_z) - 0.04;
    place(
        Arc::clone(&m.brazier),
        hearth_x,
        hearth_y,
        hearth_z,
        1.15,
        0.2,
        [1.0, 1.0, 1.0, 1.0],
        Some("village-hearth".into()),
        1.4,
    );
    base_vfx.push(VfxEffect::BrazierFlame {
        pos: [hearth_x, hearth_y + m.brazier_flame_y * 1.15 + 0.04, hearth_z],
        scale: 1.10,
        seed: 808,
    });

    // 3h. Place 95+ Lush Multi-Species Trees!
    // Freeze building/prop clear-radii before scattering trees & boulders (ends mutable borrow of `footprints`!)
    drop(place);
    let tree_start = shapes.len();
    let mut place_prop = |mesh: Arc<Mesh>, x: f32, y: f32, z: f32, scale: f32, yaw: f32, tint: [f32; 4]| {
        let model = Mat4::from_translation(Vec3::new(x, y, z))
            * Mat4::from_rotation_y(yaw)
            * Mat4::from_scale(Vec3::splat(scale));
        let [min, max] = mesh.bounds;
        shapes.push(Shape {
            placement: Placement {
                mesh: Some(mesh),
                model,
                ..Default::default()
            },
            min,
            max,
            color: tint,
            object: None,
            cell: None,
        });
    };
    // - Blazing Autumn Crimson/Amber Oaks clustering along the eastern riverbanks & castle cliffs (echoing top-right ref!)
    // - Lush Summer Emerald Oaks & tall graceful Birches framing the village meadows & lakeside (echoing bottom-right ref!)
    let mut tree_positions: Vec<[f32; 2]> = Vec::new();
    // Growth-tree slot and a variant hash per placed tree (used when `opts.trees` is set).
    let mut tree_slots: Vec<(&'static str, usize)> = Vec::new();
    let mut seed_cursor = 1001u32;
    let is_clear = |x: f32, z: f32, min_h: f32, max_slope_ny: f32, footprints: &[([f32; 2], f32)], trees: &[[f32; 2]]| -> bool {
        let h = height_at(x, z);
        if h < min_h {
            return false;
        }
        let n = normal_at(x, z);
        if n[1] < max_slope_ny {
            return false;
        }
        if road_weight(x, z) > 0.16 {
            return false;
        }
        for &(fp, rad) in footprints {
            if (x - fp[0]).powi(2) + (z - fp[1]).powi(2) < (rad + 2.4).powi(2) {
                return false;
            }
        }
        for &tp in trees {
            if (x - tp[0]).powi(2) + (z - tp[1]).powi(2) < 3.6f32.powi(2) {
                return false;
            }
        }
        true
    };

    // Curated hero trees framing the iconic postcard vista first!
    let curated_trees: &[(f32, f32, u8, f32)] = &[
        // Lakeside graceful birches & oaks flanking the thatched cottages (bottom-right ref)
        (-15.5, 22.0, 2, 1.05),
        (-22.5, 27.5, 0, 1.15),
        (-6.2, 13.0, 2, 0.96),
        (-12.5, -1.5, 0, 1.08),
        (-27.0, 5.5, 0, 1.12),
        (-28.5, 16.0, 2, 1.02),
        // Blazing autumn crimson/amber trees hugging the eastern riverbank & cliff base (top-right ref!)
        (20.0, 8.5, 1, 1.18),
        (23.5, 2.5, 1, 1.24),
        (21.5, -3.5, 1, 1.10),
        (18.5, -16.5, 1, 1.20),
        (22.5, -24.0, 1, 1.15),
        (26.0, 15.0, 1, 1.22),
        (30.5, 9.5, 1, 1.16),
        (33.0, 2.0, 1, 1.12),
        (27.5, 22.0, 1, 1.18),
        (19.0, 32.0, 1, 1.08),
        (43.0, -12.0, 1, 1.14),
        (42.0, -24.0, 1, 1.20),
        (28.0, -32.0, 1, 1.15),
    ];
    // Keep the sightline from the river meadow to the castle cliff open (hero_castle view):
    // the reference reads as a keep on bare rock above water, not behind a grove.
    let in_castle_corridor = |x: f32, z: f32| dist_to_segment(x, z, 4.0, 6.0, 29.0, -15.0) < 6.5;
    for &(tx, tz, species, sc) in curated_trees {
        let th = height_at(tx, tz);
        if th < 0.35 || in_castle_corridor(tx, tz) {
            continue;
        }
        seed_cursor += 1;
        let yaw = hash_u32(seed_cursor * 19) * std::f32::consts::TAU;
        let mesh = match species {
            0 => Arc::clone(&m.oak_green[(seed_cursor as usize) % m.oak_green.len()]),
            1 => Arc::clone(&m.oak_autumn[(seed_cursor as usize) % m.oak_autumn.len()]),
            _ => Arc::clone(&m.birch[(seed_cursor as usize) % m.birch.len()]),
        };
        let tint = if species == 1 {
            // Subtle autumn hue variety (crimson -> burnt-orange -> amber-gold)
            let v = hash_u32(seed_cursor * 31);
            [0.95 + v * 0.14, 0.80 + v * 0.25, 0.78 + v * 0.12, 1.0]
        } else {
            let v = hash_u32(seed_cursor * 29);
            [0.90 + v * 0.16, 0.94 + v * 0.14, 0.88 + v * 0.14, 1.0]
        };
        place_prop(mesh, tx, th - 0.25, tz, sc, yaw, tint);
        tree_positions.push([tx, tz]);
        tree_slots.push((["summer", "autumn", "birch"][species.min(2) as usize], seed_cursor as usize));
    }

    // Procedural forest groves filling out the surrounding riverbanks, hills, and valley flanks (~80 more trees)
    for attempt in 0..9000u32 {
        if tree_positions.len() >= TREE_TARGET {
            break;
        }
        let rx = (hash_u32(attempt * 13 + 7) * 2.0 - 1.0) * 68.0;
        let rz = (hash_u32(attempt * 23 + 19) * 2.0 - 1.0) * 68.0;
        // Keep central foreground camera sightline open over the lake!
        if rz > 24.0 && rx > -12.0 && rx < 18.0 {
            continue;
        }
        if in_castle_corridor(rx, rz) || !is_clear(rx, rz, 0.55, 0.72, &footprints, &tree_positions) {
            continue;
        }
        let (rcx, _) = river_channel(rz);
        let east_bank = rx > rcx;
        let r = hash_u32(attempt * 41 + 3);
        // Dark conifers among the autumn trees of the east bank (reference: castle lake shore),
        // when the world maps a conifer species.
        let conifer = east_bank && (0.78..0.9).contains(&r) && opts.trees.contains_key("conifer");
        let slot = if conifer {
            "conifer"
        } else if east_bank {
            if r < 0.78 { "autumn" } else { "summer" }
        } else if r < 0.42 {
            "summer"
        } else if r < 0.82 {
            "birch"
        } else {
            "autumn"
        };
        let mesh = if east_bank {
            // Eastern canyon & castle flanks are rich with blazing autumn maples + occasional deep green pines/oaks
            if r < 0.78 {
                Arc::clone(&m.oak_autumn[(attempt as usize) % m.oak_autumn.len()])
            } else {
                Arc::clone(&m.oak_green[(attempt as usize) % m.oak_green.len()])
            }
        } else if r < 0.42 {
            Arc::clone(&m.oak_green[(attempt as usize) % m.oak_green.len()])
        } else if r < 0.82 {
            Arc::clone(&m.birch[(attempt as usize) % m.birch.len()])
        } else {
            // Occasional golden-autumn accent tree on the village hills
            Arc::clone(&m.oak_autumn[(attempt as usize) % m.oak_autumn.len()])
        };
        let sc = 0.75 + hash_u32(attempt * 53 + 11) * 0.45;
        let yaw = hash_u32(attempt * 67 + 5) * std::f32::consts::TAU;
        let tv = hash_u32(attempt * 79 + 2);
        let tint = [0.90 + tv * 0.18, 0.90 + tv * 0.16, 0.88 + tv * 0.12, 1.0];
        let ty = height_at(rx, rz) - 0.30;
        place_prop(mesh, rx, ty, rz, sc, yaw, tint);
        tree_positions.push([rx, rz]);
        tree_slots.push((slot, attempt as usize));
    }

    let tree_range = tree_start..tree_start + tree_positions.len();

    // 3i. Scatter rocks along the shoreline, cliff slopes and (sparsely) the meadows. Scanned
    // boulders and mossy rocks (mid LOD; they are small at the hero distances) when the model
    // library is present, else the generated boulders.
    let scanned_rocks = crate::world_scatter::scanned_meshes_for_tags(&["boulder", "rubble"], 1);
    let rock_weight: f32 = scanned_rocks.iter().map(|(_, w)| *w).sum();
    let mut boulder_count = 0usize;
    for i in 0..3000u32 {
        if boulder_count >= BOULDER_TARGET {
            break;
        }
        let bx = (hash_u32(i * 37 + 101) * 2.0 - 1.0) * 56.0;
        let bz = (hash_u32(i * 47 + 211) * 2.0 - 1.0) * 54.0;
        let bh = height_at(bx, bz);
        // Cluster boulders near water shoreline (-0.35..+0.95) or rocky cliff slopes!
        let bn = normal_at(bx, bz);
        let near_shore = (-0.35..=0.95).contains(&bh);
        let near_cliff = bn[1] < 0.76 && bh > 1.0;
        let meadow = bh > 1.0 && hash_u32(i * 83 + 7) < 0.08;
        if !near_shore && !near_cliff && !meadow {
            continue;
        }
        if road_weight(bx, bz) > 0.15 {
            continue;
        }
        let mut blocked = false;
        for &(fp, rad) in &footprints {
            if (bx - fp[0]).powi(2) + (bz - fp[1]).powi(2) < (rad + 1.0).powi(2) {
                blocked = true;
                break;
            }
        }
        if blocked {
            continue;
        }
        let sc = 0.55 + hash_u32(i * 59 + 3) * 1.15;
        let yaw = hash_u32(i * 71 + 9) * std::f32::consts::TAU;
        if scanned_rocks.is_empty() {
            let mesh = Arc::clone(&m.boulder[(i as usize) % 2]);
            place_prop(mesh, bx, bh - 0.18 * sc, bz, sc, yaw, [1.0, 1.0, 1.0, 1.0]);
        } else {
            let mut pick = hash_u32(i * 97 + 41) * rock_weight;
            let (mesh, _) = scanned_rocks
                .iter()
                .find(|(_, w)| {
                    pick -= *w;
                    pick < 0.0
                })
                .unwrap_or(&scanned_rocks[0]);
            // Scans are at real size (0.5-1.8 m); sink a fifth of the height into the ground.
            let h = (mesh.bounds[1][1] - mesh.bounds[0][1]) * sc * 1.3;
            place_prop(Arc::clone(mesh), bx, bh - 0.2 * h, bz, sc * 1.3, yaw, [1.0, 1.0, 1.0, 1.0]);
        }
        boulder_count += 1;
    }

    // Scatter anchors: houses as oriented ground rectangles (the wall band above the plinth, doors
    // on the generators' +Z front), everything else authored as an obstacle.
    let house_ids: Vec<&str> = tudor_specs.iter().map(|t| t.5).chain(cottage_specs.iter().map(|c| c.5)).collect();
    let mut anchors = PatchAnchors { roads: village_lanes(), ..Default::default() };
    for (i, sh) in shapes.iter().enumerate() {
        let is_tree = tree_range.contains(&i);
        if sh.object.as_deref().is_some_and(|o| o.ends_with(":windows")) {
            continue;
        }
        if let Some(id) = sh.object.as_deref()
            && house_ids.contains(&id)
        {
            if let Some((center, yaw, half)) = placed_footprint(sh, [0.7, 1.8]) {
                anchors.buildings.push(BuildingAnchor {
                    id: id.to_owned(),
                    center,
                    yaw,
                    half,
                    door_dir: Some([yaw.sin(), yaw.cos()]),
                });
            }
        } else if is_tree {
            let t = sh.placement.model.w_axis;
            anchors.obstacles.push(Obstacle { center: [t.x, t.z], yaw: 0.0, half: [0.45, 0.45] });
        } else if sh.placement.model.w_axis.y > -0.5
            && let Some((center, yaw, half)) = placed_footprint(sh, [0.0, 1.5])
        {
            anchors.obstacles.push(Obstacle { center, yaw, half });
        }
    }

    // 3j. Place our playable Knight right on the sunlit cobblestone village lane!
    let hero_start_uv = [-12.2f32, 15.8f32];
    let hero_y = height_at(hero_start_uv[0], hero_start_uv[1]);
    let knight_shapes = try_load_knight_shapes();
    if !knight_shapes.is_empty() {
        let base_tr = knight_shapes[0].placement.model.w_axis;
        let offset = Vec3::new(
            hero_start_uv[0] - base_tr.x,
            hero_y - base_tr.y,
            hero_start_uv[1] - base_tr.z,
        );
        for mut ks in knight_shapes {
            ks.placement.model = Mat4::from_translation(offset) * ks.placement.model;
            shapes.push(ks);
        }
    }

    // 4. Generate 55,000+ GPU-Instanced Wind-Swaying Grass, Lakeside Reeds, Hillside Barley & Wildflowers!
    let mut grass: Vec<GrassInstance> = if opts.skip_grass {
        Vec::new()
    } else {
        Vec::with_capacity(56_000)
    };
    let grass_target = if opts.skip_grass {
        0
    } else if opts.grass_cards {
        14_000
    } else {
        55_000
    };
    for idx in 0..165_000u32 {
        if grass.len() >= grass_target {
            break;
        }
        let u = hash_u32(idx * 17 + 3);
        let v = hash_u32(idx * 29 + 11);
        // Concentrate lush grass carpet across the visible 116m x 116m valley meadows
        let gx = (u * 2.0 - 1.0) * 58.0;
        let gz = (v * 2.0 - 1.0) * 58.0;
        let gy = height_at(gx, gz);
        if gy < WATER_LEVEL + 0.06 || river.is_some_and(|r| r.water_at(gx, gz).is_some()) {
            continue;
        }
        let bank_veg = river.and_then(|r| r.bank_vegetation(gx, gz));
        if let Some((density_mul, height_mul)) = bank_veg
            && (height_mul == 0.0 || hash_u32(idx * 53 + 19) >= density_mul)
        {
            continue;
        }
        let gn = normal_at(gx, gz);
        if gn[1] < 0.78 {
            continue; // keep steep rocky cliffs bare stone!
        }
        if road_weight(gx, gz) > 0.20 {
            continue; // keep cobblestone village roads clean!
        }
        // Keep inside house/well footprints clear
        let mut inside_bldg = false;
        for &(fp, rad) in &footprints {
            if (gx - fp[0]).powi(2) + (gz - fp[1]).powi(2) < (rad * 0.94).powi(2) {
                inside_bldg = true;
                break;
            }
        }
        if inside_bldg {
            continue;
        }

        let r_kind = hash_u32(idx * 43 + 7);
        if opts.grass_cards {
            // Shore reeds and most meadow blades come from the scanned card tufts; keep a sparse
            // short undercoat (a quarter of the candidates) and the barley field.
            let barley = gx < -18.0 && gz < 2.0 && gy > 2.8;
            if gy < WATER_LEVEL + 0.52 || (!barley && hash_u32(idx * 101 + 17) > 0.25) {
                continue;
            }
        }
        let yaw = hash_u32(idx * 53 + 13) * std::f32::consts::TAU;
        let hue_var = hash_u32(idx * 61 + 5);

        let (kind, scale, h_scale) = if gy < WATER_LEVEL + 0.52 {
            // Tall slender swaying lakeside reeds hugging the immediate shoreline!
            (1.0f32, 0.65 + r_kind * 0.36, 0.95 + hue_var * 0.38)
        } else if gx < -18.0 && gz < 2.0 && gy > 2.8 {
            // Golden swaying barley / wheat hillside beneath the turning windmills!
            (2.0f32, 0.62 + r_kind * 0.32, 0.72 + hue_var * 0.28)
        } else if r_kind > 0.89 {
            // Scattered sunny meadow wildflowers (buttercups, daisies, lavender)
            (3.0f32, 0.52 + hue_var * 0.28, 0.62 + r_kind * 0.22)
        } else {
            // Lush velvety village meadow grass carpet (dense, low, natural!)
            (0.0f32, 0.54 + r_kind * 0.32, 0.42 + hue_var * 0.30)
        };

        let h_scale = h_scale * bank_veg.map_or(1.0, |(_, h)| h);
        grass.push(GrassInstance {
            pos_scale: [gx, gy - 0.04, gz, scale],
            yaw_kind_var: [yaw, kind, hue_var, h_scale],
        });
    }

    let (environment, sky, water, atm, post_fx, lantern_mult) = lighting_preset(time_of_day);
    let lights: Vec<PointLight> = village_lantern_spots
        .iter()
        .enumerate()
        .map(|(i, &(pos, color, range, base_int))| PointLight {
            pos,
            range,
            color,
            intensity: base_int * lantern_mult,
            flicker_hz: 3.8 + (i % 3) as f32 * 0.9,
            flicker_amp: 0.14,
            seed: 500 + i as u32 * 37,
            spot_dir: [0.0, -1.0, 0.0],
            spot_cos_outer: -1.0,
            spot_cos_inner: -1.0,
        })
        .collect();

    // Contact occlusion baked into the terrain AO channel: ground darkens under building
    // footprints' edges and beneath tree crowns, so structures sit in the ground instead of
    // floating on it (no screen-space AO in Phase 0).
    for v in &mut terrain_vertices {
        let (x, z) = (v.pos[0], v.pos[2]);
        let mut ao = 1.0f32;
        for &(fp, rad) in &footprints {
            let d = ((x - fp[0]).powi(2) + (z - fp[1]).powi(2)).sqrt();
            ao = ao.min(0.55 + 0.45 * smoothstep(rad * 0.75, rad * 1.5, d));
        }
        for tp in &tree_positions {
            let d = ((x - tp[0]).powi(2) + (z - tp[1]).powi(2)).sqrt();
            ao = ao.min(0.62 + 0.38 * smoothstep(0.8, 4.5, d));
        }
        v.extra[1] *= ao;
    }

    let outdoor = Arc::new(OutdoorScene {
        sky,
        sky_hdri: None,
        water,
        river_water: None,
        wind_strength: 0.34,
        wind_dir: [0.85, 0.52],
        wind: None,
        terrain_vertices,
        terrain_indices,
        water_vertices,
        water_indices,
        water_near_counts: None,
        grass,
        terrain_layers: crate::scanned_materials::terrain_layers()?,
        heightfield: None,
        forest: None,
        gpu_grass: None,
        revision: 1,
    });

    // Growth-rule trees: move the placed trees out of the static shapes into a per-camera layer.
    let mut tree_range = tree_range;
    let mut tree_layer = None;
    if !opts.trees.is_empty() {
        tree_layer = Some(village_tree_layer(&shapes[tree_range.clone()], &tree_slots, &opts.trees, &anchors));
        shapes.drain(tree_range.clone());
        tree_range = 0..0;
    }

    let scene = Scene {
        visibility: None,
        bounds: [-WORLD_HALF, -WORLD_HALF, WORLD_HALF, WORLD_HALF],
        shapes: Arc::from(shapes),
    };

    // Iconic opening 3D Perspective vista looking north across the shimmering lake & pier,
    // framing the thatched cottages + Tudor village + BOTH turning windmills on the left,
    // winding autumn-tree river + arched bridge + ENTIRE cliffside stone castle keep on the right,
    // and snow-capped alpine mountains & sunlit cumulus clouds crowning the bright blue horizon!
    let default_pose = default_pose();

    let mut world = RivervaleWorld {
        particles: None,
        authored_particles: None,
        season: agf_core::season::SeasonState::default(),
        season_cycle_length_s: 0.0,
        season_particles: false,
        season_particle_anchor: None,
        season_particle_weights: [0.0; 3],
        scene,
        outdoor,
        default_pose,
        time_of_day,
        hour: time_of_day.default_hour(),
        continuous_clock: false,
        day_cycle: agf_assets::world::DayCycleDesc::default(),
        environment,
        lighting_ext: SceneLightingExt {
            lights,
            atmosphere: atm,
        },
        post_fx,
        base_vfx,
        hero_start_uv,
        windmills,
        wind_rotors: Vec::new(),
        cloth_flags: Vec::new(),
        rowboat,
        tree_range,
        village_lantern_spots,
        look: None,
        anchors,
        scatter: None,
        trees: None,
        forest: None,
        forest_shapes: 0,
        scatter_start: 0,
        scatter_eye: None,
        building_lods,
        flocks: Vec::new(),
        all_lights: Vec::new(),
        surface: agf_render::Surface::default(),
        clouds: Default::default(),
        actors: Vec::new(),
    };
    world.scatter_start = world.scene.shapes.len();
    if let Some(layer) = tree_layer {
        // Growth trees live in the per-camera tail (LOD chain + impostor cross-fade).
        let mut shapes = world.scene.shapes.to_vec();
        shapes.extend(layer.shapes(None));
        world.scene.shapes = Arc::from(shapes);
        world.trees = Some(Arc::new(layer));
    }
    world.animate(0.0);
    Ok(world)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rivervale_world_builds_terrain_water_32k_grass_and_village_props() -> Result<()> {
        let mut world = build_rivervale_world(TimeOfDay::Daylight)?;
        assert!(world.outdoor.terrain_vertices.len() > 35_000);
        assert!(!world.outdoor.water_indices.is_empty());
        assert!(world.outdoor.grass.len() >= 25_000, "got {} grass", world.outdoor.grass.len());
        assert!(world.scene.shapes.len() >= 100, "got {} shapes", world.scene.shapes.len());
        assert_eq!(world.windmills.len(), 2);
        assert!(world.rowboat.is_some());
        let before = Arc::as_ptr(&world.scene.shapes);
        world.animate(1.5);
        assert_ne!(before, Arc::as_ptr(&world.scene.shapes));
        world.set_time_of_day(TimeOfDay::GoldenHour);
        assert_eq!(world.time_of_day, TimeOfDay::GoldenHour);
        world.set_time_of_day(TimeOfDay::Night);
        assert_eq!(world.time_of_day, TimeOfDay::Night);
        assert!(world.outdoor.sky.night_factor > 0.9);
        assert!(world.outdoor.sky.star_intensity > 0.5);
        assert!(world.lighting_ext.atmosphere.sun_color[2] > world.lighting_ext.atmosphere.sun_color[0]);
        Ok(())
    }

    #[test]
    fn day_night_24h_ephemeris_continuity_celestials_lanterns_and_night_preset() {
        // TimeOfDay aliases, labels, 4-way cycle, hour classification, and clock formatting.
        for alias in ["night", "midnight", "starlight", "moonlit", "NIGHT"] {
            assert_eq!(TimeOfDay::parse(alias), TimeOfDay::Night);
        }
        assert_eq!(TimeOfDay::Night.label_zh(), "星夜月明");
        assert_eq!(TimeOfDay::Daylight.next(), TimeOfDay::GoldenHour);
        assert_eq!(TimeOfDay::GoldenHour.next(), TimeOfDay::Night);
        assert_eq!(TimeOfDay::Night.next(), TimeOfDay::MistyDawn);
        assert_eq!(TimeOfDay::MistyDawn.next(), TimeOfDay::Daylight);
        assert_eq!(TimeOfDay::from_hour(22.5), TimeOfDay::Night);
        assert_eq!(TimeOfDay::from_hour(20.5), TimeOfDay::Night);
        assert_eq!(TimeOfDay::from_hour(0.0), TimeOfDay::Night);
        assert_eq!(TimeOfDay::from_hour(4.9), TimeOfDay::Night);
        assert_eq!(TimeOfDay::from_hour(6.0), TimeOfDay::MistyDawn);
        assert_eq!(TimeOfDay::from_hour(12.0), TimeOfDay::Daylight);
        assert_eq!(TimeOfDay::from_hour(17.75), TimeOfDay::GoldenHour);
        assert_eq!(TimeOfDay::format_clock(22.5), "22:30");
        assert_eq!(TimeOfDay::format_clock(6.0), "06:00");
        assert_eq!(TimeOfDay::format_clock(24.0), "00:00");

        // Sample every 5 minutes across the full 24h cycle (288 slices): finite, normalized,
        // non-zero key light, and C1-smooth transitions without pops.
        let mut prev: Option<DayCycleEval> = None;
        for step in 0..288 {
            let h = step as f32 / 12.0;
            let e = eval_time_of_day_hours(h, 0.5, 1.0);
            let sun = Vec3::from(e.sun_dir);
            let moon = Vec3::from(e.moon_dir);
            let key = e.environment.sun_dir();
            assert!((sun.length() - 1.0).abs() < 1e-4, "sun unit at {h}h");
            assert!((moon.length() - 1.0).abs() < 1e-4, "moon unit at {h}h");
            assert!((key.length() - 1.0).abs() < 1e-4, "key light unit at {h}h");
            assert!(key.y > 0.05, "key light must stay above ground at {h}h: y={}", key.y);
            assert!(e.environment.illuminance.is_finite() && e.environment.illuminance > 0.0);
            assert!((0.0..=1.0).contains(&e.night_factor));
            assert!((0.0..=1.46).contains(&e.lantern_mult));
            if let Some(p) = prev {
                assert!(
                    (e.night_factor - p.night_factor).abs() < 0.10,
                    "night_factor jump at {h}h: {} -> {}",
                    p.night_factor,
                    e.night_factor
                );
                assert!(
                    (e.lantern_mult - p.lantern_mult).abs() < 0.12,
                    "lantern jump at {h}h: {} -> {}",
                    p.lantern_mult,
                    e.lantern_mult
                );
            }
            prev = Some(e);
        }

        // Midnight wrap-around continuity: 23.99h ≈ 0.01h.
        let before_mid = eval_time_of_day_hours(23.99, 0.5, 1.0);
        let after_mid = eval_time_of_day_hours(0.01, 0.5, 1.0);
        assert!(Vec3::from(before_mid.sun_dir).distance(Vec3::from(after_mid.sun_dir)) < 0.02);
        assert!(Vec3::from(before_mid.moon_dir).distance(Vec3::from(after_mid.moon_dir)) < 0.02);

        // Canonical checkpoints: dawn (06:00), noon (12:00), sunset (17:45), starry night (22:30).
        let dawn = eval_time_of_day_hours(6.0, 0.5, 1.0);
        let noon = eval_time_of_day_hours(12.0, 0.5, 1.0);
        let sunset = eval_time_of_day_hours(17.75, 0.5, 1.0);
        let night = eval_time_of_day_hours(22.5, 0.5, 1.0);
        let midnight = eval_time_of_day_hours(0.0, 0.5, 1.0);

        assert!(dawn.sun_altitude_deg > 1.0 && dawn.sun_altitude_deg < 10.0);
        assert!(noon.sun_altitude_deg > 50.0);
        assert_eq!(noon.night_factor, 0.0);
        assert_eq!(noon.lantern_mult, 0.0);
        assert!(sunset.sun_altitude_deg > 2.0 && sunset.sun_altitude_deg < 12.0);
        assert!(sunset.atmosphere.sun_color[0] > sunset.atmosphere.sun_color[2]);

        assert!(night.sun_altitude_deg < -30.0, "true solar altitude negative at night for window glow");
        assert!(night.moon_altitude_deg > 20.0, "moon elevated above horizon at 22:30");
        assert!(
            Vec3::from(night.sun_dir).dot(Vec3::from(night.moon_dir)) < -0.8,
            "moon travels opposite celestial arc to sun"
        );
        assert_eq!(night.night_factor, 1.0);
        assert!(night.use_moon_key);
        assert!(night.lantern_mult >= 1.44);
        assert!(night.sky.star_intensity >= 0.99);
        assert!(night.sky.moon_intensity > 0.7);
        assert!(night.atmosphere.sun_color[2] > night.atmosphere.sun_color[0]);
        assert!(midnight.moon_altitude_deg > 25.0);

        // Default legacy presets stay strictly night-default for 0-px / digest parity.
        for tod in [TimeOfDay::Daylight, TimeOfDay::GoldenHour, TimeOfDay::MistyDawn] {
            assert!(lighting_preset(tod).1.is_night_default());
        }
    }

    #[test]
    fn day_cycle_advance_wraps_cleanly_across_midnight() {
        let mut world = RivervaleWorld::bare(
            OutdoorScene::default(),
            [-64.0, -64.0, 64.0, 64.0],
            TimeOfDay::Daylight,
            crate::world_builder::WorldLook::default(),
        );
        // Disabled by default: advance_day_cycle is a no-op.
        assert!(!world.advance_day_cycle(10.0));
        assert_eq!(world.hour, 12.0);
        assert!(!world.continuous_clock);

        world.set_hour(23.5);
        assert_eq!(world.time_of_day, TimeOfDay::Night);
        assert!(world.continuous_clock);
        assert!(world.outdoor.sky.night_factor > 0.95);

        // 240s per 24h => 10s = +1.0 hour (23.5 -> 0.5).
        world.set_day_cycle(240.0);
        assert!(world.advance_day_cycle(10.0));
        assert!((world.hour - 0.5).abs() < 1e-4, "expected 0.5, got {}", world.hour);
        assert_eq!(world.time_of_day, TimeOfDay::Night);
    }
}

/// The village trees as a growth-tree layer: each placed tree keeps its position, scale and
/// tint, takes a variant of its slot's species, and turns its local +X (the phototropism side)
/// toward the open side (away from nearby trees and buildings).
fn village_tree_layer(
    placed: &[Shape],
    slots: &[(&'static str, usize)],
    species: &HashMap<String, Arc<crate::tree_species::Species>>,
    anchors: &PatchAnchors,
) -> crate::world_scatter::ScatterLayer {
    use crate::world_scatter::{ScatterItem, ScatterLayer};
    let mut layer = ScatterLayer::default();
    let mut names: Vec<&String> = species.keys().collect();
    names.sort();
    let mut base: HashMap<&str, usize> = HashMap::new();
    for name in names {
        base.insert(name.as_str(), layer.groups.len());
        layer.groups.extend(species[name].groups());
    }
    let pos: Vec<Vec3> = placed.iter().map(|s| s.placement.model.w_axis.truncate()).collect();
    for (i, sh) in placed.iter().enumerate() {
        let (slot, h) = slots[i];
        // Unmapped slots fall back to the summer species (or any mapped one).
        let key = if species.contains_key(slot) { slot } else if species.contains_key("summer") { "summer" } else { base.keys().next().copied().unwrap_or(slot) };
        let Some(sp) = species.get(key) else { continue };
        let group = base[key] + h % sp.variants.len();
        let p = pos[i];
        let scale = sh.placement.model.x_axis.truncate().length();
        let mut push = glam::Vec2::ZERO;
        for (j, q) in pos.iter().enumerate() {
            let d = glam::Vec2::new(p.x - q.x, p.z - q.z);
            if j != i && d.length_squared() < 100.0 {
                push += d / d.length_squared().max(1.0);
            }
        }
        for b in &anchors.buildings {
            let d = glam::Vec2::new(p.x - b.center[0], p.z - b.center[1]);
            if d.length_squared() < 225.0 {
                push += d * 1.5 / d.length_squared().max(1.0);
            }
        }
        let jitter = (hash_u32(h as u32 * 97 + 13) - 0.5) * 0.6;
        let yaw = if push.length() > 0.05 {
            (-push.y).atan2(push.x) + jitter
        } else {
            hash_u32(h as u32 * 19) * std::f32::consts::TAU
        };
        let model = Mat4::from_translation(p) * Mat4::from_rotation_y(yaw) * Mat4::from_scale(Vec3::splat(scale));
        layer.items.push(ScatterItem { group, model, pos: p, tint: sh.color });
    }
    layer
}
