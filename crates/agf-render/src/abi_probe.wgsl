@group(0) @binding(0) var<uniform> c: CameraGpu;
@group(0) @binding(1) var<storage, read> objects: array<ObjectGpu>;
@group(0) @binding(2) var<storage, read> materials: array<MaterialGpu>;
@group(0) @binding(3) var<storage, read> joints: array<JointGpu>;
@group(0) @binding(4) var<storage, read_write> inspected: array<u32>;
fn write_vector(offset:u32, value:vec4f) {
    for (var row=0u; row<4u; row++) { inspected[offset+row]=u32(value[row]); }
}
fn write_flags(offset:u32, value:vec4u) {
    for (var row=0u; row<4u; row++) { inspected[offset+row]=value[row]; }
}
fn write_matrix(offset:u32, value:mat4x4f) {
    for (var col=0u; col<4u; col++) { write_vector(offset+col*4u,value[col]); }
}
@compute @workgroup_size(1)
fn inspect() {
    write_matrix(0,c.view_proj);
    write_matrix(16,c.inverse_view_proj);
    write_vector(32,c.camera_world);
    write_vector(36,c.viewport);
    for (var i=0u; i<2u; i++) {
        let object_offset=40u+i*32u;
        write_matrix(object_offset,objects[i].world);
        for(var n=0u;n<3u;n++){ write_vector(object_offset+16u+4u*n,objects[i].normal[n]); }
        write_flags(object_offset+28u,objects[i].indices_flags);
        let material_offset=104u+i*16u;
        write_vector(material_offset,materials[i].base_color);
        write_vector(material_offset+4u,materials[i].emissive_roughness);
        write_vector(material_offset+8u,materials[i].metallic_normal_ao_cutoff);
        write_flags(material_offset+12u,materials[i].flags);
        write_matrix(136u+i*16u,joints[i].mesh_local);
    }
}
