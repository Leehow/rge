//! Deterministic CPU terrain generation (moved to `agf-wb-terrain` / `agf-wb-ground`,
//! WBC slice 2; re-exported here so `terrain_gen::` paths stay unchanged) plus the transitional
//! disk/memory `.hf` cache wrapper kept until WBC slice 6 wires the per-stage cache.
use agf_wb_terrain::{FarRingHeightmap, TerrainDesc};
use anyhow::{Context, Result, ensure};
use std::{
    collections::HashMap,
    fs,
    io::Write,
    path::Path,
    sync::{Arc, Mutex, OnceLock},
};

// Moved to `agf-geom` (WBC slice 1); re-exported so `terrain_gen::` paths stay.
#[deprecated(note = "moved to agf_geom::Heightfield; removed at WBC s6 or showcase S03, whichever comes first")]
pub type Heightfield = agf_geom::Heightfield;

#[deprecated(note = "moved to agf_wb_ground::CragDesc; removed at WBC s6 or showcase S03, whichever comes first")]
pub type CragDesc = agf_wb_ground::CragDesc;

#[deprecated(note = "moved to agf_wb_ground::SaddleDesc; removed at WBC s6 or showcase S03, whichever comes first")]
pub type SaddleDesc = agf_wb_ground::SaddleDesc;

#[deprecated(note = "moved to agf_wb_terrain::GENERATOR_VERSION; removed at WBC s6 or showcase S03, whichever comes first")]
pub const GENERATOR_VERSION: u32 = agf_wb_terrain::GENERATOR_VERSION;

pub use agf_wb_terrain::{
    FarRingDem, crag_lift, default_stitch_m, generate_far_ring, generate_far_ring_with_dem,
    generate_far_ring_with_threads, generate_heightfield, seam_error, stitch_near_to_ring,
    terrain_key,
};

/// Load an external 16-bit/8-bit greyscale PNG DEM resolved against `base_dir` into a pure-CPU
/// [`FarRingDem`] raster for [`agf_wb_terrain::generate_far_ring_with_dem`].
pub fn load_far_ring_dem(hm: &FarRingHeightmap, base_dir: Option<&Path>) -> Result<FarRingDem> {
    let path = match base_dir {
        Some(b) => b.join(&hm.path),
        None => Path::new(&hm.path).to_path_buf(),
    };
    let img = image::open(&path)
        .with_context(|| format!("load terrain.far_ring.heightmap {}", path.display()))?
        .into_luma16();
    let (iw, ih) = img.dimensions();
    ensure!(iw >= 2 && ih >= 2, "terrain.far_ring.heightmap must be at least 2x2 (got {iw}x{ih})");
    Ok(FarRingDem { width: iw, height: ih, samples: img.into_raw() })
}

/// Far-ring heightfield with optional external DEM / eroded heightmap loading resolved against `base_dir`.
///
/// When `far_ring.heightmap` is `None`, delegates directly to [`generate_far_ring`] (bit-identical).
pub fn generate_far_ring_with_base(
    desc: &TerrainDesc,
    near: &agf_geom::Heightfield,
    base_dir: Option<&Path>,
) -> Result<Option<agf_geom::Heightfield>> {
    let Some(ring) = desc.far_ring.as_ref() else {
        return Ok(None);
    };
    let Some(hm) = ring.heightmap.as_ref() else {
        return Ok(generate_far_ring(desc, near));
    };
    let dem = load_far_ring_dem(hm, base_dir)?;
    Ok(generate_far_ring_with_dem(desc, near, Some(&dem)))
}

const MAGIC: &[u8; 4] = b"AGFH";
const HEADER: usize = 16;

fn read_cache(path: &Path, desc: &TerrainDesc) -> Option<agf_geom::Heightfield> {
    let b = fs::read(path).ok()?;
    let n = desc.resolution as usize;
    if b.len() != HEADER + n * n * 4 || &b[..4] != MAGIC {
        return None;
    }
    let ver = u32::from_le_bytes(b[4..8].try_into().ok()?);
    let res = u32::from_le_bytes(b[8..12].try_into().ok()?);
    let size = f32::from_le_bytes(b[12..16].try_into().ok()?);
    if ver != agf_wb_terrain::GENERATOR_VERSION || res != desc.resolution || size != desc.size_m as f32 {
        return None;
    }
    let heights = b[HEADER..].as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect();
    Some(agf_geom::Heightfield { resolution: res, size_m: size, heights })
}

struct MemEntry {
    path: std::path::PathBuf,
    len: u64,
    modified: Option<std::time::SystemTime>,
    hf: Arc<agf_geom::Heightfield>,
}

fn mem_cache() -> &'static Mutex<HashMap<String, MemEntry>> {
    static C: OnceLock<Mutex<HashMap<String, MemEntry>>> = OnceLock::new();
    C.get_or_init(Default::default)
}

/// Generate or load a heightfield from the process memory cache or `<cache_dir>/<terrain-hash>.hf`,
/// returning `(heightfield, cache_hit)`. Validates the backing cache file's metadata so a deleted
/// or truncated `.hf` file is always regenerated and rewritten atomically.
pub fn cached_heightfield_with_status(
    desc: &TerrainDesc,
    cache_dir: impl AsRef<Path>,
) -> Result<(agf_geom::Heightfield, bool)> {
    let key = agf_wb_terrain::terrain_key(desc);
    let dir = cache_dir.as_ref();
    let path = dir.join(format!("{key}.hf"));
    let expected_len = (HEADER + (desc.resolution as usize).pow(2) * 4) as u64;
    if let Ok(meta) = fs::metadata(&path)
        && meta.len() == expected_len
        && let Some(hit) = mem_cache().lock().unwrap().get(&key)
        && hit.path == path
        && hit.len == meta.len()
        && hit.modified == meta.modified().ok()
    {
        return Ok(((*hit.hf).clone(), true));
    }
    if let Some(h) = read_cache(&path, desc) {
        let modified = fs::metadata(&path).ok().and_then(|m| m.modified().ok());
        let mut cache = mem_cache().lock().unwrap();
        if cache.len() >= 8 {
            cache.clear();
        }
        cache.insert(
            key,
            MemEntry {
                path,
                len: expected_len,
                modified,
                hf: Arc::new(h.clone()),
            },
        );
        return Ok((h, true));
    }
    let h = agf_wb_terrain::generate_heightfield(desc);
    fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    let mut buf = Vec::with_capacity(HEADER + h.heights.len() * 4);
    buf.extend_from_slice(MAGIC);
    buf.extend_from_slice(&agf_wb_terrain::GENERATOR_VERSION.to_le_bytes());
    buf.extend_from_slice(&h.resolution.to_le_bytes());
    buf.extend_from_slice(&h.size_m.to_le_bytes());
    for v in &h.heights {
        buf.extend_from_slice(&v.to_le_bytes());
    }
    ensure!(buf.len() == HEADER + (h.resolution as usize).pow(2) * 4, "cache size mismatch");
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(&buf)?;
    if let Err(err) = tmp.persist(&path) {
        // Content-addressed cache: on Windows, parallel writers/readers of the same key can race
        // on MoveFileExW(REPLACE_EXISTING) and get ERROR_ACCESS_DENIED. Accept the winner if the
        // destination holds a valid cache entry for this exact TerrainDesc.
        let mut settled = read_cache(&path, desc).is_some();
        for _ in 0..8 {
            if settled {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
            settled = read_cache(&path, desc).is_some();
        }
        if !settled {
            return Err(err).with_context(|| format!("write {}", path.display()));
        }
    }
    let modified = fs::metadata(&path).ok().and_then(|m| m.modified().ok());
    let mut cache = mem_cache().lock().unwrap();
    if cache.len() >= 8 {
        cache.clear();
    }
    cache.insert(
        key,
        MemEntry {
            path,
            len: expected_len,
            modified,
            hf: Arc::new(h.clone()),
        },
    );
    Ok((h, false))
}

/// Generate or load a heightfield from `<cache_dir>/<terrain-hash>.hf`. A missing, truncated or
/// mismatching cache file is regenerated and rewritten atomically.
pub fn cached_heightfield(desc: &TerrainDesc, cache_dir: impl AsRef<Path>) -> Result<agf_geom::Heightfield> {
    cached_heightfield_with_status(desc, cache_dir).map(|(h, _)| h)
}

#[cfg(test)]
mod tests {
    use super::*;
    use agf_wb_terrain::{Erosion, FarRing, NoiseKind, NoiseLayer};

    fn desc(seed: u64, droplets: u32) -> TerrainDesc {
        TerrainDesc {
            size_m: 256.,
            resolution: 129,
            seed,
            base_height_m: 100.,
            noise: vec![
                NoiseLayer { kind: NoiseKind::Fbm, frequency_per_km: 6., amplitude_m: 20., octaves: 5, lacunarity: 2., gain: 0.5, warp_km: 0., power: 1. },
                NoiseLayer { kind: NoiseKind::Ridged, frequency_per_km: 10., amplitude_m: 25., octaves: 4, lacunarity: 2., gain: 0.5, warp_km: 0., power: 1. },
            ],
            erosion: Erosion { droplets, ..Erosion::default() },
            water_level_m: 0.,
            river: None,
            far_ring: None,
        }
    }

    fn ring_desc(ring_size: f64) -> TerrainDesc {
        let mut d = desc(9, 3000);
        d.far_ring = Some(FarRing {
            size_m: ring_size,
            resolution: 129,
            blend_m: 600.,
            stitch_m: None,
            mountains: vec![NoiseLayer {
                kind: NoiseKind::Ridged,
                frequency_per_km: 0.8,
                amplitude_m: 900.,
                octaves: 5,
                lacunarity: 2.,
                gain: 0.5,
                warp_km: 0.,
                power: 1.,
            }],
            mountain_rise_m: Some([400., 1500.]),
            massif_frequency_per_km: None,
            massif_floor: None,
            erosion: None,
            heightmap: None,
        });
        d
    }

    #[test]
    fn cache_round_trip_is_bit_identical() {
        let dir = tempfile::tempdir().unwrap();
        let d = desc(11, 2000);
        let first = cached_heightfield(&d, dir.path()).unwrap();
        let path = dir.path().join(format!("{}.hf", agf_wb_terrain::terrain_key(&d)));
        assert!(path.is_file());
        let second = cached_heightfield(&d, dir.path()).unwrap();
        assert_eq!(first, second);
        assert_eq!(first, agf_wb_terrain::generate_heightfield(&d));
        // Truncated cache is regenerated, not trusted.
        let bytes = fs::read(&path).unwrap();
        fs::write(&path, &bytes[..bytes.len() - 8]).unwrap();
        assert_eq!(cached_heightfield(&d, dir.path()).unwrap(), first);
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert_ne!(agf_wb_terrain::terrain_key(&d), agf_wb_terrain::terrain_key(&desc(12, 2000)));
    }

    #[test]
    fn concurrent_cache_writes_succeed_without_race() {
        let dir = tempfile::tempdir().unwrap();
        let d = desc(19, 1000);
        let expected = agf_wb_terrain::generate_heightfield(&d);
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(8));
        std::thread::scope(|s| {
            let handles: Vec<_> = (0..8)
                .map(|_| {
                    let b = barrier.clone();
                    let d = d.clone();
                    let p = dir.path().to_path_buf();
                    s.spawn(move || {
                        b.wait();
                        cached_heightfield(&d, &p)
                    })
                })
                .collect();
            for h in handles {
                assert_eq!(h.join().unwrap().unwrap(), expected);
            }
        });
    }

    #[test]
    fn far_ring_heightmap_loads_deterministically_and_stitches_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        let mut img = image::ImageBuffer::<image::Luma<u16>, Vec<u16>>::new(65, 65);
        for (x, z, p) in img.enumerate_pixels_mut() {
            let fx = x as f32 / 64.0;
            let fz = z as f32 / 64.0;
            let v = ((fx * std::f32::consts::PI).sin() * (fz * std::f32::consts::PI).sin()).clamp(0.0, 1.0);
            *p = image::Luma([(v * 65535.0).round() as u16]);
        }
        let png = dir.path().join("dem_test.png");
        img.save(&png).unwrap();

        let mut d = ring_desc(4096.);
        let near_base = generate_heightfield(&d);
        // Feature-off path (`heightmap: None`) matches `generate_far_ring` bit-for-bit.
        let off = generate_far_ring_with_base(&d, &near_base, Some(dir.path())).unwrap().unwrap();
        assert_eq!(off.content_hash(), generate_far_ring(&d, &near_base).unwrap().content_hash());

        let ring = d.far_ring.as_mut().unwrap();
        ring.mountains.clear();
        ring.heightmap = Some(FarRingHeightmap {
            path: "dem_test.png".into(),
            height_range_m: [0.0, 1800.0],
            radial_rise_m: Some([400.0, 1500.0]),
            blend_base_noise: false,
        });
        let mut near = near_base.clone();
        let hm_ring = generate_far_ring_with_base(&d, &near, Some(dir.path())).unwrap().unwrap();
        stitch_near_to_ring(&mut near, &hm_ring, default_stitch_m(d.far_ring.as_ref().unwrap()) as f32);
        let err = seam_error(&near, &hm_ring, 0.5);
        assert!(err < 0.01, "DEM heightmap far-ring seam error {err} m");
        let hm_ring2 = generate_far_ring_with_base(&d, &near_base, Some(dir.path())).unwrap().unwrap();
        assert_eq!(hm_ring.content_hash(), hm_ring2.content_hash());
        let max_h = hm_ring.heights.iter().copied().fold(f32::MIN, f32::max);
        assert!(max_h > 1000.0, "expected DEM relief > 1000 m, got {max_h}");
    }
}
