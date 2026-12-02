//! The architecture kit's side of the navigation interface: `rge-arch-nav/0.1` (written by
//! BLENDER-ARCH, `agf_assets::arch_nav`). It names walkable surfaces (wall-walks, tower decks,
//! yards, roads) and the links between them (stairs, doors, gates as toggles). The navmesh is
//! still baked from collision; this document adds the links the geometry cannot express (a
//! door whose collision is closed, a gate that can be shut) and the "reachable from the road"
//! lint over the real navmesh. The struct mirrors the JSON so agf-core does not depend on
//! agf-assets.
use super::{NavLink, NavMesh};
use glam::Vec3;
use serde::{Deserialize, Serialize};

pub const ARCH_NAV_SCHEMA: &str = "rge-arch-nav/0.1";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Surface {
    pub id: String,
    /// `walk`, `deck`, `yard`, `road`.
    pub kind: String,
    pub element: String,
    pub polygon_m: Vec<[f64; 3]>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Link {
    pub id: String,
    /// `stair`, `door`, `gate`, `join`.
    pub kind: String,
    pub from: String,
    pub to: String,
    pub a_m: [f64; 3],
    pub b_m: [f64; 3],
    pub width_m: f64,
    pub toggle: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ArchNav {
    pub schema: String,
    pub plan: String,
    pub surfaces: Vec<Surface>,
    pub links: Vec<Link>,
}

impl ArchNav {
    pub fn from_json(bytes: &[u8]) -> anyhow::Result<Self> {
        let d: Self = serde_json::from_slice(bytes)?;
        anyhow::ensure!(d.schema == ARCH_NAV_SCHEMA, "nav hints schema `{}` (expected {ARCH_NAV_SCHEMA})", d.schema);
        Ok(d)
    }
    /// Links for the pathfinder. `join` links are continuous surfaces the navmesh already
    /// connects; they are skipped. Toggles start open.
    pub fn nav_links(&self) -> Vec<NavLink> {
        let v = |p: [f64; 3]| Vec3::new(p[0] as f32, p[1] as f32, p[2] as f32);
        self.links
            .iter()
            .filter(|l| l.kind != "join")
            .map(|l| NavLink { id: l.id.clone(), kind: l.kind.clone(), a: v(l.a_m), b: v(l.b_m), width_m: l.width_m as f32, toggle: l.toggle, open: true })
            .collect()
    }
}

/// A surface's representative point: its polygon centroid (x, z) at the mean corner height.
pub fn surface_point(s: &Surface) -> Option<Vec3> {
    if s.polygon_m.is_empty() {
        return None;
    }
    let n = s.polygon_m.len() as f64;
    let c = s.polygon_m.iter().fold([0.0; 3], |a, p| [a[0] + p[0] / n, a[1] + p[1] / n, a[2] + p[2] / n]);
    Some(Vec3::new(c[0] as f32, c[1] as f32, c[2] as f32))
}

/// Result of the navmesh reachability lint for one surface.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Reach {
    pub surface: String,
    pub kind: String,
    /// `reached`, `nearest:<m>` (only a point that far away is reachable), `off_mesh`, `unreachable`.
    pub status: String,
    pub path_m: Option<f32>,
}

/// "Reachable by navmesh from the road" (contract §10.8): from a point on each road, a navmesh
/// path to every walk, deck and yard, with every toggle open. Surfaces are tested at their
/// centroid, or the nearest navmesh point within 3 m of it. `ground` resolves yard and road
/// heights (the plan stores corner heights only).
pub fn reachable_from_road(nav: &NavMesh, doc: &ArchNav, ground: &dyn Fn(f32, f32) -> f32) -> (Vec<Reach>, bool) {
    let at = |s: &Surface| {
        surface_point(s).map(|p| match s.kind.as_str() {
            "yard" | "road" => Vec3::new(p.x, ground(p.x, p.z), p.z),
            _ => p,
        })
    };
    let roads: Vec<Vec3> = doc.surfaces.iter().filter(|s| s.kind == "road").filter_map(|s| at(s).and_then(|p| nav.sample(p, 3.0))).collect();
    let mut out = Vec::new();
    let mut ok = !roads.is_empty();
    for s in doc.surfaces.iter().filter(|s| s.kind != "road") {
        let Some(p) = at(s) else { continue };
        let Some(q) = nav.sample(p, 3.0) else {
            out.push(Reach { surface: s.id.clone(), kind: s.kind.clone(), status: "off_mesh".into(), path_m: None });
            ok = false;
            continue;
        };
        let best = roads.iter().filter_map(|r| nav.find_path(*r, q, 0.0).ok()).filter(|p| p.reached).map(|p| p.length_m).reduce(f32::min);
        match best {
            Some(l) => out.push(Reach { surface: s.id.clone(), kind: s.kind.clone(), status: "reached".into(), path_m: Some(l) }),
            None => {
                ok = false;
                out.push(Reach { surface: s.id.clone(), kind: s.kind.clone(), status: "unreachable".into(), path_m: None });
            }
        }
    }
    (out, ok)
}
