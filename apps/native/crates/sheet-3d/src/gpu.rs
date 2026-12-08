use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};
use rune::render::{Gpu, OFFSCREEN_FORMAT, Offscreen};
use rune::{Pixels, wgpu};
use wgpu::util::DeviceExt;

use crate::decode::{Mesh, Motion, Scene, Vertex};
use crate::deform::Deform;
use crate::sort::{Points, Sort};
use crate::{Asset, Kind, Light};

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Camera {
    view: [[f32; 4]; 4],
    projection: [[f32; 4]; 4],
    light: [f32; 4],
    viewport: [f32; 4],
    eye: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Pose {
    world: [[f32; 4]; 4],
    normal: [[f32; 4]; 4],
}

fn poses(worlds: &[Mat4]) -> Vec<Pose> {
    worlds
        .iter()
        .map(|&world| {
            let normal = world.inverse().transpose();
            Pose {
                world: world.to_cols_array_2d(),
                normal: if normal.is_finite() {
                    normal
                } else {
                    Mat4::IDENTITY
                }
                .to_cols_array_2d(),
            }
        })
        .collect()
}

enum Geometry {
    Mesh {
        vertices: wgpu::Buffer,
        batches: Vec<Batch>,
        poses: wgpu::Buffer,
        pose_group: wgpu::BindGroup,
        motion: Motion,
        deformations: Vec<AnimatedVertices>,
    },
    Splats(Points),
}

struct Batch {
    range: std::ops::Range<u32>,
    material: wgpu::BindGroup,
    node: u32,
    blended: bool,
    center: Vec3,
}

struct AnimatedVertices {
    start: u32,
    node: usize,
    rest: Vec<Vertex>,
    deform: Deform,
}

pub struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    mesh: wgpu::RenderPipeline,
    mesh_blended: wgpu::RenderPipeline,
    splats: wgpu::RenderPipeline,
    sort: Option<Sort>,
    cached: HashMap<(String, Kind), Geometry>,
}

impl Renderer {
    pub fn new(gpu: &Gpu) -> Self {
        let device = &gpu.device;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Sheet 3D"),
            source: wgpu::ShaderSource::Wgsl(include_str!("draw.wgsl").into()),
        });
        let mesh_attributes = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x4, 3 => Float32x2];
        let buffer_layout = |binding, visibility, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty: wgpu::BindingType::Buffer { ty, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        };
        let uniform = wgpu::BufferBindingType::Uniform;
        let camera_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("glTF camera"),
            entries: &[buffer_layout(0, wgpu::ShaderStages::VERTEX_FRAGMENT, uniform)],
        });
        let material_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("glTF materials"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                buffer_layout(2, wgpu::ShaderStages::FRAGMENT, uniform),
            ],
        });
        let pose_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("glTF transforms"),
            entries: &[buffer_layout(0, wgpu::ShaderStages::VERTEX, wgpu::BufferBindingType::Storage { read_only: true })],
        });
        let mesh_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("glTF pipelines"),
            bind_group_layouts: &[Some(&camera_layout), Some(&material_layout), Some(&pose_layout)],
            immediate_size: 0,
        });
        let pipeline = |splat: bool, depth_write: bool, buffers: &[Option<wgpu::VertexBufferLayout<'_>>]| {
            let (vs, fs) = if splat {
                ("splat_vertex", "splat_fragment")
            } else {
                ("mesh_vertex", "mesh_fragment")
            };
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(vs),
                layout: (!splat).then_some(&mesh_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers,
                },
                primitive: Default::default(),
                depth_stencil: (!splat).then_some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: Some(depth_write),
                    depth_compare: Some(wgpu::CompareFunction::Less),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: OFFSCREEN_FORMAT,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let mesh_buffers = [Some(wgpu::VertexBufferLayout {
            array_stride: size_of::<Vertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &mesh_attributes,
        })];
        let mesh = pipeline(false, true, &mesh_buffers);
        let mesh_blended = pipeline(false, false, &mesh_buffers);
        let splats = pipeline(true, false, &[]);
        Self {
            device: device.clone(),
            queue: gpu.queue.clone(),
            mesh,
            mesh_blended,
            splats,
            sort: (device.limits().max_storage_buffers_per_shader_stage >= 6).then(|| Sort::new(device)),
            cached: HashMap::new(),
        }
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&str) -> bool) {
        self.cached.retain(|(id, _), _| keep(id));
    }

    /// After the first render the player can skip pumping static models during Play.
    pub fn is_animated(&self, id: &str) -> bool {
        matches!(self.cached.get(&(id.to_owned(), Kind::Model)), Some(Geometry::Mesh { motion, .. }) if motion.animated())
    }

    pub fn render(
        &mut self,
        asset: &Asset,
        size: (f32, f32),
        scale: f32,
        time: f32,
        load: &dyn Fn(&str) -> Option<Vec<u8>>,
    ) -> Result<Pixels, String> {
        self.render_with_clip_time(asset, size, scale, time, time, load)
    }

    pub fn render_with_clip_time(
        &mut self,
        asset: &Asset,
        size: (f32, f32),
        scale: f32,
        time: f32,
        clip_time: f32,
        load: &dyn Fn(&str) -> Option<Vec<u8>>,
    ) -> Result<Pixels, String> {
        let device = &self.device;
        if asset.kind == Kind::Splat && self.sort.is_none() {
            return Err("This GPU cannot sort Gaussian splats. Use a mesh or a GPU with six compute storage bindings.".into());
        }
        let geometry = match self.cached.entry((asset.id.clone(), asset.kind)) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                let bytes = load(&asset.id).ok_or("The 3D asset is missing from the library.")?;
                entry.insert(match Scene::read(asset.kind, &bytes)? {
                    Scene::Mesh(mesh) => upload_mesh(device, &self.queue, &self.mesh, mesh),
                    Scene::Splats(points) => Geometry::Splats(Points::upload(device, &points)),
                })
            }
        };
        let scale = scale.min(2048.0 / size.0.max(size.1).max(1.0));
        let width = (size.0 * scale).ceil().clamp(1.0, 2048.0) as u32;
        let height = (size.1 * scale).ceil().clamp(1.0, 2048.0) as u32;
        let extent = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let params = &asset.params;
        let yaw =
            params.camera.orbit[0].to_radians() + time * params.autorotate * std::f32::consts::TAU;
        let pitch = params.camera.orbit[1].to_radians();
        let eye = Vec3::new(
            yaw.sin() * pitch.cos(),
            pitch.sin(),
            yaw.cos() * pitch.cos(),
        ) * params.camera.distance;
        let back = eye.normalize();
        let right = Vec3::Y.cross(back).normalize();
        let up = back.cross(right);
        let view = Mat4::from_cols_array_2d(&[
            [right.x, up.x, back.x, 0.0],
            [right.y, up.y, back.y, 0.0],
            [right.z, up.z, back.z, 0.0],
            [0.0, 0.0, -eye.length(), 1.0],
        ]);
        let focal = 1.0 / (params.camera.fov.to_radians() * 0.5).tan();
        let (near, far) = (0.03, 200.0);
        let depth = far / (near - far);
        let projection = Mat4::from_cols_array_2d(&[
            [focal * height as f32 / width as f32, 0.0, 0.0, 0.0],
            [0.0, focal, 0.0, 0.0],
            [0.0, 0.0, depth, -1.0],
            [0.0, 0.0, depth * near, 0.0],
        ]);
        let light = match params.light {
            Light::Studio => [0.48, 0.78, 0.40, 0.44],
            Light::Soft => [-0.25, 0.82, 0.51, 0.74],
            Light::Dramatic => [-0.85, 0.42, 0.32, 0.18],
        };
        let (degree, stride) = match geometry {
            Geometry::Splats(points) => {
                (params.sh_degree.min(points.degree), points.harmonic_stride)
            }
            Geometry::Mesh { .. } => (0, 0),
        };
        let camera = Camera {
            view: view.to_cols_array_2d(),
            projection: projection.to_cols_array_2d(),
            light,
            viewport: [
                (1.2 / width as f32).powi(2),
                (1.2 / height as f32).powi(2),
                stride as f32,
                0.0,
            ],
            eye: [eye.x, eye.y, eye.z, f32::from(degree)],
        };
        let uniform = buffer(device, "3D camera", &[camera], wgpu::BufferUsages::UNIFORM);
        let target = Offscreen::new(device, width, height);
        let mut encoder = device.create_command_encoder(&Default::default());
        match geometry {
            Geometry::Mesh {
                vertices,
                batches,
                poses: transforms,
                pose_group,
                motion,
                deformations,
            } => {
                let pose = (motion.animated() || batches.iter().any(|batch| batch.blended))
                    .then(|| motion.pose(clip_time));
                if motion.animated() && let Some(pose) = &pose {
                    self.queue.write_buffer(
                        transforms,
                        0,
                        bytemuck::cast_slice(&poses(&pose.worlds)),
                    );
                    for animated in deformations {
                        let values =
                            motion.deform(&pose, animated.node, &animated.deform, &animated.rest);
                        self.queue.write_buffer(
                            vertices,
                            u64::from(animated.start) * size_of::<Vertex>() as u64,
                            bytemuck::cast_slice(&values),
                        );
                    }
                }
                let depth = device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some("3D depth"),
                        size: extent,
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: wgpu::TextureFormat::Depth32Float,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                        view_formats: &[],
                    })
                    .create_view(&Default::default());
                draw(
                    device,
                    &mut encoder,
                    &target,
                    Some(&depth),
                    &self.mesh,
                    &uniform,
                    Some(vertices),
                    0,
                    1,
                    batches,
                    pose.as_ref().map(|pose| {
                        let mut ordered: Vec<_> = batches.iter().filter(|batch| batch.blended).collect();
                        let depth = |batch: &Batch| pose.worlds.get(batch.node as usize)
                            .map_or(batch.center, |world| world.transform_point3(batch.center)).dot(back);
                        ordered.sort_by(|a, b| depth(a).total_cmp(&depth(b)));
                        (&self.mesh_blended, ordered)
                    }),
                    Some(pose_group),
                    None,
                );
            }
            Geometry::Splats(points) => {
                let budget = if scale < 0.5 {
                    params.point_budget.min(500_000)
                } else {
                    params.point_budget
                };
                let sort = self.sort.as_ref().ok_or("This GPU cannot sort Gaussian splats.")?;
                let count = sort.encode(device, &mut encoder, points, back.into(), budget);
                let splat_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("Sorted Gaussian geometry"),
                    layout: &self.splats.get_bind_group_layout(1),
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: points.vertices.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: points.order().as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 5,
                            resource: points.harmonics.as_entire_binding(),
                        },
                    ],
                });
                draw(
                    device,
                    &mut encoder,
                    &target,
                    None,
                    &self.splats,
                    &uniform,
                    None,
                    6,
                    count,
                    &[],
                    None,
                    None,
                    Some(&splat_group),
                );
            }
        }
        target.copy(&mut encoder);
        self.queue.submit([encoder.finish()]);
        let mut pixels = target.read(device);
        for p in pixels.as_chunks_mut::<4>().0 {
            let alpha = u32::from(p[3]);
            if alpha > 0 && alpha < 255 {
                for c in &mut p[..3] {
                    *c = (u32::from(*c) * 255 / alpha).min(255) as u8;
                }
            }
        }
        Ok(Pixels::from_rgba(width, height, pixels))
    }
}

fn upload_mesh(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    pipeline: &wgpu::RenderPipeline,
    mut mesh: Mesh,
) -> Geometry {
    let mut textures = HashMap::new();
    let layout = pipeline.get_bind_group_layout(1);
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        address_mode_u: wgpu::AddressMode::Repeat,
        address_mode_v: wgpu::AddressMode::Repeat,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    let pose = mesh.motion.pose(0.0);
    let mut deformations = Vec::new();
    let batches = mesh
        .primitives
        .into_iter()
        .map(|primitive| {
            let node =
                mesh.motion
                    .render_node(primitive.node, primitive.deform.as_ref()) as u32;
            if let Some(deform) = primitive.deform {
                let buf = &mut mesh.vertices
                    [primitive.range.start as usize..primitive.range.end as usize];
                let posed = mesh.motion.deform(&pose, primitive.node, &deform, buf);
                if mesh.motion.animated() {
                    deformations.push(AnimatedVertices {
                        start: primitive.range.start,
                        node: primitive.node,
                        rest: buf.to_vec(),
                        deform,
                    });
                }
                buf.copy_from_slice(&posed);
            }
            let key = primitive.texture.as_ref().map(std::sync::Arc::as_ptr);
            let view = textures.entry(key).or_insert_with(|| {
                let size = primitive
                    .texture
                    .as_ref()
                    .map_or((1, 1), |image| image.dimensions());
                let extent = wgpu::Extent3d {
                    width: size.0,
                    height: size.1,
                    depth_or_array_layers: 1,
                };
                let texture = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("glTF base color"),
                    size: extent,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8UnormSrgb,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                });
                let rgba = primitive
                    .texture
                    .as_ref()
                    .map_or(&[255; 4][..], |image| image.as_raw().as_slice());
                queue.write_texture(
                    texture.as_image_copy(),
                    rgba,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(size.0 * 4),
                        rows_per_image: Some(size.1),
                    },
                    extent,
                );
                texture.create_view(&Default::default())
            });
            let optics = buffer(
                device,
                "glTF material",
                &[[
                    primitive.roughness,
                    primitive.metallic,
                    primitive.cutoff,
                    match primitive.alpha {
                        gltf::material::AlphaMode::Opaque => 0.0,
                        gltf::material::AlphaMode::Mask => 1.0,
                        gltf::material::AlphaMode::Blend => 2.0,
                    },
                ]],
                wgpu::BufferUsages::UNIFORM,
            );
            let material = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("glTF material"),
                layout: &layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: optics.as_entire_binding(),
                    },
                ],
            });
            let mut min = Vec3::splat(f32::INFINITY);
            let mut max = Vec3::splat(f32::NEG_INFINITY);
            for vertex in &mesh.vertices[primitive.range.start as usize..primitive.range.end as usize] {
                let point = Vec3::from_array(vertex.position);
                min = min.min(point);
                max = max.max(point);
            }
            Batch {
                range: primitive.range,
                material,
                node,
                blended: primitive.alpha == gltf::material::AlphaMode::Blend,
                center: min + (max - min) * 0.5,
            }
        })
        .collect();
    let transforms = buffer(
        device,
        "glTF node poses",
        &poses(&pose.worlds),
        wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
    );
    let pose_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("glTF node poses"),
        layout: &pipeline.get_bind_group_layout(2),
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: transforms.as_entire_binding(),
        }],
    });
    Geometry::Mesh {
        vertices: buffer(
            device,
            "mesh vertices",
            &mesh.vertices,
            wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        ),
        batches,
        poses: transforms,
        pose_group,
        motion: mesh.motion,
        deformations,
    }
}

fn buffer<T: Pod>(
    device: &wgpu::Device,
    name: &str,
    data: &[T],
    usage: wgpu::BufferUsages,
) -> wgpu::Buffer {
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some(name),
        contents: bytemuck::cast_slice(data),
        usage,
    })
}

#[allow(clippy::too_many_arguments)]
fn draw(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    target: &Offscreen,
    depth: Option<&wgpu::TextureView>,
    pipeline: &wgpu::RenderPipeline,
    uniform: &wgpu::Buffer,
    data: Option<&wgpu::Buffer>,
    vertices: u32,
    instances: u32,
    batches: &[Batch],
    blended: Option<(&wgpu::RenderPipeline, Vec<&Batch>)>,
    poses: Option<&wgpu::BindGroup>,
    splats: Option<&wgpu::BindGroup>,
) {
    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("3D uniforms"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: uniform.as_entire_binding(),
        }],
    });
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("Sheet 3D"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: &target.view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: depth.map(|view| wgpu::RenderPassDepthStencilAttachment {
            view,
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(1.0),
                store: wgpu::StoreOp::Discard,
            }),
            stencil_ops: None,
        }),
        timestamp_writes: None,
        multiview_mask: None,
        occlusion_query_set: None,
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, &bind, &[]);
    if let Some(data) = data {
        pass.set_vertex_buffer(0, data.slice(..));
    }
    if let Some(poses) = poses {
        pass.set_bind_group(2, poses, &[]);
    }
    if let Some(splats) = splats {
        pass.set_bind_group(1, splats, &[]);
    }
    if batches.is_empty() {
        pass.draw(0..vertices, 0..instances);
    } else {
        for batch in batches.iter().filter(|batch| !batch.blended) {
            pass.set_bind_group(1, &batch.material, &[]);
            pass.draw(batch.range.clone(), batch.node..batch.node + 1);
        }
        if let Some((pipeline, ordered)) = blended && !ordered.is_empty() {
            pass.set_pipeline(pipeline);
            for batch in ordered {
                pass.set_bind_group(1, &batch.material, &[]);
                pass.draw(batch.range.clone(), batch.node..batch.node + 1);
            }
        }
    }
}
