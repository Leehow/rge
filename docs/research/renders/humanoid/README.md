# HUMANOID retarget evidence (fighter_hero_rig, Quaternius UAL1 Standard)

8 frames over one clip cycle per sheet (left to right, top to bottom), offscreen on leehowpc
(DX12, RTX 5080), `anim_studio retarget`, clips from
`records/humanoid/retarget-ik3` (`--align-limbs --foot-contact --height-m 1.8`). The camera follows
the hips horizontally; the clips keep their root motion. `*_skeleton.jpg` adds the CPU pose overlay.

- `idle_*`: UAL `Idle_Loop`; `walk_*`: `Walk_Loop`; `run_*`: `Jog_Fwd_Loop`; `sprint_*`: `Sprint_Loop`.
- Views: `side` and `back`. The run that produced these used a front-view yaw that turned out to
  be the rear view; the files were renamed to `_back` instead of re-rendering (PC queue ~4 h).
  `anim_studio` now writes `side`, `front` and `back`.
- Metrics: `records/humanoid/retarget-ik3/retarget-report.json` (see docs/progress.md).
