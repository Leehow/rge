//! Hover path preview off the frame thread (contract §10.4): the simulation posts the latest
//! (start, cursor ground point) request; a worker thread computes the smoothed path and the
//! simulation picks the newest finished result up on a later tick. Requests are coalesced (only
//! the newest pending one runs) and throttled by the caller to cursor movement. `Inline` runs
//! the same query synchronously (deterministic offscreen replays and tests).
use super::{NavMesh, NavPath, smooth};
use glam::Vec3;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, PartialEq)]
pub struct HoverRequest {
    pub serial: u64,
    pub from: Vec3,
    pub to: Vec3,
    pub smooth_radius_m: f32,
    pub fallback_m: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HoverResult {
    pub serial: u64,
    pub request: HoverRequest,
    pub path: Option<NavPath>,
    pub compute_us: u64,
}

pub fn compute(nav: &NavMesh, r: &HoverRequest) -> HoverResult {
    let t = std::time::Instant::now();
    let path = nav.find_path(r.from, r.to, r.fallback_m).ok().map(|p| smooth(nav, &p, r.smooth_radius_m));
    HoverResult { serial: r.serial, request: r.clone(), path, compute_us: t.elapsed().as_micros() as u64 }
}

pub enum HoverPaths {
    /// Worker thread; results arrive on later ticks.
    Threaded { tx: Sender<HoverRequest>, latest: Arc<Mutex<Option<HoverResult>>>, _worker: std::thread::JoinHandle<()> },
    /// Same query on the calling thread.
    Inline { nav: Arc<NavMesh>, latest: Option<HoverResult> },
}

impl HoverPaths {
    pub fn threaded(nav: Arc<NavMesh>) -> Self {
        let (tx, rx): (Sender<HoverRequest>, Receiver<HoverRequest>) = channel();
        let latest = Arc::new(Mutex::new(None));
        let out = Arc::clone(&latest);
        let worker = std::thread::Builder::new()
            .name("agf-hover-path".into())
            .spawn(move || {
                while let Ok(mut r) = rx.recv() {
                    // Coalesce: skip to the newest request.
                    while let Ok(n) = rx.try_recv() {
                        r = n;
                    }
                    let res = compute(&nav, &r);
                    *out.lock().unwrap_or_else(|e| e.into_inner()) = Some(res);
                }
            })
            .expect("spawn hover path worker");
        Self::Threaded { tx, latest, _worker: worker }
    }
    pub fn inline(nav: Arc<NavMesh>) -> Self {
        Self::Inline { nav, latest: None }
    }
    pub fn request(&mut self, r: HoverRequest) {
        match self {
            Self::Threaded { tx, .. } => {
                let _ = tx.send(r);
            }
            Self::Inline { nav, latest } => *latest = Some(compute(nav, &r)),
        }
    }
    /// Newest finished result (taken).
    pub fn take(&mut self) -> Option<HoverResult> {
        match self {
            Self::Threaded { latest, .. } => latest.lock().unwrap_or_else(|e| e.into_inner()).take(),
            Self::Inline { latest, .. } => latest.take(),
        }
    }
    pub fn is_threaded(&self) -> bool {
        matches!(self, Self::Threaded { .. })
    }
}
