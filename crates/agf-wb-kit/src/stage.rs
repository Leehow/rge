//! Pure WBC `kit-building` stage entry point (docs/research/wbc-stage-keys.md §3, §4.3).
//!
//! Takes all inputs as serializable data (`KitBuildingInput`: parsed `Kit`, `BuildingForm`,
//! `BuildingStyle`, `available` material set, `skip_texel_lint`, `massing`) and produces the
//! assembled LOD meshes, material slots, optional window-glow meshes/spill lights, switch
//! distances, footprint and assembly report without any file IO, environment reads or
//! process-global caches.
use crate::{
    building_style::BuildingStyle,
    kit::{BuildingForm, InteriorSpec, Kit, Piece},
    kit_build::{self, AssembleOptions, AssemblyReport},
    kit_mesh::Slot,
};
use agf_geom::mesh::{Mesh, Part};
use anyhow::Result;
use glam::Vec3;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Pure serializable input for one `kit-building` WBC block.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KitBuildingInput {
    pub kit: Kit,
    pub form: BuildingForm,
    pub style: BuildingStyle,
    /// Kit materials bound to textures (`None` in massing mode or when all materials are assumed
    /// available). Passed explicitly from the client instead of probing `Library::shared()`.
    pub available: Option<BTreeSet<String>>,
    pub skip_texel_lint: bool,
    pub massing: bool,
}

/// Pure building-local window spill light parameters (mapped to `agf_render::PointLight` by the
/// client).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct KitSpillLight {
    pub pos: [f32; 3],
    pub range: f32,
    pub color: [f32; 3],
    pub intensity: f32,
    pub flicker_hz: f32,
    pub flicker_amp: f32,
    pub seed: u32,
}

/// Pure window-glow output for a building (lit + dark interior meshes, sun gate, spill lights).
#[derive(Debug)]
pub struct KitGlowOutput {
    pub lit: Mesh,
    pub dark: Mesh,
    pub lit_below_sun_deg: f32,
    pub lights: Vec<KitSpillLight>,
}

/// Pure CPU output of the `kit-building` stage before client PBR texture binding.
pub struct KitBuildingOutput {
    /// LOD meshes (index 0 nearest) paired with their material slots (after splitting lit window
    /// interiors when `!massing`).
    pub lods: Vec<(Mesh, Vec<Slot>)>,
    pub switch_m: [f32; 2],
    /// Ground-floor footprint `[w, d]` (m).
    pub footprint: [f32; 2],
    pub report: AssemblyReport,
    pub glow: Option<KitGlowOutput>,
}

/// Move the parts whose slot material is in `names` out of `mesh` into a mesh of their own
/// (vertices re-expressed in the new mesh's unit cube).
pub fn split_parts(mesh: &mut Mesh, slots: &mut Vec<Slot>, names: &[String]) -> Option<Mesh> {
    let (lo, hi) = (Vec3::from(mesh.bounds[0]), Vec3::from(mesh.bounds[1]));
    let ext = (hi - lo).max(Vec3::splat(1e-6));
    let mut taken = Vec::new();
    let mut i = 0;
    while i < mesh.parts.len() {
        if names.contains(&slots[i].material) {
            taken.push(mesh.parts.remove(i));
            slots.remove(i);
        } else {
            i += 1;
        }
    }
    if taken.is_empty() {
        return None;
    }
    // Back to metres, then into the new bounds.
    let mut nlo = Vec3::splat(f32::INFINITY);
    let mut nhi = Vec3::splat(f32::NEG_INFINITY);
    for p in &mut taken {
        for v in &mut p.vertices {
            let w = lo + Vec3::from(v.position) * ext;
            v.position = w.to_array();
            v.normal = (Vec3::from(v.normal) / ext)
                .normalize_or(Vec3::Y)
                .to_array();
            let t = (Vec3::new(v.tangent[0], v.tangent[1], v.tangent[2]) * ext)
                .normalize_or(Vec3::X);
            v.tangent = [t.x, t.y, t.z, v.tangent[3]];
            nlo = nlo.min(w);
            nhi = nhi.max(w);
        }
    }
    let next = (nhi - nlo).max(Vec3::splat(1e-6));
    for p in &mut taken {
        for v in &mut p.vertices {
            v.position = ((Vec3::from(v.position) - nlo) / next).to_array();
            v.normal = (Vec3::from(v.normal) * next)
                .normalize_or(Vec3::Y)
                .to_array();
            let t = (Vec3::new(v.tangent[0], v.tangent[1], v.tangent[2]) / next)
                .normalize_or(Vec3::X);
            v.tangent = [t.x, t.y, t.z, v.tangent[3]];
        }
    }
    Some(Mesh {
        rig: None,
        parts: taken,
        bounds: [nlo.to_array(), nhi.to_array()],
        ..Default::default()
    })
}

/// Run the pure `kit-building` stage from explicit inputs.
pub fn run_kit_building(input: &KitBuildingInput) -> Result<KitBuildingOutput> {
    let opts = AssembleOptions {
        available: input.available.clone(),
        skip_texel_lint: input.skip_texel_lint,
    };
    let built = kit_build::build_lods_with(&input.kit, &input.form, &input.style, &opts)?;
    let resolved = kit_build::resolve(&input.kit, &input.form)?;

    // Lit interiors leave every LOD and become one glow mesh (from LOD0).
    let interiors: Vec<&InteriorSpec> = input
        .kit
        .pieces
        .values()
        .filter_map(|p| match p {
            Piece::Opening(o) => o.interior.as_ref(),
            _ => None,
        })
        .collect();
    let lit_names: Vec<String> = interiors.iter().map(|i| i.lit_material.clone()).collect();

    let mut lods = Vec::with_capacity(built.lods.len());
    let mut glow_mesh = None;
    for (k, (mut mesh, mut slots)) in built.lods.into_iter().enumerate() {
        if !input.massing {
            let g = split_parts(&mut mesh, &mut slots, &lit_names);
            if k == 0 {
                glow_mesh = g;
            }
        }
        lods.push((mesh, slots));
    }

    let glow = match (glow_mesh, interiors.first()) {
        (Some(lit), Some(int)) => {
            let mut dark = Mesh {
                rig: None,
                parts: Vec::new(),
                bounds: lit.bounds,
                ..Default::default()
            };
            let dark_color = input.kit.materials[&int.dark_material].color;
            for p in &lit.parts {
                let mut material = p.material.clone();
                material.emissive = [0.0; 3];
                material.base = [dark_color[0], dark_color[1], dark_color[2], 1.0];
                dark.parts.push(Part {
                    weather_masks: p.weather_masks.clone(),
                    vertices: p.vertices.clone(),
                    indices: p.indices.clone(),
                    material,
                });
            }
            // Spill lights from the lowest lit windows, just outside and below the sill.
            let mut wins = built.report.lit_windows.clone();
            wins.sort_by(|a, b| a.a[1].total_cmp(&b.a[1]));
            let lights = int.spill.as_ref().map_or(Vec::new(), |sp| {
                wins.iter()
                    .take(sp.per_building as usize)
                    .enumerate()
                    .map(|(i, w)| {
                        let n = Vec3::from(w.normal);
                        let p = Vec3::from(w.a) + n * 0.7 - Vec3::Y * 0.3;
                        KitSpillLight {
                            pos: p.to_array(),
                            range: sp.range_m,
                            color: sp.color,
                            intensity: sp.intensity,
                            flicker_hz: 2.3 + i as f32 * 0.7,
                            flicker_amp: 0.05,
                            seed: 900 + i as u32 * 31,
                        }
                    })
                    .collect()
            });
            Some(KitGlowOutput {
                lit,
                dark,
                lit_below_sun_deg: int.lit_below_sun_deg,
                lights,
            })
        }
        _ => None,
    };

    Ok(KitBuildingOutput {
        lods,
        switch_m: built.switch_m,
        footprint: [resolved.w, resolved.d],
        report: built.report,
        glow,
    })
}
