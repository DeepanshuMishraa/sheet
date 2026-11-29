//! Settings: appearance, agents, shortcuts and updates, kept in `settings.json` beside the
//! database so they survive restarts.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use rune::{Color, El, ScrollSpec, col, el, row};
use serde_json::{Value, json};

use crate::icons::icon;
use crate::theme::{Accent, Theme, mo, ty};
use crate::widgets::{Seg, icon_button, kbd, label, modal, primary, secondary, segmented};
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
    /// Whether each of `Agent::ALL` points at Sheet, read from their config files on a thread
    /// when Settings opens (some are large); `None` until that answers.
    pub connected: Arc<Mutex<Option<[bool; sheet_setup::Agent::ALL.len()]>>>,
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
        Settings { section: Section::Appearance, messages: Vec::new(), update: Arc::new(Mutex::new(UpdateState::Idle)), connected }
    }

    /// Whether the agent status check is still running.
    pub fn checking_agents(&self) -> bool {
        self.connected.lock().is_ok_and(|c| c.is_none())
    }
}

/// What Settings stores.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Prefs {
    pub theme: ThemeChoice,
    pub accent: Accent,
    /// How much of the desktop shows through the window's material (macOS): 0 is solid,
    /// 1 is the system material alone.
    pub vibrancy: f32,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs { theme: ThemeChoice::System, accent: Accent::Mono, vibrancy: 1.0 }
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
            vibrancy: v["vibrancy"].as_f64().map(|x| (x as f32).clamp(0.0, 1.0)).unwrap_or(1.0),
        }
    }

    /// Saves; a failure is returned for the status line, and the choice still applies now.
    pub fn save(&self) -> Result<(), String> {
        let theme = match self.theme {
            ThemeChoice::System => "system",
            ThemeChoice::Light => "light",
            ThemeChoice::Dark => "dark",
        };
        let text = serde_json::to_string_pretty(&json!({ "theme": theme, "accent": self.accent.id(), "vibrancy": self.vibrancy })).map_err(|e| e.to_string())?;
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

fn heading(t: &Theme, title: &str, hint: &str) -> El {
    col().w_full().gap(4.0).pb(4.0).child(label(title, ty::TITLE, t.ink)).child(label(hint, ty::SM, t.muted_fg).wrap().w_full())
}

/// A settings row: what it is on the left, its control on the right.
fn setting(t: &Theme, title: &str, hint: &str, control: El) -> El {
    row().w_full().py(12.0).gap(16.0).items_center().border_sides([0.0, 0.0, 1.0, 0.0], t.line)
        .child(col().grow(1.0).min_w(0.0).gap(2.0).child(label(title, ty::MEDIUM, t.ink)).child(label(hint, ty::XS, t.muted_fg).wrap().w_full()))
        .child(control)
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
            Seg { id: "system", icon: None, label: "System".into(), help: None },
            Seg { id: "light", icon: Some("sun"), label: "Light".into(), help: None },
            Seg { id: "dark", icon: Some("moon"), label: "Dark".into(), help: None },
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
            el().key(format!("settings/accent/{}", a.id())).size(22.0, 22.0).radius(12.0).center().focusable(true).press_scale(0.9).motion(mo::HOVER)
                .fill(a.swatch(t.dark))
                .border(1.0, t.edge)
                .help(a.id())
                .child(if on { icon("check", 12.0, if a == Accent::Mono { t.accent_fg } else { Color::WHITE }) } else { el() })
                .on_press(move |s: &mut App| s.set_prefs(|p| p.accent = a)),
        );
    }
    let mut page = col().w_full()
        .child(heading(t, "General", "How Sheet looks."))
        .child(setting(t, "Appearance", "Light, dark, or follow the system.", themes))
        .child(setting(t, "Accent", "Marks selection, focus and whatever is live.", accents));
    // Only macOS draws the material behind the panels; elsewhere they are solid.
    if cfg!(target_os = "macos") {
        let v = app.prefs.vibrancy;
        let slider = crate::widgets::slider(t, "settings/vibrancy", v, |s: &mut App, value, phase, _| {
            // Follow the knob live in 5% steps; write settings.json once, on release.
            let value = (value * 20.0).round() / 20.0;
            match phase {
                crate::widgets::Slide::Done { .. } => s.set_prefs(|p| p.vibrancy = value),
                crate::widgets::Slide::Moving => s.prefs.vibrancy = value,
            }
        });
        let control = row().gap(10.0).items_center().child(el().w(200.0).child(slider)).child(label(format!("{}%", (v * 100.0).round()), ty::MONO_SM, t.muted_fg).w(36.0));
        page = page.child(setting(t, "Vibrancy", "How much of the desktop shows through the side panels.", control));
    }
    page
}

fn agents(t: &Theme, app: &App) -> El {
    let found = app.settings.as_ref().and_then(|s| s.connected.lock().ok().and_then(|c| *c));
    let mut list = col().w_full();
    for (i, agent) in sheet_setup::Agent::ALL.into_iter().enumerate() {
        let connected = found.map(|f| f[i]);
        let button = if connected == Some(true) { secondary(t, &format!("settings/agent/{}", agent.id()), "Reconnect") } else { primary(t, &format!("settings/agent/{}", agent.id()), "Connect") };
        let status = match connected {
            Some(true) => "Connected",
            Some(false) => "Not connected",
            None => "Checking…",
        };
        list = list.child(
            row().w_full().py(10.0).gap(10.0).items_center().border_sides([0.0, 0.0, 1.0, 0.0], t.line)
                .child(el().size(8.0, 8.0).radius(4.0).fill(if connected == Some(true) { t.success } else { t.input }))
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
        .child(list)
        .child(setting(t, "Design skill", "Teaches agents how to build and check designs here. Installs into every agent's skills folder on this machine.", secondary(t, "settings/skill", "Install skill").on_press(|s: &mut App| s.install_skill())))
}

fn shortcuts(t: &Theme) -> El {
    let mut list = col().w_full();
    for (keys, what) in [
        ("V", "Select"),
        ("H", "Hand"),
        ("F", "Add a frame"),
        ("⌘Z", "Undo"),
        ("⇧⌘Z", "Redo"),
        ("⌘C  ⌘V", "Copy and paste layers"),
        ("⌘D", "Duplicate"),
        ("⌘G  ⇧⌘G", "Group and ungroup"),
        ("]  [", "Bring forward and send backward"),
        ("⌫", "Delete the selection"),
        ("Esc", "Deselect, or leave text editing"),
        ("Space", "Hold and drag to pan"),
        ("⌘+  ⌘-  ⌘0", "Zoom in, out, to fit"),
        ("⌘,", "Settings"),
    ] {
        list = list.child(row().w_full().h(36.0).items_center().border_sides([0.0, 0.0, 1.0, 0.0], t.line).child(label(what, ty::SM, t.ink).grow(1.0)).child(kbd(t, keys)));
    }
    col().w_full().child(heading(t, "Shortcuts", "Double-click text on the canvas to edit it in place; right-click a layer for everything else.")).child(list)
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
        UpdateState::Available { url, .. } => primary(t, "settings/update/open", "Download").on_press_tx(move |_: &mut App, tx: &mut rune::Tx| {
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
        .child(setting(t, "Updates", &line, control))
        .child(setting(t, "Data", &sheet_db::default_path().display().to_string(), el()))
}

pub fn view(t: &Theme, app: &App, s: &Settings) -> El {
    let mut nav = col().w(196.0).h_full().gap(2.0).padding(10.0).pt(16.0).fill(t.background).border_sides([0.0, 1.0, 0.0, 0.0], t.line);
    for (sec, name, glyph) in [(Section::Appearance, "General", "appearance"), (Section::Agents, "Agents", "bot"), (Section::Shortcuts, "Shortcuts", "keyboard"), (Section::Updates, "About", "info")] {
        let on = s.section == sec;
        nav = nav.child(
            row().key(format!("settings/nav/{name}")).w_full().h(30.0).px(8.0).gap(8.0).radius(8.0).items_center().focusable(true).motion(mo::HOVER)
                .fill(if on { t.hover } else { Color::TRANSPARENT })
                .hover(t.hover)
                .child(icon(glyph, 16.0, if on { t.ink } else { t.muted_fg }))
                .child(label(name, ty::SM, if on { t.ink } else { t.muted_fg }))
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
    let mut content = col().w_full().gap(4.0).px(28.0).pt(24.0).pb(28.0).child(body);
    for m in &s.messages {
        content = content.child(row().w_full().mt(8.0).px(10.0).py(8.0).radius(8.0).fill(t.well).child(label(m.clone(), ty::XS, t.muted_fg).wrap().w_full()));
    }
    // Switching sections swaps the page at once; only the sheet itself fades in and out.
    let panel = row().w(780.0).h(540.0).fill(t.surface).instant_changes()
        .child(nav)
        .child(
            el().grow(1.0).h_full().min_w(0.0)
                .child(col().key("settings-body").w_full().h_full().scroll(ScrollSpec::default()).child(content))
                .child(icon_button(t, "settings/close", "close", "Close  Esc").pin(None, Some(12.0), Some(12.0), None).on_press(|a: &mut App| a.settings = None)),
        );
    modal(t, "settings", panel, |a: &mut App| a.settings = None)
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
