# Terrain Layer Transitions & Height-Based Splat Blending (Research Note)

**Scope:** Engine design for organic, multi-metre, height-blended terrain layer and moss transitions (`TERRAIN-BLEND 0001`), addressing the sharp iso-slope cutout diagnosed in `SHOWCASE 0118c` (`logs/desk/lanes/showcase/reports/175002-0118c-moss-transition.agy.md`).

---

## 1. Problem Summary

On curved terrain shoulders (such as the windmill knoll and castle headland), the previous terrain and weathering shaders combined three deterministic bottlenecks:

1. **Narrow hard-coded height-blend depth (`0.18`)**: `outdoor.wgsl::accumulate_layer` computed `hw = max(w + s.orm.r * 0.35 - (best - 0.18), 0.0)`. For a two-layer grass/rock transition (`w0 = 1 - cliff`, `w4 = cliff`), both layers only overlapped where `|2 * cliff - 1| < 0.18` (only 18% of `blend_m`), compressing even a `20°` slope ramp into a `~3°–4°` (`~0.5–1.0 m`, `1–2 px` at 480p) cut mask.
2. **AO-only height proxy**: `sample_layer_uv` discarded `layer_orm.a` (where `agf-assets::pbr_library` already packs real scanned height maps when present) and used only `s.orm.r * 0.35`.
3. **Zero world-space slope noise**:
   - `terrain_layered` evaluated `cliff = 1.0 - smoothstep(cliff_ny.x, cliff_ny.y, n_geom.y)` with no world-space perturbation, and `world_builder::surface_rule` clamped `blend_m` at `20°` while ignoring `rules.noise` on `terrain:rock`.
   - `surface.wgsl::surface_shade` evaluated `weathering.moss` against a noise-free `smoothstep(m.y, mix(m.y, 1.0, 0.45), n_geom.y)` and a hard-coded `0.18` coverage edge width.
   - `ground.rs` (on `claude/ground` / `claude/showcase-world`, not yet on `835994c4`) baked `gravel_slope_deg` with a noise-free `smoothstep`.

---

## 2. Mature Industry Approaches

### 2.1 Mishura Height-Based Texture Splatting (2012)
Andrey Mishura (*"Advanced Terrain Texture Splatting"*, Game Developer / Gamasutra 2012) established the real-time baseline for replacing muddy linear alpha-blending on terrain:

```text
score_i = w_i + h_i * height_scale
ma      = max_i(score_i) - depth
b_i     = max(score_i - ma, 0)
out     = sum_i(c_i * b_i) / sum_i(b_i)
```

- **Physical intuition**: Each layer carries a surface relief height `h_i ∈ [0, 1]`. Where a transition is in progress (`w_grass ≈ w_rock`), raised stone ridges (`h_rock` high) protrude through grass first, while low stone crevices (`h_rock` low) retain soil, grass, and moss longer.
- **Role of `depth`**: `depth` controls transition sharpness vs. feathering width. Very small `depth` (`0.05–0.18`) produces crisp cobblestone-between-dirt seams at 1–5 m close range, whereas landscape-scale grass-to-cliff transitions seen from 30–120 m require a wider `depth` (`0.40–0.65`) so the macro transition spans several metres without turning into a hard contour line.

### 2.2 Unreal Engine `HeightLerp` & Material Layer Blends
Unreal Engine's standard `HeightLerp` node computes a contrast-controlled height-modulated mask:

```text
t_height = saturate((transition_phase * (1 + contrast) - (1 - h)) / contrast)
```

Used in Unreal Landscape auto-materials (`WorldAlignedBlend` + `HeightLerp`), it pairs a **macro noise-perturbed slope alpha** (two-scale world-space noise, typically 5–15 m primary + 1–3 m secondary, often domain-warped) with a **per-texel height-lerp** driven by the layer's height/displacement map (or AO/roughness proxy when no height texture is authored).

### 2.3 Unity HDRP / URP `HeightBasedSplatModify`
Unity's `TerrainLit` shader implements `HeightBasedSplatModify` directly on the 4-layer splat weights using per-layer height textures and a configurable `_HeightTransition` (equivalent to Mishura's `depth`), normalizing surviving weights after subtracting `maxHeight - transition`. Crucially, Unity exposes `_HeightTransition` per terrain material rather than hard-coding a single constant, because tight stone-path transitions and broad alpine grass-to-cliff transitions need different windows.

### 2.4 Open-World Slope Noise & Crevice Moss (Far Cry 5, Ghost Recon Wildlands, RDR2)
Large-scale outdoor renderers combine three scales so neither close-up nor hero-distance shots look procedural or cut out:
1. **Macro scale (5–15 m)**: Domain-warped multi-octave FBM perturbs the slope threshold by `±8°–15°`, breaking straight iso-slope lines into organic tongues and outcrops. Noise must be footprint-filtered (`fw = max(|dpdx|, |dpdy|)`) so distant hills never shimmer or alias.
2. **Meso scale (1–3 m)**: A secondary higher-frequency octave adds ragged fingers along the macro boundary.
3. **Micro scale (cm–dm, material height / crevice)**: Material height maps (or AO + inverse-roughness stand-in when height is absent) drive the local layer competition (`accumulate_layer`) and bias procedural moss into crevices (`1 - ao`, screen cavity, rougher pockets) before exposed ridges.

---

## 3. Adopted Design for AGF

We adopt the **Mishura / Unity `HeightBasedSplatModify` height-blend** (already the structural basis of `accumulate_layer`) paired with **footprint-filtered multi-scale slope noise** and **crevice-first moss weathering**, keeping **100% bit-exact 0-pixel parity** when all new optional fields are omitted.

### 3.1 Layer Height Source (`outdoor.wgsl`)
- `agf-assets::pbr_library` already packs an optional scanned `height` texture into `layer_orm.a` and fills `layer_orm.a = 255` (`1.0`) when a PBR set has no height map on disk.
- To avoid any per-pixel discontinuity at peak texels (`a == 1.0`), the shader checks the 1×1 top mip (`textureSampleLevel(layer_orm, layer_sampler, vec2f(0.5), layer, 16.0).a < 0.995`) — a uniform per-layer test:
  - **Real height map present (`mean_a < 0.995`)**: `h = layer_orm.a`.
  - **Height map absent (`mean_a >= 0.995`)**: physical stand-in `h = clamp(orm.r * 0.65 + (1.0 - orm.g) * 0.35, 0.0, 1.0)` (high on exposed smooth ridges, low in occluded rough crevices).
- In **legacy mode** (when neither `edge_softness` nor `slope_noise_deg` is authored on `terrain:rock`), `terrain_blend.w == 0.0`: `h` stays `orm.r`, `h_weight` stays `0.35`, and `blend_window` stays `0.18` — zero extra texture fetches and **0 px regression**.
- In **height-blend mode** (`terrain_blend.w == 1.0`): `h_weight = 0.45`, `blend_window = edge_softness` (e.g. `0.55`).

### 3.2 Optional Data Parameters (Zero-Regression Defaults)

| Group | World JSON Path | Default (0 px legacy) | Suggested 0118c Start | GPU / CPU Plumbing |
| --- | --- | --- | --- | --- |
| 1 | `layers[rock].rules.slope_noise_deg` | `0.0` (off) | `10.0` | `FieldGpu.rock_transition.x` (radians) |
| 1 | `layers[rock].rules.noise_scale_m` | `6.5` | `6.5` | `FieldGpu.rock_transition.y` (`1 / scale_m`) |
| 1 | `layers[rock].rules.blend_m` clamp | `20°` unchanged for `<= 20`; ceiling raised to `45°` | `24.0` | `world_builder::surface_rule` |
| 1 | `layers[rock].rules.noise` (existing `LayerNoise`) | `None` | optional fallback | Wired to `terrain:rock` when `slope_noise_deg` absent |
| 2 | `layers[rock].rules.edge_softness` | `0.18` | `0.55` | `FieldGpu.rock_transition.z`, `.w = 1.0` when active |
| 3 | `ground.biomes.gravel_slope_noise_deg`, `gravel_noise_scale_m` | `0.0`, `6.0` | `10.0`, `6.5` | CPU bake only in `crates/agf-assets/src/ground.rs` (present on `claude/ground` / `claude/showcase-world`; not yet in `835994c4`) |
| 4 | `weathering.moss.slope_blend_deg` | absent (`mix(min_up, 1.0, 0.45)`) | `24.0` | `SurfaceGpu.growth2.y` (`cos(max_slope - blend)`) |
| 4 | `weathering.moss.slope_noise_deg` | `0.0` (off) | `10.0` | `SurfaceGpu.growth2.z` (radians) |
| 4 | `weathering.moss.edge_softness` | `0.18` | `0.40` | `SurfaceGpu.growth2.w` (centered around legacy midpoint) |

### 3.3 Crevice-First Moss Math (`surface.wgsl`)
When any of the new moss transition fields are active (`growth2.y > 0 || growth2.z > 0 || |growth2.w - 0.18| > 1e-4`):
1. Slope threshold perturbation: footprint-filtered `sf_fbm` perturbs `acos(n_geom.y)` by `±slope_noise_rad` before `smoothstep(m.y, up_hi, ny_moss)`, breaking straight iso-slope moss cutoffs.
2. Crevice-first height bias: moss signal adds `saturate(1.0 - ao) * 0.32 + screen_cavity * 0.25 + saturate(rough - 0.5) * 0.14`, so moss establishes first in recessed rock crevices and rough pockets while exposed rock faces clear first.
3. Centered softness window: `mid = (1.0 - coverage) + 0.09`; `smoothstep(mid - 0.5 * edge_softness, mid + 0.5 * edge_softness, signal)` preserves the legacy coverage midpoint at `edge_softness = 0.18` while smoothly widening the feather band at `0.40`.

### 3.4 Hot-Reload & Refactor Compatibility
- No new WGSL files or pipelines are added; edits stay inside already-registered units (`outdoor.wgsl`, `terrain_chunks.wgsl`, `surface.wgsl`, `surface_types.wgsl`).
- `SurfaceGpu` stays exactly `176` bytes by reusing reserved `growth2.yzw`.
- `OutdoorUniformsGpu` stays `400` bytes untouched (clean merge with `claude/ground`).
- `world_hot.rs` is untouched: its existing `PartialEq` checks on `layers` and `weathering` automatically classify changes to every new field as non-`None` (`UniformOnly` / `ScatterLayer`) and re-run `surface_rule` / `weathering` with hot==cold parity.

---

## 4. Note on Group 3 (`ground.biomes`) vs. Base Commit `835994c4`

`crates/agf-assets/src/ground.rs` (`GroundBiomeDesc`) lives on `claude/ground` / `claude/showcase-world` and has not yet merged into the C1 candidate base `835994c4`. To keep this engine slice clean and achieve an exact 0-pixel diff against `835994c4`, Groups 1, 2, and 4 land on `claude/terrain-blend`, while the CPU-only Group 3 patch for `ground.rs` (`gravel_slope_noise_deg` + `gravel_noise_scale_m` perturbing `nrm_y` with two-scale `fbm` before `smoothstep(slope_hi, slope_lo, ny_eff)`) is provided ready-to-apply for the render-only showcase trial branch and `claude/ground` integration.
