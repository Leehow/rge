//! Structure lint of an architecture plan (`rge-arch-plan/0.1`) and of the kit placed from it.
//!
//! Plan rules (no geometry needed): closed wall loops, towers on the wall line, towers at
//! corners and on long runs, tower spacing and clearance, discrete tower tiers, gates on their
//! road, buildings inside their ward and against their wall, no overlaps, openings at human
//! scale, wall-walk continuity and reachability, the keep on the ward's high point, grounding.
//! Kit rules (from the placed pieces, [`crate::arch_kit`]): seams between wall ends and towers,
//! uniform texel density per material, every piece grounded. Nothing here names a castle.
use crate::arch_plan::{self as ap, ArchPlan, Construction, OpeningKind};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Check {
    pub rule: String,
    /// `pass`, `fail` or `not_run` (input missing: never counted as passed).
    pub status: String,
    pub detail: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LintReport {
    pub plan: String,
    pub pass: bool,
    pub checks: Vec<Check>,
}

impl LintReport {
    pub fn new(plan: &str) -> Self {
        Self { plan: plan.to_owned(), pass: true, checks: Vec::new() }
    }
    pub fn push(&mut self, rule: &str, bad: Vec<String>, ok_detail: String) {
        let status = if bad.is_empty() { "pass" } else { "fail" };
        if !bad.is_empty() {
            self.pass = false;
        }
        let detail = if bad.is_empty() { ok_detail } else { format!("{} problem(s)", bad.len()) };
        self.checks.push(Check { rule: rule.into(), status: status.into(), detail, items: bad });
    }
    pub fn not_run(&mut self, rule: &str, why: &str) {
        self.checks.push(Check { rule: rule.into(), status: "not_run".into(), detail: why.into(), items: Vec::new() });
    }
}

/// Human-scale bounds per opening kind: `[min w, max w, min h, max h]` (m).
fn opening_bounds(k: OpeningKind) -> [f64; 4] {
    match k {
        OpeningKind::Door => [0.75, 2.2, 1.85, 3.2],
        OpeningKind::Gate => [2.4, 5.0, 3.0, 6.5],
        OpeningKind::Window => [0.35, 2.0, 0.6, 3.5],
        OpeningKind::Slit => [0.05, 0.25, 0.7, 2.2],
    }
}

fn seg_dist(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
    let l2 = dx * dx + dz * dz;
    let t = if l2 < 1e-12 { 0.0 } else { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dz) / l2).clamp(0.0, 1.0) };
    ap::dist(p, [a[0] + dx * t, a[1] + dz * t])
}

pub fn point_in(poly: &[[f64; 2]], p: [f64; 2]) -> bool {
    let mut inside = false;
    let n = poly.len();
    let mut j = n - 1;
    for i in 0..n {
        let (a, b) = (poly[i], poly[j]);
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0] {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn segs_cross(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2]) -> bool {
    let o = |p: [f64; 2], q: [f64; 2], r: [f64; 2]| (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0]);
    let (d1, d2, d3, d4) = (o(a, b, c), o(a, b, d), o(c, d, a), o(c, d, b));
    d1 * d2 < -1e-9 && d3 * d4 < -1e-9
}

/// Corners of a building footprint.
pub fn footprint(b: &ap::Building) -> Vec<[f64; 2]> {
    let (c, s) = (b.yaw_deg.to_radians().cos(), b.yaw_deg.to_radians().sin());
    let (hx, hz) = (b.footprint_m[0] * 0.5, b.footprint_m[1] * 0.5);
    [[-hx, -hz], [hx, -hz], [hx, hz], [-hx, hz]].iter().map(|q| [b.at_m[0] + q[0] * c - q[1] * s, b.at_m[1] + q[0] * s + q[1] * c]).collect()
}

fn poly_overlap(a: &[[f64; 2]], b: &[[f64; 2]]) -> bool {
    for i in 0..a.len() {
        for j in 0..b.len() {
            if segs_cross(a[i], a[(i + 1) % a.len()], b[j], b[(j + 1) % b.len()]) {
                return true;
            }
        }
    }
    point_in(b, a[0]) || point_in(a, b[0])
}

fn turn_deg(w: &ap::WallRun, v: usize) -> Option<f64> {
    let n = w.points_m.len();
    if !w.closed && (v == 0 || v == n - 1) {
        return None;
    }
    let (p, q, r) = (w.points_m[(v + n - 1) % n], w.points_m[v], w.points_m[(v + 1) % n]);
    let a = (q[1] - p[1]).atan2(q[0] - p[0]);
    let b = (r[1] - q[1]).atan2(r[0] - q[0]);
    let mut d = (b - a).to_degrees();
    while d > 180.0 {
        d -= 360.0;
    }
    while d < -180.0 {
        d += 360.0;
    }
    Some(d.abs())
}

/// Arc-length position of `edge + t` along a wall.
fn arc(w: &ap::WallRun, at: f64) -> f64 {
    let e = at.floor() as usize;
    let mut s = 0.0;
    for k in 0..e.min(ap::edge_count(w)) {
        let (a, b) = ap::edge(w, k);
        s += ap::dist(a, b);
    }
    if e < ap::edge_count(w) {
        let (a, b) = ap::edge(w, e);
        s += ap::dist(a, b) * (at - e as f64);
    }
    s
}

fn wall_len(w: &ap::WallRun) -> f64 {
    arc(w, ap::edge_count(w) as f64)
}

/// Run every plan rule. `tower_tiers`: the radii the kit offers (empty = not checked).
pub fn lint_plan(p: &ArchPlan, tower_tiers: &[f64]) -> LintReport {
    let mut r = LintReport::new(&p.id);
    let rules = &p.rules;

    // Closed loops: every ward's wall is closed, simple (no self-crossing), at least 3 points.
    let mut bad = Vec::new();
    for wd in &p.wards {
        let Some(w) = ap::wall(p, &wd.wall) else { continue };
        if !w.closed || w.points_m.len() < 3 {
            bad.push(format!("ward `{}`: wall `{}` is not a closed loop", wd.id, w.id));
            continue;
        }
        let n = w.points_m.len();
        for i in 0..n {
            for j in i + 2..n {
                if i == 0 && j == n - 1 {
                    continue;
                }
                let (a, b) = ap::edge(w, i);
                let (c, d) = ap::edge(w, j);
                if segs_cross(a, b, c, d) {
                    bad.push(format!("wall `{}`: edges {i} and {j} cross", w.id));
                }
            }
        }
    }
    for wd in &p.wards {
        if let (Some(i), Some(w)) = (&wd.inside, ap::wall(p, &wd.wall)) {
            // A ward abutting its outer tier (the outer wall leaves the shared edges open) sits
            // beside it, not inside it.
            if let Some(outer) = p.wards.iter().find(|x| &x.id == i).and_then(|o| ap::wall(p, &o.wall)).filter(|o| o.open_edges.is_empty()) {
                // Inside the enclosing ward, or on its boundary (a ward abutting another).
                let on_edge = |q: [f64; 2]| (0..outer.points_m.len()).any(|k| seg_dist(q, outer.points_m[k], outer.points_m[(k + 1) % outer.points_m.len()]) < 1.0);
                let out: Vec<_> = w.points_m.iter().filter(|q| !point_in(&outer.points_m, **q) && !on_edge(**q)).collect();
                if !out.is_empty() {
                    bad.push(format!("ward `{}`: {} wall point(s) outside ward `{i}`", wd.id, out.len()));
                }
            }
        }
    }
    r.push("closed_loops", bad, format!("{} ward(s) closed and simple", p.wards.len()));

    // Towers on the wall line.
    let mut bad = Vec::new();
    for t in &p.towers {
        let Some(w) = t.wall.as_deref().and_then(|id| ap::wall(p, id)) else { continue };
        let c = ap::tower_at(p, t);
        let d = (0..ap::edge_count(w)).map(|e| {
            let (a, b) = ap::edge(w, e);
            seg_dist(c, a, b)
        });
        let d = d.fold(f64::MAX, f64::min);
        if d > t.radius_m * rules.tower_line_share {
            bad.push(format!("tower `{}` is {:.2} m off wall `{}` (radius {:.2})", t.id, d, w.id, t.radius_m));
        }
    }
    r.push("towers_on_wall_line", bad, format!("{} wall tower(s) straddle their line", p.towers.iter().filter(|t| t.wall.is_some()).count()));

    // Corners need towers; no curtain run longer than max_run_m between flankers (towers or gates).
    let mut bad = Vec::new();
    let mut runs = Vec::new();
    for w in &p.walls {
        if p.profiles.get(&w.profile).is_some_and(|pr| pr.construction == Construction::Palisade) {
            continue;
        }
        // Towers of another wall standing on a vertex (a junction with an inner curtain) flank
        // it as well.
        let foreign: Vec<f64> = (0..w.points_m.len())
            .filter(|&v| p.towers.iter().filter(|t| t.wall.as_deref() != Some(w.id.as_str())).any(|t| ap::dist(ap::tower_at(p, t), w.points_m[v]) <= t.radius_m + 1.5))
            .map(|v| v as f64)
            .collect();
        let flank: Vec<f64> = p
            .towers
            .iter()
            .filter(|t| t.wall.as_deref() == Some(w.id.as_str()))
            .map(|t| t.at_vertex.map_or_else(|| t.at_edge.unwrap_or(0.0), |v| v as f64))
            .chain(p.gates.iter().filter(|g| g.wall == w.id).map(|g| g.at_edge))
            .chain(foreign)
            .collect();
        for v in 0..w.points_m.len() {
            if let Some(a) = turn_deg(w, v)
                && a > rules.corner_deg
                && !flank.iter().any(|f| (f - v as f64).abs() < 1e-6 || (w.closed && (f - (v + w.points_m.len()) as f64).abs() < 1e-6))
            {
                bad.push(format!("wall `{}` vertex {v} turns {a:.0} deg with no tower", w.id));
            }
        }
        let total = wall_len(w);
        let mut s: Vec<f64> = flank.iter().map(|f| arc(w, *f)).collect();
        s.sort_by(f64::total_cmp);
        let mut gaps = Vec::new();
        if s.is_empty() {
            gaps.push(total);
        } else {
            for k in 1..s.len() {
                gaps.push(s[k] - s[k - 1]);
            }
            if w.closed {
                gaps.push(total - s[s.len() - 1] + s[0]);
            } else {
                gaps.push(s[0]);
                gaps.push(total - s[s.len() - 1]);
            }
        }
        for g in &gaps {
            runs.push(*g);
            if *g > rules.max_run_m {
                bad.push(format!("wall `{}`: {g:.1} m between flankers (max {})", w.id, rules.max_run_m));
            }
        }
    }
    let longest = runs.iter().cloned().fold(0.0, f64::max);
    r.push("corner_and_run_flanking", bad, format!("longest unflanked run {longest:.1} m"));

    // Tower clearance: bodies (centre distance minus radii) at least min_tower_clearance apart.
    let mut bad = Vec::new();
    let towers: Vec<(&str, [f64; 2], f64)> = p
        .towers
        .iter()
        .map(|t| (t.id.as_str(), ap::tower_at(p, t), t.radius_m))
        .chain(p.gates.iter().flat_map(|g| gate_flankers(p, g)))
        .collect();
    let wall_of = |id: &str| p.towers.iter().find(|t| t.id == id).and_then(|t| t.wall.clone());
    let mut min_clear = f64::MAX;
    for i in 0..towers.len() {
        for j in i + 1..towers.len() {
            let c = ap::dist(towers[i].1, towers[j].1) - towers[i].2 - towers[j].2;
            min_clear = min_clear.min(c);
            // Towers on different walls (an inner ward's tier above an outer one) read apart at
            // a smaller gap than neighbours on one wall line.
            let same = wall_of(towers[i].0) == wall_of(towers[j].0);
            let min = if same { MIN_TOWER_CLEARANCE_M } else { MIN_TOWER_CLEARANCE_CROSS_WALL_M };
            if c < min {
                bad.push(format!("towers `{}` and `{}` are {c:.1} m apart (min {min})", towers[i].0, towers[j].0));
            }
        }
    }
    r.push("tower_clearance", bad, format!("closest tower bodies {:.1} m apart", if towers.len() > 1 { min_clear } else { 0.0 }));

    // No exposed wall ends: an open masonry run must end in a tower or a gate.
    let mut bad = Vec::new();
    for w in p.walls.iter().filter(|w| !w.closed) {
        if p.profiles.get(&w.profile).is_some_and(|pr| pr.construction == Construction::Palisade) {
            continue;
        }
        let last = w.points_m.len() - 1;
        for (v, at) in [(0usize, 0.0f64), (last, ap::edge_count(w) as f64)] {
            let tower = p.towers.iter().any(|t| t.wall.as_deref() == Some(w.id.as_str()) && (t.at_vertex == Some(v) || t.at_edge.is_some_and(|a| (a - at).abs() < 1e-6)));
            let gate = p.gates.iter().any(|g| g.wall == w.id && (g.at_edge - at).abs() < 0.05);
            if !tower && !gate {
                bad.push(format!("wall `{}` vertex {v}: exposed end (end every run in a tower or a gate)", w.id));
            }
        }
    }
    r.push("no_exposed_ends", bad, "every open run ends in a tower or a gate".into());

    // A wall entering a tower must be swallowed by it: the wall's inner face at the tower must
    // still be inside the body (thick walls into thin towers leave a step at the inner face).
    let mut bad = Vec::new();
    for t in &p.towers {
        let Some(w) = t.wall.as_deref().and_then(|id| ap::wall(p, id)) else { continue };
        let Some(pr) = p.profiles.get(&w.profile) else { continue };
        if pr.construction == Construction::Palisade || t.shape == ap::TowerShape::Square {
            continue;
        }
        let cz = t.radius_m - t.projection_m;
        let worst = (pr.thickness_m - cz).abs().max(cz.abs());
        if worst > t.radius_m - 0.3 {
            bad.push(format!("tower `{}` (r {}) cannot swallow wall `{}` ({} m thick, centre {:.2} m inside the face): move it inward (projection) or widen it", t.id, t.radius_m, w.id, pr.thickness_m, cz));
        }
    }
    r.push("towers_swallow_walls", bad, "every wall end lies inside its tower".into());

    // Discrete tiers: radii from the kit's tiers, rises in whole metres.
    if tower_tiers.is_empty() {
        r.not_run("tower_tiers", "no kit tiers given (--kit)");
    } else {
        let bad: Vec<String> = p
            .towers
            .iter()
            .filter(|t| !tower_tiers.iter().any(|k| (k - t.radius_m).abs() < 1e-6) || (t.rise_m - t.rise_m.round()).abs() > 1e-6)
            .map(|t| format!("tower `{}`: radius {} / rise {} not on the kit tiers {tower_tiers:?} / whole metres", t.id, t.radius_m, t.rise_m))
            .collect();
        r.push("tower_tiers", bad, format!("{} tower(s) on tiers {tower_tiers:?}", p.towers.len()));
    }

    // Gates sit on their wall where their road arrives.
    let mut bad = Vec::new();
    for g in &p.gates {
        let Some(w) = ap::wall(p, &g.wall) else { continue };
        let at = ap::along(w, g.at_edge);
        let width = p.openings.get(&g.opening).map_or(3.0, |o| o.width_m);
        match g.road.as_deref().and_then(|id| p.roads.iter().find(|x| x.id == id)) {
            Some(road) => {
                let d = road.points_m.iter().map(|q| ap::dist(*q, at)).fold(f64::MAX, f64::min);
                if d > width.max(road.width_m) {
                    bad.push(format!("gate `{}`: road `{}` ends {d:.1} m from it", g.id, road.id));
                }
            }
            None => {
                // Inner gates open from the enclosing ward's yard; outer gates need their road.
                let inner = p.wards.iter().any(|wd| wd.wall == g.wall && wd.inside.is_some());
                if g.kind != ap::GateKind::Postern && !inner {
                    bad.push(format!("gate `{}` has no road", g.id));
                }
            }
        }
    }
    for road in &p.roads {
        if !p.gates.iter().any(|g| g.road.as_deref() == Some(road.id.as_str())) {
            bad.push(format!("road `{}` reaches no gate", road.id));
        }
    }
    r.push("gate_on_road", bad, format!("{} gate(s) on their roads", p.gates.len()));

    // Buildings inside their ward, against their wall, not overlapping each other or towers.
    let mut bad = Vec::new();
    for b in &p.buildings {
        let fp = footprint(b);
        let Some(w) = p.wards.iter().find(|x| x.id == b.ward).and_then(|x| ap::wall(p, &x.wall)) else { continue };
        let th = p.profiles.get(&w.profile).map_or(1.5, |pr| pr.thickness_m);
        let outside: Vec<_> = fp.iter().filter(|q| !point_in(&w.points_m, **q)).collect();
        if !outside.is_empty() {
            bad.push(format!("building `{}`: {} corner(s) outside ward `{}`", b.id, outside.len(), b.ward));
        }
        if let Some(a) = b.against.as_deref().and_then(|id| ap::wall(p, id)) {
            let th_a = p.profiles.get(&a.profile).map_or(th, |pr| pr.thickness_m);
            let d = fp
                .iter()
                .map(|q| (0..ap::edge_count(a)).map(|e| ap::edge(a, e)).map(|(x, y)| seg_dist(*q, x, y)).fold(f64::MAX, f64::min))
                .fold(f64::MAX, f64::min);
            // Against the inner face (inside the ward) or the outer face (a building in the
            // lower ward backing onto an inner curtain).
            if (d - th_a).abs() > 0.5 && d > 0.5 {
                bad.push(format!("building `{}`: nearest corner {d:.2} m from wall `{}` line (inner face at {th_a:.2})", b.id, a.id));
            }
        }
        for t in &towers {
            let inside = point_in(&fp, t.1) || fp.iter().enumerate().any(|(k, q)| seg_dist(t.1, *q, fp[(k + 1) % fp.len()]) < t.2);
            if inside {
                bad.push(format!("building `{}` overlaps tower `{}`", b.id, t.0));
            }
        }
    }
    for i in 0..p.buildings.len() {
        for j in i + 1..p.buildings.len() {
            if poly_overlap(&footprint(&p.buildings[i]), &footprint(&p.buildings[j])) {
                bad.push(format!("buildings `{}` and `{}` overlap", p.buildings[i].id, p.buildings[j].id));
            }
        }
    }
    r.push("buildings_placed", bad, format!("{} building(s) inside wards, no overlaps", p.buildings.len()));

    // Openings and parapets at human scale.
    let mut bad = Vec::new();
    for (n, o) in &p.openings {
        let [w0, w1, h0, h1] = opening_bounds(o.kind);
        if !(w0..=w1).contains(&o.width_m) || !(h0..=h1).contains(&o.height_m) {
            bad.push(format!("opening `{n}` ({:?}) {}x{} m outside {w0}-{w1} x {h0}-{h1}", o.kind, o.width_m, o.height_m));
        }
    }
    for (n, pr) in &p.profiles {
        if pr.construction == Construction::Palisade {
            match &pr.palisade {
                None => bad.push(format!("profile `{n}`: palisade construction without `palisade` posts")),
                Some(pa) => {
                    if !(2.0..=6.0).contains(&pr.height_m) {
                        bad.push(format!("profile `{n}`: palisade {} m tall (want 2-6 m: above a man, below a ladder's ease)", pr.height_m));
                    }
                    if !(0.12..=0.5).contains(&pa.post_diameter_m) || pa.spacing_m < pa.post_diameter_m || pa.spacing_m > pa.post_diameter_m + 0.08 {
                        bad.push(format!("profile `{n}`: posts {} m every {} m (want 0.12-0.5 m, gaps under 8 cm)", pa.post_diameter_m, pa.spacing_m));
                    }
                }
            }
            continue;
        }
        let walk = pr.thickness_m - pr.parapet.as_ref().map_or(0.0, |x| x.thickness_m);
        if walk < 1.0 {
            bad.push(format!("profile `{n}`: wall-walk {walk:.2} m wide (min 1.0)"));
        }
        if let Some(pa) = &pr.parapet {
            let sill = pa.height_m - pa.crenel_height_m;
            if !(1.6..=2.4).contains(&pa.height_m) || !(0.8..=1.3).contains(&sill) {
                bad.push(format!("profile `{n}`: merlon {} m / crenel sill {sill:.2} m (want 1.6-2.4 / 0.8-1.3)", pa.height_m));
            }
            if !(0.5..=1.2).contains(&pa.crenel_width_m) || !(0.8..=2.5).contains(&pa.merlon_width_m) {
                bad.push(format!("profile `{n}`: crenel {} m / merlon {} m wide (want 0.5-1.2 / 0.8-2.5)", pa.crenel_width_m, pa.merlon_width_m));
            }
        }
    }
    if !(0.15..=0.6).contains(&p.masonry.course_height_m) {
        bad.push(format!("masonry course {} m (real courses 0.15-0.6 m)", p.masonry.course_height_m));
    }
    r.push("human_scale", bad, format!("{} opening type(s), {} profile(s), course {} m", p.openings.len(), p.profiles.len(), p.masonry.course_height_m));

    crate::arch_fortress::lint(p, &mut r);

    // Wall-walk continuity and reachability.
    let mut bad = Vec::new();
    let mut nodes: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    fn link(nodes: &mut BTreeMap<String, BTreeSet<String>>, a: String, b: String) {
        nodes.entry(a.clone()).or_default().insert(b.clone());
        nodes.entry(b).or_default().insert(a);
    }
    let mut grounded_nodes = BTreeSet::new();
    for w in &p.walls {
        if p.profiles.get(&w.profile).is_some_and(|pr| pr.construction == Construction::Palisade) {
            continue;
        }
        let Some(walk) = &w.walk_m else {
            continue;
        };
        let edges = ap::edge_count(w);
        let tower_vertex = |v: usize| p.towers.iter().find(|t| t.wall.as_deref() == Some(w.id.as_str()) && t.at_vertex == Some(v));
        for e in 0..edges {
            if w.open_edges.contains(&e) {
                continue;
            }
            let me = format!("{}#{e}", w.id);
            nodes.entry(me.clone()).or_default();
            if w.access.iter().any(|a| a.floor() as usize == e.min(edges - 1)) {
                grounded_nodes.insert(me.clone());
            }
            // Towers along this edge split nothing (they sit on it); join them to it.
            for t in p.towers.iter().filter(|t| t.wall.as_deref() == Some(w.id.as_str())) {
                let on = match (t.at_vertex, t.at_edge) {
                    (Some(v), _) => v == e || (v + edges - 1) % edges == e && (w.closed || v > 0),
                    (_, Some(a)) => a.floor() as usize == e || (a.fract() < 1e-9 && a as usize == e + 1),
                    _ => false,
                };
                if on {
                    link(&mut nodes, me.clone(), t.id.clone());
                }
            }
            for g in p.gates.iter().filter(|g| g.wall == w.id && (g.at_edge.floor() as usize == e)) {
                link(&mut nodes, me.clone(), g.id.clone());
                grounded_nodes.insert(g.id.clone());
            }
            let next = e + 1;
            if next >= edges && !w.closed {
                continue;
            }
            let v = next % w.points_m.len();
            if w.open_edges.contains(&(next % edges)) {
                continue;
            }
            let other = format!("{}#{}", w.id, next % edges);
            let dh = (walk[next % edges] - walk[e]).abs();
            if tower_vertex(v).is_some() || w.stairs.contains(&v) {
                link(&mut nodes, me.clone(), other);
            } else if dh < 1e-6 {
                link(&mut nodes, me.clone(), other);
            } else {
                bad.push(format!("wall `{}` vertex {v}: walk steps {dh:.2} m with no tower or stair", w.id));
            }
        }
    }
    for t in &p.towers {
        if t.ward_door {
            grounded_nodes.insert(t.id.clone());
        }
    }
    // Reachability from the yard.
    let mut seen: BTreeSet<String> = grounded_nodes.iter().filter(|n| nodes.contains_key(*n)).cloned().collect();
    let mut stack: Vec<String> = seen.iter().cloned().collect();
    while let Some(n) = stack.pop() {
        for m in nodes.get(&n).cloned().unwrap_or_default() {
            if seen.insert(m.clone()) {
                stack.push(m);
            }
        }
    }
    let walks: Vec<&String> = nodes.keys().filter(|k| k.contains('#')).collect();
    let unreached: Vec<String> = walks.iter().filter(|k| !seen.contains(**k)).map(|k| format!("walk `{k}` not reachable from a yard stair, gate or tower door")).collect();
    let n_walks = walks.len();
    bad.extend(unreached);
    if p.walls.iter().any(|w| w.walk_m.is_none()) {
        r.not_run("walk_continuous_reachable", "walk levels unresolved (run `agf arch resolve` or author walk_m)");
    } else {
        r.push("walk_continuous_reachable", bad, format!("{n_walks} walk edge(s) continuous and reachable"));
    }

    // High point: the building marked high_point stands on the highest ground of its ward.
    let marked: Vec<_> = p.buildings.iter().filter(|b| b.high_point).collect();
    if marked.is_empty() {
        r.not_run("keep_on_high_point", "no building marked high_point");
    } else if marked.iter().any(|b| b.ground_m.is_none()) || p.walls.iter().any(|w| w.ground_m.is_none()) {
        r.not_run("keep_on_high_point", "ground not resolved");
    } else {
        let mut bad = Vec::new();
        for b in marked {
            let w = p.wards.iter().find(|x| x.id == b.ward).and_then(|x| ap::wall(p, &x.wall));
            let hi = w.and_then(|w| w.ground_m.as_ref()).map_or(f64::MIN, |g| g.iter().cloned().fold(f64::MIN, f64::max));
            let others = p.buildings.iter().filter(|o| o.ward == b.ward && o.id != b.id).filter_map(|o| o.ground_m).fold(f64::MIN, f64::max);
            let g = b.ground_m.unwrap_or(0.0);
            if g + 0.5 < hi.max(others) {
                bad.push(format!("`{}` stands at {g:.1} m; ward ground reaches {:.1} m", b.id, hi.max(others)));
            }
        }
        r.push("keep_on_high_point", bad, "high-point building on the ward's highest ground".into());
    }

    // Named surface anchors (e.g. dragon landing platform on keep top): clear usable area,
    // no pitched roof or spiky obstructions, near-vertical up vector, and consistent world coords.
    if p.anchors.is_empty() {
        r.not_run("landing_anchor_clear", "no surface anchors declared in plan");
    } else {
        let mut bad = Vec::new();
        for a in &p.anchors {
            let ulen = (a.up[0] * a.up[0] + a.up[1] * a.up[1] + a.up[2] * a.up[2]).sqrt().max(1e-9);
            if a.up[1] / ulen < 0.95 {
                bad.push(format!("anchor `{}`: up vector {:?} is not near-vertical", a.id, a.up));
            }
            if let Some(min_sz) = a.min_usable_size_m {
                let mut u = a.usable_size_m;
                let mut m = min_sz;
                u.sort_by(f64::total_cmp);
                m.sort_by(f64::total_cmp);
                if u[0] + 1e-6 < m[0] || u[1] + 1e-6 < m[1] {
                    bad.push(format!(
                        "anchor `{}`: usable_size_m {:?} is smaller than required min_usable_size_m {:?}",
                        a.id, a.usable_size_m, min_sz
                    ));
                }
            }
            if let Some(host) = &a.on {
                if let Some(b) = p.buildings.iter().find(|b| &b.id == host) {
                    if b.roof.kind != ap::RoofKind::Crenellated && b.roof.height_m > 0.25 {
                        bad.push(format!(
                            "anchor `{}` on `{}`: {:?} roof ({:.1} m) blocks open landing platform",
                            a.id, b.id, b.roof.kind, b.roof.height_m
                        ));
                    }
                    if b.bartizans > 0 {
                        bad.push(format!(
                            "anchor `{}` on `{}`: {} corner bartizan(s) obstruct landing area",
                            a.id, b.id, b.bartizans
                        ));
                    }
                    if b.chimneys > 0 {
                        bad.push(format!(
                            "anchor `{}` on `{}`: {} chimney(s) obstruct landing area",
                            a.id, b.id, b.chimneys
                        ));
                    }
                    if b.spire.is_some() {
                        bad.push(format!("anchor `{}` on `{}`: roof spire obstructs landing area", a.id, b.id));
                    }
                    let out = match &b.parapet {
                        Some(pa) if pa.machicolated => 0.45,
                        Some(_) => 0.30,
                        None => 0.0,
                    };
                    let pt = b.parapet.as_ref().map_or(0.0, |pa| pa.thickness_m);
                    // Interior deck extents inside parapet inner face.
                    let deck_hx = b.footprint_m[0] * 0.5 + out - pt;
                    let deck_hz = b.footprint_m[1] * 0.5 + out - pt;
                    // Anchor usable rect in building local XZ.
                    let [lx, _, lz] = a.local_offset_m;
                    let (ux0, ux1) = (lx - a.usable_size_m[0] * 0.5, lx + a.usable_size_m[0] * 0.5);
                    let (uz0, uz1) = (lz - a.usable_size_m[1] * 0.5, lz + a.usable_size_m[1] * 0.5);
                    let margin = 0.25;
                    if ux0 < -deck_hx + margin || ux1 > deck_hx - margin || uz0 < -deck_hz + margin || uz1 > deck_hz - margin {
                        bad.push(format!(
                            "anchor `{}` on `{}`: usable rect [{ux0:.2}..{ux1:.2}] x [{uz0:.2}..{uz1:.2}] exceeds clear parapet interior [{:.2}..{:.2}] x [{:.2}..{:.2}]",
                            a.id,
                            b.id,
                            -deck_hx + margin,
                            deck_hx - margin,
                            -deck_hz + margin,
                            deck_hz - margin
                        ));
                    }
                    if b.stair_turret {
                        // Stair turret sits at corner (+hx + 0.15, -hz - 0.15), radius 1.75 m.
                        let tcx = b.footprint_m[0] * 0.5 + 0.15;
                        let tcz = -(b.footprint_m[1] * 0.5 + 0.15);
                        let tr = 1.75 + 0.35; // radius + safety margin
                        let near_x = tcx.clamp(ux0, ux1);
                        let near_z = tcz.clamp(uz0, uz1);
                        let d = ((tcx - near_x).powi(2) + (tcz - near_z).powi(2)).sqrt();
                        if d < tr {
                            bad.push(format!(
                                "anchor `{}` on `{}`: usable rect clears corner stair turret by only {:.2} m (need >= {tr:.2} m from turret centre)",
                                a.id, b.id, d
                            ));
                        }
                    }
                    if let (Some(_), Some(pos), Some(expect)) = (b.ground_m, a.position_m, ap::anchor_world_pos(p, a)) {
                        if (pos[0] - expect[0]).abs() > 0.05 || (pos[1] - expect[1]).abs() > 0.05 || (pos[2] - expect[2]).abs() > 0.05 {
                            bad.push(format!(
                                "anchor `{}` on `{}`: position_m {:?} does not match resolved deck position {:?}",
                                a.id, b.id, pos, expect
                            ));
                        }
                    }
                    // Ensure no neighbouring building or tower overhangs the anchor's usable rectangle above deck elevation.
                    if let Some(apos) = ap::anchor_world_pos(p, a) {
                        let ang = b.yaw_deg.to_radians();
                        let (c, s) = (ang.cos(), ang.sin());
                        let pad_poly: Vec<[f64; 2]> = [
                            [ux0, uz0],
                            [ux1, uz0],
                            [ux1, uz1],
                            [ux0, uz1],
                        ]
                        .iter()
                        .map(|q| [b.at_m[0] + q[0] * c - q[1] * s, b.at_m[1] + q[0] * s + q[1] * c])
                        .collect();
                        for ob in p.buildings.iter().filter(|ob| ob.id != b.id) {
                            let ob_base = ob.ground_m.or_else(|| p.wards.iter().find(|wd| wd.id == ob.ward).and_then(|wd| wd.level_m)).unwrap_or(0.0);
                            let ob_top = ob_base + ob.height_m + if ob.roof.kind == ap::RoofKind::Crenellated { 0.0 } else { ob.roof.height_m };
                            if ob_top > apos[1] && poly_overlap(&pad_poly, &footprint(ob)) {
                                bad.push(format!("anchor `{}` on `{}`: building `{}` overhangs usable area (top {:.1} m > deck {:.1} m)", a.id, b.id, ob.id, ob_top, apos[1]));
                            }
                        }
                        for ot in &p.towers {
                            let tc = ap::tower_at(p, ot);
                            let t_top = ot.ground_m.unwrap_or(0.0) + p.profiles.get(&ot.profile).map_or(8.0, |pr| pr.height_m) + ot.rise_m + ot.roof.height_m;
                            let near = point_in(&pad_poly, tc) || pad_poly.iter().enumerate().any(|(k, q)| seg_dist(tc, *q, pad_poly[(k + 1) % pad_poly.len()]) < ot.radius_m);
                            if t_top > apos[1] && near {
                                bad.push(format!("anchor `{}` on `{}`: tower `{}` overhangs usable area (top {:.1} m > deck {:.1} m)", a.id, b.id, ot.id, t_top, apos[1]));
                            }
                        }
                    }
                } else if let Some(t) = p.towers.iter().find(|t| &t.id == host) {
                    if t.roof.kind != ap::RoofKind::Crenellated && t.roof.height_m > 0.25 {
                        bad.push(format!("anchor `{}` on tower `{}`: {:?} roof blocks open landing platform", a.id, t.id, t.roof.kind));
                    }
                    let pt = p.profiles.get(&t.profile).and_then(|pr| pr.parapet.as_ref()).map_or(0.5, |pa| pa.thickness_m);
                    let r_clear = (t.radius_m - pt - 0.25).max(0.0);
                    let half_diag = 0.5 * a.usable_size_m[0].hypot(a.usable_size_m[1]);
                    if half_diag > r_clear {
                        bad.push(format!("anchor `{}` on tower `{}`: usable rect half-diagonal {half_diag:.2} m exceeds clear radius {r_clear:.2} m", a.id, t.id));
                    }
                }
            }
        }
        r.push("landing_anchor_clear", bad, format!("{} surface anchor(s) clear and unobstructed", p.anchors.len()));
    }
    let canonical_slots: Vec<_> = p.materials.iter().filter(|(_, m)| m.material_def.is_some()).collect();
    if !canonical_slots.is_empty() {
        let mut bad = Vec::new();
        for (slot_name, m) in &canonical_slots {
            let def_path = m.material_def.as_deref().unwrap_or("");
            if def_path.starts_with('/') || def_path.contains("..") {
                bad.push(format!("material `{slot_name}`: material_def `{def_path}` must be a clean repo-relative path"));
            }
            if m.tint.is_some() {
                bad.push(format!("material `{slot_name}`: per-lane `tint` is forbidden when `material_def` (`{def_path}`) is set"));
            }
            if m.target_srgb_median.is_some() {
                bad.push(format!("material `{slot_name}`: per-lane `target_srgb_median` is forbidden when `material_def` (`{def_path}`) is set"));
            }
        }
        r.push(
            "canonical_material_def",
            bad,
            format!("{} canonical material_def slot(s) clean (no per-lane tint/grade overrides)", canonical_slots.len()),
        );
    }
    r
}

/// Smallest gap between tower bodies on one wall (survey S1: after fitting, ≥ 6 m).
pub const MIN_TOWER_CLEARANCE_M: f64 = 6.0;
/// Smallest gap between towers on different walls (inner and outer curtains, different tiers).
pub const MIN_TOWER_CLEARANCE_CROSS_WALL_M: f64 = 4.0;

/// Flanking towers of a gatehouse as `(id, centre, radius)`.
pub fn gate_flankers(p: &ArchPlan, g: &ap::Gate) -> Vec<(&'static str, [f64; 2], f64)> {
    let (Some(f), Some(w)) = (&g.flankers, ap::wall(p, &g.wall)) else { return Vec::new() };
    let e = (g.at_edge.floor() as usize).min(ap::edge_count(w) - 1);
    let (a, b) = ap::edge(w, e);
    let l = ap::dist(a, b).max(1e-9);
    let d = [(b[0] - a[0]) / l, (b[1] - a[1]) / l];
    let c = ap::along(w, g.at_edge);
    let half = g.block_m.map_or(4.0, |bm| bm[1] * 0.5);
    let n = ap::inward(w, e);
    let out = f.projection_m.max(0.0);
    [-1.0, 1.0]
        .iter()
        .map(|s| ("gate-flanker", [c[0] + d[0] * half * s - n[0] * out, c[1] + d[1] * half * s - n[1] * out], f.radius_m))
        .collect()
}

#[cfg(test)]
mod tests {
    use crate::arch_plan;

    #[test]
    fn rivervale_castle_plan_passes_the_plan_rules() {
        let v: serde_json::Value = serde_json::from_str(include_str!("../../../examples/arch/rivervale-castle.arch.json")).unwrap();
        let p = arch_plan::from_value(v).unwrap();
        let r = super::lint_plan(&p, &crate::arch_kit::TOWER_RADIUS_TIERS_M);
        let failed: Vec<_> = r.checks.iter().filter(|c| c.status == "fail").collect();
        assert!(failed.is_empty(), "{failed:#?}");
    }

    #[test]
    fn rivervale_castle_is_reachable_from_the_road_and_a_closed_inner_gate_is_caught() {
        let v: serde_json::Value = serde_json::from_str(include_str!("../../../examples/arch/rivervale-castle.arch.json")).unwrap();
        let mut p = arch_plan::from_value(v).unwrap();
        // Flat ground stands in for the world (the graph check does not read heights).
        arch_plan::resolve(&mut p, &|_, _| 20.0, "flat");
        let mut r = super::LintReport::new(&p.id);
        crate::arch_nav::lint_reachability(&p, &mut r).unwrap();
        let c = r.checks.iter().find(|c| c.rule == "reachable_from_road").unwrap();
        assert_eq!(c.status, "pass", "{c:#?}");
        let doc = crate::arch_nav::nav(&p).unwrap();
        assert!(doc.links.iter().any(|l| l.kind == "gate" && l.toggle));
        assert!(doc.links.iter().any(|l| l.kind == "stair"));
        assert!(doc.surfaces.iter().any(|s| s.kind == "walk"));
        // Without the inner gate and the inner tower's ward door, the inner ward is cut off.
        p.gates.retain(|g| g.id != "inner-gate");
        for t in p.towers.iter_mut().filter(|t| t.id.starts_with("inner")) {
            t.ward_door = false;
        }
        p.walls[1].access.clear();
        let mut r = super::LintReport::new(&p.id);
        crate::arch_nav::lint_reachability(&p, &mut r).unwrap();
        let c = r.checks.iter().find(|c| c.rule == "reachable_from_road").unwrap();
        assert_eq!(c.status, "fail", "{c:#?}");
    }

    #[test]
    fn landing_anchor_clear_lint_accepts_flat_donjon_and_rejects_obstructions() {
        let v: serde_json::Value = serde_json::from_str(include_str!("../../../examples/arch/s02-roof-and-landing.arch.json")).unwrap();
        let mut p = arch_plan::from_value(v).unwrap();
        arch_plan::resolve(&mut p, &|_, _| 60.0, "flat");
        let r = super::lint_plan(&p, &crate::arch_kit::TOWER_RADIUS_TIERS_M);
        let c = r.checks.iter().find(|c| c.rule == "landing_anchor_clear").unwrap();
        assert_eq!(c.status, "pass", "{c:#?}");
        let anchor = p.anchors.iter().find(|a| a.id == "dragon_landing").expect("dragon_landing anchor");
        let pos = anchor.position_m.expect("resolved anchor position");
        assert!(pos[1] > 88.0 && pos[1] < 92.0, "unexpected deck y: {pos:?}");

        // Pitched roof on the keep must fail landing_anchor_clear.
        let mut bad_roof = p.clone();
        let keep = bad_roof.buildings.iter_mut().find(|b| b.id == "keep").unwrap();
        keep.roof.kind = arch_plan::RoofKind::Hip;
        keep.roof.height_m = 6.0;
        let r = super::lint_plan(&bad_roof, &crate::arch_kit::TOWER_RADIUS_TIERS_M);
        assert_eq!(r.checks.iter().find(|c| c.rule == "landing_anchor_clear").unwrap().status, "fail");

        // Spiky corner bartizans must fail landing_anchor_clear.
        let mut bad_bart = p.clone();
        bad_bart.buildings.iter_mut().find(|b| b.id == "keep").unwrap().bartizans = 4;
        let r = super::lint_plan(&bad_bart, &crate::arch_kit::TOWER_RADIUS_TIERS_M);
        assert_eq!(r.checks.iter().find(|c| c.rule == "landing_anchor_clear").unwrap().status, "fail");

        // Undersized usable area must fail landing_anchor_clear.
        let mut bad_sz = p.clone();
        bad_sz.anchors[0].usable_size_m = [6.0, 7.0];
        let r = super::lint_plan(&bad_sz, &crate::arch_kit::TOWER_RADIUS_TIERS_M);
        assert_eq!(r.checks.iter().find(|c| c.rule == "landing_anchor_clear").unwrap().status, "fail");

        // Shifting the usable pad into the corner stair turret must fail landing_anchor_clear.
        let mut bad_turret = p.clone();
        bad_turret.anchors[0].local_offset_m = [1.5, 0.0, -1.5];
        let r = super::lint_plan(&bad_turret, &crate::arch_kit::TOWER_RADIUS_TIERS_M);
        assert_eq!(r.checks.iter().find(|c| c.rule == "landing_anchor_clear").unwrap().status, "fail");

        // Tilted up vector must fail landing_anchor_clear.
        let mut bad_up = p.clone();
        bad_up.anchors[0].up = [0.5, 0.8, 0.0];
        let r = super::lint_plan(&bad_up, &crate::arch_kit::TOWER_RADIUS_TIERS_M);
        assert_eq!(r.checks.iter().find(|c| c.rule == "landing_anchor_clear").unwrap().status, "fail");
    }
}
