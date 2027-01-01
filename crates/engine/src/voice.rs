//! Voice capture and transcription core: recorder detection, WAV encoding,
//! ASR selection and dispatch, the send-suffix contract, and the headless
//! record→transcribe cycle.
//!
//! Shared by the TUI's `/voice` commands (`commands::voice`, which keeps the
//! slash commands and the composer-updating capture loop) and the runtime
//! API's `/v1/voice` routes (`runtime_api::voice`). No UI types live here.
//!
//! ## Recording
//!
//! Uses platform-specific command-line tools (sox, rec, arecord) to capture
//! 16kHz mono 16-bit PCM audio. Records until a silence gap is detected or
//! the maximum duration is reached (default 10 s).

mod pack_index;
pub mod packs;
mod tiny;

pub use tiny::{
    SUPPORTED as LOCAL_SPEECH_SUPPORTED, check_pack, dictation_language, normalize_language,
};

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;

use codewhale_config::ProviderKind;
use codewhale_config::voice::{AsrBackend, TtsBackend};
use codewhale_notify::audio::trusted_system_executable;
use codewhale_runtime::config::{Config, base_url_uses_local_host, explicit_cli_api_key_override};

/// Transcription model requested from the provider's chat-completions API.
const ASR_MODEL: &str = "mimo-v2.5-asr";
const MIMO_TTS_MODEL: &str = "mimo-v2.5-tts";
const GROQ_ASR_MODEL: &str = "whisper-large-v3-turbo";
pub const UPLOAD_AUDIO_MAX_BYTES: usize = crate::deepseek_media::DEEPSEEK_ASR_MAX_BYTES;
const SAMPLE_RATE: usize = 16_000;
const LOCAL_WHISPER_BINS: &[&str] = &["whisper-cli", "whisper.cpp", "whisper-cpp"];
const DETECT_ONLY_WHISPER_BINS: &[&str] = &["whisper", "faster-whisper"];
pub const LOCAL_ASR_DEPENDENCY: &str = "the whisper.cpp program or its model is missing: install whisper-cli and put the model at models/ggml-tiny.bin in the Codewhale home or set CODEWHALE_WHISPER_MODEL to its path, or run codewhale voice setup --asr local-tiny in a shell to download local speech recognition instead";
/// Model used for the AI-assisted voice-control pipeline.
const VOICE_CONTROL_MODEL: &str = "mimo-v2.5";

// --- Recorder detection ----------------------------------------------------

/// Platform-specific recorder definitions.
#[derive(Debug, Clone)]
struct Recorder {
    cmd: &'static str,
    /// CLI arguments for piping raw 16kHz mono S16_LE PCM to stdout.
    pipe_args: &'static [&'static str],
}

fn detect_recorder() -> Option<Recorder> {
    let probe = || {
        if std::env::var_os("CODEWHALE_DISABLE_VOICE").is_some() {
            return None;
        }
        let candidates: &[Recorder] = if cfg!(target_os = "macos") {
            &[
                Recorder {
                    cmd: "sox",
                    pipe_args: &["-d", "-r", "16000", "-c", "1", "-b", "16", "-t", "raw", "-"],
                },
                Recorder {
                    cmd: "rec",
                    pipe_args: &["-r", "16000", "-c", "1", "-b", "16", "-t", "raw", "-"],
                },
            ]
        } else if cfg!(target_os = "linux") {
            &[
                Recorder {
                    cmd: "arecord",
                    pipe_args: &["-f", "S16_LE", "-r", "16000", "-c", "1", "-t", "raw"],
                },
                Recorder {
                    cmd: "sox",
                    pipe_args: &["-d", "-r", "16000", "-c", "1", "-b", "16", "-t", "raw", "-"],
                },
            ]
        } else if cfg!(target_os = "windows") {
            &[Recorder {
                cmd: "sox",
                pipe_args: &["-d", "-r", "16000", "-c", "1", "-b", "16", "-t", "raw", "-"],
            }]
        } else {
            &[]
        };

        candidates
            .iter()
            .find(|r| {
                Command::new(r.cmd)
                    .arg("--version")
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .is_ok()
            })
            .cloned()
    };
    #[cfg(any(test, feature = "test-support"))]
    {
        crate::test_support::with_test_env_lock(probe)
    }
    #[cfg(not(any(test, feature = "test-support")))]
    {
        probe()
    }
}

/// Check whether voice recording is available on this system.
pub fn is_available() -> bool {
    detect_recorder().is_some()
}

// --- WAV encoding ----------------------------------------------------------

/// Encode raw 16kHz mono S16_LE PCM samples as a WAV buffer.
pub fn encode_wav(samples: &[i16]) -> Vec<u8> {
    encode_wav_with_rate(samples, 16000)
}

fn encode_wav_with_rate(samples: &[i16], sample_rate: u32) -> Vec<u8> {
    let data_size = (samples.len() * 2) as u32;
    let mut buf = Vec::with_capacity(44 + data_size as usize);

    // RIFF header
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&(36 + data_size).to_le_bytes());
    buf.extend_from_slice(b"WAVE");

    // fmt chunk
    buf.extend_from_slice(b"fmt ");
    buf.extend_from_slice(&16u32.to_le_bytes()); // chunk size
    buf.extend_from_slice(&1u16.to_le_bytes()); // PCM
    buf.extend_from_slice(&1u16.to_le_bytes()); // mono
    buf.extend_from_slice(&sample_rate.to_le_bytes());
    buf.extend_from_slice(&(sample_rate.saturating_mul(2)).to_le_bytes());
    buf.extend_from_slice(&2u16.to_le_bytes()); // block align
    buf.extend_from_slice(&16u16.to_le_bytes()); // bits per sample

    // data chunk
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_size.to_le_bytes());
    for &sample in samples {
        buf.extend_from_slice(&sample.to_le_bytes());
    }

    buf
}

// --- Recording -------------------------------------------------------------

/// Maximum recording duration in seconds before auto-stopping.
pub const MAX_RECORD_SECS: u64 = 10;
/// Minimum segment duration in seconds to consider as valid speech.
const MIN_SEGMENT_SECS: f64 = 0.3;

/// Record audio from the default microphone.
///
/// Returns raw 16kHz mono S16_LE PCM samples. Returns `None` if no recorder
/// is available, the recording failed, or no speech was detected.
pub fn record_audio() -> Option<(Vec<i16>, Duration)> {
    let recorder = detect_recorder()?;
    let start = std::time::Instant::now();

    let mut child = Command::new(recorder.cmd)
        .args(recorder.pipe_args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;

    let stdout = child.stdout.take()?;
    let mut reader = std::io::BufReader::new(stdout);
    let mut all_samples: Vec<i16> = Vec::with_capacity(16000 * MAX_RECORD_SECS as usize);

    // Read until timeout or silence
    let mut buf = [0u8; 320]; // 10ms of 16kHz S16_LE
    let max_duration = Duration::from_secs(MAX_RECORD_SECS);
    let mut silence_samples = 0u32;
    let mut had_speech = false;
    let speech_threshold: i16 = 500; // RMS-based speech detection threshold
    let silence_duration_samples = 16000u32; // 1 second of silence to stop

    loop {
        use std::io::Read;
        match reader.read_exact(&mut buf) {
            Ok(()) => {
                let chunk: Vec<i16> = buf
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .copied()
                    .map(i16::from_le_bytes)
                    .collect();

                // Simple RMS-based VAD
                let rms = (chunk.iter().map(|&s| (s as f64) * (s as f64)).sum::<f64>()
                    / chunk.len() as f64)
                    .sqrt();
                let is_speech = rms > speech_threshold as f64;

                if is_speech {
                    had_speech = true;
                    silence_samples = 0;
                } else if had_speech {
                    silence_samples += chunk.len() as u32;
                }

                if had_speech {
                    all_samples.extend_from_slice(&chunk);
                }

                if start.elapsed() > max_duration {
                    let _ = child.kill();
                    break;
                }
                if had_speech && silence_samples >= silence_duration_samples {
                    let _ = child.kill();
                    break;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(_) => {
                let _ = child.kill();
                break;
            }
        }
    }

    let _ = child.wait();
    let elapsed = start.elapsed();

    let min_samples = (MIN_SEGMENT_SECS * 16000.0) as usize;
    if all_samples.len() < min_samples {
        return None;
    }

    Some((all_samples, elapsed))
}

// --- Auto-send suffix ------------------------------------------------------

/// Trailing phrases that mean "submit this" — the human-readable form of
/// `SEND_SUFFIX_RE`; keep in sync with the regex when either changes.
pub const SEND_PHRASES: &[&str] = &["send it", "发送", "發送"];

/// Matches an explicit send instruction at the end of transcribed text:
/// "send it" (any spacing/case) or 发送/發送, with trailing punctuation.
static SEND_SUFFIX_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[\s,，.。!！?？]+)(?:send\s*it|发送|發送)[\s.。!！?？]*$").unwrap()
});

/// Split a transcript into the message remainder and whether it ended with an
/// explicit send instruction. `"ship the fix, send it"` → `("ship the fix", true)`.
pub fn split_send_suffix(text: &str) -> (&str, bool) {
    match SEND_SUFFIX_RE.find(text) {
        Some(found) => (text[..found.start()].trim(), true),
        None => (text.trim(), false),
    }
}

// --- Transcription ---------------------------------------------------------

fn base64_encode(data: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(data)
}

fn chat_completions_url(base_url: &str) -> String {
    format!("{}/chat/completions", base_url.trim_end_matches('/'))
}

fn deepseek_endpoint(url: &str) -> bool {
    reqwest::Url::parse(url).ok().is_some_and(|url| {
        url.host_str().is_some_and(|host| {
            host.trim_end_matches('.')
                .eq_ignore_ascii_case("api.deepseek.com")
        })
    })
}

async fn post_chat_completions(
    api_key: &str,
    base_url: &str,
    mut body: serde_json::Value,
    openrouter_vendor: Option<&str>,
) -> Result<serde_json::Value, String> {
    if deepseek_endpoint(base_url) {
        return Err("DeepSeek accepts audio only through whole-file ASR".into());
    }
    crate::client::apply_openrouter_vendor(&mut body, openrouter_vendor);
    let _inference = crate::client::acquire_remote_control_inference_participant().await;
    let client = codewhale_release::tls::reqwest_client();
    let request = client
        .post(chat_completions_url(base_url))
        .header("Content-Type", "application/json")
        .timeout(Duration::from_secs(30))
        .json(&body);
    let request = if api_key.is_empty() {
        request
    } else {
        request.bearer_auth(api_key)
    };
    let resp = request
        .send()
        .await
        .map_err(|e| format!("request failed: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("API returned status {}", resp.status()));
    }

    resp.json()
        .await
        .map_err(|e| format!("failed to parse response: {e}"))
}

/// Send audio to the provider's API for plain transcription.
///
/// Uses the chat completions endpoint with `input_audio` content blocks.
pub async fn transcribe(
    api_key: &str,
    base_url: &str,
    audio_samples: &[i16],
    openrouter_vendor: Option<&str>,
) -> Result<String, String> {
    transcribe_with_model(
        api_key,
        base_url,
        audio_samples,
        ASR_MODEL,
        openrouter_vendor,
    )
    .await
}

async fn transcribe_with_model(
    api_key: &str,
    base_url: &str,
    audio_samples: &[i16],
    model: &str,
    openrouter_vendor: Option<&str>,
) -> Result<String, String> {
    let wav = encode_wav(audio_samples);
    let data_url = format!("data:audio/wav;base64,{}", base64_encode(&wav));

    let body = serde_json::json!({
        "model": model,
        "messages": [
            {
                "role": "user",
                "content": [
                    {
                        "type": "input_audio",
                        "input_audio": {
                            "data": data_url
                        }
                    }
                ]
            }
        ],
        "asr_options": {
            "language": "auto"
        }
    });

    let data = post_chat_completions(api_key, base_url, body, openrouter_vendor).await?;
    data["choices"][0]["message"]["content"]
        .as_str()
        .map(|s| s.trim().to_string())
        .ok_or_else(|| "no transcription in response".to_string())
}

/// Process audio through the voice-control pipeline: AI-assisted dictation
/// that sees the current composer text, mirroring MiMo Code's
/// `processVoiceControl`. Used when `/voice-control` is enabled.
pub async fn process_voice_control(
    api_key: &str,
    base_url: &str,
    audio_samples: &[i16],
    current_text: &str,
    openrouter_vendor: Option<&str>,
) -> Result<String, String> {
    let wav = encode_wav(audio_samples);
    let data_url = format!("data:audio/wav;base64,{}", base64_encode(&wav));

    let user_context = serde_json::json!({
        "current_text": current_text,
        "cursor": "end",
    });

    let body = serde_json::json!({
        "model": VOICE_CONTROL_MODEL,
        "messages": [
            {
                "role": "system",
                "content": "You are a voice input assistant. Transcribe the user's speech. Output JSON: {\"text\": \"transcribed text\"}."
            },
            {
                "role": "user",
                "content": [
                    { "type": "text", "text": user_context.to_string() },
                    { "type": "input_audio", "input_audio": { "data": data_url } }
                ]
            }
        ],
        "response_format": { "type": "json_object" }
    });

    let data = post_chat_completions(api_key, base_url, body, openrouter_vendor).await?;
    let content = data["choices"][0]["message"]["content"]
        .as_str()
        .ok_or_else(|| "no response content".to_string())?;

    let parsed: serde_json::Value = serde_json::from_str(content)
        .map_err(|e| format!("failed to parse voice control JSON: {e}"))?;

    parsed["text"]
        .as_str()
        .map(|s| s.to_string())
        .ok_or_else(|| "no text field in voice control response".to_string())
}

fn local_whisper(config: &Config) -> Option<(PathBuf, PathBuf)> {
    let model = std::env::var_os("CODEWHALE_WHISPER_MODEL")
        .map(PathBuf::from)
        .or_else(|| {
            let voice = config.voice.as_ref()?;
            if !matches!(
                voice.selected_asr(),
                AsrBackend::Auto | AsrBackend::LocalWhisper
            ) {
                return None;
            }
            voice
                .asr_model
                .as_deref()
                .filter(|model| !model.trim().is_empty() && *model != "auto")
                .map(PathBuf::from)
        })
        .or_else(|| {
            Some(
                codewhale_paths::codewhale_home()
                    .ok()
                    .flatten()?
                    .join("models/ggml-tiny.bin"),
            )
        })?;
    if !model.is_absolute() || !model.is_file() {
        return None;
    }
    LOCAL_WHISPER_BINS
        .iter()
        .find_map(|bin| trusted_system_executable(bin).ok())
        .map(|bin| (bin, model))
}

fn whisper_on_path() -> bool {
    std::env::var_os("PATH").is_some_and(|path| {
        std::env::split_paths(&path)
            .filter(|dir| dir.is_absolute())
            .any(|dir| {
                LOCAL_WHISPER_BINS
                    .iter()
                    .chain(DETECT_ONLY_WHISPER_BINS)
                    .any(|name| {
                        dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
                            .is_file()
                    })
            })
    })
}

/// Transcribe via local whisper.cpp (free, offline, cross-platform).
async fn transcribe_local_whisper(
    config: &Config,
    audio_samples: &[i16],
) -> Result<String, DictateError> {
    let config = config.clone();
    let wav = encode_wav(audio_samples);
    tokio::task::spawn_blocking(move || {
        let (bin, model) =
            local_whisper(&config).ok_or(DictateError::MissingDependency(LOCAL_ASR_DEPENDENCY))?;
        transcribe_local_whisper_blocking(&bin, &model, &wav).map_err(DictateError::Transcription)
    })
    .await
    .map_err(|e| DictateError::Transcription(e.to_string()))?
}

fn transcribe_local_whisper_blocking(
    bin: &std::path::Path,
    model: &std::path::Path,
    wav: &[u8],
) -> Result<String, String> {
    let dir = private_voice_tempdir().map_err(|e| e.to_string())?;
    let audio = dir.path().join("recording.wav");
    let transcript = dir.path().join("transcript");
    std::fs::write(&audio, wav).map_err(|e| e.to_string())?;
    let status = Command::new(bin)
        .arg("--file")
        .arg(audio)
        .arg("--model")
        .arg(model)
        .args([
            "--language",
            "auto",
            "--no-prints",
            "--output-txt",
            "--output-file",
        ])
        .arg(&transcript)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| e.to_string())?;
    if !status.success() {
        return Err(format!("local whisper exited with {status}"));
    }
    std::fs::read_to_string(transcript.with_extension("txt"))
        .map(|text| text.trim().to_owned())
        .map_err(|e| e.to_string())
}

fn groq_key() -> Option<String> {
    std::env::var("GROQ_API_KEY")
        .ok()
        .filter(|value| !value.trim().is_empty())
}

async fn transcribe_groq(samples: &[i16], model: &str) -> Result<String, String> {
    let key = groq_key().ok_or("GROQ_API_KEY not set")?;
    let (content_type, body) = crate::deepseek_media::build_multipart_body(
        &[("model", model)],
        "file",
        "audio.wav",
        "audio/wav",
        &encode_wav(samples),
    );
    let response = crate::deepseek_media::standalone_http_client()?
        .post("https://api.groq.com/openai/v1/audio/transcriptions")
        .bearer_auth(key.trim())
        .header(reqwest::header::CONTENT_TYPE, content_type)
        .body(body)
        .send()
        .await
        .map_err(|err| err.without_url().to_string())?
        .error_for_status()
        .map_err(|err| err.without_url().to_string())?
        .json::<serde_json::Value>()
        .await
        .map_err(|err| err.without_url().to_string())?;
    response["text"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| "Groq ASR returned no transcript".into())
}

fn uses_deepseek(config: &Config) -> bool {
    config.active_provider_identity().is_ok_and(|identity| {
        matches!(
            identity.provider,
            codewhale_config::ProviderKind::Deepseek
                | codewhale_config::ProviderKind::DeepseekAnthropic
        )
    })
}

fn voice_provider(config: &Config, provider: ProviderKind) -> Option<Cow<'_, Config>> {
    let active = config.active_provider_identity().ok()?.provider;
    if active == provider || (provider == ProviderKind::Deepseek && uses_deepseek(config)) {
        return Some(Cow::Borrowed(config));
    }
    if explicit_cli_api_key_override().is_some() {
        return None;
    }
    let mut scoped = config.clone();
    scoped.provider = Some(provider.as_str().into());
    let identity = scoped.active_provider_identity().ok()?;
    if scoped.provider_uses_custom_endpoint(&identity) {
        return None;
    }
    Some(Cow::Owned(scoped))
}

fn has_voice_key(config: &Config) -> bool {
    config
        .active_route_api_key_read_only()
        .is_ok_and(|key| !key.trim().is_empty())
}

fn configured_asr_model(config: &Config, kind: &str, default: &str) -> String {
    config
        .voice
        .as_ref()
        .and_then(|voice| {
            let model = voice.asr_model.as_deref()?.trim();
            let local_model = matches!(
                voice.selected_asr(),
                AsrBackend::LocalWhisper | AsrBackend::LocalTiny
            ) || (voice.selected_asr() == AsrBackend::Auto
                && Path::new(model).is_absolute()
                && (kind != "provider" || Path::new(model).is_file()));
            (!local_model && !model.is_empty() && model != "auto").then_some(model)
        })
        .unwrap_or(default)
        .into()
}

fn allows_chat_audio(config: &Config) -> bool {
    config.active_provider_identity().is_ok()
        && !uses_deepseek(config)
        && !deepseek_endpoint(&config.active_route_base_url())
}

fn local_or_custom_route(config: &Config) -> bool {
    config.active_provider_identity().is_ok_and(|identity| {
        config.provider_uses_custom_endpoint(&identity)
            || base_url_uses_local_host(&config.active_route_base_url())
    })
}

pub fn resolve_asr_choice(config: &Config) -> (String, String) {
    let read = || {
        let explicit = std::env::var("CODEWHALE_ASR_MODEL").ok().filter(|value| {
            let value = value.trim();
            !value.is_empty() && !value.eq_ignore_ascii_case("auto")
        });
        let (kind, model) = if let Some(value) = explicit {
            match explicit_asr_choice(&value) {
                Some(("provider", _)) if !allows_chat_audio(config) => ("unsupported", ""),
                Some(choice) => choice,
                None => ("unsupported", ""),
            }
        } else {
            match config
                .voice
                .as_ref()
                .map(codewhale_config::voice::VoiceConfig::selected_asr)
                .unwrap_or_default()
            {
                AsrBackend::Deepseek => ("deepseek", crate::deepseek_media::DEEPSEEK_ASR_MODEL),
                AsrBackend::XiaomiMimo => ("xiaomi-mimo", ASR_MODEL),
                AsrBackend::Groq => ("groq", GROQ_ASR_MODEL),
                AsrBackend::LocalTiny => ("local-tiny", ""),
                AsrBackend::LocalWhisper => ("local-whisper", "ggml-tiny.bin"),
                AsrBackend::Auto if tiny::installed(config).is_some() => ("local-tiny", ""),
                AsrBackend::Auto if local_whisper(config).is_some() => {
                    ("local-whisper", "ggml-tiny.bin")
                }
                AsrBackend::Auto if whisper_on_path() || !packs::installed_packs().is_empty() => {
                    ("local-tiny", "")
                }
                AsrBackend::Auto if groq_key().is_some() => ("groq", GROQ_ASR_MODEL),
                AsrBackend::Auto if local_or_custom_route(config) => {
                    if allows_chat_audio(config) {
                        ("provider", ASR_MODEL)
                    } else {
                        ("deepseek", crate::deepseek_media::DEEPSEEK_ASR_MODEL)
                    }
                }
                AsrBackend::Auto if active_mimo_tts_ready(config) => ("xiaomi-mimo", ASR_MODEL),
                AsrBackend::Auto
                    if voice_provider(config, ProviderKind::Deepseek)
                        .is_some_and(|route| has_voice_key(&route)) =>
                {
                    ("deepseek", crate::deepseek_media::DEEPSEEK_ASR_MODEL)
                }
                AsrBackend::Auto
                    if voice_provider(config, ProviderKind::XiaomiMimo)
                        .is_some_and(|route| has_voice_key(&route)) =>
                {
                    ("xiaomi-mimo", ASR_MODEL)
                }
                AsrBackend::Auto => ("local-tiny", ""),
            }
        };
        let model = match kind {
            "provider" | "xiaomi-mimo" | "groq" => configured_asr_model(config, kind, model),
            "local-tiny" => local_tiny_model(config),
            "local-whisper" => local_whisper(config)
                .and_then(|(_, path)| Some(path.file_name()?.to_string_lossy().into_owned()))
                .unwrap_or_else(|| model.into()),
            _ => model.into(),
        };
        (kind.into(), model)
    };
    #[cfg(any(test, feature = "test-support"))]
    {
        crate::test_support::with_test_env_lock(read)
    }
    #[cfg(not(any(test, feature = "test-support")))]
    {
        read()
    }
}

fn local_tiny_model(config: &Config) -> String {
    tiny::installed(config).map_or_else(
        || {
            packs::pack_for_language(&dictation_language(config))
                .map_or("", |pack| pack.name)
                .to_owned()
        },
        |installed| installed.pack.name.to_owned(),
    )
}

fn explicit_asr_choice(value: &str) -> Option<(&'static str, &'static str)> {
    match value.trim().to_ascii_lowercase().as_str() {
        "local-tiny" | "local_tiny" | "tinyasr" => Some(("local-tiny", "")),
        "local" | "local-whisper" | "local_whisper" | "whisper.cpp" | "whisper-cpp"
        | "faster-whisper" => Some(("local-whisper", "tiny")),
        "groq" | "whisper" | GROQ_ASR_MODEL => Some(("groq", GROQ_ASR_MODEL)),
        "deepseek" | crate::deepseek_media::DEEPSEEK_ASR_MODEL => {
            Some(("deepseek", crate::deepseek_media::DEEPSEEK_ASR_MODEL))
        }
        "mimo" | "xiaomi" | "xiaomi-mimo" | ASR_MODEL => Some(("provider", ASR_MODEL)),
        _ => None,
    }
}

// --- Headless capture (HTTP/native-client path) ----------------------------

/// What a headless dictation should do with the finished transcript.
#[derive(Debug, Clone)]
pub enum DictateMode {
    /// Transcribe and return the text for insertion into the composer.
    Insert,
    /// Transcribe, then apply the "send it" / 发送 suffix contract. The
    /// outcome's `send` flag tells the client to submit; a bare send
    /// instruction yields empty `text` so the client submits its own draft.
    Send,
    /// AI-assisted dictation that sees the client's composer text — the
    /// `/voice-control` pipeline. Only provider ASR can see context; free
    /// ASR kinds degrade to plain transcription with `assisted: false`.
    Control(String),
}

/// Machine-readable failure for the headless path so HTTP clients can
/// localize by `reason` rather than parsing message text.
#[derive(Debug)]
pub enum DictateError {
    NoRecorder,
    NoSpeech,
    NoProviderAuth,
    MissingDependency(&'static str),
    LocalPackMissing(String),
    LocalPackDamaged {
        pack: &'static str,
        language: String,
    },
    LocalProcessorUnsupported,
    LocalLanguageUnavailable(String),
    InvalidInput(String),
    Transcription(String),
}

impl DictateError {
    pub fn reason(&self) -> &'static str {
        match self {
            Self::NoRecorder => "no_recorder",
            Self::NoSpeech => "no_speech",
            Self::NoProviderAuth => "no_provider_auth",
            Self::MissingDependency(_)
            | Self::LocalPackMissing(_)
            | Self::LocalPackDamaged { .. }
            | Self::LocalProcessorUnsupported
            | Self::LocalLanguageUnavailable(_) => "missing_dependency",
            Self::InvalidInput(_) => "invalid_input",
            Self::Transcription(_) => "transcription_failed",
        }
    }
}

impl std::fmt::Display for DictateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoRecorder => write!(f, "no supported voice recorder on this host"),
            Self::NoSpeech => write!(f, "no speech detected"),
            Self::NoProviderAuth => {
                write!(f, "provider ASR requires a configured API key")
            }
            Self::MissingDependency(message) => write!(f, "{message}"),
            Self::LocalPackMissing(language) => write!(
                f,
                "local speech recognition for {language} is not installed: run codewhale voice setup --asr local-tiny --language {language} in a shell to download it, or set asr under [voice] to a cloud service"
            ),
            Self::LocalPackDamaged { pack, language } => write!(
                f,
                "the local speech pack {pack} is damaged or incomplete: run codewhale voice setup --asr local-tiny --language {language} in a shell to repair it"
            ),
            Self::LocalProcessorUnsupported => write!(
                f,
                "local speech recognition does not run on this processor: set asr under [voice] to another backend"
            ),
            Self::LocalLanguageUnavailable(language) => write!(
                f,
                "local speech recognition is not available for {language}: set language under [voice] to another language you speak, or set asr to another backend"
            ),
            Self::InvalidInput(e) | Self::Transcription(e) => write!(f, "{e}"),
        }
    }
}

/// Result of one headless record→transcribe cycle.
#[derive(Debug)]
pub struct DictationOutcome {
    /// Final transcript (send suffix already stripped for `Send` mode).
    pub text: String,
    /// `Send` mode only: the transcript ended with an explicit send phrase.
    pub send: bool,
    /// `Control` mode only: the composer context reached the model. False
    /// when a free ASR kind handled the audio and never saw the context.
    pub assisted: bool,
    /// Which ASR backend was selected for this capture.
    pub asr_kind: String,
    pub asr_model: String,
}

/// Detected recorder binary name, if any (`"sox"`, `"arecord"`, `"rec"`).
pub fn recorder_command() -> Option<&'static str> {
    detect_recorder().map(|r| r.cmd)
}

/// Resolved ASR selection (`kind`, `model`) for capability reporting.
pub fn asr_choice(config: &Config) -> (String, String) {
    resolve_asr_choice(config)
}

pub async fn dictate_once(
    config: &Config,
    mode: DictateMode,
) -> Result<DictationOutcome, DictateError> {
    let (asr_kind, asr_model) = prepare_capture(config).await?;
    let (samples, _duration) = voice_probe(record_audio)
        .await
        .ok()
        .flatten()
        .ok_or(DictateError::NoSpeech)?;

    let assisted = composer_assisted(&asr_kind) && matches!(&mode, DictateMode::Control(_));
    let composer = match &mode {
        DictateMode::Control(composer) => Some(composer.as_str()),
        _ => None,
    };
    let text = transcribe_selected(config, &asr_kind, &samples, composer).await?;

    let clean = text.trim().to_string();
    let (text, send) = match mode {
        DictateMode::Send => {
            let (remainder, wants_send) = split_send_suffix(&clean);
            (remainder.to_string(), wants_send)
        }
        _ => (clean, false),
    };
    Ok(DictationOutcome {
        text,
        send,
        assisted,
        asr_kind,
        asr_model,
    })
}

fn unsupported_asr() -> DictateError {
    DictateError::InvalidInput("unsupported ASR model or incompatible active provider".into())
}

async fn voice_probe<T: Send + 'static>(
    probe: impl FnOnce() -> T + Send + 'static,
) -> Result<T, tokio::task::JoinError> {
    #[cfg(any(test, feature = "test-support"))]
    let ticket = crate::test_support::env_scope_ticket();
    tokio::task::spawn_blocking(move || {
        #[cfg(any(test, feature = "test-support"))]
        let _membership = crate::test_support::join_env_scope(ticket);
        probe()
    })
    .await
}

async fn prepare_asr(config: &Config, capture: bool) -> Result<(String, String), DictateError> {
    let config = config.clone();
    voice_probe(move || {
        if capture && !is_available() {
            return Err(DictateError::NoRecorder);
        }
        let choice = resolve_asr_choice(&config);
        check_asr(&config, &choice.0)?;
        Ok(choice)
    })
    .await
    .map_err(|err| DictateError::Transcription(err.to_string()))?
}

pub async fn prepare_capture(config: &Config) -> Result<(String, String), DictateError> {
    prepare_asr(config, true).await
}

pub fn composer_assisted(kind: &str) -> bool {
    matches!(kind, "provider" | "xiaomi-mimo")
}

pub fn check_asr(config: &Config, kind: &str) -> Result<(), DictateError> {
    match kind {
        "local-tiny" => tiny::ready(config),
        "local-whisper" if local_whisper(config).is_some() => Ok(()),
        "local-whisper" => Err(DictateError::MissingDependency(LOCAL_ASR_DEPENDENCY)),
        "groq" if groq_key().is_some() => Ok(()),
        "groq" => Err(DictateError::NoProviderAuth),
        "deepseek" => {
            if configured_asr_model(config, kind, crate::deepseek_media::DEEPSEEK_ASR_MODEL)
                != crate::deepseek_media::DEEPSEEK_ASR_MODEL
            {
                return Err(unsupported_asr());
            }
            voice_provider(config, ProviderKind::Deepseek)
                .filter(|route| has_voice_key(route))
                .map(|_| ())
                .ok_or(DictateError::NoProviderAuth)
        }
        "xiaomi-mimo" => voice_provider(config, ProviderKind::XiaomiMimo)
            .filter(|route| route.active_route_api_key_read_only().is_ok())
            .map(|_| ())
            .ok_or(DictateError::NoProviderAuth),
        "provider" if allows_chat_audio(config) => config
            .active_route_api_key_read_only()
            .map(|_| ())
            .map_err(|_| DictateError::NoProviderAuth),
        _ => Err(unsupported_asr()),
    }
}

async fn transcribe_complete_deepseek_file(
    config: &Config,
    bytes: &[u8],
    mime: &str,
) -> Result<String, DictateError> {
    check_asr(config, "deepseek")?;
    let file =
        crate::deepseek_media::AsrFile::parse(bytes, mime).map_err(DictateError::InvalidInput)?;
    let route =
        voice_provider(config, ProviderKind::Deepseek).ok_or(DictateError::NoProviderAuth)?;
    let (base_url, api_key) = crate::deepseek_media::resolve_deepseek_config_auth(&route)
        .ok_or(DictateError::NoProviderAuth)?;
    crate::deepseek_media::transcribe_deepseek_file(&base_url, &api_key, file)
        .await
        .map(|response| response.text)
        .map_err(DictateError::Transcription)
}

/// One selected ASR route for both native/HTTP and TUI capture. A failure
/// stays on that route: it must not upload the recording to another provider.
pub async fn transcribe_selected(
    config: &Config,
    kind: &str,
    samples: &[i16],
    composer: Option<&str>,
) -> Result<String, DictateError> {
    let text = match kind {
        "local-tiny" => return tiny::transcribe(config, samples).await,
        "local-whisper" => return transcribe_local_whisper(config, samples).await,
        "groq" => {
            transcribe_groq(samples, &configured_asr_model(config, kind, GROQ_ASR_MODEL)).await
        }
        "deepseek" => {
            return transcribe_complete_deepseek_file(config, &encode_wav(samples), "audio/wav")
                .await;
        }
        "provider" | "xiaomi-mimo" => {
            check_asr(config, kind)?;
            let route = if kind == "xiaomi-mimo" {
                voice_provider(config, ProviderKind::XiaomiMimo)
                    .ok_or(DictateError::NoProviderAuth)?
            } else {
                Cow::Borrowed(config)
            };
            let key = route
                .active_route_api_key()
                .map_err(|_| DictateError::NoProviderAuth)?;
            let base = route.active_route_base_url();
            let vendor = route
                .openrouter_vendor()
                .map_err(|error| DictateError::Transcription(error.to_string()))?;
            match composer {
                Some(composer) => {
                    process_voice_control(&key, &base, samples, composer, vendor.as_deref()).await
                }
                None => {
                    transcribe_with_model(
                        &key,
                        &base,
                        samples,
                        &configured_asr_model(config, kind, ASR_MODEL),
                        vendor.as_deref(),
                    )
                    .await
                }
            }
        }
        _ => return Err(unsupported_asr()),
    };
    text.map_err(DictateError::Transcription)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceTtsOutcome {
    pub audio_bytes: Vec<u8>,
    pub content_type: String,
    pub format: String,
    pub provider: String,
    pub model: String,
    pub voice: String,
}

pub const MIMO_TTS_VOICES: &[&str] = &["mimo_default", "Mia", "Chloe", "Milo", "Dean"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VoiceTtsError {
    NoProviderAuth(String),
    MissingDependency(String),
    InvalidInput(String),
    SynthesisFailed(String),
}

impl VoiceTtsError {
    pub fn reason(&self) -> &'static str {
        match self {
            Self::NoProviderAuth(_) => "no_provider_auth",
            Self::MissingDependency(_) => "missing_dependency",
            Self::InvalidInput(_) => "invalid_input",
            Self::SynthesisFailed(_) => "synthesis_failed",
        }
    }
}

impl std::fmt::Display for VoiceTtsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoProviderAuth(msg)
            | Self::MissingDependency(msg)
            | Self::InvalidInput(msg)
            | Self::SynthesisFailed(msg) => {
                write!(f, "{msg}")
            }
        }
    }
}

impl std::error::Error for VoiceTtsError {}

fn active_mimo_tts_ready(config: &Config) -> bool {
    config
        .active_provider_identity()
        .is_ok_and(|identity| identity.provider == codewhale_config::ProviderKind::XiaomiMimo)
        && config
            .active_route_api_key_read_only()
            .is_ok_and(|value| !value.trim().is_empty())
}

fn resample_pcm16_mono(samples: &[i16], src_rate: u32, dst_rate: u32) -> Vec<i16> {
    if samples.is_empty() || src_rate == dst_rate {
        return samples.to_vec();
    }
    let out_len = ((samples.len() as u64).saturating_mul(dst_rate as u64) / (src_rate as u64))
        .max(1) as usize;
    if out_len == 1 || samples.len() == 1 {
        return vec![samples[0]; out_len];
    }
    let ratio = (samples.len() as f64) / (out_len as f64);
    let max_idx = samples.len() - 1;
    (0..out_len)
        .map(|i| {
            let pos = (i as f64) * ratio;
            let idx = (pos.floor() as usize).min(max_idx);
            let next = (idx + 1).min(max_idx);
            let frac = pos - (idx as f64);
            let a = samples[idx] as f64;
            let b = samples[next] as f64;
            (a + (b - a) * frac)
                .round()
                .clamp(i16::MIN as f64, i16::MAX as f64) as i16
        })
        .collect()
}

pub fn decode_wav_pcm16_mono(wav_bytes: &[u8]) -> Result<Vec<i16>, String> {
    if wav_bytes.len() < 12 || &wav_bytes[0..4] != b"RIFF" || &wav_bytes[8..12] != b"WAVE" {
        return Err("invalid WAV header: expected RIFF/WAVE".to_string());
    }
    let mut sample_rate: Option<u32> = None;
    let mut data_chunk: Option<&[u8]> = None;
    let mut offset = 12usize;
    while offset + 8 <= wav_bytes.len() {
        let chunk_id = &wav_bytes[offset..offset + 4];
        let chunk_size = u32::from_le_bytes([
            wav_bytes[offset + 4],
            wav_bytes[offset + 5],
            wav_bytes[offset + 6],
            wav_bytes[offset + 7],
        ]) as usize;
        let data_start = offset + 8;
        let Some(data_end) = data_start.checked_add(chunk_size) else {
            return Err("invalid WAV chunk length".to_string());
        };
        if data_end > wav_bytes.len() {
            return Err("truncated WAV chunk".to_string());
        }
        let chunk = &wav_bytes[data_start..data_end];
        if chunk_id == b"fmt " {
            if chunk.len() < 16 {
                return Err("truncated WAV fmt chunk".to_string());
            }
            let audio_format = u16::from_le_bytes([chunk[0], chunk[1]]);
            let channels = u16::from_le_bytes([chunk[2], chunk[3]]);
            let parsed_rate = u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
            let bits_per_sample = u16::from_le_bytes([chunk[14], chunk[15]]);
            if audio_format != 1 || channels != 1 || bits_per_sample != 16 {
                return Err(format!(
                    "unsupported WAV encoding: expected PCM16 mono, got format={audio_format} channels={channels} bits={bits_per_sample}"
                ));
            }
            if !(8_000..=192_000).contains(&parsed_rate) {
                return Err(format!(
                    "unsupported WAV sample rate {parsed_rate} Hz (expected 8000..=192000 Hz)"
                ));
            }
            sample_rate = Some(parsed_rate);
        } else if chunk_id == b"data" {
            data_chunk = Some(chunk);
        }
        offset = data_end.saturating_add(chunk_size & 1);
    }
    let Some(sample_rate) = sample_rate else {
        return Err("missing WAV fmt chunk".to_string());
    };
    let Some(data) = data_chunk else {
        return Err("missing WAV data chunk".to_string());
    };
    if data.len() % 2 != 0 {
        return Err("WAV PCM16 data length must be even".to_string());
    }
    let raw_samples: Vec<i16> = data
        .as_chunks::<2>()
        .0
        .iter()
        .copied()
        .map(i16::from_le_bytes)
        .collect();
    Ok(resample_pcm16_mono(&raw_samples, sample_rate, 16_000))
}

pub fn upload_available(config: &Config) -> bool {
    let (asr_kind, _) = resolve_asr_choice(config);
    check_asr(config, &asr_kind).is_ok()
}

pub fn deepseek_tts_stream_available(config: &Config) -> bool {
    tts_backend(config) == TtsBackend::Deepseek
        && tts_available(config)
        && deepseek_voice_auth(config).is_some_and(|(root, _)| pcm_route(&root))
}

fn deepseek_voice_auth(config: &Config) -> Option<(String, String)> {
    let route = voice_provider(config, ProviderKind::Deepseek)?;
    crate::deepseek_media::resolve_deepseek_config_auth(&route)
}

fn pcm_route(root: &str) -> bool {
    root.eq_ignore_ascii_case("https://api.deepseek.com")
        || (cfg!(any(test, feature = "test-support"))
            && reqwest::Url::parse(root)
                .is_ok_and(|url| url.scheme() == "http" && url.host_str() == Some("127.0.0.1")))
}

pub fn tts_available(config: &Config) -> bool {
    check_tts(config).is_ok()
}

pub fn tts_voices(config: &Config) -> &'static [&'static str] {
    match tts_backend(config) {
        TtsBackend::XiaomiMimo if tts_available(config) => MIMO_TTS_VOICES,
        TtsBackend::Deepseek if tts_available(config) => crate::deepseek_media::DEEPSEEK_TTS_VOICES,
        _ => &[],
    }
}

fn tts_backend(config: &Config) -> TtsBackend {
    match config
        .voice
        .as_ref()
        .map(codewhale_config::voice::VoiceConfig::selected_tts)
        .unwrap_or_default()
    {
        TtsBackend::Auto if active_mimo_tts_ready(config) => TtsBackend::XiaomiMimo,
        TtsBackend::Auto if deepseek_voice_auth(config).is_some() => TtsBackend::Deepseek,
        TtsBackend::Auto
            if voice_provider(config, ProviderKind::XiaomiMimo)
                .is_some_and(|route| has_voice_key(&route)) =>
        {
            TtsBackend::XiaomiMimo
        }
        TtsBackend::Auto => TtsBackend::Os,
        backend => backend,
    }
}

fn tts_model(config: &Config, backend: TtsBackend) -> &str {
    let default = match backend {
        TtsBackend::XiaomiMimo => MIMO_TTS_MODEL,
        TtsBackend::Deepseek => crate::deepseek_media::DEEPSEEK_TTS_MODEL,
        _ => "system",
    };
    config
        .voice
        .as_ref()
        .and_then(|voice| voice.tts_model.as_deref())
        .map(str::trim)
        .filter(|model| !model.is_empty() && *model != "auto")
        .unwrap_or(default)
}

fn configured_tts_voice<'a>(config: &'a Config, voice: Option<&'a str>) -> Option<&'a str> {
    voice
        .map(str::trim)
        .or_else(|| {
            config
                .voice
                .as_ref()?
                .tts_voice
                .as_deref()
                .map(str::trim)
                .filter(|value| *value != "auto")
        })
        .filter(|value| !value.is_empty())
}

pub fn tts_choice(config: &Config) -> (&'static str, &str) {
    let backend = tts_backend(config);
    let kind = match backend {
        TtsBackend::Deepseek => "deepseek",
        TtsBackend::XiaomiMimo => "xiaomi-mimo",
        _ => "os",
    };
    (kind, tts_model(config, backend))
}

fn refuse_mimo_voice_design(model: &str) -> Result<(), VoiceTtsError> {
    if model.to_ascii_lowercase().contains("voicedesign") {
        return Err(VoiceTtsError::InvalidInput(
            "MiMo voice-design models need a design prompt, which read-aloud does not send".into(),
        ));
    }
    Ok(())
}

pub fn check_tts(config: &Config) -> Result<(), VoiceTtsError> {
    let backend = tts_backend(config);
    if backend == TtsBackend::XiaomiMimo {
        refuse_mimo_voice_design(tts_model(config, backend))?;
    }
    match backend {
        TtsBackend::Deepseek => {
            if deepseek_voice_auth(config).is_none() {
                return Err(VoiceTtsError::NoProviderAuth(
                    "DeepSeek TTS requires a configured API key".into(),
                ));
            }
            crate::deepseek_media::validate_deepseek_tts_inputs(
                Some(tts_model(config, backend)),
                "test",
                None,
                configured_tts_voice(config, None),
                "wav",
            )
            .map_err(VoiceTtsError::InvalidInput)?;
        }
        TtsBackend::XiaomiMimo
            if voice_provider(config, ProviderKind::XiaomiMimo)
                .is_some_and(|route| has_voice_key(&route)) => {}
        TtsBackend::XiaomiMimo => {
            return Err(VoiceTtsError::NoProviderAuth(
                "MiMo TTS requires a configured API key".into(),
            ));
        }
        _ if tts_model(config, backend) != "system" => {
            return Err(VoiceTtsError::InvalidInput(
                "OS speech uses the system model".into(),
            ));
        }
        _ => {
            os_tts_executable()?;
        }
    }
    Ok(())
}

fn audio_helper(names: &[&str]) -> Result<PathBuf, VoiceTtsError> {
    names
        .iter()
        .find_map(|name| trusted_system_executable(name).ok())
        .ok_or_else(|| {
            VoiceTtsError::MissingDependency(if names.is_empty() {
                "system audio is unavailable on this platform".into()
            } else {
                format!(
                    "system audio requires {} in a trusted system location",
                    names.join(" or ")
                )
            })
        })
}

fn os_tts_executable() -> Result<PathBuf, VoiceTtsError> {
    if cfg!(target_os = "macos") {
        audio_helper(&["say"])
    } else if cfg!(target_os = "linux") {
        audio_helper(&["espeak-ng", "espeak"])
    } else if cfg!(windows) {
        audio_helper(&["powershell"])
    } else {
        audio_helper(&[])
    }
}

async fn run_audio_helper(
    command: &mut tokio::process::Command,
    timeout: Option<Duration>,
) -> Result<Vec<u8>, VoiceTtsError> {
    let output = command
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    let output = if let Some(timeout) = timeout {
        tokio::time::timeout(timeout, output)
            .await
            .map_err(|_| VoiceTtsError::SynthesisFailed("system audio command timed out".into()))?
    } else {
        output.await
    }
    .map_err(|err| VoiceTtsError::SynthesisFailed(err.to_string()))?;
    if !output.status.success() {
        return Err(VoiceTtsError::SynthesisFailed(format!(
            "system audio exited with {}",
            output.status
        )));
    }
    Ok(output.stdout)
}

async fn audio_temp_dir() -> Result<tempfile::TempDir, VoiceTtsError> {
    tokio::task::spawn_blocking(private_voice_tempdir)
        .await
        .map_err(|err| VoiceTtsError::SynthesisFailed(err.to_string()))?
        .map_err(|err| VoiceTtsError::SynthesisFailed(err.to_string()))
}

fn private_voice_tempdir() -> std::io::Result<tempfile::TempDir> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()
    }
    #[cfg(not(unix))]
    tempfile::tempdir()
}

async fn synthesize_os(
    text: &str,
    voice: Option<&str>,
    format: Option<&str>,
) -> Result<VoiceTtsOutcome, VoiceTtsError> {
    if format.is_some_and(|format| !matches!(format.trim(), "" | "wav")) {
        return Err(VoiceTtsError::InvalidInput(
            "OS speech only supports WAV".into(),
        ));
    }
    let helper = voice_probe(os_tts_executable)
        .await
        .map_err(|err| VoiceTtsError::SynthesisFailed(err.to_string()))??;
    let dir = audio_temp_dir().await?;
    let input = dir.path().join("speech.txt");
    let wav = dir.path().join("speech.wav");
    tokio::fs::write(&input, text)
        .await
        .map_err(|err| VoiceTtsError::SynthesisFailed(err.to_string()))?;
    let mut command = tokio::process::Command::new(helper);
    if cfg!(target_os = "macos") {
        command
            .args(["--file-format=WAVE", "--data-format=LEI16@22050", "-f"])
            .arg(&input)
            .arg("-o")
            .arg(&wav);
        if let Some(voice) = voice {
            command.arg("-v").arg(voice);
        }
    } else if cfg!(windows) {
        command.args(["-NoProfile", "-NonInteractive", "-Command",
            "$ErrorActionPreference='Stop'; Add-Type -AssemblyName System.Speech; $s=New-Object System.Speech.Synthesis.SpeechSynthesizer; if ($env:CW_SPEECH_VOICE) { $s.SelectVoice($env:CW_SPEECH_VOICE) }; $s.SetOutputToWaveFile($env:CW_SPEECH_WAV); $s.Speak([IO.File]::ReadAllText($env:CW_SPEECH_INPUT)); $s.Dispose()"])
            .env("CW_SPEECH_INPUT", &input).env("CW_SPEECH_WAV", &wav)
            .env("CW_SPEECH_VOICE", voice.unwrap_or(""));
    } else {
        command.args(["--stdout", "-f"]).arg(&input);
        if let Some(voice) = voice {
            command.arg("-v").arg(voice);
        }
    }
    let stdout = run_audio_helper(&mut command, Some(Duration::from_secs(120))).await?;
    let mut audio_bytes = if cfg!(target_os = "linux") {
        stdout
    } else {
        tokio::fs::read(wav)
            .await
            .map_err(|err| VoiceTtsError::SynthesisFailed(err.to_string()))?
    };
    if !audio_bytes.starts_with(b"RIFF") || audio_bytes.get(8..12) != Some(b"WAVE") {
        return Err(VoiceTtsError::SynthesisFailed(
            "system speech did not produce WAV audio".into(),
        ));
    }
    if cfg!(target_os = "linux")
        && audio_bytes.get(36..40) == Some(b"data")
        && audio_bytes.len() >= 44
    {
        let riff_len = (audio_bytes.len() - 8) as u32;
        let data_len = (audio_bytes.len() - 44) as u32;
        audio_bytes[4..8].copy_from_slice(&riff_len.to_le_bytes());
        audio_bytes[40..44].copy_from_slice(&data_len.to_le_bytes());
    }
    Ok(VoiceTtsOutcome {
        audio_bytes,
        content_type: "audio/wav".into(),
        format: "wav".into(),
        provider: "os".into(),
        model: "system".into(),
        voice: voice.unwrap_or("system").into(),
    })
}

pub async fn play_voice_wav(audio: &[u8]) -> Result<(), VoiceTtsError> {
    let helper = voice_probe(|| {
        if cfg!(target_os = "macos") {
            audio_helper(&["afplay"])
        } else if cfg!(target_os = "linux") {
            audio_helper(&["pw-play", "aplay"])
        } else if cfg!(windows) {
            audio_helper(&["powershell"])
        } else {
            audio_helper(&[])
        }
    })
    .await
    .map_err(|err| VoiceTtsError::SynthesisFailed(err.to_string()))??;
    let dir = audio_temp_dir().await?;
    let path = dir.path().join("speech.wav");
    tokio::fs::write(&path, audio)
        .await
        .map_err(|err| VoiceTtsError::SynthesisFailed(err.to_string()))?;
    let mut command = tokio::process::Command::new(helper);
    if cfg!(windows) {
        command.args(["-NoProfile", "-NonInteractive", "-Command",
            "$ErrorActionPreference='Stop'; $s=New-Object System.Media.SoundPlayer; $s.SoundLocation=$env:CW_SPEECH_WAV; $s.PlaySync()"])
            .env("CW_SPEECH_WAV", &path);
    } else {
        command.arg(&path);
    }
    run_audio_helper(&mut command, None).await.map(|_| ())
}

fn with_language<'a>(config: &'a Config, language: Option<&str>) -> Cow<'a, Config> {
    let Some(language) = language.and_then(normalize_language) else {
        return Cow::Borrowed(config);
    };
    let mut scoped = config.clone();
    scoped.voice.get_or_insert_with(Default::default).language = Some(language);
    Cow::Owned(scoped)
}

pub async fn transcribe_uploaded_audio(
    config: &Config,
    audio_bytes: &[u8],
    mime_type: &str,
    mode: DictateMode,
    language: Option<&str>,
) -> Result<DictationOutcome, DictateError> {
    let config = &with_language(config, language);
    if audio_bytes.is_empty() {
        return Err(DictateError::InvalidInput(
            "audio payload cannot be empty".to_string(),
        ));
    }
    if audio_bytes.len() > UPLOAD_AUDIO_MAX_BYTES {
        return Err(DictateError::InvalidInput(format!(
            "audio payload exceeds maximum of {UPLOAD_AUDIO_MAX_BYTES} bytes"
        )));
    }
    let canonical_mime = crate::deepseek_media::normalize_deepseek_asr_mime(mime_type)
        .map_err(DictateError::InvalidInput)?;
    let (asr_kind, asr_model) = prepare_asr(config, false).await?;
    let assisted = composer_assisted(&asr_kind) && matches!(&mode, DictateMode::Control(_));
    let text = if asr_kind == "deepseek" {
        transcribe_complete_deepseek_file(config, audio_bytes, canonical_mime).await?
    } else {
        if canonical_mime != "audio/wav" {
            return Err(DictateError::InvalidInput(format!(
                "mime type '{canonical_mime}' requires DeepSeek ASR; send audio/wav for '{asr_kind}'"
            )));
        }
        let samples = decode_wav_pcm16_mono(audio_bytes).map_err(DictateError::InvalidInput)?;
        if samples.is_empty() {
            return Err(DictateError::NoSpeech);
        }
        let composer = match &mode {
            DictateMode::Control(composer) => Some(composer.as_str()),
            _ => None,
        };
        transcribe_selected(config, &asr_kind, &samples, composer).await?
    };

    let clean = text.trim().to_string();
    let (text, send) = match mode {
        DictateMode::Send => {
            let (remainder, wants_send) = split_send_suffix(&clean);
            (remainder.to_string(), wants_send)
        }
        _ => (clean, false),
    };
    Ok(DictationOutcome {
        text,
        send,
        assisted,
        asr_kind,
        asr_model,
    })
}

pub type DeepseekPcmStream =
    std::pin::Pin<Box<dyn futures_util::Stream<Item = std::io::Result<Vec<u8>>> + Send + 'static>>;

pub async fn stream_deepseek_tts_pcm(
    config: &Config,
    text: &str,
    voice: Option<&str>,
    filter_markdown: bool,
) -> Result<DeepseekPcmStream, VoiceTtsError> {
    let voice = configured_tts_voice(config, voice);
    let (backend, auth) = prepare_tts(config).await?;
    if backend != TtsBackend::Deepseek {
        return Err(VoiceTtsError::InvalidInput(
            "PCM streaming requires the DeepSeek voice backend".into(),
        ));
    }
    let (_, voice_id, _, _) = crate::deepseek_media::validate_deepseek_tts_inputs(
        Some(tts_model(config, TtsBackend::Deepseek)),
        text,
        None,
        voice,
        "pcm",
    )
    .map_err(VoiceTtsError::InvalidInput)?;
    let (base_url, api_key) = auth.ok_or_else(|| {
        VoiceTtsError::NoProviderAuth(
            "PCM streaming requires an active DeepSeek provider and API key".into(),
        )
    })?;
    if !pcm_route(&base_url) {
        return Err(VoiceTtsError::InvalidInput(
            "PCM streaming requires an official DeepSeek route".into(),
        ));
    }
    crate::deepseek_media::stream_pcm(&base_url, &api_key, text, voice_id, filter_markdown)
        .await
        .map_err(VoiceTtsError::SynthesisFailed)
}

async fn prepare_tts(
    config: &Config,
) -> Result<(TtsBackend, Option<(String, String)>), VoiceTtsError> {
    let config = config.clone();
    voice_probe(move || {
        let backend = tts_backend(&config);
        let auth = (backend == TtsBackend::Deepseek)
            .then(|| deepseek_voice_auth(&config))
            .flatten();
        (backend, auth)
    })
    .await
    .map_err(|err| VoiceTtsError::SynthesisFailed(err.to_string()))
}

pub async fn synthesize_voice_tts(
    config: &Config,
    text: &str,
    voice: Option<&str>,
    format: Option<&str>,
) -> Result<VoiceTtsOutcome, VoiceTtsError> {
    synthesize_voice_tts_with_options(config, text, voice, format, true).await
}

pub async fn synthesize_voice_tts_with_options(
    config: &Config,
    text: &str,
    voice: Option<&str>,
    format: Option<&str>,
    filter_markdown: bool,
) -> Result<VoiceTtsOutcome, VoiceTtsError> {
    if text.trim().is_empty() {
        return Err(VoiceTtsError::InvalidInput(
            "speech text cannot be empty".to_string(),
        ));
    }
    if text.chars().count() > crate::deepseek_media::DEEPSEEK_TTS_MAX_CHARS {
        return Err(VoiceTtsError::InvalidInput(format!(
            "speech text exceeds maximum of {} characters",
            crate::deepseek_media::DEEPSEEK_TTS_MAX_CHARS
        )));
    }
    let (backend, auth) = prepare_tts(config).await?;
    let model = tts_model(config, backend);
    let voice = configured_tts_voice(config, voice);
    if backend == TtsBackend::XiaomiMimo {
        refuse_mimo_voice_design(model)?;
        let route = voice_provider(config, ProviderKind::XiaomiMimo)
            .filter(|route| has_voice_key(route))
            .ok_or_else(|| {
                VoiceTtsError::NoProviderAuth("MiMo TTS requires a configured API key".into())
            })?;
        let req_format = format.unwrap_or("wav").trim();
        let format_value = if req_format.is_empty() {
            "wav".to_string()
        } else {
            crate::tools::speech::normalize_speech_format(req_format).ok_or_else(|| {
                VoiceTtsError::InvalidInput(format!(
                    "unsupported speech format '{req_format}' (allowed: wav, mp3, pcm16)"
                ))
            })?
        };
        let requested_voice = voice
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or("mimo_default");
        let client = crate::client::CodewhaleClient::new(&route)
            .map_err(|err| VoiceTtsError::SynthesisFailed(err.to_string()))?;
        let response = client
            .synthesize_speech(crate::client::SpeechSynthesisRequest {
                model: model.to_string(),
                text: text.to_string(),
                instruction: None,
                audio_format: format_value,
                voice: Some(requested_voice.to_string()),
            })
            .await
            .map_err(|err| VoiceTtsError::SynthesisFailed(err.to_string()))?;
        let content_type = match response.audio_format.as_str() {
            "mp3" => "audio/mpeg",
            "pcm" | "pcm16" => "audio/pcm",
            _ => "audio/wav",
        };
        return Ok(VoiceTtsOutcome {
            audio_bytes: response.audio_bytes,
            content_type: content_type.to_string(),
            format: response.audio_format,
            provider: "xiaomi-mimo".to_string(),
            model: response.model,
            voice: response
                .voice
                .unwrap_or_else(|| requested_voice.to_string()),
        });
    }

    if backend == TtsBackend::Deepseek {
        let (base_url, api_key) = auth.ok_or_else(|| {
            VoiceTtsError::NoProviderAuth("DeepSeek TTS requires a configured API key".into())
        })?;
        crate::deepseek_media::validate_deepseek_tts_inputs(
            Some(model),
            text,
            None,
            voice,
            format.unwrap_or("wav"),
        )
        .map_err(VoiceTtsError::InvalidInput)?;
        let outcome = crate::deepseek_media::synthesize_deepseek_bytes_with_options(
            &base_url,
            &api_key,
            text,
            voice,
            format.unwrap_or("wav"),
            filter_markdown,
        )
        .await
        .map_err(VoiceTtsError::SynthesisFailed)?;
        return Ok(VoiceTtsOutcome {
            audio_bytes: outcome.audio_bytes,
            content_type: outcome.content_type,
            format: outcome.format,
            provider: "deepseek".to_string(),
            model: outcome.model,
            voice: outcome.voice,
        });
    }

    if model != "system" {
        return Err(VoiceTtsError::InvalidInput(
            "OS speech uses the system model".into(),
        ));
    }
    synthesize_os(text, voice, format).await
}

#[cfg(test)]
mod tests {
    mod selected_asr;

    use super::*;

    #[tokio::test]
    async fn voice_requests_preserve_openrouter_vendor_pin() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "choices": [{ "message": { "content": "{\"text\":\"hello\"}" } }]
            })))
            .expect(3)
            .mount(&server)
            .await;
        let base_url = format!("{}/v1", server.uri());
        transcribe(
            "fixture-key",
            &base_url,
            &[0; 16],
            Some("chutes/region-fixture"),
        )
        .await
        .unwrap();
        process_voice_control(
            "fixture-key",
            &base_url,
            &[0; 16],
            "existing text",
            Some("chutes/region-fixture"),
        )
        .await
        .unwrap();
        transcribe_with_model("fixture-key", &base_url, &[0; 16], GROQ_ASR_MODEL, None)
            .await
            .unwrap();

        let requests = server.received_requests().await.unwrap();
        assert_eq!(requests.len(), 3);
        for request in &requests[..2] {
            let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
            assert_eq!(
                body["provider"],
                serde_json::json!({"order": ["chutes/region-fixture"], "allow_fallbacks": false})
            );
        }
        let independent: serde_json::Value = serde_json::from_slice(&requests[2].body).unwrap();
        assert!(independent.get("provider").is_none());
    }

    #[test]
    fn explicit_local_whisper_is_not_routed_to_groq() {
        // C01-10: every local spelling contains "whisper"; none may reach the
        // hosted Groq backend (which needs a key and sends audio off-host).
        for local in [
            "local-whisper",
            "local_whisper",
            "whisper.cpp",
            "whisper-cpp",
            " LOCAL ",
        ] {
            assert_eq!(
                explicit_asr_choice(local),
                Some(("local-whisper", "tiny")),
                "{local}"
            );
        }
        for hosted in ["groq", "whisper", "whisper-large-v3-turbo"] {
            assert_eq!(
                explicit_asr_choice(hosted),
                Some(("groq", GROQ_ASR_MODEL)),
                "{hosted}"
            );
        }
        for tiny in ["local-tiny", "LOCAL_TINY", "tinyasr"] {
            assert_eq!(
                explicit_asr_choice(tiny),
                Some(("local-tiny", "")),
                "{tiny}"
            );
        }
        assert_eq!(explicit_asr_choice("mimo"), Some(("provider", ASR_MODEL)));
        assert_eq!(explicit_asr_choice("something-else"), None);
    }

    #[test]
    fn wav_encoding_produces_valid_header() {
        let samples = vec![0i16; 16000]; // 1 second of silence
        let wav = encode_wav(&samples);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[12..16], b"fmt ");
        // data size = 16000 * 2 = 32000
        assert_eq!(&wav[4..8], &(36 + 32000u32).to_le_bytes());
    }

    #[test]
    fn wav_encoding_empty_is_minimal() {
        let wav = encode_wav(&[]);
        assert_eq!(wav.len(), 44);
        assert_eq!(&wav[4..8], &36u32.to_le_bytes());
    }

    #[test]
    fn send_suffix_detected_and_stripped() {
        assert_eq!(split_send_suffix("send it"), ("", true));
        assert_eq!(split_send_suffix("Send It!"), ("", true));
        assert_eq!(split_send_suffix("发送"), ("", true));
        assert_eq!(split_send_suffix("發送。"), ("", true));
        assert_eq!(
            split_send_suffix("ship the fix, send it"),
            ("ship the fix", true)
        );
        assert_eq!(
            split_send_suffix("修复这个问题，发送"),
            ("修复这个问题", true)
        );
    }

    #[test]
    fn send_suffix_leaves_plain_text_alone() {
        assert_eq!(split_send_suffix("send it now"), ("send it now", false));
        assert_eq!(
            split_send_suffix("帮我发送一封邮件"),
            ("帮我发送一封邮件", false)
        );
        assert_eq!(split_send_suffix("发送邮件"), ("发送邮件", false));
        assert_eq!(
            split_send_suffix("resend it to the queue"),
            ("resend it to the queue", false)
        );
    }

    #[test]
    #[cfg(unix)]
    fn voice_temp_directory_blocks_other_users() {
        use std::os::unix::fs::PermissionsExt;

        let dir = private_voice_tempdir().unwrap();
        assert_eq!(
            dir.path().metadata().unwrap().permissions().mode() & 0o077,
            0
        );
    }

    #[test]
    fn recorder_detection_does_not_crash() {
        let _lock = crate::test_support::lock_test_env();
        let _ = is_available();
    }

    #[test]
    fn explicit_deepseek_asr_choice_resolves_model() {
        assert_eq!(
            explicit_asr_choice("deepseek"),
            Some(("deepseek", crate::deepseek_media::DEEPSEEK_ASR_MODEL))
        );
        assert_eq!(
            explicit_asr_choice("DeepSeek-ASR"),
            Some(("deepseek", crate::deepseek_media::DEEPSEEK_ASR_MODEL))
        );
    }

    #[test]
    fn wav_decoder_roundtrips_pcm16_mono_and_rejects_bad_headers() {
        let wav = encode_wav(&[10, -250, 1234, -4096]);
        let decoded = decode_wav_pcm16_mono(&wav).expect("valid wav");
        assert_eq!(decoded, vec![10, -250, 1234, -4096]);
        assert!(decode_wav_pcm16_mono(b"not-wav").is_err());

        let zero_rate = encode_wav_with_rate(&[1, 2, 3], 0);
        assert!(decode_wav_pcm16_mono(&zero_rate).is_err());

        let wav_48k = encode_wav_with_rate(&vec![1000i16; 480], 48_000);
        let resampled = decode_wav_pcm16_mono(&wav_48k).expect("48kHz wav decodes");
        assert_eq!(resampled.len(), 160);
    }

    #[tokio::test]
    async fn deepseek_pcm_route_requires_the_official_host() {
        assert!(pcm_route("https://api.deepseek.com"));
        for root in [
            "https://api.deepseek.com.example.org",
            "https://example.org",
            "http://api.deepseek.com",
        ] {
            assert!(!pcm_route(root));
        }
    }

    #[tokio::test]
    async fn deepseek_mismatched_voice_routes_never_upload_or_fall_back() {
        use crate::test_support::{EnvVarGuard, lock_test_env};
        let server = wiremock::MockServer::start().await;
        let _lock = lock_test_env();
        let _base = EnvVarGuard::remove("CODEWHALE_BASE_URL");
        let _ds_base = EnvVarGuard::remove("DEEPSEEK_BASE_URL");
        let _ds_key = EnvVarGuard::remove("DEEPSEEK_API_KEY");
        let _cli_key = EnvVarGuard::remove(codewhale_config::CLI_API_KEY_ENV);
        let config: Config = toml::from_str(&format!(
            "provider = \"deepseek\"\n[providers.deepseek]\napi_key = \"synthetic\"\nbase_url = \"{}/v1\"\n[providers.openai]\napi_key = \"other\"\nbase_url = \"{}/v1\"\n",
            server.uri(), server.uri()
        )).unwrap();
        for override_name in ["mimo", "unknown-deepseek", "unknown-whisper"] {
            let _asr = EnvVarGuard::set("CODEWHALE_ASR_MODEL", override_name);
            assert_eq!(resolve_asr_choice(&config).0, "unsupported");
            assert!(!upload_available(&config));
        }
        for kind in ["provider", "unrecognized"] {
            let error = transcribe_selected(&config, kind, &[0; 16], Some("private"))
                .await
                .unwrap_err();
            assert_eq!(error.reason(), "invalid_input");
        }
        assert!(deepseek_endpoint("https://API.DEEPSEEK.COM./v1"));
        let _asr = EnvVarGuard::set("CODEWHALE_ASR_MODEL", "deepseek");
        let error =
            transcribe_uploaded_audio(&config, b"RIFFfake", "audio/wav", DictateMode::Insert, None)
                .await
                .unwrap_err();
        assert_eq!(error.reason(), "invalid_input");
        let mut other = config.clone();
        other.provider = Some("openai".into());
        other.voice.get_or_insert_with(Default::default).tts = Some(TtsBackend::Deepseek);
        assert!(!upload_available(&other));
        assert!(!deepseek_tts_stream_available(&other));
        assert!(!tts_available(&other));
        assert!(tts_voices(&other).is_empty());
        assert!(
            synthesize_voice_tts(&other, "private", None, None)
                .await
                .is_err()
        );
        assert!(
            stream_deepseek_tts_pcm(&other, "private", None, true)
                .await
                .is_err()
        );
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    #[test]
    fn voice_profile_detects_existing_provider_without_switching_chat_and_reports_missing_local_model()
     {
        use crate::test_support::{EnvVarGuard, lock_test_env};
        let _lock = lock_test_env();
        let temp = tempfile::tempdir().unwrap();
        let _home = EnvVarGuard::set("CODEWHALE_HOME", temp.path());
        let _asr = EnvVarGuard::remove("CODEWHALE_ASR_MODEL");
        let _local = EnvVarGuard::set("CODEWHALE_WHISPER_MODEL", temp.path().join("missing.bin"));
        let _path = EnvVarGuard::set("PATH", temp.path());
        let _groq = EnvVarGuard::remove("GROQ_API_KEY");
        let _base = EnvVarGuard::remove("CODEWHALE_BASE_URL");
        let _ds_base = EnvVarGuard::remove("DEEPSEEK_BASE_URL");
        let _openai_base = EnvVarGuard::remove("OPENAI_BASE_URL");
        let _cli_key = EnvVarGuard::remove(codewhale_config::CLI_API_KEY_ENV);
        let mut config = Config::from_saved_document(
            "provider = 'openai'\n[providers.deepseek]\napi_key = 'fixture-key'\n[voice]\ntts_voice = 'auto'\n",
            None,
        )
        .unwrap();
        assert_eq!(tts_choice(&config), ("deepseek", "deepseek-tts"));
        assert!(check_tts(&config).is_ok());
        assert_eq!(
            asr_choice(&config),
            ("deepseek".into(), "deepseek-asr".into())
        );
        for selector in ["deepseek", "auto", " AUTO "] {
            let _selector = EnvVarGuard::set("CODEWHALE_ASR_MODEL", selector);
            assert_eq!(
                asr_choice(&config),
                ("deepseek".into(), "deepseek-asr".into()),
                "{selector}"
            );
            assert!(check_asr(&config, "deepseek").is_ok());
        }
        assert_eq!(
            config.active_provider_identity().unwrap().provider,
            ProviderKind::Openai
        );
        config.voice.as_mut().unwrap().asr_model = Some(
            temp.path()
                .join("missing.bin")
                .to_string_lossy()
                .into_owned(),
        );
        assert_eq!(
            asr_choice(&config),
            ("deepseek".into(), "deepseek-asr".into())
        );
        assert!(check_asr(&config, "deepseek").is_ok());
        assert_eq!(
            configured_asr_model(&config, "groq", GROQ_ASR_MODEL),
            GROQ_ASR_MODEL
        );
        let profile = config.voice.get_or_insert_with(Default::default);
        profile.tts = Some(TtsBackend::Os);
        profile.asr = Some(AsrBackend::LocalWhisper);
        assert_eq!(tts_choice(&config), ("os", "system"));
        assert!(!deepseek_tts_stream_available(&config));
        assert_eq!(
            check_asr(&config, &asr_choice(&config).0)
                .unwrap_err()
                .reason(),
            "missing_dependency"
        );
        assert!(!upload_available(&config));
    }

    #[test]
    fn automatic_asr_does_not_upload_past_a_whisper_program_it_cannot_use() {
        use crate::test_support::{EnvVarGuard, lock_test_env};
        let _lock = lock_test_env();
        let temp = tempfile::tempdir().unwrap();
        let _home = EnvVarGuard::set("CODEWHALE_HOME", temp.path());
        let _path = EnvVarGuard::set("PATH", temp.path());
        let _asr = EnvVarGuard::remove("CODEWHALE_ASR_MODEL");
        let _local = EnvVarGuard::set("CODEWHALE_WHISPER_MODEL", temp.path().join("missing.bin"));
        let _groq = EnvVarGuard::set("GROQ_API_KEY", "fixture-key");
        let mut config = Config::default();
        assert_eq!(asr_choice(&config).0, "groq");

        for name in LOCAL_WHISPER_BINS.iter().chain(DETECT_ONLY_WHISPER_BINS) {
            let program = temp
                .path()
                .join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
            std::fs::write(&program, b"").unwrap();
            let (kind, _) = asr_choice(&config);
            assert_eq!(kind, "local-tiny", "{name}");
            assert_eq!(
                check_asr(&config, &kind).unwrap_err().reason(),
                "missing_dependency",
                "{name}"
            );
            assert!(!upload_available(&config), "{name}");
            std::fs::remove_file(&program).unwrap();
        }

        let program = temp
            .path()
            .join(format!("whisper{}", std::env::consts::EXE_SUFFIX));
        std::fs::write(&program, b"").unwrap();
        config.voice.get_or_insert_with(Default::default).asr = Some(AsrBackend::Groq);
        assert_eq!(asr_choice(&config).0, "groq");
    }

    #[tokio::test]
    async fn automatic_asr_keeps_a_local_or_custom_route_off_other_services() {
        use crate::test_support::{EnvVarGuard, lock_test_env};
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "choices": [{ "message": { "content": "heard locally" } }]
            })))
            .mount(&server)
            .await;

        let _lock = lock_test_env();
        let temp = tempfile::tempdir().unwrap();
        let _home = EnvVarGuard::set("CODEWHALE_HOME", temp.path());
        let _path = EnvVarGuard::set("PATH", temp.path());
        let _local = EnvVarGuard::set("CODEWHALE_WHISPER_MODEL", temp.path().join("missing.bin"));
        let _env = [
            "CODEWHALE_ASR_MODEL",
            "GROQ_API_KEY",
            "CODEWHALE_BASE_URL",
            "DEEPSEEK_BASE_URL",
            "DEEPSEEK_API_KEY",
            "OLLAMA_BASE_URL",
            "VLLM_BASE_URL",
            "OPENAI_BASE_URL",
            codewhale_config::CLI_API_KEY_ENV,
        ]
        .map(EnvVarGuard::remove);
        let load = |document: &str| Config::from_saved_document(document, None).unwrap();
        let with_saved_keys = |route: &str| {
            load(&format!(
                "{route}[providers.deepseek]\napi_key = 'fixture-key'\n[providers.xiaomi_mimo]\napi_key = 'fixture-key'\n"
            ))
        };

        for (route, expected) in [
            ("provider = 'ollama'\n", "provider"),
            ("provider = 'vllm'\n", "provider"),
            (
                "provider = 'openai'\n[providers.openai]\napi_key = 'own-key'\nbase_url = 'http://127.0.0.1:9/v1'\n",
                "provider",
            ),
            (
                "provider = 'speech-box'\n[providers.speech-box]\nkind = 'openai-compatible'\nbase_url = 'https://speech.example.test/v1'\nauth_mode = 'none'\n",
                "provider",
            ),
            (
                "provider = 'openai'\n[providers.openai]\napi_key = 'own-key'\nbase_url = 'https://api.deepseek.com/v1'\n",
                "deepseek",
            ),
        ] {
            let config = with_saved_keys(route);
            assert_eq!(asr_choice(&config).0, expected, "{route}");
            assert!(upload_available(&config), "{route}");
        }

        let keyless_deepseek = load(
            "provider = 'deepseek'\n[providers.deepseek]\nbase_url = 'http://127.0.0.1:9/v1'\n[providers.xiaomi_mimo]\napi_key = 'fixture-key'\n",
        );
        assert_eq!(asr_choice(&keyless_deepseek).0, "deepseek");
        assert_eq!(
            check_asr(&keyless_deepseek, "deepseek")
                .unwrap_err()
                .reason(),
            "no_provider_auth"
        );

        let mut ollama = with_saved_keys(&format!(
            "provider = 'ollama'\n[providers.ollama]\nbase_url = '{}/v1'\n",
            server.uri()
        ));
        let whisper_model = temp.path().join("ggml-base.bin");
        std::fs::write(&whisper_model, b"").unwrap();
        ollama.voice.get_or_insert_with(Default::default).asr_model =
            Some(whisper_model.to_string_lossy().into_owned());
        let wav = encode_wav(&[0; 320]);
        let outcome =
            transcribe_uploaded_audio(&ollama, &wav, "audio/wav", DictateMode::Insert, None)
                .await
                .unwrap();
        assert_eq!(outcome.asr_kind, "provider");
        assert_eq!(outcome.text, "heard locally");
        let requests = server.received_requests().await.unwrap();
        assert_eq!(requests.len(), 1);
        let body: serde_json::Value = serde_json::from_slice(&requests[0].body).unwrap();
        assert_eq!(body["model"], ASR_MODEL);

        {
            let _groq = EnvVarGuard::set("GROQ_API_KEY", "fixture-key");
            assert_eq!(asr_choice(&ollama).0, "groq");
        }
        let profile = ollama.voice.get_or_insert_with(Default::default);
        profile.asr_model = None;
        profile.asr = Some(AsrBackend::Deepseek);
        assert_eq!(asr_choice(&ollama).0, "deepseek");
        assert!(upload_available(&ollama));
    }

    #[test]
    fn mimo_voice_design_model_is_not_advertised_as_ready() {
        use crate::test_support::{EnvVarGuard, lock_test_env};
        let _lock = lock_test_env();
        let temp = tempfile::tempdir().unwrap();
        let _home = EnvVarGuard::set("CODEWHALE_HOME", temp.path());
        let _base = EnvVarGuard::remove("CODEWHALE_BASE_URL");
        let _cli_key = EnvVarGuard::remove(codewhale_config::CLI_API_KEY_ENV);
        let mut config = Config::from_saved_document(
            "provider = 'xiaomi-mimo'\n[providers.xiaomi_mimo]\napi_key = 'fixture-key'\n[voice]\ntts = 'xiaomi-mimo'\n",
            None,
        )
        .unwrap();
        assert!(check_tts(&config).is_ok());
        config.voice.as_mut().unwrap().tts_model = Some("mimo-v2.5-tts-voicedesign".into());
        assert_eq!(check_tts(&config).unwrap_err().reason(), "invalid_input");
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let Err(synthesis) = runtime.block_on(synthesize_voice_tts_with_options(
            &config, "hello", None, None, false,
        )) else {
            panic!("voice-design synthesis must be refused");
        };
        assert_eq!(synthesis.reason(), "invalid_input");
    }

    #[tokio::test]
    async fn deepseek_uploaded_audio_and_tts_work_with_deepseek_config() {
        use crate::test_support::{EnvVarGuard, lock_test_env};
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/tools/asr"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "request_id": "req-upload",
                "text": "commit the slice send it",
                "duration_ms": 950
            })))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/v1/tools/tts"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"RIFF_TTS".to_vec()))
            .mount(&server)
            .await;

        let _lock = lock_test_env();
        let _asr_env = EnvVarGuard::remove("CODEWHALE_ASR_MODEL");
        let _groq_env = EnvVarGuard::remove("GROQ_API_KEY");
        let _cli_source = EnvVarGuard::remove(codewhale_config::CLI_API_KEY_SOURCE_ENV);
        let _legacy_cli_source =
            EnvVarGuard::remove(codewhale_config::LEGACY_CLI_API_KEY_SOURCE_ENV);
        let _cli_key = EnvVarGuard::remove(codewhale_config::CLI_API_KEY_ENV);
        let _ds_key = EnvVarGuard::remove("DEEPSEEK_API_KEY");
        let _ds_base = EnvVarGuard::remove("DEEPSEEK_BASE_URL");
        let _cw_base = EnvVarGuard::remove("CODEWHALE_BASE_URL");
        let _path = EnvVarGuard::set("PATH", "/nonexistent-voice-path");

        let config: Config = toml::from_str(&format!(
            "provider = \"deepseek\"\n\n[providers.deepseek]\napi_key = \"ds-voice-key\"\nbase_url = \"{}/v1\"\n",
            server.uri()
        ))
        .expect("deepseek config parses");

        assert_eq!(
            resolve_asr_choice(&config),
            ("deepseek".to_string(), "deepseek-asr".to_string())
        );
        assert!(upload_available(&config));
        assert!(tts_available(&config));
        assert!(deepseek_tts_stream_available(&config));
        assert_eq!(tts_voices(&config), &["stella", "tide"]);

        let wav = encode_wav(&[0; 320]);
        let outcome =
            transcribe_uploaded_audio(&config, &wav, "audio/wav", DictateMode::Send, None)
                .await
                .expect("upload transcription");
        assert_eq!(outcome.text, "commit the slice");
        assert!(outcome.send);
        assert!(!outcome.assisted);
        assert_eq!(outcome.asr_kind, "deepseek");
        assert_eq!(outcome.asr_model, "deepseek-asr");

        let tts = synthesize_voice_tts(&config, "All tests passed", Some("tide"), Some("wav"))
            .await
            .expect("voice tts");
        assert_eq!(tts.audio_bytes, b"RIFF_TTS");
        assert_eq!(tts.provider, "deepseek");
        assert_eq!(tts.voice, "tide");
        let control = transcribe_uploaded_audio(
            &config,
            &wav,
            "audio/wav",
            DictateMode::Control("private draft".into()),
            Some("en"),
        )
        .await
        .unwrap();
        assert!(!control.assisted);
        let requests = server.received_requests().await.unwrap();
        assert_eq!(requests.len(), 3);
        assert_eq!(requests[2].url.path(), "/v1/tools/asr");
        let body = String::from_utf8_lossy(&requests[2].body);
        assert!(!body.contains("private draft"));
        assert!(!body.contains("language"));
    }
}
