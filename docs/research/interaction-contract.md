# `agf-interaction/0.1`: tactical point-and-click party control (contract draft)

Status: approved by the coordinator (2026-11-25 17:02Z) with additions §10 folded in. Lanes implement from this file.

Owner request (2026-11-25): point-and-click party control: click a character, move by mouse, choose actions. Neutral names only in code, data, UI and branches (`tactical_click`, `tactical-interaction`).

The **mechanics** of modern party CRPGs are the model. The UI look, icons, fonts and layout are our own design; nothing is copied from any game.

## 0. Boundaries (unchanged engine rules)
- The backend owns rules, permissions, saves and visible facts. The engine owns presentation, local UI, camera, selection, path preview and locomotion playback.
- UI, camera, selection and hover respond locally and immediately. Backend facts change only through valid snapshots and atomic patches.
- Commands carry a `command_id`; a retry reuses it. An unknown result is never re-issued under a new ID.
- The TRPG free-text input stays available and is sent verbatim. The action bar complements it and never replaces it with menus or keyword rules.
- No rules system inside the render engine. Costs, ranges and availability are data from the backend; turn order and movement budget are hooks.
- Player input and test-injected input use one path.

## 1. Interaction mode as data
```json
"interaction": {
  "mode": "tactical_click",            // or "third_person" (existing controller), per world / per session
  "allow_switch": true,
  "party": ["hero"],                   // controllable actors; the engine supports N
  "turn_mode": "realtime"              // "realtime" | "turn_based" (backend-driven)
}
```

## 2. Camera: `tactical_orbit`
- **Target:** follows the selected character (smoothed). Free pan with keys and screen edges detaches it; the re-centre key re-attaches.
- **Rotate:** keys or middle-drag; yaw is free.
- **Zoom:** wheel, from close over-the-shoulder (about 3 m) to a high tactical view (about 40 m). Pitch is tied to zoom by a curve in data.
- **Camera collision:** spherecast from the target. Occluders between the camera and the selected character (roofs, canopies, walls) fade by dithered alpha or are cut away by a cylinder mask, per material class.
- Parameters are data:
  ```json
  {"zoom_m": [3, 40], "pitch_deg_at_zoom": [[3, 12], [40, 58]], "pan_speed_m_s": 18, "edge_pan_px": 12, "rotate_deg_s": 90, "smooth_s": 0.15, "occluder_fade": "dither"}
  ```

## 3. Selection and hover
- Picking is a CPU ray against the actors' collision proxies and the interactable bounds. A GPU id buffer is optional later. One pick path serves mouse and test injection.
- **Left click** on a party character selects it; **shift** adds to the selection; portrait-bar hotkeys 1..N select too. A selected character gets an outline and a ground ring.
- **Hover** highlights characters and interactables, changes the cursor (move / talk / attack / interact / not-allowed), and shows a tooltip after 0.3 s (name, plus backend-provided short facts).
- The portrait bar shows the party: portrait (rendered offscreen from the actor), name and backend-provided status bars.

## 4. Movement
- **Navmesh** built from the world's collision (terrain, static colliders, walkable slope and step from the controller settings). Baked at world load and cached by content hash. Dynamic obstacles come later.
- **Library: adopt, don't write.** Candidates for the ADR, each needing a licence check:
  - `landmass`: MIT/Apache; standalone; navmesh pathing and agent steering; the Bevy plugin is optional.
  - `polyanya`: MIT/Apache; any-angle navmesh pathfinding.
  - Recast through a binding crate (zlib) for navmesh generation from triangles.
  - Or `oxidized_navigation`, only if its generator can be used without Bevy.
  - Pick a generator and a pathfinder; record them in docs/07 and THIRD_PARTY.md.
- **Hover over ground** shows a path preview (decal ribbon) and a destination marker, plus the length in metres. In turn-based mode the movement budget from the backend splits the ribbon into reachable and unreachable colours. An unreachable target shows the not-allowed cursor.
- **Click:** the selected character walks or runs the smoothed path. Holding the button keeps following the cursor. Several selected characters move in formation, slots offset behind the leader.
- **Locomotion:** path following drives the Rapier character controller (slope and step limits). Animation uses the retargeted walk and run clips with start, stop and turn-in-place, chosen by speed and turn angle. Foot IK on terrain is reused.
- **Commands:** in a backend session, a move is a command, `{"type":"move","actor":"hero","path":[...],"command_id":...}`. The backend accepts it or clips it, and the engine plays what the snapshot or patch confirms. Local-only exploration (no backend) moves directly.
- **Later:** off-mesh links (jump, ladder, door).

## 5. Actions
- **Action data** (from the backend snapshot; the demo backend supplies sample data):
  ```json
  {"id": "swing", "name": "...", "icon": "pack:icon/sword_swing", "range_m": 2.0,
   "target": "single" | "self" | "ground_point" | "cone" | "circle",
   "area": {"radius_m": 3} | {"angle_deg": 60, "length_m": 6},
   "cost": {"label": "...", "available": true}, "anim": "attack_swing" | {"motion_event": "..."},
   "sound": "sfx:sword_swing", "effect_hook": "..."}
  ```
  The engine never computes availability or effects. It renders the action, its range ring and area template, and sends `{"type":"action","actor":..,"action":..,"target":..,"command_id":..}`.
- **Hotbar:** the selected character's actions. Choosing one enters targeting mode: a range ring on the ground, an area template following the cursor, valid and invalid targets tinted. Right-click or Esc cancels.
- **Context menu:** right-click a target lists the actions valid for it (examine, interact, attack, talk...), filtered by the backend's per-target list.
- **Turn-based switch:** the backend sets `turn_mode` and the active actor. The engine shows the turn banner, the movement budget and end-turn. All rules stay in the backend; the engine only exposes hooks.

## 6. Protocol and schema changes (`agf/0.1` wire stays; additive, versioned fields)
- In the snapshot: `party[]`, `actors[].actions[]` (the action data above), `actors[].interactable` (verbs), `turn` (mode, active actor, movement budget).
- New command types: `move`, `action`, `select` (local only, never sent).
- These go in docs/03-protocol.md with a version note and in the schema files. The free-text command is unchanged.

## 7. Demo content (castle approach, data only)
- The fighter is selectable and moves by click around the castle approach.
- Actions: walk, run, jump, attack swing, interact (gate), examine (dragon).
- The dragon and the villagers are hoverable, with tooltips.
- A local demo backend serves the action lists.

## 8. Tests and gates
- **Scripted input replay offscreen:** screen clicks become rays; assert selection state, path results, sent commands and visible decals. Same input path as the player.
- **Pick accuracy:** synthetic clicks on known actor screen positions at several zooms and yaws; at least 99 % correct, and misses are reported.
- **Path validity lint:** no path segment through colliders; slope and step within controller limits; the path ends at the clicked point or at the nearest reachable point.
- **Camera lint:** the selected character is visible (subject_visible ≥ 0.6) at every zoom when occluder fade is on.
- **Player-view capture** for review: a contact sheet of selection, path preview, walking, hotbar, targeting and occluder fade.
- **Windowed play** stays the owner's own test at the PC.

## 9. Lanes (after review)
| Piece | Lane |
|---|---|
| Navmesh adoption, path following, controller and locomotion integration, pick/path/camera lints | Claude: NAV (core) |
| Tactical camera with occluder fade | Claude: NAV |
| Renderer pieces: selection outline pass, ground ring, path / range / area indicators (ribbon or mesh draped on the navmesh, soft-edged shader) | Claude: NAV |
| UI on top (egui): hotbar, portraits, tooltips, cursors, context menu, controls card; our own visual design | agy: TACTICAL-UI (`ag/tactical-ui`) |
| Protocol fields, demo backend action data | Claude: NAV, with docs/03 |
| Hero motion quality (walk, run, start, stop, turn, attack) | Main session (motion), coordinator review |

## 10. Additions (coordinator review, folded in)
1. **Approach-then-act.** Clicking a target, or choosing an action on a target that is out of range, paths the character to the nearest point within range and line of sight, then acts. This is one cancellable intent.
2. **Responsiveness.** In real-time exploration the character starts moving on the click (local prediction) and reconciles if the backend clips the move. Only turn-based mode waits for acceptance. **Input-latency test:** frames from click to first movement (target: next frame).
3. **Run and walk.** Run by default beyond a short distance (data, e.g. 6 m). A toggle switches to walk, and the cursor or marker shows which is active. **Jump** is a ground-point action with an arc preview.
4. **Picking rules.**
   - Faded or cut-away geometry is not pickable.
   - The ground pick returns the first *walkable* surface along the ray, so wall-walks and upper floors work.
   - Hover path queries are throttled to cursor movement and run off the frame thread.
5. **Discoverable controls.**
   - Bindings are data.
   - An on-screen controls card shows at start and on a key.
   - A hold-to-highlight key outlines every interactable in view.
6. **Text.**
   - All UI strings are localisable, with Chinese a first-class language; font coverage is checked by a test.
   - Text is readable at 1440p with DPI scaling.
7. **Renderer pieces are Claude work** (NAV lane): selection outline pass, ground ring, and path, range and area indicators. Prefer a ribbon or mesh draped on the navmesh with a soft-edged shader over a general decal system, unless decals already exist. The agy UI lane builds on top.
8. **Navigation meets the architecture kit.**
   - The castle kit (BLENDER-ARCH) emits walkable surfaces, collision proxies and nav hints: stairs, and doors or gates as links or toggles.
   - Its structure lint includes "reachable by navmesh from the road".
   - The navmesh is tiled and cached by content hash.
   - The library ADR also checks for a pure-Rust Recast port usable without Bevy, which avoids a C++ toolchain on Windows. Licences are checked as always.
9. **Sound hooks from the start:** UI clicks, footsteps by surface from locomotion events, action sounds. A-1 (audio lane) provides the sounds; the hooks are named events.
10. **Neutral naming** everywhere.

## 11. Interfaces (NAV lane, published for the UI lane and the castle kit)

All in `agf-core` (pure CPU), module `agf_core::tactical`. The UI reads and writes only through these; it never reaches into the simulation's fields.

**State the UI reads** — `TacticalSim::ui_state() -> TacticalUiState`, every frame:
- `party[]`: `{id, name, selected, moving, status[(label, 0..1)], hotkey}` (portrait bar; names may be string-table keys `str:...`).
- `selected[]` (leader first), `hover: Option<HoverInfo>` (`target`, `kind` = party|actor|object|ground|blocked|none, `name`, `facts[]`, `verbs[]`, `point`, `tooltip` = hovered ≥ `tooltip_delay_s`), `cursor: CursorKind` (default, select, move_run, move_walk, talk, attack, interact, examine, not_allowed, target, target_invalid).
- `targeting: Option<Targeting>` (`actor`, `action`, `valid`, `target`, `point`, `reason`), `walk` (walk toggle), `highlight_all`, `turn_mode`, `active_actor`, `movement_budget_m`, `round`, `preview_length_m`.

**Action lists** — `TacticalSim::actions_of(actor) -> Vec<ActionDef>` (hotbar), `TacticalSim::context_actions(target) -> Vec<ActionDef>` (right-click menu, filtered by the target's verbs). `ActionDef` = §5 data (`id, name, icon, range_m, target, area, cost{label, available, reason}, anim, sound, effect_hook, verbs`).

**Requests the UI sends** — push `TacticalInput::Ui { request }` (recorded and replayed like raw input):
`Select{actor, add}`, `BeginTargeting{action}` (targeting mode; self-target actions run at once; `effect_hook: "gait:walk|run"` sets the gait locally), `CancelTargeting` (also cancels a pending approach), `ChooseAction{action, target?, point?}` (context menu), `ToggleWalk`, `Highlight{on}`, `EndTurn`, `Recenter`. Raw window input goes in as `TacticalInput::Raw{event}`, cursor as `Cursor{x, y}`, size as `Viewport{width, height}`; bindings are data (`examples/play/castle-tactical.input.json`).

**Event bus** — `sim.bus.drain() -> Vec<(tick, TacticalEvent)>`: `ui_click`, `hover_changed`, `selection_changed`, `move_ordered`, `move_started{latency_ticks}`, `move_finished`, `footstep{surface}`, `targeting_started|cancelled`, `approach_started`, `action_sent`, `action_played{anim, sound, effect_hook}`, `command_result`, `context_menu{actor, target, actions, screen}`, `reconciled{error_m}`, `intent_cancelled`, `walk_toggled`, `turn_changed`. `TacticalEvent::sound()` names the sound for the audio lane: `ui:click`, `footstep:<surface>`, or the action's `sfx:*`.

**Renderer hooks** — `TacticalSim::overlays(drape) -> Vec<OverlayMesh>` and `outline_targets()`; the client turns them into `agf_render::TacticalOverlay` (soft-edged ribbons, rings, area templates, jump arc; outline groups selected / hovered / highlight-all). Portraits: not provided yet (the UI lane renders offscreen through the existing capture path or asks for a hook in its status file).

**Castle kit (BLENDER-ARCH)** — the kit publishes `rge-arch-nav/0.1` (`agf_assets::arch_nav`): walkable surfaces (`walk`, `deck`, `yard`, `road`) and links (`stair`, `door`, `gate` with `toggle`, `join`). NAV consumes it through `agf_core::tactical::nav::hints::ArchNav` (no crate dependency, the JSON is the interface): `stair`/`door`/`gate` become pathfinder links (toggles start open, `NavMesh::set_link_open`), `join` is left to the baked mesh, and `reachable_from_road` runs the kit's lint on the real navmesh (`navmesh_reachable_from_road`, reported by `agf tactical lint`). Walkable geometry itself comes from collision: the kit's collision proxies must be what the body walks on (floors as upward faces, wall-walk decks at walk height); slope and step limits are the controller's (`slope_limit_deg`, `step_height_m`).

**Locomotion controller hook (HUMANOID)** — each party member exposes `Member::cue: LocomotionCue` every tick: `desired_velocity` (world x, 0, z m/s the path follower asks for), `curvature` (signed 1/m over the next ~1.5 m of path), `stop_distance_m` (path left; 0 on arrival, ∞ idle), `gait_speed_m_s`, measured `speed_m_s`, `turn_rate`, `run`, `starting`, `stopping`, `turn_in_place_deg`. Today the client feeds `speed_m_s` and the yaw rate to `ActorMotion::set_locomotion`; the HUMANOID controller replaces that one call (`agf_client::tactical::TacticalSession::present`) and reads the whole cue. The body itself stays the Rapier controller's.
