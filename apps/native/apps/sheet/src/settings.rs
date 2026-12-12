//! Settings: appearance, agents, shortcuts and updates, kept in `settings.json` beside the
//! database so they survive restarts.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use rune::{Color, El, ScrollSpec, col, el, row};
use serde_json::{Value, json};

use crate::widgets::Felt;
use crate::icons::{agent_tile, icon};
use crate::theme::{Accent, Theme, mo, ty};
use crate::widgets::{Seg, frosted_modal, icon_button, kbd, label, primary, secondary, segmented};
use crate::{App, ThemeChoice};

pub const RELEASES_API: &str = "https://api.github.com/repos/DeepanshuMishraa/sheet/releases/latest";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Appearance,
    Agents,
    Shortcuts,
    Updates,
}

#[derive(Clone, Debug, PartialEq)]
pub enum UpdateState {
    Idle,
    Checking,
    UpToDate { latest: String },
    Available { latest: String, url: String },
    Failed(String),
}

pub struct Settings {
    pub section: Section,
    #[cfg(debug_assertions)]
    extension_setup: Option<String>,
    /// One line per agent or skill folder after the last action.
    pub messages: Vec<String>,
    pub update: Arc<Mutex<UpdateState>>,
    /// Whether each of `Agent::ALL` points at Sheet, read from their config files on a thread
    /// when Settings opens (some are large); `None` until that answers.
    pub connected: Arc<Mutex<Option<[bool; sheet_setup::Agent::ALL.len()]>>>,
    /// The interface size while its slider is held; it applies (and saves) on release, so the
    /// window does not rescale under the pointer mid-drag.
    pub scale_draft: Option<f32>,
    /// What the threads had answered when the window last drew, so a poll redraws only when
    /// an answer arrives rather than on every tick while one is pending.
    seen: (Option<[bool; sheet_setup::Agent::ALL.len()]>, UpdateState),
}

impl Settings {
    pub fn open() -> Settings {
        let connected = Arc::new(Mutex::new(None));
        let slot = connected.clone();
        let _ = std::thread::Builder::new().name("sheet-agents".into()).spawn(move || {
            let home = home();
            let found = sheet_setup::Agent::ALL.map(|a| sheet_setup::is_installed(a, &home));
            if let Ok(mut s) = slot.lock() {
                *s = Some(found);
            }
        });
        Settings { #[cfg(debug_assertions)] extension_setup: None, section: Section::Appearance, messages: Vec::new(), update: Arc::new(Mutex::new(UpdateState::Idle)), connected, scale_draft: None, seen: (None, UpdateState::Idle) }
    }

    /// Whether a thread is still working (the agent check or an update check).
    pub fn busy(&self) -> bool {
        self.connected.lock().is_ok_and(|c| c.is_none()) || self.update.lock().is_ok_and(|u| *u == UpdateState::Checking)
    }

    /// Whether a thread answered since the last call: the only time Settings needs a redraw.
    pub fn arrived(&mut self) -> bool {
        let now = (self.connected.lock().ok().and_then(|c| *c), self.update.lock().map(|u| u.clone()).unwrap_or(UpdateState::Idle));
        if now == self.seen {
            return false;
        }
        self.seen = now;
        true
    }
}

/// What Settings stores.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Prefs {
    pub theme: ThemeChoice,
    pub accent: Accent,
    /// Allow translucent window materials, panels and controls.
    pub vibrancy: bool,
    /// Retained separately so turning vibrancy off preserves the glass preference.
    pub liquid_glass: bool,
    /// Every design's uploads show in each design's Assets tab; off keeps them per design.
    pub global_assets: bool,
    /// The editor's Components panel height, as last dragged.
    pub components_h: f32,
    /// Whether the welcome overlay has been seen (or skipped), so it shows once.
    pub onboarded: bool,
    /// The interface size, as a page zoom: 1 is 100%, within [`UI_SCALE`].
    pub ui_scale: f32,
}

/// The interface sizes Settings offers, smallest to largest; 1 is the default.
pub const UI_SCALE: (f32, f32) = (0.8, 1.5);

/// `k` as an interface size: finite, within [`UI_SCALE`], on a 5% step.
pub fn ui_scale(k: f32) -> f32 {
    if !k.is_finite() {
        return 1.0;
    }
    ((k.clamp(UI_SCALE.0, UI_SCALE.1) * 20.0).round() / 20.0).clamp(UI_SCALE.0, UI_SCALE.1)
}

/// Whether Settings shows the Liquid Glass switch. Off while the glass is unfinished: the
/// stored pref is kept but ignored.
pub const LIQUID_GLASS_SETTING: bool = false;

impl Prefs {
    /// Whether chrome draws liquid glass: the stored pref, while its switch is shown.
    pub fn glass(&self) -> bool {
        LIQUID_GLASS_SETTING && self.liquid_glass
    }

    /// macOS uses per-view materials in a transparent window.
    pub fn window_backdrop(&self) -> rune::WindowBackdrop {
        if self.vibrancy && cfg!(target_os = "windows") {
            rune::WindowBackdrop::Mica
        } else if self.vibrancy && cfg!(target_os = "linux") {
            rune::WindowBackdrop::Blur
        } else {
            rune::WindowBackdrop::None
        }
    }
}

/// The Components panel's height before anyone drags it.
pub const COMPONENTS_H: f32 = 160.0;

impl Default for Prefs {
    fn default() -> Self {
        Prefs { theme: ThemeChoice::System, accent: Accent::Mono, vibrancy: true, liquid_glass: true, global_assets: false, components_h: COMPONENTS_H, onboarded: false, ui_scale: 1.0 }
    }
}

pub fn prefs_path() -> PathBuf {
    sheet_db::default_path().with_file_name("settings.json")
}

impl Prefs {
    pub fn load() -> Prefs {
        Prefs::load_at(&prefs_path())
    }

    pub fn load_at(path: &std::path::Path) -> Prefs {
        let Ok(text) = std::fs::read_to_string(path) else { return Prefs::default() };
        let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        Prefs {
            theme: match v["theme"].as_str() {
                Some("light") => ThemeChoice::Light,
                Some("dark") => ThemeChoice::Dark,
                _ => ThemeChoice::System,
            },
            accent: v["accent"].as_str().and_then(Accent::parse).unwrap_or_default(),
            vibrancy: v["vibrancy"].as_bool().unwrap_or(true),
            liquid_glass: v["liquidGlass"].as_bool().unwrap_or(true),
            global_assets: v["globalAssets"].as_bool().unwrap_or(false),
            components_h: v["componentsHeight"].as_f64().map(|x| x as f32).filter(|x| x.is_finite() && *x > 0.0).unwrap_or(COMPONENTS_H),
            onboarded: v["onboarded"].as_bool().unwrap_or(false),
            ui_scale: v["uiScale"].as_f64().map_or(1.0, |k| ui_scale(k as f32)),
        }
    }

    /// Saves; a failure is returned for the status line, and the choice still applies now.
    pub fn save_at(&self, path: &std::path::Path) -> Result<(), String> {
        let theme = match self.theme {
            ThemeChoice::System => "system",
            ThemeChoice::Light => "light",
            ThemeChoice::Dark => "dark",
        };
        let text = serde_json::to_string_pretty(&json!({ "theme": theme, "accent": self.accent.id(), "vibrancy": self.vibrancy, "liquidGlass": self.liquid_glass, "globalAssets": self.global_assets, "componentsHeight": self.components_h.round(), "onboarded": self.onboarded, "uiScale": self.ui_scale })).map_err(|e| e.to_string())?;
        sheet_setup::write_atomic(path, &format!("{text}\n")).map_err(|e| format!("Settings could not be saved ({e}); they apply until Sheet quits."))
    }
}

pub(crate) fn home() -> PathBuf {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_default()
}

/// Asks GitHub for the latest release on a thread; `state` holds the answer.
pub fn check_updates(state: Arc<Mutex<UpdateState>>) {
    if let Ok(mut s) = state.lock() {
        *s = UpdateState::Checking;
    }
    let _ = std::thread::Builder::new().name("sheet-updates".into()).spawn(move || {
        let result = (|| -> Result<UpdateState, String> {
            let agent = ureq::AgentBuilder::new().timeout(std::time::Duration::from_secs(10)).user_agent("sheet-native").build();
            let v: Value = agent.get(RELEASES_API).call().map_err(|e| format!("Could not reach GitHub ({e}). Check your connection and try again."))?.into_json().map_err(|e| e.to_string())?;
            let latest = v["tag_name"].as_str().unwrap_or("").trim_start_matches('v').to_owned();
            let url = v["html_url"].as_str().unwrap_or("https://github.com/DeepanshuMishraa/sheet/releases").to_owned();
            Ok(if newer(&latest, env!("CARGO_PKG_VERSION")) { UpdateState::Available { latest, url } } else { UpdateState::UpToDate { latest } })
        })();
        if let Ok(mut s) = state.lock() {
            *s = result.unwrap_or_else(UpdateState::Failed);
        }
    });
}

/// Whether version `a` is newer than `b` (dotted numbers; anything else compares as 0).
pub fn newer(a: &str, b: &str) -> bool {
    let parts = |v: &str| v.split(['.', '-']).take(3).map(|p| p.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    parts(a) > parts(b)
}

impl App {
    pub fn set_prefs(&mut self, f: impl FnOnce(&mut Prefs)) {
        f(&mut self.prefs);
        self.theme_choice = self.prefs.theme;
        let global = self.prefs.global_assets;
        let crate::App { db, screen, background, .. } = self;
        if let Ok(db) = db {
            let open = match screen {
                crate::Screen::Editor(ed) => Some(ed),
                crate::Screen::Home(_) => None,
            };
            for ed in background.iter_mut().chain(open).filter(|ed| ed.global_assets != global) {
                ed.global_assets = global;
                ed.refresh_assets(db);
            }
        }
        let Some(path) = &self.prefs_file else { return };
        if let Err(e) = self.prefs.save_at(path) {
            match (self.settings.as_mut(), &mut self.screen) {
                (Some(s), _) => s.messages = vec![e],
                (None, crate::Screen::Editor(ed)) => ed.status = Some(e),
                (None, crate::Screen::Home(_)) => {}
            }
        }
    }

    fn mcp_url(&self) -> String {
        let addr = match &self.server {
            Ok(a) => a.to_string(),
            Err(_) => sheet_server::DEFAULT_ADDR.to_owned(),
        };
        format!("http://{addr}/mcp")
    }

    pub fn connect_agent(&mut self, agent: sheet_setup::Agent) {
        let url = self.mcp_url();
        let line = match sheet_setup::install_agent(agent, &url, &home()) {
            Ok((path, sheet_setup::Installed::AlreadyInstalled)) => format!("{} was already connected ({}).", agent.label(), path.display()),
            Ok((path, sheet_setup::Installed::Updated)) => format!("{} now points at {url} ({}). Restart it to pick this up.", agent.label(), path.display()),
            Ok((path, sheet_setup::Installed::Installed)) => format!("{} is connected ({}). Restart it to pick this up.", agent.label(), path.display()),
            Err(e) => e.to_string(),
        };
        if let Some(s) = self.settings.as_mut() {
            s.messages = vec![line];
            if let Ok(mut c) = s.connected.lock()
                && let Some(found) = c.as_mut()
                && let Some(i) = sheet_setup::Agent::ALL.iter().position(|a| *a == agent)
            {
                found[i] = sheet_setup::is_installed(agent, &home());
            }
        }
    }

    pub fn install_skill(&mut self) {
        let lines = sheet_setup::install_skill(&home())
            .into_iter()
            .map(|r| match r.status {
                sheet_setup::SkillStatus::Installed => format!("{}: installed", r.label),
                sheet_setup::SkillStatus::Updated => format!("{}: updated", r.label),
                sheet_setup::SkillStatus::Skipped => format!("{}: not on this machine", r.label),
                sheet_setup::SkillStatus::Failed(e) => format!("{}: {e}", r.label),
            })
            .collect();
        if let Some(s) = self.settings.as_mut() {
            s.messages = lines;
        }
    }
}

/// A page's title and what it is for.
fn heading(t: &Theme, title: &str, hint: &str) -> El {
    col().w_full().gap(4.0).pb(18.0).pr(32.0)
        .child(label(title, rune::TextStyle { size: 20.0, ..ty::TITLE }, t.ink))
        .child(label(hint, ty::SM, t.muted_fg).wrap().w_full())
}

/// Rows on one card, split by inset hairlines, as macOS groups its settings.
fn group(t: &Theme, rows: Vec<El>) -> El {
    let mut card = col().w_full().radius(12.0).continuous_corners()
        // White on the light sheet's grey, as System Settings groups; a lifted tint in dark.
        .fill(if t.dark { Color::WHITE.alpha(0.05) } else { Color::WHITE })
        .border(1.0, t.edge);
    let last = rows.len().saturating_sub(1);
    for (k, r) in rows.into_iter().enumerate() {
        card = card.child(r);
        if k != last {
            card = card.child(el().w_full().px(14.0).child(el().w_full().h(1.0).fill(t.line.alpha(0.7))));
        }
    }
    col().w_full().pb(16.0).child(card)
}

/// A settings row: what it is on the left, its control on the right.
fn setting(t: &Theme, title: &str, hint: &str, control: El) -> El {
    row().w_full().min_h(52.0).px(14.0).py(10.0).gap(16.0).items_center()
        .child(col().grow(1.0).min_w(0.0).gap(2.0).child(label(title, ty::MEDIUM, t.ink)).child(label(hint, ty::XS, t.muted_fg).wrap().w_full()))
        .child(control)
}

/// The interface size: a slider from 80% to 150% and a reset to 100%. While held it shows the
/// size it will be; the window rescales once, on release.
fn interface_size(t: &Theme, app: &App) -> El {
    let (lo, hi) = UI_SCALE;
    let k = app.settings.as_ref().and_then(|s| s.scale_draft).unwrap_or(app.prefs.ui_scale);
    let slider = crate::widgets::slider(t, "settings/ui-scale", "Size", format!("{}%", (k * 100.0).round()), (k - lo) / (hi - lo), move |s: &mut App, v, phase, _| {
        let k = ui_scale(lo + v * (hi - lo));
        match phase {
            crate::widgets::Slide::Moving => {
                if let Some(st) = s.settings.as_mut() {
                    st.scale_draft = Some(k);
                }
            }
            crate::widgets::Slide::Done { cancelled } => {
                if let Some(st) = s.settings.as_mut() {
                    st.scale_draft = None;
                }
                if !cancelled {
                    s.set_prefs(|p| p.ui_scale = k);
                }
            }
        }
    });
    let default = (k - 1.0).abs() < 0.001;
    let reset = crate::widgets::icon_button(t, "settings/ui-scale/reset", "reset", "Reset to 100%")
        .opacity(if default { 0.35 } else { 1.0 })
        .on_press(|s: &mut App| s.set_prefs(|p| p.ui_scale = 1.0));
    row().w(260.0).gap(6.0).items_end().child(el().grow(1.0).min_w(0.0).child(slider)).child(reset)
}

#[cfg(debug_assertions)]
fn unpack_extension(dir: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    macro_rules! bundle {
        ($($file:literal),*) => {
            $(std::fs::write(dir.join($file), include_bytes!(concat!("../../../../../extensions/browser-capture/", $file)))?;)*
        };
    }
    bundle!("manifest.json", "capture.js", "popup.html", "popup.js");
    Ok(())
}

#[cfg(debug_assertions)]
fn show_extension(app: &mut App) {
    let Some(settings) = app.settings.as_mut() else { return };
    let dir = prefs_path().with_file_name("Sheet Capture");
    if let Err(error) = unpack_extension(&dir) {
        settings.extension_setup = Some(format!("Could not unpack the extension ({error}). Check the Sheet data folder."));
        return;
    }
    let reveal = if cfg!(target_os = "macos") { "open" } else if cfg!(windows) { "explorer" } else { "xdg-open" };
    let _ = std::process::Command::new(reveal).arg(&dir).spawn();
    settings.extension_setup = Some(format!("Open chrome://extensions, turn on Developer mode and choose Load unpacked. Select {}.", dir.display()));
}

fn chrome_extension(t: &Theme, _app: &App) -> El {
    static STORE: rune::Icon = rune::Icon::svg("chrome-web-store", include_str!("../icons/chrome-web-store.svg"));
    #[cfg(debug_assertions)]
    let control = secondary(t, "settings/chrome", "Load unpacked…").on_press(show_extension);
    #[cfg(not(debug_assertions))]
    let control = label("Coming soon", ty::SM, t.muted_fg);
    let info = col().grow(1.0).min_w(0.0).gap(2.0)
        .child(label("Chrome extension", ty::MEDIUM, t.ink))
        .child(label("Capture the visible part of a website as editable layers in a new design.", ty::XS, t.muted_fg).wrap().w_full());
    #[cfg(debug_assertions)]
    let info = info.children(_app.settings.as_ref().and_then(|s| s.extension_setup.as_ref())
        .map(|hint| label(hint.clone(), ty::XS, t.muted_fg).wrap().w_full()));
    row().w_full().min_h(52.0).px(14.0).py(10.0).gap(12.0).items_center()
        .child(rune::icon(&STORE, 26.0)).child(info).child(control)
}

fn set_vibrancy(app: &mut App, on: bool, tx: &mut rune::Tx) {
    app.set_prefs(|p| p.vibrancy = on);
    if cfg!(target_os = "macos") {
        tx.set_window_transparent(on);
    } else {
        tx.set_window_backdrop(app.prefs.window_backdrop());
        // Rune enables transparency for supported backdrops, but clearing one leaves it on.
        if !on {
            tx.set_window_transparent(false);
        }
    }
}

fn general(t: &Theme, app: &App) -> El {
    let chosen = match app.prefs.theme {
        ThemeChoice::System => "system",
        ThemeChoice::Light => "light",
        ThemeChoice::Dark => "dark",
    };
    let themes = el().w(240.0).child(segmented(
        t,
        "settings/theme",
        vec![
            Seg { id: "system".into(), icon: None, label: "System".into(), help: None },
            Seg { id: "light".into(), icon: Some("sun"), label: "Light".into(), help: None },
            Seg { id: "dark".into(), icon: Some("moon"), label: "Dark".into(), help: None },
        ],
        chosen,
        |s: &mut App, id, tx: &mut rune::Tx| {
            let choice = match id {
                "light" => ThemeChoice::Light,
                "dark" => ThemeChoice::Dark,
                _ => ThemeChoice::System,
            };
            s.set_prefs(|p| p.theme = choice);
            tx.set_color_scheme(choice.scheme());
        },
    ));
    let mut accents = row().gap(8.0);
    for a in Accent::ALL {
        let on = app.prefs.accent == a;
        accents = accents.child(
            el().key(format!("settings/accent/{}", a.id())).size(22.0, 22.0).radius(12.0).center().focusable(true).felt().press_scale(0.9).motion(mo::HOVER)
                .fill(a.swatch(t.dark))
                .border(1.0, t.edge)
                .help(a.id())
                .child(if on { icon("check", 12.0, if a == Accent::Mono { t.accent_fg } else { Color::WHITE }) } else { el() })
                .on_press(move |s: &mut App| s.set_prefs(|p| p.accent = a)),
        );
    }
    let vibrancy = crate::widgets::switch(t, "settings/vibrancy", app.prefs.vibrancy, set_vibrancy)
        .role("switch").label("Vibrancy").checked(app.prefs.vibrancy)
        .on_press(|s: &mut App, tx: &mut rune::Tx| {
            // The switch's drag handler already handles pointer taps.
            if tx.press_point().is_none() {
                set_vibrancy(s, !s.prefs.vibrancy, tx);
            }
        });
    let mut rows = vec![
        setting(t, "Appearance", "Light, dark, or follow the system.", themes),
        setting(t, "Accent", "Marks selection, focus and whatever is live.", accents),
        setting(t, "Vibrancy", "Turn off for solid backgrounds, panels and toolbars.", vibrancy),
        setting(t, "Interface size", "Scales every panel, control and label. Applies when you let go.", interface_size(t, app)),
    ];
    // Liquid Glass is unfinished: its switch stays hidden until it is (see `LIQUID_GLASS_SETTING`).
    if LIQUID_GLASS_SETTING {
        let liquid = app.prefs.liquid_glass;
        rows.push(setting(t, "Liquid Glass", "Glass toolbars, tabs and controls over the window's vibrancy. Turn off for solid ones.",
            crate::widgets::switch(t, "settings/liquid-glass", liquid, |s, on, _| s.set_prefs(|p| p.liquid_glass = on))));
    }
    let shared = crate::widgets::switch(t, "settings/global-assets", app.prefs.global_assets, |s, on, _| s.set_prefs(|p| p.global_assets = on));
    let library = group(t, vec![setting(t, "Shared assets", "Show every design's uploads in each design's Assets tab. Off keeps them with the design they were added to.", shared), chrome_extension(t, app)]);
    col().w_full()
        .child(heading(t, "General", "How Sheet looks.").pb(12.0))
        .child(group(t, rows))
        .child(heading(t, "Assets", "Manage uploads and browser captures.").pb(12.0))
        .child(library.pb(0.0))
}

fn agents(t: &Theme, app: &App) -> El {
    let found = app.settings.as_ref().and_then(|s| s.connected.lock().ok().and_then(|c| *c));
    let mut list = Vec::new();
    for (i, agent) in sheet_setup::Agent::ALL.into_iter().enumerate() {
        let connected = found.map(|f| f[i]);
        let button = if connected == Some(true) { secondary(t, &format!("settings/agent/{}", agent.id()), "Reconnect") } else { primary(t, &format!("settings/agent/{}", agent.id()), "Connect") };
        let status = match connected {
            Some(true) => "Connected",
            Some(false) => "Not connected",
            None => "Checking…",
        };
        list.push(
            row().w_full().h(48.0).px(14.0).gap(10.0).items_center()
                .child(el().size(8.0, 8.0).radius(4.0).fill(if connected == Some(true) { t.success } else { t.input }))
                .child(agent_tile(agent, 26.0, t.dark))
                .child(label(agent.label(), ty::MEDIUM, t.ink).grow(1.0))
                .child(label(status, ty::XS, t.muted_fg))
                .child(button.on_press(move |s: &mut App| s.connect_agent(agent))),
        );
    }
    let server = match &app.server {
        Ok(addr) => format!("Agents reach Sheet at http://{addr}/mcp while Sheet is open. Connect writes that address into each agent's settings."),
        Err(e) => format!("Sheet's MCP server is not running here ({e}). Agents can still use one started with `sheet-mcp`."),
    };
    col().w_full()
        .child(heading(t, "Agents", &server))
        .child(group(t, list))
        .child(group(t, vec![setting(t, "Design skill", "Teaches agents how to build and check designs here. Installs into every agent's skills folder on this machine.", secondary(t, "settings/skill", "Install skill").on_press(|s: &mut App| s.install_skill()))]))
}

fn shortcuts(t: &Theme) -> El {
    let mut list = Vec::new();
    for (keys, what) in [
        ("⌘K", "Search designs"),
        ("⌘S", "Save version"),
        ("⌘W", "Close the design tab"),
        ("V", "Select"),
        ("H", "Hand"),
        ("F", "Add a frame"),
        ("⌘Z", "Undo"),
        ("⇧⌘Z", "Redo"),
        ("⌘C  ⌘V", "Copy and paste layers, or paste HTML"),
        ("⌘D", "Duplicate"),
        ("⌘G  ⇧⌘G", "Group and ungroup"),
        ("]  [", "Bring forward and send backward"),
        ("⌫", "Delete the selection"),
        ("⌘B  ⌘I  ⌘U", "Bold, italic, underline text"),
        ("⌥⌘L  ⌥⌘T  ⌥⌘R", "Align text left, centre, right"),
        ("⇧⌘>  ⇧⌘<", "Text size up, down (⌥ for 10)"),
        ("⌘ right-click", "Pick any layer under the pointer"),
        ("Esc", "Deselect, or leave text editing"),
        ("Space", "Hold and drag to pan"),
        ("⌘+  ⌘-  ⌘0", "Zoom in, out, to fit"),
        ("⌘,", "Settings"),
    ] {
        list.push(
            row().role("none").w_full().h(36.0).px(14.0).items_center()
                .child(el().role("term").grow(1.0).child(label(what, ty::SM, t.ink)))
                .child(kbd(t, keys).role("definition")),
        );
    }
    col().w_full()
        .child(heading(t, "Shortcuts", "Double-click text on the canvas to edit it in place; drag a field's label to scrub its number; right-click a layer for everything else."))
        .child(group(t, list).role("description-list").label("Keyboard shortcuts"))
}

fn about(t: &Theme, app: &App) -> El {
    let state = app.settings.as_ref().and_then(|s| s.update.lock().ok().map(|u| u.clone())).unwrap_or(UpdateState::Idle);
    let line = match &state {
        UpdateState::Idle => "Not checked yet.".to_owned(),
        UpdateState::Checking => "Checking…".to_owned(),
        UpdateState::UpToDate { latest } => format!("Up to date. The latest release is {latest}."),
        UpdateState::Available { latest, .. } => format!("Sheet {latest} is out."),
        UpdateState::Failed(e) => e.clone(),
    };
    let control = match state {
        UpdateState::Available { url, .. } => primary(t, "settings/update/open", "Download").on_press(move |_: &mut App, tx: &mut rune::Tx| {
            let _ = tx.open_url(&url);
        }),
        _ => secondary(t, "settings/update/check", "Check now").on_press(|s: &mut App| {
            if let Some(st) = &s.settings {
                check_updates(st.update.clone());
            }
        }),
    };
    col().w_full()
        .child(heading(t, "About", &format!("Sheet {}. Your designs live in one SQLite file on this machine.", env!("CARGO_PKG_VERSION"))))
        .child(group(t, vec![setting(t, "Updates", &line, control), setting(t, "Data", &sheet_db::default_path().display().to_string(), el())]))
}

pub fn view(t: &Theme, app: &App, s: &Settings) -> El {
    // A sidebar, as System Settings has: part of the sheet, a shade apart and split from the page
    // by a hairline. Each page wears a coloured glossy tile; the page on screen sits on a quiet
    // selection fill.
    let tint = |hex: &str| rune::color::hex(hex).unwrap_or(t.accent);
    let mut nav = col().w(204.0).h_full().gap(2.0).padding(10.0).pt(18.0)
        .fill(if t.dark { Color::WHITE.alpha(0.025) } else { Color::BLACK.alpha(0.025) })
        .child(label("Settings", ty::LABEL, t.muted_fg).px(8.0).pb(8.0));
    for (sec, name, glyph, hue) in [
        (Section::Appearance, "General", "appearance", "#8e8e93"),
        (Section::Agents, "Agents", "bot", "#7c5cff"),
        (Section::Shortcuts, "Shortcuts", "keyboard", "#30a46c"),
        (Section::Updates, "About", "info", "#0a84ff"),
    ] {
        let on = s.section == sec;
        let base = row().key(format!("settings/nav/{name}")).w_full().h(32.0).px(6.0).gap(9.0).radius(8.0).continuous_corners().items_center().focusable(true).felt().press_scale(mo::PRESS).motion(mo::HOVER);
        let item = if on { base.fill(if t.dark { Color::WHITE.alpha(0.1) } else { Color::BLACK.alpha(0.07) }) } else { base.hover(t.hover) };
        let tile = crate::theme::gloss(t, tint(hue), el().size(22.0, 22.0).radius(6.0).continuous_corners().center()).child(icon(glyph, 13.0, Color::WHITE));
        nav = nav.child(
            item.child(tile)
                .child(label(name, ty::MEDIUM, t.ink))
                .on_press(move |a: &mut App| {
                    if let Some(st) = a.settings.as_mut() {
                        st.section = sec;
                        st.messages.clear();
                    }
                }),
        );
    }
    let body = match s.section {
        Section::Appearance => general(t, app),
        Section::Agents => agents(t, app),
        Section::Shortcuts => shortcuts(t),
        Section::Updates => about(t, app),
    };
    let mut content = col().w_full().px(24.0).pt(22.0).pb(24.0).child(body);
    if !s.messages.is_empty() {
        let mut notes = col().w_full().gap(4.0).px(12.0).py(10.0).radius(10.0).continuous_corners().fill(t.field).border(1.0, t.field_edge);
        for m in &s.messages {
            notes = notes.child(label(m.clone(), ty::XS, t.muted_fg).wrap().w_full());
        }
        content = content.child(notes);
    }
    // Switching sections swaps the page at once; only the sheet itself fades in and out. The
    // dialog sheet (`frosted_modal`) is the surface behind it.
    let panel = row().w(760.0).h(540.0).instant_changes()
        .child(nav)
        .child(el().w(1.0).h_full().fill(t.line))
        .child(
            el().grow(1.0).h_full().min_w(0.0)
                .child(col().key("settings-body").w_full().h_full().scroll(ScrollSpec::default()).child(content))
                .child(icon_button(t, "settings/close", "close", "Close  Esc").pin(None, Some(6.0), Some(6.0), None).on_press(|a: &mut App| a.settings = None)),
        );
    frosted_modal(t, "settings", panel, |a: &mut App| a.settings = None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(debug_assertions)]
    #[test]
    fn unpacked_extension_has_a_complete_popup() {
        let dir = std::env::temp_dir().join(sheet_model::new_id("sheet-capture"));
        unpack_extension(&dir).expect("unpack");
        let manifest: Value = serde_json::from_slice(&std::fs::read(dir.join("manifest.json")).expect("manifest")).expect("json");
        let popup = std::fs::read_to_string(dir.join(manifest["action"]["default_popup"].as_str().expect("popup"))).expect("html");
        for script in ["capture.js", "popup.js"] {
            assert!(popup.contains(script) && dir.join(script).is_file());
        }
        std::fs::remove_dir_all(dir).expect("clean test folder");
    }

    #[test]
    fn shortcuts_expose_actions_and_key_bindings_as_pairs() {
        let mut rt = rune::Runtime::new(
            (),
            |_, _| shortcuts(&Theme::light()),
            (550.0, 1000.0),
            rune::Env::default(),
        );
        rt.frame(0.0);
        let tree = rt.accessibility_json();
        let list = tree["children"].as_array().expect("accessibility children")
            .iter().find(|node| node["role"] == "description-list").expect("shortcuts list");
        let entries = list["children"].as_array().expect("shortcuts entries");
        assert_eq!(list["name"], "Keyboard shortcuts");
        assert_eq!(entries.len() % 2, 0);
        for pair in entries.chunks_exact(2) {
            assert_eq!(pair[0]["role"], "term");
            assert_eq!(pair[1]["role"], "definition");
        }
        assert_eq!(entries[0]["children"][0]["name"], "Search designs");
        assert_eq!(entries[1]["children"][0]["name"], "⌘K");
    }

    #[test]
    fn vibrancy_switch_updates_the_editor_and_saves_both_states() {
        let dir = tempfile::tempdir().expect("settings folder");
        let path = dir.path().join("settings.json");
        std::fs::write(&path, r#"{"theme":"dark","liquidGlass":false}"#).expect("older settings");
        let mut app = App::init_at(dir.path().join("sheet.db"), true);
        assert!(app.prefs.vibrancy);
        app.create();
        app.open_settings();
        let mut rt = rune::Runtime::new(app, crate::view, (1100.0, 760.0), rune::Env::default());
        rt.frame(0.0);
        for (time, enabled) in [(0.5, false), (1.0, true)] {
            rt.frame(time);
            if enabled {
                rt.update(|_, tx| tx.focus("settings/vibrancy", true));
                rt.frame(time + 0.016);
                rt.key(rune::KeyEvent { key: rune::Key::Text(" ".into()), mods: rune::Mods::default() });
            } else {
                let (x, y) = rt.find("settings/vibrancy").expect("Vibrancy switch");
                rt.pointer_down(x, y);
                rt.frame(time + 0.016);
                rt.pointer_up(x, y);
            }
            rt.frame(time + 0.032);
            let theme = rt.state.view_theme.get();
            assert_eq!(theme.vibrancy, enabled);
            assert_eq!(!rt.system_materials().is_empty(), enabled && cfg!(target_os = "macos"));
            if !enabled {
                assert_eq!(theme.pane(theme.canvas), theme.canvas);
                assert_eq!(rt.state.prefs.window_backdrop(), rune::WindowBackdrop::None);
            }
            let saved = Prefs::load_at(&path);
            assert_eq!(saved.vibrancy, enabled);
            assert!(!saved.liquid_glass);
        }
    }

    #[test]
    fn the_interface_size_rounds_clamps_and_saves() {
        assert_eq!(ui_scale(1.0), 1.0);
        assert_eq!(ui_scale(1.12), 1.1);
        assert_eq!(ui_scale(9.0), UI_SCALE.1);
        assert_eq!(ui_scale(0.1), UI_SCALE.0);
        assert_eq!(ui_scale(f32::NAN), 1.0);
        let dir = std::env::temp_dir().join(format!("sheet-ui-scale-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("settings.json");
        let prefs = Prefs { ui_scale: 1.25, ..Prefs::default() };
        assert!(prefs.save_at(&path).is_ok());
        assert_eq!(Prefs::load_at(&path).ui_scale, 1.25);
        assert_eq!(Prefs::load_at(&dir.join("missing.json")).ui_scale, 1.0, "no file is 100%");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn versions_compare_numerically() {
        assert!(super::newer("1.10.0", "1.9.2"));
        assert!(super::newer("0.2.0", "0.1.0"));
        assert!(!super::newer("0.1.0", "0.1.0"));
        assert!(!super::newer("", "0.1.0"));
    }
}
