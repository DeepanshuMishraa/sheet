use std::collections::HashMap;
use std::io::{Cursor, Read};
use std::ops::Range;
use std::sync::Arc;

use base64::Engine;
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Quat, Vec3, Vec4};
use gltf::animation::Interpolation;
use gltf::scene::Transform;

use crate::Kind;
use crate::deform::{Binding, Deform, InfluenceSet, Skin, Target};

const MAX_POINTS: usize = 4_000_000;
const MAX_VERTICES: usize = 3_000_000;
const MAX_DEFORM_VALUES: usize = 8_000_000;
const SH_DC: f32 = 0.282_094_8;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub color: [f32; 4],
    pub uv: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Splat {
    pub position: [f32; 3],
    pub scale: [f32; 3],
    pub rotation: [f32; 4],
    pub color: [f32; 4],
}

pub struct SplatCloud {
    pub points: Vec<Splat>,
    pub(crate) degree: u8,
    /// Each row stores one float scale and packed RGB bytes for each non-DC coefficient.
    pub(crate) harmonics: Vec<u32>,
}

impl SplatCloud {
    pub(crate) fn harmonic_stride(&self) -> usize {
        channel_count(self.degree) + usize::from(self.degree > 0)
    }
}

fn channel_count(degree: u8) -> usize {
    (usize::from(degree) + 1).pow(2) - 1
}

fn packed_rgb(rgb: [u8; 3]) -> u32 {
    u32::from_le_bytes([rgb[0], rgb[1], rgb[2], 0])
}

pub struct Primitive {
    pub range: Range<u32>,
    pub(crate) node: usize,
    pub texture: Option<Arc<image::RgbaImage>>,
    pub roughness: f32,
    pub metallic: f32,
    pub cutoff: f32,
    pub alpha: gltf::material::AlphaMode,
    pub(crate) deform: Option<Deform>,
}

pub struct Mesh {
    pub vertices: Vec<Vertex>,
    pub primitives: Vec<Primitive>,
    pub(crate) motion: Motion,
}

pub(crate) struct Motion {
    nodes: Vec<MeshNode>,
    normalization: Mat4,
    clip: Option<Clip>,
    skins: Vec<Option<Skin>>,
}

struct MeshNode {
    parent: Option<usize>,
    transform: Transform,
    weights: Vec<f32>,
}

pub(crate) struct MeshPose {
    pub worlds: Vec<Mat4>,
    weights: Vec<Vec<f32>>,
}

struct Clip {
    channels: Vec<Channel>,
    duration: f32,
}

struct Channel {
    node: usize,
    property: gltf::animation::Property,
    times: Vec<f32>,
    values: Vec<f32>,
    width: usize,
    interpolation: Interpolation,
}

pub enum Scene {
    Mesh(Mesh),
    Splats(SplatCloud),
}

impl Scene {
    pub fn read(kind: Kind, bytes: &[u8]) -> Result<Self, String> {
        match kind {
            Kind::Model => mesh(bytes).map(Self::Mesh),
            Kind::Splat => splats(bytes).map(Self::Splats),
        }
    }
}

fn mesh(bytes: &[u8]) -> Result<Mesh, String> {
    let gltf = gltf::Gltf::from_slice(bytes).map_err(|e| format!("Could not read glTF ({e})."))?;
    let mut buffers = Vec::new();
    for buffer in gltf.buffers() {
        let data = match buffer.source() {
            gltf::buffer::Source::Bin => gltf.blob.as_deref().map(std::borrow::Cow::Borrowed),
            gltf::buffer::Source::Uri(uri) => uri
                .strip_prefix("data:")
                .and_then(|data| data.split_once(";base64,"))
                .and_then(|(_, b64)| base64::engine::general_purpose::STANDARD.decode(b64).ok())
                .map(std::borrow::Cow::Owned),
        };
        let data = data.filter(|d| d.len() >= buffer.length()).ok_or(
            "The model has a missing buffer. Export it as a self-contained GLB and try again.",
        )?;
        buffers.push(data);
    }
    for view in gltf.views() {
        if buffers
            .get(view.buffer().index())
            .and_then(|data| {
                view.offset()
                    .checked_add(view.length())
                    .and_then(|end| data.get(view.offset()..end))
            })
            .is_none()
        {
            return Err("A glTF buffer view extends beyond its buffer.".into());
        }
    }
    for accessor in gltf.accessors() {
        if !(1..=MAX_VERTICES).contains(&accessor.count()) {
            return Err("A glTF accessor must contain between 1 and 3 million values.".into());
        }
        if let Some(view) = accessor.view() {
            let stride = view.stride().unwrap_or(accessor.size());
            let end = accessor
                .count()
                .saturating_sub(1)
                .checked_mul(stride)
                .and_then(|n| n.checked_add(accessor.offset()))
                .and_then(|n| n.checked_add(accessor.size()));
            if end.is_none_or(|end| end > view.length()) {
                return Err("A glTF accessor extends beyond its buffer view.".into());
            }
        }
        if let Some(sparse) = accessor.sparse() {
            let count = sparse.count();
            let indices = sparse.indices();
            let values = sparse.values();
            let fits = |offset: usize, width: usize, len: usize| {
                count.checked_mul(width).and_then(|size| offset.checked_add(size))
                    .is_some_and(|end| end <= len)
            };
            if count == 0 || count > accessor.count()
                || !fits(indices.offset(), indices.index_type().size(), indices.view().length())
                || !fits(values.offset(), accessor.size(), values.view().length())
            {
                return Err("A glTF sparse accessor extends beyond its buffer view or value count.".into());
            }
        }
    }
    let scene = gltf
        .default_scene()
        .or_else(|| gltf.scenes().next())
        .ok_or("This glTF has no scene.")?;
    let mut todo: Vec<_> = scene.nodes().map(|node| (node, None, 0)).collect();
    let mut vertices = Vec::new();
    let mut primitives = Vec::new();
    let mut textures = HashMap::new();
    let mut nodes = Vec::new();
    let mut indices = HashMap::new();
    let mut deform_values = 0;
    while let Some((node, parent, depth)) = todo.pop() {
        if depth > 256 || nodes.len() >= 100_000 {
            return Err("The glTF scene hierarchy is too large.".into());
        }
        if indices.insert(node.index(), nodes.len()).is_some() {
            return Err("The glTF scene has a node with more than one parent or a cycle.".into());
        }
        let node_index = nodes.len();
        let mesh = node.mesh();
        let weights = if let Some(mesh) = &mesh {
            let count = mesh
                .primitives()
                .next()
                .map_or(0, |primitive| primitive.morph_targets().count());
            if count > 64 {
                return Err("The model contains more than 64 morph targets on a mesh.".into());
            }
            let mut weights = vec![0.0; count];
            for (weight, &value) in weights.iter_mut().zip(
                node.weights()
                    .or_else(|| mesh.weights())
                    .unwrap_or_default(),
            ) {
                if value.is_finite() {
                    *weight = value;
                }
            }
            weights
        } else {
            Vec::new()
        };
        nodes.push(MeshNode {
            parent,
            transform: node.transform(),
            weights,
        });
        todo.extend(
            node.children()
                .map(|child| (child, Some(node_index), depth + 1)),
        );
        let Some(mesh) = mesh else { continue };
        for primitive in mesh.primitives() {
            use gltf::mesh::Mode;
            let mode = primitive.mode();
            if !matches!(
                mode,
                Mode::Triangles | Mode::TriangleStrip | Mode::TriangleFan
            ) {
                continue;
            }
            let reader = primitive.reader(|buf| buffers.get(buf.index()).map(|data| data.as_ref()));
            let Some(positions) = reader.read_positions() else {
                continue;
            };
            if positions.len() > MAX_VERTICES {
                return Err("The model exceeds Sheet's 3 million vertex limit.".into());
            }
            let p: Vec<_> = positions.map(Vec3::from).collect();
            let mut deform = read_deform(
                node.skin(),
                &primitive,
                &reader,
                p.len(),
                &mut deform_values,
            )?;
            let normals: Vec<_> = reader
                .read_normals()
                .into_iter()
                .flatten()
                .take(p.len())
                .map(|n| Vec3::from(n).normalize_or_zero())
                .collect();
            let colors: Vec<_> = reader
                .read_colors(0)
                .into_iter()
                .flat_map(|c| c.into_rgba_f32())
                .take(p.len())
                .collect();
            let count = primitive.indices().map_or(p.len(), |a| a.count());
            if count > MAX_VERTICES {
                return Err("The model exceeds Sheet's 3 million index limit.".into());
            }
            let indices: Vec<_> = reader
                .read_indices()
                .map_or_else(|| (0..p.len() as u32).collect(), |i| i.into_u32().collect());
            let material = primitive.material();
            let pbr = material.pbr_metallic_roughness();
            let color = pbr.base_color_factor();
            let mut texture = None;
            let mut uvs = Vec::new();
            if let Some(base) = pbr.base_color_texture()
                && let Some(uv) = reader.read_tex_coords(base.tex_coord())
            {
                let source = base.texture().source();
                if !textures.contains_key(&source.index()) && textures.len() >= 16 {
                    return Err("The model contains more than 16 base-color textures.".into());
                }
                texture = textures
                    .entry(source.index())
                    .or_insert_with(|| decode_texture(source.source(), &buffers).map(Arc::new))
                    .clone();
                uvs = uv.into_f32().take(p.len()).collect();
            }
            let alpha = material.alpha_mode();
            let cutoff = if alpha == gltf::material::AlphaMode::Mask {
                material.alpha_cutoff().unwrap_or(0.5)
            } else {
                0.0
            };
            let start = vertices.len() as u32;
            let mut push = |indices: [u32; 3]| -> Result<(), String> {
                if vertices.len() + 3 > MAX_VERTICES {
                    return Err("The model exceeds Sheet's 1 million triangle limit.".into());
                }
                let [a, b, c] = indices.map(|i| p.get(i as usize).copied());
                let (Some(a), Some(b), Some(c)) = (a, b, c) else {
                    return Err("A glTF triangle refers to a missing vertex.".into());
                };
                let face = (b - a).cross(c - a).normalize_or_zero();
                for (i, pos) in indices.into_iter().zip([a, b, c]) {
                    if let Some(deform) = &mut deform {
                        deform.source_indices.push(i);
                    }
                    let i = i as usize;
                    let ink = colors.get(i).copied().unwrap_or([1.0; 4]);
                    vertices.push(Vertex {
                        position: pos.into(),
                        normal: normals.get(i).copied().unwrap_or(face).into(),
                        color: std::array::from_fn(|k| (ink[k] * color[k]).clamp(0.0, 1.0)),
                        uv: uvs.get(i).copied().unwrap_or([0.0; 2]),
                    });
                }
                Ok(())
            };
            match mode {
                Mode::Triangles => {
                    for t in indices.as_chunks::<3>().0 {
                        push(*t)?;
                    }
                }
                Mode::TriangleStrip => {
                    for (i, t) in indices.windows(3).enumerate() {
                        push(if i % 2 == 0 {
                            [t[0], t[1], t[2]]
                        } else {
                            [t[1], t[0], t[2]]
                        })?;
                    }
                }
                Mode::TriangleFan => {
                    for t in indices.get(1..).unwrap_or_default().windows(2) {
                        push([indices[0], t[0], t[1]])?;
                    }
                }
                _ => {}
            }
            let end = vertices.len() as u32;
            if end > start {
                primitives.push(Primitive {
                    range: start..end,
                    node: node_index,
                    texture,
                    roughness: pbr.roughness_factor(),
                    metallic: pbr.metallic_factor(),
                    cutoff,
                    alpha,
                    deform,
                });
            }
        }
    }
    if vertices.is_empty() || vertices.iter().any(|v| !Vec3::from(v.position).is_finite()) {
        return Err("The glTF contains no renderable triangle geometry.".into());
    }
    let mut skins: Vec<Option<Skin>> = gltf.skins().map(|_| None).collect();
    for skin in gltf.skins() {
        let index = skin.index();
        if primitives.iter().any(|p| {
            p.deform
                .as_ref()
                .and_then(|d| d.binding.as_ref())
                .is_some_and(|b| b.skin == index)
        }) {
            skins[index] = Some(read_skin(skin, &buffers, &indices)?);
        }
    }
    let mut motion = Motion {
        nodes,
        normalization: Mat4::IDENTITY,
        clip: None,
        skins,
    };
    let pose = motion.pose(0.0);
    let mut low = Vec3::splat(f32::INFINITY);
    let mut high = Vec3::splat(f32::NEG_INFINITY);
    for p in &primitives {
        let rest = &vertices[p.range.start as usize..p.range.end as usize];
        let posed = p
            .deform
            .as_ref()
            .map(|deform| motion.deform(&pose, p.node, deform, rest));
        let world = pose.worlds[motion.render_node(p.node, p.deform.as_ref())];
        for v in posed.as_deref().unwrap_or(rest) {
            let position = world.transform_point3(Vec3::from(v.position));
            if !position.is_finite() {
                return Err("A model transform contains non-finite coordinates.".into());
            }
            low = low.min(position);
            high = high.max(position);
        }
    }
    if !low.is_finite() || !high.is_finite() {
        return Err("A model transform contains non-finite coordinates.".into());
    }
    let center = low * 0.5 + high * 0.5;
    let scale = (high * 0.5 - low * 0.5).max_element().max(0.000_001);
    motion.normalization =
        Mat4::from_scale(Vec3::splat(scale.recip())) * Mat4::from_translation(-center);
    motion.clip = gltf
        .animations()
        .find_map(|animation| read_clip(animation, &buffers, &indices, &motion.nodes));
    Ok(Mesh {
        vertices,
        primitives,
        motion,
    })
}

fn read_deform<'a, 's, F>(
    skin: Option<gltf::Skin<'a>>,
    primitive: &gltf::Primitive<'a>,
    reader: &gltf::mesh::Reader<'a, 's, F>,
    count: usize,
    used: &mut usize,
) -> Result<Option<Deform>, String>
where
    F: Clone + Fn(gltf::Buffer<'a>) -> Option<&'s [u8]>,
{
    let charge = |used: &mut usize, n: usize| {
        *used = used.saturating_add(n);
        if *used > MAX_DEFORM_VALUES {
            Err("The model exceeds Sheet's morph and joint influence limits.".to_owned())
        } else {
            Ok(())
        }
    };
    let mut targets = Vec::new();
    for (position, normal, _) in reader.read_morph_targets() {
        charge(
            used,
            position.as_ref().map_or(0, ExactSizeIterator::len)
                + normal.as_ref().map_or(0, ExactSizeIterator::len),
        )?;
        let read = |data: Option<gltf::accessor::Iter<'s, [f32; 3]>>| -> Result<Vec<Vec3>, String> {
            let values: Vec<_> = data.into_iter().flatten().map(Vec3::from).collect();
            if (!values.is_empty() && values.len() != count)
                || values.iter().any(|value| !value.is_finite())
            {
                return Err("A morph target contains invalid vertex displacements.".into());
            }
            Ok(values)
        };
        targets.push(Target {
            positions: read(position)?,
            normals: read(normal)?,
        });
    }
    let mut binding = None;
    if let Some(skin) = skin {
        let mut sets = Vec::new();
        for (semantic, _) in primitive.attributes() {
            let gltf::Semantic::Joints(set) = semantic else {
                continue;
            };
            charge(used, count.saturating_mul(2))?;
            let Some(joints) = reader.read_joints(set) else {
                return Err("A glTF skin has unreadable joint indices.".into());
            };
            let Some(weights) = reader.read_weights(set) else {
                return Err("A glTF skin is missing weights for its joints.".into());
            };
            let joints: Vec<[u16; 4]> = joints.into_u16().collect();
            let weights: Vec<[f32; 4]> = weights.into_f32().collect();
            if joints.len() != count
                || weights.len() != count
                || weights.iter().flatten().any(|n| !n.is_finite() || *n < 0.0)
            {
                return Err("A glTF skin contains invalid vertex weights.".into());
            }
            sets.push(InfluenceSet { joints, weights });
        }
        if !sets.is_empty() {
            binding = Some(Binding {
                skin: skin.index(),
                sets,
            });
        }
    }
    Ok(
        (!targets.is_empty() || binding.is_some()).then_some(Deform {
            source_indices: Vec::new(),
            targets,
            binding,
        }),
    )
}

fn read_skin(
    skin: gltf::Skin<'_>,
    buffers: &[std::borrow::Cow<'_, [u8]>],
    indices: &HashMap<usize, usize>,
) -> Result<Skin, String> {
    let reader = skin.reader(|buffer| buffers.get(buffer.index()).map(|data| data.as_ref()));
    let joints = skin.joints();
    let matrices: Vec<_> = match reader.read_inverse_bind_matrices() {
        Some(values) => values
            .map(|matrix| Mat4::from_cols_array_2d(&matrix))
            .collect(),
        None if skin.inverse_bind_matrices().is_none() => vec![Mat4::IDENTITY; joints.len()],
        None => return Err("The glTF inverse bind matrices could not be read.".into()),
    };
    if matrices.len() != joints.len() || matrices.iter().any(|matrix| !matrix.is_finite()) {
        return Err("The glTF skin's inverse bind matrices don't match its joints.".into());
    }
    let joints = joints
        .zip(matrices)
        .map(|(node, matrix)| {
            indices
                .get(&node.index())
                .map(|&index| (index, matrix))
                .ok_or("A glTF joint is outside the selected scene.")
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Skin { joints })
}

impl Motion {
    pub(crate) fn animated(&self) -> bool {
        self.clip.as_ref().is_some_and(|clip| {
            clip.duration > 0.0 && clip.channels.iter().any(|channel| channel.times.len() > 1)
        })
    }

    pub(crate) fn render_node(&self, node: usize, deform: Option<&Deform>) -> usize {
        if deform.is_some_and(|deform| deform.binding.is_some()) {
            self.nodes.len()
        } else {
            node
        }
    }

    pub(crate) fn deform(
        &self,
        pose: &MeshPose,
        node: usize,
        deform: &Deform,
        rest: &[Vertex],
    ) -> Vec<Vertex> {
        deform.vertices(rest, &pose.weights[node], &pose.worlds, node, &self.skins)
    }

    pub(crate) fn pose(&self, time: f32) -> MeshPose {
        let mut locals: Vec<_> = self
            .nodes
            .iter()
            .map(|node| node.transform.clone())
            .collect();
        let mut weights: Vec<_> = self.nodes.iter().map(|node| node.weights.clone()).collect();
        if let Some(clip) = &self.clip {
            let time = if clip.duration > 0.0 && time.is_finite() {
                time.rem_euclid(clip.duration)
            } else {
                0.0
            };
            for channel in &clip.channels {
                if channel.property == gltf::animation::Property::MorphTargetWeights {
                    channel.sample(time, &mut weights[channel.node]);
                    continue;
                }
                let Transform::Decomposed {
                    translation,
                    rotation,
                    scale,
                } = &mut locals[channel.node]
                else {
                    continue;
                };
                match channel.property {
                    gltf::animation::Property::Translation => channel.sample(time, translation),
                    gltf::animation::Property::Rotation => {
                        channel.sample(time, rotation);
                        *rotation = unit_rotation(Vec4::from_array(*rotation)).to_array()
                    }
                    gltf::animation::Property::Scale => channel.sample(time, scale),
                    gltf::animation::Property::MorphTargetWeights => {}
                }
            }
        }
        let mut transforms = Vec::with_capacity(locals.len());
        for (node, local) in self.nodes.iter().zip(locals) {
            let parent = node
                .parent
                .map_or(self.normalization, |index| transforms[index]);
            transforms.push(parent * Mat4::from_cols_array_2d(&local.matrix()));
        }
        transforms.push(Mat4::IDENTITY);
        MeshPose {
            worlds: transforms,
            weights,
        }
    }
}

fn unit_rotation(value: Vec4) -> Quat {
    let q = value.normalize_or_zero();
    if q == Vec4::ZERO {
        Quat::IDENTITY
    } else {
        Quat::from_array(q.to_array())
    }
}

impl Channel {
    fn sample(&self, time: f32, output: &mut [f32]) {
        let after = self.times.partition_point(|key| *key <= time);
        let from = after.saturating_sub(1);
        let cubic = self.interpolation == Interpolation::CubicSpline;
        let key = |index: usize| &self.values[index * self.width..(index + 1) * self.width];
        let value = |index| key(if cubic { index * 3 + 1 } else { index });
        let a = value(from);
        if after == 0 || after == self.times.len() || self.interpolation == Interpolation::Step {
            output.copy_from_slice(a);
            return;
        }
        let b = value(after);
        let dt = self.times[after] - self.times[from];
        let t = (time - self.times[from]) / dt;
        if cubic {
            let out = key(from * 3 + 2);
            let into = key(after * 3);
            let t2 = t * t;
            let t3 = t2 * t;
            for (i, value) in output.iter_mut().enumerate() {
                let sample = a[i] * (2.0 * t3 - 3.0 * t2 + 1.0)
                    + out[i] * (dt * (t3 - 2.0 * t2 + t))
                    + b[i] * (-2.0 * t3 + 3.0 * t2)
                    + into[i] * (dt * (t3 - t2));
                if sample.is_finite() {
                    *value = sample;
                }
            }
        } else if self.property == gltf::animation::Property::Rotation {
            let a = unit_rotation(Vec4::from_slice(a));
            let b = unit_rotation(Vec4::from_slice(b));
            output.copy_from_slice(&a.slerp(b, t).to_array());
        } else {
            for (i, value) in output.iter_mut().enumerate() {
                *value = a[i] * (1.0 - t) + b[i] * t;
            }
        }
    }
}

fn read_clip(
    animation: gltf::Animation<'_>,
    buffers: &[std::borrow::Cow<'_, [u8]>],
    indices: &HashMap<usize, usize>,
    nodes: &[MeshNode],
) -> Option<Clip> {
    use gltf::animation::util::ReadOutputs;
    let mut channels = Vec::new();
    let mut duration = 0.0_f32;
    let mut remaining = MAX_VERTICES;
    for channel in animation.channels() {
        let target = channel.target();
        let Some(&node) = indices.get(&target.node().index()) else {
            continue;
        };
        use gltf::animation::Property;
        let property = target.property();
        let width = match property {
            Property::MorphTargetWeights => nodes[node].weights.len(),
            Property::Rotation => 4,
            _ => 3,
        };
        if width == 0
            || (property != Property::MorphTargetWeights
                && !matches!(nodes[node].transform, Transform::Decomposed { .. }))
        {
            continue;
        }
        let sampler = channel.sampler();
        let factor = if sampler.interpolation() == Interpolation::CubicSpline {
            3
        } else {
            1
        };
        let count = sampler.input().count();
        let key_count = count * factor;
        let expected = key_count * width;
        let entries = if property == Property::MorphTargetWeights {
            expected
        } else {
            key_count
        };
        if count == 0 || expected > remaining || sampler.output().count() != entries {
            continue;
        }
        let reader = channel.reader(|buffer| buffers.get(buffer.index()).map(|data| data.as_ref()));
        let Some(times) = reader.read_inputs().map(|input| input.collect::<Vec<_>>()) else {
            continue;
        };
        if times.len() != count
            || times.iter().any(|time| !time.is_finite() || *time < 0.0)
            || times.windows(2).any(|pair| pair[0] >= pair[1])
        {
            continue;
        }
        let values: Vec<_> = match reader.read_outputs() {
            Some(ReadOutputs::Translations(values) | ReadOutputs::Scales(values)) => {
                values.flatten().collect()
            }
            Some(ReadOutputs::Rotations(values)) => values.into_f32().flatten().collect(),
            Some(ReadOutputs::MorphTargetWeights(values)) => values.into_f32().collect(),
            _ => continue,
        };
        if values.len() != expected || values.iter().any(|value| !value.is_finite()) {
            continue;
        }
        remaining -= expected;
        duration = duration.max(times[count - 1]);
        channels.push(Channel {
            node,
            property,
            times,
            values,
            width,
            interpolation: sampler.interpolation(),
        });
    }
    (!channels.is_empty()).then_some(Clip { channels, duration })
}

fn decode_texture(
    source: gltf::image::Source<'_>,
    buffers: &[std::borrow::Cow<'_, [u8]>],
) -> Option<image::RgbaImage> {
    let data = match source {
        gltf::image::Source::View { view, .. } => {
            let data = buffers
                .get(view.buffer().index())?
                .get(view.offset()..view.offset().checked_add(view.length())?)?;
            std::borrow::Cow::Borrowed(data)
        }
        gltf::image::Source::Uri { uri, .. } => {
            let (_, data) = uri.strip_prefix("data:")?.split_once(";base64,")?;
            std::borrow::Cow::Owned(
                base64::engine::general_purpose::STANDARD
                    .decode(data)
                    .ok()?,
            )
        }
    };
    let mut reader = image::ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .ok()?;
    let mut limit = image::Limits::default();
    limit.max_image_width = Some(8192);
    limit.max_image_height = Some(8192);
    limit.max_alloc = Some(192 * 1024 * 1024);
    reader.limits(limit);
    let image = reader.decode().ok()?;
    let image = if image.width().max(image.height()) > 2048 {
        image.thumbnail(2048, 2048)
    } else {
        image
    };
    Some(image.into_rgba8())
}

fn bounds(positions: impl IntoIterator<Item = [f32; 3]>) -> (Vec3, f32) {
    let (lo, hi) = positions.into_iter().map(Vec3::from).fold(
        (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
        |(lo, hi), p| (lo.min(p), hi.max(p)),
    );
    (
        (lo * 0.5 + hi * 0.5),
        (hi * 0.5 - lo * 0.5).max_element().max(0.000_001),
    )
}

fn splats(bytes: &[u8]) -> Result<SplatCloud, String> {
    let mut cloud = if bytes.starts_with(b"ply\n") || bytes.starts_with(b"ply\r\n") {
        ply(bytes)?
    } else if bytes.starts_with(&[0x1f, 0x8b]) {
        spz(bytes)?
    } else if bytes.starts_with(b"NGSP") {
        spz_v4(bytes)?
    } else {
        if bytes.len() % 32 != 0 || bytes.len() / 32 > MAX_POINTS {
            return Err("Expected a PLY, SPZ, or a .splat file with 32 bytes per point.".into());
        }
        let unit = |v: u8| f32::from(v) / 255.0;
        let rotation = |v: u8| (f32::from(v) - 128.0) / 128.0;
        let points = bytes
            .as_chunks::<32>()
            .0
            .iter()
            .map(|row| Splat {
                position: std::array::from_fn(|i| float(row, i * 4)),
                scale: std::array::from_fn(|i| float(row, i * 4 + 12)),
                rotation: [
                    rotation(row[29]),
                    rotation(row[30]),
                    rotation(row[31]),
                    rotation(row[28]),
                ],
                color: std::array::from_fn(|i| unit(row[24 + i])),
            })
            .collect();
        SplatCloud {
            points,
            degree: 0,
            harmonics: Vec::new(),
        }
    };
    let stride = cloud.harmonic_stride();
    let (mut from, mut to) = (0, 0);
    cloud.points.retain(|p| {
        let keep = Vec3::from(p.position).is_finite()
            && Vec3::from(p.scale).is_finite()
            && p.color.iter().all(|v| v.is_finite())
            && p.color[3] > 0.0;
        if keep {
            if to != from && stride != 0 {
                cloud
                    .harmonics
                    .copy_within(from * stride..(from + 1) * stride, to * stride);
            }
            to += 1;
        }
        from += 1;
        keep
    });
    cloud.harmonics.truncate(to * stride);
    let points = &mut cloud.points;
    if points.is_empty() {
        return Err("The asset contains no visible splats.".into());
    }
    let (center, radius) = bounds(points.iter().map(|p| p.position));
    for p in points {
        p.position = ((Vec3::from(p.position) - center) / radius).into();
        p.scale = (Vec3::from(p.scale) / radius)
            .clamp(Vec3::splat(0.0001), Vec3::splat(2.0))
            .into();
        let q = Quat::from_array(p.rotation);
        p.rotation = if q.is_finite() && q.length_squared() > 0.0001 {
            q.normalize().to_array()
        } else {
            Quat::IDENTITY.to_array()
        };
    }
    Ok(cloud)
}

fn float(data: &[u8], offset: usize) -> f32 {
    f32::from_le_bytes([
        data[offset],
        data[offset + 1],
        data[offset + 2],
        data[offset + 3],
    ])
}

fn ply(bytes: &[u8]) -> Result<SplatCloud, String> {
    let mut lines = bytes.split_inclusive(|&b| b == b'\n');
    let mut at = 0;
    let mut count = 0;
    let mut columns = Vec::new();
    let mut stride = 0;
    let mut binary = false;
    let mut ascii = false;
    let mut vertices = false;
    let mut preceding_data = false;
    let mut end = false;
    for line in &mut lines {
        at += line.len();
        if at > 65_536 {
            return Err("The PLY header is too large.".into());
        }
        let line = std::str::from_utf8(line).map_err(|_| "Invalid PLY header.")?;
        let words: Vec<_> = line.split_whitespace().collect();
        match words.as_slice() {
            ["format", "binary_little_endian", _] => binary = true,
            ["format", "ascii", _] => ascii = true,
            ["element", "vertex", n] => {
                if preceding_data || count > 0 {
                    return Err("Export the PLY with vertices as its first nonempty element.".into());
                }
                count = n.parse().map_err(|_| "Invalid PLY vertex count.")?;
                vertices = true;
            }
            ["element", _, n] => {
                let entries = n.parse::<usize>().map_err(|_| "Invalid PLY element count.")?;
                preceding_data |= count == 0 && entries > 0;
                vertices = false;
            }
            ["property", kind, name] if vertices => {
                let width = match *kind {
                    "float" | "float32" => 4,
                    "uchar" | "uint8" => 1,
                    _ => return Err("Use a PLY with float or byte vertex properties.".into()),
                };
                columns.push((*name, stride, width));
                stride += width;
            }
            ["property", ..] if vertices => return Err("PLY vertex lists are unsupported.".into()),
            ["end_header"] => {
                end = true;
                break;
            }
            _ => {}
        }
    }
    if !end || !(binary || ascii) || stride == 0 || count == 0 || count > MAX_POINTS {
        return Err("Expected ASCII or little-endian PLY with up to 4 million vertices.".into());
    }
    let names = [
        "x", "y", "z", "scale_0", "scale_1", "scale_2", "rot_0", "rot_1", "rot_2", "rot_3",
        "opacity", "f_dc_0", "f_dc_1", "f_dc_2", "red", "green", "blue",
    ];
    let indices = names.map(|name| columns.iter().position(|&(n, ..)| n == name));
    if indices[..3].iter().any(Option::is_none) {
        return Err("PLY is missing x, y, or z.".into());
    }
    let rest: Vec<_> = (0..72)
        .map_while(|i| {
            let name = format!("f_rest_{i}");
            columns.iter().position(|&(column, ..)| column == name)
        })
        .collect();
    let source_degree = (1..=4)
        .find(|&degree| channel_count(degree) * 3 == rest.len())
        .unwrap_or(0);
    let source_count = channel_count(source_degree);
    let mut cloud = SplatCloud {
        points: Vec::with_capacity(count),
        degree: source_degree.min(3),
        harmonics: Vec::new(),
    };
    let retained = channel_count(cloud.degree);
    let mut point = |read: &dyn Fn(usize, usize, usize) -> Option<f32>| {
        let read_column = |c: usize| {
            let (_, offset, width) = columns[c];
            read(c, offset, width)
        };
        let get = |i: usize, default| indices[i].and_then(read_column).unwrap_or(default);
        if retained > 0 {
            let mut coefficients = [[0.0_f32; 3]; 15];
            for (i, rgb) in coefficients[..retained].iter_mut().enumerate() {
                for (c, value) in rgb.iter_mut().enumerate() {
                    *value = read_column(rest[c * source_count + i])
                        .filter(|v| v.is_finite())
                        .unwrap_or(0.0);
                }
            }
            let scale = coefficients[..retained]
                .iter()
                .flatten()
                .map(|n| n.abs())
                .fold(0.0_f32, f32::max)
                .max(0.000_001)
                / 127.0;
            cloud.harmonics.push(scale.to_bits());
            cloud
                .harmonics
                .extend(coefficients[..retained].iter().map(|rgb| {
                    packed_rgb(
                        rgb.map(|value| ((value / scale).round() + 128.0).clamp(1.0, 255.0) as u8),
                    )
                }));
        }
        cloud.points.push(Splat {
            position: std::array::from_fn(|i| get(i, 0.0)),
            scale: std::array::from_fn(|i| get(i + 3, -4.6).exp()),
            rotation: [get(7, 0.0), get(8, 0.0), get(9, 0.0), get(6, 1.0)],
            color: [
                0.5 + SH_DC * get(11, (get(14, 180.0) / 255.0 - 0.5) / SH_DC),
                0.5 + SH_DC * get(12, (get(15, 180.0) / 255.0 - 0.5) / SH_DC),
                0.5 + SH_DC * get(13, (get(16, 180.0) / 255.0 - 0.5) / SH_DC),
                1.0 / (1.0 + (-get(10, 8.0)).exp()),
            ],
        });
    };
    let body = &bytes[at..];
    if binary {
        let stride_bytes = count.checked_mul(stride).ok_or("PLY length overflow.")?;
        let body = body
            .get(..stride_bytes)
            .ok_or("The PLY vertex list ended early.")?;
        for row in body.chunks_exact(stride) {
            point(&|_, off, width| {
                Some(if width == 4 {
                    float(row, off)
                } else {
                    f32::from(row[off])
                })
            });
        }
        return Ok(cloud);
    }
    let text = std::str::from_utf8(body).map_err(|_| "Invalid ASCII PLY.")?;
    let mut row = Vec::with_capacity(columns.len());
    for line in text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .take(count)
    {
        row.clear();
        for item in line.split_whitespace().take(columns.len()) {
            row.push(
                item.parse::<f32>()
                    .map_err(|_| "Invalid ASCII PLY vertex.")?,
            );
        }
        if row.len() != columns.len() {
            return Err("An ASCII PLY vertex is missing fields.".into());
        }
        point(&|c, _, _| row.get(c).copied());
    }
    if cloud.points.len() != count {
        return Err("The PLY vertex list ended early.".into());
    }
    Ok(cloud)
}

pub fn check_web_spz(mut source: impl Read) -> Result<(), String> {
    let mut magic = [0; 4];
    source.read_exact(&mut magic).map_err(|_| "Truncated SPZ header.")?;
    let mut header = [0; 16];
    if &magic == b"NGSP" {
        header[..4].copy_from_slice(&magic);
        source.read_exact(&mut header[4..]).map_err(|_| "Truncated SPZ header.")?;
    } else {
        flate2::read::GzDecoder::new(std::io::Cursor::new(magic).chain(source))
            .read_exact(&mut header).map_err(|_| "Truncated SPZ header.")?;
    }
    if &header[..4] != b"NGSP" {
        return Err("The file does not have a valid SPZ header.".into());
    }
    if header[12] > 3 {
        return Err("Browser export supports SPZ up to harmonic degree 3. Convert this splat or export a PNG.".into());
    }
    Ok(())
}

fn spz(bytes: &[u8]) -> Result<SplatCloud, String> {
    // Legacy SPZ versions 2 and 3 contain separate gzip-compressed attribute arrays.
    let mut input = flate2::read::GzDecoder::new(bytes);
    let mut header = [0u8; 16];
    input
        .read_exact(&mut header)
        .map_err(|_| "Truncated SPZ header.")?;
    let word = |off: usize| {
        u32::from_le_bytes([
            header[off],
            header[off + 1],
            header[off + 2],
            header[off + 3],
        ])
    };
    let count = word(8) as usize;
    let version = word(4);
    if &header[0..4] != b"NGSP"
        || !matches!(version, 2 | 3)
        || count == 0
        || count > MAX_POINTS
        || header[12] > 4
        || header[13] > 24
    {
        return Err("Expected legacy SPZ v2 or v3 with up to 4 million points.".into());
    }
    let rot_width = if version == 2 { 3 } else { 4 };
    let mut data = vec![0; count * (16 + rot_width + channel_count(header[12]) * 3)];
    input
        .read_exact(&mut data)
        .map_err(|_| "Truncated SPZ point data.")?;
    Ok(unpack_spz(count, header[12], header[13], rot_width, &data))
}

fn spz_v4(bytes: &[u8]) -> Result<SplatCloud, String> {
    let header = bytes.get(..32).ok_or("Truncated SPZ header.")?;
    let word = |off| {
        u32::from_le_bytes([
            header[off],
            header[off + 1],
            header[off + 2],
            header[off + 3],
        ])
    };
    let (version, count, table, streams) = (
        word(4),
        word(8) as usize,
        word(16) as usize,
        header[15] as usize,
    );
    let degree = usize::from(header[12]);
    if version != 4
        || count == 0
        || count > MAX_POINTS
        || degree > 4
        || header[13] > 24
        || table < 32
        || streams != if degree == 0 { 5 } else { 6 }
    {
        return Err("Invalid SPZ v4 header.".into());
    }
    let table_end = table
        .checked_add(streams * 16)
        .ok_or("Invalid SPZ stream table.")?;
    let toc = bytes
        .get(table..table_end)
        .ok_or("Truncated SPZ stream table.")?;
    let mut at = table_end;
    let widths = [9, 1, 3, 3, 4, ((degree + 1).pow(2) - 1) * 3];
    let mut data = Vec::with_capacity(count * (20 + widths[5]));
    for (index, row) in toc.as_chunks::<16>().0.iter().enumerate() {
        let (compressed, uncompressed) = row.as_chunks::<8>().0.split_at(1);
        let compressed = usize::try_from(u64::from_le_bytes(compressed[0]))
            .map_err(|_| "Invalid SPZ stream size.")?;
        let expected = widths[index] * count;
        if u64::from_le_bytes(uncompressed[0]) != expected as u64 {
            return Err("Invalid SPZ stream length.".into());
        }
        let end = at
            .checked_add(compressed)
            .ok_or("Invalid SPZ stream length.")?;
        let chunk = bytes.get(at..end).ok_or("Truncated SPZ stream.")?;
        let mut decoder = zstd::stream::read::Decoder::new(chunk)
            .map_err(|e| format!("Invalid SPZ compression ({e})."))?;
        decoder
            .window_log_max(27)
            .map_err(|e| format!("Invalid SPZ window ({e})."))?;
        let start = data.len();
        data.resize(start + expected, 0);
        decoder
            .read_exact(&mut data[start..])
            .map_err(|_| "Truncated SPZ attribute data.")?;
        at = end;
    }
    if at != bytes.len() {
        return Err("Unexpected data after the SPZ streams.".into());
    }
    Ok(unpack_spz(count, header[12], header[13], 4, &data))
}

fn unpack_spz(
    count: usize,
    degree: u8,
    fractional_bits: u8,
    rot_width: usize,
    data: &[u8],
) -> SplatCloud {
    let scale = (1u32 << fractional_bits) as f32;
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let position = std::array::from_fn(|k| {
            let at = i * 9 + k * 3;
            i32::from_le_bytes([0, data[at], data[at + 1], data[at + 2]]) as f32 / (256.0 * scale)
        });
        let r = count * 16 + i * rot_width;
        let rotation = if rot_width == 3 {
            let [x, y, z] = std::array::from_fn(|j| f32::from(data[r + j]) / 127.5 - 1.0);
            [x, y, z, (1.0 - x * x - y * y - z * z).max(0.0).sqrt()]
        } else {
            let packed = u32::from_le_bytes([data[r], data[r + 1], data[r + 2], data[r + 3]]);
            let largest = (packed >> 30) as usize;
            let mut value = [0.0; 4];
            let mut shift = 0;
            for k in (0..4).rev().filter(|&k| k != largest) {
                let component = (packed >> shift) & 1023;
                let sign = if component & 512 == 0 { 1.0 } else { -1.0 };
                value[k] =
                    sign * (component & 511) as f32 * std::f32::consts::FRAC_1_SQRT_2 / 511.0;
                shift += 10;
            }
            value[largest] = (1.0 - value.iter().map(|v| v * v).sum::<f32>())
                .max(0.0)
                .sqrt();
            value
        };
        out.push(Splat {
            position,
            scale: std::array::from_fn(|k| {
                (f32::from(data[count * 13 + i * 3 + k]) / 16.0 - 10.0).exp()
            }),
            rotation,
            color: std::array::from_fn(|k| {
                if k == 3 {
                    f32::from(data[count * 9 + i]) / 255.0
                } else {
                    0.5 + SH_DC * (f32::from(data[count * 10 + i * 3 + k]) / 255.0 - 0.5) / 0.15
                }
            }),
        });
    }
    let mut cloud = SplatCloud {
        points: out,
        degree: degree.min(3),
        harmonics: Vec::new(),
    };
    if degree > 0 {
        let row_bytes = channel_count(degree) * 3;
        let retained_bytes = channel_count(cloud.degree) * 3;
        let rows = &data[count * (16 + rot_width)..];
        cloud.harmonics.reserve(count * cloud.harmonic_stride());
        for row in rows.chunks_exact(row_bytes) {
            cloud.harmonics.push((1.0_f32 / 128.0).to_bits());
            cloud.harmonics.extend(
                row[..retained_bytes]
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .copied()
                    .map(packed_rgb),
            );
        }
    }
    cloud
}
