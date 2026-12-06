//! A user-confirmed launch of a connected local agent CLI with a review thread ID.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use sheet_setup::Agent;

pub const SUPPORTED: [Agent; 3] = [Agent::ClaudeCode, Agent::Codex, Agent::OpenCode];

pub fn bit(agent: Agent) -> u8 {
    SUPPORTED
        .iter()
        .position(|a| *a == agent)
        .map_or(0, |i| 1 << i)
}

pub fn target(agent: Agent) -> &'static str {
    match agent {
        Agent::ClaudeCode => "claude",
        _ => agent.id(),
    }
}

fn executable(name: &str) -> Option<PathBuf> {
    let home = crate::settings::home();
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs: Vec<_> = std::env::split_paths(&path)
        .filter(|p| p.is_absolute())
        .collect();
    // Desktop launches do not necessarily inherit the shell's PATH.
    if home.is_absolute() {
        dirs.extend([home.join(".local/bin"), home.join(".cargo/bin")]);
        if let Some(roaming) = std::env::var_os("APPDATA") {
            dirs.push(PathBuf::from(roaming).join("npm"));
        }
    }
    if cfg!(unix) {
        dirs.extend([
            PathBuf::from("/opt/homebrew/bin"),
            PathBuf::from("/usr/local/bin"),
        ]);
    }
    dirs.into_iter().find_map(|dir| {
        // Avoid command wrappers interpreted by cmd.exe. The app passes an argument vector.
        let candidate = if cfg!(windows) {
            dir.join(format!("{name}.exe"))
        } else {
            dir.join(name)
        };
        let metadata = candidate.metadata().ok()?;
        if !metadata.is_file() {
            return None;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if metadata.permissions().mode() & 0o111 == 0 {
                return None;
            }
        }
        Some(candidate)
    })
}

fn command(agent: Agent) -> Option<(&'static str, &'static [&'static str])> {
    match agent {
        Agent::ClaudeCode => Some(("claude", &["-p"])),
        Agent::Codex => Some(("codex", &["exec", "--skip-git-repo-check"])),
        Agent::OpenCode => Some(("opencode", &["run"])),
        _ => None,
    }
}

pub struct Launch {
    pub agent: Agent,
    pub thread: String,
    pub threads: Vec<String>,
    executable: PathBuf,
    args: Vec<String>,
}

impl Launch {
    pub fn prepare(
        agent: Agent,
        design: &str,
        thread: &str,
        threads: Vec<String>,
    ) -> Result<Self, String> {
        let (name, _) = command(agent)
            .ok_or_else(|| "This agent can pick up comments through MCP.".to_owned())?;
        if !sheet_setup::is_installed(agent, &crate::settings::home()) {
            return Err(format!(
                "Connect {} in Settings → Agents first.",
                agent.label()
            ));
        }
        let executable = executable(name).ok_or_else(|| {
            format!("Sheet couldn't find {name}. Install the local CLI and retry.")
        })?;
        Self::for_executable(agent, design, thread, threads, executable)
    }

    fn for_executable(
        agent: Agent,
        design: &str,
        thread: &str,
        threads: Vec<String>,
        executable: PathBuf,
    ) -> Result<Self, String> {
        let (_, args) = command(agent)
            .ok_or_else(|| "This agent can pick up comments through MCP.".to_owned())?;
        let thread_arg = serde_json::json!({ "designId": design, "commentIds": threads });
        let prompt = format!(
            "Use only Sheet MCP tools for this design review. Read and claim these comments together: {thread_arg}. Renew the claim as needed. Address all the comments on one Sheet branch, verify the edits, then call proposeFix with that branch and the comment IDs. Leave the branch for the reviewer to apply. Reply to any unclear comment. Call finishWork for the design before ending."
        );
        let mut args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
        args.extend(["--".to_owned(), prompt]);
        Ok(Self {
            agent,
            thread: thread.to_owned(),
            threads,
            executable,
            args,
        })
    }

    pub fn invocation(&self) -> String {
        std::iter::once(self.executable.to_string_lossy().to_string())
            .chain(self.args.iter().cloned())
            .map(|arg| serde_json::json!(arg).to_string())
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub fn start(&self) -> Result<Child, String> {
        let scratch = sheet_db::default_path().with_file_name("comment-review");
        self.start_in(&scratch)
    }

    fn start_in(&self, scratch: &Path) -> Result<Child, String> {
        std::fs::create_dir_all(scratch)
            .map_err(|e| format!("Could not open the review working folder ({e})."))?;
        Command::new(&self.executable)
            .args(&self.args)
            .current_dir(scratch)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Could not start {} ({e}).", self.agent.label()))
    }
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    #[test]
    fn comment_cli_preview_leaves_process_unstarted_and_confirmation_passes_one_literal_batch() {
        use super::Launch;
        use sheet_setup::Agent;
        use std::os::unix::fs::PermissionsExt;

        struct Fixture(std::path::PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        let fixture =
            Fixture(std::env::temp_dir().join(sheet_model::new_id("sheet-review-cli-test")));
        std::fs::create_dir(&fixture.0).expect("fixture directory");
        let executable = fixture.0.join("fixture cli");
        std::fs::write(
            &executable,
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > observed-args\n",
        )
        .expect("fake CLI");
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700))
            .expect("executable fixture");
        let scratch = fixture.0.join("review working directory");
        let ids: Vec<_> = (1..=5).map(|i| format!("pin {i} $example")).collect();
        let launch = Launch::for_executable(
            Agent::Codex,
            "local design",
            &ids[0],
            ids.clone(),
            executable,
        )
        .expect("launch preview");
        assert!(launch.invocation().contains("fixture cli"));
        assert!(
            !scratch.exists(),
            "preparing and previewing the command starts no process"
        );
        assert!(
            launch
                .start_in(&scratch)
                .expect("spawn local fixture")
                .wait()
                .expect("wait for fixture")
                .success()
        );
        let observed =
            std::fs::read_to_string(scratch.join("observed-args")).expect("recorded arguments");
        let lines: Vec<_> = observed.lines().collect();
        assert_eq!(lines.len(), 4, "the prompt stays one argument");
        assert_eq!(&lines[..3], ["exec", "--skip-git-repo-check", "--"]);
        for id in ids {
            assert!(
                lines[3].contains(&id),
                "a batch member was lost or expanded: {id}"
            );
        }
    }

    #[test]
    fn comment_cli_only_supported_review_agents_have_flags() {
        use super::{SUPPORTED, bit, target};
        use sheet_setup::Agent;
        assert_eq!(
            SUPPORTED.into_iter().map(bit).collect::<Vec<_>>(),
            [1, 2, 4]
        );
        assert_eq!(bit(Agent::Cursor), 0);
        assert_eq!(target(Agent::ClaudeCode), "claude");
    }
}
