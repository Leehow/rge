//! Parse edited content off the window thread. The player swaps a whole project after projection succeeds.
use agf_assets::Project;
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::{Duration, SystemTime},
};

type Signature = Vec<(PathBuf, Option<(u64, SystemTime)>)>;
fn signature(paths: &BTreeSet<PathBuf>) -> Signature {
    paths
        .iter()
        .map(|p| {
            (
                p.clone(),
                fs::metadata(p)
                    .ok()
                    .and_then(|m| Some((m.len(), m.modified().ok()?))),
            )
        })
        .collect()
}
fn inputs(file: &Path, p: &Project) -> BTreeSet<PathBuf> {
    let mut paths = BTreeSet::from([file.to_owned()]);
    let dir = file.parent().unwrap();
    for entry in p.lock["files"].as_array().unwrap() {
        paths.insert(dir.join(entry["path"].as_str().unwrap()));
    }
    paths
}
fn load(file: &Path) -> Result<Project> {
    let project = Project::load(file)?;
    let dir = file.parent().context("project directory")?;
    for entry in project.lock["files"].as_array().unwrap() {
        let name = entry["path"].as_str().unwrap();
        let bytes = agf_assets::project::read_local(dir, name)?;
        ensure!(
            entry["sha256"] == format!("{:x}", Sha256::digest(&bytes)),
            "file changed during reload {name}"
        );
    }
    let config: serde_json::Value = serde_json::from_slice(&fs::read(file)?)?;
    ensure!(config == project.config, "config changed during reload");
    Ok(project)
}
pub struct Watch {
    stop: Option<mpsc::Sender<()>>,
    thread: Option<thread::JoinHandle<()>>,
    updates: mpsc::Receiver<Result<Project, String>>,
}
impl Watch {
    pub fn start(file: &Path, p: &Project) -> Result<Self> {
        let file = file.canonicalize()?;
        let mut files = inputs(&file, p);
        let mut stamp = signature(&files);
        let (stop_tx, stop_rx) = mpsc::channel();
        let (tx, updates) = mpsc::sync_channel(1);
        let thread = thread::Builder::new()
            .name("agf-content-watch".into())
            .spawn(move || {
                let mut last_error = None;
                loop {
                    if !matches!(
                        stop_rx.recv_timeout(Duration::from_millis(180)),
                        Err(mpsc::RecvTimeoutError::Timeout)
                    ) {
                        break;
                    }
                    let next = signature(&files);
                    if next == stamp && last_error.is_none() {
                        continue;
                    }
                    match load(&file) {
                        Ok(project) => {
                            let paths = inputs(&file, &project);
                            let candidate = signature(&paths);
                            if tx.try_send(Ok(project)).is_ok() {
                                files = paths;
                                stamp = candidate;
                                last_error = None;
                            }
                        }
                        Err(e) => {
                            let message = format!("{e:#}");
                            if last_error.as_ref() != Some(&message)
                                && tx.try_send(Err(message.clone())).is_ok()
                            {
                                last_error = Some(message);
                            }
                        }
                    }
                }
            })?;
        Ok(Self {
            stop: Some(stop_tx),
            thread: Some(thread),
            updates,
        })
    }
    pub fn poll(&self) -> Option<Result<Project, String>> {
        self.updates.try_recv().ok()
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        self.stop.take();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
