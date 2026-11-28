//! Typed transactions: the one way a document changes, for the editor, the server and agents.
//!
//! Same vocabulary and JSON as `WebOperation` in the TS engine. Applying returns the inverse
//! transaction, which is what undo replays.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};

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
            BoundToComponent { id } => write!(f, "node `{id}` belongs to a component instance; edit the component instead. {kept}"),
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

/// Node ids an instance binds (live clones of a component template). The native editor
/// leaves them alone until it owns the component tools.
fn bound_ids(doc: &Document) -> HashSet<String> {
    let mut out = HashSet::new();
    for instance in doc.instances.values() {
        if let Some(bindings) = instance.get("bindings").and_then(|b| b.as_object()) {
            out.extend(bindings.keys().cloned());
        }
    }
    out
}

impl Document {
    /// Applies `tx` to a copy of this document. Either every operation lands or none does.
    pub fn apply(&self, tx: &Transaction) -> Result<TransactionResult, ApplyError> {
        let mut doc = self.clone();
        let mut inverse: Vec<Operation> = Vec::new();
        let mut changed = HashSet::new();
        let bound = bound_ids(&doc);
        let guard = |id: &str| if bound.contains(id) { Err(ApplyError::BoundToComponent { id: id.into() }) } else { Ok(()) };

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
                        guard(parent)?;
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
                    inverse.push(Operation::NodeDelete { id: node.id().into() });
                }
                Operation::NodePatch { id, patch } => {
                    guard(id)?;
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
                }
                Operation::NodeMove { id, parent_id, order } => {
                    guard(id)?;
                    let current = doc.nodes.get(id).ok_or_else(|| ApplyError::MissingNode { id: id.clone(), op: "node.move" })?;
                    let (prev_parent, prev_order) = (current.parent_id().map(str::to_owned), current.order());
                    if let Some(parent) = parent_id {
                        guard(parent)?;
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
                    if let Some(node) = doc.nodes.get_mut(id) {
                        node.set_place(parent_id.clone(), *order);
                    }
                    changed.insert(id.clone());
                    inverse.push(Operation::NodeMove { id: id.clone(), parent_id: prev_parent, order: prev_order });
                }
                Operation::NodeDelete { id } => {
                    guard(id)?;
                    if !doc.nodes.contains_key(id) {
                        return Err(ApplyError::MissingNode { id: id.clone(), op: "node.delete" });
                    }
                    let index = doc.index();
                    let mut subtree = vec![id.clone()];
                    subtree.extend(doc.descendants(&index, id));
                    // Re-inserting parents before children rebuilds the subtree on undo.
                    let mut restore = Vec::with_capacity(subtree.len());
                    for nid in &subtree {
                        if let Some(node) = doc.nodes.remove(nid) {
                            restore.push(Operation::NodeInsert { node });
                            changed.insert(nid.clone());
                        }
                    }
                    for op in restore.into_iter().rev() {
                        inverse.push(op);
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

fn sync_roots(doc: &mut Document) {
    let mut roots: Vec<(f64, NodeId)> =
        doc.nodes.values().filter(|n| n.parent_id().is_none()).map(|n| (n.order(), n.id().to_owned())).collect();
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
