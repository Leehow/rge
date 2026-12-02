mod asset_lint;
mod assets;
mod pack;
mod bench;
mod blender;
#[cfg(feature = "graphics")]
mod blender_reference;
#[cfg(feature = "graphics")]
mod arch_cmd;
mod compound_cmd;
#[cfg(feature = "graphics")]
mod world_ground;
mod doctor;
#[cfg(feature = "graphics")]
mod mcp;
#[cfg(feature = "graphics")]
mod anim;
mod package;
mod plan;
mod service;
mod check_args;
use agf_core::replay::Replica;
use anyhow::{Context, Result};

#[cfg(feature = "bench-alloc")]
#[global_allocator]
static GLOBAL_ALLOC: agf_core::perf::CountingAllocator = agf_core::perf::CountingAllocator;

fn main() -> Result<()> {
    agf_core::timing::init();
    agf_assets::use_source_checkout(env!("CARGO_MANIFEST_DIR"));
    agf_core::build_stamp::set(env!("AGF_BUILD_COMMIT"), env!("AGF_BUILD_TREE"), env!("AGF_BUILD_DIRTY"));
    let mut args: Vec<_> = std::env::args().skip(1).collect();
    // `--timing` (anywhere): print start-up spans to stderr as they close (docs/09 §tooling).
    if let Some(i) = args.iter().position(|a| a == "--timing") {
        args.remove(i);
        agf_core::timing::set_echo(true);
    }
    // `--backend dx12|vulkan` (anywhere): select graphics backend (default: dx12 on Windows,
    // vulkan on Linux, metal on macOS).
    if let Some(i) = args.iter().position(|a| a == "--backend") {
        anyhow::ensure!(i + 1 < args.len(), "--backend needs dx12|vulkan");
        let v = args.remove(i + 1);
        args.remove(i);
        let norm = v.trim().to_ascii_lowercase();
        anyhow::ensure!(
            matches!(norm.as_str(), "dx12" | "d3d12" | "vulkan" | "vk" | "metal" | "gl"),
            "--backend must be dx12 or vulkan (got `{v}`)"
        );
        // SAFETY: single-threaded at this point (before any GPU or worker thread starts).
        unsafe { std::env::set_var("WGPU_BACKEND", norm) };
    }
    // `--pipeline-cache on|off|DIR` (anywhere): opt-in Vulkan wgpu::PipelineCache (default: off).
    if let Some(i) = args.iter().position(|a| a == "--pipeline-cache") {
        anyhow::ensure!(i + 1 < args.len(), "--pipeline-cache needs on|off|DIR");
        let v = args.remove(i + 1);
        args.remove(i);
        // SAFETY: single-threaded at this point (before any GPU or worker thread starts).
        unsafe { std::env::set_var("AGF_PIPELINE_CACHE", v) };
    }
    // `--dx12-compiler fxc|dxc|auto` (anywhere): A/B the DX12 shader compiler (default: DXC when
    // found, agf_render::instance).
    if let Some(i) = args.iter().position(|a| a == "--dx12-compiler") {
        anyhow::ensure!(i + 1 < args.len(), "--dx12-compiler needs fxc|dxc|auto");
        let v = args.remove(i + 1);
        args.remove(i);
        // SAFETY: single-threaded at this point (before any GPU or worker thread starts).
        unsafe { std::env::set_var("WGPU_DX12_COMPILER", v) };
    }
    // `--module-library <path list>` (anywhere): extra `rge-model-library` directories searched
    // before AGF_MODULE_LIBRARY / AGF_GENERATED_LIBRARY (e.g. a Blender-built rock kit), for lanes
    // that cannot set the environment. Stripped before --check-args; scene-gate itself has no such flag.
    if let Some(i) = args.iter().position(|a| a == "--module-library") {
        anyhow::ensure!(i + 1 < args.len(), "--module-library needs a path list");
        let v = args.remove(i + 1);
        args.remove(i);
        let mut dirs: Vec<std::path::PathBuf> = std::env::split_paths(&v).collect();
        if let Some(rest) = std::env::var_os("AGF_MODULE_LIBRARY")
            .or_else(|| std::env::var_os("AGF_GENERATED_LIBRARY"))
        {
            dirs.extend(std::env::split_paths(&rest));
        }
        let joined = std::env::join_paths(dirs)?;
        // SAFETY: single-threaded at this point (before any GPU or worker thread starts).
        unsafe { std::env::set_var("AGF_MODULE_LIBRARY", joined) };
    }
    if args.first().is_some_and(|a| a == "--check-args-version") {
        println!("1");
        return Ok(());
    }
    if args.first().is_some_and(|a| a == "--check-args")
        || std::env::var("AGF_CHECK_ARGS").is_ok_and(|v| v == "1")
    {
        let rest: Vec<String> = args.iter().filter(|a| *a != "--check-args").cloned().collect();
        match check_args::run(&rest) {
            Ok(v) => {
                println!("{v}");
                return Ok(());
            }
            Err(e) => {
                eprintln!("agf --check-args: {e:#}");
                std::process::exit(2);
            }
        }
    }
    if args.first().is_some_and(|a| a == "--gpu-hooks-version") {
        // Lanes probe this before setting AGF_GPU_TICKET_CMD (late GPU acquire / early release, gpu_ticket).
        println!("1");
        return Ok(());
    }
    if args.first().is_some_and(|a| a == "--session-protocol-version") {
        // Lanes probe this before driving a resident session (ARCH-M1b: scene_gate + GPU-queue yield).
        println!("2");
        return Ok(());
    }
    if args.first().is_some_and(|a| a == "--build-info") {
        #[allow(unused_mut)]
        let mut stamp = agf_core::build_stamp::json();
        // The DX12 shader compiler this binary would use here (DXC next to the exe or from a
        // Windows SDK, else FXC): a compiler change is an execution-path change (docs/08 §10).
        #[cfg(feature = "graphics")]
        if let Some(o) = stamp.as_object_mut() {
            o.insert("backend".into(), agf_client::planned_backend_tag().into());
            o.insert("dx12_shader_compiler".into(), agf_client::startup::dx12_shader_compiler_planned().into());
            o.insert("pipeline_cache_default".into(), "off".into());
        }
        println!("{stamp}");
        return Ok(());
    }
    #[cfg(feature = "test-tools")]
    if let [cmd, name, w, h, seed, profile @ ..] = args.as_slice()
        && cmd == "--fixture-provider"
    {
        return agf_testkit::provider(
            name,
            w.parse()?,
            h.parse()?,
            seed.parse()?,
            profile.first().map(String::as_str).unwrap_or("2d"),
        );
    }
    #[cfg(feature = "test-tools")]
    if let Some((result, code)) = test_command(&args)? {
        println!("{result}");
        std::process::exit(code)
    }
    if args.first().is_some_and(|v| v == "run") {
        let exe = std::env::var_os("AGF_CLIENT_BIN")
            .map(std::path::PathBuf::from)
            .unwrap_or(
                std::env::current_exe()?
                    .with_file_name(format!("agf-client{}", std::env::consts::EXE_SUFFIX)),
            );
        let json = args.iter().any(|s| s == "--json");
        let mut launch = std::process::Command::new(&exe);
        launch.args(args[1..].iter().filter(|s| s.as_str() != "--json"));
        let mut child = launch.spawn().with_context(|| {
            format!(
                "start {} (build or install agf-client alongside agf)",
                exe.display()
            )
        })?;
        if json {
            println!(
                "{}",
                serde_json::json!({"kind":"started","command":"run","pid":child.id()})
            );
        }
        let status = child.wait()?;
        if json {
            println!(
                "{}",
                serde_json::json!({"kind":"exited","command":"run","exit_code":status.code(),"ok":status.success()})
            );
        }
        std::process::exit(status.code().unwrap_or(8));
    }
    match args.as_slice() {
        #[cfg(feature = "graphics")]
        [a] if a == "mcp" => return mcp::serve_stdio(),
        #[cfg(feature = "graphics")]
        [a, rest @ ..] if a == "session" => return run_session(rest),
        #[cfg(feature = "graphics")]
        [a, rest @ ..] if a == "scene-gate" => {
            let report = run_scene_gate_cli(rest)?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        #[cfg(feature = "graphics")]
        [a, rest @ ..] if a == "shot" => {
            let report = agf_client::shot_search::run(rest)?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        #[cfg(feature = "graphics")]
        [a, rest @ ..] if a == "world-ground" => {
            let report = world_ground::run(rest)?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        #[cfg(feature = "graphics")]
        [a, rest @ ..] if a == "compound" => {
            let report = compound_cmd::run(rest)?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        [a, rest @ ..] if a == "arch" => {
            let report = arch_cmd::run(rest)?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        #[cfg(feature = "graphics")]
        [a, rest @ ..] if a == "capture" => {
            let mut report = agf_client::cinematic::run(rest)?;
            // No ffmpeg on PATH: encode with Blender's bundled FFmpeg (job `encode-video`).
            if report["mp4"].get("skipped").is_some()
                && let (Some(frames), Some(mp4)) = (report["frames_dir"].as_str(), report["mp4_target"].as_str())
            {
                let fps = report["fps"].as_f64().unwrap_or(30.0);
                report["mp4"] = match blender::encode_frames(std::path::Path::new(frames), "*.jpg", fps, std::path::Path::new(mp4)) {
                    Ok(run) => serde_json::json!({"file": std::path::Path::new(mp4).file_name().map(|f| f.to_string_lossy().into_owned()),
                        "encoder": format!("Blender {} bundled FFmpeg (job encode-video)", run["tool"]["version"].as_str().unwrap_or("?")),
                        "cache": run["cache"]}),
                    Err(e) => serde_json::json!({"skipped": format!("ffmpeg not on PATH; {e:#}; frames only")}),
                };
            }
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        #[cfg(feature = "graphics")]
        [a, rest @ ..]
            if a == "bench"
                && rest
                    .iter()
                    .any(|x| x == "--scene" || x == "--list-scenes") =>
        {
            let report = agf_client::perf_bench::run(rest)?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        #[cfg(feature = "graphics")]
        [a, rest @ ..] if a == "play" => {
            let report = agf_client::play::run(rest)?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        #[cfg(feature = "graphics")]
        [a, rest @ ..] if a == "tactical" => {
            let report = agf_client::tactical::run(rest)?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        #[cfg(feature = "graphics")]
        [a, rest @ ..] if a == "kit-sheet" => {
            let report = agf_client::kit_sheet::run(rest)?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        #[cfg(feature = "graphics")]
        [a, rest @ ..] if a == "tree-sheet" => {
            let report = agf_client::tree_sheet::run(rest)?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        [a, rest @ ..] if a == "pack" => {
            let (report, code) = pack::cli(rest);
            println!("{}", serde_json::to_string_pretty(&report)?);
            std::process::exit(code);
        }
        #[cfg(feature = "graphics")]
        [a, rest @ ..] if a == "demo" => {
            let (report, code) = pack::demo(rest);
            println!("{}", serde_json::to_string_pretty(&report)?);
            std::process::exit(code);
        }
        [a, rest @ ..] if a == "blender" => {
            let (report, code) = blender_cli(rest);
            println!("{}", serde_json::to_string_pretty(&report)?);
            std::process::exit(code);
        }
        [a, rest @ ..] if a == "assets" => {
            let (report, code) = assets::cli(rest);
            println!("{}", serde_json::to_string_pretty(&report)?);
            std::process::exit(code);
        }
        [a, rest @ ..] if a == "asset-lint" => {
            let (report, code) = asset_lint::cli(rest);
            println!("{}", serde_json::to_string_pretty(&report)?);
            std::process::exit(code);
        }
        [a, rest @ ..] if a == "anim" => {
            let report = anim::run(rest)?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        [a, b] if a == "agent" && b == "stdio" => return service::stdio(),
        [cmd, path] if cmd == "inspect-trace" => {
            let mut replica = Replica::default();
            for (i, line) in std::fs::read_to_string(path)?.lines().enumerate() {
                replica
                    .apply(agf_protocol::Envelope::decode(line)?)
                    .with_context(|| format!("event {}", i + 1))?;
            }
            println!("{}", serde_json::to_string_pretty(&replica.inspect())?);
        }
        [cmd, path] if cmd == "inspect-scene" => {
            let map = agf_assets::Map::decode(&std::fs::read(path)?)?;
            println!(
                "{}",
                serde_json::json!({"scene_id":map.id,"bounds":map.bounds})
            );
        }
        _ => {
            let (report, code) = service::cli(&args);
            println!("{report}");
            std::process::exit(code);
        }
    }
    #[cfg(feature = "graphics")]
    agf_client::gpu_ticket::release();
    Ok(())
}

#[cfg(feature = "graphics")]
fn run_scene_gate_cli(args: &[String]) -> Result<serde_json::Value> {
    let mut session_addr: Option<String> = std::env::var("AGF_RESIDENT_SESSION")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    let mut prebuilt_id: Option<String> = std::env::var("AGF_PREBUILT_ID")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    let mut forwarded: Vec<String> = Vec::with_capacity(args.len());
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--session" | "--resident-session" => {
                session_addr = Some(
                    it.next()
                        .cloned()
                        .with_context(|| format!("agf scene-gate: `{arg}` needs a value"))?,
                );
            }
            "--prebuilt-id" => {
                prebuilt_id = Some(
                    it.next()
                        .cloned()
                        .with_context(|| "agf scene-gate: `--prebuilt-id` needs a value")?,
                );
            }
            _ => forwarded.push(arg.clone()),
        }
    }
    let Some(addr) = session_addr else {
        return agf_client::scene_gate::run(&forwarded);
    };
    let save_png = std::env::var("AGF_CAPTURE_PNG").is_ok_and(|v| v == "1");
    let mut params = serde_json::json!({
        "resident": true,
        "args": forwarded,
        "png": save_png,
    });
    if let Some(pid) = prebuilt_id {
        params["prebuilt_id"] = serde_json::json!(pid);
    }
    let payload = serde_json::json!({
        "command": "scene_gate",
        "params": params,
    });
    let reply = agf_client::resident_session::send_tcp_request(
        &addr,
        &serde_json::to_string(&payload)?,
    )?;
    if let Some(diags) = reply["diagnostics"].as_array() {
        for d in diags.iter().filter_map(serde_json::Value::as_str) {
            eprintln!("scene-gate: world: {d}");
        }
    }
    if reply["ok"].as_bool() != Some(true) {
        let err = reply["error"]
            .as_str()
            .unwrap_or("resident scene_gate request failed");
        anyhow::bail!("resident session ({addr}): {err}");
    }
    Ok(reply["report"].clone())
}

#[cfg(feature = "graphics")]
fn run_session(args: &[String]) -> Result<()> {
    use agf_client::resident_session::{ResidentConfig, ResidentSession};
    use std::{path::PathBuf, time::Duration};
    let mut listen: Option<String> = None;
    let mut send: Option<(String, String)> = None;
    let mut idle_drop_s: Option<u64> = None;
    let mut idle_release_gpu_s: Option<u64> = None;
    let mut idle_exit_s: Option<u64> = None;
    let mut hold_gpu_ticket = std::env::var("AGF_SESSION_HOLD_GPU_TICKET")
        .is_ok_and(|v| matches!(v.trim(), "1" | "true" | "yes"));
    let mut shader_dir: Option<PathBuf> = None;
    let mut backend: Option<String> = None;
    let mut preload_world: Option<PathBuf> = None;
    let mut prebuilt_id: Option<String> = None;
    let mut gpu_queue_dir: Option<PathBuf> = None;
    let mut gpu_job_id: Option<String> = None;
    let mut yield_signal_file: Option<PathBuf> = None;
    let mut gpu_token_file: Option<PathBuf> = None;
    let mut ready_file: Option<PathBuf> = None;
    let mut gpu_poll_ms: Option<u64> = None;

    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut next = || {
            it.next()
                .cloned()
                .with_context(|| format!("agf session: `{arg}` needs a value"))
        };
        match arg.as_str() {
            "--listen" => listen = Some(next()?),
            "--send" => {
                let addr = next()?;
                let payload = next()?;
                send = Some((addr, payload));
            }
            "--idle-drop-s" => idle_drop_s = Some(next()?.parse()?),
            "--hold-gpu-ticket" => hold_gpu_ticket = true,
            "--no-hold-gpu-ticket" => hold_gpu_ticket = false,
            "--idle-release-gpu-s" => {
                hold_gpu_ticket = true;
                idle_release_gpu_s = Some(next()?.parse()?);
            }
            "--idle-exit-s" => idle_exit_s = Some(next()?.parse()?),
            "--shader-dir" => shader_dir = Some(PathBuf::from(next()?)),
            "--backend" => {
                let b = next()?;
                let norm = agf_client::normalize_backend_name(&b);
                anyhow::ensure!(
                    matches!(norm.as_str(), "dx12" | "vulkan" | "metal" | "gl"),
                    "agf session: unsupported --backend `{b}`"
                );
                // SAFETY: single-threaded before serving session commands or creating GPU devices.
                unsafe { std::env::set_var("WGPU_BACKEND", &norm) };
                backend = Some(norm);
            }
            "--world" => preload_world = Some(PathBuf::from(next()?)),
            "--prebuilt-id" => prebuilt_id = Some(next()?),
            "--gpu-queue-dir" => gpu_queue_dir = Some(PathBuf::from(next()?)),
            "--gpu-job-id" => gpu_job_id = Some(next()?),
            "--yield-signal-file" => yield_signal_file = Some(PathBuf::from(next()?)),
            "--gpu-token-file" => gpu_token_file = Some(PathBuf::from(next()?)),
            "--ready-file" => ready_file = Some(PathBuf::from(next()?)),
            "--gpu-poll-ms" => gpu_poll_ms = Some(next()?.parse()?),
            other => anyhow::bail!(
                "unknown session argument `{other}` (usage: agf session [--listen 127.0.0.1:PORT] [--hold-gpu-ticket] [--idle-release-gpu-s N] [--idle-drop-s N] [--idle-exit-s N] [--gpu-queue-dir DIR] [--gpu-job-id ID] [--yield-signal-file PATH] [--gpu-token-file PATH] [--gpu-poll-ms MS] [--world PATH] [--prebuilt-id ID] [--ready-file PATH] [--shader-dir DIR] [--backend dx12|vulkan] | agf session --send ADDR JSON)"
            ),
        }
    }
    if let Some((addr, payload)) = send {
        let reply = agf_client::resident_session::send_tcp_request(&addr, &payload)?;
        println!("{}", serde_json::to_string_pretty(&reply)?);
        return Ok(());
    }

    let mut cfg = ResidentConfig::from_env();
    cfg.hold_gpu_ticket = hold_gpu_ticket;
    if let Some(id) = prebuilt_id {
        cfg.prebuilt_id = id;
    }
    if let Some(secs) = idle_release_gpu_s {
        cfg.idle_release_gpu = Some(Duration::from_secs(secs));
    } else if cfg.hold_gpu_ticket && cfg.idle_release_gpu.is_none() {
        cfg.idle_release_gpu = Some(Duration::from_secs(600));
    }
    if let Some(secs) = idle_drop_s {
        cfg.idle_release_gpu = Some(Duration::from_secs(secs));
    }
    if let Some(secs) = idle_exit_s {
        cfg.idle_exit = Some(Duration::from_secs(secs));
    }
    if let Some(dir) = gpu_queue_dir {
        cfg.gpu_queue_dir = Some(dir);
    }
    if let Some(job) = gpu_job_id {
        cfg.gpu_job_id = Some(job);
    }
    if let Some(f) = yield_signal_file {
        cfg.yield_signal_file = Some(f);
    }
    if let Some(f) = gpu_token_file {
        cfg.gpu_token_file = Some(f);
    }
    if let Some(f) = ready_file {
        cfg.ready_file = Some(f);
    }
    if let Some(ms) = gpu_poll_ms {
        cfg.poll_interval = Duration::from_millis(ms.max(50));
    }

    let mut session = ResidentSession::with_config(cfg)
        .with_backend(backend)
        .with_shader_dir(shader_dir);
    if let Some(world_path) = preload_world {
        session.load_world(&serde_json::json!({
            "path": world_path.display().to_string(),
        }))?;
    }
    match listen {
        Some(addr) => agf_client::resident_session::serve_tcp(&addr, session),
        None => agf_client::resident_session::serve_stdio(session),
    }
}

#[cfg(feature = "test-tools")]
fn test_command(args: &[String]) -> Result<Option<(serde_json::Value, i32)>> {
    use serde_json::{Value, json};
    use std::process::{Command, Stdio};
    if args.first().is_none_or(|s| s != "test") {
        return Ok(None);
    }
    let base = agf_assets::tools_root().join("crates/agf-testkit");
    let mut cmd =
        Command::new(std::env::var_os("AGF_TEST_PYTHON").unwrap_or_else(|| "python3".into()));
    cmd.env("PYTHONUTF8", "1").env("PYTHONIOENCODING", "utf-8");
    match args.get(1).map(String::as_str) {
        Some("run" | "replay") => {
            cmd.arg(base.join("runner.py"))
                .arg("--owner-stdin")
                .arg("--operation")
                .arg(&args[1])
                .arg("--engine")
                .arg(std::env::current_exe()?)
                .args(&args[2..]);
        }
        Some("baseline") => {
            cmd.arg(base.join("baseline.py")).args(&args[2..]);
        }
        _ => return Ok(None),
    }
    let command = if args[1] == "baseline" {
        format!(
            "test.baseline.{}",
            args.get(2).map(String::as_str).unwrap_or("unknown")
        )
    } else {
        format!("test.{}", args[1])
    };
    let launch = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let (mut result, code) = match launch {
        Ok(mut child) => {
            let owner = child.stdin.take();
            let output = child.wait_with_output()?;
            drop(owner);
            let code = output.status.code().unwrap_or(8);
            match serde_json::from_slice::<Value>(&output.stdout) {
                Ok(value) if value.is_object() => (value, code),
                _ => {
                    let message = String::from_utf8_lossy(&output.stderr);
                    let (code, label) = if message.contains("ModuleNotFoundError:") {
                        (3, "DEPENDENCY_MISSING")
                    } else if code == 2 {
                        (2, "INVALID_ARGUMENT")
                    } else {
                        (8, "TEST_TOOL_ERROR")
                    };
                    (
                        json!({"errors":[{"code":label,"message":message,"retryable":false}]}),
                        code,
                    )
                }
            }
        }
        Err(e) => {
            let missing = e.kind() == std::io::ErrorKind::NotFound;
            (
                json!({"errors":[{"code":if missing {"DEPENDENCY_MISSING"}else{"TEST_TOOL_ERROR"},"message":e.to_string(),"retryable":false}]}),
                if missing { 3 } else { 8 },
            )
        }
    };
    // The complete agf-test report remains in run.json. Keep the common
    // result fields available to callers that already consume CLI summaries.
    result.as_object_mut().unwrap().remove("kind");
    result["schema_version"] = json!("agf-tool/0.1");
    result["command"] = json!(command);
    result["ok"] = json!(code == 0);
    let fields = result.as_object_mut().unwrap();
    fields.entry("artifacts").or_insert(json!([]));
    fields.entry("warnings").or_insert(json!([]));
    fields.entry("metrics").or_insert(json!({}));
    if !fields.contains_key("errors") {
        let errors = if code == 0 {
            json!([])
        } else {
            let reason = fields
                .get("cases")
                .and_then(Value::as_array)
                .and_then(|cases| cases.iter().find_map(|c| c["reason"].as_str()))
                .unwrap_or("测试未通过");
            let label = match code {
                2 => "INVALID_EVIDENCE",
                3 => "DEPENDENCY_MISSING",
                5 => "GPU_UNAVAILABLE",
                6 => "CONTENT_CONFLICT",
                7 => "TEST_ASSERTION_FAILED",
                _ if reason.starts_with("CANCELLED") => "CANCELLED",
                _ => "TEST_TOOL_ERROR",
            };
            json!([{"code":label,"message":reason,"retryable":false}])
        };
        fields.insert("errors".into(), errors);
    }
    Ok(Some((result, code)))
}

/// `agf blender ...` (docs/12 §9): probe, the generic job runner, and reference-render.
fn blender_cli(args: &[String]) -> (serde_json::Value, i32) {
    use serde_json::json;
    let r: Result<serde_json::Value> = (|| {
        let Some(job) = args.first() else { return Ok(blender::usage()) };
        let flags = blender::parse_flags(&args[1..])?;
        if let Some(d) = &flags.jobs_dir {
            // SAFETY: set once at start-up, before any other thread exists.
            unsafe { std::env::set_var("AGF_BLENDER_JOBS", d) };
        }
        // Without a reachable Blender the engine keeps working; the job says what it needed.
        let host = || {
            blender::resolve_host(flags.blender.as_deref(), flags.host.as_deref()).with_context(|| {
                format!("job `{job}` needs Blender (capability offline_dcc = none); everything that does not use this job works without it")
            })
        };
        match job.as_str() {
            "probe" => Ok(blender::probe(host())),
            "install" => blender::install(&flags),
            "help" | "--help" => Ok(blender::usage()),
            #[cfg(feature = "graphics")]
            "reference-render" => blender_reference::run(&flags, host()),
            _ => {
                let mut spec = blender::load_spec(job, flags.spec.as_deref().context("--spec job.json required")?)?;
                for (n, p) in &flags.inputs {
                    spec.inputs.insert(n.clone(), p.clone());
                }
                let out = flags.out.clone().unwrap_or_else(|| std::path::PathBuf::from(format!("out/blender-{job}")));
                let opts = blender::RunOptions { any_version: flags.any_version, out, use_cache: !flags.no_cache, gpu_wait: std::time::Duration::from_secs(flags.gpu_wait_s), project: flags.project.clone() };
                blender::run_job(&host()?, &spec, &opts)
            }
        }
    })();
    match r {
        Ok(v) => {
            let ok = v.pointer("/capability/offline_dcc").is_none_or(|c| c != "none");
            (json!({"schema_version": "agf-tool/0.1", "command": format!("blender.{}", args.first().map(String::as_str).unwrap_or("")), "ok": ok, "result": v}), if ok { 0 } else { 6 })
        }
        Err(e) => (json!({"schema_version": "agf-tool/0.1", "command": "blender", "ok": false, "error": format!("{e:#}")}), 7),
    }
}
