//! Shorthands into longhands, after `var()` substitution.

use crate::color::parse_color;
use crate::tokens::{split_top, split_ws};

fn four(v: &str) -> Option<[String; 4]> {
    let p = split_ws(v);
    let s = |i: usize| p[i].to_owned();
    Some(match p.len() {
        1 => [s(0), s(0), s(0), s(0)],
        2 => [s(0), s(1), s(0), s(1)],
        3 => [s(0), s(1), s(2), s(1)],
        4 => [s(0), s(1), s(2), s(3)],
        _ => return None,
    })
}

const SIDES: [&str; 4] = ["top", "right", "bottom", "left"];

fn is_border_style(s: &str) -> bool {
    matches!(s, "none" | "hidden" | "solid" | "dashed" | "dotted" | "double" | "groove" | "ridge" | "inset" | "outset")
}

fn is_width(s: &str) -> bool {
    matches!(s, "thin" | "medium" | "thick") || s.starts_with(|c: char| c.is_ascii_digit() || c == '.' || c == '-') || s.starts_with("calc(")
}

/// `1px solid red` → (width, style, color), each defaulting as CSS does.
fn border_parts(v: &str) -> (String, String, String) {
    let mut width = "medium".to_owned();
    let mut style = "none".to_owned();
    let mut color = "currentcolor".to_owned();
    for p in split_ws(v) {
        let l = p.to_ascii_lowercase();
        if is_border_style(&l) {
            style = l;
        } else if parse_color(p).is_some() {
            color = p.to_owned();
        } else if is_width(&l) {
            width = p.to_owned();
        }
    }
    (width, style, color)
}

/// Expands `name: value` into longhands; anything that is not a shorthand passes through.
pub fn expand(name: &str, value: &str) -> Vec<(String, String)> {
    let v = value.trim();
    let one = |n: &str, v: &str| vec![(n.to_owned(), v.to_owned())];
    let lower = v.to_ascii_lowercase();
    let global = matches!(lower.as_str(), "inherit" | "initial" | "unset" | "revert");
    let sides = |prefix: &str, suffix: &str| -> Vec<(String, String)> {
        if global {
            return SIDES.iter().map(|s| (format!("{prefix}{s}{suffix}"), v.to_owned())).collect();
        }
        match four(v) {
            Some(vals) => SIDES.iter().zip(vals).map(|(s, x)| (format!("{prefix}{s}{suffix}"), x)).collect(),
            None => Vec::new(),
        }
    };
    match name {
        "container" => {
            let (name, kind) = if global { (v, v) } else {
                v.split_once('/').map_or((v, "normal"), |(n, t)| (n.trim(), t.trim()))
            };
            vec![("container-name".into(), name.into()), ("container-type".into(), kind.into())]
        }
        "margin" => sides("margin-", ""),
        "padding" => sides("padding-", ""),
        "inset" => sides("", ""),
        "border-width" => sides("border-", "-width"),
        "border-style" => sides("border-", "-style"),
        "border-color" => sides("border-", "-color"),
        "border" | "border-top" | "border-right" | "border-bottom" | "border-left" => {
            let targets: Vec<&str> = if name == "border" { SIDES.to_vec() } else { vec![&name[7..]] };
            let (w, s, c) = if global { (v.to_owned(), v.to_owned(), v.to_owned()) } else { border_parts(v) };
            targets
                .into_iter()
                .flat_map(|side| {
                    [
                        (format!("border-{side}-width"), w.clone()),
                        (format!("border-{side}-style"), s.clone()),
                        (format!("border-{side}-color"), c.clone()),
                    ]
                })
                .collect()
        }
        "border-radius" => {
            // Elliptical radii (`a / b`) take the horizontal part.
            let h = split_top(v, '/').into_iter().next().unwrap_or(v);
            match four(h) {
                Some([a, b, c, d]) => vec![
                    ("border-top-left-radius".into(), a),
                    ("border-top-right-radius".into(), b),
                    ("border-bottom-right-radius".into(), c),
                    ("border-bottom-left-radius".into(), d),
                ],
                None => Vec::new(),
            }
        }
        "gap" | "grid-gap" => {
            let p = split_ws(v);
            match p.len() {
                1 => vec![("row-gap".into(), p[0].into()), ("column-gap".into(), p[0].into())],
                2 => vec![("row-gap".into(), p[0].into()), ("column-gap".into(), p[1].into())],
                _ => Vec::new(),
            }
        }
        "grid-row-gap" => one("row-gap", v),
        "grid-column-gap" => one("column-gap", v),
        "place-items" | "place-content" | "place-self" => {
            let what = &name[6..];
            let p = split_ws(v);
            let (a, j) = match p.len() {
                1 => (p[0], p[0]),
                2 => (p[0], p[1]),
                _ => return Vec::new(),
            };
            vec![(format!("align-{what}"), a.into()), (format!("justify-{what}"), j.into())]
        }
        "flex-flow" => {
            let mut out = Vec::new();
            for p in split_ws(v) {
                if p.contains("wrap") {
                    out.push(("flex-wrap".into(), p.into()));
                } else {
                    out.push(("flex-direction".into(), p.into()));
                }
            }
            out
        }
        "flex" => {
            let (g, s, b) = match lower.as_str() {
                "none" => ("0", "0", "auto"),
                "auto" => ("1", "1", "auto"),
                "initial" => ("0", "1", "auto"),
                _ => {
                    let p = split_ws(v);
                    let num = |x: &str| x.parse::<f32>().is_ok();
                    match p.as_slice() {
                        [a] if num(a) => (*a, "1", "0%"),
                        [a] => ("1", "1", *a),
                        [a, b] if num(b) => (*a, *b, "0%"),
                        [a, b] => (*a, "1", *b),
                        [a, b, c] => (*a, *b, *c),
                        _ => return Vec::new(),
                    }
                }
            };
            vec![("flex-grow".into(), g.into()), ("flex-shrink".into(), s.into()), ("flex-basis".into(), b.into())]
        }
        "overflow" => {
            let p = split_ws(v);
            let (x, y) = match p.len() {
                1 => (p[0], p[0]),
                2 => (p[0], p[1]),
                _ => return Vec::new(),
            };
            vec![("overflow-x".into(), x.into()), ("overflow-y".into(), y.into())]
        }
        "grid-column" | "grid-row" => {
            let p = split_top(v, '/');
            let start = p.first().copied().unwrap_or("auto");
            let end = p.get(1).copied().unwrap_or("auto");
            vec![(format!("{name}-start"), start.into()), (format!("{name}-end"), end.into())]
        }
        "background" => background(v),
        "font" => font(v),
        "text-decoration" => {
            let line = split_ws(v).into_iter().filter(|p| matches!(p.to_ascii_lowercase().as_str(), "underline" | "overline" | "line-through" | "none")).collect::<Vec<_>>().join(" ");
            let color = split_ws(v).into_iter().find(|p| parse_color(p).is_some() && !matches!(p.to_ascii_lowercase().as_str(), "none"));
            let mut out = vec![("text-decoration-line".to_owned(), if line.is_empty() { "none".into() } else { line })];
            if let Some(c) = color {
                out.push(("text-decoration-color".into(), c.into()));
            }
            out
        }
        "outline" => {
            let (w, s, c) = border_parts(v);
            vec![("outline-width".into(), w), ("outline-style".into(), s), ("outline-color".into(), c)]
        }
        "-webkit-text-fill-color" => one("-webkit-text-fill-color", v),
        _ => one(name, v),
    }
}

fn background(v: &str) -> Vec<(String, String)> {
    let lower = v.to_ascii_lowercase();
    if lower == "none" || lower == "transparent" {
        return vec![("background-color".into(), "transparent".into()), ("background-image".into(), "none".into())];
    }
    let layers = split_top(v, ',');
    let mut images = Vec::new();
    let mut sizes = Vec::new();
    let mut color: Option<String> = None;
    for (i, layer) in layers.iter().enumerate() {
        let mut image = "none".to_owned();
        let mut size = "auto".to_owned();
        let parts = split_ws(layer);
        let mut j = 0;
        while j < parts.len() {
            let p = parts[j];
            let pl = p.to_ascii_lowercase();
            if pl.contains("gradient(") || pl.starts_with("url(") {
                image = p.to_owned();
            } else if p == "/" {
                // position / size
                let mut s = Vec::new();
                while j + 1 < parts.len() && s.len() < 2 && (is_width(parts[j + 1]) || matches!(parts[j + 1], "auto" | "cover" | "contain")) {
                    s.push(parts[j + 1]);
                    j += 1;
                }
                if !s.is_empty() {
                    size = s.join(" ");
                }
            } else if i + 1 == layers.len() && parse_color(p).is_some() {
                color = Some(p.to_owned());
            }
            j += 1;
        }
        images.push(image);
        sizes.push(size);
    }
    let mut out = vec![
        ("background-color".to_owned(), color.unwrap_or_else(|| "transparent".into())),
        ("background-image".to_owned(), images.join(", ")),
    ];
    if sizes.iter().any(|s| s != "auto") {
        out.push(("background-size".into(), sizes.join(", ")));
    }
    out
}

fn font(v: &str) -> Vec<(String, String)> {
    let parts = split_ws(v);
    // The size is the first token that parses as one, optionally `size/line-height`.
    let Some(size_at) = parts.iter().position(|p| {
        let s = p.split('/').next().unwrap_or("");
        // A bare number is a weight; a size has a unit.
        let sized = crate::length::split_number(s).is_some_and(|(_, unit)| !unit.is_empty());
        sized || matches!(s, "small" | "medium" | "large" | "x-large" | "xx-large" | "smaller" | "larger")
    }) else {
        return Vec::new();
    };
    let mut out = vec![
        ("font-style".to_owned(), "normal".to_owned()),
        ("font-weight".to_owned(), "normal".to_owned()),
        ("line-height".to_owned(), "normal".to_owned()),
    ];
    for p in &parts[..size_at] {
        let l = p.to_ascii_lowercase();
        if l == "italic" || l == "oblique" {
            out[0].1 = l;
        } else if l == "bold" || l == "bolder" || l == "lighter" || l.parse::<f32>().is_ok() {
            out[1].1 = l;
        }
    }
    let size = parts[size_at];
    let (size, lh) = match size.split_once('/') {
        Some((s, l)) => (s, Some(l)),
        None => (size, None),
    };
    out.push(("font-size".into(), size.into()));
    let mut rest = &parts[size_at + 1..];
    let mut lh = lh.map(str::to_owned);
    if lh.is_none() && rest.first() == Some(&"/") && rest.len() > 1 {
        lh = Some(rest[1].to_owned());
        rest = &rest[2..];
    }
    if let Some(l) = lh {
        out[2].1 = l;
    }
    if !rest.is_empty() {
        out.push(("font-family".into(), rest.join(" ")));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get(v: &[(String, String)], k: &str) -> String {
        v.iter().find(|(n, _)| n == k).map(|(_, x)| x.clone()).unwrap_or_default()
    }

    #[test]
    fn boxes_and_borders() {
        let m = expand("padding", "8px 12px");
        assert_eq!(get(&m, "padding-left"), "12px");
        assert_eq!(get(&m, "padding-bottom"), "8px");
        let b = expand("border-bottom", "1px solid var(--x)");
        assert_eq!(get(&b, "border-bottom-style"), "solid");
        let b = expand("border", "1px solid rgba(56, 189, 248, 0.3)");
        assert_eq!(get(&b, "border-left-color"), "rgba(56, 189, 248, 0.3)");
    }

    #[test]
    fn flex_and_font() {
        let f = expand("flex", "1");
        assert_eq!((get(&f, "flex-grow"), get(&f, "flex-basis")), ("1".into(), "0%".into()));
        let f = expand("font", "600 14px/1.4 \"Inter\", sans-serif");
        assert_eq!(get(&f, "font-weight"), "600");
        assert_eq!(get(&f, "line-height"), "1.4");
        assert_eq!(get(&f, "font-family"), "\"Inter\", sans-serif");
    }

    #[test]
    fn background_layers() {
        let b = expand("background", "linear-gradient(red, blue), #000");
        assert_eq!(get(&b, "background-color"), "#000");
        assert_eq!(get(&b, "background-image"), "linear-gradient(red, blue), none");
    }
}
