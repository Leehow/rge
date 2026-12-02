# L-1: play window vs offline stills (castle-demo)

All images are offscreen `agf scene-gate` captures of `examples/worlds/castle-demo.world.json`
at 2560x1440, scaled to 1920x1080 here. "play" = the `play` quality preset's render settings
(`--samples 1 --temporal wgsl --render-scale 0.75`). No real-window captures: the owner was at
the machine (HID idle < 1 s), so window captures are not_run.

| file | what |
|---|---|
| `hero_castle_play_before.jpg` / `_after.jpg` | play settings, before / after the cutout fix |
| `castle_road_play_before.jpg` / `_after.jpg` | same, castle_road camera |
| `hero_castle_1x_before.jpg` / `_after.jpg` | 1x MSAA, temporal off (isolates the trigger) |
| `*_4x_reference.jpg` | offline default (4x MSAA, temporal off), after the fix (unchanged) |
| `hero_castle_play_before_after.jpg` | side by side |

Root cause: `model.wgsl` foliage fragment. The cutout `discard` (`tex.a < cutoff`) came after the
back-face discard, the LOD cross-fade discard and `fwidth`. At 1x MSAA (no alpha-to-coverage) on
Metal that discard did not take effect, so leaf and grass cards drew their transparent texels:
navy blocks on grass and crowns, white/grey crown shells, bloom-lit white/purple blocks. Fix:
derivatives and cutout first, the other discards after (same order in `impostor.wgsl`).

Artefact share (navy-block pixels outside the lake / near-white pixels):

| camera | 4x reference | play before | play after | 1x before | 1x after |
|---|---|---|---|---|---|
| hero_castle | 1.47 % / 0 % | 5.88 % / 0.122 % | 1.43 % / 0.016 % | 7.76 % / 0.473 % | 1.49 % / 0.091 % |
| castle_road | 0.33 % / 0 % | 1.03 % / 0.899 % | 0.33 % / 0.070 % | - | 0.36 % / 0.107 % |

Still wrong at 1x: two crowns beside the towers (castle_road) show bright blue blocky patches
and grey stippled shells; not present at 4x. Under investigation.

Static camera, play settings, 8 consecutive frames (`--sequence 8 --sequence-dt 0`): mean abs
frame-to-frame difference 2.1–2.3 (hero_castle) and 1.6–2.2 (castle_road) of 255; 1–1.9 % of
pixels change by more than 16 levels per frame (TAAU jitter and hashed-alpha foliage not settling).

Play vs offline settings (from code; same world file):

| feature | offline `scene-gate` | `agf play` (preset `play`) |
|---|---|---|
| colour path | FINAL Rgba8Unorm, display-encoded, read back | same FINAL, `present_srgb` decode into the sRGB surface (exact round trip) |
| tonemap | AgX, PostFx exposure 1.25, contrast/saturation 1.08 (Daylight) | same |
| exposure | fixed (world has no `auto_exposure`) | same |
| grade / LUT | per camera (`hero_castle`: `neutral_day.cube`) | none (`set_grade` is never called) |
| sun / sky / IBL | Daylight preset, 26 000 lux, ambient 60, sky IBL | same |
| shadows, GTAO, contact shadows | `Realism::all()` | same |
| GI | off (world `gi.enabled: false`) | off (every preset has `gi: off`) |
| clouds | march 64 / light 6 / scale 0.5 | 40 / 4 / 0.4 |
| MSAA | 4 | 1 |
| temporal | off | WGSL TAAU 0.75, RCAS 0.35, hashed alpha |
| warm-up | 32 frames static | live |
