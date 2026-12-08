use crate::color::{Rgba, parse_color};

/// A backdrop material resolved from authored CSS custom properties.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Material {
    pub clear: bool,
    pub frost: f32,
    pub refraction: f32,
    pub depth: f32,
    pub tint: Rgba,
    pub rim: f32,
    pub shadow: f32,
}

impl Material {
    pub fn swiftui(self, radius: f32, capsule: bool) -> String {
        let mode = if self.clear { "clear" } else { "regular" };
        let tint = self.tint;
        let shape = if capsule {
            ".capsule".into()
        } else {
            format!(".rect(cornerRadius: {:.1})", radius.max(0.0))
        };
        format!(
            ".glassEffect(.{mode}.tint(Color(red: {:.3}, green: {:.3}, blue: {:.3}).opacity({:.3})).interactive(), in: {shape})",
            tint.r, tint.g, tint.b, tint.a
        )
    }

    pub(crate) fn from_css(
        mode: &str,
        current: Rgba,
        value: impl Fn(&str) -> Option<String>,
    ) -> Option<Self> {
        let (frost, tint_alpha) = match mode.trim() {
            "regular" => (0.35, 0.18),
            "clear" => (0.0, 0.06),
            _ => return None,
        };
        let number = |key, default: f32, max: f32| {
            value(key)
                .and_then(|s| s.trim().parse::<f32>().ok())
                .filter(|n| n.is_finite())
                .unwrap_or(default)
                .clamp(0.0, max)
        };
        let depth = value("--glass-depth")
            .and_then(|s| {
                s.trim()
                    .strip_suffix("px")
                    .unwrap_or(s.trim())
                    .parse::<f32>()
                    .ok()
            })
            .filter(|n| n.is_finite())
            .unwrap_or(12.0)
            .clamp(0.0, 80.0);
        Some(Self {
            clear: mode.trim() == "clear",
            frost: number("--glass-frost", frost, 1.0),
            refraction: number("--glass-refraction", 0.6, 1.0),
            depth,
            tint: value("--glass-tint")
                .and_then(|v| parse_color(&v))
                .map(|c| c.resolve(current))
                .unwrap_or(Rgba::WHITE.with_alpha(tint_alpha)),
            rim: number("--glass-rim", 0.5, 1.0),
            shadow: number("--glass-shadow", 0.4, 1.0),
        })
    }

    /// The material a set of authored glass properties (`--glass`, `--glass-frost`, ...) makes,
    /// or `None` for `--glass: none` or no `--glass` at all. Tints resolve against black.
    pub fn from_properties(props: &std::collections::BTreeMap<String, String>) -> Option<Self> {
        Self::from_css(props.get("--glass")?, Rgba::BLACK, |key| props.get(key).cloned())
    }
}
