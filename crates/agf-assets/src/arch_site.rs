//! Site conform (docs/04 §11.3d): the terrain stamps an architecture plan asks for, so the plan
//! stands on contoured ground retained by its curtain walls instead of on tall footings or
//! bevelled wedding-cake plates.
//!
//! Retaining-wall site conform:
//! - Each ward's roughly-level courtyard floor is inset inside its built curtain wall (never
//!   protruding outside it), with a tight shoulder hidden inside the masonry wall thickness so the
//!   curtain wall rises from the lower slope/rock and retains the ward behind it — zero exposed
//!   bevelled earth apron.
//! - Courtyards carry a gentle natural contour slope (~1.8 deg) and subtle rocky undulation so
//!   they follow the crag contours rather than reading as dead-flat polygon plates.
//! - Rock-cut ditches carve steep cuttings across spur necks; road ramps grade winding approaches
//!   at <= max_grade_deg.
//! - Site lints (`lint_site`) verify: max straight terrace edge <= wall facet, no bevelled earth
//!   step without a retaining wall or broken rock, and summit height 50-70 m above the valley.
use crate::arch_lint::{self, LintReport};
use crate::arch_plan::{self as ap, ArchPlan, Construction};
use agf_wb_ground::{PlateauDesc, RampDesc, RampMode, ReliefDesc};
use anyhow::{Context, Result};

/// Footing depth the kit allows (m): ground that drops further under a piece fails the lint
/// (raise the terrain with the site stamps or change the plan).
pub const MAX_FOOTING_M: f64 = 2.0;

/// Acceptable crag summit elevation above the valley floor in front (m) for spur/hill fortresses.
pub const SUMMIT_ABOVE_VALLEY_M: (f64, f64) = (50.0, 70.0);

fn relief(id: String) -> ReliefDesc {
    serde_json::from_value(serde_json::json!({"id": id, "center_m": [0.0, 0.0], "radii_m": [1.0, 1.0], "lift_m": 0.0})).expect("relief literal")
}

/// Nesting depth of a ward along the `inside` chain (outermost = 0, middle = 1, inner = 2, ...).
fn ward_depth(p: &ArchPlan, id: &str) -> usize {
    let mut depth = 0usize;
    let mut cur = Some(id);
    while let Some(c) = cur {
        if depth > p.wards.len() {
            break;
        }
        cur = p.wards.iter().find(|w| w.id == c).and_then(|w| w.inside.as_deref());
        if cur.is_some() {
            depth += 1;
        }
    }
    depth
}

fn poly_centroid(pts: &[[f64; 2]]) -> [f64; 2] {
    let n = pts.len().max(1) as f64;
    let s = pts.iter().fold([0.0, 0.0], |a, b| [a[0] + b[0], a[1] + b[1]]);
    [s[0] / n, s[1] / n]
}

/// Downhill front direction of the castle: unit vector from innermost ward centroid toward
/// outermost ward centroid (or front normal of outer ward if single ward).
fn downhill_dir(p: &ArchPlan) -> [f64; 2] {
    let mut wards: Vec<&ap::Ward> = p.wards.iter().collect();
    wards.sort_by_key(|w| ward_depth(p, &w.id));
    if wards.len() >= 2
        && let (Some(w_out), Some(w_in)) = (ap::wall(p, &wards[0].wall), ap::wall(p, &wards[wards.len() - 1].wall))
    {
        let c_out = poly_centroid(&w_out.points_m);
        let c_in = poly_centroid(&w_in.points_m);
        let dx = c_out[0] - c_in[0];
        let dz = c_out[1] - c_in[1];
        let l = dx.hypot(dz);
        if l > 1.0 {
            return [dx / l, dz / l];
        }
    }
    [-0.3902, 0.9207]
}

/// Ward retaining-wall terraces (outer first, then middle, then inner), rock-cut ditches, and road
/// ramps. `ground` is the natural crag ground before site conform stamps.
pub fn stamps(p: &ArchPlan, ground: &dyn Fn(f64, f64) -> f64, shoulder_m: f64) -> Result<Vec<ReliefDesc>> {
    let mut out = Vec::new();
    let mut wards: Vec<&ap::Ward> = p.wards.iter().collect();
    wards.sort_by(|a, b| {
        ward_depth(p, &a.id)
            .cmp(&ward_depth(p, &b.id))
            .then_with(|| a.level_m.unwrap_or(0.0).total_cmp(&b.level_m.unwrap_or(0.0)))
    });
    let front_dir = downhill_dir(p);
    // Gentle ~1.8 deg courtyard drainage/contour slope downhill toward the front (0.031 m/m).
    let slope = [-front_dir[0] * 0.031, -front_dir[1] * 0.031];
    let mut levels = std::collections::BTreeMap::new();
    for (idx, wd) in wards.iter().enumerate() {
        let w = ap::wall(p, &wd.wall).with_context(|| format!("ward `{}`", wd.id))?;
        let pr = &p.profiles[&w.profile];
        // Retaining-wall conform: inset built edges to the wall's centerline so the vertical step
        // happens strictly INSIDE the masonry wall thickness, leaving zero exposed bevel apron
        // outside the wall. Open edges (abutting an upper ward's retaining curtain) stay at 0 so
        // the lower ward floor reaches cleanly to the upper curtain's foot.
        let inset_built = (pr.thickness_m * 0.45).clamp(0.6, 1.4);
        let poly = inset_ward_polygon(w, inset_built);
        let level = match wd.level_m {
            Some(l) => l,
            None => {
                let mut g: Vec<f64> = w.points_m.iter().map(|q| ground(q[0], q[1])).collect();
                g.sort_by(f64::total_cmp);
                (g[g.len() / 2] * 2.0).round() / 2.0
            }
        };
        levels.insert(wd.id.clone(), level);
        let mut r = relief(format!("{}-{}-terrace", p.id, wd.id));
        // Tight shoulder completely concealed within the retaining wall thickness.
        let shoulder = shoulder_m.min(pr.thickness_m * 0.65).max(0.8);
        r.plateau = Some(PlateauDesc {
            polygon_m: poly,
            level_m: level,
            shoulder_m: shoulder,
            mode: RampMode::Both,
            slope_m_per_m: slope,
            roughness_m: 0.35,
            seed: (idx as u64 + 1) * 97 + 13,
        });
        out.push(r);
    }
    // Rock-cut ditches: the ground along the line pulled down to `depth_m` below its rim.
    for d in &p.ditches {
        let path: Vec<[f64; 3]> = d.points_m.iter().map(|q| [q[0], q[1], ground(q[0], q[1]) - d.depth_m]).collect();
        let mut r = relief(format!("{}-{}-ditch", p.id, d.id));
        r.ramp = Some(RampDesc {
            path_m: path,
            half_width_m: d.width_m * 0.5,
            shoulder_m: 1.8,
            shoulder_left_m: None,
            shoulder_right_m: None,
            mode: RampMode::Cut,
        });
        out.push(r);
    }
    // Roads: from their first point's ground to the level of the ward their masonry gate opens
    // into, linear in arc length (the lint checks the grade). Tight cliff-side shoulders avoid
    // bloated smooth earth aprons on steep crag flanks.
    for road in &p.roads {
        let g = p
            .gates
            .iter()
            .filter(|g| g.road.as_deref() == Some(road.id.as_str()))
            .find(|g| p.wards.iter().any(|wd| wd.wall == g.wall))
            .or_else(|| p.gates.iter().find(|g| g.road.as_deref() == Some(road.id.as_str())));
        let Some(g) = g else { continue };
        let ward = p.wards.iter().find(|wd| wd.wall == g.wall).map(|wd| wd.id.clone());
        let end_y = ward.and_then(|w| levels.get(&w).copied()).unwrap_or_else(|| {
            let l = road.points_m.last().unwrap();
            ground(l[0], l[1])
        });
        let start = road.points_m[0];
        let y0 = ground(start[0], start[1]);
        let total: f64 = road.points_m.windows(2).map(|w| ap::dist(w[0], w[1])).sum();
        let mut s = 0.0;
        let mut path = vec![[start[0], start[1], y0]];
        for w in road.points_m.windows(2) {
            s += ap::dist(w[0], w[1]);
            path.push([w[1][0], w[1][1], y0 + (end_y - y0) * s / total.max(1e-9)]);
        }
        let mut r = relief(format!("{}-{}-road", p.id, road.id));
        r.ramp = Some(RampDesc {
            path_m: path,
            half_width_m: road.width_m * 0.5 + 0.35,
            shoulder_m: 2.8,
            shoulder_left_m: None,
            shoulder_right_m: None,
            mode: RampMode::Both,
        });
        out.push(r);
    }
    Ok(out)
}

/// Grade of a road's resolved profile: steepest over any 6 m stretch (degrees).
pub fn road_grade_deg(road: &ap::Road) -> Option<f64> {
    let prof = road.profile_m.as_ref()?;
    let mut worst: f64 = 0.0;
    for i in 0..prof.len() {
        for j in i + 1..prof.len() {
            let ds = prof[j][0] - prof[i][0];
            if ds >= 6.0 {
                worst = worst.max(((prof[j][1] - prof[i][1]).abs() / ds).atan().to_degrees());
                break;
            }
        }
    }
    Some(worst)
}

/// Shift a ward wall polygon inward by `inset_built` along built edges and `0.0` along
/// `open_edges`, intersecting consecutive offset lines cleanly at each vertex.
fn inset_ward_polygon(w: &ap::WallRun, inset_built: f64) -> Vec<[f64; 2]> {
    let n = w.points_m.len();
    let edges = ap::edge_count(w);
    if n < 3 {
        return w.points_m.clone();
    }
    (0..n)
        .map(|v| {
            let e_prev = (v + edges - 1) % edges;
            let e_next = v % edges;
            let d_prev = if w.open_edges.contains(&e_prev) { 0.0 } else { inset_built };
            let d_next = if w.open_edges.contains(&e_next) { 0.0 } else { inset_built };
            let n1 = ap::inward(w, e_prev);
            let n2 = ap::inward(w, e_next);
            let q = w.points_m[v];
            let det = n1[0] * n2[1] - n1[1] * n2[0];
            let shift = if det.abs() > 0.15 {
                let sx = (d_prev * n2[1] - d_next * n1[1]) / det;
                let sz = (n1[0] * d_next - n2[0] * d_prev) / det;
                let max_s = inset_built * 2.2;
                let l = sx.hypot(sz);
                if l > max_s && l > 1e-9 { [sx * max_s / l, sz * max_s / l] } else { [sx, sz] }
            } else {
                let d_avg = 0.5 * (d_prev + d_next);
                let s = [n1[0] + n2[0], n1[1] + n2[1]];
                let l = s[0].hypot(s[1]).max(1e-9);
                [s[0] / l * d_avg, s[1] / l * d_avg]
            };
            [((q[0] + shift[0]) * 100.0).round() / 100.0, ((q[1] + shift[1]) * 100.0).round() / 100.0]
        })
        .collect()
}

/// Inputs for evaluating natural crag / retaining-wall site lints against a resolved world.
pub struct SiteLintInputs<'a> {
    pub ground: &'a dyn Fn(f64, f64) -> f64,
    pub relief: &'a [ReliefDesc],
    /// World regions dressed with cliff/rock outcrop assets (`[x0, z0, x1, z1]`).
    pub cliff_regions: Vec<[f64; 4]>,
    /// Explicit cliff rock outcrop props (`[x, z, radius_m]`).
    pub rock_points: Vec<[f64; 3]>,
}

fn seg_dist(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
    let l2 = dx * dx + dz * dz;
    let t = if l2 < 1e-12 { 0.0 } else { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dz) / l2).clamp(0.0, 1.0) };
    ap::dist(p, [a[0] + dx * t, a[1] + dz * t])
}

/// Longest straight run (joining consecutive edges turning < 8 deg) around a closed polygon.
fn longest_straight_run(poly: &[[f64; 2]]) -> f64 {
    let n = poly.len();
    if n < 2 {
        return 0.0;
    }
    let dirs: Vec<[f64; 2]> = (0..n)
        .map(|i| {
            let (a, b) = (poly[i], poly[(i + 1) % n]);
            let l = ap::dist(a, b).max(1e-9);
            [(b[0] - a[0]) / l, (b[1] - a[1]) / l]
        })
        .collect();
    let lens: Vec<f64> = (0..n).map(|i| ap::dist(poly[i], poly[(i + 1) % n])).collect();
    let mut best = 0.0f64;
    for start in 0..n {
        let mut run = lens[start];
        let base_d = dirs[start];
        for step in 1..n {
            let idx = (start + step) % n;
            let dot = (base_d[0] * dirs[idx][0] + base_d[1] * dirs[idx][1]).clamp(-1.0, 1.0);
            if dot.acos().to_degrees() < 8.0 {
                run += lens[idx];
            } else {
                break;
            }
        }
        best = best.max(run);
    }
    best
}

/// Site-conform & natural crag lints:
/// 1. `site_max_straight_terrace_edge`: no straight terrace edge longer than a built wall facet.
/// 2. `site_no_bevel_without_wall_or_rock`: no exposed bevelled earth step (18-42 deg, >2.5 m drop)
///    without a retaining wall, tower, road, ditch, or broken cliff rock.
/// 3. `site_summit_height_above_valley`: crag summit rock 50-70 m above valley floor in front.
pub fn lint_site(p: &ArchPlan, inputs: Option<&SiteLintInputs<'_>>, report: &mut LintReport) {
    // 1. Max straight terrace edge <= longest built wall facet of its ward.
    let mut bad_edge = Vec::new();
    let mut max_terrace_edge = 0.0f64;
    let mut max_facet_allowed = 0.0f64;
    let site_stamps = match inputs {
        Some(inp) => stamps(p, inp.ground, 5.0).unwrap_or_default(),
        None => stamps(p, &|_, _| 0.0, 5.0).unwrap_or_default(),
    };
    let mut plateaus_to_check: Vec<(String, &PlateauDesc, Option<&ap::WallRun>)> = Vec::new();
    for r in &site_stamps {
        if let Some(pl) = &r.plateau {
            let wd = p.wards.iter().find(|wd| r.id == format!("{}-{}-terrace", p.id, wd.id));
            let w = wd.and_then(|wd| ap::wall(p, &wd.wall));
            plateaus_to_check.push((r.id.clone(), pl, w));
        }
    }
    if let Some(inp) = inputs {
        for r in inp.relief {
            if let Some(pl) = &r.plateau {
                if plateaus_to_check.iter().any(|(id, _, _)| id == &r.id) {
                    continue;
                }
                let wd = p.wards.iter().find(|wd| r.id == format!("{}-{}-terrace", p.id, wd.id));
                let w = wd.and_then(|wd| ap::wall(p, &wd.wall));
                plateaus_to_check.push((r.id.clone(), pl, w));
            }
        }
    }
    let global_max_facet = p
        .walls
        .iter()
        .filter(|w| p.profiles.get(&w.profile).is_some_and(|pr| pr.construction == Construction::Masonry))
        .flat_map(|w| (0..ap::edge_count(w)).filter(|e| !w.open_edges.contains(e)).map(|e| ap::edge(w, e)))
        .map(|(a, b)| ap::dist(a, b))
        .fold(0.0f64, f64::max);
    for (id, pl, wall_opt) in plateaus_to_check {
        let ward_max_facet = wall_opt
            .map(|w| {
                (0..ap::edge_count(w))
                    .filter(|e| !w.open_edges.contains(e))
                    .map(|e| {
                        let (a, b) = ap::edge(w, e);
                        ap::dist(a, b)
                    })
                    .fold(0.0f64, f64::max)
            })
            .unwrap_or(global_max_facet);
        if ward_max_facet <= 0.1 {
            continue;
        }
        let run = longest_straight_run(&pl.polygon_m);
        max_terrace_edge = max_terrace_edge.max(run);
        max_facet_allowed = max_facet_allowed.max(ward_max_facet);
        if run > ward_max_facet + 0.5 {
            bad_edge.push(format!("terrace `{id}`: straight edge run {run:.1} m exceeds wall facet max {ward_max_facet:.1} m"));
        }
        // Also flag wide exposed bevel shoulders (> 2.5 m) on ward plateaus.
        if wall_opt.is_some() && pl.shoulder_m > 2.5 {
            bad_edge.push(format!("terrace `{id}`: shoulder {:.1} m > 2.5 m creates a visible bevel plate outside the wall", pl.shoulder_m));
        }
    }
    report.push(
        "site_max_straight_terrace_edge",
        bad_edge,
        format!("longest straight terrace edge {max_terrace_edge:.1} m <= wall facet max {max_facet_allowed:.1} m"),
    );

    let Some(inp) = inputs else {
        report.not_run("site_no_bevel_without_wall_or_rock", "no world ground given (--world)");
        report.not_run("site_summit_height_above_valley", "no world ground given (--world)");
        return;
    };

    // 2. No bevelled earth step without retaining wall or broken rock.
    let masonry_walls: Vec<&ap::WallRun> = p
        .walls
        .iter()
        .filter(|w| p.profiles.get(&w.profile).is_some_and(|pr| pr.construction == Construction::Masonry))
        .collect();
    if masonry_walls.is_empty() {
        report.not_run("site_no_bevel_without_wall_or_rock", "no masonry walls");
        report.not_run("site_summit_height_above_valley", "no masonry walls");
        return;
    }
    let mut bbox = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for w in &masonry_walls {
        for q in &w.points_m {
            bbox = [bbox[0].min(q[0]), bbox[1].min(q[1]), bbox[2].max(q[0]), bbox[3].max(q[1])];
        }
    }
    let tower_discs: Vec<([f64; 2], f64)> = p
        .towers
        .iter()
        .map(|t| (ap::tower_at(p, t), t.radius_m))
        .chain(p.gates.iter().flat_map(|g| arch_lint::gate_flankers(p, g).into_iter().map(|(_, c, r)| (c, r))))
        .collect();

    let is_protected = |q: [f64; 2], slope_deg: f64| -> bool {
        // Sheer rock cliff (>= 42 deg) reads as rock face, not a smooth earth bevel.
        if slope_deg >= 42.0 {
            return true;
        }
        // Retaining masonry wall body (+ outer batter margin).
        for w in &masonry_walls {
            let th = p.profiles.get(&w.profile).map_or(2.2, |pr| pr.thickness_m);
            for e in 0..ap::edge_count(w) {
                if w.open_edges.contains(&e) {
                    continue;
                }
                let (a, b) = ap::edge(w, e);
                if seg_dist(q, a, b) <= th + 1.5 {
                    return true;
                }
            }
        }
        // Towers & gatehouse flankers.
        if tower_discs.iter().any(|(c, r)| ap::dist(q, *c) <= *r + 1.5) {
            return true;
        }
        // Approach roads (graded switchback corridors).
        for road in &p.roads {
            let tol = road.width_m * 0.5 + 4.5;
            if road.points_m.windows(2).any(|s| seg_dist(q, s[0], s[1]) <= tol) {
                return true;
            }
        }
        // Rock-cut ditches.
        for d in &p.ditches {
            let tol = d.width_m * 0.5 + 3.0;
            if d.points_m.windows(2).any(|s| seg_dist(q, s[0], s[1]) <= tol) {
                return true;
            }
        }
        // Cliff-rock dressing regions or explicit cliff rock outcrops.
        if inp.cliff_regions.iter().any(|r| q[0] >= r[0] && q[0] <= r[2] && q[1] >= r[1] && q[1] <= r[3]) {
            return true;
        }
        if inp.rock_points.iter().any(|rp| ap::dist(q, [rp[0], rp[1]]) <= rp[2] + 1.5) {
            return true;
        }
        false
    };

    let mut samples: Vec<[f64; 2]> = Vec::new();
    let step = 3.0;
    let mut x = bbox[0] - 8.0;
    while x <= bbox[2] + 8.0 {
        let mut z = bbox[1] - 8.0;
        while z <= bbox[3] + 8.0 {
            samples.push([x, z]);
            z += step;
        }
        x += step;
    }
    // Also probe directly outside every built wall edge (2.5 m and 4.5 m outward) to catch bevel aprons.
    for w in &masonry_walls {
        for e in 0..ap::edge_count(w) {
            if w.open_edges.contains(&e) {
                continue;
            }
            let (a, b) = ap::edge(w, e);
            let n_in = ap::inward(w, e);
            let len = ap::dist(a, b);
            let k_max = (len / 4.0).ceil().max(1.0) as usize;
            for k in 0..=k_max {
                let t = k as f64 / k_max as f64;
                let base = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
                for out_d in [2.5, 4.5] {
                    samples.push([base[0] - n_in[0] * out_d, base[1] - n_in[1] * out_d]);
                }
            }
        }
    }

    let mut bad_bevel = Vec::new();
    let mut worst_bevel_slope = 0.0f64;
    let mut unprotected_count = 0usize;
    for q in samples {
        let eps = 1.5;
        let gx = ((inp.ground)(q[0] + eps, q[1]) - (inp.ground)(q[0] - eps, q[1])) / (2.0 * eps);
        let gz = ((inp.ground)(q[0], q[1] + eps) - (inp.ground)(q[0], q[1] - eps)) / (2.0 * eps);
        let grad = gx.hypot(gz);
        let slope_deg = grad.atan().to_degrees();
        if !(18.0..42.0).contains(&slope_deg) {
            continue;
        }
        let dir = [gx / grad.max(1e-9), gz / grad.max(1e-9)];
        let drop = ((inp.ground)(q[0] + dir[0] * 3.0, q[1] + dir[1] * 3.0) - (inp.ground)(q[0] - dir[0] * 3.0, q[1] - dir[1] * 3.0)).abs();
        if drop < 2.5 {
            continue;
        }
        if !is_protected(q, slope_deg) {
            unprotected_count += 1;
            worst_bevel_slope = worst_bevel_slope.max(slope_deg);
            if bad_bevel.len() < 8 {
                bad_bevel.push(format!("exposed bevel at [{:.1}, {:.1}]: slope {:.1} deg, 6m drop {:.1} m (no retaining wall or rock)", q[0], q[1], slope_deg, drop));
            }
        }
    }
    if unprotected_count > 8 {
        bad_bevel.push(format!("... and {} more exposed bevel sample(s) (worst {:.1} deg)", unprotected_count - 8, worst_bevel_slope));
    }
    report.push(
        "site_no_bevel_without_wall_or_rock",
        bad_bevel,
        "no exposed smooth bevel steps outside retaining walls or broken rock".into(),
    );

    // 3. Summit rock height above valley floor in front (50-70 m for multi-tier fortresses).
    if !p.rules.fortress || p.wards.len() < 2 {
        report.not_run("site_summit_height_above_valley", "not a multi-tier fortress plan");
        return;
    }
    let mut wards_sorted: Vec<&ap::Ward> = p.wards.iter().collect();
    wards_sorted.sort_by_key(|w| ward_depth(p, &w.id));
    let inner_ward = wards_sorted.last().unwrap();
    let outer_ward = wards_sorted.first().unwrap();
    let (Some(w_in), Some(w_out)) = (ap::wall(p, &inner_ward.wall), ap::wall(p, &outer_ward.wall)) else {
        report.not_run("site_summit_height_above_valley", "missing ward wall");
        return;
    };
    let mut summit_y = f64::MIN;
    let c_in = poly_centroid(&w_in.points_m);
    summit_y = summit_y.max((inp.ground)(c_in[0], c_in[1]));
    for q in &w_in.points_m {
        let mid = [0.5 * (q[0] + c_in[0]), 0.5 * (q[1] + c_in[1])];
        summit_y = summit_y.max((inp.ground)(mid[0], mid[1]));
    }
    if let Some(keep) = p.buildings.iter().find(|b| b.high_point) {
        summit_y = summit_y.max((inp.ground)(keep.at_m[0], keep.at_m[1]));
    }
    let front = downhill_dir(p);
    let side = [-front[1], front[0]];
    let c_out = poly_centroid(&w_out.points_m);
    let mut valley_hs = Vec::new();
    for dist_f in [35.0, 45.0, 55.0, 65.0, 75.0, 85.0] {
        for lat in [-25.0, -15.0, -5.0, 5.0, 15.0, 25.0] {
            let x = c_out[0] + front[0] * dist_f + side[0] * lat;
            let z = c_out[1] + front[1] * dist_f + side[1] * lat;
            valley_hs.push((inp.ground)(x, z).max(0.0));
        }
    }
    valley_hs.sort_by(f64::total_cmp);
    let valley_y = valley_hs[valley_hs.len() / 4];
    let prominence = summit_y - valley_y;
    let mut bad_sum = Vec::new();
    if prominence < SUMMIT_ABOVE_VALLEY_M.0 || prominence > SUMMIT_ABOVE_VALLEY_M.1 {
        bad_sum.push(format!(
            "crag summit {summit_y:.1} m sits {prominence:.1} m above valley floor {valley_y:.1} m (want {:.0}-{:.0} m)",
            SUMMIT_ABOVE_VALLEY_M.0, SUMMIT_ABOVE_VALLEY_M.1
        ));
    }
    report.push(
        "site_summit_height_above_valley",
        bad_sum,
        format!("summit {summit_y:.1} m is {prominence:.1} m above valley floor {valley_y:.1} m (target 50-70 m)"),
    );
}

/// The rock edge around `seed`: where the ground first falls below `level` along rays every
/// `step_deg` (refined by bisection to 5 cm), simplified with tolerance `tol_m`. Curtains follow
/// this polygon instead of being drawn as rings ("the wall follows the rock edge"). Rays that
/// never fall below the level stop at `max_r`.
pub fn contour_polygon(ground: &dyn Fn(f64, f64) -> f64, seed: [f64; 2], level: f64, max_r: f64, step_deg: f64, tol_m: f64) -> Vec<[f64; 2]> {
    let n = (360.0 / step_deg).round().max(8.0) as usize;
    let mut pts = Vec::with_capacity(n);
    for k in 0..n {
        let a = k as f64 / n as f64 * std::f64::consts::TAU;
        let d = [a.cos(), a.sin()];
        let at = |r: f64| ground(seed[0] + d[0] * r, seed[1] + d[1] * r);
        let (mut lo, mut hi) = (0.0, max_r);
        let mut r = 0.0;
        let mut found = false;
        while r < max_r {
            r += 0.5;
            if at(r) < level {
                lo = r - 0.5;
                hi = r;
                found = true;
                break;
            }
        }
        if found {
            while hi - lo > 0.05 {
                let m = (lo + hi) * 0.5;
                if at(m) < level { hi = m } else { lo = m }
            }
        }
        let r = if found { lo } else { max_r };
        pts.push([((seed[0] + d[0] * r) * 100.0).round() / 100.0, ((seed[1] + d[1] * r) * 100.0).round() / 100.0]);
    }
    simplify_ring(&pts, tol_m)
}

/// Douglas-Peucker on a closed ring (anchored at the two farthest-apart points).
pub fn simplify_ring(p: &[[f64; 2]], tol: f64) -> Vec<[f64; 2]> {
    fn rec(p: &[[f64; 2]], a: usize, b: usize, tol: f64, keep: &mut Vec<usize>) {
        let n = p.len();
        let (pa, pb) = (p[a % n], p[b % n]);
        let (dx, dz) = (pb[0] - pa[0], pb[1] - pa[1]);
        let l = (dx * dx + dz * dz).sqrt().max(1e-9);
        let mut best = (0.0, None);
        for i in a + 1..b {
            let q = p[i % n];
            let d = ((q[0] - pa[0]) * dz - (q[1] - pa[1]) * dx).abs() / l;
            if d > best.0 {
                best = (d, Some(i));
            }
        }
        if let (d, Some(i)) = best
            && d > tol
        {
            rec(p, a, i, tol, keep);
            keep.push(i % n);
            rec(p, i, b, tol, keep);
        }
    }
    let n = p.len();
    if n < 4 {
        return p.to_vec();
    }
    let far = (1..n).max_by(|&i, &j| ap::dist(p[0], p[i]).total_cmp(&ap::dist(p[0], p[j]))).unwrap_or(n / 2);
    let mut keep = vec![0];
    rec(p, 0, far, tol, &mut keep);
    keep.push(far);
    rec(p, far, n, tol, &mut keep);
    keep.sort_unstable();
    keep.dedup();
    keep.into_iter().map(|i| p[i]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arch_plan;

    #[test]
    fn site_lint_catches_bevel_plate_and_low_mound_and_passes_crag() {
        let v: serde_json::Value = serde_json::from_str(include_str!("../../../examples/arch/rivervale-castle.arch.json")).unwrap();
        let p = arch_plan::from_value(v).unwrap();
        // 1. Low mound with a wide 28-deg bevel ramp outside walls: must FAIL bevel & summit lints.
        let low_bevel = |x: f64, z: f64| -> f64 {
            let d = ((x - 50.0).hypot(z + 25.0) - 22.0).max(0.0);
            (22.0 - d * 0.55).max(4.0)
        };
        let mut bad_plate = relief("fake-wide-plate".into());
        bad_plate.plateau = Some(PlateauDesc {
            polygon_m: vec![[10.0, 20.0], [90.0, 20.0], [90.0, -70.0], [10.0, -70.0]],
            level_m: 22.0,
            shoulder_m: 6.0,
            mode: RampMode::Both,
            slope_m_per_m: [0.0, 0.0],
            roughness_m: 0.0,
            seed: 0,
        });
        let mut r = LintReport::new(&p.id);
        lint_site(&p, Some(&SiteLintInputs { ground: &low_bevel, relief: &[bad_plate], cliff_regions: vec![], rock_points: vec![] }), &mut r);
        let failed: Vec<&str> = r.checks.iter().filter(|c| c.status == "fail").map(|c| c.rule.as_str()).collect();
        assert!(failed.contains(&"site_max_straight_terrace_edge"), "{failed:?}");
        assert!(failed.contains(&"site_no_bevel_without_wall_or_rock"), "{failed:?}");
        assert!(failed.contains(&"site_summit_height_above_valley"), "{failed:?}");

        // 2. Real steep crag (summit 60 m above valley 2 m, steep cliff + cliff_regions): PASSES all three.
        let crag_g = |x: f64, z: f64| -> f64 {
            let d = ((x - 50.0).hypot(z + 32.0) - 28.0).max(0.0);
            (60.0 - d * 2.2).max(2.0)
        };
        let mut r_ok = LintReport::new(&p.id);
        lint_site(
            &p,
            Some(&SiteLintInputs {
                ground: &crag_g,
                relief: &[],
                cliff_regions: vec![[-10.0, -100.0, 110.0, 30.0]],
                rock_points: vec![],
            }),
            &mut r_ok,
        );
        let failed_ok: Vec<_> = r_ok.checks.iter().filter(|c| c.status == "fail").collect();
        assert!(failed_ok.is_empty(), "{failed_ok:#?}");
    }
}
