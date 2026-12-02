# Third-party notices

This file lists third-party code and content that the engine **uses today**, plus the components
that ADR-034 (docs/07 §8) has decided to adopt or port but that are **not in the tree yet**.
Licences were read from the upstream source tree or from the locked crate's `Cargo.toml` on
2026-11-25. The full table of decisions lives in docs/07 §8.

Rules (ADR-034): code under MIT, Apache-2.0, BSD or zlib; assets under CC0; MPL only as an
unmodified dependency; GPL/LGPL only as external tools. Anything else needs an owner decision.
Ported code carries a header with the upstream URL, commit, licence and copyright line, and gets
an entry under "Ported code" below.

## 1 Rust dependencies (adopted)

Direct dependencies of the engine workspace, at the versions locked in `Cargo.lock`. Transitive
crates are covered by `Cargo.lock`. The original ADOPT-SURVEY scan covered 496 packages; see §5 for open decisions and the subsections below for subsequently adopted dependencies.

| Crate | Locked version | Licence |
|---|---|---|
| wgpu | 30.0.2 | MIT OR Apache-2.0 |
| winit | 0.30.13 | Apache-2.0 |
| egui, egui-wgpu, egui-winit | 0.37.0 | MIT OR Apache-2.0 |
| cosmic-text | 0.13.2 | MIT OR Apache-2.0 |
| taffy | 0.9.2 | MIT |
| ttf-parser | 0.20.0 / 0.21.1 / 0.25.1 | MIT OR Apache-2.0 |
| glam | 0.29.3 | MIT OR Apache-2.0 |
| bytemuck | 1.25.2 | Zlib OR Apache-2.0 OR MIT |
| gltf | 1.4.1 | MIT OR Apache-2.0 |
| image | 0.25.10 | MIT OR Apache-2.0 |
| png | 0.18.1 | MIT OR Apache-2.0 |
| rodio | 0.23.0 | MIT OR Apache-2.0 |
| axum | 0.8.9 | MIT |
| tokio | 1.54.1 | MIT |
| reqwest | 0.13.5 | MIT OR Apache-2.0 |
| futures-util | 0.3.34 | MIT OR Apache-2.0 |
| pollster | 0.4.0 | Apache-2.0 / MIT |
| serde, serde_json | 1.0.229 / 1.0.154 | MIT OR Apache-2.0 |
| jsonschema | 0.62.0 | MIT |
| bincode | 1.3.3 | MIT |
| base64 | 0.22.1 / 0.23.1 | MIT OR Apache-2.0 |
| sha2 | 0.10.9 | MIT OR Apache-2.0 |
| uuid | 1.29.3 | Apache-2.0 OR MIT |
| anyhow | 1.0.104 | MIT OR Apache-2.0 |
| tempfile | 3.27.0 | MIT OR Apache-2.0 |
| windows-sys | 0.52 / 0.59 / 0.61 | MIT OR Apache-2.0 |

Offline tool `tools/asset-import` (not part of the engine workspace or runtime):

| Crate | Version | Licence | Upstream |
|---|---|---|---|
| meshopt | 0.7.0 | MIT OR Apache-2.0 | https://github.com/gwihlidal/meshopt-rs |
| meshoptimizer (vendored C++ inside `meshopt`) | bundled | MIT | https://github.com/zeux/meshoptimizer/blob/master/LICENSE.md |

### 1.1 Character controller and collision (ADR-032)

| crate | version | licence (declared) | role |
|---|---|---|---|
| rapier3d | 0.36.1 | Apache-2.0 (Cargo.toml; README badge; the crate ships no LICENSE file) | `KinematicCharacterController`, collider set, broad phase, queries for `agf play` |
| parry3d | 0.31.1 | Apache-2.0 (Cargo.toml) | geometry for rapier3d: heightfield, triangle mesh, capsule, shape casts |
| nalgebra | 0.35.0 | Apache-2.0 (LICENSE) | linear algebra used inside rapier3d/parry3d |
| nalgebra-macros | 0.3.0 | Apache-2.0 (LICENSE) | nalgebra build dependency |
| simba | 0.10.2 | Apache-2.0 (LICENSE) | SIMD scalar abstraction for nalgebra/rapier3d |
| approx | 0.5.1 | Apache-2.0 (LICENSE) | float comparison for nalgebra/rapier3d |
| glamx | 0.3.1 | MIT OR Apache-2.0 | rapier3d/parry3d math types over glam |
| glam | 0.30.10, 0.31.1, 0.32.1, 0.33.12 | MIT OR Apache-2.0 | vector types of glamx (0.33) and nalgebra's glam conversions; the engine itself stays on glam 0.29 |
| wide | 1.7.1 | Zlib OR Apache-2.0 OR MIT | SIMD lanes for simba/rapier3d |
| safe_arch | 1.2.0 | Zlib OR Apache-2.0 OR MIT (crates.io metadata; x86 targets only, not built on Apple silicon) | x86 intrinsics for wide |
| spade | 2.15.1 | MIT OR Apache-2.0 | Delaunay triangulation in parry3d |
| robust | 1.2.0 | MIT OR Apache-2.0 | exact geometric predicates for spade |
| rstar | 0.13.1 | MIT OR Apache-2.0 | R-tree used by parry3d |
| heapless | 0.8.0 | MIT OR Apache-2.0 | fixed-capacity containers for rstar |
| hash32 | 0.3.1 | MIT OR Apache-2.0 | hashing for heapless |
| ena | 0.14.4 | MIT OR Apache-2.0 | union-find for parry3d mesh topology |
| matrixmultiply | 0.3.11 | MIT/Apache-2.0 | matrix products for nalgebra |
| rawpointer | 0.2.1 | MIT/Apache-2.0 | matrixmultiply dependency |
| num-derive | 0.5.1 | MIT OR Apache-2.0 | derive macros for parry3d |
| downcast-rs | 2.0.2 | MIT OR Apache-2.0 | shape trait downcasting in parry3d |
| profiling-procmacros | 1.0.18 | MIT OR Apache-2.0 | no-op profiling attributes in rapier3d |

Source: crates.io (`https://crates.io/crates/<name>/<version>`). rapier3d and parry3d upstream:
<https://github.com/dimforge/rapier>, <https://github.com/dimforge/parry> (Dimforge).

### 1.2 Tactical navigation (ADR-036)

| crate | version | licence (declared) | role |
|---|---|---|---|
| rerecast | 1.0.0 | MIT OR Apache-2.0 | navmesh generation (pure-Rust port of Recast), per tile |
| landmass | 0.9.3 | MIT OR Apache-2.0 | pathfinding over the navmesh: islands (tiles), funnel, animation links |
| geo | 0.31.0 | MIT OR Apache-2.0 | polygon clipping inside landmass (island boundary links) |
| geo-types | 0.7.20 | MIT OR Apache-2.0 | geo's geometry types |
| geographiclib-rs | 0.2.7 | MIT | geo dependency (geodesics; unused by us) |
| earcutr | 0.4.3 | ISC | geo dependency (triangulation) |
| float_next_after | 1.0.0 | MIT | geo dependency |
| i_overlay, i_float, i_shape, i_tree, i_key_sort | 4.0.7, 1.15.0, 1.14.0, 0.16.0, 0.6.0 | MIT | geo's boolean operations |
| dodgy_2d | 0.5.5 | MIT OR Apache-2.0 | landmass local avoidance (agents; not used by the tactical layer) |
| disjoint | 0.8.0 | MIT OR Apache-2.0 | landmass region sets |
| kdtree | 0.7.0 | MIT OR Apache-2.0 | landmass vertex lookup |
| rstar | 0.12.2 | MIT OR Apache-2.0 | geo R-tree |
| itertools | 0.11.0 | MIT OR Apache-2.0 | earcutr dependency |
| rand, rand_chacha, rand_core, ppv-lite86 | 0.9.5, 0.9.0, 0.9.5, 0.2.21 | MIT OR Apache-2.0 | dodgy_2d dependency |
| rayon, rayon-core, crossbeam-deque, crossbeam-epoch | 1.12.0, 1.13.0, 0.8.8, 0.9.21 | MIT OR Apache-2.0 | geo-types dependency |

Licences read from each crate's own `Cargo.toml` in the unpacked source (`~/.cargo/registry/src`).
ISC (earcutr) is a permissive MIT-equivalent licence. Upstreams: <https://github.com/janhohenheim/rerecast>,
<https://github.com/andriyDev/landmass>. Not adopted (see ADR-036): polyanya (version conflict),
oxidized_navigation (Bevy-bound generator), recastnavigation-sys (C++ toolchain, licence undeclared on crates.io).

## 2 System frameworks and compiler runtime

| Component | Use | Note |
|---|---|---|
| DirectX Shader Compiler (`dxcompiler.dll`) | DX12 shader compiler instead of FXC (WARMSTART) | `dxcompiler.dll` from release v1.9.2609 shipped next to `agf.exe` in the Windows playable build (not in this repository); `dxil.dll` is not shipped (FXC fallback after a start-up test pipeline); details in §8 |
| Apple MetalFX | Temporal and spatial upscaler backend (P-6, ADR-019) | Part of macOS, never shipped by us. The backend lives on the P-6 branch; on this base `temporal.rs` still falls back to WGSL |
| Blender (external offline tool, not linked) | Offline DCC workshop for `agf blender` jobs (ADR-038 / ADR-033) | GPL-3.0-or-later (https://www.blender.org). Separate process only; never linked or redistributed with the engine. Our `bpy` job scripts live under `tools/blender-bridge/` (`tools/blender-bridge/LICENSE`, SPDX headers); outputs are ours |

## 3 Content shipped in this repository

These existing entries document provenance; new external assets belong in packs under ADR-023/024.

| Content | Licence | Provenance |
|---|---|---|
| `assets/fonts/DroidSansFallbackFull.ttf` (Droid Sans Fallback Full) | Apache-2.0, Copyright (c) 2005-2008 The Android Open Source Project | `assets/fonts/manifest.json` (source URL, commit, SHA-256); full text in `assets/fonts/NOTICE` |
| `assets/pbr/*` scanned material sets | CC0-1.0 (Poly Haven, ambientCG) | `assets/pbr/sources.json`, `assets/pbr/manifest.json` (SHA-256 per file) |
| `assets/models/*` scanned models | CC0-1.0 (Poly Haven) | `assets/models/manifest.json` (author, SHA-256 per file) |

## 4 Ported code

| Where | Upstream | Licence | Status |
|---|---|---|---|
| `crates/agf-render/src/exposure.wgsl` (`adapt`), `crates/agf-render/src/grade.rs` (`AutoExposure::transition_ev`) | bevyengine/bevy `crates/bevy_post_process/src/auto_exposure/` (main, read 2026-11-25) | MIT OR Apache-2.0 (used under MIT) | Ported by LIGHT-1 (ADR-031): EV-domain exposure adaptation. Full notice in §7 |
| `crates/agf-render/src/atmosphere.rs`, `atmosphere.wgsl` (+ consumers in `outdoor.wgsl`, `lighting.wgsl`) | bevyengine/bevy v0.19.1 `crates/bevy_pbr/src/atmosphere/` (b56fc29) with Eric Bruneton's transmittance mapping | MIT OR Apache-2.0 (used under MIT); Bruneton BSD-3-Clause notice | Ported by ATMOS (ADR-037). Full notices in §7 |
| `crates/agf-render/src/sun_shafts.rs`, `sun_shafts.wgsl` | bevyengine/bevy v0.20.1 `crates/bevy_pbr/src/volumetric_fog/` (`mod.rs`, `render.rs`, `volumetric_fog.wesl`) & `crates/bevy_light/src/volumetric.rs` | MIT OR Apache-2.0 (used under MIT) | Ported by FX-GODRAYS (world-space volumetric fog on rge CSM + FogVolume). Full notice in §7 |
| `crates/agf-render/src/post.wgsl` `legacy_agx_contrast` / `legacy_agx` | AgX by Troy Sobotka; the polynomial fit and matrices follow B. Wrensch, https://iolite-engine.com/blog_posts/minimal_agx_implementation | **Not verified.** The source post states no licence ("All rights reserved"), so the in-code "MIT/CC0" note has no basis | Pre-existing fallback retained for the zero-pixel compatibility gate. Not covered by the Filament licence; removal or clearance requires a separate release decision |
| `crates/agf-render/src/post.wgsl` `agx`, `crates/agf-render/src/tone.rs` `agx_look` | Filament `AgxToneMapper` and `agxLook` | Apache-2.0 | Opt-in port (Showcase S07); source and modifications below |
| `crates/agf-render/src/post.rs` `AgxLook::{BASE,PUNCHY,GOLDEN}` (consumed by `crates/agf-render/src/tone.rs` `agx_look`) | [google/filament @ 863e7d72420e](https://github.com/google/filament/blob/863e7d72420e/filament/src/ToneMapper.cpp), `filament/src/ToneMapper.cpp`, `agxLook` | Apache-2.0 | ASC CDL preset values: `base` corresponds to `NONE` (identity CDL); `punchy` and `golden` correspond to `PUNCHY` and `GOLDEN`. See §7 for notices and differences in application |

## 5 Open licence decisions

- DXC distributables: the open point recorded in §8.
- `webpki-root-certs` 1.0.11, pulled in through `reqwest`, is licensed CDLA-Permissive-2.0. That
  is a permissive data licence but is not on the ADR-034 list, so it needs an owner decision.

## 6 Planned (decided in ADR-034, not yet in the tree)

Rapier and its Parry dependency have landed on this lane (see §1.1); use of Parry’s VHACD remains planned. Each remaining row moves to §1 or §4 when it lands, with the upstream commit
recorded.

| Planned use | Upstream | Licence (file checked) | Kind |
|---|---|---|---|
| Hard-case convex decomposition (optional, external) | SarahWeiii/CoACD | MIT (`LICENSE`); submodule artem-ogre/CDT MPL-2.0, unmodified | external offline tool |
| Engine-side LOD simplification | gwihlidal/meshopt-rs + zeux/meshoptimizer | MIT OR Apache-2.0 / MIT | dependency |
| Audio mixer, buses, spatial, clocks | tesselode/kira | MIT OR Apache-2.0 (`LICENSE-MIT`, `LICENSE-APACHE`); optional symphonia MPL-2.0, unmodified | dependency (lane A-1) |
| KTX2 reader | BVE-Reborn/ktx2 | Apache-2.0 (`LICENSE`) | dependency |
| BC7/BC5/BC4 encoder (offline) | Traverse-Research/intel-tex-rs-2 (ISPCTextureCompressor) | MIT OR Apache-2.0 / MIT | dependency of the cook tool |
| ASTC encoder (offline, Android) | ARM-software/astc-encoder | Apache-2.0 (`LICENSE.txt`) | external tool |
| AgX tone mapper | google/filament `filament/src/ToneMapper.cpp` | Apache-2.0 (file header, `LICENSE`) | port |
| Soft shadow filters (PCSS, Castaño 13, Jimenez 14) | bevyengine/bevy `crates/bevy_pbr/src/render/shadow_sampling` (v0.19.1 `.wgsl`) | MIT OR Apache-2.0 (`LICENSE-MIT`, `LICENSE-APACHE`) | port |
| Screen-space contact shadows | Bend Studio screen-space shadows (Sony Interactive Entertainment, 2023) | Apache-2.0 (file header; confirm against the official download before porting) | port |
| GPU particles | djeedai/bevy_hanabi 0.20 | MIT OR Apache-2.0 (`LICENSE-MIT`, `LICENSE-APACHE2`) | port |
| VRM spring-bone solver | pixiv/three-vrm | MIT (`LICENSE`) | port |
| Upscaler for non-Mac (deferred) | GPUOpen-Effects/FidelityFX-FSR2 (FSR 2.2) | MIT (`LICENSE.txt`) | port |

Rejected on licence grounds: NVIDIA RTXGI/DDGI SDK (NVIDIA RTX SDKs LICENSE, proprietary) and the
current AMD FidelityFX/FSR SDK (binary-only redistribution, no reverse engineering).

## 7 Notices for ported code

Entries for code ported or closely followed from other projects: source, licence, what was taken, where it lives; survey lines and the decision in docs/07, ADR-031 and later.

### Bevy

- Source: https://github.com/bevyengine/bevy (main branch, read 2026-11-25), `crates/bevy_post_process/src/auto_exposure/` (settings.rs, auto_exposure.wesl).
- Licence: dual MIT OR Apache-2.0 (used here under MIT). Notice as in Bevy's LICENSE-MIT (verify the copyright line against the upstream file when it changes):

  > MIT License
  >
  > Copyright (c) 2020 Carter Anderson
  >
  > Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:
  >
  > The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.
  >
  > THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

- Taken (port, rewritten in this engine's WGSL): the exposure adaptation step in EV: move at `speed` EV/s while far from the target, and exponentially (`delta * step / transition`) within `transition` EV of it (Bevy `exponential_transition_distance`, default 1.5).
- Here: `crates/agf-render/src/exposure.wgsl` (`adapt`), `crates/agf-render/src/grade.rs` (`AutoExposure::transition_ev`).
- Referenced, not copied: histogram metering layout (same design already in this engine), tonemapping operator list, atmosphere environment-map pass, cascade split defaults.

- SMAA 1x (this slice). Source: Bevy tag v0.20.1, commit a0577b5c6a7b208719dd761c5c6a7a539e472a97 ("Release 0.20.1"). Ported files: `crates/bevy_anti_alias/src/smaa/smaa.wesl` (WESL rewritten as one WGSL module; quality presets moved from `@if` shader defs into one uniform), `crates/bevy_anti_alias/src/smaa/mod.rs` (preset numbers and the three-pass structure only; no Bevy ECS), `SMAAAreaLUT.ktx2` and `SMAASearchLUT.ktx2` (zstd KTX2, decoded once to raw bytes). The adoption survey says v0.19.1 shipped this pass as `smaa.wgsl` and v0.20 moved it to WESL. The local snapshot is a single commit, so this port was not diffed against that v0.19.1 file. The bytes here are v0.20.1.
- Licence: the algorithm and the LUTs are SMAA by Jorge Jimenez, Jose I. Echevarria, Belen Masia, Fernando Navarro and Diego Gutierrez, 2013, MIT (notice kept in `smaa.wgsl`). Bevy's wrapper (`crates/bevy_anti_alias`, `license = "MIT OR Apache-2.0"`) is used here under MIT. In this v0.20.1 snapshot, `LICENSE-MIT` and `crates/bevy_anti_alias/LICENSE-MIT` start at the permission grant and do not add a copyright-holder line. The "Copyright (c) 2020 Carter Anderson" line above belongs to the auto-exposure note, not to SMAA.
- Here: `crates/agf-render/src/smaa.wgsl`, `crates/agf-render/src/smaa.rs`, `crates/agf-render/src/smaa_area_lut.bin` (179200 bytes, RG8, SHA-256 35065cef2a02cabcad711d6bf430239ae64e27d71c4e4fa06f29cce2c992f0d2), `crates/agf-render/src/smaa_search_lut.bin` (1024 bytes, R8, SHA-256 3694eae5e9d44b8ebb4415a13f8c7b94dc08a2fc86658434d771c4610fe5744d). World field `render.smaa`. Default off.
- Changes: no stencil; one WGSL module instead of three `@if` variants; preset constants in a uniform (Low 0.15/4, Medium 0.1/8, High 0.1/16 with 8 diagonal steps and corner rounding 25, Ultra 0.05/32 with 16 diagonal steps and corner rounding 25 — the Ultra diagonal count follows the WESL preset, not the stale "8" in Bevy's enum doc); search loops have a trip cap above Ultra (40 orthogonal, 24 diagonal); edge taps use `textureSampleLevel` and the edge target returns `vec2` for `Rg8Unorm`; the first diagonal search keeps the HLSL `.yw` swizzle (Bevy's WESL stored `d.y` in the `.z` slot and dropped the first end flag); neighborhood blend stays in gamma because `final_sdr` is `Rgba8Unorm`; full-resolution targets (a color copy, an `Rg8Unorm` edge target, an `Rgba8Unorm` blend target) plus the two LUTs and a 1×1 placeholder are created only while the preset is not off. No terrain or model texture slots were added.

  The LUTs originate from the [iryoku/smaa reference textures](https://github.com/iryoku/smaa/tree/master/Textures)
  by Jimenez et al. (MIT; the full SMAA notice is in `crates/agf-render/src/smaa.wgsl`).
  The immediate source is the two KTX2 files in [Bevy v0.20.1's `crates/bevy_anti_alias/src/smaa/`](https://github.com/bevyengine/bevy/tree/a0577b5c6a7b208719dd761c5c6a7a539e472a97/crates/bevy_anti_alias/src/smaa).
  To reproduce the `.bin` files, set `BEVY_ROOT` to a checkout of that exact commit and
  run the following from the AGF repository root with Python 3 and `zstd` available. The
  [KTX2 level index](https://registry.khronos.org/KTX/specs/2.0/ktxspec.v2.html#_level_index)
  supplies the compressed byte range and decoded length; keep the decoded rows as-is
  (no container headers, swizzle, vertical flip, or row padding).

  ```sh
  python3 - "$BEVY_ROOT/crates/bevy_anti_alias/src/smaa" <<'PY'
  import hashlib, pathlib, struct, subprocess, sys

  src = pathlib.Path(sys.argv[1])
  for label, w, h, vk_format, channels in [("Area", 160, 560, 16, 2), ("Search", 64, 16, 9, 1)]:
      ktx = (src / f"SMAA{label}LUT.ktx2").read_bytes()
      assert ktx[:12] == b"\xabKTX 20\xbb\r\n\x1a\n"
      assert struct.unpack_from("<9I", ktx, 12) == (vk_format, 1, w, h, 0, 0, 1, 1, 2)
      offset, length, decoded_length = struct.unpack_from("<3Q", ktx, 80)
      raw = subprocess.run(["zstd", "-dc"], input=ktx[offset:offset+length],
                           stdout=subprocess.PIPE, check=True).stdout
      assert len(raw) == decoded_length == w * h * channels
      shipped = pathlib.Path(f"crates/agf-render/src/smaa_{label.lower()}_lut.bin")
      assert raw == shipped.read_bytes(), shipped
      print(hashlib.sha256(raw).hexdigest(), shipped)
  PY
  ```

  Bevy's [MIT notice at this commit](https://github.com/bevyengine/bevy/blob/a0577b5c6a7b208719dd761c5c6a7a539e472a97/LICENSE-MIT):

  > MIT License
  >
  > Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:
  >
  > The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.
  >
  > THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

### Bevy VBAO / SSAO (Visibility Bitmask AO, Multi-Bounce AO, Spatial Denoise)

- Source: https://github.com/bevyengine/bevy tag `v0.20.1` (commit `a0577b5c`): `crates/bevy_pbr/src/ssao/` (`ssao.wesl`, `spatial_denoise.wesl`, `utils.wesl`, `mod.rs`). Version note: ported directly from the desk's Bevy `v0.20.1` (`a0577b5c`) checkout and rewritten from `.wesl` to plain WGSL; the underlying VBAO visibility-bitmask algorithm, Hilbert+R2 noise, Jimenez 2016 multi-bounce polynomial, and 3×3 bilateral spatial denoise are unchanged since Bevy `v0.19.1` (`.wgsl`), with `v0.20` migrating the shader syntax from `.wgsl` (`#import`/`#ifdef`) to `.wesl` (`import`/`@if`).
- Licence: dual MIT OR Apache-2.0 (Bevy, used under MIT; notice in the Bevy section above: `Copyright (c) 2020 Carter Anderson`, `LICENSE-MIT` / `LICENSE-APACHE` at commit `a0577b5c`). Upstream `ssao.wesl` is derived from Intel XeGTAO v1.30 (MIT License, Copyright (c) 2021 Intel Corporation, https://github.com/GameTechDev/XeGTAO) and Therrien & Levesque 2023 ("Screen Space Indirect Lighting with Visibility Bitmask", arXiv:2301.11376); `utils.wesl` implements Jimenez et al. 2016 multi-bounce AO (SIGGRAPH 2016, slide 78).
- Taken (port, rewritten from WESL to plain WGSL for this engine):
  - Visibility bitmask sector horizon update (`updateSectors`, `processSample`, `countOneBits`) with constant object thickness (`vbao_thickness_m`, default 0.25 m);
  - 64×64 Hilbert curve + R2 quasi-random spatial noise (`hilbert_index` in `mod.rs`, `load_noise` in `ssao.wesl`);
  - Jimenez 2016 multi-bounce diffuse AO cubic polynomial (`ssao_multibounce` in `utils.wesl`);
  - Slope-adjusted depth edge weighting and centered 3×3 bilateral spatial denoise (`calculate_neighboring_depth_differences` in `ssao.wesl`, `spatial_denoise` in `spatial_denoise.wesl`).
- Changes: world-space position/normal reconstruction (handles perspective and orthographic cameras uniformly); conventional depth (near 0, far 1) with small normal depth bias; 64×64 Hilbert index evaluated in WGSL ALU instead of an extra LUT texture (zero new textures); full 32-bit sector bitmask per slice with exact `acos`, unbiased `round` sector span (avoids flat-plane quantization bias), and XeGTAO smooth distance falloff (`gtao_radius_m`); half-resolution 3 slices × 3 steps/side; 3×3 denoise extended with joint prepass normal dot-product weighting (`pow(saturate(dot(n_c, n_q)), 8)`) reusing the already-bound `normal_tex`; `base_color` clamped with `saturate` inside `ssao_multibounce`; VBAO resolve and denoise have separate fragment entry points; the optional multi-bounce diffuse function is only assembled into the enabled color pipeline. Both settings default off and neither reserves a feature bit.
- Here: `crates/agf-render/src/realism_vbao.wgsl` (`vbao_acos`, `vbao_hilbert_index`, `vbao_noise`, `vbao_update_sectors`, `vbao_process_sample`, `vbao`, `blur_normal_aware`), `crates/agf-render/src/lighting_vbao.wgsl` (`ssao_multibounce`), `crates/agf-render/src/realism.rs`, `crates/agf-render/src/realism_types.wgsl`, `crates/agf-render/src/lib.rs`, `crates/agf-assets/src/world.rs` (`RealismDesc`), `crates/agf-client/src/world_builder.rs`.

### Bevy atmosphere (Hillaire 2020 LUTs)

- Source: https://github.com/bevyengine/bevy tag `v0.19.1` (commit b56fc29d3016e641754765244b5ba3f9cc504671; the last release whose shaders are plain `.wgsl`, v0.20 moved them to `.wesl`), read 2026-11-25 from a shallow sparse checkout: `crates/bevy_pbr/src/atmosphere/` (`functions.wgsl`, `transmittance_lut.wgsl`, `multiscattering_lut.wgsl`, `sky_view_lut.wgsl`, `aerial_view_lut.wgsl`, `render_sky.wgsl`, `bruneton_functions.wgsl`, `mod.rs`), `crates/bevy_light/src/atmosphere.rs` (Earth medium).
- Licence: dual MIT OR Apache-2.0, checked in that tree (`Cargo.toml` `license = "MIT OR Apache-2.0"`, `LICENSE-MIT`, `LICENSE-APACHE`); used here under MIT, notice as in the Bevy section above.
- Bruneton parameterisation: Bevy's `bruneton_functions.wgsl` carries Eric Bruneton's notice for the transmittance-LUT mapping and the ray/sphere distance helpers, which we port too:

  > Copyright (c) 2017 Eric Bruneton. All rights reserved. Precomputed Atmospheric Scattering, Copyright (c) 2008 INRIA. All rights reserved.
  >
  > Redistribution and use in source and binary forms, with or without modification, are permitted provided that the following conditions are met: 1. Redistributions of source code must retain the above copyright notice, this list of conditions and the following disclaimer. 2. Redistributions in binary form must reproduce the above copyright notice, this list of conditions and the following disclaimer in the documentation and/or other materials provided with the distribution. 3. Neither the name of the copyright holders nor the names of its contributors may be used to endorse or promote products derived from this software without specific prior written permission.
  >
  > THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.

- Taken (port, rewritten for this engine): the four compute passes (transmittance, multiple scattering with the 64-direction S2 sequence and workgroup reduction, sky-view with the horizon-dense latitude mapping, aerial-view froxels in log space with the first-slice fade), the in-scattering integration (energy-conserving step), the Bruneton transmittance-LUT mapping, the solar-disc radiance as illuminance over solid angle.
- Changed: analytic Rayleigh/Mie/ozone densities with Hillaire's Earth values instead of Bevy 0.19's medium LUTs (0.19's `ScatteringMedium::earth` swaps the Mie absorption and scattering coefficients); the multiple-scattering LUT uses a unit sun direction `(0, μ, -√(1-μ²))` (0.19 normalises `(0, μ, -1)`); ground term divided by π as in Hillaire's reference; texel-centre sky-view mapping; march samples stand for whole segments at their midpoints (Bevy 0.19 steps `dt = t_i - t_{i-1}` with the sample 0.3 into the next segment, which evaluates the density at the far end of each segment and underestimates optical depth, e.g. 15 % Rayleigh at 40 steps); quadratic sample spacing in the sky-view march; aerial transmittance evaluated in closed form at the consumer; every LUT is per unit top-of-atmosphere sun illuminance; a CPU mirror of the transmittance for the direct sun.
- Here: `crates/agf-render/src/atmosphere.wgsl`, `crates/agf-render/src/atmosphere.rs`, consumers `crates/agf-render/src/outdoor.wgsl` (`sky_view_uv`, `atmos_sky`), `crates/agf-render/src/lighting.wgsl` (`apply_aerial_lut`). ADR-037, docs/08 §8.3o.

### AMD FidelityFX Super Resolution 1.0 (FSR 1.0 EASU + RCAS)

- Source: https://github.com/GPUOpen-Effects/FidelityFX-FSR (`ffx-fsr/ffx_fsr1.h`).
- Licence: MIT (`license.txt`), Copyright (c) 2021 Advanced Micro Devices, Inc.
- Taken (clean-room WGSL port of the published MIT EASU and RCAS algorithms): 12-tap cross-footprint directional gradient/anisotropy estimation (`FsrEasuSetF`), anisotropic Lanczos2 approximation (`FsrEasuTapF`) with 2×2 anti-ringing clamp, and 5-tap contrast-adaptive sharpening with per-channel clipping limiters (`FsrRcasF`, `FSR_RCAS_LIMIT = 0.1875`).
- Changed: rewritten as pure WGSL compute shaders (`easu_main`, `rcas_main`) operating on `Rgba16Float` HDR targets via an exact reversible perceptual tonemap (`p = sqrt(c / (1 + max3(c)))`) so spatial upscaling runs before DoF, bloom, tonemapping, and SMAA across DX12, Vulkan, and Metal without external SDK binaries.
- Here: `crates/agf-render/src/fsr1.wgsl`, `crates/agf-render/src/upscale.rs`, `crates/agf-render/src/lib.rs`, `crates/agf-assets/src/world.rs`, `schemas/agf-world-v0.1.schema.json`. docs/08 §8.3s.

### Filament (AgX, Showcase S07)

- Source: [google/filament at 863e7d72420e](https://github.com/google/filament/tree/863e7d72420e), `filament/src/ToneMapper.cpp` (AgX tone mapper and look), `filament/src/ColorSpaceUtils.h` (colour-space matrices) and `filament/src/details/ColorGrading.cpp` (linear Rec.2020 workflow).
- Copyright (C) 2021 The Android Open Source Project. Licensed under the Apache License, Version 2.0. The text of the licence is included in [the repository's Apache-2.0 notice](assets/fonts/NOTICE).
- Modified: ported to WGSL and Rust; precombined the Rec.2020/sRGB transforms and precomputed the outset inverse. Unlike Filament, saturation uses the post-CDL luma; the sigmoid-space ASC CDL accepts world overrides; the saturation boost is reduced when it would move otherwise in-gamut colours out of gamut. Display output is clamped to the engine's SDR range.
- Filament credits Blender's AgX and EaryChow for the Rec.2020 AgX matrices and notes that the fit/look were adapted from the iolite-engine article. No separate licence for that article has been verified. This attribution does not relicense the pre-existing compatibility path.

### Bevy volumetric fog (`bevy_pbr::volumetric_fog`)

- Source: Bevy tag `v0.20.1`, [commit `a0577b5c6a7b208719dd761c5c6a7a539e472a97`](https://github.com/bevyengine/bevy/commit/a0577b5c6a7b208719dd761c5c6a7a539e472a97), `crates/bevy_pbr/src/volumetric_fog/` (`mod.rs`, `render.rs`, `volumetric_fog.wesl`) and `crates/bevy_light/src/volumetric.rs`.
- Licence: dual MIT OR Apache-2.0 (used here under MIT; same MIT notice as the Bevy section above).
- Taken (port, rewritten in plain WGSL for this engine's `SunShaftsPass` and 4-cascade CSM): 6-plane AABB fog-volume slab raytracing (`far_planes` / `aabb_slab_planes`), view-space-Z cascade selection (`get_cascade_index`) with out-of-bounds zero-attenuation semantics, sun-direction `shadow_depth_bias`, hardware 2×2 PCF shadow-map raymarch, Henyey-Greenstein phase function (`FRAC_4_PI`), Beer-Lambert absorption/scattering extinction with `light_attenuation = exp(-sigma_t * bounding_radius)`, interleaved-gradient-noise jitter, early transmittance cutoff (`< 0.001`), and `VolumetricFog` / `FogVolume` parameters (`absorption`, `scattering`, `density_factor`, `fog_color`, `light_tint`, `light_intensity`, `ambient_color`, `ambient_intensity`, `jitter`, `steps`).
- Changed: adapted to rge's standard-Z (`[0, 1]`) 4-cascade CSM and linear-HDR `One + SrcAlpha * dst` blend; added out-of-bounds cascade fallback (`c -> c+1`) before returning 0, optional height attenuation and camera-anchored fallback bounds when no explicit `volume_min`/`volume_max` AABB is authored, near-cascade step focus (`near_focus`) with exact local `ds` integration, energy-conserving step scattering `(sigma_s / sigma_t) * (1 - exp(-sigma_t * ds))`, cloud shadow transmission (`cloud_vis_at`), and diagnostic debug views (`visibility`, `occlusion_mask`, `cascade`, `inscatter`). Point/spot volumetric lights and 3D density textures are not ported yet.
- Here: `crates/agf-render/src/sun_shafts.rs`, `crates/agf-render/src/sun_shafts.wgsl`, world schema/builder wiring in `crates/agf-assets/src/world.rs`, `crates/agf-client/src/world_builder.rs`, `schemas/agf-world-v0.1.schema.json`.

## 8 DirectX Shader Compiler (dxcompiler.dll), Windows

WARMSTART entry (DX12 shader compiler switch).

- Shipped with the Windows playable build (next to `agf.exe`, licence files in `licenses\dxc\`): `bin\x64\dxcompiler.dll` (sha256 `0689e2fe…2bfc59`, file version 1.9.2609.5) from the official DirectXShaderCompiler release v1.9.2609 (`dxc_2026_09_29.zip`, Microsoft's GitHub, sha256 `ad31b1fc8443175d204f77a611fdb3ef2ec42759bdc2f1167368de24a4a7e7f1`). Fetched on the owner's go-ahead; on leehowpc at `E:\rge\tools\dxc\1.9.2609\`; the packaging (`logs/lpc-play-pack.ps1`, outside the repository) pins its hash. Not in this repository.
- Licence: `LICENSE-LLVM.txt`, University of Illinois/NCSA Open Source License (LLVM release licence), and `LICENCE-MIT.txt` (MIT, Copyright (c) Microsoft Corporation). Binary redistribution is permitted when the copyright notice, conditions and disclaimers are reproduced in the documentation or materials shipped with it (we ship both licence files) and the LLVM/UIUC names are not used to endorse the product.
- `dxil.dll` is **not** shipped. It is under the Microsoft DirectX Shader Compiler terms (`LICENSE-MS.txt`), whose redistribution right covers files "listed in the distributables file list in the software", and the release archive contains no such list. It is not needed: on leehowpc (RTX 5080, driver 621.40) DXC 1.9.2609 without any dxil.dll on the search path rendered hero_castle pixel-identically to the run with dxil.dll and to the Windows SDK's DXC 1.8.2502 (docs/09 §10.3). As a safety net for other drivers, agf compiles one test pipeline at start-up when no dxil.dll sits next to dxcompiler.dll and falls back to FXC for the session, with one log line, if that fails. The lane keeps using the SDK's DXC with its dxil.dll.
- Fallbacks: without a usable DXC (missing, older than 1.8.2502 which wgpu 30 rejects, or failing the test pipeline) agf uses FXC (`d3dcompiler_47.dll`, part of Windows) and logs one line. The Windows SDK's redistributable `Redist\D3D\x64` copy is DXC 10.0.19041, too old, and is not used. `crates/agf-render/src/lib.rs` (`dx12_compiler_choice`, `dx12_compiler_validated`, `dxc_pipeline_ok`, `find_dxc`).

## 8 Asset sources (packs only, never in this repository)

| Source | Licence (verified at) | Used in | Notes |
|---|---|---|---|
| Quaternius, Universal Animation Library [Standard] (UAL1) | CC0-1.0 — https://quaternius.com/packs/universalanimationlibrary.html ("License CC0", links creativecommons.org/publicdomain/zero/1.0/) and `License.txt` inside the download | pack `humanoid-anim-ual` | Free Standard upload on https://quaternius.itch.io/universal-animation-library (15,904,933 B zip, sha256 `cc73fc4e…37724`). Pro/Source uploads are paid and not used. |
| Quaternius, Universal Animation Library 2 [Standard] (UAL2) | CC0-1.0 — https://quaternius.com/packs/universalanimationlibrary2.html and `License.txt` inside the download | pack `humanoid-anim-ual` | Free Standard upload on https://quaternius.itch.io/universal-animation-library-2 (18,735,003 B zip, sha256 `4008ea20…f2a68`). |

## 9 Design references (no code copied, not linked)

| Project | Licence (verified at) | What we took |
|---|---|---|
| ozz-animation (Guillaume Blanc) | MIT — https://github.com/guillaumeblanc/ozz-animation/blob/master/LICENSE.md | Pipeline shape for `agf_core::retarget`: fixed-rate local sampling, local-to-model, model-space work, back to local keys. |
| ozz-animation-rs (SlimeYummy) | MPL-2.0 — https://github.com/SlimeYummy/ozz-animation-rs/blob/master/LICENSE.txt | Read only as a reference (MPL-2.0 and nightly `core-simd`; not a dependency). |
| three.js `SkeletonUtils.retarget` | MIT — https://github.com/mrdoob/three.js/blob/dev/LICENSE | Per-bone bind offset in world space and hip-position scaling. |
