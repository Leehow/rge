# Soft shadow probe · 3c673578

Source revision `3c673578`; desk request `004`; amax GPU1, Vulkan, RTX 3090. 854×480, 1 sample, 24 TAA convergence frames per capture. The older captures and wall-clock measurements in the parent directory are retained as historical evidence, not substituted for this run.

| Reviewed sheet | What the frame shows |
| --- | --- |
| [Tower overview](pillar-overview.jpg) | All panels include the complete crown, plinth and forked shadow tip, unobstructed; the synthetic ground plane's perimeter is visible. The 0.533° tip is softer than legacy PCF; 1.5° visibly spreads it farther. |
| [Shadow tip region](pillar-tip.jpg) | The selected edge near the tip is unobstructed and softer on the right; the close-up does not frame the complete fork, which is visible in the overview. |
| [Root and tip](pillar-contact-hardening.jpg) | The top row keeps the plinth-to-fork projection in the same top-down view, with the tower top intentionally out of frame; the lower detail views show crisp ground contact at the plinth and a softer edge toward the tip. |
| [Far slopes and valley](mountain-far.jpg) | The mountain and valley are visible with no bottom terrain cross-section; the small foreground test towers are partly clipped at the bottom. On the right the valley and lower slope carry a wider dark band. This static view does not isolate PCSS from the far heightfield or prove seam-free transitions at every cascade. |

## Measurements

| Mode | Root | Middle | Tip | Pillar p50 |
| --- | ---: | ---: | ---: | ---: |
| Legacy 3×3 PCF | 1.50 px | 1.36 px | 0.98 px | 0.709 ms |
| PCSS 0.533° | 1.36 px | 1.89 px | 2.81 px | 0.744 ms |

Penumbra width is the 10–90% luma transition in one 72 m top-down setup, not a universal softness rule. The PCSS tip is 2.07× the PCSS root; legacy PCF in this view does not widen toward the tip. Pillar no-shadow p50: 0.613 ms; delta PCSS vs legacy: about +0.035 ms. For the mountain the no-shadow / legacy / PCSS+far p50 values are 0.603 / 1.851 / 0.950 ms. The last two settings render visibly different shadows, and this single fixed-order run does not establish a mountain speedup.

Timing is the GPU timestamp span from the first profiled pass through the last, the median of 60 frames after 24 warm-up frames per mode. This is not the isolated cost of a shadow pass, a shared-GPU variance estimate, or a performance budget claim. The separate distant-valley GPU regression in request `003` changes only far heightfield shadows.

## Default-off comparison against C1 baseline `835994c4`

Request `006` captured both revisions on the same verified amax GPU1 UUID, with isolated pack-free assets, Vulkan, one sample and 640×480. The desk's decoded PNG comparison was independently checked with Pillow: changed pixels, maximum RGB channel delta and mean absolute RGB channel delta are **0 / 0 / 0.0** for each of `castle_road`, `dragon_orbit`, `dragon_chase` and `road_lookup`.

- [Parity sheet 1](pixel-006-1.jpg): `castle_road` shows the lower central facade and approach; parts of the castle are cropped at the upper and side edges, a bush enters lower left, and the rocky slope fills the bottom. `dragon_orbit` shows the core castle above a forested river ravine, with some right-side towers cropped; there is no visible dragon.
- [Parity sheet 2](pixel-006-2.jpg): `dragon_chase` is the same castle view as `dragon_orbit` in these pack-free captures; `road_lookup` is mostly sky with only a tower top at the bottom, not a castle composition pass. Neither row shows a terrain cross-section.

Both stages report a missing dragon model; within **each** revision the decoded orbit and chase frames are identical. Four named pairs represent three distinct views; the sheets document parity on the reduced asset set, not visual approval of a packed scene, actor rendering or independent coverage for every camera name.

Rivervale request `005` returned 20 at the baseline stage with no local PNGs or complete job record and no candidate attempt. No Rivervale difference metric is available. The eight-camera gate and DX12 remain unverified. See [summary and SHA-256 manifest](summary.json) for exact job IDs, raw evidence pointers and hashes.
