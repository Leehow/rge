# D-1 Surface Dirt & Weathering Critique (vs `target-reference.png`)

**Date**: 2026-11-24 (updated 2026-11-25 addressing PR #4 review)  
**Branch**: `ag/d1-surface-dirt` (built on `origin/handoff/p2-surface-dirt` merged with `origin/claude/realism-2`)  
**Evidence** (all JPEGs downscaled to ≤ 2560 px wide, q80, total 3.42 MB):
- Side-by-side: [side-by-side-hero_alley.jpg](side-by-side-hero_alley.jpg), [side-by-side-hero_castle.jpg](side-by-side-hero_castle.jpg), [side-by-side-hero_lakeside.jpg](side-by-side-hero_lakeside.jpg)
- Close-up crops: [crop-hero_alley.jpg](crop-hero_alley.jpg), [crop-hero_lakeside.jpg](crop-hero_lakeside.jpg)
- POM grazing-angle A/B (1.35 m above cobbles, ~22° depression, ONLY `weathering.parallax.scale_m` toggled `0.0` vs `0.045`): [pom-grazing-ab.jpg](pom-grazing-ab.jpg)
- Second world (zero code changes): [monastery/valley-wide.jpg](monastery/valley-wide.jpg), [monastery/path-walk.jpg](monastery/path-walk.jpg), [monastery/monastery-close.jpg](monastery/monastery-close.jpg)
- Raw ablation JSON: [profile-hero_alley.json](profile-hero_alley.json), [profile-hero_castle.json](profile-hero_castle.json), [profile-hero_lakeside.json](profile-hero_lakeside.json)

## 1. What D-1 Changed Over P-2 Handoff (+ PR #4 Review Fixes)

1. **CC0 Cobblestone Heightmap + Bounded Distance-Faded POM**:
   - Extended `tools/fetch_pbr_assets.py` (`--update-height`) and `assets/pbr/sources.json` (`"height": true` on `cobble`) to fetch & SHA-256 hash-lock Poly Haven `cobblestone_floor_04` `Displacement` (`assets/pbr/cobble/height.jpg`, 179.6 KB, CC0).
   - Packed `height` into `PbrSet.arm` alpha channel (`px[3]`; `255` when absent — zero extra GPU bindings or VRAM).
   - Added `weathering.parallax` (`scale_m`, `fade_m`, `steps`, default `scale_m = 0.0` = OFF) to `agf-world/0.1` schema, `agf-assets`, `agf-render` (`SurfaceGpu.parallax`), and `outdoor.wgsl` `sample_ground` (bounded 2..16-step linear + 1-step secant POM on road/cobble layer, faded by distance and grazing angle, cleanly ablated by `--surface-skip 2`).
2. **Noise-Eroded Decal Edges + Terrain-Layer Gating (PR #4 Fix #1)**:
   - Added multi-frequency world-space noise erosion in `surface.wgsl` `apply_decals` (`edge_fade > 0.002`; preserves exact box coverage when `edge_fade == 0.0` for `surface_gpu` oracles) across both X and Y on ground decals and X + upper-Y on wall decals — eliminating all straight-edged rectangular/parallelogram decal outlines (`road-mud`, `door-wear`).
   - Passed terrain road layer weight (`w1` in `terrain_layered`, `bw.y` in `terrain_procedural`; `1.0` for models) into `surface_shade` so:
     - **Puddles** (`weathering.wetness.puddle_coverage`) are restricted to road/bare ground (flat meadow grass no longer turns into mirrors).
     - **`road_edge`-anchored decals (`road-mud`)** fade out cleanly where grass dominates (`smoothstep(0.08, 0.45, road_weight)`) and never terminate on grass with a hard line.
3. **Uneven Rising Damp & Plinth Contrast Floor (PR #4 Fix #2)**:
   - Modulated `MaskKind::Band` (`crates/agf-assets/src/surface.rs`) with multi-frequency vertical variation (`0.35..1.45 × coverage`) and richer mottling, combined with world-space upper-edge erosion in `surface.wgsl`, so rising damp creeps organically instead of forming a uniform horizontal band.
   - Clamped multiply-blend darkening in `surface.wgsl` (`mul_col >= 0.36`, cumulative floor `orig_albedo * 0.36`) and retuned `wall-damp` (`tint: [2.8, 2.6, 2.3]`, compensating for sRGB-decoded `damp_rise`) and `grime` (`strength: 0.42`, `noise: 0.85`) so the dusk stone plinth in `hero_alley` retains crisp stone/mortar contrast instead of crushing to black.
4. **Decal Cost Reduction & Overlap Diagnostics (PR #4 Fix #3)**:
   - Lowered `DECAL_TILE_STRIDE` / `MAX_DECALS_PER_TILE` from 31 to 15; added screen-size culling (`< 8 px` projected diameter) in `cull_decals`; tightened `distance_fade_m` (`[18..24, 32..42]` m instead of `[60, 90]` m), reduced redundant wall/road overlap density and box depth (`2.8 m`), skipped `decal_aux` fetch when `roughness_weight == 0 && normal_weight == 0`, skipped decals with `fade <= 0.015` / `a <= 0.015`, and early-out once accumulated opacity saturates (`>= 0.92`).
   - Added `Renderer::read_decal_overlap()` readback (reported in `gate.json` `shots[].decal_overlap`).
5. **Merged `origin/claude/realism-2` (P-8 Growth-Rule Trees)**:
   - Reconciled all additive schema, world builder, shader, and doc changes cleanly; `snow-monastery.world.json` renders directly with zero code changes.

## 2. Per-Dimension Observations (vs `target-reference.png`, No Self-Total)

> Note: Asset source constraint remains CC0-only + procedural generators (no external 3D generation or paid packs). Official per-shot scores are assigned by the integrator on an idle machine.

| Axis | `hero_alley` | `hero_castle` | `hero_lakeside` |
|---|---|---|---|
| **Silhouette / Geometry** | Cobbles and props ground the alley well; buildings still lack recessed windows, displaced plinth stones, and sagging thatch geometry (P-7). | P-8 growth-rule trees significantly improved organic silhouettes around the cliff and ridge. | P-8 trees and reeds frame the cottages well; cottage silhouettes await P-7 modular kits. |
| **Materials** | Rising damp now creeps unevenly above a crisp, legible stone plinth (stone/mortar contrast preserved); eave drips streak vertically; road-mud and door-wear blend with organic noise-eroded edges and stay off grass. | Mossy cliff/boulder weathering holds up at distance; distant village decals cleanly culled. | Cottages show believable eave streaks (`cottage-eave-drips`) and mossy boulders; flat grass no longer shows mirror puddles. |
| **Lighting & Shadows** | Warm dusk bounce and window glow pair cleanly with the damp base without crushing the stone plinth; foreground cart shadow fill remains slightly dark. | Daylight contrast and castle cliff shadows read cleanly. | Balanced daylight on cottage plaster and shore. |
| **Density** | Good roadside rubble, clutter, and decal layering around doors/walls; still sparser in micro-debris (straw wisps, loose stones) than reference. | Good cliff boulder and foliage density. | Good shore reeds, bushes, and cottage prop density. |
| **Atmosphere** | Dusk alley grade holds warm interior/exterior contrast. | Aerial perspective and alpine depth read cohesively. | Lakeside haze is slightly flatter than reference backlit hillside haze. |
| **Water** | N/A | SSR + refraction + shore foam read cleanly across the lake. | SSR + refraction look convincing; wave scale is slightly busy compared to calm lakeside ripples. |

## 3. POM Grazing-Angle Evidence & Honest Assessment

- **Evidence**: [pom-grazing-ab.jpg](pom-grazing-ab.jpg) — camera `pom_grazing` at 1.35 m above the `hero_alley` cobblestone road looking along the stones at ~22° depression, toggling ONLY `weathering.parallax.scale_m` (`0.0` left vs `0.045` right).
- **Honest visibility finding**: At close grazing range (`pom-grazing-ab.jpg`, 1.35 m height, 45° FOV), parallax occlusion produces subtle depth shifting along cobble mortar joints on the right half vs the flat normal-mapped left half. **At the hero camera distance (`hero_alley`, 1.6 m eye, 62° FOV), the cobble POM difference is subtle / barely perceptible** relative to the normal map. It remains a clean, default-off (`scale_m = 0.0`) capability ready for closer cameras and P-7 stone/wall heightmaps.
- **POM-only marginal cost (`hero_alley`, 2560×1440, 4× MSAA, release)**: Measured with `weathering.parallax.scale_m` toggled `0.0` vs `0.045` across 6 rounds × 60 frames (`POM OFF` best `61.12 ms` / median `70.53 ms`; `POM ON` best `59.00 ms` / median `62.17 ms`). Because host GPU utilization rose from **40% → 87%** (`ioreg`) from external workload during the run, the POM-only delta is below the external contention noise floor and must be re-measured on an idle GPU.

## 4. Decal Overlap Metrics (`after/gate.json`, 2560×1440)

Measured directly from the GPU tile list + prepass depth buffer via `Renderer::read_decal_overlap()`:

| Camera | Visible Decals (after CPU cull) | Tile Max (cap 15) | Tile Mean | **Pixel Max Overlap** | **Pixel Mean (all non-sky)** | **Pixel Mean (covered px)** | Covered Non-Sky Fraction |
|---|---:|---:|---:|---:|---:|---:|---:|
| `hero_alley` | **41** | **11** | **0.55** | **6** | **0.391** | **1.472** | 26.54% |
| `hero_castle` | **0** | **0** | **0.00** | **0** | **0.000** | **0.000** | 0.00% |
| `hero_lakeside` | **107** | **15** | **0.71** | **6** | **0.103** | **1.867** | 5.54% |

## 5. Interleaved Surface Ablation Cost Table (Apple M1 Max, 2560×1440, 4× MSAA, Release)

**GPU Contention Warning (Honest Measurement)**:
- `ioreg -r -c IOAccelerator -d 1 | grep "Device Utilization"` reported **`40%`** before and **`87%`** after this benchmark run due to an unrelated GPU workload on the host (untouched per policy).
- Wide per-round variance (`hero_alley` full `36.51–61.90 ms` across 6 rounds × 60 frames) causes several negative deltas; **idle-GPU re-measurement is still required for final ≤ 1.5 ms performance sign-off** (though `hero_alley` `surface:decals` dropped sharply from `+6.10 ms` median before optimization to `-0.69 ms` median / `+2.52 ms` best under contention, and `hero_castle` visible decals dropped to `0`).

| Camera | Full Best (ms) | Full Median (ms) | `surface:decals` Marginal Best / Median (ms) | `surface:weathering` (incl. POM) Marginal Best / Median (ms) | `surface:decals+weathering` Marginal Best / Median (ms) |
|---|---:|---:|---:|---:|---:|
| `hero_alley` | 36.51 | 42.03 | +2.52 / -0.69 | +1.63 / -1.35 | +5.99 / +3.02 |
| `hero_castle` | 33.33 | 38.94 | -3.20 / -4.46 | +0.50 / +1.00 | +0.48 / +3.75 |
| `hero_lakeside` | 38.32 | 50.80 | -2.25 / +5.50 | -0.51 / +10.95 | +2.00 / +4.93 |

## 6. Remaining Visual / Structural Gaps (For Next Tickets)

1. **Building Geometry Depth (P-7)**: Recessed timber-framed plaster bays, individual plinth stones, sagging thatch eaves, and real doorway/window reveals.
2. **Real Wall/Eave Anchor Export (P-7)**: Building generators still expose padded footprint rectangles (`2.8 m` box depth, `offset_m: -0.7`) and fixed `mount_height_m` (`eave-drips` / `cottage-eave-drips` kept easy to delete once P-7 exports real wall faces and eave lines).
3. **Ground-Height-Relative Grime**: Merged large meshes (castle cliffs) still lack a ground-height map for height grime.
