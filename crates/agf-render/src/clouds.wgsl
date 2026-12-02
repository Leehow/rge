// Volumetric cloud layer (ADR-025, docs/08 §8.3j). Prepended: abi.wgsl, realism_types.wgsl and
// lighting.wgsl with LIGHT_GROUP = 1 (sun, sky SH, hemisphere fallback, aerial perspective).
//
// Passes (all full-screen triangles):
//   march_fs      reduced resolution: ray march through a spherical shell, writes in-scattered
//                 radiance + transmittance and the representative cloud / scene distances.
//   resolve_fs    reduced resolution: reproject the history with the cloud distance, clip it to
//                 the current neighbourhood, blend (temporal accumulation).
//   composite_fs  render resolution: depth-aware upsample, blended onto the HDR scene as
//                 `scene * T + L` (fixed-function blend One / SrcAlpha).
//   shadow_fs     2D cloud shadow map: transmittance toward the sun through the layer.

struct CloudGpu {
    inv_view_proj: mat4x4f,
    prev_view_proj: mat4x4f,
    eye_time: vec4f,     // xyz = eye, w = seconds
    layer: vec4f,        // x = bottom m, y = top m, z = planet radius m, w = max march distance m
    scales: vec4f,       // x = 1/shape tile m, y = 1/detail tile m, z = 1/weather tile m, w = detail strength
    cover: vec4f,        // x = coverage, y = extinction per m, z = cloud type, w = type variation
    wind: vec4f,         // xy = wind offset m (x, z) at this time, z = frame index, w = temporal blend
    phase: vec4f,        // x = forward g, y = back g, z = back-lobe weight, w = powder strength
    ms: vec4f,           // x = a (energy), y = b (optical depth), z = c (phase), w = ambient strength
    steps: vec4f,        // x = march steps, y = light steps, z = coverage softness, w = scattering albedo
    size: vec4f,         // xy = march target size, zw = render size
    jitter: vec4f,       // xy = sub-pixel jitter (march px), zw = blue-noise tile offset
    sun: vec4f,          // xyz = toward the sun, w = history valid (1/0)
    shadow: vec4f,       // xy = shadow map origin (world xz of uv 0), z = extent m, w = strength
    ground: vec4f,       // rgb = radiance reflected up from below the layer, w = dome relief (0..1)
    viewport: vec4f,     // world viewport in the render target: x, y, w, h (pixels)
    // Up to four sphere occluders (xyz centre, w radius; w = 0 unused) that shadow the clouds
    // from the sun: actors flying above the deck cast soft shadows onto it.
    occluders: array<vec4f, 4>,
    misc: vec4f,         // x = occluder shadow strength, y = domain warp, z = debug view, w = MS octaves
    extra: vec4f,        // x = near-camera density fade distance (m, 0 = off)
};

@group(0) @binding(0) var<uniform> cloud: CloudGpu;
@group(0) @binding(1) var base_tex: texture_3d<f32>;
@group(0) @binding(2) var detail_tex: texture_3d<f32>;
@group(0) @binding(3) var weather_tex: texture_2d<f32>;
@group(0) @binding(4) var blue_tex: texture_2d<f32>;
@group(0) @binding(5) var repeat_sampler: sampler;
@group(0) @binding(6) var scene_depth: texture_depth_2d;
@group(0) @binding(7) var cur_color: texture_2d<f32>;
@group(0) @binding(8) var cur_dist: texture_2d<f32>;
@group(0) @binding(9) var hist_color: texture_2d<f32>;
@group(0) @binding(10) var hist_dist: texture_2d<f32>;
@group(0) @binding(11) var clamp_sampler: sampler;

const PI: f32 = 3.14159265;
const NO_CLOUD: f32 = 1.0e7;

@vertex fn fullscreen_vs(@builtin(vertex_index) vid: u32) -> @builtin(position) vec4f {
    let pts = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
    return vec4f(pts[vid], 0.0, 1.0);
}

fn ray_dir_at(uv: vec2f) -> vec3f {
    let ndc = vec2f(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let a = cloud.inv_view_proj * vec4f(ndc, 0.0, 1.0);
    let b = cloud.inv_view_proj * vec4f(ndc, 0.5, 1.0);
    return normalize(b.xyz / b.w - a.xyz / a.w);
}

// Distance from the eye to the surface stored at full-resolution texel `p` (1e7 = sky).
fn scene_distance(p: vec2i) -> f32 {
    let vp = cloud.viewport;
    let q = clamp(p, vec2i(vp.xy), vec2i(vp.xy + vp.zw) - vec2i(1));
    let z = textureLoad(scene_depth, q, 0);
    if z >= 1.0 {
        return NO_CLOUD;
    }
    let uv = (vec2f(q) - vp.xy + 0.5) / vp.zw;
    let ndc = vec2f(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let w = cloud.inv_view_proj * vec4f(ndc, z, 1.0);
    return length(w.xyz / w.w - cloud.eye_time.xyz);
}

fn planet_center() -> vec3f {
    return vec3f(0.0, -cloud.layer.z, 0.0);
}

// Roots of |o + t d - c| = r (d normalised); x > y means no hit.
fn sphere_hits(o: vec3f, d: vec3f, r: f32) -> vec2f {
    let oc = o - planet_center();
    let b = dot(oc, d);
    let c = dot(oc, oc) - r * r;
    let disc = b * b - c;
    if disc < 0.0 {
        return vec2f(1.0, -1.0);
    }
    let s = sqrt(disc);
    return vec2f(-b - s, -b + s);
}

fn height_of(p: vec3f) -> f32 {
    return length(p - planet_center()) - cloud.layer.z;
}

fn remap(v: f32, lo: f32, hi: f32, nlo: f32, nhi: f32) -> f32 {
    return nlo + (v - lo) / max(hi - lo, 1e-5) * (nhi - nlo);
}

// Vertical density profile by cloud type: 0 = stratus (thin, low), 0.5 = stratocumulus,
// 1 = cumulus (tall, rounded top).
fn height_gradient(h: f32, kind: f32) -> f32 {
    let stratus = smoothstep(0.0, 0.08, h) * (1.0 - smoothstep(0.18, 0.32, h));
    let strato = smoothstep(0.0, 0.14, h) * (1.0 - smoothstep(0.38, 0.62, h));
    let cumulus = smoothstep(0.0, 0.10, h) * (1.0 - smoothstep(0.62, 0.98, h));
    let a = mix(stratus, strato, saturate(kind * 2.0));
    return mix(a, cumulus, saturate(kind * 2.0 - 1.0));
}

// Extinction (per metre) at `p` whose normalised layer height is `h`. `detail` adds the erosion
// volume (skipped for far light-march taps and the shadow map).
fn cloud_density(p: vec3f, h: f32, detail: bool) -> f32 {
    if h <= 0.0 || h >= 1.0 {
        return 0.0;
    }
    let wpos = p + vec3f(cloud.wind.x, 0.0, cloud.wind.y);
    let weather = textureSampleLevel(weather_tex, repeat_sampler, wpos.xz * cloud.scales.z, 0.0);
    let cov = cloud.cover.x;
    let soft = cloud.steps.z;
    let cov_local = smoothstep(1.0 - cov - soft, 1.0 - cov + soft, weather.r) * step(0.001, cov);
    let kind = saturate(cloud.cover.z + (weather.g - 0.5) * cloud.cover.w);
    // Domes: the local cloud top rises with how far the weather value clears the coverage
    // threshold, so cells are tall in their cores and low at their rims (valleys between).
    let core = saturate((weather.r - (1.0 - cov)) / max(cov, 0.05));
    let top = mix(1.0 - cloud.ground.w, 1.0, core);
    let hg = height_gradient(h / max(top, 0.05), kind);
    if cov_local * hg <= 0.0 {
        return 0.0;
    }
    // Domain warp from the low-frequency detail channels hides the base tile's repetition.
    var bpos = wpos * cloud.scales.x;
    if detail && cloud.misc.y > 0.0 {
        let wv = textureSampleLevel(detail_tex, repeat_sampler, wpos * cloud.scales.x * 0.37, 0.0).rgb - vec3f(0.5);
        bpos += wv * cloud.misc.y;
    }
    let base = textureSampleLevel(base_tex, repeat_sampler, bpos, 0.0);
    let low = base.g * 0.625 + base.b * 0.25 + base.a * 0.125;
    var d = saturate(remap(base.r, low - 1.0, 1.0, 0.0, 1.0)) * hg;
    d = saturate(remap(d, 1.0 - cov_local, 1.0, 0.0, 1.0)) * cov_local;
    if d <= 0.0 {
        return 0.0;
    }
    if detail {
        let det = textureSampleLevel(detail_tex, repeat_sampler, wpos * cloud.scales.y, 0.0);
        let hf = det.r * 0.625 + det.g * 0.25 + det.b * 0.125;
        let m = mix(hf, 1.0 - hf, saturate(h * 4.0));
        d = saturate(remap(d, m * cloud.scales.w, 1.0, 0.0, 1.0));
    }
    return d * cloud.cover.y;
}

fn hg_phase(cos_t: f32, g: f32) -> f32 {
    let g2 = g * g;
    let denom = max(1.0 + g2 - 2.0 * g * cos_t, 1e-4);
    return (1.0 - g2) / (4.0 * PI * denom * sqrt(denom));
}

fn dual_phase(cos_t: f32, scale: f32) -> f32 {
    return mix(
        hg_phase(cos_t, cloud.phase.x * scale),
        hg_phase(cos_t, cloud.phase.y * scale),
        cloud.phase.z,
    );
}

// Fixed cone kernel (unit offsets perpendicular-ish to the sun) for the light march.
const CONE = array<vec3f, 6>(
    vec3f(0.38, -0.60, -0.70), vec3f(0.75, -1.37, 0.30), vec3f(-0.12, -0.33, 0.94),
    vec3f(-0.98, -0.14, 0.15), vec3f(0.62, 0.32, -0.71), vec3f(-0.27, 0.86, 0.43),
);

// Optical depth toward the sun from `p`: a cone-sampled light march with growing (quadratic)
// steps; the cone widens with distance so far taps average over a larger footprint.
fn sun_optical_depth(p: vec3f, sun: vec3f, thickness: f32) -> f32 {
    let n = i32(cloud.steps.y);
    let reach = thickness * 1.6;
    var tau = 0.0;
    var prev = 0.0;
    for (var i = 0; i < n; i++) {
        let f = (f32(i) + 1.0) / f32(n);
        let t = reach * f * f;
        let mid = 0.5 * (t + prev);
        let q = p + sun * mid + CONE[i % 6] * (mid * 0.18);
        let h = (height_of(q) - cloud.layer.x) / thickness;
        tau += cloud_density(q, h, i < 2) * (t - prev);
        prev = t;
    }
    return tau;
}

// Soft sun occlusion by the sphere occluders (as extra optical depth).
fn occluder_depth(p: vec3f, sun: vec3f) -> f32 {
    var tau = 0.0;
    for (var i = 0; i < 4; i++) {
        let o = cloud.occluders[i];
        if o.w <= 0.0 {
            continue;
        }
        let c = o.xyz - p;
        let t = dot(c, sun);
        if t <= 0.0 {
            continue;
        }
        let d = length(c - sun * t);
        tau += (1.0 - smoothstep(o.w * 0.35, o.w, d)) * cloud.misc.x;
    }
    return tau;
}

fn ambient_radiance(h: f32) -> vec3f {
    var top: vec3f;
    if sky_ibl_enabled() {
        top = sky_irradiance(vec3f(0.0, 1.0, 0.0));
    } else {
        top = select(vec3f(0.35, 0.45, 0.6), dynamic_lights.sky_spec.rgb, dynamic_lights.counts.y != 0u);
    }
    return mix(cloud.ground.rgb, top, h);
}

struct MarchOut {
    @location(0) color: vec4f,   // rgb = in-scattered radiance, a = transmittance
    @location(1) dist: vec4f,    // x = representative cloud distance (1e7: none), y = scene distance
};

@fragment fn march_fs(@builtin(position) frag: vec4f) -> MarchOut {
    let low = cloud.size.xy;
    let full = cloud.size.zw;
    let pix = vec2i(frag.xy);
    // Scene depth of this march texel: alternate the nearest / farthest of its footprint in a
    // checkerboard so both sides of a silhouette are represented for the upsample.
    let ratio = full / low;
    let base_px = vec2i(cloud.viewport.xy + floor(frag.xy * ratio - vec2f(0.5) * (ratio - vec2f(1.0))));
    let d00 = scene_distance(base_px);
    let d10 = scene_distance(base_px + vec2i(1, 0));
    let d01 = scene_distance(base_px + vec2i(0, 1));
    let d11 = scene_distance(base_px + vec2i(1, 1));
    let near_d = min(min(d00, d10), min(d01, d11));
    let far_d = max(max(d00, d10), max(d01, d11));
    let scene_d = select(far_d, near_d, ((pix.x + pix.y) & 1) == 0);

    let uv = (frag.xy + cloud.jitter.xy) / low;
    let dir = ray_dir_at(uv);
    let eye = cloud.eye_time.xyz;
    let r0 = cloud.layer.z + cloud.layer.x;
    let r1 = cloud.layer.z + cloud.layer.y;
    let thickness = cloud.layer.y - cloud.layer.x;
    let hc = height_of(eye);
    let inner = sphere_hits(eye, dir, r0);
    let outer = sphere_hits(eye, dir, r1);
    var t0 = 0.0;
    var t1 = 0.0;
    if hc < cloud.layer.x {
        t0 = inner.y;
        t1 = outer.y;
    } else if hc <= cloud.layer.y {
        t0 = 0.0;
        t1 = select(outer.y, inner.x, inner.x <= inner.y && inner.x > 0.0);
    } else {
        if outer.x <= outer.y && outer.x > 0.0 {
            t0 = outer.x;
            t1 = select(outer.y, inner.x, inner.x <= inner.y && inner.x > 0.0);
        }
    }
    t1 = min(t1, min(scene_d, cloud.layer.w));
    var out: MarchOut;
    let mid_guess = select(NO_CLOUD, 0.5 * (t0 + t1), t1 > t0);
    out.color = vec4f(0.0, 0.0, 0.0, 1.0);
    out.dist = vec4f(mid_guess, scene_d, 0.0, 0.0);
    if t1 <= t0 {
        return out;
    }

    let len = t1 - t0;
    let max_steps = cloud.steps.x;
    // Continuous step size: an integer step count that changes with path length would put a
    // seam wherever it switches (path length varies smoothly with screen row, so the seams were
    // horizontal stripes). The last step is clipped at t1 instead.
    let n_f = clamp(mix(max_steps * 0.5, max_steps, saturate(len / (thickness * 6.0))), 8.0, 256.0);
    let dt_full = len / n_f;
    let n = i32(ceil(n_f)) + 1;
    let bn_px = (pix + vec2i(cloud.jitter.zw)) % vec2i(textureDimensions(blue_tex));
    let jitter = fract(textureLoad(blue_tex, bn_px, 0).r + cloud.wind.z * 0.61803399);
    let sun = cloud.sun.xyz;
    let cos_t = dot(dir, sun);
    let sun_e = sun_radiance() * lighting.sun.w;
    let a = cloud.ms.x;
    let b = cloud.ms.y;
    let c = cloud.ms.z;
    let albedo = cloud.steps.w;
    var trans = 1.0;
    var radiance = vec3f(0.0);
    var dist_acc = 0.0;
    var w_acc = 0.0;
    for (var i = 0; i < n; i++) {
        let ts = t0 + (f32(i) + jitter - 0.5) * dt_full;
        if ts >= t1 {
            break;
        }
        // Step i covers [ts, ts + dt] clipped to the segment; sampled at its centre.
        let a0 = max(ts, t0);
        let dt = min(ts + dt_full, t1) - a0;
        if dt <= 0.0 {
            continue;
        }
        let t = a0 + 0.5 * dt;
        let p = eye + dir * t;
        let h = (height_of(p) - cloud.layer.x) / thickness;
        // Density fades in over the first `extra.x` metres so a camera inside the layer sits in
        // thinning fog instead of against a hard wall (chase cameras flying through the deck).
        let near_fade = select(1.0, smoothstep(0.0, cloud.extra.x, t), cloud.extra.x > 0.0);
        let ext = cloud_density(p, h, true) * near_fade;
        if ext > 1e-6 {
            let tau_l = sun_optical_depth(p, sun, thickness) + occluder_depth(p, sun);
            var sun_s = 0.0;
            var ea = 1.0;
            var eb = 1.0;
            var ec = 1.0;
            let octaves = i32(cloud.misc.w);
            for (var o = 0; o < octaves; o++) {
                // Higher octaves also drift toward an isotropic phase (diffuse multiple scattering).
                let ph = mix(dual_phase(cos_t, ec), 1.0 / (4.0 * PI), 1.0 - ec);
                sun_s += ea * exp(-tau_l * eb) * ph;
                ea *= a;
                eb *= b;
                ec *= c;
            }
            // Beer-powder: in-scatter builds up with depth into the cloud (dark sun-facing
            // edges seen from the shadow side), blended in by `powder`.
            let powder = 1.0 - exp(-ext * 2.0 * dt);
            let pw = mix(1.0, powder, cloud.phase.w * saturate(0.5 - 0.5 * cos_t) * 2.0);
            let sigma_s = ext * albedo;
            var s = (sun_e * sun_s * pw + ambient_radiance(h) * cloud.ms.w) * sigma_s;
            // Debug views (data): 1 = sun transmittance alone, 2 = ambient alone.
            if cloud.misc.z > 0.5 && cloud.misc.z < 1.5 {
                s = vec3f(exp(-tau_l)) * sigma_s;
            } else if cloud.misc.z > 1.5 {
                s = ambient_radiance(h) * cloud.ms.w * sigma_s;
            }
            let step_t = exp(-ext * dt);
            // Energy-conserving integration over the step (Hillaire 2015).
            radiance += trans * (s - s * step_t) / ext;
            let dt_w = trans * (1.0 - step_t);
            dist_acc += t * dt_w;
            w_acc += dt_w;
            trans *= step_t;
            if trans < 0.005 {
                break;
            }
        }
    }
    let opacity = 1.0 - trans;
    var mean_d = mid_guess;
    if w_acc > 1e-4 {
        mean_d = dist_acc / w_acc;
    }
    if opacity > 1e-4 {
        // Aerial perspective between the eye and the cloud (the scene behind already has its
        // own): treat the cloud as a surface of colour L / opacity at its mean distance.
        let surface = radiance / opacity;
        let fogged = apply_atmosphere(surface, eye + dir * mean_d);
        radiance = fogged * opacity;
    }
    out.color = vec4f(radiance, trans);
    out.dist = vec4f(mean_d, scene_d, 0.0, 0.0);
    return out;
}

fn to_ycocg(c: vec3f) -> vec3f {
    return vec3f(
        0.25 * c.r + 0.5 * c.g + 0.25 * c.b,
        0.5 * c.r - 0.5 * c.b,
        -0.25 * c.r + 0.5 * c.g - 0.25 * c.b,
    );
}

fn from_ycocg(c: vec3f) -> vec3f {
    return vec3f(c.x + c.y - c.z, c.x + c.z, c.x - c.y - c.z);
}

struct ResolveOut {
    @location(0) color: vec4f,
    @location(1) dist: vec4f,
};

// Temporal accumulation at march resolution: history reprojected through the cloud distance,
// clipped to the variance box of the current 3x3 neighbourhood (YCoCg + transmittance).
@fragment fn resolve_fs(@builtin(position) frag: vec4f) -> ResolveOut {
    let low = cloud.size.xy;
    let pix = vec2i(frag.xy);
    let size = vec2i(low);
    let cur = textureLoad(cur_color, pix, 0);
    let cd = textureLoad(cur_dist, pix, 0);
    var out: ResolveOut;
    out.dist = cd;
    out.color = cur;
    if cloud.sun.w < 0.5 {
        return out;
    }
    var m1 = vec4f(0.0);
    var m2 = vec4f(0.0);
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let s = textureLoad(cur_color, clamp(pix + vec2i(x, y), vec2i(0), size - vec2i(1)), 0);
            let v = vec4f(to_ycocg(s.rgb), s.a);
            m1 += v;
            m2 += v * v;
        }
    }
    m1 /= 9.0;
    let sigma = sqrt(max(m2 / 9.0 - m1 * m1, vec4f(0.0)));
    let dir = ray_dir_at(frag.xy / low);
    let d = min(cd.x, cloud.layer.w);
    let world = cloud.eye_time.xyz + dir * d;
    let clip = cloud.prev_view_proj * vec4f(world, 1.0);
    if clip.w <= 0.0 {
        return out;
    }
    let ndc = clip.xy / clip.w;
    let puv = vec2f(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    if any(puv < vec2f(0.0)) || any(puv > vec2f(1.0)) {
        return out;
    }
    let hist = textureSampleLevel(hist_color, clamp_sampler, puv, 0.0);
    let gamma = 1.5;
    let lo = m1 - sigma * gamma;
    let hi = m1 + sigma * gamma;
    let hv = vec4f(to_ycocg(hist.rgb), hist.a);
    // Clip toward the box centre (Playdead) rather than clamping per channel.
    let centre = 0.5 * (lo + hi);
    let ext = max(0.5 * (hi - lo), vec4f(1e-5));
    let off = hv - centre;
    let unit = abs(off / ext);
    let m = max(max(unit.x, unit.y), max(unit.z, unit.w));
    let clipped = select(hv, centre + off / m, m > 1.0);
    let hc = vec4f(from_ycocg(clipped.xyz), clipped.w);
    out.color = mix(hc, cur, cloud.wind.w);
    return out;
}

// Depth-aware upsample of the accumulated clouds to render resolution.
@fragment fn composite_fs(@builtin(position) frag: vec4f) -> @location(0) vec4f {
    let low = cloud.size.xy;
    let full = cloud.size.zw;
    let pix = vec2i(frag.xy);
    let d = scene_distance(pix);
    let lp = (frag.xy - cloud.viewport.xy) * low / full - vec2f(0.5);
    let base = vec2i(floor(lp));
    let f = lp - floor(lp);
    let size = vec2i(low);
    var acc = vec4f(0.0);
    var wsum = 0.0;
    let ld = log2(max(d, 0.1));
    for (var k = 0; k < 4; k++) {
        let o = vec2i(k & 1, k >> 1u);
        let q = clamp(base + o, vec2i(0), size - vec2i(1));
        let bw = select(1.0 - f.x, f.x, o.x == 1) * select(1.0 - f.y, f.y, o.y == 1);
        let sd = textureLoad(hist_dist, q, 0).y;
        let dw = exp2(-abs(log2(max(sd, 0.1)) - ld) * 6.0);
        let w = bw * dw + 1e-5 * bw;
        acc += textureLoad(hist_color, q, 0) * w;
        wsum += w;
    }
    var c = acc / max(wsum, 1e-6);
    // No neighbour marched to this pixel's surface (silhouettes thinner than a march texel):
    // take the single best depth match instead of a blend of mismatched ones.
    if wsum < 0.2 {
        var best = 1e9;
        for (var k = 0; k < 4; k++) {
            let q = clamp(base + vec2i(k & 1, k >> 1u), vec2i(0), size - vec2i(1));
            let e = abs(log2(max(textureLoad(hist_dist, q, 0).y, 0.1)) - ld);
            if e < best {
                best = e;
                c = textureLoad(hist_color, q, 0);
            }
        }
    }
    return vec4f(max(c.rgb, vec3f(0.0)), saturate(c.a));
}

// Cloud shadow map: transmittance toward the sun through the layer for the column whose sun ray
// crosses the layer bottom at this texel (flat-layer approximation around the camera).
@fragment fn shadow_fs(@builtin(position) frag: vec4f) -> @location(0) vec4f {
    let n = cloud.size.xy;
    let uv = frag.xy / n;
    let xz = cloud.shadow.xy + uv * cloud.shadow.z;
    let sun = cloud.sun.xyz;
    if sun.y <= 0.02 {
        return vec4f(1.0);
    }
    let thickness = cloud.layer.y - cloud.layer.x;
    let len = thickness / sun.y;
    let steps = 12;
    var tau = 0.0;
    for (var i = 0; i < steps; i++) {
        let s = (f32(i) + 0.5) / f32(steps) * len;
        let p = vec3f(xz.x, cloud.layer.x, xz.y) + sun * s;
        let h = (p.y - cloud.layer.x) / thickness;
        tau += cloud_density(p, h, false) * (len / f32(steps));
    }
    let t = exp(-tau);
    return vec4f(mix(1.0, t, cloud.shadow.w), 0.0, 0.0, 1.0);
}
