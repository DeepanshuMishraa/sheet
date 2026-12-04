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

/// Tailwind classes for `styles`: utilities where one says exactly the same, else an
/// arbitrary property (`[gap:8px]`, spaces as `_`).
pub fn tailwind(styles: &BTreeMap<String, String>) -> String {
    let mut out = Vec::new();
    for (k, v) in styles {
        let v = v.trim();
        let exact = match (k.as_str(), v) {
            ("display", "flex") => Some("flex"),
            ("display", "inline-flex") => Some("inline-flex"),
            ("display", "grid") => Some("grid"),
            ("display", "block") => Some("block"),
            ("display", "inline-block") => Some("inline-block"),
            ("display", "inline") => Some("inline"),
            ("display", "none") => Some("hidden"),
            ("flex-direction", "column") => Some("flex-col"),
            ("flex-direction", "row") => Some("flex-row"),
            ("flex-wrap", "wrap") => Some("flex-wrap"),
            ("align-items", "center") => Some("items-center"),
            ("align-items", "flex-start" | "start") => Some("items-start"),
            ("align-items", "flex-end" | "end") => Some("items-end"),
            ("align-items", "stretch") => Some("items-stretch"),
            ("align-items", "baseline") => Some("items-baseline"),
            ("justify-content", "center") => Some("justify-center"),
            ("justify-content", "space-between") => Some("justify-between"),
            ("justify-content", "space-around") => Some("justify-around"),
            ("justify-content", "flex-start" | "start") => Some("justify-start"),
            ("justify-content", "flex-end" | "end") => Some("justify-end"),
            ("position", "absolute") => Some("absolute"),
            ("position", "relative") => Some("relative"),
            ("position", "fixed") => Some("fixed"),
            ("position", "sticky") => Some("sticky"),
            ("text-align", "center") => Some("text-center"),
            ("text-align", "left") => Some("text-left"),
            ("text-align", "right") => Some("text-right"),
            ("font-weight", "400") => Some("font-normal"),
            ("font-weight", "500") => Some("font-medium"),
            ("font-weight", "600") => Some("font-semibold"),
            ("font-weight", "700") => Some("font-bold"),
            ("overflow", "hidden") => Some("overflow-hidden"),
            ("flex-shrink", "0") => Some("shrink-0"),
            ("flex-grow", "1") => Some("grow"),
            ("box-sizing", "border-box") => Some("box-border"),
            _ => None,
        };
        if let Some(c) = exact {
            out.push(c.to_owned());
            continue;
        }
        let arb = v.replace('_', "\\_").replace(' ', "_");
        // Lengths with an unambiguous utility; colours and the rest as arbitrary properties.
        let prefix = match k.as_str() {
            "width" => Some("w"),
            "height" => Some("h"),
            "min-width" => Some("min-w"),
            "min-height" => Some("min-h"),
            "max-width" => Some("max-w"),
            "max-height" => Some("max-h"),
            "gap" => Some("gap"),
            "row-gap" => Some("gap-y"),
            "column-gap" => Some("gap-x"),
            "padding" => Some("p"),
            "padding-top" => Some("pt"),
            "padding-right" => Some("pr"),
            "padding-bottom" => Some("pb"),
            "padding-left" => Some("pl"),
            "margin" => Some("m"),
            "margin-top" => Some("mt"),
            "margin-right" => Some("mr"),
            "margin-bottom" => Some("mb"),
            "margin-left" => Some("ml"),
            "top" => Some("top"),
            "left" => Some("left"),
            "right" => Some("right"),
            "bottom" => Some("bottom"),
            "border-radius" => Some("rounded"),
            "line-height" => Some("leading"),
            "letter-spacing" => Some("tracking"),
            "z-index" => Some("z"),
            "opacity" => Some("opacity"),
            _ => None,
        };
        out.push(match prefix {
            Some(p) if !v.contains(' ') || v.starts_with("calc(") => format!("{p}-[{arb}]"),
            _ => format!("[{k}:{arb}]"),
        });
    }
    out.join(" ")
}

struct Writer<'d> {
    doc: &'d Document,
    styling: Styling,
    /// Component id → its JSX name.
    names: HashMap<String, String>,
    /// Components to define, found while writing.
    used: BTreeSet<String>,
    index: crate::Index,
    /// Top-level frames being exported: their canvas placement is left out.
    frames: BTreeSet<NodeId>,
}

impl Writer<'_> {
    fn attrs(&self, e: &crate::ElementNode, extra: &[(String, String)], style_prop: Option<&str>) -> String {
        let svg = e.namespace == Namespace::Svg;
        let mut parts: Vec<String> = Vec::new();
        let mut class = e.attributes.get("class").cloned().unwrap_or_default();
        for (k, v) in &e.attributes {
            if k == "class" || k == crate::NAME_ATTRIBUTE || k == crate::PAGE_ATTRIBUTE || k.starts_with("data-sheet") || extra.iter().any(|(x, _)| x == k) {
                continue;
            }
            parts.push(format!("{}={}", jsx_attr(k, svg), js_string(v)));
        }
        for (k, expr) in extra {
            parts.push(format!("{}={{{expr}}}", jsx_attr(k, svg)));
        }
        match self.styling {
            Styling::Tailwind if !e.styles.is_empty() => {
                let tw = tailwind(&e.styles);
                class = if class.is_empty() { tw } else { format!("{class} {tw}") };
                if let Some(s) = style_prop {
                    parts.push(format!("style={{{s}}}"));
                }
            }
            Styling::Inline if !e.styles.is_empty() => parts.push(match style_prop {
                Some(s) => format!("style={{{{ ...{}, ...{s} }}}}", style_object(&e.styles)),
                None => format!("style={{{}}}", style_object(&e.styles)),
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
        format!(
            "export type {name}Props = {{\n{}\n}};\n\n{desc}export function {name}({{ {} }}: {name}Props) {{\n{defaults}  return (\n{body}  );\n}}\n",
            fields.join("\n"),
            params.join(", ")
        )
    }
}

impl Document {
    /// The design, or the subtree at `root`, as a React module (TSX).
    pub fn to_react(&self, root: Option<&str>, styling: Styling) -> Result<String, String> {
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
        let mut w = Writer { doc: self, styling, names, used: BTreeSet::new(), index: self.index(), frames };
        let mut page = String::new();
        let wrap = roots.len() != 1;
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
        let css = self.to_css();
        let mut out = format!("// {} — exported from Sheet.\nimport type {{ CSSProperties, ReactNode }} from \"react\";\n\n", self.name);
        if !css.trim().is_empty() {
            out.push_str(&format!("export const css = {};\n\n", serde_json::to_string(&css).unwrap_or_default()));
        }
        for d in defs {
            out.push_str(&d);
            out.push('\n');
        }
        let style_tag = if css.trim().is_empty() { String::new() } else { "      <style>{css}</style>\n".into() };
        out.push_str(&format!("export default function {main}() {{\n  return (\n    <>\n{style_tag}"));
        if wrap {
            out.push_str("      <div style={{ position: \"relative\" }}>\n");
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
