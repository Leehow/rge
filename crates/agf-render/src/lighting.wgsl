const SHADOW_CASCADES: i32 = 4;
const SHADOW_RES: f32 = 2048.0;
const PCSS_BLOCKER_TAPS: i32 = 12;
const PCSS_FILTER_TAPS: i32 = 16;
const PCSS_MAX_SEARCH_TEXELS: f32 = 64.0;
struct LightingData {
    light_clip: array<mat4x4f, 4>,
    sun: vec4f,
    eye: vec4f,
    factors: vec4f,
    // View distance at which each cascade ends (bounded scenes: cascade 0 covers everything).
    splits: vec4f,
    // World-space size of one shadow texel per cascade (drives normal-offset bias & world-space PCSS).
    texel: vec4f,
    // World-space depth span (far - near, metres) per cascade orthographic frustum.
    depth_span: vec4f,
    // x = tan(sun_angular_diameter / 2) (0 = legacy 3x3 PCF), y = max_blocker_distance_m,
    // z = min_filter_texels, w = max_filter_texels.
    soft_params: vec4f,
    // x = far_terrain_shadows (0/1), y = far_max_dist_m, z = far_softness, w = cascade_blend.
    far_params: vec4f,
    // x = temporal frame index for IGN Vogel-disk rotation (0 when TAA off), yzw reserved.
    shadow_frame: vec4f,
    // Global four-season parameters (opt-in; all 0 when inactive):
    // season_a = [snow_cover, autumn_foliage, spring_bloom, ice_cover]
    // season_b = [snow_altitude_m, snow_slope_sharpness, leaf_tint_strength, active]
    season_a: vec4f,
    season_b: vec4f,
};
@group(LIGHT_GROUP) @binding(0) var<uniform> lighting:LightingData;
@group(LIGHT_GROUP) @binding(1) var shadow_texture:texture_depth_2d_array;
@group(LIGHT_GROUP) @binding(2) var shadow_sampler:sampler_comparison;

// Screen pixel coordinates set by `realism_begin` (or terrain shaders) for IGN Vogel-disk rotation;
// negative when unavailable (compute GI bake or water) so a world-space fallback is used.
var<private> shadow_frag_xy: vec2f = vec2f(-1.0, -1.0);
// Far-field heightfield terrain shadow factor set by `terrain_chunks.wgsl` (1.0 everywhere else).
var<private> far_shadow_factor: f32 = 1.0;

fn shadow_ign(world: vec3f) -> f32 {
    let frame = lighting.shadow_frame.x;
    if shadow_frag_xy.x >= 0.0 {
        // Interleaved Gradient Noise (Jimenez 2014) with temporal R2-like offset for TAA.
        let p = shadow_frag_xy + vec2f(5.588238 * frame, 5.588238 * frame);
        return fract(52.9829189 * fract(dot(p, vec2f(0.06711056, 0.00583715))));
    }
    let q = fract(world.xz * 17.31 + world.y * 9.17 + vec2f(frame * 0.61803399, frame * 0.38196601));
    return fract(52.9829189 * fract(dot(q, vec2f(0.06711056, 0.00583715))));
}

fn vogel_disk(i: i32, count: i32, phi0: f32) -> vec2f {
    let r = sqrt((f32(i) + 0.5) / f32(count));
    let theta = f32(i) * 2.39996323 + phi0;
    return vec2f(cos(theta), sin(theta)) * r;
}

fn shadow_cascade_legacy(world:vec3f, normal:vec3f, c:i32)->f32 {
    // Normal-offset bias scaled by the cascade texel size (fixed small bias for bounded scenes).
    let bias=select(0.005, lighting.texel[c]*1.6, lighting.texel[c]>0.0 && lighting.splits[c]<1e30);
    let clip=lighting.light_clip[c]*vec4f(world+normal*bias,1.);
    let ndc=clip.xyz/clip.w;
    let uv=ndc.xy*vec2f(0.5,-0.5)+vec2f(0.5);
    if any(uv<vec2f(0.))||any(uv>vec2f(1.))||ndc.z<0.||ndc.z>1.{return 1.;}
    // 3x3 taps of bilinear compare = smooth 4x4-texel PCF footprint, tent-weighted.
    var total=0.;
    var weight=0.;
    for(var y=-1;y<=1;y++){for(var x=-1;x<=1;x++){
        let w=select(1.,0.5,abs(x)+abs(y)==2);
        total+=w*textureSampleCompareLevel(shadow_texture,shadow_sampler,uv+vec2f(f32(x),f32(y))/SHADOW_RES,c,ndc.z);
        weight+=w;
    }}
    return total/weight;
}

// Physically based contact-hardening soft shadows (PCSS) with analytical receiver-plane depth bias
// (no screen-space derivatives, safe in compute shaders) and IGN-rotated Vogel-disk sampling.
fn shadow_cascade_pcss(world: vec3f, normal: vec3f, c: i32) -> f32 {
    let texel_w = max(lighting.texel[c], 1e-4);
    let depth_span = max(lighting.depth_span[c], 1e-3);
    let bias = select(max(0.005, texel_w * 1.2), texel_w * 1.35, lighting.splits[c] < 1e30);
    let clip = lighting.light_clip[c] * vec4f(world + normal * bias, 1.0);
    let ndc = clip.xyz / clip.w;
    let uv = ndc.xy * vec2f(0.5, -0.5) + vec2f(0.5);
    if any(uv < vec2f(0.0)) || any(uv > vec2f(1.0)) || ndc.z < 0.0 || ndc.z > 1.0 {
        return 1.0;
    }

    // Analytical receiver-plane depth gradient d(ndc.z)/d(uv) from `light_clip[c]` and `normal`.
    let m = lighting.light_clip[c];
    let r0 = vec3f(m[0][0], m[1][0], m[2][0]);
    let r1 = vec3f(m[0][1], m[1][1], m[2][1]);
    let r0_sq = max(dot(r0, r0), 1e-12);
    let r1_sq = max(dot(r1, r1), 1e-12);
    let nz = dot(normal, lighting.sun.xyz);
    let inv_nz_span = 1.0 / (max(nz, 0.2) * depth_span);
    let dz_duv = vec2f(
        2.0 * dot(normal, r0) / r0_sq,
        -2.0 * dot(normal, r1) / r1_sq,
    ) * inv_nz_span;

    let tan_half_sun = lighting.soft_params.x;
    let min_tex = lighting.soft_params.z;
    let max_tex = lighting.soft_params.w;
    // Orthographic clip axes carry the separate UV-per-metre scales: bounded maps may
    // be rectangular in light space even though their depth textures are square.
    let texels_per_m = 0.5 * SHADOW_RES * sqrt(vec2f(r0_sq, r1_sq));

    // 1. Blocker search over the sun cone for blockers up to `max_blocker_distance_m`.
    // The distance sizes the search footprint; it is not a cutoff for hard shadow casters.
    let search_world = lighting.soft_params.y * tan_half_sun;
    let search_texels = clamp(search_world * texels_per_m, vec2f(2.0), vec2f(PCSS_MAX_SEARCH_TEXELS));
    let search_uv = search_texels / SHADOW_RES;
    let search_m = search_texels / texels_per_m;
    let max_dz_search = (2.0 * max(search_m.x, search_m.y) + texel_w) / depth_span;
    let blocker_eps = max(texel_w * 0.5 / depth_span, 1e-4);

    let phi0 = shadow_ign(world) * 6.28318531;
    var blocker_dz_sum = 0.0;
    var blockers = 0;
    let max_coord = vec2i(i32(SHADOW_RES) - 1);
    for (var i = 0; i < PCSS_BLOCKER_TAPS; i++) {
        // Always sample the centre ray: a narrow blocker can fit entirely inside
        // the hole left by all nonzero-radius taps, especially for broad searches.
        var duv = vec2f(0.0);
        if i > 0 {
            duv = vogel_disk(i - 1, PCSS_BLOCKER_TAPS - 1, phi0) * search_uv;
        }
        let tc = vec2i(floor((uv + duv) * SHADOW_RES));
        if any(tc < vec2i(0)) || any(tc > max_coord) {
            continue;
        }
        let z_tap = textureLoad(shadow_texture, tc, c, 0);
        // A textureLoad is at a texel centre, not at the requested continuous UV.
        let tap_duv = (vec2f(tc) + 0.5) / SHADOW_RES - uv;
        let dz = clamp(dot(dz_duv, tap_duv), -max_dz_search, max_dz_search);
        let z_rec = clamp(ndc.z + dz, 0.0, 1.0);
        if z_tap < z_rec - blocker_eps {
            blocker_dz_sum += z_rec - z_tap;
            blockers += 1;
        }
    }
    if blockers == 0 {
        return 1.0;
    }

    // 2. World-space penumbra radius = avg(blocker_receiver_distance) * tan(sun_angular_diameter / 2).
    let avg_blocker_dist_m = (blocker_dz_sum / f32(blockers)) * depth_span;
    let penumbra_world = avg_blocker_dist_m * tan_half_sun;
    let filter_texels = clamp(penumbra_world * texels_per_m, vec2f(min_tex), vec2f(max_tex));
    let filter_uv = filter_texels / SHADOW_RES;
    let filter_m = filter_texels / texels_per_m;
    let max_dz_filter = 2.0 * max(filter_m.x, filter_m.y) / depth_span;

    // 3. Variable-radius PCF on an offset Vogel disk using hardware bilinear depth comparison.
    let phi1 = phi0 + 1.1999816;
    var sum = 0.0;
    for (var i = 0; i < PCSS_FILTER_TAPS; i++) {
        let duv = vogel_disk(i, PCSS_FILTER_TAPS, phi1) * filter_uv;
        let dz = clamp(dot(dz_duv, duv), -max_dz_filter, max_dz_filter);
        let z_cmp = clamp(ndc.z + dz, 0.0, 1.0);
        sum += textureSampleCompareLevel(shadow_texture, shadow_sampler, uv + duv, c, z_cmp);
    }
    return sum / f32(PCSS_FILTER_TAPS);
}

fn shadow_cascade(world: vec3f, normal: vec3f, c: i32) -> f32 {
    if lighting.soft_params.x <= 0.0 || realism_pass() == REALISM_PASS_GI_BAKE {
        return shadow_cascade_legacy(world, normal, c);
    }
    return shadow_cascade_pcss(world, normal, c);
}

// Sun visibility: cascaded shadow maps times the volumetric cloud layer's shadow map (exactly the
// cascade term when the cloud shadow is off).
fn shadow_at(world:vec3f,normal:vec3f)->f32 {
    let s=cascade_shadow_at(world,normal);
    if dynamic_lights.cloud_shadow[0].w<0.5 {return s;}
    return s*cloud_shadow_at(world);
}

// Transmittance toward the sun through the cloud layer (clouds.rs shadow map, world XZ around the
// camera at the layer bottom; points above the layer are unshadowed).
fn cloud_shadow_at(world:vec3f)->f32 {
    let p0=dynamic_lights.cloud_shadow[0];
    let p1=dynamic_lights.cloud_shadow[1];
    let sun=lighting.sun.xyz;
    if world.y>=p1.y || sun.y<=0.02 {return 1.;}
    let y=min(world.y,p1.x);
    let q=world.xz+sun.xz*((p1.x-y)/sun.y);
    let uv=(q-p0.xy)*p0.z;
    if any(uv<vec2f(0.))||any(uv>vec2f(1.)) {return 1.;}
    let t=textureSampleLevel(cloud_shadow_tex,env_sampler,uv,0.).r;
    // Inside the layer only the part above still shadows: T^(fraction of the column above).
    let above=1.-saturate((world.y-p1.x)/max(p1.y-p1.x,1.));
    return pow(max(t,1e-4),above);
}

fn cloud_vis_at(world:vec3f)->f32 {
    if dynamic_lights.cloud_shadow[0].w<0.5 {return 1.;}
    return cloud_shadow_at(world);
}

// Keep the legacy PCF arithmetic and literal far fade for default-OFF worlds.
fn cascade_shadow_at_legacy(world:vec3f,normal:vec3f)->f32 {
    if lighting.factors.y<0.5{return 1.;}
    let d=select(0.,length(world-lighting.eye.xyz),lighting.eye.w>0.5);
    var c=0;
    for(var i=0;i<SHADOW_CASCADES-1;i++){ if d>lighting.splits[c] {c+=1;} }
    if d>lighting.splits[SHADOW_CASCADES-1] && lighting.splits[0]<1e30 {return 1.;}
    var s=shadow_cascade_legacy(world,normal,c);
    // Blend into the next cascade over the last 12% of this one to hide the seam.
    let start=select(0.,lighting.splits[max(c-1,0)],c>0);
    let end=lighting.splits[c];
    let t=(d-start)/max(end-start,1e-3);
    if c<SHADOW_CASCADES-1 && end<1e30 && t>0.88 {
        s=mix(s,shadow_cascade_legacy(world,normal,c+1),(t-0.88)/0.12);
    }
    if c==SHADOW_CASCADES-1 && end<1e30 {s=mix(s,1.,smoothstep(0.85,1.,t));}
    return s;
}

fn cascade_shadow_at(world:vec3f,normal:vec3f)->f32 {
    // Far terrain shadows may also be explicitly enabled without PCSS.
    if lighting.soft_params.x <= 0.0 && lighting.far_params.x <= 0.5 {
        return cascade_shadow_at_legacy(world, normal);
    }
    if lighting.factors.y<0.5{return 1.;}
    let d=select(0.,length(world-lighting.eye.xyz),lighting.eye.w>0.5);
    var c=0;
    for(var i=0;i<SHADOW_CASCADES-1;i++){ if d>lighting.splits[c] {c+=1;} }
    if d>lighting.splits[SHADOW_CASCADES-1] && lighting.splits[0]<1e30 {return far_shadow_factor;}
    var s=shadow_cascade(world,normal,c);
    // Blend into the next cascade over the end of this one to hide the seam.
    let start=select(0.,lighting.splits[max(c-1,0)],c>0);
    let end=lighting.splits[c];
    let t=(d-start)/max(end-start,1e-3);
    if c<SHADOW_CASCADES-1 && end<1e30 {
        if lighting.soft_params.x <= 0.0 {
            if t>0.88 {
                s=mix(s,shadow_cascade(world,normal,c+1),(t-0.88)/0.12);
            }
        } else {
            let blend = lighting.far_params.w;
            let b0 = 1.0 - blend;
            if blend > 0.0 && t > b0 {
                let w = smoothstep(b0, 1.0, t);
                s = mix(s, shadow_cascade(world, normal, c + 1), w);
            }
        }
    }
    if c==SHADOW_CASCADES-1 && end<1e30 {s=mix(s,far_shadow_factor,smoothstep(0.85,1.,t));}
    return s;
}

struct VisibilityParams { origin_step_width:vec4f, height_reserved:vec4f };
@group(LIGHT_GROUP) @binding(3) var visibility_grid:texture_2d<u32>;
@group(LIGHT_GROUP) @binding(4) var<uniform> visibility:VisibilityParams;
fn visibility_at(world:vec3f)->f32 {
 let settings=visibility.origin_step_width;
 if settings.z==0.0 {return 1.0;}
 let cell=floor((world.xz-settings.xy)/settings.z);
 if any(cell<vec2f(0)) || cell.x>=settings.w || cell.y>=visibility.height_reserved.x {return 0.0;}
 let level=textureLoad(visibility_grid,vec2i(cell),0).r;
 return select(select(0.0,0.25,level==1u),1.0,level==2u);
}

struct GpuLight {
    pos_range: vec4f,
    color_intensity: vec4f,
    spot_dir_outer: vec4f,
    spot_inner_flags: vec4f,
};
struct DynamicLightsGpu {
    lights: array<GpuLight, 16>,
    sky_spec: vec4f,
    ground_hemi: vec4f,
    fog_color_density: vec4f,
    fog_params: vec4f,
    counts: vec4u,
    sun_color: vec4f,
    aerial: array<vec4f, 5>,
    // [0] = shadow map origin xz, 1 / extent, enabled; [1] = layer bottom, top (clouds.rs).
    cloud_shadow: array<vec4f, 2>,
    // Physically based atmosphere (atmosphere.rs `AtmosphereFrame::lighting_words`): [0..3] the
    // aerial-view volume's view-projection, [4] rgb = sun above the atmosphere (engine units),
    // w = on, [5] xyz = eye, w = volume max distance, [6] rgb = Rayleigh per m, w = sea level y,
    // [7] x = Mie extinction per m, y = Rayleigh / z = Mie scale height m, w = slices.
    atmos: array<vec4f, 8>,
};
@group(LIGHT_GROUP) @binding(5) var<uniform> dynamic_lights: DynamicLightsGpu;

// Realism core (ADR-018): half-res screen AO + contact shadows, sky IBL. All off by default;
// with every flag clear the factors below stay exactly 1 and the hemisphere path is unchanged.
@group(LIGHT_GROUP) @binding(6) var screen_ao_tex: texture_2d<f32>;
@group(LIGHT_GROUP) @binding(7) var env_cube: texture_cube<f32>;
@group(LIGHT_GROUP) @binding(8) var env_sampler: sampler;
@group(LIGHT_GROUP) @binding(9) var<uniform> realism: RealismGpu;
@group(LIGHT_GROUP) @binding(10) var<uniform> env_sh: array<vec4f, 9>;
// Volumetric cloud shadow map (1x1 white placeholder until a cloud layer casts shadows).
@group(LIGHT_GROUP) @binding(18) var cloud_shadow_tex: texture_2d<f32>;
// Aerial-view volume of the physically based atmosphere (atmosphere.wgsl `aerial_main`; log
// in-scattering per unit sun illuminance; 1x1x1 placeholder while the atmosphere is off).
@group(LIGHT_GROUP) @binding(19) var aerial_lut: texture_3d<f32>;

// x = screen-space ambient occlusion, y = contact shadow on the direct sun term. Set per
// fragment by `realism_begin`; stays 1 for shaders that never call it.
var<private> screen_ao: vec2f = vec2f(1.0, 1.0);
// Prepass curvature cavity (0 flat/convex .. 1 concave) for surface weathering (§8.3e); stays 0
// unless REALISM_CURVATURE_ON asks the GTAO pass for it (§8.3i).
var<private> screen_cavity: f32 = 0.0;
// Material surface extension: Lagarde specular occlusion on the environment specular.
var<private> spec_occlusion_on: bool = false;

// Specular occlusion from ambient occlusion and roughness (Lagarde & de Rousiers 2014).
fn specular_occlusion(nv: f32, ao: f32, rough: f32) -> f32 {
    return saturate(pow(nv + ao, exp2(-16.0 * rough - 1.0)) - 1.0 + ao);
}

// Irradiance probe cascades (ADR-021), resolved at half resolution in the GTAO pass:
// rgb = non-sky irradiance / pi (bounce + local lights), a = sky factor (visibility, or with
// sky IBL the bent-visibility ratio, up to 1.5). Upsampled per
// fragment by `realism_begin` (REALISM_GI_ON); (0, 0, 0, 1) leaves the sky term unchanged.
@group(LIGHT_GROUP) @binding(11) var gi_half_tex: texture_2d<f32>;
var<private> gi_term: vec4f = vec4f(0.0, 0.0, 0.0, 1.0);

fn realism_view_depth(world: vec3f) -> f32 {
    return dot(world - realism.origin.xyz, realism.forward.xyz);
}

// Depth-aware upsample of the half-res AO/contact texture at this fragment (works for the
// multisampled main pass: shading runs per pixel at the pixel centre).
fn realism_begin(frag: vec2f, world: vec3f) {
    shadow_frag_xy = frag;
    if (realism.flags.x | realism.flags.y) == 0u && !realism_bit(REALISM_GI_ON) && !realism_bit(REALISM_CURVATURE_ON) {
        return;
    }
    let z = realism_view_depth(world);
    let size = vec2i(realism.screen.zw);
    let h = (frag - vec2f(0.5)) * 0.5;
    let base = vec2i(floor(h));
    let f = h - floor(h);
    var acc = vec3f(0.0);
    var gacc = vec4f(0.0);
    var wsum = 0.0;
    for (var k = 0; k < 4; k++) {
        let o = vec2i(k & 1, k >> 1u);
        let q = clamp(base + o, vec2i(0), size - vec2i(1));
        let t = textureLoad(screen_ao_tex, q, 0);
        let bw = select(1.0 - f.x, f.x, o.x == 1) * select(1.0 - f.y, f.y, o.y == 1);
        let dw = max(1.0 - abs(t.z - z) / max(0.06 * z, 0.05), 0.0);
        let wk = bw * (dw + 1e-3);
        acc += t.xyw * wk;
        if realism_bit(REALISM_GI_ON) {
            gacc += textureLoad(gi_half_tex, q, 0) * wk;
        }
        wsum += wk;
    }
    let r = acc / max(wsum, 1e-6);
    if realism_bit(REALISM_GI_ON) {
        gi_term = gacc / max(wsum, 1e-6);
    }
    screen_ao = vec2f(
        select(1.0, r.x, realism.flags.x != 0u),
        select(1.0, r.y, realism.flags.y != 0u),
    );
    screen_cavity = select(0.0, saturate(r.z), realism_bit(REALISM_CURVATURE_ON));
}

// Cosine-convolved sky radiance (irradiance / pi) from the SH9 projection of the baked sky.
fn sky_irradiance(n: vec3f) -> vec3f {
    let x = n.x;
    let y = n.y;
    let z = n.z;
    var e = env_sh[0].rgb * 0.282095;
    e += env_sh[1].rgb * (0.488603 * y) + env_sh[2].rgb * (0.488603 * z) + env_sh[3].rgb * (0.488603 * x);
    e += env_sh[4].rgb * (1.092548 * x * y) + env_sh[5].rgb * (1.092548 * y * z);
    e += env_sh[6].rgb * (0.315392 * (3.0 * z * z - 1.0));
    e += env_sh[7].rgb * (1.092548 * x * z) + env_sh[8].rgb * (0.546274 * (x * x - y * y));
    return max(e, vec3f(0.0));
}

// Sky specular occlusion by the probes' sky visibility (realism.ibl.w = strength; 1 when off).
fn gi_specular_scale() -> f32 {
    if !realism_bit(REALISM_GI_ON) {
        return 1.0;
    }
    return mix(1.0, min(gi_term.a, 1.0), realism.ibl.w);
}

fn sky_ibl_enabled() -> bool {
    return realism.flags.z != 0u;
}

// Prefiltered sky radiance along `dir` for GGX roughness `rough`.
fn sky_specular(dir: vec3f, rough: f32) -> vec3f {
    return textureSampleLevel(env_cube, env_sampler, dir, rough * realism.ibl.z).rgb;
}

fn sun_radiance() -> vec3f {
    return select(vec3f(1.0), dynamic_lights.sun_color.rgb, dynamic_lights.counts.w != 0u);
}

fn view_dir(world: vec3f) -> vec3f {
    return normalize(lighting.eye.xyz - lighting.eye.w * world);
}

fn has_dynamic_ext() -> bool {
    return dynamic_lights.counts.x != 0u || dynamic_lights.counts.y != 0u || dynamic_lights.counts.z != 0u;
}

fn pbr_brdf(n: vec3f, v: vec3f, l: vec3f, base_color: vec3f, metal: f32, rough: f32) -> vec3f {
    let nl = max(dot(n, l), 0.0);
    if nl <= 0.0 {
        return vec3f(0.0);
    }
    let lv = l + v;
    let h = select(n, normalize(lv), dot(lv, lv) > 1e-6);
    let nv = max(dot(n, v), 0.001);
    let nh = max(dot(n, h), 0.0);
    let vh = max(dot(v, h), 0.0);
    let a2 = pow(rough, 4.0);
    let f0 = mix(vec3f(0.04), base_color, metal);
    let f = f0 + (vec3f(1.0) - f0) * pow(1.0 - vh, 5.0);
    let den = nh * nh * (a2 - 1.0) + 1.0;
    let dist = a2 / max(3.14159 * den * den, 0.000001);
    let k = (rough + 1.0) * (rough + 1.0) / 8.0;
    let geom = (nv / (nv * (1.0 - k) + k)) * (nl / (nl * (1.0 - k) + k));
    return nl * ((vec3f(1.0) - f) * (1.0 - metal) * base_color / 3.141593 + dist * geom * f / max(4.0 * nv * nl, 0.00001));
}

fn shade_pbr_ambient(
    n: vec3f,
    v: vec3f,
    base_color: vec3f,
    metal: f32,
    rough: f32,
    ao_material: f32,
) -> vec3f {
    let ao = ao_material * screen_ao.x;
    var ambient = base_color * lighting.factors.x * (1.0 - metal) * ao;
    if sky_ibl_enabled() {
        let f0 = mix(vec3f(0.04), base_color, metal);
        let nv = max(dot(n, v), 0.001);
        let f_env = f0 + (max(vec3f(1.0 - rough), f0) - f0) * pow(1.0 - nv, 5.0);
        let kd = (vec3f(1.0) - f_env) * (1.0 - metal);
        // Probe cascades (ADR-021): sky SH9 x sky visibility + bounce; identity when off.
        let irr = sky_irradiance(n) * realism.ibl.x * gi_term.a + gi_term.rgb;
        let spec_ao = select(ao, specular_occlusion(nv, ao, rough), spec_occlusion_on);
        let spec = sky_specular(reflect(-v, n), rough) * f_env * realism.ibl.y * spec_ao
            * gi_specular_scale();
        return ambient + irr * base_color * kd * ao + spec;
    }
    if dynamic_lights.counts.y != 0u {
        let hemi_t = n.y * 0.5 + 0.5;
        let hemi_sky = mix(dynamic_lights.ground_hemi.rgb, dynamic_lights.sky_spec.rgb, hemi_t);
        let hemi_irr = hemi_sky * gi_term.a + gi_term.rgb;
        let f0 = mix(vec3f(0.04), base_color, metal);
        let nv = max(dot(n, v), 0.001);
        let f_env = f0 + (max(vec3f(1.0 - rough), f0) - f0) * pow(1.0 - nv, 5.0);
        let kd = (vec3f(1.0) - f_env) * (1.0 - metal);
        let refl = reflect(-v, n);
        let env_col = mix(
            dynamic_lights.ground_hemi.rgb,
            dynamic_lights.sky_spec.rgb,
            smoothstep(-0.2, 0.5, refl.y),
        );
        let env_avg = 0.5 * (dynamic_lights.ground_hemi.rgb + dynamic_lights.sky_spec.rgb);
        let spec_ao = select(ao, specular_occlusion(nv, ao, rough), spec_occlusion_on);
        let spec_env = mix(env_col, env_avg, rough * rough)
            * f_env
            * dynamic_lights.sky_spec.w
            * (1.0 - 0.5 * rough)
            * spec_ao
            * gi_specular_scale();
        ambient = (ambient + hemi_irr * base_color * kd * ao) + spec_env;
    }
    return ambient;
}

fn shade_dynamic_lights(
    world: vec3f,
    n: vec3f,
    v: vec3f,
    base_color: vec3f,
    metal: f32,
    rough: f32,
) -> vec3f {
    let count = min(dynamic_lights.counts.x, 16u);
    if count == 0u {
        return vec3f(0.0);
    }
    var accum = vec3f(0.0);
    for (var i = 0u; i < count; i++) {
        let lt = dynamic_lights.lights[i];
        // Fog-of-war security: never allow lights inside unexplored/non-visible cells to leak.
        if visibility_at(lt.pos_range.xyz) <= 0.5 {
            continue;
        }
        let to_light = lt.pos_range.xyz - world;
        let dist2 = dot(to_light, to_light);
        let range = max(lt.pos_range.w, 0.001);
        let range2 = range * range;
        if dist2 >= range2 {
            continue;
        }
        let dist = sqrt(max(dist2, 1e-6));
        let l = to_light / dist;
        // UE5 windowed inverse-square attenuation
        let ratio = dist2 / range2;
        let window = saturate(1.0 - ratio * ratio);
        let atten = (window * window) / (dist2 + 1.0);
        // Spotlight cone attenuation (spot_cos_outer <= -0.99 => omnidirectional)
        var spot = 1.0;
        let cos_outer = lt.spot_dir_outer.w;
        if cos_outer > -0.99 {
            let cos_inner = max(lt.spot_inner_flags.x, cos_outer + 0.0001);
            let cos_theta = dot(-l, lt.spot_dir_outer.xyz);
            spot = smoothstep(cos_outer, cos_inner, cos_theta);
        }
        if spot <= 0.0 {
            continue;
        }
        let radiance = lt.color_intensity.rgb * (lt.color_intensity.w * atten * spot);
        accum += radiance * pbr_brdf(n, v, l, base_color, metal, rough);
    }
    return accum;
}

fn shade_pbr(
    world: vec3f,
    n: vec3f,
    base_color: vec3f,
    metal: f32,
    rough: f32,
    ao: f32,
    emission: vec3f,
) -> vec3f {
    let v = view_dir(world);
    if gi_capture_on {
        gi_capture_albedo = base_color;
    }
    let sun_vis = lighting.sun.w * shadow_at(world, n) * screen_ao.y;
    let sun_direct = sun_vis * sun_radiance() * pbr_brdf(n, v, lighting.sun.xyz, base_color, metal, rough);
    let amb = shade_pbr_ambient(n, v, base_color, metal, rough, ao);
    let dyn_lit = shade_dynamic_lights(world, n, v, base_color, metal, rough);
    return emission + amb + sun_direct + dyn_lit;
}

fn apply_atmosphere(color: vec3f, world: vec3f) -> vec3f {
    let fogged = apply_height_fog(color, world);
    if atmosphere_lut_on() {
        return apply_aerial_lut(fogged, world);
    }
    return apply_aerial_perspective(fogged, world);
}

fn atmosphere_lut_on() -> bool {
    return dynamic_lights.counts.w != 0u && dynamic_lights.atmos[4].w > 0.5;
}

// Aerial perspective from the physically based atmosphere (docs/08 §8.3o, Hillaire 2020): the
// in-scattering comes from the aerial-view volume (froxels of the camera frustum, linear in
// distance, log space, first slice faded to zero at the eye as in Bevy), the per-channel
// transmittance of the segment in closed form through the same Rayleigh + Mie medium.
fn apply_aerial_lut(color: vec3f, world: vec3f) -> vec3f {
    let a = dynamic_lights.atmos;
    let eye = a[5].xyz;
    let t = length(world - eye);
    if t <= 1e-3 {
        return color;
    }
    let t_max = a[5].w;
    let slices = a[7].w;
    let clip = mat4x4f(a[0], a[1], a[2], a[3]) * vec4f(world, 1.0);
    let ndc = clip.xy / max(clip.w, 1e-6);
    let uv = vec2f(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    let wz = saturate(t / t_max - 0.5 / slices);
    let s = textureSampleLevel(aerial_lut, env_sampler, vec3f(uv, wz), 0.0).rgb;
    let inscatter = exp(s) * saturate(t * slices / t_max) * a[4].rgb;
    let sea = a[6].w;
    let od = a[6].rgb * aerial_path(t, eye.y, world.y, a[7].y, sea)
        + vec3f(a[7].x * aerial_path(t, eye.y, world.y, a[7].z, sea));
    return color * exp(-od) + inscatter;
}

// Density-weighted length of a straight segment of length `len` from height y0 to y1 through
// exp(-(y - ref) / h): len * rho(y0) * (1 - exp(-dy)) / dy with dy = (y1 - y0) / h.
fn aerial_path(len: f32, y0: f32, y1: f32, h: f32, ref_h: f32) -> f32 {
    let rho0 = exp(-clamp((y0 - ref_h) / h, -20.0, 40.0));
    let dy = clamp((y1 - y0) / h, -20.0, 40.0);
    let k = select((1.0 - exp(-dy)) / dy, 1.0 - 0.5 * dy, abs(dy) < 1e-3);
    return len * rho0 * k;
}

// Aerial perspective (lighting.rs `AerialPerspective`); exact no-op when disabled.
fn apply_aerial_perspective(color: vec3f, world: vec3f) -> vec3f {
    let a0 = dynamic_lights.aerial[0];
    if dynamic_lights.counts.w == 0u || a0.w < 0.5 {
        return color;
    }
    let a1 = dynamic_lights.aerial[1];
    let a2 = dynamic_lights.aerial[2];
    let a3 = dynamic_lights.aerial[3];
    let start = dynamic_lights.aerial[4].x;
    let eye = select(world + vec3f(0.0, 0.0, 1.0), lighting.eye.xyz, lighting.eye.w > 0.5);
    let full = length(world - eye);
    let len = full - start;
    if len <= 0.0 {
        return color;
    }
    let y0 = mix(world.y, eye.y, len / max(full, 1e-4));
    let od_r = a0.xyz * aerial_path(len, y0, world.y, a1.z, a2.w);
    let od_m = vec3f(a1.x * aerial_path(len, y0, world.y, a1.w, a2.w));
    let od = od_r + od_m;
    let t = exp(-od);
    let ray = (world - eye) / max(full, 1e-4);
    let g = a1.y;
    let denom = max(1.0 + g * g - 2.0 * g * dot(ray, lighting.sun.xyz), 1e-4);
    // Henyey-Greenstein normalised so an isotropic phase is 1.
    let hg = (1.0 - g * g) / (denom * sqrt(denom));
    let mie_in = a3.rgb + sun_radiance() * a3.w * hg;
    let inscatter = (od_r * a2.rgb + od_m * mie_in) / max(od, vec3f(1e-8));
    return color * t + inscatter * (1.0 - t);
}

fn apply_height_fog(color: vec3f, world: vec3f) -> vec3f {
    let density = dynamic_lights.fog_color_density.w;
    if dynamic_lights.counts.z == 0u || density <= 0.0 {
        return color;
    }
    let dist = select(length(world), length(lighting.eye.xyz - world), lighting.eye.w > 0.5);
    let eff_dist = max(dist - dynamic_lights.fog_params.y, 0.0);
    let height_falloff = max(dynamic_lights.fog_params.x, 0.0);
    let height_att = exp(-max(world.y, 0.0) * height_falloff);
    let fog_amount = 1.0 - exp(-eff_dist * density * height_att);
    // Forward (Mie-like) in-scattering: haze toward the sun takes the sun's colour.
    let ray = normalize(world - lighting.eye.xyz);
    let toward_sun = pow(max(dot(ray, lighting.sun.xyz), 0.0), 8.0);
    var fog_col = dynamic_lights.fog_color_density.rgb
        + sun_radiance() * dynamic_lights.sun_color.w * toward_sun;
    if atmosphere_lut_on() && sky_ibl_enabled() {
        // Haze lit by the same atmosphere (docs/08 §8.3o): the isotropic share of the sky and
        // ground radiance (SH9 of the sky baked from the sky-view LUT) plus the sun at the
        // camera through a Henyey-Greenstein forward lobe (g = 0.6).
        let amb = 0.5 * (sky_irradiance(vec3f(0.0, 1.0, 0.0)) + sky_irradiance(vec3f(0.0, -1.0, 0.0)));
        let nu = dot(ray, lighting.sun.xyz);
        let g = 0.6;
        let hg = (1.0 - g * g) / (4.0 * 3.14159265 * pow(1.0 + g * g - 2.0 * g * nu, 1.5));
        fog_col = amb + sun_radiance() * lighting.sun.w * hg;
    }
    return mix(color, fog_col, saturate(fog_amount));
}

/// Sun light transmitted through thin foliage (leaf cards): strongest when looking toward the sun
/// through the canopy, plus a soft wrap so the shadowed side is not black.
fn foliage_transmission(world: vec3f, n: vec3f, albedo: vec3f) -> vec3f {
    let v = view_dir(world);
    let l = lighting.sun.xyz;
    // Leaves transmit and scatter light through the canopy: a shadowed card still passes a
    // share of the sun (multiple leaf layers ~ 25 %), so canopy self-shadow never goes black
    // (docs/08 §8.3l). Cloud shadow still applies in full.
    let vis = lighting.sun.w * mix(0.25, 1.0, cascade_shadow_at(world, n)) * cloud_vis_at(world);
    let back = pow(saturate(dot(-v, l)), 4.0) * 0.9;
    let wrap = saturate((dot(-n, l) + 0.4) / 1.4) * 0.25;
    let tint = albedo * vec3f(1.05, 1.0, 0.55);
    return tint * sun_radiance() * vis * (back + wrap) / 3.141593;
}

/// Thin-surface transmission (membranes, ears, petals): sun light arriving on the back face
/// passes through with a soft wrap and a forward lobe when looking toward the sun, attenuated by
/// thickness and tinted by `tint`. `strength` already includes the material mask.
fn thin_transmission(world: vec3f, n: vec3f, albedo: vec3f, tint: vec3f, strength: f32, thickness: f32) -> vec3f {
    let v = view_dir(world);
    let l = lighting.sun.xyz;
    let vis = lighting.sun.w * shadow_at(world, -n);
    let wrap = saturate((dot(-n, l) + 0.3) / 1.3);
    let forward = pow(saturate(dot(-v, l)), 6.0) * 1.6;
    let atten = exp(-thickness * 4.0);
    return albedo * tint * sun_radiance() * vis * (wrap * 0.6 + forward) * atten * strength / 3.141593;
}

/// Glossy coat over the shaded colour (eyes, teeth, wet skin): a low-roughness dielectric
/// specular lobe for the sun and the environment, energy taken from the base by its Fresnel.
fn gloss_coat(base: vec3f, world: vec3f, n: vec3f, strength: f32, rough: f32, ao: f32) -> vec3f {
    if strength <= 0.0 {
        return base;
    }
    let v = view_dir(world);
    let nv = max(dot(n, v), 0.001);
    let fc = 0.04 + 0.96 * pow(1.0 - nv, 5.0);
    let sun_vis = lighting.sun.w * shadow_at(world, n) * screen_ao.y;
    let sun = sun_vis * sun_radiance() * pbr_brdf(n, v, lighting.sun.xyz, vec3f(0.0), 0.0, rough);
    var env: vec3f;
    if sky_ibl_enabled() {
        env = sky_specular(reflect(-v, n), rough) * realism.ibl.y;
    } else {
        let refl = reflect(-v, n);
        env = mix(dynamic_lights.ground_hemi.rgb, dynamic_lights.sky_spec.rgb, smoothstep(-0.2, 0.5, refl.y));
    }
    let coat = sun + env * fc * specular_occlusion(nv, ao * screen_ao.x, rough);
    return base * (1.0 - strength * fc) + coat * strength;
}


// W-1 ambient sampler; all bound textures use repeat/linear and the same seed.
struct AmbientWind {
    dir_speed_alt: vec4f,
    gust_turb: vec4f,
    offsets: vec4f,
    previous_offsets: vec4f,
};
struct AmbientWindSample {
    velocity: vec3f,
    gust: f32,
    gust_tile: f32,
    steady_speed: f32,
    turbulence: vec3f,
};
fn ambient_wind_at(
    field: AmbientWind, tile: texture_2d<f32>, filtering: sampler, p: vec3f, phase: vec4f,
) -> AmbientWindSample {
    let g = textureSampleLevel(tile, filtering, p.xz / 64.0 - phase.xy, 0.0).r;
    let t = textureSampleLevel(tile, filtering, p.xz / 16.0 - phase.zw, 0.0);
    let altitude = 1.0 + clamp(field.dir_speed_alt.w * max(p.y, 0.0), 0.0, 3.0);
    let speed = field.dir_speed_alt.z;
    let gust = clamp(g * field.gust_turb.x, 0.0, 4.0);
    let turb = (t.gab - vec3f(0.5)) * vec3f(2.0, 0.8, 2.0)
        * (field.gust_turb.y * (0.5 + speed * 0.25) * altitude);
    let steady = speed * altitude;
    let dir = field.dir_speed_alt.xy;
    return AmbientWindSample(vec3f(dir.x, 0.0, dir.y) * steady * (1.0 + gust) + turb,
                             gust, g, steady, turb);
}

// ============================================================================
// Global Four-Season Shading (opt-in via lighting.season_b.w > 0.5; 0-cost no-op when OFF)
// ============================================================================

fn season_active() -> bool {
    return lighting.season_b.w > 0.5;
}

fn season_hash21(p: vec2f) -> f32 {
    let h = dot(p, vec2f(127.1, 311.7));
    return fract(sin(h) * 43758.5453);
}

fn season_vnoise2(p: vec2f) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = season_hash21(i);
    let b = season_hash21(i + vec2f(1.0, 0.0));
    let c = season_hash21(i + vec2f(0.0, 1.0));
    let d = season_hash21(i + vec2f(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

fn season_fbm2(p_in: vec2f) -> f32 {
    var p = p_in;
    var s = 0.0;
    var a = 0.5;
    let rot = mat2x2f(0.8, -0.6, 0.6, 0.8);
    for (var i = 0; i < 3; i++) {
        s += a * season_vnoise2(p);
        p = rot * p * 2.04 + vec2f(7.3, -11.9);
        a *= 0.5;
    }
    return s / 0.875;
}

fn season_alt_mask(world_y: f32) -> f32 {
    return smoothstep(lighting.season_b.x - 10.0, lighting.season_b.x + 18.0, world_y);
}

struct SeasonSurfOut {
    albedo: vec3f,
    rough: f32,
    n: vec3f,
    ao: f32,
};

struct SeasonLeafOut {
    albedo: vec3f,
    rough: f32,
};

// Winter roof, battlement, ledge, and boulder snow on opaque non-foliage models.
// Respects protected materials (cloth banners, flags, glass/transmission) and vertical walls.
fn season_shade_model_surface(
    world: vec3f,
    n_geom: vec3f,
    n_in: vec3f,
    albedo_in: vec3f,
    rough_in: f32,
    metal: f32,
    protect: f32,
) -> SeasonSurfOut {
    if !season_active() || protect >= 0.999 {
        return SeasonSurfOut(albedo_in, rough_in, n_in, 1.0);
    }
    let snow = lighting.season_a.x;
    if snow <= 0.001 {
        return SeasonSurfOut(albedo_in, rough_in, n_in, 1.0);
    }
    let alt = season_alt_mask(world.y);
    if alt <= 0.001 {
        return SeasonSurfOut(albedo_in, rough_in, n_in, 1.0);
    }
    let sharp = max(lighting.season_b.y, 0.1);
    let drift = season_fbm2(world.xz * 0.14 + vec2f(world.y * 0.07, -world.y * 0.05));
    let fine = season_vnoise2(world.xz * 0.90 + vec2f(world.y * 0.35, -world.y * 0.25));
    // Pitched castle slate roofs (~30-55 deg, ny ~ 0.55-0.86) and ledges accumulate wind-drifted
    // snow cleanly while vertical stone masonry walls (ny < 0.35) stay exposed.
    let lo_ny = mix(0.48, 0.36, snow) + (drift - 0.5) * 0.24 + (fine - 0.5) * 0.08;
    let hi_ny = lo_ny + 0.34 / sharp;
    let up_mask = smoothstep(lo_ny, hi_ny, n_geom.y);
    let metal_atten = 1.0 - saturate(metal) * 0.65;
    let cover = saturate(up_mask * snow * alt * (1.0 - protect) * metal_atten);

    // Subtle cold winter frost chill on exposed stone surfaces so walls harmonize with snow roofs.
    let lum = dot(albedo_in, vec3f(0.2126, 0.7152, 0.0722));
    let cold_stone = mix(albedo_in, vec3f(lum) * vec3f(0.88, 0.93, 1.03), snow * alt * 0.16 * (1.0 - cover));
    // Natural wind-packed snow (linear ~0.68-0.87): cool blue-white in drift hollows, crisp white on ridges.
    let snow_rgb = mix(vec3f(0.66, 0.74, 0.84), vec3f(0.85, 0.89, 0.95), saturate(drift * 0.70 + fine * 0.30));
    return SeasonSurfOut(
        mix(cold_stone, snow_rgb, cover * 0.95),
        mix(rough_in, mix(0.44, 0.66, drift), cover),
        normalize(mix(n_in, n_geom, cover * 0.62)),
        1.0,
    );
}

// Dynamic seasonal canopy tinting for near foliage cards, tree impostors, and forest canopy shells.
fn season_shade_foliage(
    world: vec3f,
    n: vec3f,
    albedo_in: vec3f,
    rough_in: f32,
) -> SeasonLeafOut {
    if !season_active() {
        return SeasonLeafOut(albedo_in, rough_in);
    }
    let snow = lighting.season_a.x;
    let autumn = saturate(lighting.season_a.y * lighting.season_b.z);
    let spring = saturate(lighting.season_a.z * lighting.season_b.z);
    if snow <= 0.001 && autumn <= 0.001 && spring <= 0.001 {
        return SeasonLeafOut(albedo_in, rough_in);
    }
    let col = albedo_in;
    let lum = dot(col, vec3f(0.2126, 0.7152, 0.0722));
    // Smooth low-frequency spatial variation (~12-16 m scale) gives every tree its own natural
    // autumn hue or spring blossom density without hard grid-cell seams across wide crowns.
    let v_tree = season_vnoise2(world.xz * 0.075 + vec2f(3.1, -5.7));
    let v_tree2 = season_vnoise2(world.xz * 0.085 + vec2f(17.3, 41.9));
    let patch_n = season_vnoise2(world.xz * 0.32 + vec2f(world.y * 0.22, -world.y * 0.15));
    // Distinguish living foliage from dark grey/brown trunk bark baked into impostor frames.
    let green_excess = col.g - max(col.r, col.b) * 0.82;
    let leaf_mask = smoothstep(-0.012, 0.045, green_excess) * smoothstep(0.010, 0.045, lum);
    let lum_scale = clamp(lum / 0.11, 0.42, 1.85);
    var out_col = col;
    var out_rough = rough_in;

    if spring > 0.001 {
        // Fresh vibrant young spring shoots + selective cherry/apple blossom crown accents.
        let fresh = vec3f(col.r * 0.84 + 0.010, col.g * 1.28 + 0.026, col.b * 0.72);
        out_col = mix(out_col, fresh, spring * leaf_mask * 0.68);
        let blossom_tree = smoothstep(0.56, 0.74, v_tree2);
        let tip_mask = smoothstep(0.06, 0.70, n.y) * smoothstep(0.28, 0.76, patch_n);
        let petal_col = mix(vec3f(0.76, 0.50, 0.60), vec3f(0.86, 0.76, 0.72), v_tree) * clamp(lum_scale, 0.65, 1.35);
        out_col = mix(out_col, petal_col, spring * blossom_tree * tip_mask * leaf_mask * 0.72);
    }

    if autumn > 0.001 {
        // Smooth per-grove / per-crown variation across crimson maple, burnt orange, gold, and russet.
        let hue_t = clamp((v_tree - 0.18) * 1.55 + (patch_n - 0.5) * 0.24, 0.0, 1.0);
        let crimson = vec3f(0.42, 0.048, 0.018);
        let orange = vec3f(0.54, 0.138, 0.020);
        let gold = vec3f(0.56, 0.305, 0.040);
        let russet = vec3f(0.32, 0.145, 0.036);
        var aut_pal = crimson;
        if hue_t < 0.32 {
            aut_pal = mix(crimson, orange, hue_t / 0.32);
        } else if hue_t < 0.68 {
            aut_pal = mix(orange, gold, (hue_t - 0.32) / 0.36);
        } else {
            aut_pal = mix(gold, russet, (hue_t - 0.68) / 0.32);
        }
        let autumn_rgb = aut_pal * lum_scale;
        out_col = mix(out_col, autumn_rgb, autumn * leaf_mask * 0.92);
    }

    if snow > 0.001 {
        let alt = season_alt_mask(world.y);
        // Cool dormant winter foliage tone + subtle frost rime + wind-drifted snow caps on upper crowns.
        let dormant = mix(vec3f(lum) * vec3f(0.58, 0.64, 0.74), out_col * vec3f(0.46, 0.54, 0.66), 0.38);
        out_col = mix(out_col, dormant, snow * alt * 0.80);
        let crown_drift = season_fbm2(world.xz * 0.24 + vec2f(world.y * 0.16, 3.7));
        let rime_rim = smoothstep(-0.10, 0.38, n.y + (crown_drift - 0.5) * 0.22) * snow * alt * 0.28;
        let crown_snow = smoothstep(0.14, 0.66, n.y + (crown_drift - 0.5) * 0.36) * snow * alt;
        let snow_col = mix(vec3f(0.66, 0.74, 0.84), vec3f(0.84, 0.89, 0.95), crown_drift);
        out_col = mix(out_col, snow_col, saturate(max(crown_snow * 0.88, rime_rim)));
        out_rough = mix(out_rough, 0.56, crown_snow * 0.70);
    }

    return SeasonLeafOut(out_col, out_rough);
}

// Seasonal terrain shading across meadows, roads, forest floors, and rocky slopes.
fn season_shade_terrain(
    world: vec3f,
    n_geom: vec3f,
    above_water: f32,
    grass_w: f32,
    road_w: f32,
    litter_w: f32,
    rock_w: f32,
    albedo_in: vec3f,
    rough_in: f32,
    n_in: vec3f,
    ao_in: f32,
) -> SeasonSurfOut {
    if !season_active() {
        return SeasonSurfOut(albedo_in, rough_in, n_in, ao_in);
    }
    let snow = lighting.season_a.x;
    let autumn = lighting.season_a.y;
    let spring = lighting.season_a.z;
    if snow <= 0.001 && autumn <= 0.001 && spring <= 0.001 {
        return SeasonSurfOut(albedo_in, rough_in, n_in, ao_in);
    }
    // Keep submerged riverbeds & underwater gravel natural beneath water/ice.
    let dry_land = smoothstep(-0.08, 0.16, above_water);
    if dry_land <= 0.001 {
        return SeasonSurfOut(albedo_in, rough_in, n_in, ao_in);
    }
    let slope_open = smoothstep(0.62, 0.86, n_geom.y);
    let meadow_mask = saturate(grass_w) * slope_open * (1.0 - saturate(rock_w)) * dry_land;
    let floor_mask = saturate(litter_w) * slope_open * (1.0 - saturate(rock_w)) * dry_land;
    var out_albedo = albedo_in;
    var out_rough = rough_in;
    var out_n = n_in;
    var out_ao = ao_in;

    if spring > 0.001 {
        let vivid = out_albedo * vec3f(0.84, 1.25, 0.78) + vec3f(0.006, 0.022, 0.003);
        out_albedo = mix(out_albedo, vivid, spring * saturate(meadow_mask + floor_mask * 0.55) * 0.62);
        // Subtle distance-faded meadow wildflower clusters (buttercup, daisy, lavender).
        let dist = select(0.0, length(world - lighting.eye.xyz), lighting.eye.w > 0.5);
        let flower_fade = 1.0 - smoothstep(45.0, 175.0, dist);
        if meadow_mask * flower_fade > 0.02 {
            let patch_w = smoothstep(0.52, 0.78, season_fbm2(world.xz * 0.085 + vec2f(11.2, -4.7)));
            let fcell = floor(world.xz * 2.6);
            let fseed = season_hash21(fcell);
            let fsub = fract(world.xz * 2.6) - vec2f(0.5);
            let dot_m = (1.0 - smoothstep(0.10, 0.34, length(fsub))) * step(0.76, fseed);
            var flower_c = vec3f(0.84, 0.66, 0.07);
            if fseed > 0.91 {
                flower_c = vec3f(0.88, 0.85, 0.78);
            } else if fseed > 0.84 {
                flower_c = vec3f(0.68, 0.44, 0.76);
            }
            out_albedo = mix(out_albedo, flower_c, dot_m * patch_w * meadow_mask * spring * flower_fade * 0.65);
        }
    }

    if autumn > 0.001 {
        let lum = dot(out_albedo, vec3f(0.2126, 0.7152, 0.0722));
        let patch_m = season_fbm2(world.xz * 0.065 + vec2f(-7.1, 4.3));
        let leaf_p = season_fbm2(world.xz * 0.22 + vec2f(13.7, -9.2));
        let lum_k = clamp(lum / 0.13, 0.48, 1.65);
        // Warm golden-ochre meadow turf.
        let ochre = mix(vec3f(0.26, 0.18, 0.055), vec3f(0.36, 0.24, 0.070), patch_m) * lum_k;
        out_albedo = mix(out_albedo, ochre, autumn * meadow_mask * 0.76);
        // Reddish-amber fallen leaf litter carpeting forest floors and meadow verges.
        let litter_cov = saturate(floor_mask * 0.95 + meadow_mask * smoothstep(0.46, 0.78, leaf_p) * 0.52);
        let fallen = mix(vec3f(0.30, 0.090, 0.025), vec3f(0.42, 0.195, 0.042), leaf_p) * clamp(lum_k, 0.55, 1.45);
        out_albedo = mix(out_albedo, fallen, autumn * litter_cov * 0.78);
    }

    if snow > 0.001 {
        let alt = season_alt_mask(world.y);
        if alt > 0.001 {
            let sharp = max(lighting.season_b.y, 0.1);
            let macro_drift = season_fbm2(world.xz * 0.042 + vec2f(world.y * 0.08 - 5.3, -world.y * 0.06 + 9.1));
            let mid_drift = season_fbm2(world.xz * 0.22 + vec2f(-world.y * 0.14 + 3.7, world.y * 0.11 - 8.2));
            // Steep cliffs (ny < ~0.68) and bedrock strata shed snow cleanly without vertical streaking.
            let lo_ny = mix(0.76, 0.68, snow) + (macro_drift - 0.5) * 0.14 + (mid_drift - 0.5) * 0.08;
            let hi_ny = lo_ny + 0.20 / sharp;
            let slope_snow = smoothstep(lo_ny, hi_ny, n_geom.y) * (1.0 - saturate(rock_w) * 0.55);
            // Cobblestone lanes stay partially tracked so roads read naturally through drifts.
            let road_cut = 1.0 - saturate(road_w) * (0.42 + 0.34 * smoothstep(0.34, 0.74, mid_drift));
            let cover = saturate(slope_snow * snow * alt * dry_land * road_cut);
            let lum = dot(out_albedo, vec3f(0.2126, 0.7152, 0.0722));
            let cold_exposed = mix(out_albedo, vec3f(lum) * vec3f(0.86, 0.92, 1.04), snow * alt * 0.24 * (1.0 - cover));
            let snow_rgb = mix(vec3f(0.64, 0.73, 0.85), vec3f(0.84, 0.88, 0.94), saturate(macro_drift * 0.55 + mid_drift * 0.45));
            out_albedo = mix(cold_exposed, snow_rgb, cover * 0.96);
            out_rough = mix(out_rough, mix(0.46, 0.68, mid_drift), cover);
            out_ao = mix(out_ao, max(out_ao, 0.76), cover * 0.50);
            // Subtle wind-sculpted sastrugi normal ripples across snowfields.
            if cover > 0.05 {
                let eps = 0.25;
                let h0 = season_vnoise2(world.xz * 0.28);
                let hx = season_vnoise2((world.xz + vec2f(eps, 0.0)) * 0.28);
                let hz = season_vnoise2((world.xz + vec2f(0.0, eps)) * 0.28);
                let drift_n = normalize(vec3f(n_geom.x + (h0 - hx) * 0.42, n_geom.y, n_geom.z + (h0 - hz) * 0.42));
                out_n = normalize(mix(out_n, drift_n, cover * 0.68));
            }
        }
    }
    return SeasonSurfOut(out_albedo, out_rough, out_n, out_ao);
}

// Seasonal tinting for GPU-instanced meadow grass, reeds, barley, and wildflowers.
fn season_shade_grass(
    world: vec3f,
    h: f32,
    kind: f32,
    hue_var: f32,
    base_col_in: vec3f,
) -> vec3f {
    if !season_active() {
        return base_col_in;
    }
    var out_col = base_col_in;
    let snow = lighting.season_a.x;
    let autumn = lighting.season_a.y;
    let spring = lighting.season_a.z;
    if spring > 0.001 {
        if kind < 1.5 {
            let fresh = out_col * vec3f(0.82, 1.28, 0.76) + vec3f(0.008, 0.025, 0.004) * h;
            out_col = mix(out_col, fresh, spring * 0.70);
        } else if kind >= 2.5 {
            out_col = mix(out_col, out_col * vec3f(1.12, 1.10, 1.15), spring * 0.45);
        }
    }
    if autumn > 0.001 && kind < 2.5 {
        let root_a = vec3f(0.14, 0.095, 0.032);
        let tip_a = mix(vec3f(0.36, 0.22, 0.055), vec3f(0.44, 0.28, 0.075), hue_var);
        let aut_col = mix(root_a, tip_a, pow(h, 0.80));
        out_col = mix(out_col, aut_col, autumn * 0.86);
    }
    if snow > 0.001 {
        let alt = season_alt_mask(world.y);
        let frost_n = season_vnoise2(world.xz * 0.45);
        let rime = mix(vec3f(0.24, 0.23, 0.21), vec3f(0.76, 0.82, 0.90), smoothstep(0.12, 0.78, h + (snow - 0.5) * 0.35 + (frost_n - 0.5) * 0.2));
        out_col = mix(out_col, rime, snow * alt * 0.92);
    }
    return out_col;
}

// Winter glacial water tint + procedural frosted shoreline/shallow crystalline ice sheet.
fn season_shade_water(
    world: vec3f,
    depth: f32,
    shore_dist: f32,
    n: vec3f,
    v: vec3f,
    sun_vis: f32,
    sky_refl: vec3f,
    col_in: vec3f,
) -> vec3f {
    if !season_active() {
        return col_in;
    }
    let ice = lighting.season_a.w;
    if ice <= 0.001 {
        return col_in;
    }
    let alt = season_alt_mask(world.y);
    if alt <= 0.001 {
        return col_in;
    }
    let eff_ice = ice * alt;
    // Crisp glacial cold tint on open winter water.
    let cold_water = mix(col_in, col_in * vec3f(0.72, 0.90, 1.14), eff_ice * 0.44);

    // Organic frosted ice shelves anchored along riverbanks and shallows, with fractured mid-channel floes.
    let ice_macro = season_fbm2(world.xz * 0.14 + vec2f(6.1, -9.4));
    let ice_detail = season_vnoise2(world.xz * 1.10 + vec2f(ice_macro * 2.4, -ice_macro * 1.9));
    let crack = 1.0 - smoothstep(0.0, 0.13, abs(ice_detail - 0.5));
    let depth_edge = 1.0 - smoothstep(0.10, mix(0.65, 2.8, eff_ice), max(depth, 0.0));
    let shore_edge = 1.0 - smoothstep(0.12, mix(0.90, 5.5, eff_ice), max(shore_dist, 0.0));
    let bank_reach = max(depth_edge, shore_edge);
    let shelf = smoothstep(0.28, 0.60, bank_reach + (ice_macro - 0.44) * 0.54) * smoothstep(0.08, 0.60, eff_ice);
    let floe = smoothstep(0.62 - eff_ice * 0.22, 0.80 - eff_ice * 0.14, ice_macro) * smoothstep(0.55, 1.0, eff_ice) * 0.84;
    let ice_mask = saturate(max(shelf, floe));
    if ice_mask <= 0.001 {
        return cold_water;
    }
    // Frosted pale cyan-white ice sheet with snow-dusted bank rim and fractured crystal veins.
    let frost_rime = smoothstep(0.35, 0.85, bank_reach * 0.65 + ice_macro * 0.35);
    var ice_albedo = mix(vec3f(0.46, 0.62, 0.74), vec3f(0.78, 0.86, 0.93), frost_rime);
    ice_albedo = min(ice_albedo + vec3f(0.12, 0.15, 0.18) * crack * 0.65, vec3f(0.92, 0.95, 0.98));
    let ice_rough = mix(0.16, 0.42, frost_rime * 0.7 + crack * 0.3);
    let ice_n = normalize(mix(vec3f(0.0, 1.0, 0.0), n, 0.22));
    var ice_lit = shade_pbr(world, ice_n, ice_albedo, 0.0, ice_rough, 1.0, vec3f(0.0));
    let nv = max(dot(ice_n, v), 0.001);
    let f_ice = (0.04 + 0.65 * pow(1.0 - nv, 4.0)) * (1.0 - frost_rime * 0.55);
    ice_lit = mix(ice_lit, sky_refl, saturate(f_ice * 0.48));
    ice_lit += vec3f(0.06, 0.08, 0.10) * crack * sun_vis * lighting.sun.w * 0.12;
    return mix(cold_water, ice_lit, ice_mask);
}
