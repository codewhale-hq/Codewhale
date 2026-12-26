use super::*;

impl ProviderPickerView {
    pub(super) fn open_provider_details(&self) -> ViewAction {
        if self.on_last_row() || !self.row_visible(self.selected_idx) {
            return ViewAction::None;
        }
        let row = &self.rows[self.selected_idx];
        ViewAction::Emit(ViewEvent::OpenTextPager {
            title: format!(
                "{} · {}",
                row.display_name,
                self.tr(MessageId::CtxMenuOpenDetails)
            ),
            content: self.provider_detail_lines(row).join("\n"),
        })
    }

    pub(super) fn provider_detail_lines(&self, row: &ProviderDashboardRow) -> Vec<String> {
        if row.is_custom_placeholder() {
            return vec![
                row.detail_state_line(),
                "OpenAI-compatible endpoint · press Enter to configure".to_string(),
            ];
        }
        let route = if row.default_route.logical_model == row.default_route.wire_model {
            row.default_route.logical_model.clone()
        } else {
            format!(
                "{} -> {}",
                row.default_route.logical_model, row.default_route.wire_model
            )
        };
        let place = if row.credential_source.starts_with("secret store") {
            format!(
                " · {}",
                codewhale_secrets::Secrets::auto_detect_read_only().backend_name()
            )
        } else {
            String::new()
        };
        let mut lines = vec![
            format!(
                "{} | {}",
                self.tr(row.category_label()),
                row.detail_state_line()
            ),
            format!("Credential: {}{place}", row.credential_source),
            format!("Default model: {route} · {}", row.model_origin.label()),
            format!("Endpoint: {}", row.base_url),
        ];
        lines.extend(row.request_concurrency.label());
        lines.extend(row.messages.iter().map(|message| format!("! {message}")));
        lines.extend(self.external_credential_lines(row));
        lines.push(String::new());
        lines.push("Models · price in/out".to_string());
        let models = provider_pane_models(&self.route_config, row, 8);
        for (model, price, is_default) in &models {
            let mark = if *is_default { "  (default)" } else { "" };
            lines.push(format!("  {model}  {price}{mark}"));
        }
        let total = codewhale_engine::provider_lake::configured_catalog_models_for_route(
            &self.route_config,
            row.provider,
            &row.provider_id,
            &row.base_url,
        )
        .len();
        if total > models.len() {
            lines.push(format!("  +{} more", total - models.len()));
        }
        lines.push(String::new());
        lines.push(format!("Protocol: {}", row.supported_protocols.join("+")));
        lines.push(format!("Capabilities: {}", row.capabilities.label()));
        lines.push(format!("Reasoning: {}", row.reasoning.label()));
        lines
    }

    /// #5772: the external block exists only for a persisted consent record
    /// (see the row constructor), and it names the owning CLI without the
    /// file path. The exact path is disclosed solely inside the explicit
    /// reuse confirmation; a dormant candidate must never leak HOME-derived
    /// locations into ordinary browsing.
    fn external_credential_lines(&self, row: &ProviderDashboardRow) -> Vec<String> {
        let Some(status) = row.external_credential_status.as_ref() else {
            return Vec::new();
        };
        let state = if status.route_state == "active" {
            self.tr(MessageId::CtxInspActive)
        } else {
            self.tr(MessageId::ProviderExternalDormant)
        };
        let scope = self
            .tr(MessageId::ProviderExternalDetailScope)
            .replace("{access}", status.access.as_str())
            .replace("{provider}", &status.provider)
            .replace("{source}", status.source.as_str())
            .replace("{version}", &status.consent_version.to_string())
            .replace("{state}", &state);
        let mut owner = self
            .tr(MessageId::ProviderExternalOwnerOnly)
            .replace("{owner}", status.owner);
        if status.ambient_path_changed {
            owner.push_str(" | ");
            owner.push_str(
                &self
                    .tr(MessageId::ProviderExternalPinnedPathChanged)
                    .replace("{owner}", status.owner),
            );
        }
        let semantics = self.tr(match status.access {
            codewhale_config::ExternalCredentialAccess::Disabled => {
                MessageId::ProviderExternalDisabledDetail
            }
            codewhale_config::ExternalCredentialAccess::ReadOnly => {
                MessageId::ProviderExternalReadOnlySemantics
            }
            codewhale_config::ExternalCredentialAccess::Managed => {
                MessageId::ProviderExternalManagedDetail
            }
        });
        let revoke = self
            .tr(MessageId::ProviderExternalRevoke)
            .replace("{revoke}", &status.revoke_command);
        vec![scope, owner, semantics.into_owned(), revoke]
    }
}
