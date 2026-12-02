# Round 03 — Phase 0 result

`agf scene-gate --out docs/research/renders/03-phase0-third`, same cameras and settings.

Changes since round 02: a sightline corridor keeps trees out of the meadow→castle view (the
reference's "keep on bare rock" read); rocks raised from 32 to 120 (shore, cliff, sparse meadow) and
switched to the cliff scan; meadow grade greener; tree LOD0 trimmed to 320 cards and LOD1 from 24 m.

## Scores (0–10)

| Axis | R00 | R01 | R02 | R03 | Evidence |
|---|---|---|---|---|---|
| Silhouette / geometry | 2 | 4 | 4 | 5 | Branching trees, keep on a rocky outcrop with boulders (hero_castle, castle_high). Houses are still clean boxes. |
| Materials | 2 | 5 | 6 | 6 | Scanned surfaces everywhere except reed/grass ribbons, water and window glass. |
| Lighting & shadow | 3 | 5 | 5 | 5 | Cascaded leaf shadows, warm sun/cool sky, baked ground contact. No AO on walls/eaves, no bounce. |
| Density | 2 | 5 | 5 | 6 | 380 trees + 120 rocks; still no fences, carts, crops or clutter along lanes. |
| Atmosphere | 3 | 5 | 5 | 5 | Coherent haze with sun in-scatter; mountains are a painted backdrop. |
| Water | 4 | 4 | 4 | 4 | Sky-only reflection, pale at grazing angles. |
| **Total** | **16** | **28** | **29** | **31 / 60** | |

This is a clear step from "toy diorama" toward a textured, lit outdoor scene, but it is **not** UE5-level
and not yet the reference: the reference panels would score ~9–10 per axis. The remaining gap is
mostly content and global illumination (see below), not the direct-light core.

## Top 3 remaining defects (next phase)

1. Lighting depth: no AO (GTAO), no sky-derived ambient/IBL, no bounce — eaves, interiors of
   canopies and alleys are too evenly lit compared with the reference alley.
2. Water: needs screen-space/planar reflection and refraction; currently a sky mirror.
3. Geometry/content: box houses without trim, sag or clutter; reeds and grass are flat ribbons;
   mountains are not geometry. (Batch 2 covers terrain scale and real mountains.)

## Performance (gate.json) — GPU shared with another job

`ioreg` reported 100 % GPU utilisation from an unrelated process before and after the run.

| Camera | Median | Best |
|---|---|---|
| overview_day | 16.5 ms | 13.1 ms |
| hero_lakeside | 14.6 ms | 14.2 ms |
| hero_alley | 11.1 ms | 6.3 ms |

The overview median sits at the 16.6 ms budget under contention, so the 60 fps gate is **not
verified** for that view. The most stable signal across runs is the terrain shader (sky+terrain
marginal 3.5–5.1 ms in the wide views): up to five scanned layers × three maps with de-tiling. That
pass is the first optimisation target (layer weights texture + early-out, fewer de-tile samples at
distance). Shadow cost fell to 0.2–1.7 ms after per-cascade culling and LOD trimming.
