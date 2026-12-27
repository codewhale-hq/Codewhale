use super::*;
use crate::approval_log::ApprovalDecider;
use crate::llm_client::mock::{MockLlmClient, canned};
use codewhale_sandbox::SandboxPolicy;

const SANDBOX_POLICY: &str = "allowed_sandbox_modes = ['read-only', 'workspace-write']\n";

fn config_with(dir: &Path, requirements: Option<&str>) -> Config {
    let path = dir.join("requirements.toml");
    if let Some(requirements) = requirements {
        fs::write(&path, requirements).expect("requirements");
    }
    let mut config = Config::default();
    config.requirements_path = Some(path.display().to_string());
    config.sandbox_mode = Some("read-only".into());
    config
}

#[tokio::test]
async fn a_persons_approval_follows_sandbox_limits_only() {
    for (requirements, person, automatic) in [
        (None, false, false),
        (Some(SANDBOX_POLICY), true, true),
        (
            Some("allowed_approval_policies = ['on-request']\n"),
            false,
            true,
        ),
        (Some("allowed_sandbox_modes = 'read-only'\n"), true, true),
    ] {
        let dir = tempdir().expect("tempdir");
        let config = config_with(dir.path(), requirements);
        let client: crate::core::model_client::SharedModelClient =
            std::sync::Arc::new(MockLlmClient::new(Vec::new()));
        let (engine, _handle) =
            Engine::new_with_model_client(deterministic_engine_config(dir.path()), &config, client);
        for (by, refused) in [
            (ApprovalDecider::User, person),
            (ApprovalDecider::Posture, automatic),
        ] {
            let error = engine
                .sandbox_beyond_managed_policy(&SandboxPolicy::DangerFullAccess, by)
                .await;
            assert_eq!(error.is_some(), refused, "{requirements:?} {by:?}");
        }
        let unreadable = requirements.is_some_and(|text| !text.contains('['));
        let within = engine
            .sandbox_beyond_managed_policy(&SandboxPolicy::default(), ApprovalDecider::User)
            .await;
        assert_eq!(within.is_some(), unreadable, "{requirements:?}");
    }
}

#[tokio::test]
async fn an_escalation_past_the_sandbox_policy_never_opens_a_card() {
    for (requested, asks) in [("danger-full-access", false), ("workspace-write", true)] {
        let workspace = tempdir().expect("tempdir");
        let policy_dir = tempdir().expect("policy directory");
        let config = config_with(policy_dir.path(), Some(SANDBOX_POLICY));
        let input = json!({
            "command": "echo written > escalation.txt",
            "sandbox_permissions": requested,
            "justification": "the command writes one requested file",
        });
        let mock = std::sync::Arc::new(MockLlmClient::new(vec![
            canned::tool_call_turn("call-limited", "bash", &input.to_string()),
            canned::simple_text_turn("Done."),
        ]));
        let client: crate::core::model_client::SharedModelClient = mock.clone();
        let (engine, handle) = Engine::new_with_model_client(
            deterministic_engine_config(workspace.path()),
            &config,
            client,
        );
        let task = tokio::spawn(engine.run());
        handle
            .send(external_user_message_op(
                "Write the file.",
                AppMode::Agent,
                &config,
            ))
            .await
            .expect("send turn");
        let mut asked = false;
        let mut refusal = None;
        let mut rx = handle.rx_event.write().await;
        loop {
            let event = tokio::time::timeout(model_turn_event_timeout(), rx.recv())
                .await
                .expect("timed out waiting for the turn")
                .expect("engine event stream closed");
            match event {
                Event::ApprovalRequired { id, .. } => {
                    asked = true;
                    handle.deny_tool_call(&id).await.expect("deny call");
                }
                Event::ToolCallComplete {
                    model_call: Some(model_call),
                    result: Err(error),
                    ..
                } if model_call.provider_id == "call-limited" => {
                    refusal = Some(error.to_string());
                }
                Event::TurnComplete { .. } => break,
                _ => {}
            }
        }
        drop(rx);
        assert_eq!(asked, asks, "{requested}");
        if !asks {
            let refusal = refusal.expect("the call is refused");
            assert!(refusal.contains("Your organization"), "{refusal}");
        }
        assert!(!workspace.path().join("escalation.txt").exists());
        handle.send(Op::Shutdown).await.expect("shutdown engine");
        task.await.expect("engine task");
    }
}
