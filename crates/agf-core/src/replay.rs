use agf_protocol::{Delivery, Envelope, count};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{collections::BTreeSet, sync::Arc};

#[derive(Default)]
pub struct Replica {
    pub transient: crate::transient::Transient,
    pub seq: u64,
    pub revision: Option<u64>,
    pub ready: bool,
    view: Arc<Value>,
    indices: crate::transaction::Indices,
    diagnostics: std::collections::VecDeque<String>,
    allow_snapshot: bool,
    identity: Option<(String, String)>,
    needs_snapshot: bool,
}
pub(super) fn values<'a>(v: &'a Value, key: &str) -> Result<&'a Vec<Value>> {
    v[key]
        .as_array()
        .with_context(|| format!("missing array {key}"))
}
pub(super) fn unique(items: &[Value], field: &str) -> Result<()> {
    let mut ids = BTreeSet::new();
    for item in items {
        let id = item[field].as_str().context("missing id")?;
        ensure!(ids.insert(id), "duplicate id {id}");
    }
    Ok(())
}
fn validate(view: &Value) -> Result<()> {
    agf_protocol::wire::validate_view(view)?;
    unique(values(view, "entities")?, "id")?;
    unique(values(view, "overlays")?, "id")?;
    unique(values(&view["ui"], "log")?, "message_id")?;
    validate_fog(&view["visibility"])
}
pub(super) fn validate_fog(fog: &Value) -> Result<()> {
    match fog["mode"].as_str() {
        Some("all") => {}
        Some("grid") => {
            let cells = count(&fog["width"])?
                .checked_mul(count(&fog["height"])?)
                .context("grid overflow")?;
            let explored: BTreeSet<_> = values(fog, "explored_cells")?
                .iter()
                .map(count)
                .collect::<Result<_>>()?;
            ensure!(
                explored.iter().all(|v| *v < cells),
                "explored cell out of bounds"
            );
            for v in values(fog, "visible_cells")? {
                ensure!(
                    explored.contains(&count(v)?),
                    "visible cell outside explored set"
                );
            }
        }
        _ => bail!("unsupported visibility"),
    }
    Ok(())
}
impl Replica {
    fn diagnose(&mut self, code: &str) {
        if self.diagnostics.len() == 64 {
            self.diagnostics.pop_front();
        }
        self.diagnostics.push_back(code.to_owned());
    }
    pub fn disconnected(&mut self) {
        self.synchronize(false);
        self.diagnose("TRANSPORT_DISCONNECTED");
    }
    pub fn shared_view(&self) -> Arc<Value> {
        Arc::clone(&self.view)
    }
    pub fn synchronize(&mut self, force_snapshot: bool) {
        self.transient.disconnect();
        self.ready = false;
        self.needs_snapshot = force_snapshot;
        self.allow_snapshot = true;
    }
    pub fn view(&self) -> &Value {
        &self.view
    }
    pub fn inspect(&self) -> Value {
        let mut entities = serde_json::Map::new();
        if let Some(items) = self.view["entities"].as_array() {
            for item in items {
                if let Some(id) = item["object_id"].as_str() {
                    entities.insert(id.into(), item.clone());
                }
            }
        }
        json!({"diagnostics":{"codes":self.diagnostics},"semantic":{"seq":self.seq,"revision":self.revision,"ready":self.ready,"presentation_effect_count":self.transient.effect_count,"entities_by_object":entities}})
    }
    pub fn apply(&mut self, e: Envelope) -> Result<()> {
        self.apply_at(e, 0)
    }
    pub fn apply_at(&mut self, e: Envelope, now_ms: u64) -> Result<()> {
        self.apply_received(e, now_ms, now_ms)
    }
    /// Live transport preserves receipt time while the replica consumer is busy.
    pub fn apply_received(&mut self, e: Envelope, received_ms: u64, now_ms: u64) -> Result<()> {
        let result = self.apply_inner(e, received_ms, now_ms);
        if let Err(err) = &result {
            self.diagnose(&err.to_string());
            self.synchronize(true);
        }
        result
    }
    fn apply_inner(&mut self, e: Envelope, received_ms: u64, now_ms: u64) -> Result<()> {
        let _perf_apply = crate::perf::span("protocol.apply");
        let mut e = e.into_fields();
        let identity = (e.session_id, e.epoch);
        if self.identity.as_ref() == Some(&identity) && e.seq <= self.seq {
            return Ok(());
        }
        let p = &mut e.payload;
        if e.kind == "view.snapshot" {
            ensure!(
                self.identity.is_none() || self.allow_snapshot,
                "unexpected snapshot"
            );
            let rev = count(&p["revision"])?;
            ensure!(
                self.identity.as_ref() != Some(&identity) || self.revision.is_none_or(|r| rev >= r),
                "stale snapshot"
            );
            validate(&p["view"])?;
            if self.identity.as_ref() != Some(&identity) {
                self.transient = Default::default();
            } else {
                self.transient.disconnect();
            }
            self.indices = crate::transaction::Indices::from_view(&p["view"]);
            self.view = Arc::new(p["view"].take());
            self.identity = Some(identity);
            self.revision = Some(rev);
            self.ready = false;
            self.needs_snapshot = false;
        } else {
            ensure!(
                !self.needs_snapshot
                    && self.identity.as_ref() == Some(&identity)
                    && e.seq == self.seq + 1,
                "stream needs snapshot"
            );
            match e.kind.as_str() {
                "view.patch" => {
                    let base = count(&p["base_revision"])?;
                    let rev = count(&p["revision"])?;
                    ensure!(
                        Some(base) == self.revision && rev == base + 1,
                        "revision mismatch"
                    );
                    let ops = std::mem::take(
                        p["ops"]
                            .as_array_mut()
                            .context("missing patch operations")?,
                    );
                    crate::perf::record_protocol_ops(ops.len() as u64);
                    self.indices.patch(&mut self.view, ops)?;
                    self.revision = Some(rev);
                }
                "session.notice"
                    if p["code"] == "sync_complete" && matches!(e.delivery, Delivery::Live) =>
                {
                    self.allow_snapshot = false;
                    self.ready = true
                }
                "narration.delta" if matches!(e.delivery, Delivery::Live) => {
                    self.transient.delta(p, &self.view)?
                }
                "presentation" if matches!(e.delivery, Delivery::Live) => {
                    self.transient.enqueue(p, received_ms)?
                }
                "session.notice" | "command.result" | "narration.delta" | "presentation" => {}
                _ => bail!("unknown server message {}", e.kind),
            }
        }
        self.transient
            .refresh(&self.view, self.revision.unwrap_or(0), now_ms);
        self.seq = e.seq;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ready() -> Replica {
        let mut replica = Replica::default();
        for line in include_str!("../../../examples/happy-path.trace.jsonl")
            .lines()
            .take(2)
        {
            replica.apply(Envelope::decode(line).unwrap()).unwrap();
        }
        replica
    }
    #[test]
    fn invalid_final_op_discards_whole_transaction() {
        let mut replica = ready();
        let initial = replica.view().clone();
        let bad = Envelope::decode(include_str!(
            "../../../examples/invalid/atomic-invalid-remove.json"
        ))
        .unwrap();
        assert!(replica.apply(bad).is_err());
        assert_eq!(replica.view(), &initial);
        assert_eq!(replica.seq, 2);
        assert!(!replica.ready);
    }
    #[test]
    fn replayed_notice_cannot_unlock_input() {
        let mut replica = Replica::default();
        let mut trace = include_str!("../../../examples/happy-path.trace.jsonl").lines();
        replica
            .apply(Envelope::decode(trace.next().unwrap()).unwrap())
            .unwrap();
        let msg = trace.next().unwrap().replace("\"live\"", "\"replay\"");
        replica.apply(Envelope::decode(&msg).unwrap()).unwrap();
        assert!(!replica.ready);
    }
}

#[cfg(test)]
mod transient_tests {
    use super::*;
    fn msg(line: usize, seq: u64, changes: Value) -> Envelope {
        let mut m: Value = serde_json::from_str(
            include_str!("../../../examples/happy-path.trace.jsonl")
                .lines()
                .nth(line)
                .unwrap(),
        )
        .unwrap();
        m["seq"] = json!(seq);
        for (k, v) in changes.as_object().unwrap() {
            m["payload"][k] = v.clone();
        }
        Envelope::decode(&m.to_string()).unwrap()
    }
    fn ready() -> Replica {
        let mut r = Replica::default();
        r.apply(msg(0, 1, json!({}))).unwrap();
        r.apply(msg(1, 2, json!({}))).unwrap();
        r
    }
    #[test]
    fn cue_waits_for_committed_revision_or_expires() {
        for (time, target, expected) in [
            (299, "view-door", 1),
            (300, "view-door", 0),
            (299, "missing", 0),
        ] {
            let mut r = ready();
            let effect = || msg(4, 3, json!({"target_view_id":target,"ttl_ms":200}));
            r.apply_at(effect(), 100).unwrap();
            assert_eq!(r.transient.effect_count, 0);
            r.apply_at(msg(2, 4, json!({})), time).unwrap();
            assert_eq!(r.transient.effect_count, expected);
            let mut duplicate = effect();
            duplicate.resequence(5).unwrap();
            r.apply_at(duplicate, time + 1).unwrap();
            let mut replay = msg(4, 6, json!({"event_id":"other"}));
            replay.mark_replay();
            r.apply_at(replay, time + 2).unwrap();
            assert_eq!(r.transient.effect_count, expected);
        }
    }
    #[test]
    fn queued_live_cue_expires_from_receipt() {
        let mut r = ready();
        let cue = msg(4, 3, json!({"after_revision": 0, "ttl_ms": 200}));
        r.apply_received(cue, 100, 300).unwrap();
        assert_eq!(r.seq, 3);
        assert_eq!(r.transient.effect_count, 0);
    }
    #[test]
    fn draft_requires_contiguous_live_chunks_and_retires_on_commit() {
        let mut r = ready();
        for (seq, index, t) in [(3, 0, "甲"), (4, 0, "重复"), (5, 2, "空缺"), (6, 1, "乙")] {
            r.apply(msg(5, seq, json!({"chunk_index":index,"text":t})))
                .unwrap();
        }
        assert_eq!(r.transient.drafts["msg-next"].text, "甲乙");
        assert_eq!(r.revision, Some(0));
        r.apply(msg(2, 7, json!({}))).unwrap();
        r.apply(msg(6, 8, json!({}))).unwrap();
        assert!(r.transient.drafts.is_empty());
        r.apply(msg(5, 9, json!({}))).unwrap();
        assert!(r.transient.drafts.is_empty());
    }
}
