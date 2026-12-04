//! Components and instances, as the TS engine has them (`web-components.ts`):
//!
//! - A component is a template subtree of ordinary nodes, parked outside every page (its root
//!   has no parent and is not a document root), plus an optional stylesheet.
//! - An instance is ordinary live nodes plus a record binding each live node to its template
//!   node, and an override journal keyed by live node. Overrides come in three shapes: text,
//!   attributes, and CSS custom properties (merged into styles).
//! - Editing a template node replays onto every bound live node in the same transaction; live
//!   nodes are recomputed from (template, override) so undo stays exact.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::{Document, ElementNode, Node, NodeId};

pub const MAX_COMPONENTS: usize = 256;
pub const MAX_INSTANCES: usize = 2_000;
pub const MAX_NESTING: usize = 32;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Component {
    pub id: String,
    pub name: String,
    /// Exactly one root today, as the TS validator requires.
    pub template_root_ids: Vec<NodeId>,
    #[serde(default)]
    pub stylesheet_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum Override {
    #[serde(rename = "text")]
    Text { text: String },
    #[serde(rename = "attributes")]
    Attributes {
        attributes: BTreeMap<String, Option<String>>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        properties: BTreeMap<String, Option<String>>,
    },
    #[serde(rename = "custom-properties")]
    CustomProperties { properties: BTreeMap<String, Option<String>> },
}

impl Override {
    pub(crate) fn same_kind(&self, other: &Override) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Instance {
    pub id: String,
    pub component_id: String,
    pub root_id: NodeId,
    /// Live node → template node.
    #[serde(default)]
    pub bindings: BTreeMap<NodeId, NodeId>,
    /// Live node → its divergence from the template.
    #[serde(default)]
    pub overrides: BTreeMap<NodeId, Override>,
}

/// A bound live node: which instance holds it and which template node it mirrors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    pub instance: String,
    pub template: NodeId,
}

fn merge_record(target: &mut BTreeMap<String, String>, patch: &BTreeMap<String, Option<String>>) {
    for (k, v) in patch {
        match v {
            Some(v) => {
                target.insert(k.clone(), v.clone());
            }
            None => {
                target.remove(k);
            }
        }
    }
}

impl Document {
    /// Every node reachable from the components' template roots.
    pub fn template_members(&self) -> HashSet<NodeId> {
        let roots: HashSet<&str> = self.components.values().flat_map(|c| c.template_root_ids.iter().map(String::as_str)).collect();
        let mut out = HashSet::new();
        for id in self.nodes.keys() {
            if self.top_of(id).is_some_and(|top| roots.contains(top)) {
                out.insert(id.clone());
            }
        }
        out
    }

    /// The null-parent ancestor of `id` (itself when it has no parent).
    fn top_of<'a>(&'a self, id: &'a str) -> Option<&'a str> {
        let mut at = id;
        let mut steps = 0;
        while let Some(parent) = self.nodes.get(at)?.parent_id() {
            at = parent;
            steps += 1;
            if steps > crate::MAX_NODES {
                return None;
            }
        }
        Some(at)
    }

    /// The component whose template holds `id`, or `None` for live nodes.
    pub fn template_owner(&self, id: &str) -> Option<String> {
        let top = self.top_of(id)?;
        self.components.values().find(|c| c.template_root_ids.iter().any(|r| r == top)).map(|c| c.id.clone())
    }

    /// Live node → its binding, across every instance.
    pub fn bound_index(&self) -> HashMap<NodeId, Binding> {
        let mut out = HashMap::new();
        for inst in self.instances.values() {
            for (live, template) in &inst.bindings {
                out.insert(live.clone(), Binding { instance: inst.id.clone(), template: template.clone() });
            }
        }
        out
    }

    /// The instance whose root is `id`.
    pub fn instance_rooted_at(&self, id: &str) -> Option<&Instance> {
        self.instances.values().find(|i| i.root_id == id)
    }

    pub(crate) fn instances_of(&self, component: &str) -> Vec<String> {
        self.instances.values().filter(|i| i.component_id == component).map(|i| i.id.clone()).collect()
    }

    /// The live clone of `template` within instance `inst`.
    pub(crate) fn bound_clone(&self, inst: &str, template: &str) -> Option<NodeId> {
        let i = self.instances.get(inst)?;
        i.bindings.iter().find(|(live, t)| t.as_str() == template && self.nodes.contains_key(*live)).map(|(l, _)| l.clone())
    }

    /// Records rooted inside `component`'s template: nested placeholders.
    fn nested_records_of(&self, component: &str) -> Vec<Instance> {
        self.instances.values().filter(|i| self.template_owner(&i.root_id).as_deref() == Some(component)).cloned().collect()
    }

    /// Whether putting an instance of `to` inside `from`'s template would make a cycle.
    pub fn creates_cycle(&self, from: &str, to: &str) -> bool {
        if from == to {
            return true;
        }
        // Edges: component X → C when an instance of C sits inside X's template.
        let mut edges: HashMap<String, Vec<String>> = HashMap::new();
        for inst in self.instances.values() {
            if let Some(owner) = self.template_owner(&inst.root_id) {
                edges.entry(owner).or_default().push(inst.component_id.clone());
            }
        }
        // Would `to` reach `from`?
        let mut stack = vec![to.to_owned()];
        let mut seen = HashSet::new();
        while let Some(c) = stack.pop() {
            if c == from {
                return true;
            }
            if seen.insert(c.clone()) {
                stack.extend(edges.get(&c).cloned().unwrap_or_default());
            }
        }
        false
    }
}

/// A live node recomputed from its template and its override (refresh, then apply).
pub fn live_from_template(template: &Node, live: &Node, ov: Option<&Override>) -> Result<Node, String> {
    match (template, live) {
        (Node::Text(t), Node::Text(l)) => {
            let text = match ov {
                Some(Override::Text { text }) => text.clone(),
                _ => t.text.clone(),
            };
            Ok(Node::Text(crate::TextNode { text, ..l.clone() }))
        }
        (Node::Element(t), Node::Element(l)) => {
            let mut e = ElementNode { tag: t.tag.clone(), attributes: t.attributes.clone(), styles: t.styles.clone(), ..l.clone() };
            match ov {
                None => {}
                Some(Override::Text { .. }) => return Err(format!("a text override cannot apply to element {}", l.id)),
                Some(Override::Attributes { attributes, properties }) => {
                    merge_record(&mut e.attributes, attributes);
                    merge_record(&mut e.styles, properties);
                }
                Some(Override::CustomProperties { properties }) => merge_record(&mut e.styles, properties),
            }
            Ok(Node::Element(e))
        }
        _ => Err(format!("instance binding kind does not match for {}", live.id())),
    }
}

/// Fills live root `live_root` with `component`'s template content, cloning the template's
/// descendants beneath it and expanding nested placeholders. Extends `bindings`.
pub(crate) fn fill_instance(doc: &mut Document, component: &Component, live_root: &str, bindings: &mut BTreeMap<NodeId, NodeId>, changed: &mut HashSet<NodeId>, depth: usize) -> Result<(), String> {
    if depth > MAX_NESTING {
        return Err("components nest deeper than 32 levels".into());
    }
    let template_root = component.template_root_ids.first().and_then(|id| doc.nodes.get(id)).cloned();
    let (Some(Node::Element(t)), Some(Node::Element(l))) = (template_root, doc.nodes.get(live_root).cloned()) else {
        return Err(format!("an instance of component {} cannot be built: its template root is missing", component.id));
    };
    doc.nodes.insert(live_root.to_owned(), Node::Element(ElementNode { tag: t.tag.clone(), attributes: t.attributes.clone(), styles: t.styles.clone(), ..l }));
    bindings.insert(live_root.to_owned(), t.id.clone());
    changed.insert(live_root.to_owned());
    let mut clone_map: HashMap<NodeId, NodeId> = HashMap::from([(t.id.clone(), live_root.to_owned())]);
    let mut stack = vec![(t.id.clone(), live_root.to_owned())];
    while let Some((tp, lp)) = stack.pop() {
        let mut kids: Vec<Node> = doc.nodes.values().filter(|n| n.parent_id() == Some(tp.as_str())).cloned().collect();
        kids.sort_by(|a, b| a.order().total_cmp(&b.order()).then_with(|| a.id().cmp(b.id())));
        for child in kids {
            let mut clone = child.clone();
            let new_id = crate::new_id(if matches!(child, Node::Text(_)) { "text" } else { "element" });
            clone.set_id(new_id.clone());
            clone.set_place(Some(lp.clone()), child.order());
            doc.nodes.insert(new_id.clone(), clone);
            bindings.insert(new_id.clone(), child.id().to_owned());
            clone_map.insert(child.id().to_owned(), new_id.clone());
            changed.insert(new_id.clone());
            if matches!(child, Node::Element(_)) {
                stack.push((child.id().to_owned(), new_id));
            }
        }
    }
    for nested in doc.nested_records_of(&component.id) {
        if let Some(placeholder) = clone_map.get(&nested.root_id).cloned() {
            expand_nested(doc, &nested, &placeholder, changed, depth + 1)?;
        }
    }
    Ok(())
}

/// Materializes a template placeholder's live clone and records it as its own instance.
pub(crate) fn expand_nested(doc: &mut Document, nested: &Instance, live_placeholder: &str, changed: &mut HashSet<NodeId>, depth: usize) -> Result<(), String> {
    if doc.instances.len() >= MAX_INSTANCES {
        return Err("the document has too many instances".into());
    }
    let component = doc.components.get(&nested.component_id).cloned().ok_or_else(|| format!("component {} does not exist", nested.component_id))?;
    let mut bindings = BTreeMap::new();
    fill_instance(doc, &component, live_placeholder, &mut bindings, changed, depth)?;
    let id = crate::new_id("instance");
    doc.instances.insert(id.clone(), Instance { id, component_id: component.id.clone(), root_id: live_placeholder.to_owned(), bindings, overrides: BTreeMap::new() });
    Ok(())
}

/// Drops instance records (or their bindings) that name removed nodes; returns snapshots of
/// every record it touched, for `instance.restore` on undo.
pub(crate) fn prune_records(doc: &mut Document, removed: &HashSet<NodeId>) -> Vec<Instance> {
    let mut snaps = Vec::new();
    let ids: Vec<String> = doc.instances.keys().cloned().collect();
    for id in ids {
        let Some(inst) = doc.instances.get(&id).cloned() else { continue };
        if removed.contains(&inst.root_id) {
            snaps.push(inst);
            doc.instances.remove(&id);
            continue;
        }
        let touched = inst.bindings.iter().any(|(l, t)| removed.contains(l) || removed.contains(t));
        if !touched {
            continue;
        }
        snaps.push(inst.clone());
        if let Some(rec) = doc.instances.get_mut(&id) {
            rec.bindings.retain(|l, t| !removed.contains(l) && !removed.contains(t));
            rec.overrides.retain(|l, _| !removed.contains(l));
        }
    }
    snaps
}

/// Recomputes every live node bound to template node `template` (after a template patch).
pub(crate) fn propagate_patch(doc: &mut Document, template: &str, changed: &mut HashSet<NodeId>) -> Result<(), String> {
    let Some(t) = doc.nodes.get(template).cloned() else { return Ok(()) };
    let targets: Vec<(NodeId, Option<Override>)> = doc
        .instances
        .values()
        .flat_map(|i| i.bindings.iter().filter(|(_, tid)| tid.as_str() == template).map(|(l, _)| (l.clone(), i.overrides.get(l).cloned())))
        .collect();
    for (live_id, ov) in targets {
        if let Some(live) = doc.nodes.get(&live_id).cloned() {
            doc.nodes.insert(live_id.clone(), live_from_template(&t, &live, ov.as_ref())?);
            changed.insert(live_id);
        }
    }
    Ok(())
}

/// Every node in `id`'s subtree, parents first.
pub(crate) fn subtree(doc: &Document, id: &str) -> Vec<NodeId> {
    let index = doc.index();
    let mut out = vec![id.to_owned()];
    out.extend(doc.descendants(&index, id));
    out
}
