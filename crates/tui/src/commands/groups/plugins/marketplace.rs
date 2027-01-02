//! `/plugin marketplace` — the #5311 user journey over the catalog parsers.
//!
//! `add` reads a local or explicitly requested remote catalog, parses it
//! with the strict per-format parsers, and persists the parsed result next to
//! the plugin registry state. `list`/`show` render candidates with their
//! honest install plans and per-entry diagnostics. `install` routes a
//! candidate through the EXISTING reviewed installer — the same code path as
//! `/plugin install`, so installed bundles still enter disabled and untrusted.
//!
//! Catalog-declared tiers and provenance are display-only: nothing in this
//! module grants trust, enables anything, or auto-installs (Codex
//! `INSTALLED_BY_DEFAULT` is visibly ignored).
//!
//! FEAT-020: the marketplace store/parse/install machinery runs host-side in
//! the TUI adapter; the handler consumes portable marketplace values and
//! renders them.

use super::overview;
use super::render::ReviewTextContext;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use codewhale_command_contract::facets::{
    CommandPluginContext, CommandPresentationContext, PluginMarketplaceCatalog,
    PluginMarketplaceInstallPlan,
};

use crate::commands::CommandResult;

const USAGE: &str = "Usage: /plugin marketplace add|list|show|remove|preview|install\n\
     \x20 add <name> <path>    add a catalog file, HTTPS URL, pinned Git path or signed index\n\
     \x20 list                 show catalogs and their candidates\n\
     \x20 show <name>          one catalog in detail\n\
     \x20 remove <name>        forget a catalog (installed plugins unaffected)\n\
     \x20 preview <catalog> <candidate>  see what a plugin is before installing it\n\
     \x20 install <catalog> <candidate>  install via the reviewed installer";

pub(super) fn dispatch(
    presentation: &mut dyn CommandPresentationContext,
    plugin: &mut dyn CommandPluginContext,
    words: &[&str],
) -> CommandResult {
    match words {
        [] | ["list"] => list(presentation, plugin),
        ["add", name, path] => add(presentation, plugin, name, path),
        ["show", name] => show(presentation, plugin, name),
        ["remove", name] => remove(presentation, plugin, name),
        ["preview", catalog, candidate] => preview(presentation, plugin, catalog, candidate),
        ["install", catalog, candidate] => install(presentation, plugin, catalog, candidate),
        _ => CommandResult::error(USAGE),
    }
}

fn add(
    _presentation: &mut dyn CommandPresentationContext,
    plugin: &mut dyn CommandPluginContext,
    name: &str,
    raw_path: &str,
) -> CommandResult {
    let path = PathBuf::from(raw_path.trim());
    let path = if path.is_absolute()
        || ["https://", "git:", "signed:"]
            .iter()
            .any(|prefix| raw_path.trim().starts_with(prefix))
    {
        path
    } else {
        PathBuf::from(".").join(path)
    };
    match plugin.marketplace_add(name, &path) {
        Ok(receipt) => {
            let summary = render_catalog_summary(name, &receipt.catalog, ReviewTextContext::Prose);
            CommandResult::message(format!(
                "Added marketplace `{}` ({} candidate(s), {} warning(s)).\n{summary}\n\
                 Tiers and provenance are display-only. Nothing was installed, trusted, or enabled.",
                escape_review_text(name, ReviewTextContext::InlineCode),
                receipt.candidate_count,
                receipt.warning_count,
            ))
        }
        Err(error) => CommandResult::error(error),
    }
}

fn list(
    presentation: &mut dyn CommandPresentationContext,
    plugin: &dyn CommandPluginContext,
) -> CommandResult {
    let state = match plugin.marketplace_state() {
        Ok(state) => state,
        Err(error) => {
            return CommandResult::error(format!(
                "Marketplace state is fail-closed and will not be rewritten: {error}"
            ));
        }
    };
    if state.official.is_none() && state.stored.is_empty() {
        return CommandResult::message(format!(
            "No marketplace catalogs are registered.\n{USAGE}\n\
             Add a catalog from a file, HTTPS URL, pinned Git path or signed index."
        ));
    }
    let mut output = String::from("Marketplace catalogs:\n");
    if let Some(official) = &state.official {
        output.push('\n');
        output.push_str(&render_catalog_summary(
            "official",
            official,
            ReviewTextContext::Prose,
        ));
        output.push_str("  built into this Codewhale release; nothing is downloaded\n");
        output.push_str(&render_candidates(
            presentation,
            official,
            false,
            ReviewTextContext::Prose,
        ));
    }
    for catalog in &state.stored {
        output.push('\n');
        output.push_str(&render_catalog_summary(
            &catalog.id,
            catalog,
            ReviewTextContext::Prose,
        ));
        output.push_str(&render_candidates(
            presentation,
            catalog,
            false,
            ReviewTextContext::Prose,
        ));
    }
    output.push_str(
        "\nTiers and provenance are display-only. Install with /plugin marketplace install <catalog> <candidate>; \
         installs go through the reviewed installer and start disabled and untrusted.",
    );
    CommandResult::message(output)
}

fn show(
    presentation: &mut dyn CommandPresentationContext,
    plugin: &dyn CommandPluginContext,
    name: &str,
) -> CommandResult {
    let state = match plugin.marketplace_state() {
        Ok(state) => state,
        Err(error) => {
            return CommandResult::error(format!(
                "Marketplace state is fail-closed and will not be rewritten: {error}"
            ));
        }
    };
    let catalog = if name == "official" {
        state.official.as_ref()
    } else {
        state.stored.iter().find(|catalog| catalog.id == name)
    };
    let Some(catalog) = catalog else {
        return CommandResult::error(format!(
            "No marketplace named `{}`. Use /plugin marketplace list.",
            escape_review_text(name, ReviewTextContext::InlineCode)
        ));
    };
    let mut output = render_catalog_summary(name, catalog, ReviewTextContext::Prose);
    output.push_str("\n  added from: ");
    let _ = writeln!(
        output,
        "{}",
        escape_review_path(
            Path::new(catalog.source_path.as_deref().unwrap_or(name)),
            ReviewTextContext::Prose
        )
    );
    output.push_str(&render_candidates(
        presentation,
        catalog,
        true,
        ReviewTextContext::Prose,
    ));
    CommandResult::message(output)
}

fn remove(
    _presentation: &mut dyn CommandPresentationContext,
    plugin: &mut dyn CommandPluginContext,
    name: &str,
) -> CommandResult {
    match plugin.marketplace_remove(name) {
        Ok(true) => CommandResult::message(format!(
            "Removed marketplace `{}`. Installed plugins and their trust state are unaffected.",
            escape_review_text(name, ReviewTextContext::InlineCode)
        )),
        Ok(false) => CommandResult::error(format!(
            "No marketplace named `{}`. Use /plugin marketplace list.",
            escape_review_text(name, ReviewTextContext::InlineCode)
        )),
        Err(error) => CommandResult::error(error),
    }
}

fn preview(
    presentation: &mut dyn CommandPresentationContext,
    plugin: &mut dyn CommandPluginContext,
    catalog_name: &str,
    candidate_name: &str,
) -> CommandResult {
    let state = match plugin.marketplace_state() {
        Ok(state) => state,
        Err(error) => {
            return CommandResult::error(format!(
                "Marketplace state is fail-closed and will not be rewritten: {error}"
            ));
        }
    };
    let found = state
        .stored
        .into_iter()
        .find(|catalog| catalog.id == catalog_name)
        .and_then(|mut catalog| {
            catalog
                .candidates
                .retain(|candidate| candidate.name == candidate_name);
            let candidate = catalog.candidates.first().cloned()?;
            Some((catalog, candidate))
        });
    let Some((catalog, candidate)) = found else {
        return CommandResult::error(format!(
            "No plugin named `{}` in marketplace `{}`. Use /plugin marketplace list.",
            escape_review_text(candidate_name, ReviewTextContext::InlineCode),
            escape_review_text(catalog_name, ReviewTextContext::InlineCode)
        ));
    };
    let spec = match &candidate.install_plan {
        PluginMarketplaceInstallPlan::AlreadyPresent { selector, .. } => {
            let needs_review = plugin.enable_needs_review(selector)
                || !plugin.detail(selector).is_ok_and(|detail| detail.trusted);
            return if needs_review {
                super::review_bundle(presentation, plugin, selector)
            } else {
                super::show_bundle(presentation, plugin, selector, false)
            };
        }
        PluginMarketplaceInstallPlan::Unsupported { reason } => {
            let reason = localized_plan_text(presentation, reason);
            return CommandResult::error(escape_review_text(&reason, ReviewTextContext::Prose));
        }
        PluginMarketplaceInstallPlan::Supported { spec, .. } => spec,
    };

    let context = ReviewTextContext::Plain;
    let plain = |value: &str| escape_review_text(value, context);
    let present = |value: &&str| !value.trim().is_empty();
    let name = plain(
        candidate
            .display_name
            .as_deref()
            .filter(present)
            .unwrap_or(&candidate.name),
    );
    let mut content = name.clone();
    if let Some(version) = candidate.version.as_deref().filter(present) {
        let version = overview::line(
            presentation,
            "cmd_plugin_page_version",
            &[("version", &plain(version))],
        );
        let _ = write!(content, " · {version}");
    }
    let mut purpose = vec![
        candidate
            .description
            .as_deref()
            .filter(present)
            .map_or_else(
                || overview::line(presentation, "cmd_plugin_page_no_description", &[]),
                plain,
            ),
    ];
    let author = candidate
        .author
        .as_deref()
        .filter(present)
        .or(catalog.publisher.as_deref())
        .filter(present);
    let source = candidate
        .repository
        .as_deref()
        .filter(present)
        .unwrap_or(spec);
    for (key, field, value) in [
        ("cmd_plugin_page_by_author", "author", author),
        (
            "cmd_plugin_page_website",
            "url",
            candidate.homepage.as_deref().filter(present),
        ),
        ("cmd_plugin_page_source", "source", Some(source)),
    ] {
        if let Some(value) = value {
            purpose.push(overview::line(presentation, key, &[(field, &plain(value))]));
        }
    }
    overview::section(
        presentation,
        &mut content,
        "cmd_plugin_page_what_it_does",
        &purpose,
    );
    let access = overview::line(presentation, "cmd_plugin_page_after_download", &[]);
    overview::section(
        presentation,
        &mut content,
        "cmd_plugin_page_what_it_can_access",
        &[access],
    );

    let mut details = render_catalog_summary(&catalog.id, &catalog, context);
    let _ = writeln!(
        details,
        "  added from: {}",
        escape_review_path(
            Path::new(catalog.source_path.as_deref().unwrap_or(catalog_name)),
            context
        )
    );
    details.push_str(&render_candidates(presentation, &catalog, true, context));
    let _ = writeln!(details, "    install source: {}", plain(spec));

    let command = format!(
        "/plugin marketplace install {} {}",
        catalog.id, candidate.name
    );
    CommandResult::with_message_and_action(
        format!("{content}\n\n{command}"),
        crate::tui::app::AppAction::OpenCommandReview {
            title: name,
            content,
            details: Some(details),
            command,
        },
    )
}

fn install(
    presentation: &mut dyn CommandPresentationContext,
    plugin: &mut dyn CommandPluginContext,
    catalog_name: &str,
    candidate_name: &str,
) -> CommandResult {
    match plugin.marketplace_install(catalog_name, candidate_name) {
        Ok(receipt) => {
            use codewhale_command_contract::facets::PluginMutationOutcome;
            match receipt.outcome {
                PluginMutationOutcome::Installed => {
                    // Marketplace installs route through the same reviewed
                    // installer as `/plugin install`: the result is disabled
                    // and untrusted and drops into the trust review.
                    let name = receipt.name;
                    let mut output = format!(
                        "Installed plugin '{name}' from marketplace `{}`.\n\
                         It is disabled and untrusted. Review its requested authority below, then trust and enable it.\n",
                        escape_review_text(catalog_name, ReviewTextContext::InlineCode)
                    );
                    if let Some(review) = super::review_bundle(presentation, plugin, &name).message
                    {
                        output.push('\n');
                        output.push_str(&review);
                    }
                    CommandResult::with_message_and_action(
                        output,
                        crate::tui::app::AppAction::PluginRegistryChanged,
                    )
                }
                PluginMutationOutcome::NeedsApproval(host) => {
                    CommandResult::error(needs_approval_message(&host))
                }
                PluginMutationOutcome::NetworkDenied(host) => {
                    CommandResult::error(network_denied_message(&host))
                }
                PluginMutationOutcome::NoChange => CommandResult::message(format!(
                    "`{}` is built into Codewhale, so there is nothing to install. \
                     Review it with /plugin show {}.",
                    escape_review_text(candidate_name, ReviewTextContext::InlineCode),
                    escape_review_text(&receipt.name, ReviewTextContext::Prose)
                )),
                _ => CommandResult::message(format!(
                    "Installed `{}` from marketplace `{}`.",
                    escape_review_text(candidate_name, ReviewTextContext::InlineCode),
                    escape_review_text(catalog_name, ReviewTextContext::InlineCode)
                )),
            }
        }
        Err(error) => CommandResult::error(error),
    }
}

fn needs_approval_message(host: &str) -> String {
    format!(
        "Network policy requires approval for {host}.\n\
         Add it to your allow list with `/network allow {host}` (or set [network].default = \"allow\" in ~/.codewhale/config.toml), then retry."
    )
}

fn network_denied_message(host: &str) -> String {
    format!(
        "Network policy denied access to {host}.\n\
         Remove the deny entry from ~/.codewhale/config.toml under [network] or contact your administrator."
    )
}

fn render_catalog_summary(
    name: &str,
    catalog: &PluginMarketplaceCatalog,
    context: ReviewTextContext,
) -> String {
    let mut out = String::new();
    let display = catalog
        .display_name
        .as_deref()
        .filter(|d| !d.trim().is_empty());
    let _ = writeln!(
        out,
        "`{}` — {} format, {} candidate(s), tier={} (display only)",
        escape_review_text(name, ReviewTextContext::InlineCode),
        catalog.format,
        catalog.total_candidates,
        catalog.tier
    );
    if let Some(display) = display {
        let _ = writeln!(
            out,
            "  display name: {}",
            escape_review_text(display, context)
        );
    }
    if let Some(description) = catalog
        .description
        .as_deref()
        .filter(|d| !d.trim().is_empty())
    {
        let _ = writeln!(out, "  {}", escape_review_text(description, context));
    }
    if !catalog.diagnostics.is_empty() {
        let _ = writeln!(
            out,
            "  catalog diagnostics: {}",
            render_diagnostics_inline(&catalog.diagnostics, context)
        );
    }
    out
}

fn render_candidates(
    presentation: &mut dyn CommandPresentationContext,
    catalog: &PluginMarketplaceCatalog,
    detailed: bool,
    context: ReviewTextContext,
) -> String {
    let mut out = String::new();
    for candidate in &catalog.candidates {
        let status = if candidate.has_errors {
            "unusable"
        } else if matches!(
            candidate.install_plan,
            PluginMarketplaceInstallPlan::AlreadyPresent { .. }
        ) {
            "name already present"
        } else {
            "candidate"
        };
        let _ = write!(
            out,
            "  • {} [{}] — {}",
            escape_review_text(&candidate.name, context),
            status,
            candidate
                .display_name
                .as_deref()
                .map(|value| escape_review_text(value, context))
                .as_deref()
                .unwrap_or("no display name")
        );
        if let Some(version) = &candidate.version {
            let _ = write!(out, " · v{}", escape_review_text(version, context));
        }
        let _ = write!(out, " · tier={}", candidate.tier);
        let _ = writeln!(out);
        let compatibility = candidate
            .compatibility
            .clone()
            .unwrap_or_else(|| "decided at install review".to_string());
        let _ = writeln!(out, "    compatibility: {compatibility}");
        match &candidate.install_plan {
            PluginMarketplaceInstallPlan::Supported {
                spec: _,
                source_kind,
            } => {
                let source_kind = localized_plan_text(presentation, source_kind);
                let _ = writeln!(
                    out,
                    "    installable via {source_kind}: /plugin marketplace install {} {}",
                    escape_review_text(&catalog.id, context),
                    escape_review_text(&candidate.name, context)
                );
            }
            PluginMarketplaceInstallPlan::AlreadyPresent { selector, reason } => {
                let _ = writeln!(out, "    {}", escape_review_text(reason, context));
                let _ = writeln!(
                    out,
                    "    manage: /plugin show {}",
                    escape_review_text(selector, context)
                );
            }
            PluginMarketplaceInstallPlan::Unsupported { reason } => {
                let reason = localized_plan_text(presentation, reason);
                let _ = writeln!(
                    out,
                    "    not installable: {}",
                    escape_review_text(&reason, context)
                );
            }
        }
        if detailed {
            if let Some(description) = candidate
                .description
                .as_deref()
                .filter(|d| !d.trim().is_empty())
            {
                let _ = writeln!(out, "    {}", escape_review_text(description, context));
            }
            if let Some(homepage) = &candidate.homepage {
                let _ = writeln!(
                    out,
                    "    homepage: {}",
                    escape_review_text(homepage, context)
                );
            }
            if let Some(repository) = &candidate.repository {
                let _ = writeln!(
                    out,
                    "    repository: {}",
                    escape_review_text(repository, context)
                );
            }
            if let Some(author) = &candidate.author {
                let _ = writeln!(out, "    author: {}", escape_review_text(author, context));
            }
            if let Some(license) = &candidate.license {
                let _ = writeln!(out, "    license: {}", escape_review_text(license, context));
            }
            if !candidate.keywords.is_empty() {
                let _ = writeln!(
                    out,
                    "    keywords: {}",
                    escape_review_text(&candidate.keywords.join(", "), context)
                );
            }
            if let Some(when) = &candidate.when {
                let _ = writeln!(out, "    when: {when}");
            }
        }
        if !candidate.diagnostics.is_empty() {
            let _ = writeln!(
                out,
                "    diagnostics: {}",
                render_diagnostics_inline(&candidate.diagnostics, context)
            );
        }
    }
    out
}

/// Resolve a marketplace plan code through the presentation facet, falling
/// back to the raw code when unknown (mirrors the legacy localized plan text).
fn localized_plan_text(presentation: &mut dyn CommandPresentationContext, value: &str) -> String {
    presentation
        .translate(value, &[])
        .unwrap_or_else(|_| value.to_string())
}

fn render_diagnostics_inline(
    diagnostics: &[codewhale_command_contract::facets::PluginDiagnostic],
    context: ReviewTextContext,
) -> String {
    diagnostics
        .iter()
        .map(|d| {
            format!(
                "{} {}: {}",
                match d.level {
                    codewhale_command_contract::facets::PluginDiagnosticLevel::Error => "error",
                    codewhale_command_contract::facets::PluginDiagnosticLevel::Warning => {
                        "warning"
                    }
                },
                d.code,
                escape_review_text(&d.message, context)
            )
        })
        .collect::<Vec<_>>()
        .join("; ")
}

pub(super) fn escape_review_text(value: &str, context: ReviewTextContext) -> String {
    super::escape_review_text(value, context)
}

pub(super) fn escape_review_path(path: &Path, context: ReviewTextContext) -> String {
    super::escape_review_path(path, context)
}
