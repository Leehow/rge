//! Rebind procedural village materials to scanned CC0 PBR sets from the hash-locked library.
//!
//! Village meshes are still built from deterministic recipes (geometry, sockets, GLB audit). After
//! decoding, every part whose recipe material uses a preset with a library role gets the scanned
//! albedo/normal/ORM textures, and its planar UVs (metres, 0.5 m procedural tiles) are rescaled to
//! the scan's physical tile size. Without the library the procedural textures stay untouched.
use agf_assets::{
    mat_gen::MatPreset,
    mesh_gen::MeshRecipe,
    pbr_library::{Library, PbrSet},
};
use agf_core::mesh::Mesh;
use anyhow::{Result, ensure};
use std::sync::Arc;

/// Material texture resolution used for scanned building sets (1K keeps the six sets ~100 MB
/// of GPU memory with full mip chains).
pub const MATERIAL_TEXTURE_SIZE: u32 = 1024;

pub fn role_for(preset: MatPreset) -> Option<&'static str> {
    Some(match preset {
        MatPreset::TudorPlaster => "mat:tudor_plaster",
        MatPreset::DarkTimber => "mat:dark_timber",
        MatPreset::FieldstoneWall => "mat:fieldstone_wall",
        MatPreset::SlateRoof => "mat:slate_roof",
        MatPreset::ThatchRoof => "mat:thatch_roof",
        MatPreset::RoughBark => "mat:rough_bark",
        _ => return None,
    })
}

/// Art-direction grade applied to a scanned albedo at load (the locked files stay untouched):
/// `(saturation, rgb gain)`. Scans are captured under different light; these pull them into one
/// palette matching the reference (beige lime plaster, green meadow, grey weathered rock).
fn grade_for(role: &str) -> Option<(f32, [f32; 3])> {
    Some(match role {
        "mat:tudor_plaster" => (0.6, [1.62, 1.52, 1.36]),
        "mat:weathered_timber" => (0.34, [2.05, 2.18, 2.22]),
        "terrain:grass" => (1.2, [0.60, 0.98, 0.44]),
        "mat:boulder" => (0.5, [1.05, 1.0, 0.95]),
        "terrain:forest" => (0.9, [0.95, 0.85, 0.75]),
        "terrain:sand" => (0.8, [0.95, 0.95, 0.95]),
        _ => return None,
    })
}

fn graded(img: &agf_core::mesh::Image, saturation: f32, gain: [f32; 3]) -> Arc<agf_core::mesh::Image> {
    let to_lin = |c: u8| (c as f32 / 255.0).powf(2.2);
    let to_srgb = |v: f32| (v.clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0 + 0.5) as u8;
    let mut rgba = img.rgba.clone();
    for px in rgba.chunks_exact_mut(4) {
        let c = [to_lin(px[0]), to_lin(px[1]), to_lin(px[2])];
        let l = c[0] * 0.2126 + c[1] * 0.7152 + c[2] * 0.0722;
        for k in 0..3 {
            px[k] = to_srgb((l + (c[k] - l) * saturation) * gain[k]);
        }
    }
    Arc::new(agf_core::mesh::Image {
        width: img.width,
        height: img.height,
        rgba,
    })
}

fn albedo_for(role: &str, set: &PbrSet) -> Arc<agf_core::mesh::Image> {
    match grade_for(role) {
        Some((sat, gain)) => graded(&set.albedo, sat, gain),
        None => Arc::clone(&set.albedo),
    }
}

/// Bind one part to a scanned set. `uv_scale` converts the part's metre UVs into texture repeats.
pub fn bind_part(part: &mut agf_core::mesh::Part, set: &PbrSet, albedo: Arc<agf_core::mesh::Image>, uv_scale: f32) {
    let m = &mut part.material;
    m.texture = Some(albedo);
    m.maps = [
        Some(Arc::clone(&set.normal)),
        Some(Arc::clone(&set.arm)),
        Some(Arc::clone(&set.arm)),
        m.maps[3].clone(),
    ];
    m.uv_sets = [0; 5];
    m.nearest = false;
    // The recipe's base colour factor is kept: 1 for the presets, a tint where a building style
    // varies its plaster (`plaster_tint_jitter` / `plaster_wall_variation`).
    m.metallic = 1.0;
    m.roughness = 1.0;
    m.normal_scale = 1.0;
    m.occlusion = 1.0;
    for v in &mut part.vertices {
        v.uv = [v.uv[0] * uv_scale, v.uv[1] * uv_scale];
    }
}

/// Graded albedo per role, cached by role + image content hash so reloading a PBR pack never
/// collides on reused pointer addresses.
pub(crate) fn graded_albedo(role: &str, set: &Arc<PbrSet>) -> Arc<agf_core::mesh::Image> {
    use std::{collections::HashMap, sync::Mutex};
    static CACHE: std::sync::OnceLock<Mutex<HashMap<String, Arc<agf_core::mesh::Image>>>> =
        std::sync::OnceLock::new();
    let key = format!(
        "{role}|{}|{}x{}|{}",
        set.id,
        set.albedo.width,
        set.albedo.height,
        crate::cache_check::sha256_hex(&set.albedo.rgba)
    );
    let cache = CACHE.get_or_init(Default::default);
    if let Some(hit) = cache.lock().unwrap().get(&key) {
        return Arc::clone(hit);
    }
    let img = albedo_for(role, set);
    crate::cache_check::insert_checked(
        cache,
        "scanned_materials::graded_albedo",
        key,
        img,
        |a, b| crate::cache_check::diff_image("graded_albedo", a, b),
    )
}

/// Apply library sets to a mesh decoded from `recipe`. Returns how many parts were rebound.
pub fn apply(recipe: &MeshRecipe, mesh: &mut Mesh) -> Result<usize> {
    let lib = Library::current();
    apply_with(recipe, mesh, lib.as_deref())
}

/// Apply sets from `pbr` to a mesh decoded from `recipe`. Returns how many parts were rebound.
pub fn apply_with(recipe: &MeshRecipe, mesh: &mut Mesh, pbr: Option<&Library>) -> Result<usize> {
    let Some(lib) = pbr else {
        return Ok(0);
    };
    // build_glb emits one primitive per used material in BTreeMap (name) order.
    let mut names: Vec<&String> = recipe.parts.iter().map(|p| &p.material).collect();
    names.sort();
    names.dedup();
    ensure!(
        names.len() == mesh.parts.len(),
        "recipe {} has {} materials but mesh has {} parts",
        recipe.name,
        names.len(),
        mesh.parts.len()
    );
    let mut bound = 0;
    for (name, part) in names.into_iter().zip(&mut mesh.parts) {
        let Some(mr) = recipe.materials.get(name).and_then(|s| s.mat_recipe.as_ref()) else {
            continue;
        };
        let Some(mut role) = role_for(mr.preset) else {
            continue;
        };
        // Natural rocks use the cliff scan rather than the dressed castle-wall stone.
        if recipe.name.starts_with("shore_boulder") && role == "mat:fieldstone_wall" {
            role = "mat:boulder";
        }
        let Some(set) = lib.role(role, MATERIAL_TEXTURE_SIZE)? else {
            continue;
        };
        bind_part(part, &set, graded_albedo(role, &set), 1.0 / set.world_size_m);
        bound += 1;
    }
    Ok(bound)
}

/// Terrain layer resolution (square, all layers share one 2D array texture).
pub const TERRAIN_TEXTURE_SIZE: u32 = 1024;

/// Scanned terrain layers in renderer order `[grass, road, sand, forest, rock]`, or `None` when
/// the library is disabled or any layer is missing (the procedural biomes are used then).
pub fn terrain_layers() -> Result<Option<Arc<agf_render::TerrainLayers>>> {
    let Some(lib) = Library::current() else {
        return Ok(None);
    };
    let roles = ["terrain:grass", "terrain:road", "terrain:sand", "terrain:forest", "terrain:rock"];
    let mut sets = Vec::with_capacity(roles.len());
    for role in roles {
        match lib.role(role, TERRAIN_TEXTURE_SIZE)? {
            Some(set) => sets.push(set),
            None => return Ok(None),
        }
    }
    Ok(Some(Arc::new(agf_render::TerrainLayers {
        albedo: roles.iter().zip(&sets).map(|(r, s)| albedo_for(r, s)).collect(),
        normal: sets.iter().map(|s| Arc::clone(&s.normal)).collect(),
        arm: sets.iter().map(|s| Arc::clone(&s.arm)).collect(),
        world_size_m: std::array::from_fn(|i| sets[i].world_size_m),
        bedrock: false,
        bedrock_keep: [0.0; 4],
    })))
}

/// Metres across one projected bedrock face. The taller Rivervale curtain is
/// `wall_height_m` 7; the cliff scan tile (1.83 m) reads as rubble on that wall.
/// Terrain slot 4 and cliff-dressing meshes share this size so the seam matches.
/// Placement scale is unchanged.
pub const BEDROCK_MESH_FACE_M: f32 = 7.0;

/// Full rock inside this distance of the resolved compound site. Steep ground
/// is back on the non-cliff splat by [`BEDROCK_KNOLL_FAR_M`]. A keep with
/// `w <= z` leaves the slope rule unchanged, which is the default world.
/// The Rivervale castle site is [33.5, -18]: 120 m still covers the adjacent
/// gorge, and 230 m drops the far knoll (about 200–400 m out on the aerial).
pub const BEDROCK_KNOLL_NEAR_M: f32 = 120.0;
/// Distance at which an opt-in cliff weight has returned to soil and grass.
pub const BEDROCK_KNOLL_FAR_M: f32 = 230.0;

/// Replace only the rock slot, preserving the other authored ground materials.
pub fn terrain_layers_using_bedrock(
    layers: &agf_render::TerrainLayers,
    set: &PbrSet,
) -> Arc<agf_render::TerrainLayers> {
    let mut layers = layers.clone();
    layers.albedo[4] = Arc::clone(&set.albedo);
    layers.normal[4] = Arc::clone(&set.normal);
    layers.arm[4] = Arc::clone(&set.arm);
    layers.world_size_m[4] = BEDROCK_MESH_FACE_M;
    layers.bedrock = true;
    Arc::new(layers)
}

/// Skin a rock mesh with the terrain rock scan at [`BEDROCK_MESH_FACE_M`].
pub fn bedrock_mesh(mesh: &Mesh, set: &PbrSet) -> Arc<Mesh> {
    let parts = mesh.parts.iter().map(|part| agf_core::mesh::Part {
        weather_masks: part.weather_masks.clone(),
        vertices: part.vertices.clone(),
        indices: part.indices.clone(),
        material: agf_core::mesh::Material {
            texture: Some(Arc::clone(&set.albedo)),
            maps: [
                Some(Arc::clone(&set.normal)),
                Some(Arc::clone(&set.arm)),
                Some(Arc::clone(&set.arm)),
                None,
            ],
            metallic: 0.0,
            double_sided: part.material.double_sided,
            surface: agf_core::mesh::SurfaceParams {
                base_triplanar_m: BEDROCK_MESH_FACE_M,
                ..Default::default()
            },
            ..Default::default()
        },
    }).collect();
    Arc::new(Mesh {
        rig: mesh.rig.clone(),
        parts,
        bounds: mesh.bounds,
        casts_shadow: mesh.casts_shadow,
        shadow_lod: mesh.shadow_lod,
        asset_category: mesh.asset_category,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use agf_core::mesh::{Image, Material, Part};

    #[test]
    fn bedrock_scan_shared_by_terrain_and_opaque_nonmetal_mesh() {
        let tex = |rgba: [u8; 4]| Arc::new(Image { width: 1, height: 1, rgba: rgba.to_vec() });
        let legacy = tex([14, 95, 16, 255]);
        let set = PbrSet {
            id: "fixture".to_owned(),
            generated: false,
            opacity: None,
            albedo: tex([150, 149, 144, 255]),
            normal: tex([128, 128, 255, 255]),
            arm: tex([255, 220, 0, 255]),
            // The scan tile is not the projected face. 1.83 m must not leak into either consumer.
            world_size_m: 1.83,
        };
        let layers = agf_render::TerrainLayers {
            albedo: vec![Arc::clone(&legacy); 5],
            normal: vec![Arc::clone(&legacy); 5],
            arm: vec![Arc::clone(&legacy); 5],
            world_size_m: [1., 2., 3., 4., 5.],
            bedrock: false,
            bedrock_keep: [33.5, -18.0, BEDROCK_KNOLL_NEAR_M, BEDROCK_KNOLL_FAR_M],
        };
        let mesh = Mesh {
            rig: None,
            bounds: [[0.; 3], [1.; 3]],
            parts: vec![Part {
                weather_masks: None,
                vertices: vec![],
                indices: vec![],
                material: Material { double_sided: true, ..Default::default() },
            }],
            ..Default::default()
        };
        let bound = terrain_layers_using_bedrock(&layers, &set);
        let rock = bedrock_mesh(&mesh, &set);
        let m = &rock.parts[0].material;
        assert!(bound.bedrock && !layers.bedrock);
        for i in 0..4 {
            assert!(Arc::ptr_eq(&bound.albedo[i], &layers.albedo[i]));
            assert!(Arc::ptr_eq(&bound.normal[i], &layers.normal[i]));
            assert!(Arc::ptr_eq(&bound.arm[i], &layers.arm[i]));
        }
        assert_ne!(set.world_size_m, BEDROCK_MESH_FACE_M);
        assert_eq!(bound.world_size_m, [1., 2., 3., 4., BEDROCK_MESH_FACE_M]);
        assert_eq!(bound.bedrock_keep, layers.bedrock_keep);
        assert_eq!(m.surface.base_triplanar_m, BEDROCK_MESH_FACE_M);
        assert!(Arc::ptr_eq(&bound.albedo[4], m.texture.as_ref().unwrap()));
        assert!(Arc::ptr_eq(&bound.normal[4], m.maps[0].as_ref().unwrap()));
        assert!(Arc::ptr_eq(&bound.arm[4], m.maps[1].as_ref().unwrap()));
        assert!(Arc::ptr_eq(&bound.arm[4], m.maps[2].as_ref().unwrap()));
        assert!(m.double_sided && !m.blend && m.cutoff < 0.);
        assert_eq!(m.metallic, 0.);
        assert_eq!(mesh.parts[0].material.surface.base_triplanar_m, 0.);
    }
}
