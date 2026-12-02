//! Picking (contract §3, §10.4): one CPU ray path for the mouse and for test injection.
//! A screen point becomes a world ray through the same view/projection the renderer uses; the
//! ray is tested against actor collision proxies (upright capsules), interactable bounds and the
//! world's colliders. Faded or cut-away occluders are not pickable, and the ground pick returns
//! the first *walkable* surface along the ray (a wall-walk above the yard, an upper floor), not
//! the first surface hit.
use super::nav::NavMesh;
use crate::play::collision::CollisionWorld;
use glam::{Mat4, Vec2, Vec3};
use serde::Serialize;

/// The camera as the renderer sees it: eye, look target, vertical fov, viewport.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub eye: Vec3,
    pub target: Vec3,
    pub fov_y_rad: f32,
    pub viewport: Vec2,
    pub near: f32,
    pub far: f32,
}
impl View {
    pub fn view_proj(&self) -> Mat4 {
        let aspect = (self.viewport.x / self.viewport.y.max(1.0)).max(1e-3);
        let up = if (self.target - self.eye).normalize_or_zero().y.abs() > 0.999 { Vec3::Z } else { Vec3::Y };
        Mat4::perspective_rh(self.fov_y_rad, aspect, self.near.max(1e-3), self.far.max(self.near + 1.0)) * Mat4::look_at_rh(self.eye, self.target, up)
    }
    /// World ray through a pixel (origin at the eye, unit direction).
    pub fn ray(&self, px: Vec2) -> (Vec3, Vec3) {
        let ndc = Vec2::new(2.0 * px.x / self.viewport.x - 1.0, 1.0 - 2.0 * px.y / self.viewport.y);
        let inv = self.view_proj().inverse();
        let near = inv.project_point3(ndc.extend(0.0));
        let far = inv.project_point3(ndc.extend(1.0));
        (self.eye, (far - near).normalize_or_zero())
    }
    /// Pixel of a world point (None behind the camera).
    pub fn project(&self, p: Vec3) -> Option<Vec2> {
        let c = self.view_proj() * p.extend(1.0);
        if c.w <= 1e-6 {
            return None;
        }
        let n = c.truncate() / c.w;
        Some(Vec2::new((n.x + 1.0) * 0.5 * self.viewport.x, (1.0 - n.y) * 0.5 * self.viewport.y))
    }
}

/// A pickable actor: an upright capsule over its feet.
#[derive(Clone, Debug, PartialEq)]
pub struct ActorProxy {
    pub id: String,
    pub feet: Vec3,
    pub radius: f32,
    pub height: f32,
}

/// A pickable static interactable (gate, lever).
#[derive(Clone, Debug, PartialEq)]
pub struct ObjectProxy {
    pub id: String,
    pub lo: Vec3,
    pub hi: Vec3,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PickHit {
    Actor { id: String, point: [f32; 3], distance: f32 },
    Object { id: String, point: [f32; 3], distance: f32 },
    /// Walkable ground on the navmesh (`nav` is the snapped navmesh point).
    Ground { point: [f32; 3], nav: [f32; 3], distance: f32 },
    /// The ray hit something not walkable and no walkable surface behind it.
    Blocked { point: [f32; 3], label: String },
}
impl PickHit {
    pub fn target_id(&self) -> Option<&str> {
        match self {
            Self::Actor { id, .. } | Self::Object { id, .. } => Some(id),
            _ => None,
        }
    }
    pub fn ground(&self) -> Option<Vec3> {
        match self {
            Self::Ground { nav, .. } => Some(Vec3::from(*nav)),
            _ => None,
        }
    }
}

/// Ray / upright capsule (segment `base + up*r .. base + up*(h - r)`, radius r): nearest t.
pub fn ray_capsule(o: Vec3, d: Vec3, feet: Vec3, r: f32, h: f32) -> Option<f32> {
    let a = feet + Vec3::Y * r;
    let b = feet + Vec3::Y * (h - r).max(r);
    // Closest approach between the ray and the segment, then a sphere test there; plus the
    // infinite cylinder part, enough for picking.
    let ba = b - a;
    let oa = o - a;
    let baba = ba.dot(ba);
    let bard = ba.dot(d);
    let baoa = ba.dot(oa);
    let rdoa = d.dot(oa);
    let oaoa = oa.dot(oa);
    let aa = baba - bard * bard;
    let bb = baba * rdoa - baoa * bard;
    let cc = baba * oaoa - baoa * baoa - r * r * baba;
    let hh = bb * bb - aa * cc;
    if hh >= 0.0 && aa.abs() > 1e-9 {
        let t = (-bb - hh.sqrt()) / aa;
        let y = baoa + t * bard;
        if y > 0.0 && y < baba && t > 0.0 {
            return Some(t);
        }
    }
    // Caps.
    let mut best: Option<f32> = None;
    for c in [a, b] {
        let oc = o - c;
        let bq = d.dot(oc);
        let cq = oc.dot(oc) - r * r;
        let hq = bq * bq - cq;
        if hq >= 0.0 {
            let t = -bq - hq.sqrt();
            if t > 0.0 && best.is_none_or(|x| t < x) {
                best = Some(t);
            }
        }
    }
    best
}

/// Ray / AABB entry distance.
pub fn ray_box(o: Vec3, d: Vec3, lo: Vec3, hi: Vec3) -> Option<f32> {
    let (mut t0, mut t1) = (0.0f32, f32::INFINITY);
    for k in 0..3 {
        if d[k].abs() < 1e-9 {
            if o[k] < lo[k] || o[k] > hi[k] {
                return None;
            }
        } else {
            let (mut a, mut b) = ((lo[k] - o[k]) / d[k], (hi[k] - o[k]) / d[k]);
            if a > b {
                std::mem::swap(&mut a, &mut b);
            }
            t0 = t0.max(a);
            t1 = t1.min(b);
            if t0 > t1 {
                return None;
            }
        }
    }
    Some(t0)
}

/// What a pick ray may hit this tick.
pub struct PickScene<'a> {
    pub actors: &'a [ActorProxy],
    pub objects: &'a [ObjectProxy],
    pub collision: &'a CollisionWorld,
    pub nav: Option<&'a NavMesh>,
    /// Scene shapes currently faded or cut away: their colliders are transparent to picking.
    pub faded: &'a [usize],
    /// Walkable: floor normal y at least this (cos of the slope limit).
    pub walkable_normal_y: f32,
    pub max_distance: f32,
}

impl PickScene<'_> {
    /// Pick along a ray. Actors and objects in front of the first solid non-faded surface win;
    /// otherwise the first walkable surface that the navmesh covers.
    pub fn pick(&self, o: Vec3, d: Vec3) -> Option<PickHit> {
        let hits = self.collision.ray_hits(o, d, self.max_distance, 24);
        // First surface that blocks the view (faded geometry is see-through).
        let solid = hits.iter().find(|h| h.owner.is_none_or(|s| !self.faded.contains(&s)));
        let wall_t = solid.map_or(f32::INFINITY, |h| h.distance);
        let mut best: Option<(f32, PickHit)> = None;
        for a in self.actors {
            if let Some(t) = ray_capsule(o, d, a.feet, a.radius, a.height)
                && t <= wall_t + a.radius
                && best.as_ref().is_none_or(|b| t < b.0)
            {
                best = Some((t, PickHit::Actor { id: a.id.clone(), point: (o + d * t).to_array(), distance: t }));
            }
        }
        for ob in self.objects {
            if let Some(t) = ray_box(o, d, ob.lo, ob.hi)
                && t <= wall_t + 0.3
                && best.as_ref().is_none_or(|b| t < b.0)
            {
                best = Some((t, PickHit::Object { id: ob.id.clone(), point: (o + d * t).to_array(), distance: t }));
            }
        }
        if let Some((_, h)) = best {
            return Some(h);
        }
        // Ground: the first walkable, non-faded hit that lies on the navmesh.
        for h in &hits {
            if h.owner.is_some_and(|s| self.faded.contains(&s)) {
                continue;
            }
            // The navmesh already encodes walkability; the hit normal only widens the snap.
            // (A thin cast hitting a triangle edge reports a skewed normal.)
            let flat = h.normal.y >= self.walkable_normal_y;
            match self.nav {
                Some(nav) => {
                    let (r, dy) = if flat { (0.6, 0.6) } else { (0.3, 0.4) };
                    if let Some(n) = nav.sample(h.point, r)
                        && (n.y - h.point.y).abs() < dy
                    {
                        return Some(PickHit::Ground { point: h.point.to_array(), nav: n.to_array(), distance: h.distance });
                    }
                }
                None if flat => return Some(PickHit::Ground { point: h.point.to_array(), nav: h.point.to_array(), distance: h.distance }),
                None => {}
            }
        }
        solid.map(|h| PickHit::Blocked { point: h.point.to_array(), label: h.label.clone() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capsule_and_box_rays() {
        let t = ray_capsule(Vec3::new(0.0, 1.0, -5.0), Vec3::Z, Vec3::ZERO, 0.4, 1.8).unwrap();
        assert!((t - 4.6).abs() < 1e-4, "{t}");
        assert!(ray_capsule(Vec3::new(1.0, 1.0, -5.0), Vec3::Z, Vec3::ZERO, 0.4, 1.8).is_none());
        // Over the top: hits the upper cap.
        let t = ray_capsule(Vec3::new(0.0, 5.0, 0.0), -Vec3::Y, Vec3::ZERO, 0.4, 1.8).unwrap();
        assert!((t - 3.2).abs() < 1e-4, "{t}");
        let t = ray_box(Vec3::new(0.0, 0.5, -3.0), Vec3::Z, Vec3::new(-1.0, 0.0, -1.0), Vec3::ONE).unwrap();
        assert!((t - 2.0).abs() < 1e-5);
    }

    #[test]
    fn view_ray_round_trips_through_project() {
        let v = View { eye: Vec3::new(3.0, 12.0, -10.0), target: Vec3::new(0.0, 1.0, 0.0), fov_y_rad: 0.9, viewport: Vec2::new(1920.0, 1080.0), near: 0.1, far: 500.0 };
        for p in [Vec3::new(0.0, 1.0, 0.0), Vec3::new(4.0, 0.0, 6.0), Vec3::new(-5.0, 2.0, 3.0)] {
            let px = v.project(p).unwrap();
            let (o, d) = v.ray(px);
            let t = (p - o).dot(d);
            assert!((o + d * t).distance(p) < 1e-3, "{p} -> {px} -> {}", o + d * t);
        }
    }
}
