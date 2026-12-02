# Round 08 — prop library, rule scatter, weathered buildings, water re-grade (R-4a + R-4b data)

Built with `agf scene-gate --world examples/worlds/rivervale.world.json --profile-frames 0`
(2560×1440, 4×MSAA, release). Same cameras as round 07. New in the frame:

- Clutter from six `scatter[]` rules in the world file (no village code): door anchors (pots,
  jugs, buckets, sacks in clusters of 3), wall anchors (barrels, crates, firewood, hay, plank
  piles, leaning planks; up to 3 carts; benches up to 2.6 m out into the lane), `under_eave`
  cloth on wall poles at 2.35 m, and fences every 2.04 m along the windmill lane
  (`road_edge`). 85 instances; props come from `assets/props/manifest.json` (19 hash-locked
  recipes; linen and hessian are new CC0 scans).
- Weathered building style per house (`buildings[].style`: sag, lean, timber jitter/count,
  overhang, ragged thatch, moss) from R-4b.
- Water: `water` section (deep blue-grey, stronger absorption, reflection 0.92, calmer waves).

| Axis | hero_alley | hero_castle | hero_lakeside |
|---|---|---|---|
| Silhouette / geometry | 4 | 5 | 4 |
| Materials | 5 | 5 | 5 |
| Lighting & shadow | 4 | 5 | 5 |
| Density | 6 | 6 | 4 |
| Atmosphere | 3 | 6 | 5 |
| Water | 5 (n/a) | 5 | 6 |
| **Total** | **27** | **32** | **29** |

- hero_alley (24 → 27): the wall now carries cloth, sacks, a bench in the lane and a barrel
  behind the cart; it reads as lived-in. Still far from the reference: our props are clean
  and new (no dirt, wear decals or broken pieces), the cloth is flat boxes with no folds, the
  lighting is warm and bright instead of the reference's dark, wet, dim alley, and the
  hand-placed cart in the foreground still dominates.
- hero_castle (31 → 32): darker, bluer river; little else changed in this view.
- hero_lakeside (27 → 29): the lake is blue-grey with clear reflections of houses, trees and
  windows instead of turquoise see-through water; reflections are still crisper than the
  reference (SSR on a near-mirror), shore props are hidden by the reeds.

Iterations on the alley (hero_alley): 1) first pass — props only on one side of the door, no
cloth in view; 2) door clutter 30 → 45, wall clutter 9 → 16 /100 m², benches allowed 2.2 m
into the lane, eave cloth 5 → 14; 3) sack recipe from sphere (read as gourds) to a lathe bag,
eave cloth 14 → 26 so the smithy front carries a cloth line.

Different-theme check (`monastery/`): the same engine with only data — 4423 pines
(`generator: tree, species: pine` → new `TreeKind::Conifer`, LeafSet019 needle atlas, 3 LODs,
culled beyond 800 m) and 2994 boulders (`asset: rock-boulder-01` from the prop library) on the
meadow/scree layers. Pines read as conifers but are dark and thin against the evening sun;
boulders are small at these distances. Settlements, roads-as-terrain and the monastery
buildings remain unbuilt (diagnostics in `monastery/gate.json`).

Frame time was not measured this round (`--profile-frames 0`; the user's agf-client window was
using the GPU).
