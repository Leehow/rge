@group(0) @binding(0) var<uniform> camera: CameraGpu;

struct OutdoorUniforms {
    inv_view_proj: mat4x4f,
    cam_pos_time: vec4f,    // xyz = camera world pos, w = time_seconds
    zenith_sunint: vec4f,   // rgb = zenith_color, w = sun_intensity
    horizon_cov: vec4f,     // rgb = horizon_color, w = cloud_coverage
    suncol_cspeed: vec4f,   // rgb = sun_color, w = cloud_speed
    mtn_mheight: vec4f,     // rgb = mountain_tint, w = mountain_height
    snow_fogdens: vec4f,    // rgb = snow_tint, w = aerial_fog_density
    shallow_wlevel: vec4f,  // rgb = shallow_color, w = water_level
    deep_wstr: vec4f,       // rgb = deep_color, w = wave_strength
    water_wind: vec4f,      // x = wave_speed, y = foam_depth, z = reflection_strength, w = wind_strength
    wind_fogstart: vec4f,   // xy = wind_dir, z = aerial_fog_start, w = terrain shading debug mask (profiling only; 0 normally)
    layer_scale_a: vec4f,   // 1 / tile metres: grass, road, sand, forest
    layer_scale_b: vec4f,   // x = 1 / rock tile metres, y = scanned layers bound, z = sun disc radius deg (0 = legacy), w = bedrock (1/0)
    water_ssr: vec4f,       // x = SSR on, y = steps, z = max distance m, w = thickness m
    water_refr: vec4f,      // x = refraction on, y = strength, z = sky-IBL cloud coverage, w = river screen path
    water_absorb: vec4f,    // rgb = absorption per metre
    water_scatter: vec4f,   // rgb = in-scattered colour
    // Physically based atmosphere (docs/08 §8.3o, atmosphere.rs); atmos_sun.w = 0: analytic sky.
    atmos_sun: vec4f,       // rgb = sun above the atmosphere (engine units), w = on
    atmos_ground: vec4f,    // rgb = direct sun at the camera (colour x illuminance), w = disc radiance cap
    atmos_geo: vec4f,       // x = camera radius m, y = planet radius m, z = sun disc radius rad
    // Equirectangular HDRI sky background (SKY-HDRI).
    hdri_params: vec4f,     // x = enabled (1/0), y = yaw_rad, z = vertical_offset_rad, w = radiance_scale
    hdri_tint: vec4f,       // rgb = luminance-normalised upper-hemisphere tint, w = ambient_tint_enabled
    // Opt-in cliff fade. xy = anchor world xz metres, z = full-rock radius, w = soil radius.
    // w <= z leaves the slope rule unchanged (the default world).
    bedrock_keep: vec4f,
    // Opt-in night sky (day-night cycle): [star_intensity, moon_intensity, moon_disc_rad, night_factor].
    // Strictly zero on legacy presets -> bit-identical sky output.
    night_sky: vec4f,
    // Opt-in moon geometry: xyz = unit moon direction, w = lunar phase [0..1] (0.5 = full moon).
    moon_dir_phase: vec4f,
};
@group(2) @binding(0) var<uniform> outdoor: OutdoorUniforms;
// Sky-view LUT (atmosphere.wgsl `sky_view_main`): sky radiance per unit sun illuminance.
@group(2) @binding(9) var sky_view_lut: texture_2d<f32>;
@group(2) @binding(10) var sky_view_sampler: sampler;
@group(2) @binding(11) var<uniform> grass_wind: AmbientWind;
@group(2) @binding(12) var grass_wind_tile: texture_2d<f32>;
@group(2) @binding(13) var grass_wind_sampler: sampler;

fn atmos_on() -> bool {
    return outdoor.atmos_sun.w > 0.5;
}

// Forward mapping of atmosphere.wgsl `sky_view_uv_to_dir` (Hillaire §5.3 latitude mapping).
fn sky_view_uv(dir: vec3f) -> vec2f {
    let r = outdoor.atmos_geo.x;
    let rb = outdoor.atmos_geo.y;
    let horizon_zenith = 3.14159265 - acos(clamp(sqrt(max(r * r - rb * rb, 0.0)) / r, -1.0, 1.0));
    let zenith = acos(clamp(dir.y, -1.0, 1.0));
    let l = zenith - horizon_zenith;
    let v = 0.5 + 0.5 * sign(l) * sqrt(abs(l) / 1.57079633);
    let az = atan2(dir.x, -dir.z);
    return vec2f(az / 6.28318531 + 0.5, v);
}

// Sky radiance (engine units) along `dir` from the sky-view LUT.
fn atmos_sky(dir: vec3f) -> vec3f {
    let uv = sky_view_uv(dir);
    return textureSampleLevel(sky_view_lut, sky_view_sampler, uv, 0.0).rgb * outdoor.atmos_sun.rgb;
}

// Sky just above the horizon under `dir` (the colour distant haze and fog converge to).
fn atmos_horizon(dir: vec3f) -> vec3f {
    let h = dir.xz;
    let hl = length(h);
    let hd = select(vec2f(0.0, -1.0), h / hl, hl > 1e-5);
    return atmos_sky(normalize(vec3f(hd.x, 0.035, hd.y)));
}

// Scanned terrain layers: [grass, road, sand, forest litter, rock]
@group(3) @binding(0) var layer_albedo: texture_2d_array<f32>;
@group(3) @binding(1) var layer_normal: texture_2d_array<f32>;
@group(3) @binding(2) var layer_orm: texture_2d_array<f32>;
@group(3) @binding(3) var layer_sampler: sampler;

// Equirectangular HDRI sky background (sky_pipe group 3 only; does not affect terrain/model binding budgets).
@group(3) @binding(7) var sky_hdri_tex: texture_2d<f32>;
@group(3) @binding(8) var sky_hdri_sampler: sampler;

fn hdri_uv(dir: vec3f) -> vec2f {
    let az_world = atan2(-dir.x, -dir.z);
    let u = fract(0.5 - (az_world - outdoor.hdri_params.y) / 6.28318531);
    let el = clamp(asin(clamp(dir.y, -1.0, 1.0)) + outdoor.hdri_params.z, -1.57079633, 1.57079633);
    let v = clamp(0.5 - el / 3.14159265, 0.0, 1.0);
    return vec2f(u, v);
}

// ============================================================================
// Procedural Noise Library (sine-free hashes, C2 quintic noise, rotated FBM)
// ============================================================================

fn hash21(p: vec2f) -> f32 {
    var p3 = fract(vec3f(p.x, p.y, p.x) * 0.1031);
    p3 += dot(p3, p3.yzx + 33.33);
    return fract((p3.x + p3.y) * p3.z);
}

fn hash22(p: vec2f) -> vec2f {
    var p3 = fract(vec3f(p.x, p.y, p.x) * vec3f(0.1031, 0.1030, 0.0973));
    p3 += dot(p3, p3.yzx + 33.33);
    return fract((p3.xx + p3.yz) * p3.zy);
}

fn vnoise(p: vec2f) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let a = hash21(i);
    let b = hash21(i + vec2f(1.0, 0.0));
    let c = hash21(i + vec2f(0.0, 1.0));
    let d = hash21(i + vec2f(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

fn fbm4(p_in: vec2f) -> f32 {
    let rot = mat2x2f(0.8, -0.6, 0.6, 0.8);
    var p = p_in;
    var sum = 0.0;
    var amp = 0.5;
    for (var i = 0; i < 4; i++) {
        sum += amp * vnoise(p);
        p = rot * p * 2.03 + vec2f(11.7, 7.3);
        amp *= 0.5;
    }
    return sum / 0.9375;
}

fn fbm5(p_in: vec2f) -> f32 {
    let rot = mat2x2f(0.8, -0.6, 0.6, 0.8);
    var p = p_in;
    var sum = 0.0;
    var amp = 0.5;
    for (var i = 0; i < 5; i++) {
        sum += amp * vnoise(p);
        p = rot * p * 2.04 + vec2f(13.1, -9.4);
        amp *= 0.5;
    }
    return sum / 0.96875;
}

// Footprint-filtered fbm4. `fw` is the pixel footprint in noise units (the argument's change
// across one pixel). Each octave fades towards the noise mean (0.5) as its footprint grows from
// 0.75 to 3 lattice units and is skipped past that, so distant terrain neither aliases into
// moire nor pays for octaves it cannot show. The band is fitted against the 8x8 box-filtered
// noise (tests/noise_filter_gpu.rs); below fw = 0.75 / 2.03^3 this is bit-identical to fbm4.
fn fbm4_filtered(p_in: vec2f, fw_in: f32) -> f32 {
    let rot = mat2x2f(0.8, -0.6, 0.6, 0.8);
    var p = p_in;
    var fw = fw_in;
    var sum = 0.0;
    var amp = 0.5;
    for (var i = 0; i < 4; i++) {
        let keep = 1.0 - smoothstep(0.75, 3.0, fw);
        if keep >= 1.0 {
            sum += amp * vnoise(p);
        } else if keep > 0.0 {
            sum += amp * mix(0.5, vnoise(p), keep);
        } else {
            sum += amp * 0.5;
        }
        p = rot * p * 2.03 + vec2f(11.7, 7.3);
        fw *= 2.03;
        amp *= 0.5;
    }
    return sum / 0.9375;
}

// Returns vec3f(edge_distance_to_seam, cell_id_hash, distance_to_center)
fn voronoi_cobble(p: vec2f) -> vec3f {
    let n = floor(p);
    let f = fract(p);
    var md1 = 8.0;
    var md2 = 8.0;
    var best_id = 0.0;
    var best_r = vec2f(0.0);
    var best_g = vec2f(0.0);
    for (var j = -1; j <= 1; j++) {
        for (var i = -1; i <= 1; i++) {
            let g = vec2f(f32(i), f32(j));
            let o = hash22(n + g) * 0.78 + vec2f(0.11);
            let r = g + o - f;
            let d = dot(r, r);
            if d < md1 {
                md2 = md1;
                md1 = d;
                best_r = r;
                best_g = g;
                best_id = hash21(n + g + vec2f(41.7, 19.3));
            } else if d < md2 {
                md2 = d;
            }
        }
    }
    // True perpendicular distance to nearest cell border for crisp uniform mortar joints
    var edge_d = 8.0;
    for (var j = -1; j <= 1; j++) {
        for (var i = -1; i <= 1; i++) {
            let g = vec2f(f32(i), f32(j));
            if abs(g.x - best_g.x) < 0.5 && abs(g.y - best_g.y) < 0.5 {
                continue;
            }
            let o = hash22(n + g) * 0.78 + vec2f(0.11);
            let r = g + o - f;
            let diff = r - best_r;
            let len = length(diff);
            if len > 1e-4 {
                let d = dot(0.5 * (best_r + r), diff / len);
                edge_d = min(edge_d, d);
            }
        }
    }
    return vec3f(edge_d, best_id, sqrt(md1));
}

fn safe_sun_dir() -> vec3f {
    let s = lighting.sun.xyz;
    return select(vec3f(0.45, 0.72, 0.52), normalize(s), dot(s, s) > 1e-6);
}

fn safe_wind_dir() -> vec2f {
    let w = outdoor.wind_fogstart.xy;
    return select(vec2f(0.85, 0.52), normalize(w), dot(w, w) > 1e-6);
}

// ============================================================================
// Shared Atmospheric Sky + Cumulus Clouds + 360° Snow-Capped Alpine Mountains
// ============================================================================

fn hash31(p: vec3f) -> f32 {
    var p3 = fract(p * 0.1031);
    p3 += dot(p3, p3.zyx + 31.32);
    return fract((p3.x + p3.y) * p3.z);
}

fn vnoise3(p: vec3f) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let n000 = hash31(i + vec3f(0.0, 0.0, 0.0));
    let n100 = hash31(i + vec3f(1.0, 0.0, 0.0));
    let n010 = hash31(i + vec3f(0.0, 1.0, 0.0));
    let n110 = hash31(i + vec3f(1.0, 1.0, 0.0));
    let n001 = hash31(i + vec3f(0.0, 0.0, 1.0));
    let n101 = hash31(i + vec3f(1.0, 0.0, 1.0));
    let n011 = hash31(i + vec3f(0.0, 1.0, 1.0));
    let n111 = hash31(i + vec3f(1.0, 1.0, 1.0));
    let nx00 = mix(n000, n100, u.x);
    let nx10 = mix(n010, n110, u.x);
    let nx01 = mix(n001, n101, u.x);
    let nx11 = mix(n011, n111, u.x);
    return mix(mix(nx00, nx10, u.y), mix(nx01, nx11, u.y), u.z);
}

fn mountain_ridge(circle: vec2f, freq: f32, seed: vec2f) -> f32 {
    var amp = 0.55;
    var f = freq;
    var sum = 0.0;
    var norm = 0.0;
    for (var i = 0; i < 5; i++) {
        let n = vnoise(circle * f + seed + vec2f(f32(i) * 7.13, f32(i) * 3.71));
        let ridge = 1.0 - abs(n * 2.0 - 1.0);
        sum += ridge * ridge * amp;
        norm += amp;
        f *= 2.07;
        amp *= 0.48;
    }
    return sum / max(norm, 0.001);
}

// Smooth isotropic 3D FBM on the horizon cylinder (C2 continuous -> artifact-free slope normals)
fn mountain_face_fbm(p3: vec3f, seed: vec3f) -> f32 {
    var q = p3 * 9.5 + seed;
    var sum = 0.0;
    var amp = 0.52;
    var norm = 0.0;
    for (var i = 0; i < 4; i++) {
        sum += vnoise3(q) * amp;
        norm += amp;
        q = q * 2.08 + vec3f(13.7, -9.3, 7.1);
        amp *= 0.48;
    }
    return sum / max(norm, 0.001);
}

fn safe_normalize(v: vec3f, fallback: vec3f) -> vec3f {
    return select(fallback, normalize(v), dot(v, v) > 1e-8);
}

fn hash33(p: vec3f) -> vec3f {
    var p3 = fract(p * vec3f(0.1031, 0.1030, 0.0973));
    p3 += dot(p3, p3.yxz + 33.33);
    return fract((p3.xxy + p3.yxx) * p3.zyx);
}

// One procedural starfield tier evaluated in isotropic 3D direction space (zero pole pinching,
// zero cubemap seams, exact circular angular profiles). Checks the 2x2x2 straddling lattice cells.
fn star_layer(
    dir: vec3f,
    grid_scale: f32,
    prob_thresh: f32,
    ang_radius: f32,
    brightness: f32,
    twinkle_amp: f32,
    time: f32,
    seed_off: vec3f,
) -> vec3f {
    let p = dir * grid_scale;
    let base = floor(p - vec3f(0.5));
    var acc = vec3f(0.0);
    for (var dz = 0; dz <= 1; dz++) {
        for (var dy = 0; dy <= 1; dy++) {
            for (var dx = 0; dx <= 1; dx++) {
                let cell = base + vec3f(f32(dx), f32(dy), f32(dz));
                let prob = hash31(cell + seed_off);
                if prob <= prob_thresh {
                    continue;
                }
                let rnd = hash33(cell + seed_off * 1.73 + vec3f(17.1, 31.7, 53.3));
                let jitter = vec3f(0.16) + rnd * 0.68;
                let star_dir = safe_normalize(cell + jitter, dir);
                let delta = dir - star_dir;
                let d2 = dot(delta, delta);
                let r2 = ang_radius * ang_radius;
                if d2 > r2 * 16.0 {
                    continue;
                }
                let mag_t = saturate((prob - prob_thresh) / max(1.0 - prob_thresh, 1e-4));
                let mag = mix(0.32, 1.0, mag_t * mag_t);
                // Pure Gaussian pinpoint core + tight airy spark (no wide snowball halo, zero cell clipping)
                let core = exp(-d2 / max(r2 * 0.48, 1e-10));
                let spark = exp(-d2 / max(r2 * 2.2, 1e-10)) * 0.08 * mag_t;
                let tw = 1.0 - twinkle_amp + twinkle_amp * (0.5 + 0.5 * sin(time * (1.7 + 2.8 * rnd.x) + rnd.y * 6.2831853));
                // Subtle realistic O/B/A/F/G/K stellar color temperatures
                let temp = rnd.z;
                var col = vec3f(0.95, 0.97, 1.0);
                if temp < 0.28 {
                    col = mix(vec3f(0.68, 0.84, 1.0), vec3f(0.88, 0.94, 1.0), temp / 0.28);
                } else if temp > 0.62 {
                    col = mix(vec3f(1.0, 0.93, 0.80), vec3f(1.0, 0.72, 0.50), (temp - 0.62) / 0.38);
                }
                acc += col * ((core + spark) * mag * brightness * tw);
            }
        }
    }
    return acc;
}

// 3-tier procedural 3D starfield + subtle diagonal Milky Way dust band.
fn eval_starfield_and_milky_way(
    dir: vec3f,
    moon_dir: vec3f,
    star_intensity: f32,
    moon_intensity: f32,
    time: f32,
) -> vec3f {
    if star_intensity <= 0.001 || dir.y <= -0.01 {
        return vec3f(0.0);
    }
    // Atmospheric extinction dims stars close to the horizon; moon glare dims faint stars nearby.
    let ext = smoothstep(0.01, 0.22, dir.y);
    let ang_m = acos(clamp(dot(dir, moon_dir), -1.0, 1.0));
    let moon_glare_dim = 1.0 - 0.78 * exp(-ang_m / 0.16) * saturate(moon_intensity) * smoothstep(-0.04, 0.08, moon_dir.y);

    // Subtle diagonal Milky Way dust band with dark rift modulation.
    let gal_n = normalize(vec3f(0.54, 0.40, -0.74));
    let gal_lat = abs(dot(dir, gal_n));
    let gal_band = exp(-gal_lat * gal_lat * 22.0) * smoothstep(0.03, 0.26, dir.y);
    let dust_broad = vnoise3(dir * 5.2 + vec3f(2.1, -1.7, 4.3));
    let dust_rift = vnoise3(dir * 12.5 + vec3f(-3.4, 5.2, 1.9));
    let mw_tex = saturate(dust_broad * 0.75 + 0.25) * smoothstep(0.24, 0.78, dust_rift);
    let milky_way = mix(vec3f(0.0045, 0.0085, 0.019), vec3f(0.011, 0.010, 0.016), dust_broad)
        * (gal_band * mw_tex * 1.15);

    // 3-tier crisp pinpoint 3D starfield: hero bright stars, medium field stars, fine Milky Way dust.
    let s1 = star_layer(dir, 26.0, 0.974, 0.00105, 3.2, 0.20, time, vec3f(3.7, 11.3, 29.1));
    let s2 = star_layer(dir, 58.0, 0.956, 0.00078, 1.4, 0.14, time, vec3f(41.2, -19.7, 7.9));
    let mw_thresh = mix(0.948, 0.880, gal_band);
    let s3 = star_layer(dir, 112.0, mw_thresh, 0.00062, 0.45, 0.08, time, vec3f(-13.5, 67.3, -23.1));

    return (milky_way + (s1 + s2 + s3)) * (star_intensity * ext * moon_glare_dim);
}

fn eval_horizon_fog_color(ray_dir: vec3f) -> vec3f {
    let dir = safe_normalize(ray_dir, vec3f(0.0, 0.0, -1.0));
    if atmos_on() {
        let h_atm = atmos_horizon(dir);
        let night = outdoor.night_sky.w;
        if night > 0.0 {
            return mix(h_atm, outdoor.horizon_cov.rgb * 0.62, night);
        }
        return h_atm;
    }
    let sun_dir = safe_sun_dir();
    let cos_sun = max(dot(dir, sun_dir), 0.0);
    let horizon = outdoor.horizon_cov.rgb * 0.62;
    let sun_col = outdoor.suncol_cspeed.rgb;
    let night = outdoor.night_sky.w;
    if night > 0.0 {
        let moon_dir = safe_normalize(outdoor.moon_dir_phase.xyz, vec3f(0.0, 0.5, -0.866));
        let cos_moon = max(dot(dir, moon_dir), 0.0);
        let day_glow = sun_col * pow(cos_sun, 6.0) * 0.16 * (1.0 - night);
        let moon_glow = vec3f(0.56, 0.72, 1.0) * pow(cos_moon, 6.0) * 0.035 * outdoor.night_sky.y * night;
        return horizon + day_glow + moon_glow;
    }
    return horizon + sun_col * pow(cos_sun, 6.0) * 0.16;
}

fn eval_aerial_fog(color: vec3f, world_pos: vec3f, ray_dir: vec3f) -> vec3f {
    let dens = outdoor.snow_fogdens.w;
    if dens <= 0.00001 {
        return color;
    }
    let dist = length(world_pos - outdoor.cam_pos_time.xyz);
    let eff_dist = max(dist - outdoor.wind_fogstart.z, 0.0);
    let height_above_water = max(world_pos.y - outdoor.shallow_wlevel.w, 0.0);
    let height_factor = mix(1.0, 0.52, saturate(height_above_water / 28.0));
    let fog_t = 1.0 - exp(-eff_dist * dens * height_factor);
    let fog_col = eval_horizon_fog_color(ray_dir);
    return mix(color, fog_col, saturate(fog_t * 0.92));
}

fn eval_sky_and_mountains(ray_in: vec3f) -> vec3f {
    return eval_sky(ray_in, 1.0);
}

fn eval_sky(ray_in: vec3f, sun_disc: f32) -> vec3f {
    return eval_sky_cov(ray_in, sun_disc, saturate(outdoor.horizon_cov.w));
}

// `sun_disc` scales the solar disc + corona (0 when baking the IBL cube: the sun is the direct
// light, so keeping its disc in the environment would count it twice).
fn eval_sky_cov(ray_in: vec3f, sun_disc: f32, cloud_cov: f32) -> vec3f {
    let dir = select(vec3f(0.0, 1.0, 0.0), normalize(ray_in), dot(ray_in, ray_in) > 1e-8);
    let sun_dir = safe_sun_dir();
    let time = outdoor.cam_pos_time.w;

    // Calibrated linear-HDR sky radiance so ACES Filmic + bloom_threshold (~0.95)
    // renders vivid cerulean sky & fluffy crisp clouds while ONLY the sun disk blooms.
    // With the physically based atmosphere the gradient, the sun glow and the colours the painted
    // clouds and mountains are lit with all come from the sky-view LUT and the sun at the camera.
    let atm = atmos_on();
    let night = outdoor.night_sky.w;
    var zenith = outdoor.zenith_sunint.rgb * 0.62;
    let sun_intensity = outdoor.zenith_sunint.w;
    var horizon = outdoor.horizon_cov.rgb * 0.62;
    var sun_col = outdoor.suncol_cspeed.rgb;
    if atm {
        zenith = atmos_sky(vec3f(0.0, 1.0, 0.0));
        horizon = atmos_horizon(dir);
        // radiance of a white Lambertian surface facing the sun (painted cloud tops, snow)
        sun_col = outdoor.atmos_ground.rgb / 3.14159265;
        if night > 0.0 {
            zenith = mix(zenith, outdoor.zenith_sunint.rgb * 0.62, night);
            horizon = mix(horizon, outdoor.horizon_cov.rgb * 0.62, night);
            sun_col = mix(sun_col, outdoor.suncol_cspeed.rgb, night);
        }
    }
    let cloud_speed = outdoor.suncol_cspeed.w;
    let mtn_tint = outdoor.mtn_mheight.rgb * 0.68;
    let mtn_height = outdoor.mtn_mheight.w;
    let snow_tint = outdoor.snow_fogdens.rgb * 0.72;

    // 1. Rayleigh zenith-to-horizon sky gradient + subtle sunlit horizon airglow
    let up = saturate(dir.y);
    var sky: vec3f;
    let cos_sun = max(dot(dir, sun_dir), 0.0);
    if atm {
        // Sky-view LUT (single + multiple scattering, Mie glow included) and the solar disc:
        // the sun at the camera spread over the disc's solid angle, limb-darkened, capped.
        sky = atmos_sky(dir);
        let r = outdoor.atmos_geo.z;
        let ang = acos(clamp(dot(dir, sun_dir), -1.0, 1.0));
        let day_disc_fade = select(1.0, 1.0 - smoothstep(0.05, 0.55, night), night > 0.0);
        if sun_disc > 0.0 && day_disc_fade > 0.0 && ang < r * 1.2 && dir.y > -0.02 {
            let x = saturate(ang / r);
            let limb = 1.0 - 0.6 * (1.0 - sqrt(max(1.0 - x * x, 0.0)));
            let edge = 1.0 - smoothstep(r * 0.9, r * 1.1, ang);
            let omega = 3.14159265 * r * r;
            let disc = min(outdoor.atmos_ground.rgb / omega, vec3f(outdoor.atmos_ground.w));
            sky += disc * limb * edge * sun_disc * day_disc_fade;
        }
        if night > 0.0 {
            let night_zenith = outdoor.zenith_sunint.rgb * 0.62;
            let night_horizon = outdoor.horizon_cov.rgb * 0.62;
            var night_sky_grad = mix(night_horizon, night_zenith, pow(up, 0.38));
            if dir.y < 0.0 {
                let below = saturate(-dir.y * 2.5);
                night_sky_grad = mix(night_sky_grad, night_horizon * 0.42, below);
            }
            sky = mix(sky, night_sky_grad, night);
        }
    } else {
    let t_grad = pow(up, 0.34);
    sky = mix(horizon, zenith, t_grad);
    let airglow_scale = select(1.0, 1.0 - night, night > 0.0);
    let airglow = pow(1.0 - up, 8.0) * 0.22 * airglow_scale;
    sky = mix(sky, horizon * 1.10 + vec3f(0.02, 0.015, 0.005), airglow);
    if dir.y < 0.0 {
        let below = saturate(-dir.y * 2.5);
        sky = mix(sky, horizon * 0.42, below);
    }

    // 2. Warm Mie forward scattering + crisp HDR solar disc & bloom corona
    let sun_scatter_fade = select(1.0, 1.0 - smoothstep(0.05, 0.65, night), night > 0.0);
    let mie_broad = pow(cos_sun, 6.0) * 0.20 * (0.40 + 0.60 * (1.0 - up)) * sun_scatter_fade;
    let disc_deg = outdoor.layer_scale_b.z;
    if disc_deg > 0.0 {
        // Physical-size disc with limb darkening (I(mu) = 1 - 0.6 (1 - mu)) and a tight aureole;
        // the disc radiance scales with the inverse of its solid angle so a small disc stays as
        // bright in total as the legacy one.
        let ang = acos(clamp(dot(dir, sun_dir), -1.0, 1.0));
        let r = radians(disc_deg);
        let x = saturate(ang / r);
        let limb = 1.0 - 0.6 * (1.0 - sqrt(max(1.0 - x * x, 0.0)));
        let edge = 1.0 - smoothstep(r * 0.9, r * 1.1, ang);
        let disc = edge * limb * min(1.6 / max(disc_deg * disc_deg, 1e-4), 400.0);
        let aureole = exp(-ang / (r * 4.0)) * 0.35 + pow(cos_sun, 400.0) * 0.25;
        sky += sun_col * mie_broad + sun_col * (sun_intensity * sun_disc * sun_scatter_fade) * disc + sun_col * aureole * (sun_disc * sun_scatter_fade);
    } else {
        let mie_tight = pow(cos_sun, 42.0) * 0.55 * sun_scatter_fade;
        let sun_disk = smoothstep(0.9982, 0.9994, cos_sun);
        let sun_corona = smoothstep(0.990, 0.9992, cos_sun) * 0.28;
        sky += sun_col * (mie_broad + mie_tight) + sun_col * (sun_intensity * sun_disc * sun_scatter_fade) * (sun_disk + sun_corona);
    }
    }

    // 2b. Night Sky: 3-tier 3D starfield, Milky Way dust band, Moon disc + lunar phase + silver halo.
    // Composited BEFORE clouds and mountains so both naturally occlude stars and the Moon.
    if night > 0.0 {
        let star_int = outdoor.night_sky.x;
        let moon_int = outdoor.night_sky.y;
        let moon_r = max(outdoor.night_sky.z, 0.008);
        let moon_dir = safe_normalize(outdoor.moon_dir_phase.xyz, vec3f(0.0, 0.5, -0.866));
        let moon_phase = outdoor.moon_dir_phase.w;

        // 3D starfield + subtle diagonal Milky Way
        sky += eval_starfield_and_milky_way(dir, moon_dir, star_int, moon_int, time);

        // Soft silver atmospheric moon halo (visible above horizon)
        let moon_up_vis = smoothstep(-0.04, 0.06, moon_dir.y);
        if moon_int > 0.001 && moon_up_vis > 0.0 {
            let cos_m = max(dot(dir, moon_dir), 0.0);
            let ang_m = acos(clamp(dot(dir, moon_dir), -1.0, 1.0));
            let halo_wide = pow(cos_m, 16.0) * 0.014 * (0.45 + 0.55 * (1.0 - up));
            let halo_tight = exp(-ang_m / max(moon_r * 3.8, 0.04)) * 0.055;
            let halo_col = vec3f(0.62, 0.78, 1.0);
            sky += halo_col * ((halo_wide + halo_tight) * moon_int * moon_up_vis * smoothstep(-0.02, 0.05, dir.y));

            // Crisp lunar disc with physically shaded lunar phase + maria surface detail (gated by sun_disc)
            if sun_disc > 0.0 && ang_m < moon_r * 1.15 && dir.y > -0.02 {
                let m_right = safe_normalize(cross(vec3f(0.0, 1.0, 0.0), moon_dir), vec3f(1.0, 0.0, 0.0));
                let m_up = cross(moon_dir, m_right);
                let u = dot(dir, m_right) / moon_r;
                let v = dot(dir, m_up) / moon_r;
                let r2 = u * u + v * v;
                let rad = sqrt(r2);
                let disc_edge = 1.0 - smoothstep(0.93, 1.03, rad);
                let nz = sqrt(max(1.0 - min(r2, 1.0), 0.0));
                let n_sphere = vec3f(u, v, nz);

                // Phase lighting direction: 0.5 = full moon, 0/1 = new moon.
                let phase_ang = (moon_phase - 0.5) * 6.28318531;
                let l_phase = normalize(vec3f(sin(phase_ang), 0.10 * sin(phase_ang), cos(phase_ang)));
                let ndl_m = dot(n_sphere, l_phase);
                let terminator = smoothstep(0.0, 0.18, ndl_m);
                let lommel = 0.65 + 0.35 * pow(max(ndl_m, 0.0), 0.42);
                let lit_m = terminator * lommel;
                let earthshine = 0.026 * (1.0 - terminator);

                // Procedural lunar maria & highland albedo variation
                let maria = vnoise3(n_sphere * 3.1 + vec3f(1.4, -0.8, 2.7)) * 0.65
                    + vnoise3(n_sphere * 7.6 + vec3f(-2.1, 3.4, 0.9)) * 0.35;
                let moon_albedo = mix(vec3f(0.55, 0.58, 0.64), vec3f(0.96, 0.97, 1.0), smoothstep(0.36, 0.66, maria));
                let limb_m = 0.86 + 0.14 * nz;
                let moon_rad = moon_albedo * ((lit_m * 3.6 + earthshine) * moon_int * limb_m) * vec3f(0.93, 0.96, 1.0);
                let horiz_clip = smoothstep(-0.01, 0.03, dir.y) * moon_up_vis;
                // Opaque lunar globe occludes background stars even across the unlit crescent side.
                sky = mix(sky, moon_rad, disc_edge * horiz_clip * sun_disc);
            }
        }
    }

    // 3. Fluffy Volumetric-Looking Cumulus Clouds with Self-Shadowing & Silver Lining
    if dir.y > 0.015 && cloud_cov > 0.01 {
        let dome_uv = dir.xz / (dir.y + 0.16) * 0.65;
        let wind_off = safe_wind_dir() * (time * cloud_speed * 2.6);
        let cuv = dome_uv + wind_off;

        let base_n = fbm5(cuv * 1.15);
        let detail_n = fbm4(cuv * 2.85 + wind_off * 0.35 + vec2f(17.3, -9.1));
        let raw_d = base_n * 0.74 + detail_n * 0.26;
        let thresh = mix(0.68, 0.38, cloud_cov);
        let density = smoothstep(thresh, thresh + 0.14, raw_d);

        if density > 0.002 {
            // Directional optical-depth sample shifted toward the active celestial body (Sun or Moon)
            var light_dir = sun_dir;
            if night > 0.0 {
                let m_dir = safe_normalize(outdoor.moon_dir_phase.xyz, vec3f(0.0, 0.5, -0.866));
                light_dir = safe_normalize(mix(sun_dir, m_dir, night), sun_dir);
            }
            let sun_step = light_dir.xz / (max(light_dir.y, 0.25) + 0.32) * 0.16;
            let sh_base = fbm4((cuv + sun_step) * 1.15);
            let sh_det = fbm4((cuv + sun_step) * 2.85 + wind_off * 0.35 + vec2f(17.3, -9.1));
            let sh_d = smoothstep(thresh, thresh + 0.14, sh_base * 0.74 + sh_det * 0.26);
            let lit_t = saturate(1.0 - (sh_d - density * 0.32) * 1.45);

            var cloud_col: vec3f;
            if night > 0.0 {
                let day_top = mix(vec3f(0.76, 0.79, 0.84), sun_col * 0.90, 0.48);
                let day_belly = mix(zenith * 0.68 + vec3f(0.11, 0.14, 0.21), horizon * 0.65, 0.45);
                let day_silver = pow(cos_sun, 12.0) * (1.0 - density * 0.48) * 0.65 * sun_col;
                let day_col = mix(day_belly, day_top, smoothstep(0.12, 0.90, lit_t)) + day_silver;

                let m_dir = safe_normalize(outdoor.moon_dir_phase.xyz, vec3f(0.0, 0.5, -0.866));
                let cos_m = max(dot(dir, m_dir), 0.0);
                let moon_int = outdoor.night_sky.y;
                let n_belly = mix(zenith * 0.75 + vec3f(0.0012, 0.0024, 0.0055), horizon * 0.55, 0.45);
                let n_top = n_belly + vec3f(0.018, 0.028, 0.048) * (0.30 + 0.70 * moon_int);
                let n_silver = pow(cos_m, 12.0) * (1.0 - density * 0.44) * 0.085 * moon_int * vec3f(0.68, 0.82, 1.0);
                let night_col = mix(n_belly, n_top, smoothstep(0.12, 0.90, lit_t)) + n_silver;
                cloud_col = mix(day_col, night_col, night);
            } else {
                let cloud_top = mix(vec3f(0.76, 0.79, 0.84), sun_col * 0.90, 0.48);
                let cloud_belly = mix(zenith * 0.68 + vec3f(0.11, 0.14, 0.21), horizon * 0.65, 0.45);
                let silver = pow(cos_sun, 12.0) * (1.0 - density * 0.48) * 0.65 * sun_col;
                cloud_col = mix(cloud_belly, cloud_top, smoothstep(0.12, 0.90, lit_t)) + silver;
            }
            cloud_col = mix(horizon, cloud_col, smoothstep(0.02, 0.22, dir.y));

            let horiz_fade = smoothstep(0.015, 0.14, dir.y);
            sky = mix(sky, cloud_col, saturate(density * horiz_fade * 0.92));
        }
    }

    // 4. 360° Seamless Three-Layer Snow-Capped Alpine Mountain Ring
    if mtn_height > 0.001 && dir.y < mtn_height * 1.45 + 0.05 {
        let mtn_day_scale = select(1.0, mix(1.0, 0.10, night), night > 0.0);
        let az = select(0.0, atan2(dir.z, dir.x), dot(dir.xz, dir.xz) > 1e-8);
        let circle = vec2f(cos(az), sin(az));
        let d_eps = 0.016;
        let circle_eps = vec2f(cos(az + d_eps), sin(az + d_eps));
        let inward = vec3f(-circle.x, 0.0, -circle.y);
        let tangent = vec3f(-circle.y, 0.0, circle.x);
        let p_cyl = vec3f(circle.x, dir.y, circle.y);

        // Layer A: Far towering snow-capped alpine peaks
        let massif = 0.62 + 0.38 * vnoise(circle * 1.15 + vec2f(5.2, 2.7));
        let massif_eps = 0.62 + 0.38 * vnoise(circle_eps * 1.15 + vec2f(5.2, 2.7));
        let far_h = (0.28 + 0.72 * mountain_ridge(circle, 2.35, vec2f(3.7, 11.2))) * massif;
        let far_h_eps = (0.28 + 0.72 * mountain_ridge(circle_eps, 2.35, vec2f(3.7, 11.2))) * massif_eps;
        let far_elev = 0.016 + far_h * mtn_height;

        if dir.y < far_elev + 0.004 {
            let depth_below = max(far_elev - dir.y, 0.0);
            let rel_y = saturate(dir.y / max(far_elev, 0.001));
            let iso_eps = 0.012;
            let f0 = mountain_face_fbm(p_cyl, vec3f(2.1, 7.3, 4.9));
            let ft = mountain_face_fbm(p_cyl + tangent * iso_eps, vec3f(2.1, 7.3, 4.9));
            let fy = mountain_face_fbm(p_cyl + vec3f(0.0, iso_eps, 0.0), vec3f(2.1, 7.3, 4.9));
            let crest_w = exp(-depth_below * 34.0);
            let grad_t = mix(
                clamp((ft - f0) / iso_eps * 0.20, -1.1, 1.1),
                clamp((far_h_eps - far_h) / d_eps * 0.85, -1.3, 1.3),
                crest_w,
            );
            let grad_y = clamp(0.68 + (fy - f0) / iso_eps * 0.12, 0.35, 1.15);
            let slope_n = normalize(inward + vec3f(0.0, grad_y, 0.0) - tangent * grad_t);
            let ndl = saturate(dot(slope_n, sun_dir) * 0.82 + 0.18);

            // Smooth natural snowline with fine crag modulation
            let snow_mask = smoothstep(0.42, 0.78, rel_y + (f0 - 0.5) * 0.32 + (slope_n.y - 0.55) * 0.20);
            let rock_col = mtn_tint * mix(0.48, 1.24, ndl) * (0.86 + 0.28 * f0);
            let snow_shadow = mix(mtn_tint * 1.22, zenith * 0.78 + vec3f(0.24, 0.34, 0.52) * mtn_day_scale, 0.58);
            let snow_lit = snow_tint * (sun_col * 0.52 + vec3f(0.64) * mtn_day_scale);
            let snow_col = mix(snow_shadow, snow_lit, smoothstep(0.18, 0.82, ndl));

            var far_col = mix(rock_col, snow_col, snow_mask);
            let far_haze = mix(0.66, 0.20, pow(rel_y, 0.85));
            far_col = mix(far_col, horizon, far_haze);

            let far_edge = 1.0 - smoothstep(far_elev - 0.0018, far_elev + 0.0022, dir.y);
            sky = mix(sky, far_col, far_edge);
        }

        // Layer B: Mid-range rugged alpine ridges with high-crest snow dusting
        let mid_h = mountain_ridge(circle, 3.0, vec2f(-12.4, 6.8));
        let mid_h_eps = mountain_ridge(circle_eps, 3.0, vec2f(-12.4, 6.8));
        let mid_elev = 0.010 + mid_h * mtn_height * 0.64;

        if dir.y < mid_elev + 0.004 {
            let depth_below = max(mid_elev - dir.y, 0.0);
            let rel_y = saturate(dir.y / max(mid_elev, 0.001));
            let iso_eps = 0.012;
            let m0 = mountain_face_fbm(p_cyl * 1.25, vec3f(11.4, -3.2, 6.1));
            let mt = mountain_face_fbm((p_cyl + tangent * iso_eps) * 1.25, vec3f(11.4, -3.2, 6.1));
            let crest_w = exp(-depth_below * 38.0);
            let grad_t = mix(
                clamp((mt - m0) / iso_eps * 0.18, -1.0, 1.0),
                clamp((mid_h_eps - mid_h) / d_eps * 0.75, -1.1, 1.1),
                crest_w,
            );
            let slope_n = normalize(inward + vec3f(0.0, 0.72, 0.0) - tangent * grad_t);
            let ndl = saturate(dot(slope_n, sun_dir) * 0.78 + 0.22);

            let mid_rock = mix(mtn_tint * 0.82, vec3f(0.14, 0.21, 0.26) * mtn_day_scale, 0.30) * mix(0.46, 1.22, ndl) * (0.86 + 0.28 * m0);
            let dust_snow = smoothstep(0.72, 0.96, rel_y + (m0 - 0.5) * 0.24) * 0.55;
            let mid_snow = mix(mtn_tint * 1.18, snow_tint * (sun_col * 0.45 + vec3f(0.60) * mtn_day_scale), ndl);
            var mid_col = mix(mid_rock, mid_snow, dust_snow);
            mid_col = mix(mid_col, horizon, mix(0.62, 0.28, rel_y));

            let mid_edge = 1.0 - smoothstep(mid_elev - 0.0016, mid_elev + 0.0020, dir.y);
            sky = mix(sky, mid_col, mid_edge);
        }

        // Layer C: Near misty evergreen forested foothills
        let near_h = mountain_ridge(circle, 3.4, vec2f(21.4, -8.9));
        let near_h_eps = mountain_ridge(circle_eps, 3.4, vec2f(21.4, -8.9));
        let near_elev = 0.004 + near_h * mtn_height * 0.34;

        if dir.y < near_elev + 0.004 {
            let depth_below = max(near_elev - dir.y, 0.0);
            let rel_y = saturate(dir.y / max(near_elev, 0.001));
            let iso_eps = 0.012;
            let nr0 = mountain_face_fbm(p_cyl * 1.5, vec3f(14.3, -4.1, 8.2));
            let nr_t = mountain_face_fbm((p_cyl + tangent * iso_eps) * 1.5, vec3f(14.3, -4.1, 8.2));
            let crest_w = exp(-depth_below * 42.0);
            let grad_t = mix(
                clamp((nr_t - nr0) / iso_eps * 0.16, -0.8, 0.8),
                clamp((near_h_eps - near_h) / d_eps * 0.60, -0.9, 0.9),
                crest_w,
            );
            let slope_n = normalize(inward + vec3f(0.0, 0.80, 0.0) - tangent * grad_t);
            let ndl = saturate(dot(slope_n, sun_dir) * 0.72 + 0.28);

            let pine_base = mix(mtn_tint * 0.72, vec3f(0.08, 0.17, 0.11) * mtn_day_scale, 0.56);
            var near_col = pine_base * mix(0.50, 1.22, ndl) * (0.88 + 0.24 * nr0);
            near_col = mix(near_col, horizon, mix(0.56, 0.26, rel_y));

            let near_edge = 1.0 - smoothstep(near_elev - 0.0015, near_elev + 0.002, dir.y);
            sky = mix(sky, near_col, near_edge);
        }
    }

    return max(sky, vec3f(0.0));
}

// ============================================================================
// 1. Sky Pass (full-screen triangle at z = 1.0)
// ============================================================================

struct SkyOut {
    @builtin(position) pos: vec4f,
    @location(0) ndc: vec2f,
};

@vertex fn sky_vs(@builtin(vertex_index) vid: u32) -> SkyOut {
    let pts = array<vec2f, 3>(
        vec2f(-1.0, -1.0),
        vec2f( 3.0, -1.0),
        vec2f(-1.0,  3.0),
    );
    let ndc = pts[vid];
    return SkyOut(vec4f(ndc, 1.0, 1.0), ndc);
}

@fragment fn sky_fs(in: SkyOut) -> @location(0) vec4f {
    let p_near = outdoor.inv_view_proj * vec4f(in.ndc, 0.0, 1.0);
    let p_far = outdoor.inv_view_proj * vec4f(in.ndc, 0.9, 1.0);
    let w_near = p_near.xyz / p_near.w;
    let w_far = p_far.xyz / p_far.w;
    let ray_dir = safe_normalize(w_far - w_near, vec3f(0.0, 1.0, 0.0));
    if outdoor.hdri_params.x > 0.5 {
        // Never expose the HDRI below the horizon (v > 0.5): clamp the HDRI sample strictly to
        // the upper hemisphere and transition any below-horizon ray into the atmosphere ground
        // hemisphere colour so photographed HDRI ground can never leak through.
        let sky_dir = safe_normalize(vec3f(ray_dir.x, max(ray_dir.y, 0.0), ray_dir.z), vec3f(0.0, 0.0, -1.0));
        let uv = hdri_uv(sky_dir);
        let uv_upper = vec2f(uv.x, min(uv.y, 0.4995));
        var sky = textureSampleLevel(sky_hdri_tex, sky_hdri_sampler, uv_upper, 0.0).rgb * outdoor.hdri_params.w;
        if ray_dir.y < 0.0 {
            let below = smoothstep(0.0, 0.08, -ray_dir.y);
            let ground = select(
                eval_horizon_fog_color(sky_dir) * 0.42,
                dynamic_lights.ground_hemi.rgb,
                dot(dynamic_lights.ground_hemi.rgb, vec3f(1.0)) > 1e-4,
            );
            sky = mix(sky, ground, below);
        }
        return vec4f(max(sky, vec3f(0.0)), 1.0);
    }
    let sky = eval_sky_and_mountains(ray_dir);
    return vec4f(sky, 1.0);
}

// Sky IBL bake: one cube face per instance (face = instance index), no sun disc; directions
// below the horizon blend to the atmosphere's ground colour (hemisphere ground term).
struct SkyCubeOut {
    @builtin(position) pos: vec4f,
    @location(0) @interpolate(flat) face: u32,
};

@vertex fn sky_cube_vs(@builtin(vertex_index) vid: u32, @builtin(instance_index) face: u32) -> SkyCubeOut {
    let pts = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
    return SkyCubeOut(vec4f(pts[vid], 0.0, 1.0), face);
}

@fragment fn sky_cube_fs(in: SkyCubeOut) -> @location(0) vec4f {
    let size = f32(textureDimensions(env_cube).x);
    let dir = cube_dir(in.face, in.pos.xy / size * 2.0 - vec2f(1.0));
    // Fill from sky *and* clouds: when the volumetric layer replaces the painted cumulus on screen
    // (coverage 0 there), the IBL still bakes the painted cumulus at the layer's coverage, so
    // the diffuse SH and the reflections see a broken-cloud sky instead of a clear one.
    var c = eval_sky_cov(dir, 0.0, max(saturate(outdoor.horizon_cov.w), saturate(outdoor.water_refr.z)));
    if outdoor.hdri_tint.w > 0.5 {
        // Keep the calibrated upper-hemisphere luminance of the analytic/atmosphere sky while
        // tinting its chromaticity to the HDRI upper-hemisphere mean factor.
        let lum = dot(c, vec3f(0.2126, 0.7152, 0.0722));
        c = vec3f(lum) * outdoor.hdri_tint.rgb;
    }
    c = mix(c, dynamic_lights.ground_hemi.rgb, smoothstep(0.0, 0.12, -dir.y));
    return vec4f(c, 1.0);
}

// ============================================================================
// 2. Multi-Biome Procedural PBR Terrain + Directional Shadow Caster
// ============================================================================

struct TerrainIn {
    @location(0) pos: vec3f,
    @location(1) normal: vec3f,
    @location(2) weights: vec4f, // [grass, road_cobble, sand_shore, forest_litter]
    @location(3) extra: vec4f,   // [height_above_water, ao, wetness, macro_var]
};

// Snow cover set by the chunked terrain before shading: rgb = albedo, a = amount (0 = none).
var<private> terrain_snow: vec4f = vec4f(0.0);
// 1 on the chunked (kilometre-scale) terrain: enables distance macro tiling of the rock layer.
var<private> terrain_macro: f32 = 0.0;
// Optional spline river wetness (0 whenever terrain.river is absent; never affects legacy worlds).
var<private> terrain_river_bed: f32 = 0.0;
// Signed height from the river plane at the rendered terrain fragment.
var<private> terrain_river_height: f32 = 0.0;

// Opt-in riverbed: fine gravel is a filtered detail normal, not a cobble lattice.
// A coarser fbm gravel colour reads inside the bars at review distance and fades
// before the far field. Medium and rare large crowns stay on the close bars only.
fn river_apply_pebbles(
    p: vec3f,
    fw: f32,
    n_geom: vec3f,
    albedo: ptr<function, vec3f>,
    rough: ptr<function, f32>,
    n: ptr<function, vec3f>,
) {
    if terrain_river_bed <= 0.001 {
        return;
    }
    let bed_mask = smoothstep(0.14, 0.72, terrain_river_bed);
    if bed_mask <= 0.001 {
        return;
    }
    let xz = p.xz;
    let warp = vec2f(
        terrain_fbm4(xz * 0.17 + vec2f(2.1, 8.4), fw * 0.17),
        terrain_fbm4(xz * 0.17 + vec2f(-6.2, 3.3), fw * 0.17),
    ) - vec2f(0.5);
    // ~11 m bars. Low bar is bare sand, so the bed is not a continuous stone carpet.
    let bar_n = terrain_fbm4(xz * 0.09 + warp * 1.6 + vec2f(4.2, -1.7), fw * 0.09);
    let bar = smoothstep(0.40, 0.64, bar_n);

    let sand_a = terrain_fbm4(xz * 1.6 + vec2f(1.2, -4.4), fw * 1.6);
    let sand_b = terrain_fbm4(xz * 6.5 + vec2f(-8.0, 2.2), fw * 6.5);
    var bed_col = mix(vec3f(0.36, 0.31, 0.22), vec3f(0.50, 0.42, 0.28), sand_a);
    bed_col = mix(bed_col, vec3f(0.30, 0.33, 0.34), sand_b * 0.45);
    var bed_rough = mix(0.82, 0.40, sand_a);
    bed_rough = mix(bed_rough, 0.90, smoothstep(0.62, 0.86, sand_b) * 0.35);
    let moss_bed = smoothstep(0.74, 0.90, terrain_fbm4(xz * 0.31 + vec2f(9.0, 2.0), fw * 0.31));
    bed_col = mix(bed_col, vec3f(0.15, 0.23, 0.12), moss_bed * bar * 0.70);
    bed_rough = mix(bed_rough, 0.88, moss_bed * bar * 0.55);
    var bump = vec2f(0.0);

    // Gravel bars have to stay darker than the sand after the water multiply.
    // The previous mix sat in the same luminance as the sand and disappeared.
    // High bar only, so the bed keeps pale empty patches. fbm, not a crown lattice.
    let bar_tex = smoothstep(0.46, 0.68, bar_n);
    let g_read = 1.0 - smoothstep(0.50, 1.05, fw);
    if g_read > 0.01 && bar_tex > 0.01 {
        let gc = terrain_fbm4(xz * 3.1 + vec2f(6.2, -3.1), fw * 3.1);
        let gw = terrain_fbm4(xz * 1.35 + vec2f(-2.4, 8.8), fw * 1.35);
        var gravel_c = mix(vec3f(0.05, 0.06, 0.07), vec3f(0.28, 0.18, 0.09), gc);
        gravel_c = mix(gravel_c, vec3f(0.08, 0.14, 0.07), smoothstep(0.70, 0.90, gw));
        gravel_c *= 0.70 + 0.60 * gc;
        let amount = bar_tex * g_read;
        bed_col = mix(bed_col, gravel_c, amount);
        bed_rough = mix(bed_rough, mix(0.28, 0.92, gc), amount);
        let ns = 4.2;
        let nfw = fw * ns;
        let nfade = g_read * (1.0 - smoothstep(0.80, 2.6, nfw));
        if nfade > 0.01 {
            let np = xz * ns + vec2f(1.4, -6.6);
            let eps_g = 0.35;
            let gh0 = terrain_fbm4(np, nfw);
            let ghx = terrain_fbm4(np + vec2f(eps_g, 0.0), nfw);
            let ghz = terrain_fbm4(np + vec2f(0.0, eps_g), nfw);
            bump += vec2f(gh0 - ghx, gh0 - ghz) * (3.4 * nfade * bar_tex);
        }
    }

    // Smallest grade: 3–6 cm grit. Footprint fades it before it can read as dots.
    let g_scale = 28.0;
    let g_fw = fw * g_scale;
    let g_fade = 1.0 - smoothstep(0.55, 2.4, g_fw);
    if g_fade > 0.01 {
        let gp = xz * g_scale + vec2f(3.3, -9.1);
        let eps_n = 0.45;
        let h0 = terrain_fbm4(gp, g_fw);
        let hx = terrain_fbm4(gp + vec2f(eps_n, 0.0), g_fw);
        let hz = terrain_fbm4(gp + vec2f(0.0, eps_n), g_fw);
        bump += vec2f(h0 - hx, h0 - hz) * (2.6 * g_fade);
        // Colour grain of the same grade. It fades before the mid range, so it cannot become dots.
        let grit_fade = 1.0 - smoothstep(0.02, 0.08, fw);
        if grit_fade > 0.01 {
            let grit = terrain_fbm4(xz * 9.5 + vec2f(4.4, -2.8), fw * 9.5);
            let grit_c = mix(vec3f(0.22, 0.26, 0.28), vec3f(0.55, 0.42, 0.26), grit);
            bed_col = mix(bed_col, grit_c, grit_fade * 0.62);
            bed_rough = mix(bed_rough, mix(0.35, 0.78, grit), grit_fade * 0.5);
        }
        let g2 = 18.0;
        let g2_fw = fw * g2;
        let g2_fade = 1.0 - smoothstep(0.45, 1.8, g2_fw);
        if g2_fade > 0.01 {
            let q = xz * g2 + vec2f(-12.4, 5.6);
            let q0 = terrain_fbm4(q, g2_fw);
            let qx = terrain_fbm4(q + vec2f(eps_n, 0.0), g2_fw);
            let qz = terrain_fbm4(q + vec2f(0.0, eps_n), g2_fw);
            bump += vec2f(q0 - qx, q0 - qz) * (0.9 * g2_fade);
            bed_col = mix(bed_col, bed_col * vec3f(0.90, 0.94, 0.88), (q0 - 0.5) * g2_fade);
        }
    }

    // Wetness falling off across the bank (not the fully wet channel) carries a few more crowns.
    let bankish = smoothstep(0.90, 0.35, terrain_river_bed);

    // Medium crowns, ~0.4 m, upper id tail only, partly buried in the sand.
    let med_fade = 1.0 - smoothstep(0.06, 0.28, fw);
    if med_fade > 0.01 && bar > 0.02 {
        let mp = xz * 2.35 + warp * 0.8 + vec2f(13.0, -4.0);
        let med = voronoi_cobble(mp);
        let id = med.y;
        let crown = smoothstep(0.62, 0.82, id);
        if crown > 0.02 {
            let dome = pow(smoothstep(0.22, 0.48, med.x), 1.35);
            let presence = dome * crown * bar * med_fade * (0.55 + 0.35 * bankish);
            let slate = vec3f(0.22, 0.28, 0.32);
            let granite = vec3f(0.50, 0.42, 0.32);
            let ochre = vec3f(0.55, 0.40, 0.22);
            let moss = vec3f(0.18, 0.28, 0.14);
            var stone_c = mix(slate, granite, smoothstep(0.15, 0.55, id));
            stone_c = mix(stone_c, ochre, smoothstep(0.55, 0.84, id));
            let moss_t = smoothstep(0.90, 0.98, id);
            stone_c = mix(stone_c, moss, moss_t);
            bed_col = mix(bed_col, stone_c * (0.76 + 0.28 * dome), saturate(presence));
            let stone_rough = mix(0.28, 0.82, fract(id * 7.13));
            bed_rough = mix(bed_rough, mix(stone_rough, 0.90, moss_t), saturate(presence));
            let eps = 0.08;
            let hx = pow(smoothstep(0.22, 0.48, voronoi_cobble(mp + vec2f(eps, 0.0)).x), 1.35);
            let hz = pow(smoothstep(0.22, 0.48, voronoi_cobble(mp + vec2f(0.0, eps)).x), 1.35);
            bump += vec2f(dome - hx, dome - hz) * (0.22 * crown * med_fade * bar);
        }
    }

    // Very few large cobbles, ~0.9 m, same bars.
    let big_fade = 1.0 - smoothstep(0.12, 0.55, fw);
    if big_fade > 0.01 && bar > 0.35 {
        let bp = xz * 1.05 + warp * 0.4 + vec2f(-9.0, 17.2);
        let big = voronoi_cobble(bp);
        let id = big.y;
        let crown = smoothstep(0.93, 0.985, id);
        if crown > 0.02 {
            let dome = pow(smoothstep(0.26, 0.52, big.x), 1.5);
            let presence = dome * crown * bar * big_fade * 0.85;
            var stone_c = mix(vec3f(0.24, 0.29, 0.33), vec3f(0.56, 0.44, 0.30), smoothstep(0.2, 0.8, id));
            stone_c = mix(stone_c, vec3f(0.16, 0.26, 0.13), smoothstep(0.96, 0.995, id));
            bed_col = mix(bed_col, stone_c * (0.74 + 0.26 * dome), saturate(presence));
            bed_rough = mix(bed_rough, 0.26 + 0.46 * fract(id * 3.7), saturate(presence));
            let eps = 0.12;
            let hx = pow(smoothstep(0.26, 0.52, voronoi_cobble(bp + vec2f(eps, 0.0)).x), 1.5);
            let hz = pow(smoothstep(0.26, 0.52, voronoi_cobble(bp + vec2f(0.0, eps)).x), 1.5);
            bump += vec2f(dome - hx, dome - hz) * (0.30 * crown * big_fade * bar);
        }
    }

    *albedo = mix(*albedo, bed_col, bed_mask);
    *rough = mix(*rough, clamp(bed_rough, 0.18, 0.92), bed_mask);
    if dot(bump, bump) > 1e-6 {
        let b_vec = vec3f(bump.x, 0.0, bump.y) * (0.55 * bed_mask);
        let b_tan = b_vec - n_geom * dot(b_vec, n_geom);
        *n = normalize(*n + b_tan);
    }
}

// Rock transition & layer height-blend controls set by the chunked terrain before shading:
// x = slope noise amplitude (rad, 0 = off), y = 1 / noise_scale_m,
// z = height-blend window (default 0.18), w = height-lerp mode (1 = material height / proxy, 0 = legacy).
override TERRAIN_ENHANCED: bool = false;
var<private> terrain_blend: vec4f = vec4f(0.0, 0.0, 0.18, 0.0);

// Forest canopy (P-14, docs/08 §8.3n) set by the chunked terrain before shading: rgb = canopy
// albedo (linear), a = canopy weight; `terrain_canopy_n.xyz` = canopy normal, w = occlusion of
// the ground under the forest (1 = open). Defaults leave every other terrain path unchanged.
var<private> terrain_canopy: vec4f = vec4f(0.0);
var<private> terrain_canopy_n: vec4f = vec4f(0.0, 1.0, 0.0, 1.0);
// Forest mask density at the shading point (debug classification); -1 = no forest data.
var<private> terrain_forest_density: f32 = -1.0;

// Far-terrain data-driven material stack (FAR-TERRAIN): when `terrain_far_blend > 0`,
// blends the distant terrain's surface (albedo, roughness, normal, ao) into the altitude- and
// slope-split rock/forest/grass/snow result with multi-scale normal detail before PBR lighting
// and ATMOS aerial perspective. Defaults to 0 so near/mesh terrain is bit-identical.
var<private> terrain_far_blend: f32 = 0.0;
var<private> terrain_far_albedo: vec3f = vec3f(0.0);
var<private> terrain_far_rough: f32 = 0.85;
var<private> terrain_far_normal: vec3f = vec3f(0.0, 1.0, 0.0);
var<private> terrain_far_ao: f32 = 1.0;
var<private> terrain_far_forest_w: f32 = 1.0;

fn apply_far_terrain(albedo: ptr<function, vec3f>, rough: ptr<function, f32>, n: ptr<function, vec3f>, ao: ptr<function, f32>) {
    let t = terrain_far_blend;
    if t <= 0.0 {
        return;
    }
    *albedo = mix(*albedo, terrain_far_albedo, t);
    *rough = mix(*rough, terrain_far_rough, t);
    *n = normalize(mix(*n, terrain_far_normal, t));
    *ao = mix(*ao, terrain_far_ao, t);
}

fn apply_canopy(albedo: ptr<function, vec3f>, rough: ptr<function, f32>, n: ptr<function, vec3f>, ao: ptr<function, f32>) {
    // Shade under the crowns: less sky light and a darker, litter-toned floor.
    *ao *= terrain_canopy_n.w;
    *albedo *= mix(vec3f(0.55, 0.5, 0.42), vec3f(1.0), terrain_canopy_n.w * 2.0 - 1.0);
    let c = terrain_canopy.a;
    if c <= 0.0 {
        return;
    }
    *albedo = mix(*albedo, terrain_canopy.rgb, c);
    *rough = mix(*rough, 0.82, c);
    *n = normalize(mix(*n, terrain_canopy_n.xyz, c));
    *ao = mix(*ao, 1.0, c * 0.7);
}

// Sun through the crowns, as the impostor tier adds it (`impostor.wgsl`), so both tiers match.
fn canopy_transmission(world: vec3f, n: vec3f, albedo: vec3f) -> vec3f {
    if terrain_far_blend <= 0.0 {
        if terrain_canopy.a <= 0.0 {
            return vec3f(0.0);
        }
        return foliage_transmission(world, n, albedo) * 0.8 * terrain_canopy.a;
    }
    let w = terrain_canopy.a * mix(1.0, terrain_far_forest_w, terrain_far_blend);
    if w <= 0.0 {
        return vec3f(0.0);
    }
    return foliage_transmission(world, n, albedo) * 0.8 * w;
}

// Offline forest-coverage classification (terrain debug bit 16): magenta = forest-biome ground
// that reads bare, yellow = forest-biome ground under canopy, dark grey = everything else.
fn forest_debug(lit: vec4f) -> vec4f {
    if (terrain_debug() & 16u) == 0u {
        return lit;
    }
    if terrain_forest_density < 0.3 {
        return vec4f(0.04, 0.04, 0.04, 1.0);
    }
    return select(vec4f(0.6, 0.0, 0.6, 1.0), vec4f(0.6, 0.6, 0.0, 1.0), terrain_canopy.a >= 0.5);
}

fn apply_snow(albedo: ptr<function, vec3f>, rough: ptr<function, f32>, n: ptr<function, vec3f>, n_geom: vec3f) {
    let s = terrain_snow.a;
    if s <= 0.0 {
        return;
    }
    *albedo = mix(*albedo, terrain_snow.rgb, s);
    *rough = mix(*rough, 0.6, s);
    *n = normalize(mix(*n, n_geom, s * 0.6));
}

struct TerrainOut {
    @builtin(position) clip: vec4f,
    @location(0) world: vec3f,
    @location(1) normal: vec3f,
    @location(2) weights: vec4f,
    @location(3) extra: vec4f,
};

@vertex fn terrain_shadow_vs(@location(0) pos: vec3f) -> @builtin(position) vec4f {
    return camera.view_proj * vec4f(pos, 1.0);
}

@vertex fn terrain_vs(v: TerrainIn) -> TerrainOut {
    let world = v.pos;
    return TerrainOut(
        camera.view_proj * vec4f(world, 1.0),
        world,
        v.normal,
        v.weights,
        v.extra,
    );
}


// ----------------------------------------------------------------------------
// Scanned-layer terrain: planar XZ for ground layers (with a second rotated, larger-scale sample
// to break tiling), triplanar for rock on slopes, height-blended transitions using the layer
// occlusion as a height proxy. All samples use explicit gradients so branches can skip layers.
// ----------------------------------------------------------------------------

// Preserve the original RGB/normal/ORM sampling and accumulation for worlds
// without an opt-in terrain mode. Extra height interpolation and bedrock
// projection belong to the enhanced path, not to legacy layer registers.
struct LayerSample { albedo: vec3f, n: vec3f, orm: vec3f };

// Offline profiling mask (0 in normal rendering): 1 flat, 2 no noise, 4 no layer textures,
// 8 simple lighting.
fn terrain_debug() -> u32 {
    return u32(outdoor.wind_fogstart.w);
}

// Terrain fbm: footprint-filtered (profiling hook: held at its mean when noise is ablated).
fn terrain_fbm4(p: vec2f, fw: f32) -> f32 {
    if (terrain_debug() & 2u) != 0u {
        return 0.5;
    }
    return fbm4_filtered(p, fw);
}

// Larger of the two screen-axis footprints of a world XZ position (metres per pixel).
fn xz_footprint(dpx: vec3f, dpy: vec3f) -> f32 {
    return max(length(dpx.xz), length(dpy.xz));
}

fn sample_layer_uv(layer: i32, uv: vec2f, gx_in: vec2f, gy_in: vec2f) -> LayerSample {
    if (terrain_debug() & 4u) != 0u {
        return LayerSample(vec3f(0.3, 0.3, 0.25), vec3f(0.0, 0.0, 1.0), vec3f(1.0, 0.8, 0.0));
    }
    // Temporal render scale: shrink the gradients by 2^bias (bias = log2(scale) <= 0).
    let k = exp2(realism.contact.z);
    let gx = gx_in * k;
    let gy = gy_in * k;
    let a = textureSampleGrad(layer_albedo, layer_sampler, uv, layer, gx, gy).rgb;
    let t = textureSampleGrad(layer_normal, layer_sampler, uv, layer, gx, gy).xyz * 2.0 - 1.0;
    let o = textureSampleGrad(layer_orm, layer_sampler, uv, layer, gx, gy).rgb;
    return LayerSample(a, t, o);
}

// Layer mean (last mip of albedo / ORM, flat tangent normal): what a layer filters to once a
// whole tile fits in a pixel, at two fetches and no normal map.
fn layer_mean(layer: i32) -> LayerSample {
    if (terrain_debug() & 4u) != 0u {
        return LayerSample(vec3f(0.3, 0.3, 0.25), vec3f(0.0, 0.0, 1.0), vec3f(1.0, 0.8, 0.0));
    }
    let a = textureSampleLevel(layer_albedo, layer_sampler, vec2f(0.5), layer, 16.0).rgb;
    let o = textureSampleLevel(layer_orm, layer_sampler, vec2f(0.5), layer, 16.0).rgb;
    return LayerSample(a, vec3f(0.0, 0.0, 1.0), o);
}

fn mix_layer(a: LayerSample, b: LayerSample, t: f32) -> LayerSample {
    return LayerSample(mix(a.albedo, b.albedo, t), mix(a.n, b.n, t), mix(a.orm, b.orm, t));
}

// Tiles per pixel the trilinear + 16x anisotropic filter resolves for a planar projection with
// these texture-space gradients (its mip level is log2 of this times the texture size).
fn filtered_tiles(gx: vec2f, gy: vec2f) -> f32 {
    let a = length(gx);
    let b = length(gy);
    return max(min(a, b), max(a, b) / 16.0) * exp2(realism.contact.z);
}

// Ground layer projected on XZ. Tangent-space GL normal: +x -> +X, +y (image up) -> -Z.
// `fw` is the XZ pixel footprint in metres (procedural noise filtering). Once a pixel covers
// a quarter to half a tile the texture is at its last mips: the layer fades to its mean and
// skips the texture (and normal map) fetches altogether.
fn sample_ground(layer: i32, p: vec3f, scale: f32, dpx: vec3f, dpy: vec3f, n_geom: vec3f, detile: bool, fw: f32) -> LayerSample {
    let far_t = smoothstep(0.25, 0.5, filtered_tiles(dpx.xz * scale, dpy.xz * scale));
    var s: LayerSample;
    if far_t >= 1.0 {
        s = layer_mean(layer);
    } else {
        var uv = p.xz * scale;
        let dx = dpx.xz * scale;
        let dy = dpy.xz * scale;
        // Bounded, distance-faded Parallax Occlusion Mapping for height-mapped cobble/road layer
        // (height packed into layer_orm.a; off when surface.parallax.x == 0 or weathering skipped).
        if layer == 1 && surface.flags.y != 0u && surface.parallax.x > 0.0 && (terrain_debug() & 4u) == 0u {
            let to_eye = outdoor.cam_pos_time.xyz - p;
            let dist = length(to_eye);
            let fade = 1.0 - smoothstep(surface.parallax.y, surface.parallax.z, dist);
            if fade > 0.01 {
                let v = to_eye / max(dist, 1e-4);
                let grazing = smoothstep(0.14, 0.45, max(v.y, 0.0));
                let relief = surface.parallax.x * scale * fade * grazing;
                if relief > 1e-4 {
                    let steps = u32(clamp(surface.parallax.w, 2.0, 16.0));
                    let step_uv = (-v.xz / max(v.y, 0.35)) * (relief / f32(steps));
                    var cur_uv = uv;
                    var cur_layer = 1.0;
                    let dl = 1.0 / f32(steps);
                    var h = textureSampleGrad(layer_orm, layer_sampler, cur_uv, layer, dx, dy).a;
                    var prev_h = h;
                    for (var i = 0u; i < steps; i++) {
                        if cur_layer <= h {
                            break;
                        }
                        prev_h = h;
                        cur_uv += step_uv;
                        cur_layer -= dl;
                        h = textureSampleGrad(layer_orm, layer_sampler, cur_uv, layer, dx, dy).a;
                    }
                    // One secant refinement step between the last two samples.
                    let after = h - cur_layer;
                    let before = prev_h - (cur_layer + dl);
                    let denom = after - before;
                    let w_sec = select(0.0, clamp(after / denom, 0.0, 1.0), abs(denom) > 1e-4);
                    uv = cur_uv - step_uv * w_sec;
                }
            }
        }
        // De-tile blend: rotated 37 degrees, 0.41x frequency, mixed by low-frequency noise.
        // Only the sample(s) the blend actually uses are fetched.
        var m = 0.0;
        if detile {
            m = smoothstep(0.30, 0.70, terrain_fbm4(p.xz * 0.045 + vec2f(f32(layer) * 7.3, 1.1), fw * 0.045));
        }
        if m < 1.0 {
            s = sample_layer_uv(layer, uv, dx, dy);
        }
        if detile && m > 0.0 {
            let rot = mat2x2f(0.7986, -0.6018, 0.6018, 0.7986);
            let k = scale * 0.41;
            let s2 = sample_layer_uv(layer, rot * (p.xz * k) + vec2f(0.37, 0.71), rot * (dpx.xz * k), rot * (dpy.xz * k));
            if m < 1.0 {
                s = LayerSample(mix(s.albedo, s2.albedo, m), mix(s.n, s2.n, m), mix(s.orm, s2.orm, m));
            } else {
                s = s2;
            }
        }
        if detile {
            s.n = normalize(s.n);
        }
        if far_t > 0.0 {
            s = mix_layer(s, layer_mean(layer), far_t);
        }
    }
    let n = normalize(vec3f(n_geom.x + s.n.x, n_geom.y * max(s.n.z, 0.2), n_geom.z - s.n.y));
    return LayerSample(s.albedo, n, s.orm);
}

// Triplanar with whiteout normal blending (fixes stretched projections on cliffs). Projections
// whose blend weight is below 2 % are not fetched (the rest are renormalised).
fn sample_triplanar(layer: i32, p: vec3f, scale: f32, dpx: vec3f, dpy: vec3f, n_geom: vec3f) -> LayerSample {
    var bw = pow(abs(n_geom), vec3f(4.0));
    bw = bw / max(bw.x + bw.y + bw.z, 1e-5);
    bw = select(bw, vec3f(0.0), bw < vec3f(0.02));
    bw = bw / max(bw.x + bw.y + bw.z, 1e-5);
    let flat_t = LayerSample(vec3f(0.0), vec3f(0.0, 0.0, 1.0), vec3f(0.0));
    var sx = flat_t;
    var sy = flat_t;
    var sz = flat_t;
    if bw.x > 0.0 {
        sx = sample_layer_uv(layer, p.zy * scale, dpx.zy * scale, dpy.zy * scale);
    }
    if bw.y > 0.0 {
        sy = sample_layer_uv(layer, p.xz * scale, dpx.xz * scale, dpy.xz * scale);
    }
    if bw.z > 0.0 {
        sz = sample_layer_uv(layer, p.xy * scale, dpx.xy * scale, dpy.xy * scale);
    }
    let sgn = select(vec3f(-1.0), vec3f(1.0), n_geom >= vec3f(0.0));
    var tx = vec3f(sx.n.x * sgn.x, sx.n.y, sx.n.z);
    var ty = vec3f(sy.n.x * sgn.y, sy.n.y, sy.n.z);
    var tz = vec3f(sz.n.x * -sgn.z, sz.n.y, sz.n.z);
    tx = vec3f(tx.xy + n_geom.zy, abs(tx.z) * n_geom.x);
    ty = vec3f(ty.xy + n_geom.xz, abs(ty.z) * n_geom.y);
    tz = vec3f(tz.xy + n_geom.xy, abs(tz.z) * n_geom.z);
    let n = normalize(tx.zyx * bw.x + ty.xzy * bw.y + tz.xyz * bw.z);
    return LayerSample(
        sx.albedo * bw.x + sy.albedo * bw.y + sz.albedo * bw.z,
        n,
        sx.orm * bw.x + sy.orm * bw.y + sz.orm * bw.z,
    );
}

// Large-tiling rock for kilometre-scale terrain. Once a macro tile spans fewer than ~12 pixels
// its horizontal strata repeat as visible stripes across whole mountainsides (and the fetches
// buy nothing), so it fades to the layer mean between 1/30 and 1/12 tile per pixel.
fn rock_macro(p: vec3f, scale: f32, dpx: vec3f, dpy: vec3f, n_geom: vec3f) -> LayerSample {
    let tiles = max(min(length(dpx), length(dpy)), max(length(dpx), length(dpy)) / 16.0) * scale;
    let far_t = smoothstep(1.0 / 30.0, 1.0 / 12.0, tiles * exp2(realism.contact.z));
    if far_t >= 1.0 {
        return rock_mean(n_geom);
    }
    let m = sample_triplanar(4, p, scale, dpx, dpy, n_geom);
    if far_t <= 0.0 {
        return m;
    }
    let f = rock_mean(n_geom);
    return LayerSample(mix(m.albedo, f.albedo, far_t), normalize(mix(m.n, f.n, far_t)), mix(m.orm, f.orm, far_t));
}

fn rock_mean(n_geom: vec3f) -> LayerSample {
    let f = layer_mean(4);
    return LayerSample(f.albedo, n_geom, f.orm);
}

// Rock layer (triplanar): the scan tiling near the camera, fading on kilometre-scale chunked
// terrain to a ~11x larger tiling so mountainsides do not show the repeat as a brick pattern
// (past 250 m only the large tiling is fetched), pulled toward weathered grey stone.
fn sample_rock(p: vec3f, scale: f32, dpx: vec3f, dpy: vec3f, n_geom: vec3f) -> LayerSample {
    var s = LayerSample(vec3f(0.0), vec3f(0.0), vec3f(0.0));
    let macro_t = terrain_macro * smoothstep(25.0, 250.0, length(p - outdoor.cam_pos_time.xyz));
    if macro_t < 1.0 {
        s = sample_triplanar(4, p, scale, dpx, dpy, n_geom);
    }
    if macro_t > 0.01 {
        let m = rock_macro(p, scale * 0.09, dpx, dpy, n_geom);
        if macro_t < 1.0 {
            s = LayerSample(mix(s.albedo, m.albedo, macro_t), normalize(mix(s.n, m.n, macro_t)), mix(s.orm, m.orm, macro_t));
        } else {
            s = m;
        }
    }
    // The cliff scan is warm red-brown; pull it toward weathered grey stone.
    let l = dot(s.albedo, vec3f(0.2126, 0.7152, 0.0722));
    s.albedo = mix(vec3f(l), s.albedo, 0.45) * vec3f(1.0, 0.97, 0.92);
    return s;
}

// Enhanced layer sampling mirrors the footprints and fades above, carrying
// an additional height channel through every blend.
struct HeightLayerSample { albedo: vec3f, n: vec3f, orm: vec3f, h: f32 };

fn sample_layer_uv_enhanced(layer: i32, uv: vec2f, gx_in: vec2f, gy_in: vec2f) -> HeightLayerSample {
    if (terrain_debug() & 4u) != 0u {
        return HeightLayerSample(vec3f(0.3, 0.3, 0.25), vec3f(0.0, 0.0, 1.0), vec3f(1.0, 0.8, 0.0), 1.0);
    }
    // Temporal render scale: shrink the gradients by 2^bias (bias = log2(scale) <= 0).
    let k = exp2(realism.contact.z);
    let gx = gx_in * k;
    let gy = gy_in * k;
    let a = textureSampleGrad(layer_albedo, layer_sampler, uv, layer, gx, gy).rgb;
    let t = textureSampleGrad(layer_normal, layer_sampler, uv, layer, gx, gy).xyz * 2.0 - 1.0;
    let o4 = textureSampleGrad(layer_orm, layer_sampler, uv, layer, gx, gy);
    var h = 0.0;
    if terrain_blend.w > 0.5 {
        // Real height map is packed in layer_orm.a when present (1x1 top mip < 0.995);
        // otherwise synthesize a relief stand-in from AO (low in crevices) + inverse roughness.
        let mean_a = textureSampleLevel(layer_orm, layer_sampler, vec2f(0.5), layer, 16.0).a;
        let h_proxy = clamp(o4.r * 0.65 + (1.0 - o4.g) * 0.35, 0.0, 1.0);
        h = select(h_proxy, o4.a, mean_a < 0.995);
    }
    return HeightLayerSample(a, t, o4.rgb, h);
}

// Layer mean (last mip of albedo / ORM, flat tangent normal): what a layer filters to once a
// whole tile fits in a pixel, at two fetches and no normal map.
fn layer_mean_enhanced(layer: i32) -> HeightLayerSample {
    if (terrain_debug() & 4u) != 0u {
        return HeightLayerSample(vec3f(0.3, 0.3, 0.25), vec3f(0.0, 0.0, 1.0), vec3f(1.0, 0.8, 0.0), 1.0);
    }
    let a = textureSampleLevel(layer_albedo, layer_sampler, vec2f(0.5), layer, 16.0).rgb;
    let o4 = textureSampleLevel(layer_orm, layer_sampler, vec2f(0.5), layer, 16.0);
    var h = 0.0;
    if terrain_blend.w > 0.5 {
        let h_proxy = clamp(o4.r * 0.65 + (1.0 - o4.g) * 0.35, 0.0, 1.0);
        h = select(h_proxy, o4.a, o4.a < 0.995);
    }
    return HeightLayerSample(a, vec3f(0.0, 0.0, 1.0), o4.rgb, h);
}

fn mix_layer_enhanced(a: HeightLayerSample, b: HeightLayerSample, t: f32) -> HeightLayerSample {
    return HeightLayerSample(mix(a.albedo, b.albedo, t), mix(a.n, b.n, t), mix(a.orm, b.orm, t), mix(a.h, b.h, t));
}

fn sample_ground_enhanced(layer: i32, p: vec3f, scale: f32, dpx: vec3f, dpy: vec3f, n_geom: vec3f, detile: bool, fw: f32) -> HeightLayerSample {
    let far_t = smoothstep(0.25, 0.5, filtered_tiles(dpx.xz * scale, dpy.xz * scale));
    var s: HeightLayerSample;
    if far_t >= 1.0 {
        s = layer_mean_enhanced(layer);
    } else {
        var uv = p.xz * scale;
        let dx = dpx.xz * scale;
        let dy = dpy.xz * scale;
        // Bounded, distance-faded Parallax Occlusion Mapping for height-mapped cobble/road layer
        // (height packed into layer_orm.a; off when surface.parallax.x == 0 or weathering skipped).
        if layer == 1 && surface.flags.y != 0u && surface.parallax.x > 0.0 && (terrain_debug() & 4u) == 0u {
            let to_eye = outdoor.cam_pos_time.xyz - p;
            let dist = length(to_eye);
            let fade = 1.0 - smoothstep(surface.parallax.y, surface.parallax.z, dist);
            if fade > 0.01 {
                let v = to_eye / max(dist, 1e-4);
                let grazing = smoothstep(0.14, 0.45, max(v.y, 0.0));
                let relief = surface.parallax.x * scale * fade * grazing;
                if relief > 1e-4 {
                    let steps = u32(clamp(surface.parallax.w, 2.0, 16.0));
                    let step_uv = (-v.xz / max(v.y, 0.35)) * (relief / f32(steps));
                    var cur_uv = uv;
                    var cur_layer = 1.0;
                    let dl = 1.0 / f32(steps);
                    var h = textureSampleGrad(layer_orm, layer_sampler, cur_uv, layer, dx, dy).a;
                    var prev_h = h;
                    for (var i = 0u; i < steps; i++) {
                        if cur_layer <= h {
                            break;
                        }
                        prev_h = h;
                        cur_uv += step_uv;
                        cur_layer -= dl;
                        h = textureSampleGrad(layer_orm, layer_sampler, cur_uv, layer, dx, dy).a;
                    }
                    // One secant refinement step between the last two samples.
                    let after = h - cur_layer;
                    let before = prev_h - (cur_layer + dl);
                    let denom = after - before;
                    let w_sec = select(0.0, clamp(after / denom, 0.0, 1.0), abs(denom) > 1e-4);
                    uv = cur_uv - step_uv * w_sec;
                }
            }
        }
        // De-tile blend: rotated 37 degrees, 0.41x frequency, mixed by low-frequency noise.
        // Only the sample(s) the blend actually uses are fetched.
        var m = 0.0;
        if detile {
            m = smoothstep(0.30, 0.70, terrain_fbm4(p.xz * 0.045 + vec2f(f32(layer) * 7.3, 1.1), fw * 0.045));
        }
        if m < 1.0 {
            s = sample_layer_uv_enhanced(layer, uv, dx, dy);
        }
        if detile && m > 0.0 {
            let rot = mat2x2f(0.7986, -0.6018, 0.6018, 0.7986);
            let k = scale * 0.41;
            let s2 = sample_layer_uv_enhanced(layer, rot * (p.xz * k) + vec2f(0.37, 0.71), rot * (dpx.xz * k), rot * (dpy.xz * k));
            if m < 1.0 {
                s = HeightLayerSample(mix(s.albedo, s2.albedo, m), mix(s.n, s2.n, m), mix(s.orm, s2.orm, m), mix(s.h, s2.h, m));
            } else {
                s = s2;
            }
        }
        if detile {
            s.n = normalize(s.n);
        }
        if far_t > 0.0 {
            s = mix_layer_enhanced(s, layer_mean_enhanced(layer), far_t);
        }
    }
    let n = normalize(vec3f(n_geom.x + s.n.x, n_geom.y * max(s.n.z, 0.2), n_geom.z - s.n.y));
    return HeightLayerSample(s.albedo, n, s.orm, s.h);
}

// Triplanar with whiteout normal blending (fixes stretched projections on cliffs). Projections
// whose blend weight is below 2 % are not fetched (the rest are renormalised).
fn sample_triplanar_enhanced(layer: i32, p: vec3f, scale: f32, dpx: vec3f, dpy: vec3f, n_geom: vec3f) -> HeightLayerSample {
    let bw = world_triplanar_weights(n_geom);
    let flat_t = HeightLayerSample(vec3f(0.0), vec3f(0.0, 0.0, 1.0), vec3f(0.0), 0.0);
    var sx = flat_t;
    var sy = flat_t;
    var sz = flat_t;
    if bw.x > 0.0 {
        sx = sample_layer_uv_enhanced(layer, p.zy * scale, dpx.zy * scale, dpy.zy * scale);
    }
    if bw.y > 0.0 {
        sy = sample_layer_uv_enhanced(layer, p.xz * scale, dpx.xz * scale, dpy.xz * scale);
    }
    if bw.z > 0.0 {
        sz = sample_layer_uv_enhanced(layer, p.xy * scale, dpx.xy * scale, dpy.xy * scale);
    }
    let n = world_triplanar_normal(n_geom, bw, sx.n, sy.n, sz.n);
    return HeightLayerSample(
        sx.albedo * bw.x + sy.albedo * bw.y + sz.albedo * bw.z,
        n,
        sx.orm * bw.x + sy.orm * bw.y + sz.orm * bw.z,
        sx.h * bw.x + sy.h * bw.y + sz.h * bw.z,
    );
}

// Large-tiling rock for kilometre-scale terrain. Once a macro tile spans fewer than ~12 pixels
// its horizontal strata repeat as visible stripes across whole mountainsides (and the fetches
// buy nothing), so it fades to the layer mean between 1/30 and 1/12 tile per pixel.
fn rock_macro_enhanced(p: vec3f, scale: f32, dpx: vec3f, dpy: vec3f, n_geom: vec3f) -> HeightLayerSample {
    let tiles = max(min(length(dpx), length(dpy)), max(length(dpx), length(dpy)) / 16.0) * scale;
    let far_t = smoothstep(1.0 / 30.0, 1.0 / 12.0, tiles * exp2(realism.contact.z));
    if far_t >= 1.0 {
        return rock_mean_enhanced(n_geom);
    }
    let m = sample_triplanar_enhanced(4, p, scale, dpx, dpy, n_geom);
    if far_t <= 0.0 {
        return m;
    }
    let f = rock_mean_enhanced(n_geom);
    return HeightLayerSample(
        mix(m.albedo, f.albedo, far_t),
        normalize(mix(m.n, f.n, far_t)),
        mix(m.orm, f.orm, far_t),
        mix(m.h, f.h, far_t),
    );
}

fn rock_mean_enhanced(n_geom: vec3f) -> HeightLayerSample {
    let f = layer_mean_enhanced(4);
    return HeightLayerSample(f.albedo, n_geom, f.orm, f.h);
}

// Rock layer (triplanar): the scan tiling near the camera, fading on kilometre-scale chunked
// terrain to a ~11x larger tiling so mountainsides do not show the repeat as a brick pattern
// (past 250 m only the large tiling is fetched), pulled toward weathered grey stone.
fn sample_rock_enhanced(p: vec3f, scale: f32, dpx: vec3f, dpy: vec3f, n_geom: vec3f) -> HeightLayerSample {
    var s = HeightLayerSample(vec3f(0.0), vec3f(0.0), vec3f(0.0), 0.0);
    let macro_t = terrain_macro * smoothstep(25.0, 250.0, length(p - outdoor.cam_pos_time.xyz));
    if macro_t < 1.0 {
        s = sample_triplanar_enhanced(4, p, scale, dpx, dpy, n_geom);
    }
    if macro_t > 0.01 {
        let m = rock_macro_enhanced(p, scale * 0.09, dpx, dpy, n_geom);
        if macro_t < 1.0 {
            s = HeightLayerSample(
                mix(s.albedo, m.albedo, macro_t),
                normalize(mix(s.n, m.n, macro_t)),
                mix(s.orm, m.orm, macro_t),
                mix(s.h, m.h, macro_t),
            );
        } else {
            s = m;
        }
    }
    // The cliff scan is warm red-brown; pull it toward weathered grey stone.
    let l = dot(s.albedo, vec3f(0.2126, 0.7152, 0.0722));
    s.albedo = mix(vec3f(l), s.albedo, 0.45) * vec3f(1.0, 0.97, 0.92);
    return s;
}

// Cold limestone for opt-in bedrock. Keep limestone_grade, bedrock_warp,
// bedrock_bed and bedrock_shade identical to model.wgsl. limestone_grade
// also matches lighting_lint::limestone_grade. The grade does not paint red
// courses orange. Bed darkening, the warp and the break along a course are
// not in the lint.
fn scan_soil_joint(raw: vec3f) -> f32 {
    let lum = dot(raw, vec3f(0.2126, 0.7152, 0.0722));
    let red = raw.r - max(raw.g, raw.b);
    return smoothstep(0.16, 0.21, red) * smoothstep(0.38, 0.26, lum);
}

fn limestone_grade(raw: vec3f) -> vec3f {
    let lum = dot(raw, vec3f(0.2126, 0.7152, 0.0722));
    let tone = clamp(0.325 + (lum - 0.10) * 0.25, 0.31, 0.34);
    return tone * vec3f(0.96, 0.98, 1.02);
}

fn bedrock_warp(p: vec3f) -> vec3f {
    let a = sin(p.x * 0.16 + p.z * 0.11);
    let b = sin(p.x * 0.37 - p.z * 0.12 + 1.7);
    let c = sin(p.y * 0.08 + p.x * 0.05);
    return p + vec3f(b * 0.30, a * 2.6 + b * 0.9 + c * 0.45, a * 0.20);
}

fn bedrock_relief(ao: f32) -> f32 {
    return mix(1.0, 0.55, saturate((0.90 - ao) / 0.35));
}

fn bedrock_bed_hash(i: f32) -> f32 {
    return fract(sin(i * 127.1 + 311.7) * 43758.5453);
}

// Scan courses mip out at castle_road. 026 gated the bed tone, so three
// quarters of the slope matched the previous still and the bands only
// appeared in an amplified difference, still parallel. Each bed keeps its
// own tone and its own tilt, so it can wedge out. The tone crossfades over
// about 0.75 m. 027 searched seventeen bands on every fragment and the
// castle_road draw did not finish inside the 10 s GPU wait. Jump to the
// band whose tilt explains this height, then compare only its neighbours.
// Keep the two shader copies identical.
fn bedrock_edge(n: f32, p: vec3f) -> f32 {
    let tilt = bedrock_bed_hash(n + 2.0) - 0.5;
    return n * 3.4
        + (bedrock_bed_hash(n) - 0.5) * 2.2
        + tilt * 0.50 * p.x
        + (bedrock_bed_hash(n + 7.0) - 0.5) * 0.35 * p.z
        + 0.25 * sin(p.x * 0.55 + n);
}

fn bedrock_bed(p: vec3f) -> vec2f {
    let s = 3.4;
    var n = floor(p.y / s + 0.5);
    for (var i = 0; i < 3; i++) {
        let off = bedrock_edge(n, p) - n * s;
        n = floor((p.y - off) / s + 0.5);
    }
    var best: f32 = 1000.0;
    var second: f32 = 1000.0;
    var band: f32 = n;
    var band2: f32 = n;
    for (var k = -2; k <= 2; k++) {
        let b = n + f32(k);
        let d = abs(p.y - bedrock_edge(b, p));
        if d < best {
            second = best;
            band2 = band;
            best = d;
            band = b;
        } else if d < second {
            second = d;
            band2 = b;
        }
    }
    let half = 0.12 + 0.14 * bedrock_bed_hash(band + 3.0);
    let joint = 1.0 - smoothstep(half * 0.35, half, best);
    let w = smoothstep(0.0, min(second, 0.75), best);
    let body = mix(
        0.64 + 0.36 * bedrock_bed_hash(band2 + 9.0),
        0.64 + 0.36 * bedrock_bed_hash(band + 9.0),
        w);
    return vec2f(joint, body);
}

// The grade clamps almost every course onto one ceiling. Scan grooves do not
// survive castle_road, so the world-space bed supplies the layer. Red courses
// stay grey. Screen concavity darkens further. Keep the two shader copies
// identical.
fn bedrock_shade(raw: vec3f, p: vec3f, ao: f32, cavity: f32) -> vec3f {
    let stone = limestone_grade(raw);
    let lum = dot(raw, vec3f(0.2126, 0.7152, 0.0722));
    let beds_full = clamp(1.0 + (lum - 0.14) * 7.0, 0.36, 1.0);
    let along = sin(p.x * 0.23 + p.z * 0.15);
    let gate = smoothstep(0.18, 0.82, along * 0.5 + 0.5);
    let beds = beds_full + (1.0 - beds_full) * (1.0 - gate) * 0.35;
    let rgb = stone * beds * mix(1.0, 0.50, saturate(cavity)) * bedrock_relief(ao);
    // 023 left the lit slope at 0.30 because the grade ceiling survived the
    // mip. 0.74 brings that read back toward the 0.21 slope from 021.
    // 024 still read as one sheet at 0.247. 026 left 76% of the slope within
    // a few percent of the previous still. The bed tone above is no longer
    // gated off.
    let groove = scan_soil_joint(raw) * (0.40 + 0.60 * gate);
    let bed = bedrock_bed(p);
    return rgb * mix(1.0, 0.58, bed.x) * bed.y * mix(1.0, 0.40, groove) * 0.74;
}

// Grime stays outside the grade. Screen cavity is main-pass only.
fn bedrock_albedo(raw: vec3f, ao: f32, p: vec3f, dpx: vec3f, dpy: vec3f) -> vec3f {
    let cavity = select(0.0, screen_cavity, surface_screen_inputs());
    return bedrock_shade(raw, p, ao, cavity) * world_surface_value(p, dpx, dpy);
}

// Preserve the authored layer/height mix; vary only the samples contributed by rock.
fn sample_bedrock(p: vec3f, scale: f32, dpx: vec3f, dpy: vec3f, n_geom: vec3f) -> HeightLayerSample {
    let q = bedrock_warp(p);
    let dist = length(p - outdoor.cam_pos_time.xyz);
    let macro_t = terrain_macro * smoothstep(180.0, 480.0, dist);
    if macro_t >= 1.0 {
        var far = rock_macro_enhanced(q, scale * 0.09, dpx, dpy, n_geom);
        let raw = far.albedo;
        far.albedo = bedrock_albedo(raw, far.orm.r, q, dpx, dpy);
        return far;
    }
    var s = sample_triplanar_enhanced(4, q, scale, dpx, dpy, n_geom);
    let detail = 1.0 - smoothstep(110.0, 210.0, dist);
    if detail > 0.0 {
        let hi = sample_triplanar_enhanced(4, q + vec3f(3.7, -2.3, 5.1), scale * 2.4, dpx, dpy, n_geom);
        let ratio = hi.albedo / max(layer_mean_enhanced(4).albedo, vec3f(0.05));
        // Applied before the grade. The grade clamps brightness, so this cannot
        // bleach a course; the dark tail still reaches bedrock_shade.
        s.albedo *= mix(vec3f(1.0), clamp(vec3f(1.0) + (ratio - vec3f(1.0)) * 1.45,
                        vec3f(0.60), vec3f(1.45)), detail * 0.75);
        s.n = normalize(mix(s.n, normalize(s.n + (hi.n - n_geom) * 0.85), detail));
    }
    let raw = s.albedo;
    let lum = dot(raw, vec3f(0.2126, 0.7152, 0.0722));
    let from_scan = smoothstep(0.095, 0.045, lum);
    s.orm.r = clamp(s.orm.r * mix(1.0, 0.62, from_scan), 0.28, 1.0);
    s.albedo = bedrock_albedo(raw, s.orm.r, q, dpx, dpy);
    if macro_t > 0.0 {
        var far = rock_macro_enhanced(q, scale * 0.09, dpx, dpy, n_geom);
        let mraw = far.albedo;
        far.albedo = bedrock_albedo(mraw, far.orm.r, q, dpx, dpy);
        s = mix_layer_enhanced(s, far, macro_t);
        s.n = normalize(s.n);
    }
    return s;
}

// Slope-driven cliff mask with optional domain-warped two-scale world-space noise.
// When terrain_blend.x == 0, evaluates the exact legacy smoothstep with zero extra cost.
fn cliff_factor(p_xz: vec2f, fw: f32, n_geom_y: f32, cliff_ny: vec2f) -> f32 {
    if terrain_blend.x <= 0.0 {
        return 1.0 - smoothstep(cliff_ny.x, cliff_ny.y, n_geom_y);
    }
    if cliff_ny.x >= 1.0 {
        return 1.0;
    }
    let slope_rad = acos(clamp(n_geom_y, -1.0, 1.0));
    let lo_rad = acos(clamp(cliff_ny.y, -1.0, 1.0));
    let hi_rad = acos(clamp(cliff_ny.x, -1.0, 1.0));
    if slope_rad + terrain_blend.x <= lo_rad {
        return 0.0;
    }
    if slope_rad - terrain_blend.x >= hi_rad {
        return 1.0;
    }
    let freq = terrain_blend.y;
    let warp = vec2f(
        terrain_fbm4(p_xz * (freq * 0.55) + vec2f(5.7, -13.2), fw * (freq * 0.55)) - 0.5,
        terrain_fbm4(p_xz * (freq * 0.55) + vec2f(-19.4, 8.1), fw * (freq * 0.55)) - 0.5,
    ) * 0.45;
    let n_coarse = terrain_fbm4(p_xz * freq + warp + vec2f(17.3, -29.1), fw * freq);
    let n_fine = terrain_fbm4(p_xz * (freq * 2.8) + vec2f(-43.7, 11.9), fw * (freq * 2.8));
    let n_mix = clamp((n_coarse * 0.72 + n_fine * 0.28 - 0.5) * 3.0, -1.0, 1.0);
    let ny_eff = cos(clamp(slope_rad + n_mix * terrain_blend.x, 0.0, 1.5707963));
    return 1.0 - smoothstep(cliff_ny.x, cliff_ny.y, ny_eff);
}

struct LayerAcc { albedo: vec3f, n: vec3f, orm: vec3f, total: f32 };

fn accumulate_layer(acc: ptr<function, LayerAcc>, w: f32, s: LayerSample, best: f32) {
    if w > 0.015 {
        let hw = max(w + s.orm.r * 0.35 - (best - 0.18), 0.0);
        (*acc).albedo += s.albedo * hw;
        (*acc).n += s.n * hw;
        (*acc).orm += s.orm * hw;
        (*acc).total += hw;
    }
}

// Keep the original scanned terrain arithmetic together in the default pipeline.
fn terrain_layered(in: TerrainOut, cliff_ny: vec2f) -> vec4f {
    let n_geom = select(vec3f(0.0, 1.0, 0.0), normalize(in.normal), dot(in.normal, in.normal) > 1e-8);
    let p = in.world;
    let dpx = dpdx(p);
    let dpy = dpdy(p);
    let fw = xz_footprint(dpx, dpy);
    let w_raw = max(in.weights, vec4f(0.0));
    let w_sum = w_raw.x + w_raw.y + w_raw.z + w_raw.w;
    let bw = select(vec4f(1.0, 0.0, 0.0, 0.0), w_raw / w_sum, w_sum > 0.0001);
    let cliff = 1.0 - smoothstep(cliff_ny.x, cliff_ny.y, n_geom.y);
    let k = 1.0 - cliff;
    let w0 = bw.x * k;
    let w1 = bw.y * k;
    let w2 = bw.z * k;
    let w3 = bw.w * k;
    let w4 = cliff;

    // Five layers in named registers (no dynamically indexed arrays, which spill to memory on
    // some GPUs); only layers above 1.5 % weight are sampled.
    let none = LayerSample(vec3f(0.0), vec3f(0.0), vec3f(0.0));
    var s0 = none;
    var s1 = none;
    var s2 = none;
    var s3 = none;
    var s4 = none;
    var best = -1.0;
    if w0 > 0.015 {
        s0 = sample_ground(0, p, outdoor.layer_scale_a.x, dpx, dpy, n_geom, true, fw);
        best = max(best, w0 + s0.orm.r * 0.35);
    }
    if w1 > 0.015 {
        s1 = sample_ground(1, p, outdoor.layer_scale_a.y, dpx, dpy, n_geom, false, fw);
        best = max(best, w1 + s1.orm.r * 0.35);
    }
    if w2 > 0.015 {
        s2 = sample_ground(2, p, outdoor.layer_scale_a.z, dpx, dpy, n_geom, false, fw);
        best = max(best, w2 + s2.orm.r * 0.35);
    }
    if w3 > 0.015 {
        s3 = sample_ground(3, p, outdoor.layer_scale_a.w, dpx, dpy, n_geom, true, fw);
        best = max(best, w3 + s3.orm.r * 0.35);
    }
    if w4 > 0.015 {
        s4 = sample_rock(p, outdoor.layer_scale_b.x * 0.45, dpx, dpy, n_geom);
        best = max(best, w4 + s4.orm.r * 0.35);
    }
    // Height blend: layers within 0.18 of the highest (weight + occlusion height) contribute.
    var acc = LayerAcc(vec3f(0.0), vec3f(0.0), vec3f(0.0), 0.0);
    accumulate_layer(&acc, w0, s0, best);
    accumulate_layer(&acc, w1, s1, best);
    accumulate_layer(&acc, w2, s2, best);
    accumulate_layer(&acc, w3, s3, best);
    accumulate_layer(&acc, w4, s4, best);
    var albedo = acc.albedo;
    var orm = acc.orm;
    let total = acc.total;
    let n_acc = acc.n;
    albedo /= max(total, 1e-5);
    orm /= max(total, 1e-5);
    var n = normalize(select(n_geom, n_acc, dot(n_acc, n_acc) > 1e-6));

    // Macro variation (tens of metres) so repeats read as natural patches, not a grid.
    let macro_v = terrain_fbm4(p.xz * 0.032 + vec2f(5.1, -2.7), fw * 0.032);
    albedo *= 0.82 + 0.36 * macro_v;
    // Dry patches only tint grass and forest litter (no noise where neither is present).
    let dry_w = w0 + w3;
    if dry_w > 0.0 {
        let dry = smoothstep(0.45, 0.85, terrain_fbm4(p.xz * 0.011 + vec2f(-8.0, 3.0), fw * 0.011));
        albedo = mix(albedo, albedo * vec3f(1.12, 1.02, 0.78), dry * dry_w * 0.6);
    }

    var rough = clamp(orm.g, 0.3, 1.0);
    let shore_wet = 1.0 - smoothstep(-0.05, 0.45, in.extra.x);
    let wet = saturate(max(in.extra.z, shore_wet));
    if terrain_river_bed > 0.0 {
        river_apply_pebbles(in.world, fw, n_geom, &albedo, &rough, &n);
        let wet_darken = mix(0.55, 0.80, smoothstep(0.24, 0.86, terrain_river_bed));
        albedo *= mix(1.0, wet_darken, wet);
    } else {
        albedo *= mix(1.0, 0.55, wet);
    }
    rough = mix(rough, 0.25, wet);
    // Dark, damp contact band. Wetness limits the lateral reach but also saturates
    // at the waterline and over the bed; only the actual height can fade across that plateau.
    if terrain_river_bed > 0.001 {
        let wet_edge_n = terrain_fbm4(in.world.xz * 1.4 + vec2f(3.7, -5.1), fw * 1.4);
        let wet_band = smoothstep(0.50 + 0.14 * wet_edge_n, 0.84, terrain_river_bed)
            * (1.0 - smoothstep(0.035, 0.12, abs(terrain_river_height)));
        albedo *= mix(1.0, 0.44, wet_band);
        rough = mix(rough, 0.15, wet_band);
    }
    var ao = clamp(in.extra.y, 0.22, 1.0) * mix(1.0, orm.r, 0.85);
    apply_canopy(&albedo, &rough, &n, &ao);
    // Surface weathering + projected decals (§8.3e); a no-op unless the scene enables them.
    var sf = SurfaceState(albedo, rough, n, 0.0);
    surface_shade(&sf, in.world, n_geom, in.clip.xy, dpx, dpy, SURFACE_TERRAIN, 0.0, ao * screen_ao.x, w1);
    albedo = sf.albedo;
    rough = sf.rough;
    n = sf.n;
    apply_snow(&albedo, &rough, &n, n_geom);
    apply_far_terrain(&albedo, &rough, &n, &ao);
    if season_active() {
        let above_w = select(in.extra.x, min(in.extra.x, terrain_river_height), terrain_river_bed > 0.4);
        let ss = season_shade_terrain(in.world, n_geom, above_w, w0, w1, w3, w4, albedo, rough, n, ao);
        albedo = ss.albedo;
        rough = ss.rough;
        n = ss.n;
        ao = ss.ao;
    }

    if (terrain_debug() & 8u) != 0u {
        return vec4f(albedo * (0.3 + max(dot(n, safe_sun_dir()), 0.0)), 1.0);
    }
    var lit = shade_pbr(in.world, n, albedo, 0.0, rough, ao, vec3f(0.0));
    lit += canopy_transmission(in.world, n, albedo);
    let ray_dir = safe_normalize(in.world - outdoor.cam_pos_time.xyz, vec3f(0.0, 0.0, -1.0));
    lit = apply_atmosphere(lit, in.world);
    lit = eval_aerial_fog(lit, in.world, ray_dir);
    lit *= visibility_at(in.world);
    return forest_debug(vec4f(max(lit, vec3f(0.0)), 1.0));
}

const HEIGHT_BLEND_WEIGHT: f32 = 0.45;

fn layer_score(w: f32, s: HeightLayerSample, height_blend: bool) -> f32 {
    if height_blend {
        return w + s.h * HEIGHT_BLEND_WEIGHT;
    }
    // Legacy splatting uses the already blended ORM red channel, not a
    // second scalar interpolation of that channel through material sampling.
    return w + s.orm.r * 0.35;
}

fn accumulate_layer_enhanced(acc: ptr<function, LayerAcc>, w: f32, s: HeightLayerSample, best: f32, height_blend: bool) {
    if w > 0.015 {
        var hw: f32;
        if height_blend {
            hw = max(w + s.h * HEIGHT_BLEND_WEIGHT - (best - terrain_blend.z), 0.0);
        } else {
            hw = max(w + s.orm.r * 0.35 - (best - 0.18), 0.0);
        }
        (*acc).albedo += s.albedo * hw;
        (*acc).n += s.n * hw;
        (*acc).orm += s.orm * hw;
        (*acc).total += hw;
    }
}

fn terrain_layered_enhanced(in: TerrainOut, cliff_ny: vec2f, n_geom: vec3f, dpx: vec3f, dpy: vec3f, fw: f32) -> vec4f {
    let p = in.world;
    let w_raw = max(in.weights, vec4f(0.0));
    let w_sum = w_raw.x + w_raw.y + w_raw.z + w_raw.w;
    let bw = select(vec4f(1.0, 0.0, 0.0, 0.0), w_raw / w_sum, w_sum > 0.0001);
    let cliff = cliff_factor(p.xz, fw, n_geom.y, cliff_ny);
    // Opt-in only. Steep ground past the castle keep returns to the non-cliff
    // splat (soil and grass). Bedrock off, or w <= z, keeps the slope rule.
    var cliff_w = cliff;
    if outdoor.layer_scale_b.w > 0.5 && outdoor.bedrock_keep.w > outdoor.bedrock_keep.z {
        let far = smoothstep(outdoor.bedrock_keep.z, outdoor.bedrock_keep.w, length(p.xz - outdoor.bedrock_keep.xy));
        cliff_w = cliff * (1.0 - far);
    }
    let k = 1.0 - cliff_w;
    let w0 = bw.x * k;
    let w1 = bw.y * k;
    let w2 = bw.z * k;
    let w3 = bw.w * k;
    let w4 = cliff_w;

    // Five layers in named registers (no dynamically indexed arrays, which spill to memory on
    // some GPUs); only layers above 1.5 % weight are sampled.
    let none = HeightLayerSample(vec3f(0.0), vec3f(0.0), vec3f(0.0), 0.0);
    var s0 = none;
    var s1 = none;
    var s2 = none;
    var s3 = none;
    var s4 = none;
    let height_blend = terrain_blend.w > 0.5;
    var best = -1.0;
    if w0 > 0.015 {
        s0 = sample_ground_enhanced(0, p, outdoor.layer_scale_a.x, dpx, dpy, n_geom, true, fw);
        best = max(best, layer_score(w0, s0, height_blend));
    }
    if w1 > 0.015 {
        s1 = sample_ground_enhanced(1, p, outdoor.layer_scale_a.y, dpx, dpy, n_geom, false, fw);
        best = max(best, layer_score(w1, s1, height_blend));
    }
    if w2 > 0.015 {
        s2 = sample_ground_enhanced(2, p, outdoor.layer_scale_a.z, dpx, dpy, n_geom, false, fw);
        best = max(best, layer_score(w2, s2, height_blend));
    }
    if w3 > 0.015 {
        s3 = sample_ground_enhanced(3, p, outdoor.layer_scale_a.w, dpx, dpy, n_geom, true, fw);
        best = max(best, layer_score(w3, s3, height_blend));
    }
    if w4 > 0.015 {
        if outdoor.layer_scale_b.w > 0.5 {
            s4 = sample_bedrock(p, outdoor.layer_scale_b.x, dpx, dpy, n_geom);
        } else {
            s4 = sample_rock_enhanced(p, outdoor.layer_scale_b.x * 0.45, dpx, dpy, n_geom);
        }
        best = max(best, layer_score(w4, s4, height_blend));
    }
    // Layers within the active mode's blend window contribute.
    var acc = LayerAcc(vec3f(0.0), vec3f(0.0), vec3f(0.0), 0.0);
    accumulate_layer_enhanced(&acc, w0, s0, best, height_blend);
    accumulate_layer_enhanced(&acc, w1, s1, best, height_blend);
    accumulate_layer_enhanced(&acc, w2, s2, best, height_blend);
    accumulate_layer_enhanced(&acc, w3, s3, best, height_blend);
    accumulate_layer_enhanced(&acc, w4, s4, best, height_blend);
    var albedo = acc.albedo;
    var orm = acc.orm;
    let total = acc.total;
    let n_acc = acc.n;
    albedo /= max(total, 1e-5);
    orm /= max(total, 1e-5);
    var n = normalize(select(n_geom, n_acc, dot(n_acc, n_acc) > 1e-6));

    // Macro variation (tens of metres) so repeats read as natural patches, not a grid.
    let macro_v = terrain_fbm4(p.xz * 0.032 + vec2f(5.1, -2.7), fw * 0.032);
    albedo *= 0.82 + 0.36 * macro_v;
    // Dry patches only tint grass and forest litter (no noise where neither is present).
    let dry_w = w0 + w3;
    if dry_w > 0.0 {
        let dry = smoothstep(0.45, 0.85, terrain_fbm4(p.xz * 0.011 + vec2f(-8.0, 3.0), fw * 0.011));
        albedo = mix(albedo, albedo * vec3f(1.12, 1.02, 0.78), dry * dry_w * 0.6);
    }

    var rough = clamp(orm.g, 0.3, 1.0);
    let shore_wet = 1.0 - smoothstep(-0.05, 0.45, in.extra.x);
    let wet = saturate(max(in.extra.z, shore_wet));
    albedo *= mix(1.0, 0.55, wet);
    rough = mix(rough, 0.25, wet);
    var ao = clamp(in.extra.y, 0.22, 1.0) * mix(1.0, orm.r, 0.85);
    apply_canopy(&albedo, &rough, &n, &ao);
    // Surface weathering + projected decals (§8.3e); a no-op unless the scene enables them.
    var sf = SurfaceState(albedo, rough, n, 0.0);
    surface_shade(&sf, in.world, n_geom, in.clip.xy, dpx, dpy, SURFACE_TERRAIN, 0.0, ao * screen_ao.x, w1);
    albedo = sf.albedo;
    rough = sf.rough;
    n = sf.n;
    apply_snow(&albedo, &rough, &n, n_geom);
    apply_far_terrain(&albedo, &rough, &n, &ao);
    if season_active() {
        let above_w = select(in.extra.x, min(in.extra.x, terrain_river_height), terrain_river_bed > 0.4);
        let ss = season_shade_terrain(in.world, n_geom, above_w, w0, w1, w3, w4, albedo, rough, n, ao);
        albedo = ss.albedo;
        rough = ss.rough;
        n = ss.n;
        ao = ss.ao;
    }

    if (terrain_debug() & 8u) != 0u {
        return vec4f(albedo * (0.3 + max(dot(n, safe_sun_dir()), 0.0)), 1.0);
    }
    var lit = shade_pbr(in.world, n, albedo, 0.0, rough, ao, vec3f(0.0));
    lit += canopy_transmission(in.world, n, albedo);
    let ray_dir = safe_normalize(in.world - outdoor.cam_pos_time.xyz, vec3f(0.0, 0.0, -1.0));
    lit = apply_atmosphere(lit, in.world);
    lit = eval_aerial_fog(lit, in.world, ray_dir);
    lit *= visibility_at(in.world);
    return forest_debug(vec4f(max(lit, vec3f(0.0)), 1.0));
}

// Shared terrain surface shading for the mesh path and the chunked heightfield path.
// `cliff_*` are the rock blend thresholds on the geometric normal's Y for each variant.
fn terrain_shade(in: TerrainOut, cliff_layered: vec2f, cliff_procedural: vec2f) -> vec4f {
    if (terrain_debug() & 1u) != 0u {
        // Offline ablation: flat colour, one N.L term (measures the layered shading cost).
        let n = safe_normalize(in.normal, vec3f(0.0, 1.0, 0.0));
        return vec4f(vec3f(0.2, 0.3, 0.1) * (0.3 + max(dot(n, safe_sun_dir()), 0.0)), 1.0);
    }
    if outdoor.layer_scale_b.y > 0.5 {
        if TERRAIN_ENHANCED {
            let n_geom = select(vec3f(0.0, 1.0, 0.0), normalize(in.normal), dot(in.normal, in.normal) > 1e-8);
            let dpx = dpdx(in.world);
            let dpy = dpdy(in.world);
            return terrain_layered_enhanced(in, cliff_layered, n_geom, dpx, dpy, xz_footprint(dpx, dpy));
        }
        return terrain_layered(in, cliff_layered);
    }
    return terrain_procedural(in, cliff_procedural);
}

@fragment fn terrain_fs(in: TerrainOut) -> @location(0) vec4f {
    realism_begin(in.clip.xy, in.world);
    return terrain_shade(in, vec2f(0.62, 0.86), vec2f(0.64, 0.89));
}

// GI terrain bake (ADR-021): the normal shading path records its albedo (`shade_pbr` capture);
// the top surface goes into the terrain height/albedo map.
@fragment fn terrain_gi_fs(in: TerrainOut) -> @location(0) vec4f {
    gi_capture_on = true;
    _ = terrain_shade(in, vec2f(0.62, 0.86), vec2f(0.64, 0.89));
    gi_terrain_write(in.world, gi_capture_albedo);
    return vec4f(0.0);
}

@fragment fn terrain_prepass_fs(in: TerrainOut) -> @location(0) vec2f {
    return oct_encode(select(vec3f(0.0, 1.0, 0.0), normalize(in.normal), dot(in.normal, in.normal) > 1e-8));
}

fn terrain_procedural(in: TerrainOut, cliff_ny: vec2f) -> vec4f {
    let n_geom = select(vec3f(0.0, 1.0, 0.0), normalize(in.normal), dot(in.normal, in.normal) > 1e-8);
    let w_raw = max(in.weights, vec4f(0.0));
    let w_sum = w_raw.x + w_raw.y + w_raw.z + w_raw.w;
    let bw = select(vec4f(1.0, 0.0, 0.0, 0.0), w_raw / w_sum, w_sum > 0.0001);

    let p = in.world.xz;
    let macro_n = fbm4(p * 0.085);
    let mid_n = fbm4(p * 0.55);
    let micro_n = vnoise(p * 3.8);

    // Biome 1: Meadow Grass (emerald / sunlit olive / meadow gold)
    var grass_col = vec3f(0.16, 0.29, 0.09);
    var grass_bump = vec2f(0.0);
    if bw.x > 0.005 {
        let patch_t = saturate(macro_n * 0.7 + in.extra.w * 0.35);
        let dry_t = smoothstep(0.56, 0.86, fbm4(p * 0.14 + vec2f(23.1, -14.7)) + in.extra.w * 0.2);
        let emerald = vec3f(0.11, 0.25, 0.08);
        let olive = vec3f(0.23, 0.34, 0.10);
        let meadow_gold = vec3f(0.32, 0.31, 0.12);
        grass_col = mix(mix(emerald, olive, patch_t), meadow_gold, dry_t * 0.65);
        let tuft = vnoise(p * 6.4);
        grass_col *= 0.84 + 0.32 * (mid_n * 0.55 + tuft * 0.45);
        let bx = vnoise(p * 4.5 + vec2f(0.12, 0.0)) - vnoise(p * 4.5 - vec2f(0.12, 0.0));
        let bz = vnoise(p * 4.5 + vec2f(0.0, 0.12)) - vnoise(p * 4.5 - vec2f(0.0, 0.12));
        grass_bump = vec2f(bx, bz) * 0.22;
    }

    // Biome 2: Medieval Cobblestone & Dirt Village Road
    var road_col = vec3f(0.26, 0.23, 0.19);
    var road_rough = 0.72;
    var road_bump = vec2f(0.0);
    if bw.y > 0.005 {
        let warp = vec2f(fbm4(p * 0.38), fbm4(p * 0.38 + vec2f(9.2, -5.7))) * 0.28;
        let cp = p * 2.35 + warp;
        let cob = voronoi_cobble(cp);
        let stone_mask = smoothstep(0.055, 0.145, cob.x);
        let stone_var = cob.y;
        let warm_stone = vec3f(0.33, 0.29, 0.24);
        let cool_stone = vec3f(0.24, 0.24, 0.23);
        let ochre_stone = vec3f(0.35, 0.28, 0.21);
        var stone_rgb = mix(cool_stone, warm_stone, smoothstep(0.15, 0.75, stone_var));
        stone_rgb = mix(stone_rgb, ochre_stone, smoothstep(0.70, 0.95, stone_var) * 0.65);
        stone_rgb *= 0.85 + 0.30 * micro_n;
        let seam_dirt = vec3f(0.19, 0.15, 0.11) * (0.82 + 0.35 * mid_n);
        road_col = mix(seam_dirt, stone_rgb, stone_mask);
        road_rough = mix(0.90, 0.56 + 0.14 * stone_var, stone_mask);

        // Cobblestone bevel normal perturbation
        let eps = 0.08;
        let h_x = smoothstep(0.055, 0.145, voronoi_cobble(cp + vec2f(eps, 0.0)).x);
        let h_z = smoothstep(0.055, 0.145, voronoi_cobble(cp + vec2f(0.0, eps)).x);
        road_bump = vec2f(stone_mask - h_x, stone_mask - h_z) * 0.85;
    }

    // Biome 3: Sandy / Smooth River Pebble Shoreline
    var sand_col = vec3f(0.43, 0.37, 0.28);
    var sand_rough = 0.78;
    var sand_bump = vec2f(0.0);
    if bw.z > 0.005 {
        let peb = voronoi_cobble(p * 4.8);
        let peb_mask = smoothstep(0.08, 0.20, peb.x) * smoothstep(0.42, 0.78, mid_n);
        let sand_base = mix(vec3f(0.46, 0.40, 0.30), vec3f(0.38, 0.32, 0.24), macro_n);
        let peb_col = mix(vec3f(0.34, 0.31, 0.27), vec3f(0.24, 0.22, 0.20), peb.y);
        sand_col = mix(sand_base, peb_col, peb_mask * 0.55) * (0.88 + 0.24 * micro_n);
        sand_rough = mix(0.80, 0.58, peb_mask);
        let r_x = vnoise(p * 5.2 + vec2f(0.1, 0.0)) - vnoise(p * 5.2 - vec2f(0.1, 0.0));
        let r_z = vnoise(p * 5.2 + vec2f(0.0, 0.1)) - vnoise(p * 5.2 - vec2f(0.0, 0.1));
        sand_bump = vec2f(r_x, r_z) * 0.26;
    }

    // Biome 4: Forest Autumn Litter (rich umber earth, fallen russet/amber leaves & moss)
    var forest_col = vec3f(0.21, 0.14, 0.07);
    var forest_bump = vec2f(0.0);
    if bw.w > 0.005 {
        let leaf_a = vnoise(p * 4.4);
        let leaf_b = vnoise(p * 9.2 + vec2f(13.4, -7.1));
        let earth = vec3f(0.16, 0.11, 0.06) * (0.82 + 0.36 * macro_n);
        let russet = vec3f(0.34, 0.17, 0.06);
        let amber = vec3f(0.44, 0.27, 0.09);
        let moss = vec3f(0.11, 0.22, 0.07);
        forest_col = mix(earth, russet, smoothstep(0.42, 0.76, leaf_a) * 0.78);
        forest_col = mix(forest_col, amber, smoothstep(0.58, 0.88, leaf_b) * 0.55);
        forest_col = mix(forest_col, moss, smoothstep(0.60, 0.84, mid_n) * 0.42);
        let fx = vnoise(p * 5.0 + vec2f(0.12, 0.0)) - vnoise(p * 5.0 - vec2f(0.12, 0.0));
        let fz = vnoise(p * 5.0 + vec2f(0.0, 0.12)) - vnoise(p * 5.0 - vec2f(0.0, 0.12));
        forest_bump = vec2f(fx, fz) * 0.32;
    }

    var albedo = grass_col * bw.x + road_col * bw.y + sand_col * bw.z + forest_col * bw.w;
    var rough = 0.86 * bw.x + road_rough * bw.y + sand_rough * bw.z + 0.90 * bw.w;
    var bump_xz = grass_bump * bw.x + road_bump * bw.y + sand_bump * bw.z + forest_bump * bw.w;

    // Auto-Slope Stratified Cliff Rock (blends automatically whenever slope gets steep)
    var cliff_mask = 1.0 - smoothstep(cliff_ny.x, cliff_ny.y, n_geom.y);
    if TERRAIN_ENHANCED {
        cliff_mask = cliff_factor(p, xz_footprint(dpdx(in.world), dpdy(in.world)), n_geom.y, cliff_ny);
    }
    if cliff_mask > 0.005 {
        let strata_y = in.world.y * 2.1 + fbm4(p * 0.24) * 2.8;
        let strata = sin(strata_y * 3.14159) * 0.5 + 0.5;
        let strata_fine = vnoise(vec2f(p.x * 0.65 + p.y * 0.65, strata_y * 1.55));
        let crack = smoothstep(0.05, 0.19, abs(vnoise(vec2f(p.x * 1.25 + p.y * 0.95, in.world.y * 0.65)) - 0.5));
        let dark_crevice = vec3f(0.055, 0.052, 0.050);
        let granite = vec3f(0.155, 0.148, 0.138);
        let limestone = vec3f(0.265, 0.232, 0.188);
        var cliff_col = mix(granite, limestone, strata * 0.65 + strata_fine * 0.35);
        cliff_col = mix(dark_crevice, cliff_col, 0.28 + 0.72 * crack);
        // Upward-facing dark forest moss ledges in cliff crevices
        let moss_ledge = smoothstep(0.42, 0.72, n_geom.y) * smoothstep(0.40, 0.70, fbm4(p * 0.60));
        cliff_col = mix(cliff_col, vec3f(0.09, 0.19, 0.06), moss_ledge * 0.72);

        let rock_bx = fbm4(vec2f(p.x + in.world.y * 0.45, p.y) * 1.35 + vec2f(0.14, 0.0))
            - fbm4(vec2f(p.x + in.world.y * 0.45, p.y) * 1.35 - vec2f(0.14, 0.0));
        let rock_bz = fbm4(vec2f(p.x, p.y + in.world.y * 0.45) * 1.35 + vec2f(0.0, 0.14))
            - fbm4(vec2f(p.x, p.y + in.world.y * 0.45) * 1.35 - vec2f(0.0, 0.14));
        let cliff_bump = vec2f(rock_bx, rock_bz) * 1.45;

        albedo = mix(albedo, cliff_col, cliff_mask);
        rough = mix(rough, 0.91, cliff_mask);
        bump_xz = mix(bump_xz, cliff_bump, cliff_mask);
    }

    // Shoreline wetness darkening & glossy sheen
    let shore_wet = 1.0 - smoothstep(-0.05, 0.45, in.extra.x);
    let wet = saturate(max(in.extra.z, shore_wet));
    albedo *= mix(1.0, 0.54, wet);
    rough = mix(rough, 0.22, wet);

    let b_vec = vec3f(bump_xz.x, 0.0, bump_xz.y) * 0.42;
    let b_tan = b_vec - n_geom * dot(b_vec, n_geom);
    var n = normalize(n_geom + b_tan);
    var ao = clamp(in.extra.y, 0.22, 1.0);
    apply_canopy(&albedo, &rough, &n, &ao);
    var sf = SurfaceState(albedo, rough, n, 0.0);
    surface_shade(&sf, in.world, n_geom, in.clip.xy, dpdx(in.world), dpdy(in.world), SURFACE_TERRAIN, 0.0, ao * screen_ao.x, bw.y);
    albedo = sf.albedo;
    rough = sf.rough;
    n = sf.n;
    apply_snow(&albedo, &rough, &n, n_geom);
    apply_far_terrain(&albedo, &rough, &n, &ao);
    if season_active() {
        let above_w = select(in.extra.x, min(in.extra.x, terrain_river_height), terrain_river_bed > 0.4);
        let ss = season_shade_terrain(in.world, n_geom, above_w, bw.x, bw.y, bw.w, cliff_mask, albedo, rough, n, ao);
        albedo = ss.albedo;
        rough = ss.rough;
        n = ss.n;
        ao = ss.ao;
    }

    var lit = shade_pbr(in.world, n, albedo, 0.0, rough, ao, vec3f(0.0));
    lit += canopy_transmission(in.world, n, albedo);
    if dynamic_lights.counts.y == 0u && !sky_ibl_enabled() {
        let sky_hemi = mix(outdoor.horizon_cov.rgb, outdoor.zenith_sunint.rgb, 0.42) * 0.58;
        let ground_hemi = vec3f(0.10, 0.09, 0.06);
        let hemi = mix(ground_hemi, sky_hemi, n.y * 0.5 + 0.5);
        lit += albedo * hemi * 0.46 * ao;
    }

    let ray_dir = safe_normalize(in.world - outdoor.cam_pos_time.xyz, vec3f(0.0, 0.0, -1.0));
    lit = apply_atmosphere(lit, in.world);
    lit = eval_aerial_fog(lit, in.world, ray_dir);
    lit *= visibility_at(in.world);

    return forest_debug(vec4f(max(lit, vec3f(0.0)), 1.0));
}

// ============================================================================
// 3. Animated Fresnel-Reflective River / Lake Water with Foam & Water Lilies
// ============================================================================

struct WaterIn {
    @location(0) pos: vec3f,
    @location(1) depth: f32,
    @location(2) shore_dist: f32,
    @location(3) flow: vec2f,
    @location(4) lily_mask: f32,
};

struct WaterOut {
    @builtin(position) clip: vec4f,
    @location(0) world: vec3f,
    @location(1) depth: f32,
    @location(2) shore_dist: f32,
    @location(3) flow: vec2f,
    @location(4) lily_mask: f32,
};

@vertex fn water_vs(v: WaterIn) -> WaterOut {
    let t = outdoor.cam_pos_time.w * outdoor.water_wind.x;
    let wave_str = outdoor.deep_wstr.w;
    let damp = saturate(v.depth * 1.6);
    let disp = (
        sin(v.pos.x * 0.85 + v.pos.z * 0.62 + t * 1.85)
        + 0.48 * sin(v.pos.x * 1.65 - v.pos.z * 1.35 + t * 2.55)
    ) * 0.022 * wave_str * damp;
    let world = vec3f(v.pos.x, v.pos.y + disp, v.pos.z);
    return WaterOut(
        camera.view_proj * vec4f(world, 1.0),
        world,
        v.depth,
        v.shore_dist,
        v.flow,
        v.lily_mask,
    );
}

// Water screen inputs (water pipeline only; docs/08 §8.3b item 5): scene colour copied before
// water, the realism prepass depth (water itself is not in it) and a clamped linear sampler.
@group(3) @binding(4) var water_scene_color: texture_2d<f32>;
@group(3) @binding(5) var water_scene_depth: texture_depth_2d;
@group(3) @binding(6) var water_scene_sampler: sampler;

fn ws_pixel(world: vec3f) -> vec3f {
    let clip = camera.view_proj * vec4f(world, 1.0);
    let ndc = clip.xyz / clip.w;
    let px = realism.viewport.xy + vec2f(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5) * realism.viewport.zw;
    return vec3f(px, ndc.z);
}

fn ws_world(px: vec2f, depth: f32) -> vec3f {
    let t = (px - realism.viewport.xy) / realism.viewport.zw;
    let p = camera.inverse_view_proj * vec4f(t.x * 2.0 - 1.0, 1.0 - t.y * 2.0, depth, 1.0);
    return p.xyz / p.w;
}

fn ws_depth(px: vec2f) -> f32 {
    let lo = realism.viewport.xy;
    let hi = realism.viewport.xy + realism.viewport.zw - vec2f(1.0);
    return textureLoad(water_scene_depth, vec2i(clamp(floor(px), lo, hi)), 0);
}

fn ws_color(px: vec2f, lod: f32) -> vec3f {
    return textureSampleLevel(water_scene_color, water_scene_sampler, px / realism.screen.xy, lod).rgb;
}

// Screen-space reflection against the prepass depth: quadratic-spaced linear march (fine near the
// surface) with a thickness test, then binary refinement. Returns rgb + confidence (0 = miss),
// faded at the viewport border, toward the maximum distance and for rays facing the camera.
fn water_ssr(p: vec3f, r: vec3f, rough: f32) -> vec4f {
    let steps = i32(outdoor.water_ssr.y);
    let max_d = outdoor.water_ssr.z;
    let thick = outdoor.water_ssr.w;
    let rz = dot(r, realism.forward.xyz);
    var len = max_d;
    if realism.origin.w > 0.5 && rz < 0.0 {
        // Keep the ray end in front of the camera (0.5 m short of the eye plane).
        len = min(len, max(realism_view_depth(p) - 0.5, 0.0) / -rz);
    }
    if len <= 0.0 {
        return vec4f(0.0);
    }
    var prev_t = 0.0;
    var hit_t = -1.0;
    for (var i = 1; i <= steps; i++) {
        let s = f32(i) / f32(steps);
        let t = len * s * s;
        let q = p + r * t;
        let sp = ws_pixel(q);
        let rel = (sp.xy - realism.viewport.xy) / realism.viewport.zw;
        if any(rel < vec2f(0.0)) || any(rel > vec2f(1.0)) || sp.z < 0.0 || sp.z > 1.0 {
            break;
        }
        let d = ws_depth(sp.xy);
        if d < 1.0 {
            let diff = realism_view_depth(q) - realism_view_depth(ws_world(sp.xy, d));
            if diff > 0.0 && diff < thick + (t - prev_t) {
                hit_t = t;
                break;
            }
        }
        prev_t = t;
    }
    if hit_t < 0.0 {
        return vec4f(0.0);
    }
    var a = prev_t;
    var b = hit_t;
    for (var k = 0; k < 5; k++) {
        let m = 0.5 * (a + b);
        let q = p + r * m;
        let sp = ws_pixel(q);
        let d = ws_depth(sp.xy);
        let diff = realism_view_depth(q) - realism_view_depth(ws_world(sp.xy, d));
        if d < 1.0 && diff > 0.0 {
            b = m;
        } else {
            a = m;
        }
    }
    let sp = ws_pixel(p + r * b);
    let rel = (sp.xy - realism.viewport.xy) / realism.viewport.zw;
    let edge = min(min(rel.x, 1.0 - rel.x), min(rel.y, 1.0 - rel.y));
    let w_edge = smoothstep(0.0, 0.08, edge);
    let w_dist = 1.0 - smoothstep(0.6 * max_d, max_d, b);
    let w_face = smoothstep(-0.45, -0.1, rz);
    let w_rough = 1.0 - smoothstep(0.3, 0.6, rough);
    let lod = min(rough * 6.0 + b * 0.01, 3.0);
    return vec4f(ws_color(sp.xy, lod), w_edge * w_dist * w_face * w_rough);
}

fn water_wave_height(p: vec2f, flow: vec2f, t: f32) -> f32 {
    let f_dir = select(vec2f(0.4, 0.25), flow, dot(flow, flow) > 0.0001);
    let uv1 = p * 0.52 + f_dir * (t * 0.65) + vec2f(t * 0.18, -t * 0.14);
    let uv2 = mat2x2f(0.57, -0.82, 0.82, 0.57) * p * 1.25 - f_dir * (t * 0.45) + vec2f(-t * 0.24, t * 0.31);
    let uv3 = mat2x2f(0.76, 0.65, -0.65, 0.76) * p * 2.85 + f_dir * (t * 0.85) + vec2f(t * 0.42, t * 0.29);
    let uv4 = p * 6.1 + vec2f(-t * 0.58, t * 0.48);

    let w1 = vnoise(uv1) * 0.50;
    let w2 = vnoise(uv2) * 0.28;
    let w3 = vnoise(uv3) * 0.14;
    let w4 = vnoise(uv4) * 0.08;
    return w1 + w2 + w3 + w4;
}

fn water_wave_height_filtered(p: vec2f, flow: vec2f, t: f32, k: vec4f) -> f32 {
    let f_dir = select(vec2f(0.4, 0.25), flow, dot(flow, flow) > 0.0001);
    var h = 0.0;
    if k.x > 0.0 {
        let uv1 = p * 0.52 + f_dir * (t * 0.65) + vec2f(t * 0.18, -t * 0.14);
        h += vnoise(uv1) * 0.50 * k.x;
    }
    if k.y > 0.0 {
        let uv2 = mat2x2f(0.57, -0.82, 0.82, 0.57) * p * 1.25 - f_dir * (t * 0.45) + vec2f(-t * 0.24, t * 0.31);
        h += vnoise(uv2) * 0.28 * k.y;
    }
    if k.z > 0.0 {
        let uv3 = mat2x2f(0.76, 0.65, -0.65, 0.76) * p * 2.85 + f_dir * (t * 0.85) + vec2f(t * 0.42, t * 0.29);
        h += vnoise(uv3) * 0.14 * k.z;
    }
    if k.w > 0.0 {
        let uv4 = p * 6.1 + vec2f(-t * 0.58, t * 0.48);
        h += vnoise(uv4) * 0.08 * k.w;
    }
    return h;
}

fn water_wave_height_aa(p: vec2f, flow: vec2f, t: f32, k: vec4f) -> f32 {
    // The highest frequency fades first. Preserve the original near-water sum exactly.
    if k.w >= 1.0 {
        return water_wave_height(p, flow, t);
    }
    return water_wave_height_filtered(p, flow, t, k);
}

struct WaterWaveNormal {
    n: vec3f,
    wave_filtered: f32,
};

struct WaterRefractPrep {
    n: vec3f,
    wave_filtered: f32,
    tap: vec2f,
    path: f32,
    depth: f32,
    vis: f32,
    blend_a: f32,
};

fn water_wave_normal(world_xz: vec2f, flow: vec2f, t: f32, wave_str: f32, fw: f32) -> WaterWaveNormal {
    // 4-octave footprint-filtered scrolling wave normal: attenuates each octave before Nyquist
    // so distant grazing water stays calm instead of aliasing into speckled Fresnel static.
    let wk = vec4f(
        1.0 - smoothstep(0.25, 1.0, fw * 0.52),
        1.0 - smoothstep(0.25, 1.0, fw * 1.25),
        1.0 - smoothstep(0.25, 1.0, fw * 2.85),
        1.0 - smoothstep(0.25, 1.0, fw * 6.10),
    );
    var n = vec3f(0.0, 1.0, 0.0);
    if wk.x > 0.001 {
        let eps = 0.09;
        let h0 = water_wave_height_aa(world_xz, flow, t, wk);
        let hx = water_wave_height_aa(world_xz + vec2f(eps, 0.0), flow, t, wk);
        let hz = water_wave_height_aa(world_xz + vec2f(0.0, eps), flow, t, wk);
        let grad = vec2f(h0 - hx, h0 - hz) / eps;
        n = normalize(vec3f(grad.x * wave_str * 0.95, 1.0, grad.y * wave_str * 0.95));
    }
    var wave_filtered = 0.0;
    if wk.w < 1.0 {
        wave_filtered = 1.0 - (wk.x * 0.50 + wk.y * 0.28 + wk.z * 0.14 + wk.w * 0.08);
    }
    return WaterWaveNormal(n, wave_filtered);
}

fn water_refract_prep(in: WaterOut, t: f32, wave_str: f32, fw: f32) -> WaterRefractPrep {
    var depth = max(in.depth, 0.0);
    let wave = water_wave_normal(in.world.xz, in.flow, t, wave_str, fw);
    let n = wave.n;
    // Refraction: the scene behind the surface (copy taken before water) seen through a
    // Beer-Lambert column whose length comes from the prepass depth; the vertex depth is the
    // fallback where the prepass has nothing (sky, beyond the far ring).
    let px = in.clip.xy;
    let surf_z = realism_view_depth(in.world);
    let ray = safe_normalize(in.world - outdoor.cam_pos_time.xyz, vec3f(0.0, 0.0, -1.0));
    let d0 = ws_depth(px);
    var vert = depth;
    if d0 < 1.0 {
        vert = max(in.world.y - ws_world(px, d0).y, 0.0);
    }
    let shift = outdoor.water_refr.y * min(vert, 2.0);
    var tap = ws_pixel(in.world + vec3f(n.x, 0.0, n.z) * shift).xy;
    // Never refract something in front of the water into it.
    let dt = ws_depth(tap);
    if dt < 1.0 && realism_view_depth(ws_world(tap, dt)) < surf_z {
        tap = px;
    }
    let db = ws_depth(tap);
    var path: f32;
    if db < 1.0 {
        let bottom = ws_world(tap, db);
        path = distance(in.world, bottom);
        depth = max(in.world.y - bottom.y, 0.0);
    } else {
        path = depth / max(abs(ray.y), 0.05);
    }
    // Light reaching the bed crossed the column vertically before the view path back up.
    path = min(path + depth, 1000.0);
    // The refracted scene already is the background: opaque, with a short soft edge where
    // the prepass and surface meet so MSAA edges do not show a seam.
    let alpha = smoothstep(0.0, 0.03, depth + 0.002);
    let vis = visibility_at(in.world);
    return WaterRefractPrep(n, wave.wave_filtered, tap, path, depth, vis, alpha * vis);
}

fn water_shade_body(
    in: WaterOut,
    t: f32,
    wave_str: f32,
    n: vec3f,
    wave_filtered: f32,
    fw: f32,
    refract: bool,
    tap: vec2f,
    path: f32,
    depth: f32,
    vis: f32,
) -> vec4f {
    let foam_depth = max(outdoor.water_wind.y, 0.05);
    let refl_str = saturate(outdoor.water_wind.z);

    let v = view_dir(in.world);
    let nv = max(dot(n, v), 0.001);
    let fresnel = (0.03 + 0.97 * pow(1.0 - nv, 5.0)) * refl_str;

    // Exact reflection of sky, clouds, sun & distant alpine mountains
    var refl_dir = reflect(-v, n);
    refl_dir.y = max(refl_dir.y, 0.015);
    // With sky IBL the baked cube (no sun disc; glints below add the sun) replaces the per-pixel
    // analytic sky evaluation; sub-pixel filtered ripples fold into mild reflection roughness.
    let refl_rough = clamp(wave_filtered * wave_str * 1.2, 0.0, 0.30);
    var sky_refl: vec3f;
    if sky_ibl_enabled() {
        if wave_filtered > 0.0 {
            sky_refl = sky_specular(refl_dir, refl_rough) * realism.ibl.y;
        } else {
            sky_refl = sky_specular(refl_dir, 0.0) * realism.ibl.y;
        }
    } else {
        sky_refl = eval_sky_and_mountains(refl_dir);
    }
    if outdoor.water_ssr.x > 0.5 {
        // March along a calmer normal: the full wave normal scatters screen-space hits into
        // noise, while the analytic/IBL sky fallback keeps the full-detail direction.
        var ssr_dir = reflect(-v, normalize(mix(vec3f(0.0, 1.0, 0.0), n, 0.4)));
        ssr_dir.y = max(ssr_dir.y, 0.015);
        let hit = water_ssr(in.world, ssr_dir, 0.0);
        sky_refl = mix(sky_refl, hit.rgb, hit.a);
    }

    // Sunlit GGX HDR sparkle glints + shadow test
    let sun_dir = safe_sun_dir();
    let sun_vis = shadow_at(in.world, vec3f(0.0, 1.0, 0.0));
    let h_vec = safe_normalize(sun_dir + v, n);
    let nh = max(dot(n, h_vec), 0.0);
    var glint_sharp = pow(nh, 380.0) * outdoor.suncol_cspeed.rgb * outdoor.zenith_sunint.w * 1.4;
    if wave_filtered > 0.0 {
        glint_sharp *= 1.0 - 0.75 * wave_filtered;
    }
    let glint_broad = pow(nh, 44.0) * outdoor.suncol_cspeed.rgb * 0.42;
    let sun_spec = (glint_sharp + glint_broad) * sun_vis;

    // Depth color absorption + sunlit shallow bed caustics (footprint-faded past Nyquist)
    let caust_aa = 1.0 - smoothstep(0.25, 1.1, fw);
    var caustic = 0.0;
    if caust_aa > 0.001 {
        let caust_a = vnoise(in.world.xz * 2.1 + in.flow * (t * 0.55) + vec2f(t * 0.35, -t * 0.28));
        let caust_b = vnoise(in.world.xz * 3.4 - in.flow * (t * 0.42) + vec2f(-t * 0.30, t * 0.44));
        caustic = pow(saturate(1.0 - abs(caust_a - caust_b) * 3.6), 3.0);
        if caust_aa < 1.0 {
            caustic *= caust_aa;
        }
    }
    var absorb: f32;
    var water_body: vec3f;
    if refract {
        let trans = exp(-outdoor.water_absorb.rgb * path);
        absorb = 1.0 - dot(trans, vec3f(1.0 / 3.0));
        let lit = 0.58 + 0.42 * sun_vis;
        water_body = ws_color(tap, 0.0) * trans + outdoor.water_scatter.rgb * lit * (1.0 - trans);
        water_body += outdoor.suncol_cspeed.rgb * caustic * exp(-depth * 1.35) * 0.30 * sun_vis * trans;
    } else {
        absorb = 1.0 - exp(-depth * 0.85);
        water_body = mix(outdoor.shallow_wlevel.rgb, outdoor.deep_wstr.rgb, absorb);
        water_body += outdoor.suncol_cspeed.rgb * caustic * exp(-depth * 1.35) * 0.30 * sun_vis;
        water_body *= 0.58 + 0.42 * sun_vis;
    }

    let dyn_spec = shade_dynamic_lights(in.world, n, v, water_body, 0.05, 0.14);
    var col = mix(water_body, sky_refl, saturate(fresnel)) + sun_spec + dyn_spec;

    // Animated frothy shoreline foam bands (footprint-filtered so distant shallows do not speckle)
    var foam = 0.0;
    let foam_aa = 1.0 - smoothstep(0.5, 2.2, fw);
    if depth < foam_depth && foam_aa > 0.001 {
        let edge_t = 1.0 - saturate(depth / foam_depth);
        let foam_uv = in.world.xz * 2.5 + in.flow * (t * 0.35) + vec2f(t * 0.22, -t * 0.18);
        var foam_n: f32;
        // First fade starts at octave 4 in fbm4_filtered. Keep the original FBM below it.
        if fw > 0.75 / (2.5 * 2.03 * 2.03 * 2.03) {
            foam_n = fbm4_filtered(foam_uv, fw * 2.5);
        } else {
            foam_n = fbm4(foam_uv);
        }
        let ripple = sin(depth * 14.0 - t * 3.2 + foam_n * 4.2) * 0.5 + 0.5;
        let band = smoothstep(0.32, 0.84, edge_t * 1.15 + (foam_n - 0.5) * 0.55) * (0.42 + 0.58 * ripple);
        let lace = smoothstep(0.45, 0.78, foam_n) * edge_t;
        foam = saturate(max(band * edge_t, lace * 0.85));
        if foam_aa < 1.0 {
            foam *= foam_aa;
        }
        let foam_col = mix(outdoor.horizon_cov.rgb * 0.78, vec3f(0.95, 0.97, 1.0) * (0.72 + 0.45 * sun_vis), 0.72);
        // Refracting water is opaque, so the edge fade and partial cover the blended path gets
        // from alpha (about 0.7 over the foam band) are applied to the foam directly.
        let foam_edge = select(1.0, 0.7 * smoothstep(0.0, 0.18, depth), refract);
        col = mix(col, foam_col, foam * 0.84 * foam_edge);
    }

    // Floating water lilies & pale yellow blossoms in calm coves
    var lily_alpha = 0.0;
    if in.lily_mask > 0.3 && depth > 0.10 {
        let lp = in.world.xz * 1.15;
        let cell = floor(lp);
        let frac = fract(lp);
        let seed = hash21(cell + vec2f(17.1, 31.7));
        let spawn_prob = saturate((in.lily_mask - 0.3) * 1.25);
        if seed < spawn_prob {
            let jitter = hash22(cell + vec2f(3.7, 9.1)) * 0.46 + vec2f(0.27);
            let drift = vec2f(sin(t * 0.85 + seed * 12.56), cos(t * 0.72 + seed * 9.42)) * 0.032;
            let local = frac - jitter - drift;
            let radius = 0.18 + 0.12 * hash21(cell + vec2f(53.2, 11.4));
            let dist = length(local);
            if dist < radius * 1.05 {
                let ang = atan2(local.y, local.x) + seed * 6.28318;
                let notch_ang = abs(fract(ang / 6.28318) - 0.5);
                let notch = smoothstep(0.025, 0.055, notch_ang);
                let pad_edge = 1.0 - smoothstep(radius * 0.88, radius, dist);
                let pad_mask = pad_edge * notch;
                if pad_mask > 0.01 {
                    let radial = saturate(dist / max(radius, 0.001));
                    let vein = 0.90 + 0.10 * sin(ang * 9.0);
                    let pad_rgb = mix(vec3f(0.08, 0.25, 0.07), vec3f(0.18, 0.37, 0.10), radial) * vein;
                    var pad_lit = shade_pbr(in.world, vec3f(0.0, 1.0, 0.0), pad_rgb, 0.0, 0.52, 1.0, vec3f(0.0));
                    if dynamic_lights.counts.y == 0u && !sky_ibl_enabled() {
                        pad_lit += pad_rgb * outdoor.horizon_cov.rgb * 0.28;
                    }
                    // Occasional floating pale-yellow water-lily blossom
                    let bloom_seed = hash21(cell + vec2f(91.3, 47.9));
                    if bloom_seed > 0.68 && dist < radius * 0.46 {
                        let petal_r = radius * (0.28 + 0.10 * cos(ang * 7.0));
                        let petal_mask = 1.0 - smoothstep(petal_r * 0.7, petal_r, dist);
                        let center_mask = 1.0 - smoothstep(radius * 0.06, radius * 0.13, dist);
                        let flower_rgb = mix(vec3f(0.98, 0.92, 0.56), vec3f(1.0, 0.72, 0.14), center_mask);
                        let flower_lit = flower_rgb * (0.55 + 0.70 * sun_vis);
                        pad_lit = mix(pad_lit, flower_lit, petal_mask);
                    }
                    col = mix(col, pad_lit, pad_mask);
                    lily_alpha = max(lily_alpha, pad_mask);
                }
            }
        }
    }

    if season_active() {
        col = season_shade_water(in.world, depth, in.shore_dist, n, v, sun_vis, sky_refl, col);
    }
    let ray_dir = safe_normalize(in.world - outdoor.cam_pos_time.xyz, vec3f(0.0, 0.0, -1.0));
    col = apply_atmosphere(col, in.world);
    col = eval_aerial_fog(col, in.world, ray_dir);

    let edge_alpha = smoothstep(0.0, 0.18, depth);
    let body_alpha = mix(0.68, 0.96, saturate(fresnel * 0.78 + absorb * 0.75 + foam * 0.60));
    var alpha = saturate(max(edge_alpha * body_alpha, lily_alpha * edge_alpha));
    if refract {
        alpha = smoothstep(0.0, 0.03, depth + 0.002);
    }

    return vec4f(max(col, vec3f(0.0)) * vis, alpha * vis);
}

@fragment fn water_fs(in: WaterOut) -> @location(0) vec4f {
    let t = outdoor.cam_pos_time.w * outdoor.water_wind.x;
    let wave_str = outdoor.deep_wstr.w;
    // Screen-space XZ footprint (metres/pixel) for anti-aliased distant waves, foam & caustics.
    let fw = xz_footprint(dpdx(in.world), dpdy(in.world));
    if outdoor.water_refr.x > 0.5 {
        let prep = water_refract_prep(in, t, wave_str, fw);
        return water_shade_body(in, t, wave_str, prep.n, prep.wave_filtered, fw, true, prep.tap, prep.path, prep.depth, prep.vis);
    }
    let depth = max(in.depth, 0.0);
    let wave = water_wave_normal(in.world.xz, in.flow, t, wave_str, fw);
    let vis = visibility_at(in.world);
    return water_shade_body(in, t, wave_str, wave.n, wave.wave_filtered, fw, false, vec2f(0.0), 0.0, depth, vis);
}

// Opaque-core + feather-edge split for refracting water (`outdoor.water_refr.x > 0.5`):
// `water_opaque_fs` (`blend: None`) writes all opaque water (`blend_a >= 1.0`), avoiding DX12
// 4x MSAA CROP blend-path sample collapse across shared water-triangle edges; `water_edge_fs`
// (`ALPHA_BLENDING`) handles only `blend_a < 1.0` (the 3 cm shore feather and fog-of-war cells)
// against exact per-sample MSAA destination colour, discarding before SSR/IBL on opaque pixels.
@fragment fn water_opaque_fs(in: WaterOut) -> @location(0) vec4f {
    let t = outdoor.cam_pos_time.w * outdoor.water_wind.x;
    let wave_str = outdoor.deep_wstr.w;
    let fw = xz_footprint(dpdx(in.world), dpdy(in.world));
    let prep = water_refract_prep(in, t, wave_str, fw);
    if prep.blend_a < 1.0 {
        discard;
    }
    let shaded = water_shade_body(in, t, wave_str, prep.n, prep.wave_filtered, fw, true, prep.tap, prep.path, prep.depth, prep.vis);
    return vec4f(shaded.rgb, 1.0);
}

@fragment fn water_edge_fs(in: WaterOut) -> @location(0) vec4f {
    let t = outdoor.cam_pos_time.w * outdoor.water_wind.x;
    let wave_str = outdoor.deep_wstr.w;
    let fw = xz_footprint(dpdx(in.world), dpdy(in.world));
    let prep = water_refract_prep(in, t, wave_str, fw);
    if prep.blend_a >= 1.0 {
        discard;
    }
    return water_shade_body(in, t, wave_str, prep.n, prep.wave_filtered, fw, true, prep.tap, prep.path, prep.depth, prep.vis);
}

// The spline ribbon has its own vertex ABI and keeps its authored water plane.
struct RiverWaterIn {
    @location(0) pos: vec3f,
    @location(1) depth: f32,
    @location(2) shore_dist: f32,
    @location(3) flow: vec2f,
    @location(4) river: f32,
};

struct RiverWaterOut {
    @builtin(position) clip: vec4f,
    @location(0) world: vec3f,
    @location(1) depth: f32,
    @location(2) shore_dist: f32,
    @location(3) flow: vec2f,
    @location(4) river: f32,
};

@vertex fn river_water_vs(v: RiverWaterIn) -> RiverWaterOut {
    return RiverWaterOut(camera.view_proj * vec4f(v.pos, 1.0), v.pos, v.depth, v.shore_dist, v.flow, v.river);
}

// Vertex velocity is a sparse world-space flow map. Backtrace the noise sample so
// its features travel downstream, and crossfade two staggered phases at their resets.
fn river_pattern(p: vec2f, flow: vec2f, t: f32, scale: f32) -> f32 {
    let a = fract(t * 0.5);
    let b = fract(t * 0.5 + 0.5);
    let uv = p * scale;
    let travel = flow * (2.0 * scale);
    let va = vnoise(uv - travel * a);
    let vb = vnoise(uv - travel * b + vec2f(19.3, 37.1));
    return mix(va, vb, abs(1.0 - 2.0 * a));
}

fn river_classic_height(p: vec2f, flow: vec2f, t: f32) -> f32 {
    return river_pattern(p, flow, t, 0.64) * 0.72
        + river_pattern(p + vec2f(11.1, -6.3), flow, t, 1.75) * 0.28;
}

fn river_classic_ssr(p: vec3f, r: vec3f, rough: f32) -> vec4f {
    let steps = i32(outdoor.water_ssr.y);
    let max_d = max(outdoor.water_ssr.z, 130.0);
    let thick = outdoor.water_ssr.w;
    let rz = dot(r, realism.forward.xyz);
    var len = max_d;
    if realism.origin.w > 0.5 && rz < 0.0 {
        // Keep the ray end in front of the camera (0.5 m short of the eye plane).
        len = min(len, max(realism_view_depth(p) - 0.5, 0.0) / -rz);
    }
    if len <= 0.0 {
        return vec4f(0.0);
    }
    var prev_t = 0.0;
    var hit_t = -1.0;
    for (var i = 1; i <= steps; i++) {
        let s = f32(i) / f32(steps);
        let t = len * s * s;
        let q = p + r * t;
        let sp = ws_pixel(q);
        let rel = (sp.xy - realism.viewport.xy) / realism.viewport.zw;
        if any(rel < vec2f(0.0)) || any(rel > vec2f(1.0)) || sp.z < 0.0 || sp.z > 1.0 {
            break;
        }
        let d = ws_depth(sp.xy);
        if d < 1.0 {
            let diff = realism_view_depth(q) - realism_view_depth(ws_world(sp.xy, d));
            if diff > 0.0 && diff < thick + (t - prev_t) {
                hit_t = t;
                break;
            }
        }
        prev_t = t;
    }
    if hit_t < 0.0 {
        return vec4f(0.0);
    }
    var a = prev_t;
    var b = hit_t;
    for (var k = 0; k < 5; k++) {
        let m = 0.5 * (a + b);
        let q = p + r * m;
        let sp = ws_pixel(q);
        let d = ws_depth(sp.xy);
        let diff = realism_view_depth(q) - realism_view_depth(ws_world(sp.xy, d));
        if d < 1.0 && diff > 0.0 {
            b = m;
        } else {
            a = m;
        }
    }
    let sp = ws_pixel(p + r * b);
    let rel = (sp.xy - realism.viewport.xy) / realism.viewport.zw;
    let edge = min(min(rel.x, 1.0 - rel.x), min(rel.y, 1.0 - rel.y));
    let w_edge = smoothstep(0.0, 0.08, edge);
    let w_dist = 1.0 - smoothstep(0.6 * max_d, max_d, b);
    let w_face = smoothstep(-0.45, -0.1, rz);
    let w_rough = 1.0 - smoothstep(0.3, 0.6, rough);
    let lod = min(rough * 6.0 + b * 0.01, 3.0);
    return vec4f(ws_color(sp.xy, lod), w_edge * w_dist * w_face * w_rough);
}

fn river_classic_shade(in: RiverWaterOut) -> vec4f {
    let t = outdoor.cam_pos_time.w * outdoor.water_wind.x;
    let wave_str = outdoor.deep_wstr.w;
    let foam_depth = max(outdoor.water_wind.y, 0.05);
    let refl_str = saturate(outdoor.water_wind.z);
    var depth = max(in.depth, 0.0);
    let river_screen = outdoor.water_refr.w > 0.5;

    // 4-octave scrolling wave normal
    let eps = 0.09;
    let h0 = river_classic_height(in.world.xz, in.flow, t);
    let hx = river_classic_height(in.world.xz + vec2f(eps, 0.0), in.flow, t);
    let hz = river_classic_height(in.world.xz + vec2f(0.0, eps), in.flow, t);
    let grad = vec2f(h0 - hx, h0 - hz) / eps;
    let n = normalize(vec3f(grad.x * wave_str * 0.95, 1.0, grad.y * wave_str * 0.95));

    let v = view_dir(in.world);
    let nv = max(dot(n, v), 0.001);
    let fresnel = (0.03 + 0.97 * pow(1.0 - nv, 5.0)) * refl_str;

    // Exact reflection of sky, clouds, sun & distant alpine mountains
    var refl_dir = reflect(-v, n);
    refl_dir.y = max(refl_dir.y, 0.015);
    // With sky IBL the baked cube (mip 0, no sun disc; glints below add the sun) replaces the
    // per-pixel analytic sky evaluation.
    var sky_refl: vec3f;
    if sky_ibl_enabled() {
        sky_refl = sky_specular(refl_dir, 0.0) * realism.ibl.y;
    } else {
        sky_refl = eval_sky_and_mountains(refl_dir);
    }
    if outdoor.water_ssr.x > 0.5 || river_screen {
        // March along a calmer normal: the full wave normal scatters screen-space hits into
        // noise, while the analytic/IBL sky fallback keeps the full-detail direction.
        var ssr_dir = reflect(-v, normalize(mix(vec3f(0.0, 1.0, 0.0), n, 0.4)));
        ssr_dir.y = max(ssr_dir.y, 0.015);
        let hit = river_classic_ssr(in.world, ssr_dir, 0.0);
        sky_refl = mix(sky_refl, hit.rgb, hit.a);
    }

    // Sunlit GGX HDR sparkle glints + shadow test
    let sun_dir = safe_sun_dir();
    let sun_vis = shadow_at(in.world, vec3f(0.0, 1.0, 0.0));
    let h_vec = safe_normalize(sun_dir + v, n);
    let nh = max(dot(n, h_vec), 0.0);
    let glint_sharp = pow(nh, 380.0) * outdoor.suncol_cspeed.rgb * outdoor.zenith_sunint.w * 1.4;
    let glint_broad = pow(nh, 44.0) * outdoor.suncol_cspeed.rgb * 0.42;
    let sun_spec = (glint_sharp + glint_broad) * sun_vis;

    // Depth color absorption + sunlit shallow bed caustics
    let caust_a = vnoise(in.world.xz * 2.1 + in.flow * (t * 0.55) + vec2f(t * 0.35, -t * 0.28));
    let caust_b = vnoise(in.world.xz * 3.4 - in.flow * (t * 0.42) + vec2f(-t * 0.30, t * 0.44));
    let caustic = pow(saturate(1.0 - abs(caust_a - caust_b) * 3.6), 3.0);
    var absorb: f32;
    var water_body: vec3f;
    let refract = outdoor.water_refr.x > 0.5 || river_screen;
    if refract {
        // Refraction: the scene behind the surface (copy taken before water) seen through a
        // Beer-Lambert column whose length comes from the prepass depth; the vertex depth is the
        // fallback where the prepass has nothing (sky, beyond the far ring).
        let px = in.clip.xy;
        let surf_z = realism_view_depth(in.world);
        let ray = safe_normalize(in.world - outdoor.cam_pos_time.xyz, vec3f(0.0, 0.0, -1.0));
        let d0 = ws_depth(px);
        var vert = depth;
        if d0 < 1.0 {
            vert = max(in.world.y - ws_world(px, d0).y, 0.0);
        }
        let shift = outdoor.water_refr.y * min(vert, 2.0);
        var tap = ws_pixel(in.world + vec3f(n.x, 0.0, n.z) * shift).xy;
        // Never refract something in front of the water into it.
        let dt = ws_depth(tap);
        if dt < 1.0 && realism_view_depth(ws_world(tap, dt)) < surf_z {
            tap = px;
        }
        let db = ws_depth(tap);
        var path: f32;
        if db < 1.0 {
            let bottom = ws_world(tap, db);
            path = distance(in.world, bottom);
            depth = max(in.world.y - bottom.y, 0.0);
        } else {
            path = depth / max(abs(ray.y), 0.05);
        }
        // Light reaching the bed crossed the column vertically before the view path back up.
        path = min(path + depth, 1000.0);
        let trans = exp(-outdoor.water_absorb.rgb * path);
        absorb = 1.0 - dot(trans, vec3f(1.0 / 3.0));
        let lit = 0.58 + 0.42 * sun_vis;
        water_body = ws_color(tap, 0.0) * trans + outdoor.water_scatter.rgb * lit * (1.0 - trans);
        water_body += outdoor.suncol_cspeed.rgb * caustic * exp(-depth * 1.35) * 0.30 * sun_vis * trans;
    } else {
        absorb = 1.0 - exp(-depth * 0.85);
        water_body = mix(outdoor.shallow_wlevel.rgb, outdoor.deep_wstr.rgb, absorb);
        water_body += outdoor.suncol_cspeed.rgb * caustic * exp(-depth * 1.35) * 0.30 * sun_vis;
        water_body *= 0.58 + 0.42 * sun_vis;
    }

    let dyn_spec = shade_dynamic_lights(in.world, n, v, water_body, 0.05, 0.14);
    var col = mix(water_body, sky_refl, saturate(fresnel)) + sun_spec + dyn_spec;

    // Advected foam on the bank and over rapids. Spline water has no lilies.
    let detail = river_pattern(in.world.xz, in.flow, t, 1.65);
    let filaments = river_pattern(in.world.xz + vec2f(-17.0, 31.0), in.flow, t, 0.72);
    let edge = 1.0 - smoothstep(0.06, foam_depth, depth);
    let bank = edge * smoothstep(0.39, 0.78, detail + 0.10 * filaments);
    let rapid = saturate(in.river - 1.0);
    let wake = rapid * smoothstep(0.36, 0.72, 0.70 * detail + 0.30 * filaments);
    let foam = saturate(max(bank * 0.75, wake));
    let foam_col = vec3f(0.85, 0.92, 0.96) * (0.55 + sun_vis * 0.48);
    col = mix(col, foam_col, foam * smoothstep(0.0, 0.10, depth));
    if season_active() {
        col = season_shade_water(in.world, depth, in.shore_dist, n, v, sun_vis, sky_refl, col);
    }

    let ray_dir = safe_normalize(in.world - outdoor.cam_pos_time.xyz, vec3f(0.0, 0.0, -1.0));
    col = apply_atmosphere(col, in.world);
    col = eval_aerial_fog(col, in.world, ray_dir);

    let edge_alpha = smoothstep(0.0, 0.18, depth);
    let body_alpha = mix(0.68, 0.96, saturate(fresnel * 0.78 + absorb * 0.75 + foam * 0.60));
    var alpha = saturate(edge_alpha * body_alpha);
    if refract {
        // The refracted scene already is the background: opaque, with a short soft edge where
        // the prepass and surface meet so MSAA edges do not show a seam.
        alpha = smoothstep(0.0, 0.03, depth + 0.002);
    }
    let vis = visibility_at(in.world);

    return vec4f(max(col, vec3f(0.0)) * vis, alpha * vis);
}

fn river_ssr_tap(p: vec3f, r: vec3f, px: vec2f) -> vec4f {
    let steps = i32(outdoor.water_ssr.y);
    let max_d = max(outdoor.water_ssr.z, 130.0);
    let thick = outdoor.water_ssr.w;
    let rz = dot(r, realism.forward.xyz);
    var len = max_d;
    if realism.origin.w > 0.5 && rz < 0.0 {
        // Keep the ray end in front of the camera (0.5 m short of the eye plane).
        len = min(len, max(realism_view_depth(p) - 0.5, 0.0) / -rz);
    }
    if len <= 0.0 {
        return vec4f(0.0);
    }
    var prev_t = 0.0;
    var hit_t = -1.0;
    for (var i = 1; i <= steps; i++) {
        let s = f32(i) / f32(steps);
        let t = len * s * s;
        let q = p + r * t;
        let sp = ws_pixel(q);
        let rel = (sp.xy - realism.viewport.xy) / realism.viewport.zw;
        if any(rel < vec2f(0.0)) || any(rel > vec2f(1.0)) || sp.z < 0.0 || sp.z > 1.0 {
            break;
        }
        let d = ws_depth(sp.xy);
        if d < 1.0 {
            let diff = realism_view_depth(q) - realism_view_depth(ws_world(sp.xy, d));
            if diff > 0.0 && diff < thick + (t - prev_t) {
                hit_t = t;
                break;
            }
        }
        prev_t = t;
    }
    if hit_t < 0.0 {
        return vec4f(0.0);
    }
    var a = prev_t;
    var b = hit_t;
    for (var k = 0; k < 5; k++) {
        let m = 0.5 * (a + b);
        let q = p + r * m;
        let sp = ws_pixel(q);
        let d = ws_depth(sp.xy);
        let diff = realism_view_depth(q) - realism_view_depth(ws_world(sp.xy, d));
        if d < 1.0 && diff > 0.0 {
            b = m;
        } else {
            a = m;
        }
    }
    let hit = p + r * b;
    let sp = ws_pixel(hit);
    let d = ws_depth(sp.xy);
    if d >= 1.0 {
        return vec4f(0.0);
    }

    // A depth jump at a silhouette can look like a crossing to the binary search.
    // Validate the refined hit against scene depth in metres before sampling radiance.
    let error_m = distance(hit, ws_world(sp.xy, d));
    let w_hit = 1.0 - smoothstep(0.0, max(thick, 1e-4), error_m);
    let travel_px = abs(sp.xy - px);
    let w_origin = smoothstep(1.0, 2.0, max(travel_px.x, travel_px.y));
    let rel = (sp.xy - realism.viewport.xy) / realism.viewport.zw;
    let edge = min(min(rel.x, 1.0 - rel.x), min(rel.y, 1.0 - rel.y));
    let w_edge = smoothstep(0.0, 0.08, edge);
    let w_dist = 1.0 - smoothstep(0.6 * max_d, max_d, b);
    let w_face = smoothstep(-0.45, -0.1, rz);
    return vec4f(sp.xy, min(b * 0.01, 3.0), w_edge * w_dist * w_face * w_hit * w_hit * w_origin);
}

// Use a local flow frame with a lower downstream frequency (~2.4:1 organic ripples). Transform
// velocity along with position so the stretched pattern still advects in world metres.
fn river_streak(p: vec2f, flow: vec2f, t: f32, scale: f32) -> f32 {
    let along = select(vec2f(1.0, 0.0), flow * inverseSqrt(max(dot(flow, flow), 1e-8)), dot(flow, flow) > 1e-8);
    let across = vec2f(-along.y, along.x);
    let q = vec2f(dot(p, along) * 0.42, dot(p, across));
    return river_pattern(q, vec2f(length(flow) * 0.42, 0.0), t, scale);
}

fn river_flow_height(p: vec2f, flow: vec2f, t: f32) -> f32 {
    let primary = river_streak(p, flow, t, 0.62) * 0.56;
    let fine = river_streak(p + vec2f(11.1, -6.3), flow, t, 1.45) * 0.28;
    // Gentle isotropic capillary octave breaks up parallel banding across wide shallow reaches.
    let cross = river_pattern(p + vec2f(-7.4, 15.2), flow * 0.85, t, 1.05) * 0.16;
    return primary + fine + cross;
}

@fragment fn flow_water_fs(in: RiverWaterOut) -> @location(0) vec4f {
    // Evaluate derivatives before the mode split, in uniform control flow.
    let dpx = dpdx(in.world);
    let dpy = dpdy(in.world);
    if in.river < 2.5 {
        return river_classic_shade(in);
    }
    // Landward of the waterline: a 0.2–0.4 m wet-sand lip. Not foam and not caustics.
    if in.shore_dist < 0.0 {
        let inland = -in.shore_dist;
        let lip = smoothstep(0.0, 0.035, inland);
        let outer = 1.0 - smoothstep(0.16, 0.40, inland);
        let alpha = saturate(lip * outer);
        let fw = max(length(dpx.xz), length(dpy.xz));
        let grain = terrain_fbm4(in.world.xz * 2.6 + vec2f(1.7, -4.2), fw * 2.6);
        let grit = terrain_fbm4(in.world.xz * 11.0 + vec2f(-3.0, 8.0), fw * 11.0);
        var sand = mix(vec3f(0.045, 0.038, 0.030), vec3f(0.11, 0.092, 0.068), grain);
        sand = mix(sand, sand * vec3f(0.82, 0.90, 0.84), (grit - 0.5) * 0.45);
        let sun_vis = shadow_at(in.world, vec3f(0.0, 1.0, 0.0));
        sand *= 0.62 + 0.38 * sun_vis;
        let ray_dir = safe_normalize(in.world - outdoor.cam_pos_time.xyz, vec3f(0.0, 0.0, -1.0));
        sand = apply_atmosphere(sand, in.world);
        sand = eval_aerial_fog(sand, in.world, ray_dir);
        let vis = visibility_at(in.world);
        return vec4f(max(sand, vec3f(0.0)) * vis, alpha * vis);
    }

    let t = outdoor.cam_pos_time.w * outdoor.water_wind.x;
    let wave_str = outdoor.deep_wstr.w;
    let refl_str = saturate(outdoor.water_wind.z);
    var depth = max(in.depth, 0.0);
    let river_screen = outdoor.water_refr.w > 0.5;

    // Derivatives of advected, flow-aligned microstructure
    let eps = 0.12;
    let h0 = river_flow_height(in.world.xz, in.flow, t);
    let hx = river_flow_height(in.world.xz + vec2f(eps, 0.0), in.flow, t);
    let hz = river_flow_height(in.world.xz + vec2f(0.0, eps), in.flow, t);
    let grad = vec2f(h0 - hx, h0 - hz) / eps;
    let n = normalize(vec3f(grad.x * wave_str * 0.85, 1.0, grad.y * wave_str * 0.85));

    let v = view_dir(in.world);
    // Water has IOR ~1.333: ((ior - 1) / (ior + 1))² ≈ 0.0204.
    // Use the mean surface on unresolved grazing microfacets to avoid horizon aliasing.
    let macro_n = normalize(mix(vec3f(0.0, 1.0, 0.0), n, 0.4));
    let nv = saturate(dot(macro_n, v));

    // Exact reflection of sky, clouds, sun & distant alpine mountains
    var refl_dir = reflect(-v, n);
    refl_dir = normalize(vec3f(refl_dir.x, max(refl_dir.y, 0.015), refl_dir.z));
    // With sky IBL the baked cube (mip 0, no sun disc; glints below add the sun) replaces the
    // per-pixel analytic sky evaluation.
    var sky_refl: vec3f;
    if sky_ibl_enabled() {
        sky_refl = sky_specular(refl_dir, 0.0) * realism.ibl.y;
    } else {
        sky_refl = eval_sky_and_mountains(refl_dir);
    }
    if outdoor.water_ssr.x > 0.5 || river_screen {
        // March along a calmer normal: the full wave normal scatters screen-space hits into
        // noise, while the analytic/IBL sky fallback keeps the full-detail direction.
        var ssr_dir = reflect(-v, macro_n);
        ssr_dir.y = max(ssr_dir.y, 0.015);
        let tap = river_ssr_tap(in.world, ssr_dir, in.clip.xy);
        if tap.a > 0.0 {
            sky_refl = mix(sky_refl, ws_color(tap.xy, tap.z), tap.a);
        }
    }

    // Smooth shadowed solar highlight along the actual wave normal (avoids isolated 1px
    // white sparkle aliasing across wide shallow reaches).
    let sun_dir = safe_sun_dir();
    let sun_vis = shadow_at(in.world, vec3f(0.0, 1.0, 0.0));
    let h_vec = safe_normalize(sun_dir + v, n);
    let nh = max(dot(n, h_vec), 0.0);
    let glint_sharp = pow(nh, 160.0) * 0.45 * outdoor.suncol_cspeed.rgb * outdoor.zenith_sunint.w;
    let glint_broad = pow(nh, 28.0) * outdoor.suncol_cspeed.rgb * 0.22;
    let sun_spec = (glint_sharp + glint_broad) * sun_vis * smoothstep(0.0, 0.03, sun_dir.y);

    // Depth color absorption + multi-layer organic sunlit shallow bed caustics.
    // Two rotated, warped noise layers at incommensurate scales/directions break up axis-aligned tiling.
    let c_rot1 = mat2x2f(0.80, -0.60, 0.60, 0.80);
    let c_rot2 = mat2x2f(0.454, 0.891, -0.891, 0.454);
    let c_warp = vec2f(
        fbm4(c_rot1 * in.world.xz * 0.35 + vec2f(t * 0.14, -t * 0.11)),
        fbm4(c_rot2 * in.world.xz * 0.35 + vec2f(-t * 0.12 + 5.7, t * 0.15 - 3.1)),
    ) * 1.35;
    let cp1 = c_rot1 * (in.world.xz + c_warp);
    let caust_1a = vnoise(cp1 * 1.85 + in.flow * (t * 0.52) + vec2f(t * 0.28, -t * 0.22));
    let caust_1b = vnoise(cp1 * 3.15 - in.flow * (t * 0.38) + vec2f(-t * 0.24, t * 0.34));
    let caustic_1 = pow(saturate(1.0 - abs(caust_1a - caust_1b) * 3.4), 2.8);
    let cp2 = c_rot2 * (in.world.xz - c_warp * 0.72 + vec2f(17.3, -11.9));
    let caust_2a = vnoise(cp2 * 1.18 + vec2f(-in.flow.y, in.flow.x) * (t * 0.31) + vec2f(t * 0.19, t * 0.26));
    let caust_2b = vnoise(cp2 * 2.47 + in.flow * (t * 0.27) + vec2f(-t * 0.29, -t * 0.17));
    let caustic_2 = pow(saturate(1.0 - abs(caust_2a - caust_2b) * 3.5), 2.6);
    let caust_mod = 0.45 + 0.55 * smoothstep(0.18, 0.84, fbm4(c_rot2 * in.world.xz * 0.28 + in.flow * (t * 0.15)));
    let caustic = saturate((caustic_1 * 0.62 + caustic_2 * 0.58) * caust_mod);
    var absorb: f32;
    var water_body: vec3f;
    let refract = outdoor.water_refr.x > 0.5 || river_screen;
    if refract {
        // Refraction: the scene behind the surface (copy taken before water) seen through a
        // Beer-Lambert column whose vertical depth comes from the prepass and whose underwater
        // optical path obeys Snell's law (water IOR 1.333, max refracted angle 48.6 deg).
        let px = in.clip.xy;
        let surf_z = realism_view_depth(in.world);
        let d0 = ws_depth(px);
        var vert = depth;
        if d0 < 1.0 {
            vert = max(in.world.y - ws_world(px, d0).y, 0.0);
        }
        let shift = outdoor.water_refr.y * min(vert, 2.0);
        var tap = ws_pixel(in.world + vec3f(n.x, 0.0, n.z) * shift).xy;
        // Never refract something in front of the water into it.
        let dt = ws_depth(tap);
        if dt < 1.0 && realism_view_depth(ws_world(tap, dt)) < surf_z {
            tap = px;
        }
        let db = ws_depth(tap);
        if db < 1.0 {
            let bottom = ws_world(tap, db);
            depth = max(in.world.y - bottom.y, 0.0);
        }
        let sin2_i = max(1.0 - nv * nv, 0.0);
        let cos_t = sqrt(max(1.0 - sin2_i * 0.5628, 0.435));
        let path = min(depth / cos_t + depth, 1000.0);
        let trans = exp(-outdoor.water_absorb.rgb * path);
        absorb = 1.0 - dot(trans, vec3f(1.0 / 3.0));
        let lit = 0.60 + 0.40 * sun_vis;
        water_body = ws_color(tap, 0.0) * trans + outdoor.water_scatter.rgb * lit * (1.0 - trans);
        water_body += outdoor.suncol_cspeed.rgb * caustic * exp(-depth * 1.10) * 0.30 * sun_vis * trans;
    } else {
        absorb = 1.0 - exp(-depth * 0.85);
        water_body = mix(outdoor.shallow_wlevel.rgb, outdoor.deep_wstr.rgb, absorb);
        water_body += outdoor.suncol_cspeed.rgb * caustic * exp(-depth * 1.10) * 0.30 * sun_vis;
        water_body *= 0.60 + 0.40 * sun_vis;
    }

    // Balance sky/castle reflection with shallow pebbled-bed visibility at low camera angles.
    let shallow_clear = 1.0 - smoothstep(0.08, 0.95, depth);
    let fresnel = (0.0204 + mix(0.70, 0.46, shallow_clear) * pow(1.0 - nv, 4.1)) * refl_str;
    let dyn_spec = shade_dynamic_lights(in.world, n, v, water_body, 0.05, 0.14);
    var col = mix(water_body, sky_refl, saturate(fresnel)) + sun_spec + dyn_spec;

    let streak = river_streak(in.world.xz + vec2f(-17.0, 31.0), in.flow, t, 1.75);
    let detail = river_pattern(in.world.xz, in.flow, t, 3.2);
    let wake = smoothstep(0.08, 0.68, in.river - 3.0);
    let patches = smoothstep(0.40, 0.82, 0.55 * streak + 0.45 * detail);
    let bank = (1.0 - smoothstep(0.25, 1.10, in.shore_dist))
        * (1.0 - smoothstep(0.08, 0.26, in.depth)) * mix(0.22, 0.52, patches);
    // Keep stone wakes lacy and localized rather than solid white horizontal bars.
    let foam = max(bank, wake * mix(0.28, 0.78, patches));
    let foam_col = vec3f(0.88, 0.93, 0.96) * (0.62 + 0.36 * sun_vis);
    col = mix(col, foam_col, foam * smoothstep(0.004, 0.065, in.depth));
    if season_active() {
        col = season_shade_water(in.world, depth, in.shore_dist, n, v, sun_vis, sky_refl, col);
    }

    let ray_dir = safe_normalize(in.world - outdoor.cam_pos_time.xyz, vec3f(0.0, 0.0, -1.0));
    col = apply_atmosphere(col, in.world);
    col = eval_aerial_fog(col, in.world, ray_dir);

    let edge_alpha = smoothstep(0.0, 0.18, depth);
    let body_alpha = mix(0.68, 0.96, saturate(fresnel * 0.78 + absorb * 0.75 + foam * 0.60));
    var alpha = saturate(edge_alpha * body_alpha);
    if refract {
        // The refracted scene already is the background: opaque, with a short soft edge where
        // the prepass and surface meet so MSAA edges do not show a seam.
        alpha = smoothstep(0.0, 0.03, depth + 0.002);
    }
    let vis = visibility_at(in.world);

    return vec4f(max(col, vec3f(0.0)) * vis, alpha * vis);
}

// ============================================================================
// 4. GPU-Instanced Wind-Swaying Grass / Reeds / Barley / Wildflowers
// ============================================================================

struct GrassVertIn {
    @location(0) local_pos: vec3f,
    @location(1) local_normal: vec3f,
    @location(2) uv_height: vec2f, // x in [-1, 1], y = v_height in [0, 1]
};

struct GrassInstIn {
    @location(3) pos_scale: vec4f,    // [x, y, z, scale]
    @location(4) yaw_kind_var: vec4f, // [yaw_rad, kind, hue_var, height_scale]
};

struct GrassOut {
    @builtin(position) clip: vec4f,
    @location(0) world: vec3f,
    @location(1) normal: vec3f,
    @location(2) uv_height: vec2f,
    @location(3) kind_var: vec2f,
};

@vertex fn grass_vs(v: GrassVertIn, inst: GrassInstIn) -> GrassOut {
    let base_pos = inst.pos_scale.xyz;
    let scale = max(inst.pos_scale.w, 0.05);
    let yaw = inst.yaw_kind_var.x;
    let kind = inst.yaw_kind_var.y;
    let hue_var = inst.yaw_kind_var.z;
    let height_scale = max(inst.yaw_kind_var.w, 0.1);
    let h = saturate(v.uv_height.y);

    // Sculpt silhouette slightly by botanical kind
    var w_mult = 1.0;
    var h_mult = 1.0;
    if kind >= 0.5 && kind < 1.5 {
        // Lakeside reed: slender & tall
        w_mult = 0.72;
        h_mult = 1.35;
    } else if kind >= 1.5 && kind < 2.5 {
        // Barley / wheat: tall with fuller grain head
        w_mult = mix(0.88, 1.25, smoothstep(0.55, 0.90, h));
        h_mult = 1.18;
    } else if kind >= 2.5 {
        // Wildflower: slender stem + blooming petal head
        w_mult = mix(0.75, 1.90, smoothstep(0.66, 0.86, h));
        h_mult = 0.96;
    }

    var lp = vec3f(
        v.local_pos.x * scale * w_mult,
        v.local_pos.y * scale * height_scale * h_mult,
        v.local_pos.z * scale * w_mult,
    );

    let s = sin(yaw);
    let c = cos(yaw);
    let rot_pos = vec3f(lp.x * c - lp.z * s, lp.y, lp.x * s + lp.z * c);
    let rot_n = normalize(vec3f(
        v.local_normal.x * c - v.local_normal.z * s,
        v.local_normal.y,
        v.local_normal.x * s + v.local_normal.z * c,
    ));

    // Rolling 2D wind gust waves + high-frequency tip flutter
    let time = outdoor.cam_pos_time.w;
    let wind_str = outdoor.water_wind.w;
    let wdir = safe_wind_dir();
    let gust = sin(base_pos.x * 0.13 + base_pos.z * 0.09 + time * 2.1)
        + 0.45 * sin(base_pos.x * 0.31 - base_pos.z * 0.24 + time * 3.7);
    let flutter = 0.22 * sin(time * 5.2 + hue_var * 19.3 + base_pos.x * 0.9);
    let sway = (0.35 + 0.65 * (gust * 0.5 + 0.5) + flutter) * wind_str * h * h * scale * height_scale * 0.55;

    var wind_offset = vec3f(wdir.x * sway, -abs(sway) * 0.20, wdir.y * sway);
    if grass_wind.gust_turb.z > 0.5 {
        let field = ambient_wind_at(grass_wind, grass_wind_tile, grass_wind_sampler, base_pos, grass_wind.offsets);
        let bend = field.velocity.xz * (0.11 + flutter * 0.05) * h * h * scale * height_scale;
        wind_offset = vec3f(bend.x, -length(bend) * 0.2, bend.y);
    }
    let world = base_pos + rot_pos + wind_offset;

    return GrassOut(
        camera.view_proj * vec4f(world, 1.0),
        world,
        rot_n,
        v.uv_height,
        vec2f(kind, hue_var),
    );
}

@fragment fn grass_fs(in: GrassOut, @builtin(front_facing) front: bool) -> @location(0) vec4f {
    gi_translucent = true;
    realism_begin(in.clip.xy, in.world);
    let h = saturate(in.uv_height.y);
    let kind = in.kind_var.x;
    let hue_var = saturate(in.kind_var.y);

    var n = select(-in.normal, in.normal, front);
    n = normalize(mix(n, vec3f(0.0, 1.0, 0.0), 0.55));

    // Botanical palette per kind
    var base_col = vec3f(0.16, 0.30, 0.08);
    if kind < 0.5 {
        // 0: Lush meadow grass (emerald root -> warm sunlit chartreuse tip)
        let root_c = vec3f(0.035, 0.07, 0.02);
        let tip_c = mix(vec3f(0.11, 0.19, 0.05), vec3f(0.20, 0.24, 0.07), hue_var);
        base_col = mix(root_c, tip_c, pow(h, 0.85));
    } else if kind < 1.5 {
        // 1: Lakeside tall reed (deep marsh green -> golden plume)
        let stalk = mix(vec3f(0.04, 0.08, 0.035), vec3f(0.12, 0.17, 0.07), h);
        let plume = mix(vec3f(0.42, 0.32, 0.13), vec3f(0.54, 0.42, 0.18), hue_var);
        base_col = mix(stalk, plume, smoothstep(0.68, 0.84, h));
    } else if kind < 2.5 {
        // 2: Hillside wheat / barley (ochre-olive base -> warm golden grain)
        let stalk = vec3f(0.20, 0.21, 0.07);
        let grain = mix(vec3f(0.54, 0.40, 0.12), vec3f(0.72, 0.54, 0.16), hue_var);
        base_col = mix(stalk, grain, smoothstep(0.25, 0.85, h));
    } else {
        // 3: Wildflower (fresh green stem + buttercup / daisy / lavender / poppy petals)
        let stem = mix(vec3f(0.07, 0.19, 0.05), vec3f(0.18, 0.34, 0.08), h);
        var petal = vec3f(0.95, 0.78, 0.12); // buttercup yellow
        if hue_var >= 0.28 && hue_var < 0.56 {
            petal = vec3f(0.96, 0.93, 0.84); // cream daisy
        } else if hue_var >= 0.56 && hue_var < 0.80 {
            petal = vec3f(0.60, 0.42, 0.92); // alpine lavender
        } else if hue_var >= 0.80 {
            petal = vec3f(0.90, 0.26, 0.18); // meadow poppy
        }
        base_col = mix(stem, petal, smoothstep(0.68, 0.80, h));
    }

    // With scanned terrain bound, meadow tufts take their colour from the ground layer under
    // them (low mip = local average) so blades and soil read as one surface.
    if outdoor.layer_scale_b.y > 0.5 && kind < 1.5 {
        let ground = textureSampleLevel(layer_albedo, layer_sampler, in.world.xz * outdoor.layer_scale_a.x, 0, 5.0).rgb;
        let root_g = ground * vec3f(0.55, 0.62, 0.45);
        let tip_g = ground * mix(vec3f(0.95, 1.10, 0.70), vec3f(1.15, 1.10, 0.75), hue_var);
        base_col = mix(base_col, mix(root_g, tip_g, pow(h, 0.8)), 0.8);
    }

    // Subtle central midrib brightening across each blade
    let blade_rib = 0.88 + 0.18 * (1.0 - abs(in.uv_height.x));
    base_col *= blade_rib;
    if season_active() {
        base_col = season_shade_grass(in.world, h, kind, hue_var, base_col);
    }

    let root_ao = mix(0.38, 1.0, smoothstep(0.0, 0.85, h));
    let sun_dir = safe_sun_dir();
    let v = view_dir(in.world);
    let sun_vis = lighting.sun.w * shadow_at(in.world, vec3f(0.0, 1.0, 0.0));

    // Soft wrap diffuse + backlit sun subsurface translucency
    let ndl_wrap = saturate((dot(n, sun_dir) + 0.45) / 1.45);
    let direct = base_col * sun_radiance() * (ndl_wrap * sun_vis / 3.141593);
    let back_scatter = pow(saturate(dot(-v, sun_dir)), 3.0);
    let sss = base_col * sun_radiance() * vec3f(1.22, 1.35, 0.65) * (0.18 + 0.82 * back_scatter) * h * sun_vis * 0.26;

    var amb = shade_pbr_ambient(n, v, base_col, 0.0, 0.78, root_ao);
    if dynamic_lights.counts.y == 0u && !sky_ibl_enabled() {
        let sky_hemi = mix(outdoor.horizon_cov.rgb, outdoor.zenith_sunint.rgb, 0.40) * 0.55;
        let ground_hemi = vec3f(0.08, 0.10, 0.05);
        amb += base_col * mix(ground_hemi, sky_hemi, 0.45 + 0.55 * h) * 0.46 * root_ao;
    }
    let dyn_lit = shade_dynamic_lights(in.world, n, v, base_col, 0.0, 0.78);

    var col = amb + (direct + sss) * root_ao + dyn_lit;
    let ray_dir = safe_normalize(in.world - outdoor.cam_pos_time.xyz, vec3f(0.0, 0.0, -1.0));
    col = apply_atmosphere(col, in.world);
    col = eval_aerial_fog(col, in.world, ray_dir);
    col *= visibility_at(in.world);

    return vec4f(max(col, vec3f(0.0)), 1.0);
}
