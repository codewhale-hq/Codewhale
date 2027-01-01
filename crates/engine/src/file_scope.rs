use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileScope {
    Project,
    Machine,
}

impl FileScope {
    #[must_use]
    pub const fn from_trust_mode(trust_mode: bool) -> Self {
        if trust_mode {
            Self::Machine
        } else {
            Self::Project
        }
    }

    #[must_use]
    pub const fn trust_mode(self) -> bool {
        matches!(self, Self::Machine)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FileScopeLimit {
    DelegatedWorker,
    ManagedPolicy,
    Plan,
    RemoteSession,
    WorkspaceUntrusted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct FileScopeState {
    selected: FileScope,
    effective: FileScope,
    #[serde(skip_serializing_if = "Option::is_none")]
    limited_by: Option<FileScopeLimit>,
}

impl FileScopeState {
    #[must_use]
    pub fn resolve(selected: FileScope, limit: Option<FileScopeLimit>) -> Self {
        let limited_by = limit.filter(|_| selected == FileScope::Machine);
        Self {
            selected,
            effective: if limited_by.is_some() {
                FileScope::Project
            } else {
                selected
            },
            limited_by,
        }
    }

    #[must_use]
    pub const fn selected(self) -> FileScope {
        self.selected
    }

    #[must_use]
    pub const fn effective(self) -> FileScope {
        self.effective
    }

    #[must_use]
    pub const fn limited_by(self) -> Option<FileScopeLimit> {
        self.limited_by
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_limit_narrows_only_a_machine_selection_and_is_named() {
        for limit in [
            FileScopeLimit::DelegatedWorker,
            FileScopeLimit::ManagedPolicy,
            FileScopeLimit::Plan,
            FileScopeLimit::RemoteSession,
            FileScopeLimit::WorkspaceUntrusted,
        ] {
            let held = FileScopeState::resolve(FileScope::Machine, Some(limit));
            assert_eq!(held.selected(), FileScope::Machine);
            assert_eq!(held.effective(), FileScope::Project);
            assert_eq!(held.limited_by(), Some(limit));

            let project = FileScopeState::resolve(FileScope::Project, Some(limit));
            assert_eq!(project.effective(), FileScope::Project);
            assert_eq!(project.limited_by(), None);
        }
        let free = FileScopeState::resolve(FileScope::Machine, None);
        assert_eq!(free.effective(), FileScope::Machine);
    }
}
