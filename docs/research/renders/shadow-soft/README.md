# shadow-soft 480p Acceptance Captures (`host=amax`, `backend=vulkan`, RTX 3090)

Newer [`3c673578` probe and PNG parity evidence](3c673578/README.md) is recorded separately below this directory; this page describes the historical run.

Captured from `crates/agf-render/examples/shadow_soft_probe.rs` at `854x480` (24-frame TAA convergence, `sun_angular_diameter_deg = 0.533`, `far_terrain_shadows = true`, `cascade_blend = 0.18`).

## Comparison Sheets (Inspected)

- `comparison-pillar-overview-480p.jpg`: The plinth and full ~51 m projected shadow are visible, but the source tower's crown is cropped. Legacy 3×3 PCF keeps sharper merlon prongs in the projection, while PCSS 0.533° visibly softens them. This is not a full-tower composition pass.
- `comparison-pillar-tip-480p.jpg`: Close-up ~44 m along the shadow from the tower; legacy PCF shows a hard stepped edge, while PCSS 0.533° produces a smooth, noise-free penumbra transition with zero banding or acne.
- `comparison-root-vs-tip-pcss-480p.jpg`: Side-by-side PCSS 0.533° at the plinth contact root (sharp ~1.3 px edge) versus ~44 m away at the tip (broad soft ~4.1 px edge at 54 m top-down scale; ~2.8 px at 72 m full-frame scale).
- `comparison-mountain-far-480p.jpg`: Distant foothills and alpine `far_ring` peaks beyond the 150 m CSM cutoff with foreground cascade-test towers; before shows flat-lit valleys beyond 150 m, while after casts smooth heightfield mountain shadows across the valley floor and upper-left alpine basin with no visible cascade seam or terrain gap.

## Key Measurements (`metrics.json`, `host=amax`, `backend=vulkan`)

| Metric | Legacy 3×3 PCF | PCSS `0.533°` (+ Far Heightfield) |
| :--- | ---: | ---: |
| Penumbra width at root (10%→90%, 54 m top-down / 72 m top-down) | 1.63 px / 1.50 px | **1.32 px** / **1.36 px** |
| Penumbra width at mid-shadow (22 m) | 1.53 px / 1.36 px | **2.53 px** / **1.81 px** |
| Penumbra width at tip (44 m) | 1.55 px / 0.98 px | **4.08 px** / **2.81 px** |
| Pillar scene frame time (480p steady-state, RTX 3090 Vulkan, v1) | 0.351 ms (`+0.025 ms` vs no-shadow) | **0.360 ms** (`+0.035 ms` vs no-shadow, `+0.009 ms` delta) |
| Mountain + 4-cascade frame time (480p steady-state, RTX 3090 Vulkan, v1) | 0.605 ms | **0.644 ms** (`+0.039 ms` delta) |

The timing values above are historical batch wall-time per frame (submission through queue completion), **not GPU timestamps**. The v2 batch even reversed the performance ordering; neither batch isolates GPU shadow cost. New probe output identifies GPU timestamp p50 separately.

Showcase camera 106 (`concept_castle`, light 1014) requires private showcase packs on the render-only `shadow-soft-trial` lane. The `shadow-soft` worktree stays pack-free for the 8-camera 0 px regression gate.
