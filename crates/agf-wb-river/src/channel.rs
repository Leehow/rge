//! One spline supplies the terrain cross-section, wetness and vertex-sampled water flow field.
use crate::RiverDesc;
use agf_geom::Heightfield;
use glam::Vec2;

mod stones;
mod water;

pub use stones::RiverStonePlacement;
pub use water::{RiverSurfaceMesh, RiverSurfaceVertex};

#[derive(Clone, Debug)]
pub struct RiverChannel {
    desc: RiverDesc,
    spine: Vec<Vec2>,
    bounds: [Vec2; 2],
    tiles: Vec<([Vec2; 2], usize, usize)>,
}

fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl RiverChannel {
    pub fn new(desc: &RiverDesc) -> Self {
        let knots: Vec<_> = desc
            .centerline_m
            .iter()
            .copied()
            .map(Vec2::from_array)
            .collect();
        let mut spine = Vec::new();
        for (i, p) in knots.windows(2).enumerate() {
            let [b, c] = [p[0], p[1]];
            let a = i.checked_sub(1).map_or(2.0 * b - c, |j| knots[j]);
            let d = knots.get(i + 2).copied().unwrap_or(2.0 * c - b);
            let steps = ((c - b).length() * 0.75).ceil().clamp(4.0, 256.0) as u32;
            // Cubic Hermite with centripetal Catmull–Rom tangents. Knot intervals avoid
            // wild overshoots when an artist places very short and long spans side by side.
            let u = (b - a).length().sqrt();
            let v = (c - b).length().sqrt();
            let w = (d - c).length().sqrt();
            let m0 = ((b - a) / u - (c - a) / (u + v) + (c - b) / v) * v;
            let m1 = ((c - b) / v - (d - b) / (v + w) + (d - c) / w) * v;
            for j in 0..steps {
                let t = j as f32 / steps as f32;
                let t2 = t * t;
                let t3 = t2 * t;
                spine.push(
                    b + (c - b) * (3.0 * t2 - 2.0 * t3) + m0 * (t3 - 2.0 * t2 + t) + m1 * (t3 - t2),
                );
            }
        }
        spine.push(*knots.last().expect("validated river knots"));
        spine.dedup_by(|a, b| a.distance_squared(*b) < 1e-10);
        let pad = Vec2::splat(desc.half_width_m + desc.bank_width_m);
        let lo = spine.iter().copied().reduce(Vec2::min).unwrap() - pad;
        let hi = spine.iter().copied().reduce(Vec2::max).unwrap() + pad;
        // A block AABB avoids scanning every segment for every vertex/grass sample in the
        // corridor, while keeping the nearest-segment result independent of the block size.
        let tiles = (0..spine.len() - 1)
            .step_by(8)
            .map(|a| {
                let b = (a + 8).min(spine.len() - 1);
                let points = &spine[a..=b];
                let lo = points.iter().copied().reduce(Vec2::min).unwrap() - pad;
                let hi = points.iter().copied().reduce(Vec2::max).unwrap() + pad;
                ([lo, hi], a, b)
            })
            .collect();
        Self {
            desc: desc.clone(),
            spine,
            bounds: [lo, hi],
            tiles,
        }
    }

    fn distance(&self, p: Vec2) -> Option<f32> {
        if p.cmplt(self.bounds[0]).any() || p.cmpgt(self.bounds[1]).any() {
            return None;
        }
        let radius = self.desc.half_width_m + self.desc.bank_width_m;
        let mut best = radius * radius;
        for &([lo, hi], a, b) in &self.tiles {
            if p.cmplt(lo).any() || p.cmpgt(hi).any() {
                continue;
            }
            for ab in self.spine[a..=b].windows(2) {
                let a = ab[0];
                let d = ab[1] - a;
                let t = ((p - a).dot(d) / d.length_squared()).clamp(0.0, 1.0);
                best = best.min(p.distance_squared(a + d * t));
            }
        }
        (best < radius * radius).then(|| best.sqrt())
    }

    pub fn height(&self, x: f32, z: f32, base: f32) -> f32 {
        self.distance(Vec2::new(x, z))
            .map_or(base, |d| self.grade(d, base))
    }

    fn grade(&self, d: f32, base: f32) -> f32 {
        let w = self.desc.half_width_m;
        let bank = self.desc.bank_width_m;
        let y = self.desc.level_m;
        if d <= w {
            y - self.desc.depth_m * (1.0 - (d / w).powi(3))
        } else {
            // Keep a real dry lip before blending back into the original land. A reach may
            // cross depressions; only the graded shoulder can raise them.
            let grade = y + 0.45 * smooth(w, w + bank * 0.32, d);
            grade + (base - grade) * smooth(w + bank * 0.32, w + bank, d)
        }
    }

    pub fn wetness(&self, x: f32, z: f32) -> f32 {
        self.distance(Vec2::new(x, z))
            .map_or(0.0, |d| self.wet_at_distance(d))
    }

    fn wet_at_distance(&self, d: f32) -> f32 {
        let w = self.desc.half_width_m;
        // Cap shoreline wetness margin so wide terrain-grading shoulders do not paint
        // riverbed silt and pebbles metres up the dry bank.
        let wet_span = (self.desc.bank_width_m * 0.40).min(1.4);
        1.0 - smooth(w, w + wet_span, d)
    }

    pub fn water_at(&self, x: f32, z: f32) -> Option<f32> {
        let p = Vec2::new(x, z);
        // The depth profile rounds the ends; the surface uses matching rounded caps below.
        self.distance(p)
            .filter(|&d| d < self.desc.half_width_m)
            .map(|_| self.desc.level_m)
    }

    /// Dry shoulder only: (density, height), fading to the undisturbed meadow on both banks.
    pub fn bank_vegetation(&self, x: f32, z: f32) -> Option<(f32, f32)> {
        let settings = self.desc.bank_vegetation?;
        let d = self.distance(Vec2::new(x, z))? - self.desc.half_width_m;
        if !(0.0..settings.width_m).contains(&d) {
            return None;
        }
        let t = smooth(settings.width_m * 0.65, settings.width_m, d);
        let blend = |m| m + (1.0 - m) * t;
        Some((blend(settings.density_mul), blend(settings.height_mul)))
    }

    pub fn has_stones(&self) -> bool {
        self.desc.stones.is_some()
    }

    /// Axis-aligned boxes covering the wetted channel corridor so world-scale forests never spawn
    /// trees inside an authored spline river.
    pub fn forest_clear_rects(&self) -> Vec<[f32; 4]> {
        let pad = self.desc.half_width_m + (self.desc.bank_width_m * 0.65).min(3.5);
        let step = (self.desc.half_width_m * 0.65).clamp(3.0, 12.0);
        let mut rects = Vec::new();
        let mut carry = 0.0f32;
        for w in self.spine.windows(2) {
            let d = w[1] - w[0];
            let len = d.length();
            if len < 1e-4 {
                continue;
            }
            let dir = d / len;
            let mut t = carry;
            while t <= len {
                let p = w[0] + dir * t;
                rects.push([p.x - pad, p.y - pad, p.x + pad, p.y + pad]);
                t += step;
            }
            carry = t - len;
        }
        if let Some(last) = self.spine.last() {
            rects.push([last.x - pad, last.y - pad, last.x + pad, last.y + pad]);
        }
        rects
    }

    pub fn grade_field(&self, field: &mut Heightfield) -> Vec<u8> {
        let n = field.resolution as usize;
        let half = field.size_m * 0.5;
        let step = field.cell_m();
        let index = |p: f32| (((p + half) / step).clamp(0.0, (n - 1) as f32)) as usize;
        let mut wet = vec![0; n * n];
        for z in index(self.bounds[0].y)..=index(self.bounds[1].y) {
            for x in index(self.bounds[0].x)..=index(self.bounds[1].x) {
                let p = Vec2::new(x as f32, z as f32) * step - Vec2::splat(half);
                let i = z * n + x;
                if let Some(d) = self.distance(p) {
                    field.heights[i] = self.grade(d, field.heights[i]);
                    wet[i] = (self.wet_at_distance(d) * 255.0).round() as u8;
                }
            }
        }
        wet
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use stones::submerged_bar_density;
    use water::stone_wake;

    fn channel() -> RiverChannel {
        RiverChannel::new(&RiverDesc {
            centerline_m: vec![[-20.0, 0.0], [0.0, 0.0], [20.0, 6.0]],
            level_m: 6.0,
            half_width_m: 4.0,
            depth_m: 2.0,
            bank_width_m: 3.0,
            flow_mps: 1.5,
            flow_cues: false,
            bank_vegetation: None,
            stones: None,
            rapids: vec![[0.0, 0.0, 3.0]],
        })
    }

    #[test]
    fn gravel_bar_core_fills_the_submerged_shelf_not_the_shoreline() {
        for width in [4.0, 18.5] {
            for fraction in [0.55, 0.70, 0.85] {
                assert!(submerged_bar_density(width, width * fraction, 0.90) > 0.95);
            }
            assert_eq!(submerged_bar_density(width, width * 0.70, 0.50), 0.0);
            assert_eq!(submerged_bar_density(width, width * 0.25, 0.90), 0.0);
            assert_eq!(submerged_bar_density(width, width, 0.90), 0.0);
            assert_eq!(submerged_bar_density(width, width * 1.10, 0.90), 0.0);
        }
    }

    #[test]
    fn river_stones_are_opt_in_deterministic_and_populate_banks_and_bed() {
        let mut desc = channel().desc;
        assert!(RiverChannel::new(&desc).place_stones(|_, _| 5.0).is_empty());
        desc.stones = Some(crate::RiverStonesDesc {
            bank_spacing_m: 3.0,
            bank_height_m: [0.7, 1.5],
            pebble_density_per_100m2: 24.0,
            pebble_height_m: [0.15, 0.40],
            seed: 106,
        });
        let r = RiverChannel::new(&desc);
        let a = r.place_stones(|x, z| r.height(x, z, 8.0));
        let b = r.place_stones(|x, z| r.height(x, z, 8.0));
        assert_eq!(a, b);
        assert!(a.iter().any(|s| s.kind == 0), "expected bank ring boulders");
        assert!(
            a.iter().any(|s| s.kind == 1),
            "expected shallow bed/shore cobbles"
        );
        assert!(a.iter().all(|s| s.height_m > 0.0 && s.height_m <= 1.55));
        let center_pebbles = a
            .iter()
            .filter(|s| s.kind == 1 && s.pos[2].abs() < desc.half_width_m * 0.5)
            .count();
        let bank_pebbles = a
            .iter()
            .filter(|s| s.kind == 1 && s.pos[2].abs() >= desc.half_width_m * 0.5)
            .count();
        assert!(
            bank_pebbles > center_pebbles,
            "pebbles should be denser toward the banks ({bank_pebbles}) than channel center ({center_pebbles})"
        );
        let rects = r.forest_clear_rects();
        assert!(
            !rects.is_empty(),
            "river corridor should emit forest clear rects"
        );
        assert!(
            rects
                .iter()
                .any(|rc| 0.0 >= rc[0] && 0.0 <= rc[2] && 0.0 >= rc[1] && 0.0 <= rc[3]),
            "river midpoint should be covered by forest clear rects"
        );
    }

    #[test]
    fn river_pebbles_have_a_long_tail_clusters_burial_and_varied_tint() {
        let mut desc = channel().desc;
        desc.stones = Some(crate::RiverStonesDesc {
            bank_spacing_m: 3.0,
            bank_height_m: [0.7, 1.5],
            pebble_density_per_100m2: 24.0,
            pebble_height_m: [0.15, 0.40],
            seed: 106,
        });
        let r = RiverChannel::new(&desc);
        let a = r.place_stones(|x, z| r.height(x, z, 8.0));
        let pebbles: Vec<_> = a.iter().filter(|s| s.kind == 1).collect();
        let span_lo = 0.15 + (0.40 - 0.15) * 0.45;
        let span = 0.40 - span_lo;
        assert!(
            pebbles
                .iter()
                .all(|s| s.height_m + 1e-4 >= span_lo && s.sink_frac >= 0.45)
        );
        let small = pebbles
            .iter()
            .filter(|s| s.height_m < span_lo + 0.35 * span)
            .count();
        let large = pebbles
            .iter()
            .filter(|s| s.height_m > span_lo + 0.75 * span)
            .count();
        assert!(
            large >= 1,
            "expected a few large cobbles, got {large} of {}",
            pebbles.len()
        );
        assert!(
            small > large * 3,
            "long tail: small {small} should be more than 3× large {large}"
        );
        let (rmin, rmax) = a.iter().fold((f32::MAX, f32::MIN), |(lo, hi), s| {
            (lo.min(s.tint[0]), hi.max(s.tint[0]))
        });
        assert!(rmax - rmin > 0.25, "stone tint spread {rmin}..{rmax}");

        let mut inner = 0usize;
        let mut outer = 0usize;
        let mut counts = std::collections::BTreeMap::<(i32, i8), usize>::new();
        for s in &pebbles {
            let p = Vec2::new(s.pos[0], s.pos[2]);
            let Some((d, side, turn)) = r.lateral(p) else {
                continue;
            };
            if turn.abs() > 0.08 {
                if side * turn > 0.0 {
                    inner += 1;
                } else {
                    outer += 1;
                }
            }
            if d > desc.half_width_m * 0.35 && d < desc.half_width_m + desc.bank_width_m * 0.55 {
                let key = (
                    (s.pos[0] / 8.0).floor() as i32,
                    if side >= 0.0 { 1 } else { -1 },
                );
                *counts.entry(key).or_insert(0) += 1;
            }
        }
        assert!(
            inner > outer,
            "inner bend {inner} should outnumber the outer bank {outer}"
        );
        let mut covered = std::collections::BTreeSet::<(i32, i8)>::new();
        for x in -10..=10 {
            for z in -6..12 {
                let p = Vec2::new(x as f32 * 2.0, z as f32);
                if let Some((d, side, _)) = r.lateral(p)
                    && d > desc.half_width_m * 0.45
                    && d < desc.half_width_m + 0.8
                {
                    covered.insert(((p.x / 8.0).floor() as i32, if side >= 0.0 { 1 } else { -1 }));
                }
            }
        }
        let empty = covered
            .iter()
            .filter(|k| counts.get(k).copied().unwrap_or(0) == 0)
            .count();
        let crowded = covered
            .iter()
            .filter(|k| counts.get(k).copied().unwrap_or(0) >= 2)
            .count();
        assert!(
            empty > 0 && crowded > 0,
            "gravel bars and empty sand: empty {empty}, crowded {crowded}"
        );
    }

    #[test]
    fn river_bank_vegetation_is_opt_in_local_and_symmetric() {
        let mut desc = channel().desc;
        desc.centerline_m = vec![[-20.0, 0.0], [20.0, 0.0]];
        let mut r = RiverChannel::new(&desc);
        assert_eq!(r.bank_vegetation(-12.0, 4.5), None);
        assert!(
            serde_json::to_value(&r.desc)
                .unwrap()
                .get("bank_vegetation")
                .is_none()
        );
        r.desc.bank_vegetation = Some(crate::RiverBankVegetationDesc {
            width_m: 2.0,
            density_mul: 0.22,
            height_mul: 0.28,
        });
        // Straight start of this reach has its banks at z = ±4 m.
        assert_eq!(r.bank_vegetation(-12.0, 2.0), None);
        for z in [4.5, -4.5] {
            assert_eq!(r.bank_vegetation(-12.0, z), Some((0.22, 0.28)));
        }
        let (density, height) = r.bank_vegetation(-12.0, 5.8).unwrap();
        assert!(density > 0.22 && density < 1.0 && height > 0.28 && height < 1.0);
        assert_eq!(r.bank_vegetation(-12.0, 6.5), None);
    }

    #[test]
    fn flow_cues_default_off_and_do_not_change_ribbon_geometry() {
        let off = channel();
        let mut data = serde_json::to_value(&off.desc).unwrap();
        assert!(data.get("flow_cues").is_none());
        assert!(
            !serde_json::from_value::<RiverDesc>(data.clone())
                .unwrap()
                .flow_cues
        );
        data["flow_cues"] = true.into();
        let on = RiverChannel::new(&serde_json::from_value(data).unwrap());
        let ground = |x, z| off.height(x, z, 12.0);
        let RiverSurfaceMesh {
            vertices: a,
            indices: ia,
        } = off.surface_mesh(ground);
        let RiverSurfaceMesh {
            vertices: b,
            indices: ib,
        } = on.surface_mesh(ground);
        assert_eq!(ia, ib);
        assert_eq!(a.len(), b.len());
        assert!(b.iter().any(|p| p.directional_cues && p.rapid > 0.75));
        for (old, mut new) in a.into_iter().zip(b) {
            assert!(!old.directional_cues && (0.0..=1.0).contains(&old.rapid));
            assert!(new.directional_cues && (0.0..=1.0).contains(&new.rapid));
            new.directional_cues = old.directional_cues;
            new.rapid = old.rapid;
            assert_eq!(old, new);
        }
    }

    #[test]
    fn flow_cues_wake_has_two_downstream_arms_and_dies_out() {
        for radius in [1.0, 2.0, 4.0] {
            let x = 1.2 * radius;
            let y = (0.20 + 0.22 * 1.2) * radius;
            assert!(stone_wake(0.0, 0.0, radius) > 0.95);
            assert!(stone_wake(x, y, radius) > 0.95);
            assert_eq!(stone_wake(x, y, radius), stone_wake(x, -y, radius));
            assert_eq!(stone_wake(x, 0.0, radius), 0.0);
            assert_eq!(stone_wake(-x, y, radius), 0.0);
            assert!(stone_wake(2.2 * radius, 0.684 * radius, radius) > 0.5);
            assert_eq!(stone_wake(3.8 * radius, 1.036 * radius, radius), 0.0);
        }
    }

    #[test]
    fn wide_grading_bank_keeps_shore_gentle_and_wetness_and_stones_local() {
        let mut desc = channel().desc;
        desc.centerline_m = vec![[-30.0, 0.0], [30.0, 0.0]];
        desc.level_m = 17.8;
        desc.half_width_m = 18.5;
        desc.depth_m = 0.62;
        desc.bank_width_m = 14.0;
        desc.stones = Some(crate::RiverStonesDesc {
            bank_spacing_m: 2.6,
            bank_height_m: [0.72, 1.55],
            pebble_density_per_100m2: 52.0,
            pebble_height_m: [0.08, 0.44],
            seed: 106,
        });
        let r = RiverChannel::new(&desc);
        // Even over a deep valley depression, the wide grading shoulder keeps the
        // first 3 m outside the waterline a gentle dry lip with no 1 m cliff jumps.
        let base = -2.85;
        let h0 = r.height(0.0, 18.5, base);
        let h1 = r.height(0.0, 19.5, base);
        let h2 = r.height(0.0, 20.5, base);
        let h3 = r.height(0.0, 21.5, base);
        assert!(
            h1 > h0 && h2 > h1 && h3 > h2,
            "gentle rise: {h0} {h1} {h2} {h3}"
        );
        assert!(h3 - h0 < 0.46, "dry lip stays low ({h3} - {h0})");
        assert!(h1 - h0 < 0.25 && h2 - h1 < 0.25 && h3 - h2 < 0.25);
        // Wetness and river stone scatter stay near the waterline rather than spanning 14 m.
        assert!(r.wetness(0.0, 19.0) > 0.4);
        assert_eq!(r.wetness(0.0, 20.5), 0.0);
        let stones = r.place_stones(|x, z| r.height(x, z, base));
        assert!(!stones.is_empty());
        assert!(
            stones
                .iter()
                .all(|s| s.pos[2].abs() <= desc.half_width_m + 4.0),
            "stones must stay within the shoreline band"
        );
    }

    #[test]
    fn river_profile_has_bed_shallows_dry_lip_and_local_wet_band() {
        let r = channel();
        assert_eq!(r.height(-12.0, 0.0, 10.0).round(), 4.0);
        assert!(r.height(-12.0, 3.0, 10.0) > 4.0);
        assert!(r.height(-12.0, 5.1, 3.0) > 6.0);
        assert!(r.wetness(-20.0, 5.0) > 0.0);
        assert_eq!(r.wetness(-12.0, 10.0), 0.0);
        assert_eq!(r.height(-12.0, 10.0, 11.0), 11.0);
        assert_eq!(r.water_at(-12.0, 0.0), Some(6.0));
        assert_eq!(r.water_at(-12.0, 5.1), None);
    }

    #[test]
    fn river_ribbon_tracks_ground_flow_winding_and_local_rapids() {
        let r = channel();
        let RiverSurfaceMesh {
            vertices: v,
            indices: i,
        } = r.surface_mesh(|x, z| r.height(x, z, 12.0));
        assert!(v.iter().all(|p| p.pos[1] == 6.0 && p.flow[0] > 0.0));
        assert!(v.iter().any(|p| p.depth > 1.99 && p.rapid > 0.9));
        assert!(v.iter().any(|p| p.depth < 0.3 && p.rapid == 0.0));
        let min_shore = v.iter().map(|p| p.shore_dist).fold(f32::MAX, f32::min);
        let max_shore = v.iter().map(|p| p.shore_dist).fold(f32::MIN, f32::max);
        assert!(
            v.iter().all(|p| p.shore_dist >= -0.401),
            "wet band stays within 0.4 m ({min_shore})"
        );
        assert!(
            min_shore > -0.401 && min_shore <= -0.19,
            "waterline band is 0.2–0.4 m wide ({min_shore})"
        );
        assert!(max_shore > 3.5, "channel center stays wide ({max_shore})");
        assert!(i.iter().all(|&j| (j as usize) < v.len()));
        let p = |i: u32| glam::Vec3::from_array(v[i as usize].pos);
        let (triangles, trailing_indices) = i.as_chunks::<3>();
        assert!(trailing_indices.is_empty());
        assert!(
            triangles
                .iter()
                .all(|t| { (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0])).y >= -1e-5 })
        );
    }
}
