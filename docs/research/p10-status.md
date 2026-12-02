# P-10 status (handover, 2026-11-25)

Branch `claude/realism-2-p10`. Design: ADR-026 (docs/07) and docs/08 §8.3i. The P-10 handoff section in `docs/research/world-requirements-2026-11-24.md` is older than this file; where they differ, this file is the current one.

## Module map

| File | Key types / entry points |
|---|---|
| `agf-assets/src/skinned_glb.rs` | `normalize_skinned_glb` (wraps the scene roots in a new root node; keeps skins, inverse binds and clips; texture cap), `merge_clips`, `skin_report`, `cap_image`; `mesh_gen::normalize_glb` dispatches rigged files here |
| `agf-assets/src/model.rs` | `LoadOptions.max_texture_px`, `image_capped` (ceiling 8192, downsample on load) |
| `agf-assets/src/model_library.rs` | manifest fields `max_texture_px`, `sockets`, `grip`, `anchors` |
| `agf-assets/src/lod.rs` | skinned LOD (dominant-joint bucket key, rig kept on every level) |
| `agf-assets/src/actor_rig.rs` | `load(glb, Some(&MotionDesc), &read) -> RiggedActor{mesh, soft, motion, sockets}`, `attachments(..)` |
| `agf-core/src/animation.rs` | `Pose`, `Trs`, `PoseDriver`, `SoftBody`, `Rig::{pose, world, palette, palette_of, palette_len}` |
| `agf-core/src/skeleton.rs` | `agf-skeleton-map/0.1`, `auto_map` (topology plus rest positions only), `Resolved` |
| `agf-core/src/flight.rs` | `FlightParams` (all data), `FlightDriver` (`with_states`, `with_perch_idles`, `with_overrides`, `with_bank`, `set_ground`, `wing_phase`, `time_at_phase`, `idle_at`, `downwash`), `state_params`, `blend_params`, `FlightState`, `StateKey`, `PerchIdle`/`IdleKind`, `flap_hz_for_span` |
| `agf-core/src/path_follow.rs` | `MotionPath`, `PathFollower` (arc length, coordinated-turn bank, transform) |
| `agf-core/src/clip_mix.rs` | `ClipMix` (crossfades, in-place root motion), `root_motion`, `foot_slide` |
| `agf-core/src/locomotion.rs` | `Locomotion::{set_locomotion, set_action, drain_events, speeds}`, `align_phase`, `touchdown_phase` |
| `agf-core/src/look_at.rs` | `LookAt` (limits, smoothing at a fixed tick, wraps another driver) |
| `agf-core/src/attach.rs` | `SocketDesc`, `Frame`, `SocketSet`/`GripSet`, `Anchor`, `resolve`, `update`, `Attachment` |
| `agf-core/src/actor_motion.rs` | `MotionDesc` (the `actors[].motion` data), `ActorMotion::{new, transform, set_locomotion, set_action, set_look_target, set_perch_surface, variant_at, events, wind_emission}`, `MotionEvent`, `EventKind`, `WindEmission` |
| `agf-core/src/soft.rs` | C-0: `Soft::attach(mesh, map, SoftDesc)`, `set_actor_transform`, `set_wind`, `displacements`; `WindSample` trait |
| `agf-core/src/anim_lint.rs` | `lint_flight(rig, motion, actor, t0, t1, dt, limits) -> LintReport` |
| `agf-core/src/synthetic_rig.rs` | `winged()`, `from_joints()` (tests and examples) |
| `agf-render/src/motion.rs`, `motion.wgsl` | skinned motion vectors; `Renderer::{motion_vectors, capture_motion, motion_view}`; fed into `temporal.wgsl` |
| `agf-client/examples/anim_studio.rs` | evidence tool: `automap`, `flap`, `walk`, `sockets`, `motion`, `states`, `loco`, `cost`, `softcheck` |
| data | `assets/rigs/*.skeleton.json` (reviewed), `fighter_hero_rig.sockets.json` (+ spec), `tripo_props.grips.json`, `assets/motion/wyvern_flight.json`, `wyvern_routine.json` |
| schemas | `agf-skeleton-map-v0.1`, `agf-sockets-v0.1` (grips too), `agf-actor-motion-v0.1` |

## What works (with evidence in `docs/research/renders/p10-anim/`)

- Skinned import: skins, inverse binds and clips survive normalisation (wyvern 56 joints, fighter 65; weight-sum error < 2e-7). Clips merge across files. Textures are capped. Skinned LOD works.
- Auto-mapper: wyvern maps as winged, Mixamo fighter as humanoid, purely structural. It fails on the 24-bone avian perch rig (see the bugs below).
- Fighter:
  - idle → walk → run blended by speed, with clip root motion moved to the actor;
  - one-shot actions (jump, slash) through `set_action`;
  - look-at;
  - sword, shield and helmet in hand/head sockets, or sword on the belt and shield on the back;
  - footfall events.
- Wyvern:
  - procedural flap, glide, bank and dive;
  - state machine perch → takeoff → flap → glide → dive → land → perch, looping in world time with no drift (41-loop test);
  - perch foot IK on a roof, contact error 0 in the studio;
  - perch idles, and a roar before take-off;
  - bone-tagged audio events, downwash pulses and wind bursts, `wind_emission`.
- Skinned motion vectors: GPU test passes; debug views exist.
- Skinning cost at 2560×1440 is within frame noise; CPU pose+palette takes 0.006 ms (wyvern), 0.027 ms with C-0 (fighter).
- `tools/verify_local.sh --no-scene-gate` at 6239de8: everything passes except `ui_perf`. That check measures steady UI CPU frame time, 11.6 ms against a 10 ms limit; it is known to depend on machine load, and P-10 does not touch the UI. Report: `docs/verification/2026-11-25T0835Z-6239de8.md`.

## Half-done

### Perch blow-up (P-4 bug report)

- **Result so far.** Not reproduced on our side. The new ignored test `skinned_glb::tests::tripo_wyvern_states_keep_joints_near_the_mesh` runs the raw `wyvern_rig_4k.glb` through the whole routine, and every joint stays within 1.5× the mesh size of its centre at every 0.25 s.
- **Hypothesis 1: the probe measures the wrong thing.**
  - P-4's `castle_probe` applies every palette matrix to one fixed point `(0, 0.4, 0)`.
  - A palette matrix only maps the vertices bound to its own joint. For a joint rotated by a large angle (folded wings in perch), its translation part, and the image of an unrelated point, can be about 2 mesh units away even when the skinned mesh is fine.
  - So "translations of 2.0 mesh units" is expected and is not a blow-up. The correct probe is joint world positions (`rig.world(&rig.pose(None, t))[j]`) or skinned vertices.
- **Hypothesis 2: why the dragon really vanished in their captures.** Before this round:
  - (a) foot IK pulled toward rig-space ground 0 whenever the IK weight was above 0, even with no surface set;
  - (b) `Land` capped its flare at 3 s, so a long approach switched to the perch posture (body pitched up, legs down, tail draped) while still in the air. This also explains the owner's "hanging vertical" flight frame.
- **Fixed now** (both changes are in this commit):
  - IK runs only when `set_ground` / `set_perch_surface` gives a surface;
  - the body shift is clamped to ±0.5 leg;
  - takeoff and land use their real state length.
- **Next:** P-4 should rerun its capture on this commit with the probe corrected, and check `set_perch_surface(m, roof_y)`. `m` must be the full actor world matrix including scale and pivot, and `roof_y` the world height of the roof surface under the feet.
- Not done: the requested all-states, all-joints bounds test at scale 16 on the synthetic rig. The scale test covers perch IK at 1× and 6×, and the real-rig test above covers the rest.

### Flight-posture rework

In this commit:
- Legs fold along the belly (`leg_tuck`): the thigh goes back and down, shin and feet trail.
- The tail is straightened to trail behind (`tail_trail`). The bind tail hangs down, and that was the "tail hangs below" in the owner's frame.
- Asymmetric stroke: the full downstroke goes below horizontal, while the upstroke reaches only `upstroke_height` × amplitude, so the raised V is brief.
- The stroke plane tilts with the stroke (`stroke_tilt_deg`).
- Body pitch clamp, plus a small angle of attack in flap and glide.
- Dive keeps the body along the path and the neck extended.
- Per-phase JSON overrides (`MotionDesc.phase_params`) and channel phase offsets (`heave_phase`, `pitch_phase`). This is the "parameter set per phase" structure from the multiplexing note.
- `flap_hz_for_span`.
- The lint (`anim_lint.rs`) checks body vs velocity, coordinated bank, legs below the belly line, flap frequency for the span, and pose pops.

Measured on the synthetic winged rig over a banked circuit, at 1× and 16× scale:
- body vs velocity ≤ 9°;
- legs at 0.43 of a leg length below the pelvis, under the 0.5 limit;
- the bank check still fails. It is within a few degrees on smooth parts, but up to about 15° off at curvature changes of the C1 Catmull-Rom path, and one spike in the earlier run was a metric bug that has since been fixed. The unit test asserts only body angle and legs.

Not done:
- no strips of the reworked flight yet. The `states` and `flap` strips in the renders folder predate the rework (legs and tail are the old bind posture);
- energy-based speed;
- C2 path resampler;
- bank rate limiting;
- automatic phase choice from path state (blend space);
- `agf anim preview` / `agf anim lint` CLI subcommands (the lint is only a library function so far; `anim_studio` is the preview tool);
- second winged rig.

### C-0 secondary motion (`soft.rs`)

- Auto regions: fighter hem 1740 vertices and hair 892 (15 verlet chains, leg capsules); wyvern membranes 40,331 vertices (7 flutter cells).
- The extra palette entries mean motion vectors cover secondary motion too.
- Tests cover lag while moving, settling after a stop, determinism, weight normalisation and bounded stretch.
- Evidence: the `loco` strips show the hem and hair. There is no dedicated run-and-stop strip yet.
- Wind: implement `WindSample` over the wind worker's field (ambient plus emitters) and call `soft.set_wind`. Nothing wires the total wind yet.
- Not done:
  - `agf-soft/0.1` file loading in `actor_rig`: `MotionDesc.soft` takes the struct inline. Region overrides exist (`y_range`, `chains`, stiffness and so on) but have not been tuned on the fighter;
  - tail-fin lag region;
  - jaw helper bone.
- Membrane flutter has a constant amplitude; it does not scale with airspeed yet.

## Known bugs and gaps

- `auto_map` fails on the 24-bone perched wyvern rig (`no head chain`): an avian rig without finger chains makes the chest look like a "hand". The perch mesh can still be used as a static `variants` mesh.
- Folding the flight rig into the perch pose deforms the membrane near the elbow. Compare `wyvern_perch_compare.jpg`; the variant swap via `MotionDesc.variants` / `variant_at` is in place.
- Walk foot slide while planted: left 0.28 m/s, right 0.42 m/s with the run clip in the controller test; earlier 0.10 / 0.35 in the clip test. There is no foot-lock IK. The run clip speed after normalisation to 1.8 m height is 4.3 m/s.
- Attachments follow the CPU pose and write no motion vectors; moving rigid shapes have none either.
- The turn clip is not wired (no turn-in-place).
- 8K textures have no mip streaming (the runtime caps them at 4096).

## Test commands

```
export CARGO_TARGET_DIR=../rge-support/build/p10-target CARGO_BUILD_JOBS=4
cargo test -p agf-core -p agf-assets                     # CPU (fast)
cargo test -p agf-assets --release --lib -- --ignored tripo_   # real Tripo GLBs (records dir)
logs/gpu-lock.sh cargo test -p agf-render --features gpu-tests --test skinned_motion_gpu
logs/gpu-lock.sh tools/verify_local.sh --no-scene-gate
# evidence (release example; see the usage header in anim_studio.rs)
logs/gpu-lock.sh target/release/examples/anim_studio states <wyvern_rig_4k.glb> 3.0 assets/rigs/wyvern_rig.skeleton.json assets/motion/wyvern_flight.json assets/motion/wyvern_routine.json <out> [wyvern_perch_4k.glb]
```

## Next steps I would take

1. Rerun P-4's castle capture on this commit with a joint-position probe, to confirm the vanish is gone. If it is not, log `set_perch_surface` inputs per frame.
2. Render side and 3/4 strips of flap, glide and dive with the reworked posture, and the lint report on the castle routine. Then tune `wyvern_flight.json`: flap_hz from `flap_hz_for_span(16)` ≈ 0.65, amplitudes, leg_tuck.
3. Kinematic layer:
   - choose and blend phases from path state (climb angle, speed, curvature, distance to landing) instead of explicit `states`;
   - energy-based speed and bank rate limit in `PathFollower`;
   - C2 resampler for routine data.
4. Wrap `lint_flight` and `anim_studio states/flap` as `agf anim lint|preview` in agf-cli.
5. Second winged rig: the procedural bird from `synthetic_rig::winged`, or the P-9 boid bird, through the same data with only `flap_hz`/span changed.
6. C-0:
   - wire total wind;
   - airspeed-scaled flutter;
   - load `agf-soft/0.1` files;
   - run-and-stop strip;
   - optional jaw helper bone.
