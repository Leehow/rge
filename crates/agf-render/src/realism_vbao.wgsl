// ---------------------------------------------------------------------------------------------
// Visibility Bitmask Ambient Occlusion (VBAO), ported from Bevy v0.20.1 (commit a0577b5c)
// `crates/bevy_pbr/src/ssao/ssao.wesl` & `mod.rs` (Hilbert curve), MIT OR Apache-2.0
// (THIRD_PARTY.md); itself based on Intel XeGTAO v1.30 (MIT) and Therrien & Levesque 2023
// ("Screen Space Indirect Lighting with Visibility Bitmask", arXiv:2301.11376). Changes for
// rge: world-space reconstruction (handles perspective and orthographic cameras uniformly),
// conventional depth (near 0, far 1), normal depth bias to avoid flat-surface self-occlusion,
// 64x64 Hilbert index computed in ALU (zero extra LUT texture), full 32-bit sector mask per
// slice with exact `acos`, unbiased `round` sector span (prevents 1-bit quantization bias on
// open flat planes), XeGTAO smooth distance falloff, and 3 slices x 3 steps/side.
// ---------------------------------------------------------------------------------------------
const VBAO_SLICES: i32 = 3;
const VBAO_STEPS: i32 = 3;
const VBAO_SECTORS: f32 = 32.0;

fn vbao_acos(in_x: f32) -> f32 {
    return acos(clamp(in_x, -1.0, 1.0));
}

fn vbao_hilbert_index(px: vec2u) -> u32 {
    var x = px.x & 63u;
    var y = px.y & 63u;
    var index = 0u;
    var level = 32u;
    for (var step = 0u; step < 6u; step++) {
        let rx = select(0u, 1u, (x & level) != 0u);
        let ry = select(0u, 1u, (y & level) != 0u);
        index += level * level * ((3u * rx) ^ ry);
        if ry == 0u {
            if rx == 1u {
                x = 63u - x;
                y = 63u - y;
            }
            let tmp = x;
            x = y;
            y = tmp;
        }
        level >>= 1u;
    }
    return index;
}

fn vbao_noise(hp: vec2i) -> vec2f {
    let idx = vbao_hilbert_index(vec2u(hp));
    // R2 quasi-random sequence as in Bevy `ssao.wesl::load_noise`.
    return fract(vec2f(0.5) + f32(idx) * vec2f(0.754877666, 0.569840291));
}

fn vbao_update_sectors(min_h: f32, max_h: f32, bitmask: u32) -> u32 {
    if max_h <= min_h {
        return bitmask;
    }
    let start = min(u32(min_h * VBAO_SECTORS), 31u);
    let count = min(u32(round((max_h - min_h) * VBAO_SECTORS)), 32u - start);
    if count == 0u {
        return bitmask;
    }
    if count >= 32u {
        return 0xFFFFFFFFu;
    }
    return insertBits(bitmask, 0xFFFFFFFFu, start, count);
}

fn vbao_process_sample(
    delta: vec3f,
    v: vec3f,
    sampling_dir: f32,
    n_norm: f32,
    thickness: f32,
    falloff_mul: f32,
    falloff_add: f32,
    bitmask: ptr<function, u32>,
) {
    let len = length(delta);
    let wgt = saturate(len * falloff_mul + falloff_add);
    if len < 1e-5 || wgt <= 0.0 {
        return;
    }
    let delta_back = delta - v * thickness;
    let len_back = length(delta_back);
    if len_back < 1e-5 {
        return;
    }
    var front_back = vec2f(
        vbao_acos(dot(delta / len, v)),
        vbao_acos(dot(delta_back / len_back, v)),
    );
    front_back = saturate(fma(vec2f(sampling_dir), -front_back * (1.0 / PI), vec2f(n_norm)));
    let edge = select(1.0, 0.0, sampling_dir >= 0.0);
    front_back = mix(vec2f(edge), front_back, wgt);
    front_back = select(front_back.xy, front_back.yx, sampling_dir >= 0.0);
    *bitmask = vbao_update_sectors(front_back.x, front_back.y, *bitmask);
}

fn vbao(p: vec3f, n: vec3f, v: vec3f, px: vec2f, depth: f32, z: f32, radius_px: f32, hp: vec2i) -> f32 {
    let r = realism.ao.x;
    let thickness = max(realism.ao.w, 0.01);
    let falloff_range = 0.615 * r;
    let falloff_mul = -1.0 / falloff_range;
    let falloff_add = (r - falloff_range) / falloff_range + 1.0;
    let p_bias = p + n * clamp(0.0005 * z, 0.002, 0.05);
    let noise = vbao_noise(hp);
    var occluded_bits = 0u;
    for (var s = 0; s < VBAO_SLICES; s++) {
        let phi = (f32(s) + noise.x) * (PI / f32(VBAO_SLICES));
        let omega = vec2f(cos(phi), sin(phi));
        let dir = world_at(px + omega, depth) - p;
        let ortho_raw = dir - v * dot(dir, v);
        if dot(ortho_raw, ortho_raw) < 1e-12 {
            continue;
        }
        let ortho = normalize(ortho_raw);
        let axis = cross(ortho, v);
        let proj_n = n - axis * dot(n, axis);
        let proj_len = length(proj_n);
        let sign_n = select(-1.0, 1.0, dot(ortho, proj_n) >= 0.0);
        let cos_n = saturate(dot(proj_n, v) / max(proj_len, 1e-4));
        let n_norm = (HALF_PI - sign_n * vbao_acos(cos_n)) * (1.0 / PI);
        var bitmask = 0u;
        for (var j = 0; j < VBAO_STEPS; j++) {
            let sample_noise = fract(noise.y + (f32(s) + f32(j) * f32(VBAO_STEPS)) * 0.6180339887);
            var t = (f32(j) + sample_noise) / f32(VBAO_STEPS);
            t = t * t;
            let off = max(t * radius_px, f32(j) + 1.5);
            let q0 = px + omega * off;
            let q1 = px - omega * off;
            let d0 = load_depth(q0);
            let d1 = load_depth(q1);
            if d0 < 1.0 {
                vbao_process_sample(
                    world_at(q0, d0) - p_bias,
                    v,
                    -1.0,
                    n_norm,
                    thickness,
                    falloff_mul,
                    falloff_add,
                    &bitmask,
                );
            }
            if d1 < 1.0 {
                vbao_process_sample(
                    world_at(q1, d1) - p_bias,
                    v,
                    1.0,
                    n_norm,
                    thickness,
                    falloff_mul,
                    falloff_add,
                    &bitmask,
                );
            }
        }
        occluded_bits += countOneBits(bitmask);
    }
    let visibility = 1.0 - f32(occluded_bits) / (f32(VBAO_SLICES) * VBAO_SECTORS);
    return clamp(visibility, 0.03, 1.0);
}

@fragment fn vbao_fs(in: FsOut) -> GtaoOut {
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
    // Keep the legacy contact-shadow jitter independent of the AO sampling pattern.
    let idx = u32(hp.x & 3) + 4u * u32(hp.y & 3);
    let jit = (f32((idx * 11u + 5u) % 16u) + 0.5) / 16.0;
    var ao = 1.0;
    let max_d = realism.ao.z;
    if realism.flags.x != 0u && z < max_d {
        let radius_px = min(realism.ao.x * pixels_per_metre(z), 0.25 * vp.w);
        if radius_px > 1.0 {
            ao = vbao(p, n, v, px, depth, z, radius_px, hp);
            ao = pow(ao, realism.ao.y);
            ao = mix(ao, 1.0, smoothstep(0.75 * max_d, max_d, z));
        }
    }
    var cs = 1.0;
    if realism.flags.y != 0u {
        cs = contact_shadow(p, n, z, jit);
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

fn min_abs_slope(a: f32, b: f32) -> f32 {
    return select(b, a, abs(a) < abs(b));
}

fn load_half_normal(q: vec2i) -> vec3f {
    return oct_decode(textureLoad(normal_tex, clamp_px(vec2f(q * 2) + vec2f(0.5)), 0).xy);
}

// Normal-aware + slope-adjusted 3x3 spatial denoise, adapted from Bevy v0.20.1 (commit a0577b5c)
// `crates/bevy_pbr/src/ssao/spatial_denoise.wesl` & `ssao.wesl::calculate_neighboring_depth_differences`
// (MIT OR Apache-2.0, THIRD_PARTY.md). Reuses the already-bound prepass `normal_tex` (0 new textures)
// to prevent AO leaking across 90-degree wall/ground corners while keeping sloped surfaces smooth.
fn blur_normal_aware(c: vec2i, size: vec2i, centre: vec4f) -> vec4f {
    let last = size - vec2i(1);
    let n_c = load_half_normal(c);
    let z_l = textureLoad(ao_raw, clamp(c + vec2i(-1, 0), vec2i(0), last), 0).z;
    let z_r = textureLoad(ao_raw, clamp(c + vec2i(1, 0), vec2i(0), last), 0).z;
    let z_u = textureLoad(ao_raw, clamp(c + vec2i(0, -1), vec2i(0), last), 0).z;
    let z_d = textureLoad(ao_raw, clamp(c + vec2i(0, 1), vec2i(0), last), 0).z;
    let raw_dx = min_abs_slope(z_r - centre.z, centre.z - z_l);
    let raw_dy = min_abs_slope(z_d - centre.z, centre.z - z_u);
    let max_slope = 0.25 * max(centre.z, 0.1);
    let dz_dx = select(0.0, raw_dx, abs(raw_dx) < max_slope);
    let dz_dy = select(0.0, raw_dy, abs(raw_dy) < max_slope);
    let depth_scale = max(0.025 * centre.z, 0.02);

    var acc = centre.xyw * 1.2;
    var wsum = 1.2;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            if x == 0 && y == 0 {
                continue;
            }
            let q = clamp(c + vec2i(x, y), vec2i(0), last);
            let t = textureLoad(ao_raw, q, 0);
            if t.z > 1e8 {
                continue;
            }
            let dz_raw = abs(t.z - centre.z);
            let dz_plane = abs(t.z - (centre.z + f32(x) * dz_dx + f32(y) * dz_dy));
            let dz = min(dz_raw, dz_plane);
            let dw = saturate(1.25 - dz / depth_scale);
            let n_q = load_half_normal(q);
            let nw = pow(saturate(dot(n_c, n_q)), 8.0);
            let sw = select(1.0, 0.85, x != 0 && y != 0);
            let wgt = sw * dw * nw;
            acc += t.xyw * wgt;
            wsum += wgt;
        }
    }
    let r = acc / max(wsum, 1e-4);
    return vec4f(r.x, centre.y, centre.z, r.z);
}

@fragment fn vbao_blur_fs(in: FsOut) -> @location(0) vec4f {
    let c = vec2i(floor(in.pos.xy));
    let size = vec2i(textureDimensions(ao_raw));
    let centre = textureLoad(ao_raw, c, 0);
    if centre.z > 1e8 {
        return centre;
    }
    return blur_normal_aware(c, size, centre);
}
