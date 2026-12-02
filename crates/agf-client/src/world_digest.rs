//! Content digest of a built world (docs/09 start-up): what a cached build must reproduce
//! exactly. Covers the scene shapes (mesh geometry, materials and texture pixels, transforms,
//! tints, bounds, ids), the outdoor scene (terrain, water, grass, layers, heightfields), the
//! per-camera scatter and tree layers (LOD meshes, switch distances, instances), the kit
//! building LOD chains and the point lights. Meshes and images are hashed once per allocation.
use crate::outdoor_world::RivervaleWorld;
use agf_core::{
    mesh::{Image, Material, Mesh, SurfaceParams},
    weather::WeatherLayers,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, fmt, sync::Arc};

/// Digest adapter preserving the pre-eng-rock / pre-S04 `Debug` layout of [`SurfaceParams`] when
/// `base_triplanar_m == 0.0`, `detail_albedo == false`, and `detail_triplanar == false`, while
/// hashing each opt-in field whenever enabled.
struct SurfaceParamsDigest<'a>(&'a SurfaceParams);

impl fmt::Debug for SurfaceParamsDigest<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let SurfaceParams {
            transmission,
            transmission_color,
            thickness,
            mask,
            detail_normal,
            detail_tiling,
            detail_strength,
            base_triplanar_m,
            detail_albedo,
            detail_triplanar,
            specular_occlusion,
            gloss,
            gloss_roughness,
            gloss_variation,
            gloss_noise_tiling,
        } = self.0;
        let mut d = f.debug_struct("SurfaceParams");
        d.field("transmission", transmission)
            .field("transmission_color", transmission_color)
            .field("thickness", thickness)
            .field("mask", mask)
            .field("detail_normal", detail_normal)
            .field("detail_tiling", detail_tiling)
            .field("detail_strength", detail_strength);
        if base_triplanar_m.to_bits() != 0.0f32.to_bits() {
            d.field("base_triplanar_m", base_triplanar_m);
        }
        if *detail_albedo {
            d.field("detail_albedo", detail_albedo);
        }
        if *detail_triplanar {
            d.field("detail_triplanar", detail_triplanar);
        }
        d.field("specular_occlusion", specular_occlusion)
            .field("gloss", gloss)
            .field("gloss_roughness", gloss_roughness)
            .field("gloss_variation", gloss_variation)
            .field("gloss_noise_tiling", gloss_noise_tiling)
            .finish()
    }
}

/// Formats `Material` identically to the pre-S11 / pre-eng-rock derived `Debug` representation
/// when `weather == WeatherLayers::default()` and `surface.base_triplanar_m == 0.0` so
/// default-OFF world digests stay bit-identical to mainline, while still covering active
/// weathering layers and world-projected bedrock whenever enabled.
struct MaterialDigestDebug<'a>(&'a Material);

impl fmt::Debug for MaterialDigestDebug<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Material {
            wind_sway,
            maps: _,
            uv_sets,
            emissive,
            normal_scale,
            occlusion,
            nearest,
            base,
            texture: _,
            cutoff,
            blend,
            double_sided,
            unlit,
            metallic,
            roughness,
            foliage,
            impostor,
            weather,
            surface,
        } = self.0;
        let no_maps: [Option<Arc<Image>>; 4] = Default::default();
        let no_tex: Option<Arc<Image>> = None;
        let mut ds = f.debug_struct("Material");
        ds.field("wind_sway", wind_sway)
            .field("maps", &no_maps)
            .field("uv_sets", uv_sets)
            .field("emissive", emissive)
            .field("normal_scale", normal_scale)
            .field("occlusion", occlusion)
            .field("nearest", nearest)
            .field("base", base)
            .field("texture", &no_tex)
            .field("cutoff", cutoff)
            .field("blend", blend)
            .field("double_sided", double_sided)
            .field("unlit", unlit)
            .field("metallic", metallic)
            .field("roughness", roughness)
            .field("foliage", foliage)
            .field("impostor", impostor)
            .field("surface", &SurfaceParamsDigest(surface));
        if *weather != WeatherLayers::default() {
            ds.field("weather", weather);
        }
        ds.finish()
    }
}

#[derive(Default)]
struct Memo {
    meshes: HashMap<usize, [u8; 32]>,
    images: HashMap<usize, [u8; 32]>,
}

fn hex(d: &[u8]) -> String {
    d.iter().map(|b| format!("{b:02x}")).collect()
}

fn f32s(h: &mut Sha256, v: &[f32]) {
    for x in v {
        h.update(x.to_bits().to_le_bytes());
    }
}

impl Memo {
    fn image(&mut self, img: &Arc<Image>) -> [u8; 32] {
        *self.images.entry(Arc::as_ptr(img) as usize).or_insert_with(|| {
            let mut h = Sha256::new();
            h.update(img.width.to_le_bytes());
            h.update(img.height.to_le_bytes());
            h.update(&img.rgba);
            h.finalize().into()
        })
    }

    fn opt_image(&mut self, h: &mut Sha256, img: &Option<Arc<Image>>) {
        match img {
            Some(i) => {
                let d = self.image(i);
                h.update([1]);
                h.update(d);
            }
            None => h.update([0]),
        }
    }

    fn material(&mut self, h: &mut Sha256, m: &Material) {
        self.opt_image(h, &m.texture);
        for i in &m.maps {
            self.opt_image(h, i);
        }
        // Every scalar field through Debug (exact float formatting); the images were hashed above.
        h.update(format!("{:?}", MaterialDigestDebug(m)).as_bytes());
    }

    fn mesh(&mut self, mesh: &Arc<Mesh>) -> [u8; 32] {
        let key = Arc::as_ptr(mesh) as usize;
        if let Some(d) = self.meshes.get(&key) {
            return *d;
        }
        let mut h = Sha256::new();
        h.update(format!("{:?}|{:?}", mesh.rig, mesh.bounds).as_bytes());
        for p in &mesh.parts {
            h.update((p.vertices.len() as u64).to_le_bytes());
            for v in &p.vertices {
                f32s(&mut h, &v.position);
                f32s(&mut h, &v.normal);
                f32s(&mut h, &v.uv);
                f32s(&mut h, &v.tangent);
                f32s(&mut h, &v.uv1);
                f32s(&mut h, &v.weights);
                for j in v.joints {
                    h.update(j.to_le_bytes());
                }
            }
            h.update((p.indices.len() as u64).to_le_bytes());
            for i in &p.indices {
                h.update(i.to_le_bytes());
            }
            self.material(&mut h, &p.material);
            if let Some(masks) = &p.weather_masks {
                h.update(b"agf/weather-mask-stream");
                h.update((masks.len() as u64).to_le_bytes());
                for mask in masks {
                    h.update(mask);
                }
            }
        }
        if !mesh.has_default_budget_meta() {
            h.update(b"agf/mesh-budget-meta-v1");
            h.update([u8::from(mesh.casts_shadow)]);
            match mesh.shadow_lod {
                Some(lod) => h.update([1, lod]),
                None => h.update([0]),
            }
            h.update(format!("{:?}", mesh.asset_category).as_bytes());
        }
        let d: [u8; 32] = h.finalize().into();
        self.meshes.insert(key, d);
        d
    }
}

/// One line per scene shape (index, object id, mesh digest, transform/tint/bounds digest) for
/// locating a difference between two builds.
pub fn shape_lines(world: &RivervaleWorld) -> Vec<String> {
    let mut memo = Memo::default();
    world
        .scene
        .shapes
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let p = &s.placement;
            let mesh = p.mesh.as_ref().map_or("-".to_owned(), |m| {
                let verts: usize = m.parts.iter().map(|p| p.vertices.len()).sum();
                let geo = {
                    let mut h = Sha256::new();
                    for p in &m.parts {
                        for v in &p.vertices {
                            f32s(&mut h, &v.position);
                        }
                    }
                    hex(&h.finalize())[..8].to_owned()
                };
                let tex: Vec<String> = m.parts.iter().filter_map(|p| p.material.texture.as_ref()).map(|t| hex(&memo.image(t))[..6].to_owned()).collect();
                format!("{} parts={} verts={verts} geo={geo} tex={} base={:?}", &hex(&memo.mesh(m))[..16], m.parts.len(), tex.join(","), m.parts.first().map(|p| p.material.base))
            });
            let mut h = Sha256::new();
            f32s(&mut h, &p.model.to_cols_array());
            h.update(format!("{:?}|{:?}|{:?}|{}|{:?}|{:?}|{:?}|{:?}|{:?}", p.detail, p.pick_transform, p.playback, p.passthrough, p.proxy, s.min, s.max, s.color, s.cell).as_bytes());
            format!("{i} {} mesh={mesh} place={}", s.object.as_deref().unwrap_or("-"), &hex(&h.finalize())[..16])
        })
        .collect()
}

/// Digest of `world` (see module doc), with per-part digests for diagnosis.
pub fn world_digest(world: &RivervaleWorld) -> Value {
    digest(world, false)
}

/// The legacy digest plus the same covered content partitioned around the far-ring
/// heightfield and far-ring water grid. `ring` is null when absent; in that case `near` equals `all`.
pub fn world_digest_split(world: &RivervaleWorld) -> Value {
    digest(world, true)
}

fn digest(world: &RivervaleWorld, split: bool) -> Value {
    let mut memo = Memo::default();
    let mut shapes = Sha256::new();
    for s in world.scene.shapes.iter() {
        let p = &s.placement;
        match &p.mesh {
            Some(m) => shapes.update(memo.mesh(m)),
            None => shapes.update([0u8; 32]),
        }
        f32s(&mut shapes, &p.model.to_cols_array());
        shapes.update(format!("{:?}|{:?}|{:?}|{}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}", p.detail, p.pick_transform, p.playback, p.passthrough, p.proxy, s.min, s.max, s.color, s.object, s.cell).as_bytes());
    }
    let mut outdoor = Sha256::new();
    let mut near_outdoor = split.then(Sha256::new);
    let mut ring = None;
    {
        let mut imgs: Vec<Arc<Image>> = Vec::new();
        world.outdoor.digest_partitioned_into(
            &mut |chunk| match chunk {
                agf_render::OutdoorDigestChunk::Near(b) => {
                    let len = (b.len() as u64).to_le_bytes();
                    outdoor.update(len);
                    outdoor.update(b);
                    if let Some(near) = &mut near_outdoor {
                        near.update(len);
                        near.update(b);
                    }
                }
                agf_render::OutdoorDigestChunk::Ring(b) => {
                    let len = (b.len() as u64).to_le_bytes();
                    outdoor.update(len);
                    outdoor.update(b);
                    if near_outdoor.is_some() {
                        let part = ring.get_or_insert_with(Sha256::new);
                        part.update(len);
                        part.update(b);
                    }
                }
                agf_render::OutdoorDigestChunk::Split { whole, near_len } => {
                    outdoor.update((whole.len() as u64).to_le_bytes());
                    outdoor.update(whole);
                    if let Some(near) = &mut near_outdoor {
                        let (near_b, ring_b) = whole.split_at(near_len);
                        near.update((near_b.len() as u64).to_le_bytes());
                        near.update(near_b);
                        let part = ring.get_or_insert_with(Sha256::new);
                        part.update((ring_b.len() as u64).to_le_bytes());
                        part.update(ring_b);
                    }
                }
            },
            &mut |i| imgs.push(Arc::clone(i)),
        );
        for i in &imgs {
            let d = memo.image(i);
            outdoor.update(d);
            if let Some(near) = &mut near_outdoor {
                near.update(d);
            }
        }
    }
    let mut layers = Sha256::new();
    for l in [&world.scatter, &world.trees] {
        let Some(l) = l else {
            layers.update([0]);
            continue;
        };
        for g in &l.groups {
            for m in &g.lods {
                layers.update(memo.mesh(m));
            }
            f32s(&mut layers, &g.switch_m);
            layers.update(g.fade_last_m.to_bits().to_le_bytes());
        }
        for it in &l.items {
            layers.update((it.group as u64).to_le_bytes());
            f32s(&mut layers, &it.model.to_cols_array());
            f32s(&mut layers, &it.pos.to_array());
            f32s(&mut layers, &it.tint);
        }
    }
    let mut buildings = Sha256::new();
    for b in &world.building_lods {
        buildings.update((b.shape as u64).to_le_bytes());
        for m in &b.lods {
            buildings.update(memo.mesh(m));
        }
        f32s(&mut buildings, &b.switch_m);
        f32s(&mut buildings, &b.center.to_array());
    }
    let lights = Sha256::digest(format!("{:?}", world.all_lights).as_bytes());
    let parts = [
        ("shapes", hex(&shapes.finalize())),
        ("outdoor", hex(&outdoor.finalize())),
        ("scatter_and_trees", hex(&layers.finalize())),
        ("building_lods", hex(&buildings.finalize())),
        ("lights", hex(&lights)),
    ];
    let mut all = Sha256::new();
    let near_outdoor = near_outdoor.map(|h| hex(&h.finalize()));
    let mut near = split.then(Sha256::new);
    for (k, d) in &parts {
        all.update(d.as_bytes());
        if let Some(near) = &mut near {
            let part = if *k == "outdoor" { near_outdoor.as_ref().unwrap() } else { d };
            near.update(part.as_bytes());
        }
    }
    let mut v = serde_json::Map::new();
    for (k, d) in parts {
        v.insert(k.into(), json!(d));
    }
    v.insert("shape_count".into(), json!(world.scene.shapes.len()));
    v.insert("instance_count".into(), json!(world.scatter.as_ref().map_or(0, |l| l.items.len()) + world.trees.as_ref().map_or(0, |l| l.items.len())));
    v.insert("meshes".into(), json!(memo.meshes.len()));
    v.insert("images".into(), json!(memo.images.len()));
    v.insert("all".into(), json!(hex(&all.finalize())));
    if let Some(near) = near {
        v.insert("near".into(), json!(hex(&near.finalize())));
        v.insert("near_outdoor".into(), json!(near_outdoor));
        v.insert("ring".into(), json!(ring.map(|h| hex(&h.finalize()))));
    }
    Value::Object(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use agf_core::mesh::{Part, Vertex};

    fn sample_mesh(weather: WeatherLayers, weather_masks: Option<Vec<[u8; 4]>>) -> Arc<Mesh> {
        Arc::new(Mesh {
            rig: None,
            bounds: [[0.0; 3], [1.0; 3]],
            parts: vec![Part {
                weather_masks,
                vertices: vec![Vertex {
                    tangent: [1.0, 0.0, 0.0, 1.0],
                    uv1: [0.0; 2],
                    joints: [0; 4],
                    weights: [1.0, 0.0, 0.0, 0.0],
                    position: [0.0; 3],
                    normal: [0.0, 1.0, 0.0],
                    uv: [0.0; 2],
                }],
                indices: vec![0, 0, 0],
                material: Material {
                    weather,
                    ..Material::default()
                },
            }],
            ..Default::default()
        })
    }

    #[test]
    fn default_off_weather_keeps_legacy_material_digest_and_non_default_changes_hash() {
        let default_mat = Material::default();
        let formatted = format!("{:?}", MaterialDigestDebug(&default_mat));
        assert!(
            !formatted.contains("weather") && !formatted.contains("base_triplanar_m"),
            "default-OFF material digest must not leak weather or base_triplanar_m fields: {formatted}"
        );
        let expected_default = format!(
            "Material {{ wind_sway: {:?}, maps: [None, None, None, None], uv_sets: {:?}, emissive: {:?}, normal_scale: {:?}, occlusion: {:?}, nearest: {:?}, base: {:?}, texture: None, cutoff: {:?}, blend: {:?}, double_sided: {:?}, unlit: {:?}, metallic: {:?}, roughness: {:?}, foliage: {:?}, impostor: {:?}, surface: {:?} }}",
            default_mat.wind_sway,
            default_mat.uv_sets,
            default_mat.emissive,
            default_mat.normal_scale,
            default_mat.occlusion,
            default_mat.nearest,
            default_mat.base,
            default_mat.cutoff,
            default_mat.blend,
            default_mat.double_sided,
            default_mat.unlit,
            default_mat.metallic,
            default_mat.roughness,
            default_mat.foliage,
            default_mat.impostor,
            SurfaceParamsDigest(&default_mat.surface),
        );
        assert_eq!(formatted, expected_default);

        let off = Memo::default().mesh(&sample_mesh(WeatherLayers::default(), None));
        let active_weather = WeatherLayers {
            moss: 0.4,
            ..WeatherLayers::default()
        };
        let on_weather = Memo::default().mesh(&sample_mesh(active_weather, None));
        assert_ne!(on_weather, off, "non-default weather layers must change mesh digest");

        let masks_a = Memo::default().mesh(&sample_mesh(
            WeatherLayers::default(),
            Some(vec![[10, 20, 30, 40]]),
        ));
        let masks_b = Memo::default().mesh(&sample_mesh(
            WeatherLayers::default(),
            Some(vec![[10, 20, 30, 41]]),
        ));
        assert_ne!(masks_a, off, "present weather_masks stream must change mesh digest");
        assert_ne!(masks_b, masks_a, "mutated weather_masks bytes must change mesh digest");
    }

    #[test]
    fn material_digest_preserves_legacy_format_and_hashes_base_triplanar_m() {
        let m = Material::default();
        assert_eq!(
            format!("{:?}", SurfaceParamsDigest(&m.surface)),
            "SurfaceParams { transmission: 0.0, transmission_color: [1.0, 1.0, 1.0], thickness: 0.5, mask: None, detail_normal: None, detail_tiling: 8.0, detail_strength: 1.0, specular_occlusion: false, gloss: 0.0, gloss_roughness: 0.08, gloss_variation: 0.0, gloss_noise_tiling: 24.0 }"
        );
        let default_debug = format!("{:?}", MaterialDigestDebug(&m));
        assert!(!default_debug.contains("base_triplanar_m"));
        assert!(!default_debug.contains("weather"));

        let mut projected = m.clone();
        projected.surface.base_triplanar_m = 4.0;
        assert_eq!(
            format!("{:?}", SurfaceParamsDigest(&projected.surface)),
            "SurfaceParams { transmission: 0.0, transmission_color: [1.0, 1.0, 1.0], thickness: 0.5, mask: None, detail_normal: None, detail_tiling: 8.0, detail_strength: 1.0, base_triplanar_m: 4.0, specular_occlusion: false, gloss: 0.0, gloss_roughness: 0.08, gloss_variation: 0.0, gloss_noise_tiling: 24.0 }",
            "non-zero base_triplanar_m with default detail flags must stay compatible with pre-S04 digest"
        );
        let projected_debug = format!("{:?}", MaterialDigestDebug(&projected));
        assert!(projected_debug.contains("base_triplanar_m: 4.0"));
        assert!(!projected_debug.contains("detail_albedo"));
        assert!(!projected_debug.contains("detail_triplanar"));
        assert!(!projected_debug.contains("weather"));

        let mut all_on = projected.clone();
        all_on.surface.detail_albedo = true;
        all_on.surface.detail_triplanar = true;
        assert_eq!(
            format!("{:?}", SurfaceParamsDigest(&all_on.surface)),
            format!("{:?}", all_on.surface),
            "when all opt-in SurfaceParams fields are active, adapter must match derived Debug format"
        );

        let hash_mat = |mat: &Material| -> [u8; 32] {
            let mut memo = Memo::default();
            let mut h = Sha256::new();
            memo.material(&mut h, mat);
            h.finalize().into()
        };
        assert_ne!(
            hash_mat(&projected),
            hash_mat(&m),
            "non-zero base_triplanar_m must change material digest"
        );
        let mut detail_albedo = m.clone();
        detail_albedo.surface.detail_albedo = true;
        assert_ne!(
            hash_mat(&detail_albedo),
            hash_mat(&m),
            "detail_albedo=true must change material digest"
        );
        let mut detail_tri = m.clone();
        detail_tri.surface.detail_triplanar = true;
        assert_ne!(
            hash_mat(&detail_tri),
            hash_mat(&m),
            "detail_triplanar=true must change material digest"
        );
    }

    #[test]
    fn season_fx_absent_and_runtime_morph_preserve_world_geometry_digest() -> anyhow::Result<()> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/worlds");
        let desc = agf_assets::world::load_world(&dir.join("minimal.world.json"))?;
        assert!(desc.season_fx.is_none());
        let mut bundle = crate::world_builder::build_world_in(desc, None, &dir)?;
        assert!(!bundle.world.season.active);
        assert_eq!(bundle.world.season.gpu_words(), ([0.0; 4], [0.0; 4]));
        let off = world_digest(&bundle.world);
        bundle.world.set_season(agf_core::season::Season::Winter);
        assert!(bundle.world.season.active);
        let winter = world_digest(&bundle.world);
        assert_eq!(
            off["all"], winter["all"],
            "runtime season morphing must require zero mesh/terrain rebuilds"
        );
        Ok(())
    }

    #[test]
    fn default_mesh_budget_metadata_preserves_digest_and_non_default_changes_hash() {
        let base = sample_mesh(WeatherLayers::default(), None);
        assert!(base.has_default_budget_meta());
        let mut memo = Memo::default();
        let h_base = memo.mesh(&base);

        let mut no_shadow = Arc::new(Mesh {
            rig: None,
            bounds: base.bounds,
            parts: base
                .parts
                .iter()
                .map(|p| Part {
                    weather_masks: p.weather_masks.clone(),
                    vertices: p.vertices.clone(),
                    indices: p.indices.clone(),
                    material: p.material.clone(),
                })
                .collect(),
            casts_shadow: false,
            shadow_lod: None,
            asset_category: None,
        });
        assert_ne!(
            Memo::default().mesh(&no_shadow),
            h_base,
            "casts_shadow=false must change mesh digest"
        );

        Arc::get_mut(&mut no_shadow).unwrap().casts_shadow = true;
        Arc::get_mut(&mut no_shadow).unwrap().shadow_lod = Some(2);
        assert_ne!(
            Memo::default().mesh(&no_shadow),
            h_base,
            "shadow_lod=Some(2) must change mesh digest"
        );

        Arc::get_mut(&mut no_shadow).unwrap().shadow_lod = None;
        Arc::get_mut(&mut no_shadow).unwrap().asset_category =
            Some(agf_core::mesh::AssetCategory::SmallProp);
        assert_ne!(
            Memo::default().mesh(&no_shadow),
            h_base,
            "asset_category=Some(...) must change mesh digest"
        );

        Arc::get_mut(&mut no_shadow).unwrap().asset_category = None;
        assert_eq!(
            Memo::default().mesh(&no_shadow),
            h_base,
            "restoring defaults must restore exact legacy mesh digest"
        );
    }
}
