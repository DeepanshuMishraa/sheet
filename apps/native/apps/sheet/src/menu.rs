//! Sheet's own menus: a floating panel in the app's look, anchored to the control that opened
//! it or to the pointer, in place of the system's popup menus. One is open at a time
//! (`App::menu`); a press outside it, Escape, or a pick closes it.

use std::rc::Rc;

use rune::{Align, El, Side, Transition, Tx, col, el, row};

use crate::widgets::Felt;
use crate::App;
use crate::icons::icon;
use crate::theme::{Theme, mo, ty};
use crate::widgets::{label, solid_sheet};

/// What the menu hangs from.
#[derive(Clone, Debug, PartialEq)]
pub enum Anchor {
    /// Below the element with this key (a button, a chip).
    Key(String),
    /// At a point in window points (a right-click).
    Point([f32; 2]),
}

impl From<rune::PointerPress> for Anchor {
    fn from(p: rune::PointerPress) -> Self {
        Anchor::Point([p.x, p.y])
    }
}

impl From<&str> for Anchor {
    fn from(k: &str) -> Self {
        Anchor::Key(k.to_owned())
    }
}

/// How an item reads: plain, ticked (the current choice), or destructive (in red).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tone {
    #[default]
    Plain,
    Checked,
    Destructive,
}

#[derive(Clone, Debug)]
pub struct Item {
    pub id: String,
    pub label: String,
    pub icon: Option<&'static str>,
    pub keys: Option<&'static str>,
    pub enabled: bool,
    pub tone: Tone,
}

impl Item {
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Item {
        Item { id: id.into(), label: label.into(), icon: None, keys: None, enabled: true, tone: Tone::Plain }
    }
    pub fn icon(mut self, name: &'static str) -> Item {
        self.icon = Some(name);
        self
    }
    /// The shortcut shown at the right, as an accelerator (`mod+c`).
    pub fn keys(mut self, keys: &'static str) -> Item {
        self.keys = Some(keys);
        self
    }
    pub fn enabled(mut self, on: bool) -> Item {
        self.enabled = on;
        self
    }
    pub fn checked(mut self, on: bool) -> Item {
        if on {
            self.tone = Tone::Checked;
        }
        self
    }
    pub fn destructive(mut self) -> Item {
        self.tone = Tone::Destructive;
        self
    }
}

#[derive(Clone, Debug)]
pub enum Entry {
    Item(Item),
    Separator,
    /// A small caption over the items that follow.
    Heading(String),
}

/// Runs with the picked item's id.
pub type Pick = Rc<dyn Fn(&mut App, &str, &mut Tx)>;

type FileAction = (&'static str, &'static str, fn(&mut App, &mut Tx));

const NEW_DESIGN: FileAction = ("file/new-design", "New Design", |app, tx| {
    app.create();
    crate::tabs::reveal_active(app, tx);
});
const FIGMA_LINK: FileAction = ("file/import-figma-link", "Import Figma Link…", App::show_figma_link_dialog);
const FIGMA_FILE: FileAction = ("file/import-figma-file", "Import Figma File…", App::choose_figma_files);

const PAPER: FileAction = ("file/import-paper", "Import from Paper", |_, tx| {
    tx.read_clipboard::<App>(|s, clipboard, tx| {
        let text = clipboard.text().trim();
        let code = if crate::code_clipboard::looks_like_html(text) { text } else { clipboard.html().unwrap_or(text) };
        if !crate::code_clipboard::looks_like_html(code) {
            let message = "In Paper, select your layers and choose Copy as React CSS. Then try again.";
            match &mut s.screen {
                crate::Screen::Home(h) => h.error = Some(message.into()),
                crate::Screen::Editor(e) => e.status = Some(message.into()),
            }
            return;
        }
        if s.editor().is_none() {
            NEW_DESIGN.2(s, tx);
        }
        s.with_editor(|e, db| { e.paste_html(db, code); });
    });
});
const HTML: FileAction = ("file/import-html", "Import HTML…", |_, tx| {
    tx.open_files(rune::FileDialogOptions { title: "Import HTML".into(), ..Default::default() }.filter("HTML", &["html", "htm"]),
        |s: &mut App, result, tx| {
            match result {
                Ok(Some(paths)) => {
                    if s.editor().is_none() {
                        NEW_DESIGN.2(s, tx);
                    }
                    s.with_editor(|e, db| e.open_code(db, &paths));
                }
                Ok(None) => {}
                Err(error) => match &mut s.screen {
                    crate::Screen::Home(h) => h.error = Some(error.to_string()),
                    crate::Screen::Editor(e) => e.status = Some(error.to_string()),
                },
            }
        });
});
const IMPORTS: [FileAction; 4] = [FIGMA_LINK, FIGMA_FILE, PAPER, HTML];

const FIGMA_IMPORTS: [FileAction; 2] = [FIGMA_LINK, FIGMA_FILE];

/// The home screen's one import: Figma, by link or `.fig` file.
pub fn import_button(t: &Theme) -> El {
    crate::widgets::chip_shell(t, row().key("home/import").h(28.0).px(11.0).gap(7.0).radius(9.0).continuous_corners().items_center().justify_center())
        .focusable(true).label("Import from Figma")
        .child(crate::icons::figma_logo(14.0))
        .child(label("Import from Figma", ty::SM, t.ink))
        .on_press(|s: &mut App| {
            let mut menu = Menu::new("home/import", |s, id, tx| {
                if let Some((_, _, action)) = FIGMA_IMPORTS.into_iter().find(|(key, _, _)| *key == id) {
                    action(s, tx);
                }
            });
            for (id, title, _) in FIGMA_IMPORTS {
                menu = menu.item(Item::new(id, title));
            }
            s.open_menu(menu);
        })
}

#[cfg(target_os = "macos")]
pub fn install_file_menu(app: rune::App<App>) -> rune::App<App> {
    let item = |(id, title, action): FileAction| rune::MenuItem::new(title, action).id(id).menu("File");
    app.menu_item(item(NEW_DESIGN))
        .menu_item(rune::MenuItem::separator().menu("File"))
        .menu_item(item(FIGMA_LINK))
        .menu_item(item(FIGMA_FILE))
        .menu_item(item(PAPER))
        .menu_item(item(HTML))
        .menu_item(item(("file/close-tab", "Close Tab", |s, _| {
            if let Some(id) = s.editor().map(|e| e.design.id.clone()) {
                s.close_tab(&id);
            }
        })))
        .menu_item(item(("file/save-version", "Save Version…", |s, tx| {
            s.with_editor(|e, db| e.toggle_commit(db));
            if s.editor().is_some_and(|e| e.committing) {
                tx.focus("version-name", false);
            }
        })))
        .menu_item(item(("file/export", "Export…", |s, _| {
            s.with_editor(|e, db| e.set_right(db, crate::editor::RightTab::Export));
        })))
        .menu_item(rune::MenuItem::new("Zoom to Fit", |s: &mut App, _| {
            if let Some(e) = s.editor_mut() { e.fit(); }
        }).id("view/fit").menu("View"))
        .menu_item(rune::MenuItem::new("Zoom to Selection", |s: &mut App, _| {
            let Some(e) = s.editor_mut() else { return };
            let Some([x, y, w, h]) = e.selected.as_deref().and_then(|id| e.displayed_rect(id)) else { return };
            let [_, _, vw, vh] = e.viewport;
            let zoom = ((vw - 80.0) / w.max(1.0)).min((vh - 80.0) / h.max(1.0)).clamp(crate::editor::MIN_ZOOM, 1.0);
            e.set_camera([(vw - w * zoom) * 0.5 - x * zoom, (vh - h * zoom) * 0.5 - y * zoom], zoom);
        }).id("view/selection").menu("View"))
        .menu_item(rune::MenuItem::new("Actual Size", |s: &mut App, _| {
            if let Some(e) = s.editor_mut() {
                e.zoom_about([e.viewport[2] * 0.5, e.viewport[3] * 0.5], 1.0 / e.zoom);
            }
        }).id("view/actual-size").menu("View"))
        .menu_item(rune::MenuItem::separator().menu("View"))
        .menu_item(rune::MenuItem::new(RULERS.1, RULERS.2).id(RULERS.0).menu("View"))
        .menu_item(rune::MenuItem::new(PIXEL_GRID.1, PIXEL_GRID.2).id(PIXEL_GRID.0).menu("View"))
        .menu_item(rune::MenuItem::new(TOGGLE_UI.1, TOGGLE_UI.2).id(TOGGLE_UI.0).menu("View"))
        .menu_item(rune::MenuItem::separator().menu("View"))
        .menu_item(rune::MenuItem::new("Play", |s: &mut App, tx| {
            s.with_editor(|e, db| {
                if let Some(frame) = e.play_frame() {
                    e.commit_canvas_text(db);
                    e.start_prototype(frame, tx.clock());
                }
            });
        }).id("view/play").menu("View"))
        .menu_item(rune::MenuItem::new("Group", |s: &mut App, _| {
            s.with_editor(|e, db| e.group(db));
        }).id("object/group").menu("Object"))
        .menu_item(rune::MenuItem::new(FRAME_SELECTION.1, FRAME_SELECTION.2).id(FRAME_SELECTION.0).menu("Object"))
        .menu_item(rune::MenuItem::new("Bring Forward", |s: &mut App, _| {
            s.with_editor(|e, db| e.restack(db, true));
        }).id("object/forward").menu("Object"))
        .menu_item(rune::MenuItem::new("Ungroup", |s: &mut App, _| {
            s.with_editor(|e, db| e.ungroup(db));
        }).id("object/ungroup").menu("Object"))
        .menu_item(rune::MenuItem::new("Align Left", |s: &mut App, _| {
            s.with_editor(|e, db| e.align_in_parent(db, true, 0.0));
        }).id("object/align-left").menu("Object"))
        .menu_item(rune::MenuItem::new("Keyboard Shortcuts", |s: &mut App, _| {
            s.open_settings();
            if let Some(settings) = &mut s.settings {
                settings.section = crate::settings::Section::Shortcuts;
            }
        }).id("help/shortcuts").menu("Help"))
        .menu_item(rune::MenuItem::new(DOCS.1, DOCS.2).id(DOCS.0).menu("Help"))
        .menu_item(rune::MenuItem::new(REPORT_BUG.1, REPORT_BUG.2).id(REPORT_BUG.0).menu("Help"))
}

// View, Object and Help commands shared by the macOS menu bar and the File button elsewhere.
const RULERS: FileAction = ("view/rulers", "Rulers", |s, _| {
    if let Some(e) = s.editor_mut() { e.rulers = !e.rulers; }
});
const PIXEL_GRID: FileAction = ("view/pixel-grid", "Pixel Grid", |s, _| {
    if let Some(e) = s.editor_mut() {
        e.pixel_grid = !e.pixel_grid;
        if e.pixel_grid && e.zoom < crate::editor_view::PIXEL_GRID_ZOOM {
            e.status = Some(format!("The pixel grid shows from {:.0}% zoom. Zoom in to see it.", crate::editor_view::PIXEL_GRID_ZOOM * 100.0));
        }
    }
});
const TOGGLE_UI: FileAction = ("view/toggle-ui", "Show/Hide UI", |s, _| {
    if let Some(e) = s.editor_mut() { e.toggle_ui(); }
});
const FRAME_SELECTION: FileAction = ("object/frame", "Frame Selection", |s, _| s.with_editor(|e, db| e.frame_selection(db)));
const DOCS: FileAction = ("help/docs", "Sheet Documentation", |s, tx| open_link(s, tx, "https://github.com/DeepanshuMishraa/sheet#readme"));
const REPORT_BUG: FileAction = ("help/bug", "Report a Bug…", |s, tx| open_link(s, tx, "https://github.com/DeepanshuMishraa/sheet/issues/new"));
#[cfg(not(target_os = "macos"))]
const MORE: [FileAction; 6] = [RULERS, PIXEL_GRID, TOGGLE_UI, FRAME_SELECTION, DOCS, REPORT_BUG];

fn open_link(s: &mut App, tx: &mut Tx, url: &str) {
    if let Err(err) = tx.open_url(url) {
        let message = format!("Could not open {url} ({err}). Open it in your browser.");
        match s.editor_mut() {
            Some(e) => e.status = Some(message),
            None => eprintln!("{message}"),
        }
    }
}

// Rune's native menu bar is unavailable with Sheet's custom titlebar off macOS.
#[cfg(not(target_os = "macos"))]
pub fn file_button(t: &Theme) -> El {
    crate::widgets::ghost(t, "file/menu", "File").on_press(|app: &mut App| {
        let item = |(id, title, _): FileAction| Item::new(id, title);
        app.open_menu(Menu::new("file/menu", |app, picked, tx| {
            if let Some((_, _, action)) = std::iter::once(NEW_DESIGN).chain(IMPORTS).chain(MORE)
                .find(|(id, _, _)| *id == picked)
            {
                action(app, tx);
            }
        })
        .item(item(NEW_DESIGN))
        .separator()
        .item(item(FIGMA_LINK))
        .item(item(FIGMA_FILE))
        .item(item(PAPER))
        .item(item(HTML))
        .separator()
        .item(item(RULERS))
        .item(item(PIXEL_GRID))
        .item(item(TOGGLE_UI))
        .item(item(FRAME_SELECTION))
        .separator()
        .item(item(DOCS))
        .item(item(REPORT_BUG)));
    })
}

pub struct Menu {
    pub anchor: Anchor,
    pub entries: Vec<Entry>,
    pub pick: Pick,
}

impl Menu {
    pub fn new(anchor: impl Into<Anchor>, pick: impl Fn(&mut App, &str, &mut Tx) + 'static) -> Menu {
        Menu { anchor: anchor.into(), entries: Vec::new(), pick: Rc::new(pick) }
    }
    pub fn item(mut self, item: Item) -> Menu {
        self.entries.push(Entry::Item(item));
        self
    }
    pub fn separator(mut self) -> Menu {
        self.entries.push(Entry::Separator);
        self
    }
    pub fn heading(mut self, title: impl Into<String>) -> Menu {
        self.entries.push(Entry::Heading(title.into()));
        self
    }

    /// The ids of every item, in order.
    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().filter_map(|e| match e {
            Entry::Item(i) => Some(i.id.as_str()),
            _ => None,
        })
    }
}

const POINT_KEY: &str = "menu/point";

/// The open menu, drawn over everything: a clear layer that closes it on a press, the point it
/// hangs from (for a right-click), and the panel.
pub fn view(t: &Theme, menu: &Menu) -> El {
    let (anchor_key, point) = match &menu.anchor {
        Anchor::Key(k) => (k.clone(), None),
        Anchor::Point([x, y]) => (POINT_KEY.to_owned(), Some(el().key(POINT_KEY).absolute(*x, *y).size(1.0, 1.0))),
    };
    let with_icons = menu.entries.iter().any(|e| matches!(e, Entry::Item(i) if i.icon.is_some() || i.tone == Tone::Checked));
    let mut list = col().w_full().padding(4.0).gap(1.0);
    for (n, entry) in menu.entries.iter().enumerate() {
        list = list.child(match entry {
            Entry::Separator => el().w_full().py(4.0).px(6.0).child(el().w_full().h(1.0).fill(t.line)),
            Entry::Heading(title) => row().w_full().h(24.0).px(8.0).pt(4.0).items_center().child(label(title.clone(), ty::XS, t.muted_fg)),
            Entry::Item(item) => item_row(t, item, n, with_icons, menu.pick.clone()),
        });
    }
    // A plain solid surface on every platform, as the ⌘K palette: no lens glass or frost.
    let panel = solid_sheet(t, col().key("menu/panel").min_w(200.0).max_w(300.0).clip_rounded(12.0), 12.0)
        .child(col().key("menu/scroll").w_full().shrink().min_h(0.0).max_h(440.0).scroll(rune::ScrollSpec::default()).child(list))
        .anchored_fit(anchor_key, Side::Bottom, Align::Start, 6.0)
        .animated_changes()
        .transition(Transition::offset(0.0, -4.0).combined(Transition::opacity()))
        .transition_motion(mo::MENU_IN, mo::MENU_OUT)
        .on_press(|_: &mut App| {});
    let mut layer = el().key("menu/layer").absolute(0.0, 0.0).w_full().h_full().on_press(|s: &mut App| s.menu = None).on_secondary_press(
        |s: &mut App, _p: rune::PointerPress, _tx: &mut Tx| s.menu = None,
    );
    if let Some(p) = point {
        layer = layer.child(p);
    }
    layer.child(panel)
}

fn item_row(t: &Theme, item: &Item, n: usize, with_icons: bool, pick: Pick) -> El {
    let ink = match (item.enabled, item.tone) {
        (false, _) => t.muted_fg.alpha(0.5),
        (true, Tone::Destructive) => t.destructive,
        (true, _) => t.ink,
    };
    let mut r = row().key(format!("menu/item/{n}/{}", item.id)).w_full().h(28.0).px(8.0).gap(8.0).radius(8.0).items_center();
    if with_icons {
        let mark = match (item.tone, item.icon) {
            (Tone::Checked, _) => icon("check", 14.0, ink),
            (_, Some(name)) => icon(name, 15.0, if item.tone == Tone::Destructive { ink } else { ink.alpha(0.85) }),
            (_, None) => el().size(15.0, 15.0),
        };
        r = r.child(el().size(16.0, 16.0).center().child(mark));
    }
    r = r.child(label(item.label.clone(), ty::SM, ink).truncate().grow(1.0).min_w(0.0));
    if let Some(k) = item.keys {
        r = r.child(label(chord(k), ty::MONO_XS, t.muted_fg.alpha(if item.enabled { 1.0 } else { 0.5 })));
    }
    if !item.enabled {
        return r;
    }
    let hover = if item.tone == Tone::Destructive { t.destructive.alpha(0.12) } else { t.hover };
    let id = item.id.clone();
    r.felt().hover(hover).press(hover).focusable(true).motion(mo::HOVER).on_press_tx(move |s: &mut App, tx: &mut Tx| {
        s.menu = None;
        pick(s, &id, tx);
    })
}

impl App {
    /// Opens `menu`, closing any other.
    pub fn open_menu(&mut self, menu: Menu) {
        self.menu = Some(menu);
    }
}

/// A shortcut as menus show it.
fn chord(accel: &str) -> String {
    let mac = cfg!(target_os = "macos");
    let s = accel.replace("mod+", if mac { "⌘" } else { "Ctrl+" }).replace("alt+", if mac { "⌥" } else { "Alt+" }).replace("shift+", if mac { "⇧" } else { "Shift+" });
    s.to_uppercase()
}
