use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

use super::{CodewhaleClient, SpeechSynthesisRequest, SpeechSynthesisResponse};

pub(crate) const MODELS: &[&str] = &[
    "speech-2.8-hd",
    "speech-2.8-turbo",
    "speech-2.6-hd",
    "speech-2.6-turbo",
    "speech-02-hd",
    "speech-02-turbo",
    "speech-01-hd",
    "speech-01-turbo",
];
pub(crate) const FORMATS: &[&str] = &["mp3", "wav", "flac", "pcm"];
pub(crate) const DEFAULT_MODEL: &str = "speech-2.8-hd";
const DEFAULT_VOICE: &str = "English_expressive_narrator";

impl CodewhaleClient {
    pub(crate) fn uses_minimax_speech(&self) -> bool {
        self.api_provider == codewhale_config::ProviderKind::Minimax
            && self.wire_format == codewhale_config::provider::WireFormat::ChatCompletions
    }

    pub(super) async fn synthesize_minimax_speech(
        &self,
        request: SpeechSynthesisRequest,
    ) -> Result<SpeechSynthesisResponse> {
        let model = request.model.trim();
        let text = request.text.trim();
        ensure!(MODELS.contains(&model), "Unsupported MiniMax speech model");
        ensure!(
            !text.is_empty() && text.chars().count() < 10_000,
            "MiniMax speech requires 1 to 9,999 characters"
        );
        ensure!(
            request.instruction.is_none(),
            "MiniMax speech accepts spoken text and a voice ID"
        );
        let voice = request
            .voice
            .as_deref()
            .map(str::trim)
            .filter(|voice| !voice.is_empty())
            .unwrap_or(DEFAULT_VOICE);
        ensure!(
            !voice.starts_with("data:"),
            "MiniMax speech requires a voice ID"
        );
        let format = request.audio_format.trim().to_ascii_lowercase();
        let format = if format == "pcm16" { "pcm" } else { &format };
        ensure!(
            FORMATS.contains(&format),
            "Unsupported MiniMax speech format"
        );
        let response = self
            .http_client
            .post(super::api_url(&self.base_url, "t2a_v2"))
            .json(&json!({
                "model": model, "text": text, "stream": false, "output_format": "hex",
                "voice_setting": {"voice_id": voice}, "audio_setting": {"format": format}
            }))
            .send()
            .await?
            .error_for_status()?;
        let body = super::wire::read_bounded_response_bytes(response, 128 * 1024 * 1024).await?;
        let payload: Value = serde_json::from_slice(&body)?;
        let status = payload
            .pointer("/base_resp/status_code")
            .and_then(Value::as_i64)
            .context("MiniMax speech response is missing its status code")?;
        ensure!(status == 0, "MiniMax speech failed with status {status}");
        ensure!(
            payload.pointer("/data/status").and_then(Value::as_u64) == Some(2),
            "MiniMax speech response is incomplete"
        );
        let audio = payload
            .pointer("/data/audio")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .context("MiniMax speech response is missing audio")?;
        Ok(SpeechSynthesisResponse {
            model: model.to_owned(),
            audio_format: format.to_owned(),
            audio_bytes: hex::decode(audio).context("Invalid hexadecimal MiniMax speech audio")?,
            transcript: None,
            voice: Some(voice.to_owned()),
        })
    }
}
