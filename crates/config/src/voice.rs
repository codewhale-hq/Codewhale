use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum TtsBackend {
    #[default]
    Auto,
    Deepseek,
    XiaomiMimo,
    Os,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum AsrBackend {
    #[default]
    Auto,
    Deepseek,
    XiaomiMimo,
    Groq,
    LocalTiny,
    LocalWhisper,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct VoiceConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tts: Option<TtsBackend>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asr: Option<AsrBackend>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tts_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tts_voice: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asr_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
}

impl VoiceConfig {
    pub fn selected_tts(&self) -> TtsBackend {
        self.tts.unwrap_or_default()
    }

    pub fn selected_asr(&self) -> AsrBackend {
        self.asr.unwrap_or_default()
    }

    pub fn layer(base: Option<Self>, over: Option<Self>) -> Option<Self> {
        match (base, over) {
            (Some(base), Some(over)) => Some(over.layered_over(base)),
            (base, over) => over.or(base),
        }
    }

    pub fn layered_over(self, base: Self) -> Self {
        let tts_changed = self.tts.is_some_and(|tts| Some(tts) != base.tts);
        let asr_changed = self.asr.is_some_and(|asr| Some(asr) != base.asr);
        Self {
            tts: self.tts.or(base.tts),
            asr: self.asr.or(base.asr),
            tts_model: if tts_changed {
                self.tts_model
            } else {
                self.tts_model.or(base.tts_model)
            },
            tts_voice: if tts_changed {
                self.tts_voice
            } else {
                self.tts_voice.or(base.tts_voice)
            },
            asr_model: if asr_changed {
                self.asr_model
            } else {
                self.asr_model.or(base.asr_model)
            },
            language: self.language.or(base.language),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layering_keeps_unset_fields_and_drops_models_of_a_replaced_backend() {
        let root = VoiceConfig {
            tts: Some(TtsBackend::Os),
            tts_voice: Some("Samantha".into()),
            asr: Some(AsrBackend::Groq),
            asr_model: Some("whisper-large-v3".into()),
            language: Some("es".into()),
            ..Default::default()
        };
        let profile = VoiceConfig {
            asr: Some(AsrBackend::Groq),
            ..Default::default()
        };
        let layered = profile.layered_over(root.clone());
        assert_eq!(layered.tts, Some(TtsBackend::Os));
        assert_eq!(layered.tts_voice.as_deref(), Some("Samantha"));
        assert_eq!(layered.asr_model.as_deref(), Some("whisper-large-v3"));

        let profile = VoiceConfig {
            tts: Some(TtsBackend::Deepseek),
            asr: Some(AsrBackend::LocalWhisper),
            ..Default::default()
        };
        let layered = profile.layered_over(root);
        assert_eq!(layered.tts, Some(TtsBackend::Deepseek));
        assert_eq!(layered.tts_voice, None);
        assert_eq!(layered.asr, Some(AsrBackend::LocalWhisper));
        assert_eq!(layered.asr_model, None);
        assert_eq!(layered.language.as_deref(), Some("es"));
        assert_eq!(VoiceConfig::default().selected_tts(), TtsBackend::Auto);
    }
}
