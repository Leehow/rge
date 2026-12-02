// Analytical SDF Radial Arc / Progress Ring & Capsule Line Segment
struct VectorUniforms {
    // [x, y, w, h] bounding box in physical pixels
    rect: vec4f,
    clip_rect: vec4f,
    clip_radius: vec4f,
    color_from: vec4f,
    color_to: vec4f,
    // Mode 0 (Arc): [start_angle_rad, sweep_angle_rad, thickness_px, rounded_caps]
    // Mode 1 (Line): [p0_x, p0_y, p1_x, p1_y] in physical pixels
    geom: vec4f,
    // [viewport_w, viewport_h, mode (0=arc, 1=line), line_thickness_px]
    extra: vec4f,
};

@group(0) @binding(0) var<uniform> u: VectorUniforms;

struct VsOut {
    @builtin(position) pos: vec4f,
    @location(0) px: vec2f,
};

fn sd_rounded_box(p: vec2f, half_size: vec2f, r: vec4f) -> f32 {
    let rx = select(vec2f(r.x, r.w), vec2f(r.y, r.z), p.x > 0.0);
    let rad = select(rx.x, rx.y, p.y > 0.0);
    let cr = clamp(rad, 0.0, min(half_size.x, half_size.y));
    let q = abs(p) - half_size + vec2f(cr);
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2f(0.0))) - cr;
}

fn sd_segment(p: vec2f, a: vec2f, b: vec2f) -> vec2f {
    let pa = p - a;
    let ba = b - a;
    let h = clamp(dot(pa, ba) / max(dot(ba, ba), 0.0001), 0.0, 1.0);
    return vec2f(length(pa - ba * h), h);
}

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VsOut {
    let corners = array<vec2f, 6>(
        vec2f(0.0, 0.0), vec2f(1.0, 0.0), vec2f(1.0, 1.0),
        vec2f(0.0, 0.0), vec2f(1.0, 1.0), vec2f(0.0, 1.0),
    );
    let c = corners[vi];
    let pad = max(u.extra.w, 2.0) + 2.0;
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

    if u.extra.z > 0.5 {
        // Mode 1: Capsule line segment
        let res = sd_segment(in.px, u.geom.xy, u.geom.zw);
        let half_w = max(u.extra.w * 0.5, 0.5);
        let d = res.x - half_w;
        let a = smoothstep(0.7, -0.7, d);
        if a <= 0.001 {
            discard;
        }
        let col = mix(u.color_from, u.color_to, res.y);
        return vec4f(col.rgb, col.a * a * clip_alpha);
    }

    // Mode 0: Radial arc / ring progress bar
    let center = u.rect.xy + u.rect.zw * 0.5;
    let thickness = max(u.geom.z, 1.0);
    let outer_r = min(u.rect.z, u.rect.w) * 0.5;
    let mid_r = max(outer_r - thickness * 0.5, 1.0);
    let p = in.px - center;
    let dist_r = abs(length(p) - mid_r) - thickness * 0.5;

    let start_ang = u.geom.x;
    let sweep = clamp(u.geom.y, 0.0, 6.2831853);
    if sweep <= 0.001 {
        discard;
    }

    // Clockwise angle from start_ang in [0, 2*PI)
    let raw_ang = atan2(p.y, p.x);
    let rel = fract((raw_ang - start_ang) / 6.2831853) * 6.2831853;
    var d = dist_r;
    if sweep < 6.282 && rel > sweep {
        // Compute distance to the nearest arc endpoint cap for crisp rounded caps
        let a0 = vec2f(cos(start_ang), sin(start_ang)) * mid_r;
        let a1 = vec2f(cos(start_ang + sweep), sin(start_ang + sweep)) * mid_r;
        let cap_d = min(length(p - a0), length(p - a1)) - thickness * 0.5;
        d = select(10.0, cap_d, u.geom.w > 0.5);
    }
    let a = smoothstep(0.7, -0.7, d);
    if a <= 0.001 {
        discard;
    }
    let t = clamp(rel / max(sweep, 0.001), 0.0, 1.0);
    let col = mix(u.color_from, u.color_to, t);
    return vec4f(col.rgb, col.a * a * clip_alpha);
}
