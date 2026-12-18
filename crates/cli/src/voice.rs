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

pub(crate) fn run(store: &mut ConfigStore, profile: Option<&str>, args: VoiceArgs) -> Result<()> {
    let VoiceCommand::Setup {
        tts,
        asr,
        yes,
        print_only,
    } = args.command;
    let mut config = Config::load_with(
        Some(store.path().to_owned()),
        profile,
        ConfigEnvironmentPolicy::StructuralDiagnostic,
        &mut |_| Ok(()),
    )?;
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
        && tts != voice.tts
    {
        voice.tts = tts;
        voice.tts_model = None;
        voice.tts_voice = None;
    }
    if let Some(asr) = asr
        && asr != voice.asr
    {
        voice.asr = asr;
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
        assert_eq!(voice.tts, TtsBackend::Os);
        assert_eq!(voice.asr, AsrBackend::LocalWhisper);

        let path = directory.path().join("no-provider.toml");
        let original = "# provider is selected by the environment\n";
        std::fs::write(&path, original)?;
        let mut store = ConfigStore::load(Some(path.clone()))?;
        run(&mut store, None, parse("--yes")?)?;
        let raw = std::fs::read_to_string(path)?;
        assert!(raw.starts_with(original));
        let saved: toml::Table = toml::from_str(&raw)?;
        assert_eq!(saved.len(), 1);
        assert!(saved.contains_key("voice"));
        Ok(())
    }
}
