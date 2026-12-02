use super::*;
use glam::Vec4;

/// A skinned strip: 2 joints (`root` at y = 0, `bend` at y = 1 under `root`), 6 vertices in
/// three rows (y = 0, 1, 2, the middle row split 50/50), a 64x48 PNG base colour, an armature
/// node with a 2x scale and an offset, and optionally a `bend` rotation clip.
pub(crate) fn skinned_strip(clip: Option<&str>) -> Vec<u8> {
    let mut bin = Vec::new();
    let mut views = Vec::new();
    let mut accessors = Vec::new();
    let mut push = |bytes: Vec<u8>, count: usize, ty: &str, ctype: u32, minmax: Option<(Vec<f32>, Vec<f32>)>| {
        bin.resize(bin.len().next_multiple_of(4), 0);
        let off = bin.len();
        bin.extend_from_slice(&bytes);
        views.push(json!({"buffer": 0, "byteOffset": off, "byteLength": bytes.len()}));
        let mut a = json!({"bufferView": views.len() - 1, "componentType": ctype, "count": count, "type": ty});
        if let Some((lo, hi)) = minmax {
            a["min"] = json!(lo);
            a["max"] = json!(hi);
        }
        accessors.push(a);
        accessors.len() - 1
    };
    let f = |v: &[f32]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
    let pos = [[0., 0., 0.], [0.2, 0., 0.], [0., 1., 0.], [0.2, 1., 0.], [0., 2., 0.], [0.2, 2., 0.]];
    let p = push(f(&pos.concat()), 6, "VEC3", 5126, Some((vec![0., 0., 0.], vec![0.2, 2., 0.])));
    let n = push(f(&[[0f32, 0., 1.]; 6].concat()), 6, "VEC3", 5126, None);
    let uv = push(f(&[[0f32, 1.], [1., 1.], [0., 0.5], [1., 0.5], [0., 0.], [1., 0.]].concat()), 6, "VEC2", 5126, None);
    let joints: Vec<u8> = [[0u16, 1, 0, 0]; 6].concat().iter().flat_map(|v| v.to_le_bytes()).collect();
    let j = push(joints, 6, "VEC4", 5123, None);
    let w = push(f(&[[1., 0., 0., 0.], [1., 0., 0., 0.], [0.5, 0.5, 0., 0.], [0.5, 0.5, 0., 0.], [0., 1., 0., 0.], [0., 1., 0., 0.]].concat()), 6, "VEC4", 5126, None);
    let idx: Vec<u8> = [0u16, 1, 3, 0, 3, 2, 2, 3, 5, 2, 5, 4].iter().flat_map(|v| v.to_le_bytes()).collect();
    let i = push(idx, 12, "SCALAR", 5123, None);
    // Inverse binds in skeleton space (joint world = armature * local; the armature is applied
    // to the mesh too, so inverse binds are relative to the skin's common root).
    let ibm: Vec<f32> = [Mat4::IDENTITY, Mat4::from_translation(-Vec3::Y)].iter().flat_map(|m| m.to_cols_array()).collect();
    let ib = push(f(&ibm), 2, "MAT4", 5126, None);
    let mut doc = json!({
        "asset": {"version": "2.0"},
        "scene": 0,
        "scenes": [{"nodes": [0]}],
        "nodes": [
            {"name": "Armature", "children": [1, 2], "translation": [3., 1., -2.], "scale": [2., 2., 2.]},
            {"name": "strip", "mesh": 0, "skin": 0},
            {"name": "root", "children": [3]},
            {"name": "bend", "translation": [0., 1., 0.]}
        ],
        "skins": [{"joints": [2, 3], "inverseBindMatrices": ib}],
        "meshes": [{"primitives": [{"attributes": {"POSITION": p, "NORMAL": n, "TEXCOORD_0": uv, "JOINTS_0": j, "WEIGHTS_0": w}, "indices": i, "material": 0}]}],
        "materials": [{"pbrMetallicRoughness": {"baseColorTexture": {"index": 0}, "metallicFactor": 0.0}}],
        "textures": [{"source": 0}],
        "images": [{"bufferView": 0, "mimeType": "image/png"}],
    });
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(64, 48, image::Rgba([200, 100, 50, 255]))
        .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    // One view and one (unused, valid) accessor per push: the view index equals the accessor's.
    let img = push(png, 1, "SCALAR", 5121, None);
    doc["images"][0]["bufferView"] = json!(img);
    if let Some(name) = clip {
        let t = push(f(&[0., 1.]), 2, "SCALAR", 5126, Some((vec![0.], vec![1.])));
        let q = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
        let r = push(f(&[0., 0., 0., 1., q.x, q.y, q.z, q.w]), 2, "VEC4", 5126, None);
        doc["animations"] = json!([{"name": name, "samplers": [{"input": t, "output": r}], "channels": [{"sampler": 0, "target": {"node": 3, "path": "rotation"}}]}]);
    }
    doc["bufferViews"] = json!(views);
    doc["accessors"] = json!(accessors);
    doc["buffers"] = json!([{"byteLength": bin.len()}]);
    Glb { json: doc, bin }.to_bytes().unwrap()
}

fn load(glb: &[u8]) -> agf_core::mesh::Mesh {
    crate::model::load(glb, None, |u| bail!("unexpected {u}")).unwrap()
}

/// Skinned scene-space positions of the mesh at `seconds` with `clip` playing.
fn posed(mesh: &agf_core::mesh::Mesh, clip: Option<usize>, seconds: f32) -> Vec<Vec3> {
    let rig = mesh.rig.as_ref().unwrap();
    let play = clip.map(|c| agf_core::animation::Playback { clip: c, speed: 1.0, looping: false, start: 0.0 });
    let pal = rig.palette(play, seconds);
    let lo = Vec3::from(mesh.bounds[0]);
    let ext = Vec3::from(mesh.bounds[1]) - lo;
    mesh.parts[0]
        .vertices
        .iter()
        .map(|v| {
            let p = Vec3::from(v.position).extend(1.0);
            let m: Vec4 = (0..4).map(|k| pal[v.joints[k] as usize] * p * v.weights[k]).fold(Vec4::ZERO, |a, b| a + b);
            lo + m.truncate() * ext
        })
        .collect()
}

#[test]
fn skin_inverse_binds_and_clips_survive_normalisation() {
    let raw = skinned_strip(Some("bend"));
    assert!(is_rigged(&raw));
    // The generated-import entry point dispatches rigged files to the skinned path.
    let (glb, report) = crate::mesh_gen::normalize_glb(&raw, Some(1.0)).unwrap();
    let skin = &report["skin"];
    assert_eq!(skin["skins"][0]["joints"], 2);
    assert_eq!(skin["skins"][0]["inverse_binds"], 2);
    assert!(skin["max_weight_sum_error"].as_f64().unwrap() < 1e-6);
    assert_eq!(skin["max_influences"], 2);
    assert_eq!(skin["clips"][0]["name"], "bend");
    assert!(report["grounded"].as_bool().unwrap() && report["centered_xz"].as_bool().unwrap(), "{report}");
    let m = load(&glb);
    let rig = m.rig.as_ref().unwrap();
    assert_eq!(rig.bindings.len(), 2);
    assert_eq!(rig.clips.len(), 1);
    let h = m.bounds[1][1] - m.bounds[0][1];
    assert!((h - 1.0).abs() < 1e-4, "height {h}");
    assert!(m.parts[0].vertices.iter().all(|v| (v.weights.iter().sum::<f32>() - 1.0).abs() < 1e-6));
    // Bind pose reproduces the normalised mesh; the clip bends the top row about the middle
    // joint, scaled with the mesh: raw strip 2 m tall at armature scale 2 -> 4 m -> 1 m.
    let rest = posed(&m, None, 0.0);
    assert!(rest[4].distance(Vec3::new(-0.05, 1.0, 0.0)) < 1e-4, "{:?}", rest[4]);
    let bent = posed(&m, Some(0), 1.0);
    // Rotating +90 deg about Z at the middle joint (y = 0.5) sends the top (0.5 above) to -X.
    assert!(bent[4].distance(Vec3::new(-0.05 - 0.5, 0.5, 0.0)) < 1e-3, "{:?}", bent[4]);
    // Same motion before normalisation, scaled by the normalisation factor.
    let raw_mesh = load(&raw);
    let a = posed(&raw_mesh, Some(0), 1.0);
    let b = posed(&raw_mesh, None, 0.0);
    let s = report["scale_applied"].as_f64().unwrap() as f32;
    assert!(((a[4] - b[4]) * s).distance(bent[4] - rest[4]) < 1e-3);
}

#[test]
fn textures_are_capped_and_the_binary_chunk_relaid() {
    let raw = skinned_strip(None);
    let (glb, report) = normalize_skinned_glb(&raw, &NormalizeOptions { max_texture_px: Some(32), ..Default::default() }).unwrap();
    assert_eq!(report["textures_capped"][0]["to"], json!([32, 24]));
    let m = load(&glb);
    let t = m.parts[0].material.texture.as_ref().unwrap();
    assert_eq!((t.width, t.height), (32, 24));
    assert_eq!(m.rig.as_ref().unwrap().bindings.len(), 2);
    // Loader-side cap: a manifest `max_texture_px` downsamples on load instead of rejecting.
    let small = crate::model::load_with(&raw, &crate::model::LoadOptions { max_texture_px: Some(16), ..Default::default() }, |u| bail!("{u}")).unwrap();
    let t = small.parts[0].material.texture.as_ref().unwrap();
    assert_eq!((t.width, t.height), (16, 12));
}

#[test]
fn z_up_sources_are_rotated_to_y_up() {
    let raw = skinned_strip(None);
    let (glb, _) = normalize_skinned_glb(&raw, &NormalizeOptions { up_axis: UpAxis::Z, ..Default::default() }).unwrap();
    let m = load(&glb);
    // The 4 m tall (along source Y) strip lies along Z after the Z-up conversion; Y is flat.
    let ext = Vec3::from(m.bounds[1]) - Vec3::from(m.bounds[0]);
    assert!(ext.y < 1e-4 && (ext.z - 4.0).abs() < 1e-3, "{ext}");
}

#[test]
fn clips_from_other_files_merge_by_joint_name() {
    let base = skinned_strip(None);
    let walk = skinned_strip(Some("anything"));
    let merged = merge_clips(&base, &[(&walk, Some("walk")), (&walk, Some("idle"))]).unwrap();
    let m = load(&merged);
    let names: Vec<_> = m.rig.as_ref().unwrap().clips.iter().map(|c| c.name.clone()).collect();
    assert_eq!(names, ["walk", "idle"]);
    // A clip that targets a joint the base does not have is rejected.
    let mut g = Glb::parse(&walk).unwrap();
    g.json["nodes"][3]["name"] = json!("other");
    assert!(merge_clips(&base, &[(&g.to_bytes().unwrap(), None)]).is_err());
}

/// The Tripo wyvern and fighter (records outside the repo; run with `--ignored`).
fn tripo(name: &str) -> Option<Vec<u8>> {
    let dir = std::env::var("AGF_TRIPO_GLB_DIR").unwrap_or_else(|_| "../rge-support/records/tripo/glb".into());
    std::fs::read(std::path::Path::new(&dir).join(name)).ok()
}

#[test]
#[ignore = "reads the Tripo GLBs from the records directory"]
fn tripo_wyvern_and_fighter_keep_their_skins() {
    for (file, joints, height) in [("wyvern_rig_4k.glb", 56, 3.0f32), ("fighter_hero_rig_4k.glb", 65, 1.8)] {
        let Some(raw) = tripo(file) else { continue };
        let (glb, report) = crate::mesh_gen::normalize_glb(&raw, Some(height)).unwrap();
        assert_eq!(report["skin"]["skins"][0]["joints"], joints, "{file}");
        assert!(report["skin"]["max_weight_sum_error"].as_f64().unwrap() < 1e-3, "{file}");
        assert!(report["skin"]["max_influences"].as_u64().unwrap() <= 4);
        let m = load(&glb);
        assert_eq!(m.rig.as_ref().unwrap().bindings.len(), joints);
        assert!((m.bounds[1][1] - m.bounds[0][1] - height).abs() < 1e-3);
        assert!(m.bounds[0][1].abs() < 1e-3);
    }
}

/// P-4 bug repro: the raw (not normalised) Tripo wyvern through the state routine; every
/// joint must stay near the mesh bounds in every state.
#[test]
#[ignore = "reads the Tripo GLBs from the records directory"]
fn tripo_wyvern_states_keep_joints_near_the_mesh() {
    use agf_core::flight::*;
    let Some(raw) = tripo("wyvern_rig_4k.glb") else { return };
    let mesh = crate::model::load(&raw, Some(0), |u| bail!("{u}")).unwrap();
    let rig = mesh.rig.as_ref().unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let map = agf_core::skeleton::SkeletonMap::from_json(&std::fs::read(root.join("rigs/wyvern_rig.skeleton.json")).unwrap()).unwrap().resolve(rig).unwrap();
    let params: FlightParams = serde_json::from_slice(&std::fs::read(root.join("motion/wyvern_flight.json")).unwrap()).unwrap();
    let routine: Value = serde_json::from_slice(&std::fs::read(root.join("motion/wyvern_routine.json")).unwrap()).unwrap();
    let keys: Vec<StateKey> = serde_json::from_value(routine["states"].clone()).unwrap();
    let period = routine["period_s"].as_f64().unwrap() as f32;
    let d = std::sync::Arc::new(FlightDriver::new(rig, map.clone(), params).unwrap().with_states(keys, Some(period)).unwrap());
    let mut r = rig.clone();
    r.driver = Some(d.clone());
    let joints: Vec<usize> = rig.bindings.iter().map(|b| b.0).collect();
    let rest = rig.world(&rig.rest_pose());
    let size = (Vec3::from(mesh.bounds[1]) - Vec3::from(mesh.bounds[0])).length();
    let centre = (Vec3::from(mesh.bounds[1]) + Vec3::from(mesh.bounds[0])) * 0.5;
    let mut t = 0.0;
    while t < period {
        let w = r.world(&r.pose(None, t));
        for &j in &joints {
            let p = w[j].w_axis.truncate();
            assert!(p.distance(centre) < 1.5 * size, "t={t} {:?}: joint {} at {p} (rest {}), mesh size {size}", d.wing_phase(t).0, rig.nodes[j].name, rest[j].w_axis.truncate());
        }
        t += 0.25;
    }
}
