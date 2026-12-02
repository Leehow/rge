# Real-Time Soft Shadow Survey & Implementation Plan for AGF

**Scope**: Research survey and ranked implementation plan for physically grounded, contact-hardening, continuous-cascade, and far-field sun shadows in AGF (Rust + `wgpu` + WGSL).  
**Baseline inspected**: `claude/shadow-soft` (from `835994c4`, matching `25e5087a` shadow path).

---

## 1. Current AGF Shadow Pipeline (Measured Baseline)

Verified directly in the current codebase:

| Component | Location | Current Behavior | Limitations |
| :--- | :--- | :--- | :--- |
| **Cascaded Shadow Maps (CSM)** | `crates/agf-render/src/lighting.rs:6-10, 1006-1058` | 4 cascades × `2048²` (`Depth32Float`), `SHADOW_DISTANCE = 150.0 m`, practical split scheme (`λ = 0.82`), bounding sphere per cascade snapped to light-space texels. | Coverage ends at 150 m; far crags and alpine mountains (`far_ring`, up to 16 km radius) receive no sun shadow occlusion. |
| **PCF Filtering** | `crates/agf-render/src/lighting.wgsl:17-33` | Fixed 3×3 taps of hardware bilinear `textureSampleCompareLevel` (4×4 texel tent footprint) in **texel** units (`vec2f(x,y) / 2048.0`), normal-offset bias `texel[c] * 1.6`. | **No contact hardening**: penumbra does not depend on blocker–receiver distance. **Cascade softness steps**: fixed texel width means world-space blur jumps discretely at each split (~2 cm in C0 to ~15 cm in C3). |
| **Cascade Blend & Far Fade** | `crates/agf-render/src/lighting.wgsl:65-81` | 12% blend band (`t > 0.88`) between adjacent cascades; cascade 3 fades to `1.0` (fully lit) over `smoothstep(0.85, 1.0, t)` (~127–150 m). | Blend band hides hard split lines, but abrupt softness jump remains; beyond 150 m shadows vanish completely. |
| **Screen-Space Contact Shadows** | `crates/agf-render/src/realism.wgsl:156-183`, `realism.rs:35-59` | Half-resolution 16-step depth march (`contact_length_m = 0.6`, `contact_thickness_m = 0.35`), 4×4 bilateral blur, multiplied into direct sun (`screen_ao.y`). Enabled in `Realism::all()`. | Not exposed in `agf-world/0.1` JSON; no short-range view-distance cutoff (`max_distance_m`), so distant terrain/skyline pixels still pay 16 depth fetches. |
| **Temporal AA (TAA)** | `crates/agf-render/src/temporal.wgsl`, `lib.rs:2773-2785` | Halton jitter + YCoCg variance-clipped history resolve; `self.temporal.frame` already exists and drives hashed-alpha seeds (`realism.contact.w`). | Not yet used to temporally rotate stochastic shadow filter kernels. |
| **Terrain Heightfields** | `crates/agf-render/src/terrain_chunks.wgsl:18-48` | Both near heightfield (e.g., 2048 m @ 1025²) and far ring (e.g., 32768 m @ 1025²) already bind `hf_height` (`R32Float`) in the terrain fragment shader. | Currently only used for vertex displacement; untapped for distant mountain self-shadowing. |

---

## 2. Industry Technique Survey

### 2.1 Physically Based Sun Angular Diameter (~0.53°)
- **Physics**: Seen from Earth, the solar disc subtends an angular diameter $\theta \approx 0.533^\circ$ (radius $\approx 0.2665^\circ$, $\tan(\theta/2) \approx 0.00465$). A blocker at distance $d_{\text{br}}$ from a receiver along the sun ray casts a penumbra of half-width $r_{\text{world}} = d_{\text{br}} \tan(\theta/2)$ (full transition width $w = 2 r_{\text{world}} \approx 0.0093 \, d_{\text{br}}$). At contact ($d_{\text{br}} \to 0$), the shadow is razor-sharp; for a 30 m tower at $35^\circ$ sun elevation ($d_{\text{br}} \approx 52\text{ m}$), the penumbra at the shadow tip reaches ~0.48 m—clearly soft on the ground.
- **Fit for AGF**: AGF already exposes `sky.sun_disc_deg` for the visual solar disc (`crates/agf-assets/src/world.rs:1105`, default physical radius $0.2725^\circ$). Driving shadow penumbra from a per-world `sun_angular_diameter_deg` parameter (default ~`0.53°` when enabled) unifies sky optics and shadow softness.

### 2.2 Percentage-Closer Soft Shadows (PCSS) — NVIDIA
- **Sources**:
  - Randima Fernando, *Percentage-Closer Soft Shadows*, SIGGRAPH 2005 Sketch — [NVIDIA SIGGRAPH 2005 Slides](https://developer.download.nvidia.com/presentations/2005/SIGGRAPH/SoftShadows.pdf)
  - Randima Fernando, *Integrating Realistic Soft Shadows into Your Game Engine*, NVIDIA Shader Library — [PCSS Whitepaper PDF](https://developer.download.nvidia.com/shaderlibrary/docs/shadow_PCSS.pdf)
- **What it fixes**: Adds true contact hardening by decomposing filtering into (1) **Blocker Search** (average depth $z_{\text{avg}}$ of occluders in the light-cone search window), (2) **Penumbra Estimation** ($r_{\text{penumbra}} \propto (z_{\text{receiver}} - z_{\text{avg}}) \cdot \tan(\theta/2)$ for directional orthographic cascades), and (3) **Variable-Radius PCF** using that world-space radius.
- **Cost**: Moderate (~16–32 depth reads per shaded pixel without optimization; drops to ~8 blocker + 12–16 PCF taps with stochastic Vogel/Poisson + TAA). Memory cost: **zero** extra render targets (reuses existing CSM `Depth32Float` array).
- **Fit for AGF**: **Excellent**. In AGF's orthographic cascades (`lighting.rs:1046-1053`), `ndc.z` is linear in light-space distance over `depth_span = far - near`, so $d_{\text{br}} = (z_{\text{receiver}} - z_{\text{avg}}) \cdot \text{depth\_span}_c$ is exact in world metres. WGSL supports `textureLoad(shadow_texture, vec2i, cascade, 0)` directly on `texture_depth_2d_array` with no extra sampler binding! Converting world penumbra to cascade UV via `r_world / (texel[c] * SHADOW_RES)` makes penumbra continuous across cascades.

### 2.3 Contact-Hardening Shadows (CHS) — AMD
- **Sources**:
  - Holger Gruen, *Contact Hardening Shadows 11*, AMD Radeon SDK / GDC 2010–2011 — [GDC Vault / Fast Shadow Filtering](https://www.gdcvault.com/search.php#&category=free&firstfocus=&keyword=Holger+Gruen+shadow)
  - Real-Time Rendering 4th Ed., Ch. 7 (Shadows — PCSS & CHS optimizations) — [realtimerendering.com](https://www.realtimerendering.com/)
- **What it fixes**: Addresses PCSS performance and banding by exploiting `textureGather` (`GatherRed`/`GatherCmp`), early-out when all blocker taps are unoccluded (fully lit) or all tightly occluded, and shrinking the blocker-search footprint cleanly.
- **Cost**: Lower than naive PCSS (~30–50% faster in fully lit/fully occluded interiors via early-out); requires care with warp divergence on early-outs, though spatially coherent sky/open-ground pixels exit together.
- **Fit for AGF**: **High**. Early-out when `blockers == 0` (open sunlit terrain/walls) skips the entire variable PCF loop—huge savings on open-world frames like `concept_castle` where >50% of pixels are sunlit.

### 2.4 Unreal Engine 5: Virtual Shadow Maps (VSM) + Shadow Map Ray Tracing (SMRT)
- **Sources**:
  - Epic Games, *Virtual Shadow Maps* (UE5 Documentation) — [dev.epicgames.com VSM Docs](https://dev.epicgames.com/documentation/en-us/unreal-engine/virtual-shadow-maps-in-unreal-engine)
  - Andrew Lauritzen et al., *Virtual Shadow Maps*, SIGGRAPH 2021 Advances in Real-Time Rendering
- **What it fixes**: VSM replaces fixed cascades with 16k² virtualized 128×128 paged clipmaps allocated from the screen depth buffer (with page caching for static geometry), eliminating shadow-map aliasing. SMRT replaces PCF with stochastic shadow-map-space ray marching within the sun cone (`SourceAngle`), giving accurate contact hardening without PCSS's "average blocker" halo artifacts when near and far blockers overlap.
- **Cost**: Very high engineering & GPU-pipeline complexity (virtual page table, visibility-buffer page marking, GPU-driven per-page culling, cache invalidation on dynamic objects/wind, plus 4–8 rays × 4–8 steps per pixel + dedicated shadow denoiser).
- **Fit for AGF**: **Poor for VSM right now** (massive architectural rewrite, incompatible with AGF's current forward-plus `wgpu` pipeline and `shader_hot` constraints). However, **SMRT's insight**—casting jittered sun-cone samples scaled by physical `SourceAngle` and denoising temporally—maps directly onto stochastic PCSS + TAA at 1/10th the complexity.

### 2.5 Unreal Engine 4/5: Distance Field Shadows (DFS)
- **Sources**:
  - Daniel Wright, *Dynamic Occlusion with Signed Distance Fields*, SIGGRAPH 2015 *Advances in Real-Time Rendering* — [SIGGRAPH 2015 Advances](https://advances.realtimerendering.com/s2015/)
  - Epic Games, *Distance Field Soft Shadows* — [dev.epicgames.com DFS Docs](https://dev.epicgames.com/documentation/en-us/unreal-engine/distance-field-soft-shadows-in-unreal-engine)
- **What it fixes**: Beyond CSM range (e.g., 150 m to several km), sphere-traces merged per-mesh signed distance fields (3D textures) to produce smooth, bias-free soft area shadows from buildings, cliffs, and trees.
- **Cost**: Offline/load-time SDF baking per mesh, global SDF clipmap composition (hundreds of MB VRAM + compute compositing pass), and 32–64 sphere-trace steps per pixel.
- **Fit for AGF**: **Deferred**. AGF already maintains a 3-cascade voxel grid for GI (`gi.rs`), not mesh SDFs; building a full mesh-SDF pipeline is out of scope for M0–M6, whereas AGF's mountains and far landforms are already represented as GPU heightfields (`hf_height`), which are vastly cheaper to march for distant terrain shadows.

### 2.6 Unity HDRP: Directional PCSS & Angular Diameter
- **Sources**:
  - Unity Technologies, *Shadows in the High Definition Render Pipeline* — [docs.unity3d.com HDRP Shadows](https://docs.unity3d.com/Packages/com.unity.render-pipelines.high-definition@latest/index.html?subfolder=/manual/Shadows-in-HDRP.html)
  - Unity HDRP `HDShadowAlgorithms.hlsl` (`SampleShadow_PCSS`, `BlockerSearch`, Vogel/Poisson sampling with `angularDiameter`)
- **What it fixes**: Production-proven directional PCSS parameterized directly by physical `Angular Diameter` (default `0.5°`), `Blocker Sample Count`, `Filter Sample Count`, and `Minimum Filter Size` (clamped in texels so micro-aliasing doesn't reappear at contact). Includes receiver-plane depth bias to avoid slope self-shadowing under large kernels.
- **Cost**: Configurable quality tiers (e.g., 8–16 blocker taps + 12–24 filter taps); scales cleanly across GPUs.
- **Fit for AGF**: **Excellent reference blueprint**. Directly matches AGF's CSM layout and data-driven world parameters.

### 2.7 Frostbite & Call of Duty: Cascade Blending, Vogel Disk, and Interleaved Gradient Noise (IGN)
- **Sources**:
  - Jorge Jimenez, *Next Generation Post Processing in Call of Duty: Advanced Warfare*, SIGGRAPH 2014 — [iryoku.com Slides](https://www.iryoku.com/next-generation-post-processing-in-call-of-duty-advanced-warfare/)
  - Alan Wolfe, *Interleaved Gradient Noise* analysis — [blog.demofox.org](https://blog.demofox.org/2022/01/01/interleaved-gradient-noise-a-different-kind-of-low-discrepancy-sequence/)
  - Sébastien Lagarde & Charles de Rousiers (Frostbite / EA DICE), *Moving Frostbite to PBR* & GDC/SIGGRAPH shadow filtering notes
- **What it fixes**:
  - **Vogel Disk (Golden-Angle Spiral)** distributes $N$ taps uniformly over a disk with radius $r_i = \sqrt{(i + 0.5)/N}$, angle $\phi_i = i \cdot 2.39996323 + \phi_{\text{IGN}}$.
  - **Interleaved Gradient Noise (IGN)** (`fract(52.9829189 * fract(dot(frag.xy, vec2f(0.06711056, 0.00583715))))`) rotates the Vogel disk per pixel with blue-noise-like high-frequency distribution, eliminating banding/ringing from regular grids at zero texture-lookup cost.
  - **Temporal rotation with TAA**: Shifting the IGN pixel coordinate by the frame index (`frame % 64`) allows TAA (`temporal.wgsl`) to accumulate 8–16 taps/frame into the effective quality of 128+ taps/pixel on static or slowly moving cameras.
  - **Cascade blending**: Dithering or linear cross-fading over the 10–15% overlap band hides resolution transitions, especially when both cascades share identical **world-space** penumbra width.
- **Cost**: Negligible ALU (~4 multiply-adds for IGN + `sin/cos` per tap, or incremental rotation matrix).
- **Fit for AGF**: **Ideal**. AGF already has a working TAA pass (`temporal.wgsl`) with frame counter `self.temporal.frame` and `warmup_frames` for offline captures! Note that `lighting.wgsl` is shared with the compute shader `gi_bake.wgsl`, so screen-space IGN must either take screen pixel coordinates (e.g., passed or derived cleanly in fragment passes, falling back to deterministic 3×3 PCF when `realism_pass() == REALISM_PASS_GI_BAKE`) and **never** use `dpdx/dpdy`.

### 2.8 Open-World Distant Terrain Shadows: Horizon, Ghost of Tsushima, Red Dead Redemption 2
- **Sources**:
  - Guerrilla Games (Decima), *Rendering the World of Horizon Zero Dawn* / GDC & SIGGRAPH technical talks — [guerrilla-games.com Publications](https://www.guerrilla-games.com/read/publications)
  - Fabian Bauer (Rockstar Games), *Creating the Atmospheric World of Red Dead Redemption 2*, SIGGRAPH 2019 — [SIGGRAPH 2019 Advances](https://advances.realtimerendering.com/s2019/)
  - Sucker Punch, *Procedural Grass in Ghost of Tsushima*, GDC 2021 — [GDC Vault](https://www.gdcvault.com/play/1027050/Procedural-Grass-in-Ghost-of)
  - Inigo Quilez, *Soft Shadows in Raymarching / Heightfields* — [iquilezles.org](https://iquilezles.org/articles/rmshadows/)
- **What it fixes**: Standard CSMs cannot cover 1–16 km mountains without blowing VRAM or producing 10-metre texels. Open-world engines solve distant mountain shadows with either:
  1. **Heightfield Raymarching (Horizon / Decima style)**: March 12–24 exponentially spaced steps along the sun ray in the existing terrain heightfield texture; track the soft penumbra factor $\min_i \text{clamp}(k \cdot (y_{\text{ray}} - h_{\text{terrain}}) / t_i, 0, 1)$ where $k = 1 / \tan(\theta/2)$ (or horizon-angle occlusion). Produces smooth, physically proportioned mountain shadows across tens of kilometers with **zero** extra geometry passes and **zero** extra textures.
  2. **Baked/Dynamic Horizon Maps**: Store sun-elevation horizon angle per texel for fast O(1) lookup, updated when sun azimuth moves. Best for dynamic time-of-day on low-end GPUs, but needs an extra compute prepass and texture.
  3. **Coarse Far Shadow Cascade**: Extra 1024²–2048² orthographic map over 500–2000 m updated infrequently, capturing both terrain and large structures (castles, forests).
- **Cost**: Heightfield raymarching on fragments beyond `SHADOW_DISTANCE` (~12–20 `textureLoad` bilinear fetches per distant terrain pixel, skipped completely for sky and all foreground pixels inside `d < 0.85 * SHADOW_DISTANCE`). Cost on RTX 5080 at 1080p: < 0.15 ms.
- **Fit for AGF**: **Outstanding**. AGF's `terrain_chunks.wgsl` ALREADY binds `hf_height` (`R32Float`) and `hf_height_at(p)` for BOTH the 2 km near field and the 32 km `far_ring`! Marching `hf_height` in `terrain_chunks.wgsl` immediately gives every mountain ridge and valley in `far_ring` and distant near-field realistic soft sun shadows, blending seamlessly out of cascade 3 (`smoothstep(0.85, 1.0, t)`).

### 2.9 Screen-Space Contact Shadows
- **Sources**:
  - Bend Studio, *Inside Bend: Screen Space Shadows* (*Days Gone*) — [bendstudio.com Blog](https://www.bendstudio.com/blog/inside-bend-screen-space-shadows/)
  - Epic Games, *Contact Shadows* (UE5 Documentation) — [dev.epicgames.com Contact Shadows](https://dev.epicgames.com/documentation/en-us/unreal-engine/contact-shadows-in-unreal-engine)
- **What it fixes**: Shadow maps inevitably lose sub-texel details due to bias and resolution (grass roots, battlements/merlons, window sills, small rocks, feet touching ground). Short-range screen-space depth marching recovers crisp micro-contact shadows at the exact pixel scale.
- **Cost**: Already paid in AGF when `Realism.contact_shadows = true` (half-res 16-step march in `realism.wgsl:156-183`). Adding a short-range `max_distance_m` cutoff (e.g., 35–60 m with smooth fade over the last 25%) actually **reduces** cost on distant terrain/mountains while preventing screen-space thickness false-shadowing at long range.
- **Fit for AGF**: **Already implemented in core**, needs world-JSON exposure (`contact_shadows`, `contact_length_m`, `contact_thickness_m`, `contact_max_distance_m`) and short-range fadeout so distant geometry isn't darkened by finite depth-buffer thickness.

---

## 3. Ranked Implementation Plan (Visual Impact per Cost)

Ranked by visual improvement on AGF's hero exterior scenes (`showcase-v6` / `rivervale`) divided by GPU + engineering cost:

| Rank | Feature | What It Fixes | Expected Cost (RTX 5080, 1080p) | Scope in This Prototype |
| :---: | :--- | :--- | :--- | :--- |
| **1** | **World-Space Contact-Hardening Soft Shadows (PCSS + IGN Vogel Disk + Analytical Receiver-Plane Bias + TAA Rotation)** | Replaces fixed-texel 3×3 PCF with physical blocker search + penumbra $r = d_{\text{br}} \tan(\theta/2)$ (default $\theta = 0.53^\circ$). Sharp at contact, visibly soft at tower/spire tips, continuous world-space softness across all 4 cascades. Early-out on fully lit pixels (`blockers == 0`). | ~0.25–0.6 ms (with TAA + early-out); 0 extra VRAM / draw calls | **Implement now** (default OFF, per-world `render.shadows` opt-in) |
| **2** | **Far-Field Heightfield Soft Terrain Shadows + Cascade Blend Tuning** | Beyond cascade 3 (`SHADOW_DISTANCE`), smoothly hands off from CSM fade-out into an exponential soft raymarch through the already-bound `hf_height` texture on near-field and `far_ring` mountains (using the same $\theta$ sun cone). Configurable cascade blend width (default 12%, adjustable up to 25%). | < 0.15 ms (distant terrain pixels only); 0 extra VRAM / draw calls | **Implement now** (default OFF, part of `render.shadows`) |
| **3** | **Short-Range, World-Configurable Screen-Space Contact Shadows** | Exposes existing half-res `realism.wgsl` contact shadows per world (`contact_shadows`, `contact_length_m`, `contact_thickness_m`, `contact_max_distance_m`) with smooth view-distance fadeout so merlons, sills, and grass roots stay crisp without distant depth-thickness halos. | Net **savings** vs current unbounded march | **Implement now** (default keeps legacy unbounded behavior when `max_distance_m == 0`, 0 px diff) |
| **4** | **Decoupled Screen-Space Shadow Mask + Bilateral Spatial/Temporal Denoiser** | Moves PCSS evaluation out of every forward fragment shader (terrain/models/grass/impostor) into a single full- or half-res prepass-driven shadow mask buffer, avoiding overdraw and MSAA sample multiplication at 4K. | Saves ~40–60% shadow ALU at 4K / 4× MSAA; +1 full-res `R8Unorm` target | **Deferred (follow-up after 480p review)** |
| **5** | **Coarse Far Shadow Cascade (or Voxel/SDF Far Occlusion) for Non-Terrain Megastructures** | Extends building/forest shadow casting past 150–250 m onto distant valleys (heightfield shadows only cast terrain-onto-terrain). | +1 shadow pass (~0.3 ms, amortized across frames) + 1–2 MB VRAM | **Deferred (follow-up if castle-to-valley >150 m needs structure shadows)** |

---

## 4. Technical Design Notes for AGF Prototype (Items 1–3)

1. **Zero-regression contract (default OFF = 0 px diff)**:
   - All new settings live in an optional `render.shadows` block (`ShadowDesc` in `crates/agf-assets/src/world.rs`), defaulting to `None` (`enabled: false`).
   - When disabled, `lighting.wgsl` executes the exact legacy 3×3 tent PCF path, `terrain_chunks.wgsl` skips heightfield raymarching, and `realism.wgsl` preserves the exact legacy contact-shadow path. Old worlds remain **bit-for-bit identical (0 px diff)** on the 8-camera pack-free pixel gate.
2. **Shader architecture & `shader_hot` safety**:
   - `lighting.wgsl` is shared by 7 `ShaderUnit`s (`Scene`, `Outdoor`, `Models`, `Impostor`, `Clouds`, `Vfx`, `Gi`), including the **compute** shader `gi_bake.wgsl`!
   - Therefore, our PCSS routine uses **no `dpdx`/`dpdy`** (analytical receiver-plane depth bias computed from `normal`, `sun`, and `light_clip[c]`), uses **`textureLoad(shadow_texture, texel, c, 0)`** for blocker search (zero new sampler bindings, compatible with `TRACE_BINDINGS`), and falls back cleanly to 3×3 PCF when `realism_pass() == REALISM_PASS_GI_BAKE`.
   - Temporal Vogel-disk rotation derives a screen/world-stable IGN angle using `realism.contact.w` (temporal frame seed when TAA is active) or world-space hash fallback, keeping single-frame renders deterministic and TAA renders smoothly denoised.
   - Because `lighting.wgsl`, `terrain_chunks.wgsl`, and `realism.wgsl` are already registered in `shader_hot.rs`, no `shader_hot.rs` logic changes are needed; we add CPU tests verifying byte-identical cold vs hot assembled WGSL sources and `wgpu::naga` parse + full validation for every registered `ShaderUnit`, plus a GPU hot==cold parity test.
3. **Uniform layout without breaking `world_hot.rs`**:
   - Protected files (`world_hot.rs`, `resident_session.rs`, `shader_hot.rs` logic) remain untouched.
   - `LightingData` in `lighting.wgsl` / `lighting.rs` gains three `vec4f` fields:
     - `depth_span: vec4f` — exact world-space light frustum depth (`far - near` in metres) per cascade, so `(z_rec - z_blk) * depth_span[c]` is exact world blocker–receiver distance.
     - `soft_params: vec4f` — `x = tan(sun_angular_diameter / 2)` (`0.0` = legacy 3×3 PCF), `y = max_search_world_m`, `z = min_filter_texels`, `w = cascade_blend_frac` (default `0.12`).
     - `far_params: vec4f` — `x = far_terrain_shadows_on` (`0/1`), `y = far_max_dist_m`, `z = far_softness_scale`, `w = temporal_frame_index` (for IGN rotation under TAA).
   - `RealismGpu` uses the existing unused `sun.w` lane for `contact_max_distance_m` (`0.0` = legacy unbounded), keeping `size_of::<RealismGpu>() == 160` unchanged!
   - After ARCH-M1-C1 lands, `render.shadows` (already under `render`, which `classify_world_diff` checks as `UniformOnly`) will be wired into `world_hot.rs`'s uniform update with hot==cold and non-NoOp tests.
