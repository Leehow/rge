//! Native providers for the development case runner. No GPU is opened for CPU replay.
#[cfg(feature = "gpu")]
mod door;
#[cfg(feature = "gpu")]
mod pick;
use agf_core::{Clock, replay::Replica};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::io::{self, BufRead, Write};

pub fn provider(name: &str, width: u32, height: u32, seed: u64, profile: &str) -> Result<()> {
    #[cfg(feature = "gpu")]
    let mode = if profile == "3d" {
        agf_core::Mode::Diorama
    } else {
        agf_core::Mode::Map
    };
    let mut clock = Clock::new(seed);
    #[cfg(feature = "gpu")]
    if name == "door_window" {
        return door::window(width, height, seed);
    }
    let mut replica = Replica::default();
    let fault_provider = matches!(name, "atomic_bad_patch" | "reconnect_duplicate");
    let picking = matches!(name, "overlap_pick" | "occlusion_pick");
    let gpu_fault = matches!(name, "asset_reload_invalid" | "shader_bad_binding");
    #[cfg(feature = "gpu")]
    let mut graphics = if picking
        || name == "door_mock"
        || gpu_fault
        || matches!(name, "linear_gray_patch" | "alpha_overlap_patch")
    {
        let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
        let gpu = match agf_render::Graphics::connect(&instance, None) {
            Ok(g) => g,
            Err(e) => {
                reply(json!({"blocked":e.to_string()}))?;
                return Ok(());
            }
        };
        Some(agf_render::Renderer::new(gpu, [width, height], None)?)
    } else {
        None
    };
    #[cfg(not(feature = "gpu"))]
    let _ = (width, height, profile, picking);
    let environment = json!({"gpu":null,"driver":null,"driver_unavailable_reason":null,"backend":null,"available_capabilities":["cpu_core"]});
    #[cfg(feature = "gpu")]
    let environment = if let Some(r) = &graphics {
        let info = r.gpu.adapter.get_info();
        let driver = format!("{} {}", info.driver, info.driver_info)
            .trim()
            .to_owned();
        json!({"gpu":info.name,"driver":(!driver.is_empty()).then_some(&driver),"driver_unavailable_reason":driver.is_empty().then_some("wgpu adapter returned empty driver fields"),"backend":format!("{:?}",info.backend).to_lowercase(),"available_capabilities":["cpu_core","gpu_render","capture_rgba8"]})
    } else {
        environment
    };
    if !fault_provider && name != "trace_happy_path" && environment["gpu"].is_null() {
        reply(json!({"blocked":"GPU provider unavailable in this build"}))?;
        return Ok(());
    }
    let mut environment = environment;
    if fault_provider || gpu_fault {
        environment["available_capabilities"]
            .as_array_mut()
            .unwrap()
            .push(json!("fault_injection"));
        if name == "atomic_bad_patch" {
            for path in [
                "examples/valid/01-snapshot.json",
                "examples/valid/01b-sync-complete.json",
            ] {
                replica.apply(agf_protocol::Envelope::decode(&std::fs::read_to_string(
                    path,
                )?)?)?;
            }
        } else if name == "reconnect_duplicate" {
            for line in std::fs::read_to_string("examples/happy-path.trace.jsonl")?.lines() {
                replica.apply(agf_protocol::Envelope::decode(line)?)?;
            }
        }
    }
    #[cfg(feature = "gpu")]
    let mut door = if name == "door_mock" {
        environment["available_capabilities"]
            .as_array_mut()
            .unwrap()
            .push(json!("input_router"));
        Some(door::Door::open(mode)?)
    } else {
        None
    };
    #[cfg(feature = "gpu")]
    let mut pick = if picking {
        environment["available_capabilities"]
            .as_array_mut()
            .unwrap()
            .push(json!("input_router"));
        Some(pick::Pick::new(mode)?)
    } else {
        None
    };
    use sha2::{Digest, Sha256};
    let mut sha = Sha256::new();
    for bytes in [
        include_bytes!("../../agf-render/src/abi.wgsl").as_slice(),
        include_bytes!("../../agf-render/src/scene.wgsl").as_slice(),
        include_bytes!("../../agf-render/src/model.wgsl").as_slice(),
        include_bytes!("../../agf-render/src/lighting.wgsl").as_slice(),
        include_bytes!("../../agf-render/src/output.wgsl").as_slice(),
    ] {
        sha.update((bytes.len() as u64).to_le_bytes());
        sha.update(bytes);
    }
    environment["shader_sha256"] = json!(format!("sha256:{:x}", sha.finalize()));
    reply(environment)?;
    #[cfg(feature = "gpu")]
    let mut submission = None;
    #[cfg(feature = "gpu")]
    let mut player = if name == "asset_reload_invalid" {
        Some(agf_client::snapshot::SnapshotPlayer::load(
            agf_assets::Project::load(std::path::Path::new("examples/content/project.agf.json"))?,
            agf_core::Mode::Map,
            Some(std::path::Path::new("examples/valid/01-snapshot.json")),
        )?)
    } else {
        None
    };
    #[cfg(feature = "gpu")]
    let mut pristine = None;
    let mut inspect = replica.inspect();
    for line in io::stdin().lock().lines() {
        let step: Value = serde_json::from_str(&line?)?;
        match step["op"].as_str() {
            #[cfg(feature = "gpu")]
            Some("input") if pick.is_some() => {
                let p = pick.as_mut().unwrap();
                submission = Some(p.input(graphics.as_mut().unwrap(), &step["event"])?);
                inspect = p.inspect();
            }
            #[cfg(feature = "gpu")]
            Some("await") if pick.is_some() && step["barrier"]["kind"] == "scene_ready" => {
                let p = pick.as_mut().unwrap();
                submission = Some(p.frame(graphics.as_mut().unwrap(), vec![])?);
                inspect = p.inspect();
            }
            #[cfg(feature = "gpu")]
            Some("input") if door.is_some() => {
                let door = door.as_mut().unwrap();
                submission = Some(door.input(graphics.as_mut().unwrap(), &step["event"])?);
                inspect = door.inspect();
            }
            #[cfg(feature = "gpu")]
            Some("await")
                if door.is_some()
                    && matches!(
                        step["barrier"]["kind"].as_str(),
                        Some("scene_ready" | "view_revision")
                    ) =>
            {
                let d = door.as_mut().unwrap();
                d.ready(
                    step["barrier"]["at_least"].as_u64().unwrap_or(0),
                    step["deadline_ms"].as_u64().unwrap_or(10000),
                )?;
                submission = Some(d.frame(graphics.as_mut().unwrap(), vec![])?);
                inspect = d.inspect();
            }
            Some("load_trace") if name == "trace_happy_path" => {
                let path = step["path"].as_str().context("trace path")?;
                for (i, line) in std::fs::read_to_string(path)?.lines().enumerate() {
                    replica
                        .apply(agf_protocol::Envelope::decode(line)?)
                        .with_context(|| format!("event {}", i + 1))?;
                }
                inspect = replica.inspect();
            }
            Some("inject_fault")
                if name == "atomic_bad_patch"
                    && step["fault"] == "invalid_patch_unknown_remove" =>
            {
                let bad = std::fs::read_to_string("examples/invalid/atomic-invalid-remove.json")?;
                replica
                    .apply(agf_protocol::Envelope::decode(&bad)?)
                    .expect_err("invalid patch must be rejected");
                inspect = replica.inspect();
            }
            Some("inject_fault")
                if name == "reconnect_duplicate"
                    && step["fault"] == "transport_disconnect_duplicate_replay" =>
            {
                replica.disconnected();
                let trace = std::fs::read_to_string("examples/happy-path.trace.jsonl")?;
                for line in trace.lines().skip(2) {
                    let mut msg = agf_protocol::Envelope::decode(line)?;
                    msg.mark_replay();
                    replica.apply(msg)?;
                }
                anyhow::ensure!(!replica.ready, "replay unlocked input");
                let mut barrier = agf_protocol::Envelope::decode(
                    trace.lines().nth(1).context("missing sync notice")?,
                )?;
                barrier.resequence(replica.seq + 1)?;
                replica.apply(barrier)?;
                inspect = replica.inspect();
            }
            #[cfg(feature = "gpu")]
            Some("inject_fault") if name == "shader_bad_binding" && step["fault"] == name => {
                let source = std::fs::read_to_string("crates/agf-render/src/scene.wgsl")?;
                let bad = source.replace("@binding(0)", "@binding(5)");
                let renderer = graphics.as_mut().unwrap();
                let err = renderer
                    .replace_scene_shader(&bad)
                    .expect_err("incompatible shader was accepted");
                anyhow::ensure!(
                    err.to_string().contains("SHADER_VALIDATION_FAILED"),
                    "unexpected shader failure"
                );
                inspect["diagnostics"]["codes"] = json!(["SHADER_VALIDATION_FAILED"]);
                inspect["render"]["pipeline_generation"] = json!(renderer.pipeline_generation);
            }
            #[cfg(feature = "gpu")]
            Some("inject_fault") if name == "asset_reload_invalid" && step["fault"] == name => {
                let dir = tempfile::tempdir()?;
                for name in [
                    "project.agf.json",
                    "assets.json",
                    "prefabs.json",
                    "hall.scene.json",
                ] {
                    std::fs::copy(
                        std::path::Path::new("examples/content").join(name),
                        dir.path().join(name),
                    )?;
                }
                let catalog = dir.path().join("assets.json");
                let mut doc: Value = serde_json::from_slice(&std::fs::read(&catalog)?)?;
                let broken = b"invalid texture";
                std::fs::write(dir.path().join("bad.png"), broken)?;
                let a = &mut doc["assets"][0];
                a["source"] = json!({"kind":"file","path":"bad.png","sha256":format!("sha256:{:x}",Sha256::digest(broken))});
                a["asset_type"] = json!("image");
                a["image"] = json!({"sampler":"linear","frames":[],"clips":{}});
                std::fs::write(catalog, serde_json::to_vec(&doc)?)?;
                let candidate = agf_assets::Project::load(&dir.path().join("project.agf.json"))
                    .map_err(|e| format!("{e:#}"));
                let p = player.as_mut().unwrap();
                let err = p
                    .reload(candidate)
                    .expect_err("broken texture was accepted");
                anyhow::ensure!(
                    format!("{err:#}").contains("bad.png"),
                    "wrong reload error: {err:#}"
                );
                inspect["diagnostics"]["codes"] = json!(["ASSET_RELOAD_FAILED"]);
                inspect["assets"]["active_generation"] = json!(p.content_generation);
            }
            Some("advance_ticks") => {
                clock
                    .advance(agf_protocol::count(&step["count"])?)
                    .context("clock overflow")?;
            }
            Some("await") => match step["barrier"]["kind"].as_str() {
                Some("stream_seq")
                    if replica.seq >= agf_protocol::count(&step["barrier"]["at_least"])? => {}
                #[cfg(feature = "gpu")]
                Some("scene_ready") if graphics.is_some() => {
                    let r = graphics.as_mut().unwrap();
                    use agf_client::Player;
                    let fallback = color_scene(name);
                    let scene = player.as_ref().map_or(&fallback, |p| p.scene());
                    submission = Some(r.draw(
                        scene,
                        agf_core::Mode::Map,
                        [0, 0, width, height],
                        true,
                        None,
                        None,
                    )?);
                    inspect["render"]["pipeline_generation"] = json!(r.pipeline_generation);
                    if let Some(p) = &player {
                        inspect["assets"]["active_generation"] = json!(p.content_generation);
                    }
                    if gpu_fault && pristine.is_none() {
                        pristine = Some(r.capture()?.pixels);
                    }
                }
                #[cfg(feature = "gpu")]
                Some("gpu_idle") if graphics.is_some() => {
                    graphics
                        .as_ref()
                        .unwrap()
                        .gpu
                        .wait(submission.take().context("no submitted frame")?)?;
                }
                _ => bail!("barrier unsatisfied: {}", step["barrier"]),
            },
            #[cfg(feature = "gpu")]
            Some("capture") if step["target"] == "final_sdr" && graphics.is_some() => {
                let r = graphics.as_ref().unwrap();
                let capture = r.capture()?;
                capture.save(std::path::Path::new(
                    step["path"].as_str().context("output path")?,
                ))?;
                r.gpu.check()?;
                if let Some(original) = &pristine {
                    anyhow::ensure!(
                        *original == capture.pixels,
                        "failed replacement changed framebuffer"
                    );
                }
                inspect["render"]["readback"] = json!({"width":width,"padded_bytes_per_row":capture.stride,"png_bytes_per_row":width*4});
                inspect["render"]["uncaptured_gpu_error_count"] = json!(r.gpu.error_count());
            }
            _ => bail!("unsupported provider step {step}"),
        }
        reply(json!({"inspect":inspect,"seed":clock.seed,"tick":clock.tick}))?;
    }
    Ok(())
}
fn reply(message: Value) -> Result<()> {
    let mut out = io::stdout().lock();
    writeln!(out, "{message}")?;
    out.flush()?;
    Ok(())
}
#[cfg(feature = "gpu")]
fn color_scene(name: &str) -> agf_core::Scene {
    use agf_core::{Scene, Shape};
    let patch = |inset: f32, color| Shape {
        placement: Default::default(),
        min: [inset, 0., inset],
        max: [1. - inset, 0., 1. - inset],
        color,
        cell: None,
        object: None,
    };
    let shapes = if name == "linear_gray_patch" {
        vec![patch(0., [0.5, 0.5, 0.5, 1.])]
    } else {
        vec![patch(0., [0., 0., 1., 1.]), patch(0.20, [0.5, 0., 0., 0.5])]
    };
    Scene {
        visibility: None,
        bounds: [0., 0., 1., 1.],
        shapes: shapes.into(),
    }
}
