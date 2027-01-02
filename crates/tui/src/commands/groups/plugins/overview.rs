use std::fmt::Write as _;

use codewhale_command_contract::facets::{
    CommandPluginContext, CommandPresentationContext, PluginAbout, PluginDetail,
    PluginMcpServerDetail,
};
use codewhale_engine::extension_host::{
    OwnerReport, owner_report, plugin_config_summary, registry::OwnerState,
};
use codewhale_tui_kit::ui_text::semantic_truncate;

use super::render::{
    ReviewTextContext, escape_review_text, render_bundle_detail, render_review_argv_value,
};

const TITLE_VERSION_COLUMNS: usize = 32;

pub(crate) fn line(
    presentation: &dyn CommandPresentationContext,
    key: &str,
    replacements: &[(&str, &str)],
) -> String {
    presentation
        .translate(key, replacements)
        .unwrap_or_default()
}

pub(crate) fn command_line<'a>(
    program: &'a str,
    arguments: impl IntoIterator<Item = &'a str>,
    context: ReviewTextContext,
) -> String {
    std::iter::once(program)
        .chain(arguments)
        .map(|word| {
            let simple = !word.is_empty()
                && word.chars().all(|ch| {
                    ch.is_ascii_alphanumeric()
                        || matches!(ch, '.' | '_' | '-' | '/' | ':' | '@' | '=' | ',' | '+')
                });
            if simple {
                escape_review_text(word, context)
            } else {
                show_hidden_characters(&render_review_argv_value(word, context))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn show_hidden_characters(value: &str) -> String {
    let mut shown = String::with_capacity(value.len());
    for ch in value.chars() {
        if ch.is_control() || codewhale_sanitize::sanitize::is_bidi_control(ch) {
            let _ = write!(shown, "\\u{:04x}", ch as u32);
        } else {
            shown.push(ch);
        }
    }
    shown
}

pub(crate) fn section(
    presentation: &dyn CommandPresentationContext,
    output: &mut String,
    heading: &str,
    lines: &[String],
) {
    let _ = write!(output, "\n\n{}", line(presentation, heading, &[]));
    for entry in lines {
        let _ = write!(output, "\n  {entry}");
    }
}

fn names(values: &[String], context: ReviewTextContext) -> String {
    values
        .iter()
        .map(|value| escape_review_text(value, context))
        .collect::<Vec<_>>()
        .join(", ")
}

fn additions(
    presentation: &dyn CommandPresentationContext,
    detail: &PluginDetail,
    context: ReviewTextContext,
) -> Vec<String> {
    let connectors = detail
        .mcp_servers
        .iter()
        .map(|server| server.name.clone())
        .collect::<Vec<_>>();
    let mut lines = [
        ("cmd_plugin_page_adds_skills", &detail.skills),
        ("cmd_plugin_page_adds_commands", &detail.commands),
        ("cmd_plugin_page_adds_profiles", &detail.profiles),
        ("cmd_plugin_page_adds_connectors", &connectors),
    ]
    .into_iter()
    .filter(|(_, values)| !values.is_empty())
    .map(|(key, values)| line(presentation, key, &[("names", &names(values, context))]))
    .collect::<Vec<_>>();
    if detail
        .supported_labels
        .iter()
        .any(|label| label == "providers")
    {
        lines.push(line(presentation, "cmd_plugin_page_part_providers", &[]));
    }
    lines
}

fn server_access(
    presentation: &dyn CommandPresentationContext,
    server: &PluginMcpServerDetail,
    context: ReviewTextContext,
) -> Vec<String> {
    let mut lines = Vec::new();
    let access = if let Some(program) = server.command.as_deref() {
        let command = command_line(program, server.argv.iter().map(String::as_str), context);
        line(
            presentation,
            "cmd_plugin_page_starts_program",
            &[("command", &command)],
        )
    } else if let Some(url) = server
        .url
        .as_deref()
        .and_then(|url| reqwest::Url::parse(url).ok())
    {
        line(
            presentation,
            "cmd_plugin_page_connects_to",
            &[("hosts", &escape_review_text(url.as_str(), context))],
        )
    } else {
        line(
            presentation,
            "cmd_plugin_page_server_invalid",
            &[("name", &escape_review_text(&server.name, context))],
        )
    };
    lines.push(if server.enabled {
        access
    } else {
        line(
            presentation,
            "cmd_plugin_page_server_off",
            &[("access", &access)],
        )
    });

    for (key, tools) in [
        ("cmd_plugin_page_only_tools", &server.enabled_tools),
        ("cmd_plugin_page_not_tools", &server.disabled_tools),
    ] {
        if !tools.is_empty() {
            lines.push(line(
                presentation,
                key,
                &[("names", &names(tools, context))],
            ));
        }
    }

    let mut read = server
        .env
        .iter()
        .flat_map(|(_, value)| codewhale_plugins::import::environment_names(value))
        .collect::<Vec<_>>();
    read.sort_unstable();
    read.dedup();
    if !read.is_empty() {
        lines.push(line(
            presentation,
            "cmd_plugin_page_reads_env",
            &[("names", &names(&read, context))],
        ));
    }

    let mut sent = server
        .env_headers
        .iter()
        .map(|(_, source)| source.clone())
        .chain(server.bearer_token_env_var.clone())
        .collect::<Vec<_>>();
    sent.sort_unstable();
    sent.dedup();
    if !sent.is_empty() {
        let host = server_host(server).unwrap_or_else(|| server.name.clone());
        lines.push(line(
            presentation,
            "cmd_plugin_page_sends_env",
            &[
                ("host", &escape_review_text(&host, context)),
                ("names", &names(&sent, context)),
            ],
        ));
    }
    lines
}

fn server_host(server: &PluginMcpServerDetail) -> Option<String> {
    reqwest::Url::parse(server.url.as_deref()?)
        .ok()?
        .host_str()
        .map(str::to_ascii_lowercase)
}

fn access(
    presentation: &dyn CommandPresentationContext,
    detail: &PluginDetail,
    about: Option<&PluginAbout>,
    context: ReviewTextContext,
) -> Vec<String> {
    let unused = |label: &str| detail.unsupported_labels.iter().any(|part| part == label);
    let mut lines = Vec::new();
    let hooks = about.map_or(0, |about| about.hooks);
    if hooks > 0 {
        lines.push(line(
            presentation,
            "cmd_plugin_page_hooks",
            &[("count", &hooks.to_string())],
        ));
    }
    lines.extend(
        detail
            .hooks
            .iter()
            .map(|hook| escape_review_text(hook, context)),
    );
    let native_off = unused("native");
    let native = native_off
        || detail
            .supported_labels
            .iter()
            .any(|label| label == "native");
    if native {
        let key = if native_off {
            "cmd_plugin_page_own_code_host_off"
        } else {
            "cmd_plugin_page_own_code"
        };
        lines.push(line(presentation, key, &[]));
    }
    lines.extend(
        detail
            .mcp_servers
            .iter()
            .flat_map(|server| server_access(presentation, server, context)),
    );
    let (on, off): (Vec<_>, Vec<_>) = detail.mcp_servers.iter().partition(|server| server.enabled);
    let on = on.into_iter().filter_map(server_host).collect::<Vec<_>>();
    let off = off.into_iter().filter_map(server_host).collect::<Vec<_>>();
    let hosts = detail
        .network_hosts
        .iter()
        .filter(|host| {
            let host = host.to_ascii_lowercase();
            let only_off = off.contains(&host)
                && about.is_some_and(|about| !about.provider_hosts.contains(&host));
            !on.contains(&host) && !only_off
        })
        .cloned()
        .collect::<Vec<_>>();
    if !hosts.is_empty() {
        lines.push(line(
            presentation,
            "cmd_plugin_page_connects_to",
            &[("hosts", &names(&hosts, context))],
        ));
    }
    let requested = |label: &str, access: String| {
        if unused(label) {
            line(
                presentation,
                "cmd_plugin_page_access_not_used",
                &[("access", &access)],
            )
        } else {
            access
        }
    };
    if !detail.filesystem_roots.is_empty() {
        let access = line(
            presentation,
            "cmd_plugin_page_folders",
            &[("folders", &names(&detail.filesystem_roots, context))],
        );
        lines.push(requested("filesystem-roots", access));
    }
    if detail.lifecycle_mutation {
        let access = line(presentation, "cmd_plugin_page_changes_plugins", &[]);
        lines.push(requested("lifecycle-mutation", access));
    }
    let refused = about
        .map(|about| about.refused_services.as_slice())
        .unwrap_or_default();
    for service in &detail.host_services {
        let peer_context = if context == ReviewTextContext::Prose {
            ReviewTextContext::InlineCode
        } else {
            context
        };
        let peers = service
            .withheld_by
            .iter()
            .map(|peer| format!("`{}`", escape_review_text(peer, peer_context)))
            .collect::<Vec<_>>()
            .join(", ");
        lines.push(if service.can_use && !service.withheld_by.is_empty() {
            let key = if service.withheld_by.len() == 1 {
                "cmd_plugin_audit_service_withheld_one"
            } else {
                "cmd_plugin_audit_service_withheld_many"
            };
            line(
                presentation,
                key,
                &[("service", &service.service), ("peers", &peers)],
            )
        } else {
            let key = if service.can_use {
                "cmd_plugin_audit_service_can_use"
            } else if refused.contains(&service.service) {
                "cmd_plugin_page_service_refused"
            } else {
                "cmd_plugin_audit_service_not_offered"
            };
            line(presentation, key, &[("service", &service.service)])
        });
    }
    if lines.is_empty() {
        lines.push(line(presentation, "cmd_plugin_page_no_access", &[]));
    }
    if native || !detail.mcp_servers.is_empty() {
        lines.push(line(presentation, "cmd_plugin_page_tool_approval", &[]));
    }
    lines
}

fn unused_parts(
    presentation: &dyn CommandPresentationContext,
    detail: &PluginDetail,
    context: ReviewTextContext,
) -> String {
    detail
        .unsupported_labels
        .iter()
        .filter(|label| {
            !matches!(
                label.as_str(),
                "native" | "filesystem-roots" | "lifecycle-mutation"
            )
        })
        .map(|label| {
            let key = match label.as_str() {
                "lsp" => "cmd_plugin_page_part_lsp",
                "providers" => "cmd_plugin_page_part_providers",
                other => return escape_review_text(other, context),
            };
            line(presentation, key, &[])
        })
        .chain(
            detail
                .left_out_parts
                .iter()
                .map(|part| escape_review_text(part, context)),
        )
        .collect::<Vec<_>>()
        .join(", ")
}

fn status(
    presentation: &dyn CommandPresentationContext,
    detail: &PluginDetail,
    about: Option<&PluginAbout>,
    host_problem: bool,
    context: ReviewTextContext,
) -> Vec<String> {
    let mut lines = vec![about.map_or_else(
        || escape_review_text(&detail.state_label, context),
        |about| about.state.clone(),
    )];
    if let Some(approver) = detail.approver.as_deref() {
        lines.push(match detail.reviewed_date.as_deref() {
            Some(date) => format!(
                "{approver} ({})",
                line(
                    presentation,
                    "cmd_plugin_audit_approved_date",
                    &[("date", &escape_review_text(date, ReviewTextContext::Plain))],
                )
            ),
            None => approver.to_string(),
        });
    }
    lines.extend(detail.enabled_by.clone());
    if let Some(folder) = detail.reach_folder.as_deref() {
        let key = if detail.outside_reach {
            "cmd_plugin_audit_reach_only_in"
        } else {
            "cmd_plugin_audit_reach_here"
        };
        lines.push(line(
            presentation,
            key,
            &[("folder", &escape_review_text(folder, context))],
        ));
    }
    lines.extend(detail.process_note.clone());
    lines.extend(about.and_then(|about| about.unavailable_reason.clone()));
    let problems = detail
        .diagnostics
        .iter()
        .filter(|diagnostic| {
            diagnostic.code != "component-inactive"
                && !codewhale_plugins::import::is_notice_code(&diagnostic.code)
        })
        .count()
        + usize::from(host_problem);
    if problems > 0 {
        lines.push(line(
            presentation,
            "cmd_plugin_page_problems",
            &[("count", &problems.to_string())],
        ));
    }
    lines.dedup();
    lines
}

pub(super) fn render_live_overview(
    presentation: &dyn CommandPresentationContext,
    detail: &PluginDetail,
    about: Option<&PluginAbout>,
    context: ReviewTextContext,
) -> String {
    let report = owner_report(&detail.id);
    let config_refused = matches!(plugin_config_summary(&detail.name), Some(Err(_)));
    render_bundle_overview(
        presentation,
        detail,
        about,
        report.as_ref(),
        config_refused,
        context,
    )
}

pub(super) fn render_bundle_overview(
    presentation: &dyn CommandPresentationContext,
    detail: &PluginDetail,
    about: Option<&PluginAbout>,
    report: Option<&OwnerReport>,
    config_refused: bool,
    context: ReviewTextContext,
) -> String {
    let display_name = about
        .and_then(|about| about.display_name.as_deref())
        .unwrap_or(&detail.name);
    let mut output = escape_review_text(display_name, context);
    if display_name != detail.name {
        let _ = write!(output, " ({})", escape_review_text(&detail.name, context));
    }
    if !detail.version.trim().is_empty() {
        let version = semantic_truncate(&detail.version, TITLE_VERSION_COLUMNS);
        let _ = write!(
            output,
            " · {}",
            line(
                presentation,
                "cmd_plugin_page_version",
                &[("version", &escape_review_text(&version, context))],
            )
        );
    }

    let mut accessed = access(presentation, detail, about, context);
    match detail.trust_status.as_str() {
        "content-changed" => {
            accessed.push(line(presentation, "cmd_plugin_page_changed_content", &[]));
        }
        "capabilities-changed" => {
            accessed.push(line(presentation, "cmd_plugin_page_changed_access", &[]));
        }
        _ => {}
    }
    let parts = unused_parts(presentation, detail, context);
    if !parts.is_empty() {
        accessed.push(line(
            presentation,
            "cmd_plugin_page_not_used",
            &[("parts", &parts)],
        ));
    }
    section(
        presentation,
        &mut output,
        "cmd_plugin_page_what_it_can_access",
        &accessed,
    );
    let mut purpose = vec![
        about
            .and_then(|about| about.description.as_deref())
            .map_or_else(
                || line(presentation, "cmd_plugin_page_no_description", &[]),
                |description| escape_review_text(description, context),
            ),
    ];
    if let Some(author) = about.and_then(|about| about.author.as_deref()) {
        purpose.push(line(
            presentation,
            "cmd_plugin_page_by_author",
            &[("author", &escape_review_text(author, context))],
        ));
    }
    section(
        presentation,
        &mut output,
        "cmd_plugin_page_what_it_does",
        &purpose,
    );
    let added = additions(presentation, detail, context);
    if !added.is_empty() {
        section(
            presentation,
            &mut output,
            "cmd_plugin_page_what_it_adds",
            &added,
        );
    }
    let host_problem = config_refused
        || report.is_some_and(|report| {
            matches!(
                report.state,
                Some(OwnerState::Failed(_) | OwnerState::Faulted(_))
            )
        });
    let current = status(presentation, detail, about, host_problem, context);
    section(
        presentation,
        &mut output,
        "cmd_plugin_page_status_heading",
        &current,
    );
    if let Some(report) = report {
        super::append_host_owner_report(presentation, &mut output, report, context, false);
    }
    output
}

pub(crate) fn review_pages(
    presentation: &mut dyn CommandPresentationContext,
    plugin: &dyn CommandPluginContext,
    selector: &str,
) -> Option<(String, String)> {
    let detail = plugin.detail(selector).ok()?;
    let about = plugin.about(selector);
    let context = ReviewTextContext::Plain;
    let overview = render_live_overview(presentation, &detail, about.as_ref(), context);
    let mut details = render_bundle_detail(presentation, &detail, true, context);
    super::append_live_plugin_state(presentation, &mut details, &detail, context);
    Some((overview, details))
}
