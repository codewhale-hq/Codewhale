use super::*;

fn literal_auto_relay_config() -> Config {
    let mut config = Config::default();
    let relay = config
        .providers
        .get_or_insert_with(Default::default)
        .custom
        .entry("relay".to_string())
        .or_default();
    relay.kind = Some("openai-compatible".to_string());
    relay.base_url = Some("http://127.0.0.1:9/v1".to_string());
    relay.auth_mode = Some("none".to_string());
    relay.model = Some("other-model".to_string());
    relay.literal_auto = Some(true);
    config.provider = Some("relay".to_string());
    config
}

#[tokio::test]
async fn ready_provider_route_preserves_explicit_literal_auto_over_a_saved_model() {
    let config = literal_auto_relay_config();
    let identity = config.active_provider_identity().unwrap();
    let route = ready_provider_route(&config, &identity, Some("Auto"))
        .await
        .unwrap();
    assert_eq!(route.model, "Auto");
}

#[tokio::test]
async fn exact_thread_creation_requires_opt_in_and_a_current_binding_for_literal_auto() -> Result<()>
{
    let mut config = literal_auto_relay_config();
    let identity = config.active_provider_identity().unwrap();
    let selection = crate::model_inventory::exact_route_inventory(
        &config,
        &identity,
        &Default::default(),
        &["auto".to_string()],
    )
    .map_err(anyhow::Error::msg)?
    .models
    .into_iter()
    .find(|row| row.model == "auto")
    .expect("literal model should be selectable")
    .selection;
    let manager = RuntimeThreadManager::open(
        config.clone(),
        PathBuf::from("."),
        test_manager_config(test_runtime_dir()),
    )?;
    let request = CreateThreadRequest {
        model_provider: Some("custom".to_string()),
        model_provider_id: Some("relay".to_string()),
        model: Some("auto".to_string()),
        route_selection: Some(selection),
        allow_shell: Some(false),
        ..Default::default()
    };
    let thread = manager.create_thread(request.clone()).await?;
    assert_eq!(thread.model, "auto");
    assert_eq!(thread.model_provider_id.as_deref(), Some("relay"));

    let mut stale = request.clone();
    stale.route_selection.as_mut().unwrap().binding_id.push('x');
    let error = manager.create_thread(stale).await.unwrap_err();
    assert!(error.is::<RuntimeThreadCreateRouteConflict>());

    config.provider_config_for_mut(&identity)?.literal_auto = Some(false);
    manager.reload_config(config).await?;
    let error = manager.create_thread(request).await.unwrap_err();
    assert!(error.is::<RuntimeThreadCreateRouteConflict>());
    Ok(())
}
