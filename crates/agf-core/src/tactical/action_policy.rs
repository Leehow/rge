//! Read-only decision seam for tactical action-menu candidate composition and target-legality
//! rules.
//!
//! External policies (such as an isolated Luau VM in `agf-client`) receive read-only snapshots
//! and return only selections/verdicts. Rust keeps picking, collision checks, intent lifecycle,
//! command submission, and execution, validates every returned decision against authoritative
//! backend facts and collision state, and falls back to the built-in Rust rules whenever no
//! policy is attached or a policy returns an invalid verdict.

use super::commands::actions_for_target;
use super::data::{ActionDef, TargetKind};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const DEFAULT_MAX_GROUND_HEIGHT_DELTA_M: f32 = 2.5;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ActionSummary {
    pub id: String,
    pub target: TargetKind,
    pub range_m: f32,
    pub available: bool,
    pub verbs: Vec<String>,
}

impl ActionSummary {
    pub fn from_def(a: &ActionDef) -> Self {
        Self {
            id: a.id.clone(),
            target: a.target,
            range_m: a.range_m,
            available: a.available(),
            verbs: a.verbs.clone(),
        }
    }

    pub fn answers(&self, verbs: &[String]) -> bool {
        if self.verbs.is_empty() {
            verbs.iter().any(|v| v == &self.id)
        } else {
            self.verbs.iter().any(|v| verbs.contains(v))
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ContextMenuRequest {
    pub actor_id: String,
    pub target_id: String,
    pub target_verbs: Vec<String>,
    pub target_hostile: bool,
    pub actions: Vec<ActionSummary>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetPickKind {
    Actor,
    Object,
    Ground,
    Blocked,
    None,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TargetLegalityProbe {
    pub actor_id: String,
    pub action: ActionSummary,
    pub interact_range_m: f32,
    pub max_height_delta_m: f32,
    pub pick_kind: TargetPickKind,
    pub target_id: Option<String>,
    pub target_verbs: Vec<String>,
    pub target_hostile: bool,
    pub has_point: bool,
    pub distance_xz_m: Option<f32>,
    pub height_delta_m: Option<f32>,
    pub arc_clear: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetLegalityVerdict {
    pub valid: bool,
    pub reason: Option<String>,
}

/// Optional decision policy plugged into [`super::sim::TacticalSim`].
/// Returning `None` rejects the policy output and falls back to the built-in Rust rules.
pub trait TacticalActionPolicy {
    fn compose_context_menu(&self, req: &ContextMenuRequest) -> Option<Vec<String>>;
    fn check_target_legality(&self, probe: &TargetLegalityProbe) -> Option<TargetLegalityVerdict>;
}

/// Built-in Rust candidate composition for a target's context action menu.
pub fn default_context_actions(actions: &[ActionDef], target_verbs: &[String]) -> Vec<ActionDef> {
    actions_for_target(actions, target_verbs).into_iter().cloned().collect()
}

/// Validate a policy's selected context-menu action IDs against authoritative actor actions.
/// Rejects targeting self, unknown/forged action IDs, duplicate IDs, and `SelfTarget` actions.
pub fn validate_context_menu_selection(
    actor_id: &str,
    target_id: &str,
    actions: &[ActionDef],
    selected_ids: &[String],
) -> Option<Vec<ActionDef>> {
    if actor_id == target_id && !selected_ids.is_empty() {
        return None;
    }
    let mut seen = HashSet::with_capacity(selected_ids.len());
    let mut out = Vec::with_capacity(selected_ids.len());
    for id in selected_ids {
        if !seen.insert(id.as_str()) {
            return None;
        }
        let action = actions.iter().find(|a| a.id == *id)?;
        if !action.needs_target() {
            return None;
        }
        out.push(action.clone());
    }
    Some(out)
}

/// Built-in Rust target-legality rules matching [`super::sim::TacticalSim::update_targeting`].
pub fn default_target_legality(probe: &TargetLegalityProbe) -> TargetLegalityVerdict {
    match probe.action.target {
        TargetKind::SelfTarget => TargetLegalityVerdict { valid: true, reason: None },
        TargetKind::Single => {
            let Some(id) = probe.target_id.as_deref() else {
                return TargetLegalityVerdict { valid: false, reason: None };
            };
            if id == probe.actor_id {
                return TargetLegalityVerdict { valid: false, reason: None };
            }
            let valid = probe.action.answers(&probe.target_verbs);
            TargetLegalityVerdict { valid, reason: (!valid).then(|| "not a valid target".into()) }
        }
        TargetKind::GroundPoint => {
            if !probe.has_point {
                return TargetLegalityVerdict { valid: false, reason: None };
            }
            let (Some(d), Some(dh), Some(arc_clear)) = (probe.distance_xz_m, probe.height_delta_m, probe.arc_clear) else {
                return TargetLegalityVerdict { valid: false, reason: None };
            };
            let range = if probe.action.range_m > 0.0 { probe.action.range_m } else { probe.interact_range_m };
            let valid = d <= range && arc_clear && dh < probe.max_height_delta_m;
            let reason = if d > range {
                Some(format!("out of range ({d:.1} m > {range:.1} m)"))
            } else if !arc_clear {
                Some("blocked".into())
            } else {
                None
            };
            TargetLegalityVerdict { valid, reason }
        }
        TargetKind::Cone | TargetKind::Circle => TargetLegalityVerdict { valid: probe.has_point, reason: None },
    }
}

/// Enforce Rust-owned pick and collision invariants on a policy's target-legality verdict.
/// Returns `None` (triggering Rust fallback) when a policy attempts to bypass collision or
/// missing/self targets, or returns an invalid/empty reason.
pub fn validate_target_legality(probe: &TargetLegalityProbe, verdict: TargetLegalityVerdict) -> Option<TargetLegalityVerdict> {
    if let Some(reason) = &verdict.reason
        && (verdict.valid || reason.trim().is_empty())
    {
        return None;
    }
    if verdict.valid {
        match probe.action.target {
            TargetKind::SelfTarget => {}
            TargetKind::Single => {
                let id = probe.target_id.as_deref()?;
                if id == probe.actor_id {
                    return None;
                }
            }
            TargetKind::GroundPoint => {
                if !probe.has_point || probe.pick_kind != TargetPickKind::Ground {
                    return None;
                }
                if probe.arc_clear != Some(true) {
                    return None;
                }
                let d = probe.distance_xz_m?;
                let dh = probe.height_delta_m?;
                if !d.is_finite() || !dh.is_finite() {
                    return None;
                }
            }
            TargetKind::Cone | TargetKind::Circle => {
                if !probe.has_point {
                    return None;
                }
            }
        }
    }
    Some(verdict)
}

#[cfg(test)]
mod tests {
    use super::super::data::Cost;
    use super::*;

    fn sample_actions() -> Vec<ActionDef> {
        let mk = |id: &str, target: TargetKind, range_m: f32, verbs: &[&str]| ActionDef {
            id: id.into(),
            name: id.into(),
            icon: None,
            range_m,
            target,
            area: None,
            cost: Cost { label: "1".into(), available: true, reason: None },
            anim: None,
            sound: None,
            effect_hook: None,
            verbs: verbs.iter().map(|v| (*v).to_string()).collect(),
        };
        vec![
            mk("walk", TargetKind::SelfTarget, 0.0, &[]),
            mk("jump", TargetKind::GroundPoint, 4.5, &[]),
            mk("swing", TargetKind::Single, 2.0, &["attack"]),
            mk("examine", TargetKind::Single, 30.0, &["examine"]),
        ]
    }

    #[test]
    fn context_menu_validation_accepts_reordered_subset_and_rejects_forged_duplicate_or_self() {
        let acts = sample_actions();
        let reordered = validate_context_menu_selection("hero", "dragon", &acts, &["examine".into(), "swing".into()]).unwrap();
        let ids: Vec<_> = reordered.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, vec!["examine", "swing"]);

        let empty = validate_context_menu_selection("hero", "dragon", &acts, &[]).unwrap();
        assert!(empty.is_empty());

        // Forged action ID rejected.
        assert!(validate_context_menu_selection("hero", "dragon", &acts, &["forged_nuke".into()]).is_none());
        // Duplicate action ID rejected.
        assert!(validate_context_menu_selection("hero", "dragon", &acts, &["swing".into(), "swing".into()]).is_none());
        // SelfTarget action on a target menu rejected.
        assert!(validate_context_menu_selection("hero", "dragon", &acts, &["walk".into()]).is_none());
        // Targeting self with non-empty actions rejected.
        assert!(validate_context_menu_selection("hero", "hero", &acts, &["swing".into()]).is_none());
    }

    #[test]
    fn target_legality_validation_blocks_collision_and_missing_target_bypasses() {
        let acts = sample_actions();
        let jump = ActionSummary::from_def(&acts[1]);
        let swing = ActionSummary::from_def(&acts[2]);

        let blocked_jump = TargetLegalityProbe {
            actor_id: "hero".into(),
            action: jump.clone(),
            interact_range_m: 1.6,
            max_height_delta_m: DEFAULT_MAX_GROUND_HEIGHT_DELTA_M,
            pick_kind: TargetPickKind::Ground,
            target_id: None,
            target_verbs: vec![],
            target_hostile: false,
            has_point: true,
            distance_xz_m: Some(2.0),
            height_delta_m: Some(0.0),
            arc_clear: Some(false),
        };
        assert_eq!(
            default_target_legality(&blocked_jump),
            TargetLegalityVerdict { valid: false, reason: Some("blocked".into()) }
        );
        // Policy cannot override Rust collision `arc_clear == false` to valid.
        assert!(validate_target_legality(&blocked_jump, TargetLegalityVerdict { valid: true, reason: None }).is_none());

        let self_swing = TargetLegalityProbe {
            actor_id: "hero".into(),
            action: swing,
            interact_range_m: 1.6,
            max_height_delta_m: DEFAULT_MAX_GROUND_HEIGHT_DELTA_M,
            pick_kind: TargetPickKind::Actor,
            target_id: Some("hero".into()),
            target_verbs: vec!["attack".into()],
            target_hostile: false,
            has_point: true,
            distance_xz_m: Some(0.0),
            height_delta_m: Some(0.0),
            arc_clear: None,
        };
        assert_eq!(
            default_target_legality(&self_swing),
            TargetLegalityVerdict { valid: false, reason: None }
        );
        // Policy cannot mark self valid on Single target.
        assert!(validate_target_legality(&self_swing, TargetLegalityVerdict { valid: true, reason: None }).is_none());
        // Blank invalid reason is rejected.
        assert!(validate_target_legality(&self_swing, TargetLegalityVerdict { valid: false, reason: Some("   ".into()) }).is_none());
        // Contradictory valid=true with reason is rejected.
        assert!(validate_target_legality(&blocked_jump, TargetLegalityVerdict { valid: true, reason: Some("ok".into()) }).is_none());
    }
}
