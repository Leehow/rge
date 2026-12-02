// Jimenez et al. 2016, Practical Realtime Strategies for Accurate Indirect Occlusion,
// slide 78. Port of Bevy v0.20.1 (a0577b5c) ssao/utils.wesl; see THIRD_PARTY.md.
fn ssao_multibounce(visibility: f32, base_color: vec3f) -> vec3f {
    let albedo = saturate(base_color);
    let a = 2.0404 * albedo - 0.3324;
    let b = -4.7951 * albedo + 0.6417;
    let c = 2.7552 * albedo + 0.6903;
    let x = vec3f(visibility);
    return max(x, ((x * a + b) * x + c) * x);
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
    let diff_ao = ssao_multibounce(ao, base_color);
    var ambient = base_color * lighting.factors.x * (1.0 - metal) * diff_ao;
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
        return ambient + irr * base_color * kd * diff_ao + spec;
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
        ambient = (ambient + hemi_irr * base_color * kd * diff_ao) + spec_env;
    }
    return ambient;
}
