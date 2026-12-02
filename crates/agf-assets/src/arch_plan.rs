//! Architecture plan (`rge-arch-plan/0.1`, docs/04 §11.3d): an agent-authored plan of a walled
//! site in real dimensions, from which a parametric kit is built offline (Blender job
//! `arch-kit`) and checked by the structure lint ([`crate::arch_lint`]).
//!
//! The plan is the professional order of work: plan and grey-box first, then a modular kit that
//! snaps on the plan's shared dimensions with a few shared materials. Nothing here is specific to
//! castles: wards, curtain walls (masonry or timber palisade), towers, gates, buildings, roads
//! and openings serve town walls, palisades and houses alike. Castle specifics live in the data.
//!
//! Coordinates are world metres in the engine convention: `[x, z]` on the ground plane, `y` up.
//! Heights are absolute world `y` once resolved (`agf arch resolve` samples the world's ground
//! into `ground_m` fields); an unresolved plan can be linted for everything but grounding.
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub const ARCH_PLAN_SCHEMA: &str = "rge-arch-plan/0.1";

/// The whole plan document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArchPlan {
    pub schema: String,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Where the plan came from (concept image, camera solve, notes). Free-form provenance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Value>,
    /// The few shared materials every piece uses, by slot name (`stone`, `trim`, `roof`, `timber`).
    pub materials: BTreeMap<String, MaterialSlot>,
    pub masonry: Masonry,
    /// Opening types by name (`door`, `window`, `slit`, `gate`, ...).
    pub openings: BTreeMap<String, OpeningType>,
    /// Wall cross-sections by name.
    pub profiles: BTreeMap<String, WallProfile>,
    #[serde(default)]
    pub wards: Vec<Ward>,
    #[serde(default)]
    pub walls: Vec<WallRun>,
    #[serde(default)]
    pub towers: Vec<Tower>,
    #[serde(default)]
    pub gates: Vec<Gate>,
    #[serde(default)]
    pub buildings: Vec<Building>,
    #[serde(default)]
    pub roads: Vec<Road>,
    #[serde(default)]
    pub windmills: Vec<Windmill>,
    /// Rock-cut ditches (cut into the ground by the site stamps, spanned by drawbridges).
    #[serde(default)]
    pub ditches: Vec<Ditch>,
    /// Named surface anchors (e.g. a dragon landing platform on a keep roof), resolved to world
    /// positions by `agf arch resolve` and validated for clear usable area by `agf arch lint`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub anchors: Vec<PlanAnchor>,
    /// Piece mapping file (`rge-arch-kitmap/0.1`, relative to the plan): third-party kit models
    /// standing in for generated pieces, by piece id or kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kit_map: Option<String>,
    /// What the plan is modelled on (template castle, sources, the reason); free-form.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<Value>,
    /// Lint thresholds that are design choices of this plan (defaults are documented on the type).
    #[serde(default)]
    pub rules: PlanRules,
    /// Set by `agf arch resolve`: which world the ground was sampled from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved: Option<Resolved>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MaterialSlot {
    /// PBR set id (`rge-pbr-library/0.1`), e.g. a scanned CC0 stone.
    pub pbr: String,
    /// World size of one texture tile (m): every piece projects at this one scale.
    pub world_size_m: f64,
    /// Optional albedo multiplier (linear), shared by every piece using the slot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tint: Option<[f64; 3]>,
    /// Optional measured target: the albedo median (sRGB 0-255) the slot is graded to, e.g. the
    /// concept's wall median. The kit job derives one linear gain per channel from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_srgb_median: Option<[f64; 3]>,
    /// Normal-map strength the slot is exported with (1 = as scanned); lower calms deep joints.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normal_strength: Option<f64>,
    /// Minimum roughness clamped on the material's roughness/ARM green channel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roughness_floor: Option<f64>,
    /// Optional repo-relative canonical material definition (`rge-material-def/0.1`, e.g.
    /// `assets/materials/castle_stone.json`) that supplies shared scale, graded albedo and maps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material_def: Option<String>,
    /// Macro breakup baked by the kit job into a larger tile (`tiles` x `tiles` of the scan) with
    /// per-tile value jitter, lichen and streaks, so roofs keep detail at distance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r#macro: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Shared masonry dimensions (real units).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Masonry {
    /// Course height of the field masonry (m); real ashlar and coursed rubble is ~0.2-0.4 m.
    pub course_height_m: f64,
    /// Dressed-stone trim: quoin block height and length (alternating long/short).
    pub quoin_m: [f64; 2],
    /// Joint width and recess depth of the cut geometry (base course, quoins, caps).
    pub joint_width_m: f64,
    pub joint_depth_m: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpeningType {
    pub width_m: f64,
    pub height_m: f64,
    /// Sill above the floor or walk it serves (0 for doors and gates).
    #[serde(default)]
    pub sill_m: f64,
    #[serde(default)]
    pub head: Head,
    /// Dressed surround width (0 = none).
    #[serde(default)]
    pub surround_m: f64,
    /// What it is for, which decides the human-scale bounds the lint applies.
    pub kind: OpeningKind,
    /// Paired hinged timber shutters flanking the opening (windows).
    #[serde(default)]
    pub shutters: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Head {
    #[default]
    Flat,
    Round,
    Pointed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpeningKind {
    Door,
    Gate,
    Window,
    Slit,
}

/// A wall cross-section.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WallProfile {
    #[serde(default)]
    pub construction: Construction,
    /// Ground to wall-walk (masonry) or to post tips (palisade), on the outer face (m).
    pub height_m: f64,
    pub thickness_m: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parapet: Option<Parapet>,
    /// Sloped plinth at the foot: `[height, outward run]` (m).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batter_m: Option<[f64; 2]>,
    /// Dressed base course height (m), proud of the face by `masonry.joint_depth_m`.
    #[serde(default)]
    pub base_course_m: f64,
    /// Corbel table under the parapet: `[spacing, drop, outward]` (m).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corbels_m: Option<[f64; 3]>,
    /// Material slots for the field and the trim.
    pub material: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trim: Option<String>,
    /// Foundation carried below the lowest ground (m) so the wall never floats on slopes; for a
    /// palisade, how deep the posts are sunk.
    #[serde(default = "d_footing")]
    pub footing_m: f64,
    /// Putlog holes (scaffold sockets) on the outer face: `[size, row spacing, column spacing]` (m).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub putlogs_m: Option<[f64; 3]>,
    /// Dressed string course: `[height above ground, band height]` (m).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub string_course_m: Option<[f64; 2]>,
    /// Arrow loop in every n-th merlon (0 = none); size from the plan's `slit` opening.
    #[serde(default)]
    pub loops_every: u32,
    /// Largest wear on exposed top edges (merlon tops, corners), m: seeded per block.
    #[serde(default)]
    pub wear_m: f64,
    /// Clear wall-walk width between the outer parapet and the inner rail (if present), in metres.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub walk_width_m: Option<f64>,
    /// Optional timber guard along the ward-side edge of a masonry wall-walk.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inner_rail: Option<InnerRail>,
    /// Drain spouts through the parapet foot onto the outer face, one every this many metres
    /// (0 = none).
    #[serde(default)]
    pub spouts_every_m: f64,
    /// Seeded height variation of the merlon tops (m), so no skyline runs dead straight.
    #[serde(default)]
    pub skyline_jitter_m: f64,
    /// Timber palisade: posts and rails (with `construction: palisade`; `height_m` is the post
    /// height above ground, `thickness_m` the post diameter plus rails).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub palisade: Option<Palisade>,
    /// Cantilevered defensive timber hoarding projecting outside the parapet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hoarding: Option<Hoarding>,
    /// Covered timber wall-walk gallery along the inner face of the parapet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gallery: Option<WallGallery>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InnerRail {
    pub height_m: f64,
    pub post_spacing_m: f64,
    pub material: String,
}

/// Ward-side deck width occupied by the rail and its collision proxy (also in lib_arch.py).
pub const INNER_RAIL_DEPTH_M: f64 = 0.14;

/// Cantilevered timber hoarding (bretèche / hourd) projecting beyond the outer wall or tower crown.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hoarding {
    /// Outward projection from the parapet outer face (m).
    #[serde(default = "d_hoard_proj")]
    pub projection_m: f64,
    /// Breastwork height from hoarding floor to eave (m).
    #[serde(default = "d_hoard_h")]
    pub height_m: f64,
    /// Sloped lean-to roof rise over the hoarding (m).
    #[serde(default = "d_hoard_roof")]
    pub roof_height_m: f64,
    /// Spacing between cantilevered putlog support beams and knee braces (m).
    #[serde(default = "d_hoard_sp")]
    pub bracket_spacing_m: f64,
    #[serde(default = "d_timber")]
    pub material: String,
    #[serde(default = "d_roof_mat")]
    pub roof_material: String,
}

fn d_hoard_proj() -> f64 { 1.0 }
fn d_hoard_h() -> f64 { 2.1 }
fn d_hoard_roof() -> f64 { 0.9 }
fn d_hoard_sp() -> f64 { 1.25 }

/// Covered timber gallery sheltering a curtain wall-walk on the ward side.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WallGallery {
    /// Clear height from wall-walk to eave beam (m).
    #[serde(default = "d_gal_h")]
    pub height_m: f64,
    /// Post spacing along the walk (m).
    #[serde(default = "d_gal_sp")]
    pub post_spacing_m: f64,
    /// Lean-to roof rise from inner eave up to the parapet (m).
    #[serde(default = "d_hoard_roof")]
    pub roof_height_m: f64,
    #[serde(default = "d_timber")]
    pub material: String,
    #[serde(default = "d_roof_mat")]
    pub roof_material: String,
}

fn d_gal_h() -> f64 { 2.4 }
fn d_gal_sp() -> f64 { 2.5 }

/// Exterior cantilevered timber gallery along a building facade.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildingGallery {
    /// Facade the gallery runs along: `front`, `back`, `left`, `right`.
    pub face: String,
    /// Floor storey index (deck at `storey * storey_m`).
    #[serde(default = "d_one_u32")]
    pub storey: u32,
    #[serde(default = "d_storey")]
    pub storey_m: f64,
    /// Projection outward from the building wall (m).
    #[serde(default = "d_bgal_depth")]
    pub depth_m: f64,
    /// Clear height from gallery deck to eave (m).
    #[serde(default = "d_gal_h")]
    pub height_m: f64,
    /// Post spacing along the gallery (m).
    #[serde(default = "d_gal_sp")]
    pub post_spacing_m: f64,
    /// Balustrade height above deck (m).
    #[serde(default = "d_balustrade")]
    pub balustrade_m: f64,
    /// Lean-to roof rise (m).
    #[serde(default = "d_hoard_roof")]
    pub roof_height_m: f64,
    #[serde(default = "d_timber")]
    pub material: String,
    #[serde(default = "d_roof_mat")]
    pub roof_material: String,
}

fn d_one_u32() -> u32 { 1 }
fn d_bgal_depth() -> f64 { 1.5 }
fn d_balustrade() -> f64 { 1.05 }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Palisade {
    pub post_diameter_m: f64,
    /// Centre-to-centre post spacing (m); at most the diameter plus a hand's gap.
    pub spacing_m: f64,
    /// Length of the sharpened point (m).
    pub point_m: f64,
    /// Heights of the horizontal rails on the inner face (m above ground); empty = none.
    #[serde(default)]
    pub rails_m: Vec<f64>,
    /// Rail cross-section `[height, depth]` (m).
    #[serde(default = "d_rail")]
    pub rail_section_m: [f64; 2],
    /// Seeded per-post variation: height (m) and lean (degrees).
    #[serde(default)]
    pub height_jitter_m: f64,
    #[serde(default)]
    pub lean_jitter_deg: f64,
}

fn d_rail() -> [f64; 2] {
    [0.14, 0.1]
}

fn d_footing() -> f64 {
    1.5
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Construction {
    #[default]
    Masonry,
    Palisade,
}

/// Crenellated parapet on the outer edge of the walk.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Parapet {
    /// Walk to merlon top (m).
    pub height_m: f64,
    pub thickness_m: f64,
    pub merlon_width_m: f64,
    pub crenel_width_m: f64,
    /// Depth of the crenel cut from the merlon top (m); the sill is `height_m - crenel_height_m`.
    pub crenel_height_m: f64,
    /// Coping cap thickness (dressed trim).
    #[serde(default)]
    pub cap_m: f64,
    /// Open machicolations between projecting corbels under the parapet.
    #[serde(default)]
    pub machicolated: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ward {
    pub id: String,
    /// The closed wall that encloses it.
    pub wall: String,
    /// Graded yard level (absolute y), when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level_m: Option<f64>,
    /// Enclosing ward (inner wards sit inside outer ones).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inside: Option<String>,
}

/// A curtain wall as a polyline on the ground plan (the outer face line).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WallRun {
    pub id: String,
    pub profile: String,
    /// Last point connects back to the first.
    #[serde(default)]
    pub closed: bool,
    pub points_m: Vec<[f64; 2]>,
    /// Which side the ward is on, seen walking from point 0 to point 1 (`left` or `right`).
    pub inside: Side,
    /// Edges with no masonry of their own: another wall stands there (a ward that abuts an inner
    /// curtain) or the rock itself closes the ward. The lint checks they lie on another wall.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub open_edges: Vec<usize>,
    /// Edges carrying cantilevered timber hoarding (requires `profile.hoarding`). When `None`,
    /// every edge inherits `profile.hoarding`; when `Some(edges)`, only listed edges carry
    /// hoarding and all others stay open stone crenellations.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hoarding_edges: Option<Vec<usize>>,
    /// Edges carrying an inner covered timber wall-walk gallery (requires `profile.gallery`).
    /// When `None`, every edge inherits `profile.gallery`; when `Some(edges)`, only listed edges
    /// carry the gallery.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gallery_edges: Option<Vec<usize>>,
    /// Wall-walk level per edge (absolute y). Resolved from the ground when absent; an edge may
    /// differ from its neighbour only at a tower or a `stairs` vertex.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub walk_m: Option<Vec<f64>>,
    /// Vertices with a stair between walk levels (no tower there).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stairs: Vec<usize>,
    /// Stairs from the yard up to the walk, as vertex-fraction positions `edge + t`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub access: Vec<f64>,
    /// Resolved: natural ground per vertex and the lowest ground per edge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ground_m: Option<Vec<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge_ground_min_m: Option<Vec<f64>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TowerShape {
    Round,
    Square,
    /// Half-round, open to the ward (D-shaped).
    D,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tower {
    pub id: String,
    pub shape: TowerShape,
    /// Wall it flanks and the vertex it stands on (corner) or `edge + t` along an edge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wall: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_vertex: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_edge: Option<f64>,
    /// Free-standing towers (and resolved positions of wall towers).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_m: Option<[f64; 2]>,
    /// Round: outer radius. Square: half side.
    pub radius_m: f64,
    /// How far the tower face stands out beyond the wall's outer face (flanking), m.
    #[serde(default)]
    pub projection_m: f64,
    /// Masonry top above the highest adjoining wall-walk (m).
    pub rise_m: f64,
    pub roof: Roof,
    pub profile: String,
    #[serde(default)]
    pub slits: u32,
    /// Base of the tower (absolute y; resolved from the ground when absent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ground_m: Option<f64>,
    /// Ground door into the ward (gives yard access to the walks it joins).
    #[serde(default)]
    pub ward_door: bool,
    /// Circumferential cantilevered timber hoarding around the tower crown.
    #[serde(default)]
    pub hoarding: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Roof {
    pub kind: RoofKind,
    /// Apex above the eave (cone, pyramid, gable).
    #[serde(default)]
    pub height_m: f64,
    /// Eave overhang (m).
    #[serde(default)]
    pub overhang_m: f64,
    #[serde(default = "d_roof_mat")]
    pub material: String,
}

fn d_roof_mat() -> String {
    "roof".into()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoofKind {
    Cone,
    Pyramid,
    Gable,
    Hip,
    /// Flat behind a crenellated parapet.
    Crenellated,
    /// Cantilevered timber hoarding gallery around the tower crown with a pitched slate roof.
    Hoarding,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Gate {
    pub id: String,
    pub wall: String,
    /// Position along the wall: `edge + t`.
    pub at_edge: f64,
    /// Opening type (kind `gate`).
    pub opening: String,
    pub kind: GateKind,
    /// Gatehouse depth through the wall line, and width along it (m).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_m: Option<[f64; 2]>,
    /// Gatehouse masonry top above the walk (m).
    #[serde(default)]
    pub rise_m: f64,
    /// Flanking towers (one each side), when any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flankers: Option<Flankers>,
    /// The road that arrives here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub road: Option<String>,
    /// A portcullis groove in the passage.
    #[serde(default)]
    pub portcullis: bool,
    /// A drawbridge over a pit before the gate: `[length, depth]` (m).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawbridge_pit_m: Option<[f64; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roof: Option<Roof>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flag: Option<RoofFlag>,
}

/// Static roof-deck flag. Coordinates are those of the generated host piece.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoofFlag {
    pub at_xz_m: [f64; 2],
    pub pole_height_m: f64,
    /// Cloth fly and hoist, in metres.
    pub cloth_size_m: [f64; 2],
    /// Cloth extends from +X toward +Z as this angle increases.
    pub yaw_deg: f64,
    pub pole_material: String,
    pub cloth_material: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GateKind {
    Gatehouse,
    Gateway,
    Postern,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Flankers {
    pub shape: TowerShape,
    pub radius_m: f64,
    pub projection_m: f64,
    pub rise_m: f64,
    pub roof: Roof,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Building {
    pub id: String,
    /// Free role name (`keep`, `hall`, `chapel`, `house`, `stable`, ...): data, not code.
    pub role: String,
    pub ward: String,
    /// Footprint centre and yaw of the long axis (degrees, atan2(z, x)).
    pub at_m: [f64; 2],
    pub yaw_deg: f64,
    /// `[long, short]` (m).
    pub footprint_m: [f64; 2],
    /// Floor to eave or parapet walk (m).
    pub height_m: f64,
    pub roof: Roof,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parapet: Option<Parapet>,
    /// Backs onto this wall's inner face.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub against: Option<String>,
    /// The ward's highest ground (keeps, citadels).
    #[serde(default)]
    pub high_point: bool,
    #[serde(default)]
    pub openings: Vec<OpeningUse>,
    /// Buttress spacing along the long sides (0 = none).
    #[serde(default)]
    pub buttress_spacing_m: f64,
    /// Plan shape: `rect` (default) or `round` (a round donjon; `footprint_m` = [diameter, diameter]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<String>,
    /// Corbelled corner turrets at the parapet (keeps, gate towers).
    #[serde(default)]
    pub bartizans: u32,
    /// A round stair turret on one corner, rising above the parapet.
    #[serde(default)]
    pub stair_turret: bool,
    /// Chimney stacks along the ridge (halls, houses).
    #[serde(default)]
    pub chimneys: u32,
    /// Optional ridge spire / flèche (chapels, gate-towers).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spire: Option<Spire>,
    #[serde(default = "d_stone")]
    pub material: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ground_m: Option<f64>,
    /// Exterior cantilevered covered timber gallery along one face.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gallery: Option<BuildingGallery>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flag: Option<RoofFlag>,
}

/// A slender roof spire / flèche (e.g. on a castle chapel ridge).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spire {
    /// Spire cone height above its belfry or ridge base (m).
    pub height_m: f64,
    /// Base radius of the spire / belfry (m).
    #[serde(default = "d_spire_r")]
    pub radius_m: f64,
    /// Optional octagonal belfry/lantern stage beneath the spire cone (m).
    #[serde(default)]
    pub belfry_height_m: f64,
    /// Offset along the building's local +X ridge axis from centre (m).
    #[serde(default)]
    pub offset_x_m: f64,
    #[serde(default = "d_roof_mat")]
    pub material: String,
}

fn d_spire_r() -> f64 {
    0.9
}

/// A named surface anchor in the plan (e.g. a dragon landing platform on the keep top).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanAnchor {
    pub id: String,
    /// Host building or tower id; when set, `agf arch resolve` computes `position_m` on its top.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<String>,
    /// Local offset `[x, y, z]` (m) in the host building frame relative to the top platform centre.
    #[serde(default)]
    pub local_offset_m: [f64; 3],
    /// Resolved world position `[x, y, z]` (m).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position_m: Option<[f64; 3]>,
    /// Surface normal (unit vector, default `[0, 1, 0]`).
    #[serde(default = "d_up")]
    pub up: [f64; 3],
    /// Preferred facing yaw in degrees.
    #[serde(default)]
    pub yaw_deg: f64,
    /// Clear usable standing/landing rectangle `[long_m, short_m]` (m).
    pub usable_size_m: [f64; 2],
    /// Minimum required clear rectangle `[min_a, min_b]` (m) enforced by the lint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_usable_size_m: Option<[f64; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

fn d_up() -> [f64; 3] {
    [0.0, 1.0, 0.0]
}

fn d_stone() -> String {
    "stone".into()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpeningUse {
    pub opening: String,
    /// `front` (+short axis side), `back`, `left`, `right`.
    pub face: String,
    pub count: u32,
    /// Storey the openings serve (sill above that floor), floor height `storey * storey_m`.
    #[serde(default)]
    pub storey: u32,
    #[serde(default = "d_storey")]
    pub storey_m: f64,
    /// Override `OpeningType.shutters` for this opening group.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shutters: Option<bool>,
}

fn d_storey() -> f64 {
    4.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Road {
    pub id: String,
    pub points_m: Vec<[f64; 2]>,
    pub width_m: f64,
    /// Steepest grade the road may take (degrees); the site stamp and the lint use it.
    #[serde(default = "d_grade")]
    pub max_grade_deg: f64,
    /// Resolved: `[arc length, ground]` every 2 m along the road.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_m: Option<Vec<[f64; 2]>>,
}

fn d_grade() -> f64 {
    11.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ditch {
    pub id: String,
    pub points_m: Vec<[f64; 2]>,
    pub width_m: f64,
    /// Depth below the lower rim (m).
    pub depth_m: f64,
}

/// A tower windmill: tapered masonry tower, conical cap, lattice sails (static pose).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Windmill {
    pub id: String,
    pub at_m: [f64; 2],
    /// Direction the sails face (degrees, atan2(z, x) of the facing direction).
    pub facing_deg: f64,
    /// Tower radius at the foot and at the cap, and masonry height (m).
    pub radius_m: [f64; 2],
    pub height_m: f64,
    pub cap: Roof,
    pub sails: Sails,
    #[serde(default = "d_stone")]
    pub material: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ground_m: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sails {
    pub count: u32,
    /// From the hub to the sail tip (m).
    pub length_m: f64,
    /// Lattice width (m).
    pub width_m: f64,
    /// Cross bars per sail (the lattice), rails along it.
    pub bars: u32,
    /// Rotation of the sail cross about the hub (degrees; 45 = X shape).
    pub angle_deg: f64,
    #[serde(default = "d_timber")]
    pub material: String,
}

fn d_timber() -> String {
    "timber".into()
}

/// Design thresholds of the lint. Defaults follow period practice (flanking range of a bow,
/// human body sizes); a plan may tighten or relax them with a reason in `source`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct PlanRules {
    /// Longest curtain between flanking towers (m).
    pub max_run_m: f64,
    /// A vertex turning more than this needs a tower (degrees).
    pub corner_deg: f64,
    /// A tower's centre may sit this far off its wall line, as a share of its radius.
    pub tower_line_share: f64,
    /// Seams between pieces: largest gap and deepest overlap of a wall end into a tower (m).
    pub max_gap_m: f64,
    pub max_embed_m: f64,
    /// Texel density spread allowed across pieces of one material (p95 / p5).
    pub texel_spread: f64,
    /// Highest a piece's base may sit above the ground under it (m).
    pub max_float_m: f64,
    /// Apply the fortification rules (`arch_fortress`): tiers step up toward the keep, staggered
    /// gates, approach under the walls, flanking towers, proportions, functional buildings, roof
    /// by type, gatehouse features. Off for plans that are not castles (town walls, houses).
    pub fortress: bool,
    /// Perspective silhouette rules evaluated across showcase cameras (`arch_silhouette`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub silhouette: Option<SilhouetteRules>,
}

/// Data-driven silhouette rules evaluated from showcase cameras (`arch_silhouette`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct SilhouetteRules {
    /// World camera names to evaluate (e.g. concept, approach, aerial, dragon orbit).
    pub cameras: Vec<String>,
    /// Minimum number of distinct height tiers readable in the silhouette.
    pub min_tiers: usize,
    /// Maximum share of the castle's visible screen height covered by the front curtain wall.
    pub max_front_wall_height_share: f64,
    /// Minimum fraction of middle/inner buildings and towers visible above the front curtain.
    pub min_behind_visible_share: f64,
    /// Maximum horizontal flat skyline run as a fraction of the castle's screen width.
    pub max_flat_skyline_share: f64,
    /// Minimum standard deviation of normalized skyline height along the silhouette.
    pub min_skyline_std: f64,
    /// Maximum share of total castle screen area filled by any single curtain wall edge.
    pub max_single_wall_area_share: f64,
    /// Require the keep to be the highest point and off-centre on the primary showcase views.
    pub keep_off_centre: bool,
}

impl Default for SilhouetteRules {
    fn default() -> Self {
        Self {
            cameras: Vec::new(),
            min_tiers: 4,
            max_front_wall_height_share: 0.35,
            min_behind_visible_share: 0.50,
            max_flat_skyline_share: 0.15,
            min_skyline_std: 0.08,
            max_single_wall_area_share: 0.50,
            keep_off_centre: true,
        }
    }
}

impl Default for PlanRules {
    fn default() -> Self {
        Self {
            max_run_m: 45.0,
            corner_deg: 35.0,
            tower_line_share: 1.0,
            max_gap_m: 0.02,
            max_embed_m: 2.5,
            texel_spread: 1.3,
            max_float_m: 0.02,
            fortress: false,
            silhouette: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Resolved {
    pub world: String,
    pub sampler: String,
}

// ---------------------------------------------------------------------------------------------
// Loading and semantic checks
// ---------------------------------------------------------------------------------------------

/// Decode a plan from caller-provided JSON bytes.
pub fn from_bytes(bytes: &[u8]) -> Result<ArchPlan> {
    from_value(serde_json::from_slice(bytes).context("decode arch plan JSON")?)
}

pub fn from_value(v: Value) -> Result<ArchPlan> {
    validate_value(&v)?;
    let plan: ArchPlan = serde_json::from_value(v).context("decode arch plan")?;
    validate(&plan)?;
    Ok(plan)
}

pub fn validate_value(v: &Value) -> Result<()> {
    let schema = serde_json::from_str(include_str!(
        "../../../schemas/rge-arch-plan-v0.1.schema.json"
    )).context("decode bundled arch plan schema")?;
    let validator = jsonschema::options().build(&schema).context("compile bundled arch plan schema")?;
    let errors: Vec<String> = validator.iter_errors(v).take(5).map(|e| format!("{} (at {})", e, e.instance_path())).collect();
    if !errors.is_empty() {
        bail!("arch plan schema mismatch: {}", errors.join("; "));
    }
    ensure!(v["schema"] == ARCH_PLAN_SCHEMA, "unsupported arch plan schema {}", v["schema"]);
    Ok(())
}

fn validate_flag(p: &ArchPlan, id: &str, f: &RoofFlag, x: [f64; 2], z: [f64; 2]) -> Result<()> {
    let [fx, fz] = f.at_xz_m;
    let [fly, hoist] = f.cloth_size_m;
    ensure!(fx >= x[0] + 0.08 && fx <= x[1] - 0.08 && fz >= z[0] + 0.08 && fz <= z[1] - 0.08,
        "`{id}`: flagpole must be on the roof deck");
    // The static fold sags by up to 12% of hoist; even its free end stays above the deck.
    ensure!(f.pole_height_m > 0.15 && fly > 0.0 && hoist > 0.0 && 1.12 * hoist <= f.pole_height_m - 0.15 && f.yaw_deg.is_finite(),
        "`{id}`: invalid flag dimensions or yaw");
    ensure!(p.materials.contains_key(&f.pole_material) && p.materials.contains_key(&f.cloth_material),
        "`{id}`: unknown flag material");
    Ok(())
}

/// References resolve and indices are in range (the lint judges design, this judges wiring).
pub fn validate(p: &ArchPlan) -> Result<()> {
    let mut ids = std::collections::HashSet::new();
    let mut uniq = |id: &str| -> Result<()> {
        ensure!(ids.insert(id.to_owned()), "duplicate id `{id}`");
        Ok(())
    };
    for w in &p.walls {
        uniq(&w.id)?;
        ensure!(p.profiles.contains_key(&w.profile), "wall `{}`: unknown profile `{}`", w.id, w.profile);
        ensure!(w.points_m.len() >= 2, "wall `{}` needs at least two points", w.id);
        let edges = edge_count(w);
        if let Some(walk) = &w.walk_m {
            ensure!(walk.len() == edges, "wall `{}`: walk_m has {} values for {} edges", w.id, walk.len(), edges);
        }
        if let Some(g) = &w.ground_m {
            ensure!(g.len() == w.points_m.len(), "wall `{}`: ground_m length", w.id);
        }
        for &s in &w.stairs {
            ensure!(s < w.points_m.len(), "wall `{}`: stair vertex {s} out of range", w.id);
        }
        for &a in &w.access {
            ensure!(a >= 0.0 && a <= edges as f64, "wall `{}`: access {a} out of range", w.id);
        }
        let pr = &p.profiles[&w.profile];
        if let Some(hes) = &w.hoarding_edges {
            if !hes.is_empty() {
                ensure!(pr.hoarding.is_some(), "wall `{}`: hoarding_edges requires profile `{}` to define hoarding", w.id, w.profile);
            }
            for &e in hes {
                ensure!(e < edges, "wall `{}`: hoarding_edges entry {e} out of range ({edges} edges)", w.id);
            }
        }
        if let Some(ges) = &w.gallery_edges {
            if !ges.is_empty() {
                ensure!(pr.gallery.is_some(), "wall `{}`: gallery_edges requires profile `{}` to define gallery", w.id, w.profile);
            }
            for &e in ges {
                ensure!(e < edges, "wall `{}`: gallery_edges entry {e} out of range ({edges} edges)", w.id);
            }
        }
    }
    for t in &p.towers {
        uniq(&t.id)?;
        ensure!(p.profiles.contains_key(&t.profile), "tower `{}`: unknown profile `{}`", t.id, t.profile);
        match &t.wall {
            Some(wid) => {
                let w = wall(p, wid).with_context(|| format!("tower `{}`: unknown wall `{wid}`", t.id))?;
                match (t.at_vertex, t.at_edge) {
                    (Some(v), None) => ensure!(v < w.points_m.len(), "tower `{}`: vertex {v} out of range", t.id),
                    (None, Some(e)) => ensure!(e >= 0.0 && e <= edge_count(w) as f64, "tower `{}`: at_edge {e} out of range", t.id),
                    _ => bail!("tower `{}`: a wall tower needs exactly one of at_vertex / at_edge", t.id),
                }
            }
            None => ensure!(t.at_m.is_some(), "tower `{}`: free-standing towers need at_m", t.id),
        }
        ensure!(t.radius_m > 0.0, "tower `{}`: radius must be positive", t.id);
    }
    for g in &p.gates {
        uniq(&g.id)?;
        let w = wall(p, &g.wall).with_context(|| format!("gate `{}`: unknown wall `{}`", g.id, g.wall))?;
        ensure!(g.at_edge >= 0.0 && g.at_edge <= edge_count(w) as f64, "gate `{}`: at_edge out of range", g.id);
        let o = p.openings.get(&g.opening).with_context(|| format!("gate `{}`: unknown opening `{}`", g.id, g.opening))?;
        // A postern is a door in the curtain; other gates take a gate opening.
        let ok = o.kind == OpeningKind::Gate || (g.kind == GateKind::Postern && o.kind == OpeningKind::Door);
        ensure!(ok, "gate `{}`: opening `{}` is not a gate", g.id, g.opening);
        if let Some(r) = &g.road {
            ensure!(p.roads.iter().any(|x| &x.id == r), "gate `{}`: unknown road `{r}`", g.id);
        }
        if let Some(f) = &g.flag {
            ensure!(g.roof.as_ref().is_none_or(|r| r.kind == RoofKind::Crenellated),
                "gate `{}`: a flag requires a flat roof deck", g.id);
            let [depth, width] = crate::arch_kit::gate_block(p, g);
            validate_flag(p, &g.id, f, [-width / 2.0, width / 2.0], [-0.6, depth - 0.6])?;
        }
    }
    for wd in &p.wards {
        uniq(&wd.id)?;
        ensure!(wall(p, &wd.wall).is_some(), "ward `{}`: unknown wall `{}`", wd.id, wd.wall);
        if let Some(i) = &wd.inside {
            ensure!(p.wards.iter().any(|x| &x.id == i), "ward `{}`: unknown enclosing ward `{i}`", wd.id);
        }
    }
    for b in &p.buildings {
        uniq(&b.id)?;
        if let Some(f) = &b.flag {
            ensure!(b.role != "well" && b.parapet.is_some() && b.roof.kind == RoofKind::Crenellated,
                "building `{}`: a flag requires a flat crenellated roof deck", b.id);
            let [hx, hz] = b.footprint_m.map(|m| m / 2.0);
            validate_flag(p, &b.id, f, [-hx, hx], [-hz, hz])?;
        }
        ensure!(p.wards.iter().any(|w| w.id == b.ward), "building `{}`: unknown ward `{}`", b.id, b.ward);
        if let Some(a) = &b.against {
            ensure!(wall(p, a).is_some(), "building `{}`: unknown wall `{a}`", b.id);
        }
        for o in &b.openings {
            ensure!(p.openings.contains_key(&o.opening), "building `{}`: unknown opening `{}`", b.id, o.opening);
            ensure!(matches!(o.face.as_str(), "front" | "back" | "left" | "right"), "building `{}`: face `{}`", b.id, o.face);
        }
        ensure!(p.materials.contains_key(&b.material), "building `{}`: unknown material `{}`", b.id, b.material);
        if let Some(sp) = &b.spire {
            ensure!(sp.height_m > 0.0 && sp.radius_m > 0.0, "building `{}`: spire dimensions must be positive", b.id);
            ensure!(p.materials.contains_key(&sp.material), "building `{}`: unknown spire material `{}`", b.id, sp.material);
        }
    }
    for a in &p.anchors {
        uniq(&a.id)?;
        ensure!(a.usable_size_m[0] > 0.0 && a.usable_size_m[1] > 0.0, "anchor `{}`: usable_size_m must be positive", a.id);
        if let Some(m) = a.min_usable_size_m {
            ensure!(m[0] > 0.0 && m[1] > 0.0, "anchor `{}`: min_usable_size_m must be positive", a.id);
        }
        let ulen = (a.up[0] * a.up[0] + a.up[1] * a.up[1] + a.up[2] * a.up[2]).sqrt();
        ensure!(ulen > 1e-6, "anchor `{}`: up vector must be non-zero", a.id);
        if let Some(host) = &a.on {
            ensure!(
                p.buildings.iter().any(|b| &b.id == host) || p.towers.iter().any(|t| &t.id == host),
                "anchor `{}`: unknown host `{host}`",
                a.id
            );
        }
    }
    for r in &p.roads {
        uniq(&r.id)?;
    }
    for m in &p.windmills {
        uniq(&m.id)?;
        ensure!(p.materials.contains_key(&m.material) && p.materials.contains_key(&m.sails.material), "windmill `{}`: unknown material", m.id);
    }
    for (n, pr) in &p.profiles {
        ensure!(p.materials.contains_key(&pr.material), "profile `{n}`: unknown material `{}`", pr.material);
        if let Some(t) = &pr.trim {
            ensure!(p.materials.contains_key(t), "profile `{n}`: unknown trim `{t}`", t = t);
        }
        if let Some(r) = &pr.inner_rail {
            let corbel = pr.corbels_m.map_or(0.0, |c| c[2]);
            ensure!(pr.construction != Construction::Palisade
                && pr.parapet.as_ref().is_some_and(|pa| pr.thickness_m - (pa.thickness_m - corbel).max(0.0) - INNER_RAIL_DEPTH_M >= 1.0),
                "profile `{n}`: inner_rail requires a masonry wall-walk with at least 1 m clear width");
            ensure!(r.height_m >= 0.5 && r.post_spacing_m >= INNER_RAIL_DEPTH_M,
                "profile `{n}`: inner_rail height or post spacing is too small");
            ensure!(p.materials.contains_key(&r.material),
                "profile `{n}`: unknown inner_rail material `{}`", r.material);
        }
    }
    let roofs = p.towers.iter().map(|t| &t.roof).chain(p.buildings.iter().map(|b| &b.roof)).chain(p.gates.iter().filter_map(|g| g.roof.as_ref()));
    for r in roofs {
        ensure!(r.kind == RoofKind::Crenellated || p.materials.contains_key(&r.material), "roof material `{}` is not a slot", r.material);
    }
    ensure!(p.materials.len() <= 6, "a plan shares at most six materials (has {})", p.materials.len());
    Ok(())
}

pub fn wall<'a>(p: &'a ArchPlan, id: &str) -> Option<&'a WallRun> {
    p.walls.iter().find(|w| w.id == id)
}

pub fn edge_count(w: &WallRun) -> usize {
    if w.closed { w.points_m.len() } else { w.points_m.len() - 1 }
}

/// Endpoints of edge `e` (wrapping on closed walls).
pub fn edge(w: &WallRun, e: usize) -> ([f64; 2], [f64; 2]) {
    let n = w.points_m.len();
    (w.points_m[e % n], w.points_m[(e + 1) % n])
}

/// Point at `edge + t` along a wall.
pub fn along(w: &WallRun, at: f64) -> [f64; 2] {
    let e = (at.floor() as usize).min(edge_count(w) - 1);
    let t = at - e as f64;
    let (a, b) = edge(w, e);
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

/// Plan position of a tower. A wall tower stands on its wall's outer-face line, moved outward
/// by `projection_m - radius_m` (projection = radius puts the centre on the line); at a vertex
/// the outward direction is the bisector of the two edges.
pub fn tower_at(p: &ArchPlan, t: &Tower) -> [f64; 2] {
    let Some(w) = t.wall.as_deref().and_then(|id| wall(p, id)) else { return t.at_m.unwrap_or([0.0; 2]) };
    let edges = edge_count(w);
    let (base, n) = match (t.at_vertex, t.at_edge) {
        (Some(v), _) => {
            let mut ns = Vec::new();
            if w.closed || v > 0 {
                ns.push(inward(w, (v + edges - 1) % edges));
            }
            if w.closed || v < w.points_m.len() - 1 {
                ns.push(inward(w, v % edges));
            }
            let s = ns.iter().fold([0.0, 0.0], |a, b| [a[0] + b[0], a[1] + b[1]]);
            let l = (s[0] * s[0] + s[1] * s[1]).sqrt().max(1e-9);
            (w.points_m[v], [s[0] / l, s[1] / l])
        }
        (None, Some(a)) => (along(w, a), inward(w, (a.floor() as usize).min(edges - 1))),
        _ => return t.at_m.unwrap_or([0.0; 2]),
    };
    let out = t.projection_m - t.radius_m;
    [base[0] - n[0] * out, base[1] - n[1] * out]
}

/// Unit normal of edge `e` pointing into the ward.
pub fn inward(w: &WallRun, e: usize) -> [f64; 2] {
    let (a, b) = edge(w, e);
    let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
    let l = (dx * dx + dz * dz).sqrt().max(1e-9);
    // Left of the walking direction in the x/z plane (z "down" on a plan drawn x right).
    let left = [dz / l, -dx / l];
    match w.inside {
        Side::Left => left,
        Side::Right => [-left[0], -left[1]],
    }
}

/// Fill in the ground fields from `ground(x, z)`: per wall vertex and per-edge minimum (sampled
/// every 0.5 m), tower and building bases (lowest ground under their footprint), and wall-walk
/// levels where the author left them out (edge's highest ground plus the profile height,
/// rounded up to 0.25 m).
pub fn resolve(p: &mut ArchPlan, ground: &dyn Fn(f64, f64) -> f64, world: &str) {
    let profiles = p.profiles.clone();
    for w in &mut p.walls {
        let g: Vec<f64> = w.points_m.iter().map(|q| r3(ground(q[0], q[1]))).collect();
        let edges = edge_count(w);
        let mut mins = Vec::with_capacity(edges);
        let mut maxs = Vec::with_capacity(edges);
        for e in 0..edges {
            let (a, b) = edge(w, e);
            let len = dist(a, b);
            let n = (len / 0.5).ceil().max(1.0) as usize;
            let (mut lo, mut hi) = (f64::MAX, f64::MIN);
            for k in 0..=n {
                let t = k as f64 / n as f64;
                let h = ground(a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t);
                lo = lo.min(h);
                hi = hi.max(h);
            }
            mins.push(r3(lo));
            maxs.push(hi);
        }
        if w.walk_m.is_none() {
            let h = profiles.get(&w.profile).map_or(6.0, |pr| pr.height_m);
            w.walk_m = Some(maxs.iter().map(|m| ((m + h) * 4.0).ceil() / 4.0).collect());
        }
        w.ground_m = Some(g);
        w.edge_ground_min_m = Some(mins);
    }
    let towers: Vec<([f64; 2], f64)> = p.towers.iter().map(|t| (tower_at(p, t), t.radius_m)).collect();
    for (t, (c, r)) in p.towers.iter_mut().zip(towers) {
        t.ground_m = Some(r3(footprint_min(ground, c, r)));
    }
    for b in &mut p.buildings {
        let r = 0.5 * (b.footprint_m[0].powi(2) + b.footprint_m[1].powi(2)).sqrt();
        b.ground_m = Some(r3(footprint_min(ground, b.at_m, r)));
    }
    let snapshot = p.clone();
    for a in &mut p.anchors {
        if a.on.is_some()
            && let Some(pos) = anchor_world_pos(&snapshot, a)
        {
            a.position_m = Some(pos);
        }
    }
    for m in &mut p.windmills {
        m.ground_m = Some(r3(footprint_min(ground, m.at_m, m.radius_m[0])));
    }
    for r in &mut p.roads {
        let mut prof = Vec::new();
        let mut s0 = 0.0;
        for w in r.points_m.windows(2) {
            let len = dist(w[0], w[1]);
            let n = (len / 2.0).ceil().max(1.0) as usize;
            for k in 0..n {
                let t = k as f64 / n as f64;
                prof.push([r3(s0 + len * t), r3(ground(w[0][0] + (w[1][0] - w[0][0]) * t, w[0][1] + (w[1][1] - w[0][1]) * t))]);
            }
            s0 += len;
        }
        if let Some(l) = r.points_m.last() {
            prof.push([r3(s0), r3(ground(l[0], l[1]))]);
        }
        r.profile_m = Some(prof);
    }
    p.resolved = Some(Resolved { world: world.to_owned(), sampler: "agf_client::world_builder::ground_sampler".into() });
}

fn footprint_min(ground: &dyn Fn(f64, f64) -> f64, c: [f64; 2], r: f64) -> f64 {
    let mut lo = ground(c[0], c[1]);
    for ring in [0.5, 1.0] {
        for k in 0..16 {
            let a = k as f64 / 16.0 * std::f64::consts::TAU;
            lo = lo.min(ground(c[0] + a.cos() * r * ring, c[1] + a.sin() * r * ring));
        }
    }
    lo
}

pub fn dist(a: [f64; 2], b: [f64; 2]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

fn r3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

/// World position `[x, y, z]` of a `PlanAnchor` on its resolved host building or tower,
/// falling back to `a.position_m` when unhosted or unresolved.
pub fn anchor_world_pos(p: &ArchPlan, a: &PlanAnchor) -> Option<[f64; 3]> {
    if let Some(host) = &a.on {
        if let Some(b) = p.buildings.iter().find(|b| &b.id == host) {
            let g = b.ground_m.or_else(|| p.wards.iter().find(|wd| wd.id == b.ward).and_then(|wd| wd.level_m))?;
            let base_y = (g * 2.0).floor() / 2.0;
            let bh = ((b.height_m + (g - base_y)) * 2.0 - 1e-9).ceil() / 2.0;
            let deck_y = base_y + bh + if b.parapet.is_some() { 0.25 } else { 0.0 };
            let ang = b.yaw_deg.to_radians();
            let (c, s) = (ang.cos(), ang.sin());
            let [lx, ly, lz] = a.local_offset_m;
            let wx = b.at_m[0] + lx * c - lz * s;
            let wz = b.at_m[1] + lx * s + lz * c;
            return Some([r3(wx), r3(deck_y + ly), r3(wz)]);
        }
        if let Some(t) = p.towers.iter().find(|t| &t.id == host) {
            let c = tower_at(p, t);
            let mut walk = f64::MIN;
            if let Some(w) = t.wall.as_deref().and_then(|id| wall(p, id)) {
                let ward_lvl = p.wards.iter().find(|wd| wd.wall == w.id).and_then(|wd| wd.level_m).unwrap_or(0.0);
                if let Some(wk) = &w.walk_m {
                    let edges = edge_count(w);
                    let adj: Vec<usize> = match (t.at_vertex, t.at_edge) {
                        (Some(v), _) => [(v + edges - 1) % edges, v % edges].into_iter().filter(|e| *e < edges && (w.closed || (*e + 1 == v || *e == v))).collect(),
                        (_, Some(at)) => vec![(at.floor() as usize).min(edges - 1)],
                        _ => vec![],
                    };
                    for e in adj {
                        walk = walk.max(wk[e]);
                    }
                } else {
                    walk = ward_lvl + p.profiles.get(&w.profile).map_or(8.0, |wp| wp.height_m);
                }
            }
            if walk == f64::MIN {
                walk = t.ground_m? + p.profiles.get(&t.profile).map_or(8.0, |pr| pr.height_m);
            }
            let deck_y = walk + t.rise_m;
            let [lx, ly, lz] = a.local_offset_m;
            return Some([r3(c[0] + lx), r3(deck_y + ly), r3(c[1] + lz)]);
        }
    }
    a.position_m
}

/// Pretty JSON with the document's field order.
pub fn to_json(p: &ArchPlan) -> Result<String> {
    Ok(serde_json::to_string_pretty(p)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{arch_kit::TOWER_RADIUS_TIERS_M, arch_lint::lint_plan};
    use std::path::Path;

    #[test]
    fn arch_plan_examples_parse_validate_and_pass_plan_lint() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
        let mut count = 0;
        let mut errors = Vec::new();
        for (dir, suffix) in [("arch", ".arch.json"), ("compounds", ".plan.json")] {
            let mut paths = std::fs::read_dir(root.join(dir))?
                .map(|entry| entry.map(|e| e.path()))
                .collect::<std::io::Result<Vec<_>>>()?;
            paths.sort();
            for path in paths {
                if !path.file_name().and_then(|name| name.to_str()).is_some_and(|name| name.ends_with(suffix)) {
                    continue;
                }
                let raw: Value = serde_json::from_slice(&std::fs::read(&path)?)
                    .with_context(|| format!("decode {}", path.display()))?;
                if dir == "compounds" && raw["schema"] != ARCH_PLAN_SCHEMA {
                    continue;
                }
                count += 1;
                let check = || -> Result<()> {
                    let plan = from_value(raw)?;
                    // Check the serialized defaults and nested fields too, not only the input.
                    let serialized = serde_json::to_value(&plan)?;
                    validate_value(&serialized)?;
                    ensure!(serde_json::from_value::<ArchPlan>(serialized)? == plan, "serde round trip");
                    let report = lint_plan(&plan, &TOWER_RADIUS_TIERS_M);
                    let failed: Vec<_> = report.checks.iter().filter(|c| c.status == "fail").collect();
                    ensure!(failed.is_empty(), "plan lint failed: {failed:#?}");
                    Ok(())
                };
                if let Err(error) = check() {
                    errors.push(format!("{}: {error:#}", path.display()));
                }
            }
        }
        ensure!(count > 0, "no arch plan examples found");
        ensure!(errors.is_empty(), "{}", errors.join("\n"));
        println!("{count} architecture plan examples passed schema, serde round trip and plan lint");
        Ok(())
    }

    #[test]
    fn arch_plan_schema_and_serde_reject_unknown_root_and_nested_fields() -> Result<()> {
        let raw: Value = serde_json::from_str(include_str!(
            "../../../examples/arch/s02-roof-and-landing.arch.json",
        ))?;
        for ptr in ["", "/profiles/outer", "/buildings/0/roof", "/anchors/0"] {
            let mut modified = raw.clone();
            modified.pointer_mut(ptr).unwrap()["unexpected_field"] = Value::Bool(true);
            let error = validate_value(&modified).unwrap_err().to_string();
            assert!(error.contains("unexpected_field"), "{ptr}: {error}");
            let error = serde_json::from_value::<ArchPlan>(modified).unwrap_err().to_string();
            assert!(error.contains("unknown field `unexpected_field`"), "{ptr}: {error}");
        }
        Ok(())
    }
}
