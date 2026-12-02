// High-DPI Crisp Glyph Atlas Instanced Pipeline
struct GlyphGlobals {
    viewport: vec4f, // [w, h, 0, 0]
    clip_rect: vec4f,
    clip_radius: vec4f,
};

@group(0) @binding(0) var<uniform> g: GlyphGlobals;
@group(0) @binding(1) var atlas_tex: texture_2d<f32>;
@group(0) @binding(2) var atlas_sampler: sampler;

struct GlyphInstance {
    @location(0) rect: vec4f,      // [x, y, w, h] in physical pixels
    @location(1) uv_rect: vec4f,   // [u0, v0, uw, vh]
    @location(2) color: vec4f,     // sRGB RGBA
    @location(3) is_color: f32,
};

struct VsOut {
    @builtin(position) pos: vec4f,
    @location(0) uv: vec2f,
    @location(1) color: vec4f,
    @location(2) is_color: f32,
    @location(3) px: vec2f,
};

fn sd_rounded_box(p: vec2f, half_size: vec2f, r: vec4f) -> f32 {
    let rx = select(vec2f(r.x, r.w), vec2f(r.y, r.z), p.x > 0.0);
    let rad = select(rx.x, rx.y, p.y > 0.0);
    let cr = clamp(rad, 0.0, min(half_size.x, half_size.y));
    let q = abs(p) - half_size + vec2f(cr);
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2f(0.0))) - cr;
}

@vertex
fn vs_main(@builtin(vertex_index) vi: u32, inst: GlyphInstance) -> VsOut {
    let corners = array<vec2f, 6>(
        vec2f(0.0, 0.0), vec2f(1.0, 0.0), vec2f(1.0, 1.0),
        vec2f(0.0, 0.0), vec2f(1.0, 1.0), vec2f(0.0, 1.0),
    );
    let c = corners[vi];
    let px = inst.rect.xy + c * inst.rect.zw;
    let ndc = vec2f(
        px.x / g.viewport.x * 2.0 - 1.0,
        1.0 - px.y / g.viewport.y * 2.0,
    );
    let uv = inst.uv_rect.xy + c * inst.uv_rect.zw;
    return VsOut(vec4f(ndc, 0.0, 1.0), uv, inst.color, inst.is_color, px);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4f {
    let clip_half = g.clip_rect.zw * 0.5;
    let clip_center = g.clip_rect.xy + clip_half;
    let cd = sd_rounded_box(in.px - clip_center, clip_half, g.clip_radius);
    let clip_alpha = smoothstep(0.6, -0.6, cd);
    if clip_alpha <= 0.001 {
        discard;
    }

    let tex = textureSample(atlas_tex, atlas_sampler, in.uv);
    if in.is_color > 0.5 {
        return vec4f(tex.rgb, tex.a * in.color.a * clip_alpha);
    }
    let a = tex.a * in.color.a * clip_alpha;
    if a <= 0.001 {
        discard;
    }
    return vec4f(in.color.rgb, a);
}
