//! The editor. One window: a titlebar with the file and its branch, the layers on the left, the
//! canvas in a raised card with a floating toolbar, and the inspector on the right. The side
//! panels sit on the window's vibrancy; the canvas card is solid.

use rune::{Color, Cursor, Cx, Drag, El, GrowthSpec, MagnifyEvent, Phase, PointerButton, PopupItem, PopupMenu, ScrollSpec, Shortcut, Tx, WheelEvent, col, el, memo, row, text_input};
use sheet_model::pages::DropZone;
use sheet_model::{Node, NodeId};

use crate::App;
use crate::editor::{Editor, Gesture, LeftTab, QUICK, RightTab, Tool};
use crate::icons::icon;
use crate::theme::{Theme, mo, ty};
use crate::widgets::{Seg, card, chevron, divider, empty, field, field_input, floating, ghost, ghost_icon, icon_button, label, modal, primary, section, segmented, theme_toggle, toast, tool, vdivider, vibrant};
use sheet_render::Paint;

const LEFT: f32 = 260.0;
const RIGHT: f32 = 288.0;
const BAR: f32 = 48.0;
const LAYER_ROW: f32 = 28.0;

// ---------------------------------------------------------------------------------------------
// Titlebar

fn titlebar(t: &Theme, ed: &Editor, leading: f32) -> El {
    let name: El = match &ed.name_edit {
        Some(edit) => el().w(220.0).child(field_input(
            t,
            text_input(edit, ty::MEDIUM)
                .key("design-name")
                .w_full()
                .color(t.ink)
                .on_edit(|s: &mut App| s.editor_edit(|e| Some(e.name_edit.get_or_insert_with(|| rune::TextEdit::new("")))))
                .on_submit(|s: &mut App, _tx| s.with_editor(|e, db| e.rename(db))),
            "design-name",
        )),
        None => label(ed.design.name.clone(), ty::MEDIUM, t.ink)
            .truncate()
            .max_w(280.0)
            .key("design-title")
            .help("Double-click to rename")
            .on_double_press(|s: &mut App| {
                if let Some(e) = s.editor_mut() {
                    e.name_edit = Some(rune::TextEdit::new(e.design.name.clone()));
                }
            }),
    };
    let branch = match &ed.branch {
        Some(b) => b.name.clone(),
        None => "Main".to_owned(),
    };
    let branch_chip = row().key("branch-menu").h(26.0).pl(8.0).pr(6.0).gap(6.0).radius(8.0).items_center()
        .fill(if ed.branch.is_some() { t.accent.alpha(0.12) } else { Color::TRANSPARENT })
        .hover(t.hover).focusable(true).press_scale(mo::PRESS).motion(mo::HOVER)
        .help("Branches")
        .child(icon("branch", 14.0, t.muted_fg))
        .child(label(branch, ty::SM, t.ink))
        .child(chevron(true, t.muted_fg))
        .on_press_tx(|s: &mut App, tx: &mut Tx| {
            let Some(e) = s.editor_mut() else { return };
            tx.popup_menu(branch_menu(e), "branch-menu", |s: &mut App, picked, _| {
                if let Some(id) = picked {
                    s.branch_action(id);
                }
            });
        });
    // One avatar per agent in this design.
    let mut agents = row().gap(-6.0).items_center();
    for a in &ed.agents {
        let tint = match a.agent.kind {
            sheet_server::AgentKind::Claude => rune::color::hex("#d97757"),
            sheet_server::AgentKind::Codex => rune::color::hex("#10a37f"),
            sheet_server::AgentKind::Cursor => rune::color::hex("#3b82f6"),
            _ => rune::color::hex("#8b5cf6"),
        }
        .unwrap_or(t.accent);
        let initial: String = a.agent.name.chars().take(1).collect();
        agents = agents.child(
            el().size(24.0, 24.0).radius(12.0).fill(tint).border(2.0, t.background).center()
                .help(format!("{} — {}", a.agent.name, a.tool))
                .transition(rune::Transition::scale(0.9).combined(rune::Transition::opacity()))
                .transition_motion(mo::ENTER, mo::EXIT)
                .child(label(initial, ty::XS, Color::WHITE)),
        );
    }
    row()
        .w_full()
        .h(BAR)
        .pl(leading.max(12.0) + 4.0)
        .pr(12.0)
        .gap(6.0)
        .items_center()
        .window_drag()
        .child(icon_button(t, "back", "back", "All files").on_press(|s: &mut App| s.close_editor()))
        .child(el().w(2.0))
        .child(name)
        .child(label("/", ty::SM, t.muted_fg.alpha(0.6)))
        .child(branch_chip)
        .child(el().grow(1.0))
        .child(agents)
        .child(ghost_icon(t, "handoff", "send", "Hand off").help("Copy a link that gives an agent this design for a week").on_press_tx(|s: &mut App, tx: &mut Tx| {
            let addr = s.server.as_ref().copied().map_err(Clone::clone);
            let Some(e) = s.editor_mut() else { return };
            let link = addr.and_then(|addr| {
                let path = sheet_db::default_path();
                let dir = path.parent().unwrap_or(std::path::Path::new("."));
                let key = sheet_server::handoff::secret(dir)?;
                let (token, _) = sheet_server::handoff::create(&key, &e.design.id, e.branch.as_ref().map(|b| b.id.as_str()))?;
                Ok(format!("http://{addr}/api/handoff/{token}"))
            });
            match link {
                Ok(link) => {
                    tx.copy(link);
                    e.status = Some("Hand-off link copied. It works for seven days.".into());
                }
                Err(err) => e.status = Some(format!("No hand-off link was made: {err}.")),
            }
        }))
        .child(theme_toggle(t, "theme"))
        .child(icon_button(t, "open-settings", "settings", "Settings  ⌘,").on_press(|s: &mut App| s.open_settings()))
}

fn branch_menu(ed: &Editor) -> PopupMenu {
    let mut m = PopupMenu::new().item(PopupItem::new("branch:main", "Main").checked(ed.branch.is_none()));
    for b in &ed.branches {
        let on = ed.branch.as_ref().is_some_and(|x| x.id == b.id);
        let name = if b.status == sheet_db::branches::Status::Proposed { format!("{} · proposed", b.name) } else { b.name.clone() };
        m = m.item(PopupItem::new(format!("branch:{}", b.id), name).checked(on));
    }
    m = m.separator().item(PopupItem::new("branch-new", "New branch").symbol("plus"));
    if ed.branch.is_some() {
        m = m
            .separator()
            .item(PopupItem::new("branch-apply", "Apply to Main…").symbol("arrow.triangle.merge"))
            .item(PopupItem::new("branch-close", "Close branch").symbol("xmark"));
    }
    m
}

// ---------------------------------------------------------------------------------------------
// Left: pages, layers, components; assets, icons and shaders

fn drop_zone(frac: f32, can_nest: bool) -> DropZone {
    if !can_nest {
        return if frac < 0.5 { DropZone::Before } else { DropZone::After };
    }
    if frac < 0.25 { DropZone::Before } else if frac > 0.75 { DropZone::After } else { DropZone::Inside }
}

fn layer_glyph(node: &Node, depth: usize) -> &'static str {
    match node {
        Node::Text(_) => "type",
        Node::Element(e) => match e.tag.as_str() {
            "svg" | "path" | "rect" | "circle" => "shapes",
            "img" => "image",
            "span" | "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "label" | "strong" | "em" | "a" => "type",
            "button" => "toggle",
            _ if depth == 0 => "hash",
            _ => "app-window",
        },
    }
}

/// One row of the layers tree. Built only while it is in view (the list is virtual).
fn layer_row(t: &Theme, ed: &Editor, row_at: usize) -> El {
    let Some((id, depth)) = ed.rows.get(row_at).cloned() else { return el() };
    let Some(node) = ed.doc.nodes.get(&id) else { return el() };
    let kids = ed.index.children(&id);
    let element_kids = kids.iter().filter(|k| matches!(ed.doc.nodes.get(*k), Some(Node::Element(_)))).count();
    let has_kids = !(element_kids == 0 && kids.len() <= 1);
    let open = !ed.collapsed.contains(&id);
    let selected = ed.selected.as_ref() == Some(&id);
    let hovered = ed.hovered.as_ref() == Some(&id);
    let caret = if has_kids {
        let caret_id = id.clone();
        el().size(16.0, 20.0).center().child(chevron(open, t.muted_fg)).on_press(move |s: &mut App| {
            if let Some(e) = s.editor_mut() {
                e.toggle_collapsed(&caret_id);
            }
        })
    } else {
        el().w(16.0)
    };
    let drop = match ed.layer_drop {
        Some(Some((i, z))) if i == row_at => Some(z),
        _ => None,
    };
    let edge = |z: DropZone| if drop == Some(z) { 2.0 } else { 0.0 };
    let drag_id = id.clone();
    let menu_id = id.clone();
    let fill = if drop == Some(DropZone::Inside) {
        t.selection.alpha(0.18)
    } else if selected {
        t.selection.alpha(if t.dark { 0.22 } else { 0.12 })
    } else if hovered {
        t.hover
    } else {
        Color::TRANSPARENT
    };
    row()
        .key(format!("layer/{id}"))
        .w_full()
        .h(LAYER_ROW)
        .pl(6.0 + depth as f32 * 14.0)
        .pr(8.0)
        .gap(4.0)
        .items_center()
        .radius(6.0)
        .fill(fill)
        .border_sides([edge(DropZone::Before), 0.0, edge(DropZone::After), 0.0], t.selection)
        .hover(if selected { fill } else { t.hover })
        .on_secondary_press(move |s: &mut App, p: rune::PointerPress, tx: &mut Tx| {
            if let Some(e) = s.editor_mut() {
                e.select(Some(menu_id.clone()));
            }
            s.open_layer_menu(tx, p);
        })
        .on_drag(move |s: &mut App, d: &mut Drag, _tx: &mut Tx| {
            let id = drag_id.clone();
            match d.phase {
                Phase::Down => {
                    if let Some(e) = s.editor_mut() {
                        e.select(Some(id));
                    }
                }
                Phase::Move => {
                    let Some(e) = s.editor_mut() else { return };
                    if d.dy.abs() < 4.0 {
                        e.layer_drop = None;
                        return;
                    }
                    let rows = e.rows.clone();
                    let at = row_at as f32 + (d.y / LAYER_ROW).floor();
                    e.layer_drop = Some(if at < 0.0 {
                        Some((0, DropZone::Before))
                    } else if (at as usize) < rows.len() {
                        let i = at as usize;
                        let frac = d.y / LAYER_ROW - (d.y / LAYER_ROW).floor();
                        let nest = matches!(e.doc.nodes.get(&rows[i].0), Some(Node::Element(_)));
                        Some((i, drop_zone(frac, nest)))
                    } else {
                        None
                    });
                }
                Phase::Up => {
                    let Some(e) = s.editor_mut() else { return };
                    let Some(drop) = e.layer_drop.take() else { return };
                    if d.cancelled() {
                        return;
                    }
                    let rows = e.rows.clone();
                    let target = drop.and_then(|(i, z)| rows.get(i).map(|(t, _)| (t.clone(), z)));
                    s.with_editor(|e, db| e.move_layer(db, &id, target.as_ref().map(|(t, z)| (t.as_str(), *z))));
                }
            }
        })
        .child(caret)
        .child(el().size(16.0, 16.0).center().child(icon(layer_glyph(node, depth), 14.0, if selected { t.ink } else { t.muted_fg })))
        .child(label(ed.doc.layer_name(&id), ty::SM, t.ink).truncate().grow(1.0).min_w(0.0))
}

fn pages(t: &Theme, ed: &Editor) -> El {
    let mut list = col().w_full().gap(1.0);
    for page in ed.doc.pages() {
        let on = page.id == ed.page;
        let id = page.id.clone();
        let key = format!("page/{}", page.id.as_deref().unwrap_or("main"));
        if let Some((editing, edit)) = &ed.page_edit
            && *editing == page.id
        {
            list = list.child(field_input(
                t,
                text_input(edit, ty::SM)
                    .key(format!("{key}/name"))
                    .w_full()
                    .color(t.ink)
                    .on_edit(|s: &mut App| s.editor_edit(|e| e.page_edit.as_mut().map(|(_, edit)| edit)))
                    .on_submit(|s: &mut App, _tx| s.with_editor(|e, db| e.rename_page(db))),
                &format!("{key}/name"),
            ));
            continue;
        }
        let rename_id = page.id.clone();
        let name = page.name.clone();
        list = list.child(
            row().key(key).w_full().h(LAYER_ROW).px(8.0).gap(8.0).items_center().radius(6.0)
                .fill(if on { t.hover } else { Color::TRANSPARENT })
                .hover(t.hover)
                .help("Double-click to rename")
                .on_press(move |s: &mut App| {
                    if let Some(e) = s.editor_mut() {
                        e.set_page(id.clone());
                    }
                })
                .on_double_press(move |s: &mut App| {
                    if let Some(e) = s.editor_mut() {
                        e.page_edit = Some((rename_id.clone(), rune::TextEdit::new(name.clone())));
                    }
                })
                .child(icon("file", 14.0, if on { t.ink } else { t.muted_fg }))
                .child(label(page.name.clone(), ty::SM, if on { t.ink } else { t.muted_fg }).truncate().grow(1.0).min_w(0.0)),
        );
    }
    col().w_full().px(8.0).pb(6.0)
        .child(section(t, "Pages", Some(icon_button(t, "page/new", "plus", "Add a page").on_press(|s: &mut App| s.with_editor(|e, db| e.add_page(db))))).px(4.0))
        .child(col().key("pages").w_full().max_h(156.0).scroll(ScrollSpec::default()).child(list))
}

fn layers(t: &Theme, ed: &Editor) -> El {
    let tree = if ed.rows.is_empty() {
        empty(t, "This page is empty", "Add a frame from the toolbar, or let an agent design here.", Some(primary(t, "empty/frame", "Add a frame").on_press(|s: &mut App| s.with_editor(|e, db| e.add_frame(db, 1440.0, 900.0, "Desktop")))))
    } else {
        let top_level = matches!(ed.layer_drop, Some(None));
        col().w_full()
            .child(
                col().key("layer-rows").w_full().growth(GrowthSpec::default())
                    .virtual_rows(
                        ed.rows.len(),
                        LAYER_ROW,
                        |s: &App, i| s.editor().and_then(|e| e.rows.get(i)).map(|(id, _)| std::borrow::Cow::Owned(format!("layer/{id}"))).unwrap_or(std::borrow::Cow::Borrowed("layer/none")),
                        |s: &App, i| match s.editor() {
                            Some(e) => layer_row(&s.view_theme.get(), e, i),
                            None => el(),
                        },
                    )
                    .virtual_rows_version((ed.rows_gen, ed.version)),
            )
            .child(el().w_full().h(2.0).radius(1.0).fill(if top_level { t.selection } else { Color::TRANSPARENT }))
    };
    col().w_full().grow(1.0).min_h(0.0)
        .child(pages(t, ed))
        .child(divider(t))
        .child(section(t, "Layers", None).px(12.0).pt(4.0))
        .child(col().key("layers").w_full().grow(1.0).min_h(0.0).px(8.0).scroll(ScrollSpec::default()).child(tree))
        .child(components(t, ed))
}

/// Components under the layers: make one from the selection, insert an instance.
fn components(t: &Theme, ed: &Editor) -> El {
    let mut list = col().w_full().gap(1.0).px(8.0).pb(8.0);
    if ed.doc.components.is_empty() {
        list = list.child(label("Select a layer, then + to make it a component.", ty::XS, t.muted_fg).wrap().w_full().px(4.0).pb(4.0));
    }
    for c in ed.doc.components.values() {
        let id = c.id.clone();
        let uses = ed.doc.instances.values().filter(|i| i.component_id == c.id).count();
        list = list.child(
            row().key(format!("component/{}", c.id)).w_full().h(LAYER_ROW).px(8.0).gap(8.0).items_center().radius(6.0).hover(t.hover).focusable(true).press_scale(mo::PRESS)
                .help("Insert an instance")
                .child(icon("component", 14.0, t.ink))
                .child(label(c.name.clone(), ty::SM, t.ink).truncate().grow(1.0).min_w(0.0))
                .child(label(format!("{uses}"), ty::MONO_XS, t.muted_fg))
                .on_press(move |s: &mut App| s.with_editor(|e, db| e.insert_instance(db, &id))),
        );
    }
    col().w_full().max_h(200.0).border_sides([1.0, 0.0, 0.0, 0.0], t.line)
        .child(section(t, "Components", Some(icon_button(t, "component/new", "plus", "Make a component from the selection").on_press(|s: &mut App| s.with_editor(|e, db| e.define_component(db))))).px(12.0).pt(4.0))
        .child(col().key("components").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(list))
}

fn left_panel(t: &Theme, ed: &Editor) -> El {
    let segs = vec![
        Seg { id: "layers", icon: Some("layers"), label: String::new(), help: Some("Layers".into()) },
        Seg { id: "assets", icon: Some("images"), label: String::new(), help: Some("Assets".into()) },
        Seg { id: "icons", icon: Some("shapes"), label: String::new(), help: Some("Icons".into()) },
        Seg { id: "shaders", icon: Some("sparkles"), label: String::new(), help: Some("Shaders".into()) },
    ];
    let chosen = match ed.left {
        LeftTab::Layers => "layers",
        LeftTab::Assets => "assets",
        LeftTab::Icons => "icons",
        LeftTab::Shaders => "shaders",
    };
    let tabs = segmented(t, "left-tabs", segs, chosen, |s: &mut App, id, _| {
        let tab = match id {
            "assets" => LeftTab::Assets,
            "icons" => LeftTab::Icons,
            "shaders" => LeftTab::Shaders,
            _ => LeftTab::Layers,
        };
        s.with_editor(|e, db| {
            if tab == LeftTab::Assets {
                e.refresh_assets(db);
            }
            e.set_left(tab);
        });
    });
    let body = match ed.left {
        LeftTab::Layers => layers(t, ed),
        LeftTab::Assets => assets(t, ed),
        LeftTab::Icons => icons(t, ed),
        LeftTab::Shaders => shaders(t, ed),
    };
    col().w(LEFT).h_full().min_h(0.0).child(col().w_full().px(10.0).pb(8.0).child(tabs)).child(body)
}

// ---------------------------------------------------------------------------------------------
// Right: the inspector

/// A compact field with a short prefix (X, W, …) and the computed value as a placeholder.
fn quick_field(t: &Theme, ed: &Editor, name: &'static str, prefix: &str) -> El {
    let Some(k) = ed.quick.iter().position(|f| f.name == name) else { return el() };
    let placeholder = ed.computed(name).unwrap_or_default();
    let input = text_input(&ed.quick[k].edit, ty::MONO_SM)
        .key(format!("prop/q/{name}"))
        .w_full()
        .color(t.ink)
        .placeholder(placeholder, t.muted_fg.alpha(0.7))
        .on_edit(move |s: &mut App| s.editor_edit(|e| e.quick.get_mut(k).map(|f| &mut f.edit)))
        .on_submit(move |s: &mut App, _| s.with_editor(|e, db| e.commit_quick(db, name)))
        .on_focus_change(move |s: &mut App, focused, _| {
            if !focused {
                s.with_editor(|e, db| e.commit_quick(db, name));
            }
        });
    row().key(format!("prop/q/{name}/well")).grow(1.0).min_w(0.0).h(28.0).pl(8.0).pr(6.0).gap(6.0).radius(6.0).items_center().fill(t.well).border(1.0, t.line)
        .child(label(prefix.to_owned(), ty::XS, t.muted_fg).w(if prefix.chars().count() > 2 { 44.0 } else { 12.0 }))
        .child(el().grow(1.0).min_w(0.0).child(input))
}

fn group(t: &Theme, title: &str, body: El) -> El {
    col().w_full().gap(6.0).px(12.0).py(10.0).border_sides([0.0, 0.0, 1.0, 0.0], t.line).child(label(title, ty::LABEL, t.muted_fg)).child(body)
}

fn design_tab(t: &Theme, ed: &Editor) -> El {
    let mut body = col().w_full();
    let Some(id) = ed.selected.clone() else {
        let page_name = ed.doc.pages().into_iter().find(|p| p.id == ed.page).map(|p| p.name).unwrap_or_default();
        let swatch = ed.doc.stage_color(&ed.page).and_then(sheet_css::color::parse_color).map(|c| sheet_render::color(c.resolve(sheet_css::Rgba::BLACK))).unwrap_or(t.canvas);
        body = body
            .child(group(t, "Page", col().w_full().gap(6.0)
                .child(row().w_full().items_center().gap(8.0).child(icon("file", 14.0, t.muted_fg)).child(label(page_name, ty::MEDIUM, t.ink).truncate()))
                .child(row().w_full().gap(6.0).items_center()
                    .child(el().size(28.0, 28.0).radius(6.0).fill(swatch).border(1.0, t.line))
                    .child(el().grow(1.0).min_w(0.0).child(field_input(
                        t,
                        text_input(&ed.stage_edit, ty::MONO_SM)
                            .key("page/stage")
                            .w_full()
                            .color(t.ink)
                            .placeholder("Stage colour", t.muted_fg)
                            .on_edit(|s: &mut App| s.editor_edit(|e| Some(&mut e.stage_edit)))
                            .on_submit(|s: &mut App, _| s.with_editor(|e, db| e.commit_stage(db))),
                        "page/stage",
                    ))))))
            .child(empty(t, "Nothing selected", &format!("Click a layer on the canvas or in the list. {} layers in this design.", ed.doc.node_count()), None));
        return body;
    };
    let tag = match ed.doc.nodes.get(&id) {
        Some(Node::Element(e)) => e.tag.clone(),
        Some(Node::Text(_)) => "text".into(),
        None => String::new(),
    };
    let glyph = ed.doc.nodes.get(&id).map(|n| layer_glyph(n, 1)).unwrap_or("app-window");
    body = body.child(
        row().w_full().px(12.0).py(10.0).gap(8.0).items_center().border_sides([0.0, 0.0, 1.0, 0.0], t.line)
            .child(icon(glyph, 16.0, t.ink))
            .child(label(ed.doc.layer_name(&id), ty::MEDIUM, t.ink).truncate().grow(1.0).min_w(0.0))
            .child(row().h(20.0).px(6.0).radius(6.0).items_center().fill(t.well).child(label(tag, ty::MONO_XS, t.muted_fg))),
    );
    if let Some((inst, name, overridden)) = ed.selected_instance() {
        let is_root = inst.root_id == id;
        let mut actions = row().gap(4.0);
        if overridden {
            actions = actions.child(ghost(t, "instance/clear", "Clear override").on_press(|s: &mut App| s.with_editor(|e, db| e.clear_override(db))));
        }
        if is_root {
            actions = actions.child(ghost(t, "instance/delete", "Delete instance").on_press(|s: &mut App| s.with_editor(|e, db| e.delete_selected(db))));
        }
        body = body.child(group(t, "Component", col().w_full().gap(6.0)
            .child(row().gap(6.0).items_center().child(icon("component", 14.0, t.ink)).child(label(format!("Instance of {name}"), ty::SM, t.ink)))
            .child(label(if overridden { "This layer overrides the component." } else if is_root { "Edits here override this instance only." } else { "Follows the component. Edits override it here." }, ty::XS, t.muted_fg).wrap().w_full())
            .child(actions)));
    }
    if matches!(ed.doc.nodes.get(&id), Some(Node::Element(_))) {
        let free = ed.movable(&id).is_some();
        let mut pos = col().w_full().gap(6.0);
        if free {
            pos = pos.child(row().w_full().gap(6.0).child(quick_field(t, ed, "left", "X")).child(quick_field(t, ed, "top", "Y")));
        }
        pos = pos.child(row().w_full().gap(6.0).child(quick_field(t, ed, "width", "W")).child(quick_field(t, ed, "height", "H")));
        body = body.child(group(t, "Position and size", pos));
        body = body.child(group(t, "Appearance", col().w_full().gap(6.0)
            .child(quick_field(t, ed, "background", "Fill"))
            .child(row().w_full().gap(6.0).child(quick_field(t, ed, "border-radius", "Radius")).child(quick_field(t, ed, "opacity", "Opacity")))
            .child(quick_field(t, ed, "border", "Border"))));
        body = body.child(group(t, "Layout", row().w_full().gap(6.0).child(quick_field(t, ed, "padding", "Pad")).child(quick_field(t, ed, "gap", "Gap"))));
    }
    if let Some(edit) = &ed.text_edit {
        let mut text = col().w_full().gap(6.0).child(field_input(
            t,
            text_input(edit, ty::SM)
                .key("prop/text")
                .w_full()
                .color(t.ink)
                .on_edit(|s: &mut App| s.editor_edit(|e| e.text_edit.as_mut()))
                .on_submit(|s: &mut App, _| s.with_editor(|e, db| e.commit_text(db))),
            "prop/text",
        ));
        if !ed.quick.is_empty() {
            text = text
                .child(row().w_full().gap(6.0).child(quick_field(t, ed, "font-size", "Size")).child(quick_field(t, ed, "font-weight", "Weight")))
                .child(quick_field(t, ed, "color", "Color"))
                .child(quick_field(t, ed, "font-family", "Font"));
        }
        body = body.child(group(t, "Text", text));
    }
    if matches!(ed.doc.nodes.get(&id), Some(Node::Element(_))) {
        // Everything else the layer sets, as authored CSS.
        let mut all = col().w_full().gap(4.0);
        for (k, f) in ed.fields.iter().enumerate().filter(|(_, f)| !QUICK.iter().any(|(q, _)| *q == f.name)) {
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
        all = all.child(field(t, "prop/new", &ed.new_prop, ty::MONO_SM, |s: &mut App| s.editor_edit(|e| Some(&mut e.new_prop))).on_key(|s: &mut App, k, _| {
            if k.key == rune::Key::Enter {
                s.with_editor(|e, db| e.commit_new_prop(db));
                true
            } else {
                false
            }
        }));
        all = all.child(label("Add a property as name: value, then Return.", ty::XS, t.muted_fg));
        body = body.child(group(t, "CSS", all));
    }
    body
}

fn right_panel(t: &Theme, ed: &Editor) -> El {
    let open = ed.comments.iter().filter(|c| c.resolved_at.is_none()).count();
    let segs = vec![
        Seg { id: "design", icon: None, label: "Design".into(), help: None },
        Seg { id: "comments", icon: None, label: if open > 0 { format!("Comments {open}") } else { "Comments".into() }, help: None },
        Seg { id: "history", icon: None, label: "History".into(), help: None },
        Seg { id: "export", icon: None, label: "Export".into(), help: None },
    ];
    let chosen = match ed.right {
        RightTab::Design => "design",
        RightTab::Comments => "comments",
        RightTab::History => "history",
        RightTab::Export => "export",
    };
    let tabs = segmented(t, "right-tabs", segs, chosen, |s: &mut App, id, _| {
        let tab = match id {
            "comments" => RightTab::Comments,
            "history" => RightTab::History,
            "export" => RightTab::Export,
            _ => RightTab::Design,
        };
        s.with_editor(|e, db| e.set_right(db, tab));
    });
    let content = match ed.right {
        RightTab::Design => col().key("inspector").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(design_tab(t, ed)),
        RightTab::Comments => crate::panels::comments(t, ed),
        RightTab::History => crate::panels::history(t, ed),
        RightTab::Export => crate::panels::export(t, ed),
    };
    col().w(RIGHT).h_full().min_h(0.0).child(col().w_full().px(10.0).pb(8.0).child(tabs)).child(content)
}

// ---------------------------------------------------------------------------------------------
// The canvas card: toolbar, zoom, notices

/// The frame sizes the `#` tool offers. Item ids must be unique across submenus (Rune refuses
/// to open a menu with a repeated id), so the two shortcuts at the top get their own prefix.
fn frame_menu() -> PopupMenu {
    let mut m = PopupMenu::new()
        .item(PopupItem::new("quick:Desktop", "Desktop  1440 × 900"))
        .item(PopupItem::new("quick:iPhone 16", "iPhone 16  393 × 852"))
        .separator();
    for g in sheet_model::frames::FRAME_PRESET_GROUPS {
        let mut sub = PopupMenu::new();
        for p in g.presets {
            sub = sub.item(PopupItem::new(format!("frame:{}", p.name), format!("{}  {} × {}", p.name, p.width, p.height)));
        }
        m = m.submenu(g.label, sub);
    }
    m
}

fn toolbar(t: &Theme, ed: &Editor) -> El {
    let bar = row().key("toolbar").h(44.0).px(6.0).gap(2.0).radius(12.0).items_center()
        .child(tool(t, "tool/select", "pointer", ed.tool == Tool::Select).help("Select  V").on_press(|s: &mut App| {
            if let Some(e) = s.editor_mut() {
                e.tool = Tool::Select;
            }
        }))
        .child(tool(t, "tool/hand", "hand", ed.tool == Tool::Hand).help("Hand  H").on_press(|s: &mut App| {
            if let Some(e) = s.editor_mut() {
                e.tool = Tool::Hand;
            }
        }))
        .child(el().w(4.0))
        .child(vdivider(t))
        .child(el().w(4.0))
        .child(tool(t, "tool/frame", "hash", false).help("Frame  F").on_press_tx(|s: &mut App, tx: &mut Tx| s.open_frame_menu(tx)))
        .child(tool(t, "tool/image", "image", false).help("Images").on_press(|s: &mut App| s.with_editor(|e, db| {
            e.refresh_assets(db);
            e.set_left(LeftTab::Assets);
        })))
        .child(tool(t, "tool/icons", "shapes", false).help("Icons").on_press(|s: &mut App| {
            if let Some(e) = s.editor_mut() {
                e.set_left(LeftTab::Icons);
            }
        }))
        .child(tool(t, "tool/shaders", "sparkles", false).help("Shaders").on_press(|s: &mut App| {
            if let Some(e) = s.editor_mut() {
                e.set_left(LeftTab::Shaders);
            }
        }))
        .child(el().w(4.0))
        .child(vdivider(t))
        .child(el().w(4.0))
        .child(tool(t, "tool/comment", "comment", ed.right == RightTab::Comments).help("Comments").on_press(|s: &mut App| s.with_editor(|e, db| e.set_right(db, RightTab::Comments))));
    floating(t, bar)
}

fn zoom_pill(t: &Theme, ed: &Editor) -> El {
    let pct = format!("{}%", (ed.zoom * 100.0).round() as i32);
    floating(t, row().key("zoom").h(32.0).px(2.0).gap(0.0).radius(8.0).items_center())
        .child(icon_button(t, "zoom/out", "minus", "Zoom out  ⌘-").on_press(|s: &mut App| {
            if let Some(e) = s.editor_mut() {
                let c = [e.viewport[2] / 2.0, e.viewport[3] / 2.0];
                e.zoom_about(c, 0.8);
            }
        }))
        .child(
            row().key("zoom/menu").h(28.0).w(52.0).radius(6.0).center().hover(t.hover).focusable(true).motion(mo::HOVER)
                .help("Zoom")
                .child(label(pct, ty::MONO_SM, t.ink))
                .on_press_tx(|_: &mut App, tx: &mut Tx| {
                    let menu = PopupMenu::new()
                        .item(PopupItem::new("fit", "Zoom to fit").keys("mod+0"))
                        .separator()
                        .item(PopupItem::new("0.5", "50%"))
                        .item(PopupItem::new("1", "100%"))
                        .item(PopupItem::new("2", "200%"));
                    tx.popup_menu(menu, "zoom/menu", |s: &mut App, picked, _| {
                        let Some(e) = s.editor_mut() else { return };
                        match picked {
                            Some("fit") => e.fit(),
                            Some(z) => {
                                if let Ok(z) = z.parse::<f32>() {
                                    let c = [e.viewport[2] / 2.0, e.viewport[3] / 2.0];
                                    e.zoom_about(c, z / e.zoom);
                                }
                            }
                            None => {}
                        }
                    });
                }),
        )
        .child(icon_button(t, "zoom/in", "plus", "Zoom in  ⌘+").on_press(|s: &mut App| {
            if let Some(e) = s.editor_mut() {
                let c = [e.viewport[2] / 2.0, e.viewport[3] / 2.0];
                e.zoom_about(c, 1.25);
            }
        }))
}

/// The layer menu (right-click on the canvas or a layer), as the screenshot's menus: icons,
/// shortcuts, groups split by rules, the destructive action last.
pub fn layer_menu(ed: &Editor, has_clipboard: bool) -> PopupMenu {
    let any = ed.selected.is_some();
    PopupMenu::new()
        .item(PopupItem::new("copy", "Copy").symbol("doc.on.doc").keys("mod+c").enabled(any))
        .item(PopupItem::new("paste", "Paste").symbol("doc.on.clipboard").keys("mod+v").enabled(has_clipboard))
        .item(PopupItem::new("duplicate", "Duplicate").symbol("plus.square.on.square").keys("mod+d").enabled(any))
        .separator()
        .item(PopupItem::new("group", "Group").symbol("square.on.square.dashed").keys("mod+g").enabled(any))
        .item(PopupItem::new("ungroup", "Ungroup").symbol("square.dashed").enabled(any))
        .item(PopupItem::new("forward", "Bring forward").symbol("square.2.layers.3d.top.filled").enabled(any))
        .item(PopupItem::new("backward", "Send backward").symbol("square.2.layers.3d.bottom.filled").enabled(any))
        .separator()
        .item(PopupItem::new("component", "Make component").symbol("square.grid.2x2").enabled(any))
        .item(PopupItem::new("comment", "Comment").symbol("bubble.left").enabled(any))
        .separator()
        .item(PopupItem::new("delete", "Delete").symbol("trash").enabled(any))
}

impl App {
    pub fn open_layer_menu(&mut self, tx: &mut Tx, at: rune::PointerPress) {
        let has_clipboard = !self.clipboard.is_empty();
        let Some(e) = self.editor() else { return };
        tx.popup_menu(layer_menu(e, has_clipboard), at, |s: &mut App, picked, _| {
            if let Some(id) = picked {
                s.layer_action(id);
            }
        });
    }

    pub fn open_frame_menu(&mut self, tx: &mut Tx) {
        tx.popup_menu(frame_menu(), "tool/frame", |s: &mut App, picked, _| {
            let Some(name) = picked.and_then(|p| p.strip_prefix("frame:").or_else(|| p.strip_prefix("quick:"))) else { return };
            let found = sheet_model::frames::find_preset(name).map(|p| (p.width as f32, p.height as f32, p.name));
            let (w, h, n) = found.unwrap_or((1440.0, 900.0, "Desktop"));
            s.with_editor(|e, db| e.add_frame(db, w, h, n));
        });
    }

    pub fn layer_action(&mut self, id: &str) {
        match id {
            "copy" => {
                if let Some(e) = self.editor() {
                    let copied = e.copy_selection();
                    if !copied.is_empty() {
                        self.clipboard = copied;
                    }
                }
            }
            "paste" => {
                let clip = self.clipboard.clone();
                self.with_editor(|e, db| e.paste(db, &clip));
            }
            "duplicate" => self.with_editor(|e, db| e.duplicate(db)),
            "group" => self.with_editor(|e, db| e.group(db)),
            "ungroup" => self.with_editor(|e, db| e.ungroup(db)),
            "forward" => self.with_editor(|e, db| e.restack(db, true)),
            "backward" => self.with_editor(|e, db| e.restack(db, false)),
            "component" => self.with_editor(|e, db| e.define_component(db)),
            "comment" => self.with_editor(|e, db| e.set_right(db, RightTab::Comments)),
            "delete" => self.with_editor(|e, db| e.delete_selected(db)),
            _ => {}
        }
    }

    pub fn branch_action(&mut self, id: &str) {
        match id {
            "branch:main" => self.with_editor(|e, db| e.switch_branch(db, None)),
            "branch-new" => self.with_editor(|e, db| e.create_branch(db)),
            "branch-apply" => self.with_editor(|e, db| e.apply_branch(db)),
            "branch-close" => self.with_editor(|e, db| e.close_branch(db)),
            other => {
                if let Some(b) = other.strip_prefix("branch:") {
                    let b = b.to_owned();
                    self.with_editor(|e, db| e.switch_branch(db, Some(&b)));
                }
            }
        }
    }
}

pub fn view(s: &App, ed: &Editor, cx: &mut Cx<App>) -> El {
    let t = &s.theme(cx);
    s.view_theme.set(*t);
    let leading = cx.chrome_insets().leading;
    let mut center = el().grow(1.0).h_full().min_w(0.0)
        .child(canvas(t, ed))
        .child(col().pin(Some(0.0), None, Some(0.0), Some(16.0)).items_center().gap(10.0)
            .child(match &ed.status {
                Some(msg) => toast(t, "status", msg, false, |s: &mut App| {
                    if let Some(e) = s.editor_mut() {
                        e.status = None;
                    }
                }),
                None => el(),
            })
            .child(toolbar(t, ed)))
        .child(zoom_pill(t, ed).pin(None, None, Some(16.0), Some(16.0)));
    center = card(t, center);
    let mut root = col().w_full().h_full()
        .child(titlebar(t, ed, leading))
        .child(row().w_full().grow(1.0).min_h(0.0).pb(8.0).child(left_panel(t, ed)).child(center).child(right_panel(t, ed)));
    if let Some(r) = crate::panels::review(t, ed) {
        root = root.child(modal(t, "review", r, |s: &mut App| {
            if let Some(e) = s.editor_mut() {
                e.review = None;
            }
        }));
    }
    vibrant(t, root)
}

/// The Icons tab: search both libraries (or one), press an icon to insert it.
fn icons(t: &Theme, ed: &Editor) -> El {
    let search = field_input(
        t,
        text_input(&ed.icon_query, ty::SM)
            .key("icon-search")
            .w_full()
            .color(t.ink)
            .placeholder("Search icons", t.muted_fg)
            .label("Search icons")
            .on_edit(|s: &mut App| s.editor_edit(|e| Some(&mut e.icon_query))),
        "icon-search",
    );
    let mut libs = row().gap(2.0);
    for (lib, name) in [(None, "All".to_owned())].into_iter().chain(sheet_icons::Library::ALL.map(|l| (Some(l), l.label().to_owned()))) {
        libs = libs.child(ghost(t, &format!("icon-lib/{name}"), name).fill(if ed.icon_library == lib { t.hover } else { Color::TRANSPARENT }).on_press(move |s: &mut App| {
            if let Some(e) = s.editor_mut() {
                e.icon_library = lib;
            }
        }));
    }
    let query = ed.icon_query.text.clone();
    let found = sheet_icons::search(&query, ed.icon_library, 240);
    let ink = t.ink;
    let hover = t.hover;
    let grid = memo(format!("icon-grid/{query}/{:?}", ed.icon_library), (query.clone(), ed.icon_library.map(|l| l.id()), t.dark), move || {
        let mut grid = row().w_full().flex_wrap().gap(2.0).px(8.0).pb(12.0);
        for m in &found {
            let Some(icon) = sheet_icons::icon(m.library, &m.name) else { continue };
            let (lib, name) = (m.library, m.name.clone());
            grid = grid.child(
                el().key(format!("icon/{}/{}", lib.id(), m.name)).size(36.0, 36.0).radius(8.0).center().hover(hover).press(hover).focusable(true)
                    .help(format!("{} · {}", m.name, lib.label()))
                    .child(sheet_render::icon_el(&icon.shapes, 20.0, lib.default_stroke() as f32, ink))
                    .on_press(move |s: &mut App| s.with_editor(|e, db| e.insert_icon(db, lib, &name))),
            );
        }
        if found.is_empty() {
            grid = grid.child(label("No icons match.", ty::SM, ink.alpha(0.5)).px(4.0));
        }
        grid
    });
    col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(col().w_full().gap(6.0).px(12.0).pt(8.0).pb(8.0).child(search).child(libs))
        .child(col().key("icons").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(grid))
}

/// The Assets tab: images uploaded to this database; press one to insert it.
fn assets(t: &Theme, ed: &Editor) -> El {
    let upload = primary(t, "assets/upload", "Upload images").on_press_tx(|_: &mut App, tx: &mut rune::Tx| {
        let options = rune::FileDialogOptions { title: "Upload images".into(), ..Default::default() }.filter("Images", &["png", "jpg", "jpeg", "gif", "webp"]);
        tx.open_files(options, |s: &mut App, result, _| match result {
            Ok(Some(paths)) => s.with_editor(|e, db| e.upload_assets(db, &paths)),
            Ok(None) => {}
            Err(err) => {
                if let Some(e) = s.editor_mut() {
                    e.status = Some(format!("The file dialog could not open ({err}). Nothing was uploaded."));
                }
            }
        });
    });
    let (w, h) = crate::editor::GALLERY_TILE;
    let mut grid = row().w_full().flex_wrap().gap(8.0).px(12.0).pb(12.0);
    for a in &ed.assets {
        let mut tile = el().size(w, h).radius(8.0).clip_rounded(8.0).fill(t.well);
        if let Some((px, _)) = ed.images.get(&a.src()) {
            tile = tile.child(el().size(w, h).pixels_fit(&px, rune::SurfaceFit::Fit));
        }
        let (item, del) = (a.clone(), a.id.clone());
        grid = grid.child(
            col().key(format!("asset/{}", a.id)).gap(4.0)
                .child(tile.focusable(true).help(format!("{} · {} KB", a.name, a.size / 1024)).on_press(move |s: &mut App| s.with_editor(|e, db| e.insert_asset(db, &item))))
                .child(row().w(w).items_center().gap(4.0)
                    .child(label(a.name.clone(), ty::XS, t.muted_fg).truncate().grow(1.0).min_w(0.0))
                    .child(el().child(crate::icons::icon("trash", 14.0, t.muted_fg)).key(format!("asset-delete/{}", a.id)).help("Delete this asset").on_press(move |s: &mut App| s.with_editor(|e, db| e.delete_asset(db, &del))))),
        );
    }
    if ed.assets.is_empty() {
        grid = grid.child(label("No images yet. Upload PNG, JPG, GIF or WebP files up to 5 MB.", ty::XS, t.muted_fg).wrap().w_full());
    }
    col().w_full().grow(1.0).min_h(0.0)
        .child(col().w_full().px(12.0).py(10.0).child(upload))
        .child(col().key("assets").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(grid))
}

/// The Shaders tab: every shader running live; press one to place it on the page.
fn shaders(t: &Theme, ed: &Editor) -> El {
    let (w, h) = crate::editor::GALLERY_TILE;
    let mut grid = row().w_full().flex_wrap().gap(8.0).px(12.0).py(12.0);
    for shader in sheet_shaders::all() {
        let name = shader.name.clone();
        let mut tile = el().size(w, h).radius(8.0).clip_rounded(8.0).fill(t.well);
        if let Some(px) = ed.shader_frames.0.get(&format!("gallery/{}", shader.name)) {
            tile = tile.child(el().size(w, h).pixels_fit(px, rune::SurfaceFit::Fill));
        }
        grid = grid.child(
            col().key(format!("shader/{}", shader.name)).gap(4.0).focusable(true).help(shader.description.clone())
                .child(tile)
                .child(label(shader.label.clone(), ty::XS, t.muted_fg).w(w).truncate())
                .on_press(move |s: &mut App| s.with_editor(|e, db| e.insert_shader(db, &name))),
        );
    }
    col().key("shaders").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(grid)
}

/// The colour behind a page's frames, for fields drawn over the canvas.
fn stage_behind(t: &Theme, ed: &Editor) -> Color {
    ed.doc.stage_color(&ed.page).and_then(sheet_css::color::parse_color).map(|c| sheet_render::color(c.resolve(sheet_css::Rgba::BLACK))).unwrap_or(t.surface)
}

/// Selection and hover outlines, drawn in screen space over the canvas.
fn overlay(t: &Theme, ed: &Editor) -> El {
    // Laid out in zoomed page points and shifted by the live pan, so panning moves it
    // without building the view again.
    let mut layer = el().key("overlay").absolute(0.0, 0.0).w_full().h_full().live_offset(&ed.live_pan);
    let rect_of = |id: &str| {
        let &i = ed.layout.by_node.get(id)?;
        let [x, y, w, h] = ed.layout.boxes[i].rect;
        Some([x * ed.zoom, y * ed.zoom, w * ed.zoom, h * ed.zoom])
    };
    // Each top-level frame's name above it, as the editor labels frames.
    let index = ed.index.clone();
    let frames: Vec<NodeId> = match &ed.page {
        Some(p) => index.children(p).to_vec(),
        None => ed.doc.visible_roots(&None),
    };
    for id in frames {
        if !matches!(ed.doc.nodes.get(&id), Some(Node::Element(_))) || ed.selected.as_ref() == Some(&id) {
            continue;
        }
        let Some([x, y, w, _]) = rect_of(&id) else { continue };
        if w < 24.0 {
            continue;
        }
        let pick = id.clone();
        layer = layer.child(
            label(ed.doc.layer_name(&id), ty::XS, t.muted_fg)
                .truncate()
                .max_w(w)
                .absolute(x, y - 17.0)
                .key(format!("frame-label/{id}"))
                .on_press(move |s: &mut App| {
                    if let Some(e) = s.editor_mut() {
                        e.select(Some(pick.clone()));
                    }
                }),
        );
    }
    // The in-place text field, over the text's own box, at its size and zoom.
    if let Some(ct) = &ed.canvas_text
        && let Some(&owner) = ed.styled.by_id.get(&ct.owner)
    {
        let run_box = ed.layout.boxes.iter().find(|b| b.anonymous && b.styled == owner && matches!(b.content, sheet_layout::Content::Text(_)));
        let el_box = ed.layout.by_node.get(&ct.owner).map(|&i| &ed.layout.boxes[i]);
        if let Some(b) = run_box.or(el_box) {
            let [x, y, w, h] = b.rect;
            let mut font = rune::TextStyle::new(14.0 * ed.zoom, 400.0);
            let mut ink = t.ink;
            if let sheet_layout::Content::Text(run) = &b.content {
                let s = sheet_render::text_host::style(run);
                font = rune::TextStyle { size: s.size * ed.zoom, line_height: s.line_px() * ed.zoom, tracking: s.tracking * ed.zoom, ..s };
                ink = sheet_render::color(run.base.color);
            }
            let (sx, sy) = (x * ed.zoom, y * ed.zoom);
            // As wide as the box, or the text as typed when it outgrows it.
            let typed = rune::text::measure(&ct.edit.text, &[], font, None).0 + 4.0;
            let fw = (w * ed.zoom).max(typed).max(60.0);
            layer = layer.child(
                el().absolute(sx - 4.0, sy - 2.0).size(fw + 8.0, (h * ed.zoom).max(font.line_px()) + 4.0).radius(6.0).fill(stage_behind(t, ed)).border(1.5, t.selection)
                    .child(
                        text_input(&ct.edit, font)
                            .key("canvas-text")
                            .absolute(4.0, 2.0)
                            .w(fw)
                            .color(ink)
                            .on_edit(|s: &mut App| s.editor_edit(|e| e.canvas_text.as_mut().map(|c| &mut c.edit)))
                            .on_submit(|s: &mut App, _| s.with_editor(|e, db| e.commit_canvas_text(db)))
                            .on_focus_change(|s: &mut App, focused, _| {
                                if !focused {
                                    s.with_editor(|e, db| e.commit_canvas_text(db));
                                }
                            }),
                    ),
            );
        }
    }
    // Open comments as pins at their layer's top right; a press opens them.
    let mut pins: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for c in ed.comments.iter().filter(|c| c.resolved_at.is_none()) {
        *pins.entry(c.node_id.as_str()).or_default() += 1;
    }
    for (node, n) in pins {
        let Some([x, y, w, _]) = rect_of(node) else { continue };
        let pick = node.to_owned();
        layer = layer.child(
            el().key(format!("pin/{node}")).absolute(x + w - 10.0, y - 10.0).size(20.0, 20.0).radius(12.0).fill(t.accent).center()
                .help("Open comments")
                .child(label(n.to_string(), ty::XS, t.accent_fg))
                .on_press(move |s: &mut App| s.with_editor(|e, db| {
                    e.select(Some(pick.clone()));
                    e.set_right(db, RightTab::Comments);
                })),
        );
    }
    if let Some(h) = &ed.hovered
        && ed.selected.as_ref() != Some(h)
        && let Some([x, y, w, hh]) = rect_of(h)
    {
        layer = layer.child(el().absolute(x, y).size(w.max(1.0), hh.max(1.0)).border(1.0, t.selection.alpha(0.6)));
    }
    if let Some(sel) = &ed.selected
        && ed.canvas_text.is_none()
        && let Some([x, y, w, h]) = rect_of(sel)
    {
        let name = ed.doc.layer_name(sel);
        let size = if let Some(&i) = ed.layout.by_node.get(sel) {
            let r = ed.layout.boxes[i].rect;
            format!("{} × {}", r[2].round(), r[3].round())
        } else {
            String::new()
        };
        let outline = el().absolute(x, y).size(w.max(1.0), h.max(1.0)).border(1.5, t.selection).live_offset(&ed.drag_screen);
        layer = layer.child(outline);
        // Edges first (thin strips), corners over them (the squares people grab).
        let edges: [([i8; 2], [f32; 4], Cursor); 4] = [
            ([0, -1], [x, y - 4.0, w, 8.0], Cursor::ResizeNs),
            ([0, 1], [x, y + h - 4.0, w, 8.0], Cursor::ResizeNs),
            ([-1, 0], [x - 4.0, y, 8.0, h], Cursor::ResizeEw),
            ([1, 0], [x + w - 4.0, y, 8.0, h], Cursor::ResizeEw),
        ];
        for (handle, [hx, hy, hw, hh], cursor) in edges {
            layer = layer.child(
                el().key(format!("resize:{}{}", handle[0], handle[1])).absolute(hx, hy).size(hw.max(1.0), hh.max(1.0)).cursor(cursor)
                    .on_drag(move |s: &mut App, d: &mut Drag, tx: &mut Tx| s.resize_drag(handle, d, tx)),
            );
        }
        for (hx, hy) in [(-1i8, -1i8), (1, -1), (-1, 1), (1, 1)] {
            let cursor = if hx == hy { Cursor::ResizeNwse } else { Cursor::ResizeNesw };
            let cx = if hx < 0 { x } else { x + w };
            let cy = if hy < 0 { y } else { y + h };
            layer = layer.child(
                el().key(format!("resize:{hx}{hy}")).absolute(cx - 4.0, cy - 4.0).size(8.0, 8.0).radius(2.0).fill(Color::WHITE).border(1.5, t.selection).cursor(cursor)
                    .on_drag(move |s: &mut App, d: &mut Drag, tx: &mut Tx| s.resize_drag([hx, hy], d, tx)),
            );
        }
        layer = layer
            .child(label(name, ty::XS, t.selection).absolute(x, (y - 18.0).max(2.0)).live_offset(&ed.drag_screen))
            .child(el().absolute(x + w / 2.0 - 40.0, y + h + 6.0).w(80.0).center().child(
                el().px(6.0).py(2.0).radius(6.0).fill(t.selection).child(label(size, ty::MONO_XS, Color::WHITE)),
            ).live_offset(&ed.drag_screen));
    }
    layer
}

fn canvas(t: &Theme, ed: &Editor) -> El {
    let styled = ed.styled.clone();
    let layout = ed.layout.clone();
    let doc = ed.doc.clone();
    let selected = ed.selected.clone();
    let drag_live = ed.drag_live.clone();
    // A page's stage colour is the colour behind its frames: the whole canvas, not a box.
    let stage = ed
        .doc
        .stage_color(&ed.page)
        .and_then(sheet_css::color::parse_color)
        .map(|c| sheet_render::color(c.resolve(sheet_css::Rgba::BLACK)));
    let world = memo("world", (ed.version, selected.clone(), t.dark), move || {
        let paint = Paint { layout: &layout, styled: &styled, doc: &doc, media: &ed.shader_frames, images: &ed.images };
        let live = |id: &str| -> Option<El> {
            (selected.as_deref() == Some(id)).then(|| el().absolute(0.0, 0.0).live_offset(&drag_live))
        };
        paint.world(None, &live)
    });
    let world = el().key("camera").absolute(0.0, 0.0).live_offset(&ed.live_pan).live_scale(&ed.live_zoom).origin(0.0, 0.0).child(world);

    // Nothing on the canvas springs: the outlines, handles and labels are rebuilt at each
    // zoom step and must land with the content, not glide after it.
    el()
        .key("canvas")
        .motion(rune::Spring::NONE)
        .cursor(if ed.tool == Tool::Hand { if matches!(ed.gesture, Gesture::Panning { .. }) { Cursor::Grabbing } else { Cursor::Grab } } else { Cursor::Default })
        .grow(1.0)
        .h_full()
        .min_w(0.0)
        .fill(stage.unwrap_or(t.canvas))
        .clip_soft(0.0)
        .on_layout(|s: &mut App, r| {
            if let Some(e) = s.editor_mut() {
                e.viewport = r;
                if !e.fitted {
                    e.fit();
                }
            }
        })
        .on_wheel(|s: &mut App, e: WheelEvent, tx: &mut Tx| {
            let Some(ed) = s.editor_mut() else { return false };
            if e.mods.cmd || e.mods.ctrl {
                ed.zoom_about([e.x, e.y], (1.0 - e.dy / 200.0).clamp(0.5, 2.0));
            } else {
                // A pan only moves live values: nothing in the view reads the pan.
                ed.set_camera([ed.pan[0] - e.dx, ed.pan[1] - e.dy], ed.zoom);
                tx.live_only();
            }
            true
        })
        .on_secondary_press(|s: &mut App, p: rune::PointerPress, tx: &mut Tx| {
            if let Some(ed) = s.editor_mut() {
                let hit = ed.hit(ed.to_page([p.x - ed.viewport[0], p.y - ed.viewport[1]])).map(|h| ed.pick(&h));
                if hit.is_some() {
                    ed.select(hit);
                }
            }
            s.open_layer_menu(tx, p);
        })
        .on_magnify(|s: &mut App, e: MagnifyEvent, _tx| {
            let Some(ed) = s.editor_mut() else { return false };
            ed.zoom_about([e.x, e.y], 1.0 + e.delta);
            true
        })
        .on_pointer_move_local(|s: &mut App, p, tx: &mut Tx| {
            let Some(ed) = s.editor_mut() else { return };
            if !ed.gesture.is_idle() {
                return;
            }
            let hit = ed.hit(ed.to_page([p.x, p.y])).map(|h| ed.pick(&h));
            if hit == ed.hovered {
                tx.live_only();
            } else {
                ed.hovered = hit;
            }
        })
        .pointer_buttons([PointerButton::Primary, PointerButton::Middle])
        .on_drag(|s: &mut App, d: &mut Drag, tx: &mut Tx| s.canvas_drag(d, tx))
        .child(world)
        .child(overlay(t, ed))
}

/// What a canvas drag does, by phase.
pub fn canvas_drag(ed: &mut Editor, db: &sheet_db::Db, d: &Drag, tx: &mut Tx) {
    match d.phase {
        Phase::Down => {
            if tx.button() == PointerButton::Middle || ed.space_held || ed.tool == Tool::Hand {
                ed.gesture = Gesture::Panning { pan_at_press: ed.pan };
                return;
            }
            let p = ed.to_page([d.x, d.y]);
            ed.commit_canvas_text(db);
            let deepest = ed.hit(p);
            let hit = deepest.as_ref().map(|h| ed.pick(h));
            // A double click on text edits it in place: the text under the pointer, however
            // deep, not the layer one click deeper.
            if d.clicks >= 2
                && let Some(id) = &deepest
                && ed.begin_canvas_text(id)
            {
                let owner = ed.canvas_text.as_ref().map(|c| c.owner.clone());
                ed.select(owner);
                ed.gesture = Gesture::Inert;
                tx.focus("canvas-text", false);
                return;
            }
            ed.select(hit.clone());
            ed.gesture = match hit.as_deref().and_then(|id| ed.movable(id).map(|(l, t)| (id.to_owned(), l, t))) {
                Some((id, left, top)) => Gesture::Moving { id, left, top, moved: [0.0, 0.0] },
                None => Gesture::Inert,
            };
        }
        Phase::Move => match &mut ed.gesture {
            Gesture::Panning { pan_at_press } => {
                let p = *pan_at_press;
                ed.set_camera([p[0] + d.dx, p[1] + d.dy], ed.zoom);
                tx.live_only();
            }
            Gesture::Moving { moved, .. } => {
                *moved = [d.dx / ed.zoom, d.dy / ed.zoom];
                ed.drag_live.set(*moved);
                ed.drag_screen.set([d.dx, d.dy]);
                tx.live_only();
            }
            _ => {}
        },
        Phase::Up => {
            let gesture = std::mem::replace(&mut ed.gesture, Gesture::Idle);
            ed.drag_live.set([0.0, 0.0]);
            ed.drag_screen.set([0.0, 0.0]);
            if let Gesture::Moving { id, left, top, moved } = gesture
                && !d.cancelled()
                && (moved[0].abs() > 0.01 || moved[1].abs() > 0.01)
            {
                ed.commit_move(db, &id, (left + moved[0]).round(), (top + moved[1]).round());
            }
        }
    }
}

/// A menu item's shortcut hint, from an accelerator string such as `mod+c`.
trait Keys {
    fn keys(self, accel: &str) -> Self;
}

impl Keys for PopupItem {
    fn keys(self, accel: &str) -> Self {
        match accel.parse::<Shortcut>() {
            Ok(s) => self.key_equivalent(s),
            Err(_) => self,
        }
    }
}

#[cfg(test)]
mod tests {
    use rune::{PopupEntry, PopupMenu};

    fn ids(m: &PopupMenu, out: &mut Vec<String>) {
        for e in m.entries() {
            match e {
                PopupEntry::Item(i) => out.push(i.id().to_owned()),
                PopupEntry::Submenu { menu, .. } => ids(menu, out),
                _ => {}
            }
        }
    }

    /// Rune will not open a menu with a repeated id, which left the `#` tool doing nothing.
    #[test]
    fn frame_menu_ids_are_unique() {
        let mut all = Vec::new();
        ids(&super::frame_menu(), &mut all);
        let mut seen = std::collections::HashSet::new();
        let repeats: Vec<&String> = all.iter().filter(|id| !seen.insert(id.as_str())).collect();
        assert!(repeats.is_empty(), "repeated frame menu ids: {repeats:?}");
    }
}
