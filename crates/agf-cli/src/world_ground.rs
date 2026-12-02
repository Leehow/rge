//! `agf world-ground`: export a world's ground (the exact heights the engine places props on) over
//! a rectangle as a regular grid, plus keep-out boxes of what is already built there, for offline
//! tools such as the Blender `cliff-place` job (docs/12 §9.9). Files only, engine axes (metres).
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::path::PathBuf;

const USAGE: &str = "agf world-ground --world <world.json> --rect <x0> <z0> <x1> <z1> [--step <m>] [--keep-out] [--skip-prefix <id-prefix>]... --out <dir>  (writes <dir>/ground.json)";

pub fn run(args: &[String]) -> Result<Value> {
    let (mut world, mut rect, mut step, mut out, mut keep_out) = (None::<PathBuf>, None::<[f64; 4]>, 0.5_f64, None::<PathBuf>, false);
    let mut skip: Vec<String> = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut next = || it.next().cloned().with_context(|| format!("{a} needs a value; {USAGE}"));
        match a.as_str() {
            "--world" => world = Some(next()?.into()),
            "--rect" => {
                let mut r = [0.0; 4];
                for v in &mut r {
                    *v = next()?.parse()?;
                }
                rect = Some(r);
            }
            "--step" => step = next()?.parse()?,
            "--out" => out = Some(next()?.into()),
            "--keep-out" => keep_out = true,
            "--skip-prefix" => skip.push(next()?),
            _ => bail!("unknown argument {a}; {USAGE}"),
        }
    }
    let (world, rect, out) = (world.context(USAGE)?, rect.context(USAGE)?, out.context(USAGE)?);
    ensure!(step > 0.05 && rect[2] > rect[0] && rect[3] > rect[1], "bad --rect/--step");
    let desc = agf_assets::world::load_world(&world)?;
    let base = world.parent().map(PathBuf::from).unwrap_or_default();
    let ground = agf_client::world_builder::ground_sampler(&desc, &base, None)?;
    let nx = ((rect[2] - rect[0]) / step).floor() as usize + 1;
    let nz = ((rect[3] - rect[1]) / step).floor() as usize + 1;
    let mut h = Vec::with_capacity(nx * nz);
    for iz in 0..nz {
        for ix in 0..nx {
            let (x, z) = (rect[0] + ix as f64 * step, rect[1] + iz as f64 * step);
            h.push((ground.height(x as f32, z as f32) as f64 * 1000.0).round() / 1000.0);
        }
    }
    // Keep-out: world-space xz boxes of built shapes with an object id inside the rect (compound
    // modules, props, buildings, ...) that reach the ground (lowest point within 2 m of it),
    // except ids starting with a --skip-prefix (the rocks being replaced, a road ribbon).
    let mut boxes = Vec::new();
    let mut diagnostics = Vec::new();
    if keep_out {
        let bundle = agf_client::world_builder::build_world_in(desc.clone(), None, &base)?;
        diagnostics = bundle.diagnostics.clone();
        let mut by_id: std::collections::BTreeMap<String, [f64; 4]> = Default::default();
        for s in bundle.world.scene.shapes.iter() {
            let Some(id) = s.object.as_ref() else { continue };
            if skip.iter().any(|p| id.starts_with(p.as_str())) {
                continue;
            }
            let m = s.placement.model.to_cols_array();
            let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
            let mut ymin = f64::INFINITY;
            for i in 0..8 {
                let c = [
                    if i & 1 == 0 { s.min[0] } else { s.max[0] },
                    if i & 2 == 0 { s.min[1] } else { s.max[1] },
                    if i & 4 == 0 { s.min[2] } else { s.max[2] },
                ];
                // Column-major: world = M * (c, 1); only x and z are needed.
                let wx = (m[0] * c[0] + m[4] * c[1] + m[8] * c[2] + m[12]) as f64;
                let wz = (m[2] * c[0] + m[6] * c[1] + m[10] * c[2] + m[14]) as f64;
                ymin = ymin.min((m[1] * c[0] + m[5] * c[1] + m[9] * c[2] + m[13]) as f64);
                lo = [lo[0].min(wx), lo[1].min(wz)];
                hi = [hi[0].max(wx), hi[1].max(wz)];
            }
            if hi[0] < rect[0] || lo[0] > rect[2] || hi[1] < rect[1] || lo[1] > rect[3] || !lo[0].is_finite() {
                continue;
            }
            // Things in the air (birds, effects) do not occupy the ground.
            let g = ground.height(((lo[0] + hi[0]) * 0.5) as f32, ((lo[1] + hi[1]) * 0.5) as f32) as f64;
            if ymin > g + 2.0 {
                continue;
            }
            // One box per object id (instance suffixes `#k` stay separate).
            let e = by_id.entry(id.clone()).or_insert([f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY]);
            *e = [e[0].min(lo[0]), e[1].min(lo[1]), e[2].max(hi[0]), e[3].max(hi[1])];
        }
        for (id, b) in by_id {
            boxes.push(json!({"id": id, "box_m": b.map(|v| (v * 100.0).round() / 100.0)}));
        }
    }
    let doc = json!({
        "schema": "agf-world-ground/0.1",
        "world": world.display().to_string(),
        "world_id": desc.id,
        "axes": "engine: x east, y up, z south (metres); heights_m row-major, z rows then x",
        "origin_m": [rect[0], rect[1]],
        "step_m": step,
        "nx": nx,
        "nz": nz,
        "water_level_m": ground.water_level,
        "heights_m": h,
        "keep_out": boxes,
    });
    std::fs::create_dir_all(&out)?;
    let out = out.join("ground.json");
    std::fs::write(&out, serde_json::to_vec(&doc)?)?;
    Ok(json!({"out": out.display().to_string(), "nx": nx, "nz": nz, "keep_out": doc["keep_out"].as_array().map_or(0, |a| a.len()), "diagnostics": diagnostics}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s03_cli_world_ground_exports_grid() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = agf_assets::tools_root();
        let args = [
            "--world".to_owned(), root.join("examples/worlds/minimal.world.json").display().to_string(),
            "--rect".into(), "-1".into(), "-2".into(), "1".into(), "1".into(),
            "--step".into(), "1".into(), "--skip-prefix".into(), "rock".into(),
            "--out".into(), tmp.path().display().to_string(),
        ];
        let report = run(&args)?;
        let grid: Value = serde_json::from_slice(&std::fs::read(tmp.path().join("ground.json"))?)?;
        assert_eq!(report["nx"], 3);
        assert_eq!(report["nz"], 4);
        assert_eq!(grid["origin_m"], json!([-1.0, -2.0]));
        assert_eq!(grid["heights_m"].as_array().unwrap().len(), 12);
        assert!(run(&args[..args.len() - 1]).unwrap_err().to_string().contains("--out"));
        Ok(())
    }
}
