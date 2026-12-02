//! Start-up timing spans for offline jobs (`agf capture`, `agf scene-gate`).
//!
//! A [`span`] guard records its wall time when dropped. Spans nest per thread (the depth is the
//! number of open spans on that thread), so a report can show "world build > scatter > trees".
//! Recording is always on and cheap (one mutex push per span; spans wrap stages, not inner loops).
//! [`report`] returns the recorded spans in start order; [`table`] renders them as text. Set
//! `AGF_TIMING=1` (or pass `--timing` to the tools that accept it) to also print each span to
//! stderr as it closes.
use serde_json::{Value, json};
use std::cell::Cell;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

#[derive(Clone, Debug)]
pub struct SpanRecord {
    pub name: String,
    pub depth: u32,
    /// Seconds from process start (first use of this module) to span start.
    pub start_s: f64,
    pub seconds: f64,
    pub thread: String,
}

struct State {
    epoch: Instant,
    spans: Mutex<Vec<SpanRecord>>,
}

fn state() -> &'static State {
    static S: OnceLock<State> = OnceLock::new();
    S.get_or_init(|| State { epoch: Instant::now(), spans: Mutex::new(Vec::new()) })
}

thread_local! {
    static DEPTH: Cell<u32> = const { Cell::new(0) };
}

static ECHO: OnceLock<bool> = OnceLock::new();

/// Print every closing span to stderr (also on with `AGF_TIMING=1`).
pub fn set_echo(on: bool) {
    let _ = ECHO.set(on);
}

fn echo() -> bool {
    *ECHO.get_or_init(|| std::env::var("AGF_TIMING").is_ok_and(|v| v == "1" || v == "true"))
}

/// Start the process clock (call first thing in `main` so `start_s` counts from launch).
pub fn init() {
    let _ = state();
}

pub struct Span {
    name: String,
    start: Instant,
    depth: u32,
}

/// Open a span; it closes (and is recorded) when the guard drops.
pub fn span(name: impl Into<String>) -> Span {
    let _ = state();
    let depth = DEPTH.with(|d| {
        let v = d.get();
        d.set(v + 1);
        v
    });
    Span { name: name.into(), start: Instant::now(), depth }
}

impl Span {
    /// Close the span now and return its seconds.
    pub fn end(self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }
}

impl Drop for Span {
    fn drop(&mut self) {
        DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
        let s = state();
        let seconds = self.start.elapsed().as_secs_f64();
        let start_s = self.start.duration_since(s.epoch).as_secs_f64();
        let thread = std::thread::current().name().unwrap_or("?").to_owned();
        if echo() {
            eprintln!("timing: {:>8.3} s {}{}", seconds, "  ".repeat(self.depth as usize), self.name);
        }
        s.spans.lock().unwrap().push(SpanRecord { name: std::mem::take(&mut self.name), depth: self.depth, start_s, seconds, thread });
    }
}

/// Recorded spans, ordered by start time (parents before their children).
pub fn records() -> Vec<SpanRecord> {
    let mut v = state().spans.lock().unwrap().clone();
    v.sort_by(|a, b| a.start_s.total_cmp(&b.start_s).then(a.depth.cmp(&b.depth)));
    v
}

/// Forget the recorded spans (between measurements in one process).
pub fn clear() {
    state().spans.lock().unwrap().clear();
}

fn r3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

/// JSON for a report: `{"process_s", "spans": [{name, depth, start_s, seconds}]}`.
pub fn report() -> Value {
    let spans: Vec<Value> = records()
        .iter()
        .map(|r| json!({"name": r.name, "depth": r.depth, "start_s": r3(r.start_s), "seconds": r3(r.seconds), "thread": r.thread}))
        .collect();
    json!({"process_s": r3(state().epoch.elapsed().as_secs_f64()), "spans": spans})
}

/// Indented text table of the recorded spans.
pub fn table() -> String {
    let mut out = String::new();
    for r in records() {
        out.push_str(&format!("{:>9.3} s  {:>8.3}  {}{}\n", r.seconds, r.start_s, "  ".repeat(r.depth as usize), r.name));
    }
    out
}

/// Run `f` inside a span named `name`.
pub fn timed<T>(name: &str, f: impl FnOnce() -> T) -> T {
    let _s = span(name);
    f()
}

/// Consecutive stages: each [`Phases::next`] closes the previous stage's span and opens a new
/// one; the last closes on drop. For long functions where wrapping each stage in a closure would
/// churn the code.
pub struct Phases {
    prefix: &'static str,
    cur: Option<Span>,
}

impl Phases {
    pub fn new(prefix: &'static str) -> Self {
        Self { prefix, cur: None }
    }
    pub fn next(&mut self, stage: &str) {
        self.cur = None;
        self.cur = Some(span(format!("{}: {stage}", self.prefix)));
    }
    pub fn end(&mut self) {
        self.cur = None;
    }
}

/// Seconds since process start ([`init`]).
pub fn now_s() -> f64 {
    state().epoch.elapsed().as_secs_f64()
}
