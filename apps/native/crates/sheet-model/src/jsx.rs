//! JSX and TSX in: a React module becomes Sheet nodes, components and instances.
//!
//! What a module renders is read, not run. Function components (used as tags in the file, or
//! taking destructured props) become Sheet components: `{label}` is a text prop, `data-x={x}`
//! on the root a variant, `{flag && (…)}` a boolean that shows or hides its element,
//! `href={href}` an attribute prop, `{children}` (or `{name ?? (…)}` with fallback content) a
//! slot. Other functions (the default export, prop-less ones such as `Plans()`) become frames.
//! `className` goes through the same Tailwind reading as HTML; `style={{…}}` becomes styles;
//! `<style>{css}</style>` brings a module's CSS. Hooks, `.map` and other logic are left out
//! with a warning: Sheet keeps what renders.

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::code::CANVAS_ATTRIBUTE;
use crate::components::{PropDef, PropKind, data_attribute, valid_prop_name};
use crate::html::{self, Import, Raw, Target};
use crate::ops::Operation;
use crate::{Component, Document, NAME_ATTRIBUTE, Transaction, new_id};

#[derive(Clone, Debug, PartialEq)]
enum Jsx {
    El { tag: String, attrs: Vec<(String, Attr)>, children: Vec<Jsx> },
    Fragment(Vec<Jsx>),
    Text(String),
    Expr(String),
}

#[derive(Clone, Debug, PartialEq)]
enum Attr {
    Str(String),
    Expr(String),
    Bool,
    Spread(String),
}

/// Whether `src` reads as JSX or TSX rather than HTML: it has a function, an import or an
/// export, or JSX-only attributes.
pub fn looks_like_jsx(src: &str) -> bool {
    let t = src.trim_start();
    ["import ", "export ", "function ", "const ", "type ", "interface "].iter().any(|k| t.starts_with(k)) || src.contains("className=") || src.contains("={{")
}

// ---------------------------------------------------------------------------------------
// Scanning

fn is_ident(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'$'
}

fn skip_ws(s: &str, mut i: usize) -> usize {
    let b = s.as_bytes();
    while i < b.len() {
        if b[i].is_ascii_whitespace() {
            i += 1;
        } else if s[i..].starts_with("//") {
            i = s[i..].find('\n').map_or(b.len(), |o| i + o);
        } else if s[i..].starts_with("/*") {
            i = s[i + 2..].find("*/").map_or(b.len(), |o| i + 2 + o + 2);
        } else {
            break;
        }
    }
    i
}

fn read_ident(s: &str, i: usize) -> (&str, usize) {
    let b = s.as_bytes();
    let mut j = i;
    while j < b.len() && is_ident(b[j]) {
        j += 1;
    }
    (&s[i..j], j)
}

/// Past the string literal whose quote is at `i`.
fn skip_string(s: &str, i: usize) -> usize {
    let b = s.as_bytes();
    let q = b[i];
    let mut j = i + 1;
    while j < b.len() {
        match b[j] {
            b'\\' => j += 2,
            c if c == q => return j + 1,
            b'\n' if q != b'`' => return j,
            _ => j += 1,
        }
    }
    b.len()
}

fn skip_template(s: &str, i: usize) -> usize {
    let b = s.as_bytes();
    let mut j = i + 1;
    while j < b.len() {
        match b[j] {
            b'\\' => j += 2,
            b'`' => return j + 1,
            b'$' if b.get(j + 1) == Some(&b'{') => j = skip_code(s, j + 2, b"}") + 1,
            _ => j += 1,
        }
    }
    b.len()
}

/// Whether a `<` at `i` starts JSX: an expression may begin there.
fn jsx_may_start(s: &str, i: usize) -> bool {
    let b = s.as_bytes();
    let next = b.get(i + 1).copied().unwrap_or(0);
    if !(next.is_ascii_alphabetic() || next == b'>') {
        return false;
    }
    let mut k = i;
    while k > 0 && b[k - 1].is_ascii_whitespace() {
        k -= 1;
    }
    if k == 0 {
        return true;
    }
    let p = b[k - 1];
    if is_ident(p) {
        let mut st = k - 1;
        while st > 0 && is_ident(b[st - 1]) {
            st -= 1;
        }
        return matches!(&s[st..k], "return" | "yield" | "default");
    }
    matches!(p, b'(' | b'[' | b'{' | b',' | b';' | b'=' | b':' | b'?' | b'&' | b'|' | b'!' | b'>' | b'}')
}

/// The index of the first byte in `stop` at depth 0 from `i` (or of an unmatched closer), past
/// strings, comments, template literals and JSX.
fn skip_code(s: &str, mut i: usize, stop: &[u8]) -> usize {
    let b = s.as_bytes();
    let mut depth = 0usize;
    while i < b.len() {
        let c = b[i];
        if depth == 0 && stop.contains(&c) {
            return i;
        }
        match c {
            b'"' | b'\'' => i = skip_string(s, i),
            b'`' => i = skip_template(s, i),
            b'/' if b.get(i + 1) == Some(&b'/') => i = s[i..].find('\n').map_or(b.len(), |o| i + o),
            b'/' if b.get(i + 1) == Some(&b'*') => i = s[i + 2..].find("*/").map_or(b.len(), |o| i + 2 + o + 2),
            b'(' | b'{' | b'[' => {
                depth += 1;
                i += 1;
            }
            b')' | b'}' | b']' => {
                if depth == 0 {
                    return i;
                }
                depth -= 1;
                i += 1;
            }
            b'<' if jsx_may_start(s, i) => match element(s, i) {
                Ok((_, end)) => i = end,
                Err(_) => i += 1,
            },
            _ => i += 1,
        }
    }
    b.len()
}

/// Past the statement starting at `i`.
fn skip_stmt(s: &str, i: usize) -> usize {
    let end = skip_code(s, i, b";\n");
    if end < s.len() { end + 1 } else { end.max(i + 1).min(s.len()) }
}

/// `s` split at `sep` at depth 0.
fn split_code(s: &str, sep: u8) -> Vec<&str> {
    let mut out = Vec::new();
    let mut pos = 0;
    loop {
        let end = skip_code(s, pos, &[sep]);
        out.push(&s[pos..end]);
        if end >= s.len() || s.as_bytes()[end] != sep {
            break;
        }
        pos = end + 1;
    }
    out
}

/// The first `pat` at depth 0 in `s`.
fn find_top(s: &str, pat: &str) -> Option<usize> {
    let b = s.as_bytes();
    let first = *pat.as_bytes().first()?;
    let mut i = 0;
    while i < b.len() {
        let at = skip_code(s, i, &[first]);
        if at >= b.len() || b[at] != first {
            return None;
        }
        if s[at..].starts_with(pat) {
            return Some(at);
        }
        i = at + 1;
    }
    None
}

// ---------------------------------------------------------------------------------------
// JSX

/// The element (or fragment) whose `<` is at `i`, and the index past it.
fn element(s: &str, i: usize) -> Result<(Jsx, usize), String> {
    let b = s.as_bytes();
    let mut j = i + 1;
    if b.get(j) == Some(&b'>') {
        let (children, end) = children(s, j + 1, "")?;
        return Ok((Jsx::Fragment(children), end));
    }
    let start = j;
    while j < b.len() && (is_ident(b[j]) || matches!(b[j], b'.' | b'-' | b':')) {
        j += 1;
    }
    let tag = s[start..j].to_owned();
    if tag.is_empty() {
        return Err("a `<` that starts no element".into());
    }
    let mut attrs = Vec::new();
    loop {
        j = skip_ws(s, j);
        if j >= b.len() {
            return Err(format!("<{tag}> is not closed"));
        }
        if s[j..].starts_with("/>") {
            return Ok((Jsx::El { tag, attrs, children: Vec::new() }, j + 2));
        }
        if b[j] == b'>' {
            j += 1;
            break;
        }
        if b[j] == b'{' {
            let end = skip_code(s, j + 1, b"}");
            attrs.push((String::new(), Attr::Spread(s[j + 1..end].trim().trim_start_matches("...").trim().to_owned())));
            j = end + 1;
            continue;
        }
        let ns = j;
        while j < b.len() && (is_ident(b[j]) || matches!(b[j], b'-' | b':' | b'.')) {
            j += 1;
        }
        if ns == j {
            return Err(format!("<{tag}> has an attribute Sheet cannot read near `{}`", s[j..].chars().take(20).collect::<String>()));
        }
        let name = s[ns..j].to_owned();
        let k = skip_ws(s, j);
        if b.get(k) != Some(&b'=') {
            attrs.push((name, Attr::Bool));
            continue;
        }
        j = skip_ws(s, k + 1);
        match b.get(j) {
            Some(q @ (b'"' | b'\'')) => {
                let end = s[j + 1..].find(*q as char).map_or(b.len(), |o| j + 1 + o);
                attrs.push((name, Attr::Str(html::decode(&s[j + 1..end]))));
                j = (end + 1).min(b.len());
            }
            Some(b'{') => {
                let end = skip_code(s, j + 1, b"}");
                attrs.push((name, Attr::Expr(s[j + 1..end].to_owned())));
                j = (end + 1).min(b.len());
            }
            Some(b'<') => {
                let (_, end) = element(s, j)?;
                attrs.push((name, Attr::Expr(s[j..end].to_owned())));
                j = end;
            }
            _ => return Err(format!("<{tag}> has an attribute {name} without a value")),
        }
    }
    let (children, end) = children(s, j, &tag)?;
    Ok((Jsx::El { tag, attrs, children }, end))
}

fn children(s: &str, mut i: usize, tag: &str) -> Result<(Vec<Jsx>, usize), String> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    loop {
        if i >= b.len() {
            return Err(if tag.is_empty() { "a <> fragment is not closed".into() } else { format!("<{tag}> is not closed") });
        }
        if s[i..].starts_with("</") {
            let close = s[i..].find('>').map_or(b.len(), |o| i + o);
            return Ok((out, (close + 1).min(b.len())));
        }
        match b[i] {
            b'<' => {
                let (el, end) = element(s, i)?;
                out.push(el);
                i = end;
            }
            b'{' => {
                let end = skip_code(s, i + 1, b"}");
                out.push(Jsx::Expr(s[i + 1..end.min(b.len())].to_owned()));
                i = (end + 1).min(b.len());
            }
            _ => {
                let end = s[i..].find(['<', '{']).map_or(b.len(), |o| i + o);
                out.push(Jsx::Text(s[i..end].to_owned()));
                i = end;
            }
        }
    }
}

/// JSX text as React reads it: lines trimmed, blank lines dropped, the rest joined by spaces.
fn jsx_text(t: &str) -> Option<String> {
    let lines: Vec<&str> = t.split('\n').collect();
    let last = lines.len() - 1;
    let kept: Vec<&str> = lines
        .iter()
        .enumerate()
        .map(|(k, l)| {
            let l = if k > 0 { l.trim_start() } else { l };
            if k < last { l.trim_end() } else { l }
        })
        .filter(|l| !l.is_empty())
        .collect();
    let text = html::decode(&kept.join(" "));
    (!text.is_empty()).then_some(text)
}

/// JSX elements in `s` (a single element or a fragment's children).
fn jsx_list(s: &str) -> Option<Vec<Jsx>> {
    let at = s.find('<')?;
    match element(s, at).ok()?.0 {
        Jsx::Fragment(kids) => Some(kids),
        el => Some(vec![el]),
    }
}

// ---------------------------------------------------------------------------------------
// Expressions

#[derive(Debug)]
enum Expr {
    Empty,
    Lit(String),
    Bool(bool),
    Ident(String),
    /// `flag && (…)`
    And(String, Vec<Jsx>),
    /// `name ?? (…)`
    Fallback(String, Vec<Jsx>),
    /// `String(flag)`
    StringOf(String),
    Jsx(Vec<Jsx>),
    Other(String),
}

fn strip_parens(mut t: &str) -> &str {
    loop {
        t = t.trim();
        if t.starts_with('(') && skip_code(t, 1, b")") == t.len() - 1 {
            t = &t[1..t.len() - 1];
        } else {
            return t;
        }
    }
}

/// A JS string, template (without `${}`) or number literal's value.
fn literal(t: &str) -> Option<String> {
    let t = t.trim();
    let first = *t.as_bytes().first()?;
    match first {
        b'"' | b'\'' if skip_string(t, 0) == t.len() => {
            let inner = &t[1..t.len() - 1];
            let mut out = String::new();
            let mut chars = inner.chars();
            while let Some(c) = chars.next() {
                if c == '\\' {
                    match chars.next() {
                        Some('n') => out.push('\n'),
                        Some('t') => out.push('\t'),
                        Some(o) => out.push(o),
                        None => {}
                    }
                } else {
                    out.push(c);
                }
            }
            Some(out)
        }
        b'`' if skip_template(t, 0) == t.len() && !t.contains("${") => Some(t[1..t.len() - 1].replace("\\`", "`").replace("\\\\", "\\")),
        _ => t.parse::<f64>().ok().map(|_| t.to_owned()),
    }
}

fn name_of(t: &str) -> Option<String> {
    let t = t.trim();
    // `props.label` reads as `label`.
    let last = t.rsplit('.').next()?;
    let ok = |p: &str| !p.is_empty() && p.bytes().all(is_ident) && !p.as_bytes()[0].is_ascii_digit();
    (t.split('.').all(ok) && t.split('.').count() <= 2).then(|| last.to_owned())
}

fn expr(text: &str) -> Expr {
    let t = text.trim();
    if t.is_empty() || (t.starts_with("/*") && t.ends_with("*/")) || (t.starts_with("//") && !t.contains('\n')) {
        return Expr::Empty;
    }
    let t = strip_parens(t);
    if let Some(l) = literal(t) {
        return Expr::Lit(l);
    }
    match t {
        "true" => return Expr::Bool(true),
        "false" => return Expr::Bool(false),
        "null" | "undefined" => return Expr::Empty,
        _ => {}
    }
    if t.starts_with('<') {
        return jsx_list(t).map_or_else(|| Expr::Other(t.to_owned()), Expr::Jsx);
    }
    for (op, both) in [("&&", true), ("??", false), ("||", false)] {
        if let Some(at) = find_top(t, op)
            && let Some(name) = name_of(&t[..at])
        {
            let rest = strip_parens(&t[at + 2..]);
            if rest.starts_with('<')
                && let Some(list) = jsx_list(rest)
            {
                return if both { Expr::And(name, list) } else { Expr::Fallback(name, list) };
            }
            if !both && let Some(l) = literal(rest) {
                return Expr::Fallback(name, vec![Jsx::Text(l)]);
            }
        }
    }
    if let Some(inner) = t.strip_prefix("String(").and_then(|r| r.strip_suffix(')'))
        && let Some(n) = name_of(inner)
    {
        return Expr::StringOf(n);
    }
    if let Some(n) = name_of(t) {
        return Expr::Ident(n);
    }
    Expr::Other(t.to_owned())
}

/// `{ fontSize: 14, "--x": "1px", ...style }` as CSS declarations; numbers are px except
/// for unitless properties.
fn style_object(text: &str, warnings: &mut Vec<String>) -> String {
    let t = strip_parens(text.trim());
    let Some(inner) = t.strip_prefix('{').and_then(|r| r.strip_suffix('}')) else {
        if name_of(t).is_none() {
            warnings.push(format!("style={{{}}} was left out: write a style object, as in style={{{{ width: 320 }}}}.", short(t)));
        }
        return String::new();
    };
    let mut out = Vec::new();
    for entry in split_code(inner, b',') {
        let e = entry.trim();
        if let Some(spread) = e.strip_prefix("...") {
            // `...{ … }` (as Sheet exports a component root) is more of the same.
            let spread = strip_parens(spread);
            if spread.starts_with('{') {
                let more = style_object(spread, warnings);
                if !more.is_empty() {
                    out.push(more);
                }
            }
            continue;
        }
        if e.is_empty() {
            continue;
        }
        let colon = skip_code(e, 0, b":");
        if colon >= e.len() {
            continue;
        }
        let key = e[..colon].trim();
        let key = literal(key).unwrap_or_else(|| key.to_owned());
        let value = e[colon + 1..].trim();
        let css_key = kebab(&key);
        let Some(v) = literal(value) else {
            warnings.push(format!("The style {key}: {} was left out: only literal values are kept.", short(value)));
            continue;
        };
        let unitless = matches!(key.as_str(), "opacity" | "zIndex" | "fontWeight" | "lineHeight" | "flex" | "flexGrow" | "flexShrink" | "order" | "zoom" | "aspectRatio" | "gridRow" | "gridColumn");
        let v = if value.trim().parse::<f64>().is_ok() && !unitless && !key.starts_with("--") && v != "0" { format!("{v}px") } else { v };
        out.push(format!("{css_key}: {v}"));
    }
    out.join("; ")
}

/// `fontSize` → `font-size`, `WebkitX` → `-webkit-x`; custom properties stay.
fn kebab(key: &str) -> String {
    if key.starts_with("--") || key.contains('-') {
        return key.to_owned();
    }
    let mut out = String::new();
    for (i, c) in key.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if i > 0 || key.starts_with(|c: char| c.is_ascii_uppercase()) {
                out.push('-');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

fn short(s: &str) -> String {
    let s: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() > 48 { format!("{}…", s.chars().take(48).collect::<String>()) } else { s }
}

const SVG_CAMEL: &[&str] = &["viewBox", "preserveAspectRatio", "gradientUnits", "gradientTransform", "patternUnits", "patternTransform", "stdDeviation", "baseFrequency", "numOctaves", "markerWidth", "markerHeight", "refX", "refY", "pathLength", "spreadMethod", "clipPathUnits", "maskUnits", "filterUnits"];

/// The HTML or SVG name of a JSX attribute.
fn html_attr(name: &str, svg: bool) -> String {
    match name {
        "className" => "class".into(),
        "htmlFor" => "for".into(),
        "xlinkHref" => "xlink:href".into(),
        n if n.starts_with("data-") || n.starts_with("aria-") => n.to_owned(),
        n if svg && !SVG_CAMEL.contains(&n) => kebab(n),
        n if svg => n.to_owned(),
        n => n.to_ascii_lowercase(),
    }
}

// ---------------------------------------------------------------------------------------
// Modules

#[derive(Clone, Debug, PartialEq)]
enum Ty {
    Str,
    Bool,
    Node,
    Options(Vec<String>),
    Other,
}

struct Func {
    name: String,
    params: String,
    body: String,
    /// The body is an arrow function's expression, not a block.
    expression: bool,
    default: bool,
}

#[derive(Default)]
struct Module {
    funcs: Vec<Func>,
    types: HashMap<String, Vec<(String, Ty)>>,
    aliases: HashMap<String, Ty>,
    strings: HashMap<String, String>,
    default_name: Option<String>,
}

fn ty(t: &str, aliases: &HashMap<String, Ty>) -> Ty {
    let t = t.trim().trim_end_matches(';').trim();
    let parts: Vec<&str> = split_code(t, b'|').into_iter().map(str::trim).filter(|p| !p.is_empty()).collect();
    let literals: Option<Vec<String>> = parts.iter().map(|p| if p.starts_with(['"', '\'']) { literal(p) } else { None }).collect();
    if let Some(options) = literals.filter(|o| !o.is_empty()) {
        return Ty::Options(options);
    }
    match t {
        "boolean" => Ty::Bool,
        "string" | "number" => Ty::Str,
        _ if t.contains("ReactNode") || t.contains("ReactElement") || t.contains("JSX.Element") => Ty::Node,
        _ => aliases.get(t).cloned().unwrap_or(Ty::Other),
    }
}

fn fields(inner: &str, aliases: &HashMap<String, Ty>) -> Vec<(String, Ty)> {
    let mut out = Vec::new();
    for part in split_code(inner, b';').into_iter().flat_map(|p| split_code(p, b',')).flat_map(|p| split_code(p, b'\n')) {
        let p = skip_ws(part, 0);
        let p = part[p..].trim().trim_start_matches("readonly ").trim();
        let colon = skip_code(p, 0, b":");
        if colon >= p.len() {
            continue;
        }
        let name = p[..colon].trim().trim_end_matches('?').trim();
        if name.bytes().all(is_ident) && !name.is_empty() {
            out.push((name.to_owned(), ty(&p[colon + 1..], aliases)));
        }
    }
    out
}

fn parse_module(s: &str, warnings: &mut Vec<String>) -> Module {
    let b = s.as_bytes();
    let mut m = Module::default();
    let mut i = 0;
    let (mut exported, mut default) = (false, false);
    while i < b.len() {
        i = skip_ws(s, i);
        if i >= b.len() {
            break;
        }
        let (word, after) = read_ident(s, i);
        match word {
            "export" => {
                exported = true;
                i = after;
                continue;
            }
            "default" if exported => {
                default = true;
                let j = skip_ws(s, after);
                let (next, end) = read_ident(s, j);
                if !next.is_empty() && !matches!(next, "function" | "async" | "class") {
                    m.default_name = Some(next.to_owned());
                    i = skip_stmt(s, end);
                    (exported, default) = (false, false);
                } else {
                    i = after;
                }
                continue;
            }
            "async" => {
                i = after;
                continue;
            }
            "import" => i = skip_stmt(s, after),
            "type" | "interface" => {
                let j = skip_ws(s, after);
                let (name, end) = read_ident(s, j);
                let mut k = skip_ws(s, end);
                if b.get(k) == Some(&b'<') {
                    k = skip_ws(s, s[k..].find('>').map_or(b.len(), |o| k + o + 1));
                }
                if b.get(k) == Some(&b'=') {
                    k = skip_ws(s, k + 1);
                }
                if word == "interface" {
                    k = s[k..].find('{').map_or(b.len(), |o| k + o);
                }
                if b.get(k) == Some(&b'{') {
                    let close = skip_code(s, k + 1, b"}");
                    let f = fields(&s[k + 1..close.min(b.len())], &m.aliases);
                    m.types.insert(name.to_owned(), f);
                    i = skip_stmt(s, close + 1);
                } else {
                    let end = skip_code(s, k, b";\n");
                    let t = ty(&s[k..end], &m.aliases);
                    m.aliases.insert(name.to_owned(), t);
                    i = skip_stmt(s, end);
                }
            }
            "function" => {
                let j = skip_ws(s, after);
                let (name, end) = read_ident(s, j);
                let open = skip_ws(s, end);
                if b.get(open) != Some(&b'(') {
                    i = skip_stmt(s, after);
                    continue;
                }
                let close = skip_code(s, open + 1, b")");
                let params = s[open + 1..close.min(b.len())].to_owned();
                let body_open = s[close..].find('{').map_or(b.len(), |o| close + o);
                let body_end = skip_code(s, body_open + 1, b"}");
                m.funcs.push(Func { name: name.to_owned(), params, body: s[(body_open + 1).min(b.len())..body_end.min(b.len())].to_owned(), expression: false, default });
                i = (body_end + 1).min(b.len());
            }
            "const" | "let" | "var" => {
                let j = skip_ws(s, after);
                let (name, end) = read_ident(s, j);
                let eq = skip_code(s, end, b"=;\n");
                if b.get(eq) != Some(&b'=') {
                    i = skip_stmt(s, eq);
                    (exported, default) = (false, false);
                    continue;
                }
                let v = skip_ws(s, eq + 1);
                let stmt_end = skip_code(s, v, b";\n");
                let value = &s[v..stmt_end];
                if let Some(l) = literal(value) {
                    m.strings.insert(name.to_owned(), l);
                } else if let Some(f) = arrow(name, value, default) {
                    m.funcs.push(f);
                } else if value.contains("forwardRef(") || value.contains("memo(") || value.contains("styled.") {
                    warnings.push(format!("{name} was left out: write it as a plain function component."));
                }
                i = skip_stmt(s, stmt_end);
            }
            "class" => {
                let j = skip_ws(s, after);
                let (name, _) = read_ident(s, j);
                warnings.push(format!("The class {name} was left out: write it as a function component."));
                let open = s[i..].find('{').map_or(b.len(), |o| i + o);
                i = (skip_code(s, open + 1, b"}") + 1).min(b.len());
            }
            _ => i = skip_stmt(s, i),
        }
        (exported, default) = (false, false);
    }
    m
}

/// `(params) => body` or `name => body`.
fn arrow(name: &str, value: &str, default: bool) -> Option<Func> {
    let v = value.trim().strip_prefix("async ").unwrap_or(value.trim());
    let (params, rest) = if v.starts_with('(') {
        let close = skip_code(v, 1, b")");
        (v[1..close.min(v.len())].to_owned(), v.get(close + 1..)?)
    } else {
        let (p, end) = read_ident(v, 0);
        if p.is_empty() {
            return None;
        }
        (p.to_owned(), &v[end..])
    };
    let arrow_at = rest.find("=>")?;
    // Only a return type annotation may sit between the parameters and the arrow.
    if !rest[..arrow_at].trim().is_empty() && !rest[..arrow_at].trim().starts_with(':') {
        return None;
    }
    let body = rest[arrow_at + 2..].trim();
    let (body, expression) = if body.starts_with('{') { (body[1..skip_code(body, 1, b"}").min(body.len())].to_owned(), false) } else { (body.to_owned(), true) };
    Some(Func { name: name.to_owned(), params, body, expression, default })
}

impl Func {
    /// What the function returns, as JSX.
    fn returned(&self, warnings: &mut Vec<String>) -> Option<Vec<Jsx>> {
        let text = if self.expression {
            self.body.clone()
        } else {
            let s = self.body.as_str();
            let mut i = 0;
            let mut found = None;
            while i < s.len() {
                i = skip_ws(s, i);
                let (word, after) = read_ident(s, i);
                if word == "return" {
                    let end = skip_code(s, after, b";");
                    found = Some(s[after..end].to_owned());
                    break;
                }
                i = skip_stmt(s, i);
            }
            let code = &s[..s.find("return").unwrap_or(s.len())];
            if code.contains(".map(") || code.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| w.len() > 3 && w.starts_with("use") && w.as_bytes()[3].is_ascii_uppercase()) {
                warnings.push(format!("{}: hooks and logic were left out; Sheet keeps what it renders.", self.name));
            }
            found?
        };
        match expr(&text) {
            Expr::Jsx(list) => Some(list),
            Expr::Empty => None,
            Expr::Other(o) => {
                // A ternary or other logic: keep the first JSX it holds.
                let list = jsx_list(&o);
                warnings.push(format!("{} returns logic (`{}`); its first JSX was kept.", self.name, short(&o)));
                list
            }
            _ => None,
        }
    }

    /// `(name, local, default)` per destructured prop, and the props type's name or fields.
    fn props(&self, m: &Module) -> (Vec<(String, String, Option<String>)>, Vec<(String, Ty)>, bool) {
        let p = self.params.trim();
        if p.is_empty() {
            return (Vec::new(), Vec::new(), false);
        }
        let (list, ty_text) = if p.starts_with('{') {
            let close = skip_code(p, 1, b"}");
            let mut list = Vec::new();
            for entry in split_code(&p[1..close.min(p.len())], b',') {
                let e = entry.trim();
                if e.is_empty() || e.starts_with("...") {
                    continue;
                }
                let eq = skip_code(e, 0, b"=");
                let (head, default) = if eq < e.len() { (&e[..eq], Some(e[eq + 1..].trim().to_owned())) } else { (e, None) };
                let (name, local) = match head.split_once(':') {
                    Some((n, l)) => (n.trim(), l.trim()),
                    None => (head.trim(), head.trim()),
                };
                list.push((name.to_owned(), local.to_owned(), default));
            }
            (list, p.get(close + 1..).unwrap_or("").trim().trim_start_matches(':').trim().to_owned())
        } else {
            let colon = skip_code(p, 0, b":");
            (Vec::new(), p.get(colon + 1..).unwrap_or("").trim().to_owned())
        };
        let types = if ty_text.starts_with('{') {
            fields(&ty_text[1..skip_code(&ty_text, 1, b"}").min(ty_text.len())], &m.aliases)
        } else {
            let name = ty_text.trim_start_matches("Readonly<").trim_end_matches('>');
            m.types.get(name).cloned().unwrap_or_default()
        };
        let destructured = p.starts_with('{');
        (list, types, destructured)
    }

    /// `name ??= "x";` defaults in the body.
    fn body_defaults(&self) -> HashMap<String, String> {
        let mut out = HashMap::new();
        if self.expression {
            return out;
        }
        for (at, _) in self.body.match_indices("??=") {
            let before = self.body[..at].trim_end();
            let start = before.rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '$')).map_or(0, |o| o + 1);
            let after = &self.body[at + 3..];
            let end = skip_code(after, 0, b";\n");
            if let Some(v) = literal(&after[..end]) {
                out.insert(before[start..].to_owned(), v);
            }
        }
        out
    }
}

/// PascalCase tags anywhere in `list`.
fn tags(list: &[Jsx], out: &mut BTreeSet<String>) {
    for j in list {
        match j {
            Jsx::El { tag, attrs, children } => {
                if tag.starts_with(|c: char| c.is_ascii_uppercase()) {
                    out.insert(tag.clone());
                }
                for (_, a) in attrs {
                    if let Attr::Expr(e) = a
                        && let Some(l) = jsx_list(e)
                    {
                        tags(&l, out);
                    }
                }
                tags(children, out);
            }
            Jsx::Fragment(k) => tags(k, out),
            Jsx::Expr(e) => {
                if let Expr::And(_, l) | Expr::Fallback(_, l) | Expr::Jsx(l) = expr(e) {
                    tags(&l, out);
                }
            }
            Jsx::Text(_) => {}
        }
    }
}

/// String values each component tag's attributes take in the file: variant options.
fn usages(list: &[Jsx], out: &mut HashMap<(String, String), BTreeSet<String>>) {
    for j in list {
        match j {
            Jsx::El { tag, attrs, children } => {
                for (k, a) in attrs {
                    if let Attr::Str(v) = a {
                        out.entry((tag.clone(), k.clone())).or_default().insert(v.clone());
                    }
                }
                usages(children, out);
            }
            Jsx::Fragment(k) => usages(k, out),
            _ => {}
        }
    }
}

// ---------------------------------------------------------------------------------------
// JSX to raw markup

#[derive(Clone, Debug, PartialEq)]
enum Plan {
    Text,
    Bool,
    Slot,
    Attr(String),
    Variant,
    RootBool,
}

struct Prop {
    ty: Ty,
    default: Option<String>,
}

#[derive(Default)]
struct Conv<'m> {
    strings: Option<&'m HashMap<String, String>>,
    css: String,
    warnings: Vec<String>,
    /// Local name → prop name, in a component.
    locals: HashMap<String, String>,
    props: HashMap<String, Prop>,
    plans: Vec<(String, Plan)>,
}

impl Conv<'_> {
    fn prop(&self, local: &str) -> Option<String> {
        self.locals.get(local).cloned()
    }

    fn is_slot(&self, prop: &str) -> bool {
        prop == "children" || self.props.get(prop).is_some_and(|p| p.ty == Ty::Node)
    }

    fn plan(&mut self, prop: &str, plan: Plan) -> bool {
        let taken = self.plans.iter().any(|(p, k)| p == prop && (*k == plan || !matches!((k, &plan), (Plan::Bool, Plan::RootBool) | (Plan::RootBool, Plan::Bool))));
        if taken {
            self.warnings.push(format!("The prop {prop} is used in more than one place; Sheet binds its first use."));
            return false;
        }
        self.plans.push((prop.to_owned(), plan));
        true
    }

    fn default_text(&self, prop: &str) -> String {
        self.props.get(prop).and_then(|p| p.default.clone()).filter(|d| !d.trim().is_empty()).unwrap_or_else(|| prop.to_owned())
    }

    fn style_css(&mut self, children: &[Jsx], attrs: &[(String, Attr)]) {
        let add = |c: Option<String>, conv: &mut Self| {
            if let Some(c) = c {
                conv.css.push_str(&c);
                conv.css.push('\n');
            }
        };
        for c in children {
            match c {
                Jsx::Text(t) => add(Some(t.clone()), self),
                Jsx::Expr(e) => {
                    let v = match expr(e) {
                        Expr::Lit(l) => Some(l),
                        Expr::Ident(n) => self.strings.and_then(|s| s.get(&n)).cloned(),
                        _ => None,
                    };
                    add(v, self);
                }
                _ => {}
            }
        }
        for (k, a) in attrs {
            if k == "dangerouslySetInnerHTML"
                && let Attr::Expr(e) = a
                && let Some(at) = e.find("__html")
            {
                let rest = e[at + 6..].trim_start().trim_start_matches(':').trim().trim_end_matches('}').trim();
                let v = literal(rest).or_else(|| name_of(rest).and_then(|n| self.strings.and_then(|s| s.get(&n)).cloned()));
                add(v, self);
            }
        }
    }

    fn convert_all(&mut self, list: &[Jsx], svg: bool, root: bool, out: &mut Vec<Raw>) {
        for j in list {
            self.convert(j, svg, root, out);
        }
    }

    fn convert(&mut self, j: &Jsx, svg: bool, root: bool, out: &mut Vec<Raw>) {
        match j {
            Jsx::Text(t) => out.extend(jsx_text(t).map(Raw::Text)),
            Jsx::Fragment(kids) => self.convert_all(kids, svg, root, out),
            Jsx::Expr(e) => match expr(e) {
                Expr::Empty | Expr::Bool(_) | Expr::StringOf(_) => {}
                Expr::Lit(l) => out.push(Raw::Text(l)),
                Expr::Jsx(list) => self.convert_all(&list, svg, false, out),
                Expr::Ident(n) => match self.prop(&n) {
                    Some(p) if !self.is_slot(&p) => {
                        let text = self.default_text(&p);
                        if self.plan(&p, Plan::Text) {
                            out.push(Raw::Bound { key: format!("text:{p}"), inner: Box::new(Raw::Text(text)) });
                        } else {
                            out.push(Raw::Text(text));
                        }
                    }
                    Some(_) => {}
                    None => self.warnings.push(format!("{{{n}}} was left out: it has no value Sheet can read here.")),
                },
                Expr::And(n, list) => {
                    let mut kids = Vec::new();
                    self.convert_all(&list, svg, false, &mut kids);
                    let el = match kids.len() {
                        0 => return,
                        1 if matches!(kids[0], Raw::El { .. } | Raw::Bound { .. }) => kids.remove(0),
                        _ => Raw::El { tag: "span".into(), attrs: Vec::new(), children: kids },
                    };
                    match self.prop(&n) {
                        Some(p) if self.plan(&p, Plan::Bool) => out.push(Raw::Bound { key: format!("bool:{p}"), inner: Box::new(el) }),
                        Some(_) => out.push(el),
                        None => {
                            self.warnings.push(format!("`{n} && …` has no prop to read here; its content was kept."));
                            out.push(el);
                        }
                    }
                }
                Expr::Fallback(_, list) => self.convert_all(&list, svg, false, out),
                Expr::Other(o) => self.warnings.push(format!("`{{{}}}` was left out: Sheet keeps what renders, not logic.", short(&o))),
            },
            Jsx::El { tag, attrs, children } => {
                if tag == "style" {
                    self.style_css(children, attrs);
                    return;
                }
                if tag.starts_with(|c: char| c.is_ascii_uppercase()) {
                    out.push(self.instance(tag, attrs, children));
                    return;
                }
                let svg = svg || tag == "svg";
                let mut binds = Vec::new();
                let mut raw_attrs = Vec::new();
                for (k, a) in attrs {
                    if matches!(k.as_str(), "key" | "ref") {
                        continue;
                    }
                    let name = html_attr(k, svg);
                    match a {
                        Attr::Str(v) => raw_attrs.push((name, v.clone())),
                        Attr::Bool => raw_attrs.push((name, String::new())),
                        Attr::Spread(s) => {
                            if !(root && self.prop(s).is_none() && !self.locals.is_empty()) && s != "style" && s != "props" && s != "rest" {
                                self.warnings.push(format!("{{...{}}} on <{tag}> was left out.", short(s)));
                            }
                        }
                        Attr::Expr(e) if k == "style" => {
                            let css = style_object(e, &mut self.warnings);
                            if !css.is_empty() {
                                raw_attrs.push(("style".into(), css));
                            }
                        }
                        Attr::Expr(e) => match expr(e) {
                            Expr::Lit(l) => raw_attrs.push((name, l)),
                            Expr::Bool(true) => raw_attrs.push((name, String::new())),
                            Expr::Bool(false) | Expr::Empty => {}
                            Expr::Ident(n) if self.prop(&n).is_some() => {
                                let p = self.prop(&n).unwrap_or_default();
                                let options = matches!(self.props.get(&p).map(|x| &x.ty), Some(Ty::Options(_)));
                                if root && name == data_attribute(&p) && (options || self.props.get(&p).is_some_and(|x| x.ty != Ty::Bool)) {
                                    self.plan(&p, Plan::Variant);
                                } else if root && name == data_attribute(&p) {
                                    self.plan(&p, Plan::RootBool);
                                } else if self.plan(&p, Plan::Attr(name.clone())) {
                                    binds.push(format!("attr:{p}"));
                                    raw_attrs.push((name, self.props.get(&p).and_then(|x| x.default.clone()).unwrap_or_default()));
                                }
                            }
                            Expr::StringOf(n) if root && self.prop(&n).is_some_and(|p| name == data_attribute(&p)) => {
                                let p = self.prop(&n).unwrap_or_default();
                                self.plan(&p, Plan::RootBool);
                            }
                            _ if k.starts_with("on") => {}
                            _ => self.warnings.push(format!("{k}={{{}}} on <{tag}> was left out: only literal values and props are kept.", short(e))),
                        },
                    }
                }
                let mut kids = Vec::new();
                for c in children {
                    if let Jsx::Expr(e) = c {
                        match expr(e) {
                            Expr::Ident(n) if self.prop(&n).is_some_and(|p| self.is_slot(&p)) => {
                                let p = self.prop(&n).unwrap_or_default();
                                if self.plan(&p, Plan::Slot) {
                                    binds.push(format!("slot:{p}"));
                                }
                                continue;
                            }
                            Expr::Fallback(n, list) if self.prop(&n).is_some() => {
                                let p = self.prop(&n).unwrap_or_default();
                                if self.is_slot(&p) || matches!(list.first(), Some(Jsx::El { .. } | Jsx::Fragment(_))) {
                                    if self.plan(&p, Plan::Slot) {
                                        binds.push(format!("slot:{p}"));
                                    }
                                    self.convert_all(&list, svg, false, &mut kids);
                                } else {
                                    // `{label ?? "Buy"}` is a text prop with a default.
                                    if let Some(Jsx::Text(t)) = list.first()
                                        && let Some(prop) = self.props.get_mut(&p)
                                    {
                                        prop.default.get_or_insert(t.clone());
                                    }
                                    self.convert(&Jsx::Expr(n), svg, false, &mut kids);
                                }
                                continue;
                            }
                            _ => {}
                        }
                    }
                    self.convert(c, svg, false, &mut kids);
                }
                let mut raw = Raw::El { tag: tag.clone(), attrs: raw_attrs, children: kids };
                for key in binds {
                    raw = Raw::Bound { key, inner: Box::new(raw) };
                }
                out.push(raw);
            }
        }
    }

    /// A component tag: attributes become prop values, JSX-valued attributes named slots.
    fn instance(&mut self, tag: &str, attrs: &[(String, Attr)], children: &[Jsx]) -> Raw {
        let mut raw_attrs = Vec::new();
        let mut kids = Vec::new();
        for (k, a) in attrs {
            match a {
                Attr::Str(v) => raw_attrs.push((k.clone(), v.clone())),
                Attr::Bool => raw_attrs.push((k.clone(), String::new())),
                Attr::Spread(_) => self.warnings.push(format!("A spread on <{tag}> was left out.")),
                Attr::Expr(e) if k == "style" => {
                    let css = style_object(e, &mut self.warnings);
                    if !css.is_empty() {
                        raw_attrs.push(("style".into(), css));
                    }
                }
                Attr::Expr(e) => match expr(e) {
                    Expr::Lit(l) => raw_attrs.push((k.clone(), l)),
                    Expr::Bool(b) => raw_attrs.push((k.clone(), b.to_string())),
                    Expr::Jsx(list) => {
                        let mut slot = Vec::new();
                        self.convert_all(&list, false, false, &mut slot);
                        for r in slot {
                            kids.push(match r {
                                Raw::El { tag, mut attrs, children } => {
                                    attrs.push(("slot".into(), k.clone()));
                                    Raw::El { tag, attrs, children }
                                }
                                other => Raw::El { tag: "span".into(), attrs: vec![("slot".into(), k.clone())], children: vec![other] },
                            });
                        }
                    }
                    Expr::Empty => {}
                    _ => self.warnings.push(format!("{k}={{{}}} on <{tag}> was left out: pass a literal value.", short(e))),
                },
            }
        }
        self.convert_all(children, false, false, &mut kids);
        Raw::El { tag: tag.to_owned(), attrs: raw_attrs, children: kids }
    }
}

/// Fragments flattened, the export's canvas wrapper unwrapped.
fn page_roots(list: Vec<Jsx>) -> Vec<Jsx> {
    let mut flat = Vec::new();
    for j in list {
        match j {
            Jsx::Fragment(k) => flat.extend(page_roots(k)),
            Jsx::Text(t) if t.trim().is_empty() => {}
            other => flat.push(other),
        }
    }
    let canvas = |j: &Jsx| matches!(j, Jsx::El { attrs, .. } if attrs.iter().any(|(k, _)| k == CANVAS_ATTRIBUTE));
    if flat.iter().any(canvas) {
        let mut out = Vec::new();
        for j in flat {
            match j {
                Jsx::El { children, attrs, .. } if attrs.iter().any(|(k, _)| k == CANVAS_ATTRIBUTE) => out.extend(page_roots(children)),
                other => out.push(other),
            }
        }
        return out;
    }
    flat
}

impl Document {
    /// Plans a JSX or TSX module as one transaction at `target`: its components first, then
    /// what its page functions render.
    pub fn import_jsx(&self, src: &str, target: Target<'_>) -> Result<Import, String> {
        let mut warnings = Vec::new();
        let m = parse_module(src, &mut warnings);
        if m.funcs.is_empty() {
            // Bare JSX (`<Card />`, a fragment) is a page of its own.
            let list = jsx_list(src).ok_or_else(|| "The code has no function component and no JSX. Write `export default function Page() { return (<main>…</main>); }`. Nothing was imported.".to_owned())?;
            let mut conv = Conv { strings: Some(&m.strings), ..Conv::default() };
            let mut raws = Vec::new();
            conv.convert_all(&page_roots(list), false, false, &mut raws);
            warnings.extend(conv.warnings);
            return self.import_raw(&raws, &conv.css, target, warnings);
        }
        let mut returned: HashMap<String, Vec<Jsx>> = HashMap::new();
        for f in &m.funcs {
            if let Some(list) = f.returned(&mut warnings) {
                returned.insert(f.name.clone(), list);
            }
        }
        let mut used = BTreeSet::new();
        let mut uses: HashMap<(String, String), BTreeSet<String>> = HashMap::new();
        for list in returned.values() {
            tags(list, &mut used);
            usages(list, &mut uses);
        }
        let is_default = |f: &Func| f.default || m.default_name.as_deref() == Some(f.name.as_str());
        let pascal = |n: &str| n.starts_with(|c: char| c.is_ascii_uppercase());
        let components: Vec<&Func> = m.funcs.iter().filter(|f| pascal(&f.name) && !is_default(f) && returned.contains_key(&f.name) && (used.contains(&f.name) || f.props(&m).2)).collect();
        let pages: Vec<&Func> = m.funcs.iter().filter(|f| returned.contains_key(&f.name) && !components.iter().any(|c| c.name == f.name) && (pascal(&f.name) || is_default(f))).collect();

        // CSS of every `<style>` in the module, so its classes stay classes in templates.
        let mut css_conv = Conv { strings: Some(&m.strings), ..Conv::default() };
        for list in returned.values() {
            let mut sink = Vec::new();
            css_conv.convert_all(list, false, false, &mut sink);
        }
        let css = css_conv.css;

        // Components in dependency order, each defined on a scratch copy so the next can use it.
        let mut order: Vec<&Func> = Vec::new();
        let mut visiting = HashSet::new();
        fn visit<'f>(f: &'f Func, all: &[&'f Func], returned: &HashMap<String, Vec<Jsx>>, order: &mut Vec<&'f Func>, visiting: &mut HashSet<String>) {
            if order.iter().any(|o| o.name == f.name) || !visiting.insert(f.name.clone()) {
                return;
            }
            let mut deps = BTreeSet::new();
            if let Some(list) = returned.get(&f.name) {
                tags(list, &mut deps);
            }
            for d in deps {
                if let Some(dep) = all.iter().find(|c| c.name == d) {
                    visit(dep, all, returned, order, visiting);
                }
            }
            order.push(f);
        }
        for f in &components {
            visit(f, &components, &returned, &mut order, &mut visiting);
        }

        let mut scratch = self.clone();
        let mut operations = Vec::new();
        let mut defined = Vec::new();
        let mut template_nodes = 0;
        for f in order {
            if scratch.components.values().any(|c| html_squash(&c.name) == html_squash(&f.name)) {
                warnings.push(format!("A component called {} already exists; the file's tags use it, and its definition in the file was not imported.", f.name));
                continue;
            }
            let ops = component_ops(&scratch, f, &m, &returned, &uses, &css, &mut warnings)?;
            template_nodes += ops.iter().map(|o| if let Operation::ComponentDefine { template, .. } = o { template.len() } else { 0 }).sum::<usize>();
            scratch = scratch.apply(&Transaction::new("Import", ops.clone())).map_err(|e| format!("{} could not become a component: {e}. Nothing was imported.", f.name))?.document;
            operations.extend(ops);
            defined.push(f.name.clone());
        }

        // Pages: each function's JSX; with none, one instance of each new component.
        let mut conv = Conv { strings: Some(&m.strings), ..Conv::default() };
        let mut raws = Vec::new();
        for f in &pages {
            let Some(list) = returned.get(&f.name) else { continue };
            let mut out = Vec::new();
            conv.convert_all(&page_roots(list.clone()), false, false, &mut out);
            let elements = out.iter().filter(|r| matches!(r, Raw::El { .. })).count();
            if elements == 1
                && !matches!(f.name.as_str(), "Main" | "App" | "Page")
                && let Some(Raw::El { tag, attrs, .. }) = out.iter_mut().find(|r| matches!(r, Raw::El { .. }))
                && !pascal(tag)
                && !attrs.iter().any(|(k, _)| k == NAME_ATTRIBUTE)
            {
                attrs.push((NAME_ATTRIBUTE.into(), f.name.clone()));
            }
            raws.extend(out);
        }
        if pages.is_empty() {
            raws.extend(defined.iter().map(|n| Raw::El { tag: n.clone(), attrs: Vec::new(), children: Vec::new() }));
        }
        warnings.extend(conv.warnings);
        let mut import = scratch.import_raw(&raws, &css, target, warnings)?;
        operations.append(&mut import.operations);
        import.operations = operations;
        import.node_count += template_nodes;
        Ok(import)
    }
}

fn html_squash(s: &str) -> String {
    s.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect()
}

/// The operations defining component `f`: the definition, then what follows it.
fn component_ops(doc: &Document, f: &Func, m: &Module, returned: &HashMap<String, Vec<Jsx>>, uses: &HashMap<(String, String), BTreeSet<String>>, css: &str, warnings: &mut Vec<String>) -> Result<Vec<Operation>, String> {
    let (destructured, types, _) = f.props(m);
    let body_defaults = f.body_defaults();
    let mut conv = Conv { strings: Some(&m.strings), ..Conv::default() };
    let ty_of = |name: &str| types.iter().find(|(n, _)| n == name).map(|(_, t)| t.clone());
    let mut names: Vec<String> = Vec::new();
    for (name, local, default) in &destructured {
        let ty = ty_of(name).unwrap_or(if name == "children" { Ty::Node } else { Ty::Other });
        let default = default.as_deref().and_then(literal).or_else(|| default.clone().filter(|d| d == "true" || d == "false")).or_else(|| body_defaults.get(local).cloned());
        conv.locals.insert(local.clone(), name.clone());
        conv.props.insert(name.clone(), Prop { ty, default });
        names.push(name.clone());
    }
    if destructured.is_empty() {
        // `props: Props`: the type names the props; `props.label` reads as `label`.
        for (name, ty) in &types {
            conv.locals.insert(name.clone(), name.clone());
            conv.props.insert(name.clone(), Prop { ty: ty.clone(), default: body_defaults.get(name).cloned() });
            names.push(name.clone());
        }
    }
    let list = returned.get(&f.name).cloned().unwrap_or_default();
    let mut roots = Vec::new();
    conv.convert_all(&page_roots(list), false, true, &mut roots);
    roots.retain(|r| !matches!(r, Raw::Text(t) if t.trim().is_empty()));
    let raw = match roots.len() {
        1 if !matches!(&roots[0], Raw::El { tag, .. } if tag.starts_with(|c: char| c.is_ascii_uppercase())) && !matches!(roots[0], Raw::Text(_)) => roots.remove(0),
        _ => Raw::El { tag: "div".into(), attrs: Vec::new(), children: roots },
    };
    let template = doc.plan_template(&raw, css)?;
    warnings.extend(conv.warnings);
    warnings.extend(template.warnings);

    let mut props = Vec::new();
    let mut seen = HashSet::new();
    let bound = |key: String| template.bound.get(&key).cloned();
    for (name, plan) in &conv.plans {
        if !seen.insert(name.clone()) {
            continue;
        }
        let p = conv.props.get(name);
        let bool_default = p.and_then(|p| p.default.as_deref()) == Some("true");
        let kind = match plan {
            Plan::Text => bound(format!("text:{name}")).map(|target| PropKind::Text { target }),
            Plan::Slot => bound(format!("slot:{name}")).map(|target| PropKind::Slot { target }),
            Plan::Attr(attribute) => bound(format!("attr:{name}")).map(|target| PropKind::Attribute { target, attribute: attribute.clone() }),
            Plan::Bool | Plan::RootBool => Some(PropKind::Boolean { default: bool_default, target: bound(format!("bool:{name}")) }),
            Plan::Variant => Some(variant(name, p, &f.name, uses)),
        };
        match kind {
            Some(kind) => props.push(PropDef { name: name.clone(), kind }),
            None => warnings.push(format!("{}: the prop {name} lost its target and was left out.", f.name)),
        }
    }
    // Typed props the JSX does not place: variants and booleans still mean something.
    for name in &names {
        if seen.contains(name) {
            continue;
        }
        let p = conv.props.get(name);
        match p.map(|p| &p.ty) {
            Some(Ty::Options(_)) => props.push(PropDef { name: name.clone(), kind: variant(name, p, &f.name, uses) }),
            Some(Ty::Bool) => props.push(PropDef { name: name.clone(), kind: PropKind::Boolean { default: p.and_then(|p| p.default.as_deref()) == Some("true"), target: None } }),
            _ if matches!(name.as_str(), "style" | "className" | "class") => {}
            _ => warnings.push(format!("{}: the prop {name} is not shown anywhere, so it was left out.", f.name)),
        }
    }
    // In the order the function declares them.
    props.sort_by_key(|p| names.iter().position(|n| *n == p.name).unwrap_or(usize::MAX));
    props.retain(|p| {
        let ok = valid_prop_name(&p.name) || (p.name == "children" && matches!(p.kind, PropKind::Slot { .. }));
        if !ok {
            warnings.push(format!("{}: {} is not a prop name Sheet keeps (use camelCase letters and digits); it was left out.", f.name, p.name));
        }
        ok
    });
    let component = Component { id: new_id("component"), name: f.name.clone(), template_root_ids: vec![template.root.clone()], stylesheet_id: None, description: None, props };
    let mut ops = vec![Operation::ComponentDefine { component, template: template.nodes, stylesheet: None }];
    ops.extend(template.after);
    Ok(ops)
}

/// A variant prop: options from its type, else the values the file passes, plus its default.
fn variant(name: &str, p: Option<&Prop>, component: &str, uses: &HashMap<(String, String), BTreeSet<String>>) -> PropKind {
    let mut options: Vec<String> = match p.map(|p| &p.ty) {
        Some(Ty::Options(o)) => o.clone(),
        _ => uses.get(&(component.to_owned(), name.to_owned())).map(|s| s.iter().cloned().collect()).unwrap_or_default(),
    };
    let default = p.and_then(|p| p.default.clone()).or_else(|| options.first().cloned()).unwrap_or_else(|| "default".into());
    if !options.contains(&default) {
        options.insert(0, default.clone());
    }
    options.truncate(32);
    PropKind::Variant { options, default }
}
