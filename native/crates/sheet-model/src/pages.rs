//! Pages: Page 1 is every root that is not a page node; each `data-sheet-page` root is its own.

use crate::{Document, Node, NodeId, PAGE_ATTRIBUTE, STAGE_MAIN_KEY};

pub const IMPLICIT_PAGE_NAME: &str = "Page 1";
pub const DEFAULT_PAGE_WIDTH: f64 = 1_440.0;
pub const DEFAULT_PAGE_HEIGHT: f64 = 900.0;

/// `None` is Page 1, which has no node of its own.
pub type PageId = Option<NodeId>;

#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    pub id: PageId,
    pub name: String,
}

impl Document {
    pub fn is_page_node(&self, id: &str) -> bool {
        matches!(self.nodes.get(id), Some(Node::Element(e)) if e.parent_id.is_none() && e.attributes.contains_key(PAGE_ATTRIBUTE))
    }

    pub fn pages(&self) -> Vec<Page> {
        let mut out = vec![Page {
            id: None,
            name: self.metadata.page_one_name.clone().unwrap_or_else(|| IMPLICIT_PAGE_NAME.into()),
        }];
        for id in self.ordered_roots() {
            if let Some(Node::Element(e)) = self.nodes.get(&id)
                && let Some(name) = e.attributes.get(PAGE_ATTRIBUTE)
                && e.parent_id.is_none()
            {
                out.push(Page { id: Some(id.clone()), name: if name.is_empty() { "Untitled page".into() } else { name.clone() } });
            }
        }
        out
    }

    /// Top-level nodes drawn on `page`.
    pub fn visible_roots(&self, page: &PageId) -> Vec<NodeId> {
        match page {
            None => self.ordered_roots().into_iter().filter(|id| !self.is_page_node(id)).collect(),
            Some(id) if self.nodes.contains_key(id) => vec![id.clone()],
            Some(_) => Vec::new(),
        }
    }

    pub fn is_bounded_page(&self, page: &PageId) -> bool {
        match page {
            None => false,
            Some(id) => self.element(id).is_some_and(|e| e.styles.get("overflow").map(String::as_str) == Some("hidden")),
        }
    }

    pub fn stage_color(&self, page: &PageId) -> Option<&str> {
        let key = page.as_deref().unwrap_or(STAGE_MAIN_KEY);
        self.metadata.stage_colors.as_ref()?.get(key).map(String::as_str)
    }

    /// The box Page 1's roots lay out in, as the editor sizes it.
    pub fn page_box(&self) -> (f64, f64) {
        match self.metadata.page {
            Some(p) => (p.width, p.height),
            None => (DEFAULT_PAGE_WIDTH, DEFAULT_PAGE_HEIGHT),
        }
    }
}
