// Ambient soft billboards from c2e2bb4f; composed with scene lighting at group 1.
struct ParticleFrame {
    view_proj: mat4x4f,
    inv_view_proj: mat4x4f,
    eye: vec4f,
    right: vec4f,
    up: vec4f,
    forward: vec4f,
    viewport: vec4f,
};
@group(0) @binding(0) var<uniform> pf: ParticleFrame;
@group(0) @binding(1) var sprite: texture_2d<f32>;
@group(0) @binding(2) var sprite_smp: sampler;
@group(0) @binding(3) var scene_depth: texture_depth_2d;
@group(2) @binding(0) var<uniform> p_light: LightingData;
@group(2) @binding(1) var p_shadow: texture_depth_2d_array;
@group(2) @binding(2) var p_shadow_smp: sampler_comparison;

const FLAG_LIT: u32 = 1u;
const FLAG_SHADOW: u32 = 2u;
const FLAG_AMBIENT: u32 = 4u;
const FLAG_FOG: u32 = 8u;
struct Instance {
    @location(0) pos_size: vec4f,
    @location(1) vel_rot: vec4f,
    @location(2) color: vec4f,
    @location(3) shade: vec4f,
};
struct VOut {
    @builtin(position) clip: vec4f,
    @location(0) uv: vec2f,
    @location(1) @interpolate(flat) center: vec3f,
    @location(2) @interpolate(flat) color: vec4f,
    @location(3) @interpolate(flat) shade: vec4f,
    @location(4) @interpolate(flat) vis: f32,
    @location(5) view_depth: f32,
};
// One cascade tap (hardware 2x2 compare) at the particle centre, nudged toward the sun.
fn particle_sun_shadow(world: vec3f) -> f32 {
    if p_light.factors.y < 0.5 {
        return 1.0;
    }
    let d = select(0.0, length(world - p_light.eye.xyz), p_light.eye.w > 0.5);
    var c = 0;
    for (var i = 0; i < SHADOW_CASCADES - 1; i++) {
        if d > p_light.splits[c] {
            c += 1;
        }
    }
    if d > p_light.splits[SHADOW_CASCADES - 1] && p_light.splits[0] < 1e30 {
        return 1.0;
    }
    let bias = select(0.02, p_light.texel[c] * 2.0, p_light.texel[c] > 0.0);
    let clip = p_light.light_clip[c] * vec4f(world + p_light.sun.xyz * bias, 1.0);
    let ndc = clip.xyz / clip.w;
    let uv = ndc.xy * vec2f(0.5, -0.5) + vec2f(0.5);
    if any(uv < vec2f(0.0)) || any(uv > vec2f(1.0)) || ndc.z < 0.0 || ndc.z > 1.0 {
        return 1.0;
    }
    return textureSampleCompareLevel(p_shadow, p_shadow_smp, uv, c, ndc.z);
}

@vertex fn vertex(@builtin(vertex_index) vi: u32, inst: Instance) -> VOut {
    let corners = array<vec2f, 6>(
        vec2f(-1.0, -1.0), vec2f(1.0, -1.0), vec2f(1.0, 1.0),
        vec2f(-1.0, -1.0), vec2f(1.0, 1.0), vec2f(-1.0, 1.0),
    );
    let c = corners[vi];
    let cr = cos(inst.vel_rot.w);
    let sr = sin(inst.vel_rot.w);
    let q = vec2f(c.x * cr - c.y * sr, c.x * sr + c.y * cr) * inst.pos_size.w;
    let center = inst.pos_size.xyz;
    let world = center + pf.right.xyz * q.x + pf.up.xyz * q.y;
    var o: VOut;
    o.clip = pf.view_proj * vec4f(world, 1.0);
    o.uv = c * vec2f(0.5, -0.5) + vec2f(0.5);
    o.center = center;
    o.color = inst.color;
    o.shade = inst.shade;
    o.vis = 1.0;
    if (u32(inst.shade.w) & (FLAG_LIT | FLAG_SHADOW)) == (FLAG_LIT | FLAG_SHADOW) {
        o.vis = particle_sun_shadow(center);
    }
    o.view_depth = dot(world - pf.eye.xyz, pf.forward.xyz);
    return o;
}

// Isotropic ambient for a normal-less puff: sky SH9 (or the hemisphere fallback) seen from above,
// the side facing the viewer and below.
fn particle_ambient(view_ray: vec3f) -> vec3f {
    var amb = vec3f(lighting.factors.x);
    if sky_ibl_enabled() {
        let irr = sky_irradiance(vec3f(0.0, 1.0, 0.0)) * 0.45 + sky_irradiance(-view_ray) * 0.35
            + sky_irradiance(vec3f(0.0, -1.0, 0.0)) * 0.2;
        return amb + irr * realism.ibl.x;
    }
    if dynamic_lights.counts.y != 0u {
        amb += mix(dynamic_lights.ground_hemi.rgb, dynamic_lights.sky_spec.rgb, 0.65);
    }
    return amb;
}

@fragment fn fragment(in: VOut) -> @location(0) vec4f {
    let flags = u32(in.shade.w);
    let s = textureSample(sprite, sprite_smp, in.uv);
    var coverage = s.a * in.color.a;
    let z = textureLoad(scene_depth, vec2i(in.clip.xy), 0);
    if z < 1.0 {
        let ndc = vec2f(
            (in.clip.x - pf.viewport.x) / pf.viewport.z * 2.0 - 1.0,
            1.0 - (in.clip.y - pf.viewport.y) / pf.viewport.w * 2.0,
        );
        let h = pf.inv_view_proj * vec4f(ndc, z, 1.0);
        let gap = dot(h.xyz / h.w - pf.eye.xyz, pf.forward.xyz) - in.view_depth;
        if gap <= 0.0 {
            discard;
        }
        coverage *= saturate(gap / in.shade.x);
    }
    coverage *= saturate((in.view_depth - 0.2) / 0.8);
    if coverage <= 1.0 / 512.0 {
        discard;
    }
    let view_ray = normalize(in.center - pf.eye.xyz);
    let tint = in.color.rgb * s.rgb;
    var radiance = tint;
    if (flags & FLAG_LIT) != 0u {
        let e_sun = sun_radiance() * lighting.sun.w * in.vis * cloud_vis_at(in.center);
        let g = in.shade.z;
        let cos_t = dot(view_ray, lighting.sun.xyz);
        let denom = max(1.0 + g * g - 2.0 * g * cos_t, 1e-4);
        let hg = (1.0 - g * g) / (denom * sqrt(denom));
        let self_shadow = exp(-in.shade.y * 2.5 * s.a * (0.35 + 0.65 * saturate(cos_t)));
        let sun_term = e_sun * (0.5 + 0.5 * hg) * self_shadow / 3.14159;
        var ambient = vec3f(0.0);
        if (flags & FLAG_AMBIENT) != 0u {
            ambient = particle_ambient(view_ray);
        }
        radiance = tint * (sun_term + ambient);
    }
    if (flags & FLAG_FOG) != 0u {
        radiance = apply_atmosphere(radiance, in.center);
    }
    return vec4f(radiance * coverage, coverage);
}
