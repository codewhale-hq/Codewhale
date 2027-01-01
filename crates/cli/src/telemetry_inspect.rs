//! `codewhale config telemetry --show-pending` and `--show-sent`: read-only
//! views of what usage reporting holds and what it last sent.

use std::fmt::Write as _;
use std::path::Path;

use anyhow::Result;
use clap::Args;
use codewhale_config::{ConfigStore, ConfigToml};
use codewhale_telemetry as telemetry;
use codewhale_telemetry::local::inspect::{PendingFacts, SentMode, SentRecord, UnsentSession};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Args)]
pub(crate) struct ShowArgs {
    /// Print the usage facts and session reports waiting on this machine.
    #[arg(long)]
    pub(crate) show_pending: bool,
    /// Print the last request bodies the collector accepted, or written when delivery is off.
    #[arg(long)]
    pub(crate) show_sent: bool,
}

impl ShowArgs {
    pub(crate) fn requested(self) -> bool {
        self.show_pending || self.show_sent
    }
}

pub(crate) fn is_read_only(command: &super::ConfigCommand) -> bool {
    match command {
        super::ConfigCommand::Telemetry { show, .. } => show.requested(),
        super::ConfigCommand::Path | super::ConfigCommand::Doctor => true,
        _ => false,
    }
}

pub(crate) fn telemetry_preference_status(preference: Option<bool>) -> &'static str {
    let (enabled, source) = codewhale_config::resolved_telemetry_consent(preference);
    if !enabled {
        return match source {
            codewhale_config::TelemetrySource::Env => "Off (environment, flag or selected profile)",
            _ => "Off (saved preference)",
        };
    }
    match telemetry::load_setup_state_for_decision() {
        Some(state) if state.telemetry_opted_out() => "Off (saved opt-out)",
        None => "Off (privacy state unreadable)",
        Some(_) => match source {
            codewhale_config::TelemetrySource::Default => "On (default)",
            codewhale_config::TelemetrySource::Env | codewhale_config::TelemetrySource::Cli => {
                "On (environment or run preference)"
            }
            codewhale_config::TelemetrySource::Config => "On (saved preference)",
        },
    }
}

pub(crate) fn telemetry_status(config: &ConfigToml) -> &'static str {
    if telemetry::managed_telemetry_off(config) {
        return "Off (managed configuration)";
    }
    telemetry_preference_status(config.telemetry)
}

fn delivery_line(endpoint: Option<&str>) -> String {
    match endpoint {
        Some(endpoint) => format!("Delivery: POST to {endpoint}"),
        None => "Delivery: off (telemetry_endpoint is empty; batches are written to dryrun.jsonl)"
            .to_string(),
    }
}

fn render_pending(pending: &[PendingFacts]) -> String {
    let mut out = String::new();
    let count: usize = pending.iter().map(|group| group.events.len()).sum();
    if count == 0 {
        out.push_str("Waiting for the next totals report: nothing.\n");
    } else {
        let _ = writeln!(out, "Waiting for the next totals report: {count} event(s).");
        for group in pending {
            let sender = group.sender.map_or_else(
                || "any session".to_string(),
                |surface| format!("a {} session", surface.as_str()),
            );
            let _ = writeln!(out, "  Sent by {sender}:");
            for event in &group.events {
                if let Ok(line) = serde_json::to_string(event) {
                    let _ = writeln!(out, "    {line}");
                }
            }
        }
    }
    out
}

fn render_unsent(sessions: &[UnsentSession]) -> String {
    let mut out = String::new();
    if sessions.is_empty() {
        out.push_str("Session reports not sent yet: none.\n");
    } else {
        let _ = writeln!(
            out,
            "Session reports not sent yet: {}. A session still running sends its own when it \
             ends. Of the rest, up to {} of the newest, none older than {} days, are sent when \
             Codewhale next starts in a terminal, with exec or as a server. Any others are \
             deleted then.",
            sessions.len(),
            telemetry::spool::MAX_RECOVERED,
            telemetry::spool::MAX_AGE.as_secs() / 86_400,
        );
        for session in sessions {
            let _ = writeln!(
                out,
                "  From a {} session, version {}:",
                session.surface.as_str(),
                session.app_version
            );
            for event in &session.events {
                if let Ok(line) = serde_json::to_string(event) {
                    let _ = writeln!(out, "    {line}");
                }
            }
        }
    }
    out.push_str(
        "A running session adds its counts when it ends. --show-sent lists them after they are \
         sent.\n",
    );
    out
}

fn render_sent(records: &[SentRecord]) -> String {
    let mut out = String::new();
    if records.is_empty() {
        out.push_str("Recent request bodies: none recorded.\n");
        return out;
    }
    let _ = writeln!(
        out,
        "Recent request bodies ({}, oldest first). In totals reports (schema 7) a fixed example \
         replaces the one-time random value.",
        records.len()
    );
    for record in records {
        let mode = match record.mode {
            SentMode::Sent => "sent",
            SentMode::DryRun => "written to dryrun.jsonl, not sent",
        };
        let _ = writeln!(out, "  {} ({mode})", record.at);
        let _ = writeln!(out, "  {}", record.body);
    }
    out
}

pub(crate) fn report(
    status: &str,
    endpoint: Option<&str>,
    root: Option<&Path>,
    show: ShowArgs,
) -> String {
    let mut out = format!("Usage reporting: {status}\n{}\n", delivery_line(endpoint));
    let Some(root) = root else {
        out.push_str("No Codewhale home could be resolved, so nothing is stored.\n");
        return out;
    };
    if show.show_pending {
        out.push_str(&render_pending(&telemetry::local::inspect::pending_facts(
            root,
        )));
        out.push_str(&render_unsent(&telemetry::local::inspect::unsent_sessions(
            root,
        )));
    }
    if show.show_sent {
        out.push_str(&render_sent(&telemetry::local::inspect::sent_records(root)));
    }
    out
}

pub(crate) fn run(store: &ConfigStore, show: ShowArgs) -> Result<()> {
    let resolved = store
        .config
        .resolve_runtime_options(&codewhale_config::CliRuntimeOverrides::default());
    let root = codewhale_paths::codewhale_home()
        .ok()
        .flatten()
        .map(|home| home.join(telemetry::TELEMETRY_DIR));
    print!(
        "{}",
        report(
            telemetry_status(&store.config),
            resolved.telemetry_endpoint.as_deref(),
            root.as_deref(),
            show,
        )
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_report_reads_an_empty_home_without_creating_anything() {
        let home = tempfile::tempdir().expect("home");
        let root = home.path().join(telemetry::TELEMETRY_DIR);
        let show = ShowArgs {
            show_pending: true,
            show_sent: true,
        };
        let text = report("On (default)", None, Some(&root), show);
        assert!(text.starts_with("Usage reporting: On (default)\nDelivery: off"));
        assert!(text.contains("Waiting for the next totals report: nothing."));
        assert!(text.contains("Session reports not sent yet: none."));
        assert!(text.contains("Recent request bodies: none recorded."));
        assert!(!root.exists(), "inspection never creates telemetry state");

        let text = report(
            "Off (saved preference)",
            Some("https://telemetry.codewhale.net/v1/telemetry"),
            None,
            show,
        );
        assert!(text.contains("Delivery: POST to https://telemetry.codewhale.net/v1/telemetry"));
        assert!(text.contains("nothing is stored"));
    }

    #[test]
    fn the_report_lists_session_reports_that_have_not_been_sent() {
        let home = tempfile::tempdir().expect("home");
        let root = home.path().join(telemetry::TELEMETRY_DIR);
        let spool = telemetry::spool::dir(&root);
        std::fs::create_dir_all(&spool).expect("spool");
        let header = r#"{"spool":1,"schema_version":4,"notice_version":6,"app_version":"0.10.6","git_sha":null,"surface":"cli","tty":true}"#;
        let start = r#"{"event":"session_start","source":"unknown"}"#;
        let path = spool.join(format!("{}.jsonl", "a".repeat(32)));
        std::fs::write(&path, format!("{header}\n{start}\n")).expect("spool file");
        std::fs::write(
            spool.join(format!("{}.jsonl", "b".repeat(32))),
            format!("{header}\n"),
        )
        .expect("empty spool file");
        let before = std::fs::read(&path).expect("spool file");
        let show = ShowArgs {
            show_pending: true,
            show_sent: false,
        };

        let text = report("On (default)", None, Some(&root), show);
        assert!(text.contains("Session reports not sent yet: 1."), "{text}");
        assert!(
            text.contains(&format!(
                "  From a cli session, version 0.10.6:\n    {start}\n"
            )),
            "{text}"
        );
        assert_eq!(std::fs::read(&path).expect("spool file"), before);
        assert_eq!(std::fs::read_dir(&spool).expect("spool").count(), 2);

        std::fs::write(root.join("disabled"), "").expect("tombstone");
        let text = report("Off (saved preference)", None, Some(&root), show);
        assert!(
            text.contains("Session reports not sent yet: none."),
            "{text}"
        );
    }

    #[test]
    fn the_report_prints_waiting_facts_and_recorded_bodies_verbatim() {
        let home = tempfile::tempdir().expect("home");
        let root = home.path().join(telemetry::TELEMETRY_DIR);
        std::fs::create_dir_all(&root).expect("root");
        let today = chrono::Utc::now().format("%Y-%m-%d");
        std::fs::write(
            root.join("ledger.json"),
            format!(
                r#"{{"version":1,"preexisting":false,"tracks":{{}},"features":{{}},"activation":{{}},"pending":[
                {{"day":"{today}","surface":null,"event":{{"event":"activity_day","scope":"home","level":"launch","run_class":"interactive","gap_days":null,"age_days":0}}}},
                {{"day":"{today}","surface":"tui","feature":{{"run_class":"interactive","feature":"agent","stage":"first"}}}}
                ],"health":{{"flush_ok":0,"flush_failed":0,"events_dropped":0,"spools_recovered":0,"spools_expired":0,"reports_expired":0,"restart_loop_suppressed":0}}}}"#
            ),
        )
        .expect("ledger");
        let body = r#"{"schema_version":7,"events":[]}"#;
        std::fs::write(
            root.join("sent.jsonl"),
            format!(
                "{}\n",
                serde_json::json!({ "at": "2026-12-20T12:00:00Z", "mode": "dry_run", "body": body })
            ),
        )
        .expect("sent");
        let before = std::fs::read(root.join("ledger.json")).expect("ledger");

        let text = report(
            "On (default)",
            None,
            Some(&root),
            ShowArgs {
                show_pending: true,
                show_sent: true,
            },
        );
        assert!(
            text.contains("Waiting for the next totals report: 2 event(s)."),
            "{text}"
        );
        assert!(
            text.contains("  Sent by any session:\n    {\"event\":\"activity_day\""),
            "{text}"
        );
        assert!(
            text.contains(
                "  Sent by a tui session:\n    {\"event\":\"feature_day\",\"run_class\":\"interactive\",\"days_ago\":0,\"features\":{\"agent\":\"first\"}}"
            ),
            "{text}"
        );
        assert!(
            text.contains(&format!(
                "  2026-12-20T12:00:00Z (written to dryrun.jsonl, not sent)\n  {body}\n"
            )),
            "{text}"
        );
        assert_eq!(
            std::fs::read(root.join("ledger.json")).expect("ledger"),
            before
        );

        let only_sent = report(
            "On (default)",
            None,
            Some(&root),
            ShowArgs {
                show_pending: false,
                show_sent: true,
            },
        );
        assert!(!only_sent.contains("Waiting for the next totals report"));
        assert!(!only_sent.contains("Session reports not sent yet"));
    }
}
