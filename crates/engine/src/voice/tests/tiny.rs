use super::super::{asr_choice, check_asr, transcribe_selected, upload_available};
use super::*;
use crate::test_support::{EnvVarGuard, lock_test_env};
use codewhale_config::voice::AsrBackend;

fn isolated(home: &Path) -> Vec<EnvVarGuard> {
    vec![
        EnvVarGuard::set("CODEWHALE_HOME", home),
        EnvVarGuard::set("PATH", home),
        EnvVarGuard::set("CODEWHALE_WHISPER_MODEL", home.join("missing.bin")),
        EnvVarGuard::set("LC_ALL", "en_US.UTF-8"),
        EnvVarGuard::set("GROQ_API_KEY", "fixture-key"),
        EnvVarGuard::remove("CODEWHALE_ASR_MODEL"),
    ]
}

fn install_unreadable_pack(home: &Path) {
    let dir = home
        .join("models/tinyasr")
        .join(&super::super::packs::pack_revision()[..12]);
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["en-es-it-pt.tzf", "silero_vad.onnx"] {
        std::fs::write(dir.join(name), b"not a model").unwrap();
    }
}

#[test]
fn an_installed_pack_is_preferred_and_keeps_audio_local_for_other_languages() {
    let _lock = lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _env = isolated(home.path());
    let mut config = Config::default();
    assert_eq!(asr_choice(&config).0, "groq");

    install_unreadable_pack(home.path());
    assert_eq!(
        asr_choice(&config),
        ("local-tiny".into(), "en-es-it-pt".into())
    );
    assert!(upload_available(&config));

    let voice = config.voice.get_or_insert_with(Default::default);
    voice.language = Some("fr".into());
    assert_eq!(asr_choice(&config), ("local-tiny".into(), "fr-de".into()));
    assert!(matches!(
        check_asr(&config, "local-tiny"),
        Err(DictateError::LocalPackMissing(language)) if language == "fr"
    ));

    config.voice.as_mut().unwrap().language = Some("ca".into());
    assert_eq!(asr_choice(&config).0, "local-tiny");
    let error = check_asr(&config, "local-tiny").unwrap_err();
    assert!(matches!(&error, DictateError::LocalLanguageUnavailable(language) if language == "ca"));
    assert_eq!(error.reason(), "missing_dependency");

    config.voice.as_mut().unwrap().asr = Some(AsrBackend::Groq);
    assert_eq!(asr_choice(&config).0, "groq");
}

#[tokio::test]
async fn an_unreadable_pack_fails_locally_without_a_request() {
    let _lock = lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _env = isolated(home.path());
    install_unreadable_pack(home.path());
    let server = wiremock::MockServer::start().await;
    let config: Config = toml::from_str(&format!(
        "provider = 'openai'\n[providers.openai]\napi_key = 'fixture-key'\nbase_url = '{}/v1'\n",
        server.uri()
    ))
    .unwrap();
    let error = transcribe_selected(&config, "local-tiny", &[0; 16_000], None)
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("codewhale voice setup"),
        "{error}"
    );
    assert!(server.received_requests().await.unwrap().is_empty());
    assert!(loaded().models.is_none());
}

#[test]
fn language_names_and_regions_map_to_pack_codes() {
    for (value, expected) in [
        ("pt-BR", "pt-br"),
        ("ES_419", "es-419"),
        ("zh-Hant", "zh-tw"),
        ("zh-Hans", "zh"),
    ] {
        assert_eq!(normalize_language(value).as_deref(), Some(expected));
    }
    assert_eq!(normalize_language(" auto "), None);
    assert_eq!(base_language("pt-br"), "pt");
}

#[test]
fn words_join_without_spaces_only_where_the_script_has_none() {
    let mut text = String::new();
    for (word, join) in [
        ("Run", false),
        ("tests.", false),
        ("你", false),
        ("好。", true),
        ("再", false),
    ] {
        append_word(&mut text, word, join);
    }
    assert_eq!(text, "Run tests. 你好。再");
    let mut text = String::new();
    append_word(&mut text, "안녕", false);
    append_word(&mut text, "세상", false);
    assert_eq!(text, "안녕 세상");
}

#[test]
fn a_panic_in_the_speech_engine_becomes_an_error() {
    let error = contained::<()>(|| panic!("fixture")).unwrap_err();
    assert!(error.to_string().contains("stopped unexpectedly"));
}
