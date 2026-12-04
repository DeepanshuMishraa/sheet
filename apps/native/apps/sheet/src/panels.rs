//! The right panel's other tabs: comments pinned to layers, saved versions, and export.

use rune::{Color, El, ScrollSpec, col, el, row, text_input};

use crate::App;
use crate::editor::{Editor, ExportFormat};
use crate::theme::{Theme, ty};
use crate::icons::icon;
use crate::widgets::{field_input, ghost, label, primary};

pub fn ago(ms: i64) -> String {
    let secs = ((sheet_db::now_ms() - ms) / 1000).max(0);
    match secs {
        0..=59 => "just now".into(),
        60..=3599 => format!("{}m ago", secs / 60),
        3600..=86_399 => format!("{}h ago", secs / 3600),
        _ => format!("{}d ago", secs / 86_400),
    }
}

fn card(t: &Theme) -> El {
    col().w_full().gap(6.0).padding(10.0).radius(8.0).fill(t.well)
}

pub fn comments(t: &Theme, ed: &Editor) -> El {
    let mut body = col().w_full().gap(8.0).px(12.0).py(10.0);
    match &ed.selected {
        Some(id) => {
            let input = text_input(&ed.comment_draft, ty::SM)
                .key("comment-draft")
                .w_full()
                .color(t.ink)
                .placeholder(format!("Comment on {}", ed.doc.layer_name(id)), t.muted_fg)
                .on_edit(|s: &mut App| s.editor_edit(|e| Some(&mut e.comment_draft)))
                .on_submit(|s: &mut App, _| s.with_editor(|e, db| e.add_comment(db)));
            body = body.child(field_input(t, input, "comment-draft")).child(primary(t, "comment/add", "Comment").on_press(|s: &mut App| s.with_editor(|e, db| e.add_comment(db))));
        }
        None => body = body.child(label("Select a layer to comment on it. Agents read open comments with listComments.", ty::XS, t.muted_fg).wrap().w_full()),
    }
    let resolved = ed.comments.iter().filter(|c| c.resolved_at.is_some()).count();
    body = body.child(
        row().w_full().items_center().pt(4.0)
            .child(label(if ed.show_resolved { "Resolved" } else { "Open" }, ty::LABEL, t.muted_fg).grow(1.0))
            .child(ghost(t, "comments/toggle", if ed.show_resolved { "Show open".to_owned() } else { format!("Resolved {resolved}") }).on_press(|s: &mut App| {
                if let Some(e) = s.editor_mut() {
                    e.show_resolved = !e.show_resolved;
                }
            })),
    );
    let shown: Vec<&sheet_db::Comment> = ed.comments.iter().filter(|c| c.resolved_at.is_some() == ed.show_resolved).collect();
    if shown.is_empty() {
        body = body.child(label(if ed.show_resolved { "Nothing resolved yet." } else { "No open comments." }, ty::XS, t.muted_fg));
    }
    for c in shown.into_iter().rev() {
        let exists = ed.doc.nodes.contains_key(&c.node_id);
        let (pick, res, del, id) = (c.node_id.clone(), c.id.clone(), c.id.clone(), c.id.clone());
        let resolved_now = c.resolved_at.is_some();
        let who = if c.author == "user" { "You".to_owned() } else { c.author.clone() };
        body = body.child(
            card(t).key(format!("comment/{id}"))
                .child(row().w_full().gap(6.0).items_center()
                    .child(label(format!("{} · {}", c.node_label, ago(c.created_at)), ty::XS, if exists { t.accent } else { t.muted_fg }).truncate().grow(1.0).min_w(0.0)))
                .child(label(c.body.clone(), ty::SM, t.ink).wrap().w_full())
                .child(row().gap(4.0).items_center()
                    .child(label(who, ty::XS, t.muted_fg).grow(1.0))
                    .child(ghost(t, &format!("comment/resolve/{id}"), if resolved_now { "Reopen" } else { "Resolve" }).on_press(move |s: &mut App| s.with_editor(|e, db| e.resolve_comment(db, &res, !resolved_now))))
                    .child(ghost(t, &format!("comment/delete/{id}"), "Delete").on_press(move |s: &mut App| s.with_editor(|e, db| e.delete_comment(db, &del)))))
                .on_press(move |s: &mut App| {
                    if let Some(e) = s.editor_mut()
                        && e.doc.nodes.contains_key(&pick)
                    {
                        e.select(Some(pick.clone()));
                    }
                }),
        );
    }
    col().key("comments").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(body)
}

pub fn history(t: &Theme, ed: &Editor) -> El {
    let input = text_input(&ed.version_name, ty::SM)
        .key("version-name")
        .w_full()
        .color(t.ink)
        .placeholder("Commit message", t.muted_fg)
        .on_edit(|s: &mut App| s.editor_edit(|e| Some(&mut e.version_name)))
        .on_submit(|s: &mut App, _| s.with_editor(|e, db| e.save_version(db)));
    let target = ed.target_name();
    let mut body = col().w_full().gap(8.0).px(12.0).py(10.0)
        .child(row().w_full().gap(6.0).items_center()
            .child(icon("branch", 13.0, t.muted_fg))
            .child(label(target.clone(), ty::MEDIUM, t.ink).truncate().grow(1.0).min_w(0.0))
            .child(label(format!("{} commits", ed.versions.len()), ty::XS, t.muted_fg)))
        .child(field_input(t, input, "version-name"))
        .child(if ed.dirty {
            primary(t, "version/save", format!("Commit to {target}")).on_press(|s: &mut App| s.with_editor(|e, db| e.save_version(db)))
        } else {
            row().key("version/save").h(28.0).px(12.0).radius(8.0).items_center().justify_center().fill(t.well).child(label("No changes to commit", ty::MEDIUM, t.muted_fg.alpha(0.7)))
        });
    if ed.versions.is_empty() {
        let hint = if ed.branch.is_some() { "No commits on this branch yet. Commit to keep a point you can check out again." } else { "No commits yet. Commit to keep a point you can check out again; applying a branch commits too." };
        body = body.child(label(hint, ty::XS, t.muted_fg).wrap().w_full());
    }
    // A timeline: a dot per commit on a rail, newest at the top.
    let last = ed.versions.len().saturating_sub(1);
    for (k, v) in ed.versions.iter().enumerate() {
        let id = v.id.clone();
        let confirming = ed.confirm_restore.as_deref() == Some(v.id.as_str());
        let rail = col().w(14.0).h_full().items_center()
            .child(el().w(1.5).h(10.0).fill(if k == 0 { Color::TRANSPARENT } else { t.line }))
            .child(el().size(9.0, 9.0).radius(5.0).fill(if k == 0 { t.accent } else { t.surface }).border(1.5, if k == 0 { t.accent } else { t.muted_fg.alpha(0.6) }))
            .child(el().w(1.5).grow(1.0).fill(if k == last { Color::TRANSPARENT } else { t.line }));
        let entry = col().grow(1.0).min_w(0.0).gap(4.0).py(6.0)
            .child(row().w_full().items_center().gap(6.0)
                .child(label(v.message.clone(), ty::SM, t.ink).truncate().grow(1.0).min_w(0.0))
                .child(label(ago(v.created_at), ty::XS, t.muted_fg)))
            .child(row().w_full().items_center().gap(8.0)
                .child(label(format!("+{}", v.added), ty::MONO_XS, t.success))
                .child(label(format!("−{}", v.removed), ty::MONO_XS, t.destructive))
                .child(label(format!("~{}", v.changed), ty::MONO_XS, t.muted_fg))
                .child(el().grow(1.0))
                .child(ghost(t, &format!("version/restore/{}", v.id), if confirming { "Check out now?" } else { "Check out" })
                    .help("Put the design back as it was at this commit. Commit first to keep what is there now.")
                    .fill(if confirming { t.destructive.alpha(0.15) } else { Color::TRANSPARENT })
                    .on_press(move |s: &mut App| s.with_editor(|e, db| e.restore_version(db, &id)))));
        body = body.child(row().key(format!("version/{}", v.id)).w_full().gap(8.0).child(rail).child(entry));
    }
    col().key("history").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(body)
}

fn chip(t: &Theme, key: &str, text: &str, on: bool) -> El {
    ghost(t, key, text).fill(if on { t.surface_2 } else { Color::TRANSPARENT }).border(1.0, if on { t.line } else { Color::TRANSPARENT })
}

pub fn export(t: &Theme, ed: &Editor) -> El {
    let mut formats = row().gap(4.0).flex_wrap();
    for f in ExportFormat::ALL {
        formats = formats.child(chip(t, &format!("export/format/{}", f.ext()), &f.ext().to_uppercase(), ed.export_format == f).on_press(move |s: &mut App| {
            if let Some(e) = s.editor_mut() {
                e.export_format = f;
            }
        }));
    }
    let image = matches!(ed.export_format, ExportFormat::Png | ExportFormat::Jpg);
    let code = matches!(ed.export_format, ExportFormat::Tsx | ExportFormat::Jsx);
    let mut body = col().w_full().gap(10.0).px(12.0).py(10.0).child(label("Format", ty::LABEL, t.muted_fg)).child(formats);
    if matches!(ed.export_format, ExportFormat::Html | ExportFormat::Tsx | ExportFormat::Jsx) {
        let styling = row()
            .gap(4.0)
            .child(chip(t, "export/css", "CSS", !ed.export_tailwind).on_press(|s: &mut App| {
                if let Some(e) = s.editor_mut() {
                    e.export_tailwind = false;
                }
            }))
            .child(chip(t, "export/tailwind", "Tailwind", ed.export_tailwind).on_press(|s: &mut App| {
                if let Some(e) = s.editor_mut() {
                    e.export_tailwind = true;
                }
            }));
        body = body.child(label("Styling", ty::LABEL, t.muted_fg)).child(styling);
    }
    if image || code {
        let mut scales = row().gap(4.0);
        for k in [1.0f32, 2.0] {
            scales = scales.child(chip(t, &format!("export/scale/{k}"), &format!("{k}×"), ed.export_scale == k).on_press(move |s: &mut App| {
                if let Some(e) = s.editor_mut() {
                    e.export_scale = k;
                }
            }));
        }
        let what = row().gap(4.0)
            .child(chip(t, "export/page", "Page", !ed.export_selection).on_press(|s: &mut App| {
                if let Some(e) = s.editor_mut() {
                    e.export_selection = false;
                }
            }))
            .child(chip(t, "export/selection", "Selection", ed.export_selection).on_press(|s: &mut App| {
                if let Some(e) = s.editor_mut() {
                    e.export_selection = true;
                }
            }));
        if image {
            body = body.child(label("Scale", ty::LABEL, t.muted_fg)).child(scales);
        }
        body = body.child(label("What", ty::LABEL, t.muted_fg)).child(what);
        if code {
            body = body.child(label("A React module: components become function components with their props (typed in TSX). Open it again with ⌘V or an agent's writeCode.", ty::XS, t.muted_fg).wrap().w_full());
        }
    } else {
        body = body.child(label(if ed.export_format == ExportFormat::Html { "One self-contained page: every node and all CSS in one file. Shaders keep their box but are not drawn." } else { "The authored web document, as agents and the TS app read it." }, ty::XS, t.muted_fg).wrap().w_full());
    }
    let save = primary(t, "export/save", "Export…").on_press_tx(|s: &mut App, tx: &mut rune::Tx| {
        let Some(e) = s.editor_mut() else { return };
        let (bytes, name) = match e.export_file() {
            Ok(f) => f,
            Err(err) => {
                e.status = Some(format!("The export could not be made ({err}). The design is unchanged."));
                return;
            }
        };
        let options = rune::FileDialogOptions { title: "Export".into(), file_name: Some(name), ..Default::default() };
        tx.save_file(options, move |s: &mut App, result, _| {
            let message = match result {
                Ok(Some(path)) => std::fs::write(&path, &bytes).err().map(|err| format!("Could not write {} ({err}).", path.display())),
                Ok(None) => None,
                Err(err) => Some(format!("The save dialog could not open ({err}).")),
            };
            if let Some(e) = s.editor_mut() {
                e.status = message;
            }
        });
    });
    let open = ghost(t, "export/open", "Open code…").on_press_tx(|_: &mut App, tx: &mut rune::Tx| {
        let options = rune::FileDialogOptions { title: "Open HTML, JSX or TSX".into(), ..Default::default() }.filter("Code", &["html", "htm", "jsx", "tsx"]);
        tx.open_files(options, |s: &mut App, result, _| match result {
            Ok(Some(paths)) => s.with_editor(|e, db| e.open_code(db, &paths)),
            Ok(None) => {}
            Err(err) => {
                if let Some(e) = s.editor_mut() {
                    e.status = Some(format!("The file dialog could not open ({err}). Nothing was opened."));
                }
            }
        });
    });
    let mut actions = row().gap(6.0).flex_wrap().child(save).child(open);
    if ed.export_format == ExportFormat::Png {
        actions = actions.child(ghost(t, "export/copy", "Copy PNG").on_press_tx(|s: &mut App, tx: &mut rune::Tx| {
            let Some(e) = s.editor_mut() else { return };
            match e.export_file().ok().and_then(|(bytes, _)| rune::ClipboardImage::from_png(bytes)) {
                Some(img) => tx.copy_rich(rune::ClipboardContent::default().with_image(img)),
                None => e.status = Some("The image could not be copied (too large for the clipboard, or it could not render). Try 1× or Export….".into()),
            }
        }));
    }
    body = body.child(actions);
    col().key("export").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(body)
}

fn short_value(v: Option<&serde_json::Value>) -> String {
    match v {
        None | Some(serde_json::Value::Null) => "removed".into(),
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(other) => {
            let t = other.to_string();
            if t.chars().count() > 80 { format!("{}…", t.chars().take(79).collect::<String>()) } else { t }
        }
    }
}

/// The branch review: one row per conflict, Main's value against the branch's, a side each.
pub fn review(t: &Theme, ed: &Editor) -> Option<El> {
    use sheet_model::merge::Side;
    let r = ed.review.as_ref()?;
    let open = r.comparison.unresolved.iter().filter(|id| !r.picks.contains_key(*id)).count();
    let mut list = col().w_full().gap(8.0);
    for c in r.comparison.conflicts.iter().filter(|c| r.comparison.unresolved.contains(&c.id)) {
        let picked = r.picks.get(&c.id).copied();
        let what = if ed.doc.nodes.contains_key(&c.target_id) { ed.doc.layer_name(&c.target_id) } else { c.target_id.clone() };
        let side = |key: &str, name: &str, value: String, s: Side| {
            let id = c.id.clone();
            col().key(format!("review/{key}/{}", c.id)).grow(1.0).min_w(0.0).gap(4.0).padding(8.0).radius(6.0).focusable(true)
                .fill(if picked == Some(s) { t.accent.alpha(0.14) } else { t.surface })
                .border(1.0, if picked == Some(s) { t.accent } else { t.line })
                .child(label(name, ty::XS, t.muted_fg))
                .child(label(value, ty::SM, t.ink).wrap().w_full())
                .on_press(move |a: &mut App| {
                    if let Some(e) = a.editor_mut() {
                        e.pick_side(Some(&id), s);
                    }
                })
        };
        list = list.child(
            card(t)
                .child(label(format!("{what} · {}", c.path), ty::XS, t.muted_fg).truncate().w_full())
                .child(row().w_full().gap(6.0)
                    .child(side("main", "Main", short_value(c.main.as_ref()), Side::Main))
                    .child(side("branch", "This branch", short_value(c.draft.as_ref()), Side::Branch))),
        );
    }
    let apply = if open == 0 {
        primary(t, "review/apply", "Apply to Main").on_press(|a: &mut App| a.with_editor(|e, db| e.apply_branch(db)))
    } else {
        ghost(t, "review/apply", format!("{open} left to pick"))
    };
    let summary = &r.comparison.summary;
    Some(
        el().key("review").absolute(0.0, 0.0).w_full().h_full().fill(Color::BLACK.alpha(0.3)).center().child(
            col().w(640.0).max_h(620.0).radius(12.0).fill(t.background).border(1.0, t.line).padding(20.0).gap(12.0)
                .child(label(format!("Apply \"{}\" to Main", r.comparison.draft.name), ty::TITLE, t.ink))
                .child(label(format!("+{} −{} ~{}. Main and this branch both changed the same things in {} places; pick which to keep.", summary.added, summary.removed, summary.changed, r.comparison.unresolved.len()), ty::SM, t.muted_fg).wrap().w_full())
                .child(row().gap(6.0)
                    .child(ghost(t, "review/all-main", "Keep all of Main").on_press(|a: &mut App| {
                        if let Some(e) = a.editor_mut() {
                            e.pick_side(None, Side::Main);
                        }
                    }))
                    .child(ghost(t, "review/all-branch", "Take all of the branch").on_press(|a: &mut App| {
                        if let Some(e) = a.editor_mut() {
                            e.pick_side(None, Side::Branch);
                        }
                    })))
                .child(col().key("review-list").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(list))
                .child(row().gap(6.0).child(el().grow(1.0))
                    .child(ghost(t, "review/cancel", "Cancel").on_press(|a: &mut App| {
                        if let Some(e) = a.editor_mut() {
                            e.review = None;
                        }
                    }))
                    .child(apply)),
        ),
    )
}
