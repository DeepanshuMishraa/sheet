//! glTF morph deltas are applied in mesh space before joint transforms.

use glam::{Mat4, Vec3};

use crate::decode::Vertex;

pub(crate) struct Skin {
    pub joints: Vec<(usize, Mat4)>,
}

impl Skin {
    fn palette(&self, worlds: &[Mat4]) -> Vec<Mat4> {
        self.joints
            .iter()
            .map(|&(index, inverse_bind)| worlds[index] * inverse_bind)
            .collect()
    }
}

pub(crate) struct InfluenceSet {
    pub joints: Vec<[u16; 4]>,
    pub weights: Vec<[f32; 4]>,
}

pub(crate) struct Binding {
    pub skin: usize,
    pub sets: Vec<InfluenceSet>,
}

pub(crate) struct Target {
    pub positions: Vec<Vec3>,
    pub normals: Vec<Vec3>,
}

pub(crate) struct Deform {
    /// The decoder expands triangle indices into vertices for the renderer.
    pub source_indices: Vec<u32>,
    pub targets: Vec<Target>,
    pub binding: Option<Binding>,
}

impl Deform {
    pub fn vertices(
        &self,
        rest: &[Vertex],
        weights: &[f32],
        worlds: &[Mat4],
        node: usize,
        skins: &[Option<Skin>],
    ) -> Vec<Vertex> {
        let palette = self
            .binding
            .as_ref()
            .and_then(|binding| skins[binding.skin].as_ref())
            .map(|skin| skin.palette(worlds));
        self.source_indices
            .iter()
            .zip(rest)
            .map(|(&index, &vertex)| {
                let index = index as usize;
                let mut position = Vec3::from(vertex.position);
                let mut normal = Vec3::from(vertex.normal);
                for (target, &weight) in self
                    .targets
                    .iter()
                    .zip(weights)
                    .filter(|&(_, &weight)| weight != 0.0)
                {
                    if let Some(delta) = target.positions.get(index) {
                        position += *delta * weight;
                    }
                    if let Some(delta) = target.normals.get(index) {
                        normal += *delta * weight;
                    }
                }
                if let (Some(binding), Some(palette)) = (&self.binding, &palette) {
                    let world = blend(binding, palette, index).unwrap_or(worlds[node]);
                    position = world.transform_point3(position);
                    let normal_matrix = world.inverse().transpose();
                    if normal_matrix.is_finite() {
                        normal = normal_matrix.transform_vector3(normal);
                    }
                }
                Vertex {
                    position: position.into(),
                    normal: normal.normalize_or_zero().into(),
                    ..vertex
                }
            })
            .collect()
    }
}

fn blend(binding: &Binding, palette: &[Mat4], index: usize) -> Option<Mat4> {
    let mut transform = Mat4::ZERO;
    let mut total = 0.0;
    for set in &binding.sets {
        for (&joint, &weight) in set.joints[index].iter().zip(&set.weights[index]) {
            if weight > 0.0
                && let Some(world) = palette.get(usize::from(joint))
            {
                transform += *world * weight;
                total += weight;
            }
        }
    }
    (total > 0.0).then(|| transform * total.recip())
}
