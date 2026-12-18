use axum::Json;
use axum::extract::State;
use base64::Engine as _;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{ApiError, RuntimeApiState};
use codewhale_engine::voice as voice_core;
use voice_core::{DictateError, DictateMode, UPLOAD_AUDIO_MAX_BYTES};

static DICTATE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub(super) async fn voice_status(
    State(state): State<RuntimeApiState>,
) -> Result<Json<Value>, ApiError> {
    let config = state.config.read().clone();
    #[cfg(test)]
    let env_ticket = codewhale_engine::test_support::env_scope_ticket();
    tokio::task::spawn_blocking(move || {
        #[cfg(test)]
        let _membership = codewhale_engine::test_support::join_env_scope(env_ticket);
        voice_status_snapshot(&config)
    })
    .await
    .map(Json)
    .map_err(|_| ApiError::internal("voice capability check failed"))
}

fn voice_status_snapshot(config: &codewhale_runtime::config::Config) -> Value {
    let (asr_kind, asr_model) = voice_core::asr_choice(config);
    let (tts_kind, tts_model) = voice_core::tts_choice(config);
    let asr_error = voice_core::check_asr(config, &asr_kind).err();
    let tts_error = voice_core::check_tts(config).err();
    let recorder = voice_core::recorder_command();
    json!({
        "available": recorder.is_some(),
        "upload_available": asr_error.is_none(),
        "tts_available": tts_error.is_none(),
        "tts_stream_available": voice_core::deepseek_tts_stream_available(config),
        "recorder": recorder,
        "asr": { "kind": asr_kind, "model": asr_model,
            "reason": asr_error.as_ref().map(DictateError::reason),
            "message": asr_error.map(|error| error.to_string()) },
        "tts": { "kind": tts_kind, "model": tts_model,
            "reason": tts_error.as_ref().map(voice_core::VoiceTtsError::reason),
            "message": tts_error.map(|error| error.to_string()) },
        "modes": ["insert", "send", "control"],
        "send_phrases": voice_core::SEND_PHRASES,
        "max_record_seconds": voice_core::MAX_RECORD_SECS,
        "max_upload_bytes": UPLOAD_AUDIO_MAX_BYTES,
        "tts_voices": voice_core::tts_voices(config),
    })
}

fn dictate_failure(error: DictateError) -> Json<Value> {
    Json(json!({
        "ok": false,
        "reason": error.reason(),
        "message": error.to_string(),
    }))
}

fn dictate_success(outcome: voice_core::DictationOutcome) -> Json<Value> {
    Json(json!({
        "ok": true,
        "text": outcome.text,
        "send": outcome.send,
        "assisted": outcome.assisted,
        "asr": { "kind": outcome.asr_kind, "model": outcome.asr_model },
    }))
}

async fn dictate(state: &RuntimeApiState, mode: DictateMode) -> Result<Json<Value>, ApiError> {
    let config = state.config.read().clone();
    let _permit = DICTATE_LOCK.lock().await;
    match voice_core::dictate_once(&config, mode).await {
        Ok(outcome) => Ok(dictate_success(outcome)),
        Err(error) => Ok(dictate_failure(error)),
    }
}

pub(super) async fn voice_dictate(
    State(state): State<RuntimeApiState>,
) -> Result<Json<Value>, ApiError> {
    dictate(&state, DictateMode::Insert).await
}

pub(super) async fn voice_send(
    State(state): State<RuntimeApiState>,
) -> Result<Json<Value>, ApiError> {
    dictate(&state, DictateMode::Send).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct VoiceControlRequest {
    #[serde(default)]
    composer: String,
}

pub(super) async fn voice_control(
    State(state): State<RuntimeApiState>,
    body: Option<Json<VoiceControlRequest>>,
) -> Result<Json<Value>, ApiError> {
    let composer = body
        .map(|Json(request)| request.composer)
        .unwrap_or_default();
    dictate(&state, DictateMode::Control(composer)).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct VoiceTranscribeRequest {
    audio_base64: String,
    #[serde(default)]
    mime_type: Option<String>,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    composer: Option<String>,
    #[serde(default)]
    language: Option<String>,
}

pub(super) async fn voice_transcribe(
    State(state): State<RuntimeApiState>,
    Json(request): Json<VoiceTranscribeRequest>,
) -> Result<Json<Value>, ApiError> {
    let max_encoded_len = (UPLOAD_AUDIO_MAX_BYTES / 3 + 2) * 4 + 16;
    if request.audio_base64.len() > max_encoded_len {
        return Ok(dictate_failure(DictateError::InvalidInput(format!(
            "encoded audio exceeds maximum size for {UPLOAD_AUDIO_MAX_BYTES} byte upload"
        ))));
    }
    let Ok(audio_bytes) =
        base64::engine::general_purpose::STANDARD.decode(request.audio_base64.trim())
    else {
        return Ok(dictate_failure(DictateError::InvalidInput(
            "audio_base64 is not valid base64".to_string(),
        )));
    };
    let mode = match request.mode.as_deref().unwrap_or("insert").trim() {
        "" | "insert" => DictateMode::Insert,
        "send" => DictateMode::Send,
        "control" => DictateMode::Control(request.composer.unwrap_or_default()),
        other => {
            return Ok(dictate_failure(DictateError::InvalidInput(format!(
                "unsupported voice mode '{other}'"
            ))));
        }
    };
    let mime_type = request.mime_type.as_deref().unwrap_or("audio/wav");
    let config = state.config.read().clone();
    match voice_core::transcribe_uploaded_audio(
        &config,
        &audio_bytes,
        mime_type,
        mode,
        request.language.as_deref(),
    )
    .await
    {
        Ok(outcome) => Ok(dictate_success(outcome)),
        Err(error) => Ok(dictate_failure(error)),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct VoiceTtsRequest {
    text: String,
    #[serde(default)]
    voice: Option<String>,
    #[serde(default)]
    voice_id: Option<String>,
    #[serde(default)]
    format: Option<String>,
    #[serde(default)]
    filter_markdown: Option<bool>,
}

fn tts_failure(reason: &str, message: impl Into<String>) -> Json<Value> {
    Json(json!({
        "ok": false,
        "reason": reason,
        "message": message.into(),
    }))
}

pub(super) async fn voice_tts(
    State(state): State<RuntimeApiState>,
    Json(request): Json<VoiceTtsRequest>,
) -> Result<Json<Value>, ApiError> {
    let voice = request.voice.as_deref().or(request.voice_id.as_deref());
    let filter_markdown = request.filter_markdown.unwrap_or(true);
    let config = state.config.read().clone();
    match voice_core::synthesize_voice_tts_with_options(
        &config,
        &request.text,
        voice,
        request.format.as_deref(),
        filter_markdown,
    )
    .await
    {
        Ok(outcome) => Ok(Json(json!({
            "ok": true,
            "mime_type": outcome.content_type,
            "audio_base64": base64::engine::general_purpose::STANDARD.encode(&outcome.audio_bytes),
            "voice_id": outcome.voice,
            "provider": outcome.provider,
            "model": outcome.model,
            "format": outcome.format,
        }))),
        Err(err) => Ok(tts_failure(err.reason(), err.to_string())),
    }
}

pub(super) async fn voice_tts_stream(
    State(state): State<RuntimeApiState>,
    Json(request): Json<VoiceTtsRequest>,
) -> impl axum::response::IntoResponse {
    use axum::response::sse::{Event, Sse};
    use futures_util::StreamExt;
    use std::convert::Infallible;

    let config = state.config.read().clone();
    let events = async_stream::stream! {
        let voice = request.voice.as_deref().or(request.voice_id.as_deref());
        if request.format.as_deref().is_some_and(|f| f != "pcm") {
            yield Ok::<_, Infallible>(Event::default().event("speech.error").data("{}"));
            return;
        }
        let Ok(mut stream) = voice_core::stream_deepseek_tts_pcm(
            &config, &request.text, voice, request.filter_markdown.unwrap_or(true),
        ).await else {
            yield Ok(Event::default().event("speech.error").data("{}"));
            return;
        };
        while let Some(chunk) = stream.next().await {
            let Ok(bytes) = chunk else {
                yield Ok(Event::default().event("speech.error").data("{}"));
                return;
            };
            for frame in bytes.chunks(24 * 1024) {
                let pcm = base64::engine::general_purpose::STANDARD.encode(frame);
                yield Ok(Event::default().event("speech.pcm").data(json!({"pcm":pcm}).to_string()));
            }
        }
        yield Ok(Event::default().event("speech.done").data("{}"));
    };
    (
        [(axum::http::header::CACHE_CONTROL, "no-store")],
        Sse::new(events),
    )
}
