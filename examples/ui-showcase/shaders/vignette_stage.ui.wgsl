// Cinematic edge vignette for seamless blending between 3D/2D viewport and floating HUD
fn ui_fragment(uv: vec2f, local_px: vec2f, size_px: vec2f) -> vec4f {
    let centered = (uv - vec2f(0.5)) * vec2f(1.0, 1.05);
    let r = length(centered);
    let vignette = smoothstep(0.42, 0.92, r) * 0.42;
    let bottom_fade = smoothstep(0.76, 1.0, uv.y) * 0.38;
    let top_fade = smoothstep(0.18, 0.0, uv.y) * 0.22;
    let a = clamp(vignette + bottom_fade + top_fade, 0.0, 0.72);
    return vec4f(0.05, 0.045, 0.04, a);
}
