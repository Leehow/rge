//! Weather masks (`agf-weather-masks/0.1`, docs/04 §11.3w) for meshes built in the engine, and
//! the mask-density lint for any masked mesh (kit pieces, prepared assets, cliffs).
//!
//! [`bake`] writes the convention's RGBA into a separate UNORM8 stream with the same
//! rules the Blender jobs use: R = convex edge sharpness, G = concave sharpness, B = height
//! gradient over `height_ref_m` above the mesh's lowest point, A = rain-streak source (horizontal
//! arrises above a steep vertex, fading over `streak_length_m` downward). [`lint`] checks the
//! density rule: masks are interpolated per vertex, so a masked face needs vertices at most
//! about 0.5 m apart (edges up to `MAX_EDGE_M`), or its edge / streak channels cannot exist.
use agf_core::mesh::{Image, Mesh};
use anyhow::{Result, bail};
use glam::Vec3;
use sha2::{Digest, Sha256};
use std::collections::HashMap;

/// Longest triangle edge allowed on a masked part (a 0.5 m quad grid has 0.71 m diagonals).
pub const MAX_EDGE_M: f32 = 0.75;

/// Bump when mask generation or interpretation changes for identical inputs.
pub const BAKE_VERSION: u32 = 2;

pub(crate) fn pack(rgba: [f32; 4]) -> [u8; 4] {
    rgba.map(|x| if x.is_finite() { (x.clamp(0., 1.) * 255.).round() as u8 } else { 0 })
}

#[derive(Clone, Copy, Debug)]
pub struct BakeOptions {
    pub height_ref_m: f32,
    pub streak_length_m: f32,
    /// Horizontal reach of a streak source (half width), metres.
    pub streak_half_width_m: f32,
}

impl Default for BakeOptions {
    fn default() -> Self {
        Self {
            height_ref_m: 2.5,
            streak_length_m: 3.0,
            streak_half_width_m: 0.35,
        }
    }
}

fn world_of(mesh: &Mesh) -> impl Fn([f32; 3]) -> Vec3 + use<> {
    let lo = Vec3::from(mesh.bounds[0]);
    let ext = Vec3::from(mesh.bounds[1]) - lo;
    move |p| lo + Vec3::from(p) * ext
}

/// Hash only the mesh inputs read by the baker. Existing weights, textures and
/// material parameters are not inputs: the baker overwrites the mask channels.
fn bake_mesh_hash(mesh: &Mesh) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update([u8::from(mesh.rig.is_some())]);
    for value in mesh.bounds.iter().flatten() {
        hash.update(value.to_bits().to_le_bytes());
    }
    hash.update((mesh.parts.len() as u64).to_le_bytes());
    for part in &mesh.parts {
        hash.update((part.vertices.len() as u64).to_le_bytes());
        for vertex in &part.vertices {
            for value in vertex.position {
                hash.update(value.to_bits().to_le_bytes());
            }
        }
        hash.update((part.indices.len() as u64).to_le_bytes());
        for index in &part.indices {
            hash.update(index.to_le_bytes());
        }
    }
    hash.finalize().into()
}

fn bake_key(mesh_hash: [u8; 32], options: BakeOptions, version: u32) -> [u8; 32] {
    let BakeOptions {
        height_ref_m,
        streak_length_m,
        streak_half_width_m,
    } = options;
    let mut hash = Sha256::new();
    hash.update(b"agf/weather-mask-bake");
    hash.update(version.to_le_bytes());
    hash.update(mesh_hash);
    for value in [height_ref_m, streak_length_m, streak_half_width_m] {
        hash.update(value.to_bits().to_le_bytes());
    }
    hash.finalize().into()
}

/// Bake the masks into `mesh` (positions in the unit cube of `mesh.bounds`, the engine's mesh
/// convention), flag every part's material, and return the baked result's cache key.
pub fn bake(mesh: &mut Mesh, o: BakeOptions) -> Option<[u8; 32]> {
    let bake_id = bake_key(bake_mesh_hash(mesh), o, BAKE_VERSION);
    let to_w = world_of(mesh);
    let key = |p: Vec3| {
        (
            (p.x * 500.0).round() as i64,
            (p.y * 500.0).round() as i64,
            (p.z * 500.0).round() as i64,
        )
    };
    // Face normals and centroids meeting at each (welded) position, over all parts.
    let mut faces_at: HashMap<(i64, i64, i64), Vec<(Vec3, Vec3)>> = HashMap::new();
    for part in &mesh.parts {
        for t in part.indices.chunks_exact(3) {
            let p = [t[0], t[1], t[2]].map(|i| to_w(part.vertices[i as usize].position));
            let n = (p[1] - p[0]).cross(p[2] - p[0]);
            if n.length_squared() < 1e-12 {
                continue;
            }
            let (n, c) = (n.normalize(), (p[0] + p[1] + p[2]) / 3.0);
            for q in p {
                let e = faces_at.entry(key(q)).or_default();
                if !e.iter().any(|(m, _)| m.dot(n) > 0.9999) {
                    e.push((n, c));
                }
            }
        }
    }
    let ground = mesh.bounds[0][1];
    let top_y = mesh.bounds[1][1];
    // (edge, cavity, streak_source_kind): kind 2 = downward drip / recessed crenel sill, 1 = top crest, 0 = none.
    let mut edge_cav: HashMap<(i64, i64, i64), (f32, f32, u8)> = HashMap::new();
    let mut has_recessed_sources = false;
    for (k, fs) in &faces_at {
        let p = Vec3::new(k.0 as f32, k.1 as f32, k.2 as f32) / 500.0;
        let mut sharp = 0.0f32;
        for i in 0..fs.len() {
            for j in i + 1..fs.len() {
                sharp = sharp.max(1.0 - fs[i].0.dot(fs[j].0));
            }
        }
        let sharp = sharp.min(1.0);
        let avg = fs.iter().map(|f| f.0).sum::<Vec3>().normalize_or_zero();
        let mc = fs.iter().map(|f| f.1).sum::<Vec3>() / fs.len() as f32;
        let convex = (p - mc).dot(avg) > 0.0;
        // Drip / sill arris: a downward overhang (spouts, corbels, projecting band lip) or an
        // exposed upward sill meeting a steep face, not buried under a face rising directly above it.
        let horiz_down = fs.iter().any(|f| f.0.y < -0.5);
        let horiz_up = fs.iter().any(|f| f.0.y > 0.7);
        let steep = fs.iter().any(|f| f.0.y.abs() < 0.5);
        let has_face_above = fs.iter().any(|f| f.1.y > p.y + 0.02);
        let src_kind = if convex && steep && horiz_down {
            has_recessed_sources = true;
            2
        } else if convex && steep && horiz_up && !has_face_above {
            if p.y < top_y - 0.15 {
                has_recessed_sources = true;
                2
            } else {
                1
            }
        } else {
            0
        };
        edge_cav.insert(
            *k,
            if convex {
                (sharp, 0.0, src_kind)
            } else {
                (0.0, sharp, 0)
            },
        );
    }
    // Streak sources bucketed by horizontal cell: (position, strength).
    // When recessed crenel sills or downward drip spouts exist on the mesh, concentrate A-channel
    // runoff beneath them rather than painting a uniform curtain from top merlon caps.
    let cell = o.streak_half_width_m.max(0.05) * 2.0;
    let ck = |p: Vec3| ((p.x / cell).floor() as i64, (p.z / cell).floor() as i64);
    let mut sources: HashMap<(i64, i64), Vec<(Vec3, f32)>> = HashMap::new();
    for (k, v) in &edge_cav {
        if v.2 > 0 {
            let p = Vec3::new(k.0 as f32, k.1 as f32, k.2 as f32) / 500.0;
            let strength = if v.2 == 2 || !has_recessed_sources {
                1.0
            } else {
                0.18
            };
            sources.entry(ck(p)).or_default().push((p, strength));
        }
    }
    let len = o.streak_length_m.max(0.1);
    for part in &mut mesh.parts {
        let mut masks = Vec::with_capacity(part.vertices.len());
        for v in &part.vertices {
            let p = to_w(v.position);
            let (e, c, _) = edge_cav.get(&key(p)).copied().unwrap_or((0.0, 0.0, 0));
            let b = (1.0 - (p.y - ground) / o.height_ref_m.max(1e-3)).clamp(0.0, 1.0);
            let (cx, cz) = ck(p);
            let mut a = 0.0f32;
            for dx in -1..=1 {
                for dz in -1..=1 {
                    for &(s, strength) in sources.get(&(cx + dx, cz + dz)).into_iter().flatten() {
                        let dy = s.y - p.y;
                        let dh = ((s.x - p.x).powi(2) + (s.z - p.z).powi(2)).sqrt();
                        if dy > 0.02 && dy <= len && dh <= o.streak_half_width_m {
                            a = a.max(
                                strength
                                    * (1.0 - dy / len)
                                    * (1.0 - 0.5 * dh / o.streak_half_width_m),
                            );
                        }
                    }
                }
            }
            masks.push(pack([e, c, b, a]));
        }
        part.weather_masks = Some(masks);
        part.material.weather.masks = true;
        part.material.weather.masks_height_ref_m = o.height_ref_m;
    }
    Some(bake_id)
}

/// Mask-density lint result for one part.
#[derive(Clone, Debug, serde::Serialize)]
pub struct DensityLint {
    pub part: usize,
    pub max_edge_m: f32,
    /// Share of triangle edges longer than [`MAX_EDGE_M`].
    pub long_edge_share: f32,
    pub pass: bool,
}

/// Density rule for masked parts (docs/04 §11.3w): every triangle edge at most [`MAX_EDGE_M`].
/// Parts without masks are not checked.
pub fn lint(mesh: &Mesh) -> Vec<DensityLint> {
    let to_w = world_of(mesh);
    mesh.parts
        .iter()
        .enumerate()
        .filter(|(_, p)| p.material.weather.masks)
        .map(|(i, part)| {
            let (mut max, mut long, mut n) = (0.0f32, 0usize, 0usize);
            for t in part.indices.chunks_exact(3) {
                let p = [t[0], t[1], t[2]].map(|k| to_w(part.vertices[k as usize].position));
                for (a, b) in [(0, 1), (1, 2), (2, 0)] {
                    let l = (p[a] - p[b]).length();
                    max = max.max(l);
                    long += usize::from(l > MAX_EDGE_M);
                    n += 1;
                }
            }
            DensityLint {
                part: i,
                max_edge_m: max,
                long_edge_share: long as f32 / n.max(1) as f32,
                pass: long == 0,
            }
        })
        .collect()
}

/// Like [`lint`], failing with per-part diagnostics when any masked part exceeds [`MAX_EDGE_M`].
pub fn lint_strict(mesh: &Mesh) -> Result<Vec<DensityLint>> {
    let results = lint(mesh);
    let failed: Vec<String> = results
        .iter()
        .filter(|r| !r.pass)
        .map(|r| {
            format!(
                "part {}: max_edge_m={:.3} > {:.2} (long_edge_share={:.1}%)",
                r.part,
                r.max_edge_m,
                MAX_EDGE_M,
                r.long_edge_share * 100.0
            )
        })
        .collect();
    if !failed.is_empty() {
        bail!("WEATHER_MASK_DENSITY_LINT_FAILED: {}", failed.join("; "));
    }
    Ok(results)
}

/// Sample a packed RGBA `<id>_masks.png` at `TEXCOORD_0` into mask streams for parts
/// that do not already carry `COLOR_0` masks (docs/04 §11.3w: `COLOR_0` always takes priority when
/// both are present). Returns the number of parts populated.
pub fn sample_mask_image(mesh: &mut Mesh, mask_img: &Image, height_ref_m: f32) -> usize {
    if mask_img.width == 0 || mask_img.height == 0 {
        return 0;
    }
    let (w, h) = (mask_img.width as usize, mask_img.height as usize);
    let texel = |x: usize, y: usize| -> [f32; 4] {
        let i = (y.min(h - 1) * w + x.min(w - 1)) * 4;
        [0, 1, 2, 3].map(|c| mask_img.rgba.get(i + c).copied().unwrap_or(0) as f32 / 255.0)
    };
    let sample = |uv: [f32; 2]| -> [f32; 4] {
        let u = if uv[0].is_finite() {
            uv[0].rem_euclid(1.0)
        } else {
            0.0
        };
        let v = if uv[1].is_finite() {
            uv[1].rem_euclid(1.0)
        } else {
            0.0
        };
        let fx = u * w as f32 - 0.5;
        let fy = v * h as f32 - 0.5;
        let x0 = (fx.floor() as isize).rem_euclid(w as isize) as usize;
        let y0 = (fy.floor() as isize).rem_euclid(h as isize) as usize;
        let x1 = (x0 + 1) % w;
        let y1 = (y0 + 1) % h;
        let tx = fx - fx.floor();
        let ty = fy - fy.floor();
        let (c00, c10, c01, c11) = (texel(x0, y0), texel(x1, y0), texel(x0, y1), texel(x1, y1));
        [0, 1, 2, 3].map(|c| {
            let a = c00[c] + (c10[c] - c00[c]) * tx;
            let b = c01[c] + (c11[c] - c01[c]) * tx;
            (a + (b - a) * ty).clamp(0.0, 1.0)
        })
    };
    let mut applied = 0usize;
    for part in &mut mesh.parts {
        if part.weather_masks.is_some() {
            continue;
        }
        part.weather_masks = Some(part.vertices.iter().map(|v| pack(sample(v.uv))).collect());
        part.material.weather.masks = true;
        part.material.weather.masks_height_ref_m = height_ref_m.clamp(0.1, 20.0);
        applied += 1;
    }
    applied
}

#[cfg(test)]
mod tests {
    use super::*;
    use agf_core::mesh::{Material, Part, Vertex};

    /// An L-shaped profile extruded along x: a 2 m tall wall face (+z) with a 0.3 m ledge on top
    /// at 2 m, quads of `step` metres. Positions normalised like engine meshes.
    fn ledge_wall(step: f32) -> Mesh {
        let mut q: Vec<[Vec3; 4]> = Vec::new();
        let nx = (2.0 / step).round() as usize;
        let ny = (2.0 / step).round() as usize;
        for i in 0..nx {
            let (x0, x1) = (i as f32 * step, (i + 1) as f32 * step);
            for j in 0..ny {
                let (y0, y1) = (j as f32 * step, (j + 1) as f32 * step);
                q.push([
                    Vec3::new(x0, y0, 0.0),
                    Vec3::new(x1, y0, 0.0),
                    Vec3::new(x1, y1, 0.0),
                    Vec3::new(x0, y1, 0.0),
                ]);
            }
            // Ledge top (up-facing) from z = 0 back to z = -0.3 at y = 2.
            q.push([
                Vec3::new(x0, 2.0, 0.0),
                Vec3::new(x1, 2.0, 0.0),
                Vec3::new(x1, 2.0, -0.3),
                Vec3::new(x0, 2.0, -0.3),
            ]);
        }
        let (lo, hi) = (Vec3::new(0.0, 0.0, -0.3), Vec3::new(2.0, 2.0, 0.0));
        let mut vertices = Vec::new();
        let mut indices = Vec::new();
        for f in q {
            let b = vertices.len() as u32;
            let n = (f[1] - f[0]).cross(f[2] - f[0]).normalize();
            for p in f {
                vertices.push(Vertex {
                    position: ((p - lo) / (hi - lo)).to_array(),
                    normal: n.to_array(),
                    uv: [0.0; 2],
                    tangent: [1.0, 0.0, 0.0, 1.0],
                    uv1: [0.0; 2],
                    joints: [0; 4],
                    weights: [1.0, 0.0, 0.0, 0.0],
                });
            }
            indices.extend_from_slice(&[b, b + 1, b + 2, b, b + 2, b + 3]);
        }
        Mesh {
            rig: None,
            parts: vec![Part {
                weather_masks: None,
                vertices,
                indices,
                material: Material::default(),
            }],
            bounds: [lo.to_array(), hi.to_array()],
            ..Default::default()
        }
    }

    #[test]
    fn weather_mask_bake_key_tracks_each_input_and_bake_version() {
        let mut mesh = ledge_wall(0.25);
        let options = BakeOptions::default();
        let geometry = bake_mesh_hash(&mesh);
        let original = bake_key(geometry, options, BAKE_VERSION);
        assert_eq!(bake(&mut mesh, options), Some(original));
        let expected = mesh.parts[0].weather_masks.as_ref().unwrap();
        assert!(expected.iter().any(|rgba| rgba[0] > 229 && rgba[2] < 255));
        assert!(mesh.parts[0].vertices.iter().all(|v| v.weights == [1., 0., 0., 0.]));
        let mut rebuilt = ledge_wall(0.25);
        assert_eq!(bake(&mut rebuilt, options), Some(original));
        assert_eq!(rebuilt.parts[0].weather_masks.as_ref(), Some(expected));

        for changed in [
            BakeOptions { height_ref_m: 4.0, ..options },
            BakeOptions { streak_length_m: 1.0, ..options },
            BakeOptions { streak_half_width_m: 0.2, ..options },
        ] {
            assert_ne!(bake(&mut rebuilt, changed), Some(original));
        }
        assert_ne!(bake_key(geometry, options, BAKE_VERSION + 1), original);
        rebuilt.bounds[1][1] += 0.125;
        assert_ne!(bake_key(bake_mesh_hash(&rebuilt), options, BAKE_VERSION), original);
        rebuilt.bounds = mesh.bounds;
        rebuilt.parts[0].vertices[0].position[0] += 0.0625;
        assert_ne!(bake_key(bake_mesh_hash(&rebuilt), options, BAKE_VERSION), original);
        rebuilt.parts[0].vertices[0].position = mesh.parts[0].vertices[0].position;
        rebuilt.parts[0].indices.swap(0, 1);
        assert_ne!(bake_key(bake_mesh_hash(&rebuilt), options, BAKE_VERSION), original);
    }

    #[test]
    fn arris_gets_edge_wear_ground_gets_height_and_the_face_below_the_ledge_gets_streaks() {
        let mut m = ledge_wall(0.25);
        let _ = bake(
            &mut m,
            BakeOptions {
                streak_length_m: 1.0,
                ..Default::default()
            },
        );
        let to_w = world_of(&m);
        let at = |m: &Mesh, want: Vec3| {
            m.parts[0]
                .vertices
                .iter()
                .position(|v| (to_w(v.position) - want).length() < 1e-3)
                .map(|i| m.parts[0].weather_masks.as_ref().unwrap()[i].map(|v| f32::from(v) / 255.))
                .unwrap()
        };
        let arris = at(&m, Vec3::new(1.0, 2.0, 0.0));
        assert!(arris[0] > 0.9 && arris[1] == 0.0, "arris {arris:?}");
        let foot = at(&m, Vec3::new(1.0, 0.0, 0.0));
        assert!(
            (foot[2] - 1.0).abs() < 1e-4 && foot[3] == 0.0,
            "foot {foot:?}"
        );
        let below = at(&m, Vec3::new(1.0, 1.5, 0.0));
        assert!(
            (below[3] - 0.5).abs() < 0.05,
            "0.5 m below the ledge with a 1 m streak: {below:?}"
        );
        let mid = at(&m, Vec3::new(1.0, 1.0, 0.0));
        assert!(
            mid[0] == 0.0 && mid[3] == 0.0 && (mid[2] - 0.6).abs() <= 0.5 / 255. + 1e-6,
            "flat face {mid:?}"
        );
        assert!(m.parts[0].material.weather.masks);
        assert!(lint(&m).iter().all(|l| l.pass));
    }

    #[test]
    fn coarse_masked_faces_fail_the_density_lint_and_unmasked_parts_are_not_checked() {
        let mut m = ledge_wall(1.0);
        assert!(lint(&m).is_empty());
        let _ = bake(&mut m, BakeOptions::default());
        let l = lint(&m);
        assert!(!l[0].pass && l[0].max_edge_m > 1.4, "{l:?}");
    }

    #[test]
    fn lod_clustering_keeps_the_masks_of_a_real_vertex() {
        let mut m = ledge_wall(0.125);
        let _ = bake(&mut m, BakeOptions::default());
        let far = crate::lod::cluster(&m, 0.5);
        let all: Vec<_> = m.parts[0].vertices.iter()
            .zip(m.parts[0].weather_masks.as_ref().unwrap())
            .map(|(v, mask)| (v.position, *mask))
            .collect();
        assert!(far.parts[0].vertices.len() < all.len());
        let masks = far.parts[0].weather_masks.as_ref().unwrap();
        assert_eq!(masks.len(), far.parts[0].vertices.len());
        for (v, mask) in far.parts[0].vertices.iter().zip(masks) {
            assert!(all.contains(&(v.position, *mask)), "LOD detached a mask from its vertex");
        }
        assert!(far.parts[0].material.weather.masks);
    }

    #[test]
    fn lod_chain_keeps_masks_on_every_level() {
        let mut m = ledge_wall(0.125);
        let _ = bake(
            &mut m,
            BakeOptions {
                height_ref_m: 3.0,
                ..Default::default()
            },
        );
        let all: Vec<_> = m.parts[0].vertices.iter()
            .zip(m.parts[0].weather_masks.as_ref().unwrap())
            .map(|(v, mask)| (v.position, *mask))
            .collect();
        let lods = crate::lod::chain(m);
        assert!(
            lods.len() >= 2,
            "expected multiple LOD levels, got {}",
            lods.len()
        );
        for (li, lod) in lods.iter().enumerate() {
            assert!(
                lod.parts[0].material.weather.masks,
                "LOD {li} lost masks flag"
            );
            assert_eq!(lod.parts[0].material.weather.masks_height_ref_m, 3.0);
            let masks = lod.parts[0].weather_masks.as_ref().unwrap();
            assert_eq!(masks.len(), lod.parts[0].vertices.len());
            for (v, mask) in lod.parts[0].vertices.iter().zip(masks) {
                assert!(all.contains(&(v.position, *mask)), "LOD {li} detached a mask from its vertex");
            }
        }
    }

    #[test]
    fn sample_mask_image_respects_color0_priority_and_strict_lint_fails_coarse_meshes() {
        let img = Image {
            width: 1,
            height: 1,
            rgba: vec![204, 102, 51, 255],
        };
        let mut m = ledge_wall(0.5);
        let mut p_masked = Part {
            weather_masks: None,
            vertices: m.parts[0].vertices.clone(),
            indices: m.parts[0].indices.clone(),
            material: m.parts[0].material.clone(),
        };
        p_masked.material.weather.masks = true;
        p_masked.weather_masks = Some(vec![[26, 51, 77, 102]; p_masked.vertices.len()]);
        m.parts.push(p_masked);
        let applied = sample_mask_image(&mut m, &img, 3.0);
        assert_eq!(
            applied, 1,
            "only the unmasked part should sample the fallback image"
        );
        assert!(m.parts[0].material.weather.masks);
        assert_eq!(m.parts[0].material.weather.masks_height_ref_m, 3.0);
        assert_eq!(m.parts[0].weather_masks.as_ref().unwrap()[0], [204, 102, 51, 255]);
        // Existing COLOR_0 part stayed untouched.
        assert_eq!(m.parts[1].weather_masks.as_ref().unwrap()[0], [26, 51, 77, 102]);
        assert!(lint_strict(&m).is_ok());

        let mut coarse = ledge_wall(1.0);
        let _ = bake(&mut coarse, BakeOptions::default());
        let err = lint_strict(&coarse).unwrap_err().to_string();
        assert!(err.contains("WEATHER_MASK_DENSITY_LINT_FAILED"), "{err}");
    }

    #[test]
    fn crenel_gap_and_spout_concentrate_streak_source_over_merlon_top() {
        // Wall face (x=0..4, y=0..2, z=0), crenel gap sill at x=1.5..2.5, y=2.0, flanked by two
        // merlons (x=0..1.5 and x=2.5..4.0 rising to y=2.5).
        let mut q: Vec<[Vec3; 4]> = Vec::new();
        let step = 0.25f32;
        for i in 0..16 {
            let (x0, x1) = (i as f32 * step, (i + 1) as f32 * step);
            let h_steps = if x0 >= 1.5 && x1 <= 2.5 { 8 } else { 10 };
            for j in 0..h_steps {
                let (y0, y1) = (j as f32 * step, (j + 1) as f32 * step);
                q.push([
                    Vec3::new(x0, y0, 0.0),
                    Vec3::new(x1, y0, 0.0),
                    Vec3::new(x1, y1, 0.0),
                    Vec3::new(x0, y1, 0.0),
                ]);
            }
            let top = h_steps as f32 * step;
            q.push([
                Vec3::new(x0, top, 0.0),
                Vec3::new(x1, top, 0.0),
                Vec3::new(x1, top, -0.3),
                Vec3::new(x0, top, -0.3),
            ]);
        }
        let (lo, hi) = (Vec3::new(0.0, 0.0, -0.3), Vec3::new(4.0, 2.5, 0.0));
        let mut vertices = Vec::new();
        let mut indices = Vec::new();
        for f in q {
            let b = vertices.len() as u32;
            let n = (f[1] - f[0]).cross(f[2] - f[0]).normalize();
            for p in f {
                vertices.push(Vertex {
                    position: ((p - lo) / (hi - lo)).to_array(),
                    normal: n.to_array(),
                    uv: [0.0; 2],
                    tangent: [1.0, 0.0, 0.0, 1.0],
                    uv1: [0.0; 2],
                    joints: [0; 4],
                    weights: [1.0, 0.0, 0.0, 0.0],
                });
            }
            indices.extend_from_slice(&[b, b + 1, b + 2, b, b + 2, b + 3]);
        }
        let mut m = Mesh {
            rig: None,
            parts: vec![Part {
                weather_masks: None,
                vertices,
                indices,
                material: Material::default(),
            }],
            bounds: [lo.to_array(), hi.to_array()],
            ..Default::default()
        };
        let _ = bake(
            &mut m,
            BakeOptions {
                streak_length_m: 1.5,
                ..Default::default()
            },
        );
        let to_w = world_of(&m);
        let a_at = |x: f32, y: f32| {
            let part = &m.parts[0];
            let i = part.vertices.iter()
                .position(|v| (to_w(v.position) - Vec3::new(x, y, 0.0)).length() < 1e-3)
                .unwrap();
            f32::from(part.weather_masks.as_ref().unwrap()[i][3]) / 255.
        };
        let under_crenel = a_at(2.0, 1.5);
        let under_merlon = a_at(0.5, 1.5);
        assert!(
            under_crenel > 0.55 && under_crenel > under_merlon * 3.0,
            "crenel A={under_crenel} vs merlon A={under_merlon}"
        );
    }
}
