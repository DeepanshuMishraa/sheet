//! The ⌘K palette: a floating search over every design, with New design and Settings beside
//! them. Arrows move, Return opens, Escape or a press outside closes.

use rune::{Color, El, Key, KeyEvent, ScrollSpec, TextEdit, Transition, Tx, col, el, row, text_input};
use sheet_db::{DesignSummary, Listing};

use crate::App;
use crate::icons::icon;
use crate::theme::{Theme, mo, ty};
use crate::widgets::{floating, kbd, label};

pub struct Palette {
    pub query: TextEdit,
    /// The highlighted row.
    pub at: usize,
    /// Every active design, newest first, as listed when the palette opened.
    pub designs: Vec<DesignSummary>,
}

/// One row the palette offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Hit {
    Design { id: String, name: String, updated_at: i64, layers: usize },
    New,
    Settings,
}

impl Palette {
    /// The rows for the query: designs whose name holds every typed word, then the actions
    /// whose names match (both when nothing is typed).
    pub fn hits(&self) -> Vec<Hit> {
        let q = self.query.text.trim().to_lowercase();
        let words: Vec<&str> = q.split_whitespace().collect();
        let matches = |name: &str| {
            let n = name.to_lowercase();
            words.iter().all(|w| n.contains(w))
        };
        let mut out: Vec<Hit> = self
            .designs
            .iter()
            .filter(|d| matches(&d.name))
            .take(50)
            .map(|d| Hit::Design { id: d.id.clone(), name: d.name.clone(), updated_at: d.updated_at, layers: d.node_count })
            .collect();
        if words.is_empty() || matches("new design") {
            out.push(Hit::New);
        }
        if words.is_empty() || matches("settings") {
            out.push(Hit::Settings);
        }
        out
    }
}

impl App {
    /// Opens the palette over whatever is on screen, with the field focused.
    pub fn open_palette(&mut self, tx: &mut Tx) {
        self.menu = None;
        let designs = match &self.db {
            Ok(db) => db.list(Listing::Active).unwrap_or_default(),
            Err(_) => Vec::new(),
        };
        self.palette = Some(Palette { query: TextEdit::new(""), at: 0, designs });
        tx.focus("palette/input", false);
    }

    fn palette_pick(&mut self, hit: Hit, tx: &mut Tx) {
        self.palette = None;
        match hit {
            Hit::Design { id, .. } => self.open(&id),
            Hit::New => self.create(),
            Hit::Settings => self.open_settings(),
        }
        let _ = tx;
    }

    /// Arrows, Return and Escape while the palette's field has focus.
    fn palette_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let Some(p) = self.palette.as_mut() else { return false };
        let n = p.hits().len();
        match ev.key {
            Key::Down | Key::Up if n > 0 => {
                p.at = if ev.key == Key::Down { (p.at + 1) % n } else { (p.at + n - 1) % n };
                // The list follows the highlight.
                tx.scroll_into_view_in("palette/list", format!("palette/hit/{}", p.at));
                true
            }
            Key::Down | Key::Up => true,
            Key::Enter => {
                if let Some(hit) = p.hits().get(p.at).cloned() {
                    self.palette_pick(hit, tx);
                }
                true
            }
            Key::Escape => {
                self.palette = None;
                true
            }
            _ => false,
        }
    }
}

fn hit_row(t: &Theme, hit: &Hit, n: usize, on: bool) -> El {
    let (glyph, title, meta): (&'static str, String, String) = match hit {
        Hit::Design { name, updated_at, layers, .. } => ("file", name.clone(), format!("{} · {layers} layers", crate::panels::ago(*updated_at))),
        Hit::New => ("plus", "New design".into(), String::new()),
        Hit::Settings => ("settings", "Settings".into(), "⌘,".into()),
    };
    let pick = hit.clone();
    let mut r = row().key(format!("palette/hit/{n}")).w_full().h(40.0).px(10.0).gap(10.0).radius(8.0).items_center()
        .fill(if on { t.hover } else { Color::TRANSPARENT })
        .hover(t.hover).focusable(true).motion(mo::HOVER)
        .child(el().size(26.0, 26.0).radius(7.0).center().fill(if on { t.surface } else { t.well }).border(1.0, t.line).child(icon(glyph, 14.0, if on { t.ink } else { t.muted_fg })))
        .child(label(title, ty::MEDIUM, t.ink).truncate().grow(1.0).min_w(0.0))
        .on_press_tx(move |s: &mut App, tx: &mut Tx| s.palette_pick(pick.clone(), tx));
    if !meta.is_empty() {
        r = r.child(label(meta, ty::XS, t.muted_fg));
    }
    if on {
        r = r.child(icon("arrow-right", 13.0, t.muted_fg));
    }
    r
}

pub fn view(t: &Theme, p: &Palette) -> El {
    let input = text_input(&p.query, rune::TextStyle { size: 15.0, ..ty::MEDIUM })
        .key("palette/input")
        .w_full()
        .color(t.ink)
        .placeholder("Search designs…", t.muted_fg)
        .label("Search designs")
        .on_edit(|s: &mut App| match s.palette.as_mut() {
            Some(p) => &mut p.query,
            None => &mut s.scratch,
        })
        // A new query starts at the top.
        .on_input_change(|s: &mut App, _tx: &mut Tx| {
            if let Some(p) = s.palette.as_mut() {
                p.at = 0;
            }
        })
        .on_input_key(|s: &mut App, ev: &KeyEvent, tx: &mut Tx| s.palette_key(ev, tx));
    let hits = p.hits();
    let at = p.at.min(hits.len().saturating_sub(1));
    let mut list = col().w_full().gap(1.0).padding(6.0);
    let designs = hits.iter().filter(|h| matches!(h, Hit::Design { .. })).count();
    if designs > 0 {
        list = list.child(label(if p.query.text.trim().is_empty() { "Recent" } else { "Designs" }, ty::XS, t.muted_fg).px(10.0).pt(4.0).pb(4.0));
    }
    for (n, h) in hits.iter().enumerate() {
        if n == designs && designs > 0 {
            list = list.child(el().w_full().py(4.0).px(4.0).child(el().w_full().h(1.0).fill(t.line)));
        }
        list = list.child(hit_row(t, h, n, n == at));
    }
    if hits.is_empty() {
        list = list.child(label(format!("Nothing is named like \u{201c}{}\u{201d}.", p.query.text.trim()), ty::SM, t.muted_fg).px(10.0).py(14.0));
    }
    let panel = floating(t, col().key("palette").w(560.0).radius(14.0).clip_rounded(14.0))
        .child(row().w_full().h(52.0).px(16.0).gap(10.0).items_center().border_sides([0.0, 0.0, 1.0, 0.0], t.line)
            .child(icon("search", 16.0, t.muted_fg))
            .child(el().grow(1.0).min_w(0.0).child(input))
            .child(kbd(t, "esc")))
        .child(col().key("palette/list").w_full().max_h(380.0).scroll(ScrollSpec::default()).child(list))
        .child(row().w_full().h(34.0).px(14.0).gap(14.0).items_center().fill(t.well.alpha(0.5)).border_sides([1.0, 0.0, 0.0, 0.0], t.line)
            .child(row().gap(6.0).items_center().child(kbd(t, "↑↓")).child(label("Move", ty::XS, t.muted_fg)))
            .child(row().gap(6.0).items_center().child(kbd(t, "↩")).child(label("Open", ty::XS, t.muted_fg))))
        .animated_changes()
        .transition(Transition::scale(0.98).combined(Transition::opacity()))
        .transition_motion(mo::MENU_IN, mo::MENU_OUT)
        .enter_in_instant()
        .on_press(|_: &mut App| {});
    el().key("palette/backdrop").absolute(0.0, 0.0).w_full().h_full().center()
        .fill(Color::BLACK.alpha(if t.dark { 0.35 } else { 0.14 }))
        .animated_changes()
        .transition(Transition::opacity())
        .transition_motion(mo::FADE_IN, mo::FADE_OUT)
        .on_press(|s: &mut App| s.palette = None)
        .child(panel)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn design(id: &str, name: &str) -> DesignSummary {
        DesignSummary { id: id.into(), name: name.into(), revision: 0, archived_at: None, created_at: 0, updated_at: 0, node_count: 0 }
    }

    #[test]
    fn hits_match_every_word_and_keep_actions_last() {
        let p = Palette { query: TextEdit::new(""), at: 0, designs: vec![design("a", "Landing page"), design("b", "Pricing card")] };
        assert_eq!(p.hits().len(), 4, "everything with no query");
        let p = Palette { query: TextEdit::new("card pri"), ..p };
        assert_eq!(p.hits(), vec![Hit::Design { id: "b".into(), name: "Pricing card".into(), updated_at: 0, layers: 0 }]);
        let p = Palette { query: TextEdit::new("new"), ..p };
        assert_eq!(p.hits(), vec![Hit::New]);
    }
}
