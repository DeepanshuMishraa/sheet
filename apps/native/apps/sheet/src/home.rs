//! The design browser: every file as a tile with a drawn thumbnail, plus search and archive.

use std::collections::HashMap;
use std::rc::Rc;

use rune::{Cx, El, ScrollSpec, col, el, row};
use sheet_db::{DesignSummary, Listing};

use crate::widgets::Felt;
use crate::App;
use crate::menu::{Anchor, Item, Menu};
use crate::theme::{Theme, ty};
use crate::theme::mo;
use crate::widgets::{card, chip_shell, chrome_glass, empty, icon_button, label, primary, primary_icon, theme_toggle, vibrant};

/// A file's thumbnail, drawn once into an image: one element per tile instead of the
/// design's thousands, so the file list commits, lays out and scrolls cheaply.
pub enum Preview {
    /// The page draws nothing.
    Empty,
    Image(rune::Pixels),
}

/// A built thumbnail and what it shows: the file's revision and the image generation it was
/// drawn with (images decode after the first draw, which then draws again).
pub struct Thumb {
    pub revision: i64,
    pub images: u64,
    /// `None` for a file that could not be read or drawn.
    pub preview: Option<Rc<Preview>>,
}

/// The thumbnail box in a tile, in points, and its margin around the page.
const THUMB: (f32, f32) = (384.0, 248.0);
const THUMB_PAD: f32 = 12.0;
/// The file list's widest measure and its side margin inside the card.
const MAX_W: f32 = 1240.0;
const PAD_X: f32 = 40.0;
/// The sidebar's width, and the space between and around the islands.
const SIDEBAR_W: f32 = 220.0;
const GUTTER: f32 = 10.0;

pub struct Home {
    pub listing: Listing,
    pub designs: Vec<DesignSummary>,
    /// Thumbnails by design id.
    pub previews: HashMap<String, Thumb>,
    pub error: Option<String>,
    pub images: sheet_render::Images,
    pub player: sheet_shaders::Player,
}

impl Home {
    pub fn new(images: sheet_render::Images, player: sheet_shaders::Player) -> Home {
        Home { listing: Listing::Active, designs: Vec::new(), previews: HashMap::new(), error: None, images, player }
    }

    /// Lists the files again and drops previews that are out of date. The previews themselves
    /// are built by [`Home::build_previews`] a few per frame, so the window shows at once.
    pub fn refresh(&mut self, db: &sheet_db::Db) {
        match db.list(self.listing) {
            Ok(list) => {
                self.designs = list;
                self.error = None;
            }
            Err(e) => self.error = Some(e.to_string()),
        }
        // Keep both listings' thumbnails until their design changes or is permanently deleted.
        if !self.previews.is_empty() && let Ok(revisions) = db.design_revisions() {
            self.previews.retain(|id, thumb| revisions.get(id) == Some(&thumb.revision));
        }
    }

    /// Whether some listed file has no thumbnail, or one drawn before images it shows arrived.
    pub fn previews_pending(&self) -> bool {
        let generation = self.images.generation();
        self.designs.iter().any(|d| self.previews.get(&d.id).is_none_or(|t| t.revision != d.revision || t.images != generation))
    }

    /// Draws missing (then image-stale) thumbnails, newest first, for about `budget` of wall
    /// time (at least one). Returns whether any was drawn; a stale one stays up until its
    /// replacement is ready, and a file that can't be read shows an empty tile.
    pub fn build_previews(&mut self, db: &sheet_db::Db, budget: std::time::Duration) -> bool {
        let start = std::time::Instant::now();
        let generation = self.images.generation();
        let mut todo: Vec<(bool, String, i64)> = self
            .designs
            .iter()
            .filter_map(|d| match self.previews.get(&d.id) {
                Some(t) if t.revision == d.revision => (t.images != generation).then(|| (true, d.id.clone(), d.revision)),
                _ => Some((false, d.id.clone(), d.revision)),
            })
            .collect();
        // Missing ones first; `sort_by_key` is stable, so newest first within each group.
        todo.sort_by_key(|(stale, ..)| *stale);
        let mut built = false;
        for (_, id, revision) in todo {
            if built && start.elapsed() > budget {
                break;
            }
            let preview = db.get(&id).ok().and_then(|rec| {
                let (styled, layout) = sheet_render::lay_out(&rec.document, &None, &self.images);
                match sheet_render::thumbnail(Rc::new(rec.document), styled, layout, THUMB, THUMB_PAD, 2.0, &self.images) {
                    Ok(Some(px)) => Some(Rc::new(Preview::Image(px))),
                    Ok(None) => Some(Rc::new(Preview::Empty)),
                    Err(e) => {
                        eprintln!("[sheet] the thumbnail of design {id} could not be drawn ({e}); its tile stays empty");
                        None
                    }
                }
            });
            self.previews.insert(id, Thumb { revision, images: generation, preview });
            built = true;
        }
        built
    }

    /// Thumbnails are images; the file list runs no live shaders, so the player stops.
    pub fn sync_shaders(&mut self) {
        self.player.set_jobs(Vec::new());
    }
}

fn ago(ms: i64) -> String {
    let secs = ((sheet_db::now_ms() - ms) / 1000).max(0);
    match secs {
        0..=59 => "Just now".into(),
        60..=3599 => format!("{}m ago", secs / 60),
        3600..=86_399 => format!("{}h ago", secs / 3600),
        _ => format!("{}d ago", secs / 86_400),
    }
}

fn preview(t: &Theme, p: &Preview) -> El {
    match p {
        Preview::Empty => el().w_full().h_full().center().child(label("Empty", ty::XS, t.muted_fg)),
        Preview::Image(px) => el().w_full().h_full().pixels(px),
    }
}

fn file_menu(anchor: Anchor, id: String, archived: bool) -> Menu {
    let menu = Menu::new(anchor, move |s: &mut App, action, _| s.file_action(&id, action));
    if archived {
        menu.item(Item::new("restore", "Restore").icon("history")).separator().item(Item::new("delete", "Delete forever").icon("trash").destructive())
    } else {
        menu.item(Item::new("open", "Open").icon("file"))
            .item(Item::new("duplicate", "Duplicate").icon("copy"))
            .separator()
            .item(Item::new("archive", "Archive").icon("archive"))
            .item(Item::new("delete-confirm", "Delete…").icon("trash").destructive())
    }
}

impl App {
    fn file_action(&mut self, id: &str, action: &str) {
        match action {
            "open" => self.open(id),
            "duplicate" => self.duplicate(id),
            "archive" => self.archive(id),
            "restore" => self.restore(id),
            "delete" => self.delete_forever(id),
            "delete-confirm" => {
                let name = match &self.screen {
                    crate::Screen::Home(h) => h.designs.iter().find(|d| d.id == id).map(|d| d.name.clone()),
                    crate::Screen::Editor(_) => None,
                };
                self.confirm_delete = Some((id.to_owned(), name.unwrap_or_else(|| "this design".into())));
            }
            _ => {}
        }
    }

    fn open_file_menu(&mut self, id: String, archived: bool, anchor: Anchor) {
        self.open_menu(file_menu(anchor, id, archived));
    }
}

/// One file: its thumbnail in a rounded frame that fills its grid column, then its name and
/// when it changed. The menu button shows on hover (or focus) and stays while its menu is
/// open; a tile's frame darkens its edge under the pointer instead of filling behind it.
fn tile(t: &Theme, d: &DesignSummary, p: Option<&Rc<Preview>>, archived: bool, menu_key: Option<&str>, order: usize) -> El {
    let id_open = d.id.clone();
    let id_menu = d.id.clone();
    let id_more = d.id.clone();
    let more_key = format!("more/{}", d.id);
    let thumb = match p {
        Some(p) => preview(t, p),
        None => el().w_full().h_full(),
    };
    let menu_open = menu_key == Some(more_key.as_str());
    let more = el().key(more_key.clone()).size(24.0, 24.0).radius(7.0).center().hover(t.hover).focusable(true).felt().press_scale(mo::PRESS).motion(mo::HOVER)
        .fill(if menu_open { t.hover } else { rune::Color::TRANSPARENT })
        .group_opacity(if menu_open { 1.0 } else { 0.0 }, 1.0)
        .label("More")
        .help("More")
        .child(crate::icons::icon("more", 15.0, t.muted_fg))
        .on_press(move |s: &mut App| s.open_file_menu(id_more.clone(), archived, Anchor::Key(more_key.clone())));
    let (edge, edge_hover) = if t.dark { (rune::Color::WHITE.alpha(0.07), rune::Color::WHITE.alpha(0.18)) } else { (rune::Color::BLACK.alpha(0.07), rune::Color::BLACK.alpha(0.16)) };
    col()
        .key(format!("tile/{}", d.id))
        .w_full()
        .min_w(0.0)
        .gap(10.0)
        .hover_group_pointer()
        .focusable(true)
        .label(d.name.clone())
        .felt().press_scale(0.985)
        .motion(mo::HOVER)
        .transition(rune::Transition::offset(0.0, 6.0).combined(rune::Transition::opacity()))
        .transition_motion(mo::ENTER, mo::EXIT)
        .enter_delay(order.min(12) as f32 * 0.025)
        .on_press(move |s: &mut App| {
            if !archived {
                s.open(&id_open);
            }
        })
        .on_secondary_press(move |s: &mut App, p: rune::PointerPress, _tx: &mut rune::Tx| s.open_file_menu(id_menu.clone(), archived, p.into()))
        .child(
            el().w_full().aspect_ratio(THUMB.0 / THUMB.1).radius(12.0).continuous_corners().clip_rounded(12.0).fill(t.canvas)
                .border(1.0, edge).hover_border(edge_hover).motion(mo::HOVER)
                .child(thumb),
        )
        .child(
            row().w_full().pl(2.0).gap(6.0).items_center()
                .child(col().grow(1.0).min_w(0.0).gap(1.0)
                    .child(label(d.name.clone(), ty::MEDIUM, t.ink).truncate())
                    .child(label(format!("{} · {} layers", ago(d.updated_at), d.node_count), ty::XS, t.muted_fg).truncate()))
                .child(more),
        )
}

pub fn view(s: &App, home: &Home, cx: &mut Cx<App>) -> El {
    let t = &s.theme(cx);
    s.view_theme.set(*t);
    let leading = cx.chrome_insets().leading;
    let shown: Vec<&DesignSummary> = home.designs.iter().collect();
    let archived = home.listing == Listing::Archived;

    // Search opens the ⌘K palette: a glass capsule in the titlebar.
    let search = chrome_glass(t, row().key("search").w(SEARCH_W).h(30.0).pl(10.0).pr(6.0).radius(10.0).continuous_corners().items_center().gap(8.0))
        .hover(t.hover).focusable(true).felt().motion(mo::HOVER).label("Search files")
        .child(crate::icons::icon("search", 14.0, t.muted_fg))
        .child(label("Search files", ty::SM, t.muted_fg).grow(1.0))
        .child(crate::widgets::kbd(t, "⌘K"))
        .on_press_tx(|s: &mut App, tx: &mut rune::Tx| s.open_palette(tx));
    let sidebar = sidebar(t, archived, shown.len());
    // Left, centre and right groups share the bar's width in thirds, so search sits at the
    // window's true centre whatever the sides hold.
    let tools = chrome_glass(t, row().h(32.0).px(2.0).gap(0.0).radius(10.0).continuous_corners().items_center())
        .child(theme_toggle(t, "theme"))
        .child(icon_button(t, "settings", "settings", "Settings  ⌘,").on_press(|s: &mut App| s.open_settings()));
    // Search sits on the window's centre line (not the centre of what the traffic lights
    // leave), with the tabs and the actions either side of it.
    const SEARCH_W: f32 = 340.0;
    // Beside the traffic lights, as Finder and Mail place theirs: hides or shows the sidebar.
    let open = s.home_sidebar_open;
    let sidebar_toggle = icon_button(t, "home/sidebar", "sidebar", if open { "Hide sidebar" } else { "Show sidebar" })
        .continuous_corners()
        .on_press(|s: &mut App| s.home_sidebar_open = !s.home_sidebar_open);
    let sidebar_toggle = if open { chrome_glass(t, sidebar_toggle) } else { sidebar_toggle };
    let (window_w, _) = cx.window_size();
    let bar = row().w_full().h(52.0).pl(leading.max(12.0) + 14.0).pr(12.0).items_center().gap(10.0).window_drag()
        .child(search.absolute(((window_w - SEARCH_W) / 2.0).round(), 11.0))
        .child(row().grow(1.0).min_w(0.0).items_center().gap(8.0).child(sidebar_toggle).children((!open).then(|| icon_button(t, "home/new", "plus", "New design").continuous_corners().on_press(|s: &mut App| s.create()))).child(crate::tabs::strip(t, s)))
        .child(el().w(SEARCH_W + 20.0))
        .child(row().grow(1.0).min_w(0.0).gap(8.0).items_center().justify_end().child(tools));

    let menu_key = match s.menu.as_ref().map(|m| &m.anchor) {
        Some(Anchor::Key(k)) => Some(k.as_str()),
        _ => None,
    };
    // As many columns as fit at 220 points or more; they share the width, so the grid's
    // right edge lines up with the header's.
    const GAP: f32 = 24.0;
    let side_w = if s.home_sidebar_open { SIDEBAR_W + GUTTER } else { 0.0 };
    let content_w = (window_w - side_w - 2.0 * GUTTER).min(MAX_W) - 2.0 * PAD_X;
    let columns = (((content_w + GAP) / (220.0 + GAP)).floor() as usize).clamp(1, 6);
    let mut grid = col().w_full().grid_columns(&vec![rune::GridTrack::new(0.0, 1.0); columns]).gap(GAP).animated_changes();
    for (order, d) in shown.iter().enumerate() {
        grid = grid.child(tile(t, d, home.previews.get(&d.id).and_then(|t| t.preview.as_ref()), archived, menu_key, order));
    }
    let body = if shown.is_empty() {
        if archived {
            empty(t, "Nothing archived", "Files you archive wait here until you restore them or delete them for good.", None)
        } else {
            empty(t, "Design with your agent, or by hand", "Start a design here, or connect an agent in Settings › Agents and ask it to make one.", Some(primary(t, "new-empty", "New design").on_press(|s: &mut App| s.create())))
        }
    } else {
        grid
    };

    let mut main = col().w_full().max_w(MAX_W).px(PAD_X).pt(36.0).pb(56.0).self_center();
    if let Some(err) = &home.error {
        main = main.child(row().w_full().mb(16.0).px(12.0).py(8.0).radius(8.0).fill(t.destructive.alpha(0.1))
            .child(label(format!("Your files could not be listed: {err} Nothing was changed."), ty::SM, t.destructive)));
    }
    let count = match shown.len() {
        1 => "1 design".to_owned(),
        n => format!("{n} designs"),
    };
    main = main
        .child(col().w_full().gap(4.0).pb(24.0)
            .child(label(if archived { "Archived" } else { "Recent" }, ty::HEADING, t.ink))
            .child(label(count, ty::SM, t.muted_fg)))
        .child(body);

    // The sidebar sits straight on the window's vibrancy, beside the solid card of files.
    let content = card(t, col().grow(1.0).min_w(0.0).h_full().min_h(0.0)).child(col().key("home/scroll").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(main));
    let mut root = col().w_full().h_full().child(bar).child(row().w_full().grow(1.0).min_h(0.0).px(GUTTER).pb(GUTTER).gap(GUTTER).children(s.home_sidebar_open.then_some(sidebar)).child(content));
    if let Some((id, name)) = &s.confirm_delete {
        root = root.child(confirm_delete(t, id, name));
    }
    vibrant(t, root)
}

/// The file browser's sidebar, flat on the vibrancy: the one action that starts work, then the
/// two listings as rows. The row on screen sits on a glass chip.
fn sidebar(t: &Theme, archived: bool, count: usize) -> El {
    let row_for = |key: &str, glyph: &'static str, name: &str, on: bool, listing: Listing| {
        let item = row().key(key.to_owned()).w_full().h(30.0).px(10.0).gap(10.0).radius(9.0).continuous_corners().items_center().focusable(true).label(name.to_owned());
        let item = if on { chip_shell(t, item) } else { item.hover(t.hover).felt().press_scale(mo::PRESS).motion(mo::HOVER) };
        item.child(crate::icons::icon(glyph, 15.0, if on { t.ink } else { t.muted_fg }))
            .child(label(name.to_owned(), if on { ty::MEDIUM } else { ty::SM }, if on { t.ink } else { t.muted_fg }).grow(1.0))
            .child(if on { label(format!("{count}"), ty::MONO_XS, t.muted_fg) } else { el() })
            .on_press(move |s: &mut App| {
                if !on {
                    s.show_listing(listing);
                }
            })
    };
    let new = primary_icon(t, "new", "plus", "New design").w_full().on_press(|s: &mut App| s.create());
    col().w(SIDEBAR_W).h_full().px(6.0).pt(4.0).gap(2.0)
        .child(new)
        .child(label("Library", ty::LABEL, t.muted_fg).px(10.0).pt(18.0).pb(6.0))
        .child(row_for("home/recent", "history", "Recent", !archived, Listing::Active))
        .child(row_for("home/archived", "archive", "Archived", archived, Listing::Archived))
}

/// Delete's confirmation: it cannot be undone, so it says so and asks once.
fn confirm_delete(t: &Theme, id: &str, name: &str) -> El {
    let id = id.to_owned();
    let panel = col().w(380.0).padding(20.0).gap(10.0)
        .child(row().gap(10.0).items_center()
            .child(el().size(32.0, 32.0).radius(9.0).center().fill(t.destructive.alpha(0.12)).child(crate::icons::icon("trash", 16.0, t.destructive)))
            .child(label(format!("Delete \u{201c}{name}\u{201d}?"), ty::MEDIUM, t.ink).truncate().grow(1.0).min_w(0.0)))
        .child(label("The design, its branches, commits and comments are removed from this Mac for good. This cannot be undone. Archive it instead to keep a way back.", ty::SM, t.muted_fg).wrap().w_full())
        .child(row().w_full().gap(6.0).pt(6.0)
            .child(el().grow(1.0))
            .child(crate::widgets::ghost(t, "delete/cancel", "Cancel").on_press(|s: &mut App| s.confirm_delete = None))
            .child(row().key("delete/confirm").h(28.0).px(12.0).radius(8.0).items_center().fill(t.destructive).hover(rune::Color::WHITE.alpha(0.1)).focusable(true).felt().press_scale(mo::PRESS).motion(mo::HOVER)
                .child(label("Delete", ty::MEDIUM, rune::Color::WHITE))
                .on_press(move |s: &mut App| s.delete_design(&id))));
    crate::widgets::modal(t, "delete", panel, |s: &mut App| s.confirm_delete = None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switching_listings_keeps_thumbnails_until_a_design_changes() {
        let Ok(db) = sheet_db::Db::in_memory() else { panic!("db") };
        let (Ok(a), Ok(b)) = (db.create("A"), db.create("B")) else { panic!("create") };
        assert!(db.set_archived(&b.id, true).is_ok());
        let mut home = Home::new(sheet_render::Images::default(), sheet_shaders::Player::spawn());
        home.refresh(&db);
        for d in [&a, &b] {
            let Ok(rec) = db.get(&d.id) else { panic!("get") };
            home.previews.insert(d.id.clone(), Thumb { revision: rec.summary.revision, images: home.images.generation(), preview: None });
        }
        home.listing = Listing::Archived;
        home.refresh(&db);
        assert!(!home.previews_pending());
        home.listing = Listing::Active;
        home.refresh(&db);
        assert!(!home.previews_pending());
        let Ok(rec) = db.get(&a.id) else { panic!("get") };
        assert!(db.save(&a.id, &rec.document, rec.summary.revision).is_ok());
        assert!(db.delete(&b.id).is_ok());
        home.refresh(&db);
        assert!(home.previews_pending());
        assert!(home.previews.is_empty());
    }
}
