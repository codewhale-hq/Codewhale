//! Host-owned voice capture and builtin shortcut transport.

use crate::commands::CommandResult;
use crate::commands::groups::core::navigation::voice::VOICE_INFO;
use crate::tui::app::{App, StatusToast, StatusToastKind, StatusToastLevel};
use codewhale_engine::voice::{
    DictateError, prepare_capture, record_audio, split_send_suffix, transcribe_selected,
};
use codewhale_localization::{MessageId, tr};
use codewhale_runtime::config::Config;

pub fn voice(app: &mut App) -> CommandResult {
    super::core_navigation_host::dispatch(app, VOICE_INFO.name, None)
}

// --- Capture orchestration (UI event loop) ---------------------------------

/// What the UI should do with a finished capture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VoiceCaptureOutcome {
    /// Insert the transcribed text into the composer at the cursor.
    Insert(String),
    /// Submit this text as a message (auto-send).
    Send(String),
}

/// Status line while recording: the localized recording label, where the audio
/// goes, the latest interim transcript once one exists, and how to stop. The
/// capture is awaited on the UI loop, so no key can end it — `record_audio`
/// stops after a second of silence (or `MAX_RECORD_SECS`), and the cue says
/// exactly that.
fn recording_status(
    locale: codewhale_localization::Locale,
    destination: &str,
    interim: Option<&str>,
) -> String {
    let label = tr(locale, MessageId::VoiceRecording);
    let stop = tr(locale, MessageId::VoiceRecordingStopHint);
    match interim.map(str::trim).filter(|text| !text.is_empty()) {
        Some(text) => format!(
            "{label} \u{00b7} {destination} \u{2014} \u{201c}{text}\u{201d} \u{00b7} {stop}"
        ),
        None => format!("{label} \u{00b7} {destination} \u{00b7} {stop}"),
    }
}

fn recording_notice(locale: codewhale_localization::Locale, destination: &str) -> StatusToast {
    let label = tr(locale, MessageId::VoiceRecording);
    let mut notice = StatusToast::new(
        recording_status(locale, destination, None),
        StatusToastLevel::Info,
        Some(4_000),
    )
    .with_fallbacks(vec![
        format!("{label} \u{00b7} {destination}"),
        format!("\u{1f399} {destination}"),
    ]);
    notice.kind = StatusToastKind::VoiceCapture;
    notice
}

fn asr_destination(config: &Config, kind: &str) -> String {
    if kind == "provider"
        && let Ok(identity) = config.active_provider_identity()
    {
        return identity.key.as_str().to_string();
    }
    kind.to_string()
}

fn asr_refusal(error: &DictateError) -> MessageId {
    match error {
        DictateError::NoRecorder => MessageId::VoiceErrNoRecorder,
        DictateError::NoProviderAuth => MessageId::VoiceErrNoAuth,
        DictateError::InvalidInput(_) => MessageId::VoiceErrUnsupported,
        DictateError::MissingDependency(_) => MessageId::VoiceErrWhisperMissing,
        DictateError::LocalPackMissing(_) => MessageId::VoiceErrLocalPackMissing,
        DictateError::LocalPackDamaged { .. } => MessageId::VoiceErrLocalPackDamaged,
        DictateError::LocalProcessorUnsupported => MessageId::VoiceErrLocalProcessor,
        DictateError::LocalLanguageUnavailable(_) => MessageId::VoiceErrLocalLanguage,
        _ => MessageId::VoiceErrNetwork,
    }
}

fn refusal_message(locale: codewhale_localization::Locale, error: &DictateError) -> String {
    let message = tr(locale, asr_refusal(error));
    match error {
        DictateError::LocalPackMissing(language)
        | DictateError::LocalPackDamaged { language, .. }
        | DictateError::LocalLanguageUnavailable(language) => {
            message.replace("{language}", language)
        }
        _ => message.into_owned(),
    }
}

/// Perform a complete record + transcribe cycle.
///
/// Runs in the UI event loop (see [`crate::tui::app::AppAction::VoiceCapture`]) so provider
/// credentials come from the live [`Config`] rather than state cached on
/// [`App`]. Recording happens on a blocking thread; transcription uses the
/// shared async HTTP client. Every failure path returns a localized message
/// so callers can surface it as a status line.
pub async fn capture_and_transcribe(
    app: &mut App,
    config: &Config,
    mut paint: impl FnMut(&mut App),
) -> Result<VoiceCaptureOutcome, String> {
    let locale = app.ui_locale;

    let (asr_kind, _asr_model) = prepare_capture(config)
        .await
        .map_err(|error| refusal_message(locale, &error))?;
    let original_input = app.composer.input.clone();
    app.retire_progress_notice(StatusToastKind::VoiceCapture);
    app.push_status_toast_record(recording_notice(
        locale,
        &asr_destination(config, &asr_kind),
    ));
    paint(app);

    let (samples, _duration) = tokio::task::spawn_blocking(record_audio)
        .await
        .ok()
        .flatten()
        .ok_or_else(|| tr(locale, MessageId::VoiceErrTooShort).to_string())?;

    app.replace_progress_notice(
        StatusToastKind::VoiceCapture,
        tr(locale, MessageId::VoiceProcessing).to_string(),
    );
    paint(app);

    let text = transcribe_selected(
        config,
        &asr_kind,
        &samples,
        app.voice_control_enabled.then_some(original_input.as_str()),
    )
    .await
    .map_err(|error| match error {
        DictateError::MissingDependency(_)
        | DictateError::LocalPackMissing(_)
        | DictateError::LocalPackDamaged { .. }
        | DictateError::LocalProcessorUnsupported
        | DictateError::LocalLanguageUnavailable(_) => refusal_message(locale, &error),
        _ => format!("{}: {error}", tr(locale, MessageId::VoiceErrNetwork)),
    })?;

    let clean = text.trim();
    if app.voice_send_enabled {
        let (remainder, wants_send) = split_send_suffix(clean);
        if wants_send {
            // A bare "send it" submits whatever is already in the composer.
            let outgoing = if remainder.is_empty() {
                let existing = app.composer.input.trim().to_string();
                if !existing.is_empty() {
                    app.clear_input();
                }
                existing
            } else {
                remainder.to_string()
            };
            if outgoing.is_empty() {
                return Err(tr(locale, MessageId::VoiceErrEmptySend).to_string());
            }
            return Ok(VoiceCaptureOutcome::Send(outgoing));
        }
    }
    if clean.is_empty() {
        return Err(tr(locale, MessageId::VoiceErrEmptySend).to_string());
    }
    Ok(VoiceCaptureOutcome::Insert(clean.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use codewhale_engine::voice::check_asr;

    #[test]
    fn an_unsupported_recogniser_is_not_reported_as_a_missing_key() {
        let error = check_asr(&Config::default(), "unsupported").unwrap_err();
        assert_eq!(asr_refusal(&error), MessageId::VoiceErrUnsupported);
        assert_eq!(
            asr_refusal(&DictateError::MissingDependency("local whisper")),
            MessageId::VoiceErrWhisperMissing
        );
        assert_eq!(
            asr_refusal(&DictateError::NoProviderAuth),
            MessageId::VoiceErrNoAuth
        );
    }

    #[test]
    fn missing_local_recognition_names_the_setup_command_in_every_locale() {
        use codewhale_localization::Locale;

        for locale in Locale::shipped_complete() {
            let damaged = DictateError::LocalPackDamaged {
                pack: "fr-de",
                language: "fr".into(),
            };
            for error in [DictateError::LocalPackMissing("fr".into()), damaged] {
                let pack = refusal_message(*locale, &error);
                assert!(
                    pack.contains("`codewhale voice setup --asr local-tiny --language fr`"),
                    "{pack}"
                );
            }
            let processor = refusal_message(*locale, &DictateError::LocalProcessorUnsupported);
            assert!(processor.contains("[voice]"), "{processor}");
            let whisper = refusal_message(*locale, &DictateError::MissingDependency("whisper"));
            assert!(whisper.contains("--asr local-tiny"), "{whisper}");
            assert!(whisper.contains("CODEWHALE_WHISPER_MODEL"), "{whisper}");
            let language = refusal_message(
                *locale,
                &DictateError::LocalLanguageUnavailable("ca".into()),
            );
            assert!(
                language.contains("ca") && language.contains("[voice]") && !language.contains('{'),
                "{language}"
            );
        }
        assert_eq!(
            refusal_message(Locale::En, &DictateError::NoProviderAuth),
            tr(Locale::En, MessageId::VoiceErrNoAuth)
        );
    }

    #[test]
    fn recording_status_is_localized_and_keeps_the_interim() {
        use codewhale_localization::Locale;

        for locale in [Locale::En, Locale::De, Locale::Ja] {
            let label = tr(locale, MessageId::VoiceRecording).to_string();
            let stop = tr(locale, MessageId::VoiceRecordingStopHint).to_string();
            let idle = format!("{label} \u{00b7} groq \u{00b7} {stop}");
            assert_eq!(recording_status(locale, "groq", None), idle);
            assert_eq!(recording_status(locale, "groq", Some("   ")), idle);

            let with_interim = recording_status(locale, "groq", Some(" hello there "));
            assert!(with_interim.starts_with(&label), "{with_interim}");
            assert!(with_interim.contains("groq"), "{with_interim}");
            assert!(with_interim.contains("\u{201c}hello there\u{201d}"));
            assert!(
                with_interim.ends_with(&stop),
                "the stop cue survives the interim: {with_interim}"
            );
            assert!(!with_interim.contains("\u{2325}V"), "no hardcoded key hint");
            if locale != Locale::En {
                assert!(!with_interim.contains("to finish"), "no English hint");
            }
        }
        assert_ne!(
            recording_status(Locale::En, "groq", None),
            recording_status(Locale::De, "groq", None)
        );
    }

    #[test]
    fn every_form_of_the_recording_notice_names_the_destination() {
        use codewhale_localization::Locale;

        let notice = recording_notice(Locale::En, "local-whisper");
        assert_eq!(notice.kind, StatusToastKind::VoiceCapture);
        for text in std::iter::once(&notice.text).chain(&notice.fallback_texts) {
            assert!(text.contains("local-whisper"), "{text}");
        }
        assert_eq!(notice.fallback_texts.len(), 2);
    }

    #[test]
    fn recording_destination_names_the_provider_behind_provider_asr() {
        let config: Config = toml::from_str("provider = 'openai'\n").unwrap();
        assert_eq!(asr_destination(&config, "provider"), "openai");
        for kind in [
            "local-tiny",
            "local-whisper",
            "groq",
            "deepseek",
            "xiaomi-mimo",
        ] {
            assert_eq!(asr_destination(&config, kind), kind);
        }
    }
}
