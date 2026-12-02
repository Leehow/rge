# WBC slice 1 (agf-geom extraction) — 8-camera pixel gate

- Candidate: `claude/arch-wbc-s1-geom` @ `043bc044` (pure move into the new `agf-geom` crate).
- Base: `claude/realism-2` @ `25e5087a`.
- Host amax, backend Vulkan, pack-free (`pack_free=true`, `world_assets_fallback=[]` on all four jobs),
  640x480, 1 sample, PNG capture (`AGF_CAPTURE_PNG=1`), same scene-gate argv as the desk pixel-diff template.
- Each world ran on the same physical GPU for base and candidate: rivervale on GPU0
  (`GPU-ab46d8c9…`), castle-dragon on GPU1 (`GPU-33941e64…`).

| world | base job (desk pixel twin) | candidate job (lane worktree) |
|---|---|---|
| rivervale (cameras file `examples/scene-gate/showcase-sky-review.cameras.json`) | `20261127-025108-59927-pixel-twin-arch-m1-packfp-b56c7c5d4baf` | `20261127-033231-74977-arch-m1-packfp-42d2c5` |
| castle-dragon | `20261127-023828-29226-pixel-twin-arch-m1-packfp-b56c7c5d4baf` | `20261127-034527-45883-arch-m1-packfp-42d2c5` |

Result: **0 changed pixels, max |Δ| = 0 on all 8 cameras** (`pixel-diff.json`, lossless PNG RGB comparison).

Why the pair is split: desk pixel-diff requests 010/011 rendered the base (remote exit 0) but the Mac client
stopped with `Errno 35 write could not complete without blocking` before the candidate stage (known
AMAX 0029 client issue, fix not live). The base outputs were pulled read-only with `lpc-fetch.sh`; the
candidate side was rendered with the same argv from the clean lane worktree at `043bc044`, logs written to
regular files.

Files: `compare-sheet.jpg` (base | candidate | |diff|×64 per camera, stamped), `<world>-<camera>.jpg`
(candidate review images, q88), `pixel-diff.json`.

Look check: all eight frames show the full scene (castle, terrain, forest, sky); the castle is fully in
frame in concept_castle, castle_road, dragon_orbit and dragon_chase; road_lookup is mostly sky with the
keep's roof at the bottom edge, the same as base. In castle-dragon, dragon_orbit and dragon_chase are
byte-identical PNGs in both base and candidate (pre-existing camera setup, not caused by this slice).
