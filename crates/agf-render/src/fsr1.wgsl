// AMD FidelityFX Super Resolution 1.0 (FSR 1.0, MIT, GPUOpen-Effects/FidelityFX-FSR):
// Edge-Adaptive Spatial Upsampling (EASU) + Robust Contrast-Adaptive Sharpening (RCAS).
//
// Operates in HDR (`Rgba16Float`) via an exact reversible perceptual tonemap
// `p = sqrt(c / (1 + max3(c)))` so edge gradients, Lanczos2 anti-ringing, and RCAS contrast
// limiters see display-like perceptual values without firefly blowup, then inverts back to
// scene-referred linear HDR (`t = p*p; c = t / (1 - max3(t))`) for downstream DoF / bloom /
// tonemapping.

struct Fsr1Params {
    // xy = input (render) resolution, zw = output resolution
    sizes: vec4u,
    // x = input_w / output_w, y = input_h / output_h, z = rcas sharp scale (0 = bypass), w = reserved
    scale_sharp: vec4f,
};

@group(0) @binding(0) var<uniform> params: Fsr1Params;
@group(0) @binding(1) var src_tex: texture_2d<f32>;
@group(0) @binding(2) var dst_tex: texture_storage_2d<rgba16float, write>;

fn max3(c: vec3f) -> f32 {
    return max(c.x, max(c.y, c.z));
}

// Perceptual luma used by FSR 1.0 EASU/RCAS: 0.5*G + 0.25*(R + B).
fn fsr_luma(c: vec3f) -> f32 {
    return 0.5 * c.y + 0.25 * (c.x + c.z);
}

// Reversible perceptual tonemap: linear HDR [0, inf) -> perceptual [0, 1).
fn rev_tm(c: vec3f) -> vec3f {
    let pos = max(c, vec3f(0.0));
    let m = max3(pos);
    return sqrt(pos / (1.0 + m));
}

// Exact algebraic inverse of `rev_tm` on [0, 1).
fn inv_rev_tm(p: vec3f) -> vec3f {
    let q = clamp(p, vec3f(0.0), vec3f(0.99995));
    let t = q * q;
    return t / max(1.0 - max3(t), 1e-4);
}

fn load_in_perceptual(coord: vec2i, max_coord: vec2i) -> vec3f {
    let p = clamp(coord, vec2i(0), max_coord);
    return rev_tm(textureLoad(src_tex, p, 0).rgb);
}

// Accumulate directional gradient (`dir`) and edge confidence (`len`) from one 5-tap cross
// centered on `c` with bilinear quadrant weight `w` (`FsrEasuSetF`).
fn easu_set(
    dir: ptr<function, vec2f>,
    len: ptr<function, f32>,
    w: f32,
    b: f32,
    d: f32,
    c: f32,
    f: f32,
    h: f32,
) {
    let dir_x = f - d;
    let len_x_denom = max(abs(f - c), abs(c - d));
    let rcp_x = select(0.0, 1.0 / len_x_denom, len_x_denom > 1e-6);
    let lx = saturate(abs(dir_x) * rcp_x);
    (*dir).x += dir_x * w;
    (*len) += lx * lx * w;

    let dir_y = h - b;
    let len_y_denom = max(abs(h - c), abs(c - b));
    let rcp_y = select(0.0, 1.0 / len_y_denom, len_y_denom > 1e-6);
    let ly = saturate(abs(dir_y) * rcp_y);
    (*dir).y += dir_y * w;
    (*len) += ly * ly * w;
}

// Anisotropic Lanczos2 approximation tap (`FsrEasuTapF`).
// `dir` points along the gradient (across the edge); `len2.x >= 1` tightens the kernel across the
// edge while `len2.y <= 1` stretches it along the edge to reconstruct clean diagonal contours.
fn easu_tap(
    a_c: ptr<function, vec3f>,
    a_w: ptr<function, f32>,
    off: vec2f,
    dir: vec2f,
    len2: vec2f,
    lob: f32,
    clp: f32,
    col: vec3f,
) {
    let v = vec2f(
        off.x * dir.x + off.y * dir.y,
        off.x * (-dir.y) + off.y * dir.x,
    ) * len2;
    let d2 = min(dot(v, v), clp);
    var wb = (2.0 / 5.0) * d2 - 1.0;
    var wa = lob * d2 - 1.0;
    wb = wb * wb;
    wa = wa * wa;
    wb = (25.0 / 16.0) * wb - (25.0 / 16.0 - 1.0);
    let w = wb * wa;
    (*a_c) += col * w;
    (*a_w) += w;
}

@compute @workgroup_size(8, 8, 1)
fn easu_main(@builtin(global_invocation_id) gid: vec3u) {
    if gid.x >= params.sizes.z || gid.y >= params.sizes.w {
        return;
    }
    let max_in = vec2i(params.sizes.xy) - vec2i(1);
    // Input texel-center coordinate corresponding to output pixel center.
    let pp = (vec2f(gid.xy) + vec2f(0.5)) * params.scale_sharp.xy - vec2f(0.5);
    let fp_f = floor(pp);
    let f = pp - fp_f;
    let fp = vec2i(fp_f);

    // 12-tap cross footprint:
    //       [b] [c]
    //   [e] [f] [g] [h]
    //   [i] [j] [k] [l]
    //       [n] [o]
    let cb = load_in_perceptual(fp + vec2i(0, -1), max_in);
    let cc = load_in_perceptual(fp + vec2i(1, -1), max_in);
    let ce = load_in_perceptual(fp + vec2i(-1, 0), max_in);
    let cf = load_in_perceptual(fp + vec2i(0, 0), max_in);
    let cg = load_in_perceptual(fp + vec2i(1, 0), max_in);
    let ch = load_in_perceptual(fp + vec2i(2, 0), max_in);
    let ci = load_in_perceptual(fp + vec2i(-1, 1), max_in);
    let cj = load_in_perceptual(fp + vec2i(0, 1), max_in);
    let ck = load_in_perceptual(fp + vec2i(1, 1), max_in);
    let cl = load_in_perceptual(fp + vec2i(2, 1), max_in);
    let cn = load_in_perceptual(fp + vec2i(0, 2), max_in);
    let co = load_in_perceptual(fp + vec2i(1, 2), max_in);

    let b_l = fsr_luma(cb);
    let c_l = fsr_luma(cc);
    let e_l = fsr_luma(ce);
    let f_l = fsr_luma(cf);
    let g_l = fsr_luma(cg);
    let h_l = fsr_luma(ch);
    let i_l = fsr_luma(ci);
    let j_l = fsr_luma(cj);
    let k_l = fsr_luma(ck);
    let l_l = fsr_luma(cl);
    let n_l = fsr_luma(cn);
    let o_l = fsr_luma(co);

    var dir = vec2f(0.0);
    var len = 0.0;
    easu_set(&dir, &len, (1.0 - f.x) * (1.0 - f.y), b_l, e_l, f_l, g_l, j_l);
    easu_set(&dir, &len, f.x * (1.0 - f.y), c_l, f_l, g_l, h_l, k_l);
    easu_set(&dir, &len, (1.0 - f.x) * f.y, f_l, i_l, j_l, k_l, n_l);
    easu_set(&dir, &len, f.x * f.y, g_l, j_l, k_l, l_l, o_l);

    let dir2 = dot(dir, dir);
    if dir2 < (1.0 / 32768.0) {
        dir = vec2f(1.0, 0.0);
    } else {
        dir *= inverseSqrt(dir2);
    }
    len = len * 0.5;
    len = len * len;

    let stretch = (dir.x * dir.x + dir.y * dir.y) / max(abs(dir.x), abs(dir.y));
    let len2 = vec2f(1.0 + (stretch - 1.0) * len, 1.0 - 0.5 * len);
    let lob = 0.5 + ((1.0 / 4.0 - 0.04) - 0.5) * len;
    let clp = 1.0 / lob;

    var a_c = vec3f(0.0);
    var a_w = 0.0;
    easu_tap(&a_c, &a_w, vec2f(0.0, -1.0) - f, dir, len2, lob, clp, cb);
    easu_tap(&a_c, &a_w, vec2f(1.0, -1.0) - f, dir, len2, lob, clp, cc);
    easu_tap(&a_c, &a_w, vec2f(-1.0, 0.0) - f, dir, len2, lob, clp, ce);
    easu_tap(&a_c, &a_w, vec2f(0.0, 0.0) - f, dir, len2, lob, clp, cf);
    easu_tap(&a_c, &a_w, vec2f(1.0, 0.0) - f, dir, len2, lob, clp, cg);
    easu_tap(&a_c, &a_w, vec2f(2.0, 0.0) - f, dir, len2, lob, clp, ch);
    easu_tap(&a_c, &a_w, vec2f(-1.0, 1.0) - f, dir, len2, lob, clp, ci);
    easu_tap(&a_c, &a_w, vec2f(0.0, 1.0) - f, dir, len2, lob, clp, cj);
    easu_tap(&a_c, &a_w, vec2f(1.0, 1.0) - f, dir, len2, lob, clp, ck);
    easu_tap(&a_c, &a_w, vec2f(2.0, 1.0) - f, dir, len2, lob, clp, cl);
    easu_tap(&a_c, &a_w, vec2f(0.0, 2.0) - f, dir, len2, lob, clp, cn);
    easu_tap(&a_c, &a_w, vec2f(1.0, 2.0) - f, dir, len2, lob, clp, co);

    // Anti-ringing clamp to the inner 2x2 neighborhood.
    let min4 = min(min(cf, cg), min(cj, ck));
    let max4 = max(max(cf, cg), max(cj, ck));
    let out_p = select(cf, clamp(a_c / a_w, min4, max4), a_w > 1e-6);
    textureStore(dst_tex, vec2i(gid.xy), vec4f(inv_rev_tm(out_p), 1.0));
}

// FSR 1.0 RCAS limit constant: 0.25 - 1/16 = 0.1875.
const FSR_RCAS_LIMIT: f32 = 0.1875;

@compute @workgroup_size(8, 8, 1)
fn rcas_main(@builtin(global_invocation_id) gid: vec3u) {
    if gid.x >= params.sizes.z || gid.y >= params.sizes.w {
        return;
    }
    let p = vec2i(gid.xy);
    let sharp = params.scale_sharp.z;
    if sharp <= 0.0 {
        let raw = textureLoad(src_tex, p, 0).rgb;
        textureStore(dst_tex, p, vec4f(max(raw, vec3f(0.0)), 1.0));
        return;
    }
    let max_out = vec2i(params.sizes.zw) - vec2i(1);
    let b = load_in_perceptual(p + vec2i(0, -1), max_out);
    let d = load_in_perceptual(p + vec2i(-1, 0), max_out);
    let e = load_in_perceptual(p, max_out);
    let f = load_in_perceptual(p + vec2i(1, 0), max_out);
    let h = load_in_perceptual(p + vec2i(0, 1), max_out);

    let mn4 = min(min(b, d), min(f, h));
    let mx4 = max(max(b, d), max(f, h));

    // Exact per-channel clipping limiters (AMD FSR 1.0 RCAS).
    let hit_min = min(mn4, e) / max(4.0 * mx4, vec3f(1e-5));
    let hit_max = (vec3f(1.0) - max(mx4, e)) / min(4.0 * min(mn4, e) - vec3f(4.0), vec3f(-1e-5));
    let lobe_rgb = max(-hit_min, hit_max);
    let lobe = max(-FSR_RCAS_LIMIT, min(max3(lobe_rgb), 0.0)) * sharp;

    let out_p = (lobe * (b + d + f + h) + e) / (4.0 * lobe + 1.0);
    textureStore(dst_tex, p, vec4f(inv_rev_tm(out_p), 1.0));
}
