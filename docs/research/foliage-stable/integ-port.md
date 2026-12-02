# Slice A: stable foliage alpha

Base: `441fcc97011e0c4b0e4e555d497cfef2e3d93b59` (`origin/claude/realism-2` at intake).
The [review patch](integ-port.diff) contains only `crates/` and `Cargo.*` relative to that base.
It uses zero lines of diff context; use `git apply --unidiff-zero --check` on the base when checking applicability.

| Source | Target hunks and integration decisions |
| --- | --- |
| `5a5338fa` | `agf-core/src/mesh.rs`: deterministic RGBA8 cutoff correction. `agf-render/src/mips.rs` and `models.rs`: per-material albedo cutout mips, per-view impostor albedo/normal mip bounds, texture cache keyed by mip kind; raw mip reductions no longer borrow a level while replacing it. Default upload still takes the existing `Srgb` / `Normal` / `Linear` routes. |
| `5a5338fa` | `agf-render/src/{model,impostor}.wgsl`, `models.rs` and `lib.rs`: opt-in stable entry points and paired LOD masks in the current cold, ambient-wind and hot pipelines. Preserve the target wind specialization, shadow pipelines, and the legacy hardware alpha-to-coverage / dither path. |
| `5a5338fa` | `agf-client/src/{startup,scene_gate}.rs`: independent flags and still-only black/white coverage probe. No river-specific example runner, vegetation removal probe, water shader, vector or atlas helper was ported. The GPU hot-vs-cold test from the source is retained in `agf-render/tests/impostor_gpu.rs`. |
| `8b7d3257` | `agf-render/src/models.rs`: frame binding 2 visible to vertex and fragment stages, retaining the target wind bindings. |
| `86645c7a` | `agf-client/src/scene_gate.rs`: qualified `anyhow::ensure!` in the probe guards, including the effective world temporal profile. |
| `abafa415` | `agf-render/src/lib.rs`: use the target's `shader_hot` imports and cold composer for the byte-equality and Naga validation test. No shader-hot registration or implementation change. |
| Integration acceptance | `agf-client/src/resident_session.rs` compares the immutable renderer options and sample count against each request; `agf-render/src/pipeline_cache.rs` keys Vulkan's cache with `stable_foliage`. Tests cover default/probe guards, cache key mismatch, resident A→B→A, and mask partition. |

## Behavior

- Both `--stable-foliage` and `--foliage-coverage-mips` default to OFF. Use both to reproduce the combined source option; use either alone for an isolated comparison. The resident API accepts `stable_foliage` and `foliage_coverage_mips` as booleans on requests, defaulting to false; changes rebuild the renderer rather than reuse old pipelines or texture uploads.
- The LOD mask partitions the available slots: lower bits for the mesh, upper bits for the impostor. The producer supplies complementary weights `1-t` and `t`; rounding is performed from the same impostor weight, with exact ties owned by the impostor. With no MSAA, this is a **hard cut**: mesh `tint.a <= 0.5` is discarded; the paired impostor owns the midpoint. This is separate from texture cutout/raster coverage, which can remove but never add allocated slots. The renderer supports 1× and 4×; the 8× sweep verifies shader arithmetic only.
- [Castaño's alpha mip method](https://www.ludicon.com/castano/blog/articles/computing-alpha-mipmaps/) targets the level-0 texel fraction at each level. Here the correction uses the material's quantized cutoff and breaks alpha ties deterministically; true zero alpha stays zero. Impostor atlas cells keep independent targets, and their mip chains stop before a reduction would cross a cell boundary. The mip-selection test exercises all four flag combinations; the cutout/atlas tests verify texel coverage separately. Only `stable_foliage` chooses sample-mask pipelines and changes their cache key. Explicit masks use WGSL [`sample_mask`](https://www.w3.org/TR/WGSL/#builtin-sample_mask) output, with hardware alpha-to-coverage disabled on those pipelines.
- `--probe-foliage-coverage` is an offline `scene-gate` diagnostic; it requires TAA off, `--profile-frames 0`, no sequence, and no post-skip bit 32. It writes paired `<camera>.foliage-{black,white}.png` files at a linear scale of 0.125. It is rejected by resident requests and does not alter the normal still output.

## Verification gates

Candidate `4f909c82` passed the leehowpc dev-opt build and all 82 executed tests across requests 001–005; see [PC verification](pc-verification.md). The resident A→B→A test verifies device recreation and same-option reuse, not pixel equivalence or Vulkan runtime cache reuse.

After refactor approval, the desk runs the same-host pack-free DX12 release eight-camera 0 px gate with both flags OFF. Source routing is not pixel evidence. No render baseline, generated review images, or gate result is claimed in this port.
