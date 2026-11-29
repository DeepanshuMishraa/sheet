//! The Design tab of the right panel: what the selected layer is and how it looks, in
//! sections (Layout, Auto layout, Radius, Blending, Fill, Border, Shadow, Text), each a title
//! with its control at the right and its fields under it. Everything here writes styles
//! through the editor as one undo step per change; sliders preview live and save on release.

use std::collections::BTreeMap;

use rune::{Color, Cursor, El, TextStyle, Tx, col, el, row, text_input};
use sheet_model::Node;

use crate::App;
use crate::editor::{Editor, covered};
use crate::icons::icon;
use crate::menu::{Item, Menu};
use crate::theme::{Theme, mo, ty};
use crate::widgets::{Seg, Slide, empty, field, field_input, ghost, label, segmented, slider};

/// What sits before a field's value: a letter (X, W), an icon, or nothing.
#[derive(Clone, Copy)]
enum Prefix {
    Letter(&'static str),
    Icon(&'static str),
    None,
}

/// A structured field bound to the editor's `quick` row `name`: commits on Return and when it
/// loses focus. `hint` shows when it is empty (the computed value, Fit, Auto, …).
fn quick(t: &Theme, ed: &Editor, name: &'static str, prefix: Prefix, hint: &str) -> El {
    let Some(k) = ed.quick.iter().position(|f| f.name == name) else { return el() };
    let hint = ed.computed(name).unwrap_or_else(|| hint.to_owned());
    let input = text_input(&ed.quick[k].edit, ty::MONO_SM)
        .key(format!("prop/q/{name}"))
        .w_full()
        .color(t.ink)
        .placeholder(hint, t.muted_fg.alpha(0.7))
        .on_edit(move |s: &mut App| s.editor_edit(|e| e.quick.get_mut(k).map(|f| &mut f.edit)))
        .on_submit(move |s: &mut App, _| s.with_editor(|e, db| e.commit_quick(db, name)))
        .on_focus_change(move |s: &mut App, focused, _| {
            if !focused {
                s.with_editor(|e, db| e.commit_quick(db, name));
            }
        });
    let mut well = row().key(format!("prop/q/{name}/well")).grow(1.0).min_w(0.0).h(28.0).pr(6.0).gap(6.0).radius(7.0).items_center().fill(t.well).border(1.0, t.line);
    let mark = match prefix {
        Prefix::Letter(l) => Some(label(l, ty::XS, t.muted_fg)),
        Prefix::Icon(i) => Some(icon(i, 13.0, t.muted_fg)),
        Prefix::None => None,
    };
    well = match mark {
        // The prefix is the scrub handle, as in Figma: drag it left or right to change the
        // number, 1 per point, 10 with Shift. It previews live and saves once on release.
        Some(m) if Editor::scrubs(name) => well.child(
            row().key(format!("prop/q/{name}/scrub")).h_full().pl(8.0).pr(2.0).items_center().cursor(Cursor::ResizeEw).label("Drag to change")
                .child(m)
                .on_drag(move |s: &mut App, d: &mut rune::Drag, tx: &mut Tx| {
                    let step = if tx.mods().shift { 10.0 } else { 1.0 };
                    s.with_editor(|e, db| match d.phase {
                        rune::Phase::Down => e.begin_scrub(name),
                        rune::Phase::Move => e.scrub_to(d.dx.round() * step),
                        rune::Phase::Up => e.end_scrub(db, d.cancelled()),
                    });
                }),
        ),
        Some(m) => well.pl(8.0).child(m),
        None => well.pl(8.0),
    };
    well.child(el().grow(1.0).min_w(0.0).child(input))
}

/// A section: a title (muted when the section is empty, as an add-row), a control at the
/// right, and its body.
fn section(t: &Theme, title: &str, active: bool, trailing: Option<El>, body: Option<El>) -> El {
    let mut head = row().w_full().h(30.0).items_center().child(label(title, ty::MEDIUM, if active { t.ink } else { t.muted_fg }).grow(1.0));
    if let Some(tr) = trailing {
        head = head.child(tr);
    }
    let mut c = col().w_full().px(12.0).pt(6.0).pb(if body.is_some() { 12.0 } else { 6.0 }).gap(8.0).border_sides([0.0, 0.0, 1.0, 0.0], t.line).child(head);
    if let Some(b) = body {
        c = c.child(b);
    }
    c
}

/// A small square icon button, lit when `on`.
fn glyph(t: &Theme, key: String, name: &'static str, on: bool, help: &str) -> El {
    el().key(key).size(26.0, 26.0).radius(6.0).center()
        .fill(if on { t.hover } else { Color::TRANSPARENT })
        .hover(t.hover).press(t.hover).focusable(true).press_scale(mo::PRESS).motion(mo::HOVER)
        .label(help.to_owned())
        .child(icon(name, 14.0, if on { t.ink } else { t.muted_fg }))
}

/// The `+` that adds a section's style, or the `−` that removes it.
fn add_remove(t: &Theme, key: &str, present: bool, add: BTreeMap<String, Option<String>>, remove: &'static [&'static str], label_: &'static str) -> El {
    let (name, help) = if present { ("minus", "Remove") } else { ("plus", "Add") };
    // Ink, not muted: the add-row's title is muted already, and its `+` is the action.
    let button = el().key(format!("{key}/toggle")).size(26.0, 26.0).radius(6.0).center()
        .hover(t.hover).press(t.hover).focusable(true).press_scale(mo::PRESS).motion(mo::HOVER)
        .label(help.to_owned())
        .child(icon(name, 14.0, t.ink.alpha(0.8)));
    button.on_press(move |s: &mut App| {
        let styles = if present { remove.iter().map(|k| ((*k).to_owned(), None)).collect() } else { add.clone() };
        s.with_editor(|e, db| e.set_styles(db, styles, label_));
    })
}

fn styles(pairs: &[(&str, &str)]) -> BTreeMap<String, Option<String>> {
    pairs.iter().map(|(k, v)| ((*k).to_owned(), Some((*v).to_owned()))).collect()
}

fn px_of(v: Option<&str>) -> Option<f32> {
    v.and_then(|v| v.trim().strip_suffix("px").unwrap_or(v.trim()).parse().ok())
}

pub fn view(t: &Theme, ed: &Editor) -> El {
    let Some(id) = ed.selected.clone() else {
        return page(t, ed);
    };
    let Some(target) = ed.style_target() else { return col().w_full() };
    let text = ed.is_text();
    let svg = ed.doc.element(&target).is_some_and(|e| e.namespace == sheet_model::Namespace::Svg);
    let tag = match ed.doc.nodes.get(&id) {
        Some(Node::Element(e)) => e.tag.clone(),
        Some(Node::Text(_)) => "text".into(),
        None => String::new(),
    };
    let glyph_name = ed.doc.nodes.get(&id).map(|n| crate::editor_view::layer_glyph(n, 1)).unwrap_or("app-window");
    let mut body = col().w_full().child(
        row().w_full().px(12.0).py(10.0).gap(8.0).items_center().border_sides([0.0, 0.0, 1.0, 0.0], t.line)
            .child(icon(glyph_name, 16.0, t.ink))
            .child(label(ed.doc.layer_name(&id), ty::MEDIUM, t.ink).truncate().grow(1.0).min_w(0.0))
            .child(row().h(20.0).px(6.0).radius(6.0).items_center().fill(t.well).child(label(tag, ty::MONO_XS, t.muted_fg))),
    );
    if let Some(c) = component(t, ed, &id) {
        body = body.child(c);
    }
    body = body.child(layout(t, ed, &target, text, svg));
    if !text && !svg {
        body = body.child(auto_layout(t, ed)).child(radius(t, ed));
    }
    body = body.child(blending(t, ed)).child(fill(t, ed, text));
    if text {
        body = body.child(type_section(t, ed));
    }
    if !text && !svg {
        body = body.child(border(t, ed));
    }
    body = body.child(shadow(t, ed, text)).child(css(t, ed));
    body
}

/// With nothing selected: the page and its stage colour.
fn page(t: &Theme, ed: &Editor) -> El {
    let page_name = ed.doc.pages().into_iter().find(|p| p.id == ed.page).map(|p| p.name).unwrap_or_default();
    let swatch = ed.doc.stage_color(&ed.page).and_then(sheet_css::color::parse_color).map(|c| sheet_render::color(c.resolve(sheet_css::Rgba::BLACK))).unwrap_or(t.canvas);
    let stage = field_input(
        t,
        text_input(&ed.stage_edit, ty::MONO_SM)
            .key("page/stage")
            .w_full()
            .color(t.ink)
            .placeholder("Stage colour", t.muted_fg)
            .on_edit(|s: &mut App| s.editor_edit(|e| Some(&mut e.stage_edit)))
            .on_submit(|s: &mut App, _| s.with_editor(|e, db| e.commit_stage(db))),
        "page/stage",
    );
    col().w_full()
        .child(section(t, "Page", true, None, Some(col().w_full().gap(8.0)
            .child(row().w_full().items_center().gap(8.0).child(icon("file", 14.0, t.muted_fg)).child(label(page_name, ty::SM, t.ink).truncate()))
            .child(row().w_full().gap(6.0).items_center()
                .child(el().size(28.0, 28.0).radius(7.0).fill(swatch).border(1.0, t.line))
                .child(el().grow(1.0).min_w(0.0).child(stage))))))
        .child(empty(t, "Nothing selected", &format!("Click a layer on the canvas or in the list. {} layers in this design.", ed.doc.node_count()), None))
}

fn component(t: &Theme, ed: &Editor, id: &str) -> Option<El> {
    let (inst, name, overridden) = ed.selected_instance()?;
    let is_root = inst.root_id == id;
    let mut actions = row().gap(4.0);
    if overridden {
        actions = actions.child(ghost(t, "instance/clear", "Clear override").on_press(|s: &mut App| s.with_editor(|e, db| e.clear_override(db))));
    }
    if is_root {
        actions = actions.child(ghost(t, "instance/delete", "Delete instance").on_press(|s: &mut App| s.with_editor(|e, db| e.delete_selected(db))));
    }
    let note = if overridden { "This layer overrides the component." } else if is_root { "Edits here override this instance only." } else { "Follows the component. Edits override it here." };
    Some(section(t, "Component", true, None, Some(col().w_full().gap(6.0)
        .child(row().gap(6.0).items_center().child(icon("component", 14.0, t.ink)).child(label(format!("Instance of {name}"), ty::SM, t.ink)))
        .child(label(note, ty::XS, t.muted_fg).wrap().w_full())
        .child(actions))))
}

fn layout(t: &Theme, ed: &Editor, target: &str, text: bool, svg: bool) -> El {
    let free = ed.movable(target).is_some();
    // Align inside the parent: left, centre, right, then top, middle, bottom.
    let trailing = ed.align_boxes().map(|_| {
        let mut r = row().gap(0.0);
        for (k, (name, horizontal, at, help)) in [
            ("align-l", true, 0.0, "Align left"),
            ("align-ch", true, 0.5, "Align horizontal centres"),
            ("align-r", true, 1.0, "Align right"),
            ("align-t", false, 0.0, "Align top"),
            ("align-cv", false, 0.5, "Align vertical centres"),
            ("align-b", false, 1.0, "Align bottom"),
        ]
        .into_iter()
        .enumerate()
        {
            r = r.child(glyph(t, format!("align/{k}"), name, false, help).on_press(move |s: &mut App| s.with_editor(|e, db| e.align_in_parent(db, horizontal, at))));
        }
        r
    });
    let fit = if text { "Fit" } else { "Auto" };
    let mut fields = col().w_full().gap(6.0);
    if free {
        fields = fields.child(row().w_full().gap(6.0)
            .child(quick(t, ed, "left", Prefix::Letter("X"), "0"))
            .child(quick(t, ed, "top", Prefix::Letter("Y"), "0"))
            .child(quick(t, ed, "rotation", Prefix::Icon("rotate"), "0°")));
    }
    fields = fields.child(row().w_full().gap(6.0)
        .child(quick(t, ed, "width", Prefix::Letter("W"), fit))
        .child(quick(t, ed, "height", Prefix::Letter("H"), fit)));
    if !text && !svg {
        let clipped = ed.style("overflow") == Some("hidden");
        fields = fields.child(checkbox(t, "layout/clip", "Clip content", clipped, move |s: &mut App| {
            s.with_editor(|e, db| e.set_style(db, "overflow", if clipped { None } else { Some("hidden".into()) }));
        }));
    }
    section(t, "Layout", true, trailing, Some(fields))
}

fn checkbox(t: &Theme, key: &str, text: &str, on: bool, toggle: impl Fn(&mut App) + 'static) -> El {
    let mark = el().size(16.0, 16.0).radius(5.0).center()
        .fill(if on { t.accent } else { t.well })
        .border(1.0, if on { t.accent } else { t.input })
        .child(if on { icon("check", 11.0, t.accent_fg) } else { el() });
    row().key(key.to_owned()).h(24.0).gap(8.0).items_center().focusable(true).label(text.to_owned())
        .child(mark)
        .child(label(text.to_owned(), ty::SM, t.ink))
        .on_press(toggle)
}

/// Flexbox as auto layout: direction, wrapping, the nine alignment spots, gap and padding.
fn auto_layout(t: &Theme, ed: &Editor) -> El {
    let flex = matches!(ed.style("display"), Some("flex") | Some("inline-flex"));
    let add = styles(&[("display", "flex"), ("flex-direction", "column"), ("gap", "8px")]);
    const REMOVE: &[&str] = &["display", "flex-direction", "flex-wrap", "gap", "justify-content", "align-items"];
    let toggle = add_remove(t, "flex", flex, add, REMOVE, "Auto layout");
    if !flex {
        return section(t, "Auto layout", false, Some(toggle), None);
    }
    let column = ed.style("flex-direction").is_some_and(|d| d.starts_with("column"));
    let wrap = ed.style("flex-wrap").is_some_and(|w| w.starts_with("wrap"));
    let dir = |d: &'static str| move |s: &mut App| s.with_editor(|e, db| e.set_style(db, "flex-direction", Some(d.to_owned())));
    let direction = row().gap(2.0).padding(2.0).radius(8.0).fill(t.well)
        .child(glyph(t, "flex/col".into(), "arrow-down", column, "Vertical").on_press(dir("column")))
        .child(glyph(t, "flex/row".into(), "arrow-right", !column, "Horizontal").on_press(dir("row")))
        .child(glyph(t, "flex/wrap".into(), "redo", wrap, "Wrap").on_press(move |s: &mut App| {
            s.with_editor(|e, db| e.set_style(db, "flex-wrap", if wrap { None } else { Some("wrap".into()) }));
        }));
    // Main axis is `justify-content`, cross axis `align-items`; the grid is drawn x by y.
    let spot = |v: Option<&str>| match v.unwrap_or("flex-start") {
        "center" => 1,
        "flex-end" | "end" => 2,
        _ => 0,
    };
    let (jx, ay) = (spot(ed.style("justify-content")), spot(ed.style("align-items")));
    let (cur_x, cur_y) = if column { (ay, jx) } else { (jx, ay) };
    let mut grid = col().size(78.0, 78.0).padding(4.0).radius(8.0).fill(t.well).border(1.0, t.line);
    const VALUES: [&str; 3] = ["flex-start", "center", "flex-end"];
    for (y, vy) in VALUES.into_iter().enumerate() {
        let mut r = row().w_full().grow(1.0);
        for (x, vx) in VALUES.into_iter().enumerate() {
            let on = x == cur_x && y == cur_y;
            let (main, cross) = if column { (vy, vx) } else { (vx, vy) };
            r = r.child(
                el().key(format!("flex/spot/{x}{y}")).grow(1.0).h_full().radius(5.0).center().hover(t.hover).focusable(true)
                    .child(if on { el().size(12.0, 3.0).radius(2.0).fill(t.selection) } else { el().size(3.0, 3.0).radius(2.0).fill(t.muted_fg.alpha(0.6)) })
                    .on_press(move |s: &mut App| s.with_editor(|e, db| e.set_styles(db, styles(&[("justify-content", main), ("align-items", cross)]), "Align"))),
            );
        }
        grid = grid.child(r);
    }
    let right = col().grow(1.0).min_w(0.0).gap(6.0)
        .child(direction)
        .child(quick(t, ed, "gap", Prefix::Letter("Gap"), "0"))
        .child(quick(t, ed, "padding", Prefix::Letter("Pad"), "0"));
    section(t, "Auto layout", true, Some(toggle), Some(row().w_full().gap(8.0).child(grid).child(right)))
}

fn radius(t: &Theme, ed: &Editor) -> El {
    let current = px_of(ed.style("border-radius")).unwrap_or(0.0);
    let max = ed.style_target().and_then(|id| ed.layout.by_node.get(&id).map(|&i| ed.layout.boxes[i].rect)).map(|r| (r[2].min(r[3]) / 2.0).round()).unwrap_or(100.0).max(1.0);
    let s = slider(t, "radius/slider", current / max, move |s: &mut App, v, phase, _| {
        let r = (v * max).round();
        s.with_editor(|e, db| match phase {
            Slide::Moving => e.preview_styles(BTreeMap::from([("border-radius".to_owned(), Some(format!("{r}px")))])),
            Slide::Done { cancelled } => e.end_style_preview(db, cancelled, "Radius"),
        });
    });
    section(t, "Radius", true, None, Some(row().w_full().gap(8.0).items_center()
        .child(el().grow(1.0).min_w(0.0).child(s))
        .child(el().w(72.0).child(quick(t, ed, "border-radius", Prefix::Icon("corners"), "0")))))
}

fn blending(t: &Theme, ed: &Editor) -> El {
    let opacity = ed.style("opacity").and_then(|o| o.trim().parse::<f32>().ok()).unwrap_or(1.0).clamp(0.0, 1.0);
    let s = slider(t, "opacity/slider", opacity, |s: &mut App, v, phase, _| {
        let pct = (v * 100.0).round();
        s.with_editor(|e, db| match phase {
            Slide::Moving => e.preview_styles(BTreeMap::from([("opacity".to_owned(), (pct < 100.0).then(|| format!("{}", pct / 100.0)))])),
            Slide::Done { cancelled } => e.end_style_preview(db, cancelled, "Opacity"),
        });
    });
    section(t, "Blending", true, None, Some(row().w_full().gap(8.0).items_center()
        .child(el().grow(1.0).min_w(0.0).child(s))
        .child(el().w(72.0).child(quick(t, ed, "opacity", Prefix::Icon("droplet"), "100")))))
}

fn fill(t: &Theme, ed: &Editor, text: bool) -> El {
    let prop = ed.fill_property();
    let value = ed.style(prop);
    let present = value.is_some();
    let add = BTreeMap::from([(prop.to_owned(), Some(if text { "#1c1c1c" } else { "#d9d9d9" }.to_owned()))]);
    let remove: &'static [&'static str] = if text { &["color"] } else { &["background"] };
    let toggle = add_remove(t, "fill", present, add, remove, "Fill");
    let Some(value) = value else {
        return section(t, "Fill", false, Some(toggle), None);
    };
    let body = match crate::props::Paint::parse(value) {
        Some(p) => {
            let swatch = p.rgba().map(sheet_render::color).unwrap_or(Color::TRANSPARENT);
            row().w_full().gap(6.0).items_center()
                .child(el().size(28.0, 28.0).radius(7.0).fill(swatch).border(1.0, t.line))
                .child(quick(t, ed, "fill", Prefix::Letter("#"), "FFFFFF"))
                .child(el().w(64.0).child(quick(t, ed, "fill-alpha", Prefix::None, "100")))
        }
        // A gradient or an image: shown as written; the CSS list below edits it.
        None => row().w_full().h(28.0).px(8.0).radius(7.0).items_center().fill(t.well).border(1.0, t.line).child(label(value.to_owned(), ty::MONO_XS, t.muted_fg).truncate()),
    };
    section(t, "Fill", true, Some(toggle), Some(body))
}

fn border(t: &Theme, ed: &Editor) -> El {
    let present = ed.style("border-width").is_some() || ed.style("border").is_some();
    let add = styles(&[("border-width", "1px"), ("border-style", "solid"), ("border-color", "#1c1c1c")]);
    let toggle = add_remove(t, "border", present, add, &["border", "border-width", "border-style", "border-color"], "Border");
    if !present {
        return section(t, "Border", false, Some(toggle), None);
    }
    section(t, "Border", true, Some(toggle), Some(row().w_full().gap(6.0)
        .child(el().w(80.0).child(quick(t, ed, "border-width", Prefix::Letter("W"), "1")))
        .child(quick(t, ed, "border-color", Prefix::None, "#1c1c1c"))))
}

fn shadow(t: &Theme, ed: &Editor, text: bool) -> El {
    let (prop, default): (&'static str, &str) = if text { ("text-shadow", "0 1px 2px rgba(0, 0, 0, 0.25)") } else { ("box-shadow", "0 4px 12px rgba(0, 0, 0, 0.15)") };
    let present = ed.style(prop).is_some();
    let remove: &'static [&'static str] = if text { &["text-shadow"] } else { &["box-shadow"] };
    let toggle = add_remove(t, "shadow", present, styles(&[(prop, default)]), remove, "Shadow");
    if !present {
        return section(t, "Shadow", false, Some(toggle), None);
    }
    section(t, "Shadow", true, Some(toggle), Some(quick(t, ed, prop, Prefix::None, default)))
}

const WEIGHTS: [(&str, &str); 9] = [
    ("100", "Thin"),
    ("200", "Extra light"),
    ("300", "Light"),
    ("400", "Regular"),
    ("500", "Medium"),
    ("600", "Semibold"),
    ("700", "Bold"),
    ("800", "Extra bold"),
    ("900", "Black"),
];

fn weight_name(w: Option<&str>) -> &'static str {
    let w = match w.map(str::trim) {
        Some("bold") => "700",
        Some("normal") | None => "400",
        Some(other) => other,
    };
    WEIGHTS.iter().find(|(k, _)| *k == w).map(|(_, n)| *n).unwrap_or("Regular")
}

/// The first family a CSS `font-family` list names, without quotes.
fn first_family(css: &str) -> &str {
    css.split(',').next().unwrap_or("").trim().trim_matches(['"', '\'']).trim()
}

/// The font: a menu of the fonts installed on this machine. The list is read once per process,
/// on a worker thread the first time a text layer is shown, so the menu opens without a wait.
fn font_picker(t: &Theme, ed: &Editor) -> El {
    static WARM: std::sync::Once = std::sync::Once::new();
    WARM.call_once(|| {
        let _ = std::thread::Builder::new().name("sheet-fonts".into()).spawn(|| rune::text::installed_families().len());
    });
    let name = ed.style("font-family").map(first_family).filter(|n| !n.is_empty()).unwrap_or("Inter").to_owned();
    row().key("type/font").w_full().h(28.0).pl(8.0).pr(6.0).gap(6.0).radius(7.0).items_center().fill(t.well).border(1.0, t.line)
        .hover(t.hover).focusable(true).motion(mo::HOVER).label("Font")
        .child(label(name.clone(), ty::SM, t.ink).grow(1.0).min_w(0.0).truncate())
        .child(icon("chevron-down", 12.0, t.muted_fg))
        .on_press(move |s: &mut App| {
            let families = rune::text::installed_families();
            let mut m = Menu::new("type/font", |s: &mut App, family, _: &mut Tx| {
                let generic = if rune::text::installed_families().iter().any(|f| f.name() == family && f.monospace()) { "monospace" } else { "sans-serif" };
                let css = format!("\"{family}\", {generic}");
                s.with_editor(|e, db| e.set_style(db, "font-family", Some(css)));
            });
            if families.is_empty() {
                m = m.item(Item::new("none", "No installed fonts were found").enabled(false));
            }
            for f in families {
                m = m.item(Item::new(f.name(), f.name()).checked(f.name().eq_ignore_ascii_case(&name)));
            }
            s.open_menu(m);
        })
}

/// Type: the words, font, weight, size, line height, tracking, alignment and underline.
fn type_section(t: &Theme, ed: &Editor) -> El {
    let mut c = col().w_full().gap(6.0);
    if let Some(edit) = &ed.text_edit {
        c = c.child(field_input(
            t,
            text_input(edit, ty::SM)
                .key("prop/text")
                .w_full()
                .color(t.ink)
                .on_edit(|s: &mut App| s.editor_edit(|e| e.text_edit.as_mut()))
                .on_submit(|s: &mut App, _| s.with_editor(|e, db| e.commit_text(db))),
            "prop/text",
        ));
    }
    let current = ed.style("font-weight").map(str::to_owned);
    let weight = row().key("type/weight").grow(1.0).min_w(0.0).h(28.0).pl(8.0).pr(6.0).gap(6.0).radius(7.0).items_center().fill(t.well).border(1.0, t.line)
        .hover(t.hover).focusable(true).motion(mo::HOVER).label("Weight")
        .child(label(weight_name(current.as_deref()), ty::SM, t.ink).grow(1.0).truncate())
        .child(icon("chevron-down", 12.0, t.muted_fg))
        .on_press(move |s: &mut App| {
            let mut m = Menu::new("type/weight", |s: &mut App, w, _: &mut Tx| {
                s.with_editor(|e, db| e.set_style(db, "font-weight", (w != "400").then(|| w.to_owned())));
            });
            let now = current.as_deref().map(|w| if w == "bold" { "700" } else { w }).unwrap_or("400");
            for (k, n) in WEIGHTS {
                m = m.item(Item::new(k, n).checked(now == k));
            }
            s.open_menu(m);
        });
    let align = ed.style("text-align").unwrap_or("left");
    let aligns = segmented(
        t,
        "type/align",
        vec![
            Seg { id: "left", icon: Some("text-left"), label: String::new(), help: None },
            Seg { id: "center", icon: Some("text-center"), label: String::new(), help: None },
            Seg { id: "right", icon: Some("text-right"), label: String::new(), help: None },
        ],
        match align {
            "center" => "center",
            "right" | "end" => "right",
            _ => "left",
        },
        |s: &mut App, id, _| s.with_editor(|e, db| e.set_style(db, "text-align", (id != "left").then(|| id.to_owned()))),
    );
    let underlined = ed.style("text-decoration").or_else(|| ed.style("text-decoration-line")).is_some_and(|d| d.contains("underline"));
    c = c
        .child(font_picker(t, ed))
        .child(row().w_full().gap(6.0).child(weight).child(el().w(84.0).child(quick(t, ed, "font-size", Prefix::Letter("Sz"), "16"))))
        .child(row().w_full().gap(6.0)
            .child(quick(t, ed, "line-height", Prefix::Letter("Lh"), "Auto"))
            .child(quick(t, ed, "letter-spacing", Prefix::Letter("Ls"), "0")))
        .child(aligns)
        .child(checkbox(t, "type/underline", "Underline", underlined, move |s: &mut App| {
            s.with_editor(|e, db| e.set_styles(db, BTreeMap::from([("text-decoration".to_owned(), (!underlined).then(|| "underline".to_owned())), ("text-decoration-line".to_owned(), None)]), "Underline"));
        }));
    section(t, "Text", true, None, Some(c))
}

/// Everything else the layer sets, as authored CSS, folded by default.
fn css(t: &Theme, ed: &Editor) -> El {
    let open = ed.css_open;
    let toggle = glyph(t, "css/toggle".into(), if open { "chevron-down" } else { "chevron-right" }, false, if open { "Hide CSS" } else { "Show CSS" })
        .on_press(|s: &mut App| {
            if let Some(e) = s.editor_mut() {
                e.css_open = !e.css_open;
            }
        });
    let rest = ed.fields.iter().filter(|f| !covered(&f.name)).count();
    let title = if rest > 0 { format!("CSS  {rest}") } else { "CSS".to_owned() };
    if !open {
        return section(t, &title, false, Some(toggle), None);
    }
    let mut all = col().w_full().gap(4.0);
    for (k, f) in ed.fields.iter().enumerate().filter(|(_, f)| !covered(&f.name)) {
        let name = f.name.clone();
        let input = text_input(&f.edit, ty::MONO_SM)
            .key(format!("prop/{}", f.name))
            .w_full()
            .color(t.ink)
            .on_edit(move |s: &mut App| s.editor_edit(|e| e.fields.get_mut(k).map(|f| &mut f.edit)))
            .on_submit(move |s: &mut App, _| {
                let name = name.clone();
                s.with_editor(|e, db| e.commit_field(db, &name));
            });
        all = all.child(
            row().w_full().gap(8.0).items_center()
                .child(label(f.name.clone(), ty::MONO_XS, t.muted_fg).w(96.0).truncate())
                .child(el().grow(1.0).min_w(0.0).child(field_input(t, input, &format!("prop/{}", f.name)))),
        );
    }
    let style: TextStyle = ty::MONO_SM;
    all = all.child(field(t, "prop/new", &ed.new_prop, style, |s: &mut App| s.editor_edit(|e| Some(&mut e.new_prop))).on_key(|s: &mut App, k, _| {
        if k.key == rune::Key::Enter {
            s.with_editor(|e, db| e.commit_new_prop(db));
            true
        } else {
            false
        }
    }));
    all = all.child(label("Add a property as name: value, then Return.", ty::XS, t.muted_fg));
    section(t, &title, true, Some(toggle), Some(all))
}
