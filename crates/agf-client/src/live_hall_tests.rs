use super::*;
use crate::{Mode, player_frame};
use anyhow::{Context, Result, ensure};
use std::{
    collections::HashMap,
    fs,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
};

struct Server {
    child: Child,
    dir: PathBuf,
    url: String,
    token: String,
    retain: bool,
}
impl Server {
    fn start(scenario: &str) -> Result<Self> {
        Self::with_project(scenario, None)
    }
    fn with_project(scenario: &str, project: Option<&Path>) -> Result<Self> {
        let root = std::env::var_os("AGF_LIVE_EVIDENCE").map(PathBuf::from);
        let folder = root
            .clone()
            .unwrap_or_else(std::env::temp_dir)
            .join(format!("{scenario}-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&folder)?;
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/live/fault_server.py");
        let token = uuid::Uuid::new_v4().to_string();
        let mut child = Command::new("python3")
            .arg(fixture)
            .arg(&folder)
            .arg(scenario)
            .args(project)
            .env("AGF_BACKEND_TOKEN", &token)
            .env("PYTHONDONTWRITEBYTECODE", "1")
            .stdout(Stdio::piped())
            .spawn()?;
        let mut url = String::new();
        BufReader::new(child.stdout.take().unwrap()).read_line(&mut url)?;
        let server = Self {
            child,
            dir: folder,
            url: url.trim().into(),
            token,
            retain: root.is_some(),
        };
        ensure!(
            server.url.starts_with("http://127.0.0.1:"),
            "fixture did not start"
        );
        Ok(server)
    }
    fn events(&self) -> Result<Vec<Value>> {
        fs::read_to_string(self.dir.join("events.jsonl"))?
            .lines()
            .map(|s| Ok(serde_json::from_str(s)?))
            .collect()
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if !self.retain {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }
}

fn await_frame(h: &mut LiveHall, label: &str, condition: impl Fn(&LiveHall) -> bool) -> Result<()> {
    let limit = Instant::now() + Duration::from_secs(12);
    loop {
        h.refresh();
        if condition(h) {
            return Ok(());
        }
        ensure!(
            h.frame.phase != Phase::Failed && Instant::now() < limit,
            "{label}: {:?}, seq {}, rev {:?}, {}, {:?}",
            h.frame.phase,
            h.frame.seq,
            h.frame.revision,
            h.frame.note,
            h.frame.commands
        );
        thread::sleep(Duration::from_millis(8));
    }
}
struct Input {
    ctx: egui::Context,
    mode: Mode,
    labels: HashMap<String, egui::Pos2>,
    viewport: [u32; 4],
}
impl Input {
    fn new(mode: Mode) -> Self {
        Self {
            ctx: Default::default(),
            mode,
            labels: HashMap::new(),
            viewport: [0; 4],
        }
    }
    fn frame(&mut self, player: &mut LiveHall, events: Vec<egui::Event>) {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(960., 740.),
            )),
            events,
            ..Default::default()
        };
        let (mut out, viewport) = player_frame(&self.ctx, raw, player, &mut self.mode, [960, 740]);
        self.viewport = viewport;
        self.labels.clear();
        for item in out.shapes {
            if let egui::Shape::Text(t) = item.shape {
                self.labels
                    .insert(t.galley.text().into(), t.visual_bounding_rect().center());
            }
        }
        out.textures_delta.clear();
    }
    fn click(&mut self, h: &mut LiveHall, p: egui::Pos2) {
        for pressed in [true, false] {
            self.frame(
                h,
                vec![
                    egui::Event::PointerMoved(p),
                    egui::Event::PointerButton {
                        pos: p,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
            );
        }
    }
    fn label(&mut self, h: &mut LiveHall, label: &str) -> Result<()> {
        self.frame(h, vec![]);
        let pos = *self
            .labels
            .get(label)
            .with_context(|| format!("widget {label} absent: {:?}", self.labels.keys()))?;
        self.click(h, pos);
        Ok(())
    }
    fn select_door(&mut self, h: &mut LiveHall) -> Result<()> {
        self.frame(h, vec![]);
        let [left, top, w, height] = self.viewport;
        let p = h
            .camera(self.mode, [w, height])
            .project(if self.mode == Mode::Map {
                [5., 0., 2.1]
            } else {
                [5., 1.55, 2.5]
            });
        self.click(h, egui::pos2(left as f32 + p[0], top as f32 + p[1]));
        ensure!(
            h.selected.as_deref() == Some("door-study"),
            "map click missed door"
        );
        Ok(())
    }
    fn door(&mut self, h: &mut LiveHall) -> Result<()> {
        self.select_door(h)?;
        self.label(h, "打开")
    }
}
fn door_state(h: &LiveHall) -> Option<&str> {
    h.frame.view["entities"]
        .as_array()?
        .iter()
        .find(|o| o["object_id"] == "door-study")?["state"]
        .as_str()
}

#[test]
fn live_input_resume_and_exact_text() -> Result<()> {
    let s = Server::start("reconnect")?;
    let mut hall = LiveHall::new(&s.url, &s.token)?;
    await_frame(&mut hall, "initial live barrier", |h| {
        h.frame.phase == Phase::Ready
    })?;
    assert_eq!(door_state(&hall), Some("closed"));
    let mut input = Input::new(Mode::Map);
    input.door(&mut hall)?;
    await_frame(&mut hall, "replay before fresh barrier", |h| {
        h.frame.generation >= 2
            && h.frame.phase == Phase::Synchronizing
            && door_state(h) == Some("open")
            && h.frame.seq >= 5
    })?;
    assert!(
        hall.game
            .send(&hall.frame, text_intent("等待", None))
            .is_err()
    );
    fs::write(s.dir.join("release"), b"ready")?;
    await_frame(&mut hall, "recovered terminal result", |h| {
        h.frame.phase == Phase::Ready && h.frame.commands.iter().any(|c| c.status == "succeeded")
    })?;
    let original = "  我想听门后的动静。\n再等一下。  ";
    input.frame(&mut hall, vec![]);
    let p = input
        .ctx
        .read_response(egui::Id::unique("intent-draft"))
        .context("text control")?
        .rect
        .center();
    input.click(&mut hall, p);
    input.frame(&mut hall, vec![egui::Event::Text(original.into())]);
    assert_eq!(hall.draft, original);
    input.label(&mut hall, "发送")?;
    await_frame(&mut hall, "text committed", |h| {
        h.frame.view["ui"]["log"]
            .as_array()
            .is_some_and(|log| log.iter().any(|m| m["text"] == original))
            && h.frame
                .commands
                .iter()
                .filter(|c| c.status == "succeeded")
                .count()
                == 2
    })?;
    let history = s.events()?;
    let posts: Vec<_> = history.iter().filter(|v| v["kind"] == "posted").collect();
    assert_eq!(posts.len(), 2);
    assert_eq!(
        posts[0]["body"]["input"]["targets"][0]["object_id"],
        "door-study"
    );
    assert_eq!(posts[1]["body"]["input"]["text"], original);
    assert_eq!(
        posts[1]["body"]["input"]["context"]["selected_object_ids"][0],
        "door-study"
    );
    assert!(
        history
            .iter()
            .any(|v| v["kind"] == "attach"
                && v["cursor"].as_str().is_some_and(|v| v.ends_with(":2")))
    );
    assert!(
        history
            .iter()
            .any(|v| v["kind"] == "queried" && v["id"] == posts[0]["body"]["command_id"])
    );
    assert_eq!(hall.frame.revision, Some(2));
    Ok(())
}
#[test]
fn locked_door_rejects_3d_input() -> Result<()> {
    let server = Server::start("reject")?;
    let mut h = LiveHall::new(&server.url, &server.token)?;
    await_frame(&mut h, "sync", |h| h.frame.phase == Phase::Ready)?;
    Input::new(Mode::Diorama).door(&mut h)?;
    await_frame(&mut h, "rejection", |h| {
        h.frame
            .commands
            .iter()
            .any(|c| c.status == "rejected" && c.message.contains("门锁着"))
    })?;
    assert_eq!(door_state(&h), Some("closed"));
    assert_eq!(h.frame.revision, Some(0));
    Ok(())
}
#[test]
fn sequence_gap_recovers_with_snapshot() -> Result<()> {
    let server = Server::start("gap")?;
    let mut h = LiveHall::new(&server.url, &server.token)?;
    await_frame(&mut h, "sync", |h| h.frame.phase == Phase::Ready)?;
    Input::new(Mode::Diorama).door(&mut h)?;
    await_frame(&mut h, "fresh snapshot", |h| {
        h.frame.generation >= 2
            && h.frame.phase == Phase::Ready
            && door_state(h) == Some("open")
            && h.frame.commands.iter().any(|c| c.status == "succeeded")
    })?;
    assert!(
        server
            .events()?
            .iter()
            .any(|v| v["kind"] == "attach" && v["force"] == true && v["cursor"].is_null())
    );
    assert_eq!(h.selected.as_deref(), Some("door-study"));
    Ok(())
}

#[test]
fn replay_of_captured_socket_messages_matches_live_commands_and_effects() -> Result<()> {
    use agf_core::replay::Replica;
    use agf_protocol::Envelope;
    use std::collections::BTreeSet;

    let server = Server::start("semantic_trace")?;
    let mut hall = LiveHall::new(&server.url, &server.token)?;
    await_frame(&mut hall, "sync", |h| h.frame.phase == Phase::Ready)?;
    Input::new(Mode::Map).door(&mut hall)?;
    await_frame(&mut hall, "command and effect", |h| {
        h.frame.commands.iter().any(|c| c.status == "succeeded") && !h.frame.cues.is_empty()
    })?;
    let records = server.events()?;
    let posted: Vec<_> = records.iter().filter(|v| v["kind"] == "posted").collect();
    assert_eq!(posted.len(), 1);
    assert_eq!(posted[0]["body"]["input"]["action_id"], "door.open");
    assert_eq!(
        posted[0]["body"]["input"]["targets"][0]["object_id"],
        "door-study"
    );
    let live_commands: BTreeSet<_> = hall
        .frame
        .commands
        .iter()
        .map(|c| (c.id.clone(), c.status.clone()))
        .collect();
    let live_effects: BTreeSet<_> = hall
        .frame
        .cues
        .iter()
        .map(|c| c.payload["event_id"].as_str().unwrap().to_owned())
        .collect();
    let wire: Vec<_> = records
        .iter()
        .filter(|v| v["kind"] == "wire")
        .map(|v| v["envelope"].to_string())
        .collect();
    let mut state = Replica::default();
    let mut commands = BTreeSet::new();
    let mut effects = BTreeSet::new();
    let mut steps = Vec::new();
    for line in &wire {
        let event = Envelope::decode(line)?;
        let seq = event.seq;
        if event.kind == "command.result" {
            commands.insert((
                event.payload["command_id"].as_str().unwrap().to_owned(),
                event.payload["status"].as_str().unwrap().to_owned(),
            ));
        }
        state.apply_at(event, seq * 16)?;
        effects.extend(
            state
                .transient
                .active
                .iter()
                .map(|c| c.payload["event_id"].as_str().unwrap().to_owned()),
        );
        steps.push(state.inspect());
    }
    assert_eq!(state.view(), hall.frame.view.as_ref());
    assert_eq!(state.seq, hall.frame.seq);
    assert_eq!(commands, live_commands);
    assert_eq!(effects, live_effects);
    assert_eq!(effects.len() as u64, state.transient.effect_count);
    state.disconnected();
    for line in wire.iter().skip(2) {
        let mut replay = Envelope::decode(line)?;
        replay.mark_replay();
        state.apply(replay)?;
    }
    assert!(!state.ready);
    assert_eq!(effects.len() as u64, state.transient.effect_count);
    assert!(state.transient.active.is_empty());
    assert_eq!(state.view(), hall.frame.view.as_ref());
    fs::write(server.dir.join("wire.trace.jsonl"), wire.join("\n") + "\n")?;
    let result = serde_json::json!({"scope":"public synthetic door command", "posted":posted[0]["body"]["input"],
        "commands":commands, "effects":effects,"duplicate_replay_new_effects":0,"steps":steps});
    fs::write(
        server.dir.join("semantic.json"),
        serde_json::to_vec_pretty(&result)?,
    )?;
    Ok(())
}
#[test]
fn failed_live_reload_retains_authority_until_repaired() -> Result<()> {
    let dir = tempfile::tempdir()?;
    agf_assets::project::initialize(dir.path())?;
    let file = dir.path().join("project.agf.json");
    let data = agf_assets::Project::load(&file)?;
    let watch = crate::watch::Watch::start(&file, &data)?;
    let server = Server::with_project("reload", Some(&file))?;
    let mut hall = LiveHall::with_project(data, Mode::Map, &server.url, &server.token)?;
    hall.watch = Some(watch);
    await_frame(&mut hall, "sync", |h| h.frame.phase == Phase::Ready)?;
    let scene = dir.path().join("hall.scene.json");
    let original = fs::read(&scene)?;
    fs::write(&scene, b"{")?;
    await_frame(&mut hall, "failed reload", |h| h.reload_error.is_some())?;
    assert!(
        hall.ready_to_capture()
            .unwrap_err()
            .contains("ASSET_RELOAD_FAILED")
    );
    Input::new(Mode::Map).door(&mut hall)?;
    await_frame(&mut hall, "old authority stays interactive", |h| {
        h.frame.revision == Some(1)
    })?;
    assert_eq!(hall.content_generation, 1);
    assert!(hall.ready_to_capture().is_err());
    fs::write(scene, original)?;
    await_frame(&mut hall, "ready after repair", |h| {
        h.content_generation == 2 && h.ready_to_capture() == Ok(true)
    })?;
    assert_eq!(door_state(&hall), Some("open"));
    Ok(())
}
#[test]
fn pending_is_painted_before_the_remote_command_returns() -> Result<()> {
    let server = Server::start("slow_submit")?;
    let mut hall = LiveHall::new(&server.url, &server.token)?;
    await_frame(&mut hall, "sync", |h| h.frame.phase == Phase::Ready)?;
    let mut input = Input::new(Mode::Map);
    // Prepare a stable frame before timing the same pointer route used by players.
    input.select_door(&mut hall)?;
    input.frame(&mut hall, vec![]);
    let open = *input.labels.get("打开").context("missing open action")?;
    let submitted = Instant::now();
    input.click(&mut hall, open);
    loop {
        hall.refresh();
        input.frame(&mut hall, vec![]);
        if input.labels.contains_key("正在提交") {
            break;
        }
        ensure!(
            submitted.elapsed() < Duration::from_secs(2),
            "missing local pending label"
        );
        thread::yield_now();
    }
    let elapsed = submitted.elapsed();
    assert_eq!(hall.frame.revision, Some(0));
    assert_eq!(door_state(&hall), Some("closed"));
    let record = serde_json::json!({"pointer_to_pending_ui_ms":elapsed.as_secs_f64()*1000.0,"endpoint":"player panel text shape","receipt_released":false,"revision":0});
    fs::write(
        server.dir.join("feedback.json"),
        serde_json::to_vec_pretty(&record)?,
    )?;
    fs::write(server.dir.join("release"), b"ready")?;
    await_frame(&mut hall, "terminal", |h| {
        h.frame.revision == Some(1) && door_state(h) == Some("open")
    })?;
    ensure!(
        elapsed <= Duration::from_millis(100),
        "pending feedback exceeded budget: {elapsed:?}"
    );
    Ok(())
}
#[test]
fn inbound_burst_resynchronizes_and_accepts_next_action_once() -> Result<()> {
    let server = Server::start("backlog")?;
    let mut hall = LiveHall::new(&server.url, &server.token)?;
    await_frame(&mut hall, "queue overflow", |h| {
        h.frame.phase == Phase::Reconnecting && h.frame.note.contains("INBOUND_QUEUE_LIMIT")
    })?;
    await_frame(&mut hall, "fresh snapshot", |h| {
        h.frame.phase == Phase::Ready && h.frame.generation == 2 && h.frame.revision == Some(0)
    })?;
    Input::new(Mode::Map).door(&mut hall)?;
    await_frame(&mut hall, "first post-recovery action", |h| {
        h.frame.revision == Some(1) && door_state(h) == Some("open")
    })?;
    let events = server.events()?;
    assert_eq!(events.iter().filter(|e| e["kind"] == "posted").count(), 1);
    assert_eq!(
        events
            .iter()
            .filter(|e| e["kind"] == "attach" && e["force"] == true && e["cursor"].is_null())
            .count(),
        1
    );
    Ok(())
}
#[test]
fn negotiated_patch_limit_forces_one_coherent_snapshot() -> Result<()> {
    let s = Server::start("patch_limit")?;
    let mut h = LiveHall::new(&s.url, &s.token)?;
    await_frame(&mut h, "sync", |h| h.frame.phase == Phase::Ready)?;
    Input::new(Mode::Map).door(&mut h)?;
    await_frame(&mut h, "bounded recovery", |h| {
        h.frame.phase == Phase::Ready && h.frame.generation == 2 && door_state(h) == Some("open")
    })?;
    assert!(
        s.events()?
            .iter()
            .any(|v| v["kind"] == "attach" && v["force"] == true)
    );
    assert_eq!(h.frame.revision, Some(1));
    Ok(())
}
#[test]
fn removing_selected_object_in_replay_clears_player_selection() -> Result<()> {
    let s = Server::start("remove")?;
    let mut h = LiveHall::new(&s.url, &s.token)?;
    await_frame(&mut h, "initial", |h| h.frame.phase == Phase::Ready)?;
    Input::new(Mode::Map).door(&mut h)?;
    await_frame(&mut h, "resumed removal", |h| {
        h.frame.phase == Phase::Ready && h.frame.generation >= 2 && h.frame.revision == Some(2)
    })?;
    assert!(h.selected.is_none());
    assert!(door_state(&h).is_none());
    Ok(())
}
#[test]
fn unknown_post_is_queried_by_original_id_without_resubmission() -> Result<()> {
    let s = Server::start("unknown")?;
    let mut h = LiveHall::new(&s.url, &s.token)?;
    await_frame(&mut h, "sync", |h| h.frame.phase == Phase::Ready)?;
    let mut input = Input::new(Mode::Map);
    input.door(&mut h)?;
    await_frame(&mut h, "unknown result", |h| {
        h.frame.commands.iter().any(|c| c.status == "unknown")
    })?;
    let id = h.frame.commands.iter().next().unwrap().id.clone();
    input.label(&mut h, "查询结果")?;
    await_frame(&mut h, "second lookup", |_| {
        s.events().is_ok_and(|e| {
            e.iter()
                .filter(|v| v["kind"] == "queried" && v["id"] == id)
                .count()
                == 2
        })
    })?;
    assert_eq!(
        s.events()?
            .iter()
            .filter(|v| v["kind"] == "not_registered")
            .count(),
        1
    );
    assert_eq!(door_state(&h), Some("closed"));
    assert_eq!(h.frame.revision, Some(0));
    Ok(())
}
#[test]
fn incompatible_content_never_opens_event_stream() -> Result<()> {
    let s = Server::start("wrong_content")?;
    let mut h = LiveHall::new(&s.url, &s.token)?;
    await_frame(&mut h, "mismatch", |h| h.frame.phase == Phase::Failed)?;
    assert!(h.frame.note.contains("CONTENT_HASH_MISMATCH"));
    assert!(h.frame.view.is_null());
    assert!(!s.dir.join("events.jsonl").exists());
    Ok(())
}

#[test]
fn draft_precedes_final_log_in_normal_player_panel() -> Result<()> {
    let s = Server::start("draft")?;
    let mut h = LiveHall::new(&s.url, &s.token)?;
    await_frame(&mut h, "sync", |h| h.frame.phase == Phase::Ready)?;
    let original = "  先听一听。  ";
    h.send(text_intent(original, None));
    await_frame(&mut h, "draft", |h| {
        h.frame.drafts.iter().any(|v| v == original)
    })?;
    assert_eq!(h.frame.revision, Some(0));
    let mut ui = Input::new(Mode::Map);
    ui.frame(&mut h, vec![]);
    assert!(ui.labels.contains_key(original));
    fs::write(s.dir.join("release"), b"continue")?;
    await_frame(&mut h, "final", |h| {
        h.frame.revision == Some(1) && h.frame.drafts.is_empty()
    })?;
    assert_eq!(
        h.frame.view["ui"]["log"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["text"] == original)
            .count(),
        1
    );
    Ok(())
}

#[test]
fn narrative_claim_does_not_open_door_or_publish_hidden_witness() -> Result<()> {
    let server = Server::start("draft")?;
    let mut h = LiveHall::new(&server.url, &server.token)?;
    let mut panel = Input::new(Mode::Map);
    let claim = "书房门已经开了。";
    await_frame(&mut h, "initial", |h| h.frame.phase == Phase::Ready)?;
    assert!(h.send(text_intent(claim, None)));
    await_frame(&mut h, "prose draft", |h| {
        h.frame.drafts.iter().any(|t| t == claim)
    })?;
    for committed in [false, true] {
        if committed {
            fs::write(server.dir.join("release"), b"continue")?;
            await_frame(&mut h, "published log", |h| {
                h.frame.revision == Some(1) && h.frame.drafts.is_empty()
            })?;
        }
        panel.frame(&mut h, vec![]);
        assert!(panel.labels.contains_key(claim));
        assert_eq!(door_state(&h), Some("closed"));
        let visible = serde_json::json!({"inspect":h.inspect(), "view":h.frame.view.as_ref(), "panel":panel.labels.keys().collect::<Vec<_>>()});
        let bytes = serde_json::to_string(&visible)?;
        for secret in ["keeper-witness", "未公开的证人"] {
            assert!(!bytes.contains(secret));
        }
        fs::write(
            server.dir.join(if committed {
                "committed.json"
            } else {
                "draft.json"
            }),
            bytes,
        )?;
    }
    Ok(())
}
#[test]
fn second_external_project_owns_grid_prefab_and_action_target() -> Result<()> {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/archive-room/project.agf.json");
    for mode in [Mode::Map, Mode::Diorama] {
        let server = Server::start("archive")?;
        let mut h = LiveHall::with_project(
            agf_assets::Project::load(&path)?,
            mode,
            &server.url,
            &server.token,
        )?;
        await_frame(&mut h, "external scene", |h| h.frame.phase == Phase::Ready)?;
        assert_eq!(h.scene.bounds, [10., 20., 26., 30.]);
        let tiles: Vec<_> = h.scene.shapes.iter().filter(|s| s.cell.is_some()).collect();
        assert_eq!(tiles.len(), 40);
        assert_eq!(tiles[0].cell, Some([0, 0]));
        assert_eq!(tiles[39].cell, Some([7, 4]));
        assert!((tiles[0].min[0] - 10.024).abs() < 0.001);
        let mut ui = Input::new(mode);
        ui.frame(&mut h, vec![]);
        let [left, top, w, height] = ui.viewport;
        let point = if mode == Mode::Map {
            [23., 0., 26.6]
        } else {
            [23., 1., 27.]
        };
        let pos = h.camera(mode, [w, height]).project(point);
        assert!(
            (0.0..w as f32).contains(&pos[0]) && (0.0..height as f32).contains(&pos[1]),
            "{mode:?} gate off screen at {pos:?}"
        );
        ui.click(
            &mut h,
            egui::pos2(left as f32 + pos[0], top as f32 + pos[1]),
        );
        assert_eq!(h.selected.as_deref(), Some("archive-gate"));
        ui.label(&mut h, "打开")?;
        await_frame(&mut h, "second project action", |h| {
            h.frame.revision == Some(1)
        })?;
        let gate = h.frame.view["entities"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["object_id"] == "archive-gate")
            .unwrap();
        assert_eq!(gate["state"], "open");
        assert!(server.events()?.iter().any(|v| v["kind"] == "posted"
            && v["body"]["input"]["targets"][0]["object_id"] == "archive-gate"));
    }
    Ok(())
}

#[test]
#[ignore = "requires compiled agf-hall-server example via AGF_RUST_SERVER"]
fn independent_rust_backend_uses_player_actions_and_exact_chinese() -> Result<()> {
    let exe = std::env::var_os("AGF_RUST_SERVER").context("AGF_RUST_SERVER")?;
    for (mode, locked) in [(Mode::Map, false), (Mode::Diorama, true)] {
        let token = uuid::Uuid::new_v4().to_string();
        let mut cmd = Command::new(&exe);
        if locked {
            cmd.arg("--locked");
        }
        let mut child = cmd
            .env("AGF_BACKEND_TOKEN", &token)
            .stdout(Stdio::piped())
            .spawn()?;
        let mut url = String::new();
        BufReader::new(child.stdout.take().unwrap()).read_line(&mut url)?;
        let server = Server {
            child,
            dir: std::env::temp_dir().join(uuid::Uuid::new_v4().to_string()),
            url: url.trim().into(),
            token,
            retain: true,
        };
        let mut h = LiveHall::new(&server.url, &server.token)?;
        await_frame(&mut h, "rust session ready", |h| {
            h.frame.phase == Phase::Ready
        })?;
        let mut ui = Input::new(mode);
        ui.door(&mut h)?;
        let end = if locked { "rejected" } else { "succeeded" };
        await_frame(&mut h, "rust door result", |h| {
            h.frame.commands.iter().any(|c| c.status == end)
        })?;
        assert_eq!(door_state(&h), Some(if locked { "closed" } else { "open" }));
        let text = "  靠近门，听听。\n我等着。  ";
        ui.frame(&mut h, vec![]);
        let p = ui
            .ctx
            .read_response(egui::Id::unique("intent-draft"))
            .context("text input")?
            .rect
            .center();
        ui.click(&mut h, p);
        ui.frame(&mut h, vec![egui::Event::Text(text.into())]);
        ui.label(&mut h, "发送")?;
        await_frame(&mut h, "rust exact narrative", |h| {
            h.frame.view["ui"]["log"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["text"] == text)
        })?;
        assert_eq!(h.frame.revision, Some(if locked { 1 } else { 2 }));
    }
    Ok(())
}

#[test]
fn content_authored_in_an_empty_project_is_clickable_in_both_modes() -> Result<()> {
    use agf_assets::{cook, project};
    let dir = tempfile::tempdir()?;
    project::initialize(dir.path())?;
    let path = dir.path().join("project.agf.json");
    let snapshot = dir.path().join("initial-view.json");
    let prefabs = dir.path().join("prefabs.json");
    let mut defs: Value = serde_json::from_slice(&fs::read(&prefabs)?)?;
    let list = defs["prefabs"].as_array_mut().unwrap();
    let mut prefab = list
        .iter()
        .find(|v| v["prefab_id"] == "prop.door")
        .unwrap()
        .clone();
    prefab["prefab_id"] = "prop.greenhouse-hatch".into();
    list.push(prefab);
    fs::write(&prefabs, serde_json::to_vec_pretty(&defs)?)?;
    let mut data: Value = serde_json::from_slice(&fs::read(&snapshot)?)?;
    let entities = data["payload"]["view"]["entities"].as_array_mut().unwrap();
    let mut hatch = entities
        .iter()
        .find(|v| v["object_id"] == "door-study")
        .unwrap()
        .clone();
    hatch["id"] = "view-greenhouse-hatch".into();
    hatch["object_id"] = "greenhouse-hatch".into();
    hatch["prefab"] = "prop.greenhouse-hatch".into();
    hatch["label"] = "温室活板门".into();
    hatch["pose"]["u"] = 8.into();
    hatch["pose"]["v"] = 4.into();
    entities.push(hatch);
    fs::write(&snapshot, serde_json::to_vec_pretty(&data)?)?;
    cook::publish(&path, None)?;
    for mode in [Mode::Map, Mode::Diorama] {
        let server = Server::with_project("authored", Some(&path))?;
        let mut h = LiveHall::with_project(
            agf_assets::Project::load(&path)?,
            mode,
            &server.url,
            &server.token,
        )?;
        await_frame(&mut h, "authored project ready", |h| {
            h.frame.phase == Phase::Ready
        })?;
        let mut ui = Input::new(mode);
        ui.frame(&mut h, vec![]);
        let [left, top, w, height] = ui.viewport;
        let shape = h
            .scene
            .shapes
            .iter()
            .find(|s| s.object.as_deref() == Some("greenhouse-hatch"))
            .context("authored object missing")?;
        let (lo, hi) = shape.placement.proxy.unwrap_or((shape.min, shape.max));
        let center = (glam::Vec3::from(lo) + glam::Vec3::from(hi)) * 0.5;
        let world = shape
            .placement
            .pick_transform
            .unwrap_or(shape.placement.model)
            .transform_point3(center);
        let pos = h.camera(mode, [w, height]).project(world.to_array());
        ui.click(
            &mut h,
            egui::pos2(left as f32 + pos[0], top as f32 + pos[1]),
        );
        assert_eq!(h.selected.as_deref(), Some("greenhouse-hatch"));
        ui.label(&mut h, "打开")?;
        await_frame(&mut h, "authored action commit", |h| {
            h.frame.revision == Some(1)
        })?;
        let state = h.inspect();
        assert_eq!(
            state["semantic"]["entities_by_object"]["greenhouse-hatch"]["state"],
            "open"
        );
        assert_eq!(
            state["semantic"]["entities_by_object"]["door-study"]["state"],
            "closed"
        );
        assert!(server.events()?.iter().any(|v| v["kind"] == "posted"
            && v["body"]["input"]["targets"][0]["object_id"] == "greenhouse-hatch"));
    }
    Ok(())
}

#[test]
fn loopback_handshake_can_wait_for_the_transport_to_start_listening() -> Result<()> {
    let server = Server::start("delayed_listen")?;
    let address = server.url.trim_start_matches("http://").parse()?;
    assert!(std::net::TcpStream::connect_timeout(&address, Duration::from_millis(100)).is_err());
    let mut player = LiveHall::new(&server.url, &server.token)?;
    // Keep the bound port closed longer than the first retry interval.
    thread::sleep(Duration::from_millis(350));
    fs::write(server.dir.join("listen"), b"accept")?;
    await_frame(&mut player, "delayed initial handshake", |h| {
        h.frame.phase == Phase::Ready
    })?;
    assert_eq!(player.frame.revision, Some(0));
    Ok(())
}
