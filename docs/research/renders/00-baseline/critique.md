# Round 00 — baseline (before Phase 0)

Captured 2026-11-24 with `agf scene-gate --out docs/research/renders/00-baseline` (release build,
2560×1440, standard_v1 4× MSAA, Apple M1 Max / Metal). Engine state: snapshot taken before any
Phase 0 change (backup at `code2-support/rge/records/rge-backup-20261124`); the only code change
in effect is the scene-gate tool itself and the de-duplicated world encoder, which renders the
same passes in the same order.

Reference: `docs/research/reference/target-reference.png` (scores 10 by definition).

## Scores (0–10, rubric in docs/12 §Scene quality gate)

| Axis | Score | Evidence |
|---|---|---|
| Silhouette / geometry detail | 2 | Trees are clustered spheres on a stick ("lollipops"); houses are perfect boxes; no clutter, sag or trim. |
| Materials | 2 | 128 px procedural noise, no mipmaps: moiré on roofs and castle walls, smeared plaster; cliff is a world-XZ projection that streaks into vertical smears (hero_castle, castle_high). |
| Lighting & shadow | 3 | Direct sun is plausible, but ambient is a flat two-colour hemisphere; no AO, no contact darkening; one 1024² shadow map over 140 m gives blurry, missing tree shadows. |
| Density | 2 | 96 trees, 32 rocks for 160 m²; meadows read as empty lawn plus sparse tufts. |
| Atmosphere | 3 | Sky gradient and clouds are acceptable; fog is a uniform blue-grey veil; terrain and models use two different fog functions; daytime saturation 1.10 on saturated albedo gives a toy look. |
| Water | 4 | Fresnel sky reflection and shore foam work; no object reflections; colour is a saturated cyan. |
| **Total** | **16 / 60** | |

## Top 3 defects

1. Trees: lollipop sphere canopies dominate every shot (hero_castle, overview).
2. Materials/terrain: low-res noise textures without mips; smeared cliff faces.
3. Lighting/atmosphere: flat ambient, coarse shadows, uniform haze and over-saturation.

## Performance (gate.json)

| Camera | Median frame | Best frame |
|---|---|---|
| overview_day | 11.6 ms | 11.0 ms |
| hero_lakeside | 11.0 ms | 8.6 ms |
| hero_alley | 4.8 ms | 3.8 ms |

Ablation marginals are noisy on this machine (±1 ms between runs, other GPU clients present).
The clearest signal: sky+terrain is the largest cost in the overview (≈5 ms) because the full-screen
sky (procedural mountains) is shaded under every pixel before terrain and models, and the procedural
terrain shader has no early-out. Skipping models makes frames *slower* (negative marginal) because
models occlude grass/water fragments drawn after them.
