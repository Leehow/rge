use super::*;
use super::terrain_chunks::{ChunkTerrain, TerrainChunkStats, TerrainHeightfield, TerrainSurfaceRule};
use glam::{Mat4, Vec3};
use std::hash::{Hash, Hasher};

/// Procedural atmospheric sky, drifting cumulus clouds, glowing sun disk,
/// 360° snow-capped alpine mountains, and valley aerial perspective haze.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OutdoorSky {
    pub zenith_color: [f32; 3],
    pub horizon_color: [f32; 3],
    pub sun_color: [f32; 3],
    pub sun_intensity: f32,
    pub cloud_coverage: f32,
    pub cloud_speed: f32,
    pub mountain_tint: [f32; 3],
    pub snow_tint: [f32; 3],
    pub mountain_height: f32,
    pub aerial_fog_density: f32,
    pub aerial_fog_start: f32,
    /// Angular radius (degrees) of a limb-darkened solar disc with a tight aureole; 0 keeps the
    /// legacy soft disc + corona.
    pub sun_disc_deg: f32,
    /// Opt-in night sky blend factor in `[0, 1]`; `0.0` leaves the legacy sky shader bit-identical.
    pub night_factor: f32,
    /// Procedural 3D starfield brightness multiplier (`0.0` when night is off).
    pub star_intensity: f32,
    /// Moon disc and halo brightness multiplier (`0.0` when night is off).
    pub moon_intensity: f32,
    /// Angular radius of the moon disc in degrees (`0.0` defaults to `1.35°` when night is active).
    pub moon_disc_deg: f32,
    /// World-space unit direction pointing toward the moon (default `[0.0, 1.0, 0.0]`).
    pub moon_dir: [f32; 3],
    /// Lunar phase in `[0, 1]` (`0.0`/`1.0` = new moon, `0.5` = full moon; default `0.5`).
    pub moon_phase: f32,
}

impl Default for OutdoorSky {
    fn default() -> Self {
        Self::daylight()
    }
}

impl OutdoorSky {
    /// Crisp alpine daylight with sunlit cumulus clouds and snow-capped peaks.
    pub fn daylight() -> Self {
        Self {
            zenith_color: [0.12, 0.34, 0.78],
            horizon_color: [0.62, 0.78, 0.94],
            sun_color: [1.0, 0.94, 0.80],
            sun_intensity: 12.0,
            cloud_coverage: 0.52,
            cloud_speed: 0.015,
            mountain_tint: [0.24, 0.30, 0.42],
            snow_tint: [0.92, 0.95, 1.0],
            mountain_height: 0.17,
            aerial_fog_density: 0.0085,
            aerial_fog_start: 26.0,
            sun_disc_deg: 0.0,
            night_factor: 0.0,
            star_intensity: 0.0,
            moon_intensity: 0.0,
            moon_disc_deg: 0.0,
            moon_dir: [0.0, 1.0, 0.0],
            moon_phase: 0.5,
        }
    }

    /// Warm late-afternoon golden hour with amber-rose horizon and glowing snowcaps.
    pub fn golden_hour() -> Self {
        Self {
            zenith_color: [0.09, 0.20, 0.52],
            horizon_color: [0.95, 0.56, 0.30],
            sun_color: [1.0, 0.72, 0.36],
            sun_intensity: 16.0,
            cloud_coverage: 0.48,
            cloud_speed: 0.012,
            mountain_tint: [0.24, 0.21, 0.34],
            snow_tint: [1.0, 0.80, 0.64],
            mountain_height: 0.18,
            aerial_fog_density: 0.010,
            aerial_fog_start: 22.0,
            sun_disc_deg: 0.0,
            night_factor: 0.0,
            star_intensity: 0.0,
            moon_intensity: 0.0,
            moon_disc_deg: 0.0,
            moon_dir: [0.0, 1.0, 0.0],
            moon_phase: 0.5,
        }
    }

    /// Soft misty alpine dawn with cool lavender-blue sky and denser valley haze.
    pub fn misty_dawn() -> Self {
        Self {
            zenith_color: [0.18, 0.28, 0.56],
            horizon_color: [0.76, 0.72, 0.78],
            sun_color: [1.0, 0.84, 0.68],
            sun_intensity: 9.0,
            cloud_coverage: 0.62,
            cloud_speed: 0.010,
            mountain_tint: [0.30, 0.34, 0.45],
            snow_tint: [0.96, 0.90, 0.92],
            mountain_height: 0.17,
            aerial_fog_density: 0.014,
            aerial_fog_start: 16.0,
            sun_disc_deg: 0.0,
            night_factor: 0.0,
            star_intensity: 0.0,
            moon_intensity: 0.0,
            moon_disc_deg: 0.0,
            moon_dir: [0.0, 1.0, 0.0],
            moon_phase: 0.5,
        }
    }

    /// Deep starry indigo night sky with moon disc, lunar phase, silver halo, and moonlit clouds.
    pub fn night() -> Self {
        Self {
            zenith_color: [0.0010, 0.0024, 0.0085],
            horizon_color: [0.0036, 0.0078, 0.020],
            sun_color: [0.54, 0.70, 1.0],
            sun_intensity: 0.0,
            cloud_coverage: 0.28,
            cloud_speed: 0.008,
            mountain_tint: [0.007, 0.011, 0.022],
            snow_tint: [0.045, 0.068, 0.115],
            mountain_height: 0.21,
            aerial_fog_density: 0.0,
            aerial_fog_start: 48.0,
            sun_disc_deg: 0.0,
            night_factor: 1.0,
            star_intensity: 1.0,
            moon_intensity: 1.0,
            moon_disc_deg: 1.65,
            moon_dir: [-0.090, 0.378, -0.921],
            moon_phase: 0.52,
        }
    }

    /// True when all opt-in night-sky fields match the legacy default-OFF state.
    pub fn is_night_default(&self) -> bool {
        self.night_factor.to_bits() == 0.0f32.to_bits()
            && self.star_intensity.to_bits() == 0.0f32.to_bits()
            && self.moon_intensity.to_bits() == 0.0f32.to_bits()
            && self.moon_disc_deg.to_bits() == 0.0f32.to_bits()
            && self.moon_dir.map(f32::to_bits)
                == [0.0f32.to_bits(), 1.0f32.to_bits(), 0.0f32.to_bits()]
            && self.moon_phase.to_bits() == 0.5f32.to_bits()
    }
}

/// Animated Fresnel-reflective river/lake water settings.
///
/// `ssr` and `refraction` (docs/08 §8.3b item 5) are screen-space effects that need the realism
/// prepass depth and a copy of the scene colour taken before water is drawn; both default to off
/// and then the water shades exactly as before (procedural body colour, sky reflection).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OutdoorWater {
    pub level: f32,
    pub shallow_color: [f32; 3],
    pub deep_color: [f32; 3],
    pub wave_strength: f32,
    pub wave_speed: f32,
    pub foam_depth: f32,
    pub reflection_strength: f32,
    /// Screen-space reflections of the scene in the water; misses fall back to the sky (sky IBL
    /// prefiltered cube when enabled, else the analytic sky).
    pub ssr: bool,
    /// Ray-march steps (clamped to 4..=64) before a 5-step binary refinement.
    pub ssr_steps: u32,
    /// Longest reflection ray in metres; hits fade out over the last 40 %.
    pub ssr_max_distance_m: f32,
    /// Depth thickness an occluder in the depth buffer is assumed to have (metres).
    pub ssr_thickness_m: f32,
    /// Refraction of the scene below the surface with Beer-Lambert absorption by water depth
    /// (from the prepass depth) instead of the procedural shallow/deep body colour.
    pub refraction: bool,
    /// Lateral shift of the refracted lookup in metres per unit wave-normal tilt per metre of
    /// water depth (capped at 2 m of depth).
    pub refraction_strength: f32,
    /// Linear extinction per metre of view path through the water, per RGB channel.
    pub absorption: [f32; 3],
    /// Linear in-scattered colour that light converges to in deep water (sun-lit).
    pub scatter_color: [f32; 3],
}

impl Default for OutdoorWater {
    fn default() -> Self {
        Self {
            level: 0.0,
            shallow_color: [0.06, 0.36, 0.38],
            deep_color: [0.02, 0.13, 0.28],
            wave_strength: 0.22,
            wave_speed: 1.0,
            foam_depth: 0.55,
            reflection_strength: 0.95,
            ssr: false,
            ssr_steps: 28,
            ssr_max_distance_m: 80.0,
            ssr_thickness_m: 0.6,
            refraction: false,
            refraction_strength: 0.12,
            absorption: [0.45, 0.12, 0.08],
            scatter_color: [0.02, 0.09, 0.10],
        }
    }
}

/// Multi-biome rolling terrain vertex.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct TerrainVertex {
    pub pos: [f32; 3],
    pub normal: [f32; 3],
    /// `[grass, road_cobble, sand_shore, forest_litter]`
    pub weights: [f32; 4],
    /// `[height_above_water, ao, wetness, macro_var]`
    pub extra: [f32; 4],
}

/// Animated river/lake water surface vertex.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct WaterVertex {
    pub pos: [f32; 3],
    /// `water_level - terrain_height`, clamped `>= 0`.
    pub depth: f32,
    /// Approximate distance in meters to the nearest shoreline.
    pub shore_dist: f32,
    /// Flow direction and speed in XZ.
    pub flow: [f32; 2],
    /// `0..1` calm cove probability for procedural floating water lilies.
    pub lily_mask: f32,
}

/// Opt-in spline ribbon vertex; ordinary water never uploads this type.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct RiverWaterVertex {
    pub pos: [f32; 3],
    pub depth: f32,
    /// Negative on the landward wet lip.
    pub shore_dist: f32,
    pub flow: [f32; 2],
    /// 1 + rapid intensity, or 3 + wake mask when directional cues are enabled.
    pub river: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RiverWaterMesh {
    pub vertices: Vec<RiverWaterVertex>,
    /// Indices local to this ribbon, not the ordinary water mesh.
    pub indices: Vec<u32>,
}

/// GPU-instanced wind-swaying botanical tuft (`meadow`, `reed`, `barley`, `wildflower`).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct GrassInstance {
    /// `[x, y, z, scale]`
    pub pos_scale: [f32; 4],
    /// `[yaw_rad, kind_0_meadow_1_reed_2_barley_3_flower, hue_var, height_scale]`
    pub yaw_kind_var: [f32; 4],
}

/// Scanned terrain material layers, all square and equally sized, in the fixed order
/// `[grass, road, sand, forest litter, rock]`. `arm` packs occlusion/roughness/metal (glTF ORM).
/// When absent the terrain shader keeps its procedural biomes.
#[derive(Clone, Debug)]
pub struct TerrainLayers {
    pub albedo: Vec<Arc<agf_core::mesh::Image>>,
    pub normal: Vec<Arc<agf_core::mesh::Image>>,
    pub arm: Vec<Arc<agf_core::mesh::Image>>,
    /// Physical tile size in metres per layer.
    pub world_size_m: [f32; 5],
    /// Use the rock layer's metre scale and near-field de-tiling.
    pub bedrock: bool,
    /// Opt-in cliff fade. xy = anchor world xz metres, z = full-rock radius,
    /// w = soil radius. `w <= z` leaves the slope rule unchanged.
    pub bedrock_keep: [f32; 4],
}
impl PartialEq for TerrainLayers {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}
pub const TERRAIN_LAYER_COUNT: usize = 5;

/// Equirectangular HDRI sky background (SKY-HDRI): `Rgba16Float` pixel payload, yaw/pitch
/// alignment, radiance scale (engine units = nits / 10000), and luminance-normalised
/// upper-hemisphere ambient tint factor.
#[derive(Debug)]
pub struct SkyHdri {
    pub width: u32,
    pub height: u32,
    /// Packed `Rgba16Float` little-endian bytes (`width * height * 8`).
    pub rgba16f: Vec<u8>,
    /// Stable content identity (e.g. SHA-256 of source `.hdr`).
    pub digest: [u8; 32],
    /// Yaw rotation around +Y (radians, engine azimuth sign).
    pub yaw_rad: f32,
    /// Vertical pitch offset (radians).
    pub vertical_offset_rad: f32,
    /// Linear scale applied to sampled HDRI radiance (engine units).
    pub radiance_scale: f32,
    /// Luminance-normalised chromaticity tint factor derived from the HDRI upper-hemisphere mean.
    pub ambient_tint: [f32; 3],
    /// Whether `ambient_tint` is applied to the sky IBL upper hemisphere.
    pub ambient_tint_enabled: bool,
}

impl PartialEq for SkyHdri {
    fn eq(&self, other: &Self) -> bool {
        self.width == other.width
            && self.height == other.height
            && self.digest == other.digest
            && self.rgba16f.len() == other.rgba16f.len()
            && self.yaw_rad.to_bits() == other.yaw_rad.to_bits()
            && self.vertical_offset_rad.to_bits() == other.vertical_offset_rad.to_bits()
            && self.radiance_scale.to_bits() == other.radiance_scale.to_bits()
            && self.ambient_tint.map(f32::to_bits) == other.ambient_tint.map(f32::to_bits)
            && self.ambient_tint_enabled == other.ambient_tint_enabled
    }
}

/// Partitioned byte slice emitted by [`OutdoorScene::digest_partitioned_into`].
#[derive(Clone, Copy, Debug)]
pub enum OutdoorDigestChunk<'a> {
    /// Near-field / scene-global payload (hashed into both `outdoor` and `near_outdoor`).
    Near(&'a [u8]),
    /// Far-ring-only payload (hashed into `outdoor` and `ring`).
    Ring(&'a [u8]),
    /// Legacy single byte slice whose prefix `..near_len` belongs to `near_outdoor` and whose
    /// suffix `near_len..` belongs to `ring` (far-ring water appended to `water_vertices` /
    /// `water_indices`). Hashing `whole` as one length-prefixed record keeps legacy
    /// `world_digest` bit-identical while keeping far-ring water out of `near_outdoor`.
    Split { whole: &'a [u8], near_len: usize },
}

/// Complete open-world outdoor landscape payload attached to `Renderer`.
#[derive(Clone, Debug, PartialEq)]
pub struct OutdoorScene {
    pub sky: OutdoorSky,
    /// Optional equirectangular HDRI visible sky background + upper-hemisphere ambient tint.
    pub sky_hdri: Option<Arc<SkyHdri>>,
    pub water: OutdoorWater,
    pub wind_strength: f32,
    pub wind_dir: [f32; 2],
    pub wind: Option<agf_core::wind::WindField>,
    pub terrain_vertices: Vec<TerrainVertex>,
    pub terrain_indices: Vec<u32>,
    pub water_vertices: Vec<WaterVertex>,
    pub water_indices: Vec<u32>,
    /// Optional `(near_vertices, near_indices)` prefix lengths partitioning `water_vertices` and
    /// `water_indices` between near-field (+ patch) water and appended far-ring water for
    /// [`Self::digest_partitioned_into`]. `None` when no far-ring water grid is appended.
    pub water_near_counts: Option<(usize, usize)>,
    /// Optional spline ribbon, drawn after regular water with its own vertex interface.
    pub river_water: Option<RiverWaterMesh>,
    pub grass: Vec<GrassInstance>,
    pub terrain_layers: Option<Arc<TerrainLayers>>,
    /// Chunked (CDLOD) heightfield terrain. When present it replaces the triangle mesh
    /// (`terrain_vertices`/`terrain_indices`) for drawing and shadow casting, unless the field
    /// sets `mesh_hole`: then the mesh is drawn inside that rect and the chunks around it.
    pub heightfield: Option<Arc<TerrainHeightfield>>,
    /// Impostor tier of the world-scale forest (P-14); its tiles stream with the camera.
    pub forest: Option<Arc<crate::forest::ForestLayer>>,
    /// Opt-in GPU compute grass scatter configuration (`None` = default OFF, legacy CPU grass).
    pub gpu_grass: Option<super::gpu_scatter::GpuGrassParams>,
    pub revision: u64,
}

/// Digest adapter preserving the pre-night-sky `Debug` layout of [`OutdoorSky`] while opt-in
/// night fields stay at default-OFF, and hashing all night fields whenever active.
struct OutdoorSkyDigest<'a>(&'a OutdoorSky);

impl std::fmt::Debug for OutdoorSkyDigest<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let OutdoorSky {
            zenith_color,
            horizon_color,
            sun_color,
            sun_intensity,
            cloud_coverage,
            cloud_speed,
            mountain_tint,
            snow_tint,
            mountain_height,
            aerial_fog_density,
            aerial_fog_start,
            sun_disc_deg,
            night_factor,
            star_intensity,
            moon_intensity,
            moon_disc_deg,
            moon_dir,
            moon_phase,
        } = self.0;
        let mut d = f.debug_struct("OutdoorSky");
        d.field("zenith_color", zenith_color)
            .field("horizon_color", horizon_color)
            .field("sun_color", sun_color)
            .field("sun_intensity", sun_intensity)
            .field("cloud_coverage", cloud_coverage)
            .field("cloud_speed", cloud_speed)
            .field("mountain_tint", mountain_tint)
            .field("snow_tint", snow_tint)
            .field("mountain_height", mountain_height)
            .field("aerial_fog_density", aerial_fog_density)
            .field("aerial_fog_start", aerial_fog_start)
            .field("sun_disc_deg", sun_disc_deg);
        if !self.0.is_night_default() {
            d.field("night_factor", night_factor)
                .field("star_intensity", star_intensity)
                .field("moon_intensity", moon_intensity)
                .field("moon_disc_deg", moon_disc_deg)
                .field("moon_dir", moon_dir)
                .field("moon_phase", moon_phase);
        }
        d.finish()
    }
}

/// Digest adapter preserving the pre-eng-rock / pre-far-terrain `Debug` layout of
/// [`TerrainSurfaceRule`] while opt-in fields stay off / at their defaults, and hashing each
/// opt-in group whenever it is active.
struct TerrainSurfaceRuleDigest<'a>(&'a TerrainSurfaceRule);

impl std::fmt::Debug for TerrainSurfaceRuleDigest<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let TerrainSurfaceRule {
            sand_above_water_m,
            sand_fade_m,
            rock_normal_y,
            snow,
            rock_above_m,
            rock_slope_noise_deg,
            rock_noise_scale_m,
            edge_softness,
            height_blend,
            far_material,
        } = self.0;
        let def = TerrainSurfaceRule::default();
        let mut d = f.debug_struct("TerrainSurfaceRule");
        d.field("sand_above_water_m", sand_above_water_m)
            .field("sand_fade_m", sand_fade_m)
            .field("rock_normal_y", rock_normal_y)
            .field("snow", snow)
            .field("rock_above_m", rock_above_m);
        if rock_slope_noise_deg.to_bits() != def.rock_slope_noise_deg.to_bits()
            || rock_noise_scale_m.to_bits() != def.rock_noise_scale_m.to_bits()
            || edge_softness.to_bits() != def.edge_softness.to_bits()
            || *height_blend != def.height_blend
        {
            d.field("rock_slope_noise_deg", rock_slope_noise_deg)
                .field("rock_noise_scale_m", rock_noise_scale_m)
                .field("edge_softness", edge_softness)
                .field("height_blend", height_blend);
        }
        if far_material.enabled {
            d.field("far_material", far_material);
        }
        d.finish()
    }
}

impl OutdoorScene {
    /// Feed every input of this scene to `feed` in a fixed order (world-cache equivalence
    /// digests, docs/09 start-up). `image` is called for each texture so the caller can memoize.
    pub fn digest_into(&self, feed: &mut dyn FnMut(&[u8]), image: &mut dyn FnMut(&Arc<agf_core::mesh::Image>)) {
        self.digest_partitioned_into(
            &mut |chunk| match chunk {
                OutdoorDigestChunk::Near(bytes)
                | OutdoorDigestChunk::Ring(bytes)
                | OutdoorDigestChunk::Split { whole: bytes, .. } => feed(bytes),
            },
            image,
        );
    }

    /// Same legacy byte stream as `digest_into`, tagged so callers can split near-field content
    /// from far-ring terrain and far-ring water without changing the legacy `outdoor` / `all` hash.
    pub fn digest_partitioned_into(
        &self,
        feed: &mut dyn FnMut(OutdoorDigestChunk<'_>),
        image: &mut dyn FnMut(&Arc<agf_core::mesh::Image>),
    ) {
        use OutdoorDigestChunk as Chunk;
        // Keep every field in its original position in the legacy stream.
        feed(Chunk::Near(
            format!(
                "{:?}|{:?}|{}|{:?}",
                OutdoorSkyDigest(&self.sky),
                self.water,
                self.wind_strength,
                self.wind_dir
            )
            .as_bytes(),
        ));
        if let Some(wind) = self.wind {
            feed(Chunk::Near(&wind.state_hash().to_le_bytes()));
        }
        if let Some(h) = &self.sky_hdri {
            feed(Chunk::Near(&h.digest));
            feed(Chunk::Near(
                format!(
                    "hdri {}x{} {} {} {} {:?} {}",
                    h.width, h.height, h.yaw_rad, h.vertical_offset_rad, h.radiance_scale, h.ambient_tint, h.ambient_tint_enabled
                )
                .as_bytes(),
            ));
        }
        feed(Chunk::Near(bytemuck::cast_slice(&self.terrain_vertices)));
        feed(Chunk::Near(bytemuck::cast_slice(&self.terrain_indices)));
        let water_verts_bytes: &[u8] = bytemuck::cast_slice(&self.water_vertices);
        let water_indices_bytes: &[u8] = bytemuck::cast_slice(&self.water_indices);
        if let Some((near_v, near_i)) = self.water_near_counts {
            let near_v_bytes = near_v.min(self.water_vertices.len()) * std::mem::size_of::<WaterVertex>();
            let near_i_bytes = near_i.min(self.water_indices.len()) * std::mem::size_of::<u32>();
            feed(Chunk::Split { whole: water_verts_bytes, near_len: near_v_bytes });
            feed(Chunk::Split { whole: water_indices_bytes, near_len: near_i_bytes });
        } else {
            feed(Chunk::Near(water_verts_bytes));
            feed(Chunk::Near(water_indices_bytes));
        }
        if let Some(river) = &self.river_water {
            feed(Chunk::Near(b"river_water"));
            feed(Chunk::Near(bytemuck::cast_slice(&river.vertices)));
            feed(Chunk::Near(bytemuck::cast_slice(&river.indices)));
        }
        feed(Chunk::Near(bytemuck::cast_slice(&self.grass)));
        if let Some(l) = &self.terrain_layers {
            feed(Chunk::Near(format!("layers {:?}", l.world_size_m).as_bytes()));
            if l.bedrock {
                feed(Chunk::Near(b"world-projected-bedrock"));
            }
            for img in l.albedo.iter().chain(&l.normal).chain(&l.arm) {
                image(img);
            }
        }
        if let Some(h) = &self.heightfield {
            feed(Chunk::Near(
                format!(
                    "hf {} {} {:?} {:?} {:?} {:?}",
                    h.size_m,
                    h.resolution,
                    h.origin,
                    h.mesh_hole,
                    TerrainSurfaceRuleDigest(&h.surface),
                    h.lod
                )
                .as_bytes(),
            ));
            feed(Chunk::Near(bytemuck::cast_slice(&h.heights)));
            if let Some(wet) = &h.river_wetness {
                feed(Chunk::Near(&wet.level_m.to_le_bytes()));
                feed(Chunk::Near(&wet.mask));
            }
            if let Some(r) = &h.far_ring {
                feed(Chunk::Ring(format!("ring {} {}", r.size_m, r.resolution).as_bytes()));
                feed(Chunk::Ring(bytemuck::cast_slice(&r.heights)));
            }
        }
        if let Some(gg) = &self.gpu_grass {
            gg.digest_into(&mut |bytes| feed(Chunk::Near(bytes)));
        }
    }
}

impl Default for OutdoorScene {
    fn default() -> Self {
        Self {
            sky: OutdoorSky::default(),
            sky_hdri: None,
            water: OutdoorWater::default(),
            wind_strength: 0.45,
            wind_dir: [0.85, 0.52],
            wind: None,
            terrain_vertices: Vec::new(),
            terrain_indices: Vec::new(),
            water_vertices: Vec::new(),
            water_indices: Vec::new(),
            water_near_counts: None,
            river_water: None,
            grass: Vec::new(),
            terrain_layers: None,
            heightfield: None,
            forest: None,
            gpu_grass: None,
            revision: 0,
        }
    }
}

impl OutdoorScene {
    pub(crate) fn state_hash(&self, ptr: usize) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        ptr.hash(&mut h);
        self.revision.hash(&mut h);
        self.terrain_vertices.len().hash(&mut h);
        self.terrain_indices.len().hash(&mut h);
        self.water_vertices.len().hash(&mut h);
        self.water_indices.len().hash(&mut h);
        if let Some(river) = &self.river_water {
            river.vertices.len().hash(&mut h);
            river.indices.len().hash(&mut h);
        }
        self.grass.len().hash(&mut h);
        if let Some(gg) = &self.gpu_grass {
            true.hash(&mut h);
            gg.state_hash(&mut h);
        } else {
            false.hash(&mut h);
        }
        self.terrain_layers
            .as_ref()
            .map_or(0, |l| Arc::as_ptr(l) as usize)
            .hash(&mut h);
        self.heightfield
            .as_ref()
            .map_or(0, |f| Arc::as_ptr(f) as usize)
            .hash(&mut h);
        let s = &self.sky;
        for v in s
            .zenith_color
            .into_iter()
            .chain(s.horizon_color)
            .chain(s.sun_color)
            .chain(s.mountain_tint)
            .chain(s.snow_tint)
            .chain([
                s.sun_intensity,
                s.cloud_coverage,
                s.cloud_speed,
                s.mountain_height,
                s.aerial_fog_density,
                s.aerial_fog_start,
                s.sun_disc_deg,
                s.night_factor,
                s.star_intensity,
                s.moon_intensity,
                s.moon_disc_deg,
                s.moon_phase,
            ])
            .chain(s.moon_dir)
        {
            v.to_bits().hash(&mut h);
        }
        let w = &self.water;
        for v in w
            .shallow_color
            .into_iter()
            .chain(w.deep_color)
            .chain([
                w.level,
                w.wave_strength,
                w.wave_speed,
                w.foam_depth,
                w.reflection_strength,
                w.ssr_max_distance_m,
                w.ssr_thickness_m,
                w.refraction_strength,
                w.absorption[0],
                w.absorption[1],
                w.absorption[2],
                w.scatter_color[0],
                w.scatter_color[1],
                w.scatter_color[2],
                self.wind_strength,
                self.wind_dir[0],
                self.wind_dir[1],
            ])
        {
            v.to_bits().hash(&mut h);
        }
        [w.ssr, w.refraction].hash(&mut h);
        w.ssr_steps.hash(&mut h);
        if let Some(hd) = &self.sky_hdri {
            hd.digest.hash(&mut h);
            hd.width.hash(&mut h);
            hd.height.hash(&mut h);
            hd.ambient_tint_enabled.hash(&mut h);
            for v in [hd.yaw_rad, hd.vertical_offset_rad, hd.radiance_scale]
                .into_iter()
                .chain(hd.ambient_tint)
            {
                v.to_bits().hash(&mut h);
            }
        }
        h.finish()
    }

    /// Total triangles from both independently indexed water meshes.
    pub fn water_triangle_count(&self) -> usize {
        self.water_indices.len() / 3
            + self.river_water.as_ref().map_or(0, |river| river.indices.len() / 3)
    }

    /// True when the water asks for screen-space reflection or refraction and has geometry.
    pub(crate) fn wants_water_screen(&self) -> bool {
        self.river_water
            .as_ref()
            .is_some_and(|river| !river.vertices.is_empty() && !river.indices.is_empty())
            || ((self.water.ssr || self.water.refraction)
                && !self.water_vertices.is_empty()
                && !self.water_indices.is_empty())
    }
}

#[repr(C, align(16))]
#[derive(Clone, Copy, PartialEq, Pod, Zeroable)]
struct OutdoorUniformsGpu {
    inv_view_proj: [f32; 16],
    cam_pos_time: [f32; 4],
    zenith_sunint: [f32; 4],
    horizon_cov: [f32; 4],
    suncol_cspeed: [f32; 4],
    mtn_mheight: [f32; 4],
    snow_fogdens: [f32; 4],
    shallow_wlevel: [f32; 4],
    deep_wstr: [f32; 4],
    water_wind: [f32; 4],
    wind_fogstart: [f32; 4],
    /// 1 / tile size (m) for grass, road, sand, forest.
    layer_scale_a: [f32; 4],
    /// x = 1 / rock tile size, y = layers bound (1/0), z = sun disc degrees, w = bedrock (1/0).
    layer_scale_b: [f32; 4],
    /// x = SSR on (1/0), y = steps, z = max distance m, w = thickness m.
    water_ssr: [f32; 4],
    /// x = refraction on (1/0), y = strength.
    water_refr: [f32; 4],
    /// rgb = absorption per metre.
    water_absorb: [f32; 4],
    /// rgb = scatter colour.
    water_scatter: [f32; 4],
    /// Physically based atmosphere (docs/08 §8.3o): rgb = sun above the atmosphere (engine
    /// units), w = on; zero = analytic sky.
    atmos_sun: [f32; 4],
    /// rgb = direct sun at the camera (colour × illuminance), w = solar-disc radiance cap.
    atmos_ground: [f32; 4],
    /// x = camera radius, y = planet radius (m), z = solar-disc angular radius (rad).
    atmos_geo: [f32; 4],
    /// Equirectangular HDRI sky (SKY-HDRI): x = enabled (1/0), y = yaw_rad, z = vertical_offset_rad, w = radiance_scale.
    hdri_params: [f32; 4],
    /// Equirectangular HDRI sky-ambient tint: rgb = luminance-normalised upper-hemisphere tint, w = enabled (1/0).
    hdri_tint: [f32; 4],
    /// Opt-in cliff fade. xy = anchor world xz, z = full-rock radius, w = soil radius.
    /// `w <= z` disables it. Written from [`TerrainLayers::bedrock_keep`].
    bedrock_keep: [f32; 4],
    /// Opt-in night sky parameters: `[star_intensity, moon_intensity, moon_disc_rad, night_factor]`.
    /// Strictly `[0.0; 4]` when `night_factor <= 0.0` (all legacy presets).
    night_sky: [f32; 4],
    /// Opt-in moon direction and lunar phase: `[moon_dir.x, moon_dir.y, moon_dir.z, moon_phase]`.
    /// Strictly `[0.0; 4]` when `night_factor <= 0.0`.
    moon_dir_phase: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GrassBladeVertex {
    local_pos: [f32; 3],
    local_normal: [f32; 3],
    uv_height: [f32; 2],
}

const _: () = {
    assert!(size_of::<TerrainVertex>() == 56);
    assert!(std::mem::offset_of!(TerrainVertex, normal) == 12);
    assert!(std::mem::offset_of!(TerrainVertex, weights) == 24);
    assert!(std::mem::offset_of!(TerrainVertex, extra) == 40);

    assert!(size_of::<WaterVertex>() == 32);
    assert!(std::mem::offset_of!(WaterVertex, depth) == 12);
    assert!(std::mem::offset_of!(WaterVertex, shore_dist) == 16);
    assert!(std::mem::offset_of!(WaterVertex, flow) == 20);
    assert!(std::mem::offset_of!(WaterVertex, lily_mask) == 28);
    assert!(size_of::<RiverWaterVertex>() == 32);
    assert!(std::mem::offset_of!(RiverWaterVertex, depth) == 12);
    assert!(std::mem::offset_of!(RiverWaterVertex, shore_dist) == 16);
    assert!(std::mem::offset_of!(RiverWaterVertex, flow) == 20);
    assert!(std::mem::offset_of!(RiverWaterVertex, river) == 28);

    assert!(size_of::<GrassInstance>() == 32);
    assert!(std::mem::offset_of!(GrassInstance, yaw_kind_var) == 16);

    assert!(size_of::<GrassBladeVertex>() == 32);
    assert!(std::mem::offset_of!(GrassBladeVertex, local_normal) == 12);
    assert!(std::mem::offset_of!(GrassBladeVertex, uv_height) == 24);

    // 4 (mat4) + 24 vec4. The last two vec4s are night_sky and moon_dir_phase.
    assert!(size_of::<OutdoorUniformsGpu>() == 448);
};

const TERRAIN_ATTRS: [w::VertexAttribute; 4] = w::vertex_attr_array![
    0 => Float32x3,
    1 => Float32x3,
    2 => Float32x4,
    3 => Float32x4,
];

const TERRAIN_SHADOW_ATTRS: [w::VertexAttribute; 1] = w::vertex_attr_array![
    0 => Float32x3,
];

const WATER_ATTRS: [w::VertexAttribute; 5] = w::vertex_attr_array![
    0 => Float32x3,
    1 => Float32,
    2 => Float32,
    3 => Float32x2,
    4 => Float32,
];

const GRASS_VERT_ATTRS: [w::VertexAttribute; 3] = w::vertex_attr_array![
    0 => Float32x3,
    1 => Float32x3,
    2 => Float32x2,
];

const GRASS_INST_ATTRS: [w::VertexAttribute; 2] = w::vertex_attr_array![
    3 => Float32x4,
    4 => Float32x4,
];

/// Static 3-crossed-blade curved tuft mesh (0° / 60° / 120°, 3 height segments each = 18 triangles).
fn build_grass_tuft_mesh() -> (Vec<GrassBladeVertex>, Vec<u16>) {
    let mut verts = Vec::with_capacity(24);
    let mut indices = Vec::with_capacity(54);

    let blade_angles = [0.0f32, std::f32::consts::FRAC_PI_3, 2.0 * std::f32::consts::FRAC_PI_3];
    let blade_heights = [1.00f32, 0.90, 1.08];
    let blade_offsets = [0.028f32, -0.025, 0.022];
    let blade_bends = [0.16f32, -0.14, 0.19];

    let rows: [(f32, f32); 4] = [
        (0.00, 0.068),
        (0.35, 0.056),
        (0.70, 0.032),
        (1.00, 0.003),
    ];

    for b in 0..3 {
        let base_v = verts.len() as u16;
        let angle = blade_angles[b];
        let (sa, ca) = angle.sin_cos();
        // Blade width axis along tangent, lean axis along outward normal
        let tangent = Vec3::new(ca, 0.0, sa);
        let normal_dir = Vec3::new(-sa, 0.0, ca);
        let h_scale = blade_heights[b];
        let rad_off = blade_offsets[b];
        let bend_amp = blade_bends[b];

        for &(t, half_w) in &rows {
            let y = t * h_scale;
            let bend = bend_amp * t * t;
            let center = normal_dir * (rad_off + bend) + Vec3::Y * y;
            let n = (normal_dir * (if bend_amp >= 0.0 { 0.45 } else { -0.45 }) + Vec3::Y * 0.89)
                .normalize();
            for &side in &[-1.0f32, 1.0f32] {
                let p = center + tangent * (side * half_w);
                verts.push(GrassBladeVertex {
                    local_pos: p.to_array(),
                    local_normal: n.to_array(),
                    uv_height: [side, t],
                });
            }
        }

        // 3 quads per blade -> 6 triangles per blade -> 18 triangles total
        for seg in 0..3u16 {
            let r0 = base_v + seg * 2;
            let r1 = r0 + 2;
            indices.extend_from_slice(&[r0, r0 + 1, r1, r0 + 1, r1 + 1, r1]);
        }
    }

    debug_assert_eq!(verts.len(), 24);
    debug_assert_eq!(indices.len(), 54);
    (verts, indices)
}

fn layers_bind_group(
    d: &w::Device,
    layout: &w::BindGroupLayout,
    views: &[w::TextureView; 3],
    sampler: &w::Sampler,
) -> w::BindGroup {
    d.create_bind_group(&w::BindGroupDescriptor {
        label: Some("terrain layers"),
        layout,
        entries: &[
            w::BindGroupEntry { binding: 0, resource: w::BindingResource::TextureView(&views[0]) },
            w::BindGroupEntry { binding: 1, resource: w::BindingResource::TextureView(&views[1]) },
            w::BindGroupEntry { binding: 2, resource: w::BindingResource::TextureView(&views[2]) },
            w::BindGroupEntry { binding: 3, resource: w::BindingResource::Sampler(sampler) },
        ],
    })
}

fn water_screen_group(
    d: &w::Device,
    layout: &w::BindGroupLayout,
    color: &w::TextureView,
    depth: &w::TextureView,
    sampler: &w::Sampler,
) -> w::BindGroup {
    d.create_bind_group(&w::BindGroupDescriptor {
        label: Some("water screen inputs"),
        layout,
        entries: &[
            w::BindGroupEntry { binding: 4, resource: w::BindingResource::TextureView(color) },
            w::BindGroupEntry { binding: 5, resource: w::BindingResource::TextureView(depth) },
            w::BindGroupEntry { binding: 6, resource: w::BindingResource::Sampler(sampler) },
        ],
    })
}

fn sky_hdri_group(
    d: &w::Device,
    layout: &w::BindGroupLayout,
    tex: &w::TextureView,
    sampler: &w::Sampler,
) -> w::BindGroup {
    d.create_bind_group(&w::BindGroupDescriptor {
        label: Some("outdoor sky hdri bg"),
        layout,
        entries: &[
            w::BindGroupEntry { binding: 7, resource: w::BindingResource::TextureView(tex) },
            w::BindGroupEntry { binding: 8, resource: w::BindingResource::Sampler(sampler) },
        ],
    })
}

/// Nearest-stride downsample of packed `Rgba16Float` bytes when a device's `max_texture_dimension_2d`
/// is smaller than the source HDRI (e.g. an 8k HDRI on a 4k-limited adapter).
fn downsample_rgba16f_to_fit(src: &[u8], w: u32, h: u32, max_dim: u32) -> (u32, u32, Vec<u8>) {
    let mut step = 1u32;
    while w.div_ceil(step) > max_dim || h.div_ceil(step) > max_dim {
        step *= 2;
    }
    let dw = (w / step).max(1);
    let dh = (h / step).max(1);
    let mut out = Vec::with_capacity((dw as usize) * (dh as usize) * 8);
    for y in 0..dh {
        let sy = (y * step).min(h - 1) as usize;
        for x in 0..dw {
            let sx = (x * step).min(w - 1) as usize;
            let o = (sy * w as usize + sx) * 8;
            out.extend_from_slice(&src[o..o + 8]);
        }
    }
    (dw, dh, out)
}

struct UploadedWater {
    vertices: w::Buffer,
    indices: w::Buffer,
    index_count: u32,
}

impl UploadedWater {
    fn new(d: &w::Device, vertices: &[u8], indices: &[u32], label: &str) -> Option<Self> {
        if vertices.is_empty() || indices.is_empty() {
            return None;
        }
        Some(Self {
            vertices: d.create_buffer_init(&w::util::BufferInitDescriptor {
                label: Some(label),
                contents: vertices,
                usage: w::BufferUsages::VERTEX,
            }),
            indices: d.create_buffer_init(&w::util::BufferInitDescriptor {
                label: Some(label),
                contents: bytemuck::cast_slice(indices),
                usage: w::BufferUsages::INDEX,
            }),
            index_count: indices.len() as u32,
        })
    }
}

#[cfg(test)]
mod river_water_tests {
    use super::*;

    #[test]
    fn river_off_digest_feeds_one_original_water_buffer() {
        let water_vertices = vec![
            WaterVertex {
                pos: [1.0, 2.0, 3.0], depth: -0.0, shore_dist: 7.0,
                flow: [0.08, 0.11], lily_mask: 0.5,
            },
            WaterVertex {
                pos: [-2.0, 3.0, 5.0], depth: 2.0, shore_dist: 0.75,
                flow: [0.14, 0.22], lily_mask: 0.0,
            },
        ];
        let old_words = [1.0_f32, 2.0, 3.0, -0.0, 7.0, 0.08, 0.11, 0.5,
                         -2.0, 3.0, 5.0, 2.0, 0.75, 0.14, 0.22, 0.0];
        let old: &[u8] = bytemuck::cast_slice(&old_words);
        let mut scene = OutdoorScene { water_vertices, ..Default::default() };
        let chunks = |scene: &OutdoorScene| {
            let mut chunks = Vec::new();
            scene.digest_into(&mut |bytes| chunks.push(bytes.to_vec()), &mut |_| {});
            chunks
        };
        let off = chunks(&scene);
        assert_eq!(off.len(), 6, "OFF must not add any digest chunks");
        assert_eq!(off[3], old);
        assert!(!scene.wants_water_screen());
        scene.river_water = Some(RiverWaterMesh {
            vertices: vec![RiverWaterVertex {
                pos: [1.0, 2.0, 3.0],
                depth: 1.0,
                shore_dist: -0.25,
                flow: [1.0, 0.0],
                river: 3.5,
            }; 3],
            indices: vec![0, 1, 2],
        });
        let on = chunks(&scene);
        assert_eq!(on[3], old);
        assert_ne!(off, on);
        assert!(scene.wants_water_screen());
    }
}

struct UploadedOutdoor {
    scene: Arc<OutdoorScene>,
    revision: u64,
    terrain_vb: Option<w::Buffer>,
    terrain_ib: Option<w::Buffer>,
    terrain_index_count: u32,
    terrain_bounds: Option<[[f32; 3]; 2]>,
    water: Option<UploadedWater>,
    river_water: Option<UploadedWater>,
    grass_instances: Option<w::Buffer>,
    grass_count: u32,
    layers_bg: Option<w::BindGroup>,
}

pub(crate) struct OutdoorPass {
    sky_pipe: w::RenderPipeline,
    /// Renders one sky cube face (sky IBL bake source).
    sky_cube_pipe: w::RenderPipeline,
    terrain_prepass_pipe: w::RenderPipeline,
    terrain_pipe: lighting::ColorPipelines,
    enhanced_terrain_pipe: super::lazy::LazyPipeline<lighting::ColorPipelines>,
    terrain_shadow_pipe: w::RenderPipeline,
    water_pipe: lighting::ColorPipelines,
    /// Opaque-core pipeline (`blend: None`, `water_opaque_fs`) for refracting water (`blend_a >= 1.0`):
    /// avoids DX12 4x MSAA CROP blend-path sample collapse across shared water-triangle edges.
    water_opaque_pipe: lighting::ColorPipelines,
    /// Feather-edge pipeline (`ALPHA_BLENDING`, `water_edge_fs`) for refracting water (`blend_a < 1.0`):
    /// preserves exact per-sample MSAA destination blending along the 3 cm shore seam and fog-of-war.
    water_edge_pipe: lighting::ColorPipelines,
    flow_water_pipe: lighting::ColorPipelines,
    grass_pipe: lighting::ColorPipelines,
    camera_bg: w::BindGroup,
    shadow_camera_bg: [w::BindGroup; lighting::CASCADES],
    /// GI terrain bake (ADR-021): mesh terrain into the terrain map from above.
    gi_terrain_pipe: [super::lazy::LazyPipeline; 2],
    gi_camera_bg: [w::BindGroup; super::gi::GI_MAX_CASCADES],
    lighting_bg: w::BindGroup,
    uniforms_buf: w::Buffer,
    outdoor_bg: w::BindGroup,
    layers_layout: w::BindGroupLayout,
    layers_sampler: w::Sampler,
    /// 1x1 placeholder arrays bound when the scene has no scanned layers.
    dummy_layers_bg: w::BindGroup,
    sky_hdri_layout: w::BindGroupLayout,
    sky_hdri_sampler: w::Sampler,
    /// 1x1 placeholder texture bound when the scene has no HDRI sky.
    dummy_sky_hdri_bg: w::BindGroup,
    /// Cached GPU bind group for the currently uploaded HDRI (`digest`, `width`, `height`).
    uploaded_hdri: Option<([u8; 32], u32, u32, w::BindGroup)>,
    water_screen_layout: w::BindGroupLayout,
    water_screen_sampler: w::Sampler,
    /// Scene colour copy + prepass depth for water SSR/refraction (placeholders until set).
    water_screen_bg: w::BindGroup,
    grass_blade_vb: w::Buffer,
    grass_blade_ib: w::Buffer,
    grass_blade_index_count: u32,
    last_uniforms: Option<OutdoorUniformsGpu>,
    /// The volumetric cloud layer replaces the analytic sky's painted cumulus (coverage 0).
    pub hide_sky_clouds: bool,
    /// Coverage of the volumetric layer, baked into the sky IBL as painted cumulus while the
    /// layer hides them on screen (the fill sees the clouds; docs/08 §8.3c).
    pub ibl_cloud_coverage: f32,
    /// This frame's physically based atmosphere (None = analytic sky).
    pub(crate) atmos: Option<super::atmosphere::AtmosphereFrame>,
    uploaded: Option<UploadedOutdoor>,
    chunks: ChunkTerrain,
    gpu_scatter: Option<super::gpu_scatter::GpuScatterPass>,
    cache: Option<w::PipelineCache>,
    #[cfg(feature = "shader-hot")]
    hot_gpu_scatter_shader: Option<w::ShaderModule>,
    #[cfg(feature = "shader-hot")]
    camera_layout: w::BindGroupLayout,
    #[cfg(feature = "shader-hot")]
    outdoor_layout: w::BindGroupLayout,
    #[cfg(feature = "shader-hot")]
    samples: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WaterPipelineKind {
    LegacyBlended,
    OpaqueCore,
    FeatherEdge,
    FlowRiver,
}

impl WaterPipelineKind {
    fn label(self) -> &'static str {
        match self {
            Self::LegacyBlended => "outdoor water",
            Self::OpaqueCore => "outdoor water (opaque core)",
            Self::FeatherEdge => "outdoor water (feather edge)",
            Self::FlowRiver => "outdoor flowing river",
        }
    }

    fn vertex_entry(self) -> &'static str {
        match self {
            Self::FlowRiver => "river_water_vs",
            Self::LegacyBlended | Self::OpaqueCore | Self::FeatherEdge => "water_vs",
        }
    }

    fn vertex_stride(self) -> u64 {
        match self {
            Self::FlowRiver => size_of::<RiverWaterVertex>() as u64,
            Self::LegacyBlended | Self::OpaqueCore | Self::FeatherEdge => {
                size_of::<WaterVertex>() as u64
            }
        }
    }

    fn fragment_entry(self) -> &'static str {
        match self {
            Self::LegacyBlended => "water_fs",
            Self::OpaqueCore => "water_opaque_fs",
            Self::FeatherEdge => "water_edge_fs",
            Self::FlowRiver => "flow_water_fs",
        }
    }

    fn blend_state(self) -> Option<w::BlendState> {
        match self {
            Self::OpaqueCore => None,
            Self::LegacyBlended | Self::FeatherEdge | Self::FlowRiver => {
                Some(w::BlendState::ALPHA_BLENDING)
            }
        }
    }
}

fn use_refract_water_split(uniforms: Option<&OutdoorUniformsGpu>) -> bool {
    uniforms.is_some_and(|u| u.water_refr[0] > 0.5)
}

#[allow(clippy::too_many_arguments)]
fn water_pipeline(
    d: &w::Device,
    layout: &w::PipelineLayout,
    shader: &w::ShaderModule,
    multibounce: &super::shader_hot::LazyShader,
    samples: u32,
    kind: WaterPipelineKind,
    cache: Option<&w::PipelineCache>,
) -> lighting::ColorPipelines {
    let water_layout = w::VertexBufferLayout {
        array_stride: kind.vertex_stride(),
        step_mode: w::VertexStepMode::Vertex,
        attributes: &WATER_ATTRS,
    };
    lighting::ColorPipelines::new(
        d,
        w::RenderPipelineDescriptor {
            label: Some(kind.label()),
            layout: Some(layout),
            vertex: w::VertexState {
                module: shader,
                entry_point: Some(kind.vertex_entry()),
                buffers: &[Some(water_layout)],
                compilation_options: Default::default(),
            },
            primitive: w::PrimitiveState {
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(w::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(false),
                depth_compare: Some(w::CompareFunction::LessEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: w::MultisampleState {
                count: samples,
                ..Default::default()
            },
            fragment: Some(w::FragmentState {
                module: shader,
                entry_point: Some(kind.fragment_entry()),
                compilation_options: Default::default(),
                targets: &[Some(w::ColorTargetState {
                    format: LINEAR,
                    blend: kind.blend_state(),
                    write_mask: w::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache,
        },
        Some(multibounce),
    )
}

// Both variants use the same bind groups. Only an authored feature enables the
// extra shader code; default scenes do not compile a runtime material dispatch.
pub(super) fn terrain_compilation(enhanced: bool) -> w::PipelineCompilationOptions<'static> {
    w::PipelineCompilationOptions {
        constants: if enhanced { &[("TERRAIN_ENHANCED", 1.0)] } else { &[] },
        ..Default::default()
    }
}

#[allow(clippy::too_many_arguments)]
fn mesh_terrain_pipeline(
    d: &w::Device,
    shader: &w::ShaderModule,
    multibounce: &super::shader_hot::LazyShader,
    foliage_shaders: &super::foliage_light::Shaders,
    layout: &w::PipelineLayout,
    samples: u32,
    cache: Option<&w::PipelineCache>,
    enhanced: bool,
) -> lighting::ColorPipelines {
    let terrain_layout = w::VertexBufferLayout {
        array_stride: size_of::<TerrainVertex>() as u64,
        step_mode: w::VertexStepMode::Vertex,
        attributes: &TERRAIN_ATTRS,
    };

    lighting::ColorPipelines::new_with_foliage(
        d,
        w::RenderPipelineDescriptor {
            label: Some("outdoor terrain"),
            layout: Some(layout),
            vertex: w::VertexState {
                module: shader,
                entry_point: Some("terrain_vs"),
                buffers: &[Some(terrain_layout)],
                compilation_options: Default::default(),
            },
            primitive: w::PrimitiveState {
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(w::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(true),
                depth_compare: Some(w::CompareFunction::LessEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: w::MultisampleState {
                count: samples,
                ..Default::default()
            },
            fragment: Some(w::FragmentState {
                module: shader,
                entry_point: Some("terrain_fs"),
                compilation_options: terrain_compilation(enhanced),
                targets: &[Some(w::ColorTargetState {
                    format: LINEAR,
                    blend: None,
                    write_mask: w::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache,
        },
        Some(multibounce),
        Some(foliage_shaders),
    )
}

#[allow(clippy::too_many_arguments)]
fn mesh_terrain_colour(
    d: &w::Device,
    shader: &w::ShaderModule,
    multibounce: &super::shader_hot::LazyShader,
    foliage_shaders: &super::foliage_light::Shaders,
    layout: &w::PipelineLayout,
    samples: u32,
    cache: Option<&w::PipelineCache>,
) -> (
    lighting::ColorPipelines,
    super::lazy::LazyPipeline<lighting::ColorPipelines>,
) {
    let legacy = mesh_terrain_pipeline(
        d,
        shader,
        multibounce,
        foliage_shaders,
        layout,
        samples,
        cache,
        false,
    );
    let (d, shader, cache) = (d.clone(), shader.clone(), cache.cloned());
    let (multibounce, foliage_shaders, layout) =
        (multibounce.clone(), foliage_shaders.clone(), layout.clone());
    let enhanced = super::lazy::LazyPipeline::new("outdoor enhanced terrain", move || {
        mesh_terrain_pipeline(
            &d,
            &shader,
            &multibounce,
            &foliage_shaders,
            &layout,
            samples,
            cache.as_ref(),
            true,
        )
    });
    (legacy, enhanced)
}

fn mesh_terrain_gi(
    d: &w::Device,
    shader: &w::ShaderModule,
    layout: w::PipelineLayout,
    cache: Option<&w::PipelineCache>,
) -> [super::lazy::LazyPipeline; 2] {
    [false, true].map(|enhanced| {
        let (d, shader, layout, cache) = (d.clone(), shader.clone(), layout.clone(), cache.cloned());
        super::lazy::LazyPipeline::new("outdoor pipeline gi terrain", move || {
            super::gi::voxel_pipeline_with_fragment_constants(
                &d, &layout, &shader, "terrain_vs", "terrain_gi_fs",
                &[Some(w::VertexBufferLayout {
                    array_stride: size_of::<TerrainVertex>() as u64,
                    step_mode: w::VertexStepMode::Vertex,
                    attributes: &TERRAIN_ATTRS,
                })],
                cache.as_ref(),
                terrain_compilation(enhanced).constants,
            )
        })
    })
}

/// Exact WGSL source used for cold outdoor and chunked-terrain pipelines.
#[cfg(test)]
pub(crate) fn cold_shader_source() -> String {
    lighting::shader(
        concat!(include_str!("outdoor.wgsl"), "\n", include_str!("terrain_chunks.wgsl")),
        1,
    )
}

impl OutdoorPass {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        d: &w::Device,
        q: &w::Queue,
        camera_buf: &w::Buffer,
        lights: &lighting::Lights,
        atmos: &super::atmosphere::AtmospherePass,
        samples: u32,
        wind: &super::wind::Resources,
        cache: Option<&w::PipelineCache>,
    ) -> Self {
        let (shader, multibounce) =
            super::shader_hot::cold_lighting_pair(d, super::shader_hot::ShaderUnit::Outdoor);
        let foliage_shaders = super::foliage_light::cold(d, super::shader_hot::ShaderUnit::Outdoor);

        let camera_layout = d.create_bind_group_layout(&w::BindGroupLayoutDescriptor {
            label: Some("outdoor camera"),
            entries: &[w::BindGroupLayoutEntry {
                binding: 0,
                visibility: w::ShaderStages::VERTEX | w::ShaderStages::FRAGMENT,
                ty: w::BindingType::Buffer {
                    ty: w::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let outdoor_layout = d.create_bind_group_layout(&w::BindGroupLayoutDescriptor {
            label: Some("outdoor uniforms"),
            entries: &[[
                w::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: w::ShaderStages::VERTEX | w::ShaderStages::FRAGMENT,
                    ty: w::BindingType::Buffer {
                        ty: w::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                // Sky-view LUT of the physically based atmosphere (docs/08 §8.3o).
                w::BindGroupLayoutEntry {
                    binding: 9,
                    visibility: w::ShaderStages::VERTEX | w::ShaderStages::FRAGMENT,
                    ty: w::BindingType::Texture {
                        sample_type: w::TextureSampleType::Float { filterable: true },
                        view_dimension: w::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                w::BindGroupLayoutEntry {
                    binding: 10,
                    visibility: w::ShaderStages::VERTEX | w::ShaderStages::FRAGMENT,
                    ty: w::BindingType::Sampler(w::SamplerBindingType::Filtering),
                    count: None,
                },
            ].as_slice(), &super::wind::Resources::layout(11)].concat(),
        });

        let camera_bg = d.create_bind_group(&w::BindGroupDescriptor {
            label: Some("outdoor camera bg"),
            layout: &camera_layout,
            entries: &[w::BindGroupEntry {
                binding: 0,
                resource: camera_buf.as_entire_binding(),
            }],
        });

        let shadow_camera_bg = std::array::from_fn(|c| {
            d.create_bind_group(&w::BindGroupDescriptor {
                label: Some("outdoor shadow camera bg"),
                layout: &camera_layout,
                entries: &[w::BindGroupEntry {
                    binding: 0,
                    resource: lights.matrices[c].as_entire_binding(),
                }],
            })
        });

        // GI terrain bake: one top-down camera per cascade (slot cascade * 3 + 1).
        let gi_camera_bg = std::array::from_fn(|c| {
            d.create_bind_group(&w::BindGroupDescriptor {
                label: Some("outdoor GI bake camera bg"),
                layout: &camera_layout,
                entries: &[w::BindGroupEntry {
                    binding: 0,
                    resource: lights.gi_cameras[c * 3 + 1].as_entire_binding(),
                }],
            })
        });

        let lighting_bg = lights.group(d, &lights.layout);

        let uniforms_buf = d.create_buffer_init(&w::util::BufferInitDescriptor {
            label: Some("outdoor uniforms"),
            contents: bytemuck::bytes_of(&OutdoorUniformsGpu::zeroed()),
            usage: w::BufferUsages::UNIFORM | w::BufferUsages::COPY_DST,
        });

        let outdoor_bg = d.create_bind_group(&w::BindGroupDescriptor {
            label: Some("outdoor uniforms bg"),
            layout: &outdoor_layout,
            entries: &[[
                w::BindGroupEntry {
                    binding: 0,
                    resource: uniforms_buf.as_entire_binding(),
                },
                w::BindGroupEntry {
                    binding: 9,
                    resource: w::BindingResource::TextureView(&atmos.sky_view_view),
                },
                w::BindGroupEntry {
                    binding: 10,
                    resource: w::BindingResource::Sampler(&atmos.sky_sampler),
                },
            ].as_slice(), &wind.entries(11)].concat(),
        });

        let array_entry = |binding| w::BindGroupLayoutEntry {
            binding,
            visibility: w::ShaderStages::FRAGMENT,
            ty: w::BindingType::Texture {
                sample_type: w::TextureSampleType::Float { filterable: true },
                view_dimension: w::TextureViewDimension::D2Array,
                multisampled: false,
            },
            count: None,
        };
        let layers_layout = d.create_bind_group_layout(&w::BindGroupLayoutDescriptor {
            label: Some("terrain layers"),
            entries: &[
                array_entry(0),
                array_entry(1),
                array_entry(2),
                w::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: w::ShaderStages::FRAGMENT,
                    ty: w::BindingType::Sampler(w::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let layers_sampler = super::mips::material_sampler(d, false);
        let dummy_layers_bg = {
            let px = |v: [u8; 4]| agf_core::mesh::Image {
                width: 1,
                height: 1,
                rgba: v.to_vec(),
            };
            let (a, n, r) = (px([128, 128, 128, 255]), px([128, 128, 255, 255]), px([255, 230, 0, 255]));
            let views = [
                super::mips::upload_array(d, q, &[&a], Format::Rgba8UnormSrgb, super::mips::MipKind::Srgb, "terrain albedo placeholder"),
                super::mips::upload_array(d, q, &[&n], Format::Rgba8Unorm, super::mips::MipKind::Normal, "terrain normal placeholder"),
                super::mips::upload_array(d, q, &[&r], Format::Rgba8Unorm, super::mips::MipKind::Linear, "terrain orm placeholder"),
            ];
            layers_bind_group(d, &layers_layout, &views, &layers_sampler)
        };

        let main_pl = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("outdoor main layout"),
            bind_group_layouts: &[
                Some(&camera_layout),
                Some(&lights.layout),
                Some(&outdoor_layout),
                Some(&layers_layout),
            ],
            immediate_size: 0,
        });

        let sky_hdri_layout = d.create_bind_group_layout(&w::BindGroupLayoutDescriptor {
            label: Some("outdoor sky hdri"),
            entries: &[
                w::BindGroupLayoutEntry {
                    binding: 7,
                    visibility: w::ShaderStages::FRAGMENT,
                    ty: w::BindingType::Texture {
                        sample_type: w::TextureSampleType::Float { filterable: true },
                        view_dimension: w::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                w::BindGroupLayoutEntry {
                    binding: 8,
                    visibility: w::ShaderStages::FRAGMENT,
                    ty: w::BindingType::Sampler(w::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let sky_hdri_sampler = d.create_sampler(&w::SamplerDescriptor {
            label: Some("outdoor sky hdri"),
            address_mode_u: w::AddressMode::Repeat,
            address_mode_v: w::AddressMode::ClampToEdge,
            address_mode_w: w::AddressMode::ClampToEdge,
            mag_filter: w::FilterMode::Linear,
            min_filter: w::FilterMode::Linear,
            mipmap_filter: w::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let dummy_sky_hdri_bg = {
            let tex = d.create_texture_with_data(
                q,
                &w::TextureDescriptor {
                    label: Some("sky hdri placeholder"),
                    size: w::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: w::TextureDimension::D2,
                    format: Format::Rgba16Float,
                    usage: w::TextureUsages::TEXTURE_BINDING | w::TextureUsages::COPY_DST,
                    view_formats: &[],
                },
                w::util::TextureDataOrder::LayerMajor,
                &[0u8; 8],
            );
            let view = tex.create_view(&Default::default());
            sky_hdri_group(d, &sky_hdri_layout, &view, &sky_hdri_sampler)
        };
        let sky_pl = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("outdoor sky layout"),
            bind_group_layouts: &[
                Some(&camera_layout),
                Some(&lights.layout),
                Some(&outdoor_layout),
                Some(&sky_hdri_layout),
            ],
            immediate_size: 0,
        });

        // Water screen inputs (group 3 for the water pipeline only): the scene colour copy taken
        // before water, the realism prepass depth and a clamped linear sampler.
        let water_screen_layout = d.create_bind_group_layout(&w::BindGroupLayoutDescriptor {
            label: Some("water screen inputs"),
            entries: &[
                w::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: w::ShaderStages::FRAGMENT,
                    ty: w::BindingType::Texture {
                        sample_type: w::TextureSampleType::Float { filterable: true },
                        view_dimension: w::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                w::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: w::ShaderStages::FRAGMENT,
                    ty: w::BindingType::Texture {
                        sample_type: w::TextureSampleType::Depth,
                        view_dimension: w::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                w::BindGroupLayoutEntry {
                    binding: 6,
                    visibility: w::ShaderStages::FRAGMENT,
                    ty: w::BindingType::Sampler(w::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let water_screen_sampler = d.create_sampler(&w::SamplerDescriptor {
            label: Some("water screen"),
            mag_filter: w::FilterMode::Linear,
            min_filter: w::FilterMode::Linear,
            mipmap_filter: w::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let water_screen_bg = {
            let tex = |format, label| {
                d.create_texture(&w::TextureDescriptor {
                    label: Some(label),
                    size: w::Extent3d {
                        width: 1,
                        height: 1,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: w::TextureDimension::D2,
                    format,
                    usage: w::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&Default::default())
            };
            water_screen_group(
                d,
                &water_screen_layout,
                &tex(LINEAR, "water scene colour placeholder"),
                &tex(DEPTH, "water depth placeholder"),
                &water_screen_sampler,
            )
        };
        let water_pl = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("outdoor water layout"),
            bind_group_layouts: &[
                Some(&camera_layout),
                Some(&lights.layout),
                Some(&outdoor_layout),
                Some(&water_screen_layout),
            ],
            immediate_size: 0,
        });

        let shadow_pl = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("outdoor terrain shadow layout"),
            bind_group_layouts: &[Some(&camera_layout)],
            immediate_size: 0,
        });

        let sky_pipe = d.create_counted_render_pipeline(&w::RenderPipelineDescriptor {
            label: Some("outdoor sky"),
            layout: Some(&sky_pl),
            vertex: w::VertexState {
                module: &shader,
                entry_point: Some("sky_vs"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            primitive: w::PrimitiveState {
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(w::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(false),
                depth_compare: Some(w::CompareFunction::LessEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: w::MultisampleState {
                count: samples,
                ..Default::default()
            },
            fragment: Some(w::FragmentState {
                module: &shader,
                entry_point: Some("sky_fs"),
                compilation_options: Default::default(),
                targets: &[Some(w::ColorTargetState {
                    format: LINEAR,
                    blend: None,
                    write_mask: w::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache,
        });

        let (terrain_pipe, enhanced_terrain_pipe) = mesh_terrain_colour(
            d,
            &shader,
            &multibounce,
            &foliage_shaders,
            &main_pl,
            samples,
            cache,
        );

        let terrain_prepass_pipe = super::realism::prepass_pipeline(
            d,
            Some(&shadow_pl),
            &shader,
            "terrain_vs",
            "terrain_prepass_fs",
            &[Some(w::VertexBufferLayout {
                array_stride: size_of::<TerrainVertex>() as u64,
                step_mode: w::VertexStepMode::Vertex,
                attributes: &TERRAIN_ATTRS,
            })],
            None,
            cache,
        );

        let sky_cube_pipe = d.create_counted_render_pipeline(&w::RenderPipelineDescriptor {
            label: Some("outdoor sky cube face"),
            layout: Some(&main_pl),
            vertex: w::VertexState {
                module: &shader,
                entry_point: Some("sky_cube_vs"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(w::FragmentState {
                module: &shader,
                entry_point: Some("sky_cube_fs"),
                compilation_options: Default::default(),
                targets: &[Some(w::ColorTargetState {
                    format: super::realism::ENV_FORMAT,
                    blend: None,
                    write_mask: w::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache,
        });

        let terrain_shadow_layout = w::VertexBufferLayout {
            array_stride: size_of::<TerrainVertex>() as u64,
            step_mode: w::VertexStepMode::Vertex,
            attributes: &TERRAIN_SHADOW_ATTRS,
        };

        let terrain_shadow_pipe = d.create_counted_render_pipeline(&w::RenderPipelineDescriptor {
            label: Some("outdoor terrain shadow"),
            layout: Some(&shadow_pl),
            vertex: w::VertexState {
                module: &shader,
                entry_point: Some("terrain_shadow_vs"),
                buffers: &[Some(terrain_shadow_layout)],
                compilation_options: Default::default(),
            },
            primitive: Default::default(),
            depth_stencil: Some(w::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(true),
                depth_compare: Some(w::CompareFunction::LessEqual),
                stencil: Default::default(),
                bias: w::DepthBiasState {
                    constant: 2,
                    slope_scale: 2.0,
                    clamp: 0.0,
                },
            }),
            multisample: Default::default(),
            fragment: None,
            multiview_mask: None,
            cache,
        });

        let water_pipe = water_pipeline(
            d,
            &water_pl,
            &shader,
            &multibounce,
            samples,
            WaterPipelineKind::LegacyBlended,
            cache,
        );
        let water_opaque_pipe = water_pipeline(
            d,
            &water_pl,
            &shader,
            &multibounce,
            samples,
            WaterPipelineKind::OpaqueCore,
            cache,
        );
        let water_edge_pipe = water_pipeline(
            d,
            &water_pl,
            &shader,
            &multibounce,
            samples,
            WaterPipelineKind::FeatherEdge,
            cache,
        );
        let flow_water_pipe = water_pipeline(
            d,
            &water_pl,
            &shader,
            &multibounce,
            samples,
            WaterPipelineKind::FlowRiver,
            cache,
        );

        let grass_vert_layout = w::VertexBufferLayout {
            array_stride: size_of::<GrassBladeVertex>() as u64,
            step_mode: w::VertexStepMode::Vertex,
            attributes: &GRASS_VERT_ATTRS,
        };

        let grass_inst_layout = w::VertexBufferLayout {
            array_stride: size_of::<GrassInstance>() as u64,
            step_mode: w::VertexStepMode::Instance,
            attributes: &GRASS_INST_ATTRS,
        };

        let grass_pipe = lighting::ColorPipelines::new(d, w::RenderPipelineDescriptor {
            label: Some("outdoor grass"),
            layout: Some(&main_pl),
            vertex: w::VertexState {
                module: &shader,
                entry_point: Some("grass_vs"),
                buffers: &[Some(grass_vert_layout), Some(grass_inst_layout)],
                compilation_options: Default::default(),
            },
            primitive: w::PrimitiveState {
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(w::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(true),
                depth_compare: Some(w::CompareFunction::LessEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: w::MultisampleState {
                count: samples,
                ..Default::default()
            },
            fragment: Some(w::FragmentState {
                module: &shader,
                entry_point: Some("grass_fs"),
                compilation_options: Default::default(),
                targets: &[Some(w::ColorTargetState {
                    format: LINEAR,
                    blend: None,
                    write_mask: w::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache,
        }, Some(&multibounce));

        let chunks = ChunkTerrain::new(
            d,
            &shader,
            &multibounce,
            &foliage_shaders,
            &camera_layout,
            &lights.layout,
            &layers_layout,
            (&atmos.sky_view_view, &atmos.sky_sampler),
            samples,
            cache,
        );
        let gi_pl = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("outdoor GI terrain bake"),
            bind_group_layouts: &[
                Some(&camera_layout),
                Some(&lights.gi_raster_layout),
                Some(&outdoor_layout),
                Some(&layers_layout),
            ],
            immediate_size: 0,
        });
        let gi_terrain_pipe = mesh_terrain_gi(d, &shader, gi_pl, cache);
        let chunks = chunks.with_gi(
            d,
            &shader,
            &camera_layout,
            &lights.gi_raster_layout,
            &layers_layout,
            cache,
        );

        let (blade_verts, blade_indices) = build_grass_tuft_mesh();
        let grass_blade_vb = d.create_buffer_init(&w::util::BufferInitDescriptor {
            label: Some("outdoor grass tuft vertices"),
            contents: bytemuck::cast_slice(&blade_verts),
            usage: w::BufferUsages::VERTEX,
        });
        let grass_blade_ib = d.create_buffer_init(&w::util::BufferInitDescriptor {
            label: Some("outdoor grass tuft indices"),
            contents: bytemuck::cast_slice(&blade_indices),
            usage: w::BufferUsages::INDEX,
        });

        Self {
            sky_pipe,
            sky_cube_pipe,
            terrain_prepass_pipe,
            terrain_pipe,
            enhanced_terrain_pipe,
            terrain_shadow_pipe,
            water_pipe,
            water_opaque_pipe,
            water_edge_pipe,
            flow_water_pipe,
            grass_pipe,
            camera_bg,
            shadow_camera_bg,
            gi_terrain_pipe,
            gi_camera_bg,
            lighting_bg,
            uniforms_buf,
            outdoor_bg,
            layers_layout,
            layers_sampler,
            dummy_layers_bg,
            sky_hdri_layout,
            sky_hdri_sampler,
            dummy_sky_hdri_bg,
            uploaded_hdri: None,
            water_screen_layout,
            water_screen_sampler,
            water_screen_bg,
            grass_blade_vb,
            grass_blade_ib,
            grass_blade_index_count: blade_indices.len() as u32,
            last_uniforms: None,
            hide_sky_clouds: false,
            ibl_cloud_coverage: 0.0,
            atmos: None,
            uploaded: None,
            chunks,
            gpu_scatter: None,
            cache: cache.cloned(),
            #[cfg(feature = "shader-hot")]
            hot_gpu_scatter_shader: None,
            #[cfg(feature = "shader-hot")]
            camera_layout,
            #[cfg(feature = "shader-hot")]
            outdoor_layout,
            #[cfg(feature = "shader-hot")]
            samples,
        }
    }

    #[cfg(feature = "shader-hot")]
    pub fn rebuild_pipelines(
        &mut self,
        d: &w::Device,
        shader: &w::ShaderModule,
        multibounce: &super::shader_hot::LazyShader,
        foliage_shaders: &super::foliage_light::Shaders,
        lights: &lighting::Lights,
        cache: Option<&w::PipelineCache>,
    ) {
        let samples = self.samples;
        let main_pl = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("outdoor main layout"),
            bind_group_layouts: &[
                Some(&self.camera_layout),
                Some(&lights.layout),
                Some(&self.outdoor_layout),
                Some(&self.layers_layout),
            ],
            immediate_size: 0,
        });
        let sky_pl = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("outdoor sky layout"),
            bind_group_layouts: &[
                Some(&self.camera_layout),
                Some(&lights.layout),
                Some(&self.outdoor_layout),
                Some(&self.sky_hdri_layout),
            ],
            immediate_size: 0,
        });
        let water_pl = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("outdoor water layout"),
            bind_group_layouts: &[
                Some(&self.camera_layout),
                Some(&lights.layout),
                Some(&self.outdoor_layout),
                Some(&self.water_screen_layout),
            ],
            immediate_size: 0,
        });
        let shadow_pl = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("outdoor terrain shadow layout"),
            bind_group_layouts: &[Some(&self.camera_layout)],
            immediate_size: 0,
        });
        self.sky_pipe = d.create_counted_render_pipeline(&w::RenderPipelineDescriptor {
            label: Some("outdoor sky"),
            layout: Some(&sky_pl),
            vertex: w::VertexState {
                module: shader,
                entry_point: Some("sky_vs"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            primitive: w::PrimitiveState {
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(w::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(false),
                depth_compare: Some(w::CompareFunction::LessEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: w::MultisampleState {
                count: samples,
                ..Default::default()
            },
            fragment: Some(w::FragmentState {
                module: shader,
                entry_point: Some("sky_fs"),
                compilation_options: Default::default(),
                targets: &[Some(w::ColorTargetState {
                    format: LINEAR,
                    blend: None,
                    write_mask: w::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache,
        });
        (self.terrain_pipe, self.enhanced_terrain_pipe) = mesh_terrain_colour(
            d,
            shader,
            multibounce,
            foliage_shaders,
            &main_pl,
            samples,
            cache,
        );
        self.terrain_prepass_pipe = super::realism::prepass_pipeline(
            d,
            Some(&shadow_pl),
            shader,
            "terrain_vs",
            "terrain_prepass_fs",
            &[Some(w::VertexBufferLayout {
                array_stride: size_of::<TerrainVertex>() as u64,
                step_mode: w::VertexStepMode::Vertex,
                attributes: &TERRAIN_ATTRS,
            })],
            None,
            cache,
        );
        self.sky_cube_pipe = d.create_counted_render_pipeline(&w::RenderPipelineDescriptor {
            label: Some("outdoor sky cube face"),
            layout: Some(&main_pl),
            vertex: w::VertexState {
                module: shader,
                entry_point: Some("sky_cube_vs"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(w::FragmentState {
                module: shader,
                entry_point: Some("sky_cube_fs"),
                compilation_options: Default::default(),
                targets: &[Some(w::ColorTargetState {
                    format: super::realism::ENV_FORMAT,
                    blend: None,
                    write_mask: w::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache,
        });
        let terrain_shadow_layout = w::VertexBufferLayout {
            array_stride: size_of::<TerrainVertex>() as u64,
            step_mode: w::VertexStepMode::Vertex,
            attributes: &TERRAIN_SHADOW_ATTRS,
        };
        self.terrain_shadow_pipe = d.create_counted_render_pipeline(&w::RenderPipelineDescriptor {
            label: Some("outdoor terrain shadow"),
            layout: Some(&shadow_pl),
            vertex: w::VertexState {
                module: shader,
                entry_point: Some("terrain_shadow_vs"),
                buffers: &[Some(terrain_shadow_layout)],
                compilation_options: Default::default(),
            },
            primitive: Default::default(),
            depth_stencil: Some(w::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(true),
                depth_compare: Some(w::CompareFunction::LessEqual),
                stencil: Default::default(),
                bias: w::DepthBiasState {
                    constant: 2,
                    slope_scale: 2.0,
                    clamp: 0.0,
                },
            }),
            multisample: Default::default(),
            fragment: None,
            multiview_mask: None,
            cache,
        });
        self.water_pipe = water_pipeline(
            d,
            &water_pl,
            shader,
            multibounce,
            samples,
            WaterPipelineKind::LegacyBlended,
            cache,
        );
        self.water_opaque_pipe = water_pipeline(
            d,
            &water_pl,
            shader,
            multibounce,
            samples,
            WaterPipelineKind::OpaqueCore,
            cache,
        );
        self.water_edge_pipe = water_pipeline(
            d,
            &water_pl,
            shader,
            multibounce,
            samples,
            WaterPipelineKind::FeatherEdge,
            cache,
        );
        self.flow_water_pipe = water_pipeline(
            d,
            &water_pl,
            shader,
            multibounce,
            samples,
            WaterPipelineKind::FlowRiver,
            cache,
        );
        let grass_vert_layout = w::VertexBufferLayout {
            array_stride: size_of::<GrassBladeVertex>() as u64,
            step_mode: w::VertexStepMode::Vertex,
            attributes: &GRASS_VERT_ATTRS,
        };
        let grass_inst_layout = w::VertexBufferLayout {
            array_stride: size_of::<GrassInstance>() as u64,
            step_mode: w::VertexStepMode::Instance,
            attributes: &GRASS_INST_ATTRS,
        };
        self.grass_pipe = lighting::ColorPipelines::new(d, w::RenderPipelineDescriptor {
            label: Some("outdoor grass"),
            layout: Some(&main_pl),
            vertex: w::VertexState {
                module: shader,
                entry_point: Some("grass_vs"),
                buffers: &[Some(grass_vert_layout), Some(grass_inst_layout)],
                compilation_options: Default::default(),
            },
            primitive: w::PrimitiveState {
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(w::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(true),
                depth_compare: Some(w::CompareFunction::LessEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: w::MultisampleState {
                count: samples,
                ..Default::default()
            },
            fragment: Some(w::FragmentState {
                module: shader,
                entry_point: Some("grass_fs"),
                compilation_options: Default::default(),
                targets: &[Some(w::ColorTargetState {
                    format: LINEAR,
                    blend: None,
                    write_mask: w::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache,
        }, Some(multibounce));
        let gi_pl = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("outdoor GI terrain bake"),
            bind_group_layouts: &[
                Some(&self.camera_layout),
                Some(&lights.gi_raster_layout),
                Some(&self.outdoor_layout),
                Some(&self.layers_layout),
            ],
            immediate_size: 0,
        });
        self.gi_terrain_pipe = mesh_terrain_gi(d, shader, gi_pl, cache);
        self.chunks.rebuild_pipelines(
            d,
            shader,
            multibounce,
            foliage_shaders,
            &self.camera_layout,
            &lights.layout,
            &lights.gi_raster_layout,
            &self.layers_layout,
            samples,
            cache,
        );
    }

    fn layers_bg(&self) -> &w::BindGroup {
        self.uploaded
            .as_ref()
            .and_then(|u| u.layers_bg.as_ref())
            .unwrap_or(&self.dummy_layers_bg)
    }

    fn sky_hdri_bg(&self) -> &w::BindGroup {
        self.uploaded_hdri
            .as_ref()
            .map(|(_, _, _, bg)| bg)
            .unwrap_or(&self.dummy_sky_hdri_bg)
    }

    pub fn clear(&mut self) {
        self.uploaded = None;
        self.uploaded_hdri = None;
        self.chunks.clear();
        if let Some(gs) = &mut self.gpu_scatter {
            gs.set_inactive();
        }
    }

    #[cfg(feature = "shader-hot")]
    pub fn rebuild_gpu_scatter_pipeline(
        &mut self,
        d: &w::Device,
        shader: w::ShaderModule,
        cache: Option<&w::PipelineCache>,
    ) {
        if let Some(gs) = &mut self.gpu_scatter {
            gs.rebuild_pipelines(d, &shader, cache);
        }
        self.hot_gpu_scatter_shader = Some(shader);
    }

    pub fn gpu_scatter_active(&self) -> bool {
        self.gpu_scatter.as_ref().is_some_and(|g| g.is_active())
    }

    pub fn gpu_scatter_active_tiles(&self) -> u32 {
        self.gpu_scatter
            .as_ref()
            .map_or(0, |g| g.active_tile_count())
    }

    pub fn encode_gpu_scatter(
        &self,
        enc: &mut w::CommandEncoder,
        timestamp_writes: Option<w::ComputePassTimestampWrites<'_>>,
    ) {
        if let Some(gs) = &self.gpu_scatter {
            gs.encode(enc, timestamp_writes);
        }
    }

    pub fn read_gpu_scatter_indirect(
        &self,
        d: &w::Device,
        q: &w::Queue,
    ) -> anyhow::Result<Option<super::gpu_scatter::DrawIndexedIndirectGpu>> {
        match &self.gpu_scatter {
            Some(gs) if gs.is_active() => Ok(Some(gs.read_indirect_args(d, q)?)),
            _ => Ok(None),
        }
    }

    pub fn read_gpu_scatter_instances(
        &self,
        d: &w::Device,
        q: &w::Queue,
    ) -> anyhow::Result<Vec<GrassInstance>> {
        match &self.gpu_scatter {
            Some(gs) if gs.is_active() => gs.read_instances(d, q),
            _ => Ok(Vec::new()),
        }
    }

    /// Reset cross-frame uniform cache and chunked-terrain stats for a brand-new resident request
    /// while keeping uploaded GPU geometry/heightfield/HDRI caches warm (keyed by strong `Arc`
    /// identity and SHA-256 digest).
    pub fn reset_for_new_request(&mut self) {
        self.last_uniforms = None;
        self.atmos = None;
        self.chunks.reset_for_new_request();
    }

    pub fn terrain_bounds(&self) -> Option<[[f32; 3]; 2]> {
        if self.uploaded.is_some() && self.chunks.active() {
            return self.chunks.bounds();
        }
        self.uploaded.as_ref().and_then(|u| u.terrain_bounds)
    }

    /// Offline terrain ablation bits (forwarded to the chunked terrain; flat shading via uniform).
    pub fn set_terrain_skip(&mut self, bits: u16) {
        self.chunks.skip = bits;
    }

    pub fn chunk_stats(&self) -> Option<TerrainChunkStats> {
        (self.uploaded.is_some() && self.chunks.active()).then(|| self.chunks.stats())
    }

    /// Select chunked-terrain shadow casters against each active cascade's light frustum.
    /// Must run after the cascades for this frame are fitted.
    pub fn prepare_shadows(&mut self, d: &w::Device, q: &w::Queue, clips: &[Mat4], active: usize) {
        if let Some(u) = self.last_uniforms {
            let cam = Vec3::new(u.cam_pos_time[0], u.cam_pos_time[1], u.cam_pos_time[2]);
            self.chunks.prepare_shadows(d, q, cam, clips, active);
        }
    }

    pub fn prepare(
        &mut self,
        d: &w::Device,
        q: &w::Queue,
        scene: &Arc<OutdoorScene>,
        camera: &Camera,
        time_seconds: f32,
        water_screen: bool,
    ) {
        let needs_upload = self
            .uploaded
            .as_ref()
            .is_none_or(|u| !Arc::ptr_eq(&u.scene, scene) || u.revision != scene.revision);

        if needs_upload {
            let (terrain_vb, terrain_ib, terrain_index_count, terrain_bounds) =
                if !scene.terrain_vertices.is_empty() && !scene.terrain_indices.is_empty() {
                    let mut lo = Vec3::splat(f32::INFINITY);
                    let mut hi = Vec3::splat(f32::NEG_INFINITY);
                    for v in &scene.terrain_vertices {
                        let p = Vec3::from(v.pos);
                        lo = lo.min(p);
                        hi = hi.max(p);
                    }
                    let vb = d.create_buffer_init(&w::util::BufferInitDescriptor {
                        label: Some("outdoor terrain vb"),
                        contents: bytemuck::cast_slice(&scene.terrain_vertices),
                        usage: w::BufferUsages::VERTEX,
                    });
                    let ib = d.create_buffer_init(&w::util::BufferInitDescriptor {
                        label: Some("outdoor terrain ib"),
                        contents: bytemuck::cast_slice(&scene.terrain_indices),
                        usage: w::BufferUsages::INDEX,
                    });
                    (
                        Some(vb),
                        Some(ib),
                        scene.terrain_indices.len() as u32,
                        Some([lo.to_array(), hi.to_array()]),
                    )
                } else {
                    (None, None, 0, None)
                };

            let water = UploadedWater::new(
                d, bytemuck::cast_slice(&scene.water_vertices), &scene.water_indices, "outdoor water",
            );
            let river_water = scene.river_water.as_ref().and_then(|river| {
                UploadedWater::new(
                    d, bytemuck::cast_slice(&river.vertices), &river.indices, "outdoor river water",
                )
            });

            let (grass_instances, grass_count) = if !scene.grass.is_empty() {
                let ib = d.create_buffer_init(&w::util::BufferInitDescriptor {
                    label: Some("outdoor grass instances"),
                    contents: bytemuck::cast_slice(&scene.grass),
                    usage: w::BufferUsages::VERTEX,
                });
                (Some(ib), scene.grass.len() as u32)
            } else {
                (None, 0)
            };

            let layers_bg = scene.terrain_layers.as_ref().map(|l| {
                use super::mips::{MipKind, upload_array};
                fn refs(v: &[Arc<agf_core::mesh::Image>]) -> Vec<&agf_core::mesh::Image> {
                    v.iter().map(|i| &**i).collect()
                }
                let views = [
                    upload_array(d, q, &refs(&l.albedo), Format::Rgba8UnormSrgb, MipKind::Srgb, "terrain albedo layers"),
                    upload_array(d, q, &refs(&l.normal), Format::Rgba8Unorm, MipKind::Normal, "terrain normal layers"),
                    upload_array(d, q, &refs(&l.arm), Format::Rgba8Unorm, MipKind::Linear, "terrain orm layers"),
                ];
                layers_bind_group(d, &self.layers_layout, &views, &self.layers_sampler)
            });

            self.uploaded = Some(UploadedOutdoor {
                scene: Arc::clone(scene),
                revision: scene.revision,
                terrain_vb,
                terrain_ib,
                terrain_index_count,
                terrain_bounds,
                water,
                river_water,
                grass_instances,
                grass_count,
                layers_bg,
            });
        }

        self.chunks
            .sync(d, q, &self.uniforms_buf, scene.heightfield.as_ref());

        // Lazily upload/replace the equirectangular HDRI texture when its content digest changes.
        match &scene.sky_hdri {
            Some(hd) if hd.width > 0 && hd.height > 0 && hd.rgba16f.len() == (hd.width as usize * hd.height as usize * 8) => {
                let same = self
                    .uploaded_hdri
                    .as_ref()
                    .is_some_and(|(dig, w, h, _)| *dig == hd.digest && *w == hd.width && *h == hd.height);
                if !same {
                    let max_dim = d.limits().max_texture_dimension_2d;
                    let (up_w, up_h, up_bytes) = if hd.width <= max_dim && hd.height <= max_dim {
                        (hd.width, hd.height, std::borrow::Cow::Borrowed(hd.rgba16f.as_slice()))
                    } else {
                        let (dw, dh, buf) = downsample_rgba16f_to_fit(&hd.rgba16f, hd.width, hd.height, max_dim);
                        (dw, dh, std::borrow::Cow::Owned(buf))
                    };
                    let tex = d.create_texture_with_data(
                        q,
                        &w::TextureDescriptor {
                            label: Some("outdoor sky hdri"),
                            size: w::Extent3d {
                                width: up_w,
                                height: up_h,
                                depth_or_array_layers: 1,
                            },
                            mip_level_count: 1,
                            sample_count: 1,
                            dimension: w::TextureDimension::D2,
                            format: Format::Rgba16Float,
                            usage: w::TextureUsages::TEXTURE_BINDING | w::TextureUsages::COPY_DST,
                            view_formats: &[],
                        },
                        w::util::TextureDataOrder::LayerMajor,
                        &up_bytes,
                    );
                    let view = tex.create_view(&Default::default());
                    let bg = sky_hdri_group(d, &self.sky_hdri_layout, &view, &self.sky_hdri_sampler);
                    self.uploaded_hdri = Some((hd.digest, hd.width, hd.height, bg));
                }
            }
            _ => {
                self.uploaded_hdri = None;
            }
        }

        let clip = Mat4::from_cols_array(&camera.matrix());
        let inv_vp = clip.inverse();
        let cam_world = if camera.eye[3] > 0.5 {
            [camera.eye[0], camera.eye[1], camera.eye[2]]
        } else {
            inv_vp.project_point3(Vec3::ZERO).to_array()
        };
        self.chunks
            .prepare_main(d, q, Vec3::from(cam_world), clip);
        if let Some(gg) = &scene.gpu_grass {
            let frustum = super::terrain_chunks::frustum_planes(clip);
            #[cfg(feature = "shader-hot")]
            let hot_mod = self.hot_gpu_scatter_shader.as_ref();
            #[cfg(not(feature = "shader-hot"))]
            let hot_mod: Option<&w::ShaderModule> = None;
            let gs = self.gpu_scatter.get_or_insert_with(|| {
                super::gpu_scatter::GpuScatterPass::new(
                    d,
                    self.grass_blade_index_count,
                    gg.max_instances,
                    hot_mod,
                    self.cache.as_ref(),
                )
            });
            gs.prepare(d, q, gg, cam_world, &frustum);
        } else if let Some(gs) = &mut self.gpu_scatter {
            gs.set_inactive();
        }
        // Real far-ring geometry replaces the sky shader's painted mountain ring.
        let painted_mountains = if self.chunks.has_far_ring() {
            0.0
        } else {
            scene.sky.mountain_height
        };

        let s = &scene.sky;
        let w = &scene.water;
        let uniforms = OutdoorUniformsGpu {
            inv_view_proj: inv_vp.to_cols_array(),
            cam_pos_time: [cam_world[0], cam_world[1], cam_world[2], time_seconds],
            zenith_sunint: [
                s.zenith_color[0],
                s.zenith_color[1],
                s.zenith_color[2],
                s.sun_intensity,
            ],
            horizon_cov: [
                s.horizon_color[0],
                s.horizon_color[1],
                s.horizon_color[2],
                if self.hide_sky_clouds { 0.0 } else { s.cloud_coverage },
            ],
            suncol_cspeed: [
                s.sun_color[0],
                s.sun_color[1],
                s.sun_color[2],
                s.cloud_speed,
            ],
            mtn_mheight: [
                s.mountain_tint[0],
                s.mountain_tint[1],
                s.mountain_tint[2],
                painted_mountains,
            ],
            snow_fogdens: [
                s.snow_tint[0],
                s.snow_tint[1],
                s.snow_tint[2],
                s.aerial_fog_density,
            ],
            shallow_wlevel: [
                w.shallow_color[0],
                w.shallow_color[1],
                w.shallow_color[2],
                w.level,
            ],
            deep_wstr: [
                w.deep_color[0],
                w.deep_color[1],
                w.deep_color[2],
                w.wave_strength,
            ],
            water_wind: [
                w.wave_speed,
                w.foam_depth,
                w.reflection_strength,
                scene.wind_strength,
            ],
            wind_fogstart: [
                scene.wind_dir[0],
                scene.wind_dir[1],
                s.aerial_fog_start,
                super::terrain_chunks::shading_debug_mask(self.chunks.skip),
            ],
            layer_scale_a: scene.terrain_layers.as_ref().map_or([1.0; 4], |l| {
                [0, 1, 2, 3].map(|i| 1.0 / l.world_size_m[i].max(0.05))
            }),
            layer_scale_b: [
                scene
                    .terrain_layers
                    .as_ref()
                    .map_or(1.0, |l| 1.0 / l.world_size_m[4].max(0.05)),
                f32::from(scene.terrain_layers.is_some()),
                s.sun_disc_deg.max(0.0),
                f32::from(scene.terrain_layers.as_ref().is_some_and(|l| l.bedrock)),
            ],
            water_ssr: [
                f32::from(water_screen && w.ssr),
                w.ssr_steps.clamp(4, 64) as f32,
                w.ssr_max_distance_m.max(0.1),
                w.ssr_thickness_m.max(0.01),
            ],
            water_refr: [
                f32::from(water_screen && w.refraction),
                w.refraction_strength.max(0.0),
                if self.hide_sky_clouds { self.ibl_cloud_coverage } else { 0.0 },
                f32::from(water_screen && scene.river_water.is_some()),
            ],
            water_absorb: [
                w.absorption[0].max(0.0),
                w.absorption[1].max(0.0),
                w.absorption[2].max(0.0),
                0.0,
            ],
            water_scatter: [w.scatter_color[0], w.scatter_color[1], w.scatter_color[2], 0.0],
            atmos_sun: [0.0; 4],
            atmos_ground: [0.0; 4],
            atmos_geo: [0.0; 4],
            hdri_params: match &scene.sky_hdri {
                Some(hd) if self.uploaded_hdri.is_some() => [
                    1.0,
                    hd.yaw_rad,
                    hd.vertical_offset_rad,
                    hd.radiance_scale.max(0.0),
                ],
                _ => [0.0; 4],
            },
            hdri_tint: match &scene.sky_hdri {
                Some(hd) if hd.ambient_tint_enabled => [
                    hd.ambient_tint[0].max(0.0),
                    hd.ambient_tint[1].max(0.0),
                    hd.ambient_tint[2].max(0.0),
                    1.0,
                ],
                _ => [1.0, 1.0, 1.0, 0.0],
            },
            bedrock_keep: scene.terrain_layers.as_ref().map_or([0.0; 4], |l| l.bedrock_keep),
            night_sky: if s.night_factor > 0.0 {
                let disc_deg = if s.moon_disc_deg > 0.0 { s.moon_disc_deg } else { 1.35 };
                [
                    s.star_intensity.max(0.0),
                    s.moon_intensity.max(0.0),
                    disc_deg.to_radians(),
                    s.night_factor.clamp(0.0, 1.0),
                ]
            } else {
                [0.0; 4]
            },
            moon_dir_phase: if s.night_factor > 0.0 {
                let dir = Vec3::from(s.moon_dir).normalize_or(Vec3::new(-0.36, 0.56, -0.745).normalize());
                [dir.x, dir.y, dir.z, s.moon_phase.clamp(0.0, 1.0)]
            } else {
                [0.0; 4]
            },
        };
        let mut uniforms = uniforms;
        if let Some(f) = &self.atmos {
            let toa = f.sun.toa_engine;
            let g = f.sun.ground_engine;
            let c = f.sun.color;
            uniforms.atmos_sun = [toa, toa, toa, 1.0];
            uniforms.atmos_ground = [c[0] * g, c[1] * g, c[2] * g, f.params.sun_disc_radiance_cap.max(0.0)];
            // the real sun's angular radius unless the world asks for another disc
            let disc_deg = if s.sun_disc_deg > 0.0 { s.sun_disc_deg } else { 0.2725 };
            uniforms.atmos_geo = [
                f.params.bottom_radius_m + f.sun.altitude_m,
                f.params.bottom_radius_m,
                disc_deg.to_radians(),
                0.0,
            ];
        }

        if self.last_uniforms != Some(uniforms) {
            q.write_buffer(&self.uniforms_buf, 0, bytemuck::bytes_of(&uniforms));
            self.last_uniforms = Some(uniforms);
        }
    }

    pub fn cast_terrain_shadow(
        &self,
        pass: &mut w::RenderPass<'_>,
        cascade: usize,
        clip_far_hole: bool,
    ) {
        let Some(u) = &self.uploaded else {
            return;
        };
        if self.chunks.active() {
            pass.set_bind_group(0, &self.shadow_camera_bg[cascade], &[]);
            self.chunks.cast_shadow(pass, cascade, clip_far_hole);
            if !self.chunks.has_mesh_hole() {
                return;
            }
        }
        let (Some(vb), Some(ib)) = (&u.terrain_vb, &u.terrain_ib) else {
            return;
        };
        if u.terrain_index_count == 0 {
            return;
        }
        pass.set_pipeline(&self.terrain_shadow_pipe);
        pass.set_bind_group(0, &self.shadow_camera_bg[cascade], &[]);
        pass.set_vertex_buffer(0, vb.slice(..));
        pass.set_index_buffer(ib.slice(..), w::IndexFormat::Uint32);
        pass.draw_indexed(0..u.terrain_index_count, 0, 0..1);
        super::gpu_profile::record_draw(
            super::gpu_profile::DrawKind::Shadow,
            u64::from(u.terrain_index_count / 3),
            1,
        );
    }

    pub fn draw_sky(&self, pass: &mut w::RenderPass<'_>) {
        if self.uploaded.is_none() {
            return;
        }
        pass.set_pipeline(&self.sky_pipe);
        pass.set_bind_group(0, &self.camera_bg, &[]);
        pass.set_bind_group(1, &self.lighting_bg, &[]);
        pass.set_bind_group(2, &self.outdoor_bg, &[]);
        pass.set_bind_group(3, self.sky_hdri_bg(), &[]);
        pass.draw(0..3, 0..1);
        super::gpu_profile::record_draw(super::gpu_profile::DrawKind::World, 1, 1);
    }

    /// Point the water at a new scene colour copy / prepass depth (after either was reallocated).
    pub fn set_water_screen(&mut self, d: &w::Device, color: &w::TextureView, depth: &w::TextureView) {
        self.water_screen_bg = water_screen_group(
            d,
            &self.water_screen_layout,
            color,
            depth,
            &self.water_screen_sampler,
        );
    }

    /// Replace the lighting bind group (after the realism AO target was reallocated).
    pub fn set_lighting(&mut self, group: w::BindGroup) {
        self.lighting_bg = group;
    }

    pub fn has_scene(&self) -> bool {
        self.uploaded.is_some()
    }

    pub fn has_far_ring(&self) -> bool {
        self.chunks.has_far_ring()
    }

    /// One face of the sky IBL source cube (render target: that face, 128², no depth).
    pub fn draw_sky_cube_face(&self, pass: &mut w::RenderPass<'_>, face: u32) {
        pass.set_pipeline(&self.sky_cube_pipe);
        pass.set_bind_group(0, &self.camera_bg, &[]);
        pass.set_bind_group(1, &self.lighting_bg, &[]);
        pass.set_bind_group(2, &self.outdoor_bg, &[]);
        pass.set_bind_group(3, self.layers_bg(), &[]);
        pass.draw(0..3, face..face + 1);
    }

    /// Terrain into the realism prepass (chunked terrain: near field, plus the far ring when
    /// `far` is set).
    pub fn draw_terrain_prepass(&self, pass: &mut w::RenderPass<'_>, far: bool) {
        let Some(u) = &self.uploaded else {
            return;
        };
        if self.chunks.active() {
            pass.set_bind_group(0, &self.camera_bg, &[]);
            self.chunks.draw_prepass(pass, far);
            if !self.chunks.has_mesh_hole() {
                return;
            }
        }
        let (Some(vb), Some(ib)) = (&u.terrain_vb, &u.terrain_ib) else {
            return;
        };
        if u.terrain_index_count == 0 {
            return;
        }
        pass.set_pipeline(&self.terrain_prepass_pipe);
        pass.set_bind_group(0, &self.camera_bg, &[]);
        pass.set_vertex_buffer(0, vb.slice(..));
        pass.set_index_buffer(ib.slice(..), w::IndexFormat::Uint32);
        pass.draw_indexed(0..u.terrain_index_count, 0, 0..1);
    }

    /// Level-0 near-field nodes covering `rect` for the GI terrain bake.
    pub fn gi_chunk_nodes(&self, rect: [f32; 4]) -> Vec<super::terrain_chunks::NodeInstance> {
        if self.uploaded.is_none() {
            return Vec::new();
        }
        self.chunks.gi_nodes(rect)
    }

    /// GI terrain bake (from above, `lights.gi_cameras[1]`): chunked near field outside the mesh
    /// hole plus the mesh terrain; `group` is the lighting group with the voxel bindings.
    pub fn draw_terrain_gi(
        &self,
        pass: &mut w::RenderPass<'_>,
        cascade: usize,
        group: &w::BindGroup,
        nodes: Option<(&w::Buffer, u32)>,
    ) {
        let Some(u) = &self.uploaded else {
            return;
        };
        pass.set_bind_group(0, &self.gi_camera_bg[cascade], &[]);
        pass.set_bind_group(1, group, &[]);
        pass.set_bind_group(3, self.layers_bg(), &[]);
        let bedrock = u.scene.terrain_layers.as_ref().is_some_and(|l| l.bedrock);
        if self.chunks.active() {
            if let Some((buffer, count)) = nodes {
                self.chunks.draw_gi(pass, buffer, count, bedrock);
            }
            if !self.chunks.has_mesh_hole() {
                return;
            }
        }
        let (Some(vb), Some(ib)) = (&u.terrain_vb, &u.terrain_ib) else {
            return;
        };
        if u.terrain_index_count == 0 {
            return;
        }
        pass.set_pipeline(self.gi_terrain_pipe[usize::from(bedrock)].get());
        pass.set_bind_group(2, &self.outdoor_bg, &[]);
        pass.set_vertex_buffer(0, vb.slice(..));
        pass.set_index_buffer(ib.slice(..), w::IndexFormat::Uint32);
        pass.draw_indexed(0..u.terrain_index_count, 0, 0..1);
    }

    pub fn draw_terrain(&self, pass: &mut w::RenderPass<'_>, multibounce: bool, foliage_lighting: bool) {
        let Some(u) = &self.uploaded else {
            return;
        };
        let bedrock = u.scene.terrain_layers.as_ref().is_some_and(|l| l.bedrock);
        if self.chunks.active() {
            pass.set_bind_group(0, &self.camera_bg, &[]);
            pass.set_bind_group(1, &self.lighting_bg, &[]);
            pass.set_bind_group(3, self.layers_bg(), &[]);
            self.chunks.draw(pass, bedrock, multibounce, foliage_lighting);
            if !self.chunks.has_mesh_hole() {
                return;
            }
        }
        let (Some(vb), Some(ib)) = (&u.terrain_vb, &u.terrain_ib) else {
            return;
        };
        if u.terrain_index_count == 0 {
            return;
        }
        let pipelines = if bedrock {
            self.enhanced_terrain_pipe.get()
        } else {
            &self.terrain_pipe
        };
        pass.set_pipeline(pipelines.select_foliage(multibounce, foliage_lighting));
        pass.set_bind_group(0, &self.camera_bg, &[]);
        pass.set_bind_group(1, &self.lighting_bg, &[]);
        pass.set_bind_group(2, &self.outdoor_bg, &[]);
        pass.set_bind_group(3, self.layers_bg(), &[]);
        pass.set_vertex_buffer(0, vb.slice(..));
        pass.set_index_buffer(ib.slice(..), w::IndexFormat::Uint32);
        pass.draw_indexed(0..u.terrain_index_count, 0, 0..1);
        super::gpu_profile::record_draw(
            super::gpu_profile::DrawKind::World,
            u64::from(u.terrain_index_count / 3),
            1,
        );
    }

    pub fn draw_grass(&self, pass: &mut w::RenderPass<'_>, multibounce: bool) {
        let Some(u) = &self.uploaded else {
            return;
        };
        let gpu_gs = self.gpu_scatter.as_ref().filter(|g| g.is_active());
        let has_cpu = u.grass_instances.is_some() && u.grass_count > 0;
        if gpu_gs.is_none() && !has_cpu {
            return;
        }
        pass.set_pipeline(self.grass_pipe.select(multibounce));
        pass.set_bind_group(0, &self.camera_bg, &[]);
        pass.set_bind_group(1, &self.lighting_bg, &[]);
        pass.set_bind_group(2, &self.outdoor_bg, &[]);
        pass.set_bind_group(3, self.layers_bg(), &[]);
        pass.set_vertex_buffer(0, self.grass_blade_vb.slice(..));
        pass.set_index_buffer(self.grass_blade_ib.slice(..), w::IndexFormat::Uint16);
        if let Some(gs) = gpu_gs {
            pass.set_vertex_buffer(1, gs.instance_buffer().slice(..));
            pass.draw_indexed_indirect(gs.indirect_buffer(), 0);
            super::gpu_profile::record_draw(
                super::gpu_profile::DrawKind::World,
                u64::from(self.grass_blade_index_count / 3),
                1,
            );
        }
        if has_cpu && let Some(inst) = &u.grass_instances {
            pass.set_vertex_buffer(1, inst.slice(..));
            pass.draw_indexed(0..self.grass_blade_index_count, 0, 0..u.grass_count);
            super::gpu_profile::record_draw(
                super::gpu_profile::DrawKind::World,
                u64::from(self.grass_blade_index_count / 3),
                u.grass_count,
            );
        }
    }

    pub fn draw_water(&self, pass: &mut w::RenderPass<'_>, multibounce: bool) {
        let Some(u) = &self.uploaded else {
            return;
        };
        let bind_groups = |pass: &mut w::RenderPass<'_>| {
            pass.set_bind_group(0, &self.camera_bg, &[]);
            pass.set_bind_group(1, &self.lighting_bg, &[]);
            pass.set_bind_group(2, &self.outdoor_bg, &[]);
            pass.set_bind_group(3, &self.water_screen_bg, &[]);
        };
        // The source scene appended the river ribbon after patch + grid water.
        // Keep that order when drawing the two independently uploaded meshes.
        if let Some(mesh) = &u.water {
            let refract_split = use_refract_water_split(self.last_uniforms.as_ref());
            let first_pipe = if refract_split {
                &self.water_opaque_pipe
            } else {
                &self.water_pipe
            };
            pass.set_pipeline(first_pipe.select(multibounce));
            bind_groups(pass);
            pass.set_vertex_buffer(0, mesh.vertices.slice(..));
            pass.set_index_buffer(mesh.indices.slice(..), w::IndexFormat::Uint32);
            pass.draw_indexed(0..mesh.index_count, 0, 0..1);
            super::gpu_profile::record_draw(
                super::gpu_profile::DrawKind::World,
                u64::from(mesh.index_count / 3),
                1,
            );
            if refract_split {
                pass.set_pipeline(self.water_edge_pipe.select(multibounce));
                pass.draw_indexed(0..mesh.index_count, 0, 0..1);
                super::gpu_profile::record_draw(
                    super::gpu_profile::DrawKind::World,
                    u64::from(mesh.index_count / 3),
                    1,
                );
            }
        }
        if let Some(mesh) = &u.river_water {
            pass.set_pipeline(self.flow_water_pipe.select(multibounce));
            bind_groups(pass);
            pass.set_vertex_buffer(0, mesh.vertices.slice(..));
            pass.set_index_buffer(mesh.indices.slice(..), w::IndexFormat::Uint32);
            pass.draw_indexed(0..mesh.index_count, 0, 0..1);
            super::gpu_profile::record_draw(
                super::gpu_profile::DrawKind::World,
                u64::from(mesh.index_count / 3),
                1,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn water_pipeline_blend_and_selection_follow_refraction() {
        assert_eq!(
            WaterPipelineKind::LegacyBlended.blend_state(),
            Some(w::BlendState::ALPHA_BLENDING)
        );
        assert_eq!(WaterPipelineKind::LegacyBlended.vertex_entry(), "water_vs");
        assert_eq!(WaterPipelineKind::LegacyBlended.fragment_entry(), "water_fs");

        assert_eq!(WaterPipelineKind::OpaqueCore.blend_state(), None);
        assert_eq!(WaterPipelineKind::OpaqueCore.vertex_entry(), "water_vs");
        assert_eq!(
            WaterPipelineKind::OpaqueCore.fragment_entry(),
            "water_opaque_fs"
        );

        assert_eq!(
            WaterPipelineKind::FeatherEdge.blend_state(),
            Some(w::BlendState::ALPHA_BLENDING)
        );
        assert_eq!(WaterPipelineKind::FeatherEdge.vertex_entry(), "water_vs");
        assert_eq!(
            WaterPipelineKind::FeatherEdge.fragment_entry(),
            "water_edge_fs"
        );

        assert_eq!(
            WaterPipelineKind::FlowRiver.blend_state(),
            Some(w::BlendState::ALPHA_BLENDING)
        );
        assert_eq!(WaterPipelineKind::FlowRiver.vertex_entry(), "river_water_vs");
        assert_eq!(
            WaterPipelineKind::FlowRiver.fragment_entry(),
            "flow_water_fs"
        );
        assert_eq!(
            WaterPipelineKind::FlowRiver.vertex_stride(),
            size_of::<RiverWaterVertex>() as u64
        );

        assert!(!use_refract_water_split(None));

        let mut uniforms = OutdoorUniformsGpu::zeroed();
        assert!(!use_refract_water_split(Some(&uniforms)));

        uniforms.water_refr[0] = 1.0;
        assert!(use_refract_water_split(Some(&uniforms)));
    }

    #[test]
    fn terrain_surface_rule_digest_preserves_legacy_format_and_hashes_opt_in_fields() {
        let def = TerrainSurfaceRule::default();
        let legacy_fmt = "TerrainSurfaceRule { sand_above_water_m: 1.2, sand_fade_m: 0.8, rock_normal_y: [0.62, 0.86], snow: None, rock_above_m: None }";
        assert_eq!(format!("{:?}", TerrainSurfaceRuleDigest(&def)), legacy_fmt);

        let digest_bytes = |rule: TerrainSurfaceRule| -> Vec<u8> {
            let mut hf = TerrainHeightfield::new(16.0, 3, [0.0, 0.0], Arc::new(vec![0.0; 9]));
            hf.surface = rule;
            let scene = OutdoorScene {
                heightfield: Some(Arc::new(hf)),
                ..OutdoorScene::default()
            };
            let mut out = Vec::new();
            scene.digest_into(&mut |b| out.extend_from_slice(b), &mut |_| {});
            out
        };
        let base = digest_bytes(def);

        // Disabled `far_material` stays omitted even when builder populated inactive subfields.
        let mut disabled_fm = def;
        disabled_fm.far_material.forest.enabled = true;
        disabled_fm.far_material.snow.enabled = true;
        disabled_fm.far_material.rock.detail_scale_m = 42.0;
        assert_eq!(format!("{:?}", TerrainSurfaceRuleDigest(&disabled_fm)), legacy_fmt);
        assert_eq!(digest_bytes(disabled_fm), base);

        for (name, mut rule) in [
            ("rock_slope_noise_deg", def),
            ("rock_noise_scale_m", def),
            ("edge_softness", def),
            ("height_blend", def),
        ] {
            match name {
                "rock_slope_noise_deg" => rule.rock_slope_noise_deg = 8.0,
                "rock_noise_scale_m" => rule.rock_noise_scale_m = 4.0,
                "edge_softness" => rule.edge_softness = 0.35,
                "height_blend" => rule.height_blend = true,
                _ => unreachable!(),
            }
            let formatted = format!("{:?}", TerrainSurfaceRuleDigest(&rule));
            assert!(
                formatted.contains("rock_slope_noise_deg") && !formatted.contains("far_material"),
                "opt-in `{name}` should emit rock fields while omitting disabled far_material: {formatted}"
            );
            assert_ne!(
                digest_bytes(rule),
                base,
                "changing opt-in TerrainSurfaceRule::{name} must change OutdoorScene::digest_into"
            );
        }

        // Enabled `far_material` is hashed and sensitive to subfield changes.
        let mut fm_on = def;
        fm_on.far_material.enabled = true;
        let fm_digest = digest_bytes(fm_on);
        assert_ne!(fm_digest, base, "enabling far_material must change OutdoorScene::digest_into");
        let mut fm_tweaked = fm_on;
        fm_tweaked.far_material.rock.detail_scale_m = 64.0;
        assert_ne!(
            digest_bytes(fm_tweaked),
            fm_digest,
            "changing enabled far_material subfield must change OutdoorScene::digest_into"
        );

        // When both opt-in groups are active, the adapter matches the derived Debug output verbatim.
        let mut both = fm_on;
        both.height_blend = true;
        assert_eq!(format!("{:?}", TerrainSurfaceRuleDigest(&both)), format!("{both:?}"));
    }

    #[test]
    fn outdoor_sky_digest_preserves_legacy_format_and_hashes_night_fields() {
        for sky in [OutdoorSky::daylight(), OutdoorSky::golden_hour(), OutdoorSky::misty_dawn()] {
            assert!(sky.is_night_default(), "legacy sky preset must be night-default");
            let formatted = format!("{:?}", OutdoorSkyDigest(&sky));
            assert!(
                !formatted.contains("night_factor")
                    && !formatted.contains("star_intensity")
                    && !formatted.contains("moon_phase"),
                "default-OFF OutdoorSkyDigest must omit night fields for digest parity: {formatted}"
            );
            assert!(formatted.starts_with("OutdoorSky { zenith_color: "));
            assert!(formatted.ends_with("sun_disc_deg: 0.0 }"));
        }

        let digest_bytes = |sky: OutdoorSky| -> Vec<u8> {
            let scene = OutdoorScene {
                sky,
                ..OutdoorScene::default()
            };
            let mut out = Vec::new();
            scene.digest_into(&mut |b| out.extend_from_slice(b), &mut |_| {});
            out
        };

        let base = digest_bytes(OutdoorSky::daylight());
        let night = OutdoorSky::night();
        assert!(!night.is_night_default());
        let night_fmt = format!("{:?}", OutdoorSkyDigest(&night));
        assert_eq!(night_fmt, format!("{night:?}"));
        let night_digest = digest_bytes(night);
        assert_ne!(night_digest, base);

        let mut crescent = night;
        crescent.moon_phase = 0.2;
        assert_ne!(digest_bytes(crescent), night_digest);

        let mut dimmer_stars = night;
        dimmer_stars.star_intensity = 0.4;
        assert_ne!(digest_bytes(dimmer_stars), night_digest);
    }
}
