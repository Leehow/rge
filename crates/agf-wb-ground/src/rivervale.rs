//! Pure authored Rivervale valley ground math (moved from `agf-client::outdoor_world`, WBC slice 2).
use crate::relief::{ReliefDesc, apply_relief};
use agf_geom::Polyline;
use glam::Vec3;

pub const WORLD_HALF: f32 = 80.0;
pub const WATER_LEVEL: f32 = 0.0;

/// Deterministic fast 2D value noise + FBM for seamless terrain & biome generation.
#[inline]
fn hash2(ix: i32, iz: i32) -> f32 {
    let mut n = (ix.wrapping_mul(374_761_393))
        .wrapping_add(iz.wrapping_mul(668_265_263))
        .wrapping_add(1_442_695_041) as u32;
    n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
    ((n ^ (n >> 16)) & 0x00ff_ffff) as f32 / 16_777_215.0
}

fn value_noise(x: f32, z: f32) -> f32 {
    let ix = x.floor() as i32;
    let iz = z.floor() as i32;
    let fx = x - ix as f32;
    let fz = z - iz as f32;
    let ux = fx * fx * (3.0 - 2.0 * fx);
    let uz = fz * fz * (3.0 - 2.0 * fz);
    let a = hash2(ix, iz);
    let b = hash2(ix + 1, iz);
    let c = hash2(ix, iz + 1);
    let d = hash2(ix + 1, iz + 1);
    a + (b - a) * ux + (c - a) * uz + (a - b - c + d) * ux * uz
}

pub fn fbm(x: f32, z: f32, octaves: usize) -> f32 {
    let mut sum = 0.0;
    let mut amp = 0.5;
    let mut freq = 1.0;
    let mut norm = 0.0;
    for _ in 0..octaves {
        sum += amp * value_noise(x * freq, z * freq);
        norm += amp;
        freq *= 2.03;
        amp *= 0.5;
    }
    sum / norm
}

#[inline]
pub fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
pub fn dist_to_segment(px: f32, pz: f32, ax: f32, az: f32, bx: f32, bz: f32) -> f32 {
    let vx = bx - ax;
    let vz = bz - az;
    let wx = px - ax;
    let wz = pz - az;
    let len2 = vx * vx + vz * vz;
    if len2 <= 1e-6 {
        return ((px - ax).powi(2) + (pz - az).powi(2)).sqrt();
    }
    let t = ((wx * vx + wz * vz) / len2).clamp(0.0, 1.0);
    let cx = ax + vx * t;
    let cz = az + vz * t;
    ((px - cx).powi(2) + (pz - cz).powi(2)).sqrt()
}

/// Centerline X and half-width of the winding alpine river + foreground village lake.
pub fn river_channel(z: f32) -> (f32, f32) {
    // Sweeps in a dramatic S-bend: right-of-center near foreground lake, curves left-of-castle in midground,
    // then bends gracefully northeast into the mountain valley.
    let cx = 7.5 + 11.5 * (z * 0.044 + 0.25).sin() - 3.5 * (z * 0.021).cos();
    let base_half_w = 7.6 + 1.4 * (z * 0.06).sin();
    // Wide serene village lake bay in foreground (z in [12, 46])
    let lake_bell = (-((z - 27.0) / 14.5).powi(2)).exp();
    // Slight narrows around z = -8 where the medieval stone arch bridge spans the river
    let bridge_pinch = (-((z + 8.0) / 6.5).powi(2)).exp();
    let half_w = base_half_w + 9.2 * lake_bell - 2.3 * bridge_pinch;
    (cx, half_w.max(4.6))
}

/// Village lane segments `(a, b, half width)`.
fn lane_segments() -> [([f32; 2], [f32; 2], f32); 8] {
    let (bridge_cx, _) = river_channel(-8.0);
    // Main cobblestone lane: lakeside pier -> village square -> stone bridge -> cliff climb
    [
        ([-4.5, 22.0], [-14.0, 15.5], 2.1),
        ([-14.0, 15.5], [-16.5, 5.5], 2.4),
        ([-16.5, 5.5], [-10.0, -5.5], 2.1),
        ([-10.0, -5.5], [bridge_cx - 6.0, -8.0], 2.0),
        ([bridge_cx + 6.0, -8.0], [21.0, -11.0], 2.0),
        ([21.0, -11.0], [29.0, -17.0], 2.1),
        // West branch up to the windmill ridge
        ([-16.5, 5.5], [-29.0, -2.0], 1.7),
        ([-29.0, -2.0], [-36.0, -14.0], 1.7),
    ]
}

/// The village lanes as polylines (scatter road anchors).
pub fn village_lanes() -> Vec<Polyline> {
    lane_segments().iter().map(|&(a, b, half_width)| Polyline { points: vec![a, b], half_width }).collect()
}

/// Evaluate cobblestone village road mask in `[0, 1]`.
pub fn road_weight(x: f32, z: f32) -> f32 {
    let mut best = 0.0f32;
    for &(a, b, half_w) in &lane_segments() {
        let d = dist_to_segment(x, z, a[0], a[1], b[0], b[1]);
        let w = 1.0 - smoothstep(half_w * 0.65, half_w * 1.45, d);
        if w > best {
            best = w;
        }
    }
    // Village square cobblestone plaza centered at (-15.5, 11.0)
    let sq_d = ((x + 15.5).powi(2) + (z - 11.0).powi(2)).sqrt();
    let sq = 1.0 - smoothstep(3.8, 6.6, sq_d);
    best.max(sq)
}

/// Continuous deterministic terrain height `y` (meters, water at `y = 0.0`) at world `(x, z)`.
pub fn height_at(x: f32, z: f32) -> f32 {
    let (rcx, rhw) = river_channel(z);
    let rdist = (x - rcx).abs();

    // Base rolling meadow undulation
    let macro_hills = (fbm(x * 0.022 + 11.3, z * 0.022 - 4.7, 4) - 0.45) * 6.5;
    let fine_undul = (fbm(x * 0.075 + 2.1, z * 0.075 + 9.4, 3) - 0.5) * 1.2;
    let mut h = 2.1 + macro_hills + fine_undul;

    // 1. Gently flattened sunlit village meadow terrace on west bank: x in [-26, -5], z in [-2, 26]
    let village_d = (((x + 15.5) / 14.0).powi(2) + ((z - 12.0) / 15.5).powi(2)).sqrt();
    let village_mask = 1.0 - smoothstep(0.55, 1.35, village_d);
    let village_target = 1.65 + (1.0 - smoothstep(-10.0, 22.0, z)) * 0.95;
    h = h * (1.0 - village_mask * 0.78) + village_target * (village_mask * 0.78);

    // 2. Rolling Windmill Hillside Ridge on northwest behind the village (-32, -13)
    let mill_d = (((x + 31.0) / 20.0).powi(2) + ((z + 13.0) / 19.0).powi(2)).sqrt();
    let mill_hill = (1.0 - smoothstep(0.15, 1.15, mill_d)).powf(1.30) * 8.0;
    h += mill_hill;

    // 3. Dramatic Castle Cliff Promontory on east bank overlooking river bend (34, -18)
    let castle_d = (((x - 34.5) / 21.5).powi(2) + ((z + 18.0) / 19.5).powi(2)).sqrt();
    // Steep rocky cliff drop + wide solid flat bastion plateau on top so zero turrets ever overhang!
    let cliff_mask = 1.0 - smoothstep(0.58, 0.94, castle_d);
    let cliff_rough = (fbm(x * 0.16 + 31.0, z * 0.16 - 12.0, 3) - 0.5) * 2.4 * (cliff_mask * (1.0 - cliff_mask) * 4.0);
    let castle_plateau = 10.6;
    h = h * (1.0 - cliff_mask) + castle_plateau * cliff_mask + cliff_rough;

    // 4. Eastern forested bluffs framing the far side of the river (x > 26, z > 2)
    let east_bluff = smoothstep(22.0, 48.0, x) * smoothstep(-6.0, 26.0, z) * 6.8;
    h += east_bluff;

    // 5. Outer valley hills around perimeter so the valley feels nestled inside mountains
    let radial = (x * x + z * z).sqrt();
    let rim = smoothstep(46.0, 78.0, radial) * (8.5 + fbm(x * 0.045, z * 0.045, 3) * 9.5);
    // Keep southern camera sightline & river mouth open!
    let south_open = 1.0 - smoothstep(24.0, 62.0, z) * (1.0 - smoothstep(8.0, 32.0, (x - 4.0).abs()));
    h += rim * south_open;

    // 6. Carve the winding S-river & foreground village lake!
    // Gentle sandy cove slope on the west/village shore, steeper rocky bank below the castle cliff!
    let shore_blend = if x > rcx && z < 4.0 && z > -36.0 {
        // Steep rocky canyon wall beneath the castle cliff
        rhw + 4.0
    } else {
        // Gentle scenic meadow/beach shore
        rhw + 7.2
    };
    let bank_t = smoothstep(rhw * 0.58, shore_blend, rdist);
    let bed_depth = -2.4 - 0.7 * (1.0 - (rdist / rhw.max(1.0)).min(1.0));
    h = bed_depth * (1.0 - bank_t) + h * bank_t;

    // 7. Smooth bridge abutments at z = -8 so the stone bridge lands cleanly on both banks
    let (bcx, bhw) = river_channel(-8.0);
    for side in [-1.0f32, 1.0f32] {
        let ax = bcx + side * (bhw + 1.8);
        let ad = ((x - ax).powi(2) + (z + 8.0).powi(2)).sqrt();
        let am = 1.0 - smoothstep(1.8, 5.0, ad);
        h = h * (1.0 - am * 0.75) + 1.55 * (am * 0.75);
    }

    h
}

pub fn normal_at(x: f32, z: f32) -> [f32; 3] {
    let eps = 0.45;
    let hl = height_at(x - eps, z);
    let hr = height_at(x + eps, z);
    let hd = height_at(x, z - eps);
    let hu = height_at(x, z + eps);
    let n = Vec3::new(hl - hr, 2.0 * eps, hd - hu).normalize_or(Vec3::Y);
    n.to_array()
}

/// Lift from `relief` at `(x, z)` over a base ground height `base` (see [`ReliefDesc`]).
pub fn relief_at(relief: &[ReliefDesc], x: f32, z: f32, base: f32) -> f32 {
    (apply_relief(relief, x as f64, z as f64, base as f64) - base as f64) as f32
}

/// The authored ground with the world file's relief applied.
pub fn patch_height(relief: &[ReliefDesc], x: f32, z: f32) -> f32 {
    let h = height_at(x, z);
    h + relief_at(relief, x, z, h)
}
