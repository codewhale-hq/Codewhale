use std::collections::{HashMap, HashSet};
use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use codewhale_runtime::artifacts::{is_valid_session_id, write_session_relative_immutable};
use codewhale_runtime::hashing::sha256_hex;
use serde_json::{Map, Value};

use super::ToolResultContentBlock;

const INLINE_URI_OMITTED: &str = "[MCP inline resource URI omitted]";
const MAX_ITEMS: usize = 8;
const MAX_BYTES: usize = 8 * 1024 * 1024;

pub(super) struct Retention<'a> {
    session: Option<&'a str>,
    failed: bool,
    items: usize,
    remaining: usize,
    encoded: Vec<String>,
    receipts: HashSet<String>,
}

impl<'a> Retention<'a> {
    pub(super) fn new(session: Option<&'a str>, result: &Value) -> Self {
        Self {
            session: session.filter(|id| {
                !id.eq_ignore_ascii_case("workspace") && id.len() <= 255 && is_valid_session_id(id)
            }),
            failed: !matches!(result.get("isError"), None | Some(Value::Bool(false))),
            items: 0,
            remaining: MAX_BYTES,
            encoded: Vec::new(),
            receipts: HashSet::new(),
        }
    }

    pub(super) fn has_payloads(&self) -> bool {
        self.items != 0
    }

    pub(super) fn audio(&mut self, object: &mut Map<String, Value>) {
        let data = object.remove("data").unwrap_or(Value::Null);
        let receipt = self.receipt(data, "audio payload", object.get("mimeType"));
        object.insert("data".into(), receipt);
    }

    pub(super) fn resource(&mut self, object: &mut Map<String, Value>) {
        for key in ["uri", "uriTemplate", "uri_template"] {
            if let Some(Value::String(uri)) = object.get_mut(key)
                && uri
                    .trim_start()
                    .get(..5)
                    .is_some_and(|scheme| scheme.eq_ignore_ascii_case("data:"))
            {
                let mut data = std::mem::replace(uri, INLINE_URI_OMITTED.into());
                if let Some((header, _)) = data.split_once(',')
                    && header
                        .rsplit(';')
                        .next()
                        .is_some_and(|v| v.eq_ignore_ascii_case("base64"))
                {
                    data.drain(..=header.len());
                }
                self.encoded.push(data);
            }
        }
        if let Some(blob) = object.get_mut("blob") {
            *blob = self.receipt(blob.take(), "embedded resource blob", None);
        }
    }

    fn receipt(&mut self, value: Value, label: &str, mime: Option<&Value>) -> Value {
        self.items += 1;
        if self.items > MAX_ITEMS {
            if let Value::String(data) = value {
                self.encoded.push(data);
            }
            return if self.items == MAX_ITEMS + 1 {
                self.record_receipt(format!(
                    "[Additional MCP binary items not saved. Limit is {MAX_ITEMS} per result.]"
                ))
            } else {
                Value::Null
            };
        }
        let outcome = match value {
            Value::String(data) if !data.is_empty() => {
                let outcome = self.save(&data, mime.and_then(Value::as_str));
                self.encoded.push(data);
                outcome
            }
            _ => Err("missing or empty data"),
        };
        self.record_receipt(match outcome {
            Ok((path, size)) => format!(
                "[MCP {label} saved locally under Codewhale home at {path} ({size} bytes).]"
            ),
            Err(reason) => {
                format!("[MCP {label} removed from text output. File not saved ({reason}).]")
            }
        })
    }

    fn record_receipt(&mut self, text: String) -> Value {
        self.receipts.insert(text.clone());
        Value::String(text)
    }

    fn save(&mut self, encoded: &str, mime: Option<&str>) -> Result<(String, usize), &'static str> {
        if self.failed {
            return Err("tool did not report success");
        }
        let session = self.session.ok_or("no active session")?;
        let over_limit = "8 MiB binary limit per result";
        if encoded.len() > self.remaining.div_ceil(3) * 4 {
            return Err(over_limit);
        }
        let decoder = if encoded.ends_with('=') {
            STANDARD
        } else {
            STANDARD_NO_PAD
        };
        let bytes = decoder.decode(encoded).map_err(|_| "invalid base64")?;
        if bytes.is_empty() {
            return Err("empty data");
        }
        self.remaining = self.remaining.checked_sub(bytes.len()).ok_or(over_limit)?;
        let ext = match mime {
            Some("audio/wav" | "audio/x-wav" | "audio/wave")
                if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WAVE") =>
            {
                "wav"
            }
            Some("audio/flac") if bytes.starts_with(b"fLaC") => "flac",
            Some("audio/ogg") if bytes.starts_with(b"OggS") => "ogg",
            Some("audio/mpeg") if bytes.starts_with(b"ID3") => "mp3",
            _ => "bin",
        };
        let relative = format!("mcp-media/{}.{ext}", sha256_hex(&bytes));
        write_session_relative_immutable(session, Path::new(&relative), &bytes)
            .map_err(|_| "session storage unavailable")?;
        Ok((format!("sessions/{session}/{relative}"), bytes.len()))
    }

    pub(super) fn redact_copies(&self, value: &mut Value, images: &[ToolResultContentBlock]) {
        let copies = self
            .encoded
            .iter()
            .map(String::as_str)
            .chain(
                images
                    .iter()
                    .map(|ToolResultContentBlock::Image { data, .. }| data.as_str()),
            )
            .filter(|data| !data.is_empty())
            .collect::<HashSet<_>>();
        if copies.is_empty() {
            return;
        }
        let mut prefixes: HashMap<&[u8], Vec<&str>> = HashMap::new();
        for &encoded in &copies {
            if let Some(prefix) = encoded.as_bytes().get(..2) {
                prefixes.entry(prefix).or_default().push(encoded);
            }
        }
        for patterns in prefixes.values_mut() {
            patterns.sort_unstable_by_key(|pattern| std::cmp::Reverse(pattern.len()));
        }
        BinaryCopies {
            copies,
            prefixes,
            receipts: &self.receipts,
        }
        .redact(value);
    }
}

struct BinaryCopies<'a> {
    copies: HashSet<&'a str>,
    prefixes: HashMap<&'a [u8], Vec<&'a str>>,
    receipts: &'a HashSet<String>,
}

impl BinaryCopies<'_> {
    fn redact(&self, value: &mut Value) {
        match value {
            Value::Object(object) => {
                for (key, item) in object {
                    if key == "type"
                        && matches!(
                            item.as_str(),
                            Some("text" | "image" | "audio" | "resource" | "resource_link")
                        )
                    {
                        continue;
                    }
                    self.redact(item);
                }
            }
            Value::Array(items) => {
                for item in items {
                    self.redact(item);
                }
            }
            Value::String(text) => self.redact_text(text),
            _ => {}
        }
    }

    fn redact_text(&self, text: &mut String) {
        const OMITTED: &str = "[MCP binary copy omitted]";
        if matches!(
            text.as_str(),
            super::MCP_IMAGE_TEXT_PLACEHOLDER | INLINE_URI_OMITTED
        ) || (text.starts_with('[') && self.receipts.contains(text.as_str()))
        {
            return;
        }
        if self.copies.contains(text.as_str()) {
            *text = OMITTED.into();
            return;
        }
        let mut budget = text.len().saturating_mul(32);
        let mut until = 0;
        let mut clean = String::new();
        for (start, _) in text.char_indices() {
            if start < until {
                continue;
            }
            let rest = &text[start..];
            let Some(patterns) = rest
                .as_bytes()
                .get(..2)
                .and_then(|prefix| self.prefixes.get(prefix))
            else {
                continue;
            };
            let first = patterns.partition_point(|pattern| pattern.len() > rest.len());
            for &encoded in &patterns[first..] {
                let Some(remaining) = budget.checked_sub(encoded.len()) else {
                    *text = OMITTED.into();
                    return;
                };
                budget = remaining;
                if !rest.starts_with(encoded) {
                    continue;
                }
                let end = start + encoded.len();
                if encoded.len() < 12
                    && !encoded.ends_with('=')
                    && (text.as_bytes()[..start]
                        .last()
                        .is_some_and(u8::is_ascii_alphanumeric)
                        || text
                            .as_bytes()
                            .get(end)
                            .is_some_and(u8::is_ascii_alphanumeric))
                {
                    continue;
                }
                clean.push_str(&text[until..start]);
                clean.push('…');
                until = end;
                break;
            }
        }
        if until != 0 {
            clean.push_str(&text[until..]);
            *text = clean;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::registry::mcp_result_to_bounded_rich_tool_result_for_session as convert;
    use crate::tools::spec::{ToolContext, ToolSpec};
    use crate::tools::tool_result_retrieval::RetrieveToolResultTool;
    use codewhale_runtime::artifacts::{
        TEST_ARTIFACT_SESSIONS_GUARD, set_test_artifact_sessions_root,
    };
    use serde_json::json;
    use std::{fs, path::PathBuf};

    struct ResetRoot(Option<PathBuf>);

    impl Drop for ResetRoot {
        fn drop(&mut self) {
            set_test_artifact_sessions_root(self.0.take());
        }
    }

    fn with_root<F: Future<Output = ()>>(run: impl FnOnce(PathBuf) -> F) {
        let _guard = TEST_ARTIFACT_SESSIONS_GUARD.lock().unwrap();
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("sessions");
        let _reset = ResetRoot(set_test_artifact_sessions_root(Some(root.clone())));
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(run(root));
    }

    #[test]
    fn mirrored_images_remain_only_in_the_typed_result() {
        let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGP4z8DwHwAFAAH/iZk9HQAAAABJRU5ErkJggg==";
        let mut payload = json!({
            "content": [
                {"type":"image","mimeType":"image/png","data":png},
                {"type":"text","text":format!("é data:image/png;base64,{png} done")}
            ],
            "structuredContent":{"copy":png,"other":[{"data":format!("[MCP {png}]"),"n":7}]}
        });
        let rich = super::super::mcp_result_to_bounded_rich_tool_result(payload.clone());
        assert!(!rich.content.contains(png));
        let result: Value = serde_json::from_str(&rich.content).unwrap();
        assert_eq!(
            result["content"][0]["data"],
            super::super::MCP_IMAGE_TEXT_PLACEHOLDER
        );
        assert_eq!(
            result["content"][1]["text"],
            "é data:image/png;base64,… done"
        );
        assert_eq!(
            result["structuredContent"]["copy"],
            "[MCP binary copy omitted]"
        );
        assert_eq!(result["structuredContent"]["other"][0]["n"], 7);
        assert!(
            matches!(rich.content_blocks.as_slice(), [ToolResultContentBlock::Image {data,..}] if data==png)
        );
        payload["isError"] = true.into();
        let error = super::super::mcp_result_to_bounded_rich_tool_result(payload);
        assert_eq!(error.content, "é data:image/png;base64,… done");
        assert!(!error.success);
    }

    #[test]
    fn retention_limit_does_not_limit_scrubbing() {
        let overflow = STANDARD.encode(b"after the limit");
        let inline = STANDARD.encode(b"inline resource bytes");
        let mut content = (0..MAX_ITEMS)
            .map(|i| json!({"type":"audio","data":STANDARD.encode([i as u8])}))
            .collect::<Vec<_>>();
        content.push(json!({"type":"audio","data":overflow}));
        content.push(json!({"type":"text","text":format!("before{overflow}after")}));
        let payload = json!({
            "content":content,
            "contents":[{"uri":format!("data:application/octet-stream;base64,{inline}"),"blob":"YWJj"}],
            "structuredContent":{"overflow":overflow,"inline":inline,"nested":["copy YWJj", "safe"]}
        });
        let rich = super::super::mcp_result_to_bounded_rich_tool_result(payload);
        assert!(!rich.content.contains(&overflow));
        assert!(!rich.content.contains(&inline));
        assert!(!rich.content.contains("YWJj"));
        assert!(rich.content.contains("before…after"));
        assert!(
            rich.content
                .contains("Additional MCP binary items not saved")
        );
        assert!(rich.content.contains("safe"));
    }

    #[test]
    fn scoped_binary_results_are_local_only_and_never_inline() {
        with_root(|root| async move {
            let wav = b"RIFF\x04\x00\x00\x00WAVE";
            let audio = STANDARD.encode(wav);
            let blob = STANDARD.encode(b"embedded bytes");
            let other = STANDARD_NO_PAD.encode(b"read bytes");
            let payload = json!({
                "content": [
                    {"type":"audio","mimeType":"audio/wav","data":audio},
                    {"type":"resource","resource":{
                        "uri": format!("data:image/png;base64,{blob}"), "blob":blob, "mimeType":"image/png"
                    }},
                    {"type":"text","text":"ordinary text"}
                ],
                "contents":[
                    {"uri":"file:///../../unsafe.exe","mimeType":"../../foo.exe","blob":other},
                    {"uri":"mem://text","text":"normal resource"}
                ],
                "structuredContent":{"mirror":audio, "other":format!("copy {blob}")},
                "isError":false
            });
            let result = convert(payload.clone(), Some("mcp_owner")).await;
            assert!(result.result.success);
            assert!(result.content_blocks.is_empty());
            assert!(result.result.metadata.is_none());
            let text = &result.result.content;
            for hidden in [&audio, &blob, &other, &root.display().to_string()] {
                assert!(!text.contains(hidden.as_str()));
            }
            let output: Value = serde_json::from_str(text).unwrap();
            assert_eq!(output["content"][2]["text"], "ordinary text");
            assert_eq!(output["contents"][1]["text"], "normal resource");
            let context = ToolContext::new(&root).with_state_namespace("mcp_owner");
            for (bytes, ext) in [
                (wav.as_slice(), "wav"),
                (b"embedded bytes".as_slice(), "bin"),
                (b"read bytes".as_slice(), "bin"),
            ] {
                let relative = format!("mcp_owner/mcp-media/{}.{ext}", sha256_hex(bytes));
                assert!(text.contains(&format!("sessions/{relative}")));
                let path = root.join(&relative);
                assert_eq!(fs::read(&path).unwrap(), bytes);
                for mode in ["bytes", "summary"] {
                    assert!(
                        RetrieveToolResultTool
                            .execute(json!({"ref":path, "mode":mode}), &context)
                            .await
                            .is_err()
                    );
                }
            }
            assert!(!root.join("mcp_owner/artifacts").exists());
            let replay = convert(payload, Some("mcp_owner")).await;
            assert_eq!(replay.result.content, *text);
        });
    }

    #[test]
    fn unavailable_storage_and_failed_calls_never_claim_a_file() {
        with_root(|root| async move {
            let encoded = STANDARD.encode(b"private payload");
            let payload = json!({"content":[{"type":"audio","data":encoded}]});
            for session in [None, Some("workspace"), Some(""), Some("../outside")] {
                let output = convert(payload.clone(), session).await;
                assert!(output.content.contains("no active session"));
                assert!(!output.content.contains(&encoded));
            }
            let mut failed = payload.clone();
            failed["isError"] = true.into();
            failed["content"]
                .as_array_mut()
                .unwrap()
                .push(json!({"type":"text","text":"upstream failure"}));
            let output = convert(failed, Some("mcp_unavailable")).await;
            assert!(!output.success);
            assert!(output.content.contains("upstream failure"));
            assert!(output.content.contains("not saved"));
            assert!(!output.content.contains(&encoded));
            let malformed = json!({"content":[
                {"type":"audio","data":"invalid!!"},
                {"type":"audio"},
                {"type":"resource","resource":{"blob":false}}
            ]});
            let output = convert(malformed, Some("mcp_unavailable")).await;
            assert!(output.content.contains("invalid base64"));
            assert!(output.content.contains("missing or empty data"));
            assert!(!output.content.contains("invalid!!"));
            let dir = root.join("mcp_unavailable/mcp-media");
            assert!(!dir.exists());
            fs::create_dir_all(&dir).unwrap();
            let collision = dir.join(format!("{}.bin", sha256_hex(b"private payload")));
            fs::write(&collision, b"keep").unwrap();
            let output = convert(payload, Some("mcp_unavailable")).await;
            assert!(output.content.contains("storage unavailable"));
            assert!(!output.content.contains("sessions/"));
            assert_eq!(fs::read(collision).unwrap(), b"keep");
        });
    }

    #[test]
    fn binary_receipts_share_item_and_byte_limits() {
        with_root(|root| async move {
            let payload = json!({
                "contents": (0..MAX_ITEMS+3).map(|i| json!({"blob":STANDARD.encode([i as u8])})).collect::<Vec<_>>()
            });
            let result = convert(payload, Some("mcp_limit")).await;
            assert!(
                result
                    .content
                    .contains("Additional MCP binary items not saved")
            );
            let dir = root.join("mcp_limit/mcp-media");
            assert_eq!(fs::read_dir(dir).unwrap().count(), MAX_ITEMS);
            let mut media = Retention::new(Some("mcp_limit"), &Value::Null);
            media.remaining = 4;
            media.save("YWJj", None).unwrap();
            assert!(media.save("YWI=", None).unwrap_err().contains("8 MiB"));
            assert!(media.save("abcdefgh", None).unwrap_err().contains("8 MiB"));
            assert_eq!(media.remaining, 1);
        });
    }

    #[cfg(unix)]
    #[test]
    fn media_parent_link_cannot_redirect_storage() {
        with_root(|root| async move {
            let outside = root.parent().unwrap().join("outside");
            let session = root.join("mcp_link");
            fs::create_dir_all(&outside).unwrap();
            fs::create_dir_all(&session).unwrap();
            std::os::unix::fs::symlink(&outside, session.join("mcp-media")).unwrap();
            let payload = json!({"contents":[{"uri":"mem://one","blob":"YWJj"}]});
            let result = convert(payload, Some("mcp_link")).await;
            assert!(result.content.contains("storage unavailable"));
            assert!(!result.content.contains("YWJj"));
            assert!(!result.content.contains("sessions/"));
            assert!(fs::read_dir(outside).unwrap().next().is_none());
        });
    }
}
