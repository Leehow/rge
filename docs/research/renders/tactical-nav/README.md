# Tactical-Nav Evidence (`claude/tactical-nav`)

- **Host / Backend / GPU:** `leehowpc` (Windows 11, native), `dx12` (DXC 10.0.26100.0), NVIDIA GeForce RTX 5080 (driver 621.40)
- **Code commit:** `84fe7e92` (`dirty=false`, `evidence=true`; merged `origin/claude/realism-2` `fe7813ef` at `7a8e5332`)
- **Before commit (comparison baseline on same host/backend):** `7a8e5332` (`dirty=false`, `evidence=true`)

## Jobs

| Job ID | Commit | Command | Exit | Evidence |
|---|---|---|---|---|
| `20261126-055116-11509-tactical-nav-e29ced` | `7a8e5332` | `cargo test --locked --release` (`agf-core` tactical 26/26, `agf-assets` castle_dragon 1/1, `agf-client` tactical 1/1, `agf-render` lib 55/55) + `agf tactical lint` | 0 | `true` |
| `20261126-083835-22315-tactical-nav-e29ced` | `7a8e5332` | `agf tactical replay examples/play/castle-tactical.tactical.json --replay examples/play/castle-tactical.replay.json --size 1920x1080` (BEFORE) | 0 | `true` |
| `20261126-090416-41773-tactical-nav-e29ced` | `84fe7e92` | `cargo test --locked --release` (`agf-core` tactical 26/26, `agf-client` tactical 2/2) + `agf tactical lint` | 0 | `true` |
| `20261126-092829-12936-tactical-nav-e29ced` | `84fe7e92` | `agf tactical replay examples/play/castle-tactical.tactical.json --replay examples/play/castle-tactical.replay.json --size 1920x1080` (AFTER) | 0 | `true` |

## Metrics (`84fe7e92`, `leehowpc` DX12)

- **Navmesh:** 64 tiles (64 non-empty, 0 rejected, 0 height-mesh fallbacks), 3,351 polygons, 9,032,804 input triangles; cold bake 1,603.2 ms (`7a8e5332`), cached load 2,359–3,353 ms (`84fe7e92`).
- **Collision:** Rapier `0.36.1`, 1,618 colliders (597 mesh, 1 terrain, 700 trunk, 320 water), 8,214,716 triangles, `plain_meshes_without_internal_edge_fix = 0`.
- **Path lint (`path_lint.pass = true`):** 83/83 valid (`invalid = 0`, 117 unreachable random pairs), `max_slope_deg = 44.82°`, `max_step_m = 0.248 m`, query p50 `748 µs` / p99 `6,641 µs`.
- **Pick accuracy (`pick_accuracy.pass = true`):** `1011/1011` (`100%`; `137/137` actor, `874/874` ground, 0 misses).
- **Camera lint (`camera_lint.pass = true`):** `264/264` views, `min_subject_visible = 1.0`, `below_0_6 = 0`.
- **Input latency (`input_latency.pass = true`):** 4/4 ground-click trials, worst latency `0` ticks (`1` frame @ 60 Hz); replay `latency_ticks = [0, 0, 0, 0]`, `commands_resent = 0`.
- **Reachability from spawn `(48.0, 15.23, -56.0)`:** `39/200` (`19.5%`) over the 160 m × 160 m region (now includes P-9 compound castle walls/cliffs).
- **Road-to-gate reachability (`navmesh_reachable_from_road`):** `not_run` — `examples/play/castle-tactical.tactical.json` does not yet configure an `rge-arch-nav/0.1` document from ARCH v3; spawn reachability is not substituted for road-to-gate reachability.

## Before / After Fix Summary

Inspecting the `7a8e5332` replay contact sheet exposed an engine bug after merging P-14 forest streaming (`fe7813ef`): once the party moved > 2 m, `world.update_lod` rebuilt `scene.shapes[scatter_start..]` after `TacticalSession::present` applied occluder fades, resetting scatter/forest tree alpha to `1.0` and leaving foreground leaves opaque over captures 04–15.

In `84fe7e92`:
- `TacticalSession::present` restores prior fade overrides, runs `world.update_lod(camera.eye)` first, refreshes/remaps live tail occluders (`tail_occluders` / `tail_fades` for `shapes[scatter_start..]`) via `agf_core::tactical::camera::step_fades`, and then applies fades.
- `sim.occluders` remains 1:1 aligned with load-time `CollisionWorld` owner indices so picking and `camera_lint` never drift across LOD/forest streaming.

## Files in This Directory

- `comparison-occluder-fade-before-after.jpg`: same-camera BEFORE (`7a8e5332`) vs AFTER (`84fe7e92`) side-by-side comparison on `leehowpc` DX12 across captures `04-running-formation`, `07-target-jump-arc`, `13-tactical-zoom`, and `14-occluder-fade`.
- `contact_sheet.jpg` & `contact_sheet.json`: 16-capture replay contact sheet (3×6) and tile legend.
- `paths.json`: per-capture world-space path polylines (4 preview paths, 6 active move orders) exported directly from `TacticalSim`.
- Review JPEGs (`<= 2000 px`, q=88, stamped): `00-hover-companion.jpg`, `03-path-preview-run.jpg`, `04-running-formation.jpg`, `07-target-jump-arc.jpg`, `13-tactical-zoom.jpg`, `14-occluder-fade.jpg`, `15-highlight-all.jpg`.
