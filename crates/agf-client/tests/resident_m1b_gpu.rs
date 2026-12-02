//! GPU acceptance suite for ARCH-M1b (resident data-lane sessions, immediate GPU yield when
//! another job waits in the GPU queue, automatic rebuild after yield, 0-px parity with fresh
//! `scene-gate`, <30 s second request, strict asset-fallback check, wgpu 30 PipelineCache DX12 probe,
//! alternating A->B->A world parity, `render.auto_exposure` resident vs fresh 0-px parity,
//! and material parity after an external ticket reclaim).
//!
//! Marked `#[ignore]` so `--no-gpu` CPU runs never touch the GPU. Run on leehowpc:
//!   cargo test -p agf-client --release --test resident_m1b_gpu -- --ignored --nocapture
//!
//! Set `AGF_M1B_EVIDENCE_DIR=<dir>` or `AGF_HOT_RELOAD_EVIDENCE_DIR=<dir>` to retain rendered
//! PNGs/JPEGs and JSON reports.
use agf_client::resident_session::{ResidentConfig, ResidentSession, send_tcp_request, serve_tcp};
use agf_core::{Camera, Mode, Placement, Scene, Shape};
use agf_render::{AutoExposure, Environment, Graphics, PostFx, Renderer};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    net::TcpListener,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// Serialize GPU tests in this binary if invoked without `--test-threads=1` (they configure
/// process-global `AGF_GPU_TICKET_CMD` and `AGF_CAPTURE_PNG`).
static GPU_TEST_LOCK: Mutex<()> = Mutex::new(());

fn resolve_evidence_dir(root: &Path, fallback: &Path) -> Result<PathBuf> {
    let raw = std::env::var("AGF_M1B_EVIDENCE_DIR")
        .ok()
        .filter(|d| !d.trim().is_empty())
        .or_else(|| {
            std::env::var("AGF_HOT_RELOAD_EVIDENCE_DIR")
                .ok()
                .filter(|d| !d.trim().is_empty())
        });
    match raw {
        Some(d) => {
            let p = PathBuf::from(d.trim());
            let p = if p.is_absolute() { p } else { root.join(p) };
            std::fs::create_dir_all(&p)?;
            Ok(p)
        }
        None => Ok(fallback.to_path_buf()),
    }
}

#[cfg(unix)]
fn mock_ticket_cmd(log_path: &Path) -> String {
    format!(
        "echo acquire >> '{l}'; echo ACQUIRED; cat > /dev/null; echo release >> '{l}'",
        l = log_path.display()
    )
}

#[cfg(windows)]
fn mock_ticket_cmd(log_path: &Path) -> String {
    format!(
        "(echo acquire>>\"{l}\") & echo ACQUIRED & more > nul & (echo release>>\"{l}\")",
        l = log_path.display()
    )
}

fn png_pixel_diff(a: &Path, b: &Path) -> Result<(u64, u64, u8, f64, String, String)> {
    let img_a = image::open(a)
        .with_context(|| format!("open {}", a.display()))?
        .to_rgb8();
    let img_b = image::open(b)
        .with_context(|| format!("open {}", b.display()))?
        .to_rgb8();
    ensure!(
        img_a.dimensions() == img_b.dimensions(),
        "dimension mismatch: {:?} vs {:?}",
        img_a.dimensions(),
        img_b.dimensions()
    );
    let mut changed_px = 0u64;
    let mut max_abs = 0u8;
    let mut sum_abs = 0u64;
    let raw_a = img_a.as_raw();
    let raw_b = img_b.as_raw();
    let total_px = (img_a.width() as u64) * (img_a.height() as u64);
    for (pa, pb) in raw_a.chunks_exact(3).zip(raw_b.chunks_exact(3)) {
        let dr = pa[0].abs_diff(pb[0]);
        let dg = pa[1].abs_diff(pb[1]);
        let db = pa[2].abs_diff(pb[2]);
        let m = dr.max(dg).max(db);
        if m > 0 {
            changed_px += 1;
            if m > max_abs {
                max_abs = m;
            }
            sum_abs += dr as u64 + dg as u64 + db as u64;
        }
    }
    let mean_abs = sum_abs as f64 / (total_px * 3).max(1) as f64;
    let sha_a = format!("{:x}", Sha256::digest(raw_a));
    let sha_b = format!("{:x}", Sha256::digest(raw_b));
    Ok((changed_px, total_px, max_abs, mean_abs, sha_a, sha_b))
}

#[test]
#[ignore = "GPU acceptance: run on leehowpc DX12"]
fn resident_reclaimed_ticket_material_edit_scene_gate_zero_px() -> Result<()> {
    let _serial = GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = tempfile::tempdir()?;
    let out = resolve_evidence_dir(&agf_assets::tools_root(), tmp.path())?.join("reclaim-material");
    let world = tmp.path().join("reclaim.world.json");
    // Use the same generated meshes whether or not the host has private packs.
    std::fs::write(
        tmp.path().join("asset-policy.json"),
        r#"{"schema":"rge-asset-policy/0.1","order":["procedural"]}"#,
    )?;
    std::fs::write(
        &world,
        serde_json::to_vec_pretty(&json!({
            "schema": "agf-world/0.1",
            "id": "resident-reclaim-material",
            "terrain": {
                "size_m": 256, "resolution": 65, "seed": 42,
                "base_height_m": 12, "water_level_m": 4
            },
            "scatter": [{
                "id": "test-pines",
                "source": {"generator": "tree", "params": {"species": "pine"}},
                "density_per_ha": 55, "region_m": [-28, -18, 28, 22],
                "constraints": {"min_distance_m": 5}
            }],
            "sky": {"preset": "day", "sun_elevation_deg": 35},
            "cameras": [
                {"name": "cam0", "eye": [0, null, 38], "target": [0, 14, 0], "fov_deg": 50}
            ]
        }))?,
    )?;

    use agf_render::gpu_ticket;
    struct RestoreTicketEnv(Option<std::ffi::OsString>);
    impl Drop for RestoreTicketEnv {
        fn drop(&mut self) {
            gpu_ticket::release();
            // SAFETY: GPU_TEST_LOCK serializes the tests that read/write this setting.
            unsafe {
                if let Some(previous) = &self.0 {
                    std::env::set_var(gpu_ticket::ENV, previous);
                } else {
                    std::env::remove_var(gpu_ticket::ENV);
                }
            }
        }
    }
    let _restore = RestoreTicketEnv(std::env::var_os(gpu_ticket::ENV));
    gpu_ticket::release();
    // SAFETY: same test lock as the existing ticket-helper tests.
    unsafe {
        std::env::set_var(
            gpu_ticket::ENV,
            mock_ticket_cmd(&tmp.path().join("ticket.log")),
        );
    }

    let render = |session: &mut ResidentSession, name: &str| -> Result<Value> {
        let reply = session.dispatch(
            "scene_gate",
            &json!({
                "world": world, "out": out.join(name), "only": "cam0", "size": [640, 360],
                "samples": 1, "warmup": 0, "png": true, "gi": false, "check_shaders": false,
                "reload_world": false
            }),
        )?;
        ensure!(reply["ok"] == true, "{name}: {reply}");
        let assets = &reply["report"]["world"]["asset_resolution"];
        let pine = assets["decisions"]
            .as_array()
            .and_then(|decisions| decisions.iter().find(|d| d["role"] == "tree:pine"))
            .with_context(|| format!("{name}: missing pine asset decision: {assets}"))?;
        ensure!(
            pine["source"] == "procedural" && pine["order"] == json!(["procedural"]),
            "{name}: expected a procedural-only pine decision: {pine}"
        );
        // The resolver can still report that there is no ready-made pine. Accept only
        // that exact decision's hint; don't suppress missing or uninstalled assets generally.
        let pine_hint = pine["missing"]
            .as_str()
            .filter(|hint| hint.starts_with("missing: tree:pine;"));
        let unexpected: Vec<_> = extract_fallback_hits(&reply)
            .into_iter()
            .filter(|d| Some(d.as_str()) != pine_hint)
            .collect();
        ensure!(
            unexpected.is_empty(),
            "{name}: unexpected asset fallback: {unexpected:?}"
        );
        Ok(reply)
    };
    let edit = |session: &mut ResidentSession, material: &Value, flush_gpu| -> Result<Value> {
        let reply = session.dispatch(
            "set",
            &json!({"material": material, "flush_gpu": flush_gpu}),
        )?;
        ensure!(reply["tier"] == "material_uniform", "{reply}");
        ensure!(
            reply["materials_updated"].as_u64().unwrap_or(0) > 0,
            "{reply}"
        );
        Ok(reply)
    };
    let load = |session: &mut ResidentSession| {
        session.dispatch("load_world", &json!({"path": world, "samples": 1}))
    };
    let first = json!({"object": "*", "base_rgb": [0.92, 0.22, 0.14]});
    let second = json!({"object": "*", "emissive": [0.08, 0.22, 0.5]});
    let mut resident = ResidentSession::with_config(ResidentConfig {
        hold_gpu_ticket: true,
        ..ResidentConfig::default()
    });
    load(&mut resident)?;
    edit(&mut resident, &first, false)?;
    let warm = render(&mut resident, "before_reclaim")?;
    assert_eq!(warm["renderer_active"], true);
    assert_eq!(warm["gpu_ticket_held"], true);

    // Reclaim only the mock helper started by this test; leave the resident renderer intact.
    let pid = gpu_ticket::helper_pid().context("warm render did not retain its helper")?;
    #[cfg(windows)]
    let killed = std::process::Command::new("taskkill")
        .args(["/pid", &pid.to_string(), "/t", "/f"])
        .output()?;
    #[cfg(not(windows))]
    let killed = std::process::Command::new("kill")
        .args(["-KILL", &pid.to_string()])
        .output()?;
    ensure!(
        killed.status.success(),
        "could not terminate test helper: {killed:?}"
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    while gpu_ticket::held() {
        ensure!(Instant::now() < deadline, "test helper did not exit");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        resident.dispatch("status", &json!({}))?["renderer_active"],
        true
    );

    // No idle poll between reclaim and flush: set must handle invalidation during acquisition.
    let updated = edit(&mut resident, &second, true)?;
    assert_eq!(
        updated["gpu_materials_flushed"], 0,
        "must not write to the stale renderer"
    );
    assert_eq!(
        updated["gpu_ticket_held"], true,
        "set must reacquire the ticket"
    );
    assert_eq!(
        resident.dispatch("status", &json!({}))?["renderer_active"],
        false
    );
    let recovered = render(&mut resident, "after_reclaim")?;
    assert_eq!(recovered["world_reused"], true);
    assert_eq!(recovered["rebuilt_after_yield"], true);
    assert_eq!(
        resident.dispatch("status", &json!({}))?["rebuilds_after_yield"],
        1
    );
    resident.release_gpu();

    // Apply the same final material values before the first GPU work of an independent session.
    let mut cold = ResidentSession::new();
    load(&mut cold)?;
    edit(&mut cold, &first, false)?;
    edit(&mut cold, &second, false)?;
    let cold_reply = render(&mut cold, "cold")?;
    assert_eq!(cold_reply["rebuilt_after_yield"], false);
    assert_eq!(recovered["backend"], cold_reply["backend"]);
    assert_eq!(cold_reply["gpu_ticket_held"], false);
    cold.release_gpu();

    let recovered_png = out.join("after_reclaim/cam0.png");
    let (edit_px, ..) = png_pixel_diff(&out.join("before_reclaim/cam0.png"), &recovered_png)?;
    let (changed, total, max, mean, recovered_sha, cold_sha) =
        png_pixel_diff(&recovered_png, &out.join("cold/cam0.png"))?;
    let result = json!({
        "backend": recovered["backend"],
        "recovered_vs_cold": {"changed_px": changed, "total_px": total, "max_abs": max, "mean_abs": mean},
        "recovered_sha256_rgb": recovered_sha, "cold_sha256_rgb": cold_sha,
        "before_vs_after_reclaim_changed_px": edit_px,
        "material_parts_matched": updated["materials_updated"],
        "rebuilt_after_yield": recovered["rebuilt_after_yield"],
    });
    std::fs::write(out.join("parity.json"), serde_json::to_vec_pretty(&result)?)?;
    eprintln!("resident reclaim scene_gate parity: {result}");
    assert_eq!(total, 640 * 360, "unexpected capture size");
    assert!(
        edit_px > 0,
        "the post-reclaim material edit must change visible pixels"
    );
    assert_eq!(
        changed, 0,
        "the rebuilt renderer must match the cold renderer: {result}"
    );
    Ok(())
}

fn has_asset_fallback(diag: &str) -> bool {
    let lower = diag.to_ascii_lowercase();
    lower.contains("not installed")
        || lower.contains("default role kept")
        || lower.contains("missing: prop:")
        || lower.contains("missing: tree:")
        || lower.contains("missing: rock:")
        || lower.contains("missing: grass:")
        || lower.contains("missing: pack:")
        || lower.contains("missing: role:")
}

fn wait_ready(addr: &str) -> Result<Value> {
    for _ in 0..100 {
        if let Ok(r) = send_tcp_request(addr, r#"{"command":"ping"}"#) {
            return Ok(r);
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    anyhow::bail!("resident TCP session at {addr} did not become ready")
}

#[test]
#[ignore = "GPU acceptance suite: run on a GPU host (leehowpc DX12)"]
fn arch_m1b_resident_session_parity_latency_yield_and_pipeline_cache() -> Result<()> {
    let _serial = GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let root = agf_assets::tools_root();
    let tmp = tempfile::tempdir()?;
    let out_dir = resolve_evidence_dir(&root, tmp.path())?;

    // 1. Probe wgpu 30 Features::PIPELINE_CACHE on the native backend (DX12 on Windows) without switching backends.
    let pc_probe = {
        let p = agf_render::probe_default_pipeline_cache()?;
        eprintln!("ARCH-M1b PipelineCache probe: {p:?}");
        json!({
            "adapter_name": p.adapter_name,
            "backend": p.backend,
            "driver": p.driver,
            "driver_info": p.driver_info,
            "feature_supported": p.feature_supported,
            "device_request_ok": p.device_request_ok,
            "note": p.note,
        })
    };

    // 2. Configure mock GPU ticket helper so we verify real child-process ticket acquire/hold/yield/reacquire.
    let ticket_log = tmp.path().join("gpu_ticket.log");
    let ticket_cmd = mock_ticket_cmd(&ticket_log);
    let qdir = tmp.path().join("gpu.lock.queue");
    std::fs::create_dir_all(&qdir)?;
    let ready_file = tmp.path().join("session.ready.json");
    // SAFETY: single-test integration binary.
    unsafe {
        std::env::set_var(agf_render::gpu_ticket::ENV, &ticket_cmd);
        std::env::set_var("AGF_CAPTURE_PNG", "1");
    }
    agf_render::gpu_ticket::release();

    // Zero-fallback full worlds on claude/realism-2:
    // - snow-monastery: scanned pack:vegetation pines, kit monastery, decals, weathering
    // - skyreach: volumetric clouds, temporal wgsl TAA, animated dragon rig (wyvern_rig_4k.glb)
    let world_monastery = root.join("examples/worlds/snow-monastery.world.json");
    let world_skyreach = root.join("examples/worlds/skyreach.world.json");

    // 3. Fresh process baseline via scene_gate::run (snow-monastery: monastery-close, monastery-kit).
    let fresh_sm_dir = out_dir.join("fresh_snow_monastery");
    let t_fresh_sm = Instant::now();
    let fresh_sm_args: Vec<String> = vec![
        "--world".into(),
        world_monastery.display().to_string(),
        "--only".into(),
        "monastery-close,monastery-kit".into(),
        "--size".into(),
        "1280x720".into(),
        "--samples".into(),
        "4".into(),
        "--no-ablation".into(),
        "--profile-frames".into(),
        "0".into(),
        "--out".into(),
        fresh_sm_dir.display().to_string(),
    ];
    let _fresh_sm_report = agf_client::scene_gate::run(&fresh_sm_args)?;
    let fresh_sm_s = t_fresh_sm.elapsed().as_secs_f64();
    assert!(
        !agf_render::gpu_ticket::held(),
        "fresh scene_gate::run must release GPU ticket on completion"
    );
    eprintln!("ARCH-M1b fresh snow-monastery (2 cams, 1280x720 4xMSAA): {fresh_sm_s:.3} s");

    // 4. Start resident TCP session with warm-hold (10 min idle release + immediate yield on gpu_queue_dir waiter).
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?.to_string();
    drop(listener);
    let stamp = agf_core::build_stamp::json();
    let commit = stamp["commit"].as_str().unwrap_or("unstamped");
    let prebuilt_id = format!("{}:default", &commit[..8.min(commit.len())]);
    let cfg = ResidentConfig {
        prebuilt_id: prebuilt_id.clone(),
        hold_gpu_ticket: true,
        idle_release_gpu: Some(Duration::from_secs(600)),
        gpu_queue_dir: Some(qdir.clone()),
        gpu_job_id: Some("job-arch-m1b-self".into()),
        yield_signal_file: None,
        gpu_token_file: None,
        poll_interval: Duration::from_millis(200),
        idle_exit: None,
        ready_file: Some(ready_file.clone()),
    };
    let addr_srv = addr.clone();
    let server = std::thread::spawn(move || serve_tcp(&addr_srv, ResidentSession::with_config(cfg)));
    let pong = wait_ready(&addr)?;
    assert_eq!(pong["pong"], true);
    assert_eq!(pong["hold_gpu_ticket"], true);
    assert!(ready_file.is_file());

    // 5. Resident Request 1 (cold world + cold renderer inside resident session).
    let res_sm1_dir = out_dir.join("resident_snow_monastery_req1");
    let req1 = json!({
        "command": "scene_gate",
        "params": {
            "resident": true,
            "prebuilt_id": prebuilt_id,
            "png": true,
            "args": [
                "--world", world_monastery.display().to_string(),
                "--only", "monastery-close,monastery-kit",
                "--size", "1280x720",
                "--samples", "4",
                "--no-ablation",
                "--profile-frames", "0",
                "--out", res_sm1_dir.display().to_string()
            ]
        }
    });
    let t_req1 = Instant::now();
    let rep1 = send_tcp_request(&addr, &serde_json::to_string(&req1)?)?;
    let req1_s = t_req1.elapsed().as_secs_f64();
    ensure!(rep1["ok"] == true, "req1 failed: {rep1}");
    assert_eq!(rep1["resident"], true);
    assert_eq!(rep1["world_reused"], false);
    assert_eq!(rep1["gpu_ticket_held"], true, "warm-hold session keeps GPU ticket while no waiter");
    assert_eq!(rep1["renderer_active"], true);
    eprintln!("ARCH-M1b resident snow-monastery req1 (cold): {req1_s:.3} s");

    let sm_diags: Vec<String> = rep1["diagnostics"]
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
        .unwrap_or_default();
    let sm_fallback_hits: Vec<String> = sm_diags
        .iter()
        .filter(|d| has_asset_fallback(d))
        .cloned()
        .collect();
    eprintln!("ARCH-M1b snow-monastery diagnostics ({}): {:?}", sm_diags.len(), sm_diags);

    // 6. Resident Request 2 (same prebuilt + world -> MUST be < 30 s and 0 px diff!).
    let res_sm2_dir = out_dir.join("resident_snow_monastery_req2");
    let req2 = json!({
        "command": "scene_gate",
        "params": {
            "resident": true,
            "prebuilt_id": prebuilt_id,
            "png": true,
            "args": [
                "--world", world_monastery.display().to_string(),
                "--only", "monastery-close,monastery-kit",
                "--size", "1280x720",
                "--samples", "4",
                "--no-ablation",
                "--profile-frames", "0",
                "--out", res_sm2_dir.display().to_string()
            ]
        }
    });
    let t_req2 = Instant::now();
    let rep2 = send_tcp_request(&addr, &serde_json::to_string(&req2)?)?;
    let req2_s = t_req2.elapsed().as_secs_f64();
    ensure!(rep2["ok"] == true, "req2 failed: {rep2}");
    assert_eq!(rep2["world_reused"], true);
    assert_eq!(rep2["world_reload_tier"], "none");
    assert_eq!(rep2["gpu_ticket_held"], true);
    assert!(
        req2_s < 30.0,
        "second resident request took {req2_s:.3} s (acceptance budget < 30 s)"
    );
    eprintln!("ARCH-M1b resident snow-monastery req2 (warm reuse): {req2_s:.3} s (<30 s PASS)");

    // 7. GPU queue waiter test: foreign job enters gpu_queue_dir -> session MUST yield within 30 s!
    let waiter_file = qdir.join("p0-20261126210000000-other-lane-job~E6000");
    let t_wait = Instant::now();
    std::fs::write(&waiter_file, b"waiting")?;
    let mut yield_s: Option<f64> = None;
    let mut yield_status = Value::Null;
    for _ in 0..150 {
        let st = send_tcp_request(&addr, r#"{"command":"status"}"#)?;
        if st["gpu_ticket_held"] == false && st["renderer_active"] == false {
            yield_s = Some(t_wait.elapsed().as_secs_f64());
            yield_status = st;
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let yield_elapsed_s = yield_s.context("resident session did not yield within 15 s when waiter queued")?;
    assert!(
        yield_elapsed_s < 30.0,
        "GPU yield took {yield_elapsed_s:.3} s (acceptance budget < 30 s)"
    );
    assert_eq!(yield_status["last_yield_reason"], "gpu_queue_waiter");
    eprintln!("ARCH-M1b GPU yield latency on queue waiter: {yield_elapsed_s:.3} s (<30 s PASS)");
    std::fs::remove_file(&waiter_file)?;

    // 8. Automatic rebuild after yield: Request 3 MUST rebuild Renderer + reacquire ticket and stay 0 px!
    let res_sm3_dir = out_dir.join("resident_snow_monastery_req3_after_yield");
    let req3 = json!({
        "command": "scene_gate",
        "params": {
            "resident": true,
            "prebuilt_id": prebuilt_id,
            "png": true,
            "args": [
                "--world", world_monastery.display().to_string(),
                "--only", "monastery-close,monastery-kit",
                "--size", "1280x720",
                "--samples", "4",
                "--no-ablation",
                "--profile-frames", "0",
                "--out", res_sm3_dir.display().to_string()
            ]
        }
    });
    let t_req3 = Instant::now();
    let rep3 = send_tcp_request(&addr, &serde_json::to_string(&req3)?)?;
    let req3_s = t_req3.elapsed().as_secs_f64();
    ensure!(rep3["ok"] == true, "req3 after yield failed: {rep3}");
    assert_eq!(rep3["world_reused"], true, "CPU world stays warm across GPU yield");
    assert_eq!(rep3["rebuilt_after_yield"], true, "must automatically rebuild GPU session after yield");
    assert_eq!(rep3["gpu_ticket_held"], true);
    assert_eq!(rep3["renderer_active"], true);
    eprintln!("ARCH-M1b resident snow-monastery req3 (auto-rebuild after yield): {req3_s:.3} s");

    let bye1 = send_tcp_request(&addr, r#"{"command":"shutdown"}"#)?;
    assert_eq!(bye1["shutdown"], true);
    server.join().unwrap()?;
    assert!(!agf_render::gpu_ticket::held());

    // 9. Second zero-fallback world: skyreach (deck_wide, hero_dragon — clouds + TAA + wyvern actor).
    let fresh_sk_dir = out_dir.join("fresh_skyreach");
    let t_fresh_sk = Instant::now();
    let fresh_sk_args: Vec<String> = vec![
        "--world".into(),
        world_skyreach.display().to_string(),
        "--only".into(),
        "deck_wide,hero_dragon".into(),
        "--size".into(),
        "1280x720".into(),
        "--samples".into(),
        "4".into(),
        "--no-ablation".into(),
        "--profile-frames".into(),
        "0".into(),
        "--out".into(),
        fresh_sk_dir.display().to_string(),
    ];
    let _fresh_sk_report = agf_client::scene_gate::run(&fresh_sk_args)?;
    let fresh_sk_s = t_fresh_sk.elapsed().as_secs_f64();
    assert!(!agf_render::gpu_ticket::held());

    let listener2 = TcpListener::bind("127.0.0.1:0")?;
    let addr2 = listener2.local_addr()?.to_string();
    drop(listener2);
    let cfg2 = ResidentConfig {
        prebuilt_id: prebuilt_id.clone(),
        hold_gpu_ticket: true,
        idle_release_gpu: Some(Duration::from_secs(600)),
        gpu_queue_dir: Some(qdir.clone()),
        gpu_job_id: Some("job-arch-m1b-sk".into()),
        yield_signal_file: None,
        gpu_token_file: None,
        poll_interval: Duration::from_millis(200),
        idle_exit: None,
        ready_file: None,
    };
    let addr2_srv = addr2.clone();
    let server2 = std::thread::spawn(move || serve_tcp(&addr2_srv, ResidentSession::with_config(cfg2)));
    let _ = wait_ready(&addr2)?;

    let res_sk1_dir = out_dir.join("resident_skyreach_req1");
    let sk_req1 = json!({
        "command": "scene_gate",
        "params": {
            "resident": true,
            "prebuilt_id": prebuilt_id,
            "png": true,
            "args": [
                "--world", world_skyreach.display().to_string(),
                "--only", "deck_wide,hero_dragon",
                "--size", "1280x720",
                "--samples", "4",
                "--no-ablation",
                "--profile-frames", "0",
                "--out", res_sk1_dir.display().to_string()
            ]
        }
    });
    let t_sk1 = Instant::now();
    let sk_rep1 = send_tcp_request(&addr2, &serde_json::to_string(&sk_req1)?)?;
    let sk1_s = t_sk1.elapsed().as_secs_f64();
    ensure!(sk_rep1["ok"] == true, "skyreach req1 failed: {sk_rep1}");

    let sk_diags: Vec<String> = sk_rep1["diagnostics"]
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
        .unwrap_or_default();
    let sk_fallback_hits: Vec<String> = sk_diags
        .iter()
        .filter(|d| has_asset_fallback(d))
        .cloned()
        .collect();
    eprintln!("ARCH-M1b skyreach diagnostics ({}): {:?}", sk_diags.len(), sk_diags);

    let res_sk2_dir = out_dir.join("resident_skyreach_req2");
    let sk_req2 = json!({
        "command": "scene_gate",
        "params": {
            "resident": true,
            "prebuilt_id": prebuilt_id,
            "png": true,
            "args": [
                "--world", world_skyreach.display().to_string(),
                "--only", "deck_wide,hero_dragon",
                "--size", "1280x720",
                "--samples", "4",
                "--no-ablation",
                "--profile-frames", "0",
                "--out", res_sk2_dir.display().to_string()
            ]
        }
    });
    let t_sk2 = Instant::now();
    let sk_rep2 = send_tcp_request(&addr2, &serde_json::to_string(&sk_req2)?)?;
    let sk2_s = t_sk2.elapsed().as_secs_f64();
    ensure!(sk_rep2["ok"] == true, "skyreach req2 failed: {sk_rep2}");
    assert!(sk2_s < 30.0, "skyreach req2 took {sk2_s:.3} s (budget < 30 s)");
    eprintln!("ARCH-M1b resident skyreach req2 (warm reuse): {sk2_s:.3} s (<30 s PASS)");

    let bye2 = send_tcp_request(&addr2, r#"{"command":"shutdown"}"#)?;
    assert_eq!(bye2["shutdown"], true);
    server2.join().unwrap()?;
    assert!(!agf_render::gpu_ticket::held());

    // 10. Pixel-exact lossless PNG parity checks across all shots!
    let comparisons = [
        ("snow-monastery/monastery-close/req1", fresh_sm_dir.join("monastery-close.png"), res_sm1_dir.join("monastery-close.png")),
        ("snow-monastery/monastery-kit/req1", fresh_sm_dir.join("monastery-kit.png"), res_sm1_dir.join("monastery-kit.png")),
        ("snow-monastery/monastery-close/req2", fresh_sm_dir.join("monastery-close.png"), res_sm2_dir.join("monastery-close.png")),
        ("snow-monastery/monastery-kit/req2", fresh_sm_dir.join("monastery-kit.png"), res_sm2_dir.join("monastery-kit.png")),
        ("snow-monastery/monastery-close/req3_after_yield", fresh_sm_dir.join("monastery-close.png"), res_sm3_dir.join("monastery-close.png")),
        ("snow-monastery/monastery-kit/req3_after_yield", fresh_sm_dir.join("monastery-kit.png"), res_sm3_dir.join("monastery-kit.png")),
        ("skyreach/deck_wide/req1", fresh_sk_dir.join("deck_wide.png"), res_sk1_dir.join("deck_wide.png")),
        ("skyreach/hero_dragon/req1", fresh_sk_dir.join("hero_dragon.png"), res_sk1_dir.join("hero_dragon.png")),
        ("skyreach/deck_wide/req2", fresh_sk_dir.join("deck_wide.png"), res_sk2_dir.join("deck_wide.png")),
        ("skyreach/hero_dragon/req2", fresh_sk_dir.join("hero_dragon.png"), res_sk2_dir.join("hero_dragon.png")),
    ];
    let mut parity_rows = Vec::new();
    for (label, fresh_p, res_p) in &comparisons {
        let (changed, total, max_abs, mean_abs, sha_f, sha_r) = png_pixel_diff(fresh_p, res_p)?;
        parity_rows.push(json!({
            "pair": label,
            "changed_pixels": changed,
            "total_pixels": total,
            "max_abs_diff": max_abs,
            "mean_abs_diff": (mean_abs * 1_000_000.0).round() / 1_000_000.0,
            "fresh_rgb_sha256": sha_f,
            "resident_rgb_sha256": sha_r,
            "exact_zero_diff": changed == 0,
        }));
        assert_eq!(
            changed, 0,
            "pixel parity mismatch for {label}: {changed}/{total} changed (max_abs={max_abs})"
        );
    }

    let ticket_events = std::fs::read_to_string(&ticket_log).unwrap_or_default();
    let summary = json!({
        "ok": true,
        "dx12_shader_compiler": agf_render::dx12_shader_compiler(),
        "pipeline_cache_probe": pc_probe,
        "snow_monastery": {
            "fresh_s": (fresh_sm_s * 1000.0).round() / 1000.0,
            "resident_req1_cold_s": (req1_s * 1000.0).round() / 1000.0,
            "resident_req2_warm_s": (req2_s * 1000.0).round() / 1000.0,
            "resident_req2_budget_s": 30.0,
            "gpu_yield_on_waiter_s": (yield_elapsed_s * 1000.0).round() / 1000.0,
            "gpu_yield_budget_s": 30.0,
            "resident_req3_rebuild_after_yield_s": (req3_s * 1000.0).round() / 1000.0,
            "diagnostics": sm_diags,
            "asset_fallback_hits": sm_fallback_hits,
        },
        "skyreach": {
            "fresh_s": (fresh_sk_s * 1000.0).round() / 1000.0,
            "resident_req1_cold_s": (sk1_s * 1000.0).round() / 1000.0,
            "resident_req2_warm_s": (sk2_s * 1000.0).round() / 1000.0,
            "resident_req2_budget_s": 30.0,
            "diagnostics": sk_diags,
            "asset_fallback_hits": sk_fallback_hits,
        },
        "parity": parity_rows,
        "ticket_acquire_count": ticket_events.lines().filter(|l| l.trim() == "acquire").count(),
        "ticket_release_count": ticket_events.lines().filter(|l| l.trim() == "release").count(),
    });
    std::fs::write(
        out_dir.join("m1b_acceptance.json"),
        serde_json::to_vec_pretty(&summary)?,
    )?;
    eprintln!("ARCH-M1b acceptance summary:\n{}", serde_json::to_string_pretty(&summary)?);

    // Strict asset-fallback gate: zero fallback hits on all acceptance scenes!
    assert!(
        sm_fallback_hits.is_empty() && sk_fallback_hits.is_empty(),
        "ASSET FALLBACK detected! snow_monastery={sm_fallback_hits:?}, skyreach={sk_fallback_hits:?}"
    );
    Ok(())
}

fn spawn_warm_resident(
    qdir: &Path,
    job_id: &str,
) -> Result<(String, String, std::thread::JoinHandle<Result<()>>)> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?.to_string();
    drop(listener);
    let stamp = agf_core::build_stamp::json();
    let commit = stamp["commit"].as_str().unwrap_or("unstamped");
    let prebuilt_id = format!("{}:default", &commit[..8.min(commit.len())]);
    let cfg = ResidentConfig {
        prebuilt_id: prebuilt_id.clone(),
        hold_gpu_ticket: true,
        idle_release_gpu: Some(Duration::from_secs(600)),
        gpu_queue_dir: Some(qdir.to_path_buf()),
        gpu_job_id: Some(job_id.to_owned()),
        yield_signal_file: None,
        gpu_token_file: None,
        poll_interval: Duration::from_millis(200),
        idle_exit: None,
        ready_file: None,
    };
    let addr_srv = addr.clone();
    let server = std::thread::spawn(move || serve_tcp(&addr_srv, ResidentSession::with_config(cfg)));
    let pong = wait_ready(&addr)?;
    ensure!(pong["pong"] == true, "resident session failed ping: {pong}");
    Ok((addr, prebuilt_id, server))
}

fn extract_fallback_hits(rep: &Value) -> Vec<String> {
    rep["diagnostics"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .filter(|d| has_asset_fallback(d))
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn run_resident_scene_gate(
    addr: &str,
    prebuilt_id: &str,
    world: &Path,
    only: &str,
    out_dir: &Path,
    extra_args: &[&str],
) -> Result<(Value, f64)> {
    let mut args: Vec<String> = vec![
        "--world".into(),
        world.display().to_string(),
        "--only".into(),
        only.into(),
        "--size".into(),
        "1280x720".into(),
        "--samples".into(),
        "4".into(),
        "--no-ablation".into(),
        "--profile-frames".into(),
        "0".into(),
        "--out".into(),
        out_dir.display().to_string(),
    ];
    for a in extra_args {
        args.push((*a).to_owned());
    }
    let req = json!({
        "command": "scene_gate",
        "params": {
            "resident": true,
            "prebuilt_id": prebuilt_id,
            "png": true,
            "args": args,
        }
    });
    let t0 = Instant::now();
    let rep = send_tcp_request(addr, &serde_json::to_string(&req)?)?;
    let elapsed_s = t0.elapsed().as_secs_f64();
    ensure!(rep["ok"] == true, "resident scene_gate failed: {rep}");
    Ok((rep, elapsed_s))
}

fn run_fresh_scene_gate(
    world: &Path,
    only: &str,
    out_dir: &Path,
    extra_args: &[&str],
) -> Result<(Value, f64)> {
    let mut args: Vec<String> = vec![
        "--world".into(),
        world.display().to_string(),
        "--only".into(),
        only.into(),
        "--size".into(),
        "1280x720".into(),
        "--samples".into(),
        "4".into(),
        "--no-ablation".into(),
        "--profile-frames".into(),
        "0".into(),
        "--out".into(),
        out_dir.display().to_string(),
    ];
    for a in extra_args {
        args.push((*a).to_owned());
    }
    let t0 = Instant::now();
    let rep = agf_client::scene_gate::run(&args)?;
    let elapsed_s = t0.elapsed().as_secs_f64();
    ensure!(
        !agf_render::gpu_ticket::held(),
        "fresh scene_gate::run must release GPU ticket on completion"
    );
    Ok((rep, elapsed_s))
}

#[test]
#[ignore = "GPU acceptance suite: run on a GPU host (leehowpc DX12)"]
fn resident_alternating_worlds_aba_zero_px_parity() -> Result<()> {
    let _serial = GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let root = agf_assets::tools_root();
    let tmp = tempfile::tempdir()?;
    let out_dir = resolve_evidence_dir(&root, tmp.path())?;

    let ticket_log = tmp.path().join("gpu_ticket_aba.log");
    let ticket_cmd = mock_ticket_cmd(&ticket_log);
    let qdir = tmp.path().join("gpu.lock.queue.aba");
    std::fs::create_dir_all(&qdir)?;
    // SAFETY: serialized via GPU_TEST_LOCK.
    unsafe {
        std::env::set_var(agf_render::gpu_ticket::ENV, &ticket_cmd);
        std::env::set_var("AGF_CAPTURE_PNG", "1");
    }
    agf_render::gpu_ticket::release();

    // Two genuinely distinct zero-fallback worlds:
    // - World A (snow-monastery): chunked terrain + far ring, forest impostors, decals, weathering,
    //   no volumetric clouds, no temporal AA, no auto-exposure.
    // - World B (skyreach): volumetric clouds, WGSL TAA (48 warmup frames), animated skinned dragon
    //   actor + motion vectors, render.auto_exposure enabled, no forest impostors/decals.
    let world_a = root.join("examples/worlds/snow-monastery.world.json");
    let world_b = root.join("examples/worlds/skyreach.world.json");

    let fresh_a_dir = out_dir.join("aba_fresh_world_a");
    let fresh_b_dir = out_dir.join("aba_fresh_world_b");
    let (_fresh_a_rep, fresh_a_s) =
        run_fresh_scene_gate(&world_a, "monastery-close,monastery-kit", &fresh_a_dir, &[])?;
    let (_fresh_b_rep, fresh_b_s) =
        run_fresh_scene_gate(&world_b, "deck_wide,hero_dragon", &fresh_b_dir, &[])?;

    // One resident session reusing the exact same Renderer across A -> B -> A.
    let (addr, prebuilt_id, server) = spawn_warm_resident(&qdir, "job-arch-m1-0022-aba")?;

    let res_a1_dir = out_dir.join("aba_resident_a1");
    let (rep_a1, a1_s) = run_resident_scene_gate(
        &addr,
        &prebuilt_id,
        &world_a,
        "monastery-close,monastery-kit",
        &res_a1_dir,
        &[],
    )?;
    assert_eq!(rep_a1["world_reused"], false);
    assert_eq!(rep_a1["rebuilt_after_yield"], false);
    assert_eq!(rep_a1["yield_count"], 0);

    let res_b_dir = out_dir.join("aba_resident_b");
    let (rep_b, b_s) = run_resident_scene_gate(
        &addr,
        &prebuilt_id,
        &world_b,
        "deck_wide,hero_dragon",
        &res_b_dir,
        &[],
    )?;
    assert_eq!(rep_b["world_reused"], false);
    assert_eq!(rep_b["rebuilt_after_yield"], false);
    assert_eq!(rep_b["yield_count"], 0);
    assert_eq!(rep_b["renderer_active"], true);

    let res_a2_dir = out_dir.join("aba_resident_a2");
    let (rep_a2, a2_s) = run_resident_scene_gate(
        &addr,
        &prebuilt_id,
        &world_a,
        "monastery-close,monastery-kit",
        &res_a2_dir,
        &[],
    )?;
    assert_eq!(rep_a2["world_reused"], false);
    assert_eq!(rep_a2["rebuilt_after_yield"], false);
    assert_eq!(rep_a2["yield_count"], 0, "A->B->A must reuse the same Renderer without yield/rebuild");
    assert_eq!(rep_a2["renderer_active"], true);
    assert_eq!(rep_a2["requests_served"], 3);

    let bye = send_tcp_request(&addr, r#"{"command":"shutdown"}"#)?;
    assert_eq!(bye["shutdown"], true);
    server.join().unwrap()?;
    assert!(!agf_render::gpu_ticket::held());

    let fallback_a1 = extract_fallback_hits(&rep_a1);
    let fallback_b = extract_fallback_hits(&rep_b);
    let fallback_a2 = extract_fallback_hits(&rep_a2);
    assert!(
        fallback_a1.is_empty() && fallback_b.is_empty() && fallback_a2.is_empty(),
        "ASSET FALLBACK detected in A->B->A: a1={fallback_a1:?} b={fallback_b:?} a2={fallback_a2:?}"
    );

    let pairs = [
        ("A1/monastery-close vs fresh_A", fresh_a_dir.join("monastery-close.png"), res_a1_dir.join("monastery-close.png")),
        ("A1/monastery-kit vs fresh_A", fresh_a_dir.join("monastery-kit.png"), res_a1_dir.join("monastery-kit.png")),
        ("B/deck_wide vs fresh_B", fresh_b_dir.join("deck_wide.png"), res_b_dir.join("deck_wide.png")),
        ("B/hero_dragon vs fresh_B", fresh_b_dir.join("hero_dragon.png"), res_b_dir.join("hero_dragon.png")),
        ("A2_after_B/monastery-close vs fresh_A", fresh_a_dir.join("monastery-close.png"), res_a2_dir.join("monastery-close.png")),
        ("A2_after_B/monastery-kit vs fresh_A", fresh_a_dir.join("monastery-kit.png"), res_a2_dir.join("monastery-kit.png")),
    ];
    let mut parity_rows = Vec::new();
    for (label, fresh_p, res_p) in &pairs {
        let (changed, total, max_abs, mean_abs, sha_f, sha_r) = png_pixel_diff(fresh_p, res_p)?;
        parity_rows.push(json!({
            "pair": label,
            "changed_pixels": changed,
            "total_pixels": total,
            "max_abs_diff": max_abs,
            "mean_abs_diff": (mean_abs * 1_000_000.0).round() / 1_000_000.0,
            "fresh_rgb_sha256": sha_f,
            "resident_rgb_sha256": sha_r,
            "exact_zero_diff": changed == 0,
        }));
        assert_eq!(
            changed, 0,
            "A->B->A parity mismatch for {label}: {changed}/{total} changed (max_abs={max_abs})"
        );
    }

    let summary = json!({
        "test": "resident_alternating_worlds_aba_zero_px_parity",
        "ok": true,
        "world_a": "examples/worlds/snow-monastery.world.json",
        "world_b": "examples/worlds/skyreach.world.json",
        "fresh_a_s": (fresh_a_s * 1000.0).round() / 1000.0,
        "fresh_b_s": (fresh_b_s * 1000.0).round() / 1000.0,
        "resident_a1_s": (a1_s * 1000.0).round() / 1000.0,
        "resident_b_s": (b_s * 1000.0).round() / 1000.0,
        "resident_a2_s": (a2_s * 1000.0).round() / 1000.0,
        "yield_count": rep_a2["yield_count"],
        "asset_fallback_hits": [],
        "parity": parity_rows,
    });
    std::fs::write(
        out_dir.join("m1_0022_aba_parity.json"),
        serde_json::to_vec_pretty(&summary)?,
    )?;
    eprintln!("ARCH-M1 0022 A->B->A summary:\n{}", serde_json::to_string_pretty(&summary)?);
    Ok(())
}

fn minimal_box_scene() -> Scene {
    let mut shapes = Vec::new();
    for x in -2..=2 {
        for z in -2..=2 {
            let mut s = Shape {
                placement: Placement::default(),
                min: [-0.8, -0.5, -0.8],
                max: [0.8, 0.5, 0.8],
                color: [0.55, 0.52, 0.48, 1.0],
                object: None,
                cell: None,
            };
            s.placement.model = glam::Mat4::from_translation(glam::Vec3::new(x as f32 * 2.0, 0.5, z as f32 * 2.0));
            shapes.push(s);
        }
    }
    Scene {
        shapes: Arc::from(shapes),
        bounds: [-6.0, -6.0, 6.0, 6.0],
        visibility: None,
    }
}

fn new_headless_renderer(size: [u32; 2]) -> Result<Renderer> {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None)?;
    Renderer::with_samples(gpu, size, None, 1)
}

fn render_smooth_auto_exposure_frames(
    r: &mut Renderer,
    scene: &Scene,
    size: [u32; 2],
    cam: Camera,
    illuminance: f32,
    ambient: f32,
    times: &[f32],
) -> Result<(Vec<u8>, [f32; 2])> {
    r.clear_rgba = [0.0, 0.0, 0.0, 1.0];
    r.set_post_fx(PostFx {
        enabled: true,
        vignette: 0.0,
        ..PostFx::default()
    });
    r.environment = Some(Environment {
        azimuth: 0.6,
        elevation: -0.9,
        illuminance,
        ambient,
        shadows: false,
    });
    r.set_auto_exposure(AutoExposure {
        enabled: true,
        instant: false,
        min_ev: -8.0,
        max_ev: 8.0,
        speed_up: 2.0,
        speed_down: 2.0,
        ..AutoExposure::default()
    });
    r.camera = Some(cam);
    let vp = [0, 0, size[0], size[1]];
    for &t in times {
        r.time_seconds = t;
        let ticket = r.draw(scene, Mode::Diorama, vp, false, None, None)?;
        r.gpu.wait(ticket)?;
    }
    let exp = r.read_exposure()?;
    let cap = r.capture()?;
    Ok((cap.pixels, exp))
}

#[test]
#[ignore = "GPU acceptance suite: run on a GPU host (leehowpc DX12)"]
fn resident_auto_exposure_world_zero_px_parity() -> Result<()> {
    let _serial = GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let root = agf_assets::tools_root();
    let tmp = tempfile::tempdir()?;
    let out_dir = resolve_evidence_dir(&root, tmp.path())?;

    let ticket_log = tmp.path().join("gpu_ticket_ae.log");
    let ticket_cmd = mock_ticket_cmd(&ticket_log);
    let qdir = tmp.path().join("gpu.lock.queue.ae");
    std::fs::create_dir_all(&qdir)?;
    // SAFETY: serialized via GPU_TEST_LOCK.
    unsafe {
        std::env::set_var(agf_render::gpu_ticket::ENV, &ticket_cmd);
        std::env::set_var("AGF_CAPTURE_PNG", "1");
    }
    agf_render::gpu_ticket::release();

    // Part 1: Real world with `render.auto_exposure` enabled in world JSON (skyreach.world.json).
    let world_ae = root.join("examples/worlds/skyreach.world.json");
    let world_dirty = root.join("examples/worlds/snow-monastery.world.json");

    let fresh_ae_dir = out_dir.join("ae_fresh_skyreach");
    let (fresh_ae_rep, fresh_ae_s) =
        run_fresh_scene_gate(&world_ae, "deck_wide,hero_dragon", &fresh_ae_dir, &[])?;
    assert_eq!(
        fresh_ae_rep["auto_exposure"]["enabled"], true,
        "skyreach.world.json must have render.auto_exposure enabled"
    );

    let (addr, prebuilt_id, server) = spawn_warm_resident(&qdir, "job-arch-m1-0022-ae")?;

    // First dirty the resident Renderer's exposure-adapt GPU buffer on a different world with auto_exposure ON.
    let res_dirty_dir = out_dir.join("ae_resident_dirty_monastery");
    let (rep_dirty, dirty_s) = run_resident_scene_gate(
        &addr,
        &prebuilt_id,
        &world_dirty,
        "monastery-close",
        &res_dirty_dir,
        &["--auto-exposure", "on"],
    )?;
    assert_eq!(rep_dirty["report"]["auto_exposure"]["enabled"], true);
    let dirty_factor = rep_dirty["report"]["shots"][0]["auto_exposure"]["factor"]
        .as_f64()
        .context("dirty shot missing auto_exposure.factor")?;

    // Now render the `render.auto_exposure` world in the SAME resident session (cold world switch, warm Renderer).
    let res_ae1_dir = out_dir.join("ae_resident_skyreach_req1");
    let (rep_ae1, ae1_s) = run_resident_scene_gate(
        &addr,
        &prebuilt_id,
        &world_ae,
        "deck_wide,hero_dragon",
        &res_ae1_dir,
        &[],
    )?;
    assert_eq!(rep_ae1["report"]["auto_exposure"]["enabled"], true);
    assert_eq!(rep_ae1["yield_count"], 0);

    // Repeat on the SAME warm world + Renderer.
    let res_ae2_dir = out_dir.join("ae_resident_skyreach_req2");
    let (rep_ae2, ae2_s) = run_resident_scene_gate(
        &addr,
        &prebuilt_id,
        &world_ae,
        "deck_wide,hero_dragon",
        &res_ae2_dir,
        &[],
    )?;
    assert_eq!(rep_ae2["world_reused"], true);
    assert_eq!(rep_ae2["yield_count"], 0);

    let bye = send_tcp_request(&addr, r#"{"command":"shutdown"}"#)?;
    assert_eq!(bye["shutdown"], true);
    server.join().unwrap()?;
    assert!(!agf_render::gpu_ticket::held());

    let fallback_dirty = extract_fallback_hits(&rep_dirty);
    let fallback_ae1 = extract_fallback_hits(&rep_ae1);
    let fallback_ae2 = extract_fallback_hits(&rep_ae2);
    assert!(
        fallback_dirty.is_empty() && fallback_ae1.is_empty() && fallback_ae2.is_empty(),
        "ASSET FALLBACK detected in auto_exposure test"
    );

    let pairs = [
        ("skyreach_req1/deck_wide vs fresh", fresh_ae_dir.join("deck_wide.png"), res_ae1_dir.join("deck_wide.png")),
        ("skyreach_req1/hero_dragon vs fresh", fresh_ae_dir.join("hero_dragon.png"), res_ae1_dir.join("hero_dragon.png")),
        ("skyreach_req2/deck_wide vs fresh", fresh_ae_dir.join("deck_wide.png"), res_ae2_dir.join("deck_wide.png")),
        ("skyreach_req2/hero_dragon vs fresh", fresh_ae_dir.join("hero_dragon.png"), res_ae2_dir.join("hero_dragon.png")),
    ];
    let mut parity_rows = Vec::new();
    for (label, fresh_p, res_p) in &pairs {
        let (changed, total, max_abs, mean_abs, sha_f, sha_r) = png_pixel_diff(fresh_p, res_p)?;
        parity_rows.push(json!({
            "pair": label,
            "changed_pixels": changed,
            "total_pixels": total,
            "max_abs_diff": max_abs,
            "mean_abs_diff": (mean_abs * 1_000_000.0).round() / 1_000_000.0,
            "fresh_rgb_sha256": sha_f,
            "resident_rgb_sha256": sha_r,
            "exact_zero_diff": changed == 0,
        }));
        assert_eq!(
            changed, 0,
            "auto_exposure world parity mismatch for {label}: {changed}/{total} changed (max_abs={max_abs})"
        );
    }
    for (idx, cam) in ["deck_wide", "hero_dragon"].iter().enumerate() {
        let f_exp = &fresh_ae_rep["shots"][idx]["auto_exposure"];
        let r1_exp = &rep_ae1["report"]["shots"][idx]["auto_exposure"];
        let r2_exp = &rep_ae2["report"]["shots"][idx]["auto_exposure"];
        assert_eq!(f_exp, r1_exp, "auto_exposure metrics mismatch on {cam} req1");
        assert_eq!(f_exp, r2_exp, "auto_exposure metrics mismatch on {cam} req2");
    }

    // Part 2: Non-instant smooth auto-exposure GPU state reset proof (direct Renderer test).
    // Proves `ExposurePass::reset_for_new_request()` actually resets the GPU `exposure state`
    // buffer `[1.0, 0.18, 0.0, 0.0]` and `Renderer::exposure_time`, even when `instant == false`.
    let smooth_size = [256u32, 144u32];
    let scene = minimal_box_scene();
    let cam = Camera::fit(scene.bounds, smooth_size, Mode::Diorama);
    let target_times = [5.0f32, 5.0 + 1.0 / 60.0];

    let (fresh_smooth_px, fresh_smooth_exp) = {
        let mut r = new_headless_renderer(smooth_size)?;
        render_smooth_auto_exposure_frames(
            &mut r,
            &scene,
            smooth_size,
            cam,
            2600.0 * 0.125,
            500.0 * 0.125,
            &target_times,
        )?
    };
    let (dirty_smooth_exp, post_reset_exp, res_smooth_px, res_smooth_exp) = {
        let mut r = new_headless_renderer(smooth_size)?;
        // First adapt the GPU exposure buffer to a 64x brighter scene (`instant: false`).
        let bright_times: Vec<f32> = (0..10).map(|i| 1.0 + i as f32 / 60.0).collect();
        let (_, dirty_exp) = render_smooth_auto_exposure_frames(
            &mut r,
            &scene,
            smooth_size,
            cam,
            2600.0 * 8.0,
            500.0 * 8.0,
            &bright_times,
        )?;
        assert!(
            (dirty_exp[0] - fresh_smooth_exp[0]).abs() > 0.5,
            "bright scene should adapt to a very different factor than dark scene: {dirty_exp:?} vs {fresh_smooth_exp:?}"
        );
        // Reset resident state and verify GPU exposure state returns to initial [1.0, 0.18].
        r.reset_resident_request_state();
        let after_reset = r.read_exposure()?;
        assert_eq!(
            after_reset,
            [1.0, 0.18],
            "ExposurePass::reset_for_new_request must reset GPU state buffer to [1.0, 0.18]"
        );
        let (res_px, res_exp) = render_smooth_auto_exposure_frames(
            &mut r,
            &scene,
            smooth_size,
            cam,
            2600.0 * 0.125,
            500.0 * 0.125,
            &target_times,
        )?;
        (dirty_exp, after_reset, res_px, res_exp)
    };
    let smooth_changed_px = fresh_smooth_px
        .chunks_exact(4)
        .zip(res_smooth_px.chunks_exact(4))
        .filter(|(a, b)| a != b)
        .count();
    assert_eq!(
        res_smooth_exp, fresh_smooth_exp,
        "smooth auto-exposure adapted state must match fresh renderer after reset"
    );
    assert_eq!(
        smooth_changed_px, 0,
        "smooth auto-exposure pixel parity mismatch after reset: {smooth_changed_px} px"
    );

    let summary = json!({
        "test": "resident_auto_exposure_world_zero_px_parity",
        "ok": true,
        "world": "examples/worlds/skyreach.world.json",
        "fresh_s": (fresh_ae_s * 1000.0).round() / 1000.0,
        "resident_dirty_monastery_s": (dirty_s * 1000.0).round() / 1000.0,
        "resident_dirty_monastery_factor": dirty_factor,
        "resident_req1_s": (ae1_s * 1000.0).round() / 1000.0,
        "resident_req2_s": (ae2_s * 1000.0).round() / 1000.0,
        "fresh_shots_auto_exposure": [
            fresh_ae_rep["shots"][0]["auto_exposure"],
            fresh_ae_rep["shots"][1]["auto_exposure"],
        ],
        "resident_req1_shots_auto_exposure": [
            rep_ae1["report"]["shots"][0]["auto_exposure"],
            rep_ae1["report"]["shots"][1]["auto_exposure"],
        ],
        "world_parity": parity_rows,
        "smooth_auto_exposure_reset": {
            "dirty_bright_exposure": dirty_smooth_exp,
            "post_reset_exposure": post_reset_exp,
            "fresh_dark_exposure": fresh_smooth_exp,
            "resident_dark_exposure": res_smooth_exp,
            "changed_pixels": smooth_changed_px,
            "total_pixels": (smooth_size[0] * smooth_size[1]) as u64,
        },
        "asset_fallback_hits": [],
    });
    std::fs::write(
        out_dir.join("m1_0022_auto_exposure_parity.json"),
        serde_json::to_vec_pretty(&summary)?,
    )?;
    eprintln!("ARCH-M1 0022 auto_exposure summary:\n{}", serde_json::to_string_pretty(&summary)?);
    Ok(())
}
