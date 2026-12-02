//! Chunked heightfield terrain (CDLOD).
//!
//! One shared `GRID`×`GRID` quad mesh is instanced once per selected quadtree node. The vertex
//! shader reads heights from an `R32Float` texture (`textureLoad` + manual bilinear, because
//! 32-bit float textures are not filterable everywhere) and morphs odd grid vertices onto their
//! even neighbours as the node approaches the next coarser LOD range, so neighbouring levels meet
//! without cracks or popping. Node selection runs on the CPU every frame against the camera
//! frustum (main view) or each cascade's light frustum (shadows, one LOD coarser by default),
//! using a min/max height pyramid for conservative node bounds.
//!
//! An optional far ring (a second, coarser heightfield centred on the near one) uses the same
//! path from its own textures. It is drawn only outside the near field (hole) and fades into the
//! sky towards its outer radius, so distant mountains are real geometry without a visible world
//! end. Nothing in here is scene-specific: every number is either part of the data or a
//! documented default in [`TerrainLod`] / [`TerrainSurfaceRule`].
use super::*;
use glam::{Mat4, Vec3, Vec4};

/// Quads per node side of the shared grid mesh.
pub const TERRAIN_CHUNK_GRID: u32 = 32;
const GRID: u32 = TERRAIN_CHUNK_GRID;
const QUADRANT_INDICES: u32 = (GRID / 2) * (GRID / 2) * 6;
const MAX_LEVELS: u32 = 14;

/// Coarse heightfield surrounding the near one, centred on the near field's centre.
#[derive(Clone, Debug)]
pub struct TerrainFarRing {
    /// Side length in metres of the square ring field (e.g. 24 km).
    pub size_m: f32,
    /// Samples per side; `heights.len() == resolution²`, row-major with +X along a row.
    pub resolution: u32,
    pub heights: Arc<Vec<f32>>,
}

/// Data-driven rule and appearance for one far-terrain material layer (grass, forest, rock, snow).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FarMaterialLayer {
    /// Whether this layer participates in far-terrain material splitting.
    pub enabled: bool,
    /// Altitude window `[min_m, max_m]` in world metres.
    pub height_m: [f32; 2],
    /// Soft altitude transition width (metres).
    pub height_blend_m: f32,
    /// Slope window `[min_deg, max_deg]` in degrees (`0` = flat, `90` = vertical).
    pub slope_deg: [f32; 2],
    /// Soft slope transition width (degrees).
    pub slope_blend_deg: f32,
    /// Primary linear RGB albedo.
    pub albedo: [f32; 3],
    /// Secondary linear RGB albedo for natural macro variation / strata / stand tone.
    pub albedo_secondary: [f32; 3],
    /// Base PBR roughness in `[0.05, 1.0]`.
    pub roughness: f32,
    /// Multi-scale normal detail perturbation strength (`0` = flat geometric normal).
    pub normal_strength: f32,
    /// Characteristic macro feature scale in metres (`> 0`).
    pub detail_scale_m: f32,
    /// Boundary noise breakup frequency (cycles/km).
    pub noise_freq_per_km: f32,
    /// Boundary noise breakup strength in `[0, 1]`.
    pub noise_strength: f32,
    /// Sun/shaded-aspect snow-line shift strength in `[0, 2]` (`0.0` = off).
    pub aspect_bias: f32,
    /// Baked heightfield concavity (gully/ridge) & macro tonal modulation strength in `[0, 2]` (`0.0` = off).
    pub concavity_bias: f32,
}

impl FarMaterialLayer {
    pub fn default_grass() -> Self {
        Self {
            enabled: true,
            height_m: [-50.0, 1150.0],
            height_blend_m: 220.0,
            slope_deg: [0.0, 34.0],
            slope_blend_deg: 9.0,
            albedo: [0.105, 0.165, 0.052],
            albedo_secondary: [0.178, 0.164, 0.072],
            roughness: 0.88,
            normal_strength: 0.30,
            detail_scale_m: 95.0,
            noise_freq_per_km: 1.6,
            noise_strength: 0.55,
            aspect_bias: 0.0,
            concavity_bias: 0.0,
        }
    }

    pub fn default_forest() -> Self {
        Self {
            enabled: true,
            height_m: [5.0, 1280.0],
            height_blend_m: 140.0,
            slope_deg: [0.0, 38.0],
            slope_blend_deg: 8.0,
            albedo: [0.036, 0.068, 0.028],
            albedo_secondary: [0.092, 0.118, 0.038],
            roughness: 0.86,
            normal_strength: 0.72,
            detail_scale_m: 42.0,
            noise_freq_per_km: 2.2,
            noise_strength: 0.65,
            aspect_bias: 0.0,
            concavity_bias: 0.0,
        }
    }

    pub fn default_rock() -> Self {
        Self {
            enabled: true,
            height_m: [920.0, 10_000.0],
            height_blend_m: 260.0,
            slope_deg: [30.0, 90.0],
            slope_blend_deg: 9.0,
            albedo: [0.145, 0.150, 0.158],
            albedo_secondary: [0.235, 0.212, 0.178],
            roughness: 0.88,
            normal_strength: 0.90,
            detail_scale_m: 130.0,
            noise_freq_per_km: 2.0,
            noise_strength: 0.65,
            aspect_bias: 0.0,
            concavity_bias: 0.0,
        }
    }

    pub fn default_snow() -> Self {
        Self {
            enabled: true,
            height_m: [1000.0, 10_000.0],
            height_blend_m: 220.0,
            slope_deg: [0.0, 42.0],
            slope_blend_deg: 10.0,
            albedo: [0.76, 0.80, 0.86],
            albedo_secondary: [0.56, 0.63, 0.72],
            roughness: 0.62,
            normal_strength: 0.34,
            detail_scale_m: 110.0,
            noise_freq_per_km: 3.0,
            noise_strength: 0.75,
            aspect_bias: 0.0,
            concavity_bias: 0.0,
        }
    }
}

/// Data-driven far-terrain material stack split by altitude and slope into grass, forest, rock,
/// and snow, with footprint-filtered multi-scale normal and albedo detail.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerrainFarMaterial {
    /// When false, chunked terrain uses only the legacy near-field shading path (bit-identical).
    pub enabled: bool,
    /// Camera distance band `[start_m, end_m]` over which the far-terrain material fades in.
    pub fade_distance_m: [f32; 2],
    /// Global multiplier for far normal detail strength (`1.0` default).
    pub normal_detail: f32,
    pub grass: FarMaterialLayer,
    pub forest: FarMaterialLayer,
    pub rock: FarMaterialLayer,
    pub snow: FarMaterialLayer,
}

impl Default for TerrainFarMaterial {
    fn default() -> Self {
        Self {
            enabled: false,
            fade_distance_m: [450.0, 1350.0],
            normal_detail: 1.0,
            grass: FarMaterialLayer::default_grass(),
            forest: FarMaterialLayer::default_forest(),
            rock: FarMaterialLayer::default_rock(),
            snow: FarMaterialLayer::default_snow(),
        }
    }
}

/// Generic surface rule for chunked terrain, which has no per-vertex biome weights.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerrainSurfaceRule {
    /// Sand covers ground up to this height above the water level (metres).
    pub sand_above_water_m: f32,
    /// Sand fades into grass over this height band (metres).
    pub sand_fade_m: f32,
    /// Rock blend on the surface normal's Y: full rock below `[0]`, none above `[1]`.
    pub rock_normal_y: [f32; 2],
    /// Snow cover by height and slope (none by default).
    pub snow: Option<TerrainSnowRule>,
    /// Bare rock on every slope above `[height_m, blend_m]` (alpine zone above the treeline);
    /// `None` keeps rock to the slope rule only.
    pub rock_above_m: Option<[f32; 2]>,
    /// World-space slope-threshold noise amplitude for rock/cliff transitions (degrees; 0 = off).
    pub rock_slope_noise_deg: f32,
    /// Primary world-space wavelength of cliff slope breakup noise (metres).
    pub rock_noise_scale_m: f32,
    /// Height-blend window width for terrain layer splatting (default 0.18).
    pub edge_softness: f32,
    /// Enable material height-map / roughness-proxy height-lerp (false keeps legacy AO*0.35).
    pub height_blend: bool,
    /// Data-driven far-terrain material layers (grass, forest, rock, snow) with normal detail.
    pub far_material: TerrainFarMaterial,
}

impl TerrainSurfaceRule {
    // The same normalized inputs drive specialization and the field uniform.
    fn rock_transition(&self) -> [f32; 4] {
        let rock_noise_rad = self.rock_slope_noise_deg.clamp(0.0, 45.0).to_radians();
        let edge_softness = self.edge_softness.clamp(0.02, 1.0);
        let height_blend_mode = if self.height_blend
            || rock_noise_rad > 0.0
            || (edge_softness - 0.18).abs() > 1e-4
        {
            1.0
        } else {
            0.0
        };
        [
            rock_noise_rad,
            1.0 / self.rock_noise_scale_m.max(0.1),
            edge_softness,
            height_blend_mode,
        ]
    }
}

impl Default for TerrainSurfaceRule {
    fn default() -> Self {
        Self {
            sand_above_water_m: 1.2,
            sand_fade_m: 0.8,
            rock_normal_y: [0.62, 0.86],
            snow: None,
            rock_above_m: None,
            rock_slope_noise_deg: 0.0,
            rock_noise_scale_m: 6.5,
            edge_softness: 0.18,
            height_blend: false,
            far_material: TerrainFarMaterial::default(),
        }
    }
}

/// Snow on the chunked terrain (near field and far ring): full cover from `height_m + blend_m`
/// upwards on surfaces whose normal Y is above `normal_y[1]`, none below `height_m` or on slopes
/// steeper than `normal_y[0]`. `noise_m` jitters the snow line by up to that many metres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerrainSnowRule {
    pub height_m: f32,
    pub blend_m: f32,
    pub normal_y: [f32; 2],
    /// Linear albedo of the snow.
    pub albedo: [f32; 3],
    pub noise_m: f32,
}

impl Default for TerrainSnowRule {
    fn default() -> Self {
        Self {
            height_m: 1800.0,
            blend_m: 150.0,
            normal_y: [0.6, 0.8],
            albedo: [0.82, 0.85, 0.9],
            noise_m: 120.0,
        }
    }
}

/// Level-of-detail controls (defaults are generic, not tuned for a particular scene).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerrainLod {
    /// Finest LOD range as a multiple of the finest node size; each coarser level doubles it.
    /// Values below ~4.5 can produce cracks between levels (see the selection unit test).
    pub range_factor: f32,
    /// Morph starts at this fraction between the previous and the current LOD range.
    pub morph_start: f32,
    /// Shadow passes select nodes this many levels coarser than the main view.
    pub shadow_lod_shift: u32,
    /// Far ring fades into the sky between these fractions of its half size.
    pub far_fade: [f32; 2],
}

impl Default for TerrainLod {
    fn default() -> Self {
        Self {
            range_factor: 5.0,
            morph_start: 0.66,
            shadow_lod_shift: 1,
            far_fade: [0.72, 0.98],
        }
    }
}

/// Forest canopy on the chunked terrain (P-14, docs/08 §8.3n): the far vegetation tier. A mask
/// per field (same grid as its heights: RGBA8 = density, biome 1 weight, biome 2 weight, stand
/// tone) and per-biome canopy tiles baked from the forest's trees. Beyond `fade_m[0]` from the
/// camera the terrain rises by up to `shell_m` over forest and shades as canopy, fully from
/// `fade_m[1]` (the band where the impostor tier dithers out).
#[derive(Clone, Debug)]
pub struct TerrainCanopy {
    pub near_mask: Arc<Vec<[u8; 4]>>,
    /// Far-ring mask (required when the field has a far ring).
    pub far_mask: Option<Arc<Vec<[u8; 4]>>>,
    /// Per-biome tiles (equal sizes): sRGB albedo + coverage, normal + height.
    pub albedo: Vec<Arc<agf_core::mesh::Image>>,
    pub normal_height: Vec<Arc<agf_core::mesh::Image>>,
    pub tile_m: f32,
    /// Metres represented by tile height 1.
    pub height_scale_m: f32,
    pub shell_m: f32,
    pub fade_m: [f32; 2],
    pub parallax: f32,
    /// Forest-litter terrain layer under the forest (near field and ring).
    pub floor_layer: bool,
}

/// River material inputs for the near field.
#[derive(Clone, Debug)]
pub struct TerrainRiverWetness {
    /// Row-major wet-bank mask aligned to the near heights.
    pub mask: Arc<Vec<u8>>,
    /// World-space elevation of the same plane used to draw the river surface.
    pub level_m: f32,
}

/// Square heightfield rendered through the chunked (CDLOD) path.
#[derive(Clone, Debug)]
pub struct TerrainHeightfield {
    /// Side length in metres.
    pub size_m: f32,
    /// Samples per side; `heights.len() == resolution²`, row-major (+X along a row, rows along +Z).
    pub resolution: u32,
    /// World XZ of the minimum corner (sample `[0, 0]`).
    pub origin: [f32; 2],
    pub heights: Arc<Vec<f32>>,
    pub river_wetness: Option<TerrainRiverWetness>,
    pub far_ring: Option<TerrainFarRing>,
    /// XZ rect `[min_x, min_z, max_x, max_z]` owned by the scene's authored triangle-mesh
    /// terrain (`OutdoorScene::terrain_vertices`). The near field is not drawn inside it, and the
    /// mesh terrain is drawn (and casts shadows) alongside the chunked terrain instead of being
    /// replaced by it. The heights under the rect should follow the mesh so the seam is closed.
    pub mesh_hole: Option<[f32; 4]>,
    pub surface: TerrainSurfaceRule,
    pub lod: TerrainLod,
    /// Far forest tier (none: no forest; the terrain renders exactly as before).
    pub canopy: Option<TerrainCanopy>,
}

impl PartialEq for TerrainHeightfield {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

impl TerrainHeightfield {
    pub fn new(size_m: f32, resolution: u32, origin: [f32; 2], heights: Arc<Vec<f32>>) -> Self {
        Self {
            size_m,
            resolution,
            origin,
            heights,
            river_wetness: None,
            far_ring: None,
            mesh_hole: None,
            surface: TerrainSurfaceRule::default(),
            lod: TerrainLod::default(),
            canopy: None,
        }
    }

    /// World XZ of the far ring's minimum corner (the ring is centred on this field).
    pub fn far_ring_origin(&self) -> Option<[f32; 2]> {
        let ring = self.far_ring.as_ref()?;
        let c = self.centre();
        Some([c[0] - ring.size_m * 0.5, c[1] - ring.size_m * 0.5])
    }

    pub fn centre(&self) -> [f32; 2] {
        [
            self.origin[0] + self.size_m * 0.5,
            self.origin[1] + self.size_m * 0.5,
        ]
    }

    pub fn validate(&self, max_texture_dimension: u32) -> anyhow::Result<()> {
        let check = |name: &str, size: f32, res: u32, len: usize| -> anyhow::Result<()> {
            ensure!(
                size.is_finite() && size > 0.0,
                "{name}: size_m must be positive"
            );
            ensure!(
                (2..=max_texture_dimension).contains(&res),
                "{name}: resolution {res} outside 2..={max_texture_dimension}"
            );
            ensure!(
                len == (res as usize) * (res as usize),
                "{name}: {len} heights for resolution {res}"
            );
            Ok(())
        };
        check(
            "heightfield",
            self.size_m,
            self.resolution,
            self.heights.len(),
        )?;
        ensure!(
            self.heights.iter().all(|h| h.is_finite()),
            "heightfield: non-finite height"
        );
        if let Some(wetness) = &self.river_wetness {
            ensure!(wetness.mask.len() == self.heights.len(), "heightfield: invalid river wetness mask length");
            ensure!(wetness.level_m.is_finite(), "heightfield: non-finite river level");
        }
        if let Some(r) = &self.far_ring {
            check("far_ring", r.size_m, r.resolution, r.heights.len())?;
            ensure!(
                r.size_m > self.size_m,
                "far_ring must be larger than the near field"
            );
            ensure!(
                r.heights.iter().all(|h| h.is_finite()),
                "far_ring: non-finite height"
            );
        }
        if let Some([x0, z0, x1, z1]) = self.mesh_hole {
            ensure!(
                [x0, z0, x1, z1].iter().all(|v| v.is_finite()) && x0 < x1 && z0 < z1,
                "mesh_hole must be a finite rect with min < max"
            );
        }
        if let Some(s) = &self.surface.snow {
            ensure!(
                s.height_m.is_finite() && s.blend_m.is_finite() && s.blend_m >= 0.0,
                "snow: height_m finite and blend_m >= 0 required"
            );
        }
        let fm = &self.surface.far_material;
        if fm.enabled {
            ensure!(
                fm.fade_distance_m[0].is_finite()
                    && fm.fade_distance_m[1].is_finite()
                    && fm.fade_distance_m[0] >= 0.0
                    && fm.fade_distance_m[0] < fm.fade_distance_m[1],
                "far_material: fade_distance_m must be 0 <= start < end"
            );
            ensure!(
                fm.normal_detail.is_finite() && fm.normal_detail >= 0.0,
                "far_material: normal_detail must be non-negative"
            );
            for (name, l) in [
                ("grass", &fm.grass),
                ("forest", &fm.forest),
                ("rock", &fm.rock),
                ("snow", &fm.snow),
            ] {
                if !l.enabled {
                    continue;
                }
                ensure!(
                    l.height_m[0].is_finite()
                        && l.height_m[1].is_finite()
                        && l.height_m[0] <= l.height_m[1]
                        && l.height_blend_m.is_finite()
                        && l.height_blend_m >= 0.0,
                    "far_material.{name}: invalid height window"
                );
                ensure!(
                    l.slope_deg[0].is_finite()
                        && l.slope_deg[1].is_finite()
                        && l.slope_deg[0] <= l.slope_deg[1]
                        && l.slope_blend_deg.is_finite()
                        && l.slope_blend_deg >= 0.0,
                    "far_material.{name}: invalid slope window"
                );
                ensure!(
                    l.detail_scale_m.is_finite()
                        && l.detail_scale_m > 0.0
                        && l.roughness.is_finite()
                        && (0.05..=1.0).contains(&l.roughness)
                        && l.normal_strength.is_finite()
                        && l.normal_strength >= 0.0
                        && l.aspect_bias.is_finite()
                        && (0.0..=2.0).contains(&l.aspect_bias)
                        && l.concavity_bias.is_finite()
                        && (0.0..=2.0).contains(&l.concavity_bias),
                    "far_material.{name}: invalid material parameters"
                );
            }
        }
        ensure!(
            self.lod.range_factor > 1.0 && (0.0..1.0).contains(&self.lod.morph_start),
            "lod: range_factor > 1 and morph_start in [0,1) required"
        );
        if let Some(c) = &self.canopy {
            ensure!(
                c.near_mask.len() == self.heights.len(),
                "canopy: near mask must match the height grid"
            );
            if let Some(r) = &self.far_ring {
                ensure!(
                    c.far_mask.as_ref().is_some_and(|m| m.len() == r.heights.len()),
                    "canopy: far mask must match the far ring grid"
                );
            }
            ensure!(
                !c.albedo.is_empty()
                    && c.albedo.len() == c.normal_height.len()
                    && c.albedo.len() <= 3
                    && c.albedo.iter().chain(&c.normal_height).all(|i| {
                        [i.width, i.height] == [c.albedo[0].width, c.albedo[0].height]
                            && i.rgba.len() == (i.width * i.height * 4) as usize
                    }),
                "canopy: 1..=3 equally sized albedo / normal-height tile pairs required"
            );
            ensure!(
                c.tile_m > 0.0 && c.shell_m >= 0.0 && c.fade_m[0] < c.fade_m[1],
                "canopy: tile_m > 0, shell_m >= 0 and fade_m increasing required"
            );
        }
        Ok(())
    }
}

/// Per-frame chunk counts (debug/perf counter).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TerrainChunkStats {
    /// Node patches drawn for the near field in the main view.
    pub near: u32,
    /// Node patches drawn for the far ring in the main view.
    pub far: u32,
    /// Node patches drawn into each shadow cascade.
    pub shadow: [u32; lighting::CASCADES],
    /// Instanced draw calls issued for the main view.
    pub draw_calls: u32,
    /// Main-view patches that cross the hole or the outer radius and use the discard shaders
    /// (the rest keep early depth / hidden-surface removal).
    pub cut: u32,
}

impl TerrainChunkStats {
    pub fn main_total(&self) -> u32 {
        self.near + self.far
    }
}

// ---------------------------------------------------------------------------------------------
// CPU quadtree
// ---------------------------------------------------------------------------------------------

/// GPU instance: `node = [origin_x, origin_z, size, level]`, `morph = [start, end, 0, 0]`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct NodeInstance {
    pub node: [f32; 4],
    pub morph: [f32; 4],
}

/// Index-range groups per patch: `[full, quadrant 0..4]`.
pub(crate) const RANGES: usize = 5;

/// Selected patches grouped by index range and cut: `[g]` for `g < RANGES` needs no hole/outer
/// cut (drawn with the discard-free shaders, so the GPU keeps early depth / hidden-surface
/// removal), `[RANGES + g]` crosses the hole or the outer radius and is drawn with the cutting
/// (discard) shaders.
pub(crate) type Groups = [Vec<NodeInstance>; 2 * RANGES];

#[derive(Clone, Copy)]
pub(crate) struct Selector<'a> {
    pub cam: Vec3,
    pub planes: &'a [Vec4; 6],
    /// LOD ranges indexed by level (0 = finest).
    pub ranges: &'a [f32],
    pub morph_start: f32,
    /// Skip boxes fully inside this XZ rect `[min_x, min_z, max_x, max_z]`.
    pub hole: Option<[f32; 4]>,
    /// Skip boxes entirely farther than `r` (XZ) from `centre`.
    pub outer: Option<([f32; 2], f32)>,
}

pub(crate) struct Quadtree {
    origin: [f32; 2],
    size: f32,
    #[cfg_attr(not(test), allow(dead_code))]
    resolution: u32,
    /// Root level index; level 0 is the finest.
    top: u32,
    /// `minmax[l]` holds `n_l × n_l` `[min, max]` with `n_l = 2^(top - l)`.
    minmax: Vec<Vec<[f32; 2]>>,
}

impl Quadtree {
    pub fn build(origin: [f32; 2], size: f32, resolution: u32, heights: &[f32]) -> Self {
        let cells = (resolution - 1) as f32 / GRID as f32;
        let top = if cells <= 1.0 {
            0
        } else {
            (cells.log2().round() as u32).min(MAX_LEVELS - 1)
        };
        let n0 = 1usize << top;
        let res = resolution as usize;
        let span = (resolution - 1) as f32;
        let mut level0 = vec![[0.0f32; 2]; n0 * n0];
        for iz in 0..n0 {
            let z0 = ((iz as f32 / n0 as f32) * span).floor() as usize;
            let z1 = (((iz + 1) as f32 / n0 as f32) * span).ceil().min(span) as usize;
            for ix in 0..n0 {
                let x0 = ((ix as f32 / n0 as f32) * span).floor() as usize;
                let x1 = (((ix + 1) as f32 / n0 as f32) * span).ceil().min(span) as usize;
                let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
                for z in z0..=z1 {
                    for &h in &heights[z * res + x0..=z * res + x1] {
                        lo = lo.min(h);
                        hi = hi.max(h);
                    }
                }
                level0[iz * n0 + ix] = [lo, hi];
            }
        }
        let mut minmax = vec![level0];
        for l in 1..=top {
            let prev = &minmax[l as usize - 1];
            let np = 1usize << (top - l + 1);
            let n = np / 2;
            let mut cur = vec![[0.0f32; 2]; n * n];
            for iz in 0..n {
                for ix in 0..n {
                    let mut lo = f32::INFINITY;
                    let mut hi = f32::NEG_INFINITY;
                    for (dx, dz) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let c = prev[(iz * 2 + dz) * np + ix * 2 + dx];
                        lo = lo.min(c[0]);
                        hi = hi.max(c[1]);
                    }
                    cur[iz * n + ix] = [lo, hi];
                }
            }
            minmax.push(cur);
        }
        Self {
            origin,
            size,
            resolution,
            top,
            minmax,
        }
    }

    /// Raise every node's maximum height by `dy` (geometry displaced above the heights).
    pub fn raise_max(&mut self, dy: f32) {
        for level in &mut self.minmax {
            for mm in level.iter_mut() {
                mm[1] += dy;
            }
        }
    }

    pub fn node_size(&self, level: u32) -> f32 {
        self.size / (1u32 << (self.top - level)) as f32
    }

    pub fn bounds(&self) -> [[f32; 3]; 2] {
        let [lo, hi] = self.minmax[self.top as usize][0];
        [
            [self.origin[0], lo, self.origin[1]],
            [self.origin[0] + self.size, hi, self.origin[1] + self.size],
        ]
    }

    /// LOD ranges for this tree; `coarsen` halves them that many times (shadow passes).
    pub fn ranges(&self, lod: &TerrainLod, coarsen: u32) -> Vec<f32> {
        let base = self.node_size(0) * lod.range_factor * 0.5f32.powi(coarsen as i32);
        (0..=self.top)
            .map(|l| {
                if l == self.top {
                    f32::MAX
                } else {
                    base * (1u32 << l) as f32
                }
            })
            .collect()
    }

    fn node_box(&self, level: u32, ix: u32, iz: u32) -> (Vec3, Vec3) {
        let s = self.node_size(level);
        let n = 1u32 << (self.top - level);
        let [lo, hi] = self.minmax[level as usize][(iz * n + ix) as usize];
        let x = self.origin[0] + ix as f32 * s;
        let z = self.origin[1] + iz as f32 * s;
        (Vec3::new(x, lo, z), Vec3::new(x + s, hi, z + s))
    }

    pub fn select(&self, sel: &Selector<'_>, out: &mut Groups) {
        self.select_node(sel, self.top, 0, 0, out);
    }

    fn instance(&self, sel: &Selector<'_>, level: u32, ix: u32, iz: u32) -> NodeInstance {
        let s = self.node_size(level);
        let end = sel.ranges[level as usize];
        let prev = if level == 0 {
            0.0
        } else {
            sel.ranges[level as usize - 1]
        };
        let start = prev + (end - prev) * sel.morph_start;
        NodeInstance {
            node: [
                self.origin[0] + ix as f32 * s,
                self.origin[1] + iz as f32 * s,
                s,
                level as f32,
            ],
            morph: [start, end, 0.0, 0.0],
        }
    }

    /// The patch box crosses the hole rect or reaches beyond the outer radius, so some of its
    /// fragments must be discarded.
    fn needs_cut(sel: &Selector<'_>, lo: Vec3, hi: Vec3) -> bool {
        if let Some(h) = sel.hole
            && lo.x < h[2]
            && hi.x > h[0]
            && lo.z < h[3]
            && hi.z > h[1]
        {
            return true;
        }
        if let Some((c, r)) = sel.outer {
            let dx = (c[0] - lo.x).abs().max((c[0] - hi.x).abs());
            let dz = (c[1] - lo.z).abs().max((c[1] - hi.z).abs());
            if dx * dx + dz * dz > r * r {
                return true;
            }
        }
        false
    }

    fn skipped(sel: &Selector<'_>, lo: Vec3, hi: Vec3) -> bool {
        if let Some(h) = sel.hole
            && lo.x >= h[0]
            && lo.z >= h[1]
            && hi.x <= h[2]
            && hi.z <= h[3]
        {
            return true;
        }
        if let Some((c, r)) = sel.outer {
            let dx = (c[0] - c[0].clamp(lo.x, hi.x)).abs();
            let dz = (c[1] - c[1].clamp(lo.z, hi.z)).abs();
            if dx * dx + dz * dz > r * r {
                return true;
            }
        }
        !box_in_frustum(sel.planes, lo, hi)
    }

    /// Strugar CDLOD selection. Returns false if the node lies outside its LOD range (the
    /// parent then covers that area itself).
    fn select_node(
        &self,
        sel: &Selector<'_>,
        level: u32,
        ix: u32,
        iz: u32,
        out: &mut Groups,
    ) -> bool {
        let (lo, hi) = self.node_box(level, ix, iz);
        if level != self.top && !sphere_hits_box(sel.cam, sel.ranges[level as usize], lo, hi) {
            return false;
        }
        if Self::skipped(sel, lo, hi) {
            return true;
        }
        if level == 0 || !sphere_hits_box(sel.cam, sel.ranges[level as usize - 1], lo, hi) {
            let cut = usize::from(Self::needs_cut(sel, lo, hi)) * RANGES;
            out[cut].push(self.instance(sel, level, ix, iz));
            return true;
        }
        let mut covered = [false; 4];
        for (q, c) in covered.iter_mut().enumerate() {
            let (qx, qz) = (q as u32 & 1, q as u32 >> 1);
            *c = self.select_node(sel, level - 1, ix * 2 + qx, iz * 2 + qz, out);
        }
        for (q, c) in covered.iter().enumerate() {
            if *c {
                continue;
            }
            let (qx, qz) = (q as u32 & 1, q as u32 >> 1);
            let (clo, chi) = self.node_box(level - 1, ix * 2 + qx, iz * 2 + qz);
            if Self::skipped(sel, clo, chi) {
                continue;
            }
            let cut = usize::from(Self::needs_cut(sel, clo, chi)) * RANGES;
            out[cut + 1 + q].push(self.instance(sel, level, ix, iz));
        }
        true
    }

    #[cfg(test)]
    fn resolution(&self) -> u32 {
        self.resolution
    }
}

fn sphere_hits_box(c: Vec3, r: f32, lo: Vec3, hi: Vec3) -> bool {
    let d = c - c.clamp(lo, hi);
    d.length_squared() <= r * r
}

/// Frustum planes (`a·p + d >= 0` inside) for a wgpu-style (0..1 depth) clip matrix.
pub(crate) fn frustum_planes(m: Mat4) -> [Vec4; 6] {
    let r = [m.row(0), m.row(1), m.row(2), m.row(3)];
    [
        r[3] + r[0],
        r[3] - r[0],
        r[3] + r[1],
        r[3] - r[1],
        r[2],
        r[3] - r[2],
    ]
}

pub(crate) fn box_in_frustum(planes: &[Vec4; 6], lo: Vec3, hi: Vec3) -> bool {
    planes.iter().all(|p| {
        let v = Vec3::new(
            if p.x >= 0.0 { hi.x } else { lo.x },
            if p.y >= 0.0 { hi.y } else { lo.y },
            if p.z >= 0.0 { hi.z } else { lo.z },
        );
        p.truncate().dot(v) + p.w >= 0.0
    })
}

/// Shared grid indices ordered by quadrant so partial parents draw index sub-ranges.
fn grid_indices() -> Vec<u16> {
    let stride = GRID + 1;
    let half = GRID / 2;
    let mut out = Vec::with_capacity((GRID * GRID * 6) as usize);
    for q in 0..4u32 {
        let (qx, qz) = (q & 1, q >> 1);
        for z in qz * half..(qz + 1) * half {
            for x in qx * half..(qx + 1) * half {
                let i0 = z * stride + x;
                let (i1, i2) = (i0 + 1, i0 + stride);
                let i3 = i2 + 1;
                // CCW seen from +Y (front face, matches the mesh terrain winding).
                out.extend([i0, i2, i1, i1, i2, i3].map(|i| i as u16));
            }
        }
    }
    out
}

fn height_bounds(heights: &[f32]) -> (f32, f32) {
    let (lo, hi) = heights
        .iter()
        .copied()
        .filter(|h| h.is_finite())
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), h| {
            (a.min(h), b.max(h))
        });
    if lo.is_finite() && hi.is_finite() {
        (lo, (hi - lo).max(0.0))
    } else {
        (0.0, 0.0)
    }
}

fn encode_height_snorm(h: f32, min_h: f32, span_h: f32) -> i8 {
    let u = if span_h > 1e-6 {
        ((h - min_h) / span_h).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (u * 254.0 - 127.0).round().clamp(-127.0, 127.0) as i8
}

fn compute_normals(
    res: u32,
    spacing: f32,
    heights: &[f32],
    min_h: f32,
    span_h: f32,
) -> Vec<[i8; 4]> {
    let n = res as usize;
    let at = |x: usize, z: usize| heights[z * n + x];
    let mut out = vec![[0i8; 4]; n * n];
    for z in 0..n {
        for x in 0..n {
            let (xl, xr) = (x.saturating_sub(1), (x + 1).min(n - 1));
            let (zl, zr) = (z.saturating_sub(1), (z + 1).min(n - 1));
            let dx = (at(xr, z) - at(xl, z)) / ((xr - xl).max(1) as f32 * spacing);
            let dz = (at(x, zr) - at(x, zl)) / ((zr - zl).max(1) as f32 * spacing);
            let v = Vec3::new(-dx, 1.0, -dz).normalize();
            let q = |c: f32| (c * 127.0).round().clamp(-127.0, 127.0) as i8;
            // Pack normalized height into the unused alpha channel so fragment far-terrain
            // shadows never read the vertex-only R32Float `hf_height` binding.
            // (On showcase-engine's Rgba8Unorm `hf_maps` layer 0, encode `u` as `u8` in 0..=255.)
            let qa = encode_height_snorm(at(x, z), min_h, span_h);
            out[z * n + x] = [q(v.x), q(v.y), q(v.z), qa];
        }
    }
    out
}

/// Multi-scale heightfield concavity (`+` = concave gully/couloir, `-` = convex ridge/spur)
/// encoded as snorm `i8` for `hf_normal` array layer 1 `.r` so distant shading gets baked
/// erosion relief with zero extra texture bindings and without colliding with layer 0's height.
fn compute_concavity(res: u32, spacing: f32, heights: &[f32]) -> Vec<i8> {
    let n = res as usize;
    let at = |x: usize, z: usize| heights[z * n + x];
    let mut out = vec![0i8; n * n];
    for z in 0..n {
        for x in 0..n {
            let h_c = at(x, z);
            let mut conc = 0.0f32;
            for &(r, w) in &[(2usize, 0.30f32), (6usize, 0.40f32), (16usize, 0.30f32)] {
                let xl2 = x.saturating_sub(r);
                let xr2 = (x + r).min(n - 1);
                let zl2 = z.saturating_sub(r);
                let zr2 = (z + r).min(n - 1);
                let ring_avg = (at(xl2, z)
                    + at(xr2, z)
                    + at(x, zl2)
                    + at(x, zr2)
                    + at(xl2, zl2)
                    + at(xr2, zl2)
                    + at(xl2, zr2)
                    + at(xr2, zr2))
                    * 0.125;
                let denom = (r as f32 * spacing * 0.30).max(1.0);
                conc += ((ring_avg - h_c) / denom).clamp(-1.0, 1.0) * w;
            }
            out[z * n + x] = (conc.clamp(-1.0, 1.0) * 127.0).round().clamp(-127.0, 127.0) as i8;
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// GPU resources
// ---------------------------------------------------------------------------------------------

#[repr(C, align(16))]
#[derive(Clone, Copy, Pod, Zeroable)]
struct FarLayerGpu {
    /// min_height_m, max_height_m, height_blend_m, enabled (0/1)
    height: [f32; 4],
    /// min_slope_deg, max_slope_deg, slope_blend_deg, detail_scale_m
    slope_scale: [f32; 4],
    /// primary albedo rgb, roughness
    albedo_rough: [f32; 4],
    /// secondary albedo rgb, normal_strength
    albedo2_norm: [f32; 4],
    /// noise_freq_per_km, noise_strength, aspect_bias, concavity_bias
    noise: [f32; 4],
}

impl FarLayerGpu {
    fn from_layer(l: &FarMaterialLayer) -> Self {
        Self {
            height: [
                l.height_m[0],
                l.height_m[1],
                l.height_blend_m.max(1.0),
                f32::from(l.enabled),
            ],
            slope_scale: [
                l.slope_deg[0],
                l.slope_deg[1],
                l.slope_blend_deg.max(1.0),
                l.detail_scale_m.max(4.0),
            ],
            albedo_rough: [
                l.albedo[0],
                l.albedo[1],
                l.albedo[2],
                l.roughness.clamp(0.05, 1.0),
            ],
            albedo2_norm: [
                l.albedo_secondary[0],
                l.albedo_secondary[1],
                l.albedo_secondary[2],
                l.normal_strength.max(0.0),
            ],
            noise: [
                l.noise_freq_per_km.max(0.05),
                l.noise_strength.clamp(0.0, 1.0),
                l.aspect_bias.clamp(0.0, 2.0),
                l.concavity_bias.clamp(0.0, 2.0),
            ],
        }
    }
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Pod, Zeroable)]
struct FieldGpu {
    /// origin.x, origin.z, size_m, resolution
    origin_size: [f32; 4],
    /// hole rect min.x, min.z, max.x, max.z (disabled when min > max)
    hole: [f32; 4],
    /// fade centre.x, centre.z, fade start radius, fade end radius (0 = none)
    fade: [f32; 4],
    /// sand height above water, sand fade, rock normal-y low, high
    surface: [f32; 4],
    /// snow start height, blend (0 = no snow), normal-y low, high
    snow: [f32; 4],
    /// snow albedo rgb, snow-line noise metres
    snow_albedo: [f32; 4],
    /// x = 1: sample the screen-space AO/contact term (fields without a hole or outer fade;
    /// the cut fields never sampled it), yz = alpine rock height / blend, w = river wetness on
    flags: [f32; 4],
    /// shell height m (0 = no forest), canopy fade start / end m, canopy tile m
    canopy: [f32; 4],
    /// tile height scale m, parallax, canopy layers, forest-floor layer flag
    canopy2: [f32; 4],
    /// x = river waterline world Y, used only with the river wetness flag.
    river: [f32; 4],
    /// x = min height m, y = height span m, z = 1 quantization step m (0 if flat), w = baked concavity on
    height_range: [f32; 4],
    /// x = slope noise amplitude (rad, 0 = off), y = 1 / noise scale m,
    /// z = height-blend window (default 0.18), w = height-lerp mode (1 = height map / proxy, 0 = legacy)
    rock_transition: [f32; 4],
    /// x = far material enabled (0/1), yz = fade distance start/end m, w = normal detail scale
    far_params: [f32; 4],
    /// Data-driven far-terrain layers: [grass, forest, rock, snow]
    far_layers: [FarLayerGpu; 4],
}

/// Canopy textures shared by every field (1x1 placeholders when the world has no forest).
struct CanopyGpu {
    albedo: w::TextureView,
    normal_height: w::TextureView,
    sampler: w::Sampler,
}

impl CanopyGpu {
    fn new(d: &w::Device, q: &w::Queue, canopy: Option<&TerrainCanopy>) -> Self {
        let placeholder = agf_core::mesh::Image {
            width: 1,
            height: 1,
            rgba: vec![0, 0, 0, 0],
        };
        let (albedo, nh): (Vec<&agf_core::mesh::Image>, Vec<&agf_core::mesh::Image>) = match canopy {
            Some(c) => (
                c.albedo.iter().map(|i| i.as_ref()).collect(),
                c.normal_height.iter().map(|i| i.as_ref()).collect(),
            ),
            None => (vec![&placeholder], vec![&placeholder]),
        };
        Self {
            albedo: super::mips::upload_array(
                d,
                q,
                &albedo,
                Format::Rgba8UnormSrgb,
                super::mips::MipKind::Srgb,
                "forest canopy albedo",
            ),
            normal_height: super::mips::upload_array(
                d,
                q,
                &nh,
                Format::Rgba8Unorm,
                super::mips::MipKind::Linear,
                "forest canopy normal height",
            ),
            sampler: super::mips::material_sampler(d, false),
        }
    }
}

struct Field {
    tree: Quadtree,
    bind_group: w::BindGroup,
    hole: Option<[f32; 4]>,
    outer: Option<([f32; 2], f32)>,
}

impl Field {
    #[allow(clippy::too_many_arguments)]
    fn upload(
        d: &w::Device,
        q: &w::Queue,
        layout: &w::BindGroupLayout,
        outdoor_uniforms: &w::Buffer,
        sampler: &w::Sampler,
        sky_view: &(w::TextureView, w::Sampler),
        origin: [f32; 2],
        size: f32,
        res: u32,
        heights: &[f32],
        mut gpu: FieldGpu,
        mask: Option<&[[u8; 4]]>,
        river_wetness: Option<&[u8]>,
        canopy: &CanopyGpu,
        label: &str,
    ) -> Self {
        let extent = w::Extent3d {
            width: res,
            height: res,
            depth_or_array_layers: 1,
        };
        let make = |format, data: &[u8], name: &str| {
            let tex = d.create_texture(&w::TextureDescriptor {
                label: Some(name),
                size: extent,
                mip_level_count: 1,
                sample_count: 1,
                dimension: w::TextureDimension::D2,
                format,
                usage: Usage::TEXTURE_BINDING | Usage::COPY_DST,
                view_formats: &[],
            });
            q.write_texture(
                w::TexelCopyTextureInfo {
                    texture: &tex,
                    mip_level: 0,
                    origin: w::Origin3d::ZERO,
                    aspect: w::TextureAspect::All,
                },
                data,
                w::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(4 * res),
                    rows_per_image: Some(res),
                },
                extent,
            );
            tex.create_view(&Default::default())
        };
        let bake_concavity = gpu.far_params[0] > 0.5
            && ([0, 2, 3].iter().any(|&index| gpu.far_layers[index].noise[3] > 0.0)
                || gpu.far_layers[3].noise[2] > 0.0);
        let (min_h, span_h) = height_bounds(heights);
        gpu.height_range = [
            min_h,
            span_h,
            if span_h > 1e-6 { span_h / 254.0 } else { 0.0 },
            f32::from(bake_concavity),
        ];
        let height_view = make(Format::R32Float, bytemuck::cast_slice(heights), label);
        let spacing = size / (res - 1) as f32;
        let normals = compute_normals(res, spacing, heights, min_h, span_h);
        // Layer 0 holds normals + quantized height for far-terrain shadows; layer 1 holds
        // optional baked concavity (.r) and/or river wetness (.a) so all three work simultaneously
        // without adding a texture binding.
        let normal_view = {
            let has_aux = river_wetness.is_some() || bake_concavity;
            let layers = if has_aux { 2 } else { 1 };
            let tex = d.create_texture(&w::TextureDescriptor {
                label: Some(label),
                size: w::Extent3d {
                    width: res,
                    height: res,
                    depth_or_array_layers: layers,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: w::TextureDimension::D2,
                format: Format::Rgba8Snorm,
                usage: Usage::TEXTURE_BINDING | Usage::COPY_DST,
                view_formats: &[],
            });
            let write_layer = |layer: u32, data: &[u8]| {
                q.write_texture(
                    w::TexelCopyTextureInfo {
                        texture: &tex,
                        mip_level: 0,
                        origin: w::Origin3d {
                            x: 0,
                            y: 0,
                            z: layer,
                        },
                        aspect: w::TextureAspect::All,
                    },
                    data,
                    w::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(4 * res),
                        rows_per_image: Some(res),
                    },
                    extent,
                );
            };
            write_layer(0, bytemuck::cast_slice(&normals));
            if has_aux {
                let mut aux_layer = vec![[0i8; 4]; (res * res) as usize];
                if bake_concavity {
                    let concavity = compute_concavity(res, spacing, heights);
                    for (px, &c) in aux_layer.iter_mut().zip(&concavity) {
                        px[0] = c;
                    }
                }
                if let Some(wetness) = river_wetness {
                    for (px, &wet) in aux_layer.iter_mut().zip(wetness) {
                        px[3] = ((wet as u16 * 127 + 127) / 255) as i8;
                    }
                }
                write_layer(1, bytemuck::cast_slice(&aux_layer));
            }
            tex.create_view(&w::TextureViewDescriptor {
                dimension: Some(w::TextureViewDimension::D2Array),
                ..Default::default()
            })
        };
        let mask_view = match mask {
            Some(m) => make(Format::Rgba8Unorm, bytemuck::cast_slice(m), "forest mask"),
            None => {
                let tex = d.create_texture_with_data(
                    q,
                    &w::TextureDescriptor {
                        label: Some("no forest mask"),
                        size: w::Extent3d {
                            width: 1,
                            height: 1,
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: w::TextureDimension::D2,
                        format: Format::Rgba8Unorm,
                        usage: Usage::TEXTURE_BINDING | Usage::COPY_DST,
                        view_formats: &[],
                    },
                    w::util::TextureDataOrder::LayerMajor,
                    &[0, 0, 0, 0],
                );
                tex.create_view(&Default::default())
            }
        };
        let params = d.create_buffer_init(&w::util::BufferInitDescriptor {
            label: Some(label),
            contents: bytemuck::bytes_of(&gpu),
            usage: w::BufferUsages::UNIFORM,
        });
        let bind_group = d.create_bind_group(&w::BindGroupDescriptor {
            label: Some(label),
            layout,
            entries: &[
                w::BindGroupEntry {
                    binding: 0,
                    resource: outdoor_uniforms.as_entire_binding(),
                },
                w::BindGroupEntry {
                    binding: 1,
                    resource: w::BindingResource::TextureView(&height_view),
                },
                w::BindGroupEntry {
                    binding: 2,
                    resource: w::BindingResource::TextureView(&normal_view),
                },
                w::BindGroupEntry {
                    binding: 3,
                    resource: w::BindingResource::Sampler(sampler),
                },
                w::BindGroupEntry {
                    binding: 4,
                    resource: params.as_entire_binding(),
                },
                w::BindGroupEntry {
                    binding: 5,
                    resource: w::BindingResource::TextureView(&mask_view),
                },
                w::BindGroupEntry {
                    binding: 6,
                    resource: w::BindingResource::TextureView(&canopy.albedo),
                },
                w::BindGroupEntry {
                    binding: 7,
                    resource: w::BindingResource::TextureView(&canopy.normal_height),
                },
                w::BindGroupEntry {
                    binding: 8,
                    resource: w::BindingResource::Sampler(&canopy.sampler),
                },
                // Sky-view LUT of the atmosphere (ATMOS); 9/10 because P-14's canopy holds 5-8.
                w::BindGroupEntry {
                    binding: 9,
                    resource: w::BindingResource::TextureView(&sky_view.0),
                },
                w::BindGroupEntry {
                    binding: 10,
                    resource: w::BindingResource::Sampler(&sky_view.1),
                },
            ],
        });
        let hole = (gpu.hole[0] < gpu.hole[2]).then_some(gpu.hole);
        let outer = (gpu.fade[3] > 0.0).then_some(([gpu.fade[0], gpu.fade[1]], gpu.fade[3]));
        let mut tree = Quadtree::build(origin, size, res, heights);
        // The canopy shell rises above the ground: keep node bounds conservative.
        if mask.is_some() && gpu.canopy[0] > 0.0 {
            tree.raise_max(gpu.canopy[0] * 1.15);
        }
        Self {
            tree,
            bind_group,
            hole,
            outer,
        }
    }
}

/// Instances for one view (main camera or one cascade), with `(field, group, range)` draws.
struct ViewInstances {
    buffer: w::Buffer,
    capacity: usize,
    draws: Vec<(usize, usize, std::ops::Range<u32>)>,
    counts: [u32; 2],
    cut: u32,
}

impl ViewInstances {
    fn new(d: &w::Device) -> Self {
        let capacity = 1024;
        Self {
            buffer: Self::alloc(d, capacity),
            capacity,
            draws: Vec::new(),
            counts: [0; 2],
            cut: 0,
        }
    }
    fn alloc(d: &w::Device, capacity: usize) -> w::Buffer {
        d.create_buffer(&w::BufferDescriptor {
            label: Some("terrain chunk instances"),
            size: (capacity * size_of::<NodeInstance>()) as u64,
            usage: w::BufferUsages::VERTEX | w::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }
    fn write(&mut self, d: &w::Device, q: &w::Queue, per_field: &[Groups]) {
        self.draws.clear();
        self.counts = [0; 2];
        self.cut = 0;
        let mut all = Vec::new();
        for (f, groups) in per_field.iter().enumerate() {
            for (g, list) in groups.iter().enumerate() {
                if list.is_empty() {
                    continue;
                }
                let start = all.len() as u32;
                all.extend_from_slice(list);
                self.draws.push((f, g, start..all.len() as u32));
                self.counts[f.min(1)] += list.len() as u32;
                if g >= RANGES {
                    self.cut += list.len() as u32;
                }
            }
        }
        if all.len() > self.capacity {
            self.capacity = all.len().next_power_of_two();
            self.buffer = Self::alloc(d, self.capacity);
        }
        if !all.is_empty() {
            q.write_buffer(&self.buffer, 0, bytemuck::cast_slice(&all));
        }
    }
}

pub(crate) struct ChunkTerrain {
    pipe: lighting::ColorPipelines,
    prepass_pipe: w::RenderPipeline,
    /// Far ring into the prepass (only for water SSR/refraction: beyond any AO/contact radius).
    far_prepass_pipe: w::RenderPipeline,
    far_pipe: lighting::ColorPipelines,
    enhanced_pipe: super::lazy::LazyPipeline<lighting::ColorPipelines>,
    enhanced_far_pipe: super::lazy::LazyPipeline<lighting::ColorPipelines>,
    shadow_pipe: w::RenderPipeline,
    shadow_cut_pipe: w::RenderPipeline,
    /// GI terrain bake (ADR-021), set by `with_gi`.
    gi_pipe: Option<[super::lazy::LazyPipeline; 2]>,
    layout: w::BindGroupLayout,
    sampler: w::Sampler,
    /// Sky-view LUT + sampler of the physically based atmosphere (bindings 5, 6; outdoor.wgsl).
    sky_view: (w::TextureView, w::Sampler),
    index_buffer: w::Buffer,
    source: Option<Arc<TerrainHeightfield>>,
    fields: Vec<Field>,
    lod: TerrainLod,
    main: ViewInstances,
    shadows: Vec<ViewInstances>,
    stats: TerrainChunkStats,
    /// Offline terrain ablation bits (see [`TERRAIN_SKIP_FAR`] ..); 0 in normal rendering.
    pub(crate) skip: u16,
}

/// Terrain ablation bits for `Renderer::terrain_profile_skip` (offline profiling only).
pub const TERRAIN_SKIP_FAR: u16 = 1;
pub const TERRAIN_SKIP_NEAR: u16 = 2;
pub const TERRAIN_SKIP_PREPASS: u16 = 4;
pub const TERRAIN_SKIP_SHADOW: u16 = 8;
/// Terrain surface shading replaced by a flat colour and one N.L term.
pub const TERRAIN_FLAT_SHADING: u16 = 16;
pub const TERRAIN_SKIP_FAR_SHADOW: u16 = 32;
pub const TERRAIN_SKIP_FAR_PREPASS: u16 = 64;
/// Layered terrain: procedural noise (macro variation, de-tile mask, snow line) held at its mean.
pub const TERRAIN_NO_NOISE: u16 = 128;
/// Layered terrain: scanned layer textures replaced by a constant sample.
pub const TERRAIN_NO_LAYER_TEXTURES: u16 = 256;
/// Layered terrain: PBR lighting, fog and aerial perspective replaced by albedo x N.L.
pub const TERRAIN_SIMPLE_LIGHTING: u16 = 512;

/// Forest (P-14): terrain draws the forest-coverage classification colours (scene gate).
pub const TERRAIN_FOREST_DEBUG: u16 = 1024;
/// Forest (P-14): the canopy layer is off (no shell, no canopy shading).
pub const TERRAIN_SKIP_CANOPY: u16 = 2048;
/// Forest (P-14): the instanced impostor tier is not drawn.
pub const TERRAIN_SKIP_FOREST_IMPOSTORS: u16 = 4096;

/// Shader-side debug mask (`OutdoorUniforms.wind_fogstart.w`): 1 flat, 2 no noise, 4 no layer
/// textures, 8 simple lighting, 16 forest classification, 32 no canopy.
pub(crate) fn shading_debug_mask(skip: u16) -> f32 {
    let mut m = 0u32;
    for (i, bit) in [
        TERRAIN_FLAT_SHADING,
        TERRAIN_NO_NOISE,
        TERRAIN_NO_LAYER_TEXTURES,
        TERRAIN_SIMPLE_LIGHTING,
        TERRAIN_FOREST_DEBUG,
        TERRAIN_SKIP_CANOPY,
    ]
    .into_iter()
    .enumerate()
    {
        if skip & bit != 0 {
            m |= 1 << i;
        }
    }
    m as f32
}

const INSTANCE_ATTRS: [w::VertexAttribute; 2] = w::vertex_attr_array![
    0 => Float32x4,
    1 => Float32x4,
];

#[allow(clippy::too_many_arguments)]
fn chunk_colour_pipeline(
    d: &w::Device,
    shader: &w::ShaderModule,
    multibounce: &super::shader_hot::LazyShader,
    foliage_shaders: &super::foliage_light::Shaders,
    layout: &w::PipelineLayout,
    samples: u32,
    cache: Option<&w::PipelineCache>,
    fragment: &str,
    enhanced: bool,
) -> lighting::ColorPipelines {
    let instance_layout = w::VertexBufferLayout {
        array_stride: size_of::<NodeInstance>() as u64,
        step_mode: w::VertexStepMode::Instance,
        attributes: &INSTANCE_ATTRS,
    };
    lighting::ColorPipelines::new_with_foliage(
        d,
        w::RenderPipelineDescriptor {
            label: Some(fragment),
            layout: Some(layout),
            vertex: w::VertexState {
                module: shader,
                entry_point: Some("terrain_chunk_vs"),
                buffers: &[Some(instance_layout)],
                compilation_options: Default::default(),
            },
            primitive: w::PrimitiveState {
                cull_mode: Some(w::Face::Back),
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
                entry_point: Some(fragment),
                compilation_options: super::outdoor::terrain_compilation(enhanced),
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
fn chunk_colour_pipelines(
    d: &w::Device,
    shader: &w::ShaderModule,
    multibounce: &super::shader_hot::LazyShader,
    foliage_shaders: &super::foliage_light::Shaders,
    layout: &w::PipelineLayout,
    samples: u32,
    cache: Option<&w::PipelineCache>,
    fragment: &'static str,
) -> (
    lighting::ColorPipelines,
    super::lazy::LazyPipeline<lighting::ColorPipelines>,
) {
    let legacy = chunk_colour_pipeline(
        d,
        shader,
        multibounce,
        foliage_shaders,
        layout,
        samples,
        cache,
        fragment,
        false,
    );
    let (d, shader, layout, cache) = (d.clone(), shader.clone(), layout.clone(), cache.cloned());
    let (multibounce, foliage_shaders) = (multibounce.clone(), foliage_shaders.clone());
    let enhanced = super::lazy::LazyPipeline::new(fragment, move || {
        chunk_colour_pipeline(
            &d,
            &shader,
            &multibounce,
            &foliage_shaders,
            &layout,
            samples,
            cache.as_ref(),
            fragment,
            true,
        )
    });
    (legacy, enhanced)
}

fn chunk_gi_pipelines(
    d: &w::Device,
    shader: &w::ShaderModule,
    layout: &w::PipelineLayout,
    cache: Option<&w::PipelineCache>,
) -> [super::lazy::LazyPipeline; 2] {
    [false, true].map(|enhanced| {
        let (d, shader, layout, cache) = (d.clone(), shader.clone(), layout.clone(), cache.cloned());
        super::lazy::LazyPipeline::new("terrain chunk gi pipeline", move || {
            super::gi::voxel_pipeline_with_fragment_constants(
                &d, &layout, &shader, "terrain_chunk_vs", "terrain_chunk_gi_fs",
                &[Some(w::VertexBufferLayout {
                    array_stride: size_of::<NodeInstance>() as u64,
                    step_mode: w::VertexStepMode::Instance,
                    attributes: &INSTANCE_ATTRS,
                })],
                cache.as_ref(),
                super::outdoor::terrain_compilation(enhanced).constants,
            )
        })
    })
}

/// Group 2 (`terrain chunk field`) bind group layout entries.
/// Keeps `hf_height` (binding 1, R32Float) strictly VERTEX-only so terrain fragment shaders stay
/// within the fragment sampled-texture budget (and match showcase-engine's locked budget).
fn field_layout_entries() -> [w::BindGroupLayoutEntry; 11] {
    let vf = w::ShaderStages::VERTEX | w::ShaderStages::FRAGMENT;
    let uniform = |binding| w::BindGroupLayoutEntry {
        binding,
        visibility: vf,
        ty: w::BindingType::Buffer {
            ty: w::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    };
    let texture = |binding, visibility, filterable| w::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: w::BindingType::Texture {
            sample_type: w::TextureSampleType::Float { filterable },
            view_dimension: w::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    };
    [
        uniform(0),
        // R32Float heightfield: vertex shaders only (never fragment-visible).
        texture(1, w::ShaderStages::VERTEX, false),
        w::BindGroupLayoutEntry {
            binding: 2,
            visibility: vf,
            ty: w::BindingType::Texture {
                sample_type: w::TextureSampleType::Float { filterable: true },
                view_dimension: w::TextureViewDimension::D2Array,
                multisampled: false,
            },
            count: None,
        },
        w::BindGroupLayoutEntry {
            binding: 3,
            visibility: vf,
            ty: w::BindingType::Sampler(w::SamplerBindingType::Filtering),
            count: None,
        },
        uniform(4),
        texture(5, vf, true),
        w::BindGroupLayoutEntry {
            binding: 6,
            visibility: vf,
            ty: w::BindingType::Texture {
                sample_type: w::TextureSampleType::Float { filterable: true },
                view_dimension: w::TextureViewDimension::D2Array,
                multisampled: false,
            },
            count: None,
        },
        w::BindGroupLayoutEntry {
            binding: 7,
            visibility: vf,
            ty: w::BindingType::Texture {
                sample_type: w::TextureSampleType::Float { filterable: true },
                view_dimension: w::TextureViewDimension::D2Array,
                multisampled: false,
            },
            count: None,
        },
        w::BindGroupLayoutEntry {
            binding: 8,
            visibility: vf,
            ty: w::BindingType::Sampler(w::SamplerBindingType::Filtering),
            count: None,
        },
        // Atmosphere sky-view LUT (outdoor.wgsl, group 2 bindings 9/10).
        texture(9, vf, true),
        w::BindGroupLayoutEntry {
            binding: 10,
            visibility: vf,
            ty: w::BindingType::Sampler(w::SamplerBindingType::Filtering),
            count: None,
        },
    ]
}

impl ChunkTerrain {
    fn shadow_pipelines(
        d: &w::Device,
        shader: &w::ShaderModule,
        layout: &w::PipelineLayout,
        cache: Option<&w::PipelineCache>,
    ) -> (w::RenderPipeline, w::RenderPipeline) {
        let create = |cut: bool| {
            d.create_counted_render_pipeline(&w::RenderPipelineDescriptor {
                label: Some(if cut {
                    "terrain chunk shadow cut"
                } else {
                    "terrain chunk shadow"
                }),
                layout: Some(layout),
                vertex: w::VertexState {
                    module: shader,
                    entry_point: Some(if cut {
                        "terrain_chunk_shadow_cut_vs"
                    } else {
                        "terrain_chunk_shadow_vs"
                    }),
                    buffers: &[Some(w::VertexBufferLayout {
                        array_stride: size_of::<NodeInstance>() as u64,
                        step_mode: w::VertexStepMode::Instance,
                        attributes: &INSTANCE_ATTRS,
                    })],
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
                fragment: cut.then_some(w::FragmentState {
                    module: shader,
                    entry_point: Some("terrain_chunk_shadow_cut_fs"),
                    compilation_options: Default::default(),
                    targets: &[],
                }),
                multiview_mask: None,
                cache,
            })
        };
        (create(false), create(true))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new(
        d: &w::Device,
        shader: &w::ShaderModule,
        multibounce: &super::shader_hot::LazyShader,
        foliage_shaders: &super::foliage_light::Shaders,
        camera_layout: &w::BindGroupLayout,
        lights_layout: &w::BindGroupLayout,
        layers_layout: &w::BindGroupLayout,
        sky_view: (&w::TextureView, &w::Sampler),
        samples: u32,
        cache: Option<&w::PipelineCache>,
    ) -> Self {
        let entries = field_layout_entries();
        let layout = d.create_bind_group_layout(&w::BindGroupLayoutDescriptor {
            label: Some("terrain chunk field"),
            entries: &entries,
        });
        let main_pl = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("terrain chunk layout"),
            bind_group_layouts: &[
                Some(camera_layout),
                Some(lights_layout),
                Some(&layout),
                Some(layers_layout),
            ],
            immediate_size: 0,
        });
        let shadow_pl = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("terrain chunk shadow layout"),
            bind_group_layouts: &[Some(camera_layout), None, Some(&layout)],
            immediate_size: 0,
        });
        let instance_layout = w::VertexBufferLayout {
            array_stride: size_of::<NodeInstance>() as u64,
            step_mode: w::VertexStepMode::Instance,
            attributes: &INSTANCE_ATTRS,
        };
        let (pipe, enhanced_pipe) = chunk_colour_pipelines(
            d,
            shader,
            multibounce,
            foliage_shaders,
            &main_pl,
            samples,
            cache,
            "terrain_chunk_fs",
        );
        let prepass_pipe = super::realism::prepass_pipeline(
            d,
            Some(&shadow_pl),
            shader,
            "terrain_chunk_vs",
            "terrain_chunk_prepass_fs",
            &[Some(instance_layout.clone())],
            Some(w::Face::Back),
            cache,
        );
        let (far_pipe, enhanced_far_pipe) = chunk_colour_pipelines(
            d,
            shader,
            multibounce,
            foliage_shaders,
            &main_pl,
            samples,
            cache,
            "terrain_far_fs",
        );
        let far_prepass_pipe = super::realism::prepass_pipeline(
            d,
            Some(&shadow_pl),
            shader,
            "terrain_chunk_vs",
            "terrain_far_prepass_fs",
            &[Some(instance_layout.clone())],
            Some(w::Face::Back),
            cache,
        );
        let (shadow_pipe, shadow_cut_pipe) = Self::shadow_pipelines(d, shader, &shadow_pl, cache);
        let sampler = d.create_sampler(&w::SamplerDescriptor {
            label: Some("terrain chunk normals"),
            mag_filter: w::FilterMode::Linear,
            min_filter: w::FilterMode::Linear,
            ..Default::default()
        });
        let index_buffer = d.create_buffer_init(&w::util::BufferInitDescriptor {
            label: Some("terrain chunk grid indices"),
            contents: bytemuck::cast_slice(&grid_indices()),
            usage: w::BufferUsages::INDEX,
        });
        Self {
            pipe,
            prepass_pipe,
            far_prepass_pipe,
            far_pipe,
            enhanced_pipe,
            enhanced_far_pipe,
            shadow_pipe,
            shadow_cut_pipe,
            gi_pipe: None,
            layout,
            sampler,
            sky_view: (sky_view.0.clone(), sky_view.1.clone()),
            index_buffer,
            source: None,
            fields: Vec::new(),
            lod: TerrainLod::default(),
            main: ViewInstances::new(d),
            shadows: (0..lighting::CASCADES)
                .map(|_| ViewInstances::new(d))
                .collect(),
            stats: TerrainChunkStats::default(),
            skip: 0,
        }
    }

    /// Add the GI terrain bake pipeline (lighting group with the voxel bindings at group 1).
    pub fn with_gi(
        mut self,
        d: &w::Device,
        shader: &w::ShaderModule,
        camera_layout: &w::BindGroupLayout,
        raster_layout: &w::BindGroupLayout,
        layers_layout: &w::BindGroupLayout,
        cache: Option<&w::PipelineCache>,
    ) -> Self {
        let pl = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("terrain chunk GI bake"),
            bind_group_layouts: &[
                Some(camera_layout),
                Some(raster_layout),
                Some(&self.layout),
                Some(layers_layout),
            ],
            immediate_size: 0,
        });
        self.gi_pipe = Some(chunk_gi_pipelines(d, shader, &pl, cache));
        self
    }

    #[cfg(feature = "shader-hot")]
    #[allow(clippy::too_many_arguments)]
    pub fn rebuild_pipelines(
        &mut self,
        d: &w::Device,
        shader: &w::ShaderModule,
        multibounce: &super::shader_hot::LazyShader,
        foliage_shaders: &super::foliage_light::Shaders,
        camera_layout: &w::BindGroupLayout,
        lights_layout: &w::BindGroupLayout,
        raster_layout: &w::BindGroupLayout,
        layers_layout: &w::BindGroupLayout,
        samples: u32,
        cache: Option<&w::PipelineCache>,
    ) {
        let main_pl = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("terrain chunk layout"),
            bind_group_layouts: &[
                Some(camera_layout),
                Some(lights_layout),
                Some(&self.layout),
                Some(layers_layout),
            ],
            immediate_size: 0,
        });
        let shadow_pl = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("terrain chunk shadow layout"),
            bind_group_layouts: &[Some(camera_layout), None, Some(&self.layout)],
            immediate_size: 0,
        });
        let instance_layout = w::VertexBufferLayout {
            array_stride: size_of::<NodeInstance>() as u64,
            step_mode: w::VertexStepMode::Instance,
            attributes: &INSTANCE_ATTRS,
        };
        (self.pipe, self.enhanced_pipe) = chunk_colour_pipelines(
            d,
            shader,
            multibounce,
            foliage_shaders,
            &main_pl,
            samples,
            cache,
            "terrain_chunk_fs",
        );
        self.prepass_pipe = super::realism::prepass_pipeline(
            d,
            Some(&shadow_pl),
            shader,
            "terrain_chunk_vs",
            "terrain_chunk_prepass_fs",
            &[Some(instance_layout.clone())],
            Some(w::Face::Back),
            cache,
        );
        (self.far_pipe, self.enhanced_far_pipe) = chunk_colour_pipelines(
            d,
            shader,
            multibounce,
            foliage_shaders,
            &main_pl,
            samples,
            cache,
            "terrain_far_fs",
        );
        self.far_prepass_pipe = super::realism::prepass_pipeline(
            d,
            Some(&shadow_pl),
            shader,
            "terrain_chunk_vs",
            "terrain_far_prepass_fs",
            &[Some(instance_layout.clone())],
            Some(w::Face::Back),
            cache,
        );
        (self.shadow_pipe, self.shadow_cut_pipe) = Self::shadow_pipelines(d, shader, &shadow_pl, cache);
        let gi_pl = d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            label: Some("terrain chunk GI bake"),
            bind_group_layouts: &[
                Some(camera_layout),
                Some(raster_layout),
                Some(&self.layout),
                Some(layers_layout),
            ],
            immediate_size: 0,
        });
        self.gi_pipe = Some(chunk_gi_pipelines(d, shader, &gi_pl, cache));
    }

    /// Finest-level near-field nodes overlapping `rect` (skipping those inside the mesh hole),
    /// without LOD morphing: the GI bake samples the terrain at full resolution.
    pub fn gi_nodes(&self, rect: [f32; 4]) -> Vec<NodeInstance> {
        let Some(f) = self.fields.first() else {
            return Vec::new();
        };
        let size = f.tree.node_size(0);
        let n = (f.tree.size / size).round().max(1.0) as i64;
        let [ox, oz] = f.tree.origin;
        let range = |lo: f32, hi: f32, o: f32| {
            let a = (((lo - o) / size).floor() as i64).clamp(0, n);
            let b = (((hi - o) / size).ceil() as i64).clamp(0, n);
            a..b
        };
        let mut out = Vec::new();
        for iz in range(rect[1], rect[3], oz) {
            for ix in range(rect[0], rect[2], ox) {
                let (x, z) = (ox + ix as f32 * size, oz + iz as f32 * size);
                if let Some(h) = f.hole
                    && x >= h[0]
                    && z >= h[1]
                    && x + size <= h[2]
                    && z + size <= h[3]
                {
                    continue;
                }
                out.push(NodeInstance {
                    node: [x, z, size, 0.0],
                    morph: [1e9, 2e9, 0.0, 0.0],
                });
            }
        }
        out
    }

    /// GI terrain bake draw of `nodes` (near field); the caller binds groups 0, 1 and 3.
    pub fn draw_gi(&self, pass: &mut w::RenderPass<'_>, nodes: &w::Buffer, count: u32, bedrock: bool) {
        let (Some(pipe), Some(f)) = (&self.gi_pipe, self.fields.first()) else {
            return;
        };
        pass.set_pipeline(pipe[usize::from(self.enhanced_surface(bedrock))].get());
        pass.set_bind_group(2, &f.bind_group, &[]);
        pass.set_vertex_buffer(0, nodes.slice(..));
        pass.set_index_buffer(self.index_buffer.slice(..), w::IndexFormat::Uint16);
        pass.draw_indexed(0..QUADRANT_INDICES * 4, 0, 0..count);
    }

    pub fn active(&self) -> bool {
        !self.fields.is_empty()
    }

    pub fn has_far_ring(&self) -> bool {
        self.fields.len() > 1
    }

    /// The near field leaves a hole for an authored mesh terrain, which is then drawn too.
    pub fn has_mesh_hole(&self) -> bool {
        self.fields.first().is_some_and(|f| f.hole.is_some())
    }

    pub fn stats(&self) -> TerrainChunkStats {
        self.stats
    }

    pub fn clear(&mut self) {
        self.source = None;
        self.fields.clear();
        self.stats = TerrainChunkStats::default();
    }

    /// Reset per-frame chunked-terrain counters for a brand-new resident request. Uploaded
    /// heightfields are keyed by strong `Arc` (`self.source`), and `main`/`shadows` instance
    /// buffers are overwritten unconditionally every frame.
    pub fn reset_for_new_request(&mut self) {
        self.stats = TerrainChunkStats::default();
    }

    pub fn bounds(&self) -> Option<[[f32; 3]; 2]> {
        let mut it = self.fields.iter().map(|f| f.tree.bounds());
        let first = it.next()?;
        Some(it.fold(first, |[alo, ahi], [blo, bhi]| {
            [
                std::array::from_fn(|i| alo[i].min(blo[i])),
                std::array::from_fn(|i| ahi[i].max(bhi[i])),
            ]
        }))
    }

    /// (Re)upload when the heightfield changes. Invalid fields are reported and not drawn.
    pub fn sync(
        &mut self,
        d: &w::Device,
        q: &w::Queue,
        outdoor_uniforms: &w::Buffer,
        field: Option<&Arc<TerrainHeightfield>>,
    ) {
        let same = match (field, &self.source) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        self.clear();
        let Some(hf) = field else {
            return;
        };
        self.source = Some(Arc::clone(hf));
        if let Err(e) = hf.validate(d.limits().max_texture_dimension_2d) {
            eprintln!("agf-render: terrain heightfield ignored: {e:#}");
            return;
        }
        self.lod = hf.lod;
        let s = &hf.surface;
        let surface = [
            s.sand_above_water_m,
            s.sand_fade_m.max(1e-3),
            s.rock_normal_y[0],
            s.rock_normal_y[1],
        ];
        // flags.yz = alpine rock height / blend (blend 0 = off).
        let alpine = s.rock_above_m.map_or([0.0, 0.0], |[h, b]| [h, b.max(1.0)]);
        let rock_transition = s.rock_transition();
        let (snow, snow_albedo) = match &s.snow {
            Some(r) => (
                [
                    r.height_m,
                    r.blend_m.max(1e-3),
                    r.normal_y[0],
                    r.normal_y[1].max(r.normal_y[0] + 1e-3),
                ],
                [r.albedo[0], r.albedo[1], r.albedo[2], r.noise_m.max(0.0)],
            ),
            None => ([0.0; 4], [0.0; 4]),
        };
        let canopy_gpu = CanopyGpu::new(d, q, hf.canopy.as_ref());
        let (canopy, canopy2) = match &hf.canopy {
            Some(c) => (
                [c.shell_m.max(1e-3), c.fade_m[0], c.fade_m[1], c.tile_m],
                [
                    c.height_scale_m,
                    c.parallax,
                    c.albedo.len() as f32,
                    f32::from(c.floor_layer),
                ],
            ),
            None => ([0.0; 4], [0.0; 4]),
        };
        let fm = &s.far_material;
        let far_params = [
            f32::from(fm.enabled),
            fm.fade_distance_m[0],
            fm.fade_distance_m[1].max(fm.fade_distance_m[0] + 1.0),
            fm.normal_detail.max(0.0),
        ];
        let far_layers = [
            FarLayerGpu::from_layer(&fm.grass),
            FarLayerGpu::from_layer(&fm.forest),
            FarLayerGpu::from_layer(&fm.rock),
            FarLayerGpu::from_layer(&fm.snow),
        ];
        let near = Field::upload(
            d,
            q,
            &self.layout,
            outdoor_uniforms,
            &self.sampler,
            &self.sky_view,
            hf.origin,
            hf.size_m,
            hf.resolution,
            &hf.heights,
            FieldGpu {
                origin_size: [hf.origin[0], hf.origin[1], hf.size_m, hf.resolution as f32],
                hole: hf.mesh_hole.unwrap_or([1.0, 1.0, 0.0, 0.0]),
                fade: [0.0; 4],
                surface,
                snow,
                snow_albedo,
                flags: [f32::from(hf.mesh_hole.is_none()), alpine[0], alpine[1], f32::from(hf.river_wetness.is_some())],
                canopy,
                canopy2,
                river: [hf.river_wetness.as_ref().map_or(0.0, |w| w.level_m), 0.0, 0.0, 0.0],
                height_range: [0.0; 4],
                rock_transition,
                far_params,
                far_layers,
            },
            hf.canopy.as_ref().map(|c| c.near_mask.as_slice()),
            hf.river_wetness.as_ref().map(|w| w.mask.as_slice()),
            &canopy_gpu,
            "terrain near field",
        );
        self.fields.push(near);
        if let (Some(ring), Some(ro)) = (&hf.far_ring, hf.far_ring_origin()) {
            // The ring overlaps the near field by one ring texel so their seam never opens.
            let margin = ring.size_m / (ring.resolution - 1) as f32;
            let c = hf.centre();
            let half = ring.size_m * 0.5;
            let far = Field::upload(
                d,
                q,
                &self.layout,
                outdoor_uniforms,
                &self.sampler,
                &self.sky_view,
                ro,
                ring.size_m,
                ring.resolution,
                &ring.heights,
                FieldGpu {
                    origin_size: [ro[0], ro[1], ring.size_m, ring.resolution as f32],
                    hole: [
                        hf.origin[0] + margin,
                        hf.origin[1] + margin,
                        hf.origin[0] + hf.size_m - margin,
                        hf.origin[1] + hf.size_m - margin,
                    ],
                    fade: [
                        c[0],
                        c[1],
                        half * hf.lod.far_fade[0],
                        half * hf.lod.far_fade[1],
                    ],
                    surface,
                    snow,
                    snow_albedo,
                    flags: [0.0, alpine[0], alpine[1], 0.0],
                    canopy,
                    canopy2,
                    river: [0.0; 4],
                    height_range: [0.0; 4],
                    rock_transition,
                    far_params,
                    far_layers,
                },
                hf.canopy
                    .as_ref()
                    .and_then(|c| c.far_mask.as_ref())
                    .map(|m| m.as_slice()),
                None,
                &canopy_gpu,
                "terrain far ring",
            );
            self.fields.push(far);
        }
    }

    fn select_view(&self, cam: Vec3, clip: Mat4, coarsen: u32) -> Vec<Groups> {
        let planes = frustum_planes(clip);
        self.fields
            .iter()
            .map(|f| {
                let ranges = f.tree.ranges(&self.lod, coarsen);
                let mut groups: Groups = Default::default();
                f.tree.select(
                    &Selector {
                        cam,
                        planes: &planes,
                        ranges: &ranges,
                        morph_start: self.lod.morph_start,
                        hole: f.hole,
                        outer: f.outer,
                    },
                    &mut groups,
                );
                groups
            })
            .collect()
    }

    pub fn prepare_main(&mut self, d: &w::Device, q: &w::Queue, cam: Vec3, clip: Mat4) {
        if !self.active() {
            return;
        }
        let groups = self.select_view(cam, clip, 0);
        self.main.write(d, q, &groups);
        self.stats.near = self.main.counts[0];
        self.stats.far = self.main.counts[1];
        self.stats.cut = self.main.cut;
        self.stats.draw_calls = self.main.draws.len() as u32;
    }

    pub fn prepare_shadows(
        &mut self,
        d: &w::Device,
        q: &w::Queue,
        cam: Vec3,
        clips: &[Mat4],
        active: usize,
    ) {
        if !self.active() {
            return;
        }
        for c in 0..lighting::CASCADES {
            let groups = if c < active {
                self.select_view(cam, clips[c], self.lod.shadow_lod_shift)
            } else {
                Vec::new()
            };
            self.shadows[c].write(d, q, &groups);
            self.stats.shadow[c] = self.shadows[c].counts.iter().sum();
        }
    }

    /// Draw enabled patches. Both `cut_pipes` and `include` are indexed as `[near, far]`.
    fn encode_fields(
        &self,
        pass: &mut w::RenderPass<'_>,
        view: &ViewInstances,
        cut_pipes: [&w::RenderPipeline; 2],
        uncut_pipe: &w::RenderPipeline,
        include: [bool; 2],
    ) {
        if view.draws.is_empty() || !(include[0] || include[1]) {
            return;
        }
        pass.set_vertex_buffer(0, view.buffer.slice(..));
        pass.set_index_buffer(self.index_buffer.slice(..), w::IndexFormat::Uint16);
        let (mut bound_field, mut bound_pipeline) = (usize::MAX, None);
        for (f, g, range) in &view.draws {
            let field = (*f).min(1);
            if !include[field] {
                continue;
            }
            if *f != bound_field {
                pass.set_bind_group(2, &self.fields[*f].bind_group, &[]);
                bound_field = *f;
            }
            let pipeline = if *g >= RANGES {
                cut_pipes[field]
            } else {
                uncut_pipe
            };
            if bound_pipeline != Some(pipeline) {
                pass.set_pipeline(pipeline);
                bound_pipeline = Some(pipeline);
            }
            let g = g % RANGES;
            let idx = if g == 0 {
                0..QUADRANT_INDICES * 4
            } else {
                let q = g as u32 - 1;
                q * QUADRANT_INDICES..(q + 1) * QUADRANT_INDICES
            };
            let tris = u64::from((idx.end - idx.start) / 3);
            let inst = range.end.saturating_sub(range.start);
            pass.draw_indexed(idx, 0, range.clone());
            super::gpu_profile::record_draw(super::gpu_profile::DrawKind::World, tris, inst);
        }
    }

    fn skips(&self, bit: u16) -> bool {
        self.skip & bit != 0
    }

    fn enhanced_surface(&self, bedrock: bool) -> bool {
        bedrock || self.source.as_ref().is_some_and(|hf| hf.surface.rock_transition()[3] > 0.5)
    }

    /// Main-view draw; the caller binds groups 0 (camera), 1 (lights) and 3 (layers).
    pub fn draw(
        &self,
        pass: &mut w::RenderPass<'_>,
        bedrock: bool,
        multibounce: bool,
        foliage_lighting: bool,
    ) {
        let include = [!self.skips(TERRAIN_SKIP_NEAR), !self.skips(TERRAIN_SKIP_FAR)];
        if !self.main.draws.iter().any(|(f, _, _)| include[(*f).min(1)]) {
            return;
        }
        if self.enhanced_surface(bedrock) {
            // Near-field patches crossing a mesh hole also need the cut pipeline.
            let has_cut = self
                .main
                .draws
                .iter()
                .any(|(f, g, _)| include[(*f).min(1)] && *g >= RANGES);
            let pipe = self
                .enhanced_pipe
                .get()
                .select_foliage(multibounce, foliage_lighting);
            let cut = if has_cut {
                self.enhanced_far_pipe
                    .get()
                    .select_foliage(multibounce, foliage_lighting)
            } else {
                pipe
            };
            self.encode_fields(pass, &self.main, [cut; 2], pipe, include);
        } else {
            self.encode_fields(
                pass,
                &self.main,
                [self.far_pipe.select_foliage(multibounce, foliage_lighting); 2],
                self.pipe.select_foliage(multibounce, foliage_lighting),
                include,
            );
        }
    }

    /// Realism prepass draw of the near field (the far ring is beyond any AO/contact radius, so
    /// it is added only when `far` is set: water reflections/refraction need its depth); the
    /// caller binds group 0 (camera).
    pub fn draw_prepass(&self, pass: &mut w::RenderPass<'_>, far: bool) {
        if self.skips(TERRAIN_SKIP_PREPASS) {
            return;
        }
        let include = [true, far && !self.skips(TERRAIN_SKIP_FAR_PREPASS)];
        self.encode_fields(
            pass,
            &self.main,
            [&self.far_prepass_pipe; 2],
            &self.prepass_pipe,
            include,
        );
    }

    /// Shadow draw; the caller binds group 0 (cascade camera).
    pub fn cast_shadow(
        &self,
        pass: &mut w::RenderPass<'_>,
        cascade: usize,
        clip_far_hole: bool,
    ) {
        if self.skips(TERRAIN_SKIP_SHADOW) {
            return;
        }
        let include = [true, !self.skips(TERRAIN_SKIP_FAR_SHADOW)];
        // The legacy path casts every selected patch with the same depth-only pipeline.
        // Only opt-in soft shadows clip far-ring patches at the near-field hole.
        let far_cut_pipe = if clip_far_hole {
            &self.shadow_cut_pipe
        } else {
            &self.shadow_pipe
        };
        self.encode_fields(
            pass,
            &self.shadows[cascade],
            [&self.shadow_pipe, far_cut_pipe],
            &self.shadow_pipe,
            include,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic(res: u32, size: f32) -> Vec<f32> {
        let n = res as usize;
        let mut h = vec![0.0; n * n];
        for z in 0..n {
            for x in 0..n {
                let (fx, fz) = (
                    x as f32 / (n - 1) as f32 * size,
                    z as f32 / (n - 1) as f32 * size,
                );
                h[z * n + x] = 40.0 * (fx * 0.011).sin() * (fz * 0.007).cos()
                    + 25.0 * ((fx + fz) * 0.003).sin()
                    + 3.0 * (fx * 0.09).sin();
            }
        }
        h
    }

    fn bilinear(tree: &Quadtree, heights: &[f32], p: [f32; 2]) -> f32 {
        let res = tree.resolution() as usize;
        let span = (res - 1) as f32;
        let tx = ((p[0] - tree.origin[0]) / tree.size).clamp(0.0, 1.0) * span;
        let tz = ((p[1] - tree.origin[1]) / tree.size).clamp(0.0, 1.0) * span;
        let ix = (tx.floor() as usize).min(res - 2);
        let iz = (tz.floor() as usize).min(res - 2);
        let (fx, fz) = (tx - ix as f32, tz - iz as f32);
        let h = |x: usize, z: usize| heights[z * res + x];
        let a = h(ix, iz) + (h(ix + 1, iz) - h(ix, iz)) * fx;
        let b = h(ix, iz + 1) + (h(ix + 1, iz + 1) - h(ix, iz + 1)) * fx;
        a + (b - a) * fz
    }

    /// CPU mirror of `chunk_world` in terrain_chunks.wgsl.
    fn vertex(
        tree: &Quadtree,
        heights: &[f32],
        cam: Vec3,
        inst: &NodeInstance,
        ij: [f32; 2],
    ) -> Vec3 {
        let quad = inst.node[2] / GRID as f32;
        let p0 = [inst.node[0] + ij[0] * quad, inst.node[1] + ij[1] * quad];
        let h0 = bilinear(tree, heights, p0);
        let dist = cam.distance(Vec3::new(p0[0], h0, p0[1]));
        let k =
            ((dist - inst.morph[0]) / (inst.morph[1] - inst.morph[0]).max(1e-4)).clamp(0.0, 1.0);
        let m = ij.map(|v| v - (v * 0.5).fract() * 2.0 * k);
        let p = [inst.node[0] + m[0] * quad, inst.node[1] + m[1] * quad];
        Vec3::new(p[0], bilinear(tree, heights, p), p[1])
    }

    /// Patch = drawn area: (instance, grid index range in x and z).
    fn patches(groups: &Groups) -> Vec<(NodeInstance, [u32; 2], [u32; 2])> {
        let mut out = Vec::new();
        for (g, list) in groups.iter().enumerate() {
            let g = g % RANGES;
            for inst in list {
                let (rx, rz) = if g == 0 {
                    ([0, GRID], [0, GRID])
                } else {
                    let q = g as u32 - 1;
                    let (qx, qz) = (q & 1, q >> 1);
                    (
                        [qx * GRID / 2, (qx + 1) * GRID / 2],
                        [qz * GRID / 2, (qz + 1) * GRID / 2],
                    )
                };
                out.push((*inst, rx, rz));
            }
        }
        out
    }

    #[test]
    fn grid_indices_cover_each_quadrant_once() {
        let idx = grid_indices();
        assert_eq!(idx.len() as u32, QUADRANT_INDICES * 4);
        assert!(idx.iter().all(|&i| u32::from(i) < (GRID + 1) * (GRID + 1)));
    }

    #[test]
    fn min_max_pyramid_is_conservative() {
        let (res, size) = (257u32, 1024.0f32);
        let h = synthetic(res, size);
        let tree = Quadtree::build([-512.0, -512.0], size, res, &h);
        assert_eq!(tree.top + 1, 4);
        let [lo, hi] = tree.bounds();
        let (min, max) = h
            .iter()
            .fold((f32::MAX, f32::MIN), |(a, b), &v| (a.min(v), b.max(v)));
        assert_eq!((lo[1], hi[1]), (min, max));
        // Every bilinear sample inside a finest node lies within that node's box.
        for (i, mm) in tree.minmax[0].iter().enumerate() {
            let n = 1u32 << tree.top;
            let (lo, hi) = tree.node_box(0, i as u32 % n, i as u32 / n);
            for s in 0..=16 {
                for t in 0..=16 {
                    let p = [
                        lo.x + (hi.x - lo.x) * s as f32 / 16.0,
                        lo.z + (hi.z - lo.z) * t as f32 / 16.0,
                    ];
                    let y = bilinear(&tree, &h, p);
                    assert!(y >= mm[0] - 1e-4 && y <= mm[1] + 1e-4);
                }
            }
        }
    }

    /// Crack test: wherever two drawn patches share an edge, their morphed edge polylines
    /// must describe the same curve, for many camera positions and both LOD settings.
    #[test]
    fn selection_is_crack_free_and_graded() {
        let (res, size) = (513u32, 2048.0f32);
        let h = synthetic(res, size);
        let tree = Quadtree::build([-1024.0, -1024.0], size, res, &h);
        let all = [Vec4::new(0.0, 0.0, 0.0, 1.0); 6];
        let lod = TerrainLod::default();
        let mut seed = 0x9e37_79b9u32;
        let mut rnd = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as f32 / u32::MAX as f32
        };
        for case in 0..24 {
            let cx = -1100.0 + rnd() * 2200.0;
            let cz = -1100.0 + rnd() * 2200.0;
            let ground = bilinear(&tree, &h, [cx, cz]);
            let cam = Vec3::new(cx, ground + 2.0 + rnd() * rnd() * 600.0, cz);
            let coarsen = (case % 2) as u32;
            let ranges = tree.ranges(&lod, coarsen);
            let mut groups: Groups = Default::default();
            tree.select(
                &Selector {
                    cam,
                    planes: &all,
                    ranges: &ranges,
                    morph_start: lod.morph_start,
                    hole: None,
                    outer: None,
                },
                &mut groups,
            );
            let ps = patches(&groups);
            assert!(!ps.is_empty());
            // Rect per patch in world units.
            let rect = |(inst, rx, rz): &(NodeInstance, [u32; 2], [u32; 2])| {
                let q = inst.node[2] / GRID as f32;
                [
                    inst.node[0] + rx[0] as f32 * q,
                    inst.node[1] + rz[0] as f32 * q,
                    inst.node[0] + rx[1] as f32 * q,
                    inst.node[1] + rz[1] as f32 * q,
                ]
            };
            let rects: Vec<[f32; 4]> = ps.iter().map(rect).collect();
            // Coverage: total area equals the field area (no holes, no overlaps).
            let area: f32 = rects.iter().map(|r| (r[2] - r[0]) * (r[3] - r[1])).sum();
            assert!(
                (area - size * size).abs() < 1.0,
                "case {case}: covered {area}"
            );
            let find = |p: [f32; 2]| {
                rects
                    .iter()
                    .position(|r| p[0] > r[0] && p[0] < r[2] && p[1] > r[1] && p[1] < r[3])
            };
            // Edge polyline of patch `i` along x (z = const, horizontal) or z.
            let edge = |i: usize, horizontal: bool, at_max: bool| -> Vec<Vec3> {
                let (inst, rx, rz) = &ps[i];
                let mut pts = Vec::new();
                if horizontal {
                    let j = if at_max { rz[1] } else { rz[0] };
                    for k in rx[0]..=rx[1] {
                        pts.push(vertex(&tree, &h, cam, inst, [k as f32, j as f32]));
                    }
                    pts.sort_by(|a, b| a.x.total_cmp(&b.x));
                } else {
                    let j = if at_max { rx[1] } else { rx[0] };
                    for k in rz[0]..=rz[1] {
                        pts.push(vertex(&tree, &h, cam, inst, [j as f32, k as f32]));
                    }
                    pts.sort_by(|a, b| a.z.total_cmp(&b.z));
                }
                pts
            };
            let eval = |pts: &[Vec3], horizontal: bool, t: f32| -> f32 {
                let key = |p: &Vec3| if horizontal { p.x } else { p.z };
                for w in pts.windows(2) {
                    let (a, b) = (key(&w[0]), key(&w[1]));
                    if t >= a - 1e-3 && t <= b + 1e-3 && b - a > 1e-4 {
                        return w[0].y + (w[1].y - w[0].y) * ((t - a) / (b - a)).clamp(0.0, 1.0);
                    }
                }
                f32::NAN
            };
            for (i, r) in rects.iter().enumerate() {
                let level = ps[i].0.node[3];
                // Right edge (x = r[2]) and top edge (z = r[3]); left/bottom are covered by neighbours.
                for horizontal in [false, true] {
                    let (lo, hi) = if horizontal {
                        (r[0], r[2])
                    } else {
                        (r[1], r[3])
                    };
                    let steps = 64;
                    for s in 0..steps {
                        let t = lo + (hi - lo) * (s as f32 + 0.5) / steps as f32;
                        let outside = if horizontal {
                            [t, r[3] + 0.01]
                        } else {
                            [r[2] + 0.01, t]
                        };
                        let Some(j) = find(outside) else { continue };
                        let other = ps[j].0.node[3];
                        assert!(
                            (level - other).abs() <= 1.0,
                            "case {case}: level jump {level} vs {other}"
                        );
                        let mine = eval(&edge(i, horizontal, true), horizontal, t);
                        let theirs = eval(&edge(j, horizontal, false), horizontal, t);
                        assert!(
                            (mine - theirs).abs() < 2e-3,
                            "case {case}: crack {mine} vs {theirs} at t={t} levels {level}/{other} cam {cam}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn frustum_and_hole_culling_reduce_nodes() {
        let (res, size) = (513u32, 2048.0f32);
        let h = synthetic(res, size);
        let tree = Quadtree::build([-1024.0, -1024.0], size, res, &h);
        let lod = TerrainLod::default();
        let ranges = tree.ranges(&lod, 0);
        let cam = Vec3::new(0.0, 60.0, 0.0);
        let clip = Mat4::perspective_rh(0.8, 16.0 / 9.0, 1.0, 30_000.0)
            * Mat4::look_at_rh(cam, cam + Vec3::new(1.0, -0.1, 0.0), Vec3::Y);
        let count = |planes: &[Vec4; 6], hole| {
            let mut g: Groups = Default::default();
            tree.select(
                &Selector {
                    cam,
                    planes,
                    ranges: &ranges,
                    morph_start: lod.morph_start,
                    hole,
                    outer: None,
                },
                &mut g,
            );
            g.iter().map(Vec::len).sum::<usize>()
        };
        let all = count(&[Vec4::new(0.0, 0.0, 0.0, 1.0); 6], None);
        let culled = count(&frustum_planes(clip), None);
        let holed = count(
            &[Vec4::new(0.0, 0.0, 0.0, 1.0); 6],
            Some([-1024.0, -1024.0, 1024.0, 1024.0]),
        );
        assert!(
            culled < all,
            "frustum culling must drop nodes ({culled} vs {all})"
        );
        assert_eq!(holed, 0, "a hole covering the field leaves nothing to draw");
    }

    /// World rect `[x0, z0, x1, z1]` of a drawn patch.
    fn patch_rect((inst, rx, rz): &(NodeInstance, [u32; 2], [u32; 2])) -> [f32; 4] {
        let q = inst.node[2] / GRID as f32;
        [
            inst.node[0] + rx[0] as f32 * q,
            inst.node[1] + rz[0] as f32 * q,
            inst.node[0] + rx[1] as f32 * q,
            inst.node[1] + rz[1] as f32 * q,
        ]
    }

    /// LOD bounds: every drawn patch lies outside the next finer level's range (it could not
    /// have been refined) and its node lies inside its own level's range (it is not coarser than
    /// needed); main-view node counts stay within a fixed budget for a 1025² field.
    #[test]
    fn lod_selection_respects_range_bounds() {
        let (res, size) = (1025u32, 2048.0f32);
        let h = synthetic(res, size);
        let tree = Quadtree::build([-1024.0, -1024.0], size, res, &h);
        let lod = TerrainLod::default();
        for (cam, coarsen) in [
            (Vec3::new(0.0, 5.0, 0.0), 0),
            (Vec3::new(-700.0, 80.0, 300.0), 0),
            (Vec3::new(400.0, 600.0, -900.0), 0),
            (Vec3::new(0.0, 5.0, 0.0), 1),
        ] {
            let ranges = tree.ranges(&lod, coarsen);
            let mut groups: Groups = Default::default();
            let all = [Vec4::new(0.0, 0.0, 0.0, 1.0); 6];
            tree.select(
                &Selector {
                    cam,
                    planes: &all,
                    ranges: &ranges,
                    morph_start: lod.morph_start,
                    hole: None,
                    outer: None,
                },
                &mut groups,
            );
            let ps = patches(&groups);
            eprintln!("camera {cam} coarsen {coarsen}: {} patches", ps.len());
            assert!(ps.len() <= 288, "{} patches for camera {cam}", ps.len());
            for p in &ps {
                let level = p.0.node[3] as u32;
                let r = patch_rect(p);
                // Heights of the patch box from the node's pyramid entry (conservative).
                let n = 1u32 << (tree.top - level);
                let s = tree.node_size(level);
                let ix = ((p.0.node[0] - tree.origin[0]) / s).round() as u32;
                let iz = ((p.0.node[1] - tree.origin[1]) / s).round() as u32;
                assert!(ix < n && iz < n);
                let (nlo, nhi) = tree.node_box(level, ix, iz);
                let lo = Vec3::new(r[0], nlo.y, r[1]);
                let hi = Vec3::new(r[2], nhi.y, r[3]);
                if level > 0 {
                    let finer = ranges[level as usize - 1];
                    // Child boxes use their own (tighter) heights, so test the child box.
                    let (clo, chi) = tree.node_box(
                        level - 1,
                        ((r[0] - tree.origin[0]) / tree.node_size(level - 1)).round() as u32,
                        ((r[1] - tree.origin[1]) / tree.node_size(level - 1)).round() as u32,
                    );
                    if r[2] - r[0] < s * 0.75 {
                        assert!(
                            !sphere_hits_box(cam, finer, clo, chi),
                            "quadrant patch at level {level} is inside the finer range"
                        );
                    } else {
                        assert!(
                            !sphere_hits_box(cam, finer, lo, hi),
                            "patch at level {level} is inside the finer range {finer}"
                        );
                    }
                }
                if level < tree.top {
                    assert!(
                        sphere_hits_box(cam, ranges[level as usize], nlo, nhi),
                        "node at level {level} is outside its own range"
                    );
                }
            }
        }
    }

    /// Only patches crossing the hole rect or the outer radius go to the cutting (discard)
    /// shaders; everything else keeps early depth / hidden-surface removal.
    #[test]
    fn cut_classification_is_exact_and_sparse() {
        let (res, size) = (513u32, 16384.0f32);
        let h = synthetic(res, size);
        let tree = Quadtree::build([-8192.0, -8192.0], size, res, &h);
        let lod = TerrainLod::default();
        let ranges = tree.ranges(&lod, 0);
        let hole = [-1000.0, -1000.0, 1000.0, 1000.0];
        let outer = ([0.0, 0.0], 8192.0 * 0.98);
        let cam = Vec3::new(10.0, 40.0, -20.0);
        let all = [Vec4::new(0.0, 0.0, 0.0, 1.0); 6];
        let mut groups: Groups = Default::default();
        tree.select(
            &Selector {
                cam,
                planes: &all,
                ranges: &ranges,
                morph_start: lod.morph_start,
                hole: Some(hole),
                outer: Some(outer),
            },
            &mut groups,
        );
        let crosses = |r: [f32; 4]| {
            let hole_hit = r[0] < hole[2] && r[2] > hole[0] && r[1] < hole[3] && r[3] > hole[1];
            let far = [(r[0], r[1]), (r[2], r[1]), (r[0], r[3]), (r[2], r[3])]
                .iter()
                .map(|(x, z)| (x * x + z * z).sqrt())
                .fold(0.0f32, f32::max);
            hole_hit || far > outer.1
        };
        let (mut plain, mut cut) = (0, 0);
        for (g, list) in groups.iter().enumerate() {
            let is_cut = g >= RANGES;
            let mut single: Groups = Default::default();
            single[g % RANGES] = list.clone();
            for p in patches(&single) {
                assert_eq!(crosses(patch_rect(&p)), is_cut, "patch {:?} misclassified", p.0.node);
                if is_cut {
                    cut += 1;
                } else {
                    plain += 1;
                }
            }
        }
        assert!(cut > 0 && plain > 2 * cut, "{plain} plain vs {cut} cut patches");
    }

    #[test]
    fn terrain_fragment_entries_do_not_read_hf_height() {
        use wgpu::naga;
        let entries = field_layout_entries();
        let hf_height_entry = entries
            .iter()
            .find(|e| e.binding == 1)
            .expect("group 2 binding 1 (hf_height) must exist");
        assert_eq!(
            hf_height_entry.visibility,
            w::ShaderStages::VERTEX,
            "hf_height (group 2 / binding 1) must remain strictly vertex-only"
        );

        let src = crate::lighting::shader(
            concat!(include_str!("outdoor.wgsl"), "\n", include_str!("terrain_chunks.wgsl")),
            1,
        );
        let module = naga::front::wgsl::parse_str(&src)
            .unwrap_or_else(|e| panic!("outdoor+terrain_chunks WGSL: {}", e.emit_to_string(&src)));
        let info = naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .expect("outdoor+terrain_chunks validate");

        let mut checked_frag = Vec::new();
        let mut checked_vert = Vec::new();
        for (idx, ep) in module.entry_points.iter().enumerate() {
            let ep_info = info.get_entry_point(idx);
            let used: Vec<(u32, u32)> = module
                .global_variables
                .iter()
                .filter(|(h, _)| !ep_info[*h].is_empty())
                .filter_map(|(_, v)| v.binding.map(|b| (b.group, b.binding)))
                .collect();
            match ep.name.as_str() {
                "terrain_chunk_vs" | "terrain_chunk_shadow_vs" | "terrain_chunk_shadow_cut_vs" => {
                    checked_vert.push(ep.name.as_str());
                    assert!(
                        used.contains(&(2, 1)),
                        "{} should read hf_height (2, 1)",
                        ep.name
                    );
                }
                "terrain_chunk_fs"
                | "terrain_far_fs"
                | "terrain_chunk_gi_fs"
                | "terrain_chunk_prepass_fs"
                | "terrain_far_prepass_fs"
                | "terrain_chunk_shadow_cut_fs" => {
                    checked_frag.push(ep.name.as_str());
                    assert!(
                        !used.contains(&(2, 1)),
                        "{} must not read vertex-only hf_height (2, 1)",
                        ep.name
                    );
                }
                _ => {}
            }
        }
        assert_eq!(checked_vert.len(), 3, "expected 3 terrain chunk vertex entries, found {checked_vert:?}");
        assert_eq!(checked_frag.len(), 6, "expected 6 terrain chunk fragment entries, found {checked_frag:?}");
    }

    #[test]
    fn normal_alpha_height_packing_preserves_normals_and_bounds() {
        // Flat field: span is 0 and decoded height is exact.
        let flat = vec![42.5f32; 9];
        let (min_h, span_h) = height_bounds(&flat);
        assert_eq!((min_h, span_h), (42.5, 0.0));
        let packed_flat = compute_normals(3, 10.0, &flat, min_h, span_h);
        for px in &packed_flat {
            assert_eq!([px[0], px[1], px[2]], [0, 127, 0]);
            let a = (px[3] as f32 / 127.0).clamp(-1.0, 1.0);
            let h = min_h + (a * 0.5 + 0.5).clamp(0.0, 1.0) * span_h;
            assert!((h - 42.5).abs() < 1e-6);
        }

        // Sloped + mountainous field spanning negative to high elevation.
        let res = 17u32;
        let mut heights = Vec::with_capacity((res * res) as usize);
        for z in 0..res {
            for x in 0..res {
                let fx = x as f32 / (res - 1) as f32;
                let fz = z as f32 / (res - 1) as f32;
                heights.push(-120.0 + 1720.0 * fx * fx + 250.0 * (fz * 3.14).sin());
            }
        }
        let (min_h, span_h) = height_bounds(&heights);
        let q_step = span_h / 254.0;
        let packed = compute_normals(res, 16.0, &heights, min_h, span_h);
        for (&orig, px) in heights.iter().zip(packed.iter()) {
            let a = (px[3] as f32 / 127.0).clamp(-1.0, 1.0);
            let decoded = min_h + (a * 0.5 + 0.5).clamp(0.0, 1.0) * span_h;
            assert!(
                (decoded - orig).abs() <= 0.5 * q_step + 1e-3,
                "height decode error too large: orig={orig}, decoded={decoded}, q_step={q_step}"
            );
            // Normal Y component must remain strictly positive for a heightfield.
            assert!(px[1] > 0);
        }
    }

    #[test]
    fn field_gpu_layout_and_far_material_validation() {
        assert_eq!(std::mem::size_of::<FarLayerGpu>(), 80);
        assert_eq!(std::mem::align_of::<FarLayerGpu>(), 16);
        assert_eq!(std::mem::size_of::<FieldGpu>(), 528);
        assert_eq!(std::mem::offset_of!(FieldGpu, far_params), 192);
        assert_eq!(std::mem::offset_of!(FieldGpu, far_layers), 208);

        let mut hf = TerrainHeightfield::new(512.0, 5, [-256.0, -256.0], Arc::new(vec![0.0; 25]));
        hf.surface.far_material.enabled = true;
        hf.validate(2048).expect("default enabled far material validates");

        let mut bad = hf.clone();
        bad.surface.far_material.fade_distance_m = [1000.0, 500.0];
        assert!(bad.validate(2048).is_err());

        let mut bad = hf.clone();
        bad.surface.far_material.rock.detail_scale_m = 0.0;
        assert!(bad.validate(2048).is_err());

        let mut bad = hf;
        bad.surface.far_material.snow.slope_deg = [50.0, 20.0];
        assert!(bad.validate(2048).is_err());
    }

    #[test]
    fn baked_concavity_separates_valley_from_ridge() {
        let res = 65u32;
        let spacing = 16.0f32;
        let mut h = vec![0.0f32; (res * res) as usize];
        for z in 0..res as usize {
            for x in 0..res as usize {
                // Smooth ridge at x = 20, concave valley at x = 44.
                let ridge = 240.0 * (-((x as f32 - 20.0) / 5.0).powi(2)).exp();
                let valley = -220.0 * (-((x as f32 - 44.0) / 5.0).powi(2)).exp();
                h[z * res as usize + x] = 300.0 + ridge + valley;
            }
        }
        let (min_h, span_h) = height_bounds(&h);
        let n = compute_normals(res, spacing, &h, min_h, span_h);
        let conc = compute_concavity(res, spacing, &h);
        let c_ridge = conc[32 * res as usize + 20];
        let c_valley = conc[32 * res as usize + 44];
        assert!(c_ridge < -20, "expected convex ridge concavity < -20, got {c_ridge}");
        assert!(c_valley > 20, "expected concave valley concavity > 20, got {c_valley}");
        // Flat crest/trough normals still point straight up while preserving layer 0 height packing.
        assert!(n[32 * res as usize + 20][1] > 120);
        assert!(n[32 * res as usize + 44][1] > 120);
    }
}
