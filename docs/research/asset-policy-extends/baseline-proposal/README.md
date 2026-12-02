# Castle-dragon: asset-policy inheritance baseline proposal

> 历史提案：Castle-dragon 不冻结本页的扫描 oak 版本。见 [oak 诊断与修订基线提案](../../renders/asset-policy-extends/oak-check/README.md)、[显式固定 oak 后的 640×480 提案（006，已取代）](../../renders/asset-policy-extends/oak-pinned-006/README.md) 以及最新 [清空环境变量的正式门禁基线提案（`fc5fde18`，1280×720 4× MSAA）](../../renders/asset-policy-extends/cleared-env-fc5fde18/README.md)。

**Proposed, not accepted.** The paired captures isolate the inheritance slice as the
only runtime source change and show three changed role selections:
`tree:oak`, `prop:fern`, and `prop:weed`. The observed image regions are consistent
with those selections and their downstream effects. This is not a per-pixel
role-ID proof or a qualified private-pack visual review. Do not replace the
baseline until INTEG has reviewed the proposal and closed the evidence gaps below.

## Capture identity and controls

- leehowpc, RTX 5080, DX12, release, optimized standard_v1 with 4× MSAA,
  1280×720 lossless RGB comparison. Camera poses, projection, light, grade,
  skip masks and auto-exposure **settings** agree across the two castle gates.
  The measured auto-exposure **result** differs on one camera.
- Base: job `20261127-222057-37139-integ-a3-pre-523e42`, exit 0. The job's
  checked-out commit is `ac13bff1` with pending changes; its stamped tree
  `a9d5f94a66b528223e940f229b4d7dfc04561736` differs from `0e4867d3`
  only in one line of `docs/progress.md`, not in any runtime input.
- Candidate: job `20261127-233933-92978-integ-ape-pre-71890a`, exit 0;
  `0e4867d3` plus `53a59186` as uncommitted merge tree
  `793b9778cbbdf62b29503c04d3bc46641e804cc4`. Comparing the stamped Git
  trees shows only the inheritance changes (six Rust files) and docs:
  no world, camera, shader, Cargo, or tracked asset changes.
- First candidate job `20261127-225955-6448-integ-ape-pre-71890a`, exit 1,
  has the same tree stamp and preserved PNGs for just two castle cameras;
  those two are pixel-identical to the retry. Determinism across two runs
  was **not** independently verified for `dragon_chase` or `road_lookup`.
  All four Rivervale PNGs survived the first job and match the base at **0
  changed pixels** each; its 48 chosen role rows also agree.
- Desk evidence directory key: `ape-pre-0e4867d3`. Castle input sides are
  `base/castle-dragon` and `cand2/castle-dragon`; first candidate and
  Rivervale control use `cand/`. The raw outputs for the two primary castle
  jobs are named `runs/a3pre/castle-dragon` and `runs/apepre2/castle-dragon`
  in their LPC work directories.

## Role changes (applies independently to all four camera comparisons)

The gate writes one resolved world table for all shots, not a per-camera
visibility table. Both sides have the same 48 `(role, context)` keys.
Castle-dragon has no dedicated policy in either tree; the new loader follows
its `extends` to Rivervale and replaces the default policy with
`rivervale.asset-policy.json`. This adds the CC0 license allow-list,
the oak alternative, and two additive variant sets.

| Changed role | Before → after | Affected resolution contexts |
| --- | --- | --- |
| `tree:oak` | Procedural `oak` → scanned `tree:broadleaf`: `island_tree_01`, `island_tree_02`, `tree_small_02` | 8: summer and autumn patch slots; `framing-oak`; forest `summer-oak`, `autumn-maple`, `autumn-amber`; both hillside oak scatter rules |
| `prop:fern` | Scanned `scan-fern-02a` through `scan-fern-02d` → same plus `ground:moss` asset `moss_01` | 3: `crag-ledge-shrubs`, `meadow-undergrowth`, `wall-undergrowth` |
| `prop:weed` | Scanned `weed_plant_02` and six nettle variants → same plus `ground:flower` assets `celandine_01`, `dandelion_01`, `periwinkle_plant`, `shrub_sorrel_01` | 2: `meadow-undergrowth`, `wall-undergrowth` |

Another 14 rows change only their missing/skipped explanations, not the
selected source, role, order, or model. The apparent autumn exceptions are
explained by Rivervale's summer aliases of `autumn-maple` and `autumn-amber`
to `summer-oak`: the resolver maps the seasonal species to a preset before
selecting a role. The world table records `framing-oak` for `hero_castle`,
not for the four selected cameras, and both hillside rules have **0 → 0**
instances; these entries are not evidence of visible silhouettes in
these shots. See [full decision and scatter deltas](measurements.json).

## Camera review

The panels use the same captures and framing on each side. The heatmap uses
the maximum absolute RGB channel delta per 2×2 source block; black is identical,
magenta is 1–4, and warm colors are ≥5. Counts use the original unmasked pixels.
The visible architectural subject is not hidden by foreground vegetation; these
are fixed gate views of the castle, not a dragon framing review.

| Camera / reviewed sheet | Changed / 921,600 | Delta ≥5 | Exposure factor (before → after) | Visible change and role attribution |
| --- | ---: | ---: | --- | --- |
| [castle_road](castle_road.jpg) | 56,023 (6.08%) | 53,424 | 0.377393 → 0.377393 | Castle facade remains clear; the left and bottom-left tree masses change (`tree:oak`), with tiny background/ground-cover specks consistent with the fern/weed scatter and occlusion changes. |
| [dragon_chase](dragon_chase.jpg) | 305,614 (33.16%) | 270,783 | 0.533715 → 0.533715 | From above, the keep and courtyard stay readable; the changes wrap around the castle in foreground crowns and the far slope (`tree:oak`), with smaller undergrowth/exposed-ground changes consistent with fern/weed and altered tree coverage. |
| [dragon_orbit](dragon_orbit.jpg) | 912,692 (99.03%) | 97,899 | 0.386851 → 0.395932 | The main towers remain clear; strong changes follow the left tree line and hills (`tree:oak`/forest canopy), while even tower and sky pixels shift slightly with scene-wide exposure (638,282 pixels differ by exactly 1). |
| [road_lookup](road_lookup.jpg) | 52,487 (5.70%) | 49,366 | 0.377393 → 0.377393 | The towers and skyline remain clear; differences are chiefly in the left foliage and lower-left foreground tree (`tree:oak`), with small ground specks consistent with scatter changes. |

### Why regions can extend beyond the selected models

1. **Trees affect forest appearance beyond their near silhouettes.** The
   forest builder uses the same selected species for LOD meshes, impostors
   and distant canopy tiles; gate forest density masks/rings match, but its
   species, impostor statistics, and canopy statistics change. Different
   silhouettes also uncover background or change shadowing.
2. **More variants affect placement and color of later rules.** Fern and
   weed are resolved into weighted variants with model-derived footprints.
   Rules share occupancy and the tint seed uses the preceding group count.
   Scatter grows from 7,033 to 7,192 instances: direct affected rules are
   `crag-ledge-shrubs` 69→78, `meadow-undergrowth` 563→647 and
   `wall-undergrowth` 94→113; subsequent rules with unchanged selection
   have count changes for meadow grass 5541→5583, reeds 450→455,
   lakeside willows 0→1 and wall-base stones 40→39. These are not new
   selections for grass, reed, willow, or stone.
3. **Orbit brightness is not a material/geometry swap.** The post-process
   multiplies the frame by the exposure result derived from the HDR
   luminance histogram. In orbit the measured average falls from 0.191167
   to 0.186782 and the common key stays at 0.073953; the multiplier rises
   about 2.35%. The other three cameras have the same multiplier on both
   sides, consistent with localized changes in their heatmaps.

Source trace: [policy chain](../../../../crates/agf-assets/src/asset_resolve.rs#L331),
[seasonal tree lookup](../../../../crates/agf-client/src/world_assets.rs#L173),
[forest canopy](../../../../crates/agf-client/src/world_forest.rs#L158),
[scatter variants](../../../../crates/agf-client/src/world_scatter.rs#L488),
[scatter tint](../../../../crates/agf-client/src/world_scatter.rs#L629),
[occupancy](../../../../crates/agf-assets/src/scatter.rs#L577),
[histogram](../../../../crates/agf-render/src/exposure.wgsl),
[post-process exposure](../../../../crates/agf-render/src/post.wgsl#L22).

## Evidence limits and review action

No independent unexplained change was isolated in the available pair, so
there is no demonstrated engine bug to patch. RGB and world tables do not
identify which role generated each tiny residual region; the per-region
labels above distinguish supported mechanisms from exact ownership. For
stronger isolation, use the same integrated binary for the inherited-policy
capture and a scratch child-policy override setting `tree:oak`, `prop:fern`
and `prop:weed` to `{}` and `allow_licenses` to `[]`. Check the override
actually restores all 48 prior selections, then compare all four
cameras. An exposure-off pair separates the orbit's full-frame tone shift
from changes in the underlying scene. Neither diagnostic is a replacement
for the original unmasked pixel gate.

Both asset reports agree: the declared vegetation pack is loaded and six
other locked files are absent (`picke_dirty_01`, `rusted_spade_01`,
`wooden_broom`, `wooden_bucket_02`, `wooden_lantern_01`,
`wooden_stool_02`). They are not selected as one of the changed models
(the bucket fallback is unchanged), but the missing entries and lack of an
explicit log of the three cleared asset environment variables prevent
treating these files as a qualifying visual review under the desk notice.
Do not add private packs to the pixel-twin namespace; separately stage the
approved asset set for review. No official baseline was modified.

## Reproduce the offline analysis

Run from the repository root with the existing NumPy and Pillow
environment (no renderer or new build required):

```sh
p=docs/research/asset-policy-extends/baseline-proposal
python3 "$p/compare.py" <ape-pre-evidence-directory> "$p"
```

The script reads PNGs and gate JSONs, writes only the four review JPEGs
(1960×463, quality 88) and the measurement JSON, and records SHA-256 of the
raw images and gates so that the input pair can be checked independently.
