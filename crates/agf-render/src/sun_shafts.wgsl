// Volumetric fog / sun shafts and valley fog in the shared linear-HDR aerosol pass.
// Compiled with the existing lighting prelude (`LIGHT_GROUP = 1`).
//
// World-space volumetric fog algorithm (6-plane AABB slab raytracing, per-step CSM shadow-map
// raymarch, Henyey-Greenstein phase function, Beer-Lambert extinction and light attenuation,
// interleaved-gradient-noise jitter) ported from Bevy v0.20.1
// (`https://github.com/bevyengine/bevy`, `crates/bevy_pbr/src/volumetric_fog/volumetric_fog.wesl`),
// dual-licensed MIT OR Apache-2.0 (used under MIT; full notice in `THIRD_PARTY.md`).
// Low-end screen-space radial option follows GPU Gems 3 ch.13.

const VOLFOG_FRAC_4_PI: f32 = 0.07957747154594767;

struct ShaftFrame {
    inv_view_proj: mat4x4f,
    view_proj: mat4x4f,
    far_planes: array<vec4f, 6>, // inward-normal slab planes (N, -N.Q) in world space
    cam_forward_radius: vec4f,   // xyz = camera forward unit dir, w = fog volume bounding radius
    viewport: vec4f,             // world viewport origin and size, in depth texels
    medium: vec4f,               // x = sigma_s, y = base height, z = inv scale height, w = max dist
    phase: vec4f,                // x = HG asymmetry g, y = sigma_a, z = steps (0=off), w = screen_space
    tint_jitter: vec4f,          // rgb = fog_color * light_tint * light_intensity, w = jitter (0..1)
    ambient_bias: vec4f,         // rgb = ambient_color * ambient_intensity, w = shadow_depth_bias
    controls: vec4f,             // x = near_focus, y = debug_view (0..4), z = explicit_volume, w = 0
    valley: vec4f,               // extinction (0 = off), base height, inverse scale height, start distance
    valley_phase: vec4f,         // x = valley HG asymmetry
};
@group(0) @binding(0) var<uniform> shaft: ShaftFrame;
@group(0) @binding(1) var shaft_depth: texture_depth_2d;
@group(0) @binding(2) var shaft_depth_msaa: texture_depth_multisampled_2d;
@group(0) @binding(3) var vol_tex: texture_2d<f32>;
@group(0) @binding(4) var vol_depth_tex: texture_2d<f32>;

@vertex fn shaft_vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    return vec4f(vec2f(f32((i << 1u) & 2u), f32(i & 2u)) * 2.0 - 1.0, 0.0, 1.0);
}

fn shaft_world(ndc: vec2f, depth: f32) -> vec3f {
    let h = shaft.inv_view_proj * vec4f(ndc, depth, 1.0);
    return h.xyz / h.w;
}

/// Henyey-Greenstein asymmetric phase function (Bevy `volumetric_fog.wesl`).
fn shaft_henyey_greenstein(neg_l_dot_v: f32, g: f32) -> f32 {
    let denom = max(1.0 + g * g - 2.0 * g * neg_l_dot_v, 1e-4);
    return VOLFOG_FRAC_4_PI * (1.0 - g * g) / (denom * sqrt(denom));
}

fn shaft_ign(px: vec2f) -> f32 {
    return fract(52.9829189 * fract(dot(floor(px), vec2f(0.06711056, 0.00583715))));
}

/// Sample cascade `c` via hardware 2x2 PCF comparison. Returns `(visibility, valid)`.
fn shaft_cascade_try(world: vec3f, c: i32) -> vec2f {
    let clip = lighting.light_clip[c] * vec4f(world, 1.0);
    if clip.w <= 0.0 {
        return vec2f(0.0, 0.0);
    }
    let ndc = clip.xyz / clip.w;
    let uv = ndc.xy * vec2f(0.5, -0.5) + vec2f(0.5);
    if any(uv < vec2f(0.0)) || any(uv > vec2f(1.0)) || ndc.z > 1.0 {
        return vec2f(0.0, 0.0);
    }
    // Samples on the sun side of the cascade's near plane have no caster above them.
    if ndc.z < 0.0 {
        return vec2f(1.0, 1.0);
    }
    let vis = textureSampleCompareLevel(shadow_texture, shadow_sampler, uv, c, ndc.z);
    return vec2f(vis, 1.0);
}

/// Sample cloud shadow transmittance and whether `world` projects inside the cloud shadow map.
/// Returns `(transmittance, in_cloud_bounds)`.
fn shaft_cloud_vis(world: vec3f) -> vec2f {
    let p0 = dynamic_lights.cloud_shadow[0];
    if p0.w < 0.5 {
        return vec2f(1.0, 0.0);
    }
    let p1 = dynamic_lights.cloud_shadow[1];
    let sun = lighting.sun.xyz;
    if sun.y <= 0.02 {
        return vec2f(0.0, 0.0);
    }
    if world.y >= p1.y {
        return vec2f(1.0, 1.0);
    }
    let y = min(world.y, p1.x);
    let q = world.xz + sun.xz * ((p1.x - y) / sun.y);
    let uv = (q - p0.xy) * p0.z;
    if any(uv < vec2f(0.0)) || any(uv > vec2f(1.0)) {
        return vec2f(0.0, 0.0);
    }
    let t = textureSampleLevel(cloud_shadow_tex, env_sampler, uv, 0.0).r;
    let above = 1.0 - saturate((world.y - p1.x) / max(p1.y - p1.x, 1.0));
    return vec2f(pow(max(t, 1e-4), above), 1.0);
}

/// View-space-Z cascade selection + CSM lookup with cascade fallback, seamless handoff to
/// cloud-shadow volumetric shafts beyond CSM (when clouds cast shadows), and OOB-to-0 semantics
/// (ported from Bevy `volumetric_fog.wesl` / `shadows.wesl` onto rge's 4-cascade CSM + clouds).
/// Returns `(visibility, chosen_cascade_as_f32, in_shadow_bounds)`.
/// Cascade index: 0..3 = CSM cascades, 4 = cloud-shadow-only beyond CSM, 5 = out of bounds.
fn shaft_visibility_info(world: vec3f, eye: vec3f) -> vec3f {
    let cloud = shaft_cloud_vis(world);
    let cloud_on = cloud.y > 0.5;
    if lighting.factors.y < 0.5 {
        return vec3f(cloud.x, select(0.0, 4.0, cloud_on), 1.0);
    }
    let p_shadow = world + lighting.sun.xyz * shaft.ambient_bias.w;
    let bounded = lighting.splits.x >= 1e30;
    let view_z = max(dot(world - eye, shaft.cam_forward_radius.xyz), 0.0);
    if !bounded && view_z > lighting.splits[SHADOW_CASCADES - 1] {
        if cloud_on {
            return vec3f(cloud.x, 4.0, 1.0);
        }
        return vec3f(0.0, 5.0, 0.0);
    }
    var c = 0;
    if !bounded {
        for (var i = 0; i < SHADOW_CASCADES - 1; i++) {
            if view_z > lighting.splits[c] {
                c += 1;
            }
        }
    }
    var sample = shaft_cascade_try(p_shadow, c);
    var chosen = c;
    // If a wide-FOV sample fell outside cascade `c`'s bounds, fall back to coarser cascades
    // before handing off to cloud shadows (or returning 0 outside shadow coverage per Bevy).
    if sample.y < 0.5 && !bounded {
        for (var k = 1; k < SHADOW_CASCADES; k++) {
            let next_c = c + k;
            if next_c >= SHADOW_CASCADES {
                break;
            }
            let alt = shaft_cascade_try(p_shadow, next_c);
            if alt.y > 0.5 {
                sample = alt;
                chosen = next_c;
                break;
            }
        }
    }
    if sample.y < 0.5 {
        if !bounded && cloud_on {
            return vec3f(cloud.x, 4.0, 1.0);
        }
        return vec3f(0.0, 5.0, 0.0);
    }
    var vis = sample.x;
    if !bounded {
        let begin = select(0.0, lighting.splits[max(chosen - 1, 0)], chosen > 0);
        let f = (view_z - begin) / max(lighting.splits[chosen] - begin, 1e-3);
        if chosen < SHADOW_CASCADES - 1 {
            if f > 0.88 {
                let next_s = shaft_cascade_try(p_shadow, chosen + 1);
                if next_s.y > 0.5 {
                    vis = mix(vis, next_s.x, smoothstep(0.88, 1.0, f));
                }
            }
        } else if cloud_on {
            // Smoothly hand off from CSM+cloud to cloud-only at the far end of cascade 3.
            vis = mix(vis, 1.0, smoothstep(0.85, 1.0, f));
        }
    }
    return vec3f(vis * cloud.x, f32(chosen), 1.0);
}

fn shaft_cascade_color(c: i32) -> vec3f {
    if c == 0 { return vec3f(0.95, 0.22, 0.22); }
    if c == 1 { return vec3f(0.22, 0.90, 0.30); }
    if c == 2 { return vec3f(0.22, 0.45, 0.98); }
    if c == 3 { return vec3f(0.95, 0.88, 0.20); }
    if c == 4 { return vec3f(0.15, 0.85, 0.90); }
    return vec3f(0.90, 0.15, 0.85);
}

fn shaft_scatter_at(ndc: vec2f, jitter_px: vec2f, depth: f32) -> vec4f {
    let debug_mode = i32(shaft.controls.y + 0.5);
    let eye = lighting.eye.xyz;
    let near = shaft_world(ndc, 0.0) - eye;
    let t_near = length(near);
    let dir = normalize(near);
    let bounded = lighting.splits.x >= 1e30;
    let cloud_shadow_on = dynamic_lights.cloud_shadow[0].w >= 0.5;
    let has_explicit_vol = shaft.controls.z > 0.5;
    let shadow_limit = select(lighting.splits.w, shaft.medium.w, bounded || cloud_shadow_on);
    let t_limit = min(shaft.medium.w, shadow_limit);

    // 6-plane fog volume slab intersection (Bevy `volumetric_fog.wesl:145-168`).
    var t_enter = t_near;
    var t_exit = t_limit;
    var misses = false;
    for (var plane_index = 0; plane_index < 6; plane_index += 1) {
        let plane = shaft.far_planes[plane_index];
        let dist = dot(plane.xyz, eye) + plane.w;
        let denom = dot(plane.xyz, dir);
        if abs(denom) < 1e-9 {
            if dist < 0.0 {
                misses = true;
            }
            continue;
        }
        let t = -dist / denom;
        if denom > 0.0 {
            t_enter = max(t_enter, t);
        } else {
            t_exit = min(t_exit, t);
        }
    }

    let unclipped_exit = t_exit;
    var depth_clipped = 0.0;
    if depth < 1.0 {
        let scene_t = dot(shaft_world(ndc, depth) - eye, dir);
        if scene_t < t_exit {
            depth_clipped = 1.0;
            t_exit = scene_t;
        }
    }
    let span = max(t_exit - t_enter, 0.0);
    if misses || span <= 1e-4 {
        if debug_mode != 0 {
            if debug_mode == 4 { return vec4f(0.0, 0.0, 0.0, 0.0); }
            return vec4f(0.02, 0.04, 0.12, 0.0);
        }
        return vec4f(0.0, 0.0, 0.0, 1.0);
    }

    let count = i32(shaft.phase.z);
    let inv_count = 1.0 / f32(count);
    let near_focus = shaft.controls.x;
    let jitter = shaft_ign(jitter_px);
    let sample_frac = mix(0.5, jitter, shaft.tint_jitter.w);
    let bounding_radius = shaft.cam_forward_radius.w;

    var transmittance = 1.0;
    var inscatter = 0.0;
    var vis_sum = 0.0;
    var vis_weight = 0.0;
    var cascade_accum = vec3f(0.0);

    for (var i = 0; i < count; i++) {
        if transmittance < 0.001 && debug_mode == 0 {
            break;
        }
        let u0 = f32(i) * inv_count;
        let u1 = f32(i + 1) * inv_count;
        let w0 = mix(u0, u0 * u0, near_focus);
        let w1 = mix(u1, u1 * u1, near_focus);
        let t0 = t_enter + span * w0;
        let t1 = t_enter + span * w1;
        let ds = max(t1 - t0, 1e-5);
        let t = t0 + ds * sample_frac;
        let p = eye + dir * t;

        let h_atten = exp(-max(p.y - shaft.medium.y, 0.0) * shaft.medium.z);
        let edge_fade = select(1.0 - smoothstep(t_limit * 0.85, t_limit, t), 1.0, has_explicit_vol);
        let density_scale = h_atten * edge_fade;
        let sigma_s = shaft.medium.x * density_scale;
        let sigma_a = shaft.phase.y * density_scale;
        let sigma_t = sigma_s + sigma_a;
        let step_t = exp(-sigma_t * ds);

        let vinfo = shaft_visibility_info(p, eye);
        let vis = vinfo.x;
        let w_dbg = max(density_scale, 0.05) * ds;
        vis_sum += vis * w_dbg;
        vis_weight += w_dbg;
        cascade_accum += shaft_cascade_color(i32(vinfo.y + 0.5)) * w_dbg;

        if vis > 0.0 && sigma_s > 0.0 {
            // Bevy `volumetric_fog.wesl:301`: self-attenuation of incoming directional light.
            let light_atten = exp(-sigma_t * bounding_radius);
            let step_scatter = (sigma_s / max(sigma_t, 1e-7)) * (1.0 - step_t);
            inscatter += transmittance * step_scatter * light_atten * vis;
        }
        transmittance *= step_t;
    }

    let hg = shaft_henyey_greenstein(clamp(dot(lighting.sun.xyz, dir), -1.0, 1.0), shaft.phase.x);
    let sun_light = sun_radiance() * lighting.sun.w * shaft.tint_jitter.rgb;
    let ambient_light = shaft.ambient_bias.rgb * (1.0 - transmittance);
    let radiance = inscatter * hg * sun_light + ambient_light;

    if debug_mode == 1 {
        let mean_vis = vis_sum / max(vis_weight, 1e-6);
        return vec4f(vec3f(mean_vis), 0.0);
    }
    if debug_mode == 2 {
        let mean_vis = vis_sum / max(vis_weight, 1e-6);
        let clip_ratio = select(0.0, 1.0 - span / max(unclipped_exit - t_enter, 1e-4), depth_clipped > 0.5);
        return vec4f(1.0 - mean_vis, mean_vis, clip_ratio * 0.35, 0.0);
    }
    if debug_mode == 3 {
        return vec4f(cascade_accum / max(vis_weight, 1e-6), 0.0);
    }
    if debug_mode == 4 {
        return vec4f(radiance, 0.0);
    }
    return vec4f(radiance, transmittance);
}

fn shaft_scatter(frag: vec4f, depth: f32) -> vec4f {
    let ndc = (frag.xy - shaft.viewport.xy) / shaft.viewport.zw * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0);
    return shaft_scatter_at(ndc, frag.xy, depth);
}

fn shaft_linear_view_z(ndc: vec2f, depth: f32) -> f32 {
    if depth >= 1.0 {
        return 1e6;
    }
    return max(dot(shaft_world(ndc, depth) - lighting.eye.xyz, shaft.cam_forward_radius.xyz), 0.0);
}

fn shaft_depth_weight(z_ref: f32, z_tap: f32) -> f32 {
    let ref_sky = z_ref >= 5e5;
    let tap_sky = z_tap >= 5e5;
    if ref_sky && tap_sky {
        return 1.0;
    }
    if ref_sky != tap_sky {
        return 0.0;
    }
    let sigma = max(z_ref * 0.06, 0.5);
    let r = (z_tap - z_ref) / sigma;
    return exp(-r * r * 2.0);
}

struct VolHalfOut {
    @location(0) color: vec4f,
    @location(1) depth_z: f32,
};

fn shaft_half_eval(frag: vec4f, depth: f32) -> VolHalfOut {
    let full_xy = clamp(
        shaft.viewport.xy + frag.xy * 2.0,
        shaft.viewport.xy + vec2f(0.5),
        shaft.viewport.xy + shaft.viewport.zw - vec2f(0.5),
    );
    let ndc = (full_xy - shaft.viewport.xy) / shaft.viewport.zw * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0);
    let color = shaft_scatter_at(ndc, frag.xy, depth);
    return VolHalfOut(color, shaft_linear_view_z(ndc, depth));
}

@fragment fn shaft_half_fs(@builtin(position) frag: vec4f) -> VolHalfOut {
    let min_px = vec2i(shaft.viewport.xy);
    let max_px = vec2i(shaft.viewport.xy + shaft.viewport.zw) - vec2i(1);
    let base = min_px + vec2i(floor(frag.xy)) * 2;
    let d00 = textureLoad(shaft_depth, clamp(base, min_px, max_px), 0);
    let d10 = textureLoad(shaft_depth, clamp(base + vec2i(1, 0), min_px, max_px), 0);
    let d01 = textureLoad(shaft_depth, clamp(base + vec2i(0, 1), min_px, max_px), 0);
    let d11 = textureLoad(shaft_depth, clamp(base + vec2i(1, 1), min_px, max_px), 0);
    let depth = min(min(d00, d10), min(d01, d11));
    return shaft_half_eval(frag, depth);
}

@fragment fn shaft_half_msaa_fs(@builtin(position) frag: vec4f) -> VolHalfOut {
    let min_px = vec2i(shaft.viewport.xy);
    let max_px = vec2i(shaft.viewport.xy + shaft.viewport.zw) - vec2i(1);
    let base = min_px + vec2i(floor(frag.xy)) * 2;
    let d00 = shaft_nearest_depth(clamp(base, min_px, max_px));
    let d10 = shaft_nearest_depth(clamp(base + vec2i(1, 0), min_px, max_px));
    let d01 = shaft_nearest_depth(clamp(base + vec2i(0, 1), min_px, max_px));
    let d11 = shaft_nearest_depth(clamp(base + vec2i(1, 1), min_px, max_px));
    let depth = min(min(d00, d10), min(d01, d11));
    return shaft_half_eval(frag, depth);
}

/// 3x3 cross-bilateral edge-preserving blur on the half-res volumetric buffer.
/// Cancels single-frame IGN jitter without bleeding across depth discontinuities.
@fragment fn shaft_bilateral_fs(@builtin(position) frag: vec4f) -> @location(0) vec4f {
    let dims = vec2i(textureDimensions(vol_tex));
    let max_p = dims - vec2i(1);
    let center = clamp(vec2i(floor(frag.xy)), vec2i(0), max_p);
    let z0 = textureLoad(vol_depth_tex, center, 0).r;
    var sum = vec4f(0.0);
    var wsum = 0.0;
    for (var dy = -1; dy <= 1; dy++) {
        for (var dx = -1; dx <= 1; dx++) {
            let manhattan = abs(dx) + abs(dy);
            let sw = select(select(1.0, 2.0, manhattan == 1), 4.0, manhattan == 0);
            let p = clamp(center + vec2i(dx, dy), vec2i(0), max_p);
            let z_tap = textureLoad(vol_depth_tex, p, 0).r;
            let w = sw * shaft_depth_weight(z0, z_tap);
            sum += textureLoad(vol_tex, p, 0) * w;
            wsum += w;
        }
    }
    if wsum <= 1e-6 {
        return textureLoad(vol_tex, center, 0);
    }
    return sum / wsum;
}

fn shaft_upsample_eval(frag: vec4f, depth: f32) -> vec4f {
    let ndc = (frag.xy - shaft.viewport.xy) / shaft.viewport.zw * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0);
    let z_full = shaft_linear_view_z(ndc, depth);
    let dims = vec2i(textureDimensions(vol_tex));
    let max_p = dims - vec2i(1);
    let hcoord = (frag.xy - shaft.viewport.xy) * 0.5 - vec2f(0.5);
    let p0 = vec2i(floor(hcoord));
    let f = clamp(hcoord - vec2f(p0), vec2f(0.0), vec2f(1.0));
    let offs = array<vec2i, 4>(vec2i(0, 0), vec2i(1, 0), vec2i(0, 1), vec2i(1, 1));
    let bws = array<f32, 4>(
        (1.0 - f.x) * (1.0 - f.y),
        f.x * (1.0 - f.y),
        (1.0 - f.x) * f.y,
        f.x * f.y,
    );
    var sum = vec4f(0.0);
    var wsum = 0.0;
    var best_rgba = vec4f(0.0, 0.0, 0.0, 1.0);
    var best_dz = 1e30;
    for (var i = 0; i < 4; i++) {
        let p = clamp(p0 + offs[i], vec2i(0), max_p);
        let rgba = textureLoad(vol_tex, p, 0);
        let z_tap = textureLoad(vol_depth_tex, p, 0).r;
        let dz = abs(z_tap - z_full);
        if dz < best_dz {
            best_dz = dz;
            best_rgba = rgba;
        }
        let w = bws[i] * shaft_depth_weight(z_full, z_tap);
        sum += rgba * w;
        wsum += w;
    }
    let vol = select(best_rgba, sum / wsum, wsum > 1e-4);
    return shaft_over_valley(vol, frag, depth);
}

@fragment fn shaft_upsample_fs(@builtin(position) frag: vec4f) -> @location(0) vec4f {
    let depth = textureLoad(shaft_depth, vec2i(frag.xy), 0);
    return shaft_upsample_eval(frag, depth);
}

@fragment fn shaft_upsample_msaa_fs(@builtin(position) frag: vec4f) -> @location(0) vec4f {
    let depth = shaft_nearest_depth(vec2i(frag.xy));
    return shaft_upsample_eval(frag, depth);
}

// Mean density (relative to extinction at base) over a segment ordered by height.
fn valley_mean_density(a: f32, b: f32) -> f32 {
    let low = min(a, b);
    let high = max(a, b);
    if high <= 0.0 { return 1.0; }
    let above = high - max(low, 0.0);
    // (1 - exp(-above)) / above, with the horizontal-ray limit.
    var average = 1.0 - above * (0.5 - above / 6.0);
    if above >= 0.01 { average = (1.0 - exp(-above)) / above; }
    if low >= 0.0 { return exp(-low) * average; }
    // Below the base the density is capped; integrate the portions separately.
    return (-low + above * average) / (high - low);
}

fn valley_scatter(frag: vec4f, depth: f32) -> vec4f {
    if shaft.valley.x == 0.0 { return vec4f(0.0, 0.0, 0.0, 1.0); }
    let ndc = (frag.xy - shaft.viewport.xy) / shaft.viewport.zw * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0);
    let eye = lighting.eye.xyz;
    let delta = shaft_world(ndc, depth) - eye;
    let distance_m = length(delta);
    let start = shaft.valley.w;
    if distance_m <= start { return vec4f(0.0, 0.0, 0.0, 1.0); }
    let ray = delta / distance_m;
    let low_end = (eye.y + ray.y * start - shaft.valley.y) * shaft.valley.z;
    let far_end = (eye.y + delta.y - shaft.valley.y) * shaft.valley.z;
    let tau = shaft.valley.x * (distance_m - start) * valley_mean_density(low_end, far_end);
    let t = exp(-tau);

    var ambient = 0.5 * (dynamic_lights.sky_spec.rgb + dynamic_lights.ground_hemi.rgb);
    if sky_ibl_enabled() {
        let up = vec3f(0.0, 1.0, 0.0);
        ambient = 0.5 * (sky_irradiance(up) + sky_irradiance(-up));
    }
    let g = shaft.valley_phase.x;
    let mu = clamp(dot(ray, lighting.sun.xyz), -1.0, 1.0);
    let hg = shaft_henyey_greenstein(mu, g);
    let fog_light = ambient + sun_radiance() * lighting.sun.w * hg;
    return vec4f(fog_light * (1.0 - t), t);
}

fn shaft_over_valley(shafts: vec4f, frag: vec4f, depth: f32) -> vec4f {
    // Debug views overwrite the framebuffer directly without valley fog compositing.
    if i32(shaft.controls.y + 0.5) != 0 { return shafts; }
    // Keep the legacy entry/output untouched when valley fog is off.
    if shaft.valley.x == 0.0 { return shafts; }
    let valley = valley_scatter(frag, depth);
    return vec4f(shafts.rgb + shafts.a * valley.rgb, shafts.a * valley.a);
}

struct ShaftRadial {
    ndc: vec2f,
    ray: vec2f,
    optical_depth: f32,
    scatter_albedo: f32,
    angular_weight: f32,
};

fn shaft_radial_frame(frag: vec4f, depth: f32) -> ShaftRadial {
    let ndc = (frag.xy - shaft.viewport.xy) / shaft.viewport.zw * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0);
    let sun_clip = shaft.view_proj * vec4f(lighting.sun.xyz, 0.0);
    var frame = ShaftRadial(ndc, vec2f(0.0), 0.0, 0.0, 0.0);
    // A source behind the eye has no valid screen projection. Fade as it approaches that plane.
    if sun_clip.w <= 0.02 { return frame; }
    let delta = sun_clip.xy / sun_clip.w - ndc;
    frame.ray = delta * min(1.0, 2.0 / max(length(delta), 1e-4));
    let eye = lighting.eye.xyz;
    let near = shaft_world(ndc, 0.0) - eye;
    let ray = normalize(near);
    let limit = shaft.medium.w;
    var end = limit;
    if depth < 1.0 { end = min(end, dot(shaft_world(ndc, depth) - eye, ray)); }
    let start = length(near);
    let mid_height = eye.y + ray.y * (start + end) * 0.5;
    let sigma_t = shaft.medium.x + shaft.phase.y;
    frame.optical_depth = max(end - start, 0.0) * sigma_t
        * exp(-max(mid_height - shaft.medium.y, 0.0) * shaft.medium.z);
    frame.scatter_albedo = shaft.medium.x / max(sigma_t, 1e-7);
    let mu = clamp(dot(ray, lighting.sun.xyz), -1.0, 1.0);
    let hg = shaft_henyey_greenstein(mu, shaft.phase.x);
    frame.angular_weight = hg * smoothstep(0.02, 0.20, sun_clip.w) * smoothstep(0.25, 0.85, mu);
    return frame;
}

/// GPU Gems 3 ch.13 light-source occlusion mask: unoccluded sky near the solar corona,
/// modulated by cloud transmission when clouds cast shadows.
fn shaft_radial_mask(ndc: vec2f, depth: f32) -> f32 {
    if depth < 1.0 { return 0.0; }
    let eye = lighting.eye.xyz;
    let ray = normalize(shaft_world(ndc, 0.0) - eye);
    let mu = clamp(dot(ray, lighting.sun.xyz), -1.0, 1.0);
    // Concentrate emission around the sun disc & corona rather than lighting the whole sky.
    let cone = smoothstep(0.85, 0.998, mu);
    let sun_mask = cone * cone;
    if sun_mask <= 0.0 { return 0.0; }
    if dynamic_lights.cloud_shadow[0].w < 0.5 { return sun_mask; }
    let base = dynamic_lights.cloud_shadow[1].x;
    if ray.y <= 0.01 || base <= eye.y { return sun_mask; }
    return sun_mask * cloud_vis_at(eye + ray * ((base - eye.y) / ray.y));
}

fn shaft_radial_uv(ndc: vec2f) -> vec2f {
    return ndc * vec2f(0.5, -0.5) + vec2f(0.5);
}

fn shaft_radial_inside(uv: vec2f) -> bool {
    return all(uv >= vec2f(0.0)) && all(uv < vec2f(1.0));
}

fn shaft_radial_pixel(uv: vec2f) -> vec2i {
    return vec2i(floor(shaft.viewport.xy + uv * shaft.viewport.zw));
}

fn shaft_radial_finish(frame: ShaftRadial, sum: f32, weight: f32, pixel_mask: f32) -> vec4f {
    let debug_mode = i32(shaft.controls.y + 0.5);
    let vis = sum / max(weight, 1e-5);
    let t = exp(-frame.optical_depth);
    let scatter = (1.0 - t) * vis;
    let radiance = scatter * frame.angular_weight * frame.scatter_albedo
        * lighting.sun.w * sun_radiance() * shaft.tint_jitter.rgb;
    if debug_mode == 1 { return vec4f(vec3f(vis), 0.0); }
    if debug_mode == 2 { return vec4f(vec3f(pixel_mask), 0.0); }
    if debug_mode == 3 { return vec4f(0.2, 0.6, 0.9, 0.0); }
    if debug_mode == 4 { return vec4f(radiance, 0.0); }
    return vec4f(radiance, t);
}

fn shaft_nearest_depth(p: vec2i) -> f32 {
    // Stop at the closest covered sample, rather than scattering through a thin silhouette.
    var depth = 1.0;
    for (var i = 0; i < i32(textureNumSamples(shaft_depth_msaa)); i++) {
        depth = min(depth, textureLoad(shaft_depth_msaa, p, i));
    }
    return depth;
}

@fragment fn shaft_fs(@builtin(position) frag: vec4f) -> @location(0) vec4f {
    let depth = textureLoad(shaft_depth, vec2i(frag.xy), 0);
    if shaft.phase.z == 0.0 { return valley_scatter(frag, depth); }
    if shaft.phase.w < 0.5 { return shaft_over_valley(shaft_scatter(frag, depth), frag, depth); }
    let frame = shaft_radial_frame(frag, depth);
    let debug_mode = i32(shaft.controls.y + 0.5);
    if frame.angular_weight <= 0.0 {
        if debug_mode != 0 { return vec4f(0.0, 0.0, 0.0, 0.0); }
        return valley_scatter(frag, depth);
    }
    let pixel_mask = shaft_radial_mask(frame.ndc, depth);
    let sample_frac = mix(0.5, shaft_ign(frag.xy), shaft.tint_jitter.w);
    var sum = 0.0;
    var weight = 0.0;
    for (var i = 0; i < i32(shaft.phase.z); i++) {
        let s = (f32(i) + sample_frac) / shaft.phase.z;
        let tap = frame.ndc + frame.ray * s;
        let uv = shaft_radial_uv(tap);
        let w = exp(-3.0 * s);
        // Count outside taps as no light, without clamping them into a bright screen border.
        weight += w;
        if shaft_radial_inside(uv) {
            sum += w * shaft_radial_mask(tap, textureLoad(shaft_depth, shaft_radial_pixel(uv), 0));
        }
    }
    return shaft_over_valley(shaft_radial_finish(frame, sum, weight, pixel_mask), frag, depth);
}

@fragment fn shaft_msaa_fs(@builtin(position) frag: vec4f) -> @location(0) vec4f {
    let depth = shaft_nearest_depth(vec2i(frag.xy));
    if shaft.phase.z == 0.0 { return valley_scatter(frag, depth); }
    if shaft.phase.w < 0.5 { return shaft_over_valley(shaft_scatter(frag, depth), frag, depth); }
    let frame = shaft_radial_frame(frag, depth);
    let debug_mode = i32(shaft.controls.y + 0.5);
    if frame.angular_weight <= 0.0 {
        if debug_mode != 0 { return vec4f(0.0, 0.0, 0.0, 0.0); }
        return valley_scatter(frag, depth);
    }
    let pixel_mask = shaft_radial_mask(frame.ndc, depth);
    let sample_frac = mix(0.5, shaft_ign(frag.xy), shaft.tint_jitter.w);
    var sum = 0.0;
    var weight = 0.0;
    for (var i = 0; i < i32(shaft.phase.z); i++) {
        let s = (f32(i) + sample_frac) / shaft.phase.z;
        let tap = frame.ndc + frame.ray * s;
        let uv = shaft_radial_uv(tap);
        let w = exp(-3.0 * s);
        weight += w;
        if shaft_radial_inside(uv) {
            sum += w * shaft_radial_mask(tap, shaft_nearest_depth(shaft_radial_pixel(uv)));
        }
    }
    return shaft_over_valley(shaft_radial_finish(frame, sum, weight, pixel_mask), frag, depth);
}
