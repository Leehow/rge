# Round 06 — water SSR + refraction (R-2)

| Axis | hero_alley | hero_castle | hero_lakeside |
|---|---|---|---|
| Silhouette / geometry | 3 | 4 | 4 |
| Materials | 5 | 5 | 5 |
| Lighting & shadow | 4 | 5 | 5 |
| Density | 4 | 6 | 4 |
| Atmosphere | 3 | 4 | 4 |
| Water | 5 (n/a) | 4 | 4 |
| **Total** | **24** | **28** | **26** |

Water now shows the river bed through shallows and reflects pier/lamp/trees near the camera, but
the absorption/scatter data makes it a saturated teal; the reference is a deep blue-grey with
strong, dark reflections of banks and sky. Next: art data for absorption/scatter and reflection
strength (data only), and the remaining gaps — real mountains + aerial perspective (R-3),
props/irregular buildings (R-4), low-key exposure for the alley (R-5a).
Timing for SSR is in `docs/research/renders/05-water-ssr/timing.json` (≈3–4 ms extra, measured
with another agf-client window holding the GPU at 100 %).
