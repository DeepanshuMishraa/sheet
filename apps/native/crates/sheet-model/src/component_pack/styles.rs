//! Capture the source cascade that has explicit links to the packed layers. Guessing which
//! arbitrary document selectors affect their appearance would pull unrelated page styling in.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use sheet_jsx::{Expr, Value};

use super::Definition;
use crate::{Condition, Document, Instance, Namespace, Node, Operation, Override, PropKind, PropValue, StyleSheet, html, new_id, variables};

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
    let inputs = css_inputs(definitions);
    for def in &mut *definitions {
        if let Some(sheet) = &def.stylesheet {
            for value in sheet.rules.values().flat_map(|r| r.declarations.values()) {
                collect(value);
            }
        }
        visit_values(def, &inputs, &mut |value| collect(value));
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
        visit_values(def, &inputs, &mut |value| rewrite(value, &names));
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

/// Scope the copies at placement, including libraries saved with unscoped selectors.
/// Context stylesheets carry their own markers and document-wide theme variables.
pub(super) fn scope_owned(definitions: &[Definition], ops: &mut [Operation]) {
    let held = definitions.iter().flat_map(|def| &def.template).flat_map(html::scope_markers).collect();
    let mut scope = None;
    for op in &mut *ops {
        let Operation::ComponentDefine { stylesheet: Some(sheet), .. } = op else { continue };
        for rule in sheet.rules.values_mut() {
            if rule.conditions.iter().any(|c| matches!(c, Condition::Keyframes { .. })) || html::needs_marker(&rule.selector, &held) {
                continue;
            }
            let marker = scope.get_or_insert_with(|| new_id(html::SCOPE_MARKER.trim_end_matches('_')));
            rule.selector = if variables::mode_of(&rule.selector).is_some() {
                // A mode is set above the component, or on it.
                format!("{0} :where([{marker}]), {0}:where([{marker}])", rule.selector.trim())
            } else {
                html::scope_selector(&rule.selector, marker)
            };
        }
    }
    let Some(marker) = scope else { return };
    // A nested instance's root mirrors its own component's template root.
    let nested: HashSet<_> = ops.iter().filter_map(|op| match op {
        Operation::InstanceRestore { instance } => Some(instance.root_id.clone()),
        _ => None,
    }).collect();
    for op in ops {
        let Operation::ComponentDefine { template, .. } = op else { continue };
        for node in template {
            if let Node::Element(e) = node && (e.parent_id.is_none() || nested.contains(&e.id)) {
                e.attributes.insert(marker.as_str().into(), String::new());
            }
        }
    }
}

/// The props of each component whose values end up in CSS, directly or through a nested
/// component. Only their values are CSS: another prop's `var(--x)` is text.
fn css_inputs(definitions: &[Definition]) -> HashMap<String, BTreeSet<String>> {
    let mut inputs = HashMap::<String, BTreeSet<String>>::new();
    // Dependencies come first, so a nested component's props are known by now.
    for def in definitions {
        let svg = svg_ids(&def.template);
        let mut names = BTreeSet::new();
        for prop in &def.component.props {
            if let PropKind::Attribute { target, attribute } = &prop.kind && svg.contains(target) && paint(attribute) {
                names.insert(prop.name.clone());
            }
        }
        for (id, part) in def.component.program.iter().flat_map(|p| &p.parts) {
            part.styles.values().for_each(|expr| props_in_expr(expr, &mut names));
            if svg.contains(id) {
                part.attrs.iter().filter(|(name, _)| paint(name)).for_each(|(_, expr)| props_in_expr(expr, &mut names));
            }
            if let Some(nested) = nested_inputs(&def.instances, id, &inputs) {
                part.forward.iter().filter(|(name, _)| nested.contains(*name)).for_each(|(_, expr)| props_in_expr(expr, &mut names));
            }
        }
        inputs.insert(def.component.id.clone(), names);
    }
    inputs
}

fn nested_inputs<'a>(instances: &[Instance], root: &str, inputs: &'a HashMap<String, BTreeSet<String>>) -> Option<&'a BTreeSet<String>> {
    inputs.get(&instances.iter().find(|i| i.root_id == root)?.component_id)
}

fn props_in_expr(expr: &Expr, names: &mut BTreeSet<String>) {
    match expr {
        Expr::Prop(name) => { names.insert(name.clone()); }
        Expr::Coalesce(a, b) | Expr::If(_, a, b) => {
            props_in_expr(a, names);
            props_in_expr(b, names);
        }
        Expr::Concat(parts) => parts.iter().for_each(|part| props_in_expr(part, names)),
        _ => {}
    }
}

fn svg_ids(template: &[Node]) -> HashSet<String> {
    template.iter().filter_map(Node::as_element).filter(|e| e.namespace == Namespace::Svg).map(|e| e.id.clone()).collect()
}

fn paint(name: &str) -> bool {
    variables::SVG_PAINT_ATTRIBUTES.contains(&name)
}

fn visit_values(def: &mut Definition, inputs: &HashMap<String, BTreeSet<String>>, visit: &mut impl FnMut(&mut String)) {
    let own = inputs.get(&def.component.id);
    let is_css = |name: &str| own.is_some_and(|names| names.contains(name));
    for prop in def.component.props.iter_mut().filter(|p| is_css(&p.name)) {
        match &mut prop.kind {
            PropKind::String { default } => visit(default),
            PropKind::Variant { options, default } => options.iter_mut().chain([default]).for_each(&mut *visit),
            _ => {}
        }
    }
    for instance in &mut def.instances {
        let Some(names) = inputs.get(&instance.component_id) else { continue };
        for (_, value) in instance.props.iter_mut().filter(|(name, _)| names.contains(*name)) {
            if let PropValue::Text(text) = value { visit(text) }
        }
    }
    let svg = svg_ids(&def.template);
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
            if let Some(nested) = nested_inputs(&def.instances, id, inputs) {
                for (_, expr) in part.forward.iter_mut().filter(|(name, _)| nested.contains(*name)) {
                    values_in_expr(expr, visit);
                }
            }
            // A test such as `color === 'var(--brand)'` has to follow the prop's new value.
            for expr in part.text.iter_mut().chain(&mut part.show).chain(part.attrs.values_mut()).chain(part.styles.values_mut()).chain(part.forward.values_mut()) {
                tests_in_expr(expr, &is_css, visit);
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

/// The text a CSS prop is compared with.
fn tests_in_expr(expr: &mut Expr, is_css: &impl Fn(&str) -> bool, visit: &mut impl FnMut(&mut String)) {
    match expr {
        Expr::Equal(a, b) => match (&mut **a, &mut **b) {
            (Expr::Prop(name), Expr::Literal(Value::Text(text))) | (Expr::Literal(Value::Text(text)), Expr::Prop(name)) if is_css(name) => visit(text),
            (a, b) => {
                tests_in_expr(a, is_css, visit);
                tests_in_expr(b, is_css, visit);
            }
        },
        Expr::Not(a) => tests_in_expr(a, is_css, visit),
        Expr::Coalesce(a, b) => {
            tests_in_expr(a, is_css, visit);
            tests_in_expr(b, is_css, visit);
        }
        Expr::If(test, a, b) => [test, a, b].into_iter().for_each(|e| tests_in_expr(e, is_css, visit)),
        Expr::Concat(parts) => parts.iter_mut().for_each(|part| tests_in_expr(part, is_css, visit)),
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
