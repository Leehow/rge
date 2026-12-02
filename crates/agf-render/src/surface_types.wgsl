// Surface weathering + projected decals (docs/08 §8.3e). Shared by the material prelude and the
// decal tile pass. Layouts mirror `surface.rs` (`SurfaceGpu`, `DecalGpu`).
const DECAL_TILE: f32 = 16.0;
// u32 per tile in the tile list: [count, index 0 .. index DECAL_TILE_STRIDE - 2].
const DECAL_TILE_STRIDE: u32 = 16u;

struct SurfaceGpu {
    flags: vec4u,       // x = decals on, y = weathering on, z = tiles per row, w = tile rows
    grime: vec4f,       // x strength, y height m, z cavity weight, w occlusion weight
    grime_color: vec4f, // rgb multiply colour, w desaturation
    grime_noise: vec4f, // x 1 / noise scale m, y noise amount
    moss: vec4f,        // x strength, y normal-y where moss starts, z 1 / noise scale m, w coverage
    moss_color: vec4f,  // rgb albedo, w roughness
    wet: vec4f,         // x wetness, y puddle coverage, z 1 / puddle scale m, w puddle min normal y
    receivers: vec4u,   // receiver bits (1 terrain, 2 models) for x grime, y moss, z wetness, w puddles
    parallax: vec4f,    // x relief depth m (0 = off), y fade start m, z fade end m, w max steps
    growth: vec4f,      // x north-face moss, y streak darkening, z 1 / streak scale m, w variation (ADR-027)
    growth2: vec4f,     // x 1 / variation scale m, y moss full_up (0 = legacy), z moss slope_noise_rad, w moss edge_softness
};

struct DecalGpu {
    // World -> decal-local rows: local = (dot(row.xyz, world) + row.w), box = [-0.5, 0.5]^3.
    row0: vec4f,
    row1: vec4f,
    row2: vec4f,
    axis_layer: vec4f,  // xyz = projection axis (unit, out of the receiving surface), w = layer
    tint: vec4f,        // rgb tint (linear), a = opacity
    fade: vec4f,        // x = cos(angle fade start), y = cos(angle fade end), zw = distance fade m
    look: vec4f,        // x = blend (0 alpha, 1 multiply), y = roughness weight, z = normal weight, w = wetness
    bits: vec4u,        // x = receiver bits, y = f32 bits of edge_fade, z = flags (bit 0 = road_only)
};

fn decal_local(d: DecalGpu, p: vec3f) -> vec3f {
    return vec3f(dot(d.row0.xyz, p) + d.row0.w, dot(d.row1.xyz, p) + d.row1.w, dot(d.row2.xyz, p) + d.row2.w);
}
