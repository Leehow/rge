// ============================================================================
// Chunked heightfield terrain (CDLOD). Appended to outdoor.wgsl; group 2 here is the chunk
// field layout whose binding 0 is the same `outdoor` uniform buffer.
// ============================================================================

struct FarLayerGpu {
    height: vec4f,       // x = min_m, y = max_m, z = height_blend_m, w = enabled
    slope_scale: vec4f,  // x = min_deg, y = max_deg, z = slope_blend_deg, w = detail_scale_m
    albedo_rough: vec4f, // rgb = primary albedo, w = roughness
    albedo2_norm: vec4f, // rgb = secondary albedo, w = normal_strength
    noise: vec4f,        // x = freq_per_km, y = strength, z = aspect_bias, w = concavity_bias
};

struct TerrainField {
    origin_size: vec4f, // xy = world XZ of sample [0,0], z = size_m, w = resolution
    hole: vec4f,        // XZ rect drawn by the near field (min.xy, max.xy); disabled when min > max
    fade: vec4f,        // xy = centre, z = fade start radius, w = fade end radius (0 = none)
    surface: vec4f,     // x = sand height above water, y = sand fade, zw = rock normal-y low/high
    snow: vec4f,        // x = snow start height, y = blend (0 = no snow), zw = normal-y low/high
    snow_albedo: vec4f, // rgb = snow albedo, w = snow-line noise metres
    flags: vec4f,       // x = 1: apply the screen-space AO/contact term, yz = alpine rock height / blend; w = river wetness on
    canopy: vec4f,      // x = shell height m (0 = no forest), y/z = canopy fade start/end m, w = tile m
    canopy2: vec4f,     // x = tile height scale m, y = parallax, z = canopy layers, w = 1: forest floor layer
    river: vec4f,        // x = river waterline world Y; ignored if flags.w is zero
    height_range: vec4f, // x = min height m, y = height span m, z = 1 quant step m, w = baked concavity on
    rock_transition: vec4f, // x = slope noise rad (0 = off), y = 1 / noise_scale_m, z = edge_softness, w = height-lerp mode
    far_params: vec4f,  // x = enabled (0/1), y = fade start m, z = fade end m, w = normal detail scale
    far_layers: array<FarLayerGpu, 4>, // [grass, forest, rock, snow]
};

@group(2) @binding(1) var hf_height: texture_2d<f32>;
// Layer 0: xyz = normal, a = quantized height for far-terrain shadows.
// Layer 1 (present when flags.w > 0.5 or height_range.w > 0.5): r = baked concavity, a = river wetness.
@group(2) @binding(2) var hf_normal: texture_2d_array<f32>;
@group(2) @binding(3) var hf_sampler: sampler;
@group(2) @binding(4) var<uniform> hf: TerrainField;
// Forest (P-14): mask over this field (r = density, g/b = biome 1/2 weights, a = stand tone) and
// the per-biome canopy tiles (albedo + coverage, normal + height).
@group(2) @binding(5) var hf_forest: texture_2d<f32>;
@group(2) @binding(6) var canopy_albedo: texture_2d_array<f32>;
@group(2) @binding(7) var canopy_nh: texture_2d_array<f32>;
@group(2) @binding(8) var canopy_sampler: sampler;

const CHUNK_GRID: u32 = 32u;

// Continuous sample coordinate in [0, resolution - 1].
fn hf_texel(p: vec2f) -> vec2f {
    let res = hf.origin_size.w;
    return clamp((p - hf.origin_size.xy) / hf.origin_size.z, vec2f(0.0), vec2f(1.0)) * (res - 1.0);
}

// Manual bilinear: R32Float is not guaranteed filterable.
fn hf_height_at(p: vec2f) -> f32 {
    let t = hf_texel(p);
    let last = i32(hf.origin_size.w) - 2;
    let i = min(vec2i(floor(t)), vec2i(last));
    let f = t - vec2f(i);
    let h00 = textureLoad(hf_height, i, 0).r;
    let h10 = textureLoad(hf_height, i + vec2i(1, 0), 0).r;
    let h01 = textureLoad(hf_height, i + vec2i(0, 1), 0).r;
    let h11 = textureLoad(hf_height, i + vec2i(1, 1), 0).r;
    return mix(mix(h00, h10, f.x), mix(h01, h11, f.x), f.y);
}

fn hf_normal_uv(p: vec2f) -> vec2f {
    return (hf_texel(p) + 0.5) / hf.origin_size.w;
}

fn forest_on() -> bool {
    return hf.canopy.x > 0.0 && (terrain_debug() & 32u) == 0u;
}

fn forest_mask(p: vec2f) -> vec4f {
    return textureSampleLevel(hf_forest, hf_sampler, hf_normal_uv(p), 0.0);
}

// 0 inside the tree tiers, 1 where the canopy layer has fully taken over (camera distance).
fn canopy_fade(world: vec3f) -> f32 {
    return smoothstep(hf.canopy.y, hf.canopy.z, distance(outdoor.cam_pos_time.xyz, world));
}

// Raised canopy shell: crowns stand `canopy.x` metres over full-density forest, with world-fixed
// crown-scale bumps so ridges and the horizon read as tree tops rather than smooth ground.
fn canopy_shell(p: vec2f, density: f32, fade: f32) -> f32 {
    let crowns = vnoise(p * 0.11) * 0.6 + vnoise(p * 0.043 + vec2f(7.3, -2.1)) * 0.4;
    return hf.canopy.x * smoothstep(0.12, 0.55, density) * fade * (0.65 + 0.5 * crowns);
}

// Ground height plus the canopy shell where the forest tier has handed over to the canopy.
fn chunk_height(p: vec2f) -> f32 {
    let h = hf_height_at(p);
    if !forest_on() {
        return h;
    }
    let f = canopy_fade(vec3f(p.x, h, p.y));
    if f <= 0.0 {
        return h;
    }
    return h + canopy_shell(p, forest_mask(p).r, f);
}

// Grid vertex -> morphed world position (mirrored on the CPU by the crack unit test).
fn chunk_world(vid: u32, node: vec4f, morph: vec4f) -> vec3f {
    let ij = vec2f(f32(vid % (CHUNK_GRID + 1u)), f32(vid / (CHUNK_GRID + 1u)));
    let quad = node.z / f32(CHUNK_GRID);
    let p0 = node.xy + ij * quad;
    let h0 = hf_height_at(p0);
    let dist = distance(outdoor.cam_pos_time.xyz, vec3f(p0.x, h0, p0.y));
    let k = clamp((dist - morph.x) / max(morph.y - morph.x, 1e-4), 0.0, 1.0);
    let m = ij - fract(ij * 0.5) * 2.0 * k;
    let p = node.xy + m * quad;
    return vec3f(p.x, chunk_height(p), p.y);
}

// Canopy material at a shading point (sets the private canopy state `terrain_shade` applies).
fn chunk_canopy(world: vec3f) {
    let m = forest_mask(world.xz);
    terrain_forest_density = m.r;
    // Ground under the forest is shaded by the crowns (all tiers).
    terrain_canopy_n.w = mix(1.0, 0.5, smoothstep(0.1, 0.6, m.r));
    let fade = canopy_fade(world);
    if fade <= 0.0 || m.r <= 0.02 {
        return;
    }
    let tile = hf.canopy.w;
    let to_eye = outdoor.cam_pos_time.xyz - world;
    let v = to_eye / max(length(to_eye), 1e-3);
    var uv = world.xz / tile;
    // Layer weights: biome 0 = the rest.
    let w1 = m.g;
    let w2 = m.b;
    let w0 = max(1.0 - w1 - w2, 0.0);
    var l0 = 0;
    var l1 = 1;
    var t = w1 / max(w0 + w1, 1e-4);
    if w2 > w1 {
        l1 = 2;
        t = w2 / max(w0 + w2, 1e-4);
        if w0 < w1 {
            l0 = 1;
            t = w2 / max(w1 + w2, 1e-4);
        }
    }
    let layers = i32(hf.canopy2.z);
    l0 = min(l0, layers - 1);
    l1 = min(l1, layers - 1);
    // One-step parallax: crowns rise toward the viewer, gaps sink.
    if hf.canopy2.y > 0.0 {
        let h0 = textureSample(canopy_nh, canopy_sampler, uv, l0).a;
        let depth = (1.0 - h0) * hf.canopy2.x * 0.5 * hf.canopy2.y;
        uv -= v.xz / max(v.y, 0.3) * depth / tile;
    }
    let a0 = textureSample(canopy_albedo, canopy_sampler, uv, l0);
    let n0 = textureSample(canopy_nh, canopy_sampler, uv, l0);
    let a1 = textureSample(canopy_albedo, canopy_sampler, uv, l1);
    let n1 = textureSample(canopy_nh, canopy_sampler, uv, l1);
    let a = mix(a0, a1, t);
    let nh = mix(n0, n1, t);
    // Stand tone (same law as `agf_assets::forest::tree_tint`, baked at tone 0.5).
    let tone = m.a;
    let warm = (tone - 0.5) * 0.08;
    let rgb = a.rgb * (0.9 + 0.2 * tone) * vec3f(1.0 + warm, 1.0, 1.0 - warm);
    // Thin forest keeps only its tallest crowns (density threshold on the crown height).
    let th = 1.1 * (1.0 - m.r) - 0.3;
    let keep = smoothstep(th - 0.12, th + 0.12, nh.a);
    var canopy_rgb = rgb;
    let canopy_n = normalize(nh.xyz * 2.0 - 1.0);
    if season_active() {
        canopy_rgb = season_shade_foliage(world, canopy_n, canopy_rgb, 0.82).albedo;
    }
    terrain_canopy = vec4f(canopy_rgb, fade * keep);
    terrain_canopy_n = vec4f(canopy_n, terrain_canopy_n.w);
}

fn chunk_normal(p: vec2f) -> vec3f {
    let n = textureSampleLevel(hf_normal, hf_sampler, hf_normal_uv(p), 0, 0.0).xyz;
    return safe_normalize(n, vec3f(0.0, 1.0, 0.0));
}

// Fragment-visible height lookup packed into the unused alpha channel of `hf_normal` layer 0
// (`hf_maps` layer 0 on showcase-engine). Keeps `hf_height` (group 2 / binding 1) vertex-only
// so chunked terrain stays within the locked fragment sampled-texture budget.
fn hf_shadow_height_at(p: vec2f) -> f32 {
    let a = textureSampleLevel(hf_normal, hf_sampler, hf_normal_uv(p), 0, 0.0).a;
    let u = clamp(a * 0.5 + 0.5, 0.0, 1.0);
    return hf.height_range.x + u * hf.height_range.y;
}

@vertex fn terrain_chunk_vs(
    @builtin(vertex_index) vid: u32,
    @location(0) node: vec4f,
    @location(1) morph: vec4f,
) -> TerrainOut {
    let world = chunk_world(vid, node, morph);
    let n = chunk_normal(world.xz);
    // Generic surface rule (no authored weights): sand near the water line, grass elsewhere;
    // rock comes from the slope rule in the shared fragment shading.
    let above = world.y - outdoor.shallow_wlevel.w;
    let sand = 1.0 - smoothstep(hf.surface.x, hf.surface.x + hf.surface.y, above);
    var weights = vec4f(1.0 - sand, 0.0, sand, 0.0);
    if forest_on() && hf.canopy2.w > 0.5 {
        // Forest floor (litter layer) under the trees.
        let f = smoothstep(0.15, 0.6, forest_mask(world.xz).r);
        weights = vec4f(weights.x * (1.0 - f), 0.0, weights.z * (1.0 - f), f);
    }
    return TerrainOut(
        camera.view_proj * vec4f(world, 1.0),
        world,
        n,
        weights,
        vec4f(above, 1.0, 0.0, 0.5),
    );
}

@vertex fn terrain_chunk_shadow_vs(
    @builtin(vertex_index) vid: u32,
    @location(0) node: vec4f,
    @location(1) morph: vec4f,
) -> @builtin(position) vec4f {
    return camera.view_proj * vec4f(chunk_world(vid, node, morph), 1.0);
}

struct ChunkShadowCutOut {
    @builtin(position) clip: vec4f,
    @location(0) xz: vec2f,
};

@vertex fn terrain_chunk_shadow_cut_vs(
    @builtin(vertex_index) vid: u32,
    @location(0) node: vec4f,
    @location(1) morph: vec4f,
) -> ChunkShadowCutOut {
    let world = chunk_world(vid, node, morph);
    return ChunkShadowCutOut(camera.view_proj * vec4f(world, 1.0), world.xz);
}

fn chunk_inside_hole(xz: vec2f) -> bool {
    return hf.hole.x < hf.hole.z && all(xz > hf.hole.xy) && all(xz < hf.hole.zw);
}

@fragment fn terrain_chunk_shadow_cut_fs(in: ChunkShadowCutOut) {
    if chunk_inside_hole(in.xz) {
        discard;
    }
}

// Snow cover from the field's height/slope rule (0 when the field has none).
fn chunk_snow(world: vec3f, n: vec3f) -> f32 {
    if hf.snow.y <= 0.0 {
        return 0.0;
    }
    let fw = xz_footprint(dpdx(world), dpdy(world));
    // The snow-line noise moves the line by at most +-noise_m: skip it where that cannot matter.
    let by_slope = smoothstep(hf.snow.z, hf.snow.w, n.y);
    if by_slope <= 0.0 || world.y + hf.snow_albedo.w <= hf.snow.x {
        return 0.0;
    }
    let jitter = (terrain_fbm4(world.xz * 0.0045 + vec2f(3.1, -7.7), fw * 0.0045) - 0.5) * 2.0 * hf.snow_albedo.w;
    let by_height = smoothstep(hf.snow.x, hf.snow.x + hf.snow.y, world.y + jitter);
    return by_height * by_slope;
}

const FAR_SHADOW_STEPS: i32 = 20;

// Exponentially stepped soft heightfield shadow raymarch toward the sun for distant terrain and
// mountains beyond the last CSM split (zero cost inside CSM range or when disabled).
fn chunk_heightfield_shadow(world: vec3f, n: vec3f) -> f32 {
    if lighting.far_params.x < 0.5 || lighting.factors.y < 0.5 {
        return 1.0;
    }
    let sun = lighting.sun.xyz;
    if dot(n, sun) <= 0.0 || sun.y <= 0.01 {
        return 1.0;
    }
    if lighting.eye.w > 0.5 && lighting.splits[0] < 1e30 {
        let d = length(world - lighting.eye.xyz);
        let c_start = lighting.splits[SHADOW_CASCADES - 2];
        let c_end = lighting.splits[SHADOW_CASCADES - 1];
        if d < mix(c_start, c_end, 0.82) {
            return 1.0;
        }
    }
    let cell_m = hf.origin_size.z / max(hf.origin_size.w - 1.0, 1.0);
    let max_t = min(lighting.far_params.y, hf.origin_size.z * 0.45);
    let t0 = max(cell_m * 1.5, 4.0);
    if max_t <= t0 {
        return 1.0;
    }
    let lo_xz = hf.origin_size.xy;
    let hi_xz = lo_xz + vec2f(hf.origin_size.z);
    let ratio = pow(max_t / t0, 1.0 / f32(FAR_SHADOW_STEPS));
    let jit = shadow_ign(world);
    var t = t0 * pow(ratio, jit);
    let tan_half = max(lighting.soft_params.x, 0.00465) * max(lighting.far_params.z, 0.1);
    let horiz = max(length(sun.xz), 0.1);
    let q_step = hf.height_range.z;
    var vis = 1.0;
    for (var i = 0; i < FAR_SHADOW_STEPS; i++) {
        let q = world + sun * t;
        if any(q.xz <= lo_xz) || any(q.xz >= hi_xz) {
            break;
        }
        let h = hf_shadow_height_at(q.xz);
        let clearance = (q.y + 0.5 * q_step) - h;
        let cone_y = max(t * tan_half / horiz, max(cell_m * 0.25, q_step));
        var step_vis = smoothstep(-cone_y, cone_y, clearance);
        step_vis = mix(step_vis, 1.0, smoothstep(0.8 * max_t, max_t, t));
        vis = min(vis, step_vis);
        if vis <= 0.002 {
            break;
        }
        t *= ratio;
    }
    return vis;
}

// ============================================================================
// Data-driven far-terrain material layers (grass, forest, rock, snow) with
// footprint-filtered analytic-gradient normal detail (zero extra texture binds).
// ============================================================================

// C2 quintic value noise with analytic 2D gradient: returns vec3f(value, d/dx, d/dy).
fn far_vnoise_grad(p: vec2f) -> vec3f {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let du = 30.0 * f * f * (f - 1.0) * (f - 1.0);
    let a = hash21(i);
    let b = hash21(i + vec2f(1.0, 0.0));
    let c = hash21(i + vec2f(0.0, 1.0));
    let d = hash21(i + vec2f(1.0, 1.0));
    let k0 = a;
    let k1 = b - a;
    let k2 = c - a;
    let k3 = a - b - c + d;
    let val = k0 + k1 * u.x + k2 * u.y + k3 * u.x * u.y;
    let gx = (k1 + k3 * u.y) * du.x;
    let gy = (k2 + k3 * u.x) * du.y;
    return vec3f(val, gx, gy);
}

// 5-octave rotated footprint-filtered FBM returning vec3f(value in [0,1], d/dx, d/dy).
fn far_fbm_grad(p_in: vec2f, fw_in: f32) -> vec3f {
    if (terrain_debug() & 2u) != 0u {
        return vec3f(0.5, 0.0, 0.0);
    }
    let rot = mat2x2f(0.8, -0.6, 0.6, 0.8);
    let rot_t = mat2x2f(0.8, 0.6, -0.6, 0.8);
    var p = p_in;
    var fw = fw_in;
    var jt = mat2x2f(1.0, 0.0, 0.0, 1.0);
    var sum = 0.0;
    var grad = vec2f(0.0);
    var amp = 0.5;
    for (var i = 0; i < 5; i++) {
        let keep = 1.0 - smoothstep(0.65, 2.4, fw);
        if keep > 0.0 {
            let g = far_vnoise_grad(p);
            sum += amp * mix(0.5, g.x, keep);
            grad += (jt * g.yz) * (amp * keep);
        } else {
            sum += amp * 0.5;
        }
        p = rot * p * 2.03 + vec2f(11.7, 7.3);
        jt = jt * rot_t * 2.03;
        fw *= 2.03;
        amp *= 0.5;
    }
    return vec3f(sum / 0.96875, grad / 0.96875);
}

// 4-octave footprint-filtered ridged multifractal returning vec3f(ridge in [0,1], d/dx, d/dy).
// High on rocky spurs/ribs, low in concave gullies/couloirs.
fn far_ridged_grad(p_in: vec2f, fw_in: f32) -> vec3f {
    if (terrain_debug() & 2u) != 0u {
        return vec3f(0.5, 0.0, 0.0);
    }
    let rot = mat2x2f(0.8, -0.6, 0.6, 0.8);
    let rot_t = mat2x2f(0.8, 0.6, -0.6, 0.8);
    var p = p_in;
    var fw = fw_in;
    var jt = mat2x2f(1.0, 0.0, 0.0, 1.0);
    var sum = 0.0;
    var grad = vec2f(0.0);
    var amp = 0.5;
    for (var i = 0; i < 4; i++) {
        let keep = 1.0 - smoothstep(0.65, 2.4, fw);
        if keep > 0.0 {
            let g = far_vnoise_grad(p);
            let s = g.x * 2.0 - 1.0;
            let abs_s = sqrt(s * s + 0.015);
            let r = clamp(1.0 - abs_s, 0.0, 1.0);
            let r2 = r * r;
            let dr_dv = -4.0 * r * (s / abs_s);
            sum += amp * mix(0.42, r2, keep);
            grad += (jt * (g.yz * dr_dv)) * (amp * keep);
        } else {
            sum += amp * 0.42;
        }
        p = rot * p * 2.05 + vec2f(-9.3, 14.1);
        jt = jt * rot_t * 2.05;
        fw *= 2.05;
        amp *= 0.5;
    }
    return vec3f(sum / 0.9375, grad / 0.9375);
}

// Soft altitude x slope membership window for a FarLayerGpu with noisy boundary breakup.
fn far_layer_window(l: FarLayerGpu, h: f32, slope_deg: f32, noise_v: f32) -> f32 {
    if l.height.w <= 0.5 {
        return 0.0;
    }
    let n_signed = (noise_v - 0.5) * 2.0 * l.noise.y;
    let hb = max(l.height.z, 1.0);
    let h_eff = h + n_signed * hb * 0.85;
    let h_lo = smoothstep(l.height.x - hb * 0.5, l.height.x + hb * 0.5, h_eff);
    let h_hi = 1.0 - smoothstep(l.height.y - hb * 0.5, l.height.y + hb * 0.5, h_eff);

    let sb = max(l.slope_scale.z, 1.0);
    let s_eff = slope_deg + n_signed * sb * 0.70;
    let s_lo = select(smoothstep(l.slope_scale.x - sb * 0.5, l.slope_scale.x + sb * 0.5, s_eff), 1.0, l.slope_scale.x <= 0.01);
    let s_hi = select(1.0 - smoothstep(l.slope_scale.y - sb * 0.5, l.slope_scale.y + sb * 0.5, s_eff), 1.0, l.slope_scale.y >= 89.9);
    return h_lo * h_hi * s_lo * s_hi;
}

// Evaluate data-driven far-terrain material layers (grass, forest, rock, snow) and populate
// the private `terrain_far_*` hooks consumed by `terrain_layered` / `terrain_procedural`.
fn chunk_far_material(world: vec3f, n_geom: vec3f, fw: f32) {
    terrain_far_blend = 0.0;
    terrain_far_forest_w = 1.0;
    if hf.far_params.x <= 0.5 {
        return;
    }
    let dist = distance(outdoor.cam_pos_time.xyz, world);
    let far_t = smoothstep(hf.far_params.y, hf.far_params.z, dist);
    if far_t <= 0.001 {
        return;
    }
    // Keep wet shoreline sand intact near the water level.
    let above = world.y - outdoor.shallow_wlevel.w;
    let shore_mask = smoothstep(hf.surface.x, hf.surface.x + hf.surface.y, above);
    let blend = far_t * shore_mask;
    if blend <= 0.001 {
        return;
    }

    let p = world.xz;
    let nd = hf.far_params.w;
    let slope_geom = acos(clamp(n_geom.y, 0.0, 1.0)) * 57.2957795;

    let g_layer = hf.far_layers[0];
    let f_layer = hf.far_layers[1];
    let r_layer = hf.far_layers[2];
    let s_layer = hf.far_layers[3];

    // Baked multi-scale heightfield concavity packed into hf_normal layer 1 .r (+ = gully/couloir, - = ridge/spur).
    var baked_concavity = 0.0;
    if hf.height_range.w > 0.5 {
        baked_concavity = textureSampleLevel(hf_normal, hf_sampler, hf_normal_uv(world.xz), 1, 0.0).r;
    }
    let rock_cb = r_layer.noise.w;
    let grass_cb = g_layer.noise.w;
    let snow_ab = s_layer.noise.z;
    let snow_cb = s_layer.noise.w;
    let need_macro = (rock_cb > 0.0) || (grass_cb > 0.0);
    let macro_var = select(0.5, far_fbm_grad(p * 0.00072 + vec2f(-3.1, 5.4), fw * 0.00072).x, need_macro);

    // 1. Rock: ridged crags + fractured facets + dipping geological strata (both albedo & normal).
    let inv_r = 1.0 / max(r_layer.slope_scale.w, 8.0);
    let crag = far_ridged_grad(p * (inv_r * 1.15) + vec2f(3.7, -5.2), fw * (inv_r * 1.15));
    let rock_d = far_fbm_grad(p * (inv_r * 3.8) + vec2f(-11.3, 8.9), fw * (inv_r * 3.8));
    let strata_u = (world.y * 1.45 + p.x * 0.14 - p.y * 0.11) * (inv_r * 2.4) + (rock_d.x - 0.5) * 1.4;
    let strata_keep = 1.0 - smoothstep(0.25, 0.90, fw * (inv_r * 2.4));
    let strata_band = 0.5 + 0.5 * sin(strata_u * 6.2831853) * strata_keep;
    let d_strata = cos(strata_u * 6.2831853) * strata_keep * 0.42;
    let crevice = smoothstep(0.08, 0.64, crag.x * 0.72 + rock_d.x * 0.28);
    var rock_col = mix(
        r_layer.albedo_rough.rgb,
        r_layer.albedo2_norm.rgb,
        saturate(strata_band * 0.55 + rock_d.x * 0.45),
    ) * mix(0.45, 1.18, crevice);
    let r_grad = vec3f(
        crag.y * 0.68 + rock_d.y * 0.42 + 0.14 * d_strata,
        d_strata,
        crag.z * 0.68 + rock_d.z * 0.42 - 0.11 * d_strata,
    );
    let r_tan = r_grad - n_geom * dot(r_grad, n_geom);
    let n_rock = safe_normalize(n_geom - r_tan * (r_layer.albedo2_norm.w * nd), n_geom);
    let rock_rough = clamp(r_layer.albedo_rough.w + (0.5 - crevice) * 0.12, 0.35, 0.98);
    var rock_ao = mix(0.56, 1.0, crevice);
    if rock_cb > 0.0 {
        let k = clamp(rock_cb, 0.0, 1.5);
        let gully_dark = mix(1.0, 0.70, saturate(baked_concavity * k));
        let ridge_lift = mix(1.0, 1.14, saturate(-baked_concavity * k));
        let macro_r = mix(1.0, mix(0.82, 1.18, macro_var), min(k, 1.0));
        rock_col *= gully_dark * ridge_lift * macro_r;
        rock_ao *= mix(1.0, 0.74, saturate(baked_concavity * k));
    }

    // 2. Grass / alpine meadow: multi-scale undulating turf + slope dryness variation.
    let inv_g = 1.0 / max(g_layer.slope_scale.w, 8.0);
    let meadow = far_fbm_grad(p * (inv_g * 0.85) + vec2f(8.4, -3.2), fw * (inv_g * 0.85));
    let turf = far_fbm_grad(p * (inv_g * 3.1) + vec2f(-14.7, 5.6), fw * (inv_g * 3.1));
    let slope_dry = smoothstep(10.0, 32.0, slope_geom);
    var grass_col = mix(
        g_layer.albedo_rough.rgb,
        g_layer.albedo2_norm.rgb,
        saturate(meadow.x * 0.68 + slope_dry * 0.34),
    ) * (0.78 + 0.42 * turf.x);
    let g_grad = vec3f(turf.y * 0.58 + meadow.y * 0.42, 0.0, turf.z * 0.58 + meadow.z * 0.42);
    let g_tan = g_grad - n_geom * dot(g_grad, n_geom);
    let n_grass = safe_normalize(n_geom - g_tan * (g_layer.albedo2_norm.w * nd), n_geom);
    let grass_rough = clamp(g_layer.albedo_rough.w + (0.5 - turf.x) * 0.08, 0.45, 0.98);
    var grass_ao = mix(0.82, 1.0, turf.x);
    if grass_cb > 0.0 {
        let k = min(grass_cb, 1.0);
        let macro_g = mix(1.0, mix(0.76, 1.24, macro_var), k);
        let basin_shade = mix(1.0, 0.84, saturate(baked_concavity * k));
        grass_col *= macro_g * basin_shade;
        grass_ao *= mix(1.0, 0.86, saturate(baked_concavity * k));
    }

    // 3. Mountain forest: clumpy crown relief + stand-tone altitude gradient (seamless with P-14 canopy).
    let inv_f = 1.0 / max(f_layer.slope_scale.w, 6.0);
    let stand = far_fbm_grad(p * (inv_f * 0.40) + vec2f(-4.3, 9.1), fw * (inv_f * 0.40));
    let crown = far_fbm_grad(p * (inv_f * 1.85) + vec2f(17.2, -6.4), fw * (inv_f * 1.85));
    let alt_f = saturate((world.y - f_layer.height.x) / max(f_layer.height.y - f_layer.height.x, 1.0));
    var forest_col = mix(
        f_layer.albedo2_norm.rgb,
        f_layer.albedo_rough.rgb,
        saturate(alt_f * 0.65 + (1.0 - stand.x) * 0.55),
    );
    if forest_on() && terrain_canopy.a > 0.05 {
        forest_col = mix(forest_col, terrain_canopy.rgb, 0.35);
    }
    forest_col *= (0.58 + 0.78 * crown.x) * (0.86 + 0.28 * stand.x);
    let f_grad = vec3f(crown.y * 0.78 + stand.y * 0.34, 0.0, crown.z * 0.78 + stand.z * 0.34);
    let f_tan = f_grad - n_geom * dot(f_grad, n_geom);
    let n_forest = safe_normalize(n_geom - f_tan * (f_layer.albedo2_norm.w * nd), n_geom);
    var forest_rough = clamp(f_layer.albedo_rough.w + (0.5 - crown.x) * 0.08, 0.60, 0.98);
    if season_active() {
        let sl = season_shade_foliage(world, n_forest, forest_col, forest_rough);
        forest_col = sl.albedo;
        forest_rough = sl.rough;
    }
    let forest_ao = mix(0.52, 1.0, smoothstep(0.16, 0.74, crown.x));

    // 4. Alpine snow: wind-sculpted drift tones draped over craggy ledges.
    let inv_s = 1.0 / max(s_layer.slope_scale.w, 8.0);
    let drift = far_fbm_grad(p * (inv_s * 1.45) + vec2f(2.9, 13.7), fw * (inv_s * 1.45));
    let snow_col = mix(s_layer.albedo2_norm.rgb, s_layer.albedo_rough.rgb, smoothstep(0.20, 0.80, drift.x));
    let s_base_n = safe_normalize(mix(n_rock, n_geom, 0.55), n_geom);
    let s_grad = vec3f(drift.y, 0.0, drift.z);
    let s_tan = s_grad - s_base_n * dot(s_grad, s_base_n);
    let n_snow = safe_normalize(s_base_n - s_tan * (s_layer.albedo2_norm.w * nd), n_geom);
    let snow_rough = clamp(s_layer.albedo_rough.w + (0.5 - drift.x) * 0.14, 0.38, 0.86);
    let snow_ao = mix(0.86, 1.0, drift.x);

    // Data-driven altitude + slope layer splitting with geological crag & gully breakup.
    let slope_detail = acos(clamp(n_rock.y, 0.0, 1.0)) * 57.2957795;
    let n_r = far_fbm_grad(p * (r_layer.noise.x * 0.001) + vec2f(1.7, -4.3), fw * (r_layer.noise.x * 0.001)).x;
    let n_f = far_fbm_grad(p * (f_layer.noise.x * 0.001) + vec2f(-6.1, 2.9), fw * (f_layer.noise.x * 0.001)).x;
    let n_s = far_fbm_grad(p * (s_layer.noise.x * 0.001) + vec2f(3.1, -7.7), fw * (s_layer.noise.x * 0.001)).x;

    // Rock weight: steep faces (with crag ribs emerging on spurs) OR high alpine zone above treeline.
    var w_rock = 0.0;
    if r_layer.height.w > 0.5 {
        let r_sb = max(r_layer.slope_scale.z, 1.0);
        let slope_rock_eff = mix(slope_geom, slope_detail, 0.45)
            + (crag.x - 0.5) * 14.0
            + (n_r - 0.5) * 2.0 * r_layer.noise.y * r_sb * 0.6;
        let w_rock_slope = smoothstep(
            r_layer.slope_scale.x - r_sb * 0.5,
            r_layer.slope_scale.x + r_sb * 0.5,
            slope_rock_eff,
        );
        let r_hb = max(r_layer.height.z, 1.0);
        let h_rock_eff = world.y
            + (crag.x - 0.5) * r_hb * 0.70
            + (n_r - 0.5) * 2.0 * r_layer.noise.y * r_hb * 0.65;
        let w_rock_alpine = select(
            smoothstep(r_layer.height.x - r_hb * 0.5, r_layer.height.x + r_hb * 0.5, h_rock_eff),
            0.0,
            r_layer.height.x >= 9000.0,
        );
        w_rock = max(w_rock_slope, w_rock_alpine);
    }

    // Forest weight: altitude x slope window, respecting P-14 forest mask when active, cut by rock cliffs.
    var w_forest = far_layer_window(f_layer, world.y, mix(slope_geom, slope_detail, 0.35), n_f);
    if w_forest > 0.0 {
        if forest_on() {
            w_forest *= smoothstep(0.06, 0.52, terrain_forest_density);
        } else {
            w_forest *= smoothstep(0.28, 0.66, n_f * 0.65 + stand.x * 0.35);
        }
        w_forest *= 1.0 - smoothstep(0.32, 0.82, w_rock);
    }

    // Grass weight: altitude x slope window, fading smoothly under rock/alpine zone.
    let w_grass = far_layer_window(g_layer, world.y, slope_geom, meadow.x);

    // Combine vegetation substrate (grass + forest) and bare rock with height-modulated crispness.
    let has_veg = (g_layer.height.w + f_layer.height.w) > 0.5;
    let veg_f = select(w_forest, clamp(w_forest / max(w_grass + w_forest, 0.25), 0.0, 1.0), g_layer.height.w > 0.5);
    var col = select(rock_col, mix(grass_col, forest_col, veg_f), has_veg);
    var rough = select(rock_rough, mix(grass_rough, forest_rough, veg_f), has_veg);
    var n = select(n_rock, safe_normalize(mix(n_grass, n_forest, veg_f), n_geom), has_veg);
    var ao = select(rock_ao, mix(grass_ao, forest_ao, veg_f), has_veg);

    // Rock takes over on steep cliffs, ribs, and above the grass/forest altitude windows.
    var rock_mix = 0.0;
    if r_layer.height.w > 0.5 {
        let veg_cov = max(w_grass, w_forest);
        let rock_drive = max(w_rock, 1.0 - veg_cov);
        rock_mix = smoothstep(0.18, 0.82, rock_drive + (crag.x - 0.5) * 0.24);
        col = mix(col, rock_col, rock_mix);
        rough = mix(rough, rock_rough, rock_mix);
        n = safe_normalize(mix(n, n_rock, rock_mix), n_geom);
        ao = mix(ao, rock_ao, rock_mix);
    }

    // Snow on top: concave gullies and shaded aspects trap snow below the mean snow line;
    // steep convex crag facets shed snow with soft feathered edges.
    var w_snow = 0.0;
    if s_layer.height.w > 0.5 {
        let s_hb = max(s_layer.height.z, 1.0);
        let s_sb = max(s_layer.slope_scale.z, 1.0);
        var h_snow_eff = world.y
            + (0.5 - crag.x) * s_hb * 0.90
            + (n_s - 0.5) * 2.0 * s_layer.noise.y * s_hb * 0.85;
        let has_aspect_conc = (snow_ab > 0.0) || (snow_cb > 0.0);
        var snow_col_eff = snow_col;
        if has_aspect_conc {
            let sun_xz = lighting.sun.xz;
            let sun_len = length(sun_xz);
            let sun_dir_xz = select(vec2f(0.0, 1.0), sun_xz / max(sun_len, 1e-4), sun_len > 1e-4);
            let sun_facing = dot(n_geom.xz, sun_dir_xz);
            let aspect_shift = -sun_facing * snow_ab * s_hb * 1.10;
            let gully_shift = baked_concavity * snow_cb * s_hb * 1.45;
            h_snow_eff += aspect_shift + gully_shift;
            // Subtle cool shadow drift tint on shaded aspects and concave couloirs.
            let shade_t = saturate(-sun_facing * 0.55 + baked_concavity * 0.45);
            snow_col_eff = mix(snow_col_eff, s_layer.albedo2_norm.rgb, shade_t * 0.35);
        }
        let w_snow_h = smoothstep(s_layer.height.x - s_hb * 0.45, s_layer.height.x + s_hb * 0.55, h_snow_eff)
            * (1.0 - smoothstep(s_layer.height.y - s_hb * 0.5, s_layer.height.y + s_hb * 0.5, h_snow_eff));
        let slope_snow = mix(slope_geom, slope_detail, 0.60);
        let w_snow_s = 1.0 - smoothstep(s_layer.slope_scale.y - s_sb * 0.5, s_layer.slope_scale.y + s_sb * 0.5, slope_snow);
        if has_aspect_conc {
            w_snow = smoothstep(0.05, 0.92, w_snow_h * w_snow_s);
        } else {
            w_snow = smoothstep(0.16, 0.84, w_snow_h * w_snow_s);
        }
        col = mix(col, snow_col_eff, w_snow);
        rough = mix(rough, snow_rough, w_snow);
        n = safe_normalize(mix(n, n_snow, w_snow), n_geom);
        ao = mix(ao, snow_ao, w_snow);
    }

    terrain_far_blend = blend;
    terrain_far_albedo = col;
    terrain_far_rough = rough;
    terrain_far_normal = n;
    terrain_far_ao = ao;
    terrain_far_forest_w = veg_f * (1.0 - rock_mix) * (1.0 - w_snow);
}

fn chunk_surface(in: TerrainOut) -> vec4f {
    var t = in;
    // Compute world-space pixel footprint in uniform control flow before any branches.
    let dpx = dpdx(in.world);
    let dpy = dpdy(in.world);
    let fw = max(length(dpx), length(dpy));
    // Per-pixel normal from the filtered normal texture keeps coarse LODs lit in full detail.
    t.normal = chunk_normal(in.world.xz);
    if hf.flags.w > 0.5 {
        let w = saturate(textureSampleLevel(hf_normal, hf_sampler, hf_normal_uv(in.world.xz), 1, 0.0).w);
        t.extra.z = w;
        terrain_river_bed = w;
        terrain_river_height = in.world.y - hf.river.x;
        let silt = smoothstep(0.68, 0.98, w);
        t.weights = mix(t.weights, vec4f(0.0, 0.0, 1.0, 0.0), silt);
    } else {
        terrain_river_bed = 0.0;
    }
    far_shadow_factor = 1.0;
    if !gi_capture_on && lighting.far_params.x > 0.5 {
        far_shadow_factor = chunk_heightfield_shadow(in.world, t.normal);
    }
    terrain_snow = vec4f(hf.snow_albedo.rgb, chunk_snow(in.world, t.normal));
    terrain_macro = 1.0;
    if TERRAIN_ENHANCED {
        terrain_blend = hf.rock_transition;
    }
    if forest_on() {
        chunk_canopy(in.world);
    }
    chunk_far_material(in.world, t.normal, fw);
    var rock_ny = hf.surface.zw;
    if hf.flags.z > 0.0 {
        // Alpine zone: above the rock line every slope is rock (snow still lies on top).
        let alpine = smoothstep(hf.flags.y, hf.flags.y + hf.flags.z, in.world.y);
        rock_ny = mix(rock_ny, vec2f(1.02, 1.04), alpine);
    }
    return terrain_shade(t, rock_ny, rock_ny);
}

// Outer fade of the far ring into the sky (no-op for fields without a fade radius).
fn chunk_fade(in: TerrainOut, c: vec4f) -> vec4f {
    if hf.fade.w > 0.0 {
        let f = smoothstep(hf.fade.z, hf.fade.w, length(in.world.xz - hf.fade.xy));
        if f > 0.0 {
            let ray_dir = safe_normalize(in.world - outdoor.cam_pos_time.xyz, vec3f(0.0, 0.0, -1.0));
            return vec4f(mix(c.rgb, eval_sky_and_mountains(ray_dir), f), 1.0);
        }
    }
    return c;
}

// Patches that cross neither the hole nor the outer radius: no discard, so the GPU keeps early
// depth testing / hidden-surface removal for them.
@fragment fn terrain_chunk_fs(in: TerrainOut) -> @location(0) vec4f {
    shadow_frag_xy = in.clip.xy;
    if hf.flags.x > 0.5 {
        realism_begin(in.clip.xy, in.world);
    }
    return chunk_fade(in, chunk_surface(in));
}

@fragment fn terrain_chunk_prepass_fs(in: TerrainOut) -> @location(0) vec2f {
    return oct_encode(chunk_normal(in.world.xz));
}

// Far ring into the realism prepass (water SSR/refraction): same hole and outer cut as below.
@fragment fn terrain_far_prepass_fs(in: TerrainOut) -> @location(0) vec2f {
    let xz = in.world.xz;
    if chunk_inside_hole(xz) {
        discard;
    }
    if hf.fade.w > 0.0 && length(xz - hf.fade.xy) > hf.fade.w {
        discard;
    }
    return oct_encode(chunk_normal(in.world.xz));
}

// Patches crossing the hole (where the near field / mesh terrain draws) or the far ring's outer
// radius: discard outside, otherwise the same shading as `terrain_chunk_fs`.
@fragment fn terrain_far_fs(in: TerrainOut) -> @location(0) vec4f {
    let xz = in.world.xz;
    if chunk_inside_hole(xz) {
        discard;
    }
    if hf.fade.w > 0.0 && length(xz - hf.fade.xy) > hf.fade.w {
        discard;
    }
    shadow_frag_xy = in.clip.xy;
    if hf.flags.x > 0.5 {
        realism_begin(in.clip.xy, in.world);
    }
    return chunk_fade(in, chunk_surface(in));
}

// GI terrain bake (ADR-021): near field outside the mesh hole, albedo from the shading path.
@fragment fn terrain_chunk_gi_fs(in: TerrainOut) -> @location(0) vec4f {
    let xz = in.world.xz;
    if chunk_inside_hole(xz) {
        discard;
    }
    gi_capture_on = true;
    _ = chunk_surface(in);
    gi_terrain_write(in.world, gi_capture_albedo);
    return vec4f(0.0);
}
