//! Play-only batch selection. The director VM never shares the live world-script HostState.
use super::session::{CamMode, Session};
use anyhow::{Context, Result, ensure};
use rge_script::{ReloadOutcome, ScriptConfig, ScriptHost};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::PathBuf;
use std::time::Instant;

pub(super) const MODULE: &str = "play_camera_director";
const BUNDLED: &str = include_str!("../../../../examples/scripts/play_camera_director.luau");

pub(super) struct Director {
    host: ScriptHost,
    config: ScriptConfig,
    path: Option<PathBuf>,
    last_attempt: Option<Result<String, String>>,
    version: u64,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Choice {
    mode: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    slot: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<String>,
}

impl Choice {
    fn player() -> Self {
        Self {
            mode: "player".into(),
            slot: None,
            id: None,
        }
    }

    fn resolve(&self, follow: &[String], cinematic: &[String]) -> Result<CamMode> {
        if self.mode == "player" {
            ensure!(
                self.slot.is_none() && self.id.is_none(),
                "invalid player choice"
            );
            return Ok(CamMode::Player);
        }
        let (names, to_mode): (_, fn(usize) -> CamMode) = match self.mode.as_str() {
            "follow" => (follow, CamMode::Follow),
            "cinematic" => (cinematic, CamMode::Cinematic),
            _ => anyhow::bail!("unknown camera mode `{}`", self.mode),
        };
        let index = self.slot.and_then(|slot| slot.checked_sub(1));
        let index = index
            .filter(|&i| names.get(i).is_some_and(|id| Some(id) == self.id.as_ref()))
            .context("camera ID and slot do not match a resolved choice")?;
        Ok(to_mode(index))
    }
}

impl Director {
    pub(super) fn new(
        config: ScriptConfig,
        path: Option<PathBuf>,
        session: &Session,
    ) -> Result<Self> {
        Ok(Self {
            host: Self::load(&config, BUNDLED, session)?,
            config,
            path,
            last_attempt: None,
            version: 1,
        })
    }

    fn load(config: &ScriptConfig, source: &str, session: &Session) -> Result<ScriptHost> {
        let mut host = ScriptHost::new(config.clone())?;
        host.load_module(MODULE, source)?;
        // Validate the export and result before swapping VMs. No live input is consumed here.
        Self::choose(&host, session, &[])?;
        Ok(host)
    }

    pub(super) fn poll_reload(&mut self, session: &Session) -> Option<ReloadOutcome> {
        let path = self.path.as_ref()?;
        let attempt = std::fs::read_to_string(path).map_err(|e| format!("read director: {e}"));
        if self.last_attempt.as_ref() == Some(&attempt) {
            return None;
        }
        let start = Instant::now();
        let candidate = match &attempt {
            Ok(source) => Self::load(&self.config, source, session).map_err(|e| format!("{e:#}")),
            Err(e) => Err(e.clone()),
        };
        self.last_attempt = Some(attempt);
        let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
        Some(match candidate {
            Ok(host) => {
                self.host = host;
                self.version += 1;
                ReloadOutcome::Reloaded {
                    module: MODULE.into(),
                    version: self.version,
                    called_on_reload: false,
                    elapsed_ms,
                }
            }
            Err(error) => ReloadOutcome::RolledBack {
                module: MODULE.into(),
                version: self.version,
                elapsed_ms,
                error,
            },
        })
    }

    fn choose(host: &ScriptHost, session: &Session, pressed: &[&str]) -> Result<CamMode> {
        let follow = session.follow_camera_names();
        let cinematic = session.cinematic_camera_names();
        let active = match session.mode {
            CamMode::Player => Choice::player(),
            CamMode::Follow(i) => Choice {
                mode: "follow".into(),
                slot: Some(i + 1),
                id: Some(follow[i].clone()),
            },
            CamMode::Cinematic(i) => Choice {
                mode: "cinematic".into(),
                slot: Some(i + 1),
                id: Some(cinematic[i].clone()),
            },
        };
        let view = json!({
            "tick": session.sim.tick, "pressed": pressed, "active": active,
            "follow": follow, "cinematic": cinematic,
        });
        let result = host.call_json(MODULE, "choose_camera", &[view])?;
        let choice: Choice = serde_json::from_value(result).context("invalid camera choice")?;
        choice.resolve(&follow, &cinematic)
    }

    pub(super) fn apply(&self, session: &mut Session) {
        // An explicit M2b pose override owns the view until released.
        if session.script_camera.is_some() {
            return;
        }
        let presses: Vec<_> = session
            .sim
            .pressed
            .iter()
            .map(String::as_str)
            .filter(|a| matches!(*a, "toggle_camera" | "cycle_cinematic"))
            .collect();
        if presses.is_empty() {
            return;
        }
        match Self::choose(&self.host, session, &presses) {
            Ok(mode) => session.mode = mode,
            Err(e) => session
                .diagnostics
                .push(format!("camera director: {e:#} (kept active camera)")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_choices_have_exact_json_shape() {
        let mut host = ScriptHost::new(ScriptConfig::default()).unwrap();
        host.load_module(MODULE, BUNDLED).unwrap();

        for (action, count, expected) in [
            (
                "toggle_camera",
                1,
                json!({"mode": "follow", "slot": 1, "id": "chase"}),
            ),
            (
                "cycle_cinematic",
                1,
                json!({"mode": "cinematic", "slot": 1, "id": "hero"}),
            ),
            ("toggle_camera", 2, json!({"mode": "player"})),
            ("cycle_cinematic", 2, json!({"mode": "player"})),
        ] {
            let batch = json!({
                "tick": 1,
                "pressed": vec![action; count],
                "active": Choice::player(),
                "follow": ["chase"],
                "cinematic": ["hero"],
            });
            let actual = host.call_json(MODULE, "choose_camera", &[batch]).unwrap();
            assert_eq!(actual, expected, "{action} × {count}");
        }
    }
}
