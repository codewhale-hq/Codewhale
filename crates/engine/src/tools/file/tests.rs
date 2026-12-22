use super::*;
use serde_json::json;
use std::time::Duration;

fn snapshot_guard(content: &str) -> String {
    format!(
        "Add expected_hash={} to refuse a changed file.",
        content_hash(content.as_bytes())
    )
}

#[tokio::test]
async fn missing_pdf_path_precedes_unavailable_helper() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let missing = temporary.path().join("definitely-not-pdftotext");
    let context = ToolContext::new(temporary.path());
    let error = ReadFileTool::execute_legacy_read_with_pdf(
        json!({"path": "missing.pdf"}),
        &context,
        super::super::pdf::PdfTextCommand::test(missing.as_os_str(), Duration::from_secs(1), None),
    )
    .await
    .expect_err("missing path must fail before the missing helper is launched");

    match error {
        ToolError::ExecutionFailed { message, .. } => {
            assert!(message.contains("Failed to read"), "{message}");
            assert!(message.contains("missing.pdf"), "{message}");
        }
        other => panic!("expected ordinary read failure, got {other:?}"),
    }
}

#[tokio::test]
async fn read_file_missing_pdftotext_is_a_failed_typed_outcome() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let missing = temporary.path().join("definitely-not-pdftotext");

    let error = read_pdf_bytes_with_command(
        b"%PDF-1.7\n%%EOF",
        None,
        super::super::pdf::PdfTextCommand::test(missing.as_os_str(), Duration::from_secs(1), None),
    )
    .await
    .expect_err("missing helper must fail the tool call");
    let payload = match &error {
        ToolError::NotAvailable { message } => {
            serde_json::from_str::<Value>(message).expect("structured unavailable payload")
        }
        other => panic!("unexpected error: {other:?}"),
    };
    assert_eq!(payload["type"], "binary_unavailable");
    assert_eq!(
        crate::tools::spec::ToolExecutionOutcome::from_legacy(Err(error)).status,
        crate::tools::spec::ToolTerminalStatus::Failed
    );
}

/// An omitted limit reads the first READ_LIMIT_LINES lines even
/// when the byte cap is barely touched; continuation is by line offset.
#[tokio::test]
async fn contract_read_defaults_to_the_line_limit() {
    let _workshop_guard = codewhale_runtime::active_workshop::active_workshop_test_guard();
    let lines = (0..5_000)
        .map(|index| format!("line-{index}"))
        .collect::<Vec<_>>();
    let content = lines.join("\n") + "\n";
    assert!(
        content.len() < READ_DEFAULT_MAX_BYTES,
        "fixture fits the byte cap"
    );

    let temporary = tempfile::tempdir().expect("tempdir");
    std::fs::write(temporary.path().join("many.txt"), &content).expect("fixture");
    let context = ToolContext::new(temporary.path());
    let result = ReadFileTool::execute_contract_read(json!({"path": "many.txt"}), &context)
        .await
        .expect("read result");
    let expected_numbered = lines[..2_000]
        .iter()
        .enumerate()
        .map(|(index, line)| format!("{}: {line}", index + 1))
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(
        result.content,
        format!(
            "[lines 1-2000 of 5000 | {} bytes | truncated=true]\n{}\n\n[Showing lines 1-2000 of 5000. Continue with offset=2001. {}]",
            content.len(),
            expected_numbered,
            snapshot_guard(&content)
        )
    );
    let metadata = result.metadata.clone().expect("paging metadata");
    assert_eq!(metadata["truncated"], true);
    assert_eq!(metadata["line_count"], 5_000);
}

#[tokio::test]
async fn contract_read_returns_an_ordinary_source_file_whole_without_a_footer() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let content = "fn main() {\n    println!(\"hi\");\n}\n";
    std::fs::write(temporary.path().join("main.rs"), content).expect("fixture");
    let context = ToolContext::new(temporary.path());
    let result = ReadFileTool::execute_contract_read(json!({"path": "main.rs"}), &context)
        .await
        .expect("read result");
    assert_eq!(
        result.content,
        format!(
            "[lines 1-3 of 3 | {} bytes | truncated=false]\n1: fn main() {{\n2:     println!(\"hi\");\n3: }}",
            content.len()
        )
    );
}

#[test]
fn contract_read_truncates_long_lines_at_a_char_boundary() {
    let first = "é".repeat(30_000);
    let second = "z".repeat(60_000);
    let window = contract_read_window(
        &format!("{first}\n{second}"),
        1,
        2,
        true,
        READ_DEFAULT_MAX_BYTES,
        0,
    );
    assert!(window.line_truncated);
    assert_eq!(window.continue_at, Some((1, 2_001)));
    assert!(!window.truncated_by_bytes);
    assert_eq!(
        window.content,
        format!(
            "1: {}... [line truncated at 2000 chars]\n2: {}... [line truncated at 2000 chars]",
            "é".repeat(2_000),
            "z".repeat(2_000)
        )
    );
    assert!(std::str::from_utf8(window.content.as_bytes()).is_ok());
}

#[test]
fn read_byte_cap_is_workshop_then_default() {
    let _workshop_guard = codewhale_runtime::active_workshop::active_workshop_test_guard();

    codewhale_runtime::active_workshop::install_active_workshop(None);
    assert_eq!(effective_read_max_bytes(), READ_DEFAULT_MAX_BYTES);

    codewhale_runtime::active_workshop::install_active_workshop(Some(
        &codewhale_config::WorkshopConfig {
            read_result_max_bytes: Some(700_000),
            ..Default::default()
        },
    ));
    assert_eq!(effective_read_max_bytes(), 700_000);
    // The workshop override keeps the 2 MiB absolute ceiling.
    codewhale_runtime::active_workshop::install_active_workshop(Some(
        &codewhale_config::WorkshopConfig {
            read_result_max_bytes: Some(READ_RESULT_ABSOLUTE_MAX_BYTES * 4),
            ..Default::default()
        },
    ));
    assert_eq!(effective_read_max_bytes(), READ_RESULT_ABSOLUTE_MAX_BYTES);
    codewhale_runtime::active_workshop::install_active_workshop(None);
}

#[tokio::test]
async fn contract_read_byte_budget_can_narrow_but_not_raise_the_operator_cap() {
    let _workshop_guard = codewhale_runtime::active_workshop::active_workshop_test_guard();
    codewhale_runtime::active_workshop::install_active_workshop(None);
    let temporary = tempfile::tempdir().expect("tempdir");
    let line = "y".repeat(199);
    let content = std::iter::repeat_n(line.as_str(), 1_500)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(content.len() > READ_DEFAULT_MAX_BYTES);
    std::fs::write(temporary.path().join("wide.txt"), &content).expect("fixture");
    let context = ToolContext::new(temporary.path());

    let capped = ReadFileTool::execute_contract_read(json!({"path": "wide.txt"}), &context)
        .await
        .expect("default read");
    assert!(
        capped.content.starts_with(&format!(
            "[lines 1-250 of 1500 | {} bytes | truncated=true]\n1: ",
            content.len()
        )),
        "{}",
        capped.content
    );
    assert!(
        capped.content.contains(&format!(
            "[Showing lines 1-250 of 1500; output cap reached. Continue with offset=251. {}]",
            snapshot_guard(&content)
        )),
        "{}",
        capped.content
    );

    let capped_request = ReadFileTool::execute_contract_read(
        json!({"path": "wide.txt", "max_bytes": READ_RESULT_ABSOLUTE_MAX_BYTES}),
        &context,
    )
    .await
    .expect("request above default still uses the operator cap");
    assert_eq!(capped_request.content, capped.content);

    codewhale_runtime::active_workshop::install_active_workshop(Some(
        &codewhale_config::WorkshopConfig {
            read_result_max_bytes: Some(400_000),
            ..Default::default()
        },
    ));
    let wider = ReadFileTool::execute_contract_read(json!({"path": "wide.txt"}), &context)
        .await
        .expect("operator override");
    assert!(wider.content.starts_with("[lines 1-1500 of 1500 "));
    assert!(!wider.content.contains("Continue with offset="));

    let smaller = ReadFileTool::execute_contract_read(
        json!({"path": "wide.txt", "max_bytes": 405}),
        &context,
    )
    .await
    .expect("request can narrow the operator cap");
    let (body_with_header, footer) = smaller.content.rsplit_once("\n\n").expect("footer");
    let (_, body) = body_with_header.split_once('\n').expect("header");
    assert_eq!(body, format!("1: {line}\n2: {line}"));
    assert_eq!(body.len(), 405);
    assert_eq!(
        footer,
        format!(
            "[Showing lines 1-2 of 1500; output cap reached. Continue with offset=3. {}]",
            snapshot_guard(&content)
        )
    );
    assert_eq!(
        smaller.metadata.as_ref().unwrap()["read_budget_bytes"],
        smaller.content.len()
    );
    codewhale_runtime::active_workshop::install_active_workshop(None);
}

#[tokio::test]
async fn contract_read_paginates_an_oversized_file_with_an_honest_budget_footer() {
    let _workshop_guard = codewhale_runtime::active_workshop::active_workshop_test_guard();
    let temporary = tempfile::tempdir().expect("tempdir");
    let line = "z".repeat(999);
    let content = std::iter::repeat_n(line.as_str(), 2_000)
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(temporary.path().join("big.txt"), &content).expect("fixture");
    let context = ToolContext::new(temporary.path());

    let first = ReadFileTool::execute_contract_read(json!({"path": "big.txt"}), &context)
        .await
        .expect("first page");
    let footer = first
        .content
        .rsplit_once("\n\n")
        .expect("footer present")
        .1
        .to_string();
    assert_eq!(
        footer,
        format!(
            "[Showing lines 1-51 of 2000; output cap reached. Continue with offset=52. {}]",
            snapshot_guard(&content)
        )
    );
    let body_with_header = first.content.rsplit_once("\n\n").expect("body").0;
    let (header, shown) = body_with_header.split_once('\n').expect("header line");
    assert_eq!(
        header,
        format!(
            "[lines 1-51 of 2000 | {} bytes | truncated=true]",
            content.len()
        )
    );
    assert_eq!(shown.lines().count(), 51);

    // The named continuation offset is exact: page two starts on line 52.
    let second =
        ReadFileTool::execute_contract_read(json!({"path": "big.txt", "offset": 52}), &context)
            .await
            .expect("second page");
    assert!(
        second.content.starts_with(&format!(
            "[lines 52-101 of 2000 | {} bytes | truncated=true]\n52: {line}",
            content.len()
        )),
        "second page starts at the named offset"
    );
    assert!(
        second.content.contains("Continue with offset=102"),
        "{}",
        second.content
    );
}

/// A budget-full `read` ends with the continuation footer on top of its
/// budget-bounded window, so the produced payload exceeds the nominal byte
/// budget the tool used to declare — and the context compactor then
/// re-truncated exactly the paging hint the budget exists to preserve. The
/// tool now declares the byte size it actually produced, so the compactor's
/// `raw bytes <= read_budget_bytes` guard covers the decorated payload.
#[tokio::test]
async fn budget_full_read_with_footer_stays_exempt_from_recompaction() {
    let _workshop_guard = codewhale_runtime::active_workshop::active_workshop_test_guard();
    let temporary = tempfile::tempdir().expect("tempdir");
    // 999-byte lines: 51 of them plus their separators land 6 bytes under the
    // default 51200-byte budget (51,194); line 52 would not fit. The header
    // and the continuation footer ride on top of that near-full window.
    let line = "z".repeat(999);
    let content = std::iter::repeat_n(line.as_str(), 2_000)
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(temporary.path().join("big.txt"), &content).expect("fixture");
    let context = ToolContext::new(temporary.path());

    let budgeted = ReadFileTool::execute_contract_read(json!({"path": "big.txt"}), &context)
        .await
        .expect("budgeted read");
    assert!(
        budgeted
            .content
            .contains("output cap reached. Continue with offset=52"),
        "{}",
        budgeted.content
    );
    // Premise: the decorated payload overshoots the nominal budget, so a
    // nominal `read_budget_bytes` would fail the guard and lose the footer.
    assert!(
        budgeted.content.len() > READ_DEFAULT_MAX_BYTES,
        "fixture must fill the budget: {}",
        budgeted.content.len()
    );
    let budget = budgeted
        .metadata
        .as_ref()
        .and_then(|metadata| metadata.get("read_budget_bytes"))
        .and_then(serde_json::Value::as_u64)
        .expect("read_budget_bytes metadata on a budget-limited read");
    assert!(
        budgeted.content.len() as u64 <= budget,
        "declared budget {budget} must cover the produced payload {}",
        budgeted.content.len()
    );

    // End to end: the compactor passes the budgeted read through untouched.
    let passed_through = crate::core::engine::compact_tool_result_for_context(
        "deepseek-v3.2-128k",
        "read",
        &budgeted,
    );
    assert_eq!(passed_through, budgeted.content);
    assert!(passed_through.contains("output cap reached. Continue with offset=52"));

    // A genuinely oversized result no budget window bounded still does not
    // pass: without a declared budget the ordinary compaction path applies.
    let oversized_body = "r".repeat(READ_DEFAULT_MAX_BYTES * 2);
    let unbudgeted = ToolResult::success(oversized_body);
    let compacted = crate::core::engine::compact_tool_result_for_context(
        "deepseek-v3.2-128k",
        "read",
        &unbudgeted,
    );
    assert!(compacted.contains(codewhale_tools::names::SPILLOVER_RECOVERY_HINT));
    assert!(compacted.len() < unbudgeted.content.len());
    // A result that overruns its declared budget is not exempt either.
    let overrun =
        ToolResult::success("r".repeat(READ_DEFAULT_MAX_BYTES * 2)).with_metadata(json!({
            "read_budget_bytes": 1_000
        }));
    let compacted_overrun = crate::core::engine::compact_tool_result_for_context(
        "deepseek-v3.2-128k",
        "read",
        &overrun,
    );
    assert!(compacted_overrun.contains(codewhale_tools::names::SPILLOVER_RECOVERY_HINT));
    assert_ne!(compacted_overrun, overrun.content);

    // A small read stays whole, exactly as before.
    std::fs::write(temporary.path().join("small.txt"), "a\nb\n").expect("fixture");
    let small = ReadFileTool::execute_contract_read(json!({"path": "small.txt"}), &context)
        .await
        .expect("small read");
    let small_passed =
        crate::core::engine::compact_tool_result_for_context("deepseek-v3.2-128k", "read", &small);
    assert_eq!(small_passed, small.content);
}

/// #6283 AC1: a >10 MiB file read without paging params returns page one
/// plus the file's size, line count, and truncated flag — never the whole
/// file.
#[tokio::test]
async fn contract_read_reports_size_and_truncation_for_huge_files() {
    let _workshop_guard = codewhale_runtime::active_workshop::active_workshop_test_guard();
    let temporary = tempfile::tempdir().expect("tempdir");
    let line = "x".repeat(99);
    let content = std::iter::repeat_n(line.as_str(), 110_000)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        content.len() > 10 * 1024 * 1024,
        "fixture exceeds 10 MiB: {}",
        content.len()
    );
    std::fs::write(temporary.path().join("huge.bin.txt"), &content).expect("fixture");
    let context = ToolContext::new(temporary.path());

    let first = ReadFileTool::execute_contract_read(json!({"path": "huge.bin.txt"}), &context)
        .await
        .expect("first page");
    let metadata = first.metadata.clone().expect("paging metadata");
    assert_eq!(metadata["size"], content.len() as u64);
    assert_eq!(metadata["truncated"], true);
    assert_eq!(metadata["line_count"], 110_000);
    assert!(
        first.content.len() < content.len(),
        "page one must never be the whole file"
    );
    assert!(
        first.content.len() <= READ_DEFAULT_MAX_BYTES + 1_024,
        "page one stays within the default budget plus footer slack: {}",
        first.content.len()
    );
    assert!(
        first.content.contains("output cap reached")
            && first.content.contains("Continue with offset="),
        "footer names the cap and the continuation: {}",
        first
            .content
            .rsplit_once("\n\n")
            .map(|(_, f)| f)
            .unwrap_or("")
    );
}

/// #6283 AC2: paging through a file keeps every response bounded and
/// terminates with an untruncated page whose union is the whole file.
#[tokio::test]
async fn contract_read_pages_stay_bounded_and_cover_the_whole_file() {
    let _workshop_guard = codewhale_runtime::active_workshop::active_workshop_test_guard();
    let temporary = tempfile::tempdir().expect("tempdir");
    let content = (0..3_000)
        .map(|index| format!("paged-line-{index:05}"))
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(temporary.path().join("paged.txt"), &content).expect("fixture");
    let context = ToolContext::new(temporary.path());

    let mut seen: Vec<String> = Vec::new();
    let mut offset = 1usize;
    for page in 0..100 {
        let result = ReadFileTool::execute_contract_read(
            json!({"path": "paged.txt", "offset": offset, "limit": 500}),
            &context,
        )
        .await
        .expect("page read");
        let metadata = result.metadata.clone().expect("paging metadata");
        assert_eq!(metadata["size"], content.len() as u64);
        assert!(
            result.content.len() <= READ_DEFAULT_MAX_BYTES + 1_024,
            "page {page} bounded: {}",
            result.content.len()
        );
        let body_with_header = result
            .content
            .rsplit_once("\n\n[")
            .map(|(body, _)| body)
            .unwrap_or(&result.content);
        let (_, body) = body_with_header.split_once('\n').expect("header line");
        for (idx, line) in body.lines().enumerate() {
            let expected_prefix = format!("{}: ", offset + idx);
            let stripped = line
                .strip_prefix(&expected_prefix)
                .unwrap_or_else(|| panic!("expected prefix {expected_prefix:?}, got {line:?}"));
            seen.push(stripped.to_string());
        }
        let truncated = metadata["truncated"].as_bool().expect("truncated flag");
        if !truncated {
            break;
        }
        offset += 500;
        assert!(page < 99, "paging must terminate");
    }
    assert_eq!(seen.len(), 3_000);
    assert_eq!(seen.join("\n"), content);
}

/// #6283: ordinary whole reads carry the same paging metadata (with
/// truncated=false) and keep their footer-free shape.
#[tokio::test]
async fn contract_read_metadata_for_ordinary_whole_read() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let content = "alpha\nbeta\ngamma\n";
    std::fs::write(temporary.path().join("small.txt"), content).expect("fixture");
    let context = ToolContext::new(temporary.path());

    let result = ReadFileTool::execute_contract_read(json!({"path": "small.txt"}), &context)
        .await
        .expect("read result");
    assert_eq!(
        result.content,
        format!(
            "[lines 1-3 of 3 | {} bytes | truncated=false]\n1: alpha\n2: beta\n3: gamma",
            content.len()
        )
    );
    let metadata = result.metadata.clone().expect("paging metadata");
    assert_eq!(metadata["size"], content.len() as u64);
    assert_eq!(metadata["truncated"], false);
    assert_eq!(metadata["line_count"], 3);
}

/// #6283 AC3: grep-then-read flow — locate a marker with `grep_files`,
/// then read exactly that line range. (`grep_files` in the child surface
/// is pinned by `an_explicit_parent_tool_scope_is_enforced_by_the_child_registry`.)
#[tokio::test]
async fn grep_then_read_flow_targets_matched_lines() {
    use crate::tools::spec::ToolSpec;

    let temporary = tempfile::tempdir().expect("tempdir");
    let mut lines: Vec<String> = (0..200)
        .map(|index| format!("filler line {index}"))
        .collect();
    lines[150] = "the needle marker lives here".to_string();
    std::fs::write(temporary.path().join("haystack.txt"), lines.join("\n")).expect("fixture");
    let context = ToolContext::new(temporary.path());

    let grep = crate::tools::search::GrepFilesTool
        .execute(
            json!({"pattern": "needle marker", "path": ".", "context_lines": 1}),
            &context,
        )
        .await
        .expect("grep result");
    let payload: serde_json::Value =
        serde_json::from_str(&grep.content).expect("grep JSON envelope");
    assert_eq!(payload["total_matches"], 1);
    let matched = &payload["matches"][0];
    assert_eq!(matched["line_number"], 151);

    let read = ReadFileTool::execute_contract_read(
        json!({
            "path": matched["file"].as_str().expect("match file"),
            "offset": matched["line_number"].as_u64().expect("match line"),
            "limit": 1,
        }),
        &context,
    )
    .await
    .expect("targeted read");
    assert!(
        read.content.contains("the needle marker lives here"),
        "{}",
        read.content
    );
}

#[tokio::test]
async fn contract_read_truncates_a_huge_first_line_with_a_marker() {
    let _workshop_guard = codewhale_runtime::active_workshop::active_workshop_test_guard();
    let temporary = tempfile::tempdir().expect("tempdir");
    let size = READ_DEFAULT_MAX_BYTES + 1;
    std::fs::write(temporary.path().join("huge.txt"), "x".repeat(size)).expect("fixture");
    let context = ToolContext::new(temporary.path());
    let result = ReadFileTool::execute_contract_read(json!({"path": "huge.txt"}), &context)
        .await
        .expect("read result");
    assert_eq!(
        result.content,
        format!(
            "[lines 1-1 of 1 | {size} bytes | truncated=true]\n1: {}... [line truncated at 2000 chars]\n\n[Line 1 is truncated. Continue with offset=1 limit=1 column=2001. {}]",
            "x".repeat(READ_MAX_LINE_CHARS),
            snapshot_guard(&"x".repeat(size))
        )
    );
}

#[tokio::test]
async fn contract_read_column_windows_walk_an_overlong_line_to_its_end() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let long: String = (0..4_500)
        .map(|index| char::from(b'a' + (index % 26) as u8))
        .collect();
    std::fs::write(
        temporary.path().join("wide.txt"),
        format!("short\n{long}\nend\n"),
    )
    .expect("fixture");
    let context = ToolContext::new(temporary.path());

    let first = ReadFileTool::execute_contract_read(json!({"path": "wide.txt"}), &context)
        .await
        .expect("first window");
    assert!(
        first
            .content
            .contains("[Line 2 is truncated. Continue with offset=2 limit=1 column=2001. Add expected_hash=sha256:"),
        "{}",
        first.content
    );

    let next_column = |content: &str| -> Option<usize> {
        let (_, rest) = content.split_once("column=")?;
        rest.split(|ch: char| !ch.is_ascii_digit())
            .next()?
            .parse()
            .ok()
    };
    let mut column = 2_001;
    let mut rebuilt: String = long.chars().take(2_000).collect();
    loop {
        let window = ReadFileTool::execute_contract_read(
            json!({"path": "wide.txt", "offset": 2, "limit": 1, "column": column}),
            &context,
        )
        .await
        .expect("column window");
        let body = window.content.split_once("\n2: ").expect("line 2").1;
        let shown = body.split("... [line truncated").next().expect("text");
        rebuilt.push_str(shown.split("\n\n[").next().expect("text"));
        match next_column(&window.content) {
            Some(next) => {
                assert!(next > column, "{}", window.content);
                column = next;
            }
            None => break,
        }
    }
    assert_eq!(rebuilt, long);
    assert_eq!(column, 4_001);

    let shifted =
        ReadFileTool::execute_contract_read(json!({"path": "wide.txt", "column": 10}), &context)
            .await
            .expect("short lines past the column read as empty");
    assert!(
        shifted.content.contains("\n1: \n2: jklm"),
        "{}",
        shifted.content
    );
    assert!(
        shifted.content.contains("column=2010. Add expected_hash="),
        "{}",
        shifted.content
    );
}

#[tokio::test]
async fn contract_read_offset_oob_and_limit_continuation_match_contract() {
    let temporary = tempfile::tempdir().expect("tempdir");
    std::fs::write(temporary.path().join("lines.txt"), "one\ntwo\nthree").expect("fixture");
    let context = ToolContext::new(temporary.path());

    let limited = ReadFileTool::execute_contract_read(
        json!({"path": "lines.txt", "offset": 2, "limit": 1}),
        &context,
    )
    .await
    .expect("limited read");
    assert_eq!(
        limited.content,
        format!(
            "[lines 2-2 of 3 | 13 bytes | truncated=true]\n2: two\n\n[Showing lines 2-2 of 3. Continue with offset=3. {}]",
            snapshot_guard("one\ntwo\nthree")
        )
    );

    let error =
        ReadFileTool::execute_contract_read(json!({"path": "lines.txt", "offset": 4}), &context)
            .await
            .expect_err("offset beyond EOF");
    assert_eq!(
        error.to_string(),
        "Failed to execute tool: Offset 4 is beyond end of file (3 lines total)"
    );
}

/// Regression: grok-4.7 serializes every JSON number as a float, so its
/// ranged reads arrive as `{"offset": 2.0, "limit": 1.0}`. Those used to
/// fail with "offset must be a non-negative integer" on every call.
#[tokio::test]
async fn contract_read_accepts_whole_number_floats_and_still_refuses_fractions() {
    let temporary = tempfile::tempdir().expect("tempdir");
    std::fs::write(temporary.path().join("lines.txt"), "one\ntwo\nthree").expect("fixture");
    let context = ToolContext::new(temporary.path());

    let ranged = ReadFileTool::execute_contract_read(
        json!({"path": "lines.txt", "offset": 2.0, "limit": 1.0}),
        &context,
    )
    .await
    .expect("float-typed ranged read");
    assert_eq!(
        ranged.content,
        format!(
            "[lines 2-2 of 3 | 13 bytes | truncated=true]\n2: two\n\n[Showing lines 2-2 of 3. Continue with offset=3. {}]",
            snapshot_guard("one\ntwo\nthree")
        )
    );

    for (key, bad) in [
        ("offset", json!(-1.0)),
        ("offset", json!(2.5)),
        ("limit", json!("2")),
        ("limit", json!([2])),
    ] {
        let error =
            ReadFileTool::execute_contract_read(json!({"path": "lines.txt", key: bad}), &context)
                .await
                .expect_err("non-integer must be refused");
        assert!(
            error
                .to_string()
                .contains(&format!("{key} must be a non-negative integer")),
            "{error}"
        );
    }
}

#[tokio::test]
async fn contract_read_uses_magic_not_extension_for_images() {
    let temporary = tempfile::tempdir().expect("tempdir");
    std::fs::write(temporary.path().join("plain.png"), "ordinary text").expect("text fixture");
    std::fs::write(
        temporary.path().join("renamed.data"),
        crate::image_attach::test_support::PNG_1X1,
    )
    .expect("image fixture");
    std::fs::write(
        temporary.path().join("truncated.png"),
        [b"\x89PNG\r\n\x1a\n".as_slice(), b"\0\0\0\rIHDR".as_slice()].concat(),
    )
    .expect("truncated image fixture");
    let context = ToolContext::new(temporary.path());

    let text = ReadFileTool::execute_contract_read(json!({"path": "plain.png"}), &context)
        .await
        .expect("fake extension remains text");
    assert_eq!(
        text.content,
        "[lines 1-1 of 1 | 13 bytes | truncated=false]\n1: ordinary text"
    );
    let image = ReadFileTool::execute_contract_read(json!({"path": "renamed.data"}), &context)
        .await
        .expect("real image uses typed transport");
    assert_eq!(image.content_blocks.len(), 1);
    assert!(matches!(
        &image.content_blocks[0],
        codewhale_tools::ToolResultContentBlock::Image { mime_type, .. }
            if mime_type == "image/png"
    ));
    let truncated = ReadFileTool::execute_contract_read(json!({"path": "truncated.png"}), &context)
        .await
        .expect("invalid image retains an omission receipt");
    assert!(truncated.content_blocks.is_empty());
    assert!(truncated.content.contains("Image omitted"));
}

/// `read` on a binary container used to decode the bytes lossily and return
/// the whole read budget as replacement characters (live session: a `.pptx`
/// zip came back as mojibake with no warning). Binary payloads are refused
/// with a pointer to the surfaces that can consume them, UTF-16-BOM payloads
/// with an encoded-text pointer, and text with a stray invalid byte keeps
/// the lossy tolerance. The NUL guard scans the complete payload — matching
/// the web extractor's `reject_binary_nul`, neither a BOM nor a late byte
/// may bypass it — so a NUL past any bounded window is still a refusal.
#[tokio::test]
async fn contract_read_refuses_binary_payloads_but_keeps_lossy_text() {
    let temporary = tempfile::tempdir().expect("tempdir");
    // A minimal zip local-file header (what .pptx/.docx/.xlsx start with);
    // its fixed fields already carry NULs.
    let mut zip = b"PK\x03\x04\x14\x00\x00\x00\x08\x00".to_vec();
    zip.extend([0xA7u8; 64]);
    std::fs::write(temporary.path().join("deck.pptx"), &zip).expect("fixture");
    // A NUL far past any bounded sniff window: the whole-payload scan still
    // refuses it.
    let mut late_nul = vec![b'a'; 8192];
    late_nul.push(0);
    std::fs::write(temporary.path().join("late-nul.txt"), &late_nul).expect("fixture");
    // UTF-16LE "你好" with a BOM is not UTF-8 either. Both UTF-16 fixtures are
    // NUL-free on purpose: ASCII-range code units would carry a NUL and the
    // NUL scan alone would satisfy the refusal, leaving the BOM arms unpinned.
    std::fs::write(
        temporary.path().join("notes.txt"),
        b"\xFF\xFE\x60\x4F\x7D\x59",
    )
    .expect("fixture");
    // UTF-16BE BOM: the FE FF prefix arm, equally NUL-free.
    std::fs::write(temporary.path().join("be.txt"), b"\xFE\xFF\x4F\x60\x59\x7D").expect("fixture");
    // UTF-8 text with one truncated multibyte sequence: still text.
    std::fs::write(temporary.path().join("caf.txt"), b"caf\xC3\nnext line\n").expect("fixture");
    // Latin-1 text with a lone `ÿ` (0xFF) mid-stream: still text, not a BOM.
    std::fs::write(
        temporary.path().join("latin1.txt"),
        b"na\xEFve \xFF\nnext line\n",
    )
    .expect("fixture");
    // A UTF-8 BOM is text (it decodes to U+FEFF) and stays a read.
    std::fs::write(
        temporary.path().join("utf8bom.txt"),
        b"\xEF\xBB\xBFplain text\n",
    )
    .expect("fixture");
    let context = ToolContext::new(temporary.path());

    for name in ["deck.pptx", "late-nul.txt"] {
        let error = ReadFileTool::execute_contract_read(json!({"path": name}), &context)
            .await
            .expect_err("binary payloads are refused")
            .to_string();
        assert!(
            error.contains(name)
                && error.contains("binary file")
                && error.contains("read_media")
                && error.contains("bash")
                && error.contains("unzip")
                && error.contains("Expand-Archive")
                && error.contains("ask the user to provide the extracted text"),
            "{name}: {error}"
        );
    }

    for name in ["notes.txt", "be.txt"] {
        let error = ReadFileTool::execute_contract_read(json!({"path": name}), &context)
            .await
            .expect_err("a UTF-16 BOM payload is refused with an encoded-text pointer")
            .to_string();
        assert!(
            error.contains(name)
                && error.contains("UTF-16")
                && error.contains("likely encoded text")
                && error.contains("UTF-8")
                && error.contains("iconv"),
            "{name}: {error}"
        );
    }

    for name in ["caf.txt", "latin1.txt"] {
        let result = ReadFileTool::execute_contract_read(json!({"path": name}), &context)
            .await
            .expect("lossy text read");
        assert!(
            result.content.contains('\u{FFFD}') && result.content.contains("next line"),
            "{name}: {}",
            result.content
        );
    }
    for name in ["utf8bom.txt"] {
        ReadFileTool::execute_contract_read(json!({"path": name}), &context)
            .await
            .expect("a UTF-8 BOM is text");
    }
}

#[test]
fn contract_edit_preparation_accepts_string_and_legacy_recovery_forms() {
    let encoded = prepare_contract_edit_input(json!({
        "path": "doc.txt",
        "edits": "[{\"oldText\":\"a\",\"newText\":\"b\"}]"
    }))
    .expect("encoded edits");
    assert_eq!(encoded["edits"][0], json!({"oldText": "a", "newText": "b"}));

    let recovered = prepare_contract_edit_input(json!({
        "path": "doc.txt",
        "edits": {"malformed": true},
        "oldText": "a",
        "newText": "b"
    }))
    .expect("legacy recovery");
    assert_eq!(
        recovered["edits"],
        json!([{"oldText": "a", "newText": "b"}])
    );
    assert!(recovered.get("oldText").is_none());
    assert!(recovered.get("newText").is_none());
}

#[test]
fn contract_edit_fuzzy_normalization_preserves_untouched_lines() {
    let original = "untouched line  \nShe said “hello”—today.   \ntail  \n";
    let updated = apply_contract_edits(
        original,
        &[ContractEdit {
            index: 0,
            old_text: "She said \"hello\"-today.".to_string(),
            new_text: "She said hello.".to_string(),
        }],
        "doc.txt",
        false,
    )
    .expect("fuzzy edit");
    assert_eq!(updated, "untouched line  \nShe said hello.\ntail  \n");
}

#[test]
fn contract_edit_fuzzy_match_keeps_the_rest_of_the_touched_line() {
    let original = "PRICE = \"价格：１００元（含税）\"  # “促销”\n";
    let updated = apply_contract_edits(
        original,
        &[ContractEdit {
            index: 0,
            old_text: "# \"促销\"".to_string(),
            new_text: "# \"特价\"".to_string(),
        }],
        "notes.py",
        false,
    )
    .expect("fuzzy edit");
    assert_eq!(updated, "PRICE = \"价格：１００元（含税）\"  # \"特价\"\n");
}

#[test]
fn contract_edit_fuzzy_adjacent_matches_do_not_overlap_at_trimmed_whitespace() {
    for (replacement, expected) in [("\nY", "X\nY\n"), ("", "X\n")] {
        let updated = apply_contract_edits(
            "“A”  \nB\n",
            &[
                ContractEdit {
                    index: 0,
                    old_text: "\"A\"".to_string(),
                    new_text: "X".to_string(),
                },
                ContractEdit {
                    index: 1,
                    old_text: "\nB".to_string(),
                    new_text: replacement.to_string(),
                },
            ],
            "notes.txt",
            false,
        )
        .expect("fuzzy edit");
        assert_eq!(updated, expected);
    }
}

#[tokio::test]
async fn contract_edit_preserves_bom_and_crlf_without_prior_read() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let path = temporary.path().join("doc.txt");
    std::fs::write(&path, "\u{FEFF}alpha\r\nbeta\r\n").expect("fixture");
    let context = ToolContext::new(temporary.path());
    let result = EditFileTool::execute_contract_edits(
        json!({
            "path": "doc.txt",
            "edits": [{"oldText": "alpha\nbeta", "newText": "one\ntwo"}]
        }),
        &context,
    )
    .await
    .expect("edit");
    assert_eq!(
        result.content.lines().next(),
        Some("Successfully replaced 1 block(s) in doc.txt.")
    );
    assert!(
        result.content.contains("--- a/doc.txt"),
        "{}",
        result.content
    );
    assert!(result.content.contains("-beta"), "{}", result.content);
    assert!(result.content.contains("+two"), "{}", result.content);
    assert_eq!(
        std::fs::read(&path).expect("updated"),
        "\u{FEFF}one\r\ntwo\r\n".as_bytes()
    );
    // The receipt describes the bytes written (BOM and CRLF included), not
    // the edited text, so a turn artifact's revision matches the file read.
    let on_disk = std::fs::read(&path).expect("updated");
    assert_eq!(
        result.metadata.as_ref().expect("metadata")["mutation"]["files"],
        json!([{
            "path": "doc.txt",
            "outcome": "updated",
            "size": on_disk.len(),
            "sha256": codewhale_runtime::hashing::sha256_hex(&on_disk),
        }])
    );
}

#[tokio::test]
async fn contract_write_receipt_carries_written_size_and_sha256() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let context = ToolContext::new(temporary.path());
    let result = WriteFileTool::execute_contract_write(
        json!({"path": "notes/out.md", "content": "# Title\n"}),
        &context,
    )
    .await
    .expect("write");
    let on_disk = std::fs::read(temporary.path().join("notes/out.md")).expect("written");
    assert_eq!(
        result.metadata.as_ref().expect("metadata")["mutation"]["files"],
        json!([{
            "path": "notes/out.md",
            "outcome": "created",
            "size": on_disk.len(),
            "sha256": codewhale_runtime::hashing::sha256_hex(&on_disk),
        }])
    );
}

async fn contract_read_hash(context: &ToolContext, path: &str, extra: Value) -> String {
    let mut input = json!({"path": path});
    if let (Some(input), Some(extra)) = (input.as_object_mut(), extra.as_object()) {
        input.extend(extra.clone());
    }
    let result = ReadFileTool::execute_contract_read(input, context)
        .await
        .expect("read");
    result.metadata.clone().expect("read metadata")["content_hash"]
        .as_str()
        .expect("content_hash metadata")
        .to_string()
}

#[tokio::test]
async fn contract_read_reports_the_whole_file_content_hash_for_any_window() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let bytes = b"\xEF\xBB\xBFalpha\r\nbeta\r\ngamma";
    std::fs::write(temporary.path().join("doc.txt"), bytes).expect("fixture");
    std::fs::write(temporary.path().join("empty.txt"), b"").expect("fixture");
    let context = ToolContext::new(temporary.path());

    let whole = contract_read_hash(&context, "doc.txt", json!({})).await;
    assert_eq!(whole, content_hash(bytes));
    let windowed = contract_read_hash(&context, "doc.txt", json!({"offset": 2, "limit": 1})).await;
    assert_eq!(windowed, whole);
    assert_eq!(
        contract_read_hash(&context, "empty.txt", json!({})).await,
        content_hash(b"")
    );
}

#[tokio::test]
async fn contract_edit_expected_hash_guards_the_bytes_on_disk() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let path = temporary.path().join("doc.txt");
    std::fs::write(&path, "alpha\nbeta\n").expect("fixture");
    let context = ToolContext::new(temporary.path());

    let hash = contract_read_hash(&context, "doc.txt", json!({})).await;
    std::fs::write(&path, "alpha\nBETA\n").expect("concurrent writer");
    let error = EditFileTool::execute_contract_edits(
        json!({
            "path": "doc.txt",
            "edits": [{"oldText": "alpha", "newText": "one"}],
            "expected_hash": hash
        }),
        &context,
    )
    .await
    .expect_err("stale hash must refuse");
    assert!(
        error.to_string().contains("changed since it was read"),
        "{error}"
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "alpha\nBETA\n");

    let fresh = contract_read_hash(&context, "doc.txt", json!({})).await;
    let result = EditFileTool::execute_contract_edits(
        json!({
            "path": "doc.txt",
            "edits": [{"oldText": "alpha", "newText": "one"}],
            "expected_hash": fresh
        }),
        &context,
    )
    .await
    .expect("matching hash edits");
    assert!(result.success, "{}", result.content);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "one\nBETA\n");
}

#[tokio::test]
async fn contract_edit_dry_run_previews_without_writing_and_its_hash_applies() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let path = temporary.path().join("doc.txt");
    std::fs::write(&path, "alpha\r\nbeta\r\n").expect("fixture");
    let context = ToolContext::new(temporary.path());
    let call = |extra: Value| {
        let mut input = json!({
            "path": "doc.txt",
            "edits": [{"oldText": "beta", "newText": "two"}]
        });
        input
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        input
    };

    let preview = EditFileTool::execute_contract_edits(call(json!({"dry_run": true})), &context)
        .await
        .expect("dry run");
    assert_eq!(std::fs::read(&path).unwrap(), b"alpha\r\nbeta\r\n");
    assert!(
        preview.content.starts_with("Dry run:"),
        "{}",
        preview.content
    );
    assert!(preview.content.contains("-beta"), "{}", preview.content);
    assert!(preview.content.contains("+two"), "{}", preview.content);
    let metadata = preview.metadata.clone().expect("dry-run metadata");
    assert_eq!(metadata["dry_run"], true);
    assert!(metadata.get("event").is_none(), "{metadata}");
    let hash = content_hash(b"alpha\r\nbeta\r\n");
    assert_eq!(metadata["content_hash"], hash);
    assert!(preview.content.contains(&hash), "{}", preview.content);

    EditFileTool::execute_contract_edits(call(json!({"expected_hash": hash})), &context)
        .await
        .expect("previewed hash applies");
    let written = std::fs::read(&path).unwrap();
    assert_eq!(written, b"alpha\r\ntwo\r\n");
    assert_eq!(
        metadata["sha256"],
        codewhale_runtime::hashing::sha256_hex(&written)
    );
}

#[tokio::test]
async fn contract_write_expected_hash_and_dry_run_never_touch_a_stale_or_missing_target() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let path = temporary.path().join("doc.txt");
    std::fs::write(&path, "original\n").expect("fixture");
    let context = ToolContext::new(temporary.path());

    let stale = WriteFileTool::execute_contract_write(
        json!({"path": "doc.txt", "content": "clobbered\n", "expected_hash": content_hash(b"other\n")}),
        &context,
    )
    .await
    .expect_err("stale hash must refuse");
    assert!(
        stale.to_string().contains("changed since it was read"),
        "{stale}"
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "original\n");

    let missing = WriteFileTool::execute_contract_write(
        json!({"path": "new.txt", "content": "x\n", "expected_hash": content_hash(b"x\n")}),
        &context,
    )
    .await
    .expect_err("a hash cannot guard a create");
    assert!(missing.to_string().contains("does not exist"), "{missing}");
    assert!(!temporary.path().join("new.txt").exists());

    let preview = WriteFileTool::execute_contract_write(
        json!({"path": "nested/new.txt", "content": "x\n", "dry_run": true}),
        &context,
    )
    .await
    .expect("create preview");
    assert!(
        preview.content.contains("would create"),
        "{}",
        preview.content
    );
    assert!(!temporary.path().join("nested").exists());

    let hash = content_hash(b"original\n");
    let replaced = WriteFileTool::execute_contract_write(
        json!({"path": "doc.txt", "content": "replaced\n", "expected_hash": hash}),
        &context,
    )
    .await
    .expect("matching hash writes without a prior read");
    assert!(replaced.success, "{}", replaced.content);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "replaced\n");
}

/// B6: bytes that are not UTF-8 survive an edit elsewhere in the file.
#[tokio::test]
async fn contract_edit_keeps_non_utf8_bytes() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let path = temporary.path().join("latin1.txt");
    let mut original = b"caf\xe9 \xff\xfe tail\n".to_vec();
    original.extend_from_slice(b"change me\n");
    std::fs::write(&path, &original).expect("fixture");
    let context = ToolContext::new(temporary.path());
    EditFileTool::execute_contract_edits(
        json!({"path": "latin1.txt", "edits": [{"oldText": "change me", "newText": "changed"}]}),
        &context,
    )
    .await
    .expect("edit");
    assert_eq!(
        std::fs::read(&path).expect("updated"),
        b"caf\xe9 \xff\xfe tail\nchanged\n".to_vec()
    );
}

/// A valid UTF-8 file may use the placeholder range itself (Nerd Font
/// Material Design icons are U+F0000..U+F00FF). Those characters are text,
/// not raw bytes, and an edit elsewhere must keep them.
#[tokio::test]
async fn contract_edit_keeps_placeholder_range_characters_in_utf8_files() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let path = temporary.path().join("starship.toml");
    let original = "icon = \"\u{F0026}\"\nwide = \"\u{F00A0}\"\ncolor = \"red\"\n";
    std::fs::write(&path, original).expect("fixture");
    let context = ToolContext::new(temporary.path());
    EditFileTool::execute_contract_edits(
        json!({"path": "starship.toml", "edits": [{"oldText": "red", "newText": "blue"}]}),
        &context,
    )
    .await
    .expect("edit");
    assert_eq!(
        std::fs::read_to_string(&path).expect("still UTF-8"),
        original.replace("red", "blue")
    );
}

/// B6: in a file with mixed line endings, only the lines an edit wrote take
/// the dominant ending; every untouched line keeps its own.
#[tokio::test]
async fn contract_edit_keeps_untouched_line_endings() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let path = temporary.path().join("mixed.txt");
    std::fs::write(&path, "one\r\ntwo\nthree\r\nfour\rfive\n").expect("fixture");
    let context = ToolContext::new(temporary.path());
    EditFileTool::execute_contract_edits(
        json!({"path": "mixed.txt", "edits": [{"oldText": "three", "newText": "THREE\nand more"}]}),
        &context,
    )
    .await
    .expect("edit");
    assert_eq!(
        std::fs::read_to_string(&path).expect("updated"),
        "one\r\ntwo\nTHREE\r\nand more\r\nfour\rfive\n"
    );
}

#[tokio::test]
async fn queued_parallel_contract_edits_preserve_both_changes() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let path = temporary.path().join("doc.txt");
    std::fs::write(&path, "alpha\nbeta\ngamma\n").expect("fixture");
    let context = ToolContext::new(temporary.path());
    let first_context = context.clone();
    let second_context = context.clone();

    let first = tokio::spawn(async move {
        EditFileTool::execute_contract_edits(
            json!({"path": "doc.txt", "edits": [{"oldText": "alpha", "newText": "A"}]}),
            &first_context,
        )
        .await
    });
    let second = tokio::spawn(async move {
        EditFileTool::execute_contract_edits(
            json!({"path": "doc.txt", "edits": [{"oldText": "gamma", "newText": "G"}]}),
            &second_context,
        )
        .await
    });
    first.await.expect("first task").expect("first edit");
    second.await.expect("second task").expect("second edit");
    assert_eq!(
        std::fs::read_to_string(path).expect("updated"),
        "A\nbeta\nG\n"
    );
}

#[tokio::test]
async fn cancelled_queued_pi_write_never_starts() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let context = ToolContext::new(temporary.path());
    let path = context.resolve_path("queued.txt").expect("resolved path");
    let held = file_mutation_lock(&path).expect("queue").lock_owned().await;
    let cancellation = CancellationToken::new();
    let queued_context = context.clone().with_cancel_token(cancellation.clone());
    let queued = tokio::spawn(async move {
        WriteFileTool::execute_contract_write(
            json!({"path": "queued.txt", "content": "must-not-land"}),
            &queued_context,
        )
        .await
    });
    tokio::task::yield_now().await;
    cancellation.cancel();
    let error = queued
        .await
        .expect("queued task")
        .expect_err("queued write must cancel");
    assert!(matches!(error, ToolError::Cancelled { .. }));
    assert!(!path.exists());
    drop(held);
}

#[cfg(unix)]
#[tokio::test]
async fn contract_write_preserves_unreadable_existing_file() {
    use std::os::unix::fs::PermissionsExt;

    let temporary = tempfile::tempdir().expect("tempdir");
    let path = temporary.path().join("write-only.txt");
    std::fs::write(&path, "original\n").expect("fixture");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o200))
        .expect("make unreadable");
    let context = ToolContext::new(temporary.path());
    let result = WriteFileTool::execute_contract_write(
        json!({"path": "write-only.txt", "content": "replacement\n"}),
        &context,
    )
    .await;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
        .expect("restore permissions");

    let error = result.expect_err("cannot overwrite without the prior contents");
    assert!(error.to_string().contains("Failed to read"), "{error}");
    assert_eq!(
        std::fs::read_to_string(path).expect("unchanged"),
        "original\n"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn compatibility_write_preserves_unreadable_existing_file() {
    use std::os::unix::fs::PermissionsExt;

    let temporary = tempfile::tempdir().expect("tempdir");
    let path = temporary.path().join("write-only.txt");
    let context = ToolContext::new(temporary.path());
    std::fs::write(&path, "original\n").expect("fixture");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o200))
        .expect("make unreadable");
    let result = WriteFileTool
        .execute(
            json!({"path": "write-only.txt", "content": "replacement\n"}),
            &context,
        )
        .await;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
        .expect("restore permissions");

    let error = result.expect_err("cannot overwrite without the prior contents");
    assert!(error.to_string().contains("Failed to read"), "{error}");
    assert_eq!(
        std::fs::read_to_string(&path).expect("unchanged"),
        "original\n"
    );
}

#[tokio::test]
async fn compatibility_write_preserves_non_utf8_existing_file() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let path = temporary.path().join("latin1.txt");
    let original = b"caf\xe9\n";
    std::fs::write(&path, original).expect("fixture");
    let context = ToolContext::new(temporary.path());
    let error = WriteFileTool
        .execute(
            json!({"path": "latin1.txt", "content": "replacement\n"}),
            &context,
        )
        .await
        .expect_err("must decode original");
    assert!(error.to_string().contains("Failed to read"), "{error}");
    assert_eq!(std::fs::read(&path).expect("unchanged"), original);
}

#[cfg(unix)]
#[tokio::test]
async fn contract_edit_rejects_read_only_target_before_atomic_replace() {
    use std::os::unix::fs::PermissionsExt;

    let temporary = tempfile::tempdir().expect("tempdir");
    let path = temporary.path().join("readonly.txt");
    std::fs::write(&path, "alpha\n").expect("fixture");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o444)).expect("readonly");
    let context = ToolContext::new(temporary.path());
    let result = EditFileTool::execute_contract_edits(
        json!({"path": "readonly.txt", "edits": [{"oldText": "alpha", "newText": "beta"}]}),
        &context,
    )
    .await;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644))
        .expect("restore permissions");
    let error = result.expect_err("read-only target must fail");
    assert!(error.to_string().contains("readable and writable"));
    assert_eq!(std::fs::read_to_string(path).expect("unchanged"), "alpha\n");
}

async fn run_contract_bounds_operation(
    operation: &str,
    path: &str,
    context: &ToolContext,
) -> Result<(), ToolError> {
    match operation {
        "read" => ReadFileTool::execute_contract_read(
            json!({"path": path, "offset": 1, "limit": 1}),
            context,
        )
        .await
        .map(|_| ()),
        "write" => WriteFileTool::execute_contract_write(
            json!({"path": path, "content": "replacement"}),
            context,
        )
        .await
        .map(|_| ()),
        "edit" => EditFileTool::execute_contract_edits(
            json!({"path": path, "edits": [{"oldText": "seed", "newText": "replacement"}]}),
            context,
        )
        .await
        .map(|_| ()),
        _ => unreachable!(),
    }
}

#[tokio::test]
async fn contract_source_cap_refuses_sparse_files_without_paging_or_mutation() {
    use std::io::{Read as _, Write as _};
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("large.txt");
    let mut file = fs::File::create(&path).unwrap();
    file.write_all(b"seed").unwrap();
    file.set_len(CONTRACT_FILE_MAX_BYTES as u64 + 1).unwrap();
    drop(file);
    let context = ToolContext::new(temporary.path());
    for operation in ["read", "write", "edit"] {
        let error = tokio::time::timeout(
            Duration::from_secs(2),
            run_contract_bounds_operation(operation, "large.txt", &context),
        )
        .await
        .expect("bounded refusal")
        .expect_err("source cap");
        let message = error.to_string();
        assert!(
            message.contains("16 MiB processing cap"),
            "{operation}: {message}"
        );
        assert!(
            !message.contains("offset=") && !message.contains("max_bytes"),
            "{message}"
        );
        assert_eq!(
            fs::metadata(&path).unwrap().len(),
            CONTRACT_FILE_MAX_BYTES as u64 + 1
        );
        let mut prefix = [0; 4];
        fs::File::open(&path)
            .unwrap()
            .read_exact(&mut prefix)
            .unwrap();
        assert_eq!(&prefix, b"seed");
        assert!(context.require_fresh_file_read(&path, "large.txt").is_err());
    }
}

#[test]
fn contract_source_actual_reads_stop_at_cap_plus_one_and_poll_cancellation() {
    use std::io::Read as _;
    let mut exact = std::io::repeat(b'x').take(CONTRACT_FILE_MAX_BYTES as u64);
    assert_eq!(
        read_contract_source(&mut exact, None).unwrap().len(),
        CONTRACT_FILE_MAX_BYTES
    );

    struct Reader {
        consumed: usize,
        cancel: Option<CancellationToken>,
    }
    impl std::io::Read for Reader {
        fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
            bytes.fill(b'x');
            self.consumed += bytes.len();
            if let Some(cancel) = &self.cancel {
                cancel.cancel();
            }
            Ok(bytes.len())
        }
    }
    // No metadata shortcut: this represents a growing/virtual regular file.
    let mut growing = Reader {
        consumed: 0,
        cancel: None,
    };
    assert!(read_contract_source(&mut growing, None).is_err());
    assert_eq!(growing.consumed, CONTRACT_FILE_MAX_BYTES + 1);

    let token = CancellationToken::new();
    let mut interrupted = Reader {
        consumed: 0,
        cancel: Some(token.clone()),
    };
    assert!(matches!(
        read_contract_source(&mut interrupted, Some(&token)),
        Err(ToolError::Cancelled { .. })
    ));
    assert_eq!(interrupted.consumed, 64 * 1024);
    interrupted.consumed = 0;
    assert!(matches!(
        read_contract_source(&mut interrupted, Some(&token)),
        Err(ToolError::Cancelled { .. })
    ));
    assert_eq!(interrupted.consumed, 0);
}

#[tokio::test]
async fn contract_source_directory_and_cancelled_calls_leave_targets_untouched() {
    let temporary = tempfile::tempdir().unwrap();
    fs::create_dir(temporary.path().join("directory")).unwrap();
    let path = temporary.path().join("plain.txt");
    fs::write(&path, b"seed").unwrap();
    let context = ToolContext::new(temporary.path());
    for operation in ["read", "write", "edit"] {
        assert!(
            run_contract_bounds_operation(operation, "directory", &context)
                .await
                .is_err()
        );
    }
    let token = CancellationToken::new();
    token.cancel();
    let cancelled = context.with_cancel_token(token);
    for operation in ["read", "write", "edit"] {
        let error = run_contract_bounds_operation(operation, "plain.txt", &cancelled)
            .await
            .unwrap_err();
        assert!(
            matches!(error, ToolError::Cancelled { .. }),
            "{operation}: {error}"
        );
        assert_eq!(fs::read(&path).unwrap(), b"seed");
        assert!(
            cancelled
                .require_fresh_file_read(&path, "plain.txt")
                .is_err()
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn contract_source_fifo_without_writer_and_hard_links_are_refused_promptly() {
    use std::os::unix::ffi::OsStrExt as _;
    let temporary = tempfile::tempdir().unwrap();
    let fifo = temporary.path().join("pipe");
    let cpath = std::ffi::CString::new(fifo.as_os_str().as_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(cpath.as_ptr(), 0o600) }, 0);
    let plain = temporary.path().join("plain.txt");
    fs::write(&plain, b"seed").unwrap();
    fs::hard_link(&plain, temporary.path().join("linked.txt")).unwrap();
    let context = ToolContext::new(temporary.path());
    for path in ["pipe", "linked.txt"] {
        for operation in ["read", "write", "edit"] {
            let error = tokio::time::timeout(
                Duration::from_secs(2),
                run_contract_bounds_operation(operation, path, &context),
            )
            .await
            .expect("must not block opening a FIFO")
            .expect_err("regular single-link target only");
            assert!(
                error.to_string().contains("regular"),
                "{operation}: {error}"
            );
        }
    }
    assert_eq!(fs::read(&plain).unwrap(), b"seed");
}

#[tokio::test]
async fn contract_read_newline_dense_ranges_preserve_trailing_and_empty_lines() {
    let temporary = tempfile::tempdir().unwrap();
    let text = "\n".repeat(2 * 1024 * 1024);
    fs::write(temporary.path().join("dense.txt"), &text).unwrap();
    let context = ToolContext::new(temporary.path());
    let result = ReadFileTool::execute_contract_read(
        json!({"path": "dense.txt", "offset": text.len() - 1, "limit": 2}),
        &context,
    )
    .await
    .unwrap();
    assert_eq!(
        result.content,
        format!(
            "[lines {}-{} of {} | {} bytes | truncated=false]\n{}: \n{}: ",
            text.len() - 1,
            text.len(),
            text.len(),
            text.len(),
            text.len() - 1,
            text.len()
        )
    );
    let metadata = result.metadata.as_ref().unwrap();
    assert_eq!(metadata["size"], text.len());
    assert_eq!(metadata["line_count"], text.len());
    assert_eq!(metadata["truncated"], false);
    let empty = ReadFileTool::execute_contract_read(
        json!({"path": "dense.txt", "offset": text.len(), "limit": 0}),
        &context,
    )
    .await
    .unwrap();
    // limit=0 selects nothing; there is no line range to footer about.
    assert_eq!(
        empty.content,
        format!(
            "[lines 0-0 of {} | {} bytes | truncated=true]",
            text.len(),
            text.len()
        )
    );
}

#[tokio::test]
async fn contract_read_handles_empty_file_and_pdf_pages() {
    let temporary = tempfile::tempdir().expect("tempdir");
    fs::write(temporary.path().join("empty.txt"), "").expect("empty fixture");
    fs::write(temporary.path().join("plain.txt"), "hello\n").expect("plain fixture");
    let pdf_path = temporary.path().join("doc.pdf");
    fs::write(&pdf_path, b"%PDF-1.7\n%%EOF").expect("pdf fixture");
    let context = ToolContext::new(temporary.path());

    let empty = ReadFileTool::execute_contract_read(json!({"path": "empty.txt"}), &context)
        .await
        .expect("empty file read");
    assert_eq!(
        empty.content,
        "[lines 0-0 of 0 | 0 bytes | truncated=false]"
    );
    let empty_meta = empty.metadata.as_ref().expect("metadata");
    assert_eq!(empty_meta["size"], 0);
    assert_eq!(empty_meta["line_count"], 0);
    assert_eq!(empty_meta["truncated"], false);

    let oob =
        ReadFileTool::execute_contract_read(json!({"path": "empty.txt", "offset": 2}), &context)
            .await
            .expect_err("offset beyond empty file");
    assert!(oob.to_string().contains("(0 lines total)"), "{oob}");

    let plain_with_pages =
        ReadFileTool::execute_contract_read(json!({"path": "plain.txt", "pages": "1-2"}), &context)
            .await
            .expect("pages ignored for non-pdf");
    assert_eq!(
        plain_with_pages.content,
        "[lines 1-1 of 1 | 6 bytes | truncated=false]\n1: hello"
    );

    let missing_bin = temporary.path().join("missing-pdftotext");
    let invalid_pages = ReadFileTool::execute_contract_read_with_pdf(
        json!({"path": "doc.pdf", "pages": "5-2"}),
        &context,
        super::super::pdf::PdfTextCommand::test(
            missing_bin.as_os_str(),
            Duration::from_secs(1),
            None,
        ),
    )
    .await
    .expect_err("invalid pdf page range must fail");
    assert!(
        matches!(invalid_pages, ToolError::InvalidInput { .. }),
        "{invalid_pages:?}"
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let fake_pdf = temporary.path().join("fake-pdftotext");
        fs::write(
            &fake_pdf,
            "#!/bin/sh\nprintf 'args:%s followed by padding to make this extracted line oversized\\nsecond line\\n' \"$*\"\n",
        )
        .expect("fake pdftotext");
        fs::set_permissions(&fake_pdf, fs::Permissions::from_mode(0o755)).expect("chmod");
        let extracted = ReadFileTool::execute_contract_read_with_pdf(
            json!({"path": "doc.pdf", "pages": "2-4"}),
            &context,
            super::super::pdf::PdfTextCommand::test(
                fake_pdf.as_os_str(),
                Duration::from_secs(5),
                None,
            ),
        )
        .await
        .expect("pdf read with pages");
        assert!(
            extracted.content.starts_with(
                "[lines 1-2 of 2 | 14 bytes | truncated=false]\n1: args:-layout -f 2 -l 4 "
            ),
            "{}",
            extracted.content
        );
        assert!(
            extracted.content.ends_with("\n2: second line"),
            "{}",
            extracted.content
        );
        let meta = extracted.metadata.as_ref().expect("pdf metadata");
        assert_eq!(meta["size"], 14);
        assert_eq!(meta["line_count"], 2);
        assert_eq!(meta["truncated"], false);

        let budgeted = ReadFileTool::execute_contract_read_with_pdf(
            json!({"path": "doc.pdf", "pages": "2-4", "max_bytes": 64}),
            &context,
            super::super::pdf::PdfTextCommand::test(
                fake_pdf.as_os_str(),
                Duration::from_secs(5),
                None,
            ),
        )
        .await
        .expect("budgeted PDF read with the same page range");
        let (body_with_header, footer) = budgeted.content.rsplit_once("\n\n").expect("footer");
        let (_, body) = body_with_header.split_once('\n').expect("header");
        assert!(body.starts_with("1: args:-layout -f 2 -l 4 "));
        assert!(body.ends_with("... [line truncated by byte budget]"));
        assert!(body.len() <= 64);
        assert!(footer.contains("Continue with offset=2. Add expected_hash="));
    }
}

#[tokio::test]
async fn contract_read_rejects_images_on_unsupported_route_but_reads_text() {
    let temporary = tempfile::tempdir().expect("tempdir");
    fs::write(
        temporary.path().join("shot.png"),
        crate::image_attach::test_support::PNG_1X1,
    )
    .expect("png fixture");
    fs::write(temporary.path().join("plain.png"), "not an image\n").expect("text fixture");
    let mut context = ToolContext::new(temporary.path());
    context.route_capabilities.image_input = codewhale_config::route::CapabilityState::Unsupported;

    let error = ReadFileTool::execute_contract_read(json!({"path": "shot.png"}), &context)
        .await
        .expect_err("image read must fail on non-vision route");
    let message = error.to_string();
    assert!(
        message.contains("does not support image input") && message.contains("/model"),
        "{message}"
    );
    assert!(
        context
            .require_fresh_file_read(&temporary.path().join("shot.png"), "shot.png")
            .is_err()
    );

    let text = ReadFileTool::execute_contract_read(json!({"path": "plain.png"}), &context)
        .await
        .expect("non-image text file still reads on text-only route");
    assert_eq!(
        text.content,
        "[lines 1-1 of 1 | 13 bytes | truncated=false]\n1: not an image"
    );
}

#[tokio::test]
async fn contract_write_and_edit_reject_payload_or_line_ending_growth_before_mutation() {
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("plain.txt");
    let context = ToolContext::new(temporary.path());
    fs::write(&path, b"seed\r\n").unwrap();
    let resolved = context.resolve_path("plain.txt").unwrap();
    context.note_file_read(&resolved);
    let error = WriteFileTool::execute_contract_write(
        json!({"path": "plain.txt", "content": "x".repeat(CONTRACT_FILE_MAX_BYTES + 1)}),
        &context,
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("16 MiB processing cap"));
    for operation in ["write", "edit"] {
        let newlines = "\n".repeat(CONTRACT_FILE_MAX_BYTES / 2 + 1);
        let result = if operation == "write" {
            WriteFileTool::execute_contract_write(
                json!({"path": "plain.txt", "content": newlines}),
                &context,
            )
            .await
        } else {
            EditFileTool::execute_contract_edits(
                json!({"path": "plain.txt", "edits": [{"oldText": "seed", "newText": newlines}]}),
                &context,
            )
            .await
        };
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("16 MiB processing cap")
        );
        assert_eq!(fs::read(&path).unwrap(), b"seed\r\n");
        assert!(
            context
                .require_fresh_file_read(&resolved, "plain.txt")
                .is_ok()
        );
    }
}

#[tokio::test]
async fn contract_edit_rejects_oversized_intermediate_replacement_even_if_later_edit_shrinks() {
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("plain.txt");
    fs::write(&path, b"ab").unwrap();
    let context = ToolContext::new(temporary.path());
    let error = EditFileTool::execute_contract_edits(
        json!({"path": "plain.txt", "edits": [
            {"oldText": "a", "newText": ""},
            {"oldText": "b", "newText": "x".repeat(CONTRACT_FILE_MAX_BYTES)}
        ]}),
        &context,
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("16 MiB processing cap"));
    assert_eq!(fs::read(&path).unwrap(), b"ab");
}

#[tokio::test]
async fn contract_read_admits_only_an_image_the_user_attached_from_outside_the_workspace() {
    let workspace = tempfile::tempdir().expect("workspace");
    let outside = tempfile::tempdir().expect("outside");
    let shot = outside.path().join("Screenshot 2026-10-04 at 22.25.47.png");
    std::fs::write(&shot, crate::image_attach::test_support::PNG_1X1).expect("fixture");
    let stray = outside.path().join("stray.png");
    std::fs::write(&stray, crate::image_attach::test_support::PNG_1X1).expect("fixture");
    let prompt = codewhale_models::Message {
        role: codewhale_models::Role::User,
        content: vec![codewhale_models::ContentBlock::Text {
            text: format!("what is this?\n[Attached image: {}]", shot.display()),
            cache_control: None,
        }],
    };
    let context = ToolContext::new(workspace.path()).with_session_objects(
        crate::rlm::session::SessionObjectSnapshot::new(
            "session".to_string(),
            "model".to_string(),
            workspace.path().to_path_buf(),
            None,
            vec![prompt],
        ),
    );

    let image =
        ReadFileTool::execute_contract_read(json!({"path": shot.display().to_string()}), &context)
            .await
            .expect("the attached screenshot is readable");
    assert_eq!(image.content_blocks.len(), 1);

    let error =
        ReadFileTool::execute_contract_read(json!({"path": stray.display().to_string()}), &context)
            .await
            .expect_err("an outside image the user never attached stays refused");
    assert!(matches!(error, ToolError::PathEscape { .. }), "{error:?}");
}

#[tokio::test]
async fn contract_edit_returns_bounded_unified_diff_and_truncates_large_diffs() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let context = ToolContext::new(temporary.path());

    let rs_path = temporary.path().join("sample.rs");
    std::fs::write(&rs_path, "fn main() {\n    let x = 1;\n}\n").expect("fixture");
    let small = EditFileTool::execute_contract_edits(
        json!({
            "path": "sample.rs",
            "edits": [{"oldText": "let x = 1;", "newText": "let   x=2;"}]
        }),
        &context,
    )
    .await
    .expect("small edit");
    assert_eq!(
        small.content.lines().next(),
        Some("Successfully replaced 1 block(s) in sample.rs.")
    );
    assert!(
        small.content.contains("--- a/sample.rs"),
        "{}",
        small.content
    );
    assert!(
        small.content.contains("+++ b/sample.rs"),
        "{}",
        small.content
    );
    assert!(
        small.content.contains("-    let x = 1;"),
        "{}",
        small.content
    );
    let final_rs = std::fs::read_to_string(&rs_path).expect("read rs");
    let expected_line = final_rs
        .lines()
        .find(|line| line.contains('2'))
        .expect("updated line");
    assert!(
        small.content.contains(&format!("+{expected_line}")),
        "{}",
        small.content
    );

    let big_before: String = (0..220).map(|i| format!("before_line_{i:03}\n")).collect();
    let big_after: String = (0..220).map(|i| format!("after_line_{i:03}\n")).collect();
    let big_path = temporary.path().join("big.txt");
    std::fs::write(&big_path, &big_before).expect("fixture");
    let big = EditFileTool::execute_contract_edits(
        json!({
            "path": "big.txt",
            "edits": [{"oldText": big_before, "newText": big_after}]
        }),
        &context,
    )
    .await
    .expect("large edit");
    assert_eq!(
        big.content.lines().next(),
        Some("Successfully replaced 1 block(s) in big.txt.")
    );
    assert!(big.content.contains("diff truncated:"), "{}", big.content);
    assert!(big.content.contains("+220/-220"), "{}", big.content);
    assert!(
        big.content.len() <= CONTRACT_DIFF_MAX_BYTES + 512,
        "content too large: {}",
        big.content.len()
    );
    let full_meta_diff = big.metadata.as_ref().expect("metadata")["mutation"]["diff"]
        .as_str()
        .expect("diff string");
    assert!(full_meta_diff.contains("+after_line_219"));

    let created_body: String = (0..180).map(|i| format!("created_line_{i:03}\n")).collect();
    let created = WriteFileTool::execute_contract_write(
        json!({"path": "brand_new.txt", "content": created_body}),
        &context,
    )
    .await
    .expect("create large file");
    assert!(
        created.content.starts_with("Successfully wrote "),
        "{}",
        created.content
    );
    assert!(
        created.content.contains("created file has 180 lines"),
        "{}",
        created.content
    );
    assert!(
        created.content.len() <= CONTRACT_CREATE_PREVIEW_MAX_BYTES + 512,
        "created content too large: {}",
        created.content.len()
    );

    let updated = WriteFileTool::execute_contract_write(
        json!({"path": "sample.rs", "content": "fn main() {\n    let x = 99;\n}\n"}),
        &context,
    )
    .await
    .expect("update existing file");
    assert!(
        updated.content.starts_with("Successfully wrote "),
        "{}",
        updated.content
    );
    assert!(
        updated.content.contains("+    let x = 99;"),
        "{}",
        updated.content
    );
}

#[test]
fn apply_contract_edits_accepts_unique_exact_match_despite_fuzzy_ambiguity() {
    let base = "let a = \"hi\";\nlet a = “hi”;\n";
    let updated = apply_contract_edits(
        base,
        &[ContractEdit {
            index: 0,
            old_text: "let a = \"hi\";".to_string(),
            new_text: "let a = \"bye\";".to_string(),
        }],
        "quotes.rs",
        false,
    )
    .expect("unique exact match must succeed even when fuzzy matches 2");
    assert_eq!(updated, "let a = \"bye\";\nlet a = “hi”;\n");

    let ws_base = "line one\nline one   \n";
    let ws_updated = apply_contract_edits(
        ws_base,
        &[ContractEdit {
            index: 0,
            old_text: "line one\n".to_string(),
            new_text: "LINE ONE\n".to_string(),
        }],
        "spaces.txt",
        false,
    )
    .expect("unique exact match with trailing-space twin must succeed");
    assert_eq!(ws_updated, "LINE ONE\nline one   \n");
}

#[test]
fn apply_contract_edits_uses_fuzzy_fallback_per_edit_without_mutating_exact_items() {
    let base = "alpha “keep”   \nmid\nShe said “hello”—today.\n";
    let updated = apply_contract_edits(
        base,
        &[
            ContractEdit {
                index: 0,
                old_text: "alpha".to_string(),
                new_text: "ALPHA".to_string(),
            },
            ContractEdit {
                index: 1,
                old_text: "She said \"hello\"-today.".to_string(),
                new_text: "She said hello.".to_string(),
            },
        ],
        "mixed.txt",
        false,
    )
    .expect("mixed exact + fuzzy batch");
    assert_eq!(updated, "ALPHA “keep”   \nmid\nShe said hello.\n");

    let overlap = apply_contract_edits(
        "She said “hello” today\n",
        &[
            ContractEdit {
                index: 0,
                old_text: "She said".to_string(),
                new_text: "He said".to_string(),
            },
            ContractEdit {
                index: 1,
                old_text: "said \"hello\"".to_string(),
                new_text: "whispered hi".to_string(),
            },
        ],
        "overlap.txt",
        false,
    )
    .expect_err("overlapping exact and fuzzy edits must fail");
    assert!(overlap.to_string().contains("overlap"), "{overlap}");
}

#[test]
fn contract_edit_not_found_includes_closest_match_snippet() {
    let base = "fn alpha() {\n    let count = 1;\n    println!(\"{count}\");\n}\n";
    let error = apply_contract_edits(
        base,
        &[ContractEdit {
            index: 0,
            old_text: "fn alpha() {\n    let count = 2;\n    println!(\"{count}\");\n}".to_string(),
            new_text: "fn alpha() {}".to_string(),
        }],
        "src/lib.rs",
        false,
    )
    .expect_err("mismatch must fail");
    let message = error.to_string();
    assert!(
        message.contains("Could not find the text in src/lib.rs."),
        "{message}"
    );
    assert!(
        message.contains("The old text must match the file exactly"),
        "{message}"
    );
    assert!(message.contains("NFKC"), "{message}");
    assert!(message.contains("normalized automatically"), "{message}");
    assert!(
        message.contains("per-line trailing whitespace"),
        "{message}"
    );
    assert!(message.contains("Closest match (lines 1-4"), "{message}");
    assert!(message.contains("2\t    let count = 1;"), "{message}");
    assert!(
        message.contains("first differing line is line 2"),
        "{message}"
    );

    let first_line_wrong = apply_contract_edits(
        base,
        &[ContractEdit {
            index: 0,
            old_text: "// stale comment\n    let count = 1;\n    println!(\"{count}\");\n}"
                .to_string(),
            new_text: "fn beta() {}".to_string(),
        }],
        "src/lib.rs",
        false,
    )
    .expect_err("first-line mismatch must fail");
    let first_msg = first_line_wrong.to_string();
    assert!(
        first_msg.contains("Closest match (lines 1-4"),
        "{first_msg}"
    );
    assert!(
        first_msg.contains("first differing line is line 1"),
        "{first_msg}"
    );
}

#[test]
fn contract_edit_not_found_for_multi_edit_names_the_edit_and_the_real_contract() {
    let base = "alpha\nbeta\n";
    let error = apply_contract_edits(
        base,
        &[
            ContractEdit {
                index: 0,
                old_text: "alpha".to_string(),
                new_text: "ALPHA".to_string(),
            },
            ContractEdit {
                index: 1,
                old_text: "beta with drifted indentation".to_string(),
                new_text: "BETA".to_string(),
            },
        ],
        "multi.txt",
        false,
    )
    .expect_err("second-edit miss must fail the batch");
    let message = error.to_string();
    assert!(
        message.contains("Could not find edits[1] in multi.txt."),
        "{message}"
    );
    assert!(
        message.contains("The oldText must match the file exactly"),
        "{message}"
    );
    assert!(message.contains("NFKC"), "{message}");
    assert!(message.contains("normalized automatically"), "{message}");
    assert!(
        message.contains("per-line trailing whitespace"),
        "{message}"
    );
}

#[test]
fn edit_file_description_discloses_the_punctuation_and_line_ending_fallback() {
    let d = EditFileTool.description();
    assert!(
        d.contains("punctuation/line-ending normalization fallbacks"),
        "{d}"
    );
}

#[tokio::test]
async fn contract_read_on_a_directory_names_it_and_points_to_listing_tools() {
    let temporary = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir(temporary.path().join("src")).expect("mkdir");
    let context = ToolContext::new(temporary.path());

    let error = ReadFileTool::execute_contract_read(json!({"path": "src"}), &context)
        .await
        .expect_err("directory read must fail")
        .to_string();
    assert!(error.contains("path is a directory"), "{error}");
    assert!(error.contains("list_dir"), "{error}");
}

#[cfg(unix)]
#[test]
fn symlinked_parent_directory_is_refused_by_read_and_read_file() {
    use std::os::unix::fs::symlink;

    let _env_lock = crate::test_support::lock_test_env();
    let workspace = tempfile::tempdir().expect("workspace");
    let outside = tempfile::tempdir().expect("outside");
    let denied = tempfile::tempdir().expect("denied");
    let outside_secret = outside.path().join("secret.txt");
    let denied_secret = denied.path().join("vault.txt");
    fs::write(&outside_secret, "outside-secret\n").expect("write outside");
    fs::write(&denied_secret, "denied-vault-secret\n").expect("write denied");

    symlink(outside.path(), workspace.path().join("escape_parent")).expect("escape symlink");
    symlink(denied.path(), workspace.path().join("denied_parent")).expect("denied symlink");

    let real_parent = workspace.path().join("swapped_parent");
    fs::create_dir(&real_parent).expect("create real parent");
    fs::write(real_parent.join("vault.txt"), "benign\n").expect("write benign");

    let denylist = codewhale_sandbox::read_guard::ReadDenylist::build(
        true,
        &[denied.path().to_path_buf()],
        &[],
    );
    codewhale_sandbox::read_guard::with_test_active_denylist(denylist, || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        rt.block_on(async {
            let ctx = ToolContext::new(workspace.path());
            let trusted_ctx = ToolContext::new(workspace.path()).with_trust_mode(true);

            let escape_contract = ReadFileTool::execute_contract_read(
                json!({"path": "escape_parent/secret.txt"}),
                &ctx,
            )
            .await
            .expect_err("symlinked parent outside workspace must be refused by read");
            assert!(
                matches!(
                    escape_contract,
                    ToolError::PathEscape { .. } | ToolError::PermissionDenied { .. }
                ),
                "{escape_contract:?}"
            );

            let escape_legacy = ReadFileTool
                .execute(json!({"path": "escape_parent/secret.txt"}), &ctx)
                .await
                .expect_err("symlinked parent outside workspace must be refused by read_file");
            assert!(
                matches!(
                    escape_legacy,
                    ToolError::PathEscape { .. } | ToolError::PermissionDenied { .. }
                ),
                "{escape_legacy:?}"
            );

            for (label, current_ctx) in [("default", &ctx), ("trust_mode", &trusted_ctx)] {
                let denied_contract = ReadFileTool::execute_contract_read(
                    json!({"path": "denied_parent/vault.txt"}),
                    current_ctx,
                )
                .await
                .expect_err("symlinked parent into denied dir must be refused by read");
                assert!(
                    matches!(denied_contract, ToolError::PermissionDenied { .. }),
                    "{label}: {denied_contract:?}"
                );
                assert!(
                    !denied_contract
                        .to_string()
                        .contains(&denied.path().display().to_string()),
                    "{label}: {denied_contract}"
                );

                let denied_legacy = ReadFileTool
                    .execute(json!({"path": "denied_parent/vault.txt"}), current_ctx)
                    .await
                    .expect_err("symlinked parent into denied dir must be refused by read_file");
                assert!(
                    matches!(denied_legacy, ToolError::PermissionDenied { .. }),
                    "{label}: {denied_legacy:?}"
                );
                assert!(
                    !denied_legacy
                        .to_string()
                        .contains(&denied.path().display().to_string()),
                    "{label}: {denied_legacy}"
                );
            }

            let plan =
                resolve_read_open_plan(&ctx, "swapped_parent/vault.txt", "read", false, true)
                    .await
                    .expect("plan resolved while parent is a real directory");
            fs::remove_dir_all(&real_parent).expect("remove real parent");
            symlink(denied.path(), &real_parent).expect("swap parent with denied symlink");
            let raced = open_verified_read_handle(&plan, true, true, true)
                .expect_err("parent directory swapped for symlink must fail at openat");
            assert!(
                matches!(raced, ToolError::PermissionDenied { .. }),
                "{raced:?}"
            );
        });
    });
}

#[tokio::test]
async fn verify_opened_read_file_catches_denied_descriptor_and_outside_descriptor() {
    let _env_lock = crate::test_support::lock_test_env();
    let workspace = tempfile::tempdir().expect("workspace");
    let denied = tempfile::tempdir().expect("denied");
    let outside = tempfile::tempdir().expect("outside");
    let denied_file = denied.path().join("token.txt");
    let outside_file = outside.path().join("other.txt");
    fs::write(&denied_file, "secret-token\n").expect("write denied");
    fs::write(&outside_file, "outside-data\n").expect("write outside");

    let workspace_canonical = workspace.path().canonicalize().expect("canonical ws");
    let trusted_ctx = ToolContext::new(workspace.path()).with_trust_mode(true);
    let trusted_boundary = OpenedReadBoundary::from_context(
        &trusted_ctx,
        "read",
        "innocuous.txt",
        workspace_canonical.clone(),
        None,
        true,
    )
    .await;
    let default_ctx = ToolContext::new(workspace.path());
    let default_boundary = OpenedReadBoundary::from_context(
        &default_ctx,
        "read_file",
        "notes.txt",
        workspace_canonical,
        None,
        true,
    )
    .await;
    let denylist = codewhale_sandbox::read_guard::ReadDenylist::build(
        true,
        &[denied.path().to_path_buf()],
        &[],
    );
    codewhale_sandbox::read_guard::with_test_active_denylist(denylist, || {
        let denied_handle = fs::File::open(&denied_file).expect("open denied fixture");
        let err = verify_opened_read_file(&denied_handle, &trusted_boundary)
            .expect_err("opened fd inside denied directory must be refused");
        assert!(matches!(err, ToolError::PermissionDenied { .. }), "{err:?}");
        assert!(err.to_string().contains("innocuous.txt"), "{err}");
        assert!(
            !err.to_string()
                .contains(&denied.path().display().to_string()),
            "{err}"
        );

        let outside_handle = fs::File::open(&outside_file).expect("open outside fixture");
        let outside_err = verify_opened_read_file(&outside_handle, &default_boundary)
            .expect_err("opened fd outside allowed roots must be refused");
        assert!(
            matches!(outside_err, ToolError::PermissionDenied { .. }),
            "{outside_err:?}"
        );
    });
}

#[cfg(unix)]
#[tokio::test]
async fn pdf_read_with_pages_uses_verified_staged_bytes_instead_of_reopening_path() {
    use std::os::unix::fs::PermissionsExt as _;

    let workspace = tempfile::tempdir().expect("workspace");
    let pdf_path = workspace.path().join("report.pdf");
    let payload = b"%PDF-1.7\nverified-body\n%%EOF";
    fs::write(&pdf_path, payload).expect("write pdf");
    let fake_pdf = workspace.path().join("fake-pdftotext");
    fs::write(
        &fake_pdf,
        "#!/bin/sh\nprintf 'args:%s\\n' \"$*\"\ncat \"$6\"\n",
    )
    .expect("write fake pdftotext");
    fs::set_permissions(&fake_pdf, fs::Permissions::from_mode(0o755)).expect("chmod");

    let context = ToolContext::new(workspace.path());
    let command =
        super::super::pdf::PdfTextCommand::test(fake_pdf.as_os_str(), Duration::from_secs(5), None);

    let contract = ReadFileTool::execute_contract_read_with_pdf(
        json!({"path": "report.pdf", "pages": "2-4"}),
        &context,
        command,
    )
    .await
    .expect("contract pdf read");
    assert!(
        contract.content.contains("-layout -f 2 -l 4 "),
        "{}",
        contract.content
    );
    assert!(
        contract.content.contains("verified-body"),
        "{}",
        contract.content
    );
    assert!(
        !contract.content.contains(&pdf_path.display().to_string()),
        "pdftotext must read staged bytes, not reopen the workspace path: {}",
        contract.content
    );

    let legacy = ReadFileTool::execute_legacy_read_with_pdf(
        json!({"path": "report.pdf", "pages": "2-4"}),
        &context,
        command,
    )
    .await
    .expect("legacy pdf read");
    assert!(
        legacy.content.contains("-layout -f 2 -l 4 "),
        "{}",
        legacy.content
    );
    assert!(
        legacy.content.contains("verified-body"),
        "{}",
        legacy.content
    );
    assert!(
        !legacy.content.contains(&pdf_path.display().to_string()),
        "legacy read_file pdftotext must read staged bytes, not reopen the workspace path: {}",
        legacy.content
    );
}

#[cfg(unix)]
#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn verify_opened_read_file_blocks_unlinked_credential_file_behind_symlinked_home() {
    let _env_lock = crate::test_support::lock_test_env();
    let root = tempfile::tempdir().expect("tempdir");
    let real_home = root.path().join("real-home");
    let alias_home = root.path().join("alias-home");
    let workspace = root.path().join("workspace");
    fs::create_dir_all(&real_home).expect("real home");
    fs::create_dir_all(&workspace).expect("workspace");
    std::os::unix::fs::symlink(&real_home, &alias_home).expect("symlink home");
    let _codewhale_home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", &alias_home);
    let _config_path = crate::test_support::EnvVarGuard::remove("CODEWHALE_CONFIG_PATH");
    let _legacy_config_path = crate::test_support::EnvVarGuard::remove("DEEPSEEK_CONFIG_PATH");

    let config_file = real_home.join("config.toml");
    fs::write(&config_file, "api_key = \"secret\"\n").expect("write config");
    let opened = fs::File::open(&config_file).expect("open config");
    fs::remove_file(&config_file).expect("unlink config while held open");

    let workspace_canonical = workspace.canonicalize().expect("canonical ws");
    let ctx = ToolContext::new(&workspace).with_trust_mode(true);
    let boundary = OpenedReadBoundary::from_context(
        &ctx,
        "read",
        "config.toml",
        workspace_canonical,
        None,
        true,
    )
    .await;
    let err = verify_opened_read_file(&opened, &boundary)
        .expect_err("unlinked config.toml behind symlinked home must stay blocked");
    assert!(matches!(err, ToolError::PermissionDenied { .. }), "{err:?}");
    assert!(
        err.to_string()
            .contains("cannot expose Codewhale configuration or credential-store"),
        "{err}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn read_file_refuses_hardlink_outside_workspace_and_classifies_workspace_directory() {
    let workspace = tempfile::tempdir().expect("workspace");
    let outside = tempfile::tempdir().expect("outside");
    let subdir = workspace.path().join("subdir");
    fs::create_dir_all(&subdir).expect("subdir");

    let original = outside.path().join("secret.txt");
    let linked = outside.path().join("alias.txt");
    fs::write(&original, "secret\n").expect("write original");
    fs::hard_link(&original, &linked).expect("hardlink outside");

    let ctx = ToolContext::new(workspace.path()).with_trust_mode(true);
    let link_err = ReadFileTool
        .execute(json!({"path": linked.to_string_lossy()}), &ctx)
        .await
        .expect_err("hardlinked outside file must be refused by read_file");
    assert!(
        matches!(link_err, ToolError::PermissionDenied { .. }),
        "{link_err:?}"
    );

    let dir_err = ReadFileTool
        .execute(json!({"path": "subdir"}), &ctx)
        .await
        .expect_err("directory must fail with directory error");
    assert!(
        matches!(dir_err, ToolError::ExecutionFailed { .. })
            && dir_err.to_string().contains("path is a directory"),
        "{dir_err:?}"
    );
}

#[tokio::test]
async fn list_dir_reads_trusted_external_and_read_only_root_and_preserves_error_contracts() {
    let workspace = tempfile::tempdir().expect("workspace");
    let trusted = tempfile::tempdir().expect("trusted");
    let ro_root = tempfile::tempdir().expect("read-only root");

    fs::write(trusted.path().join("alpha.txt"), "hello").expect("write alpha");
    fs::create_dir_all(trusted.path().join("nested")).expect("mkdir nested");
    fs::write(ro_root.path().join("guide.md"), "# guide").expect("write guide");

    let trusted_canon = trusted.path().canonicalize().expect("canon trusted");
    let ro_canon = ro_root.path().canonicalize().expect("canon ro");
    let ctx = ToolContext::new(workspace.path())
        .with_trusted_external_paths(vec![trusted_canon.clone()])
        .with_read_only_roots(vec![ro_canon.clone()]);

    let trusted_out = ListDirTool
        .execute(json!({"path": trusted_canon.to_string_lossy()}), &ctx)
        .await
        .expect("trusted external dir should list");
    let trusted_json: Value =
        serde_json::from_str(&trusted_out.content).expect("trusted list_dir json");
    let trusted_entries = trusted_json.as_array().expect("trusted entries array");
    assert!(
        trusted_entries
            .iter()
            .any(|e| e["name"] == "alpha.txt" && e["is_dir"] == false),
        "{trusted_json}"
    );
    assert!(
        trusted_entries
            .iter()
            .any(|e| e["name"] == "nested" && e["is_dir"] == true),
        "{trusted_json}"
    );

    let ro_out = ListDirTool
        .execute(json!({"path": ro_canon.to_string_lossy()}), &ctx)
        .await
        .expect("read-only root should list");
    let ro_json: Value = serde_json::from_str(&ro_out.content).expect("ro list_dir json");
    assert!(
        ro_json
            .as_array()
            .expect("ro entries array")
            .iter()
            .any(|e| e["name"] == "guide.md" && e["is_dir"] == false),
        "{ro_json}"
    );

    let file_err = ListDirTool
        .execute(
            json!({"path": trusted_canon.join("alpha.txt").to_string_lossy()}),
            &ctx,
        )
        .await
        .expect_err("regular file must fail list_dir");
    assert!(
        matches!(file_err, ToolError::ExecutionFailed { .. })
            && file_err.to_string().contains("Failed to read directory"),
        "{file_err:?}"
    );

    let missing_err = ListDirTool
        .execute(json!({"path": "does-not-exist"}), &ctx)
        .await
        .expect_err("missing dir must fail list_dir");
    assert!(
        matches!(missing_err, ToolError::ExecutionFailed { .. })
            && missing_err.to_string().contains("Failed to read directory"),
        "{missing_err:?}"
    );

    let cancel = CancellationToken::new();
    cancel.cancel();
    let cancelled_ctx = ctx.with_cancel_token(cancel);
    let cancel_err = ListDirTool
        .execute(
            json!({"path": trusted_canon.to_string_lossy()}),
            &cancelled_ctx,
        )
        .await
        .expect_err("cancelled list_dir must fail");
    assert!(
        matches!(cancel_err, ToolError::Cancelled { .. }),
        "{cancel_err:?}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn list_dir_refuses_post_plan_symlink_swap_for_workspace_and_outside_targets() {
    let workspace = tempfile::tempdir().expect("workspace");
    let trusted = tempfile::tempdir().expect("trusted");
    let secret = tempfile::tempdir().expect("secret");
    fs::write(secret.path().join("flag.txt"), "secret").expect("write secret");

    let ws_sub = workspace.path().join("sub");
    fs::create_dir_all(&ws_sub).expect("mkdir sub");
    fs::write(ws_sub.join("ok.txt"), "ok").expect("write ok");

    let trusted_child = trusted.path().join("child");
    fs::create_dir_all(&trusted_child).expect("mkdir child");
    fs::write(trusted_child.join("ok.txt"), "ok").expect("write trusted ok");

    let trusted_canon = trusted.path().canonicalize().expect("canon trusted");
    let ctx =
        ToolContext::new(workspace.path()).with_trusted_external_paths(vec![trusted_canon.clone()]);

    let ws_plan = resolve_dir_open_plan(&ctx, "sub").await.expect("plan ws");
    fs::remove_dir_all(&ws_sub).expect("remove sub");
    std::os::unix::fs::symlink(secret.path(), &ws_sub).expect("swap ws symlink");
    let ws_err = list_dir_from_plan(&ws_plan, None)
        .expect_err("swapped workspace dir symlink must be refused");
    assert!(
        matches!(ws_err, ToolError::PermissionDenied { .. }),
        "{ws_err:?}"
    );

    let outside_plan = resolve_dir_open_plan(&ctx, &trusted_canon.join("child").to_string_lossy())
        .await
        .expect("plan outside");
    fs::remove_dir_all(&trusted_child).expect("remove child");
    std::os::unix::fs::symlink(secret.path(), &trusted_child).expect("swap outside symlink");
    let outside_err = list_dir_from_plan(&outside_plan, None)
        .expect_err("swapped outside dir symlink must be refused");
    assert!(
        matches!(outside_err, ToolError::PermissionDenied { .. }),
        "{outside_err:?}"
    );

    let cancel = CancellationToken::new();
    cancel.cancel();
    let cancel_err = list_dir_from_plan(&outside_plan, Some(&cancel))
        .expect_err("cancelled outside plan must fail");
    assert!(
        matches!(cancel_err, ToolError::Cancelled { .. }),
        "{cancel_err:?}"
    );
}

#[test]
fn list_dir_description_pins_the_listing_cap_disclosure() {
    let description = ListDirTool.description();
    assert!(
        description.contains("Over 500 entries"),
        "the listing cap must stay disclosed: {description}"
    );
    assert!(
        description.contains("`entries`, `listed_entries`, `total_entries` and `truncated`"),
        "the truncation keys must stay disclosed: {description}"
    );
}

#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn non_strict_write_and_edit_refuse_credential_and_denied_pre_reads() {
    let _env_lock = crate::test_support::lock_test_env();
    let workspace = tempfile::tempdir().expect("workspace");
    let ws_canon = workspace.path().canonicalize().expect("canon ws");
    let cw_home = ws_canon.join("cw-home");
    fs::create_dir_all(&cw_home).expect("mkdir cw-home");
    let _codewhale_home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", &cw_home);
    let _config_path = crate::test_support::EnvVarGuard::remove("CODEWHALE_CONFIG_PATH");
    let _legacy_config_path = crate::test_support::EnvVarGuard::remove("DEEPSEEK_CONFIG_PATH");

    let config_file = cw_home.join("config.toml");
    let config_original = "api_key = \"sk-secret\"\n";
    fs::write(&config_file, config_original).expect("write config");
    let env_file = ws_canon.join(".env");
    let env_original = "SECRET=topsecret\n";
    fs::write(&env_file, env_original).expect("write .env");

    let trusted_ctx = ToolContext::new(&ws_canon).with_trust_mode(true);
    trusted_ctx.note_file_read(&config_file);
    trusted_ctx.note_file_read(&env_file);

    for target in [
        config_file.to_string_lossy().to_string(),
        ".env".to_string(),
    ] {
        let write_err = WriteFileTool
            .execute(
                json!({"path": &target, "content": "overwritten\n"}),
                &trusted_ctx,
            )
            .await
            .expect_err("write_file must refuse protected target");
        assert!(
            matches!(write_err, ToolError::PermissionDenied { .. }),
            "{target}: {write_err:?}"
        );

        let contract_write_err = WriteFileTool::execute_contract_write(
            json!({"path": &target, "content": "overwritten\n"}),
            &trusted_ctx,
        )
        .await
        .expect_err("contract write must refuse protected target");
        assert!(
            matches!(contract_write_err, ToolError::PermissionDenied { .. }),
            "{target}: {contract_write_err:?}"
        );

        let edit_err = EditFileTool
            .execute(
                json!({"path": &target, "search": "secret", "replace": "hacked"}),
                &trusted_ctx,
            )
            .await
            .expect_err("edit_file must refuse protected target");
        assert!(
            matches!(edit_err, ToolError::PermissionDenied { .. }),
            "{target}: {edit_err:?}"
        );

        let contract_edit_err = EditFileTool::execute_contract_edits(
            json!({"path": &target, "edits": [{"oldText": "secret", "newText": "hacked"}]}),
            &trusted_ctx,
        )
        .await
        .expect_err("contract edit must refuse protected target");
        assert!(
            matches!(contract_edit_err, ToolError::PermissionDenied { .. }),
            "{target}: {contract_edit_err:?}"
        );
    }

    let default_ctx = ToolContext::new(&ws_canon);
    default_ctx.note_file_read(&config_file);
    default_ctx.note_file_read(&env_file);
    for target in ["cw-home/config.toml", ".env"] {
        let confined_err = WriteFileTool
            .execute(
                json!({"path": target, "content": "overwritten\n"}),
                &default_ctx,
            )
            .await
            .expect_err("confined write_file must refuse existing protected target");
        assert!(
            matches!(confined_err, ToolError::PermissionDenied { .. }),
            "{target}: {confined_err:?}"
        );
        let confined_contract_err = WriteFileTool::execute_contract_write(
            json!({"path": target, "content": "overwritten\n"}),
            &default_ctx,
        )
        .await
        .expect_err("confined contract write must refuse existing protected target");
        assert!(
            matches!(confined_contract_err, ToolError::PermissionDenied { .. }),
            "{target}: {confined_contract_err:?}"
        );
    }

    assert_eq!(
        fs::read_to_string(&config_file).expect("read config"),
        config_original
    );
    assert_eq!(
        fs::read_to_string(&env_file).expect("read .env"),
        env_original
    );

    WriteFileTool
        .execute(
            json!({"path": "fresh/notes.txt", "content": "hello\n"}),
            &trusted_ctx,
        )
        .await
        .expect("non-strict write_file creates new file");
    WriteFileTool::execute_contract_write(
        json!({"path": "fresh/contract.txt", "content": "world\n"}),
        &trusted_ctx,
    )
    .await
    .expect("non-strict contract write creates new file");
    let editable = ws_canon.join("editable.txt");
    fs::write(&editable, "alpha\nbeta\n").expect("write editable");
    trusted_ctx.note_file_read(&editable);
    EditFileTool
        .execute(
            json!({"path": "editable.txt", "search": "alpha", "replace": "ALPHA"}),
            &trusted_ctx,
        )
        .await
        .expect("non-strict edit_file succeeds");
    EditFileTool::execute_contract_edits(
        json!({"path": "editable.txt", "edits": [{"oldText": "beta", "newText": "BETA"}]}),
        &trusted_ctx,
    )
    .await
    .expect("non-strict contract edit succeeds");
    assert_eq!(
        fs::read_to_string(&editable).expect("read editable"),
        "ALPHA\nBETA\n"
    );
}

#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn write_allows_brand_new_dotenv_while_refusing_missing_credentials_and_contract_links() {
    let _env_lock = crate::test_support::lock_test_env();
    let workspace = tempfile::tempdir().expect("workspace");
    let ws_canon = workspace.path().canonicalize().expect("canon ws");
    let cw_home = ws_canon.join("cw-home");
    fs::create_dir_all(&cw_home).expect("mkdir cw-home");
    let _codewhale_home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", &cw_home);
    let _config_path = crate::test_support::EnvVarGuard::remove("CODEWHALE_CONFIG_PATH");
    let _legacy_config_path = crate::test_support::EnvVarGuard::remove("DEEPSEEK_CONFIG_PATH");

    let missing_config = cw_home.join("config.toml");
    let default_ctx = ToolContext::new(&ws_canon);
    let trusted_ctx = ToolContext::new(&ws_canon).with_trust_mode(true);

    for (ctx, target) in [
        (&default_ctx, "cw-home/config.toml".to_string()),
        (&trusted_ctx, missing_config.to_string_lossy().to_string()),
    ] {
        let w_err = WriteFileTool
            .execute(json!({"path": &target, "content": "hijack = true\n"}), ctx)
            .await
            .expect_err("write_file must refuse missing CODEWHALE_HOME/config.toml");
        assert!(
            matches!(w_err, ToolError::PermissionDenied { .. }),
            "{target}: {w_err:?}"
        );
        let cw_err = WriteFileTool::execute_contract_write(
            json!({"path": &target, "content": "hijack = true\n"}),
            ctx,
        )
        .await
        .expect_err("contract write must refuse missing CODEWHALE_HOME/config.toml");
        assert!(
            matches!(cw_err, ToolError::PermissionDenied { .. }),
            "{target}: {cw_err:?}"
        );
    }
    assert!(!missing_config.exists());

    for ctx in [&default_ctx, &trusted_ctx] {
        let hash_err = WriteFileTool
            .execute(
                json!({"path": ".env", "content": "NEW=1\n", "expected_hash": "sha256:deadbeef"}),
                ctx,
            )
            .await
            .expect_err("expected_hash on missing .env must fail closed with PermissionDenied");
        assert!(
            matches!(hash_err, ToolError::PermissionDenied { .. }),
            "{hash_err:?}"
        );
    }

    let env_ws_1 = tempfile::tempdir().expect("env_ws_1");
    let env_ctx_1 = ToolContext::new(env_ws_1.path()).with_trust_mode(true);
    WriteFileTool::execute_contract_write(
        json!({"path": ".env", "content": "CREATED_CONTRACT=1\n"}),
        &env_ctx_1,
    )
    .await
    .expect("non-strict contract write creates brand-new .env");
    assert_eq!(
        fs::read_to_string(env_ws_1.path().join(".env")).expect("read created .env"),
        "CREATED_CONTRACT=1\n"
    );
    let overwrite_1 = WriteFileTool::execute_contract_write(
        json!({"path": ".env", "content": "OVERWRITTEN=1\n"}),
        &env_ctx_1,
    )
    .await
    .expect_err("non-strict contract write must refuse existing .env");
    assert!(
        matches!(overwrite_1, ToolError::PermissionDenied { .. }),
        "{overwrite_1:?}"
    );
    assert_eq!(
        fs::read_to_string(env_ws_1.path().join(".env")).expect("unchanged .env"),
        "CREATED_CONTRACT=1\n"
    );

    let env_ws_2 = tempfile::tempdir().expect("env_ws_2");
    let env_ctx_2 = ToolContext::new(env_ws_2.path()).with_trust_mode(true);
    WriteFileTool
        .execute(
            json!({"path": ".env", "content": "CREATED_LEGACY=1\n"}),
            &env_ctx_2,
        )
        .await
        .expect("non-strict write_file creates brand-new .env");
    assert_eq!(
        fs::read_to_string(env_ws_2.path().join(".env")).expect("read created .env"),
        "CREATED_LEGACY=1\n"
    );
    let overwrite_2 = WriteFileTool
        .execute(
            json!({"path": ".env", "content": "OVERWRITTEN=1\n"}),
            &env_ctx_2,
        )
        .await
        .expect_err("non-strict write_file must refuse existing .env");
    assert!(
        matches!(overwrite_2, ToolError::PermissionDenied { .. }),
        "{overwrite_2:?}"
    );
    assert_eq!(
        fs::read_to_string(env_ws_2.path().join(".env")).expect("unchanged .env"),
        "CREATED_LEGACY=1\n"
    );

    #[cfg(unix)]
    {
        let outside = tempfile::tempdir().expect("outside");
        let outside_secret = outside.path().join("secret.txt");
        fs::write(&outside_secret, "outside\n").expect("write outside");

        let original = ws_canon.join("orig.txt");
        let hardlinked = ws_canon.join("hardlinked.txt");
        fs::write(&original, "hello\n").expect("write orig");
        fs::hard_link(&original, &hardlinked).expect("hardlink");

        let edit_hl_err = EditFileTool::execute_contract_edits(
            json!({"path": "hardlinked.txt", "edits": [{"oldText": "hello", "newText": "bye"}]}),
            &default_ctx,
        )
        .await
        .expect_err("contract edit must refuse hardlink with PermissionDenied");
        assert!(
            matches!(edit_hl_err, ToolError::PermissionDenied { .. }),
            "{edit_hl_err:?}"
        );

        let write_hl_err = WriteFileTool::execute_contract_write(
            json!({"path": "hardlinked.txt", "content": "bye\n"}),
            &trusted_ctx,
        )
        .await
        .expect_err("non-strict contract write must refuse hardlink with PermissionDenied");
        assert!(
            matches!(write_hl_err, ToolError::PermissionDenied { .. }),
            "{write_hl_err:?}"
        );

        let swap_file = ws_canon.join("swap.txt");
        fs::write(&swap_file, "ok\n").expect("write swap");
        let swap_plan = resolve_read_open_plan(&default_ctx, "swap.txt", "edit", false, false)
            .await
            .expect("plan swap");
        fs::remove_file(&swap_file).expect("remove swap");
        std::os::unix::fs::symlink(&outside_secret, &swap_file).expect("symlink swap");
        let swap_err = load_contract_source(swap_plan, true, &default_ctx)
            .await
            .expect_err("swapped leaf symlink must fail with PermissionDenied");
        assert!(
            matches!(swap_err, ToolError::PermissionDenied { .. }),
            "{swap_err:?}"
        );

        let swap_dir = ws_canon.join("swap_dir");
        fs::create_dir(&swap_dir).expect("mkdir swap_dir");
        fs::write(swap_dir.join("secret.txt"), "ok\n").expect("write swap_dir file");
        let dir_plan =
            resolve_read_open_plan(&default_ctx, "swap_dir/secret.txt", "edit", false, false)
                .await
                .expect("plan swap_dir");
        fs::remove_dir_all(&swap_dir).expect("remove swap_dir");
        std::os::unix::fs::symlink(outside.path(), &swap_dir).expect("symlink swap_dir");
        let dir_err = load_contract_source(dir_plan, true, &default_ctx)
            .await
            .expect_err("swapped parent dir symlink must fail with PermissionDenied");
        assert!(
            matches!(dir_err, ToolError::PermissionDenied { .. }),
            "{dir_err:?}"
        );
    }
}
