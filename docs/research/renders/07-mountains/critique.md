# Round 07 — world file, real mountains, aerial perspective (R-3)

Built with `agf scene-gate --world examples/worlds/rivervale.world.json` (2560×1440, 4×MSAA,
release). Same cameras as round 06 (moved into the world file); the village itself is the
`builtin:rivervale-village` patch, so only the surroundings changed: a 2 km generated near field
around the village, a 32 km far ring with ridged mountains rising from 4 km to full height at
11 km (peaks ≈2.2 km, snow above ≈1 km), water below the water level outside the village, and
aerial perspective (Rayleigh ×1.4, Mie 0.08/km) whose in-scatter colour comes from the sky
preset. The sky shader's painted mountain ring is off (far ring present).

| Axis | hero_alley | hero_castle | hero_lakeside |
|---|---|---|---|
| Silhouette / geometry | 3 | 5 | 4 |
| Materials | 5 | 5 | 5 |
| Lighting & shadow | 4 | 5 | 5 |
| Density | 4 | 6 | 4 |
| Atmosphere | 3 | 6 | 5 |
| Water | 5 (n/a) | 4 | 4 |
| **Total** | **24** | **31** | **27** |

- hero_castle: the keep now stands in front of a geometric, hazed, snow-capped range with sky
  above it instead of a painted band; distance reads through blue-grey haze and lost contrast.
  Remaining gap to the reference: the mountains are a uniform saw-tooth ridge line (one ridged
  noise layer; no big massif shapes or valleys leading the eye), rock reads slightly mauve
  through the haze (warm scan albedo + Rayleigh extinction of green), snow is thin specks rather
  than large snowfields, and the mid-ground (1–3 km) is lumpy green hills with grass texture.
- hero_lakeside: snow peaks appear between the trees and over the bridge; most of the range is
  hidden by the village trees (camera unchanged).
- hero_alley: unchanged (no sky in frame) — expected.

Top three next (cheapest, largest gain): mountain shape data (a low-frequency massif layer plus
ridges, snow line/slope so faces hold snow), a grey rock tint / dedicated far rock material for
the chunked terrain, and distance-dependent desaturation of grass on the far ring.

Different-theme check: `monastery/` (engine gaps listed in docs/research/world-requirements-2026-11-24.md
"R-3 交接"): alpine terrain, far-ring mountains, snow and aerial perspective work from data;
no buildings, trees, roads or boulders because scatter/roads/settlements do not exist yet.
