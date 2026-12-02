//! Coursed masonry: stones laid in courses along a straight wall or a tower drum, courses that
//! end at opening edges (so openings are holes with stone jambs), mortar set back behind the
//! stone faces, crenellated parapets with corbel tables, buttresses.
use crate::kit::{ButtressPiece, CoursePiece, CrenellationPiece};
use crate::kit_frame::OpeningRect;
use crate::kit_mesh::{Frame, KitMesh, Rng, UvXf};
use glam::{Vec2, Vec3};

/// Where a course run is laid. Coordinates along the run: `s` (metres along the outer face),
/// `y` (up), `z` (out of the face).
#[derive(Clone, Copy, Debug)]
pub enum RunPath {
    /// Straight wall; `f.o` is the outer face's left end at y = 0.
    Line(Frame),
    /// Tower drum: centre at y = 0, outer radius, start angle (radians).
    Arc { c: Vec3, r: f32, a0: f32 },
}

impl RunPath {
    /// Frame at `(s, y)` on the outer face: x along the run, y up, z out.
    pub fn at(&self, s: f32, y: f32) -> Frame {
        match *self {
            RunPath::Line(f) => Frame {
                o: f.p(Vec3::new(s, y, 0.0)),
                ..f
            },
            RunPath::Arc { c, r, a0 } => {
                let a = a0 - s / r;
                let n = Vec3::new(a.cos(), 0.0, a.sin());
                Frame {
                    o: c + n * r + Vec3::Y * y,
                    x: Vec3::Y.cross(n),
                    y: Vec3::Y,
                    z: n,
                }
            }
        }
    }

    /// The same path with the face moved out by `d` (an arc's radius grows).
    pub fn offset(&self, d: f32) -> RunPath {
        match *self {
            RunPath::Line(f) => RunPath::Line(Frame {
                o: f.o + f.z * d,
                ..f
            }),
            RunPath::Arc { c, r, a0 } => RunPath::Arc { c, r: r + d, a0 },
        }
    }

    fn point(&self, s: f32, y: f32, z: f32) -> Vec3 {
        let f = self.at(s, y);
        f.o + f.z * z
    }

    /// Length scale at depth `z` (arcs shrink inward).
    fn radius(&self) -> Option<f32> {
        match self {
            RunPath::Line(_) => None,
            RunPath::Arc { r, .. } => Some(*r),
        }
    }
}

/// One course run.
pub struct Run<'a> {
    pub piece: &'a CoursePiece,
    pub path: RunPath,
    pub len: f32,
    pub y0: f32,
    pub y1: f32,
    /// Holes in `(s, y)`: openings, crenels.
    pub holes: Vec<OpeningRect>,
    /// Extension past `0` and `len` on even / odd courses (corner bonding with the neighbours).
    pub ends: [[f32; 2]; 2],
    /// Closed loop (tower drum): stones wrap around, no ends.
    pub closed: bool,
    /// Also face the back (parapets seen from the wall walk).
    pub two_sided: bool,
    /// Cap the run's top (exposed wall heads).
    pub top_cap: bool,
    /// Only stones above this height are laid individually (the rest is buried foundation).
    pub visible_from: f32,
}

/// Material slots and options for laying runs.
pub struct Lay<'a> {
    pub stone: &'a dyn Fn(u32) -> usize,
    pub mortar: usize,
    /// Moss slot and probability for stones in the top course.
    pub moss: Option<(usize, f32)>,
    pub proxy: bool,
    /// Face subdivisions of near-field stones (displacement detail).
    pub subdiv: u32,
}

/// Course boundaries from `y0` to `y1` with heights in `range`, snapped to `breaks`.
pub fn course_levels(y0: f32, y1: f32, range: [f32; 2], breaks: &[f32], rng: &mut Rng) -> Vec<f32> {
    let mut ys = vec![y0];
    let mut y = y0;
    let mut guard = 0;
    while y < y1 - 1e-4 && guard < 2000 {
        guard += 1;
        let mut next = y + rng.range(range[0], range[1]);
        // End the course at the first break that falls inside it (or just above it).
        if let Some(b) = breaks
            .iter()
            .copied()
            .filter(|b| *b > y + range[0] * 0.45 && *b < next + range[0] * 0.5)
            .fold(None, |m: Option<f32>, b| Some(m.map_or(b, |m| m.min(b))))
        {
            next = b;
        }
        if y1 - next < range[0] * 0.6 {
            next = y1;
        }
        let next = next.min(y1);
        ys.push(next);
        y = next;
    }
    ys
}

/// Free intervals of `[a, b]` after removing holes that cover the course `[ya, yb]`.
fn free_intervals(a: f32, b: f32, ya: f32, yb: f32, holes: &[OpeningRect]) -> Vec<(f32, f32)> {
    let mut iv = vec![(a, b)];
    for h in holes {
        if h.y0 > ya + 1e-3 || h.y1 < yb - 1e-3 {
            continue;
        }
        let mut next = Vec::new();
        for (x0, x1) in iv {
            if h.x1 <= x0 || h.x0 >= x1 {
                next.push((x0, x1));
                continue;
            }
            if h.x0 > x0 {
                next.push((x0, h.x0));
            }
            if h.x1 < x1 {
                next.push((h.x1, x1));
            }
        }
        iv = next;
    }
    iv.into_iter().filter(|(x0, x1)| x1 - x0 > 0.02).collect()
}

/// Lay a run; returns the number of stones.
pub fn lay_run(m: &mut KitMesh, run: &Run, lay: &Lay, rng: &mut Rng) -> usize {
    let p = run.piece;
    let mut breaks: Vec<f32> = run
        .holes
        .iter()
        .flat_map(|h| [h.y0, h.y1])
        .filter(|y| *y > run.y0 && *y < run.y1)
        .collect();
    breaks.push(run.visible_from);
    breaks.sort_by(f32::total_cmp);
    let levels = course_levels(run.y0, run.y1, p.course_height_m, &breaks, rng);
    let mut stones = 0;
    let mortar = p.mortar_width_m;
    let n_courses = levels.len() - 1;
    // Proxy faces: consecutive courses with the same free intervals merge into one quad.
    type PendingRow = (Vec<(f32, f32)>, f32, f32);
    let mut pending: Vec<PendingRow> = Vec::new();
    for ci in 0..n_courses {
        let (ya, yb) = (levels[ci], levels[ci + 1]);
        let ext = if lay.proxy {
            [0.0, 0.0]
        } else {
            run.ends[ci % 2]
        };
        let (a, b) = if run.closed {
            (0.0, run.len)
        } else {
            (-ext[0], run.len + ext[1])
        };
        let intervals = free_intervals(a, b, ya, yb, &run.holes);
        let buried = yb <= run.visible_from + 1e-4;
        let top = ci + 1 == n_courses;
        if lay.proxy && !buried {
            match pending.last_mut() {
                Some((iv, _, y1)) if *iv == intervals && (*y1 - ya).abs() < 1e-4 => *y1 = yb,
                _ => pending.push((intervals.clone(), ya, yb)),
            }
        }
        for &(ia, ib) in &intervals {
            backing(m, run, lay, ia, ib, ya, yb, buried);
            if buried {
                continue;
            }
            if lay.proxy {
                continue;
            }
            // Stones: a random partial first stone staggers the joints between courses.
            let mut x = ia;
            let first = rng.range(0.3, 1.0);
            let mut k = 0;
            while x < ib - 1e-3 {
                let mut l = rng.range(p.stone_length_m[0], p.stone_length_m[1]);
                if k == 0 {
                    l *= if run.closed {
                        first
                    } else {
                        p.quoin_scale.max(first)
                    };
                }
                if ib - (x + l) < p.stone_length_m[0] * 0.5 {
                    l = ib - x;
                }
                let l = l.min(ib - x);
                let h = yb - ya;
                let proud = rng.range(0.0, p.proud_jitter_m.max(0.0));
                let half = Vec3::new(
                    (l - mortar).max(0.02) * 0.5,
                    (h - mortar).max(0.02) * 0.5,
                    p.depth_m * 0.5,
                );
                let f = run.path.at(x + l * 0.5, (ya + yb) * 0.5);
                let f = Frame {
                    o: f.o + f.z * (proud - p.depth_m * 0.5),
                    ..f
                }
                .roll_z(rng.sym(p.rotate_jitter_deg.to_radians()));
                let slot = match lay.moss {
                    Some((s, prob)) if top && rng.f01() < prob => s,
                    _ => (lay.stone)(rng.u32()),
                };
                let uv = UvXf::random(rng, p.uv_offset_m, 12.0, 1.0);
                let sub = if half.x > 0.3 {
                    lay.subdiv + 1
                } else {
                    lay.subdiv
                };
                m.stone(
                    slot,
                    &f,
                    half,
                    p.roundness,
                    p.displacement_m,
                    rng.u32(),
                    sub,
                    uv,
                );
                stones += 1;
                x += l;
                k += 1;
            }
        }
    }
    for (iv, ya, yb) in pending {
        for (ia, ib) in iv {
            face_quad(m, run, (lay.stone)(rng.u32()), ia, ib, ya, yb, 0.0, rng);
        }
    }
    if run.top_cap {
        let s = (lay.stone)(rng.u32());
        let segs = segments(run, 0.0, run.len);
        for w in segs.windows(2) {
            let y = run.y1 - mortar * 0.5;
            let pts = [
                run.path.point(w[0], y, 0.0),
                run.path.point(w[1], y, 0.0),
                run.path.point(w[1], y, -p.depth_m),
                run.path.point(w[0], y, -p.depth_m),
            ];
            m.quad_uv(s, pts, Vec3::Y, |q| Vec2::new(q.x, q.z));
        }
    }
    stones
}

/// Sample positions along `[a, b]` (arcs are cut into ~0.5 m segments).
fn segments(run: &Run, a: f32, b: f32) -> Vec<f32> {
    let n = match run.path.radius() {
        Some(_) => ((b - a) / 0.5).ceil().max(1.0) as usize,
        None => 1,
    };
    (0..=n).map(|k| a + (b - a) * k as f32 / n as f32).collect()
}

/// Mortar face behind the stones (and the back face for two-sided runs).
#[allow(clippy::too_many_arguments)]
fn backing(m: &mut KitMesh, run: &Run, lay: &Lay, a: f32, b: f32, ya: f32, yb: f32, buried: bool) {
    if lay.proxy && !buried {
        return;
    }
    let p = run.piece;
    let z = if buried { 0.0 } else { -p.mortar_depth_m };
    for w in segments(run, a, b).windows(2) {
        let f = run.path.at((w[0] + w[1]) * 0.5, (ya + yb) * 0.5);
        let pts = [
            run.path.point(w[0], ya, z),
            run.path.point(w[1], ya, z),
            run.path.point(w[1], yb, z),
            run.path.point(w[0], yb, z),
        ];
        m.quad_uv(lay.mortar, pts, f.z, |q| {
            let l = q - f.o;
            Vec2::new(l.dot(f.x) + (w[0] + w[1]) * 0.5, q.y)
        });
        if run.two_sided {
            let zb = -p.depth_m;
            let pts = [
                run.path.point(w[0], ya, zb),
                run.path.point(w[1], ya, zb),
                run.path.point(w[1], yb, zb),
                run.path.point(w[0], yb, zb),
            ];
            let s = (lay.stone)((w[0] * 7.0) as u32);
            m.quad_uv(s, pts, -f.z, |q| {
                let l = q - f.o;
                Vec2::new(l.dot(f.x) + (w[0] + w[1]) * 0.5, q.y)
            });
        }
    }
}

/// Flat stone face (proxy detail) for `[a, b] x [ya, yb]`.
#[allow(clippy::too_many_arguments)]
fn face_quad(
    m: &mut KitMesh,
    run: &Run,
    slot: usize,
    a: f32,
    b: f32,
    ya: f32,
    yb: f32,
    z: f32,
    rng: &mut Rng,
) {
    let off = Vec2::new(rng.range(0.0, 2.0), 0.0);
    for w in segments(run, a, b).windows(2) {
        let f = run.path.at((w[0] + w[1]) * 0.5, 0.0);
        let pts = [
            run.path.point(w[0], ya, z),
            run.path.point(w[1], ya, z),
            run.path.point(w[1], yb, z),
            run.path.point(w[0], yb, z),
        ];
        let s0 = w[0];
        m.quad_uv(slot, pts, f.z, |q| {
            let l = q - run.path.point(s0, 0.0, z);
            Vec2::new(s0 + l.dot(f.x), q.y) + off
        });
        if run.two_sided {
            let zb = z - run.piece.depth_m;
            let pts = [
                run.path.point(w[0], ya, zb),
                run.path.point(w[1], ya, zb),
                run.path.point(w[1], yb, zb),
                run.path.point(w[0], yb, zb),
            ];
            m.quad_uv(slot, pts, -f.z, |q| Vec2::new(q.x + q.z, q.y));
        }
    }
}

/// Merlon / crenel layout along `len`: crenel rects in `(s, y)` with merlons at both ends
/// (closed loops repeat evenly).
pub fn crenels(c: &CrenellationPiece, len: f32, y_base: f32, closed: bool) -> Vec<OpeningRect> {
    let unit = c.merlon_width_m + c.crenel_width_m;
    let (n, scale) = if closed {
        let n = (len / unit).round().max(3.0);
        (n as usize, len / (n * unit))
    } else {
        let n = ((len - c.merlon_width_m) / unit).floor().max(0.0);
        (n as usize, (len - c.merlon_width_m) / (n * unit).max(1e-3))
    };
    let (yc0, yc1) = (
        y_base + c.parapet_height_m,
        y_base + c.parapet_height_m + c.merlon_height_m + 0.5,
    );
    (0..n)
        .map(|k| {
            let x0 = (k as f32 * unit + c.merlon_width_m) * scale;
            OpeningRect {
                x0,
                x1: x0 + c.crenel_width_m * scale,
                y0: yc0,
                y1: yc1,
            }
        })
        .collect()
}

/// Parapet with merlons and crenels on top of a wall face (`path` = the wall's outer face),
/// corbel table under a projecting parapet, coping on the merlons.
#[allow(clippy::too_many_arguments)]
pub fn crenellate(
    m: &mut KitMesh,
    c: &CrenellationPiece,
    course: &CoursePiece,
    path: RunPath,
    len: f32,
    y_base: f32,
    closed: bool,
    lay: &Lay,
    rng: &mut Rng,
) -> usize {
    let proj = c.corbel_projection_m.max(0.0);
    let ppath = path.offset(proj);
    // Arcs grow when moved out; keep the angular layout by scaling the length.
    let plen = match (path.radius(), ppath.radius()) {
        (Some(r0), Some(r1)) => len * r1 / r0,
        _ => len,
    };
    let ext = if closed {
        [[0.0; 2]; 2]
    } else {
        [[proj; 2]; 2]
    };
    let pc = CoursePiece {
        depth_m: c.thickness_m,
        ..course.clone()
    };
    let top = y_base + c.parapet_height_m + c.merlon_height_m;
    let run = Run {
        piece: &pc,
        path: ppath,
        len: plen,
        y0: y_base,
        y1: top,
        holes: crenels(c, plen, y_base, closed),
        ends: ext,
        closed,
        two_sided: true,
        top_cap: false,
        visible_from: f32::NEG_INFINITY,
    };
    let mut n = lay_run(m, &run, lay, rng);
    // Coping on each merlon and on the crenel sills.
    if let Some(cm) = &c.coping_material {
        let s = m.slot(cm, rng.u32());
        let mut edges = vec![0.0f32];
        for h in &run.holes {
            edges.push(h.x0);
            edges.push(h.x1);
        }
        edges.push(plen);
        for (k, e) in edges.as_chunks::<2>().0.iter().enumerate() {
            let _ = k;
            let mid = (e[0] + e[1]) * 0.5;
            let f = ppath.at(mid, top + 0.05);
            let f = Frame {
                o: f.o - f.z * (c.thickness_m * 0.5),
                ..f
            };
            m.chamfer_box(
                s,
                &f,
                Vec3::new((e[1] - e[0]) * 0.5 + 0.02, 0.05, c.thickness_m * 0.5 + 0.04),
                if lay.proxy { 0.0 } else { 0.015 },
                UvXf::random(rng, 0.6, 0.0, 1.0),
            );
        }
        for h in &run.holes {
            let f = ppath.at((h.x0 + h.x1) * 0.5, h.y0 + 0.04);
            let f = Frame {
                o: f.o - f.z * (c.thickness_m * 0.5),
                ..f
            };
            m.chamfer_box(
                s,
                &f,
                Vec3::new((h.x1 - h.x0) * 0.5, 0.04, c.thickness_m * 0.5 + 0.03),
                0.0,
                UvXf::random(rng, 0.6, 0.0, 1.0),
            );
        }
    }
    // Corbel table: stepped brackets under the projecting parapet.
    if proj > 0.02 && c.corbel_spacing_m > 0.1 {
        let count = (len / c.corbel_spacing_m).floor().max(1.0) as usize;
        for k in 0..count {
            let s0 = (k as f32 + 0.5) * len / count as f32;
            for step in 0..3 {
                let t = (step + 1) as f32 / 3.0;
                let f = path.at(s0, y_base - 0.18 * (3 - step) as f32 + 0.09);
                let depth = proj * t + 0.15;
                let f = Frame {
                    o: f.o + f.z * (depth * 0.5 - 0.15),
                    ..f
                };
                let slot = (lay.stone)(rng.u32());
                m.chamfer_box(
                    slot,
                    &f,
                    Vec3::new(0.16, 0.09, depth * 0.5),
                    if lay.proxy { 0.0 } else { 0.015 },
                    UvXf::random(rng, 0.5, 5.0, 1.0),
                );
                n += 1;
            }
        }
        // Soffit between the corbels (seen from below), closing the projection.
        let s = lay.mortar;
        for w in segments(&run, 0.0, len).windows(2) {
            let (a, b) = (w[0], w[1]);
            let pts = [
                path.point(a, y_base, 0.0),
                path.point(b, y_base, 0.0),
                path.point(b, y_base, proj),
                path.point(a, y_base, proj),
            ];
            m.quad_uv(s, pts, -Vec3::Y, |q| Vec2::new(q.x, q.z));
        }
    }
    n
}

/// Stepped buttress against a wall face at `s` (frame from `path`), from y = `y0` to `y1`.
#[allow(clippy::too_many_arguments)]
pub fn buttress(
    m: &mut KitMesh,
    b: &ButtressPiece,
    path: &RunPath,
    s: f32,
    y0: f32,
    y1: f32,
    slot: &dyn Fn(u32) -> usize,
    proxy: bool,
    rng: &mut Rng,
) {
    let steps = b.steps.clamp(1, 4);
    let h = (y1 - y0) / steps as f32;
    for k in 0..steps {
        let t = 1.0 - k as f32 / steps as f32;
        let depth = b.depth_m * (0.35 + 0.65 * t);
        let (ya, yb) = (y0 + h * k as f32, y0 + h * (k + 1) as f32);
        let f = path.at(s, (ya + yb) * 0.5);
        let f = Frame {
            o: f.o + f.z * (depth * 0.5 - 0.05),
            ..f
        };
        m.chamfer_box(
            slot(rng.u32()),
            &f,
            Vec3::new(b.width_m * 0.5, (yb - ya) * 0.5, depth * 0.5 + 0.05),
            if proxy { 0.0 } else { 0.03 },
            UvXf::random(rng, 1.0, 0.0, 1.0),
        );
        // Sloped weathering on top of the set-back.
        let top = path.at(s, yb);
        let next = if k + 1 < steps {
            b.depth_m * (0.35 + 0.65 * (1.0 - (k + 1) as f32 / steps as f32))
        } else {
            0.0
        };
        let rise = (depth - next) * 0.8;
        let hw = b.width_m * 0.5;
        let p = |x: f32, y: f32, z: f32| top.o + top.x * x + top.y * y + top.z * z;
        let sl = slot(rng.u32());
        let n_slope = (top.z * rise + top.y * (depth - next)).normalize();
        m.quad_uv(
            sl,
            [
                p(-hw, 0.0, depth),
                p(hw, 0.0, depth),
                p(hw, rise, next),
                p(-hw, rise, next),
            ],
            n_slope,
            |q| Vec2::new(q.x + q.z, q.y),
        );
        for sx in [-1.0f32, 1.0] {
            m.poly(
                sl,
                &[
                    p(sx * hw, 0.0, depth),
                    p(sx * hw, rise, next),
                    p(sx * hw, 0.0, next),
                ],
                &[
                    Vec2::ZERO,
                    Vec2::new(0.0, rise),
                    Vec2::new(depth - next, 0.0),
                ],
                top.x * sx,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn courses_snap_to_opening_edges() {
        let mut rng = Rng::new(3);
        let ys = course_levels(0.0, 3.0, [0.25, 0.4], &[0.9, 2.1], &mut rng);
        assert!(ys.windows(2).all(|w| w[1] > w[0]));
        for b in [0.9, 2.1] {
            assert!(ys.iter().any(|y| (y - b).abs() < 1e-5), "{ys:?} misses {b}");
        }
        assert_eq!(*ys.last().unwrap(), 3.0);
    }

    #[test]
    fn holes_split_courses() {
        let h = OpeningRect {
            x0: 1.0,
            x1: 2.0,
            y0: 0.0,
            y1: 1.0,
        };
        assert_eq!(
            free_intervals(0.0, 3.0, 0.2, 0.5, &[h]),
            vec![(0.0, 1.0), (2.0, 3.0)]
        );
        assert_eq!(free_intervals(0.0, 3.0, 1.0, 1.3, &[h]), vec![(0.0, 3.0)]);
    }
}
