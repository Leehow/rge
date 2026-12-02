use anyhow::{Context, Result, bail, ensure};
use serde_json::{Map, Value, json};
use std::{
    collections::BTreeMap,
    io::{BufRead, Write},
    path::Path,
};

pub type Params = BTreeMap<String, String>;
static CHECK_ONLY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Validate a service command line (command and option names, values present) without running it.
pub fn check(args: &[String]) -> (Value, i32) {
    CHECK_ONLY.store(true, std::sync::atomic::Ordering::Relaxed);
    let r = cli(args);
    CHECK_ONLY.store(false, std::sync::atomic::Ordering::Relaxed);
    r
}

fn dispatch(command: &str, params: &Params) -> Result<Value> {
    let required = |key: &str| {
        params
            .get(key)
            .map(String::as_str)
            .with_context(|| format!("缺少参数 {key}"))
    };
    let path = |key: &str| required(key).map(Path::new);
    let accepted: &[&str] = match command {
        "doctor" => &[],
        "bench" => &["case", "project", "out", "surface"],
        "test.plan" => &["changed-files"],
        "project.init" => &["path", "template"],
        "project.check" => &["project"],
        "package" => &["project", "target", "out", "edition"],
        "asset.preview" => &[
            "project",
            "asset-id",
            "profile",
            "out",
            "render-profile",
            "execution-path",
            "tick",
            "seed",
        ],
        "capture" => &[
            "project",
            "snapshot",
            "profile",
            "camera",
            "out",
            "render-profile",
            "execution-path",
            "tick",
            "seed",
        ],
        "asset.inspect" => &["source"],
        "asset.import" => &["project", "source", "entry"],
        "asset.build" => &["project", "recipe"],
        "asset.lint" | "asset.cook" => &["project", "asset-id"],
        "asset.defringe" => &["source", "out", "trim"],
        "asset.slice_sheet" | "asset.slice-sheet" => &["source", "out", "mode", "cols", "rows", "min-area"],
        "asset.infer_9slice" | "asset.infer-9slice" => &["source", "out"],
        "theme.extract_palette" | "theme.extract-palette" => &["source", "out"],
        "ui.inspect" => &["ui", "theme", "width", "height", "scale", "hover", "active", "toggle"],
        "ui.render" => &[
            "ui",
            "theme",
            "out",
            "width",
            "height",
            "scale",
            "debug",
            "hover",
            "active",
            "toggle",
            "states",
            "time",
            "backdrop",
            "scene-project",
            "scene-snapshot",
            "scene-profile",
        ],
        "ui.diff_mockup" | "ui.diff-mockup" => &["actual", "reference", "out"],
        "ui.simulate" => &[
            "ui",
            "theme",
            "script",
            "out",
            "width",
            "height",
            "scale",
            "debug",
            "backdrop",
        ],
        "scene.replace" => &["project", "scene-id", "source-file", "expect-sha256"],
        "replay" => &["trace"],
        _ => bail!("未知命令 {command}"),
    };
    for key in params.keys() {
        ensure!(accepted.contains(&key.as_str()), "未知参数 {key}");
    }
    if CHECK_ONLY.load(std::sync::atomic::Ordering::Relaxed) {
        // agf --check-args: command and option names are valid; stop before any work.
        return Ok(json!({"ok": true, "command": command, "params": params.keys().collect::<Vec<_>>()}));
    }
    match command {
        "doctor" => crate::doctor::report(),
        "bench" => {
            let case = required("case")?;
            if case == "bench_sync" {
                crate::bench::sync(path("project")?, path("out")?)
            } else {
                #[cfg(feature = "graphics")]
                {
                    let _ = agf_assets::Project::load(path("project")?)?;
                    match params.get("surface").map(String::as_str) {
                        Some("offscreen") if case == "bench_session" => {
                            agf_client::bench::offscreen_session(path("out")?)
                        }
                        Some("window") | None => agf_client::bench::run(case, path("out")?),
                        _ => bail!("unsupported surface for benchmark"),
                    }
                }
                #[cfg(not(feature = "graphics"))]
                {
                    bail!("GPU_UNAVAILABLE: CPU-only tool build")
                }
            }
        }
        "test.plan" => crate::plan::select(path("changed-files")?),
        "project.init" => {
            ensure!(required("template")? == "map-rpg", "不支持的项目模板");
            let dir = path("path")?;
            agf_assets::project::initialize(dir)?;
            Ok(json!({"project":dir.join("project.agf.json")}))
        }
        "project.check" => {
            let p = agf_assets::Project::load(path("project")?)?;
            Ok(
                json!({"project_id":p.config["project_id"],"content":p.lock,"scenes":p.scenes.keys().collect::<Vec<_>>()}),
            )
        }
        #[cfg(feature = "graphics")]
        "package" => crate::package::assemble(
            path("project")?,
            required("target")?,
            path("out")?,
            params
                .get("edition")
                .map(String::as_str)
                .unwrap_or("player"),
        ),
        #[cfg(not(feature = "graphics"))]
        "capture" | "asset.preview" | "package" | "ui.render" | "ui.simulate" => {
            bail!("GPU_UNAVAILABLE: CPU-only tool build")
        }
        #[cfg(feature = "graphics")]
        "capture" | "asset.preview" => {
            let profile = required("profile")?;
            let mode = match profile {
                "2d" => agf_core::Mode::Map,
                "3d" => agf_core::Mode::Diorama,
                _ => bail!("未知 profile {profile}"),
            };
            let quality = params
                .get("render-profile")
                .map(String::as_str)
                .unwrap_or("reference_v1");
            ensure!(
                matches!(quality, "reference_v1" | "standard_v1"),
                "unsupported render profile {quality}"
            );
            let reference = match params
                .get("execution-path")
                .map(String::as_str)
                .unwrap_or("reference")
            {
                "reference" => true,
                "optimized" => false,
                _ => bail!("未知执行路径"),
            };
            let args = agf_client::capture::Settings {
                mode,
                profile,
                render_profile: quality,
                reference,
                tick: params
                    .get("tick")
                    .map(|v| v.parse())
                    .transpose()?
                    .unwrap_or(0),
                seed: params
                    .get("seed")
                    .map(|v| v.parse())
                    .transpose()?
                    .unwrap_or(0),
            };
            let project = agf_assets::Project::load(path("project")?)?;
            let out = path("out")?;
            let parent = out
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            std::fs::create_dir_all(parent)?;
            ensure!(
                !out.exists() || (out.is_dir() && out.read_dir()?.next().is_none()),
                "output directory conflict"
            );
            let temp = tempfile::tempdir_in(parent)?;
            let report = if command == "capture" {
                agf_client::capture::scene(
                    project,
                    path("snapshot")?,
                    required("camera")?,
                    temp.path(),
                    &args,
                )?
            } else {
                agf_client::capture::preview(&project, required("asset-id")?, temp.path(), &args)?
            };
            // Readback done: free the shared GPU ticket before moving files and writing the report.
            agf_client::gpu_ticket::release();
            if out.exists() {
                std::fs::remove_dir(out)?;
            }
            std::fs::rename(temp.path(), out)?;
            Ok(report)
        }
        "asset.inspect" => agf_assets::inspect::source(path("source")?),
        "asset.import" => {
            agf_assets::project::import(path("project")?, path("source")?, path("entry")?)
        }
        "asset.build" => agf_assets::recipe::build(path("project")?, path("recipe")?),
        "asset.lint" => {
            agf_assets::project::lint(path("project")?, params.get("asset-id").map(String::as_str))
        }
        "asset.cook" => {
            agf_assets::cook::publish(path("project")?, params.get("asset-id").map(String::as_str))
        }
        "asset.defringe" => agf_assets::ui_tools::defringe(
            path("source")?,
            path("out")?,
            params.get("trim").is_some_and(|v| v == "true" || v == "1"),
        ),
        "asset.slice_sheet" | "asset.slice-sheet" => agf_assets::ui_tools::slice_sheet(
            path("source")?,
            path("out")?,
            params.get("mode").map(String::as_str).unwrap_or("components"),
            params.get("cols").map(|v| v.parse()).transpose()?,
            params.get("rows").map(|v| v.parse()).transpose()?,
            params
                .get("min-area")
                .map(|v| v.parse())
                .transpose()?
                .unwrap_or(16),
        ),
        "asset.infer_9slice" | "asset.infer-9slice" => agf_assets::ui_tools::infer_9slice(
            path("source")?,
            params.get("out").map(Path::new),
        ),
        "theme.extract_palette" | "theme.extract-palette" => {
            agf_assets::ui_tools::extract_palette(path("source")?, params.get("out").map(Path::new))
        }
        "ui.diff_mockup" | "ui.diff-mockup" => {
            agf_assets::ui_tools::diff_mockup(path("actual")?, path("reference")?, path("out")?)
        }
        "ui.inspect" => {
            let mut engine =
                rge_ui::UiEngine::load_files(path("ui")?, params.get("theme").map(Path::new))?;
            let w: f32 = params
                .get("width")
                .map(|v| v.parse())
                .transpose()?
                .unwrap_or(engine.doc.design_size[0] as f32);
            let h: f32 = params
                .get("height")
                .map(|v| v.parse())
                .transpose()?
                .unwrap_or(engine.doc.design_size[1] as f32);
            let scale: f32 = params
                .get("scale")
                .map(|v| v.parse())
                .transpose()?
                .unwrap_or(2.0);
            engine.state.hovered = params.get("hover").cloned();
            engine.state.active = params.get("active").cloned();
            if let Some(toggles) = params.get("toggle") {
                for target in toggles.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                    let def = engine
                        .doc
                        .root
                        .find(target)
                        .and_then(|n| n.visible)
                        .unwrap_or(true);
                    engine.state.toggle_visibility(target, def);
                }
            }
            let (_, report) = engine.frame([w, h], scale, rge_ui::DebugOverlay::default());
            Ok(serde_json::to_value(report)?)
        }
        #[cfg(feature = "graphics")]
        "ui.render" | "ui.simulate" => {
            let opts = agf_client::ui_host::UiRenderOptions {
                width: params.get("width").map(|v| v.parse()).transpose()?,
                height: params.get("height").map(|v| v.parse()).transpose()?,
                scale: params
                    .get("scale")
                    .map(|v| v.parse())
                    .transpose()?
                    .unwrap_or(2.0),
                debug: params
                    .get("debug")
                    .map(|s| rge_ui::DebugOverlay::parse(s))
                    .unwrap_or_default(),
                hover: params.get("hover").cloned(),
                active: params.get("active").cloned(),
                toggle: params
                    .get("toggle")
                    .map(|s| {
                        s.split(',')
                            .map(str::trim)
                            .filter(|v| !v.is_empty())
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default(),
                states: params
                    .get("states")
                    .map(|s| {
                        s.split(',')
                            .map(str::trim)
                            .filter(|v| !v.is_empty())
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default(),
                time_secs: params
                    .get("time")
                    .map(|v| v.parse())
                    .transpose()?
                    .unwrap_or(0.0),
                backdrop: params.get("backdrop").map(std::path::PathBuf::from),
                scene_project: params.get("scene-project").map(std::path::PathBuf::from),
                scene_snapshot: params.get("scene-snapshot").map(std::path::PathBuf::from),
                scene_profile: match params.get("scene-profile").map(String::as_str) {
                    Some("2d") => agf_core::Mode::Map,
                    Some("3d") | None => agf_core::Mode::Diorama,
                    Some(other) => bail!("未知 scene-profile {other}"),
                },
            };
            if command == "ui.render" {
                agf_client::ui_host::render_offscreen(
                    path("ui")?,
                    params.get("theme").map(Path::new),
                    path("out")?,
                    &opts,
                )
            } else {
                agf_client::ui_host::simulate_offscreen(
                    path("ui")?,
                    params.get("theme").map(Path::new),
                    path("script")?,
                    path("out")?,
                    &opts,
                )
            }
        }
        "scene.replace" => agf_assets::project::replace_scene(
            path("project")?,
            required("scene-id")?,
            path("source-file")?,
            required("expect-sha256")?,
        ),
        "replay" => {
            let mut replica = agf_core::replay::Replica::default();
            for (i, line) in std::fs::read_to_string(path("trace")?)?.lines().enumerate() {
                replica
                    .apply(agf_protocol::Envelope::decode(line)?)
                    .with_context(|| format!("event {}", i + 1))?;
            }
            Ok(json!({"state":replica.inspect()}))
        }
        _ => unreachable!(),
    }
}

fn report(command: &str, result: Result<Value>) -> (Value, i32) {
    let mut out = json!({"schema_version":"agf-tool/0.1","command":command,"ok":result.is_ok(),"errors":[],"warnings":[],"artifacts":[],"metrics":{}});
    match result {
        Ok(Value::Object(fields))
            if command == "bench" && fields.get("passed") == Some(&Value::Bool(false)) =>
        {
            out.as_object_mut().unwrap().extend(fields);
            out["ok"] = json!(false);
            out["errors"] = json!([{"code":"BENCH_BUDGET_EXCEEDED","message":"实测结果超出当前负载预算","retryable":false}]);
            (out, 7)
        }
        Ok(Value::Object(fields)) => {
            out.as_object_mut().unwrap().extend(fields);
            (out, 0)
        }
        Ok(_) => unreachable!(),
        Err(err) => {
            let message = format!("{err:#}");
            let (status, code) = if message.contains("GPU_UNAVAILABLE") {
                (5, "GPU_UNAVAILABLE")
            } else if err.chain().any(|e| {
                e.downcast_ref::<std::io::Error>()
                    .is_some_and(|v| v.kind() == std::io::ErrorKind::NotFound)
            }) || message.contains("unknown asset")
            {
                (3, "ASSET_NOT_FOUND")
            } else if message.contains("conflict") || message.contains("hash mismatch") {
                (6, "CONTENT_CONFLICT")
            } else if message.contains("unsupported") {
                (2, "UNSUPPORTED_ASSET_FEATURE")
            } else {
                (2, "SCHEMA_INVALID")
            };
            out["errors"] = json!([{"code":code,"message":message,"retryable":false}]);
            (out, status)
        }
    }
}

pub fn cli(args: &[String]) -> (Value, i32) {
    let n = args
        .iter()
        .position(|v| v.starts_with("--"))
        .unwrap_or(args.len());
    let cmd = args[..n].join(".");
    let parsed = (|| {
        let mut params = Params::new();
        let mut rest = args[n..].iter();
        while let Some(flag) = rest.next() {
            if flag == "--json" {
                continue;
            }
            let key = flag.strip_prefix("--").context("参数必须使用 --name")?;
            let val = rest.next().with_context(|| format!("参数缺少值 {key}"))?;
            ensure!(
                params.insert(key.to_owned(), val.clone()).is_none(),
                "重复参数 {key}"
            );
        }
        dispatch(&cmd, &params)
    })();
    report(&cmd, parsed)
}

pub fn stdio() -> Result<()> {
    let mut stdout = std::io::stdout().lock();
    #[cfg(feature = "graphics")]
    let mut resident = agf_client::resident_session::ResidentSession::new();
    for input in std::io::stdin().lock().lines() {
        let mut command = String::new();
        let result = (|| {
            let mut req: Map<String, Value> = serde_json::from_str(&input?)?;
            command = req
                .remove("command")
                .and_then(|v| v.as_str().map(str::to_owned))
                .context("缺少 command")?;
            let raw_params = req.remove("params").unwrap_or(json!({}));
            ensure!(req.is_empty(), "未知请求字段");
            #[cfg(feature = "graphics")]
            if matches!(
                command.as_str(),
                "load_world"
                    | "world.load"
                    | "set"
                    | "world.set"
                    | "reload"
                    | "world.reload"
                    | "world.capture"
                    | "status"
                    | "world.status"
                    | "release_gpu"
                    | "world.release_gpu"
                    | "session.ping"
            ) {
                return resident.dispatch(&command, &raw_params);
            }
            let params: Params = serde_json::from_value(raw_params)?;
            #[cfg(feature = "test-tools")]
            if matches!(
                command.as_str(),
                "test.run" | "test.replay" | "test.baseline.propose" | "test.baseline.accept"
            ) {
                let mut args: Vec<String> = command.split('.').map(str::to_owned).collect();
                for (key, value) in &params {
                    args.push(format!("--{key}"));
                    args.push(String::clone(value));
                }
                let (mut data, code) =
                    crate::test_command(&args)?.context("missing test command")?;
                data["exit_code"] = json!(code);
                return Ok(data);
            }
            dispatch(&command, &params)
        })();
        let (mut reply, status) = match result {
            Ok(data) if data.get("exit_code").is_some() => {
                let code = data["exit_code"].as_i64().unwrap_or(8) as i32;
                (data, code)
            }
            other => report(&command, other),
        };
        reply["exit_code"] = json!(status);
        serde_json::to_writer(&mut stdout, &reply)?;
        writeln!(stdout)?;
        stdout.flush()?;
    }
    Ok(())
}
