//! `agf compound plan|check`: plan a fortified compound on a world's terrain (`rge-compound/0.1`).
use agf_assets::compound::{self, CompoundPlan};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const USAGE: &str = "agf compound plan <spec.json> --world <world.json> [--out <plan.json>] [--draw <dir>] [--seed <n>]\n\
                     agf compound check <plan.json> --world <world.json>";

pub fn run(args: &[String]) -> Result<Value> {
    let (cmd, rest) = args.split_first().context(USAGE)?;
    let mut input: Option<PathBuf> = None;
    let mut world: Option<PathBuf> = None;
    let mut out: Option<PathBuf> = None;
    let mut draw: Option<PathBuf> = None;
    let mut seed: Option<u64> = None;
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        let mut next = || it.next().cloned().with_context(|| format!("{a} needs a value"));
        match a.as_str() {
            "--world" => world = Some(next()?.into()),
            "--out" => out = Some(next()?.into()),
            "--draw" => draw = Some(next()?.into()),
            "--seed" => seed = Some(next()?.parse()?),
            s if !s.starts_with("--") && input.is_none() => input = Some(s.into()),
            other => bail!("unknown compound argument `{other}`\n{USAGE}"),
        }
    }
    let input = input.context(USAGE)?;
    let world = world.context("--world is required (the terrain the compound stands on)")?;
    let desc = agf_assets::world::load_world(&world)?;
    let base = world.parent().unwrap_or(Path::new(".")).to_path_buf();
    // Plan on the terrain without this compound's own stamps (the plan adds them itself).
    let own_id = match cmd.as_str() {
        "plan" => compound::load_spec(&input).ok().map(|s| s.id),
        _ => compound::load_plan(&input).ok().map(|p| p.spec.id),
    };
    let sampler = agf_client::world_builder::ground_sampler(&desc, &base, own_id.as_deref())?;
    let ground = |x: f64, z: f64| sampler.height(x as f32, z as f32) as f64;
    // Views named by the spec resolve to the world's cameras.
    let views_for = |names: &[String]| -> Result<Vec<compound::ViewPoint>> {
        names
            .iter()
            .map(|n| {
                let c = desc.cameras.iter().find(|c| &c.name == n).with_context(|| format!("silhouette.views: no world camera `{n}`"))?;
                let (x, z) = (c.eye[0].unwrap_or(0.0), c.eye[2].unwrap_or(0.0));
                let y = c.eye[1].unwrap_or_else(|| {
                    (sampler.height(x as f32, z as f32).max(sampler.water_level)) as f64
                        + c.eye_height_m.unwrap_or(agf_assets::world::DEFAULT_EYE_HEIGHT_M)
                });
                Ok(compound::ViewPoint { name: n.clone(), eye_m: [x, z], eye_y_m: (y * 100.0).round() / 100.0 })
            })
            .collect()
    };
    match cmd.as_str() {
        "plan" => {
            let mut spec = compound::load_spec(&input)?;
            if let Some(s) = seed {
                spec.seed = s;
            }
            let views = views_for(&spec.silhouette.views)?;
            let plan = compound::plan(&spec, &ground, &views)?;
            let text = compound::plan_json(&plan)?;
            let mut files = Vec::new();
            if let Some(o) = &out {
                std::fs::write(o, format!("{text}\n")).with_context(|| format!("write {}", o.display()))?;
                files.push(o.display().to_string());
            }
            if let Some(d) = &draw {
                files.extend(draw_files(&plan, &ground, d)?);
            }
            if out.is_none() && draw.is_none() {
                return Ok(serde_json::from_str(&text)?);
            }
            Ok(summary(&plan, files))
        }
        "ground" => {
            // `agf compound ground <x0,z0,x1,z1,step> --world W`: natural ground (with every
            // compound's terrain stamps) on a grid, for choosing camera and prop spots.
            let v: Vec<f64> = input.display().to_string().split(',').map(|t| t.trim().parse()).collect::<Result<_, _>>()?;
            anyhow::ensure!(v.len() == 5, "ground grid is x0,z0,x1,z1,step");
            let all = agf_client::world_builder::ground_sampler(&desc, &base, None)?;
            let mut rows = Vec::new();
            let mut z = v[1];
            while z <= v[3] + 1e-9 {
                let mut row = Vec::new();
                let mut x = v[0];
                while x <= v[2] + 1e-9 {
                    row.push((all.height(x as f32, z as f32) as f64 * 10.0).round() / 10.0);
                    x += v[4];
                }
                rows.push(json!({"z": z, "h": row}));
                z += v[4];
            }
            Ok(json!({"x0": v[0], "step": v[4], "water_level": all.water_level, "rows": rows}))
        }
        "check" => {
            let plan = compound::load_plan(&input)?;
            let fresh = compound::plan(&plan.spec, &ground, &views_for(&plan.spec.silhouette.views)?)?;
            let report = compound::check_rules(&plan, &ground);
            Ok(json!({
                "kind": "compound_check",
                "plan": input.display().to_string(),
                "pass": report.pass,
                // The plan is reproducible from its spec on this terrain.
                "reproducible": fresh == plan,
                "report": report,
            }))
        }
        other => bail!("unknown compound command `{other}`\n{USAGE}"),
    }
}

fn draw_files(plan: &CompoundPlan, ground: &dyn Fn(f64, f64) -> f64, dir: &Path) -> Result<Vec<String>> {
    std::fs::create_dir_all(dir)?;
    let id = &plan.spec.id;
    let top = dir.join(format!("{id}-top.png"));
    agf_assets::compound_draw::draw_top(plan, ground, 1024).save(&top)?;
    let mut files = vec![top.display().to_string()];
    let c = plan.site.center_m;
    let elev = dir.join(format!("{id}-elevation-approach.png"));
    agf_assets::compound_draw::draw_elevation(plan, ground, plan.site.approach_deg.to_radians(), 1600, 800).save(&elev)?;
    files.push(elev.display().to_string());
    for v in &plan.site.views {
        let elev = dir.join(format!("{id}-elevation-{}.png", v.name));
        agf_assets::compound_draw::draw_view(plan, ground, [v.eye_m[0], v.eye_y_m, v.eye_m[1]], 1600, 900).save(&elev)?;
        files.push(elev.display().to_string());
    }
    let _ = c;
    Ok(files)
}

fn summary(plan: &CompoundPlan, files: Vec<String>) -> Value {
    json!({
        "kind": "compound_plan",
        "id": plan.spec.id,
        "seed": plan.spec.seed,
        "site": plan.site,
        "terraces": plan.terraces.iter().map(|t| json!({"ward": t.ward, "level_m": t.level_m, "contour_m": t.contour_m, "max_cut_m": t.max_cut_m, "max_fill_m": t.max_fill_m})).collect::<Vec<_>>(),
        "towers": plan.towers.len(),
        "walls": plan.walls.len(),
        "buildings": plan.buildings.iter().map(|b| json!({"id": b.id, "role": b.role, "tier": b.tier, "top_m": b.top_m})).collect::<Vec<_>>(),
        "report": plan.report,
        "files": files,
    })
}
