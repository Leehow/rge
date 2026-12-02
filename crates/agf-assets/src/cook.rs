//! Platform-independent CPU artifacts. Each published index names immutable, verified blobs.
use super::{Project, files, model, project::read_local};
use agf_core::mesh::{Image, Mesh};
use anyhow::{Context, Result, ensure};
use bincode::Options;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

const FORMAT: &str = "agf-cpu/6.pbr5-uv2-tangent1-imp1-wind1-weather2-detail1-budget1";
fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn hex(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn encoding() -> impl Options {
    bincode::DefaultOptions::new()
        .with_little_endian()
        .with_fixint_encoding()
        .with_limit(256 * 1024 * 1024)
        .reject_trailing_bytes()
}

#[derive(Serialize, Deserialize)]
pub(crate) enum Product {
    Model(Box<Mesh>),
    Image(Image),
    Source(Vec<u8>),
    Tiles(super::tiled::TileMap),
    Audio(super::audio::Clip),
}

pub(crate) fn dependencies(data: &[u8]) -> Result<Vec<String>> {
    let doc = gltf::Gltf::from_slice(data)?;
    let mut paths: Vec<_> = doc
        .buffers()
        .filter_map(|v| match v.source() {
            gltf::buffer::Source::Uri(uri) => Some(uri),
            _ => None,
        })
        .chain(doc.images().filter_map(|v| match v.source() {
            gltf::image::Source::Uri { uri, .. } => Some(uri),
            _ => None,
        }))
        .filter(|u| !u.starts_with("data:"))
        .map(str::to_owned)
        .collect();
    paths.sort();
    paths.dedup();
    Ok(paths)
}

pub(crate) fn inputs(
    kind: &str,
    bytes: &[u8],
    mut read: impl FnMut(&str) -> Result<Vec<u8>>,
) -> Result<BTreeMap<String, Vec<u8>>> {
    if kind == "tilemap" {
        return super::tiled::inputs(bytes, read);
    }
    let mut deps = BTreeMap::new();
    if kind == "gltf" {
        for name in dependencies(bytes)? {
            super::files::relative(&name)?;
            let bytes = read(&name)?;
            deps.insert(name, bytes);
        }
    }
    Ok(deps)
}
#[derive(Default)]
pub(crate) struct Cache {
    root: Option<PathBuf>,
    old: BTreeMap<String, Value>,
    entries: BTreeMap<String, Value>,
    built: Vec<String>,
    hits: Vec<String>,
    publish: bool,
    selected: Option<String>,
}

impl Cache {
    pub(crate) fn open(root: &Path) -> Result<Self> {
        let mut cache = Self {
            root: Some(root.into()),
            ..Self::default()
        };
        if !root.join("content.lock").try_exists()? {
            return Ok(cache);
        }
        let lock: Value = serde_json::from_slice(&read_local(root, "content.lock")?)?;
        if let Some(h) = lock["content_hash"]
            .as_str()
            .and_then(|s| s.strip_prefix("sha256:"))
            .filter(|h| hex(h))
        {
            let name = format!(".agf/cooked/{h}/index.json");
            if root.join(&name).try_exists()? {
                let idx: Value = serde_json::from_slice(&read_local(root, &name)?)?;
                if idx["format"] == FORMAT && idx["content_hash"] == lock["content_hash"] {
                    cache.old = serde_json::from_value(idx["assets"].clone())?;
                }
            }
        }
        Ok(cache)
    }
    pub(crate) fn resolve(
        &mut self,
        id: &str,
        asset: &Value,
        raw: &[u8],
        dependency_bytes: &BTreeMap<String, Vec<u8>>,
    ) -> Result<Product> {
        let deps: BTreeMap<_, _> = dependency_bytes
            .iter()
            .map(|(n, b)| (n, digest(b)))
            .collect();
        let settings = json!({"format":FORMAT,"profile":"portable-cpu","source":asset["source"],"type":asset["asset_type"],"image":asset["image"],"gltf":asset["gltf"],"deps":deps});
        let key = digest(&serde_json::to_vec(&settings)?);
        if let (Some(root), Some(old)) = (&self.root, self.old.get(id))
            && old["key"] == key
        {
            let hash = old["blob_sha256"]
                .as_str()
                .filter(|s| hex(s))
                .context("invalid cooked digest")?;
            let cached = (|| -> Result<Product> {
                let bytes = read_local(root, &format!(".agf/cooked/blobs/{hash}.bin"))?;
                ensure!(digest(&bytes) == hash, "cooked blob hash mismatch {id}");
                Ok(encoding().deserialize(&bytes)?)
            })();
            match cached {
                Ok(product) => {
                    self.entries.insert(id.into(), old.clone());
                    self.hits.push(id.into());
                    return Ok(product);
                }
                Err(e) if !self.publish || self.selected.as_ref().is_some_and(|s| s != id) => {
                    return Err(e);
                }
                Err(_) => {}
            }
        }
        let product = match asset["asset_type"].as_str() {
            Some("gltf") => Product::Model(Box::new(model::load(
                raw,
                asset["gltf"]["scene_index"].as_u64().map(|n| n as usize),
                |dep| {
                    dependency_bytes
                        .get(dep)
                        .cloned()
                        .context("missing glTF dependency")
                },
            )?)),
            Some("audio") => Product::Audio(super::audio::Clip::decode(raw)?),
            Some("tilemap") => Product::Tiles(super::tiled::TileMap::load(raw, dependency_bytes)?),
            Some("image") => Product::Image(model::image(raw)?),
            _ => Product::Source(raw.to_vec()),
        };
        if self.publish && self.selected.as_ref().is_none_or(|s| s == id) {
            let bytes = encoding().serialize(&product)?;
            let hash = digest(&bytes);
            let root = self.root.as_ref().unwrap();
            let name = format!(".agf/cooked/blobs/{hash}.bin");
            let dest = files::destination(root, &name)?;
            if !dest.exists() || digest(&read_local(root, &name)?) != hash {
                files::atomic(&dest, &bytes)?
            }
            self.entries.insert(
                id.into(),
                json!({"key":key,"blob_sha256":hash,"bytes":bytes.len(),"inputs":settings}),
            );
            self.built.push(id.into());
        }
        Ok(product)
    }
}

pub fn publish(path: &Path, selected: Option<&str>) -> Result<Value> {
    let file = path.canonicalize()?;
    let root = file.parent().context("project path")?;
    let _lock = files::lock(root)?;
    let mut cache = Cache::open(root)?;
    cache.publish = true;
    cache.selected = selected.map(str::to_owned);
    let p = Project::resolve_with(
        fs::read(file.as_path())?,
        |n| read_local(root, n),
        &mut cache,
    )?;
    if let Some(id) = selected {
        ensure!(p.assets.contains_key(id), "unknown asset {id}")
    }
    let hash = p.lock["content_hash"]
        .as_str()
        .unwrap()
        .strip_prefix("sha256:")
        .unwrap();
    let name = format!(".agf/cooked/{hash}/index.json");
    let index =
        json!({"format":FORMAT,"content_hash":p.lock["content_hash"],"assets":cache.entries});
    files::atomic(&files::destination(root, &name)?, &files::json(&index)?)?;
    files::atomic(
        &files::destination(root, "content.lock")?,
        &files::json(&p.lock)?,
    )?;
    Ok(
        json!({"content_hash":p.lock["content_hash"],"built":cache.built,"cache_hits":cache.hits,"assets":index["assets"],"artifacts":[name,"content.lock"]}),
    )
}
