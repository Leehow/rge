# Round 02

`agf scene-gate --out docs/research/renders/02-phase0-second`, same cameras and settings.

Changes since round 01: per-cascade shadow caster culling; meadow/barley tufts take their colour
from the scanned ground layer under them; contact occlusion baked into the terrain AO channel around
building footprints and under tree crowns; lower water reflection strength.

## Scores (0–10)

| Axis | R00 | R01 | R02 | Evidence |
|---|---|---|---|---|
| Silhouette / geometry | 2 | 4 | 4 | Unchanged geometry. |
| Materials | 2 | 5 | 6 | Grass tufts now belong to the ground (village_high, lakeside_high) instead of reading as a separate green layer. |
| Lighting & shadow | 3 | 5 | 5 | Darker ground at house bases and under trees is visible in village_high but subtle; walls themselves still have no AO. |
| Density | 2 | 5 | 5 | Unchanged. |
| Atmosphere | 3 | 5 | 5 | Unchanged. |
| Water | 4 | 4 | 4 | Slightly darker; the grazing near-lake in hero_lakeside is still a pale sky mirror without object reflections. |
| **Total** | **16** | **28** | **29 / 60** | |

## Top 3 defects

1. hero_castle: the autumn grove in front of the cliff hides the cliff and half the keep — the
   reference's "castle on a rock over water" read is lost (layout, not rendering).
2. Meadows lean olive-yellow after taking the scanned ground colour; the reference meadow is
   fresher green. Boulders still use the castle-wall stone instead of natural rock; too few rocks.
3. No clutter or wear around houses (empty lanes, perfect box walls) — Phase 1 content work, but
   cheap rock scatter can raise density now.

## Performance — measured under GPU contention

`ioreg` reported the GPU at 100 % device utilisation from another process (an unrelated
`rcl` build/render job from the chatrpgv5 tree) during this run, so these numbers are upper bounds
and very noisy:

| Camera | Median | Best | Samples (ms) |
|---|---|---|---|
| overview_day | 18.1 | 9.8 | 9.8 / 14.4 / 18.1 / 20.2 / 20.8 |
| hero_lakeside | 15.1 | 13.1 | 13.1 / 14.8 / 15.1 / 15.9 / 16.6 |
| hero_alley | 11.9 | 6.8 | 6.8 / 11.4 / 11.9 / 12.0 / 12.5 |

The best samples (least contention) are below round 01's best for overview and alley, and the
hero_lakeside shadow marginal fell from 3.4 ms to 2.2 ms with per-cascade culling.
