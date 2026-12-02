# Round 01 — first Phase 0 pass

`agf scene-gate --out docs/research/renders/01-phase0-first` (release, 2560×1440, 4× MSAA,
Apple M1 Max / Metal). Same eight cameras as round 00.

Changes since round 00: full mip chains + 16× anisotropic sampling; scanned CC0 sets on plaster,
timber, stone, slate, thatch and bark (albedo graded at load into one palette); five scanned
terrain layers with height blending, de-tiling and triplanar rock (cliff smear gone);
380 skeleton trees (oak/birch, summer/autumn) with leaf-cluster cards, canopy occlusion, wind,
transmission and alpha-to-coverage, 2 LODs; 4×2048 cascaded shadows with texel snapping and
tent PCF; warm sun colour, single fog model with sun in-scatter (outdoor aerial fog off), AgX,
saturation ≤ 1.08 after AgX; sky drawn after opaque geometry.

## Scores (0–10)

| Axis | R00 | R01 | Evidence |
|---|---|---|---|
| Silhouette / geometry | 2 | 4 | Trees now read as trees with branch structure and broken canopy edges (overview, castle_high). Houses are still clean boxes; grass/reed tufts are flat ribbons (hero_lakeside). |
| Materials | 2 | 5 | Scanned plaster, timber, stone, slate and cobbles at correct physical scale; cliff is layered rock instead of streaks. Grass tufts and water are still untextured. |
| Lighting & shadow | 3 | 5 | Crisp leaf shadows on walls (hero_alley), contact-correct tree shadows on meadows. Still no AO: building bases and eaves float; ambient is flat. |
| Density | 2 | 5 | 380 trees fill the valley flanks; no props/clutter around houses, empty lanes. |
| Atmosphere | 3 | 5 | One fog for all surfaces, sun-coloured haze toward the sun (overview_golden); colours natural. Mountains are still a painted backdrop. |
| Water | 4 | 4 | Darker, less cyan; still only sky reflection, very bright at grazing angles (hero_lakeside). |
| **Total** | **16** | **28 / 60** | |

## Top 3 defects

1. Grass and reed tufts are flat, untextured, uniformly coloured ribbons that clash with the scanned
   ground (hero_lakeside, lakeside_high, village_high).
2. Water: grazing-angle sky reflection turns the near lake white-grey; no tree/castle reflections.
3. No ambient occlusion / contact darkening: buildings and props look pasted onto the terrain.

## Performance

| Camera | Median | Best |
|---|---|---|
| overview_day | 14.7 ms | 11.0 ms |
| hero_lakeside | 14.7 ms | 14.3 ms |
| hero_alley | 11.6 ms | 8.0 ms |

All under 16.6 ms but with little margin. Ablation marginals on this machine swing by several ms
between runs (other GPU clients, clock states) and some are negative, so only the consistent
signal is trusted: four shadow cascades of the full forest cost ≈ 3.4 ms in hero_lakeside. Round 02
adds per-cascade caster culling.
