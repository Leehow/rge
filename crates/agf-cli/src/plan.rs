use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component, Path},
};

fn modes(name: &str) -> (&'static [&'static str], &'static str) {
    const ALL: &[&str] = &["cpu_replay", "offscreen_gpu", "window"];
    if name.starts_with("crates/agf-core/")
        || name.starts_with("schemas/")
        || name.starts_with("crates/agf-client/")
        || name.contains("Cargo.")
        || name == "rust-toolchain.toml"
        || name.starts_with("crates/agf-testkit/")
        || name.starts_with("crates/agf-cli/")
    {
        (ALL, "共享合同、运行时或工具链")
    } else if name.starts_with("crates/agf-protocol/")
        || name.starts_with("examples/valid/")
        || name.starts_with("examples/invalid/")
    {
        (ALL, "协议回归及双模式语义")
    } else if name.starts_with("crates/agf-render/") || name.starts_with("assets/fonts/") {
        (&["offscreen_gpu", "window"], "绘制、读回及窗口资格")
    } else if name.starts_with("crates/agf-assets/")
        || name.starts_with("examples/content/")
        || name.starts_with("examples/archive-room/")
    {
        (ALL, "导入依赖、内容摘要及双模式画面")
    } else if name == "README.md" || name.starts_with("docs/") && name.ends_with(".md") {
        (&[], "文档校验")
    } else {
        (ALL, "未分类变更，扩大到全部模式")
    }
}
pub fn select(file: &Path) -> Result<Value> {
    let input = fs::read_to_string(file)?;
    let mut paths: Vec<_> = input
        .lines()
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    if paths.is_empty() {
        paths.push("<unknown>")
    }
    for path in &paths {
        ensure!(
            Path::new(path)
                .components()
                .all(|c| matches!(c, Component::Normal(_)))
                && !path.contains('\\'),
            "invalid changed path {path}"
        )
    }
    let root = std::env::current_dir()?;
    let mut suites = BTreeMap::new();
    // Registered runtime versions override their planned prototypes by stable suite ID.
    for dir in ["examples/tests/valid", "tests/runtime/suites"] {
        if !root.join(dir).is_dir() {
            continue;
        }
        for entry in fs::read_dir(root.join(dir))? {
            let path = entry?.path();
            if path.extension().is_none_or(|x| x != "json") {
                continue;
            }
            let doc: Value = serde_json::from_slice(&fs::read(&path)?)?;
            if doc["kind"] == "suite" {
                let id = doc["suite_id"]
                    .as_str()
                    .with_context(|| format!("missing suite_id in {}", path.display()))?;
                suites.insert(id.to_owned(), (path, doc));
            }
        }
    }
    ensure!(
        !suites.is_empty(),
        "no test suites in the current test project root"
    );
    let mut selected = Vec::new();
    let mut omitted = Vec::new();
    let mut diagnostics = BTreeSet::new();
    for (_, (path, s)) in suites {
        let mode = s["execution"]["mode"]
            .as_str()
            .context("missing execution mode")?;
        let mut reasons = Vec::new();
        for p in &paths {
            let (affected, why) = modes(p);
            if why.starts_with("未分类") {
                diagnostics.insert((*p).to_owned());
            }
            if affected.contains(&mode) {
                reasons.push(json!({"path":p,"reason":why}));
            }
        }
        if reasons.is_empty() {
            omitted.push(json!({"suite":s["suite_id"],"reason":"所列变更未涉及该执行模式"}));
            continue;
        }
        let cases = s["cases"]
            .as_array()
            .context("suite cases must be an array")?;
        let requires = s["requires"]
            .as_array()
            .context("suite requires must be an array")?;
        for case in cases {
            let case_requires = case["requires"]
                .as_array()
                .context("case requires must be an array")?;
            let requirements: BTreeSet<_> = requires
                .iter()
                .chain(case_requires)
                .map(|r| r.as_str().context("capability must be a string"))
                .collect::<Result<_>>()?;
            selected.push(json!({"suite":s["suite_id"],"path":path.strip_prefix(&root)?.to_string_lossy(),"case":case["id"],"mode":mode,"profile":s["execution"]["profile"],
                "automation":case["automation"],"requires":requirements,"reasons":reasons}));
        }
    }
    Ok(
        json!({"cases":selected,"omitted":omitted,"unclassified":diagnostics,"estimate_seconds":null,
        "qualification":"按声明列出所需能力；实际可用性与执行结果由 test run 记录","contract_checks":["validate_contract","validate_test_specs"]}),
    )
}
