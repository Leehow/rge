// Fast 2-pass separable Gaussian blur for half-resolution frosted glass (BackdropBlur)
struct BlurUniforms {
    // [dir_x, dir_y, texel_w, texel_h]
    dir_texel: vec4f,
    // [radius_px, 0, 0, 0]
    params: vec4f,
};

@group(0) @binding(0) var<uniform> u: BlurUniforms;
@group(0) @binding(1) var src_tex: texture_2d<f32>;
@group(0) @binding(2) var src_sampler: sampler;

struct VsOut {
    @builtin(position) pos: vec4f,
    @location(0) uv: vec2f,
};

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VsOut {
    let p = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
    let pos = p[vi];
    let uv = vec2f(pos.x * 0.5 + 0.5, 0.5 - pos.y * 0.5);
    return VsOut(vec4f(pos, 0.0, 1.0), uv);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4f {
    // 9-tap separable Gaussian kernel (5 bilinear-weighted offsets equivalent)
    let weights = array<f32, 5>(0.227027, 0.1945946, 0.1216216, 0.054054, 0.016216);
    let step_uv = u.dir_texel.xy * u.dir_texel.zw * max(u.params.x * 0.25, 0.5);
    var acc = textureSample(src_tex, src_sampler, in.uv) * weights[0];
    for (var i = 1; i < 5; i++) {
        let off = step_uv * f32(i);
        acc += textureSample(src_tex, src_sampler, clamp(in.uv + off, vec2f(0.001), vec2f(0.999))) * weights[i];
        acc += textureSample(src_tex, src_sampler, clamp(in.uv - off, vec2f(0.001), vec2f(0.999))) * weights[i];
    }
    return vec4f(acc.rgb, 1.0);
}
