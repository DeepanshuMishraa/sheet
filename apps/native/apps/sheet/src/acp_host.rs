//! Design/implementation gate for an ACP coding agent (#182).
//!
//! The transport and UI live above this module. This part is deliberately pure so the rule
//! "a code edit is refused until the person accepts the design, not warned about" is testable
//! independently of an adapter process.

/// A source-writing tool needs an explicit user decision once implementation has been accepted.
/// During design it is refused outright, and Sheet's own canvas transactions are the only way
/// for the agent to change the design.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Designing,
    Implementing,
}

/// The kind of access an ACP permission request is asking for. The host maps the adapter's
/// tool-call kinds here before calling [`DesignGate::decide`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    /// Reading project source or listing files.
    Read,
    /// Creating, editing, deleting or moving project source files.
    SourceWrite,
    /// Running a command that could change files or the machine.
    Shell,
    /// Anything the host cannot classify.
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    AllowOnce,
    AskUser,
    Cancel,
}

#[cfg(not(target_arch = "wasm32"))]
impl Access {
    /// Map an ACP tool-call kind to the access this host's gate understands. Unknown and new
    /// protocol kinds remain `Other`, which always asks the person.
    pub fn from_tool_kind(kind: Option<agent_client_protocol::v1::schema::ToolKind>) -> Self {
        use agent_client_protocol::v1::schema::ToolKind;
        match kind {
            Some(ToolKind::Read | ToolKind::Search | ToolKind::Think | ToolKind::Fetch) => Self::Read,
            Some(ToolKind::Edit | ToolKind::Delete | ToolKind::Move) => Self::SourceWrite,
            Some(ToolKind::Execute) => Self::Shell,
            _ => Self::Other,
        }
    }
}

/// The approval state for one ACP session. It starts in Designing; only an explicit
/// `accept_design` moves it to Implementing, and a session cannot move back.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DesignGate {
    phase: Phase,
}

impl DesignGate {
    pub const fn new() -> Self {
        Self { phase: Phase::Designing }
    }

    pub const fn phase(self) -> Phase {
        self.phase
    }

    /// Accepting the design unlocks implementation for this same session. Subsequent calls
    /// are no-ops and return `false`.
    pub fn accept_design(&mut self) -> bool {
        if self.phase == Phase::Designing {
            self.phase = Phase::Implementing;
            true
        } else {
            false
        }
    }

    /// Decide one permission request. Source writes and shell access are cancelled while
    /// designing (never merely warned about). Reads stay usable. After the design is accepted,
    /// writes and shell commands must be confirmed by the person one at a time.
    pub fn decide(self, access: Access) -> Decision {
        match (self.phase, access) {
            (Phase::Designing, Access::SourceWrite | Access::Shell) => Decision::Cancel,
            (Phase::Designing, Access::Read) => Decision::AllowOnce,
            (Phase::Designing, Access::Other) => Decision::AskUser,
            (Phase::Implementing, Access::SourceWrite | Access::Shell | Access::Other) => Decision::AskUser,
            (Phase::Implementing, Access::Read) => Decision::AllowOnce,
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod transport {
    use std::path::Path;
    use std::sync::{Arc, Mutex};

    use agent_client_protocol::schema::ProtocolVersion;
    use agent_client_protocol::v1::ConnectionTo;
    use agent_client_protocol::v1::schema::{
        ContentBlock, ContentChunk, InitializeRequest, NewSessionRequest, PermissionOptionKind, PromptRequest,
        RequestPermissionRequest, RequestPermissionResponse, RequestPermissionOutcome,
        SelectedPermissionOutcome, SessionNotification, SessionUpdate, TextContent,
    };
    use agent_client_protocol::{AcpAgent, Agent, Client};

    use super::{Access, Decision, DesignGate};

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct PromptResult {
        pub stop_reason: String,
        /// Agent message text from `session/update` notifications, concatenated in order.
        pub text: String,
    }

    /// A prompt running on its own thread so the Rune event loop never blocks on an adapter.
    pub struct BackgroundPrompt {
        result: std::sync::mpsc::Receiver<Result<PromptResult, String>>,
    }

    impl BackgroundPrompt {
        pub fn poll(&self) -> Option<Result<PromptResult, String>> {
            self.result.try_recv().ok()
        }
    }

    /// Spawn a design-stage prompt in the background. Poll `BackgroundPrompt::poll` from the UI
    /// frame loop until it yields the result.
    pub fn prompt_design_in_background(adapter: String, cwd: std::path::PathBuf, text: String) -> BackgroundPrompt {
        let (sender, result) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("sheet-acp".into())
            .spawn(move || {
                let _ = sender.send(prompt_design(&adapter, &cwd, &text));
            })
            .expect("spawn ACP host thread");
        BackgroundPrompt { result }
    }

    /// Run one design-stage prompt against an ACP adapter over stdio. Any permission request
    /// that asks for source writes or shell access is cancelled by the design gate; reads are
    /// allowed. Unknown tool kinds are cancelled too because there is no UI in this helper.
    pub fn prompt_design(adapter: &str, cwd: &Path, text: &str) -> Result<PromptResult, String> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .map_err(|e| e.to_string())?;
        runtime.block_on(async {
            let agent = AcpAgent::from_str(adapter).map_err(|e| e.to_string())?;
            let gate = DesignGate::new();
            let transcript = Arc::new(Mutex::new(String::new()));
            let received = Arc::clone(&transcript);
            Client.v1()
                .on_receive_notification(async move |notification: SessionNotification, _cx| {
                    if let SessionUpdate::AgentMessageChunk(ContentChunk { content: ContentBlock::Text(text), .. }) = notification.update {
                        if let Ok(mut transcript) = received.lock() {
                            transcript.push_str(&text.text);
                        }
                    }
                    Ok(())
                }, agent_client_protocol::on_receive_notification!())
                .on_receive_request(async move |request: RequestPermissionRequest, responder, _connection| {
                    let access = Access::from_tool_kind(request.tool_call.fields.kind);
                    let allowed = gate.decide(access) == Decision::AllowOnce;
                    let option = allowed.then(|| request.options.iter()
                        .find(|option| option.kind == PermissionOptionKind::AllowOnce)
                        .map(|option| option.option_id.clone())).flatten();
                    let outcome = option.map_or(RequestPermissionOutcome::Cancelled, |id| {
                        RequestPermissionOutcome::Selected(SelectedPermissionOutcome::new(id))
                    });
                    responder.respond(RequestPermissionResponse::new(outcome))?;
                    Ok(())
                }, agent_client_protocol::on_receive_request!())
                .connect_with(agent, move |connection: ConnectionTo<Agent>| async move {
                    connection.send_request(InitializeRequest::new(ProtocolVersion::V1)).block_task().await?;
                    let session = connection.send_request(NewSessionRequest::new(cwd.to_path_buf())).block_task().await?;
                    let response = connection.send_request(PromptRequest::new(
                        session.session_id,
                        vec![ContentBlock::Text(TextContent::new(text.to_owned()))],
                    )).block_task().await?;
                    let text = transcript.lock().map(|transcript| transcript.clone()).unwrap_or_default();
                    Ok(PromptResult { stop_reason: format!("{:?}", response.stop_reason), text })
                })
                .await
                .map_err(|e| e.to_string())
        })
    }

    use std::str::FromStr;
}

#[cfg(not(target_arch = "wasm32"))]
pub use transport::{BackgroundPrompt, PromptResult, prompt_design, prompt_design_in_background};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_writes_are_refused_until_the_design_is_accepted() {
        let mut gate = DesignGate::new();
        assert_eq!(gate.phase(), Phase::Designing);
        assert_eq!(gate.decide(Access::SourceWrite), Decision::Cancel);
        assert_eq!(gate.decide(Access::Shell), Decision::Cancel);
        assert_eq!(gate.decide(Access::Read), Decision::AllowOnce);

        assert!(gate.accept_design());
        assert_eq!(gate.phase(), Phase::Implementing);
        assert!(!gate.accept_design(), "accepting twice is a no-op");
        assert_eq!(gate.decide(Access::SourceWrite), Decision::AskUser);
        assert_eq!(gate.decide(Access::Shell), Decision::AskUser);
        assert_eq!(gate.decide(Access::Read), Decision::AllowOnce);
    }

    #[test]
    fn unknown_access_is_asked_never_assumed() {
        let gate = DesignGate::new();
        assert_eq!(gate.decide(Access::Other), Decision::AskUser);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_fake_acp_adapter_runs_initialize_new_session_and_prompt() {
        let dir = tempfile::tempdir().expect("tempdir");
        let script = dir.path().join("fake_acp_agent.py");
        std::fs::write(&script, r#"
import sys, json
def send(value):
    print(json.dumps(value), flush=True)
for line in sys.stdin:
    try:
        message = json.loads(line)
    except Exception:
        break
    if "id" not in message:
        continue
    ident = message["id"]
    method = message.get("method")
    params = message.get("params") or {}
    if method == "initialize":
        send({"jsonrpc":"2.0","id":ident,"result":{"protocolVersion":params.get("protocolVersion",1),"agentCapabilities":{},"agentInfo":{"name":"fake","version":"1"}}})
    elif method == "session/new":
        send({"jsonrpc":"2.0","id":ident,"result":{"sessionId":"fake-session"}})
    elif method == "session/prompt":
        send({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"fake-session","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Draw a card"}}}})
        send({"jsonrpc":"2.0","id":ident,"result":{"stopReason":"end_turn"}})
    else:
        send({"jsonrpc":"2.0","id":ident,"error":{"code":-32601,"message":"not found"}})
"#).expect("fake ACP adapter script");
        let script_path = script.display().to_string().replace('\\', "/");
        let python = if cfg!(windows) {
            format!("cmd /c python -u {script_path}")
        } else {
            format!("python3 -u {script_path}")
        };
        let result = crate::acp_host::prompt_design(&python, dir.path(), "draw a card");
        assert!(result.is_ok(), "fake ACP adapter failed: {result:?}");
        assert_eq!(result.expect("prompt result").text, "Draw a card");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_fake_acp_adapter_permission_request_for_an_edit_is_cancelled_in_design() {
        let dir = tempfile::tempdir().expect("tempdir");
        let script = dir.path().join("permission_acp_agent.py");
        let outcome = dir.path().join("permission_outcome.json");
        std::fs::write(&script, r#"
import sys, json
def send(value):
    print(json.dumps(value), flush=True)
prompt_id = None
prompt_text = ""
outcome_path = None
for line in sys.stdin:
    try:
        message = json.loads(line)
    except Exception:
        break
    if "id" in message and "method" not in message:
        if message["id"] == "perm-1":
            result = message.get("result") or {}
            if outcome_path:
                with open(outcome_path, "w", encoding="utf-8") as handle:
                    json.dump(result.get("outcome"), handle)
            send({"jsonrpc":"2.0","id":prompt_id,"result":{"stopReason":"end_turn"}})
        continue
    ident = message.get("id")
    method = message.get("method")
    params = message.get("params") or {}
    if method == "initialize":
        send({"jsonrpc":"2.0","id":ident,"result":{"protocolVersion":params.get("protocolVersion",1),"agentCapabilities":{},"agentInfo":{"name":"fake-permission","version":"1"}}})
    elif method == "session/new":
        send({"jsonrpc":"2.0","id":ident,"result":{"sessionId":"fake-session"}})
    elif method == "session/prompt":
        prompt_id = ident
        prompt_text = "".join(block.get("text", "") for block in params.get("prompt", []) if isinstance(block, dict))
        outcome_path = prompt_text.split("|", 1)[1] if "|" in prompt_text else None
        send({"jsonrpc":"2.0","id":"perm-1","method":"session/request_permission","params":{
            "sessionId":"fake-session",
            "toolCall":{"toolCallId":"edit-1","kind":"edit"},
            "options":[{"optionId":"allow","name":"Allow once","kind":"allow_once"}]
        }})
    else:
        send({"jsonrpc":"2.0","id":ident,"error":{"code":-32601,"message":"not found"}})
"#).expect("fake permission adapter script");
        let script_path = script.display().to_string().replace('\\', "/");
        let outcome_path = outcome.display().to_string().replace('\\', "/");
        let adapter = if cfg!(windows) {
            format!("cmd /c python -u {script_path}")
        } else {
            format!("python3 -u {script_path}")
        };
        let result = crate::acp_host::prompt_design(&adapter, dir.path(), &format!("draw a card|{outcome_path}"));
        assert!(result.is_ok(), "fake permission adapter failed: {result:?}");
        let answer: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(&outcome).expect("adapter recorded the permission outcome"),
        ).expect("outcome JSON");
        assert_eq!(answer["outcome"], "cancelled", "designing must refuse an edit permission request");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_background_prompt_reports_a_missing_adapter_without_blocking_the_caller() {
        let prompt = crate::acp_host::prompt_design_in_background(
            "sheet-definitely-missing-acp-adapter".into(),
            std::path::PathBuf::from("."),
            "hello".into(),
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let answer = loop {
            if let Some(answer) = prompt.poll() { break answer; }
            assert!(std::time::Instant::now() < deadline, "background prompt did not answer");
            std::thread::sleep(std::time::Duration::from_millis(10));
        };
        assert!(answer.is_err());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_missing_adapter_is_reported_without_panicking() {
        let result = crate::acp_host::prompt_design(
            "sheet-definitely-missing-acp-adapter",
            std::path::Path::new("."),
            "hello",
        );
        assert!(result.is_err(), "a missing adapter must not look like a successful prompt");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn acp_tool_kinds_map_to_the_design_gate() {
        use agent_client_protocol::v1::schema::ToolKind;
        assert_eq!(Access::from_tool_kind(Some(ToolKind::Read)), Access::Read);
        assert_eq!(Access::from_tool_kind(Some(ToolKind::Edit)), Access::SourceWrite);
        assert_eq!(Access::from_tool_kind(Some(ToolKind::Delete)), Access::SourceWrite);
        assert_eq!(Access::from_tool_kind(Some(ToolKind::Move)), Access::SourceWrite);
        assert_eq!(Access::from_tool_kind(Some(ToolKind::Execute)), Access::Shell);
        assert_eq!(Access::from_tool_kind(Some(ToolKind::Other)), Access::Other);
        assert_eq!(Access::from_tool_kind(None), Access::Other);
    }
}
