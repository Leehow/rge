// Shared by the lighting prelude and the realism passes (prepass, GTAO, sky IBL bake).
// `RealismGpu.bits.x` (docs/08 §8.3i). Mirrors `realism.rs`; `realism_bits_match_wgsl` checks
// both lists. A new realism switch takes a new bit here; never a new meaning in a `flags` lane.
const REALISM_GI_ON: u32 = 1u;          // probe-cascade GI resolved this frame (P-3b)
const REALISM_SURFACE_ON: u32 = 2u;     // surface decals / weathering active (D-1 / P-9)
const REALISM_CURVATURE_ON: u32 = 4u;   // curvature / concavity term available (D-1 / P-9)
// Bits 4-5: pass type (one value; compare `realism_pass()` against these).
const REALISM_PASS_SHIFT: u32 = 4u;
const REALISM_PASS_MASK: u32 = 48u;
const REALISM_PASS_MAIN: u32 = 0u;      // player / capture frame (same draw path)
const REALISM_PASS_PLANAR: u32 = 16u;   // planar reflection (water, D-2)
const REALISM_PASS_GI_BAKE: u32 = 32u;  // GI terrain voxel raster / probe trace: no screen inputs
const REALISM_PASS_CAPTURE: u32 = 48u;  // offline environment / probe cube capture
const REALISM_RESERVED_MASK: u32 = 4294967240u; // bit 3, bits 6-31; bits.yzw reserved whole

struct RealismGpu {
    flags: vec4u,      // x = screen AO, y = contact shadows, z = sky IBL, w = retired (always 0)
    ao: vec4f,         // x = radius m, y = intensity (power), z = max distance m
    contact: vec4f,    // x = ray length m, y = thickness m, z = texture LOD bias (temporal render
                       // scale), w = hashed-alpha frame seed (0 = off)
    ibl: vec4f,        // x = diffuse strength, y = specular strength, z = max specular lod
    origin: vec4f,     // xyz = eye (perspective) or near-plane centre (ortho); w = 1 perspective
    forward: vec4f,    // xyz = view forward; w = pixels per metre at 1 m (persp) / per metre (ortho)
    viewport: vec4f,   // world viewport x, y, w, h in target pixels
    screen: vec4f,     // xy = target size, zw = half-res AO texture size
    sun: vec4f,        // xyz = direction toward the sun
    bits: vec4u,       // x = REALISM_* feature bits + pass type, yzw reserved
};

fn realism_bit(b: u32) -> bool {
    return (realism.bits.x & b) != 0u;
}

fn realism_pass() -> u32 {
    return realism.bits.x & REALISM_PASS_MASK;
}

// Octahedral unit-vector encoding into [-1, 1]^2 (Rg16Float prepass normals).
fn oct_encode(n_in: vec3f) -> vec2f {
    let n = n_in / max(abs(n_in.x) + abs(n_in.y) + abs(n_in.z), 1e-6);
    if n.z >= 0.0 {
        return n.xy;
    }
    return (1.0 - abs(n.yx)) * select(vec2f(-1.0), vec2f(1.0), n.xy >= vec2f(0.0));
}

fn oct_decode(e: vec2f) -> vec3f {
    var n = vec3f(e, 1.0 - abs(e.x) - abs(e.y));
    let t = saturate(-n.z);
    n.x += select(t, -t, n.x >= 0.0);
    n.y += select(t, -t, n.y >= 0.0);
    return normalize(n);
}

// Direction through a cube-face texel; `uv` in [-1, 1] with v growing down the face rows
// (WebGPU/Vulkan/Metal cube face orientation).
fn cube_dir(face: u32, uv: vec2f) -> vec3f {
    let u = uv.x;
    let v = uv.y;
    var d: vec3f;
    switch face {
        case 0u: { d = vec3f(1.0, -v, -u); }
        case 1u: { d = vec3f(-1.0, -v, u); }
        case 2u: { d = vec3f(u, 1.0, v); }
        case 3u: { d = vec3f(u, -1.0, -v); }
        case 4u: { d = vec3f(u, -v, 1.0); }
        default: { d = vec3f(-u, -v, -1.0); }
    }
    return normalize(d);
}
