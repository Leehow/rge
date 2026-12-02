// Probe bake, step 1b (ADR-021): average one cascade's integer voxel accumulators into two packed
// words per voxel at that cascade's base in the shared voxel buffer:
//   word 0: bit 31 occupied, 30 foliage, 29 two-sided, 16..27 octahedral normal (6 + 6),
//           0..15 rgb565 albedo
//   word 1: emission, 10 bits per channel, coded as sqrt(e / 64)

struct GiResolveGpu {
    dims: vec4u, // xyz = voxels per axis, w = voxel count
    base: vec4u, // x = first voxel of this cascade in `packed`
};
@group(0) @binding(0) var<uniform> params: GiResolveGpu;
@group(0) @binding(1) var<storage, read> accum: array<u32>;
@group(0) @binding(2) var<storage, read_write> packed: array<u32>;

fn oct_encode(n_in: vec3f) -> vec2f {
    let n = n_in / max(abs(n_in.x) + abs(n_in.y) + abs(n_in.z), 1e-6);
    if n.z >= 0.0 {
        return n.xy;
    }
    return (1.0 - abs(n.yx)) * select(vec2f(-1.0), vec2f(1.0), n.xy >= vec2f(0.0));
}

@compute @workgroup_size(64)
fn gi_resolve(@builtin(global_invocation_id) id: vec3u) {
    let i = id.x + id.y * 65535u * 64u;
    if i >= params.dims.w {
        return;
    }
    let a = i * 6u;
    let o = (params.base.x + i) * 2u;
    let a1 = accum[a + 1u];
    let count = a1 >> 16u;
    if count == 0u {
        packed[o] = 0u;
        packed[o + 1u] = 0u;
        return;
    }
    let a0 = accum[a];
    let a2 = accum[a + 2u];
    let a3 = accum[a + 3u];
    let k = 1.0 / f32(count);
    let albedo = vec3f(f32(a0 & 0xffffu), f32(a0 >> 16u), f32(a1 & 0xffffu)) * (k / 63.0);
    let n = (vec3f(f32(a2 & 0xffffu), f32(a2 >> 16u), f32(a3 & 0xffffu)) * (k / 62.0)) * 2.0 - vec3f(1.0);
    let len = length(n);
    // Opposite faces inside one voxel (a wall thinner than a voxel) cancel: shade it two-sided.
    let two_sided = len < 0.35;
    let foliage = (a3 >> 16u) * 2u > count;
    let e = oct_encode(select(n / max(len, 1e-6), vec3f(0.0, 1.0, 0.0), len < 1e-4));
    let q = vec2u(round((clamp(e, vec2f(-1.0), vec2f(1.0)) * 0.5 + vec2f(0.5)) * 63.0));
    let c = vec3u(round(clamp(albedo, vec3f(0.0), vec3f(1.0)) * vec3f(31.0, 63.0, 31.0)));
    var w = 0x80000000u | (q.x << 16u) | (q.y << 22u) | (c.x << 11u) | (c.y << 5u) | c.z;
    if foliage {
        w |= 0x40000000u;
    }
    if two_sided {
        w |= 0x20000000u;
    }
    packed[o] = w;
    // Emission: averaged sqrt codes, kept in the same code for the trace to square.
    let a4 = accum[a + 4u];
    let a5 = accum[a + 5u];
    let em = vec3f(f32(a4 & 0xffffu), f32(a4 >> 16u), f32(a5)) * (k / 63.0);
    let eq = vec3u(round(clamp(em, vec3f(0.0), vec3f(1.0)) * 1023.0));
    packed[o + 1u] = eq.x | (eq.y << 10u) | (eq.z << 20u);
}
