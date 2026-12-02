pub mod grounding;

use std::sync::Arc;

/// Match the number of texels passing an RGBA8 alpha test to `target`. Scale the
/// alpha distribution around the cutoff; when quantization creates a tie at
/// the boundary, split it in deterministic spatial order rather than passing
/// or discarding a whole band. Fully transparent texels never become covered.
pub fn preserve_alpha_coverage(alpha: &mut [u8], cutoff: u8, target: usize) {
    if cutoff == 0 {
        return;
    }
    let mut counts = [0usize; 256];
    for &a in alpha.iter() {
        counts[a as usize] += 1;
    }
    let target = target.min(alpha.len() - counts[0]);
    if counts[cutoff as usize..].iter().sum::<usize>() == target {
        return;
    }
    let mut above = 0;
    let mut boundary = 0;
    for a in (1..=255).rev() {
        if above + counts[a] >= target && counts[a] != 0 {
            boundary = a as u8;
            break;
        }
        above += counts[a];
    }
    let needed = target - above;
    let rank = |i: usize| {
        let mut h = i as u32;
        h = (h ^ (h >> 16)).wrapping_mul(0x7feb_352d);
        h = (h ^ (h >> 15)).wrapping_mul(0x846c_a68b);
        (h ^ (h >> 16), i)
    };
    let limit = if needed > 0 && needed < counts[boundary as usize] {
        let mut ties: Vec<_> = alpha.iter().enumerate().filter_map(|(i, &a)| (a == boundary).then_some(i)).collect();
        let (_, &mut split, _) = ties.select_nth_unstable_by_key(needed, |&i| rank(i));
        Some(rank(split))
    } else {
        None
    };
    let boundary_count = counts[boundary as usize];
    for (i, a) in alpha.iter_mut().enumerate() {
        if *a == 0 {
            continue;
        }
        let scaled = (u32::from(*a) * u32::from(cutoff) / u32::from(boundary)).min(255) as u8;
        *a = if *a > boundary || (*a == boundary && (needed == boundary_count || limit.is_some_and(|l| rank(i) < l))) {
            scaled.max(cutoff)
        } else {
            scaled.min(cutoff - 1)
        };
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug)]
pub struct Vertex {
    pub tangent: [f32; 4],
    pub uv1: [f32; 2],
    pub joints: [u16; 4],
    pub weights: [f32; 4],
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
}
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
pub struct Material {
    /// Optional wind-specific interpretation of vertex UV1.
    #[serde(default)]
    pub wind_sway: WindSway,
    /// Normal, metallic/roughness, ambient occlusion, emissive. Only emissive uses sRGB.
    pub maps: [Option<Arc<Image>>; 4],
    pub uv_sets: [u8; 5],
    pub emissive: [f32; 3],
    pub normal_scale: f32,
    pub occlusion: f32,

    pub nearest: bool,
    pub base: [f32; 4],
    pub texture: Option<Arc<Image>>,
    pub cutoff: f32,
    pub blend: bool,
    pub double_sided: bool,
    pub unlit: bool,
    pub metallic: f32,
    pub roughness: f32,
    /// Alpha-tested vegetation card: two-sided, wind-animated, sun transmission through the leaf.
    #[serde(default)]
    pub foliage: bool,
    /// Hemi-octahedral impostor atlas with this many frames per axis (0 = ordinary material).
    /// `texture` is the albedo atlas and `maps[0]` the object-space normal + depth atlas.
    #[serde(default)]
    pub impostor: u32,
    /// Model-family weathering; unassigned materials retain the legacy surface path.
    #[serde(default)]
    pub weather: crate::weather::WeatherLayers,
    /// Surface extensions (thin-surface transmission, detail normal, specular occlusion, glossy
    /// coat); all off by default so existing materials shade exactly as before.
    #[serde(default)]
    pub surface: SurfaceParams,
}

/// Optional material surface features (ADR-025). Every field's default means "off".
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
pub struct SurfaceParams {
    /// Back-lit thin-surface transmission strength (0 = off).
    pub transmission: f32,
    /// Linear tint of transmitted light.
    pub transmission_color: [f32; 3],
    /// Thickness in the transmission falloff (0 thin .. 1 thick).
    pub thickness: f32,
    /// R = transmission mask (1 = thin), G = gloss mask; sampled with the base UVs.
    pub mask: Option<Arc<Image>>,
    /// Tangent-space detail normal map tiled `detail_tiling` times over the base UVs (or
    /// `detail_tiling` tiles per world metre when `detail_triplanar` is true).
    pub detail_normal: Option<Arc<Image>>,
    pub detail_tiling: f32,
    pub detail_strength: f32,
    /// World-space base/PBR projection, metres per tile (zero keeps mesh UVs).
    #[serde(default, skip_serializing_if = "zero_f32")]
    pub base_triplanar_m: f32,
    /// The detail map's alpha is an albedo modulation (0.5 = neutral; rgb *= 2a, blended by
    /// `detail_strength`): close-range albedo detail from the same tiled texture.
    #[serde(default)]
    pub detail_albedo: bool,
    /// Sample `detail_normal` by world-space triplanar projection (`detail_tiling` = tiles per
    /// world metre) weighted by the geometric normal, instead of tiling over base UVs.
    #[serde(default)]
    pub detail_triplanar: bool,
    /// Lagarde specular occlusion on the environment specular.
    pub specular_occlusion: bool,
    /// Glossy coat strength (0 = off) and roughness.
    pub gloss: f32,
    pub gloss_roughness: f32,
    /// Breaks the coat up so a creature does not read uniformly wet or matte (0..1): a UV-space
    /// value-noise mask times a cavity term from the occlusion map.
    #[serde(default)]
    pub gloss_variation: f32,
    /// Noise cells across the UV square for the variation mask.
    #[serde(default = "default_gloss_noise_tiling")]
    pub gloss_noise_tiling: f32,
}
fn zero_f32(x: &f32) -> bool { *x == 0.0 }
fn default_gloss_noise_tiling() -> f32 {
    24.
}
impl Default for SurfaceParams {
    fn default() -> Self {
        Self {
            transmission: 0.,
            transmission_color: [1.; 3],
            thickness: 0.5,
            mask: None,
            detail_normal: None,
            detail_tiling: 8.,
            detail_strength: 1.,
            base_triplanar_m: 0.,
            detail_albedo: false,
            detail_triplanar: false,
            specular_occlusion: false,
            gloss: 0.,
            gloss_roughness: 0.08,
            gloss_variation: 0.,
            gloss_noise_tiling: 24.,
        }
    }
}
impl SurfaceParams {
    /// True when any feature changes shading.
    pub fn any(&self) -> bool {
        self.transmission > 0. || self.detail_normal.is_some() || self.specular_occlusion || self.gloss > 0.
    }
}
#[repr(u32)]
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WindSway {
    #[default]
    None,
    WeightedTree,
    HangingCloth,
    GrassCard,
    /// Pole-mounted flag, with UV1.x = fractional distance from the hoist.
    FlagCloth,
}

impl Default for Material {
    fn default() -> Self {
        Self {
            maps: Default::default(),
            uv_sets: [0; 5],
            emissive: [0.; 3],
            normal_scale: 1.,
            occlusion: 1.,
            nearest: false,
            base: [1.; 4],
            texture: None,
            cutoff: -1.,
            blend: false,
            double_sided: false,
            unlit: false,
            metallic: 1.,
            roughness: 1.,
            foliage: false,
            wind_sway: WindSway::None,
            impostor: 0,
            weather: Default::default(),
            surface: SurfaceParams::default(),
        }
    }
}
/// Normalise raw positions (metres) into the `[0, 1]` box the renderer expects (positions
/// relative to `bounds`, normals scaled the same way), filling `bounds`. For meshes built in
/// code; imported meshes come normalised from the loader.
pub fn normalize_positions(parts: &mut [Part]) -> [[f32; 3]; 2] {
    let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
    for p in parts.iter() {
        for v in &p.vertices {
            for k in 0..3 {
                lo[k] = lo[k].min(v.position[k]);
                hi[k] = hi[k].max(v.position[k]);
            }
        }
    }
    let safe: [f32; 3] = std::array::from_fn(|k| if hi[k] - lo[k] > 1e-8 { hi[k] - lo[k] } else { 1.0 });
    for p in parts.iter_mut() {
        for v in &mut p.vertices {
            for k in 0..3 {
                v.position[k] = (v.position[k] - lo[k]) / safe[k];
            }
            let n: [f32; 3] = std::array::from_fn(|k| v.normal[k] * safe[k]);
            let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-12);
            v.normal = n.map(|x| x / l);
        }
    }
    [lo, hi]
}
#[derive(serde::Serialize, serde::Deserialize, Debug)]
pub struct Part {
    /// Optional per-vertex RGBA weather mask, indexed exactly like `vertices`.
    /// UNORM8 channels are independent of skin weights and vertex UVs.
    pub weather_masks: Option<Vec<[u8; 4]>>,
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub material: Material,
}

/// Semantic asset category used by budget lint (`PERF-011`), LOD policy (`PERF-104`), and
/// shadow-caster defaults (`PERF-105`).
#[derive(
    serde::Serialize,
    serde::Deserialize,
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
)]
#[serde(rename_all = "snake_case")]
pub enum AssetCategory {
    HeroCharacter,
    CrowdCharacter,
    SmallProp,
    MediumProp,
    KitPiece,
    Building,
    Tree,
    Scatter,
}

impl AssetCategory {
    pub const ALL: [Self; 8] = [
        Self::HeroCharacter,
        Self::CrowdCharacter,
        Self::SmallProp,
        Self::MediumProp,
        Self::KitPiece,
        Self::Building,
        Self::Tree,
        Self::Scatter,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::HeroCharacter => "hero_character",
            Self::CrowdCharacter => "crowd_character",
            Self::SmallProp => "small_prop",
            Self::MediumProp => "medium_prop",
            Self::KitPiece => "kit_piece",
            Self::Building => "building",
            Self::Tree => "tree",
            Self::Scatter => "scatter",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "hero_character" | "hero" => Some(Self::HeroCharacter),
            "crowd_character" | "crowd" => Some(Self::CrowdCharacter),
            "small_prop" => Some(Self::SmallProp),
            "medium_prop" => Some(Self::MediumProp),
            "kit_piece" | "kit" => Some(Self::KitPiece),
            "building" | "kit_building" => Some(Self::Building),
            "tree" => Some(Self::Tree),
            "scatter" | "ground_scatter" => Some(Self::Scatter),
            _ => None,
        }
    }

    /// Default shadow casting rule per §6.1 of the performance budget table.
    /// Small props (< 0.5 m) and ground scatter default to `false`.
    pub const fn default_casts_shadow(self) -> bool {
        !matches!(self, Self::SmallProp | Self::Scatter)
    }
}

impl std::fmt::Display for AssetCategory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

const fn default_casts_shadow() -> bool {
    true
}

#[derive(serde::Serialize, serde::Deserialize, Debug)]
pub struct Mesh {
    pub rig: Option<crate::animation::Rig>,
    pub parts: Vec<Part>,
    pub bounds: [[f32; 3]; 2],
    /// Whether this mesh casts shadows (default `true` to preserve existing rendering behavior).
    #[serde(default = "default_casts_shadow")]
    pub casts_shadow: bool,
    /// Optional LOD index to use when casting shadows (`None` = use active/default mesh).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow_lod: Option<u8>,
    /// Optional semantic asset category for budget validation and default policies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_category: Option<AssetCategory>,
}

impl Default for Mesh {
    fn default() -> Self {
        Self {
            rig: None,
            parts: Vec::new(),
            bounds: [[0.0; 3]; 2],
            casts_shadow: true,
            shadow_lod: None,
            asset_category: None,
        }
    }
}

impl Mesh {
    /// True when all budget/shadow metadata fields are at their legacy defaults.
    pub const fn has_default_budget_meta(&self) -> bool {
        self.casts_shadow && self.shadow_lod.is_none() && self.asset_category.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mesh_budget_metadata_defaults_preserve_legacy_behavior() {
        let m = Mesh::default();
        assert!(m.casts_shadow);
        assert_eq!(m.shadow_lod, None);
        assert_eq!(m.asset_category, None);
        assert!(m.has_default_budget_meta());

        // Category defaults match §6.1.
        assert!(!AssetCategory::SmallProp.default_casts_shadow());
        assert!(!AssetCategory::Scatter.default_casts_shadow());
        assert!(AssetCategory::MediumProp.default_casts_shadow());
        assert!(AssetCategory::HeroCharacter.default_casts_shadow());
        assert!(AssetCategory::Building.default_casts_shadow());
        assert!(AssetCategory::Tree.default_casts_shadow());
        for cat in AssetCategory::ALL {
            assert_eq!(AssetCategory::parse(cat.as_str()), Some(cat));
        }
    }
}
