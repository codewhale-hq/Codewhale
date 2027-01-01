use super::report::{DoctorVerdictFacts, doctor_env_key_label, doctor_verdict};
use super::{
    DOCTOR_PROBE_TIMEOUT, DoctorAccountListingError, doctor_live_probe_failure,
    doctor_probe_timed_out,
};
use crate::resolve_credential_diagnostic;
use codewhale_runtime::config::Config;

#[test]
fn a_fresh_home_is_not_ready_and_names_the_provider_step() {
    let verdict = doctor_verdict(
        &codewhale_config::SetupState::default(),
        "deepseek",
        &DoctorVerdictFacts::default(),
    );
    assert!(verdict.starts_with("Not ready"), "{verdict}");
    assert!(verdict.contains("/connect"), "{verdict}");
}

#[test]
fn a_route_without_a_verified_key_is_not_called_missing() {
    // A fresh home derives NeedsAction for the default route because
    // doctor does not read saved keys; the verdict must not claim there is
    // no provider, and names both the headless fix and the probe.
    use codewhale_config::{SetupState, SetupStep, StepEntry, StepStatus};
    let mut state = SetupState::default();
    state.set_step(
        SetupStep::ProviderModel,
        StepEntry::new(StepStatus::NeedsAction, true, "inherited"),
    );
    let verdict = doctor_verdict(&state, "deepseek", &DoctorVerdictFacts::default());
    assert!(verdict.starts_with("Not ready"), "{verdict}");
    assert!(!verdict.contains("no model provider"), "{verdict}");
    assert!(
        verdict.contains("`codewhale auth set --provider deepseek`"),
        "{verdict}"
    );
    assert!(verdict.contains("--probe-api"), "{verdict}");
}

#[test]
fn finished_setup_with_an_unconfirmed_key_is_not_ready() {
    use codewhale_config::{
        ConstitutionChoice, RuntimePostureSource, SetupState, SetupStep, StepEntry, StepStatus,
    };
    let mut state = SetupState::default();
    state.set_step(
        SetupStep::Language,
        StepEntry::new(StepStatus::Verified, true, "0.10.1"),
    );
    state.set_step(
        SetupStep::ProviderModel,
        StepEntry::new(StepStatus::NeedsAction, true, "0.10.1"),
    );
    state.runtime_posture_source = RuntimePostureSource::Confirmed;
    state.constitution_choice = ConstitutionChoice::Bundled;
    assert!(state.first_run_ready(), "fixture must be wizard-ready");
    let verdict = doctor_verdict(&state, "deepseek", &DoctorVerdictFacts::default());
    assert!(verdict.starts_with("Not ready"), "{verdict}");
    assert!(verdict.contains("/connect"), "{verdict}");

    state.set_step(
        SetupStep::ProviderModel,
        StepEntry::new(StepStatus::Verified, true, "0.10.1"),
    );
    assert_eq!(
        doctor_verdict(&state, "deepseek", &DoctorVerdictFacts::default()),
        "Ready: setup is complete."
    );
}

fn facts(
    onboarded: bool,
    env_key_source: Option<&str>,
    live_probe: Option<bool>,
) -> DoctorVerdictFacts {
    DoctorVerdictFacts {
        onboarded,
        env_key_source: env_key_source.map(str::to_string),
        live_probe,
        live_probe_timed_out: false,
        live_probe_listing: None,
        route_record_stale: false,
        route_credential_unavailable: false,
    }
}

#[test]
fn completed_tui_onboarding_is_not_unfinished_setup() {
    // TUI onboarding records the route step only; never the wizard's
    // language/constitution steps.
    use codewhale_config::{SetupState, SetupStep, StepEntry, StepStatus};
    let mut state = SetupState::default();
    state.set_step(
        SetupStep::ProviderModel,
        StepEntry::new(StepStatus::Configured, true, "0.10.1"),
    );
    assert!(!state.first_run_ready(), "fixture is not wizard-ready");
    let verdict = doctor_verdict(&state, "openai", &facts(true, None, None));
    assert!(verdict.starts_with("Ready: setup is complete"), "{verdict}");
    assert!(verdict.contains("--probe-api"), "{verdict}");
    assert!(!verdict.contains("unfinished"), "{verdict}");

    // Without the receipt (or a key) the wizard's verdict stands.
    let verdict = doctor_verdict(&state, "openai", &facts(false, None, None));
    assert!(
        verdict.contains("first-run setup is unfinished"),
        "{verdict}"
    );
}

#[test]
fn onboarded_home_without_a_record_is_ready_but_a_recorded_failure_is_not() {
    use codewhale_config::{InheritedConfigFacts, SetupState};
    let derived = SetupState::derive_inherited(&InheritedConfigFacts {
        has_provider_route: true,
        ..Default::default()
    });
    let verdict = doctor_verdict(&derived, "openai", &facts(true, None, None));
    assert!(
        verdict.starts_with("Ready: onboarding is complete"),
        "{verdict}"
    );

    let mut recorded = derived.clone();
    recorded.inherited = false;
    let verdict = doctor_verdict(&recorded, "openai", &facts(true, None, None));
    assert!(verdict.starts_with("Not ready"), "{verdict}");
}

#[test]
fn a_set_env_key_is_ready_and_named_for_any_provider() {
    use codewhale_config::{InheritedConfigFacts, SetupState};
    // Structural derivation keeps NeedsAction: env never certifies it.
    let derived = SetupState::derive_inherited(&InheritedConfigFacts {
        has_provider_route: true,
        ..Default::default()
    });
    let verdict = doctor_verdict(
        &derived,
        "anthropic",
        &facts(false, Some("ANTHROPIC_API_KEY"), None),
    );
    assert_eq!(
        verdict,
        "Ready: anthropic key is set via ANTHROPIC_API_KEY (not checked offline; run `codewhale doctor --probe-api` to verify)."
    );
}

#[test]
fn the_live_probe_result_decides_the_verdict() {
    use codewhale_config::{SetupState, SetupStep, StepEntry, StepStatus};
    let mut state = SetupState::default();
    state.set_step(
        SetupStep::ProviderModel,
        StepEntry::new(StepStatus::NeedsAction, true, "0.10.1"),
    );
    let verdict = doctor_verdict(&state, "openai", &facts(false, None, Some(true)));
    assert!(
        verdict.starts_with("Ready: the live openai API check passed"),
        "{verdict}"
    );

    let verdict = doctor_verdict(
        &state,
        "openai",
        &facts(true, Some("OPENAI_API_KEY"), Some(false)),
    );
    assert!(verdict.starts_with("Not ready"), "{verdict}");
    assert!(verdict.contains("API Connectivity"), "{verdict}");
}

/// #6889: a live check that ran out of time has not shown the key or the
/// route to be wrong, so the verdict does not say "Not ready" or point at
/// replacing the key.
#[test]
fn an_unreadable_go_listing_is_reported_without_blaming_the_key() {
    let state = codewhale_config::SetupState::default();
    let listing = |reason| DoctorVerdictFacts {
        live_probe_listing: Some(DoctorAccountListingError(reason)),
        ..facts(true, Some("OPENCODE_GO_API_KEY"), Some(false))
    };
    let network = doctor_verdict(
        &state,
        "opencode-go",
        &listing(Some(
            codewhale_config::catalog::CatalogRefreshError::Network,
        )),
    );
    assert!(
        network.contains("could not read the opencode-go account model listing (network error)"),
        "{network}"
    );
    assert!(!network.contains("auth set"), "{network}");
    let refused = doctor_verdict(
        &state,
        "opencode-go",
        &listing(Some(
            codewhale_config::catalog::CatalogRefreshError::Forbidden,
        )),
    );
    assert!(refused.contains("refused the key (forbidden)"), "{refused}");
    assert!(
        refused.contains("auth set --provider opencode-go"),
        "{refused}"
    );

    let config: Config = toml::from_str(
        "provider = \"opencode-go\"\n[providers.opencode_go]\napi_key = \"test-go-key\"\n",
    )
    .expect("Go configuration");
    let (headline, reasons) = doctor_live_probe_failure(
        &config,
        &anyhow::Error::new(DoctorAccountListingError(None)),
    );
    assert_eq!(headline, "Account model listing unavailable");
    assert!(reasons[0].contains("(refresh failed)"), "{reasons:?}");
    assert!(!reasons[0].contains("test-go-key"), "{reasons:?}");
}

#[test]
fn a_live_probe_that_timed_out_is_not_reported_as_a_rejected_key() {
    let state = codewhale_config::SetupState::default();
    let verdict = doctor_verdict(
        &state,
        "openai",
        &DoctorVerdictFacts {
            live_probe_timed_out: true,
            ..facts(true, Some("OPENAI_API_KEY"), Some(false))
        },
    );
    assert!(verdict.starts_with("Not confirmed"), "{verdict}");
    assert!(verdict.contains("may still be loading"), "{verdict}");
    assert!(verdict.contains("--probe-api"), "{verdict}");
    assert!(!verdict.contains("auth set"), "{verdict}");

    let timed_out = anyhow::Error::new(codewhale_engine::llm_client::LlmError::Timeout(
        DOCTOR_PROBE_TIMEOUT,
    ))
    .context("live check");
    assert!(doctor_probe_timed_out(&timed_out));
    let refused = anyhow::Error::new(codewhale_engine::llm_client::LlmError::from_http_response(
        502,
        "resources busy",
    ));
    assert!(!doctor_probe_timed_out(&refused));
    assert!(!doctor_probe_timed_out(&anyhow::anyhow!("connect timeout")));
}

#[test]
fn env_key_source_names_the_providers_own_variable_without_its_value() {
    let _lock = crate::test_support::lock_test_env();
    let _cli = crate::test_support::EnvVarGuard::remove(codewhale_config::CLI_API_KEY_ENV);
    let _openai = crate::test_support::EnvVarGuard::set("OPENAI_API_KEY", "MUST-NOT-BE-SHOWN");
    let config = {
        let __cw_config_init_0_0 = Some("openai".to_string());
        let mut __cw_config_init_0_value: codewhale_runtime::config::Config = Default::default();
        __cw_config_init_0_value.provider = __cw_config_init_0_0;
        __cw_config_init_0_value
    };
    let source = codewhale_runtime::config::active_provider_env_api_key_source(&config)
        .expect("ambient key present");
    assert_eq!(source, "OPENAI_API_KEY");
    let label = doctor_env_key_label(&source);
    assert_eq!(
        label,
        "set via OPENAI_API_KEY (value not shown; not checked offline)"
    );
    assert!(!label.contains("MUST-NOT-BE-SHOWN"));
    // The structural contract is untouched: env presence is not readiness.
    assert!(
        !resolve_credential_diagnostic(&config)
            .availability
            .certifies_ready()
    );

    let _openai = crate::test_support::EnvVarGuard::remove("OPENAI_API_KEY");
    assert_eq!(
        codewhale_runtime::config::active_provider_env_api_key_source(&config),
        None
    );
}
