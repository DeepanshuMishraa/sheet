//! Geometry for read-only MCP tools. Keep only sendable data, outside the
//! request workers. A styled tree, decoded images and a full layout are needed
//! only for the duration of a miss.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, Weak};

use sheet_db::Db;
use sheet_model::{Document, NodeId, PageId};
use sheet_render::Images;

use crate::tools::design_images;

pub(super) struct Geometry {
    rects: HashMap<NodeId, [f32; 4]>,
    pub sizes: sheet_css::ContainerSizes,
}

impl Geometry {
    pub fn rect(&self, id: &str) -> Option<[f32; 4]> {
        self.rects.get(id).copied()
    }
}

type Slot = Arc<OnceLock<(Arc<Geometry>, bool)>>;

struct Entry {
    doc: Weak<Document>,
    page: PageId,
    stamp: i64,
    slot: Slot,
}

static RECENT: Mutex<Vec<Entry>> = Mutex::new(Vec::new());

/// Give concurrent reads of the same revision a common initializer. Different
/// pages never hold the directory lock while loading assets or running layout.
fn slot(doc: &Arc<Document>, page: &PageId, stamp: i64) -> Slot {
    const MAX_PAGES: usize = 4;
    let mut recent = RECENT.lock().unwrap_or_else(|e| e.into_inner());
    let key = Arc::downgrade(doc);
    recent.retain(|e| e.doc.strong_count() > 0 && (!e.doc.ptr_eq(&key) || e.stamp == stamp));
    if let Some(hit) = recent.iter().find(|e| e.doc.ptr_eq(&key) && &e.page == page) {
        return hit.slot.clone();
    }
    if recent.len() == MAX_PAGES {
        recent.remove(0);
    }
    let slot = Slot::default();
    recent.push(Entry { doc: key, page: page.clone(), stamp, slot: slot.clone() });
    slot
}

/// A single request can span multiple pages. Its images and geometry stay
/// consistent for that request, even when they cannot be reused by another.
pub(super) struct Boxes<'d> {
    doc: &'d Arc<Document>,
    db: &'d Db,
    images: Option<(Option<i64>, Images)>,
    pages: HashMap<PageId, Arc<Geometry>>,
}

impl<'d> Boxes<'d> {
    pub fn new(doc: &'d Arc<Document>, db: &'d Db) -> Self {
        Self { doc, db, images: None, pages: HashMap::new() }
    }

    pub fn rect(&mut self, id: &str) -> Option<[f32; 4]> {
        self.page(&sheet_render::page_of(self.doc, id)).rect(id)
    }

    pub fn page(&mut self, page: &PageId) -> &Arc<Geometry> {
        let Self { doc, db, images, pages } = self;
        pages.entry(page.clone()).or_insert_with(|| {
            let stamp = db.asset_stamp().ok();
            let cell = stamp.map_or_else(Slot::default, |s| slot(doc, page, s));
            let (geometry, reusable) = cell.get_or_init(|| {
                if images.as_ref().is_some_and(|(s, _)| *s != stamp) {
                    *images = None;
                }
                let (_, images) = images.get_or_insert_with(|| (stamp, design_images(db, doc)));
                let index = db.document_index(doc);
                let size = sheet_render::page_box(doc, page);
                let (((styled, layout), external), failed) = Images::failing(|| Images::external(|| {
                    sheet_render::lay_out_indexed(doc, &index, page, size, images)
                }));
                let sizes = sheet_render::container_sizes(&styled, &layout);
                let rects = std::rc::Rc::unwrap_or_clone(layout.by_node).into_iter().map(|(id, i)| (id, layout.boxes[i].rect.map(f32::round))).collect();
                let reusable = !external && !failed && stamp.is_some() && stamp == db.asset_stamp().ok();
                (Arc::new(Geometry { rects, sizes }), reusable)
            });
            // File/URL contents can change without a database write. A failure
            // must also be retryable on the next request.
            if !reusable && stamp.is_some() {
                RECENT.lock().unwrap_or_else(|e| e.into_inner()).retain(|e| !Arc::ptr_eq(&e.slot, &cell));
            }
            geometry.clone()
        })
    }
}
