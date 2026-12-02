@group(0) @binding(0) var<uniform> camera:CameraGpu;
@group(0) @binding(1) var<storage,read> joints_palette:array<JointGpu>;
// w bits 0..3 = stable sample count (0 = legacy); upper bits = coverage probe mode.
@group(0) @binding(2) var<uniform> frame:vec4f;
@group(0) @binding(3) var<uniform> model_wind: AmbientWind;
@group(0) @binding(4) var model_wind_gust_tex: texture_2d<f32>;
@group(0) @binding(5) var model_wind_sampler: sampler;
@group(1) @binding(0) var base_texture:texture_2d<f32>;
@group(1) @binding(1) var base_sampler:sampler;
@group(1) @binding(3) var normals:texture_2d<f32>;
@group(1) @binding(4) var metal_rough:texture_2d<f32>;
@group(1) @binding(5) var ambient_occlusion:texture_2d<f32>;
@group(1) @binding(6) var emissive:texture_2d<f32>;
@group(1) @binding(2) var<uniform> mat:MaterialGpu;
// Surface extensions (ADR-025): R = transmission mask, G = gloss mask; tangent detail normal.
@group(1) @binding(7) var surface_mask:texture_2d<f32>;
@group(1) @binding(8) var detail_normals:texture_2d<f32>;
// MaterialGpu.flags.w; checked against abi.rs by material_flags_w_match_wgsl.
const MATERIAL_FLAGS_UNLIT_MASK: u32 = 0x1u;
const MATERIAL_FLAGS_UV1_SLOTS_MASK: u32 = 0x3eu;
const MATERIAL_FLAGS_UV1_SLOTS_SHIFT: u32 = 1u;
const MATERIAL_FLAGS_FOLIAGE_MASK: u32 = 0x100u;
const MATERIAL_FLAGS_SURFACE_MASK: u32 = 0x400u;
const MATERIAL_FLAGS_SURFACE_MASK_PRESENT_MASK: u32 = 0x800u;
const MATERIAL_FLAGS_DETAIL_NORMAL_PRESENT_MASK: u32 = 0x1000u;
const MATERIAL_FLAGS_WIND_MODE_MASK: u32 = 0xe000u;
const MATERIAL_FLAGS_WIND_MODE_SHIFT: u32 = 13u;
const MATERIAL_FLAGS_WORLD_BASE_PROJECTION_MASK: u32 = 0x1000000u;
const MATERIAL_FLAGS_DETAIL_ALBEDO_MASK: u32 = 0x8000000u;
const MATERIAL_FLAGS_DETAIL_TRIPLANAR_MASK: u32 = 0x10000000u;

fn has_surface()->bool {return (mat.flags.w & MATERIAL_FLAGS_SURFACE_MASK)!=0u;}
// Gloss break-up: UV value noise times a cavity term (occluded creases stay drier).
fn gloss_variation(uv:vec2f,ao:f32)->f32 {
 let v=mat.surface_c.z;
 if v<=0. {return 1.;}
 let p=uv*mat.surface_c.w;let i=floor(p);let f=fract(p);let u=f*f*(3.-2.*f);
 let h=fract(sin(vec4f(dot(i,vec2f(127.1,311.7)),dot(i+vec2f(1.,0.),vec2f(127.1,311.7)),dot(i+vec2f(0.,1.),vec2f(127.1,311.7)),dot(i+vec2f(1.,1.),vec2f(127.1,311.7))))*43758.547);
 let nz=mix(mix(h.x,h.y,u.x),mix(h.z,h.w,u.x),u.y);
 return mix(1.,smoothstep(0.25,0.85,nz)*mix(0.35,1.,ao),v);
}
fn world_base_on() -> bool { return (mat.flags.w & MATERIAL_FLAGS_WORLD_BASE_PROJECTION_MASK) != 0u; }

// Bend beds by a few metres along the face. The slope of that shift stays
// under about 0.7, so a course waves without folding into a swirl. Keep this
// copy identical to outdoor.wgsl. Not a placed coordinate.
fn bedrock_warp(p: vec3f) -> vec3f {
    let a = sin(p.x * 0.16 + p.z * 0.11);
    let b = sin(p.x * 0.37 - p.z * 0.12 + 1.7);
    let c = sin(p.y * 0.08 + p.x * 0.05);
    return p + vec3f(b * 0.30, a * 2.6 + b * 0.9 + c * 0.45, a * 0.20);
}

struct WorldProjection {
    p: vec3f,
    dx: vec3f,
    dy: vec3f,
    w: vec3f,
}
fn world_projection(p: vec3f, dx: vec3f, dy: vec3f, n: vec3f) -> WorldProjection {
    let q = bedrock_warp(p);
    let scale = mat.surface_a.z;
    let grad = scale * exp2(mip_bias());
    return WorldProjection(q * scale, dx * grad, dy * grad, world_triplanar_weights(n));
}
// Cold limestone for opt-in bedrock. Keep limestone_grade identical to
// outdoor.wgsl and to lighting_lint::limestone_grade (the gate measures that
// copy). The cliff scan's linear median is about 0.10. The grade lifts it
// into mid grey and does not paint red courses orange. Bed darkening, the
// warp and the break along a course live in bedrock_shade and are not part
// of the lint.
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

// AO-map darkening. The map is nearly flat, so this stays near 1 unless a
// texel is actually occluded. Screen concavity is handled in bedrock_shade.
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

fn world_base_sample(tex: texture_2d<f32>, v: WorldProjection) -> vec4f {
    var c = vec4f(0.0);
    if v.w.x > 0.0 { c += v.w.x * textureSampleGrad(tex, base_sampler, v.p.zy, v.dx.zy, v.dy.zy); }
    if v.w.y > 0.0 { c += v.w.y * textureSampleGrad(tex, base_sampler, v.p.xz, v.dx.xz, v.dy.xz); }
    if v.w.z > 0.0 { c += v.w.z * textureSampleGrad(tex, base_sampler, v.p.xy, v.dx.xy, v.dy.xy); }
    return c;
}
fn world_model_normal(tex: texture_2d<f32>, v: WorldProjection, n: vec3f, strength: f32) -> vec3f {
    var x = vec3f(0.0, 0.0, 1.0);
    var y = x;
    var z = x;
    if v.w.x > 0.0 { x = textureSampleGrad(tex, base_sampler, v.p.zy, v.dx.zy, v.dy.zy).xyz * 2.0 - 1.0; }
    if v.w.y > 0.0 { y = textureSampleGrad(tex, base_sampler, v.p.xz, v.dx.xz, v.dy.xz).xyz * 2.0 - 1.0; }
    if v.w.z > 0.0 { z = textureSampleGrad(tex, base_sampler, v.p.xy, v.dx.xy, v.dy.xy).xyz * 2.0 - 1.0; }
    return world_triplanar_normal(n, v.w, vec3f(x.xy * strength, x.z),
        vec3f(y.xy * strength, y.z), vec3f(z.xy * strength, z.z));
}
fn uv1_slot(slot:u32)->bool {
 return (mat.flags.w & MATERIAL_FLAGS_UV1_SLOTS_MASK & (1u << (MATERIAL_FLAGS_UV1_SLOTS_SHIFT + slot))) != 0u;
}
fn is_foliage()->bool {return (mat.flags.w & MATERIAL_FLAGS_FOLIAGE_MASK)!=0u;}
// Set per pipeline: true only when the target is multisampled and alpha-to-coverage is enabled.
override ALPHA_TO_COVERAGE: bool = false;
// Texture LOD bias for the temporal render scale (0 at native resolution).
fn mip_bias()->f32 {return realism.contact.z;}
// Static screen-door dither threshold in [0, 1) (no @group(2) binding; identical in prepass
// and main pass).
fn dither_hash(px:vec2f)->f32 {
 return fract(52.9829189*fract(dot(px,vec2f(0.06711056,0.00583715))));
}
// Hashed alpha (1x MSAA + temporal): per-frame interleaved-gradient threshold in [0, 1).
fn alpha_hash(px:vec2f)->f32 {
 let seed=realism.contact.w;
 let p=px+vec2f(5.588238,5.588238)*fract(seed*0.618034)*64.;
 return dither_hash(p);
}
// Wind bend for foliage cards: grows with height above the object origin, plus leaf flutter.
fn foliage_wind(local:vec3f, world:vec3f)->vec3f {
 let t=frame.x;
 let h=max(local.y,0.);
 let gust=sin(t*1.3+world.x*0.07+world.z*0.05)*0.6+sin(t*2.9+world.x*0.19-world.z*0.13)*0.25;
 let flutter=sin(t*7.0+dot(world,vec3f(3.1,1.7,2.3)))*0.025;
 let bend=h*h*0.0011*(0.7+gust);
 return vec3f(0.85,0.,0.52)*bend+vec3f(flutter,flutter*0.6,-flutter*0.8);
}
// Hierarchical wind displacement shared by main pass, shadow pass, and prepass. Strictly zero when global wind is calm/absent (`gust_turb.z == 0`).
fn wind_displacement(
 skinned:vec3f,
 local_scaled:vec3f,
 world_rest:vec3f,
 obj_origin:vec3f,
 tree_h:f32,
 uv1:vec2f,
 t:f32,
 offset:vec4f,
)->vec3f {
 if model_wind.gust_turb.z < 0.5 {
  return vec3f(0.0);
 }
 let mode = (mat.flags.w & MATERIAL_FLAGS_WIND_MODE_MASK) >> MATERIAL_FLAGS_WIND_MODE_SHIFT;
 let foliage = is_foliage();
 if !foliage && mode == 0u {
  return vec3f(0.0);
 }
 let wdir = model_wind.dir_speed_alt.xy;
 let perp = vec2f(-wdir.y, wdir.x);

 // Crossed grass cards use the same field at the root, not each randomly oriented blade.
 if mode == 3u {
  let root_wind = ambient_wind_at(model_wind, model_wind_gust_tex, model_wind_sampler, obj_origin, offset);
  let h = clamp(skinned.y, 0.0, 1.0);
  let h_weight = h * h * tree_h;
  let bend = wdir * min(root_wind.steady_speed * (1.0 + root_wind.gust) * 0.08, 0.65)
      * h_weight * (0.9 + sin(t * 4.0 + dot(obj_origin.xz, vec2f(1.7, 2.3))) * 0.1);
  return vec3f(bend.x, -length(bend) * 0.12, bend.y);
 }

 let wind_sample = ambient_wind_at(model_wind, model_wind_gust_tex, model_wind_sampler, world_rest, offset);
 let ws = wind_sample.steady_speed;
 let gust = wind_sample.gust;
 let turb = wind_sample.turbulence.xz;
 let ws_gust = ws * (1.0 + gust);

 // Pole flag: UV1.x is distance from the hoist, exactly zero along the seam.
 if mode == 4u {
  let u = saturate(uv1.x);
  if u <= 1e-4 { return vec3f(0.0); }
  let speed = max(ws_gust, 0.0);
  let rest = world_rest.xz - obj_origin.xz;
  let span = length(rest);
  let align = (wdir * span - rest) * smoothstep(0.4, 4.0, speed);
  let f = 3.4 + 0.65 * speed;
  let seed = dot(obj_origin.xz, vec2f(0.53, 0.89)) + model_wind.gust_turb.w * 6.28318;
  let phase = t * f - 7.2 * u + 1.1 * uv1.y + seed;
  let wave = 0.72 * sin(phase) + 0.28 * sin(1.73 * phase - 2.2 * uv1.y);
  let amp = min(span * 0.3, speed * 0.14) * u * (0.55 + 0.45 * wind_sample.gust_tile);
  let lateral = wave * amp + clamp(dot(turb, perp) * 0.035, -0.1, 0.1) * u;
  let xz = align + perp * lateral;
  return vec3f(xz.x, wave * amp * 0.28, xz.y);
 }

 // Procedural cloth, pinned at its authored top edge.
 if mode == 2u {
  let pin_w = clamp(uv1.x, 0.0, 1.0);
  if pin_w <= 1e-4 {
   return vec3f(0.0);
  }
  let across = uv1.y;
  let stiff = 0.65;
  let flex = pin_w * pin_w / stiff;
  let seed_off = dot(obj_origin.xz, vec2f(0.71, 1.13)) + model_wind.gust_turb.w * 6.28318;
  // Hang mode (pinned at top edge): downwind billow + travelling vertical ripples + arc lift.
  let push_mag = min(ws_gust * 0.045, 0.55) * flex;
  let freq = (3.4 + ws * 0.42) * sqrt(max(stiff, 0.25));
  let w1 = sin(t * freq - pin_w * 5.8 + across * 2.5 + seed_off) * 0.65;
  let w2 = sin(t * freq * 1.73 - pin_w * 9.6 - across * 4.2 + seed_off * 1.7) * 0.35;
  let ripple = (w1 + w2) * min(ws_gust * 0.019, 0.22) * (0.25 + 0.75 * wind_sample.gust_tile) * flex;
  let dx = wdir.x * (push_mag + ripple * 0.75) + perp.x * (ripple * 0.65 + turb.x * 0.03 * flex);
  let dz = wdir.y * (push_mag + ripple * 0.75) + perp.y * (ripple * 0.65 + turb.y * 0.03 * flex);
  let dy = push_mag * 0.22 + w1 * min(ws * 0.008, 0.06) * flex;
  return vec3f(dx, dy, dz);
 }

 // Hierarchical tree & vegetation sway (P-8 packed uv1.y or scanned/grass-card height fallback).
 var trunk_w = 0.0;
 var branch_w = 0.0;
 var leaf_w = 0.0;
 if uv1.y >= 64.0 {
  let packed = u32(max(uv1.y, 0.0));
  trunk_w = f32((packed >> 18u) & 63u) / 63.0;
  branch_w = f32((packed >> 12u) & 63u) / 63.0;
  leaf_w = f32((packed >> 6u) & 63u) / 63.0;
 } else if mode == 1u {
  // Pinned trunk base on P-8 bark (uv1.y == 0).
  return vec3f(0.0);
 } else {
  // Fallback for grass cards, legacy trees, and vegetation without packed uv1.y.
  let nh = clamp(skinned.y, 0.0, 1.0);
  let rad = saturate(length((skinned.xz - vec2f(0.5)) * 2.0));
  trunk_w = nh * nh;
  branch_w = saturate(rad * nh);
  leaf_w = select(0.0, saturate(nh * (0.7 + rad * 0.3)), foliage);
 }

 let tree_phase = dot(obj_origin.xz, vec2f(0.37, 0.53)) + model_wind.gust_turb.w * 6.28318;
 let branch_phase = dot(floor(local_scaled * 1.15), vec3f(1.7, 2.3, 1.3)) + tree_phase;

 // Small ground cover (grass cards / ferns) bends more flexibly relative to height than timber trunks.
 let height_scale = mix(0.28, min(tree_h * 0.14, 1.8), smoothstep(0.9, 3.0, tree_h));

 // 1. Trunk bend: coherent downwind lean + slow sway + travelling gust front push.
 let trunk_osc = 0.55 + 0.35 * sin(t * (1.05 + ws * 0.06) + tree_phase) + 0.65 * gust;
 let trunk_bend = min(ws * 0.024, 0.30) * trunk_osc * trunk_w * height_scale;
 let d_trunk = vec3f(wdir.x * trunk_bend, -abs(trunk_bend) * 0.14, wdir.y * trunk_bend);

 // 2. Branch oscillation: medium-frequency per-branch phase downwind + crosswind sway.
 let b_freq = 2.1 + ws * 0.15;
 let b_sway = sin(t * b_freq + branch_phase) * 0.7 + sin(t * b_freq * 1.61 + branch_phase * 1.3) * 0.3;
 let b_amp = min(ws_gust * 0.020, 0.24) * branch_w * min(tree_h * 0.11, 1.15);
 let d_branch = vec3f(
  (wdir.x * b_sway + perp.x * b_sway * 0.48 + turb.x * 0.12) * b_amp,
  b_sway * 0.20 * b_amp,
  (wdir.y * b_sway + perp.y * b_sway * 0.48 + turb.y * 0.12) * b_amp,
 );

 // 3. Leaf flutter: high-frequency edge shiver boosted by turbulence and gusts.
 let l_freq = 6.2 + ws_gust * 0.55;
 let l_phase = dot(world_rest, vec3f(3.7, 2.9, 4.1)) + tree_phase * 0.5;
 let l_f1 = sin(t * l_freq + l_phase);
 let l_f2 = cos(t * l_freq * 1.47 - l_phase * 0.8);
 let l_amp = min(ws_gust * 0.009, 0.075) * (0.4 + 0.6 * model_wind.gust_turb.y + 0.55 * gust) * leaf_w;
 let d_leaf = vec3f(
  (l_f1 * wdir.x + l_f2 * perp.x) * l_amp,
  l_f1 * 0.55 * l_amp,
  (l_f1 * wdir.y + l_f2 * perp.y) * l_amp,
 );

 return d_trunk + d_branch + d_leaf;
}

// base_y: world height of the object's origin (surface weathering measures grime height from it).
struct Output{@builtin(position) p:vec4f,@location(0) uv:vec2f,@location(1) normal:vec3f,@location(2) tint:vec4f,@location(3) world:vec3f,@location(4) tangent:vec4f,@location(5) uv1:vec2f,@location(6) base_y:f32};
@vertex fn vertex(obj:ObjectVertex, @location(7) pos:vec3f,@location(8) normal:vec3f,@location(9) uv:vec2f,@location(10) joints:vec4u,@location(11) weights:vec4f,@location(12) tangent:vec4f,@location(13) uv1:vec2f)->Output {
 let m=object_world(obj);
 let joint=joints+vec4u(obj.indices_flags.y);
 let skin=joints_palette[joint.x].mesh_local*weights.x+joints_palette[joint.y].mesh_local*weights.y+
          joints_palette[joint.z].mesh_local*weights.z+joints_palette[joint.w].mesh_local*weights.w;
 let skinned=(skin*vec4f(pos,1)).xyz;
 let nx=skin[0].xyz;let ny=skin[1].xyz;let nz=skin[2].xyz;
 let skin_n=mat3x3f(cross(ny,nz),cross(nz,nx),cross(nx,ny))*normal;
 let n=object_normal(obj)*skin_n;
 var world=m*vec4f(skinned,1);
 let scale=vec3f(length(m[0].xyz),length(m[1].xyz),length(m[2].xyz));
 if model_wind.gust_turb.z > 0.5 {
  world=vec4f(world.xyz+wind_displacement(skinned,skinned*scale,world.xyz,m[3].xyz,scale.y,
                                        uv1,frame.x,model_wind.offsets),1.);
 } else if is_foliage() {
  world=vec4f(world.xyz+foliage_wind(skinned*scale,world.xyz),1.);
 }
 let t=(m*vec4f((skin*vec4f(tangent.xyz,0.)).xyz,0.)).xyz;
 // Growth-tree cards pack a per-cluster colour jitter code in the low 6 bits of uv1.y (0 = none;
 // the packed value is >= 64 because the leaf wind bits are set; `agf_assets::tree_growth`).
 var tint=obj.tint;
 let hue=u32(max(uv1.y,0.))&63u;
 if is_foliage() && uv1.y>=64. && hue!=0u {let j=f32(hue)/32.-1.;tint=vec4f(tint.rgb*(1.+0.14*j)*vec3f(1.+0.05*j,1.,1.-0.08*j),tint.a);}
 return Output(camera.view_proj*world,uv,n,tint,world.xyz,vec4f(t,tangent.w),uv1,m[3].y);
}
fn grid_lod_mask(tint_alpha:f32,coverage:f32,samples:u32)->u32 {
 // The paired impostor owns the upper slots; the mesh owns their complement.
 let scaled=(1.-clamp(tint_alpha,0.,1.))*f32(samples);
 let whole=u32(scaled);
 let slots=samples-whole-select(0u,1u,fract(scaled)>=0.5);
 let covered=u32(floor(coverage*f32(slots)+0.5));
 return (1u<<covered)-1u;
}

struct FoliageOut {
 @location(0) color:vec4f,
 @builtin(sample_mask) mask:u32,
};

@fragment fn fragment(in:Output,@builtin(front_facing) front:bool)->@location(0) vec4f {
 return shade_model(in,front,false).color;
}
@fragment fn fragment_stable(in:Output,@builtin(front_facing) front:bool)->FoliageOut {
 return shade_model(in,front,true);
}

fn shade_model(in:Output,front:bool,stable:bool)->FoliageOut {
 let dpx=dpdx(in.world);let dpy=dpdy(in.world);
 let foliage=is_foliage();
 // Foliage tint alpha is an LOD cross-fade, not texture opacity.
 let tex=textureSampleBias(base_texture,base_sampler,select(in.uv,in.uv1,uv1_slot(0u)),mip_bias())*mat.base_color*select(in.tint,vec4f(in.tint.rgb,1.),foliage);
 let cutoff=mat.metallic_normal_ao_cutoff.w;
 // Alpha-tested foliage: sharpen alpha around the cutoff so MSAA coverage gives smooth edges.
 // Derivatives and the cutout test come first, before any other discard: on Metal (1x MSAA,
 // no alpha-to-coverage) a cutout `discard` placed after an earlier discard and `fwidth` was
 // dropped, so whole leaf/grass cards drew their transparent texels (navy blocks, white crowns).
 let coverage=saturate((tex.a-cutoff)/max(fwidth(tex.a),0.0001)+0.5);
 if foliage {
    if ALPHA_TO_COVERAGE {if coverage<=0.001 {discard;}}
    else if realism.contact.w>0. {if coverage<=alpha_hash(in.p.xy) {discard;}}
    else if tex.a<cutoff {discard;}
 } else if cutoff>=0 && tex.a<cutoff {discard;}
 if !front && mat.flags.y==0u{discard;}
 var mask=0xffffffffu;
 if foliage {
    if stable {
        let samples=select(1u,u32(frame.w)&15u,ALPHA_TO_COVERAGE);
        mask=grid_lod_mask(in.tint.a,select(1.,coverage,ALPHA_TO_COVERAGE),samples);
        if mask==0u {discard;}
    } else if in.tint.a<0.999 && alpha_hash(in.p.xy)<1.-in.tint.a {discard;}
 }
 // Occluder fade (tactical camera): opaque, non-blended shapes with tint alpha < 1 are
 // screen-door dithered; shadows keep the full shape. Placed after cutout per ADR-035.
 if !foliage && mat.flags.x==0u && in.tint.a<0.999 && dither_hash(in.p.xy)>=in.tint.a {discard;}
 gi_translucent=foliage;
 let alpha=select(select(1.,tex.a,mat.flags.x!=0u),select(1.,coverage,ALPHA_TO_COVERAGE),foliage);
 var rgb=tex.rgb;
 var bedrock_raw=vec3f(0.);
 var proj: WorldProjection;
 if world_base_on() {
    proj = world_projection(in.world, dpx, dpy, normalize(in.normal));
    bedrock_raw = world_base_sample(base_texture, proj).rgb * mat.base_color.rgb * in.tint.rgb;
    rgb = bedrock_raw;
 }
 if (mat.flags.w & MATERIAL_FLAGS_UNLIT_MASK)==0u {
    realism_begin(in.p.xy,in.world);
    var n=normalize(in.normal);
    let n_geom=select(n,n*select(-1.,1.,front),!foliage);
    if mat.flags.z!=0u && world_base_on() {
        n = world_model_normal(normals, proj, n, mat.metallic_normal_ao_cutoff.y);
    } else if mat.flags.z!=0u{
        let sampled=textureSampleBias(normals,base_sampler,select(in.uv,in.uv1,uv1_slot(1u)),mip_bias()).xyz*2.-vec3f(1.);
        let t=normalize(in.tangent.xyz-n*dot(n,in.tangent.xyz));let b=cross(n,t)*in.tangent.w;
        n=normalize(mat3x3f(t,b,n)*vec3f(sampled.xy*mat.metallic_normal_ao_cutoff.y,sampled.z));
    }
    let surf=has_surface();
    var mask=vec4f(1.);
    if surf {
        if (mat.flags.w & MATERIAL_FLAGS_SURFACE_MASK_PRESENT_MASK)!=0u {mask=textureSampleBias(surface_mask,base_sampler,in.uv,mip_bias());}
        if (mat.flags.w & MATERIAL_FLAGS_DETAIL_NORMAL_PRESENT_MASK)!=0u {
            var ds=vec4f(0.5,0.5,1.0,0.5);
            if world_base_on() {
                let detail = world_model_normal(detail_normals, proj, normalize(in.normal), mat.surface_a.w);
                n = normalize(n + (detail - normalize(in.normal)));
            } else if (mat.flags.w & MATERIAL_FLAGS_DETAIL_TRIPLANAR_MASK)!=0u {
                // World-space triplanar detail (surface_a.z = tiles per metre), weighted
                // by geometric normal; explicit gradients keep anisotropic filtering valid in branches.
                let sc=mat.surface_a.z;
                let k=exp2(mip_bias());
                let gx=dpx*(sc*k);let gy=dpy*(sc*k);
                var bw=pow(abs(n_geom),vec3f(4.0));
                bw=bw/max(bw.x+bw.y+bw.z,1e-5);
                bw=select(bw,vec3f(0.0),bw<vec3f(0.02));
                bw=bw/max(bw.x+bw.y+bw.z,1e-5);
                let flat_d=vec4f(0.5,0.5,1.0,0.5);
                var sx=flat_d;var sy=flat_d;var sz=flat_d;
                if bw.x>0.0 {sx=textureSampleGrad(detail_normals,base_sampler,vec2f(in.world.z,-in.world.y)*sc,vec2f(gx.z,-gx.y),vec2f(gy.z,-gy.y));}
                if bw.y>0.0 {sy=textureSampleGrad(detail_normals,base_sampler,in.world.xz*sc,gx.xz,gy.xz);}
                if bw.z>0.0 {sz=textureSampleGrad(detail_normals,base_sampler,vec2f(in.world.x,-in.world.y)*sc,vec2f(gx.x,-gx.y),vec2f(gy.x,-gy.y));}
                let dnx=sx.xyz*2.-vec3f(1.);let dny=sy.xyz*2.-vec3f(1.);let dnz=sz.xyz*2.-vec3f(1.);
                let pd=vec3f(0.0,dnx.y,dnx.x)*bw.x+vec3f(dny.x,0.0,-dny.y)*bw.y+vec3f(dnz.x,dnz.y,0.0)*bw.z;
                let flip=select(1.,select(-1.,1.,front),!foliage);
                let n_out=n*flip;
                let pd_tan=pd-n_out*dot(pd,n_out);
                n=normalize(n_out+pd_tan*mat.surface_a.w)*flip;
                ds=vec4f(0.5,0.5,1.0,sx.a*bw.x+sy.a*bw.y+sz.a*bw.z);
            } else {
                // Detail normal tiled over the base UVs, added in the (perturbed) tangent frame.
                ds=textureSampleBias(detail_normals,base_sampler,in.uv*mat.surface_a.z,mip_bias());
                let dn=ds.xyz*2.-vec3f(1.);
                let t=normalize(in.tangent.xyz-n*dot(n,in.tangent.xyz));let b=cross(n,t)*in.tangent.w;
                n=normalize(n+(t*dn.x+b*dn.y)*mat.surface_a.w);
            }
            // The detail alpha is an albedo modulation (0.5 neutral), e.g. rock detail.
            if (mat.flags.w & MATERIAL_FLAGS_DETAIL_ALBEDO_MASK)!=0u {rgb*=mix(1.,2.*ds.a,min(mat.surface_a.w,1.));}
        }
        spec_occlusion_on=mat.surface_b.w>0.5;
    }
    // Foliage cards carry canopy-shaped normals that must not flip with the facing side.
    if !foliage {n*=select(-1.,1.,front);}
    var mr=textureSampleBias(metal_rough,base_sampler,select(in.uv,in.uv1,uv1_slot(2u)),mip_bias());
    var ao_tex=textureSampleBias(ambient_occlusion,base_sampler,select(in.uv,in.uv1,uv1_slot(3u)),mip_bias()).r;
    if world_base_on() {
        mr = world_base_sample(metal_rough, proj);
        ao_tex = world_base_sample(ambient_occlusion, proj).r;
        // After AO, before decals. Grade once. Cavity is main-pass only.
        let cavity = select(0.0, screen_cavity, surface_screen_inputs());
        rgb = bedrock_shade(bedrock_raw, bedrock_warp(in.world), ao_tex, cavity)
            * world_surface_value(in.world, dpx, dpy);
    }
    let ao=mix(1.,ao_tex,mat.metallic_normal_ao_cutoff.z);
    let emission=textureSampleBias(emissive,base_sampler,select(in.uv,in.uv1,uv1_slot(4u)),mip_bias()).rgb*mat.emissive_roughness.xyz;
    let metal=mat.metallic_normal_ao_cutoff.x*mr.b;
    let rough=clamp(mat.emissive_roughness.w*mr.g,0.045,1.);
    // Surface weathering + projected decals (§8.3e) on opaque, non-foliage, non-metal materials.
    var sf=SurfaceState(rgb,rough,n,0.);
    if !foliage && mat.flags.x==0u && metal<=0.5 {
        surface_shade(&sf,in.world,n_geom,in.p.xy,dpx,dpy,SURFACE_MODELS,in.base_y,ao*screen_ao.x,1.0);
    }
    if season_active() {
        if foliage {
            let sl=season_shade_foliage(in.world,sf.n,sf.albedo,sf.rough);
            sf.albedo=sl.albedo;
            sf.rough=sl.rough;
        } else if mat.flags.x==0u {
            let wmode=(mat.flags.w & MATERIAL_FLAGS_WIND_MODE_MASK) >> MATERIAL_FLAGS_WIND_MODE_SHIFT;
            let protect=select(0.0,1.0,wmode==2u || wmode==4u || (surf && mat.surface_a.x>0.0));
            let ss=season_shade_model_surface(in.world,n_geom,sf.n,sf.albedo,sf.rough,metal,protect);
            sf.albedo=ss.albedo;
            sf.rough=ss.rough;
            sf.n=ss.n;
        }
    }
    let albedo=sf.albedo;
    // Foliage cards carry canopy self-occlusion in uv1.x (generated with the tree). Leaves pass
    // scattered sky light into the canopy, so the interior keeps a floor (docs/08 §8.3l).
    let leaf_ao=select(ao,ao*mix(0.3,1.,in.uv1.x),foliage);
    rgb=shade_pbr(in.world,sf.n,sf.albedo,metal,sf.rough,leaf_ao,emission);
    if foliage {rgb+=foliage_transmission(in.world,n,albedo)*mix(0.35,1.,in.uv1.x);}
    if surf {
        if mat.surface_a.x>0. {rgb+=thin_transmission(in.world,n,albedo,mat.surface_b.rgb,mat.surface_a.x*mask.r,mat.surface_a.y);}
        if mat.surface_c.x>0. {rgb=gloss_coat(rgb,in.world,n,mat.surface_c.x*mask.g*gloss_variation(in.uv,ao),mat.surface_c.y,leaf_ao);}
    }
 } else if world_base_on() {
    rgb = bedrock_shade(bedrock_raw, bedrock_warp(in.world), 1.0, 0.0)
        * world_surface_value(in.world, dpx, dpy);
 }
 rgb=apply_atmosphere(rgb,in.world);
 // Foliage writes unpremultiplied colour with coverage in alpha (opaque pipeline, no blending).
 if foliage {
    let probe=u32(frame.w)>>4u;
    let color=select(rgb*visibility_at(in.world),vec3f(select(0.,1.,probe==2u)),probe!=0u);
    return FoliageOut(vec4f(color,alpha),mask);
 }
 return FoliageOut(vec4f(rgb*(alpha*visibility_at(in.world)),alpha),mask);
}

@fragment fn shadow_fragment(in:Output,@builtin(front_facing) front:bool) {
 if !front && mat.flags.y==0u{discard;}
 if mat.metallic_normal_ao_cutoff.w>=0. && textureSample(base_texture,base_sampler,select(in.uv,in.uv1,uv1_slot(0u))).a*mat.base_color.a*in.tint.a<mat.metallic_normal_ao_cutoff.w{discard;}
}

// Thin prepass (realism core): same vertex path and alpha test as the opaque pipeline, writes the
// world-space octahedral normal; depth comes from the depth attachment.
@fragment fn prepass_fragment(in:Output,@builtin(front_facing) front:bool)->@location(0) vec2f {
 if !front && mat.flags.y==0u{discard;}
 let stable=(u32(frame.w)&15u)!=0u && is_foliage();
 let a=textureSample(base_texture,base_sampler,select(in.uv,in.uv1,uv1_slot(0u))).a*mat.base_color.a*select(in.tint.a,1.,stable);
 let cutoff=mat.metallic_normal_ao_cutoff.w;
 if (is_foliage() || cutoff>=0.) && a<cutoff {discard;}
 if stable && in.tint.a<=0.5 {discard;}
 if !is_foliage() && mat.flags.x==0u && in.tint.a<0.999 && dither_hash(in.p.xy)>=in.tint.a {discard;}
 var n=normalize(in.normal);
 if !is_foliage() {n*=select(-1.,1.,front);}
 return oct_encode(n);
}

// GI voxel bake (ADR-021): same vertex path and alpha test as the prepass; filtered base colour,
// the geometric normal and the emission (lit windows) go into the voxel accumulators. Foliage
// tint alpha is an LOD cross-fade, not opacity.
@fragment fn gi_voxel_fs(in:Output)->@location(0) vec4f {
 let uv=select(in.uv,in.uv1,uv1_slot(0u));
 let dx = dpdx(in.world);
 let dy = dpdy(in.world);
 var rgb=textureSample(base_texture,base_sampler,uv).rgb*mat.base_color.rgb*in.tint.rgb;
 if world_base_on() {
    let proj = world_projection(in.world, dx, dy, normalize(in.normal));
    let raw = world_base_sample(base_texture, proj).rgb * mat.base_color.rgb * in.tint.rgb;
    let ao = world_base_sample(ambient_occlusion, proj).r;
    // No screen cavity on the GI bake. The projected AO still darkens joints.
    rgb = bedrock_shade(raw, bedrock_warp(in.world), ao, 0.0) * world_surface_value(in.world, dx, dy);
 }
 let emission=textureSample(emissive,base_sampler,select(in.uv,in.uv1,uv1_slot(4u))).rgb*mat.emissive_roughness.xyz;
 let a=textureSampleLevel(base_texture,base_sampler,uv,0.).a*mat.base_color.a*select(in.tint.a,1.,is_foliage());
 let cutoff=mat.metallic_normal_ao_cutoff.w;
 if (is_foliage() || cutoff>=0.) && a<cutoff {discard;}
 gi_voxel_write(in.world,rgb,in.normal,is_foliage(),emission);
 return vec4f(0.);
}
