//! glTF 2.0 writer for processed assets: one `.gltf` + one `.bin` + external textures; one root
//! node per (variant, LOD) named `<variant>_lod<i>`, every primitive with POSITION, NORMAL,
//! TEXCOORD_0, TEXCOORD_1 and u32 indices.
use crate::reduce::Geo;
use serde_json::{Value, json};

pub struct OutMaterial {
    pub name: String,
    pub base_color: String,
    pub normal: Option<String>,
    pub metal_rough: Option<String>,
    pub cutout: bool,
    pub double_sided: bool,
}

pub struct OutNode {
    pub name: String,
    /// (material index, geometry)
    pub prims: Vec<(usize, Geo)>,
}

pub fn write(name: &str, materials: &[OutMaterial], nodes: &[OutNode]) -> (Value, Vec<u8>) {
    // Only materials some primitive uses are written (and only their textures referenced).
    let mut used: Vec<usize> = nodes.iter().flat_map(|n| n.prims.iter().filter(|(_, g)| !g.idx.is_empty()).map(|(m, _)| *m)).collect();
    used.sort_unstable();
    used.dedup();
    let remap = |m: usize| used.iter().position(|u| *u == m).unwrap();
    let mut bin: Vec<u8> = Vec::new();
    let mut views = Vec::new();
    let mut accessors = Vec::new();
    let mut push = |bin: &mut Vec<u8>, bytes: Vec<u8>, target: u32| -> usize {
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        views.push(json!({"buffer": 0, "byteOffset": bin.len(), "byteLength": bytes.len(), "target": target}));
        bin.extend_from_slice(&bytes);
        views.len() - 1
    };
    let mut meshes = Vec::new();
    let mut gnodes = Vec::new();
    for n in nodes {
        let mut prims = Vec::new();
        for (mi, g) in &n.prims {
            if g.idx.is_empty() {
                continue;
            }
            let f32s = |v: &mut Vec<u8>, xs: &[f32]| xs.iter().for_each(|x| v.extend_from_slice(&x.to_le_bytes()));
            let mut pos = Vec::new();
            let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
            for p in &g.pos {
                let a = p.to_array();
                f32s(&mut pos, &a);
                for k in 0..3 {
                    lo[k] = lo[k].min(a[k]);
                    hi[k] = hi[k].max(a[k]);
                }
            }
            let mut nrm = Vec::new();
            g.nrm.iter().for_each(|n| f32s(&mut nrm, &n.to_array()));
            let mut uv = Vec::new();
            g.uv.iter().for_each(|t| f32s(&mut uv, t));
            let mut uv1 = Vec::new();
            if g.uv1.len() == g.pos.len() {
                g.uv1.iter().for_each(|t| f32s(&mut uv1, t));
            } else {
                g.pos.iter().for_each(|_| f32s(&mut uv1, &[1.0, 0.0]));
            }
            let mut idx = Vec::new();
            g.idx.iter().for_each(|i| idx.extend_from_slice(&i.to_le_bytes()));
            let count = g.pos.len();
            let mut acc = |view: usize, ty: &str, ct: u32, count: usize, extra: Value| {
                let mut a = json!({"bufferView": view, "componentType": ct, "count": count, "type": ty});
                if let Value::Object(e) = extra {
                    a.as_object_mut().unwrap().extend(e);
                }
                accessors.push(a);
                accessors.len() - 1
            };
            let vp = push(&mut bin, pos, 34962);
            let ap = acc(vp, "VEC3", 5126, count, json!({"min": lo, "max": hi}));
            let vn = push(&mut bin, nrm, 34962);
            let an = acc(vn, "VEC3", 5126, count, json!({}));
            let vt = push(&mut bin, uv, 34962);
            let at = acc(vt, "VEC2", 5126, count, json!({}));
            let v1 = push(&mut bin, uv1, 34962);
            let a1 = acc(v1, "VEC2", 5126, count, json!({}));
            let vi = push(&mut bin, idx, 34963);
            let ai = acc(vi, "SCALAR", 5125, g.idx.len(), json!({}));
            prims.push(json!({"attributes": {"POSITION": ap, "NORMAL": an, "TEXCOORD_0": at, "TEXCOORD_1": a1}, "indices": ai, "material": remap(*mi), "mode": 4}));
        }
        meshes.push(json!({"name": n.name, "primitives": prims}));
        gnodes.push(json!({"name": n.name, "mesh": meshes.len() - 1}));
    }
    let mut images: Vec<String> = Vec::new();
    let mut tex = |uri: &str| -> usize {
        match images.iter().position(|u| u == uri) {
            Some(i) => i,
            None => {
                images.push(uri.to_owned());
                images.len() - 1
            }
        }
    };
    let mats: Vec<Value> = used
        .iter()
        .map(|&i| &materials[i])
        .map(|m| {
            let mut pbr = json!({"baseColorTexture": {"index": tex(&m.base_color)}, "metallicFactor": 0.0, "roughnessFactor": 1.0});
            if let Some(mr) = &m.metal_rough {
                pbr["metallicRoughnessTexture"] = json!({"index": tex(mr)});
                pbr["metallicFactor"] = json!(1.0);
            }
            let mut v = json!({"name": m.name, "pbrMetallicRoughness": pbr, "doubleSided": m.double_sided});
            if let Some(n) = &m.normal {
                v["normalTexture"] = json!({"index": tex(n)});
            }
            if m.cutout {
                v["alphaMode"] = json!("MASK");
                v["alphaCutoff"] = json!(0.5);
            }
            v
        })
        .collect();
    let doc = json!({
        "asset": {"version": "2.0", "generator": "rge asset-import 0.1"},
        "scene": 0,
        "scenes": [{"nodes": (0..gnodes.len()).collect::<Vec<_>>()}],
        "nodes": gnodes,
        "meshes": meshes,
        "materials": mats,
        "samplers": [{"magFilter": 9729, "minFilter": 9987, "wrapS": 10497, "wrapT": 10497}],
        "textures": (0..images.len()).map(|i| json!({"source": i, "sampler": 0})).collect::<Vec<_>>(),
        "images": images.iter().map(|u| json!({"uri": u})).collect::<Vec<_>>(),
        "buffers": [{"uri": format!("{name}.bin"), "byteLength": bin.len()}],
        "bufferViews": views,
        "accessors": accessors,
    });
    (doc, bin)
}
