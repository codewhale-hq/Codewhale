use super::*;
use sha2::{Digest, Sha256};
use std::io::Read;

pub(super) enum Source {
    Buffered(Vec<u8>, PathBuf, String),
    Window { result: ToolResult, hash: String },
}

pub(super) struct Range {
    pub offset: usize,
    pub limit: Option<usize>,
    pub skip_chars: usize,
    pub max_bytes: usize,
}

struct Collector {
    line: usize,
    column: usize,
    content: String,
    last_lf: bool,
    range: Range,
}

impl Collector {
    fn feed(&mut self, text: &str) {
        for part in text.split_inclusive('\n') {
            self.last_lf = part.ends_with('\n');
            if self.line >= self.range.offset.max(1)
                && self.line - self.range.offset.max(1)
                    < self.range.limit.unwrap_or(READ_LIMIT_LINES)
            {
                let line = part.strip_suffix('\n').unwrap_or(part);
                let end = self
                    .range
                    .skip_chars
                    .saturating_add(READ_MAX_LINE_CHARS + 2);
                if self.column < end {
                    for ch in line.chars() {
                        if self.column >= self.range.skip_chars {
                            self.content.push(ch);
                        }
                        self.column += 1;
                        if self.column >= end {
                            break;
                        }
                    }
                }
                if self.last_lf {
                    self.content.push('\n');
                }
            }
            if self.last_lf {
                self.line += 1;
                self.column = 0;
            }
        }
    }

    fn finish(self, size: u64, hash: String) -> Result<Source, ToolError> {
        let line_count = self.line - usize::from(self.last_lf);
        let first = self.range.offset.max(1);
        if first > line_count {
            return Err(ToolError::execution_failed(format!(
                "Offset {first} is beyond end of file ({line_count} lines total)"
            )));
        }
        let available = line_count - first + 1;
        let selected_lines = self.range.limit.unwrap_or(READ_LIMIT_LINES).min(available);
        let mut window = contract_read_window(
            &self.content,
            first,
            selected_lines,
            selected_lines < available || self.last_lf,
            self.range.max_bytes,
            0,
        );
        if let Some((_, column)) = &mut window.continue_at {
            *column = column.saturating_add(self.range.skip_chars);
        }
        let truncated =
            window.truncated_by_bytes || window.line_truncated || selected_lines < available;
        let mut content = if window.shown_lines == 0 {
            format!("[lines 0-0 of {line_count} | {size} bytes | truncated={truncated}]")
        } else {
            let last = first + window.shown_lines - 1;
            format!(
                "[lines {first}-{last} of {line_count} | {size} bytes | truncated={truncated}]\n{}",
                window.content
            )
        };
        let continuation = ReadContinuation {
            window: &window,
            first_line: first,
            selected_lines,
            line_count,
            explicit_limit: self.range.limit.is_some(),
            hash: &hash,
        };
        content.push_str(&continuation.footer().unwrap_or_default());
        let metadata = json!({"evidence_routing":"inline","size":size,"line_count":line_count,"content_hash":hash,"truncated":truncated,"read_budget_bytes":content.len()});
        Ok(Source::Window {
            result: ToolResult::success(content).with_metadata(metadata),
            hash,
        })
    }
}

pub(super) fn read(
    file: &mut fs::File,
    plan: &ReadOpenPlan,
    metadata: &fs::Metadata,
    range: Range,
    cancel: Option<&CancellationToken>,
) -> Result<Source, ToolError> {
    let mut collector = Collector {
        line: 1,
        column: 0,
        content: String::new(),
        last_lf: false,
        range,
    };
    let mut hasher = Sha256::new();
    let mut bytes = vec![0; 64 * 1024];
    let mut carry = 0;
    let mut size = 0u64;
    let changed =
        || ToolError::execution_failed("File changed while reading. Read the range again.");
    let invalid = || {
        ToolError::execution_failed(
            "Large range reads require UTF-8 text. Binary files and non-text formats remain subject to the 16 MiB processing cap.",
        )
    };
    loop {
        check_contract_cancelled(cancel)?;
        let count = match file.read(&mut bytes[carry..]) {
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => {
                return Err(ToolError::execution_failed(format!(
                    "File read failed: {e}"
                )));
            }
            Ok(n) => n,
        };
        if count == 0 {
            break;
        }
        let end = carry + count;
        if bytes[carry..end].contains(&0)
            || size == 0
                && (has_pdf_extension(&plan.file_path)
                    || bytes[..end].starts_with(b"%PDF")
                    || contract_read_payload_starts_with_utf16_bom(&bytes[..end])
                    || primitive_image_mime(&bytes[..end]).is_some())
        {
            return Err(invalid());
        }
        size += count as u64;
        if size > metadata.len() {
            return Err(changed());
        }
        hasher.update(&bytes[carry..end]);
        let valid = match std::str::from_utf8(&bytes[..end]) {
            Ok(text) => text,
            Err(e) if e.error_len().is_none() => {
                std::str::from_utf8(&bytes[..e.valid_up_to()]).map_err(|_| invalid())?
            }
            Err(_) => return Err(invalid()),
        };
        collector.feed(valid);
        let used = valid.len();
        bytes.copy_within(used..end, 0);
        carry = end - used;
    }
    if carry != 0 {
        return Err(invalid());
    }
    check_contract_cancelled(cancel)?;
    let (current, _) = open_verified_read_handle(plan, true, true, true)?.ok_or_else(changed)?;
    let after = current.metadata().map_err(|_| changed())?;
    if size != metadata.len()
        || after.len() != size
        || after.modified().map_err(|_| changed())? != metadata.modified().map_err(|_| changed())?
        || !codewhale_util::files::same_handle(file, &current).map_err(|_| changed())?
    {
        return Err(changed());
    }
    collector.finish(
        size,
        format!(
            "sha256:{}",
            codewhale_runtime::hashing::hex_bytes(hasher.finalize())
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn large_read_tracks_whole_hash_and_bounds_long_utf8_lines_without_edit_authority() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("big.txt");
        let ctx = ToolContext::new(tmp.path());
        let mut source = "x".repeat(65535);
        source.push('界');
        source.push_str(&"y".repeat(17 * 1024 * 1024));
        source.push_str("\r\n終");
        fs::write(&path, &source).unwrap();
        let hash = content_hash(source.as_bytes());
        let first = ReadFileTool::execute_contract_read(
            json!({"path":"big.txt","limit":1,"column":65536}),
            &ctx,
        )
        .await
        .unwrap();
        assert!(first.content.contains("1: 界y"));
        assert!(first.content.contains("line truncated"));
        assert!(first.content.len() < 4096);
        let metadata = first.metadata.as_ref().unwrap();
        assert_eq!(metadata["content_hash"], hash);
        assert_eq!(metadata["size"], source.len());
        assert_eq!(metadata["line_count"], 2);
        assert!(ctx.require_fresh_file_read(&path, "big.txt").is_err());
        let request = json!({"path":"big.txt","offset":2,"limit":1,"expected_hash":hash});
        let last = ReadFileTool::execute_contract_read(request.clone(), &ctx)
            .await
            .unwrap();
        assert!(last.content.ends_with("2: 終"));
        source.replace_range(..1, "z");
        fs::write(&path, &source).unwrap();
        let err = ReadFileTool::execute_contract_read(request, &ctx)
            .await
            .expect_err("stale hash");
        assert!(err.to_string().contains("changed"));
    }

    #[tokio::test]
    async fn range_read_rejects_cancellation_and_size_change_after_open() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("big.txt");
        fs::write(&path, "first").unwrap();
        let ctx = ToolContext::new(tmp.path());
        let plan = resolve_read_open_plan(&ctx, "big.txt", "read", true, true)
            .await
            .unwrap();
        let (mut file, _) = open_verified_read_handle(&plan, true, true, true)
            .unwrap()
            .unwrap();
        let metadata = file.metadata().unwrap();
        let range = || Range {
            offset: 1,
            limit: Some(1),
            skip_chars: 0,
            max_bytes: 4096,
        };
        let token = CancellationToken::new();
        token.cancel();
        assert!(matches!(
            read(&mut file, &plan, &metadata, range(), Some(&token)),
            Err(ToolError::Cancelled { .. })
        ));
        fs::write(path, "longer").unwrap();
        assert!(read(&mut file, &plan, &metadata, range(), None).is_err());
    }
}
