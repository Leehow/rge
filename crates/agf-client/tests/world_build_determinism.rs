//! A world built twice, in two separate processes, is the same scene (docs/09 §10.3): shapes in
//! the same order with the same meshes, textures, transforms and tints, the same outdoor scene,
//! scatter instances, building LODs and lights (`agf_client::world_digest`). Guards against
//! per-process state leaking into the build, such as ordering by allocation address (the
//! scatter tail was sorted by `Arc` pointer until 2026-11-25) or `HashMap` iteration order.
//!
//! Worlds: snow-monastery and rivervale (`AGF_DETERMINISM_WORLDS`, comma-separated, overrides).
//! Each child build runs with the checkout's world-cache as found; the digest covers the result.
use agf_client::world_digest::{world_digest, world_digest_split};
use std::{
    fs::{self, File},
    io::{BufWriter, Write},
    path::Path,
    process::Command,
    sync::Arc,
};

const CHILD: &str = "AGF_WORLD_DETERMINISM_CHILD";
const ATMO_DIGEST_DIR: &str = "AGF_ATMOS3_DIGEST_DIR";
const ATMO_DIGEST_FILE: &str = "AGF_ATMOS3_DIGEST_FILE";
const MINIMAL: &str = "examples/worlds/minimal.world.json";

fn child_command(world: &str) -> Command {
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    cmd.args(["--exact", "determinism_child", "--nocapture", "--test-threads", "1"])
        .env(CHILD, world)
        .env_remove(ATMO_DIGEST_FILE);
    cmd
}

fn child(world: &str, dump: &std::path::Path) -> serde_json::Value {
    let out = child_command(world)
        .env("AGF_DIGEST_DUMP", dump)
        .output()
        .expect("spawn child test");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "child ({world}) failed:\n{text}\n{}", String::from_utf8_lossy(&out.stderr));
    let line = text.lines().find_map(|l| l.split_once("DIGEST ").map(|(_, d)| d)).unwrap_or_else(|| panic!("no digest in child output:\n{text}"));
    serde_json::from_str(line).unwrap()
}

#[test]
fn determinism_child() {
    let Some(world) = std::env::var_os(CHILD) else { return };
    let path = agf_assets::tools_root().join(&world);
    let bundle = agf_client::world_builder::build_world_file(&path, None).expect("build world");
    if let Some(p) = std::env::var_os("AGF_DIGEST_DUMP") {
        std::fs::write(p, agf_client::world_digest::shape_lines(&bundle.world).join("\n")).unwrap();
    }
    if bundle.desc.terrain.river.is_some() {
        let outdoor = &bundle.world.outdoor;
        let river = outdoor.river_water.as_ref().expect("enabled river ribbon");
        let river_triangles = river.indices.len() / 3;
        assert!(river.indices.len().is_multiple_of(3));
        assert!(river.indices.iter().all(|&i| (i as usize) < river.vertices.len()));
        let wet_texels = outdoor.heightfield.as_ref()
            .and_then(|h| h.river_wetness.as_ref())
            .map_or(0, |w| w.mask.iter().filter(|&&n| n > 0).count());
        assert!(river_triangles > 0 && wet_texels > 0, "enabled river must reach the outdoor scene");
        let placements = bundle.stats["scatter"]["river_stone_placements"].as_u64().unwrap_or(0);
        let instances = bundle.stats["scatter"]["river_stones"].as_u64().unwrap_or(0);
        if bundle.desc.terrain.river.as_ref().is_some_and(|r| r.stones.is_some()) {
            assert!(placements > 0, "configured river stones must produce CPU placements");
        }
        println!("RIVER {}", serde_json::json!({
            "triangles": river_triangles, "wet_texels": wet_texels,
            "placements": placements, "instances": instances,
        }));
    }
    if let Some(path) = std::env::var_os(ATMO_DIGEST_FILE) {
        let path = Path::new(&path);
        let row = serde_json::json!({
            "world": world.to_str().expect("UTF-8 world path"),
            "digest": world_digest_split(&bundle.world),
            "asset_diagnostics": bundle.diagnostics,
        });
        let mut file = BufWriter::new(
            File::create_new(path).unwrap_or_else(|err| panic!("create {}: {err}", path.display())),
        );
        serde_json::to_writer(&mut file, &row).expect("write ATMOS-3 digest JSON");
        file.flush().expect("flush ATMOS-3 digest JSON");
        file.get_ref().sync_all().expect("sync ATMOS-3 digest JSON");
        drop(file);
    } else {
        println!("DIGEST {}", world_digest(&bundle.world));
    }
}

#[test]
fn atmos3_digest_partition() {
    fn heightfield(world: &mut agf_client::outdoor_world::RivervaleWorld) -> &mut agf_render::TerrainHeightfield {
        Arc::make_mut(Arc::make_mut(&mut world.outdoor).heightfield.as_mut().unwrap())
    }

    let path = agf_assets::tools_root().join(MINIMAL);
    let mut world = agf_client::world_builder::build_world_file(&path, None).unwrap().world;
    let no_ring = world_digest_split(&world);
    assert!(no_ring["ring"].is_null());
    assert_eq!(no_ring["all"], no_ring["near"]);
    assert_eq!(no_ring["outdoor"], no_ring["near_outdoor"]);
    assert_eq!(no_ring["all"], world_digest(&world)["all"]);

    heightfield(&mut world).far_ring = Some(agf_render::TerrainFarRing {
        size_m: 512.0,
        resolution: 3,
        heights: Arc::new(vec![0.0; 9]),
    });
    let initial = world_digest_split(&world);
    assert_ne!(initial["all"], no_ring["all"]);
    assert_ne!(initial["ring"], no_ring["ring"]);
    assert_eq!(initial["near"], no_ring["near"]);
    assert_eq!(initial["all"], world_digest(&world)["all"]);

    let hf = heightfield(&mut world);
    Arc::make_mut(&mut hf.far_ring.as_mut().unwrap().heights)[0] = 1.0;
    let changed_ring = world_digest_split(&world);
    assert_ne!(changed_ring["all"], initial["all"]);
    assert_ne!(changed_ring["ring"], initial["ring"]);
    assert_eq!(changed_ring["near"], initial["near"]);

    Arc::make_mut(&mut heightfield(&mut world).heights)[0] += 1.0;
    let stitched = world_digest_split(&world);
    assert_ne!(stitched["near"], changed_ring["near"]);
    assert_eq!(stitched["ring"], changed_ring["ring"]);

    Arc::make_mut(&mut world.outdoor).water_vertices.push(agf_render::WaterVertex {
        pos: [0.0; 3],
        depth: 1.0,
        shore_dist: 0.0,
        flow: [0.0; 2],
        lily_mask: 0.0,
    });
    let changed_water = world_digest_split(&world);
    assert_ne!(changed_water["near"], stitched["near"]);
    assert_eq!(changed_water["ring"], stitched["ring"]);

    // When `water_near_counts` marks the split boundary between near water and appended far-ring
    // water, far-ring water mutations route to `ring` while leaving `near` / `near_outdoor`
    // unchanged and keeping `all` bit-identical to legacy `world_digest`.
    let near_v = world.outdoor.water_vertices.len();
    let near_i = world.outdoor.water_indices.len();
    {
        let o = Arc::make_mut(&mut world.outdoor);
        o.water_near_counts = Some((near_v, near_i));
        o.water_vertices.push(agf_render::WaterVertex {
            pos: [1000.0, 0.0, 1000.0],
            depth: 2.0,
            shore_dist: 8.0,
            flow: [0.0; 2],
            lily_mask: 0.0,
        });
        o.water_indices.extend_from_slice(&[near_v as u32, near_v as u32, near_v as u32]);
    }
    let with_ring_water = world_digest_split(&world);
    assert_eq!(with_ring_water["near"], changed_water["near"]);
    assert_eq!(with_ring_water["near_outdoor"], changed_water["near_outdoor"]);
    assert_ne!(with_ring_water["ring"], changed_water["ring"]);
    assert_ne!(with_ring_water["all"], changed_water["all"]);
    assert_eq!(with_ring_water["all"], world_digest(&world)["all"]);

    Arc::make_mut(&mut world.outdoor).water_vertices[near_v].depth = 5.0;
    let mutated_ring_water = world_digest_split(&world);
    assert_eq!(mutated_ring_water["near"], with_ring_water["near"]);
    assert_eq!(mutated_ring_water["near_outdoor"], with_ring_water["near_outdoor"]);
    assert_ne!(mutated_ring_water["ring"], with_ring_water["ring"]);
    assert_eq!(mutated_ring_water["all"], world_digest(&world)["all"]);

    Arc::make_mut(&mut world.outdoor).water_vertices[near_v - 1].depth = 3.0;
    let mutated_near_water = world_digest_split(&world);
    assert_ne!(mutated_near_water["near"], mutated_ring_water["near"]);
    assert_ne!(mutated_near_water["near_outdoor"], mutated_ring_water["near_outdoor"]);
    assert_eq!(mutated_near_water["ring"], mutated_ring_water["ring"]);
    assert_eq!(mutated_near_water["all"], world_digest(&world)["all"]);
}

fn atmos3_digest_file(world: &str, path: &Path) -> Result<serde_json::Value, String> {
    let out = child_command(world)
        .env(ATMO_DIGEST_FILE, path)
        .env_remove("AGF_DIGEST_DUMP")
        .output()
        .expect("spawn digest child");
    if !out.status.success() {
        return Err(format!(
            "{}\n{}\n{}",
            out.status,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    let bytes = fs::read(path).map_err(|err| format!("read {}: {err}", path.display()))?;
    let row: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|err| format!("parse {}: {err}", path.display()))?;
    if row["world"].as_str() != Some(world) || !row["digest"].is_object() {
        return Err(format!("invalid world record in {}", path.display()));
    }
    Ok(row)
}

#[test]
fn atmos3_digest_writes_world_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("minimal.world.json");
    let row = atmos3_digest_file(MINIMAL, &path).unwrap();
    assert!(row["asset_diagnostics"].is_array());
    let digest = &row["digest"];
    assert!(digest["all"].is_string());
    assert_eq!(digest["near"], digest["all"]);
    assert!(digest["ring"].is_null());
    assert!(atmos3_digest_file(MINIMAL, &path).is_err());
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&fs::read(&path).unwrap()).unwrap(),
        row
    );
}

/// Run each selected world in a fresh process. A failed world invalidates the whole side.
#[test]
#[ignore = "desk cross-commit gate; builds all far-ring worlds"]
fn atmos3_digest_side() {
    let root = agf_assets::tools_root();
    let dir = root.join(std::env::var_os(ATMO_DIGEST_DIR).expect("set AGF_ATMOS3_DIGEST_DIR"));
    fs::create_dir_all(dir.parent().expect("output directory parent")).unwrap();
    fs::create_dir(&dir)
        .unwrap_or_else(|err| panic!("create fresh digest directory {}: {err}", dir.display()));
    let mut names: Vec<_> = fs::read_dir(root.join("examples/worlds"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.ends_with(".world.json"))
        .collect();
    names.sort();
    let mut minimal = false;
    let mut far_rings = 0;
    let mut failed = Vec::new();
    for name in names {
        let world = format!("examples/worlds/{name}");
        let resolved = agf_assets::world::resolve_extends(&root.join(&world), 0).unwrap();
        let has_ring = !resolved["terrain"]["far_ring"].is_null();
        if !has_ring && world != MINIMAL {
            continue;
        }
        let row = match atmos3_digest_file(&world, &dir.join(&name)) {
            Ok(row) => row,
            Err(err) => {
                eprintln!("{world}: {err}");
                failed.push(world);
                continue;
            }
        };
        let digest = &row["digest"];
        assert_eq!(digest["ring"].is_string(), has_ring, "{world}: built ring differs from authored ring");
        if world == MINIMAL {
            assert!(!has_ring, "minimal is the no-ring control");
            minimal = true;
        } else {
            far_rings += 1;
        }
    }
    assert!(failed.is_empty(), "failed worlds: {failed:?}");
    assert!(minimal && far_rings > 0, "missing minimal or far-ring worlds");
}

#[test]
fn two_processes_build_the_same_world() {
    if std::env::var_os(CHILD).is_some() {
        return;
    }
    let worlds = std::env::var("AGF_DETERMINISM_WORLDS")
        .unwrap_or_else(|_| "examples/worlds/snow-monastery.world.json,examples/worlds/rivervale.world.json".into());
    let tmp = tempfile::tempdir().unwrap();
    for (wi, world) in worlds.split(',').enumerate() {
        let (da, db) = (tmp.path().join(format!("{wi}-a.txt")), tmp.path().join(format!("{wi}-b.txt")));
        let a = child(world, &da);
        let b = child(world, &db);
        let diff = || -> String {
            let (x, y) = (std::fs::read_to_string(&da).unwrap(), std::fs::read_to_string(&db).unwrap());
            let (x, y): (Vec<&str>, Vec<&str>) = (x.lines().collect(), y.lines().collect());
            let strip = |l: &&str| l.split_once(' ').map_or(String::new(), |(_, r)| r.to_owned());
            let (mut sx, mut sy): (Vec<String>, Vec<String>) = (x.iter().map(strip).collect(), y.iter().map(strip).collect());
            sx.sort();
            sy.sort();
            let mut out = format!("{} vs {} shapes; same multiset ignoring order: {}\n", x.len(), y.len(), sx == sy);
            for (l, r) in x.iter().zip(&y).filter(|(l, r)| l != r).take(8) {
                out += &format!("  a: {l}\n  b: {r}\n");
            }
            out
        };
        for k in ["shapes", "outdoor", "scatter_and_trees", "building_lods", "lights", "all"] {
            assert_eq!(a[k], b[k], "{world}: {k} differs between two processes\n{}", diff());
        }
        println!("{world}: identical in two processes ({} shapes, {} instances, all {})", a["shape_count"], a["instance_count"], a["all"]);
    }
}
