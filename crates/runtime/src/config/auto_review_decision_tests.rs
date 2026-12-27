use super::*;
use crate::test_support::{EnvVarGuard, lock_test_env};
use std::fs;

#[test]
fn auto_review_decision_parses_defaults_and_validates() -> Result<()> {
    let _lock = lock_test_env();
    let temp = tempfile::tempdir()?;
    let home = temp.path().join("home");
    fs::create_dir_all(&home)?;
    let _home = EnvVarGuard::set("CODEWHALE_HOME", home.as_os_str());
    let _managed = EnvVarGuard::remove("CODEWHALE_MANAGED_CONFIG_PATH");
    let user_config = home.join("config.toml");

    fs::write(
        &user_config,
        r#"
[auto_review.decision]
provider = "typesafe"
model = "jev-latest"
base_url = "https://decisions.example.test/v1"
api_key_env = "AUTO_REVIEW_TEST_KEY"
min_confidence = 0.8
timeout_secs = 30
"#,
    )?;
    let loaded = Config::load(Some(user_config.clone()), None)?;
    let decision = loaded.auto_review_decision().expect("decision table");
    assert_eq!(decision.provider(), Some("typesafe"));
    assert_eq!(decision.model(), Some("jev-latest"));
    assert_eq!(decision.min_confidence(), 0.8);
    assert_eq!(decision.timeout_secs(), 30);
    assert_eq!(
        decision.base_url.as_deref(),
        Some("https://decisions.example.test/v1")
    );
    assert_eq!(
        decision.api_key_env.as_deref(),
        Some("AUTO_REVIEW_TEST_KEY")
    );
    assert_eq!(loaded.auto_review_reviewer_model(), None);

    fs::write(
        &user_config,
        r#"
[auto_review.decision]
provider = "openrouter"
model = "typesafe/jev-1.13"
"#,
    )?;
    let defaults = Config::load(Some(user_config.clone()), None)?;
    let decision = defaults.auto_review_decision().expect("decision table");
    assert_eq!(
        decision.min_confidence(),
        DEFAULT_AUTO_REVIEW_DECISION_MIN_CONFIDENCE
    );
    assert_eq!(
        decision.timeout_secs(),
        DEFAULT_AUTO_REVIEW_DECISION_TIMEOUT_SECS
    );

    fs::write(
        &user_config,
        r#"
[auto_review]
reviewer_model = "claude-sonnet-5-5"
"#,
    )?;
    let text_default = Config::load(Some(user_config.clone()), None)?;
    assert!(text_default.auto_review_decision().is_none());
    assert_eq!(
        text_default.auto_review_reviewer_model(),
        Some("claude-sonnet-5-5")
    );

    for (body, expected) in [
        (
            "provider = \"bogus\"\nmodel = \"jev\"",
            "auto_review.decision.provider",
        ),
        (
            "provider = \"typesafe\"\nmodel = \"bad model\"",
            "auto_review.decision.model",
        ),
        (
            "provider = \"typesafe\"\nmodel = \"jev\"\nmin_confidence = 1.5",
            "auto_review.decision.min_confidence",
        ),
        (
            "provider = \"typesafe\"\nmodel = \"jev\"\nbase_url = \"  \"",
            "auto_review.decision.base_url",
        ),
        (
            "provider = \"typesafe\"\nmodel = \"jev\"\napi_key_env = \"BAD ENV\"",
            "auto_review.decision.api_key_env",
        ),
    ] {
        fs::write(&user_config, format!("[auto_review.decision]\n{body}\n"))?;
        let err = Config::load(Some(user_config.clone()), None)
            .expect_err("invalid auto_review.decision must fail validation");
        assert!(err.to_string().contains(expected), "{expected}: {err:#}");
    }
    Ok(())
}
