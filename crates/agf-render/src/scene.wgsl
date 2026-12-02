@group(0) @binding(0) var<uniform> camera: CameraGpu;
struct Vertex { @builtin(position) p:vec4f, @location(0) color:vec4f,@location(1) world:vec3f,@location(2) normal:vec3f,@location(3) base_y:f32 }
const corners=array<vec3f,8>(
 vec3f(0,1,0),vec3f(0,1,1),vec3f(1,1,1),vec3f(1,1,0),
 vec3f(0,0,0),vec3f(0,0,1),vec3f(1,0,1),vec3f(1,0,0));
const indices=array<u32,36>(0,1,2,0,2,3,1,5,6,1,6,2,3,2,6,3,6,7,0,4,5,0,5,1,0,3,7,0,7,4,4,7,6,4,6,5);
@vertex fn vertex(@builtin(vertex_index) i:u32, obj:ObjectVertex)->Vertex {
 let shade=select(0.73,1.0,i<6u);
 let m=object_world(obj);
 let world=m*vec4f(corners[indices[i]],1);
 let normals=array<vec3f,6>(vec3f(0,1,0),vec3f(0,0,1),vec3f(1,0,0),vec3f(-1,0,0),vec3f(0,0,-1),vec3f(0,-1,0));
 return Vertex(camera.view_proj*world,vec4f(obj.tint.rgb*shade,obj.tint.a),world.xyz,normalize(object_normal(obj)*normals[i/6u]),m[3].y);
}
@fragment fn fragment(in:Vertex)->@location(0) vec4f {
 let dpx=dpdx(in.world);let dpy=dpdy(in.world);
 if lighting.factors.z>0.5{
    realism_begin(in.p.xy,in.world);
    let n_geom=normalize(in.normal);
    // Surface weathering + projected decals (§8.3e); a no-op unless the scene enables them.
    var sf=SurfaceState(in.color.rgb,0.85,n_geom,0.);
    surface_shade(&sf,in.world,n_geom,in.p.xy,dpx,dpy,SURFACE_MODELS,in.base_y,screen_ao.x,1.0);
    let n=sf.n;
    let v=view_dir(in.world);
    let direct=max(dot(n,lighting.sun.xyz),0.)*lighting.sun.w*shadow_at(in.world,n)*screen_ao.y/3.141593;
    let amb=shade_pbr_ambient(n,v,sf.albedo,0.0,sf.rough,1.0);
    let dyn_lit=shade_dynamic_lights(in.world,n,v,sf.albedo,0.0,sf.rough);
    let lit=apply_atmosphere(amb+sf.albedo*direct+dyn_lit,in.world);
    return vec4f(lit*visibility_at(in.world),in.color.a);
 }
 if has_dynamic_ext() {
    let n=normalize(in.normal);
    let v=view_dir(in.world);
    let dyn_lit=shade_dynamic_lights(in.world,n,v,in.color.rgb,0.0,0.85);
    let lit=apply_atmosphere(in.color.rgb+dyn_lit,in.world);
    return vec4f(lit*visibility_at(in.world),in.color.a);
 }
 return vec4f(in.color.rgb*visibility_at(in.world),in.color.a);
}
@fragment fn prepass_fragment(in:Vertex)->@location(0) vec2f {
 return oct_encode(normalize(in.normal));
}
// GI voxel bake (ADR-021).
@fragment fn gi_voxel_fs(in:Vertex)->@location(0) vec4f {
 gi_voxel_write(in.world,in.color.rgb,in.normal,false,vec3f(0.));
 return vec4f(0.);
}
