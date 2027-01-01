//! Headless Play runtime, deterministic trace runner, and finite-state explorer.
//!
//! Executes Sheet's two prototype engines — explicit `data-sheet-interactions` records and
//! implicit `controls.rs` ARIA/`data-state` behaviors — without a browser or GUI window,
//! preserving Play's nearest-ancestor `aria-controls` scoping and `!authored(event.target)`
//! precedence.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::controls::{self, Change, Controls, Input, RangeInput};
use crate::frames::{ResizeConstraints, TerminalGrid};
use crate::interaction_graph::{
    has_static_opt_out, is_focusable, is_valid_link, text_field,
};
use crate::interactions::{
    Action, CrownDirection, KeyModifier, KeyMods, PreviewDevice, SwipeDirection, SwipeEdge,
    Trigger, web_url,
};
use crate::{Document, ElementNode, Index, Node, NodeId};

pub const DEFAULT_MAX_STATES: usize = 24;
pub const MAX_STATES_LIMIT: usize = 64;
pub const DEFAULT_MAX_DEPTH: usize = 6;
pub const MAX_DEPTH_LIMIT: usize = 16;
pub const MAX_TRACE_STEPS: usize = 100;

/// Canonical runtime overlay relative to a base [`Document`].
///
/// Entries equal to the base document are pruned so structurally identical states compare equal.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RuntimeOverlay {
    pub attributes: BTreeMap<(NodeId, String), Option<String>>,
    pub texts: BTreeMap<NodeId, String>,
    /// (target, trigger) in opening order. A submenu may depend on a previous placement.
    pub placements: Vec<(NodeId, NodeId)>,
}

impl RuntimeOverlay {
    /// Sets or removes `name` on `id`, pruning entries that match `base`.
    pub fn set_attribute(
        &mut self,
        base: &Document,
        id: &str,
        name: &str,
        value: Option<String>,
    ) {
        if name == "hidden" && value.is_some() {
            self.placements.retain(|(target, _)| target != id);
        }
        let key = (id.to_owned(), name.to_owned());
        if base.element(id).and_then(|e| e.attributes.get(name)) == value.as_ref() {
            self.attributes.remove(&key);
        } else {
            self.attributes.insert(key, value);
        }
    }

    /// Reads the effective attribute value for `id` given `base`.
    pub fn attribute<'a>(&'a self, base: &'a Document, id: &str, name: &str) -> Option<&'a str> {
        let key = (id.to_owned(), name.to_owned());
        if let Some(overridden) = self.attributes.get(&key) {
            return overridden.as_deref();
        }
        base.element(id)
            .and_then(|e| e.attributes.get(name))
            .map(String::as_str)
    }

    /// Toggles `class` in `id`'s `class` attribute, matching native Play and Expo state rules.
    pub fn toggle_class(&mut self, base: &Document, id: &str, class: &str) {
        if base.element(id).is_none() {
            return;
        }
        let current = self.attribute(base, id, "class").unwrap_or_default().to_owned();
        let mut names: Vec<&str> = current.split_ascii_whitespace().collect();
        if names.contains(&class) {
            names.retain(|n| *n != class);
        } else {
            names.push(class);
        }
        let next = if names.is_empty()
            && base.element(id).is_some_and(|e| !e.attributes.contains_key("class"))
        {
            None
        } else {
            Some(names.join(" "))
        };
        self.set_attribute(base, id, "class", next);
    }

    /// Sets a component variant `data-*` attribute on `instance`.
    pub fn set_variant(&mut self, base: &Document, instance: &str, prop: &str, value: String) {
        if base.element(instance).is_none() {
            return;
        }
        self.set_attribute(
            base,
            instance,
            &crate::components::data_attribute(prop),
            Some(value),
        );
    }

    /// Sets the text content of text node `id`, pruning entries equal to `base`.
    pub fn set_text(&mut self, base: &Document, id: &str, text: String) {
        if matches!(base.nodes.get(id), Some(Node::Text(t)) if t.text == text) {
            self.texts.remove(id);
        } else if matches!(base.nodes.get(id), Some(Node::Text(_))) {
            self.texts.insert(id.to_owned(), text);
        }
    }

    /// Applies implicit [`controls::Change`] records onto this overlay.
    pub fn apply_control_changes(&mut self, base: &Document, changes: Vec<Change>) {
        for change in changes {
            match change {
                Change::Attribute { id, name, value } => {
                    self.set_attribute(base, &id, &name, value);
                }
                Change::Text { id, text } => self.set_text(base, &id, text),
                Change::Place { trigger, target } => {
                    self.placements.retain(|(id, _)| id != &target);
                    self.placements.push((target, trigger));
                }
            }
        }
    }

    /// Materializes a cloned [`Document`] with these attribute and text overrides applied.
    pub fn apply_to(&self, doc: &mut Document) {
        for ((id, key), value) in &self.attributes {
            let Some(Node::Element(node)) = doc.nodes.content_mut(id) else {
                continue;
            };
            if let Some(value) = value {
                node.attributes.insert(key.into(), value.clone());
            } else {
                node.attributes.remove(key.as_str());
            }
        }
        for (id, value) in &self.texts {
            if let Some(Node::Text(node)) = doc.nodes.content_mut(id) {
                node.text.clone_from(value);
            }
        }
    }
}

/// Element target locator for trace steps: Sheet node ID, `#html-id`, or semantic `{ role, name }`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum TargetSpec {
    Id(String),
    Semantic {
        role: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
}

/// Shared optional target fields accepted on pointer/keyboard/gesture steps.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StepTarget {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<TargetSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl StepTarget {
    pub fn node(id: impl Into<String>) -> Self {
        Self { node_id: Some(id.into()), ..Default::default() }
    }

    pub fn is_empty(&self) -> bool {
        self.node_id.is_none() && self.target.is_none() && self.role.is_none() && self.name.is_none()
    }

    fn describe(&self) -> String {
        if let Some(id) = &self.node_id {
            return id.clone();
        }
        if let Some(target) = &self.target {
            return match target {
                TargetSpec::Id(id) => id.clone(),
                TargetSpec::Semantic { role, name } => match name {
                    Some(name) => format!("{role} \"{name}\""),
                    None => role.clone(),
                },
            };
        }
        match (&self.role, &self.name) {
            (Some(role), Some(name)) => format!("{role} \"{name}\""),
            (Some(role), None) => role.clone(),
            (None, Some(name)) => format!("\"{name}\""),
            (None, None) => String::new(),
        }
    }
}

/// One deterministic input step for `runPlayTrace` (also emitted as paths by `explorePlay`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum PlayStep {
    Click {
        #[serde(flatten)]
        locator: StepTarget,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        capture: bool,
    },
    Hover {
        #[serde(flatten)]
        locator: StepTarget,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        capture: bool,
    },
    Key {
        key: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        modifiers: Vec<KeyModifier>,
        #[serde(flatten)]
        locator: StepTarget,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        capture: bool,
    },
    ContextMenu {
        #[serde(flatten)]
        locator: StepTarget,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        capture: bool,
    },
    LongPress {
        #[serde(flatten)]
        locator: StepTarget,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ms: Option<u32>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        capture: bool,
    },
    Swipe {
        direction: SwipeDirection,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        edge: Option<SwipeEdge>,
        #[serde(flatten)]
        locator: StepTarget,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        capture: bool,
    },
    Crown {
        direction: CrownDirection,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        steps: Option<u32>,
        #[serde(flatten)]
        locator: StepTarget,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        capture: bool,
    },
    SetMode {
        #[serde(default)]
        mode: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        capture: bool,
    },
    Resize {
        width: f32,
        height: f32,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        capture: bool,
    },
    AdvanceTime {
        ms: u32,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        capture: bool,
    },
}

impl PlayStep {
    pub fn wants_capture(&self) -> bool {
        match self {
            Self::Click { capture, .. }
            | Self::Hover { capture, .. }
            | Self::Key { capture, .. }
            | Self::ContextMenu { capture, .. }
            | Self::LongPress { capture, .. }
            | Self::Swipe { capture, .. }
            | Self::Crown { capture, .. }
            | Self::SetMode { capture, .. }
            | Self::Resize { capture, .. }
            | Self::AdvanceTime { capture, .. } => *capture,
        }
    }

    /// Short human-readable label suitable for contact-sheet tiles.
    pub fn short_label(&self, doc: &Document) -> String {
        let target_name = |loc: &StepTarget| -> String {
            if let Some(id) = &loc.node_id
                && !id.starts_with('#')
                && doc.nodes.contains_key(id)
            {
                return doc.layer_name(id);
            }
            let d = loc.describe();
            if d.is_empty() { "frame".into() } else { d }
        };
        match self {
            Self::Click { locator, .. } => format!("click {}", target_name(locator)),
            Self::Hover { locator, .. } => {
                if locator.is_empty() {
                    "hover none".into()
                } else {
                    format!("hover {}", target_name(locator))
                }
            }
            Self::Key { key, modifiers, .. } => {
                if modifiers.is_empty() {
                    format!("key {key}")
                } else {
                    let mods = modifiers
                        .iter()
                        .map(|m| match m {
                            KeyModifier::Meta => "Meta",
                            KeyModifier::Ctrl => "Ctrl",
                            KeyModifier::Alt => "Alt",
                            KeyModifier::Shift => "Shift",
                        })
                        .collect::<Vec<_>>()
                        .join("+");
                    format!("key {mods}+{key}")
                }
            }
            Self::ContextMenu { locator, .. } => format!("context {}", target_name(locator)),
            Self::LongPress { locator, ms, .. } => match ms {
                Some(ms) => format!("longPress {ms}ms {}", target_name(locator)),
                None => format!("longPress {}", target_name(locator)),
            },
            Self::Swipe { direction, edge, .. } => {
                let dir = format!("{direction:?}").to_lowercase();
                match edge {
                    Some(edge) => format!("swipe {dir} ({edge:?})").to_lowercase(),
                    None => format!("swipe {dir}"),
                }
            }
            Self::Crown { direction, steps, .. } => {
                let dir = format!("{direction:?}").to_lowercase();
                match steps {
                    Some(n) if *n > 1 => format!("crown {dir} x{n}"),
                    _ => format!("crown {dir}"),
                }
            }
            Self::SetMode { mode, .. } => match mode {
                Some(m) => format!("mode {m}"),
                None => "mode default".into(),
            },
            Self::Resize { width, height, .. } => {
                format!("resize {}x{}", width.round() as i32, height.round() as i32)
            }
            Self::AdvanceTime { ms, .. } => format!("wait {ms}ms"),
        }
    }
}

/// Filterable input categories for `explorePlay`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InputKind {
    Click,
    Key,
    Hover,
    ContextMenu,
    LongPress,
    Swipe,
    Crown,
    Delay,
}

impl InputKind {
    pub const ALL: [Self; 8] = [
        Self::Click,
        Self::Key,
        Self::Hover,
        Self::ContextMenu,
        Self::LongPress,
        Self::Swipe,
        Self::Crown,
        Self::Delay,
    ];

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "click" => Some(Self::Click),
            "key" => Some(Self::Key),
            "hover" => Some(Self::Hover),
            "contextMenu" => Some(Self::ContextMenu),
            "longPress" => Some(Self::LongPress),
            "swipe" => Some(Self::Swipe),
            "crown" => Some(Self::Crown),
            "delay" => Some(Self::Delay),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StepEffect {
    Changed,
    Noop,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttributeDiff {
    pub node_id: NodeId,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextDiff {
    pub node_id: NodeId,
    pub before: String,
    pub after: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnimationEvent {
    pub node_id: NodeId,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OverflowEntry {
    pub node_id: NodeId,
    pub name: String,
    pub edge: String,
    pub pixels: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceStepResult {
    pub index: usize,
    pub step: PlayStep,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_target: Option<NodeId>,
    pub effect: StepEffect,
    #[serde(skip)]
    control_acted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub frame_id: NodeId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub navigated_to: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focused_node: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewport: Option<[f32; 2]>,
    pub clock_ms: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changed_attributes: Vec<AttributeDiff>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changed_texts: Vec<TextDiff>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shown_nodes: Vec<NodeId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden_nodes: Vec<NodeId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub opened_urls: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub animations: Vec<AnimationEvent>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scrolled_to: Vec<NodeId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub overflowing_nodes: Vec<OverflowEntry>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub overflow_incomplete: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overflow_error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceSummary {
    pub total_steps: usize,
    pub changed_steps: usize,
    pub noop_steps: usize,
    pub navigations: usize,
    pub overflow_steps: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceResult {
    pub start_frame_id: NodeId,
    pub final_frame_id: NodeId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub final_focused_node: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub final_mode: Option<String>,
    pub final_clock_ms: u64,
    pub summary: TraceSummary,
    pub steps: Vec<TraceStepResult>,
}

#[derive(Clone, Debug)]
pub struct TraceOptions {
    pub root_id: Option<NodeId>,
    pub device: Option<PreviewDevice>,
    pub steps: Vec<PlayStep>,
}

#[derive(Clone, Debug)]
pub struct TraceOutput {
    pub result: TraceResult,
    pub initial_session: PlaySession,
    pub step_sessions: Vec<PlaySession>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredState {
    pub id: String,
    pub frame_id: NodeId,
    pub frame_name: String,
    pub depth: usize,
    pub path: Vec<PlayStep>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changed_attributes: Vec<AttributeDiff>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shown_nodes: Vec<NodeId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden_nodes: Vec<NodeId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub overflowing_nodes: Vec<OverflowEntry>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub overflow_incomplete: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overflow_error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StateTransition {
    pub from: String,
    pub to: String,
    pub input: PlayStep,
    pub effect: StepEffect,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub navigated_to: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub opened_urls: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub animations: Vec<AnimationEvent>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeadControl {
    pub node_id: NodeId,
    pub frame_id: NodeId,
    pub name: String,
    pub tag: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoOpInteraction {
    pub state_id: String,
    pub frame_id: NodeId,
    pub input: PlayStep,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HiddenNeverShown {
    pub node_id: NodeId,
    pub frame_id: NodeId,
    pub name: String,
    pub tag: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NavigationTrap {
    pub kind: String,
    pub frame_id: NodeId,
    pub frame_name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub state_ids: Vec<String>,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnreachableFrame {
    pub frame_id: NodeId,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_id: Option<NodeId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExploreSummary {
    pub start_frame_id: NodeId,
    pub states: usize,
    pub transitions: usize,
    pub visited_frames: usize,
    pub total_frames: usize,
    pub unreachable_frames: usize,
    pub dead_controls: usize,
    pub hidden_never_shown: usize,
    pub navigation_traps: usize,
    pub overflow_states: usize,
    pub truncated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub truncation_reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExploreResult {
    pub summary: ExploreSummary,
    pub states: Vec<DiscoveredState>,
    pub transitions: Vec<StateTransition>,
    pub dead_controls: Vec<DeadControl>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub no_op_interactions: Vec<NoOpInteraction>,
    pub hidden_never_shown: Vec<HiddenNeverShown>,
    pub navigation_traps: Vec<NavigationTrap>,
    pub unreachable_frames: Vec<UnreachableFrame>,
}

#[derive(Clone, Debug)]
pub struct ExploreOptions {
    pub root_id: Option<NodeId>,
    pub max_states: usize,
    pub max_depth: usize,
    pub inputs: BTreeSet<InputKind>,
    pub device: Option<PreviewDevice>,
}

impl Default for ExploreOptions {
    fn default() -> Self {
        Self {
            root_id: None,
            max_states: DEFAULT_MAX_STATES,
            max_depth: DEFAULT_MAX_DEPTH,
            inputs: InputKind::ALL.into_iter().collect(),
            device: None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ExploreOutput {
    pub result: ExploreResult,
    pub state_sessions: Vec<PlaySession>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PendingTimer {
    due_ms: u64,
    order: usize,
    node_id: NodeId,
    interaction_id: String,
    action: Action,
}

/// Canonical deduplication key for finite-state exploration.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StateKey {
    pub current_frame: NodeId,
    pub overlay: RuntimeOverlay,
    pub mode: Option<String>,
    pub viewport_px: Option<(i32, i32)>,
    back_history: Vec<NodeId>,
    pending: Vec<(u64, usize, NodeId, String)>,
    focus: Option<(NodeId, bool)>,
    hovered: Option<NodeId>,
}

/// Information supplied by the native layout engine, once per expansion or input.
#[derive(Default, Debug)]
pub struct PlaySurface {
    pub drawn: HashSet<NodeId>,
    pub rtl: HashSet<NodeId>,
    pub hover: HashSet<NodeId>,
    pub focus: HashSet<NodeId>,
}

pub type MeasurePlay<'a> = dyn Fn(&PlaySession, &Document) -> PlaySurface + 'a;

/// Headless Play runtime state.
#[derive(Clone, Debug)]
pub struct PlaySession {
    pub current_frame: NodeId,
    pub trail: Vec<NodeId>,
    pub overlay: RuntimeOverlay,
    pub mode: Option<String>,
    pub focused: Option<NodeId>,
    pub hovered: Option<NodeId>,
    pub focus_visible: bool,
    tab_order_matters: bool,
    surface: Option<Arc<PlaySurface>>,
    sizes: BTreeMap<NodeId, (f32, f32)>,
    pub device: Option<PreviewDevice>,
    pub viewport_override: Option<(f32, f32)>,
    pub clock_ms: u64,
    timers: Vec<PendingTimer>,
}

fn attr<'a>(e: &'a ElementNode, name: &str) -> &'a str {
    e.attributes.get(name).map_or("", String::as_str)
}

fn tree_ids(doc: &Document, index: &Index, root: &str) -> Vec<NodeId> {
    std::iter::once(root.to_owned())
        .chain(doc.descendants(index, root))
        .collect()
}

/// The hit and its ancestors, or an empty chain outside the active frame.
pub fn parent_chain(doc: &Document, from: Option<&str>, frame: &str) -> Vec<NodeId> {
    let mut ids = Vec::new();
    let mut at = from;
    while let Some(id) = at {
        ids.push(id.to_owned());
        if id == frame {
            return ids;
        }
        at = doc.nodes.get(id).and_then(Node::parent_id);
    }
    Vec::new()
}

fn is_terminal_frame(doc: &Document, frame_id: &str, device: Option<PreviewDevice>) -> bool {
    device == Some(PreviewDevice::Terminal)
        || doc.nodes.get(frame_id).and_then(TerminalGrid::of).is_some()
}

fn implicit_role(el: &ElementNode) -> Option<&'static str> {
    match el.tag.as_str() {
        "button" => Some("button"),
        "a" if el.attributes.contains_key("href") => Some("link"),
        "input" => match attr(el, "type") {
            "checkbox" if el.attributes.contains_key("switch") => Some("switch"),
            "checkbox" => Some("checkbox"),
            "radio" => Some("radio"),
            "range" => Some("slider"),
            "button" | "submit" | "reset" => Some("button"),
            _ => Some("textbox"),
        },
        "textarea" => Some("textbox"),
        "select" => Some("combobox"),
        "nav" => Some("navigation"),
        "dialog" => Some("dialog"),
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => Some("heading"),
        "main" => Some("main"),
        "aside" => Some("complementary"),
        "form" => Some("form"),
        "img" => Some("img"),
        "ul" | "ol" => Some("list"),
        "li" => Some("listitem"),
        _ => None,
    }
}

fn effective_role<'a>(el: &'a ElementNode) -> Option<&'a str> {
    el.attributes
        .get("role")
        .map(String::as_str)
        .filter(|r| !r.is_empty())
        .or_else(|| implicit_role(el))
}

fn collect_visible_text(doc: &Document, index: &Index, id: &str, out: &mut Vec<String>) {
    for child in index.children(id) {
        match doc.nodes.get(child) {
            Some(Node::Text(t)) => {
                let trimmed = t.text.trim();
                if !trimmed.is_empty() {
                    out.push(trimmed.to_owned());
                }
            }
            Some(Node::Element(e))
                if e.tag != "svg"
                    && !e.attributes.contains_key("hidden")
                    && attr(e, "aria-hidden") != "true"
                    && doc.hidden_by(child).is_none() =>
            {
                collect_visible_text(doc, index, child, out);
            }
            _ => {}
        }
    }
}

fn accessible_name(doc: &Document, index: &Index, el: &ElementNode) -> String {
    let frame = doc.frame_of(&el.id).unwrap_or_else(|| el.id.clone());
    let text = |id: &str| {
        let mut parts = Vec::new();
        collect_visible_text(doc, index, id, &mut parts);
        parts.join(" ").split_whitespace().collect::<Vec<_>>().join(" ")
    };
    if let Some(refs) = el.attributes.get("aria-labelledby") {
        let ids = tree_ids(doc, index, &frame);
        let label = refs.split_whitespace().filter_map(|name| {
            ids.iter().find(|id| doc.element(id).is_some_and(|e| attr(e, "id") == name)).map(|id| text(id))
        }).collect::<Vec<_>>().join(" ");
        if !label.trim().is_empty() { return label.trim().to_owned(); }
    }
    if !attr(el, "aria-label").trim().is_empty() { return attr(el, "aria-label").trim().to_owned(); }
    if matches!(el.tag.as_str(), "input" | "select" | "textarea" | "button") {
        let parents = parent_chain(doc, Some(&el.id), &frame);
        let label = tree_ids(doc, index, &frame).into_iter().filter(|id| {
            doc.element(id).is_some_and(|e| e.tag == "label" && e.attributes.get("for")
                .map_or_else(|| parents.contains(id), |name| !name.is_empty() && name == attr(el, "id")))
        }).map(|id| text(&id)).collect::<Vec<_>>().join(" ");
        if !label.is_empty() { return label; }
    }
    let content = text(&el.id);
    if !content.is_empty() && el.tag != "textarea" { return content; }
    for key in ["alt", "title", "placeholder"] {
        let v = attr(el, key).trim();
        if !v.is_empty() {
            return v.to_owned();
        }
    }
    attr(el, "data-name").trim().to_owned()
}

fn is_element_html_hidden(doc: &Document, frame_id: &str, id: &str) -> bool {
    if doc.hidden_by(id).is_some() {
        return true;
    }
    parent_chain(doc, Some(id), frame_id)
        .into_iter()
        .any(|node_id| {
            node_id != frame_id
                && doc
                    .element(&node_id)
                    .is_some_and(|e| e.attributes.contains_key("hidden"))
        })
}

fn can_activate_in(doc: &Document, frame_id: &str, id: &str) -> bool {
    let chain = parent_chain(doc, Some(id), frame_id);
    if chain.is_empty() {
        return false;
    }
    chain.iter().all(|node_id| {
        doc.hidden_by(node_id).is_none()
            && doc.element(node_id).is_some_and(|e| {
                !controls::is_disabled_element(e)
                    && !e.attributes.contains_key("hidden")
            })
    })
}

/// Authored focusability, before checking visibility and disabled ancestors.
pub fn focusable(doc: &Document, id: &str) -> bool {
    doc.element(id).is_some_and(|el| {
        let has_click = doc.interactions(id).iter().any(|item| item.trigger == Trigger::Click);
        is_focusable(el, has_click)
    })
}

/// Resolve a label within the active frame, leaving nested interactive targets alone.
pub fn labelled_input(live: &Document, frame: &str, hit: &str, drawn: impl Fn(&str) -> bool) -> Option<NodeId> {
    let index = live.index();
    for id in parent_chain(live, Some(hit), frame) {
        let Some(el) = live.element(&id) else { continue };
        if matches!(el.tag.as_str(), "input" | "textarea" | "button" | "select" | "a") || controls::is_control(el) {
            return None;
        }
        if el.tag != "label" { continue; }
        let name = el.attributes.get("for");
        let root = if name.is_some() { frame } else { &id };
        return live.descendants(&index, root).into_iter().find(|child| {
            drawn(child) && live.element(child).is_some_and(|e| {
                Input::of(&e.tag, &e.attributes).is_some_and(|kind| kind != Input::Range)
                    && name.is_none_or(|name| e.attributes.get("id") == Some(name))
            })
        });
    }
    None
}

fn frame_has_back_action(doc: &Document, index: &Index, frame_id: &str) -> bool {
    tree_ids(doc, index, frame_id).into_iter().any(|id| {
        doc.interactions(&id)
            .iter()
            .any(|item| matches!(item.action, Action::Back))
    })
}

/// Resolves the starting frame and candidate page frames for `root_id`.
fn resolve_start_scope(
    doc: &Document,
    root_id: Option<&str>,
) -> Result<(NodeId, Vec<NodeId>, Option<HashSet<NodeId>>), String> {
    let index = doc.index();
    let pick_best = |frames: &[NodeId]| -> Option<NodeId> {
        let visible: Vec<&NodeId> = frames
            .iter()
            .filter(|id| {
                doc.hidden_by(id).is_none()
                    && !doc.element(id).is_some_and(|e| e.attributes.contains_key("hidden"))
            })
            .collect();
        if visible.is_empty() {
            return frames.first().cloned();
        }
        // Prefer the first playable frame on the page/design.
        if let Ok(graph) = doc.interaction_graph(None, Default::default()) {
            for fid in &visible {
                if graph
                    .frames
                    .iter()
                    .any(|f| f.frame_id == **fid && f.playable)
                {
                    return Some((*fid).clone());
                }
            }
        }
        visible.first().map(|id| (*id).clone())
    };

    match root_id {
        None => {
            let frames = doc.top_level_frames();
            let start = pick_best(&frames).ok_or_else(|| {
                "This design has no top-level frames to play. Create a frame or pass rootId.".to_owned()
            })?;
            Ok((start, frames, None))
        }
        Some(id) => {
            if !doc.nodes.contains_key(id) {
                return Err(format!(
                    "Node \"{id}\" is not in this design; omit rootId or pass a pageId, frameId, or layer id."
                ));
            }
            if doc.is_page_node(id) {
                let frames: Vec<NodeId> = index
                    .children(id)
                    .iter()
                    .filter(|c| doc.is_top_level_frame(c))
                    .cloned()
                    .collect();
                let start = pick_best(&frames).ok_or_else(|| {
                    format!("Page \"{id}\" has no top-level frames to play.")
                })?;
                Ok((start, frames, None))
            } else if doc.is_top_level_frame(id) {
                let page_frames = frames_on_same_page(doc, &index, id);
                Ok((id.to_owned(), page_frames, None))
            } else if let Some(frame_id) = doc.frame_of(id) {
                let mut scope: HashSet<NodeId> = HashSet::new();
                scope.insert(id.to_owned());
                scope.extend(doc.descendants(&index, id));
                Ok((frame_id.clone(), vec![frame_id], Some(scope)))
            } else {
                Err(format!(
                    "Node \"{id}\" is not inside a playable top-level frame."
                ))
            }
        }
    }
}

fn frames_on_same_page(doc: &Document, index: &Index, frame_id: &str) -> Vec<NodeId> {
    let page = doc
        .nodes
        .get(frame_id)
        .and_then(Node::parent_id)
        .filter(|p| doc.is_page_node(p));
    match page {
        None => doc
            .visible_roots(&None)
            .into_iter()
            .filter(|id| doc.is_top_level_frame(id))
            .collect(),
        Some(page_id) => index
            .children(page_id)
            .iter()
            .filter(|id| doc.is_top_level_frame(id))
            .cloned()
            .collect(),
    }
}

impl PlaySession {
    pub fn new(
        base: &Document,
        start_frame: NodeId,
        device: Option<PreviewDevice>,
    ) -> Result<Self, String> {
        if !base.is_top_level_frame(&start_frame) {
            return Err(format!(
                "\"{start_frame}\" is not a top-level frame. Pass a top-level frame id to start Play."
            ));
        }
        let mut session = Self {
            current_frame: start_frame,
            trail: Vec::new(),
            overlay: RuntimeOverlay::default(),
            mode: None,
            focused: None,
            hovered: None,
            focus_visible: false,
            tab_order_matters: false,
            surface: None,
            sizes: BTreeMap::new(),
            device,
            viewport_override: None,
            clock_ms: 0,
            timers: Vec::new(),
        };
        session.reset_frame(base);
        Ok(session)
    }

    fn reset_frame(&mut self, base: &Document) {
        self.focused = None;
        self.hovered = None;
        self.focus_visible = false;
        self.surface = None;
        self.viewport_override = self.sizes.get(&self.current_frame).copied();
        let index = base.index();
        let mut order = 0usize;
        let ids = tree_ids(base, &index, &self.current_frame);
        self.tab_order_matters = ids.iter().any(|id| base.interactions(id).iter()
            .any(|item| matches!(item.trigger, Trigger::Focus | Trigger::Blur)));
        self.timers = ids.into_iter()
            .filter(|id| base.hidden_by(id).is_none())
            .flat_map(|id| {
                base.interactions(&id)
                    .into_iter()
                    .filter_map(move |item| match item.trigger {
                        Trigger::AfterDelay { ms } => Some((id.clone(), item.id, ms, item.action)),
                        _ => None,
                    })
            })
            .map(|(node_id, interaction_id, delay_ms, action)| {
                let idx = order;
                order += 1;
                PendingTimer {
                    due_ms: self.clock_ms.saturating_add(u64::from(delay_ms)),
                    order: idx,
                    node_id,
                    interaction_id,
                    action,
                }
            })
            .collect();
    }

    /// Canonical state key used for BFS deduplication.
    pub fn state_key(&self, base: &Document) -> StateKey {
        let index = base.index();
        // Only the suffix of the history traversable through Back changes future inputs.
        let mut back_history = Vec::new();
        let mut frame = &self.current_frame;
        for prev in self.trail.iter().rev() {
            if !frame_has_back_action(base, &index, frame) { break; }
            back_history.push(prev.clone());
            frame = prev;
        }
        let focus = self.focused.as_ref().and_then(|id| {
            let css = self.surface.as_ref().is_some_and(|s| s.focus.contains(id));
            let tab_order = self.tab_order_matters || self.surface.as_ref().is_some_and(|s| !s.focus.is_empty());
            let shortcut = base.interactions(id).iter().any(|i| matches!(i.trigger, Trigger::KeyDown { .. }));
            (tab_order || shortcut).then(|| (id.clone(), css && self.focus_visible))
        });
        // Relative deadlines keep a re-entered frame identical regardless of wall clock.
        let pending = self.timers.iter().map(|t| (
            t.due_ms.saturating_sub(self.clock_ms), t.order, t.node_id.clone(), t.interaction_id.clone()
        )).collect();
        let viewport_px = self
            .viewport_override
            .map(|(w, h)| (w.round() as i32, h.round() as i32));
        StateKey {
            current_frame: self.current_frame.clone(),
            overlay: self.overlay.clone(),
            mode: self.mode.clone(),
            viewport_px,
            back_history,
            pending,
            focus,
            hovered: self.hovered.clone(),
        }
    }

    /// Materializes a [`Document`] reflecting the current Play session state.
    pub fn materialize(&self, base: &Document) -> Document {
        let mut live = base.clone();
        self.overlay.apply_to(&mut live);
        let size = self.viewport_override.or_else(|| {
            if self.device.is_some_and(|d| d != PreviewDevice::Frame) { return None; }
            let constraints = ResizeConstraints::for_window(base.nodes.get(&self.current_frame)?)?;
            Some((constraints.default.width, constraints.default.height))
        });
        if let Some((width, height)) = size {
            if let Some(Node::Element(root)) = live.nodes.content_mut(&self.current_frame) {
                ResizeConstraints::apply_viewport(root, (width, height));
            }
        } else if let Some(device) = self.device
            && device != PreviewDevice::Frame
            && let Some(Node::Element(root)) = live.nodes.content_mut(&self.current_frame)
        {
            device.apply(root);
        }
        if let Some(mode) = &self.mode {
            for id in [
                Some(self.current_frame.as_str()),
                base.nodes.get(&self.current_frame).and_then(Node::parent_id),
            ]
            .into_iter()
            .flatten()
            {
                if let Some(Node::Element(node)) = live.nodes.content_mut(id) {
                    node.attributes.insert("data-theme".into(), mode.clone());
                }
            }
        }
        live
    }

    fn drawn(&self, id: &str) -> bool {
        self.surface.as_ref().is_none_or(|s| s.drawn.contains(id))
    }

    fn focusable(&self, doc: &Document, id: &str) -> bool {
        self.drawn(id) && can_activate_in(doc, &self.current_frame, id) && focusable(doc, id)
    }

    /// Resolves a target locator inside `current_frame`.
    pub fn resolve_target(
        &self,
        live: &Document,
        locator: &StepTarget,
    ) -> Result<NodeId, String> {
        // Explorer paths already name concrete nodes. Avoid a frame scan for each candidate.
        if let Some(raw) = locator.node_id.as_ref().filter(|id| !id.starts_with('#'))
            && live.element(raw).is_some() && live.frame_of(raw).as_ref() == Some(&self.current_frame)
        {
            return Ok(raw.clone());
        }
        let index = live.index();
        let ids = tree_ids(live, &index, &self.current_frame);

        let resolve_id_or_html = |raw: &str| -> Result<NodeId, String> {
            if let Some(html_id) = raw.strip_prefix('#') {
                if html_id.is_empty() {
                    return Err("Empty `#id` selector.".into());
                }
                let mut first_hidden: Option<NodeId> = None;
                for id in &ids {
                    if let Some(el) = live.element(id)
                        && attr(el, "id") == html_id
                    {
                        if self.drawn(id) && !is_element_html_hidden(live, &self.current_frame, id) {
                            return Ok(id.clone());
                        }
                        if first_hidden.is_none() {
                            first_hidden = Some(id.clone());
                        }
                    }
                }
                return first_hidden.ok_or_else(|| {
                    format!(
                        "No element with id=\"{html_id}\" exists in frame \"{}\".",
                        self.current_frame
                    )
                });
            }
            if ids.iter().any(|id| id == raw) {
                if matches!(live.nodes.get(raw), Some(Node::Text(_)))
                    && let Some(parent) = live.nodes.get(raw).and_then(Node::parent_id)
                {
                    return Ok(parent.to_owned());
                }
                return Ok(raw.to_owned());
            }
            if live.nodes.contains_key(raw) {
                return Err(format!(
                    "Node \"{raw}\" is not inside active frame \"{}\".",
                    self.current_frame
                ));
            }
            Err(format!(
                "Node \"{raw}\" does not exist in frame \"{}\".",
                self.current_frame
            ))
        };

        let resolve_semantic = |role: Option<&str>, name: Option<&str>| -> Result<NodeId, String> {
            let want_role = role.map(|r| r.trim().to_ascii_lowercase());
            let want_name = name.map(|n| n.trim().to_owned());
            let mut exact_visible: Vec<NodeId> = Vec::new();
            let mut ci_visible: Vec<NodeId> = Vec::new();
            let mut fallback_hidden: Vec<NodeId> = Vec::new();
            for id in &ids {
                let Some(el) = live.element(id) else { continue };
                if let Some(wr) = &want_role {
                    let Some(er) = effective_role(el) else { continue };
                    if !er.eq_ignore_ascii_case(wr) {
                        continue;
                    }
                }
                let hidden = !self.drawn(id) || is_element_html_hidden(live, &self.current_frame, id);
                if let Some(wn) = &want_name {
                    let an = accessible_name(live, &index, el);
                    if an == *wn {
                        if hidden {
                            fallback_hidden.push(id.clone());
                        } else {
                            exact_visible.push(id.clone());
                        }
                    } else if an.eq_ignore_ascii_case(wn) {
                        if hidden {
                            fallback_hidden.push(id.clone());
                        } else {
                            ci_visible.push(id.clone());
                        }
                    }
                } else if hidden {
                    fallback_hidden.push(id.clone());
                } else {
                    exact_visible.push(id.clone());
                }
            }
            if let Some(id) = exact_visible.into_iter().next() {
                return Ok(id);
            }
            if let Some(id) = ci_visible.into_iter().next() {
                return Ok(id);
            }
            if let Some(id) = fallback_hidden.into_iter().next() {
                return Ok(id);
            }
            Err(format!(
                "No element matching {} exists in frame \"{}\".",
                locator.describe(),
                self.current_frame
            ))
        };

        if let Some(id) = &locator.node_id {
            return resolve_id_or_html(id);
        }
        if let Some(target) = &locator.target {
            return match target {
                TargetSpec::Id(id) => resolve_id_or_html(id),
                TargetSpec::Semantic { role, name } => {
                    resolve_semantic(Some(role.as_str()), name.as_deref())
                }
            };
        }
        if locator.role.is_some() || locator.name.is_some() {
            return resolve_semantic(locator.role.as_deref(), locator.name.as_deref());
        }
        Err("Specify a target via nodeId, target (\"#id\" or { role, name }), or role/name.".into())
    }

    // A single trace step can span several native events (down/up, focus/key).
    // Recheck hit testing after earlier handlers change the DOM or the cascade.
    fn refresh_input(&mut self, base: &Document, ctx: &StepContext<'_>) -> Document {
        let live = self.materialize(base);
        self.surface = ctx.measure.map(|measure| Arc::new(measure(self, &live)));
        live
    }

    fn resolve_input(&self, doc: &Document, locator: &StepTarget, hover: bool) -> Result<NodeId, String> {
        let id = self.resolve_target(doc, locator)?;
        if !self.drawn(&id) { return Err(format!("Target \"{id}\" has no visible layout box.")); }
        if is_element_html_hidden(doc, &self.current_frame, &id) || (!hover && !can_activate_in(doc, &self.current_frame, &id)) {
            return Err(inactive_reason(doc, &self.current_frame, &id));
        }
        Ok(id)
    }

    /// Executes one deterministic step and returns its structural diff.
    pub fn execute_step(
        &mut self,
        base: &Document,
        index: usize,
        step: &PlayStep,
    ) -> TraceStepResult {
        self.execute_in(base, &self.materialize(base), index, step, true, None)
    }

    fn execute_in(&mut self, base: &Document, before_doc: &Document, index: usize, step: &PlayStep, trace: bool, measure: Option<&MeasurePlay<'_>>) -> TraceStepResult {
        let before_frame = self.current_frame.clone();
        let before_mode = self.mode.clone();
        let before_viewport = self.viewport_override;
        let before_focused = self.focused.clone();
        let before_hover = self.hovered.clone();
        let before_visible = self.focus_visible;
        let mut before_overlay = self.overlay.clone();

        let mut resolved_target: Option<NodeId> = None;
        let mut reason: Option<String> = None;
        let mut effects = StepContext { measure, ..Default::default() };

        let terminal = is_terminal_frame(base, &self.current_frame, self.device);
        match step {
            PlayStep::Key { key, modifiers, locator, .. } => {
                if locator.is_empty() {
                    self.run_key(base, before_doc, key, modifiers, &mut effects);
                } else {
                    match self.resolve_input(before_doc, locator, false) {
                        Err(err) => reason = Some(err),
                        Ok(hit) => {
                            resolved_target = Some(hit.clone());
                            if !self.focusable(before_doc, &hit) {
                                reason = Some(format!("Target {hit} cannot take keyboard focus. Choose a focusable element."));
                            } else {
                                self.focus_visible = true;
                                self.set_focus(base, before_doc, Some(hit.clone()), &mut effects);
                                let refreshed = self.refresh_input(base, &effects);
                                if self.current_frame == before_frame && self.focusable(&refreshed, &hit) {
                                    self.run_key(base, &refreshed, key, modifiers, &mut effects);
                                }
                            }
                        }
                    }
                }
            }
            PlayStep::Click { locator, .. } | PlayStep::Hover { locator, .. }
            | PlayStep::ContextMenu { locator, .. } | PlayStep::LongPress { locator, .. }
            | PlayStep::Swipe { locator, .. } | PlayStep::Crown { locator, .. } => {
                if terminal {
                    reason = Some("Terminal frames run in keyboard-only Play mode.".into());
                } else if locator.is_empty() && matches!(step, PlayStep::Hover { .. }) {
                    self.run_hover(base, before_doc, None, &mut effects);
                } else {
                    let fallback;
                    let target = if locator.is_empty() && matches!(step,
                        PlayStep::ContextMenu { .. } | PlayStep::Swipe { .. } | PlayStep::Crown { .. })
                    {
                        let focus = self.focused.as_ref().filter(|_| !matches!(step, PlayStep::Swipe { .. }));
                        fallback = StepTarget::node(focus.unwrap_or(&self.current_frame));
                        &fallback
                    } else {
                        locator
                    };
                    match self.resolve_input(before_doc, target, matches!(step, PlayStep::Hover { .. })) {
                        Err(err) => reason = Some(err),
                        Ok(hit) => {
                            self.run_pointer(base, before_doc, &hit, step, &mut effects);
                            resolved_target = Some(hit);
                        }
                    }
                }
            }
            PlayStep::SetMode { mode, .. } => {
                let normalized = mode
                    .as_deref()
                    .map(str::trim)
                    .filter(|m| !m.is_empty())
                    .map(str::to_owned);
                self.mode = normalized;
            }
            PlayStep::Resize { width, height, .. } => {
                if !width.is_finite() || !height.is_finite() || *width <= 0.0 || *height <= 0.0 {
                    reason = Some("Resize width and height must be positive finite numbers.".into());
                } else {
                    let (w, h) = if let Some(constraints) = base
                        .nodes
                        .get(&self.current_frame)
                        .and_then(ResizeConstraints::for_window)
                    {
                        constraints.clamp(*width, *height)
                    } else {
                        (width.clamp(1.0, 8192.0), height.clamp(1.0, 8192.0))
                    };
                    self.sizes.insert(self.current_frame.clone(), (w, h));
                    self.viewport_override = Some((w, h));
                }
            }
            PlayStep::AdvanceTime { ms, .. } => {
                let end_ms = self.clock_ms.saturating_add(u64::from((*ms).min(3_600_000)));
                // Safety cap against zero-delay navigation ping-pong loops.
                for _ in 0..64 {
                    let next_due = self
                        .timers
                        .iter()
                        .filter(|t| t.due_ms <= end_ms)
                        .map(|t| t.due_ms)
                        .min();
                    let Some(due) = next_due else { break };
                    self.clock_ms = due;
                    let mut ready: Vec<PendingTimer> = Vec::new();
                    let mut keep: Vec<PendingTimer> = Vec::new();
                    for timer in std::mem::take(&mut self.timers) {
                        if timer.due_ms <= due {
                            ready.push(timer);
                        } else {
                            keep.push(timer);
                        }
                    }
                    self.timers = keep;
                    ready.sort_by_key(|t| (t.due_ms, t.order));
                    let frame_at_fire = self.current_frame.clone();
                    for timer in ready {
                        self.apply_actions(base, vec![timer.action], &mut effects);
                        if self.current_frame != frame_at_fire {
                            // Navigating replaced `self.timers` with the arriving frame's timers.
                            break;
                        }
                    }
                }
                self.clock_ms = end_ms;
            }
        }

        let changed_attributes = diff_attributes(base, &before_overlay, &self.overlay);
        let changed_texts = diff_texts(base, &before_overlay, &self.overlay);
        let (shown_nodes, hidden_nodes) = if trace && before_frame == self.current_frame {
            diff_visibility(before_doc, &self.materialize(base), &self.current_frame)
        } else {
            (Vec::new(), Vec::new())
        };
        let navigated_to = (self.current_frame != before_frame).then(|| self.current_frame.clone());
        let mode_changed = self.mode != before_mode;
        let viewport_changed = self.viewport_override != before_viewport;
        let focus_changed = (self.focused != before_focused || self.focus_visible != before_visible)
            && (matches!(step, PlayStep::Key { key, .. } if key == "Tab")
                || self.surface.as_ref().is_some_and(|s| before_focused.iter().chain(&self.focused).any(|id| s.focus.contains(id))));
        let hover_changed = before_hover != self.hovered && self.surface.as_ref()
            .is_some_and(|s| before_hover.iter().chain(&self.hovered).any(|id| s.hover.contains(id)));

        let other_action = navigated_to.is_some()
            || mode_changed
            || viewport_changed
            || !effects.opened_urls.is_empty()
            || !effects.animations.is_empty()
            || !effects.scrolled_to.is_empty();
        let action_changed = other_action || !changed_attributes.is_empty() || !changed_texts.is_empty();
        // A click may both dismiss an unrelated popup and run Press or Release.
        // Compare against dismissal alone so it cannot mask an authored response.
        let control_acted = if effects.dismissal.is_empty() {
            action_changed
        } else {
            before_overlay.apply_control_changes(base, effects.dismissal);
            other_action || self.overlay != before_overlay
        };

        let effect = if action_changed || focus_changed || hover_changed {
            StepEffect::Changed
        } else {
            StepEffect::Noop
        };

        TraceStepResult {
            index,
            step: step.clone(),
            resolved_target,
            effect,
            control_acted,
            reason,
            frame_id: self.current_frame.clone(),
            navigated_to,
            focused_node: self.focused.clone(),
            mode: self.mode.clone(),
            viewport: self.viewport_override.map(|(w, h)| [w, h]),
            clock_ms: self.clock_ms,
            changed_attributes,
            changed_texts,
            shown_nodes,
            hidden_nodes,
            opened_urls: effects.opened_urls,
            animations: effects.animations,
            scrolled_to: effects.scrolled_to,
            overflowing_nodes: Vec::new(),
            overflow_incomplete: false, overflow_error: None,
        }
    }

    fn bubble_actions(&self, live: &Document, id: Option<&str>, trigger: &Trigger) -> Vec<Action> {
        parent_chain(live, id, &self.current_frame)
            .into_iter()
            .flat_map(|node_id| live.interactions(&node_id))
            .filter(|item| &item.trigger == trigger)
            .map(|item| item.action)
            .collect()
    }

    fn direct_actions(&self, live: &Document, id: Option<&str>, trigger: &Trigger) -> Vec<Action> {
        id.into_iter()
            .flat_map(|node_id| live.interactions(node_id))
            .filter(|item| &item.trigger == trigger)
            .map(|item| item.action)
            .collect()
    }

    fn key_matches(
        &self,
        live: &Document,
        target: Option<&str>,
        key: &str,
        mods: KeyMods,
    ) -> (Vec<Action>, bool) {
        let mut actions = Vec::new();
        let mut explicit_modifiers = false;
        for id in parent_chain(live, target, &self.current_frame) {
            for item in live.interactions(&id) {
                if item.trigger.matches_key(key, mods) {
                    if let Trigger::KeyDown { modifiers, .. } = &item.trigger
                        && !modifiers.is_empty()
                    {
                        explicit_modifiers = true;
                    }
                    actions.push(item.action);
                }
            }
        }
        (actions, explicit_modifiers)
    }

    fn set_focus(
        &mut self,
        base: &Document,
        live: &Document,
        next: Option<NodeId>,
        effects: &mut StepContext<'_>,
    ) {
        if self.focused == next {
            return;
        }
        let mut actions = self.direct_actions(live, self.focused.as_deref(), &Trigger::Blur);
        actions.extend(self.direct_actions(live, next.as_deref(), &Trigger::Focus));
        self.focused = next;
        self.apply_actions(base, actions, effects);
    }

    fn run_pointer(&mut self, base: &Document, live: &Document, hit: &str, step: &PlayStep, effects: &mut StepContext<'_>) {
        let frame = self.current_frame.clone();
        match step {
            PlayStep::Click { .. } => self.run_click(base, live, hit, effects),
            PlayStep::Hover { .. } => self.run_hover(base, live, Some(hit), effects),
            PlayStep::ContextMenu { .. } => {
                self.apply_actions(base, self.bubble_actions(live, Some(hit), &Trigger::ContextMenu), effects);
            }
            PlayStep::LongPress { ms, .. } => {
                let held = ms.unwrap_or(crate::interactions::DEFAULT_LONG_PRESS_MS);
                let mut matched: Vec<_> = parent_chain(live, Some(hit), &frame).into_iter()
                    .flat_map(|id| live.interactions(&id))
                    .filter_map(|item| Some((item.trigger.long_press_ms()?, item.action)))
                    .filter(|(delay, _)| held >= *delay).collect();
                matched.sort_by_key(|(delay, _)| *delay);
                for (_, action) in matched {
                    self.apply_actions(base, vec![action], effects);
                    if self.current_frame != frame { break; }
                }
            }
            PlayStep::Swipe { direction, edge, .. } => {
                for id in parent_chain(live, Some(hit), &frame) {
                    let actions: Vec<_> = live.interactions(&id).into_iter().filter_map(|item| match item.trigger {
                        Trigger::Swipe { direction: d, edge: required } if d == *direction
                            && required.is_none_or(|e| *edge == Some(e)) => Some(item.action),
                        _ => None,
                    }).collect();
                    if !actions.is_empty() {
                        self.apply_actions(base, actions, effects);
                        break;
                    }
                }
            }
            PlayStep::Crown { direction, steps, .. } => {
                let trigger = Trigger::Crown { direction: *direction };
                for _ in 0..steps.unwrap_or(1).clamp(1, 20) {
                    let actions = self.bubble_actions(live, Some(hit), &trigger);
                    if actions.is_empty() { break; }
                    self.apply_actions(base, actions, effects);
                    if self.current_frame != frame || !can_activate_in(&self.materialize(base), &frame, hit) { break; }
                }
            }
            _ => {}
        }
    }

    fn run_click(
        &mut self,
        base: &Document,
        live: &Document,
        hit: &str,
        effects: &mut StepContext<'_>,
    ) {
        let frame = self.current_frame.clone();
        let press = self.bubble_actions(live, Some(hit), &Trigger::Press);
        let focus = parent_chain(live, Some(hit), &frame)
            .into_iter().find(|id| self.focusable(live, id));
        let refresh = !press.is_empty() || (self.focused != focus && self.tab_order_matters)
            || ((self.focused != focus || self.focus_visible)
                && self.surface.as_ref().is_some_and(|s| !s.focus.is_empty()));
        self.focus_visible = false;
        self.set_focus(base, live, focus, effects);
        if self.current_frame != frame { return; }
        self.apply_actions(base, press, effects);
        if self.current_frame != frame { return; }

        // Pointer up is a separate native event. Down may have disabled or hidden the target.
        let refreshed = refresh.then(|| self.refresh_input(base, effects));
        let live = refreshed.as_ref().unwrap_or(live);
        if !self.drawn(hit) || !can_activate_in(live, &frame, hit) { return; }
        let mut actions = self.bubble_actions(live, Some(hit), &Trigger::Release);
        let click = self.bubble_actions(live, Some(hit), &Trigger::Click);
        if click.is_empty() {
            self.activate_control(base, live, hit, effects);
        }
        actions.extend(click);
        self.apply_actions(base, actions, effects);
    }

    fn run_hover(
        &mut self,
        base: &Document,
        live: &Document,
        hit: Option<&str>,
        effects: &mut StepContext<'_>,
    ) {
        let prev = parent_chain(live, self.hovered.as_deref(), &self.current_frame);
        let next = parent_chain(live, hit, &self.current_frame);
        let mut actions = Vec::new();
        for id in prev.iter().filter(|id| !next.contains(id)) {
            actions.extend(self.direct_actions(live, Some(id), &Trigger::HoverOut));
        }
        for id in next.iter().rev().filter(|id| !prev.contains(id)) {
            actions.extend(self.direct_actions(live, Some(id), &Trigger::HoverIn));
        }
        let controls_rt = Controls::new(live, &self.current_frame);
        let hovers = controls_rt.hovers();
        if !hovers.is_empty() {
            let changes = controls_rt.hover(&hovers, hit);
            self.overlay.apply_control_changes(base, changes);
        }
        self.hovered = hit.map(str::to_owned);
        self.apply_actions(base, actions, effects);
    }

    fn run_key(
        &mut self,
        base: &Document,
        live: &Document,
        key: &str,
        modifiers: &[KeyModifier],
        effects: &mut StepContext<'_>,
    ) {
        let mods = KeyMods {
            meta: modifiers.contains(&KeyModifier::Meta),
            ctrl: modifiers.contains(&KeyModifier::Ctrl),
            alt: modifiers.contains(&KeyModifier::Alt),
            shift: modifiers.contains(&KeyModifier::Shift),
        };
        let focused = self
            .focused
            .clone()
            .filter(|id| self.focusable(live, id));
        let target = focused.as_deref().or_else(|| {
            can_activate_in(live, &self.current_frame, &self.current_frame)
                .then_some(self.current_frame.as_str())
        });

        if key == "Escape" {
            let terminal = is_terminal_frame(base, &self.current_frame, self.device);
            let esc_target = if !modifiers.is_empty() || terminal {
                target
            } else {
                focused.as_deref()
            };
            let (actions, _) = self.key_matches(live, esc_target, "Escape", mods);
            self.apply_actions(base, actions, effects);
            return;
        }

        if key == "Tab" {
            let frame_before = self.current_frame.clone();
            let (actions, explicit_modifiers) = self.key_matches(live, target, "Tab", mods);
            self.apply_actions(base, actions, effects);
            if self.current_frame == frame_before && !explicit_modifiers {
                let refreshed = self.refresh_input(base, effects);
                let index = refreshed.index();
                let focusables: Vec<NodeId> = tree_ids(&refreshed, &index, &self.current_frame)
                    .into_iter()
                    .filter(|id| self.focusable(&refreshed, id))
                    .collect();
                let cur = self
                    .focused
                    .as_ref()
                    .and_then(|id| focusables.iter().position(|x| x == id));
                let next = if focusables.is_empty() {
                    None
                } else if mods.shift {
                    Some(cur.map_or(focusables.len() - 1, |i| {
                        (i + focusables.len() - 1) % focusables.len()
                    }))
                } else {
                    Some(cur.map_or(0, |i| (i + 1) % focusables.len()))
                };
                self.focus_visible = true;
                self.set_focus(
                    base,
                    &refreshed,
                    next.and_then(|i| focusables.get(i)).cloned(),
                    effects,
                );
            }
            return;
        }

        let (mut actions, matched_modified) = self.key_matches(live, target, key, mods);
        let chord = mods.meta || mods.ctrl || mods.alt;
        if key == "ContextMenu" && actions.is_empty() && focused.is_some() {
            actions.extend(self.bubble_actions(live, focused.as_deref(), &Trigger::ContextMenu));
        }
        if let Some(id) = focused.filter(|_| !matched_modified) {
            if !chord
                && let Some(el) = live.element(&id)
                && Input::of(&el.tag, &el.attributes) == Some(Input::Range)
                && let Some(value) = RangeInput::from_attributes(&el.attributes).key_value(
                    key, self.surface.as_ref().map_or(attr(el, "dir") == "rtl", |s| s.rtl.contains(&id)))
            {
                self.overlay.set_attribute(base, &id, "value", Some(value));
            } else if !chord
                && let Some(el) = live.element(&id)
                && text_field(el)
                && !el.attributes.contains_key("readonly")
            {
                let current_val = el.attributes.get("value").cloned().unwrap_or_else(|| {
                    if el.tag != "textarea" { return String::new(); }
                    live.index().children(&id).iter().filter_map(|child| match live.nodes.get(child)? {
                        Node::Text(t) => Some(t.text.as_str()),
                        _ => None,
                    }).collect()
                });
                let next_val = if key == "Backspace" {
                    let mut chars: Vec<char> = current_val.chars().collect();
                    chars.pop();
                    Some(chars.into_iter().collect::<String>())
                } else if key == "Enter" && el.tag == "textarea" {
                    Some(format!("{current_val}\n"))
                } else if key.chars().count() == 1 {
                    Some(format!("{current_val}{key}"))
                } else {
                    None
                };
                if let Some(next_val) = next_val
                    && next_val != current_val
                {
                    let found = Controls::new(live, &self.current_frame).search(&id, &next_val);
                    self.overlay.apply_control_changes(base, found);
                    self.overlay.set_attribute(base, &id, "value", Some(next_val));
                }
            } else if !chord && matches!(key, "Enter" | " ") {
                let click = self.bubble_actions(live, Some(&id), &Trigger::Click);
                if click.is_empty() {
                    self.activate_control(base, live, &id, effects);
                }
                actions.extend(click);
            }
        }
        self.apply_actions(base, actions, effects);
    }

    fn activate_control(
        &mut self,
        base: &Document,
        live: &Document,
        hit: &str,
        effects: &mut StepContext<'_>,
    ) {
        let label_target = labelled_input(live, &self.current_frame, hit, |id| self.drawn(id));
        let start = label_target.as_deref().unwrap_or(hit);
        let index = live.index();
        for id in parent_chain(live, Some(start), &self.current_frame) {
            let Some(node) = live.element(&id) else {
                continue;
            };
            if !can_activate_in(live, &self.current_frame, &id) {
                return;
            }
            if let Some(input_kind) = Input::of(&node.tag, &node.attributes)
                && input_kind != Input::Range
            {
                let checked = self.overlay.attribute(base, &id, "checked").is_some();
                if input_kind == Input::Radio {
                    if let Some(name) = node.attributes.get("name") {
                        for other in tree_ids(live, &index, &self.current_frame) {
                            if live.element(&other).is_some_and(|e| {
                                e.tag == "input"
                                    && attr(e, "type") == "radio"
                                    && e.attributes.get("name") == Some(name)
                            }) {
                                self.overlay.set_attribute(base, &other, "checked", None);
                            }
                        }
                    }
                    self.overlay
                        .set_attribute(base, &id, "checked", Some(String::new()));
                } else {
                    self.overlay
                        .set_attribute(base, &id, "checked", (!checked).then(String::new));
                }
                return;
            }
            if is_valid_link(node)
                && let Some(href) = node.attributes.get("href")
            {
                effects.opened_urls.push(href.clone());
                return;
            }
        }
        let (changes, acted) = Controls::new(live, &self.current_frame).press_outcome(Some(hit));
        if !acted { effects.dismissal = changes.clone(); }
        self.overlay.apply_control_changes(base, changes);
    }

    // Measure each proposed arrival at its own viewport, even for multiple
    // navigations in a single clock step. A rejected arrival must not consume Back
    // history, reset focus or replace the current timers.
    fn enter_frame(&mut self, base: &Document, frame: NodeId, ctx: &StepContext<'_>) -> bool {
        if frame == self.current_frame || !base.is_top_level_frame(&frame) || base.hidden_by(&frame).is_some() {
            return false;
        }
        let mut dest = self.clone();
        dest.current_frame = frame;
        dest.reset_frame(base);
        if let Some(measure) = ctx.measure {
            let surface = measure(&dest, &dest.materialize(base));
            if !surface.drawn.contains(&dest.current_frame) { return false; }
            dest.surface = Some(Arc::new(surface));
        }
        *self = dest;
        true
    }

    fn apply_actions(
        &mut self,
        base: &Document,
        actions: Vec<Action>,
        effects: &mut StepContext<'_>,
    ) {
        for action in actions.into_iter().take(256) {
            match action {
                Action::Navigate { frame, .. } => {
                    let prev = self.current_frame.clone();
                    if self.enter_frame(base, frame, effects) {
                        self.trail.push(prev);
                    }
                }
                Action::Back => {
                    if let Some(prev) = self.trail.last().cloned()
                        && self.enter_frame(base, prev, effects)
                    {
                        self.trail.pop();
                    }
                }
                Action::SetAttribute { target, name, value } => {
                    if base.element(&target).is_some() {
                        self.overlay
                            .set_attribute(base, &target, &name.to_ascii_lowercase(), value);
                    }
                }
                Action::SetVariant { instance, prop, value } => {
                    self.overlay.set_variant(base, &instance, &prop, value);
                }
                Action::ToggleClass { target, class } => {
                    self.overlay.toggle_class(base, &target, &class);
                }
                Action::SetVariableMode { mode } => {
                    self.mode = Some(mode);
                }
                Action::PlayAnimation { target, name } => {
                    if base.element(&target).is_some() {
                        effects.animations.push(AnimationEvent { node_id: target, name });
                    }
                }
                Action::OpenUrl { url } if web_url(&url) => {
                    effects.opened_urls.push(url);
                }
                Action::OpenUrl { .. } => {}
                Action::ScrollTo { target } => {
                    if base.element(&target).is_some() {
                        effects.scrolled_to.push(target);
                    }
                }
            }
        }
    }
}

#[derive(Default)]
struct StepContext<'a> {
    measure: Option<&'a MeasurePlay<'a>>,
    dismissal: Vec<Change>,
    opened_urls: Vec<String>,
    animations: Vec<AnimationEvent>,
    scrolled_to: Vec<NodeId>,
}

fn inactive_reason(live: &Document, frame_id: &str, id: &str) -> String {
    let chain = parent_chain(live, Some(id), frame_id);
    for node_id in chain {
        if live.hidden_by(&node_id).is_some() {
            return format!("Target \"{id}\" is layer-hidden (by \"{node_id}\").");
        }
        if let Some(el) = live.element(&node_id) {
            if el.attributes.contains_key("hidden") {
                return format!("Target \"{id}\" is hidden (by \"{node_id}\").");
            }
            if controls::is_disabled_element(el) {
                return format!("Target \"{id}\" is disabled (by \"{node_id}\").");
            }
        }
    }
    format!("Target \"{id}\" is not activatable.")
}

fn diff_attributes(
    base: &Document,
    before: &RuntimeOverlay,
    after: &RuntimeOverlay,
) -> Vec<AttributeDiff> {
    let mut keys: BTreeSet<&(NodeId, String)> = BTreeSet::new();
    keys.extend(before.attributes.keys());
    keys.extend(after.attributes.keys());
    let mut out = Vec::new();
    for (node_id, name) in keys {
        let old = before.attribute(base, node_id, name).map(str::to_owned);
        let new = after.attribute(base, node_id, name).map(str::to_owned);
        if old != new {
            out.push(AttributeDiff {
                node_id: node_id.clone(),
                name: name.clone(),
                before: old,
                after: new,
            });
        }
    }
    out
}

fn diff_texts(base: &Document, before: &RuntimeOverlay, after: &RuntimeOverlay) -> Vec<TextDiff> {
    let mut ids: BTreeSet<&NodeId> = BTreeSet::new();
    ids.extend(before.texts.keys());
    ids.extend(after.texts.keys());
    let mut out = Vec::new();
    for id in ids {
        let base_text = match base.nodes.get(id) {
            Some(Node::Text(t)) => t.text.as_str(),
            _ => "",
        };
        let old = before.texts.get(id).map(String::as_str).unwrap_or(base_text);
        let new = after.texts.get(id).map(String::as_str).unwrap_or(base_text);
        if old != new {
            out.push(TextDiff {
                node_id: id.clone(),
                before: old.to_owned(),
                after: new.to_owned(),
            });
        }
    }
    out
}

fn diff_visibility(before: &Document, after: &Document, frame_id: &str) -> (Vec<NodeId>, Vec<NodeId>) {
    let index = after.index();
    let ids = tree_ids(after, &index, frame_id);
    let mut shown_set: HashSet<NodeId> = HashSet::new();
    let mut hidden_set: HashSet<NodeId> = HashSet::new();
    for id in &ids {
        if id == frame_id || after.element(id).is_none() {
            continue;
        }
        let was_hidden = is_element_html_hidden(before, frame_id, id);
        let now_hidden = is_element_html_hidden(after, frame_id, id);
        if was_hidden && !now_hidden {
            shown_set.insert(id.clone());
        } else if !was_hidden && now_hidden {
            hidden_set.insert(id.clone());
        }
    }
    // Keep only outermost elements whose visibility flipped so subtrees stay concise.
    let outermost = |set: &HashSet<NodeId>| -> Vec<NodeId> {
        ids.iter()
            .filter(|id| {
                set.contains(*id)
                    && !parent_chain(after, Some(id.as_str()), frame_id)
                        .into_iter()
                        .skip(1)
                        .any(|anc| set.contains(&anc))
            })
            .cloned()
            .collect()
    };
    (outermost(&shown_set), outermost(&hidden_set))
}

/// Runs a deterministic sequence of Play steps against `doc`.
pub fn run_trace(doc: &Document, options: &TraceOptions) -> Result<TraceOutput, String> {
    run_trace_in(doc, options, None)
}

/// Run with a native layout callback so targeting follows the displayed controls.
pub fn run_trace_in(doc: &Document, options: &TraceOptions, measure: Option<&MeasurePlay<'_>>) -> Result<TraceOutput, String> {
    if options.steps.is_empty() || options.steps.len() > MAX_TRACE_STEPS {
        return Err(format!(
            "Pass between 1 and {MAX_TRACE_STEPS} steps in `steps`."
        ));
    }
    let (start_frame, _, _) = resolve_start_scope(doc, options.root_id.as_deref())?;
    let mut session = PlaySession::new(doc, start_frame.clone(), options.device)?;
    let initial_session = session.clone();

    let mut step_results = Vec::with_capacity(options.steps.len());
    let mut step_sessions = Vec::with_capacity(options.steps.len());
    let mut changed_steps = 0usize;
    let mut noop_steps = 0usize;
    let mut navigations = 0usize;

    for (i, step) in options.steps.iter().enumerate() {
        let live = session.materialize(doc);
        session.surface = measure.map(|layout| Arc::new(layout(&session, &live)));
        let res = session.execute_in(doc, &live, i, step, true, measure);
        session.surface = None;
        match res.effect {
            StepEffect::Changed => changed_steps += 1,
            StepEffect::Noop => noop_steps += 1,
        }
        if res.navigated_to.is_some() {
            navigations += 1;
        }
        step_results.push(res);
        step_sessions.push(session.clone());
    }

    let result = TraceResult {
        start_frame_id: start_frame,
        final_frame_id: session.current_frame.clone(),
        final_focused_node: session.focused.clone(),
        final_mode: session.mode.clone(),
        final_clock_ms: session.clock_ms,
        summary: TraceSummary {
            total_steps: step_results.len(),
            changed_steps,
            noop_steps,
            navigations,
            overflow_steps: 0,
        },
        steps: step_results,
    };

    Ok(TraceOutput { result, initial_session, step_sessions })
}

#[derive(Clone)]
struct CandidateInput {
    step: PlayStep,
    control_id: Option<NodeId>,
    /// True if this control is a candidate for `deadControls` reporting.
    track_dead: bool,
    /// True for unbound button/tab probes that should not be masked by floating popup dismissal.
    unbound_probe: bool,
    dead_reason: &'static str,
}

fn collect_candidates(
    base: &Document,
    live: &Document,
    session: &PlaySession,
    scope: Option<&HashSet<NodeId>>,
    inputs: &BTreeSet<InputKind>,
) -> Vec<CandidateInput> {
    let index = live.index();
    let frame_id = &session.current_frame;
    let terminal = is_terminal_frame(base, frame_id, session.device);
    let controls_rt = Controls::new(live, frame_id);
    let hovers: HashMap<NodeId, NodeId> = controls_rt.hovers().into_iter().collect();

    let in_scope = |id: &str| scope.is_none_or(|set| set.contains(id));
    let is_static_opted_out = |id: &str| {
        parent_chain(live, Some(id), frame_id)
            .into_iter()
            .any(|anc| live.element(&anc).is_some_and(has_static_opt_out))
    };

    let mut out = Vec::new();
    // Keep visual probes after authored interactions and built-in controls.
    let mut visual = Vec::new();
    let mut needs_tab = false;
    let mut clicked_nodes: HashSet<NodeId> = HashSet::new();
    let mut hovered_nodes: HashSet<NodeId> = HashSet::new();
    let mut seen_keys: HashSet<(NodeId, String, Vec<KeyModifier>)> = HashSet::new();
    let mut seen_context: HashSet<NodeId> = HashSet::new();
    let mut seen_long_press: HashSet<(NodeId, Option<u32>)> = HashSet::new();
    let mut seen_swipes: HashSet<(NodeId, SwipeDirection, Option<SwipeEdge>)> = HashSet::new();
    let mut seen_crowns: HashSet<(NodeId, CrownDirection)> = HashSet::new();

    for id in tree_ids(live, &index, frame_id) {
        if !in_scope(&id) {
            continue;
        }
        let Some(el) = live.element(&id) else {
            continue;
        };
        if !session.drawn(&id) || is_element_html_hidden(live, frame_id, &id) {
            continue;
        }
        let enabled = can_activate_in(live, frame_id, &id);
        let static_opt_out = is_static_opted_out(&id);
        let explicit = live.interactions(&id);
        let focus_trigger = explicit.iter().any(|i| matches!(i.trigger, Trigger::Focus | Trigger::Blur));
        let css_focus = session.surface.as_ref().is_some_and(|s| s.focus.contains(&id));
        let css_hover = session.surface.as_ref().is_some_and(|s| s.hover.contains(&id));
        if (focus_trigger || css_focus) && session.focusable(live, &id) && inputs.contains(&InputKind::Key) {
            needs_tab = true;
        }

        // 1. Explicit triggers on this element.
        for item in &explicit {
            if !enabled && !matches!(item.trigger, Trigger::HoverIn | Trigger::HoverOut) { continue; }
            match &item.trigger {
                Trigger::Click | Trigger::Press | Trigger::Release | Trigger::Focus | Trigger::Blur if !terminal && inputs.contains(&InputKind::Click) => {
                    if clicked_nodes.insert(id.clone()) {
                        out.push(CandidateInput {
                            step: PlayStep::Click {
                                locator: StepTarget::node(id.clone()),
                                capture: false,
                            },
                            control_id: Some(id.clone()),
                            track_dead: !static_opt_out && !matches!(item.trigger, Trigger::Blur | Trigger::Focus),
                            unbound_probe: false,
                            dead_reason: "Explicit click interaction produced no state change.",
                        });
                    }
                }
                Trigger::HoverIn | Trigger::HoverOut if !terminal && inputs.contains(&InputKind::Hover) => {
                    if hovered_nodes.insert(id.clone()) {
                        out.push(CandidateInput {
                            step: PlayStep::Hover {
                                locator: StepTarget::node(id.clone()),
                                capture: false,
                            },
                            control_id: Some(id.clone()),
                            track_dead: !static_opt_out && item.trigger != Trigger::HoverOut,
                            unbound_probe: false,
                            dead_reason: "Explicit hoverIn interaction produced no state change.",
                        });
                    }
                }
                Trigger::KeyDown { key, modifiers } if inputs.contains(&InputKind::Key) => {
                    let locator = if id == *frame_id {
                        StepTarget::default()
                    } else if let Some(target) = tree_ids(live, &index, &id).into_iter()
                        .find(|child| in_scope(child) && session.focusable(live, child)) {
                        StepTarget::node(target)
                    } else {
                        continue;
                    };
                    if seen_keys.insert((id.clone(), key.clone(), modifiers.clone())) {
                        out.push(CandidateInput {
                            step: PlayStep::Key {
                                key: key.clone(),
                                modifiers: modifiers.clone(),
                                locator,
                                capture: false,
                            },
                            control_id: Some(id.clone()),
                            track_dead: !static_opt_out && id != *frame_id,
                            unbound_probe: false,
                            dead_reason: "Explicit keyDown interaction produced no state change.",
                        });
                    }
                }
                Trigger::ContextMenu if !terminal && inputs.contains(&InputKind::ContextMenu) => {
                    if seen_context.insert(id.clone()) {
                        out.push(CandidateInput {
                            step: PlayStep::ContextMenu {
                                locator: StepTarget::node(id.clone()),
                                capture: false,
                            },
                            control_id: Some(id.clone()),
                            track_dead: !static_opt_out,
                            unbound_probe: false,
                            dead_reason: "Explicit contextMenu interaction produced no state change.",
                        });
                    }
                }
                Trigger::LongPress { ms } if !terminal && inputs.contains(&InputKind::LongPress) => {
                    if seen_long_press.insert((id.clone(), *ms)) {
                        out.push(CandidateInput {
                            step: PlayStep::LongPress {
                                locator: StepTarget::node(id.clone()),
                                ms: *ms,
                                capture: false,
                            },
                            control_id: Some(id.clone()),
                            track_dead: !static_opt_out,
                            unbound_probe: false,
                            dead_reason: "Explicit longPress interaction produced no state change.",
                        });
                    }
                }
                Trigger::Swipe { direction, edge }
                    if !terminal && inputs.contains(&InputKind::Swipe) =>
                {
                    if seen_swipes.insert((id.clone(), *direction, *edge)) {
                        out.push(CandidateInput {
                            step: PlayStep::Swipe {
                                direction: *direction,
                                edge: *edge,
                                locator: StepTarget::node(id.clone()),
                                capture: false,
                            },
                            control_id: Some(id.clone()),
                            track_dead: !static_opt_out && id != *frame_id,
                            unbound_probe: false,
                            dead_reason: "Explicit swipe interaction produced no state change.",
                        });
                    }
                }
                Trigger::Crown { direction } if !terminal && inputs.contains(&InputKind::Crown) => {
                    if seen_crowns.insert((id.clone(), *direction)) {
                        out.push(CandidateInput {
                            step: PlayStep::Crown {
                                direction: *direction,
                                steps: None,
                                locator: StepTarget::node(id.clone()),
                                capture: false,
                            },
                            control_id: Some(id.clone()),
                            track_dead: !static_opt_out && id != *frame_id,
                            unbound_probe: false,
                            dead_reason: "Explicit crown interaction produced no state change.",
                        });
                    }
                }
                _ => {}
            }
        }

        // 2. Implicit built-in controls (only when not terminal).
        if !terminal {
            let input = Input::of(&el.tag, &el.attributes);
            if input == Some(Input::Range) && inputs.contains(&InputKind::Key) && session.focusable(live, &id) {
                // Two single-step directions plus the endpoints, independent of the number of ticks.
                for key in ["ArrowLeft", "ArrowRight", "Home", "End"] {
                    if seen_keys.insert((id.clone(), key.into(), Vec::new())) {
                        out.push(CandidateInput {
                            step: PlayStep::Key {
                                key: key.into(), modifiers: Vec::new(),
                                locator: StepTarget::node(id.clone()), capture: false,
                            },
                            control_id: Some(id.clone()),
                            track_dead: !static_opt_out,
                            unbound_probe: false,
                            dead_reason: "Range keys produced no value change. Check min, max and step.",
                        });
                    }
                }
            }
            let is_native_toggle = input.is_some_and(|kind| kind != Input::Range);
            let is_implicit = controls::is_control(el) || is_native_toggle
                || matches!(attr(el, "role"), "menuitem" | "option");
            let is_button_or_tab = el.tag.eq_ignore_ascii_case("button")
                || matches!(attr(el, "role"), "button" | "tab");
            let focus_click = css_focus && session.focusable(live, &id);
            if enabled && inputs.contains(&InputKind::Click)
                && (is_implicit || is_button_or_tab || focus_click)
                && clicked_nodes.insert(id.clone())
            {
                // CSS focus may change the layout without giving a button an action.
                let unbound = !is_implicit && is_button_or_tab && !static_opt_out
                    && !is_valid_link(el) && explicit.is_empty()
                    && !parent_chain(live, Some(&id), frame_id).into_iter().skip(1).any(|anc| {
                        live.interactions(&anc).iter().any(|item| {
                            matches!(item.trigger, Trigger::Click | Trigger::Press | Trigger::Release)
                        }) || live.element(&anc).is_some_and(|e| {
                            controls::is_control(e)
                                || Input::of(&e.tag, &e.attributes).is_some()
                                || is_valid_link(e)
                        })
                    });
                if is_implicit || unbound || focus_click {
                    let candidates = if is_implicit { &mut out } else { &mut visual };
                    candidates.push(CandidateInput {
                        step: PlayStep::Click { locator: StepTarget::node(id.clone()), capture: false },
                        control_id: Some(id.clone()),
                        track_dead: is_implicit && !static_opt_out,
                        unbound_probe: unbound,
                        dead_reason: if unbound {
                            "No explicit interaction or built-in control behavior."
                        } else {
                            "Built-in control produced no state change (check aria-controls, data-state, or click shadowing)."
                        },
                    });
                }
            }
            if inputs.contains(&InputKind::Hover)
                && (css_hover || hovers.get(&id).and_then(|target| live.element(target)).is_some_and(controls::is_floating))
                && hovered_nodes.insert(id.clone())
            {
                let candidates = if hovers.contains_key(&id) { &mut out } else { &mut visual };
                candidates.push(CandidateInput {
                    step: PlayStep::Hover {
                        locator: StepTarget::node(id.clone()),
                        capture: false,
                    },
                    control_id: Some(id.clone()),
                    track_dead: !static_opt_out && hovers.contains_key(&id),
                    unbound_probe: false,
                    dead_reason: "Hover tooltip/menu trigger produced no state change.",
                });
            }
        }
    }

    // Focus and hover can change the next input even when no attributes changed.
    let mut movement = |step| out.push(CandidateInput {
        step, control_id: None, track_dead: false, unbound_probe: false, dead_reason: "",
    });
    if needs_tab && scope.is_none() {
        movement(PlayStep::Key { locator: StepTarget::default(), key: "Tab".into(), modifiers: vec![], capture: false });
    }
    if !terminal && session.hovered.is_some() && inputs.contains(&InputKind::Hover) {
        movement(PlayStep::Hover { locator: StepTarget::default(), capture: false });
    }
    if !terminal && inputs.contains(&InputKind::Click) && in_scope(frame_id) && !clicked_nodes.contains(frame_id)
        && session.focused.as_ref().is_some_and(|id| live.interactions(id).iter().any(|item| item.trigger == Trigger::Blur))
    {
        movement(PlayStep::Click { locator: StepTarget::node(frame_id), capture: false });
    }

    // Pending AfterDelay timers in this frame.
    if inputs.contains(&InputKind::Delay) && !session.timers.is_empty() {
        let mut due_times: Vec<u64> = session
            .timers
            .iter()
            .filter(|t| in_scope(&t.node_id))
            .map(|t| t.due_ms)
            .collect();
        due_times.sort_unstable();
        due_times.dedup();
        for due in due_times {
            let delta = due.saturating_sub(session.clock_ms).min(3_600_000) as u32;
            out.push(CandidateInput {
                step: PlayStep::AdvanceTime { ms: delta, capture: false },
                control_id: None,
                track_dead: false,
                unbound_probe: false,
                dead_reason: "",
            });
        }
    }

    out.extend(visual);
    out
}

/// Explores reachable Play states via bounded BFS starting from `options.root_id` (or the first
/// playable top-level frame).
pub fn explore(doc: &Document, options: &ExploreOptions) -> Result<ExploreOutput, String> {
    explore_in(doc, options, None)
}

/// Measure the live surface once per expanded state, shared by its candidate inputs.
pub fn explore_in(doc: &Document, options: &ExploreOptions, measure: Option<&MeasurePlay<'_>>) -> Result<ExploreOutput, String> {
    let max_states = options.max_states.clamp(1, MAX_STATES_LIMIT);
    let max_depth = options.max_depth.clamp(1, MAX_DEPTH_LIMIT);
    let (start_frame, scope_frames, subtree_scope) =
        resolve_start_scope(doc, options.root_id.as_deref())?;

    let initial = PlaySession::new(doc, start_frame.clone(), options.device)?;
    let initial_key = initial.state_key(doc);

    let mut seen: HashMap<StateKey, usize> = HashMap::new();
    seen.insert(initial_key, 0);

    let mut sessions: Vec<PlaySession> = vec![initial];
    let mut states: Vec<DiscoveredState> = vec![DiscoveredState {
        id: "s0".into(),
        frame_id: start_frame.clone(),
        frame_name: doc.layer_name(&start_frame),
        depth: 0,
        path: Vec::new(),
        mode: None,
        changed_attributes: Vec::new(),
        shown_nodes: Vec::new(),
        hidden_nodes: Vec::new(),
        overflowing_nodes: Vec::new(),
        overflow_incomplete: false, overflow_error: None,
    }];

    let mut queue = VecDeque::from([(0usize, false)]);

    let mut transitions: Vec<StateTransition> = Vec::new();
    let mut no_op_interactions: Vec<NoOpInteraction> = Vec::new();

    // Per-control tracking for dead-control detection: (frame_id, node_id) -> (ever_changed, reason)
    let mut control_outcomes: BTreeMap<(NodeId, NodeId), (bool, &'static str)> = BTreeMap::new();

    let mut truncated = false;
    let mut truncation_reason: Option<String> = None;

    let empty_overlay = RuntimeOverlay::default();
    let mut frames_with_exit = HashSet::new();
    let mut states_with_exit = HashSet::new();
    let mut ever_visible = HashSet::new();

    while let Some((state_idx, _)) = queue.pop_front() {
        let state_depth = states[state_idx].depth;
        let state_id = states[state_idx].id.clone();
        let state_frame = states[state_idx].frame_id.clone();
        let mut session = sessions[state_idx].clone();
        let live = session.materialize(doc);
        session.surface = measure.map(|layout| Arc::new(layout(&session, &live)));
        let key = session.state_key(doc);
        for id in tree_ids(&live, &live.index(), &state_frame) {
            if live.element(&id).is_some() && session.drawn(&id)
                && !is_element_html_hidden(&live, &state_frame, &id)
            {
                ever_visible.insert(id);
            }
        }
        let candidates = collect_candidates(doc, &live, &session, subtree_scope.as_ref(), &options.inputs);

        let mut pending_action = queue.iter().any(|&(_, action)| action);
        for cand in candidates {
            if cand.unbound_probe {
                if let Some(cid) = &cand.control_id {
                    control_outcomes
                        .entry((state_frame.clone(), cid.clone()))
                        .or_insert((false, cand.dead_reason));
                }
                // Only skip execution when clicking cannot introduce a focus state.
                if !session.tab_order_matters && session.surface.as_ref().is_none_or(|s| s.focus.is_empty()) {
                    if no_op_interactions.len() < 128 {
                        no_op_interactions.push(NoOpInteraction {
                            state_id: state_id.clone(),
                            frame_id: state_frame.clone(),
                            input: cand.step,
                            reason: Some(cand.dead_reason.into()),
                        });
                    }
                    continue;
                }
            }
            let mut next_session = session.clone();
            let step_res = next_session.execute_in(doc, &live, 0, &cand.step, false, measure);
            let next_key = next_session.state_key(doc);
            let changed = step_res.effect == StepEffect::Changed;
            let progressed = next_key != key;
            if progressed { states_with_exit.insert(state_id.clone()); }
            if next_session.current_frame != state_frame { frames_with_exit.insert(state_frame.clone()); }

            if cand.track_dead
                && let Some(cid) = &cand.control_id
            {
                let entry = control_outcomes
                    .entry((state_frame.clone(), cid.clone()))
                    .or_insert((false, cand.dead_reason));
                if step_res.control_acted {
                    entry.0 = true;
                }
            }

            if !changed && !progressed {
                if no_op_interactions.len() < 128 {
                    no_op_interactions.push(NoOpInteraction {
                        state_id: state_id.clone(),
                        frame_id: state_frame.clone(),
                        input: cand.step,
                        reason: step_res.reason,
                    });
                }
                continue;
            }

            // With a functional successor waiting, leave room for its next steps.
            // Otherwise a generic button:hover rule can use the entire budget at depth 1.
            let reserve = if pending_action && !step_res.control_acted
                && matches!(cand.step, PlayStep::Hover { .. } | PlayStep::Click { .. })
            {
                max_depth.saturating_sub(state_depth + 1).min(max_states / 2)
            } else { 0 };
            let target_idx = if let Some(&existing) = seen.get(&next_key) {
                existing
            } else if state_depth >= max_depth {
                truncated = true;
                if truncation_reason.is_none() {
                    truncation_reason = Some("maxDepth".into());
                }
                continue;
            } else if states.len() >= max_states - reserve {
                truncated = true;
                truncation_reason = Some("maxStates".into());
                continue;
            } else {
                let new_idx = states.len();
                let new_id = format!("s{new_idx}");
                let mut path = states[state_idx].path.clone();
                path.push(cand.step.clone());
                let next_doc = next_session.materialize(doc);
                let (shown_nodes, hidden_nodes) =
                    diff_visibility(doc, &next_doc, &next_session.current_frame);
                let changed_attributes =
                    diff_attributes(doc, &empty_overlay, &next_session.overlay);
                seen.insert(next_key, new_idx);
                states.push(DiscoveredState {
                    id: new_id,
                    frame_id: next_session.current_frame.clone(),
                    frame_name: doc.layer_name(&next_session.current_frame),
                    depth: state_depth + 1,
                    path,
                    mode: next_session.mode.clone(),
                    changed_attributes,
                    shown_nodes,
                    hidden_nodes,
                    overflowing_nodes: Vec::new(),
                    overflow_incomplete: false, overflow_error: None,
                });
                next_session.surface = None;
                sessions.push(next_session);
                pending_action |= step_res.control_acted;
                queue.push_back((new_idx, step_res.control_acted));
                new_idx
            };

            transitions.push(StateTransition {
                from: state_id.clone(),
                to: states[target_idx].id.clone(),
                input: cand.step,
                effect: step_res.effect,
                navigated_to: step_res.navigated_to,
                opened_urls: step_res.opened_urls,
                animations: step_res.animations,
            });
        }
    }

    // 1. Dead controls: controls tried in at least one state that never changed anything.
    let mut dead_controls = Vec::new();
    for ((frame_id, node_id), (ever_changed, reason)) in control_outcomes {
        if ever_changed {
            continue;
        }
        let Some(el) = doc.element(&node_id) else {
            continue;
        };
        dead_controls.push(DeadControl {
            node_id: node_id.clone(),
            frame_id,
            name: doc.layer_name(&node_id),
            tag: el.tag.clone(),
            role: el.attributes.get("role").cloned(),
            reason: reason.into(),
        });
    }

    // 2. Hidden-never-shown subtrees across all visited frames.
    let visited_frames: BTreeSet<NodeId> = states.iter().map(|s| s.frame_id.clone()).collect();
    let index = doc.index();
    let mut hidden_never_shown = Vec::new();
    for frame_id in &visited_frames {
        let mut hidden_roots: HashSet<NodeId> = HashSet::new();
        let frame_ids = tree_ids(doc, &index, frame_id);
        for id in &frame_ids {
            if id == frame_id {
                continue;
            }
            if subtree_scope.as_ref().is_some_and(|set| !set.contains(id)) {
                continue;
            }
            if doc.hidden_by(id).is_some() {
                continue;
            }
            let Some(el) = doc.element(id) else {
                continue;
            };
            if !el.attributes.contains_key("hidden") {
                continue;
            }
            let opted_out = parent_chain(doc, Some(id), frame_id)
                .into_iter()
                .any(|anc| doc.element(&anc).is_some_and(has_static_opt_out));
            if opted_out {
                continue;
            }
            if !ever_visible.contains(id) {
                hidden_roots.insert(id.clone());
            }
        }
        for id in &frame_ids {
            if !hidden_roots.contains(id) {
                continue;
            }
            let nested = parent_chain(doc, Some(id), frame_id)
                .into_iter()
                .skip(1)
                .any(|anc| hidden_roots.contains(&anc));
            if nested {
                continue;
            }
            if let Some(el) = doc.element(id) {
                hidden_never_shown.push(HiddenNeverShown {
                    node_id: id.clone(),
                    frame_id: frame_id.clone(),
                    name: doc.layer_name(id),
                    tag: el.tag.clone(),
                    role: el.attributes.get("role").cloned(),
                });
            }
        }
    }

    // 3. Navigation traps:
    //    (a) In multi-frame flows, any visited frame with no outgoing transition to another frame.
    //    (b) Any reached state (depth > 0) with zero outgoing transitions to any other state.
    let mut navigation_traps = Vec::new();
    if visited_frames.len() > 1 {
        for frame_id in &visited_frames {
            if !frames_with_exit.contains(frame_id) {
                let state_ids: Vec<String> = states
                    .iter()
                    .filter(|s| s.frame_id == *frame_id)
                    .map(|s| s.id.clone())
                    .collect();
                let frame_name = doc.layer_name(frame_id);
                navigation_traps.push(NavigationTrap {
                    kind: "deadEndFrame".into(),
                    frame_id: frame_id.clone(),
                    frame_name: frame_name.clone(),
                    state_ids,
                    message: format!(
                        "Frame \"{frame_name}\" ({frame_id}) has no navigate or back transition to leave it."
                    ),
                });
            }
        }
    }
    let dead_end_frame_ids: HashSet<NodeId> = navigation_traps
        .iter()
        .map(|t| t.frame_id.clone())
        .collect();
    for state in &states {
        if state.depth > 0
            && state.depth < max_depth
            && !states_with_exit.contains(&state.id)
            && !dead_end_frame_ids.contains(&state.frame_id)
        {
            navigation_traps.push(NavigationTrap {
                kind: "trappedState".into(),
                frame_id: state.frame_id.clone(),
                frame_name: state.frame_name.clone(),
                state_ids: vec![state.id.clone()],
                message: format!(
                    "State \"{}\" in frame \"{}\" has no outgoing transition to leave it.",
                    state.id, state.frame_name
                ),
            });
        }
    }

    // 4. Unreachable frames in scope (excluding layer-hidden frames).
    let mut unreachable_frames = Vec::new();
    let mut visible_scope_frames = 0usize;
    for frame_id in &scope_frames {
        if doc.hidden_by(frame_id).is_some() {
            continue;
        }
        visible_scope_frames += 1;
        if !visited_frames.contains(frame_id) {
            let page_id = doc
                .nodes
                .get(frame_id)
                .and_then(Node::parent_id)
                .filter(|p| doc.is_page_node(p))
                .map(str::to_owned);
            unreachable_frames.push(UnreachableFrame {
                frame_id: frame_id.clone(),
                name: doc.layer_name(frame_id),
                page_id,
            });
        }
    }

    let summary = ExploreSummary {
        start_frame_id: start_frame,
        states: states.len(),
        transitions: transitions.len(),
        visited_frames: visited_frames.len(),
        total_frames: visible_scope_frames.max(visited_frames.len()),
        unreachable_frames: unreachable_frames.len(),
        dead_controls: dead_controls.len(),
        hidden_never_shown: hidden_never_shown.len(),
        navigation_traps: navigation_traps.len(),
        overflow_states: 0,
        truncated,
        truncation_reason,
    };

    Ok(ExploreOutput {
        result: ExploreResult {
            summary,
            states,
            transitions,
            dead_controls,
            no_op_interactions,
            hidden_never_shown,
            navigation_traps,
            unreachable_frames,
        },
        state_sessions: sessions,
    })
}

impl Document {
    pub fn explore_play(&self, options: &ExploreOptions) -> Result<ExploreOutput, String> {
        explore(self, options)
    }

    pub fn run_play_trace(&self, options: &TraceOptions) -> Result<TraceOutput, String> {
        run_trace(self, options)
    }
}
