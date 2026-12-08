//! Connecting agents to Sheet: adding the local MCP server to each agent's own user-level
//! config, and installing the `sheet-design-guide` skill where agents look for skills.
//! Configs are rewritten atomically (write beside, then rename), and a file that cannot be read
//! is left alone with a message saying how to recover.

#![forbid(unsafe_code)]

pub mod json;

use std::path::{Path, PathBuf};

use json::Json;

pub const SERVER_NAME: &str = "sheet";
pub const SKILL_NAME: &str = "sheet-design-guide";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Agent {
    ClaudeCode,
    Codex,
    Cursor,
    VsCode,
    GithubCopilot,
    OpenCode,
    Antigravity,
}

impl Agent {
    pub const ALL: [Agent; 7] = [Agent::ClaudeCode, Agent::Codex, Agent::Cursor, Agent::VsCode, Agent::GithubCopilot, Agent::OpenCode, Agent::Antigravity];

    pub fn id(self) -> &'static str {
        match self {
            Agent::ClaudeCode => "claude-code",
            Agent::Codex => "codex",
            Agent::Cursor => "cursor",
            Agent::VsCode => "vscode",
            Agent::GithubCopilot => "github-copilot",
            Agent::OpenCode => "opencode",
            Agent::Antigravity => "antigravity",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Agent::ClaudeCode => "Claude Code",
            Agent::Codex => "Codex",
            Agent::Cursor => "Cursor",
            Agent::VsCode => "VS Code",
            Agent::GithubCopilot => "GitHub Copilot",
            Agent::OpenCode => "OpenCode",
            Agent::Antigravity => "Antigravity",
        }
    }

    /// The config file this agent reads its MCP servers from.
    pub fn config_path(self, home: &Path) -> PathBuf {
        match self {
            Agent::ClaudeCode => home.join(".claude.json"),
            Agent::Codex => home.join(".codex").join("config.toml"),
            Agent::Cursor => home.join(".cursor").join("mcp.json"),
            Agent::VsCode | Agent::GithubCopilot => vscode_user_dir(home).join("mcp.json"),
            Agent::OpenCode => home.join(".config").join("opencode").join("opencode.json"),
            Agent::Antigravity => home.join(".gemini").join("antigravity").join("mcp_config.json"),
        }
    }

    /// The JSON key holding the server map, and Sheet's entry in it.
    fn json_entry(self, url: &str) -> (&'static str, Json) {
        match self {
            Agent::Cursor => ("mcpServers", Json::object(&[("url", Json::str(url))])),
            Agent::ClaudeCode => ("mcpServers", Json::object(&[("type", Json::str("http")), ("url", Json::str(url))])),
            Agent::VsCode | Agent::GithubCopilot => ("servers", Json::object(&[("type", Json::str("http")), ("url", Json::str(url))])),
            Agent::OpenCode => ("mcp", Json::object(&[("type", Json::str("remote")), ("url", Json::str(url)), ("enabled", Json::Bool(true))])),
            Agent::Antigravity | Agent::Codex => ("mcpServers", Json::object(&[("serverUrl", Json::str(url))])),
        }
    }
}

fn vscode_user_dir(home: &Path) -> PathBuf {
    if cfg!(target_os = "macos") {
        home.join("Library").join("Application Support").join("Code").join("User")
    } else if cfg!(target_os = "windows") {
        std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| home.join("AppData").join("Roaming")).join("Code").join("User")
    } else {
        home.join(".config").join("Code").join("User")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Installed {
    Installed,
    Updated,
    AlreadyInstalled,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstallError {
    /// The config exists but is not readable JSON; it was left untouched.
    Unreadable { path: PathBuf, detail: String },
    WriteFailed { path: PathBuf, detail: String },
}

impl std::fmt::Display for InstallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            InstallError::Unreadable { path, detail } => write!(f, "Could not read {} as JSON ({detail}). The file was left untouched. Fix or remove it, then try again.", path.display()),
            InstallError::WriteFailed { path, detail } => write!(f, "Could not write {} ({detail}). Nothing was changed. Check the folder's permissions, then try again.", path.display()),
        }
    }
}

impl std::error::Error for InstallError {}

/// Writes beside `path`, then renames over it, so a crash never leaves half a file.
pub fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let temp = path.with_extension(format!("sheet-{}-{nonce}.tmp", std::process::id()));
    std::fs::write(&temp, text)?;
    let renamed = std::fs::rename(&temp, path);
    if renamed.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    renamed
}

/// Adds the local Sheet MCP server at `url` to `agent`'s config under `home`.
pub fn install_agent(agent: Agent, url: &str, home: &Path) -> Result<(PathBuf, Installed), InstallError> {
    let path = agent.config_path(home);
    if agent == Agent::Codex {
        return install_codex(&path, url).map(|s| (path, s));
    }
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(InstallError::Unreadable { path, detail: e.to_string() }),
    };
    let mut root = if text.trim().is_empty() {
        if agent == Agent::OpenCode { Json::object(&[("$schema", Json::str("https://opencode.ai/config.json"))]) } else { Json::Object(Vec::new()) }
    } else {
        match Json::parse(&text) {
            Ok(v @ Json::Object(_)) => v,
            Ok(_) => return Err(InstallError::Unreadable { path, detail: "the top-level value is not an object".into() }),
            Err(detail) => return Err(InstallError::Unreadable { path, detail }),
        }
    };
    let (key, entry) = agent.json_entry(url);
    let mut servers = match root.get(key) {
        Some(v @ Json::Object(_)) => v.clone(),
        _ => Json::Object(Vec::new()),
    };
    let current = servers.get(SERVER_NAME).cloned();
    if current.as_ref() == Some(&entry) {
        return Ok((path, Installed::AlreadyInstalled));
    }
    servers.set(SERVER_NAME, entry);
    root.set(key, servers);
    write_atomic(&path, &format!("{}\n", root.pretty())).map_err(|e| InstallError::WriteFailed { path: path.clone(), detail: e.to_string() })?;
    Ok((path, if current.is_some() { Installed::Updated } else { Installed::Installed }))
}

fn install_codex(path: &Path, url: &str) -> Result<Installed, InstallError> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(InstallError::Unreadable { path: path.into(), detail: e.to_string() }),
    };
    if text.lines().any(|l| l.trim_start().starts_with(&format!("[mcp_servers.{SERVER_NAME}]"))) {
        return Ok(Installed::AlreadyInstalled);
    }
    let sep = if text.is_empty() || text.ends_with("\n\n") { "" } else if text.ends_with('\n') { "\n" } else { "\n\n" };
    write_atomic(path, &format!("{text}{sep}[mcp_servers.{SERVER_NAME}]\nurl = \"{url}\"\n")).map_err(|e| InstallError::WriteFailed { path: path.into(), detail: e.to_string() })?;
    Ok(Installed::Installed)
}

/// Whether `agent` already has a `sheet` server in its config.
pub fn is_installed(agent: Agent, home: &Path) -> bool {
    let path = agent.config_path(home);
    let Ok(text) = std::fs::read_to_string(&path) else { return false };
    if agent == Agent::Codex {
        return text.lines().any(|l| l.trim_start().starts_with(&format!("[mcp_servers.{SERVER_NAME}]")));
    }
    let (key, _) = agent.json_entry("");
    Json::parse(&text).ok().and_then(|r| r.get(key).and_then(|s| s.get(SERVER_NAME)).cloned()).is_some()
}

/// The skill's files, embedded so the app can install it without the repository.
pub const SKILL_FILES: &[(&str, &str)] = &[
    ("SKILL.md", include_str!("../../../../../skills/sheet-design-guide/SKILL.md")),
    ("agents/openai.yaml", include_str!("../../../../../skills/sheet-design-guide/agents/openai.yaml")),
    ("references/design-craft.md", include_str!("../../../../../skills/sheet-design-guide/references/design-craft.md")),
    ("references/materials-and-exports.md", include_str!("../../../../../skills/sheet-design-guide/references/materials-and-exports.md")),
    ("references/mcp-tools.md", include_str!("../../../../../skills/sheet-design-guide/references/mcp-tools.md")),
    ("references/mcp-tools.json", include_str!("../../sheet-server/src/tools.json")),
    ("references/native-workflows.md", include_str!("../../../../../skills/sheet-design-guide/references/native-workflows.md")),
    ("references/prototypes.md", include_str!("../../../../../skills/sheet-design-guide/references/prototypes.md")),
    ("references/tool-workflows.md", include_str!("../../../../../skills/sheet-design-guide/references/tool-workflows.md")),
    ("references/web-authoring.md", include_str!("../../../../../skills/sheet-design-guide/references/web-authoring.md")),
    ("references/web-schema.md", include_str!("../../../../../skills/sheet-design-guide/references/web-schema.md")),
    ("references/worked-examples.md", include_str!("../../../../../skills/sheet-design-guide/references/worked-examples.md")),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SkillStatus {
    Installed,
    Updated,
    /// The tool is not on this machine.
    Skipped,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkillResult {
    pub label: &'static str,
    pub path: PathBuf,
    pub status: SkillStatus,
}

/// Copies the design skill into every agent skills folder on this machine, replacing an older
/// copy whole so retired reference files do not linger.
pub fn install_skill(home: &Path) -> Vec<SkillResult> {
    let targets: [(&'static str, PathBuf, Option<PathBuf>); 7] = [
        ("Shared agents folder (Codex, OpenCode, Copilot, Cursor)", home.join(".agents").join("skills"), None),
        ("Claude Code", home.join(".claude").join("skills"), Some(home.join(".claude"))),
        ("Cursor", home.join(".cursor").join("skills"), Some(home.join(".cursor"))),
        ("Codex", home.join(".codex").join("skills"), Some(home.join(".codex"))),
        ("OpenCode", home.join(".config").join("opencode").join("skills"), Some(home.join(".config").join("opencode"))),
        ("Copilot", home.join(".copilot").join("skills"), Some(home.join(".copilot"))),
        ("Antigravity", home.join(".gemini").join("antigravity").join("skills"), Some(home.join(".gemini").join("antigravity"))),
    ];
    targets
        .into_iter()
        .map(|(label, dir, requires)| {
            let path = dir.join(SKILL_NAME);
            if requires.is_some_and(|r| !r.exists()) {
                return SkillResult { label, path, status: SkillStatus::Skipped };
            }
            let existed = path.exists();
            let written = (|| -> std::io::Result<()> {
                if existed {
                    std::fs::remove_dir_all(&path)?;
                }
                for (file, content) in SKILL_FILES {
                    write_atomic(&path.join(file), content)?;
                }
                Ok(())
            })();
            let status = match written {
                Ok(()) if existed => SkillStatus::Updated,
                Ok(()) => SkillStatus::Installed,
                Err(e) => SkillStatus::Failed(format!("Could not write {} ({e}). Check the folder's permissions, then try again.", path.display())),
            };
            SkillResult { label, path, status }
        })
        .collect()
}

#[cfg(test)]
mod tests;
