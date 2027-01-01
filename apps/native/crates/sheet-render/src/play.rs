//! Position floating Play controls using the trigger's layout before opening.
use sheet_model::{Document, Node};
use sheet_layout::Layout;

fn parents<'a>(doc: &'a Document, target: &str, frame: &'a str) -> impl Iterator<Item = &'a str> {
    std::iter::successors(doc.nodes.get(target).and_then(Node::parent_id), move |&id| {
        if id == frame { None } else { doc.nodes.get(id).and_then(Node::parent_id) }
    })
}

/// The styles that put `target`, which was hidden until now, beside `trigger`, or in the
/// middle of the screen when it is a dialog. One laid out in the design's flow stays there.
pub fn beside(doc: &Document, layout: &Layout, frame_id: &str, trigger: &str, target: &str) -> Option<Vec<(&'static str, String)>> {
    let e = doc.element(target).filter(|e| e.styles.get("position").is_some_and(|p| p.starts_with("absolute")))?;
    let rect = |id: &str| Some(layout.boxes[*layout.by_node.get(id)?].rect);
    let frame = rect(frame_id)?;
    // Layout measures an absolute box from its parent, positioned or not.
    let [bx, by, bw, bh] = parents(doc, target, frame_id).find_map(rect).unwrap_or(frame);
    let attr = |name: &str| e.attributes.get(name).map_or("", String::as_str);
    let modal = attr("aria-modal") == "true";
    let [x, y, w, h] = if modal { frame } else { rect(trigger)? };
    let px = |v: f32| format!("{v}px");
    let list = matches!(attr("role"), "listbox" | "menu");
    let align = if list { "start" } else { attr("data-align") };
    let (mut left, mut right, mut top, mut bottom) = ("auto".to_owned(), "auto".to_owned(), "auto".to_owned(), "auto".to_owned());
    let (mut dx, mut dy) = ("0px", "0px");
    let side = if modal { "" } else { attr("data-side") };
    if matches!(side, "left" | "right") {
        if side == "right" { left = px(x + w - bx) } else { right = px(bx + bw - x) }
        match align {
            "center" => { top = px(y + h / 2.0 - by); dy = "-50%"; }
            "end" => bottom = px(by + bh - y - h),
            _ => top = px(y - by),
        }
    } else {
        match side {
            "" => { top = px(y + h / 2.0 - by); dy = "-50%"; }
            "top" => bottom = px(by + bh - y + 4.0),
            _ => top = px(y + h - by + 4.0),
        }
        match align {
            "center" => { left = px(x + w / 2.0 - bx); dx = "-50%"; }
            "end" if !modal => right = px(bx + bw - x - w),
            _ if modal => { left = px(x + w / 2.0 - bx); dx = "-50%"; }
            _ => left = px(x - bx),
        }
    }
    let mut styles = vec![("left", left), ("right", right), ("top", top), ("bottom", bottom), ("translate", format!("{dx} {dy}"))];
    if attr("role") == "listbox" { styles.push(("min-width", px(w))); }
    Some(styles)
}


/// Raise the ancestor chain as well, since z-index only orders siblings.
pub fn place(live: &mut Document, frame: &str, id: &str, styles: &[(&'static str, String)]) {
    // Whole-page Play can retain popup styles from a previous frame.
    let chain = sheet_model::play::parent_chain(live, Some(id), frame);
    let Some(Node::Element(node)) = live.nodes.get_mut(id) else { return };
    node.styles.extend(styles.iter().map(|(key, value)| ((*key).into(), value.clone())));
    if node.attributes.contains_key("hidden") { return; }
    for ancestor in chain.iter().skip(1).take_while(|id| id.as_str() != frame) {
        if let Some(Node::Element(node)) = live.nodes.get_mut(ancestor) {
            node.styles.insert("z-index".into(), "50".into());
            if node.styles.get("position").is_none_or(|p| p == "static") {
                node.styles.insert("position".into(), "relative".into());
            }
        }
    }
}
