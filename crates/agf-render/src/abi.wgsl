struct CameraGpu {
    view_proj: mat4x4f,
    inverse_view_proj: mat4x4f,
    camera_world: vec4f,
    viewport: vec4f,
};
struct ObjectGpu {
    world: mat4x4f,
    normal: array<vec4f,3>,
    indices_flags: vec4u,
};
struct MaterialGpu {
    base_color: vec4f,
    emissive_roughness: vec4f,
    metallic_normal_ao_cutoff: vec4f,
    flags: vec4u,
    surface_a: vec4f,   // transmission, thickness, detail tiling, detail strength
    surface_b: vec4f,   // transmission colour rgb, specular occlusion (1/0)
    surface_c: vec4f,   // gloss, gloss roughness, gloss variation, variation noise tiling
};
struct JointGpu { mesh_local: mat4x4f };

struct ObjectVertex {
    @location(0) world_x: vec4f, @location(1) world_y: vec4f,
    @location(2) world_z: vec4f, @location(3) world_w: vec4f,
    @location(4) normal_x: vec4f, @location(5) normal_y: vec4f, @location(6) normal_z: vec4f,
    @location(14) indices_flags: vec4u, @location(15) tint: vec4f,
};
fn object_world(obj: ObjectVertex) -> mat4x4f {
    return mat4x4f(obj.world_x, obj.world_y, obj.world_z, obj.world_w);
}
fn object_normal(obj: ObjectVertex) -> mat3x3f {
    return mat3x3f(obj.normal_x.xyz, obj.normal_y.xyz, obj.normal_z.xyz);
}
