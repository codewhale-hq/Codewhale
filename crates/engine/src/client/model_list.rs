use serde::Deserialize;
use serde_json::Value;

const NON_CHAT_KINDS: &[&str] = &[
    "3d",
    "asr",
    "audio",
    "embedding",
    "embeddings",
    "image",
    "moderation",
    "music",
    "rerank",
    "reranker",
    "speech",
    "stt",
    "transcription",
    "tts",
    "video",
];

#[derive(Debug, Deserialize)]
pub(super) struct ModelsListResponse {
    pub(super) data: Vec<ModelListItem>,
}

#[derive(Debug, Deserialize)]
pub(super) struct ModelListItem {
    pub(super) id: String,
    #[serde(default)]
    pub(super) owned_by: Option<String>,
    #[serde(default)]
    pub(super) created: Option<u64>,
    #[serde(default)]
    category: Value,
    #[serde(default)]
    kind: Value,
    #[serde(default)]
    output_modalities: Value,
}

impl ModelListItem {
    pub(super) fn is_chat_capable(&self) -> bool {
        let labelled_non_chat = [&self.category, &self.kind].into_iter().any(|label| {
            label.as_str().is_some_and(|label| {
                let label = label.trim().to_ascii_lowercase();
                NON_CHAT_KINDS.contains(&label.as_str())
            })
        });
        let modalities: Vec<&str> = self
            .output_modalities
            .as_array()
            .map(|items| items.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let text_free = !modalities.is_empty()
            && !modalities
                .iter()
                .any(|modality| modality.trim().eq_ignore_ascii_case("text"));
        !labelled_non_chat && !text_free
    }
}

#[cfg(test)]
mod tests {
    use super::super::parse_models_response;
    use serde_json::json;

    fn listed(rows: serde_json::Value) -> Vec<String> {
        parse_models_response(&json!({ "object": "list", "data": rows }).to_string())
            .expect("model list parses")
            .into_iter()
            .map(|model| model.id)
            .collect()
    }

    #[test]
    fn rows_the_provider_marks_as_media_stay_out_of_the_picker() {
        assert_eq!(
            listed(json!([
                { "id": "nodecode-cyber-v1", "kind": "chat" },
                { "id": "nodecode-decide-v1", "kind": "chat" },
                { "id": "nodecode-image-v1", "kind": "image", "context_length": null },
                { "id": "vendor/chat", "category": "text", "output_modalities": ["text"] },
                { "id": "vendor/image", "category": "image", "output_modalities": ["image", "text"] },
                { "id": "vendor/video", "output_modalities": ["video"] },
            ])),
            ["nodecode-cyber-v1", "nodecode-decide-v1", "vendor/chat"]
        );
    }

    #[test]
    fn unknown_labels_and_shapes_keep_every_model() {
        assert_eq!(
            listed(json!([
                { "id": "a-plain" },
                { "id": "b-reasoning", "category": "reasoning" },
                { "id": "c-llm", "kind": "llm" },
                { "id": "d-list", "category": ["text", "code"], "kind": 7 },
                { "id": "e-null", "category": null, "kind": null, "output_modalities": null },
                { "id": "f-empty", "category": "", "output_modalities": [] },
                { "id": "g-string", "output_modalities": "text" },
            ])),
            [
                "a-plain",
                "b-reasoning",
                "c-llm",
                "d-list",
                "e-null",
                "f-empty",
                "g-string"
            ]
        );
    }
}
