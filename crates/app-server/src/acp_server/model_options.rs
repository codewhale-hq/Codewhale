use super::{AcpError, Config, SessionViewContext, UpdateThreadRequest, acp, spawn_blocking_io};
use codewhale_config::ProviderKind;
use codewhale_engine::model_inventory::{RouteSelection, exact_route_inventory};
use codewhale_engine::provider_lake::{configured_providers, models_for_provider};
use codewhale_engine::provider_readiness::ProviderReadinessSnapshot;
use codewhale_runtime::config::ProviderIdentity;
use codewhale_util::bounded_lines::MAX_FRAME_BYTES;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub(super) struct View {
    pub response: acp::NewSessionResponse,
    pub routes: HashMap<String, Alternative>,
}

pub(super) async fn session_view_from(
    ctx: &SessionViewContext,
    session_id: &str,
    locale: codewhale_localization::Locale,
) -> Result<acp::NewSessionResponse, AcpError> {
    Ok(super::session_view_and_routes(ctx, session_id, locale)
        .await?
        .response)
}

pub(super) struct Alternative {
    identity: ProviderIdentity,
    model: String,
    selection: RouteSelection,
}

impl Alternative {
    pub fn request(self) -> UpdateThreadRequest {
        UpdateThreadRequest {
            model: Some(self.model),
            model_provider: Some(self.identity.persisted_kind().to_string()),
            model_provider_id: self.identity.persisted_id().map(str::to_string),
            route_selection: Some(self.selection),
            expected_idle: Some(true),
            ..Default::default()
        }
    }
}

pub(super) struct Choices {
    pub options: Vec<acp::SessionConfigSelectOption>,
    pub routes: HashMap<String, Alternative>,
}

pub(super) async fn load(
    ctx: &SessionViewContext,
    provider: Option<String>,
    provider_id: Option<String>,
    model: String,
) -> Result<Choices, AcpError> {
    let runtime = Arc::clone(&ctx.runtime);
    spawn_blocking_io(move || {
        let config = runtime.read_config().clone();
        let current = config
            .resolve_persisted_provider_identity(provider.as_deref(), provider_id.as_deref())
            .map_err(AcpError::invalid_params)?;
        choices(
            &config,
            &current,
            model,
            &runtime.provider_readiness_snapshot(),
        )
    })
    .await
    .map_err(|error| AcpError::internal(error.to_string()))?
}

fn choices(
    config: &Config,
    current: &ProviderIdentity,
    model: String,
    health: &ProviderReadinessSnapshot,
) -> Result<Choices, AcpError> {
    let mut providers = configured_providers(config);
    providers.retain(|p| p != current && p.provider != ProviderKind::Antigravity);
    providers.sort_by(|a, b| a.key.as_str().cmp(b.key.as_str()));
    let mut list = ModelList::new(!providers.is_empty());
    list.add(current, model, None);
    if list.choices.options.is_empty() {
        return Err(AcpError::invalid_params(
            "The current model ID cannot be shown in the ACP model picker",
        ));
    }
    for model in models_for_provider(config, current) {
        list.add(current, model, None);
    }
    for identity in std::iter::once(current).chain(&providers) {
        let retained = configured_model_ids(config, identity);
        let Ok(inventory) = exact_route_inventory(config, identity, health, &retained) else {
            continue;
        };
        if !inventory.is_current(config, identity) {
            continue;
        }
        for row in inventory.models {
            if row.readiness.can_attempt() {
                let switch = (identity != current).then_some(row.selection);
                list.add(identity, row.model, switch);
            }
        }
    }
    Ok(list.choices)
}

fn configured_model_ids(config: &Config, identity: &ProviderIdentity) -> Vec<String> {
    if !config.model_ids_pass_through_for_provider(identity) {
        return Vec::new();
    }
    config
        .provider_config_for(identity)
        .and_then(|entry| entry.model_context_windows.as_ref())
        .into_iter()
        .flat_map(|windows| windows.keys())
        .filter(|id| {
            !id.is_empty()
                && !id.eq_ignore_ascii_case("auto")
                && !id.chars().any(|c| c.is_control() || c.is_whitespace())
        })
        .cloned()
        .collect()
}

struct ModelList {
    choices: Choices,
    seen: HashSet<String>,
    qualify: bool,
    remaining: usize,
}

impl ModelList {
    fn new(qualify: bool) -> Self {
        Self {
            choices: Choices {
                options: Vec::new(),
                routes: HashMap::new(),
            },
            seen: HashSet::new(),
            qualify,
            remaining: MAX_FRAME_BYTES / 2,
        }
    }

    fn add(
        &mut self,
        identity: &ProviderIdentity,
        model: String,
        selection: Option<RouteSelection>,
    ) {
        if model.is_empty() || model.chars().any(char::is_control) {
            return;
        }
        let value = match &selection {
            None => model.clone(),
            Some(route) => {
                let key = codewhale_runtime::hashing::sha256_hex(format!(
                    "{}:{}",
                    route.route_id, route.binding_id
                ));
                format!("cw-route:{key}")
            }
        };
        if self.seen.contains(&value) {
            return;
        }
        let label = if self.qualify {
            format!("{} · {model}", identity.key)
        } else {
            model.clone()
        };
        let option = acp::SessionConfigSelectOption::new(value.clone(), label);
        let Ok(encoded) = serde_json::to_vec(&option) else {
            return;
        };
        if selection.is_some() && encoded.len() > MAX_FRAME_BYTES / 4 {
            return;
        }
        let Some(remaining) = self.remaining.checked_sub(encoded.len() + 1) else {
            return;
        };
        self.remaining = remaining;
        self.seen.insert(value.clone());
        self.choices.options.push(option);
        if let Some(selection) = selection {
            self.choices.routes.insert(
                value,
                Alternative {
                    identity: identity.clone(),
                    model,
                    selection,
                },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{Rig, fixture_config};
    use super::*;
    use codewhale_engine::llm_client::mock::canned;
    use codewhale_runtime::config::ProviderConfig;
    use serde_json::{Value, json};

    fn two_providers() -> Config {
        let mut config = fixture_config();
        config.providers.as_mut().unwrap().custom.insert(
            "llama-swap".into(),
            ProviderConfig {
                kind: Some("openai-compatible".into()),
                base_url: Some("http://127.0.0.1:18182/v1".into()),
                model_context_windows: Some(
                    [
                        ("org/qwen:local".to_owned(), 196608),
                        ("fixture-model".to_owned(), 8192),
                        ("bad\nname".to_owned(), 4096),
                    ]
                    .into(),
                ),
                ..Default::default()
            },
        );
        config
    }

    fn choice(view: &Value, label: &str) -> String {
        view["configOptions"][1]["options"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["name"] == label)
            .unwrap_or_else(|| panic!("missing {label} in {view}"))["value"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    #[tokio::test]
    async fn model_options_switch_only_the_requested_session_and_keep_wire_ids_exact()
    -> anyhow::Result<()> {
        let mut rig = Rig::new(two_providers(), vec![])?;
        let a = rig.new_session().await;
        let b = rig.new_session().await;
        let view = rig.server.session_configuration(&a).await.unwrap();
        let target = choice(&view, "llama-swap · org/qwen:local");
        assert_eq!(
            choice(&view, "acp-fixture · fixture-model"),
            "fixture-model"
        );
        assert_ne!(choice(&view, "llama-swap · fixture-model"), "fixture-model");
        assert!(!view.to_string().contains("bad\\nname"));
        assert!(!view.to_string().contains("127.0.0.1"));
        assert!(!view.to_string().contains("local-test-key"));
        let select = |value: &str| json!({"sessionId":a,"configId":"model","value":value});
        for unknown in ["org/qwen:local", "cw-route:missing"] {
            assert_eq!(
                rig.server
                    .set_session_config(select(unknown))
                    .await
                    .unwrap_err()
                    .code,
                -32602
            );
        }
        let switched = rig
            .server
            .set_session_config(select(&target))
            .await
            .unwrap();
        assert_eq!(
            switched["configOptions"][1]["currentValue"],
            "org/qwen:local"
        );
        assert_eq!(switched["configOptions"][2], view["configOptions"][2]);
        assert_eq!(switched["configOptions"][0], view["configOptions"][0]);
        assert_eq!(
            choice(&switched, "llama-swap · fixture-model"),
            "fixture-model"
        );
        let thread = &rig.server.sessions[&a].thread_id;
        let current = rig.server.runtime.get_thread(thread).await?;
        assert_eq!(current.model_provider_id.as_deref(), Some("llama-swap"));
        assert_eq!(current.model, "org/qwen:local");
        assert_eq!(
            rig.server.session_configuration(&b).await.unwrap()["configOptions"],
            view["configOptions"]
        );
        assert!(
            rig.server
                .set_session_config(select(&target))
                .await
                .is_err()
        );
        let original = choice(&switched, "acp-fixture · fixture-model");
        let back = rig
            .server
            .set_session_config(select(&original))
            .await
            .unwrap();
        assert_eq!(back["configOptions"], view["configOptions"]);
        rig.close().await;
        Ok(())
    }

    #[tokio::test(flavor = "current_thread")]
    async fn another_provider_is_refused_while_a_tool_waits_for_approval() -> anyhow::Result<()> {
        let mut rig = Rig::new(
            two_providers(),
            vec![
                canned::tool_call_turn("w", "write", r#"{"path":"busy.txt","content":"x"}"#),
                canned::simple_text_turn("done"),
            ],
        )?;
        let id = rig.new_session().await;
        let before = rig.server.session_configuration(&id).await.unwrap();
        let target = choice(&before, "llama-swap · fixture-model");
        rig.drive(async |editor| {
            let prompt_id = json!(42);
            editor.send(json!({"jsonrpc":"2.0","id":prompt_id,"method":"session/prompt","params":{"sessionId":id,"prompt":"write"}})).await?;
            let permission = editor.until_permission().await?;
            let (result, _) = editor.request("session/set_config_option",json!({"sessionId":id,"configId":"model","value":target})).await?;
            assert!(result["error"].is_object(), "{result}");
            editor.send(json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":id}})).await?;
            editor.send(json!({"jsonrpc":"2.0","id":permission["id"],"result":{"outcome":{"outcome":"cancelled"}}})).await?;
            let (done, _) = editor.until_response(&prompt_id).await?;
            assert_eq!(done["result"]["stopReason"], "cancelled");
            Ok(())
        }).await?;
        assert_eq!(
            rig.server.session_configuration(&id).await.unwrap()["configOptions"],
            before["configOptions"]
        );
        assert!(!rig.workspace.join("busy.txt").exists());
        rig.close().await;
        Ok(())
    }

    #[test]
    fn a_full_model_list_cannot_drop_the_current_choice_or_admit_an_unlisted_route() {
        let config = two_providers();
        let identity = config.active_provider_identity().unwrap();
        let mut list = ModelList::new(true);
        list.add(&identity, "fixture-model".into(), None);
        list.add(
            &identity,
            "q".repeat(MAX_FRAME_BYTES / 4),
            Some(RouteSelection {
                route_id: "too-long-when-selected".into(),
                binding_id: "binding".into(),
            }),
        );
        assert!(
            choices(
                &config,
                &identity,
                "invalid\nmodel".into(),
                &Default::default()
            )
            .is_err()
        );
        list.remaining = 16;
        list.add(
            &identity,
            "org/other".into(),
            Some(RouteSelection {
                route_id: "id".into(),
                binding_id: "binding".into(),
            }),
        );
        assert_eq!(list.choices.options.len(), 1);
        assert!(list.choices.routes.is_empty());
    }
}
