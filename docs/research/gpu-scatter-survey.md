# GPU Procedural Scatter — Survey, Architecture & INTEG Slice 1 (`claude/gpu-scatter-s1`)

## 1. Prior-Art Survey (Primary Sources)

1. **Horizon Zero Dawn — GPU-Based Procedural Placement** (GDC 2017, Jaap van Muijden, Guerrilla Games):
   World-space fixed-density tile lattice evaluated in compute shaders against pre-baked terrain height, slope, and exclusion masks; atomic append into GPU instance + indirect draw argument buffers; frustum and distance-LOD culling performed before vertex shading.
2. **Unreal Engine 5 — PCG GPU Processing**:
   Hybrid split keeping large structural assets (terrain, buildings, trees, boulders) on CPU/cached stages while offloading high-frequency dense ground cover onto GPU compute passes with deterministic data contracts.
3. **Ghost of Tsushima — Procedural Grass** (GDC 2021, Eric Wohllaib, Sucker Punch):
   World-aligned tile culling, organic clump attraction to break regular grid periodicity, and direct GPU compute-to-indirect rendering without CPU instance buffer uploads.
4. **wgpu / WebGPU Compute + Indirect Grass Practice**:
   Staying strictly within `wgpu::Limits::default()`, `naga` validation, zero-copy `STORAGE | VERTEX` instance buffers, and `RenderPass::draw_indexed_indirect`.

---

## 2. INTEG Slice 1 Architecture (`claude/gpu-scatter-s1` on `realism-2` `7480e123`)

### 2.1 Default-Off Contract & Zero `outdoor.wgsl` Edits
- Controlled by opt-in `WorldDesc::gpu_scatter` (`enabled: false` by default) or `ScatterDesc::gpu_scatter` (`false` by default).
- When disabled (`OutdoorScene::gpu_grass == None`):
  - Neither `GpuScatterField` nor `GpuScatterPass` is built or allocated.
  - `OutdoorPass::draw_grass` runs the unchanged legacy CPU `grass_instances` draw path.
  - `outdoor.wgsl` is **byte-for-byte unchanged**; `gpu_scatter.wgsl` emits the exact 32-byte `GrassInstance` layout (`pos_scale: vec4f`, `yaw_kind_var: vec4f`) expected by `outdoor.wgsl::grass_vs`.
  - Guarantees **0 px regression** across all 8 INTEG baseline cameras relative to `7480e123`.

### 2.2 World-Anchored Determinism & Integer-Only Hashing (Vulkan / DX12 Parity)
- **Fixed 8 m world tile lattice** (`GPU_SCATTER_TILE_M = 8.0`): every tile `(tx, tz)` derives an integer per-tile seed `tile_seed(tile, base_seed)` using pure 32-bit unsigned integer `pcg32`.
- **Zero float-dependent hashes**: all jitter, Voronoi tussock centers, clumping noise lattice corners, survival rolls, distance-LOD rolls, yaw, scale, kind, and hue use integer `pcg32` (`u32` arithmetic converted at the end via `(h & 0x00FFFFFF) / 16777216.0`). No `sin()` or `fract(mul)` hashes exist anywhere in `gpu_scatter.wgsl`.
- **Integer tile ordering**: `select_visible_tiles` sorts visible 8 m tiles by integer millimetre squared distance (`i64`) with `(tz, tx)` tie-breaking.
- **Manual bilinear `textureLoad`**: `height_tex` (`R32Float`) and `mask_tex` (`Rgba8Unorm`) are sampled with `textureLoad` + explicit bilinear interpolation (0 samplers, no `FLOAT32_FILTERABLE` requirement, identical filtering on Vulkan and DX12).
- **Camera-path invariance**: instance transforms and attributes depend strictly on `(base_seed, tx, tz, lx, lz)` and the static field textures. Distance-LOD survival compares `pow(1 - smoothstep(fade_m, radius_m, d), 1.65)` against a fixed world-anchored integer roll, so moving the camera never shifts, jitters, or re-rolls grass.

### 2.3 CSM Shadow Policy (Explicit Statement)
- **Grass does NOT cast CSM shadows in this slice.** Neither CPU `OutdoorPass::draw_grass` nor GPU-scatter grass renders into CSM shadow cascades on `7480e123` (`Renderer::encode_shadow_cascades` renders terrain, scene/model shapes, and forest impostors only). Grass blades receive CSM shadows via `shadow_at()` and `root_ao` in `outdoor.wgsl::grass_fs`.
- If grass CSM shadow casting is introduced in a future slice, it must dispatch a dedicated per-cascade light-frustum tile list rather than reusing the main camera frustum so off-screen blades can cast shadows into view.

### 2.4 Distance Density / LOD Falloff
- Full density for `d <= fade_m` (default `45 m`).
- Smooth power-law survival curve `keep(d) = (1 - smoothstep(fade_m, radius_m, d))^1.65` with gentle height taper (`1.0 -> 0.78`) over `fade_m .. radius_m` (default `45..110 m`).
- Zero instances emitted for `d >= radius_m`, matching CPU `lod_distances_m` far culling (e.g., `aerial_three_quarter` at `d > 140 m` emits `0` far-field instances).

### 2.5 `world_hot` & `shader_hot` Integration
- **`world_hot::classify_world_diff`**:
  - Structural (`RebuildTier::TerrainCached`): toggling `gpu_scatter.enabled`, toggling `scatter[].gpu_scatter`, changing `gpu_scatter.region_m`, or changing `gpu_scatter.max_instances`.
  - Uniform (`RebuildTier::UniformOnly`): tuning `density_per_m2`, `radius_m`, `fade_m`, `scale`, `height_scale`, `clumping`, `flowers`, `min_normal_y`, `hue_bias`, or `seed`. Reuses the baked `Arc<GpuScatterField>` and matches cold build bit-for-bit (`world_digest` + GPU 0 px parity).
  - No field change on `GpuScatterDesc` or `ScatterDesc::gpu_scatter` ever classifies as `RebuildTier::None`.
- **`shader_hot` (append-only)**:
  - `ShaderUnit::GpuScatter` appended at the end of `ShaderUnit` / `ShaderUnit::ALL` (17th unit), watching `gpu_scatter.wgsl`.
  - CPU test `hot_composed_sources_match_cold_embedded_and_validate_with_naga` verifies byte-identical hot==cold source + full `naga` parse & validation for all 17 units.

### 2.6 WBC Scatter Stage Integration (INTEG Position: After PACKFP, Before TERRAIN-BLEND)
- When `WorldDesc::gpu_scatter_enabled()` is `true` (or a grass rule sets `rule.gpu_scatter = true`):
  - `world_scatter::build_scatter_incremental_with_options` skips `generator: "grass"` rules (`instances: 0`, `skipped: "gpu_scatter"`), avoiding CPU grass-card mesh building and placement.
  - `world_scatter::scatter_stage_cache_key` and `asset_fp` record both `world_gpu_scatter` and `rule.gpu_scatter` so toggling invalidates cached scatter stages cleanly.
  - `outdoor_world::PatchOptions::skip_grass = true` skips CPU `outdoor.grass` generation.
- **PACKFP merge note**: When INTEG merges `claude/gpu-scatter-s1` after `PACKFP` (`world_build_cache.rs`), `world_key` already hashes the entire `WorldDesc` (including `gpu_scatter` and `scatter[].gpu_scatter`), and the per-rule `prefix` hash in `build_scatter_incremental_cached` simply chains `("skipped_gpu_scatter", gpu_scatter_grass)` in the `rule_skipped_for_gpu_scatter` branch.

### 2.7 Scope Boundary (Deferred to Slice 2)
- Small plants (`ScatterDesc` non-grass foliage) and pebbles (`ground.pebbles`) GPU scatter extensions are explicitly deferred until Slice 1 merges through INTEG.

---

## 3. INTEG Slice 1 Verification Evidence (`host=leehowpc`, `backend=dx12`, RTX 5080)

All measurements and gates below were executed on **`host=leehowpc`, `os=windows`, `backend=dx12` (NVIDIA GeForce RTX 5080, driver `621.40`)**, `--release` profile, `auto_exposure=off`, `time_s=4`, at engine commit `7dda7acf` (branched cleanly from `claude/realism-2` `7480e123`). `amax/Vulkan` verification is recorded as `pending (amax away)` per `NOTICE.md`.

### 3.1 GPU Parity, World-Anchoring, LOD Falloff & Uniform Hot-Reload (`gpu_scatter_s1`, job `024`)

| Metric / Assertion (`rivervale.world.json` vs `rivervale-gpu-scatter.world.json`, 854×480, 4× MSAA) | Result |
| --- | --- |
| CPU build time (OFF -> ON) | `127,009.6 ms` -> `109,763.2 ms` (`-17.25 s`, skipping `14,000` `outdoor.grass` + `5,584` `meadow-grass` scatter instances; `on_outdoor_grass = 0`) |
| World-anchored overlap across 2 camera paths (`path_a` vs `path_b`) | **0-ULP bit-identical** across `2` overlapping near 8 m tiles (`1,159` instances verified) |
| `hero_lakeside` GPU scatter ON | `97` visible tiles, `17,451` emitted instances |
| `road_approach` GPU scatter ON | `95` visible tiles, `4,554` emitted instances, hardware timestamp `gpu_scatter = 0.066 ms` |
| `aerial_three_quarter` far-coverage falloff (`d > 90 m`) | **`0` far instances emitted**; OFF vs ON `mean_abs = 0.052/255` (`2,958 / 409,920 px = 0.72%`, `max_abs = 67`) |
| Repeat render determinism (`road_approach`) | **`0` changed pixels** |
| `world_hot` `UniformOnly` edit (`density_per_m2=20`, `hue_bias=0.14`, `seed=31337`) vs cold build | **`0` changed pixels (`hot_cold_uniform_changed_pixels = 0`)**; visible delta vs unedited ON = `17,153 px` |

### 3.2 Default-Off 8-Camera 0 px Paired Gate vs `7480e123` (Decoded PNG, `pack-free pixel twin`, `--release`)

- `castle-dragon.world.json` (`020`, `20261127-131846-17101` base vs `20261127-132847-70044` candidate): `castle_road`, `dragon_orbit`, `dragon_chase`, `road_lookup` — **0 changed pixels (`max_abs = 0`, `mean_abs = 0.0`)** on all 4 cameras.
- `rivervale.world.json` (`023`, `20261127-134042-28037` base vs `20261127-135106-96707` candidate): `overview_day`, `hero_lakeside`, `hero_castle`, `castle_lake` — **0 changed pixels (`max_abs = 0`, `mean_abs = 0.0`)** on all 4 cameras.

### 3.3 Workspace, Luau, `shader_hot` & `ui_perf` Gates

- **Workspace tests (`016` + `018` + `021` + `022`)**: **519 passed, 19 failed** across all 9 crates (`agf-assets` 188/1, `agf-cli` 14/1, `agf-client` 97 lib / 17 + `play_camera_baseline` 5/0 + `world_build_determinism --release` 2/0, `agf-core` 108/0, `agf-protocol` 4/0, `agf-render --lib` 64/0, `agf-testkit` 0/0, `rge-script` 31/0, `rge-ui` 8/0) — **exact 19/19 match vs `pc-failures-baseline.txt` (`0` added, `0` removed)**.
- **`shader_hot` (`011`, `021`)**: `ShaderUnit::GpuScatter` appended as 17th unit; `hot_composed_sources_match_cold_embedded_and_validate_with_naga` passed (byte-identical hot==cold source + full `naga` parse & validate).
- **`check_luau --require` (`015`)**: passed (`exit_code: 0`, Luau `0.748`).
- **`ui_perf` (`025`)**: `benchmark_showcase_frame_latency` (`--release`) passed (`exit_code: 0`).

### 3.4 Committed Review Renders & Comparison Sheets (Updated in Slice 2)

All review images (`<= 2000 px` long edge, JPEG q88) were visually inspected:
- `docs/research/renders/gpu-scatter/comparison_road_approach_off_vs_on.jpg` (1968×658) + `road_approach_off_cpu.jpg`, `road_approach_on_gpu.jpg`
- `docs/research/renders/gpu-scatter/comparison_hero_lakeside_off_vs_on.jpg` (1968×658) + `hero_lakeside_off_cpu.jpg`, `hero_lakeside_on_gpu.jpg`
- `docs/research/renders/gpu-scatter/comparison_aerial_three_quarter_off_vs_on.jpg` (1968×658) + `aerial_three_quarter_off_cpu.jpg`, `aerial_three_quarter_on_gpu.jpg`

---

## 4. INTEG Slice 2 — Deterministic Allocation, Scale & Slope Parity (`claude/gpu-scatter-s2`)

Branched from approved s1 head `596e0894` (leaving `claude/gpu-scatter-s1` frozen for INTEG). Addresses all review items from s1 plus the hard ON-state run-to-run determinism requirement.

### 4.1 Deterministic Prefix-Sum Slot Allocation & Overflow Handling (Zero Atomics)
- **Removed all atomics** (`atomic<u32>`, `atomicAdd`, `atomicMin`) from `crates/agf-render/src/gpu_scatter.wgsl` (asserted in CPU Naga tests).
- **3-stage compute pipeline** encoded in three explicit compute passes (`count_tiles` -> `prefix_sum_tiles` -> `emit_tiles`) so every backend (including DX12) inserts explicit UAV barriers between stages:
  1. `count_tiles` (`@workgroup_size(64, 1, 1)`, 1 workgroup per visible tile): each thread counts surviving cells in its contiguous chunk of `[0, n*n)` and writes `tile_meta[tile_idx].x = tile_total`.
  2. `prefix_sum_tiles` (`@workgroup_size(1, 1, 1)`): exclusive prefix sum across nearest-first `visible_tiles` into `tile_meta[tile_idx].y`, setting `draw_args.instance_count = min(total_requested, max_instances)`, `draw_args.total_requested`, and `draw_args.overflow_count = total_requested.saturating_sub(max_instances)` inside an extended 32-byte `DrawIndexedIndirectGpu` buffer (first 20 bytes match WebGPU `DrawIndexedIndirect`).
  3. `emit_tiles` (`@workgroup_size(64, 1, 1)`): workgroup-local prefix sum + per-thread survival bitmask writes instances directly to `out_instances[tile_base + thread_off + k]` in canonical `(tile_idx, local_idx)` ascending order.
- **Overflow contract (Option a + diagnostics)**: when `total_requested > max_instances`, nearest tiles always survive in identical canonical order and `overflow_count` reports the exact truncated count (`0` in normal operation with default `max_instances = 524,288`).
- **`shader_hot`**: `ShaderUnit::GpuScatter` remains in its append-only 17th slot with updated required entry points `["count_tiles", "prefix_sum_tiles", "emit_tiles"]`.

### 4.2 Scale & Slope-Mask Parity with CPU Rules
- **Ridge-proof 16-bit `n_y` slope masking**:
  - `world_builder::build_gpu_scatter_field` computes terrain normals with `e = 0.5 m` matching CPU `agf_assets::scatter::Scatterer::normal` and stores scalar `n.y` as 16-bit floored fixed point in `mask_tex.rg` (replacing `n_xz` bilinear interpolation, which cancelled opposite slopes across sharp ridge crests into false flat normals).
  - `gpu_scatter.wgsl` takes `min` of decoded `n_y` across all four 2×2 corner texels AND `min` with the exact `e = 0.5 m` finite-difference normal from `height_tex`, rejecting any point with `n_y < min_normal_y` (`0.83`, matching CPU `meadow-grass` `slope_deg: [0, 34]` where `cos(34°) = 0.8290`).
  - `build_gpu_scatter_field` also honors skipped CPU grass scatter rules' `constraints.height_m` bounds (`[0.06, 40.0]` m for Rivervale), preventing grass above the CPU altitude ceiling.
- **CPU-matched `pos_scale` & height distribution**:
  - Removed unbounded `tussock_boost` (`0.86..1.14×`) inflation and double-multiplied reed/barley height boosts (accounting for `outdoor.wgsl::grass_vs` per-kind `h_mult`: `1.35` reed, `1.18` barley, `0.96` wildflower).
  - Tussock coherence blends softly inside `[0, 1]` before `mix(lo, hi, ...)` so meadow `scale` and `height_scale` stay strictly bounded to `[0.46, 0.76]` and `[0.48, 0.76]`, with `density_per_m2 = 4.5` and `radius_m = 85.0 m`.

### 4.3 Same-Camera OFF (CPU) vs ON (GPU) Density, Height Histogram & Slope Table (`035`, `1024×576`, 4× MSAA, RTX 5080 DX12)

Both CPU OFF (`outdoor.grass` + `meadow-grass` / `shore-reeds` scatter rules) and GPU ON instances are measured inside the exact same camera frustum and visible eligible ground area (`slope <= 34°`, `radius_m = 85 m`, height = rendered tip height `1.08 * scale * h_scale * h_mult` for blade tufts and `mesh_bounds_y * scale_y` for CPU scatter cards):

| Camera / Metric | `road_approach` OFF (CPU) | `road_approach` ON (GPU) | `hero_lakeside` OFF (CPU) | `hero_lakeside` ON (GPU) |
| --- | --- | --- | --- | --- |
| Visible eligible ground area | `223.0 m²` | `223.0 m²` | `2,561.0 m²` | `2,561.0 m²` |
| Visible grass instances (`count`) | `821` (`730` outdoor + `91` scatter) | `875` (`86` tiles) | `6,629` (`5,525` outdoor + `1,104` scatter) | `4,732` (`88` tiles) |
| Effective density (`inst / m²`) | `3.682 / m²` | `3.924 / m²` | `2.588 / m²` | `1.848 / m²` |
| `pos_scale` (`min / mean / max`) | `0.520 / 0.725 / 1.349` | `0.453 / 0.607 / 0.758` | `0.521 / 0.806 / 1.350` | `0.446 / 0.617 / 0.815` |
| Rendered height `mean / p50 / p95` | `0.448 / 0.436 / 0.637 m` | `0.411 / 0.407 / 0.531 m` | `0.730 / 0.770 / 1.080 m` | `0.446 / 0.417 / 0.723 m` |
| Meadow max height / overall max | `0.832 m` / `0.832 m` | `0.602 m` / `0.616 m` | `0.835 m` / `1.363 m` | `0.608 m` / `1.228 m` |
| Height bin `0.0–0.2 m` | `0` (`0.0%`) | `0` (`0.0%`) | `0` (`0.0%`) | `0` (`0.0%`) |
| Height bin `0.2–0.4 m` | `305` (`37.1%`) | `402` (`45.9%`) | `833` (`12.6%`) | `2,008` (`42.4%`) |
| Height bin `0.4–0.6 m` | `447` (`54.4%`) | `469` (`53.6%`) | `1,127` (`17.0%`) | `2,236` (`47.3%`) |
| Height bin `0.6–0.8 m` | `64` (`7.8%`) | `4` (`0.5%`) | `1,773` (`26.7%`) | `382` (`8.1%`) |
| Height bin `0.8–1.0 m` | `5` (`0.6%`) | `0` (`0.0%`) | `2,073` (`31.3%`) | `92` (`1.9%`) |
| Height bin `1.0–1.5 m` | `0` (`0.0%`) | `0` (`0.0%`) | `823` (`12.4%`) | `14` (`0.3%`) |
| Height bin `1.5+ m` | `0` (`0.0%`) | `0` (`0.0%`) | `0` (`0.0%`) | `0` (`0.0%`) |
| Max terrain slope of placed grass | `38.74°` (`148 > 34.5°`) | **`33.37°` (`0 > 34.5°`)** | `39.96°` (`505 > 34.5°`) | **`33.80°` (`0 > 34.5°`)** |

*(Note: CPU `hero_lakeside` height mean `0.730 m` is skewed upward by `4,149` distant windmill barley instances (`0.57–1.20 m`) falling inside the frustum at `x < -18, z < 2`; foreground meadow blades match CPU meadow `0.41–0.45 m` mean and `<= 0.61 m` max.)*

### 4.4 Slice 2 Determinism, Performance & Gate Evidence (`host=leehowpc`, `backend=dx12`, RTX 5080)

- **ON-state back-to-back independent runs (`gpu_scatter_s2`, job `035`, `1024×576`, 4× MSAA, fresh `Graphics` + `Renderer` per run)**:
  - `road_approach`: **`0` changed pixels (`max_abs = 0`)**, exact UNSORTED `GrassInstance` buffer equality (`875` inst, `overflow = 0`).
  - `hero_lakeside`: **`0` changed pixels (`max_abs = 0`)**, exact UNSORTED `GrassInstance` buffer equality (`4,732` inst, `overflow = 0`).
  - Overflow truncation test (`max_instances = 512` on `road_approach`, `total_requested = 875`, `overflow_count = 363`): **`0` changed pixels (`max_abs = 0`)**, exact UNSORTED `GrassInstance` buffer equality.
  - `world_hot` uniform-tier edit vs cold rebuild: **`0` changed pixels (`max_abs = 0`)**.
  - Hardware compute pass time: **`gpu_scatter = 0.082 ms`** (`frame_span = 7.554 ms`); CPU world build `79.0 s -> 63.2 s` (`-15.8 s`).
- **ON-state back-to-back independent `agf scene-gate` runs (`pixel-diff`, job `032`, `rivervale-gpu-scatter.world.json`, decoded PNGs, `auto_exposure=off`)**:
  - `overview_day`: **`0` changed pixels (`max_abs = 0`)**
  - `hero_lakeside`: **`0` changed pixels (`max_abs = 0`)**
  - `hero_castle`: **`0` changed pixels (`max_abs = 0`)**
  - `castle_lake`: **`0` changed pixels (`max_abs = 0`)**
- **Slice 1 regression (`gpu_scatter_s1`, job `035` stage `test-2`)**: passed (`exit_code = 0`, 0-ULP camera-path overlap verified across 2 tiles / 335 instances, `aerial_three_quarter` = 0 far instances, `hot == cold` = 0 px, `gpu_scatter = 0.079 ms`).
- **CPU unit tests (`029`)**: `gpu_scatter` (Naga validation, zero-atomic assertion, deterministic prefix-sum & overflow truncation, 16-bit ridge-crest `n_y` min reduction, integer tile selection, camera-path world anchoring, distance LOD falloff) + `shader_hot` (17 units, hot==cold byte-identical) + `world_hot` + `world_scatter` all passed (`exit_code = 0`).
- **Default-off paired gate vs `7480e123` (`036` + `037`, candidate `b9516cbb`, `--release`, pack-free pixel twin, decoded PNG, `auto_exposure=off`, 640×480, `host=leehowpc`, `backend=dx12`)**:
  - `036` (`rivervale.world.json` + `examples/scene-gate/showcase-sky-review.cameras.json`): `concept_castle`, `road_approach`, `aerial_three_quarter`, `dragon_orbit` — **0 changed pixels (`max_abs = 0`, `mean_abs = 0.0`)** on all 4. Candidate job `20261127-180346-98235-pixel-twin-gpu-scatter-3f0f9df775a8`, evidence `lanes/gpu-scatter/submit-results/036-04nc521m`.
  - `037` (`rivervale.world.json` native cameras): `overview_day`, `hero_lakeside`, `hero_castle`, `castle_lake` — **0 changed pixels (`max_abs = 0`, `mean_abs = 0.0`)** on all 4. Candidate job `20261127-181658-40109-pixel-twin-gpu-scatter-3f0f9df775a8`, evidence `lanes/gpu-scatter/submit-results/037-q0jzb98b`.
  - Both sides record `pixel_twin_assets_absent: true`. The base stage used the exact `7480e123` release prebuilt; the candidate stage release-built (`build_profiles: ["release"]`).
- **`castle-dragon` default-off gate (`040`, candidate `cd42d6f6`, same profile and asset set)**: `castle_road`, `dragon_orbit`, `dragon_chase`, `road_lookup` — **0 changed pixels (`max_abs = 0`, `mean_abs = 0.0`)** on all 4. Candidate job `20261127-190341-90036-pixel-twin-gpu-scatter-3f0f9df775a8`, evidence `lanes/gpu-scatter/submit-results/040-j41bw006`. Both logs record `missing: tree:oak`; both sides are the pack-free pixel twin, so the asset set matches.
- **Visual check of the three committed comparison sheets** (1968×658, JPEG q88, stamped `b195941d`, `host=leehowpc`, `backend=dx12`):
  - `comparison_road_approach_off_vs_on.jpg`: the keep is fully in frame between the two cliff faces. The cliffs frame it. GPU grass is shorter and stays off the steep face (sheet: max slope 33.4°, 0 blades steeper than 34.5°; CPU side still places grass on 38.7° ground).
  - `comparison_hero_lakeside_off_vs_on.jpg`: both cottages, the dock, the boat and the water are fully visible. GPU meadow is shorter and more even. The tall shore reeds on the CPU side are thin or missing on the GPU side (table: 14 GPU instances above 1.0 m, vs 823 CPU).
  - `comparison_aerial_three_quarter_off_vs_on.jpg`: the hilltop castle, the river and the forest read the same on both sides. Far grass stays culled (sheet: 0 GPU instances beyond `radius_m`, `mean_abs = 0.047/255`).
- **`check_luau.sh --require` (`038`, `cd42d6f6`)**: passed (`exit_code = 0`, 15.3 s, job `20261127-185146-60265-gpu-scatter-d7250f`). This slice does not change Luau.
- **CPU filters on the slice-2 head (`039`, `--release`, `cd42d6f6`)**: `gpu_scatter` 7/7 and `shader_hot` 4/4 in `agf-render` (including `hot_composed_sources_match_cold_embedded_and_validate_with_naga` and the two-camera overlap test). `agf-client` passed `gpu_scatter_changed_field_is_never_noop_and_toggling_rebuilds`, `gpu_scatter_uniform_hot_edit_matches_cold_build_bit_for_bit`, and `wbc_scatter_stage_skips_grass_and_records_gpu_scatter_switch_in_stage_key`. Job `20261127-185725-70284-gpu-scatter-d7250f`.
- **Release lib tests of the touched crates (`041`, `--lib --no-fail-fast`, `cd42d6f6`, exit 101)**: `agf-assets` 188 passed / 1 failed, `agf-client` 97 passed / 17 failed, `agf-render` 66 passed / 0 failed. The 18 failure names are all in `pc-failures-baseline.txt`. The only baseline name absent from this run is `assets::tests::resolve_reports_every_world_role_with_missing_advice` (`agf-cli`, unchanged on this branch; still the slice-1 `016` result). No added failure name. Full debug `workspace-test` was not repeated: slice-1 `016` was ended at 6978 s on debug `world_build_determinism`.
- **`world_build_determinism` (`042`, `--release`, `2b0310da`)**: 2 passed, exit 0, 204.8 s, job `20261127-192027-99287-gpu-scatter-d7250f`. `snow-monastery` 3031 shapes, digest `769e3f51969aa1259ecb76e933977a512cc0f282129d8aa05ceec754c3a249d9`. `rivervale` 7777 shapes, digest `f866a796de046a31c179e11521bf0e2d6156a87b2ff08ebdaea5a2b6973f45b5`. Two processes matched on both worlds.
