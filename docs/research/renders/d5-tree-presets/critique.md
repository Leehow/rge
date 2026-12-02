# Round D-5 — Tree Species Presets & Tuning (against target-reference.png)

Evidence: `side-by-side-hero_{alley,castle,lakeside}.jpg`, `tree-sheet-before.jpg`, `tree-sheet-after.jpg`, `monastery/{valley-wide,path-walk,monastery-close,monastery-kit}.jpg`.
Base: `origin/claude/realism-2` (with P-7 modular building kits merged).
Scope: strictly world-JSON data and species preset tuning (`examples/worlds/rivervale.world.json`, `examples/worlds/snow-monastery.world.json`); zero Rust/WGSL changes and zero asset payloads added.

## Per-Shot, Per-Dimension Observations (vs `claude/realism-2` P-7 base)

### `hero_castle`
- **Silhouette / geometry**: `autumn-maple` and `autumn-amber` (`crown_base: 0.21–0.23`, `crown_irregularity: 0.54–0.58`, custom multi-tiered `crown_profile`) merge into a continuous uneven hillside canopy, eliminating the lollipop-sphere look from P-8 defaults. `shore-pine` (`lod1_ratio: 4.0`, `crown_irregularity: 0.28`, broader whorls) reads as denser, less symmetric alpine conifers rather than sparse sticks.
- **Materials & colour variety**: Restored full autumn hillside colour mix matching `target-reference.png` top-right — `autumn-maple` blends deep russet, burnt orange, golden amber, and subtle late-autumn olive-green (`palette_coherence: 0.85`), complemented by a dedicated golden-yellow `autumn-amber` species (`castle-hillside-amber`, 2 instances) and late-green `summer-oak` scatter (`castle-hillside-late-green`, 3 instances) alongside dark evergreen `shore-pine`.
- **Lighting & shadow**: Improved canopy fullness breaks up harsh ground striping below the castle cliff; global illumination and volumetric sky/cloud limits remain outside D-5.
- **Density**: Mid-slope canopy coverage fills gaps between trunks without obstructing the P-7 modular castle keep or curtain wall.
- **Atmosphere**: Unchanged (handled by D-6).
- **Water**: Unchanged.

### `hero_lakeside`
- **Silhouette / geometry**: `summer-oak` (`crown_base: 0.32`, wider irregular `crown_profile`) lifts clear of the P-7 thatched cottage eaves while `birch` has a fuller, layered crown. `lakeside-willow` is defined and scattered along the shoreline (`lakeside-willows`, 2 instances) and verified on `tree-sheet-after.jpg`.
- **Materials & colour variety**: Sunlit olive-sage `summer-oak` palette with brighter upper highlights replaces the overly dark emerald dome from P-8 defaults, moving closer to `target-reference.png` bottom-right; `birch` bark tint brightened to silver-white.
- **Lighting & shadow**: Higher crown base opens sunlit patches around the cottages and lane.
- **Density**: Shoreline reeds and lakeside canopy balance preserved; shoreline willow count stays restrained (`max_instances: 4`, 2 placed).
- **Atmosphere**: Unchanged.
- **Water**: Unchanged.

### `hero_alley`
- **Silhouette / geometry**: Trees appear only as distant dusk silhouettes; no visual regression against the P-7 timber buildings.
- **Materials & colour variety**: Unchanged in dusk lighting.
- **Lighting & shadow**: Unchanged.
- **Density**: Unchanged.
- **Atmosphere**: Unchanged.
- **Water**: N/A.

### `snow-monastery` (cross-theme verification)
- **Silhouette / geometry**: `alpine-pine` tuned into narrower snow-shedding spires (`crown_radius: 0.21`, `gravitropism: -0.42`, `branch_angle_deg: -16.0`) framing the P-7 monastery kit buildings cleanly in `monastery-kit.jpg` and `monastery-close.jpg`. New wind-sculpted `timberline-pine` scattered along the 2,060–2,260 m treeline (473 instances alongside 4,423 `alpine-pine`).
- **Materials & colour variety**: Cooler blue-green alpine needle palette fits the high-altitude snow/scree palette.
- **Density**: Clear separation between lower valley conifers and stunted upper treeline pines.

## Note on Timing

Per PR #7 review guidance, frame-time benchmarking is omitted from this data-only PR and tracked in the dedicated tree frame-time ticket.
