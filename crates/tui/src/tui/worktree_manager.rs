//! Native worktree manager UI (list / create / switch / compare).
//!
//! Data lives in [`codewhale_engine::git_status`]; this module is pure presentation +
//! key handling. Never blocks the render path on git subprocesses — refresh
//! is scheduled via `git_status::refresh_if_stale` / `force_refresh` from
//! background-friendly call sites.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::tui::views::{ModalKind, ModalView, ViewAction, ViewEvent};
use crate::tui::worktree_setup_review::WorktreeSetupReview;
use codewhale_dependencies::{ExternalTool, Git};
use codewhale_engine::git_status::{self, GitStatusSnapshot, WorktreeEntry};
use codewhale_engine::hooks::worktree_setup::{WorktreeSetupSession, run_approved_worktree_setup};
use codewhale_localization::{Locale, MessageId, tr};
use codewhale_palette as palette;
use codewhale_tui_kit::menu_style;
use codewhale_tui_kit::ui_text::truncate_line_to_width;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Paragraph, Widget},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    List,
    Create,
    Compare,
    Setup,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct WorktreeLiveStatus {
    dirty: bool,
    summary: String,
    branch_label: Option<String>,
    ahead: u32,
    behind: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WorktreeDiffSummary {
    path: PathBuf,
    branch: String,
    base: String,
    ahead: u32,
    behind: u32,
    stat_lines: Vec<String>,
    dirty_summary: Option<String>,
}

enum WorktreeOpOutcome {
    Refreshed {
        snapshot: GitStatusSnapshot,
        statuses: HashMap<PathBuf, WorktreeLiveStatus>,
        message: String,
    },
    Created {
        path: PathBuf,
        snapshot: GitStatusSnapshot,
        statuses: HashMap<PathBuf, WorktreeLiveStatus>,
        setup_notice: Option<String>,
        setup_error: Option<String>,
    },
    DiffReady(Result<WorktreeDiffSummary, String>),
    Merged {
        result: Result<String, String>,
        snapshot: GitStatusSnapshot,
        statuses: HashMap<PathBuf, WorktreeLiveStatus>,
    },
    Removed {
        result: Result<String, String>,
        snapshot: GitStatusSnapshot,
        statuses: HashMap<PathBuf, WorktreeLiveStatus>,
    },
    Failed(String),
}

type WorktreeProbeResult = Arc<Mutex<Option<HashMap<PathBuf, WorktreeLiveStatus>>>>;

pub struct WorktreeManagerView {
    workspace: PathBuf,
    selected: usize,
    mode: Mode,
    create_buffer: String,
    create_as_new_branch: bool,
    compare_against: Option<PathBuf>,
    diff_summary: Option<WorktreeDiffSummary>,
    status: Option<String>,
    status_is_error: bool,
    last_snapshot: GitStatusSnapshot,
    current_flags: Vec<bool>,
    worktree_statuses: HashMap<PathBuf, WorktreeLiveStatus>,
    pending_probe: Option<WorktreeProbeResult>,
    pending_op: Option<Arc<Mutex<Option<WorktreeOpOutcome>>>>,
    locale: Locale,
    setup_session: WorktreeSetupSession,
    setup_review: Option<WorktreeSetupReview>,
}

pub(crate) fn open_from_app(app: &mut crate::tui::app::App) {
    let mut view = WorktreeManagerView::new(app.workspace.clone());
    view.setup_session = WorktreeSetupSession {
        shell: app
            .runtime_services
            .shell_manager
            .clone()
            .unwrap_or_else(|| view.setup_session.shell.clone()),
        policy: codewhale_engine::core::authority::sandbox_policy_for_turn(
            app.mode,
            app.approval_mode,
            app.configured_sandbox_mode.as_deref(),
            &app.workspace,
            codewhale_engine::core::authority::SandboxNetworkAccess::from_config(
                app.configured_sandbox_network,
            ),
        ),
    };
    app.view_stack.push(view);
}

impl WorktreeManagerView {
    #[must_use]
    pub fn new(workspace: impl Into<PathBuf>) -> Self {
        let workspace = workspace.into();
        let last_snapshot = git_status::refresh_if_stale(&workspace);
        let mut view = Self {
            setup_session: WorktreeSetupSession::restricted(&workspace),
            setup_review: None,
            workspace,
            selected: 0,
            mode: Mode::List,
            create_buffer: String::new(),
            create_as_new_branch: true,
            compare_against: None,
            diff_summary: None,
            status: None,
            status_is_error: false,
            last_snapshot,
            current_flags: Vec::new(),
            worktree_statuses: HashMap::new(),
            pending_probe: None,
            pending_op: None,
            locale: Locale::En,
        };
        view.recompute_current_flags();
        view.seed_current_live_status();
        view.schedule_status_probe();
        view
    }

    fn seed_current_live_status(&mut self) {
        for (idx, entry) in self.last_snapshot.worktrees.iter().enumerate() {
            if self.current_flags.get(idx).copied().unwrap_or(false) {
                self.worktree_statuses.insert(
                    entry.path.clone(),
                    WorktreeLiveStatus {
                        dirty: self.last_snapshot.dirty,
                        summary: self.last_snapshot.changes.summary(),
                        branch_label: self.last_snapshot.branch.clone(),
                        ahead: self.last_snapshot.ahead,
                        behind: self.last_snapshot.behind,
                    },
                );
            }
        }
    }

    fn schedule_status_probe(&mut self) {
        if self.last_snapshot.worktrees.is_empty() {
            return;
        }
        let entries = self.last_snapshot.worktrees.clone();
        let cell = Arc::new(Mutex::new(None));
        let slot = Arc::clone(&cell);
        codewhale_util::utils::spawn_blocking_supervised("worktree-probe", move || {
            let statuses = probe_all_worktrees(&entries);
            if let Ok(mut guard) = slot.lock() {
                *guard = Some(statuses);
            }
        });
        self.pending_probe = Some(cell);
    }

    fn adopt_snapshot(&mut self, snapshot: GitStatusSnapshot) {
        self.last_snapshot = snapshot;
        let n = self.last_snapshot.worktrees.len().max(1);
        if self.selected >= n {
            self.selected = n.saturating_sub(1);
        }
        self.recompute_current_flags();
        self.seed_current_live_status();
    }

    fn recompute_current_flags(&mut self) {
        self.current_flags = self
            .last_snapshot
            .worktrees
            .iter()
            .map(|entry| same_path(&self.workspace, &entry.path))
            .collect();
    }

    fn entries(&self) -> &[WorktreeEntry] {
        &self.last_snapshot.worktrees
    }

    fn selected_entry(&self) -> Option<&WorktreeEntry> {
        self.entries().get(self.selected)
    }

    fn parent_checkout(&self) -> PathBuf {
        self.entries()
            .first()
            .map(|entry| entry.path.clone())
            .or_else(|| self.last_snapshot.root.clone())
            .unwrap_or_else(|| self.workspace.clone())
    }

    fn set_status(&mut self, msg: impl Into<String>, is_error: bool) {
        self.status = Some(msg.into());
        self.status_is_error = is_error;
    }

    fn spawn_op<F>(&mut self, name: &'static str, work: F)
    where
        F: FnOnce() -> WorktreeOpOutcome + Send + 'static,
    {
        let cell = Arc::new(Mutex::new(None));
        let slot = Arc::clone(&cell);
        codewhale_util::utils::spawn_blocking_supervised(name, move || {
            let outcome = work();
            if let Ok(mut guard) = slot.lock() {
                *guard = Some(outcome);
            }
        });
        self.pending_op = Some(cell);
    }
}

pub(crate) fn comparison_base(workspace: &Path) -> anyhow::Result<String> {
    let output = Git::review_command(workspace)?
        .args(["rev-parse", "--show-toplevel", "--verify", "HEAD^{commit}"])
        .output()?;
    let result = std::str::from_utf8(&output.stdout)?;
    let mut lines = result.lines();
    let top = Path::new(lines.next().unwrap_or_default());
    let head = lines.next().unwrap_or_default();
    anyhow::ensure!(
        output.status.success()
            && same_path(top, workspace)
            && matches!(head.len(), 40 | 64)
            && head.bytes().all(|c| c.is_ascii_hexdigit()),
        "Open a Git project root with a commit to compare agents"
    );
    Ok(head.to_owned())
}

pub(crate) fn comparison_checkout(
    workspace: &Path,
    base: &str,
    name: &str,
) -> anyhow::Result<PathBuf> {
    anyhow::ensure!(
        name.starts_with("ask-")
            && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
            && comparison_base(workspace)? == base,
        "Review the current base again"
    );
    let relative = Path::new(".cw-worktrees").join(name);
    let path = workspace.join(&relative);
    codewhale_util::files::reject_linked_path(workspace, &path)?;
    anyhow::ensure!(!path.try_exists()?, "A checkout already exists here");
    let output = Git::review_command(workspace)?
        .args(["worktree", "add", "--detach", "--"])
        .arg(&relative)
        .arg(base)
        .output()?;
    anyhow::ensure!(output.status.success(), "Could not create worktree {name}");
    git_status::force_refresh(workspace);
    Ok(relative)
}

pub(crate) fn rollback_comparison_checkout(
    workspace: &Path,
    base: &str,
    relative: &Path,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        relative.parent() == Some(Path::new(".cw-worktrees"))
            && relative
                .file_name()
                .and_then(|v| v.to_str())
                .is_some_and(|name| name.starts_with("ask-")),
        "Unexpected worktree path"
    );
    let path = workspace.join(relative);
    codewhale_util::files::reject_linked_path(workspace, &path.join(".git"))?;
    let status = Git::status_command(&path)?
        .args([
            "--porcelain",
            "--untracked-files=all",
            "--ignored",
            "--ignore-submodules=none",
        ])
        .output()?;
    let detached = Git::review_command(&path)?
        .args(["symbolic-ref", "-q", "HEAD"])
        .output()?;
    anyhow::ensure!(
        status.status.success()
            && status.stdout.is_empty()
            && detached.status.code() == Some(1)
            && comparison_base(&path)? == base,
        "The comparison worktree changed"
    );
    let output = Git::review_command(workspace)?
        .args(["worktree", "remove", "--"])
        .arg(relative)
        .output()?;
    anyhow::ensure!(output.status.success(), "Could not remove worktree");
    git_status::force_refresh(workspace);
    Ok(())
}

fn same_path(a: &Path, b: &Path) -> bool {
    let a = a.canonicalize().unwrap_or_else(|_| a.to_path_buf());
    let b = b.canonicalize().unwrap_or_else(|_| b.to_path_buf());
    a == b
}

fn worktree_name_error(name: &str) -> Option<MessageId> {
    if name.is_empty() {
        Some(MessageId::WorktreeNameEmpty)
    } else if name.starts_with('-') {
        Some(MessageId::WorktreeNameLeadingDash)
    } else if name.contains("..") {
        Some(MessageId::WorktreeNameDotDot)
    } else if name.contains('\\') {
        Some(MessageId::WorktreeNameBackslash)
    } else if name.chars().any(char::is_control) {
        Some(MessageId::WorktreeNameControlChars)
    } else {
        None
    }
}

fn probe_all_worktrees(entries: &[WorktreeEntry]) -> HashMap<PathBuf, WorktreeLiveStatus> {
    let mut statuses = HashMap::with_capacity(entries.len());
    for entry in entries {
        if entry.bare || !entry.path.exists() {
            continue;
        }
        if let Ok(porcelain) = git_status::probe_workspace_status(&entry.path) {
            statuses.insert(
                entry.path.clone(),
                WorktreeLiveStatus {
                    dirty: !porcelain.changes.is_clean(),
                    summary: porcelain.changes.summary(),
                    branch_label: porcelain.branch_label(),
                    ahead: porcelain.ahead,
                    behind: porcelain.behind,
                },
            );
        }
    }
    statuses
}

fn resolve_base_branch(
    repo_root: &Path,
    worktrees: &[WorktreeEntry],
    target_branch: Option<&str>,
) -> String {
    if let Some(main_branch) = worktrees.first().and_then(|entry| entry.branch.as_deref())
        && target_branch != Some(main_branch)
    {
        return main_branch.to_string();
    }
    if let Ok(output) = Git::output(
        &[
            "symbolic-ref",
            "--quiet",
            "--short",
            "refs/remotes/origin/HEAD",
        ],
        repo_root,
    ) && output.status.success()
    {
        let raw = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if let Some(stripped) = raw.strip_prefix("origin/")
            && !stripped.is_empty()
        {
            return stripped.to_string();
        }
    }
    for candidate in ["main", "master"] {
        if let Ok(output) = Git::output(&["rev-parse", "--verify", "--quiet", candidate], repo_root)
            && output.status.success()
        {
            return candidate.to_string();
        }
    }
    "HEAD".to_string()
}

fn compute_worktree_diff_summary(
    repo_root: &Path,
    worktrees: &[WorktreeEntry],
    entry: &WorktreeEntry,
) -> Result<WorktreeDiffSummary, String> {
    let branch = entry
        .branch
        .clone()
        .unwrap_or_else(|| "HEAD (detached)".to_string());
    let base = resolve_base_branch(repo_root, worktrees, entry.branch.as_deref());
    let range = format!("{base}...HEAD");

    let (ahead, behind) = Git::output(
        &["rev-list", "--left-right", "--count", &range],
        &entry.path,
    )
    .ok()
    .filter(|out| out.status.success())
    .map(|out| {
        let text = String::from_utf8_lossy(&out.stdout);
        let mut parts = text.split_whitespace();
        let behind = parts
            .next()
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(0);
        let ahead = parts
            .next()
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(0);
        (ahead, behind)
    })
    .unwrap_or((0, 0));

    let diff_out = Git::workspace_command(&entry.path)
        .and_then(|mut command| {
            Ok(command
                .arg("diff")
                .args(Git::REVIEW_DIFF_ARGS)
                .args(["--stat", &range])
                .output()?)
        })
        .map_err(|err| format!("git diff --stat failed: {err}"))?;
    if !diff_out.status.success() {
        return Err(format!(
            "git diff --stat failed: {}",
            String::from_utf8_lossy(&diff_out.stderr).trim()
        ));
    }
    let stat_lines = String::from_utf8_lossy(&diff_out.stdout)
        .lines()
        .map(|line| line.trim_end().to_string())
        .filter(|line| !line.is_empty())
        .take(12)
        .collect::<Vec<_>>();

    let dirty_summary = git_status::probe_workspace_status(&entry.path)
        .ok()
        .filter(|status| !status.changes.is_clean())
        .map(|status| status.changes.summary());

    Ok(WorktreeDiffSummary {
        path: entry.path.clone(),
        branch,
        base,
        ahead,
        behind,
        stat_lines,
        dirty_summary,
    })
}

fn working_tree_is_clean(path: &Path, include_untracked_all: bool) -> Result<bool, String> {
    let untracked = if include_untracked_all {
        "--untracked-files=all"
    } else {
        "--untracked-files=normal"
    };
    let output = Git::status_command(path)
        .and_then(|mut command| Ok(command.args(["--porcelain", untracked]).output()?))
        .map_err(|err| format!("git status failed: {err}"))?;
    if !output.status.success() {
        return Err(format!(
            "git status failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(output.stdout.is_empty())
}

fn bring_back_worktree_branch(parent_checkout: &Path, branch: &str) -> Result<String, String> {
    if branch.trim().is_empty() || branch.starts_with('-') {
        return Err(format!("Refused merge: invalid branch '{branch}'"));
    }
    if !working_tree_is_clean(parent_checkout, false)? {
        return Err(
            "Refused merge: parent checkout is dirty; commit or stash changes first".to_string(),
        );
    }
    let parent_branch = Git::output(
        &["symbolic-ref", "--quiet", "--short", "HEAD"],
        parent_checkout,
    )
    .ok()
    .filter(|out| out.status.success())
    .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
    .filter(|name| !name.is_empty())
    .unwrap_or_else(|| "HEAD".to_string());
    if parent_branch == branch {
        return Err(format!(
            "Refused merge: parent checkout is already on '{branch}'"
        ));
    }

    let ff = Git::output(&["merge", "--ff-only", "--", branch], parent_checkout)
        .map_err(|err| format!("git merge --ff-only failed: {err}"))?;
    if ff.status.success() {
        return Ok(format!("Fast-forward merged {branch} into {parent_branch}"));
    }

    let merge = Git::output(&["merge", "--no-edit", "--", branch], parent_checkout)
        .map_err(|err| format!("git merge failed: {err}"))?;
    if merge.status.success() {
        return Ok(format!("Merged {branch} into {parent_branch}"));
    }
    let detail = String::from_utf8_lossy(&merge.stderr).trim().to_string();
    let _ = Git::output(&["merge", "--abort"], parent_checkout);
    Err(format!(
        "Refused merge: conflicts merging {branch} into {parent_branch} (aborted cleanly){}{}",
        if detail.is_empty() { "" } else { ": " },
        detail
    ))
}

fn remove_clean_worktree(parent_checkout: &Path, target_path: &Path) -> Result<String, String> {
    if same_path(parent_checkout, target_path) {
        return Err("Refused remove: cannot remove the main repository checkout".to_string());
    }
    let dot_git = target_path.join(".git");
    if !dot_git.is_file() {
        return Err("Refused remove: target is not a linked git worktree".to_string());
    }
    if !working_tree_is_clean(target_path, true)? {
        return Err(
            "Refused remove: worktree is dirty (uncommitted or untracked changes)".to_string(),
        );
    }
    let target_str = target_path
        .to_str()
        .ok_or_else(|| "Refused remove: invalid worktree path".to_string())?;
    let remove = Git::output(&["worktree", "remove", "--", target_str], parent_checkout)
        .map_err(|err| format!("git worktree remove failed: {err}"))?;
    if !remove.status.success() {
        return Err(format!(
            "Refused remove: {}",
            String::from_utf8_lossy(&remove.stderr).trim()
        ));
    }
    let _ = Git::output(&["worktree", "prune"], parent_checkout);
    Ok(format!("Removed clean worktree {}", target_path.display()))
}

fn format_pr_create_command(branch: &str) -> String {
    let safe = branch
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '-' | '_' | '.'));
    if safe {
        format!("gh pr create --head {branch}")
    } else {
        let escaped = branch.replace('\'', "'\\''");
        format!("gh pr create --head '{escaped}'")
    }
}

impl ModalView for WorktreeManagerView {
    fn kind(&self) -> ModalKind {
        ModalKind::WorktreeManager
    }

    fn set_locale(&mut self, locale: Locale) {
        self.locale = locale;
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn handle_key(&mut self, key: KeyEvent) -> ViewAction {
        match self.mode {
            Mode::List => self.handle_list_key(key),
            Mode::Create => self.handle_create_key(key),
            Mode::Compare => self.handle_compare_key(key),
            Mode::Setup => self.handle_setup_key(key),
        }
    }

    fn handle_paste(&mut self, text: &str) -> bool {
        if self.mode != Mode::Create {
            return false;
        }
        let sanitized = text
            .trim_end_matches(['\r', '\n'])
            .replace("\r\n", "\n")
            .replace(char::is_control, " ");
        if !sanitized.is_empty() {
            self.create_buffer.push_str(&sanitized);
        }
        true
    }

    fn tick(&mut self) -> ViewAction {
        let mut redraw = false;

        if let Some(statuses) = self
            .pending_probe
            .as_ref()
            .and_then(|cell| cell.lock().ok().and_then(|mut guard| guard.take()))
        {
            self.pending_probe = None;
            self.worktree_statuses = statuses;
            redraw = true;
        }

        if let Some(outcome) = self
            .pending_op
            .as_ref()
            .and_then(|cell| cell.lock().ok().and_then(|mut guard| guard.take()))
        {
            self.pending_op = None;
            redraw = true;
            match outcome {
                WorktreeOpOutcome::Refreshed {
                    snapshot,
                    statuses,
                    message,
                } => {
                    self.adopt_snapshot(snapshot);
                    self.worktree_statuses = statuses;
                    if let Some(error) = self
                        .last_snapshot
                        .worktrees_error
                        .as_ref()
                        .or(self.last_snapshot.error.as_ref())
                    {
                        self.set_status(error.clone(), true);
                    } else {
                        self.set_status(message, false);
                    }
                }
                WorktreeOpOutcome::Created {
                    path,
                    snapshot,
                    statuses,
                    setup_notice,
                    setup_error,
                } => {
                    self.adopt_snapshot(snapshot);
                    self.worktree_statuses = statuses;
                    self.mode = Mode::List;
                    if let Some(err) = setup_error {
                        self.set_status(
                            format!(
                                "Created worktree at {} · setup failed: {err}",
                                path.display()
                            ),
                            true,
                        );
                    } else if let Some(notice) = setup_notice {
                        if notice.starts_with("Skipped") {
                            self.selected = 0;
                        }
                        self.set_status(
                            format!("Created worktree at {} · {notice}", path.display()),
                            false,
                        );
                    } else {
                        self.set_status(format!("Created worktree at {}", path.display()), false);
                    }
                }
                WorktreeOpOutcome::DiffReady(Ok(summary)) => {
                    self.set_status(
                        format!("Diff {} vs {}", summary.branch, summary.base),
                        false,
                    );
                    self.diff_summary = Some(summary);
                }
                WorktreeOpOutcome::DiffReady(Err(err)) => {
                    self.diff_summary = None;
                    self.set_status(err, true);
                }
                WorktreeOpOutcome::Merged {
                    result,
                    snapshot,
                    statuses,
                } => {
                    self.adopt_snapshot(snapshot);
                    self.worktree_statuses = statuses;
                    match result {
                        Ok(msg) => self.set_status(msg, false),
                        Err(err) => self.set_status(err, true),
                    }
                }
                WorktreeOpOutcome::Removed {
                    result,
                    snapshot,
                    statuses,
                } => {
                    self.adopt_snapshot(snapshot);
                    self.worktree_statuses = statuses;
                    match result {
                        Ok(msg) => self.set_status(msg, false),
                        Err(err) => self.set_status(err, true),
                    }
                }
                WorktreeOpOutcome::Failed(err) => {
                    self.set_status(err, true);
                }
            }
        }

        if redraw {
            ViewAction::Redraw
        } else {
            ViewAction::None
        }
    }

    fn render(&self, area: Rect, buf: &mut Buffer) {
        let popup = centered(area, 84, 22.min(area.height.saturating_sub(2)));
        Clear.render(popup, buf);
        Block::default()
            .borders(Borders::ALL)
            .title(" Worktrees ")
            .border_style(Style::default().fg(palette::BORDER_COLOR))
            .style(
                Style::default()
                    .fg(palette::TEXT_PRIMARY)
                    .bg(palette::SURFACE_ELEVATED),
            )
            .render(popup, buf);

        let inner = Rect {
            x: popup.x.saturating_add(1),
            y: popup.y.saturating_add(1),
            width: popup.width.saturating_sub(2),
            height: popup.height.saturating_sub(2),
        };
        if inner.width == 0 || inner.height == 0 {
            return;
        }

        match self.mode {
            Mode::List => self.render_list(inner, buf),
            Mode::Create => self.render_create(inner, buf),
            Mode::Compare => self.render_compare(inner, buf),
            Mode::Setup => {
                if let Some(review) = &self.setup_review {
                    review.render(self.locale, inner, buf);
                }
            }
        }
    }
}

impl WorktreeManagerView {
    fn handle_list_key(&mut self, key: KeyEvent) -> ViewAction {
        match key.code {
            KeyCode::Esc => ViewAction::Close,
            KeyCode::Up | KeyCode::Char('k') => {
                self.selected = self.selected.saturating_sub(1);
                ViewAction::None
            }
            KeyCode::Down | KeyCode::Char('j') => {
                let max = self.entries().len().saturating_sub(1);
                self.selected = (self.selected + 1).min(max);
                ViewAction::None
            }
            KeyCode::Char('r')
                if key.modifiers.contains(KeyModifiers::CONTROL)
                    || key.modifiers == KeyModifiers::NONE =>
            {
                if self.pending_op.is_some() {
                    return ViewAction::None;
                }
                let workspace = self.workspace.clone();
                self.set_status("Refreshing worktrees...", false);
                self.spawn_op("worktree-refresh", move || {
                    let snapshot = git_status::force_refresh(&workspace);
                    let statuses = probe_all_worktrees(&snapshot.worktrees);
                    WorktreeOpOutcome::Refreshed {
                        snapshot,
                        statuses,
                        message: "Refreshed worktree list".to_string(),
                    }
                });
                ViewAction::None
            }
            KeyCode::Char('c') | KeyCode::Char('n') => {
                self.mode = Mode::Create;
                self.create_buffer.clear();
                self.status = None;
                self.status_is_error = false;
                ViewAction::None
            }
            KeyCode::Char('s') => {
                let checkout = self
                    .selected_entry()
                    .map_or_else(|| self.parent_checkout(), |entry| entry.path.clone());
                match WorktreeSetupReview::open(self.locale, &checkout) {
                    Ok(review) => {
                        self.setup_review = Some(review);
                        self.mode = Mode::Setup;
                        self.status = None;
                    }
                    Err(message) => self.set_status(message, true),
                }
                ViewAction::None
            }
            KeyCode::Char('d') => {
                let Some(entry) = self.selected_entry().cloned() else {
                    return ViewAction::None;
                };
                if self.pending_op.is_some() {
                    return ViewAction::None;
                }
                let repo_root = self.parent_checkout();
                let worktrees = self.entries().to_vec();
                self.compare_against = Some(entry.path.clone());
                self.diff_summary = None;
                self.mode = Mode::Compare;
                self.set_status("Loading diff summary...", false);
                self.spawn_op("worktree-diff", move || {
                    WorktreeOpOutcome::DiffReady(compute_worktree_diff_summary(
                        &repo_root, &worktrees, &entry,
                    ))
                });
                ViewAction::None
            }
            KeyCode::Char('m' | 'x') if self.last_snapshot.worktrees_error.is_some() => {
                if let Some(error) = &self.last_snapshot.worktrees_error {
                    self.set_status(
                        tr(self.locale, MessageId::WorktreeListStale).replace("{error}", error),
                        true,
                    );
                }
                ViewAction::None
            }
            KeyCode::Char('m') => {
                let Some(entry) = self.selected_entry().cloned() else {
                    return ViewAction::None;
                };
                if self.pending_op.is_some() {
                    return ViewAction::None;
                }
                let parent = self.parent_checkout();
                if same_path(&entry.path, &parent) {
                    self.set_status(
                        "Refused merge: select a linked worktree to merge into parent checkout",
                        true,
                    );
                    return ViewAction::None;
                }
                let Some(branch) = entry.branch.clone() else {
                    self.set_status("Refused merge: selected worktree is on detached HEAD", true);
                    return ViewAction::None;
                };
                let workspace = self.workspace.clone();
                self.set_status(format!("Merging {branch} into parent checkout..."), false);
                self.spawn_op("worktree-merge", move || {
                    let result = bring_back_worktree_branch(&parent, &branch);
                    let snapshot = git_status::force_refresh(&workspace);
                    let statuses = probe_all_worktrees(&snapshot.worktrees);
                    WorktreeOpOutcome::Merged {
                        result,
                        snapshot,
                        statuses,
                    }
                });
                ViewAction::None
            }
            KeyCode::Char('p') => {
                let Some(entry) = self.selected_entry() else {
                    return ViewAction::None;
                };
                let Some(branch) = entry.branch.as_deref() else {
                    self.set_status("Cannot copy PR command: worktree is on detached HEAD", true);
                    return ViewAction::None;
                };
                let cmd = format_pr_create_command(branch);
                self.set_status(format!("Copied: {cmd}"), false);
                ViewAction::Emit(ViewEvent::CopyToClipboard {
                    text: cmd,
                    label: "PR command".to_string(),
                })
            }
            KeyCode::Char('x') => {
                let Some(entry) = self.selected_entry().cloned() else {
                    return ViewAction::None;
                };
                if self.pending_op.is_some() {
                    return ViewAction::None;
                }
                if same_path(&entry.path, &self.workspace) {
                    self.set_status("Refused remove: cannot remove the active worktree", true);
                    return ViewAction::None;
                }
                if entry.locked {
                    self.set_status("Refused remove: worktree is locked", true);
                    return ViewAction::None;
                }
                let parent = self.parent_checkout();
                if same_path(&entry.path, &parent) {
                    self.set_status(
                        "Refused remove: cannot remove the main repository checkout",
                        true,
                    );
                    return ViewAction::None;
                }
                let workspace = self.workspace.clone();
                self.set_status(
                    format!("Removing clean worktree {}...", entry.path.display()),
                    false,
                );
                self.spawn_op("worktree-remove", move || {
                    let result = remove_clean_worktree(&parent, &entry.path);
                    let snapshot = git_status::force_refresh(&workspace);
                    let statuses = probe_all_worktrees(&snapshot.worktrees);
                    WorktreeOpOutcome::Removed {
                        result,
                        snapshot,
                        statuses,
                    }
                });
                ViewAction::None
            }
            KeyCode::Enter => {
                if let Some(entry) = self.selected_entry() {
                    let path = entry.path.display().to_string();
                    let current = self
                        .current_flags
                        .get(self.selected)
                        .copied()
                        .unwrap_or(false);
                    if current {
                        self.set_status("Already in this worktree", false);
                        ViewAction::None
                    } else {
                        ViewAction::EmitAndClose(ViewEvent::CommandPaletteSelected {
                            action: crate::tui::views::CommandPaletteAction::ExecuteCommand {
                                command: format!("/cd {path}"),
                            },
                        })
                    }
                } else {
                    ViewAction::None
                }
            }
            _ => ViewAction::None,
        }
    }

    fn handle_create_key(&mut self, key: KeyEvent) -> ViewAction {
        match key.code {
            KeyCode::Esc => {
                self.mode = Mode::List;
                ViewAction::None
            }
            KeyCode::Backspace => {
                self.create_buffer.pop();
                ViewAction::None
            }
            KeyCode::Char('b') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.create_as_new_branch = !self.create_as_new_branch;
                ViewAction::None
            }
            KeyCode::Enter => {
                if self.pending_op.is_some() {
                    return ViewAction::None;
                }
                let name = self.create_buffer.trim();
                if let Some(message) = worktree_name_error(name) {
                    self.set_status(tr(self.locale, message).into_owned(), true);
                    return ViewAction::None;
                }
                let path = self
                    .workspace
                    .join(".cw-worktrees")
                    .join(name.replace('/', "-"));
                let repo = self.parent_checkout();
                let branch = name.to_string();
                let new_branch = self.create_as_new_branch;
                let workspace = self.workspace.clone();
                let session = self.setup_session.clone();
                self.set_status(format!("Creating worktree {branch}..."), false);
                self.spawn_op(
                    "worktree-create",
                    move || match git_status::create_worktree(&repo, &path, &branch, new_branch) {
                        Ok(()) => {
                            let (setup_notice, setup_error) =
                                match run_approved_worktree_setup(&repo, &path, &session) {
                                    Ok(notice) => (notice, None),
                                    Err(err) => (None, Some(format!("{err:#}"))),
                                };
                            let snapshot = git_status::force_refresh(&workspace);
                            let statuses = probe_all_worktrees(&snapshot.worktrees);
                            WorktreeOpOutcome::Created {
                                path,
                                snapshot,
                                statuses,
                                setup_notice,
                                setup_error,
                            }
                        }
                        Err(err) => WorktreeOpOutcome::Failed(format!("Create failed: {err}")),
                    },
                );
                ViewAction::None
            }
            KeyCode::Char(c)
                if !key.modifiers.contains(KeyModifiers::CONTROL)
                    && !key.modifiers.contains(KeyModifiers::ALT) =>
            {
                self.create_buffer.push(c);
                ViewAction::None
            }
            _ => ViewAction::None,
        }
    }

    fn handle_setup_key(&mut self, key: KeyEvent) -> ViewAction {
        if key.code == KeyCode::Esc {
            self.mode = Mode::List;
            self.setup_review = None;
        } else if let Some(review) = &mut self.setup_review {
            review.handle_key(self.locale, key);
        }
        ViewAction::None
    }

    fn handle_compare_key(&mut self, key: KeyEvent) -> ViewAction {
        match key.code {
            KeyCode::Esc => {
                self.mode = Mode::List;
                self.compare_against = None;
                self.diff_summary = None;
                ViewAction::None
            }
            KeyCode::Enter => {
                let Some(path) = self.compare_against.clone() else {
                    return ViewAction::None;
                };
                ViewAction::Emit(ViewEvent::StatusToast {
                    level: crate::tui::app::StatusToastLevel::Info,
                    message: format!(
                        "Diff against {}: use /diff or context-menu Diff on a file",
                        path.display()
                    ),
                })
            }
            _ => ViewAction::None,
        }
    }

    fn render_list(&self, area: Rect, buf: &mut Buffer) {
        let mut lines: Vec<Line<'static>> = Vec::new();
        let status_rows = self.status.as_deref().map_or_else(Vec::new, |status| {
            let mut rows =
                crate::tui::worktree_setup_review::wrap_rows(status, usize::from(area.width));
            rows.truncate(usize::from(area.height / 3).max(1));
            rows
        });
        let branch = self.last_snapshot.branch.as_deref().unwrap_or("detached");
        lines.push(Line::from(vec![
            Span::styled("repo ", Style::default().fg(palette::TEXT_MUTED)),
            Span::styled(
                branch.to_string(),
                Style::default()
                    .fg(palette::WHALE_ACTION)
                    .add_modifier(Modifier::BOLD),
            ),
            if self.last_snapshot.dirty {
                Span::styled(" *", Style::default().fg(palette::STATUS_WARNING))
            } else {
                Span::raw("")
            },
        ]));
        lines.push(Line::from(Span::styled(
            truncate_line_to_width(
                "c create · d diff · m merge · p pr · x remove · s setup · r refresh · Esc close",
                usize::from(area.width),
            ),
            Style::default().fg(palette::TEXT_HINT),
        )));
        lines.push(Line::from(""));

        if let Some(error) = self.last_snapshot.worktrees_error.as_deref() {
            lines.push(Line::from(Span::styled(
                truncate_line_to_width(
                    &tr(self.locale, MessageId::WorktreeListStale).replace("{error}", error),
                    usize::from(area.width),
                ),
                Style::default().fg(palette::STATUS_WARNING),
            )));
        }
        if self.entries().is_empty() {
            if self.last_snapshot.worktrees_error.is_none() {
                lines.push(Line::from(Span::styled(
                    tr(self.locale, MessageId::WorktreeNoneListed),
                    Style::default().fg(palette::TEXT_MUTED),
                )));
            }
        } else {
            let entries = self.entries();
            let header_lines = lines.len();
            let status_lines = if area.height >= 5 && !status_rows.is_empty() {
                status_rows.len() + 1
            } else {
                0
            };
            let visible_rows = usize::from(area.height)
                .saturating_sub(header_lines + status_lines)
                .max(1);
            let selected_idx = self.selected.min(entries.len().saturating_sub(1));
            let scroll = selected_idx
                .saturating_add(1)
                .saturating_sub(visible_rows)
                .min(entries.len().saturating_sub(visible_rows));
            for (i, entry) in entries.iter().enumerate().skip(scroll).take(visible_rows) {
                let selected = i == selected_idx;
                let current = self.current_flags.get(i).copied().unwrap_or(false);
                let live = self.worktree_statuses.get(&entry.path);
                let marker = if selected { "▸ " } else { "  " };
                let cur = if current { " · current" } else { "" };
                let locked = if entry.locked { " 🔒" } else { "" };
                let branch = live
                    .and_then(|s| s.branch_label.as_deref())
                    .or(entry.branch.as_deref())
                    .unwrap_or("detached");
                let mut ab = String::new();
                if let Some(s) = live {
                    if s.ahead > 0 {
                        ab.push_str(&format!(" ↑{}", s.ahead));
                    }
                    if s.behind > 0 {
                        ab.push_str(&format!(" ↓{}", s.behind));
                    }
                }
                let state_badge = match live {
                    Some(s) if s.dirty => format!(" * ({})", s.summary),
                    Some(_) => " clean".to_string(),
                    None => String::new(),
                };
                let path = entry
                    .path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or_else(|| entry.path.to_str().unwrap_or("?"));
                let text = format!("{marker}{path} · {branch}{ab}{state_badge}{cur}{locked}");
                let style = if selected {
                    menu_style::selected_row_style_with_fg(palette::WHALE_ACTION)
                } else if live.is_some_and(|s| s.dirty) {
                    Style::default().fg(palette::STATUS_WARNING)
                } else if current {
                    Style::default().fg(palette::WHALE_LIVE)
                } else {
                    Style::default().fg(palette::TEXT_PRIMARY)
                };
                let rail = if selected { "▌" } else { " " };
                lines.push(Line::from(vec![
                    Span::styled(rail, Style::default().fg(palette::WHALE_ACTION)),
                    Span::styled(
                        truncate_line_to_width(&text, usize::from(area.width.saturating_sub(2))),
                        style,
                    ),
                ]));
            }
        }

        if !status_rows.is_empty() {
            lines.push(Line::from(""));
            let status_color = if self.status_is_error {
                palette::STATUS_WARNING
            } else {
                palette::TEXT_MUTED
            };
            lines.extend(
                status_rows
                    .into_iter()
                    .map(|row| Line::from(Span::styled(row, Style::default().fg(status_color)))),
            );
        }

        Paragraph::new(lines).render(area, buf);
    }

    fn render_create(&self, area: Rect, buf: &mut Buffer) {
        let kind = if self.create_as_new_branch {
            "new branch"
        } else {
            "existing branch"
        };
        let status_color = if self.status_is_error {
            palette::STATUS_WARNING
        } else {
            palette::TEXT_MUTED
        };
        let lines = vec![
            Line::from(Span::styled(
                "Create worktree",
                Style::default()
                    .fg(palette::TEXT_PRIMARY)
                    .add_modifier(Modifier::BOLD),
            )),
            Line::from(Span::styled(
                format!("Ctrl+B toggle · currently: {kind}"),
                Style::default().fg(palette::TEXT_HINT),
            )),
            Line::from(""),
            Line::from(vec![
                Span::styled("name › ", Style::default().fg(palette::TEXT_MUTED)),
                Span::styled(
                    self.create_buffer.clone(),
                    Style::default().fg(palette::WHALE_ACTION),
                ),
                Span::styled("█", Style::default().fg(palette::TEXT_HINT)),
            ]),
            Line::from(""),
            Line::from(Span::styled(
                tr(self.locale, MessageId::WorktreeCreateFooter),
                Style::default().fg(palette::TEXT_HINT),
            )),
            if let Some(status) = &self.status {
                Line::from(Span::styled(
                    truncate_line_to_width(status, usize::from(area.width)),
                    Style::default().fg(status_color),
                ))
            } else {
                Line::from("")
            },
        ];
        Paragraph::new(lines).render(area, buf);
    }

    fn render_compare(&self, area: Rect, buf: &mut Buffer) {
        let path = self
            .compare_against
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "(none)".into());
        let mut lines = vec![
            Line::from(Span::styled(
                "Diff summary against base branch",
                Style::default()
                    .fg(palette::TEXT_PRIMARY)
                    .add_modifier(Modifier::BOLD),
            )),
            Line::from(Span::styled(
                truncate_line_to_width(&path, usize::from(area.width)),
                Style::default().fg(palette::WHALE_LIVE),
            )),
            Line::from(""),
        ];

        if let Some(summary) = &self.diff_summary {
            lines.push(Line::from(Span::styled(
                format!(
                    "{} vs {} · ↑{} ahead · ↓{} behind",
                    summary.branch, summary.base, summary.ahead, summary.behind
                ),
                Style::default().fg(palette::WHALE_ACTION),
            )));
            if let Some(dirty) = &summary.dirty_summary {
                lines.push(Line::from(Span::styled(
                    format!("Working tree: {dirty}"),
                    Style::default().fg(palette::STATUS_WARNING),
                )));
            }
            lines.push(Line::from(""));
            if summary.stat_lines.is_empty() {
                lines.push(Line::from(Span::styled(
                    "No committed diff against base branch.",
                    Style::default().fg(palette::TEXT_MUTED),
                )));
            } else {
                let max_rows = usize::from(area.height).saturating_sub(8);
                for stat in summary.stat_lines.iter().take(max_rows) {
                    lines.push(Line::from(Span::styled(
                        truncate_line_to_width(stat, usize::from(area.width)),
                        Style::default().fg(palette::TEXT_PRIMARY),
                    )));
                }
            }
        } else if let Some(status) = &self.status {
            let color = if self.status_is_error {
                palette::STATUS_WARNING
            } else {
                palette::TEXT_MUTED
            };
            lines.push(Line::from(Span::styled(
                truncate_line_to_width(status, usize::from(area.width)),
                Style::default().fg(color),
            )));
        }

        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            "Enter: diff workflow hint · Esc back",
            Style::default().fg(palette::TEXT_HINT),
        )));
        Paragraph::new(lines).render(area, buf);
    }
}

fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let width = width.min(area.width);
    let height = height.min(area.height);
    Rect {
        x: area.x.saturating_add(area.width.saturating_sub(width) / 2),
        y: area
            .y
            .saturating_add(area.height.saturating_sub(height) / 2),
        width,
        height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    use tempfile::tempdir;

    fn run_git(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .expect("git command");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn init_repo(dir: &Path) {
        run_git(dir, &["init", "-b", "main"]);
        run_git(dir, &["config", "user.email", "wt@test"]);
        run_git(dir, &["config", "user.name", "wt"]);
        run_git(dir, &["config", "core.autocrlf", "false"]);
        std::fs::write(dir.join("base.txt"), "base\n").unwrap();
        run_git(dir, &["add", "base.txt"]);
        run_git(dir, &["commit", "-m", "init"]);
    }

    #[cfg(unix)]
    #[test]
    fn worktree_reads_start_no_program_named_by_repository_config() {
        let dir = tempdir().unwrap();
        let outside = tempdir().unwrap();
        let marker = outside.path().join("ran");
        init_repo(dir.path());
        run_git(
            dir.path(),
            &[
                "config",
                "core.fsmonitor",
                &format!("echo ran >> '{}'; false", marker.display()),
            ],
        );
        run_git(dir.path(), &["status", "--porcelain"]);
        assert!(marker.exists(), "positive control did not run");
        std::fs::remove_file(&marker).unwrap();

        assert_eq!(working_tree_is_clean(dir.path(), true), Ok(true));
        assert!(!marker.exists());
        std::fs::write(dir.path().join("new.txt"), "x").unwrap();
        assert_eq!(working_tree_is_clean(dir.path(), true), Ok(false));
        assert!(!marker.exists());
    }

    #[test]
    fn comparison_checkouts_use_the_reviewed_commit_and_keep_local_edits_out() {
        let tmp = tempdir().unwrap();
        let workspace = tmp.path().canonicalize().unwrap();
        init_repo(&workspace);
        let base = comparison_base(&workspace).unwrap();
        std::fs::write(workspace.join("base.txt"), "uncommitted").unwrap();
        assert!(!workspace.join(".cw-worktrees").exists());
        for name in ["ask-red", "ask-blue"] {
            let path = comparison_checkout(&workspace, &base, name).unwrap();
            let path = workspace.join(path);
            assert_eq!(comparison_base(&path).unwrap(), base);
            assert_eq!(
                std::fs::read_to_string(path.join("base.txt")).unwrap(),
                "base\n"
            );
        }
        assert!(comparison_checkout(&workspace, &base, "ask-red").is_err());
        let red = Path::new(".cw-worktrees").join("ask-red");
        rollback_comparison_checkout(&workspace, &base, &red).unwrap();
        assert!(!workspace.join(red).exists());
        assert!(workspace.join(".cw-worktrees/ask-blue/base.txt").is_file());
        assert!(comparison_checkout(&workspace, &base, "ask-../outside").is_err());
        run_git(&workspace, &["commit", "-am", "changed"]);
        assert!(comparison_checkout(&workspace, &base, "ask-stale").is_err());
        assert!(!workspace.join(".cw-worktrees/ask-stale").exists());
    }

    #[test]
    fn manager_constructs_from_workspace() {
        let view = WorktreeManagerView::new(std::env::temp_dir());
        assert_eq!(view.mode, Mode::List);
    }

    #[test]
    fn truncation_keeps_whole_emoji_and_cjk_clusters_within_width() {
        let family = "👨‍👩‍👧‍👦".repeat(8);
        let clipped = truncate_line_to_width(&family, 10);
        assert!(unicode_width::UnicodeWidthStr::width(clipped.as_str()) <= 10);
        assert!(clipped.ends_with("..."));
        assert!(
            clipped
                .trim_end_matches("...")
                .chars()
                .count()
                .is_multiple_of(7)
        );
        let cjk = truncate_line_to_width("工作树工作树工作树", 7);
        assert!(unicode_width::UnicodeWidthStr::width(cjk.as_str()) <= 7);
        assert!(cjk.ends_with("..."));
    }

    #[test]
    fn create_mode_accepts_sanitized_paste_and_list_ignores_paste() {
        let mut view = WorktreeManagerView::new(std::env::temp_dir());
        assert!(!view.handle_paste("feat/demo\r\n"));
        assert!(view.create_buffer.is_empty());

        view.handle_key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE));
        assert_eq!(view.mode, Mode::Create);
        assert!(view.handle_paste("feat/demo\t1\r\n"));
        assert_eq!(view.create_buffer, "feat/demo 1");
        assert!(view.handle_paste("\r\n"));
        assert_eq!(view.create_buffer, "feat/demo 1");
    }

    #[test]
    fn c_enters_create_mode_and_p_copies_pr_command() {
        let mut view = WorktreeManagerView::new(std::env::temp_dir());
        view.last_snapshot.worktrees = vec![WorktreeEntry {
            path: PathBuf::from("/tmp/repo-wt"),
            branch: Some("feat/worktree-loop".to_string()),
            bare: false,
            locked: false,
        }];
        view.recompute_current_flags();

        let action = view.handle_key(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::NONE));
        match action {
            ViewAction::Emit(ViewEvent::CopyToClipboard { text, .. }) => {
                assert_eq!(text, "gh pr create --head feat/worktree-loop");
            }
            other => panic!("expected CopyToClipboard, got {other:?}"),
        }

        view.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE));
        assert_eq!(view.mode, Mode::Create);
    }

    #[test]
    fn stale_worktrees_cannot_be_merged_or_removed() {
        let mut view = WorktreeManagerView::new(std::env::temp_dir());
        view.last_snapshot.worktrees = ["main", "topic"]
            .map(|name| WorktreeEntry {
                path: view.workspace.join(name),
                branch: Some(name.into()),
                bare: false,
                locked: false,
            })
            .to_vec();
        view.last_snapshot.worktrees_error = Some("timed out".into());
        view.selected = 1;
        for key in ['m', 'x'] {
            view.status = None;
            let _ = view.handle_list_key(KeyEvent::new(KeyCode::Char(key), KeyModifiers::NONE));
            assert!(view.pending_op.is_none());
            assert!(view.status_is_error);
            assert!(view.status.as_ref().unwrap().contains("timed out"));
        }
    }
    #[test]
    fn render_reports_an_unreadable_worktree_list_instead_of_an_empty_one() {
        let mut view = WorktreeManagerView::new(std::env::temp_dir());
        view.last_snapshot.worktrees = Vec::new();
        view.last_snapshot.worktrees_error = Some("timed out".to_string());
        let area = Rect::new(0, 0, 90, 24);
        let mut buf = Buffer::empty(area);
        view.render_list(area, &mut buf);
        let text = buf
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>();
        assert!(text.contains("Worktree list may be out of date: timed out"));
        assert!(!text.contains(tr(Locale::En, MessageId::WorktreeNoneListed).as_ref()));
    }

    #[test]
    fn render_shows_live_dirty_indicator_and_branch_status_without_subprocesses() {
        let mut view = WorktreeManagerView::new(std::env::temp_dir());
        let wt_path = PathBuf::from("/nonexistent-path-never-shelled/wt-a");
        view.last_snapshot.worktrees = vec![WorktreeEntry {
            path: wt_path.clone(),
            branch: Some("feat/live".to_string()),
            bare: false,
            locked: false,
        }];
        view.worktree_statuses.insert(
            wt_path,
            WorktreeLiveStatus {
                dirty: true,
                summary: "1 modified".to_string(),
                branch_label: Some("feat/live".to_string()),
                ahead: 2,
                behind: 1,
            },
        );
        view.recompute_current_flags();

        let area = Rect::new(0, 0, 90, 24);
        let mut buf = Buffer::empty(area);
        view.render(area, &mut buf);
        let rendered = buf
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>();
        assert!(rendered.contains("feat/live"), "{rendered}");
        assert!(rendered.contains("↑2"), "{rendered}");
        assert!(rendered.contains("↓1"), "{rendered}");
        assert!(rendered.contains("* (1 modified)"), "{rendered}");
    }

    #[test]
    fn bring_back_refuses_dirty_parent_and_fast_forwards_when_clean() {
        let dir = tempdir().unwrap();
        let repo = dir.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        init_repo(&repo);

        let wt = dir.path().join("wt-feature");
        run_git(
            &repo,
            &[
                "worktree",
                "add",
                "-b",
                "feat/bring-back",
                wt.to_str().unwrap(),
            ],
        );
        std::fs::write(wt.join("feature.txt"), "hello\n").unwrap();
        run_git(&wt, &["add", "feature.txt"]);
        run_git(&wt, &["commit", "-m", "add feature"]);

        std::fs::write(repo.join("dirty.txt"), "uncommitted\n").unwrap();
        let err = bring_back_worktree_branch(&repo, "feat/bring-back")
            .expect_err("dirty parent checkout must refuse merge");
        assert!(err.contains("parent checkout is dirty"), "{err}");
        assert!(!repo.join("feature.txt").exists());

        std::fs::remove_file(repo.join("dirty.txt")).unwrap();
        let msg = bring_back_worktree_branch(&repo, "feat/bring-back")
            .expect("clean parent checkout must fast-forward merge");
        assert!(msg.contains("Fast-forward merged"), "{msg}");
        assert!(repo.join("feature.txt").is_file());
    }

    #[test]
    fn remove_clean_worktree_refuses_dirty_and_removes_clean() {
        let dir = tempdir().unwrap();
        let repo = dir.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        init_repo(&repo);

        let wt = dir.path().join("wt-remove");
        run_git(
            &repo,
            &[
                "worktree",
                "add",
                "-b",
                "feat/removable",
                wt.to_str().unwrap(),
            ],
        );

        std::fs::write(wt.join("untracked.txt"), "keep\n").unwrap();
        let err =
            remove_clean_worktree(&repo, &wt).expect_err("dirty worktree must not be removed");
        assert!(err.contains("worktree is dirty"), "{err}");
        assert!(wt.exists());

        std::fs::remove_file(wt.join("untracked.txt")).unwrap();
        let msg = remove_clean_worktree(&repo, &wt).expect("clean worktree must be removed");
        assert!(msg.contains("Removed clean worktree"), "{msg}");
        assert!(!wt.exists());
    }

    #[test]
    fn diff_summary_reports_ahead_count_and_stat_against_base() {
        let dir = tempdir().unwrap();
        let repo = dir.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        init_repo(&repo);

        let wt = dir.path().join("wt-diff");
        run_git(
            &repo,
            &[
                "worktree",
                "add",
                "-b",
                "feat/diff-check",
                wt.to_str().unwrap(),
            ],
        );
        std::fs::write(wt.join("delta.txt"), "line1\nline2\n").unwrap();
        run_git(&wt, &["add", "delta.txt"]);
        run_git(&wt, &["commit", "-m", "add delta"]);

        let entries = vec![
            WorktreeEntry {
                path: repo.clone(),
                branch: Some("main".to_string()),
                bare: false,
                locked: false,
            },
            WorktreeEntry {
                path: wt.clone(),
                branch: Some("feat/diff-check".to_string()),
                bare: false,
                locked: false,
            },
        ];
        let summary =
            compute_worktree_diff_summary(&repo, &entries, &entries[1]).expect("diff summary");
        assert_eq!(summary.base, "main");
        assert_eq!(summary.ahead, 1);
        assert_eq!(summary.behind, 0);
        assert!(
            summary.stat_lines.iter().any(|l| l.contains("delta.txt")),
            "{:?}",
            summary.stat_lines
        );
    }

    #[test]
    fn render_list_clamps_scroll_window_to_keep_selected_row_visible() {
        let mut view = WorktreeManagerView::new(std::env::temp_dir());
        view.last_snapshot.worktrees = (0..12)
            .map(|i| WorktreeEntry {
                path: PathBuf::from(format!("/nonexistent/wt-{i:02}")),
                branch: Some(format!("feat/branch-{i:02}")),
                bare: false,
                locked: false,
            })
            .collect();
        view.recompute_current_flags();
        for _ in 0..11 {
            view.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        }
        assert_eq!(view.selected, 11);

        let area = Rect::new(0, 0, 84, 10);
        let mut buf = Buffer::empty(area);
        view.render(area, &mut buf);
        let rendered = buf
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>();
        assert!(rendered.contains("wt-11"), "{rendered}");
        assert!(rendered.contains("feat/branch-11"), "{rendered}");
    }
}
