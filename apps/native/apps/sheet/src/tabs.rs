//! The titlebar's tab strip: one tab per open design, scrolling sideways when they outgrow the
//! bar. The tab on screen is raised; the others wait behind it with their history, camera and
//! selection. Double-click the raised tab to rename its design; ⌘W closes it. ⌃⇥ and ⌃⇧⇥ (or
//! ⌘⇧] and ⌘⇧[) step through the tabs, and ⌘1 to ⌘9 jump to one. The titlebar's Home button
//! goes back to the files.

use rune::{El, el, row, text_input};

use crate::widgets::Felt;
use crate::App;
use crate::icons::icon;
use crate::theme::{Theme, elevation, mo, ty};
use crate::widgets::{field_input, label};

/// The raised look of the tab on screen.
fn raised(t: &Theme, e: El) -> El {
    let [highlight, contact, _] = elevation(t);
    e.fill(t.float)
        .box_shadow(rune::Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 1.0, color: t.edge, inset: false })
        .box_shadow(highlight)
        .box_shadow(contact)
}

fn tab_shell(t: &Theme, key: String, on: bool) -> El {
    let e = row().key(key).h(30.0).gap(6.0).radius(8.0).items_center().focusable(true).felt().press_scale(mo::PRESS).motion(mo::HOVER);
    if on { raised(t, e) } else { e.hover(t.hover) }
}

/// One design's tab: its name, and a close button.
fn design_tab(t: &Theme, app: &App, id: &str, name: &str, on: bool) -> El {
    let open_id = id.to_owned();
    let close_id = id.to_owned();
    let name_el = match app.editor().filter(|_| on).and_then(|e| e.name_edit.as_ref()) {
        Some(edit) => el_name_field(t, edit),
        None => label(name.to_owned(), ty::SM, if on { t.ink } else { t.muted_fg }).truncate().shrink().min_w(0.0),
    };
    let close = row().key(format!("tab/close/{id}")).size(18.0, 18.0).radius(5.0).center().hover(t.hover).focusable(true).felt().label("Close tab")
        .child(icon("close", 10.0, if on { t.muted_fg } else { t.muted_fg.alpha(0.55) }))
        .on_press(move |s: &mut App| s.close_tab(&close_id));
    tab_shell(t, format!("tab/{id}"), on).pl(10.0).pr(5.0).min_w(72.0).max_w(196.0).shrink()
        .help(if on { "Double-click to rename".to_owned() } else { name.to_owned() })
        .child(icon("file", 13.0, if on { t.ink } else { t.muted_fg }))
        .child(name_el)
        .child(el().grow(1.0))
        .child(close)
        .on_press(move |s: &mut App| s.open(&open_id))
        .on_double_press(move |s: &mut App| {
            if let Some(e) = s.editor_mut() {
                e.name_edit = Some(rune::TextEdit::new(e.design.name.clone()));
            }
        })
}

fn el_name_field(t: &Theme, edit: &rune::TextEdit) -> El {
    el().w(140.0).child(field_input(
        t,
        text_input(edit, ty::SM)
            .key("design-name")
            .label("Design name")
            .w_full()
            .color(t.ink)
            .on_edit(|s: &mut App| s.editor_edit(|e| Some(e.name_edit.get_or_insert_with(|| rune::TextEdit::new("")))))
            .on_submit(|s: &mut App, _tx| s.with_editor(|e, db| e.rename(db))),
        "design-name",
    ).h(24.0))
}

/// The open designs in strip order, in a row that scrolls sideways once they outgrow the bar.
pub fn strip(t: &Theme, app: &App) -> El {
    let mut strip = row().key("tabs").gap(4.0).py(2.0).items_center().animated_changes();
    for id in &app.tab_order {
        let active = app.editor().filter(|e| &e.design.id == id);
        let name = active.or_else(|| app.background.iter().map(|b| b.as_ref()).find(|e| &e.design.id == id)).map(|e| e.design.name.clone());
        let Some(name) = name else { continue };
        strip = strip.child(design_tab(t, app, id, &name, active.is_some())
            .transition(rune::Transition::scale(0.94).combined(rune::Transition::opacity()))
            .transition_motion(mo::ENTER, mo::EXIT));
    }
    el().key("tabs/scroll").grow(1.0).min_w(0.0)
        .scroll_x().scroll_x_wheel(true).scroll_edge_fade(16.0).scroll_margin(16.0)
        .child(strip)
}

/// Where a step of `step` tabs from `at` lands among `len` tabs, wrapping at the ends. From the
/// file browser (`at` is `None`) a step forward lands on the first tab and back on the last.
fn step_from(len: usize, at: Option<usize>, step: isize) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let len = len as isize;
    let next = match at {
        Some(at) => at as isize + step,
        None if step > 0 => step - 1,
        None => len + step,
    };
    Some(next.rem_euclid(len) as usize)
}

/// Scrolls the strip to the tab on screen, once the next frame has built it.
pub fn reveal_active(app: &App, tx: &mut rune::Tx) {
    if let Some(e) = app.editor() {
        tx.scroll_into_view_in("tabs/scroll", format!("tab/{}", e.design.id));
    }
}

impl App {
    /// Shows the tab `step` places along the strip (⌃⇥, ⌃⇧⇥, ⌘⇧] and ⌘⇧[).
    pub fn step_tab(&mut self, step: isize) -> bool {
        let at = self.editor().and_then(|e| self.tab_order.iter().position(|t| *t == e.design.id));
        let Some(next) = step_from(self.tab_order.len(), at, step) else { return false };
        let id = self.tab_order[next].clone();
        self.open(&id);
        true
    }

    /// Shows tab `n` (⌘1 to ⌘8, counting from 1); ⌘9 shows the last, as browsers do.
    pub fn show_tab(&mut self, n: usize) -> bool {
        let at = if n == 9 { self.tab_order.len().checked_sub(1) } else { n.checked_sub(1) };
        let Some(id) = at.and_then(|k| self.tab_order.get(k)).cloned() else { return false };
        self.open(&id);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::step_from;
    use crate::{App, view};

    #[test]
    fn stepping_wraps_at_both_ends_and_enters_from_the_file_browser() {
        assert_eq!(step_from(3, Some(0), 1), Some(1));
        assert_eq!(step_from(3, Some(2), 1), Some(0));
        assert_eq!(step_from(3, Some(0), -1), Some(2));
        assert_eq!(step_from(3, None, 1), Some(0));
        assert_eq!(step_from(3, None, -1), Some(2));
        assert_eq!(step_from(0, None, 1), None);
    }

    #[test]
    fn vertical_mouse_wheel_scrolls_overflowing_tabs() {
        let mut app = App::init_at(":memory:".into(), true);
        for _ in 0..16 {
            app.create();
        }
        app.go_home();
        let first = format!("tab/{}", app.tab_order[0]);
        let mut rt = rune::Runtime::new(app, view, (960.0, 620.0), rune::Env::default());
        rt.frame(0.0);
        let (x, y) = rt.find(&first).expect("first tab");

        rt.wheel_event(rune::WheelEvent::new(0.0, -24.0).at(x, y).notch(true));
        for frame in 1..=30 {
            rt.frame(f64::from(frame) / 60.0);
        }
        let (after, _) = rt.find(&first).expect("partly visible first tab");
        assert!(after < x - 12.0, "wheel should move the tab left, from {x} to {after}");
    }
}
