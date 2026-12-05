//! The stylesheet rules that style one element, for the inspector's CSS list: what an agent
//! or an import wrote as class CSS, Tailwind variants or `:hover` looks, which inline styles
//! don't show.
//!
//! Matching walks the document directly rather than a styled tree, so asking about one element
//! costs one pass over the rules.

use std::collections::BTreeMap;

use sheet_model::{Condition, Document, Index};

use crate::cascade::media_matches;
use crate::selector::{Element, matches, parse_list};

/// When a rule applies to the element.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Rest,
    /// Only while the pointer is over the element (or a descendant).
    Hover,
}

/// A rule that styles the element.
#[derive(Clone, Debug, PartialEq)]
pub struct Matched {
    /// The name of the stylesheet that holds it.
    pub sheet: String,
    pub selector: String,
    /// `@media`, `@container` or `@supports` around it, as written.
    pub conditions: Vec<String>,
    pub declarations: BTreeMap<String, String>,
    pub state: State,
}

#[derive(Clone, Copy)]
struct DocEl<'a> {
    doc: &'a Document,
    index: &'a Index,
    id: &'a str,
    /// The hovered element, when asking for hover looks.
    hovered: Option<&'a str>,
}

impl<'a> DocEl<'a> {
    fn at(self, id: &'a str) -> DocEl<'a> {
        DocEl { id, ..self }
    }
    fn siblings(&self) -> Vec<&'a str> {
        let parent = self.doc.nodes.get(self.id).and_then(|n| n.parent_id());
        let ids: &'a [String] = match parent {
            Some(p) => self.index.children(p),
            None => &self.doc.roots,
        };
        ids.iter().map(String::as_str).filter(|id| self.doc.element(id).is_some()).collect()
    }
}

impl<'a> Element for DocEl<'a> {
    fn tag(&self) -> &str {
        self.doc.element(self.id).map_or("", |e| e.tag.as_str())
    }
    fn id(&self) -> Option<&str> {
        self.attr("id")
    }
    fn has_class(&self, class: &str) -> bool {
        self.attr("class").is_some_and(|c| c.split_ascii_whitespace().any(|x| x == class))
    }
    fn attr(&self, name: &str) -> Option<&str> {
        self.doc.element(self.id).and_then(|e| e.attributes.get(name)).map(String::as_str)
    }
    fn parent(&self) -> Option<Self> {
        let p = self.doc.nodes.get(self.id)?.parent_id()?;
        self.doc.element(p).map(|e| self.at(e.id.as_str()))
    }
    fn prev_sibling(&self) -> Option<Self> {
        let s = self.siblings();
        let i = s.iter().position(|id| *id == self.id)?;
        i.checked_sub(1).map(|j| self.at(s[j]))
    }
    fn next_sibling(&self) -> Option<Self> {
        let s = self.siblings();
        let i = s.iter().position(|id| *id == self.id)?;
        s.get(i + 1).map(|id| self.at(id))
    }
    fn is_scope(&self) -> bool {
        false
    }
    fn has_children(&self) -> bool {
        !self.index.children(self.id).is_empty()
    }
    fn hovered(&self) -> bool {
        let Some(h) = self.hovered else { return false };
        let mut at = Some(h);
        while let Some(id) = at {
            if id == self.id {
                return true;
            }
            at = self.doc.nodes.get(id).and_then(|n| n.parent_id());
        }
        false
    }
}

/// The rules that style `id` in a `viewport`, in cascade order: those that apply now, then
/// those that apply only under the pointer. `@keyframes` blocks style no element and are left
/// out; `@container` rules are listed whatever the container's size.
pub fn rules_for(doc: &Document, viewport: (f32, f32), id: &str) -> Vec<Matched> {
    let index = doc.index();
    let rest = DocEl { doc, index: &index, id, hovered: None };
    let hover = DocEl { hovered: Some(id), ..rest };
    let mut out = Vec::new();
    for sheet in doc.ordered_stylesheets() {
        for rule in sheet.ordered_rules() {
            let applies = rule.conditions.iter().all(|c| match c {
                Condition::Media { query } => media_matches(query, viewport, false),
                Condition::Container { .. } | Condition::Supports { .. } => true,
                Condition::Keyframes { .. } => false,
            });
            if !applies {
                continue;
            }
            let Some(selectors) = parse_list(&rule.selector) else { continue };
            let state = if selectors.iter().any(|s| matches(s, rest)) {
                State::Rest
            } else if selectors.iter().any(|s| matches(s, hover)) {
                State::Hover
            } else {
                continue;
            };
            let conditions = rule.conditions.iter().map(|c| match c {
                Condition::Media { query } => format!("@media {query}"),
                Condition::Container { query } => format!("@container {query}"),
                Condition::Supports { query } => format!("@supports {query}"),
                Condition::Keyframes { name } => format!("@keyframes {name}"),
            }).collect();
            out.push(Matched { sheet: sheet.name.clone(), selector: rule.selector.clone(), conditions, declarations: rule.declarations.clone(), state });
        }
    }
    out.sort_by_key(|m| m.state == State::Hover);
    out
}
