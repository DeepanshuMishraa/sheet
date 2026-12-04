//! The ⌘K palette: a floating search over every design, with New design and Settings beside
//! them. Arrows move, Return opens, Escape or a press outside closes.

use rune::{Color, El, Key, KeyEvent, ScrollSpec, TextEdit, Transition, Tx, col, el, row, text_input};
use sheet_db::{DesignSummary, Listing};

use crate::widgets::Felt;
use crate::App;
use crate::icons::icon;
use crate::theme::{Theme, mo, ty};
use crate::widgets::{kbd, label, solid_sheet};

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
                crate::widgets::tick(tx);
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
    // The highlight is a glossy accent slab, ink turned to the accent's foreground.
    let (ink, soft) = if on { (t.accent_fg, t.accent_fg.alpha(0.75)) } else { (t.ink, t.muted_fg) };
    let tile = el().size(28.0, 28.0).radius(8.0).continuous_corners().center()
        .fill(if on { Color::WHITE.alpha(0.2) } else { t.field })
        .child(icon(glyph, 15.0, if on { t.accent_fg } else { t.muted_fg }));
    let base = row().key(format!("palette/hit/{n}")).w_full().h(44.0).px(8.0).gap(12.0).radius(12.0).continuous_corners().items_center().focusable(true).felt();
    // One highlight slab for the whole list: it springs from row to row (matched by key), so
    // arrowing through results glides instead of blinking.
    let base = if on {
        let slab = el().key("palette/highlight").matched("palette/highlight").matched_in_place().matched_motion(rune::Spring::new(0.26, 0.06))
            .absolute(0.0, 0.0).w_full().h_full().radius(12.0).continuous_corners();
        base.child(crate::theme::gloss(t, t.accent, slab))
    } else {
        base.hover(t.hover).motion(mo::HOVER)
    };
    let mut r = base
        .child(tile)
        .child(label(title, ty::MEDIUM, ink).truncate().grow(1.0).min_w(0.0))
        .on_press_tx(move |s: &mut App, tx: &mut Tx| s.palette_pick(pick.clone(), tx));
    if !meta.is_empty() {
        r = r.child(label(meta, ty::XS, soft).pr(4.0));
    }
    r
}

pub fn view(t: &Theme, p: &Palette) -> El {
    let input = text_input(&p.query, rune::TextStyle { size: 18.0, weight: 450.0, ..ty::MEDIUM })
        .key("palette/input")
        .w_full()
        .color(t.ink)
        .placeholder("Search designs and actions", t.muted_fg)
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
    let mut list = col().w_full().gap(2.0).px(8.0).pb(8.0);
    let designs = hits.iter().filter(|h| matches!(h, Hit::Design { .. })).count();
    let caption = |s: &'static str| label(s, ty::LABEL, t.muted_fg).px(10.0).pt(8.0).pb(4.0);
    if designs > 0 {
        list = list.child(caption(if p.query.text.trim().is_empty() { "Recent" } else { "Designs" }));
    }
    for (n, h) in hits.iter().enumerate() {
        if n == designs {
            list = list.child(caption("Actions"));
        }
        list = list.child(hit_row(t, h, n, n == at));
    }
    if hits.is_empty() {
        list = list.child(label(format!("Nothing is named like \u{201c}{}\u{201d}.", p.query.text.trim()), ty::SM, t.muted_fg).px(10.0).py(16.0));
    }
    let hint = |k: &'static str, s: &'static str| row().gap(6.0).items_center().child(kbd(t, k)).child(label(s, ty::XS, t.muted_fg));
    let panel = solid_sheet(t, col().key("palette").w(620.0).clip_rounded(22.0), 22.0)
        .child(row().w_full().h(60.0).px(20.0).gap(12.0).items_center()
            .child(icon("search", 18.0, t.muted_fg))
            .child(el().grow(1.0).min_w(0.0).child(input))
            .child(kbd(t, "esc")))
        .child(el().w_full().h(1.0).px(20.0).child(el().w_full().h(1.0).fill(t.line.alpha(0.6))))
        .child(col().key("palette/list").w_full().max_h(400.0).scroll(ScrollSpec::default()).child(list))
        .child(row().w_full().h(36.0).px(20.0).gap(16.0).items_center()
            .child(hint("↑↓", "Move"))
            .child(hint("↩", "Open"))
            .child(el().grow(1.0))
            .child(label(format!("{} designs", p.designs.len()), ty::XS, t.muted_fg)))
        .animated_changes()
        .transition(Transition::scale(0.97).combined(Transition::opacity()))
        .transition_motion(mo::MENU_IN, mo::MENU_OUT)
        .enter_in_instant()
        .on_press(|_: &mut App| {});
    // Spotlight sits in the upper third, not the middle: the list grows down from the field.
    el().key("palette/backdrop").absolute(0.0, 0.0).w_full().h_full()
        .child(col().w_full().h_full().items_center().pt(120.0).child(panel))
        .fill(Color::BLACK.alpha(if t.dark { 0.3 } else { 0.1 }))
        .animated_changes()
        .transition(Transition::opacity())
        .transition_motion(mo::FADE_IN, mo::FADE_OUT)
        .on_press(|s: &mut App| s.palette = None)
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
