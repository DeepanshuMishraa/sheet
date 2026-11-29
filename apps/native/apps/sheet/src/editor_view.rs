//! The editor: top bar with pages, layers on the left, the canvas, the inspector on the right.

use rune::{Color, Cursor, Cx, Drag, El, MagnifyEvent, Phase, PointerButton, ScrollSpec, Tx, WheelEvent, col, el, memo, row, text_input};
use sheet_model::{Node, NodeId};

use crate::App;
use crate::editor::{Editor, Gesture, LeftTab, RightTab};
use sheet_render::Paint;
use crate::theme::{Theme, ty};
use crate::widgets::{chevron, field, field_input, ghost, ghost_icon, icon_button, label, primary, tool};

const LEFT: f32 = 248.0;
const RIGHT: f32 = 300.0;
const BAR: f32 = 44.0;

fn top_bar(t: &Theme, ed: &Editor) -> El {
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
            .key("design-title")
            .on_double_press(|s: &mut App| {
                if let Some(e) = s.editor_mut() {
                    e.name_edit = Some(rune::TextEdit::new(e.design.name.clone()));
                }
            }),
    };
    let mut pages = row().gap(2.0).items_center();
    for page in ed.doc.pages() {
        let on = page.id == ed.page;
        let id = page.id.clone();
        let key = format!("page/{}", page.id.as_deref().unwrap_or("main"));
        if let Some((editing, edit)) = &ed.page_edit
            && *editing == page.id
        {
            pages = pages.child(el().w(140.0).child(field_input(
                t,
                text_input(edit, ty::SM)
                    .key(format!("{key}/name"))
                    .w_full()
                    .color(t.ink)
                    .on_edit(|s: &mut App| s.editor_edit(|e| e.page_edit.as_mut().map(|(_, edit)| edit)))
                    .on_submit(|s: &mut App, _tx| s.with_editor(|e, db| e.rename_page(db))),
                &format!("{key}/name"),
            )));
            continue;
        }
        let rename_id = page.id.clone();
        let name = page.name.clone();
        pages = pages.child(
            ghost(t, &key, page.name.clone())
                .fill(if on { t.hover } else { Color::TRANSPARENT })
                .on_press(move |s: &mut App| {
                    if let Some(e) = s.editor_mut() {
                        e.set_page(id.clone());
                    }
                })
                .on_double_press(move |s: &mut App| {
                    if let Some(e) = s.editor_mut() {
                        e.page_edit = Some((rename_id.clone(), rune::TextEdit::new(name.clone())));
                    }
                }),
        );
    }
    pages = pages.child(icon_button(t, "page/new", "plus", "Add a page").on_press(|s: &mut App| s.with_editor(|e, db| e.add_page(db))));
    // Main and each open branch; the one being edited is filled.
    let mut branches = row().gap(2.0).items_center().px(3.0).py(3.0).radius(8.0).fill(t.well);
    let on_main = ed.branch.is_none();
    branches = branches.child(
        ghost(t, "branch:main", "Main").fill(if on_main { t.surface } else { Color::TRANSPARENT }).on_press(|s: &mut App| s.with_editor(|e, db| e.switch_branch(db, None))),
    );
    for b in &ed.branches {
        let on = ed.branch.as_ref().is_some_and(|x| x.id == b.id);
        let id = b.id.clone();
        let name = if b.status == sheet_db::branches::Status::Proposed { format!("{} · proposed", b.name) } else { b.name.clone() };
        branches = branches.child(
            ghost(t, &format!("branch:{}", b.id), name).fill(if on { t.surface } else { Color::TRANSPARENT }).on_press(move |s: &mut App| {
                let id = id.clone();
                s.with_editor(|e, db| e.switch_branch(db, Some(&id)));
            }),
        );
    }
    branches = branches.child(icon_button(t, "branch:new", "plus", "New branch").on_press(|s: &mut App| s.with_editor(|e, db| e.create_branch(db))));
    let branch_actions = if ed.branch.is_some() {
        row().gap(4.0)
            .child(ghost(t, "branch:close", "Close").on_press(|s: &mut App| s.with_editor(|e, db| e.close_branch(db))))
            .child(primary(t, "branch:apply", "Apply to Main").on_press(|s: &mut App| s.with_editor(|e, db| e.apply_branch(db))))
    } else {
        row()
    };
    let zoom = format!("{}%", (ed.zoom * 100.0).round() as i32);
    // One avatar per agent in this design, as the TS editor shows them.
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
                .child(label(initial, ty::XS, Color::WHITE)),
        );
    }
    row()
        .w_full()
        .h(BAR)
        .px(12.0)
        .gap(8.0)
        .items_center()
        .fill(t.background)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
        .window_drag()
        .child(el().w(64.0))
        .child(ghost_icon(t, "back", "back", "Files").on_press(|s: &mut App| s.close_editor()))
        .child(name)
        .child(el().w(8.0))
        .child(pages)
        .child(el().grow(1.0))
        .child(branches)
        .child(branch_actions)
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
                    e.status = Some("Hand-off link copied. It expires in seven days.".into());
                }
                Err(err) => e.status = Some(format!("No hand-off link was made: {err}.")),
            }
        }))
        .child(icon_button(t, "open-settings", "settings", "Settings").on_press(|s: &mut App| s.open_settings()))
        .child(icon_button(t, "undo", "undo", "Undo  ⌘Z").on_press(|s: &mut App| s.with_editor(|e, db| e.undo(db))))
        .child(icon_button(t, "redo", "redo", "Redo  ⇧⌘Z").on_press(|s: &mut App| s.with_editor(|e, db| e.redo(db))))
        .child(ghost(t, "fit", zoom).on_press(|s: &mut App| {
            if let Some(e) = s.editor_mut() {
                e.fit();
            }
        }))
        .child(primary(t, "frame", "Frame").help("Pick a frame size").on_press(|s: &mut App| {
            if let Some(e) = s.editor_mut() {
                let next = if e.left == LeftTab::Frames { LeftTab::Layers } else { LeftTab::Frames };
                e.set_left(next);
            }
        }))
}

const LAYER_ROW: f32 = 28.0;

/// The zone of a row a pointer `y` points into its height falls in.
fn drop_zone(frac: f32, can_nest: bool) -> sheet_model::pages::DropZone {
    use sheet_model::pages::DropZone;
    if !can_nest {
        return if frac < 0.5 { DropZone::Before } else { DropZone::After };
    }
    if frac < 0.25 { DropZone::Before } else if frac > 0.75 { DropZone::After } else { DropZone::Inside }
}

fn layer_row(t: &Theme, ed: &Editor, index: &sheet_model::Index, row_at: usize, id: &NodeId, depth: usize) -> El {
    let Some(node) = ed.doc.nodes.get(id) else { return el() };
    let kids = index.children(id);
    let element_kids = kids.iter().filter(|k| matches!(ed.doc.nodes.get(*k), Some(Node::Element(_)))).count();
    let has_kids = !(element_kids == 0 && kids.len() <= 1);
    let open = !ed.collapsed.contains(id);
    let selected = ed.selected.as_ref() == Some(id);
    let glyph = match node {
        Node::Text(_) => "type",
        Node::Element(e) => match e.tag.as_str() {
            "svg" | "path" | "rect" | "circle" => "shapes",
            "img" => "image",
            "span" | "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "label" | "strong" | "em" | "a" => "type",
            "button" => "toggle",
            _ if depth == 0 => "hash",
            _ => "app-window",
        },
    };
    let caret_id = id.clone();
    let caret = if !has_kids {
        el().w(14.0)
    } else {
        el().w(14.0).h(20.0).center().child(chevron(open, t.muted_fg)).on_press(move |s: &mut App| {
            if let Some(e) = s.editor_mut()
                && !e.collapsed.remove(&caret_id)
            {
                e.collapsed.insert(caret_id.clone());
            }
        })
    };
    use sheet_model::pages::DropZone;
    let drop = match ed.layer_drop {
        Some(Some((i, z))) if i == row_at => Some(z),
        _ => None,
    };
    let edge = |z: DropZone| if drop == Some(z) { 2.0 } else { 0.0 };
    let drag_id = id.clone();
    row()
        .key(format!("layer/{id}"))
        .w_full()
        .h(LAYER_ROW)
        .pl(8.0 + depth as f32 * 14.0)
        .pr(8.0)
        .gap(6.0)
        .items_center()
        .radius(6.0)
        .fill(if drop == Some(DropZone::Inside) { t.accent.alpha(0.22) } else if selected { t.accent.alpha(if t.dark { 0.16 } else { 0.08 }) } else { Color::TRANSPARENT })
        .border_sides([edge(DropZone::Before), 0.0, edge(DropZone::After), 0.0], t.accent)
        .hover(t.hover)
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
                    let rows = e.layer_rows();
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
                    let rows = e.layer_rows();
                    let target = drop.and_then(|(i, z)| rows.get(i).map(|(t, _)| (t.clone(), z)));
                    s.with_editor(|e, db| e.move_layer(db, &id, target.as_ref().map(|(t, z)| (t.as_str(), *z))));
                }
            }
        })
        .child(caret)
        .child(el().w(14.0).center().child(crate::icons::icon(glyph, 14.0, t.muted_fg)))
        .child(label(ed.doc.layer_name(id), ty::SM, t.ink).truncate().grow(1.0).min_w(0.0))
}

fn layers(t: &Theme, ed: &Editor) -> El {
    let index = ed.doc.index();
    let rows: Vec<El> = ed.layer_rows().iter().enumerate().map(|(i, (id, depth))| layer_row(t, ed, &index, i, id, *depth)).collect();
    let list = if rows.is_empty() {
        col().w_full().px(12.0).py(4.0).child(
            col().w_full().padding(16.0).radius(12.0).border(1.0, t.line).border_dash(4.0, 3.0).items_center().gap(10.0)
                .child(label("This page is empty.", ty::SM, t.muted_fg))
                .child(ghost(t, "empty/frame", "Add a frame").fill(t.surface_2).on_press(|s: &mut App| s.with_editor(|e, db| e.add_frame(db, 1440.0, 900.0, "Desktop")))),
        )
    } else {
        let top_level = matches!(ed.layer_drop, Some(None));
        col().w_full().px(4.0).children(rows).child(el().w_full().h(2.0).fill(if top_level { t.accent } else { Color::TRANSPARENT }))
    };
    col().w_full().grow(1.0).min_h(0.0)
        .child(col().key("layers").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(list))
        .child(components(t, ed))
}

/// Components under the layers: make one from the selection, insert an instance.
fn components(t: &Theme, ed: &Editor) -> El {
    let mut list = col().w_full().gap(2.0).px(8.0).pb(10.0);
    if ed.doc.components.is_empty() {
        list = list.child(label("Select an element, then + to make it a component.", ty::XS, t.muted_fg).wrap().w_full().px(4.0));
    }
    for c in ed.doc.components.values() {
        let id = c.id.clone();
        let uses = ed.doc.instances.values().filter(|i| i.component_id == c.id).count();
        list = list.child(
            row().key(format!("component/{}", c.id)).w_full().h(28.0).px(8.0).gap(6.0).items_center().radius(6.0).hover(t.hover).focusable(true)
                .help("Insert an instance")
                .child(crate::icons::icon("component", 14.0, t.ink))
                .child(label(c.name.clone(), ty::SM, t.ink).truncate().grow(1.0).min_w(0.0))
                .child(label(format!("{uses}"), ty::XS, t.muted_fg))
                .on_press(move |s: &mut App| s.with_editor(|e, db| e.insert_instance(db, &id))),
        );
    }
    col().w_full().max_h(220.0).border_sides([1.0, 0.0, 0.0, 0.0], t.line)
        .child(row().w_full().px(12.0).py(6.0).items_center()
            .child(label("Components", ty::LABEL, t.muted_fg).grow(1.0))
            .child(icon_button(t, "component/new", "plus", "Make a component from the selection").on_press(|s: &mut App| s.with_editor(|e, db| e.define_component(db)))))
        .child(col().key("components").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(list))
}

fn left_tabs(t: &Theme, ed: &Editor) -> El {
    let mut tabs = row().w_full().gap(0.0).px(6.0).py(8.0).border_sides([0.0, 0.0, 1.0, 0.0], t.line);
    for (tab, name) in [(LeftTab::Layers, "Layers"), (LeftTab::Assets, "Assets"), (LeftTab::Icons, "Icons"), (LeftTab::Shaders, "Shaders")] {
        tabs = tabs.child(ghost(t, &format!("left/{name}"), name).fill(if ed.left == tab { t.hover } else { Color::TRANSPARENT }).on_press(move |s: &mut App| {
            s.with_editor(|e, db| {
                if tab == LeftTab::Assets {
                    e.refresh_assets(db);
                }
                e.set_left(tab);
            });
        }));
    }
    tabs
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

/// The Frame tool: every size by group, folded until opened. A press adds the frame and goes
/// back to the layers.
fn frames(t: &Theme, ed: &Editor) -> El {
    let mut list = col().w_full().gap(2.0).px(6.0).py(6.0);
    for g in sheet_model::frames::FRAME_PRESET_GROUPS {
        let open = ed.preset_groups_open.contains(g.id);
        let gid = g.id;
        list = list.child(
            row().key(format!("presets/{}", g.id)).w_full().h(28.0).px(6.0).gap(6.0).items_center().radius(6.0).hover(t.hover)
                .on_press(move |s: &mut App| {
                    if let Some(e) = s.editor_mut()
                        && !e.preset_groups_open.remove(gid)
                    {
                        e.preset_groups_open.insert(gid);
                    }
                })
                .child(chevron(open, t.muted_fg))
                .child(label(g.label, ty::SM, t.ink)),
        );
        if open {
            for p in g.presets {
                let p = *p;
                list = list.child(
                    row().key(format!("preset/{}/{}", g.id, p.name)).w_full().h(26.0).pl(26.0).pr(8.0).items_center().radius(6.0).hover(t.hover)
                        .on_press(move |s: &mut App| {
                            s.with_editor(|e, db| {
                                e.add_frame(db, p.width as f32, p.height as f32, p.name);
                                e.set_left(LeftTab::Layers);
                            })
                        })
                        .child(label(p.name, ty::SM, t.ink).truncate().grow(1.0).min_w(0.0))
                        .child(label(format!("{}×{}", p.width, p.height), ty::XS, t.muted_fg)),
                );
            }
        }
    }
    col().w_full().grow(1.0).min_h(0.0).child(col().key("frames").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(list))
}

fn left_panel(t: &Theme, ed: &Editor) -> El {
    let body = match ed.left {
        LeftTab::Layers => layers(t, ed),
        LeftTab::Assets => assets(t, ed),
        LeftTab::Icons => icons(t, ed),
        LeftTab::Shaders => shaders(t, ed),
        LeftTab::Frames => frames(t, ed),
    };
    col().w(LEFT).h_full().fill(t.surface).border_sides([0.0, 1.0, 0.0, 0.0], t.line).child(left_tabs(t, ed)).child(body)
}

fn inspector(t: &Theme, ed: &Editor) -> El {
    let mut body = col().w_full().gap(6.0).px(12.0).pb(16.0);
    match &ed.selected {
        None => {
            body = body.child(label("Select a layer to see its properties.", ty::SM, t.muted_fg).wrap().w_full());
            body = body.child(el().h(6.0)).child(label("Page colour", ty::LABEL, t.ink)).child(field_input(
                t,
                text_input(&ed.stage_edit, ty::MONO_SM)
                    .key("page/stage")
                    .w_full()
                    .color(t.ink)
                    .on_edit(|s: &mut App| s.editor_edit(|e| Some(&mut e.stage_edit)))
                    .on_submit(|s: &mut App, _| s.with_editor(|e, db| e.commit_stage(db))),
                "page/stage",
            ));
            body = body.child(label("The colour behind this page's frames. Empty for none.", ty::XS, t.muted_fg).wrap().w_full());
            body = body.child(el().h(12.0)).child(label(format!("{} layers on this design", ed.doc.node_count()), ty::XS, t.muted_fg));
        }
        Some(id) => {
            let tag = match ed.doc.nodes.get(id) {
                Some(Node::Element(e)) => format!("<{}>", e.tag),
                Some(Node::Text(_)) => "Text".into(),
                None => String::new(),
            };
            body = body.child(row().w_full().items_center().gap(8.0).child(label(ed.doc.layer_name(id), ty::MEDIUM, t.ink).truncate().grow(1.0).min_w(0.0)).child(label(tag, ty::XS, t.muted_fg)));
            if let Some(&i) = ed.layout.by_node.get(id) {
                let [x, y, w, h] = ed.layout.boxes[i].rect;
                let cell = |k: &str, v: f32| col().grow(1.0).gap(2.0).child(label(k, ty::XS, t.muted_fg)).child(label(format!("{}", (v * 10.0).round() / 10.0), ty::MONO_SM, t.ink));
                body = body.child(row().w_full().gap(8.0).pt(6.0).child(cell("X", x)).child(cell("Y", y)).child(cell("W", w)).child(cell("H", h)));
            }
            if let Some((inst, name, overridden)) = ed.selected_instance() {
                let is_root = inst.root_id == *id;
                let mut card = col().w_full().gap(6.0).mt(6.0).padding(10.0).radius(8.0).fill(t.well)
                    .child(row().gap(6.0).items_center().child(crate::icons::icon("component", 14.0, t.ink)).child(label(format!("Instance of {name}"), ty::SM, t.ink)))
                    .child(label(if overridden { "This layer overrides the component." } else if is_root { "Edits here override this instance only." } else { "Follows the component. Edits override it here." }, ty::XS, t.muted_fg).wrap().w_full());
                let mut actions = row().gap(4.0);
                if overridden {
                    actions = actions.child(ghost(t, "instance/clear", "Clear override").on_press(|s: &mut App| s.with_editor(|e, db| e.clear_override(db))));
                }
                if is_root {
                    actions = actions.child(ghost(t, "instance/delete", "Delete instance").on_press(|s: &mut App| s.with_editor(|e, db| e.delete_selected(db))));
                }
                card = card.child(actions);
                body = body.child(card);
            }
            if let Some(edit) = &ed.text_edit {
                body = body.child(el().h(6.0)).child(label("Text", ty::LABEL, t.ink)).child(field_input(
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
            if matches!(ed.doc.nodes.get(id), Some(Node::Element(_))) {
                body = body.child(el().h(6.0)).child(label("Styles", ty::LABEL, t.ink));
                for (k, f) in ed.fields.iter().enumerate() {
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
                    body = body.child(
                        row().w_full().gap(8.0).items_center()
                            .child(label(f.name.clone(), ty::MONO_XS, t.muted_fg).w(96.0).truncate())
                            .child(el().grow(1.0).min_w(0.0).child(field_input(t, input, &format!("prop/{}", f.name)))),
                    );
                }
                body = body.child(el().h(4.0)).child(field(t, "prop/new", &ed.new_prop, ty::MONO_SM, |s: &mut App| s.editor_edit(|e| Some(&mut e.new_prop))).on_key(|s: &mut App, k, _| {
                    if k.key == rune::Key::Enter {
                        s.with_editor(|e, db| e.commit_new_prop(db));
                        true
                    } else {
                        false
                    }
                }));
                body = body.child(label("Add a property as name: value, then Return.", ty::XS, t.muted_fg));
            }
        }
    }
    let content = match ed.right {
        RightTab::Design => col().w_full().grow(1.0).min_h(0.0).pt(8.0).child(col().key("inspector").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(body)),
        RightTab::Comments => crate::panels::comments(t, ed),
        RightTab::History => crate::panels::history(t, ed),
        RightTab::Export => crate::panels::export(t, ed),
    };
    col()
        .w(RIGHT)
        .h_full()
        .fill(t.surface)
        .border_sides([0.0, 0.0, 0.0, 1.0], t.line)
        .child(crate::panels::tabs(t, ed))
        .child(content)
}

/// The colour behind a page's frames, for fields drawn over the canvas.
fn stage_behind(t: &Theme, ed: &Editor) -> Color {
    ed.doc.stage_color(&ed.page).and_then(sheet_css::color::parse_color).map(|c| sheet_render::color(c.resolve(sheet_css::Rgba::BLACK))).unwrap_or(t.surface)
}

/// Selection and hover outlines, drawn in screen space over the canvas.
fn overlay(t: &Theme, ed: &Editor) -> El {
    let mut layer = el().key("overlay").absolute(0.0, 0.0).w_full().h_full();
    let rect_of = |id: &str| {
        let &i = ed.layout.by_node.get(id)?;
        let [x, y, w, h] = ed.layout.boxes[i].rect;
        Some([x * ed.zoom + ed.pan[0], y * ed.zoom + ed.pan[1], w * ed.zoom, h * ed.zoom])
    };
    // Each top-level frame's name above it, as the editor labels frames.
    let index = ed.doc.index();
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
            let (sx, sy) = (x * ed.zoom + ed.pan[0], y * ed.zoom + ed.pan[1]);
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

    el()
        .key("canvas")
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
        .on_wheel(|s: &mut App, e: WheelEvent, _tx| {
            let Some(ed) = s.editor_mut() else { return false };
            if e.mods.cmd || e.mods.ctrl {
                ed.zoom_about([e.x, e.y], (1.0 - e.dy / 200.0).clamp(0.5, 2.0));
            } else {
                ed.set_camera([ed.pan[0] - e.dx, ed.pan[1] - e.dy], ed.zoom);
            }
            true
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

pub fn view(s: &App, ed: &Editor, cx: &mut Cx<App>) -> El {
    let t = &s.theme(cx);
    let mut tools = col().key("tools").absolute(12.0, 12.0).padding(4.0).gap(2.0).radius(12.0).fill(t.surface).border(1.0, t.line.alpha(0.8));
    tools = tools
        .child(tool(t, "tool/select", "pointer", true).help("Select"))
        .child(tool(t, "tool/frame", "hash", false).help("Add an iPhone frame").on_press(|s: &mut App| s.with_editor(|e, db| e.add_frame(db, 390.0, 844.0, "iPhone"))))
        .child(tool(t, "tool/fit", "maximize", false).help("Fit to screen").on_press(|s: &mut App| {
            if let Some(e) = s.editor_mut() {
                e.fit();
            }
        }));
    let mut center = el().grow(1.0).h_full().min_w(0.0).child(canvas(t, ed)).child(tools);
    if let Some(msg) = &ed.status {
        center = center.child(
            row().key("status").absolute(12.0, 12.0).max_w(520.0).px(12.0).py(8.0).radius(12.0).fill(t.surface).border(1.0, t.destructive.alpha(0.4)).gap(8.0).items_center()
                .child(label(msg.clone(), ty::SM, t.destructive).wrap().grow(1.0).min_w(0.0))
                .child(ghost(t, "status/close", "Dismiss").on_press(|s: &mut App| {
                    if let Some(e) = s.editor_mut() {
                        e.status = None;
                    }
                })),
        );
    }
    if let Some(r) = crate::panels::review(t, ed) {
        center = center.child(r);
    }
    let center = center.child(el());
    col()
        .w_full()
        .h_full()
        .fill(t.background)
        .child(top_bar(t, ed))
        .child(row().w_full().grow(1.0).min_h(0.0).child(left_panel(t, ed)).child(center).child(inspector(t, ed)))
}

/// What a canvas drag does, by phase.
pub fn canvas_drag(ed: &mut Editor, db: &sheet_db::Db, d: &Drag, tx: &mut Tx) {
    match d.phase {
        Phase::Down => {
            if tx.button() == PointerButton::Middle || ed.space_held {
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
