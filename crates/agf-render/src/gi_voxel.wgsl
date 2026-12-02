// Probe bake, step 1 (ADR-021): per cascade, the scene's opaque geometry is rasterised along the
// three axes into a voxel grid and the terrain from above into a height/albedo map. Fragments only
// add to integer accumulators (order independent, so the bake is deterministic). Appended to the
// lighting prelude; only the `*_gi_fs` entry points use bindings 20-22.

struct GiVoxelGpu {
    box_min: vec4f, // xyz = voxel box minimum corner, w = voxel size m
    dims: vec4u,    // xyz = voxels per axis, w reserved
    height: vec4f,  // x = 65535 / box height (terrain map quantisation), yzw reserved
};
// Six u32 per voxel: r | g << 16, b | count << 16, nx | ny << 16, nz | foliage << 16,
// er | eg << 16, eb (6-bit codes per fragment, so a voxel takes 1040 fragments without overflow;
// emission is coded as sqrt(e / 64)).
@group(LIGHT_GROUP) @binding(20) var<storage, read_write> gi_vox_accum: array<atomic<u32>>;
@group(LIGHT_GROUP) @binding(21) var<uniform> gi_vox: GiVoxelGpu;
// One u32 per XZ column: quantised height << 16 | rgb565 albedo (atomicMax keeps the top surface).
@group(LIGHT_GROUP) @binding(22) var<storage, read_write> gi_terrain_map: array<atomic<u32>>;

// Material capture for the terrain bake: `shade_pbr` records the albedo it is asked to shade.
var<private> gi_capture_on: bool = false;
var<private> gi_capture_albedo: vec3f = vec3f(0.0);
// Leaf cards and grass (set by their shaders; reserved for translucency-aware shading).
var<private> gi_translucent: bool = false;

const GI_EMISSION_MAX: f32 = 64.0;

fn gi_voxel_write(world: vec3f, albedo: vec3f, n_in: vec3f, foliage: bool, emission: vec3f) {
    let c = vec3i(floor((world - gi_vox.box_min.xyz) / gi_vox.box_min.w));
    let dims = vec3i(gi_vox.dims.xyz);
    if any(c < vec3i(0)) || any(c >= dims) {
        return;
    }
    let idx = u32((c.z * dims.y + c.y) * dims.x + c.x) * 6u;
    let a = vec3u(round(clamp(albedo, vec3f(0.0), vec3f(1.0)) * 63.0));
    let n = n_in / max(length(n_in), 1e-6);
    let q = vec3u(round((clamp(n, vec3f(-1.0), vec3f(1.0)) * 0.5 + vec3f(0.5)) * 62.0));
    let e = vec3u(round(sqrt(clamp(emission / GI_EMISSION_MAX, vec3f(0.0), vec3f(1.0))) * 63.0));
    atomicAdd(&gi_vox_accum[idx], a.x | (a.y << 16u));
    atomicAdd(&gi_vox_accum[idx + 1u], a.z | (1u << 16u));
    atomicAdd(&gi_vox_accum[idx + 2u], q.x | (q.y << 16u));
    atomicAdd(&gi_vox_accum[idx + 3u], q.z | (select(0u, 1u, foliage) << 16u));
    if any(e > vec3u(0u)) {
        atomicAdd(&gi_vox_accum[idx + 4u], e.x | (e.y << 16u));
        atomicAdd(&gi_vox_accum[idx + 5u], e.z);
    }
}

fn gi_rgb565(c: vec3f) -> u32 {
    let q = vec3u(round(clamp(c, vec3f(0.0), vec3f(1.0)) * vec3f(31.0, 63.0, 31.0)));
    return (q.x << 11u) | (q.y << 5u) | q.z;
}

fn gi_terrain_write(world: vec3f, albedo: vec3f) {
    let c = vec2i(floor((world.xz - gi_vox.box_min.xz) / gi_vox.box_min.w));
    let dims = vec2i(gi_vox.dims.xz);
    if any(c < vec2i(0)) || any(c >= dims) {
        return;
    }
    let h = u32(clamp((world.y - gi_vox.box_min.y) * gi_vox.height.x, 1.0, 65535.0));
    atomicMax(&gi_terrain_map[u32(c.y * dims.x + c.x)], (h << 16u) | gi_rgb565(albedo));
}
