//! Ephemeral presentation state. The authoritative view is never mutated here.
use anyhow::{Result, ensure};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Clone, Debug)]
pub struct Cue {
    pub started_ms: u64,
    pub deadline_ms: u64,
    pub payload: Value,
    pub until_ms: u64,
}
#[derive(Clone, Debug)]
pub struct Draft {
    pub text: String,
    next: u64,
}
#[derive(Default, Debug, Clone)]
pub struct Transient {
    pub drafts: BTreeMap<String, Draft>,
    waiting: VecDeque<Cue>,
    pub active: VecDeque<Cue>,
    seen: BTreeSet<String>,
    pub effect_count: u64,
    pub overflow_count: u64,
}
impl Transient {
    pub fn disconnect(&mut self) {
        self.drafts.clear();
        self.waiting.clear();
        self.active.clear();
    }
    pub fn delta(&mut self, p: &Value, view: &Value) -> Result<()> {
        let id = p["message_id"].as_str().unwrap();
        let index = p["chunk_index"].as_u64().unwrap();
        if view["ui"]["log"]
            .as_array()
            .is_some_and(|log| log.iter().any(|m| m["message_id"] == id))
        {
            return Ok(());
        }
        if !self.drafts.contains_key(id) {
            if index != 0 {
                return Ok(());
            }
            ensure!(self.drafts.len() < 256, "NARRATION_BUFFER_LIMIT");
            self.drafts.insert(
                id.into(),
                Draft {
                    text: String::new(),
                    next: 0,
                },
            );
        }
        let draft = self.drafts.get_mut(id).unwrap();
        if index == draft.next {
            let text = p["text"].as_str().unwrap();
            ensure!(
                draft.text.len() + text.len() <= 65536,
                "NARRATION_BUFFER_LIMIT"
            );
            draft.text.push_str(text);
            draft.next += 1;
        }
        Ok(())
    }
    pub fn enqueue(&mut self, p: &Value, now: u64) -> Result<()> {
        let id = p["event_id"].as_str().unwrap();
        if self.seen.contains(id) {
            return Ok(());
        }
        // Keep exact identity within the epoch. Under sustained overflow shed cosmetic work.
        if self.seen.len() >= 65536 {
            self.overflow_count += 1;
            return Ok(());
        }
        if self.waiting.len() >= 256 {
            self.seen.insert(id.into());
            self.overflow_count += 1;
            return Ok(());
        }
        self.seen.insert(id.into());
        self.waiting.push_back(Cue {
            started_ms: now,
            deadline_ms: now.saturating_add(p["ttl_ms"].as_u64().unwrap()),
            payload: p.clone(),
            until_ms: now.saturating_add(p["ttl_ms"].as_u64().unwrap()),
        });
        Ok(())
    }
    pub fn refresh(&mut self, view: &Value, revision: u64, now: u64) {
        if let Some(log) = view["ui"]["log"].as_array() {
            for m in log {
                if let Some(id) = m["message_id"].as_str() {
                    self.drafts.remove(id);
                }
            }
        }
        let valid = |cue: &Cue| {
            cue.payload["target_view_id"].as_str().is_none_or(|id| {
                view["entities"]
                    .as_array()
                    .is_some_and(|entities| entities.iter().any(|e| e["id"] == id))
            })
        };
        self.active.retain(|e| e.until_ms > now && valid(e));
        self.waiting.retain(|e| {
            if e.until_ms <= now {
                return false;
            }
            if e.payload["after_revision"].as_u64().unwrap() > revision {
                return true;
            }
            if valid(e) {
                let duration =
                    e.payload["duration_ms"]
                        .as_u64()
                        .unwrap_or(if e.payload["kind"] == "sound" {
                            30000
                        } else {
                            1000
                        });
                if duration > 0 {
                    self.effect_count += 1;
                    if self.active.len() == 256 {
                        self.active.pop_front();
                    }
                    self.active.push_back(Cue {
                        started_ms: now,
                        deadline_ms: e.deadline_ms,
                        payload: e.payload.clone(),
                        until_ms: now.saturating_add(duration),
                    });
                }
            }
            false
        });
    }
}
