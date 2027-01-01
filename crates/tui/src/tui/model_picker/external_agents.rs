use super::*;

pub(super) fn push_external_agent_rows(
    rows: &mut Vec<ModelPickerRow>,
    app: &App,
    codex_roster: &CodexModelRoster,
) {
    let active_agent_id = app
        .external_agent
        .as_ref()
        .map(|session| session.agent_id.as_str());
    if active_agent_id.is_some() {
        for row in rows.iter_mut() {
            if matches!(row.default_rank, Some((DefaultSection::Current, _))) {
                row.default_rank = Some((DefaultSection::ProviderDefault, 0));
            }
        }
    }
    let unlisted = crate::tui::external_agent::unlisted_session_agent(app);
    let listed = app.external_agents.iter().chain(unlisted.as_ref());
    for (idx, agent) in listed.enumerate() {
        let is_active = active_agent_id == Some(agent.id.as_str());
        let is_installed = agent.state == "installed" || agent.runnable || agent.custom;
        let (cached_model_count, thinking_levels) =
            external_agent_cached_capabilities(&agent.id, codex_roster);
        let mut hint_parts = Vec::new();
        if let Some(version) = agent
            .version
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            hint_parts.push(format!("v{version}"));
        }
        if let Some(count) = cached_model_count.filter(|&count| count > 0) {
            hint_parts.push(format!(
                "{count} cached model{}",
                if count == 1 { "" } else { "s" }
            ));
        }
        if !thinking_levels.is_empty() {
            hint_parts.push(format!("thinking: {}", thinking_levels.join("/")));
        }
        let not_ready = tr(app.ui_locale, MessageId::ModelPickerExternalAgentNotReady);
        if agent.runnable {
            hint_parts.push(
                tr(
                    app.ui_locale,
                    MessageId::ModelPickerExternalAgentRunnableHint,
                )
                .into_owned(),
            );
            if let Some(login) = agent
                .login
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                && !hint_parts.iter().any(|part| part.contains(login))
            {
                hint_parts.push(
                    tr(app.ui_locale, MessageId::ModelPickerExternalAgentSignInHint)
                        .replace("{command}", login),
                );
            }
        } else {
            if let Some(reason) = agent
                .reason
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                hint_parts.push(reason.to_string());
            } else {
                hint_parts.push(not_ready.to_string());
            }
            if agent.needs_update
                && let Some(upgrade) = agent
                    .upgrade
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                && !hint_parts.iter().any(|part| part.contains(upgrade))
            {
                hint_parts.push(upgrade.to_string());
            } else if agent.state == "not_installed"
                && !agent.website.trim().is_empty()
                && !hint_parts
                    .iter()
                    .any(|part| part.contains(agent.website.trim()))
            {
                hint_parts.push(agent.website.trim().to_string());
            } else if agent.state == "installed"
                && !agent.needs_update
                && agent.reason_code.as_deref() != Some("adapter_missing")
                && let Some(login) = agent
                    .login
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                && !hint_parts.iter().any(|part| part.contains(login))
            {
                hint_parts.push(
                    tr(app.ui_locale, MessageId::ModelPickerExternalAgentSignInHint)
                        .replace("{command}", login),
                );
            }
        }
        let default_rank = if is_active {
            Some((DefaultSection::Current, 0))
        } else if is_installed {
            Some((DefaultSection::ExternalAgent, idx))
        } else {
            None
        };
        let blocked_reason = if agent.runnable {
            None
        } else {
            agent
                .reason
                .clone()
                .or_else(|| Some(not_ready.into_owned()))
        };
        rows.push(ModelPickerRow {
            id: agent.id.clone(),
            provider: None,
            provider_identity: None,
            admitted_identity: None,
            route_selection: None,
            hint: hint_parts.join(" · "),
            metadata: EffectivePickerMetadata {
                display_name: Some(agent.name.clone()),
                ..EffectivePickerMetadata::default()
            },
            selectable: agent.runnable,
            blocked_reason,
            need: None,
            default_rank,
            credentialed: agent.runnable,
            not_listed: None,
            external_agent: Some(ExternalAgentRowInfo {
                agent_id: agent.id.clone(),
                agent_name: agent.name.clone(),
                transport: agent.transport.clone(),
                state: agent.state.clone(),
                runnable: agent.runnable,
                needs_update: agent.needs_update,
                version: agent.version.clone(),
                reason_code: agent.reason_code.clone(),
                reason: agent.reason.clone(),
                login: agent.login.clone(),
                upgrade: agent.upgrade.clone(),
                website: agent.website.clone(),
                cached_model_count,
                thinking_levels,
            }),
        });
    }
}

fn external_agent_cached_capabilities(
    agent_id: &str,
    codex_roster: &CodexModelRoster,
) -> (Option<usize>, Vec<String>) {
    if agent_id.eq_ignore_ascii_case("codex") && !codex_roster.models.is_empty() {
        let mut thinking_levels = Vec::new();
        for model in &codex_roster.models {
            for effort in &model.efforts {
                let normalized = effort.trim();
                if !normalized.is_empty()
                    && !thinking_levels
                        .iter()
                        .any(|existing: &String| existing.eq_ignore_ascii_case(normalized))
                {
                    thinking_levels.push(normalized.to_string());
                }
            }
        }
        return (Some(codex_roster.models.len()), thinking_levels);
    }
    (None, Vec::new())
}
