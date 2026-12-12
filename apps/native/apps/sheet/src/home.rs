//! The design browser: one calm grid of designs, led by a blank canvas to start the next one.
//! A tile lifts toward the pointer; deleting is immediate and undoable for a few seconds.

mod previews;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use rune::{Color, Cx, El, ScrollSpec, Shadow, col, el, row};
use sheet_db::{DesignHead, Listing};

use crate::App;
use crate::menu::{Anchor, Item, Menu};
use crate::theme::{Theme, mo, ty};
use crate::widgets::{Felt, card, chip_shell, chrome_glass, icon_button, kbd, label, theme_toggle, vibrant};

/// A file's thumbnail, drawn once into an image: one element per tile instead of the
/// design's thousands, so the file list commits, lays out and scrolls cheaply.
pub enum Preview {
    /// The page draws nothing.
    Empty,
    Image(rune::Pixels),
}

/// A built thumbnail and what it shows: the file's revision, and while an image it shows was
/// still loading, the image generation it was drawn with (it draws again once one arrives).
pub struct Thumb {
    pub revision: i64,
    /// `None` once it shows every image it asks for (or they failed): images that arrive
    /// for other designs then leave it alone, and it is kept on disk between launches.
    awaiting: Option<(u64, sheet_render::Images)>,
    /// `None` for a file that could not be read or drawn.
    pub preview: Option<Rc<Preview>>,
}

impl Thumb {
    fn needs_redraw(&self) -> bool {
        self.awaiting.as_ref().is_some_and(|(seen, batch)| *seen != batch.generation())
    }
}

/// The most recent archive operation, while its shortcut to restore is visible.
pub struct PendingDelete {
    pub id: String,
    pub name: String,
    pub since: Instant,
}

/// How long an archived design can be brought back from its notice.
pub const UNDO_WINDOW: Duration = Duration::from_secs(6);

/// A design waiting on "Delete forever" to be confirmed: the dialog names it.
pub struct ConfirmDelete {
    pub id: String,
    pub name: String,
}

/// The thumbnail box in a tile, in points, and its margin around the page.
const THUMB: (f32, f32) = (384.0, 248.0);
const THUMB_PAD: f32 = 12.0;
/// The grid's widest measure and its side margin inside the card.
const MAX_W: f32 = 1240.0;
const PAD_X: f32 = 48.0;
const GUTTER: f32 = 10.0;
/// Space between tiles, and the narrowest a column gets.
const GAP: f32 = 28.0;
const MIN_COL: f32 = 220.0;
const RADIUS: f32 = 14.0;

pub struct Home {
    pub designs: Vec<DesignHead>,
    pub archived: bool,
    pub by_name: bool,
    pub list_view: bool,
    /// Thumbnails by design id.
    pub previews: HashMap<String, Thumb>,
    pub error: Option<String>,
    pub images: sheet_render::Images,
    pub player: sheet_shaders::Player,
    /// The tile under the pointer (`tile/<id>` or `home/new`), which lifts.
    pub hovered: Option<String>,
    pub pending_delete: Option<PendingDelete>,
    /// The design "Delete" is asking about, while its confirmation shows.
    pub confirm_delete: Option<ConfirmDelete>,
    /// Where thumbnails are kept between launches (`<design id>@<revision>.png`), so the file
    /// list shows without laying out and drawing every design again; `None` keeps none.
    pub thumbs: Option<PathBuf>,
    /// Row order and the viewport of a virtual grid. The New design tile is excluded.
    by_name_order: std::cell::OnceCell<Vec<usize>>,
    preview_range: std::ops::Range<usize>,
    grid_version: u64,
    loader: previews::Loader,
}

impl Home {
    pub fn new(images: sheet_render::Images, player: sheet_shaders::Player, thumbs: Option<PathBuf>) -> Home {
        Home { designs: Vec::new(), archived: false, by_name: false, list_view: false, previews: HashMap::new(), error: None, images, player, hovered: None, pending_delete: None, confirm_delete: None, thumbs, by_name_order: Default::default(), preview_range: 0..0, grid_version: 0, loader: Default::default() }
    }

    fn design_at(&self, i: usize) -> Option<&DesignHead> {
        let index = if self.by_name {
            *self.by_name_order.get_or_init(|| {
                let mut order: Vec<_> = (0..self.designs.len()).collect();
                order.sort_by_cached_key(|&i| self.designs[i].name.to_lowercase());
                order
            }).get(i)?
        } else { i };
        self.designs.get(index)
    }

    fn preview_designs(&self) -> impl Iterator<Item = &DesignHead> {
        let range = if self.archived || self.list_view {
            0..0
        } else if self.designs.len() <= VIRTUAL_FROM {
            0..self.designs.len()
        } else {
            self.preview_range.clone()
        };
        range.filter_map(|i| self.design_at(i))
    }

    /// Draw the visible rows and keep nearby pictures for scrolling back.
    /// Each decoded 2x thumbnail costs nearly 1.5 MiB, even on a cache hit.
    fn visible_rows(&mut self, rows: std::ops::Range<usize>, columns: usize) {
        let count = self.designs.len();
        let cell = |row: usize| (row * columns).saturating_sub(1).min(count);
        let range = cell(rows.start)..cell(rows.end);
        if self.preview_range != range {
            self.preview_range = range;
            self.viewport_changed();
        }
        let pad = rows.len().max(1);
        let nearby = cell(rows.start.saturating_sub(pad))..cell(rows.end + pad);
        if !self.previews.is_empty() {
            let keep: std::collections::HashSet<_> = nearby.filter_map(|i| self.design_at(i).map(|d| d.id.clone())).collect();
            self.previews.retain(|id, _| keep.contains(id));
        }
    }

    pub fn listing(&self) -> Listing {
        if self.archived { Listing::Archived } else { Listing::Active }
    }

    /// Lists the files again and drops previews that are out of date. The previews themselves
    /// are built by [`Home::build_previews`] after the window appears.
    pub fn refresh(&mut self, db: &sheet_db::Db) {
        match db.design_heads(self.listing()) {
            Ok(list) => self.replace_designs(db, list),
            Err(e) => self.error = Some(format!("Your designs could not be listed: {e}. Nothing was changed; reopen Sheet to try again.")),
        }
    }

    pub fn replace_designs(&mut self, db: &sheet_db::Db, designs: Vec<DesignHead>) {
        if self.designs != designs {
            self.viewport_changed();
        }
        self.designs = designs;
        self.by_name_order.take();
        self.grid_version = self.grid_version.wrapping_add(1);
        self.error = None;
        // Keep thumbnails until their design changes or is permanently deleted, so an undone
        // delete shows its tile again at once.
        if !self.previews.is_empty() && let Ok(revisions) = db.design_revisions() {
            self.previews.retain(|id, thumb| revisions.get(id) == Some(&thumb.revision));
        }
    }

    /// Archives design `id`: off the grid, recoverable with [`Home::undo_delete`] for
    /// [`UNDO_WINDOW`], and from the Archived view after that.
    pub fn archive(&mut self, db: &sheet_db::Db, id: &str) -> Result<(), sheet_db::DbError> {
        let name = self.designs.iter().find(|d| d.id == id).map_or_else(|| "Untitled".to_owned(), |d| d.name.clone());
        db.set_archived(id, true)?;
        self.pending_delete = Some(PendingDelete { id: id.to_owned(), name, since: Instant::now() });
        Ok(())
    }

    /// Deletes design `id` for good. The store hard-deletes only archived designs, so it is
    /// archived first (again, if it already was). Its archive notice, if showing, goes too.
    pub fn delete_forever(&mut self, db: &sheet_db::Db, id: &str) -> Result<(), sheet_db::DbError> {
        db.set_archived(id, true)?;
        db.delete(id)?;
        if self.pending_delete.as_ref().is_some_and(|p| p.id == id) {
            self.pending_delete = None;
        }
        self.previews.remove(id);
        if let Some(dir) = &self.thumbs {
            remove_thumbs(dir, id, None);
        }
        Ok(())
    }

    /// Brings the last deleted design back. Returns whether there was one.
    pub fn undo_delete(&mut self, db: &sheet_db::Db) -> Result<bool, sheet_db::DbError> {
        let Some(p) = self.pending_delete.take() else { return Ok(false) };
        if let Err(e) = db.set_archived(&p.id, false) {
            self.pending_delete = Some(p);
            return Err(e);
        }
        Ok(true)
    }

    /// Dismisses the undo notice after its timeout. The document stays in Archived.
    pub fn expire_undo(&mut self, now: Instant) -> bool {
        if self.pending_delete.as_ref().is_some_and(|p| now.duration_since(p.since) >= UNDO_WINDOW) {
            self.pending_delete = None;
            return true;
        }
        false
    }

    /// Whether some listed file has no thumbnail, or one drawn before images it shows arrived.
    pub fn previews_pending(&self) -> bool {
        self.preview_designs().any(|d| self.previews.get(&d.id).is_none_or(|t| t.revision != d.revision || t.needs_redraw()))
    }

    /// Whether some thumbnail was drawn while an image it shows was still decoding.
    pub fn previews_awaiting(&self) -> bool {
        self.preview_designs().any(|d| self.previews.get(&d.id).is_some_and(|t| t.awaiting.is_some()))
    }

    /// Thumbnails are images; the file list runs no live shaders, so the player stops.
    pub fn sync_shaders(&mut self) {
        self.player.set_jobs(Vec::new());
    }
}

/// A kept thumbnail's file, by the design's revision and the asset `stamp` it was drawn
/// with. Design ids are generated (`design_…`); any other id keeps none.
fn thumb_path(dir: &Path, id: &str, revision: i64, stamp: i64) -> Option<PathBuf> {
    id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-').then(|| dir.join(format!("{id}@{revision}-{stamp}.png")))
}

/// The thumbnail kept for `id` at `revision` and `stamp`; an empty file is a page that draws nothing.
fn read_thumb(dir: &Path, id: &str, revision: i64, stamp: i64) -> Option<Preview> {
    let bytes = std::fs::read(thumb_path(dir, id, revision, stamp)?).ok()?;
    if bytes.is_empty() {
        return Some(Preview::Empty);
    }
    sheet_render::capture::decode_png(&bytes).ok().map(Preview::Image)
}

/// Keeps `preview` for the next launch and drops the design's older ones. A cache: when it
/// can't be written, the next launch draws this thumbnail again.
fn write_thumb(dir: &Path, id: &str, revision: i64, stamp: i64, preview: &Preview) {
    let Some(path) = thumb_path(dir, id, revision, stamp) else { return };
    let bytes = match preview {
        Preview::Empty => Vec::new(),
        Preview::Image(px) => match sheet_render::capture::encode_png(px) {
            Ok(bytes) => bytes,
            Err(e) => {
                eprintln!("[sheet] the thumbnail of design {id} could not be encoded ({e}); it draws again next launch");
                return;
            }
        },
    };
    // Written aside then renamed, so a crash mid-write never leaves a truncated (or empty,
    // which reads as a blank page) thumbnail under the real name. Each writer creates its
    // own temp file, so two processes saving the same thumbnail never truncate each other's.
    static WRITES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = WRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else { return };
    let tmp = dir.join(format!("{name}.{}-{n}{TMP}", std::process::id()));
    let saved = std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp))
        .and_then(|mut file| std::io::Write::write_all(&mut file, &bytes))
        .and_then(|()| std::fs::rename(&tmp, &path));
    if let Err(e) = saved {
        let _ = std::fs::remove_file(&tmp);
        eprintln!("[sheet] the thumbnail of design {id} could not be saved to {} ({e}); it draws again next launch", path.display());
        return;
    }
    remove_thumbs(dir, id, Some(name));
}

/// The ending of a thumbnail still being written.
const TMP: &str = ".tmp";

/// Removes the thumbnails kept for `id`, except the file named `keep`. Another writer's temp
/// file is left alone unless it is old enough to be one a crash left behind.
fn remove_thumbs(dir: &Path, id: &str, keep: Option<&str>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let prefix = format!("{id}@");
    let abandoned = |entry: &std::fs::DirEntry| {
        entry.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age > Duration::from_secs(3600))
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if name.starts_with(&prefix) && Some(name) != keep && (!name.ends_with(TMP) || abandoned(&entry)) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// How long ago `ms` was, in the fewest words: "just now", "5m ago", "3w ago".
fn ago(ms: i64) -> String {
    let secs = ((sheet_db::now_ms() - ms) / 1000).max(0);
    const DAY: i64 = 86_400;
    match secs {
        0..=59 => "just now".into(),
        60..=3599 => format!("{}m ago", secs / 60),
        3600..=86_399 => format!("{}h ago", secs / 3600),
        _ if secs < 7 * DAY => format!("{}d ago", secs / DAY),
        _ if secs < 30 * DAY => format!("{}w ago", secs / (7 * DAY)),
        _ if secs < 365 * DAY => format!("{}mo ago", secs / (30 * DAY)),
        _ => format!("{}y ago", secs / (365 * DAY)),
    }
}

fn preview(t: &Theme, p: &Preview) -> El {
    match p {
        Preview::Empty => el().w_full().h_full().center().child(label("Nothing drawn yet", ty::XS, t.muted_fg)),
        Preview::Image(px) => el().w_full().h_full().pixels(px),
    }
}

fn file_menu(anchor: Anchor, id: String) -> Menu {
    Menu::new(anchor, move |s: &mut App, action, _| s.file_action(&id, action))
        .item(Item::new("open", "Open").icon("file"))
        .item(Item::new("archive", "Archive").icon("archive"))
        .separator()
        .item(Item::new("delete", "Delete\u{2026}").icon("trash").destructive())
}

impl App {
    fn file_action(&mut self, id: &str, action: &str) {
        match action {
            "open" => self.open(id),
            "archive" => self.archive_design(id),
            "delete" => self.ask_delete(id),
            _ => {}
        }
    }

    fn open_file_menu(&mut self, id: String, anchor: Anchor) {
        self.open_menu(file_menu(anchor, id));
    }

    /// Asks before deleting design `id` for good.
    fn ask_delete(&mut self, id: &str) {
        self.with_home(|h, _| {
            let name = h.designs.iter().find(|d| d.id == id).map_or_else(|| "Untitled".to_owned(), |d| d.name.clone());
            h.confirm_delete = Some(ConfirmDelete { id: id.to_owned(), name });
        });
    }

    /// Deletes the design the confirmation names, closing its tab first.
    fn confirm_delete(&mut self) {
        let Some(id) = (match &self.screen {
            crate::Screen::Home(h) => h.confirm_delete.as_ref().map(|c| c.id.clone()),
            _ => None,
        }) else { return };
        if self.tab_order.iter().any(|t| *t == id) {
            self.close_tab(&id);
        }
        self.with_home(|h, db| {
            h.confirm_delete = None;
            let result = h.delete_forever(db, &id);
            h.refresh(db);
            if let Err(e) = result {
                h.error = Some(format!("This design could not be deleted: {e}. It is in Archived, unchanged; try again from there."));
            }
        });
    }

    /// Lifts the tile `key` under the pointer, and lowers it when the pointer leaves.
    fn hover_tile(&mut self, key: &str, on: bool) {
        if let crate::Screen::Home(h) = &mut self.screen {
            if on {
                h.hovered = Some(key.to_owned());
            } else if h.hovered.as_deref() == Some(key) {
                h.hovered = None;
            }
        }
    }
}

/// The frame a tile's picture sits in. It rises a few points toward the pointer with a deeper
/// shadow under it, as a card picked up off a table.
fn frame(t: &Theme, lifted: bool) -> El {
    let (edge, edge_hover) = if t.dark { (Color::WHITE.alpha(0.07), Color::WHITE.alpha(0.16)) } else { (Color::BLACK.alpha(0.07), Color::BLACK.alpha(0.13)) };
    let depth = if t.dark { 0.5 } else { 0.14 };
    let shadow = if lifted {
        Shadow { x: 0.0, y: 14.0, blur: 28.0, spread: -10.0, color: Color::BLACK.alpha(depth), inset: false }
    } else {
        Shadow { x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, color: Color::BLACK.alpha(depth * 0.25), inset: false }
    };
    el().w_full().aspect_ratio(THUMB.0 / THUMB.1).radius(RADIUS).continuous_corners().clip_rounded(RADIUS)
        .border(1.0, edge).hover_border(edge_hover)
        .box_shadow(shadow)
        .offset(0.0, if lifted { -3.0 } else { 0.0 }).offset_motion(mo::LIFT)
        .motion(mo::HOVER)
}

/// Fades a tile in a beat after the one before it, so the grid settles in reading order.
fn arrive(e: El, order: usize) -> El {
    e.transition(rune::Transition::offset(0.0, 8.0).combined(rune::Transition::opacity()))
        .transition_motion(mo::ENTER, mo::EXIT)
        .enter_delay(order.min(12) as f32 * 0.03)
}

/// The first tile: a blank canvas. Its plus turns a quarter on hover, a small promise that
/// something starts here.
fn new_tile(t: &Theme, hovered: bool) -> El {
    const KEY: &str = "home/new";
    let well = if t.dark { Color::WHITE.alpha(if hovered { 0.05 } else { 0.03 }) } else { Color::BLACK.alpha(if hovered { 0.035 } else { 0.022 }) };
    let plus = chip_shell(t, el().size(44.0, 44.0).radius(22.0).center(), 22.0)
        .scale(if hovered { 1.08 } else { 1.0 }).scale_motion(mo::LIFT)
        .rotate(if hovered { std::f32::consts::FRAC_PI_2 } else { 0.0 }).rotate_motion(mo::LIFT)
        .child(crate::icons::icon("plus", 18.0, t.ink));
    arrive(
        col().key(KEY).w_full().min_w(0.0).gap(12.0)
            .hover_group_pointer()
            .focusable(true).label("New design")
            .felt().press_scale(0.985).motion(mo::HOVER)
            .on_hover_change(|s: &mut App, on: bool, _tx: &mut rune::Tx| s.hover_tile(KEY, on))
            .on_press(|s: &mut App, tx: &mut rune::Tx| {
                s.create();
                crate::tabs::reveal_active(s, tx);
            })
            .child(frame(t, hovered).fill(well).center()
                // A tick as the pointer enters the card, as on every design tile.
                .on_hover_change_any(|on: bool, tx: &mut rune::Tx| {
                    if on {
                        crate::widgets::tick(tx);
                    }
                })
                .child(plus))
            .child(
                row().w_full().pl(2.0).gap(6.0).items_center()
                    .child(col().grow(1.0).min_w(0.0).gap(2.0)
                        .child(label("New design", ty::MEDIUM, t.ink))
                        .child(label("Blank canvas", ty::XS, t.muted_fg)))
                    .child(kbd(t, "⌘N").group_opacity(0.0, 1.0).motion(mo::HOVER)),
            ),
        0,
    )
}

/// One design: its picture, which lifts and leans in a little under the pointer, then its name
/// and when it last changed. The menu button shows on hover (or focus) and stays while its
/// menu is open.
fn tile(t: &Theme, d: &DesignHead, p: Option<&Rc<Preview>>, hovered: bool, menu_key: Option<&str>, order: usize) -> El {
    let key = format!("tile/{}", d.id);
    let (id_open, id_menu, id_more, hover_key) = (d.id.clone(), d.id.clone(), d.id.clone(), key.clone());
    let more_key = format!("more/{}", d.id);
    let menu_open = menu_key == Some(more_key.as_str());
    let lifted = hovered || menu_open;
    let picture = match p {
        Some(p) => preview(t, p),
        None => el().w_full().h_full(),
    }
    // Inside the frame's clip, so the zoom stays within the rounded corners.
    .scale(if lifted { 1.025 } else { 1.0 }).scale_motion(mo::LEAN);
    let more = el().key(more_key.clone()).size(26.0, 26.0).radius(8.0).center().hover(t.hover).focusable(true).felt().press_scale(mo::PRESS).motion(mo::HOVER)
        .fill(if menu_open { t.hover } else { Color::TRANSPARENT })
        .group_opacity(if menu_open { 1.0 } else { 0.0 }, 1.0)
        .label("More")
        .help("More")
        .child(crate::icons::icon("more", 15.0, t.muted_fg))
        .on_press(move |s: &mut App| s.open_file_menu(id_more.clone(), Anchor::Key(more_key.clone())));
    arrive(
        col().key(key).w_full().min_w(0.0).gap(12.0)
            .hover_group_pointer()
            .focusable(true).label(d.name.clone())
            .felt().press_scale(0.985).motion(mo::HOVER)
            .on_hover_change(move |s: &mut App, on: bool, _tx: &mut rune::Tx| s.hover_tile(&hover_key, on))
            .on_press(move |s: &mut App| s.open(&id_open))
            .on_secondary_press(move |s: &mut App, p: rune::PointerPress, _tx: &mut rune::Tx| s.open_file_menu(id_menu.clone(), p.into()))
            // A tick as the pointer enters the picture, as on the New design card.
            .child(frame(t, lifted).fill(t.canvas)
                .on_hover_change_any(|on: bool, tx: &mut rune::Tx| {
                    if on {
                        crate::widgets::tick(tx);
                    }
                })
                .child(picture))
            .child(
                row().w_full().pl(2.0).gap(6.0).items_center()
                    .child(col().grow(1.0).min_w(0.0).gap(2.0)
                        .child(label(d.name.clone(), ty::MEDIUM, t.ink).truncate())
                        .child(label(format!("Edited {}", ago(d.updated_at)), ty::XS, t.muted_fg).truncate()))
                    .child(more),
            ),
        order,
    )
}

/// What the header says under its title: how much is here and how fresh it is, or an
/// invitation when nothing is.
/// "Good evening, Deepanshu.": the part of the day on this computer's clock and the first
/// name on its account. Without a name it is just the greeting.
fn greeting() -> String {
    greet(jiff::ZonedDateTime::now().hour(), first_name())
}

fn greet(hour: i8, name: Option<&str>) -> String {
    let part = match hour {
        5..=11 => "Good morning",
        12..=16 => "Good afternoon",
        17..=21 => "Good evening",
        _ => "Up late",
    };
    match name {
        Some(n) => format!("{part}, {n}."),
        None => format!("{part}."),
    }
}

/// The first word of the account's full name (macOS, Windows and Linux all keep one), read
/// once. `None` when the account has no full name.
fn first_name() -> Option<&'static str> {
    static NAME: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    NAME.get_or_init(|| whoami::realname().ok().and_then(|n| n.split_whitespace().next().map(str::to_owned)))
        .as_deref()
}

fn summary(designs: &[DesignHead]) -> String {
    match designs {
        [] => "Nothing here yet. Start with a blank canvas, or ask your agent to make something.".into(),
        [d] => format!("1 design \u{b7} edited {}", ago(d.updated_at)),
        [d, ..] => format!("{} designs \u{b7} last edited {}", designs.len(), ago(d.updated_at)),
    }
}

pub fn view(s: &App, home: &Home, cx: &mut Cx<App>) -> El {
    let t = &s.theme(cx);
    s.view_theme.set(*t);
    let leading = cx.chrome_insets().leading;
    let (window_w, _) = cx.window_size();

    // Search opens the ⌘K palette: a glass field leading the bar, the open tabs right after it.
    const SEARCH_W: f32 = 300.0;
    let search = chrome_glass(t, row().key("search").w(SEARCH_W).min_w(160.0).shrink().h(30.0).pl(10.0).pr(6.0).radius(10.0).continuous_corners().items_center().gap(8.0), 10.0)
        .hover(t.hover).focusable(true).felt().motion(mo::HOVER).label("Search designs")
        .child(crate::icons::icon("search", 14.0, t.muted_fg))
        .child(label("Search designs", ty::SM, t.muted_fg).grow(1.0))
        .child(kbd(t, "⌘K"))
        .on_press(|s: &mut App, tx: &mut rune::Tx| s.open_palette(tx));
    let tools = chrome_glass(t, row().h(32.0).px(2.0).gap(0.0).radius(10.0).continuous_corners().items_center(), 10.0)
        .child(theme_toggle(t, "theme"))
        .child(icon_button(t, "settings", "settings", "Settings  ⌘,").on_press(|s: &mut App| s.open_settings()));
    let bar = row().w_full().h(52.0).pl(leading.max(12.0) + 14.0).pr(12.0).items_center().gap(10.0).window_drag();
    #[cfg(not(target_os = "macos"))]
    let bar = bar.child(crate::menu::file_button(t));
    let bar = bar
        .child(search)
        .child(row().grow(1.0).min_w(0.0).items_center().child(crate::tabs::strip(t, s, None)))
        .child(tools);

    // As many columns as fit; they share the width, so the grid's edges line up with the header.
    let content_w = (window_w - 2.0 * GUTTER).min(MAX_W) - 2.0 * PAD_X;
    let columns = (((content_w + GAP) / (MIN_COL + GAP)).floor() as usize).clamp(1, 6);
    let list = home.list_view || home.archived;
    let grid = if home.designs.len() > VIRTUAL_FROM {
        virtual_grid(home, columns, (content_w - GAP * (columns - 1) as f32) / columns as f32)
    } else {
        let mut grid = col().w_full().gap(6.0);
        if !list {
            grid = grid.grid_columns(&vec![rune::GridTrack::new(0.0, 1.0); columns]).gaps(GAP + 8.0, GAP)
                .animated_changes().child(new_tile(t, home.hovered.as_deref() == Some("home/new")));
        }
        for (order, d) in (0..home.designs.len()).filter_map(|i| home.design_at(i)).enumerate() {
            grid = grid.child(design_cell(t, s, home, d, order + 1));
        }
        grid
    };

    let mut main = col().w_full().max_w(MAX_W).px(PAD_X).pt(44.0).pb(72.0).self_center();
    if let Some(err) = &home.error {
        main = main.child(row().w_full().mb(20.0).px(12.0).py(8.0).radius(10.0).continuous_corners().fill(t.destructive.alpha(0.1))
            .child(label(err.clone(), ty::SM, t.destructive).wrap().grow(1.0).min_w(0.0)));
    }
    if s.figma_import.importing_from_home() {
        main = main.child(label("Reading Figma layers…", ty::SM, t.muted_fg).key("home/figma-importing").mb(20.0));
    }
    main = main
        .child(col().w_full().gap(10.0).pb(36.0)
            .child(row().w_full().items_center().gap(8.0)
                // A line to the person, not a label: the mono line below already counts designs.
                .child(label(if home.archived { "Archived, not forgotten.".to_owned() } else { greeting() }, ty::DISPLAY, t.ink).grow(1.0).min_w(0.0))
                .child(crate::widgets::ghost(t, "home/archive", if home.archived { "Designs" } else { "Archived" })
                    .on_press(|s: &mut App| s.with_home(|home, db| {
                        home.archived = !home.archived;
                        home.refresh(db);
                    })))
                .children((!home.archived).then(|| crate::menu::import_button(t))))
            // The count and last edit as a quiet mono line; the empty hint stays a sentence.
            .child(if home.designs.is_empty() {
                label(summary(&home.designs), ty::SM, t.muted_fg).wrap()
            } else {
                label(summary(&home.designs).to_uppercase(), ty::MONO_CAPS, t.muted_fg).wrap()
            }))
        .child(grid);

    // The undo notice rises from the bottom of the card while an archive can still be taken back.
    let notice = home.pending_delete.as_ref().map(|p| {
        let undo = crate::widgets::ghost(t, "home/undo", "Undo").on_press(|s: &mut App| s.undo_delete());
        crate::widgets::toast_with(t, "home/archived", &format!("Archived \u{201c}{}\u{201d}", p.name), crate::widgets::Notice::Info, Some(undo), |s: &mut App| s.dismiss_delete())
    });
    let content = card(t, col().grow(1.0).min_w(0.0).h_full().min_h(0.0))
        .child(col().key("home/scroll").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(main))
        .child(col().pin(Some(0.0), None, Some(0.0), Some(20.0)).px(16.0).items_center().child(notice.unwrap_or_else(el)));
    let root = col().w_full().h_full().child(bar).child(row().w_full().grow(1.0).min_h(0.0).px(GUTTER).pb(GUTTER).child(content));
    let root = match &home.confirm_delete {
        Some(c) => root.child(crate::widgets::modal(t, "home/confirm-delete", delete_dialog(t, &c.name), |s: &mut App| s.with_home(|h, _| h.confirm_delete = None))),
        None => root,
    };
    vibrant(t, root)
}

/// Past this many designs the grid builds only the rows in view. Below it every tile is
/// built, so tiles keep their arrival and reorder animations.
const VIRTUAL_FROM: usize = 20;

/// One design in the grid: a tile, or a line in the list and archive views.
fn design_cell(t: &Theme, s: &App, home: &Home, d: &DesignHead, order: usize) -> El {
    let id = d.id.clone();
    if home.archived {
        let forget = id.clone();
        return row().key(format!("archive/{id}")).w_full().items_center().gap(8.0)
            .child(label(d.name.clone(), ty::SM, t.ink).truncate().grow(1.0))
            .child(crate::widgets::ghost(t, &format!("delete/{id}"), "Delete forever")
                .on_press(move |s: &mut App| s.ask_delete(&forget)))
            .child(crate::widgets::ghost(t, &format!("restore/{id}"), "Restore")
                .on_press(move |s: &mut App| s.with_home(|h, db| {
                    if let Err(error) = db.set_archived(&id, false) {
                        h.error = Some(error.to_string());
                    } else {
                        if h.pending_delete.as_ref().is_some_and(|p| p.id == id) {
                            h.pending_delete = None;
                        }
                        h.refresh(db);
                    }
                })));
    }
    if home.list_view {
        return row().key(format!("tile/{id}")).w_full().h(34.0).px(8.0).items_center().gap(8.0)
            .hover(t.hover).focusable(true).label(d.name.clone())
            .child(label(d.name.clone(), ty::SM, t.ink).truncate().grow(1.0))
            .child(label(crate::panels::ago(d.updated_at), ty::XS, t.muted_fg))
            .on_press(move |s: &mut App| s.open(&id));
    }
    let menu_key = match s.menu.as_ref().map(|m| &m.anchor) {
        Some(Anchor::Key(k)) => Some(k.as_str()),
        _ => None,
    };
    let lifted = home.hovered.as_deref().is_some_and(|k| k.strip_prefix("tile/") == Some(d.id.as_str()));
    tile(t, d, home.previews.get(&d.id).and_then(|t| t.preview.as_ref()), lifted, menu_key, order)
}

/// The grid of a large library: only rows in view are built. A grid row holds `columns`
/// cells `cell_w` wide, the New design card first; the list and archive views hold one line.
fn virtual_grid(home: &Home, columns: usize, cell_w: f32) -> El {
    let list = home.list_view || home.archived;
    let per_row = if list { 1 } else { columns };
    let cells = home.designs.len() + usize::from(!list);
    let row_h = if list { 40.0 } else { cell_w * THUMB.1 / THUMB.0 + 12.0 + 40.0 + GAP + 8.0 };
    col().key("home/rows").w_full().growth(rune::GrowthSpec::default())
        .virtual_rows(
            cells.div_ceil(per_row),
            row_h,
            |_: &App, i| std::borrow::Cow::Owned(format!("home/row/{i}")),
            move |s: &App, i| {
                let crate::Screen::Home(home) = &s.screen else { return el() };
                let t = &s.view_theme.get();
                let mut cells_row = row().w_full().gap(GAP).pb(if list { 6.0 } else { GAP + 8.0 });
                for at in i * per_row..((i + 1) * per_row).min(cells) {
                    let cell = match at.checked_sub(usize::from(!list)) {
                        None => new_tile(t, home.hovered.as_deref() == Some("home/new")),
                        Some(k) => match home.design_at(k) {
                            Some(d) => design_cell(t, s, home, d, 0),
                            None => continue,
                        },
                    };
                    cells_row = cells_row.child(if list { cell } else { col().w(cell_w).min_w(0.0).child(cell) });
                }
                cells_row
            },
        )
        .virtual_rows_version((list, columns, home.by_name, home.grid_version))
        .on_visible_rows(move |s: &mut App, rows| {
            if !list && let crate::Screen::Home(home) = &mut s.screen {
                home.visible_rows(rows, columns);
                if s.headless && let Ok(db) = &s.db {
                    return home.settle_previews(db);
                }
            }
            false
        })
}

/// "Delete forever?": names the design and says it cannot come back.
fn delete_dialog(t: &Theme, name: &str) -> El {
    col().w(380.0).padding(18.0).gap(10.0)
        .child(label(format!("Delete \u{201c}{name}\u{201d} forever?"), ty::TITLE, t.ink).wrap().w_full())
        .child(label("Its pages, versions, drafts and comments are removed from this Mac. This cannot be undone. To keep it out of the way instead, archive it.", ty::SM, t.muted_fg).wrap().w_full())
        .child(row().w_full().gap(6.0).pt(6.0)
            .child(el().grow(1.0))
            .child(crate::widgets::ghost(t, "home/confirm-delete/cancel", "Cancel").on_press(|s: &mut App| s.with_home(|h, _| h.confirm_delete = None)))
            .child(crate::theme::gloss(t, t.destructive, row().key("home/confirm-delete/ok").h(28.0).px(12.0).radius(9.0).continuous_corners().items_center())
                .focusable(true).felt().press_scale(mo::PRESS).motion(mo::HOVER).hover_brightness(1.07)
                .child(label("Delete forever", ty::MEDIUM, Color::WHITE))
                .on_press(|s: &mut App| s.confirm_delete())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home_with(db: &sheet_db::Db) -> Home {
        let mut home = Home::new(sheet_render::Images::default(), sheet_shaders::Player::spawn(), None);
        home.refresh(db);
        home
    }

    fn listed(home: &Home) -> Vec<&str> {
        home.designs.iter().map(|d| d.name.as_str()).collect()
    }

    /// A large library builds the tiles in view and draws thumbnails only for those.
    #[test]
    fn a_large_library_builds_and_draws_only_the_tiles_in_view() {
        let mut app = crate::App::init_at(":memory:".into(), true);
        let total = 180;
        app.with_home(|h, db| {
            for n in 0..total {
                assert!(db.create(&format!("Design {n}")).is_ok());
            }
            h.refresh(db);
        });
        let mut rt = rune::Runtime::new(app, crate::view, (1100.0, 760.0), rune::Env::default());
        rt.frame(0.0);
        // Rune can build overscan rows beyond the grid's reported range.
        // Include all visible tiles and at most one extra row of thumbnails.
        let tiles: Vec<_> = rt.accessibility_tree().nodes.into_iter().filter_map(|(_, n)| {
            let id = n.author_id()?.strip_prefix("tile/")?;
            Some((id.to_owned(), n.bounds()?))
        }).collect();
        assert!(!tiles.is_empty() && tiles.len() < total / 2, "{} of {total} tiles were built", tiles.len());
        rt.update(|app, _| {
            let crate::Screen::Home(h) = &mut app.screen else { panic!("home") };
            assert!(!h.previews_pending(), "a snapshot must finish its tiles in the first frame");
            assert!(!h.previews.is_empty());
            assert_eq!(h.previews.len(), h.preview_designs().count());
            let mut visible = 0;
            for (id, rect) in tiles {
                if rect.y0 < 760.0 - f64::from(GUTTER) && rect.y1 > 52.0 {
                    assert!(h.previews.contains_key(&id), "missing tile at {rect:?}");
                    visible += 1;
                }
            }
            assert!(visible > 0 && h.previews.len() <= visible + 4);
        });
        rt.wheel_event(rune::WheelEvent::new(0.0, -2400.0).at(500.0, 400.0).precise(true));
        for frame in 1..=12 {
            rt.frame(f64::from(frame) / 60.0);
        }
        rt.update(|app, _| {
            let crate::Screen::Home(h) = &mut app.screen else { panic!("home") };
            assert!(h.preview_range.start > 0, "the grid scrolled");
            assert!(!h.previews_pending());
            assert!(h.previews.len() < total / 2, "scrolling keeps only nearby images");
        });
    }

    #[test]
    fn a_worker_result_for_an_old_revision_cannot_replace_a_newer_tile() {
        let dir = tempfile::tempdir().expect("directory");
        let db = sheet_db::Db::open(&dir.path().join("sheet.db")).expect("open");
        let design = db.create("Catalog").expect("create");
        let mut h = home_with(&db);
        let (wake, ready) = std::sync::mpsc::channel();
        h.on_previews_ready(move || { let _ = wake.send(std::thread::current().id()); });
        assert!(!h.build_previews(&db, Duration::ZERO));
        let worker = ready.recv_timeout(Duration::from_secs(5)).expect("worker wake");
        assert_ne!(worker, std::thread::current().id());
        assert!(h.previews.is_empty(), "publication happens on the UI thread");

        let record = db.get(&design.id).expect("record");
        db.save(&design.id, &record.document, 0).expect("agent edit");
        h.refresh(&db);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            h.build_previews(&db, Duration::ZERO);
            if let Some(thumb) = h.previews.get(&design.id) {
                assert_eq!(thumb.revision, 1);
                assert!(matches!(thumb.preview.as_deref(), Some(Preview::Empty)));
                break;
            }
            ready.recv_timeout(deadline.saturating_duration_since(Instant::now())).expect("new result");
        }
        assert!(!h.previews_pending());
        h.park();
    }

    #[test]
    fn scrolling_a_library_releases_far_thumbnails_and_follows_resorting() {
        let db = sheet_db::Db::in_memory().expect("db");
        for i in 0..180 {
            db.create(&format!("Project {i:03}")).expect("design");
        }
        let mut h = home_with(&db);
        h.by_name = true;
        let first = h.design_at(0).expect("first").id.clone();
        for start in 0..58 {
            h.visible_rows(start..start + 3, 3);
            let targets: Vec<_> = h.preview_designs().map(|d| (d.id.clone(), d.revision)).collect();
            assert!(targets.len() <= 9, "only the three visible rows need thumbnails");
            for (id, revision) in targets {
                h.previews.insert(id, Thumb { revision, awaiting: None, preview: None });
            }
            assert!(!h.previews_pending());
            assert!(h.previews.len() <= 27, "only the nearby rows are kept");
        }
        assert!(!h.previews.contains_key(&first));
        db.rename(&first, "Zebra").expect("rename");
        h.refresh(&db);
        assert_eq!(h.design_at(179).expect("last").id, first);
        assert!(h.previews_pending());
        h.list_view = true;
        assert!(!h.previews_pending(), "a text-only row needs no thumbnail");
    }

    #[test]
    fn a_deleted_design_comes_back_on_undo() {
        let Ok(db) = sheet_db::Db::in_memory() else { panic!("db") };
        let Ok(a) = db.create("A") else { panic!("create") };
        let mut home = home_with(&db);
        assert!(home.archive(&db, &a.id).is_ok());
        home.refresh(&db);
        assert!(listed(&home).is_empty(), "the tile leaves at once");
        assert_eq!(home.pending_delete.as_ref().map(|p| p.name.as_str()), Some("A"));
        assert!(matches!(home.undo_delete(&db), Ok(true)));
        home.refresh(&db);
        assert_eq!(listed(&home), ["A"]);
        assert!(home.pending_delete.is_none());
        assert!(matches!(home.undo_delete(&db), Ok(false)), "nothing left to undo");
    }

    #[test]
    fn the_greeting_follows_the_clock_and_the_name() {
        assert_eq!(greet(8, Some("Ada")), "Good morning, Ada.");
        assert_eq!(greet(12, Some("Ada")), "Good afternoon, Ada.");
        assert_eq!(greet(21, None), "Good evening.");
        assert_eq!(greet(2, Some("Ada")), "Up late, Ada.");
    }

    #[test]
    fn delete_forever_removes_an_active_or_archived_design_for_good() {
        let Ok(db) = sheet_db::Db::in_memory() else { panic!("db") };
        let (Ok(a), Ok(b)) = (db.create("A"), db.create("B")) else { panic!("create") };
        let mut home = home_with(&db);
        // From the grid: never archived by hand.
        assert!(home.delete_forever(&db, &a.id).is_ok());
        home.refresh(&db);
        assert_eq!(listed(&home), ["B"]);
        // From Archived, while its archive notice still shows.
        assert!(home.archive(&db, &b.id).is_ok());
        assert!(home.delete_forever(&db, &b.id).is_ok());
        assert!(home.pending_delete.is_none(), "nothing left to bring back");
        home.archived = true;
        home.refresh(&db);
        assert!(listed(&home).is_empty(), "gone from Archived too");
        assert!(db.get(&a.id).is_err() && db.get(&b.id).is_err());
    }

    #[test]
    fn archived_designs_survive_the_undo_window_and_the_next_archive() {
        let Ok(db) = sheet_db::Db::in_memory() else { panic!("db") };
        let (Ok(a), Ok(b)) = (db.create("A"), db.create("B")) else { panic!("create") };
        let mut home = home_with(&db);
        assert!(home.archive(&db, &a.id).is_ok());
        assert!(home.archive(&db, &b.id).is_ok());
        assert!(db.get(&a.id).is_ok(), "the earlier archived design still exists");
        let Some(since) = home.pending_delete.as_ref().map(|p| p.since) else { panic!("pending") };
        assert!(!home.expire_undo(since + Duration::from_secs(1)), "still undoable");
        assert!(db.get(&b.id).is_ok());
        assert!(home.expire_undo(since + UNDO_WINDOW));
        assert!(db.get(&b.id).is_ok(), "the archived design still exists");
        assert!(home.pending_delete.is_none() && home.error.is_none());
    }

    #[test]
    fn kept_thumbnails_load_by_revision_and_replace_older_ones() {
        let dir = std::env::temp_dir().join(format!("sheet-thumbs-{}-{:?}", std::process::id(), std::thread::current().id()));
        let _ = std::fs::remove_dir_all(&dir);
        let px = rune::Pixels::from_rgba(2, 1, vec![255, 0, 0, 255, 0, 0, 255, 128]);
        write_thumb(&dir, "design_a", 1, 7, &Preview::Image(px));
        write_thumb(&dir, "design_b", 4, 7, &Preview::Empty);
        let Some(Preview::Image(back)) = read_thumb(&dir, "design_a", 1, 7) else { panic!("kept image") };
        assert_eq!(back.to_rgba(), Some((2, 1, vec![255, 0, 0, 255, 0, 0, 255, 128])));
        assert!(matches!(read_thumb(&dir, "design_b", 4, 7), Some(Preview::Empty)));
        assert!(read_thumb(&dir, "design_a", 2, 7).is_none(), "another revision draws again");
        assert!(read_thumb(&dir, "design_a", 1, 8).is_none(), "changed assets draw again");
        assert!(std::fs::read_dir(&dir).into_iter().flatten().flatten().all(|e| !e.file_name().to_string_lossy().ends_with(TMP)), "no temp file is left behind");

        write_thumb(&dir, "design_a", 2, 7, &Preview::Empty);
        assert!(read_thumb(&dir, "design_a", 1, 7).is_none(), "a newer thumbnail replaces the older");
        remove_thumbs(&dir, "design_a", None);
        assert!(read_thumb(&dir, "design_a", 2, 7).is_none());
        assert!(read_thumb(&dir, "design_b", 4, 7).is_some(), "other designs keep theirs");
        assert!(thumb_path(&dir, "../x", 1, 7).is_none(), "ids that aren't generated keep none");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_thumbnails_awaiting_images_draw_again_when_one_arrives() {
        let Ok(db) = sheet_db::Db::in_memory() else { panic!("db") };
        let (Ok(a), Ok(b)) = (db.create("A"), db.create("B")) else { panic!("create") };
        let mut home = home_with(&db);
        let batch = home.images.thumbnail_batch();
        let generation = batch.generation();
        home.previews.insert(a.id.clone(), Thumb { revision: a.revision, awaiting: None, preview: None });
        home.previews.insert(b.id.clone(), Thumb { revision: b.revision, awaiting: Some((generation, batch.clone())), preview: None });
        assert!(!home.previews_pending());
        home.previews.insert(b.id.clone(), Thumb { revision: b.revision, awaiting: Some((generation.wrapping_sub(1), batch)), preview: None });
        assert!(home.previews_pending(), "an image arrived since B was drawn");
        home.park();
        assert!(home.previews.contains_key(&a.id));
        assert!(!home.previews.contains_key(&b.id), "parking releases pending downloads");
        home.previews.insert(b.id.clone(), Thumb { revision: b.revision, awaiting: None, preview: None });
        assert!(!home.previews_pending(), "settled thumbnails ignore images other designs load");
    }

    #[test]
    fn thumbnails_stay_until_their_design_changes() {
        let Ok(db) = sheet_db::Db::in_memory() else { panic!("db") };
        let (Ok(a), Ok(b)) = (db.create("A"), db.create("B")) else { panic!("create") };
        let mut home = home_with(&db);
        for d in [&a, &b] {
            let Ok(rec) = db.get(&d.id) else { panic!("get") };
            home.previews.insert(d.id.clone(), Thumb { revision: rec.summary.revision, awaiting: None, preview: None });
        }
        assert!(home.archive(&db, &b.id).is_ok() && matches!(home.undo_delete(&db), Ok(true)));
        home.refresh(&db);
        assert!(!home.previews_pending(), "an undone delete keeps its thumbnail");
        let Ok(rec) = db.get(&a.id) else { panic!("get") };
        assert!(db.save(&a.id, &rec.document, rec.summary.revision).is_ok());
        home.refresh(&db);
        assert!(home.previews_pending());
        assert!(!home.previews.contains_key(&a.id));
    }
}
