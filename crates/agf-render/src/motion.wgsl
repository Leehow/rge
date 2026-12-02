// Skinned motion vectors (ADR-026): per-pixel screen motion of skinned (and moving) meshes from
// the previous frame's joint palette and object transform. Drawn after the prepass with the
// prepass depth (read-only, LessEqual with a small bias toward the camera), so only the visible
// surface writes. Output: rg = current unjittered uv - previous unjittered uv (the temporal
// resolve's velocity convention), b = 1 where written (0 elsewhere: camera reprojection).
struct MotionGpu {
    cur_vp: mat4x4f,   // current unjittered view-projection
    prev_vp: mat4x4f,  // previous unjittered view-projection
};
@group(0) @binding(0) var<uniform> camera: CameraGpu;
@group(0) @binding(1) var<storage, read> palette: array<JointGpu>;
@group(0) @binding(2) var<storage, read> prev_palette: array<JointGpu>;
@group(0) @binding(3) var<uniform> motion: MotionGpu;
@group(1) @binding(0) var<storage, read> prev_objects: array<ObjectGpu>;

struct Out {
    @builtin(position) p: vec4f,
    @location(0) cur: vec4f,
    @location(1) prev: vec4f,
};

fn skin(pal_cur: bool, joints: vec4u, weights: vec4f) -> mat4x4f {
    if pal_cur {
        return palette[joints.x].mesh_local * weights.x + palette[joints.y].mesh_local * weights.y
            + palette[joints.z].mesh_local * weights.z + palette[joints.w].mesh_local * weights.w;
    }
    return prev_palette[joints.x].mesh_local * weights.x + prev_palette[joints.y].mesh_local * weights.y
        + prev_palette[joints.z].mesh_local * weights.z + prev_palette[joints.w].mesh_local * weights.w;
}

@vertex fn vertex(
    @builtin(instance_index) instance: u32,
    @location(0) wx: vec4f, @location(1) wy: vec4f, @location(2) wz: vec4f, @location(3) ww: vec4f,
    @location(14) indices_flags: vec4u,
    @location(7) pos: vec3f, @location(10) joints: vec4u, @location(11) weights: vec4f,
) -> Out {
    let m = mat4x4f(wx, wy, wz, ww);
    let j = joints + vec4u(indices_flags.y);
    let world = m * (skin(true, j, weights) * vec4f(pos, 1.0));
    let prev_world = prev_objects[instance].world * (skin(false, j, weights) * vec4f(pos, 1.0));
    return Out(camera.view_proj * world, motion.cur_vp * world, motion.prev_vp * prev_world);
}

@fragment fn fragment(in: Out) -> @location(0) vec4f {
    let c = in.cur.xy / max(in.cur.w, 1e-6);
    let p = in.prev.xy / max(in.prev.w, 1e-6);
    // NDC -> uv (y down).
    let v = (c - p) * vec2f(0.5, -0.5);
    return vec4f(v, 1.0, 0.0);
}
