struct PostParamsGpu {
    // x: exposure, y: bloom_threshold, z: bloom_intensity, w: reserved
    bloom_exposure: vec4f,
    // x: contrast, y: saturation, z: temperature, w: vignette
    grade: vec4f,
    // x: 1 = auto exposure, y: LUT strength (0 = off), z: exposure bias factor,
    // w: > 0 = calibration probe: write scene-referred linear * w (no tonemap/grade/bloom/vignette)
    extra: vec4f,
    // AgX look (Filament AgxLook): slope.xyz + saturation w, offset.xyz + enabled w, power.xyz.
    look_slope_sat: vec4f,
    look_offset: vec4f,
    look_power: vec4f,
};

@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var linear_sampler: sampler;
@group(0) @binding(2) var<uniform> params: PostParamsGpu;
@group(0) @binding(3) var bloom_tex: texture_2d<f32>;
// [auto exposure factor, measured average luminance, initialised, 0] (see exposure.wgsl).
@group(0) @binding(4) var<storage, read> exposure_state: array<f32, 4>;
@group(0) @binding(5) var grade_lut: texture_3d<f32>;

// Scene-referred exposure applied before bloom and tonemapping (1.0 exactly when both auto
// exposure and the bias are off, so the legacy output is unchanged).
fn scene_exposure() -> f32 {
    return select(1.0, exposure_state[0], params.extra.x > 0.5) * params.extra.z;
}

struct VsOut {
    @builtin(position) pos: vec4f,
    @location(0) uv: vec2f,
};

@vertex fn vs_fullscreen(@builtin(vertex_index) i: u32) -> VsOut {
    let p = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
    let xy = p[i];
    let uv = vec2f(xy.x * 0.5 + 0.5, 0.5 - xy.y * 0.5);
    return VsOut(vec4f(xy, 0.0, 1.0), uv);
}

fn clamp_hdr(c: vec3f) -> vec3f {
    return clamp(c, vec3f(0.0), vec3f(32.0));
}

fn prefilter(c: vec3f, threshold: f32) -> vec3f {
    let clamped = clamp_hdr(c);
    let br = max(max(clamped.r, clamped.g), clamped.b);
    let knee = max(threshold * 0.5, 0.001);
    var soft = br - threshold + knee;
    soft = clamp(soft, 0.0, 2.0 * knee);
    soft = (soft * soft) / (4.0 * knee + 0.00001);
    let contrib = max(soft, br - threshold) / max(br, 0.00001);
    return max(clamped * contrib, vec3f(0.0));
}

@fragment fn bright_pass(in: VsOut) -> @location(0) vec4f {
    let texel = 1.0 / vec2f(textureDimensions(src_tex));
    let threshold = max(params.bloom_exposure.y, 0.0);
    let k = scene_exposure();
    let c0 = prefilter(textureSample(src_tex, linear_sampler, in.uv).rgb * k, threshold);
    let c1 = prefilter(textureSample(src_tex, linear_sampler, in.uv + vec2f(-texel.x, -texel.y)).rgb * k, threshold);
    let c2 = prefilter(textureSample(src_tex, linear_sampler, in.uv + vec2f( texel.x, -texel.y)).rgb * k, threshold);
    let c3 = prefilter(textureSample(src_tex, linear_sampler, in.uv + vec2f(-texel.x,  texel.y)).rgb * k, threshold);
    let c4 = prefilter(textureSample(src_tex, linear_sampler, in.uv + vec2f( texel.x,  texel.y)).rgb * k, threshold);
    let avg = c0 * 0.4 + (c1 + c2 + c3 + c4) * 0.15;
    return vec4f(avg, 1.0);
}

@fragment fn downsample(in: VsOut) -> @location(0) vec4f {
    let halfpixel = 0.5 / vec2f(textureDimensions(src_tex));
    var sum = textureSample(src_tex, linear_sampler, in.uv).rgb * 4.0;
    sum += textureSample(src_tex, linear_sampler, in.uv - halfpixel).rgb;
    sum += textureSample(src_tex, linear_sampler, in.uv + halfpixel).rgb;
    sum += textureSample(src_tex, linear_sampler, in.uv + vec2f(halfpixel.x, -halfpixel.y)).rgb;
    sum += textureSample(src_tex, linear_sampler, in.uv - vec2f(halfpixel.x, -halfpixel.y)).rgb;
    return vec4f(sum / 8.0, 1.0);
}

@fragment fn upsample(in: VsOut) -> @location(0) vec4f {
    let halfpixel = 0.5 / vec2f(textureDimensions(src_tex));
    var sum = textureSample(src_tex, linear_sampler, in.uv + vec2f(-halfpixel.x * 2.0, 0.0)).rgb;
    sum += textureSample(src_tex, linear_sampler, in.uv + vec2f(-halfpixel.x,  halfpixel.y)).rgb * 2.0;
    sum += textureSample(src_tex, linear_sampler, in.uv + vec2f(0.0,  halfpixel.y * 2.0)).rgb;
    sum += textureSample(src_tex, linear_sampler, in.uv + vec2f( halfpixel.x,  halfpixel.y)).rgb * 2.0;
    sum += textureSample(src_tex, linear_sampler, in.uv + vec2f( halfpixel.x * 2.0, 0.0)).rgb;
    sum += textureSample(src_tex, linear_sampler, in.uv + vec2f( halfpixel.x, -halfpixel.y)).rgb * 2.0;
    sum += textureSample(src_tex, linear_sampler, in.uv + vec2f(0.0, -halfpixel.y * 2.0)).rgb;
    sum += textureSample(src_tex, linear_sampler, in.uv + vec2f(-halfpixel.x, -halfpixel.y)).rgb * 2.0;
    return vec4f((sum / 12.0) * 0.72, 1.0);
}

fn aces_filmic(x: vec3f) -> vec3f {
    let a = 2.51;
    let b = 0.03;
    let c = 2.43;
    let d = 0.59;
    let e = 0.14;
    return saturate((x * (a * x + b)) / (x * (c * x + d) + e));
}

// Baseline compatibility path; provenance and release caveat in THIRD_PARTY.md.
fn legacy_agx_contrast(x: vec3f) -> vec3f {
    let x2 = x * x;
    let x4 = x2 * x2;
    return 15.5 * x4 * x2 - 40.14 * x4 * x + 31.96 * x4 - 6.868 * x2 * x + 0.4298 * x2 + 0.1191 * x - 0.00232;
}

// Linear sRGB in, display-linear out (so the shared grading + sRGB encode follow unchanged).
fn legacy_agx(col: vec3f) -> vec3f {
    let inset = mat3x3f(
        vec3f(0.842479062253094, 0.0423282422610123, 0.0423756549057051),
        vec3f(0.0784335999999992, 0.878468636469772, 0.0784336),
        vec3f(0.0792237451477643, 0.0791661274605434, 0.879142973793104),
    );
    let outset = mat3x3f(
        vec3f(1.19687900512017, -0.0528968517574562, -0.0529716355144438),
        vec3f(-0.0980208811401368, 1.15190312990417, -0.0980434501171241),
        vec3f(-0.0990297440797205, -0.0989611768448433, 1.15107367264116),
    );
    let min_ev = -12.47393;
    let max_ev = 4.026069;
    var v = inset * max(col, vec3f(1e-10));
    v = clamp(log2(v), vec3f(min_ev), vec3f(max_ev));
    v = (v - min_ev) / (max_ev - min_ev);
    v = legacy_agx_contrast(v);
    v = outset * v;
    // AgX output is display-encoded (~2.2); convert back to linear for the common path.
    return pow(max(v, vec3f(0.0)), vec3f(2.2));
}

// AgX (Troy Sobotka), ported from Filament's `AgxToneMapper` (filament/src/ToneMapper.cpp,
// Apache-2.0, see THIRD_PARTY.md). Filament tonemaps in linear Rec.2020: sRGB ->
// Rec.2020 (filament/src/ColorSpaceUtils.h), Blender's Rec.2020 AgX inset, log2 encode over
// [-12.47393, 4.026069] EV, Filament's 7th-order sigmoid fit, outset (inverse of Filament's
// AgXOutsetMatrixInv), pow 2.2 linearise, Rec.2020 -> sRGB (ColorGrading.cpp output transform).
fn agx_contrast(x: vec3f) -> vec3f {
    let x2 = x * x;
    let x4 = x2 * x2;
    let x6 = x4 * x2;
    return -17.86 * x6 * x + 78.01 * x6 - 126.7 * x4 * x + 92.06 * x4 - 28.72 * x2 * x
        + 4.361 * x2 - 0.1718 * x + 0.002857;
}

const AGX_OUTSET: mat3x3f = mat3x3f(
    vec3f(1.127100582, -0.141329763, -0.141329763),
    vec3f(-0.110606643, 1.157823702, -0.110606643),
    vec3f(-0.016493939, -0.016493939, 1.251936407),
);
const AGX_REC2020_TO_SRGB: mat3x3f = mat3x3f(
    vec3f(1.660213353, -0.124552039, -0.018155027),
    vec3f(-0.587564311, 1.132946193, -0.100604791),
    vec3f(-0.072827582, -0.008348330, 1.118831672),
);

// Saturation k about the look luma, outset, linearise, Rec.2020 -> sRGB.
fn agx_finish(v: vec3f, luma: f32, k: f32) -> vec3f {
    let s = vec3f(luma) + k * (v - vec3f(luma));
    return AGX_REC2020_TO_SRGB * pow(max(AGX_OUTSET * s, vec3f(0.0)), vec3f(2.2));
}

// Linear sRGB in, display-linear sRGB out; the camera LUT still follows sRGB encoding.
fn agx(col: vec3f) -> vec3f {
    let srgb_to_rec2020 = mat3x3f(
        vec3f(0.627507418, 0.069107737, 0.016396480),
        vec3f(0.329277710, 0.919504431, 0.088024341),
        vec3f(0.043303871, 0.011359082, 0.895513524),
    );
    let inset = mat3x3f(
        vec3f(0.856627153315983, 0.137318972929847, 0.11189821299995),
        vec3f(0.0951212405381588, 0.761241990602591, 0.0767994186031903),
        vec3f(0.0482516061458583, 0.101439036467562, 0.811302368396859),
    );
    let min_ev = -12.47393;
    let max_ev = 4.026069;
    var v = inset * (srgb_to_rec2020 * max(col, vec3f(0.0)));
    v = (log2(max(v, vec3f(1e-10))) - min_ev) / (max_ev - min_ev);
    v = agx_contrast(clamp(v, vec3f(0.0), vec3f(1.0)));
    // Look (Filament agxLook, ASC CDL in the sigmoid's space): the whole AgX-path grade.
    v = pow(max(v * params.look_slope_sat.xyz + params.look_offset.xyz, vec3f(0.0)), params.look_power.xyz);
    let luma = dot(v, vec3f(0.2126, 0.7152, 0.0722));
    let k = params.look_slope_sat.w;
    var out = agx_finish(v, luma, k);
    // Gamut-limited saturation boost (LIGHT-2, not in Filament): a boost above 1 that would push
    // a channel out of [0, 1] in the display is reduced (bisection on k, never below 1), so a
    // boost does not clip an otherwise in-gamut channel. The final SDR clamp still applies.
    if k > 1.0 && (any(out < vec3f(0.0)) || any(out > vec3f(1.0))) {
        var lo = 1.0;
        var hi = k;
        for (var i = 0; i < 6; i++) {
            let m = 0.5 * (lo + hi);
            let o = agx_finish(v, luma, m);
            if any(o < vec3f(0.0)) || any(o > vec3f(1.0)) {
                hi = m;
            } else {
                lo = m;
            }
        }
        out = agx_finish(v, luma, lo);
    }
    return out;
}

fn encode_srgb(v: vec3f) -> vec3f {
    let c = saturate(v);
    return select(12.92 * c, 1.055 * pow(c, vec3f(1.0 / 2.4)) - 0.055, c > vec3f(0.0031308));
}

// Contrast about the mid-grey pivot in display-linear values (docs/08 §8.3c): a power toe below
// the pivot and a mirrored power shoulder above it, both with slope `c` at the pivot, so 0 and 1
// stay fixed and nothing in (0, 1) is crushed to 0 or clipped to 1. (The previous linear
// `(x - 0.5) * c + 0.5` sent every value below 0.5 - 0.5 / c, about 0.037 at c = 1.08, to black.)
const CONTRAST_PIVOT: f32 = 0.18;
fn grade_contrast(x: vec3f, c: f32) -> vec3f {
    let p = CONTRAST_PIVOT;
    let lo = p * pow(max(x, vec3f(0.0)) / p, vec3f(c));
    let hi = vec3f(1.0) - (1.0 - p) * pow(max(vec3f(1.0) - x, vec3f(0.0)) / (1.0 - p), vec3f(c));
    return select(hi, lo, x <= vec3f(p));
}

@fragment fn composite(in: VsOut) -> @location(0) vec4f {
    let dims = vec2i(textureDimensions(src_tex));
    let coord = clamp(vec2i(in.pos.xy), vec2i(0), dims - vec2i(1));
    let scene = max(textureLoad(src_tex, coord, 0).rgb, vec3f(0.0)) * scene_exposure();
    let bloom = max(textureSample(bloom_tex, linear_sampler, in.uv).rgb, vec3f(0.0));

    let exposure = max(params.bloom_exposure.x, 0.0);
    if params.extra.w > 0.0 {
        // Lighting calibration probe: scene-referred linear after every exposure factor.
        return vec4f(encode_srgb(scene * exposure * params.extra.w), 1.0);
    }
    let bloom_intensity = max(params.bloom_exposure.z, 0.0);
    var col = (scene + bloom * bloom_intensity) * exposure;

    // Color temperature shift in linear space (positive = warm torchlight, negative = cool moonlight)
    let temp = params.grade.z;
    col *= max(vec3f(1.0 + temp * 0.14, 1.0 + temp * 0.02, 1.0 - temp * 0.14), vec3f(0.0));

    // Opt-in Filament AgX has one look grade. Legacy AgX and ACES keep their original grade.
    var mapped: vec3f;
    if params.look_offset.w > 0.5 {
        mapped = saturate(agx(col));
    } else {
        mapped = select(aces_filmic(col), saturate(legacy_agx(col)), params.bloom_exposure.w > 0.5);

        // Saturation and contrast grading. Contrast is a toe/shoulder pair about mid grey
        // (`grade_contrast`, mirrored by tone.rs): it never maps a non-black value to black.
        let luma = dot(mapped, vec3f(0.2126, 0.7152, 0.0722));
        mapped = max(mix(vec3f(luma), mapped, params.grade.y), vec3f(0.0));
        mapped = grade_contrast(saturate(mapped), params.grade.x);
    }

    // Smooth cinematic vignette
    let centered = in.uv * 2.0 - vec2f(1.0);
    let r2 = dot(centered, centered);
    let vig = 1.0 - saturate(r2 * 0.45) * saturate(params.grade.w);
    mapped *= vig;

    var display = encode_srgb(mapped);
    // Per-shot 3D LUT on display-encoded values (texel-centre addressing).
    let lut_strength = params.extra.y;
    if lut_strength > 0.0 {
        let n = f32(textureDimensions(grade_lut).x);
        let uvw = display * ((n - 1.0) / n) + vec3f(0.5 / n);
        let graded = textureSampleLevel(grade_lut, linear_sampler, uvw, 0.0).rgb;
        display = mix(display, saturate(graded), lut_strength);
    }
    return vec4f(display, 1.0);
}
