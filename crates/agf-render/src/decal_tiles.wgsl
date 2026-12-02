// Decal tile lists (docs/08 §8.3e): one 16x16 workgroup per 16x16-pixel screen tile. The tile's
// prepass depth range spans a frustum slab; every visible decal whose box overlaps the slab is
// marked in a bitmask (order-independent atomics), and the first DECAL_TILE_STRIDE - 1 marked
// decals in visible-list order (= CPU priority order) are written out. Deterministic.
const MAX_VISIBLE: u32 = 4096u;
const MASK_WORDS: u32 = 128u;

@group(0) @binding(0) var<uniform> camera: CameraGpu;
@group(0) @binding(1) var<uniform> realism: RealismGpu;
@group(0) @binding(2) var depth_tex: texture_depth_2d;
@group(0) @binding(3) var<uniform> surface: SurfaceGpu;
@group(0) @binding(4) var<storage, read> decals: array<DecalGpu>;
// [count, decal index ...] of the decals that survived CPU frustum / distance culling.
@group(0) @binding(5) var<storage, read> visible: array<u32>;
@group(0) @binding(6) var<storage, read_write> tiles: array<u32>;

var<workgroup> zmin_bits: atomic<u32>;
var<workgroup> zmax_bits: atomic<u32>;
var<workgroup> mask: array<atomic<u32>, MASK_WORDS>;
var<workgroup> word_offset: array<u32, MASK_WORDS>;

fn world_at(px: vec2f, depth: f32) -> vec3f {
    let t = (px - realism.viewport.xy) / realism.viewport.zw;
    let p = camera.inverse_view_proj * vec4f(t.x * 2.0 - 1.0, 1.0 - t.y * 2.0, depth, 1.0);
    return p.xyz / p.w;
}

@compute @workgroup_size(16, 16)
fn build_tiles(@builtin(workgroup_id) wg: vec3u, @builtin(local_invocation_index) lid: u32) {
    if lid == 0u {
        atomicStore(&zmin_bits, 0x7f7fffffu);
        atomicStore(&zmax_bits, 0u);
    }
    if lid < MASK_WORDS {
        atomicStore(&mask[lid], 0u);
    }
    workgroupBarrier();

    let tile_px = realism.viewport.xy + vec2f(wg.xy) * DECAL_TILE;
    let lp = vec2f(f32(lid % 16u), f32(lid / 16u));
    let px = tile_px + lp + vec2f(0.5);
    let size = vec2f(textureDimensions(depth_tex));
    let vp_hi = realism.viewport.xy + realism.viewport.zw;
    if all(px < vp_hi) && all(px < size) {
        let d = textureLoad(depth_tex, vec2i(px), 0);
        if d < 1.0 {
            // Non-negative floats order like their bit patterns.
            atomicMin(&zmin_bits, bitcast<u32>(d));
            atomicMax(&zmax_bits, bitcast<u32>(d));
        }
    }
    workgroupBarrier();

    let z0 = bitcast<f32>(atomicLoad(&zmin_bits));
    let z1 = bitcast<f32>(atomicLoad(&zmax_bits));
    let n = min(visible[0], MAX_VISIBLE);
    // No prepass depth in the tile (sky only): z0 stays above z1 and the tile list is empty.
    if z0 <= z1 {
        let lo = tile_px;
        let hi = min(tile_px + vec2f(DECAL_TILE), vp_hi);
        var corners: array<vec3f, 8>;
        corners[0] = world_at(vec2f(lo.x, lo.y), z0);
        corners[1] = world_at(vec2f(hi.x, lo.y), z0);
        corners[2] = world_at(vec2f(lo.x, hi.y), z0);
        corners[3] = world_at(vec2f(hi.x, hi.y), z0);
        corners[4] = world_at(vec2f(lo.x, lo.y), z1);
        corners[5] = world_at(vec2f(hi.x, lo.y), z1);
        corners[6] = world_at(vec2f(lo.x, hi.y), z1);
        corners[7] = world_at(vec2f(hi.x, hi.y), z1);
        for (var j = lid; j < n; j += 256u) {
            let dec = decals[visible[1u + j]];
            var bmin = vec3f(1e30);
            var bmax = vec3f(-1e30);
            for (var c = 0; c < 8; c++) {
                let l = decal_local(dec, corners[c]);
                bmin = min(bmin, l);
                bmax = max(bmax, l);
            }
            // Slab AABB in decal space against the unit box (conservative; the main pass tests
            // every pixel exactly).
            if all(bmin <= vec3f(0.5)) && all(bmax >= vec3f(-0.5)) {
                atomicOr(&mask[j / 32u], 1u << (j % 32u));
            }
        }
    }
    workgroupBarrier();

    if lid < MASK_WORDS {
        word_offset[lid] = countOneBits(atomicLoad(&mask[lid]));
    }
    workgroupBarrier();
    if lid == 0u {
        var run = 0u;
        for (var k = 0u; k < MASK_WORDS; k++) {
            let c = word_offset[k];
            word_offset[k] = run;
            run += c;
        }
        let tile_index = wg.y * surface.flags.z + wg.x;
        tiles[tile_index * DECAL_TILE_STRIDE] = min(run, DECAL_TILE_STRIDE - 1u);
    }
    workgroupBarrier();
    if lid < MASK_WORDS {
        var bits = atomicLoad(&mask[lid]);
        var slot = word_offset[lid];
        let base = (wg.y * surface.flags.z + wg.x) * DECAL_TILE_STRIDE + 1u;
        loop {
            if bits == 0u || slot >= DECAL_TILE_STRIDE - 1u {
                break;
            }
            let b = firstTrailingBit(bits);
            bits &= bits - 1u;
            tiles[base + slot] = visible[1u + lid * 32u + b];
            slot += 1u;
        }
    }
}
