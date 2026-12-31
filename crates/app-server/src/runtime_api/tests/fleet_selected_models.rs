use super::*;
use codewhale_engine::fleet::store::{FleetFile, FleetScope, save_fleet, set_selected};

#[tokio::test]
async fn selected_fleet_models_protect_pins_and_reject_stale_clients() -> Result<()> {
    let _env = lock_test_env();
    let root = tempfile::tempdir()?;
    let _home = EnvVarGuard::set("CODEWHALE_HOME", root.path().join("home"));
    let workspace = root.path().join("workspace");
    fs::create_dir_all(&workspace)?;
    let token = "fleet-owner";
    let (addr, _, handle) = spawn_test_server_with_root_token_mobile_workspace(
        root.path().join("server"),
        root.path().join("sessions"),
        Some(token.into()),
        false,
        workspace.clone(),
    )
    .await?
    .context("could not bind Fleet fixture")?;
    let client = codewhale_release::tls::reqwest_client_builder().build()?;
    let url = format!("http://{addr}/v1/fleet/selected/models");
    let get = || client.get(&url).bearer_auth(token);
    assert_eq!(
        client.get(&url).send().await?.status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        get()
            .send()
            .await?
            .error_for_status()?
            .json::<Value>()
            .await?,
        Value::Null
    );
    let fleet = FleetFile::parse(
        r#"schema = "fleet"
schema_revision = 2
name = "Test"

[operator]
provider = "openrouter"
model = "same"

[[members]]
id = "choice"
shortlist = true
provider = "other"
model = "same"
"#,
    )?;
    save_fleet(&fleet, FleetScope::Personal, &workspace)?;
    set_selected(&fleet.name, FleetScope::Personal, &workspace)?;
    let view: Value = get().send().await?.error_for_status()?.json().await?;
    assert_eq!(view["models"][0]["operator"], true);
    assert_eq!(view["models"][1]["removable"], true);
    let remove = |provider: &str| {
        client.put(&url).bearer_auth(token).json(&json!({
        "action":"remove","provider":provider,"model":"same","expected_revision": view["revision"]
    }))
    };
    assert_eq!(
        remove("openrouter").send().await?.status(),
        StatusCode::BAD_REQUEST
    );
    let updated: Value = remove("other")
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_ne!(updated["revision"], view["revision"]);
    assert_eq!(updated["models"].as_array().unwrap().len(), 1);
    assert_eq!(updated["models"][0]["provider"], "openrouter");
    assert_eq!(remove("other").send().await?.status(), StatusCode::CONFLICT);
    assert_eq!(
        get()
            .send()
            .await?
            .error_for_status()?
            .json::<Value>()
            .await?,
        updated
    );
    handle.abort();
    Ok(())
}
