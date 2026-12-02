# P-3 — indirect light (irradiance probe volume), Tier A critique

World file `examples/worlds/rivervale.world.json` (`gi.auto`: 14 884 ground-following probes,
2.76 × 2.0 × 2.76 m after the probe cap, voxel scene 261 × 60 × 261 at 0.70 m), WGSL TAA 100 %,
4× MSAA, 2560×1440, release. Same binary for every image: `before/` = `--skip 256` (GI lookup and
bake off, i.e. the sky SH9 shading of R11/P-1; bit-identical path per `tests/gi_gpu.rs`),
`after/` = GI on, `after-old-exposure/` = GI with the alley's previous exposure (−0.6 EV).
Side-by-side: `side-by-side-hero_*.jpg`; snow monastery (data only): `side-by-side-monastery-close.jpg`.

## Data change besides `gi`

`hero_alley.exposure_bias_ev` −0.6 → +0.4. The −0.6 EV bias was tuned for the old ambient term,
which lit every surface with the whole unoccluded sky. With probes the alley receives roughly a
quarter to a half of that (houses and trees occlude it), so the shot is about one stop darker at
the old exposure (`after-old-exposure/hero_alley.jpg`). This is a camera grade change, listed here
so it is not mistaken for a lighting gain.

## Lighting & shadow (only dimension this ticket targets)

| Shot | R11 / P-1 | P-3 | What changed against the reference |
|---|---|---|---|
| hero_alley | 6 | 6 | Ambient now has direction and occlusion: the lane reads lit, the space under the eave, behind the cart and under the trees falls off; plaster no longer glows evenly. But the reference's warm bounce on the shadowed facade is not there — at 17:30 the sun barely reaches the alley, lanterns/windows are not in the bake, and the foreground cart and the vegetated slope go close to black. Net: different, not better. |
| hero_castle | 5 | 6 | Clear gain: tree canopies get interior shading and read as volumes, the cliff faces under the keep and the shoreline under the trees darken where the sky is blocked, contrast against the sunlit tops increases (closer to the reference's lit/unlit canopy split). Canopy interiors are somewhat too dark (coarse foliage voxels). |
| hero_lakeside | 5 | 5 | Eaves, the porch and the tree trunk gain contact-scale darkening and the houses separate from the hill, but the reeds and low shrubs along the bank lose most of their fill light (0.7 m voxels turn them into dense blobs around the lowest probe layer), which reads worse than before. |

Other dimensions are unchanged by this ticket (geometry, materials, density, atmosphere, water are
not touched); totals move only by the lighting row: alley 30, castle 35, lakeside 31.

## Blockers left for lighting

Voxel resolution of a single voxel box over the whole auto volume (low vegetation over-occluded);
point lights and emissive surfaces not in the bake (no warm lantern/window bounce in the alley);
no short-range SSGI; see `docs/research/world-requirements-2026-11-24.md` "P-3 交接".

## Cost (GPU shared, upper bounds — see `p3-gi.json`)

ioreg utilisation was 90–100 % for the whole run (two to three other `agf scene-gate` processes
from other worktrees, load average ~200). Probe lookup marginal (ablation bit 256, best / median of
5 interleaved rounds of 60 frames): alley 7.0 / 10.6 ms, castle 8.9 / 6.9 ms, lakeside 5.4 / 13.6 ms
on full frames of 43 / 51 / 41 ms best. Amortised re-bake at 64 probes/frame: −3.5 … +2.8 ms, i.e.
below the noise of this run. Full converged bake (3 sweeps, 44 652 probe traces): 0.3–1.6 s per
shot after the first; the first shot of a process 11–15 s including one-time pipeline warm-up.
