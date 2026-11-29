//! Small interface pieces in Sheet's look: buttons, fields, section headers.

use rune::{Color, El, TextEdit, TextStyle, el, row, text, text_input};

use crate::App;
use crate::theme::{Theme, ty};

pub fn label(s: impl Into<String>, style: TextStyle, c: Color) -> El {
    text(s).font(style).color(c)
}

/// A quiet button: text on transparent, a tint on hover.
pub fn ghost(t: &Theme, key: &str, s: impl Into<String>) -> El {
    row()
        .key(key.to_owned())
        .h(28.0)
        .px(10.0)
        .radius(8.0)
        .items_center()
        .hover(t.hover)
        .press(t.hover)
        .focusable(true)
        .child(label(s, ty::SM, t.muted_fg))
}

/// The filled button: ink on light, light on dark (Mono accent).
pub fn primary(t: &Theme, key: &str, s: impl Into<String>) -> El {
    row()
        .key(key.to_owned())
        .h(30.0)
        .px(12.0)
        .radius(8.0)
        .items_center()
        .fill(t.accent)
        .hover(t.accent_fg.alpha(0.08))
        .press(t.accent_fg.alpha(0.14))
        .focusable(true)
        .child(label(s, ty::MEDIUM, t.accent_fg))
}

/// A square icon-only button with a tooltip.
pub fn icon_button(t: &Theme, key: &str, icon: &'static str, help: &str) -> El {
    el()
        .key(key.to_owned())
        .size(28.0, 28.0)
        .radius(8.0)
        .center()
        .hover(t.hover)
        .press(t.hover)
        .focusable(true)
        .help(help.to_owned())
        .child(crate::icons::icon(icon, 18.0, t.ink))
}

/// A quiet button with an icon before its text.
pub fn ghost_icon(t: &Theme, key: &str, icon: &'static str, s: impl Into<String>) -> El {
    row()
        .key(key.to_owned())
        .h(28.0)
        .pl(8.0)
        .pr(10.0)
        .gap(6.0)
        .radius(8.0)
        .items_center()
        .hover(t.hover)
        .press(t.hover)
        .focusable(true)
        .child(crate::icons::icon(icon, 16.0, t.ink))
        .child(label(s, ty::SM, t.muted_fg))
}

/// A small square tool button; `on` marks the active tool.
pub fn tool(t: &Theme, key: &str, icon: &'static str, on: bool) -> El {
    el()
        .key(key.to_owned())
        .size(28.0, 28.0)
        .radius(8.0)
        .center()
        .fill(if on { t.accent } else { Color::TRANSPARENT })
        .hover(if on { t.accent } else { t.hover })
        .focusable(true)
        .child(crate::icons::icon(icon, 18.0, if on { t.accent_fg } else { t.ink }))
}

/// A text field in a well, as the inspector's inputs look.
pub fn field(
    t: &Theme,
    key: &str,
    edit: &TextEdit,
    style: TextStyle,
    bind: impl for<'a> Fn(&'a mut App) -> &'a mut TextEdit + 'static,
) -> El {
    field_input(t, text_input(edit, style).key(key.to_owned()).w_full().color(t.ink).on_edit(bind), key)
}

/// The well around an input built by the caller (to add `on_submit` and the like).
pub fn field_input(t: &Theme, input: El, key: &str) -> El {
    row()
        .key(format!("{key}/well"))
        .h(26.0)
        .w_full()
        .px(8.0)
        .radius(6.0)
        .items_center()
        .fill(t.surface_2)
        .border(1.0, t.input.alpha(0.6))
        .child(input)
}

pub fn chevron(open: bool, c: Color) -> El {
    crate::icons::icon(if open { "chevron-down" } else { "chevron-right" }, 12.0, c)
}
