# Round 11 — final round of the realism batch (8 of 8)

World file + R-6 scanned assets + R-5a WGSL TAA (100 %, 16 warm-up frames, 4x MSAA) + per-shot
grade (alley: dusk LUT −0.6 EV) + alpha-coverage preserving mips. Tier A critique, `vs-reference.jpg`.

| Axis | hero_alley | hero_castle | hero_lakeside |
|---|---|---|---|
| Silhouette / geometry | 4 | 6 | 5 |
| Materials | 5 | 6 | 5 |
| Lighting & shadow | 6 | 5 | 5 |
| Density | 6 | 6 | 5 |
| Atmosphere | 4 | 6 | 5 |
| Water | 5 (n/a) | 5 | 6 |
| **Total** | **30** | **34** | **31** |

Trajectory (hero_alley / hero_castle / hero_lakeside): R04 24/24/25 → R05 24/28/25 → R06 24/28/26 →
R07 24/31/27 → R08 27/32/29 → R09 30/32/29 → R10 28/34/30 → **R11 30/34/31**. Gate (42 each) **not met**;
per the agreed budget the batch stops here.

## Blockers per dimension (what would be needed)

- **Silhouette / geometry (4–6)** — whole buildings, castle, carts, windmills and trees are still
  generator-built. CC0 libraries do not supply medieval timber houses, thatched cottages, castles or
  carts, and CC0 photoscanned trees are 0.5–1 GB each. Needed: an asset source for hero buildings
  (text/image-to-3D service, purchased kits, or hand-authored assets) and lighter scanned trees
  (or a billboard/impostor pipeline from a scanned tree). Needs the owner's decision on services.
- **Materials (5–6)** — scanned textures everywhere, but no grime/wetness/moss decals, no parallax
  on cobbles, clean bright plaster. Needed: projected decals (render crate), wet-ground specular,
  parallax occlusion mapping for cobbles/stone.
- **Lighting (5–6)** — GTAO + contact shadows + sky IBL exist, but no bounce light (the reference alley
  is mostly warm bounced light) and no local light shadows. Needed: irradiance probes or SSGI.
- **Atmosphere (4–6)** — aerial perspective + real mountains in the castle shot; alley has no haze/light
  shafts, mountains have a single ridged noise. Needed: volumetric/height fog with light shafts,
  richer mountain erosion data, volumetric clouds.
- **Water (5–6)** — SSR + refraction + absorption; reflections are sharper/brighter than the reference,
  no planar fallback for off-screen objects. Needed: roughness-based blur of reflections, planar fallback.
- **Performance** — world-file path measured 17–33 ms best frame while the GPU was shared with a user
  agf-client window (PID 714) and other jobs; TAAU at 67 % saves 35–38 %. 60 fps not verified;
  terrain shader + far ring cost must be reduced (next ticket after this batch).
