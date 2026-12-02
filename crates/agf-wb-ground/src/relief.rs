//! Relief stamps (elliptical lifts, crags, plateaus, ramps) and application order
//! (moved from `agf-assets::world`, WBC slice 2).
use crate::{
    crag::{CragDesc, crag_lift},
    noise::{gradient_noise, smoothstep_f64 as smooth},
};
use serde::{Deserialize, Serialize};

/// An elliptical lift: `lift_m * (1 - smoothstep(edge[0], edge[1], d)) * smoothstep(above_m[0],
/// above_m[1], h)` where `d` is the normalised elliptical distance from `center_m` and `h` the
/// patch ground before the lift. `above_m` keeps low ground (river banks, beds) where it is and
/// raises only what already stands above it, so the face between steepens.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReliefDesc {
    pub id: String,
    #[serde(default)]
    pub center_m: [f64; 2],
    #[serde(default = "d_relief_radii")]
    pub radii_m: [f64; 2],
    #[serde(default)]
    pub lift_m: f64,
    #[serde(default = "d_relief_edge")]
    pub edge: [f64; 2],
    #[serde(default = "d_relief_above")]
    pub above_m: [f64; 2],
    /// Crag stamp instead of the plain ellipse: `radii_m` are the core half-length (along the
    /// ridge) and half-width, `lift_m` its height (see [`crag_lift`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crag: Option<CragDesc>,
    /// Ramp (saddle, causeway, cutting) instead of a lift: the ground is pulled toward a
    /// profile along a polyline. Ramps act on the ground after every other relief (see
    /// [`apply_relief`]), so a ramp can tie a meadow to a crag's terrace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ramp: Option<RampDesc>,
    /// Plateau (a ward's terrace, a building platform): the ground inside a polygon is pulled to
    /// `level_m`, blending back over `shoulder_m` outside it. Plateaus act after lifts and
    /// crags and before ramps (a ramp then ties a road to the plateau). Emitted by
    /// `agf arch site` from an architecture plan ("site conform").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plateau: Option<PlateauDesc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlateauDesc {
    pub polygon_m: Vec<[f64; 2]>,
    pub level_m: f64,
    pub shoulder_m: f64,
    #[serde(default)]
    pub mode: RampMode,
    /// Optional gentle natural slope across the courtyard `[dy/dx, dy/dz]` (m/m), anchored at the
    /// polygon centroid, so wards follow contours instead of being dead-flat plates.
    #[serde(default, skip_serializing_if = "is_zero_vec2")]
    pub slope_m_per_m: [f64; 2],
    /// Optional subtle rocky ground undulation inside the courtyard (m).
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub roughness_m: f64,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub seed: u64,
}

fn is_zero_vec2(v: &[f64; 2]) -> bool {
    v[0] == 0.0 && v[1] == 0.0
}
fn is_zero_f64(v: &f64) -> bool {
    *v == 0.0
}
fn is_zero_u64(v: &u64) -> bool {
    *v == 0
}

impl PlateauDesc {
    fn centroid(&self) -> [f64; 2] {
        let n = self.polygon_m.len().max(1) as f64;
        let s = self.polygon_m.iter().fold([0.0, 0.0], |a, b| [a[0] + b[0], a[1] + b[1]]);
        [s[0] / n, s[1] / n]
    }

    fn inside(&self, x: f64, z: f64) -> bool {
        let p = &self.polygon_m;
        let mut c = false;
        let mut j = p.len() - 1;
        for i in 0..p.len() {
            if (p[i][1] > z) != (p[j][1] > z) && x < (p[j][0] - p[i][0]) * (z - p[i][1]) / (p[j][1] - p[i][1]) + p[i][0] {
                c = !c;
            }
            j = i;
        }
        c
    }

    fn edge_dist(&self, x: f64, z: f64) -> f64 {
        let p = &self.polygon_m;
        let mut best = f64::MAX;
        for i in 0..p.len() {
            let (a, b) = (p[i], p[(i + 1) % p.len()]);
            let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
            let t = (((x - a[0]) * dx + (z - a[1]) * dz) / (dx * dx + dz * dz).max(1e-12)).clamp(0.0, 1.0);
            best = best.min(((x - a[0] - dx * t).powi(2) + (z - a[1] - dz * t).powi(2)).sqrt());
        }
        best
    }

    pub fn lift_at(&self, x: f64, z: f64, base: f64) -> f64 {
        let w = if self.inside(x, z) { 1.0 } else { 1.0 - smooth(0.0, self.shoulder_m.max(1e-6), self.edge_dist(x, z)) };
        let mut target = self.level_m;
        if self.slope_m_per_m[0] != 0.0 || self.slope_m_per_m[1] != 0.0 {
            let c = self.centroid();
            target += (x - c[0]) * self.slope_m_per_m[0] + (z - c[1]) * self.slope_m_per_m[1];
        }
        if self.roughness_m > 0.0 {
            let n1 = gradient_noise(self.seed ^ 0x517E, x * 0.14, z * 0.14);
            let n2 = gradient_noise(self.seed ^ 0x91A7, x * 0.31, z * 0.31);
            target += self.roughness_m * (0.7 * n1 + 0.3 * n2);
        }
        let d = (target - base) * w;
        match self.mode {
            RampMode::Both => d,
            RampMode::Fill => d.max(0.0),
            RampMode::Cut => d.min(0.0),
        }
    }

    pub fn bounds(&self) -> [f64; 4] {
        let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
        for p in &self.polygon_m {
            b = [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])];
        }
        let s = self.shoulder_m;
        [b[0] - s, b[1] - s, b[2] + s, b[3] + s]
    }
}

/// A graded corridor: `path_m` points are `[x, z, y]` (y = the profile height there, linear in
/// between). Within `half_width_m` of the path the ground takes the profile; over the next
/// `shoulder_m` it blends back (smoothstep). `mode` limits the edit to filling (`fill`, raise
/// only), cutting (`cut`, lower only) or `both`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RampDesc {
    pub path_m: Vec<[f64; 3]>,
    pub half_width_m: f64,
    pub shoulder_m: f64,
    /// Shoulder on the left / right of the path direction (default `shoulder_m`): a short
    /// shoulder makes a steep drop on that side (a saddle with a cliff on one flank).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shoulder_left_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shoulder_right_m: Option<f64>,
    #[serde(default)]
    pub mode: RampMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RampMode {
    #[default]
    Both,
    Fill,
    Cut,
}

impl RampDesc {
    /// Distance from `(x, z)` to the path and the profile height at the closest point.
    pub fn nearest(&self, x: f64, z: f64) -> Option<(f64, f64)> {
        self.nearest_side(x, z).map(|(d, y, _)| (d, y))
    }

    /// [`Self::nearest`] plus whether the point lies left of the path direction.
    fn nearest_side(&self, x: f64, z: f64) -> Option<(f64, f64, bool)> {
        let mut best: Option<(f64, f64, bool)> = None;
        for w in self.path_m.windows(2) {
            let (a, b) = (w[0], w[1]);
            let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
            let len2 = (dx * dx + dz * dz).max(1e-12);
            let t = (((x - a[0]) * dx + (z - a[1]) * dz) / len2).clamp(0.0, 1.0);
            let (px, pz) = (a[0] + dx * t, a[1] + dz * t);
            let d = ((x - px).powi(2) + (z - pz).powi(2)).sqrt();
            if best.is_none_or(|(bd, _, _)| d < bd) {
                // Left of the direction (dx, dz) with +Y up is (dz, -dx).
                let left = (x - px) * dz - (z - pz) * dx > 0.0;
                best = Some((d, a[2] + (b[2] - a[2]) * t, left));
            }
        }
        best
    }

    /// World XZ bounds the ramp can touch.
    pub fn bounds(&self) -> [f64; 4] {
        let r = self.half_width_m + self.shoulder_m.max(self.shoulder_left_m.unwrap_or(0.0)).max(self.shoulder_right_m.unwrap_or(0.0));
        let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
        for p in &self.path_m {
            b = [b[0].min(p[0] - r), b[1].min(p[1] - r), b[2].max(p[0] + r), b[3].max(p[1] + r)];
        }
        b
    }

    fn lift_at(&self, x: f64, z: f64, ground: f64) -> f64 {
        let Some((d, y, left)) = self.nearest_side(x, z) else { return 0.0 };
        let sh = if left { self.shoulder_left_m } else { self.shoulder_right_m }.unwrap_or(self.shoulder_m);
        let w = 1.0 - smooth(self.half_width_m, self.half_width_m + sh.max(1e-6), d);
        let dy = match self.mode {
            RampMode::Both => y - ground,
            RampMode::Fill => (y - ground).max(0.0),
            RampMode::Cut => (y - ground).min(0.0),
        };
        dy * w
    }
}

/// Ground after `relief` at `(x, z)` over `base`: lifts and crags add (each against `base`),
/// then ramps pull the result toward their profiles in list order.
pub fn apply_relief(relief: &[ReliefDesc], x: f64, z: f64, base: f64) -> f64 {
    let mut h = base + relief.iter().filter(|r| r.phase() == 0).map(|r| r.lift_at(x, z, base)).sum::<f64>();
    for phase in [1, 2] {
        for r in relief.iter().filter(|r| r.phase() == phase) {
            h += r.lift_at(x, z, h);
        }
    }
    h
}

impl ReliefDesc {
    /// Application order: lifts and crags (0, summed on the natural ground), then plateaus (1),
    /// then ramps (2), each acting on the ground the earlier ones made.
    pub fn phase(&self) -> u8 {
        if self.ramp.is_some() {
            2
        } else if self.plateau.is_some() {
            1
        } else {
            0
        }
    }

    /// XZ bounds `[x0, z0, x1, z1]` outside which the relief does nothing.
    pub fn bounds(&self) -> [f64; 4] {
        if let Some(r) = &self.ramp {
            return r.bounds();
        }
        if let Some(p) = &self.plateau {
            return p.bounds();
        }
        let reach = self.radii_m[0].max(self.radii_m[1]) * 1.2 + self.crag.as_ref().map_or(0.0, |c| c.slope_band_m.max(c.cliff_band_m) * 1.5);
        [self.center_m[0] - reach, self.center_m[1] - reach, self.center_m[0] + reach, self.center_m[1] + reach]
    }

    /// Lift at `(x, z)` over the ground `base` before the lift (for a ramp: the ground the
    /// ramp acts on, i.e. after the other relief).
    pub fn lift_at(&self, x: f64, z: f64, base: f64) -> f64 {
        if let Some(r) = &self.ramp {
            return r.lift_at(x, z, base) * smooth(self.above_m[0], self.above_m[1], base);
        }
        if let Some(p) = &self.plateau {
            return p.lift_at(x, z, base);
        }
        let above = smooth(self.above_m[0], self.above_m[1], base);
        match &self.crag {
            Some(c) => crag_lift(c, self.center_m, self.radii_m, self.lift_m, x, z) * above,
            None => {
                let dx = (x - self.center_m[0]) / self.radii_m[0];
                let dz = (z - self.center_m[1]) / self.radii_m[1];
                let d = (dx * dx + dz * dz).sqrt();
                self.lift_m * (1.0 - smooth(self.edge[0], self.edge[1], d)) * above
            }
        }
    }
}

fn d_relief_radii() -> [f64; 2] {
    [1.0, 1.0]
}
fn d_relief_edge() -> [f64; 2] {
    [0.5, 1.0]
}
fn d_relief_above() -> [f64; 2] {
    [-1.0e9, -1.0e9 + 1.0]
}

#[cfg(test)]
mod ramp_tests {
    use super::*;

    #[test]
    fn ramp_grades_the_corridor_and_keeps_the_far_ground() {
        let r: ReliefDesc = serde_json::from_value(serde_json::json!({
            "id": "s", "ramp": {"path_m": [[0, 0, 10], [0, -100, 20]], "half_width_m": 5, "shoulder_m": 20, "shoulder_left_m": 4}
        }))
        .unwrap();
        let lift = [r.clone()];
        // On the path: the profile (linear between the points).
        assert!((apply_relief(&lift, 0.0, -50.0, 3.0) - 15.0).abs() < 1e-9);
        assert!((apply_relief(&lift, 4.0, 0.0, 0.0) - 10.0).abs() < 1e-9);
        // Path runs toward -z: left is -x... (dz, -dx) = (-100, 0) -> left is -x side.
        // Short left shoulder: gone 9.5 m out on the left, still lifting on the right.
        assert!((apply_relief(&lift, -9.5, -50.0, 3.0) - 3.0).abs() < 1e-9);
        assert!(apply_relief(&lift, 9.5, -50.0, 3.0) > 10.0);
        // Far away: untouched.
        assert_eq!(apply_relief(&lift, 60.0, -50.0, 3.0), 3.0);
        let b = r.bounds();
        assert!(b[0] <= -25.0 && b[2] >= 25.0 && b[1] <= -125.0 && b[3] >= 25.0);
    }
}
