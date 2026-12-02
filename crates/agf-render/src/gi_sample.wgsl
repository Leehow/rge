// Irradiance probe cascades (P-3, ADR-021; docs/08 §8.3h): lookup shared by the half-res GI
// resolve in the GTAO pass (GI_GROUP = 1) and the probe trace (GI_GROUP = 2).
//
// Each cascade is a camera-centred grid of probes on the world lattice `cell × spacing`, stored
// toroidally (texel = cell mod dims) in four RGBA16F 3D textures and sampled with hardware
// trilinear filtering (repeat addressing makes the wrap seam filter between true neighbours):
//   vis   = L1 of sky visibility (cosine-weighted visible fraction = dot(vis, (1, n)))
//   r/g/b = L1 of the non-sky radiance (sun bounce + local lights) as irradiance / pi.

struct GiCascadeGpu {
    origin: vec4f, // xyz = probe-box minimum corner (world), w = spacing m
    dims: vec4f,   // xyz = probes per axis, w = edge fade in cells
};
struct GiGpu {
    counts: vec4u, // x = cascades, y = 1: probes hold data, zw reserved
    bias: vec4f,   // x = normal bias, y = view bias (fractions of the spacing), z = intensity
    cascades: array<GiCascadeGpu, 3>,
};
@group(GI_GROUP) @binding(0) var<uniform> gi: GiGpu;
@group(GI_GROUP) @binding(1) var gi_sampler: sampler;
@group(GI_GROUP) @binding(2) var gi_vis0: texture_3d<f32>;
@group(GI_GROUP) @binding(3) var gi_r0: texture_3d<f32>;
@group(GI_GROUP) @binding(4) var gi_g0: texture_3d<f32>;
@group(GI_GROUP) @binding(5) var gi_b0: texture_3d<f32>;
@group(GI_GROUP) @binding(6) var gi_vis1: texture_3d<f32>;
@group(GI_GROUP) @binding(7) var gi_r1: texture_3d<f32>;
@group(GI_GROUP) @binding(8) var gi_g1: texture_3d<f32>;
@group(GI_GROUP) @binding(9) var gi_b1: texture_3d<f32>;
@group(GI_GROUP) @binding(10) var gi_vis2: texture_3d<f32>;
@group(GI_GROUP) @binding(11) var gi_r2: texture_3d<f32>;
@group(GI_GROUP) @binding(12) var gi_g2: texture_3d<f32>;
@group(GI_GROUP) @binding(13) var gi_b2: texture_3d<f32>;

fn gi_fetch(k: u32, uvw: vec3f) -> mat4x4f {
    switch k {
        case 0u: {
            return mat4x4f(
                textureSampleLevel(gi_vis0, gi_sampler, uvw, 0.0), textureSampleLevel(gi_r0, gi_sampler, uvw, 0.0),
                textureSampleLevel(gi_g0, gi_sampler, uvw, 0.0), textureSampleLevel(gi_b0, gi_sampler, uvw, 0.0));
        }
        case 1u: {
            return mat4x4f(
                textureSampleLevel(gi_vis1, gi_sampler, uvw, 0.0), textureSampleLevel(gi_r1, gi_sampler, uvw, 0.0),
                textureSampleLevel(gi_g1, gi_sampler, uvw, 0.0), textureSampleLevel(gi_b1, gi_sampler, uvw, 0.0));
        }
        default: {
            return mat4x4f(
                textureSampleLevel(gi_vis2, gi_sampler, uvw, 0.0), textureSampleLevel(gi_r2, gi_sampler, uvw, 0.0),
                textureSampleLevel(gi_g2, gi_sampler, uvw, 0.0), textureSampleLevel(gi_b2, gi_sampler, uvw, 0.0));
        }
    }
}

struct GiSample {
    rad: vec3f,  // non-sky irradiance / pi
    vis: f32,    // cosine-weighted sky visibility around n
    vis_l1: vec4f, // blended L1 of the visibility (c0, c1): c1 / c0 points to the open sky
};

// Probe lookup at `x` with normal `n`, `v` toward the viewer. Finest cascade first, each fading
// out over its last cells into the next; outside every cascade: open sky, no bounce.
fn gi_lookup_full(x: vec3f, n: vec3f, v: vec3f) -> GiSample {
    let open = vec4f(1.0, 0.0, 0.0, 0.0);
    if gi.counts.y == 0u {
        return GiSample(vec3f(0.0), 1.0, open);
    }
    var rad = vec3f(0.0);
    var vis = 0.0;
    var l1 = vec4f(0.0);
    var rem = 1.0;
    let basis = vec4f(1.0, n);
    for (var k = 0u; k < min(gi.counts.x, 3u); k++) {
        let c = gi.cascades[k];
        let s = c.origin.w;
        let p = x + (n * gi.bias.x + v * gi.bias.y) * s;
        let u = (p - c.origin.xyz) / s;
        let d = min(u, c.dims.xyz - vec3f(1.0) - u);
        let w = saturate(min(d.x, min(d.y, d.z)) / max(c.dims.w, 1e-3));
        if w <= 0.0 {
            continue;
        }
        let t = gi_fetch(k, (p / s + vec3f(0.5)) / c.dims.xyz);
        let rgb = max(vec3f(dot(t[1], basis), dot(t[2], basis), dot(t[3], basis)), vec3f(0.0));
        let ww = rem * w;
        rad += ww * rgb * gi.bias.z;
        vis += ww * saturate(dot(t[0], basis));
        l1 += ww * t[0];
        rem *= 1.0 - w;
        if rem <= 1e-3 {
            break;
        }
    }
    return GiSample(rad, vis + rem, l1 + rem * open);
}

// (non-sky irradiance / pi in rgb, sky visibility in a).
fn gi_lookup(x: vec3f, n: vec3f, v: vec3f) -> vec4f {
    let g = gi_lookup_full(x, n, v);
    return vec4f(g.rad, g.vis);
}
