# INTEG-C1 · 8-Camera Pixel Change List & Bisection Attribution

- **Comparison Base (`before`)**: `25e5087a` (`origin/claude/realism-2` post-INTEG-0044 head, `25e5087ac56f9ff81b98ac4d4abaa2443aabae74`)
- **C1 Merge-Base (`4f71c728`)**: `4f71c728d8e9f3d8ae35c61efce08e45d0bf2687` (`0 / 921,600 px` vs `15486f47` on all 8 cameras; `0 px` vs `25e5087a` on all 4 `rivervale` cameras)
- **C1 Candidate (`after`)**: `835994c4` (`claude/realism-2-castle-stack`, `835994c40f6e277d878788beba668b83c9c67093`)
- **Host / Backend / Assets**: `leehowpc (Windows 11, native)` / `dx12` / pack-free reduced asset set (`1280x720` lossless PNG decoded RGB comparison; side-by-side JPEGs are `1920x422`, q=88)

## Summary Table (`25e5087a` vs `835994c4`, 921,600 px/frame)

| Section / Camera | Changed px | % | Max diff | Mean diff | Engine-only (`6a30986f`, `eeede035`) | `light_rig.approach` (`78b36884` / `b6686165`) | Remaining (`rivervale.world.json` + plans `3ae70e8f..d2b5b8fb`) | Attributed Commits | Side-by-Side |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- | --- |
| **castle-dragon / castle_road** | 916,795 | 99.48% | 197 | 41.3815 | 2,015 px | 775,600 px | 758,583 px | `78b36884`, `b6686165`, `3ae70e8f`, `8ae8b699`, `b6bf2e43..94e74dff`, `6a30986f`, `eeede035` | [diff-castle-dragon-castle_road.jpg](diff-castle-dragon-castle_road.jpg) |
| **castle-dragon / dragon_orbit** | 881,309 | 95.63% | 196 | 34.7153 | 2,530 px | 588,475 px | 809,577 px | `78b36884`, `b6686165`, `3ae70e8f`, `8ae8b699`, `b6bf2e43..94e74dff`, `6a30986f`, `eeede035` | [diff-castle-dragon-dragon_orbit.jpg](diff-castle-dragon-dragon_orbit.jpg) |
| **castle-dragon / dragon_chase** | 878,410 | 95.31% | 238 | 28.8776 | 13,906 px | 452,525 px | 810,630 px | `78b36884`, `b6686165`, `3ae70e8f`, `8ae8b699`, `b6bf2e43..94e74dff`, `6a30986f`, `eeede035` | [diff-castle-dragon-dragon_chase.jpg](diff-castle-dragon-dragon_chase.jpg) |
| **castle-dragon / road_lookup** | 908,772 | 98.61% | 197 | 37.3487 | 1,616 px | 783,875 px | 675,165 px | `78b36884`, `b6686165`, `3ae70e8f`, `8ae8b699`, `b6bf2e43..94e74dff`, `6a30986f`, `eeede035` | [diff-castle-dragon-road_lookup.jpg](diff-castle-dragon-road_lookup.jpg) |
| **rivervale / concept_castle** | 840,287 | 91.18% | 183 | 10.4171 | 2,452 px | 709,033 px | 296,535 px | `78b36884`, `b6686165`, `3ae70e8f`, `8ae8b699`, `90ce218e`, `b6bf2e43..94e74dff`, `6a30986f`, `eeede035` | [diff-rivervale-concept_castle.jpg](diff-rivervale-concept_castle.jpg) |
| **rivervale / road_approach** | 740,151 | 80.31% | 201 | 14.6769 | 7,211 px | 662,746 px | 252,427 px | `78b36884`, `b6686165`, `3ae70e8f`, `8ae8b699`, `b6bf2e43..94e74dff`, `6a30986f` | [diff-rivervale-road_approach.jpg](diff-rivervale-road_approach.jpg) |
| **rivervale / aerial_three_quarter** | 737,875 | 80.06% | 140 | 8.8128 | 8,248 px | 579,260 px | 494,139 px | `78b36884`, `b6686165`, `3ae70e8f`, `8ae8b699`, `b6bf2e43..94e74dff`, `6a30986f` | [diff-rivervale-aerial_three_quarter.jpg](diff-rivervale-aerial_three_quarter.jpg) |
| **rivervale / dragon_orbit** | 744,641 | 80.80% | 182 | 10.7965 | 8,120 px | 463,401 px | 576,158 px | `78b36884`, `b6686165`, `3ae70e8f`, `8ae8b699`, `b6bf2e43..94e74dff`, `6a30986f`, `eeede035` | [diff-rivervale-dragon_orbit.jpg](diff-rivervale-dragon_orbit.jpg) |

## Why `rivervale` and `castle-dragon` Change in C1

1. **Zero shader / render / core changes in C1**: `git diff 4f71c728..835994c4 -- crates/agf-render/ crates/agf-core/` is empty. None of the pixels come from lighting shaders, post-processing, tone mapping, fog, or atmosphere code changes.
2. **Engine-only geometry placement & road-ribbon fixes (`6a30986f`, `eeede035`)** — isolated on unchanged `4f71c728` world data (`20261126-181710-42541-integ-c1-bisect-6b439c`):
   - `crates/agf-client/src/compound_build.rs:413-414` (`6a30986f`): `place_compound` `whole_model` (`rivervale-far-castle`) changed vertical seating from `plan.terraces.last().level_m - 2.0` to `footprint_ground(..., 0.15) - 0.5`. Because `rivervale-far-castle` stands on a steep hilltop, sampling the lowest point under its outer footprint sinks it into the hill, leaving only its roof peak visible (`rivervale/aerial_three_quarter`, `rivervale/road_approach`).
   - `crates/agf-client/src/world_builder.rs:1734-1739` (`6a30986f`): `desc.windmills` changed vertical seating from `y - 0.5` to `footprint_ground(&m, ..., 0.5) - 0.3`, shifting `castle-windmill` vertically on its slope (`rivervale/dragon_orbit`, `rivervale/concept_castle`, `rivervale/aerial_three_quarter`, `castle-dragon/dragon_chase`).
   - `crates/agf-client/src/compound_build.rs:215-244` (`6a30986f`, `eeede035`): `road_ribbon` fixed inverted triangle winding (`[b, b+2, b+1]` -> `[b, b+1, b+2]`), set `metallic = 0.0` (dielectric), raised surface offset `+0.04 -> +0.06` m, and used central-difference tangents at corners. This fixes the near-black road ribbon inside the courtyard and approach (`castle-dragon/dragon_chase`, `castle_road`, `road_lookup`, `dragon_orbit`, `rivervale/concept_castle`).
   - `crates/agf-client/src/world_builder.rs:1640-1646` (`6a30986f`): `desc.props` changed vertical seating to `footprint_ground(&m, ..., 1.0) - p.sink_m`.
3. **Why `rivervale` (and `castle-dragon`) changed globally in C1**:
   - `examples/worlds/rivervale.world.json` already contains `rivervale-castle` and `rivervale-far-castle`, and `examples/worlds/castle-dragon.world.json` starts with `"extends": "rivervale.world.json"`.
   - C1's P-9b ancestor (`3ae70e8f..d2b5b8fb`, merged before `blender-arch`) edited `rivervale.world.json` and `examples/compounds/rivervale-{,far-}castle.plan.json` directly:
     - **`sky.light_rig.approach` (`78b36884` following `b6686165`)**: updated `[[44.0, 28.0], [38.5, 3.9]]` -> `[[58.5, 56.0], [45.0, -15.0]]` to follow the moved `hero_castle` camera. Both `rivervale` and `castle-dragon` inherit this, shifting `sun_azimuth_deg` by `2.1°` (`147.9° -> 145.8°`) and `sky.hdri` `world_yaw_deg` (`-177.9° -> -180.0°`), which alone changes **49.1%–85.1% of pixels** across sky, clouds, shadows, and auto-exposure (`20261126-185449-66919-integ-c1-bisect-6b439c`).
     - **Season & vegetation (`3ae70e8f`, `8ae8b699`, `90ce218e`)**: `trees.season = "summer"`, `season_variants` (`autumn-maple`/`autumn-amber` -> `summer-oak`), `scatter` (`summer-oak`, `crag-ledge-shrubs`), `clearings`, and `hero_castle.corridor` turn all valley/foreground foliage from autumn orange/red to summer green and clear foreground trees across all 8 cameras.
     - **Castle compound replan & props (`3ae70e8f`, `8ae8b699`, `b6bf2e43..94e74dff`, `b6686165`, `d620f323`, `d2b5b8fb`)**: `rivervale-castle.plan.json` and `rivervale-far-castle.plan.json` moved onto the saddle crag (`cliff_dressing.slope`, `palisade_segment`/`gate_post`, `families`, `castle-windmill` moved `[55.54, 26.56] -> [69.5, 19.8]`, `keep-rooks` flock moved `[30, -18] -> [61, -4]`). Because `castle-dragon` cameras were not re-aimed for the new castle layout, `castle_road`/`road_lookup` crop the top of the keep and `dragon_chase` frames the courtyard wall without the perched dragon.
   - `blender-arch` itself (`e458e76b..fbf2a1d2`) kept its v3–v6 castle worlds in `examples/worlds/rivervale-arch-*.world.json`; `fbf2a1d2` (`castle v6 crag`) contributes `0 px` to `rivervale` and `castle-dragon`.

## Visual Inspection (All 8 Side-by-Side Sheets)

- `diff-castle-dragon-castle_road.jpg`: Before (`25e5087a`) shows the old castle framed by autumn trees; after (`835994c4`) shows the replanned saddle castle with cliff-rock arch, summer green trees, keep-rooks flock, and shifted clouds/sun, with the keep top cropped at the upper edge and no terrain cross-section at the bottom.
- `diff-castle-dragon-dragon_orbit.jpg`: Before shows the old keep and autumn valley; after shows the replanned castle filling the center-right, summer green canopy, shifted hilltop far-castle, and shifted sky, with no terrain cross-section at the bottom.
- `diff-castle-dragon-dragon_chase.jpg`: Before shows the old courtyard with the perched dragon and dark road strip; after shows the shifted castle courtyard/wall relative to the chase camera (dragon occluded/out of frame), summer trees, and fixed sandy road ribbon, with no terrain cross-section at the bottom.
- `diff-castle-dragon-road_lookup.jpg`: Before shows the old castle with autumn foreground foliage; after shows the replanned castle with cliff rocks, palisade, summer trees, keep-rooks flock, and shifted clouds, with the keep top touching the upper edge and no terrain cross-section at the bottom.
- `diff-rivervale-concept_castle.jpg`: Before shows the old castle, autumn trees, and far-castle peak on the center horizon; after shows the replanned saddle castle, summer oaks cleared along the view corridor, moved windmill, sunken far-castle, and 2.1° shifted clouds/sun, with no terrain cross-section at the bottom.
- `diff-rivervale-road_approach.jpg`: Before shows the old castle, autumn trees, right foreground slope, and far-castle on the left ridge; after shows the replanned castle, summer foliage, sunken far-castle on the left, and shifted sky, with no terrain cross-section at the bottom.
- `diff-rivervale-aerial_three_quarter.jpg`: Before shows the autumn valley, old castle, and far-castle atop the distant hill; after shows the summer green forest, replanned main castle + moved windmill, and shifted/sunken far-castle hilltop, with no terrain cross-section at the bottom.
- `diff-rivervale-dragon_orbit.jpg`: Before shows the autumn forest and old castle at bottom; after shows the summer green canopy, replanned castle + moved windmill + fixed road ribbon, and shifted sun azimuth across the distant mountains, with no terrain cross-section at the bottom.

## Bisection Jobs (`leehowpc`, DX12, `--prio 0` / `--prio 1`)

| Step | Probe / Commit | Job ID | Exit | Result |
| --- | --- | --- | ---: | --- |
| Base (`25e5087a`) | `25e5087a` (INTEG 0044 pixel baseline) | `20261126-175107-20398-pixel-twin-arch-m3t-merge-e14e141dbd0f` | 0 | `rivervale` 0 px vs `4f71c728`; `castle-dragon` T2 delta only |
| Candidate (`835994c4`) | `835994c4` primary (`reg-new`) | `20261126-140520-60066-integ-c1-pix` | 0 | 8/8 PNGs captured |
| Candidate (`835994c4`) | `835994c4` repeat (`reg-new0`) | `20261126-153130-42253-integ-c1-pix0-cd4e27` | 0 | `0 px` diff vs `reg-new` across all 8 cameras |
| Step 1 (`4f71c728`) | Merge-base `4f71c728` | `20261126-175044-18057-integ-c1-bisect-6b439c` | 0 | `0 / 921,600 px` vs `15486f47` across all 8 cameras |
| Step 2 (`f4c185da`) | Raw checkout `f4c185da` | `20261126-180457-9623-integ-c1-bisect-6b439c` | 101 | Cargo failed on stale empty `crates/rge-script` dir (`f4c185da` also precedes `05d56183`) |
| Step 2b (engine-only) | `4f71c728` worlds + `835994c4` `crates/` `schemas/` `examples/arch/` | `20261126-181710-42541-integ-c1-bisect-6b439c` | 0 | Isolated `6a30986f` + `eeede035`: 1,616–13,906 px (`whole_model`, `windmills`, `props`, `road_ribbon`) |
| Step 3 (`65fee3b4` data) | `835994c4` engine + `65fee3b4` `rivervale.world.json` + plans | `20261126-184556-66420-integ-c1-bisect-6b439c` | 0 | Confirmed `65fee3b4` lacked `fe7813ef` `sky.hdri` (procedural clouds, 99.8%–100% diff) |
| Step 4 (`light_rig.approach`) | Step 2b + `78b36884` `sky.light_rig.approach` only | `20261126-185449-66919-integ-c1-bisect-6b439c` | 0 | Isolated 2.1° sun/HDRI rotation: 49.1%–85.1% px (`mean_abs 0.30–3.36`) |
