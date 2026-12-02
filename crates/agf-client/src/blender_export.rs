//! Export of one rendered world view for the Blender bridge (docs/12 §9, ADR-032).
//!
//! `agf scene-gate --blender-export DIR` calls [`export_shot`] for every captured shot, after the
//! shot's light rig, LOD and scatter are resolved, so the files describe exactly the frame that
//! was drawn:
//!
//! - `scene.glb`: every visible mesh instance with its PBR material (base colour × instance tint,
//!   roughness, metallic, normal map, alpha mode), box shapes, the terrain (authored mesh,
//!   chunked heightfield and far ring) with per-vertex albedo from the scanned terrain layers,
//!   and the water surface. Engine coordinates (Y up, metres) are glTF's, so no axis change.
//! - `view.json` (`agf-blender-view/0.1`): camera, sun (direction, illuminance, colour), sky
//!   parameters, the exposure chain of the shot, calibration balls, and an export inventory that
//!   lists every thing *not* exported (grass, impostors, rigged meshes, volumetric clouds,
//!   aerial perspective, decals/weathering overlays) so the comparison never hides a gap.
//! - `engine_linear.pfm` / `engine_linear_noshadow.pfm`: the engine's own frame as scene-referred
//!   linear RGB after every exposure factor (the post chain's calibration probe, i.e. the
//!   tonemapper input), with and without the sun's shadow maps.
//!
//! Nothing here links Blender or knows bpy: the engine side only writes standard files.
use crate::outdoor_world::RivervaleWorld;
use crate::scene_gate::GateCamera;
use agf_core::{Mode, Shape, mesh::{Image, Material, Mesh}};
use agf_render::{OutdoorScene, Renderer, TerrainVertex};
use anyhow::{Context, Result};
use glam::{Mat4, Vec3};
use serde_json::{Value, json};
use std::{collections::HashMap, path::Path, sync::Arc};

pub const VIEW_SCHEMA: &str = "agf-blender-view/0.1";
/// Engine radiance per lux of direct sun (docs/08 §8.3c: `E_dir = lux / 10000`).
pub const ENGINE_RADIANCE_PER_LUX: f32 = 1.0e-4;
/// Probe scales of the two linear captures merged into one float frame (8-bit sRGB each: the
/// fine one holds values up to 4, the coarse one up to 128 for the sky and sun-lit highlights).
const PROBE_FINE: f32 = 0.25;
const PROBE_COARSE: f32 = 1.0 / 32.0;

/// Options of one export.
#[derive(Clone, Debug)]
pub struct ExportOptions {
    /// Largest texture side written into the GLB (box-filtered halvings above it).
    pub max_texture_px: u32,
    /// Heightfield vertices per side at most (near field), far ring at most `/2`.
    pub terrain_max_side: u32,
}
impl Default for ExportOptions {
    fn default() -> Self {
        Self { max_texture_px: 1024, terrain_max_side: 769 }
    }
}

// ---------------------------------------------------------------------------------------------
// Minimal binary glTF 2.0 writer (one buffer; positions with min/max; PNG images embedded).

#[derive(Default)]
pub struct GlbWriter {
    bin: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
    images: Vec<Value>,
    textures: Vec<Value>,
    materials: Vec<Value>,
    meshes: Vec<Value>,
    nodes: Vec<Value>,
}

impl GlbWriter {
    fn view(&mut self, bytes: &[u8], target: Option<u32>) -> usize {
        while self.bin.len() % 4 != 0 {
            self.bin.push(0);
        }
        let offset = self.bin.len();
        self.bin.extend_from_slice(bytes);
        let mut v = json!({"buffer": 0, "byteOffset": offset, "byteLength": bytes.len()});
        if let Some(t) = target {
            v["target"] = json!(t);
        }
        self.views.push(v);
        self.views.len() - 1
    }

    /// Float accessor of `comps` components (`ty` = "VEC2" | "VEC3" | "VEC4").
    pub fn floats(&mut self, data: &[f32], comps: usize, ty: &str, bounds: bool) -> usize {
        let view = self.view(bytemuck_f32(data), Some(34962));
        let count = data.len() / comps;
        let mut a = json!({"bufferView": view, "componentType": 5126, "count": count, "type": ty});
        if bounds {
            let mut lo = vec![f32::INFINITY; comps];
            let mut hi = vec![f32::NEG_INFINITY; comps];
            for c in data.chunks_exact(comps) {
                for k in 0..comps {
                    lo[k] = lo[k].min(c[k]);
                    hi[k] = hi[k].max(c[k]);
                }
            }
            a["min"] = json!(lo);
            a["max"] = json!(hi);
        }
        self.accessors.push(a);
        self.accessors.len() - 1
    }

    pub fn indices(&mut self, idx: &[u32]) -> usize {
        let bytes: Vec<u8> = idx.iter().flat_map(|i| i.to_le_bytes()).collect();
        let view = self.view(&bytes, Some(34963));
        self.accessors.push(json!({"bufferView": view, "componentType": 5125, "count": idx.len(), "type": "SCALAR"}));
        self.accessors.len() - 1
    }

    /// Texture index of a PNG image (sampler: repeat, linear mipmapped).
    pub fn png_texture(&mut self, png: &[u8]) -> usize {
        let view = self.view(png, None);
        self.images.push(json!({"bufferView": view, "mimeType": "image/png"}));
        self.textures.push(json!({"source": self.images.len() - 1, "sampler": 0}));
        self.textures.len() - 1
    }

    pub fn material(&mut self, m: Value) -> usize {
        self.materials.push(m);
        self.materials.len() - 1
    }

    pub fn mesh(&mut self, m: Value) -> usize {
        self.meshes.push(m);
        self.meshes.len() - 1
    }

    pub fn node(&mut self, n: Value) -> usize {
        self.nodes.push(n);
        self.nodes.len() - 1
    }

    pub fn finish(self, generator: &str) -> Result<Vec<u8>> {
        let mut doc = json!({
            "asset": {"version": "2.0", "generator": generator},
            "scene": 0,
            "scenes": [{"nodes": (0..self.nodes.len()).collect::<Vec<_>>()}],
            "nodes": self.nodes,
            "meshes": self.meshes,
            "materials": self.materials,
            "accessors": self.accessors,
            "bufferViews": self.views,
            "buffers": [{"byteLength": self.bin.len()}],
        });
        if !self.textures.is_empty() {
            doc["images"] = json!(self.images);
            doc["textures"] = json!(self.textures);
            doc["samplers"] = json!([{"magFilter": 9729, "minFilter": 9987, "wrapS": 10497, "wrapT": 10497}]);
        }
        if self.materials.iter().any(|m| m.pointer("/extensions/KHR_materials_emissive_strength").is_some()) {
            doc["extensionsUsed"] = json!(["KHR_materials_emissive_strength"]);
        }
        let mut js = serde_json::to_vec(&doc)?;
        while js.len() % 4 != 0 {
            js.push(b' ');
        }
        let mut bin = self.bin;
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        let total = 12 + 8 + js.len() + 8 + bin.len();
        anyhow::ensure!(total <= u32::MAX as usize, "GLB larger than 4 GiB");
        let mut out = Vec::with_capacity(total);
        out.extend_from_slice(b"glTF");
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&(total as u32).to_le_bytes());
        out.extend_from_slice(&(js.len() as u32).to_le_bytes());
        out.extend_from_slice(b"JSON");
        out.extend_from_slice(&js);
        out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        out.extend_from_slice(b"BIN\0");
        out.extend_from_slice(&bin);
        Ok(out)
    }
}

fn bytemuck_f32(data: &[f32]) -> &[u8] {
    // f32 slices are plain old data; little-endian hosts only (x86-64, aarch64).
    const _: () = assert!(cfg!(target_endian = "little"));
    unsafe { std::slice::from_raw_parts(data.as_ptr() as *const u8, std::mem::size_of_val(data)) }
}

/// glTF node fields for a world matrix: TRS when the matrix has no shear, else `None`.
pub fn node_trs(m: Mat4) -> Option<Value> {
    let (s, r, t) = m.to_scale_rotation_translation();
    if !(s.is_finite() && r.is_finite() && t.is_finite()) || s.min_element().abs() < 1e-9 {
        return None;
    }
    let back = Mat4::from_scale_rotation_translation(s, r, t);
    let scale = m.to_cols_array().iter().fold(1e-6f32, |a, v| a.max(v.abs()));
    let err = (back - m).to_cols_array().iter().fold(0f32, |a, v| a.max(v.abs()));
    (err <= 1e-4 * scale).then(|| json!({"translation": t.to_array(), "rotation": r.to_array(), "scale": s.to_array()}))
}

/// World matrix the renderer applies to a shape's (unit-box) vertices (`abi::ObjectGpu`).
pub fn shape_world(shape: &Shape) -> Mat4 {
    let lo = Vec3::from(shape.min);
    let extent = Vec3::from(shape.max) - lo;
    shape.placement.model * Mat4::from_translation(lo) * Mat4::from_scale(extent)
}

// ---------------------------------------------------------------------------------------------
// Scene export.

fn image_png(img: &Image, max_px: u32) -> Result<Vec<u8>> {
    let (mut w, mut h, mut px) = (img.width, img.height, img.rgba.clone());
    while w.max(h) > max_px && w >= 2 && h >= 2 {
        let (nw, nh) = (w / 2, h / 2);
        let mut out = vec![0u8; (nw * nh * 4) as usize];
        for y in 0..nh {
            for x in 0..nw {
                for c in 0..4 {
                    let at = |xx: u32, yy: u32| px[((yy * w + xx) * 4 + c) as usize] as u32;
                    let s = at(2 * x, 2 * y) + at(2 * x + 1, 2 * y) + at(2 * x, 2 * y + 1) + at(2 * x + 1, 2 * y + 1);
                    out[((y * nw + x) * 4 + c) as usize] = ((s + 2) / 4) as u8;
                }
            }
        }
        (w, h, px) = (nw, nh, out);
    }
    let buf = image::RgbaImage::from_raw(w, h, px).context("texture size")?;
    let mut png = Vec::new();
    buf.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)?;
    Ok(png)
}

struct PartAccessors {
    attrs: Value,
    indices: usize,
}

#[derive(Default)]
struct Inventory {
    instances: usize,
    boxes: usize,
    skipped_rigged: usize,
    skipped_impostor_parts: usize,
    skipped_impostor_shapes: usize,
    skipped_empty: usize,
    sheared_baked: usize,
    meshes: usize,
    materials: usize,
    textures: usize,
    triangles: u64,
}

struct SceneExport<'a> {
    glb: GlbWriter,
    opts: &'a ExportOptions,
    parts: HashMap<usize, Vec<Option<PartAccessors>>>,
    meshes: HashMap<(usize, [u32; 4]), usize>,
    textures: HashMap<usize, usize>,
    cube: Option<(Value, usize)>,
    inv: Inventory,
}

fn tint_key(c: [f32; 4]) -> [u32; 4] {
    c.map(|v| (v.clamp(0.0, 64.0) * 4096.0).round() as u32)
}

impl SceneExport<'_> {
    fn texture(&mut self, img: &Arc<Image>) -> Result<usize> {
        let key = Arc::as_ptr(img) as usize;
        if let Some(&t) = self.textures.get(&key) {
            return Ok(t);
        }
        let png = image_png(img, self.opts.max_texture_px)?;
        let t = self.glb.png_texture(&png);
        self.textures.insert(key, t);
        self.inv.textures += 1;
        Ok(t)
    }

    fn part_accessors(&mut self, mesh: &Arc<Mesh>) -> &Vec<Option<PartAccessors>> {
        let key = Arc::as_ptr(mesh) as usize;
        if !self.parts.contains_key(&key) {
            let mut out = Vec::new();
            for part in &mesh.parts {
                if part.material.impostor > 0 || part.indices.is_empty() {
                    out.push(None);
                    continue;
                }
                let v = &part.vertices;
                let pos: Vec<f32> = v.iter().flat_map(|v| v.position).collect();
                let nrm: Vec<f32> = v.iter().flat_map(|v| v.normal).collect();
                let uv: Vec<f32> = v.iter().flat_map(|v| v.uv).collect();
                let tan: Vec<f32> = v.iter().flat_map(|v| v.tangent).collect();
                let mut attrs = json!({
                    "POSITION": self.glb.floats(&pos, 3, "VEC3", true),
                    "NORMAL": self.glb.floats(&nrm, 3, "VEC3", false),
                    "TEXCOORD_0": self.glb.floats(&uv, 2, "VEC2", false),
                });
                if part.material.maps[0].is_some() && tan.chunks_exact(4).all(|t| t[0].is_finite() && (t[0] != 0.0 || t[1] != 0.0 || t[2] != 0.0)) {
                    attrs["TANGENT"] = json!(self.glb.floats(&tan, 4, "VEC4", false));
                }
                if part.material.uv_sets.iter().any(|&s| s == 1) {
                    let uv1: Vec<f32> = v.iter().flat_map(|v| v.uv1).collect();
                    attrs["TEXCOORD_1"] = json!(self.glb.floats(&uv1, 2, "VEC2", false));
                }
                let indices = self.glb.indices(&part.indices);
                out.push(Some(PartAccessors { attrs, indices }));
            }
            self.parts.insert(key, out);
        }
        &self.parts[&key]
    }

    fn material(&mut self, m: &Material, tint: [f32; 4], name: String) -> Result<usize> {
        let rgb: [f32; 3] = std::array::from_fn(|i| m.base[i] * tint[i]);
        let alpha = m.base[3] * if m.foliage { 1.0 } else { tint[3] };
        let mut pbr = json!({
            "baseColorFactor": [rgb[0], rgb[1], rgb[2], alpha],
            "metallicFactor": m.metallic,
            "roughnessFactor": m.roughness,
        });
        let tex = |s: &mut Self, img: &Option<Arc<Image>>, slot: usize| -> Result<Option<Value>> {
            Ok(match img {
                Some(i) => Some(json!({"index": s.texture(i)?, "texCoord": m.uv_sets[slot].min(1)})),
                None => None,
            })
        };
        if let Some(t) = tex(self, &m.texture, 0)? {
            pbr["baseColorTexture"] = t;
        }
        if let Some(t) = tex(self, &m.maps[1], 2)? {
            pbr["metallicRoughnessTexture"] = t;
        }
        let mut mat = json!({"name": name, "pbrMetallicRoughness": pbr, "doubleSided": m.double_sided || m.foliage});
        if let Some(mut t) = tex(self, &m.maps[0], 1)? {
            t["scale"] = json!(m.normal_scale);
            mat["normalTexture"] = t;
        }
        if let Some(mut t) = tex(self, &m.maps[2], 3)? {
            t["strength"] = json!(m.occlusion);
            mat["occlusionTexture"] = t;
        }
        if let Some(t) = tex(self, &m.maps[3], 4)? {
            mat["emissiveTexture"] = t;
        }
        let e = m.emissive;
        let emax = e.iter().cloned().fold(0.0f32, f32::max);
        if emax > 0.0 {
            if emax > 1.0 {
                mat["emissiveFactor"] = json!(e.map(|v| v / emax));
                mat["extensions"] = json!({"KHR_materials_emissive_strength": {"emissiveStrength": emax}});
            } else {
                mat["emissiveFactor"] = json!(e);
            }
        }
        if m.blend {
            mat["alphaMode"] = json!("BLEND");
        } else if m.cutoff >= 0.0 {
            mat["alphaMode"] = json!("MASK");
            mat["alphaCutoff"] = json!(m.cutoff);
        }
        let mut extras = serde_json::Map::new();
        if m.foliage {
            extras.insert("agf_foliage".into(), json!(true));
        }
        if m.unlit {
            extras.insert("agf_unlit".into(), json!(true));
        }
        if !extras.is_empty() {
            mat["extras"] = Value::Object(extras);
        }
        self.inv.materials += 1;
        Ok(self.glb.material(mat))
    }

    fn shape(&mut self, i: usize, shape: &Shape) -> Result<()> {
        let world = shape_world(shape);
        let name = shape.object.clone().unwrap_or_else(|| format!("shape-{i}"));
        let Some(mesh) = shape.placement.mesh.clone() else {
            // Plain box shape (unit cube in the shape's box).
            let (attrs, indices) = match &self.cube {
                Some(c) => c.clone(),
                None => {
                    let (pos, nrm, idx) = unit_cube();
                    let p = self.glb.floats(&pos, 3, "VEC3", true);
                    let n = self.glb.floats(&nrm, 3, "VEC3", false);
                    let ix = self.glb.indices(&idx);
                    let c = (json!({"POSITION": p, "NORMAL": n}), ix);
                    self.cube = Some(c.clone());
                    c
                }
            };
            let key = (usize::MAX, tint_key(shape.color));
            let mesh_index = match self.meshes.get(&key) {
                Some(&m) => m,
                None => {
                    let mat = Material { base: [1.0; 4], metallic: 0.0, roughness: 0.9, ..Default::default() };
                    let mi = self.material(&mat, shape.color, format!("agf_box_{}", self.meshes.len()))?;
                    let prim = json!({"attributes": attrs, "indices": indices, "material": mi});
                    let m = self.glb.mesh(json!({"name": "agf_box", "primitives": [prim]}));
                    self.meshes.insert(key, m);
                    m
                }
            };
            self.inv.boxes += 1;
            self.inv.triangles += 12;
            return self.place(name, mesh_index, world);
        };
        if mesh.rig.is_some() {
            self.inv.skipped_rigged += 1;
            return Ok(());
        }
        let impostor_parts = mesh.parts.iter().filter(|p| p.material.impostor > 0).count();
        self.inv.skipped_impostor_parts += impostor_parts;
        if impostor_parts == mesh.parts.len() {
            self.inv.skipped_impostor_shapes += 1;
            return Ok(());
        }
        let key = (Arc::as_ptr(&mesh) as usize, tint_key(shape.color));
        let mesh_index = match self.meshes.get(&key) {
            Some(&m) => m,
            None => {
                let parts: Vec<Option<(Value, usize)>> =
                    self.part_accessors(&mesh).iter().map(|p| p.as_ref().map(|p| (p.attrs.clone(), p.indices))).collect();
                let mut prims = Vec::new();
                for (pi, p) in parts.into_iter().enumerate() {
                    let Some((attrs, indices)) = p else { continue };
                    let mi = self.material(&mesh.parts[pi].material, shape.color, format!("{name}#{pi}"))?;
                    prims.push(json!({"attributes": attrs, "indices": indices, "material": mi}));
                }
                if prims.is_empty() {
                    self.inv.skipped_empty += 1;
                    return Ok(());
                }
                self.inv.meshes += 1;
                let m = self.glb.mesh(json!({"name": name, "primitives": prims}));
                self.meshes.insert(key, m);
                m
            }
        };
        self.inv.triangles += mesh.parts.iter().filter(|p| p.material.impostor == 0).map(|p| p.indices.len() as u64 / 3).sum::<u64>();
        self.place(name, mesh_index, world)
    }

    fn place(&mut self, name: String, mesh: usize, world: Mat4) -> Result<()> {
        self.inv.instances += 1;
        let mut node = match node_trs(world) {
            Some(n) => n,
            None => {
                // Sheared instance: glTF nodes need decomposable TRS; keep the full matrix (the
                // importer decomposes it) and count it so the report shows the approximation.
                self.inv.sheared_baked += 1;
                json!({"matrix": world.to_cols_array()})
            }
        };
        node["name"] = json!(name);
        node["mesh"] = json!(mesh);
        self.glb.node(node);
        Ok(())
    }
}

fn unit_cube() -> (Vec<f32>, Vec<f32>, Vec<u32>) {
    let mut pos = Vec::new();
    let mut nrm = Vec::new();
    let mut idx = Vec::new();
    for axis in 0..3 {
        for side in [0.0f32, 1.0] {
            let n: [f32; 3] = std::array::from_fn(|k| if k == axis { side * 2.0 - 1.0 } else { 0.0 });
            let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
            let base = (pos.len() / 3) as u32;
            for (a, b) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
                let mut p = [0.0f32; 3];
                p[axis] = side;
                p[u] = a;
                p[v] = b;
                pos.extend_from_slice(&p);
                nrm.extend_from_slice(&n);
            }
            if side > 0.5 {
                idx.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
            } else {
                idx.extend_from_slice(&[base, base + 2, base + 1, base, base + 3, base + 2]);
            }
        }
    }
    (pos, nrm, idx)
}

/// Mean linear albedo of each scanned terrain layer `[grass, road, sand, litter, rock]`.
fn layer_means(outdoor: &OutdoorScene) -> ([[f32; 3]; 5], &'static str) {
    // Fallback when the scene has no scanned layers (procedural biomes): plausible mean albedos.
    let fallback = [[0.10, 0.14, 0.05], [0.25, 0.23, 0.20], [0.40, 0.36, 0.28], [0.12, 0.09, 0.06], [0.26, 0.25, 0.23]];
    let Some(layers) = &outdoor.terrain_layers else { return (fallback, "fallback_constants") };
    let mut out = fallback;
    for (i, img) in layers.albedo.iter().enumerate().take(5) {
        let n = (img.width * img.height) as usize;
        let mut s = [0f64; 3];
        let step = (n / 65536).max(1);
        let mut count = 0usize;
        for p in (0..n).step_by(step) {
            for k in 0..3 {
                s[k] += agf_render::tone::decode_srgb(img.rgba[p * 4 + k] as f32 / 255.0) as f64;
            }
            count += 1;
        }
        out[i] = s.map(|v| (v / count.max(1) as f64) as f32);
    }
    (out, "scanned_layer_means")
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn mix3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

/// Per-vertex albedo of the authored mesh terrain (layer weights, rock by slope).
fn mesh_terrain_albedo(v: &TerrainVertex, means: &[[f32; 3]; 5], rock_y: [f32; 2]) -> [f32; 3] {
    let w = v.weights;
    let sum = (w[0] + w[1] + w[2] + w[3]).max(1e-6);
    let soil: [f32; 3] = std::array::from_fn(|k| (0..4).map(|i| w[i] * means[i][k]).sum::<f32>() / sum);
    let rock = 1.0 - smoothstep(rock_y[0], rock_y[1], v.normal[1]);
    mix3(soil, means[4], rock)
}

struct TerrainOut {
    pos: Vec<f32>,
    nrm: Vec<f32>,
    col: Vec<f32>,
    idx: Vec<u32>,
}

fn grid_terrain(
    origin: [f32; 2],
    size_m: f32,
    res: u32,
    heights: &[f32],
    max_side: u32,
    skip_rect: Option<[f32; 4]>,
    colour: &dyn Fn(f32, [f32; 3]) -> [f32; 3],
) -> TerrainOut {
    let step = res.div_ceil(max_side.max(2)).max(1);
    let n = (res - 1) / step + 1;
    let cell = size_m / (res - 1) as f32;
    let h = |x: u32, z: u32| heights[(z.min(res - 1) * res + x.min(res - 1)) as usize];
    let mut t = TerrainOut { pos: Vec::new(), nrm: Vec::new(), col: Vec::new(), idx: Vec::new() };
    for j in 0..n {
        for i in 0..n {
            let (x, z) = (i * step, j * step);
            let y = h(x, z);
            let dx = (h(x + step, z) - h(x.saturating_sub(step), z)) / (cell * (step * 2) as f32);
            let dz = (h(x, z + step) - h(x, z.saturating_sub(step))) / (cell * (step * 2) as f32);
            let nv = Vec3::new(-dx, 1.0, -dz).normalize();
            t.pos.extend_from_slice(&[origin[0] + x as f32 * cell, y, origin[1] + z as f32 * cell]);
            t.nrm.extend_from_slice(&nv.to_array());
            t.col.extend_from_slice(&colour(y, nv.to_array()));
        }
    }
    for j in 0..n - 1 {
        for i in 0..n - 1 {
            if let Some([x0, z0, x1, z1]) = skip_rect {
                let cx = origin[0] + (i as f32 + 0.5) * step as f32 * cell;
                let cz = origin[1] + (j as f32 + 0.5) * step as f32 * cell;
                if cx > x0 && cx < x1 && cz > z0 && cz < z1 {
                    continue;
                }
            }
            let a = j * n + i;
            let (b, c, d) = (a + 1, a + n, a + n + 1);
            t.idx.extend_from_slice(&[a, c, b, b, c, d]);
        }
    }
    t
}

fn terrain_prim(glb: &mut GlbWriter, t: &TerrainOut, material: usize) -> Value {
    json!({
        "attributes": {
            "POSITION": glb.floats(&t.pos, 3, "VEC3", true),
            "NORMAL": glb.floats(&t.nrm, 3, "VEC3", false),
            "COLOR_0": glb.floats(&t.col, 3, "VEC3", false),
        },
        "indices": glb.indices(&t.idx),
        "material": material,
    })
}

fn export_outdoor(glb: &mut GlbWriter, outdoor: &OutdoorScene, opts: &ExportOptions) -> Value {
    let (means, means_source) = layer_means(outdoor);
    let rule = outdoor.heightfield.as_ref().map(|h| h.surface).unwrap_or_default();
    let water_level = outdoor.water.level;
    let terrain_mat = glb.material(json!({
        "name": "agf_terrain",
        "pbrMetallicRoughness": {"baseColorFactor": [1.0, 1.0, 1.0, 1.0], "metallicFactor": 0.0, "roughnessFactor": 0.95},
        "extras": {"agf_vertex_albedo": true},
    }));
    let mut prims = Vec::new();
    let mut tris = json!({});
    if !outdoor.terrain_indices.is_empty() {
        let v = &outdoor.terrain_vertices;
        let t = TerrainOut {
            pos: v.iter().flat_map(|v| v.pos).collect(),
            nrm: v.iter().flat_map(|v| v.normal).collect(),
            col: v.iter().flat_map(|v| mesh_terrain_albedo(v, &means, rule.rock_normal_y)).collect(),
            idx: outdoor.terrain_indices.clone(),
        };
        tris["mesh"] = json!(t.idx.len() / 3);
        prims.push(terrain_prim(glb, &t, terrain_mat));
    }
    if let Some(hf) = &outdoor.heightfield {
        let colour = |y: f32, n: [f32; 3]| -> [f32; 3] {
            let sand = 1.0 - smoothstep(rule.sand_above_water_m, rule.sand_above_water_m + rule.sand_fade_m.max(1e-3), y - water_level);
            let soil = mix3(means[0], means[2], sand);
            let mut rock = 1.0 - smoothstep(rule.rock_normal_y[0], rule.rock_normal_y[1], n[1]);
            if let Some([h, b]) = rule.rock_above_m {
                rock = rock.max(smoothstep(h, h + b.max(1e-3), y));
            }
            mix3(soil, means[4], rock)
        };
        let near = grid_terrain(hf.origin, hf.size_m, hf.resolution, &hf.heights, opts.terrain_max_side, hf.mesh_hole, &colour);
        tris["heightfield"] = json!(near.idx.len() / 3);
        prims.push(terrain_prim(glb, &near, terrain_mat));
        if let (Some(ring), Some(ro)) = (&hf.far_ring, hf.far_ring_origin()) {
            let inner = [hf.origin[0], hf.origin[1], hf.origin[0] + hf.size_m, hf.origin[1] + hf.size_m];
            let far = grid_terrain(ro, ring.size_m, ring.resolution, &ring.heights, opts.terrain_max_side / 2, Some(inner), &colour);
            tris["far_ring"] = json!(far.idx.len() / 3);
            prims.push(terrain_prim(glb, &far, terrain_mat));
        }
    }
    if !prims.is_empty() {
        let m = glb.mesh(json!({"name": "agf_terrain", "primitives": prims}));
        glb.node(json!({"name": "agf_terrain", "mesh": m}));
    }
    let mut water = Value::Null;
    if outdoor.water_triangle_count() != 0 {
        let w = &outdoor.water;
        let mat = glb.material(json!({
            "name": "agf_water",
            "pbrMetallicRoughness": {"baseColorFactor": [w.deep_color[0], w.deep_color[1], w.deep_color[2], 1.0], "metallicFactor": 0.0, "roughnessFactor": 0.04},
            "extras": {"agf_water": true, "shallow_color": w.shallow_color, "deep_color": w.deep_color},
        }));
        let mut pos: Vec<f32> = outdoor.water_vertices.iter().flat_map(|v| v.pos).collect();
        let mut indices = outdoor.water_indices.clone();
        if let Some(river) = &outdoor.river_water {
            let base = outdoor.water_vertices.len() as u32;
            pos.extend(river.vertices.iter().flat_map(|v| v.pos));
            indices.extend(river.indices.iter().map(|&i| base + i));
        }
        let nrm: Vec<f32> = (0..pos.len() / 3).flat_map(|_| [0.0, 1.0, 0.0]).collect();
        let prim = json!({
            "attributes": {"POSITION": glb.floats(&pos, 3, "VEC3", true), "NORMAL": glb.floats(&nrm, 3, "VEC3", false)},
            "indices": glb.indices(&indices),
            "material": mat,
        });
        let m = glb.mesh(json!({"name": "agf_water", "primitives": [prim]}));
        glb.node(json!({"name": "agf_water", "mesh": m}));
        water = json!({"level": w.level, "triangles": outdoor.water_triangle_count(), "deep_color": w.deep_color, "shallow_color": w.shallow_color});
    }
    json!({
        "terrain_triangles": tris,
        "terrain_albedo": {"source": means_source, "layer_means_linear": means, "rock_normal_y": rule.rock_normal_y,
                            "note": "per-vertex albedo = layer-weight mix of each scanned layer's mean colour (no texture detail, no AO, no snow rule)"},
        "water": water,
        "grass_instances_not_exported": outdoor.grass.len(),
    })
}

/// Write `scene.glb` for the world's current shapes and outdoor scene. Returns the inventory.
pub fn write_scene_glb(world: &RivervaleWorld, path: &Path, opts: &ExportOptions) -> Result<Value> {
    let mut inv = scene_glb(&world.scene.shapes, &world.outdoor, path, opts)?;
    inv["not_exported"]["point_lights"] = json!(world.lighting_ext.lights.len());
    inv["not_exported"]["vfx"] = json!(world.base_vfx.len());
    Ok(inv)
}

/// GLB of `shapes` (as the renderer places them) plus the outdoor terrain and water.
pub fn scene_glb(shapes: &[Shape], outdoor: &OutdoorScene, path: &Path, opts: &ExportOptions) -> Result<Value> {
    let mut ex = SceneExport {
        glb: GlbWriter::default(),
        opts,
        parts: HashMap::new(),
        meshes: HashMap::new(),
        textures: HashMap::new(),
        cube: None,
        inv: Inventory::default(),
    };
    for (i, shape) in shapes.iter().enumerate() {
        ex.shape(i, shape)?;
    }
    let outdoor_report = export_outdoor(&mut ex.glb, outdoor, opts);
    let inv = ex.inv;
    let bytes = ex.glb.finish("agf blender_export (agf-blender-view/0.1)")?;
    std::fs::write(path, &bytes).with_context(|| format!("write {}", path.display()))?;
    Ok(json!({
        "glb_bytes": bytes.len(),
        "shapes": shapes.len(),
        "instances": inv.instances,
        "boxes": inv.boxes,
        "unique_meshes": inv.meshes,
        "materials": inv.materials,
        "textures": inv.textures,
        "max_texture_px": opts.max_texture_px,
        "triangles_excluding_terrain": inv.triangles,
        "sheared_instances_as_matrix": inv.sheared_baked,
        "not_exported": {
            "rigged_meshes": inv.skipped_rigged,
            "impostor_parts": inv.skipped_impostor_parts,
            "impostor_only_shapes": inv.skipped_impostor_shapes,
            "empty_meshes": inv.skipped_empty,
            "grass_instances": outdoor.grass.len(),
            "volumetric_clouds": "not exported (compare with clouds disabled)",
            "aerial_perspective": "not exported (engine-only atmosphere on surfaces)",
            "surface_overlays": "decals / weathering masks / terrain texture detail not exported",
        },
        "outdoor": outdoor_report,
    }))
}

// ---------------------------------------------------------------------------------------------
// Engine linear frames.

/// A float RGB image (rows top to bottom).
#[derive(Clone, Debug, PartialEq)]
pub struct FloatImage {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<f32>,
}

impl FloatImage {
    pub fn get(&self, x: u32, y: u32) -> [f32; 3] {
        let o = ((y * self.width + x) * 3) as usize;
        [self.rgb[o], self.rgb[o + 1], self.rgb[o + 2]]
    }

    /// Portable float map (`PF`, little-endian, rows bottom to top as the format specifies).
    pub fn write_pfm(&self, path: &Path) -> Result<()> {
        let mut out = format!("PF\n{} {}\n-1.0\n", self.width, self.height).into_bytes();
        for y in (0..self.height).rev() {
            let row = &self.rgb[(y * self.width * 3) as usize..((y + 1) * self.width * 3) as usize];
            for v in row {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        std::fs::write(path, out).with_context(|| format!("write {}", path.display()))
    }

    /// Read a `PF` (RGB) or `Pf` (grey, expanded to RGB) portable float map.
    pub fn read_pfm(path: &Path) -> Result<Self> {
        let raw = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
        let mut fields = Vec::new();
        let mut i = 0;
        while fields.len() < 4 {
            while i < raw.len() && raw[i].is_ascii_whitespace() {
                i += 1;
            }
            let s = i;
            while i < raw.len() && !raw[i].is_ascii_whitespace() {
                i += 1;
            }
            anyhow::ensure!(s < i, "{}: truncated PFM header", path.display());
            fields.push(String::from_utf8_lossy(&raw[s..i]).into_owned());
        }
        i += 1;
        let ch = match fields[0].as_str() {
            "PF" => 3,
            "Pf" => 1,
            other => anyhow::bail!("{}: not a PFM ({other})", path.display()),
        };
        let (w, h): (u32, u32) = (fields[1].parse()?, fields[2].parse()?);
        let scale: f32 = fields[3].parse()?;
        let le = scale < 0.0;
        let n = (w * h) as usize * ch;
        anyhow::ensure!(raw.len() >= i + n * 4, "{}: truncated PFM data", path.display());
        let vals: Vec<f32> = raw[i..i + n * 4]
            .chunks_exact(4)
            .map(|b| {
                let a = [b[0], b[1], b[2], b[3]];
                if le { f32::from_le_bytes(a) } else { f32::from_be_bytes(a) }
            })
            .collect();
        let mut rgb = vec![0f32; (w * h * 3) as usize];
        for y in 0..h {
            let src_row = (h - 1 - y) as usize;
            for x in 0..w as usize {
                for k in 0..3 {
                    let c = if ch == 3 { k } else { 0 };
                    rgb[(y as usize * w as usize + x) * 3 + k] = vals[(src_row * w as usize + x) * ch + c];
                }
            }
        }
        Ok(Self { width: w, height: h, rgb })
    }
}

fn probe_capture(renderer: &mut Renderer, world: &RivervaleWorld, viewport: [u32; 4], scale: f32) -> Result<agf_render::Capture> {
    renderer.lighting_probe_scale = scale;
    let drawn = renderer.draw(&world.scene, Mode::Diorama, viewport, false, None, None);
    renderer.lighting_probe_scale = 0.0;
    renderer.gpu.wait(drawn?)?;
    renderer.capture()
}

/// The engine frame as scene-referred linear RGB after every exposure factor (post-chain
/// calibration probe, merged from a fine and a coarse 8-bit capture).
pub fn engine_linear(renderer: &mut Renderer, world: &RivervaleWorld, size: [u32; 2]) -> Result<FloatImage> {
    let viewport = [0, 0, size[0], size[1]];
    let fine = probe_capture(renderer, world, viewport, PROBE_FINE)?;
    let coarse = probe_capture(renderer, world, viewport, PROBE_COARSE)?;
    let [w, h] = fine.size;
    let mut rgb = Vec::with_capacity((w * h * 3) as usize);
    for y in 0..h {
        for x in 0..w {
            let o = (y * fine.stride + x * 4) as usize;
            let oc = (y * coarse.stride + x * 4) as usize;
            for k in 0..3 {
                let f = fine.pixels[o + k];
                let v = if f < 250 {
                    agf_render::tone::decode_srgb(f as f32 / 255.0) / PROBE_FINE
                } else {
                    agf_render::tone::decode_srgb(coarse.pixels[oc + k] as f32 / 255.0) / PROBE_COARSE
                };
                rgb.push(v);
            }
        }
    }
    Ok(FloatImage { width: w, height: h, rgb })
}

/// Everything the Blender side and the comparison need about one shot. Call after the shot's
/// capture (and its calibration, when `lighting` carries the ball placement).
#[allow(clippy::too_many_arguments)]
pub fn export_shot(
    renderer: &mut Renderer,
    world: &mut RivervaleWorld,
    cam: &GateCamera,
    clip: (f32, f32),
    size: [u32; 2],
    grade: &agf_render::Grade,
    auto_factor: f32,
    lighting: &Value,
    engine_jpeg: &Path,
    dir: &Path,
) -> Result<Value> {
    std::fs::create_dir_all(dir)?;
    let t0 = std::time::Instant::now();
    let inventory = write_scene_glb(world, &dir.join("scene.glb"), &ExportOptions::default())?;
    let export_ms = t0.elapsed().as_secs_f64() * 1000.0;

    let lin = engine_linear(renderer, world, size)?;
    lin.write_pfm(&dir.join("engine_linear.pfm"))?;
    // Same frame without the sun's shadow maps (for the shadow-shape comparison).
    let env = world.environment;
    let mut no_shadow = env;
    no_shadow.shadows = false;
    renderer.environment = Some(no_shadow);
    let lin_ns = engine_linear(renderer, world, size);
    renderer.environment = Some(env);
    lin_ns?.write_pfm(&dir.join("engine_linear_noshadow.pfm"))?;
    if engine_jpeg.exists() {
        std::fs::copy(engine_jpeg, dir.join("engine_display.jpg"))?;
    }

    let atmo = &world.lighting_ext.atmosphere;
    let sky = &world.outdoor.sky;
    let fx = world.post_fx;
    let bias = grade.exposure_bias_ev.exp2();
    let ball = lighting.get("ball").cloned().unwrap_or(Value::Null);
    let eye = Vec3::from(cam.eye);
    let fwd = (Vec3::from(cam.target) - eye).normalize_or(Vec3::NEG_Z);
    let right = fwd.cross(Vec3::Y).normalize_or(Vec3::X);
    let balls = match (ball.get("centre"), ball.get("radius_m").and_then(Value::as_f64)) {
        (Some(c), Some(r)) => {
            let c: Vec<f32> = serde_json::from_value(c.clone())?;
            let c = Vec3::new(c[0], c[1], c[2]);
            let r = r as f32;
            let spacing = 2.6 * r;
            json!([
                {"name": "calib-grey", "centre": c.to_array(), "radius_m": r, "albedo": crate::lighting_lint::GREY_ALBEDO, "roughness": 0.9, "pass_index": 1},
                {"name": "calib-white", "centre": (c - right * spacing).to_array(), "radius_m": r, "albedo": crate::lighting_lint::WHITE_ALBEDO, "roughness": 0.9, "pass_index": 2},
            ])
        }
        _ => json!([]),
    };
    let composition = cam.composition.as_ref().map(|c| serde_json::to_value(c).unwrap_or(Value::Null)).unwrap_or(Value::Null);
    let view = json!({
        "schema": VIEW_SCHEMA,
        "coordinates": "engine world: Y up, metres, right-handed (same axes as glTF)",
        "shot": cam.name,
        "camera": {
            "eye": cam.eye, "target": cam.target, "up": [0.0, 1.0, 0.0],
            "fov_y_rad": cam.fov_y_rad, "width": size[0], "height": size[1], "clip_m": [clip.0, clip.1],
        },
        "sun": {
            "toward": env.sun_dir().to_array(),
            "illuminance_lux": env.illuminance,
            "engine_radiance_per_lux": ENGINE_RADIANCE_PER_LUX,
            "irradiance_engine_units": env.illuminance * ENGINE_RADIANCE_PER_LUX,
            "color_linear": atmo.sun_color,
            "shadows": env.shadows,
        },
        "sky": {
            "engine_model": "analytic sky + sky IBL (docs/08 §8.3a)",
            "zenith_color": sky.zenith_color, "horizon_color": sky.horizon_color,
            "sun_disc_deg": sky.sun_disc_deg, "ambient": env.ambient,
            "hemi": {"enabled": atmo.hemi_enabled, "sky_color": atmo.sky_color, "ground_color": atmo.ground_color},
        },
        "exposure": {
            "auto_factor": auto_factor,
            "bias_ev": grade.exposure_bias_ev,
            "scene_factor": auto_factor * bias,
            "post_exposure": fx.exposure,
            "linear_frames_include": "auto_factor * 2^bias_ev * post_exposure (tonemapper input)",
            "post_fx": {"enabled": fx.enabled, "exposure": fx.exposure, "bloom_threshold": fx.bloom_threshold,
                        "bloom_intensity": fx.bloom_intensity, "contrast": fx.contrast, "saturation": fx.saturation,
                        "temperature": fx.temperature, "vignette": fx.vignette, "agx": fx.agx,
                        "look": crate::shot_look::agx_look_json(&fx)},
            "lut": cam.lut.as_ref().map(|p| p.display().to_string()),
            "lut_strength": if grade.lut.is_some() { grade.lut_strength } else { 0.0 },
        },
        "balls": balls,
        "engine_calibration": lighting,
        "composition": composition,
        "engine_frames": {
            "linear": "engine_linear.pfm",
            "linear_noshadow": "engine_linear_noshadow.pfm",
            "display": "engine_display.jpg",
            "probe": format!("post-chain calibration probe, merged 8-bit captures at scales {PROBE_FINE} and {PROBE_COARSE}"),
            "size": [lin.width, lin.height],
        },
        "export": inventory,
        "export_ms": (export_ms * 10.0).round() / 10.0,
    });
    std::fs::write(dir.join("view.json"), serde_json::to_vec_pretty(&view)?)?;
    Ok(json!({"dir": dir.display().to_string(), "glb_bytes": view["export"]["glb_bytes"], "export_ms": view["export_ms"]}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trs_detects_shear() {
        let m = Mat4::from_scale_rotation_translation(Vec3::new(2.0, 3.0, 0.5), glam::Quat::from_rotation_y(0.7), Vec3::new(1.0, 2.0, 3.0));
        assert!(node_trs(m).is_some());
        // Rotation after a non-uniform scale shears.
        let sheared = Mat4::from_scale(Vec3::new(1.0, 4.0, 1.0)) * Mat4::from_rotation_z(0.6);
        assert!(node_trs(sheared).is_none());
    }

    #[test]
    fn pfm_round_trip() {
        let img = FloatImage { width: 3, height: 2, rgb: (0..18).map(|i| i as f32 * 0.5 - 1.0).collect() };
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.pfm");
        img.write_pfm(&p).unwrap();
        assert_eq!(FloatImage::read_pfm(&p).unwrap(), img);
    }

    #[test]
    fn unit_cube_has_outward_winding() {
        let (pos, nrm, idx) = unit_cube();
        for t in idx.chunks_exact(3) {
            let p = |i: u32| Vec3::from_slice(&pos[i as usize * 3..i as usize * 3 + 3]);
            let n = Vec3::from_slice(&nrm[t[0] as usize * 3..t[0] as usize * 3 + 3]);
            let face = (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0]));
            assert!(face.dot(n) > 0.0, "triangle {t:?} winds inward");
        }
    }

    /// Parse a GLB written by [`GlbWriter`]: (JSON, BIN).
    fn parse_glb(b: &[u8]) -> (Value, Vec<u8>) {
        assert_eq!(&b[..4], b"glTF");
        let jl = u32::from_le_bytes(b[12..16].try_into().unwrap()) as usize;
        let js: Value = serde_json::from_slice(&b[20..20 + jl]).unwrap();
        let bl = u32::from_le_bytes(b[20 + jl..24 + jl].try_into().unwrap()) as usize;
        (js, b[28 + jl..28 + jl + bl].to_vec())
    }

    fn node_matrix(n: &Value) -> Mat4 {
        if let Some(m) = n.get("matrix") {
            let v: Vec<f32> = serde_json::from_value(m.clone()).unwrap();
            return Mat4::from_cols_slice(&v);
        }
        let t: [f32; 3] = serde_json::from_value(n["translation"].clone()).unwrap();
        let r: [f32; 4] = serde_json::from_value(n["rotation"].clone()).unwrap();
        let s: [f32; 3] = serde_json::from_value(n["scale"].clone()).unwrap();
        Mat4::from_scale_rotation_translation(Vec3::from(s), glam::Quat::from_array(r), Vec3::from(t))
    }

    fn positions(js: &Value, bin: &[u8], accessor: usize) -> Vec<Vec3> {
        let a = &js["accessors"][accessor];
        let v = &js["bufferViews"][a["bufferView"].as_u64().unwrap() as usize];
        let off = v["byteOffset"].as_u64().unwrap() as usize;
        (0..a["count"].as_u64().unwrap() as usize)
            .map(|i| {
                let f = |k: usize| f32::from_le_bytes(bin[off + (i * 3 + k) * 4..off + (i * 3 + k) * 4 + 4].try_into().unwrap());
                Vec3::new(f(0), f(1), f(2))
            })
            .collect()
    }

    /// Round trip: a small scene (rotated/scaled instance, a sheared one sharing the mesh, a
    /// tinted box) written to GLB and read back gives the same world-space vertices as the
    /// renderer's placement (`abi::ObjectGpu::from_shape` = `shape_world`).
    #[test]
    fn small_scene_round_trips_world_positions() {
        use agf_core::{Placement, mesh::{Part, Vertex}};
        let v = |p: [f32; 3]| Vertex { position: p, normal: [0.0, 1.0, 0.0], uv: [p[0], p[2]], tangent: [1.0, 0.0, 0.0, 1.0], uv1: [0.0; 2], joints: [0; 4], weights: [1.0, 0.0, 0.0, 0.0] };
        let mut parts = vec![Part { weather_masks: None, vertices: vec![v([0.0, 0.0, 0.0]), v([2.0, 0.0, 0.0]), v([0.0, 3.0, 1.0])], indices: vec![0, 1, 2], material: Material { base: [0.5, 0.4, 0.3, 1.0], roughness: 0.7, metallic: 0.0, ..Default::default() } }];
        let bounds = agf_core::mesh::normalize_positions(&mut parts);
        let mesh = Arc::new(Mesh { rig: None, parts, bounds, ..Default::default() });
        let shape = |model: Mat4, color: [f32; 4], mesh: Option<Arc<Mesh>>| Shape {
            placement: Placement { mesh, model, ..Default::default() },
            min: bounds[0],
            max: bounds[1],
            color,
            object: Some("t".into()),
            cell: None,
        };
        let shapes = vec![
            shape(Mat4::from_scale_rotation_translation(Vec3::new(1.5, 1.5, 1.5), glam::Quat::from_rotation_y(0.8), Vec3::new(10.0, 2.0, -4.0)), [1.0; 4], Some(Arc::clone(&mesh))),
            shape(Mat4::from_scale(Vec3::new(1.0, 3.0, 1.0)) * Mat4::from_rotation_z(0.5), [0.5, 1.0, 1.0, 1.0], Some(Arc::clone(&mesh))),
            Shape { placement: Placement { model: Mat4::from_translation(Vec3::new(-3.0, 0.0, 7.0)), ..Default::default() }, min: [0.0; 3], max: [2.0, 1.0, 4.0], color: [0.2, 0.3, 0.4, 1.0], object: None, cell: None },
        ];
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.glb");
        let inv = scene_glb(&shapes, &OutdoorScene::default(), &path, &ExportOptions::default()).unwrap();
        assert_eq!(inv["instances"], 3);
        assert_eq!(inv["boxes"], 1);
        assert_eq!(inv["sheared_instances_as_matrix"], 1);
        let (js, bin) = parse_glb(&std::fs::read(&path).unwrap());
        let nodes = js["nodes"].as_array().unwrap();
        assert_eq!(nodes.len(), 3);
        // The two mesh instances share one accessor set but differ in tint -> two glTF meshes.
        assert_eq!(js["meshes"].as_array().unwrap().len(), 3);
        for (shape, node) in shapes.iter().zip(nodes) {
            let m = node_matrix(node);
            let want = shape_world(shape);
            let prim = &js["meshes"][node["mesh"].as_u64().unwrap() as usize]["primitives"][0];
            let local = positions(&js, &bin, prim["attributes"]["POSITION"].as_u64().unwrap() as usize);
            for p in local {
                let (a, b) = (m.transform_point3(p), want.transform_point3(p));
                assert!((a - b).length() < 1e-4, "{a} vs {b}");
            }
            let mat = &js["materials"][prim["material"].as_u64().unwrap() as usize];
            let f: [f32; 4] = serde_json::from_value(mat["pbrMetallicRoughness"]["baseColorFactor"].clone()).unwrap();
            let base = shape.placement.mesh.as_ref().map_or([1.0; 4], |m| m.parts[0].material.base);
            for k in 0..3 {
                assert!((f[k] - base[k] * shape.color[k]).abs() < 1e-6);
            }
        }
        // World positions of the original (un-normalised) triangle survive for the first instance.
        let first = shape_world(&shapes[0]);
        let p0 = first.transform_point3(Vec3::from(mesh.parts[0].vertices[2].position));
        let expect = shapes[0].placement.model.transform_point3(Vec3::new(0.0, 3.0, 1.0));
        assert!((p0 - expect).length() < 1e-4);
    }
}
