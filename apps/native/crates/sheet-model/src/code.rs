//! Code out: a design (or one frame) as a React module. Components become function
//! components whose props are the component's props; instances become `<Name prop=…>`
//! elements with their slot content as children. Styles come out as inline style objects, or
//! as Tailwind classes.
//!
//! One-way, like every export: the stored model stays nodes and rules.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::components::{PropKind, PropValue};
use crate::{Component, Document, Instance, Namespace, Node, NodeId};

/// How styles come out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Styling {
    /// `style={{ … }}` objects.
    Inline,
    /// Tailwind classes; anything without a utility becomes an arbitrary property class.
    Tailwind,
}

/// The module's language.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    /// TypeScript: typed props.
    Tsx,
    /// Plain JavaScript.
    Jsx,
}

/// The attribute on the element that holds several exported frames; importing unwraps it.
pub const CANVAS_ATTRIBUTE: &str = "data-sheet-canvas";

/// A JS identifier in PascalCase from a layer or component name.
pub fn pascal(name: &str) -> String {
    let mut out = String::new();
    let mut up = true;
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            if out.is_empty() && c.is_ascii_digit() {
                out.push('C');
            }
            out.push(if up { c.to_ascii_uppercase() } else { c });
            up = false;
        } else {
            up = true;
        }
    }
    if out.is_empty() { "Component".into() } else { out }
}

fn camel(css: &str) -> String {
    if css.starts_with("--") {
        return css.to_owned();
    }
    let mut out = String::new();
    let mut up = false;
    for (i, c) in css.trim_start_matches('-').chars().enumerate() {
        if c == '-' {
            up = i > 0;
        } else if up {
            out.push(c.to_ascii_uppercase());
            up = false;
        } else {
            out.push(c);
        }
    }
    // Vendor prefixes keep their capital: `-webkit-x` → `WebkitX`.
    if css.starts_with('-') {
        let mut chars = out.chars();
        if let Some(f) = chars.next() {
            return f.to_ascii_uppercase().to_string() + chars.as_str();
        }
    }
    out
}

fn js_string(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into())
}

/// JSX text: plain when safe, else a string expression.
fn jsx_text(s: &str) -> String {
    if s.chars().any(|c| matches!(c, '{' | '}' | '<' | '>' | '&')) || s.starts_with(' ') || s.ends_with(' ') {
        format!("{{{}}}", js_string(s))
    } else {
        s.to_owned()
    }
}

/// The JSX name of an HTML or SVG attribute.
fn jsx_attr(name: &str, svg: bool) -> String {
    match name {
        "class" => "className".into(),
        "for" => "htmlFor".into(),
        "tabindex" => "tabIndex".into(),
        "readonly" => "readOnly".into(),
        "maxlength" => "maxLength".into(),
        "colspan" => "colSpan".into(),
        "rowspan" => "rowSpan".into(),
        "srcset" => "srcSet".into(),
        "crossorigin" => "crossOrigin".into(),
        "autocomplete" => "autoComplete".into(),
        "contenteditable" => "contentEditable".into(),
        "xlink:href" => "xlinkHref".into(),
        n if n.starts_with("data-") || n.starts_with("aria-") => n.to_owned(),
        n if svg && n.contains('-') => camel(n),
        n => n.to_owned(),
    }
}

fn style_object(styles: &BTreeMap<String, String>) -> String {
    let pairs: Vec<String> = styles
        .iter()
        .map(|(k, v)| {
            let key = camel(k);
            let key = if key.chars().all(|c| c.is_ascii_alphanumeric()) { key } else { js_string(&key) };
            format!("{key}: {}", js_string(v))
        })
        .collect();
    format!("{{ {} }}", pairs.join(", "))
}

struct Writer<'d> {
    doc: &'d Document,
    styling: Styling,
    lang: Lang,
    /// Component id → its JSX name.
    names: HashMap<String, String>,
    /// Components to define, found while writing.
    used: BTreeSet<String>,
    index: crate::Index,
    /// Top-level frames being exported: their canvas placement is left out.
    frames: BTreeSet<NodeId>,
    play_ids: bool,
}

impl Writer<'_> {
    fn attrs(&self, e: &crate::ElementNode, extra: &[(String, String)], style_prop: Option<&str>) -> String {
        let svg = e.namespace == Namespace::Svg;
        let mut parts: Vec<String> = Vec::new();
        let mut class = e.attributes.get("class").cloned().unwrap_or_default();
        if self.play_ids && !extra.iter().any(|(key, _)| key == crate::interactions::ID_ATTRIBUTE) {
            parts.push(format!("{}={}", crate::interactions::ID_ATTRIBUTE, js_string(&e.id)));
            if let Some(value) = e.attributes.get(crate::interactions::ATTRIBUTE) {
                parts.push(format!("{}={{{}}}", crate::interactions::ATTRIBUTE, js_string(value)));
            }
        }
        for (k, v) in &e.attributes {
            if k == "class" || k == crate::NAME_ATTRIBUTE || k == crate::PAGE_ATTRIBUTE || k.starts_with("data-sheet") || extra.iter().any(|(x, _)| x == k) {
                continue;
            }
            // Real Tailwind brings its own base styles.
            if k == crate::tailwind::MARK && self.styling == Styling::Tailwind {
                continue;
            }
            parts.push(format!("{}={}", jsx_attr(k, svg), js_string(v)));
        }
        for (k, expr) in extra {
            parts.push(format!("{}={{{expr}}}", jsx_attr(k, svg)));
        }
        match self.styling {
            Styling::Tailwind if !e.styles.is_empty() => {
                let tw = crate::tailwind::classes(&crate::glass::web_styles(&e.styles));
                class = if class.is_empty() { tw } else { format!("{class} {tw}") };
                if let Some(s) = style_prop {
                    parts.push(format!("style={{{s}}}"));
                }
            }
            Styling::Inline if !e.styles.is_empty() => parts.push(match style_prop {
                Some(s) => format!("style={{{{ ...{}, ...{s} }}}}", style_object(&crate::glass::web_styles(&e.styles))),
                None => format!("style={{{}}}", style_object(&crate::glass::web_styles(&e.styles))),
            }),
            _ => {
                if let Some(s) = style_prop {
                    parts.push(format!("style={{{s}}}"));
                }
            }
        }
        if !class.is_empty() {
            parts.insert(0, format!("className={}", js_string(&class)));
        }
        if parts.is_empty() { String::new() } else { format!(" {}", parts.join(" ")) }
    }

    fn name_of(&mut self, component: &str) -> String {
        self.used.insert(component.to_owned());
        self.names.get(component).cloned().unwrap_or_else(|| "Component".into())
    }

    /// An instance as `<Name prop=…>slot content</Name>`.
    fn instance(&mut self, inst: &Instance, depth: usize, out: &mut String) {
        let Some(component) = self.doc.components.get(&inst.component_id).cloned() else { return };
        let name = self.name_of(&component.id);
        let pad = "  ".repeat(depth);
        let mut attrs = Vec::new();
        for p in &component.props {
            match (&p.kind, inst.props.get(&p.name)) {
                (_, Some(PropValue::Bool(true))) => attrs.push(p.name.clone()),
                (_, Some(PropValue::Bool(false))) => attrs.push(format!("{}={{false}}", p.name)),
                (_, Some(PropValue::Text(s))) => attrs.push(format!("{}={}", p.name, js_string(s))),
                _ => {}
            }
        }
        if self.play_ids {
            let map = inst.bindings.iter().filter_map(|(live, template)| {
                let node = self.doc.element(live)?;
                let interactions = node.attributes.get(crate::interactions::ATTRIBUTE);
                let mut metadata = serde_json::json!({ "id": node.id });
                if let Some(interactions) = interactions {
                    metadata["interactions"] = serde_json::Value::String(interactions.clone());
                }
                Some((template.as_str(), metadata))
            }).collect::<BTreeMap<_, _>>();
            attrs.push(format!("$sheetPrototype={{{}}}", serde_json::to_string(&map).unwrap_or_else(|_| "{}".into())));
        }
        // The placement override on the root comes along as `style`.
        if let Some(crate::Override::CustomProperties { properties } | crate::Override::Attributes { properties, .. }) = inst.overrides.get(&inst.root_id) {
            let placed: BTreeMap<String, String> = properties.iter().filter_map(|(k, v)| v.clone().map(|v| (k.clone(), v))).collect();
            if !placed.is_empty() {
                attrs.push(format!("style={{{}}}", style_object(&placed)));
            }
        }
        let mut children = String::new();
        let mut named = Vec::new();
        for p in &component.props {
            let PropKind::Slot { target } = &p.kind else { continue };
            let Some(live) = inst.bindings.iter().find(|(_, t)| *t == target).map(|(l, _)| l.clone()) else { continue };
            let mut body = String::new();
            for kid in self.index.children(&live).to_vec() {
                self.node(&kid, depth + 1, &mut body);
            }
            if body.is_empty() {
                continue;
            }
            if p.name == "children" {
                children = body;
            } else {
                named.push(format!("{}={{<>\n{body}{pad}</>}}", p.name));
            }
        }
        attrs.extend(named);
        let a = if attrs.is_empty() { String::new() } else { format!(" {}", attrs.join(" ")) };
        if children.is_empty() {
            out.push_str(&format!("{pad}<{name}{a} />\n"));
        } else {
            out.push_str(&format!("{pad}<{name}{a}>\n{children}{pad}</{name}>\n"));
        }
    }

    /// A live node (and its subtree) as JSX.
    fn node(&mut self, id: &str, depth: usize, out: &mut String) {
        if let Some(inst) = self.doc.instance_rooted_at(id).cloned() {
            self.instance(&inst, depth, out);
            return;
        }
        let pad = "  ".repeat(depth);
        match self.doc.nodes.get(id) {
            Some(Node::Text(t)) => out.push_str(&format!("{pad}{}\n", jsx_text(&t.text))),
            Some(Node::Element(e)) => {
                let mut e = e.clone();
                // A frame's spot on the canvas is not part of what it looks like.
                if self.frames.contains(id) {
                    for k in ["position", "left", "top"] {
                        e.styles.remove(k);
                    }
                }
                let a = self.attrs(&e, &[], None);
                let kids = self.index.children(id).to_vec();
                if kids.is_empty() {
                    out.push_str(&format!("{pad}<{}{a} />\n", e.tag));
                } else {
                    out.push_str(&format!("{pad}<{}{a}>\n", e.tag));
                    for k in kids {
                        self.node(&k, depth + 1, out);
                    }
                    out.push_str(&format!("{pad}</{}>\n", e.tag));
                }
            }
            None => {}
        }
    }

    /// A template node of `c` as JSX with its props in place.
    fn template(&mut self, c: &Component, id: &str, depth: usize, out: &mut String) {
        if !c.template_root_ids.iter().any(|r| r == id)
            && let Some(inst) = self.doc.instance_rooted_at(id).cloned()
        {
            self.instance(&inst, depth, out);
            return;
        }
        let pad = "  ".repeat(depth);
        let is_root = c.template_root_ids.first().is_some_and(|r| r == id);
        let hidden_by = c.props.iter().find_map(|p| match &p.kind {
            PropKind::Boolean { target: Some(t), .. } if t == id => Some(p.name.clone()),
            _ => None,
        });
        let (open, close, inner_pad) = match &hidden_by {
            Some(flag) => (format!("{pad}{{{flag} && (\n"), format!("{pad})}}\n"), "  "),
            None => (String::new(), String::new(), ""),
        };
        out.push_str(&open);
        let pad = format!("{pad}{inner_pad}");
        match self.doc.nodes.get(id).cloned() {
            Some(Node::Text(t)) => {
                let text = c.props.iter().find_map(|p| match &p.kind {
                    PropKind::Text { target } if target == id => Some(format!("{{{}}}", p.name)),
                    _ => None,
                });
                out.push_str(&format!("{pad}{}\n", text.unwrap_or_else(|| jsx_text(&t.text))));
            }
            Some(Node::Element(e)) => {
                let mut extra: Vec<(String, String)> = Vec::new();
                for p in &c.props {
                    match &p.kind {
                        PropKind::Variant { .. } if is_root => extra.push((crate::components::data_attribute(&p.name), p.name.clone())),
                        PropKind::Boolean { .. } if is_root => extra.push((crate::components::data_attribute(&p.name), format!("String({})", p.name))),
                        PropKind::Attribute { target, attribute } if target == id => extra.push((attribute.clone(), p.name.clone())),
                        _ => {}
                    }
                }
                if self.play_ids {
                    let key = js_string(id);
                    extra.push((crate::interactions::ID_ATTRIBUTE.into(), format!("$sheetPrototype?.[{key}]?.id")));
                    extra.push((crate::interactions::ATTRIBUTE.into(), format!("$sheetPrototype?.[{key}]?.interactions")));
                }
                let a = self.attrs(&e, &extra, is_root.then_some("style"));
                let slot = c.props.iter().find_map(|p| match &p.kind {
                    PropKind::Slot { target } if target == id => Some(p.name.clone()),
                    _ => None,
                });
                let kids = self.index.children(id).to_vec();
                out.push_str(&format!("{pad}<{}{a}>\n", e.tag));
                match slot {
                    Some(name) if kids.is_empty() => out.push_str(&format!("{pad}  {{{name}}}\n")),
                    Some(name) => {
                        let mut fallback = String::new();
                        for k in kids {
                            self.template(c, &k, depth + 3, &mut fallback);
                        }
                        out.push_str(&format!("{pad}  {{{name} ?? (\n{pad}    <>\n{fallback}{pad}    </>\n{pad}  )}}\n"));
                    }
                    None => {
                        for k in kids {
                            self.template(c, &k, depth + 1 + inner_pad.len() / 2, out);
                        }
                    }
                }
                out.push_str(&format!("{pad}</{}>\n", e.tag));
            }
            None => {}
        }
        out.push_str(&close);
    }

    /// `export function Name({ … }: NameProps) { return (…) }` for component `id`.
    fn definition(&mut self, id: &str) -> String {
        let Some(c) = self.doc.components.get(id).cloned() else { return String::new() };
        let name = self.names.get(id).cloned().unwrap_or_else(|| "Component".into());
        let mut fields = Vec::new();
        let mut params = Vec::new();
        for p in &c.props {
            let (ty, default) = match &p.kind {
                PropKind::Text { .. } | PropKind::Attribute { .. } => ("string".to_owned(), None),
                PropKind::Variant { options, default } => (options.iter().map(|o| js_string(o)).collect::<Vec<_>>().join(" | "), Some(js_string(default))),
                PropKind::Boolean { default, .. } => ("boolean".to_owned(), Some(default.to_string())),
                PropKind::Slot { .. } => ("ReactNode".to_owned(), None),
            };
            fields.push(format!("  {}?: {ty};", p.name));
            params.push(match default {
                Some(d) => format!("{} = {d}", p.name),
                None => p.name.clone(),
            });
        }
        fields.push("  style?: CSSProperties;".into());
        params.push("style".into());
        if self.play_ids {
            fields.push("  $sheetPrototype?: Record<string, { id: string; interactions?: string }>;".into());
            params.push("$sheetPrototype".into());
        }
        let mut body = String::new();
        if let Some(root) = c.template_root_ids.first().cloned() {
            self.template(&c, &root, 2, &mut body);
        }
        // A text or attribute prop with no value shows the template's own.
        let mut defaults = String::new();
        for p in &c.props {
            let fallback = match &p.kind {
                PropKind::Text { target } => match self.doc.nodes.get(target) {
                    Some(Node::Text(t)) => Some(t.text.clone()),
                    _ => None,
                },
                PropKind::Attribute { target, attribute } => self.doc.element(target).and_then(|e| e.attributes.get(attribute)).cloned(),
                _ => None,
            };
            if let Some(f) = fallback {
                defaults.push_str(&format!("  {} ??= {};\n", p.name, js_string(&f)));
            }
        }
        let desc = c.description.as_ref().map(|d| format!("/** {} */\n", d.replace("*/", "* /"))).unwrap_or_default();
        let params = params.join(", ");
        match self.lang {
            Lang::Tsx => format!("export type {name}Props = {{\n{}\n}};\n\n{desc}export function {name}({{ {params} }}: {name}Props) {{\n{defaults}  return (\n{body}  );\n}}\n", fields.join("\n")),
            Lang::Jsx => format!("{desc}export function {name}({{ {params} }}) {{\n{defaults}  return (\n{body}  );\n}}\n"),
        }
    }
}

impl Document {
    /// The design, or the subtree at `root`, as a React module.
    pub fn to_react(&self, root: Option<&str>, styling: Styling, lang: Lang) -> Result<String, String> {
        let roots: Vec<NodeId> = match root {
            Some(r) if self.nodes.contains_key(r) => vec![r.to_owned()],
            Some(r) => return Err(format!("`{r}` is not in this design. Omit rootId to export Page 1, or pass a frame id. Nothing was exported.")),
            None => self.visible_roots(&None),
        };
        let mut taken: BTreeSet<String> = BTreeSet::new();
        let mut names = HashMap::new();
        for c in self.components.values() {
            let base = pascal(&c.name);
            let mut n = base.clone();
            let mut i = 2;
            while !taken.insert(n.clone()) {
                n = format!("{base}{i}");
                i += 1;
            }
            names.insert(c.id.clone(), n);
        }
        let main = match root.and_then(|r| self.element(r)).map(|e| self.layer_name(&e.id)) {
            Some(n) => pascal(&n),
            None => pascal(&self.name),
        };
        let main = if taken.contains(&main) { format!("{main}Page") } else { main };
        let frames = if root.is_some() { roots.iter().filter(|r| self.nodes.get(*r).and_then(Node::parent_id).is_none_or(|p| self.is_page_node(p))).cloned().collect() } else { BTreeSet::new() };
        let index = self.index();
        let plays = roots.iter().any(|root| {
            std::iter::once(root.clone()).chain(self.descendants(&index, root)).any(|id| !self.interactions(&id).is_empty())
        });
        let mut w = Writer { doc: self, styling, lang, names, used: BTreeSet::new(), index, frames, play_ids: plays };
        let mut page = String::new();
        let scenes = roots.iter().any(|root| {
            std::iter::once(root.clone()).chain(self.descendants(&w.index, root))
                .any(|id| self.element(&id).is_some_and(|e| e.attributes.contains_key("data-3d-src")))
        });
        let glass = self.has_glass();
        let wrap = plays || scenes || glass || roots.len() != 1;
        for r in &roots {
            w.node(r, if wrap { 3 } else { 2 }, &mut page);
        }
        // Definitions, including components that only other components use.
        let mut defined = BTreeSet::new();
        let mut defs = Vec::new();
        while let Some(next) = w.used.iter().find(|c| !defined.contains(*c)).cloned() {
            defined.insert(next.clone());
            defs.push(w.definition(&next));
        }
        let mut css = self.browser_css(styling == Styling::Tailwind);
        if glass {
            css.push_str(crate::glass::WEB_RULE);
        }
        let mut out = format!("// {} — exported from Sheet.\n", self.name);
        if lang == Lang::Tsx && !defs.is_empty() {
            out.push_str("import type { CSSProperties, ReactNode } from \"react\";\n");
        }
        if plays || scenes || glass {
            out.push_str("import { useEffect as useSheetEffect, useRef as useSheetRef } from \"react\";\n");
        }
        if scenes {
            out.push_str("import { mountSheetScenes } from \"./sheet-assets/render-scenes.mjs\";\n");
        }
        if plays {
            out.push_str(crate::interactions::RUNTIME);
        }
        if glass {
            if lang == Lang::Tsx {
                out.push_str(&crate::glass::WEB_RUNTIME.replace("const observed = new Set()", "const observed = new Set<Element>()"));
            } else {
                out.push_str(crate::glass::WEB_RUNTIME);
            }
        }
        out.push('\n');
        if !css.trim().is_empty() {
            out.push_str(&format!("export const css = {};\n\n", serde_json::to_string(&css).unwrap_or_default()));
        }
        for d in defs {
            out.push_str(&d);
            out.push('\n');
        }
        let style_tag = if css.trim().is_empty() { String::new() } else { "      <style>{css}</style>\n".into() };
        out.push_str(&format!("export default function {main}() {{\n"));
        if plays || scenes || glass {
            let target = if lang == Lang::Tsx { "<HTMLDivElement>" } else { "" };
            out.push_str(&format!("  const prototype = useSheetRef{target}(null);\n"));
            if plays {
                out.push_str("  useSheetEffect(() => {\n    const node = prototype.current;\n    if (node) return mountSheetPrototype(selector => node.querySelectorAll(selector), node);\n  }, []);\n");
            }
            if scenes {
                out.push_str("  useSheetEffect(() => {\n    const node = prototype.current;\n    if (node) return mountSheetScenes(node, import.meta.url);\n  }, []);\n");
            }
            if glass {
                out.push_str("  useSheetEffect(() => {\n    const node = prototype.current;\n    if (node) return mountSheetGlass(node);\n  }, []);\n");
            }
        }
        out.push_str(&format!("  return (\n    <>\n{style_tag}"));
        if wrap {
            let props = if (plays || scenes || glass) && roots.len() == 1 { "ref={prototype} style={{ display: \"contents\" }}" }
                else if plays || scenes || glass { "ref={prototype} style={{ position: \"relative\" }}" }
                else { "style={{ position: \"relative\" }}" };
            out.push_str(&format!("      <div {CANVAS_ATTRIBUTE} {props}>\n"));
            out.push_str(&page);
            out.push_str("      </div>\n");
        } else {
            // One root: indent it under the fragment.
            for line in page.lines() {
                out.push_str("  ");
                out.push_str(line);
                out.push('\n');
            }
        }
        out.push_str("    </>\n  );\n}\n");
        Ok(out)
    }
}
