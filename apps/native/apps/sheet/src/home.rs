//! The design browser: every file as a tile with a live preview, plus search and archive.

use std::collections::HashMap;
use std::rc::Rc;

use rune::{Cx, El, ScrollSpec, TextEdit, col, el, memo, row};
use sheet_db::{DesignSummary, Listing};
use sheet_layout::Layout;
use sheet_css::StyledTree;
use sheet_model::Document;

use crate::App;
use crate::menu::{Anchor, Item, Menu};
use sheet_render::{Paint, content_bounds};
use crate::theme::{Theme, ty};
use crate::theme::mo;
use crate::widgets::{Seg, card, empty, icon_button, label, primary, segmented, theme_toggle, vibrant};

pub struct Preview {
    doc: Document,
    styled: StyledTree,
    layout: Layout,
}

pub struct Home {
    pub listing: Listing,
    pub designs: Vec<DesignSummary>,
    pub search: TextEdit,
    /// Laid-out thumbnails by design id, with the revision they show; `None` for a file that
    /// could not be read.
    pub previews: HashMap<String, (i64, Option<Rc<Preview>>)>,
    pub error: Option<String>,
    pub images: sheet_render::Images,
    pub player: sheet_shaders::Player,
    /// Still frames of the shaders in the thumbnails, by node id.
    pub shader_frames: sheet_render::Frames,
}

impl Home {
    pub fn new(images: sheet_render::Images, player: sheet_shaders::Player) -> Home {
        Home { listing: Listing::Active, designs: Vec::new(), search: TextEdit::new(""), previews: HashMap::new(), error: None, images, player, shader_frames: sheet_render::Frames::default() }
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
        let current: HashMap<&str, i64> = self.designs.iter().map(|d| (d.id.as_str(), d.revision)).collect();
        let before = self.previews.len();
        self.previews.retain(|id, (rev, _)| current.get(id.as_str()) == Some(rev));
        if self.previews.len() != before {
            self.sync_shaders();
        }
    }

    /// Whether some listed file has no preview yet.
    pub fn previews_pending(&self) -> bool {
        self.designs.iter().any(|d| !self.previews.contains_key(&d.id))
    }

    /// Lays out missing previews, newest first, for about `budget` of wall time (at least
    /// one). Returns whether any was built; a file that can't be read is skipped and shows
    /// an empty tile.
    pub fn build_previews(&mut self, db: &sheet_db::Db, budget: std::time::Duration) -> bool {
        let start = std::time::Instant::now();
        let mut built = false;
        let missing: Vec<(String, i64)> = self.designs.iter().filter(|d| !self.previews.contains_key(&d.id)).map(|d| (d.id.clone(), d.revision)).collect();
        for (id, rev) in missing {
            if built && start.elapsed() > budget {
                break;
            }
            let preview = db.get(&id).ok().map(|rec| {
                let (styled, layout) = sheet_render::lay_out(&rec.document, &None, &self.images);
                Rc::new(Preview { doc: rec.document, styled, layout })
            });
            // An unreadable file is kept as `None` so it isn't retried every frame.
            self.previews.insert(id, (rev, preview));
            built = true;
        }
        if built {
            self.sync_shaders();
        }
        built
    }

    pub fn sync_shaders(&mut self) {
        // Shader boxes in the thumbnails show one still frame each.
        let mut jobs = Vec::new();
        for (design, (_, p)) in &self.previews {
            let Some(p) = p else { continue };
            for b in p.layout.boxes.iter().filter(|b| !b.anonymous) {
                let Some(id) = p.styled.nodes[b.styled].node_id() else { continue };
                if let Some((shader, params)) = sheet_shaders::info(p.doc.nodes.get(id)) {
                    jobs.push(sheet_shaders::Job { key: format!("{design}/{id}"), shader, params, size: (b.rect[2], b.rect[3]), scale: 0.5, still: true });
                }
            }
        }
        self.shader_frames = sheet_render::Frames(self.player.set_jobs(jobs).into_iter().filter_map(|(k, v)| k.split_once('/').map(|(_, n)| (n.to_owned(), v))).collect());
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

fn preview(t: &Theme, p: &Preview, w: f32, h: f32, media: &sheet_render::Frames, images: &sheet_render::Images) -> El {
    let paint = Paint { layout: &p.layout, styled: &p.styled, doc: &p.doc, media, images };
    let stage = p.doc.stage_color(&None).and_then(sheet_css::color::parse_color).map(|c| sheet_render::color(c.resolve(sheet_css::Rgba::BLACK)));
    let Some(b) = content_bounds(&p.layout) else {
        return el().size(w, h).center().child(label("Empty", ty::XS, t.muted_fg));
    };
    let pad = 12.0;
    let k = ((w - pad * 2.0) / b[2].max(1.0)).min((h - pad * 2.0) / b[3].max(1.0)).min(1.0);
    let ox = (w - b[2] * k) / 2.0 - b[0] * k;
    let oy = (h - b[3] * k) / 2.0 - b[1] * k;
    let world = paint.world(None, &|_| None).scale(k).origin(0.0, 0.0).absolute(ox, oy);
    // Thousands of boxes per thumbnail: draw them once into a texture and reuse it.
    let mut frame = el().size(w, h).clip_rounded(12.0).cache();
    if let Some(bg) = stage {
        frame = frame.fill(bg);
    }
    frame.child(world)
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
            _ => {}
        }
    }

    fn open_file_menu(&mut self, id: String, archived: bool, anchor: Anchor) {
        self.open_menu(file_menu(anchor, id, archived));
    }
}

fn tile(t: &Theme, home: &Home, d: &DesignSummary, p: Option<&Rc<Preview>>, archived: bool, menu_key: Option<&str>) -> El {
    let (w, h) = (248.0, 160.0);
    let id_open = d.id.clone();
    let id_menu = d.id.clone();
    let id_more = d.id.clone();
    let more_key = format!("more/{}", d.id);
    let thumb = match p {
        Some(p) => {
            let p = p.clone();
            let (media, images) = (&home.shader_frames, &home.images);
            memo(format!("thumb/{}", d.id), (d.revision, t.dark, images.generation()), move || preview(t, &p, w, h, media, images))
        }
        None => el().size(w, h),
    };
    // The button stays lit while its menu is open.
    let menu_open = menu_key == Some(more_key.as_str());
    let more = el().key(more_key.clone()).size(26.0, 26.0).radius(6.0).center().hover(t.hover).focusable(true).press_scale(mo::PRESS).motion(mo::HOVER)
        .fill(if menu_open { t.hover } else { rune::Color::TRANSPARENT })
        .label("More")
        .child(crate::icons::icon("more", 16.0, t.muted_fg))
        .on_press(move |s: &mut App| s.open_file_menu(id_more.clone(), archived, Anchor::Key(more_key.clone())));
    col()
        .key(format!("tile/{}", d.id))
        .w(w + 12.0)
        .padding(6.0)
        .radius(12.0)
        .hover(t.hover)
        .motion(mo::HOVER)
        .press_scale(0.985)
        .focusable(true)
        .on_press(move |s: &mut App| {
            if !archived {
                s.open(&id_open);
            }
        })
        .on_secondary_press(move |s: &mut App, p: rune::PointerPress, _tx: &mut rune::Tx| s.open_file_menu(id_menu.clone(), archived, p.into()))
        .child(
            el().size(w, h).radius(8.0).fill(t.canvas)
                .box_shadow(rune::Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 1.0, color: t.edge, inset: false })
                .child(thumb),
        )
        .child(
            row().w_full().pt(10.0).pl(4.0).pb(2.0).gap(6.0).items_center()
                .child(col().grow(1.0).min_w(0.0).gap(2.0)
                    .child(label(d.name.clone(), ty::MEDIUM, t.ink).truncate())
                    .child(label(format!("{} · {} layers", ago(d.updated_at), d.node_count), ty::XS, t.muted_fg).truncate()))
                .child(more),
        )
}

pub fn view(s: &App, home: &Home, cx: &mut Cx<App>) -> El {
    let t = &s.theme(cx);
    s.view_theme.set(*t);
    let leading = cx.chrome_insets().leading;
    let query = home.search.text.to_ascii_lowercase();
    let shown: Vec<&DesignSummary> = home.designs.iter().filter(|d| query.is_empty() || d.name.to_ascii_lowercase().contains(&query)).collect();
    let archived = home.listing == Listing::Archived;

    let search = row().w(320.0).h(30.0).px(10.0).radius(8.0).items_center().gap(8.0).fill(t.well).border(1.0, t.line)
        .child(crate::icons::icon("search", 15.0, t.muted_fg))
        .child(el().grow(1.0).child(
            rune::text_input(&home.search, ty::SM)
                .key("search")
                .w_full()
                .color(t.ink)
                .placeholder("Search files", t.muted_fg)
                .label("Search files")
                .on_edit(|s: &mut App| s.home_search()),
        ));
    let tabs = el().w(200.0).child(segmented(
        t,
        "home-tabs",
        vec![
            Seg { id: "files", icon: Some("folder"), label: "Files".into(), help: None },
            Seg { id: "archived", icon: Some("archive"), label: "Archived".into(), help: None },
        ],
        if archived { "archived" } else { "files" },
        |s: &mut App, id, _| s.show_listing(if id == "archived" { Listing::Archived } else { Listing::Active }),
    ));
    let bar = row().w_full().h(48.0).pl(leading.max(12.0) + 8.0).pr(12.0).items_center().gap(10.0).window_drag()
        .child(tabs)
        .child(el().grow(1.0))
        .child(search)
        .child(el().grow(1.0))
        .child(if archived { el() } else { primary(t, "new", "New design").on_press(|s: &mut App| s.create()) })
        .child(theme_toggle(t, "theme"))
        .child(icon_button(t, "settings", "settings", "Settings  ⌘,").on_press(|s: &mut App| s.open_settings()));

    let menu_key = match s.menu.as_ref().map(|m| &m.anchor) {
        Some(Anchor::Key(k)) => Some(k.as_str()),
        _ => None,
    };
    let mut grid = row().w_full().flex_wrap().gap(12.0);
    for d in &shown {
        grid = grid.child(tile(t, home, d, home.previews.get(&d.id).and_then(|(_, p)| p.as_ref()), archived, menu_key));
    }
    let body = if shown.is_empty() {
        if !query.is_empty() {
            empty(t, "No files match", &format!("Nothing is named like “{}”.", home.search.text), None)
        } else if archived {
            empty(t, "Nothing archived", "Files you archive wait here until you restore them or delete them for good.", None)
        } else {
            empty(t, "Design with your agent, or by hand", "Start a design here, or connect an agent in Settings › Agents and ask it to make one.", Some(primary(t, "new-empty", "New design").on_press(|s: &mut App| s.create())))
        }
    } else {
        grid
    };

    let mut main = col().w_full().max_w(1180.0).px(28.0).pt(24.0).pb(48.0).self_center();
    if let Some(err) = &home.error {
        main = main.child(row().w_full().mb(16.0).px(12.0).py(8.0).radius(8.0).fill(t.destructive.alpha(0.1))
            .child(label(format!("Your files could not be listed: {err} Nothing was changed."), ty::SM, t.destructive)));
    }
    main = main
        .child(row().w_full().items_center().gap(8.0).px(6.0).pb(14.0)
            .child(label(if archived { "Archived" } else { "Recent" }, ty::TITLE, t.ink))
            .child(label(format!("{}", shown.len()), ty::MONO_SM, t.muted_fg)))
        .child(body);

    let content = card(t, col().grow(1.0).min_h(0.0).w_full()).child(col().key("home/scroll").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(main));
    vibrant(t, col().w_full().h_full().child(bar).child(row().w_full().grow(1.0).min_h(0.0).px(8.0).pb(8.0).child(content)))
}
