//! Isolated, opt-in HUD display policy. It cannot mutate the live tactical simulation.

use anyhow::Result;
use rge_script::{ScriptConfig, ScriptHost};
use serde_json::json;

const MODULE: &str = "tactical_ground_cursor";
const BUNDLED: &str = include_str!("../../../../../examples/scripts/tactical_ground_cursor.luau");

pub(crate) struct GroundCursorPolicy {
    host: ScriptHost,
    #[cfg(test)]
    pub(crate) calls: std::cell::Cell<usize>,
}

impl GroundCursorPolicy {
    pub(crate) fn bundled() -> Result<Self> {
        Self::load(BUNDLED)
    }

    pub(crate) fn load(source: &str) -> Result<Self> {
        let mut host = ScriptHost::new(ScriptConfig::default())?;
        host.load_module(MODULE, source)?;
        Ok(Self {
            host,
            #[cfg(test)]
            calls: std::cell::Cell::new(0),
        })
    }

    pub(crate) fn choose_walk(
        &self,
        selection: &[String],
        walk_mode: bool,
        distance_m: f32,
        run_threshold_m: f32,
    ) -> Option<bool> {
        if !distance_m.is_finite() || !run_threshold_m.is_finite() {
            return None;
        }
        let snapshot = json!({
            "selected_actor_ids": selection,
            "walk_mode": walk_mode,
            "distance_m": distance_m,
            "run_threshold_m": run_threshold_m,
        });
        #[cfg(test)]
        self.calls.set(self.calls.get() + 1);
        let style = self
            .host
            .call_json(MODULE, "ground_style", &[snapshot])
            .ok()?;
        match style.as_str()? {
            "walk" => Some(true),
            "run" => Some(false),
            _ => None,
        }
    }
}
