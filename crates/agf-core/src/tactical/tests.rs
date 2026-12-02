//! Scenario tests for the tactical layer on a synthetic world: a flat field, a long wall, a deck
//! reached by a flight of steps, all baked into a multi-tile navmesh, then clicked through the
//! same input path the window and replays use.
use super::commands::DemoBackend;
use super::data::*;
use super::nav::lint::lint_path;
use super::nav::{NavMesh, NavParams, smooth};
use super::pick::PickHit;
use super::sim::*;
use super::TacticalEvent;
use crate::play::collision::{CollisionWorld, FnGround, Ground};
use crate::play::controller::{ControllerParams, World};
use crate::play::input::{InputMap, RawInput};
use glam::{Vec2, Vec3};
use std::sync::Arc;

type Flat = FnGround<fn(f32, f32) -> f32>;
const REGION: [f32; 4] = [-30.0, -30.0, 30.0, 30.0];

fn world() -> (Flat, CollisionWorld) {
    let g: Flat = FnGround(|_, _| 0.0, None);
    let mut cw = CollisionWorld::from_ground(&g, REGION, 0.5, 0.2);
    // A wall across z = 5 from x = -12 to 12.
    cw.set_owner(Some(1));
    cw.add_box(Vec3::new(-12.0, -0.5, 5.0), Vec3::new(12.0, 3.0, 5.6), "wall");
    // A deck 1.6 m high at x 14..22, z -6..2, with steps (0.2 m each) up from the west.
    cw.set_owner(Some(2));
    cw.add_box(Vec3::new(14.0, -0.5, -6.0), Vec3::new(22.0, 1.6, 2.0), "deck");
    for k in 0..8 {
        let x0 = 14.0 - (8 - k) as f32 * 0.35;
        cw.add_box(Vec3::new(x0, -0.5, -3.0), Vec3::new(x0 + 0.35, 0.2 * (k + 1) as f32, -1.6), "steps");
    }
    cw.set_owner(None);
    (g, cw)
}

fn params() -> NavParams {
    NavParams { region: REGION, tile_cells: 64, max_climb_m: 0.4, ..Default::default() }
}

fn bake(cw: &CollisionWorld, cache: Option<&std::path::Path>) -> NavMesh {
    NavMesh::bake(cw, &params(), Vec::new(), cache).expect("bake")
}

#[test]
fn bake_paths_cross_tiles_go_around_walls_and_up_steps() {
    let (_, cw) = world();
    let nav = bake(&cw, None);
    assert!(nav.stats.tiles >= 25, "{:?}", nav.stats);
    assert!(nav.stats.polygons > 20);
    // Around the wall: straight line would be 15 m; the wall forces a detour.
    let from = nav.sample(Vec3::new(0.0, 0.0, -5.0), 1.0).unwrap();
    let to = nav.sample(Vec3::new(0.0, 0.0, 12.0), 1.0).unwrap();
    let p = nav.find_path(from, to, 0.0).unwrap();
    assert!(p.reached && p.length_m > 20.0, "{} m", p.length_m);
    let ctl = ControllerParams::default();
    let sm = smooth(&nav, &p, 0.9);
    let l = lint_path(&sm, to, &cw, &ctl);
    assert!(l.ok(), "{:?}", l.violations);
    // Across many tiles (the field is 6x6 tiles of 10.24 m).
    let a = nav.sample(Vec3::new(-25.0, 0.0, -25.0), 1.0).unwrap();
    let b = nav.sample(Vec3::new(25.0, 0.0, 25.0), 1.0).unwrap();
    let q = nav.find_path(a, b, 0.0).unwrap();
    assert!(q.reached, "seams must be stitched: {:?}", nav.stats);
    assert!(super::nav::tiles_of(&nav, &q.points).len() >= 2 || q.points.len() == 2);
    // Up the steps onto the deck.
    let top = nav.sample(Vec3::new(19.0, 1.6, -2.0), 1.0).expect("deck is walkable");
    assert!(top.y > 1.4, "{top}");
    let up = nav.find_path(from, top, 0.0).unwrap();
    assert!(up.reached, "steps connect the deck");
    let l = lint_path(&smooth(&nav, &up, 0.9), top, &cw, &ctl);
    assert!(l.ok(), "{:?}", l.violations);
    assert!(l.max_step_m <= 0.45, "{}", l.max_step_m);
}

#[test]
fn unreachable_targets_fall_back_to_the_nearest_reachable_point() {
    let (_, cw) = world();
    let nav = bake(&cw, None);
    let from = nav.sample(Vec3::new(0.0, 0.0, -5.0), 1.0).unwrap();
    // Inside the wall: not on the mesh; the nearest reachable point is beside it.
    let p = nav.find_path(from, Vec3::new(0.0, 1.0, 5.3), 4.0).unwrap();
    assert!(!p.reached);
    let e = p.end().unwrap();
    assert!(Vec2::new(e.x, e.z - 5.3).length() < 2.0, "{e}");
}

#[test]
fn tiles_are_cached_by_content_hash() {
    let (_, cw) = world();
    let dir = std::env::temp_dir().join(format!("agf-nav-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let a = bake(&cw, Some(&dir));
    assert_eq!(a.stats.tiles_from_cache, 0);
    let b = bake(&cw, Some(&dir));
    assert_eq!(b.stats.tiles_from_cache, b.stats.tiles, "second bake is all cache hits");
    assert_eq!(a.stats.hash, b.stats.hash);
    assert_eq!(a.triangles(), b.triangles());
    // One more box: only the tiles it touches are rebuilt.
    let (_, mut cw2) = world();
    cw2.add_box(Vec3::new(-20.0, -0.5, -20.0), Vec3::new(-19.0, 2.0, -19.0), "crate");
    let c = bake(&cw2, Some(&dir));
    assert!(c.stats.tiles_built >= 1 && c.stats.tiles_built <= 4, "{:?}", c.stats);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn hover_worker_matches_inline_queries() {
    let (_, cw) = world();
    let nav = Arc::new(bake(&cw, None));
    let req = super::nav::hover::HoverRequest { serial: 1, from: Vec3::new(0.0, 0.0, -5.0), to: Vec3::new(3.0, 0.0, 12.0), smooth_radius_m: 0.9, fallback_m: 4.0 };
    let mut t = super::nav::hover::HoverPaths::threaded(Arc::clone(&nav));
    t.request(req.clone());
    let mut got = None;
    for _ in 0..500 {
        if let Some(r) = t.take() {
            got = Some(r);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    let got = got.expect("worker answers");
    let inline = super::nav::hover::compute(&nav, &req);
    assert_eq!(got.path, inline.path);
}

fn input_map() -> InputMap {
    InputMap::from_json(
        br#"{"schema":"agf-input-map/0.1","buttons":{"primary":["mouse:Left"],"secondary":["mouse:Right"],"add_select":["key:ShiftLeft"],
        "cancel":["key:Escape"],"toggle_walk":["key:KeyZ"],"select_1":["key:Digit1"],"select_2":["key:Digit2"],"select_3":["key:Digit3"],
        "rotate_drag":["mouse:Middle"],"recenter":["key:Home"],"highlight":["key:AltLeft"],"end_turn":["key:Enter"],
        "pan_forward":["key:KeyW"],"pan_back":["key:KeyS"],"pan_left":["key:KeyA"],"pan_right":["key:KeyD"],"rotate_left":["key:KeyQ"],"rotate_right":["key:KeyE"]},
        "mouse":{"look_button":"mouse:Middle"}}"#,
    )
    .unwrap()
}

fn action(id: &str, target: TargetKind, range: f32, verbs: &[&str]) -> ActionDef {
    ActionDef { id: id.into(), name: id.into(), icon: None, range_m: range, target, area: None, cost: Cost { label: "1".into(), available: true, reason: None }, anim: Some(ActionAnim::Clip(id.into())), sound: Some(format!("sfx:{id}")), effect_hook: None, verbs: verbs.iter().map(|v| v.to_string()).collect() }
}

fn facts(turn: TurnMode) -> TacticalFacts {
    let acts = vec![action("interact", TargetKind::Single, 0.0, &["interact"]), action("swing", TargetKind::Single, 2.0, &["attack"]), action("jump", TargetKind::GroundPoint, 5.0, &[])];
    TacticalFacts {
        interaction: InteractionConfig { party: vec!["hero".into(), "ally".into(), "ally2".into()], turn_mode: turn, ..Default::default() },
        actors: ["hero", "ally", "ally2"].iter().map(|id| ActorInfo { id: id.to_string(), name: id.to_string(), actions: acts.clone(), interactable: None, status: vec![] }).collect(),
        objects: vec![InteractableObject { id: "lever".into(), name: "Lever".into(), bounds: [[8.0, 0.0, -14.0], [8.6, 1.2, -13.4]], interactable: Interactable { verbs: vec!["interact".into()], facts: vec![], hostile: false } }],
        turn: TurnState { mode: turn, active_actor: Some("hero".into()), movement_budget_m: (turn == TurnMode::TurnBased).then_some(5.0), round: 1 },
    }
}

fn sim(turn: TurnMode, nav: Arc<NavMesh>) -> TacticalSim {
    let spawns = vec![("hero".to_string(), Vec3::new(0.0, 0.0, -5.0), 0.0), ("ally".to_string(), Vec3::new(1.5, 0.0, -6.0), 0.0), ("ally2".to_string(), Vec3::new(-1.5, 0.0, -6.0), 0.0)];
    let mut s = TacticalSim::new(TacticalConfig { camera: super::camera::TacticalCameraParams { edge_pan_px: 0.0, ..Default::default() }, ..Default::default() }, ControllerParams::default(), input_map(), Box::new(DemoBackend::new(facts(turn), 6)), nav, &spawns, false);
    s.objects = s.facts().objects.iter().map(|o| super::pick::ObjectProxy { id: o.id.clone(), lo: Vec3::from(o.bounds[0]), hi: Vec3::from(o.bounds[1]) }).collect();
    s.push(TacticalInput::Viewport { width: 1920.0, height: 1080.0 });
    s
}

fn run(s: &mut TacticalSim, w: &World, ticks: u32) {
    let surf = |_: Vec3| "terrain".to_string();
    for _ in 0..ticks {
        s.step(w, &surf);
    }
}

fn click(s: &mut TacticalSim, w: &World, aim: TacticalInput) {
    s.push(aim);
    run(s, w, 1);
    s.push(TacticalInput::Raw { event: RawInput::MouseButton { button: "Left".into(), down: true } });
    run(s, w, 1);
    s.push(TacticalInput::Raw { event: RawInput::MouseButton { button: "Left".into(), down: false } });
}

#[test]
fn click_to_move_starts_on_the_click_tick_and_arrives() {
    let (g, cw) = world();
    let nav = Arc::new(bake(&cw, None));
    let w = World { ground: &g, collision: &cw, bounds: None };
    let mut s = sim(TacticalMode::realtime(), nav);
    run(&mut s, &w, 30);
    click(&mut s, &w, TacticalInput::Aim { point: Some([0.0, 0.0, 12.0]), target: None, ground: None });
    run(&mut s, &w, 2);
    assert_eq!(s.latencies, vec![0], "moves on the tick the click is consumed");
    assert!(matches!(s.last_pick, Some(PickHit::Ground { .. })), "{:?}", s.last_pick);
    run(&mut s, &w, 120 * 15);
    let hero = s.member("hero").unwrap().feet();
    assert!(Vec2::new(hero.x, hero.z - 12.0).length() < 0.4, "{hero}");
    assert!(s.bus.log.iter().any(|(_, e)| matches!(e, TacticalEvent::MoveFinished { reached: true, .. })));
    assert!(s.bus.log.iter().any(|(_, e)| matches!(e, TacticalEvent::Footstep { .. })));
    assert!(s.bus.log.iter().any(|(_, e)| matches!(e, TacticalEvent::CommandResult { status, .. } if status == "accepted")));
}

struct TacticalMode;
impl TacticalMode {
    fn realtime() -> TurnMode {
        TurnMode::Realtime
    }
}

#[test]
fn selection_formation_and_hotkeys() {
    let (g, cw) = world();
    let nav = Arc::new(bake(&cw, None));
    let w = World { ground: &g, collision: &cw, bounds: None };
    let mut s = sim(TurnMode::Realtime, nav);
    run(&mut s, &w, 5);
    // Shift-click the ally adds it; the hotkey 3 with shift adds the third.
    s.push(TacticalInput::Raw { event: RawInput::Key { code: "ShiftLeft".into(), down: true } });
    click(&mut s, &w, TacticalInput::Aim { point: None, target: Some("ally".into()), ground: None });
    run(&mut s, &w, 1);
    s.push(TacticalInput::Raw { event: RawInput::Key { code: "Digit3".into(), down: true } });
    run(&mut s, &w, 1);
    s.push(TacticalInput::Raw { event: RawInput::Key { code: "ShiftLeft".into(), down: false } });
    s.push(TacticalInput::Raw { event: RawInput::Key { code: "Digit3".into(), down: false } });
    run(&mut s, &w, 1);
    assert_eq!(s.selection, vec!["hero", "ally", "ally2"]);
    click(&mut s, &w, TacticalInput::Aim { point: Some([-8.0, 0.0, -14.0]), target: None, ground: None });
    run(&mut s, &w, 120 * 10);
    let pos: Vec<Vec3> = s.members.iter().map(|m| m.feet()).collect();
    for i in 0..3 {
        for j in i + 1..3 {
            assert!(pos[i].distance(pos[j]) > 0.6, "formation slots stay apart: {pos:?}");
        }
        assert!(Vec2::new(pos[i].x + 8.0, pos[i].z + 14.0).length() < 4.0, "{pos:?}");
    }
}

#[test]
fn approach_then_act_walks_into_range_then_sends_the_action() {
    let (g, cw) = world();
    let nav = Arc::new(bake(&cw, None));
    let w = World { ground: &g, collision: &cw, bounds: None };
    let mut s = sim(TurnMode::Realtime, nav);
    run(&mut s, &w, 5);
    // Default verb on click: interact.
    click(&mut s, &w, TacticalInput::Aim { point: None, target: Some("lever".into()), ground: None });
    run(&mut s, &w, 120 * 8);
    let sent = s.bus.log.iter().find_map(|(t, e)| match e {
        TacticalEvent::ActionSent { action, target, .. } if action == "interact" => Some((*t, target.clone())),
        _ => None,
    });
    let (t, target) = sent.expect("interact sent after the approach");
    assert_eq!(target.as_deref(), Some("lever"));
    assert!(t > 30, "it had to walk first");
    let feet = s.member("hero").unwrap().feet();
    let d = Vec2::new(feet.x.clamp(8.0, 8.6) - feet.x, feet.z.clamp(-14.0, -13.4) - feet.z).length();
    assert!(d <= s.cfg.interact_range_m + 0.1, "acted in range: {d}");
    assert!(s.bus.log.iter().any(|(_, e)| matches!(e, TacticalEvent::ActionPlayed { sound: Some(x), .. } if x == "sfx:interact")));
    // A cancel mid-approach stops the intent.
    let mut s2 = sim(TurnMode::Realtime, Arc::clone(&s.nav));
    run(&mut s2, &w, 5);
    click(&mut s2, &w, TacticalInput::Aim { point: None, target: Some("lever".into()), ground: None });
    run(&mut s2, &w, 60);
    s2.push(TacticalInput::Raw { event: RawInput::Key { code: "Escape".into(), down: true } });
    run(&mut s2, &w, 120 * 6);
    assert!(s2.bus.log.iter().any(|(_, e)| matches!(e, TacticalEvent::IntentCancelled { .. })));
    assert!(!s2.bus.log.iter().any(|(_, e)| matches!(e, TacticalEvent::ActionSent { .. })));
}

#[test]
fn targeting_jump_shows_an_arc_and_leaps() {
    let (g, cw) = world();
    let nav = Arc::new(bake(&cw, None));
    let w = World { ground: &g, collision: &cw, bounds: None };
    let mut s = sim(TurnMode::Realtime, nav);
    run(&mut s, &w, 5);
    s.push(TacticalInput::Ui { request: UiRequest::BeginTargeting { action: "jump".into() } });
    s.push(TacticalInput::Aim { point: Some([3.0, 0.0, -5.0]), target: None, ground: None });
    run(&mut s, &w, 2);
    let t = s.targeting.clone().expect("targeting");
    assert!(t.valid, "{:?}", t.reason);
    let flat = |_: Vec3| 0.0;
    assert!(s.overlays(&flat).iter().any(|m| m.name == "arc"));
    assert_eq!(s.cursor_kind, CursorKind::Target);
    // Out of range: invalid.
    s.push(TacticalInput::Aim { point: Some([0.0, 0.0, -15.0]), target: None, ground: None });
    run(&mut s, &w, 1);
    assert!(!s.targeting.as_ref().unwrap().valid);
    assert_eq!(s.cursor_kind, CursorKind::TargetInvalid);
    s.push(TacticalInput::Aim { point: Some([3.0, 0.0, -5.0]), target: None, ground: None });
    run(&mut s, &w, 1);
    click(&mut s, &w, TacticalInput::Aim { point: Some([3.0, 0.0, -5.0]), target: None, ground: None });
    run(&mut s, &w, 150);
    let feet = s.member("hero").unwrap().feet();
    assert!(Vec2::new(feet.x - 3.0, feet.z + 5.0).length() < 0.5, "{feet}");
}

#[test]
fn turn_based_waits_for_acceptance_and_clips_to_the_budget() {
    let (g, cw) = world();
    let nav = Arc::new(bake(&cw, None));
    let w = World { ground: &g, collision: &cw, bounds: None };
    let mut s = sim(TurnMode::TurnBased, nav);
    run(&mut s, &w, 5);
    s.push(TacticalInput::Aim { point: Some([0.0, 0.0, -20.0]), target: None, ground: None });
    run(&mut s, &w, 2);
    // Preview: reachable part = budget.
    assert_eq!(s.preview.reachable_m, Some(5.0));
    let flat = |_: Vec3| 0.0;
    assert!(s.overlays(&flat).iter().any(|m| m.name == "path:beyond"));
    click(&mut s, &w, TacticalInput::Aim { point: Some([0.0, 0.0, -20.0]), target: None, ground: None });
    run(&mut s, &w, 3);
    assert!(s.latencies.is_empty(), "turn-based waits for the backend");
    run(&mut s, &w, 120 * 6);
    let feet = s.member("hero").unwrap().feet();
    let moved = Vec2::new(feet.x, feet.z + 5.0).length();
    assert!((moved - 5.0).abs() < 0.6, "clipped to the 5 m budget: moved {moved}");
    assert!(s.bus.log.iter().any(|(_, e)| matches!(e, TacticalEvent::CommandResult { status, .. } if status == "clipped")));
}

#[test]
fn faded_walls_are_not_pickable_and_upper_floors_are() {
    let (g, cw) = world();
    let nav = Arc::new(bake(&cw, None));
    let w = World { ground: &g, collision: &cw, bounds: None };
    let mut s = sim(TurnMode::Realtime, nav);
    run(&mut s, &w, 5);
    // A ray from high above the deck lands on the deck top, not the ground under it.
    let deck = s.pick_at(s.view().project(Vec3::new(18.0, 1.6, -2.0)).unwrap(), &w);
    match deck {
        Some(PickHit::Ground { nav, .. }) => assert!(nav[1] > 1.4, "{nav:?}"),
        o => panic!("{o:?}"),
    }
    // Behind the wall (camera south of it looking north over it), a point right behind the
    // wall: with the wall faded the ray passes it.
    let behind = Vec3::new(0.0, 0.0, 6.2);
    let px = s.view().project(behind).unwrap();
    s.faded = vec![1];
    match s.pick_at(px, &w) {
        Some(PickHit::Ground { nav, .. }) => assert!(Vec3::from(nav).distance(behind) < 0.6, "{nav:?}"),
        o => panic!("faded wall must be transparent: {o:?}"),
    }
}

#[test]
fn recording_replays_to_the_same_state() {
    let (g, cw) = world();
    let nav = Arc::new(bake(&cw, None));
    let w = World { ground: &g, collision: &cw, bounds: None };
    let mut live = sim(TurnMode::Realtime, Arc::clone(&nav));
    live.start_recording();
    run(&mut live, &w, 3);
    click(&mut live, &w, TacticalInput::Aim { point: Some([6.0, 0.0, 12.0]), target: None, ground: None });
    run(&mut live, &w, 200);
    live.push(TacticalInput::Ui { request: UiRequest::ToggleWalk });
    click(&mut live, &w, TacticalInput::Aim { point: Some([-6.0, 0.0, -12.0]), target: None, ground: None });
    run(&mut live, &w, 400);
    let mut rec = live.recording.take().unwrap();
    rec.tail_ticks = live.tick - rec.events.last().unwrap().0;
    let text = serde_json::to_string(&rec).unwrap();
    let rec: TacticalRecording = serde_json::from_str(&text).unwrap();
    rec.validate().unwrap();
    let mut re = sim(TurnMode::Realtime, nav);
    while re.tick < live.tick {
        re.feed(&rec);
        run(&mut re, &w, 1);
    }
    for (a, b) in live.members.iter().zip(&re.members) {
        assert_eq!(a.state.pos, b.state.pos, "{}", a.id);
    }
    assert_eq!(live.selection, re.selection);
}

#[test]
fn ui_state_and_context_actions() {
    let (g, cw) = world();
    let nav = Arc::new(bake(&cw, None));
    let w = World { ground: &g, collision: &cw, bounds: None };
    let mut s = sim(TurnMode::Realtime, nav);
    s.push(TacticalInput::Aim { point: None, target: Some("lever".into()), ground: None });
    run(&mut s, &w, 60);
    let ui = s.ui_state();
    assert_eq!(ui.party.len(), 3);
    assert_eq!(ui.selected, vec!["hero"]);
    let h = ui.hover.unwrap();
    assert_eq!(h.target.as_deref(), Some("lever"));
    assert!(h.tooltip, "tooltip after 0.3 s");
    assert_eq!(ui.cursor, CursorKind::Interact);
    let ids: Vec<String> = s.context_actions("lever").into_iter().map(|a| a.id).collect();
    assert_eq!(ids, vec!["interact"]);
    s.push(TacticalInput::Raw { event: RawInput::MouseButton { button: "Right".into(), down: true } });
    run(&mut s, &w, 1);
    assert!(s.bus.log.iter().any(|(_, e)| matches!(e, TacticalEvent::ContextMenu { target, .. } if target == "lever")));
    let _ = g.height(0.0, 0.0);
}

#[test]
fn focus_camera_on_named_actor_tracks_actor_without_changing_selection_and_replays() {
    let (g, cw) = world();
    let nav = Arc::new(bake(&cw, None));
    let w = World { ground: &g, collision: &cw, bounds: None };
    let dragon_pos = Vec3::new(8.0, 0.0, -4.0);
    let make_sim = |nav: Arc<NavMesh>| {
        let mut s = sim(TurnMode::Realtime, nav);
        s.npcs.push(super::pick::ActorProxy { id: "dragon".into(), feet: dragon_pos, radius: 1.4, height: 3.0 });
        s
    };

    let mut live = make_sim(Arc::clone(&nav));
    live.start_recording();
    run(&mut live, &w, 5);
    assert_eq!(live.selection, vec!["hero"]);
    assert_eq!(live.camera_focus, None);

    // Detach the camera with a manual pan.
    live.push(TacticalInput::Raw { event: RawInput::Key { code: "KeyD".into(), down: true } });
    run(&mut live, &w, 40);
    live.push(TacticalInput::Raw { event: RawInput::Key { code: "KeyD".into(), down: false } });
    run(&mut live, &w, 1);
    assert!(!live.camera.attached);
    let panned_target = live.camera.target;
    assert!(panned_target.distance(live.member("hero").unwrap().feet()) > 1.0);

    // Unknown actor_id is a safe no-op: no state change and no CameraFocused event.
    live.push(TacticalInput::Ui { request: UiRequest::FocusCamera { actor: "ghost".into() } });
    run(&mut live, &w, 1);
    assert!(!live.camera.attached);
    assert_eq!(live.camera_focus, None);
    assert_eq!(live.camera.target, panned_target);
    assert!(!live.bus.log.iter().any(|(_, e)| matches!(e, TacticalEvent::CameraFocused { .. })));

    // Named focus on a party member (`ally`) while `hero` remains selected.
    let focus_tick = live.tick;
    live.push(TacticalInput::Ui { request: UiRequest::FocusCamera { actor: "ally".into() } });
    run(&mut live, &w, 1);
    assert!(live.camera.attached);
    assert_eq!(live.camera_focus.as_deref(), Some("ally"));
    assert_eq!(live.ui_state().camera_focus.as_deref(), Some("ally"));
    assert_eq!(live.selection, vec!["hero"]);
    assert!(live.bus.log.iter().any(|(t, e)| *t == focus_tick && matches!(e, TacticalEvent::CameraFocused { actor } if actor == "ally")));
    run(&mut live, &w, 180);
    let ally_feet = live.member("ally").unwrap().feet();
    assert!(live.camera.target.distance(ally_feet) < 0.05, "camera target {:?} should converge to ally {:?}", live.camera.target, ally_feet);
    assert_eq!(live.selection, vec!["hero"]);

    // Multi-select hero + ally, then focus specifically on ally2 (not midpoint).
    live.push(TacticalInput::Ui { request: UiRequest::Select { actor: "ally".into(), add: true } });
    run(&mut live, &w, 1);
    assert_eq!(live.selection, vec!["hero", "ally"]);
    assert_eq!(live.camera_focus, None);
    live.push(TacticalInput::Ui { request: UiRequest::FocusCamera { actor: "ally2".into() } });
    run(&mut live, &w, 180);
    let ally2_feet = live.member("ally2").unwrap().feet();
    assert_eq!(live.selection, vec!["hero", "ally"]);
    assert_eq!(live.camera_focus.as_deref(), Some("ally2"));
    assert!(live.camera.target.distance(ally2_feet) < 0.05, "camera target {:?} should converge to ally2 {:?}", live.camera.target, ally2_feet);

    // Focus on a non-party NPC (`dragon`) without altering party selection.
    live.push(TacticalInput::Ui { request: UiRequest::FocusCamera { actor: "dragon".into() } });
    run(&mut live, &w, 180);
    assert_eq!(live.camera_focus.as_deref(), Some("dragon"));
    assert_eq!(live.selection, vec!["hero", "ally"]);
    assert!(live.camera.target.distance(dragon_pos) < 0.05, "camera target {:?} should converge to dragon {:?}", live.camera.target, dragon_pos);

    // Recenter clears named focus and returns to selection centroid (hero + ally).
    live.push(TacticalInput::Ui { request: UiRequest::Recenter });
    run(&mut live, &w, 180);
    assert_eq!(live.camera_focus, None);
    assert!(live.camera.attached);
    let centroid = (live.member("hero").unwrap().feet() + ally_feet) * 0.5;
    assert!(live.camera.target.distance(centroid) < 0.05, "camera target {:?} should recenter to centroid {:?}", live.camera.target, centroid);

    // Manual pan clears named focus when detaching.
    live.push(TacticalInput::Ui { request: UiRequest::FocusCamera { actor: "ally2".into() } });
    run(&mut live, &w, 2);
    assert_eq!(live.camera_focus.as_deref(), Some("ally2"));
    live.push(TacticalInput::Raw { event: RawInput::Key { code: "KeyD".into(), down: true } });
    run(&mut live, &w, 10);
    live.push(TacticalInput::Raw { event: RawInput::Key { code: "KeyD".into(), down: false } });
    run(&mut live, &w, 1);
    assert!(!live.camera.attached);
    assert_eq!(live.camera_focus, None);

    // Recording round-trip replays named FocusCamera events bit-for-bit.
    let mut rec = live.recording.take().unwrap();
    rec.tail_ticks = live.tick - rec.events.last().unwrap().0;
    let encoded = serde_json::to_string(&rec).unwrap();
    assert!(encoded.contains("focus_camera"));
    let decoded: TacticalRecording = serde_json::from_str(&encoded).unwrap();
    decoded.validate().unwrap();
    let mut re = make_sim(nav);
    while re.tick < live.tick {
        re.feed(&decoded);
        run(&mut re, &w, 1);
    }
    assert_eq!(live.camera.target, re.camera.target);
    assert_eq!(live.camera.eye, re.camera.eye);
    assert_eq!(live.camera_focus, re.camera_focus);
    let focused_events = |s: &TacticalSim| {
        s.bus.log.iter().filter(|(_, e)| matches!(e, TacticalEvent::CameraFocused { .. })).cloned().collect::<Vec<_>>()
    };
    assert_eq!(focused_events(&live), focused_events(&re));
}

#[test]
fn action_policy_seam_supports_override_and_rejects_invalid_or_collision_bypassing_verdicts() {
    use super::action_policy::*;

    struct TestPolicy {
        menu: Option<Vec<String>>,
        verdict: Option<TargetLegalityVerdict>,
    }
    impl TacticalActionPolicy for TestPolicy {
        fn compose_context_menu(&self, _req: &ContextMenuRequest) -> Option<Vec<String>> {
            self.menu.clone()
        }
        fn check_target_legality(&self, _probe: &TargetLegalityProbe) -> Option<TargetLegalityVerdict> {
            self.verdict.clone()
        }
    }

    let (g, cw) = world();
    let nav = Arc::new(bake(&cw, None));
    let w = World { ground: &g, collision: &cw, bounds: None };
    let mut s = sim(TurnMode::Realtime, nav);
    run(&mut s, &w, 5);

    // Default Rust context actions for `lever` (verb: `interact`).
    let rust_ids: Vec<_> = s.context_actions("lever").into_iter().map(|a| a.id).collect();
    assert_eq!(rust_ids, vec!["interact"]);

    // Valid policy override can return empty list or reordered valid actor actions.
    s.set_action_policy(Box::new(TestPolicy { menu: Some(vec![]), verdict: None }));
    assert!(s.context_actions("lever").is_empty());

    // Forged action ID must be rejected and fall back to Rust.
    s.set_action_policy(Box::new(TestPolicy { menu: Some(vec!["forged_nuke".into()]), verdict: None }));
    let fallback_ids: Vec<_> = s.context_actions("lever").into_iter().map(|a| a.id).collect();
    assert_eq!(fallback_ids, rust_ids);

    // Target legality: override can reject an otherwise valid jump point.
    s.set_action_policy(Box::new(TestPolicy {
        menu: None,
        verdict: Some(TargetLegalityVerdict { valid: false, reason: Some("policy rule".into()) }),
    }));
    s.push(TacticalInput::Ui { request: UiRequest::BeginTargeting { action: "jump".into() } });
    s.push(TacticalInput::Aim { point: Some([3.0, 0.0, -5.0]), target: None, ground: None });
    run(&mut s, &w, 2);
    let t = s.targeting.as_ref().expect("targeting jump");
    assert!(!t.valid);
    assert_eq!(t.reason.as_deref(), Some("policy rule"));

    // Clearing the policy restores Rust legality.
    s.clear_action_policy();
    s.push(TacticalInput::Aim { point: Some([3.0, 0.0, -5.0]), target: None, ground: None });
    run(&mut s, &w, 1);
    assert!(s.targeting.as_ref().unwrap().valid);

    // Collision bypass negative control: hero stands north of the 3 m wall (`z=5.0..5.6`) and
    // aims south (`z=3.5`, visible to the south camera, distance 3.5 m <= 5.0 m range, arc blocked).
    s.members[0].state.pos = Vec3::new(0.0, 0.0, 7.0);
    s.set_action_policy(Box::new(TestPolicy {
        menu: None,
        verdict: Some(TargetLegalityVerdict { valid: true, reason: None }),
    }));
    s.push(TacticalInput::Aim { point: Some([0.0, 0.0, 3.5]), target: None, ground: None });
    run(&mut s, &w, 2);
    assert!(matches!(s.last_pick, Some(PickHit::Ground { .. })), "{:?}", s.last_pick);
    let blocked = s.targeting.as_ref().expect("targeting jump across wall");
    assert!(!blocked.valid, "policy must not bypass Rust arc_clear collision");
    assert_eq!(blocked.reason.as_deref(), Some("blocked"));
}
