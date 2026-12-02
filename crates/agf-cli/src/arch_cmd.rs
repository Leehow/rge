//! `agf arch resolve|lint|assemble|massing`: architecture plans (`rge-arch-plan/0.1`, docs/04 §11.3d).
use agf_assets::{arch_kit, arch_massing, arch_plan, arch_workflow};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const USAGE: &str = "agf arch resolve <plan.json> --world <world.json> [--out <resolved.json>]\n\
                     agf arch site <plan.json> --world <world.json> [--out <relief.json>]\n\
                     agf arch contour <plan.json> --world <world.json> --seed x,z --level h [--max-r m] [--tol m]\n\
                     agf arch lint <plan.json> [--world <world.json>] [--kit <kit.json>] [--cameras a,b,...] [--mode textured|massing|--massing]\n\
                     agf arch massing <plan.json> --world <world.json> --out <dir>\n\
                     agf arch assemble <plan.json> --needs <needs.json> [--nav <nav.json>]\n\
                     agf arch assemble <plan.json> --kit <kit.json> [--out <props.json>]";

pub fn run(args: &[String]) -> Result<Value> {
    let (cmd, rest) = args.split_first().context(USAGE)?;
    let (mut input, mut world, mut out, mut kit, mut needs, mut nav, mut cameras_arg): (
        Option<PathBuf>,
        Option<PathBuf>,
        Option<PathBuf>,
        Option<PathBuf>,
        Option<PathBuf>,
        Option<PathBuf>,
        Option<Vec<String>>,
    ) = (None, None, None, None, None, None, None);
    let mut massing_mode: Option<bool> = None;
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        let mut next = || {
            it.next()
                .cloned()
                .with_context(|| format!("{a} needs a value"))
        };
        match a.as_str() {
            "--world" => world = Some(next()?.into()),
            "--out" => out = Some(next()?.into()),
            "--kit" => kit = Some(next()?.into()),
            "--needs" => needs = Some(next()?.into()),
            "--nav" => nav = Some(next()?.into()),
            "--cameras" => {
                cameras_arg = Some(
                    next()?
                        .split(',')
                        .map(str::trim)
                        .filter(|name| !name.is_empty())
                        .map(str::to_owned)
                        .collect(),
                )
            }
            "--massing" => massing_mode = Some(true),
            "--mode" => match next()?.as_str() {
                "textured" => massing_mode = Some(false),
                "massing" => massing_mode = Some(true),
                other => bail!("--mode textured|massing, got `{other}`\n{USAGE}"),
            },
            s if !s.starts_with("--") && input.is_none() => input = Some(s.into()),
            "--seed" | "--level" | "--max-r" | "--tol" => {
                next()?;
            }
            other => bail!("unknown arch argument `{other}`\n{USAGE}"),
        }
    }
    let input = input.context(USAGE)?;
    for o in [&out, &needs, &nav].into_iter().flatten() {
        if cmd != "massing"
            && let Some(d) = o.parent().filter(|d| !d.as_os_str().is_empty())
        {
            std::fs::create_dir_all(d).with_context(|| format!("create {}", d.display()))?;
        }
    }
    let mut plan = arch_plan::from_bytes(&read(&input)?)
        .with_context(|| format!("arch plan {}", input.display()))?;
    let world_desc = match &world {
        Some(w) => Some(agf_assets::world::load_world(w)?),
        None => None,
    };
    let sampler = match (&world, &world_desc) {
        (Some(w), Some(desc)) => {
            let base = w.parent().unwrap_or(Path::new(".")).to_path_buf();
            Some(agf_client::world_builder::ground_sampler(
                desc, &base, None,
            )?)
        }
        _ => None,
    };
    let sample = sampler
        .as_ref()
        .map(|s| move |x: f64, z: f64| s.height(x as f32, z as f32) as f64);
    let ground = sample.as_ref().map(|g| g as &dyn Fn(f64, f64) -> f64);
    let world_name = world.as_ref().map(|w| w.display().to_string());
    let terrain = ground.zip(world_name.as_deref());
    match cmd.as_str() {
        "resolve" => {
            let (g, w) =
                terrain.context("resolve needs --world (the ground the plan stands on)")?;
            arch_plan::resolve(&mut plan, g, w);
            let text = arch_plan::to_json(&plan)?;
            match &out {
                Some(o) => {
                    write_json(o, text)?;
                    Ok(arch_workflow::resolved_summary(
                        &plan,
                        &o.display().to_string(),
                    ))
                }
                None => Ok(serde_json::from_str(&text)?),
            }
        }
        "contour" => {
            // The rock edge around a seed at a level: `agf arch contour <plan> --world W --seed x,z
            // --level h [--max-r 60] [--tol 1.5]` (the plan argument names the site only).
            let g = ground.context("contour needs --world")?;
            let get = |k: &str| {
                rest.iter()
                    .position(|a| a == k)
                    .and_then(|i| rest.get(i + 1))
                    .cloned()
            };
            let seed: Vec<f64> = get("--seed")
                .context("--seed x,z")?
                .split(',')
                .map(|t| t.trim().parse())
                .collect::<Result<_, _>>()?;
            let level: f64 = get("--level").context("--level h")?.parse()?;
            let max_r: f64 = get("--max-r").map_or(Ok(60.0), |v| v.parse())?;
            let tol: f64 = get("--tol").map_or(Ok(1.5), |v| v.parse())?;
            let poly = agf_assets::arch_site::contour_polygon(
                g,
                [seed[0], seed[1]],
                level,
                max_r,
                5.0,
                tol,
            );
            Ok(json!({"kind": "arch_contour", "seed": seed, "level": level, "points_m": poly}))
        }
        "site" => {
            // Site conform: plateaus per ward and graded road ramps, as world relief entries.
            let g = ground.context("site needs --world (the ground before the stamps)")?;
            let stamps = agf_assets::arch_site::stamps(&plan, g, 5.0)?;
            let count = stamps.len();
            let doc = json!({"kind": "arch_site", "plan": plan.id, "relief": stamps});
            if let Some(o) = &out {
                write_json(o, serde_json::to_string_pretty(&doc)?)?;
                return Ok(
                    json!({"kind": "arch_site", "plan": plan.id, "stamps": count, "out": o.display().to_string()}),
                );
            }
            Ok(doc)
        }
        "lint" => {
            let kit = kit.as_deref().map(read_kit).transpose()?;
            let map = read_kit_map(&input, &plan)?;
            arch_workflow::lint(
                &mut plan,
                arch_workflow::LintInputs {
                    world_desc: world_desc.as_ref(),
                    world_name: world_name.as_deref(),
                    ground,
                    kit: kit.as_ref(),
                    map: map.as_ref(),
                    massing_mode,
                    cameras: cameras_arg.as_deref(),
                },
            )
        }
        "massing" => {
            arch_workflow::ensure_resolved(
                &mut plan,
                terrain,
                "massing needs --world or a resolved plan",
            )?;
            let o = out.context("massing needs --out <dir>")?;
            arch_massing::build_massing_library(&plan, &o)
        }
        "assemble" => {
            arch_workflow::ensure_resolved(
                &mut plan,
                terrain,
                "plan is unresolved: give --world or run `agf arch resolve` first",
            )?;
            if let Some(n) = &nav {
                let doc = agf_assets::arch_nav::nav(&plan)?;
                write_json(n, serde_json::to_string_pretty(&doc)?)?;
                if needs.is_none() && kit.is_none() {
                    return Ok(
                        json!({"kind": "arch_nav", "plan": plan.id, "surfaces": doc.surfaces.len(), "links": doc.links.len(), "out": n.display().to_string()}),
                    );
                }
            }
            if let Some(n) = &needs {
                let req = arch_kit::requests(&plan)?;
                write_json(n, serde_json::to_string_pretty(&req)?)?;
                return Ok(
                    json!({"kind": "arch_needs", "plan": plan.id, "pieces": req.pieces.len(), "pending": req.pending, "out": n.display().to_string()}),
                );
            }
            let k = kit.context(
                "assemble needs --needs <out> (piece list) or --kit <kit.json> (placement)",
            )?;
            let kit = read_kit(&k)?;
            let map = read_kit_map(&input, &plan)?;
            let props = arch_workflow::assembled_props(&plan, &kit, map.as_ref())?;
            let doc = json!({"kind": "arch_props", "plan": plan.id, "kit": k.display().to_string(), "library": kit.library, "props": props});
            if let Some(o) = &out {
                write_json(o, serde_json::to_string_pretty(&doc)?)?;
                return Ok(
                    json!({"kind": "arch_props", "plan": plan.id, "props": props.len(), "out": o.display().to_string()}),
                );
            }
            Ok(doc)
        }
        other => bail!("unknown arch command `{other}`\n{USAGE}"),
    }
}

fn read(path: &Path) -> Result<Vec<u8>> {
    std::fs::read(path).with_context(|| format!("read {}", path.display()))
}

fn write_json(path: &Path, text: String) -> Result<()> {
    std::fs::write(path, text + "\n").with_context(|| format!("write {}", path.display()))
}

fn read_kit(path: &Path) -> Result<arch_kit::ArchKit> {
    arch_kit::kit_from_bytes(&read(path)?).with_context(|| format!("arch kit {}", path.display()))
}

fn read_kit_map(input: &Path, plan: &arch_plan::ArchPlan) -> Result<Option<arch_kit::KitMap>> {
    plan.kit_map
        .as_deref()
        .map(|map| {
            let path = input.parent().unwrap_or(Path::new(".")).join(map);
            arch_kit::kit_map_from_bytes(&read(&path)?)
                .with_context(|| format!("arch kit map {}", path.display()))
        })
        .transpose()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arch_resolve_and_lint_report_the_same_landing_anchor() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let plan = root.join("examples/arch/s02-roof-and-landing.arch.json");
        let world = root.join("examples/worlds/minimal.world.json");
        let scratch = tempfile::tempdir()?;
        let out = scratch.path().join("resolved.arch.json");
        let args = |p: &Path| p.to_string_lossy().into_owned();

        let resolved = run(&[
            "resolve".into(),
            args(&plan),
            "--world".into(),
            args(&world),
            "--out".into(),
            args(&out),
        ])?;
        let written: Value = serde_json::from_slice(&std::fs::read(&out)?)?;
        assert_eq!(resolved["anchors"], written["anchors"]);
        let anchors = resolved["anchors"]
            .as_array()
            .context("missing resolve anchors")?;
        assert_eq!(anchors.len(), 1);
        assert_eq!(anchors[0]["id"], "dragon_landing");
        let position = anchors[0]["position_m"]
            .as_array()
            .context("unresolved landing position")?;
        assert_eq!(position.len(), 3);
        assert!(position.iter().all(Value::is_number));

        let lint = run(&["lint".into(), args(&out)])?;
        assert_eq!(lint["anchors"], written["anchors"]);
        let checks = lint["checks"].as_array().context("missing lint checks")?;
        let check = checks
            .iter()
            .find(|c| c["rule"] == "landing_anchor_clear")
            .context("missing landing_anchor_clear lint")?;
        assert_eq!(check["status"], "pass", "{check:#}");

        let legacy = root.join("examples/arch/evidence-run.arch.json");
        let legacy_lint = run(&["lint".into(), args(&legacy)])?;
        assert!(legacy_lint.get("anchors").is_none());
        Ok(())
    }
}
