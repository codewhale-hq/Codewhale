use super::*;

pub(crate) async fn enable_search_consent(
    app: &mut App,
    engine_handle: &mut EngineHandle,
    config: &mut Config,
    request: crate::tui::views::search_consent::SearchConsentRequest,
) -> bool {
    let provider = request
        .chosen_provider()
        .and_then(codewhale_runtime::config::SearchProvider::parse);
    let mut pin = None;
    if request.providers.len() > 1
        && !config.saved_search_provider_is_outranked()
        && engine_handle.approval_is_pending(&request.tool_id)
        && (provider.is_some()
            || config
                .search
                .as_ref()
                .is_some_and(|search| search.provider.is_some()))
    {
        let path = app.config_path.clone();
        #[cfg(test)]
        let ticket = crate::test_support::env_scope_ticket();
        match tokio::task::spawn_blocking(move || {
            #[cfg(test)]
            let _membership = crate::test_support::join_env_scope(ticket);
            codewhale_runtime::config_persistence::persist_search_selection_undoable(
                path.as_deref(),
                provider,
            )
        })
        .await
        .map_err(anyhow::Error::from)
        .and_then(|value| value)
        {
            Ok((_, undo)) => {
                if !engine_handle.bind_search_choice(&request.tool_id, provider) {
                    if let Err(error) = undo.undo() {
                        tracing::warn!(%error, "could not undo expired search choice");
                    }
                    return false;
                }
                pin = Some((provider, undo));
            }
            Err(error) => {
                app.show_command_result(
                    app.tr(MessageId::SearchConsentPinFailed)
                        .replace("{error}", &error.to_string()),
                    StatusToastLevel::Error,
                );
                app.view_stack.push(
                    crate::tui::views::search_consent::SearchConsentView::new(
                        request,
                        app.ui_locale,
                    )
                    .with_search_config(config)
                    .with_timeout(config.approval_timeout()),
                );
                return false;
            }
        }
    }
    let accepted = apply_approval_decision(
        app,
        engine_handle,
        config,
        ApprovalDecisionEvent {
            tool_id: request.tool_id,
            tool_name: request.tool_name,
            decision: ReviewDecision::Approved,
            timed_out: false,
            approval_key: request.approval_key.clone(),
            approval_grouping_key: request.approval_key,
            persistent_rules: Vec::new(),
            subject: None,
        },
    )
    .await;
    if let Some((provider, undo)) = pin {
        if accepted {
            app.select_search_provider(config, provider, false);
        } else if let Err(error) = undo.undo() {
            tracing::warn!(%error, "could not take back the [search] provider pin");
        }
    }
    accepted
}
