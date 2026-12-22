use super::*;
use serde_json::json;
use tempfile::tempdir;

#[tokio::test]
async fn lowercase_read_returns_a_typed_image_block() {
    let tmp = tempdir().expect("tempdir");
    let path = tmp.path().join("shot.png");
    std::fs::write(&path, crate::image_attach::test_support::PNG_1X1).expect("write png");
    let context = ToolContext::new(tmp.path().to_path_buf());

    let rich = ReadTool
        .execute_rich(json!({ "path": "shot.png" }), &context)
        .await
        .expect("read image");

    assert!(rich.result.success);
    assert_eq!(rich.content_blocks.len(), 1);
    assert!(matches!(
        &rich.content_blocks[0],
        codewhale_tools::ToolResultContentBlock::Image { mime_type, data }
            if mime_type == "image/png" && !data.is_empty()
    ));
    let budgeted = ReadTool
        .execute_rich(
            json!({ "path": "shot.png", "max_bytes": READ_MIN_REQUEST_BYTES }),
            &context,
        )
        .await
        .expect("text budget does not change image delivery");
    assert_eq!(budgeted.result.content, rich.result.content);
    assert_eq!(budgeted.content_blocks, rich.content_blocks);
}

#[tokio::test]
async fn lowercase_read_byte_budget_retries_omitted_lines_with_utf8_safe_progress() {
    let temporary = tempdir().expect("tempdir");
    let path = temporary.path().join("lines.txt");
    let large_line = "🙂".repeat(2_500);
    std::fs::write(&path, format!("head\r\n{large_line}\r\ntail")).expect("fixture");
    let path = path.canonicalize().expect("verified path");
    let context = ToolContext::new(temporary.path());

    let first = ReadTool
        .execute(json!({"path": "lines.txt", "max_bytes": 64}), &context)
        .await
        .expect("first window");
    assert!(first.content.contains("\n1: head\n\n[Showing"));
    assert!(
        first
            .content
            .contains("Continue with offset=2. Add expected_hash=sha256:")
    );
    context
        .require_fresh_file_read(&path, "lines.txt")
        .expect("observe a successful budgeted read");

    let second = ReadTool
        .execute(
            json!({"path": "lines.txt", "offset": 2, "max_bytes": 64}),
            &context,
        )
        .await
        .expect("the first omitted line is retried");
    let (body_with_header, footer) = second.content.rsplit_once("\n\n").expect("footer");
    let (_, body) = body_with_header.split_once('\n').expect("header");
    assert_eq!(
        body,
        format!("2: {}... [line truncated by byte budget]", "🙂".repeat(6))
    );
    assert!(body.len() <= 64);
    assert!(footer.contains("Continue with offset=3. Add expected_hash=sha256:"));

    let last = ReadTool
        .execute(
            json!({"path": "lines.txt", "offset": 3, "max_bytes": 64}),
            &context,
        )
        .await
        .expect("final window");
    assert!(last.content.ends_with("truncated=false]\n3: tail"));
}

#[tokio::test]
async fn lowercase_read_byte_budget_validates_input_and_leaves_legacy_unchanged() {
    let temporary = tempdir().expect("tempdir");
    let path = temporary.path().join("lines.txt");
    std::fs::write(&path, "one\ntwo\n").expect("fixture");
    let path = path.canonicalize().expect("verified path");
    let context = ToolContext::new(temporary.path());
    let schema = ReadTool.input_schema();
    assert_eq!(schema["properties"]["max_bytes"]["type"], "integer");
    assert_eq!(schema["properties"]["max_bytes"]["minimum"], 64);
    assert_eq!(schema["properties"]["max_bytes"]["maximum"], 2_097_152);
    assert!(
        !schema["required"]
            .as_array()
            .unwrap()
            .contains(&json!("max_bytes"))
    );
    assert!(
        ReadFileTool.input_schema()["properties"]
            .get("max_bytes")
            .is_none()
    );

    for invalid in [
        json!(0),
        json!(63),
        json!(2_097_153),
        json!(-1),
        json!(64.5),
        json!("64"),
    ] {
        let error = ReadTool
            .execute(json!({"path": "lines.txt", "max_bytes": invalid}), &context)
            .await
            .expect_err("invalid budget");
        assert!(matches!(error, ToolError::InvalidInput { .. }));
        assert!(error.to_string().contains("max_bytes"));
    }
    let legacy = ReadFileTool
        .execute(json!({"path": "lines.txt", "max_bytes": 64}), &context)
        .await
        .expect_err("legacy schema rejects the new budget");
    assert!(legacy.to_string().contains("max_bytes"));
    assert!(context.require_fresh_file_read(&path, "lines.txt").is_err());

    let exact_float = ReadTool
        .execute(json!({"path": "lines.txt", "max_bytes": 64.0}), &context)
        .await
        .expect("integral floats use the existing provider normalization");
    assert!(exact_float.content.ends_with("1: one\n2: two"));

    let explicit_null = ReadTool
        .execute(json!({"path": "lines.txt", "max_bytes": null}), &context)
        .await
        .expect("nullable provider schema is equivalent to omission");
    let omitted = ReadTool
        .execute(json!({"path": "lines.txt"}), &context)
        .await
        .expect("omitted budget");
    assert_eq!(explicit_null.content, omitted.content);
    assert_eq!(explicit_null.metadata, omitted.metadata);
}

/// `fuzz` belongs to `apply_patch` alone; `edit_file` must not advertise a
/// parameter it does not implement.
#[test]
fn fuzz_is_advertised_only_for_patch() {
    assert_eq!(
        crate::tools::apply_patch::ApplyPatchTool.input_schema()["properties"]["fuzz"]["type"],
        "integer"
    );
    assert!(
        EditFileTool.input_schema()["properties"]
            .get("fuzz")
            .is_none(),
        "edit must not advertise a parameter it does not implement"
    );
}

// === Per-tool parameter validation ===
//
// #5209 taught `edit` to refuse a parameter it does not implement. Only
// `edit` learned it, so every other file tool still dropped unknown keys and
// answered anyway: a misspelled `start_line` on `read_file` returned the head
// of the file with nothing in the response admitting the requested window
// was never honored. These cover the refusal on every file tool, and — the
// half that keeps a refusal honest — that each still accepts its full
// legitimate parameter set, optional names and aliases included.

fn file_tool(action: &str) -> Box<dyn ToolSpec> {
    match action {
        "read" => Box::new(ReadFileTool),
        "list" => Box::new(crate::tools::file::ListDirTool),
        "search_name" => Box::new(crate::tools::file_search::FileSearchTool),
        "search_content" => Box::new(crate::tools::search::GrepFilesTool),
        "write" => Box::new(WriteFileTool),
        "edit" => Box::new(EditFileTool),
        "patch" => Box::new(crate::tools::apply_patch::ApplyPatchTool),
        other => panic!("no file tool for {other}"),
    }
}

fn refusal_name(action: &str) -> &'static str {
    match action {
        "read" => "read",
        "list" => "list_dir",
        "search_name" => "file_search",
        "search_content" => "grep_files",
        "write" => "write",
        "edit" => "edit",
        "patch" => "apply_patch",
        other => panic!("no file tool for {other}"),
    }
}

async fn dispatch(
    action: &str,
    mut input: Value,
    ctx: &ToolContext,
) -> Result<ToolResult, ToolError> {
    input.as_object_mut().expect("object").remove("action");
    file_tool(action).execute(input, ctx).await
}

/// A workspace with one file, already read, so `edit` and `patch` are
/// past their freshness precondition and reach parameter validation.
async fn workspace() -> (tempfile::TempDir, ToolContext) {
    let tmp = tempdir().expect("tempdir");
    let ctx = ToolContext::new(tmp.path().to_path_buf());
    std::fs::write(tmp.path().join("doc.txt"), "alpha\nbeta\ngamma\n").expect("write");
    dispatch("read", json!({"path": "doc.txt"}), &ctx)
        .await
        .expect("seed read");
    (tmp, ctx)
}

/// The minimal call that dispatches for each action, in schema order.
fn minimal_calls() -> Vec<(&'static str, Value)> {
    vec![
        ("read", json!({"action": "read", "path": "doc.txt"})),
        ("list", json!({"action": "list"})),
        (
            "search_name",
            json!({"action": "search_name", "query": "doc"}),
        ),
        (
            "search_content",
            json!({"action": "search_content", "pattern": "alpha"}),
        ),
        (
            "write",
            json!({"action": "write", "path": "new.txt", "content": "x\n"}),
        ),
        (
            "edit",
            json!({"action": "edit", "path": "doc.txt", "search": "alpha", "replace": "delta"}),
        ),
        (
            "patch",
            json!({"action": "patch", "path": "doc.txt", "patch": "@@ -1,1 +1,1 @@\n-alpha\n+delta\n"}),
        ),
    ]
}

fn with_key(mut input: Value, key: &str, value: Value) -> Value {
    input
        .as_object_mut()
        .expect("object")
        .insert(key.to_string(), value);
    input
}

/// The gap this closes. A parameter with no known meaning is refused by
/// every file tool, not just `edit`, and the refusal carries the same four
/// facts everywhere: what was wrong, what is allowed, what is required,
/// and that nothing was done.
#[tokio::test]
async fn every_action_refuses_an_unknown_parameter() {
    for (action, call) in minimal_calls() {
        let (_tmp, ctx) = workspace().await;
        let tool = refusal_name(action);
        let message = dispatch(action, with_key(call, "bogus_param", json!(true)), &ctx)
            .await
            .expect_err("an unknown parameter must be refused")
            .to_string();
        assert!(
            message.contains("bogus_param"),
            "{action} must name the offending parameter: {message}"
        );
        assert!(
            message.contains(&format!("unexpected {tool} parameter")),
            "{action} must name the tool that refused: {message}"
        );
        assert!(
            message.contains("Allowed parameters are"),
            "{action} must name the allowed set: {message}"
        );
        assert!(
            message.contains("Required:"),
            "{action} must name the required set: {message}"
        );
        assert!(
            message.contains("The call was not performed"),
            "{action} must deny having done the work: {message}"
        );
    }
}

/// The specific silent wrong answer that motivated this: a misspelled
/// read window used to be dropped, and the head of the file came back
/// under a success receipt as if it were the requested range.
#[tokio::test]
async fn a_misspelled_read_window_is_refused_rather_than_answered_with_the_head() {
    let (_tmp, ctx) = workspace().await;
    let message = dispatch("read", json!({"path": "doc.txt", "start_lien": 2}), &ctx)
        .await
        .expect_err("a misspelled window must not silently return the head")
        .to_string();
    assert!(message.contains("start_lien"), "{message}");
    assert!(message.contains("`start_line`"), "{message}");
}

/// A refusal is only worth having if the legitimate call still lands.
/// Every tool's full parameter set — every optional name included — must
/// survive validation.
#[tokio::test]
async fn every_action_accepts_its_full_legitimate_parameter_set() {
    let full: Vec<(&str, Value)> = vec![
        (
            "read",
            json!({"action": "read", "path": "doc.txt", "start_line": 1, "max_lines": 2, "pages": "1"}),
        ),
        ("list", json!({"action": "list", "path": "."})),
        (
            "search_name",
            json!({"action": "search_name", "query": "doc", "path": ".", "limit": 5,
                   "extensions": ["txt"], "exclude": ["target/**"]}),
        ),
        (
            "search_content",
            json!({"action": "search_content", "pattern": "alpha", "path": ".",
                   "include": ["*.txt"], "exclude": ["target/**"],
                   "replace_default_excludes": false, "mode": "matches",
                   "context_lines": 1, "case_insensitive": true, "max_results": 5}),
        ),
        (
            "write",
            json!({"action": "write", "path": "new.txt", "content": "x\n"}),
        ),
        (
            "edit",
            json!({"action": "edit", "path": "doc.txt", "search": "alpha", "replace": "delta"}),
        ),
        (
            "patch",
            json!({"action": "patch", "path": "doc.txt",
                   "patch": "@@ -1,1 +1,1 @@\n-alpha\n+delta\n",
                   "fuzz": 3, "create_if_missing": false}),
        ),
    ];

    for (action, call) in full {
        let (_tmp, ctx) = workspace().await;
        let result = dispatch(action, call, &ctx)
            .await
            .unwrap_or_else(|error| panic!("{action} must accept its own parameters: {error}"));
        assert!(result.success, "{action}: {}", result.content);
    }
}

/// Validation runs *after* alias translation, so every cross-harness
/// spelling the alias lane folds must still reach the action it names.
/// A refusal that fired first would undo #5209's fix.
#[tokio::test]
async fn every_alias_survives_validation() {
    let aliased: Vec<(&str, Value)> = vec![
        // Path spellings, on every action that takes a path.
        ("read", json!({"action": "read", "file_path": "doc.txt"})),
        ("read", json!({"action": "read", "filePath": "doc.txt"})),
        ("list", json!({"action": "list", "file_path": "."})),
        (
            "search_name",
            json!({"action": "search_name", "query": "doc", "file_path": "."}),
        ),
        (
            "search_content",
            json!({"action": "search_content", "pattern": "alpha", "file_path": "."}),
        ),
        (
            "write",
            json!({"action": "write", "file_path": "new.txt", "content": "x\n"}),
        ),
        // Read-window spellings.
        (
            "read",
            json!({"action": "read", "path": "doc.txt", "offset": 2, "limit": 1}),
        ),
        (
            "read",
            json!({"action": "read", "path": "doc.txt", "line_offset": 2, "n_lines": 1}),
        ),
        (
            "read",
            json!({"action": "read", "path": "doc.txt", "num_lines": 1}),
        ),
        // Search spellings folded across both search tools.
        (
            "search_name",
            json!({"action": "search_name", "query": "doc", "max_results": 5}),
        ),
        (
            "search_content",
            json!({"action": "search_content", "query": "alpha", "limit": 5}),
        ),
    ];

    for (action, call) in aliased {
        let (_tmp, ctx) = workspace().await;
        let result = dispatch(action, call.clone(), &ctx)
            .await
            .unwrap_or_else(|error| panic!("{action} must accept {call}: {error}"));
        assert!(result.success, "{action} / {call}: {}", result.content);
    }

    // Edit spellings need their own loop: each one mutates the file.
    for (search, replace) in [
        ("old_string", "new_string"),
        ("old_str", "new_str"),
        ("oldText", "newText"),
        ("old_text", "new_text"),
    ] {
        let (_tmp, ctx) = workspace().await;
        let result = dispatch(
            "edit",
            json!({"path": "doc.txt", search: "alpha", replace: "delta"}),
            &ctx,
        )
        .await
        .unwrap_or_else(|error| panic!("edit must accept {search}/{replace}: {error}"));
        assert!(result.success, "{search}/{replace}: {}", result.content);
    }
    let (_tmp, ctx) = workspace().await;
    let result = dispatch(
        "edit",
        json!({"path": "doc.txt", "search": "alpha", "replacement": "delta"}),
        &ctx,
    )
    .await
    .expect("edit must accept `replacement`");
    assert!(result.success, "{}", result.content);
}

/// A parameter that belongs to a *different* tool is still unknown to this
/// one. Silently dropping it is how a model learns a call worked
/// when the argument it cared about was discarded.
#[tokio::test]
async fn parameters_do_not_leak_between_actions() {
    for (action, call) in [
        (
            "read",
            json!({"action": "read", "path": "doc.txt", "case_insensitive": true}),
        ),
        (
            "write",
            json!({"action": "write", "path": "new.txt", "content": "x\n", "start_line": 2}),
        ),
        (
            "list",
            json!({"action": "list", "path": ".", "context_lines": 3}),
        ),
        (
            "search_name",
            json!({"action": "search_name", "query": "doc", "context_lines": 3}),
        ),
        (
            "search_content",
            json!({"action": "search_content", "pattern": "alpha", "extensions": ["txt"]}),
        ),
    ] {
        let (_tmp, ctx) = workspace().await;
        let message = dispatch(action, call, &ctx)
            .await
            .expect_err("another tool's parameter must be refused")
            .to_string();
        assert!(
            message.contains("The call was not performed"),
            "{action}: {message}"
        );
    }
}

/// Every action's required names must be names it also allows, or a
/// refusal would tell the model to pass something the action rejects.
#[test]
fn every_required_parameter_is_also_an_allowed_one() {
    use crate::tools::file::{
        EDIT_PARAMS, LIST_PARAMS, PATCH_PARAMS, READ_PARAMS, SEARCH_CONTENT_PARAMS,
        SEARCH_NAME_PARAMS, WRITE_PARAMS,
    };

    for params in [
        READ_PARAMS,
        WRITE_PARAMS,
        EDIT_PARAMS,
        LIST_PARAMS,
        SEARCH_NAME_PARAMS,
        SEARCH_CONTENT_PARAMS,
        PATCH_PARAMS,
    ] {
        params.assert_required_is_allowed();
    }
}

#[test]
fn edit_description_discloses_only_the_contract_fallback() {
    let d = EditTool.description();
    assert!(d.contains("NFKC"));
    assert!(d.contains("punctuation"));
    assert!(d.contains("Unicode spaces"));
    assert!(d.contains("trailing whitespace"));
    assert!(d.contains("indentation is preserved"));
    assert!(!d.contains("leading-whitespace-tolerant"));
}

#[test]
fn primitive_schemas_are_separate_and_small_contract_shaped() {
    assert_eq!(ReadTool.name(), "read");
    assert_eq!(WriteTool.name(), "write");
    assert_eq!(EditTool.name(), "edit");
    assert_eq!(
        ReadTool.input_schema()["properties"]
            .as_object()
            .expect("read properties")
            .keys()
            .cloned()
            .collect::<std::collections::BTreeSet<_>>(),
        [
            "column",
            "expected_hash",
            "limit",
            "max_bytes",
            "offset",
            "pages",
            "path"
        ]
        .into_iter()
        .map(str::to_string)
        .collect()
    );
    assert_eq!(
        WriteTool.input_schema()["properties"]
            .as_object()
            .expect("write properties")
            .keys()
            .cloned()
            .collect::<std::collections::BTreeSet<_>>(),
        ["content", "dry_run", "expected_hash", "line_ending", "path"]
            .into_iter()
            .map(str::to_string)
            .collect()
    );
    assert_eq!(
        EditTool.input_schema()["required"],
        json!(["path", "edits"])
    );
    let edit = EditTool.input_schema();
    assert_eq!(edit["properties"]["expected_hash"]["type"], "string");
    assert_eq!(edit["properties"]["dry_run"]["type"], "boolean");
}

#[tokio::test]
async fn primitive_tools_accept_their_advertised_guard_and_preview_parameters() {
    let tmp = tempdir().expect("tempdir");
    std::fs::write(tmp.path().join("doc.txt"), "alpha\n").expect("write");
    let ctx = ToolContext::new(tmp.path().to_path_buf());

    let read = ReadTool
        .execute(json!({"path": "doc.txt", "column": 2}), &ctx)
        .await
        .expect("read with column");
    assert!(read.content.ends_with("1: lpha"), "{}", read.content);
    let hash = read.metadata.expect("read metadata")["content_hash"]
        .as_str()
        .expect("content_hash")
        .to_string();

    let preview = EditTool
        .execute(
            json!({"path": "doc.txt", "edits": [{"oldText": "alpha", "newText": "beta"}], "dry_run": true}),
            &ctx,
        )
        .await
        .expect("edit dry run");
    assert!(
        preview.content.starts_with("Dry run:"),
        "{}",
        preview.content
    );
    assert_eq!(
        std::fs::read_to_string(tmp.path().join("doc.txt")).unwrap(),
        "alpha\n"
    );

    EditTool
        .execute(
            json!({"path": "doc.txt", "edits": [{"oldText": "alpha", "newText": "beta"}], "expected_hash": hash}),
            &ctx,
        )
        .await
        .expect("guarded edit");
    let stale = WriteTool
        .execute(
            json!({"path": "doc.txt", "content": "gamma\n", "expected_hash": hash}),
            &ctx,
        )
        .await
        .expect_err("the pre-edit hash is stale");
    assert!(
        stale.to_string().contains("changed since it was read"),
        "{stale}"
    );
    assert_eq!(
        std::fs::read_to_string(tmp.path().join("doc.txt")).unwrap(),
        "beta\n"
    );
}

#[tokio::test]
async fn primitive_edit_applies_disjoint_matches_against_original() {
    let (tmp, ctx) = workspace().await;
    let result = EditTool
        .execute(
            json!({
                "path": "doc.txt",
                "edits": [
                    {"oldText": "alpha", "newText": "ALPHA-LONG"},
                    {"oldText": "gamma", "newText": "g"}
                ]
            }),
            &ctx,
        )
        .await
        .expect("multi-edit");

    assert!(result.success, "{}", result.content);
    assert_eq!(
        std::fs::read_to_string(tmp.path().join("doc.txt")).expect("read"),
        "ALPHA-LONG\nbeta\ng\n"
    );
    assert_eq!(
        result.content.lines().next(),
        Some("Successfully replaced 2 block(s) in doc.txt.")
    );
    assert!(result.content.contains("-alpha"), "{}", result.content);
    assert!(result.content.contains("+ALPHA-LONG"), "{}", result.content);
    assert!(result.content.contains("-gamma"), "{}", result.content);
    assert!(result.content.contains("+g"), "{}", result.content);
}

#[tokio::test]
async fn primitive_edit_rejects_overlap_without_writing() {
    let (tmp, ctx) = workspace().await;
    let before = std::fs::read_to_string(tmp.path().join("doc.txt")).expect("before");
    let error = EditTool
        .execute(
            json!({
                "path": "doc.txt",
                "edits": [
                    {"oldText": "alpha\nbeta", "newText": "one"},
                    {"oldText": "beta\ngamma", "newText": "two"}
                ]
            }),
            &ctx,
        )
        .await
        .expect_err("overlap must fail");

    assert!(error.to_string().contains("overlap"));
    assert_eq!(
        std::fs::read_to_string(tmp.path().join("doc.txt")).expect("after"),
        before
    );
}

#[tokio::test]
async fn primitive_edit_does_not_require_a_prior_read() {
    let tmp = tempdir().expect("tempdir");
    std::fs::write(tmp.path().join("doc.txt"), "alpha\n").expect("write");
    let ctx = ToolContext::new(tmp.path().to_path_buf());
    let result = EditTool
        .execute(
            json!({
                "path": "doc.txt",
                "edits": [{"oldText": "alpha", "newText": "beta"}]
            }),
            &ctx,
        )
        .await
        .expect("lowercase edit must be Pi-simple");
    assert!(result.success, "{}", result.content);
    assert_eq!(
        std::fs::read_to_string(tmp.path().join("doc.txt")).expect("updated"),
        "beta\n"
    );
}

fn continuation_request(path: &str, content: &str) -> Value {
    let hint = content
        .rsplit_once("Continue with ")
        .expect("actionable continuation")
        .1;
    let mut next = json!({"path": path});
    for parameter in hint.split_whitespace() {
        let Some((key, value)) = parameter.split_once('=') else {
            continue;
        };
        let value = value.trim_end_matches('.');
        next[key] = value
            .parse::<u64>()
            .map_or_else(|_| json!(value), |number| json!(number));
    }
    next
}

#[tokio::test]
async fn read_continuations_carry_the_snapshot_and_refuse_a_same_size_edit() {
    let _workshop_guard = codewhale_runtime::active_workshop::active_workshop_test_guard();
    codewhale_runtime::active_workshop::install_active_workshop(None);
    let tmp = tempdir().expect("tempdir");
    let source = format!(
        "fn paged() {{\n{}}}\nfn sibling() {{}}\n",
        format!("    let _ = \"{}\";\n", "x".repeat(199)).repeat(400)
    );
    std::fs::write(tmp.path().join("paged.rs"), &source).expect("fixture");
    let context = ToolContext::new(tmp.path());
    let hash = crate::tools::file::content_hash(source.as_bytes());
    let mut continuations = Vec::new();

    for (offset, limit, guarded) in [
        (1_u64, 402_u64, false),
        (1, 1, false),
        (2, 400, false),
        (1, 402, true),
        (1, 1, true),
        (2, 400, true),
    ] {
        let mut request = json!({"path": "paged.rs", "offset": offset, "limit": limit});
        if guarded {
            request["expected_hash"] = json!(hash);
        }
        let page = ReadTool.execute(request, &context).await.expect("page");
        assert_eq!(page.content.matches("Continue with offset=").count(), 1);
        let next = continuation_request("paged.rs", &page.content);
        assert_eq!(next["expected_hash"], json!(hash));
        let next_offset = next["offset"].as_u64().expect("next offset");
        assert!(next_offset > offset && next_offset <= 402);
        if limit == 1 {
            assert_eq!(next_offset, 2);
        } else {
            assert_eq!(
                next_offset + next["limit"].as_u64().expect("remaining limit"),
                offset + limit,
                "a capped window keeps the caller's range"
            );
        }
        let followed = ReadTool
            .execute(next.clone(), &context)
            .await
            .expect("an unchanged file continues");
        assert!(
            followed
                .content
                .contains(&format!("\n{next_offset}:     let _ = \"xxx"))
        );
        assert!(
            !followed.content.contains("fn sibling"),
            "a continuation stays inside the requested range"
        );
        continuations.push(next);
    }

    std::fs::write(tmp.path().join("paged.rs"), source.replacen('x', "y", 1)).expect("edit");
    for next in continuations {
        let error = ReadTool
            .execute(next.clone(), &context)
            .await
            .expect_err("an old continuation must refuse a same-size edit")
            .to_string();
        assert!(error.contains("paged.rs changed since"), "{error}");
        assert!(!error.contains("let _"), "{error}");
        let mut fresh = next;
        fresh
            .as_object_mut()
            .expect("object")
            .remove("expected_hash");
        ReadTool
            .execute(fresh, &context)
            .await
            .expect("the guard stays optional");
    }
}

#[tokio::test]
async fn a_truncated_line_continuation_is_guarded_and_always_advances() {
    let tmp = tempdir().expect("tempdir");
    let source = format!("{}\nfn following() {{}}\n", "x".repeat(4_500));
    std::fs::write(tmp.path().join("wide.rs"), &source).expect("fixture");
    let context = ToolContext::new(tmp.path());

    let hash = crate::tools::file::content_hash(source.as_bytes());
    let mut request = json!({"path": "wide.rs"});
    let mut columns = Vec::new();
    loop {
        let page = ReadTool
            .execute(request.clone(), &context)
            .await
            .expect("window");
        assert!(page.content.contains(&format!("expected_hash={hash}")));
        let Some((_, rest)) = page.content.split_once("limit=1 column=") else {
            break;
        };
        let column = rest
            .split('.')
            .next()
            .expect("column")
            .parse::<u64>()
            .expect("numeric column");
        columns.push(column);
        assert!(columns.len() < 5, "columns must advance: {columns:?}");
        request = json!({
            "path": "wide.rs", "offset": 1, "limit": 1, "column": column, "expected_hash": hash
        });
    }
    assert_eq!(columns, [2_001, 4_001]);

    std::fs::write(tmp.path().join("wide.rs"), source.replacen('x', "y", 1)).expect("edit");
    ReadTool
        .execute(request, &context)
        .await
        .expect_err("a stale column continuation is refused");
}

#[tokio::test]
async fn read_guard_rejects_malformed_hashes_and_covers_images_and_empty_files() {
    let tmp = tempdir().expect("tempdir");
    std::fs::write(tmp.path().join("doc.txt"), "one\ntwo").expect("fixture");
    std::fs::write(tmp.path().join("empty.txt"), "").expect("fixture");
    std::fs::write(
        tmp.path().join("shot.png"),
        crate::image_attach::test_support::PNG_1X1,
    )
    .expect("fixture");
    let context = ToolContext::new(tmp.path());
    let other = crate::tools::file::content_hash(b"another snapshot");

    for malformed in [
        "",
        "sha256:",
        &other["sha256:".len()..],
        &other.to_uppercase(),
    ] {
        let error = ReadTool
            .execute(
                json!({"path": "doc.txt", "expected_hash": malformed}),
                &context,
            )
            .await
            .expect_err("malformed guard");
        assert!(matches!(error, ToolError::InvalidInput { .. }), "{error}");
    }
    for path in ["doc.txt", "empty.txt", "shot.png"] {
        let error = ReadTool
            .execute(json!({"path": path, "expected_hash": other}), &context)
            .await
            .expect_err("stale guard");
        assert!(error.to_string().contains("changed since"), "{error}");
    }
    let whole = ReadTool
        .execute(
            json!({
                "path": "doc.txt",
                "expected_hash": crate::tools::file::content_hash(b"one\ntwo")
            }),
            &context,
        )
        .await
        .expect("matching guard");
    assert!(whole.content.ends_with("1: one\n2: two"));
}
