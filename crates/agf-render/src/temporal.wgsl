// Temporal resolve / upscale (ADR-019, WGSL backend): TAA at 100 % render scale, TAAU below.
// Inputs at render resolution: jittered HDR colour, jittered prepass depth (current and
// previous frame). History and outputs at output resolution. Motion comes from camera
// reprojection of the depth buffer; skinned meshes write per-pixel motion (ADR-026, `motion.wgsl`)
// which replaces it where written; other self-moving objects (wind) rely on the neighbourhood
// clip (docs/08 §8.3c).

struct TemporalGpu {
    cur_inv_jit: mat4x4f,   // current jittered inverse view-projection (depth -> world)
    prev_vp: mat4x4f,       // previous unjittered view-projection
    prev_inv_jit: mat4x4f,  // previous jittered inverse view-projection
    eye: vec4f,             // xyz = current eye; w = 1 perspective
    sizes: vec4f,           // render w, h, output w, h
    jitter: vec4f,          // current jitter (render px, +x right, +y down), previous jitter
    params: vec4f,          // x = min history blend, y = clip gamma, z = 1 reset, w = disocclusion floor
    sharpen: vec4f,         // x = RCAS strength (0 = copy), y = 1 when the motion target is valid
};

@group(0) @binding(0) var<uniform> t: TemporalGpu;
@group(0) @binding(1) var cur_color: texture_2d<f32>;
@group(0) @binding(2) var cur_depth: texture_depth_2d;
@group(0) @binding(3) var prev_depth: texture_depth_2d;
@group(0) @binding(4) var history: texture_2d<f32>;
@group(0) @binding(5) var lin: sampler;
@group(0) @binding(6) var motion_tex: texture_2d<f32>;

struct VsOut {
    @builtin(position) pos: vec4f,
};

@vertex fn vs_fullscreen(@builtin(vertex_index) i: u32) -> VsOut {
    let p = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
    return VsOut(vec4f(p[i], 0.0, 1.0));
}

fn luma(c: vec3f) -> f32 {
    return dot(c, vec3f(0.2126, 0.7152, 0.0722));
}

fn to_ycocg(c: vec3f) -> vec3f {
    return vec3f(
        dot(c, vec3f(0.25, 0.5, 0.25)),
        dot(c, vec3f(0.5, 0.0, -0.5)),
        dot(c, vec3f(-0.25, 0.5, -0.25)),
    );
}

fn from_ycocg(c: vec3f) -> vec3f {
    return vec3f(c.x + c.y - c.z, c.x + c.z, c.x - c.y - c.z);
}

// World position of a render texel centre at `depth` under a (jittered) inverse view-projection.
fn world_at(inv: mat4x4f, texel: vec2i, depth: f32, size: vec2f) -> vec3f {
    let uv = (vec2f(texel) + 0.5) / size;
    let h = inv * vec4f(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, depth, 1.0);
    return h.xyz / h.w;
}

// Clip `p` towards the centre of the box [lo, hi] (Playdead INSIDE).
fn clip_aabb(lo: vec3f, hi: vec3f, p: vec3f) -> vec3f {
    let c = 0.5 * (hi + lo);
    let e = 0.5 * (hi - lo) + vec3f(1e-5);
    let v = p - c;
    let u = abs(v / e);
    let m = max(u.x, max(u.y, u.z));
    if m > 1.0 {
        return c + v / m;
    }
    return p;
}

fn hist_at(uv: vec2f) -> vec4f {
    return textureSampleLevel(history, lin, uv, 0.0);
}

// Catmull-Rom history fetch with 5 bilinear taps (keeps the history sharp under motion).
// Alpha (accumulated frame count) comes from the centre tap.
fn sample_history(uv: vec2f, size: vec2f) -> vec4f {
    let sp = uv * size;
    let t1 = floor(sp - 0.5) + 0.5;
    let f = sp - t1;
    let w0 = f * (-0.5 + f * (1.0 - 0.5 * f));
    let w1 = 1.0 + f * f * (-2.5 + 1.5 * f);
    let w2 = f * (0.5 + f * (2.0 - 1.5 * f));
    let w3 = f * f * (-0.5 + 0.5 * f);
    let w12 = w1 + w2;
    let o12 = w2 / w12;
    let p0 = (t1 - 1.0) / size;
    let p3 = (t1 + 2.0) / size;
    let p12 = (t1 + o12) / size;
    let centre = hist_at(p12);
    var c = hist_at(vec2f(p12.x, p0.y)).rgb * (w12.x * w0.y);
    c += hist_at(vec2f(p0.x, p12.y)).rgb * (w0.x * w12.y);
    c += centre.rgb * (w12.x * w12.y);
    c += hist_at(vec2f(p3.x, p12.y)).rgb * (w3.x * w12.y);
    c += hist_at(vec2f(p12.x, p3.y)).rgb * (w12.x * w3.y);
    let wsum = w12.x * w0.y + w0.x * w12.y + w12.x * w12.y + w3.x * w12.y + w12.x * w3.y;
    return vec4f(max(c / wsum, vec3f(0.0)), centre.a);
}

@fragment fn resolve(in: VsOut) -> @location(0) vec4f {
    let rsize = t.sizes.xy;
    let osize = t.sizes.zw;
    let uv = in.pos.xy / osize;
    // Unjittered render-space position of this output pixel; render texel i samples the
    // unjittered position i + 0.5 - jitter.
    let q = uv * rsize;
    let jit = t.jitter.xy;
    let base = vec2i(floor(q + jit));
    let maxi = vec2i(rsize) - vec2i(1);

    var m1 = vec3f(0.0);
    var m2 = vec3f(0.0);
    var mn = vec3f(1e9);
    var mx = vec3f(-1e9);
    // Current estimate: the sample nearest to this output pixel, with a confidence weight from
    // its distance in output pixels (narrow Gaussian). The history stores the accumulated
    // weight, so the resolve converges to the weighted mean of every sample that landed near
    // the pixel (a box-like filter at 100 %, proper reconstruction below 100 %).
    let to_out = osize.x / rsize.x;
    var current = vec3f(0.0);
    var nearest_d2 = 1e9;
    var best_depth = 2.0;
    var best_texel = clamp(base, vec2i(0), maxi);
    for (var dy = -1; dy <= 1; dy++) {
        for (var dx = -1; dx <= 1; dx++) {
            let o = base + vec2i(dx, dy);
            let p = clamp(o, vec2i(0), maxi);
            let c = max(textureLoad(cur_color, p, 0).rgb, vec3f(0.0));
            let y = to_ycocg(c);
            m1 += y;
            m2 += y * y;
            mn = min(mn, y);
            mx = max(mx, y);
            let d = (vec2f(o) + 0.5 - jit - q) * to_out;
            let d2 = dot(d, d);
            if d2 < nearest_d2 {
                nearest_d2 = d2;
                current = c;
            }
            let z = textureLoad(cur_depth, p, 0);
            if z < best_depth {
                best_depth = z;
                best_texel = p;
            }
        }
    }
    let w_cur = exp(-2.0 * nearest_d2);
    m1 /= 9.0;
    m2 /= 9.0;
    let sigma = sqrt(max(m2 - m1 * m1, vec3f(0.0)));

    // Camera reprojection of the closest depth in the 3x3 (dilates foreground motion onto edges).
    let pw = world_at(t.cur_inv_jit, best_texel, best_depth, rsize);
    let cur_point_uv = (vec2f(best_texel) + 0.5 - jit) / rsize;
    let pc = t.prev_vp * vec4f(pw, 1.0);
    var valid = t.params.z < 0.5 && pc.w > 1e-6;
    let pn = pc.xy / max(pc.w, 1e-6);
    let prev_point_uv = vec2f(pn.x * 0.5 + 0.5, 0.5 - pn.y * 0.5);
    var velocity = cur_point_uv - prev_point_uv;
    // Skinned surfaces carry their own motion (joint palette and transform of the last frame).
    let mv = textureLoad(motion_tex, clamp(best_texel, vec2i(0), vec2i(textureDimensions(motion_tex)) - 1), 0);
    let object_motion = t.sharpen.y > 0.5 && mv.b > 0.5;
    if object_motion {
        velocity = mv.xy;
    }
    let huv = uv - velocity;
    valid = valid && all(huv >= vec2f(0.0)) && all(huv <= vec2f(1.0));

    // Disocclusion: the previous depth around the reprojected point must hold the same surface.
    var disoccluded = false;
    // A moving surface is not where the previous depth had it: skip the test on object motion.
    if valid && best_depth < 1.0 && !object_motion {
        let pq = huv * rsize + t.jitter.zw;
        let pb = vec2i(floor(pq - 0.5));
        var nearest = 1e9;
        for (var j = 0; j <= 1; j++) {
            for (var i = 0; i <= 1; i++) {
                let p = clamp(pb + vec2i(i, j), vec2i(0), maxi);
                let z = textureLoad(prev_depth, p, 0);
                if z < 1.0 {
                    nearest = min(nearest, distance(world_at(t.prev_inv_jit, p, z, rsize), pw));
                }
            }
        }
        let dist = select(1.0, distance(pw, t.eye.xyz), t.eye.w > 0.5);
        disoccluded = nearest > 0.05 + 0.03 * dist;
    }

    var out_rgb = current;
    var n_new = w_cur;
    if valid {
        let h = sample_history(huv, osize);
        // Accumulated sample weight, capped so old samples fade (exponential history).
        var n = min(h.a, 1.0 / t.params.x - 1.0);
        // Clip the history to the current neighbourhood (variance clip in YCoCg, tightened by
        // motion so moving edges do not drag stale colour).
        let vel_px = length(velocity * osize);
        let gamma = mix(t.params.y, 0.75, saturate(vel_px / 6.0));
        let lo = max(mn, m1 - gamma * sigma);
        let hi = min(mx, m1 + gamma * sigma);
        let hist = from_ycocg(clip_aabb(lo, hi, to_ycocg(h.rgb)));
        var alpha = w_cur / (n + w_cur);
        if disoccluded {
            alpha = max(alpha, t.params.w);
            n = 0.0;
        }
        // Luminance-weighted blend (anti-flicker for bright sub-pixel features).
        let wc = alpha / (1.0 + luma(current));
        let wh = (1.0 - alpha) / (1.0 + luma(hist));
        out_rgb = (current * wc + hist * wh) / max(wc + wh, 1e-6);
        n_new = n + w_cur;
    }
    return vec4f(out_rgb, n_new);
}

// ---------------------------------------------------------------------------------------------
// RCAS-style sharpen (robust contrast-adaptive sharpening) at output resolution. Works on a
// reversible tonemap of the HDR colour so the limiter sees display-like values.
// ---------------------------------------------------------------------------------------------
@group(0) @binding(6) var sharpen_src: texture_2d<f32>;

fn max3(c: vec3f) -> f32 {
    return max(c.x, max(c.y, c.z));
}

fn tm(c: vec3f) -> vec3f {
    return c / (1.0 + max3(c));
}

fn itm(c: vec3f) -> vec3f {
    return c / max(1.0 - max3(c), 1e-4);
}

fn load_tm(p: vec2i) -> vec3f {
    let m = vec2i(t.sizes.zw) - vec2i(1);
    return tm(max(textureLoad(sharpen_src, clamp(p, vec2i(0), m), 0).rgb, vec3f(0.0)));
}

@fragment fn rcas(in: VsOut) -> @location(0) vec4f {
    let p = vec2i(in.pos.xy);
    let e = load_tm(p);
    let strength = t.sharpen.x;
    if strength <= 0.0 {
        return vec4f(itm(e), 1.0);
    }
    let b = load_tm(p + vec2i(0, -1));
    let d = load_tm(p + vec2i(-1, 0));
    let f = load_tm(p + vec2i(1, 0));
    let h = load_tm(p + vec2i(0, 1));
    let mn4 = min(min(b, d), min(f, h));
    let mx4 = max(max(b, d), max(f, h));
    let hit_min = min(mn4, e) / (4.0 * mx4 + vec3f(1e-5));
    let hit_max = (vec3f(1.0) - max(mx4, e)) / (4.0 * min(mn4, e) - vec3f(4.0));
    let lobe3 = max(-hit_min, hit_max);
    let lobe = max(-0.1875, min(max3(lobe3), 0.0)) * strength;
    let o = (lobe * (b + d + f + h) + e) / (4.0 * lobe + 1.0);
    return vec4f(itm(saturate(o)), 1.0);
}
