# P-2 status (handoff, 2026-11-24)

Branch `claude/realism-2-p2` (from `claude/realism-2` @ bfe6fc2). Design and field docs: docs/08 §8.3e, docs/12 §6.3, gaps in docs/research/world-requirements-2026-11-24.md "P-2 交接".

## Done

- **Projected box decals** (agf-render)
  - `crates/agf-render/src/surface.rs`: public types `Surface`, `Weathering` (`Grime`, `Moss`, `Wetness`), `Decal`, `DecalBlend`, `DecalAtlas`/`DecalLayer`, `DecalSet`; `Renderer::set_surface`, `Renderer::surface_profile_skip` (1 decals, 2 weathering). `SurfacePass::{prepare, cull, encode_tiles, write_uniform}`; `cull_decals` (CPU frustum + distance cull, keeps data order, max 4096); `SurfaceBindings` (lighting group bindings 11–16).
  - `decal_tiles.wgsl` `build_tiles`: per 16×16 tile, prepass depth min/max → frustum slab → slab AABB in decal space vs unit box; order-independent bitmask, first 31 in data order → deterministic tile list.
  - `surface.wgsl` `surface_shade` / `apply_decals`: forward main pass, per-pixel world→box transform, `textureSampleGrad` on 2D-array atlas, angle/distance/depth/side fades, alpha or multiply blend, roughness/normal/wetness weights, receiver bits (terrain 1, models 2).
  - Hooks: `model.wgsl` (opaque, non-foliage, metal ≤ 0.5), `scene.wgsl` (boxes), `outdoor.wgsl` `terrain_layered` + `terrain_procedural`. Wiring in `lib.rs` `encode_realism` (decals force the prepass).
- **Weathering**: grime (height above instance base `m[3].y`, prepass curvature cavity, occlusion, noise), moss on up-facing surfaces, wetness + puddles. Cavity: `realism.wgsl` `cavity_at` in the GTAO pass → AO texture alpha (blur + `realism_begin` upsample, `RealismGpu.flags.w`, `ActiveFeatures.cavity`).
- **Plaster variation**: `crates/agf-assets/src/building_style.rs` `apply_plaster` (`plaster_tint_jitter`, `plaster_wall_variation`); `crates/agf-client/src/scanned_materials.rs` `bind_part` keeps the base colour factor.
- **World data + placement**: `crates/agf-assets/src/surface.rs` (`WeatheringDesc`, `DecalsDesc`, `DecalRuleDesc`, `DecalItemDesc`, `DecalLook`; `load_atlas_desc`, `build_atlas`, `mask_value` blotch/band; `place_decals`, `decal_rule_seed`). `scatter.rs` `Scatterer::anchor_spans` / `door_spans`, `AnchorSpan`. `world.rs` fields `weathering`, `decals` + semantic validation. Schema `schemas/agf-world-v0.1.schema.json` (`Weathering`, `Decals`, `DecalRule`, `DecalItem`, `Receivers`, BuildingStyle plaster fields).
- **Client**: `crates/agf-client/src/world_surface.rs` `build_surface` (atlas cache, stats incl. per-rule counts, first decal per rule, anchor rects in `gate.json.world.surface`); `world_builder.rs` calls it; `RivervaleWorld.surface`; `set_surface` in scene_gate / agent_session / ui_host. scene-gate `--surface-ablation`, `--surface-skip MASK`.
- **Data**: rivervale has weathering, 5 decal rules (wall-damp, wall-stains, eave-drips, door-wear, road-mud) and plaster variation; snow-monastery has the same blocks verbatim (no code change).
- **Tests (pass)**: `cargo test --locked --workspace`; `cargo test --locked -p agf-render --features gpu-tests` incl. `tests/surface_gpu.rs` (ground decal coverage vs projected rectangle 2883 / 2883.8 px = 0.9997; wall decal; off and ablated frames bit-identical; grime + wetness). CPU: `surface::tests` (determinism, per-rule independence, anchor frames, errors, masks, bundled atlas), `world::tests::surface_weathering_and_decals_parse_and_validate`, `building_style::tests::plaster_variation_…`, `surface.rs` render unit tests.
- **Off path**: same binary with surface off vs. base binary (bfe6fc2-equivalent `agf-p5-before`): pixel differences within same-binary rerun noise (mean abs ≤ 0.002).
- Docs: 08 §8.3e, 12 §6.3 fields, 04 asset note, world-requirements "P-2 交接", AGF_FULL_SPEC.md rebuilt.

## Half-done

- **Cost table**: one interleaved ablation run per hero (`docs/research/renders/p2-surface/profile-*.json`) taken while the GPU was at 98–99 % from other jobs (P-5 scene-gate, PID 714), full frames 50–60 ms best (normal is 17–25 ms). Marginal ms (best / median of 6 rounds): alley decals 4.4 / 6.5, weathering 17.4 / 4.4, both 34.7 / 13.3; castle 5.2 / 6.6, 2.3 / 2.5, 8.4 / 7.6; lakeside 13.0 / 12.5, 2.4 / 1.8, 13.5 / 13.2. These are NOT trustworthy (noise larger than the effect, and decals likely include the prepass cost where nothing else forced it). Must be re-measured on an idle GPU.
- **Evidence images**: `docs/research/renders/p2-surface/before/` (base binary, surface-off world), `after/` (current), `side-by-side-*.jpg`, `crop-*.jpg`. Monastery render not yet taken. `after/gate.json` is from a run that aborted in profiling (images valid).
- Rivervale rule tuning is first-pass: wall effects are subtle; Leaking textures need multiply + large tint.
- docs/progress.md entry not written.

## Not started

- Parallax occlusion mapping: skipped by design — no height/displacement maps in `assets/pbr/manifest.json`.
- Ground-height map for grime height (instead of instance base), per-material weathering factor, puddles restricted by terrain layer, generator-exported wall planes / eave lines.

## Data fields added

`weathering.{grime{strength,height_m,color,desaturate,cavity,occlusion,noise_scale_m,noise,receivers}, moss{strength,max_slope_deg,color,roughness,noise_scale_m,coverage,receivers}, wetness{amount,puddle_coverage,puddle_scale_m,puddle_max_slope_deg,receivers,puddle_receivers}}`;
`decals.{atlas, rules[]{id,anchor,atlas[],size_m,projection,density_per_100m2|step_m,scale,offset_m,lift_m,mount_height_m,door_width_m,yaw_jitter_deg,min_spacing_m,region_m,max_instances,seed,+look}, items[]{atlas,position[x,null,z],normal,rotation_deg,size_m,+look}}`; look = `tint,tint_jitter,opacity,blend,angle_fade_deg,distance_fade_m,roughness_weight,normal_weight,wetness,edge_fade,receivers`;
`buildings[].style.{plaster_tint_jitter,plaster_wall_variation}`. Atlas file schema `rge-decal-atlas/0.1`.

## Known bugs / limits

1. Wall anchor rect (footprint band 0.7–1.8 m) can be > 1 m outside the real wall → wall decals need deep boxes (3.6 m, `offset_m -0.8`) and hit props in front.
2. Grime height uses the instance bounding-box bottom; merged meshes with low bottoms lose the height term.
3. Tile cap 31: long depth slabs (foreground wall + far hills) can overflow and truncate by data order.
4. `under_eave` single mount height for all buildings.
5. Moss applies to any up-facing non-metal model (props, roofs); no per-material opt-out.

## Assets added (CC0, hash-locked in assets/pbr/manifest.json, fetched by tools/fetch_pbr_assets.py, 11.3 MB)

| set | source | files (sha256 prefix) |
|---|---|---|
| decal_streaks_a | ambientCG Leaking001 https://ambientcg.com/view?id=Leaking001 | albedo ffe6d676, normal ad500b24, opacity fb4fc7af, roughness 04ca61cb |
| decal_streaks_b | ambientCG Leaking005 | albedo d0128342, normal 91e3e7d3, opacity bc5b5dc9, roughness 3fbc8e7a |
| decal_streaks_green | ambientCG Leaking007 | albedo 43e360af, normal 2e9f8f88, opacity baa8ad7e, roughness 21f23810 |
| decal_damp_band | ambientCG Leaking009 | albedo accde13b, normal 69ca7094, opacity b0a369d8, roughness 0c447bf0 |

Full hashes in the manifest. `assets/decals/atlas.json` (8 layers) references these plus `shore` and flat colours.

## Commands

```
export CARGO_TARGET_DIR=../rge-support/build/p2-target
cargo test --locked --workspace
cargo test --locked -p agf-render --features gpu-tests            # incl. --test surface_gpu
cargo build --locked --release -p agf-cli
$CARGO_TARGET_DIR/release/agf scene-gate --world examples/worlds/rivervale.world.json \
  --out docs/research/renders/p2-surface/after --only hero_alley,hero_castle,hero_lakeside --profile-frames 0
# cost (interleaved ablation, run per camera on an idle GPU):
$CARGO_TARGET_DIR/release/agf scene-gate --world examples/worlds/rivervale.world.json --out OUT \
  --only hero_alley --profile-cams hero_alley --surface-ablation --profile-rounds 6 --profile-frames 60
# A/B captures: --surface-skip 3 (both off), 1 (decals off), 2 (weathering off)
$CARGO_TARGET_DIR/release/agf scene-gate --world examples/worlds/snow-monastery.world.json --out docs/research/renders/p2-surface/monastery --profile-frames 0
```

## Next three steps

1. Re-measure the cost table on an idle GPU (stop other scene-gate jobs; PID 714 stays), separating the prepass share: add a `surface:decals` run with GTAO on vs. off, and write the table into docs/08 §8.3e + docs/progress.md.
2. Fix wall placement at the source: export real wall planes / eave lines from the village generator as anchor data, then shrink decal box depth to ≤ 1 m and drop the `offset_m` workaround; retune rivervale wall-damp/drips for visible but plausible stains.
3. Replace the grime height reference with a near-field ground height texture in the surface bindings (and add per-material weathering factor), then render monastery + rivervale evidence and finish the progress entry.
