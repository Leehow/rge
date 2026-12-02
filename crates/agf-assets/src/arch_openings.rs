//! Parametric wall and tower openings (`rge-arch-openings/0.1`).
//!
//! Generic, data-driven opening definitions and placement rules for walls and towers:
//! arrow loops, cross windows, Gothic pointed windows, arched doors, and small windows
//! with hinged timber shutters. Computes validated local cutout coordinates (for mesh
//! generators) and world-space placement transforms (for `agf-world/0.1` `props[]`),
//! including analytical chord-sagitta embed on curved round towers so surrounds sit
//! flush against cylindrical masonry without floating corners.
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub const ARCH_OPENINGS_SCHEMA: &str = "rge-arch-openings/0.1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpeningStyle {
    ArrowLoop,
    CrossWindow,
    GothicWindow,
    Door,
    ShutteredWindow,
    MullionedWindow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpeningHead {
    #[default]
    Flat,
    Round,
    Pointed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpeningLintKind {
    Slit,
    Window,
    Door,
    Gate,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DoorLeafDef {
    pub planks: u32,
    #[serde(default)]
    pub plank_gap_m: f64,
    pub thickness_m: f64,
    #[serde(default = "d_inset")]
    pub inset_m: f64,
    #[serde(default)]
    pub ledges: u32,
    #[serde(default)]
    pub iron_straps: u32,
    #[serde(default)]
    pub ring_handle: bool,
}

fn d_inset() -> f64 {
    0.25
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShutterDef {
    pub open_left_deg: f64,
    pub open_right_deg: f64,
    pub planks: u32,
    #[serde(default)]
    pub plank_gap_m: f64,
    pub thickness_m: f64,
    #[serde(default)]
    pub ledges: u32,
    #[serde(default)]
    pub iron_straps: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpeningDef {
    pub style: OpeningStyle,
    pub lint_kind: OpeningLintKind,
    pub width_m: f64,
    pub height_m: f64,
    #[serde(default)]
    pub sill_m: f64,
    #[serde(default)]
    pub head: OpeningHead,
    #[serde(default)]
    pub arch_spring_frac: Option<f64>,
    #[serde(default)]
    pub surround_m: f64,
    #[serde(default)]
    pub surround_proj_m: f64,
    #[serde(default)]
    pub sill_proj_m: f64,
    #[serde(default)]
    pub hood_proj_m: Option<f64>,
    #[serde(default)]
    pub threshold_h_m: Option<f64>,
    #[serde(default)]
    pub threshold_proj_m: Option<f64>,
    #[serde(default = "d_reveal")]
    pub reveal_depth_m: f64,
    #[serde(default)]
    pub splay_m: f64,
    #[serde(default)]
    pub oillet_radius_m: Option<f64>,
    #[serde(default)]
    pub cross_width_m: Option<f64>,
    #[serde(default)]
    pub cross_height_m: Option<f64>,
    #[serde(default)]
    pub cross_y_frac: Option<f64>,
    #[serde(default)]
    pub mullions: u32,
    #[serde(default)]
    pub transoms: u32,
    #[serde(default)]
    pub tracery: Option<String>,
    #[serde(default)]
    pub came_spacing_m: Option<f64>,
    #[serde(default)]
    pub leaf: Option<DoorLeafDef>,
    #[serde(default)]
    pub shutters: Option<ShutterDef>,
    #[serde(default)]
    pub materials: BTreeMap<String, String>,
}

fn d_reveal() -> f64 {
    0.45
}

impl OpeningDef {
    /// Total horizontal exterior envelope including surround, cross arms, and open shutters (m).
    pub fn exterior_width_m(&self) -> f64 {
        let mut w = self.width_m + 2.0 * self.surround_m;
        if let Some(cw) = self.cross_width_m {
            w = w.max(cw + 2.0 * self.surround_m);
        }
        if let Some(sh) = &self.shutters {
            // Each shutter leaf has width ~width_m/2 hinged at the jamb; compute projected span.
            let leaf_w = self.width_m * 0.5;
            let span_l = leaf_w * (-sh.open_left_deg.to_radians().cos()).max(0.0);
            let span_r = leaf_w * (-sh.open_right_deg.to_radians().cos()).max(0.0);
            w = w.max(self.width_m + span_l + span_r + 0.04);
        }
        w
    }

    /// Total vertical exterior envelope including surround/hood/threshold (m).
    pub fn exterior_height_m(&self) -> f64 {
        let top_pad = self.surround_m + self.hood_proj_m.unwrap_or(0.0) * 0.5;
        let bot_pad = if self.style == OpeningStyle::Door {
            0.0
        } else {
            self.surround_m
        };
        self.height_m + top_pad + bot_pad
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OpeningCatalog {
    pub schema: String,
    pub id: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub materials: BTreeMap<String, Value>,
    pub openings: BTreeMap<String, OpeningDef>,
}

impl OpeningCatalog {
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let cat: Self = serde_json::from_slice(bytes).context("decode opening catalog")?;
        ensure!(cat.schema == ARCH_OPENINGS_SCHEMA, "unsupported opening catalog schema `{}`", cat.schema);
        cat.validate()?;
        Ok(cat)
    }

    /// Human-scale and structural checks matching `arch_lint::opening_bounds`.
    pub fn validate(&self) -> Result<()> {
        ensure!(!self.openings.is_empty(), "opening catalog `{}` has no openings", self.id);
        for (name, def) in &self.openings {
            let [w0, w1, h0, h1] = human_scale_bounds(def.lint_kind);
            ensure!(
                (w0..=w1).contains(&def.width_m) && (h0..=h1).contains(&def.height_m),
                "opening `{name}` ({:?}) {:.2}x{:.2} m outside human scale [{w0}..{w1}] x [{h0}..{h1}]",
                def.lint_kind,
                def.width_m,
                def.height_m
            );
            ensure!(def.reveal_depth_m > 0.05 && def.reveal_depth_m <= 2.5, "opening `{name}`: invalid reveal_depth_m {}", def.reveal_depth_m);
            if def.style == OpeningStyle::CrossWindow {
                let cw = def.cross_width_m.context("cross_window requires cross_width_m")?;
                let ch = def.cross_height_m.context("cross_window requires cross_height_m")?;
                ensure!(cw > def.width_m && ch > 0.04 && ch < def.height_m * 0.5, "cross_window `{name}`: invalid cross dimensions");
            }
            if def.style == OpeningStyle::ShutteredWindow {
                let sh = def.shutters.as_ref().context("shuttered_window requires shutters spec")?;
                ensure!((0.0..=180.0).contains(&sh.open_left_deg) && (0.0..=180.0).contains(&sh.open_right_deg), "shuttered_window `{name}`: open angle out of 0..=180 deg");
            }
            if def.style == OpeningStyle::Door {
                ensure!(def.leaf.is_some(), "door `{name}` requires leaf spec");
            }
        }
        Ok(())
    }
}

/// Human-scale bounds matching `crate::arch_lint::opening_bounds`.
pub fn human_scale_bounds(kind: OpeningLintKind) -> [f64; 4] {
    match kind {
        OpeningLintKind::Door => [0.75, 2.2, 1.85, 3.2],
        OpeningLintKind::Gate => [2.4, 5.0, 3.0, 6.5],
        OpeningLintKind::Window => [0.35, 2.0, 0.6, 3.5],
        OpeningLintKind::Slit => [0.05, 0.25, 0.7, 2.2],
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WallFace {
    #[default]
    Outer,
    Inner,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RhythmRule {
    pub start_m: f64,
    pub spacing_m: f64,
    #[serde(default)]
    pub count: Option<usize>,
    #[serde(default = "d_margin")]
    pub margin_m: f64,
}

fn d_margin() -> f64 {
    0.6
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WallHost {
    pub id: String,
    pub length_m: f64,
    pub height_m: f64,
    pub thickness_m: f64,
    #[serde(default)]
    pub batter_m: Option<[f64; 2]>,
    #[serde(default)]
    pub corbels_m: Option<[f64; 3]>,
    /// Piece origin in world coordinates (local x = 0, y = 0 ground, z = 0 outer face).
    pub origin_m: [f64; 3],
    /// Engine kit yaw: local +X maps to (cos, -sin), local +Z (ward inward) maps to (sin, cos).
    pub yaw_deg: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WallOpeningRule {
    pub id: String,
    pub opening: String,
    #[serde(default)]
    pub stations_m: Vec<f64>,
    #[serde(default)]
    pub rhythm: Option<RhythmRule>,
    /// Sill elevation above wall base y = 0 (m). Overrides `storey` when present.
    #[serde(default)]
    pub elevation_m: Option<f64>,
    #[serde(default)]
    pub storey: u32,
    #[serde(default = "d_storey_h")]
    pub storey_m: f64,
    #[serde(default)]
    pub face: WallFace,
    #[serde(default)]
    pub head_override: Option<OpeningHead>,
}

fn d_storey_h() -> f64 {
    3.8
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostTowerShape {
    #[default]
    Round,
    Square,
    D,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RadialRingRule {
    pub count: usize,
    #[serde(default)]
    pub start_azimuth_deg: f64,
    /// Arc spanned by the ring (degrees; 360 = full circle evenly spaced).
    #[serde(default = "d_full_arc")]
    pub arc_deg: f64,
}

fn d_full_arc() -> f64 {
    360.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TowerHost {
    pub id: String,
    #[serde(default)]
    pub shape: HostTowerShape,
    pub radius_m: f64,
    pub height_m: f64,
    #[serde(default)]
    pub batter_m: Option<[f64; 2]>,
    #[serde(default = "d_top_margin")]
    pub top_h_m: f64,
    /// Tower axis base `(x, y_base, z)` in world coordinates.
    pub center_m: [f64; 3],
    /// Yaw of the tower piece (0 = local -Z outward faces world -Z).
    #[serde(default)]
    pub outward_yaw_deg: f64,
}

fn d_top_margin() -> f64 {
    1.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TowerOpeningRule {
    pub id: String,
    pub opening: String,
    #[serde(default)]
    pub azimuths_deg: Vec<f64>,
    #[serde(default)]
    pub ring: Option<RadialRingRule>,
    #[serde(default)]
    pub elevation_m: Option<f64>,
    #[serde(default)]
    pub storey: u32,
    #[serde(default = "d_storey_h")]
    pub storey_m: f64,
    #[serde(default)]
    pub head_override: Option<OpeningHead>,
}

/// A resolved opening placement ready for both mesh cutting and world prop instancing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResolvedOpening {
    pub id: String,
    pub host_id: String,
    pub opening: String,
    pub style: OpeningStyle,
    pub head: OpeningHead,
    /// Local station along wall (m) or azimuth around tower (deg, 0 = local -Z).
    pub local_coord: f64,
    /// Sill elevation above host base y = 0 (m).
    pub sill_y_m: f64,
    /// Opening centre on the exterior face in world metres `[x, y_sill, z]`.
    pub world_origin_m: [f64; 3],
    /// Engine prop yaw (deg) aligning local -Z outward along the surface normal.
    pub world_yaw_deg: f64,
    /// Outward surface normal on the XZ plane.
    pub outward_xz: [f64; 2],
    /// Extra inward embed (m) so flat surrounds sit flush against a curved round tower.
    pub chord_embed_m: f64,
    pub width_m: f64,
    pub height_m: f64,
    pub exterior_width_m: f64,
    pub exterior_height_m: f64,
}

fn rotate_y(yaw_rad: f64, v: [f64; 3]) -> [f64; 3] {
    let (s, c) = yaw_rad.sin_cos();
    [v[0] * c + v[2] * s, v[1], -v[0] * s + v[2] * c]
}

fn r3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

/// Chord sagitta `r - sqrt(r^2 - half_w^2)` so a flat surround of total width `2 * half_w`
/// embeds cleanly into a round tower of radius `r` with zero air gap at its outer corners.
pub fn round_tower_chord_embed(radius_m: f64, total_width_m: f64) -> Result<f64> {
    let half = total_width_m * 0.5;
    ensure!(half < radius_m * 0.65, "opening exterior width {total_width_m:.2} m too wide for round tower radius {radius_m:.2} m");
    Ok(radius_m - (radius_m * radius_m - half * half).sqrt())
}

/// Resolve and validate parametric openings placed on a wall host.
pub fn place_on_wall(catalog: &OpeningCatalog, wall: &WallHost, rules: &[WallOpeningRule]) -> Result<Vec<ResolvedOpening>> {
    ensure!(wall.length_m > 0.0 && wall.height_m > 0.0 && wall.thickness_m > 0.0, "wall `{}`: non-positive dimensions", wall.id);
    let top_clear_y = wall.height_m - wall.corbels_m.map_or(0.0, |c| c[1]);
    let batter_h = wall.batter_m.map_or(0.0, |b| b[0]);
    let yaw = wall.yaw_deg.to_radians();

    let mut out = Vec::new();
    // Track (face, x0, x1, y0, y1, id) for overlap checks.
    let mut occupied: Vec<(WallFace, f64, f64, f64, f64, String)> = Vec::new();

    for rule in rules {
        let def = catalog
            .openings
            .get(&rule.opening)
            .with_context(|| format!("wall `{}` rule `{}`: unknown opening `{}`", wall.id, rule.id, rule.opening))?;
        let mut stations = rule.stations_m.clone();
        if let Some(rh) = &rule.rhythm {
            ensure!(rh.spacing_m > 0.0, "rule `{}`: rhythm spacing must be positive", rule.id);
            let mut s = rh.start_m.max(rh.margin_m);
            let end = wall.length_m - rh.margin_m;
            let max_n = rh.count.unwrap_or(usize::MAX);
            while s <= end + 1e-9 && stations.len() < max_n {
                stations.push(s);
                s += rh.spacing_m;
            }
        }
        ensure!(!stations.is_empty(), "wall `{}` rule `{}`: produces no stations", wall.id, rule.id);
        let sill_y = rule.elevation_m.unwrap_or(rule.storey as f64 * rule.storey_m + def.sill_m);
        let head = rule.head_override.unwrap_or(def.head);
        let ext_w = def.exterior_width_m();
        let ext_h = def.exterior_height_m();

        for (idx, s) in stations.into_iter().enumerate() {
            let pid = if rule.stations_m.len() == 1 && rule.rhythm.is_none() {
                rule.id.clone()
            } else {
                format!("{}_{}", rule.id, idx)
            };
            let x0 = s - ext_w * 0.5;
            let x1 = s + ext_w * 0.5;
            let y0 = if def.style == OpeningStyle::Door { sill_y } else { sill_y - def.surround_m };
            let y1 = sill_y + def.height_m + def.surround_m;

            ensure!(x0 >= 0.05 && x1 <= wall.length_m - 0.05, "opening `{pid}` at s={s:.2} m extends past wall `{}` ends [0..{:.2}]", wall.id, wall.length_m);
            ensure!(y1 <= top_clear_y + 1e-6, "opening `{pid}` top {y1:.2} m intrudes into corbel/parapet zone ({top_clear_y:.2} m)");
            if def.style != OpeningStyle::Door {
                ensure!(y0 >= batter_h - 0.05, "opening `{pid}` bottom {y0:.2} m intersects batter plinth ({batter_h:.2} m)");
            }
            if def.reveal_depth_m > wall.thickness_m - 0.15 {
                bail!("opening `{pid}` reveal depth {:.2} m exceeds wall `{}` thickness {:.2} m", def.reveal_depth_m, wall.id, wall.thickness_m);
            }
            for (f, ox0, ox1, oy0, oy1, oid) in &occupied {
                if *f == rule.face && x0 < *ox1 + 0.05 && x1 > *ox0 - 0.05 && y0 < *oy1 + 0.05 && y1 > *oy0 - 0.05 {
                    bail!("opening `{pid}` overlaps opening `{oid}` on wall `{}`", wall.id);
                }
            }
            occupied.push((rule.face, x0, x1, y0, y1, pid.clone()));

            let (lz, local_out, extra_yaw_deg) = match rule.face {
                WallFace::Outer => (0.0, [0.0, 0.0, -1.0], 0.0),
                WallFace::Inner => (wall.thickness_m, [0.0, 0.0, 1.0], 180.0),
            };
            let off = rotate_y(yaw, [s, sill_y, lz]);
            let out_w = rotate_y(yaw, local_out);
            out.push(ResolvedOpening {
                id: pid,
                host_id: wall.id.clone(),
                opening: rule.opening.clone(),
                style: def.style,
                head,
                local_coord: r3(s),
                sill_y_m: r3(sill_y),
                world_origin_m: [r3(wall.origin_m[0] + off[0]), r3(wall.origin_m[1] + off[1]), r3(wall.origin_m[2] + off[2])],
                world_yaw_deg: r3(wall.yaw_deg + extra_yaw_deg),
                outward_xz: [r3(out_w[0]), r3(out_w[2])],
                chord_embed_m: 0.0,
                width_m: def.width_m,
                height_m: def.height_m,
                exterior_width_m: r3(ext_w),
                exterior_height_m: r3(ext_h),
            });
        }
    }
    Ok(out)
}

/// Resolve and validate parametric openings placed on a round or square tower host.
pub fn place_on_tower(catalog: &OpeningCatalog, tower: &TowerHost, rules: &[TowerOpeningRule]) -> Result<Vec<ResolvedOpening>> {
    ensure!(tower.radius_m > 0.5 && tower.height_m > 1.0, "tower `{}`: invalid dimensions", tower.id);
    let top_clear_y = tower.height_m - tower.top_h_m;
    let batter_h = tower.batter_m.map_or(0.0, |b| b[0]);
    let base_yaw = tower.outward_yaw_deg.to_radians();

    let mut out = Vec::new();
    // Track (az_deg, half_angle_deg, y0, y1, id) for angular + vertical overlap checks.
    let mut occupied: Vec<(f64, f64, f64, f64, String)> = Vec::new();

    for rule in rules {
        let def = catalog
            .openings
            .get(&rule.opening)
            .with_context(|| format!("tower `{}` rule `{}`: unknown opening `{}`", tower.id, rule.id, rule.opening))?;
        let mut azimuths = rule.azimuths_deg.clone();
        if let Some(ring) = &rule.ring {
            ensure!(ring.count > 0, "tower `{}` rule `{}`: ring count must be > 0", tower.id, rule.id);
            let step = if (ring.arc_deg - 360.0).abs() < 1e-6 {
                360.0 / ring.count as f64
            } else if ring.count == 1 {
                0.0
            } else {
                ring.arc_deg / (ring.count - 1) as f64
            };
            for i in 0..ring.count {
                azimuths.push(ring.start_azimuth_deg + step * i as f64);
            }
        }
        ensure!(!azimuths.is_empty(), "tower `{}` rule `{}`: produces no azimuths", tower.id, rule.id);
        let sill_y = rule.elevation_m.unwrap_or(rule.storey as f64 * rule.storey_m + def.sill_m);
        let head = rule.head_override.unwrap_or(def.head);
        let ext_w = def.exterior_width_m();
        let ext_h = def.exterior_height_m();
        let surround_w = def.width_m + 2.0 * def.surround_m;
        let chord_embed = match tower.shape {
            HostTowerShape::Round | HostTowerShape::D => round_tower_chord_embed(tower.radius_m, surround_w)?,
            HostTowerShape::Square => {
                ensure!(ext_w <= tower.radius_m * 1.8, "opening `{}` too wide for square tower `{}`", rule.id, tower.id);
                0.0
            }
        };
        let half_ang_deg = (ext_w * 0.5 / tower.radius_m).atan().to_degrees();

        for (idx, az) in azimuths.into_iter().enumerate() {
            let pid = if rule.azimuths_deg.len() == 1 && rule.ring.is_none() {
                rule.id.clone()
            } else {
                format!("{}_{}", rule.id, idx)
            };
            let y0 = if def.style == OpeningStyle::Door { sill_y } else { sill_y - def.surround_m };
            let y1 = sill_y + def.height_m + def.surround_m;

            ensure!(y1 <= top_clear_y + 1e-6, "opening `{pid}` top {y1:.2} m intrudes into tower `{}` top/corbel zone ({top_clear_y:.2} m)", tower.id);
            if def.style != OpeningStyle::Door {
                ensure!(y0 >= batter_h - 0.05, "opening `{pid}` bottom {y0:.2} m intersects tower `{}` batter ({batter_h:.2} m)", tower.id);
            }
            for (oaz, oha, oy0, oy1, oid) in &occupied {
                let mut da = (az - *oaz).rem_euclid(360.0);
                if da > 180.0 {
                    da = 360.0 - da;
                }
                if da < half_ang_deg + *oha + 1.0 && y0 < *oy1 + 0.05 && y1 > *oy0 - 0.05 {
                    bail!("opening `{pid}` at {az:.1} deg overlaps `{oid}` at {oaz:.1} deg on tower `{}`", tower.id);
                }
            }
            occupied.push((az, half_ang_deg, y0, y1, pid.clone()));

            // Local tower convention (`lib_arch.py` `_ring`): angle 0 faces local -Z,
            // increasing toward +X: p = (r * sin(t), y, -r * cos(t)).
            // Origin sits tangent on the outer drum (`r = radius_m`); mesh surrounds extend
            // inward by `chord_embed_m + margin` so flat corners seal flush into the curved wall.
            let t = az.to_radians();
            let local_pos = [tower.radius_m * t.sin(), sill_y, -tower.radius_m * t.cos()];
            let local_out = [t.sin(), 0.0, -t.cos()];
            let world_off = rotate_y(base_yaw, local_pos);
            let world_out = rotate_y(base_yaw, local_out);
            // Engine yaw for local -Z to align with `world_out`: local -Z rotated by yaw is (-sin yaw, -cos yaw).
            let world_yaw_deg = (-world_out[0]).atan2(-world_out[2]).to_degrees();

            out.push(ResolvedOpening {
                id: pid,
                host_id: tower.id.clone(),
                opening: rule.opening.clone(),
                style: def.style,
                head,
                local_coord: r3(az),
                sill_y_m: r3(sill_y),
                world_origin_m: [r3(tower.center_m[0] + world_off[0]), r3(tower.center_m[1] + world_off[1]), r3(tower.center_m[2] + world_off[2])],
                world_yaw_deg: r3(world_yaw_deg),
                outward_xz: [r3(world_out[0]), r3(world_out[2])],
                chord_embed_m: r3(chord_embed),
                width_m: def.width_m,
                height_m: def.height_m,
                exterior_width_m: r3(ext_w),
                exterior_height_m: r3(ext_h),
            });
        }
    }
    Ok(out)
}

/// Convert resolved openings to `agf-world/0.1` `props[]` entries referencing standalone kit pieces.
pub fn to_world_props(placements: &[ResolvedOpening], model_prefix: &str) -> Vec<Value> {
    placements
        .iter()
        .map(|p| {
            json!({
                "id": format!("{}.{}", p.host_id, p.id),
                "model": format!("{model_prefix}{}", p.opening),
                "at_m": [p.world_origin_m[0], p.world_origin_m[2]],
                "y_m": p.world_origin_m[1],
                "yaw_deg": p.world_yaw_deg,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bundled_catalog() -> OpeningCatalog {
        OpeningCatalog::from_bytes(include_bytes!("../../../assets/kits/castle-openings.openings.json")).unwrap()
    }

    #[test]
    fn bundled_catalog_validates_all_six_opening_types() {
        let cat = bundled_catalog();
        for key in ["arrow_loop", "cross_window", "gothic_window", "door", "shuttered_window", "mullioned_window"] {
            assert!(cat.openings.contains_key(key), "missing opening `{key}`");
        }
        assert_eq!(cat.openings["arrow_loop"].style, OpeningStyle::ArrowLoop);
        assert_eq!(cat.openings["cross_window"].style, OpeningStyle::CrossWindow);
        assert_eq!(cat.openings["gothic_window"].style, OpeningStyle::GothicWindow);
        assert_eq!(cat.openings["door"].style, OpeningStyle::Door);
        assert_eq!(cat.openings["shuttered_window"].style, OpeningStyle::ShutteredWindow);
        assert_eq!(cat.openings["mullioned_window"].style, OpeningStyle::MullionedWindow);
    }

    #[test]
    fn demo_wall_and_tower_placements_resolve_without_overlap() {
        let cat = bundled_catalog();
        let demo: Value = serde_json::from_str(include_str!("../../../examples/arch/castle-openings.demo.json")).unwrap();
        let wall: WallHost = serde_json::from_value(demo["wall"].clone()).unwrap();
        let wall_rules: Vec<WallOpeningRule> = serde_json::from_value(demo["wall"]["openings"].clone()).unwrap();
        let wp = place_on_wall(&cat, &wall, &wall_rules).unwrap();
        assert_eq!(wp.len(), 6);
        assert_eq!(wp[0].style, OpeningStyle::Door);
        assert_eq!(wp[0].head, OpeningHead::Round);
        assert_eq!(wp[2].style, OpeningStyle::GothicWindow);
        assert_eq!(wp[5].style, OpeningStyle::MullionedWindow);

        let tower: TowerHost = serde_json::from_value(demo["tower"].clone()).unwrap();
        let tower_rules: Vec<TowerOpeningRule> = serde_json::from_value(demo["tower"]["openings"].clone()).unwrap();
        let tp = place_on_tower(&cat, &tower, &tower_rules).unwrap();
        assert_eq!(tp.len(), 6);
        // Round tower chord embed must be positive for curved drum fit.
        for p in &tp {
            assert!(p.chord_embed_m > 0.0, "expected positive chord embed on round tower for {}", p.id);
        }
        let props = to_world_props(&tp, "arch_castle-openings_opening-");
        assert_eq!(props.len(), 6);
        assert_eq!(props[0]["model"], "arch_castle-openings_opening-door");
        assert_eq!(props[5]["model"], "arch_castle-openings_opening-mullioned_window");
    }

    #[test]
    fn wall_rhythm_and_tower_ring_generate_parametric_arrays() {
        let cat = bundled_catalog();
        let wall = WallHost {
            id: "curtain_east".into(),
            length_m: 16.0,
            height_m: 9.0,
            thickness_m: 2.4,
            batter_m: Some([1.4, 0.45]),
            corbels_m: Some([0.9, 0.45, 0.25]),
            origin_m: [10.0, 20.0, -5.0],
            yaw_deg: 90.0,
        };
        let rules = vec![WallOpeningRule {
            id: "loops".into(),
            opening: "arrow_loop".into(),
            stations_m: vec![],
            rhythm: Some(RhythmRule { start_m: 2.0, spacing_m: 4.0, count: None, margin_m: 1.0 }),
            elevation_m: Some(3.0),
            storey: 0,
            storey_m: 3.8,
            face: WallFace::Outer,
            head_override: None,
        }];
        let res = place_on_wall(&cat, &wall, &rules).unwrap();
        assert_eq!(res.len(), 4);
        assert!((res[0].local_coord - 2.0).abs() < 1e-6);
        assert!((res[3].local_coord - 14.0).abs() < 1e-6);

        let tower = TowerHost {
            id: "north_tower".into(),
            shape: HostTowerShape::Round,
            radius_m: 3.5,
            height_m: 13.0,
            batter_m: Some([1.4, 0.5]),
            top_h_m: 1.0,
            center_m: [0.0, 0.0, 0.0],
            outward_yaw_deg: 0.0,
        };
        let trules = vec![TowerOpeningRule {
            id: "ring_loops".into(),
            opening: "cross_window".into(),
            azimuths_deg: vec![],
            ring: Some(RadialRingRule { count: 4, start_azimuth_deg: 0.0, arc_deg: 360.0 }),
            elevation_m: Some(4.5),
            storey: 0,
            storey_m: 3.8,
            head_override: None,
        }];
        let tres = place_on_tower(&cat, &tower, &trules).unwrap();
        assert_eq!(tres.len(), 4);
        assert!((tres[1].local_coord - 90.0).abs() < 1e-6);
        // At azimuth +90 deg, outward points toward +X -> world_yaw_deg = -90 deg.
        assert!((tres[1].outward_xz[0] - 1.0).abs() < 1e-3);
    }

    #[test]
    fn placement_catches_overlaps_and_batter_or_corbel_intrusions() {
        let cat = bundled_catalog();
        let wall = WallHost {
            id: "w".into(),
            length_m: 12.0,
            height_m: 9.0,
            thickness_m: 2.4,
            batter_m: Some([1.6, 0.5]),
            corbels_m: Some([0.9, 0.5, 0.25]),
            origin_m: [0.0, 0.0, 0.0],
            yaw_deg: 0.0,
        };
        // Overlap between two adjacent shuttered windows.
        let overlap = vec![WallOpeningRule {
            id: "bad".into(),
            opening: "shuttered_window".into(),
            stations_m: vec![4.0, 4.9],
            rhythm: None,
            elevation_m: Some(4.5),
            storey: 0,
            storey_m: 3.8,
            face: WallFace::Outer,
            head_override: None,
        }];
        assert!(place_on_wall(&cat, &wall, &overlap).is_err());

        // Non-door window intruding into batter plinth.
        let low_win = vec![WallOpeningRule {
            id: "low".into(),
            opening: "gothic_window".into(),
            stations_m: vec![6.0],
            rhythm: None,
            elevation_m: Some(0.5),
            storey: 0,
            storey_m: 3.8,
            face: WallFace::Outer,
            head_override: None,
        }];
        assert!(place_on_wall(&cat, &wall, &low_win).is_err());

        // Window intruding into corbel table at top.
        let high_win = vec![WallOpeningRule {
            id: "high".into(),
            opening: "gothic_window".into(),
            stations_m: vec![6.0],
            rhythm: None,
            elevation_m: Some(7.0),
            storey: 0,
            storey_m: 3.8,
            face: WallFace::Outer,
            head_override: None,
        }];
        assert!(place_on_wall(&cat, &wall, &high_win).is_err());
    }

    #[test]
    fn bundled_catalog_uses_canonical_castle_stone_without_overrides() {
        let cat = bundled_catalog();
        let canonical: Value = serde_json::from_str(include_str!("../../../assets/materials/castle_stone.json")).unwrap();
        let stone = cat.materials.get("stone").expect("stone slot");
        assert_eq!(stone["canonical_ref"], "assets/materials/castle_stone.json");
        assert_eq!(stone["pbr"], canonical["pbr"]);
        assert_eq!(stone["world_size_m"], canonical["world_size_m"]);
        assert_eq!(stone["normal_strength"], canonical["normal_strength"]);
        assert_eq!(stone["roughness_floor"], canonical["roughness_floor"]);
        assert_eq!(stone["graded_albedo"], canonical["albedo"]["graded_albedo"]["path"]);
        assert_eq!(stone["pbr"], canonical["arch_plan_slot"]["pbr"]);
        assert_eq!(stone["world_size_m"], canonical["arch_plan_slot"]["world_size_m"]);
        assert_eq!(stone["normal_strength"], canonical["arch_plan_slot"]["normal_strength"]);
        assert_eq!(stone["roughness_floor"], canonical["arch_plan_slot"]["roughness_floor"]);
        for forbidden in ["target_srgb_median", "target_srgb", "desaturate", "desat_hue", "stone_jitter"] {
            assert!(
                stone.get(forbidden).is_none(),
                "stone must not override canonical albedo with per-lane `{forbidden}`"
            );
        }

        let trim = cat.materials.get("trim").expect("trim slot");
        let canon_trim = &canonical["dressed_trim_cc0"];
        assert_eq!(trim["canonical_ref"], "assets/materials/castle_stone.json#dressed_trim_cc0");
        assert_eq!(trim["pbr"], canon_trim["pbr"]);
        assert_eq!(trim["world_size_m"], canon_trim["world_size_m"]);
        assert_eq!(trim["desat_hue"], canon_trim["desat_hue"]);
        assert_eq!(trim["target_srgb_median"], canon_trim["target_srgb_median"]);
        assert_eq!(trim["normal_strength"], canon_trim["normal_strength"]);
        assert_eq!(trim["roughness_floor"], canon_trim["roughness_floor"]);
    }

    #[test]
    fn arrow_and_cross_loops_have_dressed_surrounds_and_wide_inside_splay() {
        let cat = bundled_catalog();
        for key in ["arrow_loop", "cross_window"] {
            let def = &cat.openings[key];
            assert!(
                def.surround_m >= 0.20,
                "{key} surround_m {} < 0.20 m",
                def.surround_m
            );
            assert!(
                def.surround_proj_m >= 0.065,
                "{key} surround_proj_m {} < 0.065 m",
                def.surround_proj_m
            );
            assert!(
                def.reveal_depth_m >= 0.70,
                "{key} reveal_depth_m {} < 0.70 m",
                def.reveal_depth_m
            );
            assert!(
                def.splay_m >= 0.24,
                "{key} splay_m {} < 0.24 m",
                def.splay_m
            );
            // Wide inside, narrow outside: interior width (width + 2*splay) >= 4x outer slit width.
            assert!(
                def.width_m + 2.0 * def.splay_m >= def.width_m * 4.0,
                "{key} interior splay must widen >= 4x beyond narrow outer slit"
            );
            assert_eq!(def.materials.get("surround").map(String::as_str), Some("trim"));
            assert_eq!(def.materials.get("reveal").map(String::as_str), Some("stone"));
        }
    }

    #[test]
    fn glazed_windows_use_reflective_leaded_glass_and_deep_frames() {
        let cat = bundled_catalog();
        let glass = cat.materials.get("glass").expect("glass slot");
        assert_eq!(glass["pbr"], "glass_leaded_procedural");
        assert!(glass["roughness"].as_f64().unwrap() <= 0.18, "leaded glass must stay glossy for sky reflection");
        assert!(glass["normal_strength"].as_f64().unwrap() > 0.0, "leaded glass must carry per-pane facet normal map");
        let base = glass["base_color_srgb"].as_array().expect("glass base_color_srgb");
        let max_ch = base.iter().filter_map(|v| v.as_f64()).fold(0.0_f64, f64::max);
        assert!(max_ch >= 28.0 && max_ch <= 90.0, "glass must be dark reflective glazing, not pure black ({max_ch})");

        for key in ["gothic_window", "shuttered_window", "mullioned_window"] {
            let def = &cat.openings[key];
            assert!(def.reveal_depth_m >= 0.45, "{key} reveal_depth_m {:.2} too shallow", def.reveal_depth_m);
            assert_eq!(def.materials.get("glass").map(String::as_str), Some("glass"), "{key} must bind glass slot");
            assert_eq!(def.materials.get("iron").map(String::as_str), Some("iron"), "{key} must bind iron cames/subframe");
            assert!(def.came_spacing_m.unwrap_or(0.0) > 0.0, "{key} must specify leaded came_spacing_m");
        }
    }
}
