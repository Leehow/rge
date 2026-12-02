@group(0) @binding(0) var source:texture_2d<f32>;
@vertex fn vertex(@builtin(vertex_index) i:u32)->@builtin(position) vec4f {
 let p=array<vec2f,3>(vec2f(-1,-1),vec2f(3,-1),vec2f(-1,3));
 return vec4f(p[i],0,1);
}
fn encoded(v:vec3f)->vec3f {return select(12.92*v,1.055*pow(v,vec3f(1./2.4))-0.055,v>vec3f(0.0031308));}
fn pixel(p:vec4f)->vec4f {return textureLoad(source,vec2i(p.xy),0);}
@fragment fn map(@builtin(position) p:vec4f)->@location(0) vec4f {let c=pixel(p);return vec4f(encoded(saturate(c.rgb/max(c.a,0.00001))),c.a);}
@fragment fn diorama(@builtin(position) p:vec4f)->@location(0) vec4f {
 let c=max(pixel(p).rgb,vec3f(0));return vec4f(encoded(c/(vec3f(1)+c)),1);
}
@fragment fn present(@builtin(position) p:vec4f)->@location(0) vec4f { return pixel(p); }
@fragment fn present_srgb(@builtin(position) p:vec4f)->@location(0) vec4f {
 let c=pixel(p).rgb; return vec4f(select(c/12.92,pow((c+0.055)/1.055,vec3f(2.4)),c>vec3f(0.04045)),1);
}
