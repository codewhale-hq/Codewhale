use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use codewhale_config::private_directory::PrivateDirectory;
use codewhale_runtime::hashing::sha256_hex;
use codewhale_secrets::account::{
    AccountSessionState, AccountSessionStore, RuntimeAccountInfo, normalize_account_profile,
    secure_account_session_secrets,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

const VERSION: u8 = 1;
const MAX_STORE: usize = 640 * 1024;
const MAX_ENTRIES: usize = 128;
const MAX_TEXT: usize = 2048;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    Decision,
    Finding,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardEntry {
    pub id: String,
    pub kind: EntryKind,
    pub text: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    version: u8,
    scope: String,
    entries: Vec<BoardEntry>,
}

#[derive(Clone)]
pub struct ProjectBoard {
    directory: PathBuf,
    account: AccountSessionStore,
    owner: String,
    scope: String,
}

fn owner_key(info: RuntimeAccountInfo) -> Result<String> {
    let owner = match info.state {
        AccountSessionState::SignedOut => None,
        AccountSessionState::Authenticated | AccountSessionState::OfflineCached => {
            ensure!(
                info.account_id
                    .as_deref()
                    .is_some_and(|id| !id.trim().is_empty())
                    && info
                        .session_id
                        .as_deref()
                        .is_some_and(|id| !id.trim().is_empty()),
                "Project board account identity is incomplete"
            );
            info.account_id
        }
        AccountSessionState::Revoked | AccountSessionState::Expired => {
            anyhow::bail!("Sign in again to use the project board")
        }
    };
    Ok(sha256_hex(serde_json::to_vec(&(info.api_base, owner))?))
}

fn validate_text(text: &str) -> Result<()> {
    ensure!(
        !text.is_empty()
            && text.trim() == text
            && text.len() <= MAX_TEXT
            && !text
                .chars()
                .any(|ch| ch.is_control() || codewhale_sanitize::sanitize::is_bidi_control(ch)),
        "Use one line of text up to {MAX_TEXT} bytes"
    );
    ensure!(
        codewhale_config::persistence::redact_model_bound_secrets(text) == text,
        "Remove credentials before saving a board entry"
    );
    Ok(())
}

impl ProjectBoard {
    pub fn open(workspace: &Path, profile: Option<&str>) -> Result<Self> {
        let store = AccountSessionStore::new(
            secure_account_session_secrets()?,
            profile,
            &crate::profile_constitution::runtime_account_api_base(),
        );
        Self::open_with_store(
            workspace,
            &codewhale_config::codewhale_home()?,
            profile,
            store,
        )
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn open_for_test(workspace: &Path, home: &Path) -> Result<Self> {
        let secrets = codewhale_secrets::Secrets::new(std::sync::Arc::new(
            codewhale_secrets::InMemoryKeyringStore::new(),
        ));
        let store = AccountSessionStore::new(secrets, None, "https://example.test");
        Self::open_with_store(workspace, home, None, store)
    }

    fn open_with_store(
        workspace: &Path,
        home: &Path,
        profile: Option<&str>,
        account: AccountSessionStore,
    ) -> Result<Self> {
        let project = workspace
            .canonicalize()
            .context("Project folder unavailable")?;
        ensure!(project.is_dir(), "Select a project folder");
        ensure!(
            home.is_absolute()
                && !home
                    .components()
                    .any(|c| c == std::path::Component::ParentDir),
            "Invalid Codewhale home"
        );
        let ancestor = home
            .ancestors()
            .find(|path| path.exists())
            .context("Codewhale home unavailable")?;
        let directory = ancestor
            .canonicalize()?
            .join(home.strip_prefix(ancestor)?)
            .join("project-boards");
        ensure!(
            !directory.starts_with(&project),
            "Project board storage must be outside the project folder"
        );
        let owner = owner_key(account.runtime_info_at(Utc::now())?)?;
        let scope = sha256_hex(serde_json::to_vec(&(
            sha256_hex(project.as_os_str().as_encoded_bytes()),
            normalize_account_profile(profile),
            &owner,
        ))?);
        Ok(Self {
            directory,
            account,
            owner,
            scope,
        })
    }

    pub fn list(&self) -> Result<Vec<BoardEntry>> {
        self.transact(|entries| Ok((std::mem::take(entries), false)))
    }

    pub fn check_text(text: &str) -> Result<()> {
        let text = text.trim();
        validate_text(text)?;
        ensure!(
            codewhale_config::persistence::redact_secrets(text) == text,
            "Remove credential assignments before saving a board entry"
        );
        Ok(())
    }

    pub fn add(&self, kind: EntryKind, text: &str) -> Result<BoardEntry> {
        let text = text.trim();
        Self::check_text(text)?;
        self.transact(|entries| {
            ensure!(
                entries.len() < MAX_ENTRIES,
                "Project board is full. Remove an entry before adding another."
            );
            let entry = BoardEntry {
                id: Uuid::new_v4().to_string(),
                kind,
                text: text.to_owned(),
                created_at: Utc::now(),
            };
            entries.insert(0, entry.clone());
            Ok((entry, true))
        })
    }

    pub fn remove(&self, id: &str) -> Result<bool> {
        self.transact(|entries| {
            let Some(index) = entries.iter().position(|entry| entry.id == id) else {
                return Ok((false, false));
            };
            entries.remove(index);
            Ok((true, true))
        })
    }

    #[cfg(any(unix, windows))]
    fn transact<T>(
        &self,
        operation: impl FnOnce(&mut Vec<BoardEntry>) -> Result<(T, bool)>,
    ) -> Result<T> {
        let directory = PrivateDirectory::admit(&self.directory)
            .context("Private project board folder unavailable")?;
        ensure!(
            self.directory.canonicalize()? == self.directory,
            "Project board folder moved"
        );
        let lock = directory
            .open_internal_file(&format!("{}.lock", self.scope))
            .context("Project board lock unavailable")?;
        let start = Instant::now();
        while !codewhale_util::lock::try_lock_file_exclusive(&lock)? {
            ensure!(
                start.elapsed() < Duration::from_secs(4),
                "Project board busy. Try again."
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        self.account.with_transaction(|tx| {
            ensure!(
                owner_key(tx.snapshot().runtime_info_at(Utc::now())?)? == self.owner,
                "Account changed. Reopen the project board."
            );
            ensure!(
                directory.is_at_selected_path()?,
                "Project board folder changed"
            );
            let name = format!("{}.json", self.scope);
            let mut document = match directory
                .read_private_receipt(&name, MAX_STORE)
                .context("Cannot read project board")?
            {
                Some((bytes, _)) => {
                    let doc: Document =
                        serde_json::from_slice(&bytes).context("Invalid project board")?;
                    ensure!(
                        doc.version == VERSION
                            && doc.scope == self.scope
                            && doc.entries.len() <= MAX_ENTRIES,
                        "Unsupported or misplaced project board"
                    );
                    let mut ids = HashSet::new();
                    for entry in &doc.entries {
                        ensure!(
                            Uuid::try_parse(&entry.id)
                                .is_ok_and(|id| id.to_string() == entry.id && ids.insert(id)),
                            "Invalid project board ID"
                        );
                        validate_text(&entry.text)?;
                    }
                    doc
                }
                None => Document {
                    version: VERSION,
                    scope: self.scope.clone(),
                    entries: Vec::new(),
                },
            };
            let (result, changed) = operation(&mut document.entries)?;
            if changed {
                let bytes = serde_json::to_vec(&document)?;
                ensure!(
                    bytes.len() <= MAX_STORE && directory.is_at_selected_path()?,
                    "Cannot save project board"
                );
                directory
                    .write_owned_file(&name, &bytes, true)
                    .context("Cannot save project board")?;
            }
            Ok(result)
        })
    }

    #[cfg(not(any(unix, windows)))]
    fn transact<T>(&self, _: impl FnOnce(&mut Vec<BoardEntry>) -> Result<(T, bool)>) -> Result<T> {
        anyhow::bail!("Private project boards are unavailable on this platform")
    }
}

#[cfg(all(test, any(unix, windows)))]
mod tests {
    use std::fs;
    use std::sync::{Arc, Barrier};

    use super::*;
    use crate::profile_constitution::fixture_account_store;

    fn fixture() -> (tempfile::TempDir, ProjectBoard) {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("project");
        fs::create_dir(&project).unwrap();
        let board = open(
            root.path(),
            &project,
            fixture_account_store("https://example.test"),
        );
        (root, board)
    }

    fn open(root: &Path, workspace: &Path, store: AccountSessionStore) -> ProjectBoard {
        ProjectBoard::open_with_store(workspace, &root.join("home"), Some("work"), store).unwrap()
    }

    fn path(board: &ProjectBoard) -> PathBuf {
        board.directory.join(format!("{}.json", board.scope))
    }

    #[test]
    fn explicit_entries_survive_reopen_and_share_only_the_project() {
        let (root, board) = fixture();
        let project = root.path().join("project");
        let first = board.add(EntryKind::Decision, "  Use SQLite  ").unwrap();
        assert_eq!(first.text, "Use SQLite");
        assert_eq!(fs::read_dir(&project).unwrap().count(), 0);
        let other = root.path().join("other");
        fs::create_dir(&other).unwrap();
        assert!(
            open(root.path(), &other, board.account.clone())
                .list()
                .unwrap()
                .is_empty()
        );
        let reopened = open(root.path(), &project.join("."), board.account.clone());
        let second = reopened
            .add(EntryKind::Finding, "Reproduced on Windows")
            .unwrap();
        assert_eq!(board.list().unwrap(), [second.clone(), first.clone()]);
        assert!(!board.remove(&second.id[..8]).unwrap());
        assert!(board.remove(&second.id).unwrap());
        assert_eq!(reopened.list().unwrap(), [first]);
        assert!(
            !fs::read_to_string(path(&board))
                .unwrap()
                .contains("acct_fixture")
        );
        assert!(
            ProjectBoard::open_with_store(
                &project,
                &project.join("home"),
                Some("work"),
                board.account.clone()
            )
            .is_err()
        );
        assert!(!project.join("home").exists());
    }

    #[test]
    fn worktree_named_folders_cannot_claim_the_parent_or_sibling_board() {
        let (root, board) = fixture();
        let parent = board.add(EntryKind::Decision, "Parent only").unwrap();
        let nested = root.path().join("project").join(".worktrees");
        let mut children = Vec::new();
        for name in ["first", "second"] {
            let path = nested.join(name);
            fs::create_dir_all(&path).unwrap();
            let child = open(root.path(), &path, board.account.clone());
            assert!(child.list().unwrap().is_empty());
            assert!(!child.remove(&parent.id).unwrap());
            let entry = child.add(EntryKind::Finding, name).unwrap();
            children.push((child, entry));
        }
        assert_eq!(board.list().unwrap(), [parent]);
        for (child, entry) in children {
            assert_eq!(child.list().unwrap(), [entry]);
        }
    }

    #[test]
    fn account_changes_fence_old_handles_and_signed_out_pins_are_separate() {
        let (root, board) = fixture();
        let project = root.path().join("project");
        let entry = board.add(EntryKind::Finding, "First account").unwrap();
        let original = board.account.load().unwrap().unwrap().bundle;
        let mut other = original.clone();
        other.user.as_mut().unwrap().id = "acct_other".into();
        board.account.save(other).unwrap();
        assert!(board.list().is_err());
        assert!(board.remove(&entry.id).is_err());
        assert!(board.add(EntryKind::Decision, "Wrong owner").is_err());
        let switched = open(root.path(), &project, board.account.clone());
        assert!(switched.list().unwrap().is_empty());
        switched.add(EntryKind::Finding, "Other account").unwrap();
        board.account.clear().unwrap();
        assert!(switched.list().is_err());
        let local = open(root.path(), &project, board.account.clone());
        assert!(local.list().unwrap().is_empty());
        local.add(EntryKind::Decision, "Only local").unwrap();
        board.account.save(original).unwrap();
        assert!(local.list().is_err());
        assert_eq!(board.list().unwrap(), [entry]);
    }

    #[test]
    fn profile_origin_and_session_changes_respect_account_identity() {
        let (root, board) = fixture();
        let project = root.path().join("project");
        let entry = board
            .add(EntryKind::Decision, "Keep this decision")
            .unwrap();
        let other_origin = open(
            root.path(),
            &project,
            fixture_account_store("https://other.test"),
        );
        assert!(other_origin.list().unwrap().is_empty());
        let other_profile = ProjectBoard::open_with_store(
            &project,
            &root.path().join("home"),
            Some("personal"),
            board.account.clone(),
        )
        .unwrap();
        assert!(other_profile.list().unwrap().is_empty());
        let mut bundle = board.account.load().unwrap().unwrap().bundle;
        bundle.session.as_mut().unwrap().id = "new_session".into();
        board.account.save(bundle.clone()).unwrap();
        assert_eq!(board.list().unwrap(), [entry]);
        bundle.session.as_mut().unwrap().status = "revoked".into();
        board.account.save(bundle).unwrap();
        assert!(board.list().is_err());
        assert!(
            ProjectBoard::open_with_store(
                &project,
                &root.path().join("home"),
                Some("work"),
                board.account.clone()
            )
            .is_err()
        );
    }

    #[test]
    fn concurrent_handles_do_not_lose_pins() {
        let (root, board) = fixture();
        board.list().unwrap();
        let barrier = Arc::new(Barrier::new(6));
        let threads = (0..6)
            .map(|i| {
                let barrier = barrier.clone();
                let board = open(
                    root.path(),
                    &root.path().join("project"),
                    fixture_account_store("https://example.test"),
                );
                std::thread::spawn(move || {
                    barrier.wait();
                    board
                        .add(EntryKind::Finding, &format!("Finding {i}"))
                        .unwrap()
                })
            })
            .collect::<Vec<_>>();
        for thread in threads {
            thread.join().unwrap();
        }
        assert_eq!(board.list().unwrap().len(), 6);
    }

    #[test]
    fn rejects_invalid_pins_and_never_evicts() {
        let (_root, board) = fixture();
        for text in [
            "  ",
            "line\nbreak",
            "bad\u{202e}text",
            "\x1b[36mtext",
            &"é".repeat(MAX_TEXT / 2 + 1),
            &["sk-", "Z7qX4mNb2Vc9Lk3PwR8t"].concat(),
        ] {
            assert!(board.add(EntryKind::Finding, text).is_err());
        }
        assert!(!path(&board).exists());
        let first = board
            .add(EntryKind::Decision, &"a".repeat(MAX_TEXT))
            .unwrap();
        board
            .transact(|entries| {
                for _ in 1..MAX_ENTRIES {
                    entries.push(BoardEntry {
                        id: Uuid::new_v4().to_string(),
                        text: "saved".into(),
                        ..first.clone()
                    });
                }
                Ok(((), true))
            })
            .unwrap();
        assert!(board.add(EntryKind::Finding, "overflow").is_err());
        let entries = board.list().unwrap();
        assert_eq!(entries.len(), MAX_ENTRIES);
        assert_eq!(entries[0], first);
    }

    #[test]
    fn refuses_damaged_or_misplaced_boards_without_replacement() {
        let (_root, board) = fixture();
        let entry = board.add(EntryKind::Finding, "Keep me").unwrap();
        let file = path(&board);
        let mut doc: Document = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        doc.version += 1;
        let newer = serde_json::to_vec(&doc).unwrap();
        doc.version = VERSION;
        doc.scope = "other".into();
        let moved = serde_json::to_vec(&doc).unwrap();
        doc.scope.clone_from(&board.scope);
        doc.entries.push(entry);
        for bytes in [
            newer,
            moved,
            serde_json::to_vec(&doc).unwrap(),
            b"{".to_vec(),
            vec![b' '; MAX_STORE + 1],
        ] {
            fs::write(&file, &bytes).unwrap();
            assert!(board.list().is_err());
            assert!(board.add(EntryKind::Decision, "replacement").is_err());
            assert_eq!(fs::read(&file).unwrap(), bytes);
        }
    }

    #[cfg(unix)]
    #[test]
    fn refuses_symlinked_board() {
        let (root, board) = fixture();
        board.list().unwrap();
        let target = root.path().join("target");
        fs::write(&target, "unchanged").unwrap();
        std::os::unix::fs::symlink(&target, path(&board)).unwrap();
        assert!(board.add(EntryKind::Finding, "blocked").is_err());
        assert_eq!(fs::read_to_string(target).unwrap(), "unchanged");
    }
}
