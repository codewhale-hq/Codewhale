use super::*;
use crate::file_scope::{FileScope, FileScopeLimit, FileScopeState};
use codewhale_config::AppMode;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FileScopeRefusal {
    ExternalAgent,
    DelegatedWorker,
    ManagedPolicy,
    WorkspaceUntrusted,
}

impl FileScopeRefusal {
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::ExternalAgent => "external_agent",
            Self::DelegatedWorker => "delegated_worker",
            Self::ManagedPolicy => "managed_policy",
            Self::WorkspaceUntrusted => "workspace_untrusted",
        }
    }
}

impl std::fmt::Display for FileScopeRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::ExternalAgent => {
                "This session's agent controls its own file access. Codewhale cannot set or report it."
            }
            Self::DelegatedWorker => {
                "This worker cannot reach files outside the project because the session that started it cannot."
            }
            Self::ManagedPolicy => {
                "Your organization's policy keeps this session's file tools in the project."
            }
            Self::WorkspaceUntrusted => {
                "Trust this folder before letting its file tools reach the whole machine."
            }
        })
    }
}

impl std::error::Error for FileScopeRefusal {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ThreadFileScope {
    pub thread_id: String,
    #[serde(flatten)]
    pub state: FileScopeState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_turn: Option<FileScope>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub machine_refused: Option<FileScopeRefusal>,
    pub added_paths: Vec<PathBuf>,
}

impl RuntimeThreadManager {
    pub(super) async fn workspace_file_access(
        &self,
        thread: &ThreadRecord,
        requested: bool,
    ) -> bool {
        if !requested {
            return false;
        }
        let workspace = thread.workspace.clone();
        codewhale_runtime::runtime_control::owner_work(move || {
            Ok(codewhale_runtime::config::is_workspace_trusted(&workspace))
        })
        .await
        .unwrap_or(false)
    }

    pub async fn file_scope(&self, id: &str) -> Result<ThreadFileScope> {
        let thread = self.get_thread(id).await?;
        self.thread_file_scope(&thread).await
    }

    async fn thread_file_scope(&self, thread: &ThreadRecord) -> Result<ThreadFileScope> {
        if thread
            .executor
            .as_ref()
            .is_some_and(|executor| is_external_executor_kind(&executor.kind))
        {
            return Err(FileScopeRefusal::ExternalAgent.into());
        }
        let (policy, _, may_trust) = self.capped_turn(thread, true, saved_policy(thread));
        let managed = match self.hold_policy(policy, thread.allow_shell, false).await {
            Ok(held) => held.is_lowered(),
            Err(error) => {
                tracing::warn!(thread_id = %thread.id, "Managed policy is unreadable; file scope is reported as project: {error:#}");
                true
            }
        };
        let (remote, active_turn) = {
            let active = self.active.lock().await;
            (
                active.holds_to_ask(&thread.id),
                active
                    .engines
                    .get(&thread.id)
                    .filter(|state| state.active_turn.is_some())
                    .map(|state| {
                        FileScope::from_trust_mode(
                            state.engine.runtime_permission_authority().trust_mode,
                        )
                    }),
            )
        };
        let workspace = thread.workspace.clone();
        let (workspace_trusted, mut added_paths) =
            codewhale_runtime::runtime_control::owner_work(move || {
                Ok((
                    codewhale_runtime::config::is_workspace_trusted(&workspace),
                    codewhale_runtime::workspace_trust::WorkspaceTrust::load_for(&workspace)
                        .paths()
                        .to_vec(),
                ))
            })
            .await?;
        for path in &thread.add_dirs {
            if !added_paths.contains(path) {
                added_paths.push(path.clone());
            }
        }
        let limit = if !may_trust {
            Some(FileScopeLimit::DelegatedWorker)
        } else if managed {
            Some(FileScopeLimit::ManagedPolicy)
        } else if policy.mode == AppMode::Plan {
            Some(FileScopeLimit::Plan)
        } else if remote {
            Some(FileScopeLimit::RemoteSession)
        } else if !workspace_trusted {
            Some(FileScopeLimit::WorkspaceUntrusted)
        } else {
            None
        };
        let machine_refused = if !may_trust {
            Some(FileScopeRefusal::DelegatedWorker)
        } else if managed {
            Some(FileScopeRefusal::ManagedPolicy)
        } else if !workspace_trusted {
            Some(FileScopeRefusal::WorkspaceUntrusted)
        } else {
            None
        };
        Ok(ThreadFileScope {
            thread_id: thread.id.clone(),
            state: FileScopeState::resolve(FileScope::from_trust_mode(thread.trust_mode), limit),
            active_turn,
            machine_refused,
            added_paths,
        })
    }

    pub async fn select_file_scope(
        &self,
        id: &str,
        scope: FileScope,
        config_path: Option<&Path>,
        config_profile: Option<&str>,
    ) -> Result<ThreadFileScope> {
        let thread = self.get_thread(id).await?;
        let current = self.thread_file_scope(&thread).await?;
        if scope == FileScope::Machine
            && let Some(refusal) = current.machine_refused
        {
            return Err(refusal.into());
        }
        let updated = self
            .update_thread_with_shell_policy(
                id,
                UpdateThreadRequest {
                    trust_mode: Some(scope.trust_mode()),
                    expected_workspace: Some(thread.workspace),
                    ..Default::default()
                },
                config_path,
                config_profile,
            )
            .await?;
        self.thread_file_scope(&updated).await
    }
}
