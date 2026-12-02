use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::Path;

pub fn source(path: &Path) -> Result<Value> {
    let path = path.canonicalize()?;
    let root = path.parent().context("missing source parent")?;
    let bytes = super::project::read_local(
        root,
        path.file_name()
            .and_then(|v| v.to_str())
            .context("invalid filename")?,
    )?;
    let hash = format!("sha256:{:x}", Sha256::digest(&bytes));
    match path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "glb" | "gltf" => {
            let mut dependencies = Vec::new();
            let m = super::model::load(&bytes, None, |p| {
                let b = super::project::read_local(root, p)?;
                dependencies
                    .push(json!({"path":p,"sha256":format!("sha256:{:x}",Sha256::digest(&b))}));
                Ok(b)
            })?;
            let clips: Vec<_> = m
                .rig
                .iter()
                .flat_map(|r| &r.clips)
                .enumerate()
                .map(|(i, c)| json!({"index":i,"name":c.name,"duration_seconds":c.duration}))
                .collect();
            Ok(
                json!({"asset_type":"gltf","sha256":hash,"bounds":m.bounds,"primitives":m.parts.len(),"triangles":m.parts.iter().map(|p|p.indices.len()/3).sum::<usize>(),"vertices":m.parts.iter().map(|p|p.vertices.len()).sum::<usize>(),"clips":clips,"dependencies":dependencies}),
            )
        }
        "wav" => {
            let clip = super::audio::Clip::decode(&bytes)?;
            Ok(
                json!({"asset_type":"audio","encoding":"PCM16","channels":clip.channels,"sample_rate":clip.rate,"duration_ms":clip.duration_ms(),"sha256":hash,"dependencies":[]}),
            )
        }
        "tmj" => {
            let deps = super::tiled::inputs(&bytes, |p| super::project::read_local(root, p))?;
            let m = super::tiled::TileMap::load(&bytes, &deps)?;
            Ok(
                json!({"asset_type":"tilemap","sha256":hash,"map":m.info(),"dependencies":deps.iter().map(|(p,b)|json!({"path":p,"sha256":format!("sha256:{:x}",Sha256::digest(b))})).collect::<Vec<_>>()}),
            )
        }
        "png" | "jpg" | "jpeg" => {
            let img = super::model::image(&bytes)?;
            Ok(
                json!({"asset_type":"image","sha256":hash,"width":img.width,"height":img.height,"rgba8_bytes":img.rgba.len(),"dependencies":[]}),
            )
        }
        _ => bail!("unsupported asset extension"),
    }
}
