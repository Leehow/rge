//! Hash-locked library of imported scanned PBR sets (`assets/pbr/manifest.json`).
//!
//! The procedural presets in [`crate::mat_gen`] stay the deterministic fallback. When the library
//! is present, outdoor content binds roles (`mat:*`, `terrain:*`, `leaf:*`) to scanned CC0 sets
//! fetched by `tools/fetch_pbr_assets.py`. Every file is verified against the SHA-256 recorded in
//! the manifest before decoding, so a build either uses exactly the reviewed bytes or falls back.
//!
//! Set `AGF_PBR_LIBRARY=off` to force the procedural fallback, or to a directory to override the
//! default `<tools_root>/assets/pbr`.
use agf_core::mesh::Image;
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};

#[derive(Debug, Clone, Deserialize)]
pub struct FileEntry {
    pub path: String,
    pub sha256: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SetEntry {
    pub source: String,
    pub source_url: String,
    pub license: String,
    #[serde(default)]
    pub author: String,
    pub world_size_m: f32,
    pub roles: Vec<String>,
    pub files: BTreeMap<String, FileEntry>,
    /// Provenance for generated-private or demo-only sets (legacy wire field name).
    #[serde(default)]
    pub generated_from: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Manifest {
    pub schema: String,
    pub sets: BTreeMap<String, SetEntry>,
}

/// One decoded set, resized to the requested square size. `arm` packs occlusion (R),
/// roughness (G) and metalness (B) exactly like glTF's ORM convention.
#[derive(Debug, Clone)]
pub struct PbrSet {
    pub id: String,
    pub world_size_m: f32,
    pub albedo: Arc<Image>,
    pub normal: Arc<Image>,
    pub arm: Arc<Image>,
    /// Alpha mask for foliage atlases (also folded into `albedo.a`).
    pub opacity: Option<Arc<Image>>,
    /// True when the set came from a generated overlay library (not a CC0 scan).
    pub generated: bool,
}

pub fn library_dir() -> Option<PathBuf> {
    match std::env::var("AGF_PBR_LIBRARY") {
        Ok(v) if v.eq_ignore_ascii_case("off") || v == "0" => None,
        Ok(v) if !v.is_empty() => Some(PathBuf::from(v)),
        _ => Some(crate::tools_root().join("assets/pbr")),
    }
}

fn canonical_path_str(p: &Path) -> String {
    std::fs::canonicalize(p)
        .unwrap_or_else(|_| p.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

fn load_manifest_with_sha256(dir: &Path) -> Result<(Manifest, String)> {
    read_manifest(&dir.join("manifest.json"))
}

pub fn load_manifest_file(path: &Path) -> Result<Manifest> {
    read_manifest(path).map(|(m, _)| m)
}

pub(crate) fn read_manifest(path: &Path) -> Result<(Manifest, String)> {
    let raw = std::fs::read(path)
        .with_context(|| format!("read PBR manifest {}", path.display()))?;
    let sha = hex(&Sha256::digest(&raw));
    let m: Manifest = serde_json::from_slice(&raw)
        .with_context(|| format!("parse PBR manifest {}", path.display()))?;
    ensure!(
        m.schema == "rge-pbr-library/0.1",
        "unsupported PBR manifest schema {}",
        m.schema
    );
    for (id, set) in &m.sets {
        // CC0 is the default library; generated sets are accepted only with provenance and are
        // kept out of assets/pbr (they live in an overlay library, see `AGF_PBR_OVERLAY`).
        let demo_only = crate::asset_pack::is_demo_only_license(&set.license);
        let provenance = set.generated_from.as_ref();
        ensure!(
            set.license == "CC0-1.0"
                || (set.license == "generated-private" && provenance.is_some())
                || (demo_only && provenance.and_then(serde_json::Value::as_object).is_some_and(|p| !p.is_empty())),
            "set {id}: only CC0-1.0 or provenance-carrying generated-private / demo-only sets are accepted"
        );
        ensure!(
            set.world_size_m.is_finite() && set.world_size_m > 0.0,
            "set {id}: world_size_m must be positive"
        );
    }
    Ok((m, sha))
}

pub fn load_manifest(dir: &Path) -> Result<Manifest> {
    load_manifest_with_sha256(dir).map(|(m, _)| m)
}

fn read_verified(dir: &Path, id: &str, entry: &FileEntry) -> Result<Vec<u8>> {
    ensure!(
        !entry.path.contains("..") && !entry.path.starts_with('/'),
        "set {id}: file path escapes the library"
    );
    let bytes = std::fs::read(dir.join(id).join(&entry.path))
        .with_context(|| format!("read {id}/{}", entry.path))?;
    let digest = hex(&Sha256::digest(&bytes));
    ensure!(
        digest == entry.sha256,
        "ASSET_HASH_MISMATCH: {id}/{} is {digest}, manifest locks {}",
        entry.path,
        entry.sha256
    );
    Ok(bytes)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn decode(bytes: &[u8], size: u32) -> Result<image::RgbaImage> {
    let img = image::load_from_memory(bytes).context("decode PBR texture")?;
    let img = if img.width() != size || img.height() != size {
        img.resize_exact(size, size, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    Ok(img.to_rgba8())
}

fn to_image(img: image::RgbaImage) -> Arc<Image> {
    Arc::new(Image {
        width: img.width(),
        height: img.height(),
        rgba: img.into_raw(),
    })
}

/// Decode and verify one set at `size`×`size`.
pub fn load_set(dir: &Path, manifest: &Manifest, id: &str, size: u32) -> Result<PbrSet> {
    let set = manifest
        .sets
        .get(id)
        .with_context(|| format!("unknown PBR set {id}"))?;
    let file = |role: &str| -> Result<Option<image::RgbaImage>> {
        match set.files.get(role) {
            Some(f) => Ok(Some(decode(&read_verified(dir, id, f)?, size)?)),
            None => Ok(None),
        }
    };
    let mut albedo = file("albedo")?.with_context(|| format!("set {id} has no albedo"))?;
    let normal = file("normal")?.unwrap_or_else(|| {
        image::RgbaImage::from_pixel(size, size, image::Rgba([128, 128, 255, 255]))
    });
    let mut arm = match file("arm")? {
        Some(arm) => arm,
        None => {
            let rough = file("roughness")?;
            let ao = file("ao")?;
            let mut out = image::RgbaImage::from_pixel(size, size, image::Rgba([255, 200, 0, 255]));
            for (x, y, px) in out.enumerate_pixels_mut() {
                if let Some(ao) = &ao {
                    px[0] = ao.get_pixel(x, y)[0];
                }
                if let Some(r) = &rough {
                    px[1] = r.get_pixel(x, y)[0];
                }
            }
            out
        }
    };
    // Optional height map: fetched on demand (not bundled in the engine tree). When present on
    // disk its SHA-256 is verified and packed into arm.a; when absent arm.a stays 255.
    if let Some(f) = set.files.get("height")
        && dir.join(id).join(&f.path).is_file()
    {
        let height = decode(&read_verified(dir, id, f)?, size)?;
        for (x, y, px) in arm.enumerate_pixels_mut() {
            px[3] = height.get_pixel(x, y)[0];
        }
    }
    let opacity = file("opacity")?;
    if let Some(op) = &opacity {
        for (x, y, px) in albedo.enumerate_pixels_mut() {
            px[3] = op.get_pixel(x, y)[0];
        }
    }
    Ok(PbrSet {
        id: id.to_owned(),
        world_size_m: set.world_size_m,
        albedo: to_image(albedo),
        normal: to_image(normal),
        arm: to_image(arm),
        opacity: opacity.map(to_image),
        generated: set.generated_from.is_some(),
    })
}

/// Process-wide cache: role → decoded set. `None` when the library is disabled or missing,
/// in which case callers keep the procedural presets.
pub struct Library {
    dir: PathBuf,
    manifest: Manifest,
    manifest_sha256: String,
    /// Optional overlay (`AGF_PBR_OVERLAY=<dir>`): its set ids and roles take precedence over the
    /// base library, so a data directory swaps materials without touching assets/pbr.
    overlay: Option<(PathBuf, Manifest, String)>,
    cache: Mutex<BTreeMap<(String, u32), Arc<PbrSet>>>,
}

fn fingerprint_set(scope: &str, dir: &Path, manifest_sha256: &str, id: &str, set: &SetEntry) -> String {
    let mut h = Sha256::new();
    h.update(scope.as_bytes());
    h.update([0]);
    h.update(canonical_path_str(dir).as_bytes());
    h.update([0]);
    h.update(manifest_sha256.as_bytes());
    h.update([0]);
    h.update(id.as_bytes());
    h.update([0]);
    h.update(set.world_size_m.to_bits().to_le_bytes());
    h.update([u8::from(set.generated_from.is_some())]);
    for (file_role, entry) in &set.files {
        h.update(file_role.as_bytes());
        h.update([0]);
        h.update(entry.path.as_bytes());
        h.update([0]);
        h.update(entry.sha256.as_bytes());
        h.update([0]);
        let path = dir.join(id).join(&entry.path);
        if file_role == "height" && !path.is_file() {
            h.update(b"absent");
        } else {
            match std::fs::read(&path) {
                Ok(bytes) => {
                    h.update((bytes.len() as u64).to_le_bytes());
                    h.update(Sha256::digest(&bytes));
                }
                Err(_) => h.update(b"missing"),
            }
        }
        h.update([0]);
    }
    hex(&h.finalize())
}

impl Library {
    /// Open a PBR library at `dir` with an optional `overlay` directory.
    pub fn open(dir: impl Into<PathBuf>, overlay: Option<PathBuf>) -> Result<Self> {
        let dir = dir.into();
        let (manifest, manifest_sha256) = load_manifest_with_sha256(&dir)?;
        let overlay = match overlay {
            Some(odir) => {
                let (om, osha) = load_manifest_with_sha256(&odir)?;
                Some((odir, om, osha))
            }
            None => None,
        };
        Ok(Self {
            dir,
            manifest,
            manifest_sha256,
            overlay,
            cache: Mutex::new(BTreeMap::new()),
        })
    }

    pub fn shared() -> Option<&'static Library> {
        static LIB: OnceLock<Option<Library>> = OnceLock::new();
        LIB.get_or_init(|| {
            let dir = library_dir()?;
            let overlay = std::env::var_os("AGF_PBR_OVERLAY").map(PathBuf::from).and_then(|d| {
                match load_manifest_with_sha256(&d) {
                    Ok((m, sha)) => Some((d, m, sha)),
                    Err(e) => {
                        eprintln!("AGF_PBR_OVERLAY ignored: {e:#}");
                        None
                    }
                }
            });
            match load_manifest_with_sha256(&dir) {
                Ok((manifest, manifest_sha256)) => Some(Library {
                    dir,
                    manifest,
                    manifest_sha256,
                    overlay,
                    cache: Mutex::new(BTreeMap::new()),
                }),
                Err(_) => None,
            }
        })
        .as_ref()
    }

    /// Current default PBR library, automatically reloading if `manifest.json` (or `AGF_PBR_LIBRARY`
    /// / `AGF_PBR_OVERLAY`) changed on disk.
    fn current_slot() -> &'static Mutex<Option<((String, String, Option<(String, String)>), Arc<Library>)>> {
        static CURRENT: OnceLock<Mutex<Option<((String, String, Option<(String, String)>), Arc<Library>)>>> =
            OnceLock::new();
        CURRENT.get_or_init(Default::default)
    }

    /// Drop the cached default PBR library so the next [`Self::current`] call re-opens from disk.
    pub fn invalidate_current() {
        *Self::current_slot().lock().unwrap() = None;
    }

    pub fn current() -> Option<Arc<Library>> {
        type SnapshotKey = (String, String, Option<(String, String)>);
        let dir = library_dir()?;
        let base_raw = std::fs::read(dir.join("manifest.json")).ok()?;
        let base_sha = hex(&Sha256::digest(&base_raw));
        let overlay_dir = std::env::var_os("AGF_PBR_OVERLAY")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
        let overlay_key = overlay_dir.as_ref().and_then(|odir| {
            let raw = std::fs::read(odir.join("manifest.json")).ok()?;
            Some((canonical_path_str(odir), hex(&Sha256::digest(&raw))))
        });
        let key: SnapshotKey = (canonical_path_str(&dir), base_sha, overlay_key);
        let slot = Self::current_slot();
        if let Some((cached_key, cached_lib)) = slot.lock().unwrap().as_ref()
            && *cached_key == key
        {
            return Some(Arc::clone(cached_lib));
        }
        let overlay = overlay_dir.and_then(|d| match load_manifest_with_sha256(&d) {
            Ok((m, sha)) => Some((d, m, sha)),
            Err(e) => {
                eprintln!("AGF_PBR_OVERLAY ignored: {e:#}");
                None
            }
        });
        let (manifest, manifest_sha256) = load_manifest_with_sha256(&dir).ok()?;
        let lib = Arc::new(Library {
            dir,
            manifest,
            manifest_sha256,
            overlay,
            cache: Mutex::new(BTreeMap::new()),
        });
        *slot.lock().unwrap() = Some((key, Arc::clone(&lib)));
        Some(lib)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn overlay_dir(&self) -> Option<&Path> {
        self.overlay.as_ref().map(|(d, _, _)| d.as_path())
    }

    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    pub fn overlay_manifest(&self) -> Option<&Manifest> {
        self.overlay.as_ref().map(|(_, m, _)| m)
    }

    /// Deterministic fingerprint of this library's root directory, overlay directory, and manifest
    /// content hashes (including live on-disk `manifest.json` bytes when readable).
    pub fn manifest_fingerprint(&self) -> String {
        let mut h = Sha256::new();
        h.update(canonical_path_str(&self.dir).as_bytes());
        h.update([0]);
        h.update(self.manifest_sha256.as_bytes());
        h.update([0]);
        if let Ok(raw) = std::fs::read(self.dir.join("manifest.json")) {
            h.update(Sha256::digest(&raw));
        }
        h.update([0]);
        if let Some((odir, _, osha)) = &self.overlay {
            h.update(canonical_path_str(odir).as_bytes());
            h.update([0]);
            h.update(osha.as_bytes());
            h.update([0]);
            if let Ok(raw) = std::fs::read(odir.join("manifest.json")) {
                h.update(Sha256::digest(&raw));
            }
        }
        hex(&h.finalize())
    }

    /// Deterministic content fingerprint for the set resolving `role`, including on-disk file bytes.
    pub fn role_fingerprint(&self, role: &str) -> String {
        if let Some((odir, om, osha)) = &self.overlay
            && let Some((id, set)) = om.sets.iter().find(|(_, s)| s.roles.iter().any(|r| r == role))
        {
            return fingerprint_set("overlay", odir, osha, id, set);
        }
        match self
            .manifest
            .sets
            .iter()
            .find(|(_, s)| s.roles.iter().any(|r| r == role))
        {
            Some((id, set)) => fingerprint_set("base", &self.dir, &self.manifest_sha256, id, set),
            None => "none".to_owned(),
        }
    }

    /// Deterministic content fingerprint for set `id`, including on-disk file bytes.
    pub fn set_fingerprint(&self, id: &str) -> String {
        if let Some((odir, om, osha)) = &self.overlay
            && let Some(set) = om.sets.get(id)
        {
            return fingerprint_set("overlay", odir, osha, id, set);
        }
        match self.manifest.sets.get(id) {
            Some(set) => fingerprint_set("base", &self.dir, &self.manifest_sha256, id, set),
            None => "none".to_owned(),
        }
    }

    /// The set with library id `id` (kit materials may name a set directly), decoded at `size`;
    /// the overlay library is searched first.
    pub fn set(&self, id: &str, size: u32) -> Result<Option<Arc<PbrSet>>> {
        let (dir, manifest, key) = match &self.overlay {
            Some((odir, om, _)) if om.sets.contains_key(id) => (odir, om, format!("overlay:{id}")),
            _ if self.manifest.sets.contains_key(id) => (&self.dir, &self.manifest, id.to_owned()),
            _ => return Ok(None),
        };
        let key = (key, size);
        if let Some(hit) = self.cache.lock().unwrap().get(&key) {
            return Ok(Some(Arc::clone(hit)));
        }
        let set = Arc::new(load_set(dir, manifest, id, size)?);
        self.cache.lock().unwrap().insert(key, Arc::clone(&set));
        Ok(Some(set))
    }

    /// The set bound to `role`, decoded at `size`. Errors (hash mismatch, decode) are returned
    /// rather than silently falling back, so a corrupted library is visible.
    pub fn role(&self, role: &str, size: u32) -> Result<Option<Arc<PbrSet>>> {
        if let Some((_, om, _)) = &self.overlay
            && let Some((id, _)) = om.sets.iter().find(|(_, s)| s.roles.iter().any(|r| r == role))
        {
            return self.set(&id.clone(), size);
        }
        let Some((id, _)) = self
            .manifest
            .sets
            .iter()
            .find(|(_, s)| s.roles.iter().any(|r| r == role))
        else {
            return Ok(None);
        };
        let key = (id.clone(), size);
        if let Some(hit) = self.cache.lock().unwrap().get(&key) {
            return Ok(Some(Arc::clone(hit)));
        }
        let set = Arc::new(load_set(&self.dir, &self.manifest, id, size)?);
        self.cache.lock().unwrap().insert(key, Arc::clone(&set));
        Ok(Some(set))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s01_demo_pbr_requires_provenance() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let license = crate::asset_pack::demo_only_test_license();
        let mut manifest = serde_json::json!({
            "schema": "rge-pbr-library/0.1", "sets": {"sample": {
                "source": "fixture", "source_url": "https://example.invalid/sample",
                "license": license, "world_size_m": 1.0, "roles": [], "files": {}
            }}
        });
        let write = |m: &serde_json::Value| std::fs::write(tmp.path().join("manifest.json"), m.to_string());
        write(&manifest)?;
        assert!(load_manifest(tmp.path()).is_err());

        for invalid in [serde_json::json!({}), serde_json::json!("unstructured")] {
            manifest["sets"]["sample"]["generated_from"] = invalid;
            write(&manifest)?;
            assert!(load_manifest(tmp.path()).is_err());
        }
        manifest["sets"]["sample"]["generated_from"] = serde_json::json!({"source_id": "sample"});
        write(&manifest)?;
        assert_eq!(load_manifest(tmp.path())?.sets["sample"].license, license);
        assert_eq!(load_manifest_file(&tmp.path().join("manifest.json"))?.sets["sample"].license, license);
        manifest["sets"]["sample"]["license"] = serde_json::json!("LicenseRef-Unknown");
        write(&manifest)?;
        assert!(load_manifest(tmp.path()).is_err());
        Ok(())
    }

    #[test]
    fn manifest_hashes_lock_every_file_when_library_is_present() -> Result<()> {
        let Some(dir) = library_dir() else {
            return Ok(());
        };
        if !dir.join("manifest.json").is_file() {
            return Ok(());
        }
        let m = load_manifest(&dir)?;
        assert!(!m.sets.is_empty());
        for (id, set) in &m.sets {
            assert!(set.source_url.starts_with("https://"));
            for (role, f) in &set.files {
                if role == "height" && !dir.join(id).join(&f.path).is_file() {
                    assert_eq!(f.sha256.len(), 64, "height manifest hash must be SHA-256 hex");
                    continue;
                }
                read_verified(&dir, id, f)?;
            }
        }
        Ok(())
    }

    #[test]
    fn tampered_bytes_are_rejected() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("x")).unwrap();
        std::fs::write(tmp.path().join("x/a.jpg"), b"not the locked bytes").unwrap();
        let entry = FileEntry {
            path: "a.jpg".into(),
            sha256: "00".repeat(32),
        };
        let err = read_verified(tmp.path(), "x", &entry)
            .unwrap_err()
            .to_string();
        assert!(err.contains("ASSET_HASH_MISMATCH"), "{err}");
    }

    #[test]
    fn generated_sets_need_provenance() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let set = |generated: bool| {
            let mut v = serde_json::json!({"source": "generated", "source_url": "generated:x", "license": "generated-private",
                "world_size_m": 1.0, "roles": [], "files": {}});
            if generated {
                v["generated_from"] = serde_json::json!({"input_image": "x.png"});
            }
            v
        };
        std::fs::write(dir.path().join("manifest.json"), serde_json::to_vec(&serde_json::json!({"schema": "rge-pbr-library/0.1", "sets": {"g": set(true)}}))?)?;
        assert!(load_manifest(dir.path())?.sets["g"].generated_from.is_some());
        std::fs::write(dir.path().join("manifest.json"), serde_json::to_vec(&serde_json::json!({"schema": "rge-pbr-library/0.1", "sets": {"g": set(false)}}))?)?;
        assert!(load_manifest(dir.path()).is_err());
        Ok(())
    }

    #[test]
    fn cobble_heightmap_packs_into_arm_alpha_when_library_is_present() -> Result<()> {
        // Verify heightmap packing into arm.a and graceful fallback when optional height is absent.
        let tmp = tempfile::tempdir()?;
        let set_dir = tmp.path().join("cobble_test");
        std::fs::create_dir_all(&set_dir)?;
        let write_png = |name: &str, img: &image::RgbaImage| -> Result<FileEntry> {
            let mut buf = Vec::new();
            img.write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)?;
            std::fs::write(set_dir.join(name), &buf)?;
            Ok(FileEntry {
                path: name.into(),
                sha256: hex(&Sha256::digest(&buf)),
            })
        };
        let albedo = write_png(
            "albedo.png",
            &image::RgbaImage::from_pixel(16, 16, image::Rgba([128, 128, 128, 255])),
        )?;
        let mut h_img = image::RgbaImage::new(16, 16);
        for (x, _, px) in h_img.enumerate_pixels_mut() {
            let v = (x * 17) as u8;
            *px = image::Rgba([v, v, v, 255]);
        }
        let height = write_png("height.png", &h_img)?;
        let mut files = BTreeMap::new();
        files.insert("albedo".into(), albedo);
        files.insert("height".into(), height);
        let manifest = Manifest {
            schema: "rge-pbr-library/0.1".into(),
            sets: BTreeMap::from([(
                "cobble_test".into(),
                SetEntry {
                    source: "test".into(),
                    source_url: "https://example.com".into(),
                    license: "CC0-1.0".into(),
                    author: String::new(),
                    roles: vec!["terrain:cobble".into()],
                    world_size_m: 2.0,
                    files,
                    generated_from: None,
                },
            )]),
        };
        let packed = load_set(tmp.path(), &manifest, "cobble_test", 16)?;
        let (mut lo, mut hi) = (u8::MAX, u8::MIN);
        for px in packed.arm.rgba.chunks_exact(4) {
            lo = lo.min(px[3]);
            hi = hi.max(px[3]);
        }
        assert!(hi.saturating_sub(lo) > 64, "heightmap should span arm.a, got {lo}..{hi}");
        // Removing the optional on-demand height file falls back cleanly to arm.a = 255.
        std::fs::remove_file(set_dir.join("height.png"))?;
        let fallback = load_set(tmp.path(), &manifest, "cobble_test", 16)?;
        assert!(fallback.arm.rgba.chunks_exact(4).all(|px| px[3] == 255));
        Ok(())
    }
}
