/// Thin-sheet leaf transmission (Barré-Brisebois & Bouchard 2011 distorted half-vector + wrapped
/// back-face diffuse transmission + Beer-Lambert optical thickness + chlorophyll spectral shift).
fn foliage_sun_transmission(
    world: vec3f,
    n: vec3f,
    albedo: vec3f,
    shell_open: f32,
    mat_trans: f32,
    mat_thick: f32,
    mat_tint: vec3f,
) -> vec3f {
    let f0 = dynamic_lights.foliage[0]; // x=on, y=strength, z=distortion, w=power
    let f1 = dynamic_lights.foliage[1]; // x=wrap, y=extinction, z=shadow_floor, w=screen_ao_weight
    let f2 = dynamic_lights.foliage[2]; // rgb=tint, w=sky_up_bias
    let f3 = dynamic_lights.foliage[3]; // x=sky_trans, y=ao_floor, z=shell_power
    let v = view_dir(world);
    let l = lighting.sun.xyz;
    let shell = pow(saturate(shell_open), f3.z);
    var thickness = 1.0 - shell;
    var tint = f2.rgb;
    var strength = f0.y;
    if mat_trans > 0.0 {
        thickness = saturate(thickness * 0.5 + mat_thick * 0.5);
        tint = tint * mat_tint;
        strength = strength * mat_trans;
    }
    let atten = exp(-thickness * f1.y);
    // Offset shadow lookup toward the sun-facing side of the thin card so outer backlit leaves are
    // not falsely self-shadowed while interior cards remain shadowed by outer canopy layers.
    let n_sun = select(-n, n, dot(n, l) >= 0.0);
    let sh = cascade_shadow_at(world, n_sun);
    let vis = lighting.sun.w * mix(f1.z, 1.0, sh) * cloud_vis_at(world);
    let exit_raw = -l + n * f0.z;
    let exit_len = length(exit_raw);
    let exit_dir = select(-l, exit_raw / max(exit_len, 1e-6), exit_len > 1e-6);
    let back_nl = saturate((dot(-n, l) + 0.35) / 1.35);
    let fwd = pow(saturate(dot(v, exit_dir)), f0.w) * back_nl;
    let wrap = back_nl * f1.x;
    return albedo * tint * sun_radiance() * vis * (fwd + wrap) * atten * strength / 3.141593;
}

/// Canopy sky-light ambient for porous foliage cards: prevents screen-space GTAO from crushing
/// outer canopy rim leaves to near black, biases outer/rim normals toward the upper sky dome, and
/// adds overhead sky light transmitted through thin outer leaves.
fn foliage_sky_ambient(
    n: vec3f,
    v: vec3f,
    base_color: vec3f,
    metal: f32,
    rough: f32,
    ao_material: f32,
    shell_open: f32,
) -> vec3f {
    let f1 = dynamic_lights.foliage[1];
    let f2 = dynamic_lights.foliage[2];
    let f3 = dynamic_lights.foliage[3];
    let shell = pow(saturate(shell_open), f3.z);
    let thickness = 1.0 - shell;
    let atten = exp(-thickness * f1.y);
    let leaf_ao = ao_material * mix(f3.y, 1.0, shell);
    let eff_screen_ao = mix(screen_ao.x, max(screen_ao.x, 0.65), (1.0 - f1.w) * shell);
    let ao = leaf_ao * eff_screen_ao;
    let n_sky_raw = mix(n, vec3f(0.0, 1.0, 0.0), f2.w * shell);
    let n_sky_len = length(n_sky_raw);
    let n_sky = select(vec3f(0.0, 1.0, 0.0), n_sky_raw / max(n_sky_len, 1e-6), n_sky_len > 1e-6);
    let diff_ao = vec3f(ao);
    var ambient = base_color * lighting.factors.x * (1.0 - metal) * diff_ao;
    var sky_up = vec3f(0.0);
    if sky_ibl_enabled() {
        let f0 = mix(vec3f(0.04), base_color, metal);
        let nv = max(dot(n, v), 0.001);
        let f_env = f0 + (max(vec3f(1.0 - rough), f0) - f0) * pow(1.0 - nv, 5.0);
        let kd = (vec3f(1.0) - f_env) * (1.0 - metal);
        let irr = sky_irradiance(n_sky) * realism.ibl.x * gi_term.a + gi_term.rgb;
        let spec_ao = select(ao, specular_occlusion(nv, ao, rough), spec_occlusion_on);
        let spec = sky_specular(reflect(-v, n), rough) * f_env * realism.ibl.y * spec_ao
            * gi_specular_scale();
        sky_up = sky_irradiance(vec3f(0.0, 1.0, 0.0)) * realism.ibl.x * gi_term.a;
        ambient = ambient + irr * base_color * kd * diff_ao + spec;
    } else if dynamic_lights.counts.y != 0u {
        let hemi_t = n_sky.y * 0.5 + 0.5;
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
        sky_up = dynamic_lights.sky_spec.rgb * gi_term.a;
        ambient = (ambient + hemi_irr * base_color * kd * diff_ao) + spec_env;
    }
    let sky_trans = sky_up * (f3.x * atten * shell) * base_color * vec3f(1.15, 1.15, 0.45) * (1.0 - metal);
    return ambient + sky_trans;
}

/// Complete PBR + transmission shading for foliage cards (selected via dedicated pipelines when
/// `foliage_lighting` is enabled so default OFF pipelines stay bit-for-bit identical).
fn shade_foliage_pbr(
    world: vec3f,
    n: vec3f,
    base_color: vec3f,
    metal: f32,
    rough: f32,
    ao_material: f32,
    emission: vec3f,
    shell_open: f32,
    mat_trans: f32,
    mat_thick: f32,
    mat_tint: vec3f,
) -> vec3f {
    let v = view_dir(world);
    if gi_capture_on {
        gi_capture_albedo = base_color;
    }
    let f1 = dynamic_lights.foliage[1];
    let f3 = dynamic_lights.foliage[3];
    let shell = pow(saturate(shell_open), f3.z);
    let eff_cs = mix(screen_ao.y, 1.0, (1.0 - f1.w) * shell);
    let sun_vis = lighting.sun.w * shadow_at(world, n) * eff_cs;
    let sun_direct = sun_vis * sun_radiance() * pbr_brdf(n, v, lighting.sun.xyz, base_color, metal, rough);
    let amb = foliage_sky_ambient(n, v, base_color, metal, rough, ao_material, shell_open);
    let dyn_lit = shade_dynamic_lights(world, n, v, base_color, metal, rough);
    let trans = foliage_sun_transmission(world, n, base_color, shell_open, mat_trans, mat_thick, mat_tint);
    return emission + amb + sun_direct + dyn_lit + trans;
}

