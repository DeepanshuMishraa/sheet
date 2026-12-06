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

#[cfg(target_os = "macos")]
pub fn install_file_menu(app: rune::App<App>) -> rune::App<App> {
    let item = |(id, title, action): FileAction| rune::MenuItem::new(title, action).id(id).menu("File");
    app.menu_item(item(NEW_DESIGN))
        .menu_item(rune::MenuItem::separator().menu("File"))
        .menu_item(item(FIGMA_LINK))
        .menu_item(item(FIGMA_FILE))
}

// Rune's native menu bar is unavailable with Sheet's custom titlebar off macOS.
#[cfg(not(target_os = "macos"))]
pub fn file_button(t: &Theme) -> El {
    crate::widgets::ghost(t, "file/menu", "File").on_press(|app: &mut App| {
        let item = |(id, title, _): FileAction| Item::new(id, title);
        app.open_menu(Menu::new("file/menu", |app, picked, tx| {
            if let Some((_, _, action)) = [NEW_DESIGN, FIGMA_LINK, FIGMA_FILE]
                .into_iter()
                .find(|(id, _, _)| *id == picked)
            {
                action(app, tx);
            }
        })
        .item(item(NEW_DESIGN))
        .separator()
        .item(item(FIGMA_LINK))
        .item(item(FIGMA_FILE)));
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
