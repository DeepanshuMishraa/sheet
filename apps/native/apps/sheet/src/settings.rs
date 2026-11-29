//! Settings: appearance, agents, shortcuts and updates, kept in `settings.json` beside the
//! database so they survive restarts.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use rune::{Color, El, ScrollSpec, col, el, row};
use serde_json::{Value, json};

use crate::theme::{Accent, Theme, ty};
use crate::widgets::{ghost, label, primary};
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
    /// One line per agent or skill folder after the last action.
    pub messages: Vec<String>,
    pub update: Arc<Mutex<UpdateState>>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { section: Section::Appearance, messages: Vec::new(), update: Arc::new(Mutex::new(UpdateState::Idle)) }
    }
}

/// What Settings stores.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Prefs {
    pub theme: ThemeChoice,
    pub accent: Accent,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs { theme: ThemeChoice::System, accent: Accent::Mono }
    }
}

pub fn prefs_path() -> PathBuf {
    sheet_db::default_path().with_file_name("settings.json")
}

impl Prefs {
    pub fn load() -> Prefs {
        let Ok(text) = std::fs::read_to_string(prefs_path()) else { return Prefs::default() };
        let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        Prefs {
            theme: match v["theme"].as_str() {
                Some("light") => ThemeChoice::Light,
                Some("dark") => ThemeChoice::Dark,
                _ => ThemeChoice::System,
            },
            accent: v["accent"].as_str().and_then(Accent::parse).unwrap_or_default(),
        }
    }

    /// Saves; a failure is returned for the status line, and the choice still applies now.
    pub fn save(&self) -> Result<(), String> {
        let theme = match self.theme {
            ThemeChoice::System => "system",
            ThemeChoice::Light => "light",
            ThemeChoice::Dark => "dark",
        };
        let text = serde_json::to_string_pretty(&json!({ "theme": theme, "accent": self.accent.id() })).map_err(|e| e.to_string())?;
        sheet_setup::write_atomic(&prefs_path(), &format!("{text}\n")).map_err(|e| format!("Settings could not be saved ({e}); they apply until Sheet quits."))
    }
}

fn home() -> PathBuf {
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
        if let Err(e) = self.prefs.save()
            && let Some(s) = self.settings.as_mut()
        {
            s.messages = vec![e];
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

fn chip(t: &Theme, key: &str, text: &str, on: bool) -> El {
    ghost(t, key, text).fill(if on { t.surface_2 } else { Color::TRANSPARENT }).border(1.0, if on { t.line } else { Color::TRANSPARENT })
}

fn heading(t: &Theme, title: &str, hint: &str) -> El {
    col().gap(4.0).child(label(title, ty::TITLE, t.ink)).child(label(hint, ty::SM, t.muted_fg).wrap().w_full())
}

fn appearance(t: &Theme, app: &App) -> El {
    let mut themes = row().gap(4.0);
    for (choice, name) in [(ThemeChoice::System, "System"), (ThemeChoice::Light, "Light"), (ThemeChoice::Dark, "Dark")] {
        themes = themes.child(chip(t, &format!("settings/theme/{name}"), name, app.prefs.theme == choice).on_press(move |s: &mut App| s.set_prefs(|p| p.theme = choice)));
    }
    let mut accents = row().gap(8.0).flex_wrap();
    for a in Accent::ALL {
        let on = app.prefs.accent == a;
        accents = accents.child(
            col().key(format!("settings/accent/{}", a.id())).gap(4.0).items_center().focusable(true)
                .child(el().size(28.0, 28.0).radius(14.0).fill(a.swatch(t.dark)).border(if on { 3.0 } else { 1.0 }, if on { t.ink } else { t.line }))
                .child(label(a.id(), ty::XS, if on { t.ink } else { t.muted_fg }))
                .on_press(move |s: &mut App| s.set_prefs(|p| p.accent = a)),
        );
    }
    col().gap(18.0)
        .child(heading(t, "Appearance", "Light, dark, or follow the system. One accent colour marks selection, focus and whatever is live."))
        .child(col().gap(8.0).child(label("Theme", ty::LABEL, t.muted_fg)).child(themes))
        .child(col().gap(8.0).child(label("Accent", ty::LABEL, t.muted_fg)).child(accents))
}

fn agents(t: &Theme, app: &App) -> El {
    let home = home();
    let mut list = col().gap(6.0);
    for agent in sheet_setup::Agent::ALL {
        let connected = sheet_setup::is_installed(agent, &home);
        list = list.child(
            row().w_full().h(40.0).px(12.0).gap(10.0).items_center().radius(8.0).fill(t.well)
                .child(label(agent.label(), ty::MEDIUM, t.ink).grow(1.0))
                .child(label(if connected { "Connected" } else { "" }, ty::XS, t.muted_fg))
                .child(ghost(t, &format!("settings/agent/{}", agent.id()), if connected { "Reconnect" } else { "Connect" }).on_press(move |s: &mut App| s.connect_agent(agent))),
        );
    }
    let server = match &app.server {
        Ok(addr) => format!("Agents reach Sheet at http://{addr}/mcp while this window is open."),
        Err(e) => format!("Sheet's MCP server is not running here ({e}). Agents can still use one started with `sheet-mcp`."),
    };
    col().gap(18.0)
        .child(heading(t, "Agents", &server))
        .child(list)
        .child(col().gap(8.0)
            .child(label("Design skill", ty::LABEL, t.muted_fg))
            .child(label("Installs sheet-design-guide, which teaches agents how to build and check designs here, into every agent's skills folder on this machine.", ty::XS, t.muted_fg).wrap().w_full())
            .child(row().child(primary(t, "settings/skill", "Install skill").on_press(|s: &mut App| s.install_skill()))))
}

fn shortcuts(t: &Theme) -> El {
    let mut list = col().gap(2.0);
    for (keys, what) in [
        ("⌘Z", "Undo"),
        ("⇧⌘Z", "Redo"),
        ("⌘C / ⌘V", "Copy and paste layers"),
        ("⌘D", "Duplicate"),
        ("⌘G / ⇧⌘G", "Group / ungroup"),
        ("] / [", "Bring forward / send backward"),
        ("⌫", "Delete the selection"),
        ("Esc", "Deselect, or leave text editing"),
        ("Double-click", "Edit text in place"),
        ("Space + drag", "Pan"),
        ("⌘+ / ⌘- / ⌘0", "Zoom in / out / fit"),
        ("⌘,", "Settings"),
    ] {
        list = list.child(row().w_full().h(30.0).px(12.0).items_center().radius(6.0).hover(t.hover).child(label(what, ty::SM, t.ink).grow(1.0)).child(label(keys, ty::MONO_SM, t.muted_fg)));
    }
    col().gap(18.0).child(heading(t, "Shortcuts", "What the keyboard does in the editor.")).child(list)
}

fn updates(t: &Theme, app: &App) -> El {
    let state = app.settings.as_ref().and_then(|s| s.update.lock().ok().map(|u| u.clone())).unwrap_or(UpdateState::Idle);
    let line = match &state {
        UpdateState::Idle => "Not checked yet this session.".to_owned(),
        UpdateState::Checking => "Checking…".to_owned(),
        UpdateState::UpToDate { latest } => format!("You're up to date (latest release {latest})."),
        UpdateState::Available { latest, .. } => format!("Sheet {latest} is out."),
        UpdateState::Failed(e) => e.clone(),
    };
    let mut actions = row().gap(6.0).child(primary(t, "settings/update/check", "Check for updates").on_press(|s: &mut App| {
        if let Some(st) = &s.settings {
            check_updates(st.update.clone());
        }
    }));
    if let UpdateState::Available { url, .. } = state {
        actions = actions.child(ghost(t, "settings/update/open", "Open release page").on_press_tx(move |_: &mut App, tx: &mut rune::Tx| {
            let _ = tx.open_url(&url);
        }));
    }
    col().gap(18.0)
        .child(heading(t, "Updates", &format!("This is Sheet {} (native).", env!("CARGO_PKG_VERSION"))))
        .child(label(line, ty::SM, t.ink).wrap().w_full())
        .child(actions)
}

pub fn view(t: &Theme, app: &App, s: &Settings) -> El {
    let mut nav = col().w(200.0).h_full().gap(2.0).padding(12.0).fill(t.surface).border_sides([0.0, 1.0, 0.0, 0.0], t.line).child(label("Settings", ty::LABEL, t.muted_fg).px(10.0).py(8.0));
    for (sec, name) in [(Section::Appearance, "Appearance"), (Section::Agents, "Agents"), (Section::Shortcuts, "Shortcuts"), (Section::Updates, "Updates")] {
        nav = nav.child(ghost(t, &format!("settings/nav/{name}"), name).fill(if s.section == sec { t.hover } else { Color::TRANSPARENT }).on_press(move |a: &mut App| {
            if let Some(st) = a.settings.as_mut() {
                st.section = sec;
                st.messages.clear();
            }
        }));
    }
    nav = nav.child(el().grow(1.0)).child(ghost(t, "settings/close", "Done").on_press(|a: &mut App| a.settings = None));
    let body = match s.section {
        Section::Appearance => appearance(t, app),
        Section::Agents => agents(t, app),
        Section::Shortcuts => shortcuts(t),
        Section::Updates => updates(t, app),
    };
    let mut content = col().w_full().max_w(560.0).gap(16.0).padding(28.0).child(body);
    for m in &s.messages {
        content = content.child(label(m.clone(), ty::XS, t.muted_fg).wrap().w_full());
    }
    el().key("settings-sheet").absolute(0.0, 0.0).w_full().h_full().fill(Color::BLACK.alpha(0.35)).center()
        .on_press(|_: &mut App| {})
        .child(
            row().w(800.0).h(560.0).radius(12.0).fill(t.background).border(1.0, t.line).clip_rounded(12.0)
                .child(nav)
                .child(col().key("settings-body").grow(1.0).h_full().min_w(0.0).scroll(ScrollSpec::default()).child(content)),
        )
}

#[cfg(test)]
mod tests {
    #[test]
    fn versions_compare_numerically() {
        assert!(super::newer("1.10.0", "1.9.2"));
        assert!(super::newer("0.2.0", "0.1.0"));
        assert!(!super::newer("0.1.0", "0.1.0"));
        assert!(!super::newer("", "0.1.0"));
    }
}
