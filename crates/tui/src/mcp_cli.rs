use anyhow::{Context, Result, bail};
use base64::Engine as _;
use serde_json::Value;
use std::io::Read;
use std::path::{Path, PathBuf};

pub(crate) async fn parse_mcp_call_arguments<R: Read>(
    arguments: Option<&str>,
    args_file: Option<&Path>,
    mut stdin_reader: R,
) -> Result<Value> {
    if arguments.is_some() && args_file.is_some() {
        bail!("Specify either positional ARGUMENTS or --args-file, not both");
    }

    let raw = if let Some(path) = args_file {
        if path == Path::new("-") {
            let mut buf = String::new();
            stdin_reader
                .read_to_string(&mut buf)
                .context("Failed to read MCP tool arguments from stdin")?;
            buf
        } else {
            tokio::fs::read_to_string(path).await.with_context(|| {
                format!("Failed to read MCP tool arguments from {}", path.display())
            })?
        }
    } else if let Some(inline) = arguments {
        inline.to_string()
    } else {
        return Ok(serde_json::json!({}));
    };

    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(serde_json::json!({}));
    }

    let parsed: Value =
        serde_json::from_str(trimmed).context("MCP tool arguments must be valid JSON")?;
    if !parsed.is_object() {
        bail!("MCP tool arguments must be a JSON object");
    }
    Ok(parsed)
}

pub(crate) async fn render_mcp_call_result(
    result: &Value,
    json_mode: bool,
    temp_dir: &Path,
) -> Result<(String, bool)> {
    let is_error = result
        .get("isError")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    if json_mode {
        let rendered = serde_json::to_string_pretty(result)
            .context("Failed to serialize MCP tool result as JSON")?;
        return Ok((rendered, is_error));
    }

    let Some(blocks) = result.get("content").and_then(Value::as_array) else {
        let rendered =
            serde_json::to_string_pretty(result).context("Failed to serialize MCP tool result")?;
        return Ok((rendered, is_error));
    };

    let mut lines = Vec::new();
    for (idx, block) in blocks.iter().enumerate() {
        let kind = block.get("type").and_then(Value::as_str).unwrap_or("");
        match kind {
            "text" => {
                if let Some(text) = block.get("text").and_then(Value::as_str) {
                    lines.push(text.to_string());
                }
            }
            "image" | "audio" => {
                let mime = block
                    .get("mimeType")
                    .or_else(|| block.get("mime_type"))
                    .and_then(Value::as_str)
                    .unwrap_or("application/octet-stream");
                if let Some(encoded) = block.get("data").and_then(Value::as_str) {
                    let path = save_binary_attachment(temp_dir, kind, idx, mime, encoded).await?;
                    lines.push(format!("[saved {mime} -> {}]", path.display()));
                } else {
                    lines.push(format!("[{kind} {mime} (no data)]"));
                }
            }
            "resource" => {
                if let Some(resource) = block.get("resource") {
                    if let Some(text) = resource.get("text").and_then(Value::as_str) {
                        lines.push(text.to_string());
                    } else if let Some(blob) = resource.get("blob").and_then(Value::as_str) {
                        let mime = resource
                            .get("mimeType")
                            .or_else(|| resource.get("mime_type"))
                            .and_then(Value::as_str)
                            .unwrap_or("application/octet-stream");
                        let path =
                            save_binary_attachment(temp_dir, "resource", idx, mime, blob).await?;
                        lines.push(format!("[saved {mime} -> {}]", path.display()));
                    } else if let Some(uri) = resource.get("uri").and_then(Value::as_str) {
                        lines.push(format!("[resource {uri}]"));
                    }
                }
            }
            _ => {
                lines.push(serde_json::to_string_pretty(block)?);
            }
        }
    }

    if let Some(structured) = result.get("structuredContent")
        && lines.is_empty()
    {
        lines.push(serde_json::to_string_pretty(structured)?);
    }

    Ok((lines.join("\n"), is_error))
}

fn extension_for_mime(mime: &str) -> &'static str {
    let base = mime.split(';').next().unwrap_or("").trim();
    match base {
        "image/png" => "png",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "image/svg+xml" => "svg",
        "audio/wav" | "audio/x-wav" => "wav",
        "audio/mpeg" | "audio/mp3" => "mp3",
        "audio/ogg" => "ogg",
        "application/pdf" => "pdf",
        "application/json" => "json",
        "text/plain" => "txt",
        _ => "bin",
    }
}

async fn save_binary_attachment(
    temp_dir: &Path,
    kind: &str,
    index: usize,
    mime: &str,
    base64_data: &str,
) -> Result<PathBuf> {
    let compact: Vec<u8> = base64_data
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&compact)
        .with_context(|| format!("Failed to decode base64 {kind} attachment"))?;
    let out_dir = temp_dir.join("codewhale-mcp");
    tokio::fs::create_dir_all(&out_dir)
        .await
        .with_context(|| format!("Failed to create {}", out_dir.display()))?;
    let safe_kind: String = kind
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .collect();
    let prefix = if safe_kind.is_empty() {
        "blob"
    } else {
        safe_kind.as_str()
    };
    let ext = extension_for_mime(mime);
    let filename = format!("{prefix}-{}-{index}.{ext}", uuid::Uuid::new_v4().simple());
    let path = out_dir.join(filename);
    tokio::fs::write(&path, &bytes)
        .await
        .with_context(|| format!("Failed to write {}", path.display()))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[tokio::test]
    async fn parse_arguments_defaults_to_empty_object() {
        let parsed = parse_mcp_call_arguments(None, None, Cursor::new(Vec::<u8>::new()))
            .await
            .expect("default args");
        assert_eq!(parsed, serde_json::json!({}));
    }

    #[tokio::test]
    async fn parse_arguments_rejects_inline_and_file_together() {
        let err = parse_mcp_call_arguments(
            Some("{}"),
            Some(Path::new("-")),
            Cursor::new(Vec::<u8>::new()),
        )
        .await
        .expect_err("must reject both");
        assert!(err.to_string().contains("not both"), "{err}");
    }

    #[tokio::test]
    async fn parse_arguments_reads_stdin_and_file_and_rejects_non_object() {
        let from_stdin = parse_mcp_call_arguments(
            None,
            Some(Path::new("-")),
            Cursor::new(br#"{"query":"rust"}"#.to_vec()),
        )
        .await
        .expect("stdin json");
        assert_eq!(from_stdin, serde_json::json!({"query": "rust"}));

        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("args.json");
        std::fs::write(&file, r#"{"limit":5}"#).expect("write args");
        let from_file = parse_mcp_call_arguments(None, Some(&file), Cursor::new(Vec::<u8>::new()))
            .await
            .expect("file json");
        assert_eq!(from_file, serde_json::json!({"limit": 5}));

        let err = parse_mcp_call_arguments(Some("[1, 2]"), None, Cursor::new(Vec::<u8>::new()))
            .await
            .expect_err("non-object must fail");
        assert!(err.to_string().contains("JSON object"), "{err}");
    }

    #[tokio::test]
    async fn render_result_writes_binary_attachments_and_propagates_is_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        let payload = base64::engine::general_purpose::STANDARD.encode(b"\x89PNG\r\n");
        let result = serde_json::json!({
            "isError": true,
            "content": [
                { "type": "text", "text": "boom" },
                { "type": "image", "mimeType": "image/png", "data": payload }
            ]
        });

        let (rendered, is_error) = render_mcp_call_result(&result, false, dir.path())
            .await
            .expect("render");
        assert!(is_error);
        assert!(rendered.contains("boom"), "{rendered}");
        assert!(rendered.contains("[saved image/png -> "), "{rendered}");
        assert!(rendered.contains(".png]"), "{rendered}");

        let saved_dir = dir.path().join("codewhale-mcp");
        let entries: Vec<_> = std::fs::read_dir(&saved_dir)
            .expect("saved dir")
            .filter_map(Result::ok)
            .collect();
        assert_eq!(entries.len(), 1);
        assert_eq!(
            std::fs::read(entries[0].path()).expect("read saved"),
            b"\x89PNG\r\n"
        );
    }
}
