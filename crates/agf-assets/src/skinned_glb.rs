//! Skinned / animated GLB normalisation for the generated-import path (ADR-026).
//!
//! [`crate::mesh_gen::normalize_glb`] rebuilds a static GLB from flattened triangles, which
//! loses skins, inverse binds and animations. A rigged file instead keeps its whole node graph,
//! skin and animation accessors byte for byte; normalisation (up axis, uniform scale to a target
//! height, grounding and X/Z centring) is one new root node whose transform wraps the original
//! scene roots. The skeleton therefore moves with the mesh by construction: joint world matrices
//! and the skinned mesh node's world matrix both gain the same wrapper, which cancels in
//! `joint_world * inverse_bind * mesh_world^-1` and is applied once to the skinned result.
//! Animation channels are local to their nodes and stay valid.
//!
//! Textures above `max_texture_px` are downsampled (aspect kept, original format kept) and the
//! binary chunk is re-laid out; every accessor keeps its buffer view index.
//!
//! [`merge_clips`] attaches the animations of other GLBs that share the skeleton (Tripo writes
//! one file per clip) by joint name, copying only the sampler accessors.
use anyhow::{Context, Result, bail, ensure};
use glam::{Mat4, Quat, Vec3};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::Cursor;

/// Hard ceiling for any imported texture edge (pixels); per-asset caps are clamped to it.
pub const TEXTURE_PX_CEILING: u32 = 8192;
/// Default texture edge cap for generated hero assets (ADR-026: 8K is kept as the original,
/// the runtime copy is 4K until mip streaming exists).
pub const DEFAULT_GENERATED_TEXTURE_PX: u32 = 4096;

/// Source up axis. glTF is Y-up by specification; `Z` converts a Z-up export.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UpAxis {
    #[default]
    Y,
    Z,
}

/// Options for [`normalize_skinned_glb`].
#[derive(Clone, Copy, Debug, Default)]
pub struct NormalizeOptions {
    /// Uniformly scale so the bind-pose height equals this (metres).
    pub target_height_m: Option<f32>,
    /// Downsample textures whose longer edge exceeds this (clamped to [`TEXTURE_PX_CEILING`]).
    pub max_texture_px: Option<u32>,
    pub up_axis: UpAxis,
}

/// A parsed GLB: JSON document and the binary chunk.
pub struct Glb {
    pub json: Value,
    pub bin: Vec<u8>,
}

impl Glb {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        ensure!(bytes.len() >= 20 && &bytes[..4] == b"glTF", "not a binary glTF");
        let total = u32::from_le_bytes(bytes[8..12].try_into()?) as usize;
        ensure!(total <= bytes.len(), "truncated GLB");
        let mut off = 12;
        let mut json = None;
        let mut bin = Vec::new();
        while off + 8 <= total {
            let len = u32::from_le_bytes(bytes[off..off + 4].try_into()?) as usize;
            let kind = &bytes[off + 4..off + 8];
            let data = bytes.get(off + 8..off + 8 + len).context("GLB chunk out of bounds")?;
            match kind {
                b"JSON" => json = Some(serde_json::from_slice(data)?),
                b"BIN\0" => bin = data.to_vec(),
                _ => {}
            }
            off += 8 + len;
        }
        let json: Value = json.context("GLB without JSON chunk")?;
        ensure!(
            json["buffers"].as_array().is_none_or(|b| b.len() <= 1 && b.iter().all(|b| b.get("uri").is_none())),
            "skinned GLB must keep its data in the single BIN chunk"
        );
        Ok(Self { json, bin })
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let mut js = serde_json::to_vec(&self.json)?;
        js.resize(js.len().next_multiple_of(4), b' ');
        let mut bin = self.bin.clone();
        bin.resize(bin.len().next_multiple_of(4), 0);
        let total = 12 + 8 + js.len() + if bin.is_empty() { 0 } else { 8 + bin.len() };
        let mut out = Vec::with_capacity(total);
        out.extend_from_slice(b"glTF");
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&(total as u32).to_le_bytes());
        out.extend_from_slice(&(js.len() as u32).to_le_bytes());
        out.extend_from_slice(b"JSON");
        out.extend_from_slice(&js);
        if !bin.is_empty() {
            out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
            out.extend_from_slice(b"BIN\0");
            out.extend_from_slice(&bin);
        }
        Ok(out)
    }

    fn view(&self, index: usize) -> Result<&[u8]> {
        let v = &self.json["bufferViews"][index];
        let off = v["byteOffset"].as_u64().unwrap_or(0) as usize;
        let len = v["byteLength"].as_u64().context("bufferView without byteLength")? as usize;
        self.bin.get(off..off + len).context("bufferView out of bounds")
    }

    /// Append `data` as a new buffer view (4-byte aligned); returns its index.
    fn push_view(&mut self, data: &[u8], stride: Option<u64>) -> usize {
        self.bin.resize(self.bin.len().next_multiple_of(4), 0);
        let off = self.bin.len();
        self.bin.extend_from_slice(data);
        let views = self.json["bufferViews"].as_array_mut().expect("bufferViews");
        let mut v = json!({"buffer": 0, "byteOffset": off, "byteLength": data.len()});
        if let Some(s) = stride {
            v["byteStride"] = json!(s);
        }
        views.push(v);
        views.len() - 1
    }

    /// Re-lay out the BIN chunk with `replace` substituting whole buffer views.
    fn relayout(&mut self, replace: &BTreeMap<usize, Vec<u8>>) -> Result<()> {
        let n = self.json["bufferViews"].as_array().map_or(0, Vec::len);
        let mut bin = Vec::with_capacity(self.bin.len());
        let mut placed = Vec::with_capacity(n);
        for i in 0..n {
            let data = match replace.get(&i) {
                Some(d) => d.as_slice(),
                None => self.view(i)?,
            };
            bin.resize(bin.len().next_multiple_of(4), 0);
            placed.push((bin.len(), data.len()));
            bin.extend_from_slice(data);
        }
        for (i, (off, len)) in placed.into_iter().enumerate() {
            let v = &mut self.json["bufferViews"][i];
            v["byteOffset"] = json!(off);
            v["byteLength"] = json!(len);
        }
        self.bin = bin;
        if let Some(b) = self.json["buffers"].get_mut(0) {
            b["byteLength"] = json!(self.bin.len());
        }
        Ok(())
    }

    pub fn has_rig(&self) -> bool {
        self.json["skins"].as_array().is_some_and(|s| !s.is_empty())
            || self.json["animations"].as_array().is_some_and(|a| !a.is_empty())
    }
}

/// Whether a GLB carries skins or animations (and so must take the skinned import path).
pub fn is_rigged(glb_bytes: &[u8]) -> bool {
    Glb::parse(glb_bytes).is_ok_and(|g| g.has_rig())
}

/// Bind-pose vertex positions in scene space (all primitives, through `model::load`).
pub(crate) fn bind_positions(glb: &[u8]) -> Result<Vec<Vec3>> {
    let mesh = crate::model::load_with(
        glb,
        &crate::model::LoadOptions { max_texture_px: Some(TEXTURE_PX_CEILING), ..Default::default() },
        |uri| bail!("external URI `{uri}` unsupported"),
    )?;
    let lo = Vec3::from(mesh.bounds[0]);
    let ext = Vec3::from(mesh.bounds[1]) - lo;
    let ext = Vec3::select(ext.cmpgt(Vec3::splat(1e-8)), ext, Vec3::ONE);
    Ok(mesh.parts.iter().flat_map(|p| p.vertices.iter().map(move |v| lo + Vec3::from(v.position) * ext)).collect())
}

/// Downsample `bytes` so the longer edge is at most `cap`, keeping the encoding.
pub fn cap_image(bytes: &[u8], cap: u32) -> Result<Option<(Vec<u8>, [u32; 2], [u32; 2])>> {
    let reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let format = reader.format().context("unknown image format")?;
    let (w, h) = reader.into_dimensions()?;
    if w.max(h) <= cap {
        return Ok(None);
    }
    let s = cap as f64 / w.max(h) as f64;
    let (nw, nh) = (((w as f64 * s).round() as u32).max(1), ((h as f64 * s).round() as u32).max(1));
    let img = image::load_from_memory(bytes)?;
    let small = img.resize_exact(nw, nh, image::imageops::FilterType::Triangle);
    let mut out = Vec::new();
    match format {
        image::ImageFormat::Jpeg => {
            let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 92);
            small.to_rgb8().write_with_encoder(enc)?;
        }
        _ => small.write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)?,
    }
    Ok(Some((out, [w, h], [nw, nh])))
}

/// Normalise a rigged GLB (see the module docs). Returns `(glb, report)`; the report is the
/// static audit plus a `skin` section (joints, influences, weight sums, inverse binds, clips).
pub fn normalize_skinned_glb(glb_bytes: &[u8], opts: &NormalizeOptions) -> Result<(Vec<u8>, Value)> {
    if let Some(h) = opts.target_height_m {
        ensure!(h.is_finite() && h > 0.0, "target_height_m must be finite and positive");
    }
    let mut g = Glb::parse(glb_bytes)?;
    ensure!(g.has_rig(), "normalize_skinned_glb needs skins or animations");

    // Texture cap: replace oversized image views, then re-lay out the BIN chunk.
    let cap = opts.max_texture_px.unwrap_or(TEXTURE_PX_CEILING).clamp(1, TEXTURE_PX_CEILING);
    let mut replace = BTreeMap::new();
    let mut textures = Vec::new();
    for img in g.json["images"].as_array().cloned().unwrap_or_default() {
        let view = img["bufferView"].as_u64().context("skinned GLB images must be embedded")? as usize;
        match cap_image(g.view(view)?, cap)? {
            Some((bytes, from, to)) => {
                textures.push(json!({"from": from, "to": to}));
                replace.insert(view, bytes);
            }
            None => {
                let (w, h) = image::ImageReader::new(Cursor::new(g.view(view)?)).with_guessed_format()?.into_dimensions()?;
                textures.push(json!({"from": [w, h], "to": [w, h]}));
            }
        }
    }
    if !replace.is_empty() {
        g.relayout(&replace)?;
    }

    // Normalising wrapper: rotation (up axis), then ground/centre/scale from the bind pose.
    let rot = match opts.up_axis {
        UpAxis::Y => Quat::IDENTITY,
        UpAxis::Z => Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2),
    };
    let pts = bind_positions(&g.to_bytes()?)?;
    ensure!(!pts.is_empty(), "rigged GLB has no geometry");
    let (mut lo, mut hi) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
    for p in &pts {
        let q = rot * *p;
        lo = lo.min(q);
        hi = hi.max(q);
    }
    let height = hi.y - lo.y;
    let scale = match opts.target_height_m {
        Some(t) => {
            ensure!(height > 1e-6, "cannot scale a flat mesh to target_height_m");
            t / height
        }
        None => 1.0,
    };
    let shift = Vec3::new((lo.x + hi.x) * 0.5, lo.y, (lo.z + hi.z) * 0.5);
    let wrapper = Mat4::from_scale(Vec3::splat(scale)) * Mat4::from_translation(-shift) * Mat4::from_quat(rot);
    let (s, r, t) = wrapper.to_scale_rotation_translation();
    let scene_index = g.json["scene"].as_u64().unwrap_or(0) as usize;
    let roots = g.json["scenes"][scene_index]["nodes"].clone();
    ensure!(roots.as_array().is_some_and(|r| !r.is_empty()), "scene without root nodes");
    let nodes = g.json["nodes"].as_array_mut().context("GLB without nodes")?;
    nodes.push(json!({
        "name": "agf_normalize",
        "children": roots,
        "translation": t.to_array(),
        "rotation": r.to_array(),
        "scale": s.to_array(),
    }));
    let wrapper_index = nodes.len() - 1;
    g.json["scenes"][scene_index]["nodes"] = json!([wrapper_index]);
    g.json["asset"]["generator"] = json!("AGF agf-mesh/0.1 normalize-skinned-glb");
    let out = g.to_bytes()?;

    let mut report = crate::mesh_gen::audit_glb(&out)?;
    let skin = skin_report(&out)?;
    if let Some(o) = report.as_object_mut() {
        o.insert("scale_applied".into(), json!(scale));
        o.insert("target_height_m".into(), opts.target_height_m.map_or(Value::Null, |h| json!(h)));
        o.insert("up_axis".into(), json!(opts.up_axis));
        o.insert("max_texture_px".into(), json!(cap));
        o.insert("textures_capped".into(), json!(textures));
        o.insert("skin".into(), skin);
    }
    Ok((out, report))
}

/// Skin summary of a GLB: joints per skin, max influences, weight-sum error, inverse binds and
/// clips. Fails if weights are invalid or inverse binds are missing/non-finite.
pub fn skin_report(glb_bytes: &[u8]) -> Result<Value> {
    let g = gltf::Gltf::from_slice(glb_bytes)?;
    let blob = g.blob.as_deref().unwrap_or(&[]);
    let get = |b: gltf::Buffer<'_>| (b.index() == 0).then_some(blob);
    let mut skins = Vec::new();
    for skin in g.skins() {
        let joints = skin.joints().count();
        let ibm: Vec<_> = skin.reader(get).read_inverse_bind_matrices().context("skin without inverse binds")?.collect();
        ensure!(ibm.len() == joints, "inverse bind count {} != joints {joints}", ibm.len());
        ensure!(ibm.iter().flatten().flatten().all(|v| v.is_finite()), "non-finite inverse bind");
        skins.push(json!({"joints": joints, "inverse_binds": ibm.len()}));
    }
    let (mut vertices, mut max_inf, mut worst) = (0usize, 0usize, 0f32);
    for mesh in g.meshes() {
        for prim in mesh.primitives() {
            let r = prim.reader(get);
            let (Some(w), Some(j)) = (r.read_weights(0), r.read_joints(0)) else { continue };
            for (w, _j) in w.into_f32().zip(j.into_u16()) {
                vertices += 1;
                max_inf = max_inf.max(w.iter().filter(|v| **v > 0.0).count());
                worst = worst.max((w.iter().sum::<f32>() - 1.0).abs());
            }
        }
    }
    let clips: Vec<_> = g
        .animations()
        .map(|a| {
            let mut dur = 0f32;
            for ch in a.channels() {
                if let Some(t) = ch.reader(get).read_inputs() {
                    dur = dur.max(t.fold(0f32, f32::max));
                }
            }
            json!({"name": a.name().unwrap_or(""), "channels": a.channels().count(), "duration_s": dur})
        })
        .collect();
    Ok(json!({
        "skins": skins,
        "skinned_vertices": vertices,
        "max_influences": max_inf,
        "max_weight_sum_error": worst,
        "clips": clips,
    }))
}

/// Attach the animations of `clips` (other GLBs sharing the skeleton) to `base`, matching
/// channel targets by node name. `rename` optionally names each imported clip.
pub fn merge_clips(base: &[u8], clips: &[(&[u8], Option<&str>)]) -> Result<Vec<u8>> {
    let mut g = Glb::parse(base)?;
    let names: BTreeMap<String, usize> = g.json["nodes"]
        .as_array()
        .context("base GLB without nodes")?
        .iter()
        .enumerate()
        .filter_map(|(i, n)| n["name"].as_str().map(|s| (s.to_string(), i)))
        .collect();
    if g.json.get("animations").is_none() {
        g.json["animations"] = json!([]);
    }
    if g.json.get("accessors").is_none() {
        g.json["accessors"] = json!([]);
    }
    for (bytes, rename) in clips {
        let src = Glb::parse(bytes)?;
        let anims = src.json["animations"].as_array().cloned().unwrap_or_default();
        ensure!(!anims.is_empty(), "clip GLB carries no animation");
        for mut anim in anims {
            let mut acc_map: BTreeMap<u64, usize> = BTreeMap::new();
            let samplers = anim["samplers"].as_array_mut().context("animation without samplers")?;
            for s in samplers.iter_mut() {
                for key in ["input", "output"] {
                    let a = s[key].as_u64().context("sampler accessor")?;
                    let new = match acc_map.get(&a) {
                        Some(&n) => n,
                        None => {
                            let acc = &src.json["accessors"][a as usize];
                            ensure!(acc.get("sparse").is_none(), "sparse animation accessors unsupported");
                            let view = acc["bufferView"].as_u64().context("accessor without view")? as usize;
                            let stride = src.json["bufferViews"][view]["byteStride"].as_u64();
                            let data = src.view(view)?.to_vec();
                            let v = g.push_view(&data, stride);
                            let mut acc = acc.clone();
                            acc["bufferView"] = json!(v);
                            let list = g.json["accessors"].as_array_mut().expect("accessors");
                            list.push(acc);
                            let n = list.len() - 1;
                            acc_map.insert(a, n);
                            n
                        }
                    };
                    s[key] = json!(new);
                }
            }
            for ch in anim["channels"].as_array_mut().context("animation without channels")? {
                let node = ch["target"]["node"].as_u64().context("channel without node")? as usize;
                let name = src.json["nodes"][node]["name"].as_str().context("clip target node without a name")?;
                let to = *names.get(name).with_context(|| format!("clip targets `{name}`, not in the base skeleton"))?;
                ch["target"]["node"] = json!(to);
            }
            if let Some(n) = rename {
                anim["name"] = json!(n);
            }
            g.json["animations"].as_array_mut().expect("animations").push(anim);
        }
    }
    if let Some(b) = g.json["buffers"].get_mut(0) {
        b["byteLength"] = json!(g.bin.len());
    }
    g.to_bytes()
}

#[cfg(test)]
pub(crate) mod tests;
