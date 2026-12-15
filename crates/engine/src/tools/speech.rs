//! Model-visible speech/TTS generation tool for Xiaomi MiMo, DeepSeek and MiniMax.
//!
//! This mirrors the CLI `speech` / `tts` command as a first-class API tool so
//! the TUI model can generate narrated audio without shelling out to a nested
//! CodeWhale process.

use std::path::{Path, PathBuf};

use anyhow::Context as _;
use async_trait::async_trait;
use base64::{Engine as _, engine::general_purpose};
use serde_json::{Value, json};

use crate::client::{CodewhaleClient, SpeechSynthesisRequest, minimax_speech};
use codewhale_config::ProviderKind;
use codewhale_net::network_policy::{Decision, host_from_url};

use super::spec::{
    ApprovalRequirement, ToolCapability, ToolContext, ToolError, ToolResult, ToolSpec,
    optional_str, required_str,
};

pub const DEFAULT_FORMAT: &str = "wav";
pub const DEFAULT_VOICE: &str = "mimo_default";
const VOICE_CLONE_MAX_RAW_BYTES: usize = 7_500_000;
const VOICE_CLONE_BASE64_MAX_BYTES: usize = 10 * 1024 * 1024;
pub const SUPPORTED_SPEECH_FORMATS: &[&str] = &["wav", "mp3", "pcm16"];

pub const SUPPORTED_XIAOMI_MIMO_SPEECH_MODELS: &[&str] = &[
    "mimo-v2.5-tts-voiceclone",
    "mimo-v2.5-tts-voicedesign",
    "mimo-v2.5-tts",
    "mimo-v2-tts",
];

pub const SPEECH_MODEL_EXAMPLES: &[&str] = &[
    "mimo-v2.5-tts",
    "mimo-v2.5-tts-voicedesign",
    "mimo-v2.5-tts-voiceclone",
    "mimo-v2-tts",
];

pub struct SpeechTool {
    client: Option<CodewhaleClient>,
    output_dir: Option<PathBuf>,
}

impl SpeechTool {
    #[must_use]
    pub fn new(client: Option<CodewhaleClient>, output_dir: Option<PathBuf>) -> Self {
        Self { client, output_dir }
    }

    fn uses_deepseek(&self) -> bool {
        self.client.as_ref().is_some_and(|client| {
            matches!(
                client.api_provider(),
                ProviderKind::Deepseek | ProviderKind::DeepseekAnthropic
            )
        })
    }
}

#[async_trait]
impl ToolSpec for SpeechTool {
    fn name(&self) -> &str {
        "speech"
    }

    fn description(&self) -> &str {
        if self.uses_deepseek() {
            return "Generate speech (TTS) with DeepSeek for narration or read-aloud. Sends the supplied text to DeepSeek and writes WAV or raw PCM audio to the workspace.";
        }
        if self
            .client
            .as_ref()
            .is_some_and(CodewhaleClient::uses_minimax_speech)
        {
            return "Generate speech/audio (TTS) with MiniMax using a voice ID and write the audio to the workspace. Use this when the user asks for speech, TTS, narration or read-aloud.";
        }
        "Generate speech/audio through the configured speech (TTS) provider. Use this when the user asks for speech, TTS, narration, read-aloud, voice design, or voice cloning. The provider decides which models and voices exist; omit model to take its default."
    }

    fn input_schema(&self) -> Value {
        let mut schema = json!({
            "type": "object",
            "properties": {
                "text": {
                    "type": "string",
                    "description": "Text to synthesize; the spoken content. Provider style/audio tags may be included when the configured provider supports them."
                },
                "output": {
                    "type": "string",
                    "description": "Audio file path to write, relative to the workspace unless absolute. Default: speech.<format> in output_dir, configured [speech].output_dir, or the workspace."
                },
                "output_dir": {
                    "type": "string",
                    "description": "Directory for the default speech.<format> output file when output is omitted. Relative paths stay inside the workspace."
                },
                "model": {
                    "type": "string",
                    "description": "TTS model. Omit to take the configured provider's default, or its voice-design/voice-clone model when voice_prompt/clone_voice is set (for the MiMo provider: mimo-v2.5-tts and variants).",
                    "enum": SPEECH_MODEL_EXAMPLES
                },
                "voice": {
                    "type": "string",
                    "description": "Built-in voice ID from the configured provider (MiMo examples: mimo_default, 冰糖, 茉莉, 苏打, 白桦, Mia, Chloe, Milo, Dean) or a data:audio/...;base64,... URI for voice clone."
                },
                "instruction": {
                    "type": "string",
                    "description": "Natural-language style, emotion, speed, scene, or performance instruction. It is not spoken verbatim."
                },
                "voice_prompt": {
                    "type": "string",
                    "description": "Voice design prompt. When model is omitted the provider's voice-design model is used (MiMo: mimo-v2.5-tts-voicedesign)."
                },
                "clone_voice": {
                    "type": "string",
                    "description": "Path to a .mp3 or .wav voice sample for cloning. When model is omitted the provider's voice-clone model is used (MiMo: mimo-v2.5-tts-voiceclone)."
                },
                "format": {
                    "type": "string",
                    "description": "Requested audio format. Default: wav. Providers commonly document wav and pcm16; mp3 is accepted when the API returns it.",
                    "enum": SUPPORTED_SPEECH_FORMATS
                }
            },
            "required": ["text"]
        });
        if self.uses_deepseek() {
            let properties = schema["properties"].as_object_mut().expect("schema object");
            properties.insert("text".into(), json!({
                "type": "string",
                "description": "Text to read. Chinese characters count twice toward the limit of 10,000 billed characters.",
                "minLength": 1,
                "maxLength": crate::deepseek_media::DEEPSEEK_TTS_MAX_CHARS
            }));
            properties.insert(
                "model".into(),
                json!({"type":"string","enum":[crate::deepseek_media::DEEPSEEK_TTS_MODEL]}),
            );
            properties.insert("voice".into(), json!({"type":"string","enum":crate::deepseek_media::DEEPSEEK_TTS_VOICES,"default":"stella"}));
            properties.insert(
                "format".into(),
                json!({"type":"string","enum":["wav","pcm"],"default":DEFAULT_FORMAT}),
            );
            for key in ["clone_voice", "voice_prompt", "instruction"] {
                properties.remove(key);
            }
            schema["additionalProperties"] = json!(false);
            return schema;
        }
        if self
            .client
            .as_ref()
            .is_some_and(CodewhaleClient::uses_minimax_speech)
        {
            let properties = schema["properties"].as_object_mut().expect("schema object");
            properties.insert("model".into(), json!({"type":"string","enum":minimax_speech::MODELS,"default":minimax_speech::DEFAULT_MODEL}));
            properties.insert(
                "voice".into(),
                json!({"type":"string","description":"MiniMax voice ID."}),
            );
            properties.insert(
                "format".into(),
                json!({"type":"string","enum":minimax_speech::FORMATS,"default":DEFAULT_FORMAT}),
            );
            for key in ["clone_voice", "voice_prompt", "instruction"] {
                properties.remove(key);
            }
        }
        schema
    }

    fn capabilities(&self) -> Vec<ToolCapability> {
        vec![
            ToolCapability::WritesFiles,
            ToolCapability::Network,
            ToolCapability::Sandboxable,
        ]
    }

    fn approval_requirement(&self) -> ApprovalRequirement {
        // Speech generation is an explicit user-facing generation action.
        // Path resolution still enforces workspace/trusted-root boundaries.
        ApprovalRequirement::Auto
    }

    async fn execute(&self, input: Value, context: &ToolContext) -> Result<ToolResult, ToolError> {
        let text = required_str(&input, "text")?.trim().to_string();
        if text.is_empty() {
            return Err(ToolError::invalid_input("speech text cannot be empty"));
        }

        let client = self.client.clone().ok_or_else(|| {
            ToolError::not_available(
                "speech tool requires an active Xiaomi MiMo, DeepSeek or MiniMax API client; configure provider = \"xiaomi-mimo\", \"deepseek\" or \"minimax\" and an API key first",
            )
        })?;
        let is_minimax = client.uses_minimax_speech();
        let is_deepseek = self.uses_deepseek();

        let requested_format_raw = optional_str(&input, "format")?
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or(DEFAULT_FORMAT);
        let requested_format = prepare_speech_format_for_route(
            requested_format_raw,
            SpeechSurface::Tool,
            context,
            is_minimax,
        )
        .await?;
        let requested_format = if is_deepseek {
            let (wire_format, _) =
                crate::deepseek_media::normalize_deepseek_tts_format(&requested_format)
                    .map_err(ToolError::invalid_input)?;
            wire_format.to_string()
        } else {
            requested_format
        };
        let output_raw = optional_str(&input, "output")?
            .map(str::trim)
            .filter(|value| !value.is_empty());
        let output_path = resolve_speech_output_path(
            &input,
            context,
            output_raw,
            &requested_format,
            self.output_dir.as_ref(),
        )?;
        let output_label = output_raw
            .map(str::to_string)
            .unwrap_or_else(|| output_path.display().to_string());

        let raw_voice = optional_str(&input, "voice")?
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let raw_instruction = optional_str(&input, "instruction")?
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let voice_prompt = optional_str(&input, "voice_prompt")?
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let clone_voice = optional_str(&input, "clone_voice")?
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);

        let model = optional_str(&input, "model")?;
        let model = if is_deepseek {
            if clone_voice.is_some() || voice_prompt.is_some() {
                return Err(ToolError::invalid_input(
                    "DeepSeek TTS does not support voice cloning or voice design",
                ));
            }
            crate::deepseek_media::validate_deepseek_tts_inputs(
                model,
                &text,
                raw_instruction.as_deref(),
                raw_voice.as_deref(),
                &requested_format,
            )
            .map_err(ToolError::invalid_input)?;
            Some(crate::deepseek_media::DEEPSEEK_TTS_MODEL)
        } else {
            model
        };
        let plan = prepare_speech_options_for_route(
            SpeechPreparation {
                model,
                voice: raw_voice.as_deref(),
                instruction: raw_instruction,
                voice_prompt,
                has_clone_path: clone_voice.is_some(),
                surface: SpeechSurface::Tool,
            },
            context,
            is_minimax,
        )
        .await?;
        let model = plan.model;
        let instruction = plan.instruction;
        let voice = if is_deepseek {
            let selected_voice = match plan.voice {
                SpeechVoice::Clone => {
                    return Err(ToolError::invalid_input(
                        "DeepSeek TTS does not support voice cloning",
                    ));
                }
                SpeechVoice::Raw => raw_voice.as_deref(),
                SpeechVoice::Default | SpeechVoice::Omit => None,
            };
            let normalized_voice =
                crate::deepseek_media::normalize_deepseek_voice_id(selected_voice)
                    .map_err(ToolError::invalid_input)?;
            Some(normalized_voice.to_string())
        } else {
            match plan.voice {
                SpeechVoice::Clone => {
                    let clone_path = clone_voice.as_deref().ok_or_else(|| {
                        ToolError::execution_failed(
                            "speech adapter requested an uncaptured clone sample",
                        )
                    })?;
                    Some(encode_voice_clone_data_uri(context, clone_path).await?)
                }
                SpeechVoice::Omit => None,
                SpeechVoice::Raw => Some(raw_voice.ok_or_else(|| {
                    ToolError::execution_failed("speech adapter requested an uncaptured voice")
                })?),
                SpeechVoice::Default if is_minimax => None,
                SpeechVoice::Default => Some(DEFAULT_VOICE.to_string()),
            }
        };

        let policy_base_url = if is_deepseek {
            crate::deepseek_media::deepseek_root_url(client.base_url())
        } else {
            client.base_url().to_string()
        };
        check_network_policy(context, &policy_base_url)?;

        let response = client
            .synthesize_speech(SpeechSynthesisRequest {
                model: model.clone(),
                text,
                instruction,
                audio_format: requested_format,
                voice,
            })
            .await
            .map_err(|err| {
                ToolError::execution_failed(format!("speech synthesis failed: {err}"))
            })?;

        if let Some(parent) = output_path
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
        {
            tokio::fs::create_dir_all(parent).await.map_err(|err| {
                ToolError::execution_failed(format!(
                    "failed to create output directory {}: {err}",
                    parent.display()
                ))
            })?;
        }
        let audio_len = response.audio_bytes.len();
        super::file::run_blocking_write_atomic(&output_path, response.audio_bytes).await?;

        let result = if is_minimax {
            json!({
                "mode": "speech",
                "success": true,
                "api": "MiniMax HTTP speech synthesis",
                "base_url": client.base_url(),
                "model": response.model,
                "format": response.audio_format,
                "output": output_label,
                "absolute_output": output_path.display().to_string(),
                "bytes": audio_len,
                "voice": response.voice,
                "transcript": response.transcript,
                "supported_formats": minimax_speech::FORMATS,
            })
        } else if is_deepseek {
            json!({
                "mode": "speech",
                "success": true,
                "api": "DeepSeek Tools TTS (/v1/tools/tts)",
                "base_url": crate::deepseek_media::deepseek_root_url(client.base_url()),
                "model": response.model,
                "format": response.audio_format,
                "output": output_label,
                "absolute_output": output_path.display().to_string(),
                "bytes": audio_len,
                "voice": response.voice.as_deref().map(describe_speech_voice),
                "transcript": response.transcript,
                "supported_formats": ["wav", "pcm"],
                "supported_deepseek_voices": crate::deepseek_media::DEEPSEEK_TTS_VOICES,
            })
        } else {
            json!({
                "mode": "speech",
                "success": true,
                "api": "Xiaomi MiMo OpenAI-compatible chat/completions speech synthesis",
                "base_url": openai_compatible_base_url(client.base_url()),
                "model": response.model,
                "format": response.audio_format,
                "output": output_label,
                "absolute_output": output_path.display().to_string(),
                "bytes": audio_len,
                "voice": response.voice.as_deref().map(describe_speech_voice),
                "transcript": response.transcript,
                "supported_formats": SUPPORTED_SPEECH_FORMATS,
                "supported_xiaomi_mimo_models": SUPPORTED_XIAOMI_MIMO_SPEECH_MODELS,
            })
        };
        ToolResult::json(&result).map_err(|err| {
            ToolError::execution_failed(format!("failed to serialize result: {err}"))
        })
    }
}

/// Both CLI and ToolSpec use this one preparation seam. Provider aliases,
/// files, embedded samples, credentials and writes remain Core-owned.
#[derive(Clone, Copy)]
pub enum SpeechSurface {
    Tool,
    Cli,
}
impl SpeechSurface {
    fn as_str(self) -> &'static str {
        match self {
            Self::Tool => "tool",
            Self::Cli => "cli",
        }
    }
}
#[derive(serde::Deserialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SpeechVoice {
    Clone,
    Omit,
    Raw,
    Default,
}
#[derive(serde::Deserialize, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SpeechOptions {
    pub model: String,
    pub instruction: Option<String>,
    pub voice: SpeechVoice,
}

pub async fn prepare_speech_format(
    format: &str,
    surface: SpeechSurface,
    context: &ToolContext,
) -> Result<String, ToolError> {
    prepare_speech_format_for_route(format, surface, context, false).await
}

async fn prepare_speech_format_for_route(
    format: &str,
    surface: SpeechSurface,
    context: &ToolContext,
    minimax: bool,
) -> Result<String, ToolError> {
    if context
        .features
        .enabled(codewhale_runtime::features::Feature::SpeechHost)
    {
        let metadata = speech_projection(
            crate::extension_host::StockOperation::SpeechFormat,
            json!({"format":format,"surface":surface.as_str(),"minimax":minimax}),
            context,
        )
        .await?;
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Format {
            format: String,
        }
        return serde_json::from_value::<Format>(metadata)
            .map(|value| value.format)
            .map_err(|_| {
                ToolError::execution_failed("speech format adapter returned a malformed plan")
            });
    }
    if minimax {
        let normalized = format.trim().to_ascii_lowercase();
        let normalized = if normalized == "pcm16" {
            "pcm"
        } else {
            &normalized
        };
        return minimax_speech::FORMATS
            .contains(&normalized)
            .then(|| normalized.to_owned())
            .ok_or_else(|| ToolError::invalid_input("unsupported MiniMax speech format"));
    }
    normalize_speech_format(format).ok_or_else(|| {
        ToolError::invalid_input(match surface {
            SpeechSurface::Tool => format!(
                "unsupported speech format '{format}' (allowed: {})",
                SUPPORTED_SPEECH_FORMATS.join(", ")
            ),
            SpeechSurface::Cli => {
                format!("Unsupported speech format '{format}' (allowed: wav, mp3, pcm16)")
            }
        })
    })
}

pub struct SpeechPreparation<'a> {
    pub model: Option<&'a str>,
    pub voice: Option<&'a str>,
    pub instruction: Option<String>,
    pub voice_prompt: Option<String>,
    pub has_clone_path: bool,
    pub surface: SpeechSurface,
}
pub async fn prepare_speech_options(
    input: SpeechPreparation<'_>,
    context: &ToolContext,
) -> Result<SpeechOptions, ToolError> {
    prepare_speech_options_for_route(input, context, false).await
}

async fn prepare_speech_options_for_route(
    input: SpeechPreparation<'_>,
    context: &ToolContext,
    minimax: bool,
) -> Result<SpeechOptions, ToolError> {
    let SpeechPreparation {
        model,
        voice,
        instruction,
        voice_prompt,
        has_clone_path,
        surface,
    } = input;
    // The provider's existing canonical alias map is the only route authority.
    // The host receives an optional canonical model hint, never a client/base URL.
    let model_hint = if minimax {
        let model = model
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or(minimax_speech::DEFAULT_MODEL);
        if !minimax_speech::MODELS.contains(&model) {
            return Err(ToolError::invalid_input("unsupported MiniMax speech model"));
        }
        if has_clone_path
            || voice_prompt.is_some()
            || instruction.is_some()
            || voice.is_some_and(|v| v.trim().starts_with("data:"))
        {
            return Err(ToolError::invalid_input(
                "MiniMax speech accepts spoken text and a voice ID",
            ));
        }
        Some(model.to_owned())
    } else {
        model
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(|value| {
                codewhale_config::route::resolve_model(ProviderKind::XiaomiMimo, value, None)
                    .map_or_else(|_| value.into(), |resolved| resolved.wire_id)
            })
    };
    let voice_is_data_uri = voice
        .map(str::trim)
        .is_some_and(|value| value.starts_with("data:audio/"));
    if context
        .features
        .enabled(codewhale_runtime::features::Feature::SpeechHost)
    {
        let metadata = speech_projection(
            crate::extension_host::StockOperation::SpeechOptions,
            json!({"surface":surface.as_str(),"minimax":minimax,"model":model_hint,"instruction":instruction,
                "voice_prompt":voice_prompt,"has_clone_path":has_clone_path,
                "has_voice":voice.is_some(),"voice_nonempty":voice.is_some_and(|value| !value.trim().is_empty()),
                "voice_is_data_uri":voice_is_data_uri}), context,
        ).await?;
        return serde_json::from_value(metadata).map_err(|_| {
            ToolError::execution_failed("speech options adapter returned a malformed plan")
        });
    }
    if minimax {
        return Ok(SpeechOptions {
            model: model_hint.expect("validated MiniMax speech model"),
            instruction: None,
            voice: if voice.is_some_and(|value| !value.trim().is_empty()) {
                SpeechVoice::Raw
            } else {
                SpeechVoice::Default
            },
        });
    }
    if has_clone_path && voice.is_some() {
        return Err(ToolError::invalid_input(match surface {
            SpeechSurface::Tool => {
                "use either clone_voice or voice for cloned voice data, not both"
            }
            SpeechSurface::Cli => {
                "Use either --clone-voice or --voice for cloned voice data, not both"
            }
        }));
    }
    let model = infer_speech_model(
        model_hint.as_deref(),
        has_clone_path || voice_is_data_uri,
        voice_prompt.is_some(),
    );
    let lower = model.to_ascii_lowercase();
    if !lower.contains("tts") {
        return Err(ToolError::invalid_input(match surface {
            SpeechSurface::Tool => format!(
                "speech tool requires a TTS model (examples: {}), got '{model}'",
                SPEECH_MODEL_EXAMPLES.join(", ")
            ),
            SpeechSurface::Cli => format!(
                "speech requires a TTS model (examples: {}); got {model}",
                SPEECH_MODEL_EXAMPLES.join(", ")
            ),
        }));
    }
    let instruction = combine_speech_instructions(instruction, voice_prompt);
    if lower.contains("voicedesign")
        && instruction
            .as_deref()
            .is_none_or(|value| value.trim().is_empty())
    {
        return Err(ToolError::invalid_input(match surface {
            SpeechSurface::Tool => "mimo-v2.5-tts-voicedesign requires voice_prompt or instruction",
            SpeechSurface::Cli => {
                "mimo-v2.5-tts-voicedesign requires --voice-prompt or --instruction to describe the voice"
            }
        }));
    }
    let voice = if has_clone_path {
        SpeechVoice::Clone
    } else if lower.contains("voicedesign") {
        SpeechVoice::Omit
    } else if voice.is_some_and(|value| !value.trim().is_empty()) {
        SpeechVoice::Raw
    } else if lower.contains("voiceclone") {
        return Err(ToolError::invalid_input(match surface {
            SpeechSurface::Tool => {
                "mimo-v2.5-tts-voiceclone requires clone_voice <mp3|wav> or voice <data-uri>"
            }
            SpeechSurface::Cli => {
                "mimo-v2.5-tts-voiceclone requires --clone-voice <mp3|wav> or --voice <data-uri>"
            }
        }));
    } else {
        SpeechVoice::Default
    };
    Ok(SpeechOptions {
        model,
        instruction,
        voice,
    })
}

async fn speech_projection(
    operation: crate::extension_host::StockOperation,
    input: Value,
    context: &ToolContext,
) -> Result<Value, ToolError> {
    let result = crate::extension_host::manager()
        .execute_stock(
            operation,
            input,
            context,
            std::time::Duration::from_secs(30),
        )
        .await?;
    let metadata = result
        .metadata
        .ok_or_else(|| ToolError::execution_failed("speech adapter result is missing"))?;
    if !result.success {
        let error = metadata
            .get("error")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                ToolError::execution_failed("speech adapter validation failure is malformed")
            })?;
        return Err(ToolError::invalid_input(error));
    }
    Ok(metadata)
}

pub fn infer_speech_model(
    model: Option<&str>,
    has_clone_voice: bool,
    has_voice_prompt: bool,
) -> String {
    match model.map(str::trim).filter(|value| !value.is_empty()) {
        Some(value) => {
            codewhale_config::route::resolve_model(ProviderKind::XiaomiMimo, value, None)
                .map_or_else(|_| value.into(), |resolved| resolved.wire_id)
        }
        None if has_clone_voice => "mimo-v2.5-tts-voiceclone".to_string(),
        None if has_voice_prompt => "mimo-v2.5-tts-voicedesign".to_string(),
        None => "mimo-v2.5-tts".to_string(),
    }
}

pub fn combine_speech_instructions(
    instruction: Option<String>,
    voice_prompt: Option<String>,
) -> Option<String> {
    match (instruction, voice_prompt) {
        (Some(instruction), Some(voice_prompt)) => {
            let instruction = instruction.trim();
            let voice_prompt = voice_prompt.trim();
            if instruction.is_empty() {
                Some(voice_prompt.to_string()).filter(|value| !value.is_empty())
            } else if voice_prompt.is_empty() {
                Some(instruction.to_string()).filter(|value| !value.is_empty())
            } else {
                Some(format!("{voice_prompt}\n\n{instruction}"))
            }
        }
        (Some(value), None) | (None, Some(value)) => {
            let value = value.trim().to_string();
            if value.is_empty() { None } else { Some(value) }
        }
        (None, None) => None,
    }
}

pub fn normalize_speech_format(format: &str) -> Option<String> {
    let normalized = format.trim().to_ascii_lowercase();
    match normalized.as_str() {
        "wav" | "mp3" | "pcm16" => Some(normalized),
        "pcm" => Some("pcm16".to_string()),
        _ => None,
    }
}

#[cfg(any(test, feature = "test-support"))]
pub fn default_speech_output_name(format: &str) -> String {
    format!(
        "speech.{}",
        normalize_speech_format(format)
            .as_deref()
            .unwrap_or(DEFAULT_FORMAT)
    )
}

fn resolve_speech_output_path(
    input: &Value,
    context: &ToolContext,
    output_raw: Option<&str>,
    format: &str,
    configured_output_dir: Option<&PathBuf>,
) -> Result<PathBuf, ToolError> {
    if let Some(output) = output_raw {
        return context.resolve_path(output);
    }

    // Both selected backends have already validated/canonicalized the format.
    let filename = format!("speech.{format}");
    if let Some(output_dir) = optional_str(input, "output_dir")?
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        return Ok(context.resolve_path(output_dir)?.join(filename));
    }

    if let Some(output_dir) = configured_output_dir {
        return Ok(output_dir.join(filename));
    }

    Ok(context.workspace.join(filename))
}

async fn encode_voice_clone_data_uri(
    context: &ToolContext,
    raw_path: &str,
) -> Result<String, ToolError> {
    let plan =
        crate::tools::file::resolve_read_open_plan(context, raw_path, "speech", false, false)
            .await?;
    let display_path = plan.file_path.clone();
    let (bytes, fd_path) = crate::tools::file::open_and_read_verified_bytes(
        plan,
        Some((VOICE_CLONE_MAX_RAW_BYTES + 1) as u64),
        false,
        "failed to read voice clone sample",
    )
    .await?
    .ok_or_else(|| {
        ToolError::execution_failed(format!(
            "failed to read voice clone sample {}: file not found",
            display_path.display()
        ))
    })?;
    if bytes.len() > VOICE_CLONE_MAX_RAW_BYTES {
        return Err(ToolError::invalid_input(format!(
            "voice clone sample exceeds maximum raw size ({} bytes > {} bytes)",
            bytes.len(),
            VOICE_CLONE_MAX_RAW_BYTES
        )));
    }
    let ext_path = if fd_path.extension().is_some() {
        fd_path.as_path()
    } else {
        display_path.as_path()
    };

    voice_clone_data_uri_from_bytes(ext_path, &bytes)
        .map_err(|err| ToolError::invalid_input(err.to_string()))
}

pub fn encode_voice_clone_sample_data_uri(path: &Path) -> anyhow::Result<String> {
    use std::io::Read as _;

    let file = codewhale_util::fs_confined::open_user_read(path)
        .with_context(|| format!("Failed to read voice clone sample {}", path.display()))?;
    let metadata = file
        .metadata()
        .with_context(|| format!("Failed to read voice clone sample {}", path.display()))?;
    if metadata.len() > VOICE_CLONE_MAX_RAW_BYTES as u64 {
        anyhow::bail!(
            "voice clone sample exceeds maximum raw size ({} bytes > {} bytes)",
            metadata.len(),
            VOICE_CLONE_MAX_RAW_BYTES
        );
    }
    let mut bytes = Vec::new();
    file.take((VOICE_CLONE_MAX_RAW_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .with_context(|| format!("Failed to read voice clone sample {}", path.display()))?;
    if bytes.len() > VOICE_CLONE_MAX_RAW_BYTES {
        anyhow::bail!(
            "voice clone sample exceeds maximum raw size ({} bytes > {} bytes)",
            bytes.len(),
            VOICE_CLONE_MAX_RAW_BYTES
        );
    }

    voice_clone_data_uri_from_bytes(path, &bytes)
}

fn voice_clone_mime_for_sample(path: &Path, bytes: &[u8]) -> anyhow::Result<&'static str> {
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match extension.as_str() {
        "mp3" => {
            let valid_mp3 = bytes.starts_with(b"ID3")
                || (bytes.len() >= 2 && bytes[0] == 0xFF && (bytes[1] & 0xE0) == 0xE0);
            if !valid_mp3 {
                anyhow::bail!(
                    "voice clone sample '{}' is not a valid MP3 audio file",
                    path.display()
                );
            }
            Ok("audio/mpeg")
        }
        "wav" => {
            let valid_wav =
                bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WAVE";
            if !valid_wav {
                anyhow::bail!(
                    "voice clone sample '{}' is not a valid WAV audio file",
                    path.display()
                );
            }
            Ok("audio/wav")
        }
        other => {
            anyhow::bail!("unsupported voice clone sample extension '{other}'. Use .mp3 or .wav.");
        }
    }
}

fn voice_clone_data_uri_from_bytes(path: &Path, bytes: &[u8]) -> anyhow::Result<String> {
    if bytes.len() > VOICE_CLONE_MAX_RAW_BYTES {
        anyhow::bail!(
            "voice clone sample exceeds maximum raw size ({} bytes > {} bytes)",
            bytes.len(),
            VOICE_CLONE_MAX_RAW_BYTES
        );
    }
    let mime = voice_clone_mime_for_sample(path, bytes)?;
    let base64_audio = general_purpose::STANDARD.encode(bytes);
    if base64_audio.len() > VOICE_CLONE_BASE64_MAX_BYTES {
        anyhow::bail!(
            "voice clone sample is too large after base64 encoding ({} bytes > 10 MB)",
            base64_audio.len()
        );
    }

    Ok(format!("data:{mime};base64,{base64_audio}"))
}

pub fn describe_speech_voice(voice: &str) -> String {
    if voice.starts_with("data:") {
        "embedded voice clone sample".to_string()
    } else {
        voice.to_string()
    }
}

fn openai_compatible_base_url(base_url: &str) -> String {
    let trimmed = base_url.trim_end_matches('/');
    if trimmed.ends_with("/v1") || trimmed.ends_with("/beta") {
        trimmed.to_string()
    } else {
        format!("{trimmed}/v1")
    }
}

fn check_network_policy(context: &ToolContext, base_url: &str) -> Result<(), ToolError> {
    let Some(decider) = context.network_policy.as_ref() else {
        return Ok(());
    };
    let display_url = openai_compatible_base_url(base_url);
    let Some(host) = host_from_url(&display_url) else {
        return Err(ToolError::invalid_input(format!(
            "invalid speech base URL '{base_url}'"
        )));
    };
    match decider.evaluate(&host, "speech") {
        Decision::Allow => Ok(()),
        Decision::Deny => Err(ToolError::permission_denied(format!(
            "speech network call to '{host}' blocked by network policy"
        ))),
        Decision::Prompt => Err(ToolError::permission_denied(format!(
            "speech network call to '{host}' requires approval; re-run after `/network allow {host}` or set network.default = \"allow\" in config"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn infers_speech_model_from_requested_mode() {
        assert_eq!(infer_speech_model(None, false, false), "mimo-v2.5-tts");
        assert_eq!(
            infer_speech_model(None, false, true),
            "mimo-v2.5-tts-voicedesign"
        );
        assert_eq!(
            infer_speech_model(None, true, false),
            "mimo-v2.5-tts-voiceclone"
        );
        assert_eq!(
            infer_speech_model(Some("mimo-tts"), false, false),
            "mimo-v2.5-tts"
        );
        assert_eq!(
            infer_speech_model(Some("mimo-v2-tts"), false, false),
            "mimo-v2-tts"
        );
    }

    #[test]
    fn combines_voice_prompt_before_instruction() {
        assert_eq!(
            combine_speech_instructions(
                Some("Speak warmly.".to_string()),
                Some("Young Chinese female voice".to_string())
            )
            .as_deref(),
            Some("Young Chinese female voice\n\nSpeak warmly.")
        );
        assert_eq!(
            combine_speech_instructions(Some("  calm  ".to_string()), None).as_deref(),
            Some("calm")
        );
    }

    #[test]
    fn normalizes_documented_speech_formats() {
        assert_eq!(normalize_speech_format("WAV").as_deref(), Some("wav"));
        assert_eq!(normalize_speech_format("pcm16").as_deref(), Some("pcm16"));
        assert_eq!(normalize_speech_format("pcm").as_deref(), Some("pcm16"));
        assert_eq!(normalize_speech_format("flac"), None);
    }

    #[test]
    fn supported_xiaomi_mimo_speech_models_are_tts_only() {
        assert!(
            SUPPORTED_XIAOMI_MIMO_SPEECH_MODELS
                .iter()
                .all(|model| model.to_ascii_lowercase().contains("tts")),
            "model-visible speech list must not include chat-only MiMo models"
        );
        assert!(SUPPORTED_XIAOMI_MIMO_SPEECH_MODELS.contains(&"mimo-v2.5-tts"));
        assert!(!SUPPORTED_XIAOMI_MIMO_SPEECH_MODELS.contains(&"mimo-v2.5-pro"));
        assert!(!SUPPORTED_XIAOMI_MIMO_SPEECH_MODELS.contains(&"mimo-v2.5"));
    }

    #[test]
    fn configured_output_dir_is_used_for_default_tool_output() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let context = ToolContext::new(tmp.path().to_path_buf());
        let configured = tmp.path().join("speech-artifacts");

        let output = resolve_speech_output_path(
            &json!({"text": "hello"}),
            &context,
            None,
            "pcm16",
            Some(&configured),
        )
        .expect("output path");

        assert_eq!(output, configured.join("speech.pcm16"));
    }

    #[test]
    fn displays_openai_compatible_base_url() {
        assert_eq!(
            openai_compatible_base_url("https://api.xiaomimimo.com"),
            "https://api.xiaomimimo.com/v1"
        );
        assert_eq!(
            openai_compatible_base_url("https://api.xiaomimimo.com/v1"),
            "https://api.xiaomimimo.com/v1"
        );
    }

    #[tokio::test]
    async fn minimax_speech_tool_synthesizes_audio_and_preserves_output_on_failure() {
        use wiremock::matchers::{body_json, header, method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let _home = crate::test_support::SealedHome::new();
        let server = MockServer::start().await;
        let workspace = tempfile::tempdir().unwrap();
        let config: codewhale_runtime::config::Config = toml::from_str(&format!(
            "provider = 'minimax'\n[providers.minimax]\napi_key = 'test-key'\nbase_url = '{}/v1'",
            server.uri()
        ))
        .unwrap();
        let tool = SpeechTool::new(Some(CodewhaleClient::new(&config).unwrap()), None);
        let ctx = ToolContext::new(workspace.path());
        let schema = tool.input_schema();
        assert_eq!(schema["properties"]["model"]["default"], "speech-2.8-hd");
        assert!(schema["properties"].get("clone_voice").is_none());
        assert!(
            ["speech", "TTS", "read-aloud"]
                .iter()
                .all(|word| tool.description().contains(word))
        );
        let endpoint = || {
            Mock::given(method("POST"))
                .and(path("/v1/t2a_v2"))
                .and(header("Authorization", "Bearer test-key"))
        };
        endpoint().and(body_json(json!({
            "model":"speech-2.8-hd", "text":"Hello", "stream":false, "output_format":"hex",
            "voice_setting":{"voice_id":"English_expressive_narrator"}, "audio_setting":{"format":"wav"}
        }))).respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "base_resp":{"status_code":0}, "data":{"status":2, "audio":"52494646"}
        }))).expect(1).mount(&server).await;
        let result = tool.execute(json!({"text":"Hello"}), &ctx).await.unwrap();
        let parsed: Value = serde_json::from_str(&result.content).unwrap();
        assert_eq!(parsed["bytes"], 4);
        let output = workspace.path().join("speech.wav");
        assert_eq!(std::fs::read(&output).unwrap(), b"RIFF");
        endpoint().and(body_json(json!({
            "model":"speech-2.8-turbo", "text":"Again", "stream":false, "output_format":"hex",
            "voice_setting":{"voice_id":"English_Graceful_Lady"}, "audio_setting":{"format":"flac"}
        }))).respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "base_resp":{"status_code":2013}, "data":{"status":2,"audio":"00"}
        }))).expect(1).mount(&server).await;
        let error = tool
            .execute(
                json!({"text":"Again", "model":"speech-2.8-turbo",
              "format":"flac", "voice":"English_Graceful_Lady", "output":"speech.wav"}),
                &ctx,
            )
            .await
            .unwrap_err();
        assert!(error.to_string().contains("2013"));
        assert!(
            tool.execute(json!({"text":"Hello","clone_voice":"sample.wav"}), &ctx)
                .await
                .is_err()
        );
        assert_eq!(std::fs::read(output).unwrap(), b"RIFF");
    }

    #[test]
    fn speech_tool_is_auto_approved_but_not_read_only() {
        let tool = SpeechTool::new(None, None);
        assert_eq!(tool.name(), "speech");
        assert_eq!(tool.approval_requirement(), ApprovalRequirement::Auto);
        assert!(!tool.is_read_only());
        let schema = tool.input_schema();
        assert!(schema.to_string().contains("mimo-v2.5-tts-voiceclone"));
        assert!(schema.to_string().contains("pcm16"));
        assert!(schema["properties"].get("stream").is_none());
    }

    #[tokio::test]
    async fn speech_tool_supports_deepseek_tts_and_rejects_clone_or_mp3() {
        use crate::test_support::{EnvVarGuard, lock_test_env};
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/tools/tts"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"RIFF_DEEPSEEK".to_vec()))
            .mount(&server)
            .await;
        let tmp = tempfile::tempdir().expect("tempdir");

        let _lock = lock_test_env();
        let _cli_source = EnvVarGuard::remove(codewhale_config::CLI_API_KEY_SOURCE_ENV);
        let _legacy_cli_source =
            EnvVarGuard::remove(codewhale_config::LEGACY_CLI_API_KEY_SOURCE_ENV);
        let _cli_key = EnvVarGuard::remove(codewhale_config::CLI_API_KEY_ENV);

        let config: codewhale_runtime::config::Config = toml::from_str(&format!(
            "provider = \"deepseek\"\n\n[providers.deepseek]\napi_key = \"ds-speech-key\"\nbase_url = \"{}/v1\"\nmodel = \"deepseek-v4\"\n",
            server.uri()
        ))
        .expect("deepseek config parses");
        let client = CodewhaleClient::new(&config).expect("client");
        let ctx = ToolContext::new(tmp.path().to_path_buf());
        let tool = SpeechTool::new(Some(client), None);

        let schema = tool.input_schema();
        assert!(tool.description().contains("DeepSeek"));
        assert_eq!(
            schema["properties"]["model"]["enum"],
            json!(["deepseek-tts"])
        );
        assert_eq!(
            schema["properties"]["voice"]["enum"],
            json!(["stella", "tide"])
        );
        assert_eq!(
            schema["properties"]["format"]["enum"],
            json!(["wav", "pcm"])
        );
        for bad_key in ["voice_prompt", "instruction", "clone_voice"] {
            assert!(schema["properties"].get(bad_key).is_none());
        }
        assert!(!schema.to_string().contains("mimo"));
        for bad_input in [
            json!({"text":"Hi", "model":"mimo-v2-tts"}),
            json!({"text":"Hi", "clone_voice":"private.wav"}),
            json!({"text":"中".repeat(5_001)}),
        ] {
            assert!(tool.execute(bad_input, &ctx).await.is_err());
        }
        assert!(server.received_requests().await.unwrap().is_empty());
        let result = tool
            .execute(
                json!({"text": "Hello from DeepSeek", "voice": "tide", "model": "deepseek-tts"}),
                &ctx,
            )
            .await
            .expect("deepseek speech tool succeeds");
        assert!(result.success);
        let parsed: Value = serde_json::from_str(&result.content).expect("json");
        assert_eq!(parsed["model"], "deepseek-tts");
        assert_eq!(parsed["voice"], "tide");
        assert_eq!(parsed["format"], "wav");
        assert_eq!(parsed["base_url"], server.uri());
        assert_eq!(
            std::fs::read(tmp.path().join("speech.wav")).unwrap(),
            b"RIFF_DEEPSEEK"
        );

        assert!(
            tool.execute(json!({"text": "Hello", "format": "mp3"}), &ctx)
                .await
                .is_err()
        );
        assert!(
            tool.execute(json!({"text": "Hello", "instruction": "whisper"}), &ctx)
                .await
                .is_err()
        );
    }

    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn speech_clone_voice_refuses_denied_credential_non_audio_and_oversized_samples() {
        use crate::test_support::{EnvVarGuard, lock_test_env};

        let _lock = lock_test_env();
        let workspace = tempfile::tempdir().expect("workspace");
        let ws_canon = workspace.path().canonicalize().expect("canon ws");
        let cw_home = ws_canon.join("cw-home");
        std::fs::create_dir_all(&cw_home).expect("mkdir cw-home");
        let _cw_home_guard = EnvVarGuard::set("CODEWHALE_HOME", &cw_home);
        let _cfg_guard = EnvVarGuard::remove("CODEWHALE_CONFIG_PATH");
        let _legacy_cfg_guard = EnvVarGuard::remove("DEEPSEEK_CONFIG_PATH");

        let valid_wav = b"RIFF\x24\x00\x00\x00WAVEfmt ";
        let valid_mp3 = b"ID3\x03\x00\x00\x00\x00\x00\x00";
        std::fs::write(ws_canon.join(".env"), valid_wav).expect("write .env");
        std::fs::write(cw_home.join("config.toml"), valid_wav).expect("write config.toml");
        std::fs::write(ws_canon.join("spoof.wav"), b"SECRET_KEY=123456\n").expect("write spoof");
        std::fs::write(ws_canon.join("spoof.mp3"), b"NOT_AN_MP3_FILE\n").expect("write spoof mp3");
        std::fs::write(ws_canon.join("ok.wav"), valid_wav).expect("write ok wav");
        std::fs::write(ws_canon.join("ok.mp3"), valid_mp3).expect("write ok mp3");
        let oversized = ws_canon.join("oversized.wav");
        let oversized_file = std::fs::File::create(&oversized).expect("create oversized");
        oversized_file
            .set_len((VOICE_CLONE_MAX_RAW_BYTES + 1) as u64)
            .expect("set_len");
        drop(oversized_file);

        let ctx = ToolContext::new(&ws_canon);
        let env_err = encode_voice_clone_data_uri(&ctx, ".env")
            .await
            .expect_err(".env must be refused");
        assert!(
            matches!(env_err, ToolError::PermissionDenied { .. }),
            "{env_err:?}"
        );

        let trusted_ctx = ToolContext::new(&ws_canon).with_trust_mode(true);
        let cred_err = encode_voice_clone_data_uri(
            &trusted_ctx,
            &cw_home.join("config.toml").to_string_lossy(),
        )
        .await
        .expect_err("credential path must be refused even in trust mode");
        assert!(
            matches!(cred_err, ToolError::PermissionDenied { .. }),
            "{cred_err:?}"
        );

        let spoof_wav_err = encode_voice_clone_data_uri(&ctx, "spoof.wav")
            .await
            .expect_err("non-WAV bytes must be refused");
        assert!(
            matches!(spoof_wav_err, ToolError::InvalidInput { .. })
                && spoof_wav_err.to_string().contains("not a valid WAV"),
            "{spoof_wav_err:?}"
        );

        let spoof_mp3_err = encode_voice_clone_data_uri(&ctx, "spoof.mp3")
            .await
            .expect_err("non-MP3 bytes must be refused");
        assert!(
            matches!(spoof_mp3_err, ToolError::InvalidInput { .. })
                && spoof_mp3_err.to_string().contains("not a valid MP3"),
            "{spoof_mp3_err:?}"
        );

        let ok_wav_uri = encode_voice_clone_data_uri(&ctx, "ok.wav")
            .await
            .expect("valid wav succeeds");
        assert!(ok_wav_uri.starts_with("data:audio/wav;base64,"));
        let ok_mp3_uri = encode_voice_clone_data_uri(&ctx, "ok.mp3")
            .await
            .expect("valid mp3 succeeds");
        assert!(ok_mp3_uri.starts_with("data:audio/mpeg;base64,"));

        let oversized_err = encode_voice_clone_data_uri(&ctx, "oversized.wav")
            .await
            .expect_err("oversized sample must fail before base64");
        assert!(
            matches!(oversized_err, ToolError::InvalidInput { .. })
                && oversized_err
                    .to_string()
                    .contains("exceeds maximum raw size"),
            "{oversized_err:?}"
        );
        let cli_oversized_err = encode_voice_clone_sample_data_uri(&oversized)
            .expect_err("CLI sample encoder must enforce pre-encode cap");
        assert!(
            cli_oversized_err
                .to_string()
                .contains("exceeds maximum raw size"),
            "{cli_oversized_err}"
        );

        let ro_root = tempfile::tempdir().expect("ro_root");
        let ro_wav = ro_root.path().join("ro.wav");
        std::fs::write(&ro_wav, valid_wav).expect("write ro wav");
        let ro_canon = ro_root.path().canonicalize().expect("canon ro");
        let ro_ctx = ToolContext::new(&ws_canon).with_read_only_roots(vec![ro_canon]);
        let ro_err = encode_voice_clone_data_uri(&ro_ctx, &ro_wav.to_string_lossy())
            .await
            .expect_err("speech must not widen onto read_only_roots");
        assert!(matches!(ro_err, ToolError::PathEscape { .. }), "{ro_err:?}");

        #[cfg(unix)]
        {
            let outside = tempfile::tempdir().expect("outside");
            let orig = outside.path().join("orig.wav");
            let linked = outside.path().join("linked.wav");
            std::fs::write(&orig, valid_wav).expect("write orig wav");
            std::fs::hard_link(&orig, &linked).expect("hardlink");
            let link_err = encode_voice_clone_data_uri(&trusted_ctx, &linked.to_string_lossy())
                .await
                .expect_err("outside hardlink must be refused");
            assert!(
                matches!(link_err, ToolError::PermissionDenied { .. }),
                "{link_err:?}"
            );
        }
    }
}

#[cfg(test)]
#[path = "speech_host_tests.rs"]
mod speech_host_tests;
#[cfg(any(test, feature = "test-support"))]
#[path = "speech_host_test_support.rs"]
pub mod test_support;
