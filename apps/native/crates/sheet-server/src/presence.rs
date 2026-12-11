//! Which agents are working in which design, for the editor's avatars and for each agent's
//! note about the others.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// How long an agent's last touch claims its nodes against another agent.
pub const CLAIM_MS: i64 = 30_000;
/// An agent with no call for this long has left.
pub const IDLE_MS: i64 = 5 * 60_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AgentKind {
    Claude,
    Codex,
    Cursor,
    VsCode,
    Copilot,
    Opencode,
    Antigravity,
    Other,
}

impl AgentKind {
    pub fn from_client(name: &str) -> AgentKind {
        let n = name.to_ascii_lowercase();
        if n.contains("claude") {
            AgentKind::Claude
        } else if n.contains("codex") || n.contains("openai") {
            AgentKind::Codex
        } else if n.contains("cursor") {
            AgentKind::Cursor
        } else if n.contains("copilot") {
            AgentKind::Copilot
        } else if n.contains("vscode") || n.contains("vs code") || n.contains("visual studio code") {
            AgentKind::VsCode
        } else if n.contains("opencode") {
            AgentKind::Opencode
        } else if n.contains("antigravity") || n.contains("gemini") {
            AgentKind::Antigravity
        } else {
            AgentKind::Other
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            AgentKind::Claude => "Claude",
            AgentKind::Codex => "Codex",
            AgentKind::Cursor => "Cursor",
            AgentKind::VsCode => "VS Code",
            AgentKind::Copilot => "Copilot",
            AgentKind::Opencode => "OpenCode",
            AgentKind::Antigravity => "Antigravity",
            AgentKind::Other => "Agent",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Agent {
    pub session: String,
    pub kind: AgentKind,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Activity {
    pub agent: Agent,
    pub tool: String,
    pub node_ids: Vec<String>,
    pub at_ms: i64,
    pub working: bool,
}

/// Only what the editor displays. Updating timestamps and node claims shouldn't
/// rebuild the UI or copy a potentially long list of selected nodes.
#[derive(Clone, Debug, PartialEq)]
pub struct Badge {
    pub agent: Agent,
    pub tool: String,
}

/// Transient playback state from the focused editor.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayState {
    pub design_id: String,
    pub draft_id: Option<String>,
    pub frame_id: String,
    pub hovered_node_id: Option<String>,
    pub focused_node_id: Option<String>,
}

/// Shared between the server threads and the editor.
#[derive(Clone, Default)]
pub struct Presence {
    inner: Arc<Mutex<HashMap<String, Vec<Activity>>>>,
    play: Arc<Mutex<Option<PlayState>>>,
}

impl Presence {
    pub fn publish_play(&self, state: Option<PlayState>) {
        *self.play.lock().unwrap_or_else(|poison| poison.into_inner()) = state;
    }

    pub fn play(&self) -> Option<PlayState> {
        self.play.lock().unwrap_or_else(|poison| poison.into_inner()).clone()
    }

    fn with<R>(&self, f: impl FnOnce(&mut HashMap<String, Vec<Activity>>) -> R) -> R {
        let mut guard = match self.inner.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        f(&mut guard)
    }

    /// Records `agent` calling `tool` on `design`, touching `nodes`. Returns `(joined, others)`:
    /// whether another agent is new to this agent here, and every other present agent.
    pub fn touch(&self, design: &str, agent: &Agent, tool: &str, nodes: &[String], now: i64, working: bool) -> Vec<Activity> {
        self.with(|map| {
            let list = map.entry(design.to_owned()).or_default();
            list.retain(|a| now - a.at_ms < IDLE_MS);
            let others: Vec<Activity> = list.iter().filter(|a| a.agent.session != agent.session).cloned().collect();
            match list.iter_mut().find(|a| a.agent.session == agent.session) {
                Some(a) => {
                    a.tool = tool.to_owned();
                    if !nodes.is_empty() {
                        a.node_ids = nodes.to_vec();
                    }
                    a.at_ms = now;
                    a.working = working;
                }
                None => list.push(Activity { agent: agent.clone(), tool: tool.to_owned(), node_ids: nodes.to_vec(), at_ms: now, working }),
            }
            others
        })
    }

    pub fn finish(&self, design: &str, session: &str) {
        self.with(|map| {
            if let Some(list) = map.get_mut(design) {
                list.retain(|a| a.agent.session != session);
                if list.is_empty() { map.remove(design); }
            }
        });
    }

    pub(crate) fn disconnect(&self, session: &str) {
        self.with(|map| map.retain(|_, list| {
            list.retain(|a| a.agent.session != session);
            !list.is_empty()
        }));
    }

    pub fn refresh_badges(&self, design: &str, now: i64, badges: &mut Vec<Badge>) -> bool {
        self.with(|map| {
            let active = map.get(design).into_iter().flatten().filter(|a| now - a.at_ms < IDLE_MS);
            if active.clone().map(|a| (&a.agent, &a.tool)).eq(badges.iter().map(|b| (&b.agent, &b.tool))) {
                return false;
            }
            badges.clear();
            badges.extend(active.map(|a| Badge { agent: a.agent.clone(), tool: a.tool.clone() }));
            true
        })
    }

    /// Agents present in `design` now.
    pub fn in_design(&self, design: &str, now: i64) -> Vec<Activity> {
        self.with(|map| map.get(design).map(|l| l.iter().filter(|a| now - a.at_ms < IDLE_MS).cloned().collect()).unwrap_or_default())
    }
}
