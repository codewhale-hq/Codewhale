use std::io::{self, IsTerminal, Write};

use anyhow::{Context, Result, ensure};
use clap::{Args, Subcommand};
use codewhale_config::ConfigStore;
use codewhale_config::voice::{AsrBackend, TtsBackend};
use codewhale_engine::voice as voice_core;
use codewhale_engine::voice::packs;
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
        #[arg(long, value_parser = parse_backend::<AsrBackend>, help = "auto, local-tiny, deepseek, xiaomi-mimo, groq, or local-whisper")]
        asr: Option<AsrBackend>,
        #[arg(
            long,
            help = "Language you dictate in, such as en or es; auto uses the interface language"
        )]
        language: Option<String>,
        #[arg(
            long,
            conflicts_with = "print_only",
            help = "Save without prompting; with --asr local-tiny, also download its pack"
        )]
        yes: bool,
        #[arg(long, help = "Print the detected selections without saving")]
        print_only: bool,
    },
    #[command(about = "List the local speech recognition packs and which are installed.")]
    Packs,
    #[command(about = "Remove a downloaded speech recognition pack.")]
    Remove {
        #[arg(help = "Pack name, as listed by codewhale voice packs")]
        pack: String,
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
    match args.command {
        VoiceCommand::Setup {
            tts,
            asr,
            language,
            yes,
            print_only,
        } => setup(
            store,
            profile,
            SetupChoices {
                tts,
                asr,
                language,
                yes,
                print_only,
            },
        ),
        VoiceCommand::Packs => {
            list_packs();
            Ok(())
        }
        VoiceCommand::Remove { pack } => remove_pack(&pack),
    }
}

struct SetupChoices {
    tts: Option<TtsBackend>,
    asr: Option<AsrBackend>,
    language: Option<String>,
    yes: bool,
    print_only: bool,
}

fn setup(store: &mut ConfigStore, profile: Option<&str>, choices: SetupChoices) -> Result<()> {
    let SetupChoices {
        tts,
        asr,
        language,
        yes,
        print_only,
    } = choices;
    let mut config = load_setup_config(store, profile)?;
    let interactive =
        !yes && !print_only && io::stdin().is_terminal() && io::stdout().is_terminal();
    let can_save = !print_only && (yes || interactive);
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
    if let Some(language) = language {
        voice.language = voice_core::normalize_language(&language);
        if let Some(language) = &voice.language {
            ensure!(
                packs::pack_for_language(language).is_some(),
                "no speech pack covers {language}; codewhale voice packs lists the languages"
            );
        }
    }
    config.voice = Some(voice.clone());
    print_selection(&config);
    if can_save {
        ensure!(
            profile.is_none(),
            "voice setup saves the shared root [voice] table; run without a named profile to save it"
        );
    }
    if offer_local_pack(&config, asr, yes, interactive)? {
        print_selection(&config);
    }

    if !can_save {
        return Ok(());
    }
    if !yes
        && !confirm(&format!(
            "Save voice preferences to {}?",
            store.path().display()
        ))?
    {
        return Ok(());
    }
    store.save_voice_preferences(voice)?;
    println!("Saved voice preferences to {}", store.path().display());
    Ok(())
}

fn print_selection(config: &Config) {
    let (tts_kind, tts_model) = voice_core::tts_choice(config);
    let (asr_kind, asr_model) = voice_core::asr_choice(config);
    let tts_status = voice_core::check_tts(config).map_or_else(
        |error| format!("{}: {error}", error.reason()),
        |()| "ready".into(),
    );
    let asr_status = voice_core::check_asr(config, &asr_kind).map_or_else(
        |error| format!("{}: {error}", error.reason()),
        |()| "ready".into(),
    );
    println!("TTS: {tts_kind} ({tts_model}) — {tts_status}");
    println!("ASR: {asr_kind} ({asr_model}) — {asr_status}");
}

fn confirm(question: &str) -> Result<bool> {
    print!("{question} [y/N] ");
    io::stdout().flush()?;
    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    Ok(matches!(
        answer.trim().to_ascii_lowercase().as_str(),
        "y" | "yes"
    ))
}

#[derive(Debug, PartialEq, Eq)]
enum Consent {
    Given,
    Ask,
    Missing,
}

fn download_consent(asr: Option<AsrBackend>, yes: bool, interactive: bool) -> Consent {
    match asr {
        _ if interactive => Consent::Ask,
        Some(AsrBackend::LocalTiny) if yes => Consent::Given,
        _ => Consent::Missing,
    }
}

fn wants_local_pack(config: &Config) -> bool {
    match config
        .voice
        .as_ref()
        .map(codewhale_config::voice::VoiceConfig::selected_asr)
        .unwrap_or_default()
    {
        AsrBackend::LocalTiny => true,
        AsrBackend::Auto => voice_core::asr_choice(config).0 != "local-whisper",
        _ => false,
    }
}

fn offer_local_pack(
    config: &Config,
    asr: Option<AsrBackend>,
    yes: bool,
    interactive: bool,
) -> Result<bool> {
    let language = voice_core::dictation_language(config);
    let Some(pack) = packs::pack_for_language(&language) else {
        return Ok(false);
    };
    if !voice_core::LOCAL_SPEECH_SUPPORTED || !wants_local_pack(config) {
        return Ok(false);
    }
    let installed = packs::installed_pack_for(&language);
    let pack = installed.as_ref().map_or(pack, |installed| &installed.pack);
    if let Some(installed) = &installed {
        if voice_core::check_pack(installed).is_ok() {
            return Ok(false);
        }
        println!(
            "Speech pack {} is damaged or incomplete. Setup can download the missing or damaged files again.",
            installed.pack.name
        );
    }
    println!(
        "Local speech recognition for {language}: pack {} plus the Silero voice detector, {}{} from {} (revision {}). Recordings stay on this machine.",
        pack.name,
        if installed.is_some() { "at most " } else { "" },
        mebibytes(packs::download_bytes(pack)),
        packs::PACK_SOURCE,
        &packs::pack_revision()[..12],
    );
    if !pack.tested_locally() {
        println!("Codewhale checks this pack's size and SHA-256 but has not tested its accuracy.");
    }
    match download_consent(asr, yes, interactive) {
        Consent::Given => {}
        Consent::Ask if confirm("Download it now?")? => {}
        Consent::Ask => {
            println!("Nothing was downloaded.");
            return Ok(false);
        }
        Consent::Missing => {
            println!(
                "To download it: codewhale voice setup --asr local-tiny --language {language} --yes"
            );
            return Ok(false);
        }
    }
    let terminal = io::stderr().is_terminal();
    let mut shown = None;
    let result = packs::install_pack(config, pack, &mut |done, total| {
        let percent = done * 100 / total.max(1);
        if terminal && shown != Some(percent) {
            shown = Some(percent);
            eprint!("\rDownloading {percent}% of {}", mebibytes(total));
        }
    });
    if shown.is_some() {
        eprintln!();
    }
    let installed = result?;
    println!("Installed {}", installed.path.display());
    Ok(true)
}

fn mebibytes(bytes: u64) -> String {
    format!("{:.1} MiB", bytes as f64 / f64::from(1 << 20))
}

fn list_packs() {
    let installed = packs::installed_packs();
    for pack in packs::all_packs() {
        let state = match installed.iter().find(|entry| entry.pack.name == pack.name) {
            Some(entry) if voice_core::check_pack(entry).is_ok() => "installed",
            Some(_) if voice_core::LOCAL_SPEECH_SUPPORTED => "damaged",
            _ => "",
        };
        println!(
            "{:<20} {:>9}  {state}",
            pack.name,
            mebibytes(pack.file.bytes)
        );
    }
    if let Some(entry) = installed.first()
        && let Some(directory) = entry.path.parent()
    {
        println!("Installed in {}", directory.display());
    }
}

fn remove_pack(name: &str) -> Result<()> {
    let pack = packs::pack_named(name).with_context(|| {
        format!("there is no speech pack named {name}; run codewhale voice packs to list them")
    })?;
    if packs::remove_pack(pack)? {
        println!("Removed speech pack {name}");
    } else {
        println!("Speech pack {name} is not installed");
    }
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
                language: None,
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
    fn a_pack_download_needs_an_answer_or_an_explicit_asr_choice() {
        let tiny = Some(AsrBackend::LocalTiny);
        for asr in [None, tiny, Some(AsrBackend::Auto)] {
            assert_eq!(download_consent(asr, false, true), Consent::Ask);
            assert_eq!(download_consent(asr, false, false), Consent::Missing);
        }
        assert_eq!(download_consent(tiny, true, false), Consent::Given);
        for asr in [None, Some(AsrBackend::Auto)] {
            assert_eq!(download_consent(asr, true, false), Consent::Missing);
        }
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
