//! Drawing a design: the cascade and layout of a page, its boxes painted as Rune elements, and
//! offscreen captures of those elements as PNG or JPG for screenshots and exports.

#![forbid(unsafe_code)]

pub mod capture;
pub mod paint;
pub mod text_host;

use sheet_css::{Env, StyledTree};
use sheet_layout::Layout;
use sheet_model::{Document, PageId};

pub use capture::{CaptureError, CaptureOptions, Captured, Frames, ImageFormat, capture, shader_stills};
pub use paint::{Media, NoMedia, Paint, content_bounds, icon_el, shape_d};
pub use text_host::{RuneHost, color};

fn no_image_size(_: &str) -> Option<(f32, f32)> {
    None
}

/// The styled tree and layout of everything drawn on `page`.
pub fn lay_out(doc: &Document, page: &PageId) -> (StyledTree, Layout) {
    lay_out_in(doc, page, page_box(doc, page))
}

/// [`lay_out`] in a viewport of `size`, as a capture at a chosen width lays Page 1 out.
pub fn lay_out_in(doc: &Document, page: &PageId, size: (f32, f32)) -> (StyledTree, Layout) {
    let roots = doc.visible_roots(page);
    let styled = StyledTree::build(doc, &roots, Env { viewport: size });
    let mut host = RuneHost { images: &no_image_size };
    let layout = sheet_layout::layout(&styled, size, &mut host);
    (styled, layout)
}

/// The box a page's roots lay out in: a bounded page's own size, else the document's page box.
pub fn page_box(doc: &Document, page: &PageId) -> (f32, f32) {
    let (w, h) = doc.page_box();
    match page {
        Some(id) => {
            let e = doc.element(id);
            let px = |k: &str| e.and_then(|e| e.styles.get(k)).and_then(|v| v.trim_end_matches("px").parse::<f32>().ok());
            (px("width").unwrap_or(w as f32), px("height").unwrap_or(h as f32))
        }
        None => (w as f32, h as f32),
    }
}

/// The page `id` is drawn on: the page node at the top of its ancestors, or Page 1.
pub fn page_of(doc: &Document, id: &str) -> PageId {
    let mut at = id;
    while let Some(parent) = doc.nodes.get(at).and_then(|n| n.parent_id()) {
        at = parent;
    }
    doc.is_page_node(at).then(|| at.to_owned())
}

#[cfg(test)]
mod tests;
