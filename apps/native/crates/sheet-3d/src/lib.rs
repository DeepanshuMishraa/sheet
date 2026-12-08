//! 3D assets painted into an ordinary canvas box.
#![forbid(unsafe_code)]

mod decode;
mod deform;
mod gpu;
mod sort;

use serde::{Deserialize, Serialize};
use sheet_model::{ElementNode, Node};

pub use decode::{Scene, SplatCloud, check_web_spz};
pub use gpu::Renderer;

pub const KIND: &str = "data-3d";
pub const SOURCE: &str = "data-3d-src";
pub const PARAMS: &str = "data-3d-params";

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Kind {
    Model,
    Splat,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Model => "model",
            Self::Splat => "splat",
        }
    }

    pub fn from_media(media: &str) -> Option<Self> {
        match media {
            "model/gltf-binary" | "model/gltf+json" => Some(Self::Model),
            "application/x-gaussian-splat" => Some(Self::Splat),
            _ => None,
        }
    }

    pub fn media_type(extension: &str) -> Option<&'static str> {
        match extension {
            "glb" => Some("model/gltf-binary"),
            "gltf" => Some("model/gltf+json"),
            "splat" | "ply" | "spz" => Some("application/x-gaussian-splat"),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Camera {
    pub orbit: [f32; 2],
    pub distance: f32,
    pub fov: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            orbit: [25.0, 15.0],
            distance: 3.5,
            fov: 35.0,
        }
    }
}

impl Camera {
    pub fn values(self) -> [f32; 4] {
        [self.orbit[0], self.orbit[1], self.distance, self.fov]
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Light {
    #[default]
    Studio,
    Soft,
    Dramatic,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Params {
    pub camera: Camera,
    pub light: Light,
    /// Revolutions per second.
    pub autorotate: f32,
    pub point_budget: usize,
    pub sh_degree: u8,
}

impl Default for Params {
    fn default() -> Self {
        Self {
            camera: Camera::default(),
            light: Light::Studio,
            autorotate: 0.0,
            point_budget: 2_000_000,
            sh_degree: 3,
        }
    }
}

impl Params {
    pub fn bound(mut self) -> Self {
        let number = |n: f32, fallback: f32, min: f32, max: f32| {
            if n.is_finite() {
                n.clamp(min, max)
            } else {
                fallback
            }
        };
        self.camera.orbit[0] = number(self.camera.orbit[0], 25.0, -360.0, 360.0);
        self.camera.orbit[1] = number(self.camera.orbit[1], 15.0, -89.0, 89.0);
        self.camera.distance = number(self.camera.distance, 3.5, 0.1, 100.0);
        self.camera.fov = number(self.camera.fov, 35.0, 10.0, 110.0);
        self.autorotate = number(self.autorotate, 0.0, -2.0, 2.0);
        self.point_budget = self.point_budget.clamp(1, 2_000_000);
        self.sh_degree = self.sh_degree.min(3);
        self
    }
}

#[derive(Clone, Debug)]
pub struct Asset {
    pub id: String,
    pub kind: Kind,
    pub params: Params,
}

impl Asset {
    pub fn apply_camera_css(&mut self, overrides: [Option<f32>; 4]) {
        if overrides.iter().any(Option::is_some) {
            let base = self.params.camera.values();
            let [yaw, pitch, distance, fov] =
                std::array::from_fn(|i| overrides[i].unwrap_or(base[i]));
            self.params.camera = Camera {
                orbit: [yaw, pitch],
                distance,
                fov,
            };
            self.params = self.params.clone().bound();
        }
    }

    pub fn of(node: Option<&Node>) -> Option<Self> {
        let node = node?.as_element()?;
        let kind = match node.attributes.get(KIND)?.as_str() {
            "model" => Kind::Model,
            "splat" => Kind::Splat,
            _ => return None,
        };
        let src = node.attributes.get(SOURCE)?;
        let id = src
            .strip_prefix("asset:")
            .or_else(|| src.rsplit_once("/asset/").map(|(_, id)| id))?;
        if id.is_empty()
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return None;
        }
        let params = node
            .attributes
            .get(PARAMS)
            .and_then(|s| serde_json::from_str::<Params>(s).ok())
            .unwrap_or_default()
            .bound();
        Some(Self {
            id: id.into(),
            kind,
            params,
        })
    }

    pub fn write(&self, node: &mut ElementNode) {
        node.attributes.insert(KIND.into(), self.kind.name().into());
        node.attributes
            .insert(SOURCE.into(), format!("/api/asset/{}", self.id));
        if let Ok(params) = serde_json::to_string(&self.params.clone().bound()) {
            node.attributes.insert(PARAMS.into(), params);
        }
    }
}

#[cfg(test)]
mod tests;
