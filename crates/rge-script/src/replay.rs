//! Deterministic replay harness integrating `rge-script` with `agf-core` (`Clock`, `Replica`,
//! `InputMapper` / `InputRecording`, and `Routine`).
use crate::{ScriptConfig, ScriptHost};
use agf_core::play::input::{InputMap, InputMapper, InputRecording};
use agf_core::replay::Replica;
use agf_protocol::Envelope;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// Canonical deterministic summary produced at the end of a replay run.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReplayReport {
    pub seed: u64,
    pub ticks: u64,
    pub time_s: f64,
    pub rng_draws: u64,
    pub replica_seq: u64,
    pub replica_revision: Option<u64>,
    pub replica_ready: bool,
    pub digest_sha256: String,
    pub snapshot: Value,
}

/// Pure-CPU deterministic replay session uniting `agf-core` protocol replay, fixed-tick input
/// replay, and sandboxed Luau script execution under one engine seed.
pub struct ScriptReplaySession {
    pub host: ScriptHost,
    pub replica: Replica,
    pub mapper: Option<InputMapper>,
}

impl ScriptReplaySession {
    pub fn new(seed: u64, tick_hz: f32) -> Result<Self> {
        let cfg = ScriptConfig {
            seed,
            tick_hz,
            ..ScriptConfig::default()
        };
        Ok(Self {
            host: ScriptHost::new(cfg)?,
            replica: Replica::default(),
            mapper: None,
        })
    }

    pub fn with_input_map(mut self, map: InputMap) -> Self {
        self.mapper = Some(InputMapper::new(map));
        self
    }

    /// Apply a server protocol envelope to the `agf-core` replica and mirror its inspected semantic
    /// view into the read-only `/replica` projection (C4) so scripts cannot overwrite committed facts.
    pub fn apply_envelope(&mut self, envelope: Envelope, now_ms: u64) -> Result<()> {
        self.replica.apply_at(envelope, now_ms)?;
        let inspected = self.replica.inspect();
        self.host.state_mut().set_replica_view(inspected);
        Ok(())
    }

    /// Replay a recorded input stream for `recording.length_ticks()` fixed ticks, invoking all
    /// registered Luau `on_frame` callbacks on every tick.
    pub fn run_recording(&mut self, recording: &InputRecording) -> Result<ReplayReport> {
        recording.validate()?;
        let total_ticks = recording.length_ticks();
        let dt = 1.0 / recording.tick_hz;
        for tick in 0..total_ticks {
            if let Some(mapper) = &mut self.mapper {
                for ev in recording.at(tick) {
                    mapper.event(ev);
                }
                let frame = mapper.frame(dt);
                self.host.set_input_frame(frame);
            }
            self.host.tick()?;
        }
        self.finalize()
    }

    /// Step `ticks` fixed simulation ticks without an input recording.
    pub fn run_ticks(&mut self, ticks: u64) -> Result<ReplayReport> {
        for _ in 0..ticks {
            self.host.tick()?;
        }
        self.finalize()
    }

    /// Compute a canonical SHA-256 replay digest over the engine clock, RNG draw count, entity
    /// transforms/states, camera pose, world JSON, logs, emitted events, audio commands, and
    /// `agf-core::Replica::inspect()`.
    pub fn finalize(&self) -> Result<ReplayReport> {
        let st = self.host.state();
        let total_draws = st.total_rng_draws();
        let snapshot = json!({
            "seed": st.clock.seed,
            "tick": st.clock.tick,
            "time_s": st.time_s,
            "rng_draws": total_draws,
            "entities": st.entities,
            "cameras": st.cameras,
            "active_camera": st.active_camera,
            "world_revision": st.world_revision,
            "world_json": st.world_json,
            "ui_data": st.ui_data,
            "audio_commands": st.audio_commands,
            "logs": st.logs,
            "emitted_events": st.emitted_events,
            "replica": self.replica.inspect(),
        });
        let canonical = serde_json::to_vec(&snapshot)?;
        let mut hasher = Sha256::new();
        hasher.update(&canonical);
        let digest = hasher.finalize();
        let mut hex = String::with_capacity(64);
        for b in digest {
            use std::fmt::Write;
            let _ = write!(&mut hex, "{b:02x}");
        }
        Ok(ReplayReport {
            seed: st.clock.seed,
            ticks: st.clock.tick,
            time_s: st.time_s,
            rng_draws: total_draws,
            replica_seq: self.replica.seq,
            replica_revision: self.replica.revision,
            replica_ready: self.replica.ready,
            digest_sha256: hex,
            snapshot,
        })
    }
}
