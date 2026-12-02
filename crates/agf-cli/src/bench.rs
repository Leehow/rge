use agf_core::replay::Replica;
use agf_protocol::{Envelope, WIRE};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{BufWriter, Write},
    path::Path,
    time::{Duration, Instant},
};

pub fn sync(file: &Path, out: &Path) -> Result<Value> {
    ensure!(!cfg!(debug_assertions), "bench requires a release build");
    let project = agf_assets::Project::load(file)?;
    fs::create_dir(out)?;
    let seed = 42usize;
    let mut snap: Value =
        serde_json::from_str(include_str!("../../../examples/valid/01-snapshot.json"))?;
    let initial = &mut snap["payload"]["view"];
    initial["scene_id"] = project.config["default_scene_id"].clone();
    let mut objects = Vec::with_capacity(1000);
    for i in 0..1000 {
        let mut e = initial["entities"][0].clone();
        e["id"] = json!(format!("bench-{i}"));
        e["object_id"] = json!(format!("obj-{i}"));
        e["pose"]["u"] = json!(i % 100);
        e["pose"]["v"] = json!(i / 100);
        objects.push(e);
    }
    initial["entities"] = json!(objects);
    let mut replica = Replica::default();
    replica.apply(Envelope::decode(&snap.to_string())?)?;
    let mut raw = BufWriter::new(fs::File::create(out.join("samples.jsonl"))?);
    let step = Duration::from_millis(50);
    let start = Instant::now();
    let mut samples = Vec::new();
    let mut worst_late = 0f64;
    for batch in 0..1400usize {
        let base = (batch * 100 + seed) % 1000;
        let mut ops = Vec::with_capacity(100);
        for i in 0..100 {
            let index = (base + i) % 1000;
            let e = &mut objects[index];
            e["pose"]["h"] = json!(if (batch / 10) % 2 == 0 { 0.25 } else { 0. });
            ops.push(json!({"op":"entity.upsert","entity":e}));
        }
        let message=json!({"protocol":WIRE,"epoch":snap["epoch"],"session_id":snap["session_id"],"delivery":"live","type":"view.patch","seq":batch+2,
            "payload":{"base_revision":batch,"revision":batch+1,"ops":ops}}).to_string();
        let due = start + step * (batch as u32);
        if let Some(wait) = due.checked_duration_since(Instant::now()) {
            std::thread::sleep(wait)
        }
        let before = Instant::now();
        let event = Envelope::decode(&message)?;
        let decoded = Instant::now();
        replica.apply(event)?;
        let end = Instant::now();
        let ms = (end - before).as_secs_f64() * 1000.;
        if batch >= 200 {
            let late = before.saturating_duration_since(due).as_secs_f64() * 1000.;
            worst_late = worst_late.max(late);
            let row = json!({"batch":batch,"entities_changed":100,"bytes":message.len(),"elapsed_ms":before.duration_since(start).as_secs_f64()*1000.,"start_late_ms":late,
                "decode_validate_ms":(decoded-before).as_secs_f64()*1000.,"atomic_apply_ms":(end-decoded).as_secs_f64()*1000.,"total_ms":ms});
            serde_json::to_writer(&mut raw, &row)?;
            writeln!(raw)?;
            samples.push(ms);
        }
    }
    // The last interval belongs to the sampling window even though its dispatch is at 69.95s.
    if let Some(wait) = (start + Duration::from_secs(70)).checked_duration_since(Instant::now()) {
        std::thread::sleep(wait)
    }
    raw.flush()?;
    ensure!(
        replica.revision == Some(1400)
            && replica.view()["entities"]
                .as_array()
                .is_some_and(|v| v.len() == 1000),
        "benchmark state mismatch"
    );
    samples.sort_by(f64::total_cmp);
    let pct = |n: usize| samples[(samples.len() * n).div_ceil(100) - 1];
    let p95 = pct(95);
    let budget = p95 <= 2. && worst_late < 50.;
    let binary = fs::read(std::env::current_exe()?)?;
    let result = json!({"case":"bench_sync","build":"release","engine_sha256":format!("sha256:{:x}",Sha256::digest(&binary)),"cargo_lock_sha256":format!("sha256:{:x}",Sha256::digest(include_bytes!("../../../Cargo.lock"))),
        "host":format!("{}-{}",std::env::consts::OS,std::env::consts::ARCH),"content_hash":project.lock["content_hash"],"seed":seed,"objects":1000,"changes_per_batch":100,"batches_per_second":20,"warmup_seconds":10,"recorded_seconds":60,"n":samples.len(),"p50_ms":pct(50),"p95_ms":p95,"p99_ms":pct(99),"max_start_late_ms":worst_late,"final_revision":replica.revision,"budget_ms":2.,"passed":budget,
        "artifacts":["samples.jsonl","bench.json"]});
    fs::write(out.join("bench.json"), serde_json::to_vec_pretty(&result)?)?;
    Ok(result)
}
