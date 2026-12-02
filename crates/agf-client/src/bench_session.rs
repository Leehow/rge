//! The long-running session repeatedly changes location, selects an object, commits a patch and scrolls the log.
use crate::{
    Mode, Player,
    bench::{Board, fixture},
    egui, projection,
};
use agf_assets::Project;
use agf_core::replay::Replica;
use agf_protocol::Envelope;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{fs, io::Write, time::Duration};

pub(super) struct Surface<'a> {
    pub frame: u64,
    pub viewport: [u32; 4],
    pub scale: f32,
    pub input: &'a mut Vec<egui::Event>,
    pub resources: [usize; 3],
}
pub(super) struct Session {
    feedback_endpoint: &'static str,
    release_frame: Option<u64>,
    release: Option<(String, egui::Pos2, u64)>,
    pending: Option<(String, std::time::Instant)>,
    feedback: Vec<f64>,
    rooms: [(Project, Value); 2],
    store: Replica,
    step: u64,
    location: usize,
    cycles: u64,
    first_rss: Option<u64>,
    peak_rss: u64,
    last_rss: u64,
    resources: Vec<[usize; 3]>,
    stable_counts: bool,
}
impl Session {
    pub(super) fn new(feedback_endpoint: &'static str) -> Result<Self> {
        let hall = Project::demo()?;
        let archive = Project::load(&fixture("examples/archive-room/project.agf.json"))?;
        let a: Value =
            serde_json::from_slice(&fs::read(fixture("examples/valid/01-snapshot.json"))?)?;
        let b: Value = serde_json::from_slice(&fs::read(fixture(
            "examples/archive-room/initial-view.json",
        ))?)?;
        Ok(Self {
            feedback_endpoint,
            release_frame: None,
            release: None,
            pending: None,
            feedback: Vec::new(),
            rooms: [(hall, a), (archive, b)],
            store: Default::default(),
            step: 0,
            location: 0,
            cycles: 0,
            first_rss: None,
            peak_rss: 0,
            last_rss: 0,
            resources: vec![],
            stable_counts: true,
        })
    }
    fn event(&mut self, kind: &str, payload: Value) -> Result<()> {
        let v = json!({"protocol":"agf/0.1","session_id":"bench-session","epoch":self.rooms[0].1["epoch"],"seq":self.store.seq+1,"delivery":"live","type":kind,"payload":payload});
        self.store.apply(Envelope::decode(&v.to_string())?)
    }
    fn swap(&mut self, board: &mut Board, mode: &mut Mode) -> Result<()> {
        self.location = (self.step / 8 % 2) as usize;
        *mode = if self.location == 0 {
            Mode::Map
        } else {
            Mode::Diorama
        };
        let mut view = self.rooms[self.location].1["payload"]["view"].clone();
        view["ui"]["log"]=json!((0..199).map(|n|json!({"message_id":format!("log-{n}"),"kind":"narration","text":format!("调查记录 {n}")})).collect::<Vec<_>>());
        self.store.synchronize(true);
        self.event(
            "view.snapshot",
            json!({"revision":self.store.revision.unwrap_or(0),"view":view}),
        )?;
        self.event(
            "session.notice",
            json!({"code":"sync_complete","message":"已同步","retryable":false}),
        )?;
        board.selected = None;
        self.project(board, *mode)
    }
    fn project(&self, board: &mut Board, mode: Mode) -> Result<()> {
        let p = &self.rooms[self.location].0;
        board.scene = projection::project(p, self.store.view(), mode, 0.)?.0;
        board.logs = self.store.view()["ui"]["log"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["text"].as_str().unwrap().into())
            .collect();
        board.actors = self.store.view()["entities"].as_array().unwrap().len();
        Ok(())
    }
    pub(super) fn tick(
        &mut self,
        elapsed: Duration,
        board: &mut Board,
        mode: &mut Mode,
        n: Surface,
        cycles: &mut fs::File,
    ) -> Result<()> {
        if self
            .release
            .as_ref()
            .is_some_and(|(_, _, frame)| n.frame > *frame)
        {
            let (id, pos, _) = self.release.take().unwrap();
            n.input.push(egui::Event::PointerMoved(pos));
            n.input.push(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Default::default(),
            });
            self.release_frame = Some(n.frame);
            self.pending = Some((id, std::time::Instant::now()));
        }
        if elapsed.as_millis() < u128::from(self.step) * 500 {
            return Ok(());
        }
        let id = if self.location == 0 {
            "door-study"
        } else {
            "archive-gate"
        };
        match self.step % 8 {
            0 => self.swap(board, mode)?,
            1 => {
                let s = board
                    .scene
                    .shapes
                    .iter()
                    .find(|s| s.object.as_deref() == Some(id))
                    .context("session door missing")?;
                let [x, y, w, h] = n.viewport;
                let (lo, hi) = s.placement.proxy.unwrap_or((s.min, s.max));
                let center = (glam::Vec3::from(lo) + glam::Vec3::from(hi)) * 0.5;
                let world = s
                    .placement
                    .pick_transform
                    .unwrap_or(s.placement.model)
                    .transform_point3(center);
                let loc = board.camera(*mode, [w, h]).project(world.to_array());
                let scale = n.scale;
                let pos = egui::pos2((loc[0] + x as f32) / scale, (loc[1] + y as f32) / scale);
                self.release = Some((id.into(), pos, n.frame));
                n.input.push(egui::Event::PointerMoved(pos));
                n.input.push(egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Default::default(),
                });
            }
            3 => {
                // Surface occlusion can hold the queued release for several wall-clock seconds.
                // Do not examine selection until that release has actually crossed the player router.
                if self.release.is_some() || self.release_frame.is_none_or(|f| n.frame <= f) {
                    return Ok(());
                }
                ensure!(
                    board.selected.as_deref() == Some(id),
                    "session player input missed {id} at frame {}, release frame {:?}, viewport {:?}, selected {:?}",
                    n.frame,
                    self.release_frame,
                    n.viewport,
                    board.selected
                );
                let mut entity = self.store.view()["entities"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|v| v["object_id"] == id)
                    .unwrap()
                    .clone();
                entity["state"] = json!("open");
                let mut ui = self.store.view()["ui"].clone();
                ui["log"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"message_id":"opened","kind":"narration","text":"门缓缓打开。"}));
                let base = self.store.revision.unwrap();
                self.event("view.patch",json!({"base_revision":base,"revision":base+1,"ops":[{"op":"entity.upsert","entity":entity},{"op":"ui.replace","ui":ui}]}))?;
                self.project(board, *mode)?;
            }
            4 => {
                n.input
                    .push(egui::Event::PointerMoved(egui::pos2(120., 160.)));
                n.input.push(egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0., -200.),
                    phase: egui::TouchPhase::Move,
                    modifiers: Default::default(),
                    source: egui::MouseWheelSource::Unknown,
                });
            }
            7 => {
                let mem = rss()?;
                let counts = n.resources;
                self.peak_rss = self.peak_rss.max(mem);
                self.last_rss = mem;
                if self.cycles >= 4 {
                    self.first_rss.get_or_insert(mem);
                }
                if self.resources.len() < 2 {
                    self.resources.push(counts)
                } else if self.cycles < 4 {
                    self.resources[self.location] = counts;
                } else if self.resources[self.location] != counts {
                    self.stable_counts = false;
                }
                self.cycles += 1;
                let row = json!({"cycle":self.cycles,"scene":self.store.view()["scene_id"],"selected":board.selected,"revision":self.store.revision,"objects":board.actors,"log":board.logs.len(),"rss_bytes":mem,"selection_feedback_ms":self.feedback.last(),"feedback_endpoint":self.feedback_endpoint,"gpu_resources":counts});
                serde_json::to_writer(&mut *cycles, &row)?;
                writeln!(cycles)?;
                cycles.flush()?;
            }
            _ => {}
        }
        self.step += 1;
        Ok(())
    }
    pub(super) fn observe(&mut self, b: &Board, now: std::time::Instant) {
        if self
            .pending
            .as_ref()
            .is_some_and(|(id, _)| b.drawn_selection.as_ref() == Some(id))
        {
            let (_, start) = self.pending.take().unwrap();
            self.feedback.push((now - start).as_secs_f64() * 1000.);
        }
    }
    pub(super) fn summary(&self) -> Value {
        let mut feedback = self.feedback.clone();
        feedback.sort_by(f64::total_cmp);
        let p95 = feedback.get((feedback.len() * 95).div_ceil(100).saturating_sub(1));
        json!({"cycles":self.cycles,"selection_feedback_samples":feedback.len(),"selection_feedback_p95_ms":p95,"feedback_endpoint":self.feedback_endpoint,"post_warmup_rss_bytes":self.first_rss,"last_rss_bytes":self.last_rss,"peak_rss_bytes":self.peak_rss,
            "resource_counts_repeat_per_location":self.stable_counts,"scene_resource_counts":self.resources,"gpu_resident_bytes":null,"revision":self.store.revision})
    }
}
/// Automatic long-session gates. The RSS time series is also retained for review.
pub(super) fn meets_budget(summary: &Value) -> bool {
    let cycles = summary["cycles"].as_u64().unwrap_or(0);
    cycles >= 450
        && summary["resource_counts_repeat_per_location"] == true
        && summary["selection_feedback_samples"]
            .as_u64()
            .is_some_and(|n| n >= cycles)
        && summary["selection_feedback_p95_ms"]
            .as_f64()
            .is_some_and(|ms| (0.0..=50.0).contains(&ms))
        && summary["last_rss_bytes"].as_u64().is_some_and(|n| n > 0)
}

#[cfg(windows)]
fn rss() -> Result<u64> {
    use windows_sys::Win32::System::{
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
        Threading::GetCurrentProcess,
    };
    let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    let mut counters = PROCESS_MEMORY_COUNTERS {
        cb: size,
        ..Default::default()
    };
    // The pseudo-handle references this process. The writable buffer has exactly the advertised size.
    if unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, size) } == 0 {
        return Err(std::io::Error::last_os_error()).context("reading Windows process working set");
    }
    Ok(counters.WorkingSetSize as u64)
}

#[cfg(not(windows))]
fn rss() -> Result<u64> {
    if std::path::Path::new("/proc/self/status").is_file() {
        let data = fs::read_to_string("/proc/self/status")?;
        return Ok(data
            .lines()
            .find(|v| v.starts_with("VmRSS:"))
            .context("missing VmRSS")?
            .split_whitespace()
            .nth(1)
            .unwrap()
            .parse::<u64>()?
            * 1024);
    }
    let o = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()?;
    ensure!(o.status.success(), "RSS measurement unavailable");
    Ok(std::str::from_utf8(&o.stdout)?.trim().parse::<u64>()? * 1024)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stable_counts_do_not_hide_slow_or_missing_feedback() {
        let mut row = json!({"cycles":450,"resource_counts_repeat_per_location":true,"selection_feedback_samples":450,
            "selection_feedback_p95_ms":50.0,"last_rss_bytes":1000});
        assert!(meets_budget(&row));
        row["selection_feedback_p95_ms"] = json!(50.01);
        assert!(!meets_budget(&row));
        row["selection_feedback_p95_ms"] = Value::Null;
        assert!(!meets_budget(&row));
        row["selection_feedback_p95_ms"] = json!(12.0);
        row["selection_feedback_samples"] = json!(449);
        assert!(!meets_budget(&row));
    }
}
