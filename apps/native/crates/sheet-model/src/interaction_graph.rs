//! Effective prototype interaction graph and dual-engine diagnostics.
//!
//! Combines Sheet's two prototype engines — explicit `data-sheet-interactions` records and
//! implicit `controls.rs` / `interaction_runtime.js` ARIA/`data-state` behaviors — using the
//! same nearest-ancestor `aria-controls` scoping and `!authored(event.target)` precedence as Play.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use serde::{Deserialize, Serialize};

use crate::components::PropKind;
use crate::controls::{self, Controls, Input};
use crate::interactions::{self, Action, Interaction, Trigger};
use crate::{Document, ElementNode, Index, Node, NodeId};

/// Opts an element (and its subtree) out of unbound-button and static-tablist warnings.
pub const STATIC_ATTRIBUTE: &str = "data-sheet-static";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GraphOptions {
    pub include_implicit: bool,
    pub include_hidden: bool,
    pub include_unbound: bool,
}

impl Default for GraphOptions {
    fn default() -> Self {
        Self {
            include_implicit: true,
            include_hidden: true,
            include_unbound: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Engine {
    Explicit,
    Implicit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DiagnosticCode {
    DanglingAriaControls,
    InvalidNavigateTarget,
    NonTopLevelNavigateTarget,
    MissingActionTarget,
    InvalidVariantTarget,
    InvalidInteractionsAttribute,
    InvalidDataState,
    ShadowedImplicitControl,
    UnreachableHiddenSubtree,
    PopoverMissingAbsolutePosition,
    UnboundButton,
    StaticTablistItem,
}

impl DiagnosticCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DanglingAriaControls => "danglingAriaControls",
            Self::InvalidNavigateTarget => "invalidNavigateTarget",
            Self::NonTopLevelNavigateTarget => "nonTopLevelNavigateTarget",
            Self::MissingActionTarget => "missingActionTarget",
            Self::InvalidVariantTarget => "invalidVariantTarget",
            Self::InvalidInteractionsAttribute => "invalidInteractionsAttribute",
            Self::InvalidDataState => "invalidDataState",
            Self::ShadowedImplicitControl => "shadowedImplicitControl",
            Self::UnreachableHiddenSubtree => "unreachableHiddenSubtree",
            Self::PopoverMissingAbsolutePosition => "popoverMissingAbsolutePosition",
            Self::UnboundButton => "unboundButton",
            Self::StaticTablistItem => "staticTablistItem",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum UnboundKind {
    Button,
    StaticTablistItem,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphSummary {
    pub frames: usize,
    pub playable_frames: usize,
    pub controls: usize,
    pub explicit_controls: usize,
    pub implicit_controls: usize,
    pub transitions: usize,
    pub unbound_controls: usize,
    pub errors: usize,
    pub warnings: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameSummary {
    pub frame_id: NodeId,
    pub page_id: Option<NodeId>,
    pub name: String,
    pub playable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShadowingBinding {
    pub node_id: NodeId,
    pub interaction_id: String,
    pub ancestor: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ControlTransition {
    pub engine: Engine,
    pub effective: bool,
    pub valid: bool,
    pub trigger: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger_detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interaction_id: Option<String>,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aria_controls: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub details: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedControl {
    pub node_id: NodeId,
    pub frame_id: NodeId,
    pub name: String,
    pub tag: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    pub engines: Vec<Engine>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub widget: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub disabled: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shadowed: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shadowed_by: Vec<ShadowingBinding>,
    pub transitions: Vec<ControlTransition>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnboundControl {
    pub node_id: NodeId,
    pub frame_id: NodeId,
    pub name: String,
    pub tag: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    pub kind: UnboundKind,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Diagnostic {
    pub severity: Severity,
    pub code: DiagnosticCode,
    pub node_id: NodeId,
    pub frame_id: NodeId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub related_node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interaction_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attribute: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InteractionGraph {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_id: Option<NodeId>,
    pub summary: GraphSummary,
    pub frames: Vec<FrameSummary>,
    pub controls: Vec<ResolvedControl>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unbound_controls: Option<Vec<UnboundControl>>,
    pub diagnostics: Vec<Diagnostic>,
}

fn attr<'a>(e: &'a ElementNode, name: &str) -> &'a str {
    e.attributes.get(name).map_or("", String::as_str)
}

pub(crate) fn text_field(e: &ElementNode) -> bool {
    e.tag == "textarea"
        || (e.tag == "input"
            && matches!(
                e.attributes.get("type").map(String::as_str).unwrap_or("text"),
                "text" | "search" | "email" | "tel" | "url" | "number" | "password"
            ))
}

pub(crate) fn is_valid_link(e: &ElementNode) -> bool {
    e.tag == "a" && e.attributes.get("href").is_some_and(|href| interactions::web_url(href))
}

pub(crate) fn has_static_opt_out(e: &ElementNode) -> bool {
    e.attributes
        .get(STATIC_ATTRIBUTE)
        .is_some_and(|value| !value.eq_ignore_ascii_case("false"))
}

fn valid_variant(doc: &Document, instance: &str, prop: &str, value: &str) -> bool {
    doc.instance_rooted_at(instance)
        .and_then(|record| doc.components.get(&record.component_id))
        .and_then(|component| component.props.iter().find(|item| item.name == prop))
        .is_some_and(|prop| matches!(&prop.kind, PropKind::Variant { options, .. } if options.iter().any(|o| o == value)))
}

fn trigger_parts(trigger: &Trigger) -> (&'static str, Option<String>) {
    match trigger {
        Trigger::Click => ("click", None),
        Trigger::HoverIn => ("hoverIn", None),
        Trigger::HoverOut => ("hoverOut", None),
        Trigger::Press => ("press", None),
        Trigger::Release => ("release", None),
        Trigger::Focus => ("focus", None),
        Trigger::Blur => ("blur", None),
        Trigger::KeyDown { key, .. } => ("keyDown", Some(key.clone())),
        Trigger::AfterDelay { ms } => ("afterDelay", Some(format!("{ms}ms"))),
        Trigger::ScrollInto => ("scrollInto", None),
        Trigger::ContextMenu => ("contextMenu", None),
        Trigger::LongPress { ms } => ("longPress", ms.map(|ms| format!("{ms}ms"))),
        Trigger::Swipe { direction, .. } => ("swipe", Some(format!("{direction:?}").to_lowercase())),
        Trigger::Crown { direction } => ("crown", Some(format!("{direction:?}").to_lowercase())),
    }
}

fn is_bubbling_pointer_or_key(trigger: &Trigger) -> bool {
    matches!(trigger, Trigger::Click | Trigger::Press | Trigger::Release | Trigger::KeyDown { .. })
}

struct ExplicitEntry {
    interactions: Vec<Interaction>,
    malformed: bool,
}

struct ImplicitInfo {
    widget: &'static str,
    has_click: bool,
    transitions: Vec<ControlTransition>,
    /// Target opened on click (when active/unshadowed).
    click_opens: Option<NodeId>,
    /// Target opened on hover (when floating).
    hover_opens: Option<NodeId>,
    /// Listbox searched by a combobox input.
    searches_listbox: Option<NodeId>,
}

fn resolve_implicit<'a>(
    controls_rt: &Controls<'a>,
    el: &'a ElementNode,
    disabled: bool,
    shadowed: bool,
    intercepted_by_link: bool,
    hover_target: Option<&'a ElementNode>,
) -> Option<ImplicitInfo> {
    let chain = controls_rt.chain(Some(&el.id));
    if chain.is_empty() {
        return None;
    }
    let around = &chain[1..];
    let near = |test: &dyn Fn(&ElementNode) -> bool| around.iter().copied().find(|node| test(node));
    let role = attr(el, "role");
    let stateful = controls::is_stateful(el);
    let aria_controls = attr(el, "aria-controls");
    let has_aria_controls = !aria_controls.is_empty();
    let target = controls_rt.target(el);
    let click_effective = !disabled && !shadowed && !intercepted_by_link;

    let mut widget: Option<&'static str> = None;
    let mut has_click = false;
    let mut transitions = Vec::new();
    let mut click_opens = None;
    let mut hover_opens = None;

    let mut native_toggle = false;
    if let Some(input_kind) = Input::of(&el.tag, &el.attributes) {
        let kind = match input_kind {
            Input::Switch => "switch",
            Input::Checkbox => "checkbox",
            Input::Radio => "radio",
            Input::Range => "range",
        };
        let is_range = input_kind == Input::Range;
        widget = Some(kind);
        native_toggle = !is_range;
        if !is_range {
            has_click = true;
        }
        transitions.push(ControlTransition {
            engine: Engine::Implicit,
            effective: if is_range { !disabled } else { !disabled && !shadowed },
            valid: true,
            trigger: if is_range { "input" } else { "click" }.into(),
            trigger_detail: None,
            interaction_id: None,
            kind: kind.into(),
            target_id: Some(el.id.clone()),
            aria_controls: None,
            group_id: None,
            details: BTreeMap::new(),
        });
    }
    if !native_toggle {
        match role {
        "checkbox" | "switch" | "menuitemcheckbox" if stateful => {
            widget = Some(match role {
                "checkbox" => "checkbox",
                "switch" => "switch",
                _ => "menuitemcheckbox",
            });
            has_click = true;
            let mut details = BTreeMap::new();
            if let Some(pair) = controls::state_pair(attr(el, "data-state")) {
                details.insert("statePair".into(), format!("{}/{}", pair.0, pair.1));
            } else if let Some(aria) = controls::aria_state(el) {
                details.insert("ariaState".into(), aria.into());
            }
            transitions.push(ControlTransition {
                engine: Engine::Implicit,
                effective: click_effective,
                valid: true,
                trigger: "click".into(),
                trigger_detail: None,
                interaction_id: None,
                kind: "toggle".into(),
                target_id: Some(el.id.clone()),
                aria_controls: None,
                group_id: None,
                details,
            });
        }
        "radio" | "menuitemradio" if stateful => {
            widget = Some(if role == "radio" { "radio" } else { "menuitemradio" });
            has_click = true;
            let group_id = near(&|e| matches!(attr(e, "role"), "radiogroup" | "group"))
                .or_else(|| (role == "menuitemradio").then(|| near(&|e| attr(e, "role") == "menu")).flatten())
                .map(|g| g.id.clone());
            transitions.push(ControlTransition {
                engine: Engine::Implicit,
                effective: click_effective,
                valid: true,
                trigger: "click".into(),
                trigger_detail: None,
                interaction_id: None,
                kind: "radio".into(),
                target_id: Some(el.id.clone()),
                aria_controls: None,
                group_id,
                details: BTreeMap::new(),
            });
        }
        "tab" if controls::is_control(el) => {
            widget = Some("tab");
            has_click = true;
            let group_id = near(&|e| attr(e, "role") == "tablist").map(|l| l.id.clone());
            let valid = !has_aria_controls || target.is_some();
            if click_effective && let Some(t) = target {
                click_opens = Some(t.id.clone());
            }
            transitions.push(ControlTransition {
                engine: Engine::Implicit,
                effective: click_effective,
                valid,
                trigger: "click".into(),
                trigger_detail: None,
                interaction_id: None,
                kind: "tab".into(),
                target_id: target.map(|t| t.id.clone()),
                aria_controls: has_aria_controls.then(|| aria_controls.to_owned()),
                group_id,
                details: BTreeMap::new(),
            });
        }
        "option" => {
            let listbox = near(&|e| attr(e, "role") == "listbox");
            let popup = near(&|e| e.attributes.contains_key("data-side"));
            let has_popup_triggers = popup.is_some_and(|p| !controls_rt.triggers(p).is_empty());
            if (stateful && listbox.is_some()) || has_popup_triggers {
                widget = Some("option");
                has_click = true;
                let mut details = BTreeMap::new();
                if let Some(list) = listbox
                    && attr(list, "aria-multiselectable") == "true"
                {
                    details.insert("multiselectable".into(), "true".into());
                }
                let combobox = popup.and_then(|p| {
                    controls_rt
                        .triggers(p)
                        .into_iter()
                        .find(|t| attr(t, "role") == "combobox")
                });
                if let Some(cb) = combobox {
                    details.insert("picksInto".into(), cb.id.clone());
                }
                transitions.push(ControlTransition {
                    engine: Engine::Implicit,
                    effective: click_effective,
                    valid: true,
                    trigger: "click".into(),
                    trigger_detail: None,
                    interaction_id: None,
                    kind: "option".into(),
                    target_id: combobox.or(popup).map(|n| n.id.clone()).or_else(|| Some(el.id.clone())),
                    aria_controls: None,
                    group_id: listbox.map(|l| l.id.clone()),
                    details,
                });
            }
        }
        "menuitem" => {
            let popup = around
                .iter()
                .copied()
                .take_while(|e| attr(e, "aria-modal") != "true")
                .find(|e| e.attributes.contains_key("data-side") && !controls_rt.triggers(e).is_empty());
            if has_aria_controls {
                widget = Some("menuitem");
                has_click = target.is_some() || popup.is_some();
                let valid = target.is_some();
                if click_effective && let Some(sub) = target {
                    click_opens = Some(sub.id.clone());
                }
                transitions.push(ControlTransition {
                    engine: Engine::Implicit,
                    effective: click_effective && valid,
                    valid,
                    trigger: "click".into(),
                    trigger_detail: None,
                    interaction_id: None,
                    kind: "menu".into(),
                    target_id: target.map(|t| t.id.clone()),
                    aria_controls: Some(aria_controls.to_owned()),
                    group_id: None,
                    details: BTreeMap::new(),
                });
            } else if let Some(popup) = popup {
                widget = Some("menuitem");
                has_click = true;
                transitions.push(ControlTransition {
                    engine: Engine::Implicit,
                    effective: click_effective,
                    valid: true,
                    trigger: "click".into(),
                    trigger_detail: None,
                    interaction_id: None,
                    kind: "menu".into(),
                    target_id: Some(popup.id.clone()),
                    aria_controls: None,
                    group_id: None,
                    details: BTreeMap::from([("effect".into(), "closePopup".into())]),
                });
            }
        }
        _ if stateful && el.attributes.contains_key("aria-pressed") => {
            widget = Some("toggle");
            has_click = true;
            let group_id = near(&|e| e.attributes.contains_key("data-type"))
                .filter(|g| attr(g, "data-type") == "single")
                .map(|g| g.id.clone());
            transitions.push(ControlTransition {
                engine: Engine::Implicit,
                effective: click_effective,
                valid: true,
                trigger: "click".into(),
                trigger_detail: None,
                interaction_id: None,
                kind: "toggle".into(),
                target_id: Some(el.id.clone()),
                aria_controls: None,
                group_id,
                details: BTreeMap::new(),
            });
        }
        _ if has_aria_controls => {
            let is_tooltip = hover_target.is_some_and(|t| attr(t, "role") == "tooltip");
            let single_group = target
                .filter(|t| !t.attributes.contains_key("data-side"))
                .and_then(|_| near(&|e| e.attributes.contains_key("data-type")))
                .filter(|g| attr(g, "data-type") == "single");
            let kind = if is_tooltip {
                "tooltip"
            } else if role == "combobox" {
                "combobox"
            } else if target.is_some_and(|t| attr(t, "aria-modal") == "true" || matches!(attr(t, "role"), "dialog" | "alertdialog")) {
                "dialog"
            } else if target.is_some_and(|t| t.attributes.contains_key("data-side")) {
                if target.is_some_and(|t| attr(t, "role") == "menu") {
                    "menu"
                } else {
                    "popover"
                }
            } else if single_group.is_some()
                || target.is_some_and(|t| controls::state_pair(attr(t, "data-state")).is_some_and(|(on, _)| on == "open"))
                || controls::state_pair(attr(el, "data-state")).is_some_and(|(on, _)| on == "open")
            {
                "accordion"
            } else {
                "disclosure"
            };
            if widget.is_none() {
                widget = Some(kind);
            }
            has_click = target.is_some();
            let valid = target.is_some();
            if click_effective && let Some(t) = target {
                click_opens = Some(t.id.clone());
            }
            let mut details = BTreeMap::new();
            if let Some(t) = target
                && t.attributes.contains_key("data-side")
            {
                details.insert("floating".into(), controls::is_floating(t).to_string());
                if let Some(side) = t.attributes.get("data-side") {
                    details.insert("side".into(), side.clone());
                }
            }
            transitions.push(ControlTransition {
                engine: Engine::Implicit,
                effective: click_effective && valid,
                valid,
                trigger: "click".into(),
                trigger_detail: None,
                interaction_id: None,
                kind: kind.into(),
                target_id: target.map(|t| t.id.clone()),
                aria_controls: Some(aria_controls.to_owned()),
                group_id: single_group.map(|g| g.id.clone()),
                details,
            });
        }
        _ => {}
        }
    }

    // Hover resolution directly from Controls::hovers() — independent of click widget role or disabled state.
    if let Some(ht) = hover_target {
        let floats = controls::is_floating(ht);
        if floats {
            hover_opens = Some(ht.id.clone());
        }
        let hover_kind = if attr(ht, "role") == "tooltip" { "tooltip" } else { "menu" };
        if widget.is_none() {
            widget = Some(hover_kind);
        }
        let mut hdetails = BTreeMap::new();
        if !floats {
            hdetails.insert("requiresAbsolutePosition".into(), "true".into());
        }
        transitions.push(ControlTransition {
            engine: Engine::Implicit,
            effective: floats,
            valid: true,
            trigger: "hover".into(),
            trigger_detail: None,
            interaction_id: None,
            kind: hover_kind.into(),
            target_id: Some(ht.id.clone()),
            aria_controls: has_aria_controls.then(|| aria_controls.to_owned()),
            group_id: None,
            details: hdetails,
        });
    }

    let searches_listbox = if role == "combobox" && text_field(el) && !el.attributes.contains_key("readonly") {
        controls_rt.combobox_listbox(el).map(|list| {
            if widget.is_none() {
                widget = Some("combobox");
            }
            transitions.push(ControlTransition {
                engine: Engine::Implicit,
                effective: !disabled,
                valid: true,
                trigger: "input".into(),
                trigger_detail: None,
                interaction_id: None,
                kind: "search".into(),
                target_id: Some(list.id.clone()),
                aria_controls: None,
                group_id: None,
                details: BTreeMap::new(),
            });
            list.id.clone()
        })
    } else {
        None
    };

    widget.map(|widget| ImplicitInfo {
        widget,
        has_click,
        transitions,
        click_opens,
        hover_opens,
        searches_listbox,
    })
}

fn has_visible_text(doc: &Document, index: &Index, id: &str) -> bool {
    for child in index.children(id) {
        match doc.nodes.get(child) {
            Some(Node::Text(t)) if !t.text.trim().is_empty() => return true,
            Some(Node::Element(e))
                if e.tag != "svg"
                    && !e.attributes.contains_key("hidden")
                    && attr(e, "aria-hidden") != "true"
                    && has_visible_text(doc, index, child) =>
            {
                return true;
            }
            _ => {}
        }
    }
    false
}

/// Splits class/id/data-name values into lowercase words across whitespace, `-`, `_`, `/` and camelCase.
fn identifier_tokens(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for ch in raw.chars() {
        if !ch.is_ascii_alphanumeric() {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            continue;
        }
        if ch.is_ascii_uppercase() && !cur.is_empty() && cur.chars().last().is_some_and(|c| c.is_ascii_lowercase()) {
            out.push(std::mem::take(&mut cur));
        }
        cur.push(ch.to_ascii_lowercase());
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Returns true when a non-tab element inside `role="tablist"` is clearly a heading, section title,
/// divider, spacer, or decorative label rather than an accidentally static tab.
fn is_non_tab_heading_or_chrome(doc: &Document, index: &Index, el: &ElementNode) -> bool {
    let tag = el.tag.to_ascii_lowercase();
    if matches!(
        tag.as_str(),
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "header" | "footer" | "legend" | "label"
            | "caption" | "p" | "hr" | "br" | "svg" | "img" | "picture" | "canvas"
    ) {
        return true;
    }
    if matches!(
        attr(el, "role"),
        "heading" | "presentation" | "none" | "separator" | "group" | "status" | "note" | "img" | "region" | "banner"
    ) {
        return true;
    }
    if attr(el, "aria-hidden") == "true" {
        return true;
    }
    if el.styles.get("pointer-events").is_some_and(|v| v.trim().starts_with("none")) {
        return true;
    }
    if !has_visible_text(doc, index, &el.id) {
        return true;
    }
    let mut tokens = Vec::new();
    for key in ["data-name", "class", "id"] {
        if let Some(raw) = el.attributes.get(key) {
            tokens.extend(identifier_tokens(raw));
        }
    }
    let looks_like_tab_name = tokens.iter().any(|t| matches!(t.as_str(), "tab" | "tabs" | "tabitem"));
    let looks_like_heading = tokens.iter().any(|t| {
        matches!(
            t.as_str(),
            "heading" | "header" | "title" | "subtitle" | "caption" | "eyebrow" | "divider" | "separator" | "spacer"
        )
    });
    looks_like_heading && !looks_like_tab_name
}

/// Precomputed document-wide lookup tables built once per `analyze` / `write_warnings` call
/// so multi-frame audits stay linear instead of scanning all nodes per frame.
struct DocGraphIndex {
    /// HTML `id` attribute -> frame_ids containing non-template elements with that id.
    ids_by_html_id: HashMap<String, Vec<NodeId>>,
    /// Target frame_id -> hidden node_ids opened by explicit cross-frame `SetAttribute(hidden: None)`.
    cross_frame_opens: HashMap<NodeId, Vec<NodeId>>,
}

impl DocGraphIndex {
    fn build(doc: &Document, index: &Index, collect_cross_frame_opens: bool) -> Self {
        let mut ids_by_html_id: HashMap<String, Vec<NodeId>> = HashMap::new();
        let mut cross_frame_opens: HashMap<NodeId, Vec<NodeId>> = HashMap::new();
        let mut pending_cross: Vec<(NodeId, NodeId, NodeId, NodeId)> = Vec::new();
        let mut nav_delays: HashMap<NodeId, u32> = HashMap::new();
        if collect_cross_frame_opens {
            for el in doc.nodes.values().filter_map(Node::as_element) {
                let Some(raw) = el.attributes.get(interactions::ATTRIBUTE) else { continue };
                let Some(src_frame) = doc.frame_of(&el.id) else { continue };
                let Some(list) = interactions::decode(raw) else { continue };
                for item in list {
                    if let Trigger::AfterDelay { ms } = item.trigger
                        && navigates_away(&item.action, &src_frame, doc)
                    {
                        let delay = nav_delays.entry(src_frame.clone()).or_insert(ms);
                        *delay = (*delay).min(ms);
                    }
                }
            }
        }
        for el in doc.nodes.values().filter_map(Node::as_element) {
            let html_id = el.attributes.get("id").map(|s| s.as_str()).filter(|s| !s.is_empty());
            let raw_int = collect_cross_frame_opens
                .then(|| el.attributes.get(interactions::ATTRIBUTE))
                .flatten();
            if html_id.is_none() && raw_int.is_none() {
                continue;
            }
            if doc.template_owner(&el.id).is_some() {
                continue;
            }
            let Some(src_frame) = doc.frame_of(&el.id) else { continue };
            if let Some(hid) = html_id {
                let frames = ids_by_html_id.entry(hid.to_owned()).or_default();
                if !frames.iter().any(|f| f == &src_frame) {
                    frames.push(src_frame.clone());
                }
            }
            if let Some(raw) = raw_int
                && doc.hidden_by(&el.id).is_none()
                && doc.hidden_by(&src_frame).is_none()
                && !doc.element(&src_frame).is_some_and(|e| e.attributes.contains_key("hidden"))
                && let Some(list) = interactions::decode(raw)
            {
                let has_explicit_click = list.iter().any(|i| i.trigger == Trigger::Click);
                let mut src_rt: Option<Controls<'_>> = None;
                for item in list {
                    let Action::SetAttribute { target, name, value: None } = item.action else { continue };
                    if !name.eq_ignore_ascii_case("hidden") {
                        continue;
                    }
                    let Some(target_frame) = doc.frame_of(&target) else { continue };
                    if target_frame == src_frame {
                        continue;
                    }
                    let rt = src_rt.get_or_insert_with(|| Controls::new(doc, &src_frame));
                    let disabled = rt.is_disabled(&el.id);
                    if !trigger_can_fire(doc, index, &item.trigger, el, disabled, has_explicit_click) {
                        continue;
                    }
                    let src_hidden = rt.chain(Some(&el.id)).into_iter().any(|e| e.attributes.contains_key("hidden"));
                    let canceled = matches!(item.trigger, Trigger::AfterDelay { ms } if nav_delays.get(&src_frame).is_some_and(|nav| *nav < ms));
                    if canceled {
                        continue;
                    }
                    if !src_hidden || matches!(item.trigger, Trigger::AfterDelay { .. }) {
                        cross_frame_opens.entry(target_frame).or_default().push(target);
                    } else {
                        pending_cross.push((src_frame.clone(), el.id.clone(), target_frame, target));
                    }
                }
            }
        }
        // Propagate cross-frame edges whose sources start under a revealable HTML-hidden ancestor.
        while !pending_cross.is_empty() {
            let src_frames: BTreeSet<NodeId> = pending_cross.iter().map(|(sf, ..)| sf.clone()).collect();
            let mut reachable_by_frame: HashMap<NodeId, HashSet<NodeId>> = HashMap::new();
            for sf in src_frames {
                let seed = cross_frame_opens.get(&sf).cloned().unwrap_or_default();
                reachable_by_frame.insert(sf.clone(), frame_reachable_ids(doc, index, &sf, seed));
            }
            let mut promoted = false;
            let mut remaining = Vec::new();
            for (sf, src_id, tf, target_id) in pending_cross {
                if reachable_by_frame.get(&sf).is_some_and(|set| set.contains(&src_id)) {
                    let list = cross_frame_opens.entry(tf).or_default();
                    if !list.contains(&target_id) {
                        list.push(target_id);
                    }
                    promoted = true;
                } else {
                    remaining.push((sf, src_id, tf, target_id));
                }
            }
            pending_cross = remaining;
            if !promoted {
                break;
            }
        }
        Self { ids_by_html_id, cross_frame_opens }
    }

    fn find_id_outside_frame(&self, frame_id: &str, html_id: &str) -> Option<&str> {
        self.ids_by_html_id
            .get(html_id)?
            .iter()
            .find(|fid| fid.as_str() != frame_id)
            .map(String::as_str)
    }
}

/// Mirrors `prototype.rs::focusable`: elements that can receive keyboard focus in Play.
pub(crate) fn is_focusable(el: &ElementNode, has_explicit_click: bool) -> bool {
    !el.attributes.contains_key("disabled")
        && !el.attributes.get("tabindex").is_some_and(|value| value == "-1")
        && (el.attributes.contains_key("tabindex")
            || matches!(
                el.tag.as_str(),
                "input" | "textarea" | "button" | "select" | "summary"
            )
            || (el.tag == "a" && el.attributes.contains_key("href"))
            || has_explicit_click)
}

/// Whether Play can deliver the element's keyboard actions: it holds focus itself or a
/// focusable descendant's key event bubbles up to it.
pub(crate) fn has_focus_source(doc: &Document, index: &Index, el: &ElementNode, has_explicit_click: bool) -> bool {
    is_focusable(el, has_explicit_click)
        || doc.descendants(index, &el.id).into_iter().any(|id| {
            doc.element(&id).is_some_and(|desc| {
                is_focusable(
                    desc,
                    doc.interactions(&id).iter().any(|item| item.trigger == Trigger::Click),
                )
            })
        })
}

/// Whether an explicit trigger can fire on `el` given disabled state and structural focusability.
pub(crate) fn trigger_can_fire(
    doc: &Document,
    index: &Index,
    trigger: &Trigger,
    el: &ElementNode,
    disabled: bool,
    has_explicit_click: bool,
) -> bool {
    match trigger {
        Trigger::Click => !disabled,
        Trigger::KeyDown { .. } => !disabled && has_focus_source(doc, index, el, has_explicit_click),
        Trigger::Focus | Trigger::Blur => !disabled && is_focusable(el, has_explicit_click),
        Trigger::HoverIn
        | Trigger::HoverOut
        | Trigger::Press
        | Trigger::Release
        | Trigger::AfterDelay { .. }
        | Trigger::ScrollInto
        | Trigger::Crown { .. } => true,
        Trigger::ContextMenu | Trigger::LongPress { .. } | Trigger::Swipe { .. } => !disabled,
    }
}

/// Computes the set of reachable node IDs inside `frame_id` starting from `initial_opened`,
/// seeding `AfterDelay` hidden-removal timers independently of HTML `hidden` state (`prototype.rs:319-325`).
#[allow(clippy::too_many_arguments)]
fn compute_frame_reachable(
    doc: &Document,
    index: &Index,
    frame_id: &str,
    frame_elements: &[&ElementNode],
    frame_set: &HashSet<&str>,
    explicit_map: &HashMap<&str, ExplicitEntry>,
    implicit_map: &HashMap<&str, ImplicitInfo>,
    disabled_set: &HashSet<&str>,
    initial_opened: impl IntoIterator<Item = NodeId>,
) -> HashSet<NodeId> {
    let mut opened: HashSet<NodeId> = initial_opened
        .into_iter()
        .filter(|id| frame_set.contains(id.as_str()))
        .collect();

    // Play schedules AfterDelay timers for every frame descendant without a visibility guard,
    // but a timer navigation drops the departing frame's remaining timers.
    let nav_delay = frame_elements
        .iter()
        .filter_map(|el| explicit_map.get(el.id.as_str()))
        .flat_map(|entry| entry.interactions.iter())
        .filter_map(|item| match item.trigger {
            Trigger::AfterDelay { ms } if navigates_away(&item.action, frame_id, doc) => Some(ms),
            _ => None,
        })
        .min();
    for &el in frame_elements {
        if doc.hidden_by(&el.id).is_some() {
            continue;
        }
        if let Some(entry) = explicit_map.get(el.id.as_str()) {
            for item in &entry.interactions {
                if let Trigger::AfterDelay { ms } = item.trigger
                    && !nav_delay.is_some_and(|nav| nav < ms)
                    && let Action::SetAttribute { target, name, value: None } = &item.action
                    && name.eq_ignore_ascii_case("hidden")
                    && frame_set.contains(target.as_str())
                {
                    opened.insert(target.clone());
                }
            }
        }
    }

    let mut reachable: HashSet<NodeId> = HashSet::new();
    let mut fired: HashSet<NodeId> = HashSet::new();
    loop {
        let mut stack: Vec<&str> = vec![frame_id];
        while let Some(id) = stack.pop() {
            let Some(el) = doc.element(id) else { continue };
            if doc.hidden_by(id).is_some() {
                continue;
            }
            if id != frame_id && el.attributes.contains_key("hidden") && !opened.contains(id) {
                continue;
            }
            reachable.insert(id.to_owned());
            for child in index.children(id) {
                if frame_set.contains(child.as_str()) {
                    stack.push(child.as_str());
                }
            }
        }
        let to_fire: Vec<NodeId> = reachable
            .iter()
            .filter(|id| !fired.contains(*id))
            .cloned()
            .collect();
        if to_fire.is_empty() {
            break;
        }
        let before_opened = opened.len();
        for id in to_fire {
            fired.insert(id.clone());
            let id = id.as_str();
            let is_disabled = disabled_set.contains(id);
            if let Some(el) = doc.element(id)
                && let Some(entry) = explicit_map.get(id)
            {
                let has_explicit_click = entry.interactions.iter().any(|i| i.trigger == Trigger::Click);
                for item in &entry.interactions {
                    if !trigger_can_fire(doc, index, &item.trigger, el, is_disabled, has_explicit_click) {
                        continue;
                    }
                    if let Action::SetAttribute { target, name, value: None } = &item.action
                        && name.eq_ignore_ascii_case("hidden")
                        && frame_set.contains(target.as_str())
                    {
                        opened.insert(target.clone());
                    }
                }
            }
            if let Some(info) = implicit_map.get(id) {
                if let Some(target) = &info.click_opens
                    && frame_set.contains(target.as_str())
                {
                    opened.insert(target.clone());
                }
                if let Some(target) = &info.hover_opens
                    && frame_set.contains(target.as_str())
                {
                    opened.insert(target.clone());
                }
                if !is_disabled && let Some(listbox) = &info.searches_listbox {
                    for desc in doc.descendants(index, listbox) {
                        if let Some(e) = doc.element(&desc)
                            && (attr(e, "role") == "option" || e.attributes.contains_key("cmdk-group"))
                            && frame_set.contains(e.id.as_str())
                        {
                            opened.insert(e.id.clone());
                        }
                    }
                }
            }
        }
        if opened.len() == before_opened {
            break;
        }
    }
    reachable
}

/// Lightweight per-frame reachability pass used only when a design has cross-frame hidden-removal
/// actions whose sources start under an HTML `hidden` ancestor.
/// Whether an `AfterDelay` action leaves the source frame for another valid frame. Play drops
/// the departing frame's remaining timers when it navigates.
fn navigates_away(action: &Action, src_frame: &str, doc: &Document) -> bool {
    match action {
        Action::Navigate { frame, .. } => frame != src_frame && doc.element(frame).is_some(),
        Action::Back => true,
        _ => false,
    }
}

fn frame_reachable_ids(
    doc: &Document,
    index: &Index,
    frame_id: &str,
    initial_opened: Vec<NodeId>,
) -> HashSet<NodeId> {
    if doc.hidden_by(frame_id).is_some()
        || doc.element(frame_id).is_some_and(|e| e.attributes.contains_key("hidden"))
    {
        return HashSet::new();
    }
    let controls_rt = Controls::new(doc, frame_id);
    let frame_ids: Vec<NodeId> = std::iter::once(frame_id.to_owned())
        .chain(doc.descendants(index, frame_id))
        .collect();
    let frame_set: HashSet<&str> = frame_ids.iter().map(String::as_str).collect();
    let frame_elements: Vec<&ElementNode> = frame_ids.iter().filter_map(|id| doc.element(id)).collect();
    let mut explicit_map: HashMap<&str, ExplicitEntry> = HashMap::new();
    for &el in &frame_elements {
        if let Some(raw) = el.attributes.get(interactions::ATTRIBUTE)
            && let Some(list) = interactions::decode(raw)
        {
            explicit_map.insert(&el.id, ExplicitEntry { interactions: list, malformed: false });
        }
    }
    let hover_map: HashMap<NodeId, NodeId> = controls_rt.hovers().into_iter().collect();
    let mut implicit_map: HashMap<&str, ImplicitInfo> = HashMap::new();
    let mut disabled_set: HashSet<&str> = HashSet::new();
    for &el in &frame_elements {
        let disabled = controls_rt.is_disabled(&el.id);
        if disabled {
            disabled_set.insert(&el.id);
        }
        let chain = controls_rt.chain(Some(&el.id));
        let shadowed = chain.iter().any(|n| {
            explicit_map
                .get(n.id.as_str())
                .is_some_and(|e| e.interactions.iter().any(|i| i.trigger == Trigger::Click))
        });
        let intercepted_by_link = chain.iter().copied().any(is_valid_link);
        let hover_target = hover_map.get(&el.id).and_then(|id| doc.element(id));
        if let Some(info) = resolve_implicit(&controls_rt, el, disabled, shadowed, intercepted_by_link, hover_target) {
            implicit_map.insert(&el.id, info);
        }
    }
    compute_frame_reachable(
        doc,
        index,
        frame_id,
        &frame_elements,
        &frame_set,
        &explicit_map,
        &implicit_map,
        &disabled_set,
        initial_opened,
    )
}

struct FrameAnalysis {
    summary: FrameSummary,
    controls: Vec<ResolvedControl>,
    unbound: Vec<UnboundControl>,
    diagnostics: Vec<Diagnostic>,
}

fn analyze_frame<'a>(
    doc: &'a Document,
    index: &'a Index,
    doc_index: &DocGraphIndex,
    frame_id: &str,
    scope: Option<&HashSet<NodeId>>,
    options: GraphOptions,
) -> FrameAnalysis {
    let in_scope = |id: &str| scope.is_none_or(|set| set.contains(id));
    let controls_rt = Controls::new(doc, frame_id);

    let frame_ids: Vec<NodeId> = std::iter::once(frame_id.to_owned())
        .chain(doc.descendants(index, frame_id))
        .collect();
    let frame_set: HashSet<&str> = frame_ids.iter().map(String::as_str).collect();
    let frame_elements: Vec<&ElementNode> = frame_ids
        .iter()
        .filter_map(|id| doc.element(id))
        .collect();

    // 1. Parse explicit interactions across the frame.
    let mut explicit_map: HashMap<&str, ExplicitEntry> = HashMap::new();
    for &el in &frame_elements {
        if let Some(raw) = el.attributes.get(interactions::ATTRIBUTE) {
            match interactions::decode(raw) {
                Some(list) => {
                    explicit_map.insert(&el.id, ExplicitEntry { interactions: list, malformed: false });
                }
                None => {
                    explicit_map.insert(&el.id, ExplicitEntry { interactions: Vec::new(), malformed: true });
                }
            }
        }
    }

    // Helper: collect explicit Click bindings on self or ancestors within this frame (`!authored`).
    let authored_clicks = |id: &str| -> Vec<ShadowingBinding> {
        let mut out = Vec::new();
        for node in controls_rt.chain(Some(id)) {
            if let Some(entry) = explicit_map.get(node.id.as_str()) {
                for item in &entry.interactions {
                    if item.trigger == Trigger::Click {
                        out.push(ShadowingBinding {
                            node_id: node.id.clone(),
                            interaction_id: item.id.clone(),
                            ancestor: node.id != id,
                        });
                    }
                }
            }
        }
        out
    };

    let frame_hidden = doc.hidden_by(frame_id).is_some()
        || doc.element(frame_id).is_some_and(|e| e.attributes.contains_key("hidden"));

    // Helper: whether an element or ancestor in the frame has a hidden HTML attribute or layer-hide.
    let is_hidden_node = |id: &str| -> bool {
        doc.hidden_by(id).is_some()
            || controls_rt
                .chain(Some(id))
                .into_iter()
                .any(|e| e.id != frame_id && e.attributes.contains_key("hidden"))
    };

    let is_static_opted_out = |id: &str| -> bool {
        controls_rt
            .chain(Some(id))
            .into_iter()
            .any(has_static_opt_out)
    };

    // 2. Resolve implicit controls across the whole frame (needed for reachability & playability).
    let hover_map: HashMap<NodeId, NodeId> = controls_rt.hovers().into_iter().collect();
    let mut implicit_map: HashMap<&str, ImplicitInfo> = HashMap::new();
    let mut shadowing_map: HashMap<&str, Vec<ShadowingBinding>> = HashMap::new();
    let mut disabled_set: HashSet<&str> = HashSet::new();
    let mut aria_targets: HashSet<NodeId> = HashSet::new();

    for &el in &frame_elements {
        let disabled = controls_rt.is_disabled(&el.id);
        if disabled {
            disabled_set.insert(&el.id);
        }
        if let Some(t) = controls_rt.target(el) {
            aria_targets.insert(t.id.clone());
        }
        let clicks = authored_clicks(&el.id);
        let intercepted_by_link = controls_rt.chain(Some(&el.id)).into_iter().any(is_valid_link);
        let hover_target = hover_map.get(&el.id).and_then(|id| doc.element(id));
        if let Some(info) = resolve_implicit(&controls_rt, el, disabled, !clicks.is_empty(), intercepted_by_link, hover_target) {
            // An icon button with a working floating hover tooltip plus an explicit click action is intentional.
            let is_working_hover_tooltip = info.widget == "tooltip" && info.hover_opens.is_some();
            if info.has_click && !clicks.is_empty() && !is_working_hover_tooltip {
                shadowing_map.insert(&el.id, clicks);
            }
            implicit_map.insert(&el.id, info);
        }
    }

    // 3. Structural frame playability (mirrors prototype/targets.rs without layout/CSS scrollability or dynamic styles).
    let frame_playable = !frame_hidden
        && frame_elements.iter().any(|&el| {
            if disabled_set.contains(el.id.as_str()) || is_hidden_node(&el.id) {
                return false;
            }
            explicit_map.get(el.id.as_str()).is_some_and(|e| !e.interactions.is_empty())
                || implicit_map.contains_key(el.id.as_str())
                || controls::is_control(el)
                || Input::of(&el.tag, &el.attributes).is_some()
                || (text_field(el) && !el.attributes.contains_key("readonly"))
                || is_valid_link(el)
                || el
                    .attributes
                    .get(crate::three::ATTRIBUTE)
                    .is_some_and(|s| crate::three::Scene::parse(s).is_ok())
        });

    let mut diagnostics = Vec::new();
    let mut resolved_controls = Vec::new();

    // 4. Build resolved controls & element/interaction diagnostics.
    for &el in &frame_elements {
        let hidden = is_hidden_node(&el.id);
        let disabled = disabled_set.contains(el.id.as_str());
        let scoped = in_scope(&el.id);

        // Error: invalid data-state outside the 4 built-in pairs.
        if scoped
            && options.include_implicit
            && let Some(state_val) = el.attributes.get("data-state")
            && controls::state_pair(state_val).is_none()
        {
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                code: DiagnosticCode::InvalidDataState,
                node_id: el.id.clone(),
                frame_id: frame_id.to_owned(),
                related_node_id: None,
                interaction_id: None,
                attribute: Some("data-state".into()),
                value: Some(state_val.clone()),
                message: format!(
                    "Invalid data-state=\"{state_val}\". Sheet's built-in controls only recognize open/closed, checked/unchecked, on/off, and active/inactive."
                ),
            });
        }

        // Error: dangling aria-controls (uses exact Controls::target nearest-ancestor scoping).
        if scoped && options.include_implicit && el.attributes.contains_key("aria-controls") {
            let raw = attr(el, "aria-controls");
            let trimmed = raw.trim();
            if trimmed.is_empty() || controls_rt.target(el).is_none() {
                let extra = if trimmed.is_empty() {
                    String::new()
                } else if let Some(other_frame) = doc_index.find_id_outside_frame(frame_id, trimmed) {
                    format!(
                        " An element with id=\"{trimmed}\" exists in another frame ({other_frame}), but aria-controls only resolves within the same frame."
                    )
                } else {
                    String::new()
                };
                diagnostics.push(Diagnostic {
                    severity: Severity::Error,
                    code: DiagnosticCode::DanglingAriaControls,
                    node_id: el.id.clone(),
                    frame_id: frame_id.to_owned(),
                    related_node_id: None,
                    interaction_id: None,
                    attribute: Some("aria-controls".into()),
                    value: Some(raw.to_owned()),
                    message: format!(
                        "Dangling aria-controls=\"{raw}\": no matching element with id=\"{raw}\" exists in frame \"{frame_id}\".{extra}"
                    ),
                });
            }
        }

        // Warning: data-side popover missing inline position: absolute.
        if scoped
            && options.include_implicit
            && el.attributes.contains_key("data-side")
            && !controls::is_floating(el)
        {
            diagnostics.push(Diagnostic {
                severity: Severity::Warning,
                code: DiagnosticCode::PopoverMissingAbsolutePosition,
                node_id: el.id.clone(),
                frame_id: frame_id.to_owned(),
                related_node_id: None,
                interaction_id: None,
                attribute: Some("data-side".into()),
                value: el.attributes.get("data-side").cloned(),
                message: "Element has data-side but lacks inline `position: absolute` in styles, so Play will not float, position, or auto-dismiss it beside its trigger.".into(),
            });
        }

        // Explicit interactions on this element.
        let mut explicit_transitions = Vec::new();
        if let Some(entry) = explicit_map.get(el.id.as_str()) {
            if entry.malformed && scoped {
                diagnostics.push(Diagnostic {
                    severity: Severity::Error,
                    code: DiagnosticCode::InvalidInteractionsAttribute,
                    node_id: el.id.clone(),
                    frame_id: frame_id.to_owned(),
                    related_node_id: None,
                    interaction_id: None,
                    attribute: Some(interactions::ATTRIBUTE.into()),
                    value: None,
                    message: "Attribute data-sheet-interactions is malformed or failed validation and will be ignored by Play.".into(),
                });
            }
            for item in &entry.interactions {
                let (trigger_kind, trigger_detail) = trigger_parts(&item.trigger);
                let mut valid = true;
                let mut target_id = None;
                let mut details = BTreeMap::new();
                let action_kind = match &item.action {
                    Action::Navigate { frame, transition } => {
                        target_id = Some(frame.clone());
                        details.insert(
                            "transition".into(),
                            serde_json::to_value(transition)
                                .ok()
                                .and_then(|v| v.as_str().map(str::to_owned))
                                .unwrap_or_else(|| "instant".into()),
                        );
                        if doc.element(frame).is_none() {
                            valid = false;
                            if scoped {
                                diagnostics.push(Diagnostic {
                                    severity: Severity::Error,
                                    code: DiagnosticCode::InvalidNavigateTarget,
                                    node_id: el.id.clone(),
                                    frame_id: frame_id.to_owned(),
                                    related_node_id: Some(frame.clone()),
                                    interaction_id: Some(item.id.clone()),
                                    attribute: None,
                                    value: Some(frame.clone()),
                                    message: format!(
                                        "Interaction \"{}\" navigates to missing or non-element target \"{frame}\".",
                                        item.id
                                    ),
                                });
                            }
                        } else if !doc.is_top_level_frame(frame) {
                            valid = false;
                            if scoped {
                                diagnostics.push(Diagnostic {
                                    severity: Severity::Error,
                                    code: DiagnosticCode::NonTopLevelNavigateTarget,
                                    node_id: el.id.clone(),
                                    frame_id: frame_id.to_owned(),
                                    related_node_id: Some(frame.clone()),
                                    interaction_id: Some(item.id.clone()),
                                    attribute: None,
                                    value: Some(frame.clone()),
                                    message: format!(
                                        "Interaction \"{}\" navigates to \"{frame}\", which is not a top-level frame.",
                                        item.id
                                    ),
                                });
                            }
                        }
                        "navigate"
                    }
                    Action::Back => "back",
                    Action::SetAttribute { target, name, value } => {
                        target_id = Some(target.clone());
                        details.insert("attribute".into(), name.clone());
                        details.insert(
                            "value".into(),
                            value.clone().unwrap_or_else(|| "<remove>".into()),
                        );
                        if doc.element(target).is_none() {
                            valid = false;
                            if scoped {
                                push_missing_target(
                                    &mut diagnostics,
                                    &el.id,
                                    frame_id,
                                    target,
                                    &item.id,
                                    Some(name.clone()),
                                    value.clone(),
                                    format!("Interaction \"{}\" targets missing element \"{target}\".", item.id),
                                );
                            }
                        }
                        let target_is_builtin_stateful = doc.element(target).is_some_and(|t| {
                            controls::is_control(t)
                                || aria_targets.contains(&t.id)
                                || matches!(
                                    attr(t, "role"),
                                    "checkbox" | "switch" | "radio" | "option" | "tab" | "tabpanel"
                                        | "menuitemcheckbox" | "menuitemradio" | "dialog" | "alertdialog"
                                        | "menu" | "tooltip"
                                )
                        });
                        if name.eq_ignore_ascii_case("data-state")
                            && options.include_implicit
                            && target_is_builtin_stateful
                            && let Some(val) = value
                            && controls::state_pair(val).is_none()
                            && scoped
                        {
                            diagnostics.push(Diagnostic {
                                severity: Severity::Error,
                                code: DiagnosticCode::InvalidDataState,
                                node_id: el.id.clone(),
                                frame_id: frame_id.to_owned(),
                                related_node_id: Some(target.clone()),
                                interaction_id: Some(item.id.clone()),
                                attribute: Some(name.clone()),
                                value: Some(val.clone()),
                                message: format!(
                                    "Interaction \"{}\" sets data-state=\"{val}\", which is outside Sheet's 4 built-in pairs (open/closed, checked/unchecked, on/off, active/inactive).",
                                    item.id
                                ),
                            });
                        }
                        "setAttribute"
                    }
                    Action::SetVariant { instance, prop, value } => {
                        target_id = Some(instance.clone());
                        details.insert("prop".into(), prop.clone());
                        details.insert("value".into(), value.clone());
                        if !valid_variant(doc, instance, prop, value) {
                            valid = false;
                            if scoped {
                                diagnostics.push(Diagnostic {
                                    severity: Severity::Error,
                                    code: DiagnosticCode::InvalidVariantTarget,
                                    node_id: el.id.clone(),
                                    frame_id: frame_id.to_owned(),
                                    related_node_id: Some(instance.clone()),
                                    interaction_id: Some(item.id.clone()),
                                    attribute: Some(prop.clone()),
                                    value: Some(value.clone()),
                                    message: format!(
                                        "Interaction \"{}\" targets missing instance or invalid variant \"{prop}={value}\" on \"{instance}\".",
                                        item.id
                                    ),
                                });
                            }
                        }
                        "setVariant"
                    }
                    Action::ToggleClass { target, class } => {
                        target_id = Some(target.clone());
                        details.insert("class".into(), class.clone());
                        if doc.element(target).is_none() {
                            valid = false;
                            if scoped {
                                push_missing_target(
                                    &mut diagnostics,
                                    &el.id,
                                    frame_id,
                                    target,
                                    &item.id,
                                    Some("class".into()),
                                    Some(class.clone()),
                                    format!("Interaction \"{}\" toggles class on missing element \"{target}\".", item.id),
                                );
                            }
                        }
                        "toggleClass"
                    }
                    Action::SetVariableMode { mode } => {
                        details.insert("mode".into(), mode.clone());
                        "setVariableMode"
                    }
                    Action::PlayAnimation { target, name } => {
                        target_id = Some(target.clone());
                        details.insert("animation".into(), name.clone());
                        if doc.element(target).is_none() {
                            valid = false;
                            if scoped {
                                push_missing_target(
                                    &mut diagnostics,
                                    &el.id,
                                    frame_id,
                                    target,
                                    &item.id,
                                    None,
                                    Some(name.clone()),
                                    format!("Interaction \"{}\" plays animation on missing element \"{target}\".", item.id),
                                );
                            }
                        }
                        "playAnimation"
                    }
                    Action::OpenUrl { url } => {
                        details.insert("url".into(), url.clone());
                        "openUrl"
                    }
                    Action::ScrollTo { target } => {
                        target_id = Some(target.clone());
                        if doc.element(target).is_none() {
                            valid = false;
                            if scoped {
                                push_missing_target(
                                    &mut diagnostics,
                                    &el.id,
                                    frame_id,
                                    target,
                                    &item.id,
                                    None,
                                    None,
                                    format!("Interaction \"{}\" scrolls to missing element \"{target}\".", item.id),
                                );
                            }
                        }
                        "scrollTo"
                    }
                };
                let has_explicit_click = entry.interactions.iter().any(|i| i.trigger == Trigger::Click);
                let trigger_allowed = trigger_can_fire(doc, index, &item.trigger, el, disabled, has_explicit_click);
                explicit_transitions.push(ControlTransition {
                    engine: Engine::Explicit,
                    effective: trigger_allowed && valid,
                    valid,
                    trigger: trigger_kind.into(),
                    trigger_detail,
                    interaction_id: Some(item.id.clone()),
                    kind: action_kind.into(),
                    target_id,
                    aria_controls: None,
                    group_id: None,
                    details,
                });
            }
        }

        // Error: explicit click binding shadowing built-in controls.rs behavior (`!authored`).
        let shadowed_by = shadowing_map.get(el.id.as_str()).cloned().unwrap_or_default();
        if scoped && options.include_implicit && !shadowed_by.is_empty() {
            let first = &shadowed_by[0];
            let where_desc = if first.ancestor {
                format!("ancestor \"{}\"", first.node_id)
            } else {
                "this element".into()
            };
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                code: DiagnosticCode::ShadowedImplicitControl,
                node_id: el.id.clone(),
                frame_id: frame_id.to_owned(),
                related_node_id: Some(first.node_id.clone()),
                interaction_id: Some(first.interaction_id.clone()),
                attribute: Some(interactions::ATTRIBUTE.into()),
                value: None,
                message: format!(
                    "Built-in {} behavior on \"{}\" is shadowed by explicit click interaction \"{}\" on {where_desc} (!authored precedence).",
                    implicit_map.get(el.id.as_str()).map_or("control", |i| i.widget),
                    el.id,
                    first.interaction_id,
                ),
            });
        }

        let implicit_entry = options.include_implicit.then(|| implicit_map.get(el.id.as_str())).flatten();
        let has_explicit = !explicit_transitions.is_empty();
        let has_implicit = implicit_entry.is_some();

        if scoped && (has_explicit || has_implicit) && (options.include_hidden || !hidden) {
            let mut engines = Vec::new();
            if has_explicit {
                engines.push(Engine::Explicit);
            }
            if has_implicit {
                engines.push(Engine::Implicit);
            }
            let mut transitions = explicit_transitions;
            if let Some(info) = implicit_entry {
                transitions.extend(info.transitions.clone());
            }
            resolved_controls.push(ResolvedControl {
                node_id: el.id.clone(),
                frame_id: frame_id.to_owned(),
                name: doc.layer_name(&el.id),
                tag: el.tag.clone(),
                role: el.attributes.get("role").cloned(),
                engines,
                widget: implicit_entry.map(|i| i.widget.into()),
                hidden,
                disabled,
                shadowed: !shadowed_by.is_empty() && has_implicit,
                shadowed_by: if has_implicit { shadowed_by } else { Vec::new() },
                transitions,
            });
        }
    }

    // 5. Reachability analysis for `hidden` subtrees inside this frame.
    if options.include_hidden && !frame_hidden {
        let initial_opened = doc_index
            .cross_frame_opens
            .get(frame_id)
            .into_iter()
            .flatten()
            .cloned();
        let reachable = compute_frame_reachable(
            doc,
            index,
            frame_id,
            &frame_elements,
            &frame_set,
            &explicit_map,
            &implicit_map,
            &disabled_set,
            initial_opened,
        );

        let mut unreachable_hidden: HashSet<&str> = HashSet::new();
        for &el in &frame_elements {
            if el.id == frame_id || !el.attributes.contains_key("hidden") {
                continue;
            }
            if reachable.contains(el.id.as_str()) {
                continue;
            }
            unreachable_hidden.insert(&el.id);
        }

        for &el in &frame_elements {
            if !unreachable_hidden.contains(el.id.as_str()) || !in_scope(&el.id) {
                continue;
            }
            if is_static_opted_out(&el.id) {
                continue;
            }
            // Report only the outermost unreachable hidden root, not every nested hidden child.
            let nested_under_unreachable = controls_rt
                .chain(Some(&el.id))
                .into_iter()
                .skip(1)
                .any(|anc| unreachable_hidden.contains(anc.id.as_str()));
            if nested_under_unreachable {
                continue;
            }
            diagnostics.push(Diagnostic {
                severity: Severity::Warning,
                code: DiagnosticCode::UnreachableHiddenSubtree,
                node_id: el.id.clone(),
                frame_id: frame_id.to_owned(),
                related_node_id: None,
                interaction_id: None,
                attribute: Some("hidden".into()),
                value: None,
                message: format!(
                    "Hidden subtree \"{}\" is never revealed by any reachable aria-controls trigger or explicit hidden-removal action in frame \"{frame_id}\".",
                    el.id
                ),
            });
        }
    }

    // 6. Unbound interactive buttons (in playable frames) & static items inside role="tablist".
    let mut unbound = Vec::new();
    let mut reported_unbound: HashSet<&str> = HashSet::new();

    if options.include_unbound {
        let is_bound_button = |el: &ElementNode| -> bool {
            let has_own_explicit = explicit_map.get(el.id.as_str()).is_some_and(|e| !e.interactions.is_empty());
            if has_own_explicit
                || implicit_map.contains_key(el.id.as_str())
                || controls::is_control(el)
                || is_valid_link(el)
            {
                return true;
            }
            controls_rt.chain(Some(&el.id)).iter().skip(1).any(|anc| {
                explicit_map
                    .get(anc.id.as_str())
                    .is_some_and(|e| e.interactions.iter().any(|i| is_bubbling_pointer_or_key(&i.trigger)))
                    || implicit_map.get(anc.id.as_str()).is_some_and(|i| i.has_click)
                    || is_valid_link(anc)
            })
        };

        // 6a. Unbound <button> / [role="button"] in playable frames.
        if frame_playable {
            for &el in &frame_elements {
                if !in_scope(&el.id) {
                    continue;
                }
                let is_button_like = el.tag.eq_ignore_ascii_case("button") || attr(el, "role") == "button";
                if !is_button_like {
                    continue;
                }
                if disabled_set.contains(el.id.as_str()) || is_static_opted_out(&el.id) {
                    continue;
                }
                let hidden = is_hidden_node(&el.id);
                if hidden && !options.include_hidden {
                    continue;
                }
                if is_bound_button(el) {
                    continue;
                }
                reported_unbound.insert(&el.id);
                unbound.push(UnboundControl {
                    node_id: el.id.clone(),
                    frame_id: frame_id.to_owned(),
                    name: doc.layer_name(&el.id),
                    tag: el.tag.clone(),
                    role: el.attributes.get("role").cloned(),
                    kind: UnboundKind::Button,
                    hidden,
                });
                let in_tablist = controls_rt
                    .chain(Some(&el.id))
                    .iter()
                    .skip(1)
                    .any(|anc| attr(anc, "role") == "tablist");
                let hint = if in_tablist {
                    " Add role=\"tab\" with aria-selected/aria-controls, wire an interaction, or mark with data-sheet-static."
                } else {
                    " Wire an interaction or aria-controls, or add data-sheet-static if intentionally decorative."
                };
                diagnostics.push(Diagnostic {
                    severity: Severity::Warning,
                    code: DiagnosticCode::UnboundButton,
                    node_id: el.id.clone(),
                    frame_id: frame_id.to_owned(),
                    related_node_id: None,
                    interaction_id: None,
                    attribute: None,
                    value: None,
                    message: format!(
                        "Interactive button \"{}\" ({}) has no explicit interaction or built-in control behavior in playable frame \"{frame_id}\".{hint}",
                        doc.layer_name(&el.id),
                        el.id
                    ),
                });
            }
        }

        // 6b. Static items inside role="tablist" (and incomplete role="tab" elements).
        if options.include_implicit {
            let has_interactive_descendant = |root: &str| -> bool {
                doc.descendants(index, root).into_iter().any(|desc| {
                    doc.element(&desc).is_some_and(|d| {
                        attr(d, "role") == "tab"
                            || controls::is_control(d)
                            || Input::of(&d.tag, &d.attributes).is_some()
                            || is_valid_link(d)
                            || explicit_map.get(d.id.as_str()).is_some_and(|e| !e.interactions.is_empty())
                            || ((d.tag.eq_ignore_ascii_case("button") || attr(d, "role") == "button")
                                && is_bound_button(d))
                    })
                })
            };

            let mut push_static_tab = |el: &'a ElementNode, reason: String| {
                if !in_scope(&el.id) || !reported_unbound.insert(&el.id) {
                    return;
                }
                if disabled_set.contains(el.id.as_str()) || is_static_opted_out(&el.id) {
                    return;
                }
                let hidden = is_hidden_node(&el.id);
                if hidden && !options.include_hidden {
                    return;
                }
                unbound.push(UnboundControl {
                    node_id: el.id.clone(),
                    frame_id: frame_id.to_owned(),
                    name: doc.layer_name(&el.id),
                    tag: el.tag.clone(),
                    role: el.attributes.get("role").cloned(),
                    kind: UnboundKind::StaticTablistItem,
                    hidden,
                });
                diagnostics.push(Diagnostic {
                    severity: Severity::Warning,
                    code: DiagnosticCode::StaticTablistItem,
                    node_id: el.id.clone(),
                    frame_id: frame_id.to_owned(),
                    related_node_id: None,
                    interaction_id: None,
                    attribute: Some("role".into()),
                    value: el.attributes.get("role").cloned(),
                    message: reason,
                });
            };

            // Incomplete role="tab" without state or aria-controls.
            for &el in &frame_elements {
                if attr(el, "role") == "tab"
                    && !controls::is_control(el)
                    && !explicit_map.get(el.id.as_str()).is_some_and(|e| !e.interactions.is_empty())
                {
                    push_static_tab(
                        el,
                        format!(
                            "Tab \"{}\" ({}) has role=\"tab\" without aria-controls, aria-selected, or valid data-state, so Play treats it as static.",
                            doc.layer_name(&el.id),
                            el.id
                        ),
                    );
                }
            }

            // Direct non-tab leaf items inside role="tablist" (and tab-grouping containers inside it).
            let mut containers: VecDeque<&ElementNode> = frame_elements
                .iter()
                .copied()
                .filter(|e| attr(e, "role") == "tablist")
                .collect();
            let mut visited_containers: HashSet<&str> = HashSet::new();
            while let Some(container) = containers.pop_front() {
                if !visited_containers.insert(&container.id) {
                    continue;
                }
                for child_id in index.children(&container.id) {
                    let Some(child) = doc.element(child_id) else { continue };
                    let is_button_like = child.tag.eq_ignore_ascii_case("button") || attr(child, "role") == "button";
                    if attr(child, "role") == "tab"
                        || controls::is_control(child)
                        || implicit_map.contains_key(child.id.as_str())
                        || Input::of(&child.tag, &child.attributes).is_some()
                        || is_valid_link(child)
                        || explicit_map.get(child.id.as_str()).is_some_and(|e| !e.interactions.is_empty())
                        || (is_button_like && is_bound_button(child))
                    {
                        continue;
                    }
                    if !is_button_like && has_interactive_descendant(&child.id) {
                        // A layout wrapper holding tabs/controls: inspect its direct children too.
                        containers.push_back(child);
                        continue;
                    }
                    if !is_button_like && is_non_tab_heading_or_chrome(doc, index, child) {
                        continue;
                    }
                    push_static_tab(
                        child,
                        format!(
                            "Static <{}> \"{}\" ({}) inside role=\"tablist\" has no role=\"tab\" or interaction. Add role=\"tab\" (with aria-selected/aria-controls), use a heading tag/role, or mark with data-sheet-static.",
                            child.tag,
                            doc.layer_name(&child.id),
                            child.id
                        ),
                    );
                }
            }
        }
    }

    let page_id = doc
        .nodes
        .get(frame_id)
        .and_then(Node::parent_id)
        .filter(|p| doc.is_page_node(p))
        .map(str::to_owned);

    FrameAnalysis {
        summary: FrameSummary {
            frame_id: frame_id.to_owned(),
            page_id,
            name: doc.layer_name(frame_id),
            playable: frame_playable,
        },
        controls: resolved_controls,
        unbound,
        diagnostics,
    }
}

fn add_root_target(
    doc: &Document,
    index: &Index,
    root: &str,
    per_frame: &mut BTreeMap<NodeId, Option<HashSet<NodeId>>>,
) {
    if !doc.nodes.contains_key(root) {
        return;
    }
    if doc.is_page_node(root) {
        for child in index.children(root) {
            if doc.is_top_level_frame(child) {
                per_frame.insert(child.clone(), None);
            }
        }
    } else if doc.is_top_level_frame(root) {
        per_frame.insert(root.to_owned(), None);
    } else if let Some(frame) = doc.frame_of(root) {
        let entry = per_frame.entry(frame).or_insert_with(|| Some(HashSet::new()));
        if let Some(set) = entry {
            set.insert(root.to_owned());
            set.extend(doc.descendants(index, root));
        }
    } else if doc.element(root).is_some() {
        let entry = per_frame.entry(root.to_owned()).or_insert_with(|| Some(HashSet::new()));
        if let Some(set) = entry {
            set.insert(root.to_owned());
            set.extend(doc.descendants(index, root));
        }
    }
}

/// Inspects the effective prototype interaction graph and dual-engine diagnostics for a design
/// or a scoped page, frame, or subtree (`root_id`).
pub fn analyze(doc: &Document, root_id: Option<&str>, options: GraphOptions) -> Result<InteractionGraph, String> {
    let index = doc.index();
    let doc_index = DocGraphIndex::build(doc, &index, options.include_hidden);
    let targets: Vec<(NodeId, Option<HashSet<NodeId>>)> = match root_id {
        None => doc
            .top_level_frames()
            .into_iter()
            .map(|id| (id, None))
            .collect(),
        Some(id) => {
            if !doc.nodes.contains_key(id) {
                return Err(format!(
                    "Node \"{id}\" is not in this design; omit rootId to inspect the whole design, or pass a pageId, frameId, or layer id."
                ));
            }
            let mut per_frame = BTreeMap::new();
            add_root_target(doc, &index, id, &mut per_frame);
            per_frame.into_iter().collect()
        }
    };

    let mut frames = Vec::new();
    let mut controls = Vec::new();
    let mut unbound = Vec::new();
    let mut diagnostics = Vec::new();

    for (frame_id, scope) in targets {
        let analyzed = analyze_frame(doc, &index, &doc_index, &frame_id, scope.as_ref(), options);
        frames.push(analyzed.summary);
        controls.extend(analyzed.controls);
        unbound.extend(analyzed.unbound);
        diagnostics.extend(analyzed.diagnostics);
    }

    let playable_frames = frames.iter().filter(|f| f.playable).count();
    let explicit_controls = controls.iter().filter(|c| c.engines.contains(&Engine::Explicit)).count();
    let implicit_controls = controls.iter().filter(|c| c.engines.contains(&Engine::Implicit)).count();
    let transitions = controls.iter().map(|c| c.transitions.len()).sum();
    let errors = diagnostics.iter().filter(|d| d.severity == Severity::Error).count();
    let warnings = diagnostics.iter().filter(|d| d.severity == Severity::Warning).count();
    let unbound_count = unbound.len();

    Ok(InteractionGraph {
        root_id: root_id.map(str::to_owned),
        summary: GraphSummary {
            frames: frames.len(),
            playable_frames,
            controls: controls.len(),
            explicit_controls,
            implicit_controls,
            transitions,
            unbound_controls: unbound_count,
            errors,
            warnings,
        },
        frames,
        controls,
        unbound_controls: options.include_unbound.then_some(unbound),
        diagnostics,
    })
}

/// Returns formatted error-level diagnostic messages for write-time `warnings` in `writeHtml`
/// and `setInteractions`. Groups roots by enclosing frame so each affected frame is analyzed once.
/// Never rejects writes; returns an empty list when clean.
pub fn write_warnings(doc: &Document, roots: &[NodeId]) -> Vec<String> {
    let options = GraphOptions {
        include_implicit: true,
        include_hidden: false,
        include_unbound: false,
    };
    let index = doc.index();
    let doc_index = DocGraphIndex::build(doc, &index, false);
    let mut per_frame: BTreeMap<NodeId, Option<HashSet<NodeId>>> = BTreeMap::new();
    for root in roots {
        add_root_target(doc, &index, root, &mut per_frame);
    }
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (frame_id, scope) in per_frame {
        let analyzed = analyze_frame(doc, &index, &doc_index, &frame_id, scope.as_ref(), options);
        for d in analyzed.diagnostics {
            if d.severity != Severity::Error {
                continue;
            }
            let key = (
                d.code,
                d.node_id.clone(),
                d.related_node_id.clone(),
                d.interaction_id.clone(),
                d.attribute.clone(),
            );
            if seen.insert(key) {
                out.push(format!("[{}] {}: {}", d.code.as_str(), d.node_id, d.message));
            }
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn push_missing_target(
    diagnostics: &mut Vec<Diagnostic>,
    node_id: &str,
    frame_id: &str,
    target: &str,
    interaction_id: &str,
    attribute: Option<String>,
    value: Option<String>,
    message: String,
) {
    diagnostics.push(Diagnostic {
        severity: Severity::Error,
        code: DiagnosticCode::MissingActionTarget,
        node_id: node_id.to_owned(),
        frame_id: frame_id.to_owned(),
        related_node_id: Some(target.to_owned()),
        interaction_id: Some(interaction_id.to_owned()),
        attribute,
        value,
        message,
    });
}

impl Document {
    pub fn interaction_graph(
        &self,
        root_id: Option<&str>,
        options: GraphOptions,
    ) -> Result<InteractionGraph, String> {
        analyze(self, root_id, options)
    }
}
