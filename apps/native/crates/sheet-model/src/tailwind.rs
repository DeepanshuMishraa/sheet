//! Tailwind in and out.
//!
//! In: a `class` list becomes styles. Plain utilities (`p-4 bg-blue-500`) become the element's
//! inline styles, so the inspector edits them like any other style. Utilities behind a
//! variant (`hover:`, `md:`, `dark:`) or that style children (`space-y-4`) stay on the element
//! as classes and become rules matched by `[class~="…"]`, marked `!important` so they win over
//! inline styles as they would over the base utility. `dark:` follows Sheet's modes
//! (`data-theme="dark"`). Values come out in px (one spacing step is 4px).
//!
//! Out: styles become utilities where one says exactly the same thing, else arbitrary values
//! (`w-[812px]`, `bg-[var(--accent)]`, `[mix-blend-mode:multiply]`), so tokens stay tokens.

use std::collections::{BTreeMap, HashSet};

use crate::Condition;

/// The attribute that marks a subtree written with Tailwind; the preflight applies inside it.
pub const MARK: &str = "data-tailwind";
/// The stylesheet holding variant and child-selector utility rules.
pub const STYLESHEET: &str = "Tailwind";
/// The stylesheet holding Tailwind's base reset, scoped to marked subtrees.
pub const BASE_STYLESHEET: &str = "Tailwind base";

/// Tailwind's preflight, scoped to `[data-tailwind]` subtrees so the rest of a design keeps its
/// own defaults.
pub fn preflight() -> Vec<(String, BTreeMap<String, String>)> {
    let m = format!("[{MARK}]");
    let decls = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect::<BTreeMap<_, _>>();
    let within = |tags: &[&str]| tags.iter().map(|t| format!("{m} {t}")).collect::<Vec<_>>().join(", ");
    vec![
        (format!("{m}, {m} *"), decls(&[("box-sizing", "border-box"), ("margin", "0"), ("padding", "0"), ("border-width", "0"), ("border-style", "solid")])),
        (m.clone(), decls(&[("line-height", "1.5"), ("font-family", "ui-sans-serif, system-ui, sans-serif")])),
        (within(&["h1", "h2", "h3", "h4", "h5", "h6"]), decls(&[("font-size", "inherit"), ("font-weight", "inherit")])),
        (within(&["a"]), decls(&[("color", "inherit"), ("text-decoration", "inherit")])),
        (within(&["ol", "ul", "menu"]), decls(&[("list-style", "none")])),
        (within(&["img", "svg", "video", "canvas"]), decls(&[("display", "block"), ("vertical-align", "middle")])),
        (within(&["img", "video"]), decls(&[("max-width", "100%"), ("height", "auto")])),
        (within(&["button", "input", "select", "textarea"]), decls(&[("font-family", "inherit"), ("font-size", "100%"), ("color", "inherit"), ("background-color", "transparent")])),
    ]
}

/// What a `class` list adds up to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Classes {
    /// Inline styles from plain utilities.
    pub styles: BTreeMap<String, String>,
    /// Classes that stay on the element: unknown names, and utilities that live in rules.
    pub keep: Vec<String>,
    /// `(selector, declarations, conditions)` for variant and child-selector utilities.
    pub rules: Vec<(String, BTreeMap<String, String>, Vec<Condition>)>,
    /// Whether any utility was recognised.
    pub tailwind: bool,
}

#[derive(Clone, Debug, PartialEq)]
enum Variant {
    Pseudo(&'static str),
    MinWidth(u32),
    Dark,
}

enum Util {
    Decls(Vec<(String, String)>),
    /// `space-x-4`: declarations for `> * + *`.
    Children(Vec<(String, String)>),
    Gradient(Grad),
}

enum Grad {
    Dir(String),
    From(String),
    Via(String),
    To(String),
}

const SPACING: &[f64] = &[0.0, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 3.5, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0, 14.0, 16.0, 20.0, 24.0, 28.0, 32.0, 36.0, 40.0, 44.0, 48.0, 52.0, 56.0, 60.0, 64.0, 72.0, 80.0, 96.0];

const BREAKPOINTS: &[(&str, u32)] = &[("sm", 640), ("md", 768), ("lg", 1024), ("xl", 1280), ("2xl", 1536)];

const PSEUDO: &[(&str, &str)] = &[
    ("hover", ":hover"),
    ("focus", ":focus"),
    ("focus-visible", ":focus-visible"),
    ("focus-within", ":focus-within"),
    ("active", ":active"),
    ("visited", ":visited"),
    ("disabled", ":disabled"),
    ("checked", ":checked"),
    ("first", ":first-child"),
    ("last", ":last-child"),
    ("odd", ":nth-child(odd)"),
    ("even", ":nth-child(even)"),
];

const TEXT_SIZES: &[(&str, &str, &str)] = &[
    ("xs", "12px", "16px"),
    ("sm", "14px", "20px"),
    ("base", "16px", "24px"),
    ("lg", "18px", "28px"),
    ("xl", "20px", "28px"),
    ("2xl", "24px", "32px"),
    ("3xl", "30px", "36px"),
    ("4xl", "36px", "40px"),
    ("5xl", "48px", "1"),
    ("6xl", "60px", "1"),
    ("7xl", "72px", "1"),
    ("8xl", "96px", "1"),
    ("9xl", "128px", "1"),
];

const RADII: &[(&str, &str)] = &[("none", "0px"), ("sm", "2px"), ("", "4px"), ("md", "6px"), ("lg", "8px"), ("xl", "12px"), ("2xl", "16px"), ("3xl", "24px"), ("full", "9999px")];

const SHADOWS: &[(&str, &str)] = &[
    ("sm", "0 1px 2px 0 rgba(0, 0, 0, 0.05)"),
    ("", "0 1px 3px 0 rgba(0, 0, 0, 0.1), 0 1px 2px -1px rgba(0, 0, 0, 0.1)"),
    ("md", "0 4px 6px -1px rgba(0, 0, 0, 0.1), 0 2px 4px -2px rgba(0, 0, 0, 0.1)"),
    ("lg", "0 10px 15px -3px rgba(0, 0, 0, 0.1), 0 4px 6px -4px rgba(0, 0, 0, 0.1)"),
    ("xl", "0 20px 25px -5px rgba(0, 0, 0, 0.1), 0 8px 10px -6px rgba(0, 0, 0, 0.1)"),
    ("2xl", "0 25px 50px -12px rgba(0, 0, 0, 0.25)"),
    ("inner", "inset 0 2px 4px 0 rgba(0, 0, 0, 0.05)"),
    ("none", "none"),
];

const BLURS: &[(&str, &str)] = &[("none", "0px"), ("sm", "4px"), ("", "8px"), ("md", "12px"), ("lg", "16px"), ("xl", "24px"), ("2xl", "40px"), ("3xl", "64px")];

const MAX_WIDTHS: &[(&str, &str)] = &[("xs", "320px"), ("sm", "384px"), ("md", "448px"), ("lg", "512px"), ("xl", "576px"), ("2xl", "672px"), ("3xl", "768px"), ("4xl", "896px"), ("5xl", "1024px"), ("6xl", "1152px"), ("7xl", "1280px"), ("prose", "65ch")];

const WEIGHTS: &[(&str, &str)] = &[("thin", "100"), ("extralight", "200"), ("light", "300"), ("normal", "400"), ("medium", "500"), ("semibold", "600"), ("bold", "700"), ("extrabold", "800"), ("black", "900")];

const LEADING: &[(&str, &str)] = &[("none", "1"), ("tight", "1.25"), ("snug", "1.375"), ("normal", "1.5"), ("relaxed", "1.625"), ("loose", "2")];

const TRACKING: &[(&str, &str)] = &[("tighter", "-0.05em"), ("tight", "-0.025em"), ("normal", "0em"), ("wide", "0.025em"), ("wider", "0.05em"), ("widest", "0.1em")];

const FONTS: &[(&str, &str)] = &[("sans", "ui-sans-serif, system-ui, sans-serif"), ("serif", "ui-serif, Georgia, serif"), ("mono", "ui-monospace, SFMono-Regular, Menlo, monospace")];

/// Utilities with fixed declarations, both directions. Longer entries first so export
/// prefers them.
/// Tailwind's `animate-*` utilities: name, the `animation` they set, and their keyframes.
type Frames = &'static [(&'static str, &'static [(&'static str, &'static str)])];
const ANIMATIONS: &[(&str, &str, Frames)] = &[
    ("spin", "spin 1s linear infinite", &[("to", &[("transform", "rotate(360deg)")])]),
    ("ping", "ping 1s cubic-bezier(0, 0, 0.2, 1) infinite", &[("75%, 100%", &[("transform", "scale(2)"), ("opacity", "0")])]),
    ("pulse", "pulse 2s cubic-bezier(0.4, 0, 0.6, 1) infinite", &[("50%", &[("opacity", "0.5")])]),
    ("bounce", "bounce 1s infinite", &[
        ("0%, 100%", &[("transform", "translateY(-25%)"), ("animation-timing-function", "cubic-bezier(0.8, 0, 1, 1)")]),
        ("50%", &[("transform", "none"), ("animation-timing-function", "cubic-bezier(0, 0, 0.2, 1)")]),
    ]),
];

const FIXED: &[(&str, &[(&str, &str)])] = &[
    ("truncate", &[("overflow", "hidden"), ("text-overflow", "ellipsis"), ("white-space", "nowrap")]),
    ("transition", &[("transition-property", "color, background-color, border-color, text-decoration-color, fill, stroke, opacity, box-shadow, transform, filter, backdrop-filter"), ("transition-timing-function", "cubic-bezier(0.4, 0, 0.2, 1)"), ("transition-duration", "150ms")]),
    ("transition-colors", &[("transition-property", "color, background-color, border-color, text-decoration-color, fill, stroke"), ("transition-timing-function", "cubic-bezier(0.4, 0, 0.2, 1)"), ("transition-duration", "150ms")]),
    ("transition-all", &[("transition-property", "all"), ("transition-timing-function", "cubic-bezier(0.4, 0, 0.2, 1)"), ("transition-duration", "150ms")]),
    ("outline-none", &[("outline", "2px solid transparent"), ("outline-offset", "2px")]),
    ("mx-auto", &[("margin-left", "auto"), ("margin-right", "auto")]),
    ("flex", &[("display", "flex")]),
    ("inline-flex", &[("display", "inline-flex")]),
    ("grid", &[("display", "grid")]),
    ("inline-grid", &[("display", "inline-grid")]),
    ("block", &[("display", "block")]),
    ("inline-block", &[("display", "inline-block")]),
    ("inline", &[("display", "inline")]),
    ("contents", &[("display", "contents")]),
    ("hidden", &[("display", "none")]),
    ("flex-row", &[("flex-direction", "row")]),
    ("flex-row-reverse", &[("flex-direction", "row-reverse")]),
    ("flex-col", &[("flex-direction", "column")]),
    ("flex-col-reverse", &[("flex-direction", "column-reverse")]),
    ("flex-wrap", &[("flex-wrap", "wrap")]),
    ("flex-nowrap", &[("flex-wrap", "nowrap")]),
    ("flex-1", &[("flex", "1 1 0%")]),
    ("flex-auto", &[("flex", "1 1 auto")]),
    ("flex-initial", &[("flex", "0 1 auto")]),
    ("flex-none", &[("flex", "none")]),
    ("grow", &[("flex-grow", "1")]),
    ("grow-0", &[("flex-grow", "0")]),
    ("shrink", &[("flex-shrink", "1")]),
    ("shrink-0", &[("flex-shrink", "0")]),
    ("items-start", &[("align-items", "flex-start")]),
    ("items-end", &[("align-items", "flex-end")]),
    ("items-center", &[("align-items", "center")]),
    ("items-baseline", &[("align-items", "baseline")]),
    ("items-stretch", &[("align-items", "stretch")]),
    ("justify-start", &[("justify-content", "flex-start")]),
    ("justify-end", &[("justify-content", "flex-end")]),
    ("justify-center", &[("justify-content", "center")]),
    ("justify-between", &[("justify-content", "space-between")]),
    ("justify-around", &[("justify-content", "space-around")]),
    ("justify-evenly", &[("justify-content", "space-evenly")]),
    ("justify-items-center", &[("justify-items", "center")]),
    ("self-auto", &[("align-self", "auto")]),
    ("self-start", &[("align-self", "flex-start")]),
    ("self-end", &[("align-self", "flex-end")]),
    ("self-center", &[("align-self", "center")]),
    ("self-stretch", &[("align-self", "stretch")]),
    ("content-center", &[("align-content", "center")]),
    ("content-between", &[("align-content", "space-between")]),
    ("place-items-center", &[("place-items", "center")]),
    ("place-content-center", &[("place-content", "center")]),
    ("grid-flow-row", &[("grid-auto-flow", "row")]),
    ("grid-flow-col", &[("grid-auto-flow", "column")]),
    ("grid-flow-dense", &[("grid-auto-flow", "dense")]),
    ("col-span-full", &[("grid-column", "1 / -1")]),
    ("static", &[("position", "static")]),
    ("relative", &[("position", "relative")]),
    ("absolute", &[("position", "absolute")]),
    ("fixed", &[("position", "fixed")]),
    ("sticky", &[("position", "sticky")]),
    ("overflow-auto", &[("overflow", "auto")]),
    ("overflow-hidden", &[("overflow", "hidden")]),
    ("overflow-clip", &[("overflow", "clip")]),
    ("overflow-visible", &[("overflow", "visible")]),
    ("overflow-scroll", &[("overflow", "scroll")]),
    ("overflow-x-auto", &[("overflow-x", "auto")]),
    ("overflow-y-auto", &[("overflow-y", "auto")]),
    ("overflow-x-hidden", &[("overflow-x", "hidden")]),
    ("overflow-y-hidden", &[("overflow-y", "hidden")]),
    ("text-left", &[("text-align", "left")]),
    ("text-center", &[("text-align", "center")]),
    ("text-right", &[("text-align", "right")]),
    ("text-justify", &[("text-align", "justify")]),
    ("uppercase", &[("text-transform", "uppercase")]),
    ("lowercase", &[("text-transform", "lowercase")]),
    ("capitalize", &[("text-transform", "capitalize")]),
    ("normal-case", &[("text-transform", "none")]),
    ("italic", &[("font-style", "italic")]),
    ("not-italic", &[("font-style", "normal")]),
    ("underline", &[("text-decoration-line", "underline")]),
    ("line-through", &[("text-decoration-line", "line-through")]),
    ("no-underline", &[("text-decoration-line", "none")]),
    ("whitespace-normal", &[("white-space", "normal")]),
    ("whitespace-nowrap", &[("white-space", "nowrap")]),
    ("whitespace-pre", &[("white-space", "pre")]),
    ("whitespace-pre-wrap", &[("white-space", "pre-wrap")]),
    ("break-words", &[("overflow-wrap", "break-word")]),
    ("break-all", &[("word-break", "break-all")]),
    ("text-ellipsis", &[("text-overflow", "ellipsis")]),
    ("antialiased", &[("-webkit-font-smoothing", "antialiased")]),
    ("tabular-nums", &[("font-variant-numeric", "tabular-nums")]),
    ("cursor-pointer", &[("cursor", "pointer")]),
    ("cursor-default", &[("cursor", "default")]),
    ("cursor-not-allowed", &[("cursor", "not-allowed")]),
    ("select-none", &[("user-select", "none")]),
    ("select-text", &[("user-select", "text")]),
    ("select-all", &[("user-select", "all")]),
    ("pointer-events-none", &[("pointer-events", "none")]),
    ("pointer-events-auto", &[("pointer-events", "auto")]),
    ("object-cover", &[("object-fit", "cover")]),
    ("object-contain", &[("object-fit", "contain")]),
    ("object-fill", &[("object-fit", "fill")]),
    ("object-center", &[("object-position", "center")]),
    ("aspect-square", &[("aspect-ratio", "1 / 1")]),
    ("aspect-video", &[("aspect-ratio", "16 / 9")]),
    ("aspect-auto", &[("aspect-ratio", "auto")]),
    ("box-border", &[("box-sizing", "border-box")]),
    ("box-content", &[("box-sizing", "content-box")]),
    ("isolate", &[("isolation", "isolate")]),
    ("visible", &[("visibility", "visible")]),
    ("invisible", &[("visibility", "hidden")]),
    ("list-none", &[("list-style-type", "none")]),
    ("list-disc", &[("list-style-type", "disc")]),
    ("list-decimal", &[("list-style-type", "decimal")]),
    ("ease-linear", &[("transition-timing-function", "linear")]),
    ("ease-in", &[("transition-timing-function", "cubic-bezier(0.4, 0, 1, 1)")]),
    ("ease-out", &[("transition-timing-function", "cubic-bezier(0, 0, 0.2, 1)")]),
    ("ease-in-out", &[("transition-timing-function", "cubic-bezier(0.4, 0, 0.2, 1)")]),
    ("border-solid", &[("border-style", "solid")]),
    ("border-dashed", &[("border-style", "dashed")]),
    ("border-dotted", &[("border-style", "dotted")]),
    ("border-none", &[("border-style", "none")]),
];

const PALETTE: &[(&str, [&str; 11])] = &[
    ("slate", ["#f8fafc", "#f1f5f9", "#e2e8f0", "#cbd5e1", "#94a3b8", "#64748b", "#475569", "#334155", "#1e293b", "#0f172a", "#020617"]),
    ("gray", ["#f9fafb", "#f3f4f6", "#e5e7eb", "#d1d5db", "#9ca3af", "#6b7280", "#4b5563", "#374151", "#1f2937", "#111827", "#030712"]),
    ("zinc", ["#fafafa", "#f4f4f5", "#e4e4e7", "#d4d4d8", "#a1a1aa", "#71717a", "#52525b", "#3f3f46", "#27272a", "#18181b", "#09090b"]),
    ("neutral", ["#fafafa", "#f5f5f5", "#e5e5e5", "#d4d4d4", "#a3a3a3", "#737373", "#525252", "#404040", "#262626", "#171717", "#0a0a0a"]),
    ("stone", ["#fafaf9", "#f5f5f4", "#e7e5e4", "#d6d3d1", "#a8a29e", "#78716c", "#57534e", "#44403c", "#292524", "#1c1917", "#0c0a09"]),
    ("red", ["#fef2f2", "#fee2e2", "#fecaca", "#fca5a5", "#f87171", "#ef4444", "#dc2626", "#b91c1c", "#991b1b", "#7f1d1d", "#450a0a"]),
    ("orange", ["#fff7ed", "#ffedd5", "#fed7aa", "#fdba74", "#fb923c", "#f97316", "#ea580c", "#c2410c", "#9a3412", "#7c2d12", "#431407"]),
    ("amber", ["#fffbeb", "#fef3c7", "#fde68a", "#fcd34d", "#fbbf24", "#f59e0b", "#d97706", "#b45309", "#92400e", "#78350f", "#451a03"]),
    ("yellow", ["#fefce8", "#fef9c3", "#fef08a", "#fde047", "#facc15", "#eab308", "#ca8a04", "#a16207", "#854d0e", "#713f12", "#422006"]),
    ("lime", ["#f7fee7", "#ecfccb", "#d9f99d", "#bef264", "#a3e635", "#84cc16", "#65a30d", "#4d7c0f", "#3f6212", "#365314", "#1a2e05"]),
    ("green", ["#f0fdf4", "#dcfce7", "#bbf7d0", "#86efac", "#4ade80", "#22c55e", "#16a34a", "#15803d", "#166534", "#14532d", "#052e16"]),
    ("emerald", ["#ecfdf5", "#d1fae5", "#a7f3d0", "#6ee7b7", "#34d399", "#10b981", "#059669", "#047857", "#065f46", "#064e3b", "#022c22"]),
    ("teal", ["#f0fdfa", "#ccfbf1", "#99f6e4", "#5eead4", "#2dd4bf", "#14b8a6", "#0d9488", "#0f766e", "#115e59", "#134e4a", "#042f2e"]),
    ("cyan", ["#ecfeff", "#cffafe", "#a5f3fc", "#67e8f9", "#22d3ee", "#06b6d4", "#0891b2", "#0e7490", "#155e75", "#164e63", "#083344"]),
    ("sky", ["#f0f9ff", "#e0f2fe", "#bae6fd", "#7dd3fc", "#38bdf8", "#0ea5e9", "#0284c7", "#0369a1", "#075985", "#0c4a6e", "#082f49"]),
    ("blue", ["#eff6ff", "#dbeafe", "#bfdbfe", "#93c5fd", "#60a5fa", "#3b82f6", "#2563eb", "#1d4ed8", "#1e40af", "#1e3a8a", "#172554"]),
    ("indigo", ["#eef2ff", "#e0e7ff", "#c7d2fe", "#a5b4fc", "#818cf8", "#6366f1", "#4f46e5", "#4338ca", "#3730a3", "#312e81", "#1e1b4b"]),
    ("violet", ["#f5f3ff", "#ede9fe", "#ddd6fe", "#c4b5fd", "#a78bfa", "#8b5cf6", "#7c3aed", "#6d28d9", "#5b21b6", "#4c1d95", "#2e1065"]),
    ("purple", ["#faf5ff", "#f3e8ff", "#e9d5ff", "#d8b4fe", "#c084fc", "#a855f7", "#9333ea", "#7e22ce", "#6b21a8", "#581c87", "#3b0764"]),
    ("fuchsia", ["#fdf4ff", "#fae8ff", "#f5d0fe", "#f0abfc", "#e879f9", "#d946ef", "#c026d3", "#a21caf", "#86198f", "#701a75", "#4a044e"]),
    ("pink", ["#fdf2f8", "#fce7f3", "#fbcfe8", "#f9a8d4", "#f472b6", "#ec4899", "#db2777", "#be185d", "#9d174d", "#831843", "#500724"]),
    ("rose", ["#fff1f2", "#ffe4e6", "#fecdd3", "#fda4af", "#fb7185", "#f43f5e", "#e11d48", "#be123c", "#9f1239", "#881337", "#4c0519"]),
];
const SHADES: [&str; 11] = ["50", "100", "200", "300", "400", "500", "600", "700", "800", "900", "950"];

fn d(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()
}

fn px(n: f64) -> String {
    let n = (n * 1000.0).round() / 1000.0;
    if n == 0.0 { "0px".into() } else { format!("{n}px") }
}

/// An arbitrary value's CSS: `[12px]` → `12px`, `[1fr_2fr]` → `1fr 2fr` (`\_` keeps an
/// underscore), `(--x)` → `var(--x)`.
fn arbitrary(v: &str) -> Option<String> {
    if let Some(inner) = v.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
        let mut out = String::new();
        let mut chars = inner.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '\\' if chars.peek() == Some(&'_') => {
                    chars.next();
                    out.push('_');
                }
                '_' => out.push(' '),
                c => out.push(c),
            }
        }
        return (!out.is_empty()).then_some(out);
    }
    let inner = v.strip_prefix('(').and_then(|r| r.strip_suffix(')'))?;
    let var = inner.split_once(':').map_or(inner, |(_, v)| v);
    var.starts_with("--").then(|| format!("var({var})"))
}

/// The type hint of an arbitrary value (`[length:var(--x)]`) and the value without it.
fn hinted(v: &str) -> (Option<&str>, &str) {
    for hint in ["length", "color", "image", "url", "number", "family-name", "percentage"] {
        if let Some(rest) = v.strip_prefix(&format!("[{hint}:")) {
            return (Some(hint), rest);
        }
    }
    (None, v)
}

fn looks_like_color(v: &str) -> bool {
    let v = v.trim().to_ascii_lowercase();
    v.starts_with('#') || ["rgb(", "rgba(", "hsl(", "hsla(", "oklch(", "oklab(", "lab(", "lch(", "color-mix(", "color(", "var("].iter().any(|p| v.starts_with(p)) || matches!(v.as_str(), "transparent" | "currentcolor" | "white" | "black" | "red" | "blue" | "green" | "inherit")
}

fn looks_like_length(v: &str) -> bool {
    let v = v.trim();
    v.starts_with(|c: char| c.is_ascii_digit() || c == '.' || c == '-') || v.starts_with("calc(") || v.starts_with("clamp(") || v.starts_with("min(") || v.starts_with("max(")
}

/// A spacing value: `4` → 16px, `px` → 1px, `1/2` → 50% (with `fractions`), `full`, `auto`,
/// arbitrary values.
fn spacing(v: &str, fractions: bool) -> Option<String> {
    if let Some(a) = arbitrary(v) {
        return Some(a);
    }
    match v {
        "px" => return Some("1px".into()),
        "auto" => return Some("auto".into()),
        "full" if fractions => return Some("100%".into()),
        _ => {}
    }
    if let Some((a, b)) = v.split_once('/').filter(|_| fractions) {
        let (a, b) = (a.parse::<f64>().ok()?, b.parse::<f64>().ok()?);
        return (b > 0.0).then(|| format!("{}%", ((a / b) * 100_000.0).round() / 1000.0));
    }
    let n: f64 = v.parse().ok()?;
    (n >= 0.0 && (n * 4.0).fract() == 0.0).then(|| px(n * 4.0))
}

fn palette(name: &str) -> Option<&'static str> {
    let (family, shade) = name.rsplit_once('-')?;
    let row = PALETTE.iter().find(|(f, _)| *f == family)?;
    let i = SHADES.iter().position(|s| *s == shade)?;
    Some(row.1[i])
}

/// A colour: palette names, `white`, `black`, `transparent`, `current`, arbitrary values and
/// `(--token)`, with an optional `/50` opacity.
fn color(v: &str) -> Option<String> {
    let (base, alpha) = match v.rsplit_once('/') {
        Some((b, a)) if !b.ends_with(']') || !a.is_empty() => {
            let alpha = if let Some(x) = a.strip_prefix('[').and_then(|r| r.strip_suffix(']')) { x.parse::<f64>().ok()? } else { a.parse::<f64>().ok()? / 100.0 };
            (b, Some(alpha))
        }
        _ => (v, None),
    };
    // A fraction inside brackets (`[1/2]`) is not an opacity.
    let (base, alpha) = if base.starts_with('[') && !base.ends_with(']') { (v, None) } else { (base, alpha) };
    let c = match base {
        "white" => "#ffffff".to_owned(),
        "black" => "#000000".to_owned(),
        "transparent" => "transparent".to_owned(),
        "current" => "currentColor".to_owned(),
        "inherit" => "inherit".to_owned(),
        b if b.starts_with('[') || b.starts_with('(') => {
            let (hint, rest) = hinted(b);
            let rest = if hint.is_some() { format!("[{rest}") } else { rest.to_owned() };
            let value = arbitrary(&rest)?;
            if hint != Some("color") && !looks_like_color(&value) {
                return None;
            }
            value
        }
        b => palette(b)?.to_owned(),
    };
    Some(match alpha {
        None => c,
        Some(a) => match hex_rgb(&c) {
            Some((r, g, b)) => format!("rgba({r}, {g}, {b}, {})", (a * 1000.0).round() / 1000.0),
            None => format!("color-mix(in srgb, {c} {}%, transparent)", (a * 100.0).round()),
        },
    })
}

fn hex_rgb(c: &str) -> Option<(u8, u8, u8)> {
    let h = c.strip_prefix('#')?;
    let full: String = match h.len() {
        3 => h.chars().flat_map(|c| [c, c]).collect(),
        6 => h.to_owned(),
        _ => return None,
    };
    let p = |i: usize| u8::from_str_radix(&full[i..i + 2], 16).ok();
    Some((p(0)?, p(2)?, p(4)?))
}

fn table(t: &[(&str, &str)], key: &str) -> Option<String> {
    t.iter().find(|(k, _)| *k == key).map(|(_, v)| (*v).to_owned())
}

/// Sides of a spacing or radius prefix: `p` → padding, `px` → left and right, …
fn sides(prefix: &str) -> Option<(&'static str, &'static [&'static str])> {
    Some(match prefix {
        "p" => ("padding", &[""]),
        "px" => ("padding", &["-left", "-right"]),
        "py" => ("padding", &["-top", "-bottom"]),
        "pt" => ("padding", &["-top"]),
        "pr" => ("padding", &["-right"]),
        "pb" => ("padding", &["-bottom"]),
        "pl" => ("padding", &["-left"]),
        "m" => ("margin", &[""]),
        "mx" => ("margin", &["-left", "-right"]),
        "my" => ("margin", &["-top", "-bottom"]),
        "mt" => ("margin", &["-top"]),
        "mr" => ("margin", &["-right"]),
        "mb" => ("margin", &["-bottom"]),
        "ml" => ("margin", &["-left"]),
        _ => return None,
    })
}

/// One utility (no variants) as declarations.
fn utility(u: &str) -> Option<Util> {
    if let Some((_, decls)) = FIXED.iter().find(|(c, _)| *c == u) {
        return Some(Util::Decls(d(decls)));
    }
    // An arbitrary property: `[mix-blend-mode:multiply]`.
    if let Some(inner) = u.strip_prefix('[').and_then(|r| r.strip_suffix(']'))
        && let Some((k, v)) = inner.split_once(':')
        && k.chars().all(|c| c.is_ascii_lowercase() || c == '-')
    {
        return Some(Util::Decls(vec![(k.to_owned(), arbitrary(&format!("[{v}]"))?)]));
    }
    let (neg, u) = match u.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, u),
    };
    let negate = |v: String| if neg && v != "0px" && v != "auto" { if v.starts_with("calc(") || v.starts_with("var(") { format!("calc({v} * -1)") } else { format!("-{v}") } } else { v };
    let (prefix, value) = split_value(u)?;
    let one = |k: &str, v: String| Some(Util::Decls(vec![(k.to_owned(), v)]));

    if let Some((property, suffixes)) = sides(prefix) {
        let v = negate(spacing(value, false)?);
        return Some(Util::Decls(suffixes.iter().map(|s| (format!("{property}{s}"), v.clone())).collect()));
    }
    match prefix {
        "space-x" | "space-y" => {
            let v = negate(spacing(value, false)?);
            let k = if prefix == "space-x" { "margin-left" } else { "margin-top" };
            Some(Util::Children(vec![(k.to_owned(), v)]))
        }
        "gap" => one("gap", spacing(value, false)?),
        "gap-x" => one("column-gap", spacing(value, false)?),
        "gap-y" => one("row-gap", spacing(value, false)?),
        "w" | "h" | "min-w" | "min-h" | "max-w" | "max-h" | "size" => {
            let axis_vh = prefix.ends_with('h');
            let v = match value {
                "screen" => if axis_vh { "100vh".into() } else { "100vw".into() },
                "svh" | "dvh" | "lvh" => format!("100{value}"),
                "fit" => "fit-content".into(),
                "min" => "min-content".into(),
                "max" => "max-content".into(),
                "none" if prefix.starts_with("max") => "none".into(),
                _ if prefix == "max-w" => table(MAX_WIDTHS, value).or_else(|| value.strip_prefix("screen-").and_then(|s| BREAKPOINTS.iter().find(|(n, _)| *n == s)).map(|(_, w)| format!("{w}px"))).or_else(|| spacing(value, true))?,
                _ => spacing(value, true)?,
            };
            match prefix {
                "w" => one("width", v),
                "h" => one("height", v),
                "min-w" => one("min-width", v),
                "min-h" => one("min-height", v),
                "max-w" => one("max-width", v),
                "max-h" => one("max-height", v),
                _ => Some(Util::Decls(vec![("width".into(), v.clone()), ("height".into(), v)])),
            }
        }
        "inset" | "inset-x" | "inset-y" | "top" | "right" | "bottom" | "left" => {
            let v = negate(spacing(value, true)?);
            let keys: &[&str] = match prefix {
                "inset" => &["top", "right", "bottom", "left"],
                "inset-x" => &["left", "right"],
                "inset-y" => &["top", "bottom"],
                p => match p {
                    "top" => &["top"],
                    "right" => &["right"],
                    "bottom" => &["bottom"],
                    _ => &["left"],
                },
            };
            Some(Util::Decls(keys.iter().map(|k| ((*k).to_owned(), v.clone())).collect()))
        }
        "text" => {
            if let Some((_, size, lh)) = TEXT_SIZES.iter().find(|(n, ..)| *n == value) {
                return Some(Util::Decls(d(&[("font-size", size), ("line-height", lh)])));
            }
            let (hint, _) = hinted(value);
            if hint == Some("length") || (hint.is_none() && arbitrary(value).is_some_and(|v| looks_like_length(&v) && !looks_like_color(&v))) {
                let raw = if hint.is_some() { format!("[{}", hinted(value).1) } else { value.to_owned() };
                return one("font-size", arbitrary(&raw)?);
            }
            one("color", color(value)?)
        }
        "bg" => {
            if let Some(dir) = value.strip_prefix("gradient-to-").or_else(|| value.strip_prefix("linear-to-")) {
                return Some(Util::Gradient(Grad::Dir(direction(dir)?)));
            }
            if let Some(c) = color(value) {
                return one("background", c);
            }
            let (hint, rest) = hinted(value);
            let raw = if hint.is_some() { format!("[{rest}") } else { value.to_owned() };
            let v = arbitrary(&raw)?;
            match value {
                "cover" | "contain" => one("background-size", value.to_owned()),
                "center" => one("background-position", "center".into()),
                "no-repeat" => one("background-repeat", "no-repeat".into()),
                _ => one("background", v),
            }
        }
        "from" => Some(Util::Gradient(Grad::From(color(value)?))),
        "via" => Some(Util::Gradient(Grad::Via(color(value)?))),
        "to" => Some(Util::Gradient(Grad::To(color(value)?))),
        "border" | "border-t" | "border-r" | "border-b" | "border-l" | "border-x" | "border-y" => {
            let side: &[&str] = match prefix {
                "border-t" => &["-top"],
                "border-r" => &["-right"],
                "border-b" => &["-bottom"],
                "border-l" => &["-left"],
                "border-x" => &["-left", "-right"],
                "border-y" => &["-top", "-bottom"],
                _ => &[""],
            };
            let width = if value.is_empty() { Some("1px".to_owned()) } else if value.chars().all(|c| c.is_ascii_digit()) { Some(px(value.parse().ok()?)) } else { arbitrary(value).filter(|v| looks_like_length(v) && !looks_like_color(v)) };
            match width {
                Some(w) => Some(Util::Decls(side.iter().map(|s| (format!("border{s}-width"), w.clone())).collect())),
                None => {
                    let c = color(value)?;
                    Some(Util::Decls(side.iter().map(|s| (format!("border{s}-color"), c.clone())).collect()))
                }
            }
        }
        "rounded" | "rounded-t" | "rounded-r" | "rounded-b" | "rounded-l" | "rounded-tl" | "rounded-tr" | "rounded-br" | "rounded-bl" => {
            let v = table(RADII, value).or_else(|| arbitrary(value))?;
            let corners: &[&str] = match prefix {
                "rounded-t" => &["top-left", "top-right"],
                "rounded-r" => &["top-right", "bottom-right"],
                "rounded-b" => &["bottom-right", "bottom-left"],
                "rounded-l" => &["top-left", "bottom-left"],
                "rounded-tl" => &["top-left"],
                "rounded-tr" => &["top-right"],
                "rounded-br" => &["bottom-right"],
                "rounded-bl" => &["bottom-left"],
                _ => return one("border-radius", v),
            };
            Some(Util::Decls(corners.iter().map(|c| (format!("border-{c}-radius"), v.clone())).collect()))
        }
        "shadow" => {
            if let Some(s) = table(SHADOWS, value) {
                return one("box-shadow", s);
            }
            match arbitrary(value) {
                Some(v) if !looks_like_color(&v) || v.contains(' ') => one("box-shadow", v),
                _ => None,
            }
        }
        "font" => {
            if let Some(w) = table(WEIGHTS, value) {
                return one("font-weight", w);
            }
            if let Some(f) = table(FONTS, value) {
                return one("font-family", f);
            }
            let v = arbitrary(value)?;
            if v.chars().all(|c| c.is_ascii_digit()) { one("font-weight", v) } else { one("font-family", v) }
        }
        "leading" => one("line-height", table(LEADING, value).or_else(|| spacing(value, false))?),
        "tracking" => one("letter-spacing", table(TRACKING, value).or_else(|| arbitrary(value))?),
        "opacity" => one("opacity", value.parse::<f64>().ok().map(|n| format!("{}", n / 100.0)).or_else(|| arbitrary(value))?),
        "z" => one("z-index", if value == "auto" { "auto".into() } else { negate(value.parse::<i64>().ok().map(|n| n.to_string()).or_else(|| arbitrary(value))?) }),
        "order" => one("order", value.parse::<i64>().ok().map(|n| n.to_string()).or_else(|| arbitrary(value))?),
        "basis" => one("flex-basis", spacing(value, true)?),
        "flex" => one("flex", arbitrary(value)?),
        "grid-cols" | "grid-rows" => {
            let k = if prefix == "grid-cols" { "grid-template-columns" } else { "grid-template-rows" };
            match value.parse::<u32>() {
                Ok(n) => one(k, format!("repeat({n}, minmax(0, 1fr))")),
                Err(_) => one(k, if value == "none" { "none".into() } else { arbitrary(value)? }),
            }
        }
        "col-span" | "row-span" => {
            let k = if prefix == "col-span" { "grid-column" } else { "grid-row" };
            let n: u32 = value.parse().ok()?;
            one(k, format!("span {n} / span {n}"))
        }
        "duration" => one("transition-duration", value.parse::<u32>().ok().map(|n| format!("{n}ms")).or_else(|| arbitrary(value))?),
        "delay" => one("transition-delay", value.parse::<u32>().ok().map(|n| format!("{n}ms")).or_else(|| arbitrary(value))?),
        "animate" => one("animation", match ANIMATIONS.iter().find(|a| a.0 == value) {
            Some((_, css, _)) => (*css).to_owned(),
            None if value == "none" => "none".into(),
            None => arbitrary(value)?,
        }),
        // The importer combines the components of these transform utilities.
        "scale" | "scale-x" | "scale-y" => {
            let f = match prefix { "scale-x" => "scaleX", "scale-y" => "scaleY", _ => "scale" };
            let n = value.parse::<f64>().ok().map(|n| format!("{}", n / 100.0)).or_else(|| arbitrary(value))?;
            one("transform", format!("{f}({})", negate(n)))
        }
        "rotate" => one("transform", format!("rotate({})", negate(value.parse::<f64>().ok().map(|n| format!("{n}deg")).or_else(|| arbitrary(value))?))),
        "translate-x" | "translate-y" => {
            let f = if prefix == "translate-x" { "translateX" } else { "translateY" };
            one("transform", format!("{f}({})", negate(spacing(value, true)?)))
        }
        "blur" => one("filter", format!("blur({})", table(BLURS, value).or_else(|| arbitrary(value))?)),
        "backdrop-blur" => one("backdrop-filter", format!("blur({})", table(BLURS, value).or_else(|| arbitrary(value))?)),
        "aspect" => one("aspect-ratio", arbitrary(value)?),
        "fill" => one("fill", color(value)?),
        "stroke" => match value.parse::<u32>() {
            Ok(n) => one("stroke-width", n.to_string()),
            Err(_) => one("stroke", color(value)?),
        },
        "cursor" => one("cursor", value.to_owned()),
        _ => None,
    }
}

fn direction(d: &str) -> Option<String> {
    Some(match d {
        "t" => "to top",
        "tr" => "to top right",
        "r" => "to right",
        "br" => "to bottom right",
        "b" => "to bottom",
        "bl" => "to bottom left",
        "l" => "to left",
        "tl" => "to top left",
        _ => return None,
    }
    .to_owned())
}

/// `prefix-value` at the last dash that is not inside brackets and leaves a known prefix:
/// `max-w-[600px]` → (`max-w`, `[600px]`), `border` → (`border`, ``).
fn split_value(u: &str) -> Option<(&str, &str)> {
    let cut = u.find(['[', '(']).unwrap_or(u.len());
    let head = &u[..cut];
    // Try the longest prefix first: `gap-x-4` is `gap-x` + `4`, not `gap` + `x-4`.
    let mut dashes: Vec<usize> = head.match_indices('-').map(|(i, _)| i).collect();
    dashes.reverse();
    const PREFIXES: &[&str] = &[
        "p", "px", "py", "pt", "pr", "pb", "pl", "m", "mx", "my", "mt", "mr", "mb", "ml", "space-x", "space-y", "gap", "gap-x", "gap-y", "w", "h", "min-w", "min-h", "max-w", "max-h", "size", "inset", "inset-x", "inset-y", "top", "right", "bottom", "left", "text", "bg", "from", "via",
        "to", "border", "border-t", "border-r", "border-b", "border-l", "border-x", "border-y", "rounded", "rounded-t", "rounded-r", "rounded-b", "rounded-l", "rounded-tl", "rounded-tr", "rounded-br", "rounded-bl", "shadow", "font", "leading", "tracking", "opacity", "z", "order", "basis", "flex",
        "grid-cols", "grid-rows", "col-span", "row-span", "duration", "delay", "animate", "scale", "scale-x", "scale-y", "rotate", "translate-x", "translate-y", "blur", "backdrop-blur", "aspect", "fill", "stroke", "cursor",
    ];
    for i in dashes {
        let (p, v) = (&u[..i], &u[i + 1..]);
        if PREFIXES.contains(&p) && !v.is_empty() {
            return Some((p, v));
        }
    }
    // Bare prefixes that mean something alone: `border`, `rounded`, `shadow`, `blur`.
    matches!(u, "border" | "border-t" | "border-r" | "border-b" | "border-l" | "border-x" | "border-y" | "rounded" | "rounded-t" | "rounded-r" | "rounded-b" | "rounded-l" | "shadow" | "blur" | "backdrop-blur").then_some((u, ""))
}

/// Splits `md:hover:bg-blue-500` into its variants and utility, at colons outside brackets.
fn split_variants(class: &str) -> (Vec<&str>, &str) {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut start = 0;
    for (i, c) in class.char_indices() {
        match c {
            '[' | '(' => depth += 1,
            ']' | ')' => depth -= 1,
            ':' if depth == 0 => {
                parts.push(&class[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    (parts, &class[start..])
}

fn variant(v: &str) -> Option<Variant> {
    if v == "dark" {
        return Some(Variant::Dark);
    }
    if let Some((_, w)) = BREAKPOINTS.iter().find(|(n, _)| *n == v) {
        return Some(Variant::MinWidth(*w));
    }
    PSEUDO.iter().find(|(n, _)| *n == v).map(|(_, p)| Variant::Pseudo(p))
}

/// Reads a `class` list. `defined` holds class names the design's or the import's CSS
/// defines; those stay plain classes even when a utility has the same name.
pub fn read(class: &str, defined: &HashSet<String>) -> Classes {
    let mut out = Classes::default();
    let mut animations: Vec<&str> = Vec::new();
    let mut transforms = BTreeMap::<(String, usize, bool), (String, Vec<Variant>, String)>::new();
    let transform_kinds = ["translateX", "translateY", "rotate", "scale", "scaleX", "scaleY"];
    let (mut dir, mut from, mut via, mut to) = (None, None, None, None);
    for token in class.split_whitespace() {
        if defined.contains(token) {
            out.keep.push(token.to_owned());
            continue;
        }
        let (variants, util) = split_variants(token);
        let important = util.starts_with('!') || util.ends_with('!');
        let util = util.trim_start_matches('!').trim_end_matches('!');
        let Some(variants) = variants.iter().map(|v| variant(v)).collect::<Option<Vec<_>>>() else {
            out.keep.push(token.to_owned());
            continue;
        };
        let Some(parsed) = utility(util) else {
            out.keep.push(token.to_owned());
            continue;
        };
        out.tailwind = true;
        if let Some((name, _, _)) = util.strip_prefix("animate-").and_then(|v| ANIMATIONS.iter().find(|a| a.0 == v)) {
            animations.push(name);
        }
        if let Util::Decls(decls) = &parsed
            && let [(key, css)] = decls.as_slice()
            && key == "transform"
            && !util.starts_with('[')
            && let Some(index) = css.split_once('(').and_then(|(name, _)| transform_kinds.iter().position(|kind| *kind == name))
        {
            let (prefix, _) = split_variants(token);
            transforms.insert((prefix.join(":"), index, important), (token.to_owned(), variants, css.clone()));
            continue;
        }
        match (parsed, variants.is_empty()) {
            (Util::Decls(decls), true) => out.styles.extend(decls),
            (Util::Gradient(g), true) => match g {
                Grad::Dir(x) => dir = Some(x),
                Grad::From(x) => from = Some(x),
                Grad::Via(x) => via = Some(x),
                Grad::To(x) => to = Some(x),
            },
            (Util::Decls(decls), false) => {
                out.keep.push(token.to_owned());
                out.rules.push(rule(token, &variants, "", decls));
            }
            (Util::Children(decls), _) => {
                out.keep.push(token.to_owned());
                out.rules.push(rule(token, &variants, " > * + *", decls));
            }
            (Util::Gradient(_), false) => out.keep.push(token.to_owned()),
        }
    }
    if transforms.keys().all(|(scope, _, important)| scope.is_empty() && !important) {
        let combined = transforms.values().map(|(_, _, css)| css.as_str()).collect::<Vec<_>>().join(" ");
        if !combined.is_empty() {
            out.styles.entry("transform".into()).or_insert(combined);
        }
    } else {
        // Rules for a utility must be identical across elements: the importer deduplicates
        // by selector. Keep the original classes so the Tailwind export can use its own CSS.
        let properties: Vec<_> = transform_kinds.iter().enumerate().map(|(i, _)| format!("--sheet-tw-transform-{i}")).collect();
        let neutral = ["0px", "0px", "0deg", "1", "1", "1"];
        let joined = transform_kinds.iter().zip(&properties).zip(neutral).map(|((kind, property), neutral)| {
            format!("{kind}(var({property}, {neutral}))")
        }).collect::<Vec<_>>().join(" ");
        let mut transforms: Vec<_> = transforms.into_iter().collect();
        transforms.sort_by_key(|(_, (_, variants, _))| variants.iter().filter_map(|variant| match variant {
            Variant::MinWidth(width) => Some(*width),
            _ => None,
        }).max().unwrap_or_default());
        for ((_, index, important), (token, variants, css)) in transforms {
            let value = css.split_once('(').and_then(|(_, value)| value.strip_suffix(')')).unwrap_or(&css).to_owned();
            out.keep.push(token.clone());
            let decls = vec![(properties[index].clone(), value), ("transform".into(), joined.clone())];
            let (selector, mut declarations, conditions) = rule(&token, &variants, "", decls);
            // Reset on every element with this utility, even when its variant isn't active.
            // A zero-specificity rule leaves its local utility overrides free to win.
            let (class, _, _) = rule(&token, &[], "", Vec::new());
            out.rules.push((format!(":where({class})"), properties.iter().zip(neutral).map(|(property, value)| (property.clone(), value.into())).collect(), Vec::new()));
            if variants.is_empty() && !important {
                for value in declarations.values_mut() {
                    value.truncate(value.len() - " !important".len());
                }
            }
            out.rules.push((selector, declarations, conditions));
        }
    }
    if let Some(dir) = dir {
        let stops: Vec<String> = [from, via, to].into_iter().flatten().collect();
        if !stops.is_empty() {
            let gradient = format!("linear-gradient({dir}, {})", stops.join(", "));
            match out.styles.remove("background") {
                Some(c) => {
                    out.styles.insert("background-color".into(), c);
                    out.styles.insert("background-image".into(), gradient);
                }
                None => {
                    out.styles.insert("background".into(), gradient);
                }
            }
        }
    }
    // `animate-spin` needs its `@keyframes`, as Tailwind's stylesheet carries them.
    for name in animations {
        if let Some((_, _, frames)) = ANIMATIONS.iter().find(|a| a.0 == name) {
            for (offset, decls) in *frames {
                out.rules.push(((*offset).to_owned(), d(decls).into_iter().collect(), vec![Condition::Keyframes { name: name.to_owned(), definition: None }]));
            }
        }
    }
    out
}

fn rule(token: &str, variants: &[Variant], suffix: &str, decls: Vec<(String, String)>) -> (String, BTreeMap<String, String>, Vec<Condition>) {
    let quoted = token.replace('\\', "\\\\").replace('"', "\\\"");
    let mut el = format!("[class~=\"{quoted}\"]");
    let mut conditions = Vec::new();
    let mut dark = false;
    for v in variants {
        match v {
            Variant::Pseudo(p) => el.push_str(p),
            Variant::MinWidth(w) => conditions.push(Condition::Media { query: format!("(min-width: {w}px)") }),
            Variant::Dark => dark = true,
        }
    }
    let selector = if dark { format!("[data-theme=\"dark\"]{el}{suffix}, [data-theme=\"dark\"] {el}{suffix}") } else { format!("{el}{suffix}") };
    let declarations = decls.into_iter().map(|(k, v)| (k, format!("{v} !important"))).collect();
    (selector, declarations, conditions)
}

/// Import deduplication can leave a larger breakpoint's rule earlier when it was
/// imported separately. Put transform rules in breakpoint order within their slots.
pub(crate) fn order_transform_rules(rules: &mut [&crate::StyleRule]) {
    let mut transforms: Vec<_> = rules.iter().enumerate().filter_map(|(i, &rule)| {
        if !rule.declarations.contains_key("transform") || !rule.declarations.keys().any(|key| key.starts_with("--sheet-tw-transform-")) {
            return None;
        }
        let width = rule.conditions.iter().filter_map(|condition| match condition {
            Condition::Media { query } => query.strip_prefix("(min-width: ")?.strip_suffix("px)")?.parse::<u32>().ok(),
            _ => None,
        }).max().unwrap_or_default();
        Some((i, width, rule))
    }).collect();
    let slots: Vec<_> = transforms.iter().map(|&(i, _, _)| i).collect();
    transforms.sort_by_key(|&(_, width, _)| width);
    for (slot, (_, _, rule)) in slots.into_iter().zip(transforms) {
        rules[slot] = rule;
    }
}

/// Class names a CSS selector mentions (`.card > .title:hover` → card, title).
pub fn selector_classes(selector: &str, out: &mut HashSet<String>) {
    let b = selector.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'.' {
            let start = i + 1;
            let mut j = start;
            while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'-' || b[j] == b'_' || b[j] == b'\\' || b[j] >= 0x80) {
                j += if b[j] == b'\\' { 2 } else { 1 };
            }
            if j > start {
                out.insert(selector[start..j.min(b.len())].replace('\\', ""));
            }
            i = j;
        } else {
            i += 1;
        }
    }
}

// ---------------------------------------------------------------------------------------
// Out

fn spacing_class(v: &str) -> Option<String> {
    let v = v.trim();
    if v == "1px" {
        return Some("px".into());
    }
    if v == "auto" {
        return Some("auto".into());
    }
    let n: f64 = v.strip_suffix("px")?.parse().ok()?;
    let step = n / 4.0;
    SPACING.contains(&step).then(|| if step.fract() == 0.0 { format!("{}", step as i64) } else { format!("{step}") })
}

/// An arbitrary value: spaces as `_`, underscores escaped.
fn arb(v: &str) -> String {
    format!("[{}]", v.trim().replace('_', "\\_").replace(' ', "_"))
}

fn color_class(v: &str) -> String {
    let lower = v.trim().to_ascii_lowercase();
    match lower.as_str() {
        "#fff" | "#ffffff" | "white" => return "white".into(),
        "#000" | "#000000" | "black" => return "black".into(),
        "transparent" => return "transparent".into(),
        "currentcolor" => return "current".into(),
        _ => {}
    }
    for (family, shades) in PALETTE {
        if let Some(i) = shades.iter().position(|s| *s == lower) {
            return format!("{family}-{}", SHADES[i]);
        }
    }
    arb(v)
}

fn length_class(prefix: &str, v: &str, fractions: bool) -> String {
    if let Some(s) = spacing_class(v) {
        return format!("{prefix}-{s}");
    }
    let v = v.trim();
    if fractions {
        match v {
            "100%" => return format!("{prefix}-full"),
            "50%" => return format!("{prefix}-1/2"),
            _ => {}
        }
    }
    if let Some(neg) = v.strip_prefix('-').and_then(spacing_class) {
        return format!("-{prefix}-{neg}");
    }
    format!("{prefix}-{}", arb(v))
}

fn find<'a>(t: &'a [(&'a str, &'a str)], value: &str) -> Option<&'a str> {
    t.iter().find(|(_, v)| *v == value.trim()).map(|(k, _)| *k)
}

fn with_key(prefix: &str, key: &str) -> String {
    if key.is_empty() { prefix.to_owned() } else { format!("{prefix}-{key}") }
}

/// Tailwind classes for `styles`: utilities where one says exactly the same, else arbitrary
/// values, so `var(--token)` stays a token.
pub fn classes(styles: &BTreeMap<String, String>) -> String {
    let mut rest: BTreeMap<String, String> = styles.iter().map(|(k, v)| (k.clone(), v.trim().to_owned())).collect();
    let mut out: Vec<String> = Vec::new();
    // Fixed utilities, the ones that say the most first.
    let mut fixed: Vec<&(&str, &[(&str, &str)])> = FIXED.iter().collect();
    fixed.sort_by_key(|(_, decls)| std::cmp::Reverse(decls.len()));
    for (class, decls) in fixed {
        if decls.iter().all(|(k, v)| rest.get(*k).is_some_and(|x| x == v)) {
            for (k, _) in decls.iter() {
                rest.remove(*k);
            }
            out.push((*class).to_owned());
        }
    }
    // Text sizes come with their line height.
    if let (Some(fs), lh) = (rest.get("font-size").cloned(), rest.get("line-height").cloned())
        && let Some((name, ..)) = TEXT_SIZES.iter().find(|(_, s, l)| *s == fs && lh.as_deref() == Some(*l))
    {
        rest.remove("font-size");
        rest.remove("line-height");
        out.push(format!("text-{name}"));
    }
    // Padding and margin shorthands as their side utilities.
    for property in ["padding", "margin"] {
        let short = if property == "padding" { "p" } else { "m" };
        if let Some(v) = rest.get(property).cloned() {
            let parts: Vec<&str> = v.split_whitespace().collect();
            let (t, r, b, l) = match parts.as_slice() {
                [a] => (*a, *a, *a, *a),
                [a, b] => (*a, *b, *a, *b),
                [a, b, c] => (*a, *b, *c, *b),
                [a, b, c, d] => (*a, *b, *c, *d),
                _ => continue,
            };
            rest.remove(property);
            if t == r && r == b && b == l {
                out.push(length_class(short, t, false));
            } else if t == b && l == r {
                out.push(length_class(&format!("{short}y"), t, false));
                out.push(length_class(&format!("{short}x"), l, false));
            } else {
                for (s, val) in [("t", t), ("r", r), ("b", b), ("l", l)] {
                    out.push(length_class(&format!("{short}{s}"), val, false));
                }
            }
        }
        // Equal opposite longhands as `px` / `py`.
        for (pair, a, b) in [("x", "left", "right"), ("y", "top", "bottom")] {
            let (ka, kb) = (format!("{property}-{a}"), format!("{property}-{b}"));
            if let (Some(va), Some(vb)) = (rest.get(&ka), rest.get(&kb))
                && va == vb
            {
                let v = va.clone();
                rest.remove(&ka);
                rest.remove(&kb);
                out.push(length_class(&format!("{short}{pair}"), &v, false));
            }
        }
    }
    // Background gradient with a colour behind it.
    for (k, v) in std::mem::take(&mut rest) {
        let class = match k.as_str() {
            "padding-top" => length_class("pt", &v, false),
            "padding-right" => length_class("pr", &v, false),
            "padding-bottom" => length_class("pb", &v, false),
            "padding-left" => length_class("pl", &v, false),
            "margin-top" => length_class("mt", &v, false),
            "margin-right" => length_class("mr", &v, false),
            "margin-bottom" => length_class("mb", &v, false),
            "margin-left" => length_class("ml", &v, false),
            "gap" => length_class("gap", &v, false),
            "row-gap" => length_class("gap-y", &v, false),
            "column-gap" => length_class("gap-x", &v, false),
            "width" | "height" | "min-width" | "min-height" | "max-width" | "max-height" => {
                let p = match k.as_str() {
                    "width" => "w",
                    "height" => "h",
                    "min-width" => "min-w",
                    "min-height" => "min-h",
                    "max-width" => "max-w",
                    _ => "max-h",
                };
                match v.as_str() {
                    "fit-content" => format!("{p}-fit"),
                    "min-content" => format!("{p}-min"),
                    "max-content" => format!("{p}-max"),
                    "100vw" if p.ends_with('w') => format!("{p}-screen"),
                    "100vh" if p.ends_with('h') => format!("{p}-screen"),
                    _ if p == "max-w" && find(MAX_WIDTHS, &v).is_some() => format!("max-w-{}", find(MAX_WIDTHS, &v).unwrap_or_default()),
                    _ => length_class(p, &v, true),
                }
            }
            "top" | "right" | "bottom" | "left" => length_class(&k, &v, true),
            "background" | "background-color" if looks_like_color(&v) => format!("bg-{}", color_class(&v)),
            "background" | "background-image" => format!("bg-{}", arb(&v)),
            "color" => format!("text-{}", color_class(&v)),
            "border-color" => format!("border-{}", color_class(&v)),
            "fill" => format!("fill-{}", color_class(&v)),
            "stroke" => format!("stroke-{}", color_class(&v)),
            "font-size" => if looks_like_length(&v) && !v.starts_with("var(") { format!("text-{}", arb(&v)) } else { format!("text-[length:{}", arb(&v).trim_start_matches('[')) },
            "font-weight" => find(WEIGHTS, &v).map(|w| format!("font-{w}")).unwrap_or_else(|| format!("font-{}", arb(&v))),
            "font-family" => find(FONTS, &v).map(|f| format!("font-{f}")).unwrap_or_else(|| format!("font-{}", arb(&v))),
            "line-height" => find(LEADING, &v).map(|l| format!("leading-{l}")).unwrap_or_else(|| length_class("leading", &v, false)),
            "letter-spacing" => find(TRACKING, &v).map(|t| format!("tracking-{t}")).unwrap_or_else(|| format!("tracking-{}", arb(&v))),
            "border-radius" => find(RADII, &v).map(|r| with_key("rounded", r)).unwrap_or_else(|| format!("rounded-{}", arb(&v))),
            "box-shadow" => find(SHADOWS, &v).map(|s| with_key("shadow", s)).unwrap_or_else(|| format!("shadow-{}", arb(&v))),
            "border-width" => match v.as_str() {
                "1px" => "border".into(),
                "0px" | "0" => "border-0".into(),
                _ => v.strip_suffix("px").filter(|n| n.chars().all(|c| c.is_ascii_digit())).map(|n| format!("border-{n}")).unwrap_or_else(|| format!("border-{}", arb(&v))),
            },
            "opacity" => v.parse::<f64>().ok().filter(|o| ((o * 100.0).round() - o * 100.0).abs() < 1e-6).map(|o| format!("opacity-{}", (o * 100.0).round())).unwrap_or_else(|| format!("opacity-{}", arb(&v))),
            "z-index" => v.parse::<i64>().map(|z| if z < 0 { format!("-z-{}", -z) } else { format!("z-{z}") }).unwrap_or_else(|_| format!("z-{}", arb(&v))),
            "filter" if v.starts_with("blur(") && v.ends_with(')') && !v[5..].contains(' ') => {
                let inner = &v[5..v.len() - 1];
                find(BLURS, inner).map(|b| with_key("blur", b)).unwrap_or_else(|| format!("blur-{}", arb(inner)))
            }
            "backdrop-filter" if v.starts_with("blur(") && v.ends_with(')') && !v[5..].contains(' ') => {
                let inner = &v[5..v.len() - 1];
                find(BLURS, inner).map(|b| with_key("backdrop-blur", b)).unwrap_or_else(|| format!("backdrop-blur-{}", arb(inner)))
            }
            _ => format!("[{k}:{}]", arb(&v).trim_start_matches('[').trim_end_matches(']')),
        };
        out.push(class);
    }
    out.join(" ")
}

