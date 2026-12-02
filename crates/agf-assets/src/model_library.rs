//! Hash-locked library of imported scanned models (`assets/models/manifest.json`, schema
//! `rge-model-library/0.1`, written by `tools/fetch_model_assets.py`).
//!
//! Each model is a glTF file with external `.bin` and texture files. Every file the glTF
//! references must be listed in the manifest with its SHA-256; [`ModelLibrary::load`] reads the
//! entry file and resolves each external URI through the manifest, verifying the hash, so a
//! model can only be built from the bytes that were reviewed and locked. Set
//! `AGF_MODEL_LIBRARY` to a directory to override the default `<tools_root>/assets/models`.
//!
//! Imported meshes are normalised for placement: centred on the origin in X/Z with the base at
//! `y = 0` ([`ground_mesh`]). glTF is Y-up in metres by specification, so no axis or unit
//! conversion is applied (Poly Haven exports follow it).
use crate::model::{self, LoadOptions};
use agf_core::mesh::{Image, Mesh};
use anyhow::{Context, Result, ensure};
use glam::Vec3;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
};

pub const MANIFEST_SCHEMA: &str = "rge-model-library/0.1";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelFile {
    pub sha256: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelEntry {
    pub source: String,
    pub source_url: String,
    pub license: String,
    pub author: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub dimensions_m: Vec<f32>,
    #[serde(default)]
    pub polycount: Option<u64>,
    #[serde(default)]
    pub resolution: String,
    /// Entry glTF file, relative to the model directory.
    pub gltf: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub extensions_used: Vec<String>,
    /// Separate opacity mask (the glTF base colour is a JPG without alpha).
    #[serde(default)]
    pub alpha_mask: Option<String>,
    /// Provenance of a generator output (input image, model, date, credits); such entries keep
    /// their own licence string (ADR-024 redistribution gate).
    #[serde(default)]
    pub generated_from: Option<serde_json::Value>,
    /// Texture edge cap for this asset (hero assets raise it up to
    /// [`crate::skinned_glb::TEXTURE_PX_CEILING`]; larger textures are downsampled on load).
    #[serde(default)]
    pub max_texture_px: Option<u32>,
    /// Bone sockets of a rigged character (ADR-026).
    #[serde(default)]
    pub sockets: BTreeMap<String, agf_core::attach::SocketDesc>,
    /// Grip frame of a prop (where it is held / how it sits in a socket).
    #[serde(default)]
    pub grip: Option<agf_core::attach::Frame>,
    /// Named surface anchors (perch points on roofs, parapets).
    #[serde(default)]
    pub anchors: Vec<agf_core::attach::Anchor>,
    pub files: BTreeMap<String, ModelFile>,
    /// Asset roles this model fills (e.g. `tree:pine`), read by the resolution order
    /// ([`crate::asset_resolve`]).
    #[serde(default)]
    pub roles: Vec<String>,
    /// Pre-reduced LOD chains (vegetation library, `tools/veg-lod`): one per variant.
    #[serde(default)]
    pub variants: Vec<LodVariant>,
    /// How `uv1` was authored offline (`None`: the importer writes the foliage ramp). Entries
    /// that set it keep their `uv1` on import.
    #[serde(default)]
    pub wind: Option<String>,
    /// The mesh's `COLOR_0` carries weathering masks (`agf-weather-masks/0.1`, docs/04
    /// §11.3w: R edge wear, G cavity/AO, B height above ground, A streak source), not colour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weather_masks: Option<WeatherMasks>,
    /// Materials that never weather (banners, glass, metal), besides glTF material
    /// `extras.agf_weather = "protect"`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub weather_protect: Vec<String>,
    /// Offline processing record (tool, settings, raw input hashes).
    #[serde(default)]
    pub processed: Option<serde_json::Value>,
    /// Close-range normal (RGB) and optional albedo (alpha) detail applied to every part.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<DetailLayer>,
}

/// How a library entry's detail map is projected onto the mesh.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetailProjection {
    /// Tile `tiling` times over the mesh's base UVs (default, legacy compatible).
    #[default]
    Uv,
    /// Project triplanar in world metres (`tile_m` metres per tile, weighted by geometric normal).
    Triplanar,
}

/// A library model's detail layer (e.g. the cliff kit's shared limestone detail).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DetailLayer {
    /// File in the model directory (hash-locked like the model's other files).
    pub texture: String,
    /// Repeats over the base UV square (required when `projection` is `uv`).
    #[serde(default)]
    pub tiling: f32,
    #[serde(default = "one_f32")]
    pub strength: f32,
    /// Alpha modulates albedo (0.5 = neutral).
    #[serde(default)]
    pub albedo: bool,
    /// Projection mode: `uv` (default) or `triplanar` (world-space metres).
    #[serde(default)]
    pub projection: DetailProjection,
    /// World-space tile size in metres (required > 0 when `projection` is `triplanar`).
    #[serde(default)]
    pub tile_m: Option<f32>,
}

fn one_f32() -> f32 {
    1.0
}

/// Declaration that a model's vertex colours are weathering masks (docs/04 §11.3w).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WeatherMasks {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
    /// Only `COLOR_0` in `agf-weather-masks/0.1`.
    pub carrier: String,
    /// Height above the piece's ground where channel B reaches 0 (m).
    #[serde(default = "default_height_ref_m")]
    pub height_ref_m: f32,
}

impl ModelEntry {
    pub fn weather_masks_ref(&self) -> Option<f32> {
        self.weather_masks.as_ref().map(|m| m.height_ref_m)
    }
}

fn default_height_ref_m() -> f32 {
    2.5
}

/// One variant of a pre-reduced model: root nodes per LOD (nearest first) and an impostor atlas
/// baked offline from LOD0.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LodVariant {
    pub name: String,
    pub lods: Vec<LodLevel>,
    #[serde(default)]
    pub impostor: Option<StoredImpostor>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LodLevel {
    pub node: String,
    pub triangles: u64,
}

/// An offline-baked hemi-octahedral impostor ([`crate::impostor`]): sRGB albedo + coverage and
/// object-space normal + depth PNGs, with the bounding sphere in the variant's metric space.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredImpostor {
    pub albedo: String,
    pub normal_depth: String,
    pub frames: u32,
    pub frame_px: u32,
    pub bake_version: u32,
    pub center: [f32; 3],
    pub radius: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelManifest {
    pub schema: String,
    pub models: BTreeMap<String, ModelEntry>,
    /// Files several models share (kit material textures), under `<library>/_shared/`, hash
    /// locked here once. A model's glTF refers to them as `../_shared/<path>`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub shared: BTreeMap<String, ModelFile>,
    /// A local demonstration library; the pack gate checks each asset's declared licence.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub demo_only: bool,
}

/// URI prefix by which a model's glTF names a library-shared file.
pub const SHARED_PREFIX: &str = "../_shared/";

pub fn library_dir() -> PathBuf {
    match std::env::var("AGF_MODEL_LIBRARY") {
        Ok(v) if !v.is_empty() => PathBuf::from(v),
        _ => crate::tools_root().join("assets/models"),
    }
}


fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn safe_rel(rel: &str) -> bool {
    !rel.is_empty()
        && !rel.starts_with('/')
        && !rel.contains('\\')
        && !rel.contains(':')
        && rel.split('/').all(|c| !c.is_empty() && c != "." && c != "..")
}

pub fn load_manifest(dir: &Path) -> Result<ModelManifest> {
    load_manifest_with_policy(dir, true)
}

fn load_manifest_with_policy(dir: &Path, bundled: bool) -> Result<ModelManifest> {
    let path = dir.join("manifest.json");
    let raw = std::fs::read(&path).with_context(|| format!("read {}", path.display()))?;
    let m: ModelManifest = serde_json::from_slice(&raw).context("parse model manifest")?;
    validate_manifest(&m, bundled)?;
    Ok(m)
}

/// Structural checks of a manifest. `bundled`: the engine's own libraries, which accept only
/// CC0, documented generator outputs, or demo-only licences in explicitly marked libraries,
/// with an https source;
/// project imports carry the licence their importer declared and the project policy decides
/// ([`crate::project_assets`]).
pub fn validate_manifest(m: &ModelManifest, bundled: bool) -> Result<()> {
    ensure!(m.schema == MANIFEST_SCHEMA, "unsupported model manifest schema {}", m.schema);
    for (id, e) in &m.models {
        if bundled {
            if crate::asset_pack::is_demo_only_license(&e.license) {
                ensure!(m.demo_only, "model {id}: demo-only licence requires a demo_only library");
            } else {
                let generated = e.source == "generated" && e.generated_from.is_some();
                ensure!(
                    e.license == "CC0-1.0" || generated,
                    "model {id}: only CC0-1.0 models (or generated models with `generated_from`) are accepted"
                );
            }
            ensure!(e.source_url.starts_with("https://"), "model {id}: source_url must be https");
        }
        ensure!(!e.license.trim().is_empty(), "model {id}: licence missing");
        if let Some(w) = &e.weather_masks {
            ensure!(w.schema.as_deref().is_none_or(|s| s == "agf-weather-masks/0.1"), "model {id}: unsupported weather mask schema");
            ensure!(w.carrier == "COLOR_0", "model {id}: weather_masks.carrier must be COLOR_0");
            ensure!(w.height_ref_m.is_finite() && w.height_ref_m > 0.0, "model {id}: weather_masks.height_ref_m must be finite and > 0");
        }
        ensure!(e.files.contains_key(&e.gltf), "model {id}: entry {} is not hash-locked", e.gltf);
        for rel in e.files.keys() {
            ensure!(safe_rel(rel), "model {id}: file path {rel:?} escapes the model directory");
        }
        for rel in m.shared.keys() {
            ensure!(safe_rel(rel), "shared file path {rel:?} escapes the shared directory");
        }
        if let Some(a) = &e.alpha_mask {
            ensure!(e.files.contains_key(a), "model {id}: alpha mask {a} is not hash-locked");
        }
        if let Some(d) = &e.detail {
            ensure!(e.files.contains_key(&d.texture), "model {id}: detail texture {} is not hash-locked", d.texture);
            ensure!(d.strength.is_finite() && d.strength >= 0.0, "model {id}: detail strength invalid");
            match d.projection {
                DetailProjection::Uv => {
                    ensure!(d.tiling.is_finite() && d.tiling > 0.0, "model {id}: detail tiling invalid");
                }
                DetailProjection::Triplanar => {
                    let tile_m = d.tile_m.unwrap_or(0.0);
                    ensure!(tile_m.is_finite() && tile_m > 0.0 && tile_m.recip().is_finite(), "model {id}: triplanar detail requires positive tile_m with finite reciprocal");
                }
            }
        }
        for v in &e.variants {
            ensure!(!v.lods.is_empty(), "model {id}: variant {} has no LODs", v.name);
            ensure!(
                v.lods.windows(2).all(|w| w[1].triangles < w[0].triangles),
                "model {id}: variant {} LOD triangle counts must decrease",
                v.name
            );
            if let Some(imp) = &v.impostor {
                for f in [&imp.albedo, &imp.normal_depth] {
                    ensure!(e.files.contains_key(f), "model {id}: impostor {f} is not hash-locked");
                }
                ensure!(imp.radius > 0.0 && imp.frames >= 2 && imp.frame_px >= 16, "model {id}: impostor settings invalid");
            }
        }
        if let Some(px) = e.max_texture_px {
            ensure!(
                (1..=crate::skinned_glb::TEXTURE_PX_CEILING).contains(&px),
                "model {id}: max_texture_px {px} outside 1..={}",
                crate::skinned_glb::TEXTURE_PX_CEILING
            );
        }
    }
    Ok(())
}

/// Shift the mesh bounds so the model is centred on the origin in X/Z and rests on `y = 0`.
/// Vertices stay in the unit cube, so only the bounds move (a pure translation).
pub fn ground_mesh(mesh: &mut Mesh) {
    if mesh.rig.is_some() {
        return;
    }
    let lo = Vec3::from(mesh.bounds[0]);
    let hi = Vec3::from(mesh.bounds[1]);
    let shift = Vec3::new(-(lo.x + hi.x) * 0.5, -lo.y, -(lo.z + hi.z) * 0.5);
    mesh.bounds = [(lo + shift).to_array(), (hi + shift).to_array()];
}

/// Cut-out, double-sided materials (scanned leaves, fronds, blades) are drawn as foliage: wind
/// sway, leaf transmission and canopy occlusion. The foliage shader reads occlusion from
/// `uv1.x`; scans carry none, so it ramps from 0.55 at the base to 1 at the top (self-shadowed
/// interior and lower leaves). Parts that use a second UV set are left unchanged.
pub fn mark_foliage(mesh: &mut Mesh) {
    for part in &mut mesh.parts {
        let m = &mut part.material;
        if !(m.cutoff >= 0.0 && m.double_sided) || m.uv_sets.iter().any(|s| *s != 0) {
            continue;
        }
        m.foliage = true;
        for v in &mut part.vertices {
            v.uv1 = [0.55 + 0.45 * v.position[1].clamp(0.0, 1.0), 0.0];
        }
    }
}

/// Replace the alpha channel of `base` with the red channel of `mask` (resampled if sizes
/// differ), keeping colour. Transparent texels keep their colour so filtered edges do not fringe.
pub fn merge_alpha(base: &Image, mask: &Image) -> Image {
    let mut out = base.rgba.clone();
    for y in 0..base.height {
        let my = ((y as u64 * mask.height as u64) / base.height as u64) as u32;
        for x in 0..base.width {
            let mx = ((x as u64 * mask.width as u64) / base.width as u64) as u32;
            let a = mask.rgba[((my * mask.width + mx) * 4) as usize];
            out[((y * base.width + x) * 4 + 3) as usize] = a;
        }
    }
    Image { width: base.width, height: base.height, rgba: out }
}

/// Existing host module-library inputs, ordered by precedence.
pub fn module_library_dirs() -> Vec<PathBuf> {
    ["AGF_MODULE_LIBRARY", "AGF_GENERATED_LIBRARY"]
        .into_iter()
        .filter_map(std::env::var_os)
        .flat_map(|paths| std::env::split_paths(&paths).collect::<Vec<_>>())
        .collect()
}

/// A loaded model library.
pub struct ModelLibrary {
    pub dir: PathBuf,
    pub manifest: ModelManifest,
    /// Decoded library-shared textures (one `Arc<Image>` per file for every model using it).
    shared_images: std::sync::Mutex<std::collections::HashMap<String, std::sync::Arc<agf_core::mesh::Image>>>,
}

impl ModelLibrary {
    /// A library over an already-loaded manifest.
    pub fn from_parts(dir: PathBuf, manifest: ModelManifest) -> Self {
        Self { dir, manifest, shared_images: Default::default() }
    }

    pub fn open(dir: impl Into<PathBuf>) -> Result<Self> {
        let dir = dir.into();
        let manifest = load_manifest(&dir).with_context(|| format!("model library {}", dir.display()))?;
        Ok(Self { dir, manifest, shared_images: Default::default() })
    }

    /// Open a project library with its own declared licences and the same structural checks.
    /// Asset reads still verify the recorded hashes.
    pub fn open_unbundled(dir: impl Into<PathBuf>) -> Result<Self> {
        let dir = dir.into();
        let manifest = load_manifest_with_policy(&dir, false)
            .with_context(|| format!("model library {}", dir.display()))?;
        Ok(Self::from_parts(dir, manifest))
    }

    pub fn open_default() -> Result<Self> {
        Self::open(library_dir())
    }

    pub fn entry(&self, id: &str) -> Result<&ModelEntry> {
        self.manifest.models.get(id).with_context(|| format!("unknown model `{id}`"))
    }

    /// Deterministic fingerprint of this model library's canonical root directory, manifest content,
    /// and live on-disk `manifest.json` / `pack.json` bytes when present.
    pub fn manifest_fingerprint(&self) -> String {
        let canon = std::fs::canonicalize(&self.dir)
            .unwrap_or_else(|_| self.dir.clone())
            .to_string_lossy()
            .into_owned();
        let mut h = Sha256::new();
        h.update(canon.as_bytes());
        h.update([0]);
        if let Ok(json) = serde_json::to_vec(&self.manifest) {
            h.update((json.len() as u64).to_le_bytes());
            h.update(Sha256::digest(&json));
        }
        h.update([0]);
        if let Ok(raw) = std::fs::read(self.dir.join("manifest.json")) {
            h.update(b"manifest:");
            h.update(Sha256::digest(&raw));
        }
        h.update([0]);
        if let Some(parent) = self.dir.parent()
            && let Ok(raw) = std::fs::read(parent.join("pack.json"))
        {
            h.update(b"pack:");
            h.update(Sha256::digest(&raw));
        }
        hex(&h.finalize())
    }

    /// Deterministic fingerprint of model `id` in this library, covering root directory, manifest
    /// hash, entry metadata, and live on-disk bytes of every listed model file and shared file.
    pub fn entry_fingerprint(&self, id: &str) -> Result<String> {
        let e = self.entry(id)?;
        let mut h = Sha256::new();
        h.update(self.manifest_fingerprint().as_bytes());
        h.update([0]);
        h.update(id.as_bytes());
        h.update([0]);
        let ej = serde_json::to_vec(e).context("serialize model entry for cache key")?;
        h.update((ej.len() as u64).to_le_bytes());
        h.update(Sha256::digest(&ej));
        h.update([0]);
        for (rel, f) in &e.files {
            h.update(rel.as_bytes());
            h.update([0]);
            h.update(f.sha256.as_bytes());
            h.update(f.bytes.to_le_bytes());
            match std::fs::read(self.dir.join(id).join(rel)) {
                Ok(bytes) => {
                    h.update((bytes.len() as u64).to_le_bytes());
                    h.update(Sha256::digest(&bytes));
                }
                Err(_) => h.update(b"missing"),
            }
            h.update([0]);
        }
        for (rel, f) in &self.manifest.shared {
            h.update(b"shared:");
            h.update(rel.as_bytes());
            h.update([0]);
            h.update(f.sha256.as_bytes());
            h.update(f.bytes.to_le_bytes());
            match std::fs::read(self.dir.join("_shared").join(rel)) {
                Ok(bytes) => {
                    h.update((bytes.len() as u64).to_le_bytes());
                    h.update(Sha256::digest(&bytes));
                }
                Err(_) => h.update(b"missing"),
            }
            h.update([0]);
        }
        Ok(hex(&h.finalize()))
    }

    /// Read one listed file of model `id`, verifying its SHA-256.
    pub fn read(&self, id: &str, rel: &str) -> Result<Vec<u8>> {
        if let Some(shared) = rel.strip_prefix(SHARED_PREFIX) {
            ensure!(safe_rel(shared), "model {id}: shared path {shared:?} escapes the shared directory");
            let f = self.manifest.shared.get(shared).with_context(|| format!("model {id}: shared file {shared} is not listed in the manifest"))?;
            let bytes = std::fs::read(self.dir.join("_shared").join(shared)).with_context(|| format!("read shared {shared}"))?;
            let digest = hex(&Sha256::digest(&bytes));
            ensure!(digest == f.sha256, "ASSET_HASH_MISMATCH: shared {shared} is {digest}, manifest locks {}", f.sha256);
            return Ok(bytes);
        }
        let e = self.entry(id)?;
        let f = e
            .files
            .get(rel)
            .with_context(|| format!("model {id}: {rel} is not listed in the manifest"))?;
        let bytes = std::fs::read(self.dir.join(id).join(rel)).with_context(|| format!("read model {id}/{rel}"))?;
        let digest = hex(&Sha256::digest(&bytes));
        ensure!(
            digest == f.sha256,
            "ASSET_HASH_MISMATCH: model {id}/{rel} is {digest}, manifest locks {}",
            f.sha256
        );
        Ok(bytes)
    }

    /// Verify every file of every model.
    pub fn verify_all(&self) -> Result<usize> {
        let mut n = 0;
        for (id, e) in &self.manifest.models {
            for rel in e.files.keys() {
                self.read(id, rel)?;
                n += 1;
            }
        }
        Ok(n)
    }

    /// Mesh-carrying root nodes of model `id` (scanned sets hold several pieces).
    pub fn pieces(&self, id: &str) -> Result<Vec<String>> {
        let e = self.entry(id)?;
        model::root_mesh_nodes(&self.read(id, &e.gltf)?)
    }

    /// Import root node `node` of pre-reduced model `id` exactly as stored: no grounding (the LODs
    /// of a variant share one frame) and `uv1` kept when the entry authored it (`wind`).
    pub fn load_stored(&self, id: &str, node: &str) -> Result<Mesh> {
        let e = self.entry(id)?;
        let gltf = self.read(id, &e.gltf)?;
        let mut mesh = model::load_with(&gltf, &LoadOptions { scene: None, root_node: Some(node), max_texture_px: e.max_texture_px, image_cache: Some(&self.shared_images), weather_masks: e.weather_masks_ref(), weather_protect: &e.weather_protect }, |uri| self.read(id, uri))
            .with_context(|| format!("import model {id} node {node}"))?;
        for part in &mut mesh.parts {
            let m = &mut part.material;
            if m.cutoff >= 0.0 && m.double_sided {
                m.foliage = true;
            }
            if e.wind.is_some() && e.roles.iter().any(|role| role.starts_with("tree:")) {
                m.wind_sway = agf_core::mesh::WindSway::WeightedTree;
            }
        }
        if e.wind.is_none() {
            mark_foliage(&mut mesh);
        }
        self.apply_detail(id, &mut mesh)?;
        Ok(mesh)
    }

    /// Import model `id` (optionally one root node) as a grounded mesh with verified external
    /// buffers and textures; cut-out materials get the model's separate alpha mask.
    pub fn load(&self, id: &str, node: Option<&str>) -> Result<Mesh> {
        self.load_with_weather(id, node, None)
    }

    /// Apply the world model family after import, with optional exact glTF material overrides.
    pub fn load_with_weather(
        &self,
        id: &str,
        node: Option<&str>,
        weather: Option<&agf_core::weather::WeatherFamilies>,
    ) -> Result<Mesh> {
        let e = self.entry(id)?;
        let gltf = self.read(id, &e.gltf)?;
        let family = weather.and_then(|w| w.model_family(id));
        let overrides = weather.zip(family).and_then(|(w, f)| w.materials.get(f));
        let mut names = Vec::new();
        let mut mesh = model::load_with_material_names(
            &gltf,
            &LoadOptions {
                scene: None,
                root_node: node,
                weather_masks: e.weather_masks_ref(),
                weather_protect: &e.weather_protect,
                max_texture_px: e.max_texture_px,
                image_cache: Some(&self.shared_images),
            },
            |uri| self.read(id, uri),
            overrides.map(|_| &mut names),
        )
            .with_context(|| format!("import model {id}"))?;
        if let Some(rel) = &e.alpha_mask {
            let mask = model::image(&self.read(id, rel)?)?;
            let mut merged: Vec<(*const Image, Arc<Image>)> = Vec::new();
            for part in &mut mesh.parts {
                let m = &mut part.material;
                if !(m.cutoff >= 0.0 || m.blend) {
                    continue;
                }
                let Some(tex) = &m.texture else { continue };
                let key = Arc::as_ptr(tex);
                let img = match merged.iter().find(|(k, _)| *k == key) {
                    Some((_, img)) => Arc::clone(img),
                    None => {
                        let img = Arc::new(merge_alpha(tex, &mask));
                        merged.push((key, Arc::clone(&img)));
                        img
                    }
                };
                m.texture = Some(img);
            }
        }
        mark_foliage(&mut mesh);
        self.apply_detail(id, &mut mesh)?;
        ground_mesh(&mut mesh);
        if let Some((weather, family)) = weather.zip(family) {
            if let Some(layers) = weather.families.get(family) {
                if let Some(overrides) = overrides {
                    for (part, name) in mesh.parts.iter_mut().zip(names) {
                        let m = &mut part.material;
                        let rule = name.as_deref().and_then(|name| overrides.get(name));
                        let selected = rule.and_then(|r| weather.families.get(&r.family)).unwrap_or(layers);
                        agf_core::weather::apply_material(m, selected);
                        if !m.weather.protect && !m.foliage && !m.blend && m.cutoff < 0.0 && m.impostor == 0 {
                            if let Some(rgb) = rule.and_then(|r| r.base_linear()) {
                                m.base[..3].copy_from_slice(&rgb);
                                m.texture = None;
                            }
                        }
                    }
                } else {
                    agf_core::weather::apply(&mut mesh, layers);
                }
            }
        }
        Ok(mesh)
    }

    /// Attach the entry's detail layer (if any) to every part's material.
    fn apply_detail(&self, id: &str, mesh: &mut Mesh) -> Result<()> {
        let Some(d) = self.entry(id)?.detail.clone() else { return Ok(()) };
        let img = Arc::new(model::image(&self.read(id, &d.texture)?)?);
        let triplanar = d.projection == DetailProjection::Triplanar;
        let tiling = if triplanar {
            1.0 / d.tile_m.context("triplanar detail missing tile_m")?
        } else {
            d.tiling
        };
        for part in &mut mesh.parts {
            let s = &mut part.material.surface;
            s.detail_normal = Some(Arc::clone(&img));
            s.detail_tiling = tiling;
            s.detail_strength = d.strength;
            s.detail_albedo = d.albedo;
            s.detail_triplanar = triplanar;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_model_file_is_hash_locked_cc0_and_verifies() -> Result<()> {
        let dir = library_dir();
        if !dir.join("manifest.json").is_file() {
            return Ok(());
        }
        let lib = ModelLibrary::open(&dir)?;
        assert!(lib.manifest.models.len() >= 15, "{}", lib.manifest.models.len());
        let n = lib.verify_all()?;
        assert!(n >= lib.manifest.models.len() * 3);
        for (id, e) in &lib.manifest.models {
            assert!(!e.tags.is_empty(), "{id}");
            assert!(!e.author.is_empty(), "{id}");
        }
        Ok(())
    }

    #[test]
    fn tampered_model_file_is_rejected() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        std::fs::create_dir_all(tmp.path().join("m"))?;
        std::fs::write(tmp.path().join("m/m.gltf"), b"{}")?;
        let manifest = serde_json::json!({
            "schema": MANIFEST_SCHEMA,
            "models": {"m": {
                "source": "test", "source_url": "https://example.invalid/m", "license": "CC0-1.0",
                "author": "t", "gltf": "m.gltf", "tags": ["x"],
                "files": {"m.gltf": {"sha256": "00".repeat(32), "bytes": 2}}
            }}
        });
        std::fs::write(tmp.path().join("manifest.json"), manifest.to_string())?;
        let lib = ModelLibrary::open(tmp.path())?;
        let err = format!("{:#}", lib.load("m", None).unwrap_err());
        assert!(err.contains("ASSET_HASH_MISMATCH"), "{err}");
        Ok(())
    }

    #[test]
    fn manifest_rejects_escaping_paths_and_non_cc0() {
        let tmp = tempfile::tempdir().unwrap();
        let write = |files: serde_json::Value, license: &str| {
            let manifest = serde_json::json!({
                "schema": MANIFEST_SCHEMA,
                "models": {"m": {"source": "t", "source_url": "https://e.invalid", "license": license,
                    "author": "t", "gltf": "m.gltf", "files": files}}
            });
            std::fs::write(tmp.path().join("manifest.json"), manifest.to_string()).unwrap();
            load_manifest(tmp.path())
        };
        let f = |k: &str| serde_json::json!({"m.gltf": {"sha256": "", "bytes": 0}, k: {"sha256": "", "bytes": 0}});
        assert!(write(f("../x.bin"), "CC0-1.0").is_err());
        assert!(write(f("/abs.bin"), "CC0-1.0").is_err());
        assert!(write(f("ok/x.bin"), "CC-BY-4.0").is_err());
        assert!(write(f("ok/x.bin"), "CC0-1.0").is_ok());
    }

    #[test]
    fn s01_demo_model_manifest_and_unbundled_open_preserve_validation() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("manifest.json");
        let mut manifest = serde_json::json!({
            "schema": MANIFEST_SCHEMA,
            "models": {"m": {
                "source": "generated", "source_url": "https://example.invalid/m",
                "license": crate::asset_pack::demo_only_test_license(),
                "generated_from": {"generator": "fixture"},
                "author": "test", "gltf": "m.gltf",
                "files": {"m.gltf": {"sha256": "00".repeat(32), "bytes": 2}}
            }}
        });
        let write = |m: &serde_json::Value| std::fs::write(&path, m.to_string());
        write(&manifest)?;
        assert!(format!("{:#}", load_manifest(tmp.path()).unwrap_err()).contains("requires a demo_only library"));
        manifest["demo_only"] = serde_json::json!(true);
        write(&manifest)?;
        assert!(load_manifest(tmp.path())?.demo_only);

        manifest.as_object_mut().unwrap().remove("demo_only");
        manifest["models"]["m"]["source"] = serde_json::json!("project-import");
        manifest["models"]["m"]["license"] = serde_json::json!("LicenseRef-LocalProject");
        write(&manifest)?;
        assert!(load_manifest(tmp.path()).is_err());
        let lib = ModelLibrary::open_unbundled(tmp.path())?;
        assert!(!lib.manifest.demo_only);
        assert_eq!(lib.entry("m")?.license, "LicenseRef-LocalProject");
        manifest["models"]["m"]["max_texture_px"] = serde_json::json!(0);
        write(&manifest)?;
        let err = ModelLibrary::open_unbundled(tmp.path()).err().expect("resize limit must still apply");
        assert!(format!("{err:#}").contains("max_texture_px"));
        Ok(())
    }

    #[test]
    fn detail_layer_validates_and_applies_triplanar_and_uv() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let mdir = tmp.path().join("rock");
        std::fs::create_dir_all(&mdir)?;

        // Minimal single-triangle glTF with external buffer + 2x2 RGBA PNG detail texture.
        let mut bin = Vec::new();
        for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
            bin.extend_from_slice(&f.to_le_bytes());
        }
        for i in [0u16, 1, 2] {
            bin.extend_from_slice(&i.to_le_bytes());
        }
        let gltf = serde_json::json!({
            "asset": {"version": "2.0"},
            "buffers": [{"uri": "m.bin", "byteLength": bin.len()}],
            "bufferViews": [
                {"buffer": 0, "byteOffset": 0, "byteLength": 36},
                {"buffer": 0, "byteOffset": 36, "byteLength": 6}
            ],
            "accessors": [
                {"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3", "min": [0, 0, 0], "max": [1, 1, 0]},
                {"bufferView": 1, "componentType": 5123, "count": 3, "type": "SCALAR"}
            ],
            "meshes": [{"primitives": [{"attributes": {"POSITION": 0}, "indices": 1}]}],
            "nodes": [{"name": "detail_fixture", "mesh": 0}],
            "scenes": [{"nodes": [0]}],
            "scene": 0
        })
        .to_string();
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(2, 2, image::Rgba([128, 128, 255, 128]))
            .write_to(&mut png, image::ImageFormat::Png)?;
        let png_bytes = png.into_inner();
        std::fs::write(mdir.join("m.bin"), &bin)?;
        std::fs::write(mdir.join("m.gltf"), gltf.as_bytes())?;
        std::fs::write(mdir.join("d.png"), &png_bytes)?;

        let entry_file = |bytes: &[u8]| serde_json::json!({"sha256": hex(&Sha256::digest(bytes)), "bytes": bytes.len()});
        let write_manifest = |detail: serde_json::Value| {
            let manifest = serde_json::json!({
                "schema": MANIFEST_SCHEMA,
                "models": {"rock": {
                    "source": "test", "source_url": "https://example.invalid/rock", "license": "CC0-1.0",
                    "author": "t", "gltf": "m.gltf", "tags": ["rock"],
                    "detail": detail,
                    "files": {
                        "m.gltf": entry_file(gltf.as_bytes()),
                        "m.bin": entry_file(&bin),
                        "d.png": entry_file(&png_bytes),
                    }
                }}
            });
            std::fs::write(tmp.path().join("manifest.json"), manifest.to_string()).unwrap();
            ModelLibrary::open(tmp.path())
        };

        let bare = write_manifest(serde_json::Value::Null)?;
        assert!(serde_json::to_value(bare.entry("rock")?)?.get("detail").is_none());
        assert!(bare.load("rock", None)?.parts[0].material.surface.detail_normal.is_none());

        // Triplanar rejects missing or unusable tile_m.
        assert!(write_manifest(serde_json::json!({"texture": "d.png", "projection": "triplanar"})).is_err());
        assert!(write_manifest(serde_json::json!({"texture": "d.png", "projection": "triplanar", "tile_m": 0.0})).is_err());

        assert!(write_manifest(serde_json::json!({"texture": "d.png", "projection": "triplanar", "tile_m": 1e-40})).is_err());
        assert!(write_manifest(serde_json::json!({"texture": "unlocked.png", "tiling": 1.0})).is_err());

        // Triplanar loads with world-space frequency 1 / tile_m.
        let lib = write_manifest(serde_json::json!({
            "texture": "d.png", "projection": "triplanar", "tile_m": 2.0, "strength": 0.8, "albedo": true
        }))?;
        let mesh = lib.load("rock", None)?;
        let s = &mesh.parts[0].material.surface;
        assert!(s.detail_normal.is_some());
        assert!(s.detail_triplanar);
        assert!(s.detail_albedo);
        assert!((s.detail_tiling - 0.5).abs() < 1e-6);
        assert!((s.detail_strength - 0.8).abs() < 1e-6);

        let stored = lib.load_stored("rock", "detail_fixture")?;
        assert!(stored.parts[0].material.surface.detail_triplanar);

        // Legacy UV manifest (no `projection`) keeps UV tiling and rejects non-positive tiling.
        assert!(write_manifest(serde_json::json!({"texture": "d.png", "tiling": 0.0})).is_err());
        let lib_uv = write_manifest(serde_json::json!({"texture": "d.png", "tiling": 8.5, "albedo": true}))?;
        let mesh_uv = lib_uv.load("rock", None)?;
        let s_uv = &mesh_uv.parts[0].material.surface;
        assert!(!s_uv.detail_triplanar);
        assert!((s_uv.detail_tiling - 8.5).abs() < 1e-6);
        std::fs::write(mdir.join("d.png"), b"not the locked PNG")?;
        let err = lib_uv.load("rock", None).err().context("tampered detail must fail")?;
        assert!(format!("{err:#}").contains("ASSET_HASH_MISMATCH"));
        Ok(())
    }

    #[test]
    fn scanned_models_import_grounded_with_real_scale() -> Result<()> {
        let dir = library_dir();
        if !dir.join("manifest.json").is_file() {
            return Ok(());
        }
        let lib = ModelLibrary::open(&dir)?;
        for id in ["wine_barrel_01", "shrub_04"] {
            if !lib.manifest.models.contains_key(id) {
                continue;
            }
            let m = lib.load(id, None)?;
            let [lo, hi] = m.bounds;
            assert!(lo[1].abs() < 1e-5, "{id} base {lo:?}");
            assert!((lo[0] + hi[0]).abs() < 1e-4 && (lo[2] + hi[2]).abs() < 1e-4, "{id} centred");
            // Physical size agrees with the source's published dimensions (Blender z-up -> glTF y-up).
            let dims = &lib.entry(id)?.dimensions_m;
            if dims.len() == 3 && id == "wine_barrel_01" {
                let h = hi[1] - lo[1];
                assert!((h - dims[2]).abs() < dims[2] * 0.1 + 0.02, "{id}: height {h} vs {}", dims[2]);
            }
            assert!(m.parts.iter().all(|p| p.vertices.iter().all(|v| (glam::Vec4::from(v.tangent).truncate().length() - 1.0).abs() < 1e-3)));
        }
        if lib.manifest.models.contains_key("shrub_02") {
            let pieces = lib.pieces("shrub_02")?;
            assert!(pieces.len() >= 2);
            let one = lib.load("shrub_02", Some(&pieces[0]))?;
            let all = lib.load("shrub_02", None)?;
            let tris = |m: &Mesh| m.parts.iter().map(|p| p.indices.len()).sum::<usize>();
            assert!(tris(&one) < tris(&all));
            // Cut-out foliage got its alpha from the separate mask.
            let tex = one.parts[0].material.texture.as_ref().unwrap();
            assert!(tex.rgba.chunks(4).any(|p| p[3] < 16) && tex.rgba.chunks(4).any(|p| p[3] > 240));
        }
        Ok(())
    }

    #[test]
    fn weather_masks_and_protect_flow_through_model_library_and_lod() -> Result<()> {
        use base64::Engine as _;
        let tmp = tempfile::tempdir()?;
        let model_dir = tmp.path().join("wall_piece");
        std::fs::create_dir_all(&model_dir)?;
        // Dense triangles with COLOR_0 in one asset: default stone, protected trim and slate.
        let mut bin = Vec::new();
        for p in [[0.0f32, 0.0, 0.0], [0.4, 0.0, 0.0], [0.0, 0.4, 0.0]] {
            for c in p {
                bin.extend_from_slice(&c.to_le_bytes());
            }
        }
        for c in [[0.8f32, 0.4, 1.0, 0.6], [0.2, 0.6, 1.0, 0.3], [0.5, 0.1, 0.8, 0.9]] {
            for v in c {
                bin.extend_from_slice(&v.to_le_bytes());
            }
        }
        for v in [0.0f32, 0.0, 1.0, 0.0, 0.0, 1.0] {
            bin.extend_from_slice(&v.to_le_bytes());
        }
        let uri = format!("data:application/octet-stream;base64,{}", base64::engine::general_purpose::STANDARD.encode(&bin));
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(2, 2, image::Rgba([128, 128, 255, 255]))
            .write_to(&mut png, image::ImageFormat::Png)?;
        let png_uri = format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png.into_inner()));
        let gltf_bytes = serde_json::json!({
            "asset": {"version": "2.0"},
            "buffers": [{"uri": uri, "byteLength": bin.len()}],
            "bufferViews": [
                {"buffer": 0, "byteOffset": 0, "byteLength": 36},
                {"buffer": 0, "byteOffset": 36, "byteLength": 48},
                {"buffer": 0, "byteOffset": 84, "byteLength": 24}
            ],
            "accessors": [
                {"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3", "min": [0, 0, 0], "max": [0.4, 0.4, 0]},
                {"bufferView": 1, "componentType": 5126, "count": 3, "type": "VEC4"},
                {"bufferView": 2, "componentType": 5126, "count": 3, "type": "VEC2"}
            ],
            "images": [{"uri": png_uri}],
            "textures": [{"source": 0}],
            "materials": [
                {"name": "stone", "pbrMetallicRoughness": {"metallicFactor": 0}},
                {"name": "trim", "pbrMetallicRoughness": {"metallicFactor": 0}},
                {"name": "roof", "normalTexture": {"index": 0}, "pbrMetallicRoughness": {
                    "metallicFactor": 0, "roughnessFactor": 0.7, "baseColorTexture": {"index": 0}
                }}
            ],
            "meshes": [{"primitives": [
                {"attributes": {"POSITION": 0, "COLOR_0": 1}, "material": 0},
                {"attributes": {"POSITION": 0, "COLOR_0": 1}, "material": 1},
                {"attributes": {"POSITION": 0, "COLOR_0": 1, "TEXCOORD_0": 2}, "material": 2}
            ]}],
            "nodes": [{"mesh": 0, "name": "piece"}],
            "scenes": [{"nodes": [0]}]
        })
        .to_string()
        .into_bytes();
        let sha = hex(&Sha256::digest(&gltf_bytes));
        std::fs::write(model_dir.join("wall.gltf"), &gltf_bytes)?;
        let manifest = serde_json::json!({
            "schema": MANIFEST_SCHEMA,
            "models": {"wall_piece": {
                "source": "generated", "source_url": "https://example.invalid/wall", "license": "Proprietary-Test",
                "author": "test", "gltf": "wall.gltf",
                "weather_masks": {"carrier": "COLOR_0", "height_ref_m": 3.0},
                "weather_protect": ["trim"],
                "files": {"wall.gltf": {"sha256": sha, "bytes": gltf_bytes.len()}}
            }}
        });
        std::fs::write(tmp.path().join("manifest.json"), manifest.to_string())?;
        let lib = ModelLibrary::open_unbundled(tmp.path())?;
        let mut mesh = lib.load("wall_piece", None)?;
        let stored = lib.load_stored("wall_piece", "piece")?;
        assert!(stored.parts[0].material.weather.masks);
        assert!(stored.parts[1].material.weather.protect);
        assert_eq!(stored.parts[0].weather_masks, mesh.parts[0].weather_masks);
        assert!(mesh.parts[0].material.weather.masks);
        assert_eq!(mesh.parts[0].material.weather.masks_height_ref_m, 3.0);
        assert!(!mesh.parts[0].material.weather.protect);
        assert!(mesh.parts[1].material.weather.protect);
        assert_eq!(mesh.parts[0].weather_masks.as_ref().unwrap()[0][0], 204);
        assert_eq!(mesh.parts[0].vertices[0].weights, [1.0, 0.0, 0.0, 0.0]);
        assert!(crate::weather_masks::lint_strict(&mesh)?.iter().all(|l| l.pass));
        agf_core::weather::apply(&mut mesh, &agf_core::weather::WeatherLayers { macro_value: 0.3, ..Default::default() });
        assert!(mesh.parts[0].material.weather.is_active() && mesh.parts[0].material.weather.masks);
        assert!(!mesh.parts[1].material.weather.is_active());
        let lod = crate::lod::cluster(&mesh, 0.1);
        assert!(lod.parts[0].material.weather.masks && lod.parts[1].material.weather.protect);
        let families: agf_core::weather::WeatherFamilies = serde_json::from_value(serde_json::json!({
            "families": {"stone": {"lichen": 0.5}, "slate": {"instance_value": 0.015}},
            "model_prefixes": {"wall_": "stone"},
            "materials": {"stone": {
                "roof": {"family": "slate", "base_srgb": [0.25, 0.25, 0.25]},
                "trim": {"family": "slate", "base_srgb": [0.25, 0.25, 0.25]}
            }}
        }))?;
        families.validate().map_err(anyhow::Error::msg)?;
        let before = lib.load("wall_piece", None)?;
        let after = lib.load_with_weather("wall_piece", None, Some(&families))?;
        let materials = &after.parts;
        assert_eq!(materials[0].material.weather.lichen, 0.5);
        assert!(materials[1].material.weather.protect);
        assert_eq!(materials[1].material.base, before.parts[1].material.base);
        let (old_roof, roof) = (&before.parts[2].material, &materials[2].material);
        assert!(old_roof.texture.is_some() && roof.texture.is_none());
        assert!((roof.base[0] - 0.050_876).abs() < 1e-6);
        assert!(roof.maps[0].is_some());
        assert_eq!(roof.roughness, old_roof.roughness);
        assert_eq!(roof.weather.lichen, 0.0);
        assert_eq!(roof.weather.instance_value, 0.015);
        assert!(roof.weather.masks);
        Ok(())
    }
}
