// Surface weathering and projected decals in the forward main pass (docs/08 §8.3e).
// `surface_shade` edits a material's albedo / roughness / normal before lighting. With
// `surface.flags.xy == 0` it returns immediately and shading is bit-for-bit unchanged.
@group(LIGHT_GROUP) @binding(12) var<uniform> surface: SurfaceGpu;
@group(LIGHT_GROUP) @binding(13) var<storage, read> decals: array<DecalGpu>;
@group(LIGHT_GROUP) @binding(14) var<storage, read> decal_tiles: array<u32>;
@group(LIGHT_GROUP) @binding(15) var decal_albedo: texture_2d_array<f32>;
@group(LIGHT_GROUP) @binding(16) var decal_aux: texture_2d_array<f32>;
@group(LIGHT_GROUP) @binding(17) var decal_sampler: sampler;

const SURFACE_TERRAIN: u32 = 1u;
const SURFACE_MODELS: u32 = 2u;

struct SurfaceState {
    albedo: vec3f,
    rough: f32,
    n: vec3f,
    wet: f32,
};

fn sf_hash3(p: vec3f) -> f32 {
    var q = fract(p * 0.1031);
    q += dot(q, q.zyx + 31.32);
    return fract((q.x + q.y) * q.z);
}

fn sf_noise3(p: vec3f) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = mix(mix(sf_hash3(i), sf_hash3(i + vec3f(1.0, 0.0, 0.0)), u.x),
                mix(sf_hash3(i + vec3f(0.0, 1.0, 0.0)), sf_hash3(i + vec3f(1.0, 1.0, 0.0)), u.x), u.y);
    let b = mix(mix(sf_hash3(i + vec3f(0.0, 0.0, 1.0)), sf_hash3(i + vec3f(1.0, 0.0, 1.0)), u.x),
                mix(sf_hash3(i + vec3f(0.0, 1.0, 1.0)), sf_hash3(i + vec3f(1.0, 1.0, 1.0)), u.x), u.y);
    return mix(a, b, u.z);
}

// Three-octave value noise in [0, 1]; octaves finer than ~2 px fade to the mean.
fn sf_fbm(p: vec3f, footprint: f32) -> f32 {
    var sum = 0.0;
    var amp = 0.5;
    var q = p;
    var fw = footprint;
    for (var o = 0; o < 3; o++) {
        let keep = 1.0 - smoothstep(0.5, 2.0, fw);
        sum += amp * mix(0.5, sf_noise3(q), keep);
        amp *= 0.5;
        q = q * 2.03 + vec3f(17.1, -3.7, 9.2);
        fw *= 2.03;
    }
    return sum / 0.875;
}

fn sf_luma(c: vec3f) -> f32 {
    return dot(c, vec3f(0.2126, 0.7152, 0.0722));
}

fn surface_active() -> bool {
    return realism_bit(REALISM_SURFACE_ON) && (surface.flags.x | surface.flags.y) != 0u;
}

// Screen-space inputs (decal tile lists, prepass cavity) exist only in the main pass; the GI
// bake (voxel raster / probe trace) and captures must not read them (§8.3i).
fn surface_screen_inputs() -> bool {
    return realism_pass() == REALISM_PASS_MAIN;
}

// Projected decals from this pixel's tile list. `dpx` / `dpy` are the screen derivatives of
// `world` (taken in uniform control flow by the caller) for anisotropic atlas filtering.
fn apply_decals(s: ptr<function, SurfaceState>, world: vec3f, n_geom: vec3f, frag: vec2f, dpx: vec3f, dpy: vec3f, receiver: u32, road_weight: f32) {
    if !surface_screen_inputs() {
        return;
    }
    let tile = vec2u(max(floor((frag - realism.viewport.xy) / DECAL_TILE), vec2f(0.0)));
    if tile.x >= surface.flags.z || tile.y >= surface.flags.w {
        return;
    }
    let base = (tile.y * surface.flags.z + tile.x) * DECAL_TILE_STRIDE;
    let count = min(decal_tiles[base], DECAL_TILE_STRIDE - 1u);
    if count == 0u {
        return;
    }
    let dist = length(world - lighting.eye.xyz);
    let orig_albedo = (*s).albedo;
    var acc_a = 0.0;
    for (var i = 0u; i < count; i++) {
        if acc_a >= 0.92 {
            break;
        }
        let d = decals[decal_tiles[base + 1u + i]];
        if (d.bits.x & receiver) == 0u {
            continue;
        }
        let road_only = (d.bits.z & 1u) != 0u;
        if (receiver & SURFACE_TERRAIN) != 0u && road_only && road_weight <= 0.08 {
            continue;
        }
        let local = decal_local(d, world);
        if any(abs(local) > vec3f(0.5)) {
            continue;
        }
        let facing = dot(n_geom, d.axis_layer.xyz);
        if facing <= d.fade.y {
            continue;
        }
        let ef = bitcast<f32>(d.bits.y);
        var box_fade = 1.0;
        if ef > 0.002 {
            // World-space multi-frequency noise erodes the box boundary before |local.xy| == 0.5
            // so no projected decal ever reads as a straight-edged rectangle or uniform band.
            let en = sf_noise3(world * 1.85 + vec3f(7.3, 2.1, -4.9)) * 0.65
                   + sf_noise3(world * 4.3 + vec3f(-11.4, 5.7, 8.2)) * 0.35;
            let margin_x = ef * (0.50 + 1.20 * en);
            let fx = 1.0 - smoothstep(0.5 - margin_x, 0.5, abs(local.x));
            let is_ground = abs(d.axis_layer.y) > 0.5;
            var fy = 1.0;
            if is_ground {
                let margin_y = ef * (0.55 + 1.25 * en);
                fy = 1.0 - smoothstep(0.5 - margin_y, 0.5, abs(local.y));
            } else {
                // Wall decals: break up the upper edge unevenly in world space so rising damp
                // creeps irregularly instead of forming a flat horizontal band.
                let en_v = sf_noise3(world * 1.15 + vec3f(-3.7, 0.4, 9.1)) * 0.6
                         + sf_noise3(world * 3.1 + vec3f(14.2, -1.9, -6.3)) * 0.4;
                let top_cut = 0.5 - ef * (0.45 + 1.65 * en_v);
                fy = 1.0 - smoothstep(top_cut - 0.14, top_cut + 0.04, local.y);
            }
            box_fade = fx * fy;
        }
        var fade = smoothstep(d.fade.y, d.fade.x, facing)
            * (1.0 - smoothstep(d.fade.z, d.fade.w, dist))
            * (1.0 - smoothstep(0.38, 0.5, abs(local.z)))
            * box_fade;
        if (receiver & SURFACE_TERRAIN) != 0u && road_only {
            fade *= smoothstep(0.08, 0.45, road_weight);
        }
        if fade <= 0.015 {
            continue;
        }
        let uv = vec2f(local.x + 0.5, 0.5 - local.y);
        let gx = vec2f(dot(d.row0.xyz, dpx), -dot(d.row1.xyz, dpx));
        let gy = vec2f(dot(d.row0.xyz, dpy), -dot(d.row1.xyz, dpy));
        let layer = i32(d.axis_layer.w);
        let tex = textureSampleGrad(decal_albedo, decal_sampler, uv, layer, gx, gy);
        let a = tex.a * d.tint.a * fade;
        if a <= 0.015 {
            continue;
        }
        let col = tex.rgb * d.tint.rgb;
        if d.look.x > 0.5 {
            // Clamp multiply darkening so stone plinths and dusk masonry keep legible contrast.
            let mul_col = clamp(col, vec3f(0.36), vec3f(1.0));
            (*s).albedo = max((*s).albedo * mix(vec3f(1.0), mul_col, a), orig_albedo * 0.36);
        } else {
            (*s).albedo = mix((*s).albedo, col, a);
        }
        if d.look.y > 0.001 || d.look.z > 0.001 {
            let aux = textureSampleGrad(decal_aux, decal_sampler, uv, layer, gx, gy);
            (*s).rough = mix((*s).rough, aux.b, a * aux.a * d.look.y);
            if d.look.z > 0.001 {
                let t = normalize(d.row0.xyz);
                let b = normalize(d.row1.xyz);
                let tn = aux.rg * 2.0 - vec2f(1.0);
                (*s).n = normalize((*s).n + (t * tn.x + b * tn.y) * (a * d.look.z));
            }
        }
        (*s).wet = max((*s).wet, a * d.look.w);
        acc_a += a * (1.0 - acc_a);
    }
}

// Weathering + decals. `base_y` is the receiving object's base height (models; ignored for
// terrain), `ao` its ambient occlusion (material x screen-space), `road_weight` the terrain road
// layer weight (`1.0` for models).
fn surface_shade(
    s: ptr<function, SurfaceState>,
    world: vec3f,
    n_geom: vec3f,
    frag: vec2f,
    dpx: vec3f,
    dpy: vec3f,
    receiver: u32,
    base_y: f32,
    ao: f32,
    road_weight: f32,
) {
    if !surface_active() {
        return;
    }
    let weather = surface.flags.y != 0u;
    let fw = max(length(dpx), length(dpy));
    if weather && (receiver & SURFACE_MODELS) != 0u {
        // ADR-030 integration terms (models only): large-scale albedo variation, then vertical
        // rain streaks on steep faces, deeper where the surface is occluded (under ledges).
        let gr = surface.growth;
        if gr.w > 0.0 {
            let v = sf_fbm(world * surface.growth2.x + vec3f(-7.0, 3.0, 19.0), fw * surface.growth2.x);
            (*s).albedo *= 1.0 + gr.w * (v - 0.5) * 1.2;
        }
        if gr.y > 0.0 && abs(n_geom.y) < 0.6 {
            let k = gr.z;
            let streak = sf_fbm(vec3f(world.x * k, world.y * k * 0.07, world.z * k) + vec3f(5.0, 0.0, -3.0), fw * k);
            let under = 0.55 + 0.45 * saturate(1.0 - ao);
            let amt = gr.y * smoothstep(0.52, 0.78, streak) * under * (1.0 - abs(n_geom.y) / 0.6);
            (*s).albedo *= mix(1.0, 0.66, amt);
            (*s).rough = mix((*s).rough, min((*s).rough + 0.08, 1.0), amt);
        }
    }
    if weather {
        let g = surface.grime;
        if g.x > 0.0 && (surface.receivers.x & receiver) != 0u {
            let gn = surface.grime_noise;
            let noise = sf_fbm(world * gn.x, fw * gn.x);
            var low = 0.0;
            if (receiver & SURFACE_MODELS) != 0u && g.y > 0.0 {
                let reach = g.y * mix(1.0, 0.35 + 1.3 * noise, gn.y);
                let h = saturate(1.0 - (world.y - base_y) / max(reach, 1e-3));
                low = h * h;
            }
            let cav = select(0.0, screen_cavity, surface_screen_inputs()) * g.z;
            let occ = saturate(1.0 - ao) * g.w;
            let amount = g.x * saturate(max(low, max(cav, occ))) * mix(1.0, 0.6 + 0.8 * noise, gn.y);
            let grey = vec3f(sf_luma((*s).albedo));
            let desat = mix((*s).albedo, grey, surface.grime_color.w * amount);
            (*s).albedo = desat * mix(vec3f(1.0), surface.grime_color.rgb, amount);
        }
        let m = surface.moss;
        if m.x > 0.0 && (surface.receivers.y & receiver) != 0u {
            // Up-facing surfaces, plus north-facing (-Z) steep faces when growth.x asks for it.
            let north = surface.growth.x * smoothstep(0.35, 0.85, -n_geom.z) * (1.0 - smoothstep(0.6, 0.95, abs(n_geom.y)));
            let m2 = surface.growth2;
            let moss_enhanced = m2.y > 0.0 || m2.z > 0.0 || abs(m2.w - 0.18) > 1e-4;
            if !moss_enhanced {
                let up = max(smoothstep(m.y, mix(m.y, 1.0, 0.45), n_geom.y), north * 0.85);
                if up > 0.0 {
                    let noise = sf_fbm(world * m.z + vec3f(41.0, 7.0, -13.0), fw * m.z);
                    let edge = 1.0 - m.w;
                    let cover = smoothstep(edge, edge + 0.18, noise + select(0.0, screen_cavity, surface_screen_inputs()) * 0.25);
                    let amt = m.x * up * cover;
                    (*s).albedo = mix((*s).albedo, surface.moss_color.rgb * (0.7 + 0.6 * noise), amt);
                    (*s).rough = mix((*s).rough, surface.moss_color.w, amt);
                    (*s).n = normalize(mix((*s).n, n_geom, amt * 0.5));
                }
            } else {
                var ny_moss = n_geom.y;
                if m2.z > 0.0 {
                    let slope_n = sf_fbm(world * (m.z * 0.65) + vec3f(-17.0, 11.0, 29.0), fw * (m.z * 0.65));
                    let delta = clamp((slope_n - 0.5) * 3.0, -1.0, 1.0) * m2.z;
                    ny_moss = cos(clamp(acos(clamp(n_geom.y, -1.0, 1.0)) + delta, 0.0, 1.5707963));
                }
                let up_hi = select(mix(m.y, 1.0, 0.45), max(m2.y, m.y + 1e-4), m2.y > 0.0);
                let up = max(smoothstep(m.y, up_hi, ny_moss), north * 0.85);
                if up > 0.0 {
                    let noise = sf_fbm(world * m.z + vec3f(41.0, 7.0, -13.0), fw * m.z);
                    // Height-lerp crevice bias: moss grows first in occluded crevices and rougher stone pockets.
                    let crevice = saturate(1.0 - ao) * 0.32
                        + select(0.0, screen_cavity, surface_screen_inputs()) * 0.25
                        + saturate((*s).rough - 0.5) * 0.14;
                    let mid = (1.0 - m.w) + 0.09;
                    let half_w = max(m2.w, 0.01) * 0.5;
                    let cover = smoothstep(mid - half_w, mid + half_w, noise + crevice);
                    let amt = m.x * up * cover;
                    (*s).albedo = mix((*s).albedo, surface.moss_color.rgb * (0.7 + 0.6 * noise), amt);
                    (*s).rough = mix((*s).rough, surface.moss_color.w, amt);
                    (*s).n = normalize(mix((*s).n, n_geom, amt * 0.5));
                }
            }
        }
    }
    if surface.flags.x != 0u {
        apply_decals(s, world, n_geom, frag, dpx, dpy, receiver, road_weight);
    }
    var wet = (*s).wet;
    var puddle = 0.0;
    if weather {
        let w = surface.wet;
        if (surface.receivers.z & receiver) != 0u {
            wet = max(wet, w.x);
        }
        if w.y > 0.0 && (surface.receivers.w & receiver) != 0u && n_geom.y > w.w {
            // Restrict terrain puddles to road/bare ground so flat grass does not turn into mirrors.
            let puddle_mask = select(1.0, smoothstep(0.15, 0.55, road_weight), (receiver & SURFACE_TERRAIN) != 0u);
            if puddle_mask > 0.001 {
                let noise = sf_fbm(vec3f(world.x, 0.0, world.z) * w.z + vec3f(-5.0, 3.0, 11.0), fw * w.z);
                let edge = 1.0 - w.y;
                puddle = smoothstep(edge, edge + 0.06, noise) * smoothstep(w.w, mix(w.w, 1.0, 0.5), n_geom.y) * puddle_mask;
                wet = max(wet, smoothstep(edge - 0.12, edge, noise) * w.x * puddle_mask);
            }
        }
    }
    if wet > 0.0 || puddle > 0.0 {
        // Wet porous surfaces darken and turn glossy; standing water is a flat mirror.
        (*s).albedo *= mix(1.0, 0.64, saturate(wet));
        (*s).rough = mix((*s).rough, (*s).rough * 0.45, saturate(wet));
        (*s).albedo *= mix(1.0, 0.45, puddle);
        (*s).rough = mix((*s).rough, 0.05, puddle);
        (*s).n = normalize(mix((*s).n, n_geom, puddle));
    }
}

// The same metre-space projection and macro value for terrain and attached meshes.
fn world_triplanar_weights(n: vec3f) -> vec3f {
    let w = pow(abs(n), vec3f(4.0));
    let bw = w / max(w.x + w.y + w.z, 1e-5);
    let kept = select(bw, vec3f(0.0), bw < vec3f(0.02));
    return kept / max(kept.x + kept.y + kept.z, 1e-5);
}

// Whiteout blend for normals sampled on the same ZY, XZ, XY planes as the base colour.
fn world_triplanar_normal(n_geom: vec3f, bw: vec3f, nx: vec3f, ny: vec3f, nz: vec3f) -> vec3f {
    let sgn = select(vec3f(-1.0), vec3f(1.0), n_geom >= vec3f(0.0));
    var tx = vec3f(nx.x * sgn.x, nx.y, nx.z);
    var ty = vec3f(ny.x * sgn.y, ny.y, ny.z);
    var tz = vec3f(nz.x * -sgn.z, nz.y, nz.z);
    tx = vec3f(tx.xy + n_geom.zy, abs(tx.z) * n_geom.x);
    ty = vec3f(ty.xy + n_geom.xz, abs(ty.z) * n_geom.y);
    tz = vec3f(tz.xy + n_geom.xy, abs(tz.z) * n_geom.z);
    return normalize(tx.zyx * bw.x + ty.xzy * bw.y + tz.xyz * bw.z);
}

fn world_surface_value(p: vec3f, dx: vec3f, dy: vec3f) -> f32 {
    // Two non-horizontal, non-commensurate directions; suppress each beyond its footprint.
    let a = vec3f(0.19, 0.08, -0.13);
    let b = vec3f(-0.093, 0.066, -0.105);
    let aa = 1.0 - smoothstep(0.35, 1.8, max(abs(dot(dx, a)), abs(dot(dy, a))));
    let ab = 1.0 - smoothstep(0.35, 1.8, max(abs(dot(dx, b)), abs(dot(dy, b))));
    return 1.0 + 0.11 * aa * sin(dot(p, a) + 1.8 * sin(dot(p, b * 0.56))) + 0.06 * ab * sin(dot(p, b));
}
