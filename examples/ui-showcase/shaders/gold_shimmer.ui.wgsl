// Subtle burnished-gold border shimmer + pointer-reactive highlight for active/hovered UI cards
fn ui_fragment(uv: vec2f, local_px: vec2f, size_px: vec2f) -> vec4f {
    let half_size = size_px * 0.5;
    let p = local_px - half_size;
    let d = ui_sd_rounded_box(p, half_size, ui.radius);
    let hovered = step(0.5, ui.pointer_state.z);
    let t = ui.viewport_time.w;

    // Subtle rim glow near the inner border
    let rim = smoothstep(-5.0 * ui.viewport_time.z, 0.0, d) * smoothstep(1.0, -0.5, d);

    // Diagonal traveling gold sheen
    let sweep_pos = fract(t * 0.28) * 2.4 - 0.7;
    let diag = uv.x * 0.8 + uv.y * 0.35;
    let sheen = exp(-pow((diag - sweep_pos) * 7.5, 2.0));

    // Pointer proximity warm glow when hovered
    let dist_ptr = length((uv - ui.pointer_state.xy) * vec2f(size_px.x / max(size_px.y, 1.0), 1.0));
    let ptr_glow = exp(-dist_ptr * dist_ptr * 5.0) * hovered;

    let intensity = ui.params.x;
    let gold = vec3f(0.95, 0.80, 0.44);
    let alpha = clamp((rim * 0.48 + sheen * 0.16 + ptr_glow * 0.24) * max(intensity, 0.35), 0.0, 0.85);
    return vec4f(gold, alpha);
}
