//! The design browser: every file as a tile with a live preview, plus search and archive.

use std::collections::HashMap;
use std::rc::Rc;

use rune::{Color, Cx, El, ScrollSpec, TextEdit, col, el, memo, row};
use sheet_db::{DesignSummary, Listing};
use sheet_layout::Layout;
use sheet_css::StyledTree;
use sheet_model::Document;

use crate::App;
use sheet_render::{Paint, content_bounds};
use crate::theme::{Theme, ty};
use crate::widgets::{ghost, ghost_icon, icon_button, label, primary};

pub struct Preview {
    doc: Document,
    styled: StyledTree,
    layout: Layout,
}

pub struct Home {
    pub listing: Listing,
    pub designs: Vec<DesignSummary>,
    pub search: TextEdit,
    pub previews: HashMap<String, (i64, Rc<Preview>)>,
    pub error: Option<String>,
    pub menu: Option<String>,
    pub images: sheet_render::Images,
    pub player: sheet_shaders::Player,
    /// Still frames of the shaders in the thumbnails, by node id.
    pub shader_frames: sheet_render::Frames,
}

impl Home {
    pub fn new(images: sheet_render::Images, player: sheet_shaders::Player) -> Home {
        Home { listing: Listing::Active, designs: Vec::new(), search: TextEdit::new(""), previews: HashMap::new(), error: None, menu: None, images, player, shader_frames: sheet_render::Frames::default() }
    }

    pub fn refresh(&mut self, db: &sheet_db::Db) {
        match db.list(self.listing) {
            Ok(list) => {
                self.designs = list;
                self.error = None;
            }
            Err(e) => self.error = Some(e.to_string()),
        }
        let mut keep = HashMap::new();
        for d in &self.designs {
            let fresh = self.previews.get(&d.id).filter(|(rev, _)| *rev == d.revision).cloned();
            let entry = match fresh {
                Some(p) => p,
                None => match db.get(&d.id) {
                    Ok(rec) => {
                        let (styled, layout) = sheet_render::lay_out(&rec.document, &None, &self.images);
                        (d.revision, Rc::new(Preview { doc: rec.document, styled, layout }))
                    }
                    Err(_) => continue,
                },
            };
            keep.insert(d.id.clone(), entry);
        }
        self.previews = keep;
        // Shader boxes in the thumbnails show one still frame each.
        let mut jobs = Vec::new();
        for (design, (_, p)) in &self.previews {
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
    let mut frame = el().size(w, h).clip_rounded(12.0);
    if let Some(bg) = stage {
        frame = frame.fill(bg);
    }
    frame.child(world)
}

fn tile(t: &Theme, home: &Home, d: &DesignSummary, p: Option<&Rc<Preview>>, archived: bool) -> El {
    let (w, h) = (236.0, 148.0);
    let id = d.id.clone();
    let id_open = d.id.clone();
    let thumb = match p {
        Some(p) => {
            let p = p.clone();
            let (media, images) = (&home.shader_frames, &home.images);
            memo(format!("thumb/{}", d.id), (d.revision, t.dark, images.generation()), move || preview(t, &p, w, h, media, images))
        }
        None => el().size(w, h),
    };
    let actions = if archived {
        row().gap(4.0)
            .child(ghost(t, &format!("restore/{}", d.id), "Restore").on_press(move |s: &mut App| s.restore(&id)))
            .child(ghost(t, &format!("delete/{}", d.id), "Delete").on_press({
                let id = d.id.clone();
                move |s: &mut App| s.delete_forever(&id)
            }))
    } else {
        row().gap(4.0)
            .child(ghost(t, &format!("dup/{}", d.id), "Duplicate").on_press(move |s: &mut App| s.duplicate(&id)))
            .child(ghost(t, &format!("archive/{}", d.id), "Archive").on_press({
                let id = d.id.clone();
                move |s: &mut App| s.archive(&id)
            }))
    };
    col()
        .key(format!("tile/{}", d.id))
        .w(w + 12.0)
        .padding(6.0)
        .radius(12.0)
        .fill(t.surface)
        .box_shadow(rune::Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 1.0, color: t.edge, inset: false })
        .box_shadow(rune::Shadow { x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, color: Color::BLACK.alpha(0.05), inset: false })
        .hover(t.hover.alpha(0.4))
        .on_double_press(move |s: &mut App| s.open(&id_open))
        .child(el().size(w, h).radius(12.0).fill(t.canvas).child(thumb))
        .child(
            row().w_full().pt(10.0).px(6.0).pb(4.0).items_center()
                .child(col().grow(1.0).min_w(0.0).gap(3.0)
                    .child(label(d.name.clone(), ty::MEDIUM, t.ink).truncate())
                    .child(label(format!("{} · {} layers", ago(d.updated_at), d.node_count), ty::XS, t.muted_fg).truncate()))
                .child(actions),
        )
}

pub fn view(s: &App, home: &Home, cx: &mut Cx<App>) -> El {
    let t = &s.theme(cx);
    let query = home.search.text.to_ascii_lowercase();
    let shown: Vec<&DesignSummary> = home.designs.iter().filter(|d| query.is_empty() || d.name.to_ascii_lowercase().contains(&query)).collect();
    let archived = home.listing == Listing::Archived;

    let bar = row().w_full().h(44.0).px(16.0).items_center().gap(8.0).window_drag()
        .child(el().w(64.0))
        .child(label("Sheet", ty::LABEL, t.ink))
        .child(el().grow(1.0))
        .child(ghost_icon(t, "tab/files", "folder", "Files").fill(if archived { Color::TRANSPARENT } else { t.hover }).on_press(|s: &mut App| s.show_listing(Listing::Active)))
        .child(ghost_icon(t, "tab/archived", "archive", "Archived").fill(if archived { t.hover } else { Color::TRANSPARENT }).on_press(|s: &mut App| s.show_listing(Listing::Archived)))
        .child(icon_button(t, "theme", if t.dark { "sun" } else { "moon" }, if t.dark { "Light theme" } else { "Dark theme" }).on_press(|s: &mut App| s.toggle_theme()))
        .child(icon_button(t, "settings", "settings", "Settings").on_press(|s: &mut App| s.open_settings()));

    let search = row().w(560.0).h(48.0).px(16.0).radius(12.0).items_center().gap(10.0).fill(t.surface)
        .box_shadow(rune::Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 1.0, color: t.edge, inset: false })
        .box_shadow(rune::Shadow { x: 0.0, y: 4.0, blur: 14.0, spread: -3.0, color: Color::BLACK.alpha(0.1), inset: false })
        .child(crate::icons::icon("search", 18.0, t.muted_fg))
        .child(el().grow(1.0).child(
            rune::text_input(&home.search, ty::BODY)
                .key("search")
                .w_full()
                .color(t.ink)
                .placeholder("Search files", t.muted_fg)
                .label("Search files")
                .on_edit(|s: &mut App| s.home_search()),
        ));

    let header = row().w_full().items_center().gap(12.0).px(4.0).pb(12.0)
        .child(label(if archived { "Archived" } else { "Files" }, ty::LABEL, t.ink))
        .child(label(format!("{}", shown.len()), ty::XS, t.muted_fg))
        .child(el().grow(1.0))
        .child(if archived { el() } else { primary(t, "new", "New design").on_press(|s: &mut App| s.create()) });

    let mut grid = row().w_full().flex_wrap().gap(16.0);
    for d in &shown {
        grid = grid.child(tile(t, home, d, home.previews.get(&d.id).map(|(_, p)| p), archived));
    }
    let body = if shown.is_empty() {
        col().w_full().items_center().py(80.0).gap(8.0)
            .child(label(if archived { "Nothing archived" } else { "Design with your agent, or by hand" }, ty::TITLE, t.ink))
            .child(label(if archived { "Archived files show here until you delete them for good." } else { "Make a design here, or point an agent at Sheet's MCP server." }, ty::BODY, t.muted_fg))
    } else {
        grid
    };

    let mut main = col().w_full().max_w(1152.0).px(40.0).pb(80.0).self_center()
        .child(row().w_full().justify_center().pt(48.0).pb(40.0).child(search));
    if let Some(err) = &home.error {
        main = main.child(row().w_full().mb(16.0).px(12.0).py(8.0).radius(12.0).fill(t.destructive.alpha(0.08))
            .child(label(format!("Your files could not be listed: {err} Nothing was changed."), ty::SM, t.destructive)));
    }
    main = main.child(header).child(body);

    col().w_full().h_full().fill(t.background)
        .child(bar)
        .child(col().key("home/scroll").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(main))
}
