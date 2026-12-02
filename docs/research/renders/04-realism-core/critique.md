# Round 04 — realism core part 1 (prepass, GTAO, contact shadows, sky IBL)

Tier A critique, reference panels side by side: `vs-reference.jpg` (left = reference, right = engine).
Gate for this batch: each hero shot ≥ 42/60.

| Axis | hero_alley | hero_castle | hero_lakeside |
|---|---|---|---|
| Silhouette / geometry | 3 — clean box walls, straight eaves, no sag/overhang irregularity | 4 — keep on rock reads, but toy-scale towers and a dome-shaped hill | 4 — cottages read, reeds are flat ribbons |
| Materials | 5 — scanned plaster/timber/stone, but uniform and clean (no grime, wetness, moss) | 5 | 5 |
| Lighting & shadow | 5 — AO now under eaves and at bases, but the shot is evenly lit; the reference is ~80 % dark indirect with one warm key | 5 | 5 |
| Density | 3 — almost no props; the reference has cloth, pots, cart, planks, benches, hay | 5 | 4 |
| Atmosphere | 3 — no depth haze or light falloff in the alley | 3 — no lake/valley depth, no real mountains in this view | 4 |
| Water | 5 (n/a, neutral) | 2 — reference is an aerial over a lake; our camera has no water | 3 — sky mirror, no reflections of houses/trees, flat colour |
| **Total** | **24 / 60** | **24 / 60** | **25 / 60** |

All three are far below the 42 gate. The renderer improvements are real (AO and contact shadows
visibly ground buildings; IBL tints shadowed sides) but the remaining gap is dominated by:

1. **Framing does not match the reference panels** (castle is an aerial over a lake with snow
   peaks; lakeside is a calm-water eye-level shot with reflections; alley is a dark close-up).
   Cameras are data: re-frame them first so scores measure rendering, not composition.
2. **Content capability**: props/clutter scatter, irregular buildings (sag, overhangs, timber
   variation, moss/thatch thickness), cloth — the alley cannot pass without them.
3. **Water reflection/refraction (SSR + planar fallback)** for the lakeside and castle shots.
4. **Real mountains in the village world** (use the chunked far ring from a world file) and
   aerial perspective for the castle shot.
5. Exposure/grading per shot (alley needs a low-key grade), TAA.

Performance: GPU was at 100 % from another client during both timing runs (see `gate-timing.json`);
prepass + GTAO + contact shadows cost ≈ 2.8–3.1 ms consistently in the hero views. 60 fps not verified.
