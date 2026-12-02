# WBC slice 2 (`agf-wb-ground` + `agf-wb-terrain`) — DX12 8-camera pixel gate (8/8 = 0 px)

- Candidate: `claude/arch-wbc-s2-terrain` @ `0794604a` (code) / `617fcafe` (rivervale evidence commit, identical `crates/**`), stacked on Slice 1 `19610712` (which merged `origin/claude/realism-2` `7480e123`).
- Base: `claude/realism-2` @ `7480e123`.
- Host: `leehowpc` (Windows 11, RTX 5080), backend: `dx12`, build profile: `release` on both sides, asset set: pack-free (`pixel_twin_assets_absent: true` on both sides), 640x480, 1 sample, decoded lossless PNG comparison via desk `pixel-diff`.

| world | status | base job (pixel-twin) | candidate job (pixel-twin) |
|---|---|---|---|
| rivervale (`examples/scene-gate/showcase-sky-review.cameras.json`) | **4/4 = 0 px** (`changed_pixels=0, max_abs=0, mean_abs=0.0`) | `20261127-075416-31784-pixel-twin-arch-m1-packfp-b56c7c5d4baf` | `20261127-082745-72306-pixel-twin-arch-m1-packfp-b56c7c5d4baf` |
| castle-dragon | **4/4 = 0 px** (`changed_pixels=0, max_abs=0, mean_abs=0.0`) | `20261127-131829-11298-pixel-twin-arch-m1-packfp-b56c7c5d4baf` | `20261127-140101-54370-pixel-twin-arch-m1-packfp-b56c7c5d4baf` |

Files:
- `compare-sheet-rivervale.jpg`, `compare-sheet-castle-dragon.jpg` (base | candidate | `|diff|x64`, stamped, long edge <= 2000 px, q88)
- `rivervale-<camera>.jpg` (4 frames), `castle-dragon-<camera>.jpg` (4 frames)
- `pixel-diff.json` (combined 8-camera lossless PNG metrics)

Look check (NOTICE 18:41Z):
- `rivervale` (4 frames): all four frames show the full scene with no clipping and no terrain cross-section at the bottom (`concept_castle` frames the keep and curtain wall cleanly against the alpine mountains with the right slope framing the edge; `road_approach` matches base with the keep and towers rising above the foreground trees/slope; `aerial_three_quarter` and `dragon_orbit` show the entire castle, village, river bend, and forest).
- `castle-dragon` (4 frames): all four frames render cleanly with no foreground blockage and no terrain cross-section at the bottom (`castle_road` shows the full front curtain wall, flanking conical towers, red banner above the gate, and cliff rocks below; `dragon_orbit` shows the three-quarter tower/wall elevation with green valley and mountains behind; `dragon_chase` looks cleanly down into the inner bailey courtyard, keep, walls, river bend, and tree canopy; `road_lookup` frames the full castle silhouette including the upper keep, conical towers, cliff base, and birds in the sky). All `|diff| x 64` panels are completely black (0 px).
