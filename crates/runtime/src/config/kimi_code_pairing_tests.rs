use super::*;

#[test]
fn membership_roster_passes_on_kimi_code_endpoint() {
    for model in [
        KIMI_CODE_K3_MODEL,
        KIMI_CODE_K3_256K_MODEL,
        DEFAULT_KIMI_CODE_MODEL,
        KIMI_CODE_HIGHSPEED_MODEL,
    ] {
        assert!(
            validate_kimi_code_api_model_id(
                ProviderKind::Moonshot,
                DEFAULT_KIMI_CODE_BASE_URL,
                model,
            )
            .is_ok(),
            "{model} must be accepted on the exact Kimi Code membership endpoint"
        );
    }
}

#[test]
fn direct_platform_ids_fail_on_kimi_code_endpoint() {
    for model in [
        MOONSHOT_KIMI_K3_MODEL,
        DEFAULT_MOONSHOT_MODEL,
        MOONSHOT_KIMI_K2_6_MODEL,
    ] {
        let err = validate_kimi_code_api_model_id(
            ProviderKind::Moonshot,
            DEFAULT_KIMI_CODE_BASE_URL,
            model,
        )
        .expect_err("direct-platform ids are not Kimi Code membership roster models");
        assert!(err.contains(model), "{err}");
        assert!(err.contains("api.moonshot.ai/v1"), "{err}");
    }
}

#[test]
fn membership_ids_fail_on_direct_moonshot_endpoint() {
    for model in [
        KIMI_CODE_K3_MODEL,
        KIMI_CODE_K3_256K_MODEL,
        DEFAULT_KIMI_CODE_MODEL,
        KIMI_CODE_HIGHSPEED_MODEL,
    ] {
        let err = validate_kimi_code_api_model_id(
            ProviderKind::Moonshot,
            DEFAULT_MOONSHOT_BASE_URL,
            model,
        )
        .expect_err("membership ids are not direct-platform catalog models");
        assert!(err.contains(model), "{err}");
        assert!(err.contains("api.kimi.com/coding/v1"), "{err}");
    }
}

#[test]
fn canonical_pairs_pass_and_custom_gateways_are_untouched() {
    // Canonical pairs pass on both endpoints.
    for (base_url, model) in [
        (DEFAULT_KIMI_CODE_BASE_URL, KIMI_CODE_K3_MODEL),
        (DEFAULT_KIMI_CODE_BASE_URL, KIMI_CODE_K3_256K_MODEL),
        (DEFAULT_KIMI_CODE_BASE_URL, DEFAULT_KIMI_CODE_MODEL),
        (DEFAULT_KIMI_CODE_BASE_URL, KIMI_CODE_HIGHSPEED_MODEL),
        (DEFAULT_MOONSHOT_BASE_URL, MOONSHOT_KIMI_K3_MODEL),
        (DEFAULT_MOONSHOT_BASE_URL, DEFAULT_MOONSHOT_MODEL),
        (DEFAULT_MOONSHOT_BASE_URL, MOONSHOT_KIMI_K2_6_MODEL),
    ] {
        assert!(
            validate_kimi_code_api_model_id(ProviderKind::Moonshot, base_url, model).is_ok(),
            "{base_url} / {model}"
        );
    }
    // The pre-existing cross-pairings still fail closed.
    assert!(
        validate_kimi_code_api_model_id(
            ProviderKind::Moonshot,
            DEFAULT_KIMI_CODE_BASE_URL,
            MOONSHOT_KIMI_K3_MODEL,
        )
        .is_err()
    );
    assert!(
        validate_kimi_code_api_model_id(
            ProviderKind::Moonshot,
            DEFAULT_MOONSHOT_BASE_URL,
            KIMI_CODE_K3_MODEL,
        )
        .is_err()
    );
    // Custom gateways keep their own wire contract, membership ids
    // included: only the two canonical endpoints enforce pairings.
    for model in [
        KIMI_CODE_K3_MODEL,
        KIMI_CODE_K3_256K_MODEL,
        DEFAULT_KIMI_CODE_MODEL,
        KIMI_CODE_HIGHSPEED_MODEL,
        MOONSHOT_KIMI_K3_MODEL,
    ] {
        assert!(
            validate_kimi_code_api_model_id(
                ProviderKind::Moonshot,
                "https://proxy.example/v1",
                model,
            )
            .is_ok(),
            "{model} on a custom gateway"
        );
    }
}
