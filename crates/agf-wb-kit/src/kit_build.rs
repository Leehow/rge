//! Building assembly from a kit (`rge-kit/0.1`), a [`BuildingForm`] and a [`BuildingStyle`].
//!
//! Storeys are walled per the kit's `assembly.wall` (timber frame or masonry), openings are laid
//! out per wall and cut as real holes, the plinth is laid in courses, upper floors may be
//! jettied, the roof follows the roof type and is covered with thatch or tiles, and chimneys,
//! buttresses, banners, towers and a bailey are added from the form. All variation comes from
//! the style seed. The building is centred on the XZ origin with the ground at y = 0 and the
//! door on +Z. [`build_lods`] returns the full mesh plus merged proxies for LOD1/LOD2.
use crate::building_style::BuildingStyle;
use crate::kit::{
    self, BuildingForm, CoursePiece, Kit, OpeningKind, Piece, RoofType, TowerRoof, WallKind,
};
use crate::kit_frame::{self, MemberKind, OpeningRect, Sections, WallPlan, WallRegion};
use crate::kit_masonry::{self, Lay, Run, RunPath};
use crate::kit_mesh::{Frame, KitMesh, Rng, Slot, Trim, UvXf, beam_look, hash_str};
use crate::kit_openings::{self, Fit};
use crate::kit_roof;
use agf_geom::mesh::Mesh;
use anyhow::{Context, Result, ensure};
use glam::{Vec2, Vec3};
use std::collections::{BTreeMap, BTreeSet};

/// Geometric detail of an assembly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Detail {
    /// Near field: chamfers, displaced stones, layered thatch, individual tiles, cames.
    Full,
    /// Merged proxy: flat stone faces, single thatch slab, tile decks, no small fittings.
    Proxy,
    /// Far proxy: as `Proxy`, and timber walls are one infill face behind the members.
    Far,
}

/// Build-time options: which kit materials are actually bound to textures. The trim sheet and
/// cut-out cards are used only when their material is available (`None` = assume all are).
/// `skip_texel_lint` is set only by untextured massing mode (textured builds always run the lint).
#[derive(Clone, Debug, Default)]
pub struct AssembleOptions {
    pub available: Option<BTreeSet<String>>,
    pub skip_texel_lint: bool,
}

impl AssembleOptions {
    pub fn has(&self, material: &str) -> bool {
        self.available.as_ref().is_none_or(|s| s.contains(material))
    }
}

/// A line on the assembled building for decal placement (building-local metres).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AnchorLine {
    pub a: [f32; 3],
    pub b: [f32; 3],
    /// Outward direction of the surface the decal goes on.
    pub normal: [f32; 3],
}

impl AnchorLine {
    fn new(a: Vec3, b: Vec3, n: Vec3) -> Self {
        Self {
            a: a.to_array(),
            b: b.to_array(),
            normal: n.normalize_or(Vec3::Y).to_array(),
        }
    }
}

/// Decal anchors exported from the actual kit geometry.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct DecalAnchors {
    /// Foot of every ground-floor wall (on the plinth face where there is a plinth).
    pub wall_base: Vec<AnchorLine>,
    /// Bottom edge of every door / gate opening.
    pub thresholds: Vec<AnchorLine>,
    /// Eave edges of the roof planes (normal: down and out).
    pub under_eave: Vec<AnchorLine>,
    /// Edges where infill panels meet the timber members.
    pub beam_plaster: Vec<AnchorLine>,
}

impl DecalAnchors {
    /// Every line transformed by `m` (placement).
    pub fn transformed(&self, m: glam::Mat4) -> Self {
        let f = |l: &AnchorLine| {
            AnchorLine::new(
                m.transform_point3(Vec3::from(l.a)),
                m.transform_point3(Vec3::from(l.b)),
                m.transform_vector3(Vec3::from(l.normal)),
            )
        };
        Self {
            wall_base: self.wall_base.iter().map(f).collect(),
            thresholds: self.thresholds.iter().map(f).collect(),
            under_eave: self.under_eave.iter().map(f).collect(),
            beam_plaster: self.beam_plaster.iter().map(f).collect(),
        }
    }

    fn deform(&mut self, g: impl Fn(Vec3) -> Vec3) {
        for l in self
            .wall_base
            .iter_mut()
            .chain(&mut self.thresholds)
            .chain(&mut self.under_eave)
            .chain(&mut self.beam_plaster)
        {
            l.a = g(Vec3::from(l.a)).to_array();
            l.b = g(Vec3::from(l.b)).to_array();
        }
    }
}

/// What was assembled (for tests, reports and the contact sheet).
#[derive(Clone, Debug, Default)]
pub struct AssemblyReport {
    /// Timber wall plans by name (`storey<k>:<side>`), in the wall plane.
    pub walls: Vec<(String, WallPlan)>,
    /// Masonry openings by wall (`storey<k>:<side>`), in the wall plane.
    pub masonry_openings: Vec<(String, Vec<OpeningRect>)>,
    /// Pieces emitted per type.
    pub pieces: BTreeMap<String, usize>,
    pub triangles: usize,
    pub decal_anchors: DecalAnchors,
    /// Openings drawn as cut-out cards (image available) and cards requested in parallax mode
    /// (drawn as alpha cards: the renderer has no parallax path).
    pub cards: usize,
    pub parallax_not_run: usize,
    pub trim_used: bool,
    /// Lit windows with an interior (centre on the wall face, outward normal), for spill lights.
    pub lit_windows: Vec<AnchorLine>,
    /// Texel density of every library-bound part ([`crate::kit_texel`]).
    pub texel: Vec<crate::kit_texel::TexelEntry>,
}

impl AssemblyReport {
    fn add(&mut self, kind: &str, n: usize) {
        *self.pieces.entry(kind.to_owned()).or_default() += n;
    }
}

/// An assembled building with its LOD chain (index 0 nearest) and the material slots of each
/// level (parallel to `mesh.parts`).
pub struct KitBuilding {
    pub lods: Vec<(Mesh, Vec<Slot>)>,
    pub report: AssemblyReport,
    /// LOD switch distances from the kit.
    pub switch_m: [f32; 2],
}

/// The form with every field resolved.
#[derive(Clone, Debug)]
pub struct Form {
    pub w: f32,
    pub d: f32,
    pub floors: u32,
    pub storey: f32,
    pub plinth: f32,
    pub foundation: f32,
    pub roof: RoofType,
    pub pitch: f32,
    pub eave: f32,
    pub verge: f32,
    pub jetty: bool,
    pub door_offset: f32,
    pub window_spacing: f32,
    pub chimney: bool,
    pub buttresses: bool,
    pub banners: u32,
    pub slits: u32,
    pub towers: Vec<kit::TowerForm>,
    pub bailey: Option<kit::BaileyForm>,
    pub door: bool,
}

/// Resolve kit defaults overridden by `over`.
pub fn resolve(kit: &Kit, over: &BuildingForm) -> Result<Form> {
    let f = kit.defaults.merged(over);
    kit::validate_form("form", &f)?;
    let [w, d] = f.footprint_m.unwrap_or([6.0, 5.0]);
    Ok(Form {
        w,
        d,
        floors: f.floors.unwrap_or(1),
        storey: f.storey_height_m.unwrap_or(2.6),
        plinth: f.plinth_height_m.unwrap_or(0.5),
        foundation: f.foundation_depth_m.unwrap_or(1.0),
        roof: f.roof.unwrap_or(RoofType::Gable),
        pitch: f.roof_pitch_deg.unwrap_or(45.0),
        eave: f.eave_overhang_m.unwrap_or(0.4),
        verge: f.verge_overhang_m.unwrap_or(0.3),
        jetty: f.jetty.unwrap_or(false),
        door_offset: f.door_offset_m.unwrap_or(0.0),
        window_spacing: f.window_spacing_m.unwrap_or(3.0),
        chimney: f.chimney.unwrap_or(false),
        buttresses: f.buttresses.unwrap_or(false),
        banners: f.banners.unwrap_or(0),
        slits: f.slits_per_wall.unwrap_or(0),
        towers: f.towers.unwrap_or_default(),
        bailey: f.bailey,
        door: f.door.unwrap_or(true),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Front,
    Right,
    Back,
    Left,
}

const SIDES: [Side; 4] = [Side::Front, Side::Right, Side::Back, Side::Left];

impl Side {
    fn name(self) -> &'static str {
        match self {
            Side::Front => "front",
            Side::Right => "right",
            Side::Back => "back",
            Side::Left => "left",
        }
    }
    fn is_end(self) -> bool {
        matches!(self, Side::Left | Side::Right)
    }
    /// Wall frame (outer face at z = 0, x from the left end seen from outside) of a rectangle
    /// `w x d` centred at `c`, base `y`.
    fn frame(self, c: Vec2, w: f32, d: f32, y: f32) -> (Frame, f32) {
        let (hw, hd) = (w * 0.5, d * 0.5);
        let (z, o, len) = match self {
            Side::Front => (Vec3::Z, Vec3::new(c.x - hw, y, c.y + hd), w),
            Side::Right => (Vec3::X, Vec3::new(c.x + hw, y, c.y + hd), d),
            Side::Back => (-Vec3::Z, Vec3::new(c.x + hw, y, c.y - hd), w),
            Side::Left => (-Vec3::X, Vec3::new(c.x - hw, y, c.y - hd), d),
        };
        (
            Frame {
                o,
                x: Vec3::Y.cross(z),
                y: Vec3::Y,
                z,
            },
            len,
        )
    }
}

struct Ctx<'a> {
    kit: &'a Kit,
    st: BuildingStyle,
    m: KitMesh,
    rng: Rng,
    proxy: bool,
    far: bool,
    report: AssemblyReport,
    moss: Option<usize>,
    opts: &'a AssembleOptions,
    trim: Option<Trim>,
}

struct OpeningFlags {
    lit: bool,
    shutters: bool,
}

impl Ctx<'_> {
    /// Opening fittings for this build (trim sheet, available card images).
    fn opening(
        &mut self,
        piece: &kit::OpeningPiece,
        wf: &Frame,
        r: OpeningRect,
        depth: f32,
        masonry: Option<usize>,
        flags: OpeningFlags,
    ) {
        let OpeningFlags { lit, shutters } = flags;
        let opts = self.opts;
        let has = |m: &str| opts.has(m);
        let trim = self.trim.clone();
        let fit = Fit {
            trim: trim.as_ref(),
            available: Some(&has),
        };
        let mut rng = self.rng.fork();
        if kit_openings::emit_opening(
            &mut self.m,
            self.kit,
            piece,
            wf,
            r,
            depth,
            masonry,
            lit,
            shutters,
            &mut rng,
            self.proxy,
            &fit,
        ) {
            self.report.cards += 1;
            if piece
                .card
                .as_ref()
                .is_some_and(|c| c.mode == kit::CardMode::Parallax)
            {
                self.report.parallax_not_run += 1;
            }
        }
        if lit && piece.interior.is_some() {
            let c = wf.p(Vec3::new((r.x0 + r.x1) * 0.5, (r.y0 + r.y1) * 0.5, 0.0));
            self.report.lit_windows.push(AnchorLine::new(c, c, wf.z));
        }
        if piece.kind == OpeningKind::Door {
            self.report.decal_anchors.thresholds.push(AnchorLine::new(
                wf.p(Vec3::new(r.x0, r.y0, 0.0)),
                wf.p(Vec3::new(r.x1, r.y0, 0.0)),
                wf.z,
            ));
        }
        self.report.add("opening", 1);
    }

    fn lay<'b>(&self, c: &'b CoursePiece, stone: &'b dyn Fn(u32) -> usize, moss_p: f32) -> Lay<'b> {
        Lay {
            stone,
            mortar: self.m.slot(&c.mortar_material, 0),
            moss: self.moss.filter(|_| moss_p > 0.0).map(|s| (s, moss_p)),
            proxy: self.proxy,
            subdiv: if c.displacement_m > 0.0 { 2 } else { 1 },
        }
    }

    /// Lay a course run with this kit's stone variants.
    fn run(&mut self, label: &str, run: &Run, moss_p: f32) -> usize {
        let mat = run.piece.material.clone();
        let (start, n) = (
            self.m.slot(&mat, 0),
            self.kit.materials[&mat].variants.max(1),
        );
        let stone = move |k: u32| start + (k % n) as usize;
        let lay = self.lay(run.piece, &stone, moss_p);
        let mut rng = self.rng.fork();
        let n = kit_masonry::lay_run(&mut self.m, run, &lay, &mut rng);
        self.report.add(label, n);
        n
    }
}

/// One opening placed on a wall.
#[derive(Clone)]
struct Placed {
    piece: String,
    rect: OpeningRect,
    lit: bool,
    shutters: bool,
}

/// Openings for one wall of one storey.
#[allow(clippy::too_many_arguments)]
fn layout_openings(
    c: &mut Ctx,
    side: Side,
    storey: u32,
    len: f32,
    h: f32,
    f: &Form,
    margin: f32,
    rail: f32,
    masonry: bool,
) -> Result<Vec<Placed>> {
    let a = &c.kit.assembly;
    let mut out: Vec<Placed> = Vec::new();
    let top = h - rail - 0.08;
    let mut door_span = None;
    if side == Side::Front
        && storey == 0
        && f.door
        && let Some(id) = &a.door
    {
        let o = c.kit.opening(id)?;
        let dw = o.size_m[0].min(len - 2.0 * margin - 0.2);
        let cx = (len * 0.5 + f.door_offset).clamp(margin + dw * 0.5, len - margin - dw * 0.5);
        let y0 = if masonry { 0.0 } else { rail };
        let y1 = (y0 + o.size_m[1]).min(top);
        out.push(Placed {
            piece: id.clone(),
            rect: OpeningRect {
                x0: cx - dw * 0.5,
                x1: cx + dw * 0.5,
                y0,
                y1,
            },
            lit: false,
            shutters: false,
        });
        door_span = Some((cx - dw * 0.5, cx + dw * 0.5));
    }
    // Ground-floor slits in masonry walls when the kit has them.
    let use_slit = masonry && storey == 0 && f.slits > 0 && a.slit.is_some();
    let piece_id = if use_slit {
        a.slit.clone()
    } else {
        a.window.clone()
    };
    let Some(pid) = piece_id else { return Ok(out) };
    let o = c.kit.opening(&pid)?.clone();
    let n = if use_slit {
        f.slits as usize
    } else if f.window_spacing > 0.0 {
        (len / f.window_spacing).floor() as usize
    } else {
        0
    };
    let (ww, wh) = (o.size_m[0], o.size_m[1]);
    let y0 = o.sill_height_m.max(rail + 0.3);
    let y1 = (y0 + wh).min(top);
    if y1 - y0 < 0.25 || n == 0 {
        return Ok(out);
    }
    for k in 0..n {
        let cx = len * (k as f32 + 0.5) / n as f32;
        let (x0, x1) = (cx - ww * 0.5, cx + ww * 0.5);
        if x0 < margin || x1 > len - margin {
            continue;
        }
        if let Some((d0, d1)) = door_span
            && x1 > d0 - 0.45
            && x0 < d1 + 0.45
        {
            continue;
        }
        if out
            .iter()
            .any(|p| x1 > p.rect.x0 - 0.45 && x0 < p.rect.x1 + 0.45)
        {
            continue;
        }
        // Drop some windows for irregularity (never the only window on a front wall).
        if !use_slit && c.rng.f01() < 0.12 && !(side == Side::Front && n == 1) {
            continue;
        }
        let frac = o
            .interior
            .as_ref()
            .map_or(o.lit_fraction, |i| i.lit_fraction);
        let lit = frac > 0.0 && c.rng.f01() < frac;
        let room = |p: &Placed| p.rect.x1 < x0 - ww * 0.5 - 0.1 || p.rect.x0 > x1 + ww * 0.5 + 0.1;
        let shutters = o
            .shutters
            .as_ref()
            .is_some_and(|s| c.rng.f01() < s.probability)
            && x0 - ww * 0.5 > margin * 0.5
            && x1 + ww * 0.5 < len - margin * 0.5
            && out.iter().all(room);
        out.push(Placed {
            piece: pid.clone(),
            rect: OpeningRect { x0, x1, y0, y1 },
            lit,
            shutters,
        });
    }
    out.sort_by(|a, b| a.rect.x0.total_cmp(&b.rect.x0));
    Ok(out)
}

fn sections(kit: &Kit) -> Result<Sections> {
    let a = &kit.assembly;
    let post = kit
        .beam(a.post.as_deref().context("assembly.post")?)?
        .section_m;
    let rail = kit
        .beam(a.rail.as_deref().context("assembly.rail")?)?
        .section_m;
    let stud = a
        .stud
        .as_deref()
        .map(|s| kit.beam(s).map(|b| b.section_m))
        .transpose()?
        .unwrap_or(post);
    let brace = a
        .brace
        .as_deref()
        .map(|s| kit.beam(s).map(|b| b.section_m))
        .transpose()?
        .unwrap_or(stud);
    Ok(Sections {
        post,
        rail,
        stud,
        brace,
    })
}

/// Timber storey wall: plan, members, panels, opening fittings.
#[allow(clippy::too_many_arguments)]
fn timber_wall(
    c: &mut Ctx,
    name: String,
    frame: &Frame,
    len: f32,
    h: f32,
    gable: Option<f32>,
    own_corners: bool,
    openings: &[Placed],
) -> Result<WallPlan> {
    let kit = c.kit;
    let a = &kit.assembly;
    let framing = kit.framing.as_ref().context("framing")?;
    let s = sections(kit)?;
    let region = WallRegion {
        len,
        h,
        gable,
        own_corners,
        corner_w: s.post[1],
    };
    let rects: Vec<OpeningRect> = openings.iter().map(|p| p.rect).collect();
    let mut rng = c.rng.fork();
    let plan = kit_frame::plan_timber_wall(
        framing,
        &s,
        &region,
        &rects,
        c.st.timber_count_scale,
        c.st.timber_jitter_m,
        &mut rng,
    );
    let infill = match kit.piece(a.infill.as_deref().context("assembly.infill")?)? {
        Piece::InfillPanel(p) => p.clone(),
        _ => unreachable!("validated"),
    };
    let beams: BTreeMap<&str, kit::BeamPiece> = [
        ("post", &a.post),
        ("rail", &a.rail),
        ("stud", &a.stud),
        ("brace", &a.brace),
    ]
    .into_iter()
    .filter_map(|(k, id)| {
        id.as_deref()
            .and_then(|id| kit.beam(id).ok())
            .map(|b| (k, b.clone()))
    })
    .collect();
    let bevel = c.st.bevel_m;
    let mut uvs = Vec::new();
    for mem in &plan.members {
        let key = match mem.kind {
            MemberKind::Post | MemberKind::KingPost => "post",
            MemberKind::Stud | MemberKind::Jamb => "stud",
            MemberKind::Brace => "brace",
            _ => "rail",
        };
        let b = beams
            .get(key)
            .or_else(|| beams.get("post"))
            .unwrap()
            .clone();
        let (slot, uv) = beam_look(&c.m, c.trim.as_ref(), &b, &mut c.rng);
        uvs.push((slot, [b.section_m[0], s.post[1]], b.chamfer_m + bevel, uv));
    }
    let infill_mat = infill.material.clone();
    let infill_slots: Vec<usize> = (0..plan.panels.len().max(1))
        .map(|_| c.m.slot(&infill_mat, c.rng.u32()))
        .collect();
    let mut rng2 = c.rng.fork();
    if c.far {
        // One infill face behind all members (wall rectangle plus the gable triangle).
        let far_plan = WallPlan {
            panels: Vec::new(),
            ..plan.clone()
        };
        kit_frame::emit_wall(
            &mut c.m,
            &far_plan,
            frame,
            &uvs,
            &infill_slots,
            &infill,
            true,
            &mut rng2,
            0.0,
        );
        let z = -infill.recess_m;
        let mut outline = vec![Vec2::new(0.0, 0.0), Vec2::new(len, 0.0), Vec2::new(len, h)];
        if let Some(apex) = gable {
            outline.push(Vec2::new(len * 0.5, h + apex));
        }
        outline.push(Vec2::new(0.0, h));
        let pts: Vec<Vec3> = outline
            .iter()
            .map(|p| frame.p(Vec3::new(p.x, p.y, z)))
            .collect();
        c.m.poly(infill_slots[0], &pts, &outline, frame.z);
    } else {
        kit_frame::emit_wall(
            &mut c.m,
            &plan,
            frame,
            &uvs,
            &infill_slots,
            &infill,
            c.proxy,
            &mut rng2,
            c.st.timber_jitter_m * 0.25,
        );
    }
    for poly in &plan.panels {
        for k in 0..poly.len() {
            let (a, b) = (poly[k], poly[(k + 1) % poly.len()]);
            c.report.decal_anchors.beam_plaster.push(AnchorLine::new(
                frame.p(Vec3::new(a.x, a.y, -infill.recess_m)),
                frame.p(Vec3::new(b.x, b.y, -infill.recess_m)),
                frame.z,
            ));
        }
    }
    c.report.add(
        "beam",
        plan.members
            .iter()
            .filter(|m| m.emit && m.kind != MemberKind::Brace)
            .count(),
    );
    c.report.add(
        "brace",
        plan.members
            .iter()
            .filter(|m| m.kind == MemberKind::Brace)
            .count(),
    );
    c.report.add("infill_panel", plan.panels.len());
    for p in openings {
        let piece = kit.opening(&p.piece)?.clone();
        c.opening(
            &piece,
            frame,
            p.rect,
            s.post[1],
            None,
            OpeningFlags {
                lit: p.lit,
                shutters: p.shutters,
            },
        );
    }
    c.report.walls.push((name, plan.clone()));
    Ok(plan)
}

/// Masonry storey wall: coursed stones with holes for the openings, fittings in the holes.
#[allow(clippy::too_many_arguments)]
fn masonry_wall(
    c: &mut Ctx,
    name: String,
    frame: &Frame,
    len: f32,
    y_start: f32,
    y0: f32,
    h: f32,
    gable: Option<f32>,
    own_corners: bool,
    openings: &[Placed],
    course_id: &str,
    visible_from: f32,
) -> Result<()> {
    let kit = c.kit;
    let course = kit.course(course_id)?.clone();
    let dep = course.depth_m;
    let mut holes = Vec::new();
    for p in openings {
        let o = kit.opening(&p.piece)?;
        let below = if o.kind != OpeningKind::Door && o.sill_material.is_some() {
            o.sill_m[0]
        } else {
            0.0
        };
        let above = if o.lintel_material.is_some() {
            o.lintel_height_m
        } else {
            0.0
        };
        holes.push(OpeningRect {
            x0: p.rect.x0,
            x1: p.rect.x1,
            y0: y0 + p.rect.y0 - below,
            y1: y0 + p.rect.y1 + above,
        });
    }
    let ends = if own_corners {
        [[0.0, 0.0], [-dep, -dep]]
    } else {
        [[-dep, -dep], [0.0, 0.0]]
    };
    let base = Frame {
        o: frame.o - frame.y * y0,
        ..*frame
    };
    let path = RunPath::Line(base);
    let top = y0 + h;
    let run = Run {
        piece: &course,
        path,
        len,
        y0: y_start,
        y1: top,
        holes,
        ends,
        closed: false,
        two_sided: false,
        top_cap: false,
        visible_from,
    };
    c.run("ashlar_stone", &run, 0.0);
    if let Some(apex) = gable {
        gable_masonry(c, &course, &base, len, top, apex)?;
    }
    for p in openings {
        let piece = kit.opening(&p.piece)?.clone();
        let reveal = c.m.slot(&course.material, c.rng.u32());
        let r = OpeningRect {
            y0: y0 + p.rect.y0,
            y1: y0 + p.rect.y1,
            ..p.rect
        };
        c.opening(
            &piece,
            &base,
            r,
            dep * 1.6,
            Some(reveal),
            OpeningFlags {
                lit: p.lit,
                shutters: p.shutters,
            },
        );
    }
    c.report
        .masonry_openings
        .push((name, openings.iter().map(|p| p.rect).collect()));
    Ok(())
}

/// Masonry gable triangle: courses whose stones stay under both roof lines.
fn gable_masonry(
    c: &mut Ctx,
    course: &CoursePiece,
    base: &Frame,
    len: f32,
    y0: f32,
    apex: f32,
) -> Result<()> {
    let mut rng = c.rng.fork();
    let levels = kit_masonry::course_levels(y0, y0 + apex, course.course_height_m, &[], &mut rng);
    let mid = len * 0.5;
    let mortar = c.m.slot(&course.mortar_material, 0);
    let mat = course.material.clone();
    let mut stones = 0;
    for w in levels.windows(2) {
        let (ya, yb) = (w[0], w[1]);
        // Allowed half-width under the roof line at the course top.
        let half = mid * (1.0 - (yb - y0) / apex);
        if half < 0.15 {
            // Close the apex with the mortar face.
            let half_lo = mid * (1.0 - (ya - y0) / apex);
            let pts = [
                base.p(Vec3::new(mid - half_lo, ya, -course.mortar_depth_m)),
                base.p(Vec3::new(mid + half_lo, ya, -course.mortar_depth_m)),
                base.p(Vec3::new(mid, y0 + apex, -course.mortar_depth_m)),
            ];
            c.m.poly(mortar, &pts, &[Vec2::ZERO, Vec2::X, Vec2::Y], base.z);
            break;
        }
        let half_lo = mid * (1.0 - (ya - y0) / apex);
        let z = -course.mortar_depth_m;
        let pts = [
            base.p(Vec3::new(mid - half_lo, ya, z)),
            base.p(Vec3::new(mid + half_lo, ya, z)),
            base.p(Vec3::new(mid + half, yb, z)),
            base.p(Vec3::new(mid - half, yb, z)),
        ];
        let uvs = [
            Vec2::new(mid - half_lo, ya),
            Vec2::new(mid + half_lo, ya),
            Vec2::new(mid + half, yb),
            Vec2::new(mid - half, yb),
        ];
        c.m.poly(mortar, &pts, &uvs, base.z);
        let sub = Run {
            piece: course,
            path: RunPath::Line(*base),
            len,
            y0: ya,
            y1: yb,
            holes: vec![
                OpeningRect {
                    x0: -1.0,
                    x1: mid - half,
                    y0: ya - 1.0,
                    y1: yb + 1.0,
                },
                OpeningRect {
                    x0: mid + half,
                    x1: len + 1.0,
                    y0: ya - 1.0,
                    y1: yb + 1.0,
                },
            ],
            ends: [[0.0; 2]; 2],
            closed: false,
            two_sided: false,
            top_cap: false,
            visible_from: f32::NEG_INFINITY,
        };
        let (start, n) = (c.m.slot(&mat, 0), c.kit.materials[&mat].variants.max(1));
        let stone = move |k: u32| start + (k % n) as usize;
        let lay = Lay {
            stone: &stone,
            mortar,
            moss: None,
            proxy: c.proxy,
            subdiv: if course.displacement_m > 0.0 { 2 } else { 1 },
        };
        stones += kit_masonry::lay_run(&mut c.m, &sub, &lay, &mut rng);
    }
    c.report.add("ashlar_stone", stones);
    Ok(())
}

/// Assemble one building at `detail` (every kit material assumed available).
pub fn assemble(
    kit: &Kit,
    over: &BuildingForm,
    style: &BuildingStyle,
    detail: Detail,
) -> Result<(Mesh, Vec<Slot>, AssemblyReport)> {
    assemble_with(kit, over, style, detail, &AssembleOptions::default())
}

/// [`assemble`] with build options (available materials for trim and cards).
pub fn assemble_with(
    kit: &Kit,
    over: &BuildingForm,
    style: &BuildingStyle,
    detail: Detail,
    opts: &AssembleOptions,
) -> Result<(Mesh, Vec<Slot>, AssemblyReport)> {
    kit::validate(kit)?;
    let f = resolve(kit, over)?;
    let st = style.sanitized();
    let mut c = Ctx {
        kit,
        st: st.clone(),
        m: KitMesh::new(kit),
        rng: Rng::new(st.seed ^ hash_str(0x6b17, &kit.id)),
        proxy: detail != Detail::Full,
        far: detail == Detail::Far,
        report: AssemblyReport::default(),
        moss: None,
        opts,
        trim: None,
    };
    c.trim = kit
        .trim
        .as_ref()
        .filter(|t| opts.has(&t.material))
        .map(|t| Trim {
            slot: c.m.slot(&t.material, 0),
            sheet: t.clone(),
        });
    c.report.trim_used = c.trim.is_some();
    c.moss = kit
        .assembly
        .moss
        .as_deref()
        .filter(|_| st.moss > 0.0)
        .map(|m| c.m.slot(m, 0));
    let a = kit.assembly.clone();
    let keep_c = f
        .bailey
        .as_ref()
        .map_or(Vec2::ZERO, |b| Vec2::from(b.keep_offset_m));

    // Storeys.
    let s_timber = sections(kit).ok();
    let jetty = a.jetty.as_deref().map(|j| match kit.piece(j) {
        Ok(Piece::Jetty(p)) => Ok(p.clone()),
        _ => anyhow::bail!("assembly.jetty must be a jetty piece"),
    });
    let jetty = jetty.transpose()?;
    let overhang = jetty
        .as_ref()
        .filter(|_| f.jetty)
        .map(|j| j.overhang_m + st.overhang_m)
        .unwrap_or(0.0);
    let joist_h = jetty
        .as_ref()
        .and_then(|j| kit.beam(&j.joist).ok())
        .map_or(0.0, |b| b.section_m[1]);
    let mut y = f.plinth;
    let mut tops = Vec::new();
    for k in 0..f.floors {
        let wall = if k == 0 {
            a.wall
        } else {
            a.upper_wall.unwrap_or(a.wall)
        };
        let jettied = k > 0 && overhang > 0.0 && wall == WallKind::TimberFrame;
        if jettied {
            y += joist_h;
        }
        let d_k = if k > 0 { f.d + 2.0 * overhang } else { f.d };
        let w_k = f.w;
        let last = k + 1 == f.floors;
        for side in SIDES {
            let (frame, len) = side.frame(keep_c, w_k, d_k, y);
            let gable_apex = (last && side.is_end() && f.roof == RoofType::Gable)
                .then(|| d_k * 0.5 * f.pitch.to_radians().tan());
            let name = format!("storey{k}:{}", side.name());
            if k == 0 {
                let proud = if a.plinth.is_some() && f.plinth > 0.0 {
                    0.07
                } else {
                    0.0
                };
                let foot = Vec3::new(frame.o.x, 0.0, frame.o.z) + frame.z * proud;
                c.report.decal_anchors.wall_base.push(AnchorLine::new(
                    foot,
                    foot + frame.x * len,
                    frame.z,
                ));
            }
            match wall {
                WallKind::TimberFrame => {
                    let s = s_timber.context("timber walls need post/rail sections")?;
                    let margin = s.post[0] + s.stud[0] + 0.12;
                    let openings = layout_openings(
                        &mut c, side, k, len, f.storey, &f, margin, s.rail[0], false,
                    )?;
                    timber_wall(
                        &mut c,
                        name,
                        &frame,
                        len,
                        f.storey,
                        gable_apex,
                        !side.is_end(),
                        &openings,
                    )?;
                }
                WallKind::Masonry => {
                    let cid = a.masonry.clone().context("assembly.masonry")?;
                    let margin = 0.55;
                    let openings =
                        layout_openings(&mut c, side, k, len, f.storey, &f, margin, 0.0, true)?;
                    let ground = k == 0 && (f.plinth <= 0.0 || a.plinth.is_none());
                    let (y_start, vis) = if ground {
                        (-f.foundation, -0.15)
                    } else {
                        (y, y)
                    };
                    masonry_wall(
                        &mut c,
                        name,
                        &frame,
                        len,
                        y_start,
                        y,
                        f.storey,
                        gable_apex,
                        !side.is_end(),
                        &openings,
                        &cid,
                        vis,
                    )?;
                }
            }
        }
        if jettied && let Some(j) = &jetty {
            jetty_geometry(&mut c, j, &f, keep_c, y - joist_h, joist_h, overhang)?;
        }
        tops.push((y, w_k, d_k));
        y += f.storey;
    }
    let y_top = y;
    let (_, w_t, d_t) = *tops.last().unwrap();

    // Plinth.
    if let Some(pid) = &a.plinth
        && f.plinth > 0.0
    {
        let course = kit.course(pid)?.clone();
        let proud = 0.07;
        let (pw, pd) = (f.w + 2.0 * proud, f.d + 2.0 * proud);
        let door = (a.door.is_some() && f.door).then(|| {
            let o = kit.opening(a.door.as_deref().unwrap()).ok()?;
            Some(o.size_m[0])
        });
        for side in SIDES {
            let (frame, len) = side.frame(keep_c, pw, pd, 0.0);
            let dep = course.depth_m;
            let ends = if !side.is_end() {
                [[0.0, 0.0], [-dep, -dep]]
            } else {
                [[-dep, -dep], [0.0, 0.0]]
            };
            let run = Run {
                piece: &course,
                path: RunPath::Line(frame),
                len,
                y0: -f.foundation,
                y1: f.plinth,
                holes: vec![],
                ends,
                closed: false,
                two_sided: false,
                top_cap: true,
                visible_from: -0.12,
            };
            c.run("plinth_stone", &run, st.moss * 0.4);
        }
        // Door steps up to the threshold.
        if let Some(Some(dw)) = door
            && f.plinth > 0.12
        {
            let steps = (f.plinth / 0.2).ceil() as u32;
            let rise = f.plinth / steps as f32;
            let s_slot = c.m.slot(&course.material, c.rng.u32());
            let s_timber = s_timber.map_or(0.2, |s| s.post[0] + s.stud[0] + 0.12);
            let dx = (f.w * 0.5 + f.door_offset)
                .clamp(s_timber + dw * 0.5, f.w - s_timber - dw * 0.5)
                - f.w * 0.5;
            for i in 0..steps {
                let h = rise * (i + 1) as f32;
                let depth = 0.34 * (steps - i) as f32;
                let fr = Frame {
                    o: Vec3::new(
                        keep_c.x + dx,
                        h * 0.5,
                        keep_c.y + pd * 0.5 + depth * 0.5 - 0.02,
                    ),
                    x: Vec3::X,
                    y: Vec3::Y,
                    z: Vec3::Z,
                };
                let uv = UvXf::random(&mut c.rng, 0.8, 4.0, 1.0);
                if c.proxy || course.displacement_m <= 0.0 {
                    c.m.chamfer_box(
                        s_slot,
                        &fr,
                        Vec3::new(dw * 0.5 + 0.2, h * 0.5, depth * 0.5),
                        if c.proxy { 0.0 } else { 0.03 },
                        uv,
                    );
                } else {
                    let seed = c.rng.u32();
                    c.m.stone(
                        s_slot,
                        &fr,
                        Vec3::new(dw * 0.5 + 0.2, h * 0.5, depth * 0.5),
                        course.roundness * 0.5,
                        course.displacement_m * 0.5,
                        seed,
                        2,
                        uv,
                    );
                }
            }
            c.report.add("plinth_stone", steps as usize);
        }
    }

    // Roof.
    let roof_mark = c.m.mark();
    let roof_piece = a
        .roof
        .as_deref()
        .map(|r| kit.piece(r))
        .transpose()?
        .cloned();
    let lay = kit_roof::layout(f.roof, w_t, d_t, y_top, f.pitch, f.eave, f.verge);
    let lay = RoofOffset::apply(lay, keep_c);
    if f.roof != RoofType::Flat {
        for p in &lay.planes {
            let n = p.normal();
            let up = n.cross((p.eave_r - p.eave_l).normalize());
            c.report.decal_anchors.under_eave.push(AnchorLine::new(
                p.eave_l,
                p.eave_r,
                -(up + n * 0.3),
            ));
        }
    }
    let mut deck = 0.0;
    match (&roof_piece, f.roof) {
        (_, RoofType::Flat) => {}
        (Some(Piece::Thatch(th)), _) => {
            let mut rng = c.rng.fork();
            for p in &lay.planes {
                let n = kit_roof::thatch(
                    &mut c.m,
                    th,
                    p,
                    st.thatch_thickness_m,
                    st.thatch_edge_noise,
                    c.proxy,
                    &mut rng,
                );
                c.report
                    .add("thatch_layer", n.min(th.layers as usize).max(1));
            }
            kit_roof::thatch_ridge(
                &mut c.m,
                th,
                &lay.planes,
                [lay.ridge.0, lay.ridge.1],
                st.thatch_thickness_m,
                c.proxy,
                &mut rng,
            );
            for (h0, h1) in &lay.hips {
                kit_roof::thatch_ridge(
                    &mut c.m,
                    &kit::ThatchPiece {
                        ridge_cap_m: 0.0,
                        ..th.clone()
                    },
                    &[],
                    [*h0, *h1],
                    st.thatch_thickness_m,
                    c.proxy,
                    &mut rng,
                );
            }
            if let (Some(ms), false) = (c.moss, c.proxy) {
                let lift = kit_roof::thatch_top(th, st.thatch_thickness_m) * 0.75;
                for p in &lay.planes {
                    kit_roof::moss_pads(&mut c.m, ms, p, lift, st.moss, &mut rng);
                }
            }
        }
        (Some(Piece::RoofTiles(t)), _) => {
            deck = 0.06;
            let mut rng = c.rng.fork();
            for p in &lay.planes {
                let moss = c.moss.map(|s| (s, st.moss));
                let n = kit_roof::tiles(&mut c.m, t, p, moss, c.proxy, &mut rng);
                c.report.add("roof_tile", n);
            }
            let lift = t.thickness_m * 2.0;
            kit_roof::tile_cap(&mut c.m, t, lay.ridge.0, lay.ridge.1, lift, &mut rng);
            for (h0, h1) in &lay.hips {
                kit_roof::tile_cap(&mut c.m, t, *h0, *h1, lift, &mut rng);
            }
        }
        _ => {}
    }
    if f.roof != RoofType::Flat {
        if let Some(bid) = &a.barge
            && f.roof == RoofType::Gable
        {
            let b = kit.beam(bid)?.clone();
            let mut rng = c.rng.fork();
            for p in &lay.planes {
                kit_roof::barge(&mut c.m, &b, p, deck, c.proxy, c.trim.as_ref(), &mut rng);
            }
            c.report.add("beam", 2 * lay.planes.len());
        }
        if let Some(eid) = &a.eave
            && let Ok(Piece::Eave(e)) = kit.piece(eid)
        {
            let e = e.clone();
            let mut rng = c.rng.fork();
            for p in &lay.planes {
                let n = kit_roof::eaves(
                    &mut c.m,
                    kit,
                    &e,
                    p,
                    deck,
                    0.9,
                    c.proxy,
                    c.trim.as_ref(),
                    &mut rng,
                )?;
                c.report.add("eave", n);
            }
        }
        // Sag: ridge and slopes droop toward mid-span, eaves at the ends stay put.
        if st.sag_m > 0.0 {
            let x0 = keep_c.x - w_t * 0.5 - f.verge.max(f.eave);
            let x1 = keep_c.x + w_t * 0.5 + f.verge.max(f.eave);
            let (ey, ry) = (lay.eave_y, lay.ridge_y);
            let sag = st.sag_m;
            c.m.deform_since(&roof_mark, |p| {
                let u = ((p.x - x0) / (x1 - x0)).clamp(0.0, 1.0);
                let h = ((p.y - ey) / (ry - ey).max(0.1)).clamp(0.0, 1.2);
                p - Vec3::Y * (sag * 4.0 * u * (1.0 - u) * h)
            });
        }
    } else {
        flat_top(&mut c, &f, keep_c, w_t, d_t, y_top)?;
    }

    // Chimney.
    if f.chimney
        && let Some(cid) = &a.chimney
        && let Ok(Piece::Chimney(ch)) = kit.piece(cid)
    {
        let ch = ch.clone();
        chimney(&mut c, &ch, &f, keep_c, y_top, lay.ridge_y)?;
    }

    // Masonry extras on the main block.
    if f.buttresses
        && let Some(bid) = &a.buttress
        && let Ok(Piece::Buttress(b)) = kit.piece(bid)
    {
        let b = b.clone();
        let mat = b.material.clone();
        let (start, n) = (c.m.slot(&mat, 0), kit.materials[&mat].variants.max(1));
        let stone = move |k: u32| start + (k % n) as usize;
        let mut rng = c.rng.fork();
        let mut count = 0;
        for side in SIDES {
            let (frame, len) = side.frame(keep_c, f.w, f.d, 0.0);
            let path = RunPath::Line(frame);
            let nb = ((len - 1.0) / b.spacing_m).floor().max(0.0) as usize;
            for k in 1..=nb {
                let s = len * k as f32 / (nb + 1) as f32;
                // Keep clear of openings on the ground floor.
                let clear = c
                    .report
                    .masonry_openings
                    .iter()
                    .filter(|(n, _)| n == &format!("storey0:{}", side.name()))
                    .flat_map(|(_, r)| r.iter())
                    .all(|r| s + b.width_m * 0.5 + 0.2 < r.x0 || s - b.width_m * 0.5 - 0.2 > r.x1);
                if !clear {
                    continue;
                }
                kit_masonry::buttress(
                    &mut c.m,
                    &b,
                    &path,
                    s,
                    -0.3,
                    f.plinth + f.storey * f.floors as f32 * b.height_fraction,
                    &stone,
                    c.proxy,
                    &mut rng,
                );
                count += 1;
            }
        }
        c.report.add("buttress", count);
    }
    if f.banners > 0
        && let Some(bid) = &a.banner
        && let Ok(Piece::Banner(b)) = kit.piece(bid)
    {
        let b = b.clone();
        let (frame, len) = Side::Front.frame(keep_c, f.w, f.d, 0.0);
        let slot = c.m.slot(&b.material, 0);
        for k in 0..f.banners {
            let s = len * (k as f32 + 0.5) / f.banners as f32;
            let top = y_top - 0.6;
            let fr = Frame {
                o: frame.p(Vec3::new(s, top, 0.08)),
                ..frame
            };
            if !c.proxy {
                c.m.cloth(
                    slot,
                    &fr,
                    b.size_m[0],
                    b.size_m[1],
                    b.folds,
                    b.fold_depth_m,
                    c.rng.u32(),
                    true,
                );
                if let Some(rm) = &b.rod_material {
                    let rs = c.m.slot(rm, 0);
                    c.m.cylinder(
                        rs,
                        fr.p(Vec3::new(-b.size_m[0] * 0.6, 0.02, 0.0)),
                        fr.p(Vec3::new(b.size_m[0] * 0.6, 0.02, 0.0)),
                        0.025,
                        0.025,
                        6,
                        true,
                        UvXf::default(),
                    );
                }
            } else {
                let p = |x: f32, y: f32| fr.p(Vec3::new(x, y, 0.0));
                let (hw, h) = (b.size_m[0] * 0.5, b.size_m[1]);
                c.m.quad_uv(
                    slot,
                    [p(-hw, 0.0), p(hw, 0.0), p(hw, -h), p(-hw, -h)],
                    fr.z,
                    |q| Vec2::new(q.x, q.y),
                );
            }
        }
        c.report.add("banner", f.banners as usize);
    }

    // Towers and bailey.
    for (k, t) in f.towers.clone().iter().enumerate() {
        tower(&mut c, t, &f, k as u32)?;
    }
    if let Some(b) = f.bailey.clone() {
        bailey(&mut c, &b, &f)?;
    }

    // Lean the whole building (shear from the ground up).
    if st.lean_deg > 0.0 {
        let a = c.rng.f01() * std::f32::consts::TAU;
        let dir = Vec3::new(a.cos(), 0.0, a.sin()) * st.lean_deg.to_radians().tan();
        c.m.deform_all(|p| p + dir * p.y.max(0.0));
        c.report.decal_anchors.deform(|p| p + dir * p.y.max(0.0));
        for l in &mut c.report.lit_windows {
            let p = Vec3::from(l.a) + dir * l.a[1].max(0.0);
            l.a = p.to_array();
            l.b = p.to_array();
        }
    }
    let mut report = std::mem::take(&mut c.report);
    report.triangles = c.m.triangles();
    let (mesh, slots) = c.m.finish();
    ensure!(
        !mesh.parts.is_empty(),
        "kit `{}` produced no geometry",
        kit.id
    );
    if !opts.skip_texel_lint {
        report.texel = crate::kit_texel::lint(kit, &mesh, &slots);
    }
    Ok((mesh, slots, report))
}

/// Roof layout shifted by the main block's offset inside a bailey.
struct RoofOffset;

impl RoofOffset {
    fn apply(mut l: kit_roof::RoofLayout, c: Vec2) -> kit_roof::RoofLayout {
        let o = Vec3::new(c.x, 0.0, c.y);
        for p in &mut l.planes {
            p.eave_l += o;
            p.eave_r += o;
            p.ridge_l += o;
            p.ridge_r += o;
        }
        l.ridge = (l.ridge.0 + o, l.ridge.1 + o);
        for h in &mut l.hips {
            h.0 += o;
            h.1 += o;
        }
        l
    }
}

/// Joists projecting under a jettied storey (front and back), rim boards behind them, soffit
/// boards between them and knee brackets from the posts below.
fn jetty_geometry(
    c: &mut Ctx,
    j: &kit::JettyPiece,
    f: &Form,
    kc: Vec2,
    y_base: f32,
    jh: f32,
    oh: f32,
) -> Result<()> {
    let joist = c.kit.beam(&j.joist)?.clone();
    let soffit = c.m.slot(&j.soffit_material, 0);
    let n = ((f.w / j.joist_spacing_m).floor() as usize).max(2);
    let mut count = 0;
    for sz in [1.0f32, -1.0] {
        let z_wall = kc.y + sz * f.d * 0.5;
        for k in 0..=n {
            let x = kc.x - f.w * 0.5
                + joist.section_m[0] * 0.5
                + (f.w - joist.section_m[0]) * k as f32 / n as f32;
            let a = Vec3::new(x, y_base + jh * 0.5, z_wall - sz * 0.45);
            let b = Vec3::new(x, y_base + jh * 0.5, z_wall + sz * (oh + 0.05));
            let (slot, uv) = beam_look(&c.m, c.trim.as_ref(), &joist, &mut c.rng);
            c.m.beam(
                slot,
                [a, b],
                Vec3::Y,
                [joist.section_m[0], jh],
                if c.proxy {
                    0.0
                } else {
                    joist.chamfer_m + c.st.bevel_m
                },
                uv,
            );
            count += 1;
        }
        // Rim board behind the joists (closes the floor void).
        let z = z_wall - sz * 0.05;
        let (x0, x1) = (kc.x - f.w * 0.5, kc.x + f.w * 0.5);
        let pts = [
            Vec3::new(x0, y_base, z),
            Vec3::new(x1, y_base, z),
            Vec3::new(x1, y_base + jh, z),
            Vec3::new(x0, y_base + jh, z),
        ];
        c.m.quad_uv(soffit, pts, Vec3::Z * sz, |q| Vec2::new(q.x, q.y));
        // Soffit under the overhang.
        let (za, zb) = (z_wall, z_wall + sz * oh);
        let yb = y_base + jh - 0.002;
        c.m.quad_uv(
            soffit,
            [
                Vec3::new(x0, yb, za),
                Vec3::new(x1, yb, za),
                Vec3::new(x1, yb, zb),
                Vec3::new(x0, yb, zb),
            ],
            -Vec3::Y,
            |q| Vec2::new(q.x, q.z),
        );
        // Side faces of the overhang void.
        for (x, sx) in [(x0, -1.0f32), (x1, 1.0)] {
            c.m.quad_uv(
                soffit,
                [
                    Vec3::new(x, y_base, za),
                    Vec3::new(x, y_base, zb),
                    Vec3::new(x, y_base + jh, zb),
                    Vec3::new(x, y_base + jh, za),
                ],
                Vec3::X * sx,
                |q| Vec2::new(q.z, q.y),
            );
        }
        // Brackets under the corners.
        if let Some(bid) = &j.bracket
            && !c.proxy
        {
            let br = c.kit.beam(bid)?.clone();
            for x in [x0 + 0.12, x1 - 0.12] {
                let foot = Vec3::new(x, y_base - 0.85, z_wall - sz * 0.08);
                let head = Vec3::new(x, y_base + jh * 0.3, z_wall + sz * oh * 0.8);
                let (slot, uv) = beam_look(&c.m, c.trim.as_ref(), &br, &mut c.rng);
                c.m.beam(slot, [foot, head], Vec3::X, br.section_m, br.chamfer_m, uv);
                count += 1;
            }
        }
    }
    c.report.add("jetty_joist", count);
    Ok(())
}

/// Flat crenellated top: parapets on all four walls and a stone deck.
fn flat_top(c: &mut Ctx, f: &Form, kc: Vec2, w: f32, d: f32, y_top: f32) -> Result<()> {
    let a = &c.kit.assembly;
    let deck_mat = a
        .masonry
        .as_deref()
        .map(|m| c.kit.course(m))
        .transpose()?
        .map(|cp| cp.mortar_material.clone());
    if let Some(dm) = deck_mat {
        let s = c.m.slot(&dm, 0);
        let (hw, hd) = (w * 0.5, d * 0.5);
        let p = |x: f32, z: f32| Vec3::new(kc.x + x, y_top + 0.01, kc.y + z);
        c.m.quad_uv(
            s,
            [p(-hw, -hd), p(hw, -hd), p(hw, hd), p(-hw, hd)],
            Vec3::Y,
            |q| Vec2::new(q.x, q.z),
        );
    }
    let Some(cid) = a.crenellation.clone() else {
        return Ok(());
    };
    let Ok(Piece::Crenellation(cr)) = c.kit.piece(&cid) else {
        return Ok(());
    };
    let cr = cr.clone();
    let course = c.kit.course(&cr.course)?.clone();
    let mut n = 0;
    for side in SIDES {
        let (frame, len) = side.frame(kc, w, d, 0.0);
        let mat = course.material.clone();
        let (start, nv) = (c.m.slot(&mat, 0), c.kit.materials[&mat].variants.max(1));
        let stone = move |k: u32| start + (k % nv) as usize;
        let lay = c.lay(&course, &stone, c.st.moss * 0.5);
        let mut rng = c.rng.fork();
        n += kit_masonry::crenellate(
            &mut c.m,
            &cr,
            &course,
            RunPath::Line(frame),
            len,
            y_top,
            false,
            &lay,
            &mut rng,
        );
    }
    let _ = f;
    c.report.add("crenellation", n);
    Ok(())
}

/// Chimney stack laid in courses, with a cap slab and a pot.
fn chimney(
    c: &mut Ctx,
    ch: &kit::ChimneyPiece,
    f: &Form,
    kc: Vec2,
    y_top: f32,
    ridge_y: f32,
) -> Result<()> {
    let course = c.kit.course(&ch.course)?.clone();
    let [cw, cd] = ch.section_m;
    let side = if c.rng.f01() < 0.5 { -1.0 } else { 1.0 };
    let (centre, y0) = match ch.place {
        kit::ChimneyPlace::Gable => (
            Vec2::new(
                kc.x + side * (f.w * 0.5 + cd * 0.5 - 0.05),
                kc.y + c.rng.sym(f.d * 0.15),
            ),
            -0.3,
        ),
        kit::ChimneyPlace::Ridge => (
            Vec2::new(kc.x + side * f.w * 0.22, kc.y + c.rng.sym(0.3)),
            y_top - 0.4,
        ),
    };
    let y1 = ridge_y + ch.above_ridge_m;
    // For a gable stack the long side faces outward along X.
    let (sw, sd) = match ch.place {
        kit::ChimneyPlace::Gable => (cd, cw),
        kit::ChimneyPlace::Ridge => (cw, cd),
    };
    let course = CoursePiece {
        depth_m: course.depth_m.min(sw.min(sd) * 0.45),
        ..course
    };
    for s in SIDES {
        let (frame, len) = s.frame(centre, sw, sd, 0.0);
        let dep = course.depth_m;
        let ends = if !s.is_end() {
            [[0.0, 0.0], [-dep, -dep]]
        } else {
            [[-dep, -dep], [0.0, 0.0]]
        };
        let run = Run {
            piece: &course,
            path: RunPath::Line(frame),
            len,
            y0,
            y1,
            holes: vec![],
            ends,
            closed: false,
            two_sided: false,
            top_cap: false,
            visible_from: if y0 < 0.0 { -0.1 } else { y0 },
        };
        c.run("chimney_stone", &run, 0.0);
    }
    let cap = c.m.slot(&ch.cap_material, c.rng.u32());
    let fr = Frame {
        o: Vec3::new(centre.x, y1 + 0.06, centre.y),
        x: Vec3::X,
        y: Vec3::Y,
        z: Vec3::Z,
    };
    c.m.chamfer_box(
        cap,
        &fr,
        Vec3::new(sw * 0.5 + 0.06, 0.06, sd * 0.5 + 0.06),
        if c.proxy { 0.0 } else { 0.015 },
        UvXf::random(&mut c.rng, 0.5, 0.0, 1.0),
    );
    if ch.pot_height_m > 0.0 {
        let base = Vec3::new(centre.x, y1 + 0.12, centre.y);
        c.m.cylinder(
            cap,
            base,
            base + Vec3::Y * ch.pot_height_m,
            0.12,
            0.09,
            if c.proxy { 6 } else { 12 },
            true,
            UvXf {
                end_scale: 1.0,
                ..Default::default()
            },
        );
    }
    c.report.add("chimney", 1);
    Ok(())
}

/// Round tower: drum courses, arrow slits, a cone roof or a crenellated top.
fn tower(c: &mut Ctx, t: &kit::TowerForm, f: &Form, k: u32) -> Result<()> {
    let a = c.kit.assembly.clone();
    let cid = a
        .tower
        .clone()
        .or(a.masonry.clone())
        .context("towers need assembly.tower or masonry")?;
    let course = c.kit.course(&cid)?.clone();
    let centre = Vec3::new(t.at_m[0], 0.0, t.at_m[1]);
    let a0 = c.rng.f01() * std::f32::consts::TAU;
    let path = RunPath::Arc {
        c: centre,
        r: t.radius_m,
        a0,
    };
    let circ = std::f32::consts::TAU * t.radius_m;
    // Slits: a few per level, staggered.
    let mut holes = Vec::new();
    let mut fittings = Vec::new();
    if let Some(sid) = &a.slit {
        let o = c.kit.opening(sid)?.clone();
        let levels = ((t.height_m - 2.5) / 3.2).floor().max(0.0) as u32;
        for l in 0..levels {
            let per = 3u32;
            for q in 0..per {
                let s =
                    circ * (q as f32 + 0.5 * (l % 2) as f32 + 0.17 * k as f32) / per as f32 % circ;
                let y0 = 1.6 + l as f32 * 3.2;
                let r = OpeningRect {
                    x0: s - o.size_m[0] * 0.5,
                    x1: s + o.size_m[0] * 0.5,
                    y0,
                    y1: y0 + o.size_m[1],
                };
                if r.x0 < 0.05 || r.x1 > circ - 0.05 {
                    continue;
                }
                let below = if o.sill_material.is_some() {
                    o.sill_m[0]
                } else {
                    0.0
                };
                let above = if o.lintel_material.is_some() {
                    o.lintel_height_m
                } else {
                    0.0
                };
                holes.push(OpeningRect {
                    y0: r.y0 - below,
                    y1: r.y1 + above,
                    ..r
                });
                fittings.push((o.clone(), r));
            }
        }
    }
    let top = t.height_m;
    let run = Run {
        piece: &course,
        path,
        len: circ,
        y0: -f.foundation,
        y1: top,
        holes,
        ends: [[0.0; 2]; 2],
        closed: true,
        two_sided: false,
        top_cap: false,
        visible_from: -0.15,
    };
    c.run("ashlar_stone", &run, c.st.moss * 0.3);
    for (o, r) in fittings {
        let s = (r.x0 + r.x1) * 0.5;
        let fr = path.at(s, 0.0);
        let local = OpeningRect {
            x0: -(r.x1 - r.x0) * 0.5,
            x1: (r.x1 - r.x0) * 0.5,
            ..r
        };
        let reveal = c.m.slot(&course.material, c.rng.u32());
        let fr = Frame {
            o: fr.o - fr.y * fr.o.y,
            ..fr
        };
        c.opening(
            &o,
            &fr,
            local,
            course.depth_m * 1.8,
            Some(reveal),
            OpeningFlags {
                lit: false,
                shutters: false,
            },
        );
    }
    // Floor disk closing the drum top.
    let floor = c.m.slot(&course.mortar_material, 0);
    let ring: Vec<Vec3> = (0..24)
        .map(|i| {
            let a = i as f32 / 24.0 * std::f32::consts::TAU;
            centre + Vec3::new(a.cos() * t.radius_m, top + 0.01, a.sin() * t.radius_m)
        })
        .collect();
    let uvs: Vec<Vec2> = ring.iter().map(|p| Vec2::new(p.x, p.z)).collect();
    c.m.poly(floor, &ring, &uvs, Vec3::Y);
    match t.roof {
        TowerRoof::Cone => {
            let rid = a.tower_roof.clone().or(a.roof.clone());
            if let Some(rid) = rid
                && let Ok(Piece::RoofTiles(tp)) = c.kit.piece(&rid)
            {
                let tp = tp.clone();
                let eave = 0.35;
                let tan_h = t.radius_m * t.cone_ratio;
                let base = centre + Vec3::Y * (top - eave * t.cone_ratio);
                let mut rng = c.rng.fork();
                let n = kit_roof::cone_tiles(
                    &mut c.m,
                    &tp,
                    base,
                    t.radius_m + eave,
                    tan_h + eave * t.cone_ratio,
                    c.proxy,
                    &mut rng,
                );
                c.report.add("roof_tile", n);
                // Finial.
                let apex = base + Vec3::Y * (tan_h + eave * t.cone_ratio);
                let s = c.m.slot(&tp.material, 0);
                c.m.cylinder(
                    s,
                    apex - Vec3::Y * 0.2,
                    apex + Vec3::Y * 0.9,
                    0.05,
                    0.01,
                    6,
                    false,
                    UvXf::default(),
                );
            }
        }
        TowerRoof::Crenellated => {
            if let Some(crid) = &a.crenellation
                && let Ok(Piece::Crenellation(cr)) = c.kit.piece(crid)
            {
                let cr = cr.clone();
                let cc = c.kit.course(&cr.course)?.clone();
                let mat = cc.material.clone();
                let (start, nv) = (c.m.slot(&mat, 0), c.kit.materials[&mat].variants.max(1));
                let stone = move |k: u32| start + (k % nv) as usize;
                let lay = c.lay(&cc, &stone, c.st.moss * 0.5);
                let mut rng = c.rng.fork();
                let n = kit_masonry::crenellate(
                    &mut c.m, &cr, &cc, path, circ, top, true, &lay, &mut rng,
                );
                c.report.add("crenellation", n);
            }
        }
    }
    c.report.add("tower", 1);
    Ok(())
}

/// Curtain walls around the main block, crenellated, with a gate on the front.
fn bailey(c: &mut Ctx, b: &kit::BaileyForm, f: &Form) -> Result<()> {
    let a = c.kit.assembly.clone();
    let cid = a.masonry.clone().context("bailey needs assembly.masonry")?;
    let course = c.kit.course(&cid)?.clone();
    let course = CoursePiece {
        depth_m: b.wall_thickness_m.max(course.depth_m),
        ..course
    };
    let [bw, bd] = b.footprint_m;
    let dep = course.depth_m;
    for side in SIDES {
        let (frame, len) = side.frame(Vec2::ZERO, bw, bd, 0.0);
        let mut holes = Vec::new();
        let mut gate = None;
        if side == Side::Front
            && let (Some(g), Some(did)) = (b.gate_m, &a.door)
        {
            let r = OpeningRect {
                x0: len * 0.5 - g[0] * 0.5,
                x1: len * 0.5 + g[0] * 0.5,
                y0: 0.0,
                y1: g[1],
            };
            let o = c.kit.opening(did)?;
            let above = if o.lintel_material.is_some() {
                o.lintel_height_m
            } else {
                0.0
            };
            holes.push(OpeningRect {
                y1: r.y1 + above,
                ..r
            });
            gate = Some((o.clone(), r));
        }
        let ends = if !side.is_end() {
            [[0.0, 0.0], [-dep, -dep]]
        } else {
            [[-dep, -dep], [0.0, 0.0]]
        };
        let run = Run {
            piece: &course,
            path: RunPath::Line(frame),
            len,
            y0: -f.foundation,
            y1: b.wall_height_m,
            holes,
            ends,
            closed: false,
            two_sided: true,
            top_cap: true,
            visible_from: -0.15,
        };
        c.run("ashlar_stone", &run, c.st.moss * 0.3);
        if let Some((o, r)) = gate {
            let reveal = c.m.slot(&course.material, c.rng.u32());
            c.opening(
                &o,
                &frame,
                r,
                dep,
                Some(reveal),
                OpeningFlags {
                    lit: false,
                    shutters: false,
                },
            );
        }
        if let Some(crid) = &a.crenellation
            && let Ok(Piece::Crenellation(cr)) = c.kit.piece(crid)
        {
            let cr = cr.clone();
            let cc = c.kit.course(&cr.course)?.clone();
            let mat = cc.material.clone();
            let (start, nv) = (c.m.slot(&mat, 0), c.kit.materials[&mat].variants.max(1));
            let stone = move |k: u32| start + (k % nv) as usize;
            let lay = c.lay(&cc, &stone, c.st.moss * 0.5);
            let mut rng = c.rng.fork();
            let n = kit_masonry::crenellate(
                &mut c.m,
                &cr,
                &cc,
                RunPath::Line(frame),
                len,
                b.wall_height_m,
                false,
                &lay,
                &mut rng,
            );
            c.report.add("crenellation", n);
        }
    }
    Ok(())
}

/// Full mesh, merged proxy (LOD1) and a vertex-clustered proxy (LOD2, [`crate::lod`]).
pub fn build_lods(kit: &Kit, over: &BuildingForm, style: &BuildingStyle) -> Result<KitBuilding> {
    build_lods_with(kit, over, style, &AssembleOptions::default())
}

/// [`build_lods`] with build options.
pub fn build_lods_with(
    kit: &Kit,
    over: &BuildingForm,
    style: &BuildingStyle,
    opts: &AssembleOptions,
) -> Result<KitBuilding> {
    let (full, slots, report) = assemble_with(kit, over, style, Detail::Full, opts)?;
    // Texel lint at build time: a part mapping the scanned stone at another scale than the wall
    // run is a kit bug, not a look (fix the generator's UVs, do not widen the band).
    // In untextured massing mode (`skip_texel_lint`), material and texel lints are not run.
    if !opts.skip_texel_lint {
        let bad = crate::kit_texel::failures(&kit.id, &report.texel);
        ensure!(bad.is_empty(), "texel lint: {}", bad.join("; "));
    }
    let (proxy, pslots, _) = assemble_with(kit, over, style, Detail::Proxy, opts)?;
    let ptris: usize = proxy.parts.iter().map(|p| p.indices.len() / 3).sum();
    let (far, fslots, _) = assemble_with(kit, over, style, Detail::Far, opts)?;
    let mut lods = vec![(full, slots), (proxy, pslots)];
    let ftris: usize = far.parts.iter().map(|p| p.indices.len() / 3).sum();
    if ftris < ptris {
        lods.push((far, fslots));
    }
    Ok(KitBuilding {
        lods,
        report,
        switch_m: kit.lod.switch_m,
    })
}

