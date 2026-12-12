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

type Activities = HashMap<String, Vec<Arc<Activity>>>;

#[derive(Default)]
struct Active {
    designs: Activities,
    sweep_at: i64,
}

/// Shared between the server threads and the editor.
#[derive(Clone, Default)]
pub struct Presence {
    inner: Arc<Mutex<Active>>,
    play: Arc<Mutex<Option<PlayState>>>,
}

impl Presence {
    pub fn publish_play(&self, state: Option<PlayState>) {
        *self.play.lock().unwrap_or_else(|poison| poison.into_inner()) = state;
    }

    pub fn play(&self) -> Option<PlayState> {
        self.play.lock().unwrap_or_else(|poison| poison.into_inner()).clone()
    }

    fn with<R>(&self, now: Option<i64>, f: impl FnOnce(&mut Activities) -> R) -> R {
        let mut active = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        // Clients can disappear without a DELETE. Reclaim old claims even if
        // nobody opens that design again, without a cleanup thread or timer.
        if let Some(now) = now && now >= active.sweep_at {
            active.designs.retain(|_, list| {
                list.retain(|a| now - a.at_ms < IDLE_MS);
                !list.is_empty()
            });
            active.sweep_at = now.saturating_add(CLAIM_MS);
        }
        f(&mut active.designs)
    }

    /// Snapshot the other agents' activity under the lock. Formatting their
    /// notes outside the lock must not copy all the node ids on every call.
    pub fn touch(&self, design: &str, agent: &Agent, tool: &str, nodes: &[String], now: i64, working: bool) -> Vec<Arc<Activity>> {
        self.with(Some(now), |map| {
            let list = match map.get_mut(design) {
                Some(list) => list,
                None => map.entry(design.to_owned()).or_default(),
            };
            list.retain(|a| now - a.at_ms < IDLE_MS);
            let others = list.iter().filter(|a| a.agent.session != agent.session).cloned().collect();
            match list.iter_mut().find(|a| a.agent.session == agent.session) {
                Some(a) => {
                    let a = Arc::make_mut(a);
                    tool.clone_into(&mut a.tool);
                    if !nodes.is_empty() {
                        nodes.clone_into(&mut a.node_ids);
                    }
                    a.at_ms = now;
                    a.working = working;
                }
                None => list.push(Arc::new(Activity { agent: agent.clone(), tool: tool.to_owned(), node_ids: nodes.to_vec(), at_ms: now, working })),
            }
            others
        })
    }

    pub fn finish(&self, design: &str, session: &str) {
        self.with(None, |map| {
            if let Some(list) = map.get_mut(design) {
                list.retain(|a| a.agent.session != session);
                if list.is_empty() { map.remove(design); }
            }
        });
    }

    pub(crate) fn disconnect(&self, session: &str) {
        self.with(None, |map| map.retain(|_, list| {
            list.retain(|a| a.agent.session != session);
            !list.is_empty()
        }));
    }

    pub fn refresh_badges(&self, design: &str, now: i64, badges: &mut Vec<Badge>) -> bool {
        self.with(Some(now), |map| {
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
    pub fn in_design(&self, design: &str, now: i64) -> Vec<Arc<Activity>> {
        self.with(Some(now), |map| map.get(design).map(|l| l.iter().filter(|a| now - a.at_ms < IDLE_MS).cloned().collect()).unwrap_or_default())
    }
}
