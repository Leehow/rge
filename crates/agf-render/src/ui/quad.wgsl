// Analytical SDF Rounded Rect + Linear Gradient + Border + Rounded Clip
struct QuadUniforms {
    // [x, y, w, h] in physical pixels
    rect: vec4f,
    // [tl, tr, br, bl] in physical pixels
    radius: vec4f,
    // [x, y, w, h] in physical pixels
    clip_rect: vec4f,
    // [tl, tr, br, bl] in physical pixels
    clip_radius: vec4f,
    color_from: vec4f,
    color_to: vec4f,
    border_color: vec4f,
    // [viewport_w, viewport_h, border_width_px, gradient_angle_rad]
    extra: vec4f,
};

@group(0) @binding(0) var<uniform> u: QuadUniforms;

struct VsOut {
    @builtin(position) pos: vec4f,
    @location(0) px: vec2f,
};

fn sd_rounded_box(p: vec2f, half_size: vec2f, r: vec4f) -> f32 {
    // r = (tl, tr, br, bl) in screen coords (y down: top is y < 0, bottom is y > 0)
    let rx = select(vec2f(r.x, r.w), vec2f(r.y, r.z), p.x > 0.0);
    let rad = select(rx.x, rx.y, p.y > 0.0);
    let max_r = min(half_size.x, half_size.y);
    let cr = clamp(rad, 0.0, max_r);
    let q = abs(p) - half_size + vec2f(cr);
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2f(0.0))) - cr;
}

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VsOut {
    let corners = array<vec2f, 6>(
        vec2f(0.0, 0.0), vec2f(1.0, 0.0), vec2f(1.0, 1.0),
        vec2f(0.0, 0.0), vec2f(1.0, 1.0), vec2f(0.0, 1.0),
    );
    let c = corners[vi];
    let pad = 1.5;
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
    let half_size = u.rect.zw * 0.5;
    let center = u.rect.xy + half_size;
    let p = in.px - center;
    let d = sd_rounded_box(p, half_size, u.radius);
    let outer_alpha = smoothstep(0.6, -0.6, d);
    if outer_alpha <= 0.001 {
        discard;
    }

    // Rounded ancestor clip
    let clip_half = u.clip_rect.zw * 0.5;
    let clip_center = u.clip_rect.xy + clip_half;
    let cd = sd_rounded_box(in.px - clip_center, clip_half, u.clip_radius);
    let clip_alpha = smoothstep(0.6, -0.6, cd);
    if clip_alpha <= 0.001 {
        discard;
    }

    // Gradient fill
    let uv = clamp((in.px - u.rect.xy) / max(u.rect.zw, vec2f(1.0)), vec2f(0.0), vec2f(1.0));
    let ang = u.extra.w;
    let dir = vec2f(cos(ang), sin(ang));
    let t = clamp(dot(uv - vec2f(0.5), dir) + 0.5, 0.0, 1.0);
    var col = mix(u.color_from, u.color_to, t);

    // Crisp inner border
    let bw = u.extra.z;
    if bw > 0.05 && u.border_color.a > 0.001 {
        let inner_d = d + bw;
        let border_mix = smoothstep(-0.6, 0.6, inner_d);
        // Blend border over fill using premultiplied-like straight compositing
        let ba = u.border_color.a * border_mix;
        let out_a = ba + col.a * (1.0 - ba);
        if out_a > 0.0001 {
            let out_rgb = (u.border_color.rgb * ba + col.rgb * col.a * (1.0 - ba)) / out_a;
            col = vec4f(out_rgb, out_a);
        }
    }

    return vec4f(col.rgb, col.a * outer_alpha * clip_alpha);
}
