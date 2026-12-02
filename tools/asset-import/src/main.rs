//! `asset-import`: the engine's import tool for assets an agent found itself (ADR-023).
//!
//! The engine names no sources. An agent finds an asset, checks its licence, and imports it into
//! a project, declaring role, licence and source:
//!
//! ```text
//! asset-import import --project DIR --id ID --role tree:pine --license CC0-1.0 --source URL
//!     (--input PATH | --fetch-list FILE.json | --url URL.glb)
//!     [--alpha TEXTURE=MASK]... [--author A] [--also-role R]... [--tag T]...
//!     [--variants N] [--lod0 N] [--impostor 8x160] [--merge-roots] [--generated-from FILE.json]
//!     [--cache DIR] [--yes]
//! asset-import fetch --project DIR --all [--cache DIR] [--yes]
//! ```
//!
//! Steps: acquire (local path, or download into the machine cache `AGF_ASSET_CACHE`, default
//! `~/Library/Caches/agf/assets`, with the planned size printed first and `--yes` required to
//! download) -> read glTF -> process for the role kind (`assets/roles/asset-roles.json`):
//! trees get quadric-simplified wood, baked foliage cards, wind/occlusion `uv1` and per-variant
//! hemi-octahedral impostors; other mesh kinds get quadric LOD chains (cut-outs border-locked,
//! then card culling) -> validate against the role requirements and the project's licence
//! allow-list -> install into `<project>/.assets/<id>/` and write the lockfile entry
//! (`assets.lock.json`: declared licence and source, input URLs + SHA-256, settings, output
//! hashes). `fetch --all` re-acquires the locked inputs and re-runs the processing, refusing if
//! any output hash differs. Processing is single-threaded and deterministic.
mod gltf_in;
mod gltf_out;
mod reduce;
mod tree;

use agf_assets::{
    asset_resolve::Policy,
    asset_roles,
    impostor::{self, ImpostorSettings},
    model::{self, LoadOptions},
    model_library::{LodLevel, LodVariant, ModelEntry, ModelFile, StoredImpostor},
    project_assets::{ImportInput, InputFile, LOCK_FILE, LOCK_SCHEMA, LockedAsset},
};
use agf_core::mesh::Image;
use anyhow::{Context, Result, bail, ensure};
use glam::Vec3;
use reduce::Geo;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Command,
};

const TOOL: &str = "asset-import 0.1";

fn sha_hex(b: &[u8]) -> String {
    Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

fn sha_file(p: &Path) -> Result<String> {
    Ok(sha_hex(&std::fs::read(p).with_context(|| format!("read {}", p.display()))?))
}

fn cache_dir(arg: Option<&String>) -> PathBuf {
    if let Some(a) = arg {
        return PathBuf::from(a);
    }
    match std::env::var("AGF_ASSET_CACHE") {
        Ok(v) if !v.is_empty() => PathBuf::from(v),
        _ => PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into())).join("Library/Caches/agf/assets"),
    }
}

/// Cache location of a URL: `<cache>/<host>/<path>`.
fn cached_path(cache: &Path, url: &str) -> Result<PathBuf> {
    let rest = url.strip_prefix("https://").with_context(|| format!("only https downloads: {url}"))?;
    let rest = rest.split(['?', '#']).next().unwrap();
    ensure!(!rest.split('/').any(|c| c == ".."), "unsafe URL path {url}");
    let rel: PathBuf = rest.split('/').filter(|c| !c.is_empty() && *c != ".").collect();
    Ok(cache.join(rel))
}

fn remote_size(url: &str) -> Option<u64> {
    let out = Command::new("curl").args(["-sIL", "--max-time", "30", url]).output().ok()?;
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let (k, v) = l.split_once(':')?;
            if k.trim().eq_ignore_ascii_case("content-length") { v.trim().parse().ok() } else { None }
        })
        .last()
}

fn download(url: &str, dest: &Path) -> Result<()> {
    std::fs::create_dir_all(dest.parent().unwrap())?;
    let tmp = dest.with_extension("part");
    let st = Command::new("curl").args(["-fsSL", "--retry", "3", "-A", "rge-asset-import/0.1", "-o"]).arg(&tmp).arg(url).status().context("run curl")?;
    ensure!(st.success(), "download failed: {url}");
    std::fs::rename(&tmp, dest)?;
    Ok(())
}

/// Input files located on disk: relative path -> (actual path, provenance).
struct Staged {
    entry: String,
    files: BTreeMap<String, (PathBuf, String)>,
    alpha: BTreeMap<String, String>,
}

/// URL fetch plan: (rel, url, cache path, expected sha256, size).
type Plan = Vec<(String, String, PathBuf, Option<String>, Option<u64>)>;

fn plan_and_fetch(plan: Plan, yes: bool, out: &mut Value) -> Result<bool> {
    let missing: Vec<_> = plan.iter().filter(|p| !p.2.is_file()).collect();
    let mut total = 0u64;
    let mut unknown = 0;
    let mut rows = Vec::new();
    for (rel, url, _, _, size) in &missing {
        let s = size.or_else(|| remote_size(url));
        match s {
            Some(s) => total += s,
            None => unknown += 1,
        }
        rows.push(json!({"file": rel, "url": url, "bytes": s}));
    }
    out["download_plan"] = json!({"files": rows, "total_mb": (total as f64 / 1e5).round() / 10.0, "unknown_sizes": unknown, "cached": plan.len() - missing.len()});
    eprintln!("asset-import: download plan: {} file(s), {:.1} MB ({} cached, {} of unknown size)", missing.len(), total as f64 / 1e6, plan.len() - missing.len(), unknown);
    if !missing.is_empty() && !yes {
        out["status"] = json!("planned: rerun with --yes to download");
        return Ok(false);
    }
    for (rel, url, dest, _, _) in &missing {
        eprintln!("asset-import: download {rel}");
        download(url, dest)?;
    }
    for (rel, _, dest, sha, _) in &plan {
        if let Some(s) = sha {
            let got = sha_file(dest)?;
            ensure!(&got == s, "ASSET_HASH_MISMATCH: {rel} is {got}, expected {s}");
        }
    }
    Ok(true)
}

fn gltf_refs(gltf_bytes: &[u8]) -> Result<Vec<String>> {
    let doc: Value = serde_json::from_slice(gltf_bytes).context("parse glTF")?;
    let mut v = Vec::new();
    for k in ["buffers", "images"] {
        for b in doc[k].as_array().into_iter().flatten() {
            if let Some(u) = b["uri"].as_str() {
                ensure!(!u.starts_with("data:"), "embedded data URIs unsupported");
                ensure!(!u.contains("..") && !u.starts_with('/') && !u.contains(':'), "unsafe URI {u}");
                v.push(u.to_owned());
            }
        }
    }
    Ok(v)
}

fn stage_local(input: &Path, alpha: &BTreeMap<String, String>) -> Result<Staged> {
    let entry = if input.is_dir() {
        let mut c: Vec<PathBuf> = std::fs::read_dir(input)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| matches!(p.extension().and_then(|e| e.to_str()), Some("gltf" | "glb")))
            .collect();
        ensure!(c.len() == 1, "{}: expected exactly one .gltf/.glb, found {}", input.display(), c.len());
        c.remove(0)
    } else {
        input.to_path_buf()
    };
    let base = entry.parent().unwrap().to_path_buf();
    let name = entry.file_name().unwrap().to_string_lossy().into_owned();
    let mut files = BTreeMap::new();
    let abs = |p: &Path| std::fs::canonicalize(p).unwrap_or(p.to_path_buf()).display().to_string();
    files.insert(name.clone(), (entry.clone(), abs(&entry)));
    if name.ends_with(".gltf") {
        for u in gltf_refs(&std::fs::read(&entry)?)? {
            let p = base.join(&u);
            ensure!(p.is_file(), "glTF references missing file {u}");
            files.insert(u, (p.clone(), abs(&p)));
        }
    }
    for m in alpha.values() {
        let p = base.join(m);
        ensure!(p.is_file(), "alpha mask {m} not found next to the glTF");
        files.insert(m.clone(), (p.clone(), abs(&p)));
    }
    Ok(Staged { entry: name, files, alpha: alpha.clone() })
}

fn stage_fetch_list(list: &Value, cache: &Path, yes: bool, out: &mut Value) -> Result<Option<Staged>> {
    let entry = list["entry"].as_str().context("fetch list: entry")?.to_owned();
    let mut plan: Plan = Vec::new();
    for (rel, f) in list["files"].as_object().context("fetch list: files")? {
        ensure!(!rel.contains("..") && !rel.starts_with('/'), "unsafe path {rel}");
        let (url, sha, size) = match f {
            Value::String(u) => (u.clone(), None, None),
            o => (o["url"].as_str().context("url")?.to_owned(), o["sha256"].as_str().map(str::to_owned), o["bytes"].as_u64()),
        };
        plan.push((rel.clone(), url.clone(), cached_path(cache, &url)?, sha, size));
    }
    ensure!(plan.iter().any(|p| p.0 == entry), "fetch list does not include its entry {entry}");
    if !plan_and_fetch(plan.clone(), yes, out)? {
        return Ok(None);
    }
    let alpha = list["alpha"].as_object().map(|m| m.iter().map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_owned())).collect()).unwrap_or_default();
    let files = plan.into_iter().map(|(rel, url, p, _, _)| (rel, (p, url))).collect();
    let s = Staged { entry, files, alpha };
    if s.entry.ends_with(".gltf") {
        for u in gltf_refs(&std::fs::read(&s.files[&s.entry].0)?)? {
            ensure!(s.files.contains_key(&u), "glTF references {u}, which the fetch list does not provide");
        }
    }
    Ok(Some(s))
}

/// Settings that fully determine processing (stored in the lockfile for `fetch --all`).
#[derive(Clone)]
struct Settings {
    role: String,
    variants: usize,
    lod0: Option<u64>,
    impostor: ImpostorSettings,
    /// The glTF's root nodes are parts of one object (declared by the importer), not variants.
    merge_roots: bool,
}
impl Settings {
    fn to_json(&self) -> Value {
        json!({"role": self.role, "variants": self.variants, "lod0": self.lod0, "merge_roots": self.merge_roots, "jpeg_recompress": {"above_kb": 512, "quality": 88}, "impostor": {"frames": self.impostor.frames, "frame_px": self.impostor.frame_px}, "atlas_px": 1024, "atlas_cell_px": 256})
    }
    fn from_json(v: &Value) -> Result<Settings> {
        Ok(Settings {
            role: v["role"].as_str().context("settings.role")?.to_owned(),
            variants: v["variants"].as_u64().unwrap_or(4) as usize,
            lod0: v["lod0"].as_u64(),
            merge_roots: v["merge_roots"].as_bool().unwrap_or(false),
            impostor: ImpostorSettings { frames: v["impostor"]["frames"].as_u64().unwrap_or(8) as u32, frame_px: v["impostor"]["frame_px"].as_u64().unwrap_or(128) as u32 },
        })
    }
}

fn encode_png(img: &Image) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let buf = image::RgbaImage::from_raw(img.width, img.height, img.rgba.clone()).context("image buffer")?;
    buf.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)?;
    Ok(out)
}

/// JPEG textures above 512 KB are re-encoded at quality 88 (deterministic); others pass through.
fn recompress(b: Vec<u8>) -> Result<Vec<u8>> {
    if b.len() <= 512 * 1024 || !b.starts_with(&[0xff, 0xd8]) {
        return Ok(b);
    }
    let img = image::load_from_memory(&b)?.to_rgb8();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 88).encode_image(&img)?;
    Ok(if out.len() < b.len() { out } else { b })
}

fn basename(u: &str) -> String {
    u.rsplit('/').next().unwrap_or(u).to_owned()
}

fn dims_of(b: &[u8]) -> Result<u32> {
    let (w, h) = image::ImageReader::new(std::io::Cursor::new(b)).with_guessed_format()?.into_dimensions()?;
    Ok(w.max(h))
}

struct Output {
    files: BTreeMap<String, Vec<u8>>,
    variants: Vec<LodVariant>,
    dims: [f32; 3],
    facts: asset_roles::ImportFacts,
    stats: Value,
    wind: Option<String>,
    extensions: Vec<String>,
}

/// Process staged input for `settings.role` into output files (relative to the asset dir).
fn process(id: &str, s: &Staged, st: &Settings) -> Result<Output> {
    let req = asset_roles::requirements(&st.role)?;
    let read = |rel: &str| -> Result<Vec<u8>> { std::fs::read(&s.files.get(rel).with_context(|| format!("input {rel} not staged"))?.0).with_context(|| format!("read {rel}")) };
    let entry_bytes = read(&s.entry)?;
    let (gltf_bytes, bin) = if s.entry.ends_with(".glb") {
        split_glb(&entry_bytes)?
    } else {
        let doc: Value = serde_json::from_slice(&entry_bytes)?;
        let uri = doc["buffers"][0]["uri"].as_str().context("buffer uri")?;
        (entry_bytes.clone(), read(uri)?)
    };
    let format = if s.entry.ends_with(".glb") { "glb" } else { "gltf" };
    let g = gltf_in::read(&gltf_bytes, &bin, st.merge_roots)?;
    drop(bin);
    let kind_tree = req.processing == "vegetation";
    let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut max_px = 0u32;
    let mut maps: Vec<String> = Vec::new();
    fn add_map(maps: &mut Vec<String>, m: &str) {
        if !maps.iter().any(|x| x == m) {
            maps.push(m.to_owned());
        }
    }
    // Materials: textures copied verbatim; cut-out base colours merged with their mask (PNG).
    let mut out_mats = Vec::new();
    let mut cutout = vec![false; g.materials.len()];
    let mut leaf_slot: Vec<Option<u16>> = vec![None; g.materials.len()];
    let mut leaf_mats: Vec<tree::FoliageMat> = Vec::new();
    let (mut cut_parts, mut cut_alpha) = (0, 0);
    for (mi, m) in g.materials.iter().enumerate() {
        let base_uri = m.base_color.clone().with_context(|| format!("material {} has no base colour texture", m.name))?;
        add_map(&mut maps, "base_color");
        let base = read(&base_uri)?;
        max_px = max_px.max(dims_of(&base)?);
        let mask = s.alpha.get(&base_uri);
        let is_cut = m.alpha_mode != "OPAQUE" || mask.is_some();
        cutout[mi] = is_cut;
        let base_out = if is_cut {
            cut_parts += 1;
            let img = model::image(&base)?;
            if mask.is_some() || img.rgba.chunks(4).any(|p| p[3] < 250) {
                cut_alpha += 1;
                add_map(&mut maps, "opacity");
            }
            let merged = match mask {
                Some(mk) => agf_assets::model_library::merge_alpha(&img, &model::image(&read(mk)?)?),
                None => img,
            };
            let stem = basename(&base_uri).rsplit_once('.').map_or(basename(&base_uri), |x| x.0.to_owned());
            let name = format!("textures/{stem}_rgba.png");
            if kind_tree {
                let normal = m.normal.as_ref().map(|u| read(u).and_then(|b| model::image(&b))).transpose()?;
                leaf_slot[mi] = Some(leaf_mats.len() as u16);
                leaf_mats.push(tree::FoliageMat { albedo: merged, normal });
            } else {
                files.insert(name.clone(), encode_png(&merged)?);
            }
            name
        } else {
            let name = format!("textures/{}", basename(&base_uri));
            files.insert(name.clone(), recompress(base)?);
            name
        };
        let mut copy = |u: &Option<String>, label: &str| -> Result<Option<String>> {
            let Some(u) = u else { return Ok(None) };
            if kind_tree && is_cut {
                return Ok(None);
            }
            add_map(&mut maps, label);
            let name = format!("textures/{}", basename(u));
            let b = read(u)?;
            max_px = max_px.max(dims_of(&b)?);
            files.insert(name.clone(), recompress(b)?);
            Ok(Some(name))
        };
        let normal = copy(&m.normal, "normal")?;
        let mr = copy(&m.metal_rough, "orm")?;
        out_mats.push(gltf_out::OutMaterial { name: m.name.clone(), base_color: base_out, normal, metal_rough: mr, cutout: is_cut, double_sided: m.double_sided || is_cut });
    }
    let budgets: Vec<u64> = match st.lod0 {
        Some(l0) => {
            let f = (l0 as f64 / req.lod_triangles[0] as f64).min(1.0);
            req.lod_triangles.iter().map(|x| (*x as f64 * f) as u64).collect()
        }
        None => req.lod_triangles.clone(),
    };
    let mut nodes = Vec::new();
    let mut variants = Vec::new();
    let mut dims = [0.0f32; 3];
    let mut lod_max = vec![0u64; budgets.len()];
    let mut height_max = 0.0f32;
    let mut stats = Vec::new();
    let atlas_mat = out_mats.len();
    let mut atlas = (
        Image { width: 1024, height: 1024, rgba: vec![0; 1024 * 1024 * 4] },
        Image { width: 1024, height: 1024, rgba: [128u8, 128, 255, 0].repeat(1024 * 1024) },
    );
    let mut next_cell = 0u32;
    let nv = g.variants.len().min(st.variants.max(1));
    for (vi, v) in g.variants.iter().take(nv).enumerate() {
        // Ground: base at y = 0; X/Z centred on the trunk base (lowest 0.3 m of opaque parts) for
        // trees, on the bounds otherwise.
        let mut lo = Vec3::splat(f32::INFINITY);
        let mut hi = Vec3::splat(f32::NEG_INFINITY);
        for p in &v.prims {
            for q in &p.pos {
                lo = lo.min(*q);
                hi = hi.max(*q);
            }
        }
        let mut centre = (lo + hi) * 0.5;
        if kind_tree {
            let (mut s2, mut n) = (Vec3::ZERO, 0.0);
            for p in v.prims.iter().filter(|p| !cutout[p.material]) {
                for q in p.pos.iter().filter(|q| q.y < lo.y + 0.3) {
                    s2 += *q;
                    n += 1.0;
                }
            }
            if n > 0.0 {
                centre = s2 / n;
            }
        }
        let shift = Vec3::new(-centre.x, -lo.y, -centre.z);
        let height = hi.y - lo.y;
        height_max = height_max.max(height);
        if vi == 0 {
            dims = (hi - lo).to_array();
        }
        let geo = |p: &gltf_in::Prim| Geo { pos: p.pos.iter().map(|q| *q + shift).collect(), nrm: p.nrm.clone(), uv: p.uv.clone(), uv1: Vec::new(), idx: p.idx.clone() };
        let vname = format!("v{vi}");
        let mut lods: Vec<Vec<(usize, Geo)>> = vec![Vec::new(); budgets.len()];
        let mut vstats = json!({"name": v.name, "height_m": height, "input_triangles": v.prims.iter().map(|p| p.idx.len() / 3).sum::<usize>()});
        if kind_tree {
            let mut leaf_tris: Vec<tree::FoliageTri> = Vec::new();
            let mut wood: BTreeMap<usize, Geo> = BTreeMap::new();
            for p in &v.prims {
                if let Some(slot) = leaf_slot[p.material] {
                    for t in p.idx.chunks(3) {
                        let pp = [0, 1, 2].map(|k| p.pos[t[k] as usize] + shift);
                        leaf_tris.push(tree::FoliageTri { p: pp, uv: [0, 1, 2].map(|k| p.uv[t[k] as usize]), mat: slot });
                    }
                } else {
                    let gq = geo(p);
                    let e = wood.entry(p.material).or_default();
                    let base = e.pos.len() as u32;
                    e.pos.extend(gq.pos);
                    e.nrm.extend(gq.nrm);
                    e.uv.extend(gq.uv);
                    e.idx.extend(gq.idx.iter().map(|i| i + base));
                }
            }
            let frame = tree::Frame::measure(&leaf_tris, height);
            let wood_total: usize = wood.values().map(Geo::tris).sum();
            let mut wood_lods = vec![0usize; budgets.len()];
            for (l, b) in budgets.iter().enumerate() {
                // Wood gets ~30% of a level's budget, and each level ~1/3 of the previous.
                let wb = ((*b as f32 * 0.3) as usize).min(wood_total / 3usize.pow(l as u32));
                for (mi, w) in &wood {
                    let share = ((w.tris() as f64 / wood_total.max(1) as f64) * wb as f64).max(12.0) as usize;
                    let mut r = reduce::simplify(w, share, false);
                    r.uv1 = r.pos.iter().map(|q| frame.bark_uv1(*q)).collect();
                    wood_lods[l] += r.tris();
                    lods[l].push((*mi, r));
                }
            }
            let targets: Vec<usize> = budgets.iter().zip(&wood_lods).map(|(b, w)| (*b as usize).saturating_sub(*w).max(200)).collect();
            // Prototype cells: 16 per atlas, shared by the variants (8 + 6 + 2 split over them).
            let per = [8u32, 6, 2].map(|c| (c / nv as u32).max(1));
            if !leaf_tris.is_empty() {
                let cards = tree::bake_cards(&leaf_tris, &leaf_mats, &frame, &targets, &per, &mut atlas.0, &mut atlas.1, 256, next_cell, 0x5eed ^ vi as u64);
                next_cell += per.iter().sum::<u32>();
                vstats["card_cell_m"] = json!(cards.cell_m);
                vstats["cards"] = json!(cards.clusters);
                for (l, c) in cards.lods.into_iter().enumerate() {
                    lods[l].push((atlas_mat, c));
                }
            }
            vstats["frame"] = json!({"crown_radius_m": frame.crown_radius, "crown_base_m": frame.crown_base});
        } else {
            // Each level's budget is shared by the primitives in proportion to their size.
            let vtotal: u64 = v.prims.iter().map(|p| (p.idx.len() / 3) as u64).sum::<u64>().max(1);
            for p in &v.prims {
                let gq = geo(p);
                let total = gq.tris().max(1) as u64;
                for (l, b) in budgets.iter().enumerate() {
                    let share = ((*b as f64) * total as f64 / vtotal as f64) as u64;
                    let target = (share.min(total >> (2 * l)) as usize).max(4);
                    let r = if cutout[p.material] { reduce::reduce_cutout(&gq, target, 0x5eed ^ (vi * 8 + l) as u64) } else { reduce::simplify_to(&gq, target, false, true) };
                    lods[l].push((p.material, r));
                }
            }
        }
        // Keep only levels that actually reduce (tiny inputs keep fewer levels).
        let mut levels = Vec::new();
        let mut last = u64::MAX;
        for prims in lods.into_iter() {
            let t: u64 = prims.iter().map(|(_, g)| g.tris() as u64).sum();
            if t == 0 || t >= last || (last != u64::MAX && t * 10 > last * 9) {
                continue;
            }
            last = t;
            let node = format!("{vname}_lod{}", levels.len());
            if let Some(m) = lod_max.get_mut(levels.len()) {
                *m = (*m).max(t);
            }
            levels.push(LodLevel { node: node.clone(), triangles: t });
            nodes.push(gltf_out::OutNode { name: node, prims });
        }
        vstats["lod_triangles"] = json!(levels.iter().map(|l| l.triangles).collect::<Vec<_>>());
        stats.push(vstats);
        variants.push(LodVariant { name: v.name.clone(), lods: levels, impostor: None });
    }
    lod_max.retain(|t| *t > 0);
    if kind_tree {
        out_mats.push(gltf_out::OutMaterial {
            name: "foliage_cards".into(),
            base_color: "textures/foliage_atlas.png".into(),
            normal: Some("textures/foliage_atlas_normal.png".into()),
            metal_rough: None,
            cutout: true,
            double_sided: true,
        });
        files.insert("textures/foliage_atlas.png".into(), encode_png(&atlas.0)?);
        files.insert("textures/foliage_atlas_normal.png".into(), encode_png(&atlas.1)?);
        max_px = max_px.max(1024);
    }
    let (doc, bin) = gltf_out::write(id, &out_mats, &nodes);
    // Keep only textures the written materials reference (unused variants' sets drop out).
    let used: Vec<String> = doc["images"].as_array().into_iter().flatten().filter_map(|i| i["uri"].as_str().map(str::to_owned)).collect();
    files.retain(|k, _| !k.starts_with("textures/") || used.contains(k));
    let gltf_name = format!("{id}.gltf");
    files.insert(gltf_name.clone(), serde_json::to_vec_pretty(&doc)?);
    files.insert(format!("{id}.bin"), bin);
    // Impostors through the engine's bake (P-8), from LOD0 exactly as the runtime loads it.
    let mut has_imp = false;
    if req.impostor {
        let gbytes = files[&gltf_name].clone();
        for (vi, v) in variants.iter_mut().enumerate() {
            let mut mesh = model::load_with(&gbytes, &LoadOptions { scene: None, root_node: Some(&v.lods[0].node), ..Default::default() }, |uri| files.get(uri).cloned().with_context(|| format!("missing {uri}")))?;
            for part in &mut mesh.parts {
                if part.material.cutoff >= 0.0 && part.material.double_sided {
                    part.material.foliage = true;
                }
            }
            let a = impostor::bake(&mesh, &st.impostor);
            let (an, nn) = (format!("impostor/v{vi}_albedo.png"), format!("impostor/v{vi}_normal_depth.png"));
            files.insert(an.clone(), encode_png(&a.albedo)?);
            files.insert(nn.clone(), encode_png(&a.normal_depth)?);
            v.impostor = Some(StoredImpostor { albedo: an, normal_depth: nn, frames: a.settings.frames, frame_px: a.settings.frame_px, bake_version: impostor::BAKE_VERSION, center: a.center, radius: a.radius });
            has_imp = true;
        }
    }
    let bytes = files.values().map(|b| b.len() as u64).sum();
    let facts = asset_roles::ImportFacts {
        format: format.into(),
        height_m: height_max,
        lod_triangles: lod_max,
        max_texture_px: max_px,
        maps,
        cutout_parts: cut_parts,
        cutout_with_alpha: cut_alpha,
        rigged: false,
        bytes,
        has_impostor: has_imp,
    };
    Ok(Output {
        files,
        variants,
        dims,
        facts,
        stats: json!(stats),
        wind: kind_tree.then(|| "uv1y-height-radial-fallback".to_owned()),
        extensions: g.extensions_used,
    })
}

fn split_glb(b: &[u8]) -> Result<(Vec<u8>, Vec<u8>)> {
    ensure!(b.len() >= 20 && &b[0..4] == b"glTF", "not a GLB");
    let mut o = 12;
    let (mut json, mut bin) = (None, Vec::new());
    while o + 8 <= b.len() {
        let len = u32::from_le_bytes(b[o..o + 4].try_into().unwrap()) as usize;
        let ty = &b[o + 4..o + 8];
        let data = b.get(o + 8..o + 8 + len).context("truncated GLB")?.to_vec();
        if ty == b"JSON" {
            json = Some(data);
        } else if ty == b"BIN\0" {
            bin = data;
        }
        o += 8 + len;
    }
    Ok((json.context("GLB without JSON")?, bin))
}

fn read_lock(project: &Path) -> Result<Value> {
    let p = project.join(LOCK_FILE);
    if p.is_file() {
        Ok(serde_json::from_slice(&std::fs::read(&p)?)?)
    } else {
        Ok(json!({"schema": LOCK_SCHEMA, "asset_dir": ".assets", "note": "Project-owned imported assets (ADR-023). Files live in asset_dir (gitignored); reproduce them with `agf assets fetch --all --project <dir>`.", "assets": {}}))
    }
}

fn install(project: &Path, lock: &Value, id: &str, out: &Output) -> Result<PathBuf> {
    let dir = match std::env::var("AGF_PROJECT_ASSETS") {
        Ok(v) if !v.is_empty() => PathBuf::from(v),
        _ => project.join(lock["asset_dir"].as_str().unwrap_or(".assets")),
    };
    let tmp = dir.join(format!(".tmp-{id}"));
    if tmp.exists() {
        std::fs::remove_dir_all(&tmp)?;
    }
    for (rel, b) in &out.files {
        let p = tmp.join(rel);
        std::fs::create_dir_all(p.parent().unwrap())?;
        std::fs::write(&p, b)?;
    }
    let dest = dir.join(id);
    if dest.exists() {
        std::fs::remove_dir_all(&dest)?;
    }
    std::fs::rename(&tmp, &dest)?;
    Ok(dest)
}

fn parse_impostor(s: &str) -> Result<ImpostorSettings> {
    let (f, p) = s.split_once('x').context("--impostor FRAMESxPX")?;
    Ok(ImpostorSettings { frames: f.parse()?, frame_px: p.parse()? })
}

fn check_license(project: &Path, license: &str) -> Result<()> {
    let (policy, from) = Policy::for_world(project, "")?;
    ensure!(
        policy.allow_licenses.is_empty() || policy.allow_licenses.iter().any(|l| l == license),
        "LICENSE_NOT_ALLOWED: licence `{license}` is not in the project allow-list [{}] ({from})",
        policy.allow_licenses.join(", ")
    );
    Ok(())
}

struct Args {
    cmd: String,
    one: BTreeMap<String, String>,
    many: BTreeMap<String, Vec<String>>,
    flags: Vec<String>,
}

fn parse_args() -> Result<Args> {
    let mut it = std::env::args().skip(1);
    let cmd = it.next().context("usage: asset-import import|fetch ...")?;
    let mut a = Args { cmd, one: BTreeMap::new(), many: BTreeMap::new(), flags: Vec::new() };
    let multi = ["alpha", "also-role", "tag"];
    while let Some(k) = it.next() {
        let key = k.strip_prefix("--").with_context(|| format!("unexpected argument {k}"))?.to_owned();
        if ["yes", "all", "json", "merge-roots"].contains(&key.as_str()) {
            a.flags.push(key);
            continue;
        }
        let v = it.next().with_context(|| format!("--{key} needs a value"))?;
        if multi.contains(&key.as_str()) {
            a.many.entry(key).or_default().push(v);
        } else {
            ensure!(a.one.insert(key.clone(), v).is_none(), "--{key} given twice");
        }
    }
    Ok(a)
}

#[allow(clippy::too_many_arguments)]
fn entry_from(id: &str, out: &Output, role: &str, also: &[String], tags: &[String], license: &str, source: &str, author: &str, settings: &Settings) -> ModelEntry {
    let files = out.files.iter().map(|(k, b)| (k.clone(), ModelFile { sha256: sha_hex(b), bytes: b.len() as u64 })).collect();
    ModelEntry {
        source: "project-import".into(),
        source_url: source.into(),
        license: license.into(),
        author: author.into(),
        name: id.into(),
        dimensions_m: out.dims.to_vec(),
        polycount: out.variants.first().map(|v| v.lods[0].triangles),
        resolution: String::new(),
        gltf: format!("{id}.gltf"),
        tags: tags.to_vec(),
        extensions_used: Vec::new(),
        alpha_mask: None,
        files,
        roles: std::iter::once(role.to_owned()).chain(also.iter().cloned()).collect(),
        variants: out.variants.clone(),
        wind: out.wind.clone(),
        weather_masks: None,
        weather_protect: Vec::new(),
        processed: Some(json!({"tool": TOOL, "settings": settings.to_json(), "source_extensions": out.extensions})),
    }
}

fn run() -> Result<Value> {
    let a = parse_args()?;
    let project = PathBuf::from(a.one.get("project").context("--project DIR is required")?);
    ensure!(project.is_dir(), "project {} is not a directory", project.display());
    let cache = cache_dir(a.one.get("cache"));
    let yes = a.flags.iter().any(|f| f == "yes");
    let mut report = json!({"schema_version": "agf-tool/0.1", "command": format!("assets.{}", a.cmd), "ok": true, "project": project, "cache": cache});
    match a.cmd.as_str() {
        "import" => {
            let id = a.one.get("id").context("--id is required")?.clone();
            ensure!(id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'), "--id must be [A-Za-z0-9_-]+");
            let role = a.one.get("role").context("--role is required (e.g. tree:pine)")?.clone();
            asset_roles::parse_role(&role)?;
            let license = a.one.get("license").or(a.one.get("licence")).context("--license is required: declare the licence you verified; it is never guessed")?.clone();
            let source = a.one.get("source").context("--source URL is required (where the asset and its licence are published)")?.clone();
            ensure!(!license.trim().is_empty() && !source.trim().is_empty(), "licence and source must be non-empty");
            check_license(&project, &license)?;
            let req = asset_roles::requirements(&role)?;
            ensure!(req.processing != "unsupported", "role kind of `{role}` is not processed by this importer version (requirements: {})", asset_roles::needs(&role, &[]));
            let also = a.many.get("also-role").cloned().unwrap_or_default();
            for r in &also {
                asset_roles::parse_role(r)?;
            }
            let alpha: BTreeMap<String, String> = a
                .many
                .get("alpha")
                .into_iter()
                .flatten()
                .map(|s| s.split_once('=').map(|(x, y)| (x.to_owned(), y.to_owned())).context("--alpha TEXTURE=MASK"))
                .collect::<Result<_>>()?;
            let staged = if let Some(i) = a.one.get("input") {
                stage_local(Path::new(i), &alpha)?
            } else if let Some(f) = a.one.get("fetch-list") {
                let mut list: Value = serde_json::from_slice(&std::fs::read(f)?)?;
                if !alpha.is_empty() {
                    list["alpha"] = json!(alpha);
                }
                match stage_fetch_list(&list, &cache, yes, &mut report)? {
                    Some(s) => s,
                    None => return Ok(report),
                }
            } else if let Some(u) = a.one.get("url") {
                ensure!(u.ends_with(".glb"), "--url takes a single self-contained .glb; multi-file assets need --fetch-list");
                let list = json!({"entry": basename(u), "files": {basename(u): u}});
                match stage_fetch_list(&list, &cache, yes, &mut report)? {
                    Some(s) => s,
                    None => return Ok(report),
                }
            } else {
                bail!("give --input PATH, --fetch-list FILE or --url URL.glb");
            };
            let settings = Settings {
                role: role.clone(),
                variants: a.one.get("variants").map(|v| v.parse()).transpose()?.unwrap_or(4),
                lod0: a.one.get("lod0").map(|v| v.parse()).transpose()?,
                merge_roots: a.flags.iter().any(|f| f == "merge-roots"),
                impostor: a.one.get("impostor").map(|s| parse_impostor(s)).transpose()?.unwrap_or(ImpostorSettings { frames: 8, frame_px: 128 }),
            };
            let t = std::time::Instant::now();
            let out = process(&id, &staged, &settings)?;
            let (policy, _) = Policy::for_world(&project, "")?;
            let violations = asset_roles::validate(&role, &out.facts)?;
            report["facts"] = serde_json::to_value(&out.facts)?;
            report["variants"] = out.stats.clone();
            report["process_s"] = json!((t.elapsed().as_secs_f64() * 10.0).round() / 10.0);
            if !violations.is_empty() {
                report["violations"] = json!(violations);
                bail!("ROLE_REQUIREMENTS_NOT_MET for {role}: {} (report: {})", violations.join("; "), report);
            }
            let tags = a.many.get("tag").cloned().unwrap_or_default();
            let author = a.one.get("author").cloned().unwrap_or_default();
            let mut lock = read_lock(&project)?;
            let dest = install(&project, &lock, &id, &out)?;
            let mut inputs = BTreeMap::new();
            for (rel, (p, from)) in &staged.files {
                inputs.insert(rel.clone(), InputFile { from: from.clone(), sha256: sha_file(p)?, bytes: std::fs::metadata(p)?.len() });
            }
            let asset = LockedAsset {
                role: role.clone(),
                also_roles: also.clone(),
                license: license.clone(),
                source: source.clone(),
                author: author.clone(),
                imported: now_utc(),
                input: ImportInput { entry: staged.entry.clone(), files: inputs, alpha: staged.alpha.clone() },
                processing: json!({"tool": TOOL, "settings": settings.to_json(), "stats": out.stats}),
                validation: json!({"role": role, "requirements": asset_roles::needs(&role, &policy.allow_licenses), "violations": [], "facts": out.facts}),
                library: entry_from(&id, &out, &role, &also, &tags, &license, &source, &author, &settings),
                generated_from: a.one.get("generated-from").map(|f| std::fs::read(f).map_err(anyhow::Error::from).and_then(|b| Ok(serde_json::from_slice::<Value>(&b)?))).transpose()?,
            };
            lock["assets"][&id] = serde_json::to_value(&asset)?;
            std::fs::write(project.join(LOCK_FILE), serde_json::to_string_pretty(&lock)? + "\n")?;
            report["installed"] = json!(dest);
            report["bytes"] = json!(out.facts.bytes);
            report["status"] = json!("imported");
        }
        "fetch" => {
            ensure!(a.flags.iter().any(|f| f == "all"), "fetch reproduces a lockfile: use `fetch --all --project DIR` (new assets: `import`)");
            let lock = read_lock(&project)?;
            let assets: BTreeMap<String, LockedAsset> = serde_json::from_value(lock["assets"].clone())?;
            let mut rows = Vec::new();
            for (id, asset) in &assets {
                let mut plan: Plan = Vec::new();
                let mut files = BTreeMap::new();
                for (rel, f) in &asset.input.files {
                    let remote = f.from.starts_with("https://");
                    let p = if remote { cached_path(&cache, &f.from)? } else { PathBuf::from(&f.from) };
                    if remote {
                        plan.push((rel.clone(), f.from.clone(), p.clone(), Some(f.sha256.clone()), Some(f.bytes)));
                    } else {
                        ensure!(p.is_file() && sha_file(&p)? == f.sha256, "{id}: local input {} missing or changed", f.from);
                    }
                    files.insert(rel.clone(), (p, f.from.clone()));
                }
                let mut sub = json!({});
                if !plan_and_fetch(plan, yes, &mut sub)? {
                    rows.push(json!({"id": id, "status": "planned", "plan": sub["download_plan"]}));
                    continue;
                }
                let staged = Staged { entry: asset.input.entry.clone(), files, alpha: asset.input.alpha.clone() };
                let settings = Settings::from_json(&asset.processing["settings"])?;
                let out = process(id, &staged, &settings)?;
                for (rel, f) in &asset.library.files {
                    let got = out.files.get(rel).map(|b| sha_hex(b));
                    ensure!(got.as_deref() == Some(f.sha256.as_str()), "NOT_REPRODUCIBLE: {id}/{rel} processed to {got:?}, lockfile has {}", f.sha256);
                }
                install(&project, &lock, id, &out)?;
                rows.push(json!({"id": id, "status": "installed", "bytes": out.facts.bytes}));
            }
            report["assets"] = json!(rows);
            report["status"] = json!("done");
        }
        other => bail!("unknown command `{other}` (import, fetch)"),
    }
    Ok(report)
}

fn now_utc() -> String {
    Command::new("date").args(["-u", "+%Y-%m-%dT%H:%M:%SZ"]).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned()).unwrap_or_default()
}

fn main() {
    match run() {
        Ok(r) => println!("{}", serde_json::to_string_pretty(&r).unwrap()),
        Err(e) => {
            println!("{}", json!({"schema_version": "agf-tool/0.1", "ok": false, "errors": [{"message": format!("{e:#}")}]}));
            std::process::exit(1);
        }
    }
}
