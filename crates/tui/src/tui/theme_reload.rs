use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use codewhale_localization::MessageId;
use codewhale_palette::{
    ThemeContrastViolation, ThemeId, ThemeImportReport, USER_THEME_PREFIX, UiTheme,
    import_theme_file, load_user_theme_path, theme_contrast_violations, user_theme_file,
};
use tokio::sync::mpsc::Sender;

use crate::tui::app::{App, DispatchApplyFn, StatusToastLevel};
use crate::tui::history::HistoryCell;

const POLL_INTERVAL: Duration = Duration::from_millis(750);
const SETTLE_DELAY: Duration = Duration::from_millis(150);
const MAX_LISTED_PAIRS: usize = 4;

type Stamp = Option<(Option<SystemTime>, u64)>;
type ReloadOutcome = Result<(ThemeId, UiTheme, Vec<ThemeContrastViolation>), String>;

#[derive(Default)]
pub(crate) struct ThemeReloadWatch {
    active: Option<ActiveWatch>,
}

impl ThemeReloadWatch {
    #[cfg(test)]
    pub(crate) fn watching(&self) -> Option<&str> {
        self.active
            .as_ref()
            .filter(|active| !active.task.is_finished())
            .map(|active| active.selector.as_str())
    }
}

struct ActiveWatch {
    selector: String,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for ActiveWatch {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub(crate) fn install_dispatch_mailbox(app: &mut App, mailbox: Sender<DispatchApplyFn>) {
    app.dispatch_completion_tx = Some(mailbox);
    sync(app);
}

pub(crate) fn sync(app: &mut App) {
    let selector = app.theme_name.clone();
    if !selector.starts_with(USER_THEME_PREFIX) {
        app.theme_reload.active = None;
        return;
    }
    if app
        .theme_reload
        .active
        .as_ref()
        .is_some_and(|active| active.selector == selector && !active.task.is_finished())
    {
        return;
    }
    app.theme_reload.active = None;
    let (Some(mailbox), Ok(runtime), Ok(Some(path))) = (
        app.dispatch_completion_tx.clone(),
        tokio::runtime::Handle::try_current(),
        user_theme_file(&selector),
    ) else {
        return;
    };
    let task = runtime.spawn(watch(selector.clone(), path, mailbox));
    app.theme_reload.active = Some(ActiveWatch { selector, task });
}

async fn stamp(path: &Path) -> Stamp {
    tokio::fs::symlink_metadata(path)
        .await
        .ok()
        .map(|metadata| (metadata.modified().ok(), metadata.len()))
}

async fn watch(selector: String, path: PathBuf, mailbox: Sender<DispatchApplyFn>) {
    let mut last = stamp(&path).await;
    let mut ticker = tokio::time::interval(POLL_INTERVAL);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    ticker.tick().await;
    loop {
        ticker.tick().await;
        if stamp(&path).await == last {
            continue;
        }
        tokio::time::sleep(SETTLE_DELAY).await;
        last = stamp(&path).await;
        let worker_path = path.clone();
        let outcome = tokio::task::spawn_blocking(move || reload(&worker_path))
            .await
            .unwrap_or_else(|error| Err(format!("theme reload worker stopped: {error}")));
        let selector = selector.clone();
        let apply: DispatchApplyFn = Box::new(move |app, _, _| {
            apply_reload(app, &selector, outcome);
            Ok(())
        });
        if mailbox.send(apply).await.is_err() {
            return;
        }
    }
}

fn reload(path: &Path) -> ReloadOutcome {
    let (id, theme) = load_user_theme_path(path)?;
    let violations = theme_contrast_violations(&theme);
    Ok((id, theme, violations))
}

fn describe_violations(violations: &[ThemeContrastViolation]) -> String {
    let mut pairs: Vec<String> = violations
        .iter()
        .take(MAX_LISTED_PAIRS)
        .map(|violation| {
            format!(
                "{} {:.1}:1 < {:.1}:1",
                violation.pair, violation.ratio, violation.floor
            )
        })
        .collect();
    if violations.len() > MAX_LISTED_PAIRS {
        pairs.push(format!("+{}", violations.len() - MAX_LISTED_PAIRS));
    }
    pairs.join(", ")
}

fn contrast_warning(app: &App, selector: &str, violations: &[ThemeContrastViolation]) -> String {
    app.tr(MessageId::ThemeContrastBelowFloor)
        .replace("{selector}", selector)
        .replace("{count}", &violations.len().to_string())
        .replace("{pairs}", &describe_violations(violations))
}

pub(crate) fn apply_reload(app: &mut App, selector: &str, outcome: ReloadOutcome) {
    if app.theme_name != selector {
        return;
    }
    match outcome {
        Ok((id, theme, violations)) => {
            app.theme_id = id;
            app.ui_theme = app
                .background_color_override
                .map_or(theme, |background| theme.with_background_color(background));
            app.force_next_full_repaint = true;
            app.needs_redraw = true;
            if violations.is_empty() {
                let message = app
                    .tr(MessageId::ThemeReloaded)
                    .replace("{selector}", selector);
                app.push_status_toast(message, StatusToastLevel::Info, None);
            } else {
                let message = contrast_warning(app, selector, &violations);
                app.push_status_toast(message, StatusToastLevel::Warning, None);
            }
        }
        Err(error) => {
            let message = app
                .tr(MessageId::ThemeReloadFailed)
                .replace("{selector}", selector)
                .replace("{error}", &error);
            app.push_status_toast(message, StatusToastLevel::Warning, None);
            app.needs_redraw = true;
        }
    }
}

fn resolve_source(source: &str, workspace: &Path) -> PathBuf {
    let expanded = match source
        .strip_prefix("~/")
        .or_else(|| source.strip_prefix("~\\"))
    {
        Some(rest) => {
            dirs::home_dir().map_or_else(|| PathBuf::from(source), |home| home.join(rest))
        }
        None if source == "~" => dirs::home_dir().unwrap_or_else(|| PathBuf::from(source)),
        None => PathBuf::from(source),
    };
    if expanded.is_absolute() {
        expanded
    } else {
        workspace.join(expanded)
    }
}

pub(crate) fn start_import(
    app: &App,
    source: &str,
    name: Option<&str>,
    replace: bool,
) -> Result<String, String> {
    let failed = |error: &str| {
        app.tr(MessageId::ThemeImportFailed)
            .replace("{error}", error)
    };
    let path = resolve_source(source, &app.workspace);
    let mailbox = app
        .dispatch_completion_tx
        .clone()
        .ok_or_else(|| failed("the session is still starting"))?;
    let runtime = tokio::runtime::Handle::try_current()
        .map_err(|_| failed("no async runtime is available"))?;
    let started = app
        .tr(MessageId::ThemeImportStarted)
        .replace("{path}", &path.display().to_string());
    let name = name.map(str::to_string);
    runtime.spawn(async move {
        let outcome =
            tokio::task::spawn_blocking(move || import_theme_file(&path, name.as_deref(), replace))
                .await
                .unwrap_or_else(|error| Err(format!("theme import worker stopped: {error}")));
        let apply: DispatchApplyFn = Box::new(move |app, _, _| {
            finish_import(app, outcome);
            Ok(())
        });
        if mailbox.send(apply).await.is_err() {
            tracing::debug!(target: "theme_import", "UI loop closed before the import finished");
        }
    });
    Ok(started)
}

pub(crate) fn finish_import(app: &mut App, outcome: Result<ThemeImportReport, String>) {
    let report = match outcome {
        Ok(report) => report,
        Err(error) => {
            let content = app
                .tr(MessageId::ThemeImportFailed)
                .replace("{error}", &error);
            app.add_message(HistoryCell::System { content });
            return;
        }
    };
    let applied = crate::commands::set_config_value(app, "theme", &report.selector, true);
    app.force_next_full_repaint = true;
    if applied.is_error {
        let error = applied.message.unwrap_or_default();
        let content = app
            .tr(MessageId::ThemeImportFailed)
            .replace("{error}", &error);
        app.add_message(HistoryCell::System { content });
        return;
    }
    let mut lines = vec![
        app.tr(MessageId::ThemeImported)
            .replace("{format}", report.format.label())
            .replace("{selector}", &report.selector),
    ];
    if !report.adjustments.is_empty() {
        let tokens = report
            .adjustments
            .iter()
            .map(|adjustment| format!("{} ({})", adjustment.token, adjustment.surface))
            .collect::<Vec<_>>()
            .join(", ");
        lines.push(
            app.tr(MessageId::ThemeImportAdjusted)
                .replace("{tokens}", &tokens),
        );
    }
    if !report.remaining.is_empty() {
        lines.push(contrast_warning(app, &report.selector, &report.remaining));
    }
    lines.push(report.path.display().to_string());
    app.add_message(HistoryCell::System {
        content: lines.join("\n"),
    });
}

#[cfg(test)]
mod tests;
