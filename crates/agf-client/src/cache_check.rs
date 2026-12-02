//! Byte-for-byte value comparison, field-level diff diagnostics, and checked cache insertion for
//! asset/scatter caches.
//!
//! A second insert for the same cache key must never silently mask a missed input or a
//! non-deterministic build: in debug and test builds (`#[cfg(any(debug_assertions, test))]`),
//! [`insert_checked`] compares the new value against the existing cached value byte-for-byte and
//! panics with the cache key and exact differing field on any mismatch.
use crate::tree_species::{Species, SpeciesVariant, TreeLod};
use agf_assets::tree_growth::TreeStats;
use agf_core::mesh::{Image, Material, Mesh, Part, SurfaceParams, Vertex};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, Mutex},
};

pub fn canonical_path(p: &Path) -> String {
    std::fs::canonicalize(p)
        .unwrap_or_else(|_| p.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

pub fn diff_f32(path: &str, a: f32, b: f32) -> Option<String> {
    if a.to_bits() != b.to_bits() {
        Some(format!(
            "{path}: {a:?} (0x{:08x}) != {b:?} (0x{:08x})",
            a.to_bits(),
            b.to_bits()
        ))
    } else {
        None
    }
}

fn diff_f32_slice(path: &str, a: &[f32], b: &[f32]) -> Option<String> {
    if a.len() != b.len() {
        return Some(format!("{path}.len: {} != {}", a.len(), b.len()));
    }
    for (i, (&x, &y)) in a.iter().zip(b.iter()).enumerate() {
        if let Some(d) = diff_f32(&format!("{path}[{i}]"), x, y) {
            return Some(d);
        }
    }
    None
}

pub fn diff_image(path: &str, a: &Image, b: &Image) -> Option<String> {
    let Image { width: aw, height: ah, rgba: argba } = a;
    let Image { width: bw, height: bh, rgba: brgba } = b;
    if aw != bw || ah != bh {
        return Some(format!("{path}.dims: {aw}x{ah} != {bw}x{bh}"));
    }
    if argba.len() != brgba.len() {
        return Some(format!("{path}.rgba.len: {} != {}", argba.len(), brgba.len()));
    }
    if let Some((idx, (&x, &y))) = argba.iter().zip(brgba.iter()).enumerate().find(|(_, (x, y))| x != y) {
        let px = idx / 4;
        let ch = idx % 4;
        let w = (*aw).max(1) as usize;
        return Some(format!(
            "{path}.rgba[{idx}] (px=({}, {}), ch={ch}): {x} != {y}",
            px % w,
            px / w
        ));
    }
    None
}

pub fn diff_opt_image(path: &str, a: &Option<Arc<Image>>, b: &Option<Arc<Image>>) -> Option<String> {
    match (a, b) {
        (None, None) => None,
        (Some(ia), Some(ib)) => {
            if Arc::ptr_eq(ia, ib) {
                None
            } else {
                diff_image(path, ia, ib)
            }
        }
        (Some(_), None) => Some(format!("{path}: Some(...) != None")),
        (None, Some(_)) => Some(format!("{path}: None != Some(...)")),
    }
}

pub fn diff_surface_params(path: &str, a: &SurfaceParams, b: &SurfaceParams) -> Option<String> {
    let SurfaceParams {
        transmission: at,
        transmission_color: atc,
        thickness: ath,
        mask: am,
        detail_normal: adn,
        detail_tiling: adt,
        detail_strength: ads,
        base_triplanar_m: abtm,
        detail_albedo: ada,
        detail_triplanar: adp,
        specular_occlusion: aso,
        gloss: ag,
        gloss_roughness: agr,
        gloss_variation: agv,
        gloss_noise_tiling: agnt,
    } = a;
    let SurfaceParams {
        transmission: bt,
        transmission_color: btc,
        thickness: bth,
        mask: bm,
        detail_normal: bdn,
        detail_tiling: bdt,
        detail_strength: bds,
        base_triplanar_m: bbtm,
        detail_albedo: bda,
        detail_triplanar: bdp,
        specular_occlusion: bso,
        gloss: bg,
        gloss_roughness: bgr,
        gloss_variation: bgv,
        gloss_noise_tiling: bgnt,
    } = b;
    if let Some(d) = diff_f32(&format!("{path}.transmission"), *at, *bt) {
        return Some(d);
    }
    if let Some(d) = diff_f32_slice(&format!("{path}.transmission_color"), atc, btc) {
        return Some(d);
    }
    if let Some(d) = diff_f32(&format!("{path}.thickness"), *ath, *bth) {
        return Some(d);
    }
    if let Some(d) = diff_opt_image(&format!("{path}.mask"), am, bm) {
        return Some(d);
    }
    if let Some(d) = diff_opt_image(&format!("{path}.detail_normal"), adn, bdn) {
        return Some(d);
    }
    if let Some(d) = diff_f32(&format!("{path}.detail_tiling"), *adt, *bdt) {
        return Some(d);
    }
    if let Some(d) = diff_f32(&format!("{path}.detail_strength"), *ads, *bds) {
        return Some(d);
    }
    if let Some(d) = diff_f32(&format!("{path}.base_triplanar_m"), *abtm, *bbtm) {
        return Some(d);
    }
    if ada != bda {
        return Some(format!("{path}.detail_albedo: {ada} != {bda}"));
    }
    if adp != bdp {
        return Some(format!("{path}.detail_triplanar: {adp} != {bdp}"));
    }
    if aso != bso {
        return Some(format!("{path}.specular_occlusion: {aso} != {bso}"));
    }
    if let Some(d) = diff_f32(&format!("{path}.gloss"), *ag, *bg) {
        return Some(d);
    }
    if let Some(d) = diff_f32(&format!("{path}.gloss_roughness"), *agr, *bgr) {
        return Some(d);
    }
    if let Some(d) = diff_f32(&format!("{path}.gloss_variation"), *agv, *bgv) {
        return Some(d);
    }
    diff_f32(&format!("{path}.gloss_noise_tiling"), *agnt, *bgnt)
}

pub fn diff_material(path: &str, a: &Material, b: &Material) -> Option<String> {
    let Material {
        maps: amaps,
        uv_sets: auvs,
        emissive: aem,
        normal_scale: ans,
        occlusion: aocc,
        nearest: anear,
        base: abase,
        texture: atex,
        cutoff: acut,
        blend: ablend,
        double_sided: ads,
        unlit: aunlit,
        metallic: amet,
        roughness: arough,
        foliage: afol,
        impostor: aimp,
        surface: asurf,
        weather: aweather,
        wind_sway: awind,
    } = a;
    let Material {
        maps: bmaps,
        uv_sets: buvs,
        emissive: bem,
        normal_scale: bns,
        occlusion: bocc,
        nearest: bnear,
        base: bbase,
        texture: btex,
        cutoff: bcut,
        blend: bblend,
        double_sided: bds,
        unlit: bunlit,
        metallic: bmet,
        roughness: brough,
        foliage: bfol,
        impostor: bimp,
        surface: bsurf,
        weather: bweather,
        wind_sway: bwind,
    } = b;
    if let Some(d) = diff_opt_image(&format!("{path}.texture"), atex, btex) {
        return Some(d);
    }
    for i in 0..4 {
        if let Some(d) = diff_opt_image(&format!("{path}.maps[{i}]"), &amaps[i], &bmaps[i]) {
            return Some(d);
        }
    }
    if auvs != buvs {
        return Some(format!("{path}.uv_sets: {auvs:?} != {buvs:?}"));
    }
    if let Some(d) = diff_f32_slice(&format!("{path}.emissive"), aem, bem) {
        return Some(d);
    }
    if let Some(d) = diff_f32(&format!("{path}.normal_scale"), *ans, *bns) {
        return Some(d);
    }
    if let Some(d) = diff_f32(&format!("{path}.occlusion"), *aocc, *bocc) {
        return Some(d);
    }
    if anear != bnear {
        return Some(format!("{path}.nearest: {anear} != {bnear}"));
    }
    if let Some(d) = diff_f32_slice(&format!("{path}.base"), abase, bbase) {
        return Some(d);
    }
    if let Some(d) = diff_f32(&format!("{path}.cutoff"), *acut, *bcut) {
        return Some(d);
    }
    if ablend != bblend {
        return Some(format!("{path}.blend: {ablend} != {bblend}"));
    }
    if ads != bds {
        return Some(format!("{path}.double_sided: {ads} != {bds}"));
    }
    if aunlit != bunlit {
        return Some(format!("{path}.unlit: {aunlit} != {bunlit}"));
    }
    if let Some(d) = diff_f32(&format!("{path}.metallic"), *amet, *bmet) {
        return Some(d);
    }
    if let Some(d) = diff_f32(&format!("{path}.roughness"), *arough, *brough) {
        return Some(d);
    }
    if afol != bfol {
        return Some(format!("{path}.foliage: {afol} != {bfol}"));
    }
    if aimp != bimp {
        return Some(format!("{path}.impostor: {aimp} != {bimp}"));
    }
    if awind != bwind {
        return Some(format!("{path}.wind_sway: {awind:?} != {bwind:?}"));
    }
    if aweather != bweather {
        return Some(format!("{path}.weather: {aweather:?} != {bweather:?}"));
    }
    diff_surface_params(&format!("{path}.surface"), asurf, bsurf)
}

pub fn diff_vertex(path: &str, a: &Vertex, b: &Vertex) -> Option<String> {
    let Vertex {
        tangent: at,
        uv1: auv1,
        joints: aj,
        weights: aw,
        position: ap,
        normal: an,
        uv: auv,
    } = a;
    let Vertex {
        tangent: bt,
        uv1: buv1,
        joints: bj,
        weights: bw,
        position: bp,
        normal: bn,
        uv: buv,
    } = b;
    if let Some(d) = diff_f32_slice(&format!("{path}.position"), ap, bp) {
        return Some(d);
    }
    if let Some(d) = diff_f32_slice(&format!("{path}.normal"), an, bn) {
        return Some(d);
    }
    if let Some(d) = diff_f32_slice(&format!("{path}.uv"), auv, buv) {
        return Some(d);
    }
    if let Some(d) = diff_f32_slice(&format!("{path}.tangent"), at, bt) {
        return Some(d);
    }
    if let Some(d) = diff_f32_slice(&format!("{path}.uv1"), auv1, buv1) {
        return Some(d);
    }
    if aj != bj {
        return Some(format!("{path}.joints: {aj:?} != {bj:?}"));
    }
    diff_f32_slice(&format!("{path}.weights"), aw, bw)
}

pub fn diff_mesh(path: &str, a: &Mesh, b: &Mesh) -> Option<String> {
    let Mesh {
        rig: arig,
        parts: aparts,
        bounds: abounds,
        casts_shadow: acs,
        shadow_lod: asl,
        asset_category: acat,
    } = a;
    let Mesh {
        rig: brig,
        parts: bparts,
        bounds: bbounds,
        casts_shadow: bcs,
        shadow_lod: bsl,
        asset_category: bcat,
    } = b;
    if acs != bcs {
        return Some(format!("{path}.casts_shadow: {acs} != {bcs}"));
    }
    if asl != bsl {
        return Some(format!("{path}.shadow_lod: {asl:?} != {bsl:?}"));
    }
    if acat != bcat {
        return Some(format!("{path}.asset_category: {acat:?} != {bcat:?}"));
    }
    for k in 0..2 {
        if let Some(d) = diff_f32_slice(&format!("{path}.bounds[{k}]"), &abounds[k], &bbounds[k]) {
            return Some(d);
        }
    }
    let arig_dbg = format!("{arig:?}");
    let brig_dbg = format!("{brig:?}");
    if arig_dbg != brig_dbg {
        return Some(format!("{path}.rig differs"));
    }
    if aparts.len() != bparts.len() {
        return Some(format!("{path}.parts.len: {} != {}", aparts.len(), bparts.len()));
    }
    for (pi, (pa, pb)) in aparts.iter().zip(bparts.iter()).enumerate() {
        let Part { weather_masks: aw, vertices: av, indices: ai, material: am } = pa;
        let Part { weather_masks: bw, vertices: bv, indices: bi, material: bm } = pb;
        if av.len() != bv.len() {
            return Some(format!("{path}.parts[{pi}].vertices.len: {} != {}", av.len(), bv.len()));
        }
        for (vi, (va, vb)) in av.iter().zip(bv.iter()).enumerate() {
            if let Some(d) = diff_vertex(&format!("{path}.parts[{pi}].vertices[{vi}]"), va, vb) {
                return Some(d);
            }
        }
        if ai != bi {
            let first = ai
                .iter()
                .zip(bi.iter())
                .enumerate()
                .find(|(_, (x, y))| x != y)
                .map(|(idx, (x, y))| format!("index[{idx}]: {x} != {y}"))
                .unwrap_or_else(|| format!("len {} != {}", ai.len(), bi.len()));
            return Some(format!("{path}.parts[{pi}].indices: {first}"));
        }
        match (aw, bw) {
            (Some(a), Some(b)) => {
                if a.len() != b.len() {
                    return Some(format!(
                        "{path}.parts[{pi}].weather_masks.len: {} != {}", a.len(), b.len()
                    ));
                }
                if let Some((vi, (x, y))) = a.iter().zip(b).enumerate().find(|(_, (x, y))| x != y) {
                    return Some(format!("{path}.parts[{pi}].weather_masks[{vi}]: {x:?} != {y:?}"));
                }
            }
            _ if aw.is_some() != bw.is_some() => {
                return Some(format!("{path}.parts[{pi}].weather_masks presence differs"));
            }
            _ => {}
        }
        if let Some(d) = diff_material(&format!("{path}.parts[{pi}].material"), am, bm) {
            return Some(d);
        }
    }
    None
}

pub fn diff_mesh_vec(path: &str, a: &[Arc<Mesh>], b: &[Arc<Mesh>]) -> Option<String> {
    if a.len() != b.len() {
        return Some(format!("{path}.len: {} != {}", a.len(), b.len()));
    }
    for (i, (ma, mb)) in a.iter().zip(b.iter()).enumerate() {
        if Arc::ptr_eq(ma, mb) {
            continue;
        }
        if let Some(d) = diff_mesh(&format!("{path}[{i}]"), ma, mb) {
            return Some(d);
        }
    }
    None
}

pub fn diff_grass_groups(path: &str, a: &[(Arc<Mesh>, f32)], b: &[(Arc<Mesh>, f32)]) -> Option<String> {
    if a.len() != b.len() {
        return Some(format!("{path}.len: {} != {}", a.len(), b.len()));
    }
    for (i, ((ma, fa), (mb, fb))) in a.iter().zip(b.iter()).enumerate() {
        if let Some(d) = diff_f32(&format!("{path}[{i}].footprint"), *fa, *fb) {
            return Some(d);
        }
        if !Arc::ptr_eq(ma, mb)
            && let Some(d) = diff_mesh(&format!("{path}[{i}].mesh"), ma, mb)
        {
            return Some(d);
        }
    }
    None
}

fn diff_tree_lod(path: &str, a: &TreeLod, b: &TreeLod) -> Option<String> {
    let TreeLod {
        distances_m: ad,
        cull_m: ac,
        fade_m: af,
        impostor: ai,
    } = a;
    let TreeLod {
        distances_m: bd,
        cull_m: bc,
        fade_m: bf,
        impostor: bi,
    } = b;
    if let Some(d) = diff_f32_slice(&format!("{path}.distances_m"), ad, bd) {
        return Some(d);
    }
    if let Some(d) = diff_f32(&format!("{path}.cull_m"), *ac, *bc) {
        return Some(d);
    }
    if let Some(d) = diff_f32(&format!("{path}.fade_m"), *af, *bf) {
        return Some(d);
    }
    if ai.frames != bi.frames {
        return Some(format!("{path}.impostor.frames: {} != {}", ai.frames, bi.frames));
    }
    if ai.frame_px != bi.frame_px {
        return Some(format!("{path}.impostor.frame_px: {} != {}", ai.frame_px, bi.frame_px));
    }
    None
}

fn diff_tree_stats(path: &str, a: &TreeStats, b: &TreeStats) -> Option<String> {
    let TreeStats {
        nodes: an,
        tips: at,
        cards: ac,
        bark_triangles: ab,
        leaf_triangles: al,
    } = a;
    let TreeStats {
        nodes: bn,
        tips: bt,
        cards: bc,
        bark_triangles: bb,
        leaf_triangles: bl,
    } = b;
    if an != bn {
        return Some(format!("{path}.nodes: {an} != {bn}"));
    }
    if at != bt {
        return Some(format!("{path}.tips: {at} != {bt}"));
    }
    if ac != bc {
        return Some(format!("{path}.cards: {ac} != {bc}"));
    }
    if ab != bb {
        return Some(format!("{path}.bark_triangles: {ab} != {bb}"));
    }
    if al != bl {
        return Some(format!("{path}.leaf_triangles: {al} != {bl}"));
    }
    None
}

/// Byte-for-byte comparison of every deterministic field of [`Species`] (excluding wall-clock
/// telemetry `build_ms`, `bake_ms`, and `impostor_cached`).
pub fn diff_species(path: &str, a: &Species, b: &Species) -> Option<String> {
    let Species {
        id: aid,
        params: aparams,
        variants: avars,
        lod: alod,
        build_ms: _,
        bake_ms: _,
    } = a;
    let Species {
        id: bid,
        params: bparams,
        variants: bvars,
        lod: blod,
        build_ms: _,
        bake_ms: _,
    } = b;
    if aid != bid {
        return Some(format!("{path}.id: {aid:?} != {bid:?}"));
    }
    let aj = serde_json::to_string(aparams).unwrap_or_default();
    let bj = serde_json::to_string(bparams).unwrap_or_default();
    if aj != bj {
        return Some(format!("{path}.params: {aj} != {bj}"));
    }
    if let Some(d) = diff_tree_lod(&format!("{path}.lod"), alod, blod) {
        return Some(d);
    }
    if avars.len() != bvars.len() {
        return Some(format!("{path}.variants.len: {} != {}", avars.len(), bvars.len()));
    }
    for (vi, (va, vb)) in avars.iter().zip(bvars.iter()).enumerate() {
        let SpeciesVariant {
            lods: alods,
            stats: astats,
            seed: aseed,
            impostor_cached: _,
        } = va;
        let SpeciesVariant {
            lods: blods,
            stats: bstats,
            seed: bseed,
            impostor_cached: _,
        } = vb;
        if aseed != bseed {
            return Some(format!("{path}.variants[{vi}].seed: {aseed} != {bseed}"));
        }
        for si in 0..3 {
            if let Some(d) = diff_tree_stats(&format!("{path}.variants[{vi}].stats[{si}]"), &astats[si], &bstats[si]) {
                return Some(d);
            }
        }
        if let Some(d) = diff_mesh_vec(&format!("{path}.variants[{vi}].lods"), alods, blods) {
            return Some(d);
        }
    }
    None
}

/// Content SHA-256 of a [`Mesh`] (geometry, rig, bounds, materials, and texture RGBA pixels).
pub fn mesh_content_hash(mesh: &Mesh) -> [u8; 32] {
    fn f32s(h: &mut Sha256, v: &[f32]) {
        for x in v {
            h.update(x.to_bits().to_le_bytes());
        }
    }
    fn opt_img(h: &mut Sha256, img: &Option<Arc<Image>>) {
        match img {
            Some(i) => {
                h.update([1]);
                h.update(i.width.to_le_bytes());
                h.update(i.height.to_le_bytes());
                h.update(&i.rgba);
            }
            None => h.update([0]),
        }
    }
    let mut h = Sha256::new();
    for b in &mesh.bounds {
        f32s(&mut h, b);
    }
    h.update(format!("{:?}", mesh.rig).as_bytes());
    h.update((mesh.parts.len() as u64).to_le_bytes());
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
        let m = &p.material;
        opt_img(&mut h, &m.texture);
        for map in &m.maps {
            opt_img(&mut h, map);
        }
        opt_img(&mut h, &m.surface.mask);
        opt_img(&mut h, &m.surface.detail_normal);
        h.update(m.uv_sets);
        f32s(&mut h, &m.emissive);
        f32s(&mut h, &[m.normal_scale, m.occlusion, m.cutoff, m.metallic, m.roughness]);
        f32s(&mut h, &m.base);
        h.update([
            u8::from(m.nearest),
            u8::from(m.blend),
            u8::from(m.double_sided),
            u8::from(m.unlit),
            u8::from(m.foliage),
            u8::from(m.surface.specular_occlusion),
            u8::from(m.surface.detail_albedo),
            u8::from(m.surface.detail_triplanar),
        ]);
        h.update(m.impostor.to_le_bytes());
        f32s(&mut h, &[
            m.surface.transmission,
            m.surface.thickness,
            m.surface.detail_tiling,
            m.surface.detail_strength,
            m.surface.gloss,
            m.surface.gloss_roughness,
            m.surface.gloss_variation,
            m.surface.gloss_noise_tiling,
        ]);
        f32s(&mut h, &m.surface.transmission_color);
        if let Some(masks) = &p.weather_masks {
            h.update(b"agf/weather-mask-stream");
            h.update((masks.len() as u64).to_le_bytes());
            for mask in masks {
                h.update(mask);
            }
        }
        // Include the metadata that interprets the mask channels and its version.
        if m.weather != Default::default() {
            h.update(b"agf/weather-material");
            h.update(agf_assets::weather_masks::BAKE_VERSION.to_le_bytes());
            let metadata = serde_json::to_vec(&m.weather).expect("serialize weather material");
            h.update((metadata.len() as u64).to_le_bytes());
            h.update(metadata);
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
    h.finalize().into()
}

/// Insert `value` under `key` in `cache`. In debug and test builds, if `key` is already present,
/// assert byte-for-byte equality via `diff` and panic with the key and differing field on any
/// mismatch. The mutex guard is dropped before panicking so `catch_unwind` tests cannot poison
/// the shared process cache.
pub fn insert_checked<V: Clone>(
    cache: &Mutex<HashMap<String, V>>,
    cache_name: &str,
    key: String,
    value: V,
    diff: impl FnOnce(&V, &V) -> Option<String>,
) -> V {
    let mut map = cache.lock().unwrap();
    #[cfg(any(debug_assertions, test))]
    if let Some(mismatch) = map.get(&key).and_then(|existing| diff(existing, &value)) {
        drop(map);
        panic!(
            "{cache_name}: duplicate cache insert for identical key produced a different value!\nkey: {key}\ndiff: {mismatch}"
        );
    }
    #[cfg(not(any(debug_assertions, test)))]
    let _ = (cache_name, diff);
    map.insert(key, value.clone());
    value
}

#[cfg(test)]
mod tests {
    use super::*;
    use agf_assets::weather_masks::{BakeOptions, bake};

    #[test]
    fn weather_mask_output_changes_the_mesh_content_hash() {
        let mut mesh = Mesh {
            bounds: [[0.0; 3], [1.0; 3]],
            rig: None,
            parts: vec![Part {
                weather_masks: None,
                vertices: [[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]
                    .into_iter()
                    .map(|position| Vertex {
                        position,
                        normal: [0.0, 0.0, 1.0],
                        uv: [0.0; 2],
                        tangent: [1.0, 0.0, 0.0, 1.0],
                        uv1: [0.0; 2],
                        joints: [0; 4],
                        weights: [0.0; 4],
                    })
                    .collect(),
                indices: vec![0, 1, 2],
                material: Material::default(),
            }],
            ..Default::default()
        };
        let unbaked = mesh_content_hash(&mesh);
        assert!(bake(&mut mesh, BakeOptions::default()).is_some());
        let baked = mesh_content_hash(&mesh);
        assert_ne!(unbaked, baked);

        mesh.parts[0].material.weather.masks = false;
        assert_ne!(baked, mesh_content_hash(&mesh), "same RGBA, different mask meaning");
        mesh.parts[0].material.weather.masks = true;
        let reference_height = mesh.parts[0].material.weather.masks_height_ref_m;
        mesh.parts[0].material.weather.masks_height_ref_m += 1.0;
        assert_ne!(baked, mesh_content_hash(&mesh), "same RGBA, different mask height");
        mesh.parts[0].material.weather.masks_height_ref_m = reference_height;
        assert_eq!(baked, mesh_content_hash(&mesh));

        let part = &mesh.parts[0];
        let original = Mesh {
            bounds: mesh.bounds,
            rig: None,
            parts: vec![Part {
                weather_masks: part.weather_masks.clone(),
                vertices: part.vertices.clone(),
                indices: part.indices.clone(),
                material: part.material.clone(),
            }],
            ..Default::default()
        };
        assert_eq!(diff_mesh("mesh", &original, &mesh), None);
        mesh.parts[0].weather_masks.as_mut().unwrap()[0][3] ^= 128;
        assert_ne!(baked, mesh_content_hash(&mesh), "same metadata, different baked RGBA");
        assert!(diff_mesh("mesh", &original, &mesh).unwrap().starts_with("mesh.parts[0].weather_masks[0]:"));
        mesh.parts[0].weather_masks.as_mut().unwrap().pop();
        assert_eq!(diff_mesh("mesh", &original, &mesh).as_deref(), Some("mesh.parts[0].weather_masks.len: 3 != 2"));
        mesh.parts[0].weather_masks = None;
        assert_eq!(diff_mesh("mesh", &original, &mesh).as_deref(), Some("mesh.parts[0].weather_masks presence differs"));
    }
}
