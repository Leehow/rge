//! Navigation data of an architecture plan (`rge-arch-nav/0.1`, interaction contract §10.8):
//! walkable surfaces, and the links that join them (stairs, doors, gates as toggles), in world
//! metres. The navmesh itself belongs to the navigation lane, which bakes it from the world's
//! collision; this document is the kit's side of that interface: which kit surfaces are meant to
//! be walked and where the connections are. Nothing here is castle-specific.
use crate::arch_kit::{tower_layout, wall_layout};
use crate::arch_lint::LintReport;
use crate::arch_plan::{self as ap, ArchPlan};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const NAV_SCHEMA: &str = "rge-arch-nav/0.1";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Surface {
    pub id: String,
    /// `walk` (wall-walk), `deck` (tower top or floor), `yard` (ward ground), `road`.
    pub kind: String,
    /// Plan element it belongs to.
    pub element: String,
    /// Closed polygon `[x, y, z]` (world m); yards and roads lie on the terrain (y is the
    /// resolved ground at each corner, the navmesh follows the real ground between them).
    pub polygon_m: Vec<[f64; 3]>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Link {
    pub id: String,
    /// `stair`, `door`, `gate`, `join` (continuous surfaces meeting at a vertex).
    pub kind: String,
    pub from: String,
    pub to: String,
    /// End points on each surface (world m).
    pub a_m: [f64; 3],
    pub b_m: [f64; 3],
    pub width_m: f64,
    /// Can be closed at runtime (doors, gates).
    pub toggle: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NavDoc {
    pub schema: String,
    pub plan: String,
    pub surfaces: Vec<Surface>,
    pub links: Vec<Link>,
}

fn r3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

fn p3(q: [f64; 2], y: f64) -> [f64; 3] {
    [r3(q[0]), r3(y), r3(q[1])]
}

fn offset(q: [f64; 2], n: [f64; 2], d: f64) -> [f64; 2] {
    [q[0] + n[0] * d, q[1] + n[1] * d]
}

/// Surfaces and links of a resolved plan.
pub fn nav(p: &ArchPlan) -> Result<NavDoc> {
    let mut surfaces = Vec::new();
    let mut links = Vec::new();
    let towers: BTreeMap<String, crate::arch_kit::TowerLayout> = tower_layout(p)?.into_iter().map(|t| (t.tower.clone(), t)).collect();
    // Wall-walks: the strip between the parapet's inner face and the wall's inner face.
    for l in wall_layout(p)?.into_iter().filter(|l| !l.palisade) {
        let w = ap::wall(p, &l.wall).unwrap();
        let pr = &p.profiles[&w.profile];
        let (a, b) = ap::edge(w, l.edge);
        let len = ap::dist(a, b);
        let d = [(b[0] - a[0]) / len, (b[1] - a[1]) / len];
        let n = ap::inward(w, l.edge);
        let (s0, s1) = (l.start.max(0.0), (l.start + l.modules.iter().sum::<u32>() as f64).min(len));
        let z0 = pr.parapet.as_ref().map_or(0.0, |x| x.thickness_m);
        let y = l.base_y + l.height as f64;
        let at = |s: f64| [a[0] + d[0] * s, a[1] + d[1] * s];
        let id = format!("{}#{}", w.id, l.edge);
        surfaces.push(Surface {
            id: id.clone(),
            kind: "walk".into(),
            element: id.clone(),
            polygon_m: vec![p3(offset(at(s0), n, z0), y), p3(offset(at(s1), n, z0), y), p3(offset(at(s1), n, pr.thickness_m), y), p3(offset(at(s0), n, pr.thickness_m), y)],
        });
        // Towers at the ends: a door from the walk into the tower at walk level.
        for (k, t) in l.ends.iter().enumerate() {
            let Some(t) = t.as_ref().filter(|t| !t.starts_with("gate:")) else { continue };
            let s = if k == 0 { s0 } else { s1 };
            let mid = offset(at(s), n, (z0 + pr.thickness_m) * 0.5);
            let door = p.openings.get("door").map_or(1.0, |o| o.width_m);
            links.push(Link {
                id: format!("{id}/door-{t}"),
                kind: "door".into(),
                from: id.clone(),
                to: format!("tower:{t}"),
                a_m: p3(mid, y),
                b_m: p3(towers.get(t).map_or(mid, |tl| tl.center), y),
                width_m: door,
                toggle: true,
            });
        }
        // Stairs from the yard up to the walk (`access`), on the ward side.
        for acc in w.access.iter().filter(|x| (x.floor() as usize).min(ap::edge_count(w) - 1) == l.edge) {
            let s = (acc - l.edge as f64) * len;
            let top = offset(at(s), n, pr.thickness_m);
            let run = (l.height as f64 - pr.footing_m).max(1.0) / 0.75; // ~37 deg flight
            let foot = offset(top, d, -run.min(len * 0.5));
            let foot = offset(foot, n, 1.2);
            let ward = p.wards.iter().find(|wd| wd.wall == w.id).map_or_else(|| format!("outside:{}", w.id), |wd| format!("yard:{}", wd.id));
            let g = w.edge_ground_min_m.as_ref().map_or(l.base_y + pr.footing_m, |g| g[l.edge]);
            links.push(Link { id: format!("{id}/stair@{acc}"), kind: "stair".into(), from: ward, to: id.clone(), a_m: p3(foot, g), b_m: p3(top, y), width_m: 1.2, toggle: false });
        }
    }
    // Consecutive walks meeting at an untowered vertex join directly (or by a stair).
    for w in p.walls.iter().filter(|w| p.profiles.get(&w.profile).is_none_or(|pr| pr.construction != crate::arch_plan::Construction::Palisade)) {
        let edges = ap::edge_count(w);
        for e in 0..edges {
            let nx = e + 1;
            if nx >= edges && !w.closed {
                continue;
            }
            let v = nx % w.points_m.len();
            if p.towers.iter().any(|t| t.wall.as_deref() == Some(w.id.as_str()) && t.at_vertex == Some(v)) {
                continue;
            }
            let kind = if w.stairs.contains(&v) { "stair" } else { "join" };
            let q = w.points_m[v];
            let y = w.walk_m.as_ref().map_or(0.0, |k| k[e]);
            links.push(Link { id: format!("{}@v{v}", w.id), kind: kind.into(), from: format!("{}#{e}", w.id), to: format!("{}#{}", w.id, nx % edges), a_m: p3(q, y), b_m: p3(q, y), width_m: 1.0, toggle: false });
        }
    }
    // Towers: a node with its doors; a ward door reaches the yard; crenellated tops are decks.
    for t in &p.towers {
        let Some(tl) = towers.get(&t.id) else { continue };
        if t.ward_door {
            let ward = t.wall.as_deref().and_then(|wid| p.wards.iter().find(|wd| wd.wall == wid)).map_or_else(|| "outside".to_owned(), |wd| format!("yard:{}", wd.id));
            let inward = [-tl.out[0], -tl.out[1]];
            let door = offset(tl.center, inward, t.radius_m);
            let g = t.ground_m.unwrap_or(tl.base_y);
            links.push(Link { id: format!("{}/ward-door", t.id), kind: "door".into(), from: format!("tower:{}", t.id), to: ward, a_m: p3(tl.center, g), b_m: p3(door, g), width_m: 1.1, toggle: true });
        }
    }
    // Yards and roads.
    for wd in &p.wards {
        if let Some(w) = ap::wall(p, &wd.wall) {
            let g = w.ground_m.clone().unwrap_or_else(|| vec![0.0; w.points_m.len()]);
            surfaces.push(Surface { id: format!("yard:{}", wd.id), kind: "yard".into(), element: wd.id.clone(), polygon_m: w.points_m.iter().zip(g).map(|(q, y)| p3(*q, wd.level_m.unwrap_or(y))).collect() });
        }
    }
    for r in &p.roads {
        surfaces.push(Surface { id: format!("road:{}", r.id), kind: "road".into(), element: r.id.clone(), polygon_m: r.points_m.iter().map(|q| p3(*q, 0.0)).collect() });
    }
    // Gates: a toggle from the road (outside) through the wall into the ward it opens.
    for g in &p.gates {
        let Some(w) = ap::wall(p, &g.wall) else { continue };
        let at = ap::along(w, g.at_edge);
        let e = (g.at_edge.floor() as usize).min(ap::edge_count(w) - 1);
        let n = ap::inward(w, e);
        let th = p.profiles[&w.profile].thickness_m;
        let ward = p.wards.iter().find(|wd| wd.wall == w.id).map_or_else(|| "outside".to_owned(), |wd| format!("yard:{}", wd.id));
        // From its road, else from the enclosing ward's yard (an inner gate), else outside.
        let enclosing = p.wards.iter().find(|wd| wd.wall == w.id).and_then(|wd| wd.inside.clone());
        let from = match (&g.road, enclosing) {
            (Some(r), _) => format!("road:{r}"),
            (None, Some(o)) => format!("yard:{o}"),
            _ => "outside".to_owned(),
        };
        let wdt = p.openings.get(&g.opening).map_or(3.0, |o| o.width_m);
        let y = w.ground_m.as_ref().map_or(0.0, |gm| gm[e]);
        links.push(Link { id: format!("{}/passage", g.id), kind: "gate".into(), from, to: ward, a_m: p3(offset(at, n, -1.0), y), b_m: p3(offset(at, n, th + 1.0), y), width_m: wdt, toggle: true });
    }
    // An inner ward opens from its enclosing ward through any gate on its wall; without one,
    // its towers' ward doors and stairs are the only way in (the graph shows it).
    Ok(NavDoc { schema: NAV_SCHEMA.into(), plan: p.id.clone(), surfaces, links })
}

/// Graph check: every walk, deck and yard is reachable from a road through links with every
/// toggle open. A real navmesh check (slopes, clearance) belongs to the navigation lane and is
/// reported `not_run` until it consumes this document.
pub fn lint_reachability(p: &ArchPlan, report: &mut LintReport) -> Result<()> {
    if p.roads.is_empty() {
        report.not_run("reachable_from_road", "plan has no road");
    } else {
        let doc = nav(p)?;
        let mut adj: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for s in &doc.surfaces {
            adj.entry(s.id.clone()).or_default();
        }
        for l in &doc.links {
            adj.entry(l.from.clone()).or_default().insert(l.to.clone());
            adj.entry(l.to.clone()).or_default().insert(l.from.clone());
        }
        // An inner ward's yard opens into its enclosing ward only through gates or towers: the
        // links above model that. Wards themselves are not linked implicitly.
        let mut seen: BTreeSet<String> = doc.surfaces.iter().filter(|s| s.kind == "road").map(|s| s.id.clone()).collect();
        let mut stack: Vec<String> = seen.iter().cloned().collect();
        while let Some(n) = stack.pop() {
            for m in adj.get(&n).cloned().unwrap_or_default() {
                if seen.insert(m.clone()) {
                    stack.push(m);
                }
            }
        }
        let bad: Vec<String> = doc.surfaces.iter().filter(|s| s.kind != "road" && !seen.contains(&s.id)).map(|s| format!("{} `{}` not reachable from a road", s.kind, s.id)).collect();
        // Roads must be walkable: grade and width.
        let mut bad = bad;
        for road in &p.roads {
            if road.width_m < 2.5 {
                bad.push(format!("road `{}` is {} m wide (min 2.5)", road.id, road.width_m));
            }
            match crate::arch_site::road_grade_deg(road) {
                Some(g) if g > road.max_grade_deg => bad.push(format!("road `{}` climbs {g:.1} deg over 6 m (max {}): add a ramp/switchback or run `agf arch site`", road.id, road.max_grade_deg)),
                _ => {}
            }
        }
        let n = doc.surfaces.iter().filter(|s| s.kind != "road").count();
        report.push("reachable_from_road", bad, format!("{n} surface(s) reachable from the road through {} link(s) (graph; toggles open)", doc.links.len()));
    }
    report.not_run("navmesh_reachable_from_road", "navmesh is the NAV lane's (claude/tactical-nav); it consumes rge-arch-nav/0.1");
    Ok(())
}
