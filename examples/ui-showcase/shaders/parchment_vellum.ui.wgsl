// Subtle procedural aged-vellum patina, warm edge darkening, and micro-fiber grain.
// Complements 9-sliced AI parchment frames so stretched centers stay richly organic.

fn hash21(p: vec2f) -> f32 {
    let q = fract(p * vec2f(123.34, 456.21));
    let r = q + dot(q, q + 45.32);
    return fract(r.x * r.y);
}

fn value_noise(p: vec2f) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = hash21(i);
    let b = hash21(i + vec2f(1.0, 0.0));
    let c = hash21(i + vec2f(0.0, 1.0));
    let d = hash21(i + vec2f(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

fn fbm(p: vec2f) -> f32 {
    var v = 0.0;
    var amp = 0.5;
    var freq = 1.0;
    for (var k = 0; k < 3; k++) {
        v += amp * value_noise(p * freq);
        freq *= 2.07;
        amp *= 0.5;
    }
    return v;
}

fn ui_fragment(uv: vec2f, local_px: vec2f, size_px: vec2f) -> vec4f {
    // Organic paper mottling in physical pixel space so scaling stays razor-sharp
    let fine = value_noise(local_px * 0.22);
    let macro_stain = fbm(local_px * 0.012 + vec2f(3.7, 9.1));

    // Gentle sepia edge aging vignette
    let centered = (uv - vec2f(0.5)) * 2.0;
    let edge_dist = max(abs(centered.x), abs(centered.y));
    let edge_burn = smoothstep(0.62, 1.0, edge_dist);

    // Faint medieval manuscript horizontal ledger rulings when params.x > 0.5
    var rule_ink = 0.0;
    if ui.params.x > 0.5 {
        let line_step = 22.0 * ui.viewport_time.z;
        let line_phase = fract(local_px.y / max(line_step, 1.0));
        let in_margin = step(0.08, uv.x) * step(uv.x, 0.92) * step(0.14, uv.y) * step(uv.y, 0.92);
        rule_ink = smoothstep(0.045, 0.0, abs(line_phase - 0.5)) * in_margin * 0.075;
    }

    // Warm sepia patina tint (subtle darken on edges + micro paper grain)
    let strength = select(0.28, ui.params.y, ui.params.y > 0.01);
    let stain_alpha = clamp((edge_burn * 0.42 + (1.0 - macro_stain) * 0.22 + (1.0 - fine) * 0.08) * strength, 0.0, 0.36);
    let sepia = vec3f(0.36, 0.22, 0.10);
    let ink = vec3f(0.25, 0.15, 0.07);
    let col = mix(sepia, ink, clamp(rule_ink * 6.0, 0.0, 1.0));
    let a = clamp(stain_alpha + rule_ink, 0.0, 0.42);
    return vec4f(col, a);
}
