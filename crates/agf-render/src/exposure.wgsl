// Auto exposure (docs/08 §8.3c): 64-bin log2-luminance histogram of the resolved HDR image,
// then a single workgroup averages the bins between two percentiles and adapts the exposure
// factor (state[0]) towards key / average, smoothed in log space.

struct ExposureParams {
    range: vec4f,   // x = min log2 lum, y = 1 / log2 range, z = low fraction, w = high fraction
    adapt: vec4f,   // x = key, y = min factor, z = max factor, w = dt
    speed: vec4f,   // x = up, y = down (EV/s), z = 1 instant, w = exponential transition (EV)
    size: vec4u,    // x, y = source size, z = stride
};

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var<storage, read_write> hist: array<atomic<u32>, 64>;
@group(0) @binding(2) var<storage, read_write> state: array<f32, 4>;
@group(0) @binding(3) var<uniform> p: ExposureParams;

var<workgroup> local_bins: array<atomic<u32>, 64>;

fn bin_of(lum: f32) -> u32 {
    // Bin 0 holds (near) black; bins 1..63 cover [min, min + range] in log2.
    if lum < 1e-6 {
        return 0u;
    }
    let t = saturate((log2(lum) - p.range.x) * p.range.y);
    return 1u + u32(t * 62.0 + 0.5);
}

@compute @workgroup_size(16, 16)
fn histogram(@builtin(global_invocation_id) gid: vec3u, @builtin(local_invocation_index) li: u32) {
    if li < 64u {
        atomicStore(&local_bins[li], 0u);
    }
    workgroupBarrier();
    let px = gid.xy * p.size.z;
    if px.x < p.size.x && px.y < p.size.y {
        let c = max(textureLoad(src, vec2i(px), 0).rgb, vec3f(0.0));
        let lum = dot(c, vec3f(0.2126, 0.7152, 0.0722));
        atomicAdd(&local_bins[bin_of(lum)], 1u);
    }
    workgroupBarrier();
    if li < 64u {
        let n = atomicLoad(&local_bins[li]);
        if n > 0u {
            atomicAdd(&hist[li], n);
        }
    }
}

var<workgroup> counts: array<u32, 64>;

@compute @workgroup_size(64)
fn adapt(@builtin(local_invocation_index) li: u32) {
    counts[li] = atomicLoad(&hist[li]);
    workgroupBarrier();
    // Clear for the next frame (every bin was read above).
    atomicStore(&hist[li], 0u);
    if li != 0u {
        return;
    }
    // Bin 0 (black: no data) is not part of the measurement.
    var total = 0u;
    for (var i = 1u; i < 64u; i++) {
        total += counts[i];
    }
    if total == 0u {
        return;
    }
    let lo = f32(total) * p.range.z;
    let hi = f32(total) * p.range.w;
    var seen = 0.0;
    var sum = 0.0;
    var weight = 0.0;
    for (var i = 1u; i < 64u; i++) {
        let c = f32(counts[i]);
        // Portion of this bin inside [lo, hi].
        let inside = max(min(seen + c, hi) - max(seen, lo), 0.0);
        seen += c;
        if inside > 0.0 {
            let center = f32(i - 1u) / 62.0 / p.range.y + p.range.x;
            sum += center * inside;
            weight += inside;
        }
    }
    let avg_log = select(p.range.x, sum / max(weight, 1.0), weight > 0.0);
    let avg = exp2(avg_log);
    let target_factor = clamp(p.adapt.x / avg, p.adapt.y, p.adapt.z);
    var cur = state[0];
    if p.speed.z > 0.5 || state[2] < 0.5 || !(cur > 0.0) {
        cur = target_factor;
    } else {
        // Adaptation in EV, following Bevy's auto exposure (bevy_post_process auto_exposure,
        // MIT/Apache-2.0; THIRD_PARTY.md): linear at `speed` EV/s far from the target, exponential
        // within `transition` EV of it, so large changes do not lag and small ones do not jitter.
        let cur_ev = log2(cur);
        let delta = log2(target_factor) - cur_ev;
        let step = select(p.speed.y, p.speed.x, delta > 0.0) * p.adapt.w;
        let transition = max(p.speed.w, 1e-3);
        var move_ev = 0.0;
        if delta > 0.0 {
            move_ev = min(step, delta * step / transition);
        } else {
            move_ev = max(-step, delta * step / transition);
        }
        cur = exp2(cur_ev + move_ev);
    }
    state[0] = cur;
    state[1] = avg;
    state[2] = 1.0;
}
