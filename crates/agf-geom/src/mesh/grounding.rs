//! Pure footprint sampling and grounding checks for placed meshes.
#![forbid(unsafe_code)]

use super::Mesh;
use std::sync::Arc;

/// Model-space (x, z) samples of where a model meets the ground: the vertices of its base band,
/// thinned to at most 96, plus their centroid. The band starts at the lowest 4 % of the height
/// (a tree's trunk, a tower's base ring) and grows (8, 12, 18, 25 %) until its extent covers at
/// least a third of the bounding rectangle's area, so a building whose very lowest vertices are
/// a small cluster is still measured over its real base; a trunk under a wide canopy stays a
/// trunk because the canopy starts higher. Falls back to a 5x5 grid over the bounding rectangle
/// when the band has fewer than 4 vertices.
pub fn base_footprint(mesh: &Mesh) -> Vec<[f32; 2]> {
    let [lo, hi] = mesh.bounds;
    let area = ((hi[0] - lo[0]) * (hi[2] - lo[2])).max(1e-6);
    let mut pts: Vec<[f32; 2]> = Vec::new();
    // Vertex positions are unit-box normalised (the renderer maps them through the shape's
    // bounds, `blender_export::shape_world`): y in 0..1 is the height fraction, x/z map to lo..hi.
    for frac in [0.04f32, 0.08, 0.12, 0.18, 0.25] {
        pts = mesh
            .parts
            .iter()
            .flat_map(|p| p.vertices.iter())
            .filter(|v| v.position[1] <= frac)
            .map(|v| {
                [
                    lo[0] + v.position[0] * (hi[0] - lo[0]),
                    lo[2] + v.position[2] * (hi[2] - lo[2]),
                ]
            })
            .collect();
        if pts.len() >= 4 {
            let (mut x0, mut x1, mut z0, mut z1) = (
                f32::INFINITY,
                f32::NEG_INFINITY,
                f32::INFINITY,
                f32::NEG_INFINITY,
            );
            for p in &pts {
                x0 = x0.min(p[0]);
                x1 = x1.max(p[0]);
                z0 = z0.min(p[1]);
                z1 = z1.max(p[1]);
            }
            if (x1 - x0) * (z1 - z0) >= area / 3.0 {
                break;
            }
        }
    }
    if pts.len() < 4 {
        let mut g = Vec::with_capacity(25);
        for i in 0..5 {
            for j in 0..5 {
                g.push([
                    lo[0] + (hi[0] - lo[0]) * i as f32 / 4.0,
                    lo[2] + (hi[2] - lo[2]) * j as f32 / 4.0,
                ]);
            }
        }
        g.swap(12, 24); // the last sample is the reference centroid for inset
        return g;
    }
    let stride = pts.len().div_ceil(96);
    pts = pts.into_iter().step_by(stride.max(1)).collect();
    let n = pts.len() as f32;
    let c = pts
        .iter()
        .fold([0.0f32; 2], |a, p| [a[0] + p[0] / n, a[1] + p[1] / n]);
    pts.push(c);
    pts
}

/// Ground under a placed model's base: `(lowest, highest)` over its [`base_footprint`] samples,
/// pulled toward their centroid by `inset` (0..1; 1 = the centroid only).
pub fn footprint_ground(
    mesh: &Mesh,
    x: f32,
    z: f32,
    yaw: f32,
    scale: f32,
    ground: &dyn Fn(f32, f32) -> f32,
    inset: f32,
) -> (f32, f32) {
    let pts = base_footprint(mesh);
    let c = *pts.last().unwrap_or(&[0.0, 0.0]);
    let k = (1.0 - inset).clamp(0.0, 1.0);
    let (s, co) = yaw.sin_cos();
    let (mut a, mut b) = (f32::INFINITY, f32::NEG_INFINITY);
    for p in &pts {
        let (u, v) = (
            (c[0] + (p[0] - c[0]) * k) * scale,
            (c[1] + (p[1] - c[1]) * k) * scale,
        );
        // Kit yaw: local +Z faces (sin, cos); local +X maps to (cos, -sin).
        let (wx, wz) = (x + u * co + v * s, z - u * s + v * co);
        let g = ground(wx, wz);
        a = a.min(g);
        b = b.max(g);
    }
    (a, b)
}

/// Ground under a placed model's footprint: `(lowest, highest)` over a 5x5 grid across the
/// rotated base rectangle shrunk by `inset` (0..1 of the half extents; 1 = the centre only).
pub fn legacy_footprint_ground(
    mesh: &Mesh,
    x: f32,
    z: f32,
    yaw: f32,
    scale: f32,
    ground: &dyn Fn(f32, f32) -> f32,
    inset: f32,
) -> (f32, f32) {
    let [lo, hi] = mesh.bounds;
    let k = (1.0 - inset).clamp(0.0, 1.0);
    let (hx, hz) = (
        (hi[0] - lo[0]) * 0.5 * scale * k,
        (hi[2] - lo[2]) * 0.5 * scale * k,
    );
    let (s, c) = yaw.sin_cos();
    let (mut a, mut b) = (f32::INFINITY, f32::NEG_INFINITY);
    for i in 0..5 {
        for j in 0..5 {
            let (u, v) = ((i as f32 / 2.0 - 1.0) * hx, (j as f32 / 2.0 - 1.0) * hz);
            // Kit yaw: local +Z faces (sin, cos); local +X maps to (cos, -sin).
            let (wx, wz) = (x + u * c + v * s, z - u * s + v * c);
            let g = ground(wx, wz);
            a = a.min(g);
            b = b.max(g);
        }
    }
    (a, b)
}

/// One placed library asset for the grounding lint: object id, base point (model base in world
/// space), yaw, uniform scale, mesh, and the bottom of a masonry footing built under it (if any).
pub type LintAsset = (String, glam::Vec3, f32, f32, Arc<Mesh>, Option<f32>);

/// Grounding lint (all worlds): every placed library asset's base against the ground under its
/// base footprint ([`base_footprint`]). `float_m` = the lowest support (the asset's base, or the
/// bottom of its footing `<id>/footing` when one was built) minus the lowest ground: the asset
/// hangs in the air there when above `float_tol_m`. `buried_m` = highest ground minus the
/// asset's own base (fails above `bury_max_m`).
pub fn grounding_lint(
    assets: &[LintAsset],
    ground: &dyn Fn(f32, f32) -> f32,
    float_tol_m: f32,
    bury_max_m: f32,
    embedded: &[String],
    legacy: bool,
) -> GroundingReport {
    let mut rows = Vec::new();
    let mut fails = 0;
    for (id, pos, yaw, scale, mesh, footing) in assets {
        let sample = if legacy {
            legacy_footprint_ground
        } else {
            footprint_ground
        };
        let (gmin, gmax) = sample(mesh, pos.x, pos.z, *yaw, *scale, ground, 0.0);
        let support = footing.map_or(pos.y, |f| f.min(pos.y));
        let float = support - gmin;
        let buried = gmax - pos.y;
        let is_embedded = embedded.iter().any(|prefix| id.starts_with(prefix));
        let pass = float <= float_tol_m && (is_embedded || buried <= bury_max_m);
        fails += usize::from(!pass);
        rows.push(GroundingRow {
            id: id.clone(),
            float_m: (float * 100.0).round() / 100.0,
            buried_m: (buried * 100.0).round() / 100.0,
            pass,
            embedded: is_embedded.then_some(true),
            footing_m: footing.map(|f| ((pos.y - f) * 100.0).round() / 100.0),
        });
    }
    GroundingReport {
        float_tol_m,
        bury_max_m,
        assets: rows.len(),
        fail: fails,
        pass: fails == 0,
        rows,
        footprint: (!legacy)
            .then_some("base band (lowest 4-25 % of the mesh height, see base_footprint)"),
    }
}

#[derive(serde::Serialize)]
pub struct GroundingReport {
    pub float_tol_m: f32,
    pub bury_max_m: f32,
    pub assets: usize,
    pub fail: usize,
    pub pass: bool,
    pub rows: Vec<GroundingRow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub footprint: Option<&'static str>,
}

#[derive(serde::Serialize)]
pub struct GroundingRow {
    pub id: String,
    pub float_m: f32,
    pub buried_m: f32,
    pub pass: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub embedded: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub footing_m: Option<f32>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tree-like mesh (thin trunk, wide canopy) is grounded by its trunk, not its canopy box;
    /// a box-like mesh with only corner vertices still yields its corners.
    #[test]
    fn s03_base_footprint_follows_the_trunk() {
        use crate::mesh::{Material, Mesh, Part, Vertex};
        let v = |p: [f32; 3]| Vertex {
            position: p,
            normal: [0.0, 1.0, 0.0],
            uv: [0.0; 2],
            tangent: [1.0, 0.0, 0.0, 1.0],
            uv1: [0.0; 2],
            joints: [0; 4],
            weights: [1.0, 0.0, 0.0, 0.0],
        };
        // Unit-box normalised positions (bounds -6..6 x 0..12 x -6..6).
        let n = |p: [f32; 3]| v([(p[0] + 6.0) / 12.0, p[1] / 12.0, (p[2] + 6.0) / 12.0]);
        let mut verts = Vec::new();
        for k in 0..8 {
            let a = k as f32 * std::f32::consts::TAU / 8.0;
            verts.push(n([0.3 * a.cos(), 0.0, 0.3 * a.sin()]));
            verts.push(n([6.0 * a.cos(), 8.0, 6.0 * a.sin()]));
        }
        verts.push(n([0.0, 12.0, 0.0]));
        let tree = Mesh {
            rig: None,
            parts: vec![Part {
                weather_masks: None,
                vertices: verts,
                indices: vec![],
                material: Material::default(),
            }],
            bounds: [[-6.0, 0.0, -6.0], [6.0, 12.0, 6.0]],
            ..Default::default()
        };
        let fp = base_footprint(&tree);
        assert!(
            fp.iter().all(|p| p[0].abs() <= 0.31 && p[1].abs() <= 0.31),
            "{fp:?}"
        );
        // A building whose lowest vertices are one corner cluster is measured over its base.
        let mut b = vec![
            n([-6.0, 0.0, -6.0]),
            n([-5.9, 0.0, -6.0]),
            n([-6.0, 0.0, -5.9]),
            n([-5.9, 0.0, -5.9]),
        ];
        for p in [
            [-6.0, 1.0, -6.0],
            [6.0, 1.0, -6.0],
            [6.0, 1.0, 6.0],
            [-6.0, 1.0, 6.0],
            [0.0, 12.0, 0.0],
        ] {
            b.push(n(p));
        }
        let house = Mesh {
            rig: None,
            parts: vec![Part {
                weather_masks: None,
                vertices: b,
                indices: vec![],
                material: Material::default(),
            }],
            bounds: [[-6.0, 0.0, -6.0], [6.0, 12.0, 6.0]],
            ..Default::default()
        };
        let hp = base_footprint(&house);
        assert!(
            hp.iter().any(|p| p[0] > 5.0) && hp.iter().any(|p| p[1] > 5.0),
            "{hp:?}"
        );
        // On a 30 deg slope the trunk footprint spans ~0.35 m of height, the canopy box ~7 m.
        let slope = |x: f32, _z: f32| x * 0.577;
        let (lo, hi) = footprint_ground(&tree, 10.0, 0.0, 0.0, 1.0, &slope, 0.0);
        assert!(hi - lo < 0.4, "{lo} {hi}");
        let (lo, hi) = legacy_footprint_ground(&tree, 10.0, 0.0, 0.0, 1.0, &slope, 0.0);
        assert!(hi - lo > 6.9, "legacy samples the full canopy bounds");
        let (lo, hi) = legacy_footprint_ground(&tree, 10.0, 0.0, 0.0, 1.0, &slope, 1.0);
        assert_eq!(
            [lo.to_bits(), hi.to_bits()],
            [slope(10.0, 0.0).to_bits(); 2]
        );
        let cube = Mesh {
            rig: None,
            parts: vec![Part {
                weather_masks: None,
                vertices: vec![v([0.0, 0.0, 0.0]), v([1.0, 0.0, 1.0]), v([1.0, 1.0, 1.0])],
                indices: vec![],
                material: Material::default(),
            }],
            bounds: [[-1.0, 0.0, -1.0], [1.0, 2.0, 1.0]],
            ..Default::default()
        };
        assert_eq!(base_footprint(&cube).len(), 25);
    }

    #[test]
    fn s03_grounding_lint_counts_a_footing() {
        use crate::mesh::{Material, Mesh, Part};
        let m = Arc::new(Mesh {
            rig: None,
            parts: vec![Part {
                weather_masks: None,
                vertices: vec![],
                indices: vec![],
                material: Material::default(),
            }],
            bounds: [[-2.0, 0.0, -2.0], [2.0, 10.0, 2.0]],
            ..Default::default()
        });
        let cliff = |x: f32, _z: f32| if x < 0.0 { 0.0 } else { 10.0 };
        let hanging = grounding_lint(
            &[(
                "t".into(),
                glam::Vec3::new(0.0, 10.0, 0.0),
                0.0,
                1.0,
                Arc::clone(&m),
                None,
            )],
            &cliff,
            0.25,
            6.0,
            &[],
            false,
        );
        assert_eq!(hanging.fail, 1);
        let footed = grounding_lint(
            &[(
                "t".into(),
                glam::Vec3::new(0.0, 10.0, 0.0),
                0.0,
                1.0,
                m,
                Some(-0.5),
            )],
            &cliff,
            0.25,
            6.0,
            &[],
            false,
        );
        assert_eq!(footed.fail, 0, "footed asset still failed");
        assert_eq!(footed.rows[0].footing_m, Some(10.5));
    }

    #[test]
    fn s03_grounding_lint_flags_floating_and_buried_assets() {
        // A 4 m x 4 m footprint (unit-cube mesh at scale 4) on ground rising 0.5 m per metre in x.
        let mesh = Arc::new(Mesh {
            rig: None,
            parts: Vec::new(),
            bounds: [[-0.5, 0.0, -0.5], [0.5, 1.0, 0.5]],
            ..Default::default()
        });
        let ground = |x: f32, _z: f32| 0.5 * x;
        let at = |y: f32| glam::Vec3::new(0.0, y, 0.0);
        let assets = vec![
            (
                "seated".to_owned(),
                at(-1.0),
                0.0,
                4.0,
                Arc::clone(&mesh),
                None,
            ),
            (
                "floating".to_owned(),
                at(0.0),
                0.0,
                4.0,
                Arc::clone(&mesh),
                None,
            ),
            (
                "buried".to_owned(),
                at(-8.0),
                0.0,
                4.0,
                Arc::clone(&mesh),
                None,
            ),
        ];
        let r = grounding_lint(&assets, &ground, 0.25, 6.0, &[], false);
        let rows = &r.rows;
        // Footprint x in [-2, 2]: ground from -1 to 1.
        assert_eq!(rows[0].float_m, 0.0);
        assert!(rows[0].pass);
        assert_eq!(rows[1].float_m, 1.0);
        assert!(!rows[1].pass);
        assert_eq!(rows[2].buried_m, 9.0);
        assert!(!rows[2].pass);
        assert_eq!(r.fail, 2);
        let embedded = grounding_lint(
            &assets,
            &ground,
            0.25,
            6.0,
            &["buried".into(), "floating".into()],
            false,
        );
        assert_eq!(embedded.fail, 1);
        assert!(
            !embedded.rows[1].pass,
            "embedded assets still cannot float"
        );
        assert!(
            embedded.rows[2].pass,
            "embedded burial is only reported"
        );
        // A yawed footprint samples the rotated rectangle: 90 degrees puts the 4 m side along z.
        let (lo, hi) = footprint_ground(
            &mesh,
            0.0,
            0.0,
            std::f32::consts::FRAC_PI_2,
            4.0,
            &ground,
            0.0,
        );
        assert!((lo + 1.0).abs() < 1e-4 && (hi - 1.0).abs() < 1e-4);
    }
}
