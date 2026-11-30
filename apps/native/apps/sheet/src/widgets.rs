//! Sheet's interface pieces: buttons, fields, segmented controls, panels, dialogs and toasts.
//! Every pressable piece scales to 0.97 under the pointer and eases its hover fill; nothing
//! here animates on a keyboard action.

use rune::{Color, El, Spring, TextEdit, TextStyle, Transition, Tx, col, el, row, text, text_input};

use crate::App;
use crate::icons::icon;
use crate::theme::{Theme, elevation, mo, ty};

pub fn label(s: impl Into<String>, style: TextStyle, c: Color) -> El {
    text(s).font(style).color(c)
}

fn pressable(t: &Theme, e: El) -> El {
    e.hover(t.hover).press(t.hover).focusable(true).press_scale(mo::PRESS).motion(mo::HOVER)
}

/// A quiet button: text on transparent, a tint on hover.
pub fn ghost(t: &Theme, key: &str, s: impl Into<String>) -> El {
    pressable(t, row().key(key.to_owned()).h(28.0).px(10.0).radius(8.0).items_center()).child(label(s, ty::SM, t.muted_fg))
}

/// The filled button: the accent, ink on top.
pub fn primary(t: &Theme, key: &str, s: impl Into<String>) -> El {
    row()
        .key(key.to_owned())
        .h(28.0)
        .px(12.0)
        .radius(8.0)
        .items_center()
        .justify_center()
        .fill(t.accent)
        .hover(t.accent_fg.alpha(0.1))
        .press(t.accent_fg.alpha(0.16))
        .focusable(true)
        .press_scale(mo::PRESS)
        .motion(mo::HOVER)
        .child(label(s, ty::MEDIUM, t.accent_fg))
}

/// A bordered button for the second choice beside a primary one.
pub fn secondary(t: &Theme, key: &str, s: impl Into<String>) -> El {
    pressable(t, row().key(key.to_owned()).h(28.0).px(12.0).radius(8.0).items_center().justify_center().fill(t.surface_2).border(1.0, t.line))
        .child(label(s, ty::MEDIUM, t.ink))
}

/// A square icon-only button with a tooltip.
pub fn icon_button(t: &Theme, key: &str, name: &'static str, help: &str) -> El {
    pressable(t, el().key(key.to_owned()).size(28.0, 28.0).radius(8.0).center()).help(help.to_owned()).child(icon(name, 16.0, t.ink))
}

/// A tool in the floating toolbar; `on` marks the active one.
pub fn tool(t: &Theme, key: &str, name: &'static str, on: bool) -> El {
    el()
        .key(key.to_owned())
        .size(32.0, 32.0)
        .radius(8.0)
        .center()
        .fill(if on { t.accent } else { Color::TRANSPARENT })
        .hover(if on { t.accent } else { t.hover })
        .focusable(true)
        .press_scale(0.94)
        .motion(mo::HOVER)
        .help_above()
        .child(icon(name, 18.0, if on { t.accent_fg } else { t.ink }))
}

/// A text field in a well.
pub fn field(t: &Theme, key: &str, edit: &TextEdit, style: TextStyle, bind: impl for<'a> Fn(&'a mut App) -> &'a mut TextEdit + 'static) -> El {
    field_input(t, text_input(edit, style).key(key.to_owned()).w_full().color(t.ink).on_edit(bind), key)
}

/// The well around an input built by the caller (to add `on_submit` and the like).
pub fn field_input(t: &Theme, input: El, key: &str) -> El {
    row().key(format!("{key}/well")).h(28.0).w_full().px(8.0).radius(6.0).items_center().fill(t.well).border(1.0, t.line).child(input)
}

pub fn chevron(open: bool, c: Color) -> El {
    icon(if open { "chevron-down" } else { "chevron-right" }, 12.0, c)
}

/// A section's title, with an optional control at its right.
pub fn section(t: &Theme, title: &str, trailing: Option<El>) -> El {
    let mut r = row().w_full().h(28.0).items_center().child(label(title, ty::LABEL, t.muted_fg).grow(1.0));
    if let Some(e) = trailing {
        r = r.child(e);
    }
    r
}

/// A key as a keycap.
pub fn kbd(t: &Theme, keys: &str) -> El {
    row().h(20.0).px(6.0).radius(6.0).items_center().fill(t.well).border(1.0, t.line).child(label(keys, ty::MONO_XS, t.muted_fg))
}

/// One option of a segmented control.
pub struct Seg {
    pub id: &'static str,
    pub icon: Option<&'static str>,
    pub label: String,
    pub help: Option<String>,
}

/// A segmented control: a recessed track, and the chosen option on a raised, lit pill that
/// slides between options. `pick` runs with the pressed option's id.
pub fn segmented(t: &Theme, key: &str, segs: Vec<Seg>, chosen: &str, pick: impl Fn(&mut App, &'static str, &mut Tx) + Clone + 'static) -> El {
    // The group is one raised slab in its own tone (no outline): lit along its top, a soft
    // drop below. The chosen option rises further on its pill.
    let (slab, lit, drop) = if t.dark {
        (rune::color::hex("#2b2b2b").unwrap_or(t.surface_2), Color::WHITE.alpha(0.06), Color::BLACK.alpha(0.45))
    } else {
        (rune::color::hex("#e6e6e3").unwrap_or(t.secondary), Color::WHITE.alpha(0.8), Color::BLACK.alpha(0.06))
    };
    let mut bar = row().key(key.to_owned()).w_full().h(34.0).padding(3.0).gap(2.0).radius(11.0).fill(slab)
        .box_shadow(rune::Shadow { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, color: lit, inset: true })
        .box_shadow(rune::Shadow { x: 0.0, y: 1.0, blur: 3.0, spread: 0.0, color: drop, inset: false })
        .animated_changes();
    let pill_id = format!("{key}/pill");
    for s in segs {
        let on = s.id == chosen;
        let id = s.id;
        let pick = pick.clone();
        // Each option is at least as wide as its label (and icon) plus breathing room; spare
        // width is shared out, so text never crowds its neighbours.
        let text_w = if s.label.is_empty() { 0.0 } else { rune::text::measure(&s.label, &[], ty::SM, None).0 };
        let natural = text_w + if s.icon.is_some() { 15.0 } else { 0.0 } + if s.icon.is_some() && text_w > 0.0 { 6.0 } else { 0.0 } + 16.0;
        let mut cell = el().grow(1.0).min_w(natural).h_full().radius(8.0).center().focusable(true).press_scale(mo::PRESS).on_press_tx(move |a: &mut App, tx: &mut Tx| pick(a, id, tx));
        if on {
            // The raised pill: lit from above (a lighter top, a bright inner edge), an edge
            // ring, a tight contact shadow and a soft drop. It slides to the next choice.
            let [highlight, contact, _] = elevation(t);
            let (top, bottom) = if t.dark { (t.surface_2.mix(Color::WHITE, 0.07), t.surface_2) } else { (Color::WHITE, t.surface_2) };
            cell = cell.child(
                el().key(pill_id.clone()).matched(pill_id.clone()).matched_in_place().matched_motion(rune::Spring::new(0.28, 0.0))
                    .absolute(0.0, 0.0).w_full().h_full().radius(8.0).fill(bottom).gradient(top, bottom)
                    .box_shadow(highlight)
                    .box_shadow(contact)
                    .box_shadow(rune::Shadow { x: 0.0, y: 3.0, blur: 8.0, spread: -2.0, color: t.shadow.alpha(if t.dark { 0.9 } else { 0.5 }), inset: false }),
            );
        } else {
            cell = cell.hover(t.hover).motion(mo::HOVER);
        }
        let ink = if on { t.ink } else { t.muted_fg };
        let mut inner = row().gap(6.0).items_center();
        if let Some(i) = s.icon {
            inner = inner.child(icon(i, 15.0, ink));
        }
        if !s.label.is_empty() {
            inner = inner.child(label(s.label, ty::SM, ink));
        }
        if let Some(h) = s.help {
            cell = cell.help(h);
        }
        bar = bar.child(cell.child(inner));
    }
    bar
}

/// A screen over the window's vibrancy (macOS); solid elsewhere. The native material replaces
/// an element's own fill, so the Settings › Vibrancy tint is a layer of its own between the
/// material and `e`. It is always there (transparent at full vibrancy) so the tree keeps
/// its shape when the slider moves.
pub fn vibrant(t: &Theme, e: El) -> El {
    if cfg!(target_os = "macos") {
        let tint = el().absolute(0.0, 0.0).w_full().h_full().fill(t.background.alpha(1.0 - t.glass));
        el().w_full().h_full().fill(t.vibrancy).system_material(rune::SystemMaterial::Sidebar).child(tint).child(e)
    } else {
        e.fill(t.background)
    }
}

/// The light/dark switch beside Settings: shows where a press goes.
pub fn theme_toggle(t: &Theme, key: &str) -> El {
    let dark = t.dark;
    let (glyph, help) = if dark { ("sun", "Light appearance") } else { ("moon", "Dark appearance") };
    icon_button(t, key, glyph, help).on_press_tx(move |s: &mut App, tx: &mut Tx| s.toggle_theme(dark, tx))
}

/// The raised card content sits in: rounded, edged, a soft shadow.
pub fn card(t: &Theme, e: El) -> El {
    e.fill(t.card)
        .radius(12.0)
        .clip_rounded(12.0)
        .box_shadow(rune::Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 1.0, color: t.edge, inset: false })
        .box_shadow(rune::Shadow { x: 0.0, y: 2.0, blur: 8.0, spread: -2.0, color: t.shadow, inset: false })
}

/// Floating chrome (toolbars, toasts, dialogs): the float colour, an edge, a lit top edge and
/// a two-layer lift.
pub fn floating(t: &Theme, e: El) -> El {
    let [highlight, contact, ambient] = elevation(t);
    e.fill(t.float)
        .box_shadow(rune::Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 1.0, color: t.edge, inset: false })
        .box_shadow(highlight)
        .box_shadow(contact)
        .box_shadow(ambient)
}

/// A dialog over a dimmed window. The backdrop and the dialog fade together, once, and the
/// layout lands at once: nothing slides or grows into place. A press on the backdrop runs
/// `dismiss`.
pub fn modal(t: &Theme, key: &str, panel: El, dismiss: impl Fn(&mut App) + 'static) -> El {
    el().key(format!("{key}/backdrop")).absolute(0.0, 0.0).w_full().h_full().fill(Color::BLACK.alpha(if t.dark { 0.45 } else { 0.25 })).center()
        .motion(Spring::NONE)
        .animated_changes()
        .transition(Transition::opacity())
        .transition_motion(mo::FADE_IN, mo::FADE_OUT)
        .on_press(dismiss)
        .child(floating(t, panel.key(key.to_owned()).radius(12.0).clip_rounded(12.0)).on_press(|_: &mut App| {}))
}

/// What a notice reports, which sets its mark and tint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notice {
    /// Something the person asked for happened ("Copied…", "Saved…").
    Success,
    /// Neither: a hint or a state.
    Info,
    /// Something was refused or failed; the message says what to do.
    Error,
}

impl Notice {
    /// The kind a status line reads as, from its wording: refusals and failures first (a
    /// message that says what went wrong is never shown as a success), then completions,
    /// else a plain note.
    pub fn of(message: &str) -> Notice {
        if message.starts_with("Committed “") {
            return Notice::Success;
        }
        let m = format!(" {} ", message.to_ascii_lowercase());
        let failed = [
            " not ", "n't ", "cannot", "could not", "unable", "failed", "error", "refused", "invalid", "no such", "missing", "must ", "nothing was",
            "left as it was", "too many", "limit", "already", "no hand-off", "is not a", "kept as typed", "only ", " instead",
        ];
        let done = ["copied", "saved", "created", "committed", "applied", "added", "exported", "renamed", "restored", "inserted", "uploaded", "deleted", "moved"];
        if failed.iter().any(|w| m.contains(w)) {
            Notice::Error
        } else if done.iter().any(|w| m.contains(w)) {
            Notice::Success
        } else {
            Notice::Info
        }
    }
}

/// A notice that rises from the bottom of the canvas: a raised card sized to its message
/// (one line when it fits, wrapping up to 420 points), a tinted mark, and a dismiss button
/// that stays beside the text, never across the canvas.
pub fn toast(t: &Theme, key: &str, message: &str, notice: Notice, close: impl Fn(&mut App) + 'static) -> El {
    let (mark, tint) = match notice {
        Notice::Success => ("check", t.success),
        Notice::Info => ("info", t.ink),
        Notice::Error => ("info", t.destructive),
    };
    let [highlight, contact, ambient] = elevation(t);
    // The mark: a lit, tinted tile with an inner edge, like a key cap.
    let badge = el().size(28.0, 28.0).radius(8.0).center().fill(tint.alpha(if t.dark { 0.20 } else { 0.11 }))
        .box_shadow(rune::Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 1.0, color: tint.alpha(if t.dark { 0.32 } else { 0.22 }), inset: true })
        .box_shadow(rune::Shadow { x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, color: Color::WHITE.alpha(if t.dark { 0.10 } else { 0.6 }), inset: true })
        .child(icon(mark, 15.0, tint));
    let close = pressable(t, el().size(26.0, 26.0).radius(7.0).center())
        .key(format!("{key}/close"))
        .label("Dismiss")
        .help("Dismiss")
        .child(icon("close", 11.0, t.muted_fg))
        .on_press(close);
    // An error carries a hairline of its tint around the card, so it reads at a glance.
    let ring = match notice {
        Notice::Error => tint.alpha(if t.dark { 0.38 } else { 0.24 }),
        _ => t.edge,
    };
    row().key(key.to_owned())
        .max_w(520.0)
        .min_w(0.0)
        .pl(10.0).pr(6.0).py(8.0).gap(10.0)
        .radius(14.0)
        .items_center()
        .fill(t.float)
        .box_shadow(rune::Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 1.0, color: ring, inset: false })
        .box_shadow(highlight)
        .box_shadow(contact)
        .box_shadow(ambient)
        // A deeper cast below than the other floating chrome: the toast sits above it.
        .box_shadow(rune::Shadow { x: 0.0, y: 12.0, blur: 28.0, spread: -8.0, color: Color::BLACK.alpha(if t.dark { 0.55 } else { 0.18 }), inset: false })
        .animated_changes()
        .transition(Transition::offset(0.0, 10.0).combined(Transition::scale(0.96)).combined(Transition::opacity()))
        .transition_motion(mo::ENTER, mo::EXIT)
        .child(badge)
        .child(label(message.to_owned(), ty::SM, t.ink).wrap().max_w(420.0).min_w(0.0).shrink().py(3.0))
        .child(close)
}

/// Where a slider drag is: still moving, or let go (with whether it was cancelled).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slide {
    Moving,
    Done { cancelled: bool },
}

/// A slider: a rounded track whose part before the knob is lighter, and a white rounded
/// knob. `value` is 0 to 1; `change` runs with the new value on every move and once on
/// release, so a caller can preview live and save once. A press on the track jumps there.
pub fn slider(t: &Theme, key: &str, value: f32, change: impl Fn(&mut App, f32, Slide, &mut Tx) + 'static) -> El {
    const H: f32 = 22.0;
    const KNOB: f32 = 22.0;
    let v = if value.is_finite() { value.clamp(0.0, 1.0) } else { 0.0 };
    let (track, filled) = if t.dark { (Color::WHITE.alpha(0.08), Color::WHITE.alpha(0.16)) } else { (Color::BLACK.alpha(0.07), Color::BLACK.alpha(0.13)) };
    let knob = el().size(KNOB, H).radius(7.0).fill(Color::WHITE)
        .box_shadow(rune::Shadow { x: 0.0, y: 1.0, blur: 3.0, spread: 0.0, color: Color::BLACK.alpha(0.25), inset: false })
        .box_shadow(rune::Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 0.5, color: Color::BLACK.alpha(0.12), inset: false });
    // The filled part and the rest share the room beside the knob in proportion, so the knob
    // sits at `value` whatever width the track lays out at.
    row().key(key.to_owned()).w_full().min_w(0.0).h(H).radius(7.0).fill(track).clip_rounded(7.0).items_center().focusable(true).label("Slider")
        .child(el().h_full().grow(v).min_w(0.0).fill(filled))
        .child(knob)
        .child(el().h_full().grow(1.0 - v).min_w(0.0))
        .on_drag(move |s: &mut App, d: &mut rune::Drag, tx: &mut Tx| {
            let span = (d.w - KNOB).max(1.0);
            let at = ((d.x - KNOB / 2.0) / span).clamp(0.0, 1.0);
            let phase = match d.phase {
                rune::Phase::Up => Slide::Done { cancelled: d.cancelled() },
                _ => Slide::Moving,
            };
            change(s, at, phase, tx);
        })
}

/// A thin rule between groups.
pub fn divider(t: &Theme) -> El {
    el().w_full().h(1.0).fill(t.line)
}

/// A vertical rule between toolbar groups.
pub fn vdivider(t: &Theme) -> El {
    el().w(1.0).h(20.0).fill(t.line)
}

/// An empty state: a title, a hint, and an optional action.
pub fn empty(t: &Theme, title: &str, hint: &str, action: Option<El>) -> El {
    let mut c = col().w_full().items_center().gap(6.0).py(40.0).px(16.0)
        .child(label(title, ty::MEDIUM, t.ink))
        .child(label(hint, ty::SM, t.muted_fg).wrap().align(rune::Align::Center).max_w(320.0));
    if let Some(a) = action {
        c = c.child(el().h(8.0)).child(a);
    }
    c
}
