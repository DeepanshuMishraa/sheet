//! Typed transactions: the one way a document changes, for the editor, the server and agents.
//!
//! Same vocabulary and JSON as `WebOperation` in the TS engine. Applying returns the inverse
//! transaction, which is what undo replays.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::components::{self, Component, Instance, Override};
use crate::{Document, Node, NodeId, PageSize, STAGE_MAIN_KEY, StyleRule, StyleSheet};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum NodePatch {
    Element {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tag: Option<String>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        attributes: BTreeMap<String, Option<String>>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        styles: BTreeMap<String, Option<String>>,
    },
    Text {
        text: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct StylesheetPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct RulePatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selector: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declarations: Option<BTreeMap<String, Option<String>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conditions: Option<Vec<crate::Condition>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum Operation {
    #[serde(rename = "page.resize")]
    PageResize { width: f64, height: f64 },
    #[serde(rename = "page.reset")]
    PageReset,
    #[serde(rename = "page.setName")]
    PageSetName { name: Option<String> },
    #[serde(rename = "page.setStage", rename_all = "camelCase")]
    PageSetStage { page_id: Option<NodeId>, color: Option<String> },
    #[serde(rename = "node.insert")]
    NodeInsert { node: Node },
    #[serde(rename = "node.patch")]
    NodePatch { id: NodeId, patch: NodePatch },
    #[serde(rename = "node.move", rename_all = "camelCase")]
    NodeMove { id: NodeId, parent_id: Option<NodeId>, order: f64 },
    #[serde(rename = "node.delete")]
    NodeDelete { id: NodeId },
    #[serde(rename = "stylesheet.insert")]
    StylesheetInsert { stylesheet: StyleSheet },
    #[serde(rename = "stylesheet.patch")]
    StylesheetPatch { id: String, patch: StylesheetPatch },
    #[serde(rename = "stylesheet.delete")]
    StylesheetDelete { id: String },
    #[serde(rename = "rule.insert", rename_all = "camelCase")]
    RuleInsert { stylesheet_id: String, rule: StyleRule },
    #[serde(rename = "rule.patch", rename_all = "camelCase")]
    RulePatch { stylesheet_id: String, id: String, patch: RulePatch },
    #[serde(rename = "rule.move", rename_all = "camelCase")]
    RuleMove { stylesheet_id: String, id: String, order: f64 },
    #[serde(rename = "rule.delete", rename_all = "camelCase")]
    RuleDelete { stylesheet_id: String, id: String },
    #[serde(rename = "component.define")]
    ComponentDefine {
        component: Component,
        template: Vec<Node>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stylesheet: Option<StyleSheet>,
    },
    #[serde(rename = "component.delete")]
    ComponentDelete { id: String },
    #[serde(rename = "component.rename")]
    ComponentRename { id: String, name: String },
    #[serde(rename = "instance.create", rename_all = "camelCase")]
    InstanceCreate {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        /// Lets a later operation in the same transaction address the new root.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        root_id: Option<NodeId>,
        component_id: String,
        parent_id: Option<NodeId>,
        order: f64,
    },
    #[serde(rename = "instance.delete")]
    InstanceDelete { id: String },
    #[serde(rename = "instance.setOverride", rename_all = "camelCase")]
    InstanceSetOverride { instance_id: String, id: NodeId, #[serde(rename = "override")] value: Override },
    #[serde(rename = "instance.clearOverride", rename_all = "camelCase")]
    InstanceClearOverride { instance_id: String, id: NodeId },
    #[serde(rename = "instance.restore")]
    InstanceRestore { instance: Instance },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Transaction {
    pub id: String,
    pub label: String,
    pub operations: Vec<Operation>,
}

impl Transaction {
    pub fn new(label: impl Into<String>, operations: Vec<Operation>) -> Transaction {
        Transaction { id: crate::new_id("tx"), label: label.into(), operations }
    }
}

#[derive(Clone, Debug)]
pub struct TransactionResult {
    pub document: Document,
    pub inverse: Transaction,
    pub changed: HashSet<NodeId>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ApplyError {
    MissingNode { id: NodeId, op: &'static str },
    NodeExists { id: NodeId },
    PatchKindMismatch { id: NodeId },
    BadParent { id: NodeId, parent: NodeId, reason: &'static str },
    MissingStylesheet { id: String },
    StylesheetExists { id: String },
    MissingRule { stylesheet: String, id: String },
    RuleExists { stylesheet: String, id: String },
    MissingPage { id: NodeId },
    BoundToComponent { id: NodeId },
    TooManyNodes,
    /// A component or instance operation that does not hold (the reason says which).
    Component { reason: String },
}

impl std::fmt::Display for ApplyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use ApplyError::*;
        let kept = "the document was left as it was";
        match self {
            MissingNode { id, op } => write!(f, "{op}: node `{id}` does not exist; {kept}. Read the tree again for current ids"),
            NodeExists { id } => write!(f, "node.insert: `{id}` already exists; {kept}. Use a fresh id"),
            PatchKindMismatch { id } => write!(f, "node.patch: the patch kind does not match node `{id}`; {kept}"),
            BadParent { id, parent, reason } => write!(f, "cannot place `{id}` under `{parent}`: {reason}; {kept}"),
            MissingStylesheet { id } => write!(f, "stylesheet `{id}` does not exist; {kept}"),
            StylesheetExists { id } => write!(f, "stylesheet `{id}` already exists; {kept}"),
            MissingRule { stylesheet, id } => write!(f, "rule `{id}` is not in stylesheet `{stylesheet}`; {kept}"),
            RuleExists { stylesheet, id } => write!(f, "rule `{id}` already exists in `{stylesheet}`; {kept}"),
            MissingPage { id } => write!(f, "page `{id}` does not exist; {kept}"),
            BoundToComponent { id } => write!(f, "node `{id}` belongs to a component instance; use instance.setOverride, or edit the component's template. {kept}"),
            Component { reason } => write!(f, "{reason}; {kept}"),
            TooManyNodes => write!(f, "the document would pass {} nodes; {kept}", crate::MAX_NODES),
        }
    }
}

impl std::error::Error for ApplyError {}

fn merge(target: &mut BTreeMap<String, String>, patch: &BTreeMap<String, Option<String>>) -> BTreeMap<String, Option<String>> {
    let mut previous = BTreeMap::new();
    for (key, value) in patch {
        previous.insert(key.clone(), target.get(key).cloned());
        match value {
            Some(v) => {
                target.insert(key.clone(), v.clone());
            }
            None => {
                target.remove(key);
            }
        }
    }
    previous
}

fn comp(reason: impl Into<String>) -> ApplyError {
    ApplyError::Component { reason: reason.into() }
}

/// Removes `root`'s subtree, prunes instance records it touched, and records the inverse:
/// node inserts parents first, then the record restores.
fn remove_subtree(doc: &mut Document, root: &str, inverse: &mut Vec<Operation>, changed: &mut HashSet<NodeId>) {
    let ids = components::subtree(doc, root);
    let removed: HashSet<NodeId> = ids.iter().cloned().collect();
    let snaps = components::prune_records(doc, &removed);
    // `inverse` is reversed at the end, so push what must run last first.
    for snap in snaps {
        inverse.push(Operation::InstanceRestore { instance: snap });
    }
    let mut restore = Vec::new();
    for id in &ids {
        if let Some(node) = doc.nodes.remove(id) {
            restore.push(Operation::NodeInsert { node });
            changed.insert(id.clone());
        }
    }
    for op in restore.into_iter().rev() {
        inverse.push(op);
    }
}

impl Document {
    /// Applies `tx` to a copy of this document. Either every operation lands or none does.
    pub fn apply(&self, tx: &Transaction) -> Result<TransactionResult, ApplyError> {
        let mut doc = self.clone();
        let mut inverse: Vec<Operation> = Vec::new();
        let mut changed = HashSet::new();
        // Undo rebuilds deleted instance subtrees with inserts under bound parents; only the
        // node ids an `instance.restore` in this same transaction names may go there.
        let restoring: HashSet<NodeId> = tx
            .operations
            .iter()
            .filter_map(|op| if let Operation::InstanceRestore { instance } = op { Some(instance.bindings.keys().cloned()) } else { None })
            .flatten()
            .collect();

        for op in &tx.operations {
            match op {
                Operation::PageResize { width, height } => {
                    let prev = doc.metadata.page.replace(PageSize { width: *width, height: *height });
                    inverse.push(prev.map_or(Operation::PageReset, |p| Operation::PageResize { width: p.width, height: p.height }));
                }
                Operation::PageReset => {
                    let prev = doc.metadata.page.take();
                    inverse.push(prev.map_or(Operation::PageReset, |p| Operation::PageResize { width: p.width, height: p.height }));
                }
                Operation::PageSetName { name } => {
                    let prev = std::mem::replace(&mut doc.metadata.page_one_name, name.clone());
                    inverse.push(Operation::PageSetName { name: prev });
                }
                Operation::PageSetStage { page_id, color } => {
                    if let Some(id) = page_id
                        && !doc.nodes.contains_key(id)
                    {
                        return Err(ApplyError::MissingPage { id: id.clone() });
                    }
                    let key = page_id.clone().unwrap_or_else(|| STAGE_MAIN_KEY.into());
                    let mut colors = doc.metadata.stage_colors.take().unwrap_or_default();
                    let prev = match color {
                        Some(c) => colors.insert(key, c.clone()),
                        None => colors.remove(&key),
                    };
                    doc.metadata.stage_colors = if colors.is_empty() { None } else { Some(colors) };
                    inverse.push(Operation::PageSetStage { page_id: page_id.clone(), color: prev });
                }
                Operation::NodeInsert { node } => {
                    if doc.nodes.contains_key(node.id()) {
                        return Err(ApplyError::NodeExists { id: node.id().into() });
                    }
                    if let Some(parent) = node.parent_id() {
                        if doc.bound_index().contains_key(parent) && !restoring.contains(node.id()) {
                            return Err(ApplyError::BoundToComponent { id: parent.into() });
                        }
                        match doc.nodes.get(parent) {
                            Some(Node::Element(_)) => {}
                            Some(Node::Text(_)) => return Err(ApplyError::BadParent { id: node.id().into(), parent: parent.into(), reason: "text nodes hold no children" }),
                            None => return Err(ApplyError::MissingNode { id: parent.into(), op: "node.insert" }),
                        }
                    }
                    if doc.nodes.len() >= crate::MAX_NODES {
                        return Err(ApplyError::TooManyNodes);
                    }
                    doc.nodes.insert(node.id().into(), node.clone());
                    changed.insert(node.id().to_owned());
                    // A template insert clones under every bound parent; deleting the template
                    // node on undo cascades the clones out.
                    if let Some(parent) = node.parent_id()
                        && let Some(owner) = doc.template_owner(parent)
                    {
                        for outer in doc.instances_of(&owner) {
                            let live_parent = doc.bound_clone(&outer, parent).ok_or_else(|| comp(format!("instance {outer} is missing its template content")))?;
                            let mut clone = node.clone();
                            let nid = crate::new_id(if matches!(node, Node::Text(_)) { "text" } else { "element" });
                            clone.set_id(nid.clone());
                            clone.set_place(Some(live_parent), node.order());
                            doc.nodes.insert(nid.clone(), clone);
                            if let Some(rec) = doc.instances.get_mut(&outer) {
                                rec.bindings.insert(nid.clone(), node.id().to_owned());
                            }
                            changed.insert(nid);
                        }
                    }
                    inverse.push(Operation::NodeDelete { id: node.id().into() });
                }
                Operation::NodePatch { id, patch } => {
                    if doc.bound_index().contains_key(id) {
                        return Err(ApplyError::BoundToComponent { id: id.clone() });
                    }
                    let current = doc.nodes.get_mut(id).ok_or_else(|| ApplyError::MissingNode { id: id.clone(), op: "node.patch" })?;
                    match (current, patch) {
                        (Node::Text(t), NodePatch::Text { text }) => {
                            let prev = std::mem::replace(&mut t.text, text.clone());
                            inverse.push(Operation::NodePatch { id: id.clone(), patch: NodePatch::Text { text: prev } });
                        }
                        (Node::Element(e), NodePatch::Element { tag, attributes, styles }) => {
                            let prev_tag = tag.as_ref().map(|t| std::mem::replace(&mut e.tag, t.clone()));
                            let prev_attrs = merge(&mut e.attributes, attributes);
                            let prev_styles = merge(&mut e.styles, styles);
                            inverse.push(Operation::NodePatch {
                                id: id.clone(),
                                patch: NodePatch::Element { tag: prev_tag, attributes: prev_attrs, styles: prev_styles },
                            });
                        }
                        _ => return Err(ApplyError::PatchKindMismatch { id: id.clone() }),
                    }
                    changed.insert(id.clone());
                    if doc.template_owner(id).is_some() {
                        components::propagate_patch(&mut doc, id, &mut changed).map_err(comp)?;
                    }
                }
                Operation::NodeMove { id, parent_id, order } => {
                    let bound = doc.bound_index();
                    let current = doc.nodes.get(id).ok_or_else(|| ApplyError::MissingNode { id: id.clone(), op: "node.move" })?;
                    let (prev_parent, prev_order) = (current.parent_id().map(str::to_owned), current.order());
                    if bound.contains_key(id)
                        && (doc.instance_rooted_at(id).is_none() || prev_parent.as_ref().is_some_and(|p| bound.contains_key(p)))
                    {
                        return Err(ApplyError::BoundToComponent { id: id.clone() });
                    }
                    if let Some(parent) = parent_id {
                        if bound.contains_key(parent) {
                            return Err(ApplyError::BoundToComponent { id: parent.clone() });
                        }
                        if !matches!(doc.nodes.get(parent), Some(Node::Element(_))) {
                            return Err(ApplyError::BadParent { id: id.clone(), parent: parent.clone(), reason: "the parent must be an element" });
                        }
                        // Refuse a move into its own subtree.
                        let mut cursor = Some(parent.as_str());
                        while let Some(c) = cursor {
                            if c == id {
                                return Err(ApplyError::BadParent { id: id.clone(), parent: parent.clone(), reason: "a node cannot move inside itself" });
                            }
                            cursor = doc.nodes.get(c).and_then(Node::parent_id);
                        }
                    }
                    let owner = doc.template_owner(id);
                    let parent_owner = parent_id.as_deref().and_then(|p| doc.template_owner(p));
                    match (&owner, parent_id) {
                        (Some(o), Some(_)) if parent_owner.as_ref() != Some(o) => return Err(comp("a template node cannot move outside its component template")),
                        (Some(_), None) if prev_parent.is_some() => return Err(comp("a template node cannot move outside its component template")),
                        (None, Some(_)) if parent_owner.is_some() => return Err(comp("a live node cannot move into a component template")),
                        _ => {}
                    }
                    if let Some(node) = doc.nodes.get_mut(id) {
                        node.set_place(parent_id.clone(), *order);
                    }
                    changed.insert(id.clone());
                    if let Some(o) = owner {
                        for outer in doc.instances_of(&o) {
                            let clone = doc.bound_clone(&outer, id).ok_or_else(|| comp(format!("instance {outer} is missing its template content")))?;
                            let live_parent = match parent_id {
                                Some(p) => Some(doc.bound_clone(&outer, p).ok_or_else(|| comp(format!("instance {outer} is missing its template content")))?),
                                None => doc.nodes.get(&clone).and_then(|n| n.parent_id().map(str::to_owned)),
                            };
                            if let Some(n) = doc.nodes.get_mut(&clone) {
                                n.set_place(live_parent, *order);
                            }
                            changed.insert(clone);
                        }
                    }
                    inverse.push(Operation::NodeMove { id: id.clone(), parent_id: prev_parent, order: prev_order });
                }
                Operation::NodeDelete { id } => {
                    if doc.bound_index().contains_key(id) {
                        return Err(ApplyError::BoundToComponent { id: id.clone() });
                    }
                    if !doc.nodes.contains_key(id) {
                        return Err(ApplyError::MissingNode { id: id.clone(), op: "node.delete" });
                    }
                    let mut removals = vec![id.clone()];
                    if let Some(owner) = doc.template_owner(id) {
                        for outer in doc.instances_of(&owner) {
                            removals.push(doc.bound_clone(&outer, id).ok_or_else(|| comp(format!("instance {outer} is missing its template content")))?);
                        }
                    }
                    for root in removals {
                        remove_subtree(&mut doc, &root, &mut inverse, &mut changed);
                    }
                }
                Operation::StylesheetInsert { stylesheet } => {
                    if doc.stylesheets.contains_key(&stylesheet.id) {
                        return Err(ApplyError::StylesheetExists { id: stylesheet.id.clone() });
                    }
                    doc.stylesheets.insert(stylesheet.id.clone(), stylesheet.clone());
                    sync_stylesheet_order(&mut doc);
                    inverse.push(Operation::StylesheetDelete { id: stylesheet.id.clone() });
                }
                Operation::StylesheetPatch { id, patch } => {
                    let sheet = doc.stylesheets.get_mut(id).ok_or_else(|| ApplyError::MissingStylesheet { id: id.clone() })?;
                    let prev = StylesheetPatch {
                        name: patch.name.as_ref().map(|n| std::mem::replace(&mut sheet.name, n.clone())),
                        order: patch.order.map(|o| std::mem::replace(&mut sheet.order, o)),
                    };
                    sync_stylesheet_order(&mut doc);
                    inverse.push(Operation::StylesheetPatch { id: id.clone(), patch: prev });
                }
                Operation::StylesheetDelete { id } => {
                    let sheet = doc.stylesheets.remove(id).ok_or_else(|| ApplyError::MissingStylesheet { id: id.clone() })?;
                    sync_stylesheet_order(&mut doc);
                    inverse.push(Operation::StylesheetInsert { stylesheet: sheet });
                }
                Operation::RuleInsert { stylesheet_id, rule } => {
                    let sheet = doc.stylesheets.get_mut(stylesheet_id).ok_or_else(|| ApplyError::MissingStylesheet { id: stylesheet_id.clone() })?;
                    if sheet.rules.contains_key(&rule.id) {
                        return Err(ApplyError::RuleExists { stylesheet: stylesheet_id.clone(), id: rule.id.clone() });
                    }
                    sheet.rules.insert(rule.id.clone(), rule.clone());
                    sync_rule_order(sheet);
                    inverse.push(Operation::RuleDelete { stylesheet_id: stylesheet_id.clone(), id: rule.id.clone() });
                }
                Operation::RulePatch { stylesheet_id, id, patch } => {
                    let sheet = doc.stylesheets.get_mut(stylesheet_id).ok_or_else(|| ApplyError::MissingStylesheet { id: stylesheet_id.clone() })?;
                    let rule = sheet.rules.get_mut(id).ok_or_else(|| ApplyError::MissingRule { stylesheet: stylesheet_id.clone(), id: id.clone() })?;
                    let prev = RulePatch {
                        selector: patch.selector.as_ref().map(|s| std::mem::replace(&mut rule.selector, s.clone())),
                        declarations: patch.declarations.as_ref().map(|d| merge(&mut rule.declarations, d)),
                        conditions: patch.conditions.as_ref().map(|c| std::mem::replace(&mut rule.conditions, c.clone())),
                    };
                    inverse.push(Operation::RulePatch { stylesheet_id: stylesheet_id.clone(), id: id.clone(), patch: prev });
                }
                Operation::RuleMove { stylesheet_id, id, order } => {
                    let sheet = doc.stylesheets.get_mut(stylesheet_id).ok_or_else(|| ApplyError::MissingStylesheet { id: stylesheet_id.clone() })?;
                    let rule = sheet.rules.get_mut(id).ok_or_else(|| ApplyError::MissingRule { stylesheet: stylesheet_id.clone(), id: id.clone() })?;
                    let prev = std::mem::replace(&mut rule.order, *order);
                    sync_rule_order(sheet);
                    inverse.push(Operation::RuleMove { stylesheet_id: stylesheet_id.clone(), id: id.clone(), order: prev });
                }
                Operation::RuleDelete { stylesheet_id, id } => {
                    let sheet = doc.stylesheets.get_mut(stylesheet_id).ok_or_else(|| ApplyError::MissingStylesheet { id: stylesheet_id.clone() })?;
                    let rule = sheet.rules.remove(id).ok_or_else(|| ApplyError::MissingRule { stylesheet: stylesheet_id.clone(), id: id.clone() })?;
                    sync_rule_order(sheet);
                    inverse.push(Operation::RuleInsert { stylesheet_id: stylesheet_id.clone(), rule });
                }
                Operation::ComponentDefine { component, template, stylesheet } => {
                    if doc.components.contains_key(&component.id) {
                        return Err(comp(format!("component {} already exists", component.id)));
                    }
                    if doc.components.len() >= components::MAX_COMPONENTS {
                        return Err(comp("the document has too many components"));
                    }
                    let ids: HashSet<&str> = template.iter().map(Node::id).collect();
                    if ids.len() != template.len() {
                        return Err(comp("the component template repeats a node id"));
                    }
                    for n in template {
                        if doc.nodes.contains_key(n.id()) {
                            return Err(ApplyError::NodeExists { id: n.id().into() });
                        }
                        if n.parent_id().is_some_and(|p| !ids.contains(p)) {
                            return Err(comp(format!("template node {} has a parent outside the template", n.id())));
                        }
                    }
                    let roots: Vec<&str> = template.iter().filter(|n| n.parent_id().is_none()).map(Node::id).collect();
                    if component.template_root_ids.len() != 1 || roots.len() != 1 || roots[0] != component.template_root_ids[0] {
                        return Err(comp("a component needs exactly one template root, named in templateRootIds"));
                    }
                    if !matches!(template.iter().find(|n| n.id() == roots[0]), Some(Node::Element(_))) {
                        return Err(comp("a component's template root must be an element"));
                    }
                    if let Some(sheet) = stylesheet
                        && doc.stylesheets.contains_key(&sheet.id)
                    {
                        return Err(ApplyError::StylesheetExists { id: sheet.id.clone() });
                    }
                    for n in template {
                        doc.nodes.insert(n.id().into(), n.clone());
                        changed.insert(n.id().into());
                    }
                    doc.components.insert(component.id.clone(), component.clone());
                    if let Some(sheet) = stylesheet {
                        doc.stylesheets.insert(sheet.id.clone(), sheet.clone());
                        sync_stylesheet_order(&mut doc);
                    }
                    inverse.push(Operation::ComponentDelete { id: component.id.clone() });
                }
                Operation::ComponentRename { id, name } => {
                    let name = name.trim();
                    if name.is_empty() || name.chars().count() > 200 {
                        return Err(comp("a component name needs 1 to 200 characters"));
                    }
                    let component = doc.components.get_mut(id).ok_or_else(|| comp(format!("component {id} does not exist")))?;
                    let prev = std::mem::replace(&mut component.name, name.to_owned());
                    inverse.push(Operation::ComponentRename { id: id.clone(), name: prev });
                }
                Operation::ComponentDelete { id } => {
                    let component = doc.components.get(id).cloned().ok_or_else(|| comp(format!("component {id} does not exist")))?;
                    let users = doc.instances_of(id);
                    if !users.is_empty() {
                        return Err(comp(format!("component \"{}\" still has {} instance(s); delete them first", component.name, users.len())));
                    }
                    let root = component.template_root_ids.first().cloned().unwrap_or_default();
                    let ids = components::subtree(&doc, &root);
                    let removed_set: HashSet<NodeId> = ids.iter().cloned().collect();
                    let snaps = components::prune_records(&mut doc, &removed_set);
                    let removed: Vec<Node> = ids.iter().filter_map(|n| doc.nodes.remove(n)).collect();
                    for n in &removed {
                        changed.insert(n.id().to_owned());
                    }
                    let sheet = component.stylesheet_id.as_ref().and_then(|s| doc.stylesheets.remove(s));
                    if sheet.is_some() {
                        sync_stylesheet_order(&mut doc);
                    }
                    doc.components.remove(id);
                    for snap in snaps {
                        inverse.push(Operation::InstanceRestore { instance: snap });
                    }
                    inverse.push(Operation::ComponentDefine { component, template: removed, stylesheet: sheet });
                }
                Operation::InstanceCreate { id, root_id, component_id, parent_id, order } => {
                    let component = doc.components.get(component_id).cloned().ok_or_else(|| comp(format!("component {component_id} does not exist")))?;
                    if doc.instances.len() >= components::MAX_INSTANCES {
                        return Err(comp("the document has too many instances"));
                    }
                    let record_id = id.clone().unwrap_or_else(|| crate::new_id("instance"));
                    if doc.instances.contains_key(&record_id) {
                        return Err(comp(format!("instance {record_id} already exists")));
                    }
                    let root_id = root_id.clone().unwrap_or_else(|| crate::new_id("element"));
                    if doc.nodes.contains_key(&root_id) {
                        return Err(ApplyError::NodeExists { id: root_id });
                    }
                    if let Some(p) = parent_id {
                        if !matches!(doc.nodes.get(p), Some(Node::Element(_))) {
                            return Err(ApplyError::BadParent { id: record_id.clone(), parent: p.clone(), reason: "the parent must be an element" });
                        }
                        if doc.bound_index().contains_key(p) {
                            return Err(comp("an instance cannot go inside another instance's content; edit that component's template instead"));
                        }
                    }
                    let template_root = component.template_root_ids.first().and_then(|r| doc.nodes.get(r)).and_then(Node::as_element).cloned().ok_or_else(|| comp(format!("component {} has no element template root", component.id)))?;
                    let owner = parent_id.as_deref().and_then(|p| doc.template_owner(p));
                    if let (Some(owner), Some(parent)) = (owner, parent_id) {
                        if doc.creates_cycle(&owner, &component.id) {
                            return Err(comp(format!("nesting \"{}\" there would make components contain each other", component.name)));
                        }
                        // A placeholder in the template, expanded in every instance of its owner.
                        let placeholder = Node::Element(crate::ElementNode {
                            id: root_id,
                            parent_id: Some(parent.clone()),
                            order: *order,
                            namespace: crate::Namespace::Html,
                            tag: template_root.tag.clone(),
                            attributes: Default::default(),
                            styles: Default::default(),
                        });
                        let pid = placeholder.id().to_owned();
                        doc.nodes.insert(pid.clone(), placeholder.clone());
                        changed.insert(pid.clone());
                        let nested = Instance { id: record_id.clone(), component_id: component.id.clone(), root_id: pid.clone(), bindings: [(pid.clone(), template_root.id.clone())].into(), overrides: Default::default() };
                        doc.instances.insert(record_id.clone(), nested.clone());
                        for outer in doc.instances_of(&owner) {
                            let live_parent = doc.bound_clone(&outer, parent).ok_or_else(|| comp(format!("instance {outer} is missing its template content")))?;
                            let mut clone = placeholder.clone();
                            let cid = crate::new_id("element");
                            clone.set_id(cid.clone());
                            clone.set_place(Some(live_parent), *order);
                            doc.nodes.insert(cid.clone(), clone);
                            changed.insert(cid.clone());
                            if let Some(rec) = doc.instances.get_mut(&outer) {
                                rec.bindings.insert(cid.clone(), pid.clone());
                            }
                            components::expand_nested(&mut doc, &nested, &cid, &mut changed, 2).map_err(comp)?;
                        }
                    } else {
                        doc.nodes.insert(
                            root_id.clone(),
                            Node::Element(crate::ElementNode { id: root_id.clone(), parent_id: parent_id.clone(), order: *order, ..template_root.clone() }),
                        );
                        let mut bindings = std::collections::BTreeMap::new();
                        components::fill_instance(&mut doc, &component, &root_id, &mut bindings, &mut changed, 1).map_err(comp)?;
                        doc.instances.insert(record_id.clone(), Instance { id: record_id.clone(), component_id: component.id.clone(), root_id, bindings, overrides: Default::default() });
                    }
                    inverse.push(Operation::InstanceDelete { id: record_id });
                }
                Operation::InstanceDelete { id } => {
                    let root = doc.instances.get(id).map(|i| i.root_id.clone()).ok_or_else(|| comp(format!("instance {id} does not exist")))?;
                    remove_subtree(&mut doc, &root, &mut inverse, &mut changed);
                }
                Operation::InstanceRestore { instance } => {
                    // An upsert: it repairs pruned records alongside the inserts that rebuild them.
                    doc.instances.insert(instance.id.clone(), instance.clone());
                }
                Operation::InstanceSetOverride { instance_id, id, value } => {
                    let inst = doc.instances.get(instance_id).cloned().ok_or_else(|| comp(format!("instance {instance_id} does not exist")))?;
                    let template = inst.bindings.get(id).ok_or_else(|| comp(format!("node {id} is not bound in instance {instance_id}")))?;
                    let (Some(t), Some(live)) = (doc.nodes.get(template).cloned(), doc.nodes.get(id).cloned()) else {
                        return Err(ApplyError::MissingNode { id: id.clone(), op: "instance.setOverride" });
                    };
                    let previous = inst.overrides.get(id).cloned();
                    if previous.as_ref().is_some_and(|p| !p.same_kind(value)) {
                        return Err(comp(format!("node {id} already has a different kind of override; clear it first")));
                    }
                    let next = components::live_from_template(&t, &live, Some(value)).map_err(comp)?;
                    doc.nodes.insert(id.clone(), next);
                    if let Some(rec) = doc.instances.get_mut(instance_id) {
                        rec.overrides.insert(id.clone(), value.clone());
                    }
                    changed.insert(id.clone());
                    inverse.push(match previous {
                        None => Operation::InstanceClearOverride { instance_id: instance_id.clone(), id: id.clone() },
                        Some(p) => Operation::InstanceSetOverride { instance_id: instance_id.clone(), id: id.clone(), value: p },
                    });
                }
                Operation::InstanceClearOverride { instance_id, id } => {
                    let inst = doc.instances.get(instance_id).cloned().ok_or_else(|| comp(format!("instance {instance_id} does not exist")))?;
                    let template = inst.bindings.get(id).ok_or_else(|| comp(format!("node {id} is not bound in instance {instance_id}")))?;
                    let previous = inst.overrides.get(id).cloned().ok_or_else(|| comp(format!("node {id} has no override to clear")))?;
                    let (Some(t), Some(live)) = (doc.nodes.get(template).cloned(), doc.nodes.get(id).cloned()) else {
                        return Err(ApplyError::MissingNode { id: id.clone(), op: "instance.clearOverride" });
                    };
                    doc.nodes.insert(id.clone(), components::live_from_template(&t, &live, None).map_err(comp)?);
                    if let Some(rec) = doc.instances.get_mut(instance_id) {
                        rec.overrides.remove(id);
                    }
                    changed.insert(id.clone());
                    inverse.push(Operation::InstanceSetOverride { instance_id: instance_id.clone(), id: id.clone(), value: previous });
                }
            }
        }

        sync_roots(&mut doc);
        inverse.reverse();
        Ok(TransactionResult {
            document: doc,
            inverse: Transaction { id: crate::new_id("tx"), label: format!("Undo {}", tx.label), operations: inverse },
            changed,
        })
    }
}

/// Roots are the parentless nodes outside every component template.
fn sync_roots(doc: &mut Document) {
    let templates = doc.template_members();
    let mut roots: Vec<(f64, NodeId)> = doc
        .nodes
        .values()
        .filter(|n| n.parent_id().is_none() && !templates.contains(n.id()))
        .map(|n| (n.order(), n.id().to_owned()))
        .collect();
    roots.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    doc.roots = roots.into_iter().map(|(_, id)| id).collect();
}

fn sync_stylesheet_order(doc: &mut Document) {
    let mut sheets: Vec<(f64, String)> = doc.stylesheets.values().map(|s| (s.order, s.id.clone())).collect();
    sheets.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    doc.stylesheet_order = sheets.into_iter().map(|(_, id)| id).collect();
}

fn sync_rule_order(sheet: &mut StyleSheet) {
    let mut rules: Vec<(f64, String)> = sheet.rules.values().map(|r| (r.order, r.id.clone())).collect();
    rules.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    sheet.rule_order = rules.into_iter().map(|(_, id)| id).collect();
}

impl Document {
    /// Re-derives `roots`, `stylesheetOrder` and each `ruleOrder` from `order` fields.
    pub fn sync_orders(&mut self) {
        sync_roots(self);
        sync_stylesheet_order(self);
        for sheet in self.stylesheets.values_mut() {
            sync_rule_order(sheet);
        }
    }
}
