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
