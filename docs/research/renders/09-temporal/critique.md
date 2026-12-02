# Round 09 — temporal resolve/upscale (R-5a), auto exposure, per-shot LUTs

Built with the release `agf` from commit 5aacb9b (isolated worktree):

    agf scene-gate --world examples/worlds/rivervale.world.json --out docs/research/renders/09-temporal \
        --temporal wgsl --profile-frames 60 --profile-cams hero_alley,hero_lakeside
    ... --out docs/research/renders/09-temporal/scale67 --temporal wgsl --render-scale 67

2560×1440, 4×MSAA, 32 warm-up frames per shot (history reset per shot, static time), sharpen
0.35. New in the data: `hero_alley` uses `examples/luts/dusk_alley.cube` and −0.6 EV, the other
hero shots `neutral_day.cube`; new camera `windmill_lane` for the motion checks. Auto exposure
was not enabled for this round (the presets are hand-exposed; it is covered by GPU tests).

Files: 9 shots per round (`./`, `scale67/`), `vs-reference.jpg` (both rounds),
`crops-native-vs-67.jpg` (4×MSAA without temporal | TAA 100 % | TAAU 67 %), `metrics.json`
(SSIM / ΔE against a 2× supersampled render of the same shots), `strip-windmill_lane.jpg` and
`strip-hero_lakeside.jpg` (+ `.json`: 8 frames at 30 Hz with sails turning and wind on grass and
leaves; rows no temporal / TAA 100 % / TAAU 67 % / 1× hashed TAAU 67 %), `frame-times.json`,
`adr-msaa/` (gate.json of the 4× no-temporal and 1× hashed runs used for ADR-019).

| Axis | hero_alley | hero_castle | hero_lakeside |
|---|---|---|---|
| Silhouette / geometry | 4 | 5 | 4 |
| Materials | 5 | 5 | 5 |
| Lighting & shadow | 5 | 5 | 5 |
| Density | 6 | 6 | 4 |
| Atmosphere | 5 | 6 | 5 |
| Water | 5 (n/a) | 5 | 6 |
| **Total** | **30** | **32** | **29** |

- hero_alley (27 → 30): the dusk grade makes it low-key and amber like the reference panel
  (dark foreground cart, lit windows carry the frame). Still: clean props, flat cloth, no wet
  ground; the foreground cart is now nearly black and loses its shape.
- hero_castle (32): edges of spires, crenellations and the autumn canopy are calmer; no
  composition or content change.
- hero_lakeside (29): the water's per-pixel sparkle noise is mostly resolved; foliage edges
  stable. Content unchanged.

67 % vs native: SSIM against the supersampled reference 0.958/0.890/0.870 (TAAU 67 %) vs
0.973/0.932/0.917 (TAA 100 %) and 0.974/0.925/0.888 (4×MSAA without temporal). At full size
67 % is visibly softer on fine texture (cobbles, stone, thatch); silhouettes, roof edges and
water hold up (crop sheet). Ghosting: in the strips no trail is visible on sails or grass; the
per-frame mean difference to the no-temporal frames stays flat over 8 frames (windmill region
TAA 2.5–2.7, TAAU 3.6–3.9; lakeside 5.2–5.8 / 7.2–7.5 in 8-bit units), i.e. it does not grow
with motion. There are no per-object motion vectors; fast animated objects rely on the clip.

Frame time (best of 15 samples, GPU shared, see `frame-times.json`): hero_alley 21.4 → 13.3 ms,
hero_lakeside 33.5 → 21.6 ms (TAA 100 % → TAAU 67 %).
