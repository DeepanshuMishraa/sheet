//! Drawing a design: the cascade and layout of a page, its boxes painted as Rune elements, and
//! offscreen captures of those elements as PNG or JPG for screenshots and exports.

#![forbid(unsafe_code)]

pub mod annotations;
pub mod capture;
pub mod fonts;
pub mod images;
pub mod paint;
pub mod text_host;

use sheet_css::{Env, StyledTree};
use sheet_layout::Layout;
use sheet_model::{Document, PageId};

pub use capture::{CaptureError, CaptureOptions, Captured, Frames, ImageFormat, capture, thumbnail};
pub mod glass;
pub mod web_assets;
pub mod vector;
pub use images::{AssetSource, Images, asset_ids_in};
pub use paint::{Media, NoMedia, Paint, SvgPaintKind, content_bounds, icon_el, icon_el_in, shape_d, svg_paints};
pub use text_host::{RuneHost, color};

/// The styled tree and layout of everything drawn on `page`; images size from `images`.
pub fn lay_out(doc: &Document, page: &PageId, images: &Images) -> (StyledTree, Layout) {
    lay_out_in(doc, page, page_box(doc, page), images)
}

/// [`lay_out`] in a viewport of `size`, as a capture at a chosen width lays Page 1 out.
pub fn lay_out_in(doc: &Document, page: &PageId, size: (f32, f32), images: &Images) -> (StyledTree, Layout) {
    fonts::register();
    let roots = doc.visible_roots(page);
    let natural = |src: &str| images.get(src).map(|(_, s)| s);
    let mut host = RuneHost { images: &natural };
    style_and_lay_out(doc, &roots, size, &mut host, Default::default())
}

/// Resolve container queries against the same content boxes that layout produced.
pub fn container_sizes(styled: &StyledTree, layout: &Layout) -> sheet_css::ContainerSizes {
    styled.container_sizes(|id| {
        let b = layout.boxes.get(*layout.by_node.get(id)?)?;
        Some(b.content_size)
    })
}

pub fn lay_out_live_in(doc: &Document, page: &PageId, viewport: (f32, f32), images: &Images, state: sheet_css::cascade::DynamicState<'_>) -> (StyledTree, Layout) {
    let natural = |src: &str| images.get(src).map(|(_, s)| s);
    let mut host = RuneHost { images: &natural };
    style_and_lay_out_in(doc, &doc.visible_roots(page), page_box(doc, page), viewport, &mut host, state)
}

fn style_and_lay_out(doc: &Document, roots: &[String], size: (f32, f32), host: &mut dyn sheet_layout::Host, state: sheet_css::cascade::DynamicState<'_>) -> (StyledTree, Layout) {
    style_and_lay_out_in(doc, roots, size, size, host, state)
}

fn style_and_lay_out_in(doc: &Document, roots: &[String], size: (f32, f32), viewport: (f32, f32), host: &mut dyn sheet_layout::Host, state: sheet_css::cascade::DynamicState<'_>) -> (StyledTree, Layout) {
    let env = Env { viewport };
    let mut styled = StyledTree::build_live(doc, roots, env, &Default::default(), state);
    let mut layout = sheet_layout::layout(&styled, size, host);
    if styled.container_queries {
        let mut sizes = sheet_css::ContainerSizes::new();
        // An ancestor rule can resize a nested query container. Stop once measurements
        // agree, and cap the work for cyclic or unusually deep author styles.
        for _ in 0..32 {
            let next = container_sizes(&styled, &layout);
            if next == sizes {
                break;
            }
            sizes = next;
            styled = StyledTree::build_live(doc, roots, env, &sizes, state);
            layout = sheet_layout::layout(&styled, size, host);
        }
    }
    (styled, layout)
}

/// Lays out again only the top-level box `root` and splices it into `styled`/`layout`, which
/// lay out the same page of an earlier `doc`: a live resize redoes one frame, not the page.
///
/// Only an absolutely placed top-level root is independent of its siblings, so anything else
/// returns `None` and the caller lays the page out in full. Other roots keep their box and
/// styled indices; the replaced root's old entries stay unreferenced until the next full
/// layout. Container queries and selectors that need sibling context use full layout.
pub fn relayout_root(doc: &Document, page: &PageId, images: &Images, styled: &StyledTree, layout: &Layout, root: &str) -> Option<(StyledTree, Layout)> {
    relayout_root_live(doc, page, images, styled, layout, root, page_box(doc, page), Default::default())
}

pub fn relayout_root_live(doc: &Document, page: &PageId, images: &Images, styled: &StyledTree, layout: &Layout, root: &str, viewport: (f32, f32), state: sheet_css::cascade::DynamicState<'_>) -> Option<(StyledTree, Layout)> {
    if styled.container_queries || styled.sibling_selectors {
        return None;
    }
    let old_box = *layout.by_node.get(root)?;
    let page_root = layout.boxes.first()?;
    if !page_root.children.contains(&old_box) {
        return None;
    }
    let old_styled = *styled.by_id.get(root)?;
    use sheet_css::style::Position;
    if !matches!(styled.nodes[old_styled].style.position, Position::Absolute | Position::Fixed) {
        return None;
    }
    let size = page_box(doc, page);
    let natural = |src: &str| images.get(src).map(|(_, s)| s);
    let mut host = RuneHost { images: &natural };
    let (one_styled, one) = style_and_lay_out_in(doc, &[root.to_owned()], size, viewport, &mut host, state);
    let new_box = *one.by_node.get(root)?;

    // Styled nodes 1.. of the new tree go after the old ones; its scope (0) is the old scope.
    let mut st = styled.clone();
    let mut replaced = vec![old_styled];
    while let Some(i) = replaced.pop() {
        let node = &styled.nodes[i];
        if let Some(id) = node.node_id() {
            st.by_id.remove(id);
        }
        replaced.extend(&node.children);
    }
    let off_s = st.nodes.len() - 1;
    let map_s = |i: usize| if i == 0 { 0 } else { i + off_s };
    for n in one_styled.nodes.into_iter().skip(1) {
        let mut n = n;
        n.parent = n.parent.map(map_s);
        n.children = n.children.into_iter().map(map_s).collect();
        st.nodes.push(n);
    }
    for (id, i) in one_styled.by_id {
        if i != 0 {
            st.by_id.insert(id, map_s(i));
        }
    }
    let new_styled = *st.by_id.get(root)?;
    for c in &mut st.nodes[0].children {
        if *c == old_styled {
            *c = new_styled;
        }
    }

    // Boxes 1.. likewise; the page box (0) stays the old one.
    let mut lay = layout.clone();
    let mut replaced = vec![old_box];
    while let Some(i) = replaced.pop() {
        let b = &layout.boxes[i];
        if let Some(id) = styled.nodes[b.styled].node_id()
            && lay.by_node.get(id) == Some(&i)
        {
            lay.by_node.remove(id);
        }
        replaced.extend(&b.children);
    }
    let off_b = lay.boxes.len() - 1;
    let map_b = |j: usize| if j == 0 { 0 } else { j + off_b };
    for b in one.boxes.into_iter().skip(1) {
        let mut b = b;
        b.styled = map_s(b.styled);
        b.children = b.children.into_iter().map(map_b).collect();
        lay.boxes.push(b);
    }
    for (id, j) in one.by_node {
        if j != 0 {
            lay.by_node.insert(id, map_b(j));
        }
    }
    for c in &mut lay.boxes[0].children {
        if *c == old_box {
            *c = map_b(new_box);
        }
    }
    Some((st, lay))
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
