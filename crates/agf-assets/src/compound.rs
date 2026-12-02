//! Fortified compounds (`rge-compound/0.1`): castles, monasteries and walled towns as data.
//!
//! A compound *spec* states the programme (wards, towers, buildings, outworks) and the
//! silhouette rules; [`plan`] reads the terrain through a ground sampler and produces a
//! deterministic *plan*: the chosen site, stepped terraces, curtain walls that follow the
//! contours, towers with varied heights and roofs, the gate and approach road, placed buildings,
//! outworks and a report of every silhouette rule with its measured value. The plan is the file
//! a world references (`compounds[].plan`); the building kits assemble it. Nothing here is
//! specific to a scene, and the planner never touches GPU or window state.
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{f64::consts::TAU, path::Path, sync::LazyLock};

pub const COMPOUND_SCHEMA: &str = "rge-compound/0.1";

static SCHEMA: LazyLock<jsonschema::Validator> = LazyLock::new(|| {
    let schema =
        serde_json::from_str(include_str!("../../../schemas/rge-compound-v0.1.schema.json")).unwrap();
    jsonschema::options().build(&schema).expect("bundled compound schema")
});

// ---------------------------------------------------------------------------------------------
// Spec (input)
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompoundKind {
    Castle,
    Monastery,
    WalledTown,
}

/// The programme of a compound. Stored inside every plan so a plan is self-describing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompoundSpec {
    pub id: String,
    pub kind: CompoundKind,
    pub seed: u64,
    pub site: SiteSpec,
    pub approach: ApproachSpec,
    /// Wards from the outermost inward; each is one terrace.
    pub wards: Vec<WardSpec>,
    pub towers: TowerSpec,
    #[serde(default)]
    pub buildings: Vec<BuildingProgram>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outworks: Option<OutworkSpec>,
    #[serde(default)]
    pub silhouette: SilhouetteRules,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiteSpec {
    /// Centre of the area searched for a crag or spur (world XZ metres).
    pub search_center_m: [f64; 2],
    pub search_radius_m: f64,
    /// Skip the search and use this centre.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fixed_center_m: Option<[f64; 2]>,
    /// Weight of prominence (height over the surrounding ring) against flatness of the top.
    #[serde(default = "d_prominence_weight")]
    pub prominence_weight: f64,
    /// Ridge axis (degrees, atan2(z, x)). Absent: the principal axis of the high ground.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ridge_deg: Option<f64>,
    /// Which side across the ridge is the cliff: +1 the left of the ridge direction, -1 the
    /// right. Absent: the steeper side.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cliff_side: Option<f64>,
    /// Terrain shaping the plan requests (a crag stamp centred on the site).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crag: Option<CragRequest>,
}

/// Crag stamp request: the planner places it on the site along the ridge, with the cliff on
/// the cliff side and the saddle on the approach end, then plans on the stamped ground.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CragRequest {
    pub half_length_m: f64,
    pub half_width_m: f64,
    pub lift_m: f64,
    /// Shift of the stamp centre toward the approach end of the ridge.
    #[serde(default)]
    pub shift_m: f64,
    #[serde(default = "d_cliff_band")]
    pub cliff_band_m: f64,
    #[serde(default = "d_slope_band")]
    pub slope_band_m: f64,
    #[serde(default)]
    pub saddle_depth_m: f64,
    #[serde(default = "d_saddle_width")]
    pub saddle_width_m: f64,
    #[serde(default)]
    pub outcrop_m: f64,
}
fn d_cliff_band() -> f64 {
    4.0
}
fn d_slope_band() -> f64 {
    20.0
}
fn d_saddle_width() -> f64 {
    8.0
}
fn d_prominence_weight() -> f64 {
    1.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApproachSpec {
    /// Where the approach road starts (world XZ metres). The outer gate faces it.
    pub from_m: [f64; 2],
    /// The inner gate is turned this many degrees (sign chosen by the seed) from the outer one,
    /// so the path inside the outer ward bends.
    #[serde(default = "d_inner_gate_turn")]
    pub inner_gate_turn_deg: f64,
    /// The outer gate (and the ridge's approach end, the palisade arc and the timber gate)
    /// faces this point instead of `from_m`; the road still starts at `from_m`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate_toward_m: Option<[f64; 2]>,
    /// Waypoints the road passes between `from_m` and the outer gate (a winding approach).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub via_m: Vec<[f64; 2]>,
}
fn d_inner_gate_turn() -> f64 {
    35.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WardSpec {
    pub id: String,
    /// Nominal radius of the curtain; the wall settles on the contour found near it.
    pub radius_m: f64,
    pub wall_height_m: f64,
    pub wall_thickness_m: f64,
    /// Parapet kept above the terrace inside the wall (wall-walk breastwork).
    #[serde(default = "d_parapet")]
    pub parapet_m: f64,
    /// Length along the ridge over width across it (the nominal outline is this ellipse).
    #[serde(default = "d_one")]
    pub elongation: f64,
    /// Ward centre moved this far along the ridge toward the approach end (lower wards
    /// stretch downslope toward the gate).
    #[serde(default)]
    pub shift_m: f64,
    /// Outline simplification tolerance: the curtain keeps every contour bend deeper than
    /// this (re-entrant angles included) instead of becoming a regular polygon.
    #[serde(default = "d_outline_tol")]
    pub outline_tolerance_m: f64,
}
fn d_one() -> f64 {
    1.0
}
fn d_outline_tol() -> f64 {
    1.0
}
fn d_parapet() -> f64 {
    1.8
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TowerSpec {
    /// Target wall length between towers, `[min, max]` metres.
    pub spacing_m: [f64; 2],
    pub radius_m: [f64; 2],
    /// Height above the wall top, `[min, max]` metres (small towers; secondaries get more).
    pub rise_m: [f64; 2],
    #[serde(default)]
    pub roofs: RoofWeights,
    /// Probability of a square (instead of round) tower.
    #[serde(default = "d_square")]
    pub square_fraction: f64,
}
fn d_square() -> f64 {
    0.3
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoofWeights {
    pub conical: f64,
    pub pyramidal: f64,
    pub crenellated: f64,
}
impl Default for RoofWeights {
    fn default() -> Self {
        Self { conical: 0.55, pyramidal: 0.2, crenellated: 0.25 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Keep,
    Hall,
    Chapel,
    Gatehouse,
    Service,
    Windmill,
    Dwelling,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Placement {
    /// The highest free spot of the ward.
    Highest,
    /// Long side parallel to a curtain segment, set back inside it.
    AlongWall,
    /// Anywhere free in the ward.
    Any,
    /// Against the cliff-side curtain (a keep or shell on the precipice), off the centre.
    CliffEdge,
    /// Long axis on the ridge axis.
    AlongRidge,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoofKind {
    Conical,
    Pyramidal,
    Crenellated,
    Gable,
    Hip,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildingProgram {
    pub id: String,
    pub role: Role,
    /// Ward id the building stands in (not used for the gatehouse, which sits on the gate).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ward: Option<String>,
    pub footprint_m: [f64; 2],
    /// Eave height above the terrace.
    pub height_m: f64,
    pub roof: RoofKind,
    #[serde(default = "d_pitch")]
    pub roof_pitch_deg: f64,
    #[serde(default = "d_place")]
    pub place: Placement,
    #[serde(default)]
    pub dormers: u32,
    /// Hero module (generated model) that replaces the kit assembly for this building, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub module: Option<String>,
    /// Secondary forms that break up the mass (keeps above all).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annexes: Option<AnnexSpec>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnnexSpec {
    /// Round stair turret on one corner, rising above the parapet with its own spire.
    #[serde(default)]
    pub stair_turret: bool,
    /// Corbelled corner turrets at parapet level (0-4).
    #[serde(default)]
    pub bartizans: u32,
    /// Lower entrance block on the approach side.
    #[serde(default)]
    pub forebuilding: bool,
}
fn d_pitch() -> f64 {
    55.0
}
fn d_place() -> Placement {
    Placement::Any
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutworkSpec {
    /// Timber palisade this far outside the outermost curtain.
    pub palisade_offset_m: f64,
    pub palisade_height_m: f64,
    /// Fraction of the ring the palisade covers, centred on the approach.
    #[serde(default = "d_arc")]
    pub palisade_arc: f64,
}
fn d_arc() -> f64 {
    0.45
}

/// Silhouette rules, all checked and reported by the planner.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct SilhouetteRules {
    /// The dominant mass rises at least this factor above the next tallest (height above the
    /// site base, i.e. the outermost terrace).
    pub dominant_min_ratio: f64,
    /// Number of secondary masses `[min, max]`.
    pub secondary_count: [u32; 2],
    /// Secondary band as a fraction of the dominant height; everything below is "small".
    pub secondary_band: [f64; 2],
    /// Consecutive towers on one curtain differ in top height by at least this much.
    pub adjacent_min_delta_m: f64,
    /// Each terrace stands at least this much above the next one out.
    pub terrace_min_step_m: f64,
    /// At least this many pitched-roof apexes on the skyline of every view.
    pub skyline_min_roofs: u32,
    /// Outer ward length along the ridge over its width (0 = not checked).
    pub aspect_min: f64,
    /// Outline asymmetry `1 - IoU(outline, mirror)` for both mirror axes (0 = not checked).
    pub asymmetry_min: f64,
    /// Keep distance from the inner ward centroid over its mean radius (0 = not checked).
    pub keep_offset_min: f64,
    /// Reflex (re-entrant) corners on the outer curtain.
    pub reentrant_min: u32,
    /// Views the skyline rule is checked from: world camera names, resolved to eye positions
    /// by `agf compound plan|check --world`. Empty: the approach direction.
    pub views: Vec<String>,
}
impl Default for SilhouetteRules {
    fn default() -> Self {
        Self {
            dominant_min_ratio: 1.2,
            secondary_count: [2, 3],
            secondary_band: [0.6, 0.85],
            adjacent_min_delta_m: 1.5,
            terrace_min_step_m: 2.5,
            skyline_min_roofs: 4,
            aspect_min: 0.0,
            asymmetry_min: 0.0,
            keep_offset_min: 0.0,
            reentrant_min: 0,
            views: Vec::new(),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Plan (output)
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompoundPlan {
    pub schema: String,
    pub spec: CompoundSpec,
    pub site: SitePlan,
    pub terraces: Vec<TerracePlan>,
    pub walls: Vec<WallPlan>,
    pub towers: Vec<TowerPlan>,
    pub buildings: Vec<BuildingPlan>,
    pub road: Vec<[f64; 3]>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub palisade: Vec<[f64; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timber_gate: Option<[f64; 3]>,
    /// Terrain stamps the plan requests (applied by the world builder; the plan was made on the
    /// ground with them).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub relief: Vec<agf_wb_ground::ReliefDesc>,
    pub report: RuleReport,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SitePlan {
    pub center_m: [f64; 2],
    pub crest_m: f64,
    /// Crest height over the mean of the ring at 1.5-2.5x the outer radius.
    pub prominence_m: f64,
    /// Direction from the centre toward the approach (degrees, atan2(z, x)).
    pub approach_deg: f64,
    pub candidates_scored: u32,
    /// Ridge axis (degrees) and the cliff side across it (+1 left of the ridge direction).
    pub ridge_deg: f64,
    pub cliff_side: f64,
    /// Views the skyline was checked from: `(name, eye [x, z])`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub views: Vec<ViewPoint>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ViewPoint {
    pub name: String,
    pub eye_m: [f64; 2],
    /// Eye height (world Y).
    #[serde(default)]
    pub eye_y_m: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerracePlan {
    pub ward: String,
    /// Graded ground level inside the ward.
    pub level_m: f64,
    /// The contour the curtain follows (wall base height on the outside).
    pub contour_m: f64,
    pub polygon_m: Vec<[f64; 2]>,
    /// Largest cut / fill against the natural ground inside the polygon.
    pub max_cut_m: f64,
    pub max_fill_m: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WallPlan {
    pub id: String,
    pub ward: String,
    pub from_tower: String,
    pub to_tower: String,
    pub thickness_m: f64,
    /// Samples along the wall: `[x, base_y, z]`, base on the natural ground.
    pub points: Vec<[f64; 3]>,
    /// Wall-walk top per sample, stepped in whole `step_m` increments with the terrain.
    pub top_m: Vec<f64>,
    pub step_m: f64,
    /// The gate opening on this segment, as a fraction along it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate_at: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TowerShape {
    Round,
    Square,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    Dominant,
    Secondary,
    Small,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TowerPlan {
    pub id: String,
    pub ward: String,
    pub at_m: [f64; 2],
    /// Natural ground at the tower foot.
    pub base_m: f64,
    pub shape: TowerShape,
    pub radius_m: f64,
    /// Top of the masonry (parapet or eave).
    pub wall_top_m: f64,
    pub roof: RoofKind,
    pub roof_height_m: f64,
    /// Highest point (roof apex or merlon tops).
    pub top_m: f64,
    pub corner: bool,
    pub tier: Tier,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildingPlan {
    pub id: String,
    pub role: Role,
    pub ward: String,
    pub at_m: [f64; 2],
    /// Yaw of the long (footprint x) axis, degrees, atan2(z, x).
    pub yaw_deg: f64,
    pub footprint_m: [f64; 2],
    pub base_m: f64,
    pub eave_m: f64,
    pub roof: RoofKind,
    pub roof_pitch_deg: f64,
    pub top_m: f64,
    #[serde(default)]
    pub dormers: u32,
    pub tier: Tier,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub module: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub annexes: Vec<AnnexPlan>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnexKind {
    StairTurret,
    Bartizan,
    Forebuilding,
}

/// A secondary form attached to a building (round turrets use `radius_m`, blocks `footprint_m`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnnexPlan {
    pub kind: AnnexKind,
    pub at_m: [f64; 2],
    pub yaw_deg: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub footprint_m: Option<[f64; 2]>,
    /// Bottom of the form (bartizans are corbelled out high on the wall).
    pub base_m: f64,
    pub wall_top_m: f64,
    pub roof: RoofKind,
    pub top_m: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuleResult {
    pub rule: String,
    pub pass: bool,
    pub value: f64,
    pub limit: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuleReport {
    pub pass: bool,
    pub rules: Vec<RuleResult>,
    /// Programme entries that found no room (never dropped silently).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unplaced: Vec<String>,
    /// Largest |wall base - natural ground| over all wall samples (metres).
    pub wall_ground_error_m: f64,
}

// ---------------------------------------------------------------------------------------------
// Loading
// ---------------------------------------------------------------------------------------------

/// A compound document: either a bare spec (`{"schema", "spec"}`) or a full plan.
pub fn load_spec(path: impl AsRef<Path>) -> Result<CompoundSpec> {
    let path = path.as_ref();
    let v = read_validated(path)?;
    let spec: CompoundSpec = serde_json::from_value(v["spec"].clone()).context("decode compound spec")?;
    validate_spec(&spec).with_context(|| format!("compound {}", path.display()))?;
    Ok(spec)
}

pub fn load_plan(path: impl AsRef<Path>) -> Result<CompoundPlan> {
    let path = path.as_ref();
    let v = read_validated(path)?;
    ensure!(v.get("site").is_some(), "{} is a compound spec, not a plan (run `agf compound plan`)", path.display());
    let plan: CompoundPlan = serde_json::from_value(v).context("decode compound plan")?;
    validate_spec(&plan.spec)?;
    Ok(plan)
}

fn read_validated(path: &Path) -> Result<Value> {
    let bytes = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
    let v: Value = serde_json::from_slice(&bytes).with_context(|| format!("{} is not JSON", path.display()))?;
    validate_value(&v).with_context(|| format!("compound {}", path.display()))?;
    Ok(v)
}

pub fn validate_value(v: &Value) -> Result<()> {
    let errors: Vec<String> =
        SCHEMA.iter_errors(v).take(5).map(|e| format!("{} (at {})", e, e.instance_path())).collect();
    if !errors.is_empty() {
        bail!("compound schema mismatch: {}", errors.join("; "));
    }
    ensure!(v["schema"] == COMPOUND_SCHEMA, "unsupported compound schema {}", v["schema"]);
    Ok(())
}

pub fn validate_spec(s: &CompoundSpec) -> Result<()> {
    ensure!(!s.wards.is_empty(), "compound `{}` needs at least one ward", s.id);
    for w in s.wards.windows(2) {
        ensure!(
            w[1].radius_m < w[0].radius_m,
            "wards run outermost first: `{}` ({} m) must be smaller than `{}` ({} m)",
            w[1].id,
            w[1].radius_m,
            w[0].id,
            w[0].radius_m
        );
    }
    let t = &s.towers;
    for (n, r) in [("spacing_m", t.spacing_m), ("radius_m", t.radius_m), ("rise_m", t.rise_m)] {
        ensure!(r[0] <= r[1] && r[0] >= 0.0, "towers.{n} must be a non-negative [min, max]");
    }
    let r = &s.silhouette;
    ensure!(r.secondary_count[0] <= r.secondary_count[1], "silhouette.secondary_count is inverted");
    ensure!(r.secondary_band[0] < r.secondary_band[1], "silhouette.secondary_band is inverted");
    let mut ids = std::collections::HashSet::new();
    for b in &s.buildings {
        ensure!(ids.insert(b.id.as_str()), "duplicate building id `{}`", b.id);
        if b.role != Role::Gatehouse {
            let ward = b.ward.as_deref().with_context(|| format!("building `{}` needs a ward", b.id))?;
            ensure!(s.wards.iter().any(|w| w.id == ward), "building `{}` names unknown ward `{ward}`", b.id);
        }
    }
    ensure!(
        s.buildings.iter().filter(|b| b.role == Role::Keep).count() <= 1,
        "at most one keep (the dominant mass)"
    );
    Ok(())
}

/// The document written by `agf compound plan` (pretty JSON, stable field order).
pub fn plan_json(plan: &CompoundPlan) -> Result<String> {
    Ok(serde_json::to_string_pretty(plan)?)
}

// ---------------------------------------------------------------------------------------------
// Planner
// ---------------------------------------------------------------------------------------------

/// Deterministic generator (splitmix64).
#[derive(Clone)]
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut x = self.0;
        x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        x ^ (x >> 31)
    }
    fn f(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn range(&mut self, r: [f64; 2]) -> f64 {
        r[0] + (r[1] - r[0]) * self.f()
    }
}

const RING_SAMPLES: usize = 96;

/// Plan a compound on the natural ground `base_ground(x, z)` (metres). The plan's own crag
/// request is stamped onto that ground first and everything is planned on the result. `views`
/// are the eye positions the skyline rule is checked from (empty: the approach direction).
pub fn plan(spec: &CompoundSpec, base_ground: &dyn Fn(f64, f64) -> f64, views: &[ViewPoint]) -> Result<CompoundPlan> {
    validate_spec(spec)?;
    let mut rng = Rng(spec.seed ^ 0xC0_4D_0F_0A_57);
    let outer_r = spec.wards[0].radius_m;

    // 1. Site: the most prominent, flattest-topped point of the search disc; ridge axis pointed
    //    at the approach end; the cliff on the steeper side.
    let (center, _, prominence, scored) = pick_site(spec, base_ground);
    let approach = spec.approach.gate_toward_m.unwrap_or(spec.approach.from_m);
    let approach_deg = (approach[1] - center[1]).atan2(approach[0] - center[0]).to_degrees();
    let mut ridge = spec.site.ridge_deg.map(f64::to_radians).unwrap_or_else(|| ridge_axis(center, outer_r, base_ground));
    if (approach[0] - center[0]) * ridge.cos() + (approach[1] - center[1]) * ridge.sin() < 0.0 {
        ridge += std::f64::consts::PI;
    }
    let rdir = [ridge.cos(), ridge.sin()];
    let left = [-ridge.sin(), ridge.cos()];
    let cliff_side = spec.site.cliff_side.unwrap_or_else(|| {
        let drop = |s: f64| {
            let p = [center[0] + left[0] * s * outer_r, center[1] + left[1] * s * outer_r];
            base_ground(center[0], center[1]) - base_ground(p[0], p[1])
        };
        if drop(1.0) >= drop(-1.0) { 1.0 } else { -1.0 }
    });

    // 2. Terrain the plan requests: a crag along the ridge, cliff on the cliff side, saddle on
    //    the approach end. The rest of the plan stands on the stamped ground.
    let relief: Vec<agf_wb_ground::ReliefDesc> = spec
        .site
        .crag
        .iter()
        .map(|c| agf_wb_ground::ReliefDesc {
            id: format!("{}-crag", spec.id),
            center_m: [round2(center[0] + rdir[0] * c.shift_m), round2(center[1] + rdir[1] * c.shift_m)],
            radii_m: [c.half_length_m, c.half_width_m],
            lift_m: c.lift_m,
            edge: [0.5, 1.0],
            above_m: [-1.0e9, -1.0e9 + 1.0],
            ramp: None,
            plateau: None,
            crag: Some(agf_wb_ground::CragDesc {
                ridge_deg: round2(ridge.to_degrees()),
                cliff_side,
                cliff_band_m: c.cliff_band_m,
                slope_band_m: c.slope_band_m,
                flank_cliff_band_m: None,
                front_cliff_band_m: None,
                plan_irregularity: 0.0,
                crag_roughness_m: 0.0,
                ridge_tilt: 0.0,
                crown: 0.12,
                saddle: (c.saddle_depth_m > 0.0).then_some(agf_wb_ground::SaddleDesc {
                    along: 1.0,
                    depth_m: c.saddle_depth_m,
                    width_m: c.saddle_width_m,
                }),
                outcrop_m: c.outcrop_m,
                seed: spec.seed,
            }),
        })
        .collect();
    let stamped = |x: f64, z: f64| {
        let b = base_ground(x, z);
        agf_wb_ground::apply_relief(&relief, x, z, b)
    };
    let ground: &dyn Fn(f64, f64) -> f64 = &stamped;
    let crest = ground(center[0], center[1]);

    // 3. Ward curtains: an ellipse along the ridge settles on the contour; the outline keeps
    //    the contour's bends (re-entrant angles included); towers at the bends and at intervals.
    let mut rings: Vec<Vec<[f64; 2]>> = Vec::new();
    let mut ward_centers: Vec<[f64; 2]> = Vec::new();
    let mut contours = Vec::new();
    for (wi, w) in spec.wards.iter().enumerate() {
        let wc = [center[0] + rdir[0] * w.shift_m, center[1] + rdir[1] * w.shift_m];
        let (ra, rb) = (w.radius_m * w.elongation.max(0.2).sqrt(), w.radius_m / w.elongation.max(0.2).sqrt());
        let nominal = |a: f64| {
            let (ca, sa) = ((a - ridge).cos(), (a - ridge).sin());
            1.0 / ((ca / ra).powi(2) + (sa / rb).powi(2)).sqrt()
        };
        let ellipse: Vec<[f64; 2]> = (0..RING_SAMPLES)
            .map(|k| {
                let a = TAU * k as f64 / RING_SAMPLES as f64;
                [wc[0] + nominal(a) * a.cos(), wc[1] + nominal(a) * a.sin()]
            })
            .collect();
        // A low percentile, so on a flat top the curtain still goes out to the rim.
        let contour = percentile(&ellipse.iter().map(|p| ground(p[0], p[1])).collect::<Vec<_>>(), 0.2) - 0.3;
        let mut radii = contour_radii(wc, &nominal, contour, ground);
        if let Some(outer) = rings.last() {
            // Keep a clear gap to the ward outside this one.
            let gap = (spec.wards[wi - 1].radius_m - w.radius_m) * 0.35;
            for (k, r) in radii.iter_mut().enumerate() {
                let a = TAU * k as f64 / RING_SAMPLES as f64;
                let far = [wc[0] + a.cos() * outer_r * 6.0, wc[1] + a.sin() * outer_r * 6.0];
                if let Some(h) = ray_hit(outer, wc, far) {
                    *r = r.min(dist(wc, h.2) - gap).max(nominal(a) * 0.35);
                }
            }
        }
        let ring: Vec<[f64; 2]> = (0..RING_SAMPLES)
            .map(|k| {
                let a = TAU * k as f64 / RING_SAMPLES as f64;
                [wc[0] + radii[k] * a.cos(), wc[1] + radii[k] * a.sin()]
            })
            .collect();
        rings.push(ring);
        ward_centers.push(wc);
        contours.push(contour);
    }
    let mut polygons: Vec<Vec<[f64; 2]>> = Vec::new();
    for (wi, ring) in rings.iter().enumerate() {
        let keep_idx = outline_vertices(ring, spec.wards[wi].outline_tolerance_m, spec.towers.spacing_m, &mut rng);
        polygons.push(keep_idx.iter().map(|&i| ring[i]).collect());
    }
    let _ = &ward_centers;

    // 4. Terraces: graded levels, strictly stepped inward.
    let mut terraces: Vec<TerracePlan> = Vec::new();
    for (wi, w) in spec.wards.iter().enumerate() {
        let poly = &polygons[wi];
        let inner = polygons.get(wi + 1);
        let mut samples = Vec::new();
        grid_in(poly, 1.5, |p| {
            if inner.is_none_or(|q| !inside(q, p)) {
                samples.push(ground(p[0], p[1]));
            }
        });
        if samples.is_empty() {
            samples.push(contours[wi]);
        }
        let mut level = percentile(&samples, 0.55).max(contours[wi]);
        if let Some(prev) = terraces.last() {
            level = level.max(prev.level_m + spec.silhouette.terrace_min_step_m);
        }
        terraces.push(TerracePlan {
            ward: w.id.clone(),
            level_m: round2(level),
            contour_m: round2(contours[wi]),
            polygon_m: poly.iter().map(|p| [round2(p[0]), round2(p[1])]).collect(),
            max_cut_m: 0.0,
            max_fill_m: 0.0,
        });
    }
    for (wi, t) in terraces.iter_mut().enumerate() {
        let (mut cut, mut fill) = (0.0f64, 0.0f64);
        let inner = polygons.get(wi + 1);
        grid_in(&polygons[wi], 1.5, |p| {
            if inner.is_none_or(|q| !inside(q, p)) {
                let d = ground(p[0], p[1]) - t.level_m;
                cut = cut.max(d);
                fill = fill.max(-d);
            }
        });
        t.max_cut_m = round2(cut);
        t.max_fill_m = round2(fill);
    }

    // 5. Gates: outer gate faces the approach; each inner gate is turned.
    let turn = spec.approach.inner_gate_turn_deg.to_radians() * if rng.f() < 0.5 { -1.0 } else { 1.0 };
    let mut gate_dirs = Vec::new();
    let mut gates: Vec<(usize, f64, [f64; 2])> = Vec::new(); // (segment index, fraction, point)
    for (wi, poly) in polygons.iter().enumerate() {
        let dir = approach_deg.to_radians() + turn * wi as f64;
        gate_dirs.push(dir);
        let wc = ward_centers[wi];
        let far = [wc[0] + dir.cos() * outer_r * 6.0, wc[1] + dir.sin() * outer_r * 6.0];
        let (seg, t, p) = ray_hit(poly, wc, far).unwrap_or((0, 0.5, poly[0]));
        // Keep the gate off the towers at the segment ends.
        let t = t.clamp(0.3, 0.7);
        let a = poly[seg];
        let b = poly[(seg + 1) % poly.len()];
        let _ = p;
        gates.push((seg, t, lerp2(a, b, t)));
    }

    // 6. Towers with varied heights and roofs.
    let mut towers: Vec<TowerPlan> = Vec::new();
    for (wi, poly) in polygons.iter().enumerate() {
        let w = &spec.wards[wi];
        let level = terraces[wi].level_m;
        let n = poly.len();
        for (i, p) in poly.iter().enumerate() {
            let prev = poly[(i + n - 1) % n];
            let next = poly[(i + 1) % n];
            let turn_deg = turning_deg(prev, *p, next);
            let corner = turn_deg > 25.0;
            let shape = if rng.f() < spec.towers.square_fraction { TowerShape::Square } else { TowerShape::Round };
            let radius = rng.range(spec.towers.radius_m) * if corner { 1.1 } else { 0.9 };
            let base = ground(p[0], p[1]);
            let wall_top = (base + w.wall_height_m).max(ground(p[0], p[1]).min(level) + w.parapet_m);
            let rise = rng.range(spec.towers.rise_m) * if corner { 1.15 } else { 0.85 };
            let roof = pick_roof(&spec.towers.roofs, &mut rng);
            let mut t = TowerPlan {
                id: format!("{}-t{}", w.id, i),
                ward: w.id.clone(),
                at_m: [round2(p[0]), round2(p[1])],
                base_m: round2(base),
                shape,
                radius_m: round2(radius),
                wall_top_m: wall_top + rise,
                roof,
                roof_height_m: 0.0,
                top_m: 0.0,
                corner,
                tier: Tier::Small,
            };
            set_roof(&mut t, &mut rng);
            towers.push(t);
        }
    }

    // 7. Buildings.
    let mut buildings: Vec<BuildingPlan> = Vec::new();
    let mut unplaced = Vec::new();
    let mut occupied: Vec<Obb> = towers.iter().map(|t| Obb::square(t.at_m, t.radius_m + 0.2)).collect();
    // Gatehouse(s) sit on the gates; their rectangles are not checked against the ward fill.
    for b in spec.buildings.iter().filter(|b| b.role == Role::Gatehouse) {
        let (seg, _, at) = gates[0];
        let poly = &polygons[0];
        let a = poly[seg];
        let c = poly[(seg + 1) % poly.len()];
        let yaw = (c[1] - a[1]).atan2(c[0] - a[0]);
        let base = ground(at[0], at[1]).min(terraces[0].level_m);
        let mut bp = building_plan(b, &spec.wards[0].id, at, yaw, base);
        bp.base_m = round2(base);
        occupied.push(Obb::new(at, yaw, [b.footprint_m[0] * 0.5, b.footprint_m[1] * 0.5]));
        buildings.push(bp);
    }
    let mut order: Vec<&BuildingProgram> = spec.buildings.iter().filter(|b| b.role != Role::Gatehouse).collect();
    // Keep first (it takes the summit), then the big ones.
    order.sort_by(|a, b| {
        (b.role == Role::Keep)
            .cmp(&(a.role == Role::Keep))
            .then((b.footprint_m[0] * b.footprint_m[1]).total_cmp(&(a.footprint_m[0] * a.footprint_m[1])))
    });
    for b in order {
        let wi = spec.wards.iter().position(|w| Some(w.id.as_str()) == b.ward.as_deref()).unwrap_or(0);
        let poly = &polygons[wi];
        let inner = polygons.get(wi + 1);
        let half = [b.footprint_m[0] * 0.5, b.footprint_m[1] * 0.5];
        let margin = if b.place == Placement::Highest { spec.wards[wi].wall_thickness_m + 1.0 } else { spec.wards[wi].wall_thickness_m * 0.5 + 0.3 };
        // Keep the road between the gates clear.
        let road_lane: Vec<Obb> = road_lanes(&gates, &ward_centers);
        let tight = spec.wards[wi].wall_thickness_m * 0.5 + 0.3;
        let fits_m = |o: &Obb, occ: &[Obb], margin: f64| {
            o.corners().iter().all(|c| inside(poly, *c) && edge_distance(poly, *c) >= margin)
                && inner.is_none_or(|q| o.corners().iter().all(|c| !inside(q, *c) && edge_distance(q, *c) >= 2.5))
                && !occ.iter().any(|x| x.overlaps(o))
                && !road_lane.iter().any(|x| x.overlaps(o))
        };
        let fits = |o: &Obb, occ: &[Obb]| fits_m(o, occ, margin);
        let mut best: Option<(f64, Obb)> = None;
        match b.place {
            Placement::Highest => {
                // Free-standing first; if the ward is too tight, let it abut the curtain.
                for m in [margin, tight] {
                    if best.is_some() {
                        break;
                    }
                grid_in(poly, 1.0, |p| {
                    for k in 0..6 {
                        let yaw = gate_dirs[wi] + k as f64 * TAU / 24.0;
                        let o = Obb::new(p, yaw, half);
                        if fits_m(&o, &occupied, m) {
                            let h = ground(p[0], p[1]);
                            // Prefer the summit, then a spot far from the gate.
                            let score = h + 0.02 * dist(p, gates[wi].2);
                            if best.as_ref().is_none_or(|(s, _)| score > *s) {
                                best = Some((score, o));
                            }
                        }
                    }
                });
                }
            }
            Placement::AlongWall | Placement::Any => {
                let n = poly.len();
                let mut tries: Vec<(f64, Obb)> = Vec::new();
                for i in 0..n {
                    let a = poly[i];
                    let c = poly[(i + 1) % n];
                    let len = dist(a, c);
                    let yaw = (c[1] - a[1]).atan2(c[0] - a[0]);
                    // Inward normal (polygon is counter-clockwise in x/z angle order).
                    let inward = [-(c[1] - a[1]) / len, (c[0] - a[0]) / len];
                    let inward = if inside(poly, [lerp2(a, c, 0.5)[0] + inward[0] * 2.0, lerp2(a, c, 0.5)[1] + inward[1] * 2.0]) {
                        inward
                    } else {
                        [-inward[0], -inward[1]]
                    };
                    for k in 0..17 {
                        let t = 0.1 + 0.05 * k as f64;
                        let along = lerp2(a, c, t);
                        let set = margin + half[1] + 0.2;
                        let p = [along[0] + inward[0] * set, along[1] + inward[1] * set];
                        let o = Obb::new(p, yaw, half);
                        if fits(&o, &occupied) {
                            let gate_d = dist(p, gates[wi].2);
                            let score = gate_d + rng.f() * 4.0 + if b.place == Placement::AlongWall { 0.0 } else { -gate_d * 0.5 };
                            tries.push((score, o));
                        }
                    }
                }
                if b.place == Placement::Any || tries.is_empty() {
                    // Free placement (also the fallback when no curtain has room).
                    grid_in(poly, 1.0, |p| {
                        for k in 0..4 {
                            let o = Obb::new(p, gate_dirs[wi] + k as f64 * TAU / 8.0, half);
                            if fits_m(&o, &occupied, tight) {
                                tries.push((rng.f() * 10.0 - 100.0, o));
                            }
                        }
                    });
                }
                best = tries.into_iter().max_by(|a, b| a.0.total_cmp(&b.0));
            }
            Placement::CliffEdge | Placement::AlongRidge => {
                let cliff_dir = [left[0] * cliff_side, left[1] * cliff_side];
                let wc = ward_centers[wi];
                let keep_at = buildings.iter().find(|x| x.role == Role::Keep).map(|k| k.at_m);
                for m in [margin, tight] {
                    if best.is_some() {
                        break;
                    }
                    grid_in(poly, 1.0, |p| {
                        // Along the ridge, bending up to 30 deg where the ward is too narrow.
                        let yaws: &[f64] = if b.place == Placement::AlongRidge { &[0.0, 0.26, -0.26, 0.52, -0.52] } else { &[0.0, TAU / 4.0, TAU / 8.0] };
                        for dy in yaws {
                            let o = Obb::new(p, ridge + dy, half);
                            if !fits_m(&o, &occupied, m) {
                                continue;
                            }
                            let d = [p[0] - wc[0], p[1] - wc[1]];
                            let score = if b.place == Placement::CliffEdge {
                                // Off-centre against the precipice, a little toward the high end.
                                (d[0] * cliff_dir[0] + d[1] * cliff_dir[1]) + 0.25 * ground(p[0], p[1])
                            } else {
                                // On the ridge axis, away from the keep.
                                -(d[0] * left[0] + d[1] * left[1]).abs() + keep_at.map_or(0.0, |k| 0.3 * dist(p, k)) - 20.0 * dy.abs()
                            };
                            if best.as_ref().is_none_or(|(s, _)| score > *s) {
                                best = Some((score, o));
                            }
                        }
                    });
                }
            }
        }
        match best {
            Some((_, o)) => {
                let base = terraces[wi].level_m;
                buildings.push(building_plan(b, &spec.wards[wi].id, o.c, o.yaw, base));
                occupied.push(o);
            }
            None => unplaced.push(b.id.clone()),
        }
    }
    // Buildings stand on the natural ground, foundations sunk to the lowest corner (the base
    // skirt covers the rim); terraces only set the courtyard level.
    for bp in buildings.iter_mut().filter(|b| b.role != Role::Gatehouse) {
        let yaw = bp.yaw_deg.to_radians();
        let (hx, hy) = (bp.footprint_m[0] * 0.5, bp.footprint_m[1] * 0.5);
        let low = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0), (0.0, 0.0)]
            .iter()
            .map(|(sx, sy)| {
                let p = [bp.at_m[0] + yaw.cos() * hx * sx - yaw.sin() * hy * sy, bp.at_m[1] + yaw.sin() * hx * sx + yaw.cos() * hy * sy];
                ground(p[0], p[1])
            })
            .fold(f64::INFINITY, f64::min);
        let d = low - bp.base_m;
        bp.base_m = round2(bp.base_m + d);
        bp.eave_m = round2(bp.eave_m + d);
        bp.top_m = round2(bp.top_m + d);
    }

    // 8. Silhouette hierarchy: assign tiers, then enforce the rules on heights.
    let small_cap = enforce_hierarchy(spec, &terraces, &mut towers, &mut buildings, &mut rng);
    enforce_adjacent(spec, &polygons, &mut towers, small_cap);
    // Secondary forms on the finished masses (the keep's turret, bartizans, forebuilding).
    let inner_gate = gates.last().map_or(center, |g| g.2);
    for (bi, b) in spec.buildings.iter().enumerate() {
        let _ = bi;
        if let (Some(a), Some(bp)) = (&b.annexes, buildings.iter_mut().find(|x| x.id == b.id)) {
            bp.annexes = annexes(a, bp, inner_gate, [left[0] * cliff_side, left[1] * cliff_side]);
        }
    }

    // 9. Walls between towers, stepped wall-walk, gate fraction.
    let mut walls = Vec::new();
    for (wi, poly) in polygons.iter().enumerate() {
        let w = &spec.wards[wi];
        let level = terraces[wi].level_m;
        let n = poly.len();
        for i in 0..n {
            let a = poly[i];
            let c = poly[(i + 1) % n];
            let len = dist(a, c);
            let samples = ((len / 2.0).ceil() as usize).max(2);
            let step = 1.0;
            let mut points = Vec::with_capacity(samples + 1);
            let mut tops = Vec::with_capacity(samples + 1);
            for k in 0..=samples {
                let p = lerp2(a, c, k as f64 / samples as f64);
                let p = [round2(p[0]), round2(p[1])];
                let base = ground(p[0], p[1]);
                // The wall-walk keeps its parapet over the ground just inside (it steps with the
                // slope instead of holding one terrace level along a sloping ward).
                let wc = ward_centers[wi];
                let back = dist(p, wc).max(1e-6);
                let inset = w.wall_thickness_m + 1.5;
                let pin = [p[0] + (wc[0] - p[0]) / back * inset, p[1] + (wc[1] - p[1]) / back * inset];
                let top = (base + w.wall_height_m).max(ground(pin[0], pin[1]).min(level) + w.parapet_m);
                points.push([round2(p[0]), round3(base), round2(p[1])]);
                tops.push((top / step).ceil() * step);
            }
            let gate_at = (gates[wi].0 == i).then_some(round2(gates[wi].1));
            walls.push(WallPlan {
                id: format!("{}-w{}", w.id, i),
                ward: w.id.clone(),
                from_tower: format!("{}-t{}", w.id, i),
                to_tower: format!("{}-t{}", w.id, (i + 1) % n),
                thickness_m: w.wall_thickness_m,
                points,
                top_m: tops,
                step_m: step,
                gate_at,
            });
        }
    }

    // 10. Road: approach -> outer gate -> each inner gate -> keep door.
    let mut stops = vec![spec.approach.from_m];
    stops.extend(spec.approach.via_m.iter().copied());
    for (wi, g) in gates.iter().enumerate() {
        let out = [g.2[0] - (g.2[0] - center[0]) * 0.0, g.2[1]];
        let dir = gate_dirs[wi];
        stops.push([out[0] + dir.cos() * 6.0, out[1] + dir.sin() * 6.0]);
        stops.push(g.2);
        stops.push([g.2[0] - dir.cos() * 5.0, g.2[1] - dir.sin() * 5.0]);
    }
    if let Some(k) = buildings.iter().find(|b| b.role == Role::Keep) {
        stops.push(k.at_m);
    }
    let obstacles: Vec<Obb> = buildings
        .iter()
        .filter(|b| b.role != Role::Gatehouse && b.role != Role::Keep)
        .map(|b| Obb::new(b.at_m, b.yaw_deg.to_radians(), [b.footprint_m[0] * 0.5, b.footprint_m[1] * 0.5]))
        .collect();
    let stops = route_around(&stops, &obstacles, &polygons[0]);
    // The road lies on the ground (the wards slope; terraces only set courtyard levels).
    let level_at = |p: [f64; 2]| -> f64 { ground(p[0], p[1]) };
    let mut road = Vec::new();
    for s in stops.windows(2) {
        let n = ((dist(s[0], s[1]) / 3.0).ceil() as usize).max(1);
        for k in 0..n {
            let p = lerp2(s[0], s[1], k as f64 / n as f64);
            road.push([round2(p[0]), round2(level_at(p)), round2(p[1])]);
        }
    }
    if let Some(last) = stops.last() {
        road.push([round2(last[0]), round2(level_at(*last)), round2(last[1])]);
    }

    // 11. Outworks: palisade arc outside the outer curtain, timber gate on the road.
    let (mut palisade, mut timber_gate) = (Vec::new(), None);
    if let Some(o) = &spec.outworks {
        let arc = o.palisade_arc.clamp(0.05, 1.0);
        let n = (RING_SAMPLES as f64 * arc).round() as i64;
        let a0 = approach_deg.to_radians();
        for k in -n / 2..=n / 2 {
            let a = a0 + TAU * k as f64 / RING_SAMPLES as f64;
            let dir = [a.cos(), a.sin()];
            // Distance from centre to the outer polygon along `a`, plus the offset.
            let far = [center[0] + dir[0] * outer_r * 4.0, center[1] + dir[1] * outer_r * 4.0];
            let r = ray_hit(&polygons[0], center, far).map(|h| dist(center, h.2)).unwrap_or(outer_r) + o.palisade_offset_m;
            let p = [center[0] + dir[0] * r, center[1] + dir[1] * r];
            palisade.push([round2(p[0]), round2(ground(p[0], p[1])), round2(p[1])]);
        }
        let r = dist(center, gates[0].2) + o.palisade_offset_m;
        let p = [center[0] + a0.cos() * r, center[1] + a0.sin() * r];
        timber_gate = Some([round2(p[0]), round2(ground(p[0], p[1])), round2(p[1])]);
    }

    for t in towers.iter_mut() {
        t.wall_top_m = round2(t.wall_top_m);
        t.roof_height_m = round2(t.roof_height_m);
        t.top_m = round2(t.top_m);
    }
    let mut plan = CompoundPlan {
        schema: COMPOUND_SCHEMA.into(),
        spec: spec.clone(),
        site: SitePlan {
            center_m: [round2(center[0]), round2(center[1])],
            crest_m: round2(crest),
            prominence_m: round2(prominence),
            approach_deg: round2(approach_deg),
            candidates_scored: scored,
            ridge_deg: round2(ridge.to_degrees()),
            cliff_side,
            views: views.to_vec(),
        },
        terraces,
        walls,
        towers,
        buildings,
        road,
        palisade,
        timber_gate,
        relief: relief.clone(),
        report: RuleReport { pass: true, rules: Vec::new(), unplaced, wall_ground_error_m: 0.0 },
    };
    plan.report = check_rules(&plan, base_ground);
    Ok(plan)
}

fn building_plan(b: &BuildingProgram, ward: &str, at: [f64; 2], yaw: f64, base: f64) -> BuildingPlan {
    let eave = base + b.height_m;
    let span = b.footprint_m[1].min(b.footprint_m[0]);
    let roof_h = match b.roof {
        RoofKind::Gable | RoofKind::Hip | RoofKind::Pyramidal => 0.5 * span * b.roof_pitch_deg.to_radians().tan(),
        RoofKind::Conical => 0.5 * span * b.roof_pitch_deg.to_radians().tan(),
        RoofKind::Crenellated => 1.1,
    };
    BuildingPlan {
        id: b.id.clone(),
        role: b.role,
        ward: ward.into(),
        at_m: [round2(at[0]), round2(at[1])],
        yaw_deg: round2(yaw.to_degrees()),
        footprint_m: b.footprint_m,
        base_m: round2(base),
        eave_m: round2(eave),
        roof: b.roof,
        roof_pitch_deg: b.roof_pitch_deg,
        top_m: round2(eave + roof_h),
        dormers: b.dormers,
        tier: Tier::Small,
        module: b.module.clone(),
        annexes: Vec::new(),
    }
}

/// Secondary forms of a building from its annex spec. `toward` is where the entrance faces
/// (the inner gate), `cliff_dir` points over the precipice.
fn annexes(a: &AnnexSpec, b: &BuildingPlan, toward: [f64; 2], cliff_dir: [f64; 2]) -> Vec<AnnexPlan> {
    let yaw = b.yaw_deg.to_radians();
    let (ax, ay) = ([yaw.cos(), yaw.sin()], [-yaw.sin(), yaw.cos()]);
    let (hx, hy) = (b.footprint_m[0] * 0.5, b.footprint_m[1] * 0.5);
    let world = |lx: f64, ly: f64| [b.at_m[0] + ax[0] * lx + ay[0] * ly, b.at_m[1] + ax[1] * lx + ay[1] * ly];
    let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
    // Corners ordered courtyard-first (away from the cliff).
    let mut order: Vec<(f64, f64)> = corners.to_vec();
    let away = |c: &(f64, f64)| {
        let p = world(c.0 * hx, c.1 * hy);
        -((p[0] - b.at_m[0]) * cliff_dir[0] + (p[1] - b.at_m[1]) * cliff_dir[1])
    };
    order.sort_by(|p, q| away(q).total_cmp(&away(p)));
    let mut out = Vec::new();
    let min_side = b.footprint_m[0].min(b.footprint_m[1]);
    let mut used = 0;
    if a.stair_turret {
        let (cx, cy) = order[0];
        let r = (min_side * 0.16).clamp(1.2, 2.2);
        let at = world(cx * (hx + r * 0.35), cy * (hy + r * 0.35));
        let wall_top = b.eave_m + 3.5;
        let roof_h = r * 2.6;
        out.push(AnnexPlan { kind: AnnexKind::StairTurret, at_m: [round2(at[0]), round2(at[1])], yaw_deg: b.yaw_deg, radius_m: Some(round2(r)), footprint_m: None, base_m: b.base_m, wall_top_m: round2(wall_top), roof: RoofKind::Conical, top_m: round2(wall_top + roof_h) });
        used = 1;
    }
    for &(cx, cy) in order.iter().skip(used).take(a.bartizans.min(4) as usize) {
        let r = (min_side * 0.09).clamp(0.8, 1.3);
        let at = world(cx * (hx + r * 0.2), cy * (hy + r * 0.2));
        let wall_top = b.eave_m + 1.2;
        out.push(AnnexPlan { kind: AnnexKind::Bartizan, at_m: [round2(at[0]), round2(at[1])], yaw_deg: b.yaw_deg, radius_m: Some(round2(r)), footprint_m: None, base_m: round2(b.eave_m - 3.0), wall_top_m: round2(wall_top), roof: RoofKind::Conical, top_m: round2(wall_top + r * 2.8) });
    }
    if a.forebuilding {
        // On the keep face that looks most toward the entrance.
        let to = [toward[0] - b.at_m[0], toward[1] - b.at_m[1]];
        let faces = [(ax, hx, hy), ([-ax[0], -ax[1]], hx, hy), (ay, hy, hx), ([-ay[0], -ay[1]], hy, hx)];
        let (n, half_n, half_t) = faces.iter().copied().max_by(|p, q| (p.0[0] * to[0] + p.0[1] * to[1]).total_cmp(&(q.0[0] * to[0] + q.0[1] * to[1]))).unwrap();
        let depth = 4.5f64.min(half_n * 1.2);
        let width = (half_t * 2.0 * 0.6).min(7.0);
        let at = [b.at_m[0] + n[0] * (half_n + depth * 0.5), b.at_m[1] + n[1] * (half_n + depth * 0.5)];
        let eave = b.base_m + (b.eave_m - b.base_m) * 0.42;
        let fyaw = n[1].atan2(n[0]) + TAU / 4.0;
        out.push(AnnexPlan { kind: AnnexKind::Forebuilding, at_m: [round2(at[0]), round2(at[1])], yaw_deg: round2(fyaw.to_degrees()), radius_m: None, footprint_m: Some([round2(width), round2(depth)]), base_m: b.base_m, wall_top_m: round2(eave), roof: RoofKind::Gable, top_m: round2(eave + 0.5 * depth * 50f64.to_radians().tan()) });
    }
    out
}

fn pick_roof(w: &RoofWeights, rng: &mut Rng) -> RoofKind {
    let total = (w.conical + w.pyramidal + w.crenellated).max(1e-9);
    let x = rng.f() * total;
    if x < w.conical {
        RoofKind::Conical
    } else if x < w.conical + w.pyramidal {
        RoofKind::Pyramidal
    } else {
        RoofKind::Crenellated
    }
}

/// Roof height from the roof type (cone ratio varied per tower), and the resulting top.
fn set_roof(t: &mut TowerPlan, rng: &mut Rng) {
    let roof = t.roof;
    t.roof_height_m = match roof {
        RoofKind::Conical => t.radius_m * rng.range([1.9, 2.8]),
        RoofKind::Pyramidal => t.radius_m * rng.range([1.5, 2.1]),
        _ => 1.1,
    };
    t.top_m = t.wall_top_m + t.roof_height_m;
}

/// A mass that takes part in the height hierarchy.
#[derive(Clone, Copy)]
enum Mass {
    Tower(usize),
    Building(usize),
}

fn enforce_hierarchy(
    spec: &CompoundSpec,
    terraces: &[TerracePlan],
    towers: &mut [TowerPlan],
    buildings: &mut [BuildingPlan],
    rng: &mut Rng,
) -> f64 {
    let rules = &spec.silhouette;
    let site_base = terraces[0].level_m;
    let rel = |top: f64| top - site_base;
    let top_of = |m: Mass, t: &[TowerPlan], b: &[BuildingPlan]| match m {
        Mass::Tower(i) => t[i].top_m,
        Mass::Building(i) => b[i].top_m,
    };
    // Lowest top a mass can be brought down to (masonry floor plus its roof).
    let floor_of = |m: Mass, t: &[TowerPlan], b: &[BuildingPlan]| match m {
        Mass::Tower(i) => t[i].base_m + 4.0 + t[i].roof_height_m,
        Mass::Building(i) => b[i].base_m + 3.0 + (b[i].top_m - b[i].eave_m),
    };
    let same = |a: Mass, b: Mass| match (a, b) {
        (Mass::Tower(x), Mass::Tower(y)) | (Mass::Building(x), Mass::Building(y)) => x == y,
        _ => false,
    };
    // Dominant: the keep; failing that the hall/chapel; failing that the tallest tower.
    let mut all: Vec<Mass> = (0..towers.len()).map(Mass::Tower).collect();
    all.extend((0..buildings.len()).map(Mass::Building));
    let dom = buildings
        .iter()
        .position(|b| b.role == Role::Keep)
        .or_else(|| buildings.iter().position(|b| matches!(b.role, Role::Hall | Role::Chapel)))
        .map(Mass::Building)
        .or_else(|| all.iter().copied().max_by(|a, b| top_of(*a, towers, buildings).total_cmp(&top_of(*b, towers, buildings))));
    let Some(dom) = dom else { return f64::INFINITY };
    let masses: Vec<Mass> = all.iter().copied().filter(|m| !same(*m, dom)).collect();
    // Secondaries: the inner ward's towers first (towers can rise without looking stretched),
    // then the hall/chapel, then outer towers.
    let want = rules.secondary_count[0]
        + ((rules.secondary_count[1] - rules.secondary_count[0]) as f64 * rng.f()).round() as u32;
    let inner_ward = spec.wards.last().map(|w| w.id.clone()).unwrap_or_default();
    let mut ranked = masses.clone();
    ranked.sort_by(|a, b| {
        let pri = |m: &Mass| match *m {
            Mass::Building(i) => match buildings[i].role {
                Role::Hall | Role::Chapel => 2.0,
                Role::Gatehouse => 0.5,
                _ => 0.0,
            },
            Mass::Tower(i) => (if towers[i].ward == inner_ward { 3.0 } else { 1.0 }) + if towers[i].corner { 0.5 } else { 0.0 },
        };
        (pri(b) + top_of(*b, towers, buildings) * 1e-3).total_cmp(&(pri(a) + top_of(*a, towers, buildings) * 1e-3))
    });
    let secondaries: Vec<Mass> = ranked.iter().take(want as usize).copied().collect();
    // Secondary fractions: spread inside the band and below 1/ratio so the dominant rule holds.
    let band_hi = rules.secondary_band[1].min(1.0 / rules.dominant_min_ratio - 0.02);
    let band_lo = rules.secondary_band[0].min(band_hi - 0.01);
    let n_sec = secondaries.len().max(1);
    let frac: Vec<f64> =
        (0..secondaries.len()).map(|j| band_hi - (band_hi - band_lo) * (j as f64 + 0.5) / n_sec as f64).collect();
    let small_frac = band_lo * 0.95;
    // The dominant height that lets every mass reach its slot without going under its floor.
    let mut dominant_rel = rel(top_of(dom, towers, buildings));
    for (j, m) in secondaries.iter().enumerate() {
        dominant_rel = dominant_rel.max(rel(floor_of(*m, towers, buildings)) / frac[j]);
    }
    for m in masses.iter().filter(|m| !secondaries.iter().any(|s| same(*s, **m))) {
        dominant_rel = dominant_rel.max(rel(floor_of(*m, towers, buildings)) / small_frac);
    }
    set_top(dom, site_base + dominant_rel, towers, buildings);
    match dom {
        Mass::Tower(i) => towers[i].tier = Tier::Dominant,
        Mass::Building(i) => buildings[i].tier = Tier::Dominant,
    }
    for (j, m) in secondaries.iter().enumerate() {
        set_top(*m, site_base + dominant_rel * frac[j], towers, buildings);
        match *m {
            Mass::Tower(i) => towers[i].tier = Tier::Secondary,
            Mass::Building(i) => buildings[i].tier = Tier::Secondary,
        }
    }
    let small_cap = site_base + dominant_rel * small_frac;
    for m in masses.iter().filter(|m| !secondaries.iter().any(|s| same(*s, **m))) {
        if top_of(*m, towers, buildings) > small_cap {
            set_top(*m, small_cap, towers, buildings);
        }
    }
    small_cap
}

/// Move a mass's top to `target` by changing the masonry height (never below its wall top).
fn set_top(m: Mass, target: f64, towers: &mut [TowerPlan], buildings: &mut [BuildingPlan]) {
    match m {
        Mass::Tower(i) => {
            let t = &mut towers[i];
            let min_wall = t.base_m + 4.0;
            t.wall_top_m = (target - t.roof_height_m).max(min_wall);
            t.top_m = t.wall_top_m + t.roof_height_m;
        }
        Mass::Building(i) => {
            let b = &mut buildings[i];
            let roof_h = b.top_m - b.eave_m;
            b.eave_m = round2((target - roof_h).max(b.base_m + 3.0));
            b.top_m = round2(b.eave_m + roof_h);
        }
    }
}

/// No two consecutive towers on a curtain within `adjacent_min_delta_m` of each other. Only
/// small towers move, and only between their masonry floor and the small-mass cap.
fn enforce_adjacent(spec: &CompoundSpec, polygons: &[Vec<[f64; 2]>], towers: &mut [TowerPlan], small_cap: f64) {
    let d = spec.silhouette.adjacent_min_delta_m;
    let mut start = 0;
    for poly in polygons {
        let n = poly.len();
        for _pass in 0..3 {
            for i in 0..n {
                let me = start + i;
                if towers[me].tier != Tier::Small {
                    continue;
                }
                let prev = towers[start + (i + n - 1) % n].top_m;
                let next = towers[start + (i + 1) % n].top_m;
                let ok = |h: f64| (h - prev).abs() >= d && (h - next).abs() >= d;
                if ok(towers[me].top_m) {
                    continue;
                }
                // The roof may shorten (never below its type's minimum) to make room.
                let min_roof = match towers[me].roof {
                    RoofKind::Conical => towers[me].radius_m * 1.3,
                    RoofKind::Pyramidal => towers[me].radius_m * 1.0,
                    _ => towers[me].roof_height_m,
                };
                // A crowded run may squat a small tower down to 2.5 m of masonry.
                let floor = towers[me].base_m + 2.5 + min_roof.min(towers[me].roof_height_m);
                let cur = towers[me].top_m;
                // Nearest height to the current one that clears both neighbours.
                let mut cands: Vec<f64> = vec![prev - d - 0.2, prev + d + 0.2, next - d - 0.2, next + d + 0.2, floor, small_cap];
                cands.retain(|h| *h >= floor - 1e-9 && *h <= small_cap + 1e-9 && ok(*h));
                cands.sort_by(|a, b| (a - cur).abs().total_cmp(&(b - cur).abs()));
                if let Some(h) = cands.first() {
                    let t = &mut towers[me];
                    t.roof_height_m = t.roof_height_m.min(h - (t.base_m + 2.5)).max(min_roof.min(t.roof_height_m));
                    t.wall_top_m = h - t.roof_height_m;
                    t.top_m = *h;
                }
            }
        }
        start += n;
    }
}

// ---------------------------------------------------------------------------------------------
// Rules
// ---------------------------------------------------------------------------------------------

/// Evaluate every silhouette rule plus the wall/terrain fit on a finished plan.
/// `base_ground` is the natural ground; the plan's own terrain stamps are added here.
pub fn check_rules(plan: &CompoundPlan, base_ground: &dyn Fn(f64, f64) -> f64) -> RuleReport {
    let stamped = |x: f64, z: f64| {
        let b = base_ground(x, z);
        agf_wb_ground::apply_relief(&plan.relief, x, z, b)
    };
    let ground: &dyn Fn(f64, f64) -> f64 = &stamped;
    let r = &plan.spec.silhouette;
    let mut rules = Vec::new();
    let base = plan.terraces.first().map_or(0.0, |t| t.level_m);
    // Masses: towers + buildings.
    let mut tops: Vec<(String, f64)> = plan.towers.iter().map(|t| (t.id.clone(), t.top_m - base)).collect();
    tops.extend(plan.buildings.iter().map(|b| (b.id.clone(), b.top_m - base)));
    tops.sort_by(|a, b| b.1.total_cmp(&a.1));
    let dominant = tops.first().cloned().unwrap_or_default();
    let second = tops.get(1).cloned().unwrap_or_default();
    let ratio = if second.1 > 0.0 { (dominant.1 / second.1).min(99.0) } else { 99.0 };
    // With a keep, the keep must be the dominant mass.
    let keep_ok = plan.buildings.iter().find(|b| b.role == Role::Keep).is_none_or(|k| k.id == dominant.0);
    rules.push(RuleResult {
        rule: "dominant_mass".into(),
        pass: ratio >= r.dominant_min_ratio && keep_ok,
        value: round3(ratio),
        limit: format!(">= {}", r.dominant_min_ratio),
        detail: format!("{} {:.1} m over {} {:.1} m (above the outer terrace)", dominant.0, dominant.1, second.0, second.1),
    });
    let band = [dominant.1 * r.secondary_band[0], dominant.1 * r.secondary_band[1]];
    let secondary: Vec<&(String, f64)> = tops.iter().skip(1).filter(|t| t.1 >= band[0] - 1e-6 && t.1 <= band[1] + 1e-6).collect();
    let above_band = tops.iter().skip(1).filter(|t| t.1 > band[1] + 1e-6).count();
    let n_sec = secondary.len() as u32;
    rules.push(RuleResult {
        rule: "secondary_masses".into(),
        pass: n_sec >= r.secondary_count[0] && n_sec <= r.secondary_count[1] && above_band == 0,
        value: n_sec as f64,
        limit: format!("{}..={} in {:.0}-{:.0}% of dominant, none above", r.secondary_count[0], r.secondary_count[1], r.secondary_band[0] * 100.0, r.secondary_band[1] * 100.0),
        detail: format!(
            "secondary: {}; small: {}; above band: {above_band}",
            secondary.iter().map(|t| t.0.as_str()).collect::<Vec<_>>().join(", "),
            tops.len().saturating_sub(1 + secondary.len() + above_band)
        ),
    });
    // Adjacent towers per ward ring.
    let mut worst = f64::INFINITY;
    let mut worst_pair = String::new();
    for w in &plan.spec.wards {
        let ring: Vec<&TowerPlan> = plan.towers.iter().filter(|t| t.ward == w.id).collect();
        for i in 0..ring.len() {
            let a = ring[i];
            let b = ring[(i + 1) % ring.len()];
            let d = (a.top_m - b.top_m).abs();
            if d < worst {
                worst = d;
                worst_pair = format!("{} / {}", a.id, b.id);
            }
        }
    }
    rules.push(RuleResult {
        rule: "adjacent_towers_differ".into(),
        pass: worst >= r.adjacent_min_delta_m - 1e-6,
        value: round3(worst),
        limit: format!(">= {} m", r.adjacent_min_delta_m),
        detail: format!("closest pair {worst_pair}"),
    });
    let min_step = plan.terraces.windows(2).map(|t| t[1].level_m - t[0].level_m).fold(f64::INFINITY, f64::min);
    let min_step = if min_step.is_finite() { min_step } else { 0.0 };
    rules.push(RuleResult {
        rule: "stepped_terraces".into(),
        pass: plan.terraces.len() < 2 || min_step >= r.terrace_min_step_m - 1e-6,
        value: round3(min_step),
        limit: format!(">= {} m per step", r.terrace_min_step_m),
        detail: plan.terraces.iter().map(|t| format!("{} {:.1} m", t.ward, t.level_m)).collect::<Vec<_>>().join(" < "),
    });
    // Skyline from every view (or the approach).
    let c = plan.site.center_m;
    let per_view: Vec<(String, u32, usize)> = if plan.site.views.is_empty() {
        let prof = elevation(plan, plan.site.approach_deg.to_radians());
        vec![("approach".into(), prof.roof_apexes.iter().filter(|x| x.on_skyline).count() as u32, prof.roof_apexes.len())]
    } else {
        plan.site
            .views
            .iter()
            .map(|v| {
                let eye = [v.eye_m[0], v.eye_y_m, v.eye_m[1]];
                let near = (dist(v.eye_m, c) - plan.terraces.first().map_or(30.0, |t| t.polygon_m.iter().map(|p| dist(*p, c)).fold(0.0, f64::max))).max(2.0);
                let hz = |u: f64| terrain_horizon(eye, c, ground, u, near + 60.0, 3000.0);
                let prof = elevation_view(plan, ElevationView::Eye(eye), Some(&hz));
                (v.name.clone(), prof.roof_apexes.iter().filter(|x| x.on_skyline).count() as u32, prof.roof_apexes.len())
            })
            .collect()
    };
    let on_sky = per_view.iter().map(|v| v.1).min().unwrap_or(0);
    rules.push(RuleResult {
        rule: "roofs_break_skyline".into(),
        pass: on_sky >= r.skyline_min_roofs,
        value: on_sky as f64,
        limit: format!(">= {} pitched apexes on the skyline of every view", r.skyline_min_roofs),
        detail: per_view.iter().map(|(n, k, t)| format!("{n}: {k} of {t}")).collect::<Vec<_>>().join("; "),
    });
    // Shape of the outline: elongation along the ridge, asymmetry, re-entrant corners.
    if let Some(outer) = plan.terraces.first() {
        let poly = &outer.polygon_m;
        let rd = plan.site.ridge_deg.to_radians();
        let (ax, ay) = ([rd.cos(), rd.sin()], [-rd.sin(), rd.cos()]);
        let ext = |d: [f64; 2]| {
            let v: Vec<f64> = poly.iter().map(|p| p[0] * d[0] + p[1] * d[1]).collect();
            v.iter().cloned().fold(f64::NEG_INFINITY, f64::max) - v.iter().cloned().fold(f64::INFINITY, f64::min)
        };
        let aspect = ext(ax) / ext(ay).max(1e-6);
        rules.push(RuleResult {
            rule: "ridge_aspect".into(),
            pass: aspect >= r.aspect_min - 1e-9,
            value: round3(aspect),
            limit: format!(">= {} (outer ward length along the ridge / width)", r.aspect_min),
            detail: format!("{:.1} m along {:.0} deg, {:.1} m across", ext(ax), plan.site.ridge_deg, ext(ay)),
        });
        let (asym_a, asym_b) = (mirror_asymmetry(poly, ax), mirror_asymmetry(poly, ay));
        let asym = asym_a.min(asym_b);
        rules.push(RuleResult {
            rule: "outline_asymmetry".into(),
            pass: asym >= r.asymmetry_min - 1e-9,
            value: round3(asym),
            limit: format!(">= {} (1 - IoU with its mirror, both axes)", r.asymmetry_min),
            detail: format!("mirror across the ridge {asym_a:.3}, across its normal {asym_b:.3}"),
        });
        let reflex = reflex_count(poly);
        rules.push(RuleResult {
            rule: "reentrant_corners".into(),
            pass: reflex >= r.reentrant_min,
            value: reflex as f64,
            limit: format!(">= {}", r.reentrant_min),
            detail: format!("{} curtain corners", poly.len()),
        });
    }
    if let (Some(k), Some(inner)) = (plan.buildings.iter().find(|b| b.role == Role::Keep), plan.terraces.last()) {
        let poly = &inner.polygon_m;
        let cx = poly.iter().map(|p| p[0]).sum::<f64>() / poly.len() as f64;
        let cz = poly.iter().map(|p| p[1]).sum::<f64>() / poly.len() as f64;
        let mean_r = poly.iter().map(|p| dist(*p, [cx, cz])).sum::<f64>() / poly.len() as f64;
        let off = dist(k.at_m, [cx, cz]) / mean_r.max(1e-6);
        rules.push(RuleResult {
            rule: "keep_off_centre".into(),
            pass: off >= r.keep_offset_min - 1e-9,
            value: round3(off),
            limit: format!(">= {} (distance from the inner ward centroid / its mean radius)", r.keep_offset_min),
            detail: format!("keep at {:?}, inner centroid [{cx:.1}, {cz:.1}]", k.at_m),
        });
    }
    // Walls follow the terrain: every sample's base is the natural ground.
    let mut err = 0.0f64;
    for w in &plan.walls {
        for p in &w.points {
            err = err.max((p[1] - ground(p[0], p[2])).abs());
        }
    }
    let pass = rules.iter().all(|r| r.pass) && plan.report.unplaced.is_empty();
    RuleReport { pass, rules, unplaced: plan.report.unplaced.clone(), wall_ground_error_m: round3(err) }
}

/// `1 - IoU` of a polygon and its mirror across the line through its centroid along `axis`.
fn mirror_asymmetry(poly: &[[f64; 2]], axis: [f64; 2]) -> f64 {
    let n = poly.len() as f64;
    let c = [poly.iter().map(|p| p[0]).sum::<f64>() / n, poly.iter().map(|p| p[1]).sum::<f64>() / n];
    let mirror: Vec<[f64; 2]> = poly
        .iter()
        .map(|p| {
            let d = [p[0] - c[0], p[1] - c[1]];
            let along = d[0] * axis[0] + d[1] * axis[1];
            [c[0] + 2.0 * along * axis[0] - d[0], c[1] + 2.0 * along * axis[1] - d[1]]
        })
        .collect();
    let (mut inter, mut uni) = (0usize, 0usize);
    let all: Vec<[f64; 2]> = poly.iter().chain(&mirror).copied().collect();
    let x0 = all.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min);
    let x1 = all.iter().map(|p| p[0]).fold(f64::NEG_INFINITY, f64::max);
    let z0 = all.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min);
    let z1 = all.iter().map(|p| p[1]).fold(f64::NEG_INFINITY, f64::max);
    let step = ((x1 - x0).max(z1 - z0) / 120.0).max(0.05);
    let mut z = z0;
    while z <= z1 {
        let mut x = x0;
        while x <= x1 {
            let (a, b) = (inside(poly, [x, z]), inside(&mirror, [x, z]));
            if a && b {
                inter += 1;
            }
            if a || b {
                uni += 1;
            }
            x += step;
        }
        z += step;
    }
    if uni == 0 { 0.0 } else { 1.0 - inter as f64 / uni as f64 }
}

/// Reflex (re-entrant) vertices of a simple polygon.
fn reflex_count(poly: &[[f64; 2]]) -> u32 {
    let n = poly.len();
    let area: f64 = (0..n).map(|i| poly[i][0] * poly[(i + 1) % n][1] - poly[(i + 1) % n][0] * poly[i][1]).sum();
    let sign = area.signum();
    (0..n)
        .filter(|&i| {
            let (a, b, c) = (poly[(i + n - 1) % n], poly[i], poly[(i + 1) % n]);
            let cross = (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0]);
            cross * sign < -1e-6
        })
        .count() as u32
}

/// One mass in the silhouette elevation (orthographic, looking along `view`).
#[derive(Debug, Clone)]
pub struct ElevationMass {
    pub id: String,
    /// Horizontal screen coordinate of the centre (metres, perpendicular to the view).
    pub u: f64,
    /// Depth along the view (larger is farther from the viewer).
    pub depth: f64,
    pub half_width: f64,
    pub base: f64,
    pub wall_top: f64,
    pub roof: RoofKind,
    pub top: f64,
    pub kind: &'static str,
}

#[derive(Debug, Clone)]
pub struct RoofApex {
    pub id: String,
    pub u: f64,
    pub y: f64,
    pub on_skyline: bool,
}

#[derive(Debug, Clone)]
pub struct Elevation {
    pub masses: Vec<ElevationMass>,
    /// Curtain walls as `(u0, u1, top0, top1, base)`.
    pub walls: Vec<(f64, f64, f64, f64, f64, f64)>,
    pub roof_apexes: Vec<RoofApex>,
    pub u_range: [f64; 2],
    pub y_range: [f64; 2],
}

/// Project the plan onto the plane facing the viewer. `view_from` is the direction from the
/// compound centre toward the viewer (radians, atan2(z, x)).
pub fn elevation(plan: &CompoundPlan, view_from: f64) -> Elevation {
    elevation_view(plan, ElevationView::Ortho(view_from), None)
}

/// How an elevation is projected.
#[derive(Debug, Clone, Copy)]
pub enum ElevationView {
    /// Orthographic, looking from this direction (radians, centre to viewer).
    Ortho(f64),
    /// Perspective from a camera eye `[x, y, z]` looking at the compound centre: `u`/`y` are
    /// then tangents (screen units at unit distance).
    Eye([f64; 3]),
}

/// Terrain horizon seen from `eye` toward `center`: the highest elevation tangent of the
/// ground along the horizontal ray at screen tangent `u` (beyond `from_m`).
pub fn terrain_horizon(eye: [f64; 3], center: [f64; 2], ground: &dyn Fn(f64, f64) -> f64, u: f64, from_m: f64, to_m: f64) -> f64 {
    let f = [center[0] - eye[0], center[1] - eye[2]];
    let fl = (f[0] * f[0] + f[1] * f[1]).sqrt().max(1e-6);
    let fwd = [f[0] / fl, f[1] / fl];
    let right = [-fwd[1], fwd[0]];
    let mut best = f64::NEG_INFINITY;
    let mut t = from_m.max(1.0);
    while t <= to_m {
        let p = [eye[0] + (fwd[0] + right[0] * u) * t, eye[2] + (fwd[1] + right[1] * u) * t];
        best = best.max((ground(p[0], p[1]) - eye[1]) / t);
        t += (t * 0.02).max(1.0);
    }
    best
}

/// Elevation in either projection; `horizon(u)` (perspective only) is the terrain horizon a
/// roof apex must also clear to count as breaking the skyline.
pub fn elevation_view(plan: &CompoundPlan, view: ElevationView, horizon: Option<&dyn Fn(f64) -> f64>) -> Elevation {
    let mut e = elevation_ortho(plan, match view {
        ElevationView::Ortho(a) => a,
        ElevationView::Eye(eye) => (eye[2] - plan.site.center_m[1]).atan2(eye[0] - plan.site.center_m[0]),
    });
    if let ElevationView::Eye(eye) = view {
        let c = plan.site.center_m;
        let dc = ((eye[0] - c[0]).powi(2) + (eye[2] - c[1]).powi(2)).sqrt();
        let d = |depth: f64| (dc + depth).max(0.5);
        for m in e.masses.iter_mut() {
            let k = d(m.depth);
            m.u /= k;
            m.half_width /= k;
            m.base = (m.base - eye[1]) / k;
            m.wall_top = (m.wall_top - eye[1]) / k;
            m.top = (m.top - eye[1]) / k;
        }
        // Walls: endpoints share a mean depth (segments are short against the distance).
        for w in e.walls.iter_mut() {
            let k = d(w.5);
            *w = (w.0 / k, w.1 / k, (w.2 - eye[1]) / k, (w.3 - eye[1]) / k, (w.4 - eye[1]) / k, w.5);
        }
        let sky_at = |u: f64, except: &str| -> f64 { skyline_at(&e.masses, &e.walls, u, except) };
        let apexes: Vec<RoofApex> = e
            .masses
            .iter()
            .filter(|m| m.roof != RoofKind::Crenellated)
            .map(|m| {
                let clear_terrain = horizon.is_none_or(|h| m.top > h(m.u) + 0.002);
                RoofApex { id: m.id.clone(), u: m.u, y: m.top, on_skyline: clear_terrain && m.top >= sky_at(m.u, &m.id) + 0.3 / dc.max(1.0) }
            })
            .collect();
        e.roof_apexes = apexes;
        e.u_range = [
            e.masses.iter().map(|m| m.u - m.half_width).chain(e.walls.iter().map(|w| w.0.min(w.1))).fold(f64::INFINITY, f64::min),
            e.masses.iter().map(|m| m.u + m.half_width).chain(e.walls.iter().map(|w| w.0.max(w.1))).fold(f64::NEG_INFINITY, f64::max),
        ];
        e.y_range = [
            e.masses.iter().map(|m| m.base).chain(e.walls.iter().map(|w| w.4)).fold(f64::INFINITY, f64::min),
            e.masses.iter().map(|m| m.top).fold(f64::NEG_INFINITY, f64::max),
        ];
    }
    e
}

/// Highest point of the masses and walls at `u`, except mass `except`.
fn skyline_at(masses: &[ElevationMass], walls: &[(f64, f64, f64, f64, f64, f64)], u: f64, except: &str) -> f64 {
    let mut y = f64::NEG_INFINITY;
    for m in masses {
        if m.id == except {
            continue;
        }
        let x = (u - m.u).abs();
        if x > m.half_width {
            continue;
        }
        y = y.max(match m.roof {
            RoofKind::Crenellated => m.top,
            _ => m.wall_top + (m.top - m.wall_top) * (1.0 - x / m.half_width.max(1e-9)),
        });
    }
    for w in walls {
        let (lo, hi) = (w.0.min(w.1), w.0.max(w.1));
        if u >= lo && u <= hi && hi - lo > 1e-9 {
            y = y.max(w.2 + (w.3 - w.2) * (u - w.0) / (w.1 - w.0));
        }
    }
    y
}

fn elevation_ortho(plan: &CompoundPlan, view_from: f64) -> Elevation {
    let c = plan.site.center_m;
    // Viewer looks along -to_viewer; screen right = to_viewer rotated -90 degrees.
    let to_viewer = [view_from.cos(), view_from.sin()];
    let right = [to_viewer[1], -to_viewer[0]];
    let proj = |p: [f64; 2]| {
        let d = [p[0] - c[0], p[1] - c[1]];
        (d[0] * right[0] + d[1] * right[1], -(d[0] * to_viewer[0] + d[1] * to_viewer[1]))
    };
    let mut masses = Vec::new();
    for t in &plan.towers {
        let (u, depth) = proj(t.at_m);
        masses.push(ElevationMass {
            id: t.id.clone(),
            u,
            depth,
            half_width: t.radius_m,
            base: t.base_m,
            wall_top: t.wall_top_m,
            roof: t.roof,
            top: t.top_m,
            kind: "tower",
        });
    }
    for b in &plan.buildings {
        let (u, depth) = proj(b.at_m);
        let yaw = b.yaw_deg.to_radians();
        let ax = [yaw.cos(), yaw.sin()];
        let ay = [-yaw.sin(), yaw.cos()];
        let hw = 0.5 * b.footprint_m[0] * (ax[0] * right[0] + ax[1] * right[1]).abs()
            + 0.5 * b.footprint_m[1] * (ay[0] * right[0] + ay[1] * right[1]).abs();
        masses.push(ElevationMass {
            id: b.id.clone(),
            u,
            depth,
            half_width: hw,
            base: b.base_m,
            wall_top: b.eave_m,
            roof: b.roof,
            top: b.top_m,
            kind: match b.role {
                Role::Keep => "keep",
                Role::Gatehouse => "gatehouse",
                Role::Hall | Role::Chapel => "hall",
                _ => "building",
            },
        });
    }
    for b in &plan.buildings {
        for (k, a) in b.annexes.iter().enumerate() {
            let (u, depth) = proj(a.at_m);
            let hw = match (a.radius_m, a.footprint_m) {
                (Some(r), _) => r,
                (None, Some(f)) => {
                    let yaw = a.yaw_deg.to_radians();
                    0.5 * f[0] * (yaw.cos() * right[0] + yaw.sin() * right[1]).abs() + 0.5 * f[1] * (-yaw.sin() * right[0] + yaw.cos() * right[1]).abs()
                }
                _ => 1.0,
            };
            masses.push(ElevationMass {
                id: format!("{}/{:?}{k}", b.id, a.kind).to_lowercase(),
                u,
                depth: depth - 0.01,
                half_width: hw,
                base: a.base_m,
                wall_top: a.wall_top_m,
                roof: a.roof,
                top: a.top_m,
                kind: "annex",
            });
        }
    }
    let mut walls = Vec::new();
    for w in &plan.walls {
        let a = w.points.first().unwrap();
        let b = w.points.last().unwrap();
        let (u0, d0) = proj([a[0], a[2]]);
        let (u1, d1) = proj([b[0], b[2]]);
        let base = w.points.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min);
        walls.push((u0, u1, *w.top_m.first().unwrap(), *w.top_m.last().unwrap(), base, 0.5 * (d0 + d1)));
    }
    // Skyline: highest point of any mass/wall at u.
    let profile_at = |m: &ElevationMass, u: f64| -> Option<f64> {
        let x = (u - m.u).abs();
        if x > m.half_width {
            return None;
        }
        Some(match m.roof {
            RoofKind::Conical | RoofKind::Pyramidal | RoofKind::Gable | RoofKind::Hip => {
                m.wall_top + (m.top - m.wall_top) * (1.0 - x / m.half_width.max(1e-6))
            }
            RoofKind::Crenellated => m.top,
        })
    };
    let wall_at = |w: &(f64, f64, f64, f64, f64, f64), u: f64| -> Option<f64> {
        let (lo, hi) = (w.0.min(w.1), w.0.max(w.1));
        if u < lo || u > hi || (hi - lo) < 1e-6 {
            return None;
        }
        let t = (u - w.0) / (w.1 - w.0);
        Some(w.2 + (w.3 - w.2) * t)
    };
    let sky = |u: f64, except: &str| -> f64 {
        let mut y = f64::NEG_INFINITY;
        for m in &masses {
            if m.id != except
                && let Some(h) = profile_at(m, u)
            {
                y = y.max(h);
            }
        }
        for w in &walls {
            if let Some(h) = wall_at(w, u) {
                y = y.max(h);
            }
        }
        y
    };
    let roof_apexes = masses
        .iter()
        .filter(|m| m.roof != RoofKind::Crenellated)
        .map(|m| RoofApex { id: m.id.clone(), u: m.u, y: m.top, on_skyline: m.top >= sky(m.u, &m.id) + 0.3 })
        .collect();
    let u_lo = masses.iter().map(|m| m.u - m.half_width).chain(walls.iter().map(|w| w.0.min(w.1))).fold(f64::INFINITY, f64::min);
    let u_hi = masses.iter().map(|m| m.u + m.half_width).chain(walls.iter().map(|w| w.0.max(w.1))).fold(f64::NEG_INFINITY, f64::max);
    let y_lo = masses.iter().map(|m| m.base).chain(walls.iter().map(|w| w.4)).fold(f64::INFINITY, f64::min);
    let y_hi = masses.iter().map(|m| m.top).fold(f64::NEG_INFINITY, f64::max);
    Elevation { masses, walls, roof_apexes, u_range: [u_lo, u_hi], y_range: [y_lo, y_hi] }
}

// ---------------------------------------------------------------------------------------------
// Site analysis and geometry helpers
// ---------------------------------------------------------------------------------------------

fn pick_site(spec: &CompoundSpec, ground: &dyn Fn(f64, f64) -> f64) -> ([f64; 2], f64, f64, u32) {
    let outer = spec.wards[0].radius_m;
    let inner = spec.wards.last().unwrap().radius_m;
    let prominence_at = |c: [f64; 2]| -> (f64, f64, f64) {
        let crest = ground(c[0], c[1]);
        let ring: Vec<f64> = [1.5, 2.0, 2.5]
            .iter()
            .flat_map(|f| circle(c, outer * f, 32))
            .map(|p| ground(p[0], p[1]))
            .collect();
        let mean_ring = ring.iter().sum::<f64>() / ring.len() as f64;
        let top: Vec<f64> = [0.0, 0.5, 1.0].iter().flat_map(|f| circle(c, inner * f, 16)).map(|p| ground(p[0], p[1])).collect();
        let m = top.iter().sum::<f64>() / top.len() as f64;
        let rough = (top.iter().map(|h| (h - m).powi(2)).sum::<f64>() / top.len() as f64).sqrt();
        (crest, crest - mean_ring, rough)
    };
    if let Some(c) = spec.site.fixed_center_m {
        let (crest, prom, _) = prominence_at(c);
        return (c, crest, prom, 1);
    }
    let s = spec.site.search_center_m;
    let r = spec.site.search_radius_m;
    let step = (r / 12.0).max(1.0);
    let mut best = (f64::NEG_INFINITY, s, 0.0, 0.0);
    let mut n = 0;
    let steps = (r / step).ceil() as i64;
    for iz in -steps..=steps {
        for ix in -steps..=steps {
            let c = [s[0] + ix as f64 * step, s[1] + iz as f64 * step];
            if dist(c, s) > r {
                continue;
            }
            n += 1;
            let (crest, prom, rough) = prominence_at(c);
            let score = spec.site.prominence_weight * prom - rough * 1.5 - 0.02 * dist(c, s);
            if score > best.0 {
                best = (score, c, crest, prom);
            }
        }
    }
    (best.1, best.2, best.3, n)
}

/// Radius per ring sample where the ground first drops below `contour` going outward from
/// `c`, lightly smoothed (bends survive) and clamped to a band around `nominal(angle)`.
fn contour_radii(c: [f64; 2], nominal: &dyn Fn(f64) -> f64, contour: f64, ground: &dyn Fn(f64, f64) -> f64) -> Vec<f64> {
    let mut radii: Vec<f64> = (0..RING_SAMPLES)
        .map(|k| {
            let a = TAU * k as f64 / RING_SAMPLES as f64;
            let (lo, hi) = (nominal(a) * 0.55, nominal(a) * 1.45);
            let dir = [a.cos(), a.sin()];
            let h = |t: f64| ground(c[0] + dir[0] * t, c[1] + dir[1] * t);
            if h(lo) < contour {
                return lo;
            }
            let mut t = lo;
            let step = 0.5;
            while t < hi {
                let (h0, h1) = (h(t), h(t + step));
                if h1 < contour {
                    let f = ((h0 - contour) / (h0 - h1).max(1e-9)).clamp(0.0, 1.0);
                    return t + step * f;
                }
                t += step;
            }
            hi
        })
        .collect();
    let src = radii.clone();
    for k in 0..RING_SAMPLES {
        let at = |j: i64| src[(k as i64 + j).rem_euclid(RING_SAMPLES as i64) as usize];
        radii[k] = 0.25 * at(-1) + 0.5 * at(0) + 0.25 * at(1);
    }
    radii
}

/// Principal axis of the high ground around `c` (weighted by height over the ring median).
fn ridge_axis(c: [f64; 2], r: f64, ground: &dyn Fn(f64, f64) -> f64) -> f64 {
    let ring_med = median(&circle(c, r * 1.2, 48).iter().map(|p| ground(p[0], p[1])).collect::<Vec<_>>());
    let (mut sw, mut mx, mut mz) = (0.0, 0.0, 0.0);
    let mut pts = Vec::new();
    let step = (r / 10.0).max(0.5);
    let n = (r * 1.6 / step) as i64;
    for iz in -n..=n {
        for ix in -n..=n {
            let p = [c[0] + ix as f64 * step, c[1] + iz as f64 * step];
            let w = (ground(p[0], p[1]) - ring_med).max(0.0);
            if w > 0.0 && dist(p, c) <= r * 1.6 {
                sw += w;
                mx += w * p[0];
                mz += w * p[1];
                pts.push((p, w));
            }
        }
    }
    if sw <= 0.0 {
        return 0.0;
    }
    let (mx, mz) = (mx / sw, mz / sw);
    let (mut cxx, mut cxz, mut czz) = (0.0, 0.0, 0.0);
    for (p, w) in pts {
        let (dx, dz) = (p[0] - mx, p[1] - mz);
        cxx += w * dx * dx;
        cxz += w * dx * dz;
        czz += w * dz * dz;
    }
    0.5 * (2.0 * cxz).atan2(cxx - czz)
}

/// Curtain vertices on a closed contour ring: Douglas-Peucker keeps every bend deeper than
/// `tol` (so re-entrant angles survive), then runs longer than `spacing[1]` get towers at
/// intervals. Returns ring indices in ring order.
fn outline_vertices(ring: &[[f64; 2]], tol: f64, spacing: [f64; 2], rng: &mut Rng) -> Vec<usize> {
    let n = ring.len();
    let far = (1..n).max_by(|&a, &b| dist(ring[0], ring[a]).total_cmp(&dist(ring[0], ring[b]))).unwrap_or(n / 2);
    fn dp(ring: &[[f64; 2]], i: usize, j: usize, tol: f64, out: &mut Vec<usize>) {
        let n = ring.len();
        let (a, b) = (ring[i % n], ring[j % n]);
        let (mut best, mut bi) = (0.0, None);
        for k in i + 1..j {
            let d = seg_distance(a, b, ring[k % n]);
            if d > best {
                best = d;
                bi = Some(k);
            }
        }
        if let Some(k) = bi.filter(|_| best > tol) {
            dp(ring, i, k, tol, out);
            out.push(k % n);
            dp(ring, k, j, tol, out);
        }
    }
    let mut idx = vec![0];
    dp(ring, 0, far, tol, &mut idx);
    idx.push(far);
    dp(ring, far, n, tol, &mut idx);
    // Interval towers on long runs (positions jittered along the run by the seed).
    let mut out = Vec::new();
    let mid = 0.5 * (spacing[0] + spacing[1]);
    for w in 0..idx.len() {
        let (i, j) = (idx[w], if w + 1 < idx.len() { idx[w + 1] } else { idx[0] + n });
        out.push(i % n);
        let len = dist(ring[i % n], ring[j % n]);
        if len > spacing[1] {
            let k = ((len / mid).round() as usize).max(2) - 1;
            for q in 1..=k {
                let f = (q as f64 + (rng.f() - 0.5) * 0.3) / (k + 1) as f64;
                let at = i + ((j - i) as f64 * f).round() as usize;
                if at > i && at < j {
                    out.push(at % n);
                }
            }
        }
    }
    out.sort_unstable();
    out.dedup();
    // Merge vertices closer than half the minimum spacing (keeps tower footprints apart).
    let mut merged: Vec<usize> = Vec::new();
    for i in out {
        if merged.last().is_none_or(|&l| dist(ring[l], ring[i]) >= spacing[0] * 0.5) {
            merged.push(i);
        }
    }
    if merged.len() > 2 && dist(ring[*merged.last().unwrap()], ring[merged[0]]) < spacing[0] * 0.5 {
        merged.pop();
    }
    merged
}

fn circle(c: [f64; 2], r: f64, n: usize) -> Vec<[f64; 2]> {
    (0..n)
        .map(|k| {
            let a = TAU * k as f64 / n as f64;
            [c[0] + r * a.cos(), c[1] + r * a.sin()]
        })
        .collect()
}

fn median(v: &[f64]) -> f64 {
    percentile(v, 0.5)
}

fn percentile(v: &[f64], q: f64) -> f64 {
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    s[((s.len() - 1) as f64 * q).round() as usize]
}

fn dist(a: [f64; 2], b: [f64; 2]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

fn lerp2(a: [f64; 2], b: [f64; 2], t: f64) -> [f64; 2] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}


fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

fn round3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}



fn turning_deg(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    let u = [b[0] - a[0], b[1] - a[1]];
    let v = [c[0] - b[0], c[1] - b[1]];
    let cross = u[0] * v[1] - u[1] * v[0];
    let dot = u[0] * v[0] + u[1] * v[1];
    cross.atan2(dot).to_degrees().abs()
}

/// Point-in-polygon (even-odd).
pub fn inside(poly: &[[f64; 2]], p: [f64; 2]) -> bool {
    let mut c = false;
    let n = poly.len();
    let mut j = n - 1;
    for i in 0..n {
        let (a, b) = (poly[i], poly[j]);
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0] {
            c = !c;
        }
        j = i;
    }
    c
}

fn seg_distance(a: [f64; 2], b: [f64; 2], p: [f64; 2]) -> f64 {
    let ab = [b[0] - a[0], b[1] - a[1]];
    let l2 = ab[0] * ab[0] + ab[1] * ab[1];
    let t = if l2 > 0.0 { (((p[0] - a[0]) * ab[0] + (p[1] - a[1]) * ab[1]) / l2).clamp(0.0, 1.0) } else { 0.0 };
    dist(p, [a[0] + ab[0] * t, a[1] + ab[1] * t])
}

fn edge_distance(poly: &[[f64; 2]], p: [f64; 2]) -> f64 {
    (0..poly.len()).map(|i| seg_distance(poly[i], poly[(i + 1) % poly.len()], p)).fold(f64::INFINITY, f64::min)
}

/// First crossing of segment `o -> f` with the polygon: (edge index, fraction on edge, point).
fn ray_hit(poly: &[[f64; 2]], o: [f64; 2], f: [f64; 2]) -> Option<(usize, f64, [f64; 2])> {
    let mut best: Option<(f64, usize, f64, [f64; 2])> = None;
    for i in 0..poly.len() {
        let a = poly[i];
        let b = poly[(i + 1) % poly.len()];
        let r = [f[0] - o[0], f[1] - o[1]];
        let s = [b[0] - a[0], b[1] - a[1]];
        let den = r[0] * s[1] - r[1] * s[0];
        if den.abs() < 1e-12 {
            continue;
        }
        let q = [a[0] - o[0], a[1] - o[1]];
        let t = (q[0] * s[1] - q[1] * s[0]) / den;
        let u = (q[0] * r[1] - q[1] * r[0]) / den;
        if (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u) && best.is_none_or(|b| t < b.0) {
            best = Some((t, i, u, [o[0] + r[0] * t, o[1] + r[1] * t]));
        }
    }
    best.map(|b| (b.1, b.2, b.3))
}

/// Visit grid points inside the polygon.
fn grid_in(poly: &[[f64; 2]], step: f64, mut f: impl FnMut([f64; 2])) {
    let (mut x0, mut z0, mut x1, mut z1) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    for p in poly {
        x0 = x0.min(p[0]);
        z0 = z0.min(p[1]);
        x1 = x1.max(p[0]);
        z1 = z1.max(p[1]);
    }
    let mut z = (z0 / step).floor() * step;
    while z <= z1 {
        let mut x = (x0 / step).floor() * step;
        while x <= x1 {
            if inside(poly, [x, z]) {
                f([x, z]);
            }
            x += step;
        }
        z += step;
    }
}

/// Clear lanes along the road through each gate.
fn road_lanes(gates: &[(usize, f64, [f64; 2])], centers: &[[f64; 2]]) -> Vec<Obb> {
    // Keep the ground just inside each gate clear; the road routes around buildings later.
    gates
        .iter()
        .zip(centers)
        .map(|(g, c)| {
            let d = dist(g.2, *c).max(1e-6);
            let dir = [(c[0] - g.2[0]) / d, (c[1] - g.2[1]) / d];
            Obb::new([g.2[0] + dir[0] * 3.5, g.2[1] + dir[1] * 3.5], dir[1].atan2(dir[0]), [3.5, 2.2])
        })
        .collect()
}

/// Insert detour points so the road passes around `obstacles` (inflated) while staying in
/// `bounds` where possible.
fn route_around(stops: &[[f64; 2]], obstacles: &[Obb], bounds: &[[f64; 2]]) -> Vec<[f64; 2]> {
    fn hit(a: [f64; 2], b: [f64; 2], obs: &[Obb]) -> Option<Obb> {
        let n = ((dist(a, b) / 0.5).ceil() as usize).max(1);
        for k in 1..n {
            let p = lerp2(a, b, k as f64 / n as f64);
            if let Some(o) = obs.iter().find(|o| o.contains(p, 1.2)) {
                return Some(*o);
            }
        }
        None
    }
    let mut out = vec![stops[0]];
    for w in stops.windows(2) {
        let mut seg = vec![w[0], w[1]];
        for _ in 0..4 {
            let mut changed = false;
            let mut next = vec![seg[0]];
            for p in seg.windows(2) {
                if let Some(o) = hit(p[0], p[1], obstacles) {
                    let [_, ay] = o.axes();
                    let r = o.half[0].max(o.half[1]) + 2.5;
                    let cand = |s: f64| [o.c[0] + ay[0] * r * s, o.c[1] + ay[1] * r * s];
                    let score = |q: [f64; 2]| (if inside(bounds, q) { 0.0 } else { 100.0 }) + dist(q, p[0]) + dist(q, p[1]);
                    let q = if score(cand(1.0)) <= score(cand(-1.0)) { cand(1.0) } else { cand(-1.0) };
                    next.push(q);
                    changed = true;
                }
                next.push(p[1]);
            }
            seg = next;
            if !changed {
                break;
            }
        }
        out.extend(seg.into_iter().skip(1));
    }
    out
}

/// Oriented rectangle on the ground plane.
#[derive(Debug, Clone, Copy)]
struct Obb {
    c: [f64; 2],
    yaw: f64,
    half: [f64; 2],
}

impl Obb {
    fn new(c: [f64; 2], yaw: f64, half: [f64; 2]) -> Self {
        Self { c, yaw, half }
    }
    fn square(c: [f64; 2], r: f64) -> Self {
        Self { c, yaw: 0.0, half: [r, r] }
    }
    fn axes(&self) -> [[f64; 2]; 2] {
        [[self.yaw.cos(), self.yaw.sin()], [-self.yaw.sin(), self.yaw.cos()]]
    }
    fn corners(&self) -> [[f64; 2]; 4] {
        let [ax, ay] = self.axes();
        let (hx, hy) = (self.half[0], self.half[1]);
        let p = |sx: f64, sy: f64| [self.c[0] + ax[0] * hx * sx + ay[0] * hy * sy, self.c[1] + ax[1] * hx * sx + ay[1] * hy * sy];
        [p(-1.0, -1.0), p(1.0, -1.0), p(1.0, 1.0), p(-1.0, 1.0)]
    }
    fn contains(&self, p: [f64; 2], pad: f64) -> bool {
        let [ax, ay] = self.axes();
        let d = [p[0] - self.c[0], p[1] - self.c[1]];
        (d[0] * ax[0] + d[1] * ax[1]).abs() <= self.half[0] + pad && (d[0] * ay[0] + d[1] * ay[1]).abs() <= self.half[1] + pad
    }
    fn overlaps(&self, o: &Obb) -> bool {
        let (ca, cb) = (self.corners(), o.corners());
        for axis in self.axes().iter().chain(o.axes().iter()) {
            let proj = |cs: &[[f64; 2]; 4]| {
                cs.iter().map(|c| c[0] * axis[0] + c[1] * axis[1]).fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(v), hi.max(v)))
            };
            let (a0, a1) = proj(&ca);
            let (b0, b1) = proj(&cb);
            if a1 < b0 || b1 < a0 {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A crag: a broad hill with a steeper summit, offset from the origin.
    fn crag(x: f64, z: f64) -> f64 {
        let d = ((x - 40.0).powi(2) + (z + 10.0).powi(2)).sqrt();
        let e = (((x - 40.0) / 1.4).powi(2) + (z + 10.0).powi(2)).sqrt();
        // A spur running east from the summit and a shoulder to the south-west make it lopsided.
        let spur = (-(((x - 62.0) / 18.0).powi(2) + ((z + 4.0) / 7.0).powi(2))).exp();
        let shoulder = (-(((x - 30.0) / 9.0).powi(2) + ((z + 24.0) / 9.0).powi(2))).exp();
        2.0 + 22.0 * (-(d / 55.0).powi(2)).exp() + 8.0 * (-(e / 20.0).powi(2)).exp() + 7.0 * spur + 5.0 * shoulder
            + 0.6 * (x * 0.21).sin() * (z * 0.17).cos()
    }

    pub(crate) fn sample_spec() -> CompoundSpec {
        let v: Value = serde_json::from_str(include_str!("../../../examples/compounds/rivervale-castle.compound.json")).unwrap();
        validate_value(&v).unwrap();
        let mut s: CompoundSpec = serde_json::from_value(v["spec"].clone()).unwrap();
        s.site.search_center_m = [30.0, 0.0];
        s.site.search_radius_m = 30.0;
        s.site.fixed_center_m = None;
        s.approach.from_m = [-40.0, 30.0];
        s.wards[0].radius_m = 30.0;
        s.wards[1].radius_m = 17.0;
        // The test crag is round-ish; ask for less elongation than the river crag.
        s.silhouette.aspect_min = 1.3;
        // Re-entrant corners need a notched contour; the smooth test hill has none.
        s.silhouette.reentrant_min = 0;
        s.silhouette.asymmetry_min = 0.04;
        s.silhouette.views.clear();
        s.site.ridge_deg = None;
        s.site.cliff_side = None;
        s
    }

    #[test]
    fn plan_is_deterministic() {
        let spec = sample_spec();
        let a = plan_json(&plan(&spec, &crag, &[]).unwrap()).unwrap();
        let b = plan_json(&plan(&spec, &crag, &[]).unwrap()).unwrap();
        assert_eq!(a, b);
        let mut other = spec.clone();
        other.seed += 1;
        assert_ne!(a, plan_json(&plan(&other, &crag, &[]).unwrap()).unwrap(), "seed must matter");
    }

    #[test]
    fn site_search_finds_the_crag() {
        let p = plan(&sample_spec(), &crag, &[]).unwrap();
        assert!(dist(p.site.center_m, [40.0, -10.0]) < 8.0, "site {:?}", p.site.center_m);
        assert!(p.site.prominence_m > 8.0);
    }

    #[test]
    fn silhouette_rules_hold_across_seeds() {
        for seed in 0..12 {
            let mut spec = sample_spec();
            spec.seed = seed;
            let p = plan(&spec, &crag, &[]).unwrap();
            for r in &p.report.rules {
                assert!(r.pass, "seed {seed}: rule {} failed: {} ({}) {}", r.rule, r.value, r.limit, r.detail);
            }
            assert!(p.report.unplaced.is_empty(), "seed {seed}: unplaced {:?}", p.report.unplaced);
            // Exactly one dominant mass and it is the keep.
            let dom: Vec<_> = p.buildings.iter().filter(|b| b.tier == Tier::Dominant).collect();
            assert_eq!(dom.len(), 1);
            assert_eq!(dom[0].role, Role::Keep);
            assert!(p.towers.iter().all(|t| t.tier != Tier::Dominant));
        }
    }

    #[test]
    fn walls_follow_the_terrain() {
        let p = plan(&sample_spec(), &crag, &[]).unwrap();
        assert!(p.report.wall_ground_error_m < 0.01, "{}", p.report.wall_ground_error_m);
        for t in &p.terraces {
            // Towers stand on the ward's contour wherever the ring was not clamped to its band
            // around the nominal outline: most of them within 2.5 m.
            let ward: Vec<_> = p.towers.iter().filter(|x| x.ward == t.ward).collect();
            let near = ward.iter().filter(|tw| (tw.base_m - t.contour_m).abs() < 2.5).count();
            assert!(near * 10 >= ward.len() * 6, "{}: {near} of {} towers on the contour", t.ward, ward.len());
        }
        for w in &p.walls {
            // Wall-walk steps are whole steps and always clear the terrace by the parapet.
            let ward = p.spec.wards.iter().find(|x| x.id == w.ward).unwrap();
            let level = p.terraces.iter().find(|t| t.ward == w.ward).unwrap().level_m;
            for (pt, top) in w.points.iter().zip(&w.top_m) {
                assert!((top / w.step_m - (top / w.step_m).round()).abs() < 1e-9);
                assert!(*top >= pt[1].min(level) + ward.parapet_m - 1e-9);
                assert!(*top >= pt[1] + ward.wall_height_m - 1e-9);
            }
        }
    }

    #[test]
    fn rule_check_catches_violations() {
        let mut p = plan(&sample_spec(), &crag, &[]).unwrap();
        // Make two neighbouring towers equal and the keep short: both rules must fail.
        let a = p.towers[0].top_m;
        p.towers[1].top_m = a;
        for b in p.buildings.iter_mut().filter(|b| b.role == Role::Keep) {
            b.top_m = p.terraces[0].level_m + 3.0;
        }
        let r = check_rules(&p, &crag);
        let failed: Vec<_> = r.rules.iter().filter(|r| !r.pass).map(|r| r.rule.as_str()).collect();
        assert!(failed.contains(&"adjacent_towers_differ"), "{failed:?}");
        assert!(failed.contains(&"dominant_mass"), "{failed:?}");
        assert!(!r.pass);
    }

    #[test]
    fn outline_metrics() {
        let rect = [[0.0, 0.0], [20.0, 0.0], [20.0, 8.0], [0.0, 8.0]];
        assert!(mirror_asymmetry(&rect, [1.0, 0.0]) < 0.03);
        assert_eq!(reflex_count(&rect), 0);
        let ell = [[0.0, 0.0], [20.0, 0.0], [20.0, 8.0], [8.0, 8.0], [8.0, 16.0], [0.0, 16.0]];
        assert!(mirror_asymmetry(&ell, [1.0, 0.0]) > 0.2);
        assert_eq!(reflex_count(&ell), 1);
    }

    #[test]
    fn keep_has_secondary_forms_and_sits_off_centre() {
        let p = plan(&sample_spec(), &crag, &[]).unwrap();
        let k = p.buildings.iter().find(|b| b.role == Role::Keep).unwrap();
        let kinds: Vec<AnnexKind> = k.annexes.iter().map(|a| a.kind).collect();
        assert!(kinds.contains(&AnnexKind::StairTurret) && kinds.contains(&AnnexKind::Forebuilding));
        assert_eq!(kinds.iter().filter(|k| **k == AnnexKind::Bartizan).count(), 3);
        // The turret rises above the parapet; the forebuilding stays well below it.
        let st = k.annexes.iter().find(|a| a.kind == AnnexKind::StairTurret).unwrap();
        let fb = k.annexes.iter().find(|a| a.kind == AnnexKind::Forebuilding).unwrap();
        assert!(st.wall_top_m > k.eave_m && fb.top_m < k.eave_m);
        let r = p.report.rules.iter().find(|r| r.rule == "keep_off_centre").unwrap();
        assert!(r.pass, "{r:?}");
    }

    #[test]
    fn crag_request_is_stamped_and_planned_on() {
        let p = plan(&sample_spec(), &crag, &[]).unwrap();
        assert_eq!(p.relief.len(), 1);
        let c = p.relief[0].crag.as_ref().unwrap();
        assert!((c.ridge_deg - p.site.ridge_deg).abs() < 1e-9);
        // Wall bases are on the stamped ground, which differs from the natural ground.
        let w = &p.walls[0].points[0];
        let lift = p.relief[0].lift_at(w[0], w[2], crag(w[0], w[2]));
        assert!((w[1] - (crag(w[0], w[2]) + lift)).abs() < 0.01);
    }

    #[test]
    fn plan_round_trips_through_the_schema() {
        let p = plan(&sample_spec(), &crag, &[]).unwrap();
        let v: Value = serde_json::from_str(&plan_json(&p).unwrap()).unwrap();
        validate_value(&v).unwrap();
        let back: CompoundPlan = serde_json::from_value(v).unwrap();
        assert_eq!(back, p);
    }
}
