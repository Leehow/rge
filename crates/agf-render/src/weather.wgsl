// Weathering stack of the model shader (WEATHER lane, docs/08 §8.3w). The single weathering
// system for models: it replaces the P-2 / P-9b model terms of `surface_shade` (growth / grime /
// moss on models; data mapping in `WeatherLayers::from_surface_weathering`).
//
// Reads the material's family layers from `weather_gpu` (group 3 binding 0, one 144 B uniform per
// material, `agf_core::weather::WeatherLayers::pack`) and edits albedo / roughness / normal before
// lighting. No texture: baked masks come
// from the vertex (`agf-weather-masks/0.1`, docs/04 §11.3w: RGBA = edge, cavity, height gradient,
// streak source, stored in a separate packed RGBA8 stream), the object's base / top heights
// and an instance hash from the vertex stage, the sun from `lighting.sun`.
//
// Vertex masks only say *where*, at low frequency. Every mask-driven layer is mask x texel term:
// the texel term is a height proxy from the material's own maps (occlusion map x albedo
// darkness), and layers enter by height blend, so dirt and damp settle into joints and pits
// first, wear takes the high points, moss grows outward from the joints. Macro variation is the
// only layer without a mask (world-space 3D noise, continuous across modular pieces and never
// periodic with the texture). With the family off (`WEATHER_ACTIVE` clear) nothing runs.

struct WeatherGpu {
    l: array<vec4f, 9>,
};
@group(3) @binding(0) var<uniform> weather_gpu: WeatherGpu;
@group(3) @binding(1) var<storage, read> weather_mask_stream: array<u32>;

// Vertex stage: (object base y, object top y, instance hash 0..1, object origin y). Model positions
// are normalised to the unit cube by the object matrix (`ObjectGpu::from_shape`), so local y = 0 / 1
// is the object's bottom / top at this vertex's x, z.
fn weather_vertex(m: mat4x4f, local: vec3f) -> vec4f {
    let base = (m * vec4f(local.x, 0.0, local.z, 1.0)).y;
    let top = (m * vec4f(local.x, 1.0, local.z, 1.0)).y;
    let h = wx_hash3(floor(m[3].xyz * 4.0) + vec3f(0.5));
    return vec4f(min(base, top), max(base, top), h, m[3].y);
}

const MATERIAL_FLAGS_WEATHER_ACTIVE_MASK: u32 = 0x02000000u;
const MATERIAL_FLAGS_WEATHER_MASKS_MASK: u32 = 0x04000000u;

fn weather_on() -> bool {
    return (mat.flags.w & MATERIAL_FLAGS_WEATHER_ACTIVE_MASK) != 0u;
}

fn weather_masks() -> bool {
    return (mat.flags.w & MATERIAL_FLAGS_WEATHER_MASKS_MASK) != 0u;
}

fn wx_hash3(p: vec3f) -> f32 {
    var q = fract(p * vec3f(0.1031, 0.1030, 0.0973));
    q += dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}

fn wx_noise3(p: vec3f) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = mix(mix(wx_hash3(i), wx_hash3(i + vec3f(1.0, 0.0, 0.0)), u.x),
                mix(wx_hash3(i + vec3f(0.0, 1.0, 0.0)), wx_hash3(i + vec3f(1.0, 1.0, 0.0)), u.x), u.y);
    let b = mix(mix(wx_hash3(i + vec3f(0.0, 0.0, 1.0)), wx_hash3(i + vec3f(1.0, 0.0, 1.0)), u.x),
                mix(wx_hash3(i + vec3f(0.0, 1.0, 1.0)), wx_hash3(i + vec3f(1.0, 1.0, 1.0)), u.x), u.y);
    return mix(a, b, u.z);
}

// Value fbm in [0, 1]; `fw` = pixel footprint in noise cells. Octaves finer than ~1.5 px fade to
// their mean so distant walls do not alias.
fn wx_fbm(p: vec3f, fw: f32, octaves: i32) -> f32 {
    var sum = 0.0;
    var amp = 0.5;
    var norm = 0.0;
    var q = p;
    var w = fw;
    for (var o = 0; o < octaves; o++) {
        let keep = 1.0 - smoothstep(0.35, 1.5, w);
        sum += amp * mix(0.5, wx_noise3(q), keep);
        norm += amp;
        amp *= 0.5;
        q = q * 2.07 + vec3f(19.1, -7.3, 11.7);
        w *= 2.07;
    }
    return sum / norm;
}

fn wx_luma(c: vec3f) -> f32 {
    return dot(c, vec3f(0.2126, 0.7152, 0.0722));
}

// Patch shape: widen fbm's narrow distribution (sd ~0.14 around 0.5) to roughly uniform 0..1.
fn wx_patch(v: f32) -> f32 {
    return smoothstep(0.19, 0.81, v);
}

// Height blend: a layer with amount `m` (0..1) covers texels whose height proxy `h` (0 = deepest
// joint, 1 = proud face) lies below it; `c` is the transition width.
fn wx_hblend(m: f32, h: f32, c: f32) -> f32 {
    return saturate((m * (1.0 + c) - h) / c);
}

// `masks` = vertex RGBA (edge, cavity, height gradient, streak source), valid when the material
// says so; `info` from `weather_vertex`; `tex_ao` = the material occlusion map texel; `ao` =
// material x screen-space occlusion; `fw_m` = pixel footprint in metres.
fn weather_shade(albedo: ptr<function, vec3f>, rough: ptr<function, f32>, n: ptr<function, vec3f>,
                 world: vec3f, n_geom: vec3f, masks: vec4f, info: vec4f, tex_ao: f32, ao: f32, fw_m: f32) {
    let w = weather_gpu.l;
    let has_masks = weather_masks();
    let base_h = max(world.y - info.x, 0.0);
    let below_top = max(info.y - world.y, 0.0);
    let steep = 1.0 - smoothstep(0.55, 0.8, abs(n_geom.y));
    let up = smoothstep(0.35, 0.9, n_geom.y);
    let sun = normalize(lighting.sun.xyz);
    // Faces turned away from the sun stay damp.
    let shaded = 1.0 - smoothstep(-0.05, 0.45, dot(n_geom, sun));
    var a = *albedo;
    var r = *rough;

    // Texel height proxy from the material's own maps: occlusion map x albedo darkness (joints are
    // occluded and darker than the stone faces).
    let ht = saturate(tex_ao) * (0.55 + 0.45 * smoothstep(0.02, 0.22, wx_luma(a)));
    // Vertex placement masks (low frequency) or their fallbacks without baked masks.
    let edge_v = select(0.0, saturate(masks.x), has_masks);
    let cav_v = select(saturate(1.0 - ao) * 0.8, saturate(masks.y), has_masks);
    let href = w[7].z;
    let bh = w[6].w;
    // Base gradient, 1 at the ground: baked B (falls to 0 at href) rescaled to the family height.
    let ground_d = select(base_h, (1.0 - saturate(masks.z)) * href, has_masks && masks.z > 0.0);
    let base_g = select(0.0, saturate(1.0 - ground_d / max(bh, 1e-3)), bh > 0.0 && (!has_masks || masks.z > 0.0));
    let fine = wx_noise3(world * 6.0 + vec3f(3.1, 7.7, -1.3));

    // 1. Per-instance tint: two identical pieces never match.
    if w[7].x > 0.0 || w[7].y > 0.0 {
        let h1 = fract(info.z * 7.31 + 0.13);
        let h2 = fract(info.z * 13.7 + 0.71);
        a *= (1.0 + w[7].x * (h1 - 0.5) * 2.0) * (vec3f(1.0) + w[7].y * (h2 - 0.5) * 2.0 * vec3f(1.0, 0.1, -1.0));
    }

    // 2. World-space macro variation at the family scale (2-6 m): gentle value, warm/cool, roughness.
    let ms = w[0].w;
    var vmac = 0.5;
    if ms > 0.0 {
        let p = world * ms;
        vmac = wx_patch(wx_fbm(p + vec3f(-7.0, 3.0, 19.0), fw_m * ms, 3));
        a *= 1.0 + w[0].x * (vmac - 0.5) * 2.0;
        if w[0].y > 0.0 {
            let hue = wx_patch(wx_fbm(p * 0.73 + vec3f(31.0, -11.0, 5.0), fw_m * ms * 0.73, 2));
            a *= vec3f(1.0) + w[0].y * (hue - 0.5) * 2.0 * vec3f(1.0, 0.15, -0.9);
        }
        if w[0].z > 0.0 {
            r += w[0].z * (vmac - 0.5) * 2.0;
        }
    }

    // 2b. Per-stone-block value variation (world-space coursed blocks with course-height variation,
    // gated on proud stone texels so mortar joints stay untouched and repeating texture tiles gain
    // distinct lighter/darker blocks without soft cloudy blotches).
    if w[8].x > 0.0 && w[8].y > 0.0 {
        let bs = w[8].y;
        let keep = 1.0 - smoothstep(0.30, 1.35, fw_m * bs);
        if keep > 0.0 {
            let wy = world.y * bs;
            let row_warp = wy + 0.18 * sin(wy * 1.7 + 0.6);
            let row = floor(row_warp);
            let fy = fract(row_warp);
            let stagger = wx_hash3(vec3f(row, 17.3, -5.1));
            let bw = 1.45 + 0.55 * wx_hash3(vec3f(row, 3.7, 11.2));
            // Horizontal coordinate along any vertical or curved wall face (continuous around towers).
            let hz = world.x * (-n_geom.z) + world.z * n_geom.x;
            let u_wall = select(world.x + world.z * 0.37, hz, steep > 0.2);
            let u_coord = u_wall * (bs / bw) + stagger * 4.3;
            let col = floor(u_coord);
            let fx = fract(u_coord);
            let depth_id = floor((world.x * n_geom.x + world.z * n_geom.z) * 0.5 + 0.5);
            let b_val = wx_hash3(vec3f(col * 1.13 + 7.0, row * 1.31 - 3.0, depth_id));
            let b_hue = wx_hash3(vec3f(col * 0.79 - 11.0, row * 1.73 + 5.0, depth_id + 13.0));
            // Soft transitions near block edges so world-space cells never cut harsh lines across a scanned stone.
            let ex = smoothstep(0.0, 0.16, fx) * smoothstep(0.0, 0.16, 1.0 - fx);
            let ey = smoothstep(0.0, 0.18, fy) * smoothstep(0.0, 0.18, 1.0 - fy);
            let proud = smoothstep(0.18, 0.65, ht);
            let blk_w = keep * proud * (0.35 + 0.65 * ex * ey);
            a *= 1.0 + w[8].x * (b_val - 0.5) * 2.0 * blk_w;
            a *= vec3f(1.0) + (w[8].x * 0.22) * (b_hue - 0.5) * 2.0 * blk_w * vec3f(0.8, 0.1, -0.9);
        }
    }

    // 3. Lichen: pale grey speckled crustose patches on exposed faces (not cavities), broken by
    // two-scale crust noise and confined to proud stone texels (never flat plaster or over joints).
    if w[1].x > 0.0 {
        let ls = w[1].z;
        let lv = wx_patch(wx_fbm(world * ls + vec3f(53.0, 17.0, -29.0), fw_m * ls, 3));
        let crust = wx_fbm(world * (ls * 3.4) + vec3f(-17.0, 23.0, 11.0), fw_m * ls * 3.4, 2);
        let speckle = wx_noise3(world * (ls * 9.5) + vec3f(7.0, -19.0, 23.0));
        let edge_lo = 1.0 - w[1].y;
        let colony = smoothstep(edge_lo, edge_lo + 0.24, lv * (0.68 + 0.54 * crust));
        let m = colony * (1.0 - cav_v * 0.85) * (0.42 + 0.58 * (1.0 - shaded));
        let proud = smoothstep(0.18, 0.70, ht);
        let raw_cover = w[1].x * wx_hblend(min(m, 0.85), 1.0 - ht, 0.34) * proud * (0.58 + 0.42 * speckle);
        let cover = min(saturate(raw_cover), 0.62);
        let lich_col = w[2].rgb * (0.76 + 0.34 * fine) * (0.78 + 0.30 * ht);
        a = mix(a, lich_col, cover);
        r = mix(r, max(r, 0.90), cover * 0.6);
    }

    // 4. Cavity dirt: joints everywhere a little, more where the vertex cavity mask says so.
    // Capping `m` below 1 keeps proud stone centres cleaner than the mortar joints.
    if w[2].w > 0.0 {
        let m = min(saturate(0.28 + 0.72 * cav_v) * (0.85 + 0.30 * (1.0 - vmac)), 0.85);
        let cover = saturate(w[2].w * wx_hblend(m, ht, 0.25));
        let dirty = mix(a, vec3f(wx_luma(a)), 0.42) * (w[3].rgb / max(wx_luma(w[3].rgb), 1e-3)) * 0.60;
        a = mix(a, dirty, cover);
        r = mix(r, min(r + 0.06, 1.0), cover);
    }

    // 5. Edge wear: pale chipped arrises (merlons, quoins, string-course edges), broken by texel
    // height and fine noise so it never reads as a smooth vertex gradient.
    if w[1].w > 0.0 && edge_v > 0.0 {
        let m = min(edge_v * (0.58 + 0.82 * fine), 0.94);
        let cover = saturate(w[1].w * wx_hblend(m, 1.0 - ht, 0.28));
        let pale = mix(a, vec3f(wx_luma(a)) * 1.56 + vec3f(0.035), 0.84);
        a = mix(a, pale, cover);
        r = mix(r, r * 0.80, cover);
        *n = normalize(mix(*n, n_geom, cover * 0.45));
    }

    // 6. Damp base band (0-2 m wall foot): darker, cooler damp stone with ragged top edge,
    // settling upward from the mortar joints and crevices.
    var damp = 0.0;
    if w[3].w > 0.0 && base_g > 0.0 {
        let jag = wx_fbm(vec3f(world.x, world.y * 0.35, world.z) * 0.75 + vec3f(3.0, 0.0, 7.0), fw_m * 0.75, 2);
        let foot = saturate(pow(base_g, 0.65) * (0.72 + 0.76 * jag));
        let m = min(foot * (0.40 + 0.60 * steep), 0.94);
        damp = wx_hblend(m, ht, 0.42);
        let damp_amt = saturate(w[3].w * (0.35 * foot + 0.65 * damp));
        a *= mix(vec3f(1.0), vec3f(0.42, 0.45, 0.41), damp_amt);
        r = mix(r, r * 0.74, damp_amt);
    }

    // 7. Moss on up-facing ledges, shaded damp walls, and the damp 0-2 m wall foot, growing
    // outward from mortar joints and crevices.
    if w[4].x > 0.0 {
        let foot_site = steep * pow(base_g, 0.75) * max(w[4].z, 0.82);
        let site = max(max(up * w[4].y, steep * shaded * w[4].z), foot_site);
        if site > 0.0 {
            let mscale = w[5].w;
            let mv = wx_patch(wx_fbm(world * mscale + vec3f(41.0, 7.0, -13.0), fw_m * mscale, 3));
            let wetness = max(max(cav_v, base_g * 1.35), up * 0.70);
            let edge_lo = 1.0 - w[4].w;
            let m = min(smoothstep(edge_lo, edge_lo + 0.22, mv * (0.48 + 0.64 * wetness)) * site, 0.92);
            let amt = saturate(w[4].x * wx_hblend(m, ht, 0.36));
            a = mix(a, w[5].rgb * (0.72 + 0.52 * fine), amt);
            r = mix(r, 0.92, amt);
            *n = normalize(mix(*n, n_geom, amt * 0.5));
        }
    }

    // 8a. Lighter lime/rain wash band under the parapet top (applied before rain streaks so dark
    // streaks cut cleanly through the washed upper masonry).
    if w[8].z > 0.0 && w[8].w > 0.0 && steep > 0.0 {
        let wjag = wx_fbm(vec3f(world.x, world.y * 0.35, world.z) * 0.65 + vec3f(-11.0, 4.0, 17.0), fw_m * 0.65, 2);
        let top_g = saturate(1.0 - below_top * w[8].w * (0.68 + 0.68 * wjag));
        if top_g > 0.0 {
            let proud = smoothstep(0.14, 0.66, ht);
            let wash_m = min(top_g * steep * (0.70 + 0.30 * (1.0 - shaded)), 0.92);
            let wash_amt = saturate(w[8].z * wx_hblend(wash_m, 1.0 - ht, 0.38) * proud);
            let washed = mix(a, vec3f(wx_luma(a)) * 1.34 + vec3f(0.022, 0.024, 0.026), 0.80);
            a = mix(a, washed, wash_amt);
            r = mix(r, min(r + 0.05, 1.0), wash_amt * 0.5);
        }
    }

    // 8b. Rain streaks on steep faces, running down (world -Y) from crenel gaps, waterspouts and
    // ledges (baked A) or, without masks, from the object's top and from cavities; columns of
    // noise-broken width, darker in low texels and cool/desaturated like real rainwater runoff.
    if w[6].x > 0.0 && steep > 0.0 {
        let k = w[6].z;
        let q = vec3f(world.x * k, world.y * k * 0.045, world.z * k);
        let col = wx_patch(wx_fbm(q + vec3f(5.0, 0.0, -3.0), fw_m * k, 3));
        let drip = wx_noise3(vec3f(world.x * k * 2.4, world.y * 0.22, world.z * k * 2.4) + vec3f(13.0, -5.0, 7.0));
        let wid = wx_noise3(vec3f(world.x * k * 0.45, world.y * 0.35, world.z * k * 0.45) + vec3f(-9.0, 2.0, 4.0));
        let src = select(max(exp(-below_top * w[6].y), cav_v * 0.55), saturate(masks.w), has_masks);
        // Combine narrow dark runnels with a softer runoff plume directly beneath strong A sources.
        let runnel = smoothstep(0.28 - 0.16 * wid, 0.68 - 0.16 * wid, col * (0.74 + 0.44 * drip));
        let plume = smoothstep(0.10, 0.72, col * 0.65 + 0.35 * drip) * src * 0.78;
        let m = saturate(max(runnel, plume)) * src * steep;
        let amt = saturate(w[6].x * m * (0.62 + 0.38 * (1.0 - ht)));
        let stain = mix(a, vec3f(wx_luma(a)), 0.42) * vec3f(0.40, 0.42, 0.44);
        a = mix(a, stain, amt);
        r = mix(r, min(r + 0.08, 1.0), amt);
    }

    *albedo = max(a, vec3f(0.0));
    *rough = clamp(r, 0.045, 1.0);
}

// Both weather entry points use the baseline skinning body. The unmasked one has no extra
// vertex input (and needs no dummy vertex buffer), regardless of previously drawn meshes.
@vertex fn vertex_weather_unmasked(obj: ObjectVertex,
    @location(7) pos: vec3f, @location(8) normal: vec3f, @location(9) uv: vec2f,
    @location(10) joints: vec4u, @location(11) weights: vec4f, @location(12) tangent: vec4f,
    @location(13) uv1: vec2f) -> Output {
    return vertex_weather(obj, pos, normal, uv, joints, weights, tangent, uv1, vec4f(0.0));
}

// All 16 attribute locations belong to the stock layout. Each part binds its own
// stream, so the part-local indexed draw (base vertex 0) addresses its RGBA directly.
@vertex fn vertex_weather_masked(obj: ObjectVertex, @builtin(vertex_index) vertex_id: u32,
    @location(7) pos: vec3f, @location(8) normal: vec3f, @location(9) uv: vec2f,
    @location(10) joints: vec4u, @location(11) weights: vec4f, @location(12) tangent: vec4f,
    @location(13) uv1: vec2f) -> Output {
    let masks = unpack4x8unorm(weather_mask_stream[vertex_id]);
    return vertex_weather(obj, pos, normal, uv, joints, weights, tangent, uv1, masks);
}

fn weather_model_surface(sf: ptr<function, SurfaceState>, in: Output,
    n_geom: vec3f, dpx: vec3f, dpy: vec3f, ao: f32, screen_ao: f32) {
    if weather_on() {
        // Pass locals rather than pointers to struct fields for Naga SPIR-V lowering.
        var a = (*sf).albedo;
        var r = (*sf).rough;
        var n = (*sf).n;
        weather_shade(&a, &r, &n, in.world, n_geom, in.masks, in.wx, ao, ao * screen_ao,
            max(length(dpx), length(dpy)));
        (*sf).albedo = a;
        (*sf).rough = r;
        (*sf).n = n;
        if surface.flags.x != 0u {
            apply_decals(sf, in.world, n_geom, in.p.xy, dpx, dpy, SURFACE_MODELS, 1.0);
        }
    } else {
        surface_shade(sf, in.world, n_geom, in.p.xy, dpx, dpy, SURFACE_MODELS, in.base_y,
            ao * screen_ao, 1.0);
    }
}
