use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use unicode_width::UnicodeWidthChar;

use super::wire::{ERROR_BODY_MAX_BYTES, bounded_error_text, read_bounded_response_bytes};
use super::{CodewhaleClient, SpeechSynthesisRequest, SpeechSynthesisResponse};
use crate::llm_client::sanitize_http_error_body;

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
const RESPONSE_MAX_BYTES: usize = 128 * 1024 * 1024;
const DEFAULT_SAMPLE_RATE: f64 = 32_000.0;
const PCM_BYTES_PER_SAMPLE: f64 = 2.0;
const DEFAULT_MP3_BITS_PER_SECOND: f64 = 128_000.0;
const HEX_DIGITS_PER_BYTE: f64 = 2.0;
const SLOWEST_SPOKEN_TEXT_UNITS_PER_SECOND: f64 = 10.0;
const WIDE_CHARACTER_UNITS: usize = 3;

fn response_bytes_per_audio_second(format: &str) -> f64 {
    let audio_bytes = if format == "mp3" {
        DEFAULT_MP3_BITS_PER_SECOND / 8.0
    } else {
        DEFAULT_SAMPLE_RATE * PCM_BYTES_PER_SAMPLE
    };
    audio_bytes * HEX_DIGITS_PER_BYTE
}

fn spoken_units(text: &str) -> usize {
    text.chars()
        .map(|c| {
            if c.width().unwrap_or(0) >= 2 {
                WIDE_CHARACTER_UNITS
            } else {
                1
            }
        })
        .sum()
}

fn longest_audio_seconds(text: &str) -> f64 {
    let mut pause_seconds = 0.0;
    let mut spoken = 0;
    let mut rest = text;
    while let Some(start) = rest.find("<#") {
        spoken += spoken_units(&rest[..start]);
        rest = &rest[start + 2..];
        if let Some((pause, after)) = rest.split_once("#>")
            && let Ok(pause) = pause.trim().parse::<f64>()
        {
            pause_seconds += pause.max(0.0);
            rest = after;
        } else {
            spoken += 2;
        }
    }
    pause_seconds + (spoken + spoken_units(rest)) as f64 / SLOWEST_SPOKEN_TEXT_UNITS_PER_SECOND
}

fn fits_response_limit(text: &str, format: &str) -> bool {
    longest_audio_seconds(text) * response_bytes_per_audio_second(format)
        <= RESPONSE_MAX_BYTES as f64
}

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
        ensure!(
            fits_response_limit(text, format),
            "MiniMax {format} audio for this text could exceed the {} MiB response limit; shorten the text{}",
            RESPONSE_MAX_BYTES / (1024 * 1024),
            if format == "mp3" {
                ""
            } else {
                " or request mp3"
            }
        );
        let response = self
            .http_client
            .post(super::api_url(&self.base_url, "t2a_v2"))
            .json(&json!({
                "model": model, "text": text, "stream": false, "output_format": "hex",
                "voice_setting": {"voice_id": voice}, "audio_setting": {"format": format}
            }))
            .send()
            .await
            .map_err(|err| {
                anyhow::anyhow!("MiniMax speech request failed: {}", err.without_url())
            })?;
        let status = response.status();
        let provider = Some(self.api_provider.provider().display_name());
        if !status.is_success() {
            let body = bounded_error_text(response, ERROR_BODY_MAX_BYTES).await;
            anyhow::bail!(
                "MiniMax speech failed: HTTP {status}: {}",
                sanitize_http_error_body(provider, status.as_u16(), &body)
            );
        }
        let body = read_bounded_response_bytes(response, RESPONSE_MAX_BYTES).await?;
        let payload: Value =
            serde_json::from_slice(&body).context("MiniMax speech response is not JSON")?;
        let code = payload
            .pointer("/base_resp/status_code")
            .and_then(Value::as_i64)
            .context("MiniMax speech response is missing its status code")?;
        if code != 0 {
            let message = payload
                .pointer("/base_resp/status_msg")
                .and_then(Value::as_str)
                .map(|message| sanitize_http_error_body(provider, status.as_u16(), message))
                .filter(|message| !message.is_empty());
            match message {
                Some(message) => {
                    anyhow::bail!("MiniMax speech failed with status {code}: {message}")
                }
                None => anyhow::bail!("MiniMax speech failed with status {code}"),
            }
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{body_partial_json, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn minimax_client(base_url: &str) -> CodewhaleClient {
        let config: codewhale_runtime::config::Config = toml::from_str(&format!(
            "provider = 'minimax'\n[providers.minimax]\napi_key = 'test-key'\nbase_url = '{base_url}/v1'"
        ))
        .unwrap();
        CodewhaleClient::new(&config).unwrap()
    }

    fn request(text: &str, format: &str) -> SpeechSynthesisRequest {
        SpeechSynthesisRequest {
            model: DEFAULT_MODEL.to_owned(),
            text: text.to_owned(),
            instruction: None,
            audio_format: format.to_owned(),
            voice: None,
        }
    }

    #[tokio::test]
    async fn minimax_speech_errors_keep_provider_detail_without_the_url() {
        let _home = crate::test_support::SealedHome::new();
        let server = MockServer::start().await;
        let reply = |text: &str, response: ResponseTemplate| {
            Mock::given(method("POST"))
                .and(path("/v1/t2a_v2"))
                .and(body_partial_json(serde_json::json!({"text": text})))
                .respond_with(response)
                .expect(1)
        };
        reply(
            "unauthorized",
            ResponseTemplate::new(401).set_body_json(serde_json::json!({
                "base_resp": {"status_code": 1004, "status_msg": "login fail: Please carry the API secret key"}
            })),
        )
        .mount(&server)
        .await;
        reply(
            "unknown voice",
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "base_resp": {"status_code": 2054, "status_msg": "voice id not exist"}
            })),
        )
        .mount(&server)
        .await;
        reply(
            "gateway page",
            ResponseTemplate::new(200).set_body_string("<html>upstream unavailable</html>"),
        )
        .mount(&server)
        .await;
        let client = minimax_client(&server.uri());
        let host = server.uri().trim_start_matches("http://").to_owned();

        let error = client
            .synthesize_speech(request("unauthorized", "wav"))
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("HTTP 401"), "{error}");
        assert!(error.contains("login fail"), "{error}");
        assert!(!error.contains(&host), "{error}");

        let error = client
            .synthesize_speech(request("unknown voice", "mp3"))
            .await
            .unwrap_err()
            .to_string();
        assert_eq!(
            error,
            "MiniMax speech failed with status 2054: voice id not exist"
        );

        let error = format!(
            "{:#}",
            client
                .synthesize_speech(request("gateway page", "mp3"))
                .await
                .unwrap_err()
        );
        assert!(
            error.contains("MiniMax speech response is not JSON"),
            "{error}"
        );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let closed = listener.local_addr().unwrap().to_string();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                drop(stream);
            }
        });
        let error = minimax_client(&format!("http://{closed}"))
            .synthesize_speech(request("hello", "mp3"))
            .await
            .unwrap_err()
            .to_string();
        assert!(
            error.starts_with("MiniMax speech request failed"),
            "{error}"
        );
        assert!(!error.contains(&closed), "{error}");
    }

    #[tokio::test]
    async fn minimax_speech_refuses_audio_that_could_exceed_the_response_cap_before_sending() {
        assert!(fits_response_limit(&"a".repeat(9_999), "wav"));
        assert!(fits_response_limit(&"\u{8a9e}".repeat(9_999), "mp3"));
        assert!(!fits_response_limit(&"\u{8a9e}".repeat(3_600), "wav"));
        assert!(fits_response_limit(&"\u{0436}".repeat(9_000), "wav"));
        assert!(fits_response_limit(&"\u{0915}".repeat(9_000), "wav"));
        assert!(!fits_response_limit(&"\u{0436}".repeat(10_500), "wav"));
        assert!(fits_response_limit("Hello <#0.5#> world", "wav"));
        assert!(!fits_response_limit(&"<#99.99#>".repeat(11), "wav"));
        assert!(fits_response_limit(&"<#99.99#>".repeat(11), "mp3"));
        assert!(!fits_response_limit("<#inf#>", "mp3"));

        let _home = crate::test_support::SealedHome::new();
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/t2a_v2"))
            .and(body_partial_json(
                serde_json::json!({"audio_setting": {"format": "mp3"}}),
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "base_resp": {"status_code": 0}, "data": {"status": 2, "audio": "fffb"}
            })))
            .expect(1)
            .mount(&server)
            .await;
        let client = minimax_client(&server.uri());
        let long_chinese = "\u{8a9e}".repeat(3_600);
        for format in ["wav", "pcm", "flac"] {
            let error = client
                .synthesize_speech(request(&long_chinese, format))
                .await
                .unwrap_err()
                .to_string();
            assert!(
                error.contains("could exceed the 128 MiB response limit")
                    && error.ends_with("or request mp3"),
                "{error}"
            );
        }
        let audio = client
            .synthesize_speech(request(&long_chinese, "mp3"))
            .await
            .unwrap();
        assert_eq!(audio.audio_bytes, [0xff, 0xfb]);
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
    }
}
