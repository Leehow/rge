// Realism core passes (ADR-018, docs/08 §8.3b): half-res GTAO + contact shadows from the thin
// prepass, a 4x4 bilateral blur, and the sky IBL bake (source mip chain, GGX prefilter, SH9).
// Screen-space work is done in world space: the prepass stores world-space octahedral normals and
// positions are reconstructed from depth with the camera's inverse view-projection.

const PI: f32 = 3.14159265;
const HALF_PI: f32 = 1.57079633;
const SLICES: i32 = 2;
const STEPS: i32 = 4;
const CONTACT_STEPS: i32 = 16;
const ENV_SIZE: f32 = 128.0;
const ENV_LAST_MIP: f32 = 5.0;
const PREFILTER_SAMPLES: u32 = 64u;

@group(0) @binding(0) var<uniform> camera: CameraGpu;
@group(0) @binding(1) var<uniform> realism: RealismGpu;
@group(0) @binding(2) var depth_tex: texture_depth_2d;
@group(0) @binding(3) var normal_tex: texture_2d<f32>;
// Sky SH9 (irradiance / pi, premultiplied), for the GI bent-visibility ratio.
@group(0) @binding(10) var<uniform> gi_sky_sh: array<vec4f, 9>;

fn gi_sky_lum(n: vec3f) -> f32 {
    let x = n.x;
    let y = n.y;
    let z = n.z;
    var e = gi_sky_sh[0].rgb * 0.282095;
    e += gi_sky_sh[1].rgb * (0.488603 * y) + gi_sky_sh[2].rgb * (0.488603 * z) + gi_sky_sh[3].rgb * (0.488603 * x);
    e += gi_sky_sh[4].rgb * (1.092548 * x * y) + gi_sky_sh[5].rgb * (1.092548 * y * z);
    e += gi_sky_sh[6].rgb * (0.315392 * (3.0 * z * z - 1.0));
    e += gi_sky_sh[7].rgb * (1.092548 * x * z) + gi_sky_sh[8].rgb * (0.546274 * (x * x - y * y));
    return max(dot(max(e, vec3f(0.0)), vec3f(0.2126, 0.7152, 0.0722)), 1e-5);
}

// ---------------------------------------------------------------------------------------------
// Fullscreen triangle; the instance index carries (face + 6 * mip) for cube passes.
// ---------------------------------------------------------------------------------------------
struct FsOut {
    @builtin(position) pos: vec4f,
    @location(0) @interpolate(flat) inst: u32,
};

@vertex fn fullscreen_vs(@builtin(vertex_index) vid: u32, @builtin(instance_index) inst: u32) -> FsOut {
    let pts = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
    return FsOut(vec4f(pts[vid], 0.0, 1.0), inst);
}

// ---------------------------------------------------------------------------------------------
// Screen-space reconstruction helpers (target pixel coordinates, pixel centres at +0.5).
// ---------------------------------------------------------------------------------------------
fn ndc_xy(px: vec2f) -> vec2f {
    let t = (px - realism.viewport.xy) / realism.viewport.zw;
    return vec2f(t.x * 2.0 - 1.0, 1.0 - t.y * 2.0);
}

fn world_at(px: vec2f, depth: f32) -> vec3f {
    let p = camera.inverse_view_proj * vec4f(ndc_xy(px), depth, 1.0);
    return p.xyz / p.w;
}

fn pixel_of(world: vec3f) -> vec3f {
    let clip = camera.view_proj * vec4f(world, 1.0);
    let ndc = clip.xyz / clip.w;
    let px = realism.viewport.xy + vec2f(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5) * realism.viewport.zw;
    return vec3f(px, ndc.z);
}

fn clamp_px(px: vec2f) -> vec2i {
    let lo = realism.viewport.xy;
    let hi = realism.viewport.xy + realism.viewport.zw - vec2f(1.0);
    return vec2i(clamp(floor(px), lo, hi));
}

fn load_depth(px: vec2f) -> f32 {
    return textureLoad(depth_tex, clamp_px(px), 0);
}

fn view_depth(world: vec3f) -> f32 {
    return dot(world - realism.origin.xyz, realism.forward.xyz);
}

fn view_vec(world: vec3f) -> vec3f {
    if realism.origin.w > 0.5 {
        return normalize(realism.origin.xyz - world);
    }
    return -realism.forward.xyz;
}

fn pixels_per_metre(z: f32) -> f32 {
    return select(realism.forward.w, realism.forward.w / max(z, 1e-3), realism.origin.w > 0.5);
}

// ---------------------------------------------------------------------------------------------
// GTAO (Jimenez et al. 2016, XeGTAO integration), 2 slices x 4 steps per side.
// ---------------------------------------------------------------------------------------------
fn gtao(p: vec3f, n: vec3f, v: vec3f, px: vec2f, depth: f32, radius_px: f32, rot: f32, jit: f32) -> f32 {
    let r = realism.ao.x;
    let falloff_range = 0.615 * r;
    let falloff_mul = -1.0 / falloff_range;
    let falloff_add = (r - falloff_range) / falloff_range + 1.0;
    var visibility = 0.0;
    for (var s = 0; s < SLICES; s++) {
        let phi = (f32(s) + rot) * (PI / f32(SLICES));
        let omega = vec2f(cos(phi), sin(phi));
        // World direction the screen direction maps to at this depth (keeps sides consistent).
        let dir = world_at(px + omega, depth) - p;
        let ortho_raw = dir - v * dot(dir, v);
        if dot(ortho_raw, ortho_raw) < 1e-12 {
            visibility += 1.0;
            continue;
        }
        let ortho = normalize(ortho_raw);
        let axis = cross(ortho, v);
        let proj_n = n - axis * dot(n, axis);
        let proj_len = length(proj_n);
        let sign_n = select(-1.0, 1.0, dot(ortho, proj_n) >= 0.0);
        let cos_n = saturate(dot(proj_n, v) / max(proj_len, 1e-4));
        let ang_n = sign_n * acos(cos_n);
        let low0 = cos(ang_n + HALF_PI);
        let low1 = cos(ang_n - HALF_PI);
        var hc0 = low0;
        var hc1 = low1;
        for (var j = 0; j < STEPS; j++) {
            var t = (f32(j) + jit) / f32(STEPS);
            t = t * t;
            let off = max(t * radius_px, f32(j) + 1.5);
            let q0 = px + omega * off;
            let q1 = px - omega * off;
            let d0 = load_depth(q0);
            let d1 = load_depth(q1);
            if d0 < 1.0 {
                let delta = world_at(q0, d0) - p;
                let len = length(delta);
                let shc = dot(delta / max(len, 1e-5), v);
                let wgt = saturate(len * falloff_mul + falloff_add);
                hc0 = max(hc0, mix(low0, shc, wgt));
            }
            if d1 < 1.0 {
                let delta = world_at(q1, d1) - p;
                let len = length(delta);
                let shc = dot(delta / max(len, 1e-5), v);
                let wgt = saturate(len * falloff_mul + falloff_add);
                hc1 = max(hc1, mix(low1, shc, wgt));
            }
        }
        let h0 = ang_n + clamp(-acos(clamp(hc1, -1.0, 1.0)) - ang_n, -HALF_PI, HALF_PI);
        let h1 = ang_n + clamp(acos(clamp(hc0, -1.0, 1.0)) - ang_n, -HALF_PI, HALF_PI);
        let sin_n = sin(ang_n);
        let arc0 = (cos_n + 2.0 * h0 * sin_n - cos(2.0 * h0 - ang_n)) * 0.25;
        let arc1 = (cos_n + 2.0 * h1 * sin_n - cos(2.0 * h1 - ang_n)) * 0.25;
        visibility += mix(proj_len, 1.0, 0.05) * (arc0 + arc1);
    }
    return saturate(visibility / f32(SLICES));
}

// Screen-space contact shadow: march toward the sun through the prepass depth.
fn contact_shadow(p: vec3f, n: vec3f, z: f32, jit: f32) -> f32 {
    let l = realism.sun.xyz;
    if dot(n, l) <= 0.0 {
        return 1.0;
    }
    let len = realism.contact.x;
    let thickness = realism.contact.y;
    let start = p + n * (0.01 + 0.001 * z);
    let bias = 0.015 + 0.002 * z;
    for (var i = 0; i < CONTACT_STEPS; i++) {
        let t = (f32(i) + jit) / f32(CONTACT_STEPS) * len;
        let q = start + l * t;
        let qp = pixel_of(q);
        let vp = realism.viewport;
        if any(qp.xy < vp.xy) || any(qp.xy >= vp.xy + vp.zw) || qp.z <= 0.0 || qp.z >= 1.0 {
            break;
        }
        let sd = load_depth(qp.xy);
        if sd >= 1.0 {
            continue;
        }
        let dz = view_depth(q) - view_depth(world_at(qp.xy, sd));
        if dz > bias && dz < thickness {
            return smoothstep(0.55 * len, len, t);
        }
    }
    return 1.0;
}

// Prepass curvature at a full-res pixel: mean of -(dn . dp) / |dp| over 4 neighbours ~0.12 m away
// (concave surfaces bend their normals toward each other), scaled to 0..1. Depth jumps are skipped.
fn cavity_at(full: vec2i, p: vec3f, n: vec3f, z: f32) -> f32 {
    let r_px = clamp(0.12 * pixels_per_metre(z), 1.0, 6.0);
    let r_m = r_px / max(pixels_per_metre(z), 1e-4);
    var acc = 0.0;
    var count = 0.0;
    for (var k = 0; k < 4; k++) {
        let dir = select(vec2f(f32(k * 2 - 1), 0.0), vec2f(0.0, f32((k - 2) * 2 - 1)), k >= 2);
        let qf = vec2f(full) + vec2f(0.5) + dir * r_px;
        let dq = load_depth(qf);
        if dq >= 1.0 {
            continue;
        }
        let dp = world_at(qf, dq) - p;
        let len = length(dp);
        if len < 1e-5 || len > 4.0 * r_m {
            continue;
        }
        let nq = oct_decode(textureLoad(normal_tex, clamp_px(qf), 0).xy);
        acc += -dot(nq - n, dp) / len;
        count += 1.0;
    }
    if count < 1.0 {
        return 0.0;
    }
    return saturate(acc / count * 1.6);
}

struct GtaoOut {
    @location(0) ao: vec4f,
    // Probe-cascade GI (ADR-021): rgb = bounce irradiance / pi, a = sky visibility.
    @location(1) gi: vec4f,
};

// ao = (ao, contact shadow, view depth m, cavity); sky / outside (1, 1, 1e9, 0). GI (0, 0, 0, 1).
// Cavity (prepass curvature, surface weathering §8.3e) only with REALISM_CURVATURE_ON.
@fragment fn gtao_fs(in: FsOut) -> GtaoOut {
    let hp = vec2i(floor(in.pos.xy));
    let full = hp * 2;
    let px = vec2f(full) + vec2f(0.5);
    let vp = realism.viewport;
    let none = GtaoOut(vec4f(1.0, 1.0, 1e9, 0.0), vec4f(0.0, 0.0, 0.0, 1.0));
    if any(px < vp.xy) || any(px >= vp.xy + vp.zw) {
        return none;
    }
    let depth = textureLoad(depth_tex, full, 0);
    if depth >= 1.0 {
        return none;
    }
    let p = world_at(px, depth);
    let z = view_depth(p);
    let n = oct_decode(textureLoad(normal_tex, full, 0).xy);
    let v = view_vec(p);
    // 4x4 interleaved pattern: the 4x4 blur below integrates every rotation/jitter pair.
    let idx = u32(hp.x & 3) + 4u * u32(hp.y & 3);
    let rot = f32((idx * 7u) % 16u) / 16.0;
    let jit = (f32((idx * 11u + 5u) % 16u) + 0.5) / 16.0;
    var ao = 1.0;
    let max_d = realism.ao.z;
    if realism.flags.x != 0u && z < max_d {
        let radius_px = min(realism.ao.x * pixels_per_metre(z), 0.25 * vp.w);
        if radius_px > 1.0 {
            ao = gtao(p, n, v, px, depth, radius_px, rot, jit);
            ao = pow(ao, realism.ao.y);
            ao = mix(ao, 1.0, smoothstep(0.75 * max_d, max_d, z));
        }
    }
    var cs = 1.0;
    if realism.flags.y != 0u {
        let cs_max_d = realism.sun.w;
        if cs_max_d <= 0.0 || z < cs_max_d {
            cs = contact_shadow(p, n, z, jit);
            if cs_max_d > 0.0 {
                cs = mix(cs, 1.0, smoothstep(0.75 * cs_max_d, cs_max_d, z));
            }
        }
    }
    var g = vec4f(0.0, 0.0, 0.0, 1.0);
    if realism_bit(REALISM_GI_ON) {
        let s = gi_lookup_full(p, n, v);
        g = vec4f(s.rad, s.vis);
        if realism.flags.z != 0u {
            // Sky term = SH9 x visibility, but the visible part of the sky is not average: it
            // lies toward the open directions (c1 / c0 of the visibility L1). Store the ratio
            // sky(bent) x vis / sky(n) so the material pass keeps its per-pixel normal.
            let bent = normalize(n + s.vis_l1.yzw / max(s.vis_l1.x, 1e-3));
            g.a = clamp(gi_sky_lum(bent) * s.vis / gi_sky_lum(n), 0.0, 1.5);
        }
    }
    var cav = 0.0;
    if realism_bit(REALISM_CURVATURE_ON) {
        cav = cavity_at(full, p, n, z);
    }
    return GtaoOut(vec4f(ao, cs, z, cav), g);
}

@group(0) @binding(4) var ao_raw: texture_2d<f32>;

// 4x4 depth-weighted blur at half resolution (depth kept from the centre texel).
@fragment fn blur_fs(in: FsOut) -> @location(0) vec4f {
    let c = vec2i(floor(in.pos.xy));
    let size = vec2i(textureDimensions(ao_raw));
    let centre = textureLoad(ao_raw, c, 0);
    if centre.z > 1e8 {
        return centre;
    }
    let tol = max(0.05 * centre.z, 0.05);
    var acc = vec3f(0.0);
    var wsum = 0.0;
    for (var y = -2; y <= 1; y++) {
        for (var x = -2; x <= 1; x++) {
            let t = textureLoad(ao_raw, clamp(c + vec2i(x, y), vec2i(0), size - vec2i(1)), 0);
            let wgt = max(1.0 - abs(t.z - centre.z) / tol, 0.0);
            acc += t.xyw * wgt;
            wsum += wgt;
        }
    }
    let r = acc / max(wsum, 1e-4);
    return vec4f(r.xy, centre.z, r.z);
}

// ---------------------------------------------------------------------------------------------
// Sky IBL bake.
// ---------------------------------------------------------------------------------------------
@group(0) @binding(5) var src_cube: texture_cube<f32>;
@group(0) @binding(6) var src_sampler: sampler;

fn face_uv(pos: vec2f, size: f32) -> vec2f {
    return pos / size * 2.0 - vec2f(1.0);
}

// Box-filter the previous source mip (bound as a single-mip cube view).
@fragment fn downsample_fs(in: FsOut) -> @location(0) vec4f {
    let face = in.inst % 6u;
    let mip = in.inst / 6u;
    let size = ENV_SIZE / f32(1u << mip);
    let dir = cube_dir(face, face_uv(in.pos.xy, size));
    return vec4f(textureSampleLevel(src_cube, src_sampler, dir, 0.0).rgb, 1.0);
}

fn radical_inverse(bits_in: u32) -> f32 {
    var b = bits_in;
    b = (b << 16u) | (b >> 16u);
    b = ((b & 0x55555555u) << 1u) | ((b & 0xAAAAAAAAu) >> 1u);
    b = ((b & 0x33333333u) << 2u) | ((b & 0xCCCCCCCCu) >> 2u);
    b = ((b & 0x0F0F0F0Fu) << 4u) | ((b & 0xF0F0F0F0u) >> 4u);
    b = ((b & 0x00FF00FFu) << 8u) | ((b & 0xFF00FF00u) >> 8u);
    return f32(b) * 2.3283064365386963e-10;
}

// GGX-prefiltered radiance (split-sum, N = V = R) with filtered importance sampling.
@fragment fn prefilter_fs(in: FsOut) -> @location(0) vec4f {
    let face = in.inst % 6u;
    let mip = in.inst / 6u;
    let size = ENV_SIZE / f32(1u << mip);
    let n = cube_dir(face, face_uv(in.pos.xy, size));
    if mip == 0u {
        return vec4f(textureSampleLevel(src_cube, src_sampler, n, 0.0).rgb, 1.0);
    }
    let rough = f32(mip) / ENV_LAST_MIP;
    let a = rough * rough;
    let a2 = a * a;
    let up = select(vec3f(1.0, 0.0, 0.0), vec3f(0.0, 1.0, 0.0), abs(n.y) < 0.999);
    let tx = normalize(cross(up, n));
    let ty = cross(n, tx);
    let texel_solid_angle = 4.0 * PI / (6.0 * ENV_SIZE * ENV_SIZE);
    var acc = vec3f(0.0);
    var wsum = 0.0;
    for (var i = 0u; i < PREFILTER_SAMPLES; i++) {
        let xi = vec2f(f32(i) / f32(PREFILTER_SAMPLES), radical_inverse(i));
        let phi = 2.0 * PI * xi.x;
        let cos_t = sqrt((1.0 - xi.y) / (1.0 + (a2 - 1.0) * xi.y));
        let sin_t = sqrt(max(1.0 - cos_t * cos_t, 0.0));
        let h = normalize(tx * (sin_t * cos(phi)) + ty * (sin_t * sin(phi)) + n * cos_t);
        let l = 2.0 * dot(n, h) * h - n;
        let nl = dot(n, l);
        if nl > 0.0 {
            let nh = saturate(dot(n, h));
            let den = nh * nh * (a2 - 1.0) + 1.0;
            let d = a2 / max(PI * den * den, 1e-6);
            let pdf = d * 0.25 + 1e-4;
            let sample_solid_angle = 1.0 / (f32(PREFILTER_SAMPLES) * pdf);
            let lod = max(0.5 * log2(sample_solid_angle / texel_solid_angle) + 1.0, 0.0);
            acc += textureSampleLevel(src_cube, src_sampler, l, lod).rgb * nl;
            wsum += nl;
        }
    }
    return vec4f(acc / max(wsum, 1e-4), 1.0);
}

// SH9 projection of the source sky at a low mip; coefficients pre-scaled by A_l / pi so the
// shading side evaluates irradiance / pi (a Lambert BRDF times this is outgoing radiance).
@group(0) @binding(7) var src_faces: texture_2d_array<f32>;
@group(0) @binding(8) var<storage, read_write> sh_out: array<vec4f, 9>;

fn sh_basis(i: u32, d: vec3f) -> f32 {
    switch i {
        case 0u: { return 0.282095; }
        case 1u: { return 0.488603 * d.y; }
        case 2u: { return 0.488603 * d.z; }
        case 3u: { return 0.488603 * d.x; }
        case 4u: { return 1.092548 * d.x * d.y; }
        case 5u: { return 1.092548 * d.y * d.z; }
        case 6u: { return 0.315392 * (3.0 * d.z * d.z - 1.0); }
        case 7u: { return 1.092548 * d.x * d.z; }
        default: { return 0.546274 * (d.x * d.x - d.y * d.y); }
    }
}

@compute @workgroup_size(1) fn sh_project(@builtin(global_invocation_id) gid: vec3u) {
    let i = gid.x;
    if i >= 9u {
        return;
    }
    let size = textureDimensions(src_faces).x;
    let fs = f32(size);
    var acc = vec3f(0.0);
    for (var face = 0u; face < 6u; face++) {
        for (var y = 0u; y < size; y++) {
            for (var x = 0u; x < size; x++) {
                let uv = (vec2f(f32(x), f32(y)) + vec2f(0.5)) / fs * 2.0 - vec2f(1.0);
                let dir = cube_dir(face, uv);
                let k = 1.0 + dot(uv, uv);
                let solid_angle = (4.0 / (fs * fs)) / (k * sqrt(k));
                let radiance = textureLoad(src_faces, vec2u(x, y), face, 0).rgb;
                acc += radiance * (sh_basis(i, dir) * solid_angle);
            }
        }
    }
    let band = select(select(0.25, 2.0 / 3.0, i >= 1u && i <= 3u), 1.0, i == 0u);
    sh_out[i] = vec4f(acc * band, 0.0);
}

// ---------------------------------------------------------------------------------------------
// Scene colour copy mips (water refraction/SSR blur): 2x2 box via one bilinear tap of the
// previous mip, bound as a single-mip 2D view.
// ---------------------------------------------------------------------------------------------
@group(0) @binding(9) var copy_src: texture_2d<f32>;

@fragment fn copy_down_fs(in: FsOut) -> @location(0) vec4f {
    let src = vec2f(textureDimensions(copy_src));
    let uv = in.pos.xy * 2.0 / src;
    return vec4f(textureSampleLevel(copy_src, src_sampler, uv, 0.0).rgb, 1.0);
}
