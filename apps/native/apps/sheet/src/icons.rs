//! Kubai Icons (MIT, `icons/kubai/LICENSE`): the two-tone set for the app's icons and the line
//! set for the small marks it lacks (chevrons, plus, close, back). Each SVG is drawn in one ink;
//! the two-tone light layer keeps its 40% opacity, so an icon reads black on light and white on
//! dark with its second tone between.

use std::cell::RefCell;
use std::collections::HashMap;

use rune::{Color, El, Icon};

macro_rules! svgs {
    ($($name:literal => $path:literal),* $(,)?) => {
        fn source(name: &str) -> Option<&'static str> {
            match name {
                $($name => Some(include_str!(concat!("../icons/kubai/", $path))),)*
                _ => None,
            }
        }
    };
}

svgs! {
    "undo" => "duotone/undo.svg",
    "redo" => "duotone/redo.svg",
    "settings" => "duotone/settings.svg",
    "sun" => "duotone/sun.svg",
    "moon" => "duotone/moon.svg",
    "search" => "duotone/search.svg",
    "send" => "duotone/send.svg",
    "type" => "duotone/type.svg",
    "shapes" => "duotone/shapes.svg",
    "image" => "duotone/image.svg",
    "toggle" => "duotone/toggle.svg",
    "hash" => "duotone/hash.svg",
    "app-window" => "duotone/app-window.svg",
    "component" => "duotone/component.svg",
    "trash" => "duotone/trash.svg",
    "pointer" => "duotone/mouse-pointer-click.svg",
    "maximize" => "duotone/maximize.svg",
    "layers" => "duotone/layers.svg",
    "images" => "duotone/images.svg",
    "sparkles" => "duotone/sparkles.svg",
    "folder" => "duotone/folder.svg",
    // Drawn for Sheet in the set's two-tone style; Kubai has no house.
    "home" => "duotone/home.svg",
    "play" => "duotone/play.svg",
    "stop" => "duotone/stop.svg",
    "archive" => "duotone/archive.svg",
    "file" => "duotone/file.svg",
    "comment" => "duotone/message-square.svg",
    "history" => "duotone/history.svg",
    "download" => "duotone/download.svg",
    "sliders" => "duotone/sliders.svg",
    "branch" => "duotone/git-branch.svg",
    "copy" => "duotone/copy.svg",
    "appearance" => "duotone/appearance.svg",
    "bot" => "duotone/bot.svg",
    "keyboard" => "duotone/keyboard.svg",
    "info" => "duotone/info.svg",
    "zoom-in" => "duotone/zoom-in.svg",
    "zoom-out" => "duotone/zoom-out.svg",
    "more" => "duotone/more-horizontal.svg",
    "pencil" => "duotone/pencil.svg",
    "eye" => "duotone/eye.svg",
    "link" => "duotone/link.svg",
    "sidebar" => "duotone/sidebar.svg",
    "panel-right" => "duotone/panel-right.svg",
    "pen-tool" => "duotone/pen-tool.svg",
    "square" => "line/square.svg",
    "rotate" => "line/rotate-cw.svg",
    "arrow-down" => "line/arrow-down.svg",
    "arrow-right" => "line/arrow-right.svg",
    "align-l" => "line/align-start-vertical.svg",
    "align-ch" => "line/align-center-vertical.svg",
    "align-r" => "line/align-end-vertical.svg",
    "align-t" => "line/align-start-horizontal.svg",
    "align-cv" => "line/align-center-horizontal.svg",
    "align-b" => "line/align-end-horizontal.svg",
    "text-left" => "line/align-left.svg",
    "text-center" => "line/align-center.svg",
    "text-right" => "line/align-right.svg",
    "droplet" => "line/droplet.svg",
    "eye-off" => "line/eye-off.svg",
    "corners" => "line/scan.svg",
    "hand" => "line/hand.svg",
    "minus" => "line/minus.svg",
    "check" => "line/check.svg",
    "chevron-down" => "line/chevron-down.svg",
    "chevron-right" => "line/chevron-right.svg",
    "plus" => "line/plus.svg",
    "back" => "line/arrow-left.svg",
    "close" => "line/x.svg",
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
