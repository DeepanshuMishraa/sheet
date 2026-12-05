//! The titlebar's tab strip: Files, then one tab per open design. The tab on screen is raised;
//! the others wait behind it with their history, camera and selection. Double-click the raised
//! tab to rename its design; ⌘W closes it.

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
            .w_full()
            .color(t.ink)
            .on_edit(|s: &mut App| s.editor_edit(|e| Some(e.name_edit.get_or_insert_with(|| rune::TextEdit::new("")))))
            .on_submit(|s: &mut App, _tx| s.with_editor(|e, db| e.rename(db))),
        "design-name",
    ).h(24.0))
}

/// Files, then the open designs in strip order.
pub fn strip(t: &Theme, app: &App) -> El {
    let home_on = app.editor().is_none();
    let home = tab_shell(t, "tab/home".into(), home_on).px(9.0)
        .help("All files")
        .child(icon("folder", 14.0, if home_on { t.ink } else { t.muted_fg }))
        .on_press(|s: &mut App| {
            if s.editor().is_some() {
                s.go_home();
            }
        });
    // On the file browser with nothing open, there is nowhere to switch to: no strip.
    if home_on && app.tab_order.is_empty() {
        return el();
    }
    let mut strip = row().key("tabs").gap(4.0).items_center().shrink().min_w(0.0).child(home);
    for id in &app.tab_order {
        let active = app.editor().filter(|e| &e.design.id == id);
        let name = active.or_else(|| app.background.iter().map(|b| b.as_ref()).find(|e| &e.design.id == id)).map(|e| e.design.name.clone());
        let Some(name) = name else { continue };
        strip = strip.child(design_tab(t, app, id, &name, active.is_some()));
    }
    strip
}
