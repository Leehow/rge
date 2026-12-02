// Hemi-octahedral tree impostors (P-8). The mesh is one quad whose four vertices sit at the
// bounding-sphere centre (normalised mesh space); `uv` names the corner and `uv1.x` is the
// sphere radius over the bounds' Y extent. The vertex stage turns the quad toward the viewer
// (camera eye, or the sun direction in shadow passes), picks the three atlas frames around the
// view direction (barycentric on the hemi-octahedral grid) and reprojects the quad corner into
// each frame's plane, so blends do not swim. Frame layout, basis and depth convention match
// `agf_assets::impostor`.
@group(0) @binding(0) var<uniform> camera:CameraGpu;
// x = seconds, y/z = forest impostor-tier fade start/end (m from the eye; P-14), w packs the stable sample count and coverage probe mode.
@group(0) @binding(2) var<uniform> frame:vec4f;
@group(0) @binding(3) var<uniform> model_wind: AmbientWind;
@group(0) @binding(4) var model_wind_gust_tex: texture_2d<f32>;
@group(0) @binding(5) var model_wind_sampler: sampler;
@group(1) @binding(0) var base_texture:texture_2d<f32>;
@group(1) @binding(1) var base_sampler:sampler;
@group(1) @binding(3) var normals:texture_2d<f32>;
@group(1) @binding(2) var<uniform> mat:MaterialGpu;
override ALPHA_TO_COVERAGE: bool = false;
// Specialize all impostor vertex passes before compilation, not via a uniform branch.
override IMPOSTOR_AMBIENT_WIND: bool = false;

// MaterialGpu.flags.w; checked against abi.rs by material_flags_w_match_wgsl.
const MATERIAL_FLAGS_IMPOSTOR_FRAMES_MASK: u32 = 0xff0000u;
const MATERIAL_FLAGS_IMPOSTOR_FRAMES_SHIFT: u32 = 16u;

fn frames()->f32 {
 return f32((mat.flags.w & MATERIAL_FLAGS_IMPOSTOR_FRAMES_MASK) >> MATERIAL_FLAGS_IMPOSTOR_FRAMES_SHIFT);
}
fn hemi_oct_encode(d:vec3f)->vec2f {
 let s=abs(d.x)+max(d.y,0.)+abs(d.z);
 let p=d.xz/max(s,1e-6);
 return vec2f(p.x+p.y,p.x-p.y);
}
fn hemi_oct_decode(e:vec2f)->vec3f {
 let p=vec2f(e.x+e.y,e.x-e.y)*0.5;
 return normalize(vec3f(p.x,1.-abs(p.x)-abs(p.y),p.y));
}
fn basis_right(d:vec3f)->vec3f {
 let up_ref=select(vec3f(0.,0.,1.),vec3f(0.,1.,0.),abs(d.y)<0.999);
 return normalize(cross(up_ref,d));
}
// Frame-local uv of local offset `q` (unit = sphere radius) in the frame of grid cell `cell`.
fn frame_uv(cell:vec2f,q:vec3f)->vec2f {
 let d=hemi_oct_decode((cell+0.5)/frames()*2.-1.);
 let r=basis_right(d);
 let u=cross(d,r);
 return vec2f((dot(q,r)+1.)*0.5,(1.-dot(q,u))*0.5);
}

// Wind sway hook for forest impostors (P-14): the crown top moves with the same gust law as
// `foliage_wind` in model.wgsl. ag/w1-wind-sway replaces the body with the shared wind field.
fn impostor_sway(center:vec3f,top:f32)->vec3f {
 if IMPOSTOR_AMBIENT_WIND {
  let field = ambient_wind_at(model_wind, model_wind_gust_tex, model_wind_sampler, center, model_wind.offsets);
  let b = min(field.steady_speed * 0.024, 0.30) * (0.55 + 0.65 * field.gust) * min(top * 0.14, 1.8);
  return vec3f(model_wind.dir_speed_alt.x * b, -b * 0.14, model_wind.dir_speed_alt.y * b);
 }
 let t=frame.x;
 let gust=sin(t*1.3+center.x*0.07+center.z*0.05)*0.6+sin(t*2.9+center.x*0.19-center.z*0.13)*0.25;
 return vec3f(0.85,0.,0.52)*top*top*0.0011*(0.7+gust);
}

struct ImpOut {
 @builtin(position) p:vec4f,
 @location(0) fuv01:vec4f,
 @location(1) fuv2:vec2f,
 @location(2) @interpolate(flat) cells01:vec4f,
 @location(3) @interpolate(flat) cell2:vec2f,
 @location(4) @interpolate(flat) weights:vec3f,
 @location(5) @interpolate(flat) tint:vec4f,
 @location(6) world:vec3f,
 @location(7) @interpolate(flat) view:vec3f,
 @location(8) @interpolate(flat) radius:f32,
 @location(9) @interpolate(flat) rot0:vec3f,
 @location(10) @interpolate(flat) rot1:vec3f,
 @location(11) @interpolate(flat) rot2:vec3f,
};

@vertex fn vertex(obj:ObjectVertex,@location(7) pos:vec3f,@location(9) uv:vec2f,@location(13) uv1:vec2f)->ImpOut {
 let m=object_world(obj);
 let center=(m*vec4f(pos,1.)).xyz;
 let c0=normalize(m[0].xyz);let c1=normalize(m[1].xyz);let c2=normalize(m[2].xyz);
 let rw=uv1.x*length(m[1].xyz);
 // Toward the viewer: eye point (w = 1) or a direction (orthographic / shadow cascades, w = 0).
 let vw=normalize(camera.camera_world.xyz-camera.camera_world.w*center);
 var vl=vec3f(dot(vw,c0),dot(vw,c1),dot(vw,c2));
 vl=normalize(vec3f(vl.x,max(vl.y,0.002),vl.z));
 let k=frames();
 let g=(hemi_oct_encode(vl)*0.5+0.5)*k-0.5;
 let cell=floor(g);let f=g-cell;
 var ca=cell;var cb=cell+vec2f(1.,0.);var cc=cell+vec2f(0.,1.);
 var w=vec3f(1.-f.x-f.y,f.x,f.y);
 if f.x+f.y>1. {ca=cell+vec2f(1.,1.);w=vec3f(f.x+f.y-1.,1.-f.y,1.-f.x);}
 let hi=vec2f(k-1.);
 ca=clamp(ca,vec2f(0.),hi);cb=clamp(cb,vec2f(0.),hi);cc=clamp(cc,vec2f(0.),hi);
 let r=basis_right(vl);let u=cross(vl,r);
 let corner=vec2f(uv.x*2.-1.,1.-uv.y*2.);
 let q=r*corner.x+u*corner.y;
 var world=center+(c0*q.x+c1*q.y+c2*q.z)*rw;
 // Forest impostor tier (tint.a = 2): fade out between frame.y and frame.z from the eye (the
 // terrain canopy fades in over the same band) and sway; fully faded trees collapse to a point.
 var tint=obj.tint;
 if tint.a>1.5 {
  tint.a=1.;
  if camera.camera_world.w>0.5 && frame.z>frame.y {tint.a=1.-smoothstep(frame.y,frame.z,distance(camera.camera_world.xyz,center));}
  world+=impostor_sway(center,2.*rw)*(corner.y*0.5+0.5);
  if tint.a<=0. {world=center;}
 }
 var out:ImpOut;
 out.p=camera.view_proj*vec4f(world,1.);
 out.fuv01=vec4f(frame_uv(ca,q),frame_uv(cb,q));
 out.fuv2=frame_uv(cc,q);
 out.cells01=vec4f(ca,cb);
 out.cell2=cc;
 out.weights=w;
 out.tint=tint;
 out.world=world;
 out.view=vw;
 out.radius=rw;
 out.rot0=c0;out.rot1=c1;out.rot2=c2;
 return out;
}

struct ImpSample {albedo:vec4f,nd:vec4f};
fn imp_sample(in:ImpOut)->ImpSample {
 let k=frames();
 let texel=0.5/(f32(textureDimensions(base_texture).x)/k);
 let a=(in.cells01.xy+clamp(in.fuv01.xy,vec2f(texel),vec2f(1.-texel)))/k;
 let b=(in.cells01.zw+clamp(in.fuv01.zw,vec2f(texel),vec2f(1.-texel)))/k;
 let c=(in.cell2+clamp(in.fuv2,vec2f(texel),vec2f(1.-texel)))/k;
 let w=in.weights;
 let ta=textureSample(base_texture,base_sampler,a);
 let tb=textureSample(base_texture,base_sampler,b);
 let tc=textureSample(base_texture,base_sampler,c);
 let na=textureSample(normals,base_sampler,a);
 let nb=textureSample(normals,base_sampler,b);
 let nc=textureSample(normals,base_sampler,c);
 // Alpha-weighted colour and normal (transparent texels carry bled colour only).
 let wa=w.x*ta.a;let wb=w.y*tb.a;let wc=w.z*tc.a;
 let alpha=wa+wb+wc;
 let inv=1./max(alpha,1e-4);
 let rgb=(ta.rgb*wa+tb.rgb*wb+tc.rgb*wc)*inv;
 let nd=(na*wa+nb*wb+nc*wc)*inv;
 return ImpSample(vec4f(rgb,alpha),nd);
}
fn imp_hash(px:vec2f)->f32 {
 let p=px+vec2f(5.588238,5.588238)*fract(realism.contact.w*0.618034)*64.;
 return fract(52.9829189*fract(dot(p,vec2f(0.06711056,0.00583715))));
}
fn imp_world_normal(in:ImpOut,nd:vec4f)->vec3f {
 let nl=normalize(nd.xyz*2.-1.);
 return normalize(in.rot0*nl.x+in.rot1*nl.y+in.rot2*nl.z);
}

fn impostor_lod_mask(tint_alpha:f32,coverage:f32,samples:u32)->u32 {
 // Match the mesh's f32 complement round trip at LOD slot boundaries.
 let grid_alpha=1.-clamp(tint_alpha,0.,1.);
 let scaled=(1.-grid_alpha)*f32(samples);
 let slots=u32(scaled)+select(0u,1u,fract(scaled)>=0.5);
 let covered=u32(floor(coverage*f32(slots)+0.5));
 return ((1u<<covered)-1u)<<(samples-covered);
}

struct ImpFragment {
 @location(0) color:vec4f,
 @builtin(sample_mask) mask:u32,
};
@fragment fn fragment(in:ImpOut)->@location(0) vec4f {
 return shade_impostor(in,false).color;
}
@fragment fn fragment_stable(in:ImpOut)->ImpFragment {
 return shade_impostor(in,true);
}

fn shade_impostor(in:ImpOut,stable:bool)->ImpFragment {
 let s=imp_sample(in);
 let cutoff=mat.metallic_normal_ao_cutoff.w;
 let a=s.albedo.a;
 let coverage=saturate((a-cutoff)/max(fwidth(a),0.0001)+0.5);
 // Cutout first, then the LOD cross-fade (same order as model.wgsl: the cutout discard must not
 // follow another discard, see the note there).
 if ALPHA_TO_COVERAGE {if coverage<=0.001 {discard;}}
 else if realism.contact.w>0. {if coverage<=imp_hash(in.p.xy+vec2f(17.,31.)) {discard;}}
 else if a<cutoff {discard;}
 var mask=0xffffffffu;
 if stable {
    let samples=select(1u,u32(frame.w)&15u,ALPHA_TO_COVERAGE);
    mask=impostor_lod_mask(in.tint.a,select(1.,coverage,ALPHA_TO_COVERAGE),samples);
    if mask==0u {discard;}
 } else if in.tint.a<0.999 && imp_hash(in.p.xy)>=in.tint.a {discard;}
 var albedo=s.albedo.rgb*mat.base_color.rgb*in.tint.rgb;
 let n=imp_world_normal(in,s.nd);
 // Baked depth puts the shading point on the crown surface instead of the billboard plane.
 let surf=in.world+in.view*(0.5-s.nd.a)*2.*in.radius;
 realism_begin(in.p.xy,surf);
 var rough=clamp(mat.emissive_roughness.w,0.045,1.);
 if season_active() {let sl=season_shade_foliage(surf,n,albedo,rough);albedo=sl.albedo;rough=sl.rough;}
 var rgb=shade_pbr(surf,n,albedo,0.,rough,1.,vec3f(0.));
 rgb+=foliage_transmission(surf,n,albedo)*0.8;
 rgb=apply_atmosphere(rgb,surf);
 let probe=u32(frame.w)>>4u;
 let color=select(rgb*visibility_at(surf),vec3f(select(0.,1.,probe==2u)),probe!=0u);
 return ImpFragment(vec4f(color,select(1.,coverage,ALPHA_TO_COVERAGE)),mask);
}

// Shadow casters only need coverage: the dominant frame's alpha (one sample, no normals).
@fragment fn shadow_fragment(in:ImpOut) {
 let k=frames();
 let texel=0.5/(f32(textureDimensions(base_texture).x)/k);
 let w=in.weights;
 var cell=in.cells01.xy;var fuv=in.fuv01.xy;
 if w.y>w.x && w.y>=w.z {cell=in.cells01.zw;fuv=in.fuv01.zw;}
 else if w.z>w.x && w.z>w.y {cell=in.cell2;fuv=in.fuv2;}
 let a=textureSample(base_texture,base_sampler,(cell+clamp(fuv,vec2f(texel),vec2f(1.-texel)))/k).a;
 if a<mat.metallic_normal_ao_cutoff.w {discard;}
}

@fragment fn prepass_fragment(in:ImpOut)->@location(0) vec2f {
 let s=imp_sample(in);
 if s.albedo.a<mat.metallic_normal_ao_cutoff.w {discard;}
 if (u32(frame.w)&15u)!=0u && in.tint.a<0.5 {discard;}
 return oct_encode(imp_world_normal(in,s.nd));
}
