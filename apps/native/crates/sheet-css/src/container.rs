//! Container queries: which boxes are query containers (`container-type`, `container-name`,
//! the `container` shorthand), and whether an `@container` condition holds for a container
//! of a given size.
//!
//! A container's size comes from layout, which comes after the cascade. So the cascade runs
//! once without sizes (no `@container` rule applies), layout measures each container, and
//! the cascade runs again with those sizes (`StyledTree::build_in`). `sheet-render` does both
//! passes.

use std::collections::{BTreeMap, HashMap};

use sheet_model::NodeId;

/// The content-box size of each query container, by node id, from a layout pass.
pub type ContainerSizes = HashMap<NodeId, (f32, f32)>;

/// Which axes a container answers queries on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axes {
    /// `container-type: inline-size`: width queries only.
    Inline,
    /// `container-type: size`: width and height.
    Both,
}

/// A box that is a query container.
#[derive(Clone, Debug, PartialEq)]
pub struct Container {
    pub names: Vec<String>,
    pub axes: Axes,
}

impl Container {
    /// The container a box's declared values make it, if any. `container-type: normal` (the
    /// default) is not a size container, so it answers no size query.
    pub fn from_declared(declared: &BTreeMap<String, String>) -> Option<Container> {
        let (mut kind, mut names) = (declared.get("container-type").map(String::as_str), declared.get("container-name").map(String::as_str));
        // `container: <name> / <type>`, or a lone name.
        if let Some(short) = declared.get("container") {
            match short.split_once('/') {
                Some((n, t)) => {
                    names = Some(n.trim());
                    kind = Some(t.trim());
                }
                None => names = Some(short.trim()),
            }
        }
        let axes = match kind.map(str::trim) {
            Some("inline-size") => Axes::Inline,
            Some("size") => Axes::Both,
            _ => return None,
        };
        let names = names.map(|n| n.split_whitespace().filter(|n| *n != "none").map(str::to_owned).collect()).unwrap_or_default();
        Some(Container { names, axes })
    }

    /// Whether a query naming `name` (or none) is answered by this container.
    pub fn answers(&self, name: Option<&str>) -> bool {
        name.is_none_or(|n| self.names.iter().any(|m| m == n))
    }
}

/// An `@container` condition: the container name it asks for, and the size test.
#[derive(Clone, Debug, PartialEq)]
pub struct ContainerQuery {
    pub name: Option<String>,
    condition: String,
}

impl ContainerQuery {
    /// `card (min-width: 400px)`, `(width > 30em)`, `sidebar not (width < 200px)`.
    pub fn parse(query: &str) -> ContainerQuery {
        let q = query.trim();
        let first = q.split_whitespace().next().unwrap_or("");
        let named = !first.is_empty() && !first.starts_with('(') && !matches!(first, "not" | "and" | "or");
        if named {
            ContainerQuery { name: Some(first.to_owned()), condition: q[first.len()..].trim().to_ascii_lowercase() }
        } else {
            ContainerQuery { name: None, condition: q.to_ascii_lowercase() }
        }
    }

    /// Whether the condition holds for a container of content size `size` with `axes`. A
    /// height test on an inline-size container is unknown, which CSS treats as false.
    pub fn matches(&self, size: (f32, f32), axes: Axes) -> bool {
        let height = (axes == Axes::Both).then_some(size.1);
        let c = self.condition.trim();
        if c.is_empty() {
            return true;
        }
        c.split(" or ").any(|part| part.split(" and ").all(|clause| clause_holds(clause.trim(), size.0, height)))
    }
}

/// One `(feature: value)` or range clause, optionally negated with `not`.
fn clause_holds(clause: &str, width: f32, height: Option<f32>) -> bool {
    let (negate, clause) = match clause.strip_prefix("not ") {
        Some(rest) => (true, rest.trim()),
        None => (false, clause),
    };
    let inner = clause.trim_start_matches('(').trim_end_matches(')').trim();
    let holds = match inner.split_once(':') {
        Some((feature, value)) => {
            let Some(v) = px(value.trim()) else { return false };
            match feature.trim() {
                "min-width" => width >= v,
                "max-width" => width <= v,
                "width" => (width - v).abs() < 0.5,
                "min-height" => height.is_some_and(|h| h >= v),
                "max-height" => height.is_some_and(|h| h <= v),
                "height" => height.is_some_and(|h| (h - v).abs() < 0.5),
                "orientation" => return false,
                _ => false,
            }
        }
        None if inner.starts_with("orientation") => false,
        None => match range(inner, width, height) {
            Some(holds) => holds,
            None => return false,
        },
    };
    holds != negate
}

/// Range syntax: `width > 400px`, `400px <= width`, `200px < width < 600px`.
fn range(inner: &str, width: f32, height: Option<f32>) -> Option<bool> {
    let tokens = split_range(inner);
    let value_of = |t: &str| match t {
        "width" | "inline-size" => Some(Some(width)),
        "height" | "block-size" => Some(height),
        _ => None,
    };
    let operand = |t: &str| -> Option<Option<f32>> { value_of(t).or_else(|| px(t).map(Some)) };
    if tokens.len() < 3 || tokens.len().is_multiple_of(2) {
        return None;
    }
    let mut ok = true;
    for w in (0..tokens.len() - 2).step_by(2) {
        let (a, op, b) = (operand(&tokens[w])?, tokens[w + 1].as_str(), operand(&tokens[w + 2])?);
        // A side that is an unknown height makes the whole test false.
        let (Some(a), Some(b)) = (a, b) else { return Some(false) };
        ok &= match op {
            "<" => a < b,
            "<=" => a <= b,
            ">" => a > b,
            ">=" => a >= b,
            "=" => (a - b).abs() < 0.5,
            _ => return None,
        };
    }
    Some(ok)
}

/// `200px<width<=600px` into `["200px", "<", "width", "<=", "600px"]`.
fn split_range(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if matches!(c, '<' | '>' | '=') {
            if !cur.trim().is_empty() {
                out.push(cur.trim().to_owned());
            }
            cur.clear();
            let mut op = c.to_string();
            if c != '=' && chars.peek() == Some(&'=') {
                chars.next();
                op.push('=');
            }
            out.push(op);
        } else {
            cur.push(c);
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_owned());
    }
    out
}

/// A length in px; `em` and `rem` count 16px, as container queries resolve them against the
/// initial font size.
fn px(value: &str) -> Option<f32> {
    let units = crate::length::Units { em: 16.0, rem: 16.0, vw: 0.0, vh: 0.0 };
    crate::length::parse_length(value, &units).and_then(|l| l.fixed())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn declared(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()
    }

    #[test]
    fn container_type_and_the_shorthand_make_a_container() {
        assert_eq!(Container::from_declared(&declared(&[])), None);
        assert_eq!(Container::from_declared(&declared(&[("container-type", "normal")])), None);
        let c = Container::from_declared(&declared(&[("container", "card sidebar / size")]));
        assert_eq!(c, Some(Container { names: vec!["card".into(), "sidebar".into()], axes: Axes::Both }));
        let c = Container::from_declared(&declared(&[("container-type", "inline-size"), ("container-name", "card")]));
        assert!(c.as_ref().is_some_and(|c| c.answers(Some("card")) && c.answers(None) && !c.answers(Some("nav"))));
    }

    #[test]
    fn queries_test_feature_and_range_forms_against_the_size() {
        let q = |s: &str, w: f32| ContainerQuery::parse(s).matches((w, 300.0), Axes::Inline);
        assert!(q("(min-width: 400px)", 500.0));
        assert!(!q("(min-width: 400px)", 300.0));
        assert!(q("(max-width: 25em)", 400.0), "25em is 400px");
        assert!(q("(width > 400px)", 401.0));
        assert!(!q("(width > 400px)", 400.0));
        assert!(q("(400px <= width)", 400.0));
        assert!(q("(200px < width < 600px)", 300.0));
        assert!(!q("(200px < width < 600px)", 700.0));
        assert!(q("(min-width: 100px) and (max-width: 200px)", 150.0));
        assert!(q("(max-width: 100px) or (min-width: 600px)", 700.0));
        assert!(q("not (min-width: 400px)", 300.0));
        assert!(!q("(min-height: 10px)", 500.0), "an inline-size container has no height to test");
        assert!(ContainerQuery::parse("(min-height: 10px)").matches((500.0, 300.0), Axes::Both));
    }

    #[test]
    fn a_leading_name_is_the_container_asked_for() {
        let q = ContainerQuery::parse("card (min-width: 400px)");
        assert_eq!(q.name.as_deref(), Some("card"));
        assert!(q.matches((500.0, 0.0), Axes::Inline));
        assert_eq!(ContainerQuery::parse("not (width < 2px)").name, None);
    }
}
