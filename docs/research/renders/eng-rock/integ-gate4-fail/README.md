# ENG-ROCK Gate 4 — five differing pixels

These are failure diagnostics, not visual baselines. The 1280×720 RGBA PNGs were recorded on the same leehowpc RTX 5080 / DX12 / driver 621.40, release, 4× MSAA. The three private-pack overrides were absent in both asset environment blocks; the asset cache and generated library remained the same. The baseline job was `20261128-122244-50467-m1b-base-6d2ce8` (`cc8101c9`); the candidate job was `20261128-132213-92553-integ-engrock-821656` (`89496998`). On the PC, both jobs wrote to `runs/wbc/{castle-dragon,rivervale}/`. `pixels.json` records the decoded RGBA deltas at zero-based coordinates from the upper left, PNG hashes, and full commit and job identities.

[Comparison sheet](comparison.jpg): both sides of each affected camera; the yellow rings locate differences, not their visible magnitude. The six individual JPEGs show the same compositions without markers:

- Castle-dragon / dragon_orbit: close view of the castle walls and towers; the changed pixel lies on the brown face in a gap between towers.
- Castle-dragon / road_lookup: castle above the foreground rockwork; the changed pixel lies on the brown slope at the lower-left edge.
- Rivervale / road_approach: the castle is partly screened by trees; the subject for this diagnosis is the clearly visible foreground slope on the right, containing all three changed pixels. The quarter-resolution composition view puts these locations on terrain; it does not identify an exact MSAA sample.

The JPEGs are for review only. The unmasked PNG comparison found 5 pixels with a single channel off by 1, in 3 of 8 main frames; all 4 composition images were identical. The two Castle-dragon points have no receiver-ID capture, so their on-screen location does not establish which shader populated the samples.
