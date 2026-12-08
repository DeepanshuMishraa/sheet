//! Canvas review gestures, anchored threads and the proposed-fix preview.

use rune::{Color, Drag, El, Phase, ScrollSpec, TextEdit, Tx, col, el, row, text_input};
use sheet_db::{
    Comment, Db,
    comments::{Anchor, Markup, NewComment, Position, Status, mention},
};
use sheet_model::{Node, PageId};

use crate::App;
use crate::editor::{Editor, Gesture, RightTab, Tool};
use crate::panels::ago;
use crate::theme::{Theme, mo, ty};
use crate::widgets::{Seg, field_input, ghost, label, primary, segmented};

type Point = [f32; 2];

#[derive(Default)]
pub struct ReviewUi {
    pub active: Option<String>,
    pub pending: Option<Anchor>,
    hovered: Option<String>,
    pub reply: TextEdit,
    track: Vec<Point>,
}

impl ReviewUi {
    pub fn clear_draft(&mut self) {
        self.pending = None;
        self.track.clear();
    }
}

fn between(a: Point, b: Point) -> [f32; 4] {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        (a[0] - b[0]).abs(),
        (a[1] - b[1]).abs(),
    ]
}

fn union([x, y, w, h]: [f32; 4], [rx, ry, rw, rh]: [f32; 4]) -> [f32; 4] {
    let left = x.min(rx);
    let top = y.min(ry);
    [
        left,
        top,
        (x + w).max(rx + rw) - left,
        (y + h).max(ry + rh) - top,
    ]
}

fn overlaps([x, y, w, h]: [f32; 4], [rx, ry, rw, rh]: [f32; 4]) -> bool {
    x < rx + rw && rx < x + w && y < ry + rh && ry < y + h
}

fn page_at(ed: &Editor, anchor: &Anchor) -> PageId {
    match anchor {
        Anchor::Node { node_id, .. } | Anchor::Text { node_id, .. }
            if ed.doc.nodes.contains_key(node_id) =>
        {
            sheet_render::page_of(&ed.doc, node_id)
        }
        _ => anchor.position().and_then(|p| p.page_id),
    }
}

fn point_anchor(ed: &Editor, p: Point) -> Anchor {
    let fallback = Some(Position {
        page_id: ed.page.clone(),
        at: p,
    });
    if let Some(id) = ed.hit(p)
        && let Some([x, y, w, h]) = ed.displayed_rect(&id)
        && w > 0.0
        && h > 0.0
    {
        let at = [
            ((p[0] - x) / w).clamp(0.0, 1.0),
            ((p[1] - y) / h).clamp(0.0, 1.0),
        ];
        Anchor::Node {
            node_id: id,
            at: Some(at),
            fallback,
        }
    } else {
        Anchor::Canvas {
            page_id: ed.page.clone(),
            at: p,
        }
    }
}

fn text_box<'a>(
    ed: &'a Editor,
    id: &str,
) -> Option<(&'a str, &'a sheet_layout::TextRun, [f32; 4])> {
    let Node::Text(text) = ed.doc.nodes.get(id)? else {
        return None;
    };
    let owner = ed.styled.by_id.get(text.parent_id.as_ref()?)?;
    ed.layout.boxes.iter().find_map(|b| {
        let sheet_layout::Content::Text(run) = &b.content else {
            return None;
        };
        // The run's byte offsets describe authored text only when the strings agree.
        (b.styled == *owner && run.text == text.text).then_some((text.text.as_str(), run, b.rect))
    })
}

fn word_at(text: &str, byte: usize) -> Option<std::ops::Range<usize>> {
    let word = |c: char| c.is_alphanumeric() || c == '_' || c == '\'';
    let before = text.get(..byte)?;
    let after = text.get(byte..)?;
    let start = before
        .char_indices()
        .rev()
        .find(|(_, c)| !word(*c))
        .map_or(0, |(i, c)| i + c.len_utf8());
    let end = after
        .char_indices()
        .find(|(_, c)| !word(*c))
        .map_or(text.len(), |(i, _)| byte + i);
    (start < end).then_some(start..end)
}

fn text_rects(ed: &Editor, node: &str, start: usize, end: usize) -> Vec<[f32; 4]> {
    let Some((_, run, [x, y, w, _])) = text_box(ed, node) else {
        return Vec::new();
    };
    sheet_render::text_host::review_text_boxes(run, w, start, end)
        .into_iter()
        .map(|[left, top, width, height]| [x + left, y + top, width, height])
        .collect()
}

fn text_anchor(ed: &Editor, from: Point, to: Point) -> Option<Anchor> {
    let (node_id, _) = ed.text_target(&ed.hit(from)?)?;
    let (text, run, [x, y, w, _]) = text_box(ed, &node_id)?;
    let local = |point: Point| [point[0] - x, point[1] - y];
    let [a, b] = sheet_render::text_host::review_text_hits(run, w, local(from), local(to))?;
    let range = if a == b {
        word_at(text, a)?
    } else {
        a.min(b)..a.max(b)
    };
    let [left, top, _, _] = *text_rects(ed, &node_id, range.start, range.end).first()?;
    Some(Anchor::Text {
        node_id,
        start: range.start,
        end: range.end,
        fallback: Some(Position {
            page_id: ed.page.clone(),
            at: [left, top],
        }),
    })
}

/// The current pin position for a stored anchor, or its last recorded position after deletion.
pub fn position(ed: &Editor, anchor: &Anchor) -> Option<Point> {
    if page_at(ed, anchor) != ed.page {
        return None;
    }
    match anchor {
        Anchor::Node { node_id, at, .. } => {
            if let Some([x, y, w, h]) = ed.displayed_rect(node_id) {
                let [u, v] = at.unwrap_or([1.0, 0.0]);
                return Some([x + u * w, y + v * h]);
            }
        }
        Anchor::Text {
            node_id,
            start,
            end,
            ..
        } => {
            if let Some([x, y, _, _]) = text_rects(ed, node_id, *start, *end).first() {
                return Some([*x, *y]);
            }
        }
        _ => {}
    }
    anchor.position().map(|p| p.at)
}

impl Editor {
    pub fn remember_comment_positions(&mut self, db: &Db) {
        if self.branch.is_some() || self.motion_frame.is_some() {
            return;
        }
        let page_id = self.page.clone();
        let observations: Vec<_> = self
            .comments
            .iter()
            .enumerate()
            .filter_map(|(i, c)| {
                let node = match &c.anchor {
                    Anchor::Node { node_id, .. } | Anchor::Text { node_id, .. } => node_id,
                    _ => return None,
                };
                let at = self
                    .doc
                    .nodes
                    .contains_key(node)
                    .then(|| position(self, &c.anchor))
                    .flatten()?;
                Some((i, at))
            })
            .collect();
        for (i, at) in observations {
            let c = &mut self.comments[i];
            if let Ok(Some(anchor)) = db.remember_comment_position(
                &self.design.id,
                &c.id,
                &c.anchor,
                Position {
                    page_id: page_id.clone(),
                    at,
                },
            ) {
                c.anchor = anchor;
            }
        }
    }

    pub fn begin_comment_mode(&mut self, db: &Db) {
        self.commit_canvas_text(db);
        self.stop_motion();
        self.stop_prototype();
        self.set_tool(db, Tool::Comment);
        self.set_right(db, RightTab::Comments);
        self.comment_ui.active = None;
        self.show_resolved = false;
    }

    /// Posts the draft on the pending spot (or the selected layer). An @agent mention
    /// assigns it to that agent.
    pub fn save_comment(&mut self, db: &Db) {
        let anchor = self.comment_ui.pending.clone().or_else(|| {
            let id = self.selected.clone()?;
            let fallback = self.displayed_rect(&id).map(|[x, y, w, _]| Position {
                page_id: self.page.clone(),
                at: [x + w, y],
            });
            Some(Anchor::Node {
                node_id: id,
                at: None,
                fallback,
            })
        });
        let Some(anchor) = anchor else {
            self.status = Some("Pick a layer or a spot on the canvas first.".into());
            return;
        };
        let label = match &anchor {
            Anchor::Node { node_id, .. } | Anchor::Text { node_id, .. } => {
                self.doc.layer_name(node_id)
            }
            Anchor::Region { .. } => "Region".into(),
            Anchor::Canvas { .. } => "Canvas".into(),
        };
        let assignee = mention(&self.comment_draft.text);
        let result = anchor.validate(&self.doc).and_then(|()| {
            db.create_comment_thread(
                &self.design.id,
                NewComment {
                    anchor,
                    label: &label,
                    body: &self.comment_draft.text,
                    author: "user",
                    markup: Vec::new(),
                    assign: assignee,
                },
            )
        });
        match result {
            Ok(comment) => {
                self.comment_draft = TextEdit::new("");
                self.comment_ui.clear_draft();
                self.comment_ui.active = Some(comment.id);
                self.status = Some("Comment added".into());
            }
            Err(error) => self.status = Some(error.to_string()),
        }
        self.refresh_comments(db);
    }

    pub fn open_comment(&mut self, db: &Db, id: &str) {
        let Some(comment) = self.comments.iter().find(|c| c.id == id).cloned() else {
            return;
        };
        let page = page_at(self, &comment.anchor);
        if self.page != page && page.as_ref().is_none_or(|id| self.doc.is_page_node(id)) {
            self.set_page(page);
        }
        if let Some([x, y]) = position(self, &comment.anchor) {
            self.set_camera(
                [
                    self.viewport[2] * 0.5 - self.zoom * x,
                    self.viewport[3] * 0.5 - self.zoom * y,
                ],
                self.zoom,
            );
            self.fitted = true;
        }
        if self.comment_ui.active.as_deref() != Some(id) {
            self.comment_ui.reply = TextEdit::new("");
        }
        self.comment_ui.active = Some(id.to_owned());
        self.comment_ui.clear_draft();
        self.show_resolved = comment.resolved_at.is_some();
        self.set_right(db, RightTab::Comments);
    }

    fn reply_comment(&mut self, db: &Db, id: &str) {
        match db.reply_to_comment(&self.design.id, id, "user", &self.comment_ui.reply.text) {
            Ok(_) => self.comment_ui.reply = TextEdit::new(""),
            Err(error) => self.status = Some(error.to_string()),
        }
        self.refresh_comments(db);
    }

    fn apply_comment_fix(&mut self, db: &Db, branch: &str) {
        use sheet_db::branches::BranchApply;

        let comparison = match db.compare_draft(&self.design.id, branch) {
            Ok(comparison) => comparison,
            Err(error) => {
                self.status = Some(error.to_string());
                return;
            }
        };
        if !comparison.unresolved.is_empty() {
            self.switch_branch(db, Some(branch));
            if self.branch.as_ref().is_some_and(|b| b.id == branch) {
                self.review = Some(crate::editor::Review {
                    comparison,
                    picks: Default::default(),
                });
            }
            return;
        }
        match db.apply_draft(
            &self.design.id,
            branch,
            comparison.main_revision,
            comparison.draft.revision,
            &Default::default(),
        ) {
            Ok(BranchApply::Applied { .. }) => {
                let page = self.page.clone();
                self.switch_branch(db, None);
                self.set_page(page.filter(|id| self.doc.is_page_node(id)));
                self.refresh_comments(db);
                self.show_resolved = true;
            }
            Ok(BranchApply::Unresolved { .. }) => {
                self.status = Some("Review the merge conflicts before applying this fix.".into())
            }
            Err(error) => self.status = Some(error.to_string()),
        }
    }

    fn discard_comment_fix(&mut self, db: &Db, branch: &str) {
        use sheet_db::branches::Status as BranchStatus;
        match db.transition_draft(
            &self.design.id,
            branch,
            &[BranchStatus::Proposed],
            BranchStatus::Closed,
            None,
        ) {
            Ok(_) => {
                if self.branch.as_ref().is_some_and(|b| b.id == branch) {
                    self.switch_branch(db, None);
                }
                self.refresh_comments(db);
                self.refresh_branches(db);
            }
            Err(error) => self.status = Some(error.to_string()),
        }
    }
}

/// Handles comment gestures after the editor has given Space and middle-button panning priority.
pub fn drag(ed: &mut Editor, db: &Db, d: &Drag, tx: &mut Tx, at: Point) -> bool {
    if ed.tool != Tool::Comment || matches!(ed.gesture, Gesture::Panning { .. }) {
        return false;
    }
    match d.phase {
        Phase::Down => {
            if ed.right != RightTab::Comments || !ed.right_open {
                ed.set_right(db, RightTab::Comments);
            }
            ed.hovered = None;
            ed.comment_ui.track.clear();
            ed.comment_ui.track.push(at);
        }
        Phase::Move if !ed.comment_ui.track.is_empty() => {
            ed.comment_ui.track.truncate(1);
            ed.comment_ui.track.push(at);
        }
        Phase::Up => {
            let track = std::mem::take(&mut ed.comment_ui.track);
            let Some(&start) = track.first() else {
                return true;
            };
            if d.cancelled() {
                return true;
            }
            let rect = between(start, at);
            let is_region = rect[2] * ed.zoom > 4.0 && rect[3] * ed.zoom > 4.0;
            // A click pins a layer, a drag marks an area, and Shift-drag picks words.
            ed.comment_ui.pending = Some(if tx.mods().shift {
                text_anchor(ed, start, at).unwrap_or_else(|| point_anchor(ed, start))
            } else if is_region {
                let mut ids: Vec<_> = ed
                    .layout
                    .by_node
                    .iter()
                    .filter(|&(_, &i)| overlaps(ed.layout.boxes[i].rect, rect))
                    .map(|(id, _)| id.clone())
                    .collect();
                ids.sort();
                ids.truncate(100);
                Anchor::Region {
                    page_id: ed.page.clone(),
                    rect,
                    node_ids: ids,
                }
            } else {
                point_anchor(ed, at)
            });
            ed.comment_ui.active = None;
            if ed.comment_ui.pending.is_some() {
                tx.focus("comment-pin-draft", false);
            }
        }
        _ => {}
    }
    true
}

fn tint(t: &Theme, status: &Status) -> Color {
    match status {
        Status::Assigned { .. } => t.component,
        Status::Working { expires, .. } if *expires > sheet_db::now_ms() => t.selection,
        Status::Proposed { .. } => t.success,
        _ => t.accent,
    }
}

fn state_text(status: &Status) -> String {
    match status {
        Status::Assigned { agent, .. } if agent == "any" => "Assigned to any agent".into(),
        Status::Assigned { agent, .. } => format!("Assigned to {agent}"),
        Status::Working { agent, expires, .. } if *expires > sheet_db::now_ms() => {
            format!("{agent} is working")
        }
        Status::Working { .. } => "Claim expired".into(),
        Status::Proposed { .. } => "Proposed fix".into(),
        Status::Resolved { .. } => "Resolved".into(),
        Status::Dismissed { .. } => "Dismissed".into(),
        Status::Open => "Open".into(),
    }
}

fn input(t: &Theme, ed: &Editor, key: &str) -> El {
    let input = text_input(&ed.comment_draft, ty::SM)
        .key(key)
        .label("Write a comment")
        .w_full()
        .color(t.ink)
        .placeholder("Write a comment", t.muted_fg)
        .on_edit(|s: &mut App| s.editor_edit(|e| Some(&mut e.comment_draft)))
        .on_submit(|s: &mut App, _| s.with_editor(|e, db| e.add_comment(db)));
    field_input(t, input, key)
}

pub fn overlay(t: &Theme, ed: &Editor, mut layer: El) -> El {
    let z = ed.zoom;
    if ed.right == RightTab::Comments
        && ed.right_open
        && let Some(c) = ed
            .comments
            .iter()
            .find(|c| ed.comment_ui.active.as_deref() == Some(&c.id) && c.resolved_at.is_none())
        && let Some([x, y]) = position(ed, &c.anchor)
    {
        let [x, y, w, h] = match &c.anchor {
            Anchor::Node { node_id, .. } => ed.displayed_rect(node_id),
            Anchor::Region { rect, .. } => Some(*rect),
            Anchor::Text {
                node_id,
                start,
                end,
                ..
            } => text_rects(ed, node_id, *start, *end)
                .into_iter()
                .reduce(union),
            Anchor::Canvas { .. } => None,
        }
        .unwrap_or([x - 70.0, y - 55.0, 140.0, 110.0]);
        let [x, y, w, h] = [
            (x - 12.0) * z,
            (y - 12.0) * z,
            (w + 24.0) * z,
            (h + 24.0) * z,
        ];
        let [_, _, vw, vh] = ed.viewport;
        // Allow panning with the live transform between layout passes.
        let left = (-ed.pan[0] - vw).min(x);
        let top = (-ed.pan[1] - vh).min(y);
        let right = (-ed.pan[0] + vw * 2.0).max(x + w);
        let bottom = (-ed.pan[1] + vh * 2.0).max(y + h);
        let shade = |x, y, w, h| {
            el().absolute(x, y)
                .size(w, h)
                .fill(Color::BLACK.alpha(0.11))
        };
        layer = layer
            .child(shade(left, top, right - left, y - top))
            .child(shade(left, y + h, right - left, bottom - y - h))
            .child(shade(left, y, x - left, h))
            .child(shade(x + w, y, right - x - w, h));
    }
    for (index, comment) in ed
        .comments
        .iter()
        .enumerate()
        .filter(|(_, c)| c.resolved_at.is_none())
    {
        let Some([x, y]) = position(ed, &comment.anchor) else {
            continue;
        };
        let open = ed.comment_ui.active.as_deref() == Some(&comment.id);
        let id = comment.id.clone();
        let ink = tint(t, &comment.status);
        if open || ed.comment_ui.hovered.as_deref() == Some(&id) {
            if let Anchor::Region { rect, .. } = comment.anchor {
                layer = layer.child(sheet_render::annotations::paint(
                    &Markup::Box { rect },
                    [0.0, 0.0],
                    z,
                    ink,
                ));
            }
            if let Anchor::Text {
                node_id,
                start,
                end,
                ..
            } = &comment.anchor
            {
                for rect in text_rects(ed, node_id, *start, *end) {
                    layer = layer.child(sheet_render::annotations::paint(
                        &Markup::Highlight { rect },
                        [0.0, 0.0],
                        z,
                        ink,
                    ));
                }
            }
            for mark in &comment.markup {
                layer = layer.child(sheet_render::annotations::paint(mark, [0.0, 0.0], z, ink));
            }
        }
        let hover_id = id.clone();
        let number = || {
            label(
                (index + 1).to_string(),
                ty::XS,
                if matches!(comment.status, Status::Open) {
                    t.accent_fg
                } else {
                    Color::WHITE
                },
            )
        };
        let face = match &comment.status {
            Status::Working { agent, expires, .. } if *expires > sheet_db::now_ms() => {
                let kind = sheet_server::AgentKind::from_client(agent);
                let logo = match kind {
                    sheet_server::AgentKind::Claude => Some(sheet_setup::Agent::ClaudeCode),
                    sheet_server::AgentKind::Codex => Some(sheet_setup::Agent::Codex),
                    sheet_server::AgentKind::Cursor => Some(sheet_setup::Agent::Cursor),
                    sheet_server::AgentKind::Opencode => Some(sheet_setup::Agent::OpenCode),
                    _ => None,
                };
                logo.map_or_else(number, |agent| {
                    crate::icons::agent_logo(agent, 13.0, Color::WHITE)
                })
            }
            _ => number(),
        };
        layer = layer.child(
            el().key(format!("pin/{id}"))
                .absolute(x * z - 10.0, y * z - 10.0)
                .size(22.0, 22.0)
                .radius(11.0)
                .fill(ink)
                .center()
                .border(if open { 2.0 } else { 0.0 }, t.surface)
                .help(format!(
                    "Comment {} · {}",
                    index + 1,
                    state_text(&comment.status)
                ))
                .child(face)
                .on_hover_change(move |s: &mut App, inside, _| {
                    if let Some(ed) = s.editor_mut() {
                        if inside {
                            ed.comment_ui.hovered = Some(hover_id.clone());
                        } else if ed.comment_ui.hovered.as_deref() == Some(&hover_id) {
                            ed.comment_ui.hovered = None;
                        }
                    }
                })
                .on_press(move |s: &mut App| s.with_editor(|e, db| e.open_comment(db, &id))),
        );
    }
    if let [from, to] = ed.comment_ui.track.as_slice()
        && from != to
    {
        layer = layer.child(sheet_render::annotations::paint(
            &Markup::Box { rect: between(*from, *to) },
            [0.0, 0.0],
            z,
            t.selection,
        ));
    }
    if let Some(anchor) = &ed.comment_ui.pending
        && let Some([x, y]) = position(ed, anchor)
    {
        if let Anchor::Text {
            node_id,
            start,
            end,
            ..
        } = anchor
        {
            for rect in text_rects(ed, node_id, *start, *end) {
                layer = layer.child(sheet_render::annotations::paint(
                    &Markup::Highlight { rect },
                    [0.0, 0.0],
                    z,
                    t.selection,
                ));
            }
        }
        if let Anchor::Region { rect, .. } = anchor {
            layer = layer.child(sheet_render::annotations::paint(
                &Markup::Box { rect: *rect },
                [0.0, 0.0],
                z,
                t.selection,
            ));
        }
        let [_, _, vw, vh] = ed.viewport;
        let dx = if x * z + ed.pan[0] + 274.0 > vw {
            -264.0
        } else {
            14.0
        };
        let dy = if y * z + ed.pan[1] + 100.0 > vh {
            -88.0
        } else {
            14.0
        };
        layer = layer.child(
            el().absolute(x * z - 5.0, y * z - 5.0)
                .size(10.0, 10.0)
                .radius(5.0)
                .fill(t.selection),
        );
        layer = layer.child(
            col()
                .key("comment-composer")
                .absolute(x * z + dx, y * z + dy)
                .w(260.0)
                .padding(6.0)
                .radius(12.0)
                .continuous_corners()
                .fill(t.float)
                .border(1.0, t.border)
                .transition(rune::Transition::offset(0.0, 4.0).combined(rune::Transition::opacity()))
                .transition_motion(mo::ENTER, mo::EXIT)
                .child(
                    row()
                        .w_full()
                        .gap(6.0)
                        .items_center()
                        .child(input(t, ed, "comment-pin-draft").grow(1.0).min_w(0.0))
                        .child(
                            primary(t, "comment/add", "Post")
                                .on_press(|s: &mut App| s.with_editor(|e, db| e.add_comment(db))),
                        ),
                ),
        );
    }
    layer
}

pub fn panel(t: &Theme, ed: &Editor) -> El {
    let mut body = col().w_full().gap(8.0).px(12.0).py(10.0);
    let resolved = ed.comments.iter().filter(|c| c.resolved_at.is_some()).count();
    let open = ed.comments.len() - resolved;
    body = body.child(segmented(t, "comments/status", vec![
        Seg { id: "open".into(), icon: None, label: format!("Open {open}"), help: None },
        Seg { id: "resolved".into(), icon: None, label: format!("Resolved {resolved}"), help: None },
    ], if ed.show_resolved { "resolved" } else { "open" }, |s, id, _| {
        if let Some(ed) = s.editor_mut() {
            ed.show_resolved = id == "resolved";
        }
    }));
    let mut any = false;
    for (number, c) in ed.comments.iter().enumerate().rev() {
        if c.resolved_at.is_some() != ed.show_resolved {
            continue;
        }
        any = true;
        body = body.child(thread(t, ed, c, number + 1));
    }
    if !any {
        body = body.child(
            col().w_full().py(24.0).gap(4.0).items_center()
                .child(label(if ed.show_resolved { "No resolved comments" } else { "No comments yet" }, ty::SM, t.ink))
                .children((!ed.show_resolved).then(|| label("Click any layer to leave a comment.", ty::XS, t.muted_fg))),
        );
    }
    col()
        .key("comments")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .child(body)
}

/// One comment: its layer, what was said and the replies, then Resolve. The open one also
/// takes a reply.
fn thread(t: &Theme, ed: &Editor, c: &Comment, number: usize) -> El {
    let id = c.id.clone();
    let pick = id.clone();
    let focused = ed.comment_ui.active.as_deref() == Some(&id);
    let removed = matches!(c.anchor, Anchor::Node { .. } | Anchor::Text { .. })
        && !ed.doc.nodes.contains_key(&c.node_id);
    let layer = if removed {
        format!("{} · removed", c.node_label)
    } else {
        c.node_label.clone()
    };
    let badge = el().size(18.0, 18.0).radius(9.0).center().fill(tint(t, &c.status))
        .child(label(number.to_string(), ty::XS, t.accent_fg));
    let mut card = col()
        .key(format!("comment/{id}"))
        .w_full()
        .gap(8.0)
        .padding(10.0)
        .radius(10.0)
        .continuous_corners()
        .fill(if focused { t.hover } else { t.well })
        .hover(t.hover)
        .motion(crate::theme::mo::HOVER)
        .on_press(move |s: &mut App| s.with_editor(|e, db| e.open_comment(db, &pick)))
        .child(
            row().w_full().gap(8.0).items_center()
                .child(badge)
                .child(label(layer, ty::XS, t.muted_fg).truncate().grow(1.0).min_w(0.0))
                .child(label(ago(c.created_at), ty::XS, t.muted_fg)),
        );
    for message in &c.messages {
        card = card.child(message_view(t, message));
    }
    if let Status::Proposed { branch_id, .. } = &c.status {
        let (apply, discard) = (branch_id.clone(), branch_id.clone());
        card = card.child(
            row().gap(6.0)
                .child(primary(t, "comment/apply", "Apply fix").on_press(move |s: &mut App| {
                    s.with_editor(|e, db| e.apply_comment_fix(db, &apply))
                }))
                .child(ghost(t, "comment/discard", "Discard").on_press(move |s: &mut App| {
                    s.with_editor(|e, db| e.discard_comment_fix(db, &discard))
                })),
        );
        return card;
    }
    if focused && c.resolved_at.is_none() {
        let reply_id = id.clone();
        let input = text_input(&ed.comment_ui.reply, ty::SM)
            .key("comment-reply")
            .label("Reply")
            .w_full()
            .color(t.ink)
            .placeholder("Reply", t.muted_fg)
            .on_edit(|s: &mut App| s.editor_edit(|e| Some(&mut e.comment_ui.reply)))
            .on_submit(move |s: &mut App, _| s.with_editor(|e, db| e.reply_comment(db, &reply_id)));
        card = card.child(field_input(t, input, "comment-reply"));
    }
    let resolved = c.resolved_at.is_some();
    card.child(
        row().w_full().justify_end().child(
            ghost(t, &format!("comment/resolve/{id}"), if resolved { "Reopen" } else { "Resolve" })
                .on_press(move |s: &mut App| s.with_editor(|e, db| e.resolve_comment(db, &id, !resolved))),
        ),
    )
}

fn message_view(t: &Theme, message: &sheet_db::comments::Message) -> El {
    col()
        .key(format!("comment/message/{}", message.id))
        .w_full()
        .gap(2.0)
        .child(label(author(&message.author), ty::XS, if message.author == "user" { t.muted_fg } else { t.accent }))
        .child(label(message.body.clone(), ty::SM, t.ink).wrap().w_full())
}

fn author(author: &str) -> &str {
    if author == "user" { "You" } else { author }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comment_text_selection_tracks_multibyte_words_after_reflow_and_reparenting() {
        use sheet_model::{Operation, Transaction, ops::NodePatch};
        let db = Db::in_memory().expect("database");
        let design = db.create("Text annotation").expect("design");
        let record = db.get(&design.id).expect("main");
        let mut ed = Editor::open(
            record.summary,
            record.document,
            sheet_shaders::Player::spawn(),
            sheet_render::Images::default(),
        );
        ed.drop_text(&db, [20.0, 50.0], "Brush café feels bright");
        let owner = ed.selected.clone().expect("text owner");
        let (node, _) = ed.text_target(&owner).expect("text node");
        let middle = |r: [f32; 4]| [r[0] + r[2] / 2.0, r[1] + r[3] / 2.0];
        let word = middle(text_rects(&ed, &node, 6, 11)[0]);
        let anchor = text_anchor(&ed, word, word).expect("click the café word");
        assert!(
            matches!(&anchor, Anchor::Text { node_id, start: 6, end: 11, .. } if node_id == &node)
        );
        let first = middle(text_rects(&ed, &node, 0, 5)[0]);
        let last = middle(text_rects(&ed, &node, 18, 24)[0]);
        let selection = text_anchor(&ed, first, last).expect("drag over multiple words");
        assert!(matches!(&selection, Anchor::Text { start, end, .. } if *start < 6 && *end > 11));
        let before = position(&ed, &anchor).expect("initial text highlight");
        ed.transact(
            &db,
            Transaction::new(
                "Wrap text",
                vec![Operation::NodePatch {
                    id: owner.clone(),
                    patch: NodePatch::Element {
                        tag: None,
                        attributes: Default::default(),
                        styles: [("width".into(), Some("48px".into()))].into(),
                    },
                }],
            ),
        );
        let reflowed = position(&ed, &anchor).expect("reflowed selection");
        assert!(reflowed[1] > before[1]);
        ed.add_page(&db);
        let page = ed.page.clone().expect("new page");
        ed.transact(
            &db,
            Transaction::new(
                "Move to another page",
                vec![Operation::NodeMove {
                    id: owner,
                    parent_id: Some(page.clone()),
                    order: 0.0,
                }],
            ),
        );
        assert_eq!(page_at(&ed, &anchor), Some(page));
        assert!(position(&ed, &anchor).is_some());
        ed.set_page(None);
        assert!(position(&ed, &anchor).is_none());
    }

    #[test]
    fn five_comments_fixed_on_one_agent_branch_all_resolve_when_applied() {
        use sheet_model::{Operation, Transaction, ops::NodePatch};
        let db = Db::in_memory().expect("reviews database");
        let design = db.create("Five pins").expect("design");
        let record = db.get(&design.id).expect("main");
        let mut ed = Editor::open(
            record.summary,
            record.document,
            sheet_shaders::Player::spawn(),
            sheet_render::Images::default(),
        );
        let mut frames = Vec::new();
        for i in 0..5 {
            ed.add_frame(&db, 96.0, 72.0, &format!("Frame {i}"));
            frames.push(ed.selected.clone().expect("frame selected"));
        }
        ed.begin_comment_mode(&db);
        let mut threads = Vec::new();
        for frame in &frames {
            let [x, y, w, h] = ed.displayed_rect(frame).expect("frame rectangle");
            ed.comment_ui.pending = Some(point_anchor(&ed, [x + w / 2.0, y + h / 2.0]));
            ed.comment_draft = TextEdit::new("@claude Change the frame background");
            ed.save_comment(&db);
            assert_eq!(ed.status.as_deref(), Some("Comment added"));
            threads.push(ed.comment_ui.active.clone().expect("posted thread is open"));
        }
        let ids: Vec<_> = threads.iter().map(String::as_str).collect();
        db.claim_comments(&design.id, &ids, "Claude", "fixture", "Claude", 30_000)
            .expect("claim all five");
        let branch = db
            .create_draft(&design.id, "Fix five backgrounds")
            .expect("one draft");
        let ops = frames
            .into_iter()
            .enumerate()
            .map(|(i, id)| Operation::NodePatch {
                id,
                patch: NodePatch::Element {
                    tag: None,
                    attributes: Default::default(),
                    styles: [(
                        "background".into(),
                        Some(format!("#{:02x}2440", 24 + i * 40)),
                    )]
                    .into(),
                },
            })
            .collect();
        let tx = Transaction::new("Five background edits", ops);
        db.apply_draft_tx(&design.id, &branch.id, branch.revision, &tx)
            .expect("draft edits");
        db.propose_comment_fix(&design.id, &ids, &branch.id, "fixture")
            .expect("link all pins");
        ed.refresh_comments(&db);
        ed.apply_comment_fix(&db, &branch.id);
        let resolved = db.comments(&design.id).expect("resolved batch");
        assert!(resolved.iter().all(|c| matches!(&c.status, Status::Resolved { transaction_ids, version_id: Some(_), .. } if transaction_ids == &[tx.id.clone()])));
        assert_eq!(resolved.len(), 5);
    }

    #[test]
    fn comment_proportional_pin_follows_a_layer_then_stays_where_it_was_removed() {
        let db = Db::in_memory().expect("database");
        let d = db.create("Anchor").expect("design");
        let record = db.get(&d.id).expect("document");
        let mut ed = Editor::open(
            record.summary,
            record.document,
            sheet_shaders::Player::spawn(),
            sheet_render::Images::default(),
        );
        ed.add_frame(&db, 200.0, 100.0, "Card");
        let id = ed.selected.clone().expect("selected frame");
        let [x, y, w, h] = ed.displayed_rect(&id).expect("frame bounds");
        let at = [x + w / 4.0, y + h / 2.0];
        ed.comment_ui.pending = Some(point_anchor(&ed, at));
        ed.comment_draft = TextEdit::new("Pin the detail here");
        ed.save_comment(&db);
        let thread = ed.comments[0].id.clone();
        assert_eq!(position(&ed, &ed.comments[0].anchor), Some(at));
        ed.commit_move(&db, &id, x + 70.0, y + 19.0);
        let moved = [at[0] + 70.0, at[1] + 19.0];
        assert_eq!(position(&ed, &ed.comments[0].anchor), Some(moved));
        ed.transact(
            &db,
            sheet_model::Transaction::new(
                "Remove frame",
                vec![sheet_model::Operation::NodeDelete { id }],
            ),
        );
        let stored = db.comment(&d.id, &thread).expect("pinned thread survives");
        assert_eq!(position(&ed, &stored.anchor), Some(moved));
    }
}
