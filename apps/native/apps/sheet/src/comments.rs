//! Canvas review gestures, anchored threads and the proposed-fix preview.

use std::rc::Rc;
use std::sync::{Arc, Mutex};

use rune::{Color, Drag, El, Phase, ScrollSpec, TextEdit, Tx, col, el, row, text_input};
use sheet_db::{
    Comment, Db,
    comments::{Anchor, Markup, NewComment, Position, Status, mention},
};
use sheet_model::{Document, Node, PageId};

use crate::App;
use crate::editor::{Editor, Gesture, RightTab, Tool};
use crate::panels::ago;
use crate::theme::{Theme, ty};
use crate::widgets::{Seg, field_input, ghost, label, primary, segmented, slider};

#[derive(Clone, Copy, Default, PartialEq)]
enum Mark {
    #[default]
    Pin,
    Text,
    Arrow,
    Box,
    Highlight,
    Freehand,
}

impl Mark {
    fn shape(self, track: &[Point]) -> Option<Markup> {
        let start = *track.first()?;
        let end = *track.last()?;
        if start == end && self != Self::Freehand {
            return None;
        }
        let rect = between(start, end);
        match self {
            Self::Arrow => Some(Markup::Arrow {
                from: start,
                to: end,
            }),
            Self::Box if rect[2] > 0.0 && rect[3] > 0.0 => Some(Markup::Box { rect }),
            Self::Highlight if rect[2] > 0.0 && rect[3] > 0.0 => Some(Markup::Highlight { rect }),
            Self::Freehand if track.len() > 1 => Some(Markup::Freehand {
                points: track.to_vec(),
            }),
            _ => None,
        }
    }
}

type Point = [f32; 2];

#[derive(Default)]
pub struct ReviewUi {
    pub active: Option<String>,
    pub pending: Option<Anchor>,
    hovered: Option<String>,
    activity: Option<(String, Vec<sheet_db::comments::Activity>)>,
    pub reply: TextEdit,
    editing: Option<String>,
    pub shown_page_only: bool,
    filter: TextEdit,
    batch_target: Option<String>,
    marked: Vec<String>,
    mark: Mark,
    markup: Vec<Markup>,
    track: Vec<Point>,
    comparison: Option<Comparison>,
    split: f32,
    launch: Option<crate::review_cli::Launch>,
    running: Option<ReviewResult>,
}

type ReviewResult = Arc<Mutex<Option<Result<(), String>>>>;

struct Comparison {
    before: rune::Pixels,
    after: rune::Pixels,
    main_revision: i64,
    draft_revision: i64,
}

impl ReviewUi {
    pub fn clear_draft(&mut self) {
        self.pending = None;
        self.markup.clear();
        self.track.clear();
        self.mark = Mark::Pin;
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

#[derive(Clone, Debug, PartialEq)]
struct ReviewCrop {
    page: PageId,
    rect: [f32; 4],
}

fn crop(doc: &Document, anchor: &Anchor, images: &sheet_render::Images) -> Option<ReviewCrop> {
    match anchor {
        Anchor::Region { page_id, rect, .. } => {
            return Some(ReviewCrop {
                page: page_id.clone(),
                rect: *rect,
            });
        }
        Anchor::Node { node_id, .. } | Anchor::Text { node_id, .. }
            if doc.nodes.contains_key(node_id) =>
        {
            let page = sheet_render::page_of(doc, node_id);
            let (styled, layout) = sheet_render::lay_out(doc, &page, images);
            if let Anchor::Text { start, end, .. } = anchor
                && let Some(Node::Text(text)) = doc.nodes.get(node_id)
                && let Some(owner) = text.parent_id.as_ref().and_then(|id| styled.by_id.get(id))
                && let Some(rect) =
                    layout
                        .boxes
                        .iter()
                        .filter(|b| b.styled == *owner)
                        .find_map(|b| {
                            let sheet_layout::Content::Text(run) = &b.content else {
                                return None;
                            };
                            let [x, y, width, _] = b.rect;
                            (run.text == text.text)
                                .then(|| {
                                    sheet_render::text_host::review_text_boxes(
                                        run, width, *start, *end,
                                    )
                                })?
                                .into_iter()
                                .map(|[left, top, w, h]| [x + left, y + top, w, h])
                                .reduce(union)
                        })
            {
                return Some(ReviewCrop { page, rect });
            }
            let element = match doc.nodes.get(node_id) {
                Some(Node::Text(text)) => text.parent_id.as_ref().unwrap_or(node_id),
                _ => node_id,
            };
            if let Some(&i) = layout.by_node.get(element) {
                return Some(ReviewCrop {
                    page,
                    rect: layout.boxes[i].rect,
                });
            }
        }
        _ => {}
    }
    anchor.position().map(|p| ReviewCrop {
        page: p.page_id,
        rect: [p.at[0] - 100.0, p.at[1] - 75.0, 200.0, 150.0],
    })
}

fn review_crops(
    before: &Document,
    after: &Document,
    anchor: &Anchor,
    images: &sheet_render::Images,
) -> Option<[ReviewCrop; 2]> {
    let first = crop(before, anchor, images);
    let second = crop(after, anchor, images);
    let a = first.clone().or_else(|| second.clone())?;
    let b = second.unwrap_or_else(|| a.clone());
    if a.page == b.page {
        let [x, y, w, h] = union(a.rect, b.rect);
        let shared = ReviewCrop {
            page: a.page,
            rect: [x - 20.0, y - 20.0, w + 40.0, h + 40.0],
        };
        return Some([shared.clone(), shared]);
    }
    let w = a.rect[2].max(b.rect[2]) + 40.0;
    let h = a.rect[3].max(b.rect[3]) + 40.0;
    Some([a, b].map(|c| {
        let [x, y, ow, oh] = c.rect;
        ReviewCrop {
            page: c.page,
            rect: [x + (ow - w) / 2.0, y + (oh - h) / 2.0, w, h],
        }
    }))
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
        self.comment_ui.comparison = None;
        self.comment_ui.launch = None;
        self.show_resolved = false;
    }

    pub fn save_comment(&mut self, db: &Db, assign: bool) {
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
        let assignee = mention(&self.comment_draft.text)
            .or_else(|| assign.then_some(self.comment_ui.batch_target.as_deref().unwrap_or("any")));
        let result = anchor.validate(&self.doc).and_then(|()| {
            db.create_comment_thread(
                &self.design.id,
                NewComment {
                    anchor,
                    label: &label,
                    body: &self.comment_draft.text,
                    author: "user",
                    markup: self.comment_ui.markup.clone(),
                    assign: assignee,
                },
            )
        });
        match result {
            Ok(comment) => {
                if self.tool == Tool::Comment && assignee.is_none() {
                    self.comment_ui.marked.push(comment.id.clone());
                }
                self.comment_draft = TextEdit::new("");
                self.comment_ui.clear_draft();
                self.comment_ui.active = Some(comment.id);
                self.comment_ui.comparison = None;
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
            self.comment_ui.editing = None;
            self.comment_ui.activity = None;
            self.comment_ui.comparison = None;
            self.comment_ui.launch = None;
        }
        self.comment_ui.active = Some(id.to_owned());
        self.comment_ui.clear_draft();
        self.show_resolved = comment.resolved_at.is_some();
        self.set_right(db, RightTab::Comments);
    }

    fn reply_comment(&mut self, db: &Db, id: &str) {
        let text = &self.comment_ui.reply.text;
        let result = if let Some(message) = &self.comment_ui.editing {
            db.edit_comment_message(&self.design.id, id, message, "user", text)
        } else {
            db.reply_to_comment(&self.design.id, id, "user", text)
                .map(|_| ())
        };
        match result {
            Ok(()) => {
                self.comment_ui.reply = TextEdit::new("");
                self.comment_ui.editing = None;
            }
            Err(error) => self.status = Some(error.to_string()),
        }
        self.refresh_comments(db);
    }

    fn assign_marked(&mut self, db: &Db, target: &str) {
        let ids: Vec<_> = self.comment_ui.marked.iter().map(String::as_str).collect();
        match db.assign_comments(&self.design.id, &ids, target) {
            Ok(()) => self.comment_ui.marked.clear(),
            Err(error) => self.status = Some(error.to_string()),
        }
        self.refresh_comments(db);
    }

    fn run_review_cli(&mut self, db: &Db, allowed: u8) {
        let Some(launch) = self.comment_ui.launch.take() else {
            return;
        };
        if allowed & crate::review_cli::bit(launch.agent) == 0 || self.comment_ui.running.is_some()
        {
            return;
        }
        let threads: Vec<_> = launch.threads.iter().map(String::as_str).collect();
        if let Err(error) = db.assign_comments(
            &self.design.id,
            &threads,
            crate::review_cli::target(launch.agent),
        ) {
            self.status = Some(error.to_string());
            return;
        }
        let result: ReviewResult = Arc::new(Mutex::new(None));
        let reply = result.clone();
        let name = launch.agent.label();
        let started = std::thread::Builder::new().name("sheet-comment-review".into()).spawn(move || {
            let outcome = launch.start().and_then(|mut child| {
                let status = child.wait().map_err(|e| format!("Could not wait for {name} ({e})."))?;
                if status.success() { Ok(()) } else {
                    Err(format!("{name} stopped ({status}). Check that the CLI is signed in and connected to Sheet."))
                }
            });
            if let Ok(mut slot) = reply.lock() { *slot = Some(outcome); }
        });
        match started {
            Ok(_) => {
                self.comment_ui.running = Some(result);
                self.status = Some(format!("Started {name} for this review."));
            }
            Err(error) => {
                self.status = Some(format!("Could not start the comment review ({error})."))
            }
        }
        self.refresh_comments(db);
    }

    pub fn review_cli_arrived(&mut self) -> bool {
        let Some(result) = self
            .comment_ui
            .running
            .as_ref()
            .and_then(|job| job.lock().ok()?.take())
        else {
            return false;
        };
        self.comment_ui.running = None;
        if let Err(error) = result {
            self.status = Some(error);
        }
        true
    }

    fn compare_comment_fix(&mut self, db: &Db, id: &str, branch: &str) -> Result<(), String> {
        let c = db.comment(&self.design.id, id).map_err(|e| e.to_string())?;
        let main = db.get(&self.design.id).map_err(|e| e.to_string())?;
        let (draft, base, proposed) = db
            .draft(&self.design.id, branch)
            .map_err(|e| e.to_string())?;
        let merged =
            sheet_model::merge::merge(&base, &main.document, &proposed, &Default::default())
                .map_err(|e| e.to_string())?;
        let after = if merged.unresolved.is_empty() {
            merged.document
        } else {
            proposed
        };
        let [before, after_crop] = review_crops(&main.document, &after, &c.anchor, &self.images)
            .ok_or_else(|| "This comment has no area to preview.".to_owned())?;
        let capture = |doc, crop: ReviewCrop| {
            let cap = sheet_render::capture::capture_region(
                Rc::new(doc),
                &crop.page,
                crop.rect,
                &[],
                &self.images,
            )
            .map_err(|e| e.to_string())?;
            let rgba = image::load_from_memory(&cap.bytes)
                .map_err(|e| e.to_string())?
                .into_rgba8();
            Ok::<_, String>(rune::Pixels::from_rgba(
                cap.width,
                cap.height,
                rgba.into_raw(),
            ))
        };
        self.comment_ui.comparison = Some(Comparison {
            before: capture(main.document, before)?,
            after: capture(after, after_crop)?,
            main_revision: main.summary.revision,
            draft_revision: draft.revision,
        });
        self.comment_ui.split = 0.5;
        Ok(())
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
        if let Some(preview) = &self.comment_ui.comparison
            && (comparison.main_revision != preview.main_revision
                || comparison.draft.revision != preview.draft_revision)
        {
            self.comment_ui.comparison = None;
            self.status = Some("The main design or the draft changed. Compare the fix again.".into());
            return;
        }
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
        self.comment_ui.comparison = None;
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
                self.comment_ui.comparison = None;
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
    if d.phase == Phase::Down && (ed.space_held || tx.button() == rune::PointerButton::Middle) {
        return false;
    }
    let mark = ed.comment_ui.mark;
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
            if mark == Mark::Freehand {
                if ed.comment_ui.track.len() < 511 && ed.comment_ui.track.last() != Some(&at) {
                    ed.comment_ui.track.push(at);
                }
            } else {
                ed.comment_ui.track.truncate(1);
                ed.comment_ui.track.push(at);
            }
        }
        Phase::Up => {
            let mut track = std::mem::take(&mut ed.comment_ui.track);
            let Some(&start) = track.first() else {
                return true;
            };
            if d.cancelled() {
                return true;
            }
            if mark == Mark::Freehand {
                track.push(at);
            } else {
                track.truncate(1);
                track.push(at);
            }
            let rect = between(start, at);
            let is_region = rect[2] * ed.zoom > 4.0 && rect[3] * ed.zoom > 4.0;
            if let Some(shape) = mark.shape(&track) {
                if ed.comment_ui.markup.len() == 64 {
                    ed.status = Some("A comment can contain up to 64 markup shapes.".into());
                    return true;
                }
                ed.comment_ui.markup.push(shape);
                ed.comment_ui.pending.get_or_insert(Anchor::Canvas {
                    page_id: ed.page.clone(),
                    at: start,
                });
            } else if mark == Mark::Text || (mark == Mark::Pin && tx.mods().shift) {
                ed.comment_ui.pending =
                    Some(text_anchor(ed, start, at).unwrap_or_else(|| point_anchor(ed, start)));
            } else if mark == Mark::Pin && is_region {
                let mut ids: Vec<_> = ed
                    .layout
                    .by_node
                    .iter()
                    .filter(|&(_, &i)| overlaps(ed.layout.boxes[i].rect, rect))
                    .map(|(id, _)| id.clone())
                    .collect();
                ids.sort();
                ids.truncate(100);
                ed.comment_ui.pending = Some(Anchor::Region {
                    page_id: ed.page.clone(),
                    rect,
                    node_ids: ids,
                });
            } else if mark == Mark::Pin {
                ed.comment_ui.pending = Some(point_anchor(ed, at));
            }
            ed.comment_ui.active = None;
            ed.comment_ui.comparison = None;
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

/// Agents a comment can be sent to by name; anything else means any agent.
pub const COMMENT_AGENTS: [&str; 3] = ["claude", "codex", "cursor"];

/// Sets who `Send to …` assigns to, and remembers it for the next launch.
fn pick_agent(s: &mut App, id: &str) {
    let agent = COMMENT_AGENTS.into_iter().find(|a| *a == id);
    if let Some(ed) = s.editor_mut() {
        ed.remember_agent(agent);
    }
    s.set_prefs(|p| p.comment_agent = agent);
}

impl Editor {
    /// The agent `Send to …` assigns to, as chosen last time (`None` is any agent).
    pub fn remember_agent(&mut self, agent: Option<&str>) {
        self.comment_ui.batch_target = agent.map(str::to_owned);
    }
}

fn composer_buttons(t: &Theme, ed: &Editor) -> El {
    use crate::menu::{Item, Menu};
    use sheet_server::AgentKind;
    let mut targets = vec![("any", "Any agent")];
    for activity in &ed.agents {
        let kind = activity.agent.kind;
        let id = match kind {
            AgentKind::Claude => "claude",
            AgentKind::Codex => "codex",
            AgentKind::Cursor => "cursor",
            _ => continue,
        };
        if !targets.iter().any(|(key, _)| *key == id) {
            targets.push((id, kind.label()));
        }
    }
    let target = ed.comment_ui.batch_target.as_deref().unwrap_or("any");
    let name = match target {
        "claude" => "Claude",
        "codex" => "Codex",
        "cursor" => "Cursor",
        _ => "Any agent",
    };
    row()
        .items_center()
        .gap(6.0)
        .child(
            primary(t, "comment/add", "Post")
                .on_press(|s: &mut App| s.with_editor(|e, db| e.save_comment(db, false))),
        )
        .child(
            ghost(t, "comment/post-assign", format!("Send to {name}"))
                .on_press(|s: &mut App| s.with_editor(|e, db| e.save_comment(db, true))),
        )
        .child(ghost(t, "comment/assign-target", "▾").label("Choose an agent")
            .on_press(move |s: &mut App| {
                let mut menu = Menu::new("comment/assign-target", |s, id, _| {
                    pick_agent(s, id);
                });
                for &(id, name) in &targets {
                    menu = menu.item(Item::new(id, name));
                }
                s.open_menu(menu);
            }))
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
    for mark in &ed.comment_ui.markup {
        layer = layer.child(sheet_render::annotations::paint(
            mark,
            [0.0, 0.0],
            z,
            t.selection,
        ));
    }
    let track = &ed.comment_ui.track;
    if let Some(mark) = ed.comment_ui.mark.shape(track).or_else(|| {
        (ed.comment_ui.mark == Mark::Pin && track.len() == 2).then(|| Markup::Box {
            rect: between(track[0], track[1]),
        })
    }) {
        layer = layer.child(sheet_render::annotations::paint(
            &mark,
            [0.0, 0.0],
            z,
            t.selection,
        ));
    }
    if ed.comment_ui.mark == Mark::Text
        && let [from, to] = track.as_slice()
        && let Some(Anchor::Text {
            node_id,
            start,
            end,
            ..
        }) = text_anchor(ed, *from, *to)
    {
        for rect in text_rects(ed, &node_id, start, end) {
            layer = layer.child(sheet_render::annotations::paint(
                &Markup::Highlight { rect },
                [0.0, 0.0],
                z,
                t.selection,
            ));
        }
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
                .w(250.0)
                .padding(10.0)
                .gap(6.0)
                .radius(10.0)
                .fill(t.float)
                .border(1.0, t.border)
                .child(input(t, ed, "comment-pin-draft"))
                .child(composer_buttons(t, ed)),
        );
    }
    layer
}

pub fn panel(t: &Theme, ed: &Editor, review_agents: u8) -> El {
    let mut body = col().w_full().gap(8.0).px(12.0).py(10.0);
    if ed.tool == Tool::Comment {
        let mark_button = |key, title, mark| {
            let button = if ed.comment_ui.mark == mark {
                primary(t, key, title)
            } else {
                ghost(t, key, title)
            };
            button.on_press(move |s: &mut App| {
                if let Some(ed) = s.editor_mut() {
                    ed.comment_ui.mark = mark;
                }
            })
        };
        body = body
            .child(
                row()
                    .gap(4.0)
                    .child(mark_button("comment/point", "Pin", Mark::Pin))
                    .child(mark_button("comment/text-anchor", "Text", Mark::Text))
                    .child(mark_button("comment/arrow", "Arrow", Mark::Arrow))
                    .child(mark_button("comment/box", "Box", Mark::Box)),
            )
            .child(
                row()
                    .gap(4.0)
                    .child(mark_button(
                        "comment/highlight",
                        "Highlight",
                        Mark::Highlight,
                    ))
                    .child(mark_button("comment/freehand", "Freehand", Mark::Freehand)),
            );
        if ed.comment_ui.pending.is_none() && ed.comment_ui.active.is_none() {
            body = body.child(
                label(
                    "Click to pin feedback. Drag an area or use Text to select words.",
                    ty::XS,
                    t.muted_fg,
                )
                .wrap()
                .w_full(),
            );
        }
    }
    let resolved = ed.comments.iter().filter(|c| c.resolved_at.is_some()).count();
    let open = ed.comments.len() - resolved;
    body = body.child(segmented(t, "comments/status", vec![
        Seg { id: "open".into(), icon: None, label: format!("Open {open}"), help: None },
        Seg { id: "resolved".into(), icon: None, label: format!("Resolved {resolved}"), help: None },
    ], if ed.show_resolved { "resolved" } else { "open" }, |s, id, _| {
        if let Some(ed) = s.editor_mut() {
            ed.show_resolved = id == "resolved";
        }
    })).child(ghost(t, "comments/page-filter", if ed.comment_ui.shown_page_only {
        "This page ▾"
    } else {
        "All pages ▾"
    }).on_press(|s: &mut App| {
        use crate::menu::{Item, Menu};
        s.open_menu(Menu::new("comments/page-filter", |s, id, _| {
            if let Some(ed) = s.editor_mut() {
                ed.comment_ui.shown_page_only = id == "page";
            }
        })
        .item(Item::new("all", "All pages"))
        .item(Item::new("page", "This page")));
    }));
    if ed.comments.len() > 1 {
        body = body.child(field_input(
            t,
            text_input(&ed.comment_ui.filter, ty::SM)
                .key("comment-filter")
                .label("Filter comments")
                .w_full()
                .color(t.ink)
                .placeholder("Filter by author, agent, or status", t.muted_fg)
                .on_edit(|s: &mut App| s.editor_edit(|e| Some(&mut e.comment_ui.filter))),
            "comment-filter",
        ));
    }
    if !ed.comment_ui.marked.is_empty() {
        let options = [
            ("any", "Any"),
            ("claude", "Claude"),
            ("codex", "Codex"),
            ("cursor", "Cursor"),
        ]
        .map(|(id, label)| Seg {
            id: id.into(),
            icon: None,
            label: label.into(),
            help: None,
        });
        let agent = ed.comment_ui.batch_target.as_deref().unwrap_or("any");
        body = body.child(segmented(
            t,
            "comments/agent",
            Vec::from(options),
            agent,
            |s, id, _| {
                pick_agent(s, id);
            },
        ));
        let agent = agent.to_owned();
        body = body.child(
            primary(
                t,
                "comments/send",
                format!("Send {} to agent", ed.comment_ui.marked.len()),
            )
            .on_press(move |s: &mut App| s.with_editor(|e, db| e.assign_marked(db, &agent))),
        );
    }
    let mut any = false;
    let filter = ed.comment_ui.filter.text.trim().to_ascii_lowercase();
    for (number, c) in ed.comments.iter().enumerate().rev() {
        if c.resolved_at.is_some() != ed.show_resolved
            || (ed.comment_ui.shown_page_only && page_at(ed, &c.anchor) != ed.page)
            || (!filter.is_empty()
                && !author(&c.author).to_ascii_lowercase().contains(&filter)
                && !c.status.kind().contains(&filter)
                && !c
                    .status
                    .agent()
                    .is_some_and(|agent| agent.to_ascii_lowercase().contains(&filter))
                && !state_text(&c.status).to_ascii_lowercase().contains(&filter))
        {
            continue;
        }
        any = true;
        body = body.child(thread(t, ed, c, number + 1, review_agents));
    }
    if !any {
        body = body.child(label(
            if ed.show_resolved {
                "No resolved comments."
            } else {
                "Press C and click anywhere to leave feedback. Assign it to an agent and review the fix before it lands."
            },
            ty::XS,
            t.muted_fg,
        ).wrap().w_full());
    }
    col()
        .key("comments")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .child(body)
}

fn thread(t: &Theme, ed: &Editor, c: &Comment, number: usize, review_agents: u8) -> El {
    let id = c.id.clone();
    let pick = id.clone();
    let focused = ed.comment_ui.active.as_deref() == Some(&id);
    let removed = matches!(c.anchor, Anchor::Node { .. } | Anchor::Text { .. })
        && !ed.doc.nodes.contains_key(&c.node_id);
    let title = if removed {
        format!("{number} · {} · Layer removed", c.node_label)
    } else {
        format!("{number} · {}", c.node_label)
    };
    let mut card = col()
        .key(format!("comment/{id}"))
        .w_full()
        .gap(6.0)
        .padding(10.0)
        .radius(8.0)
        .fill(t.well)
        .border(if focused { 1.0 } else { 0.0 }, t.line)
        .child(
            row()
                .w_full()
                .gap(6.0)
                .items_center()
                .child(
                    ghost(t, &format!("comment/open/{id}"), title)
                        .min_w(0.0)
                        .grow(1.0)
                        .on_press(move |s: &mut App| {
                            s.with_editor(|e, db| e.open_comment(db, &pick))
                        }),
                )
                .child(label(state_text(&c.status), ty::XS, tint(t, &c.status)).truncate()),
        );
    if !focused {
        return card
            .child(label(c.body.clone(), ty::SM, t.ink).wrap().w_full())
            .child(label(
                format!("{} · {}", author(&c.author), ago(c.created_at)),
                ty::XS,
                t.muted_fg,
            ));
    }
    for message in &c.messages {
        card = card.child(message_view(t, &c.id, message));
    }
    let editing = ed.comment_ui.editing.is_some();
    let reply_id = id.clone();
    let input = text_input(&ed.comment_ui.reply, ty::SM)
        .key("comment-reply")
        .label(if editing { "Edit message" } else { "Reply" })
        .w_full()
        .color(t.ink)
        .placeholder(if editing { "Edit message" } else { "Reply" }, t.muted_fg)
        .on_edit(|s: &mut App| s.editor_edit(|e| Some(&mut e.comment_ui.reply)))
        .on_submit(move |s: &mut App, _| s.with_editor(|e, db| e.reply_comment(db, &reply_id)));
    card = card.child(field_input(t, input, "comment-reply"));
    let reply = id.clone();
    let mut compose_actions = row().gap(6.0).child(
        ghost(
            t,
            "comment/reply",
            if editing { "Save edit" } else { "Reply" },
        )
        .on_press(move |s: &mut App| s.with_editor(|e, db| e.reply_comment(db, &reply))),
    );
    if editing {
        compose_actions = compose_actions.child(
            ghost(t, "comment/edit-cancel", "Cancel edit").on_press(|s: &mut App| {
                if let Some(ed) = s.editor_mut() {
                    ed.comment_ui.reply = TextEdit::new("");
                    ed.comment_ui.editing = None;
                }
            }),
        );
    }
    card = card.child(compose_actions);
    card = card.child(activity(t, ed, c));
    if let Status::Proposed { branch_id, .. } = &c.status {
        card = card.child(proposal_navigation(t, ed, c, branch_id));
        let (compare, apply, discard, context_id) = (
            branch_id.clone(),
            branch_id.clone(),
            branch_id.clone(),
            id.clone(),
        );
        card = card.child(
            row()
                .gap(4.0)
                .child(
                    ghost(t, "comment/compare", "Compare").on_press(move |s: &mut App| {
                        s.with_editor(|e, db| {
                            if let Err(error) = e.compare_comment_fix(db, &context_id, &compare) {
                                e.status = Some(error);
                            }
                        })
                    }),
                )
                .child(
                    primary(t, "comment/apply", "Apply").on_press(move |s: &mut App| {
                        s.with_editor(|e, db| e.apply_comment_fix(db, &apply))
                    }),
                )
                .child(
                    ghost(t, "comment/discard", "Discard").on_press(move |s: &mut App| {
                        s.with_editor(|e, db| e.discard_comment_fix(db, &discard))
                    }),
                ),
        );
        if let Some(c) = &ed.comment_ui.comparison {
            let split = ed.comment_ui.split;
            // Both captures cover the same page rectangle. Clip one over the other at the split.
            let width = 230.0;
            let (w, h) = c.before.size();
            let height = (width * h as f32 / w.max(1) as f32).min(320.0);
            let revealed = width * split;
            card = card
                .child(
                    el().w(width)
                        .h(height)
                        .clip_rounded(6.0)
                        .child(
                            el().absolute(0.0, 0.0)
                                .size(width, height)
                                .pixels(&c.before),
                        )
                        .child(
                            el().absolute(0.0, 0.0)
                                .size(revealed, height)
                                .clip_rounded(0.0)
                                .child(
                                    el().absolute(0.0, 0.0).size(width, height).pixels(&c.after),
                                ),
                        ),
                )
                .child(slider(
                    t,
                    "comment/split",
                    "Before and after",
                    format!("{}% after", (split * 100.0).round()),
                    split,
                    |s, v, _, _| {
                        if let Some(ed) = s.editor_mut() {
                            ed.comment_ui.split = v;
                        }
                    },
                ));
        }
    } else {
        let resolved = c.resolved_at.is_some();
        let resolve = id.clone();
        let delete = id.clone();
        let mut actions = row()
            .gap(4.0)
            .child(
                ghost(
                    t,
                    "comment/resolve",
                    if resolved { "Reopen" } else { "Resolve" },
                )
                .on_press(move |s: &mut App| {
                    s.with_editor(|e, db| e.resolve_comment(db, &resolve, !resolved))
                }),
            )
            .child(
                ghost(
                    t,
                    "comment/delete",
                    if resolved { "Delete" } else { "Dismiss" },
                )
                .on_press(move |s: &mut App| {
                    s.with_editor(|e, db| {
                        if resolved {
                            e.delete_comment(db, &delete);
                        } else {
                            match db.dismiss_comment(&e.design.id, &delete) {
                                Ok(()) => e.show_resolved = true,
                                Err(error) => e.status = Some(error.to_string()),
                            }
                            e.refresh_comments(db);
                        }
                    })
                }),
            );
        if matches!(c.status, Status::Open | Status::Assigned { .. }) {
            if review_agents != 0 && ed.comment_ui.running.is_none() {
                card = card.child(launch_controls(t, ed, &id, review_agents));
            }
            let direct = c.allow_direct;
            let direct_id = id.clone();
            card = card.child(
                ghost(
                    t,
                    "comment/direct",
                    if direct {
                        "Require branch review"
                    } else {
                        "Allow direct fix"
                    },
                )
                .help("Allow an agent to fix this comment on the main design")
                .on_press(move |s: &mut App| {
                    s.with_editor(|e, db| {
                        if let Err(error) =
                            db.set_comment_direct_fix(&e.design.id, &direct_id, !direct)
                        {
                            e.status = Some(error.to_string());
                        }
                        e.refresh_comments(db);
                    })
                }),
            );
            let picked = ed.comment_ui.marked.contains(&id);
            actions = actions.child(
                ghost(
                    t,
                    "comment/mark",
                    if picked { "Unselect" } else { "Select" },
                )
                .help("Select this thread for batch assignment")
                .on_press(move |s: &mut App| {
                    if let Some(e) = s.editor_mut() {
                        if picked {
                            e.comment_ui.marked.retain(|other| other != &id);
                        } else {
                            e.comment_ui.marked.push(id.clone());
                        }
                    }
                }),
            );
        }
        card = card.child(actions);
    }
    card
}

fn proposal_navigation(t: &Theme, ed: &Editor, c: &Comment, branch: &str) -> El {
    let list: Vec<_> = ed
        .comments
        .iter()
        .filter(
            |other| matches!(&other.status, Status::Proposed { branch_id, .. } if branch_id == branch),
        )
        .collect();
    let Some(i) = list.iter().position(|other| other.id == c.id) else {
        return el();
    };
    if list.len() < 2 {
        return el();
    }
    let step = |key: &str, title, id: String| {
        let branch = branch.to_owned();
        ghost(t, key, title).on_press(move |s: &mut App| {
            s.with_editor(|e, db| {
                e.open_comment(db, &id);
                if let Err(error) = e.compare_comment_fix(db, &id, &branch) {
                    e.status = Some(error);
                }
            })
        })
    };
    let mut controls = row().items_center().gap(5.0).child(label(
        format!("Fix {} of {}", i + 1, list.len()),
        ty::XS,
        t.muted_fg,
    ));
    if i > 0 {
        controls = controls.child(step(
            "comment/previous-fix",
            "Previous",
            list[i - 1].id.clone(),
        ));
    }
    if i + 1 < list.len() {
        controls = controls.child(step("comment/next-fix", "Next", list[i + 1].id.clone()));
    }
    controls
}

fn activity(t: &Theme, ed: &Editor, c: &Comment) -> El {
    let shown = ed
        .comment_ui
        .activity
        .as_ref()
        .filter(|(id, _)| id == &c.id);
    let id = c.id.clone();
    let open = shown.is_some();
    let mut view = col().w_full().gap(5.0).child(
        ghost(
            t,
            "comment/activity",
            if open { "Hide activity" } else { "Activity" },
        )
        .on_press(move |s: &mut App| {
            s.with_editor(|e, db| {
                if open {
                    e.comment_ui.activity = None;
                } else {
                    match db.comment_activity(&e.design.id, &id) {
                        Ok(rows) => e.comment_ui.activity = Some((id.clone(), rows)),
                        Err(error) => e.status = Some(error.to_string()),
                    }
                }
            })
        }),
    );
    if let Some((_, events)) = shown {
        for event in events {
            let kind = event.event["kind"].as_str().unwrap_or_default();
            let label_text = match kind {
                "posted" => "Posted a message".into(),
                "edited" => "Edited a message".into(),
                "status" => format!(
                    "Status changed to {}",
                    event.event["current"]["kind"].as_str().unwrap_or("open")
                ),
                "reaction" if event.event["agrees"] == true => "Agreed".into(),
                "reaction" => "Removed agreement".into(),
                "directFix" if event.event["allowed"] == true => "Allowed a direct fix".into(),
                "directFix" => "Required branch review".into(),
                _ => continue,
            };
            let mut entry = col()
                .w_full()
                .gap(3.0)
                .child(
                    label(
                        format!("{} · {}", author(&event.author), label_text),
                        ty::XS,
                        t.ink,
                    )
                    .wrap()
                    .w_full(),
                )
                .child(label(ago(event.created_at), ty::XS, t.muted_fg));
            if kind == "edited"
                && let Some(previous) = event.event["previous"].as_str()
            {
                entry = entry
                    .child(label("Previous text", ty::XS, t.muted_fg))
                    .child(label(previous.to_owned(), ty::XS, t.ink).wrap().w_full());
            }
            view = view.child(entry);
        }
    }
    view
}

fn launch_controls(t: &Theme, ed: &Editor, id: &str, allowed: u8) -> El {
    if let Some(pending) = ed.comment_ui.launch.as_ref().filter(|p| p.thread == id) {
        return col()
            .w_full()
            .gap(6.0)
            .child(
                label(pending.invocation(), ty::MONO_XS, t.muted_fg)
                    .wrap()
                    .w_full(),
            )
            .child(
                row()
                    .gap(6.0)
                    .child(
                        primary(
                            t,
                            "comment/run-cli",
                            format!("Run {}", pending.agent.label()),
                        )
                        .on_press(|s: &mut App| {
                            let allowed = s.prefs.review_agents;
                            s.with_editor(|e, db| e.run_review_cli(db, allowed));
                        }),
                    )
                    .child(
                        ghost(t, "comment/cancel-cli", "Cancel").on_press(|s: &mut App| {
                            if let Some(e) = s.editor_mut() {
                                e.comment_ui.launch = None;
                            }
                        }),
                    ),
            );
    }
    let mut line = row()
        .gap(4.0)
        .items_center()
        .child(label("Fix with", ty::XS, t.muted_fg));
    for agent in crate::review_cli::SUPPORTED
        .into_iter()
        .filter(|a| allowed & crate::review_cli::bit(*a) != 0)
    {
        let id = id.to_owned();
        let name = if agent == sheet_setup::Agent::ClaudeCode {
            "Claude"
        } else {
            agent.label()
        };
        line = line.child(
            ghost(t, &format!("comment/fix-with/{}", agent.id()), name).on_press(
                move |s: &mut App| {
                    s.with_editor(|e, db| {
                        let ready = db
                            .comment(&e.design.id, &id)
                            .map_err(|error| error.to_string())
                            .and_then(|comment| {
                                let ids = match comment.status.batch_id() {
                                    Some(batch) => db
                                        .comment_batch(&e.design.id, batch)
                                        .map_err(|error| error.to_string())?,
                                    None => vec![id.clone()],
                                };
                                crate::review_cli::Launch::prepare(agent, &e.design.id, &id, ids)
                            });
                        match ready {
                            Ok(launch) => e.comment_ui.launch = Some(launch),
                            Err(error) => e.status = Some(error),
                        }
                    });
                },
            ),
        );
    }
    line
}

fn message_view(t: &Theme, thread: &str, message: &sheet_db::comments::Message) -> El {
    let thread = thread.to_owned();
    let who = format!(
        "{} · {}{}",
        author(&message.author),
        ago(message.created_at),
        if message.edited_at.is_some() {
            " · Edited"
        } else {
            ""
        }
    );
    let agrees = message.agreements.iter().any(|author| author == "user");
    let reaction = if message.agreements.is_empty() {
        "Agree".into()
    } else {
        format!("Agree · {}", message.agreements.len())
    };
    let id = message.id.clone();
    let mut footer = row().gap(3.0).child(
        ghost(t, &format!("comment/agree/{id}"), reaction)
            .fill(if agrees { t.hover } else { Color::TRANSPARENT })
            .on_press(move |s: &mut App| {
                s.with_editor(|e, db| {
                    if let Err(error) =
                        db.set_comment_agreement(&e.design.id, &thread, &id, "user", !agrees)
                    {
                        e.status = Some(error.to_string());
                    }
                    e.refresh_comments(db);
                })
            }),
    );
    if message.author == "user" {
        let id = message.id.clone();
        let text = message.body.clone();
        footer = footer.child(ghost(t, &format!("comment/edit/{id}"), "Edit").on_press_tx(
            move |s: &mut App, tx: &mut Tx| {
                if let Some(ed) = s.editor_mut() {
                    ed.comment_ui.editing = Some(id.clone());
                    ed.comment_ui.reply = TextEdit::new(&text);
                    tx.focus("comment-reply", false);
                }
            },
        ));
    }
    col()
        .key(format!("comment/message/{}", message.id))
        .w_full()
        .padding(6.0)
        .gap(3.0)
        .radius(5.0)
        .fill(t.card)
        .child(label(who, ty::XS, t.muted_fg))
        .child(label(message.body.clone(), ty::SM, t.ink).wrap().w_full())
        .child(footer)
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
    fn comment_batch_five_pins_have_distinct_before_and_after_views_in_one_proposal() {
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
        for frame in &frames {
            let [x, y, w, h] = ed.displayed_rect(frame).expect("frame rectangle");
            ed.comment_ui.pending = Some(point_anchor(&ed, [x + w / 2.0, y + h / 2.0]));
            ed.comment_draft = TextEdit::new("Change the frame background");
            ed.save_comment(&db, false);
        }
        let threads = ed.comment_ui.marked.clone();
        assert_eq!(threads.len(), 5);
        ed.assign_marked(&db, "claude");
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
        let before = db.get(&design.id).expect("main before apply");
        let (_, _, after) = db
            .draft(&design.id, &branch.id)
            .expect("branch before apply");
        let mut x_origins = Vec::new();
        let mut rendered_colors = Vec::new();
        for id in &threads {
            let thread = db.comment(&design.id, id).expect("batch member");
            let [old, new] = review_crops(&before.document, &after, &thread.anchor, &ed.images)
                .expect("per-thread crop");
            assert_eq!(old, new);
            x_origins.push(old.rect[0].round() as i32);
            match ed.compare_comment_fix(&db, id, &branch.id) {
                Ok(()) => {
                    let compare = ed.comment_ui.comparison.as_ref().expect("rendered preview");
                    let sample = |p: &rune::Pixels| {
                        p.with_rgba(|w, h, data| {
                            let i = ((h / 2 * w + w / 2) * 4) as usize;
                            data[i..i + 4].to_vec()
                        })
                        .expect("preview pixels")
                    };
                    let after = sample(&compare.after);
                    assert_ne!(sample(&compare.before), after);
                    rendered_colors.push(after);
                }
                Err(error)
                    if std::env::var_os("RUNE_ALLOW_NO_GPU").is_some()
                        && error.contains("No GPU") => {}
                Err(error) => panic!("preview: {error}"),
            }
        }
        x_origins.sort_unstable();
        x_origins.dedup();
        assert_eq!(x_origins.len(), 5);
        if !rendered_colors.is_empty() {
            rendered_colors.sort_unstable();
            rendered_colors.dedup();
            assert_eq!(rendered_colors.len(), 5);
        }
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
        ed.save_comment(&db, false);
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
