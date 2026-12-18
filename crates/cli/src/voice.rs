use std::io::{self, IsTerminal, Write};

use anyhow::{Result, ensure};
use clap::{Args, Subcommand};
use codewhale_config::ConfigStore;
use codewhale_config::voice::{AsrBackend, TtsBackend};
use codewhale_engine::voice as voice_core;
use codewhale_runtime::config::{Config, ConfigEnvironmentPolicy, PreferenceConfigSource};
use serde::de::DeserializeOwned;
use serde::de::value::{Error, StrDeserializer};

#[derive(Debug, Args)]
pub(crate) struct VoiceArgs {
    #[command(subcommand)]
    command: VoiceCommand,
}

#[derive(Debug, Subcommand)]
enum VoiceCommand {
    #[command(about = "Detect voice backends and save nonsecret preferences.")]
    Setup {
        #[arg(long, value_parser = parse_backend::<TtsBackend>, help = "auto, deepseek, xiaomi-mimo, or os")]
        tts: Option<TtsBackend>,
        #[arg(long, value_parser = parse_backend::<AsrBackend>, help = "auto, deepseek, xiaomi-mimo, groq, or local-whisper")]
        asr: Option<AsrBackend>,
        #[arg(long, conflicts_with = "print_only", help = "Save without prompting")]
        yes: bool,
        #[arg(long, help = "Print the detected selections without saving")]
        print_only: bool,
    },
}

fn parse_backend<T: DeserializeOwned>(value: &str) -> std::result::Result<T, Error> {
    T::deserialize(StrDeserializer::new(value))
}

pub(crate) fn run_for_cli(
    store: &mut ConfigStore,
    cli: &crate::Cli,
    overrides: &codewhale_config::CliRuntimeOverrides,
    profile: Option<&str>,
    args: VoiceArgs,
) -> Result<()> {
    bridge_per_run_overrides(store, cli, overrides);
    run(store, profile, args)
}

fn bridge_per_run_overrides(
    store: &ConfigStore,
    cli: &crate::Cli,
    overrides: &codewhale_config::CliRuntimeOverrides,
) {
    let resolved = crate::resolve_runtime_for_diagnostic_dispatch(store, overrides);
    crate::apply_tui_env(cli, &resolved, &[]);
}

pub(crate) fn run(store: &mut ConfigStore, profile: Option<&str>, args: VoiceArgs) -> Result<()> {
    let VoiceCommand::Setup {
        tts,
        asr,
        yes,
        print_only,
    } = args.command;
    let mut config = load_setup_config(store, profile)?;
    let can_save =
        !print_only && (yes || (io::stdin().is_terminal() && io::stdout().is_terminal()));
    if can_save {
        ensure!(
            !matches!(
                config.preference_sources.get("voice"),
                Some(PreferenceConfigSource::Managed(_))
            ),
            "voice setup cannot save: [voice] is set by managed configuration"
        );
    }
    let mut voice = config.voice.clone().unwrap_or_default();
    if let Some(tts) = tts
        && tts != voice.selected_tts()
    {
        voice.tts = Some(tts);
        voice.tts_model = None;
        voice.tts_voice = None;
    }
    if let Some(asr) = asr
        && asr != voice.selected_asr()
    {
        voice.asr = Some(asr);
        voice.asr_model = None;
    }
    config.voice = Some(voice.clone());
    let (tts_kind, tts_model) = voice_core::tts_choice(&config);
    let (asr_kind, asr_model) = voice_core::asr_choice(&config);
    let tts_status = voice_core::check_tts(&config).map_or_else(
        |error| format!("{}: {error}", error.reason()),
        |()| "ready".into(),
    );
    let asr_status = voice_core::check_asr(&config, &asr_kind).map_or_else(
        |error| format!("{}: {error}", error.reason()),
        |()| "ready".into(),
    );
    println!("TTS: {tts_kind} ({tts_model}) — {tts_status}");
    println!("ASR: {asr_kind} ({asr_model}) — {asr_status}");

    if !can_save {
        return Ok(());
    }
    ensure!(
        profile.is_none(),
        "voice setup saves the shared root [voice] table; run without a named profile to save it"
    );
    if !yes {
        print!(
            "Save voice preferences to {}? [y/N] ",
            store.path().display()
        );
        io::stdout().flush()?;
        let mut answer = String::new();
        io::stdin().read_line(&mut answer)?;
        if !matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
            return Ok(());
        }
    }
    store.save_voice_preferences(voice)?;
    println!("Saved voice preferences to {}", store.path().display());
    Ok(())
}

fn load_setup_config(store: &ConfigStore, profile: Option<&str>) -> Result<Config> {
    Config::load_with(
        Some(store.path().to_owned()),
        profile,
        ConfigEnvironmentPolicy::Runtime,
        &mut |_| Ok(()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn voice_setup_does_not_save_over_managed_voice_preferences() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let managed = directory.path().join("managed.toml");
        let path = directory.path().join("config.toml");
        std::fs::write(&managed, "[voice]\ntts = 'os'\n")?;
        let original = format!("managed_config_path = {:?}\n", managed.to_str().unwrap());
        std::fs::write(&path, &original)?;
        let mut store = ConfigStore::load(Some(path.clone()))?;
        let args = VoiceArgs {
            command: VoiceCommand::Setup {
                tts: Some(TtsBackend::Deepseek),
                asr: None,
                yes: true,
                print_only: false,
            },
        };
        let error = run(&mut store, None, args).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("[voice] is set by managed configuration")
        );
        assert_eq!(std::fs::read_to_string(path)?, original);
        Ok(())
    }

    #[test]
    fn voice_setup_preview_does_not_write_and_save_keeps_existing_chat_config() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("config.toml");
        std::fs::write(&path, "provider = 'openai'\n")?;
        let mut store = ConfigStore::load(Some(path.clone()))?;
        let parse = |mode| -> Result<VoiceArgs> {
            let cli = crate::Cli::try_parse_from([
                "codewhale",
                "voice",
                "setup",
                "--tts",
                "os",
                "--asr",
                "local-whisper",
                mode,
            ])?;
            match cli.command {
                Some(crate::Commands::Voice(args)) => Ok(args),
                _ => anyhow::bail!("voice setup was not parsed"),
            }
        };
        run(&mut store, None, parse("--print-only")?)?;
        assert_eq!(std::fs::read_to_string(&path)?, "provider = 'openai'\n");
        run(&mut store, None, parse("--yes")?)?;
        let saved = ConfigStore::load(Some(path))?;
        assert_eq!(
            saved.config.provider,
            codewhale_config::ProviderKind::Openai
        );
        let voice = saved.config.voice.expect("persisted voice preferences");
        assert_eq!(voice.tts, Some(TtsBackend::Os));
        assert_eq!(voice.asr, Some(AsrBackend::LocalWhisper));

        let path = directory.path().join("no-provider.toml");
        let original = "# provider is selected by the environment\n";
        std::fs::write(&path, original)?;
        let mut store = ConfigStore::load(Some(path.clone()))?;
        run(&mut store, None, parse("--yes")?)?;
        let raw = std::fs::read_to_string(path)?;
        assert!(raw.contains(original));
        let saved: toml::Table = toml::from_str(&raw)?;
        assert_eq!(saved.len(), 1);
        assert!(saved.contains_key("voice"));
        Ok(())
    }

    #[test]
    fn voice_setup_checks_with_the_per_run_provider_key_without_saving_it() -> Result<()> {
        use crate::tests::{ScopedEnvVar, env_lock};
        let _lock = env_lock();
        let mut names = codewhale_config::ProviderKind::ALL
            .into_iter()
            .flat_map(crate::provider_env_vars)
            .copied()
            .collect::<Vec<_>>();
        names.extend([
            codewhale_config::CLI_API_KEY_ENV,
            codewhale_config::CLI_API_KEY_SOURCE_ENV,
            codewhale_config::LEGACY_CLI_API_KEY_SOURCE_ENV,
            "CODEWHALE_PROVIDER",
            "DEEPSEEK_PROVIDER",
            "CODEWHALE_MODEL",
            "CODEWHALE_BASE_URL",
            "CODEWHALE_TELEMETRY",
            "DEEPSEEK_TELEMETRY",
            codewhale_config::TELEMETRY_FLOOR_ENV,
        ]);
        names.sort_unstable();
        names.dedup();
        let _clean_env = names
            .into_iter()
            .map(ScopedEnvVar::remove)
            .collect::<Vec<_>>();
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("config.toml");
        std::fs::write(&path, "[voice]\ntts = 'xiaomi-mimo'\n")?;
        let store = ConfigStore::load(Some(path.clone()))?;
        let check = |store: &ConfigStore| -> Result<bool> {
            Ok(voice_core::check_tts(&load_setup_config(store, None)?).is_ok())
        };
        assert!(
            !check(&store)?,
            "without a key the MiMo selection is not ready"
        );

        let argv = [
            "codewhale",
            "--provider",
            "xiaomi-mimo",
            "--api-key",
            "per-run-mimo-key",
        ];
        let cli = crate::Cli::try_parse_from(argv)?;
        let overrides = codewhale_config::CliRuntimeOverrides {
            provider: Some(codewhale_config::ProviderKind::XiaomiMimo),
            api_key: Some("per-run-mimo-key".into()),
            ..Default::default()
        };
        bridge_per_run_overrides(&store, &cli, &overrides);

        assert!(
            check(&store)?,
            "the per-run key reaches the readiness check"
        );
        assert!(!std::fs::read_to_string(path)?.contains("per-run-mimo-key"));
        Ok(())
    }
}
