// Physically based depth of field (ADR-025, docs/08 §8.3j). Thin-lens circle of confusion from
// focal length, f-number and focus distance; half-resolution gather; full-resolution blend.
//
//   coc_fs       half res: colour (box of 2x2) + signed CoC in output pixels (alpha). The CoC of
//                the nearest of the four depths is kept so foreground edges stay intact.
//   gather_fs    half res: golden-angle disk of `taps` samples within the centre's CoC; a tap
//                counts when its own CoC reaches the centre, background taps are capped at the
//                centre's CoC so a sharp foreground does not bleed into a blurred background.
//   blend_fs     full res: sharp colour blended toward the blurred one by the pixel's |CoC|.

struct DofGpu {
    inv_view_proj: mat4x4f,
    eye: vec4f,      // xyz = eye, w = focus distance m
    forward: vec4f,  // xyz = view forward, w = CoC scale: f^2 / (N (S1 - f)) * px_per_m_sensor
    size: vec4f,     // xy = output size, zw = half size
    params: vec4f,   // x = max CoC px, y = taps, z = depth texture width, w = height
    viewport: vec4f, // depth texture viewport x, y, w, h (render pixels)
};

@group(0) @binding(0) var<uniform> dof: DofGpu;
@group(0) @binding(1) var scene_color: texture_2d<f32>;
@group(0) @binding(2) var scene_depth: texture_depth_2d;
@group(0) @binding(3) var half_tex: texture_2d<f32>;
@group(0) @binding(4) var blur_tex: texture_2d<f32>;
@group(0) @binding(5) var lin_sampler: sampler;

@vertex fn fullscreen_vs(@builtin(vertex_index) vid: u32) -> @builtin(position) vec4f {
    let pts = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
    return vec4f(pts[vid], 0.0, 1.0);
}

// Signed circle of confusion (output pixels) at output uv: negative in front of the focus plane.
fn coc_at(uv: vec2f) -> f32 {
    let vp = dof.viewport;
    let p = vec2i(vp.xy + clamp(uv, vec2f(0.0), vec2f(0.9999)) * vp.zw);
    let z = textureLoad(scene_depth, p, 0);
    let s1 = dof.eye.w;
    var s2 = 1.0e7;
    if z < 1.0 {
        let ndc = vec2f(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
        let w = dof.inv_view_proj * vec4f(ndc, z, 1.0);
        s2 = max(dot(w.xyz / w.w - dof.eye.xyz, dof.forward.xyz), 1e-3);
    }
    let c = dof.forward.w * (s2 - s1) / s2;
    return clamp(c, -dof.params.x, dof.params.x);
}

@fragment fn coc_fs(@builtin(position) frag: vec4f) -> @location(0) vec4f {
    let px = vec2i(frag.xy) * 2;
    let full = vec2i(dof.size.xy);
    var c = vec3f(0.0);
    for (var k = 0; k < 4; k++) {
        let q = clamp(px + vec2i(k & 1, k >> 1u), vec2i(0), full - vec2i(1));
        c += textureLoad(scene_color, q, 0).rgb;
    }
    let uv = (vec2f(px) + vec2f(1.0)) / dof.size.xy;
    let o = 0.5 / dof.size.xy;
    let c0 = coc_at(uv + vec2f(-o.x, -o.y));
    let c1 = coc_at(uv + vec2f(o.x, -o.y));
    let c2 = coc_at(uv + vec2f(-o.x, o.y));
    let c3 = coc_at(uv + vec2f(o.x, o.y));
    let coc = min(min(c0, c1), min(c2, c3));
    return vec4f(c * 0.25, coc);
}

@fragment fn gather_fs(@builtin(position) frag: vec4f) -> @location(0) vec4f {
    let half = dof.size.zw;
    let centre = textureLoad(half_tex, vec2i(frag.xy), 0);
    let r = abs(centre.a) * 0.5;
    if r < 0.5 {
        return centre;
    }
    let taps = i32(dof.params.y);
    var acc = vec3f(0.0);
    var wsum = 0.0;
    let golden = 2.39996323;
    for (var i = 0; i < taps; i++) {
        let fi = f32(i) + 0.5;
        let rad = sqrt(fi / f32(taps)) * r;
        let a = fi * golden;
        let off = vec2f(cos(a), sin(a)) * rad;
        let s = textureSampleLevel(half_tex, lin_sampler, (frag.xy + off) / half, 0.0);
        // Background taps (behind the centre) may not exceed the centre's own CoC.
        var tap_r = abs(s.a) * 0.5;
        if s.a > centre.a {
            tap_r = min(tap_r, r);
        }
        let w = saturate(tap_r - rad + 1.0);
        acc += s.rgb * w;
        wsum += w;
    }
    let blurred = select(centre.rgb, acc / wsum, wsum > 1e-4);
    return vec4f(blurred, centre.a);
}

@fragment fn blend_fs(@builtin(position) frag: vec4f) -> @location(0) vec4f {
    let px = vec2i(frag.xy);
    let sharp = textureLoad(scene_color, px, 0);
    let uv = frag.xy / dof.size.xy;
    let coc = abs(coc_at(uv));
    let blur = textureSampleLevel(blur_tex, lin_sampler, uv, 0.0).rgb;
    let t = smoothstep(0.5, 2.5, coc);
    return vec4f(mix(sharp.rgb, blur, t), sharp.a);
}
