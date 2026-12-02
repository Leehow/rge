//! Texel-density lint for kit meshes, run on every kit build.
//!
//! Kit UVs are in metres and the PBR binding divides them by the bound set's `world_size_m`, so
//! every part bound to one library role shows that scanned texture at one scale only when its
//! UV density matches the role's other parts. The reference per role is the area-weighted
//! median density of its parts (masonry: the wall run, about 1 UV/m; timber maps its grain at
//! its own 0.25-0.3 UV/m on every beam); a part whose ratio to it leaves [`TEXEL_BAND`] shows
//! the same stone at another size (CC0-FIRST sheet v3: castle `ashlar_dark` lintel end faces at
//! 0.34 of the wall run, stones 3x too large). [`lint`] measures every such part, the assembly
//! report carries the result and [`crate::kit_build::build_lods_with`] refuses a flagged kit.

use crate::kit::Kit;
use crate::kit_mesh::Slot;
use agf_geom::mesh::{Mesh, Part};
use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};

/// Accepted ratio to the role's reference density (the material sheet's kit texel lint band).
pub const TEXEL_BAND: (f32, f32) = (0.8, 1.25);

/// Texel density of one part.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TexelEntry {
    pub material: String,
    pub variant: u32,
    pub role: String,
    /// Median over triangles of sqrt(uv area / world area): UV units per metre.
    pub uv_per_m: f32,
    /// `uv_per_m` / the role's reference density.
    pub ratio: f32,
    pub triangles: usize,
    pub area_m2: f32,
    pub ok: bool,
}

/// UV units per metre of `part`: area-weighted median over its triangles of sqrt(uv area /
/// world area), so thin chamfer strips do not decide it. `lo`/`hi` are the mesh bounds:
/// positions live in that unit cube.
pub fn uv_per_m(part: &Part, lo: Vec3, hi: Vec3) -> Option<f32> {
    density(part, lo, hi).map(|d| d.0)
}

/// (area-weighted median UV units per metre, world area m²) of `part`.
fn density(part: &Part, lo: Vec3, hi: Vec3) -> Option<(f32, f32)> {
    let ext = hi - lo;
    let mut d: Vec<(f32, f32)> = part
        .indices
        .as_chunks::<3>()
        .0
        .iter()
        .filter_map(|t| {
            let p = [t[0], t[1], t[2]].map(|k| lo + Vec3::from(part.vertices[k as usize].position) * ext);
            let u = [t[0], t[1], t[2]].map(|k| Vec2::from(part.vertices[k as usize].uv));
            let aw = (p[1] - p[0]).cross(p[2] - p[0]).length() * 0.5;
            let au = (u[1] - u[0]).perp_dot(u[2] - u[0]).abs() * 0.5;
            (aw > 1e-6).then(|| ((au / aw).sqrt(), aw))
        })
        .collect();
    weighted_median(&mut d).map(|m| (m, d.iter().map(|x| x.1).sum()))
}

/// Median of `(value, weight)` pairs by weight.
fn weighted_median(d: &mut [(f32, f32)]) -> Option<f32> {
    if d.is_empty() {
        return None;
    }
    d.sort_by(|a, b| a.0.total_cmp(&b.0));
    let half = d.iter().map(|x| x.1).sum::<f32>() * 0.5;
    let mut acc = 0.0;
    d.iter()
        .find(|x| {
            acc += x.1;
            acc >= half
        })
        .map(|x| x.0)
}

/// Density of every part bound to a library role (`mesh.parts` pair with `slots`), against its
/// role's reference.
pub fn lint(kit: &Kit, mesh: &Mesh, slots: &[Slot]) -> Vec<TexelEntry> {
    let (lo, hi) = (Vec3::from(mesh.bounds[0]), Vec3::from(mesh.bounds[1]));
    let mut out: Vec<TexelEntry> = mesh
        .parts
        .iter()
        .zip(slots)
        .filter_map(|(p, s)| {
            let m = kit.materials.get(&s.material)?;
            let role = m.role.as_ref().filter(|_| m.set.is_none() && m.alpha_cutoff.is_none())?;
            let (r, area) = density(p, lo, hi)?;
            Some(TexelEntry {
                material: s.material.clone(),
                variant: s.variant,
                role: role.clone(),
                uv_per_m: r,
                ratio: 1.0,
                triangles: p.indices.len() / 3,
                area_m2: area,
                ok: true,
            })
        })
        .collect();
    let roles: std::collections::BTreeSet<String> = out.iter().map(|e| e.role.clone()).collect();
    for role in roles {
        let mut d: Vec<(f32, f32)> = out
            .iter()
            .filter(|e| e.role == role)
            .map(|e| (e.uv_per_m, e.area_m2))
            .collect();
        let reference = weighted_median(&mut d).unwrap_or(1.0);
        for e in out.iter_mut().filter(|e| e.role == role) {
            e.ratio = e.uv_per_m / reference.max(1e-6);
            e.ok = (TEXEL_BAND.0..=TEXEL_BAND.1).contains(&e.ratio);
        }
    }
    out
}

/// One line per flagged part, empty when the kit passes.
pub fn failures(kit_id: &str, entries: &[TexelEntry]) -> Vec<String> {
    entries
        .iter()
        .filter(|e| !e.ok)
        .map(|e| {
            format!(
                "kit `{kit_id}` material `{}` variant {}: {:.2} UV/m over {} triangles is {:.2}x the other `{}` parts (band {:.2}-{:.2}): the same texture shows at another scale",
                e.material, e.variant, e.uv_per_m, e.triangles, e.ratio, e.role, TEXEL_BAND.0, TEXEL_BAND.1
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kit::{BaileyForm, BuildingForm, Kit, TowerForm, TowerRoof, validate};

    #[test]
    fn castle_keep_with_cone_towers_passes_dark_timber_texel_lint() {
        let kit: Kit = serde_json::from_slice(include_bytes!("../../../assets/kits/castle.kit.json"))
            .expect("decode shipped castle.kit.json");
        validate(&kit).expect("validate shipped castle.kit.json");
        let form = BuildingForm {
            footprint_m: Some([7.4, 6.2]),
            floors: Some(3),
            storey_height_m: Some(3.6),
            foundation_depth_m: Some(4.0),
            banners: Some(2),
            slits_per_wall: Some(2),
            bailey: Some(BaileyForm {
                footprint_m: [14.6, 12.2],
                wall_height_m: 5.6,
                wall_thickness_m: 1.1,
                keep_offset_m: [0.0, -1.8],
                gate_m: Some([2.4, 3.2]),
            }),
            towers: Some(vec![
                TowerForm {
                    at_m: [-7.3, 6.1],
                    radius_m: 2.1,
                    height_m: 9.2,
                    roof: TowerRoof::Cone,
                    cone_ratio: 2.3,
                },
                TowerForm {
                    at_m: [7.3, 6.1],
                    radius_m: 2.1,
                    height_m: 9.2,
                    roof: TowerRoof::Cone,
                    cone_ratio: 2.3,
                },
                TowerForm {
                    at_m: [-7.3, -6.1],
                    radius_m: 2.4,
                    height_m: 10.8,
                    roof: TowerRoof::Crenellated,
                    cone_ratio: 1.6,
                },
            ]),
            ..Default::default()
        };
        let built = crate::kit_build::build_lods(&kit, &form, &Default::default())
            .expect("castle keep with cone roofs must pass texel lint");
        let bad = failures("castle", &built.report.texel);
        assert!(bad.is_empty(), "{bad:#?}");
        let timber_entries: Vec<_> = built
            .report
            .texel
            .iter()
            .filter(|e| e.role == "mat:dark_timber")
            .collect();
        assert!(timber_entries.len() >= 4, "expected timber + door_timber variants: {timber_entries:?}");
        for e in &timber_entries {
            assert!(
                (0.9..=1.1).contains(&e.ratio),
                "dark_timber `{}` v{}: uv_per_m={:.3}, ratio={:.3} (expected ~1.0)",
                e.material, e.variant, e.uv_per_m, e.ratio
            );
        }
    }
}

