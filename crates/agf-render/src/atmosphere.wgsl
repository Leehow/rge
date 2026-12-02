// Physically based sky and aerial perspective (docs/08 §8.3o, ADR-037): the LUT pipeline of
// Hillaire 2020, "A Scalable and Production Ready Sky and Atmosphere Rendering Technique",
// ported from Bevy v0.19.1 `crates/bevy_pbr/src/atmosphere/*.wgsl` (MIT OR Apache-2.0, see
// THIRD_PARTY.md). The transmittance-LUT parameterisation is Eric Bruneton's (BSD-3-Clause,
// "Precomputed Atmospheric Scattering", 2008/2017), carried over from Bevy's
// `bruneton_functions.wgsl`; its notice is reproduced in THIRD_PARTY.md.
//
// Differences from the Bevy port, all deliberate:
// - the medium is analytic (Rayleigh + Mie exponential, ozone tent) instead of Bevy 0.19's
//   density/scattering LUTs, with Hillaire's Earth values (Bevy 0.19's earth medium swaps the Mie
//   absorption and scattering coefficients);
// - every LUT stores radiance per unit top-of-atmosphere sun illuminance (sun colour 1); the
//   consumers multiply by the sun illuminance in engine units (lux / 10000);
// - the sky-view LUT uses texel centres for both directions of its mapping (no sub-uv remap);
// - the aerial-view volume stores log in-scattering only; transmittance along the view segment
//   is evaluated in closed form by the consumer (lighting.wgsl), which is exact for the short,
//   near-ground segments a scene contains.
//
// World space is atmosphere space: +Y is up at the camera, the planet centre is straight below
// at (eye.x, sea_level - bottom_radius, eye.z).

struct AtmosphereLutGpu {
    rayleigh: vec4f,       // rgb = Rayleigh scattering per m at sea level, w = 1 / scale height
    mie: vec4f,            // x = scattering, y = absorption per m, z = 1 / scale height, w = g
    ozone: vec4f,          // rgb = absorption per m at the peak, w = peak altitude m
    geo: vec4f,            // x = bottom radius, y = top radius, z = ozone half width m, w = camera altitude m
    albedo: vec4f,         // rgb = ground albedo, w = aerial-view max distance m
    sun: vec4f,            // xyz = toward the sun, w = aerial-view samples per slice
    inv_view_proj: mat4x4f, // aerial-view camera (unjittered)
    eye: vec4f,            // xyz = eye (world), w = sea level (world y)
    counts: vec4u,         // x = transmittance samples, y = multiscattering samples, z = sky-view samples
};

@group(0) @binding(0) var<uniform> atm: AtmosphereLutGpu;
@group(0) @binding(1) var transmittance_lut: texture_2d<f32>;
@group(0) @binding(2) var multiscattering_lut: texture_2d<f32>;
@group(0) @binding(3) var lut_sampler: sampler;
@group(0) @binding(10) var transmittance_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(11) var multiscattering_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(12) var sky_view_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(13) var aerial_out: texture_storage_3d<rgba16float, write>;

const PI: f32 = 3.14159265358979;
const HALF_PI: f32 = 1.57079632679490;
const FRAC_4_PI: f32 = 0.0795774715459477;
const FRAC_3_16_PI: f32 = 0.0596831036594608;
const MIN_EXTINCTION: vec3f = vec3f(1e-12);
// Where in each march segment its single sample sits. Bevy uses 0.3 but steps `dt = t_i - t_{i-1}`,
// which puts the sample at the far end of the segment it stands for and underestimates a
// decaying medium (Rayleigh -15 %, Mie -70 % optical depth at 40 steps); here every sample stands
// for its own whole segment, sampled at the midpoint.
const MIDPOINT_RATIO: f32 = 0.5;

fn bottom_radius() -> f32 {
    return atm.geo.x;
}
fn top_radius() -> f32 {
    return atm.geo.y;
}

// ---- medium -----------------------------------------------------------------------------------

struct Medium {
    rayleigh: vec3f,   // Rayleigh scattering
    mie: vec3f,        // Mie scattering
    extinction: vec3f, // total extinction
};

fn medium_at(r: f32) -> Medium {
    let alt = max(r - bottom_radius(), 0.0);
    let rho_r = exp(-alt * atm.rayleigh.w);
    let rho_m = exp(-alt * atm.mie.z);
    let rho_o = max(1.0 - abs(alt - atm.ozone.w) / max(atm.geo.z, 1.0), 0.0);
    var m: Medium;
    m.rayleigh = atm.rayleigh.rgb * rho_r;
    m.mie = vec3f(atm.mie.x * rho_m);
    m.extinction = m.rayleigh + vec3f((atm.mie.x + atm.mie.y) * rho_m) + atm.ozone.rgb * rho_o;
    return m;
}

fn rayleigh_phase(nu: f32) -> f32 {
    return FRAC_3_16_PI * (1.0 + nu * nu);
}

// Cornette-Shanks (as Hillaire's reference implementation).
fn mie_phase(nu: f32, g: f32) -> f32 {
    let g2 = g * g;
    let k = 3.0 / (8.0 * PI) * (1.0 - g2) / (2.0 + g2);
    return k * (1.0 + nu * nu) / pow(max(1.0 + g2 - 2.0 * g * nu, 1e-6), 1.5);
}

// ---- geometry (Bruneton) ----------------------------------------------------------------------

fn distance_to_top(r: f32, mu: f32) -> f32 {
    let disc = max(r * r * (mu * mu - 1.0) + top_radius() * top_radius(), 0.0);
    return max(-r * mu + sqrt(disc), 0.0);
}

fn distance_to_bottom(r: f32, mu: f32) -> f32 {
    let disc = max(r * r * (mu * mu - 1.0) + bottom_radius() * bottom_radius(), 0.0);
    return max(-r * mu - sqrt(disc), 0.0);
}

fn ray_intersects_ground(r: f32, mu: f32) -> bool {
    return mu < 0.0 && r * r * (mu * mu - 1.0) + bottom_radius() * bottom_radius() >= 0.0;
}

fn max_atmosphere_distance(r: f32, mu: f32) -> f32 {
    return select(distance_to_top(r, mu), distance_to_bottom(r, mu), ray_intersects_ground(r, mu));
}

fn local_r(r: f32, mu: f32, t: f32) -> f32 {
    return sqrt(max(t * t + 2.0 * r * mu * t + r * r, 0.0));
}

fn transmittance_r_mu_to_uv(r: f32, mu: f32) -> vec2f {
    let rb = bottom_radius();
    let rt = top_radius();
    let h = sqrt(rt * rt - rb * rb);
    let rho = sqrt(max(r * r - rb * rb, 0.0));
    let d = distance_to_top(r, mu);
    let d_min = rt - r;
    let d_max = rho + h;
    return vec2f((d - d_min) / max(d_max - d_min, 1e-3), rho / h);
}

fn transmittance_uv_to_r_mu(uv: vec2f) -> vec2f {
    let rb = bottom_radius();
    let rt = top_radius();
    let h = sqrt(rt * rt - rb * rb);
    let rho = h * uv.y;
    let r = sqrt(rho * rho + rb * rb);
    let d_min = rt - r;
    let d_max = rho + h;
    let d = d_min + uv.x * (d_max - d_min);
    var mu = 1.0;
    if d > 0.0 {
        mu = (h * h - rho * rho - d * d) / (2.0 * r * d);
    }
    return vec2f(r, clamp(mu, -1.0, 1.0));
}

fn sample_transmittance(r: f32, mu: f32) -> vec3f {
    let uv = transmittance_r_mu_to_uv(r, mu);
    return textureSampleLevel(transmittance_lut, lut_sampler, uv, 0.0).rgb;
}

fn multiscattering_r_mu_to_uv(r: f32, mu: f32) -> vec2f {
    let size = vec2f(textureDimensions(multiscattering_lut));
    let u = 0.5 + 0.5 * mu;
    let v = saturate((r - bottom_radius()) / (top_radius() - bottom_radius()));
    // texel-centre remap so u = 0 / 1 land on the first / last texel centre
    return (vec2f(u, v) * (size - 1.0) + 0.5) / size;
}

fn sample_multiscattering(r: f32, mu: f32) -> vec3f {
    let uv = multiscattering_r_mu_to_uv(r, mu);
    return textureSampleLevel(multiscattering_lut, lut_sampler, uv, 0.0).rgb;
}

// ---- transmittance LUT --------------------------------------------------------------------------

@compute @workgroup_size(8, 8, 1)
fn transmittance_main(@builtin(global_invocation_id) id: vec3u) {
    let size = textureDimensions(transmittance_out);
    if any(id.xy >= size) {
        return;
    }
    let uv = (vec2f(id.xy) + 0.5) / vec2f(size);
    let rm = transmittance_uv_to_r_mu(uv);
    let n = atm.counts.x;
    let t_max = max_atmosphere_distance(rm.x, rm.y);
    var depth = vec3f(0.0);
    let dt = t_max / f32(n);
    for (var i = 0u; i < n; i++) {
        let t = dt * (f32(i) + MIDPOINT_RATIO);
        depth += medium_at(local_r(rm.x, rm.y, t)).extinction * dt;
    }
    textureStore(transmittance_out, id.xy, vec4f(exp(-depth), 1.0));
}

// ---- multiple scattering LUT (Hillaire 2020 §5.5) ---------------------------------------------

const PHI_2: vec2f = vec2f(1.3247179572447460259609088, 1.7548776662466927600495087);
var<workgroup> ms_shared: array<vec3f, 64>;
var<workgroup> l_shared: array<vec3f, 64>;

fn s2_sequence(n: u32) -> vec2f {
    return fract(0.5 + f32(n) * PHI_2);
}

// Lambert equal-area projection of the unit square onto the sphere.
fn uv_to_sphere(uv: vec2f) -> vec3f {
    let phi = 2.0 * PI * uv.y;
    let sin_l = 2.0 * uv.x - 1.0;
    let cos_l = sqrt(max(1.0 - sin_l * sin_l, 0.0));
    return vec3f(cos_l * cos(phi), cos_l * sin(phi), sin_l);
}

@compute @workgroup_size(1, 1, 64)
fn multiscattering_main(@builtin(global_invocation_id) id: vec3u) {
    let size = textureDimensions(multiscattering_out);
    let uv = (vec2f(id.xy) + 0.5) / vec2f(size);
    // inverse of multiscattering_r_mu_to_uv (texel centres map to the end points)
    let unit = (uv * vec2f(size) - 0.5) / max(vec2f(size) - 1.0, vec2f(1.0));
    let r = mix(bottom_radius(), top_radius(), unit.y);
    let mu_sun = unit.x * 2.0 - 1.0;
    let light_dir = normalize(vec3f(0.0, mu_sun, -sqrt(max(1.0 - mu_sun * mu_sun, 0.0))));
    let ray_dir = uv_to_sphere(s2_sequence(id.z));

    let mu_view = ray_dir.y;
    let n = atm.counts.y;
    let t_max = max_atmosphere_distance(r, mu_view);
    let dt = t_max / f32(n);
    var depth = vec3f(0.0);
    var l_2 = vec3f(0.0);
    var f_ms = vec3f(0.0);
    var throughput = vec3f(1.0);
    for (var i = 0u; i < n; i++) {
        let t = dt * (f32(i) + 0.5);
        let p = vec3f(0.0, r, 0.0) + ray_dir * t;
        let lr = length(p);
        let up = p / lr;
        let m = medium_at(lr);
        let scat = m.rayleigh + m.mie;
        let ext = m.extinction;
        let step_t = exp(-ext * dt);
        depth += ext * dt;
        f_ms += throughput * (scat - scat * step_t) / max(ext, MIN_EXTINCTION);
        let mu_l = dot(light_dir, up);
        let shadow = sample_transmittance(lr, mu_l) * f32(!ray_intersects_ground(lr, mu_l));
        let s = scat * shadow * FRAC_4_PI;
        l_2 += throughput * (s - s * step_t) / max(ext, MIN_EXTINCTION);
        throughput *= step_t;
    }
    if ray_intersects_ground(r, mu_view) {
        let p = vec3f(0.0, r, 0.0) + ray_dir * t_max;
        let up = normalize(p);
        let mu_l = dot(light_dir, up);
        let t_l = sample_transmittance(bottom_radius(), mu_l);
        l_2 += t_l * exp(-depth) * max(mu_l, 0.0) * atm.albedo.rgb / PI;
    }
    let w = 4.0 * PI / 64.0;
    ms_shared[id.z] = f_ms * w;
    l_shared[id.z] = l_2 * w;
    workgroupBarrier();
    for (var step = 32u; step > 0u; step >>= 1u) {
        if id.z < step {
            ms_shared[id.z] += ms_shared[id.z + step];
            l_shared[id.z] += l_shared[id.z + step];
        }
        workgroupBarrier();
    }
    if id.z > 0u || any(id.xy >= size) {
        return;
    }
    let f = ms_shared[0] * FRAC_4_PI;
    let l = l_shared[0] * FRAC_4_PI;
    // Hillaire eq. 10: infinite scattering orders as a geometric series.
    textureStore(multiscattering_out, id.xy, vec4f(l / max(vec3f(1.0) - f, vec3f(1e-4)), 1.0));
}

// ---- in-scattering along a ray ----------------------------------------------------------------

// Single scattering of the sun plus the multiple-scattering term at `p` toward `-ray_dir`
// (Hillaire eq. 3 + 11), per unit sun illuminance.
fn local_inscattering(m: Medium, ray_dir: vec3f, p: vec3f) -> vec3f {
    let lr = length(p);
    let up = p / lr;
    let sun = atm.sun.xyz;
    let mu_l = dot(sun, up);
    let nu = dot(sun, ray_dir);
    let shadow = sample_transmittance(lr, mu_l) * f32(!ray_intersects_ground(lr, mu_l));
    let single = (m.rayleigh * rayleigh_phase(nu) + m.mie * mie_phase(nu, atm.mie.w)) * shadow;
    let ms = sample_multiscattering(lr, mu_l) * (m.rayleigh + m.mie);
    return single + ms;
}

fn camera_r() -> f32 {
    return bottom_radius() + max(atm.geo.w, 1.0);
}

// ---- sky-view LUT -----------------------------------------------------------------------------

// v = 0 is the zenith, 0.5 the (geometric, horizon-dipped) horizon, 1 the nadir; the latitude
// mapping concentrates texels at the horizon (Hillaire §5.3). u = azimuth / 2π + 0.5 with
// azimuth = atan2(x, -z) in world space. outdoor.wgsl `sky_view_uv` is the forward mapping.
fn sky_view_uv_to_dir(uv: vec2f, r: f32) -> vec3f {
    let rb = bottom_radius();
    let horizon_zenith = PI - acos(clamp(sqrt(max(r * r - rb * rb, 0.0)) / r, -1.0, 1.0));
    let t = 2.0 * uv.y - 1.0;
    let l = sign(t) * HALF_PI * t * t;
    let zenith = clamp(horizon_zenith + l, 0.0, PI);
    let az = (uv.x - 0.5) * 2.0 * PI;
    let s = sin(zenith);
    return vec3f(sin(az) * s, cos(zenith), -cos(az) * s);
}

@compute @workgroup_size(8, 8, 1)
fn sky_view_main(@builtin(global_invocation_id) id: vec3u) {
    let size = textureDimensions(sky_view_out);
    if any(id.xy >= size) {
        return;
    }
    let uv = (vec2f(id.xy) + 0.5) / vec2f(size);
    let r = camera_r();
    let dir = sky_view_uv_to_dir(uv, r);
    let mu = dir.y;
    let t_max = max_atmosphere_distance(r, mu);
    let n = f32(atm.counts.z);
    let origin = vec3f(0.0, r, 0.0);
    var lum = vec3f(0.0);
    var throughput = vec3f(1.0);
    for (var s = 0.0; s < n; s += 1.0) {
        // quadratic segment spacing: dense near the camera where the density is highest
        let t0 = t_max * (s / n) * (s / n);
        let t1 = t_max * ((s + 1.0) / n) * ((s + 1.0) / n);
        let dt = t1 - t0;
        let t = t0 + dt * MIDPOINT_RATIO;
        let p = origin + dir * t;
        let m = medium_at(length(p));
        let step_t = exp(-m.extinction * dt);
        let s_in = local_inscattering(m, dir, p);
        lum += throughput * (s_in - s_in * step_t) / max(m.extinction, MIN_EXTINCTION);
        throughput *= step_t;
    }
    if ray_intersects_ground(r, mu) {
        // Lambertian ground at the end of the ray.
        let p = origin + dir * t_max;
        let up = normalize(p);
        let mu_l = dot(atm.sun.xyz, up);
        let t_l = sample_transmittance(bottom_radius(), mu_l);
        lum += throughput * t_l * max(mu_l, 0.0) * atm.albedo.rgb / PI;
    }
    textureStore(sky_view_out, id.xy, vec4f(lum, 1.0));
}

// ---- aerial-view volume -------------------------------------------------------------------------

@compute @workgroup_size(8, 8, 1)
fn aerial_main(@builtin(global_invocation_id) id: vec3u) {
    let size = textureDimensions(aerial_out);
    if any(id.xy >= size.xy) {
        return;
    }
    let uv = (vec2f(id.xy) + 0.5) / vec2f(size.xy);
    let ndc = vec2f(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let a = atm.inv_view_proj * vec4f(ndc, 0.0, 1.0);
    let b = atm.inv_view_proj * vec4f(ndc, 0.5, 1.0);
    let dir = normalize(b.xyz / b.w - a.xyz / a.w);
    let origin = vec3f(0.0, camera_r(), 0.0);
    let t_max = atm.albedo.w;
    let slices = size.z;
    let per = max(u32(atm.sun.w), 1u);
    var lum = vec3f(0.0);
    var throughput = vec3f(1.0);
    let dt = t_max / f32(slices * per);
    for (var z = 0u; z < slices; z++) {
        for (var k = 0u; k < per; k++) {
            let t = dt * (f32(z * per + k) + MIDPOINT_RATIO);
            let p = origin + dir * t;
            let m = medium_at(length(p));
            let step_t = exp(-m.extinction * dt);
            let s_in = local_inscattering(m, dir, p);
            lum += throughput * (s_in - s_in * step_t) / max(m.extinction, MIN_EXTINCTION);
            throughput *= step_t;
        }
        // log space so linear filtering between slices follows the exponential build-up
        textureStore(aerial_out, vec3u(id.xy, z), vec4f(log(max(lum, vec3f(1e-9))), 1.0));
    }
}
