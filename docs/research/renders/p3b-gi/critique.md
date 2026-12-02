# P-3b — probe cascades on the merged realism-2 state, Tier A critique

Merged state: realism-2 at 7411324 (P-7 kits, P-8 trees) plus P-3b. Release, 2560×1440, 4× MSAA,
WGSL TAA 100 %, warm-up 16. Same binary for both columns: `gi-off/` = `--skip 256`, `gi-on/` =
GI enabled with default cascades (1 m / 4 m / 16 m; 81 920 probes; 128 rays; 3 bounces). The
side-by-side images also show the P-7 `after/` render, which is the current realism-2 reference
(31 / 37 / 34). Alley exposure is the P-7 value (−0.6 EV); the earlier P-3 +0.4 EV change was
reverted. P-7b lit windows were not on realism-2 yet: the only local lights in the bake are the
village lanterns (point lights) and existing emissive materials.

| Lighting & shadow | P-7 | GI on | What changed against the reference |
|---|---|---|---|
| hero_alley | 6 | 5 | The lane keeps its readable middle, but the vegetated slope on the left, the space under the trees and the foreground cart go almost black. The cloth shows banding from the per-normal sky visibility. There is no warm bounce: at 17:30 the sun barely reaches the lane, and the lanterns are too few and too weak to light the walls through the bake. Worse. |
| hero_castle | 5 | 6 | Tree canopies get interior shading and the cliff faces under the keep darken where the sky is blocked. The lit/unlit split reads closer to the reference. Better. |
| hero_lakeside | 5 | 4 | The cottage fronts under the deep thatch eaves and the reeds lose most of their fill light, so the houses read as dark blocks against the bright lawn. Worse. |

Totals with GI on would be 30 / 38 / 33 (P-7: 31 / 37 / 34). Net worse on two of three heroes,
so the world files keep `"gi": {"enabled": false}`.

Why darker: with probes, the ambient is the sky that is actually visible. In this village that is a
quarter to half of the sky (houses, eaves, trees), and the bounce that should replace it needs
light sources the scene lacks at dusk (lit windows). The physics is plausible; the picture is not
better. Re-score once P-7b's windows and spill lights are in.

Thin-wall leak and energy oracles pass (`tests/gi_gpu.rs`); costs: `p3b-cost.json` (quiet-GPU
window).
