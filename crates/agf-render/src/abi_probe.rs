//! Independent shader reads of named fields and the second record of each array.
use crate::gpu_profile::PipelineDeviceExt;
use super::{
    Graphics,
    abi::{CameraGpu, JointGpu, MaterialGpu, ObjectGpu},
    w,
};
use anyhow::{Result, ensure};
use std::{array::from_fn, sync::mpsc, time::Duration};
use w::util::DeviceExt;

fn floats<const N: usize>(first: u32) -> [f32; N] {
    from_fn(|i| (first + i as u32) as f32)
}
fn flags(first: u32) -> [u32; 4] {
    from_fn(|i| first + i as u32)
}

pub fn verify_buffer_layout(gpu: &Graphics) -> Result<()> {
    let camera = CameraGpu {
        view_proj: floats(1),
        inverse_view_proj: floats(17),
        camera_world: floats(33),
        viewport: floats(37),
    };
    let objects = [41, 73].map(|v| ObjectGpu {
        world: floats(v),
        normal: [floats(v + 16), floats(v + 20), floats(v + 24)],
        indices_flags: flags(v + 28),
    });
    let materials = [105, 121].map(|v| MaterialGpu {
        base_color: floats(v),
        emissive_roughness: floats(v + 4),
        metallic_normal_ao_cutoff: floats(v + 8),
        flags: flags(v + 12),
        surface_a: [0.0; 4],
        surface_b: [0.0; 4],
        surface_c: [0.0; 4],
    });
    let joints = [137, 153].map(|v| JointGpu {
        mesh_local: floats(v),
    });
    let d = &gpu.device;
    let input = |label, data: &[u8], usage| {
        d.create_buffer_init(&w::util::BufferInitDescriptor {
            label: Some(label),
            contents: data,
            usage,
        })
    };
    let storage = w::BufferUsages::STORAGE;
    let buffers = [
        input(
            "camera sentinel",
            bytemuck::bytes_of(&camera),
            w::BufferUsages::UNIFORM,
        ),
        input("object sentinels", bytemuck::cast_slice(&objects), storage),
        input(
            "material sentinels",
            bytemuck::cast_slice(&materials),
            storage,
        ),
        input("joint sentinels", bytemuck::cast_slice(&joints), storage),
    ];
    const WORDS: u32 = 168;
    let size = u64::from(WORDS) * 4;
    let make = |label, usage| {
        d.create_buffer(&w::BufferDescriptor {
            label: Some(label),
            size,
            usage,
            mapped_at_creation: false,
        })
    };
    let result = make("layout inspection", storage | w::BufferUsages::COPY_SRC);
    let readback = make(
        "layout readback",
        w::BufferUsages::MAP_READ | w::BufferUsages::COPY_DST,
    );
    let shader = d.create_shader_module(w::ShaderModuleDescriptor {
        label: Some("layout inspection"),
        source: w::ShaderSource::Wgsl(
            concat!(
                include_str!("abi.wgsl"),
                "\n",
                include_str!("abi_probe.wgsl")
            )
            .into(),
        ),
    });
    let pipeline = d.create_counted_compute_pipeline(&w::ComputePipelineDescriptor {
        label: Some("layout inspection"),
        layout: None,
        module: &shader,
        entry_point: Some("inspect"),
        compilation_options: Default::default(),
        cache: None,
    });
    let entries: Vec<_> = buffers
        .iter()
        .chain([&result])
        .enumerate()
        .map(|(i, b)| w::BindGroupEntry {
            binding: i as u32,
            resource: b.as_entire_binding(),
        })
        .collect();
    let group = d.create_bind_group(&w::BindGroupDescriptor {
        label: Some("layout sentinels"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &entries,
    });
    let mut encoder = d.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(1, 1, 1);
    }
    encoder.copy_buffer_to_buffer(&result, 0, &readback, 0, size);
    let submission = gpu.queue.submit([encoder.finish()]);
    let (tx, rx) = mpsc::channel();
    readback
        .slice(..)
        .map_async(w::MapMode::Read, move |status| {
            let _ = tx.send(status);
        });
    gpu.wait(submission)?;
    rx.recv_timeout(Duration::from_secs(10))??;
    let mapped = readback.slice(..).get_mapped_range()?;
    let values: &[u32] = bytemuck::cast_slice(&mapped);
    for (index, &v) in values.iter().enumerate() {
        ensure!(
            v == index as u32 + 1,
            "GPU layout mismatch at word {index}: received {v}"
        );
    }
    drop(mapped);
    readback.unmap();
    Ok(())
}
