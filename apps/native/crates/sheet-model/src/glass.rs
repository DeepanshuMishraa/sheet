//! Canvas glass presets are ordinary CSS declarations and remain editable after insertion.

use std::collections::BTreeMap;

pub(crate) const WEB_RUNTIME: &str = include_str!("glass_web.js");
pub(crate) const WEB_RULE: &str = concat!(
    "@property --sheet-glass-lens{syntax:\"<integer>\";inherits:false;initial-value:0}",
    "@property --sheet-glass-web-filter{syntax:\"*\";inherits:false;initial-value:blur(0px)}",
);

pub const PRESETS: &[(&str, &str)] = &[
    ("regular", "Regular"),
    ("clear", "Clear"),
    ("tinted", "Tinted"),
    ("dark", "Dark"),
    ("frosted", "Frosted"),
    ("none", "None"),
];

pub fn preset(name: &str) -> Option<BTreeMap<String, String>> {
    let (mode, frost, tint) = match name {
        "regular" => ("regular", "0.35", "#ffffff2e"),
        "clear" => ("clear", "0", "#ffffff0f"),
        "tinted" => ("regular", "0.25", "#b3d5ff40"),
        "dark" => ("regular", "0.45", "#1518287a"),
        "frosted" => ("regular", "0.8", "#ffffff66"),
        "none" => ("none", "0", "#ffffff00"),
        _ => return None,
    };
    Some(
        [
            ("--glass", mode),
            ("--glass-frost", frost),
            ("--glass-tint", tint),
            ("--glass-refraction", "0.6"),
            ("--glass-depth", "12px"),
            ("--glass-rim", "0.5"),
            ("--glass-shadow", "0.4"),
        ]
        .into_iter()
        .map(|(k, v)| (k.into(), v.into()))
        .collect(),
    )
}

pub(crate) fn web_styles(
    authored: &BTreeMap<String, String>,
) -> std::borrow::Cow<'_, BTreeMap<String, String>> {
    let Some(mode) = authored.get("--glass") else {
        return std::borrow::Cow::Borrowed(authored);
    };
    let priority = if mode.trim_end().ends_with("!important") { " !important" } else { "" };
    let mode = mode.trim().trim_end_matches("!important").trim();
    let (frost, tint) = match mode {
        "clear" => ("0", "#ffffff0f"),
        "regular" => ("0.35", "#ffffff2e"),
        "none" => ("0", "transparent"),
        _ => return std::borrow::Cow::Borrowed(authored),
    };
    let mut style = authored.clone();
    let lens = if mode == "none" { "0" } else { "1" };
    style.insert("--sheet-glass-lens".into(), format!("{lens}{priority}"));
    let filter = if mode == "none" {
        "none".into()
    } else {
        format!("blur(calc(var(--glass-frost, {frost}) * 18px)) saturate(1.2) var(--sheet-glass-web-filter, blur(0px))")
    };
    for property in ["backdrop-filter", "-webkit-backdrop-filter"] {
        style
            .entry(property.into())
            .or_insert_with(|| format!("{filter}{priority}"));
    }
    if !style.contains_key("background") {
        style
            .entry("background-color".into())
            .or_insert_with(|| if mode == "none" {
                format!("transparent{priority}")
            } else {
                format!("var(--glass-tint, {tint}){priority}")
            });
    }
    style.entry("box-shadow".into()).or_insert_with(|| {
        let shadow = if mode == "none" { "none" } else { "inset 0 1px 1px #ffffff65, inset 0 -1px 1px #ffffff28" };
        format!("{shadow}{priority}")
    });
    std::borrow::Cow::Owned(style)
}
