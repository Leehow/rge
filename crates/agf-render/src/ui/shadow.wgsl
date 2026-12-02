// Analytical Gaussian Rounded-Box Shadow (single draw call, zero blur passes)
struct ShadowUniforms {
    // [x, y, w, h] of expanded shadow target box in physical pixels
    rect: vec4f,
    // [tl, tr, br, bl] in physical pixels
    radius: vec4f,
    // [x, y, w, h] clip rect
    clip_rect: vec4f,
    clip_radius: vec4f,
    color: vec4f,
    // [viewport_w, viewport_h, blur_sigma_px, expand_px]
    extra: vec4f,
};

@group(0) @binding(0) var<uniform> u: ShadowUniforms;

struct VsOut {
    @builtin(position) pos: vec4f,
    @location(0) px: vec2f,
};

fn erf_approx(x: vec2f) -> vec2f {
    let s = sign(x);
    let a = abs(x);
    let t = 1.0 + (0.278393 + (0.230389 + 0.078108 * (a * a)) * a) * a;
    let t2 = t * t;
    return s - s / (t2 * t2);
}

fn sd_rounded_box(p: vec2f, half_size: vec2f, r: vec4f) -> f32 {
    let rx = select(vec2f(r.x, r.w), vec2f(r.y, r.z), p.x > 0.0);
    let rad = select(rx.x, rx.y, p.y > 0.0);
    let cr = clamp(rad, 0.0, min(half_size.x, half_size.y));
    let q = abs(p) - half_size + vec2f(cr);
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2f(0.0))) - cr;
}

fn rounded_box_shadow_x(x: f32, y: f32, sigma: f32, corner: f32, half_size: vec2f) -> f32 {
    let delta = min(half_size.y - corner - abs(y), 0.0);
    let curved = half_size.x - corner + sqrt(max(0.0, corner * corner - delta * delta));
    let integral = 0.5 + 0.5 * erf_approx((vec2f(x) + vec2f(-curved, curved)) * (0.70710678 / sigma));
    return integral.y - integral.x;
}

fn rounded_box_shadow(p: vec2f, half_size: vec2f, sigma: f32, corner: f32) -> f32 {
    let low = p.y - half_size.y;
    let high = p.y + half_size.y;
    let start = clamp(-3.0 * sigma, low, high);
    let end = clamp(3.0 * sigma, low, high);
    let step = (end - start) / 6.0;
    if step <= 0.0001 {
        return 0.0;
    }
    let y0 = start + step * 0.5;
    var value = 0.0;
    let inv_norm = 0.39894228 / sigma;
    for (var i = 0; i < 6; i++) {
        let yi = y0 + f32(i) * step;
        let weight = exp(-0.5 * (yi * yi) / (sigma * sigma)) * inv_norm;
        value += rounded_box_shadow_x(p.x, p.y - yi, sigma, corner, half_size) * weight * step;
    }
    return clamp(value, 0.0, 1.0);
}

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VsOut {
    let corners = array<vec2f, 6>(
        vec2f(0.0, 0.0), vec2f(1.0, 0.0), vec2f(1.0, 1.0),
        vec2f(0.0, 0.0), vec2f(1.0, 1.0), vec2f(0.0, 1.0),
    );
    let c = corners[vi];
    let pad = u.extra.w;
    let px = vec2f(
        u.rect.x - pad + c.x * (u.rect.z + pad * 2.0),
        u.rect.y - pad + c.y * (u.rect.w + pad * 2.0),
    );
    let ndc = vec2f(
        px.x / u.extra.x * 2.0 - 1.0,
        1.0 - px.y / u.extra.y * 2.0,
    );
    return VsOut(vec4f(ndc, 0.0, 1.0), px);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4f {
    let clip_half = u.clip_rect.zw * 0.5;
    let clip_center = u.clip_rect.xy + clip_half;
    let cd = sd_rounded_box(in.px - clip_center, clip_half, u.clip_radius);
    let clip_alpha = smoothstep(0.6, -0.6, cd);
    if clip_alpha <= 0.001 {
        discard;
    }

    let half_size = u.rect.zw * 0.5;
    let center = u.rect.xy + half_size;
    let p = in.px - center;
    let sigma = max(u.extra.z, 0.75);
    let avg_r = clamp((u.radius.x + u.radius.y + u.radius.z + u.radius.w) * 0.25, 0.0, min(half_size.x, half_size.y));
    let alpha = rounded_box_shadow(p, half_size, sigma, avg_r);
    if alpha <= 0.001 {
        discard;
    }
    return vec4f(u.color.rgb, u.color.a * alpha * clip_alpha);
}
