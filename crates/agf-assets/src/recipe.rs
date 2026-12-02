use super::{files, project};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{io::Cursor, path::Path};

fn color(v: &Value) -> Result<[u8; 4]> {
    let s = v
        .as_str()
        .context("missing color")?
        .strip_prefix('#')
        .context("color prefix")?;
    let mut rgba = [255; 4];
    for (i, part) in s.as_bytes().as_chunks::<2>().0.iter().enumerate() {
        rgba[i] = u8::from_str_radix(std::str::from_utf8(part)?, 16)?;
    }
    Ok(rgba)
}
fn token(p: &Value) -> Result<Vec<u8>> {
    let size = p["size_px"].as_u64().unwrap() as u32;
    let border = p["border_px"].as_u64().unwrap() as f32;
    let fill = color(&p["fill_color"])?;
    let edge = color(&p["border_color"])?;
    let radius = size as f32 / 2.;
    let image = image::RgbaImage::from_fn(size, size, |x, y| {
        let dx = x as f32 + 0.5 - radius;
        let dy = y as f32 + 0.5 - radius;
        let distance = if p["shape"] == "circle" {
            dx.hypot(dy)
        } else {
            dx.abs().max(dy.abs())
        };
        image::Rgba(if distance > radius {
            [0; 4]
        } else if distance >= radius - border {
            edge
        } else {
            fill
        })
    });
    let mut bytes = Cursor::new(Vec::new());
    image.write_to(&mut bytes, image::ImageFormat::Png)?;
    Ok(bytes.into_inner())
}
fn house(p: &Value) -> Result<Vec<u8>> {
    let width = p["width_m"].as_f64().unwrap() as f32;
    let depth = p["depth_m"].as_f64().unwrap() as f32;
    let h = p["wall_height_m"].as_f64().unwrap() as f32;
    let roof = p["roof_height_m"].as_f64().unwrap() as f32;
    let (x, z) = (width * 0.5, depth * 0.5);
    let points = [
        [-x, 0., -z],
        [x, 0., -z],
        [x, 0., z],
        [-x, 0., z],
        [-x, h, -z],
        [x, h, -z],
        [x, h, z],
        [-x, h, z],
        [0., h + roof, -z],
        [0., h + roof, z],
    ];
    let wall = [
        0, 1, 2, 0, 2, 3, 0, 4, 5, 0, 5, 1, 1, 5, 6, 1, 6, 2, 2, 6, 7, 2, 7, 3, 3, 7, 4, 3, 4, 0,
        4, 8, 5, 7, 6, 9,
    ];
    let top = [4, 7, 9, 4, 9, 8, 8, 9, 6, 8, 6, 5];
    let mut bytes = Vec::new();
    for point in points {
        for v in point {
            bytes.extend(v.to_le_bytes());
        }
    }
    let positions = bytes.len();
    for i in wall.iter().chain(&top) {
        bytes.extend((*i as u16).to_le_bytes());
    }
    fn linear(channel: u8) -> f64 {
        let n = f64::from(channel) / 255.;
        if n <= 0.04045 {
            n / 12.92
        } else {
            ((n + 0.055) / 1.055).powf(2.4)
        }
    }
    let materials = [&p["wall_color"], &p["roof_color"]].into_iter().map(|v| {
        let [r,g,b,a]=color(v)?;
        Ok(json!({"pbrMetallicRoughness":{"baseColorFactor":[linear(r),linear(g),linear(b),f64::from(a)/255.],"metallicFactor":0,"roughnessFactor":1}}))
    }).collect::<Result<Vec<_>>>()?;
    let document = json!({"asset":{"version":"2.0","generator":"AGF builtin.house v1"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0}],
        "meshes":[{"primitives":[{"attributes":{"POSITION":0},"indices":1,"material":0},{"attributes":{"POSITION":0},"indices":2,"material":1}]}],
        "materials":materials,"buffers":[{"byteLength":bytes.len()}],"bufferViews":[{"buffer":0,"byteLength":positions},{"buffer":0,"byteOffset":positions,"byteLength":wall.len()*2},{"buffer":0,"byteOffset":positions+wall.len()*2,"byteLength":top.len()*2}],
        "accessors":[{"bufferView":0,"componentType":5126,"count":points.len(),"type":"VEC3","min":[-x,0,-z],"max":[x,h+roof,z]},{"bufferView":1,"componentType":5123,"count":wall.len(),"type":"SCALAR"},{"bufferView":2,"componentType":5123,"count":top.len(),"type":"SCALAR"}]});
    let mut j = serde_json::to_vec(&document)?;
    j.resize(j.len().next_multiple_of(4), b' ');
    bytes.resize(bytes.len().next_multiple_of(4), 0);
    let mut glb = b"glTF".to_vec();
    glb.extend(2_u32.to_le_bytes());
    glb.extend(((28 + j.len() + bytes.len()) as u32).to_le_bytes());
    glb.extend((j.len() as u32).to_le_bytes());
    glb.extend(b"JSON");
    glb.extend(j);
    glb.extend((bytes.len() as u32).to_le_bytes());
    glb.extend(b"BIN\0");
    glb.extend(bytes);
    Ok(glb)
}
pub fn build(project_path: &Path, recipe: &Path) -> Result<Value> {
    let config: Value = serde_json::from_slice(&std::fs::read(project_path)?)?;
    project::validate(&config)?;
    ensure!(config["kind"] == "project", "expected project");
    let root = project_path.canonicalize()?;
    let root = root.parent().unwrap();
    let recipe: Value = serde_json::from_slice(&std::fs::read(recipe)?)?;
    let generator = recipe["generator"].as_str().unwrap_or_default();
    if matches!(generator, "builtin.token" | "builtin.house") {
        project::validate(&recipe)?;
    }
    ensure!(
        recipe["kind"] == "recipe" && recipe["generator_version"] == "1",
        "unsupported recipe"
    );
    let file = recipe["output_path"]
        .as_str()
        .context("missing output_path")?;
    let (asset_type, bytes, extra_meta) = match generator {
        "builtin.token" => {
            ensure!(file.ends_with(".png"), "wrong recipe output format");
            ("image", token(&recipe["parameters"])?, json!({}))
        }
        "builtin.house" => {
            ensure!(file.ends_with(".glb"), "wrong recipe output format");
            ("gltf", house(&recipe["parameters"])?, json!({}))
        }
        "builtin.mesh" => {
            ensure!(file.ends_with(".glb"), "wrong recipe output format");
            let spec: crate::mesh_gen::MeshRecipe =
                serde_json::from_value(recipe["parameters"].clone())
                    .context("invalid builtin.mesh parameters")?;
            let built = crate::mesh_gen::build_glb(&spec)?;
            (
                "gltf",
                built.glb_bytes,
                json!({
                    "triangles": built.triangles,
                    "bounds_min": built.bounds_min,
                    "bounds_max": built.bounds_max,
                    "sockets": built.sockets,
                }),
            )
        }
        "builtin.sfx" => {
            ensure!(file.ends_with(".wav"), "wrong recipe output format");
            let spec: crate::synth::SfxRecipe =
                serde_json::from_value(recipe["parameters"].clone())
                    .context("invalid builtin.sfx parameters")?;
            let rate = recipe["sample_rate"].as_u64().unwrap_or(44_100) as u32;
            let pcm = crate::synth::render_sfx(&spec, rate)?;
            let probe = crate::synth::probe_pcm(&pcm, &spec.name);
            (
                "sound",
                pcm.encode_wav(),
                json!({ "acoustic_probe": probe }),
            )
        }
        "builtin.score" => {
            ensure!(file.ends_with(".wav"), "wrong recipe output format");
            let spec: crate::synth::ScoreRecipe =
                serde_json::from_value(recipe["parameters"].clone())
                    .context("invalid builtin.score parameters")?;
            let rate = recipe["sample_rate"].as_u64().unwrap_or(44_100) as u32;
            let rendered = crate::synth::render_score(&spec, rate)?;
            let probe = crate::synth::probe_pcm(&rendered.mix, &spec.title);
            (
                "sound",
                rendered.mix.encode_wav(),
                json!({
                    "stem_names": rendered.stems.keys().cloned().collect::<Vec<_>>(),
                    "acoustic_probe": probe
                }),
            )
        }
        other => anyhow::bail!("unknown recipe generator `{other}`"),
    };
    let hash = format!("sha256:{:x}", Sha256::digest(&bytes));
    let mut entry = json!({"asset_id":recipe["output_asset_id"],"asset_type":asset_type,"source":{"kind":"file","path":file,"sha256":hash},"provenance":recipe["provenance"],"tags":["generated"]});
    match asset_type {
        "image" => {
            entry["image"] = json!({"sampler":"linear","frames":[],"clips":{}});
        }
        "gltf" => {
            entry["gltf"] = json!({"scene_index":0,"clips":{}});
        }
        _ => {}
    }
    let report_path = format!("{file}.build.json");
    let mut report = json!({"recipe_id":recipe["recipe_id"],"generator":generator,"generator_version":recipe["generator_version"],
        "recipe_sha256":format!("sha256:{:x}",Sha256::digest(files::json(&recipe)?)),"sha256":hash,"entry":entry,"artifacts":[file,report_path]});
    if let Some(obj) = extra_meta.as_object()
        && !obj.is_empty()
    {
        report["meta"] = extra_meta;
    }
    let _lock = files::lock(root)?;
    let dest = files::destination(root, file)?;
    let metadata = files::destination(root, &report_path)?;
    if dest.try_exists()? || metadata.try_exists()? {
        let old: Value = serde_json::from_slice(
            &std::fs::read(&metadata)
                .context("recipe output conflict: existing file has no build report")?,
        )?;
        ensure!(
            old["recipe_id"] == recipe["recipe_id"]
                && old["entry"]["asset_id"] == recipe["output_asset_id"],
            "recipe output conflict {file}"
        );
        let previous = project::read_local(root, file)?;
        ensure!(
            old["sha256"] == format!("sha256:{:x}", Sha256::digest(&previous)),
            "recipe output conflict: modified {file}"
        );
        if old == report {
            return Ok(report);
        }
    }
    files::atomic(&dest, &bytes)?;
    files::atomic(&metadata, &files::json(&report)?)?;
    Ok(report)
}
