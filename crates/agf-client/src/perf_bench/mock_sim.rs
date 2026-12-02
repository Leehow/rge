//! Deterministic mock social-simulator backend generating valid `agf/0.1` wire JSON messages
//! (`view.snapshot`, `session.notice: sync_complete`, `view.patch`, `narration.delta`) for
//! `B-SIM-1K` and `B-SIM-10K` benchmarks (PERF_DESIGN_v2 §4.2).
use serde_json::{Value, json};

const MAX_OPS_PER_PATCH: usize = 500;
const MAX_LOG_ENTRIES: usize = 200;

#[derive(Clone, Debug)]
pub struct MockSimConfig {
    pub entity_count: usize,
    pub patch_hz: f32,
    pub move_pct: f32,
    pub seed: u64,
    pub scene_id: String,
    pub session_id: String,
    pub epoch: String,
}

impl Default for MockSimConfig {
    fn default() -> Self {
        Self {
            entity_count: 1_000,
            patch_hz: 10.0,
            move_pct: 5.0,
            seed: 42,
            scene_id: "east-archive".to_owned(),
            session_id: "session-perf-bench".to_owned(),
            epoch: "2b65442c-2d8d-4d16-9916-2bbac7f10001".to_owned(),
        }
    }
}

struct EntitySim {
    id: String,
    object_id: String,
    prefab: &'static str,
    label: String,
    u: f64,
    v: f64,
    yaw: f64,
    phase: f64,
    speed: f64,
}

impl EntitySim {
    fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "object_id": self.object_id,
            "prefab": self.prefab,
            "pose": {
                "u": (self.u * 1000.0).round() / 1000.0,
                "v": (self.v * 1000.0).round() / 1000.0,
                "h": 0.0,
                "yaw_rad": (self.yaw * 1000.0).round() / 1000.0,
            },
            "state": "idle",
            "label": self.label,
            "pickable": true,
            "actions": [],
        })
    }
}

/// Deterministic xorshift64 PRNG so mock traffic is bit-identical across runs and platforms.
struct XorShift64(u64);

impl XorShift64 {
    fn new(seed: u64) -> Self {
        Self(if seed == 0 { 0x9e37_79b9_7f4a_7c15 } else { seed })
    }
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn next_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / ((1u64 << 53) as f64)
    }
}

pub struct MockSocialSim {
    cfg: MockSimConfig,
    rng: XorShift64,
    entities: Vec<EntitySim>,
    log_entries: Vec<Value>,
    seq: u64,
    revision: u64,
    next_msg_id: u64,
    stream_chunk: u64,
    move_cursor: usize,
}

impl MockSocialSim {
    pub fn new(cfg: MockSimConfig) -> Self {
        let count = cfg.entity_count.clamp(1, 10_000);
        let mut rng = XorShift64::new(cfg.seed);
        let cols = (count as f64).sqrt().ceil().max(1.0) as usize;
        let mut entities = Vec::with_capacity(count);
        for i in 0..count {
            let row = i / cols;
            let col = i % cols;
            let u = 2.0 + (col as f64) * 0.9 + rng.next_f64() * 0.2;
            let v = 2.0 + (row as f64) * 0.9 + rng.next_f64() * 0.2;
            let yaw = rng.next_f64() * std::f64::consts::TAU;
            let phase = rng.next_f64() * std::f64::consts::TAU;
            let speed = 0.25 + rng.next_f64() * 0.5;
            entities.push(EntitySim {
                id: format!("sim-agent-{i:05}"),
                object_id: format!("obj-agent-{i:05}"),
                prefab: "actor.investigator",
                label: format!("居民 #{i}"),
                u,
                v,
                yaw,
                phase,
                speed,
            });
        }
        let mut log_entries = Vec::with_capacity(120);
        for i in 0..100usize {
            log_entries.push(json!({
                "message_id": format!("sim-init-{i:04}"),
                "kind": "narration",
                "text": format!("晨钟响起：第 {i} 位城镇居民步入集市广场开始日常活动。"),
            }));
        }
        Self {
            cfg,
            rng,
            entities,
            log_entries,
            seq: 0,
            revision: 0,
            next_msg_id: 100,
            stream_chunk: 0,
            move_cursor: 0,
        }
    }

    pub fn entity_count(&self) -> usize {
        self.entities.len()
    }

    /// Emit initial `[view.snapshot, session.notice(sync_complete)]` wire JSON strings.
    pub fn initial_messages(&mut self) -> Vec<String> {
        let ents: Vec<Value> = self.entities.iter().map(EntitySim::to_json).collect();
        self.seq += 1;
        let snapshot = json!({
            "protocol": agf_protocol::WIRE,
            "session_id": self.cfg.session_id,
            "epoch": self.cfg.epoch,
            "seq": self.seq,
            "delivery": "live",
            "type": "view.snapshot",
            "payload": {
                "revision": self.revision,
                "view": {
                    "scene_id": self.cfg.scene_id,
                    "entities": ents,
                    "ui": self.ui_state_json("模拟运行中"),
                    "visibility": { "mode": "all" },
                    "overlays": [],
                }
            }
        });
        self.seq += 1;
        let ready = json!({
            "protocol": agf_protocol::WIRE,
            "session_id": self.cfg.session_id,
            "epoch": self.cfg.epoch,
            "seq": self.seq,
            "delivery": "live",
            "type": "session.notice",
            "payload": {
                "code": "sync_complete",
                "message": "初始视图已同步",
                "retryable": false,
            }
        });
        vec![snapshot.to_string(), ready.to_string()]
    }

    /// Generate one simulation tick's wire JSON messages:
    /// - one or more `view.patch` messages moving `move_pct%` of entities (chunked at ≤ 500 ops
    ///   to respect `agf-v0.1.schema.json` `maxItems: 512`),
    /// - periodic `ui.replace` updating the rolling narrative log,
    /// - a streaming `narration.delta` chunk.
    pub fn tick_messages(&mut self, tick_idx: u64) -> Vec<String> {
        let mut out = Vec::new();
        let n = self.entities.len();
        let to_move = ((n as f32 * self.cfg.move_pct.clamp(0.0, 100.0) / 100.0).round() as usize)
            .clamp(1, n);
        let dt = 1.0 / f64::from(self.cfg.patch_hz.max(0.5));
        let mut ops: Vec<Value> = Vec::with_capacity(to_move + 1);
        for _ in 0..to_move {
            let idx = self.move_cursor % n;
            self.move_cursor = (self.move_cursor + 1) % n;
            let e = &mut self.entities[idx];
            let angle = e.phase + (tick_idx as f64) * 0.17 + self.rng.next_f64() * 0.05;
            e.u = (e.u + angle.cos() * e.speed * dt).clamp(1.0, 120.0);
            e.v = (e.v + angle.sin() * e.speed * dt).clamp(1.0, 120.0);
            e.yaw = angle.rem_euclid(std::f64::consts::TAU);
            ops.push(json!({
                "op": "entity.upsert",
                "entity": e.to_json(),
            }));
        }

        // Update narrative log every 2nd tick (rolling window <= 200 per schema).
        if tick_idx % 2 == 0 {
            let mid = self.next_msg_id;
            self.next_msg_id += 1;
            if self.log_entries.len() >= MAX_LOG_ENTRIES {
                self.log_entries.remove(0);
            }
            self.log_entries.push(json!({
                "message_id": format!("sim-tick-{mid:06}"),
                "kind": "narration",
                "text": format!("时刻 T+{tick_idx}: {to_move} 位居民完成移动，广场人流热度 {:.1}%。", self.cfg.move_pct),
            }));
            ops.push(json!({
                "op": "ui.replace",
                "ui": self.ui_state_json(&format!("Tick #{tick_idx} · 活跃 {to_move}/{n}")),
            }));
        }

        // Chunk ops to <= MAX_OPS_PER_PATCH per wire message.
        for chunk in ops.chunks(MAX_OPS_PER_PATCH) {
            let base_rev = self.revision;
            self.revision += 1;
            self.seq += 1;
            let patch = json!({
                "protocol": agf_protocol::WIRE,
                "session_id": self.cfg.session_id,
                "epoch": self.cfg.epoch,
                "seq": self.seq,
                "delivery": "live",
                "type": "view.patch",
                "payload": {
                    "base_revision": base_rev,
                    "revision": self.revision,
                    "ops": chunk,
                }
            });
            out.push(patch.to_string());
        }

        // Streaming narration delta simulating async LLM agent output.
        self.seq += 1;
        let chunk_idx = self.stream_chunk % 4;
        let stream_msg_id = format!("sim-stream-{}", self.stream_chunk / 4);
        self.stream_chunk += 1;
        let delta = json!({
            "protocol": agf_protocol::WIRE,
            "session_id": self.cfg.session_id,
            "epoch": self.cfg.epoch,
            "seq": self.seq,
            "delivery": "live",
            "type": "narration.delta",
            "payload": {
                "message_id": stream_msg_id,
                "chunk_index": chunk_idx,
                "text": format!("集市风声与交谈声片段#{chunk_idx} "),
            }
        });
        out.push(delta.to_string());
        out
    }

    fn ui_state_json(&self, status: &str) -> Value {
        json!({
            "log": self.log_entries,
            "inspection": null,
            "inventory": [],
            "actions": [
                {
                    "action_id": "actor.move",
                    "label": "移动",
                    "target_kind": "point",
                    "enabled": true,
                    "fields": []
                }
            ],
            "status_text": status,
            "input_enabled": true,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agf_core::replay::Replica;
    use agf_protocol::Envelope;

    #[test]
    fn mock_social_sim_passes_strict_wire_validation_and_replica_apply() {
        let mut sim = MockSocialSim::new(MockSimConfig {
            entity_count: 100,
            patch_hz: 10.0,
            move_pct: 50.0,
            seed: 42,
            ..Default::default()
        });
        let mut replica = Replica::default();
        for raw in sim.initial_messages() {
            let env = Envelope::decode(&raw).expect("valid initial wire msg");
            replica.apply(env).expect("replica applies initial msg");
        }
        assert!(replica.ready);
        assert_eq!(replica.view()["entities"].as_array().unwrap().len(), 100);

        for t in 0..5u64 {
            for raw in sim.tick_messages(t) {
                let env = Envelope::decode(&raw).expect("valid tick wire msg");
                replica.apply_at(env, t * 100).expect("replica applies tick msg");
            }
        }
        assert_eq!(replica.revision, Some(5));
        assert_eq!(replica.view()["entities"].as_array().unwrap().len(), 100);
    }

    #[test]
    fn mock_social_sim_chunks_patches_above_500_ops() {
        let mut sim = MockSocialSim::new(MockSimConfig {
            entity_count: 1200,
            patch_hz: 10.0,
            move_pct: 50.0, // 600 moves -> 2 patch messages + 1 delta
            seed: 7,
            ..Default::default()
        });
        let mut replica = Replica::default();
        for raw in sim.initial_messages() {
            replica.apply(Envelope::decode(&raw).unwrap()).unwrap();
        }
        let msgs = sim.tick_messages(0);
        assert!(msgs.len() >= 3, "expected >=2 chunked patches + 1 delta, got {}", msgs.len());
        for raw in msgs {
            replica.apply_at(Envelope::decode(&raw).unwrap(), 100).unwrap();
        }
        assert_eq!(replica.revision, Some(2));
    }
}
