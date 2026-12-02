// Probe bake, step 2 (ADR-021): each listed probe traces a fixed spherical-Fibonacci ray set
// through the voxel cascades (finest that contains the probe first, continuing into coarser ones)
// and their terrain maps. Group 0 is the lighting prelude (LIGHT_GROUP = 0: sun, shadow cascades,
// sky SH9 / IBL, dynamic lights), group 1 the bake resources, group 2 the probe lookup
// (gi_sample.wgsl, GI_GROUP = 2) for the previous bounce.
//
// Stored per probe: L1 of sky visibility (misses = 1) and L1 of the non-sky radiance (irradiance
// / pi). A hit's radiance = albedo x (direct sun with visibility + sky SH9 x the hit's own sky
// visibility + previous non-sky bounce + point lights with a voxel shadow ray + constant ambient)
// + emission. Probes inside geometry relocate along the freest ray direction (DDGI-style, at most
// 0.45 spacing) and stay marked invalid until a trace finds them outside.

struct VoxCascadeGpu {
    min: vec4f,  // xyz = voxel box minimum, w = voxel size m
    size: vec4f, // xyz = voxel box extent m, w = 65535 / extent y (terrain height code)
    dims: vec4u, // xyz = voxels per axis, w = first voxel in `vox` (2 words each)
    map: vec4u,  // x = first column in `terrain`, y = terrain present, zw reserved
};
struct GiBakeGpu {
    vox: array<VoxCascadeGpu, 3>,
    counts: vec4u, // x = voxel cascades, y = rays per probe, z = flags (1 emissive, 2 point lights), w = 1: a previous sweep exists
    params: vec4f, // x = max ray m, y = foliage extinction per m, z = constant ambient scale
    probes: vec4u, // x = probes in this dispatch
    bases: vec4u,  // xyz = first probe of each cascade in the probe buffers
};
@group(1) @binding(0) var<uniform> bake: GiBakeGpu;
@group(1) @binding(1) var<storage, read> vox: array<u32>;
@group(1) @binding(2) var<storage, read> terrain: array<u32>;
// xyz = world cell, w = cascade | fresh << 8 (a new cell: start from no offset).
@group(1) @binding(3) var<storage, read> probe_list: array<vec4i>;
@group(1) @binding(4) var<storage, read_write> probe_vis: array<vec4f>;
@group(1) @binding(5) var<storage, read_write> probe_rad: array<vec4f>;
// xyz = relocation offset m, w = state (0 unbaked, 1 valid, 2 inside geometry).
@group(1) @binding(6) var<storage, read_write> probe_state: array<vec4f>;

const PI: f32 = 3.14159265;
const VOX_OCC: u32 = 0x80000000u;
const VOX_FOLIAGE: u32 = 0x40000000u;
const VOX_TWO_SIDED: u32 = 0x20000000u;

fn gi_fib_dir(i: u32, n: u32) -> vec3f {
    let y = 1.0 - (2.0 * f32(i) + 1.0) / f32(n);
    let r = sqrt(max(1.0 - y * y, 0.0));
    let phi = f32(i) * 2.39996323;
    return vec3f(cos(phi) * r, y, sin(phi) * r);
}

fn gi_hash(c: vec3i, seed: u32) -> u32 {
    var h = u32(c.x) * 73856093u ^ u32(c.y) * 19349663u ^ u32(c.z) * 83492791u ^ seed * 2654435761u;
    h ^= h >> 16u;
    h *= 0x7feb352du;
    h ^= h >> 15u;
    h *= 0x846ca68bu;
    h ^= h >> 16u;
    return h;
}

fn gi_decode565(w: u32) -> vec3f {
    return vec3f(f32((w >> 11u) & 31u) / 31.0, f32((w >> 5u) & 63u) / 63.0, f32(w & 31u) / 31.0);
}

fn gi_column_height(k: u32, w: u32) -> f32 {
    if w == 0u {
        return bake.vox[k].min.y - 1e4;
    }
    return bake.vox[k].min.y + f32(w >> 16u) / bake.vox[k].size.w;
}

fn gi_column(k: u32, c: vec2i) -> u32 {
    let d = vec2i(bake.vox[k].dims.xz);
    let q = clamp(c, vec2i(0), d - vec2i(1));
    return terrain[bake.vox[k].map.x + u32(q.y * d.x + q.x)];
}

fn gi_terrain_h(k: u32, xz: vec2f) -> f32 {
    let vc = bake.vox[k];
    if vc.map.y == 0u {
        return vc.min.y - 1e4;
    }
    let u = (xz - vc.min.xz) / vc.min.w - vec2f(0.5);
    let i = vec2i(floor(u));
    let f = u - floor(u);
    let h00 = gi_column_height(k, gi_column(k, i));
    let h10 = gi_column_height(k, gi_column(k, i + vec2i(1, 0)));
    let h01 = gi_column_height(k, gi_column(k, i + vec2i(0, 1)));
    let h11 = gi_column_height(k, gi_column(k, i + vec2i(1, 1)));
    return mix(mix(h00, h10, f.x), mix(h01, h11, f.x), f.y);
}

struct GiHit {
    t: f32,
    kind: u32, // 0 miss (or left the outermost box), 1 voxel, 2 terrain, 3 left this cascade's box
    word: u32,
    emit: u32,
    k: u32,
};

// Amanatides-Woo march through voxel cascade `k` from `o + d t0`, with a terrain-height test per
// cell segment. Foliage voxels stop a ray with probability 1 - exp(-density x voxel size).
fn gi_march_k(k: u32, o: vec3f, d: vec3f, t0: f32, tmax: f32, seed: u32) -> GiHit {
    let vc = bake.vox[k];
    let vs = vc.min.w;
    let dims = vec3i(vc.dims.xyz);
    let start = o + d * t0;
    var c = vec3i(floor((start - vc.min.xyz) / vs));
    if any(c < vec3i(0)) || any(c >= dims) {
        return GiHit(t0, 3u, 0u, 0u, k);
    }
    let pos = d > vec3f(0.0);
    let stp = select(vec3i(-1), vec3i(1), pos);
    let safe = select(select(vec3f(-1e-8), vec3f(1e-8), pos), d, abs(d) > vec3f(1e-8));
    let inv = vec3f(1.0) / safe;
    let boundary = (vec3f(c) + select(vec3f(0.0), vec3f(1.0), pos)) * vs + vc.min.xyz;
    var tm = (boundary - o) * inv;
    let td = abs(vec3f(vs) * inv);
    var t = t0;
    let keep = exp(-bake.params.y * vs);
    let steps = u32(dims.x + dims.y + dims.z);
    for (var i = 0u; i < steps; i++) {
        if any(c < vec3i(0)) || any(c >= dims) {
            return GiHit(t, 3u, 0u, 0u, k);
        }
        if t >= tmax {
            break;
        }
        let vi = (vc.dims.w + u32((c.z * dims.y + c.y) * dims.x + c.x)) * 2u;
        let w = vox[vi];
        if (w & VOX_OCC) != 0u {
            let pass_through = (w & VOX_FOLIAGE) != 0u
                && f32(gi_hash(c, seed) & 0xffffu) < keep * 65536.0;
            if !pass_through {
                return GiHit(t, 1u, w, vox[vi + 1u], k);
            }
        }
        let t_next = min(min(tm.x, tm.y), tm.z);
        let te = min(t_next, tmax);
        let pe = o + d * te;
        if pe.y < gi_terrain_h(k, pe.xz) {
            var lo = t;
            var hi = te;
            for (var j = 0; j < 5; j++) {
                let mid = 0.5 * (lo + hi);
                let pm = o + d * mid;
                if pm.y < gi_terrain_h(k, pm.xz) {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            return GiHit(lo, 2u, 0u, 0u, k);
        }
        if tm.x <= tm.y && tm.x <= tm.z {
            c.x += stp.x;
            t = tm.x;
            tm.x += td.x;
        } else if tm.y <= tm.z {
            c.y += stp.y;
            t = tm.y;
            tm.y += td.y;
        } else {
            c.z += stp.z;
            t = tm.z;
            tm.z += td.z;
        }
    }
    return GiHit(tmax, 0u, 0u, 0u, k);
}

// March from cascade `k0` outward: leaving a box continues in the next coarser one.
fn gi_march(o: vec3f, d: vec3f, tmax: f32, k0: u32, seed: u32) -> GiHit {
    var t = 0.0;
    for (var k = k0; k < bake.counts.x; k++) {
        let h = gi_march_k(k, o, d, t, tmax, seed);
        if h.kind != 3u {
            return h;
        }
        t = h.t;
    }
    return GiHit(tmax, 0u, 0u, 0u, bake.counts.x - 1u);
}

// The fallback the shading path uses for the sky (SH9 IBL or the two-colour hemisphere).
fn gi_sky_irradiance(n: vec3f) -> vec3f {
    if sky_ibl_enabled() {
        return sky_irradiance(n) * realism.ibl.x;
    }
    if dynamic_lights.counts.y != 0u {
        return mix(dynamic_lights.ground_hemi.rgb, dynamic_lights.sky_spec.rgb, n.y * 0.5 + 0.5);
    }
    return vec3f(0.0);
}

fn gi_occluded(o: vec3f, d: vec3f, tmax: f32, k: u32, seed: u32) -> bool {
    let h = gi_march(o, d, tmax, k, seed);
    return h.kind == 1u || h.kind == 2u;
}

// Sun visibility at a hit: the frame's shadow cascades where they cover the point (the shading's
// own shadows, with alpha-tested leaves), else a march through the voxel cascades.
fn gi_sun_visibility(p: vec3f, n: vec3f, k: u32, seed: u32) -> f32 {
    let l = lighting.sun.xyz;
    if dot(n, l) <= 0.0 || lighting.factors.z < 0.5 {
        return 0.0;
    }
    if lighting.factors.y > 0.5 && lighting.eye.w > 0.5 && lighting.splits[0] < 1e30 {
        if length(p - lighting.eye.xyz) < lighting.splits[SHADOW_CASCADES - 1] * 0.85 {
            return shadow_at(p, n);
        }
    }
    let vs = bake.vox[k].min.w;
    return select(1.0, 0.0, gi_occluded(p + n * (vs * 0.75) + l * (vs * 0.25), l, 1e4, k, seed ^ 0x9e3779b9u));
}

fn gi_point_lights(p: vec3f, n: vec3f, k: u32, seed: u32) -> vec3f {
    var acc = vec3f(0.0);
    let vs = bake.vox[k].min.w;
    for (var i = 0u; i < min(dynamic_lights.counts.x, 16u); i++) {
        let lt = dynamic_lights.lights[i];
        let to_light = lt.pos_range.xyz - p;
        let dist2 = dot(to_light, to_light);
        let range2 = lt.pos_range.w * lt.pos_range.w;
        if dist2 >= range2 {
            continue;
        }
        let dist = sqrt(max(dist2, 1e-6));
        let l = to_light / dist;
        let nl = dot(n, l);
        if nl <= 0.0 {
            continue;
        }
        let ratio = dist2 / max(range2, 1e-6);
        let window = saturate(1.0 - ratio * ratio);
        var spot = 1.0;
        if lt.spot_dir_outer.w > -0.99 {
            let cos_inner = max(lt.spot_inner_flags.x, lt.spot_dir_outer.w + 0.0001);
            spot = smoothstep(lt.spot_dir_outer.w, cos_inner, dot(-l, lt.spot_dir_outer.xyz));
        }
        if spot <= 0.0 {
            continue;
        }
        let o = p + n * (vs * 0.75);
        if gi_occluded(o, l, max(dist - 2.0 * vs, 0.0), k, seed ^ (i * 0x632be5abu)) {
            continue;
        }
        acc += lt.color_intensity.rgb * (lt.color_intensity.w * window * window / (dist2 + 1.0) * spot * nl / PI);
    }
    return acc;
}

struct GiShade {
    radiance: vec3f,
    backface: bool,
};

fn gi_shade(o: vec3f, d: vec3f, h: GiHit, seed: u32) -> GiShade {
    let x = o + d * max(h.t - 0.01, 0.0);
    let k = h.k;
    var albedo: vec3f;
    var n: vec3f;
    var emission = vec3f(0.0);
    if h.kind == 1u {
        albedo = gi_decode565(h.word & 0xffffu);
        let e = vec2f(f32((h.word >> 16u) & 63u), f32((h.word >> 22u) & 63u)) / 63.0 * 2.0 - vec2f(1.0);
        n = oct_decode(e);
        // Foliage and voxels holding opposite faces are lit from either side and never count
        // as back faces.
        if (h.word & (VOX_TWO_SIDED | VOX_FOLIAGE)) != 0u {
            n = select(n, -n, dot(n, d) > 0.0);
        } else if dot(n, d) > 0.0 {
            return GiShade(vec3f(0.0), true);
        }
        if (bake.counts.z & 1u) != 0u {
            let q = vec3f(f32(h.emit & 1023u), f32((h.emit >> 10u) & 1023u), f32((h.emit >> 20u) & 1023u)) / 1023.0;
            emission = q * q * GI_EMISSION_MAX;
        }
    } else {
        if o.y < gi_terrain_h(k, o.xz) {
            return GiShade(vec3f(0.0), true);
        }
        let vs = bake.vox[k].min.w;
        let dx = gi_terrain_h(k, x.xz + vec2f(vs, 0.0)) - gi_terrain_h(k, x.xz - vec2f(vs, 0.0));
        let dz = gi_terrain_h(k, x.xz + vec2f(0.0, vs)) - gi_terrain_h(k, x.xz - vec2f(0.0, vs));
        n = normalize(vec3f(-dx, 2.0 * vs, -dz));
        let c = vec2i(floor((x.xz - bake.vox[k].min.xz) / vs));
        albedo = gi_decode565(gi_column(k, c) & 0xffffu);
    }
    let l = lighting.sun.xyz;
    let vis = gi_sun_visibility(x, n, k, seed);
    var light = sun_radiance() * (lighting.sun.w * max(dot(n, l), 0.0) * vis / PI);
    light += vec3f(lighting.factors.x * bake.params.z);
    // The first sweep after a reset starts from no indirect light (converges from below).
    if bake.counts.w != 0u {
        let g = gi_lookup_full(x, n, -d);
        // As in the shading: with sky IBL the visible sky is taken toward the open directions.
        let bent = normalize(n + g.vis_l1.yzw / max(g.vis_l1.x, 1e-3));
        light += gi_sky_irradiance(select(n, bent, sky_ibl_enabled())) * g.vis + g.rad;
    }
    if (bake.counts.z & 2u) != 0u {
        light += gi_point_lights(x, n, k, seed);
    }
    return GiShade(albedo * light + emission, false);
}

var<workgroup> ray_rad: array<vec4f, 256>; // rgb radiance, w = sky visible (1) or not (0)
var<workgroup> ray_dist: array<f32, 256>;  // hit distance (negative: back face)
var<workgroup> l1_out: array<vec4f, 4>;     // r, g, b, visibility

@compute @workgroup_size(256)
fn gi_trace(@builtin(workgroup_id) wg: vec3u, @builtin(local_invocation_index) li: u32) {
    if wg.x >= bake.probes.x {
        return;
    }
    let e = probe_list[wg.x];
    let k = u32(e.w) & 255u;
    let fresh = ((u32(e.w) >> 8u) & 1u) != 0u;
    let casc = gi.cascades[k];
    let s = casc.origin.w;
    let dims = vec3i(casc.dims.xyz);
    let texel = ((e.xyz % dims) + dims) % dims;
    let g = bake.bases[k] + u32((texel.z * dims.y + texel.y) * dims.x + texel.x);
    let prev = probe_state[g];
    let offset = select(prev.xyz, vec3f(0.0), fresh);
    let p = vec3f(e.xyz) * s + offset;
    let rays = bake.counts.y;
    let tmax = bake.params.x;
    if li < rays {
        let d = gi_fib_dir(li, rays);
        let seed = g * 977u + li;
        let h = gi_march(p, d, tmax, k, seed);
        if h.kind == 0u || h.kind == 3u {
            ray_rad[li] = vec4f(0.0, 0.0, 0.0, 1.0);
            ray_dist[li] = tmax;
        } else {
            let sh = gi_shade(p, d, h, seed);
            ray_rad[li] = vec4f(sh.radiance, 0.0);
            ray_dist[li] = select(h.t, -h.t, sh.backface);
        }
    }
    workgroupBarrier();
    if li < 4u {
        // Irradiance / pi in L1: mean + (2 / N) sum(L dir) (docs/08 §8.3h).
        var acc = vec4f(0.0);
        for (var i = 0u; i < rays; i++) {
            acc += vec4f(1.0, 2.0 * gi_fib_dir(i, rays)) * ray_rad[i][li];
        }
        l1_out[li] = acc / f32(rays);
    } else if li == 4u {
        // Relocation: inside (back faces) or wedged (most hits within two voxels) -> move a
        // quarter spacing toward the longest ray; near a front face -> step away from it.
        let vs = bake.vox[min(k, bake.counts.x - 1u)].min.w;
        var back = 0u;
        var close = 0u;
        var far_i = 0u;
        var far_d = -1.0;
        var near_i = 0u;
        var near_d = 1e9;
        for (var i = 0u; i < rays; i++) {
            let r = ray_dist[i];
            back += select(0u, 1u, r < 0.0);
            close += select(0u, 1u, abs(r) < 2.0 * vs);
            if abs(r) > far_d {
                far_d = abs(r);
                far_i = i;
            }
            if r >= 0.0 && r < near_d {
                near_d = r;
                near_i = i;
            }
        }
        let inside = f32(back) > 0.25 * f32(rays) || 2u * close > rays;
        var off = offset;
        if inside {
            // Stay put: a probe pushed out of a thin wall would land on one side and carry that
            // side's light across; the combine pass fills it from its darkest valid neighbour.
        } else if near_d < 0.2 * s {
            off -= gi_fib_dir(near_i, rays) * (0.2 * s - near_d);
        }
        off = clamp(off, vec3f(-0.45 * s), vec3f(0.45 * s));
        probe_state[g] = vec4f(off, select(1.0, 2.0, inside));
    }
    workgroupBarrier();
    if li < 3u {
        probe_rad[g * 3u + li] = l1_out[li];
    } else if li == 3u {
        probe_vis[g] = l1_out[3];
    }
}
