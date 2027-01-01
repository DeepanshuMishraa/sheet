//! Data that the canvas and exported prototype can run without accepting authored scripts.

use crate::NodeId;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const ATTRIBUTE: &str = "data-sheet-interactions";
pub const ID_ATTRIBUTE: &str = "data-sheet-play-id";
pub const RUNTIME: &str = include_str!("interaction_runtime.js");
pub const DEFAULT_LONG_PRESS_MS: u32 = 500;
pub const MAX_LONG_PRESS_MS: u32 = 60_000;

/// Device sizes for a Play session. A preset only changes the preview.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PreviewDevice {
    #[default]
    Frame,
    Watch,
    Phone,
    Tablet,
    Desktop,
    Terminal,
}

impl PreviewDevice {
    pub const OPTIONS: [Self; 6] = [
        Self::Frame,
        Self::Watch,
        Self::Phone,
        Self::Tablet,
        Self::Desktop,
        Self::Terminal,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Frame => "Frame size",
            Self::Watch => "Watch",
            Self::Phone => "Phone",
            Self::Tablet => "Tablet",
            Self::Desktop => "Desktop",
            Self::Terminal => "Terminal",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Frame => "frame",
            Self::Watch => "watch",
            Self::Phone => "phone",
            Self::Tablet => "tablet",
            Self::Desktop => "desktop",
            Self::Terminal => "terminal",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::OPTIONS.into_iter().find(|device| device.key() == key)
    }

    /// Infer a device for frames without hardware metadata. Small labels keep their own size.
    pub fn for_screen(width: f32, height: f32) -> Self {
        if width < 240.0 || height < 300.0 {
            Self::Frame
        } else if width <= 600.0 {
            Self::Phone
        } else if width <= 1100.0 {
            Self::Tablet
        } else {
            Self::Desktop
        }
    }

    pub fn size(self) -> Option<(f32, f32)> {
        match self {
            Self::Frame => None,
            Self::Watch => Some((crate::frames::APPLE_WATCH_46.width as f32, crate::frames::APPLE_WATCH_46.height as f32)),
            Self::Phone => Some((402.0, 874.0)),
            Self::Tablet => Some((820.0, 1180.0)),
            Self::Desktop => Some((1440.0, 900.0)),
            Self::Terminal => Some((crate::frames::TERMINAL_80X24.width as f32, crate::frames::TERMINAL_80X24.height as f32)),
        }
    }

    /// The browser shell, HTML frame and reference image must agree on the viewport.
    pub fn viewport(self, element: Option<&crate::ElementNode>) -> (f32, f32) {
        let length = |name, fallback| {
            element
                .and_then(|e| e.styles.get(name))
                .and_then(|value| value.split("!important").next()?.trim().strip_suffix("px"))
                .and_then(|value| value.parse::<f32>().ok())
                .filter(|value| value.is_finite() && *value >= 1.0)
                .unwrap_or(fallback)
        };
        if self == Self::Terminal {
            if let Some(grid) = element
                .and_then(|e| e.attributes.get(crate::frames::TERMINAL_ATTRIBUTE))
                .and_then(|raw| crate::frames::TerminalGrid::parse(raw))
            {
                let (w, h) = grid.pixels();
                return (w as f32, h as f32);
            }
            return (crate::frames::TERMINAL_80X24.width as f32, crate::frames::TERMINAL_80X24.height as f32);
        }
        if self == Self::Watch {
            if let Some(watch) = element.and_then(|e| crate::frames::DeviceFrame::watch_from_attributes(&e.attributes)) {
                return watch.preset.screen_size(length("width", watch.preset.width as f32));
            }
            let width = length("width", 0.);
            let height = length("height", 0.);
            if let Some(watch) = element.and_then(|e| crate::frames::DeviceFrame::watch_preset(&e.attributes, width.round(), height.round())) {
                return watch.preset.screen_size(width);
            }
        }
        if self == Self::Phone {
            if let Some(phone) = element.and_then(|e| crate::frames::DeviceFrame::phone_from_attributes(&e.attributes)) {
                return phone.preset.screen_size(length("width", phone.preset.width as f32));
            }
            let width = length("width", 0.);
            if Self::for_screen(width.round(), length("height", 0.).round()) == Self::Phone {
                return crate::frames::IPHONE_18_PRO.screen_size(width);
            }
        }
        self.size().unwrap_or_else(|| {
            let axis = |key, fallback| length(key, fallback).min(4096.).round();
            (axis("width", 1440.), axis("height", 900.))
        })
    }

    pub fn apply(self, element: &mut crate::ElementNode) {
        let size = self.viewport(Some(element));
        self.apply_viewport(element, size);
    }

    /// Apply a viewport already measured by the layout engine or the browser shell.
    pub fn apply_viewport(self, element: &mut crate::ElementNode, (width, height): (f32, f32)) {
        if self == Self::Frame { return; }
        if matches!(self, Self::Phone | Self::Watch) {
            element.styles.insert("overflow-x".into(), "hidden !important".into());
            element.styles.insert("overflow-y".into(), "scroll !important".into());
        }
        for (key, value) in [
            ("width", format!("{width}px")),
            ("height", format!("{height}px")),
            ("min-width", "0".into()),
            ("min-height", "0".into()),
            ("max-width", "none".into()),
            ("max-height", "none".into()),
            ("box-sizing", "border-box".into()),
        ] {
            element
                .styles
                .insert(key.into(), format!("{value} !important"));
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Interaction {
    pub id: String,
    pub trigger: Trigger,
    pub action: Action,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum KeyModifier {
    Meta,
    Ctrl,
    Alt,
    Shift,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SwipeDirection {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SwipeEdge {
    Left,
    Right,
    Top,
    Bottom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CrownDirection {
    Up,
    Down,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum Trigger {
    Click,
    HoverIn,
    HoverOut,
    Press,
    Release,
    Focus,
    Blur,
    KeyDown {
        key: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        modifiers: Vec<KeyModifier>,
    },
    AfterDelay { ms: u32 },
    ScrollInto,
    ContextMenu,
    LongPress {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ms: Option<u32>,
    },
    Swipe {
        direction: SwipeDirection,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        edge: Option<SwipeEdge>,
    },
    Crown {
        direction: CrownDirection,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyMods {
    pub meta: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

impl Trigger {
    /// Whether this trigger matches a keyboard event with the given DOM-style key name and modifiers.
    pub fn matches_key(&self, key: &str, mods: KeyMods) -> bool {
        let Self::KeyDown { key: expected, modifiers } = self else {
            return false;
        };
        if modifiers.is_empty() {
            if mods.meta || mods.ctrl || mods.alt {
                return false;
            }
            if mods.shift && (expected.chars().count() != 1 || expected == " ") {
                return false;
            }
            return expected == key;
        }
        let want_meta = modifiers.contains(&KeyModifier::Meta);
        let want_ctrl = modifiers.contains(&KeyModifier::Ctrl);
        let want_alt = modifiers.contains(&KeyModifier::Alt);
        let want_shift = modifiers.contains(&KeyModifier::Shift);
        if want_meta != mods.meta || want_ctrl != mods.ctrl || want_alt != mods.alt || want_shift != mods.shift {
            return false;
        }
        if expected == key {
            return true;
        }
        expected.len() == 1
            && key.len() == 1
            && expected.as_bytes()[0].is_ascii_alphabetic()
            && key.as_bytes()[0].is_ascii_alphabetic()
            && expected.eq_ignore_ascii_case(key)
    }

    pub fn long_press_ms(&self) -> Option<u32> {
        match self {
            Self::LongPress { ms } => Some(ms.unwrap_or(DEFAULT_LONG_PRESS_MS)),
            _ => None,
        }
    }
}

impl SwipeDirection {
    pub fn from_delta(dx: f32, dy: f32) -> Self {
        if dx.abs() >= dy.abs() {
            if dx > 0.0 { Self::Right } else { Self::Left }
        } else if dy > 0.0 {
            Self::Down
        } else {
            Self::Up
        }
    }
}

impl SwipeEdge {
    /// Whether a press at `(x, y)` lies inside the edge band of `rect = [left, top, width, height]`.
    pub fn contains(self, [left, top, width, height]: [f32; 4], [x, y]: [f32; 2]) -> bool {
        if x < left || x > left + width || y < top || y > top + height {
            return false;
        }
        let band = |len: f32| (len * 0.2).clamp(16.0, 36.0).min(len.max(0.0));
        match self {
            Self::Left => x <= left + band(width),
            Self::Right => x >= left + width - band(width),
            Self::Top => y <= top + band(height),
            Self::Bottom => y >= top + height - band(height),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum Action {
    Navigate {
        frame: NodeId,
        #[serde(default)]
        transition: Transition,
    },
    Back,
    SetAttribute {
        target: NodeId,
        name: String,
        value: Option<String>,
    },
    SetVariant {
        instance: NodeId,
        prop: String,
        value: String,
    },
    ToggleClass {
        target: NodeId,
        class: String,
    },
    SetVariableMode {
        mode: String,
    },
    PlayAnimation {
        target: NodeId,
        name: String,
    },
    OpenUrl {
        url: String,
    },
    ScrollTo {
        target: NodeId,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Transition {
    #[default]
    Instant,
    Dissolve,
    Slide,
    Push,
}

impl Action {
    pub fn target_mut(&mut self) -> Option<&mut NodeId> {
        match self {
            Self::Navigate { frame, .. } => Some(frame),
            Self::SetVariant { instance, .. } => Some(instance),
            Self::SetAttribute { target, .. }
            | Self::ToggleClass { target, .. }
            | Self::PlayAnimation { target, .. }
            | Self::ScrollTo { target } => Some(target),
            _ => None,
        }
    }
}

/// Attribute actions are limited to state. Resource URLs and event handlers are never actions.
pub fn state_attribute(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    !lower.starts_with("data-sheet-")
        && (lower.starts_with("data-")
            || lower.starts_with("aria-")
            || matches!(
                lower.as_str(),
                "open" | "hidden" | "checked" | "disabled" | "value"
            ))
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

pub fn web_url(url: &str) -> bool {
    !url.chars().any(|c| c.is_control() || c.is_whitespace())
        && ["https://", "http://", "mailto:"].iter().any(|prefix| {
            url.strip_prefix(prefix)
                .is_some_and(|tail| !tail.is_empty())
        })
}

fn token(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 160
        && !value.chars().any(|c| c.is_whitespace() || c.is_control())
}

pub fn validate(interactions: &[Interaction]) -> Result<(), String> {
    if interactions.len() > 64 {
        return Err("An element can have up to 64 interactions.".into());
    }
    let mut ids = HashSet::new();
    for interaction in interactions {
        if !token(&interaction.id) || !ids.insert(&interaction.id) {
            return Err("Give each interaction a unique id without spaces.".into());
        }
        match &interaction.trigger {
            Trigger::AfterDelay { ms } if *ms > 3_600_000 => {
                return Err("Use a delay of one hour or less.".into());
            }
            Trigger::KeyDown { key, modifiers } => {
                if key.is_empty() || key.len() > 64 {
                    return Err("Use a nonempty key name.".into());
                }
                let mut seen = HashSet::new();
                if !modifiers.iter().all(|m| seen.insert(*m)) {
                    return Err("List each key modifier at most once.".into());
                }
            }
            Trigger::LongPress { ms: Some(ms) } if *ms == 0 || *ms > MAX_LONG_PRESS_MS => {
                return Err("Use a long-press duration between 1ms and 60000ms.".into());
            }
            _ => {}
        }
        match &interaction.action {
            Action::SetAttribute { name, value, .. }
                if !state_attribute(name)
                    || value.as_ref().is_some_and(|value| value.len() > 4096) =>
            {
                return Err("Use a state attribute such as aria-expanded or data-state, with a value under 4096 bytes.".into());
            }
            Action::SetVariant { prop, value, .. }
                if !crate::components::valid_prop_name(prop)
                    || !token(value)
                    || !state_attribute(&crate::components::data_attribute(prop)) =>
            {
                return Err("Pass a valid component variant property and option.".into());
            }
            Action::ToggleClass { class, .. } if !token(class) => {
                return Err("Pass one class name.".into());
            }
            Action::SetVariableMode { mode } | Action::PlayAnimation { name: mode, .. }
                if !token(mode) =>
            {
                return Err("Pass a nonempty mode or animation name without spaces.".into());
            }
            Action::OpenUrl { url } if !web_url(url) || url.len() > 4096 => {
                return Err("Use an HTTP, HTTPS or mailto URL.".into());
            }
            _ => {}
        }
    }
    Ok(())
}

pub(crate) const MAX_ENCODED_BYTES: usize = 320_000;

pub fn decode(raw: &str) -> Option<Vec<Interaction>> {
    if raw.len() > MAX_ENCODED_BYTES {
        return None;
    }
    let interactions = serde_json::from_str::<Vec<Interaction>>(raw).ok()?;
    validate(&interactions).ok()?;
    Some(interactions)
}

/// Remap in-subtree targets when a duplicate or a component instance gets fresh ids.
pub fn remap_element(
    element: &mut crate::ElementNode,
    clone_id: impl FnMut(&str) -> Option<NodeId>,
) {
    if let Some(json) = element.attributes.get(ATTRIBUTE).and_then(|raw| remap(raw, clone_id)) {
        element.attributes.insert(ATTRIBUTE.into(), json);
    }
}

/// Encoded interactions with other targets, or `None` when they keep the ones they have.
pub(crate) fn remap(raw: &str, mut clone_id: impl FnMut(&str) -> Option<NodeId>) -> Option<String> {
    let mut list = decode(raw)?;
    let mut remapped = false;
    for item in &mut list {
        if let Some(target) = item.action.target_mut()
            && let Some(copy) = clone_id(target)
            && *target != copy
        {
            *target = copy;
            remapped = true;
        }
    }
    serde_json::to_string(&list).ok().filter(|_| remapped)
}

impl crate::Document {
    pub fn interactions(&self, id: &str) -> Vec<Interaction> {
        self.element(id)
            .and_then(|e| e.attributes.get(ATTRIBUTE))
            .and_then(|raw| decode(raw))
            .unwrap_or_default()
    }
}
