//! World-file surface data (`weathering`, `decals`) → renderer [`Surface`] (docs/08 §8.3e).
//!
//! Decals are placed by `agf_assets::surface::place_decals` on the same anchors scatter uses
//! (building walls / doors / eaves from the patch's anchors, road edges, terrain), so a world file
//! drives them without engine code; the atlas is decoded once per atlas file and shared.
use agf_assets::{
    surface::{self as asurf, DecalBlendDesc, DecalWorld, PlacedDecal, Receiver},
    world::WorldDesc,
};
use agf_render::{
    Decal, DecalAtlas, DecalBlend, DecalLayer, DecalSet, Grime, Moss, Parallax, RECEIVE_MODELS,
    RECEIVE_TERRAIN, Surface, Weathering, Wetness,
};
use agf_wb_scatter::{ScatterWorld, Scatterer};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::Instant,
};

fn bits(r: &Option<Vec<Receiver>>, default: u32) -> u32 {
    r.as_deref().map_or(default, asurf::receiver_bits)
}

fn rgb(v: Option<[f64; 3]>, default: [f32; 3]) -> [f32; 3] {
    v.map_or(default, |c| c.map(|x| x as f32))
}

/// `weathering` → [`Weathering`]; absent parts keep the (off) defaults.
pub fn weathering(desc: Option<&asurf::WeatheringDesc>) -> Weathering {
    let mut w = Weathering::default();
    let Some(d) = desc else {
        return w;
    };
    if let Some(g) = &d.grime {
        let def = Grime::default();
        w.grime = Grime {
            strength: g.strength as f32,
            height_m: g.height_m.map_or(def.height_m, |v| v as f32),
            color: rgb(g.color, def.color),
            desaturate: g.desaturate.map_or(def.desaturate, |v| v as f32),
            cavity: g.cavity.map_or(def.cavity, |v| v as f32),
            occlusion: g.occlusion.map_or(def.occlusion, |v| v as f32),
            noise_scale_m: g.noise_scale_m.map_or(def.noise_scale_m, |v| v as f32),
            noise: g.noise.map_or(def.noise, |v| v as f32),
            receivers: bits(&g.receivers, def.receivers),
        };
    }
    if let Some(m) = &d.moss {
        let def = Moss::default();
        let min_up = m
            .max_slope_deg
            .map_or(def.min_up, |deg| (deg as f32).to_radians().cos());
        let max_slope_deg = m
            .max_slope_deg
            .map_or(def.min_up.acos().to_degrees(), |deg| deg as f32);
        let full_up = match m.slope_blend_deg {
            Some(blend) if blend > 0.0 => {
                (max_slope_deg - blend as f32).clamp(0.0, 89.5).to_radians().cos()
            }
            _ => def.full_up,
        };
        w.moss = Moss {
            strength: m.strength as f32,
            min_up,
            color: rgb(m.color, def.color),
            roughness: m.roughness.map_or(def.roughness, |v| v as f32),
            noise_scale_m: m.noise_scale_m.map_or(def.noise_scale_m, |v| v as f32),
            coverage: m.coverage.map_or(def.coverage, |v| v as f32),
            full_up,
            slope_noise_deg: m.slope_noise_deg.map_or(def.slope_noise_deg, |v| v as f32),
            edge_softness: m.edge_softness.map_or(def.edge_softness, |v| v as f32),
            receivers: bits(&m.receivers, def.receivers),
        };
    }
    if let Some(gr) = &d.growth {
        w.growth = agf_render::Growth {
            north: gr.north.unwrap_or(0.0) as f32,
            streaks: gr.streaks.unwrap_or(0.0) as f32,
            streak_scale_m: gr.streak_scale_m.unwrap_or(2.5) as f32,
            variation: gr.variation.unwrap_or(0.0) as f32,
            variation_scale_m: gr.variation_scale_m.unwrap_or(9.0) as f32,
        };
    }
    if let Some(x) = &d.wetness {
        let def = Wetness::default();
        w.wetness = Wetness {
            amount: x.amount as f32,
            puddle_coverage: x.puddle_coverage.map_or(def.puddle_coverage, |v| v as f32),
            puddle_scale_m: x.puddle_scale_m.map_or(def.puddle_scale_m, |v| v as f32),
            puddle_max_slope_deg: x
                .puddle_max_slope_deg
                .map_or(def.puddle_max_slope_deg, |v| v as f32),
            receivers: bits(&x.receivers, def.receivers),
            puddle_receivers: bits(&x.puddle_receivers, def.puddle_receivers),
        };
    }
    if let Some(p) = &d.parallax {
        let def = Parallax::default();
        w.parallax = Parallax {
            scale_m: p.scale_m as f32,
            fade_m: p.fade_m.map_or(def.fade_m, |[a, b]| [a as f32, b as f32]),
            steps: p.steps.unwrap_or(def.steps),
        };
    }
    w
}

fn to_render(p: &PlacedDecal) -> Decal {
    Decal {
        center: p.center,
        axes: p.axes,
        half_size: p.half_size,
        layer: p.layer,
        tint: p.tint,
        opacity: p.opacity,
        blend: match p.blend {
            DecalBlendDesc::Alpha => DecalBlend::Alpha,
            DecalBlendDesc::Multiply => DecalBlend::Multiply,
        },
        angle_fade_deg: p.angle_fade_deg,
        distance_fade_m: p.distance_fade_m,
        roughness_weight: p.roughness_weight,
        normal_weight: p.normal_weight,
        wetness: p.wetness,
        edge_fade: p.edge_fade,
        receivers: p.receivers & (RECEIVE_MODELS | RECEIVE_TERRAIN),
        road_only: p.road_only,
    }
}

/// Decoded atlas per atlas file (layer ids + GPU-ready layers), shared across worlds.
fn atlas_for(path: &Path, pack_pbr: Option<&Path>) -> Result<(Vec<String>, Arc<DecalAtlas>)> {
    type AtlasKey = (PathBuf, Option<PathBuf>);
    static CACHE: OnceLock<Mutex<HashMap<AtlasKey, (Vec<String>, Arc<DecalAtlas>)>>> =
        OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    let key = (path.to_path_buf(), pack_pbr.map(Path::to_path_buf));
    if let Some(hit) = cache.lock().unwrap().get(&key) {
        return Ok(hit.clone());
    }
    let desc = asurf::load_atlas_desc(path)?;
    let images = asurf::build_atlas_with_pack(&desc, pack_pbr)
        .with_context(|| format!("decal atlas {}", path.display()))?;
    let atlas = Arc::new(DecalAtlas {
        layers: images
            .albedo
            .iter()
            .zip(&images.aux)
            .map(|(a, x)| DecalLayer {
                albedo: Arc::clone(a),
                aux: Arc::clone(x),
            })
            .collect(),
    });
    let entry = (images.ids, atlas);
    cache
        .lock()
        .unwrap()
        .insert(key, entry.clone());
    Ok(entry)
}

/// Build the renderer surface for a world. Returns the surface and stats for `gate.json`.
pub fn build_surface(
    desc: &WorldDesc,
    sw: ScatterWorld<'_>,
    ground: &dyn Fn(f32, f32) -> f32,
    world_seed: u64,
    base_dir: &Path,
    project: Option<&agf_assets::project_assets::ProjectAssets>,
) -> Result<(Surface, Value)> {
    let weathering = weathering(desc.weathering.as_ref());
    let Some(dd) = &desc.decals else {
        return Ok((
            Surface {
                weathering,
                decals: None,
            },
            json!({"weathering": weathering.is_active(), "decals": 0}),
        ));
    };
    let start = Instant::now();
    let default_root;
    let asset_root = match project {
        Some(p) => &p.library.dir,
        None => {
            default_root = agf_assets::project_assets::default_asset_root(base_dir);
            &default_root
        }
    };
    let (path, pack_pbr) = asurf::resolve_atlas_path(base_dir, dd.atlas.as_deref(), asset_root);
    // Decal images are pack content (ADR-024), not engine content: without an installed atlas
    // (or with its sets missing from the library) the world renders without decals and says so.
    let (ids, atlas) = match path.is_file().then(|| atlas_for(&path, pack_pbr.as_deref())) {
        Some(Ok(a)) => a,
        missing => {
            let reason = match missing {
                Some(Err(e)) => format!("{e:#}"),
                _ => format!("atlas {} not installed (decal pack)", path.display()),
            };
            return Ok((
                Surface { weathering, decals: None },
                json!({"weathering": weathering.is_active(), "decals": 0, "decals_status": "not_run", "decals_reason": reason}),
            ));
        }
    };
    let atlas_ms = start.elapsed().as_secs_f64() * 1000.0;
    let anchor_buildings: Vec<Value> = sw
        .buildings
        .iter()
        .map(|b| json!({"id": b.id, "center": b.center, "yaw": b.yaw, "half": b.half}))
        .collect();
    let bounds = sw.bounds;
    let water_level = sw.water_level;
    let anchors = Scatterer::new(sw);
    let world = DecalWorld {
        height: ground,
        bounds,
        water_level,
        anchors: &anchors,
    };
    let (placed, rule_stats) = asurf::place_decals(dd, &ids, &world, world_seed)?;
    let decals: Vec<Decal> = placed.iter().map(to_render).collect();
    // First decal of each rule (centre, projection axis) so placement can be checked by eye.
    let mut at = 0;
    let samples: serde_json::Map<String, Value> =
        dd.rules
            .iter()
            .filter_map(|r| {
                let n = rule_stats.get(&r.id).map_or(0, |s| s.placed);
                let first = placed.get(at).filter(|_| n > 0).map(
                    |p| json!({"center": p.center, "axis": p.axes[2], "half_size": p.half_size}),
                );
                at += n;
                first.map(|f| (r.id.clone(), f))
            })
            .collect();
    let stats = json!({
        "weathering": weathering.is_active(),
        "decals": decals.len(),
        "decals_status": "ok",
        "atlas": path.strip_prefix(agf_assets::tools_root()).unwrap_or(&path).display().to_string(),
        "atlas_layers": ids,
        "rules": rule_stats,
        "first_per_rule": samples,
        "anchor_buildings": anchor_buildings,
        "build_ms": ((start.elapsed().as_secs_f64() * 1000.0) * 10.0).round() / 10.0,
        "atlas_ms": (atlas_ms * 10.0).round() / 10.0,
    });
    Ok((
        Surface {
            weathering,
            decals: Some(Arc::new(DecalSet { atlas, decals })),
        },
        stats,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use agf_assets::world::WorldDesc;

    #[test]
    fn missing_project_decal_pack_skips_decals_without_legacy_fallback() -> Result<()> {
        // When AGF_DECAL_ATLAS is unset and the project asset root has no installed
        // packs/d1-surface-decals, build_surface returns decals=None and points the diagnostic at
        // the project pack path rather than legacy assets/decals/atlas.json.
        if std::env::var_os("AGF_DECAL_ATLAS").is_some() {
            return Ok(());
        }
        let tmp = tempfile::tempdir()?;
        let desc: WorldDesc = serde_json::from_value(json!({
            "schema": "agf-world/0.1",
            "id": "decal-missing-pack-test",
            "terrain": {
                "size_m": 64,
                "resolution": 9,
                "seed": 1,
                "base_height_m": 4,
                "noise": [],
                "water_level_m": 0
            },
            "decals": {
                "rules": [],
                "items": []
            }
        }))?;
        let ground = |_: f32, _: f32| 4.0;
        let sw = ScatterWorld {
            height: &ground,
            bounds: [-32.0, -32.0, 32.0, 32.0],
            water_level: Some(0.0),
            layers: &[],
            buildings: &[],
            roads: &[],
            obstacles: &[],
        };
        let (surface, stats) = build_surface(&desc, sw, &ground, 1, tmp.path(), None)?;
        assert!(surface.decals.is_none());
        assert_eq!(stats["decals"], 0);
        assert_eq!(stats["decals_status"], "not_run");
        let reason = stats["decals_reason"].as_str().unwrap_or("");
        assert!(
            reason.contains("d1-surface-decals") && reason.contains("not installed"),
            "unexpected decals_reason: {reason}"
        );
        assert!(
            !reason.contains("assets/decals/atlas.json"),
            "must not fall back to legacy assets/decals/atlas.json: {reason}"
        );
        Ok(())
    }
}
