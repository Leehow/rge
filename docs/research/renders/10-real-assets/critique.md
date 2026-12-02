# Round 10 — real captured assets as the default path (R-6)

Built with `agf scene-gate --world examples/worlds/rivervale.world.json --profile-frames 0`
(2560×1440, 4×MSAA, release; same cameras as round 08). `vs-reference.jpg`: reference panel
left, this round right. Scores are against the reference panel only; objects that still read
stylised earn nothing, however many there are.

What changed in the frame:

- 25 CC0 photoscanned Poly Haven models (glTF, 1k textures) imported through
  `agf_assets::model` and the new hash-locked model library: rock faces, mountainside, boulder,
  mossy rock sets (13 pieces), stone, stump, dead log, shrubs (9), ferns (4), nettles (6),
  wine barrel and two barrels from a set, two crates, bucket, bench, step ladder, wicker basket,
  jug, ceramic pot, stone fire pit. Scatter rules that select by tag now take the scans; recipe
  props remain only for tags no scan covers (hay, firewood, planks, sacks, carts, cloth, fences,
  well). The 120 hand-placed shore/cliff rocks of the builtin village are scans too.
- Grass: scanned blade/seed-head atlases (ambientCG Foliage006/002) composited into tuft cards
  (colour, opacity, rotated normals), 6 303 meadow tufts and 404 shore reed tufts; the flat GPU
  reed ribbons are gone and the GPU meadow blades are cut to a 14 000-blade undercoat.
- Trees: leaf cards follow the branch skeleton (2/3 rooted on twigs, up along the branch),
  820 smaller cards at LOD0, scanned atlas normals composited into the card normal maps.
- Castle: `patches[].relief` lifts the plateau 5.5 m and steepens the upper face; scanned rock
  faces, boulders and mossy rocks are scattered on the slopes around it (tilted to the slope).
- Cloth: hanging laundry is a draped sheet (catenary sag, vertical folds deepening to the hem,
  wrinkles, double-sided) instead of flat boxes.
- 7 556 scatter instances; world build 5.2 s.

| Axis | hero_alley | hero_castle | hero_lakeside |
|---|---|---|---|
| Silhouette / geometry | 5 | 6 | 5 |
| Materials | 5 | 6 | 5 |
| Lighting & shadow | 4 | 5 | 5 |
| Density | 6 | 6 | 4 |
| Atmosphere | 3 | 6 | 5 |
| Water | 5 (n/a) | 5 | 6 |
| **Total** | **28** | **34** | **30** |

(Round 08: 27 / 32 / 29.)

- **hero_alley (28).** Silhouette +1: the laundry now hangs in real folds and reads as cloth, as
  in the reference. The scanned bench, crate, barrel and pot by the door read as real objects, but
  they are small in frame; what dominates is unchanged and still stylised — the hand-placed
  generated cart in the foreground (no CC0 cart exists), the clean plaster-and-timber facade,
  the regular cobbles. The reference's materials are grime, wet stone, broken boards; ours stay
  clean (no decals this round). Lighting is still warm and bright where the reference is dark.
- **hero_castle (34).** Silhouette and materials +1 each: scanned layered rock faces now stand
  on the west side of the castle hill and scanned boulders line the shore and the hill top; they
  have the strata, lichen and broken edges of the reference's cliff. The face directly under the
  castle is still a smooth terrain dome (rocks there were mostly rejected by the trees and
  rocks the builtin patch already places), so the castle still sits on a hill rather than on a
  sheer rock face over the water, and the castle itself is the generated keep with flat red
  banners. The autumn trees remain blobby at this distance (LOD1 cards).
- **hero_lakeside (30).** Silhouette +1: the bright green flat reed ribbons that were the most
  synthetic element of the frame are replaced by scanned-blade tufts with seed heads; the shore
  reads as grass. The houses are unchanged generated massing (no CC0 thatched cottage or timber
  house), the near-camera rock at the left edge is a scan but crops badly, and the reference's
  wide sand beach with large rocks is not there. Density stays 4: the tufts are sparse along the
  waterline.

Not scored here: decals (wet bands, wear, drips), the dark/wet alley grade, and the castle
geometry itself — the remaining gap is mostly whole buildings and the cart, which CC0 libraries
do not supply (see `docs/research/world-requirements-2026-11-24.md` “R-6 交接”).

Different-theme check (`monastery/`): the same data path with `boulders` switched from the recipe
asset to `tags: ["boulder", "rubble"]` — 3 001 scanned boulders and mossy rocks (14 variants)
and 4 423 pines. The rocks read as rocks but are small at these distances; settlements, roads
and the monastery buildings are still unbuilt (diagnostics in `monastery/gate.json`).

Frame time not measured (`--profile-frames 0`).
