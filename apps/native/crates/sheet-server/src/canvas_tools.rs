//! The tools that make agents fast on the canvas: write HTML in one call, read what the person
//! selected, a compact outline instead of the whole document, the styles that actually apply,
//! a text change without a transaction, components with their props, and code out.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use serde_json::{Value, json};
use sheet_db::now_ms;
use sheet_layout::Layout;
use sheet_model::code::{Lang, Styling};
use sheet_model::html::Target;
use sheet_model::{Document, Node, NodeId, Operation, Override, PropKind, PropValue};

use crate::tools::{Ctx, Out, ToolError, apply_ops, design_images, iso, load, opt_str, str_arg};

const MAX_OUTLINE_LINES: usize = 1_500;
const MAX_STYLE_NODES: usize = 20;

type Laid = Rc<(sheet_css::StyledTree, Layout)>;

thread_local! {
    /// This worker's last page layout, with the shared document it lays out (held, so that
    /// address can't name another document while the entry lives). Documents come from the
    /// revision-checked cache in `load`, so outline and style reads of an unchanged design
    /// lay out nothing. Keyed on the asset table's stamp too: an image deleted or added
    /// changes sizes without a new revision. One entry: a large page's layout runs to megabytes.
    static LAID: RefCell<Option<(Arc<Document>, Option<NodeId>, i64, Laid)>> = const { RefCell::new(None) };
}

/// Layouts per page, computed on first use.
struct Boxes<'d> {
    doc: &'d Arc<Document>,
    db: &'d sheet_db::Db,
    /// Images read for this request, with the asset stamp they were read under.
    images: Option<(Option<i64>, sheet_render::Images)>,
    pages: HashMap<Option<NodeId>, Laid>,
}

impl<'d> Boxes<'d> {
    fn new(doc: &'d Arc<Document>, db: &'d sheet_db::Db) -> Self {
        Boxes { doc, db, images: None, pages: HashMap::new() }
    }

    /// `[x, y, width, height]` of `id`'s border box, rounded to the pixel.
    fn rect(&mut self, id: &str) -> Option<[f32; 4]> {
        let page = sheet_render::page_of(self.doc, id);
        let laid = self.page(&page);
        let layout = &laid.1;
        let b = layout.by_node.get(id).and_then(|i| layout.boxes.get(*i))?;
        Some(b.rect.map(f32::round))
    }

    fn page(&mut self, page: &Option<NodeId>) -> Laid {
        if let Some(laid) = self.pages.get(page) {
            return laid.clone();
        }
        // Without a stamp, nothing is reused.
        let stamp = self.db.asset_stamp().ok();
        let kept = LAID.with_borrow(|kept| {
            kept.as_ref().filter(|(doc, p, s, _)| Arc::ptr_eq(doc, self.doc) && p == page && Some(*s) == stamp).map(|(.., laid)| laid.clone())
        });
        let laid = kept.unwrap_or_else(|| {
            // Images read under another stamp may show a deleted or replaced asset.
            if self.images.as_ref().is_none_or(|(s, _)| *s != stamp) {
                self.images = Some((stamp, design_images(self.db, self.doc)));
            }
            let images = self.images.as_ref().map(|(_, images)| images.clone()).unwrap_or_default();
            let ((laid, external), failed) = sheet_render::Images::failing(|| sheet_render::Images::external(|| sheet_render::lay_out(self.doc, page, &images)));
            let laid = Rc::new(laid);
            // Kept only when it rests on the database alone: not when an image failed to read
            // (the next read retries) or came from a file or URL (it can change unseen).
            LAID.set(stamp.filter(|_| !failed && !external).map(|s| (self.doc.clone(), page.clone(), s, laid.clone())));
            laid
        });
        self.pages.insert(page.clone(), laid.clone());
        laid
    }
}

fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.to_owned() } else { format!("{}…", s.chars().take(n).collect::<String>()) }
}

/// The instance `id` is the root of, as an agent reads it: component and prop values.
fn instance_json(doc: &Document, id: &str) -> Value {
    let Some(inst) = doc.instance_rooted_at(id) else { return Value::Null };
    let component = doc.components.get(&inst.component_id);
    json!({
        "instanceId": inst.id,
        "componentId": inst.component_id,
        "component": component.map(|c| c.name.clone()),
        "props": inst.props,
    })
}

impl Ctx<'_> {
    pub fn write_html(&self, args: &Value) -> Out {
        let html = str_arg(args, "html")?;
        let design = str_arg(args, "designId")?;
        let draft = opt_str(args, "draftId");
        let (doc, read_at) = load(self.db, design, draft)?;
        let target = match (opt_str(args, "replaceId"), opt_str(args, "parentId"), opt_str(args, "pageId")) {
            (Some(id), _, _) => Target::Replace { id },
            (None, Some(p), _) => Target::Append { parent: Some(p) },
            (None, None, Some(page)) if doc.is_page_node(page) => Target::Append { parent: Some(page) },
            (None, None, Some(page)) => return Err(ToolError(format!("`{page}` is not a page of this design; call listPages for page ids. Nothing was written."))),
            (None, None, None) => Target::Append { parent: None },
        };
        let plan = doc.import_html(html, target).map_err(ToolError)?;
        let label = opt_str(args, "label").unwrap_or("Write HTML");
        let (revision, changed) = apply_ops(self.db, design, draft, read_at, label, plan.operations, &self.agent.name)?;
        Ok(json!({
            "applied": true, "revision": revision, "rootIds": plan.roots,
            "nodes": plan.node_count, "rules": plan.rule_count, "changedNodes": changed.len(),
            "warnings": plan.warnings,
        }))
    }

    pub fn get_selection(&self, args: &Value) -> Out {
        let Some((focus, at)) = self.db.editor_focus()? else {
            return Ok(json!({ "open": false, "note": "No design has been open in Sheet yet. Ask the person to open one, or pass a designId to other tools." }));
        };
        let mut note = None;
        if let Some(asked) = opt_str(args, "designId")
            && asked != focus.design_id
        {
            note = Some(format!("The person has design {} open, not {asked}; this is their selection there.", focus.design_id));
        }
        // A branch that was closed since falls back to Main.
        let (doc, revision, draft) = match load(self.db, &focus.design_id, focus.draft_id.as_deref()) {
            Ok((d, r)) => (d, r, focus.draft_id.clone()),
            Err(_) => {
                let (d, r) = load(self.db, &focus.design_id, None)?;
                (d, r, None)
            }
        };
        let mut boxes = Boxes::new(&doc, self.db);
        let nodes: Vec<Value> = focus
            .selection
            .iter()
            .filter(|id| doc.nodes.contains_key(*id))
            .map(|id| {
                let node = &doc.nodes[id];
                json!({
                    "id": id,
                    "name": doc.layer_name(id),
                    "kind": if matches!(node, Node::Text(_)) { "text" } else { "element" },
                    "tag": node.as_element().map(|e| e.tag.clone()),
                    "parentId": node.parent_id(),
                    "box": boxes.rect(id),
                    "instance": instance_json(&doc, id),
                    "html": clip(&doc.portable_node_html(id), 4_000),
                })
            })
            .collect();
        let name = self.db.get(&focus.design_id).map(|r| r.summary.name).unwrap_or_default();
        let secs = (now_ms() - at) / 1000;
        Ok(json!({
            "open": true, "designId": focus.design_id, "name": name, "draftId": draft, "pageId": focus.page_id,
            "revision": revision, "selection": nodes, "updatedAt": iso(at), "secondsAgo": secs, "note": note,
        }))
    }

    pub fn get_tree_summary(&self, args: &Value) -> Out {
        let design = str_arg(args, "designId")?;
        let (doc, revision) = load(self.db, design, opt_str(args, "draftId"))?;
        let depth = args.get("depth").and_then(Value::as_u64).unwrap_or(8).clamp(1, 40) as usize;
        let roots = match opt_str(args, "rootId") {
            Some(r) if doc.nodes.contains_key(r) => vec![r.to_owned()],
            Some(r) => return Err(ToolError(format!("Node \"{r}\" is not in this design; omit rootId for Page 1, or pass a pageId or frame id."))),
            None => doc.visible_roots(&None),
        };
        let index = doc.index();
        let mut boxes = Boxes::new(&doc, self.db);
        let bound = doc.bound_index();
        let slots = doc.live_slots();
        let mut lines = Vec::new();
        let mut truncated = false;
        // (id, depth); instance content is summarized by its props, slot content stays visible.
        let mut stack: Vec<(NodeId, usize)> = roots.iter().rev().map(|r| (r.clone(), 0)).collect();
        while let Some((id, d)) = stack.pop() {
            if lines.len() >= MAX_OUTLINE_LINES {
                truncated = true;
                break;
            }
            let pad = "  ".repeat(d);
            let size = boxes.rect(&id).map(|r| format!(" {}×{}", r[2], r[3])).unwrap_or_default();
            match doc.nodes.get(&id) {
                Some(Node::Text(t)) => lines.push(format!("{pad}\"{}\" #{id}", clip(t.text.trim(), 60))),
                Some(Node::Element(e)) => {
                    if let Some(inst) = doc.instance_rooted_at(&id) {
                        let cname = doc.components.get(&inst.component_id).map_or("?", |c| c.name.as_str());
                        let props: Vec<String> = inst.props.iter().map(|(k, v)| match v {
                            PropValue::Bool(b) => format!("{k}={b}"),
                            PropValue::Text(s) => format!("{k}=\"{}\"", clip(s, 30)),
                        }).collect();
                        lines.push(format!("{pad}<{cname}{}> #{id}{size} (instance)", if props.is_empty() { String::new() } else { format!(" {}", props.join(" ")) }));
                        // Only slot content is the instance's own.
                        let mut todo = vec![id.clone()];
                        let mut slot_kids = Vec::new();
                        while let Some(n) = todo.pop() {
                            for k in index.children(&n) {
                                if slots.contains(k) {
                                    slot_kids.push(k.clone());
                                } else if bound.contains_key(k) {
                                    todo.push(k.clone());
                                }
                            }
                        }
                        if d + 1 < depth {
                            for s in slot_kids.iter().rev() {
                                lines.push(format!("{pad}  [slot] #{s}"));
                                for k in index.children(s).iter().rev() {
                                    stack.push((k.clone(), d + 2));
                                }
                            }
                        }
                        continue;
                    }
                    let name = e.attributes.get(sheet_model::NAME_ATTRIBUTE).or_else(|| e.attributes.get(sheet_model::PAGE_ATTRIBUTE)).map(|n| format!(" \"{n}\"")).unwrap_or_default();
                    let class = e.attributes.get("class").map(|c| format!(".{}", c.split_whitespace().collect::<Vec<_>>().join("."))).unwrap_or_default();
                    let layout = match (e.styles.get("display").map(String::as_str), e.styles.get("flex-direction").map(String::as_str)) {
                        (Some("flex" | "inline-flex"), Some("column")) => " flex-col",
                        (Some("flex" | "inline-flex"), _) => " flex-row",
                        (Some("grid"), _) => " grid",
                        _ => "",
                    };
                    let kids = index.children(&id);
                    // An element holding one text shows it inline.
                    let inline_text = match kids {
                        [only] => match doc.nodes.get(only) {
                            Some(Node::Text(t)) => Some(format!(" \"{}\"", clip(t.text.trim(), 60))),
                            _ => None,
                        },
                        _ => None,
                    };
                    let more = if d + 1 >= depth && !kids.is_empty() && inline_text.is_none() { format!(" (+{} children)", kids.len()) } else { String::new() };
                    lines.push(format!("{pad}<{}{class}>{name} #{id}{size}{layout}{}{more}", e.tag, inline_text.clone().unwrap_or_default()));
                    if inline_text.is_none() && d + 1 < depth {
                        for k in kids.iter().rev() {
                            stack.push((k.clone(), d + 1));
                        }
                    }
                }
                None => {}
            }
        }
        let pages: Vec<Value> = doc.pages().into_iter().map(|p| json!({ "pageId": p.id, "name": p.name })).collect();
        Ok(json!({ "revision": revision, "outline": lines.join("\n"), "truncated": truncated, "pages": pages }))
    }

    pub fn get_computed_styles(&self, args: &Value) -> Out {
        let design = str_arg(args, "designId")?;
        let (doc, revision) = load(self.db, design, opt_str(args, "draftId"))?;
        let ids: Vec<String> = args.get("nodeIds").and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect()).unwrap_or_default();
        if ids.is_empty() || ids.len() > MAX_STYLE_NODES {
            return Err(ToolError(format!("Pass nodeIds: 1 to {MAX_STYLE_NODES} element ids. Nothing was read.")));
        }
        let mut by_page: BTreeMap<Option<NodeId>, HashSet<NodeId>> = BTreeMap::new();
        for id in &ids {
            if doc.element(id).is_none() {
                return Err(ToolError(format!("\"{id}\" is not an element of this design; text takes its parent's styles. Nothing was read.")));
            }
            by_page.entry(sheet_render::page_of(&doc, id)).or_default().insert(id.clone());
        }
        let mut boxes = Boxes::new(&doc, self.db);
        let mut out = serde_json::Map::new();
        for (page, set) in by_page {
            let viewport = sheet_render::page_box(&doc, &page);
            let laid = boxes.page(&page);
            let sizes = sheet_render::container_sizes(&laid.0, &laid.1);
            let matched = sheet_css::StyledTree::matched_declarations(&doc, &page, sheet_css::Env { viewport }, &set, &sizes);
            for id in set {
                out.insert(id.clone(), json!({ "styles": matched.get(&id), "box": boxes.rect(&id), "inline": doc.element(&id).map(|e| &e.styles) }));
            }
        }
        Ok(json!({ "revision": revision, "nodes": out }))
    }

    pub fn set_text(&self, args: &Value) -> Out {
        let design = str_arg(args, "designId")?;
        let draft = opt_str(args, "draftId");
        let node = str_arg(args, "nodeId")?;
        let text = args.get("text").and_then(Value::as_str).ok_or_else(|| ToolError("`text` is required (a string). Nothing was changed.".into()))?;
        let (doc, read_at) = load(self.db, design, draft)?;
        // The text node: the node itself, or an element's only text child.
        let target = match doc.nodes.get(node) {
            Some(Node::Text(_)) => node.to_owned(),
            Some(Node::Element(_)) => {
                let index = doc.index();
                match index.children(node) {
                    [only] if matches!(doc.nodes.get(only), Some(Node::Text(_))) => only.clone(),
                    _ => return Err(ToolError(format!("\"{node}\" holds more than one text or other layers; pass the text node's id (getTreeSummary shows it). Nothing was changed."))),
                }
            }
            None => return Err(ToolError(format!("\"{node}\" is not in this design. Nothing was changed."))),
        };
        let op = match doc.bound_index().get(&target).cloned() {
            None => Operation::NodePatch { id: target.clone(), patch: sheet_model::ops::NodePatch::Text { text: text.to_owned() } },
            Some(b) => {
                // A text prop says it best; else the instance overrides that text.
                let inst = &doc.instances[&b.instance];
                let prop = doc.components.get(&inst.component_id).and_then(|c| c.props.iter().find(|p| matches!(&p.kind, PropKind::Text { target } if *target == b.template)));
                match prop {
                    Some(p) => Operation::InstanceSetProps { instance_id: b.instance.clone(), props: BTreeMap::from([(p.name.clone(), Some(PropValue::Text(text.to_owned())))]) },
                    None => Operation::InstanceSetOverride { instance_id: b.instance.clone(), id: target.clone(), value: Override::Text { text: text.to_owned() } },
                }
            }
        };
        let (revision, changed) = apply_ops(self.db, design, draft, read_at, "Set text", vec![op], &self.agent.name)?;
        Ok(json!({ "applied": true, "revision": revision, "textNodeId": target, "changedNodeIds": changed }))
    }

    pub fn list_components(&self, args: &Value) -> Out {
        let design = str_arg(args, "designId")?;
        let (doc, revision) = load(self.db, design, opt_str(args, "draftId"))?;
        let components: Vec<Value> = doc
            .components
            .values()
            .map(|c| {
                let uses = doc.instances.values().filter(|i| i.component_id == c.id).count();
                let root = c.template_root_ids.first().cloned().unwrap_or_default();
                json!({
                    "id": c.id, "name": c.name, "tag": sheet_model::code::pascal(&c.name), "description": c.description,
                    "props": c.props, "instances": uses, "templateRootId": root,
                    "html": clip(&doc.node_html(&root), 3_000),
                })
            })
            .collect();
        Ok(json!({ "revision": revision, "components": components }))
    }

    pub fn export_code(&self, args: &Value) -> Out {
        let design = str_arg(args, "designId")?;
        let (doc, revision) = load(self.db, design, opt_str(args, "draftId"))?;
        let styling = match opt_str(args, "format").unwrap_or("react") {
            "react" => Styling::Inline,
            "tailwind" => Styling::Tailwind,
            other => return Err(ToolError(format!("`format` must be react or tailwind, not \"{other}\". Nothing was exported."))),
        };
        let lang = match opt_str(args, "language").unwrap_or("tsx") {
            "tsx" => Lang::Tsx,
            "jsx" => Lang::Jsx,
            other => return Err(ToolError(format!("`language` must be tsx or jsx, not \"{other}\". Nothing was exported."))),
        };
        if let Some(raw) = opt_str(args, "path") {
            let path = std::path::PathBuf::from(raw);
            if !path.is_absolute() || !path.parent().is_some_and(std::path::Path::is_dir) {
                return Err(ToolError(format!("`path` must be absolute, in a folder that exists, not \"{raw}\". Nothing was exported.")));
            }
            let code = doc.to_react(opt_str(args, "rootId"), styling, lang).map_err(ToolError)?;
            std::fs::write(&path, &code).map_err(|e| ToolError(format!("Could not write {} ({e}). The design is unchanged; pass a path you can write to.", path.display())))?;
            return Ok(json!({ "revision": revision, "path": path.display().to_string(), "bytes": code.len() }));
        }
        let code = doc.to_react(opt_str(args, "rootId"), styling, lang).map_err(ToolError)?;
        Ok(json!({ "revision": revision, "code": code }))
    }
}
