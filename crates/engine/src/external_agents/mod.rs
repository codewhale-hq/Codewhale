pub mod acp;
pub mod cli_agent;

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
