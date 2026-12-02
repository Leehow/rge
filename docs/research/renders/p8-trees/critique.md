# Round P-8 — procedural trees (Tier A score, against target-reference.png)

Evidence: `side-by-side-hero_{alley,castle,lakeside}.jpg`, `tree-sheet.jpg`. External asset sources were declined by
the owner (2026-11-24 23:49Z); silhouette is being addressed by engine generators (P-8 trees, P-7 building kits).

| Axis | hero_alley | hero_castle | hero_lakeside |
|---|---|---|---|
| Silhouette / geometry | 4 | 7 (+1) | 6 (+1) |
| Materials | 5 | 6 | 5 |
| Lighting & shadow | 6 | 5 | 5 |
| Density | 6 | 7 (+1) | 5 |
| Atmosphere | 4 | 6 | 5 |
| Water | 5 (n/a) | 5 | 6 |
| **Total** | **30** | **36** | **32** |

- Castle: crowns now read as real trees: visible trunks and branch structure, gaps showing sky through the
  canopy, a mix of red/orange/amber, and dark conifers on the far shore as in the reference. The old trees
  were blobs of large cards. Density reads higher at the same instance count.
- Lakeside: the hero oak has a believable branching crown; the far trees still look like generic balls.
- Alley: trees are background silhouettes only; no change.
- Remaining tree gaps: wind is stored but not animated; impostor shadows are approximate; the crown proxy
  looks bubbly closer than 45 m.
- Cost: +3–5 ms tree marginal per hero, measured with the GPU 97–100 % busy (upper bound). This must come
  back in the frame-time ticket: coarser tree LOD in shadow cascades, an opaque proxy core.
