#![cfg(feature = "gpu-tests")]
//! Footprint-filtered procedural noise (`fbm4_filtered` in outdoor.wgsl), run on the GPU from
//! the shader's own noise library.
//!
//! Each row of pixels samples the noise with a pixel pitch equal to its footprint `fw` (noise
//! units per pixel), as distant terrain does. The reference is the box-filtered noise over each
//! pixel (8x8 supersampled). Point-sampled `fbm4` aliases once `fw` passes Nyquist; the filtered
//! version must stay close to the reference there, lose variance with distance, and be
//! bit-identical to `fbm4` while every octave is still resolved.

use agf_render::Graphics;
use anyhow::{Context, Result};
use wgpu::util::DeviceExt;

const OUTDOOR_WGSL: &str = include_str!("../src/outdoor.wgsl");
const PIXELS: u32 = 512;
const FOOTPRINTS: [f32; 8] = [0.01, 0.1, 0.3, 0.6, 1.0, 2.0, 4.0, 10.0];

/// The shader's procedural noise library (hashes, value noise, fbm, filtered fbm).
fn noise_library() -> Result<&'static str> {
    let start = OUTDOOR_WGSL
        .find("fn hash21(")
        .context("hash21 not found in outdoor.wgsl")?;
    let end = OUTDOOR_WGSL
        .find("// Returns vec3f(edge_distance_to_seam")
        .context("end of the noise library not found")?;
    Ok(&OUTDOOR_WGSL[start..end])
}

const KERNEL: &str = r#"
@group(0) @binding(0) var<storage, read> footprints: array<f32>;
@group(0) @binding(1) var<storage, read_write> out: array<vec4f>;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let n = arrayLength(&out) / arrayLength(&footprints);
    if id.x >= n {
        return;
    }
    let fw = footprints[id.y];
    // A row along a skewed direction so lattice lines are not pixel aligned.
    let dir = normalize(vec2f(1.0, 0.37));
    let c = vec2f(0.29, 3.7) + dir * (f32(id.x) * fw);
    var reference = 0.0;
    for (var sy = 0; sy < 8; sy++) {
        for (var sx = 0; sx < 8; sx++) {
            let o = (vec2f(f32(sx), f32(sy)) + 0.5) / 8.0 - 0.5;
            reference += fbm4(c + o * fw);
        }
    }
    out[id.y * n + id.x] = vec4f(fbm4_filtered(c, fw), fbm4(c), reference / 64.0, 0.0);
}
"#;

/// Per footprint: `[filtered, point, reference]` for each pixel.
fn run() -> Result<Vec<Vec<[f32; 3]>>> {
    let instance = agf_render::instance(wgpu::InstanceDescriptor::new_without_display_handle());
    let gpu = Graphics::connect(&instance, None)?;
    let d = &gpu.device;
    let source = format!("{}\n{}", noise_library()?, KERNEL);
    let module = d.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("noise filter test"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let pipeline = d.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("noise filter test"),
        layout: None,
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
    let fp = d.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("footprints"),
        contents: bytemuck::cast_slice(&FOOTPRINTS),
        usage: wgpu::BufferUsages::STORAGE,
    });
    let size = (FOOTPRINTS.len() as u64) * u64::from(PIXELS) * 16;
    let out = d.create_buffer(&wgpu::BufferDescriptor {
        label: Some("noise out"),
        size,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let read = d.create_buffer(&wgpu::BufferDescriptor {
        label: Some("noise readback"),
        size,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let group = d.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: fp.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: out.as_entire_binding(),
            },
        ],
    });
    let mut enc = d.create_command_encoder(&Default::default());
    {
        let mut pass = enc.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(PIXELS.div_ceil(64), FOOTPRINTS.len() as u32, 1);
    }
    enc.copy_buffer_to_buffer(&out, 0, &read, 0, size);
    let submission = gpu.queue.submit([enc.finish()]);
    let slice = read.slice(..);
    slice.map_async(wgpu::MapMode::Read, |r| r.expect("map noise readback"));
    gpu.wait(submission)?;
    let data: Vec<[f32; 4]> = bytemuck::cast_slice(&slice.get_mapped_range()?).to_vec();
    Ok(data
        .chunks(PIXELS as usize)
        .map(|row| row.iter().map(|v| [v[0], v[1], v[2]]).collect())
        .collect())
}

fn rms(row: &[[f32; 3]], a: usize, b: usize) -> f32 {
    (row.iter().map(|v| (v[a] - v[b]).powi(2)).sum::<f32>() / row.len() as f32).sqrt()
}

fn variance(row: &[[f32; 3]], a: usize) -> f32 {
    let mean = row.iter().map(|v| v[a]).sum::<f32>() / row.len() as f32;
    row.iter().map(|v| (v[a] - mean).powi(2)).sum::<f32>() / row.len() as f32
}

#[test]
fn filtered_noise_tracks_the_box_filter_and_does_not_alias() -> Result<()> {
    let rows = run()?;
    let mut report = Vec::new();
    for (row, fw) in rows.iter().zip(FOOTPRINTS) {
        report.push(format!(
            "fw {fw:5.2}: rms(filtered-ref) {:.4} rms(point-ref) {:.4} var filtered {:.5} var point {:.5}",
            rms(row, 0, 2),
            rms(row, 1, 2),
            variance(row, 0),
            variance(row, 1),
        ));
    }
    eprintln!("{}", report.join("\n"));
    // All octaves resolved: identical to the unfiltered noise.
    for v in &rows[0] {
        assert_eq!(
            v[0].to_bits(),
            v[1].to_bits(),
            "fine footprint must equal fbm4"
        );
    }
    // Once the footprint is a sizeable part of a lattice cell the point samples drift from the
    // box filter (and alias past Nyquist); the filtered noise is closer at every such footprint
    // and much closer far away.
    for (row, fw) in rows.iter().zip(FOOTPRINTS).filter(|(_, fw)| *fw >= 0.3) {
        let (filtered, point) = (rms(row, 0, 2), rms(row, 1, 2));
        let bound = if fw >= 2.0 { 0.6 * point } else { point };
        assert!(
            filtered < bound,
            "fw {fw}: filtered error {filtered} vs point-sample error {point}"
        );
    }
    // Aliasing energy: filtered variance falls with distance (footprint) and ends far below
    // the point-sampled variance, which stays at the full noise variance.
    for w in rows.windows(2).skip(2) {
        assert!(
            variance(&w[1], 0) <= variance(&w[0], 0) + 1e-6,
            "filtered variance must not grow with the footprint"
        );
    }
    let last = rows.last().unwrap();
    assert!(variance(last, 0) < 0.05 * variance(last, 1));
    Ok(())
}
