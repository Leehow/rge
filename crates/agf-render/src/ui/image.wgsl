// Image + Sub-rect Atlas + GPU 9-Slice + Alpha Mask + Color Filter + SDF Rounded Clip
struct ImageUniforms {
    // [x, y, w, h] in physical pixels
    rect: vec4f,
    // [tl, tr, br, bl] in physical pixels
    radius: vec4f,
    clip_rect: vec4f,
    clip_radius: vec4f,
    // Normalized sub-rect [u0, v0, uw, vh] inside base texture
    uv_rect: vec4f,
    // 9-slice [top, right, bottom, left] in source pixels
    slice_px: vec4f,
    // [src_w_px, src_h_px, slice_scale_phys, has_mask]
    slice_meta: vec4f,
    tint: vec4f,
    // [grayscale, brightness, contrast, unused]
    color_fx: vec4f,
    // [viewport_w, viewport_h, fit_mode (0=stretch,1=contain,2=cover), unused]
    extra: vec4f,
};

@group(0) @binding(0) var<uniform> u: ImageUniforms;
@group(0) @binding(1) var base_tex: texture_2d<f32>;
@group(0) @binding(2) var mask_tex: texture_2d<f32>;
@group(0) @binding(3) var img_sampler: sampler;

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

fn map_axis_9slice(pos_px: f32, dst_len: f32, src_len: f32, lo_src: f32, hi_src: f32, scale: f32, tile_mid: bool) -> f32 {
    let raw_lo = lo_src * scale;
    let raw_hi = hi_src * scale;
    let total_border = raw_lo + raw_hi;
    let shrink = select(1.0, dst_len / max(total_border, 0.001), total_border > dst_len);
    let lo_dst = raw_lo * shrink;
    let hi_dst = raw_hi * shrink;
    if pos_px < lo_dst {
        return (pos_px / max(lo_dst, 0.001)) * (lo_src / max(src_len, 1.0));
    }
    if pos_px > dst_len - hi_dst {
        let t = (pos_px - (dst_len - hi_dst)) / max(hi_dst, 0.001);
        return (src_len - hi_src + t * hi_src) / max(src_len, 1.0);
    }
    let mid_src = max(src_len - lo_src - hi_src, 0.001);
    let mid_dst = max(dst_len - lo_dst - hi_dst, 0.001);
    let period = max(mid_src * scale, 1.0);
    let t = select(
        (pos_px - lo_dst) / mid_dst,
        fract((pos_px - lo_dst) / period),
        tile_mid,
    );
    return (lo_src + t * mid_src) / max(src_len, 1.0);
}

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VsOut {
    let corners = array<vec2f, 6>(
        vec2f(0.0, 0.0), vec2f(1.0, 0.0), vec2f(1.0, 1.0),
        vec2f(0.0, 0.0), vec2f(1.0, 1.0), vec2f(0.0, 1.0),
    );
    let c = corners[vi];
    let px = vec2f(
        u.rect.x + c.x * u.rect.z,
        u.rect.y + c.y * u.rect.w,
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
    let d = sd_rounded_box(in.px - center, half_size, u.radius);
    let outer_alpha = smoothstep(0.6, -0.6, d);
    if outer_alpha <= 0.001 {
        discard;
    }

    let clip_half = u.clip_rect.zw * 0.5;
    let clip_center = u.clip_rect.xy + clip_half;
    let cd = sd_rounded_box(in.px - clip_center, clip_half, u.clip_radius);
    let clip_alpha = smoothstep(0.6, -0.6, cd);
    if clip_alpha <= 0.001 {
        discard;
    }

    let local_px = in.px - u.rect.xy;
    var local_uv = local_px / max(u.rect.zw, vec2f(1.0));
    let has_9slice = (u.slice_px.x + u.slice_px.y + u.slice_px.z + u.slice_px.w) > 0.01;
    let tile_mid = u.extra.w > 0.5;
    if has_9slice {
        local_uv = vec2f(
            map_axis_9slice(local_px.x, u.rect.z, u.slice_meta.x, u.slice_px.w, u.slice_px.y, u.slice_meta.z, tile_mid),
            map_axis_9slice(local_px.y, u.rect.w, u.slice_meta.y, u.slice_px.x, u.slice_px.z, u.slice_meta.z, tile_mid),
        );
    } else if u.extra.z > 2.5 {
        // Tile: repeat 1:1 physical Retina texels seamlessly across arbitrary panel dimensions
        local_uv = fract(local_px / max(u.slice_meta.xy, vec2f(1.0)));
    } else if u.extra.z > 0.5 {
        let src_aspect = u.slice_meta.x / max(u.slice_meta.y, 1.0);
        let dst_aspect = u.rect.z / max(u.rect.w, 1.0);
        if u.extra.z < 1.5 {
            // Contain
            if dst_aspect > src_aspect {
                let s = dst_aspect / src_aspect;
                local_uv.x = (local_uv.x - 0.5) * s + 0.5;
            } else {
                let s = src_aspect / dst_aspect;
                local_uv.y = (local_uv.y - 0.5) * s + 0.5;
            }
            if any(local_uv < vec2f(0.0)) || any(local_uv > vec2f(1.0)) {
                discard;
            }
        } else {
            // Cover
            if dst_aspect > src_aspect {
                let s = src_aspect / dst_aspect;
                local_uv.y = (local_uv.y - 0.5) * s + 0.5;
            } else {
                let s = dst_aspect / src_aspect;
                local_uv.x = (local_uv.x - 0.5) * s + 0.5;
            }
        }
    }

    let tex_uv = u.uv_rect.xy + clamp(local_uv, vec2f(0.0), vec2f(1.0)) * u.uv_rect.zw;
    var sample = textureSample(base_tex, img_sampler, tex_uv);

    // Optional color filters (grayscale / contrast / brightness)
    let lum = dot(sample.rgb, vec3f(0.2126, 0.7152, 0.0722));
    var rgb = mix(sample.rgb, vec3f(lum), clamp(u.color_fx.x, 0.0, 1.0));
    rgb = (rgb - vec3f(0.5)) * u.color_fx.z + vec3f(0.5);
    rgb = clamp(rgb * u.color_fx.y, vec3f(0.0), vec3f(1.0));
    rgb *= u.tint.rgb;
    var a = sample.a * u.tint.a * outer_alpha * clip_alpha;

    if u.slice_meta.w > 0.5 {
        let m = textureSample(mask_tex, img_sampler, clamp(local_uv, vec2f(0.0), vec2f(1.0)));
        let mask_val = select(m.a, dot(m.rgb, vec3f(0.299, 0.587, 0.114)), m.a > 0.99);
        a *= mask_val;
    }

    if a <= 0.001 {
        discard;
    }
    // Premultiply RGB for Multiply blend so hardware Dst * src + Dst * (1 - a) == mix(dst, rgb * dst, a)
    if u.color_fx.w > 0.5 {
        rgb *= a;
    }
    return vec4f(rgb, a);
}
