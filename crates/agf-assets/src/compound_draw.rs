//! CPU drawings of a compound plan: a top view over the shaded terrain and a silhouette
//! elevation from the approach. Review aids for agents and owners (`agf compound plan --draw`);
//! plain software rasterisation, no GPU.
use crate::compound::{CompoundPlan, Role, RoofKind, Tier, TowerShape, elevation};
use image::{Rgb, RgbImage};

type Col = [u8; 3];

const WALL: Col = [70, 66, 62];
const ROAD: Col = [150, 112, 70];
const PALISADE: Col = [110, 72, 40];
const TERRACE: [Col; 4] = [[214, 200, 166], [196, 178, 140], [180, 160, 122], [166, 146, 110]];

fn roof_col(r: RoofKind) -> Col {
    match r {
        RoofKind::Conical => [64, 84, 120],
        RoofKind::Pyramidal => [96, 74, 128],
        RoofKind::Crenellated => [128, 128, 128],
        RoofKind::Gable | RoofKind::Hip => [72, 96, 104],
    }
}

fn role_col(r: Role) -> Col {
    match r {
        Role::Keep => [168, 46, 40],
        Role::Hall | Role::Chapel => [196, 120, 48],
        Role::Gatehouse => [60, 60, 60],
        _ => [150, 130, 96],
    }
}

struct Canvas {
    img: RgbImage,
}

impl Canvas {
    fn new(w: u32, h: u32, c: Col) -> Self {
        Self { img: RgbImage::from_pixel(w, h, Rgb(c)) }
    }
    fn put(&mut self, x: i64, y: i64, c: Col, a: f64) {
        if x < 0 || y < 0 || x >= self.img.width() as i64 || y >= self.img.height() as i64 {
            return;
        }
        let p = self.img.get_pixel_mut(x as u32, y as u32);
        for i in 0..3 {
            p.0[i] = (p.0[i] as f64 * (1.0 - a) + c[i] as f64 * a).round() as u8;
        }
    }
    /// Even-odd scanline fill.
    fn poly(&mut self, pts: &[[f64; 2]], c: Col, a: f64) {
        if pts.len() < 3 {
            return;
        }
        let y0 = pts.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min).floor().max(0.0) as i64;
        let y1 = pts.iter().map(|p| p[1]).fold(f64::NEG_INFINITY, f64::max).ceil().min(self.img.height() as f64) as i64;
        for y in y0..y1 {
            let fy = y as f64 + 0.5;
            let mut xs = Vec::new();
            for i in 0..pts.len() {
                let (p, q) = (pts[i], pts[(i + 1) % pts.len()]);
                if (p[1] > fy) != (q[1] > fy) {
                    xs.push(p[0] + (fy - p[1]) / (q[1] - p[1]) * (q[0] - p[0]));
                }
            }
            xs.sort_by(f64::total_cmp);
            for pair in xs.chunks(2) {
                if let [a0, a1] = pair {
                    for x in (a0.round() as i64)..(a1.round() as i64) {
                        self.put(x, y, c, a);
                    }
                }
            }
        }
    }
    fn disc(&mut self, c: [f64; 2], r: f64, col: Col) {
        let ri = r.ceil() as i64 + 1;
        for dy in -ri..=ri {
            for dx in -ri..=ri {
                let (x, y) = (c[0].floor() as i64 + dx, c[1].floor() as i64 + dy);
                let d = ((x as f64 + 0.5 - c[0]).powi(2) + (y as f64 + 0.5 - c[1]).powi(2)).sqrt();
                if d <= r {
                    self.put(x, y, col, 1.0);
                }
            }
        }
    }
    fn line(&mut self, a: [f64; 2], b: [f64; 2], w: f64, c: Col) {
        let n = (((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt() / 0.5).ceil().max(1.0) as usize;
        for k in 0..=n {
            let t = k as f64 / n as f64;
            self.disc([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t], w * 0.5, c);
        }
    }
    fn dashed(&mut self, pts: &[[f64; 2]], w: f64, c: Col) {
        for (i, s) in pts.windows(2).enumerate() {
            if i % 2 == 0 {
                self.line(s[0], s[1], w, c);
            }
        }
    }
}

/// Top view: hill-shaded ground with 1 m contours, terraces, curtains, towers (colour = roof),
/// buildings (colour = role), road, palisade and the timber gate. North (-Z) is up.
pub fn draw_top(plan: &CompoundPlan, base_ground: &dyn Fn(f64, f64) -> f64, size: u32) -> RgbImage {
    let stamped = stamped_ground(plan, base_ground);
    let ground: &dyn Fn(f64, f64) -> f64 = &stamped;
    let c = plan.site.center_m;
    let outer = plan.terraces.first().map(|t| t.polygon_m.clone()).unwrap_or_default();
    let mut ext = outer.iter().map(|p| ((p[0] - c[0]).abs()).max((p[1] - c[1]).abs())).fold(10.0, f64::max);
    for p in &plan.palisade {
        ext = ext.max((p[0] - c[0]).abs().max((p[2] - c[1]).abs()));
    }
    let half = ext * 1.35;
    let scale = size as f64 / (2.0 * half);
    let to_px = |p: [f64; 2]| [(p[0] - c[0] + half) * scale, (p[1] - c[1] + half) * scale];
    let mut cv = Canvas::new(size, size, [0, 0, 0]);
    // Ground: hypsometric tint, hill shade from the north-west, contours every metre.
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    let at = |px: u32, py: u32| {
        let x = c[0] - half + (px as f64 + 0.5) / scale;
        let z = c[1] - half + (py as f64 + 0.5) / scale;
        ground(x, z)
    };
    let mut hs = vec![0.0; (size * size) as usize];
    for py in 0..size {
        for px in 0..size {
            let h = at(px, py);
            hs[(py * size + px) as usize] = h;
            lo = lo.min(h);
            hi = hi.max(h);
        }
    }
    let cell = 1.0 / scale;
    for py in 0..size {
        for px in 0..size {
            let i = (py * size + px) as usize;
            let h = hs[i];
            let hx = hs[(py * size + (px + 1).min(size - 1)) as usize] - hs[(py * size + px.saturating_sub(1)) as usize];
            let hz = hs[((py + 1).min(size - 1) * size + px) as usize] - hs[(py.saturating_sub(1) * size + px) as usize];
            let n = [-hx / (2.0 * cell), 1.0, -hz / (2.0 * cell)];
            let nl = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            let l = [-0.5, 0.75, -0.43];
            let shade = ((n[0] * l[0] + n[1] * l[1] + n[2] * l[2]) / nl).clamp(0.15, 1.0);
            let t = ((h - lo) / (hi - lo).max(1e-6)).clamp(0.0, 1.0);
            let base = [118.0 + 90.0 * t, 140.0 + 60.0 * t, 96.0 + 70.0 * t];
            let contour = (h.floor() - hs[(py * size + px.saturating_sub(1)) as usize].floor()).abs() > 0.0
                || (h.floor() - hs[(py.saturating_sub(1) * size + px) as usize].floor()).abs() > 0.0;
            let k = if contour { 0.72 } else { 1.0 };
            let col = base.map(|v| (v * shade * k).clamp(0.0, 255.0) as u8);
            cv.img.put_pixel(px, py, Rgb(col));
        }
    }
    for (i, t) in plan.terraces.iter().enumerate() {
        let pts: Vec<[f64; 2]> = t.polygon_m.iter().map(|p| to_px(*p)).collect();
        cv.poly(&pts, TERRACE[i.min(3)], 0.55);
    }
    let road: Vec<[f64; 2]> = plan.road.iter().map(|p| to_px([p[0], p[2]])).collect();
    for s in road.windows(2) {
        cv.line(s[0], s[1], (2.6 * scale).max(2.0), ROAD);
    }
    let pal: Vec<[f64; 2]> = plan.palisade.iter().map(|p| to_px([p[0], p[2]])).collect();
    cv.dashed(&pal, (0.5 * scale).max(2.0), PALISADE);
    if let Some(g) = plan.timber_gate {
        cv.disc(to_px([g[0], g[2]]), (1.4 * scale).max(3.0), PALISADE);
    }
    for w in &plan.walls {
        let pts: Vec<[f64; 2]> = w.points.iter().map(|p| to_px([p[0], p[2]])).collect();
        let width = (w.thickness_m * scale).max(2.0);
        for (k, s) in pts.windows(2).enumerate() {
            let gap = w.gate_at.is_some_and(|g| {
                let f = (k as f64 + 0.5) / (pts.len() - 1) as f64;
                (f - g).abs() < 0.08
            });
            if !gap {
                cv.line(s[0], s[1], width, WALL);
            }
        }
    }
    for b in &plan.buildings {
        let yaw = b.yaw_deg.to_radians();
        let (ax, ay) = ([yaw.cos(), yaw.sin()], [-yaw.sin(), yaw.cos()]);
        let (hx, hy) = (b.footprint_m[0] * 0.5, b.footprint_m[1] * 0.5);
        let corner = |sx: f64, sy: f64| to_px([b.at_m[0] + ax[0] * hx * sx + ay[0] * hy * sy, b.at_m[1] + ax[1] * hx * sx + ay[1] * hy * sy]);
        let pts = [corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0), corner(-1.0, 1.0)];
        cv.poly(&pts, role_col(b.role), 1.0);
        // Ridge line for pitched roofs.
        if matches!(b.roof, RoofKind::Gable | RoofKind::Hip) {
            cv.line(corner(-0.85, 0.0), corner(0.85, 0.0), 1.5, [40, 40, 40]);
        }
        if b.tier == Tier::Dominant {
            for i in 0..4 {
                cv.line(pts[i], pts[(i + 1) % 4], 3.0, [255, 230, 120]);
            }
        }
    }
    for b in &plan.buildings {
        for a in &b.annexes {
            let p = to_px(a.at_m);
            match (a.radius_m, a.footprint_m) {
                (Some(r), _) => cv.disc(p, (r * scale).max(2.0), [120, 40, 36]),
                (None, Some(f)) => {
                    let yaw = a.yaw_deg.to_radians();
                    let (ax, ay) = ([yaw.cos(), yaw.sin()], [-yaw.sin(), yaw.cos()]);
                    let k = |sx: f64, sy: f64| to_px([a.at_m[0] + ax[0] * f[0] * 0.5 * sx + ay[0] * f[1] * 0.5 * sy, a.at_m[1] + ax[1] * f[0] * 0.5 * sx + ay[1] * f[1] * 0.5 * sy]);
                    cv.poly(&[k(-1.0, -1.0), k(1.0, -1.0), k(1.0, 1.0), k(-1.0, 1.0)], [140, 60, 50], 1.0);
                }
                _ => {}
            }
        }
    }
    // Ridge axis.
    let rd = plan.site.ridge_deg.to_radians();
    let l = half * 0.9;
    cv.dashed(
        &(0..=20).map(|k| to_px([c[0] + rd.cos() * l * (k as f64 / 10.0 - 1.0), c[1] + rd.sin() * l * (k as f64 / 10.0 - 1.0)])).collect::<Vec<_>>(),
        1.5,
        [250, 250, 250],
    );
    for t in &plan.towers {
        let p = to_px(t.at_m);
        let r = t.radius_m * scale;
        let col = roof_col(t.roof);
        match t.shape {
            TowerShape::Round => cv.disc(p, r, col),
            TowerShape::Square => cv.poly(&[[p[0] - r, p[1] - r], [p[0] + r, p[1] - r], [p[0] + r, p[1] + r], [p[0] - r, p[1] + r]], col, 1.0),
        }
        if t.tier == Tier::Secondary {
            cv.disc(p, (r * 0.35).max(2.0), [250, 250, 250]);
        }
    }
    cv.img
}

/// The plan's ground: `base` plus the terrain stamps the plan requests.
pub fn stamped_ground<'a>(plan: &'a CompoundPlan, base: &'a dyn Fn(f64, f64) -> f64) -> impl Fn(f64, f64) -> f64 + 'a {
    move |x, z| {
        let b = base(x, z);
        agf_wb_ground::apply_relief(&plan.relief, x, z, b)
    }
}

/// Silhouette elevation seen from `view_from` (radians, direction from the compound centre to
/// the viewer) on the real terrain profile: masses far-to-near with depth-faded tone, roof
/// apexes on the skyline red, hidden ones blue. Terrain behind the compound is drawn first,
/// the ground between the compound and the viewer last.
pub fn draw_elevation(plan: &CompoundPlan, base_ground: &dyn Fn(f64, f64) -> f64, view_from: f64, width: u32, height: u32) -> RgbImage {
    let ground = stamped_ground(plan, base_ground);
    let view = view_from;
    let e = elevation(plan, view);
    let c = plan.site.center_m;
    let to_viewer = [view.cos(), view.sin()];
    let right = [to_viewer[1], -to_viewer[0]];
    let reach = plan.terraces.first().map_or(30.0, |t| t.polygon_m.iter().map(|p| ((p[0] - c[0]).powi(2) + (p[1] - c[1]).powi(2)).sqrt()).fold(0.0, f64::max));
    let mut cv = Canvas::new(width, height, [0, 0, 0]);
    for y in 0..height {
        let t = y as f64 / height as f64;
        let col = [(150.0 + 80.0 * t) as u8, (180.0 + 60.0 * t) as u8, (215.0 + 30.0 * t) as u8];
        for x in 0..width {
            cv.img.put_pixel(x, y, Rgb(col));
        }
    }
    let span_u = (e.u_range[1] - e.u_range[0]).max(1.0) * 1.35;
    let u_mid = 0.5 * (e.u_range[0] + e.u_range[1]);
    // Terrain profiles: behind (depth along the view beyond the front edge) and in front.
    let cols = width as usize;
    let profile = |s0: f64, s1: f64| -> Vec<f64> {
        (0..cols)
            .map(|x| {
                let u = u_mid + (x as f64 / cols as f64 - 0.5) * span_u;
                let mut h = f64::NEG_INFINITY;
                let mut s = s0;
                while s <= s1 {
                    let p = [c[0] + right[0] * u + to_viewer[0] * s, c[1] + right[1] * u + to_viewer[1] * s];
                    h = h.max(ground(p[0], p[1]));
                    s += 1.0;
                }
                h
            })
            .collect()
    };
    let back = profile(-reach * 2.5, reach * 1.05);
    let front = profile(reach * 1.05, reach * 2.2);
    let y_lo = back.iter().chain(&front).cloned().fold(e.y_range[0], f64::min) - 2.0;
    let y_hi = e.y_range[1].max(back.iter().cloned().fold(f64::NEG_INFINITY, f64::max));
    let span_y = (y_hi - y_lo).max(1.0) * 1.15;
    let s = (width as f64 / span_u).min(height as f64 / span_y);
    let ground_px = height as f64 * 0.97;
    let to_px = |u: f64, y: f64| [width as f64 * 0.5 + (u - u_mid) * s, ground_px - (y - y_lo) * s];
    let draw_profile = |cv: &mut Canvas, prof: &[f64], col: Col| {
        for (x, h) in prof.iter().enumerate() {
            if !h.is_finite() {
                continue;
            }
            let u = u_mid + (x as f64 / cols as f64 - 0.5) * span_u;
            let top = to_px(u, *h)[1].max(0.0) as i64;
            for y in top..height as i64 {
                cv.put(x as i64, y, col, 1.0);
            }
        }
    };
    draw_profile(&mut cv, &back, [104, 112, 84]);
    let d_lo = e.masses.iter().map(|m| m.depth).fold(f64::INFINITY, f64::min);
    let d_hi = e.masses.iter().map(|m| m.depth).fold(f64::NEG_INFINITY, f64::max);
    let tone = |d: f64| {
        let t = ((d - d_lo) / (d_hi - d_lo).max(1e-6)).clamp(0.0, 1.0);
        let v = 40.0 + 70.0 * t;
        [v as u8, (v + 2.0) as u8, (v + 8.0) as u8]
    };
    // Back to front: walls and masses interleaved by depth.
    enum Item<'a> {
        Wall(&'a (f64, f64, f64, f64, f64, f64)),
        Mass(&'a crate::compound::ElevationMass),
    }
    let mut items: Vec<(f64, Item)> = e.walls.iter().map(|w| (w.5, Item::Wall(w))).collect();
    items.extend(e.masses.iter().map(|m| (m.depth, Item::Mass(m))));
    items.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (d, it) in items {
        let col = tone(d);
        match it {
            Item::Wall(w) => {
                let pts = [to_px(w.0, w.4), to_px(w.1, w.4), to_px(w.1, w.3), to_px(w.0, w.2)];
                cv.poly(&pts, col, 1.0);
            }
            Item::Mass(m) => {
                let (l, r) = (m.u - m.half_width, m.u + m.half_width);
                cv.poly(&[to_px(l, m.base), to_px(r, m.base), to_px(r, m.wall_top), to_px(l, m.wall_top)], col, 1.0);
                match m.roof {
                    RoofKind::Conical | RoofKind::Pyramidal | RoofKind::Gable | RoofKind::Hip => {
                        let over = m.half_width * 0.08;
                        cv.poly(&[to_px(l - over, m.wall_top), to_px(r + over, m.wall_top), to_px(m.u, m.top)], [col[0].saturating_sub(18), col[1].saturating_sub(14), col[2]], 1.0);
                    }
                    RoofKind::Crenellated => {
                        let n = ((m.half_width * 2.0) / 1.0).floor().max(2.0) as usize;
                        let w = (r - l) / n as f64;
                        for k in (0..n).step_by(2) {
                            let x0 = l + k as f64 * w;
                            cv.poly(&[to_px(x0, m.wall_top), to_px(x0 + w, m.wall_top), to_px(x0 + w, m.top), to_px(x0, m.top)], col, 1.0);
                        }
                    }
                }
            }
        }
    }
    draw_profile(&mut cv, &front, [78, 92, 60]);
    for a in &e.roof_apexes {
        let p = to_px(a.u, a.y);
        cv.disc(p, 4.0, if a.on_skyline { [220, 40, 30] } else { [40, 90, 220] });
    }
    cv.img
}

/// Perspective silhouette from a camera eye `[x, y, z]` looking at the compound centre, on the
/// real terrain: far terrain (hazed), the crag under the compound, the masses back to front,
/// then the ground between the compound and the eye. Roof apexes that break the skyline (masses
/// and terrain horizon) are red, hidden ones blue. Framing fits the compound, not the camera's
/// field of view.
pub fn draw_view(plan: &CompoundPlan, base_ground: &dyn Fn(f64, f64) -> f64, eye: [f64; 3], width: u32, height: u32) -> RgbImage {
    use crate::compound::{ElevationView, elevation_view, terrain_horizon};
    let ground = stamped_ground(plan, base_ground);
    let c = plan.site.center_m;
    let dc = ((eye[0] - c[0]).powi(2) + (eye[2] - c[1]).powi(2)).sqrt();
    let reach = plan.terraces.first().map_or(30.0, |t| t.polygon_m.iter().map(|p| ((p[0] - c[0]).powi(2) + (p[1] - c[1]).powi(2)).sqrt()).fold(0.0, f64::max));
    let (near_c, far_c) = ((dc - reach * 1.1).max(2.0), dc + reach * 1.1);
    let hz = |u: f64| terrain_horizon(eye, c, &ground, u, far_c, 3000.0);
    let e = elevation_view(plan, ElevationView::Eye(eye), Some(&hz));
    let span_u = (e.u_range[1] - e.u_range[0]).max(0.05) * 1.5;
    let u_mid = 0.5 * (e.u_range[0] + e.u_range[1]);
    let cols = width as usize;
    let col_u = |x: usize| u_mid + (x as f64 / cols as f64 - 0.5) * span_u;
    let far: Vec<f64> = (0..cols).map(|x| hz(col_u(x))).collect();
    let crag: Vec<f64> = (0..cols).map(|x| terrain_horizon(eye, c, &ground, col_u(x), near_c, far_c)).collect();
    let front: Vec<f64> = (0..cols).map(|x| terrain_horizon(eye, c, &ground, col_u(x), 2.0, near_c)).collect();
    let v_lo = crag.iter().chain(&front).cloned().fold(e.y_range[0], f64::min).max(e.y_range[0] - (e.y_range[1] - e.y_range[0]) * 0.6);
    let v_hi = e.y_range[1];
    let span_v = (v_hi - v_lo).max(0.02) * 1.35;
    let s = (width as f64 / span_u).min(height as f64 / span_v);
    let base_px = height as f64 * 0.92;
    let to_px = |u: f64, v: f64| [width as f64 * 0.5 + (u - u_mid) * s, base_px - (v - v_lo) * s];
    let mut cv = Canvas::new(width, height, [0, 0, 0]);
    for y in 0..height {
        let t = y as f64 / height as f64;
        let col = [(150.0 + 80.0 * t) as u8, (180.0 + 60.0 * t) as u8, (215.0 + 30.0 * t) as u8];
        for x in 0..width {
            cv.img.put_pixel(x, y, Rgb(col));
        }
    }
    let fill = |cv: &mut Canvas, prof: &[f64], col: Col| {
        for (x, v) in prof.iter().enumerate() {
            if v.is_finite() {
                let top = to_px(0.0, *v)[1].max(0.0) as i64;
                for y in top..height as i64 {
                    cv.put(x as i64, y, col, 1.0);
                }
            }
        }
    };
    fill(&mut cv, &far, [150, 162, 150]);
    fill(&mut cv, &crag, [104, 106, 84]);
    let d_lo = e.masses.iter().map(|m| m.depth).fold(f64::INFINITY, f64::min);
    let d_hi = e.masses.iter().map(|m| m.depth).fold(f64::NEG_INFINITY, f64::max);
    let tone = |d: f64| {
        let t = ((d - d_lo) / (d_hi - d_lo).max(1e-6)).clamp(0.0, 1.0);
        let v = 40.0 + 70.0 * t;
        [v as u8, (v + 2.0) as u8, (v + 8.0) as u8]
    };
    enum Item<'a> {
        Wall(&'a (f64, f64, f64, f64, f64, f64)),
        Mass(&'a crate::compound::ElevationMass),
    }
    let mut items: Vec<(f64, Item)> = e.walls.iter().map(|w| (w.5, Item::Wall(w))).collect();
    items.extend(e.masses.iter().map(|m| (m.depth, Item::Mass(m))));
    items.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (d, it) in items {
        let col = tone(d);
        match it {
            Item::Wall(w) => cv.poly(&[to_px(w.0, w.4), to_px(w.1, w.4), to_px(w.1, w.3), to_px(w.0, w.2)], col, 1.0),
            Item::Mass(m) => {
                let (l, r) = (m.u - m.half_width, m.u + m.half_width);
                cv.poly(&[to_px(l, m.base), to_px(r, m.base), to_px(r, m.wall_top), to_px(l, m.wall_top)], col, 1.0);
                if m.roof != RoofKind::Crenellated {
                    let over = m.half_width * 0.08;
                    cv.poly(&[to_px(l - over, m.wall_top), to_px(r + over, m.wall_top), to_px(m.u, m.top)], [col[0].saturating_sub(18), col[1].saturating_sub(14), col[2]], 1.0);
                } else {
                    let n = 6usize;
                    let w = (r - l) / n as f64;
                    for k in (0..n).step_by(2) {
                        let x0 = l + k as f64 * w;
                        cv.poly(&[to_px(x0, m.wall_top), to_px(x0 + w, m.wall_top), to_px(x0 + w, m.top), to_px(x0, m.top)], col, 1.0);
                    }
                }
            }
        }
    }
    fill(&mut cv, &front, [74, 88, 56]);
    for a in &e.roof_apexes {
        cv.disc(to_px(a.u, a.y), 4.0, if a.on_skyline { [220, 40, 30] } else { [40, 90, 220] });
    }
    cv.img
}
