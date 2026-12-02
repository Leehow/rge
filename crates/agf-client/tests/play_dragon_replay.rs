//! Asset-dependent CPU acceptance for the real Castle Play dragon.
#![cfg(feature = "script")]

use agf_client::play::{config::PlayConfig, script_bridge::ScriptBridge, session::Session};
use agf_core::{
    actor_motion::{EventKind, MotionEvent},
    flight::FlightState,
    play::input::InputRecording,
    routine::Routine,
};
use anyhow::{Context, Result, ensure};
use glam::{Mat4, Vec3};
use rge_script::ReloadOutcome;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{fs, path::PathBuf};

const PLAY: &str = "examples/play/castle-demo.play.json";
const WORLD: &str = "examples/worlds/castle-demo.world.json";
const DRAGON_WORLD: &str = "examples/worlds/castle-dragon.world.json";
const ROUTINE: &str = "examples/worlds/castle-dragon.routine.json";
const INPUT: &str = "examples/play/dragon-chase-30s.input.json";
const SCRIPT: &str = "examples/scripts/castle_dragon_routine.luau";
const MODULE: &str = "castle_dragon_routine";
const VIEWPORT: [u32; 2] = [1280, 720];
const TOL: f32 = 1e-3;

fn matrix_error(a: Mat4, b: Mat4) -> f32 {
    a.to_cols_array()
        .into_iter()
        .zip(b.to_cols_array())
        .map(|(a, b)| {
            if a.is_finite() && b.is_finite() {
                (a - b).abs()
            } else {
                f32::INFINITY
            }
        })
        .fold(0.0, f32::max)
}

fn rig(p: &agf_core::Placement) -> Option<&agf_core::animation::Rig> {
    p.mesh.as_deref().and_then(|m| m.rig.as_ref())
}

fn dragon_events(s: &Session) -> Vec<MotionEvent> {
    s.events
        .iter()
        .filter(|(id, _)| id == "dragon")
        .map(|(_, event)| *event)
        .collect()
}

#[test]
#[ignore = "requires the real Castle Play asset pack; run explicitly on the asset host"]
fn castle_dragon_real_play_full_loop() -> Result<()> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let play = root.join(PLAY);
    let (cfg, dir) = PlayConfig::load(&play)?;
    let progress = |msg: &str| eprintln!("A3 Play: {msg}");
    let mut native = Session::load(cfg.clone(), &dir, None, &progress)?;
    let mut scripted = Session::load(cfg, &dir, None, &progress)?;
    native.aspect = VIEWPORT[0] as f32 / VIEWPORT[1] as f32;
    scripted.aspect = native.aspect;
    let ni = native
        .dragon_actor_index()
        .context("no real dragon in Castle Play")?;
    let si = scripted
        .dragon_actor_index()
        .context("no real dragon on script route")?;
    let authored = Routine::from_json(&fs::read(root.join(ROUTINE))?)?;
    let period = authored.period();
    ensure!(period == 94.0, "unexpected Castle route period");
    for actor in [&native.world().actors[ni], &scripted.world().actors[si]] {
        ensure!(
            actor.id == "dragon" && actor.model_name() == "wyvern_rig_4k.glb",
            "unexpected Castle actor"
        );
        ensure!(
            actor
                .routine
                .as_ref()
                .context("dragon has no authored routine")?
                .period()
                == period,
            "loaded dragon routine has a mismatched period"
        );
    }
    let mut rec: InputRecording = serde_json::from_slice(&fs::read(root.join(INPUT))?)?;
    rec.validate()?;
    ensure!(
        rec.tick_hz == 120.0
            && native.sim.controller.params.tick_hz == rec.tick_hz
            && scripted.sim.controller.params.tick_hz == rec.tick_hz,
        "tick rate mismatch"
    );
    let wrap = (period * rec.tick_hz) as u64;
    let reload_tick = 37 * rec.tick_hz as u64;
    let reject_tick = 60 * rec.tick_hz as u64;
    let tick_s = scripted.tick_s();
    rec.tail_ticks = wrap + 1 - rec.events.last().context("empty chase input")?.0;

    let scratch = tempfile::tempdir()?;
    let path = scratch.path().join(format!("{MODULE}.luau"));
    let source = fs::read_to_string(root.join(SCRIPT))?;
    fs::write(&path, &source)?;
    let mut bridge = ScriptBridge::new(&mut scripted, std::slice::from_ref(&path), 7)?;
    ensure!(
        bridge
            .host
            .module_state_json(MODULE)
            .context("missing module state")?["period_s"]
            .as_f64()
            == Some(f64::from(period)),
        "initial script period mismatch"
    );

    let mut previous = authored.sample(0.0);
    let mut transitions = Vec::new();
    let mut cues = Vec::new();
    let mut native_event_count = 0;
    let (mut root_max, mut model_max, mut joint_max) = (0.0f32, 0.0f32, 0.0f32);
    let mut trace = Sha256::new();
    let mut sample = |tick: u64,
                      native: &Session,
                      scripted: &Session,
                      bridge: &ScriptBridge|
     -> Result<()> {
        let t = native.world_t();
        ensure!(
            native.sim.tick == tick && scripted.sim.tick == tick && scripted.world_t() == t,
            "tick {tick}: host clocks diverged"
        );
        let expect = authored.sample(t);
        let a = &native.world().actors[ni];
        let b = &scripted.world().actors[si];
        let ov = b
            .script_override()
            .with_context(|| format!("tick {tick}: no script owner"))?;
        ensure!(
            a.script_override().is_none() && b.routine.is_some() && ov.sample_t == t && !ov.hidden,
            "tick {tick}: unmatched ownership or stale sample"
        );
        ensure!(
            ov.state.as_deref() == Some(expect.state.as_str())
                && native.dragon_state().map(|p| p.0).as_deref() == Some(expect.state.as_str())
                && scripted.dragon_state().map(|p| p.0).as_deref() == Some(expect.state.as_str()),
            "tick {tick}: routine state mismatch"
        );

        let am = a
            .motion()
            .context("baseline dragon has no authored motion")?;
        let bm = b
            .motion()
            .context("scripted dragon has no authored motion")?;
        let root_err = matrix_error(expect.transform(am.model_forward), ov.root);
        let ash = &native.world().scene.shapes[a.shape_index].placement;
        let bsh = &scripted.world().scene.shapes[b.shape_index].placement;
        let model_err = matrix_error(ash.model, bsh.model)
            .max(matrix_error(ash.model, a.transform(t)))
            .max(matrix_error(bsh.model, b.place(ov.root)));
        ensure!(
            root_err < TOL && model_err < TOL,
            "tick {tick}: root={root_err:.8} placement={model_err:.8}"
        );
        root_max = root_max.max(root_err);
        model_max = model_max.max(model_err);

        for m in [am, bm] {
            let flight = m.flight.as_ref().context("dragon flight driver missing")?;
            ensure!(
                flight.states.len() == 1
                    && flight.states[0].state == FlightState::Glide
                    && flight.states[0].at_s == 0.0
                    && flight.local_time_pub(t) == t.rem_euclid(period),
                "tick {tick}: explicit glide key or driver period was replaced by the routine state"
            );
        }
        let ar = rig(ash).context("baseline dragon mesh has no rig")?;
        let br = rig(bsh).context("scripted dragon mesh has no rig")?;
        let ap = ar.world(&ar.pose(ash.playback, t));
        let bp = br.world(&br.pose(bsh.playback, t));
        ensure!(
            ar.skinned && br.skinned && ar.driver.is_some() && br.driver.is_some(),
            "tick {tick}: missing loaded skeletal animation driver"
        );
        ensure!(
            !ap.is_empty() && ap.len() == bp.len(),
            "tick {tick}: rig mismatch"
        );
        let joint_err = ap
            .into_iter()
            .zip(bp)
            .map(|(a, b)| matrix_error(a, b))
            .fold(0.0, f32::max);
        ensure!(
            joint_err < TOL,
            "tick {tick}: CPU joint matrix delta {joint_err:.8}"
        );
        joint_max = joint_max.max(joint_err);

        let events = dragon_events(native);
        ensure!(
            events == dragon_events(scripted),
            "tick {tick}: changed or duplicate native motion cue"
        );
        ensure!(
            !events
                .iter()
                .any(|e| matches!(e.kind, EventKind::Takeoff | EventKind::Landing)),
            "tick {tick}: routine drove the explicit glide motion timeline"
        );
        native_event_count += events.len();
        let host = bridge.host.state();
        let emitted = host.emitted_events.last().filter(|e| e.tick == tick);
        let joined = expect.segment != previous.segment;
        if joined {
            let e = emitted.with_context(|| format!("tick {tick}: missing transition cue"))?;
            ensure!(
                e.name == "dragon.state_changed"
                    && e.payload["from"] == json!(previous.state)
                    && e.payload["to"] == json!(expect.state)
                    && e.payload["segment"] == json!(expect.segment + 1)
                    && e.payload["time_s"].as_f64() == Some(f64::from(t)),
                "tick {tick}: wrong transition cue {e:?}"
            );
            transitions.push(json!({"tick":tick, "from":previous.state, "to":expect.state}));
        } else {
            ensure!(emitted.is_none(), "tick {tick}: unexpected transition cue");
        }
        ensure!(
            host.emitted_events.len() == transitions.len(),
            "tick {tick}: duplicate transition cue"
        );
        let clip = match (joined, expect.state.as_str()) {
            (true, "takeoff") => Some("dragon_takeoff"),
            (true, "dive") => Some("dragon_dive_whoosh"),
            (true, "land") => Some("dragon_land_flare"),
            _ => None,
        };
        if let Some(clip) = clip {
            let cue = scripted
                .script_audio
                .last()
                .context("missing script audio cue")?;
            ensure!(
                cue.kind == "play"
                    && cue.clip_id.as_deref() == Some(clip)
                    && cue.position == Some(expect.position.to_array()),
                "tick {tick}: wrong script audio cue"
            );
            cues.push(json!({"tick":tick, "clip":clip}));
        }
        ensure!(
            scripted.script_audio.len() == cues.len() && native.script_audio.is_empty(),
            "tick {tick}: missing or duplicate script audio cue"
        );
        trace.update(serde_json::to_vec(&json!([
            tick,
            t,
            expect.state,
            ash.model.to_cols_array(),
            bsh.model.to_cols_array(),
            root_err,
            model_err,
            joint_err,
            events,
            clip,
        ]))?);
        previous = expect;
        Ok(())
    };

    for tick in 1..=wrap + 1 {
        native.advance_replay(1, &rec);
        bridge.advance_fixed(&mut scripted, 1, Some(&rec));
        bridge.step(&mut scripted, tick_s, [0.0, 0.0], VIEWPORT, false)?;
        sample(tick, &native, &scripted, &bridge)?;
        if tick == 3600 {
            ensure!(
                native.mode_label() == "follow:dragon_chase"
                    && scripted.mode_label() == native.mode_label(),
                "real replay input did not select chase camera"
            );
        }
        if tick == reload_tick || tick == reject_tick {
            let before = bridge
                .host
                .module_state_json(MODULE)
                .context("missing state before reload")?;
            let good = tick == reload_tick;
            if good {
                fs::write(
                    &path,
                    format!("{source}\n-- A3: reload while the dragon is airborne.\n"),
                )?;
            } else {
                fs::write(&path, "return { invalid = (")?;
            }
            let outcomes = bridge.poll_hot_reload(&mut scripted);
            if good {
                ensure!(
                    matches!(
                        outcomes.as_slice(),
                        [ReloadOutcome::Reloaded {
                            version: 2,
                            called_on_reload: true,
                            ..
                        }]
                    ),
                    "successful reload was not applied: {outcomes:?}"
                );
            } else {
                ensure!(
                    matches!(
                        outcomes.as_slice(),
                        [ReloadOutcome::RolledBack { version: 2, .. }]
                    ),
                    "invalid reload did not retain v2: {outcomes:?}"
                );
            }
            let after = bridge
                .host
                .module_state_json(MODULE)
                .context("missing state after reload")?;
            for key in [
                "period_s",
                "actor_id",
                "active_segment",
                "active_state",
                "transitions",
                "last_time_s",
            ] {
                ensure!(after[key] == before[key], "tick {tick}: reload reset {key}");
            }
            ensure!(
                after["reload_count"] == json!(1),
                "tick {tick}: wrong reload count"
            );
            let a = &native.world().actors[ni];
            let b = &scripted.world().actors[si];
            ensure!(
                matrix_error(
                    native.world().scene.shapes[a.shape_index].placement.model,
                    scripted.world().scene.shapes[b.shape_index].placement.model
                ) < TOL,
                "tick {tick}: reload interrupted published placement"
            );
        }
    }
    ensure!(
        transitions.len() == 7
            && transitions
                .last()
                .is_some_and(|v| v["tick"] == json!(wrap) && v["to"] == "perch")
            && cues.len() == 3,
        "route did not cross all transitions and wrap"
    );

    // Diverge deliberately for one tick: coincident curves alone cannot detect a hidden
    // JSON write overwriting a correct script override. The authored routine stays attached.
    let needle = "rge.entity.set_routine_pose(st.actor_id, st.routine_handle, time_s)";
    ensure!(
        source.matches(needle).count() == 1,
        "phase negative control needs the existing routine API"
    );
    fs::write(
        &path,
        source.replace(
            needle,
            "rge.entity.set_routine_pose(st.actor_id, st.routine_handle, time_s + 24)",
        ),
    )?;
    ensure!(
        matches!(
            bridge.poll_hot_reload(&mut scripted).as_slice(),
            [ReloadOutcome::Reloaded {
                version: 3,
                called_on_reload: true,
                ..
            }]
        ),
        "phase control failed to reload"
    );
    native.advance_replay(1, &rec);
    bridge.advance_fixed(&mut scripted, 1, Some(&rec));
    bridge.step(&mut scripted, tick_s, [0.0, 0.0], VIEWPORT, false)?;
    let t = scripted.world_t();
    let a = &native.world().actors[ni];
    let b = &scripted.world().actors[si];
    let expected = authored
        .sample(t + 24.0)
        .transform(b.motion().context("no flight")?.model_forward);
    let delta = Vec3::from(a.position(t)).distance(Vec3::from(b.position(t)));
    let applied = scripted.world().scene.shapes[b.shape_index].placement.model;
    ensure!(
        b.routine.is_some()
            && delta.is_finite()
            && delta > 10.0
            && matrix_error(applied, b.place(expected)) < TOL,
        "native routine overwrote the shifted script pose"
    );

    let mut inputs = serde_json::Map::new();
    for p in [PLAY, WORLD, DRAGON_WORLD, ROUTINE, INPUT, SCRIPT] {
        inputs.insert(
            p.into(),
            json!(format!("{:x}", Sha256::digest(fs::read(root.join(p))?))),
        );
    }
    let summary = json!({
        "schema": "agf-arch-m3a-a3-cpu/1", "actor": "dragon", "period_s": period, "tick_hz": rec.tick_hz,
        "compared_ticks": wrap + 1, "wrap_tick": wrap, "successful_reload_tick": reload_tick,
        "rejected_reload_tick": reject_tick, "transition_cues": transitions, "script_audio_cues": cues,
        "native_motion_cue_count_per_route": native_event_count,
        "max_root_matrix_delta": root_max, "max_placement_matrix_delta": model_max, "max_cpu_joint_matrix_delta": joint_max,
        "phase_control_root_distance_m": delta, "trace_sha256": format!("{:x}", trace.finalize()),
        "inputs_sha256": inputs, "gpu": "not_run",
    });
    println!("{summary}");
    Ok(())
}
