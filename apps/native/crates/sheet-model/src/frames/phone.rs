//! Phone hardware is presentation metadata. It adds no children, padding or hit targets.

use super::{FramePreset, p};
use crate::Node;

pub const DEVICE_ATTRIBUTE: &str = "data-sheet-device";
pub const IPHONE_18_PRO: FramePreset = p("iPhone 18 Pro", 402.0, 874.0);
pub const PIXEL_11: FramePreset = p("Google Pixel 11", 412.0, 924.0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hardware {
    Island(u16),
    Notch,
    Classic,
    Duo,
    OpenDuo,
    Pixel,
    PixelFold,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeviceFrame {
    pub id: &'static str,
    pub preset: FramePreset,
    pub hardware: Hardware,
    pub corner_radius: f32,
    /// Space outside the logical screen for the body and hardware buttons.
    pub outset: f64,
    pub safe_top: f32,
    pub safe_bottom: f32,
}

const fn phone(id: &'static str, preset: FramePreset, hardware: Hardware, radius: f32, top: f32, bottom: f32) -> DeviceFrame {
    DeviceFrame {
        id, preset, hardware, corner_radius: radius, safe_top: top, safe_bottom: bottom,
        outset: match hardware {
            Hardware::Pixel | Hardware::PixelFold => 24.,
            Hardware::Classic => 62.,
            _ => 21.,
        },
    }
}

// One catalogue for the picker, saved device IDs, MCP and Play.
use Hardware::*;
const PHONES: [DeviceFrame; 15] = [
    phone("iphone-18-pro", IPHONE_18_PRO, Island(94), 62., 62., 34.),
    phone("pixel-11", PIXEL_11, Pixel, 58., 60., 24.),
    phone("iphone-18-pro-max", p("iPhone 18 Pro Max", 440., 956.), Island(94), 62., 62., 34.),
    phone("iphone-duo", p("iPhone Duo", 466., 678.), Duo, 44., 48., 34.),
    phone("iphone-duo-unfolded", p("iPhone Duo unfolded", 890., 626.), OpenDuo, 36., 36., 24.),
    phone("iphone-17", p("iPhone 17", 402., 874.), Island(125), 62., 62., 34.),
    phone("iphone-air", p("iPhone Air", 420., 912.), Island(125), 68., 68., 34.),
    phone("iphone-16", p("iPhone 16", 393., 852.), Island(125), 55., 59., 34.),
    phone("iphone-16-plus", p("iPhone 16 Plus", 430., 932.), Island(125), 55., 59., 34.),
    phone("iphone-16e", p("iPhone 16e", 390., 844.), Notch, 47., 47., 34.),
    phone("iphone-13-mini", p("iPhone 13 mini", 375., 812.), Notch, 47., 50., 34.),
    phone("iphone-se", p("iPhone SE", 375., 667.), Classic, 0., 20., 0.),
    phone("pixel-11-pro", p("Google Pixel 11 Pro", 410., 914.), Pixel, 58., 60., 24.),
    phone("pixel-11-pro-xl", p("Google Pixel 11 Pro XL", 448., 997.), Pixel, 62., 60., 24.),
    phone("pixel-11-pro-fold", p("Google Pixel 11 Pro Fold", 791., 820.), PixelFold, 36., 48., 24.),
];

pub(super) const PRESETS: [FramePreset; PHONES.len()] = {
    let mut presets = [IPHONE_18_PRO; PHONES.len()];
    let mut i = 0;
    while i < PHONES.len() {
        presets[i] = PHONES[i].preset;
        i += 1;
    }
    presets
};

impl FramePreset {
    pub fn device(self) -> Option<DeviceFrame> {
        PHONES.iter().find(|d| d.preset == self).copied()
    }

    /// Match native layout's pixel rounding and fit both axes inside the Play shell's limit.
    pub fn screen_size(self, width: f32) -> (f32, f32) {
        let width = f64::from(width).round().max(1.);
        let limit = 4096. / self.width.max(self.height);
        // A capped width can round down. Reading that width back must keep the same height.
        let scale = if width >= (self.width * limit).round() { limit } else { width / self.width };
        ((self.width * scale).round() as f32, (self.height * scale).round().max(1.) as f32)
    }
}

impl DeviceFrame {
    pub fn by_id(id: &str) -> Option<Self> {
        PHONES.iter().find(|d| d.id == id).copied()
    }

    pub fn of(node: &Node) -> Option<Self> {
        Self::from_attributes(&node.as_element()?.attributes)
    }

    pub fn from_attributes(attributes: &crate::Props) -> Option<Self> {
        Self::by_id(attributes.get(DEVICE_ATTRIBUTE)?)
    }

    pub fn scale(self, width: f64, height: f64) -> f64 {
        (width / self.preset.width).min(height / self.preset.height)
    }

    pub fn android(self) -> bool {
        matches!(self.hardware, Pixel | PixelFold)
    }
}

/// Each override is a separate frame attribute so changing one never resets the others.
/// Missing attributes (including on existing mockups) use the device defaults.
pub mod status {
    use super::DeviceFrame;
    use crate::Props;

    pub const TIME: &str = "data-sheet-status-time";
    pub const BATTERY: &str = "data-sheet-status-battery";
    pub const SIGNAL: &str = "data-sheet-status-signal";
    pub const WIFI: &str = "data-sheet-status-wifi";
    pub const TONE: &str = "data-sheet-status-tone";

    pub fn attribute(key: &str) -> bool {
        matches!(key, TIME | BATTERY | SIGNAL | WIFI | TONE)
    }

    pub fn valid(key: &str, value: &str) -> bool {
        match key {
            TIME => value.split_once(':').is_some_and(|(h, m)| {
                (1..=2).contains(&h.len()) && m.len() == 2
                    && h.bytes().chain(m.bytes()).all(|b| b.is_ascii_digit())
                    && h.parse::<u8>().is_ok_and(|h| h < 24) && m.parse::<u8>().is_ok_and(|m| m < 60)
            }),
            BATTERY | SIGNAL => value.len() <= 3 && value.bytes().all(|b| b.is_ascii_digit())
                && value.parse::<u8>().is_ok_and(|n| n <= if key == BATTERY { 100 } else { 4 }),
            WIFI => matches!(value, "on" | "off"),
            TONE => matches!(value, "auto" | "light" | "dark"),
            _ => false,
        }
    }

    #[derive(Debug, PartialEq, Eq, serde::Serialize)]
    pub struct Bar<'a> {
        pub time: &'a str,
        pub battery: u8,
        pub signal: u8,
        pub wifi: bool,
        pub tone: &'a str,
    }

    impl DeviceFrame {
        pub fn status_bar(self, attributes: &Props) -> Bar<'_> {
            let get = |key| attributes.get(key).map(String::as_str).filter(|v| valid(key, v));
            Bar {
                time: get(TIME).unwrap_or(if self.android() { "9:30" } else { "9:41" }),
                battery: get(BATTERY).and_then(|v| v.parse().ok()).unwrap_or(100),
                signal: get(SIGNAL).and_then(|v| v.parse().ok()).unwrap_or(4),
                wifi: get(WIFI) != Some("off"),
                tone: get(TONE).unwrap_or("auto"),
            }
        }
    }
}
