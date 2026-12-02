//! Path validity lint (contract §8): a path is checked against the same collision world the
//! character walks in, not against the navmesh that produced it. Every 0.2 m along each
//! walked segment the body capsule must stand clear of colliders, the floor under it must be
//! within the controller's slope limit, consecutive floor heights must differ by at most the
//! step height, and the path must end at the clicked point or report that it stops at the
//! nearest reachable one. Link segments (stairs, doors, jumps) are reported separately: their
//! traversal is the link's animation, not a walk.
use super::NavPath;
use crate::play::collision::CollisionWorld;
use crate::play::controller::{Controller, ControllerParams};
use glam::Vec3;
use serde::Serialize;

#[derive(Clone, Debug, Default, Serialize)]
pub struct PathLint {
    pub samples: usize,
    pub link_segments: usize,
    pub max_slope_deg: f32,
    pub max_step_m: f32,
    pub min_clearance_ok: bool,
    pub ends_at_target: bool,
    pub end_error_m: f32,
    pub violations: Vec<String>,
}
impl PathLint {
    pub fn ok(&self) -> bool {
        self.violations.is_empty()
    }
}

/// Lint `path` (smoothed or not) for a body with `params`. `target`: the clicked point.
pub fn lint_path(path: &NavPath, target: Vec3, cw: &CollisionWorld, params: &ControllerParams) -> PathLint {
    let ctl = Controller::new(params.clone());
    let shape = ctl.shape();
    let mut r = PathLint { min_clearance_ok: true, ..Default::default() };
    // Straight segments between corners cut over or under rolling ground; search a wide
    // window (the highest floor in it, so a deck above a yard is still the deck).
    let floor = |p: Vec3| cw.floor_below(p.x, p.z, p.y + 2.0, 5.0).map(|(y, _)| y);
    let mut prev: Option<(Vec3, f32)> = None;
    // Feet within this of a collider wall is fine: Rapier keeps 2 cm and the sample spacing
    // can put a point a few cm into the erosion margin at corners.
    for (i, w) in path.points.windows(2).enumerate() {
        if path.links.get(i).cloned().flatten().is_some() {
            r.link_segments += 1;
            prev = None;
            continue;
        }
        let (a, b) = (w[0], w[1]);
        let n = ((a.distance(b) / 0.2).ceil() as usize).max(1);
        for k in 0..=n {
            let p = a.lerp(b, k as f32 / n as f32);
            r.samples += 1;
            let Some(y) = floor(p) else {
                r.violations.push(format!("no floor under {:.2?}", p.to_array()));
                continue;
            };
            let feet = Vec3::new(p.x, y, p.z);
            // Shrink the probe capsule by 3 cm: touching a wall is not penetrating it.
            // The controller climbs steps up to `step_height_m` (autostep), so the body must be
            // clear above that height: the probe spans step height .. head.
            let lift = params.step_height_m + 0.04;
            let probe = rapier3d::prelude::Capsule::new_y((shape.half_height() - lift * 0.5).max(0.01), (shape.radius - 0.03).max(0.05));
            let hits = cw.overlaps(&probe, ctl.center(feet) + Vec3::Y * (lift * 0.5));
            if !hits.is_empty() {
                r.min_clearance_ok = false;
                r.violations.push(format!("body overlaps {} at {:.2?}", hits.iter().map(|h| format!("{} {}", h.0.name(), h.1)).collect::<Vec<_>>().join(", "), feet.to_array()));
            }
            // Local slope from the floor 0.25 m around.
            let d = 0.25;
            let fx = (floor(p + Vec3::X * d), floor(p - Vec3::X * d));
            let fz = (floor(p + Vec3::Z * d), floor(p - Vec3::Z * d));
            if let ((Some(x1), Some(x0)), (Some(z1), Some(z0))) = (fx, fz) {
                let gx = (x1 - x0) / (2.0 * d);
                let gz = (z1 - z0) / (2.0 * d);
                // A step edge inside the window is not a slope: only judge smooth ground.
                if (x1 - x0).abs() < params.step_height_m && (z1 - z0).abs() < params.step_height_m {
                    let s = (gx * gx + gz * gz).sqrt().atan().to_degrees();
                    r.max_slope_deg = r.max_slope_deg.max(s);
                    if s > params.slope_limit_deg + 3.0 {
                        r.violations.push(format!("slope {s:.1} deg > {} at {:.2?}", params.slope_limit_deg, feet.to_array()));
                    }
                }
            }
            if let Some((q, qy)) = prev {
                let step = (y - qy).abs();
                if q.distance(feet) < 0.5 {
                    r.max_step_m = r.max_step_m.max(step);
                    if step > params.step_height_m + 0.05 {
                        r.violations.push(format!("step {step:.2} m > {} at {:.2?}", params.step_height_m, feet.to_array()));
                    }
                }
            }
            prev = Some((feet, y));
        }
    }
    let end = path.end().unwrap_or(target);
    r.end_error_m = Vec3::new(end.x - target.x, 0.0, end.z - target.z).length();
    r.ends_at_target = path.reached && r.end_error_m < 0.4;
    if path.reached && r.end_error_m >= 0.4 {
        r.violations.push(format!("path claims to reach the target but ends {:.2} m away", r.end_error_m));
    }
    r
}
