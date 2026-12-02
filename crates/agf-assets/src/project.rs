//! Project-relative resolution and identity shared by the CLI and player.
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, path::Path, sync::LazyLock};

static CONTENT: LazyLock<jsonschema::Validator> = LazyLock::new(|| {
    let wire: Value =
        serde_json::from_str(include_str!("../../../schemas/agf-v0.1.schema.json")).unwrap();
    let registry = jsonschema::Registry::new()
        .add("urn:agf:wire:0.1", wire)
        .unwrap()
        .prepare()
        .unwrap();
    let schema = serde_json::from_str(include_str!(
        "../../../schemas/agf-content-v0.1.schema.json"
    ))
    .unwrap();
    jsonschema::options()
        .with_registry(&registry)
        .build(&schema)
        .expect("bundled content schema")
});
pub fn validate(value: &Value) -> Result<()> {
    CONTENT
        .validate(value)
        .map_err(|e| anyhow::anyhow!("content schema mismatch at {}", e.instance_path()))
}
pub const TEMPLATE: &[(&str, &[u8])] = &[
    (
        "project.agf.json",
        include_bytes!("../../../examples/content/project.agf.json"),
    ),
    (
        "assets.json",
        include_bytes!("../../../examples/content/assets.json"),
    ),
    (
        "prefabs.json",
        include_bytes!("../../../examples/content/prefabs.json"),
    ),
    (
        "hall.scene.json",
        include_bytes!("../../../examples/content/hall.scene.json"),
    ),
    (
        "token.recipe.json",
        include_bytes!("../../../examples/content/token.recipe.json"),
    ),
    (
        "house.recipe.json",
        include_bytes!("../../../examples/content/house.recipe.json"),
    ),
    (
        "initial-view.json",
        include_bytes!("../../../examples/valid/01-snapshot.json"),
    ),
];
pub fn read_local(root: &Path, name: &str) -> Result<Vec<u8>> {
    super::files::relative(name)?;
    let path = root
        .join(name)
        .canonicalize()
        .with_context(|| format!("missing project file {name}"))?;
    ensure!(
        path.starts_with(root) && path.is_file(),
        "file outside project {name}"
    );
    ensure!(
        path.metadata()?.len() <= 256 * 1024 * 1024,
        "source exceeds import budget: {name}"
    );
    Ok(fs::read(path)?)
}
pub struct Project {
    pub fonts: BTreeMap<String, Vec<u8>>,
    pub sounds: BTreeMap<String, super::audio::Clip>,
    pub tilemaps: BTreeMap<String, Vec<super::tiled::Chunk>>,
    pub tile_info: BTreeMap<String, Value>,
    pub meshes: BTreeMap<String, std::sync::Arc<agf_core::mesh::Mesh>>,
    pub config: Value,
    pub scenes: BTreeMap<String, Value>,
    pub prefabs: BTreeMap<String, Value>,
    pub assets: BTreeMap<String, Value>,
    pub lock: Value,
}
impl Project {
    pub fn load(path: &Path) -> Result<Self> {
        let file = path.canonicalize()?;
        let root = file.parent().context("project path")?;
        Self::resolve_with(
            fs::read(&file)?,
            |name| read_local(root, name),
            &mut super::cook::Cache::open(root)?,
        )
    }
    pub fn demo() -> Result<Self> {
        Self::resolve(TEMPLATE[0].1.to_vec(), |name| {
            Ok(TEMPLATE
                .iter()
                .find(|(key, _)| *key == name)
                .context("missing embedded content")?
                .1
                .to_vec())
        })
    }
    fn resolve(project: Vec<u8>, read: impl Fn(&str) -> Result<Vec<u8>>) -> Result<Self> {
        Self::resolve_with(project, read, &mut super::cook::Cache::default())
    }
    pub(crate) fn resolve_with(
        project: Vec<u8>,
        read: impl Fn(&str) -> Result<Vec<u8>>,
        cache: &mut super::cook::Cache,
    ) -> Result<Self> {
        let config: Value = serde_json::from_slice(&project)?;
        validate(&config)?;
        ensure!(config["kind"] == "project", "expected project");
        let mut hashes = BTreeMap::new();
        let mut document = |name: &str, kind: &str| -> Result<Value> {
            let data = read(name)?;
            let v: Value =
                serde_json::from_slice(&data).with_context(|| format!("invalid JSON in {name}"))?;
            validate(&v).with_context(|| format!("invalid {name}"))?;
            ensure!(v["kind"] == kind, "expected {kind} in {name}");
            hashes.insert(name.to_owned(), format!("{:x}", Sha256::digest(&data)));
            Ok(v)
        };
        let assets = document(config["asset_manifest"].as_str().unwrap(), "asset_manifest")?;
        let prefabs = document(config["prefab_catalog"].as_str().unwrap(), "prefab_catalog")?;
        let mut scenes = BTreeMap::new();
        for path in config["scene_files"].as_array().unwrap() {
            let scene = document(path.as_str().unwrap(), "scene")?;
            let id = scene["scene_id"].as_str().unwrap().to_owned();
            ensure!(
                scenes.insert(id.clone(), scene).is_none(),
                "duplicate scene {id}"
            );
        }
        ensure!(
            scenes.contains_key(config["default_scene_id"].as_str().unwrap()),
            "unknown default scene"
        );
        let assets = index(&assets["assets"], "asset_id")?;
        let prefabs = index(&prefabs["prefabs"], "prefab_id")?;
        let mut fonts = BTreeMap::new();
        let mut sounds = BTreeMap::new();
        let mut tilemaps = BTreeMap::new();
        let mut tile_info = BTreeMap::new();
        let mut meshes = BTreeMap::new();
        for (id, a) in &assets {
            if let Some(name) = a["source"]["path"].as_str() {
                let data = read(name)?;
                let digest = format!("{:x}", Sha256::digest(&data));
                ensure!(
                    a["source"]["sha256"] == format!("sha256:{digest}"),
                    "asset hash mismatch {name}"
                );
                hashes.insert(name.into(), digest);
                let dependencies =
                    super::cook::inputs(a["asset_type"].as_str().unwrap(), &data, |dep| {
                        let path = super::files::child(name, dep)?;
                        let bytes = read(&path)?;
                        hashes.insert(path, format!("{:x}", Sha256::digest(&bytes)));
                        Ok(bytes)
                    })?;
                let mesh = match cache
                    .resolve(id, a, &data, &dependencies)
                    .with_context(|| format!("import {name}"))?
                {
                    super::cook::Product::Model(mesh) => {
                        for binding in a["gltf"]["clips"].as_object().unwrap().values() {
                            let index = binding["animation_index"].as_u64().unwrap() as usize;
                            ensure!(
                                mesh.rig.as_ref().is_some_and(|r| r.clips.len() > index),
                                "invalid animation index {index} in {id}"
                            );
                        }
                        Some(*mesh)
                    }
                    super::cook::Product::Audio(clip) => {
                        sounds.insert(id.clone(), clip);
                        None
                    }
                    super::cook::Product::Tiles(map) => {
                        tile_info.insert(id.clone(), map.info());
                        tilemaps.insert(id.clone(), map.chunks());
                        None
                    }
                    super::cook::Product::Image(img) => {
                        let nearest = a["image"]["sampler"] == "nearest";
                        let mut frame_ids = std::collections::BTreeSet::new();
                        let img = std::sync::Arc::new(img);
                        if let Some(frames) = a["image"]["frames"].as_array() {
                            for frame in frames {
                                let rect = serde_json::from_value(frame["rect_px"].clone())?;
                                let r: [u32; 4] = rect;
                                if let Some(pivot) = frame["pivot_px"].as_array() {
                                    ensure!(
                                        pivot[0].as_f64().unwrap() <= f64::from(r[2])
                                            && pivot[1].as_f64().unwrap() <= f64::from(r[3]),
                                        "sprite pivot outside frame"
                                    );
                                }
                                frame_ids.insert(frame["id"].as_str().unwrap());
                                let key = format!("{id}#{}", frame["id"].as_str().unwrap());
                                ensure!(!meshes.contains_key(&key), "duplicate sprite frame");
                                meshes.insert(
                                    key,
                                    std::sync::Arc::new(super::model::sprite(
                                        img.clone(),
                                        rect,
                                        nearest,
                                    )?),
                                );
                            }
                        }
                        for clip in a["image"]["clips"].as_object().unwrap().values() {
                            ensure!(
                                clip["frame_ids"]
                                    .as_array()
                                    .unwrap()
                                    .iter()
                                    .all(|v| frame_ids.contains(v.as_str().unwrap())),
                                "unknown sprite clip frame"
                            );
                        }
                        Some(super::model::sprite(
                            img.clone(),
                            [0, 0, img.width, img.height],
                            nearest,
                        )?)
                    }
                    super::cook::Product::Source(bytes) => {
                        if a["asset_type"] == "font" {
                            ttf_parser::Face::parse(&bytes, 0)
                                .map_err(|e| anyhow::anyhow!("invalid font {id}: {e:?}"))?;
                            fonts.insert(id.clone(), bytes);
                        }
                        None
                    }
                };
                if let Some(m) = mesh {
                    meshes.insert(id.clone(), std::sync::Arc::new(m));
                }
            }
        }
        if let Some(ids) = config["ui"]["font_asset_ids"].as_array() {
            for id in ids {
                ensure!(
                    fonts.contains_key(id.as_str().unwrap()),
                    "unknown font asset {id}"
                );
            }
        }
        for prefab in prefabs.values() {
            for (profile, binding) in prefab["profiles"].as_object().unwrap() {
                let check = |asset: &Value| -> Result<()> {
                    if let Some(id) = asset.as_str() {
                        ensure!(assets.contains_key(id), "unknown asset {id}");
                    }
                    Ok(())
                };
                check(&binding["asset_id"])?;
                if profile == "2d" {
                    ensure!(
                        binding["size"][2].as_f64() == Some(1.)
                            && binding["root_rotation_rad"][0].as_f64() == Some(0.)
                            && binding["root_rotation_rad"][1].as_f64() == Some(0.),
                        "invalid 2D transform"
                    );
                }
                for state in binding["states"].as_object().unwrap().values() {
                    check(&state["asset_id"])?;
                }
            }
        }
        for scene in scenes.values() {
            super::Map::from_scene(scene)?;
            let mut profiles = std::collections::BTreeSet::new();
            let mut ids = std::collections::BTreeSet::new();
            for camera in scene["cameras"].as_array().unwrap() {
                let profile = camera["profile"].as_str().unwrap();
                profiles.insert(profile);
                ensure!(
                    ids.insert(camera["id"].as_str().unwrap()),
                    "duplicate camera id"
                );
                let pose: agf_core::camera::Pose = serde_json::from_value(camera.clone())?;
                pose.validate(if profile == "2d" {
                    agf_core::Mode::Map
                } else {
                    agf_core::Mode::Diorama
                })?;
            }
            ensure!(
                profiles.len() == 2,
                "both 2D and 3D scene cameras are required"
            );
            for d in scene["decorations"].as_array().unwrap() {
                ensure!(
                    prefabs.contains_key(d["prefab"].as_str().unwrap()),
                    "unknown decoration prefab"
                );
            }
            if let Some(id) = scene["map_asset_id"].as_str() {
                ensure!(tilemaps.contains_key(id), "unknown tilemap asset {id}");
            }
        }
        let mut sha = Sha256::new();
        sha.update(b"AGF-CONTENT-1\n");
        let mut files = Vec::new();
        let mut unique = std::collections::BTreeSet::new();
        for (path, digest) in hashes {
            ensure!(
                unique.insert(path.to_lowercase()),
                "case-insensitive file name conflict {path}"
            );
            sha.update(path.as_bytes());
            sha.update([0]);
            sha.update(digest.as_bytes());
            sha.update(b"\n");
            files.push(json!({"path":path,"sha256":digest}));
        }
        let lock = json!({"algorithm":"agf-content-sha256-v1","files":files,"content_hash":format!("sha256:{:x}",sha.finalize())});
        Ok(Self {
            fonts,
            sounds,
            tilemaps,
            tile_info,
            meshes,
            config,
            scenes,
            prefabs,
            assets,
            lock,
        })
    }
}
fn index(items: &Value, key: &str) -> Result<BTreeMap<String, Value>> {
    let mut map = BTreeMap::new();
    for v in items.as_array().context("invalid catalog")? {
        let id = v[key].as_str().context("missing catalog id")?.to_owned();
        if map.insert(id.clone(), v.clone()).is_some() {
            bail!("duplicate {key}: {id}");
        }
    }
    Ok(map)
}

pub fn initialize(dir: &Path) -> Result<()> {
    if dir.exists() {
        ensure!(
            dir.is_dir() && dir.read_dir()?.next().is_none(),
            "project destination must be empty"
        );
    } else {
        fs::create_dir_all(dir)?;
    }
    let mut written = Vec::new();
    let result = (|| -> Result<()> {
        let project = Project::demo()?;
        for (name, data) in TEMPLATE
            .iter()
            .map(|(n, d)| (*n, d.to_vec()))
            .chain(std::iter::once((
                "content.lock",
                serde_json::to_vec_pretty(&project.lock)?,
            )))
        {
            use std::io::Write;
            let path = dir.join(name);
            let mut out = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)?;
            written.push(path);
            out.write_all(&data)?;
        }
        Ok(())
    })();
    if result.is_err() {
        for file in written {
            let _ = fs::remove_file(file);
        }
    }
    result
}
pub fn import(path: &Path, source: &Path, entry_path: &Path) -> Result<Value> {
    use super::files;
    let source = source.canonicalize()?;
    let root = path.canonicalize()?;
    let root = root.parent().unwrap();
    let _lock = files::lock(root)?;
    let project = fs::read(path)?;
    let cfg: Value = serde_json::from_slice(&project)?;
    validate(&cfg)?;
    let manifest_name = cfg["asset_manifest"]
        .as_str()
        .context("missing asset manifest")?;
    let mut catalog: Value = serde_json::from_slice(&read_local(root, manifest_name)?)?;
    let entry: Value = serde_json::from_slice(&fs::read(entry_path)?)?;
    let id = entry["asset_id"].as_str().context("missing asset_id")?;
    let name = entry["source"]["path"]
        .as_str()
        .context("expected file source")?;
    let list = catalog["assets"].as_array_mut().context("missing assets")?;
    if let Some(old) = list.iter().find(|v| v["asset_id"] == id) {
        ensure!(old == &entry, "asset id conflict {id}");
    } else {
        list.push(entry.clone());
    }
    validate(&catalog)?;
    let bytes = fs::read(&source)?;
    ensure!(
        entry["source"]["sha256"] == format!("sha256:{:x}", Sha256::digest(&bytes)),
        "import hash mismatch"
    );
    let deps = super::cook::inputs(entry["asset_type"].as_str().unwrap(), &bytes, |dep| {
        read_local(source.parent().unwrap(), dep)
    })?;
    let mut additions = BTreeMap::from([(name.to_owned(), bytes)]);
    for (dep, bytes) in deps {
        additions.insert(files::child(name, &dep)?, bytes);
    }
    for (target, data) in &additions {
        let dest = files::destination(root, target)?;
        if dest.exists() {
            ensure!(fs::read(&dest)? == *data, "source conflict {target}");
        }
    }
    let manifest = files::json(&catalog)?;
    let accepted = Project::resolve(project, |file| {
        if file == manifest_name {
            Ok(manifest.clone())
        } else if let Some(bytes) = additions.get(file) {
            Ok(bytes.clone())
        } else {
            read_local(root, file)
        }
    })?;
    let mut new_files = Vec::new();
    let result = (|| -> Result<()> {
        for (target, data) in &additions {
            let dest = files::destination(root, target)?;
            if !dest.exists() {
                files::atomic(&dest, data)?;
                new_files.push(dest);
            }
        }
        files::atomic(&files::destination(root, manifest_name)?, &manifest)
    })();
    if let Err(e) = result {
        for dest in new_files {
            let _ = fs::remove_file(dest);
        }
        return Err(e);
    }
    Ok(
        json!({"asset_id":id,"sha256":entry["source"]["sha256"],"files":additions.keys().collect::<Vec<_>>(),"content_hash":accepted.lock["content_hash"]}),
    )
}

pub fn replace_scene(path: &Path, id: &str, source: &Path, expected: &str) -> Result<Value> {
    let file = path.canonicalize()?;
    let root = file.parent().context("project path")?;
    let _lock = super::files::lock(root)?;
    let project = fs::read(&file)?;
    let cfg: Value = serde_json::from_slice(&project)?;
    validate(&cfg)?;
    let data = fs::read(source)?;
    let candidate: Value = serde_json::from_slice(&data)?;
    validate(&candidate)?;
    ensure!(
        candidate["kind"] == "scene" && candidate["scene_id"] == id,
        "replacement scene id mismatch"
    );
    for name in cfg["scene_files"].as_array().context("expected project")? {
        let name = name.as_str().unwrap();
        let previous = read_local(root, name)?;
        let old: Value = serde_json::from_slice(&previous)?;
        if old["scene_id"] != id {
            continue;
        }
        ensure!(
            format!("sha256:{:x}", Sha256::digest(&previous)) == expected,
            "scene content conflict {name}"
        );
        let next = Project::resolve(project, |p| {
            if p == name {
                Ok(data.clone())
            } else {
                read_local(root, p)
            }
        })?;
        super::files::atomic(&super::files::destination(root, name)?, &data)?;
        return Ok(
            json!({"scene_id":id,"sha256":format!("sha256:{:x}",Sha256::digest(&data)),"content_hash":next.lock["content_hash"],"artifacts":[name]}),
        );
    }
    bail!("unknown scene {id}")
}

pub fn lint(path: &Path, selected: Option<&str>) -> Result<Value> {
    let p = Project::load(path)?;
    if let Some(id) = selected {
        ensure!(p.assets.contains_key(id), "unknown asset {id}")
    }
    let mut assets = Vec::new();
    for (id, a) in &p.assets {
        if selected.is_some_and(|selected| selected != id) {
            continue;
        }
        let m = p.meshes.get(id);
        let mut textures = BTreeMap::new();
        if let Some(mesh) = m {
            for part in &mesh.parts {
                for image in std::iter::once(&part.material.texture)
                    .chain(&part.material.maps)
                    .flatten()
                {
                    textures.insert(
                        std::sync::Arc::as_ptr(image) as usize,
                        (image.width, image.height),
                    );
                }
            }
        }
        let image_dimensions = if a["asset_type"] == "image" {
            textures.values().next().copied()
        } else {
            None
        };
        let bindings:Vec<_>=p.prefabs.values().flat_map(|prefab|prefab["profiles"].as_object().unwrap().iter().filter_map(move|(profile,binding)|{
            let referenced=binding["asset_id"]==*id || binding["states"].as_object().unwrap().values().any(|s|s["asset_id"]==*id);
            referenced.then(||json!({"prefab":prefab["prefab_id"],"profile":profile,"pivot":binding["pivot"],"root_rotation_rad":binding["root_rotation_rad"]}))
        })).collect();
        let clips = m.and_then(|m| m.rig.as_ref()).map(|r| {
            r.clips
                .iter()
                .map(|c| json!({"name":c.name,"duration_seconds":c.duration}))
                .collect::<Vec<_>>()
        });
        assets.push(json!({"asset_id":id,"asset_type":a["asset_type"],"source":a["source"],"provenance":a["provenance"],
            "triangles":m.map(|m|m.parts.iter().map(|p|p.indices.len()/3).sum::<usize>()),"primitives":m.map(|m|m.parts.len()),
            "textures":textures.len(),"texture_bytes":textures.values().map(|&(w,h)|u64::from(w)*u64::from(h)*4).sum::<u64>(),"image_dimensions":image_dimensions,
            "bindings":bindings,"clips":clips,"sprite_clips":a["image"]["clips"],"tilemap":p.tile_info.get(id),"duration_ms":p.sounds.get(id).map(|s|s.duration_ms()),"bounds":m.map(|m|m.bounds)}));
    }
    Ok(json!({"assets":assets,"content_hash":p.lock["content_hash"]}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn embedded_content_matches_independent_lock() {
        let p = Project::demo().unwrap();
        let expected: Value =
            serde_json::from_str(include_str!("../../../examples/content-lock.json")).unwrap();
        assert_eq!(p.lock, expected);
    }
}
