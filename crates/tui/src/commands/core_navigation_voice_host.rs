//! Host-owned voice capture and builtin shortcut transport.

use crate::commands::CommandResult;
use crate::commands::groups::core::navigation::voice::VOICE_INFO;
use crate::tui::app::{App, StatusToastKind};
use codewhale_engine::voice::{
    is_available, record_audio, resolve_asr_choice, split_send_suffix, transcribe_selected,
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

/// Status line while recording: the localized recording label, the latest
/// interim transcript once one exists, and how to stop. The capture is awaited
/// on the UI loop, so no key can end it — `record_audio` stops after a second
/// of silence (or `MAX_RECORD_SECS`), and the cue says exactly that.
fn recording_status(locale: codewhale_localization::Locale, interim: Option<&str>) -> String {
    let label = tr(locale, MessageId::VoiceRecording);
    let stop = tr(locale, MessageId::VoiceRecordingStopHint);
    match interim.map(str::trim).filter(|text| !text.is_empty()) {
        Some(text) => format!("{label} \u{2014} \u{201c}{text}\u{201d} \u{00b7} {stop}"),
        None => format!("{label} \u{00b7} {stop}"),
    }
}

fn asr_refusal(asr_kind: &str, config: &Config) -> Option<MessageId> {
    match asr_kind {
        "unsupported" => Some(MessageId::VoiceErrUnsupported),
        "provider" if config.active_route_api_key().is_err() => Some(MessageId::VoiceErrNoAuth),
        "deepseek"
            if codewhale_engine::deepseek_media::resolve_deepseek_config_auth(config).is_none() =>
        {
            Some(MessageId::VoiceErrNoAuth)
        }
        _ => None,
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
) -> Result<VoiceCaptureOutcome, String> {
    let locale = app.ui_locale;

    if !is_available() {
        return Err(tr(locale, MessageId::VoiceErrNoRecorder).to_string());
    }
    // C01-10: the credential check follows the ASR backend that will run,
    // not the chat provider. Local Whisper and Groq need no provider key, so
    // resolve it lazily — the same contract as `codewhale_engine::voice::dictate_once`
    // — and only refuse before recording when provider ASR is the backend.
    let (asr_kind, _asr_model) = resolve_asr_choice(config);
    if let Some(refusal) = asr_refusal(&asr_kind, config) {
        return Err(tr(locale, refusal).to_string());
    }
    let original_input = app.composer.input.clone();
    app.replace_progress_notice(
        StatusToastKind::VoiceCapture,
        recording_status(locale, None),
    );

    let (samples, _duration) = tokio::task::spawn_blocking(record_audio)
        .await
        .ok()
        .flatten()
        .ok_or_else(|| tr(locale, MessageId::VoiceErrTooShort).to_string())?;

    app.replace_progress_notice(
        StatusToastKind::VoiceCapture,
        tr(locale, MessageId::VoiceProcessing).to_string(),
    );

    let text = transcribe_selected(
        config,
        &asr_kind,
        &samples,
        app.voice_control_enabled.then_some(original_input.as_str()),
    )
    .await
    .map_err(|error| format!("{}: {error}", tr(locale, MessageId::VoiceErrNetwork)))?;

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

    #[test]
    fn an_unsupported_recogniser_is_not_reported_as_a_missing_key() {
        let config = Config::default();
        assert_eq!(
            asr_refusal("unsupported", &config),
            Some(MessageId::VoiceErrUnsupported)
        );
        assert_eq!(asr_refusal("local-whisper", &config), None);
        assert_eq!(asr_refusal("groq", &config), None);
    }

    #[test]
    fn recording_status_is_localized_and_keeps_the_interim() {
        use codewhale_localization::Locale;

        for locale in [Locale::En, Locale::De, Locale::Ja] {
            let label = tr(locale, MessageId::VoiceRecording).to_string();
            let stop = tr(locale, MessageId::VoiceRecordingStopHint).to_string();
            let idle = format!("{label} \u{00b7} {stop}");
            assert_eq!(recording_status(locale, None), idle);
            assert_eq!(recording_status(locale, Some("   ")), idle);

            let with_interim = recording_status(locale, Some(" hello there "));
            assert!(with_interim.starts_with(&label), "{with_interim}");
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
            recording_status(Locale::En, None),
            recording_status(Locale::De, None)
        );
    }
}
