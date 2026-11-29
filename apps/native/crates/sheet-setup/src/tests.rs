use super::*;

fn home() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sheet-setup-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)));
    let _ = std::fs::create_dir_all(&dir);
    dir
}

const URL: &str = "http://127.0.0.1:4100/mcp";

#[test]
fn claude_code_keeps_the_rest_of_the_file_in_order() {
    let h = home();
    std::fs::write(h.join(".claude.json"), r#"{"zeta":1,"mcpServers":{"other":{"url":"x"}},"alpha":[true,null,1.50]}"#).ok();
    let Ok((path, status)) = install_agent(Agent::ClaudeCode, URL, &h) else { panic!("installs") };
    assert_eq!(status, Installed::Installed);
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let (z, a) = (text.find("\"zeta\"").unwrap_or(usize::MAX), text.find("\"alpha\"").unwrap_or(0));
    assert!(z < a, "key order kept:\n{text}");
    assert!(text.contains("1.50") && text.contains("\"other\""), "{text}");
    assert!(text.contains("\"sheet\": {\n      \"type\": \"http\",\n      \"url\": \"http://127.0.0.1:4100/mcp\"\n    }"), "{text}");
    assert_eq!(install_agent(Agent::ClaudeCode, URL, &h).map(|r| r.1), Ok(Installed::AlreadyInstalled));
    assert_eq!(install_agent(Agent::ClaudeCode, "http://127.0.0.1:4101/mcp", &h).map(|r| r.1), Ok(Installed::Updated));
    assert!(is_installed(Agent::ClaudeCode, &h));
}

#[test]
fn a_broken_config_is_left_alone() {
    let h = home();
    let _ = std::fs::create_dir_all(h.join(".cursor"));
    std::fs::write(h.join(".cursor/mcp.json"), "{ not json").ok();
    assert!(matches!(install_agent(Agent::Cursor, URL, &h), Err(InstallError::Unreadable { .. })));
    assert_eq!(std::fs::read_to_string(h.join(".cursor/mcp.json")).unwrap_or_default(), "{ not json");
}

#[test]
fn codex_appends_a_toml_table_once() {
    let h = home();
    let _ = std::fs::create_dir_all(h.join(".codex"));
    std::fs::write(h.join(".codex/config.toml"), "model = \"o3\"").ok();
    assert_eq!(install_agent(Agent::Codex, URL, &h).map(|r| r.1), Ok(Installed::Installed));
    assert_eq!(std::fs::read_to_string(h.join(".codex/config.toml")).unwrap_or_default(), "model = \"o3\"\n\n[mcp_servers.sheet]\nurl = \"http://127.0.0.1:4100/mcp\"\n");
    assert_eq!(install_agent(Agent::Codex, URL, &h).map(|r| r.1), Ok(Installed::AlreadyInstalled));
    assert!(is_installed(Agent::Codex, &h));
    assert!(!is_installed(Agent::OpenCode, &h));
}

#[test]
fn opencode_starts_a_new_file_with_its_schema() {
    let h = home();
    let Ok((path, _)) = install_agent(Agent::OpenCode, URL, &h) else { panic!("installs") };
    let text = std::fs::read_to_string(path).unwrap_or_default();
    assert!(text.starts_with("{\n  \"$schema\": \"https://opencode.ai/config.json\",\n  \"mcp\""), "{text}");
}

#[test]
fn the_skill_goes_where_agents_are() {
    let h = home();
    let _ = std::fs::create_dir_all(h.join(".claude"));
    let results = install_skill(&h);
    let status = |label: &str| results.iter().find(|r| r.label == label).map(|r| r.status.clone());
    assert_eq!(status("Claude Code"), Some(SkillStatus::Installed));
    assert_eq!(status("Cursor"), Some(SkillStatus::Skipped));
    assert!(h.join(".claude/skills/sheet-design-guide/references/web-schema.md").exists());
    assert_eq!(install_skill(&h).iter().find(|r| r.label == "Claude Code").map(|r| r.status.clone()), Some(SkillStatus::Updated));
}

#[test]
fn json_round_trips_escapes() {
    let text = r#"{"a":"q\"\né","b":{},"c":[]}"#;
    let Ok(v) = Json::parse(text) else { panic!("parses") };
    let again = Json::parse(&v.pretty());
    assert_eq!(again, Ok(v));
    assert!(Json::parse("{\"a\":1,}").is_err());
}
