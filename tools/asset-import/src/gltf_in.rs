//! Minimal streaming-free glTF 2.0 reader for large scans: root nodes (variants), primitives with
//! positions / normals / UVs / indices in the root node's frame (root translation dropped so
//! every variant sits at its own origin), and per-material texture URIs with
//! `KHR_texture_transform` baked into the UVs.
use anyhow::{Context, Result, bail, ensure};
use glam::{Mat4, Quat, Vec3};
use serde_json::Value;

#[derive(Clone, Debug, Default)]
pub struct MaterialIn {
    pub name: String,
    /// `OPAQUE`, `MASK`, `BLEND`.
    pub alpha_mode: String,
    pub double_sided: bool,
    pub base_color: Option<String>,
    pub normal: Option<String>,
    /// Metallic-roughness (Poly Haven: ARM packed) texture.
    pub metal_rough: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Prim {
    pub material: usize,
    pub pos: Vec<Vec3>,
    pub nrm: Vec<Vec3>,
    pub uv: Vec<[f32; 2]>,
    pub idx: Vec<u32>,
}

#[derive(Clone, Debug)]
pub struct VariantIn {
    pub name: String,
    pub prims: Vec<Prim>,
}

pub struct GltfIn {
    pub materials: Vec<MaterialIn>,
    pub variants: Vec<VariantIn>,
    pub extensions_used: Vec<String>,
}

fn f32s(v: &Value) -> Vec<f32> {
    v.as_array().map(|a| a.iter().filter_map(Value::as_f64).map(|x| x as f32).collect()).unwrap_or_default()
}

struct Acc<'a> {
    data: &'a [u8],
    count: usize,
    comps: usize,
    ctype: u64,
    stride: usize,
    normalized: bool,
}

fn accessor<'a>(doc: &Value, bin: &'a [u8], i: usize) -> Result<Acc<'a>> {
    let a = &doc["accessors"][i];
    let comps = match a["type"].as_str() {
        Some("SCALAR") => 1,
        Some("VEC2") => 2,
        Some("VEC3") => 3,
        Some("VEC4") => 4,
        t => bail!("accessor {i}: unsupported type {t:?}"),
    };
    ensure!(a.get("sparse").is_none(), "accessor {i}: sparse accessors unsupported");
    let ctype = a["componentType"].as_u64().context("componentType")?;
    let csize = match ctype {
        5120 | 5121 => 1,
        5122 | 5123 => 2,
        5125 | 5126 => 4,
        _ => bail!("accessor {i}: component type {ctype}"),
    };
    let count = a["count"].as_u64().context("count")? as usize;
    let bv = &doc["bufferViews"][a["bufferView"].as_u64().context("bufferView")? as usize];
    ensure!(bv["buffer"].as_u64() == Some(0), "only buffer 0 supported");
    let off = bv["byteOffset"].as_u64().unwrap_or(0) as usize + a["byteOffset"].as_u64().unwrap_or(0) as usize;
    let stride = bv["byteStride"].as_u64().map(|s| s as usize).unwrap_or(comps * csize);
    let end = off + stride * count.saturating_sub(1) + comps * csize;
    ensure!(end <= bin.len(), "accessor {i} out of buffer range");
    Ok(Acc { data: &bin[off..end.max(off)], count, comps, ctype, stride, normalized: a["normalized"].as_bool().unwrap_or(false) })
}

impl Acc<'_> {
    fn get(&self, e: usize, c: usize) -> f32 {
        let o = e * self.stride;
        let rd = |n: usize| &self.data[o + c * n..o + c * n + n];
        match self.ctype {
            5126 => f32::from_le_bytes(rd(4).try_into().unwrap()),
            5125 => u32::from_le_bytes(rd(4).try_into().unwrap()) as f32,
            5123 => {
                let v = u16::from_le_bytes(rd(2).try_into().unwrap()) as f32;
                if self.normalized { v / 65535.0 } else { v }
            }
            5121 => {
                let v = rd(1)[0] as f32;
                if self.normalized { v / 255.0 } else { v }
            }
            5122 => {
                let v = i16::from_le_bytes(rd(2).try_into().unwrap()) as f32;
                if self.normalized { (v / 32767.0).max(-1.0) } else { v }
            }
            _ => {
                let v = rd(1)[0] as i8 as f32;
                if self.normalized { (v / 127.0).max(-1.0) } else { v }
            }
        }
    }
    fn u32_at(&self, e: usize) -> u32 {
        let o = e * self.stride;
        match self.ctype {
            5125 => u32::from_le_bytes(self.data[o..o + 4].try_into().unwrap()),
            5123 => u16::from_le_bytes(self.data[o..o + 2].try_into().unwrap()) as u32,
            _ => self.data[o] as u32,
        }
    }
}

fn node_matrix(n: &Value) -> Mat4 {
    if let Some(m) = n.get("matrix") {
        let m = f32s(m);
        if m.len() == 16 {
            return Mat4::from_cols_array(&m.try_into().unwrap());
        }
    }
    let t = f32s(&n["translation"]);
    let r = f32s(&n["rotation"]);
    let s = f32s(&n["scale"]);
    Mat4::from_scale_rotation_translation(
        if s.len() == 3 { Vec3::new(s[0], s[1], s[2]) } else { Vec3::ONE },
        if r.len() == 4 { Quat::from_xyzw(r[0], r[1], r[2], r[3]) } else { Quat::IDENTITY },
        if t.len() == 3 { Vec3::new(t[0], t[1], t[2]) } else { Vec3::ZERO },
    )
}

/// UV transform of a texture info (`KHR_texture_transform`): `uv * scale` rotated, `+ offset`.
fn uv_transform(info: &Value) -> Option<([f32; 2], f32, [f32; 2])> {
    let t = info.get("extensions")?.get("KHR_texture_transform")?;
    let s = f32s(&t["scale"]);
    let o = f32s(&t["offset"]);
    Some((
        if s.len() == 2 { [s[0], s[1]] } else { [1.0, 1.0] },
        t["rotation"].as_f64().unwrap_or(0.0) as f32,
        if o.len() == 2 { [o[0], o[1]] } else { [0.0, 0.0] },
    ))
}

/// Parse `gltf` (JSON) with its single binary buffer `bin`. `bin_uri` is checked against the doc.
/// `merge_roots`: all root nodes are parts of one object (one variant, root translations kept);
/// otherwise each root node is a variant placed at its own origin.
pub fn read(gltf: &[u8], bin: &[u8], merge_roots: bool) -> Result<GltfIn> {
    let doc: Value = serde_json::from_slice(gltf).context("parse glTF JSON")?;
    ensure!(doc["buffers"].as_array().map_or(0, Vec::len) == 1, "exactly one buffer supported");
    let image_uri = |tex: &Value| -> Option<String> {
        let t = &doc["textures"][tex["index"].as_u64()? as usize];
        doc["images"][t["source"].as_u64()? as usize]["uri"].as_str().map(str::to_owned)
    };
    let mut uvx: Vec<Option<([f32; 2], f32, [f32; 2])>> = Vec::new();
    let materials: Vec<MaterialIn> = doc["materials"]
        .as_array()
        .map(|ms| {
            ms.iter()
                .map(|m| {
                    let pbr = &m["pbrMetallicRoughness"];
                    uvx.push(pbr.get("baseColorTexture").and_then(uv_transform));
                    MaterialIn {
                        name: m["name"].as_str().unwrap_or("").to_owned(),
                        alpha_mode: m["alphaMode"].as_str().unwrap_or("OPAQUE").to_owned(),
                        double_sided: m["doubleSided"].as_bool().unwrap_or(false),
                        base_color: pbr.get("baseColorTexture").and_then(image_uri),
                        normal: m.get("normalTexture").and_then(image_uri),
                        metal_rough: pbr.get("metallicRoughnessTexture").and_then(image_uri),
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    let scene = &doc["scenes"][doc["scene"].as_u64().unwrap_or(0) as usize];
    let roots: Vec<usize> = scene["nodes"].as_array().context("scene nodes")?.iter().filter_map(|v| v.as_u64().map(|x| x as usize)).collect();
    let mut variants = Vec::new();
    for r in roots {
        let mut prims = Vec::new();
        // Root frame without its translation: rotation/scale kept, each variant at its origin.
        let root = &doc["nodes"][r];
        let (s, q, t) = node_matrix(root).to_scale_rotation_translation();
        let mut stack = vec![(r, Mat4::from_scale_rotation_translation(s, q, if merge_roots { t } else { Vec3::ZERO }))];
        while let Some((n, m)) = stack.pop() {
            let node = &doc["nodes"][n];
            if let Some(mi) = node["mesh"].as_u64() {
                let nm = Mat4::from_mat3(glam::Mat3::from_mat4(m).inverse().transpose());
                for p in doc["meshes"][mi as usize]["primitives"].as_array().into_iter().flatten() {
                    ensure!(p["mode"].as_u64().unwrap_or(4) == 4, "only triangle lists supported");
                    let at = &p["attributes"];
                    let pa = accessor(&doc, bin, at["POSITION"].as_u64().context("POSITION")? as usize)?;
                    let na = at["NORMAL"].as_u64().map(|i| accessor(&doc, bin, i as usize)).transpose()?;
                    let ta = at["TEXCOORD_0"].as_u64().map(|i| accessor(&doc, bin, i as usize)).transpose()?;
                    let material = p["material"].as_u64().unwrap_or(0) as usize;
                    let tf = uvx.get(material).copied().flatten();
                    let mut prim = Prim { material, ..Default::default() };
                    for e in 0..pa.count {
                        prim.pos.push(m.transform_point3(Vec3::new(pa.get(e, 0), pa.get(e, 1), pa.get(e, 2))));
                        let nn = na.as_ref().map(|a| Vec3::new(a.get(e, 0), a.get(e, 1), a.get(e, 2))).unwrap_or(Vec3::Y);
                        prim.nrm.push(nm.transform_vector3(nn).normalize_or(Vec3::Y));
                        let mut uv = ta.as_ref().map(|a| [a.get(e, 0), a.get(e, 1)]).unwrap_or([0.0, 0.0]);
                        if let Some((sc, rot, off)) = tf {
                            let (x, y) = (uv[0] * sc[0], uv[1] * sc[1]);
                            let (c, sn) = (rot.cos(), rot.sin());
                            uv = [c * x + sn * y + off[0], -sn * x + c * y + off[1]];
                        }
                        prim.uv.push(uv);
                    }
                    match p["indices"].as_u64() {
                        Some(i) => {
                            let ia = accessor(&doc, bin, i as usize)?;
                            prim.idx = (0..ia.count).map(|e| ia.u32_at(e)).collect();
                        }
                        None => prim.idx = (0..pa.count as u32).collect(),
                    }
                    ensure!(prim.idx.iter().all(|&i| (i as usize) < pa.count), "index out of range");
                    let _ = ta.as_ref().map(|a| a.comps);
                    prims.push(prim);
                }
            }
            for c in node["children"].as_array().into_iter().flatten() {
                let c = c.as_u64().context("child")? as usize;
                stack.push((c, m * node_matrix(&doc["nodes"][c])));
            }
        }
        if prims.is_empty() {
            continue;
        }
        match variants.last_mut() {
            Some(v) if merge_roots => {
                let v: &mut VariantIn = v;
                v.prims.extend(prims);
            }
            _ => variants.push(VariantIn { name: root["name"].as_str().unwrap_or("variant").to_owned(), prims }),
        }
    }
    ensure!(!variants.is_empty(), "glTF has no mesh-carrying root node");
    let extensions_used = doc["extensionsUsed"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect()).unwrap_or_default();
    Ok(GltfIn { materials, variants, extensions_used })
}
