pub mod acp;
pub mod cli_agent;
pub mod sign_in;

pub fn valid_agent_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirectCliKind {
    Antigravity,
    Claude,
    Codex,
    Grok,
    Generic,
}

pub struct AgentIo {
    pub stdin: std::process::ChildStdin,
    pub stdout: std::io::BufReader<std::process::ChildStdout>,
}

impl std::fmt::Debug for AgentIo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentIo").finish_non_exhaustive()
    }
}
