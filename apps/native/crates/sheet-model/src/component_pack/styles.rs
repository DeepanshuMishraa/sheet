//! Capture the source cascade that has explicit links to the packed layers. Guessing which
//! arbitrary document selectors affect their appearance would pull unrelated page styling in.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use sheet_jsx::{Expr, Value};

use super::Definition;
use crate::{Document, Namespace, Node, Override, StyleSheet, html, variables};

pub(super) fn capture(doc: &Document, key: &str, definitions: &mut [Definition]) -> Vec<StyleSheet> {
    let markers: BTreeSet<_> = definitions.iter().flat_map(|def| &def.template).flat_map(html::scope_markers).map(str::to_owned).collect();
    let marker_set = markers.iter().map(String::as_str).collect::<HashSet<_>>();
    let owned: HashSet<_> = definitions.iter().filter_map(|def| def.stylesheet.as_ref().map(|s| s.id.clone())).collect();
    let mut sheets = Vec::new();
    let mut theme_rules = HashMap::<_, Vec<_>>::new();
    let mut dependencies = HashMap::<String, BTreeSet<String>>::new();
    let mut needed = BTreeSet::new();

    for sheet in doc.ordered_stylesheets().into_iter().filter(|s| !owned.contains(&s.id)) {
        let mut copy = StyleSheet { id: sheet.id.clone(), name: "Pack styles".into(), order: sheet.order, rules: Default::default(), rule_order: Vec::new() };
        for rule in sheet.ordered_rules() {
            if !markers.is_empty() && html::needs_marker(&rule.selector, &marker_set) {
                for value in rule.declarations.values() {
                    references(value, |name| { needed.insert(name.to_owned()); });
                }
                copy.rules.insert(rule.id.clone(), rule.clone());
            } else if rule.selector.trim() == variables::ROOT_SELECTOR || variables::mode_of(&rule.selector).is_some() {
                theme_rules.entry(sheet.id.as_str()).or_default().push(rule);
                for (property, value) in &rule.declarations {
                    if let Some(name) = property.strip_prefix("--") {
                        let refs = dependencies.entry(name.to_owned()).or_default();
                        references(value, |name| { refs.insert(name.to_owned()); });
                    }
                }
            }
        }
        sheets.push((sheet, copy));
    }
    let mut collect = |value: &str| references(value, |name| { needed.insert(name.to_owned()); });
    for def in &mut *definitions {
        if let Some(sheet) = &def.stylesheet {
            for value in sheet.rules.values().flat_map(|r| r.declarations.values()) {
                collect(value);
            }
        }
        visit_values(def, &mut |value| collect(value));
    }
    let mut queue: VecDeque<_> = needed.iter().cloned().collect();
    while let Some(name) = queue.pop_front() {
        if let Some(refs) = dependencies.get(&name) {
            queue.extend(refs.iter().filter(|&name| needed.insert(name.clone())).cloned());
        }
    }
    let names = needed.into_iter().filter(|name| dependencies.contains_key(name)).enumerate().map(|(i, name)| {
        (name, format!("{key}-{i}"))
    }).collect::<HashMap<_, _>>();
    drop(marker_set);
    let markers = markers.into_iter().enumerate().map(|(i, old)| (old, format!("data-scope_{key}_{i}"))).collect::<Vec<_>>();

    let mut rest = Vec::new();
    for (sheet, mut copy) in sheets {
        for rule in theme_rules.remove(sheet.id.as_str()).into_iter().flatten() {
            let mut rule = rule.clone();
            rule.declarations.retain(|name, _| name.strip_prefix("--").is_some_and(|name| names.contains_key(name)));
            if !rule.declarations.is_empty() {
                copy.rules.insert(rule.id.clone(), rule);
            }
        }
        if !copy.rules.is_empty() {
            copy.rule_order = sheet.ordered_rules().into_iter().filter(|rule| copy.rules.contains_key(&rule.id)).map(|r| r.id.clone()).collect();
            rewrite_sheet(&mut copy, &names, &markers);
            rest.push(copy);
        }
    }
    for def in definitions {
        visit_values(def, &mut |value| rewrite(value, &names));
        if let Some(sheet) = &mut def.stylesheet {
            rewrite_sheet(sheet, &names, &markers);
        }
        for node in &mut def.template {
            if let Node::Element(e) = node {
                rename_declarations(&mut e.styles, &names);
                rename_markers(&mut e.attributes, &markers);
            }
        }
        for instance in &mut def.instances {
            for value in instance.overrides.values_mut() {
                if let Override::Attributes { attributes, .. } = value {
                    rename_markers(attributes, &markers);
                }
                if let Override::Attributes { properties, .. } | Override::CustomProperties { properties } = value {
                    rename_declarations(properties, &names);
                }
            }
        }
        if let Some(program) = &mut def.component.program {
            for part in program.parts.values_mut() {
                rename_declarations(&mut part.styles, &names);
            }
        }
    }
    rest
}

fn visit_values(def: &mut Definition, visit: &mut impl FnMut(&mut String)) {
    let svg: HashSet<_> = def.template.iter().filter_map(|node| node.as_element().filter(|e| e.namespace == Namespace::Svg).map(|e| e.id.clone())).collect();
    let paint = |name: &str| variables::SVG_PAINT_ATTRIBUTES.contains(&name);
    for node in &mut def.template {
        if let Node::Element(e) = node {
            e.styles.values_mut().for_each(&mut *visit);
            if e.namespace == Namespace::Svg {
                e.attributes.iter_mut().filter(|(k, _)| paint(k)).for_each(|(_, value)| visit(value));
            }
        }
    }
    for instance in &mut def.instances {
        for (id, value) in &mut instance.overrides {
            if let Override::Attributes { attributes, .. } = value && svg.contains(id) {
                attributes.iter_mut().filter(|(k, _)| paint(k)).filter_map(|(_, v)| v.as_mut()).for_each(&mut *visit);
            }
            if let Override::Attributes { properties, .. } | Override::CustomProperties { properties } = value {
                properties.values_mut().flatten().for_each(&mut *visit);
            }
        }
    }
    if let Some(program) = &mut def.component.program {
        for (id, part) in &mut program.parts {
            if svg.contains(id) {
                for (_, expr) in part.attrs.iter_mut().filter(|(name, _)| paint(name)) {
                    values_in_expr(expr, visit);
                }
            }
            for expr in part.styles.values_mut() {
                values_in_expr(expr, visit);
            }
        }
    }
}

fn values_in_expr(expr: &mut Expr, visit: &mut impl FnMut(&mut String)) {
    match expr {
        Expr::Literal(Value::Text(s)) => visit(s),
        Expr::Coalesce(a, b) | Expr::If(_, a, b) => {
            values_in_expr(a, visit);
            values_in_expr(b, visit);
        }
        Expr::Concat(parts) => parts.iter_mut().for_each(|part| values_in_expr(part, visit)),
        _ => {}
    }
}

fn references(value: &str, mut name: impl FnMut(&str)) {
    for (_, selected) in reference_ranges(value) {
        name(selected);
    }
}

fn reference_ranges(value: &str) -> impl Iterator<Item = (usize, &str)> {
    value.match_indices("var(").filter_map(move |(at, _)| {
        let tail = &value[at + 4..];
        let name = tail.trim_start().strip_prefix("--")?;
        let start = at + 4 + tail.len() - name.len();
        let end = name.find(|c: char| c == ',' || c == ')' || c.is_ascii_whitespace())?;
        Some((start, &name[..end]))
    })
}

fn rewrite(value: &mut String, names: &HashMap<String, String>) {
    let mut last = 0;
    let mut out = String::new();
    for (start, name) in reference_ranges(value) {
        if let Some(new) = names.get(name) {
            out.push_str(&value[last..start]);
            out.push_str(new);
            last = start + name.len();
        }
    }
    if last > 0 {
        out.push_str(&value[last..]);
        *value = out;
    }
}

fn rename_declarations<K: AsRef<str> + From<String> + Ord, V>(values: &mut BTreeMap<K, V>, names: &HashMap<String, String>) {
    rename_keys(values, |key| names.get(key.strip_prefix("--")?).map(|new| format!("--{new}")));
}

fn rename_markers<K: AsRef<str> + From<String> + Ord, V>(values: &mut BTreeMap<K, V>, markers: &[(String, String)]) {
    rename_keys(values, |key| markers.iter().find(|(old, _)| old == key).map(|(_, new)| new.clone()));
}

fn rename_keys<K: AsRef<str> + From<String> + Ord, V>(values: &mut BTreeMap<K, V>, mut name: impl FnMut(&str) -> Option<String>) {
    let changes = values.keys().filter_map(|key| Some((key.as_ref().to_owned(), name(key.as_ref())?))).collect::<Vec<_>>();
    for (old, new) in changes {
        if let Some(value) = values.remove(&K::from(old)) {
            values.insert(K::from(new), value);
        }
    }
}

fn rewrite_sheet(sheet: &mut StyleSheet, names: &HashMap<String, String>, markers: &[(String, String)]) {
    for rule in sheet.rules.values_mut() {
        for (old, new) in markers {
            rule.selector = rule.selector.replace(&format!("[{old}]"), &format!("[{new}]"));
        }
        rename_declarations(&mut rule.declarations, names);
        for value in rule.declarations.values_mut() {
            rewrite(value, names);
        }
    }
}
