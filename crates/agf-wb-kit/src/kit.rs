//! Modular building kits (`rge-kit/0.1`, `assets/kits/<id>.kit.json`).
//!
//! A kit is data: procedural piece profiles and sections (beams, infill panels, stone courses,
//! thatch, roof tiles, openings, jetties, chimneys, crenellations, buttresses, eaves, banners)
//! that reference PBR library roles, plus an `assembly` table naming which piece plays which part
//! of a building and `framing` rules for timber walls. The generator in [`crate::kit_build`]
//! assembles a building from a kit, a [`BuildingForm`] (footprint, floors, roof, towers…) and the
//! existing [`crate::building_style::BuildingStyle`]. Nothing here is specific to a scene.
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub const KIT_SCHEMA: &str = "rge-kit/0.1";
pub const KIT_OVERRIDE_SCHEMA: &str = "rge-kit-override/0.1";

fn one3() -> [f32; 3] {
    [1.0; 3]
}
fn d_rough() -> f32 {
    0.85
}
fn d_one() -> u32 {
    1
}

/// A surface the kit pieces reference by name. `role` binds a scanned PBR library set (UVs are in
/// metres and rescaled to the scan's tile size); without the library `color` is used.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KitMaterial {
    /// PBR library role (`mat:*`); an overlay library (`AGF_PBR_OVERLAY`) can rebind it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// PBR library set id; takes precedence over `role` (generated sets, trim sheets, cut-outs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set: Option<String>,
    /// Strength of the scanned set's baked ambient occlusion (0 = ignore, 1 = full).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occlusion: Option<f32>,
    /// Alpha-test threshold for cut-out images (doors, windows, shutters on cards).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alpha_cutoff: Option<f32>,
    /// Linear albedo used without the library (and for role-less materials such as glass).
    pub color: [f32; 3],
    /// Multiplier on the scanned albedo.
    #[serde(default = "one3")]
    pub tint: [f32; 3],
    #[serde(default = "d_rough")]
    pub roughness: f32,
    #[serde(default)]
    pub metallic: f32,
    /// Linear emissive radiance (lit windows).
    #[serde(default)]
    pub emissive: [f32; 3],
    /// Number of tint variants pieces are spread over (per-piece colour variation).
    #[serde(default = "d_one")]
    pub variants: u32,
    /// Relative tint spread between the variants (0.1 = ±10 %).
    #[serde(default)]
    pub tint_jitter: f32,
    /// UV scale on the end faces of lintels and sills cut from this material (wood end grain is
    /// finer than its long grain, e.g. 0.4). Unset = 1.0: stone has no grain, and a smaller
    /// scale would map its blocks larger than the wall run's (texel lint).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_grain_scale: Option<f32>,
}

/// Linear member with a rectangular, chamfered section.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BeamPiece {
    pub material: String,
    /// `[width in the wall plane, depth along the wall normal]`.
    pub section_m: [f32; 2],
    #[serde(default)]
    pub chamfer_m: f32,
    /// Maximum random UV offset per member (m), so neighbouring members show different grain.
    #[serde(default)]
    pub uv_offset_m: f32,
    /// Maximum random grain rotation per member (degrees).
    #[serde(default)]
    pub uv_rotate_deg: f32,
    /// UV scale of the end faces (end grain reads finer than the long faces).
    #[serde(default = "d_end_grain")]
    pub end_grain_scale: f32,
    /// Trim-sheet strip tag (`trim.strips[].tag`): when the kit's trim material is available the
    /// member uses that strip, tiling along its length.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trim: Option<String>,
}
fn d_end_grain() -> f32 {
    0.35
}

/// Daub / plaster infill between frame members.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InfillPiece {
    pub material: String,
    pub thickness_m: f32,
    /// Panel face behind the member face (m).
    pub recess_m: f32,
    /// Irregular rounding of the panel edge into the members (m).
    #[serde(default)]
    pub edge_noise_m: f32,
    /// Width of the rounded edge band (m).
    #[serde(default = "d_band")]
    pub edge_band_m: f32,
    /// Outward pillowing of the panel centre (m).
    #[serde(default)]
    pub bulge_m: f32,
}
fn d_band() -> f32 {
    0.06
}

/// Masonry laid in courses of individual stones (`plinth_course`, `ashlar_course`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoursePiece {
    pub material: String,
    pub mortar_material: String,
    /// Course height range (m); a course ends at opening edges.
    pub course_height_m: [f32; 2],
    /// Stone length range (m).
    pub stone_length_m: [f32; 2],
    /// Stone depth (m), i.e. the wall skin thickness.
    pub depth_m: f32,
    pub mortar_width_m: f32,
    /// How far the mortar sits behind the stone face (m).
    pub mortar_depth_m: f32,
    /// Corner rounding as a fraction of the smallest half extent (0 = sharp, 1 = pebble).
    #[serde(default)]
    pub roundness: f32,
    /// Near-field geometric displacement of each stone face (m, capped per stone).
    #[serde(default)]
    pub displacement_m: f32,
    /// Random protrusion of each stone beyond the wall face (m).
    #[serde(default)]
    pub proud_jitter_m: f32,
    /// Random rotation of each stone about the wall normal (degrees).
    #[serde(default)]
    pub rotate_jitter_deg: f32,
    /// Maximum random UV offset per stone (m).
    #[serde(default)]
    pub uv_offset_m: f32,
    /// Corner stones (quoins) are this much longer than the course's stones.
    #[serde(default = "d_quoin")]
    pub quoin_scale: f32,
}
fn d_quoin() -> f32 {
    1.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThatchPiece {
    pub material: String,
    /// Total thickness at the eave (m).
    pub thickness_m: f32,
    /// Number of stacked courses (each a step of the roof surface).
    #[serde(default = "d_layers")]
    pub layers: u32,
    /// Length of the ragged eave fringe (m).
    #[serde(default)]
    pub eave_fringe_m: f32,
    /// Width of one fringe tuft (m).
    #[serde(default = "d_fringe_seg")]
    pub fringe_segment_m: f32,
    /// Radius of the ridge roll (m).
    #[serde(default)]
    pub ridge_roll_radius_m: f32,
    /// Width of the ridge cap band on each slope (m), 0 = none.
    #[serde(default)]
    pub ridge_cap_m: f32,
    /// Low-frequency surface swelling (m).
    #[serde(default)]
    pub bulge_m: f32,
}
fn d_layers() -> u32 {
    3
}
fn d_fringe_seg() -> f32 {
    0.16
}

/// Overlapping rows of tiles or slates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TilesPiece {
    pub material: String,
    /// `[width across the slope, length down the slope]`.
    pub tile_size_m: [f32; 2],
    pub thickness_m: f32,
    /// Fraction of a tile covered by the row above.
    pub overlap: f32,
    #[serde(default)]
    pub jitter_m: f32,
    #[serde(default)]
    pub jitter_deg: f32,
    /// Ridge and hip capping (half-round radius, m; 0 = flat ridge board).
    #[serde(default)]
    pub ridge_radius_m: f32,
    /// Material of the deck/soffit under the tiles (defaults to `material`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deck_material: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpeningKind {
    Door,
    Window,
    Slit,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LeafSpec {
    pub material: String,
    pub planks: u32,
    #[serde(default)]
    pub plank_gap_m: f32,
    pub thickness_m: f32,
    /// Horizontal battens across the outer face.
    #[serde(default)]
    pub ledges: u32,
    /// Strap hinges / ring (material name), none when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hardware_material: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShutterSpec {
    pub leaf: LeafSpec,
    /// Opening angle (degrees, 180 = folded flat against the wall).
    pub open_deg: f32,
    /// Fraction of windows that have shutters.
    pub probability: f32,
}

/// A real hole in the wall with reveal depth, frame, glazing or a plank leaf.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpeningPiece {
    pub kind: OpeningKind,
    /// `[width, height]` of the clear opening.
    pub size_m: [f32; 2],
    /// Bottom of the opening above the storey floor (doors: 0).
    #[serde(default)]
    pub sill_height_m: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame_material: Option<String>,
    /// `[width, depth]` of the inset frame members, mullions and transoms.
    #[serde(default)]
    pub frame_section_m: [f32; 2],
    /// Frame / leaf set back from the wall face (m); the reveal shows this depth.
    #[serde(default)]
    pub inset_m: f32,
    #[serde(default)]
    pub mullions: u32,
    #[serde(default)]
    pub transoms: u32,
    /// Diagonal lead cames over the glass at this spacing (m), 0 = none.
    #[serde(default)]
    pub came_spacing_m: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glass_material: Option<String>,
    /// Glass material of the lit windows and the fraction that are lit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lit_material: Option<String>,
    #[serde(default)]
    pub lit_fraction: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leaf: Option<LeafSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shutters: Option<ShutterSpec>,
    /// Projecting sill below the opening (material; size from `sill_m`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sill_material: Option<String>,
    /// `[height, projection]` of the sill (m).
    #[serde(default)]
    pub sill_m: [f32; 2],
    /// Lintel over the opening in masonry walls (material; height from `lintel_height_m`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lintel_material: Option<String>,
    #[serde(default)]
    pub lintel_height_m: f32,
    /// Inner widening of the reveal (arrow slits), m on each side at the back of the wall.
    #[serde(default)]
    pub splay_m: f32,
    /// Material seen through an unglazed opening (dark interior).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub void_material: Option<String>,
    /// Trim strips for the frame / door surround, the sill and the lintel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame_trim: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sill_trim: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lintel_trim: Option<String>,
    /// Cut-out image card set in the reveal instead of the built leaf / frame / glazing (used
    /// when its material is available; the opening keeps its real depth either way).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card: Option<CardSpec>,
    /// Lit interior behind the glass (windows): a shallow room box seen through translucent
    /// glass, lit per window seed and gated by time of day, plus a warm light spill outside.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interior: Option<InteriorSpec>,
}

fn d_room_depth() -> f32 {
    0.9
}
fn d_lit_sun() -> f32 {
    22.0
}

/// Interior light of a window (data, per kit opening).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InteriorSpec {
    /// Emissive room surface of lit windows (its `emissive` is the interior light colour × intensity).
    pub lit_material: String,
    /// Room surface of dark windows (and of lit ones while the gate is off).
    pub dark_material: String,
    /// Room depth behind the wall (m).
    #[serde(default = "d_room_depth")]
    pub depth_m: f32,
    /// Fraction of windows lit (chosen per window from the building seed).
    pub lit_fraction: f32,
    /// Lit only while the sun is lower than this (degrees): dusk, dawn and night, not bright day.
    #[serde(default = "d_lit_sun")]
    pub lit_below_sun_deg: f32,
    /// Warm light pool spilling out of lit windows onto the ground and wall.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spill: Option<SpillLight>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpillLight {
    pub color: [f32; 3],
    pub intensity: f32,
    pub range_m: f32,
    /// At most this many spill lights per building (lowest windows first).
    pub per_building: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CardMode {
    /// Alpha-tested quad.
    Alpha,
    /// Parallax card (the renderer has no parallax path yet: drawn as `alpha`, reported).
    Parallax,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CardSpec {
    /// Kit material holding the cut-out image (albedo with alpha).
    pub material: String,
    pub mode: CardMode,
    /// Shutter leaves as a card too (`shutters.leaf` stays the built fallback).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shutter_material: Option<String>,
    /// The shutter image holds both leaves side by side: the left leaf uses its left half.
    #[serde(default)]
    pub shutter_halves: bool,
    /// Also use the card for lit windows (default: lit windows keep the built frame so the
    /// lit room shows through).
    #[serde(default)]
    pub when_lit: bool,
}

/// One horizontal band of a trim sheet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrimStrip {
    pub index: u32,
    /// `[v0, v1]` of the band in the sheet (0 = top).
    pub v: [f32; 2],
    /// Semantic tag pieces name (`carved_beam`, `iron_strap`, `door_edge`, `sill`, ...).
    pub tag: String,
}

/// Trim sheet: one material whose bands tile along U.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrimSheet {
    pub material: String,
    /// Metres of member length per U repeat.
    pub u_repeat_m: f32,
    pub strips: Vec<TrimStrip>,
}

impl TrimSheet {
    pub fn strip(&self, tag: &str) -> Option<&TrimStrip> {
        self.strips.iter().find(|s| s.tag == tag)
    }
}

/// Upper-floor overhang carried on projecting joists.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JettyPiece {
    pub overhang_m: f32,
    /// Beam piece of the joists.
    pub joist: String,
    pub joist_spacing_m: f32,
    /// Material of the soffit boards between the joists.
    pub soffit_material: String,
    /// Knee braces under the jetty at the corner posts (beam piece), none when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bracket: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChimneyPlace {
    /// External stack against a gable wall, from the ground.
    Gable,
    /// Through the roof near the ridge.
    Ridge,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChimneyPiece {
    /// Course piece the stack is laid from.
    pub course: String,
    /// `[width, depth]` of the stack (m).
    pub section_m: [f32; 2],
    pub above_ridge_m: f32,
    pub place: ChimneyPlace,
    pub cap_material: String,
    #[serde(default)]
    pub pot_height_m: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrenellationPiece {
    /// Course piece of the parapet and merlons.
    pub course: String,
    pub parapet_height_m: f32,
    pub merlon_height_m: f32,
    pub merlon_width_m: f32,
    pub crenel_width_m: f32,
    /// Parapet wall thickness (m).
    pub thickness_m: f32,
    /// Coping stones on the merlons (material), none when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coping_material: Option<String>,
    /// Corbel table under a projecting parapet: projection (m), 0 = flush parapet.
    #[serde(default)]
    pub corbel_projection_m: f32,
    #[serde(default)]
    pub corbel_spacing_m: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ButtressPiece {
    pub material: String,
    pub width_m: f32,
    pub depth_m: f32,
    pub spacing_m: f32,
    /// Number of set-backs.
    pub steps: u32,
    /// Fraction of the wall height the buttress rises to.
    pub height_fraction: f32,
}

/// Rafter tails and brackets under deep eaves.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EavePiece {
    /// Beam piece of the rafter tails.
    pub rafter: String,
    pub spacing_m: f32,
    /// Diagonal bracket from the wall to each `bracket_every`-th rafter (beam piece).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bracket: Option<String>,
    #[serde(default = "d_one")]
    pub bracket_every: u32,
    /// Fascia board along the eave (beam piece).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fascia: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BannerPiece {
    pub material: String,
    pub size_m: [f32; 2],
    #[serde(default)]
    pub folds: f32,
    #[serde(default)]
    pub fold_depth_m: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rod_material: Option<String>,
}

/// One kit piece, tagged by `type`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Piece {
    Beam(BeamPiece),
    Brace(BeamPiece),
    InfillPanel(InfillPiece),
    PlinthCourse(CoursePiece),
    AshlarCourse(CoursePiece),
    Thatch(ThatchPiece),
    RoofTiles(TilesPiece),
    Opening(Box<OpeningPiece>),
    Jetty(JettyPiece),
    Chimney(ChimneyPiece),
    Crenellation(CrenellationPiece),
    Buttress(ButtressPiece),
    Eave(EavePiece),
    Banner(BannerPiece),
}

impl Piece {
    pub fn type_name(&self) -> &'static str {
        match self {
            Piece::Beam(_) => "beam",
            Piece::Brace(_) => "brace",
            Piece::InfillPanel(_) => "infill_panel",
            Piece::PlinthCourse(_) => "plinth_course",
            Piece::AshlarCourse(_) => "ashlar_course",
            Piece::Thatch(_) => "thatch",
            Piece::RoofTiles(_) => "roof_tiles",
            Piece::Opening(_) => "opening",
            Piece::Jetty(_) => "jetty",
            Piece::Chimney(_) => "chimney",
            Piece::Crenellation(_) => "crenellation",
            Piece::Buttress(_) => "buttress",
            Piece::Eave(_) => "eave",
            Piece::Banner(_) => "banner",
        }
    }

    fn materials(&self) -> Vec<&str> {
        let mut m: Vec<&str> = Vec::new();
        fn leaf<'a>(l: &'a LeafSpec, m: &mut Vec<&'a str>) {
            m.push(&l.material);
            if let Some(h) = &l.hardware_material {
                m.push(h);
            }
        }
        match self {
            Piece::Beam(b) | Piece::Brace(b) => m.push(&b.material),
            Piece::InfillPanel(p) => m.push(&p.material),
            Piece::PlinthCourse(c) | Piece::AshlarCourse(c) => {
                m.push(&c.material);
                m.push(&c.mortar_material);
            }
            Piece::Thatch(t) => m.push(&t.material),
            Piece::RoofTiles(t) => {
                m.push(&t.material);
                if let Some(d) = &t.deck_material {
                    m.push(d);
                }
            }
            Piece::Opening(o) => {
                for s in [
                    &o.frame_material,
                    &o.glass_material,
                    &o.lit_material,
                    &o.sill_material,
                    &o.lintel_material,
                    &o.void_material,
                ]
                .into_iter()
                .flatten()
                {
                    m.push(s);
                }
                if let Some(l) = &o.leaf {
                    leaf(l, &mut m);
                }
                if let Some(s) = &o.shutters {
                    leaf(&s.leaf, &mut m);
                }
                if let Some(i) = &o.interior {
                    m.push(&i.lit_material);
                    m.push(&i.dark_material);
                }
                if let Some(c) = &o.card {
                    m.push(&c.material);
                    if let Some(sm) = &c.shutter_material {
                        m.push(sm);
                    }
                }
            }
            Piece::Jetty(j) => m.push(&j.soffit_material),
            Piece::Chimney(c) => m.push(&c.cap_material),
            Piece::Crenellation(c) => {
                if let Some(x) = &c.coping_material {
                    m.push(x);
                }
            }
            Piece::Buttress(b) => m.push(&b.material),
            Piece::Eave(_) => {}
            Piece::Banner(b) => {
                m.push(&b.material);
                if let Some(r) = &b.rod_material {
                    m.push(r);
                }
            }
        }
        m
    }

    /// Other pieces this piece names.
    fn piece_refs(&self) -> Vec<(&str, &'static [&'static str])> {
        const BEAM: &[&str] = &["beam", "brace"];
        const COURSE: &[&str] = &["plinth_course", "ashlar_course"];
        let mut r = Vec::new();
        match self {
            Piece::Jetty(j) => {
                r.push((j.joist.as_str(), BEAM));
                if let Some(b) = &j.bracket {
                    r.push((b.as_str(), BEAM));
                }
            }
            Piece::Chimney(c) => r.push((c.course.as_str(), COURSE)),
            Piece::Crenellation(c) => r.push((c.course.as_str(), COURSE)),
            Piece::Eave(e) => {
                r.push((e.rafter.as_str(), BEAM));
                for b in [&e.bracket, &e.fascia].into_iter().flatten() {
                    r.push((b.as_str(), BEAM));
                }
            }
            _ => {}
        }
        r
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WallKind {
    /// Posts, rails, studs and braces with infill panels between them.
    #[default]
    TimberFrame,
    /// Coursed stone skin.
    Masonry,
}

/// Which piece plays which part of a building.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Assembly {
    /// Wall construction of the ground floor and (unless `upper_wall`) the upper floors.
    #[serde(default)]
    pub wall: WallKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upper_wall: Option<WallKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stud: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brace: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub infill: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub masonry: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plinth: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roof: Option<String>,
    /// Barge boards along the verges (beam piece).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub barge: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub door: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jetty: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chimney: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crenellation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buttress: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eave: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub banner: Option<String>,
    /// Course piece of tower drums (defaults to `masonry`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tower: Option<String>,
    /// Roof covering of tower cones (defaults to `roof`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tower_roof: Option<String>,
    /// Material of moss pads and mossy stones (used when `style.moss > 0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moss: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BracePattern {
    None,
    /// Rising to the right ( / ).
    Rising,
    /// Falling to the right ( \ ).
    Falling,
    /// Two braces meeting at the bay's top centre ( /\ ).
    Chevron,
    /// Saltire ( X ).
    Cross,
    /// Short knee braces in both top corners.
    Knee,
}

/// Timber framing rules applied per wall and storey.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Framing {
    /// Target post spacing (m); bays are equal between the corner posts.
    pub post_spacing_m: f32,
    /// Intermediate rail heights as fractions of the storey height.
    #[serde(default)]
    pub rail_levels: Vec<f32>,
    /// Vertical studs per bay (scaled by `style.timber_count_scale`).
    #[serde(default)]
    pub studs_per_bay: u32,
    /// Brace pattern per bay, cycled from a seeded start (bays with openings get none).
    #[serde(default)]
    pub brace_patterns: Vec<BracePattern>,
    /// Stud spacing in the gable triangles (m).
    #[serde(default = "d_gable_studs")]
    pub gable_stud_spacing_m: f32,
}
fn d_gable_studs() -> f32 {
    0.9
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoofType {
    Gable,
    Hip,
    Pyramid,
    /// Flat roof behind the crenellated parapet.
    Flat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TowerRoof {
    Cone,
    Crenellated,
}

/// A round tower placed in the building's local frame (from world data).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TowerForm {
    /// Centre `[x, z]` in building-local metres (+Z is the front).
    pub at_m: [f32; 2],
    pub radius_m: f32,
    pub height_m: f32,
    pub roof: TowerRoof,
    /// Cone height as a multiple of the radius.
    #[serde(default = "d_cone")]
    pub cone_ratio: f32,
}
fn d_cone() -> f32 {
    2.2
}

/// Curtain wall enclosure around the main block.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BaileyForm {
    pub footprint_m: [f32; 2],
    pub wall_height_m: f32,
    pub wall_thickness_m: f32,
    /// Main block centre offset `[x, z]` inside the bailey.
    #[serde(default)]
    pub keep_offset_m: [f32; 2],
    /// Gate in the front curtain `[width, height]`, none when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate_m: Option<[f32; 2]>,
}

/// The shape of one building. Every field is optional: kit `defaults` are overridden field by
/// field by the world file's `buildings[].form`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct BuildingForm {
    /// `[width along local X, depth along local Z]` of the ground floor (m). The door is on +Z.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub footprint_m: Option<[f32; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floors: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storey_height_m: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plinth_height_m: Option<f32>,
    /// Plinth/foundation continued below ground for sloped sites (m).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub foundation_depth_m: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roof: Option<RoofType>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roof_pitch_deg: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eave_overhang_m: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verge_overhang_m: Option<f32>,
    /// Jetty the upper floors over the front and back walls.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jetty: Option<bool>,
    /// Door position along the front wall from its centre (m).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub door_offset_m: Option<f32>,
    /// One window per this much wall length (m); 0 = none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_spacing_m: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chimney: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buttresses: Option<bool>,
    /// Banners hung on the front wall.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub banners: Option<u32>,
    /// Arrow slits per wall face (masonry).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slits_per_wall: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub towers: Option<Vec<TowerForm>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bailey: Option<BaileyForm>,
    /// Front door on the ground floor (default true); wall segments of a curtain set false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub door: Option<bool>,
}

impl BuildingForm {
    /// `self` with every field `over` sets replaced.
    pub fn merged(&self, over: &BuildingForm) -> BuildingForm {
        macro_rules! pick {
            ($($f:ident),*) => { BuildingForm { $($f: over.$f.clone().or_else(|| self.$f.clone())),* } };
        }
        pick!(
            footprint_m,
            floors,
            storey_height_m,
            plinth_height_m,
            foundation_depth_m,
            roof,
            roof_pitch_deg,
            eave_overhang_m,
            verge_overhang_m,
            jetty,
            door_offset_m,
            window_spacing_m,
            chimney,
            buttresses,
            banners,
            slits_per_wall,
            towers,
            bailey,
            door
        )
    }
}

/// Distances (m) at which an assembled building switches to its merged proxies.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KitLod {
    /// `[LOD0 -> LOD1, LOD1 -> LOD2]` switch distances.
    pub switch_m: [f32; 2],
}

impl Default for KitLod {
    fn default() -> Self {
        Self {
            switch_m: [40.0, 110.0],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Kit {
    pub schema: String,
    pub id: String,
    #[serde(default)]
    pub description: String,
    pub materials: BTreeMap<String, KitMaterial>,
    pub pieces: BTreeMap<String, Piece>,
    pub assembly: Assembly,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub framing: Option<Framing>,
    #[serde(default)]
    pub defaults: BuildingForm,
    #[serde(default)]
    pub lod: KitLod,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trim: Option<TrimSheet>,
}

impl Kit {
    pub fn piece(&self, id: &str) -> Result<&Piece> {
        self.pieces
            .get(id)
            .with_context(|| format!("kit `{}` has no piece `{id}`", self.id))
    }

    pub fn beam(&self, id: &str) -> Result<&BeamPiece> {
        match self.piece(id)? {
            Piece::Beam(b) | Piece::Brace(b) => Ok(b),
            p => bail!(
                "kit `{}` piece `{id}` is a {}, expected a beam",
                self.id,
                p.type_name()
            ),
        }
    }

    pub fn course(&self, id: &str) -> Result<&CoursePiece> {
        match self.piece(id)? {
            Piece::PlinthCourse(c) | Piece::AshlarCourse(c) => Ok(c),
            p => bail!(
                "kit `{}` piece `{id}` is a {}, expected a course",
                self.id,
                p.type_name()
            ),
        }
    }

    pub fn opening(&self, id: &str) -> Result<&OpeningPiece> {
        match self.piece(id)? {
            Piece::Opening(o) => Ok(o),
            p => bail!(
                "kit `{}` piece `{id}` is a {}, expected an opening",
                self.id,
                p.type_name()
            ),
        }
    }
}

fn positive(name: &str, v: f32) -> Result<()> {
    ensure!(v.is_finite() && v > 0.0, "{name} must be positive, got {v}");
    Ok(())
}

fn non_negative(name: &str, v: f32) -> Result<()> {
    ensure!(
        v.is_finite() && v >= 0.0,
        "{name} must be finite and non-negative, got {v}"
    );
    Ok(())
}

fn range(name: &str, r: [f32; 2]) -> Result<()> {
    positive(name, r[0])?;
    ensure!(
        r[1].is_finite() && r[1] >= r[0],
        "{name} range is inverted: {r:?}"
    );
    Ok(())
}

/// Semantic checks the JSON schema cannot express: references resolve, ranges are ordered,
/// sections fit their members.
pub fn validate(kit: &Kit) -> Result<()> {
    ensure!(
        kit.schema == KIT_SCHEMA,
        "unsupported kit schema `{}`",
        kit.schema
    );
    for (id, m) in &kit.materials {
        ensure!(
            m.color
                .iter()
                .chain(&m.tint)
                .chain(&m.emissive)
                .all(|v| v.is_finite() && *v >= 0.0),
            "material `{id}` colours must be non-negative"
        );
        ensure!(
            (0.0..=1.0).contains(&m.roughness) && (0.0..=1.0).contains(&m.metallic),
            "material `{id}` roughness/metallic must be in 0..=1"
        );
        ensure!(
            (1..=8).contains(&m.variants),
            "material `{id}` variants must be 1..=8"
        );
        ensure!(
            (0.0..=0.5).contains(&m.tint_jitter),
            "material `{id}` tint_jitter must be in 0..=0.5"
        );
    }
    for (id, p) in &kit.pieces {
        for m in p.materials() {
            ensure!(
                kit.materials.contains_key(m),
                "piece `{id}` references unknown material `{m}`"
            );
        }
        for (r, types) in p.piece_refs() {
            let t = kit
                .pieces
                .get(r)
                .with_context(|| format!("piece `{id}` references unknown piece `{r}`"))?
                .type_name();
            ensure!(
                types.contains(&t),
                "piece `{id}` references `{r}` ({t}), expected one of {types:?}"
            );
        }
        let n = |f: &str| format!("piece `{id}` {f}");
        match p {
            Piece::Beam(b) | Piece::Brace(b) => {
                positive(&n("section_m[0]"), b.section_m[0])?;
                positive(&n("section_m[1]"), b.section_m[1])?;
                ensure!(
                    b.chamfer_m >= 0.0 && b.chamfer_m < b.section_m[0].min(b.section_m[1]) * 0.5,
                    "{}",
                    n("chamfer_m must be below half the section")
                );
            }
            Piece::InfillPanel(i) => {
                positive(&n("thickness_m"), i.thickness_m)?;
                non_negative(&n("recess_m"), i.recess_m)?;
                non_negative(&n("edge_noise_m"), i.edge_noise_m)?;
            }
            Piece::PlinthCourse(c) | Piece::AshlarCourse(c) => {
                range(&n("course_height_m"), c.course_height_m)?;
                range(&n("stone_length_m"), c.stone_length_m)?;
                positive(&n("depth_m"), c.depth_m)?;
                ensure!(
                    c.mortar_width_m >= 0.0 && c.mortar_width_m < c.course_height_m[0] * 0.5,
                    "{}",
                    n("mortar_width_m must be below half the course height")
                );
                ensure!(
                    c.mortar_depth_m >= 0.0 && c.mortar_depth_m < c.depth_m,
                    "{}",
                    n("mortar_depth_m must be below depth_m")
                );
                ensure!(
                    (0.0..=1.0).contains(&c.roundness),
                    "{}",
                    n("roundness must be in 0..=1")
                );
                non_negative(&n("displacement_m"), c.displacement_m)?;
            }
            Piece::Thatch(t) => {
                positive(&n("thickness_m"), t.thickness_m)?;
                ensure!((1..=6).contains(&t.layers), "{}", n("layers must be 1..=6"));
                positive(&n("fringe_segment_m"), t.fringe_segment_m)?;
            }
            Piece::RoofTiles(t) => {
                positive(&n("tile_size_m[0]"), t.tile_size_m[0])?;
                positive(&n("tile_size_m[1]"), t.tile_size_m[1])?;
                positive(&n("thickness_m"), t.thickness_m)?;
                ensure!(
                    (0.0..0.9).contains(&t.overlap),
                    "{}",
                    n("overlap must be in 0..0.9")
                );
                if let Some(d) = &t.deck_material {
                    ensure!(
                        kit.materials.contains_key(d),
                        "{}",
                        n("deck_material is unknown")
                    );
                }
            }
            Piece::Opening(o) => {
                positive(&n("size_m[0]"), o.size_m[0])?;
                positive(&n("size_m[1]"), o.size_m[1])?;
                ensure!(
                    (0.0..=1.0).contains(&o.lit_fraction),
                    "{}",
                    n("lit_fraction must be in 0..=1")
                );
                if let Some(s) = &o.shutters {
                    ensure!(
                        (0.0..=1.0).contains(&s.probability),
                        "{}",
                        n("shutters.probability must be in 0..=1")
                    );
                }
                if o.kind == OpeningKind::Door {
                    ensure!(o.leaf.is_some(), "{}", n("a door needs a leaf"));
                }
            }
            Piece::Jetty(j) => {
                non_negative(&n("overhang_m"), j.overhang_m)?;
                positive(&n("joist_spacing_m"), j.joist_spacing_m)?;
            }
            Piece::Chimney(c) => {
                positive(&n("section_m[0]"), c.section_m[0])?;
                positive(&n("section_m[1]"), c.section_m[1])?;
            }
            Piece::Crenellation(c) => {
                positive(&n("merlon_width_m"), c.merlon_width_m)?;
                positive(&n("crenel_width_m"), c.crenel_width_m)?;
                positive(&n("thickness_m"), c.thickness_m)?;
            }
            Piece::Buttress(b) => {
                positive(&n("spacing_m"), b.spacing_m)?;
                ensure!(
                    (0.1..=1.0).contains(&b.height_fraction),
                    "{}",
                    n("height_fraction must be in 0.1..=1")
                );
            }
            Piece::Eave(e) => positive(&n("spacing_m"), e.spacing_m)?,
            Piece::Banner(b) => {
                positive(&n("size_m[0]"), b.size_m[0])?;
                positive(&n("size_m[1]"), b.size_m[1])?;
            }
        }
    }
    let a = &kit.assembly;
    let slots: [(&str, &Option<String>, &[&str]); 20] = [
        ("post", &a.post, &["beam"]),
        ("rail", &a.rail, &["beam"]),
        ("stud", &a.stud, &["beam"]),
        ("brace", &a.brace, &["brace", "beam"]),
        ("infill", &a.infill, &["infill_panel"]),
        ("masonry", &a.masonry, &["ashlar_course", "plinth_course"]),
        ("plinth", &a.plinth, &["plinth_course", "ashlar_course"]),
        ("roof", &a.roof, &["thatch", "roof_tiles"]),
        ("barge", &a.barge, &["beam"]),
        ("door", &a.door, &["opening"]),
        ("window", &a.window, &["opening"]),
        ("slit", &a.slit, &["opening"]),
        ("jetty", &a.jetty, &["jetty"]),
        ("chimney", &a.chimney, &["chimney"]),
        ("crenellation", &a.crenellation, &["crenellation"]),
        ("buttress", &a.buttress, &["buttress"]),
        ("eave", &a.eave, &["eave"]),
        ("banner", &a.banner, &["banner"]),
        ("tower", &a.tower, &["ashlar_course", "plinth_course"]),
        ("tower_roof", &a.tower_roof, &["thatch", "roof_tiles"]),
    ];
    for (slot, id, types) in slots {
        if let Some(id) = id {
            let t = kit
                .piece(id)
                .with_context(|| format!("assembly.{slot}"))?
                .type_name();
            ensure!(
                types.contains(&t),
                "assembly.{slot} names `{id}` ({t}), expected one of {types:?}"
            );
        }
    }
    if let Some(t) = &kit.trim {
        ensure!(
            kit.materials.contains_key(&t.material),
            "trim.material names unknown material `{}`",
            t.material
        );
        positive("trim.u_repeat_m", t.u_repeat_m)?;
        for st in &t.strips {
            ensure!(
                st.v[0] >= 0.0 && st.v[1] <= 1.0 && st.v[0] < st.v[1],
                "trim strip `{}` v range must be inside 0..1 and increasing",
                st.tag
            );
        }
    }
    let tags: Vec<&str> = kit
        .trim
        .iter()
        .flat_map(|t| t.strips.iter().map(|s| s.tag.as_str()))
        .collect();
    for (id, p) in &kit.pieces {
        let named: Vec<&String> = match p {
            Piece::Beam(b) | Piece::Brace(b) => b.trim.iter().collect(),
            Piece::Opening(o) => [&o.frame_trim, &o.sill_trim, &o.lintel_trim]
                .into_iter()
                .flatten()
                .collect(),
            _ => vec![],
        };
        for t in named {
            ensure!(
                tags.contains(&t.as_str()),
                "piece `{id}` names trim strip `{t}` but the kit's trim sheet has no such tag"
            );
        }
    }
    if let Some(m) = &a.moss {
        ensure!(
            kit.materials.contains_key(m),
            "assembly.moss names unknown material `{m}`"
        );
    }
    let walls = [Some(a.wall), a.upper_wall];
    if walls.contains(&Some(WallKind::TimberFrame)) {
        ensure!(
            a.post.is_some() && a.rail.is_some() && a.infill.is_some(),
            "timber_frame walls need assembly.post, rail and infill"
        );
        let f = kit
            .framing
            .as_ref()
            .context("timber_frame walls need `framing`")?;
        positive("framing.post_spacing_m", f.post_spacing_m)?;
        ensure!(
            f.rail_levels.iter().all(|r| (0.05..0.95).contains(r)),
            "framing.rail_levels must be fractions in 0.05..0.95"
        );
        positive("framing.gable_stud_spacing_m", f.gable_stud_spacing_m)?;
    }
    if walls.contains(&Some(WallKind::Masonry)) {
        ensure!(a.masonry.is_some(), "masonry walls need assembly.masonry");
    }
    ensure!(
        kit.lod.switch_m[0] > 0.0 && kit.lod.switch_m[1] > kit.lod.switch_m[0],
        "lod.switch_m must be increasing and positive"
    );
    validate_form("defaults", &kit.defaults)?;
    Ok(())
}

/// Range checks of a (possibly partial) form.
pub fn validate_form(name: &str, f: &BuildingForm) -> Result<()> {
    if let Some([w, d]) = f.footprint_m {
        ensure!(
            (1.0..=200.0).contains(&w) && (1.0..=200.0).contains(&d),
            "{name}.footprint_m must be 1..=200 m"
        );
    }
    if let Some(n) = f.floors {
        ensure!((1..=8).contains(&n), "{name}.floors must be 1..=8");
    }
    for (k, v, lo, hi) in [
        ("storey_height_m", f.storey_height_m, 1.5, 12.0),
        ("plinth_height_m", f.plinth_height_m, 0.0, 4.0),
        ("foundation_depth_m", f.foundation_depth_m, 0.0, 12.0),
        ("roof_pitch_deg", f.roof_pitch_deg, 5.0, 70.0),
        ("eave_overhang_m", f.eave_overhang_m, 0.0, 3.0),
        ("verge_overhang_m", f.verge_overhang_m, 0.0, 3.0),
        ("window_spacing_m", f.window_spacing_m, 0.0, 50.0),
    ] {
        if let Some(v) = v {
            ensure!(
                v.is_finite() && (lo..=hi).contains(&v),
                "{name}.{k} must be in {lo}..={hi}, got {v}"
            );
        }
    }
    for t in f.towers.iter().flatten() {
        ensure!(
            t.radius_m > 0.5 && t.radius_m < 20.0 && t.height_m > 1.0 && t.height_m < 80.0,
            "{name}.towers: radius 0.5..20 m, height 1..80 m"
        );
        ensure!(
            t.at_m.iter().all(|v| v.is_finite()),
            "{name}.towers.at_m must be finite"
        );
    }
    if let Some(b) = &f.bailey {
        ensure!(
            b.footprint_m.iter().all(|v| (2.0..=300.0).contains(v)),
            "{name}.bailey.footprint_m must be 2..=300 m"
        );
        ensure!(
            b.wall_height_m > 0.5 && b.wall_thickness_m > 0.2,
            "{name}.bailey wall height/thickness too small"
        );
    }
    Ok(())
}


/// RFC 7386 JSON merge patch: objects merge key by key, `null` removes, anything else replaces.
pub fn merge_patch(target: &mut Value, patch: &Value) {
    match (target, patch) {
        (Value::Object(t), Value::Object(p)) => {
            for (k, v) in p {
                if v.is_null() {
                    t.remove(k);
                } else {
                    merge_patch(t.entry(k.clone()).or_insert(Value::Null), v);
                }
            }
        }
        (t, p) => *t = p.clone(),
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn form_merge_overrides_field_by_field() {
        let a = BuildingForm {
            floors: Some(2),
            roof_pitch_deg: Some(45.0),
            ..Default::default()
        };
        let b = BuildingForm {
            floors: Some(1),
            footprint_m: Some([5.0, 4.0]),
            ..Default::default()
        };
        let m = a.merged(&b);
        assert_eq!(m.floors, Some(1));
        assert_eq!(m.roof_pitch_deg, Some(45.0));
        assert_eq!(m.footprint_m, Some([5.0, 4.0]));
    }
}
