// Probe bake, step 3 (ADR-021): write one cascade's probes into its four RGBA16F 3D textures
// (toroidal: texel = world cell mod dims). Probes that are unbaked or inside geometry are filled
// with the mean of the valid probes in their 3x3x3 neighbourhood (inside the cascade box), so
// trilinear filtering never reads a black or stale probe; with no valid neighbour they read as
// open sky (visibility 1, no bounce). `gi_reset` marks newly exposed cells unbaked.

struct CombineGpu {
    dims: vec4i,   // xyz = probes per axis, w = first probe of this cascade in the buffers
    origin: vec4i, // xyz = world cell of the box minimum corner, w = probes in the reset list
};
@group(0) @binding(0) var<uniform> params: CombineGpu;
@group(0) @binding(1) var<storage, read> probe_vis: array<vec4f>;
@group(0) @binding(2) var<storage, read> probe_rad: array<vec4f>;
@group(0) @binding(3) var<storage, read_write> probe_state: array<vec4f>;
@group(0) @binding(4) var out_vis: texture_storage_3d<rgba16float, write>;
@group(0) @binding(5) var out_r: texture_storage_3d<rgba16float, write>;
@group(0) @binding(6) var out_g: texture_storage_3d<rgba16float, write>;
@group(0) @binding(7) var out_b: texture_storage_3d<rgba16float, write>;
@group(0) @binding(8) var<storage, read> reset_list: array<u32>;

fn wrap(v: vec3i, d: vec3i) -> vec3i {
    return ((v % d) + d) % d;
}

fn index_of(texel: vec3i) -> u32 {
    let d = params.dims.xyz;
    return u32(params.dims.w + (texel.z * d.y + texel.y) * d.x + texel.x);
}

@compute @workgroup_size(4, 4, 4)
fn gi_combine(@builtin(global_invocation_id) id: vec3u) {
    let d = params.dims.xyz;
    let texel = vec3i(id);
    if any(texel >= d) {
        return;
    }
    // World cell held by this texel, and its position inside the box (0..dims-1).
    let rel = wrap(texel - params.origin.xyz, d);
    let i = index_of(texel);
    var vis = vec4f(1.0, 0.0, 0.0, 0.0);
    var r = vec4f(0.0);
    var g = vec4f(0.0);
    var b = vec4f(0.0);
    if probe_state[i].w == 1.0 {
        vis = probe_vis[i];
        r = probe_rad[i * 3u];
        g = probe_rad[i * 3u + 1u];
        b = probe_rad[i * 3u + 2u];
    } else {
        // Valid neighbours weighted toward the darker ones (1 / (key + 0.1)^2 with key = sky
        // visibility + radiance): a probe stuck in a thin wall takes almost only the side that
        // sees less, so the filter does not carry light through it, while neighbours of similar
        // brightness still average.
        var wsum = 0.0;
        var av = vec4f(0.0);
        var ar = vec4f(0.0);
        var ag = vec4f(0.0);
        var ab = vec4f(0.0);
        for (var z = -1; z <= 1; z++) {
            for (var y = -1; y <= 1; y++) {
                for (var x = -1; x <= 1; x++) {
                    let o = vec3i(x, y, z);
                    let q = rel + o;
                    if all(o == vec3i(0)) || any(q < vec3i(0)) || any(q >= d) {
                        continue;
                    }
                    let j = index_of(wrap(texel + o, d));
                    if probe_state[j].w == 1.0 {
                        let rj = probe_rad[j * 3u];
                        let gj = probe_rad[j * 3u + 1u];
                        let bj = probe_rad[j * 3u + 2u];
                        let key = max(probe_vis[j].x, 0.0) + max(0.2126 * rj.x + 0.7152 * gj.x + 0.0722 * bj.x, 0.0);
                        let wj = 1.0 / ((key + 0.1) * (key + 0.1));
                        av += probe_vis[j] * wj;
                        ar += rj * wj;
                        ag += gj * wj;
                        ab += bj * wj;
                        wsum += wj;
                    }
                }
            }
        }
        if wsum > 0.0 {
            vis = av / wsum;
            r = ar / wsum;
            g = ag / wsum;
            b = ab / wsum;
        }
    }
    textureStore(out_vis, texel, vis);
    textureStore(out_r, texel, r);
    textureStore(out_g, texel, g);
    textureStore(out_b, texel, b);
}

@compute @workgroup_size(64)
fn gi_reset(@builtin(global_invocation_id) id: vec3u) {
    if i32(id.x) >= params.origin.w {
        return;
    }
    probe_state[reset_list[id.x]] = vec4f(0.0);
}
