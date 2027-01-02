use super::*;
use crate::fleet::members::{FleetModel, fleet_models};
use crate::route_billing::BillingPresentation;

const FLEET_MODELS_MAX_BYTES: usize = 3 * 1024;
const FLEET_MODELS_EMPTY: &str = "Fleet models: none selected. An unpinned role runs on the session model unless you pass `model_strength` or an exact `model`.";
const FLEET_MODELS_UNREADABLE: &str =
    "Fleet models: the selected Fleet could not be read. Call `agent` action=roster for the error.";

impl Engine {
    pub(in crate::core::engine) async fn guidance_fleet_models(
        &self,
        catalog: &[Tool],
    ) -> Option<String> {
        if !self.guidance_delegation_permitted()
            || !catalog.iter().any(|tool| tool.name == "agent")
            || self
                .child_host
                .as_ref()
                .is_some_and(|child| !child.authority.agent_action_permitted("roster"))
        {
            return None;
        }
        let workspace = self.session.workspace.clone();
        #[cfg(any(test, feature = "test-support"))]
        let ticket = crate::test_support::env_scope_ticket();
        let models = tokio::task::spawn_blocking(move || {
            #[cfg(any(test, feature = "test-support"))]
            let _membership = crate::test_support::join_env_scope(ticket);
            fleet_models(&workspace)
        })
        .await;
        Some(match models {
            Ok(Ok(models)) => {
                render_fleet_models(&models, |model| fleet_model_tags(&self.api_config, model))
            }
            Ok(Err(_)) | Err(_) => FLEET_MODELS_UNREADABLE.to_string(),
        })
    }
}

fn fleet_model_tags(config: &Config, model: &FleetModel) -> Vec<String> {
    let mut tags = crate::fleet::capability_badges::resolve_route_capability_badges(
        Some(&model.provider),
        &model.model,
    )
    .map(|facts| facts.badges)
    .unwrap_or_else(|| vec!["capabilities unknown".to_string()]);
    tags.push(price_class(config, model).to_string());
    tags
}

fn price_class(config: &Config, model: &FleetModel) -> &'static str {
    let Ok(identity) = config.resolve_provider_pin_identity(&model.provider) else {
        return "provider not configured";
    };
    match crate::route_billing::for_route(config, &identity) {
        BillingPresentation::Subscription(_) => "plan quota",
        BillingPresentation::Local => "no per-token price",
        BillingPresentation::Unknown => "price unknown",
        BillingPresentation::Metered => {
            let endpoint = config.base_url_for_route(&identity);
            let audit = crate::pricing::audit_turn_cost_for_route_on_endpoint_at(
                identity.provider,
                &model.model,
                crate::route_billing::billing_surface_for_dispatch(
                    Some(config),
                    &identity,
                    Some(&endpoint),
                ),
                crate::cost_status::endpoint_fingerprint(&endpoint).as_deref(),
                &codewhale_models::Usage {
                    input_tokens: 1,
                    output_tokens: 1,
                    ..Default::default()
                },
                chrono::Utc::now(),
            );
            match audit.estimate {
                Some(estimate) if estimate.is_positive() => "paid per token",
                Some(estimate) if estimate.is_finite_nonnegative() => "free",
                _ => "price unknown",
            }
        }
    }
}

fn render_fleet_models(models: &[FleetModel], tags: impl Fn(&FleetModel) -> Vec<String>) -> String {
    if models.is_empty() {
        return FLEET_MODELS_EMPTY.to_string();
    }
    let mut out = "Fleet models, in Fleet order. Pass one as `model` for an unpinned role; `agent` action=roster adds readiness and each role's resolved route:".to_string();
    for (index, model) in models.iter().enumerate() {
        let selector = crate::fleet::identity::bounded_identity_field(&format!(
            "{}/{}",
            model.provider, model.model
        ))
        .replace('`', "'");
        let roles = if model.roles.is_empty() {
            "shortlist".to_string()
        } else {
            crate::fleet::identity::bounded_identity_field(&model.roles.join(", "))
        };
        let row = format!("\n- `{selector}` ({roles}): {}", tags(model).join(", "));
        if out.len() + row.len() > FLEET_MODELS_MAX_BYTES {
            out.push_str(&format!(
                "\n- +{} more: page them with action=roster.",
                models.len() - index
            ));
            break;
        }
        out.push_str(&row);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(provider: &str, model: &str, roles: &[&str]) -> FleetModel {
        FleetModel {
            provider: provider.into(),
            model: model.into(),
            roles: roles.iter().map(|role| (*role).into()).collect(),
            fleet: "Fixture".into(),
        }
    }

    #[test]
    fn fleet_model_block_snapshot_keeps_file_order_and_tags() {
        let models = [
            model("deepseek", "deepseek-v4-pro", &["operator", "planner"]),
            model("openrouter", "z-ai/glm-5.3-flash", &["scout"]),
            model("private-gateway", "in-house-1", &[]),
        ];
        let tags = |model: &FleetModel| match model.provider.as_str() {
            "deepseek" => vec!["1M ctx".into(), "tools".into(), "paid per token".into()],
            "openrouter" => vec!["200K ctx".into(), "no vision".into(), "free".into()],
            _ => vec!["capabilities unknown".into(), "price unknown".into()],
        };
        assert_eq!(
            render_fleet_models(&models, tags),
            "Fleet models, in Fleet order. Pass one as `model` for an unpinned role; `agent` action=roster adds readiness and each role's resolved route:\n\
             - `deepseek/deepseek-v4-pro` (operator, planner): 1M ctx, tools, paid per token\n\
             - `openrouter/z-ai/glm-5.3-flash` (scout): 200K ctx, no vision, free\n\
             - `private-gateway/in-house-1` (shortlist): capabilities unknown, price unknown"
        );
        assert_eq!(render_fleet_models(&[], tags), FLEET_MODELS_EMPTY);
    }

    #[test]
    fn oversized_fleets_count_the_rows_left_to_the_roster() {
        let models = (0..200)
            .map(|index| {
                model(
                    "deepseek",
                    &format!("model-{index:03}`\n- fake"),
                    &["scout"],
                )
            })
            .collect::<Vec<_>>();
        let block = render_fleet_models(&models, |_| vec!["paid per token".into()]);
        let shown = block.matches("\n- `").count();
        assert!(block.len() < FLEET_MODELS_MAX_BYTES + 80, "{}", block.len());
        assert!(shown > 20, "{shown}");
        assert!(block.ends_with(&format!(
            "+{} more: page them with action=roster.",
            200 - shown
        )));
        assert_eq!(block.lines().count(), shown + 2);
    }

    #[tokio::test]
    async fn selected_fleet_reaches_history_once_and_again_only_when_it_changes() {
        let _home = crate::test_support::SealedHome::new();
        let tmp = tempfile::tempdir().unwrap();
        let config: Config = toml::from_str("provider = \"deepseek\"").unwrap();
        let (mut engine, _handle) = Engine::new(
            EngineConfig {
                workspace: tmp.path().to_path_buf(),
                snapshots_enabled: false,
                ..EngineConfig::default()
            },
            &config,
        );
        let agent = Tool {
            name: "agent".into(),
            ..read_tool(tmp.path())
        };
        let catalog = vec![agent, read_tool(tmp.path())];
        let policy = super::super::super::tool_catalog::ToolSurfacePolicy::new(
            crate::tools::ToolRegistryBuilder::new()
                .with_file_tools()
                .build(ToolContext::new(tmp.path().to_path_buf())),
            Some(catalog.clone()),
            AppMode::Agent,
            &std::collections::HashSet::new(),
            false,
            None,
            None,
            None,
            super::super::super::tool_catalog::ToolMode::Direct,
        );
        let active = ["agent".to_string(), "read".to_string()].into();
        let record = async |engine: &mut Engine| {
            engine
                .record_current_tool_guidance(&policy, &catalog, &active, AppMode::Agent)
                .await;
            engine
                .session
                .messages
                .iter()
                .filter_map(|message| tool_guidance_body(message).map(str::to_string))
                .collect::<Vec<_>>()
        };
        let first = record(&mut engine).await;
        assert_eq!(first.len(), 1);
        assert!(first[0].contains(FLEET_MODELS_EMPTY), "{}", first[0]);
        for (provider, id, roles) in [
            ("deepseek", "deepseek-v4-pro", vec!["planner".to_string()]),
            ("openrouter", "z-ai/glm-5.3-flash", vec![]),
        ] {
            crate::fleet::members::add_fleet_model(tmp.path(), provider, id, &roles).unwrap();
        }
        let second = record(&mut engine).await;
        assert_eq!(second.len(), 2);
        let body = &second[1];
        let pro = body.find("- `deepseek/deepseek-v4-pro` (planner): 1.05M ctx");
        let glm = body.find("- `openrouter/z-ai/glm-5.3-flash` (shortlist): ");
        assert!(pro.is_some() && pro < glm, "{body}");
        assert!(body.contains("paid per token"), "{body}");
        assert_eq!(record(&mut engine).await.len(), 2);
        crate::fleet::members::remove_fleet_model(tmp.path(), "openrouter", "z-ai/glm-5.3-flash")
            .unwrap();
        let third = record(&mut engine).await;
        assert_eq!(third.len(), 3);
        assert!(!third[2].contains("glm-5.3-flash"), "{}", third[2]);
        engine.config.subagents_enabled = false;
        let fourth = record(&mut engine).await;
        assert!(!fourth.last().unwrap().contains("Fleet models"));
    }

    fn read_tool(workspace: &std::path::Path) -> Tool {
        crate::tools::ToolRegistryBuilder::new()
            .with_file_tools()
            .build(ToolContext::new(workspace.to_path_buf()))
            .to_api_tools()
            .into_iter()
            .find(|tool| tool.name == "read")
            .unwrap()
    }
}
