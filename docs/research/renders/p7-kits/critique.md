# Round P-7: modular building kits (Tier A score, against target-reference.png)

Evidence:
- Before/after side-by-sides: `side-by-side-hero_{alley,castle,lakeside}.jpg`
- Hero captures: `before/`, `after/`
- Kit contact sheet: `kit-sheet.jpg` and `kit-sheet.json`
- Monastery theme swap: `monastery/`
- Cost table: `p7-cost.json`

Before is the legacy preset houses and castle on the same binary, rendered from the original world file. After assembles the same object ids from `assets/kits` via `buildings[].kit` + `form`. External asset sources stay declined by the owner (2026-11-24 23:49Z), so every gain here comes from the engine's generator. Only the two axes this ticket owns are rescored; the other four keep the P-8 values. Re-scoring them would be noise.

| Axis | hero_alley | hero_castle | hero_lakeside |
|---|---|---|---|
| Silhouette / geometry | 4 → 5 | 7 → 7 | 6 → 7 |
| Materials | 5 → 5 | 6 → 7 | 5 → 6 |
| Lighting & shadow | 6 | 5 | 5 |
| Density | 6 | 7 | 5 |
| Atmosphere | 4 | 6 | 5 |
| Water | 5 (n/a) | 5 | 6 |
| **Total** | **30 → 31** | **36 → 37** | **32 → 34** |

## Alley (smithy front, about 6 m away)

**What improved.** Close up, the wall now has real depth:
- Members stand 5 cm proud of daub panels, and the panel edges roll back unevenly into the members.
- The leaded window sits about 10 cm deep inside its jambs.
- The plank door has battens and iron straps.
- The plinth is individual rounded stones with recessed mortar, and two stone steps lead to the threshold.
- Projecting jetty joists cast shadows under the upper floor.

**Still not the reference.**
- The reference is a dark, soot-stained, sagging timber house. Ours is clean and regular.
- The timber reads as one dark brown with no checking or splits.
- The plaster is still too bright and flat (no grime: D-1/P-2 decals).
- The heavy carved bressumer, corbels and cut-out shutters are missing.
- From this camera the gable and upper floor are mostly out of frame.

Silhouette +1. Materials unchanged: the scans are the same, and only the per-piece UV variation and stone joints are new.

## Castle (about 45 m)

**What improved.**
- Coursed ashlar with mortar joints, corbel-table parapets and crenellations.
- Drum towers with slate cones, plus crenellated rear towers and curtain walls with a gate.
- All of it is driven by the world file's `form` (footprint, bailey, four towers).
- Stone reads as real blocks instead of a single stretched texture, so materials +1.

**Weaker than before or still missing.**
- The legacy model had more ornament: lancet windows, a gatehouse arch, gilded finials.
- The kit castle is chunkier and more uniform, and the slate cones look plain.
- The reference has a tall square keep with banners and a long curtain wall on a cliff. The silhouette is comparable but not closer.

Silhouette stays 7.

## Lakeside (cottages about 20–25 m)

**What improved.**
- Thick, layered thatch with a ragged eave fringe, ridge roll and scalloped ridge cap.
- Whitewashed daub between light framing, and a rounded fieldstone plinth.
- These now read as the reference's thatched cottages; the old slate-roofed boxes did not.

**Still not the reference.**
- The thatch is still too dark and too regular. Courses step evenly, and there is no sagging or moss streaking.
- Several warm lit windows of the old version are gone, so the scene reads less lived-in.

Silhouette +1, materials +1.

## Theme swap

`snow-monastery.world.json` now builds nine monastery buildings (hall, tower and prayer house) along the pilgrim path from the `monastery` kit. The world file only gained data: `buildings[]` with kit and form, the settlement centre, setback and seed, and one camera. No engine code is specific to it.

Open issues:
- Buildings on steep slopes bury their uphill side, because the terrain is not graded under the footprint (see the P-7 handoff).

## Cost (`p7-cost.json`)

Setup:
- One binary renders both variants: the kits world and the legacy world (original world file).
- 10 alternating scene-gate runs at 2560×1440 with 4× MSAA, 3 rounds of 60 frames each.
- The ablation removes the 7 building objects.
- Another client kept the GPU at 96–100 % before 6 of the 10 runs, so every number below is an upper bound.

| Hero | Best frame, kits | Best frame, legacy | Building marginal, kits (median over runs) | Building marginal, legacy |
|---|---|---|---|---|
| alley | 22.6 ms | 18.4 ms | 0.9 ms | 2.8 ms |
| castle (runs 4–5 only) | 37.2 ms | 40.0 ms | 4.5 ms | 2.2 ms |
| lakeside | 29.5 ms | 26.7 ms | 6.6 ms | 0.2 ms |

Reading:
- Alley and castle are within the noise.
- Lakeside is consistently worse with kits: the per-run building marginal is 2.5–7.2 ms, against −0.4–2.9 ms for legacy. This is likely real: the three thatched cottages are drawn at LOD0 (28–31 k triangles each, layered thatch) at 20–25 m.
- The frame time did not get faster.

Triangle counts by LOD (`triangles_per_lod`):

| Building | LOD0 | LOD1 / LOD2 |
|---|---|---|
| castle | ~224 k | ~14 k |
| timber house | ~57 k | ~4.3 k / 4.1 k |
| cottage | ~30 k | ~1.6 k |

Next steps:
- Move the cottage LOD0 switch to about 25 m, or thin the thatch layers per distance.
- Shadow cascades should use LOD1.

## Integrator review (Tier A, 2026-11-25)

I accept the scores (31 / 37 / 34) with these regressions noted:
- **Lit windows lost.** The legacy houses had warm emissive window glass, the kit openings do not. The
  reference alley and the lakeside both read largely through warm lit windows, so this is a visible loss of mood
  in hero_alley and hero_lakeside. Follow-up: the kit `opening` gets a glass material with an interior-light
  term (emissive strength/colour and a fake interior parallax as data, per building or per window seed).
- **Castle reads plainer.** The red banners survive, but the windows, gate arch and finials are gone. Follow-up:
  arches (door, gate, window) and carved trim as kit piece types.
- **Cost.** hero_lakeside is about 3–6 ms heavier because three thatched cottages are LOD0 at 20–25 m.
  Follow-up in the frame-time ticket: a near/LOD1 switch at about 25 m and LOD1 in shadow cascades.
