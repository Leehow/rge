# WBC slice 3 (`agf-wb-kit`) — DX12 8-camera pixel gate (8/8 = 0 px)

- Candidate: `claude/arch-wbc-s3-kit` @ `f182be3f` (code, including all 15 clippy `-D warnings` fixes; this evidence commit updates only `docs/research/renders/arch-wbc-s3-kit/**` with identical `crates/**`), stacked on Slice 2 `f5f3b21b` (which stacks on Slice 1 `19610712` / `origin/claude/realism-2` `7480e123`).
- Base: `claude/realism-2` @ `7480e123`.
- Host: `leehowpc` (Windows 11, RTX 5080), backend: `dx12`, build profile: `release` on both sides, asset set: pack-free (`pixel_twin_assets_absent: true` on both sides), 640x480, 1 sample, decoded lossless PNG comparison via desk `pixel-diff`.

| world | status | base job (pixel-twin) | candidate job (pixel-twin) |
|---|---|---|---|
| rivervale (`examples/scene-gate/showcase-sky-review.cameras.json`) | **4/4 = 0 px** (`changed_pixels=0, max_abs=0, mean_abs=0.0`) | `20261127-171122-72366-pixel-twin-arch-m1-packfp-b56c7c5d4baf` | `20261127-171424-25142-pixel-twin-arch-m1-packfp-b56c7c5d4baf` |
| castle-dragon | **4/4 = 0 px** (`changed_pixels=0, max_abs=0, mean_abs=0.0`) | `20261127-172144-50307-pixel-twin-arch-m1-packfp-b56c7c5d4baf` | `20261127-172506-6497-pixel-twin-arch-m1-packfp-b56c7c5d4baf` |

Files:
- `compare-sheet-rivervale.jpg`, `compare-sheet-castle-dragon.jpg` (base | candidate | `|diff| x 64`, stamped, 1864x2000, q88)
- `rivervale-<camera>.jpg` (4 frames), `castle-dragon-<camera>.jpg` (4 frames)
- `pixel-diff.json` (combined 8-camera lossless PNG metrics)

Look check (NOTICE 18:41Z):
- `rivervale` (4 frames): all four frames render cleanly with full subject visibility and no terrain cross-section at the bottom (`concept_castle` frames the hilltop keep, conical towers, red banner, gatehouse, curtain walls, cliff rock, and distant peaks cleanly; `road_approach` matches baseline looking past the dark hillside slope and foreground trees up to the keep and towers; `aerial_three_quarter` shows the full castle complex, village cottages, windmills, river gorge, and wooded hills with zero seams; `dragon_orbit` shows the keep, chapel roof, right-side windmill, river bend, and forested valley cleanly).
- `castle-dragon` (4 frames): all four frames render cleanly with no foreground blockage and no terrain cross-section at the bottom (`castle_road` shows the full front curtain wall, flanking conical towers, red banner above the gate, and cliff rocks below; `dragon_orbit` shows the three-quarter tower/wall elevation with green valley and mountains behind; `dragon_chase` looks cleanly down into the inner bailey courtyard, keep, walls, river bend, and canopy; `road_lookup` frames the full castle silhouette including the upper keep, conical towers, cliff base, and birds in the sky). All eight `|diff| x 64` panels on both comparison sheets are completely black (0 px).
