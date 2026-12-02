//! Asset and world performance budget lint (`PERF-011`, `PERF_DESIGN_v2.md` §6).
//!
//! Data-driven rules live in `assets/budgets/default-asset-budget.json` (schema
//! `rge-asset-budget/0.1`) and can be overridden via `--budget FILE`.
//!
//! Checks covered:
//! - LOD0 triangle & vertex caps per semantic category
//! - LOD chain completeness (LOD1 / LOD2 / impostor / far-cull) and reduction ratios
//! - Screen-space triangle density (`tris / projected_px_area > 2.0` at design/LOD switch distance)
//! - Texture max edge per category, mip/block-4 alignment, and compression/mip readiness accounting
//! - `casts_shadow` deviation from category defaults (e.g. small props < 0.5 m casting shadows)
//! - Skeleton bone count limits (hero <= 80, crowd <= 40)
//! - Prefab mesh sharing (instances of the same prefab must share one `Arc<Mesh>`)
//! - Per-world tier aggregate budgets (visible tris, shadow caster tris, texture VRAM, draw calls)
use crate::Project;
use agf_core::mesh::{AssetCategory, Image, Mesh};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::{Arc, LazyLock},
};

pub const BUDGET_SCHEMA: &str = "rge-asset-budget/0.1";
pub const DEFAULT_TIER: &str = "T1";

/// Screen-space triangle density settings (§6.1).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DensityBudget {
    pub target_tris_per_pixel: f64,
    pub warn_tris_per_pixel: f64,
    pub ref_height_px: u32,
    pub ref_fov_deg: f64,
}

/// Per-category asset budget row (§6.1).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CategoryBudget {
    pub label: String,
    pub max_lod0_triangles: u64,
    pub max_lod0_vertices: u64,
    /// Minimum non-impostor mesh LOD levels required (1 = LOD0 only, 2 = LOD0+LOD1, 3 = LOD0+LOD1+LOD2).
    pub required_mesh_lods: usize,
    #[serde(default)]
    pub require_impostor: bool,
    /// When true (small props), a finite far-cull distance satisfies the LOD1 requirement.
    #[serde(default)]
    pub allow_far_cull_instead_of_lod1: bool,
    /// When true (scatter), a finite far-cull distance must be configured.
    #[serde(default)]
    pub require_far_cull: bool,
    /// Maximum allowed triangle ratio `LOD[i] / LOD[i-1]` (e.g. 0.50 = <= 50%).
    #[serde(default)]
    pub lod_reduction_max_ratio: Option<f64>,
    /// Absolute triangle cap for LOD2 (e.g. crowd <= 800, building <= 3000).
    #[serde(default)]
    pub max_lod2_triangles: Option<u64>,
    /// Maximum allowed triangle ratio for mid LOD vs LOD0 (e.g. tree mid LOD <= 20%).
    #[serde(default)]
    pub mid_lod_max_ratio: Option<f64>,
    pub max_texture_px: u32,
    pub default_casts_shadow: bool,
    pub shadow_rule: String,
    #[serde(default)]
    pub max_bones: Option<usize>,
    /// Fallback viewing distance (m) used for density check when no LOD switch distance exists.
    pub default_eval_distance_m: f64,
}

/// Per-tier world-level budget limits (§6.1 & §3.11).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TierBudget {
    pub max_visible_triangles: u64,
    pub max_shadow_caster_triangles: u64,
    pub max_texture_vram_mb: f64,
    pub max_draw_calls: u64,
}

/// Complete data-driven budget table (`rge-asset-budget/0.1`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BudgetTable {
    pub schema: String,
    #[serde(default)]
    pub note: String,
    pub density: DensityBudget,
    pub categories: BTreeMap<AssetCategory, CategoryBudget>,
    pub tiers: BTreeMap<String, TierBudget>,
}

static DEFAULT_BUDGET: LazyLock<BudgetTable> = LazyLock::new(|| {
    let table: BudgetTable =
        serde_json::from_str(include_str!("../../../assets/budgets/default-asset-budget.json"))
            .expect("bundled default-asset-budget.json");
    assert_eq!(table.schema, BUDGET_SCHEMA);
    for cat in AssetCategory::ALL {
        assert!(
            table.categories.contains_key(&cat),
            "default budget table missing category {}",
            cat.as_str()
        );
    }
    table
});

pub fn default_budget() -> &'static BudgetTable {
    &DEFAULT_BUDGET
}

pub fn load_budget(path: &Path) -> Result<BudgetTable> {
    let bytes =
        std::fs::read(path).with_context(|| format!("read budget table {}", path.display()))?;
    let table: BudgetTable = serde_json::from_slice(&bytes)
        .with_context(|| format!("parse budget table {}", path.display()))?;
    ensure!(
        table.schema == BUDGET_SCHEMA,
        "budget schema `{}` != expected `{BUDGET_SCHEMA}`",
        table.schema
    );
    for cat in AssetCategory::ALL {
        ensure!(
            table.categories.contains_key(&cat),
            "budget table {} missing category `{}`",
            path.display(),
            cat.as_str()
        );
    }
    Ok(table)
}

impl BudgetTable {
    pub fn category(&self, cat: AssetCategory) -> &CategoryBudget {
        self.categories
            .get(&cat)
            .expect("validated budget table contains all categories")
    }

    pub fn tier(&self, name: &str) -> Result<(&str, &TierBudget)> {
        let upper = name.trim().to_ascii_uppercase();
        self.tiers
            .get_key_value(&upper)
            .map(|(k, v)| (k.as_str(), v))
            .with_context(|| {
                let known: Vec<&str> = self.tiers.keys().map(String::as_str).collect();
                format!("unknown tier `{name}` (known: {})", known.join(", "))
            })
    }
}

/// Measured texture metadata for one unique texture referenced by an asset or world.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TextureMetrics {
    /// Deterministic content key (`sha256(width || height || rgba)` prefix) so texture
    /// deduplication never depends on `Arc` memory addresses or parallel cache-fill races.
    pub content_key: String,
    pub slot: String,
    pub width: u32,
    pub height: u32,
    /// Uncompressed RGBA8 GPU footprint with full mip chain (`w * h * 4 * 4 / 3`).
    pub rgba8_mip_bytes: u64,
    /// Estimated BC7/BC5 compressed GPU footprint with full mip chain (~1 byte/texel * 4/3).
    pub projected_bc7_mip_bytes: u64,
    /// True when both width and height are powers of two.
    pub is_pow2: bool,
    /// True when both width and height are multiples of 4 (required for BCn block compression).
    pub is_block4_aligned: bool,
    /// Current engine generates mips on CPU at upload; false until pre-baked mip storage lands.
    pub has_prebaked_mips: bool,
    /// True when stored in a GPU block-compressed format (BCn/ASTC); false until PERF-110.
    pub is_compressed: bool,
}

/// Memoize content hashing of `Arc<Image>` pointers within one lint pass so shared textures are
/// hashed at most once while deduplicating strictly by pixel content.
#[derive(Default)]
pub struct ImageHashMemo {
    by_ptr: BTreeMap<usize, String>,
}

impl ImageHashMemo {
    pub fn content_key(&mut self, img: &Arc<Image>) -> String {
        let ptr = Arc::as_ptr(img) as usize;
        if let Some(k) = self.by_ptr.get(&ptr) {
            return k.clone();
        }
        let key = image_content_key(img);
        self.by_ptr.insert(ptr, key.clone());
        key
    }
}

pub fn image_content_key(img: &Image) -> String {
    let mut h = Sha256::new();
    h.update(img.width.to_le_bytes());
    h.update(img.height.to_le_bytes());
    h.update(&img.rgba);
    let digest = h.finalize();
    digest[..12].iter().map(|b| format!("{b:02x}")).collect()
}

impl TextureMetrics {
    pub fn from_image(img: &Arc<Image>, slot: impl Into<String>) -> Self {
        Self::from_image_with_key(img, image_content_key(img), slot)
    }

    pub fn from_image_memo(
        img: &Arc<Image>,
        slot: impl Into<String>,
        memo: &mut ImageHashMemo,
    ) -> Self {
        let key = memo.content_key(img);
        Self::from_image_with_key(img, key, slot)
    }

    fn from_image_with_key(img: &Arc<Image>, content_key: String, slot: impl Into<String>) -> Self {
        let w = img.width;
        let h = img.height;
        let pixels = u64::from(w) * u64::from(h);
        // Full mip chain adds ~1/3 over base level: ceil(pixels * 4 * 4 / 3).
        let rgba8_mip_bytes = (pixels * 4 * 4).div_ceil(3);
        let projected_bc7_mip_bytes = (pixels * 4).div_ceil(3);
        Self {
            content_key,
            slot: slot.into(),
            width: w,
            height: h,
            rgba8_mip_bytes,
            projected_bc7_mip_bytes,
            is_pow2: w > 0 && h > 0 && w.is_power_of_two() && h.is_power_of_two(),
            is_block4_aligned: w > 0 && h > 0 && w % 4 == 0 && h % 4 == 0,
            has_prebaked_mips: false,
            is_compressed: false,
        }
    }

    pub fn max_edge(&self) -> u32 {
        self.width.max(self.height)
    }
}

/// Measured geometry & texture statistics for one LOD level of a mesh.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LodMetrics {
    pub triangles: u64,
    pub vertices: u64,
    pub parts: usize,
    pub bone_count: usize,
    pub bounding_radius_m: f64,
    pub is_impostor: bool,
    pub max_texture_px: u32,
    pub textures: Vec<TextureMetrics>,
}

/// Compute world-space bounding sphere radius from a mesh's AABB and uniform/max scale.
pub fn mesh_bounding_radius_m(mesh: &Mesh, scale: f32) -> f64 {
    let lo = mesh.bounds[0];
    let hi = mesh.bounds[1];
    let dx = f64::from(hi[0] - lo[0]).abs();
    let dy = f64::from(hi[1] - lo[1]).abs();
    let dz = f64::from(hi[2] - lo[2]).abs();
    let half_diag = 0.5 * (dx * dx + dy * dy + dz * dz).sqrt();
    half_diag * f64::from(scale.abs().max(1e-4))
}

/// Collect unique textures referenced by all parts of `mesh`.
pub fn collect_mesh_textures(mesh: &Mesh) -> Vec<TextureMetrics> {
    let mut memo = ImageHashMemo::default();
    collect_mesh_textures_memo(mesh, &mut memo)
}

/// Collect unique textures referenced by all parts of `mesh`, reusing `memo` across meshes.
pub fn collect_mesh_textures_memo(mesh: &Mesh, memo: &mut ImageHashMemo) -> Vec<TextureMetrics> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    let mut push = |opt: &Option<Arc<Image>>, slot: &str| {
        if let Some(img) = opt {
            let key = memo.content_key(img);
            if seen.insert(key.clone()) {
                out.push(TextureMetrics::from_image_with_key(img, key, slot));
            }
        }
    };
    for p in &mesh.parts {
        push(&p.material.texture, "albedo");
        push(&p.material.maps[0], "normal");
        push(&p.material.maps[1], "orm");
        push(&p.material.maps[2], "ao");
        push(&p.material.maps[3], "emissive");
        push(&p.material.surface.mask, "surface_mask");
        push(&p.material.surface.detail_normal, "detail_normal");
    }
    out
}

/// Extract per-LOD geometry, rig, bounds, and texture metrics from `mesh`.
pub fn extract_lod_metrics(mesh: &Mesh, scale: f32) -> LodMetrics {
    let mut memo = ImageHashMemo::default();
    extract_lod_metrics_memo(mesh, scale, &mut memo)
}

/// Extract per-LOD metrics reusing an [`ImageHashMemo`] across a whole world/project.
pub fn extract_lod_metrics_memo(
    mesh: &Mesh,
    scale: f32,
    memo: &mut ImageHashMemo,
) -> LodMetrics {
    let mut triangles = 0u64;
    let mut vertices = 0u64;
    let mut is_impostor = !mesh.parts.is_empty();
    for p in &mesh.parts {
        triangles += (p.indices.len() / 3) as u64;
        vertices += p.vertices.len() as u64;
        if p.material.impostor == 0 {
            is_impostor = false;
        }
    }
    let bone_count = mesh.rig.as_ref().map_or(0, |r| {
        if !r.bindings.is_empty() {
            r.bindings.len()
        } else {
            r.nodes.len()
        }
    });
    let textures = collect_mesh_textures_memo(mesh, memo);
    let max_texture_px = textures.iter().map(TextureMetrics::max_edge).max().unwrap_or(0);
    LodMetrics {
        triangles,
        vertices,
        parts: mesh.parts.len(),
        bone_count,
        bounding_radius_m: mesh_bounding_radius_m(mesh, scale),
        is_impostor,
        max_texture_px,
        textures,
    }
}

/// Source context hint for category inference when `mesh.asset_category` is `None`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CategoryHint {
    None,
    Actor,
    Building,
    KitPiece,
    Tree,
    Scatter,
    Prop,
}

/// Infer semantic category from explicit override, placement context, rig, size, and asset name.
/// Returns `(category, source)` where `source` is `"explicit"` or `"inferred"`.
pub fn infer_category(
    explicit: Option<AssetCategory>,
    hint: CategoryHint,
    has_rig: bool,
    bounding_radius_m: f64,
    name: &str,
) -> (AssetCategory, &'static str) {
    if let Some(cat) = explicit {
        return (cat, "explicit");
    }
    let lower = name.to_ascii_lowercase();
    let cat = match hint {
        CategoryHint::Tree => AssetCategory::Tree,
        CategoryHint::Building => AssetCategory::Building,
        CategoryHint::KitPiece => AssetCategory::KitPiece,
        CategoryHint::Actor => {
            if has_rig {
                if lower.contains("crowd")
                    || lower.contains("villager")
                    || lower.contains("agent")
                    || lower.contains("npc")
                    || lower.contains("citizen")
                {
                    AssetCategory::CrowdCharacter
                } else {
                    AssetCategory::HeroCharacter
                }
            } else if bounding_radius_m < 0.5 {
                AssetCategory::SmallProp
            } else {
                AssetCategory::MediumProp
            }
        }
        CategoryHint::Scatter => {
            // Natural ground scatter (stones, boulders, grass cards, bushes, ferns, flowers, moss)
            // stays `Scatter`; placed small/medium domestic props in scatter rules classify by size.
            let is_prop_clutter = lower.contains("pot")
                || lower.contains("bucket")
                || lower.contains("sack")
                || lower.contains("barrel")
                || lower.contains("crate")
                || lower.contains("lantern")
                || lower.contains("cart")
                || lower.contains("bench")
                || lower.contains("table")
                || lower.contains("chair")
                || lower.contains("door-clutter");
            if is_prop_clutter {
                if bounding_radius_m < 0.5 {
                    AssetCategory::SmallProp
                } else {
                    AssetCategory::MediumProp
                }
            } else {
                AssetCategory::Scatter
            }
        }
        CategoryHint::Prop => {
            if lower.contains("wall")
                || lower.contains("gate")
                || lower.contains("tower")
                || lower.contains("arch")
                || lower.contains("bridge")
                || lower.contains("pier")
                || lower.contains("keep")
                || lower.contains("house")
                || lower.contains("cottage")
                || lower.contains("windmill")
            {
                if bounding_radius_m > 4.0 {
                    AssetCategory::Building
                } else {
                    AssetCategory::KitPiece
                }
            } else if bounding_radius_m < 0.5 {
                AssetCategory::SmallProp
            } else {
                AssetCategory::MediumProp
            }
        }
        CategoryHint::None => {
            if has_rig {
                if lower.contains("crowd") || lower.contains("agent") || lower.contains("npc") {
                    AssetCategory::CrowdCharacter
                } else {
                    AssetCategory::HeroCharacter
                }
            } else if lower.contains("tree")
                || lower.contains("oak")
                || lower.contains("pine")
                || lower.contains("birch")
                || lower.contains("sapling")
                || lower.contains("spruce")
            {
                AssetCategory::Tree
            } else if lower.contains("castle")
                || lower.contains("house")
                || lower.contains("cottage")
                || lower.contains("keep")
                || lower.contains("windmill")
                || lower.contains("hall")
                || lower.contains("building")
            {
                AssetCategory::Building
            } else if lower.contains("wall")
                || lower.contains("tower")
                || lower.contains("gate")
                || lower.contains("bridge")
                || lower.contains("pier")
                || lower.contains("compound")
                || lower.contains("kit")
            {
                AssetCategory::KitPiece
            } else if lower.contains("grass")
                || lower.contains("shrub")
                || lower.contains("bush")
                || lower.contains("fern")
                || lower.contains("flower")
                || lower.contains("boulder")
                || lower.contains("rock")
                || lower.contains("stone")
                || lower.contains("pebble")
                || lower.contains("reed")
            {
                AssetCategory::Scatter
            } else if bounding_radius_m < 0.5 {
                AssetCategory::SmallProp
            } else {
                AssetCategory::MediumProp
            }
        }
    };
    (cat, "inferred")
}

/// Input sample representing one logical asset (or LOD chain) within a world or project.
#[derive(Debug, Clone)]
pub struct AssetSample {
    pub asset_id: String,
    pub source_kind: String,
    pub category: AssetCategory,
    pub category_source: &'static str,
    pub lods: Vec<LodMetrics>,
    /// Configured LOD switch distances in metres (`switch_m[0]` = LOD0->LOD1).
    pub switch_m: Vec<f32>,
    /// True when the asset has a finite far-cull distance (e.g. scatter `lod_distances_m`).
    pub has_far_cull: bool,
    /// True when an impostor tier is attached (either last LOD with `is_impostor` or forest impostor).
    pub has_impostor: bool,
    /// Number of placed instances of this asset in the target.
    pub instance_count: usize,
    /// Active visible triangles contributed by this asset at the T1 evaluation camera.
    pub active_visible_triangles: u64,
    /// Active shadow-caster triangles contributed by this asset at the T1 evaluation camera.
    pub active_shadow_triangles: u64,
    /// Number of distinct `Arc<Mesh>` allocations backing instances of the same prefab (`> 1` = not shared).
    pub unique_mesh_allocations: usize,
    pub prefab_id: Option<String>,
    pub casts_shadow: bool,
    pub shadow_lod: Option<u8>,
}

/// Extra scene-wide geometry & texture contributions (terrain, water, grass, forest impostors, sky HDRI).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WorldExtraMetrics {
    pub eval_camera_name: String,
    pub eval_camera_eye: [f32; 3],
    pub terrain_triangles: u64,
    pub water_triangles: u64,
    pub grass_triangles: u64,
    pub forest_impostor_triangles: u64,
    pub forest_impostor_shadow_triangles: u64,
    pub estimated_draw_calls: u64,
    /// Extra GPU texture/heightfield VRAM bytes outside mesh textures (terrain layers, heightfields, HDRI, decals).
    pub extra_texture_vram_bytes: u64,
    /// Projected BC7/compressed equivalent for `extra_texture_vram_bytes`.
    pub extra_texture_vram_bc7_bytes: u64,
    /// Extra unique textures for texture pipeline accounting.
    #[serde(skip)]
    pub extra_textures: Vec<TextureMetrics>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Error,
    Warning,
    Info,
}

/// One actionable budget violation (`agf-tool/0.1` row).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LintViolation {
    pub target: String,
    pub asset_id: String,
    pub category: String,
    pub rule: String,
    pub severity: Severity,
    pub measured: serde_json::Value,
    pub cap: serde_json::Value,
    /// Ratio `measured / cap` (> 1.0 when over numeric budget; 1.0 for boolean/presence rules).
    pub ratio: f64,
    pub suggestion: String,
}

/// Compact per-asset summary inside a target report.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssetSummary {
    pub asset_id: String,
    pub source_kind: String,
    pub category: AssetCategory,
    pub category_source: String,
    pub lod0_triangles: u64,
    pub lod0_vertices: u64,
    pub mesh_lod_count: usize,
    pub has_impostor: bool,
    pub has_far_cull: bool,
    pub lod_triangles: Vec<u64>,
    pub bounding_radius_m: f64,
    pub eval_distance_m: f64,
    pub tris_per_pixel: f64,
    pub max_texture_px: u32,
    pub bone_count: usize,
    pub casts_shadow: bool,
    pub default_casts_shadow: bool,
    pub shadow_lod: Option<u8>,
    pub instance_count: usize,
    pub unique_mesh_allocations: usize,
    pub active_visible_triangles: u64,
    pub active_shadow_triangles: u64,
    pub over_budget_ratio: f64,
    pub missing_lod: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CategoryRollup {
    pub assets_total: usize,
    pub total_instances: usize,
    pub assets_over_triangle_cap: usize,
    pub assets_missing_lod: usize,
    pub assets_shadow_deviation: usize,
    pub max_lod0_triangles: u64,
    pub cap_lod0_triangles: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TexturePipelineSummary {
    pub unique_textures: usize,
    pub oversized_textures: usize,
    pub unaligned_mip_textures: usize,
    pub missing_prebaked_mips: usize,
    pub uncompressed_textures: usize,
    pub vram_rgba8_mip_mb: f64,
    pub vram_projected_bc7_mb: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorldBudgetSummary {
    pub tier: String,
    pub eval_camera_name: String,
    pub eval_camera_eye: [f32; 3],
    pub visible_triangles: u64,
    pub cap_visible_triangles: u64,
    pub visible_triangles_pass: bool,
    pub shadow_caster_triangles: u64,
    pub cap_shadow_caster_triangles: u64,
    pub shadow_caster_triangles_pass: bool,
    pub texture_vram_mb: f64,
    pub projected_bc7_texture_vram_mb: f64,
    pub cap_texture_vram_mb: f64,
    pub texture_vram_pass: bool,
    pub estimated_draw_calls: u64,
    pub cap_draw_calls: u64,
    pub draw_calls_pass: bool,
    pub terrain_triangles: u64,
    pub water_triangles: u64,
    pub grass_triangles: u64,
    pub shape_and_scatter_triangles: u64,
    pub small_props_casting_shadows_assets: usize,
    pub small_props_casting_shadows_instances: usize,
    pub small_props_shadow_triangles: u64,
    pub scatter_casting_shadows_assets: usize,
    pub scatter_casting_shadows_instances: usize,
    pub scatter_shadow_triangles: u64,
}

/// Complete lint result for one world or project file.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TargetLintReport {
    pub target_id: String,
    pub target_kind: String,
    pub path: String,
    pub tier: String,
    pub pass: bool,
    pub assets_checked: usize,
    pub error_count: usize,
    pub warning_count: usize,
    pub budget_summary: WorldBudgetSummary,
    pub texture_summary: TexturePipelineSummary,
    pub by_category: BTreeMap<AssetCategory, CategoryRollup>,
    pub assets: Vec<AssetSummary>,
    pub violations: Vec<LintViolation>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diagnostics: Vec<String>,
}

/// Compute screen-space projected pixel area of a sphere of `radius_m` at `distance_m` for a
/// reference vertical FOV and viewport height (§6.1 density rule).
pub fn projected_sphere_area_px(radius_m: f64, distance_m: f64, density: &DensityBudget) -> f64 {
    let half_fov_rad = (density.ref_fov_deg * 0.5).to_radians();
    let focal_px = (f64::from(density.ref_height_px) * 0.5) / half_fov_rad.tan().max(1e-6);
    let r_px = (radius_m.max(1e-4) * focal_px) / distance_m.max(0.25);
    std::f64::consts::PI * r_px * r_px
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

/// Lint a set of extracted asset samples and scene-wide totals against `budget` at `tier_name`.
pub fn lint_target(
    target_id: &str,
    target_kind: &str,
    path: &str,
    tier_name: &str,
    budget: &BudgetTable,
    samples: &[AssetSample],
    extra: &WorldExtraMetrics,
    diagnostics: Vec<String>,
) -> Result<TargetLintReport> {
    let (tier_key, tier_budget) = budget.tier(tier_name)?;
    let mut violations: Vec<LintViolation> = Vec::new();
    let mut assets_out: Vec<AssetSummary> = Vec::with_capacity(samples.len());
    let mut by_category: BTreeMap<AssetCategory, CategoryRollup> = BTreeMap::new();

    // Global deduplicated texture accounting across the whole target (strictly by content key).
    let mut all_textures: BTreeMap<String, TextureMetrics> = BTreeMap::new();
    let mut oversized_tex_keys: BTreeSet<String> = BTreeSet::new();
    let mut unaligned_tex_keys: BTreeSet<String> = BTreeSet::new();

    let mut shape_and_scatter_tris = 0u64;
    let mut total_shadow_tris = extra.forest_impostor_shadow_triangles;
    let mut small_prop_shadow_assets = 0usize;
    let mut small_prop_shadow_instances = 0usize;
    let mut small_prop_shadow_tris = 0u64;
    let mut scatter_shadow_assets = 0usize;
    let mut scatter_shadow_instances = 0usize;
    let mut scatter_shadow_tris = 0u64;

    for sample in samples {
        let cat_budget = budget.category(sample.category);
        let cat_str = sample.category.as_str().to_owned();
        let entry = by_category.entry(sample.category).or_insert_with(|| CategoryRollup {
            cap_lod0_triangles: cat_budget.max_lod0_triangles,
            ..Default::default()
        });
        entry.assets_total += 1;
        entry.total_instances += sample.instance_count;

        let lod0 = match sample.lods.first() {
            Some(l) => l,
            None => continue,
        };
        entry.max_lod0_triangles = entry.max_lod0_triangles.max(lod0.triangles);

        // Non-impostor mesh LOD levels.
        let mesh_lods: Vec<&LodMetrics> =
            sample.lods.iter().filter(|l| !l.is_impostor).collect();
        let mesh_lod_count = mesh_lods.len().max(1);
        let has_impostor = sample.has_impostor || sample.lods.iter().any(|l| l.is_impostor);
        let lod_triangles: Vec<u64> = sample.lods.iter().map(|l| l.triangles).collect();

        // Register all textures of this asset for global VRAM deduplication.
        let mut worst_tex_px = 0u32;
        let mut worst_unaligned: Option<&TextureMetrics> = None;
        for lod in &sample.lods {
            for t in &lod.textures {
                all_textures
                    .entry(t.content_key.clone())
                    .or_insert_with(|| t.clone());
                if t.max_edge() > worst_tex_px {
                    worst_tex_px = t.max_edge();
                }
                if t.max_edge() > cat_budget.max_texture_px {
                    oversized_tex_keys.insert(t.content_key.clone());
                }
                if t.max_edge() > 64 && (!t.is_pow2 || !t.is_block4_aligned) {
                    unaligned_tex_keys.insert(t.content_key.clone());
                    if worst_unaligned.is_none_or(|cur| t.max_edge() > cur.max_edge()) {
                        worst_unaligned = Some(t);
                    }
                }
            }
        }

        let mut asset_max_ratio = if cat_budget.max_lod0_triangles > 0 {
            lod0.triangles as f64 / cat_budget.max_lod0_triangles as f64
        } else {
            0.0
        };

        // 1. Triangle & vertex caps (LOD0).
        if lod0.triangles > cat_budget.max_lod0_triangles {
            entry.assets_over_triangle_cap += 1;
            let ratio = lod0.triangles as f64 / cat_budget.max_lod0_triangles.max(1) as f64;
            asset_max_ratio = asset_max_ratio.max(ratio);
            violations.push(LintViolation {
                target: target_id.to_owned(),
                asset_id: sample.asset_id.clone(),
                category: cat_str.clone(),
                rule: "lod0_triangles_exceeded".into(),
                severity: Severity::Error,
                measured: serde_json::json!(lod0.triangles),
                cap: serde_json::json!(cat_budget.max_lod0_triangles),
                ratio: round3(ratio),
                suggestion: format!(
                    "Decimate or re-author LOD0 from {} to <= {} triangles ({})",
                    lod0.triangles, cat_budget.max_lod0_triangles, cat_budget.label
                ),
            });
        }
        if lod0.vertices > cat_budget.max_lod0_vertices {
            let ratio = lod0.vertices as f64 / cat_budget.max_lod0_vertices.max(1) as f64;
            asset_max_ratio = asset_max_ratio.max(ratio);
            violations.push(LintViolation {
                target: target_id.to_owned(),
                asset_id: sample.asset_id.clone(),
                category: cat_str.clone(),
                rule: "lod0_vertices_exceeded".into(),
                severity: Severity::Warning,
                measured: serde_json::json!(lod0.vertices),
                cap: serde_json::json!(cat_budget.max_lod0_vertices),
                ratio: round3(ratio),
                suggestion: format!(
                    "Weld/simplify LOD0 vertices from {} to <= {}",
                    lod0.vertices, cat_budget.max_lod0_vertices
                ),
            });
        }

        // 2. LOD completeness & reduction ratios.
        let mut missing_lod = false;
        let lod_satisfied_by_cull =
            cat_budget.allow_far_cull_instead_of_lod1 && sample.has_far_cull;
        if mesh_lod_count < cat_budget.required_mesh_lods && !lod_satisfied_by_cull {
            missing_lod = true;
            let missing_desc = match cat_budget.required_mesh_lods {
                2 if cat_budget.allow_far_cull_instead_of_lod1 => {
                    "Generate LOD1 or configure a far-cull distance"
                }
                2 => "Generate LOD1 (<=50% triangles)",
                _ => "Generate full LOD1 + LOD2 chain",
            };
            violations.push(LintViolation {
                target: target_id.to_owned(),
                asset_id: sample.asset_id.clone(),
                category: cat_str.clone(),
                rule: "lod_missing".into(),
                severity: Severity::Error,
                measured: serde_json::json!({
                    "mesh_lods": mesh_lod_count,
                    "has_far_cull": sample.has_far_cull,
                }),
                cap: serde_json::json!({
                    "required_mesh_lods": cat_budget.required_mesh_lods,
                    "allow_far_cull": cat_budget.allow_far_cull_instead_of_lod1,
                }),
                ratio: round3(cat_budget.required_mesh_lods as f64 / mesh_lod_count.max(1) as f64),
                suggestion: missing_desc.into(),
            });
        }
        if cat_budget.require_impostor && !has_impostor {
            missing_lod = true;
            violations.push(LintViolation {
                target: target_id.to_owned(),
                asset_id: sample.asset_id.clone(),
                category: cat_str.clone(),
                rule: "lod_impostor_missing".into(),
                severity: Severity::Error,
                measured: serde_json::json!(false),
                cap: serde_json::json!(true),
                ratio: 1.0,
                suggestion: format!(
                    "Bake octahedral impostor tier for {} (required by §6.1)",
                    cat_budget.label
                ),
            });
        }
        if cat_budget.require_far_cull && !sample.has_far_cull {
            missing_lod = true;
            violations.push(LintViolation {
                target: target_id.to_owned(),
                asset_id: sample.asset_id.clone(),
                category: cat_str.clone(),
                rule: "far_cull_missing".into(),
                severity: Severity::Error,
                measured: serde_json::json!(false),
                cap: serde_json::json!(true),
                ratio: 1.0,
                suggestion: "Configure a finite far-cull distance (`lod_distances_m`) for ground scatter".into(),
            });
        }
        if missing_lod {
            entry.assets_missing_lod += 1;
        }

        // Step-by-step LOD reduction ratios.
        if let Some(max_ratio) = cat_budget.lod_reduction_max_ratio {
            for pair_idx in 1..mesh_lods.len() {
                let prev = mesh_lods[pair_idx - 1].triangles;
                let cur = mesh_lods[pair_idx].triangles;
                if prev > 64 {
                    let frac = cur as f64 / prev as f64;
                    if frac > max_ratio {
                        let ratio = frac / max_ratio;
                        asset_max_ratio = asset_max_ratio.max(ratio);
                        violations.push(LintViolation {
                            target: target_id.to_owned(),
                            asset_id: sample.asset_id.clone(),
                            category: cat_str.clone(),
                            rule: "lod_reduction_insufficient".into(),
                            severity: Severity::Warning,
                            measured: serde_json::json!({
                                "lod": pair_idx,
                                "triangles": cur,
                                "prev_triangles": prev,
                                "fraction": round3(frac),
                            }),
                            cap: serde_json::json!({ "max_fraction": max_ratio }),
                            ratio: round3(ratio),
                            suggestion: format!(
                                "Reduce LOD{pair_idx} from {cur} to <= {} triangles (<= {:.0}% of LOD{})",
                                (prev as f64 * max_ratio).floor() as u64,
                                max_ratio * 100.0,
                                pair_idx - 1
                            ),
                        });
                    }
                }
            }
        }
        if let Some(mid_max) = cat_budget.mid_lod_max_ratio
            && mesh_lods.len() >= 2
            && lod0.triangles > 64
        {
            // For 3+ mesh LODs (e.g. growth trees with LOD0/LOD1/proxy), check the mid/proxy simplification
            // against LOD0 (use the coarsest non-impostor mesh LOD when > 2, else LOD1).
            let mid_idx = if mesh_lods.len() >= 3 { mesh_lods.len() - 1 } else { 1 };
            let mid_tris = mesh_lods[mid_idx].triangles;
            let frac = mid_tris as f64 / lod0.triangles as f64;
            if frac > mid_max {
                let ratio = frac / mid_max;
                asset_max_ratio = asset_max_ratio.max(ratio);
                violations.push(LintViolation {
                    target: target_id.to_owned(),
                    asset_id: sample.asset_id.clone(),
                    category: cat_str.clone(),
                    rule: "lod_mid_ratio_exceeded".into(),
                    severity: Severity::Warning,
                    measured: serde_json::json!({
                        "lod": mid_idx,
                        "triangles": mid_tris,
                        "lod0_triangles": lod0.triangles,
                        "fraction": round3(frac),
                    }),
                    cap: serde_json::json!({ "max_fraction": mid_max }),
                    ratio: round3(ratio),
                    suggestion: format!(
                        "Simplify mid-range LOD{mid_idx} from {mid_tris} to <= {} triangles (<= {:.0}% of LOD0)",
                        (lod0.triangles as f64 * mid_max).floor() as u64,
                        mid_max * 100.0
                    ),
                });
            }
        }
        if let Some(lod2_cap) = cat_budget.max_lod2_triangles
            && let Some(lod2) = mesh_lods.get(2)
            && lod2.triangles > lod2_cap
        {
            let ratio = lod2.triangles as f64 / lod2_cap.max(1) as f64;
            asset_max_ratio = asset_max_ratio.max(ratio);
            violations.push(LintViolation {
                target: target_id.to_owned(),
                asset_id: sample.asset_id.clone(),
                category: cat_str.clone(),
                rule: "lod2_triangles_exceeded".into(),
                severity: Severity::Warning,
                measured: serde_json::json!(lod2.triangles),
                cap: serde_json::json!(lod2_cap),
                ratio: round3(ratio),
                suggestion: format!(
                    "Reduce LOD2 from {} to <= {} triangles",
                    lod2.triangles, lod2_cap
                ),
            });
        }

        // 3. Screen-space triangle density rule (> 2 tris/px at LOD switch / design distance).
        let eval_distance_m = sample
            .switch_m
            .first()
            .copied()
            .filter(|d| d.is_finite() && *d > 0.25)
            .map(f64::from)
            .unwrap_or(cat_budget.default_eval_distance_m);
        let proj_area_px =
            projected_sphere_area_px(lod0.bounding_radius_m, eval_distance_m, &budget.density);
        let tris_per_pixel = if proj_area_px > 1.0 {
            lod0.triangles as f64 / proj_area_px
        } else {
            lod0.triangles as f64
        };
        if lod0.triangles > 64 && tris_per_pixel > budget.density.warn_tris_per_pixel {
            let ratio = tris_per_pixel / budget.density.warn_tris_per_pixel;
            asset_max_ratio = asset_max_ratio.max(ratio);
            violations.push(LintViolation {
                target: target_id.to_owned(),
                asset_id: sample.asset_id.clone(),
                category: cat_str.clone(),
                rule: "triangle_density_exceeded".into(),
                severity: Severity::Warning,
                measured: serde_json::json!({
                    "tris_per_pixel": round3(tris_per_pixel),
                    "triangles": lod0.triangles,
                    "bounding_radius_m": round3(lod0.bounding_radius_m),
                    "eval_distance_m": round2(eval_distance_m),
                    "projected_area_px": round2(proj_area_px),
                }),
                cap: serde_json::json!(budget.density.warn_tris_per_pixel),
                ratio: round3(ratio),
                suggestion: format!(
                    "Mesh exceeds {:.1} tris/px ({:.2} tris/px at {:.1}m); decimate LOD0 or pull LOD1 switch distance closer",
                    budget.density.warn_tris_per_pixel, tris_per_pixel, eval_distance_m
                ),
            });
        }

        // 4. Texture max edge & mip/BCn alignment checks.
        if worst_tex_px > cat_budget.max_texture_px {
            let ratio = f64::from(worst_tex_px) / f64::from(cat_budget.max_texture_px.max(1));
            asset_max_ratio = asset_max_ratio.max(ratio);
            violations.push(LintViolation {
                target: target_id.to_owned(),
                asset_id: sample.asset_id.clone(),
                category: cat_str.clone(),
                rule: "texture_max_edge_exceeded".into(),
                severity: Severity::Error,
                measured: serde_json::json!(worst_tex_px),
                cap: serde_json::json!(cat_budget.max_texture_px),
                ratio: round3(ratio),
                suggestion: format!(
                    "Downscale textures from {}px to <= {}px for {}",
                    worst_tex_px, cat_budget.max_texture_px, cat_budget.label
                ),
            });
        }
        if let Some(bad_tex) = worst_unaligned {
            violations.push(LintViolation {
                target: target_id.to_owned(),
                asset_id: sample.asset_id.clone(),
                category: cat_str.clone(),
                rule: "texture_mip_unaligned".into(),
                severity: Severity::Warning,
                measured: serde_json::json!({
                    "slot": bad_tex.slot,
                    "width": bad_tex.width,
                    "height": bad_tex.height,
                }),
                cap: serde_json::json!("power_of_two_and_mult4"),
                ratio: 1.0,
                suggestion: format!(
                    "Resize {} texture ({}x{}) to power-of-two / multiple-of-4 dimensions for clean mip chains and BCn compression",
                    bad_tex.slot, bad_tex.width, bad_tex.height
                ),
            });
        }

        // 5. Shadow casting deviation from category default.
        if sample.casts_shadow != cat_budget.default_casts_shadow {
            entry.assets_shadow_deviation += 1;
            let suggestion = if !cat_budget.default_casts_shadow {
                format!(
                    "Set `casts_shadow = false` ({} default is no shadow; {} instance(s) currently casting {} tris)",
                    cat_budget.label, sample.instance_count, sample.active_shadow_triangles
                )
            } else {
                format!(
                    "Review `casts_shadow = false` override ({} default is `{}`)",
                    cat_budget.label, cat_budget.shadow_rule
                )
            };
            violations.push(LintViolation {
                target: target_id.to_owned(),
                asset_id: sample.asset_id.clone(),
                category: cat_str.clone(),
                rule: "shadow_cast_deviation".into(),
                severity: Severity::Warning,
                measured: serde_json::json!({
                    "casts_shadow": sample.casts_shadow,
                    "instances": sample.instance_count,
                    "shadow_triangles": sample.active_shadow_triangles,
                }),
                cap: serde_json::json!({
                    "default_casts_shadow": cat_budget.default_casts_shadow,
                    "shadow_rule": cat_budget.shadow_rule,
                }),
                ratio: 1.0,
                suggestion,
            });
        }

        // 6. Skeleton bone count cap.
        if let Some(max_bones) = cat_budget.max_bones
            && lod0.bone_count > max_bones
        {
            let ratio = lod0.bone_count as f64 / max_bones.max(1) as f64;
            asset_max_ratio = asset_max_ratio.max(ratio);
            violations.push(LintViolation {
                target: target_id.to_owned(),
                asset_id: sample.asset_id.clone(),
                category: cat_str.clone(),
                rule: "bone_count_exceeded".into(),
                severity: Severity::Error,
                measured: serde_json::json!(lod0.bone_count),
                cap: serde_json::json!(max_bones),
                ratio: round3(ratio),
                suggestion: format!(
                    "Reduce skeleton joints from {} to <= {} bones for {}",
                    lod0.bone_count, max_bones, cat_budget.label
                ),
            });
        }

        // 7. Prefab mesh sharing (same prefab must share one `Arc<Mesh>`).
        if sample.unique_mesh_allocations > 1 {
            let ratio = sample.unique_mesh_allocations as f64;
            violations.push(LintViolation {
                target: target_id.to_owned(),
                asset_id: sample.asset_id.clone(),
                category: cat_str.clone(),
                rule: "prefab_mesh_not_shared".into(),
                severity: Severity::Error,
                measured: serde_json::json!({
                    "unique_mesh_allocations": sample.unique_mesh_allocations,
                    "instances": sample.instance_count,
                    "prefab_id": sample.prefab_id,
                }),
                cap: serde_json::json!(1),
                ratio: round3(ratio),
                suggestion: format!(
                    "Share one `Arc<Mesh>` across all {} instances of `{}` instead of cloning {} separate meshes",
                    sample.instance_count,
                    sample.prefab_id.as_deref().unwrap_or(&sample.asset_id),
                    sample.unique_mesh_allocations
                ),
            });
        }

        // Accumulate world totals.
        shape_and_scatter_tris += sample.active_visible_triangles;
        total_shadow_tris += sample.active_shadow_triangles;
        if sample.casts_shadow && sample.category == AssetCategory::SmallProp {
            small_prop_shadow_assets += 1;
            small_prop_shadow_instances += sample.instance_count;
            small_prop_shadow_tris += sample.active_shadow_triangles;
        }
        if sample.casts_shadow && sample.category == AssetCategory::Scatter {
            scatter_shadow_assets += 1;
            scatter_shadow_instances += sample.instance_count;
            scatter_shadow_tris += sample.active_shadow_triangles;
        }

        assets_out.push(AssetSummary {
            asset_id: sample.asset_id.clone(),
            source_kind: sample.source_kind.clone(),
            category: sample.category,
            category_source: sample.category_source.to_owned(),
            lod0_triangles: lod0.triangles,
            lod0_vertices: lod0.vertices,
            mesh_lod_count,
            has_impostor,
            has_far_cull: sample.has_far_cull,
            lod_triangles,
            bounding_radius_m: round3(lod0.bounding_radius_m),
            eval_distance_m: round2(eval_distance_m),
            tris_per_pixel: round3(tris_per_pixel),
            max_texture_px: worst_tex_px,
            bone_count: lod0.bone_count,
            casts_shadow: sample.casts_shadow,
            default_casts_shadow: cat_budget.default_casts_shadow,
            shadow_lod: sample.shadow_lod,
            instance_count: sample.instance_count,
            unique_mesh_allocations: sample.unique_mesh_allocations,
            active_visible_triangles: sample.active_visible_triangles,
            active_shadow_triangles: sample.active_shadow_triangles,
            over_budget_ratio: round3(asset_max_ratio),
            missing_lod,
        });
    }

    // Add extra world textures (terrain layers, sky HDRI, decals) to global deduplicated map.
    for t in &extra.extra_textures {
        all_textures
            .entry(t.content_key.clone())
            .or_insert_with(|| t.clone());
        if t.max_edge() > 64 && (!t.is_pow2 || !t.is_block4_aligned) {
            unaligned_tex_keys.insert(t.content_key.clone());
        }
    }

    let mesh_and_extra_tex_bytes: u64 =
        all_textures.values().map(|t| t.rgba8_mip_bytes).sum::<u64>()
            + extra.extra_texture_vram_bytes;
    let mesh_and_extra_bc7_bytes: u64 = all_textures
        .values()
        .map(|t| t.projected_bc7_mip_bytes)
        .sum::<u64>()
        + extra.extra_texture_vram_bc7_bytes;

    let texture_vram_mb = mesh_and_extra_tex_bytes as f64 / (1024.0 * 1024.0);
    let projected_bc7_mb = mesh_and_extra_bc7_bytes as f64 / (1024.0 * 1024.0);

    let texture_summary = TexturePipelineSummary {
        unique_textures: all_textures.len(),
        oversized_textures: oversized_tex_keys.len(),
        unaligned_mip_textures: unaligned_tex_keys.len(),
        missing_prebaked_mips: all_textures.values().filter(|t| !t.has_prebaked_mips).count(),
        uncompressed_textures: all_textures.values().filter(|t| !t.is_compressed).count(),
        vram_rgba8_mip_mb: round2(texture_vram_mb),
        vram_projected_bc7_mb: round2(projected_bc7_mb),
    };

    let visible_triangles = shape_and_scatter_tris
        + extra.terrain_triangles
        + extra.water_triangles
        + extra.grass_triangles
        + extra.forest_impostor_triangles;

    // 8. World-level tier aggregate checks.
    let visible_triangles_pass = visible_triangles <= tier_budget.max_visible_triangles;
    if !visible_triangles_pass {
        let ratio = visible_triangles as f64 / tier_budget.max_visible_triangles.max(1) as f64;
        violations.push(LintViolation {
            target: target_id.to_owned(),
            asset_id: format!("world:{target_id}"),
            category: "world_tier_budget".into(),
            rule: "world_visible_triangles_exceeded".into(),
            severity: Severity::Error,
            measured: serde_json::json!(visible_triangles),
            cap: serde_json::json!(tier_budget.max_visible_triangles),
            ratio: round3(ratio),
            suggestion: format!(
                "Reduce {tier_key} visible triangles from {visible_triangles} to <= {} via LOD chains (PERF-104) and culling (PERF-103)",
                tier_budget.max_visible_triangles
            ),
        });
    }

    let shadow_caster_triangles_pass = total_shadow_tris <= tier_budget.max_shadow_caster_triangles;
    if !shadow_caster_triangles_pass {
        let ratio =
            total_shadow_tris as f64 / tier_budget.max_shadow_caster_triangles.max(1) as f64;
        violations.push(LintViolation {
            target: target_id.to_owned(),
            asset_id: format!("world:{target_id}"),
            category: "world_tier_budget".into(),
            rule: "world_shadow_caster_triangles_exceeded".into(),
            severity: Severity::Error,
            measured: serde_json::json!(total_shadow_tris),
            cap: serde_json::json!(tier_budget.max_shadow_caster_triangles),
            ratio: round3(ratio),
            suggestion: format!(
                "Reduce {tier_key} shadow caster triangles from {total_shadow_tris} to <= {} (disable small_prop/scatter shadows and assign shadow_lod, PERF-105)",
                tier_budget.max_shadow_caster_triangles
            ),
        });
    }

    let texture_vram_pass = texture_vram_mb <= tier_budget.max_texture_vram_mb;
    if !texture_vram_pass {
        let ratio = texture_vram_mb / tier_budget.max_texture_vram_mb.max(1.0);
        violations.push(LintViolation {
            target: target_id.to_owned(),
            asset_id: format!("world:{target_id}"),
            category: "world_tier_budget".into(),
            rule: "world_texture_vram_exceeded".into(),
            severity: Severity::Error,
            measured: serde_json::json!(round2(texture_vram_mb)),
            cap: serde_json::json!(tier_budget.max_texture_vram_mb),
            ratio: round3(ratio),
            suggestion: format!(
                "Reduce {tier_key} texture VRAM from {:.1} MB to <= {:.1} MB (BC7/ASTC compression PERF-110 projects {:.1} MB)",
                texture_vram_mb, tier_budget.max_texture_vram_mb, projected_bc7_mb
            ),
        });
    }

    let draw_calls_pass = extra.estimated_draw_calls <= tier_budget.max_draw_calls;
    if !draw_calls_pass {
        let ratio = extra.estimated_draw_calls as f64 / tier_budget.max_draw_calls.max(1) as f64;
        violations.push(LintViolation {
            target: target_id.to_owned(),
            asset_id: format!("world:{target_id}"),
            category: "world_tier_budget".into(),
            rule: "world_draw_calls_exceeded".into(),
            severity: Severity::Warning,
            measured: serde_json::json!(extra.estimated_draw_calls),
            cap: serde_json::json!(tier_budget.max_draw_calls),
            ratio: round3(ratio),
            suggestion: format!(
                "Reduce {tier_key} draw calls from {} to <= {} via retained instanced sorting (PERF-004)",
                extra.estimated_draw_calls, tier_budget.max_draw_calls
            ),
        });
    }

    // Deterministic ordering: worst over-budget assets first.
    assets_out.sort_by(|a, b| {
        b.over_budget_ratio
            .total_cmp(&a.over_budget_ratio)
            .then_with(|| b.lod0_triangles.cmp(&a.lod0_triangles))
            .then_with(|| a.asset_id.cmp(&b.asset_id))
    });
    violations.sort_by(|a, b| {
        a.severity
            .cmp(&b.severity)
            .then_with(|| b.ratio.total_cmp(&a.ratio))
            .then_with(|| a.asset_id.cmp(&b.asset_id))
            .then_with(|| a.rule.cmp(&b.rule))
    });

    let error_count = violations
        .iter()
        .filter(|v| v.severity == Severity::Error)
        .count();
    let warning_count = violations
        .iter()
        .filter(|v| v.severity == Severity::Warning)
        .count();

    let budget_summary = WorldBudgetSummary {
        tier: tier_key.to_owned(),
        eval_camera_name: extra.eval_camera_name.clone(),
        eval_camera_eye: extra.eval_camera_eye,
        visible_triangles,
        cap_visible_triangles: tier_budget.max_visible_triangles,
        visible_triangles_pass,
        shadow_caster_triangles: total_shadow_tris,
        cap_shadow_caster_triangles: tier_budget.max_shadow_caster_triangles,
        shadow_caster_triangles_pass,
        texture_vram_mb: round2(texture_vram_mb),
        projected_bc7_texture_vram_mb: round2(projected_bc7_mb),
        cap_texture_vram_mb: tier_budget.max_texture_vram_mb,
        texture_vram_pass,
        estimated_draw_calls: extra.estimated_draw_calls,
        cap_draw_calls: tier_budget.max_draw_calls,
        draw_calls_pass,
        terrain_triangles: extra.terrain_triangles,
        water_triangles: extra.water_triangles,
        grass_triangles: extra.grass_triangles,
        shape_and_scatter_triangles: shape_and_scatter_tris,
        small_props_casting_shadows_assets: small_prop_shadow_assets,
        small_props_casting_shadows_instances: small_prop_shadow_instances,
        small_props_shadow_triangles: small_prop_shadow_tris,
        scatter_casting_shadows_assets: scatter_shadow_assets,
        scatter_casting_shadows_instances: scatter_shadow_instances,
        scatter_shadow_triangles: scatter_shadow_tris,
    };

    Ok(TargetLintReport {
        target_id: target_id.to_owned(),
        target_kind: target_kind.to_owned(),
        path: path.to_owned(),
        tier: tier_key.to_owned(),
        pass: error_count == 0,
        assets_checked: assets_out.len(),
        error_count,
        warning_count,
        budget_summary,
        texture_summary,
        by_category,
        assets: assets_out,
        violations,
        diagnostics,
    })
}

/// Lint an `agf-content/0.1` project file (`project.agf.json`) purely on CPU.
pub fn lint_project(path: &Path, tier_name: &str, budget: &BudgetTable) -> Result<TargetLintReport> {
    let project = Project::load(path)
        .with_context(|| format!("load project {}", path.display()))?;
    let project_id = project.config["project_id"]
        .as_str()
        .unwrap_or("project")
        .to_owned();

    // Map asset_id -> referencing prefab_ids and scale from prefab 3d profiles.
    let mut asset_prefabs: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut asset_scales: BTreeMap<String, f32> = BTreeMap::new();
    let mut prefab_mesh_ptrs: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();

    for (prefab_id, prefab) in &project.prefabs {
        if let Some(p3d) = prefab.get("profiles").and_then(|p| p.get("3d"))
            && let Some(asset_id) = p3d.get("asset_id").and_then(|v| v.as_str())
        {
            asset_prefabs
                .entry(asset_id.to_owned())
                .or_default()
                .push(prefab_id.clone());
            if let Some(sz) = p3d.get("size").and_then(|v| v.as_array()) {
                let max_dim = sz
                    .iter()
                    .filter_map(|v| v.as_f64())
                    .fold(0.0_f64, f64::max) as f32;
                if max_dim > 0.0 {
                    asset_scales
                        .entry(asset_id.to_owned())
                        .and_modify(|s| *s = s.max(max_dim))
                        .or_insert(max_dim);
                }
            }
            if let Some(mesh) = project.meshes.get(asset_id) {
                prefab_mesh_ptrs
                    .entry(prefab_id.clone())
                    .or_default()
                    .insert(Arc::as_ptr(mesh) as usize);
            }
        }
    }

    // Count how many scene decor items reference each prefab.
    let mut prefab_instances: BTreeMap<String, usize> = BTreeMap::new();
    for scene in project.scenes.values() {
        if let Some(decor) = scene.get("decor").and_then(|v| v.as_array()) {
            for item in decor {
                if let Some(pid) = item.get("prefab_id").and_then(|v| v.as_str()) {
                    *prefab_instances.entry(pid.to_owned()).or_insert(0) += 1;
                }
            }
        }
    }

    let mut samples: Vec<AssetSample> = Vec::new();
    let mut draw_calls = 0u64;

    for (asset_id, mesh) in &project.meshes {
        // Skip sprite sub-frame slices (`id#frame`) to avoid double counting sprite sheets.
        if asset_id.contains('#') {
            continue;
        }
        let meta = project.assets.get(asset_id);
        let tags: Vec<String> = meta
            .and_then(|v| v.get("tags"))
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|t| t.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();

        // Compute effective scale: project meshes are normalized to bounds, and prefab `size` scales
        // the mesh bounds in 3D projection.
        let [lo, hi] = mesh.bounds;
        let raw_max_ext = (hi[0] - lo[0])
            .abs()
            .max((hi[1] - lo[1]).abs())
            .max((hi[2] - lo[2]).abs())
            .max(1e-4);
        let scale = asset_scales
            .get(asset_id)
            .map(|target| target / raw_max_ext)
            .unwrap_or(1.0);

        let lod0 = extract_lod_metrics(mesh, scale);
        let hint = if tags.iter().any(|t| t == "character" || t == "actor") {
            CategoryHint::Actor
        } else if tags.iter().any(|t| t == "flora" || t == "tree") {
            CategoryHint::Tree
        } else if tags.iter().any(|t| t == "building" || t == "architecture") {
            CategoryHint::Building
        } else {
            CategoryHint::None
        };
        let prefabs = asset_prefabs.get(asset_id);
        let first_prefab = prefabs.and_then(|v| v.first()).cloned();
        let name_hint = first_prefab
            .as_deref()
            .map(|p| format!("{asset_id} {p}"))
            .unwrap_or_else(|| asset_id.clone());

        let (category, category_source) = infer_category(
            mesh.asset_category,
            hint,
            mesh.rig.is_some(),
            lod0.bounding_radius_m,
            &name_hint,
        );

        let instance_count: usize = prefabs
            .map(|ps| {
                ps.iter()
                    .map(|p| prefab_instances.get(p).copied().unwrap_or(1))
                    .sum::<usize>()
            })
            .unwrap_or(1)
            .max(1);

        let unique_mesh_allocations = first_prefab
            .as_ref()
            .and_then(|p| prefab_mesh_ptrs.get(p))
            .map_or(1, BTreeSet::len)
            .max(1);

        let active_visible_triangles = lod0.triangles * instance_count as u64;
        let active_shadow_triangles = if mesh.casts_shadow {
            active_visible_triangles
        } else {
            0
        };
        draw_calls += (lod0.parts.max(1) * instance_count) as u64;

        samples.push(AssetSample {
            asset_id: format!("project:{project_id}:{asset_id}"),
            source_kind: meta
                .and_then(|v| v.get("asset_type"))
                .and_then(|v| v.as_str())
                .unwrap_or("mesh")
                .to_owned(),
            category,
            category_source,
            lods: vec![lod0],
            switch_m: Vec::new(),
            has_far_cull: false,
            has_impostor: false,
            instance_count,
            active_visible_triangles,
            active_shadow_triangles,
            unique_mesh_allocations,
            prefab_id: first_prefab,
            casts_shadow: mesh.casts_shadow,
            shadow_lod: mesh.shadow_lod,
        });
    }

    let extra = WorldExtraMetrics {
        eval_camera_name: "project_3d".into(),
        eval_camera_eye: [0.0, 10.0, 10.0],
        estimated_draw_calls: draw_calls,
        ..Default::default()
    };

    lint_target(
        &project_id,
        "project",
        &path.display().to_string(),
        tier_name,
        budget,
        &samples,
        &extra,
        Vec::new(),
    )
}

/// Top over-budget asset row aggregated across all linted targets.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TopOverBudgetRow {
    pub asset_id: String,
    pub category: AssetCategory,
    pub lod0_triangles: u64,
    pub cap_lod0_triangles: u64,
    pub over_budget_ratio: f64,
    pub max_texture_px: u32,
    pub tris_per_pixel: f64,
    pub mesh_lod_count: usize,
    pub has_impostor: bool,
    pub casts_shadow: bool,
    pub worst_rule: String,
    pub suggestion: String,
    pub targets: Vec<String>,
}

/// Cross-target missing-LOD summary per category.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CategoryMissingLodRow {
    pub category: AssetCategory,
    pub total_unique_assets: usize,
    pub missing_lod_assets: usize,
    pub missing_pct: f64,
    pub sample_assets: Vec<String>,
}

/// Cross-target summary of small props & scatter currently casting shadows.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShadowOffendersSummary {
    pub unique_assets: usize,
    pub total_instances_across_targets: usize,
    pub max_instances_in_single_world: usize,
    pub max_shadow_triangles_in_single_world: u64,
    pub sample_assets: Vec<String>,
}

/// Compact per-target row for the executive table.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TargetSummaryRow {
    pub target_id: String,
    pub target_kind: String,
    pub path: String,
    pub assets_checked: usize,
    pub errors: usize,
    pub warnings: usize,
    pub visible_triangles: u64,
    pub cap_visible_triangles: u64,
    pub visible_pass: bool,
    pub shadow_caster_triangles: u64,
    pub cap_shadow_caster_triangles: u64,
    pub shadow_pass: bool,
    pub texture_vram_mb: f64,
    pub projected_bc7_mb: f64,
    pub cap_texture_vram_mb: f64,
    pub vram_pass: bool,
    pub estimated_draw_calls: u64,
    pub small_props_casting_shadows_instances: usize,
    pub scatter_casting_shadows_instances: usize,
}

/// Cross-target executive summary attached to the `agf-tool/0.1` output.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecutiveSummary {
    pub tier: String,
    pub targets_checked: usize,
    pub targets_passing_tier_budget: usize,
    pub total_assets_checked: usize,
    pub total_errors: usize,
    pub total_warnings: usize,
    pub top_20_over_budget_assets: Vec<TopOverBudgetRow>,
    pub categories_missing_lod: Vec<CategoryMissingLodRow>,
    pub small_props_casting_shadows: ShadowOffendersSummary,
    pub scatter_casting_shadows: ShadowOffendersSummary,
    pub per_target_summary: Vec<TargetSummaryRow>,
}

/// Complete multi-target lint report emitted by `agf asset-lint`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchLintReport {
    pub schema_version: String,
    pub command: String,
    pub budget_schema: String,
    pub budget_source: String,
    pub ok: bool,
    pub strict: bool,
    pub pass: bool,
    pub tier: String,
    pub elapsed_ms: f64,
    pub summary: ExecutiveSummary,
    pub targets: Vec<TargetLintReport>,
}

impl BatchLintReport {
    pub fn build(
        tier: &str,
        strict: bool,
        budget_source: &str,
        budget: &BudgetTable,
        elapsed_ms: f64,
        targets: Vec<TargetLintReport>,
    ) -> Result<Self> {
        let (tier_key, _) = budget.tier(tier)?;
        let total_errors: usize = targets.iter().map(|t| t.error_count).sum();
        let total_warnings: usize = targets.iter().map(|t| t.warning_count).sum();
        let total_assets_checked: usize = targets.iter().map(|t| t.assets_checked).sum();
        let targets_passing_tier_budget = targets
            .iter()
            .filter(|t| {
                t.budget_summary.visible_triangles_pass
                    && t.budget_summary.shadow_caster_triangles_pass
                    && t.budget_summary.texture_vram_pass
            })
            .count();

        // Deduplicate assets across targets by `(asset_id, category)` for executive rollups.
        #[derive(Default)]
        struct AssetAgg {
            lod0_triangles: u64,
            cap_lod0_triangles: u64,
            over_budget_ratio: f64,
            max_texture_px: u32,
            tris_per_pixel: f64,
            mesh_lod_count: usize,
            has_impostor: bool,
            casts_shadow: bool,
            missing_lod: bool,
            worst_rule: String,
            suggestion: String,
            targets: BTreeSet<String>,
        }
        let mut agg_map: BTreeMap<(String, AssetCategory), AssetAgg> = BTreeMap::new();
        let mut small_prop_assets: BTreeSet<String> = BTreeSet::new();
        let mut scatter_assets: BTreeSet<String> = BTreeSet::new();
        let mut small_prop_total_inst = 0usize;
        let mut small_prop_max_inst = 0usize;
        let mut small_prop_max_shadow_tris = 0u64;
        let mut scatter_total_inst = 0usize;
        let mut scatter_max_inst = 0usize;
        let mut scatter_max_shadow_tris = 0u64;

        let mut per_target_summary = Vec::with_capacity(targets.len());

        for t in &targets {
            let bs = &t.budget_summary;
            per_target_summary.push(TargetSummaryRow {
                target_id: t.target_id.clone(),
                target_kind: t.target_kind.clone(),
                path: t.path.clone(),
                assets_checked: t.assets_checked,
                errors: t.error_count,
                warnings: t.warning_count,
                visible_triangles: bs.visible_triangles,
                cap_visible_triangles: bs.cap_visible_triangles,
                visible_pass: bs.visible_triangles_pass,
                shadow_caster_triangles: bs.shadow_caster_triangles,
                cap_shadow_caster_triangles: bs.cap_shadow_caster_triangles,
                shadow_pass: bs.shadow_caster_triangles_pass,
                texture_vram_mb: bs.texture_vram_mb,
                projected_bc7_mb: bs.projected_bc7_texture_vram_mb,
                cap_texture_vram_mb: bs.cap_texture_vram_mb,
                vram_pass: bs.texture_vram_pass,
                estimated_draw_calls: bs.estimated_draw_calls,
                small_props_casting_shadows_instances: bs.small_props_casting_shadows_instances,
                scatter_casting_shadows_instances: bs.scatter_casting_shadows_instances,
            });

            small_prop_total_inst += bs.small_props_casting_shadows_instances;
            small_prop_max_inst = small_prop_max_inst.max(bs.small_props_casting_shadows_instances);
            small_prop_max_shadow_tris =
                small_prop_max_shadow_tris.max(bs.small_props_shadow_triangles);
            scatter_total_inst += bs.scatter_casting_shadows_instances;
            scatter_max_inst = scatter_max_inst.max(bs.scatter_casting_shadows_instances);
            scatter_max_shadow_tris = scatter_max_shadow_tris.max(bs.scatter_shadow_triangles);

            // Map asset_id -> worst violation for suggestion lookup.
            let mut worst_viol: BTreeMap<&str, &LintViolation> = BTreeMap::new();
            for v in &t.violations {
                worst_viol
                    .entry(v.asset_id.as_str())
                    .and_modify(|cur| {
                        if (v.severity, b_f64(v.ratio)) < (cur.severity, b_f64(cur.ratio)) {
                            *cur = v;
                        }
                    })
                    .or_insert(v);
            }

            for a in &t.assets {
                let cap_tris = budget.category(a.category).max_lod0_triangles;
                let e = agg_map
                    .entry((a.asset_id.clone(), a.category))
                    .or_default();
                e.cap_lod0_triangles = cap_tris;
                if a.over_budget_ratio >= e.over_budget_ratio {
                    e.lod0_triangles = a.lod0_triangles.max(e.lod0_triangles);
                    e.over_budget_ratio = a.over_budget_ratio;
                    e.max_texture_px = a.max_texture_px.max(e.max_texture_px);
                    e.tris_per_pixel = a.tris_per_pixel.max(e.tris_per_pixel);
                    e.mesh_lod_count = a.mesh_lod_count;
                    e.has_impostor = a.has_impostor;
                    e.casts_shadow = a.casts_shadow;
                }
                e.missing_lod |= a.missing_lod;
                if let Some(v) = worst_viol.get(a.asset_id.as_str())
                    && e.worst_rule.is_empty()
                {
                    e.worst_rule = v.rule.clone();
                    e.suggestion = v.suggestion.clone();
                }
                e.targets.insert(t.target_id.clone());

                if a.casts_shadow && a.category == AssetCategory::SmallProp {
                    small_prop_assets.insert(a.asset_id.clone());
                }
                if a.casts_shadow && a.category == AssetCategory::Scatter {
                    scatter_assets.insert(a.asset_id.clone());
                }
            }
        }

        // Top 20 over-budget assets (strictly > 1.0 ratio or having an Error/Warning violation).
        let mut over_rows: Vec<TopOverBudgetRow> = agg_map
            .iter()
            .filter(|(_, agg)| agg.over_budget_ratio > 1.0 || !agg.worst_rule.is_empty())
            .map(|((asset_id, cat), agg)| TopOverBudgetRow {
                asset_id: asset_id.clone(),
                category: *cat,
                lod0_triangles: agg.lod0_triangles,
                cap_lod0_triangles: agg.cap_lod0_triangles,
                over_budget_ratio: round3(agg.over_budget_ratio),
                max_texture_px: agg.max_texture_px,
                tris_per_pixel: round3(agg.tris_per_pixel),
                mesh_lod_count: agg.mesh_lod_count,
                has_impostor: agg.has_impostor,
                casts_shadow: agg.casts_shadow,
                worst_rule: agg.worst_rule.clone(),
                suggestion: agg.suggestion.clone(),
                targets: agg.targets.iter().cloned().collect(),
            })
            .collect();
        over_rows.sort_by(|a, b| {
            b.over_budget_ratio
                .total_cmp(&a.over_budget_ratio)
                .then_with(|| b.lod0_triangles.cmp(&a.lod0_triangles))
                .then_with(|| a.asset_id.cmp(&b.asset_id))
        });
        over_rows.truncate(20);

        // Categories missing LOD.
        let mut categories_missing_lod = Vec::new();
        for cat in AssetCategory::ALL {
            let mut total = 0usize;
            let mut missing = 0usize;
            let mut samples = Vec::new();
            for ((asset_id, c), agg) in &agg_map {
                if *c == cat {
                    total += 1;
                    if agg.missing_lod {
                        missing += 1;
                        if samples.len() < 8 {
                            samples.push(asset_id.clone());
                        }
                    }
                }
            }
            if total > 0 {
                categories_missing_lod.push(CategoryMissingLodRow {
                    category: cat,
                    total_unique_assets: total,
                    missing_lod_assets: missing,
                    missing_pct: round2(100.0 * missing as f64 / total as f64),
                    sample_assets: samples,
                });
            }
        }

        let pass = total_errors == 0;
        let ok = if strict { pass } else { true };

        Ok(Self {
            schema_version: "agf-tool/0.1".into(),
            command: "asset-lint".into(),
            budget_schema: budget.schema.clone(),
            budget_source: budget_source.to_owned(),
            ok,
            strict,
            pass,
            tier: tier_key.to_owned(),
            elapsed_ms: round2(elapsed_ms),
            summary: ExecutiveSummary {
                tier: tier_key.to_owned(),
                targets_checked: targets.len(),
                targets_passing_tier_budget,
                total_assets_checked,
                total_errors,
                total_warnings,
                top_20_over_budget_assets: over_rows,
                categories_missing_lod,
                small_props_casting_shadows: ShadowOffendersSummary {
                    unique_assets: small_prop_assets.len(),
                    total_instances_across_targets: small_prop_total_inst,
                    max_instances_in_single_world: small_prop_max_inst,
                    max_shadow_triangles_in_single_world: small_prop_max_shadow_tris,
                    sample_assets: small_prop_assets.iter().take(12).cloned().collect(),
                },
                scatter_casting_shadows: ShadowOffendersSummary {
                    unique_assets: scatter_assets.len(),
                    total_instances_across_targets: scatter_total_inst,
                    max_instances_in_single_world: scatter_max_inst,
                    max_shadow_triangles_in_single_world: scatter_max_shadow_tris,
                    sample_assets: scatter_assets.iter().take(12).cloned().collect(),
                },
                per_target_summary,
            },
            targets,
        })
    }
}

/// Negated f64 wrapper for descending ratio ordering in tuple comparisons.
fn b_f64(v: f64) -> i64 {
    -(v * 1000.0).round() as i64
}

/// Discover all `*.world.json` files recursively under `dir`, sorted by relative path.
pub fn discover_files_with_suffix(dir: &Path, suffix: &str) -> Result<Vec<std::path::PathBuf>> {
    let mut out = Vec::new();
    fn walk(dir: &Path, suffix: &str, out: &mut Vec<std::path::PathBuf>) -> Result<()> {
        if !dir.is_dir() {
            return Ok(());
        }
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .with_context(|| format!("read_dir {}", dir.display()))?
            .collect::<std::io::Result<Vec<_>>>()?;
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let p = entry.path();
            if p.is_dir() {
                walk(&p, suffix, out)?;
            } else if p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.ends_with(suffix)) {
                out.push(p);
            }
        }
        Ok(())
    }
    walk(dir, suffix, &mut out)?;
    out.sort();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use agf_core::mesh::{Material, Part, Vertex};

    fn make_mesh(
        tris: usize,
        half_extent_m: f32,
        tex_px: Option<(u32, u32)>,
        bones: usize,
        casts_shadow: bool,
        category: Option<AssetCategory>,
    ) -> Mesh {
        let vertices: Vec<Vertex> = (0..tris.saturating_mul(3).max(3))
            .map(|_| Vertex {
                tangent: [1.0, 0.0, 0.0, 1.0],
                uv1: [0.0; 2],
                joints: [0; 4],
                weights: [1.0, 0.0, 0.0, 0.0],
                position: [0.5; 3],
                normal: [0.0, 1.0, 0.0],
                uv: [0.0; 2],
            })
            .collect();
        let indices: Vec<u32> = (0..(tris * 3) as u32).collect();
        let texture = tex_px.map(|(w, h)| {
            Arc::new(Image {
                width: w,
                height: h,
                rgba: vec![255; (w * h * 4) as usize],
            })
        });
        let rig = if bones > 0 {
            let mut nodes = Vec::with_capacity(bones);
            let mut order = Vec::with_capacity(bones);
            let mut bindings = Vec::with_capacity(bones);
            for i in 0..bones {
                nodes.push(agf_core::animation::Node {
                    name: format!("j{i}"),
                    parent: if i == 0 { None } else { Some(i - 1) },
                    local: glam::Mat4::IDENTITY,
                    translation: glam::Vec3::ZERO,
                    rotation: glam::Quat::IDENTITY,
                    scale: glam::Vec3::ONE,
                });
                order.push(i);
                bindings.push((i, glam::Mat4::IDENTITY));
            }
            Some(agf_core::animation::Rig {
                skinned: true,
                nodes,
                order,
                bindings,
                clips: Vec::new(),
                normalize: glam::Mat4::IDENTITY,
                denormalize: glam::Mat4::IDENTITY,
                driver: None,
                soft: None,
            })
        } else {
            None
        };
        Mesh {
            rig,
            parts: vec![Part {
                weather_masks: None,
                vertices,
                indices,
                material: Material {
                    texture,
                    ..Default::default()
                },
            }],
            bounds: [[-half_extent_m; 3], [half_extent_m; 3]],
            casts_shadow,
            shadow_lod: None,
            asset_category: category,
        }
    }

    #[test]
    fn legacy_mesh_json_deserializes_with_default_budget_metadata() {
        let legacy: Mesh =
            serde_json::from_str(r#"{"rig":null,"parts":[],"bounds":[[0,0,0],[1,1,1]]}"#)
                .expect("deserialize legacy mesh");
        assert!(legacy.casts_shadow);
        assert_eq!(legacy.shadow_lod, None);
        assert_eq!(legacy.asset_category, None);
        assert!(legacy.has_default_budget_meta());
    }

    #[test]
    fn default_budget_table_matches_perf_design_v2_section_6_1() {
        let b = default_budget();
        assert_eq!(b.schema, BUDGET_SCHEMA);
        assert_eq!(b.category(AssetCategory::HeroCharacter).max_lod0_triangles, 30_000);
        assert_eq!(b.category(AssetCategory::HeroCharacter).max_bones, Some(80));
        assert_eq!(b.category(AssetCategory::CrowdCharacter).max_lod0_triangles, 8_000);
        assert_eq!(b.category(AssetCategory::CrowdCharacter).max_bones, Some(40));
        assert_eq!(b.category(AssetCategory::SmallProp).max_lod0_triangles, 1_500);
        assert!(!b.category(AssetCategory::SmallProp).default_casts_shadow);
        assert_eq!(b.category(AssetCategory::MediumProp).max_lod0_triangles, 6_000);
        assert_eq!(b.category(AssetCategory::KitPiece).max_lod0_triangles, 5_000);
        assert_eq!(b.category(AssetCategory::Building).max_lod0_triangles, 60_000);
        assert_eq!(b.category(AssetCategory::Building).max_lod2_triangles, Some(3_000));
        assert_eq!(b.category(AssetCategory::Tree).max_lod0_triangles, 25_000);
        assert_eq!(b.category(AssetCategory::Tree).mid_lod_max_ratio, Some(0.2));
        assert_eq!(b.category(AssetCategory::Scatter).max_lod0_triangles, 800);
        assert!(!b.category(AssetCategory::Scatter).default_casts_shadow);
        assert!((b.density.warn_tris_per_pixel - 2.0).abs() < 1e-9);
        let (_, t1) = b.tier("T1").unwrap();
        assert_eq!(t1.max_visible_triangles, 1_500_000);
        assert_eq!(t1.max_shadow_caster_triangles, 600_000);
        assert!((t1.max_texture_vram_mb - 1536.0).abs() < 1e-6);
    }

    #[test]
    fn budget_lint_catches_all_eight_rule_families() {
        let b = default_budget();
        // 1. Over-tessellated small prop casting shadows with oversized unaligned texture & unshared prefab.
        let small_bad = make_mesh(4_000, 0.04, Some((1000, 1000)), 0, true, Some(AssetCategory::SmallProp));
        // 2. Crowd character exceeding bone count (50 > 40), missing impostor, insufficient LOD reduction.
        let crowd_lod0 = make_mesh(9_000, 0.9, Some((2048, 2048)), 50, true, Some(AssetCategory::CrowdCharacter));
        let crowd_lod1 = make_mesh(7_000, 0.9, None, 50, true, Some(AssetCategory::CrowdCharacter));
        let crowd_lod2 = make_mesh(1_200, 0.9, None, 50, true, Some(AssetCategory::CrowdCharacter));

        let samples = vec![
            AssetSample {
                asset_id: "prop:teeth_cluster".into(),
                source_kind: "prop".into(),
                category: AssetCategory::SmallProp,
                category_source: "explicit",
                lods: vec![extract_lod_metrics(&small_bad, 1.0)],
                switch_m: vec![5.0],
                has_far_cull: false,
                has_impostor: false,
                instance_count: 10,
                active_visible_triangles: 40_000,
                active_shadow_triangles: 40_000,
                unique_mesh_allocations: 3,
                prefab_id: Some("prefab.teeth".into()),
                casts_shadow: true,
                shadow_lod: None,
            },
            AssetSample {
                asset_id: "actor:crowd_villager".into(),
                source_kind: "actor".into(),
                category: AssetCategory::CrowdCharacter,
                category_source: "explicit",
                lods: vec![
                    extract_lod_metrics(&crowd_lod0, 1.0),
                    extract_lod_metrics(&crowd_lod1, 1.0),
                    extract_lod_metrics(&crowd_lod2, 1.0),
                ],
                switch_m: vec![15.0, 40.0],
                has_far_cull: false,
                has_impostor: false,
                instance_count: 100,
                active_visible_triangles: 1_600_000,
                active_shadow_triangles: 700_000,
                unique_mesh_allocations: 1,
                prefab_id: Some("prefab.villager".into()),
                casts_shadow: true,
                shadow_lod: None,
            },
        ];

        let extra = WorldExtraMetrics {
            eval_camera_name: "aerial".into(),
            eval_camera_eye: [0.0, 50.0, 50.0],
            estimated_draw_calls: 2000,
            ..Default::default()
        };

        let rep = lint_target("test-world", "world", "test.world.json", "T1", b, &samples, &extra, vec![])
            .expect("lint_target");
        assert!(!rep.pass);
        let rules: BTreeSet<&str> = rep.violations.iter().map(|v| v.rule.as_str()).collect();
        for expected in [
            "lod0_triangles_exceeded",
            "lod_missing",
            "lod_impostor_missing",
            "lod_reduction_insufficient",
            "lod2_triangles_exceeded",
            "triangle_density_exceeded",
            "texture_max_edge_exceeded",
            "texture_mip_unaligned",
            "shadow_cast_deviation",
            "bone_count_exceeded",
            "prefab_mesh_not_shared",
            "world_visible_triangles_exceeded",
            "world_shadow_caster_triangles_exceeded",
            "world_draw_calls_exceeded",
        ] {
            assert!(rules.contains(expected), "missing rule `{expected}` in {rules:?}");
        }
        assert_eq!(rep.budget_summary.small_props_casting_shadows_assets, 1);
        assert_eq!(rep.budget_summary.small_props_casting_shadows_instances, 10);

        // Report mode (`strict=false`) keeps `ok=true` while `pass=false`; `strict=true` flips `ok=false`.
        let batch_report = BatchLintReport::build("T1", false, "default", b, 12.3, vec![rep.clone()]).unwrap();
        assert!(batch_report.ok);
        assert!(!batch_report.pass);
        let batch_strict = BatchLintReport::build("T1", true, "default", b, 12.3, vec![rep]).unwrap();
        assert!(!batch_strict.ok);
        assert!(!batch_strict.pass);
    }

    #[test]
    fn compliant_small_prop_with_far_cull_and_no_shadow_passes_cleanly() {
        let b = default_budget();
        let m = make_mesh(400, 0.25, Some((512, 512)), 0, false, Some(AssetCategory::SmallProp));
        let sample = AssetSample {
            asset_id: "prop:mug".into(),
            source_kind: "prop".into(),
            category: AssetCategory::SmallProp,
            category_source: "explicit",
            lods: vec![extract_lod_metrics(&m, 1.0)],
            switch_m: vec![20.0],
            has_far_cull: true,
            has_impostor: false,
            instance_count: 5,
            active_visible_triangles: 2_000,
            active_shadow_triangles: 0,
            unique_mesh_allocations: 1,
            prefab_id: Some("prefab.mug".into()),
            casts_shadow: false,
            shadow_lod: None,
        };
        let rep = lint_target(
            "clean-world",
            "world",
            "clean.world.json",
            "T1",
            b,
            &[sample],
            &WorldExtraMetrics::default(),
            vec![],
        )
        .unwrap();
        assert!(rep.pass, "unexpected violations: {:?}", rep.violations);
        assert_eq!(rep.error_count, 0);
        assert_eq!(rep.warning_count, 0);
    }

    #[test]
    fn lint_bundled_demo_projects_succeeds() {
        let root = crate::tools_root();
        let b = default_budget();
        for rel in ["examples/content/project.agf.json", "examples/archive-room/project.agf.json"] {
            let p = root.join(rel);
            let rep = lint_project(&p, "T1", b).expect("lint project");
            assert_eq!(rep.target_kind, "project");
            assert_eq!(rep.tier, "T1");
        }
    }
}
