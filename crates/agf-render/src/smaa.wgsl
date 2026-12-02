/**
 * SMAA 1x, ported from Bevy v0.20.1 `crates/bevy_anti_alias/src/smaa/smaa.wesl`
 * (commit a0577b5c). The algorithm and the area/search lookups are SMAA by
 * Jorge Jimenez, Jose I. Echevarria, Belen Masia, Fernando Navarro and
 * Diego Gutierrez (2013), MIT. Bevy wraps that shader (MIT OR Apache-2.0).
 *
 * Copyright (C) 2013 Jorge Jimenez (jorge@iryoku.com)
 * Copyright (C) 2013 Jose I. Echevarria (joseignacioechevarria@gmail.com)
 * Copyright (C) 2013 Belen Masia (bmasia@unizar.es)
 * Copyright (C) 2013 Fernando Navarro (fernandn@microsoft.com)
 * Copyright (C) 2013 Diego Gutierrez (diegog@unizar.es)
 *
 * Permission is hereby granted, free of charge, to any person obtaining a copy
 * of this software and associated documentation files (the "Software"), to deal in
 * the Software without restriction, including without limitation the rights to
 * use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies
 * of the Software, and to permit persons to whom the Software is furnished to
 * do so, subject to the following conditions:
 *
 * The above copyright notice and this permission notice shall be included in
 * all copies or substantial portions of the Software. As clarification, there
 * is no requirement that the copyright notice and permission be included in
 * binary distributions of the Software.
 *
 * THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
 * IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
 * FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
 * AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
 * LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
 * OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
 * SOFTWARE.
 *
 * Changes from the Bevy WESL module (recorded in THIRD_PARTY.md):
 * - One WGSL module for all three passes. Quality is a uniform, not shader defs.
 * - No stencil. Edge taps use textureSampleLevel so discard does not break derivatives.
 * - The edge target is Rg8Unorm, so the edge entry point returns vec2.
 * - Search loops keep a trip cap above the Ultra preset (ortho 40, diag 24).
 * - Diagonal end flags keep the HLSL `.yw` swizzle (Bevy's WESL wrote `.y` into `.z`).
 * - `saturate` is local. Neighborhood blending stays in gamma (the final target is Rgba8Unorm).
 */

struct SmaaInfo {
    rt_metrics: vec4<f32>,
    // threshold, max_search_steps, max_search_steps_diag, corner_rounding_norm
    quality: vec4<f32>,
    // diag_enabled, corner_enabled, unused, unused
    flags: vec4<f32>,
}

struct VertexVaryings {
    clip_coord: vec2<f32>,
    tex_coord: vec2<f32>,
}

struct EdgeDetectionVaryings {
    @builtin(position) position: vec4<f32>,
    @location(0) offset_0: vec4<f32>,
    @location(1) offset_1: vec4<f32>,
    @location(2) offset_2: vec4<f32>,
    @location(3) tex_coord: vec2<f32>,
}

struct BlendingWeightCalculationVaryings {
    @builtin(position) position: vec4<f32>,
    @location(0) offset_0: vec4<f32>,
    @location(1) offset_1: vec4<f32>,
    @location(2) offset_2: vec4<f32>,
    @location(3) tex_coord: vec2<f32>,
}

struct NeighborhoodBlendingVaryings {
    @builtin(position) position: vec4<f32>,
    @location(0) offset: vec4<f32>,
    @location(1) tex_coord: vec2<f32>,
}

@group(0) @binding(0) var color_texture: texture_2d<f32>;
@group(0) @binding(1) var<uniform> smaa_info: SmaaInfo;
@group(0) @binding(2) var linear_sampler: sampler;

@group(1) @binding(0) var edges_texture: texture_2d<f32>;
@group(1) @binding(1) var area_texture: texture_2d<f32>;
@group(1) @binding(2) var search_texture: texture_2d<f32>;
@group(1) @binding(3) var blend_texture: texture_2d<f32>;

const SMAA_LOCAL_CONTRAST_ADAPTATION_FACTOR: f32 = 2.0;
const SMAA_AREATEX_MAX_DISTANCE: f32 = 16.0;
const SMAA_AREATEX_MAX_DISTANCE_DIAG: f32 = 20.0;
const SMAA_AREATEX_PIXEL_SIZE: vec2<f32> = (1.0 / vec2<f32>(160.0, 560.0));
const SMAA_AREATEX_SUBTEX_SIZE: f32 = (1.0 / 7.0);
const SMAA_SEARCHTEX_SIZE: vec2<f32> = vec2(66.0, 33.0);
const SMAA_SEARCHTEX_PACKED_SIZE: vec2<f32> = vec2(64.0, 16.0);
// Above Ultra (32 ortho / 16 diag) so a legal preset never hits the cap.
const SMAA_SEARCH_CAP: u32 = 40u;
const SMAA_DIAG_CAP: u32 = 24u;

fn saturate(v: vec2<f32>) -> vec2<f32> {
    return clamp(v, vec2<f32>(0.0), vec2<f32>(1.0));
}

fn calculate_vertex_varyings(vertex_index: u32) -> VertexVaryings {
    let uv = vec2<f32>(f32(vertex_index >> 1u), f32(vertex_index & 1u)) * 2.0;
    let clip_position = vec2<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0));
    return VertexVaryings(clip_position, uv);
}

@vertex
fn edge_detection_vertex_main(@builtin(vertex_index) vertex_index: u32) -> EdgeDetectionVaryings {
    let varyings = calculate_vertex_varyings(vertex_index);
    let tex_coord = varyings.tex_coord;
    return EdgeDetectionVaryings(
        vec4<f32>(varyings.clip_coord, 0.0, 1.0),
        smaa_info.rt_metrics.xyxy * vec4<f32>(-1.0, 0.0, 0.0, -1.0) + tex_coord.xyxy,
        smaa_info.rt_metrics.xyxy * vec4<f32>(1.0, 0.0, 0.0, 1.0) + tex_coord.xyxy,
        smaa_info.rt_metrics.xyxy * vec4<f32>(-2.0, 0.0, 0.0, -2.0) + tex_coord.xyxy,
        tex_coord,
    );
}

@vertex
fn blending_weight_calculation_vertex_main(@builtin(vertex_index) vertex_index: u32) -> BlendingWeightCalculationVaryings {
    let varyings = calculate_vertex_varyings(vertex_index);
    let tex_coord = varyings.tex_coord;
    let offset_0 = smaa_info.rt_metrics.xyxy * vec4<f32>(-0.25, -0.125, 1.25, -0.125) + tex_coord.xyxy;
    let offset_1 = smaa_info.rt_metrics.xyxy * vec4<f32>(-0.125, -0.25, -0.125, 1.25) + tex_coord.xyxy;
    let offset_2 = smaa_info.rt_metrics.xxyy * vec4<f32>(-2.0, 2.0, -2.0, 2.0) * smaa_info.quality.y + vec4<f32>(offset_0.xz, offset_1.yw);
    return BlendingWeightCalculationVaryings(
        vec4<f32>(varyings.clip_coord, 0.0, 1.0),
        offset_0,
        offset_1,
        offset_2,
        tex_coord,
    );
}

@vertex
fn neighborhood_blending_vertex_main(@builtin(vertex_index) vertex_index: u32) -> NeighborhoodBlendingVaryings {
    let varyings = calculate_vertex_varyings(vertex_index);
    let offset = smaa_info.rt_metrics.xyxy * vec4(1.0, 0.0, 0.0, 1.0) + varyings.tex_coord.xyxy;
    return NeighborhoodBlendingVaryings(vec4(varyings.clip_coord, 0.0, 1.0), offset, varyings.tex_coord);
}

fn luma_at(uv: vec2<f32>) -> f32 {
    let weights = vec3<f32>(0.2126, 0.7152, 0.0722);
    return dot(textureSampleLevel(color_texture, linear_sampler, uv, 0.0).rgb, weights);
}

@fragment
fn luma_edge_detection_fragment_main(in: EdgeDetectionVaryings) -> @location(0) vec2<f32> {
    let threshold = vec2<f32>(smaa_info.quality.x);
    let L = luma_at(in.tex_coord);
    let Lleft = luma_at(in.offset_0.xy);
    let Ltop = luma_at(in.offset_0.zw);

    var delta = vec4<f32>(abs(L - vec2<f32>(Lleft, Ltop)), 0.0, 0.0);
    var edges = step(threshold, delta.xy);
    if (dot(edges, vec2<f32>(1.0)) == 0.0) {
        discard;
    }

    let Lright = luma_at(in.offset_1.xy);
    let Lbottom = luma_at(in.offset_1.zw);
    delta = vec4<f32>(delta.xy, abs(L - vec2<f32>(Lright, Lbottom)));
    var max_delta = max(delta.xy, delta.zw);

    let Lleftleft = luma_at(in.offset_2.xy);
    let Ltoptop = luma_at(in.offset_2.zw);
    delta = vec4<f32>(delta.xy, abs(vec2<f32>(Lleft, Ltop) - vec2<f32>(Lleftleft, Ltoptop)));
    max_delta = max(max_delta, delta.zw);
    let final_delta = max(max_delta.x, max_delta.y);
    edges = edges * step(vec2<f32>(final_delta), SMAA_LOCAL_CONTRAST_ADAPTATION_FACTOR * delta.xy);
    return edges;
}

fn decode_diag_bilinear_access_2(in_e: vec2<f32>) -> vec2<f32> {
    var e = in_e;
    e.r = e.r * abs(5.0 * e.r - 5.0 * 0.75);
    return round(e);
}

fn decode_diag_bilinear_access_4(e: vec4<f32>) -> vec4<f32> {
    let e_rb = e.rb * abs(5.0 * e.rb - 5.0 * 0.75);
    return round(vec4<f32>(e_rb.x, e.g, e_rb.y, e.a));
}

fn search_diag_1(tex_coord: vec2<f32>, dir: vec2<f32>, e: ptr<function, vec2<f32>>) -> vec2<f32> {
    var coord = vec4<f32>(tex_coord, -1.0, 1.0);
    let t = vec3<f32>(smaa_info.rt_metrics.xy, 1.0);
    var steps = 0u;
    while (coord.z < (smaa_info.quality.z - 1.0) && coord.w > 0.9 && steps < SMAA_DIAG_CAP) {
        coord = vec4<f32>(t * vec3<f32>(dir, 1.0) + coord.xyz, coord.w);
        *e = textureSampleLevel(edges_texture, linear_sampler, coord.xy, 0.0).rg;
        coord.w = dot(*e, vec2<f32>(0.5));
        steps = steps + 1u;
    }
    return coord.zw;
}

fn search_diag_2(tex_coord: vec2<f32>, dir: vec2<f32>, e: ptr<function, vec2<f32>>) -> vec2<f32> {
    var coord = vec4<f32>(tex_coord, -1.0, 1.0);
    coord.x = coord.x + 0.25 * smaa_info.rt_metrics.x;
    let t = vec3<f32>(smaa_info.rt_metrics.xy, 1.0);
    var steps = 0u;
    while (coord.z < (smaa_info.quality.z - 1.0) && coord.w > 0.9 && steps < SMAA_DIAG_CAP) {
        coord = vec4<f32>(t * vec3<f32>(dir, 1.0) + coord.xyz, coord.w);
        *e = textureSampleLevel(edges_texture, linear_sampler, coord.xy, 0.0).rg;
        *e = decode_diag_bilinear_access_2(*e);
        coord.w = dot(*e, vec2<f32>(0.5));
        steps = steps + 1u;
    }
    return coord.zw;
}

fn area_diag(dist: vec2<f32>, e: vec2<f32>, offset: f32) -> vec2<f32> {
    var tex_coord = vec2<f32>(SMAA_AREATEX_MAX_DISTANCE_DIAG) * e + dist;
    tex_coord = SMAA_AREATEX_PIXEL_SIZE * tex_coord + 0.5 * SMAA_AREATEX_PIXEL_SIZE;
    tex_coord.x = tex_coord.x + 0.5;
    tex_coord.y = tex_coord.y + SMAA_AREATEX_SUBTEX_SIZE * offset;
    return textureSampleLevel(area_texture, linear_sampler, tex_coord, 0.0).rg;
}

fn calculate_diag_weights(tex_coord: vec2<f32>, e: vec2<f32>, subsample_indices: vec4<f32>) -> vec2<f32> {
    if (smaa_info.flags.x < 0.5) {
        return vec2<f32>(0.0, 0.0);
    }
    var weights = vec2<f32>(0.0, 0.0);
    var d = vec4<f32>(0.0);
    var end = vec2<f32>(0.0);
    if (e.r > 0.0) {
        let d_xz = search_diag_1(tex_coord, vec2<f32>(-1.0, 1.0), &end);
        d = vec4<f32>(d_xz.x, d.y, d_xz.y, d.w);
        d.x = d.x + f32(end.y > 0.9);
    } else {
        d = vec4<f32>(0.0, d.y, 0.0, d.w);
    }
    let d_yw = search_diag_1(tex_coord, vec2<f32>(1.0, -1.0), &end);
    // HLSL `d.yw = search` keeps d.z. Bevy's WESL wrote d.y into that slot.
    d = vec4<f32>(d.x, d_yw.x, d.z, d_yw.y);

    if (d.x + d.y > 2.0) {
        let coords = vec4<f32>(-d.x + 0.25, d.x, d.y, -d.y - 0.25) * smaa_info.rt_metrics.xyxy + tex_coord.xyxy;
        var c = vec4<f32>(
            textureSampleLevel(edges_texture, linear_sampler, coords.xy, 0.0, vec2<i32>(-1, 0)).rg,
            textureSampleLevel(edges_texture, linear_sampler, coords.zw, 0.0, vec2<i32>(1, 0)).rg,
        );
        let c_yxwz = decode_diag_bilinear_access_4(c);
        c = c_yxwz.yxwz;
        var cc = vec2<f32>(2.0) * c.xz + c.yw;
        let kill = step(vec2<f32>(0.9), d.zw);
        cc = cc * (vec2<f32>(1.0) - kill);
        weights = weights + area_diag(d.xy, cc, subsample_indices.z);
    }

    let d_xz = search_diag_2(tex_coord, vec2<f32>(-1.0, -1.0), &end);
    if (textureSampleLevel(edges_texture, linear_sampler, tex_coord, 0.0, vec2<i32>(1, 0)).r > 0.0) {
        let d_yw2 = search_diag_2(tex_coord, vec2<f32>(1.0, 1.0), &end);
        d = vec4<f32>(d_xz.x, d_yw2.x, d_xz.y, d_yw2.y);
        d.y = d.y + f32(end.y > 0.9);
    } else {
        d = vec4<f32>(d_xz.x, 0.0, d_xz.y, 0.0);
    }

    if (d.x + d.y > 2.0) {
        let coords = vec4<f32>(-d.x, -d.x, d.y, d.y) * smaa_info.rt_metrics.xyxy + tex_coord.xyxy;
        let c = vec4<f32>(
            textureSampleLevel(edges_texture, linear_sampler, coords.xy, 0.0, vec2<i32>(-1, 0)).g,
            textureSampleLevel(edges_texture, linear_sampler, coords.xy, 0.0, vec2<i32>(0, -1)).r,
            textureSampleLevel(edges_texture, linear_sampler, coords.zw, 0.0, vec2<i32>(1, 0)).gr,
        );
        var cc = vec2<f32>(2.0) * c.xz + c.yw;
        let kill = step(vec2<f32>(0.9), d.zw);
        cc = cc * (vec2<f32>(1.0) - kill);
        weights = weights + area_diag(d.xy, cc, subsample_indices.w).gr;
    }
    return weights;
}

fn search_length(e: vec2<f32>, offset: f32) -> f32 {
    var scale = SMAA_SEARCHTEX_SIZE * vec2<f32>(0.5, -1.0);
    var bias = SMAA_SEARCHTEX_SIZE * vec2<f32>(offset, 1.0);
    scale = scale + vec2<f32>(-1.0, 1.0);
    bias = bias + vec2<f32>(0.5, -0.5);
    scale = scale * (1.0 / SMAA_SEARCHTEX_PACKED_SIZE);
    bias = bias * (1.0 / SMAA_SEARCHTEX_PACKED_SIZE);
    return textureSampleLevel(search_texture, linear_sampler, scale * e + bias, 0.0).r;
}

fn search_x_left(in_tex_coord: vec2<f32>, end: f32) -> f32 {
    var tex_coord = in_tex_coord;
    var e = vec2<f32>(0.0, 1.0);
    var steps = 0u;
    while (tex_coord.x > end && e.g > 0.8281 && e.r == 0.0 && steps < SMAA_SEARCH_CAP) {
        e = textureSampleLevel(edges_texture, linear_sampler, tex_coord, 0.0).rg;
        tex_coord = tex_coord + -vec2<f32>(2.0, 0.0) * smaa_info.rt_metrics.xy;
        steps = steps + 1u;
    }
    let offset = -(255.0 / 127.0) * search_length(e, 0.0) + 3.25;
    return smaa_info.rt_metrics.x * offset + tex_coord.x;
}

fn search_x_right(in_tex_coord: vec2<f32>, end: f32) -> f32 {
    var tex_coord = in_tex_coord;
    var e = vec2<f32>(0.0, 1.0);
    var steps = 0u;
    while (tex_coord.x < end && e.g > 0.8281 && e.r == 0.0 && steps < SMAA_SEARCH_CAP) {
        e = textureSampleLevel(edges_texture, linear_sampler, tex_coord, 0.0).rg;
        tex_coord = tex_coord + vec2<f32>(2.0, 0.0) * smaa_info.rt_metrics.xy;
        steps = steps + 1u;
    }
    let offset = -(255.0 / 127.0) * search_length(e, 0.5) + 3.25;
    return -smaa_info.rt_metrics.x * offset + tex_coord.x;
}

fn search_y_up(in_tex_coord: vec2<f32>, end: f32) -> f32 {
    var tex_coord = in_tex_coord;
    var e = vec2<f32>(1.0, 0.0);
    var steps = 0u;
    while (tex_coord.y > end && e.r > 0.8281 && e.g == 0.0 && steps < SMAA_SEARCH_CAP) {
        e = textureSampleLevel(edges_texture, linear_sampler, tex_coord, 0.0).rg;
        tex_coord = tex_coord + -vec2<f32>(0.0, 2.0) * smaa_info.rt_metrics.xy;
        steps = steps + 1u;
    }
    let offset = -(255.0 / 127.0) * search_length(e.gr, 0.0) + 3.25;
    return smaa_info.rt_metrics.y * offset + tex_coord.y;
}

fn search_y_down(in_tex_coord: vec2<f32>, end: f32) -> f32 {
    var tex_coord = in_tex_coord;
    var e = vec2<f32>(1.0, 0.0);
    var steps = 0u;
    while (tex_coord.y < end && e.r > 0.8281 && e.g == 0.0 && steps < SMAA_SEARCH_CAP) {
        e = textureSampleLevel(edges_texture, linear_sampler, tex_coord, 0.0).rg;
        tex_coord = tex_coord + vec2<f32>(0.0, 2.0) * smaa_info.rt_metrics.xy;
        steps = steps + 1u;
    }
    let offset = -(255.0 / 127.0) * search_length(e.gr, 0.5) + 3.25;
    return -smaa_info.rt_metrics.y * offset + tex_coord.y;
}

fn area(dist: vec2<f32>, e1: f32, e2: f32, offset: f32) -> vec2<f32> {
    var tex_coord = SMAA_AREATEX_MAX_DISTANCE * round(4.0 * vec2<f32>(e1, e2)) + dist;
    tex_coord = SMAA_AREATEX_PIXEL_SIZE * tex_coord + 0.5 * SMAA_AREATEX_PIXEL_SIZE;
    tex_coord.y = tex_coord.y + SMAA_AREATEX_SUBTEX_SIZE * offset;
    return textureSampleLevel(area_texture, linear_sampler, tex_coord, 0.0).rg;
}

fn detect_horizontal_corner_pattern(weights: vec2<f32>, tex_coord: vec4<f32>, d: vec2<f32>) -> vec2<f32> {
    if (smaa_info.flags.y < 0.5) {
        return weights;
    }
    let left_right = step(d.xy, d.yx);
    var rounding = (1.0 - smaa_info.quality.w) * left_right;
    rounding = rounding / (left_right.x + left_right.y);
    var factor = vec2<f32>(1.0, 1.0);
    factor.x = factor.x - rounding.x * textureSampleLevel(edges_texture, linear_sampler, tex_coord.xy, 0.0, vec2<i32>(0, 1)).r;
    factor.x = factor.x - rounding.y * textureSampleLevel(edges_texture, linear_sampler, tex_coord.zw, 0.0, vec2<i32>(1, 1)).r;
    factor.y = factor.y - rounding.x * textureSampleLevel(edges_texture, linear_sampler, tex_coord.xy, 0.0, vec2<i32>(0, -2)).r;
    factor.y = factor.y - rounding.y * textureSampleLevel(edges_texture, linear_sampler, tex_coord.zw, 0.0, vec2<i32>(1, -2)).r;
    return weights * saturate(factor);
}

fn detect_vertical_corner_pattern(weights: vec2<f32>, tex_coord: vec4<f32>, d: vec2<f32>) -> vec2<f32> {
    if (smaa_info.flags.y < 0.5) {
        return weights;
    }
    let left_right = step(d.xy, d.yx);
    var rounding = (1.0 - smaa_info.quality.w) * left_right;
    rounding = rounding / (left_right.x + left_right.y);
    var factor = vec2<f32>(1.0, 1.0);
    factor.x = factor.x - rounding.x * textureSampleLevel(edges_texture, linear_sampler, tex_coord.xy, 0.0, vec2<i32>(1, 0)).g;
    factor.x = factor.x - rounding.y * textureSampleLevel(edges_texture, linear_sampler, tex_coord.zw, 0.0, vec2<i32>(1, 1)).g;
    factor.y = factor.y - rounding.x * textureSampleLevel(edges_texture, linear_sampler, tex_coord.xy, 0.0, vec2<i32>(-2, 0)).g;
    factor.y = factor.y - rounding.y * textureSampleLevel(edges_texture, linear_sampler, tex_coord.zw, 0.0, vec2<i32>(-2, 1)).g;
    return weights * saturate(factor);
}

@fragment
fn blending_weight_calculation_fragment_main(in: BlendingWeightCalculationVaryings) -> @location(0) vec4<f32> {
    let subsample_indices = vec4<f32>(0.0);
    var weights = vec4<f32>(0.0);
    let e = textureSampleLevel(edges_texture, linear_sampler, in.tex_coord, 0.0).rg;

    if (e.g > 0.0) {
        weights = vec4<f32>(calculate_diag_weights(in.tex_coord, e, subsample_indices), weights.ba);
        // A diagonal owns the pixel: skip horizontal and vertical searches.
        if (weights.r + weights.g != 0.0) {
            return weights;
        }
        var d = vec2<f32>(0.0);
        var coords = vec3<f32>(0.0);
        coords.x = search_x_left(in.offset_0.xy, in.offset_2.x);
        coords.y = in.offset_1.y;
        d.x = coords.x;
        let e1 = textureSampleLevel(edges_texture, linear_sampler, coords.xy, 0.0).r;
        coords.z = search_x_right(in.offset_0.zw, in.offset_2.y);
        d.y = coords.z;
        d = abs(round(smaa_info.rt_metrics.zz * d - in.position.xx));
        let sqrt_d = sqrt(d);
        let e2 = textureSampleLevel(edges_texture, linear_sampler, coords.zy, 0.0, vec2<i32>(1, 0)).r;
        weights = vec4<f32>(area(sqrt_d, e1, e2, subsample_indices.y), weights.ba);
        coords.y = in.tex_coord.y;
        weights = vec4<f32>(detect_horizontal_corner_pattern(weights.rg, coords.xyzy, d), weights.ba);
    }

    if (e.r > 0.0) {
        var d = vec2<f32>(0.0);
        var coords = vec3<f32>(0.0);
        coords.y = search_y_up(in.offset_1.xy, in.offset_2.z);
        coords.x = in.offset_0.x;
        d.x = coords.y;
        let e1 = textureSampleLevel(edges_texture, linear_sampler, coords.xy, 0.0).g;
        coords.z = search_y_down(in.offset_1.zw, in.offset_2.w);
        d.y = coords.z;
        d = abs(round(smaa_info.rt_metrics.ww * d - in.position.yy));
        let sqrt_d = sqrt(d);
        let e2 = textureSampleLevel(edges_texture, linear_sampler, coords.xz, 0.0, vec2<i32>(0, 1)).g;
        weights = vec4<f32>(weights.rg, area(sqrt_d, e1, e2, subsample_indices.x));
        coords.x = in.tex_coord.x;
        weights = vec4<f32>(weights.rg, detect_vertical_corner_pattern(weights.ba, coords.xyxz, d));
    }
    return weights;
}

@fragment
fn neighborhood_blending_fragment_main(in: NeighborhoodBlendingVaryings) -> @location(0) vec4<f32> {
    let a = vec4<f32>(
        textureSampleLevel(blend_texture, linear_sampler, in.offset.xy, 0.0).a,
        textureSampleLevel(blend_texture, linear_sampler, in.offset.zw, 0.0).g,
        textureSampleLevel(blend_texture, linear_sampler, in.tex_coord, 0.0).zx,
    );
    if (dot(a, vec4<f32>(1.0)) < 1.0e-5) {
        return textureSampleLevel(color_texture, linear_sampler, in.tex_coord, 0.0);
    }
    let h = max(a.x, a.z) > max(a.y, a.w);
    var blending_offset = vec4<f32>(0.0, a.y, 0.0, a.w);
    var blending_weight = a.yw;
    blending_offset = select(blending_offset, vec4<f32>(a.x, 0.0, a.z, 0.0), h);
    blending_weight = select(blending_weight, a.xz, h);
    blending_weight = blending_weight / dot(blending_weight, vec2<f32>(1.0));
    let blending_coord = blending_offset * vec4<f32>(smaa_info.rt_metrics.xy, -smaa_info.rt_metrics.xy) + in.tex_coord.xyxy;
    var color = blending_weight.x * textureSampleLevel(color_texture, linear_sampler, blending_coord.xy, 0.0);
    color = color + blending_weight.y * textureSampleLevel(color_texture, linear_sampler, blending_coord.zw, 0.0);
    return color;
}
