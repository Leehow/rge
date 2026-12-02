// Validated Custom UI Shader Harness
// Authors or Coding Agents only implement:
//   fn ui_fragment(uv: vec2f, local_px: vec2f, size_px: vec2f) -> vec4f
struct UiShaderUniforms {
    rect: vec4f,           // [x, y, w, h] in physical pixels
    radius: vec4f,         // [tl, tr, br, bl] in physical pixels
    clip_rect: vec4f,
    clip_radius: vec4f,
    // [viewport_w, viewport_h, scale_factor, time_secs]
    viewport_time: vec4f,
    // [pointer_u, pointer_v, state_flags_f32, 0]
    pointer_state: vec4f,
    params: vec4f,
};

@group(0) @binding(0) var<uniform> ui: UiShaderUniforms;
@group(0) @binding(1) var ui_tex: texture_2d<f32>;
@group(0) @binding(2) var ui_sampler: sampler;

struct UiVsOut {
    @builtin(position) pos: vec4f,
    @location(0) px: vec2f,
};

fn ui_sd_rounded_box(p: vec2f, half_size: vec2f, r: vec4f) -> f32 {
    let rx = select(vec2f(r.x, r.w), vec2f(r.y, r.z), p.x > 0.0);
    let rad = select(rx.x, rx.y, p.y > 0.0);
    let cr = clamp(rad, 0.0, min(half_size.x, half_size.y));
    let q = abs(p) - half_size + vec2f(cr);
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2f(0.0))) - cr;
}

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> UiVsOut {
    let corners = array<vec2f, 6>(
        vec2f(0.0, 0.0), vec2f(1.0, 0.0), vec2f(1.0, 1.0),
        vec2f(0.0, 0.0), vec2f(1.0, 1.0), vec2f(0.0, 1.0),
    );
    let c = corners[vi];
    let px = ui.rect.xy + c * ui.rect.zw;
    let ndc = vec2f(
        px.x / ui.viewport_time.x * 2.0 - 1.0,
        1.0 - px.y / ui.viewport_time.y * 2.0,
    );
    return UiVsOut(vec4f(ndc, 0.0, 1.0), px);
}

@fragment
fn fs_main(in: UiVsOut) -> @location(0) vec4f {
    let half_size = ui.rect.zw * 0.5;
    let center = ui.rect.xy + half_size;
    let d = ui_sd_rounded_box(in.px - center, half_size, ui.radius);
    let outer_alpha = smoothstep(0.6, -0.6, d);
    if outer_alpha <= 0.001 {
        discard;
    }
    let clip_half = ui.clip_rect.zw * 0.5;
    let clip_center = ui.clip_rect.xy + clip_half;
    let cd = ui_sd_rounded_box(in.px - clip_center, clip_half, ui.clip_radius);
    let clip_alpha = smoothstep(0.6, -0.6, cd);
    if clip_alpha <= 0.001 {
        discard;
    }
    let local_px = in.px - ui.rect.xy;
    let uv = clamp(local_px / max(ui.rect.zw, vec2f(1.0)), vec2f(0.0), vec2f(1.0));
    let out_col = ui_fragment(uv, local_px, ui.rect.zw);
    return vec4f(out_col.rgb, out_col.a * outer_alpha * clip_alpha);
}
