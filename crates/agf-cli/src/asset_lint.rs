//! `agf asset-lint`: asset and world performance budget linter (`PERF-011`, §6.2).
//!
//! Usage:
//!   agf asset-lint [--project FILE]... [--world FILE]... [--all-worlds] [--all-projects] [--all]
//!                  [--tier T0|T1|T2|T3|T4] [--budget FILE] [--out report.json] [--strict] [--json]
//!
//! Report-only by default (exit 0 even when violations exist, `ok: true`, `pass: false`).
//! Pass `--strict` to exit non-zero (1) on any error-level violation.
use agf_assets::budget::{
    BatchLintReport, BudgetTable, DEFAULT_TIER, TargetLintReport, default_budget,
    discover_files_with_suffix, lint_project, load_budget,
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    time::Instant,
};

const USAGE: &str = "usage: agf asset-lint [--project FILE] [--world FILE] [--all-worlds] [--all-projects] [--all] [--tier T0|T1|T2|T3|T4] [--budget FILE] [--out FILE] [--strict] [--json]";

#[derive(Debug, Clone)]
pub struct AssetLintArgs {
    pub projects: Vec<PathBuf>,
    pub worlds: Vec<PathBuf>,
    pub all_worlds: bool,
    pub all_projects: bool,
    pub tier: String,
    pub budget: Option<PathBuf>,
    pub out: Option<PathBuf>,
    pub strict: bool,
}

pub fn parse_args(args: &[String]) -> Result<AssetLintArgs> {
    let mut projects = Vec::new();
    let mut worlds = Vec::new();
    let mut all_worlds = false;
    let mut all_projects = false;
    let mut tier = DEFAULT_TIER.to_owned();
    let mut budget = None;
    let mut out = None;
    let mut strict = false;

    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut next = |flag: &str| -> Result<String> {
            it.next()
                .cloned()
                .with_context(|| format!("{flag} requires a value\n{USAGE}"))
        };
        match a.as_str() {
            "--project" => projects.push(PathBuf::from(next("--project")?)),
            "--world" => worlds.push(PathBuf::from(next("--world")?)),
            "--all-worlds" => all_worlds = true,
            "--all-projects" => all_projects = true,
            "--all" => {
                all_worlds = true;
                all_projects = true;
            }
            "--tier" => tier = next("--tier")?.trim().to_ascii_uppercase(),
            "--budget" => budget = Some(PathBuf::from(next("--budget")?)),
            "--out" => out = Some(PathBuf::from(next("--out")?)),
            "--strict" => strict = true,
            "--json" => {}
            other => bail!("unknown `agf asset-lint` argument `{other}`\n{USAGE}"),
        }
    }

    ensure!(
        !projects.is_empty() || !worlds.is_empty() || all_worlds || all_projects,
        "at least one of --project FILE, --world FILE, --all-worlds, --all-projects, or --all is required\n{USAGE}"
    );

    // Validate tier against default budget table (or custom budget if provided).
    if let Some(bp) = &budget {
        ensure!(bp.is_file(), "--budget {}: file not found", bp.display());
        let table = load_budget(bp)?;
        table.tier(&tier)?;
    } else {
        default_budget().tier(&tier)?;
    }

    Ok(AssetLintArgs {
        projects,
        worlds,
        all_worlds,
        all_projects,
        tier,
        budget,
        out,
        strict,
    })
}

/// Fast argument/path validation for `agf --check-args asset-lint ...` (no world builds).
pub fn check_args(args: &[String]) -> Result<Value> {
    let parsed = parse_args(args)?;
    for p in &parsed.projects {
        ensure!(p.is_file(), "--project {}: file not found", p.display());
    }
    for w in &parsed.worlds {
        ensure!(w.is_file(), "--world {}: file not found", w.display());
    }
    let root = agf_assets::tools_root();
    let discovered_worlds = if parsed.all_worlds {
        discover_files_with_suffix(&root.join("examples/worlds"), ".world.json")?.len()
    } else {
        0
    };
    let discovered_projects = if parsed.all_projects {
        discover_files_with_suffix(&root.join("examples"), "project.agf.json")?.len()
    } else {
        0
    };
    Ok(json!({
        "ok": true,
        "command": "asset-lint",
        "tier": parsed.tier,
        "strict": parsed.strict,
        "worlds": parsed.worlds.len() + discovered_worlds,
        "projects": parsed.projects.len() + discovered_projects,
        "out": parsed.out.as_ref().map(|p| p.display().to_string()),
    }))
}

fn resolve_budget(path: Option<&Path>) -> Result<(BudgetTable, String)> {
    match path {
        Some(p) => Ok((load_budget(p)?, p.display().to_string())),
        None => Ok((
            default_budget().clone(),
            "assets/budgets/default-asset-budget.json".to_owned(),
        )),
    }
}

fn run(args: &[String]) -> Result<(BatchLintReport, Option<PathBuf>)> {
    let start = Instant::now();
    let parsed = parse_args(args)?;
    let (budget, budget_source) = resolve_budget(parsed.budget.as_deref())?;
    let root = agf_assets::tools_root();

    let mut world_paths = parsed.worlds.clone();
    if parsed.all_worlds {
        world_paths.extend(discover_files_with_suffix(
            &root.join("examples/worlds"),
            ".world.json",
        )?);
    }
    world_paths.sort();
    world_paths.dedup();

    let mut project_paths = parsed.projects.clone();
    if parsed.all_projects {
        project_paths.extend(discover_files_with_suffix(
            &root.join("examples"),
            "project.agf.json",
        )?);
    }
    project_paths.sort();
    project_paths.dedup();

    let mut targets: Vec<TargetLintReport> =
        Vec::with_capacity(world_paths.len() + project_paths.len());

    for p in &project_paths {
        targets.push(lint_project(p, &parsed.tier, &budget)?);
    }

    if !world_paths.is_empty() {
        #[cfg(feature = "graphics")]
        {
            targets.extend(agf_client::asset_lint::lint_worlds_batch(
                &world_paths,
                &parsed.tier,
                &budget,
            )?);
        }
        #[cfg(not(feature = "graphics"))]
        {
            bail!(
                "`agf asset-lint --world` requires the default `graphics` feature (world builder)"
            );
        }
    }

    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
    let report = BatchLintReport::build(
        &parsed.tier,
        parsed.strict,
        &budget_source,
        &budget,
        elapsed_ms,
        targets,
    )?;

    if let Some(out_path) = &parsed.out {
        if let Some(parent) = out_path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("create {}", parent.display()))?;
        }
        let body = serde_json::to_string_pretty(&report)?;
        std::fs::write(out_path, format!("{body}\n"))
            .with_context(|| format!("write {}", out_path.display()))?;
    }

    Ok((report, parsed.out))
}

/// CLI entry point returning `(agf-tool/0.1 JSON report, process exit code)`.
pub fn cli(args: &[String]) -> (Value, i32) {
    match run(args) {
        Ok((report, out_path)) => {
            let code = if report.strict && !report.pass { 1 } else { 0 };
            if let Some(out) = out_path {
                // Full JSON was written to `--out`; emit concise agf-tool/0.1 envelope on stdout.
                (
                    json!({
                        "schema_version": report.schema_version,
                        "command": report.command,
                        "budget_schema": report.budget_schema,
                        "budget_source": report.budget_source,
                        "ok": report.ok,
                        "strict": report.strict,
                        "pass": report.pass,
                        "tier": report.tier,
                        "elapsed_ms": report.elapsed_ms,
                        "out": out.display().to_string(),
                        "summary": report.summary,
                    }),
                    code,
                )
            } else {
                match serde_json::to_value(&report) {
                    Ok(v) => (v, code),
                    Err(e) => (
                        json!({
                            "schema_version": "agf-tool/0.1",
                            "command": "asset-lint",
                            "ok": false,
                            "errors": [{"code": "SERIALIZE_ERROR", "message": format!("{e:#}"), "retryable": false}],
                        }),
                        2,
                    ),
                }
            }
        }
        Err(e) => (
            json!({
                "schema_version": "agf-tool/0.1",
                "command": "asset-lint",
                "ok": false,
                "errors": [{"code": "ASSET_LINT_ERROR", "message": format!("{e:#}"), "retryable": false}],
            }),
            2,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn to_s(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn asset_lint_check_args_validates_flags_and_tier() {
        let root = agf_assets::tools_root();
        let proj = root.join("examples/content/project.agf.json");
        let ok = check_args(&to_s(&[
            "--project",
            &proj.display().to_string(),
            "--tier",
            "T1",
        ]))
        .expect("valid project args");
        assert_eq!(ok["ok"], true);
        assert_eq!(ok["tier"], "T1");

        assert!(check_args(&to_s(&[])).is_err(), "no target must fail");
        assert!(
            check_args(&to_s(&["--all-worlds", "--tier", "T9"])).is_err(),
            "unknown tier must fail"
        );
        assert!(
            check_args(&to_s(&["--all-worlds", "--bogus"])).is_err(),
            "unknown flag must fail"
        );
    }

    #[test]
    fn asset_lint_project_report_and_out_file() {
        let root = agf_assets::tools_root();
        let proj = root.join("examples/archive-room/project.agf.json");
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("report.json");

        let (v, code) = cli(&to_s(&[
            "--project",
            &proj.display().to_string(),
            "--tier",
            "T1",
            "--out",
            &out.display().to_string(),
        ]));
        assert_eq!(code, 0, "report mode must exit 0: {v}");
        assert_eq!(v["schema_version"], "agf-tool/0.1");
        assert_eq!(v["command"], "asset-lint");
        assert_eq!(v["ok"], true);
        assert!(out.is_file(), "--out must write report file");
        let written: Value = serde_json::from_slice(&std::fs::read(&out).unwrap()).unwrap();
        assert_eq!(written["schema_version"], "agf-tool/0.1");
        assert_eq!(written["targets"].as_array().unwrap().len(), 1);

        // With --strict, a project containing assets missing required LODs exits 1 (`ok == false`).
        let (vs, strict_code) = cli(&to_s(&[
            "--project",
            &proj.display().to_string(),
            "--tier",
            "T1",
            "--strict",
        ]));
        assert_eq!(vs["strict"], true);
        if vs["pass"] == false {
            assert_eq!(strict_code, 1, "strict mode must exit 1 on errors: {vs}");
            assert_eq!(vs["ok"], false);
        } else {
            assert_eq!(strict_code, 0);
            assert_eq!(vs["ok"], true);
        }
    }

    #[cfg(feature = "graphics")]
    #[test]
    fn asset_lint_minimal_world_and_strict_mode() {
        let root = agf_assets::tools_root();
        let world = root.join("examples/worlds/minimal.world.json");
        let (v, code) = cli(&to_s(&[
            "--world",
            &world.display().to_string(),
            "--tier",
            "T1",
        ]));
        assert_eq!(code, 0, "{v}");
        assert_eq!(v["schema_version"], "agf-tool/0.1");
        assert_eq!(v["command"], "asset-lint");
        assert_eq!(v["summary"]["targets_checked"], 1);
    }
}
