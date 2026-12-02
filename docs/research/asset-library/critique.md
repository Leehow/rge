# A-LIB: ready-made vegetation through the resolution order (Tier A score, against target-reference.png)

Evidence (all under this directory):
- `species-sheet.jpg/.json`: rows 1–4 are the growth-rule presets (oak, birch, pine, autumn_broadleaf). Rows 5–12 are scanned imports from `pack:vegetation@0.1.0`: tree_small_02, island_tree_01, island_tree_02, pine_tree_01, fir_tree_01, fir_sapling_medium, pine_sapling_small, fir_sapling. Setup: mid-grey ground disc (albedo 0.18), day sun + sky, fixed exposure, 4x MSAA. Columns 1–4 are LOD0 turned 0/90/180/270°; columns 5–8 are LOD0, LOD1, LOD2 and the impostor from one camera.
- `before/`, `after/`, `side-by-side-hero_{alley,castle,lakeside}.jpg`: `agf scene-gate --world … --only hero_alley,hero_castle,hero_lakeside`, release binary at the merge of claude/realism-2 6d15a9d.
  - Before: the rivervale world file alone. That means the default policy and no project assets (growth-rule trees, bundled scans, recipes).
  - After: the same world file inside its project, which adds `rivervale.asset-policy.json`, `assets.lock.json` → `pack:vegetation@0.1.0` and 6 prop imports. The scene file was not edited; only the policy and the lockfile differ.
- `cost.json`: frame cost by ablation, with the GPU-utilisation log.
- `monastery/`: theme check on snow-monastery. No policy file there, so the default order applies.
- `gaps.json`: what the medieval village still lacks (request specs, nothing generated).
- `policies/procedural-trees.json`: an ablation policy that keeps every tree role procedural.

## What the resolution did

The build report (`after/gate.json` → `world.asset_resolution`) records each decision:
- Summer-oak slot (`tree:oak`): rivervale's policy accepts `tree:broadleaf`, so island_tree_01, island_tree_02 and tree_small_02 come from the pack, scaled to the oak preset height (`match_height`).
- Shore-pine slot (`tree:pine`): pine_tree_01, an exact match.
- Birch and autumn maple: no scanned equivalent, so the growth-rule presets are used. The `missing:` advice says what such an asset must satisfy.
- Weeds/undergrowth (`prop:weed` with `also: ground:flower`): bundled nettles plus pack weed_plant_02, dandelion, celandine, periwinkle and sorrel.
- Fern rules: moss is added.
- Deadwood and wall stones: pack stump, log, branches and pebbles join the bundled scans.
- Meadow grass and reeds: tuft generator. There is no imported `ground:meadow`/`ground:reed`.

The procedural presets stay as the fallback for every tree role. On the sheet they read as round balls next to the scans, so the scans win wherever the policy allows.

## Scores (rubric from `renders/p7-kits/critique.md`; only the axes vegetation can move are rescored)

| Axis | hero_alley | hero_castle | hero_lakeside |
|---|---|---|---|
| Silhouette / geometry | 5 | 7 | 7 → 8 |
| Materials | 5 | 7 | 6 |
| Lighting & shadow | 6 | 5 | 5 |
| Density | 6 | 7 | 5 |
| Atmosphere | 4 | 6 | 5 |
| Water | 5 (n/a) | 5 | 6 |
| **Total** | **31 → 31** | **37 → 37** | **34 → 35** |

- **Lakeside**: the large tree over the jetty now has a scanned trunk and limbs, with gnarled branching visible through the crown. That is closer to the reference's real trees than the procedural ball, so silhouette +1. The crown reads duller and a little see-through next to the lush procedural oak, so density stays 5.
- **Castle**: the shore pines on the right are scanned, darker and more irregular. They are a small part of a frame dominated by procedural autumn maples (there is no scanned maple), so no axis changes.
- **Alley**: the trees behind the smithy are dark silhouettes at dusk. The swap is visible on close inspection, not in the score.

Honest limits:
- No CC0 scan exists for oak, birch or autumn maple; the broadleaf stand-ins are coastal and African species.
- The scanned pine is naturally sparse. Even after coverage matching it is more see-through than the reference's dense firs.
- A world's species palette or colour overrides (e.g. snow-monastery's `alpine-pine` palette) do not recolour a scanned tree.

## Cost (upper bounds; the GPU was shared, 0–42% busy at each start)

| Camera | Frame median before → after (ms) | Tree marginal before → after (ms) |
|---|---|---|
| hero_alley | 28.3 → 28.5 | 8.4 → 3.5 |
| hero_castle | 27.0 → 27.7 | 4.5 → 4.0 |
| hero_lakeside | 30.7 → 31.9 | 5.3 → 5.2 |

- Scanned LOD0 runs 30–48k triangles, against 16–44k for the growth trees.
- The LOD1 band (45–70 m) dominates these cameras. The imported LOD1 (7–12k tris, crossed cards) is comparable to the growth trees, and the frame totals are within noise.
- The large drop in the alley tree marginal is mostly measurement noise (best-frame 22.1 → 20.9 ms).

## Monastery theme check

`alpine-pine` and `timberline-pine` resolve `tree:pine` to the scanned pine with no policy file. They read as dark natural conifers on the alpine slopes. The species' green palette override is not applied to the scan (limit above).

## Foliage density follow-up (coordinator note on rows 8–10)

First pass: one card per cluster, soft alpha edges. Conifers read skeletal: each card showed one twig fragment edge-on, and partial-coverage texels died at the 0.5 alpha test.

Second pass (this sheet):
- Crossed pairs at every level.
- Cards scaled so that prototype coverage × card area matches the cluster's projected leaf area.
- Any covered subsample makes an atlas texel opaque.

Remaining thinning at distance comes from the renderer's mip chain, which does not preserve alpha coverage. That was already logged in R-6 as render-side work (`mips.rs`), not importer work.
