//! Timber-frame wall planning (pure 2D, in the wall plane) and its geometry.
//!
//! The planner lays out a wall from the kit's framing rules: sill and head beams, corner posts,
//! jamb studs around the openings (so openings are real holes framed by members), fill posts at
//! the post spacing, then per bay either studs and rails or a brace pattern. Infill panels are the
//! convex cells left between members (rects split by rails, clipped by brace bands and by the
//! rafters of a gable). The plan is recorded so tests can check that openings never cross a
//! member and that members, panels and openings tile the wall.
use crate::kit::{BracePattern, Framing};
use crate::kit_mesh::{Frame, KitMesh, Rng, UvXf};
use glam::{Vec2, Vec3};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemberKind {
    Sill,
    Head,
    Post,
    Jamb,
    Stud,
    Rail,
    Brace,
    KingPost,
    Rafter,
    Collar,
}

/// A frame member in wall coordinates (x along the wall, y up from the storey base).
#[derive(Clone, Debug)]
pub struct Member {
    pub a: Vec2,
    pub b: Vec2,
    /// Width in the wall plane.
    pub w: f32,
    pub kind: MemberKind,
    /// False for corner posts owned by the neighbouring wall (planning only).
    pub emit: bool,
}

impl Member {
    /// Corners of the member's rectangle in the wall plane.
    pub fn outline(&self) -> [Vec2; 4] {
        let d = (self.b - self.a).normalize_or(Vec2::X);
        let n = d.perp() * (self.w * 0.5);
        [self.a - n, self.b - n, self.b + n, self.a + n]
    }
}

/// Clear opening rectangle in wall coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OpeningRect {
    pub x0: f32,
    pub x1: f32,
    pub y0: f32,
    pub y1: f32,
}

impl OpeningRect {
    pub fn outline(&self) -> [Vec2; 4] {
        [
            Vec2::new(self.x0, self.y0),
            Vec2::new(self.x1, self.y0),
            Vec2::new(self.x1, self.y1),
            Vec2::new(self.x0, self.y1),
        ]
    }
}

/// Section sizes of the frame members (`[width in the wall plane, depth]`).
#[derive(Clone, Copy, Debug)]
pub struct Sections {
    pub post: [f32; 2],
    pub rail: [f32; 2],
    pub stud: [f32; 2],
    pub brace: [f32; 2],
}

#[derive(Clone, Debug)]
pub struct WallRegion {
    pub len: f32,
    /// Storey height (sill bottom to head top).
    pub h: f32,
    /// Gable triangle above the head beam: apex height above `h`.
    pub gable: Option<f32>,
    /// This wall owns its corner posts (front/back); side walls plan around the neighbours'.
    pub own_corners: bool,
    /// Width of the neighbours' corner posts measured along this wall.
    pub corner_w: f32,
}

/// The laid-out wall.
#[derive(Clone, Debug, Default)]
pub struct WallPlan {
    pub len: f32,
    pub h: f32,
    pub gable: Option<f32>,
    pub members: Vec<Member>,
    pub openings: Vec<OpeningRect>,
    pub panels: Vec<Vec<Vec2>>,
}

/// Keep the part of convex `poly` where `n . p <= c`.
pub fn clip(poly: &[Vec2], n: Vec2, c: f32) -> Vec<Vec2> {
    let mut out = Vec::with_capacity(poly.len() + 1);
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        let (da, db) = (n.dot(a) - c, n.dot(b) - c);
        if da <= 0.0 {
            out.push(a);
        }
        if (da < 0.0 && db > 0.0) || (da > 0.0 && db < 0.0) {
            out.push(a + (b - a) * (da / (da - db)));
        }
    }
    out
}

pub fn area(poly: &[Vec2]) -> f32 {
    let mut s = 0.0;
    for i in 0..poly.len() {
        s += poly[i].perp_dot(poly[(i + 1) % poly.len()]);
    }
    s * 0.5
}

fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> Vec<Vec2> {
    vec![
        Vec2::new(x0, y0),
        Vec2::new(x1, y0),
        Vec2::new(x1, y1),
        Vec2::new(x0, y1),
    ]
}

/// Strip of width `w` around the segment `a..b`: the two half-planes outside it.
struct Band {
    n: Vec2,
    lo: f32,
    hi: f32,
}

impl Band {
    fn new(a: Vec2, b: Vec2, w: f32) -> Self {
        let n = (b - a).normalize_or(Vec2::X).perp();
        let c = n.dot(a);
        Self {
            n,
            lo: c - w * 0.5,
            hi: c + w * 0.5,
        }
    }
}

/// Convex cells of `poly` outside every band.
fn cells_outside(poly: Vec<Vec2>, bands: &[Band]) -> Vec<Vec<Vec2>> {
    let mut cells = vec![poly];
    for b in bands {
        let mut next = Vec::new();
        for c in cells {
            for side in [clip(&c, b.n, b.lo), clip(&c, -b.n, -b.hi)] {
                if side.len() >= 3 && area(&side).abs() > 1e-4 {
                    next.push(side);
                }
            }
        }
        cells = next;
    }
    cells
}

/// Brace member along `p..q`, run half its width into the members it joins so the joint
/// closes (the band used for the panels is the infinite strip through `p..q`).
fn brace(p: Vec2, q: Vec2, w: f32) -> Member {
    let d = (q - p).normalize_or(Vec2::X) * (w * 0.5);
    Member {
        a: p - d,
        b: q + d,
        w,
        kind: MemberKind::Brace,
        emit: true,
    }
}

struct Vert {
    x0: f32,
    x1: f32,
    kind: MemberKind,
    emit: bool,
    /// Index of the opening this vertical is the left jamb of.
    left_of: Option<usize>,
}

/// Lay out one timber wall storey.
pub fn plan_timber_wall(
    f: &Framing,
    s: &Sections,
    region: &WallRegion,
    openings: &[OpeningRect],
    count_scale: f32,
    jitter: f32,
    rng: &mut Rng,
) -> WallPlan {
    let (len, h) = (region.len, region.h);
    let sh = s.rail[0];
    let (y_lo, y_hi) = (sh, h - sh);
    let mut plan = WallPlan {
        len,
        h,
        gable: region.gable,
        openings: openings.to_vec(),
        ..Default::default()
    };
    let cw = if region.own_corners {
        s.post[0]
    } else {
        region.corner_w
    };
    // Sill and head beams (side walls stop at the neighbours' corner posts).
    let hx0 = if region.own_corners { 0.0 } else { cw };
    let hx1 = len - hx0;
    plan.members.push(Member {
        a: Vec2::new(hx0, sh * 0.5),
        b: Vec2::new(hx1, sh * 0.5),
        w: sh,
        kind: MemberKind::Sill,
        emit: true,
    });
    plan.members.push(Member {
        a: Vec2::new(hx0, h - sh * 0.5),
        b: Vec2::new(hx1, h - sh * 0.5),
        w: sh,
        kind: MemberKind::Head,
        emit: true,
    });

    // Verticals: corners, jambs, then fill posts in the free gaps.
    let mut verts: Vec<Vert> = vec![
        Vert {
            x0: 0.0,
            x1: cw,
            kind: MemberKind::Post,
            emit: region.own_corners,
            left_of: None,
        },
        Vert {
            x0: len - cw,
            x1: len,
            kind: MemberKind::Post,
            emit: region.own_corners,
            left_of: None,
        },
    ];
    for (k, o) in openings.iter().enumerate() {
        verts.push(Vert {
            x0: o.x0 - s.stud[0],
            x1: o.x0,
            kind: MemberKind::Jamb,
            emit: true,
            left_of: Some(k),
        });
        verts.push(Vert {
            x0: o.x1,
            x1: o.x1 + s.stud[0],
            kind: MemberKind::Jamb,
            emit: true,
            left_of: None,
        });
    }
    verts.sort_by(|a, b| a.x0.total_cmp(&b.x0));
    let mut filled: Vec<Vert> = Vec::new();
    for (i, v) in verts.iter().enumerate() {
        filled.push(Vert { ..*v });
        if let Some(n) = verts.get(i + 1)
            && v.left_of.is_none()
        {
            let gap = n.x0 - v.x1;
            let bays = ((gap + s.post[0]) / f.post_spacing_m).round().max(1.0) as usize;
            let step = (gap - (bays - 1) as f32 * s.post[0]) / bays as f32;
            for b in 1..bays {
                let x0 = v.x1 + b as f32 * step + (b - 1) as f32 * s.post[0];
                filled.push(Vert {
                    x0,
                    x1: x0 + s.post[0],
                    kind: MemberKind::Post,
                    emit: true,
                    left_of: None,
                });
            }
        }
    }
    for v in &filled {
        // The neighbours' corner posts stand in the corner square together with their sill and
        // head beams, so for planning they cover the full storey height.
        let (ya, yb) = if v.emit { (y_lo, y_hi) } else { (0.0, h) };
        plan.members.push(Member {
            a: Vec2::new((v.x0 + v.x1) * 0.5, ya),
            b: Vec2::new((v.x0 + v.x1) * 0.5, yb),
            w: v.x1 - v.x0,
            kind: v.kind,
            emit: v.emit,
        });
    }

    // Bays between consecutive verticals.
    let patterns = if f.brace_patterns.is_empty() {
        vec![BracePattern::None]
    } else {
        f.brace_patterns.clone()
    };
    let start = (rng.u32() as usize) % patterns.len();
    let studs = ((f.studs_per_bay as f32) * count_scale).round() as u32;
    let mut levels: Vec<f32> = f.rail_levels.iter().map(|l| l * h).collect();
    levels.sort_by(f32::total_cmp);
    let mut bay_index = 0usize;
    for pair in filled.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        let (bx0, bx1) = (a.x1, b.x0);
        if bx1 - bx0 < 0.04 {
            continue;
        }
        if let Some(k) = a.left_of {
            opening_column(&mut plan, s, &levels, openings[k], bx0, bx1, y_lo, y_hi);
            continue;
        }
        let pattern = patterns[(start + bay_index) % patterns.len()];
        bay_index += 1;
        let width = bx1 - bx0;
        let full_height = matches!(
            pattern,
            BracePattern::Rising
                | BracePattern::Falling
                | BracePattern::Cross
                | BracePattern::Chevron
        );
        if full_height && width > 0.45 && width < (y_hi - y_lo) * 1.6 {
            let (p00, p10, p01, p11) = (
                Vec2::new(bx0, y_lo),
                Vec2::new(bx1, y_lo),
                Vec2::new(bx0, y_hi),
                Vec2::new(bx1, y_hi),
            );
            let mid = Vec2::new((bx0 + bx1) * 0.5, y_hi);
            let mut segs: Vec<(Vec2, Vec2)> = match pattern {
                BracePattern::Rising => vec![(p00, p11)],
                BracePattern::Falling => vec![(p01, p10)],
                BracePattern::Cross => vec![(p00, p11), (p01, p10)],
                _ => vec![(p00, mid), (p10, mid)],
            };
            for (p, q) in &mut segs {
                let j = Vec2::new(0.0, rng.sym(jitter * 0.5));
                *p += j;
                *q -= j;
            }
            let bands: Vec<Band> = segs
                .iter()
                .map(|(p, q)| Band::new(*p, *q, s.brace[0]))
                .collect();
            for (p, q) in segs {
                plan.members.push(brace(p, q, s.brace[0]));
            }
            plan.panels
                .extend(cells_outside(rect(bx0, y_lo, bx1, y_hi), &bands));
            continue;
        }
        // Studded bay: studs split it into columns, rails split the columns.
        let n_studs = if pattern == BracePattern::None || width > 1.2 {
            studs
        } else {
            0
        };
        let n_studs = n_studs.min(((width - 0.25) / (s.stud[0] + 0.22)).max(0.0) as u32);
        let mut cols = vec![bx0];
        let col_w = (width - n_studs as f32 * s.stud[0]) / (n_studs + 1) as f32;
        for k in 0..n_studs {
            let x0 = bx0
                + (k + 1) as f32 * col_w
                + k as f32 * s.stud[0]
                + rng.sym(jitter).clamp(-col_w * 0.2, col_w * 0.2);
            plan.members.push(Member {
                a: Vec2::new(x0 + s.stud[0] * 0.5, y_lo),
                b: Vec2::new(x0 + s.stud[0] * 0.5, y_hi),
                w: s.stud[0],
                kind: MemberKind::Stud,
                emit: true,
            });
            cols.push(x0);
            cols.push(x0 + s.stud[0]);
        }
        cols.push(bx1);
        let knee = pattern == BracePattern::Knee && width > 0.6;
        for &[cx0, cx1] in cols.as_chunks::<2>().0 {
            let mut ys = vec![y_lo];
            for l in &levels {
                let yl = (l + rng.sym(jitter * 0.4)).clamp(y_lo + s.rail[0], y_hi - s.rail[0]);
                plan.members.push(Member {
                    a: Vec2::new(cx0, yl),
                    b: Vec2::new(cx1, yl),
                    w: s.rail[0],
                    kind: MemberKind::Rail,
                    emit: true,
                });
                ys.push(yl - s.rail[0] * 0.5);
                ys.push(yl + s.rail[0] * 0.5);
            }
            ys.push(y_hi);
            let cells = ys.len() / 2;
            for (ci, y) in ys.as_chunks::<2>().0.iter().enumerate() {
                let cell = rect(cx0, y[0], cx1, y[1]);
                // Knee braces sit in the top cell against the bay's posts.
                if knee && ci == cells - 1 {
                    let k = (y[1] - y[0]).min(width * 0.4).min(0.6) * 0.9;
                    let mut bands = Vec::new();
                    if (cx0 - bx0).abs() < 1e-4 {
                        let (p, q) = (Vec2::new(cx0, y[1] - k), Vec2::new(cx0 + k, y[1]));
                        bands.push(Band::new(p, q, s.brace[0]));
                        plan.members.push(brace(p, q, s.brace[0]));
                    }
                    if (cx1 - bx1).abs() < 1e-4 {
                        let (p, q) = (Vec2::new(cx1, y[1] - k), Vec2::new(cx1 - k, y[1]));
                        bands.push(Band::new(p, q, s.brace[0]));
                        plan.members.push(brace(p, q, s.brace[0]));
                    }
                    plan.panels.extend(cells_outside(cell, &bands));
                } else if y[1] - y[0] > 0.03 {
                    plan.panels.push(cell);
                }
            }
        }
    }
    if let Some(apex) = region.gable {
        plan_gable(&mut plan, f, s, apex, cw, rng, jitter);
    }
    plan
}

/// Column between an opening's jambs: rails above and below the opening, panels in between.
#[allow(clippy::too_many_arguments)]
fn opening_column(
    plan: &mut WallPlan,
    s: &Sections,
    levels: &[f32],
    o: OpeningRect,
    x0: f32,
    x1: f32,
    y_lo: f32,
    y_hi: f32,
) {
    let rw = s.rail[0];
    let rail = |plan: &mut WallPlan, y0: f32, y1: f32| {
        plan.members.push(Member {
            a: Vec2::new(x0, (y0 + y1) * 0.5),
            b: Vec2::new(x1, (y0 + y1) * 0.5),
            w: y1 - y0,
            kind: MemberKind::Rail,
            emit: true,
        });
    };
    // Horizontal bands (y0, y1) of members in this column, bottom to top, then fill the gaps.
    let mut bands: Vec<(f32, f32)> = Vec::new();
    if o.y0 - y_lo > rw + 0.03 {
        for l in levels
            .iter()
            .copied()
            .filter(|l| *l - rw * 0.5 > y_lo + rw && *l + rw * 0.5 < o.y0 - rw - 0.05)
        {
            bands.push((l - rw * 0.5, l + rw * 0.5));
        }
        bands.push((o.y0 - rw, o.y0));
    }
    bands.push((o.y0, o.y1)); // the opening itself
    if y_hi - o.y1 > rw + 0.03 {
        bands.push((o.y1, o.y1 + rw));
        for l in levels
            .iter()
            .copied()
            .filter(|l| *l - rw * 0.5 > o.y1 + rw + 0.12 && *l + rw * 0.5 < y_hi - 0.12)
        {
            bands.push((l - rw * 0.5, l + rw * 0.5));
        }
    }
    let mut y = y_lo;
    for (b0, b1) in bands {
        if b0 - y > 1e-3 {
            plan.panels.push(rect(x0, y, x1, b0));
        }
        if (b0, b1) != (o.y0, o.y1) {
            rail(plan, b0, b1);
        }
        y = b1;
    }
    if y_hi - y > 1e-3 {
        plan.panels.push(rect(x0, y, x1, y_hi));
    }
}

/// Gable triangle above the head beam: rafters along the roof line, king post, collar, studs.
fn plan_gable(
    plan: &mut WallPlan,
    f: &Framing,
    s: &Sections,
    apex: f32,
    cw: f32,
    rng: &mut Rng,
    jitter: f32,
) {
    let (len, h) = (plan.len, plan.h);
    let mid = len * 0.5;
    let rw = s.rail[0];
    let (l0, top, l1) = (
        Vec2::new(0.0, h),
        Vec2::new(mid, h + apex),
        Vec2::new(len, h),
    );
    // Rafters in the wall plane, centred half a width under the roof line.
    let slope = apex / mid;
    let drop = rw * 0.5 * (1.0 + slope * slope).sqrt();
    let ra = (l0 - Vec2::new(0.0, drop), top - Vec2::new(0.0, drop));
    let rb = (top - Vec2::new(0.0, drop), l1 - Vec2::new(0.0, drop));
    plan.members.push(Member {
        a: ra.0,
        b: ra.1,
        w: rw,
        kind: MemberKind::Rafter,
        emit: true,
    });
    plan.members.push(Member {
        a: rb.0,
        b: rb.1,
        w: rw,
        kind: MemberKind::Rafter,
        emit: true,
    });
    let roof_y = |x: f32| h + apex * (1.0 - (x - mid).abs() / mid) - 2.0 * drop;
    let collar_y = h + apex * 0.42;
    // Studs symmetric about the king post.
    let mut xs = vec![mid];
    let step = f.gable_stud_spacing_m.max(s.stud[0] + 0.2);
    let mut x = mid - step;
    while x - s.stud[0] > cw + 0.25 {
        let j = rng.sym(jitter).clamp(-0.05, 0.05);
        xs.push(x + j);
        xs.push(len - x - j);
        x -= step;
    }
    xs.sort_by(f32::total_cmp);
    for &x in &xs {
        let top_y = roof_y(x)
            .min(roof_y(x - s.stud[0] * 0.5))
            .min(roof_y(x + s.stud[0] * 0.5));
        if top_y - h < 0.25 {
            continue;
        }
        let kind = if (x - mid).abs() < 1e-4 {
            MemberKind::KingPost
        } else {
            MemberKind::Stud
        };
        plan.members.push(Member {
            a: Vec2::new(x, h),
            b: Vec2::new(x, top_y),
            w: s.stud[0],
            kind,
            emit: true,
        });
    }
    // Panels: columns between studs, split by the collar, clipped under both rafters.
    let ba = Band::new(ra.0, ra.1, rw);
    let bb = Band::new(rb.0, rb.1, rw);
    let mut edges = vec![0.0f32];
    for &x in &xs {
        edges.push(x - s.stud[0] * 0.5);
        edges.push(x + s.stud[0] * 0.5);
    }
    edges.push(len);
    for &[cx0, cx1] in edges.as_chunks::<2>().0 {
        if cx1 - cx0 < 0.05 {
            continue;
        }
        let mut ys = vec![h];
        // A collar segment crosses every column that is tall enough at both edges.
        if roof_y(cx0).min(roof_y(cx1)) > collar_y + rw * 0.5 + 0.12 {
            plan.members.push(Member {
                a: Vec2::new(cx0, collar_y),
                b: Vec2::new(cx1, collar_y),
                w: rw,
                kind: MemberKind::Collar,
                emit: true,
            });
            ys.extend([collar_y - rw * 0.5, collar_y + rw * 0.5]);
        }
        ys.push(h + apex + rw);
        for y in ys.as_chunks::<2>().0 {
            let mut cell = rect(cx0, y[0], cx1, y[1]);
            // Keep the side below each rafter band (the band normal points up-left / up-right).
            for b in [&ba, &bb] {
                let (n, c) = if b.n.y > 0.0 {
                    (b.n, b.lo)
                } else {
                    (-b.n, -b.hi)
                };
                cell = clip(&cell, n, c);
            }
            if cell.len() >= 3 && area(&cell).abs() > 2e-3 {
                plan.panels.push(cell);
            }
        }
    }
}

/// Emit the plan's members and panels. `frame` is the wall frame (outer face at z = 0).
/// `members[i]` gives member i's `(slot, [width, depth], chamfer, uv)`; `infill_slots[k]` the
/// slot of panel k.
#[allow(clippy::too_many_arguments)]
pub fn emit_wall(
    m: &mut KitMesh,
    plan: &WallPlan,
    frame: &Frame,
    members: &[(usize, [f32; 2], f32, UvXf)],
    infill_slots: &[usize],
    infill: &crate::kit::InfillPiece,
    proxy: bool,
    rng: &mut Rng,
    depth_jitter: f32,
) {
    for (k, mem) in plan.members.iter().enumerate() {
        if !mem.emit {
            continue;
        }
        let (slot, sec, ch, uv) = members[k];
        let dz = if mem.kind == MemberKind::Brace && k % 2 == 1 {
            0.012
        } else {
            0.0
        } + rng.sym(depth_jitter);
        let z = -sec[1] * 0.5 + dz;
        // Diagonal members run slightly into their neighbours so the joints close.
        let dir = (mem.b - mem.a).normalize_or(Vec2::X);
        let ext = if mem.kind == MemberKind::Rafter {
            mem.w * 0.3
        } else {
            0.0
        };
        let a = frame.p(Vec3::new(mem.a.x - dir.x * ext, mem.a.y - dir.y * ext, z));
        let b = frame.p(Vec3::new(mem.b.x + dir.x * ext, mem.b.y + dir.y * ext, z));
        m.beam(
            slot,
            [a, b],
            frame.z,
            [mem.w, sec[1]],
            if proxy { 0.0 } else { ch },
            uv,
        );
    }
    for (k, poly) in plan.panels.iter().enumerate() {
        let slot = infill_slots[k % infill_slots.len().max(1)];
        let uv = UvXf {
            offset: Vec2::new(rng.range(0.0, 3.0), rng.range(0.0, 3.0)),
            rot: 0.0,
            end_scale: 1.0,
            trim: None,
        };
        if proxy {
            let pts: Vec<Vec3> = poly
                .iter()
                .map(|p| frame.p(Vec3::new(p.x, p.y, -infill.recess_m)))
                .collect();
            let uvs: Vec<Vec2> = poly.iter().map(|p| uv.apply(*p)).collect();
            m.poly(slot, &pts, &uvs, frame.z);
        } else {
            let depth = infill.recess_m.max(0.01) * 1.2 + infill.edge_noise_m;
            m.panel(
                slot,
                frame,
                poly,
                -infill.recess_m,
                depth,
                infill.edge_band_m,
                infill.edge_noise_m,
                infill.bulge_m,
                rng.u32(),
                uv,
            );
        }
    }
}

pub mod checks {
    use super::*;

    fn sat_overlap(a: &[Vec2], b: &[Vec2], tol: f32) -> bool {
        for poly in [a, b] {
            for i in 0..poly.len() {
                let e = poly[(i + 1) % poly.len()] - poly[i];
                let n = e.perp().normalize_or(Vec2::X);
                let (amin, amax) = a
                    .iter()
                    .fold((f32::INFINITY, f32::NEG_INFINITY), |(l, h), p| {
                        (l.min(n.dot(*p)), h.max(n.dot(*p)))
                    });
                let (bmin, bmax) = b
                    .iter()
                    .fold((f32::INFINITY, f32::NEG_INFINITY), |(l, h), p| {
                        (l.min(n.dot(*p)), h.max(n.dot(*p)))
                    });
                if amax <= bmin + tol || bmax <= amin + tol {
                    return false;
                }
            }
        }
        true
    }

    fn inside(poly: &[Vec2], p: Vec2, tol: f32) -> bool {
        let s = area(poly).signum();
        (0..poly.len()).all(|i| {
            let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
            let e = (b - a).normalize_or(Vec2::X);
            e.perp_dot(p - a) * s >= -tol
        })
    }

    /// Openings never overlap members; panels never overlap members or openings; and every
    /// sample point of the wall is covered by a member, an opening or a panel.
    pub fn check_plan(plan: &WallPlan) -> Result<(), String> {
        let tol = 2e-3;
        for (k, o) in plan.openings.iter().enumerate() {
            let ol = o.outline();
            for m in &plan.members {
                if sat_overlap(&ol, &m.outline(), tol) {
                    return Err(format!(
                        "opening {k} {o:?} overlaps {:?} member {:?}-{:?}",
                        m.kind, m.a, m.b
                    ));
                }
            }
        }
        for (k, p) in plan.panels.iter().enumerate() {
            for o in &plan.openings {
                if sat_overlap(p, &o.outline(), tol) {
                    return Err(format!("panel {k} overlaps opening {o:?}"));
                }
            }
            for m in &plan.members {
                // Panels may touch member edges; a real overlap is deeper than the tolerance.
                if sat_overlap(p, &m.outline(), 0.01) {
                    return Err(format!(
                        "panel {k} {p:?} overlaps {:?} member {:?}-{:?}",
                        m.kind, m.a, m.b
                    ));
                }
            }
        }
        // Coverage of the rectangular storey (the gable is covered by its own clipped cells).
        let n = 60;
        for i in 1..n {
            for j in 1..n {
                let p = Vec2::new(plan.len * i as f32 / n as f32, plan.h * j as f32 / n as f32);
                let covered = plan.members.iter().any(|m| inside(&m.outline(), p, 2e-3))
                    || plan.openings.iter().any(|o| inside(&o.outline(), p, 2e-3))
                    || plan.panels.iter().any(|q| inside(q, p, 2e-3));
                if !covered {
                    let near: Vec<String> = plan
                        .members
                        .iter()
                        .filter(|m| (m.a.x - p.x).abs() < 1.0 || (m.b.x - p.x).abs() < 1.0)
                        .map(|m| format!("{:?} {:?}-{:?} w{}", m.kind, m.a, m.b, m.w))
                        .collect();
                    let pn: Vec<String> = plan
                        .panels
                        .iter()
                        .filter(|q| q.iter().any(|v| (v.x - p.x).abs() < 1.0))
                        .map(|q| format!("{q:?}"))
                        .collect();
                    return Err(format!(
                        "wall point {p:?} is not covered by a member, opening or panel\nopenings {:?}\nmembers {near:#?}\npanels {pn:#?}",
                        plan.openings
                    ));
                }
            }
        }
        Ok(())
    }
}
