// GPU-driven deterministic world-anchored compute scatter for meadow grass, reeds, barley & wildflowers.
//
// Determinism & cross-backend parity (Vulkan / DX12):
// - Every tile `(tx, tz)` on the fixed 8 m world lattice derives a pure-integer per-tile seed
//   `tile_seed(tile, base_seed)` using 32-bit `pcg32` arithmetic.
// - Every candidate cell `(lx, lz)` inside tile `(tx, tz)` hashes `(tile_seed, lx, lz, salt)` using
//   integer `pcg32` ONLY (zero float-dependent hashes).
// - Zero atomics: slot allocation uses a deterministic 3-stage prefix sum (`count_tiles` ->
//   `prefix_sum_tiles` -> `emit_tiles`), writing instances in canonical `(tile_idx, local_idx)`
//   order so back-to-back runs produce bit-identical buffers and 0-px identical frames even when
//   `max_instances` is exceeded (nearest-first deterministic truncation + `overflow_count` report).
// - Terrain elevation (`height_tex`, R32Float) and surface/avoidance mask (`mask_tex`, Rgba8Unorm)
//   are sampled via `textureLoad` + explicit manual interpolation (0 samplers, no
//   FLOAT32_FILTERABLE requirement, identical filtering on Vulkan and DX12).
// - Terrain normal Y (`n_y`) is stored directly as 16-bit fixed point in `mask_tex.rg` and combined
//   conservatively (`min` over the 2x2 texel footprint AND exact `e = 0.5 m` height finite difference)
//   so sharp ridges never cancel opposite slopes into false flat normals.
// - CSM shadows: neither CPU `OutdoorPass::draw_grass` nor GPU-scatter grass casts CSM shadows in
//   this slice; blades receive CSM shadows + root AO in `outdoor.wgsl::grass_fs`.
// - Emits the exact 32-byte `GrassInstance` layout consumed by `outdoor.wgsl::grass_vs` with ZERO
//   changes to `outdoor.wgsl`.

struct GpuScatterUniforms {
    frustum: array<vec4f, 6>,    // unit-length inward planes: dot(p.xyz, pos) + p.w >= -r
    cam_water: vec4f,            // xyz = camera world pos, w = water_level
    field_rect: vec4f,           // xy = rect min, zw = 1 / rect size
    field_rect_max: vec4f,       // xy = rect max, z = min_normal_y, w = hue_bias
    grass_radii: vec4f,          // x = radius_m, y = fade_m, z = scale_lo, w = scale_hi
    grass_shape: vec4f,          // x = h_scale_lo, y = h_scale_hi, z = clumping, w = flowers
    grass_dens: vec4f,           // x = primary_ratio, y = tile_m, z = 0, w = 0
    counts: vec4u,               // x = tile_count, y = primary_grid_n (<= 64), z = max_instances, w = base_seed
};

struct GrassInstanceGpu {
    pos_scale: vec4f,            // [x, y, z, scale]
    yaw_kind_var: vec4f,         // [yaw_rad, kind_0_meadow_1_reed_2_barley_3_flower, hue_var, height_scale]
};

// First 20 bytes match WebGPU `DrawIndexedIndirect`; trailing fields report overflow diagnostics.
struct DrawIndexedIndirect {
    index_count: u32,
    instance_count: u32,
    first_index: u32,
    base_vertex: i32,
    first_instance: u32,
    total_requested: u32,
    overflow_count: u32,
    _pad: u32,
};

struct CellSurvival {
    alive: bool,
    xz: vec2f,
    y: f32,
    d: f32,
    biome_hint: f32,
    tussock_z: f32,
};

@group(0) @binding(0) var<uniform> params: GpuScatterUniforms;
@group(0) @binding(1) var<storage, read> visible_tiles: array<vec4i>;
@group(0) @binding(2) var height_tex: texture_2d<f32>;
@group(0) @binding(3) var mask_tex: texture_2d<f32>;
@group(0) @binding(4) var<storage, read_write> out_instances: array<GrassInstanceGpu>;
@group(0) @binding(5) var<storage, read_write> draw_args: DrawIndexedIndirect;
@group(0) @binding(6) var<storage, read_write> tile_meta: array<vec2u>; // x = count, y = exclusive offset

var<workgroup> wg_counts: array<u32, 64>;

const TAU: f32 = 6.28318530718;

// Pure 32-bit unsigned integer PCG32 hash (zero float dependence).
fn pcg32(v: u32) -> u32 {
    let state = v * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

// Per-tile integer seed anchored strictly to integer world tile coordinates `(tx, tz)`.
fn tile_seed(tile: vec2i, base_seed: u32) -> u32 {
    let hx = pcg32(bitcast<u32>(tile.x) ^ (base_seed * 0x9E3779B1u));
    return pcg32(bitcast<u32>(tile.y) ^ hx);
}

fn cell_hash_u32(tile: vec2i, local: vec2u, base_seed: u32, salt: u32) -> u32 {
    let ts = tile_seed(tile, base_seed);
    let idx = (local.y << 16u) | (local.x & 0xFFFFu);
    return pcg32(ts ^ pcg32(idx ^ salt));
}

fn u24_to_unit(h: u32) -> f32 {
    return f32(h & 0x00FFFFFFu) * (1.0 / 16777216.0);
}

fn cell_hash(tile: vec2i, local: vec2u, base_seed: u32, salt: u32) -> f32 {
    return u24_to_unit(cell_hash_u32(tile, local, base_seed, salt));
}

fn world_hash2(ix: i32, iz: i32, seed: u32) -> f32 {
    let h = pcg32(bitcast<u32>(ix) ^ pcg32(bitcast<u32>(iz) ^ (seed * 0x85EBCA6Bu)));
    return u24_to_unit(h);
}

fn world_vnoise(x: f32, z: f32, seed: u32) -> f32 {
    let fx0 = floor(x);
    let fz0 = floor(z);
    let ix = i32(fx0);
    let iz = i32(fz0);
    let fx = x - fx0;
    let fz = z - fz0;
    let ux = fx * fx * (3.0 - 2.0 * fx);
    let uz = fz * fz * (3.0 - 2.0 * fz);
    let a = world_hash2(ix, iz, seed);
    let b = world_hash2(ix + 1, iz, seed);
    let c = world_hash2(ix, iz + 1, seed);
    let d = world_hash2(ix + 1, iz + 1, seed);
    return a + (b - a) * ux + (c - a) * uz + (a - b - c + d) * ux * uz;
}

fn world_fbm(x: f32, z: f32, scale_m: f32, octaves: u32, seed: u32) -> f32 {
    var sum = 0.0;
    var amp = 0.5;
    var norm = 0.0;
    var f = 1.0 / max(scale_m, 0.01);
    for (var o = 0u; o < octaves; o++) {
        sum += world_vnoise(x * f + f32(o) * 17.3, z * f - f32(o) * 9.1, seed + o) * amp;
        norm += amp;
        amp *= 0.5;
        f *= 2.03;
    }
    return sum / norm;
}

// World-anchored 3x3 Voronoi tussock centre (pure integer lattice hashing).
fn nearest_tussock(xz: vec2f, cell_m: f32, seed: u32) -> vec3f {
    let inv = 1.0 / cell_m;
    let base = vec2i(floor(xz * inv));
    var best_d2 = 1e9;
    var best_p = xz;
    var best_bias = 0.5;
    for (var dz = -1; dz <= 1; dz++) {
        for (var dx = -1; dx <= 1; dx++) {
            let c = base + vec2i(dx, dz);
            let off = vec2f(
                world_hash2(c.x, c.y, seed ^ 0xA11Cu),
                world_hash2(c.x, c.y, seed ^ 0xB22Du),
            );
            let p = (vec2f(c) + off) * cell_m;
            let diff = p - xz;
            let d2 = dot(diff, diff);
            if d2 < best_d2 {
                best_d2 = d2;
                best_p = p;
                best_bias = world_hash2(c.x, c.y, seed ^ 0xC33Eu);
            }
        }
    }
    return vec3f(best_p, best_bias);
}

// Manual bilinear sample on R32Float height texture (0 samplers, identical on Vulkan and DX12).
fn sample_height(xz: vec2f) -> f32 {
    let uv = clamp((xz - params.field_rect.xy) * params.field_rect.zw, vec2f(0.0), vec2f(1.0));
    let dims = vec2f(textureDimensions(height_tex, 0));
    let t = uv * (dims - vec2f(1.0));
    let i = vec2i(floor(t));
    let f = fract(t);
    let mx = vec2i(dims) - vec2i(1);
    let h00 = textureLoad(height_tex, clamp(i, vec2i(0), mx), 0).r;
    let h10 = textureLoad(height_tex, clamp(i + vec2i(1, 0), vec2i(0), mx), 0).r;
    let h01 = textureLoad(height_tex, clamp(i + vec2i(0, 1), vec2i(0), mx), 0).r;
    let h11 = textureLoad(height_tex, clamp(i + vec2i(1, 1), vec2i(0), mx), 0).r;
    return mix(mix(h00, h10, f.x), mix(h01, h11, f.x), f.y);
}

// Decode 16-bit fixed-point `n_y` packed into `Rgba8Unorm` `.r` (high byte) and `.g` (low byte).
fn decode_ny(m: vec4f) -> f32 {
    let hi = u32(round(m.r * 255.0));
    let lo = u32(round(m.g * 255.0));
    return f32((hi << 8u) | lo) * (1.0 / 65535.0);
}

// Manual sample on Rgba8Unorm mask texture:
//   r,g = 16-bit normal_y (high/low byte), conservatively reduced via min across 2x2 footprint
//   b   = meadow survival mask (0 on roads/buildings/clearings/out-of-height-band, 1 on open ground)
//   a   = biome hint (0..0.33 meadow, 0.33..0.67 barley/golden slope, >0.67 shoreline reed)
// Returns vec3f(min_n_y, bilinear_survival, bilinear_biome_hint).
fn sample_mask_ny(xz: vec2f) -> vec3f {
    let uv = clamp((xz - params.field_rect.xy) * params.field_rect.zw, vec2f(0.0), vec2f(1.0));
    let dims = vec2f(textureDimensions(mask_tex, 0));
    let t = uv * (dims - vec2f(1.0));
    let i = vec2i(floor(t));
    let f = fract(t);
    let mx = vec2i(dims) - vec2i(1);
    let m00 = textureLoad(mask_tex, clamp(i, vec2i(0), mx), 0);
    let m10 = textureLoad(mask_tex, clamp(i + vec2i(1, 0), vec2i(0), mx), 0);
    let m01 = textureLoad(mask_tex, clamp(i + vec2i(0, 1), vec2i(0), mx), 0);
    let m11 = textureLoad(mask_tex, clamp(i + vec2i(1, 1), vec2i(0), mx), 0);

    let ny_min = min(min(decode_ny(m00), decode_ny(m10)), min(decode_ny(m01), decode_ny(m11)));
    let surv = mix(mix(m00.b, m10.b, f.x), mix(m01.b, m11.b, f.x), f.y);
    let biome = mix(mix(m00.a, m10.a, f.x), mix(m01.a, m11.a, f.x), f.y);
    return vec3f(ny_min, surv, biome);
}

fn sphere_in_frustum(center: vec3f, radius: f32) -> bool {
    for (var i = 0; i < 6; i++) {
        let p = params.frustum[i];
        if dot(p.xyz, center) + p.w < -radius {
            return false;
        }
    }
    return true;
}

// Smooth monotonic distance density/LOD survival curve matching CPU far-coverage falloff.
fn distance_lod_keep(d: f32) -> f32 {
    let f0 = params.grass_radii.y;
    let r_max = params.grass_radii.x;
    if d >= r_max {
        return 0.0;
    }
    if d <= f0 {
        return 1.0;
    }
    let fade = smoothstep(f0, r_max, d);
    return pow(max(1.0 - fade, 0.0), 1.65);
}

// Deterministic survival predicate shared verbatim by `count_tiles` and `emit_tiles`.
fn eval_cell_survival(tile: vec2i, local_idx: u32, n: u32) -> CellSurvival {
    var dead = CellSurvival(false, vec2f(0.0), 0.0, 0.0, 0.0, 0.5);
    let lx = local_idx % n;
    let lz = local_idx / n;
    let local = vec2u(lx, lz);
    let ci = vec2i(tile.x * i32(n) + i32(lx), tile.y * i32(n) + i32(lz));

    let tile_m = params.grass_dens.y;
    let cell_m = tile_m / f32(n);
    let seed = params.counts.w;

    // World-space staggered lattice + wide pure-integer PCG jitter eliminates grid lines.
    let stagger = select(0.0, 0.5, (ci.y & 1) != 0);
    let j = (vec2f(cell_hash(tile, local, seed, 0x1357u), cell_hash(tile, local, seed, 0x2468u)) - 0.5) * 1.35;
    var xz = (vec2f(f32(ci.x) + stagger + 0.5, f32(ci.y) + 0.5) + j) * cell_m;

    // World-anchored Voronoi tussock attraction breaks uniform spacing into organic clumps.
    let clumping_k = saturate(params.grass_shape.z);
    let tussock = nearest_tussock(xz, 0.92, seed ^ 0x7711u);
    let pull = clumping_k * 0.40 * cell_hash(tile, local, seed, 0x3579u);
    xz = mix(xz, tussock.xy, pull);

    if xz.x < params.field_rect.x || xz.x >= params.field_rect_max.x
        || xz.y < params.field_rect.y || xz.y >= params.field_rect_max.y
    {
        return dead;
    }

    // Distance density/LOD early-out using fixed world-anchored integer roll.
    let d = distance(params.cam_water.xz, xz);
    let lod_keep = distance_lod_keep(d);
    if lod_keep <= 0.0 {
        return dead;
    }
    if lod_keep < 1.0 && cell_hash(tile, local, seed, 0x4C0Du) > lod_keep {
        return dead;
    }

    let mask_info = sample_mask_ny(xz);
    let density_mask = mask_info.y;
    if density_mask <= 0.02 {
        return dead;
    }

    let clump_n = world_fbm(xz.x, xz.y, 4.5, 3u, seed ^ 0x99u);
    let clumping_mod = clamp(1.0 + (clump_n - 0.5) * 2.0 * clumping_k, 0.15, 1.45);
    let keep = clamp(density_mask * clumping_mod, 0.0, 1.0) * params.grass_dens.x;
    if cell_hash(tile, local, seed, 0x468Au) > keep {
        return dead;
    }

    let y = sample_height(xz);
    if y < params.cam_water.w + 0.06 {
        return dead;
    }

    // Conservative slope check matching CPU `Scatterer::normal` (`e = 0.5 m`) AND 2x2 baked `n_y`.
    // Prevents steep cliff faces and sharp ridge crests from ever sprouting grass.
    let hx0 = sample_height(xz - vec2f(0.5, 0.0));
    let hx1 = sample_height(xz + vec2f(0.5, 0.0));
    let hz0 = sample_height(xz - vec2f(0.0, 0.5));
    let hz1 = sample_height(xz + vec2f(0.0, 0.5));
    let n_fd = normalize(vec3f(hx0 - hx1, 1.0, hz0 - hz1));
    let n_y = min(mask_info.x, n_fd.y);
    if n_y < params.field_rect_max.z {
        return dead;
    }

    if !sphere_in_frustum(vec3f(xz.x, y + 0.35, xz.y), 0.95) {
        return dead;
    }

    return CellSurvival(true, xz, y, d, mask_info.z, tussock.z);
}

fn build_instance(tile: vec2i, local_idx: u32, n: u32, s: CellSurvival) -> GrassInstanceGpu {
    let lx = local_idx % n;
    let lz = local_idx / n;
    let local = vec2u(lx, lz);
    let seed = params.counts.w;
    let clumping_k = saturate(params.grass_shape.z);

    let r_kind = cell_hash(tile, local, seed, 0x579Bu);
    let r_scale = cell_hash(tile, local, seed, 0x68ACu);
    let r_h = cell_hash(tile, local, seed, 0x79BDu);
    let yaw = cell_hash(tile, local, seed, 0x8ACEu) * TAU;
    let hue_raw = cell_hash(tile, local, seed, 0x9BDFu);
    let hue_var = clamp(hue_raw + params.field_rect_max.w, 0.0, 1.0);

    // Blend tussock height coherence strictly inside [0, 1] so scale never inflates past CPU max.
    let r_scale_c = mix(r_scale, s.tussock_z, 0.25 * clumping_k);
    let r_h_c = mix(r_h, s.tussock_z, 0.25 * clumping_k);

    var kind = 0.0;
    var scale = mix(params.grass_radii.z, params.grass_radii.w, r_scale_c);
    var h_scale = mix(params.grass_shape.x, params.grass_shape.y, r_h_c);

    // Botanical classification calibrated against CPU `outdoor_world.rs` + `grass_cards.rs` heights,
    // accounting for `outdoor.wgsl::grass_vs` per-kind multipliers (`h_mult`: 1.35 reed, 1.18 barley, 0.96 flower).
    if s.biome_hint > 0.75 || s.y < params.cam_water.w + 0.52 {
        kind = 1.0;
        scale *= 1.08;
        h_scale *= 1.42;
    } else if s.biome_hint > 0.35 {
        kind = 2.0;
        scale *= 1.08;
        h_scale *= 1.32;
    } else {
        let drift_raw = world_fbm(s.xz.x, s.xz.y, 6.0, 3u, seed ^ 0xF1u);
        let drift = clamp((drift_raw - 0.5) * 2.6 + 0.5, 0.0, 1.0);
        let flower_p = clamp(params.grass_shape.w * (0.45 + 1.15 * smoothstep(0.45, 0.85, drift)), 0.0, 0.65);
        if params.grass_shape.w > 0.0 && r_kind < flower_p {
            kind = 3.0;
            scale *= 0.96;
            h_scale *= 1.15;
        }
    }

    // Gentle far-distance height taper avoids abrupt silhouette popping at the outer fade edge.
    let fade_t = select(0.0, smoothstep(params.grass_radii.y, params.grass_radii.x, s.d), s.d > params.grass_radii.y);
    let dist_taper = mix(1.0, 0.78, fade_t);

    return GrassInstanceGpu(
        vec4f(s.xz.x, s.y - 0.04, s.xz.y, max(scale, 0.05)),
        vec4f(yaw, kind, hue_var, max(h_scale * dist_taper, 0.1)),
    );
}

// Stage 1: Count surviving grass cells per visible tile (one workgroup of 64 threads per tile).
@compute @workgroup_size(64, 1, 1)
fn count_tiles(
    @builtin(workgroup_id) wg_id: vec3u,
    @builtin(local_invocation_id) local_id: vec3u,
) {
    let tile_idx = wg_id.x;
    let n = min(params.counts.y, 64u);
    if tile_idx >= params.counts.x || n == 0u {
        return;
    }

    let lid = local_id.x;
    let tile = visible_tiles[tile_idx].xy;
    let total_cells = n * n;
    let chunk = (total_cells + 63u) / 64u;
    let start_idx = lid * chunk;
    let end_idx = min(start_idx + chunk, total_cells);

    var local_count = 0u;
    for (var idx = start_idx; idx < end_idx; idx++) {
        if eval_cell_survival(tile, idx, n).alive {
            local_count += 1u;
        }
    }
    wg_counts[lid] = local_count;
    workgroupBarrier();

    if lid == 0u {
        var tile_total = 0u;
        for (var i = 0u; i < 64u; i++) {
            tile_total += wg_counts[i];
        }
        tile_meta[tile_idx] = vec2u(tile_total, 0u);
    }
}

// Stage 2: Deterministic exclusive prefix sum over visible tiles (nearest-first order).
// Sets `draw_args.instance_count`, `total_requested`, and `overflow_count` with zero atomics.
@compute @workgroup_size(1, 1, 1)
fn prefix_sum_tiles() {
    let tile_count = params.counts.x;
    var running = 0u;
    for (var t = 0u; t < tile_count; t++) {
        let c = tile_meta[t].x;
        tile_meta[t].y = running;
        running += c;
    }
    let cap = params.counts.z;
    draw_args.instance_count = min(running, cap);
    draw_args.total_requested = running;
    draw_args.overflow_count = select(0u, running - cap, running > cap);
}

// Stage 3: Emit surviving instances into deterministic `(tile_idx, local_idx)` slots.
@compute @workgroup_size(64, 1, 1)
fn emit_tiles(
    @builtin(workgroup_id) wg_id: vec3u,
    @builtin(local_invocation_id) local_id: vec3u,
) {
    let tile_idx = wg_id.x;
    let n = min(params.counts.y, 64u);
    if tile_idx >= params.counts.x || n == 0u {
        return;
    }

    let lid = local_id.x;
    let t_info = tile_meta[tile_idx];
    let tile_inst_count = t_info.x;
    let tile_base = t_info.y;
    let cap = params.counts.z;
    let active_tile = tile_inst_count > 0u && tile_base < cap;

    let tile = visible_tiles[tile_idx].xy;
    let total_cells = n * n;
    let chunk = (total_cells + 63u) / 64u; // n <= 64 => chunk <= 64
    let start_idx = lid * chunk;
    let end_idx = min(start_idx + chunk, total_cells);

    var local_count = 0u;
    var mask_lo = 0u;
    var mask_hi = 0u;
    if active_tile {
        for (var idx = start_idx; idx < end_idx; idx++) {
            if eval_cell_survival(tile, idx, n).alive {
                let bit = idx - start_idx;
                if bit < 32u {
                    mask_lo |= (1u << bit);
                } else {
                    mask_hi |= (1u << (bit - 32u));
                }
                local_count += 1u;
            }
        }
    }
    wg_counts[lid] = local_count;
    workgroupBarrier();

    if !active_tile || local_count == 0u {
        return;
    }

    var thread_off = 0u;
    for (var i = 0u; i < lid; i++) {
        thread_off += wg_counts[i];
    }

    var write_slot = tile_base + thread_off;
    for (var idx = start_idx; idx < end_idx; idx++) {
        let bit = idx - start_idx;
        let lo_bit = select(0u, bit, bit < 32u);
        let hi_bit = select(0u, bit - 32u, bit >= 32u);
        let hit = select((mask_hi & (1u << hi_bit)) != 0u, (mask_lo & (1u << lo_bit)) != 0u, bit < 32u);
        if hit {
            if write_slot < cap {
                let s = eval_cell_survival(tile, idx, n);
                out_instances[write_slot] = build_instance(tile, idx, n, s);
            }
            write_slot += 1u;
        }
    }
}
