use bytemuck::{Pod, Zeroable};
use rune::wgpu;
use wgpu::util::DeviceExt;

use crate::decode::{Splat, SplatCloud};

const LANES: u32 = 128;
const BINS: u32 = 16;
const REPEAT: u32 = 8;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Options {
    axis: [f32; 4],
    count: u32,
    step: u32,
    partitions: u32,
    shift: u32,
}

pub(crate) struct Sort {
    layout: wgpu::BindGroupLayout,
    seed: wgpu::ComputePipeline,
    histogram: wgpu::ComputePipeline,
    scan: wgpu::ComputePipeline,
    scatter: wgpu::ComputePipeline,
}

pub(crate) struct Points {
    pub vertices: wgpu::Buffer,
    pub harmonics: wgpu::Buffer,
    pub degree: u8,
    pub harmonic_stride: usize,
    pairs: [wgpu::Buffer; 2],
    prefix: wgpu::Buffer,
    chunks: wgpu::Buffer,
    totals: wgpu::Buffer,
    len: u32,
    sorted: Option<([f32; 3], u32)>,
}

impl Points {
    pub fn upload(device: &wgpu::Device, cloud: &SplatCloud) -> Self {
        let input = &cloud.points;
        let harmonic_stride = cloud.harmonic_stride();
        let bytes_per_point = size_of::<Splat>().max(harmonic_stride * size_of::<u32>());
        let limit = (u64::from(device.limits().max_storage_buffer_binding_size)
            / bytes_per_point as u64)
            .min(2_000_000) as usize;
        let step = input.len().div_ceil(limit.max(1));
        let len = input.len().div_ceil(step) as u32;
        let decimated: Vec<_>;
        let points = if step > 1 {
            decimated = input.iter().step_by(step).copied().collect();
            &decimated[..]
        } else {
            &input[..]
        };
        let vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Gaussian geometry"),
            contents: bytemuck::cast_slice(points),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let decimated_harmonics: Vec<u32>;
        let harmonics = if harmonic_stride == 0 {
            &[0][..]
        } else if step > 1 {
            decimated_harmonics = cloud
                .harmonics
                .chunks_exact(harmonic_stride)
                .step_by(step)
                .flatten()
                .copied()
                .collect();
            &decimated_harmonics
        } else {
            &cloud.harmonics
        };
        let harmonics = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Gaussian spherical harmonics"),
            contents: bytemuck::cast_slice(harmonics),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let buffer = |name, words| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(name),
                size: u64::from(words) * 4,
                usage: wgpu::BufferUsages::STORAGE,
                mapped_at_creation: false,
            })
        };
        Self {
            vertices,
            harmonics,
            degree: cloud.degree,
            harmonic_stride,
            pairs: [
                buffer("Gaussian keys A", len * 2),
                buffer("Gaussian keys B", len * 2),
            ],
            prefix: buffer("Gaussian per-partition counts", len.div_ceil(LANES) * BINS),
            chunks: buffer("Gaussian bin spans", BINS * LANES),
            totals: buffer("Gaussian bin totals", BINS),
            len,
            sorted: None,
        }
    }

    pub fn order(&self) -> &wgpu::Buffer {
        &self.pairs[0]
    }
}

impl Sort {
    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Gaussian depth sort"),
            source: wgpu::ShaderSource::Wgsl(include_str!("sort.wgsl").into()),
        });
        let entries = std::array::from_fn::<_, 7, _>(|i| wgpu::BindGroupLayoutEntry {
            binding: i as u32,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: if i == 0 {
                    wgpu::BufferBindingType::Uniform
                } else {
                    wgpu::BufferBindingType::Storage { read_only: i < 3 }
                },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Gaussian depth sort"),
            entries: &entries,
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Gaussian depth sort"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(&pipeline_layout),
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        Self {
            layout,
            seed: pipeline("seed"),
            histogram: pipeline("histogram"),
            scan: pipeline("scan"),
            scatter: pipeline("scatter"),
        }
    }

    pub fn encode(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        points: &mut Points,
        axis: [f32; 3],
        budget: usize,
    ) -> u32 {
        let step = points.len.div_ceil(budget.clamp(1, 2_000_000) as u32);
        let count = points.len.div_ceil(step);
        if points.sorted == Some((axis, step)) {
            return count;
        }
        let partitions = count.div_ceil(LANES);
        let bind = |shift, src: usize, dst: usize| {
            let options = Options {
                axis: [axis[0], axis[1], axis[2], 0.0],
                count,
                step,
                partitions,
                shift,
            };
            let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("Gaussian sort options"),
                contents: bytemuck::bytes_of(&options),
                usage: wgpu::BufferUsages::UNIFORM,
            });
            let buffers = [
                &uniform,
                &points.vertices,
                &points.pairs[src],
                &points.pairs[dst],
                &points.prefix,
                &points.chunks,
                &points.totals,
            ];
            let entries: [_; 7] = std::array::from_fn(|i| wgpu::BindGroupEntry {
                binding: i as u32,
                resource: buffers[i].as_entire_binding(),
            });
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("Gaussian sort pass"),
                layout: &self.layout,
                entries: &entries,
            })
        };
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("Sort Gaussian depths"),
            ..Default::default()
        });
        pass.set_pipeline(&self.seed);
        pass.set_bind_group(0, &bind(0, 1, 0), &[]);
        pass.dispatch_workgroups(partitions, 1, 1);
        for digit in 0..REPEAT {
            let src = (digit % 2) as usize;
            pass.set_bind_group(0, &bind(digit * 4, src, 1 - src), &[]);
            for (pipeline, groups) in [
                (&self.histogram, partitions),
                (&self.scan, BINS),
                (&self.scatter, partitions),
            ] {
                pass.set_pipeline(pipeline);
                pass.dispatch_workgroups(groups, 1, 1);
            }
        }
        points.sorted = Some((axis, step));
        count
    }
}
