// Tactical overlay (interaction contract §10.7): ground indicators draped on the walkable
// surface with soft edges, and screen-space selection outlines from a per-group depth mask.
// Drawn into the display-referred final target after post; occlusion is tested against the
// realism prepass depth when present (occluded indicator parts are dimmed, not hidden).

struct U {
  view_proj: mat4x4f,
  out_size: vec2f,
  render_size: vec2f,
  color: vec4f,
  // x: outline radius (render px), y: occluded alpha factor, z: scene depth present, w: seconds
  params: vec4f,
};
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var scene_depth: texture_depth_2d;
@group(0) @binding(2) var mask_depth: texture_depth_2d;

fn render_px(p: vec2f) -> vec2i {
  let q = p * u.render_size / u.out_size;
  return clamp(vec2i(q), vec2i(0), vec2i(u.render_size) - vec2i(1));
}

// Fragment farther than the scene surface at its pixel (by more than ~3 %, in 1 - z space,
// which is proportional to 1 / view distance for a [0, 1] perspective depth).
fn occluded(p: vec4f) -> bool {
  if u.params.z < 0.5 { return false; }
  let sd = textureLoad(scene_depth, render_px(p.xy), 0);
  return (1.0 - p.z) < (1.0 - sd) * 0.97;
}

struct VOut {
  @builtin(position) p: vec4f,
  @location(0) uv: vec2f,
  @location(1) color: vec4f,
  @location(2) @interpolate(flat) style: u32,
};

@vertex fn vs_mesh(@location(0) pos: vec3f, @location(1) uv: vec2f, @location(2) color: vec4f, @location(3) style: u32) -> VOut {
  return VOut(u.view_proj * vec4f(pos, 1.0), uv, color, style);
}

@fragment fn fs_mesh(in: VOut) -> @location(0) vec4f {
  let v = abs(in.uv.y);
  var a = in.color.a;
  var rgb = in.color.rgb;
  switch in.style {
    // Ribbon: bright core, soft edges.
    case 0u: {
      a *= 1.0 - smoothstep(0.45, 1.0, v);
      rgb = mix(rgb, vec3f(1.0), 0.35 * (1.0 - smoothstep(0.0, 0.35, v)));
    }
    // Dashed (beyond the movement budget).
    case 1u: {
      let dash = step(0.45, fract(in.uv.x / 0.55));
      a *= (1.0 - smoothstep(0.45, 1.0, v)) * mix(0.15, 1.0, dash);
    }
    // Fill: faint interior, bright soft rim.
    case 2u: {
      let rim = smoothstep(0.78, 0.95, v) * (1.0 - smoothstep(0.97, 1.0, v));
      a *= 0.22 + 0.78 * rim;
    }
    // Ring.
    case 3u: {
      a *= 1.0 - smoothstep(0.35, 1.0, v);
    }
    // Jump arc: travelling dashes.
    default: {
      let dash = step(0.35, fract(in.uv.x / 0.4 - u.params.w * 1.5));
      a *= (1.0 - smoothstep(0.4, 1.0, v)) * mix(0.35, 1.0, dash);
    }
  }
  if occluded(in.p) { a *= u.params.y; }
  if a <= 0.002 { discard; }
  return vec4f(rgb * a, a);
}

struct FOut { @builtin(position) p: vec4f };
@vertex fn vs_full(@builtin(vertex_index) i: u32) -> FOut {
  let x = f32((i << 1u) & 2u) * 2.0 - 1.0;
  let y = f32(i & 2u) * 2.0 - 1.0;
  return FOut(vec4f(x, y, 0.0, 1.0));
}

// Outline of one group: the mask's silhouette edge (`params.x` render pixels wide), plus a
// faint fill where the masked geometry is hidden behind the scene (seen through walls).
@fragment fn fs_outline(in: FOut) -> @location(0) vec4f {
  let rp = render_px(in.p.xy);
  let m = textureLoad(mask_depth, rp, 0);
  let c = u.color;
  if m < 1.0 {
    if u.params.z > 0.5 {
      let sd = textureLoad(scene_depth, rp, 0);
      if (1.0 - m) < (1.0 - sd) * 0.995 {
        let a = c.a * u.params.y;
        return vec4f(c.rgb * a, a);
      }
    }
    discard;
  }
  let r = max(u.params.x, 1.0);
  var hit = 0.0;
  let dirs = array<vec2f, 8>(vec2f(1.0, 0.0), vec2f(-1.0, 0.0), vec2f(0.0, 1.0), vec2f(0.0, -1.0), vec2f(0.7071, 0.7071), vec2f(-0.7071, 0.7071), vec2f(0.7071, -0.7071), vec2f(-0.7071, -0.7071));
  for (var k = 0; k < 8; k++) {
    for (var s = 1.0; s <= r; s += 1.0) {
      let q = clamp(rp + vec2i(dirs[k] * s), vec2i(0), vec2i(u.render_size) - vec2i(1));
      if textureLoad(mask_depth, q, 0) < 1.0 {
        hit = max(hit, 1.0 - (s - 1.0) / r * 0.6);
      }
    }
  }
  if hit <= 0.0 { discard; }
  let a = c.a * hit;
  return vec4f(c.rgb * a, a);
}
