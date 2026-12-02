@group(0) @binding(0) var<uniform> camera: CameraGpu;

struct VfxInstance {
    @location(0) center_kind: vec4f,
    @location(1) axis_u_phase: vec4f,
    @location(2) axis_v_seed: vec4f,
    @location(3) color_a: vec4f,
    @location(4) color_b: vec4f,
};

struct VfxOut {
    @builtin(position) clip: vec4f,
    @location(0) uv: vec2f,
    @location(1) world: vec3f,
    @location(2) kind_phase_seed_extra: vec4f,
    @location(3) color_a: vec4f,
    @location(4) color_b: vec4f,
};

@vertex fn vertex(@builtin(vertex_index) vi: u32, inst: VfxInstance) -> VfxOut {
    let corners = array<vec2f, 6>(
        vec2f(-1.0, -1.0),
        vec2f( 1.0, -1.0),
        vec2f( 1.0,  1.0),
        vec2f(-1.0, -1.0),
        vec2f( 1.0,  1.0),
        vec2f(-1.0,  1.0),
    );
    let c = corners[vi];
    let world = inst.center_kind.xyz + inst.axis_u_phase.xyz * c.x + inst.axis_v_seed.xyz * c.y;
    let uv = c * 0.5 + vec2f(0.5);
    return VfxOut(
        camera.view_proj * vec4f(world, 1.0),
        uv,
        world,
        vec4f(inst.center_kind.w, inst.axis_u_phase.w, inst.axis_v_seed.w, inst.color_b.a),
        inst.color_a,
        inst.color_b,
    );
}

fn hash21(p: vec2f) -> f32 {
    let q = fract(p * vec2f(123.34, 456.21));
    let d = dot(q, q + vec2f(45.32));
    return fract(d * (q.x + q.y));
}

fn vnoise(p: vec2f) -> f32 {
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
    var val = 0.0;
    var amp = 0.55;
    var q = p;
    for (var i = 0; i < 3; i++) {
        val += amp * vnoise(q);
        q = q * 2.07 + vec2f(17.1, 31.7);
        amp *= 0.5;
    }
    return val;
}

fn rot2(p: vec2f, a: f32) -> vec2f {
    let s = sin(a);
    let c = cos(a);
    return vec2f(c * p.x - s * p.y, s * p.x + c * p.y);
}

fn sd_equilateral_tri(q: vec2f, r: f32) -> f32 {
    return max(max(-q.y, q.x * 0.8660254 + q.y * 0.5), -q.x * 0.8660254 + q.y * 0.5) - 0.5 * r;
}

@fragment fn fragment(in: VfxOut) -> @location(0) vec4f {
    // Fog-of-war security: strictly clip VFX particles/ribbons/decals in unexplored cells.
    if visibility_at(in.world) <= 0.5 {
        discard;
    }

    let p = in.uv * 2.0 - vec2f(1.0);
    let r = length(p);
    let kind = u32(round(in.kind_phase_seed_extra.x));
    let phase = in.kind_phase_seed_extra.y;
    let seed = in.kind_phase_seed_extra.z;
    let extra = in.kind_phase_seed_extra.w;
    let opacity = in.color_a.a;

    var rgb = vec3f(0.0);
    var alpha = 0.0;

    if kind == 0u {
        // Turbulent Flame Plume / Plasma Core
        if r >= 1.0 {
            discard;
        }
        let n = fbm(p * 2.5 - vec2f(0.0, phase * 3.8) + vec2f(seed * 7.3, seed * 3.1));
        let flame_p = vec2f(p.x * (1.0 + max(p.y, 0.0) * 0.55), p.y * 0.95);
        let dist = length(flame_p) + (n - 0.5) * 0.34;
        let shape = pow(saturate(1.0 - dist), 1.9);
        let core = pow(saturate(1.0 - dist * 1.45), 2.4);
        rgb = mix(in.color_b.rgb, in.color_a.rgb, saturate(core * 1.3 + n * 0.25));
        alpha = shape * opacity;
    } else if kind == 1u {
        // Glowing Ember / Velocity-Stretched Spark
        let core_d = dot(p * vec2f(2.3, 1.05), p * vec2f(2.3, 1.05));
        let halo_d = dot(p, p);
        let core = exp(-core_d * 3.2);
        let halo = pow(saturate(1.0 - sqrt(halo_d)), 2.2) * 0.45;
        let intensity = core + halo;
        if intensity < 0.01 {
            discard;
        }
        rgb = mix(in.color_b.rgb, in.color_a.rgb, saturate(core * 1.4));
        alpha = intensity * opacity;
    } else if kind == 2u {
        // 3D Glowing Tracer / Comet Trail Ribbon
        let cross_d = abs(p.x);
        if cross_d >= 1.0 {
            discard;
        }
        let beam_core = exp(-cross_d * 4.8);
        let beam_aura = pow(saturate(1.0 - cross_d), 2.1) * 0.55;
        // extra > 0.5: sharp bullet tracer tapering gently at both ends; else comet trail
        let along = select(
            smoothstep(0.0, 0.85, in.uv.y) * smoothstep(1.0, 0.92, in.uv.y),
            smoothstep(0.0, 0.15, in.uv.y) * smoothstep(1.0, 0.82, in.uv.y),
            extra > 0.5,
        );
        let turb = 0.85 + 0.15 * sin(in.uv.y * 18.0 - phase * 14.0 + seed * 6.0);
        rgb = mix(in.color_b.rgb, in.color_a.rgb, saturate(beam_core * 1.3));
        alpha = (beam_core + beam_aura) * along * turb * opacity;
    } else if kind == 3u {
        // Rotating Arcane Magic Circle Ground Decal (runes + double rings + hexagram star)
        if r >= 0.99 {
            discard;
        }
        let ang = atan2(p.y, p.x);
        let outer_ring = smoothstep(0.048, 0.012, abs(r - 0.88));
        let inner_ring = smoothstep(0.036, 0.009, abs(r - 0.62));
        let rune_band = smoothstep(0.065, 0.015, abs(r - 0.75))
            * smoothstep(-0.1, 0.35, sin(ang * 12.0 + phase * 4.5 + seed));
        let star_p = rot2(p, -phase * 2.2);
        let d_tri_a = abs(sd_equilateral_tri(star_p, 0.62));
        let d_tri_b = abs(sd_equilateral_tri(-star_p, 0.62));
        let hexagram = smoothstep(0.036, 0.009, min(d_tri_a, d_tri_b));
        let center_glow = exp(-r * r * 7.0) * (0.6 + 0.4 * sin(phase * 10.0));
        let sigil = saturate(outer_ring + inner_ring * 0.9 + rune_band * 0.85 + hexagram * 0.95);
        let total = sigil + center_glow * 0.65;
        if total < 0.01 {
            discard;
        }
        rgb = mix(in.color_b.rgb, in.color_a.rgb, saturate(hexagram + center_glow));
        alpha = total * opacity * smoothstep(1.0, 0.93, r);
    } else if kind == 4u {
        // Impact Shockwave Ground Ring Decal
        if r >= 0.99 {
            discard;
        }
        let ang = atan2(p.y, p.x);
        let wave_noise = (vnoise(vec2f(ang * 3.0 + seed, r * 6.0 - phase * 4.0)) - 0.5) * 0.09;
        let ring_r = 0.82 + wave_noise;
        let crest = smoothstep(0.14, 0.0, abs(r - ring_r));
        let inner_ripple = smoothstep(0.28, 0.0, abs(r - ring_r * 0.74)) * 0.45;
        let scorch_glow = exp(-r * r * 3.8) * (1.0 - phase) * 0.65;
        let energy = crest + inner_ripple + scorch_glow;
        if energy < 0.01 {
            discard;
        }
        rgb = mix(in.color_b.rgb, in.color_a.rgb, saturate(crest * 1.2 + scorch_glow * 0.4));
        alpha = energy * opacity * smoothstep(1.0, 0.91, r);
    } else if kind == 5u {
        // Starburst Revolver Muzzle Flash
        if r >= 1.0 {
            discard;
        }
        let ang = atan2(p.y, p.x);
        let rays = pow(abs(cos(ang * 3.0 + seed * 1.7)), 3.0) * 0.65
            + pow(abs(cos(ang * 5.0 - seed * 2.9)), 5.0) * 0.45;
        let star_r = r / (0.36 + rays * 0.64);
        let star = pow(saturate(1.0 - star_r), 1.8);
        let hot_core = exp(-r * r * 14.0);
        let energy = star + hot_core * 1.5;
        if energy < 0.01 {
            discard;
        }
        rgb = mix(in.color_b.rgb, in.color_a.rgb, saturate(hot_core * 1.2 + star * 0.35));
        alpha = energy * opacity;
    } else {
        // Kind 6: Volumetric Billowing Smoke Puff (premultiplied alpha blended)
        if r >= 1.0 {
            discard;
        }
        let n = fbm(p * 2.3 + vec2f(seed * 11.3, seed * 5.7 - phase * 1.2));
        let edge = smoothstep(1.0, 0.18, r + (n - 0.5) * 0.45);
        let smoke_a = saturate(edge * (0.65 + 0.35 * n) * opacity);
        if smoke_a < 0.005 {
            discard;
        }
        let shaded = mix(in.color_b.rgb, in.color_a.rgb, saturate(p.y * 0.45 + 0.5 + (n - 0.5) * 0.3));
        return vec4f(shaded * smoke_a, smoke_a);
    }

    if alpha < 0.004 {
        discard;
    }
    // Additive pipeline blends One + One, so output HDR radiance scaled by alpha
    return vec4f(rgb * alpha, 0.0);
}
