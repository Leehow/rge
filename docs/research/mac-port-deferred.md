# Mac / Metal port: deferred checklist

The owner, 2026-11-25 12:02Z: "现在不一定要在mac上玩，可以现在leehowpc上测试，加快速度，我们最后再移到mac上". leehowpc (native Windows, RTX 5080) is now the development and reference target. Every Mac or Metal item below runs once, in a final "port to Mac" step. Nothing waits on these items now, and nothing puts GPU or CPU load on the Mac before that step.

The renderer stays backend-neutral. Anything only one backend needs sits behind a capability check and is listed here, so the final port is a checklist rather than a rediscovery.

| # | Item | Source | What to run at port time |
|---|---|---|---|
| 1 | Foliage cutout discard order (model.wgsl, impostor.wgsl): on Metal at 1x without A2C, the cutout discard after an earlier discard and fwidth was dropped | L-1, claude/realism-2-l1-look @ 0a2fb9f | `cutout_parity_gpu` on Metal; hero_castle and castle_road at 1x against 4x (block and white %) |
| 2 | Two canopies by the tower on castle_road still show blue blocks and grey dots at 1x only (mesh path, Metal-only) | L-1 report | Reproduce on Metal, then fix |
| 3 | One frame difference between Metal and the leehowpc backend (same branch, world and camera) | coordinator | amax-image-diff.py style report |
| 4 | Mac real-window parity: play window against offscreen, Retina scale, overlay safe area | L-1, P-13 | Window captures of the player camera and hero_castle |
| 5 | Mac IME test: OS-level key events with a Chinese IME active; activation and focus when launched from a terminal | P-13 | Only when HID idle exceeds 10 min, under 1 min |
| 6 | MetalFX upscaler: comparison not done (SSIM against a 2x reference, ghosting sequences, upscale_cost), and the play default (auto or wgsl) | P-6, claude/realism-2-p6 @ 9109949 | metalfx_gpu, temporal_gpu, upscale_cost |
| 7 | Present mode and frame pacing on ProMotion displays (Fifo, refresh logging) | F-PACE (paused) | Frame-time log on the Mac display |
| 8 | Mac play session: launch command and asset path, `logs/play.active.d` guard, session log | P-13 | One interactive smoke test by the owner |
| 9 | Metal start-up: pipeline creation time per pass (`agf --timing`, `startup` block in gate.json), whether wgpu's Metal backend compiles MSL at pipeline creation and whether any pipeline/binary-archive cache is available in the wgpu version then in use (wgpu 30: `PipelineCache` is Vulkan-only; DX12 needed DXC instead of FXC, docs/08 §10, docs/09 §10.3) | WARMSTART | `agf --timing scene-gate --world examples/worlds/rivervale.world.json --only hero_castle --profile-frames 0` cold and warm on the Mac; compare renderer-creation spans with the leehowpc lane |
