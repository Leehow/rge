//! Fortification rules (`rules.fortress`): what makes a plan read as a castle rather than walls
//! placed around a site. Taken from surviving spur and hilltop castles (Château Gaillard,
//! Karlštejn, Haut-Kœnigsbourg; towers and gates after Pierrefonds and Coucy, Viollet-le-Duc's
//! Dictionnaire). They are data-driven checks over any plan that opts in; nothing names a site.
use crate::arch_lint::LintReport;
use crate::arch_plan::{self as ap, ArchPlan, Construction, RoofKind, TowerShape};

fn seg_dist(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
    let l2 = (dx * dx + dz * dz).max(1e-12);
    let t = (((p[0] - a[0]) * dx + (p[1] - a[1]) * dz) / l2).clamp(0.0, 1.0);
    ap::dist(p, [a[0] + dx * t, a[1] + dz * t])
}

/// Wards from the outermost inward (by the `inside` chain).
fn tiers(p: &ArchPlan) -> Vec<&ap::Ward> {
    let mut out: Vec<&ap::Ward> = p.wards.iter().filter(|w| w.inside.is_none()).collect();
    loop {
        let last = out.last().map(|w| w.id.clone());
        match p.wards.iter().find(|w| w.inside.as_deref() == last.as_deref() && last.is_some()) {
            Some(w) if !out.iter().any(|o| o.id == w.id) => out.push(w),
            _ => break,
        }
    }
    out
}

/// The main gate: the masonry gatehouse with a road (or first masonry gate with a road; an outer
/// barbican or palisade gate on the same road is not the main gate).
fn main_gate(p: &ArchPlan) -> Option<(&ap::Gate, [f64; 2])> {
    let masonry_road = |g: &&ap::Gate| {
        g.road.is_some()
            && ap::wall(p, &g.wall)
                .is_some_and(|w| p.profiles.get(&w.profile).is_some_and(|pr| pr.construction == Construction::Masonry))
    };
    p.gates
        .iter()
        .filter(masonry_road)
        .find(|g| g.kind == ap::GateKind::Gatehouse)
        .or_else(|| p.gates.iter().filter(masonry_road).next())
        .and_then(|g| ap::wall(p, &g.wall).map(|w| (g, ap::along(w, g.at_edge))))
}

pub fn lint(p: &ArchPlan, r: &mut LintReport) {
    if !p.rules.fortress {
        return;
    }
    let masonry = |w: &ap::WallRun| p.profiles.get(&w.profile).is_some_and(|pr| pr.construction == Construction::Masonry);

    // 1. Tiers step up toward the keep.
    let t = tiers(p);
    let mut bad = Vec::new();
    let min_step = if t.len() >= 3 { 6.0 } else { 3.0 };
    let mut prev: Option<(&str, f64)> = None;
    for w in &t {
        match (w.level_m, prev) {
            (Some(l), Some((pid, pl))) if l < pl + min_step => {
                bad.push(format!("ward `{}` at {l} m is not {min_step} m above `{pid}` ({pl} m)", w.id));
            }
            (Some(l), Some((pid, pl))) if t.len() >= 3 && l > pl + 16.0 => {
                bad.push(format!("ward `{}` at {l} m sits {:.1} m above `{pid}` ({pl} m; want 6-16 m per tier)", w.id, l - pl));
            }
            (None, _) => bad.push(format!("ward `{}` has no level_m (tiers must be planned)", w.id)),
            _ => {}
        }
        if let Some(l) = w.level_m {
            prev = Some((&w.id, l));
        }
    }
    let keep = p.buildings.iter().find(|b| b.high_point);
    match keep {
        None => bad.push("no keep (`high_point` building)".into()),
        Some(k) => {
            let top = t.iter().filter_map(|w| w.level_m).fold(f64::MIN, f64::max);
            if k.ground_m.is_some_and(|g| g + 0.5 < top) {
                bad.push(format!("keep `{}` stands below the highest ward level {top} m", k.id));
            }
            if t.last().is_some_and(|w| w.id != k.ward) {
                bad.push(format!("keep `{}` is not in the innermost ward", k.id));
            }
        }
    }
    r.push("tiers_step_up", bad, format!("{} tier(s) rising {}", t.len(), t.iter().filter_map(|w| w.level_m).map(|l| format!("{l}")).collect::<Vec<_>>().join(" < ")));

    // 2. The keep is far from the main gate.
    let mut bad = Vec::new();
    if let (Some((g, gp)), Some(k)) = (main_gate(p), keep) {
        let far = p.walls.iter().filter(|w| masonry(w)).flat_map(|w| w.points_m.iter()).map(|q| ap::dist(gp, *q)).fold(0.0, f64::max);
        let d = ap::dist(gp, k.at_m);
        if d < 0.7 * far {
            bad.push(format!("keep `{}` is {d:.0} m from gate `{}`; the farthest curtain point is {far:.0} m (want >= 70%)", k.id, g.id));
        }
    } else {
        bad.push("no main gate (a gate with a road) or no keep".into());
    }
    r.push("keep_far_from_gate", bad, "keep in the far part of the site from the main gate".into());

    // 3. Gates between wards are staggered: no straight line through.
    let mut bad = Vec::new();
    if let Some((g0, gp)) = main_gate(p) {
        let w0 = ap::wall(p, &g0.wall).unwrap();
        let e0 = (g0.at_edge.floor() as usize).min(ap::edge_count(w0) - 1);
        let n0 = ap::inward(w0, e0);
        for g in p.gates.iter().filter(|g| g.id != g0.id && g.kind != ap::GateKind::Postern) {
            let Some(w) = ap::wall(p, &g.wall).filter(|w| masonry(w)) else { continue };
            let q = ap::along(w, g.at_edge);
            let v = [q[0] - gp[0], q[1] - gp[1]];
            let along = v[0] * n0[0] + v[1] * n0[1];
            let lateral = (v[0] * -n0[1] + v[1] * n0[0]).abs();
            let ang = lateral.atan2(along.max(1e-9)).to_degrees();
            if lateral < 6.0 && ang < 25.0 {
                bad.push(format!("gate `{}` lies straight behind `{}` ({lateral:.1} m off the axis, {ang:.0} deg)", g.id, g0.id));
            }
        }
    }
    r.push("gates_staggered", bad, "inner gates off the line of the main gate".into());

    // 4. The approach climbs under the walls and through an outer gate.
    let mut bad = Vec::new();
    match p.gates.iter().find_map(|g| g.road.as_ref().and_then(|id| p.roads.iter().find(|r| &r.id == id))) {
        None => bad.push("no road to a gate".into()),
        Some(road) => {
            let walls: Vec<&ap::WallRun> = p.walls.iter().filter(|w| masonry(w)).collect();
            let (mut near, mut total) = (0.0, 0.0);
            for s in road.points_m.windows(2) {
                let len = ap::dist(s[0], s[1]);
                let n = (len / 2.0).ceil().max(1.0) as usize;
                for k in 0..n {
                    let t = (k as f64 + 0.5) / n as f64;
                    let q = [s[0][0] + (s[1][0] - s[0][0]) * t, s[0][1] + (s[1][1] - s[0][1]) * t];
                    let d = walls.iter().flat_map(|w| (0..ap::edge_count(w)).map(move |e| ap::edge(w, e))).map(|(a, b)| seg_dist(q, a, b)).fold(f64::MAX, f64::min);
                    if d <= 25.0 {
                        near += len / n as f64;
                    }
                    total += len / n as f64;
                }
            }
            if near < 0.4 * total {
                bad.push(format!("only {:.0}% of road `{}` runs within 25 m of the walls (want >= 40%: the approach climbs under them)", 100.0 * near / total.max(1e-9), road.id));
            }
            let mg_id = main_gate(p).map(|(g, _)| g.id.as_str());
            let outer_gate = p.walls.iter().filter(|w| !masonry(w)).flat_map(|w| [w.points_m[0], *w.points_m.last().unwrap()]).any(|q| road.points_m.windows(2).any(|s| seg_dist(q, s[0], s[1]) <= 4.0))
                || p.gates.iter().any(|g| g.kind == ap::GateKind::Gateway && ap::wall(p, &g.wall).is_some_and(|w| !masonry(w)))
                || p.gates.iter().any(|g| g.road.as_deref() == Some(road.id.as_str()) && Some(g.id.as_str()) != mg_id);
            if !outer_gate {
                bad.push(format!("road `{}` reaches the castle without passing an outer gate (barbican or palisade gate)", road.id));
            }
        }
    }
    r.push("approach_under_walls", bad, "road climbs under the walls and through an outer gate".into());

    // 5. Flanking towers project, rise above the curtain, and are larger at corners and the gate.
    let mut bad = Vec::new();
    let mut radii: Vec<f64> = p.towers.iter().map(|t| t.radius_m).collect();
    radii.sort_by(f64::total_cmp);
    let median = radii.get(radii.len() / 2).copied().unwrap_or(0.0);
    let gate = main_gate(p).map(|(_, q)| q);
    for t in p.towers.iter().filter(|t| t.wall.is_some()) {
        if t.projection_m < 1.0 && t.shape != TowerShape::Square {
            bad.push(format!("tower `{}` projects {:.1} m beyond the wall face (want >= 1 m: it must flank the wall)", t.id, t.projection_m));
        }
        if t.rise_m < 3.0 {
            bad.push(format!("tower `{}` rises {:.1} m over the walk (want >= 3 m)", t.id, t.rise_m));
        }
        let near_gate = gate.is_some_and(|g| ap::dist(g, ap::tower_at(p, t)) < 15.0);
        if near_gate && t.radius_m < median {
            bad.push(format!("tower `{}` by the main gate is smaller than the median tower", t.id));
        }
    }
    r.push("towers_flank", bad, format!("{} wall towers project and rise; median radius {median} m", p.towers.len()));

    // 6. Proportions from the sources.
    let mut bad = Vec::new();
    for (n, pr) in p.profiles.iter().filter(|(_, pr)| pr.construction == Construction::Masonry) {
        if p.walls.iter().any(|w| &w.profile == n) && (!(8.0..=12.0).contains(&pr.height_m) || !(2.0..=3.0).contains(&pr.thickness_m)) {
            bad.push(format!("curtain profile `{n}`: {} m high, {} m thick (want 8-12 / 2-3)", pr.height_m, pr.thickness_m));
        }
    }
    for t in &p.towers {
        let (Some(w), Some(g)) = (t.wall.as_deref().and_then(|id| ap::wall(p, id)), t.ground_m) else { continue };
        let walk = w.walk_m.as_ref().map_or(0.0, |k| k.iter().cloned().fold(f64::MIN, f64::max));
        let h = walk + t.rise_m - g;
        if !(13.0..=27.0).contains(&h) {
            bad.push(format!("tower `{}`: {h:.1} m from its foot to its top (want 15-25, +-2)", t.id));
        }
    }
    if let Some(k) = keep
        && !(25.0..=35.0).contains(&k.height_m)
    {
        bad.push(format!("keep `{}`: {} m (want 25-35)", k.id, k.height_m));
    }
    r.push("proportions", bad, "curtains 8-12 m x 2-3 m, towers 15-25 m, keep 25-35 m".into());

    // 6b. Curtain section (the sources: walk 1.5-2.5 m behind a parapet about 0.5 m thick,
    // merlons 1.8-2 m tall and 1.5-2 m wide, crenels 0.6-1.0 m).
    let mut bad = Vec::new();
    for (n, pr) in p.profiles.iter().filter(|(_, pr)| pr.construction == Construction::Masonry) {
        if !p.walls.iter().any(|w| &w.profile == n) {
            continue;
        }
        let Some(pa) = &pr.parapet else {
            bad.push(format!("curtain profile `{n}`: no parapet"));
            continue;
        };
        let co = pr.corbels_m.map_or(0.0, |c| c[2]);
        let section = if pr.inner_rail.is_some() {
            pr.thickness_m - (pa.thickness_m - co).max(0.0) - crate::arch_plan::INNER_RAIL_DEPTH_M
        } else {
            pr.thickness_m - (pa.thickness_m - co)
        };
        match pr.walk_width_m {
            None => bad.push(format!("curtain profile `{n}`: walk_width_m not stated (section gives {section:.2} m)")),
            Some(w) if !(1.5..=2.5).contains(&w) => bad.push(format!("curtain profile `{n}`: walk {w} m wide (want 1.5-2.5)")),
            Some(w) if (w - section).abs() > 0.1 => bad.push(format!("curtain profile `{n}`: walk_width_m {w} but the section leaves {section:.2} m behind the parapet and clear of any inner rail")),
            _ => {}
        }
        if !(0.4..=0.7).contains(&pa.thickness_m) {
            bad.push(format!("curtain profile `{n}`: parapet {} m thick (want ~0.5)", pa.thickness_m));
        }
        if !(1.7..=2.1).contains(&pa.height_m) || !(1.5..=2.0).contains(&pa.merlon_width_m) {
            bad.push(format!("curtain profile `{n}`: merlons {} m tall x {} m wide (want 1.8-2 x 1.5-2)", pa.height_m, pa.merlon_width_m));
        }
        if !(0.6..=1.0).contains(&pa.crenel_width_m) {
            bad.push(format!("curtain profile `{n}`: crenels {} m wide (want 0.6-1.0; narrower reads as a slot)", pa.crenel_width_m));
        }
    }
    r.push("curtain_section", bad, "walk 1.5-2.5 m stated and matching the section, parapet ~0.5 m, merlons 1.8-2 x 1.5-2 m, crenels 0.6-1.0 m".into());

    // 7. Buildings with real functions in their places.
    let mut bad = Vec::new();
    let outer: Vec<&str> = p.wards.iter().filter(|w| w.inside.is_none()).map(|w| w.id.as_str()).collect();
    let inner_walls: Vec<&str> = p.wards.iter().filter(|w| w.inside.is_some()).map(|w| w.wall.as_str()).collect();
    for role in ["hall", "chapel"] {
        match p.buildings.iter().find(|b| b.role == role) {
            None => bad.push(format!("no {role}")),
            Some(b) if !b.against.as_deref().is_some_and(|a| inner_walls.contains(&a)) => bad.push(format!("{role} `{}` is not against an inner curtain", b.id)),
            _ => {}
        }
    }
    for role in ["kitchen", "stable", "well"] {
        if !p.buildings.iter().any(|b| b.role == role && outer.contains(&b.ward.as_str())) {
            bad.push(format!("no {role} in the lower ward"));
        }
    }
    if !p.gates.iter().any(|g| g.kind == ap::GateKind::Postern) {
        bad.push("no postern".into());
    }
    r.push("functional_buildings", bad, "hall and chapel against the inner curtain; kitchen, stable, well in the lower ward; a postern".into());

    // 8. Roof form by building type.
    let mut bad = Vec::new();
    for t in &p.towers {
        let ok = match t.shape {
            TowerShape::Round | TowerShape::D => matches!(t.roof.kind, RoofKind::Cone | RoofKind::Hip | RoofKind::Crenellated | RoofKind::Hoarding),
            TowerShape::Square => matches!(t.roof.kind, RoofKind::Cone | RoofKind::Pyramid | RoofKind::Hip | RoofKind::Gable | RoofKind::Crenellated | RoofKind::Hoarding),
        };
        if !ok {
            bad.push(format!("tower `{}` ({:?}) with a {:?} roof", t.id, t.shape, t.roof.kind));
        }
    }
    for b in p.buildings.iter().filter(|b| matches!(b.role.as_str(), "hall" | "chapel" | "kitchen" | "stable")) {
        if !matches!(b.roof.kind, RoofKind::Gable | RoofKind::Hip) {
            bad.push(format!("{} `{}` should have a pitched roof, has {:?}", b.role, b.id, b.roof.kind));
        }
    }
    r.push("roof_by_type", bad, "cones on round towers, pyramids on square ones, pitched roofs on halls".into());

    // 9. The main gate is a gatehouse with a portcullis and a drawbridge.
    let mut bad = Vec::new();
    match main_gate(p) {
        Some((g, _)) => {
            if g.kind != ap::GateKind::Gatehouse {
                bad.push(format!("main gate `{}` is a {:?}, not a gatehouse", g.id, g.kind));
            }
            if !g.portcullis {
                bad.push(format!("main gate `{}` has no portcullis", g.id));
            }
            if g.drawbridge_pit_m.is_none() {
                bad.push(format!("main gate `{}` has no drawbridge pit", g.id));
            }
        }
        None => bad.push("no main gate".into()),
    }
    r.push("gatehouse_defences", bad, "twin-tower gatehouse with portcullis and drawbridge pit".into());

    // 10. Open edges lie on another wall (a ward abutting an inner curtain).
    let mut bad = Vec::new();
    for w in &p.walls {
        for &e in &w.open_edges {
            let (a, b) = ap::edge(w, e);
            let mid = [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
            let on = p.walls.iter().filter(|o| o.id != w.id).any(|o| (0..ap::edge_count(o)).any(|k| {
                let (c, d) = ap::edge(o, k);
                seg_dist(mid, c, d) < 1.5
            }));
            if !on {
                bad.push(format!("wall `{}` open edge {e} does not lie on another wall", w.id));
            }
        }
    }
    r.push("open_edges_on_walls", bad, "unbuilt edges are taken by another wall".into());

    // 11. Tower silhouette variety: no row of equal towers (varied heights, diameters, roofs).
    if p.towers.len() >= 4 {
        let mut bad = Vec::new();
        let radii: std::collections::BTreeSet<i64> = p.towers.iter().map(|t| (t.radius_m * 10.0).round() as i64).collect();
        let shapes: std::collections::BTreeSet<String> = p.towers.iter().map(|t| format!("{:?}", t.shape)).collect();
        let rises: std::collections::BTreeSet<i64> = p.towers.iter().map(|t| ((t.rise_m + t.roof.height_m) * 10.0).round() as i64).collect();
        let roofs: std::collections::BTreeSet<String> = p.towers.iter().map(|t| format!("{:?}", t.roof.kind)).collect();
        let drum_count = p.towers.iter().filter(|t| t.radius_m >= 3.5).count();
        let cren_count = p.towers.iter().filter(|t| t.roof.kind == RoofKind::Crenellated).count();
        let mut top_ys: Vec<f64> = p
            .towers
            .iter()
            .filter_map(|t| {
                let w = t.wall.as_deref().and_then(|id| ap::wall(p, id))?;
                let walk = w.walk_m.as_ref().map_or_else(
                    || p.wards.iter().find(|wd| wd.wall == w.id).and_then(|wd| wd.level_m).unwrap_or(0.0) + p.profiles.get(&w.profile).map_or(8.0, |pr| pr.height_m),
                    |k| k.iter().cloned().fold(f64::MIN, f64::max),
                );
                Some(walk + t.rise_m + if t.roof.kind == RoofKind::Crenellated { 0.0 } else { t.roof.height_m })
            })
            .collect();
        top_ys.sort_by(f64::total_cmp);
        let spread = if top_ys.len() >= 2 { top_ys[top_ys.len() - 1] - top_ys[0] } else { 0.0 };
        if radii.len() < 2 {
            bad.push("all towers share one radius (want varied diameters)".into());
        }
        if p.towers.len() >= 6 && shapes.len() < 2 {
            bad.push("all towers share one plan shape (want mix of round/drum, square, D-shaped)".into());
        }
        if p.towers.len() >= 6 && drum_count < 2 {
            bad.push(format!("only {drum_count} thick drum tower(s) with r >= 3.5 m (want >= 2 at main corners)"));
        }
        if p.towers.len() >= 6 && cren_count < 2 {
            bad.push(format!("only {cren_count} open crenellated tower(s) without roofs (want >= 2)"));
        }
        if rises.len() < 3 {
            bad.push(format!("only {} distinct tower height/roof profiles (want >= 3)", rises.len()));
        }
        if roofs.len() < 2 {
            bad.push("all towers share one roof kind (want varied roof forms: cones, hipped/gabled/pyramids, crenellated)".into());
        }
        if spread < 4.0 {
            bad.push(format!("tower apex spread is only {spread:.1} m (want >= 4 m across tiers)"));
        }
        r.push(
            "tower_variety",
            bad,
            format!("{} radii, {} shapes, {} drums, {} crenellated, {} height profiles, {} roof kinds, apex spread {:.1} m", radii.len(), shapes.len(), drum_count, cren_count, rises.len(), roofs.len(), spread),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan() -> ArchPlan {
        ap::from_bytes(include_bytes!("../../../examples/arch/rivervale-castle.arch.json"))
            .expect("fortress lint fixture")
    }

    fn check(plan: &ArchPlan, rule: &str) -> crate::arch_lint::Check {
        let mut report = LintReport::new(&plan.id);
        lint(plan, &mut report);
        report.checks.into_iter().find(|c| c.rule == rule).expect("fortress rule ran")
    }

    #[test]
    fn arch_fortress_roof_by_type_accepts_and_rejects_the_expected_pairs() {
        use RoofKind::{Cone, Crenellated, Gable, Hip, Hoarding, Pyramid};
        let mut p = plan();
        p.towers.truncate(1);
        for (shape, expected) in [
            (TowerShape::Round, [true, false, false, true, true, true]),
            (TowerShape::D, [true, false, false, true, true, true]),
            (TowerShape::Square, [true; 6]),
        ] {
            for (roof, allowed) in [Cone, Pyramid, Gable, Hip, Crenellated, Hoarding].into_iter().zip(expected) {
                p.towers[0].shape = shape;
                p.towers[0].roof.kind = roof;
                let result = check(&p, "roof_by_type");
                assert_eq!(result.status, if allowed { "pass" } else { "fail" }, "{shape:?} / {roof:?}: {result:?}");
                if !allowed {
                    assert!(result.items.iter().any(|item| item.contains(p.towers[0].id.as_str())), "{result:?}");
                }
            }
        }

        for role in ["hall", "chapel", "kitchen", "stable"] {
            let index = p.buildings.iter().position(|b| b.role == role).unwrap();
            let original = p.buildings[index].roof.kind;
            for roof in [Gable, Hip, Cone, Pyramid, Crenellated, Hoarding] {
                p.buildings[index].roof.kind = roof;
                let result = check(&p, "roof_by_type");
                assert_eq!(result.status, if matches!(roof, Gable | Hip) { "pass" } else { "fail" }, "{role} / {roof:?}: {result:?}");
            }
            p.buildings[index].roof.kind = original;
        }
    }

    #[test]
    fn arch_fortress_curtain_section_requires_width_clear_of_rail() {
        let mut p = plan();
        assert_eq!(check(&p, "curtain_section").status, "pass");

        let profile = p.profiles.get_mut("outer").unwrap();
        profile.inner_rail = Some(ap::InnerRail {
            height_m: 1.1,
            post_spacing_m: 1.8,
            material: "timber".into(),
        });
        let stale = check(&p, "curtain_section");
        assert_eq!(stale.status, "fail");
        assert!(stale.items.iter().any(|item| item.contains("outer") && item.contains("1.81")), "{stale:?}");

        p.profiles.get_mut("outer").unwrap().walk_width_m = Some(1.81);
        assert_eq!(check(&p, "curtain_section").status, "pass");

        p.profiles.get_mut("outer").unwrap().walk_width_m = Some(1.4);
        assert_eq!(check(&p, "curtain_section").status, "fail");
    }
}
