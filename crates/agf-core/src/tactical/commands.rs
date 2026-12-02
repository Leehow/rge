//! Tactical commands on the wire (contract §4, §5, §6; docs/03 §8–9): `move` and `action`
//! inputs of a `player.command`, a command tracker with `command_id` retry semantics, the
//! backend trait the simulation talks to, and the local demo authority that serves the castle
//! demo's actions.
//!
//! Retry rule (docs/03 §9): a command keeps its `command_id` for every resend; a result that
//! does not arrive is queried, and an `unknown` status is never "fixed" by issuing the same
//! intent under a new id. Only a new player intent gets a new id.
use super::data::{ActionDef, TacticalFacts, TurnMode};
use glam::Vec3;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};

/// The tactical part of a player command's `input`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TacticalInputKind {
    /// Walk the given path (map positions); `gait` is `walk` or `run`.
    Move { path: Vec<[f32; 3]>, gait: String },
    /// One action on an object, a point, or nothing (self).
    Action { action_id: String, target: Option<String>, point: Option<[f32; 3]> },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TacticalCommand {
    pub command_id: String,
    pub actor: String,
    pub input: TacticalInputKind,
}
impl TacticalCommand {
    /// The `player.command` wire form (docs/03 §8). World metres map to `{u, v, h}` with
    /// `meters_per_map_unit` (u = x, v = z, h = y).
    pub fn to_wire(&self, session_id: &str, epoch: &str, observed_revision: u64, meters_per_map_unit: f32) -> Value {
        let m = meters_per_map_unit.max(1e-6);
        let pos = |p: &[f32; 3]| json!({"u": p[0] / m, "v": p[2] / m, "h": p[1] / m});
        let input = match &self.input {
            TacticalInputKind::Move { path, gait } => json!({"kind": "move", "path": path.iter().map(pos).collect::<Vec<_>>(), "gait": gait}),
            TacticalInputKind::Action { action_id, target, point } => {
                let mut targets = Vec::new();
                if let Some(t) = target {
                    targets.push(json!({"kind": "object", "object_id": t}));
                }
                if let Some(p) = point {
                    targets.push(json!({"kind": "point", "scene_id": "main", "position": pos(p)}));
                }
                json!({"kind": "action", "action_id": action_id, "targets": targets, "args": {}})
            }
        };
        json!({"protocol": "agf/0.1", "type": "player.command", "session_id": session_id, "epoch": epoch, "command_id": self.command_id,
               "observed_revision": observed_revision, "actor_ids": [self.actor], "input": input})
    }
}

/// What the backend answered.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Outcome {
    /// Accepted as sent.
    Accepted,
    /// Accepted but cut short (movement budget): the path actually granted.
    Clipped { path: Vec<[f32; 3]>, reason: String },
    Rejected { code: String, message: String },
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CommandOutcome {
    pub command_id: String,
    pub outcome: Outcome,
}

/// Status of a command the client asks about (docs/03 §9: pending, terminal, unknown).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum CommandStatus {
    Pending,
    Terminal(Outcome),
    Unknown,
}

/// The backend as the tactical simulation sees it: an HTTP session adapter or the local demo
/// authority. All calls are non-blocking; results come back through `poll`.
pub trait TacticalBackend: Send {
    fn facts(&self) -> &TacticalFacts;
    /// Send (or resend with the same id) a command.
    fn submit(&mut self, cmd: &TacticalCommand, tick: u64);
    /// Results that arrived by `tick`.
    fn poll(&mut self, tick: u64) -> Vec<CommandOutcome>;
    fn status(&self, command_id: &str) -> CommandStatus;
    /// The authoritative position of an actor, when the backend reports one.
    fn position(&self, _actor: &str) -> Option<Vec3> {
        None
    }
    fn end_turn(&mut self, _tick: u64) {}
}

/// Pending commands with their original payload (resends reuse id and payload).
#[derive(Clone, Debug, Default)]
pub struct CommandTracker {
    pub pending: BTreeMap<String, (TacticalCommand, u64)>,
    pub done: VecDeque<(String, Outcome)>,
    next: u64,
    /// Prefix for generated ids (session-unique; tests use a fixed one).
    pub prefix: String,
    /// Resend after this many ticks without a result.
    pub resend_ticks: u64,
    pub resends: u64,
}
impl CommandTracker {
    pub fn new(prefix: &str) -> Self {
        Self { prefix: prefix.into(), resend_ticks: 240, ..Default::default() }
    }
    /// A new player intent: a new id.
    pub fn issue(&mut self, actor: &str, input: TacticalInputKind, tick: u64, backend: &mut dyn TacticalBackend) -> String {
        self.next += 1;
        let id = format!("{}-{:06}", self.prefix, self.next);
        let cmd = TacticalCommand { command_id: id.clone(), actor: actor.into(), input };
        backend.submit(&cmd, tick);
        self.pending.insert(id.clone(), (cmd, tick));
        id
    }
    /// Collect results; resend overdue commands under the same id after asking for their
    /// status (an `unknown` one stays pending: it is never re-issued under a new id).
    pub fn pump(&mut self, tick: u64, backend: &mut dyn TacticalBackend) -> Vec<CommandOutcome> {
        let out = backend.poll(tick);
        for o in &out {
            self.pending.remove(&o.command_id);
            self.done.push_back((o.command_id.clone(), o.outcome.clone()));
            while self.done.len() > 64 {
                self.done.pop_front();
            }
        }
        let overdue: Vec<String> = self.pending.iter().filter(|(_, (_, t))| tick.saturating_sub(*t) >= self.resend_ticks).map(|(k, _)| k.clone()).collect();
        for id in overdue {
            match backend.status(&id) {
                CommandStatus::Pending => {}
                CommandStatus::Terminal(_) | CommandStatus::Unknown => {
                    let (cmd, t) = self.pending.get_mut(&id).unwrap();
                    backend.submit(cmd, tick);
                    *t = tick;
                    self.resends += 1;
                }
            }
        }
        out
    }
}

/// The local demo authority (ADR-028): stands in for a game backend in the castle demo. It
/// owns the action data, accepts moves (clipping them to the movement budget in turn-based
/// mode), answers after a simulated latency and deduplicates by `command_id` like a real
/// backend (same id + same payload: same result; same id + different payload:
/// `COMMAND_ID_REUSED`).
pub struct DemoBackend {
    pub facts: TacticalFacts,
    /// Simulated round trip (ticks).
    pub latency_ticks: u64,
    queue: Vec<(u64, CommandOutcome)>,
    seen: BTreeMap<String, (TacticalCommand, Option<Outcome>)>,
    /// Metres moved this turn per actor (turn-based).
    spent: BTreeMap<String, f32>,
    /// Commands received (including resends), for tests and reports.
    pub received: Vec<(u64, TacticalCommand)>,
    /// Drop the next N submissions (tests the retry path).
    pub drop_next: u32,
}

impl DemoBackend {
    pub fn new(facts: TacticalFacts, latency_ticks: u64) -> Self {
        Self { facts, latency_ticks, queue: Vec::new(), seen: BTreeMap::new(), spent: BTreeMap::new(), received: Vec::new(), drop_next: 0 }
    }
    fn decide(&mut self, cmd: &TacticalCommand) -> Outcome {
        let turn = &self.facts.turn;
        if turn.mode == TurnMode::TurnBased && turn.active_actor.as_deref() != Some(cmd.actor.as_str()) {
            return Outcome::Rejected { code: "NOT_YOUR_TURN".into(), message: format!("{} is not the active actor", cmd.actor) };
        }
        if !self.facts.in_party(&cmd.actor) {
            return Outcome::Rejected { code: "NOT_CONTROLLABLE".into(), message: format!("{} is not in the party", cmd.actor) };
        }
        match &cmd.input {
            TacticalInputKind::Move { path, .. } => {
                if turn.mode != TurnMode::TurnBased {
                    return Outcome::Accepted;
                }
                let budget = turn.movement_budget_m.unwrap_or(f32::INFINITY) - self.spent.get(&cmd.actor).copied().unwrap_or(0.0);
                let pts: Vec<Vec3> = path.iter().map(|p| Vec3::from(*p)).collect();
                let len: f32 = pts.windows(2).map(|w| w[0].distance(w[1])).sum();
                if len <= budget + 1e-3 {
                    *self.spent.entry(cmd.actor.clone()).or_default() += len;
                    return Outcome::Accepted;
                }
                let granted = super::nav::NavPath::from_points(pts, false).truncated(budget.max(0.0));
                *self.spent.entry(cmd.actor.clone()).or_default() += granted.length_m;
                Outcome::Clipped { path: granted.points.iter().map(|p| p.to_array()).collect(), reason: format!("movement budget {budget:.1} m") }
            }
            TacticalInputKind::Action { action_id, target, .. } => {
                let Some(a) = self.facts.actor(&cmd.actor).and_then(|a| a.actions.iter().find(|x| &x.id == action_id)) else {
                    return Outcome::Rejected { code: "UNKNOWN_ACTION".into(), message: action_id.clone() };
                };
                if !a.available() {
                    return Outcome::Rejected { code: "UNAVAILABLE".into(), message: a.cost.reason.clone().unwrap_or_default() };
                }
                if let Some(t) = target
                    && self.facts.interactable(t).is_none()
                    && self.facts.actor(t).is_none()
                {
                    return Outcome::Rejected { code: "UNKNOWN_TARGET".into(), message: t.clone() };
                }
                Outcome::Accepted
            }
        }
    }
}

impl TacticalBackend for DemoBackend {
    fn facts(&self) -> &TacticalFacts {
        &self.facts
    }
    fn submit(&mut self, cmd: &TacticalCommand, tick: u64) {
        self.received.push((tick, cmd.clone()));
        if self.drop_next > 0 {
            self.drop_next -= 1;
            // Lost in transit: registered nowhere (the client will ask and resend).
            return;
        }
        let outcome = match self.seen.get(&cmd.command_id) {
            Some((prev, _)) if prev != cmd => Outcome::Rejected { code: "COMMAND_ID_REUSED".into(), message: "same command_id, different payload".into() },
            Some((_, Some(done))) => done.clone(),
            Some((_, None)) => return, // already queued
            None => {
                self.seen.insert(cmd.command_id.clone(), (cmd.clone(), None));
                let o = self.decide(cmd);
                self.seen.get_mut(&cmd.command_id).unwrap().1 = Some(o.clone());
                o
            }
        };
        self.queue.push((tick + self.latency_ticks, CommandOutcome { command_id: cmd.command_id.clone(), outcome }));
    }
    fn poll(&mut self, tick: u64) -> Vec<CommandOutcome> {
        let (due, keep): (Vec<_>, Vec<_>) = self.queue.drain(..).partition(|(t, _)| *t <= tick);
        self.queue = keep;
        due.into_iter().map(|(_, o)| o).collect()
    }
    fn status(&self, command_id: &str) -> CommandStatus {
        match self.seen.get(command_id) {
            Some((_, Some(o))) if !self.queue.iter().any(|(_, q)| q.command_id == command_id) => CommandStatus::Terminal(o.clone()),
            Some(_) => CommandStatus::Pending,
            None => CommandStatus::Unknown,
        }
    }
    fn end_turn(&mut self, _tick: u64) {
        let party = self.facts.interaction.party.clone();
        if party.is_empty() {
            return;
        }
        let cur = self.facts.turn.active_actor.clone();
        let i = cur.and_then(|c| party.iter().position(|p| *p == c)).map_or(0, |i| (i + 1) % party.len());
        if i == 0 {
            self.facts.turn.round += 1;
        }
        self.facts.turn.active_actor = Some(party[i].clone());
        self.spent.clear();
    }
}

/// Actions valid for a target, filtered by the target's verbs (context menu, §5).
pub fn actions_for_target<'a>(actions: &'a [ActionDef], verbs: &[String]) -> Vec<&'a ActionDef> {
    actions.iter().filter(|a| a.needs_target() && a.answers(verbs)).collect()
}

#[cfg(test)]
mod tests {
    use super::super::data::*;
    use super::*;

    fn facts() -> TacticalFacts {
        TacticalFacts {
            interaction: InteractionConfig { party: vec!["hero".into()], ..Default::default() },
            actors: vec![ActorInfo {
                id: "hero".into(),
                name: "Hero".into(),
                actions: vec![ActionDef { id: "swing".into(), name: "Swing".into(), icon: None, range_m: 2.0, target: TargetKind::Single, area: None, cost: Cost { label: "1".into(), available: true, reason: None }, anim: None, sound: None, effect_hook: None, verbs: vec!["attack".into()] }],
                interactable: None,
                status: vec![],
            }],
            objects: vec![],
            turn: TurnState::default(),
        }
    }

    #[test]
    fn retry_reuses_the_id_and_the_backend_deduplicates() {
        let mut b = DemoBackend::new(facts(), 5);
        b.drop_next = 1;
        let mut t = CommandTracker::new("test");
        t.resend_ticks = 20;
        let id = t.issue("hero", TacticalInputKind::Move { path: vec![[0.0; 3], [3.0, 0.0, 0.0]], gait: "walk".into() }, 0, &mut b);
        // Lost: nothing by tick 19.
        for k in 0..20 {
            assert!(t.pump(k, &mut b).is_empty());
        }
        // Tick 20: overdue, status unknown, resent with the same id.
        assert!(t.pump(20, &mut b).is_empty());
        assert_eq!(t.resends, 1);
        assert_eq!(b.received.len(), 2);
        assert_eq!(b.received[0].1.command_id, b.received[1].1.command_id);
        let out = t.pump(25, &mut b);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].command_id, id);
        assert_eq!(out[0].outcome, Outcome::Accepted);
        // A duplicate resend gets the stored result, not a second execution.
        let again = b.received[1].1.clone();
        b.submit(&again, 30);
        assert_eq!(b.poll(40), vec![CommandOutcome { command_id: id.clone(), outcome: Outcome::Accepted }]);
        // Same id, different payload: rejected.
        let mut other = b.received[1].1.clone();
        other.input = TacticalInputKind::Move { path: vec![[0.0; 3], [9.0, 0.0, 0.0]], gait: "run".into() };
        b.submit(&other, 41);
        assert!(matches!(&b.poll(60)[0].outcome, Outcome::Rejected { code, .. } if code == "COMMAND_ID_REUSED"));
    }

    #[test]
    fn turn_based_moves_are_clipped_to_the_budget() {
        let mut f = facts();
        f.turn = TurnState { mode: TurnMode::TurnBased, active_actor: Some("hero".into()), movement_budget_m: Some(4.0), round: 1 };
        let mut b = DemoBackend::new(f, 0);
        b.submit(&TacticalCommand { command_id: "a".into(), actor: "hero".into(), input: TacticalInputKind::Move { path: vec![[0.0; 3], [10.0, 0.0, 0.0]], gait: "walk".into() } }, 0);
        match &b.poll(0)[0].outcome {
            Outcome::Clipped { path, .. } => assert!((Vec3::from(*path.last().unwrap()).x - 4.0).abs() < 1e-4),
            o => panic!("{o:?}"),
        }
    }

    #[test]
    fn wire_form_is_a_player_command() {
        let c = TacticalCommand { command_id: "c1".into(), actor: "hero".into(), input: TacticalInputKind::Move { path: vec![[1.0, 2.0, 3.0]], gait: "run".into() } };
        let v = c.to_wire("s", "0f8fad5b-d9cb-469f-a165-70867728950e", 4, 1.0);
        assert_eq!(v["input"]["path"][0], json!({"u": 1.0, "v": 3.0, "h": 2.0}));
        assert_eq!(v["actor_ids"], json!(["hero"]));
        agf_protocol::wire::validate_command(&v).unwrap();
        let a = TacticalCommand { command_id: "c2".into(), actor: "hero".into(), input: TacticalInputKind::Action { action_id: "swing".into(), target: Some("dragon".into()), point: None } };
        agf_protocol::wire::validate_command(&a.to_wire("s", "0f8fad5b-d9cb-469f-a165-70867728950e", 4, 1.0)).unwrap();
    }
}
