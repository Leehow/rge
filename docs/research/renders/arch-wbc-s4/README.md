# WBC slice 4 (`agf-wb-scatter`) — DX12 8-camera pixel gate (8/8 = 0 px)

- Candidate code: `claude/arch-wbc-s4-scatter` @ `3ef3bb7a` (this evidence commit updates only `docs/research/renders/arch-wbc-s4/**`; `crates/**` matches `3ef3bb7a`). Stacked on Slice 3 `188095d9` / code `f182be3f`, which stacks on Slice 2 and `origin/claude/realism-2` `7480e123`.
- Base: `claude/realism-2` @ `7480e123`.
- Host: `leehowpc` (Windows 11, RTX 5080), backend: `dx12`, build profile: `release` on both sides, asset set: pack-free (`pixel_twin_assets_absent: true` on both sides), 640x480, decoded lossless PNG comparison via desk `pixel-diff`. Local PNG re-check of all 8 pairs also returned `changed_pixels=0`.

| world | status | base job (pixel-twin) | candidate job (pixel-twin) |
|---|---|---|---|
| rivervale (`examples/scene-gate/showcase-sky-review.cameras.json`) | **4/4 = 0 px** (`changed_pixels=0, max_abs=0, mean_abs=0.0`) | `20261127-175855-13254-pixel-twin-arch-m1-packfp-b56c7c5d4baf` | `20261127-180205-67971-pixel-twin-arch-m1-packfp-b56c7c5d4baf` |
| castle-dragon | **4/4 = 0 px** (`changed_pixels=0, max_abs=0, mean_abs=0.0`) | `20261127-181127-36761-pixel-twin-arch-m1-packfp-b56c7c5d4baf` | `20261127-181422-91689-pixel-twin-arch-m1-packfp-b56c7c5d4baf` |

Desk requests: `038` (rivervale), `039` (castle-dragon). Gate records: `lanes/ARCH-M1-PACKFP/submit-results/038-4d2_evag/gate.json`, `lanes/ARCH-M1-PACKFP/submit-results/039-8rf4jmyf/gate.json`.

Files:
- `compare-sheet-rivervale.jpg`, `compare-sheet-castle-dragon.jpg` (base | candidate | `|diff| x 64`, stamped, 1858x1966, q88)
- `rivervale-<camera>.jpg` (4 frames), `castle-dragon-<camera>.jpg` (4 frames)
- `pixel-diff.json` (combined 8-camera lossless PNG metrics)

Look check (NOTICE 18:41Z):
- `rivervale` (4 frames): the keep stays fully in frame and the bottom edge is ground, not a terrain slice. `concept_castle` shows the hilltop keep, conical towers, red banner, gatehouse, curtain wall, cliff rock and snow peaks. `road_approach` looks up the slope past foreground trees and the right-hand hillside; the keep and towers occupy more than half the frame. `aerial_three_quarter` shows the whole castle, left-side cottages, river and wooded hills with no seam. `dragon_orbit` shows the keep, chapel roof, right-hand windmill, river bend and forested valley.
- `castle-dragon` (4 frames): `castle_road` shows the front curtain, flanking conical towers, red banner and the cliff rocks below. `dragon_orbit` shows the three-quarter towers and walls with the valley and mountains behind. `dragon_chase` looks down into the bailey, keep, walls, river bend and canopy. `road_lookup` frames the full silhouette, upper keep, cliff base and birds. All eight `|diff| x 64` panels are black (0 px).

Still open on this slice: D6 `clippy -D warnings` on the five stage crates, and `workspace-test` vs `pc-failures-baseline.txt`. amax/Vulkan remains pending while amax is away.
