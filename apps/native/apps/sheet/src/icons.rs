//! Sheet's own icons (`icons/sheet/<name>.svg`), drawn on a 16pt grid in one tone: solid glyphs
//! with knocked-out details (masks) for objects, 1.5pt round strokes for marks and arrows. Each
//! SVG paints `currentColor`, replaced with the ink at load, so one file serves both themes.

use std::cell::RefCell;
use std::collections::HashMap;

use rune::{Color, El, Icon};

macro_rules! svgs {
    ($($name:literal),* $(,)?) => {
        fn source(name: &str) -> Option<&'static str> {
            match name {
                $($name => Some(include_str!(concat!("../icons/sheet/", $name, ".svg"))),)*
                _ => None,
            }
        }
    };
}

svgs! {
    "undo",
    "redo",
    "settings",
    "sun",
    "moon",
    "search",
    "send",
    "type",
    "shapes",
    "image",
    "toggle",
    "hash",
    "app-window",
    "component",
    "trash",
    "pointer",
    "maximize",
    "layers",
    "images",
    "sparkles",
    "folder",
    "home",
    "play",
    "stop",
    "archive",
    "file",
    "comment",
    "history",
    "download",
    "sliders",
    "branch",
    "copy",
    "appearance",
    "bot",
    "keyboard",
    "info",
    "zoom-in",
    "zoom-out",
    "more",
    "pencil",
    "eye",
    "link",
    "sidebar",
    "panel-right",
    "pen-tool",
    "square",
    "rotate",
    "reset",
    "arrow-down",
    "arrow-right",
    "align-l",
    "align-ch",
    "align-r",
    "align-t",
    "align-cv",
    "align-b",
    "text-left",
    "text-center",
    "text-right",
    "droplet",
    "eye-off",
    "corners",
    "hand",
    "minus",
    "check",
    "chevron-down",
    "chevron-right",
    "plus",
    "back",
    "close",
}

fn hex(c: Color) -> String {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", b(c.r), b(c.g), b(c.b))
}

thread_local! {
    /// One leaked `Icon` per name and ink: a handful of names times two themes.
    static TINTED: RefCell<HashMap<(&'static str, String), &'static Icon>> = RefCell::new(HashMap::new());
}

/// The icon `name` in `ink`, `size` points square. An unknown name draws an empty box of the
/// same size, so a typo shows as a gap rather than a crash.
pub fn icon(name: &'static str, size: f32, ink: Color) -> El {
    let Some(svg) = source(name) else { return rune::el().size(size, size) };
    let ink = hex(ink);
    let icon = TINTED.with(|cache| {
        *cache.borrow_mut().entry((name, ink.clone())).or_insert_with(|| {
            let body: &'static str = Box::leak(svg.replace("currentColor", &ink).into_boxed_str());
            Box::leak(Box::new(Icon::svg(name, body)))
        })
    });
    rune::icon(icon, size)
}

/// Figma's mark in its own colours.
pub fn figma_logo(size: f32) -> El {
    static FIGMA: Icon = Icon::svg("figma", include_str!("../icons/figma.svg"));
    rune::icon(&FIGMA, size)
}

pub fn agent_logo(agent: sheet_setup::Agent, size: f32, ink: Color) -> El {
    use sheet_setup::Agent;

    static CLAUDE_CODE: Icon = Icon::svg("claude-code", include_str!("../icons/agents/claude-code.svg"));
    static CODEX: Icon = Icon::svg("codex", include_str!("../icons/agents/codex.svg"));
    static CURSOR: Icon = Icon::svg("cursor", include_str!("../icons/agents/cursor.svg"));
    static VS_CODE: Icon = Icon::svg("vscode", include_str!("../icons/agents/vscode.svg"));
    static GITHUB_COPILOT: Icon = Icon::svg("github-copilot", include_str!("../icons/agents/github-copilot.svg"));
    static OPEN_CODE: Icon = Icon::svg("opencode", include_str!("../icons/agents/opencode.svg"));
    static ANTIGRAVITY: Icon = Icon::svg("antigravity", include_str!("../icons/agents/antigravity.svg"));

    let logo = match agent {
        Agent::ClaudeCode => &CLAUDE_CODE,
        Agent::Codex => &CODEX,
        Agent::Cursor => &CURSOR,
        Agent::VsCode => &VS_CODE,
        Agent::GithubCopilot => &GITHUB_COPILOT,
        Agent::OpenCode => &OPEN_CODE,
        Agent::Antigravity => &ANTIGRAVITY,
    };
    rune::icon(logo, size).color(ink)
}

/// An agent's logo on a glossy app-icon tile in its brand colours, as on the website's hero
/// (`apps/site/src/styles.css`, `.agent-tile`): a diagonal gradient, a lit top edge, a shaded
/// bottom, a hairline ring and a soft drop. `size` is the tile's side.
pub fn agent_tile(agent: sheet_setup::Agent, size: f32, dark: bool) -> El {
    use sheet_setup::Agent;

    let rgb = |s: &str| rune::color::hex(s).unwrap_or(Color::BLACK);
    let white = Color::WHITE;
    // (gradient top-left, bottom-right, mark ink)
    let (a, b, fg) = match agent {
        Agent::ClaudeCode => (rgb("#f0845f"), rgb("#c8502b"), white),
        Agent::Codex => (white, rgb("#d6d6d6"), rgb("#111111")),
        Agent::Cursor => (rgb("#3a3930"), rgb("#14130e"), rgb("#f2f1ea")),
        Agent::VsCode => (rgb("#3ba7f2"), rgb("#0a66b8"), white),
        Agent::GithubCopilot => (rgb("#3d434b"), rgb("#121519"), white),
        Agent::OpenCode => (rgb("#4a4a48"), rgb("#1a1a19"), rgb("#f4f4f2")),
        Agent::Antigravity => (white, rgb("#dfe3ea"), rgb("#111111")),
    };
    // Antigravity's mark is its colour arch; the rest are one-ink marks on the brand tile.
    let mark = if agent == Agent::Antigravity { agent_logo_color(agent, size * 0.56, fg) } else { agent_logo(agent, size * 0.54, fg) };
    let k = size / 28.0;
    rune::el().size(size, size).radius(size * 0.2857).continuous_corners().center()
        .fill(b).linear_gradient(160.0, [(0.0, a), (1.0, b)])
        .box_shadow(rune::Shadow { x: 0.0, y: k, blur: 0.0, spread: 0.0, color: white.alpha(0.45), inset: true })
        .box_shadow(rune::Shadow { x: 0.0, y: -2.0 * k, blur: 4.0 * k, spread: 0.0, color: Color::BLACK.alpha(0.18), inset: true })
        .box_shadow(rune::Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 1.0, color: Color::BLACK.alpha(if dark { 0.55 } else { 0.12 }), inset: false })
        .box_shadow(rune::Shadow { x: 0.0, y: 6.0 * k, blur: 14.0 * k, spread: -4.0 * k, color: Color::BLACK.alpha(if dark { 0.45 } else { 0.25 }), inset: false })
        .child(mark)
}

/// An agent's logo in its own brand colours where it has them (Claude Code, Codex, VS Code,
/// Antigravity). Cursor, GitHub Copilot and OpenCode are single-colour marks and draw in `ink`.
pub fn agent_logo_color(agent: sheet_setup::Agent, size: f32, ink: Color) -> El {
    use sheet_setup::Agent;

    static CLAUDE_CODE: Icon = Icon::svg("claude-code-color", include_str!("../icons/agents/color/claude-code.svg"));
    static CODEX: Icon = Icon::svg("codex-color", include_str!("../icons/agents/color/codex.svg"));
    static VS_CODE: Icon = Icon::svg("vscode-color", include_str!("../icons/agents/color/vscode.svg"));
    static ANTIGRAVITY: Icon = Icon::svg("antigravity-color", include_str!("../icons/agents/color/antigravity.svg"));

    let logo = match agent {
        Agent::ClaudeCode => &CLAUDE_CODE,
        Agent::Codex => &CODEX,
        Agent::VsCode => &VS_CODE,
        Agent::Antigravity => &ANTIGRAVITY,
        Agent::Cursor | Agent::GithubCopilot | Agent::OpenCode => return agent_logo(agent, size, ink),
    };
    // Codex's blossom fills only the middle of its box (its tile is dropped); match the others.
    let size = if agent == Agent::Codex { size * 1.3 } else { size };
    rune::icon(logo, size)
}
