//! Independent loopback HTTP/SSE backend for the public player, with a bounded replay window.
use agf_protocol::{WIRE, wire};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::sse::{Event, KeepAlive, Sse},
    routing::{get, post},
};
use futures_util::stream::{self, Stream};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    convert::Infallible,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use uuid::Uuid;

type ApiError = (StatusCode, Json<Value>);
type Reply<T> = Result<T, ApiError>;
fn error(status: StatusCode, code: &str) -> ApiError {
    (
        status,
        Json(json!({"type":"error","code":code,"message":code,"retryable":false})),
    )
}
fn id() -> String {
    Uuid::new_v4().to_string()
}
#[derive(Clone)]
struct App {
    token: String,
    inner: Arc<Mutex<Hall>>,
    changed: tokio::sync::watch::Sender<()>,
}
impl App {
    fn authorize(&self, headers: &HeaderMap) -> Reply<()> {
        if headers
            .get("authorization")
            .and_then(|h| h.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            != Some(self.token.as_str())
        {
            return Err(error(StatusCode::UNAUTHORIZED, "UNAUTHORIZED"));
        }
        Ok(())
    }
}
struct Session {
    seq: u64,
    generation: u64,
    history: VecDeque<(Value, usize)>,
    bytes: usize,
    caps: Vec<String>,
}
impl Session {
    fn emit(&mut self, sid: &str, epoch: &str, kind: &str, payload: &Value) {
        self.seq += 1;
        let v = json!({"protocol":WIRE,"session_id":sid,"epoch":epoch,"seq":self.seq,"delivery":"live","type":kind,"payload":payload});
        let n = v.to_string().len();
        self.bytes += n;
        self.history.push_back((v, n));
        while self.history.len() > 256 || self.bytes > 8 * 1024 * 1024 {
            if let Some((_, size)) = self.history.pop_front() {
                self.bytes -= size
            }
        }
    }
}
struct Hall {
    epoch: String,
    project: String,
    hash: String,
    view: Value,
    revision: u64,
    locked: bool,
    sessions: HashMap<String, Session>,
    commands: HashMap<String, (Value, Value, Instant)>,
}
impl Hall {
    fn emit(&mut self, kind: &str, payload: Value) {
        for (sid, s) in &mut self.sessions {
            if kind != "narration.delta" || s.caps.iter().any(|c| c == "stream_text") {
                s.emit(sid, &self.epoch, kind, &payload)
            }
        }
    }
    fn apply(&mut self, cmd: &Value) -> Value {
        let cid = &cmd["command_id"];
        let inp = &cmd["input"];
        let reject = |code: &str, message: &str| json!({"command_id":cid,"status":"rejected","code":code,"message":message,"applied_revision":null});
        if cmd["actor_ids"] != json!(["actor-investigator"]) {
            return reject("ACTION_UNAVAILABLE", "角色不可用");
        }
        let mut ops = Vec::new();
        let kind;
        let text;
        let mid = id();
        if inp["kind"] == "intent" {
            let ids = inp["context"]["selected_object_ids"].as_array().unwrap();
            if ids.iter().any(|id| {
                !self.view["entities"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|e| e["object_id"] == *id)
            }) || (!inp["context"]["point"].is_null()
                && inp["context"]["point"]["scene_id"] != self.view["scene_id"])
            {
                return reject("INVALID_TARGET", "目标已失效");
            }
            kind = "dialogue";
            text = inp["text"].as_str().unwrap().to_owned();
            let chars: Vec<_> = text.chars().collect();
            for (i, chunk) in chars.chunks(64).enumerate() {
                self.emit("narration.delta",json!({"message_id":mid,"chunk_index":i,"text":chunk.iter().collect::<String>()}));
            }
        } else {
            let targets = inp["targets"].as_array().unwrap();
            if inp["action_id"] != "door.open"
                || targets.len() != 1
                || targets[0]["kind"] != "object"
                || inp["args"] != json!({})
            {
                return reject("ACTION_UNAVAILABLE", "动作不可用");
            }
            let object = &targets[0]["object_id"];
            let Some(door) = self.view["entities"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|e| e["object_id"] == *object)
            else {
                return reject("INVALID_TARGET", "目标已失效");
            };
            if self.locked {
                return reject("DOOR_LOCKED", "门锁着，推不开。");
            }
            if door["state"] != "closed"
                || !door["actions"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|a| a["action_id"] == "door.open" && a["enabled"] == true)
            {
                return reject("ACTION_UNAVAILABLE", "现在不能打开这扇门");
            }
            door["state"] = json!("open");
            door["actions"] = json!([]);
            ops.push(json!({"op":"entity.upsert","entity":door}));
            kind = "narration";
            text = "门缓缓打开。".into();
        }
        let ui = &mut self.view["ui"];
        let log = ui["log"].as_array_mut().unwrap();
        log.push(json!({"message_id":mid,"kind":kind,"text":text}));
        while log.len() > 200 || serde_json::to_vec(log).unwrap().len() > 192 * 1024 {
            log.remove(0);
        }
        ops.push(json!({"op":"ui.replace","ui":ui}));
        let base = self.revision;
        self.revision += 1;
        self.emit(
            "view.patch",
            json!({"base_revision":base,"revision":self.revision,"ops":ops}),
        );
        json!({"command_id":cid,"status":"succeeded","code":"OK","message":"行动已记录","applied_revision":self.revision})
    }
}
async fn handshake(
    State(app): State<App>,
    headers: HeaderMap,
    Json(req): Json<Value>,
) -> Reply<Json<Value>> {
    app.authorize(&headers)?;
    wire::validate(&req).map_err(|_| error(StatusCode::BAD_REQUEST, "INVALID_HANDSHAKE"))?;
    let mut h = app.inner.lock().unwrap();
    if req["type"] != "session.request"
        || req["protocols"] != json!([WIRE])
        || req["project_id"] != h.project
        || req["content_hash"] != h.hash
    {
        return Err(error(StatusCode::CONFLICT, "INCOMPATIBLE_SESSION"));
    }
    if h.sessions.len() >= 32 {
        return Err(error(StatusCode::TOO_MANY_REQUESTS, "SESSION_LIMIT"));
    }
    let caps: Vec<_> = ["text_intent", "stream_text"]
        .into_iter()
        .filter(|s| req["capabilities"].as_array().unwrap().contains(&json!(s)))
        .map(str::to_owned)
        .collect();
    let sid = id();
    let mut result: Value = serde_json::from_str(include_str!(
        "../../../examples/valid/00-session-accepted.json"
    ))
    .unwrap();
    result["session_id"] = json!(sid);
    result["epoch"] = json!(h.epoch);
    result["content_hash"] = json!(h.hash);
    result["capabilities"] = json!(caps);
    h.sessions.insert(
        sid,
        Session {
            seq: 0,
            generation: 0,
            history: Default::default(),
            bytes: 0,
            caps,
        },
    );
    Ok(Json(result))
}
struct Cursor {
    app: App,
    sid: String,
    generation: u64,
    seq: u64,
    queue: VecDeque<Value>,
    wake: tokio::sync::watch::Receiver<()>,
}
impl Cursor {
    async fn next(&mut self) -> Option<Event> {
        loop {
            if let Some(v) = self.queue.pop_front() {
                return Some(
                    Event::default()
                        .event("agf")
                        .id(format!("{}:{}", v["epoch"].as_str()?, v["seq"]))
                        .data(v.to_string()),
                );
            }
            {
                let h = self.app.inner.lock().ok()?;
                let s = h.sessions.get(&self.sid)?;
                if s.generation != self.generation
                    || s.history
                        .front()
                        .is_some_and(|(v, _)| v["seq"].as_u64().unwrap() > self.seq + 1)
                {
                    return None;
                }
                self.queue.extend(
                    s.history
                        .iter()
                        .filter(|(v, _)| v["seq"].as_u64().unwrap() > self.seq)
                        .map(|(v, _)| v.clone()),
                );
                self.seq = s.seq;
            }
            if self.queue.is_empty() {
                self.wake.changed().await.ok()?;
            }
        }
    }
}
async fn events(
    State(app): State<App>,
    Path(sid): Path<String>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Reply<Sse<impl Stream<Item = Result<Event, Infallible>>>> {
    app.authorize(&headers)?;
    let wake = app.changed.subscribe();
    let (seq, generation, queue) = {
        let mut h = app.inner.lock().unwrap();
        let epoch = h.epoch.clone();
        let snapshot = json!({"revision":h.revision,"view":h.view});
        let s = h
            .sessions
            .get_mut(&sid)
            .ok_or_else(|| error(StatusCode::NOT_FOUND, "UNKNOWN_SESSION"))?;
        s.generation += 1;
        let mut queue = VecDeque::new();
        let last = headers
            .get("Last-Event-ID")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.rsplit_once(':'))
            .filter(|(e, _)| *e == epoch)
            .and_then(|(_, s)| s.parse::<u64>().ok())
            .filter(|n| {
                *n <= s.seq
                    && s.history
                        .front()
                        .is_some_and(|(v, _)| *n >= v["seq"].as_u64().unwrap() - 1)
            });
        if let Some(last) = last.filter(|_| q.get("mode").is_none_or(|v| v != "snapshot")) {
            for (v, _) in &s.history {
                if v["seq"].as_u64().unwrap() > last {
                    let mut v = v.clone();
                    v["delivery"] = json!("replay");
                    queue.push_back(v);
                }
            }
        } else {
            s.emit(&sid, &epoch, "view.snapshot", &snapshot);
            queue.push_back(s.history.back().unwrap().0.clone());
        }
        s.emit(
            &sid,
            &epoch,
            "session.notice",
            &json!({"code":"sync_complete","message":"已同步","retryable":false}),
        );
        queue.push_back(s.history.back().unwrap().0.clone());
        (s.seq, s.generation, queue)
    };
    app.changed.send_replace(());
    let cursor = Cursor {
        app,
        sid,
        generation,
        seq,
        queue,
        wake,
    };
    Ok(Sse::new(stream::unfold(cursor, |mut c| async move {
        let event = c.next().await?;
        Some((Ok(event), c))
    }))
    .keep_alive(KeepAlive::default()))
}
async fn submit(
    State(app): State<App>,
    Path(sid): Path<String>,
    headers: HeaderMap,
    Json(cmd): Json<Value>,
) -> Reply<Json<Value>> {
    app.authorize(&headers)?;
    wire::validate(&cmd).map_err(|_| error(StatusCode::BAD_REQUEST, "INVALID_COMMAND"))?;
    let mut h = app.inner.lock().unwrap();
    let session = h
        .sessions
        .get(&sid)
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "UNKNOWN_SESSION"))?;
    if cmd["type"] != "player.command" || cmd["session_id"] != sid {
        return Err(error(StatusCode::BAD_REQUEST, "INVALID_COMMAND"));
    }
    if cmd["input"]["kind"] == "intent" && !session.caps.iter().any(|s| s == "text_intent") {
        return Err(error(StatusCode::BAD_REQUEST, "UNSUPPORTED_CAPABILITY"));
    }
    if cmd["epoch"] != h.epoch || cmd["observed_revision"].as_u64().unwrap() > h.revision {
        return Err(error(StatusCode::CONFLICT, "REVISION_MISMATCH"));
    }
    let cid = cmd["command_id"].as_str().unwrap();
    let logical = json!([cmd["actor_ids"], cmd["input"]]);
    h.commands
        .retain(|_, (_, _, t)| t.elapsed() < Duration::from_secs(1800));
    let status = if let Some((existing, _, _)) = h.commands.get(cid) {
        if *existing != logical {
            return Err(error(StatusCode::CONFLICT, "COMMAND_ID_REUSED"));
        }
        "duplicate"
    } else {
        if h.commands.len() >= 8192 {
            return Err(error(StatusCode::TOO_MANY_REQUESTS, "COMMAND_LIMIT"));
        }
        let result = h.apply(&cmd);
        h.emit("command.result", result.clone());
        h.commands
            .insert(cid.into(), (logical, result, Instant::now()));
        app.changed.send_replace(());
        "accepted"
    };
    Ok(Json(
        json!({"protocol":WIRE,"type":"command.receipt","session_id":sid,"command_id":cid,"status":status}),
    ))
}
async fn status(
    State(app): State<App>,
    Path((sid, cid)): Path<(String, String)>,
    headers: HeaderMap,
) -> Reply<Json<Value>> {
    app.authorize(&headers)?;
    let h = app.inner.lock().unwrap();
    if !h.sessions.contains_key(&sid) {
        return Err(error(StatusCode::NOT_FOUND, "UNKNOWN_SESSION"));
    }
    let result = h.commands.get(&cid).map(|(_, v, _)| v);
    Ok(Json(
        json!({"protocol":WIRE,"type":"command.status","session_id":sid,"command_id":cid,"status":if result.is_some(){"terminal"}else{"unknown"},"result":result}),
    ))
}
#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    use anyhow::{Context, bail, ensure};
    let mut args = std::env::args().skip(1);
    let mut port = 0u16;
    let mut project = None;
    let mut locked = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--project" => {
                project = Some(std::path::PathBuf::from(
                    args.next().context("expected project")?,
                ))
            }
            "--port" => port = args.next().context("expected port")?.parse()?,
            "--locked" => locked = true,
            _ => bail!("unsupported argument {arg}"),
        }
    }
    let token = std::env::var("AGF_BACKEND_TOKEN").context("set AGF_BACKEND_TOKEN")?;
    ensure!(!token.is_empty(), "empty token");
    let (p, mut snap) = if let Some(file) = project {
        (
            agf_assets::Project::load(&file)?,
            serde_json::from_slice(&std::fs::read(file.with_file_name("initial-view.json"))?)?,
        )
    } else {
        (
            agf_assets::Project::demo()?,
            serde_json::from_str::<Value>(include_str!(
                "../../../examples/valid/01-snapshot.json"
            ))?,
        )
    };
    wire::validate(&snap)?;
    ensure!(snap["type"] == "view.snapshot", "expected snapshot");
    let mut view = snap["payload"]["view"].take();
    view["ui"]["actions"] = json!([]);
    let h = Hall {
        epoch: id(),
        project: p.config["project_id"].as_str().unwrap().into(),
        hash: p.lock["content_hash"].as_str().unwrap().into(),
        view,
        revision: 0,
        locked,
        sessions: Default::default(),
        commands: Default::default(),
    };
    let app = App {
        inner: Arc::new(Mutex::new(h)),
        token,
        changed: tokio::sync::watch::channel(()).0,
    };
    let service = Router::new()
        .route("/v0/sessions", post(handshake))
        .route("/v0/sessions/{id}/events", get(events))
        .route("/v0/sessions/{id}/commands", post(submit))
        .route("/v0/sessions/{id}/commands/{cid}", get(status))
        .layer(DefaultBodyLimit::max(256 * 1024))
        .with_state(app);
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    println!("http://{}", listener.local_addr()?);
    axum::serve(listener, service).await?;
    Ok(())
}
