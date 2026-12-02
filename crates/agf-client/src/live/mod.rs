//! AGF/0.1 live client. A single owner applies server events in order. The UI
//! observes the latest committed view and never waits on an HTTP operation.
mod http;
mod inbound;
use agf_core::{commands::CommandLedger, replay::Replica};
use agf_protocol::{Delivery, sse::Event, wire::Session};
use anyhow::{Context, Result, bail, ensure};
use http::{Http, id};
use reqwest::{Response, StatusCode, header};
use serde_json::{Value, json};
use std::{collections::BTreeSet, sync::Arc, thread, time::Duration};
use tokio::{
    sync::{mpsc, oneshot, watch},
    task::JoinSet,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Connecting,
    Synchronizing,
    Ready,
    Reconnecting,
    Failed,
    Closed,
}
#[derive(Clone, Debug)]
pub struct Frame {
    pub clock_origin: std::time::Instant,
    pub drafts: Vec<String>,
    pub cues: Vec<agf_core::transient::Cue>,
    pub phase: Phase,
    pub seq: u64,
    pub revision: Option<u64>,
    pub generation: u64,
    pub view: Arc<Value>,
    pub note: String,
    pub text_enabled: bool,
    pub commands: CommandLedger,
}
impl Default for Frame {
    fn default() -> Self {
        Self {
            clock_origin: std::time::Instant::now(),
            drafts: vec![],
            cues: vec![],
            phase: Phase::Connecting,
            seq: 0,
            revision: None,
            generation: 0,
            view: Arc::new(Value::Null),
            note: String::new(),
            text_enabled: false,
            commands: CommandLedger::default(),
        }
    }
}
enum Input {
    Command {
        id: String,
        generation: u64,
        revision: u64,
        input: Value,
    },
    Query(String),
}
pub struct LiveGame {
    frames: watch::Receiver<Frame>,
    input: mpsc::Sender<Input>,
    stop: Option<oneshot::Sender<()>>,
    worker: Option<thread::JoinHandle<()>>,
}
impl LiveGame {
    pub fn connect(
        base: &str,
        token: &str,
        project_id: &str,
        content_hash: &str,
        capabilities: &[&str],
    ) -> Result<Self> {
        let offer = json!({"type":"session.request","protocols":[agf_protocol::WIRE],"client_id":id(),"client":{"name":"agf","version":env!("CARGO_PKG_VERSION")},"project_id":project_id,"content_hash":content_hash,"capabilities":capabilities});
        agf_protocol::wire::validate(&offer)?;
        let http = Http::new(base, token)?;
        let (sender, frames) = watch::channel(Frame::default());
        let (input, rx) = mpsc::channel(32);
        let (stop, closed) = oneshot::channel();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let mut actor = Actor {
            http,
            offer,
            rx,
            tx: sender,
            frame: Frame::default(),
            replica: Replica::default(),
            jobs: JoinSet::new(),
            queries: BTreeSet::new(),
            force: false,
        };
        let worker = thread::Builder::new()
            .name("agf-session".into())
            .spawn(move || {
                rt.block_on(async {
                    tokio::select! {
                        _ = closed => {}
                        result = actor.run() => {
                            if let Err(error)=result {actor.phase(Phase::Failed,format!("{error:#}"));}
                        }
                    }
                });
                rt.shutdown_timeout(Duration::from_secs(1));
            })?;
        Ok(Self {
            frames,
            input,
            stop: Some(stop),
            worker: Some(worker),
        })
    }
    pub fn frame(&self) -> Frame {
        self.frames.borrow().clone()
    }
    pub fn send(&self, seen: &Frame, input: Value) -> Result<String> {
        let latest = self.frames.borrow();
        ensure!(
            seen.phase == Phase::Ready
                && latest.phase == Phase::Ready
                && latest.generation == seen.generation,
            "session is not ready"
        );
        ensure!(latest.view["ui"]["input_enabled"] == true, "后端暂停了输入");
        let id = id();
        self.input
            .try_send(Input::Command {
                id: id.clone(),
                generation: seen.generation,
                revision: seen.revision.context("missing revision")?,
                input,
            })
            .map_err(|_| anyhow::anyhow!("command queue unavailable"))?;
        Ok(id)
    }
    pub fn query(&self, id: &str) -> Result<()> {
        self.input
            .try_send(Input::Query(id.into()))
            .map_err(|_| anyhow::anyhow!("command queue unavailable"))
    }
}
impl Drop for LiveGame {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(t) = self.worker.take() {
            let _ = t.join();
        }
    }
}

enum StreamEnd {
    Lost(String),
    Snapshot(String),
    SessionGone,
    Closed,
}
enum Reply {
    Receipt,
    Lookup(std::result::Result<Value, String>),
    LostReceipt,
}
struct Actor {
    offer: Value,
    http: Http,
    rx: mpsc::Receiver<Input>,
    tx: watch::Sender<Frame>,
    frame: Frame,
    replica: Replica,
    jobs: JoinSet<(String, Reply)>,
    queries: BTreeSet<String>,
    force: bool,
}
impl Actor {
    fn publish(&mut self) {
        self.frame.drafts = self
            .replica
            .transient
            .drafts
            .values()
            .map(|d| d.text.clone())
            .collect();
        self.frame.cues = self.replica.transient.active.iter().cloned().collect();
        self.frame.seq = self.replica.seq;
        self.frame.revision = self.replica.revision;
        self.frame.view = self.replica.shared_view();
        self.tx.send_replace(self.frame.clone());
    }
    fn phase(&mut self, phase: Phase, note: String) {
        self.frame.phase = phase;
        self.frame.note = note;
        self.publish();
    }
    fn query(&mut self, session: &Arc<Session>, id: String) {
        if !self.queries.insert(id.clone()) {
            return;
        }
        let http = self.http.clone();
        let session = session.clone();
        self.jobs.spawn(async move {
            let status = http.query(&session, &id).await.map_err(|e| e.to_string());
            (id, Reply::Lookup(status))
        });
    }
    fn input(&mut self, input: Input, session: &Arc<Session>) -> Result<()> {
        match input {
            Input::Query(id) => {
                if self.jobs.len() < 32
                    && self
                        .frame
                        .commands
                        .iter()
                        .any(|c| c.id == id && !c.terminal())
                {
                    self.query(session, id);
                }
            }
            Input::Command {
                id,
                generation,
                revision,
                input,
            } => {
                ensure!(
                    self.frame.phase == Phase::Ready && generation == self.frame.generation,
                    "连接已变化，请在同步后重新操作"
                );
                ensure!(
                    revision <= self.replica.revision.context("no view")?,
                    "画面已更新，请重新选择操作"
                );
                ensure!(
                    self.replica.view()["ui"]["input_enabled"] == true,
                    "后端暂停了输入"
                );
                ensure!(
                    input["kind"] != "intent" || self.frame.text_enabled,
                    "后端未启用自由文本"
                );
                let doc = session.command(&id, revision, input)?;
                self.frame
                    .commands
                    .reserve(&id, session.limits.max_pending_commands)?;
                let http = self.http.clone();
                let session = session.clone();
                self.jobs.spawn(async move {
                    let reply = match http.submit(&session, &id, doc).await {
                        Ok(_) => Reply::Receipt,
                        Err(_) => Reply::LostReceipt,
                    };
                    (id, reply)
                });
            }
        }
        Ok(())
    }
    fn reply(&mut self, session: &Arc<Session>, id: &str, reply: Reply) {
        match reply {
            Reply::Receipt => self.frame.commands.observe(id, "pending", "后端已接收"),
            Reply::LostReceipt => self.query(session, id.to_owned()),
            Reply::Lookup(result) => {
                self.queries.remove(id);
                match result {
                    Ok(v) if v["status"] == "terminal" => self.result(&v["result"]),
                    Ok(v) if v["status"] == "pending" => {
                        self.frame.commands.observe(id, "pending", "后端处理中")
                    }
                    Ok(_) => self
                        .frame
                        .commands
                        .observe(id, "unknown", "后端尚无可确认的结果"),
                    Err(e) => {
                        self.frame
                            .commands
                            .observe(id, "unknown", &format!("结果待查 · {e}"))
                    }
                }
            }
        }
        self.publish();
    }
    fn result(&mut self, p: &Value) {
        if let (Some(id), Some(status), Some(message)) = (
            p["command_id"].as_str(),
            p["status"].as_str(),
            p["message"].as_str(),
        ) {
            self.frame.commands.observe(id, status, message);
        }
    }
    async fn run(&mut self) -> Result<()> {
        'session: loop {
            self.phase(Phase::Connecting, String::new());
            let session = Arc::new(self.http.handshake(&self.offer).await?);
            self.replica = Replica::default();
            self.force = false;
            self.frame.text_enabled = session.capabilities.iter().any(|s| s == "text_intent");
            let mut delay = 500_u64;
            loop {
                self.frame.generation += 1;
                self.replica.synchronize(self.force);
                self.phase(Phase::Synchronizing, String::new());
                let cursor = self
                    .replica
                    .revision
                    .map(|_| format!("{}:{}", session.epoch, self.replica.seq));
                let end = match self.http.stream(&session, cursor, self.force).await {
                    Err(e) => StreamEnd::Lost(e.to_string()),
                    Ok(r) if r.status() == StatusCode::GONE => StreamEnd::SessionGone,
                    Ok(r) if !r.status().is_success() => {
                        if http::fatal_http(r.status()) {
                            bail!("events HTTP {}", r.status());
                        }
                        StreamEnd::Lost(format!("events HTTP {}", r.status()))
                    }
                    Ok(r) => self.consume(&session, r).await?,
                };
                let was_ready = self.frame.phase == Phase::Ready;
                let reason = match end {
                    StreamEnd::SessionGone => {
                        self.jobs.abort_all();
                        self.jobs = JoinSet::new();
                        self.queries.clear();
                        self.replica = Replica::default();
                        self.frame.text_enabled = false;
                        continue 'session;
                    }
                    StreamEnd::Closed => {
                        self.phase(Phase::Closed, "后端已结束会话".into());
                        return Ok(());
                    }
                    StreamEnd::Snapshot(s) => {
                        self.force = true;
                        s
                    }
                    StreamEnd::Lost(s) => {
                        self.replica.disconnected();
                        s
                    }
                };
                self.phase(Phase::Reconnecting, reason);
                if was_ready {
                    delay = 500;
                }
                let jitter = u64::from(uuid::Uuid::new_v4().as_bytes()[0]) % (delay / 5 + 1);
                tokio::time::sleep(Duration::from_millis((delay + jitter).min(10000))).await;
                delay = (delay * 2).min(10000);
            }
        }
    }
    fn apply_event(
        &mut self,
        session: &Arc<Session>,
        event: Event,
        received: std::time::Instant,
    ) -> Result<Option<StreamEnd>> {
        agf_core::perf::record_protocol_message(event.data_bytes as u64);
        let msg = event.message;
        ensure!(
            msg.epoch == session.epoch && msg.session_id == session.session_id,
            "event outside negotiated session"
        );
        match msg.kind.as_str() {
            "view.snapshot" => ensure!(
                event.data_bytes <= session.limits.max_snapshot_bytes,
                "snapshot exceeds negotiated limit"
            ),
            "view.patch"
                if event.data_bytes > session.limits.max_patch_bytes
                    || msg.payload["ops"]
                        .as_array()
                        .is_none_or(|ops| ops.len() > session.limits.max_ops) =>
            {
                return Ok(Some(StreamEnd::Snapshot("PATCH_LIMIT_EXCEEDED".into())));
            }
            _ => {}
        }
        if msg.seq <= self.replica.seq {
            return Ok(None);
        }
        let notice = (msg.kind == "session.notice")
            .then(|| msg.payload["code"].as_str().unwrap_or_default().to_owned());
        let live = matches!(msg.delivery, Delivery::Live);
        let result = (msg.kind == "command.result").then(|| msg.payload.clone());
        if let Err(err) = self.replica.apply_received(
            msg,
            received.duration_since(self.frame.clock_origin).as_millis() as u64,
            self.frame.clock_origin.elapsed().as_millis() as u64,
        ) {
            return Ok(Some(StreamEnd::Snapshot(err.to_string())));
        }
        if let Some(result) = result {
            self.result(&result);
        }
        match notice.as_deref() {
            Some("session.closed") => return Ok(Some(StreamEnd::Closed)),
            Some("session.resync_required") => {
                return Ok(Some(StreamEnd::Snapshot("后端要求完整同步".into())));
            }
            Some("sync_complete")
                if live && self.frame.phase != Phase::Ready && self.replica.ready =>
            {
                self.force = false;
                self.frame.phase = Phase::Ready;
                self.frame.note.clear();
                let unresolved: Vec<_> = self
                    .frame
                    .commands
                    .iter()
                    .filter(|c| !c.terminal())
                    .map(|c| c.id.clone())
                    .collect();
                for id in unresolved {
                    self.query(session, id);
                }
            }
            _ => {}
        }
        self.publish();
        Ok(None)
    }
    async fn consume(&mut self, session: &Arc<Session>, response: Response) -> Result<StreamEnd> {
        ensure!(
            response
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.split(';').next())
                .is_some_and(|v| v.trim().eq_ignore_ascii_case("text/event-stream")),
            "expected text/event-stream"
        );
        let mut stream = inbound::Inbound::open(
            response,
            session
                .limits
                .max_snapshot_bytes
                .max(session.limits.max_patch_bytes)
                .max(65536),
            Duration::from_millis(45000.max(3 * session.heartbeat_ms)),
        );
        loop {
            if let Some(end) = stream.overload() {
                return Ok(end);
            }
            tokio::select! {
                incoming=stream.events.recv()=>{
                    if let Some(end)=stream.overload(){return Ok(end);}
                    match incoming {
                        Some(pending)=>{
                            if let Some(end)=self.apply_event(session,pending.event,pending.received)?{return Ok(end);}
                        }
                        None=>return stream.finished().await,
                    }
                },
                event=self.rx.recv()=>if let Some(input)=event{
                    if let Err(err)=self.input(input,session){self.frame.note=err.to_string();}self.publish();
                }else{return Ok(StreamEnd::Closed);},
                reply=self.jobs.join_next(),if !self.jobs.is_empty()=>if let Some(result)=reply{let (id,reply)=result?;self.reply(session,&id,reply);},
            }
        }
    }
}
pub fn text_intent(text: &str, selection: Option<&str>) -> Value {
    json!({"kind":"intent","text":text,"context":{"selected_object_ids":selection.into_iter().collect::<Vec<_>>()}})
}
pub fn object_action(action: &str, object: &str) -> Value {
    json!({"kind":"action","action_id":action,"targets":[{"kind":"object","object_id":object}],"args":{}})
}
