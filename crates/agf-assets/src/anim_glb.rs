//! Animation-only GLBs for retargeted clips (`agf anim retarget`).
//!
//! [`load_rig`] reads a rigged GLB's skeleton and clips without decoding textures or building
//! meshes. [`clip_glb`] writes one clip as a small GLB holding only the destination node
//! hierarchy (names and rest transforms; no meshes, skins or images) and the animation, the
//! shape [`crate::skinned_glb::merge_clips`] attaches by joint name (`actors[].motion.extra_clips`).
use agf_core::animation::{Clip, Interpolation, Property, Rig};
use anyhow::{Context, Result, ensure};
use glam::{Mat4, Vec3};
use serde_json::{Value, json};

/// Skeleton and clips of a rigged GLB (bindings from the skins; no textures decoded).
pub fn load_rig(glb: &[u8]) -> Result<Rig> {
    let g = gltf::Gltf::from_slice(glb)?;
    let blob = g.blob.clone().unwrap_or_default();
    let mut rig = crate::rig::load(&g, &[blob.clone()])?.context("GLB has no skin or animation")?;
    let world = rig.world(&rig.rest_pose());
    for n in g.nodes() {
        let Some(skin) = n.skin() else { continue };
        let inv: Vec<Mat4> = skin
            .reader(|_| Some(&blob))
            .read_inverse_bind_matrices()
            .map(|v| v.map(|m| Mat4::from_cols_array_2d(&m)).collect())
            .unwrap_or_else(|| vec![Mat4::IDENTITY; skin.joints().count()]);
        for (j, m) in skin.joints().zip(inv) {
            rig.bindings.push((j.index(), m * world[n.index()].inverse()));
        }
    }
    Ok(rig)
}

/// Bind-pose mesh height (scene units) of a GLB, for converting model units to metres.
pub fn bind_height(glb: &[u8]) -> Result<f32> {
    let pts = crate::skinned_glb::bind_positions(glb)?;
    let (lo, hi) = pts.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), p| (lo.min(p.y), hi.max(p.y)));
    ensure!(hi > lo, "flat mesh");
    Ok(hi - lo)
}

/// One clip as an animation-only GLB on `base`'s node hierarchy.
pub fn clip_glb(base: &[u8], clip: &Clip) -> Result<Vec<u8>> {
    let src = crate::skinned_glb::Glb::parse(base)?;
    let nodes: Vec<Value> = src.json["nodes"]
        .as_array()
        .context("base GLB without nodes")?
        .iter()
        .map(|n| {
            let mut o = serde_json::Map::new();
            for k in ["name", "children", "translation", "rotation", "scale", "matrix"] {
                if let Some(v) = n.get(k) {
                    o.insert(k.into(), v.clone());
                }
            }
            Value::Object(o)
        })
        .collect();
    let mut bin: Vec<u8> = Vec::new();
    let mut views = Vec::new();
    let mut accessors = Vec::new();
    let mut push = |data: Vec<f32>, kind: &str, count: usize, minmax: Option<(f32, f32)>| -> usize {
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        let off = bin.len();
        for v in &data {
            bin.extend_from_slice(&v.to_le_bytes());
        }
        views.push(json!({"buffer": 0, "byteOffset": off, "byteLength": data.len() * 4}));
        let mut a = json!({"bufferView": views.len() - 1, "componentType": 5126, "count": count, "type": kind});
        if let Some((lo, hi)) = minmax {
            a["min"] = json!([lo]);
            a["max"] = json!([hi]);
        }
        accessors.push(a);
        accessors.len() - 1
    };
    let mut samplers = Vec::new();
    let mut channels = Vec::new();
    for c in &clip.curves {
        ensure!(c.interpolation != Interpolation::Cubic, "cubic curves are not written");
        let input = push(c.times.clone(), "SCALAR", c.times.len(), Some((c.times[0], *c.times.last().unwrap())));
        let (kind, path, data): (&str, &str, Vec<f32>) = match c.property {
            Property::Rotation => ("VEC4", "rotation", c.values.iter().flat_map(|v| v.to_array()).collect()),
            Property::Translation => ("VEC3", "translation", c.values.iter().flat_map(|v| v.truncate().to_array()).collect()),
            Property::Scale => ("VEC3", "scale", c.values.iter().flat_map(|v| v.truncate().to_array()).collect()),
        };
        let output = push(data, kind, c.values.len(), None);
        let interp = if c.interpolation == Interpolation::Step { "STEP" } else { "LINEAR" };
        samplers.push(json!({"input": input, "output": output, "interpolation": interp}));
        channels.push(json!({"sampler": samplers.len() - 1, "target": {"node": c.node, "path": path}}));
    }
    let scene = src.json["scene"].as_u64().unwrap_or(0) as usize;
    let mut out = crate::skinned_glb::Glb {
        json: json!({
            "asset": {"version": "2.0", "generator": "AGF agf anim retarget"},
            "scene": 0,
            "scenes": [{"nodes": src.json["scenes"][scene]["nodes"].clone()}],
            "nodes": nodes,
            "animations": [{"name": clip.name, "samplers": samplers, "channels": channels}],
            "accessors": accessors,
            "bufferViews": views,
            "buffers": [{"byteLength": bin.len()}],
        }),
        bin,
    };
    out.json["buffers"][0]["byteLength"] = json!(out.bin.len());
    out.to_bytes()
}

/// Model-space position of `node` in the rest pose (helper for reports).
pub fn rest_position(rig: &Rig, node: usize) -> Vec3 {
    rig.world(&rig.rest_pose())[node].w_axis.truncate()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_written_clip_merges_back_and_samples_identically() {
        let base = crate::skinned_glb::tests::skinned_strip(Some("bend"));
        let rig = load_rig(&base).unwrap();
        let mut clip = rig.clips[0].clone();
        clip.name = "copy".into();
        let one = clip_glb(&base, &clip).unwrap();
        assert!(one.len() < base.len());
        let merged = crate::skinned_glb::merge_clips(&base, &[(&one, Some("copy"))]).unwrap();
        let r2 = load_rig(&merged).unwrap();
        let c = r2.clips.iter().position(|c| c.name == "copy").unwrap();
        for t in [0.0, 0.3, 0.9] {
            let (mut a, mut b) = (rig.rest_pose(), r2.rest_pose());
            rig.sample_clip(0, t, &mut a);
            r2.sample_clip(c, t, &mut b);
            for (x, y) in a.0.iter().zip(&b.0) {
                assert!(x.r.angle_between(y.r) < 1e-5 && x.t.distance(y.t) < 1e-5);
            }
        }
    }
}
