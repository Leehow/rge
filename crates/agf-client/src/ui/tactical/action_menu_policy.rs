//! Isolated, opt-in Luau policy for tactical action-menu candidate composition and
//! target-legality rules.
//!
//! Runs in its own sandboxed [`ScriptHost`] and never receives mutable access to `TacticalSim`,
//! collision worlds, or command submission. It only returns selections/verdicts that Rust
//! validates against authoritative backend facts and collision/pick results.

use agf_core::tactical::action_policy::{
    ContextMenuRequest, TacticalActionPolicy, TargetLegalityProbe, TargetLegalityVerdict,
};
use anyhow::Result;
use rge_script::{ScriptConfig, ScriptHost};
use serde::Deserialize;
#[cfg(test)]
use std::{cell::Cell, rc::Rc};

const MODULE: &str = "tactical_action_menu";
const BUNDLED: &str = include_str!("../../../../../examples/scripts/tactical_action_menu.luau");

#[cfg(test)]
#[derive(Default)]
pub(crate) struct ActionMenuPolicyCounters {
    pub(crate) menu_calls: Cell<usize>,
    pub(crate) legality_calls: Cell<usize>,
}

pub(crate) struct ActionMenuPolicy {
    host: ScriptHost,
    #[cfg(test)]
    counters: Rc<ActionMenuPolicyCounters>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum ScriptContextMenuChoice {
    Empty,
    Actions { action_ids: Vec<String> },
}

#[derive(Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
enum ScriptTargetLegality {
    Valid,
    Invalid,
    InvalidReason { reason: String },
}

impl ActionMenuPolicy {
    pub(crate) fn bundled() -> Result<Self> {
        Self::load(BUNDLED)
    }

    pub(crate) fn load(source: &str) -> Result<Self> {
        let mut host = ScriptHost::new(ScriptConfig::default())?;
        host.load_module(MODULE, source)?;
        Ok(Self {
            host,
            #[cfg(test)]
            counters: Rc::new(ActionMenuPolicyCounters::default()),
        })
    }

    #[cfg(test)]
    pub(crate) fn bundled_with_counters() -> Result<(Self, Rc<ActionMenuPolicyCounters>)> {
        Self::load_with_counters(BUNDLED)
    }

    #[cfg(test)]
    pub(crate) fn load_with_counters(
        source: &str,
    ) -> Result<(Self, Rc<ActionMenuPolicyCounters>)> {
        let policy = Self::load(source)?;
        let counters = Rc::clone(&policy.counters);
        Ok((policy, counters))
    }
}

impl TacticalActionPolicy for ActionMenuPolicy {
    fn compose_context_menu(&self, req: &ContextMenuRequest) -> Option<Vec<String>> {
        #[cfg(test)]
        self.counters
            .menu_calls
            .set(self.counters.menu_calls.get() + 1);
        let arg = serde_json::to_value(req).ok()?;
        let val = self
            .host
            .call_json(MODULE, "compose_context_menu", &[arg])
            .ok()?;
        let choice: ScriptContextMenuChoice = serde_json::from_value(val).ok()?;
        match choice {
            ScriptContextMenuChoice::Empty => Some(Vec::new()),
            ScriptContextMenuChoice::Actions { action_ids } => {
                if action_ids.is_empty() {
                    return None;
                }
                Some(action_ids)
            }
        }
    }

    fn check_target_legality(&self, probe: &TargetLegalityProbe) -> Option<TargetLegalityVerdict> {
        #[cfg(test)]
        self.counters
            .legality_calls
            .set(self.counters.legality_calls.get() + 1);
        if !probe.interact_range_m.is_finite()
            || !probe.max_height_delta_m.is_finite()
            || !probe.action.range_m.is_finite()
        {
            return None;
        }
        if let Some(d) = probe.distance_xz_m
            && !d.is_finite()
        {
            return None;
        }
        if let Some(dh) = probe.height_delta_m
            && !dh.is_finite()
        {
            return None;
        }
        let arg = serde_json::to_value(probe).ok()?;
        let val = self
            .host
            .call_json(MODULE, "check_target_legality", &[arg])
            .ok()?;
        let parsed: ScriptTargetLegality = serde_json::from_value(val).ok()?;
        Some(match parsed {
            ScriptTargetLegality::Valid => TargetLegalityVerdict {
                valid: true,
                reason: None,
            },
            ScriptTargetLegality::Invalid => TargetLegalityVerdict {
                valid: false,
                reason: None,
            },
            ScriptTargetLegality::InvalidReason { reason } => TargetLegalityVerdict {
                valid: false,
                reason: Some(reason),
            },
        })
    }
}
