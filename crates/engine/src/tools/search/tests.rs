use std::fs;

use serde_json::{Value, json};
use tempfile::tempdir;
use tokio_util::sync::CancellationToken;

use crate::tools::spec::{ApprovalRequirement, ToolContext, ToolSpec};

use super::{GrepFilesTool, matches_glob};

#[test]
fn grep_description_matches_default_exclusion_behavior() {
    let description = GrepFilesTool.description();

    assert!(description.contains("skips common non-code directories"));
    assert!(!description.contains("respects `.gitignore`"));
}

/// Representative of the ~150 shared `optional_*` call sites outside the
/// three that motivated the change: a wrong type is refused by name, an
/// absent or null field still takes its default.
#[tokio::test]
async fn grep_refuses_mistyped_optional_parameters_by_name() {
    let tmp = tempdir().expect("tempdir");
    fs::write(tmp.path().join("a.txt"), "needle\n").expect("write");
    let ctx = ToolContext::new(tmp.path());

    for (field, input) in [
        (
            "max_results",
            json!({"pattern": "needle", "max_results": "10"}),
        ),
        (
            "case_insensitive",
            json!({"pattern": "needle", "case_insensitive": "true"}),
        ),
        (
            "context_lines",
            json!({"pattern": "needle", "context_lines": 2.5}),
        ),
        ("path", json!({"pattern": "needle", "path": ["."]})),
    ] {
        let err = GrepFilesTool
            .execute(input, &ctx)
            .await
            .expect_err("a mistyped optional parameter must be refused");
        let err = err.to_string();
        assert!(err.contains(field), "error must name '{field}': {err}");
    }

    GrepFilesTool
        .execute(
            json!({"pattern": "needle", "max_results": Value::Null, "path": Value::Null}),
            &ctx,
        )
        .await
        .expect("explicit nulls read as absent");
}

/// The model supplies the pattern, so it compiles through the bounded
/// regex cache: an over-long pattern is refused, not compiled.
#[tokio::test]
async fn grep_refuses_a_pattern_past_the_user_regex_length_cap() {
    let tmp = tempdir().expect("tempdir");
    fs::write(tmp.path().join("a.txt"), "needle\n").expect("write");
    let ctx = ToolContext::new(tmp.path());
    let long = "a".repeat(codewhale_runtime::regex_cache::MAX_USER_REGEX_PATTERN_BYTES + 1);
    let err = GrepFilesTool
        .execute(json!({ "pattern": long }), &ctx)
        .await
        .expect_err("an over-long pattern must be refused");
    assert!(err.to_string().contains("limit"), "{err}");
}

#[test]
fn test_matches_glob_star() {
    assert!(matches_glob("test.rs", "*.rs"));
    assert!(matches_glob("foo.rs", "*.rs"));
    assert!(!matches_glob("test.ts", "*.rs"));
    assert!(!matches_glob("test.rs.bak", "*.rs"));
}

#[test]
fn test_matches_glob_question() {
    assert!(matches_glob("test.rs", "test.??"));
    assert!(!matches_glob("test.rs", "test.?"));
}

#[test]
fn test_matches_glob_double_star() {
    assert!(matches_glob("src/main.rs", "src/**"));
    assert!(matches_glob("src/lib/mod.rs", "src/**"));
    assert!(matches_glob("node_modules/pkg/index.js", "node_modules/*"));
}

#[test]
fn test_matches_glob_path() {
    assert!(matches_glob("src/main.rs", "src/*.rs"));
    assert!(!matches_glob("lib/main.rs", "src/*.rs"));
}

/// Regression for #249: byte-index slicing panics on multi-byte
/// characters inside filenames like `dialogue_line__冰糖.mp3`.
#[test]
fn test_matches_glob_unicode_filename() {
    let filename = "dialogue_line__冰糖.mp3";
    // The filename should match *.mp3 without panicking.
    assert!(matches_glob(filename, "*.mp3"));
    // Asterisk matching against multi-byte characters must succeed.
    assert!(matches_glob(filename, "dialogue_line__*"));
    // Literal multi-byte characters inside the pattern must match.
    assert!(matches_glob(filename, "*冰糖*"));
    // Non-matching pattern must not panic either.
    assert!(!matches_glob(filename, "nonexistent*"));
}

#[tokio::test]
async fn test_grep_files_basic() {
    let tmp = tempdir().expect("tempdir");
    let ctx = ToolContext::new(tmp.path().to_path_buf());

    // Create test files
    fs::write(
        tmp.path().join("test.rs"),
        "fn main() {\n    println!(\"hello\");\n}\n",
    )
    .expect("write");
    fs::write(
        tmp.path().join("lib.rs"),
        "pub fn hello() {}\npub fn world() {}\n",
    )
    .expect("write");

    let tool = GrepFilesTool;
    let result = tool
        .execute(json!({"pattern": "fn"}), &ctx)
        .await
        .expect("execute");

    assert!(result.success);
    assert!(result.content.contains("main"));
    assert!(result.content.contains("hello"));
}

#[tokio::test]
async fn test_grep_files_with_context() {
    let tmp = tempdir().expect("tempdir");
    let ctx = ToolContext::new(tmp.path().to_path_buf());

    fs::write(
        tmp.path().join("test.txt"),
        "line1\nline2\nMATCH\nline4\nline5\n",
    )
    .expect("write");

    let tool = GrepFilesTool;
    let result = tool
        .execute(json!({"pattern": "MATCH", "context_lines": 1}), &ctx)
        .await
        .expect("execute");

    assert!(result.success);
    assert!(result.content.contains("line2")); // context before
    assert!(result.content.contains("line4")); // context after

    let parsed: Value = serde_json::from_str(&result.content).unwrap();
    let matches = parsed["matches"].as_array().unwrap();
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0]["context_before"], "line2");
    assert_eq!(matches[0]["context_after"], "line4");
    assert!(matches[0]["context_before"].is_string());
    assert!(matches[0]["context_after"].is_string());
}

#[tokio::test]
async fn test_grep_files_multi_line_context_remains_arrays() {
    let tmp = tempdir().expect("tempdir");
    let ctx = ToolContext::new(tmp.path().to_path_buf());

    fs::write(tmp.path().join("test.txt"), "a\nb\nMATCH\nd\ne\n").expect("write");

    let tool = GrepFilesTool;
    let result = tool
        .execute(json!({"pattern": "MATCH", "context_lines": 2}), &ctx)
        .await
        .expect("execute");

    let parsed: Value = serde_json::from_str(&result.content).unwrap();
    let matches = parsed["matches"].as_array().unwrap();
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0]["context_before"], json!(["a", "b"]));
    assert_eq!(matches[0]["context_after"], json!(["d", "e"]));
}

#[tokio::test]
async fn test_grep_files_case_insensitive() {
    let tmp = tempdir().expect("tempdir");
    let ctx = ToolContext::new(tmp.path().to_path_buf());

    fs::write(
        tmp.path().join("test.txt"),
        "Hello World\nHELLO WORLD\nhello world\n",
    )
    .expect("write");

    let tool = GrepFilesTool;
    let result = tool
        .execute(json!({"pattern": "hello", "case_insensitive": true}), &ctx)
        .await
        .expect("execute");

    assert!(result.success);
    // Should find all 3 lines
    let parsed: Value = serde_json::from_str(&result.content).unwrap();
    assert_eq!(parsed["total_matches"].as_u64().unwrap(), 3);
}

#[tokio::test]
async fn test_grep_files_include_filter() {
    let tmp = tempdir().expect("tempdir");
    let ctx = ToolContext::new(tmp.path().to_path_buf());

    fs::write(tmp.path().join("test.rs"), "fn test() {}\n").expect("write");
    fs::write(tmp.path().join("test.js"), "function test() {}\n").expect("write");

    let tool = GrepFilesTool;
    let result = tool
        .execute(json!({"pattern": "test", "include": ["*.rs"]}), &ctx)
        .await
        .expect("execute");

    assert!(result.success);
    // Should only match .rs file
    let parsed: Value = serde_json::from_str(&result.content).unwrap();
    let matches = parsed["matches"].as_array().unwrap();
    assert_eq!(matches.len(), 1);
    let file = matches[0]["file"].as_str().unwrap();
    assert!(
        file.rsplit('.')
            .next()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("rs"))
    );
}

#[tokio::test]
#[cfg(unix)]
async fn test_grep_files_does_not_follow_symlinked_files() {
    let tmp = tempdir().expect("tempdir");
    let root = tmp.path().join("workspace");
    let outside = tmp.path().join("outside");
    std::fs::create_dir_all(&root).expect("mkdir workspace");
    std::fs::create_dir_all(&outside).expect("mkdir outside");
    let outside_file = outside.join("secret.txt");
    fs::write(&outside_file, "NEEDLE\n").expect("write outside");
    std::os::unix::fs::symlink(&outside_file, root.join("secret.txt")).expect("symlink");

    let ctx = ToolContext::new(root);
    let tool = GrepFilesTool;
    let result = tool
        .execute(json!({"pattern": "NEEDLE"}), &ctx)
        .await
        .expect("execute");

    assert!(result.success);
    let parsed: Value = serde_json::from_str(&result.content).unwrap();
    assert_eq!(parsed["total_matches"].as_u64().unwrap(), 0);
    assert_eq!(parsed["files_searched"].as_u64().unwrap(), 0);
}

#[tokio::test]
#[cfg(unix)]
async fn test_grep_files_default_mode_skips_symlinked_directories_but_keeps_real_files() {
    let tmp = tempdir().expect("tempdir");
    let workspace = tmp.path().join("workspace");
    let real_dir = workspace.join("real");
    std::fs::create_dir_all(&real_dir).expect("mkdir workspace");
    fs::write(real_dir.join("needle.txt"), "NEEDLE\n").expect("write real file");
    std::os::unix::fs::symlink(&workspace, real_dir.join("loop")).expect("symlink loop");

    let ctx = ToolContext::new(workspace);
    let tool = GrepFilesTool;
    let result = tool
        .execute(json!({"pattern": "NEEDLE"}), &ctx)
        .await
        .expect("execute");

    assert!(result.success);
    let parsed: Value = serde_json::from_str(&result.content).unwrap();
    assert_eq!(parsed["total_matches"].as_u64().unwrap(), 1);
    assert_eq!(parsed["files_searched"].as_u64().unwrap(), 1);
    let matches = parsed["matches"].as_array().unwrap();
    assert_eq!(matches.len(), 1);
    assert!(
        matches[0]["file"]
            .as_str()
            .unwrap()
            .ends_with("real/needle.txt")
    );
}

#[tokio::test]
#[cfg(unix)]
async fn test_grep_files_follow_symlinks_avoids_directory_cycles() {
    let tmp = tempdir().expect("tempdir");
    let workspace = tmp.path().join("workspace");
    let real_dir = workspace.join("real");
    fs::create_dir_all(&real_dir).expect("mkdir");
    fs::write(real_dir.join("needle.txt"), "NEEDLE\n").expect("write");
    std::os::unix::fs::symlink(&workspace, real_dir.join("loop")).expect("symlink loop");

    let ctx = ToolContext::new(workspace).with_follow_symlinks(true);
    let tool = GrepFilesTool;
    let result = tool
        .execute(json!({"pattern": "NEEDLE"}), &ctx)
        .await
        .expect("execute");

    assert!(result.success);
    let parsed: Value = serde_json::from_str(&result.content).unwrap();
    assert_eq!(parsed["total_matches"].as_u64().unwrap(), 1);
    assert_eq!(parsed["files_searched"].as_u64().unwrap(), 1);
    let matches = parsed["matches"].as_array().unwrap();
    assert!(matches[0]["file"].as_str().unwrap().ends_with("needle.txt"));
}

#[tokio::test]
async fn test_grep_files_invalid_regex() {
    let tmp = tempdir().expect("tempdir");
    let ctx = ToolContext::new(tmp.path().to_path_buf());

    let tool = GrepFilesTool;
    let result = tool.execute(json!({"pattern": "[invalid"}), &ctx).await;

    assert!(result.is_err());
}

#[tokio::test]
async fn test_grep_files_respects_cancel_token() {
    let tmp = tempdir().expect("tempdir");
    fs::write(tmp.path().join("test.txt"), "needle\n").expect("write");
    let cancel_token = CancellationToken::new();
    cancel_token.cancel();
    let ctx = ToolContext::new(tmp.path().to_path_buf()).with_cancel_token(cancel_token);

    let tool = GrepFilesTool;
    let err = tool
        .execute(json!({"pattern": "needle"}), &ctx)
        .await
        .expect_err("cancelled grep should return an error");

    assert!(
        format!("{err:?}").contains("cancelled"),
        "unexpected error: {err:?}"
    );
}

#[tokio::test]
async fn test_grep_files_streaming_stops_at_max_results() {
    let tmp = tempdir().expect("tempdir");
    let ctx = ToolContext::new(tmp.path().to_path_buf());

    // Two files with many matches each; the walk must stop once the
    // budget is exhausted without dropping context for the last match.
    for name in ["a.txt", "b.txt"] {
        let body: String = (1..=20).map(|n| format!("needle {n}\n")).collect();
        fs::write(tmp.path().join(name), body).expect("write");
    }

    let tool = GrepFilesTool;
    let result = tool
        .execute(
            json!({"pattern": "needle", "max_results": 5, "context_lines": 2}),
            &ctx,
        )
        .await
        .expect("execute");

    assert!(result.success);
    let parsed: Value = serde_json::from_str(&result.content).unwrap();
    let matches = parsed["matches"].as_array().unwrap();
    assert_eq!(matches.len(), 5);
    assert_eq!(parsed["total_matches"].as_u64().unwrap(), 5);
    // All five matches must come from the first file walked, in file
    // order (streaming preserves walk order).
    let first_file = matches[0]["file"].as_str().unwrap().to_string();
    for m in matches {
        assert_eq!(m["file"].as_str().unwrap(), first_file);
    }
    // The final in-budget match still gets its full after-context even
    // though the match budget was exhausted on it.
    assert_eq!(
        matches[4]["context_after"],
        json!(["needle 6", "needle 7"]),
        "last match must keep after-context lines"
    );
}

#[tokio::test]
async fn test_grep_files_ring_buffer_context_matches_full_read() {
    let tmp = tempdir().expect("tempdir");
    let ctx = ToolContext::new(tmp.path().to_path_buf());

    // Matches at the start, middle, and end of the file exercise the
    // partial before-context (ring not yet full) and truncated
    // after-context (EOF) paths.
    fs::write(
        tmp.path().join("ctx.txt"),
        "MATCH first\nb1\nb2\nb3\nMATCH mid\na1\na2\na3\nMATCH last\n",
    )
    .expect("write");

    let tool = GrepFilesTool;
    let result = tool
        .execute(json!({"pattern": "MATCH", "context_lines": 2}), &ctx)
        .await
        .expect("execute");

    let parsed: Value = serde_json::from_str(&result.content).unwrap();
    let matches = parsed["matches"].as_array().unwrap();
    assert_eq!(matches.len(), 3);
    assert_eq!(matches[0]["context_before"], json!([]));
    assert_eq!(matches[0]["context_after"], json!(["b1", "b2"]));
    assert_eq!(matches[1]["context_before"], json!(["b2", "b3"]));
    assert_eq!(matches[1]["context_after"], json!(["a1", "a2"]));
    assert_eq!(matches[2]["context_before"], json!(["a2", "a3"]));
    assert_eq!(matches[2]["context_after"], json!([]));
    assert_eq!(matches[2]["line_number"].as_u64().unwrap(), 9);
}

#[tokio::test]
async fn test_grep_files_streaming_skips_invalid_utf8_files() {
    let tmp = tempdir().expect("tempdir");
    let ctx = ToolContext::new(tmp.path().to_path_buf());

    // Invalid UTF-8 after a matching line: the whole file must be
    // skipped, matching the historical read_to_string behavior.
    fs::write(
        tmp.path().join("binary.txt"),
        [b"needle\n".as_slice(), &[0xFF, 0xFE, 0x00]].concat(),
    )
    .expect("write");
    fs::write(tmp.path().join("clean.txt"), "needle\n").expect("write");

    let tool = GrepFilesTool;
    let result = tool
        .execute(json!({"pattern": "needle"}), &ctx)
        .await
        .expect("execute");

    let parsed: Value = serde_json::from_str(&result.content).unwrap();
    assert_eq!(parsed["total_matches"].as_u64().unwrap(), 1);
    assert_eq!(parsed["files_searched"].as_u64().unwrap(), 1);
    let matches = parsed["matches"].as_array().unwrap();
    assert!(matches[0]["file"].as_str().unwrap().ends_with("clean.txt"));
}

#[test]
fn test_grep_files_tool_properties() {
    let tool = GrepFilesTool;
    assert_eq!(tool.name(), "grep_files");
    assert!(tool.is_read_only());
    assert!(tool.is_sandboxable());
    assert_eq!(tool.approval_requirement(), ApprovalRequirement::Auto);
}

#[test]
fn test_parallel_support_flags() {
    let tool = GrepFilesTool;
    assert!(tool.supports_parallel());
}

#[test]
fn double_star_exclude_prefix_stops_at_a_path_component() {
    // Directory excludes still cover the directory and everything under it.
    assert!(matches_glob("build", "build/**"));
    assert!(matches_glob("build/out.o", "build/**"));
    assert!(matches_glob(".git/config", ".git/**"));
    // A same-prefix sibling file or directory is a different path.
    assert!(!matches_glob("build.rs", "build/**"));
    assert!(!matches_glob("build.gradle", "build/**"));
    assert!(!matches_glob("builders/x.rs", "build/**"));
    assert!(!matches_glob(".github/workflows/ci.yml", ".git/**"));
    assert!(!matches_glob(".gitignore", ".git/**"));
    assert!(!matches_glob("targets/a.rs", "target/**"));
}

#[tokio::test]
async fn grep_files_reports_truncation_when_matches_exceed_the_cap() {
    let tmp = tempdir().expect("tempdir");
    let ctx = ToolContext::new(tmp.path().to_path_buf());
    // Three files, two matches each: six matches against a cap of 3.
    for name in ["a.txt", "b.txt", "c.txt"] {
        fs::write(tmp.path().join(name), "needle\nneedle\n").expect("write");
    }

    let capped = GrepFilesTool
        .execute(json!({"pattern": "needle", "max_results": 3}), &ctx)
        .await
        .expect("execute");
    let capped: Value = serde_json::from_str(&capped.content).unwrap();
    assert_eq!(capped["matches"].as_array().unwrap().len(), 3);
    assert_eq!(capped["truncated"], json!(true), "{capped}");

    // Exactly at the cap with nothing more is complete, not truncated.
    let exact = GrepFilesTool
        .execute(json!({"pattern": "needle", "max_results": 6}), &ctx)
        .await
        .expect("execute");
    let exact: Value = serde_json::from_str(&exact.content).unwrap();
    assert_eq!(exact["matches"].as_array().unwrap().len(), 6);
    assert_eq!(exact["truncated"], json!(false), "{exact}");
}

#[cfg(unix)]
#[tokio::test]
async fn grep_files_skips_an_unreadable_subdirectory() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempdir().expect("tempdir");
    let ctx = ToolContext::new(tmp.path().to_path_buf());
    fs::write(tmp.path().join("found.txt"), "needle\n").expect("write");
    let locked = tmp.path().join("locked");
    fs::create_dir(&locked).expect("mkdir");
    fs::write(locked.join("hidden.txt"), "needle\n").expect("write");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).expect("chmod");
    if fs::read_dir(&locked).is_ok() {
        // Running with privileges that ignore directory modes; nothing to prove.
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).expect("chmod");
        return;
    }

    let result = GrepFilesTool
        .execute(json!({"pattern": "needle"}), &ctx)
        .await;
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).expect("chmod");

    let result = result.expect("an unreadable subdirectory must not fail the search");
    let parsed: Value = serde_json::from_str(&result.content).unwrap();
    let matches = parsed["matches"].as_array().unwrap();
    assert_eq!(matches.len(), 1, "{parsed}");
    assert!(
        matches[0]["file"]
            .as_str()
            .is_some_and(|file| file.ends_with("found.txt")),
        "{parsed}"
    );
    assert_eq!(parsed["unreadable_paths_skipped"], json!(1), "{parsed}");
}

#[test]
fn double_star_without_a_directory_boundary_is_a_string_prefix() {
    assert!(matches_glob("src/test_foo.rs", "src/test_**"));
    assert!(matches_glob("src/test_dir/a.rs", "src/test_**"));
    assert!(!matches_glob("src/other.rs", "src/test_**"));
}

#[test]
fn wildcards_before_double_star_match_directories() {
    assert!(matches_glob("packages/web/src/b.ts", "packages/*/src/**"));
    assert!(matches_glob(
        "packages/web/src/b.ts",
        "packages/*/src/**/*.ts"
    ));
    assert!(matches_glob(
        "packages/web/src/a/b.ts",
        "packages/*/src/**/*.ts"
    ));
    assert!(matches_glob("src1/a/file.rs", "src?/**/file.rs"));
    assert!(matches_glob("src/test_foo.rs", "s*/test_**"));
    assert!(matches_glob(
        "packages/web/src/a_test.ts",
        "packages/*/**_test.ts"
    ));
    assert!(matches_glob(
        "packages/web/src/test/a.ts",
        "packages/*/src/**/test/**"
    ));
    assert!(matches_glob(
        "packages/web/src/a/test/b.ts",
        "packages/*/src/**/test/*.ts"
    ));

    assert!(matches_glob("a.ts", "/**/*.ts"));
    assert!(matches_glob("src/a.ts", "/**/*.ts"));
    assert!(matches_glob("src/a.ts", "/**/src/*.ts"));
    assert!(!matches_glob("src/a.rs", "/**/*.ts"));

    assert!(!matches_glob("packages/web/src.ts", "packages/*/src/**"));
    assert!(!matches_glob("packages/web/srcs/a.ts", "packages/*/src/**"));
    assert!(!matches_glob("src/main.rs", "src/*/**"));
    assert!(!matches_glob("src1/notfile.rs", "src?/**/file.rs"));
    assert!(!matches_glob("a/x/b/y/noc", "a/*/**/b/*/**/c"));
    assert!(!matches_glob("src/data.ts", "src/**/a.ts"));
    assert!(!matches_glob("lib/abc/x/file.rs", "*/**/a*"));
    assert!(!matches_glob("web/b/x.ts", "*/**/b/**/b"));
    assert!(!matches_glob(
        "packages/web/src/xtest/b.ts",
        "packages/*/src/**/test/*.ts"
    ));
    assert!(!matches_glob(
        "packages/web/src/ui/test/fixtures/test_data/helper.ts",
        "packages/*/src/**/test/**/test_*.ts"
    ));
    assert!(!matches_glob("lib/x/y/abc/z/file.rs", "*/**/**/a*"));
    assert!(!matches_glob(
        "top/a/x/b/y/c_dir/foo.ts",
        "**/a*/**/b/**/c*.ts"
    ));
    assert!(!matches_glob("a/x/b/y/c/d", "a*/**/b/**/c??"));
    assert!(matches_glob("src/test_foo/a/b.rs", "src/test_**/a/b.rs"));
    assert!(!matches_glob("src/test_foo/xa/b.rs", "src/test_**/a/b.rs"));
    assert!(matches_glob("foo1/x/bar/baz", "foo**/bar/baz"));
    let repeated_slashes = "/**/".repeat(8000);
    assert!(!matches_glob("x", &format!("{repeated_slashes}y")));
    assert!(matches_glob("x", &format!("{repeated_slashes}x")));
}

#[tokio::test]
async fn grep_files_applies_globs_with_a_wildcard_before_double_star() {
    let tmp = tempdir().expect("tempdir");
    let ctx = ToolContext::new(tmp.path().to_path_buf());
    for dir in ["packages/web/src/ui", "packages/web/docs"] {
        fs::create_dir_all(tmp.path().join(dir)).expect("mkdir");
        fs::write(tmp.path().join(dir).join("a.ts"), "needle\n").expect("write");
    }

    for (filter, expected) in [
        ("include", "packages/web/src/ui/a.ts"),
        ("exclude", "packages/web/docs/a.ts"),
    ] {
        let result = GrepFilesTool
            .execute(
                json!({"pattern": "needle", filter: ["packages/*/src/**"]}),
                &ctx,
            )
            .await
            .expect("execute");
        let parsed: Value = serde_json::from_str(&result.content).unwrap();
        let matches = parsed["matches"].as_array().unwrap();
        assert_eq!(matches.len(), 1, "{filter}: {parsed}");
        assert_eq!(
            matches[0]["file"].as_str().unwrap().replace('\\', "/"),
            expected,
            "{filter}: {parsed}"
        );
    }
}

#[tokio::test]
async fn grep_files_include_directory_glob_matches_nested_files() {
    let tmp = tempdir().expect("tempdir");
    let ctx = ToolContext::new(tmp.path().to_path_buf());
    fs::create_dir_all(tmp.path().join("src").join("inner")).expect("mkdir");
    fs::create_dir_all(tmp.path().join("srcs")).expect("mkdir");
    fs::write(
        tmp.path().join("src").join("inner").join("a.rs"),
        "needle\n",
    )
    .expect("write");
    fs::write(tmp.path().join("srcs").join("b.rs"), "needle\n").expect("write");

    let result = GrepFilesTool
        .execute(json!({"pattern": "needle", "include": ["src/**"]}), &ctx)
        .await
        .expect("execute");
    let parsed: Value = serde_json::from_str(&result.content).unwrap();
    let files: Vec<&str> = parsed["matches"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| m["file"].as_str())
        .collect();
    assert_eq!(files.len(), 1, "{parsed}");
    assert!(
        files[0].replace('\\', "/").ends_with("src/inner/a.rs"),
        "{parsed}"
    );
}

#[tokio::test]
async fn grep_files_stops_at_the_cap_without_scanning_further_files() {
    let tmp = tempdir().expect("tempdir");
    let ctx = ToolContext::new(tmp.path().to_path_buf());
    for name in ["a.txt", "b.txt", "c.txt", "d.txt", "e.txt"] {
        fs::write(tmp.path().join(name), "needle\n").expect("write");
    }

    let result = GrepFilesTool
        .execute(json!({"pattern": "needle", "max_results": 2}), &ctx)
        .await
        .expect("execute");
    let parsed: Value = serde_json::from_str(&result.content).unwrap();
    assert_eq!(parsed["matches"].as_array().unwrap().len(), 2, "{parsed}");
    // The budget fills exactly at the end of the second file; the walk
    // must stop there rather than scan on looking for one more match.
    assert_eq!(parsed["files_searched"], json!(2), "{parsed}");
    assert_eq!(parsed["truncated"], json!(true), "{parsed}");
}

#[cfg(unix)]
#[tokio::test]
async fn grep_files_counts_an_unreadable_file() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempdir().expect("tempdir");
    let ctx = ToolContext::new(tmp.path().to_path_buf());
    fs::write(tmp.path().join("found.txt"), "needle\n").expect("write");
    let locked = tmp.path().join("locked.txt");
    fs::write(&locked, "needle\n").expect("write");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).expect("chmod");
    if fs::File::open(&locked).is_ok() {
        // Running with privileges that ignore file modes; nothing to prove.
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o644)).expect("chmod");
        return;
    }

    let result = GrepFilesTool
        .execute(json!({"pattern": "needle"}), &ctx)
        .await;
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o644)).expect("chmod");

    let parsed: Value = serde_json::from_str(&result.expect("execute").content).unwrap();
    assert_eq!(parsed["matches"].as_array().unwrap().len(), 1, "{parsed}");
    assert_eq!(parsed["unreadable_paths_skipped"], json!(1), "{parsed}");
}

#[test]
fn pathological_globs_stay_bounded() {
    let started = std::time::Instant::now();

    let nested = "{{a},c0,c1,c2,c3,c4,c5,c6,c7,c8,c9}".repeat(10);
    assert!(!matches_glob("file.txt", &nested));
    assert!(matches_glob("c3c7.txt", "{{a},c3}{{b},c7}.txt"));

    let deep = format!("{}x/b", "d/".repeat(30));
    let repeated = format!("{}x/b", "**/".repeat(10));
    assert!(matches_glob(&deep, &repeated));
    assert!(!matches_glob(&format!("{}x/c", "d/".repeat(30)), &repeated));

    let wild_heads = format!("{}x/b", "*/**/".repeat(10));
    assert!(matches_glob(&deep, &wild_heads));
    assert!(!matches_glob(
        &format!("{}x/c", "d/".repeat(30)),
        &wild_heads
    ));

    let many_dirs = format!("{}f.ts", "dir/".repeat(300));
    for absent in ["**/absent/**/x/y", "**/abs*t/**/x/y", "**/abs*t/**"] {
        for (i, _) in many_dirs.match_indices('/') {
            assert!(!matches_glob(&many_dirs[..i], absent));
        }
    }

    let deep_nesting = format!("{}x{}", "{".repeat(8000), ",y}".repeat(8000));
    assert!(!matches_glob("x", &deep_nesting));

    assert!(matches_glob("src/a/src", "src/**/**/src"));
    assert!(!matches_glob("src", "src/**/**/src"));
    assert!(!matches_glob("src/foo.rs", "src/**/**/src"));
    assert!(matches_glob("src1/a/b/file.rs", "src*/**/**/file.rs"));

    let many_stars = format!("{}b", "*a".repeat(10));
    let a40 = "a".repeat(40);
    assert!(!matches_glob(&format!("{a40}.rs"), &many_stars));
    assert!(matches_glob(&format!("{a40}b"), &many_stars));

    assert!(
        started.elapsed() < std::time::Duration::from_secs(2),
        "took {:?}",
        started.elapsed()
    );
}

#[tokio::test]
async fn grep_files_defaults_to_zero_context_and_appends_excludes() {
    let tmp = tempdir().expect("tempdir");
    let ctx = ToolContext::new(tmp.path().to_path_buf());
    fs::create_dir_all(tmp.path().join("target").join("debug")).expect("mkdir target");
    fs::create_dir_all(tmp.path().join("fixtures")).expect("mkdir fixtures");
    fs::create_dir_all(tmp.path().join("src")).expect("mkdir src");
    fs::write(
        tmp.path().join("target").join("debug").join("gen.rs"),
        "before\nneedle\nafter\n",
    )
    .expect("write target");
    fs::write(
        tmp.path().join("fixtures").join("skip.rs"),
        "before\nneedle\nafter\n",
    )
    .expect("write fixtures");
    fs::write(
        tmp.path().join("src").join("lib.rs"),
        "before\nneedle\nafter\n",
    )
    .expect("write src");

    let appended = GrepFilesTool
        .execute(
            json!({"pattern": "needle", "exclude": ["fixtures/**"]}),
            &ctx,
        )
        .await
        .expect("append excludes");
    let appended: Value = serde_json::from_str(&appended.content).expect("json");
    let matches = appended["matches"].as_array().expect("matches");
    assert_eq!(matches.len(), 1, "{appended}");
    assert_eq!(
        matches[0]["file"].as_str().unwrap().replace('\\', "/"),
        "src/lib.rs"
    );
    assert!(matches[0].get("context_before").is_none(), "{appended}");
    assert!(matches[0].get("context_after").is_none(), "{appended}");

    let replaced = GrepFilesTool
        .execute(
            json!({
                "pattern": "needle",
                "exclude": ["fixtures/**"],
                "replace_default_excludes": true
            }),
            &ctx,
        )
        .await
        .expect("replace excludes");
    let replaced: Value = serde_json::from_str(&replaced.content).expect("json");
    let mut files: Vec<String> = replaced["matches"]
        .as_array()
        .expect("matches")
        .iter()
        .filter_map(|m| m["file"].as_str().map(|path| path.replace('\\', "/")))
        .collect();
    files.sort_unstable();
    assert_eq!(files, vec!["src/lib.rs", "target/debug/gen.rs"]);
}

#[tokio::test]
async fn grep_files_supports_files_only_and_count_modes() {
    let tmp = tempdir().expect("tempdir");
    let ctx = ToolContext::new(tmp.path().to_path_buf());
    fs::write(tmp.path().join("a.rs"), "needle\nneedle\nneedle\n").expect("write a");
    fs::write(tmp.path().join("b.rs"), "needle\nother\n").expect("write b");
    fs::write(tmp.path().join("c.rs"), "nothing here\n").expect("write c");

    let files_only = GrepFilesTool
        .execute(json!({"pattern": "needle", "mode": "files_only"}), &ctx)
        .await
        .expect("files_only");
    let files_only: Value = serde_json::from_str(&files_only.content).expect("json");
    assert_eq!(files_only["files"], json!(["a.rs", "b.rs"]));
    assert_eq!(files_only["total_files"], json!(2));
    assert_eq!(files_only["truncated"], json!(false));
    assert!(files_only.get("matches").is_none(), "{files_only}");

    let files_only_capped = GrepFilesTool
        .execute(
            json!({"pattern": "needle", "mode": "files_only", "max_results": 1}),
            &ctx,
        )
        .await
        .expect("files_only capped");
    let files_only_capped: Value = serde_json::from_str(&files_only_capped.content).expect("json");
    assert_eq!(files_only_capped["files"].as_array().unwrap().len(), 1);
    assert_eq!(files_only_capped["total_files"], json!(1));
    assert_eq!(files_only_capped["truncated"], json!(true));

    let count = GrepFilesTool
        .execute(json!({"pattern": "needle", "mode": "count"}), &ctx)
        .await
        .expect("count");
    let count: Value = serde_json::from_str(&count.content).expect("json");
    assert_eq!(
        count["counts"],
        json!([
            {"file": "a.rs", "count": 3},
            {"file": "b.rs", "count": 1}
        ])
    );
    assert_eq!(count["total_matches"], json!(4));
    assert_eq!(count["total_files"], json!(2));
    assert_eq!(count["truncated"], json!(false));

    let count_capped = GrepFilesTool
        .execute(
            json!({"pattern": "needle", "mode": "count", "max_results": 1}),
            &ctx,
        )
        .await
        .expect("count capped");
    let count_capped: Value = serde_json::from_str(&count_capped.content).expect("json");
    assert_eq!(count_capped["counts"].as_array().unwrap().len(), 1);
    assert_eq!(count_capped["total_files"], json!(1));
    assert_eq!(count_capped["truncated"], json!(true));

    let invalid = GrepFilesTool
        .execute(json!({"pattern": "needle", "mode": "bogus"}), &ctx)
        .await
        .expect_err("invalid mode must fail");
    assert!(invalid.to_string().contains("bogus"), "{invalid}");
}

#[tokio::test]
async fn test_grep_files_clips_huge_single_line_matches_around_the_match() {
    let tmp = tempdir().expect("tempdir");
    let ctx = ToolContext::new(tmp.path().to_path_buf());
    let line = format!("{}NEEDLE{}", "é".repeat(60_000), "x".repeat(60_000));
    fs::write(
        tmp.path().join("fixture.jsonl"),
        format!("{}\n{line}\n{}\n", "a".repeat(50_000), "b".repeat(50_000)),
    )
    .expect("write");

    let result = GrepFilesTool
        .execute(json!({"pattern": "NEEDLE", "context_lines": 1}), &ctx)
        .await
        .expect("execute");

    assert!(result.success);
    assert!(result.content.len() < 4_000, "{}", result.content.len());
    let parsed: Value = serde_json::from_str(&result.content).expect("valid json");
    let text = parsed.to_string();
    assert!(text.contains("NEEDLE"), "{text}");
    assert!(text.contains("bytes]"), "{text}");
}

#[tokio::test]
async fn test_grep_blocking_wrapper_cancels_worker_on_timeout() {
    use std::time::Duration;

    let (finished, worker_finished) = tokio::sync::oneshot::channel();
    let err = super::run_blocking_grep(Duration::from_millis(1), None, move |cancel_token| {
        while !cancel_token.is_cancelled() {
            std::thread::sleep(Duration::from_millis(1));
        }
        let _ = finished.send(cancel_token.is_cancelled());
        Err(super::grep_cancelled())
    })
    .await
    .expect_err("slow grep_files worker should time out");

    assert!(
        matches!(err, crate::tools::spec::ToolError::Timeout { seconds: 1 }),
        "unexpected error: {err:?}"
    );
    assert!(
        tokio::time::timeout(Duration::from_secs(1), worker_finished)
            .await
            .expect("timed-out worker must stop")
            .expect("worker completion"),
        "timeout must cancel the worker without a parent cancellation token"
    );

    // Timeout with a parent token must cancel only the worker child token.
    let parent = CancellationToken::new();
    let (finished2, worker_finished2) = tokio::sync::oneshot::channel();
    let err2 = super::run_blocking_grep(
        Duration::from_millis(1),
        Some(parent.clone()),
        move |cancel_token| {
            while !cancel_token.is_cancelled() {
                std::thread::sleep(Duration::from_millis(1));
            }
            let _ = finished2.send(cancel_token.is_cancelled());
            Err(super::grep_cancelled())
        },
    )
    .await
    .expect_err("slow grep_files worker with parent token should time out");

    assert!(
        matches!(err2, crate::tools::spec::ToolError::Timeout { seconds: 1 }),
        "unexpected error: {err2:?}"
    );
    assert!(
        tokio::time::timeout(Duration::from_secs(1), worker_finished2)
            .await
            .expect("timed-out worker must stop")
            .expect("worker completion"),
    );
    assert!(
        !parent.is_cancelled(),
        "timeout must not cancel the caller's parent token"
    );
}

#[tokio::test]
async fn grep_files_returns_the_matches_found_before_time_ran_out() {
    const CHECKS_PER_FILE: usize = 3;

    let tmp = tempdir().expect("tempdir");
    let ctx = ToolContext::new(tmp.path().to_path_buf());
    let names = ["a.txt", "b.txt", "c.txt"];
    for name in names {
        fs::write(tmp.path().join(name), "needle one\nneedle two\n").expect("write");
    }
    let checks_in_full_search = names.len() * CHECKS_PER_FILE;

    for mode in ["matches", "files_only", "count"] {
        for stop_at in 0..=checks_in_full_search {
            let checks = std::cell::Cell::new(0);
            let result = GrepFilesTool
                .search_until(
                    json!({"pattern": "needle", "mode": mode, "context_lines": 1}),
                    &ctx,
                    move |_| checks.replace(checks.get() + 1) == stop_at,
                )
                .await
                .expect("running out of time must not lose the matches");
            let parsed: Value = serde_json::from_str(&result.content).unwrap();
            let case = format!("{mode} stopped at check {stop_at}: {parsed}");

            let lines_read = stop_at - stop_at.div_ceil(CHECKS_PER_FILE);
            let files_matched = (stop_at + 1) / CHECKS_PER_FILE;
            let (list, listed) = match mode {
                "matches" => ("matches", lines_read),
                "files_only" => ("files", files_matched),
                _ => ("counts", files_matched),
            };
            assert_eq!(parsed[list].as_array().unwrap().len(), listed, "{case}");
            if mode != "files_only" {
                assert_eq!(parsed["total_matches"], json!(lines_read), "{case}");
            }
            assert_eq!(
                parsed["files_searched"],
                json!(stop_at / CHECKS_PER_FILE),
                "{case}"
            );

            let partial = stop_at < checks_in_full_search;
            assert!(result.success, "{case}");
            assert_eq!(parsed["truncated"], json!(partial), "{case}");
            assert!(parsed.get("max_results").is_none(), "{case}");
            assert_eq!(
                result.content.starts_with(r#"{"partial":true,"#),
                partial,
                "{case}"
            );
            assert_eq!(
                parsed["note"]
                    .as_str()
                    .is_some_and(|note| note.starts_with("timed out, partial")),
                partial,
                "{case}"
            );
            assert_eq!(
                result.metadata,
                partial.then(|| {
                    json!({"partial": true, "stopped_after_secs": parsed["stopped_after_secs"]})
                }),
                "{case}"
            );
        }
    }
}

#[tokio::test]
async fn test_grep_files_clamps_oversized_max_results() {
    let tmp = tempdir().expect("tempdir");
    let ctx = ToolContext::new(tmp.path().to_path_buf());
    let content = "needle\n".repeat(super::MAX_RESULTS_LIMIT + 50);
    fs::write(tmp.path().join("many.txt"), content).expect("write");

    let result = GrepFilesTool
        .execute(json!({"pattern": "needle", "max_results": 1_000_000}), &ctx)
        .await
        .expect("execute");
    assert!(result.success);
    let parsed: Value = serde_json::from_str(&result.content).expect("valid json");
    assert_eq!(
        parsed["matches"].as_array().expect("matches").len(),
        super::MAX_RESULTS_LIMIT
    );
    assert_eq!(parsed["total_matches"], json!(super::MAX_RESULTS_LIMIT));
    assert_eq!(parsed["truncated"], json!(true));
}

#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn grep_files_skips_codewhale_credential_files_and_refuses_hardlink_and_swapped_symlink() {
    let _env_lock = crate::test_support::lock_test_env();
    let parent = tempdir().expect("parent");
    let workspace = parent.path().join("ws");
    let outside = parent.path().join("outside");
    fs::create_dir_all(&workspace).expect("mkdir ws");
    fs::create_dir_all(&outside).expect("mkdir outside");
    let ws_canon = workspace.canonicalize().expect("canon ws");
    let cw_home = ws_canon.join("cw-home");
    fs::create_dir_all(cw_home.join("secrets")).expect("mkdir cw-home");
    let _codewhale_home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", &cw_home);
    let _config_path = crate::test_support::EnvVarGuard::remove("CODEWHALE_CONFIG_PATH");
    let _legacy_config_path = crate::test_support::EnvVarGuard::remove("DEEPSEEK_CONFIG_PATH");

    fs::write(ws_canon.join("visible.txt"), "NEEDLE_VISIBLE\n").expect("write visible");
    fs::write(cw_home.join("config.toml"), "api_key = \"NEEDLE_CONFIG\"\n").expect("write config");
    fs::write(cw_home.join("secrets").join("tok.txt"), "NEEDLE_SECRET\n").expect("write secret");
    let outside_secret = outside.join("secret.txt");
    fs::write(&outside_secret, "NEEDLE_HARDLINK\n").expect("write outside");
    fs::hard_link(&outside_secret, ws_canon.join("linked.txt")).expect("hardlink");

    let ctx = ToolContext::new(&ws_canon);
    let result = GrepFilesTool
        .execute(json!({"pattern": "NEEDLE_"}), &ctx)
        .await
        .expect("grep workspace");
    let parsed: Value = serde_json::from_str(&result.content).expect("valid json");
    let matches = parsed["matches"].as_array().expect("matches");
    assert_eq!(matches.len(), 1, "{parsed}");
    assert_eq!(matches[0]["file"], json!("visible.txt"), "{parsed}");
    assert_eq!(parsed["files_searched"], json!(1), "{parsed}");
    assert_eq!(parsed["unreadable_paths_skipped"], json!(1), "{parsed}");

    let trusted_ctx = ToolContext::new(&ws_canon).with_trust_mode(true);
    let cred_err = GrepFilesTool
        .execute(
            json!({
                "pattern": "NEEDLE_",
                "path": cw_home.join("config.toml").to_string_lossy()
            }),
            &trusted_ctx,
        )
        .await
        .expect_err("direct grep on CODEWHALE_HOME/config.toml must fail");
    assert!(
        matches!(
            cred_err,
            crate::tools::spec::ToolError::PermissionDenied { .. }
        ),
        "{cred_err:?}"
    );

    let mut strict_trusted_ctx = ToolContext::new(&ws_canon).with_trust_mode(true);
    strict_trusted_ctx.strict_workspace_confinement = true;
    let escape_err = GrepFilesTool
        .execute(
            json!({
                "pattern": "NEEDLE_",
                "path": outside.to_string_lossy()
            }),
            &strict_trusted_ctx,
        )
        .await
        .expect_err("strict confinement must refuse outside search root even in trust mode");
    assert!(
        matches!(
            escape_err,
            crate::tools::spec::ToolError::PathEscape { .. }
                | crate::tools::spec::ToolError::PermissionDenied { .. }
        ),
        "{escape_err:?}"
    );

    #[cfg(unix)]
    {
        let swap_path = ws_canon.join("swap.txt");
        fs::write(&swap_path, "benign\n").expect("write swap");
        let boundary = crate::tools::file::OpenedReadBoundary::from_context(
            &ctx,
            "grep_files",
            ".",
            ws_canon.clone(),
            None,
            true,
        )
        .await;
        fs::remove_file(&swap_path).expect("remove swap");
        std::os::unix::fs::symlink(&outside_secret, &swap_path).expect("symlink swap");
        let swap_err = crate::tools::file::open_verified_search_file(&swap_path, &boundary, false)
            .expect_err("swapped symlink must be refused by open_verified_search_file");
        assert!(
            matches!(
                swap_err,
                crate::tools::spec::ToolError::PermissionDenied { .. }
            ),
            "{swap_err:?}"
        );

        let swapped_parent = ws_canon.join("swapped_parent");
        std::os::unix::fs::symlink(&outside, &swapped_parent).expect("symlink parent");
        let parent_swap_err = crate::tools::file::open_verified_search_file(
            &swapped_parent.join("secret.txt"),
            &boundary,
            false,
        )
        .expect_err("non-strict anchored search open must refuse swapped parent symlink");
        assert!(
            matches!(
                parent_swap_err,
                crate::tools::spec::ToolError::PermissionDenied { .. }
            ),
            "{parent_swap_err:?}"
        );

        fs::write(ws_canon.join(".env"), "SECRET=1\n").expect("write .env");
        let follow_env_link = ws_canon.join("link_env.txt");
        std::os::unix::fs::symlink(ws_canon.join(".env"), &follow_env_link).expect("symlink .env");
        let follow_cred_link = ws_canon.join("link_cred.txt");
        std::os::unix::fs::symlink(cw_home.join("config.toml"), &follow_cred_link)
            .expect("symlink config.toml");
        for link in [&follow_env_link, &follow_cred_link] {
            let follow_err = crate::tools::file::open_verified_search_file(link, &boundary, true)
                .expect_err("follow_symlinks search open must refuse denied/credential target");
            assert!(
                matches!(
                    follow_err,
                    crate::tools::spec::ToolError::PermissionDenied { .. }
                ),
                "{}: {follow_err:?}",
                link.display()
            );
        }
    }
}

#[test]
fn a_walk_resolves_the_credential_paths_once() {
    let tmp = tempdir().expect("tempdir");
    for dir in 0..4 {
        let dir = tmp.path().join(format!("dir{dir}"));
        fs::create_dir(&dir).expect("mkdir");
        for file in 0..10 {
            fs::write(dir.join(format!("{file}.txt")), "needle\n").expect("write");
        }
    }
    let resolved = || super::super::credential_paths::RESOLVED.with(std::cell::Cell::get);
    let before = resolved();
    let mut visited = 0;
    super::visit_files(tmp.path(), &[], &[], None, &|| false, false, &mut |_| {
        visited += 1;
        Ok(super::WalkControl::Continue)
    })
    .expect("walk");
    assert_eq!(visited, 40);
    assert_eq!(resolved() - before, 1);
}

#[test]
fn walk_skips_config_and_vault_but_keeps_unrelated_project_config() {
    let _guard = crate::test_support::lock_test_env();
    let tmp = tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let home = root.join("profile");
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", &home);
    let _config = crate::test_support::EnvVarGuard::remove("CODEWHALE_CONFIG_PATH");
    let _legacy = crate::test_support::EnvVarGuard::remove("DEEPSEEK_CONFIG_PATH");
    fs::create_dir_all(home.join("secrets")).unwrap();
    for path in [
        "config.toml",
        "profile/config.toml",
        "profile/config.toml.bak",
        "profile/secrets/key",
    ] {
        fs::write(root.join(path), "needle").unwrap();
    }
    let mut visited = vec![];
    super::visit_files(&root, &[], &[], None, &|| false, false, &mut |path| {
        visited.push(path.to_owned());
        Ok(super::WalkControl::Continue)
    })
    .unwrap();
    assert_eq!(visited, [root.join("config.toml")]);
}

#[tokio::test]
async fn grep_files_reports_coverage_at_size_boundary_for_explicit_and_recursive_searches() {
    let tmp = tempdir().unwrap();
    let ctx = ToolContext::new(tmp.path());
    for extra in [0, 1] {
        let marker = b"\nneedle\n";
        let mut bytes = vec![b'x'; super::MAX_FILE_SIZE as usize + extra - marker.len()];
        bytes.extend_from_slice(marker);
        fs::write(tmp.path().join("big.txt"), bytes).unwrap();
        for path in ["big.txt", "."] {
            for mode in ["matches", "files_only", "count"] {
                let result = GrepFilesTool
                    .execute(json!({"pattern":"needle","path":path,"mode":mode}), &ctx)
                    .await
                    .unwrap();
                let body: Value = serde_json::from_str(&result.content).unwrap();
                let key = if mode == "files_only" {
                    "total_files"
                } else {
                    "total_matches"
                };
                if extra == 0 {
                    assert_eq!(body[key], 1);
                    assert_eq!(body["files_searched"], 1);
                    assert_ne!(body["partial"], true);
                } else {
                    assert_eq!(body[key], 0);
                    assert_eq!(body["files_searched"], 0);
                    assert_eq!(body["partial"], true);
                    assert_eq!(body["skipped"]["over_10_mib"], 1);
                    assert!(body["coverage"].as_str().unwrap().contains("offset"));
                    assert_eq!(result.metadata.unwrap()["partial"], true);
                }
            }
        }
    }
}

#[tokio::test]
async fn grep_files_counts_binary_files_without_calling_the_search_incomplete() {
    let tmp = tempdir().unwrap();
    let ctx = ToolContext::new(tmp.path());
    fs::write(tmp.path().join("notes.txt"), "needle\n").unwrap();
    fs::write(tmp.path().join("logo.png"), b"\x89PNG\r\n\x1a\n\0\xff").unwrap();
    fs::File::create(tmp.path().join("video.mp4"))
        .unwrap()
        .set_len(super::MAX_FILE_SIZE + 1)
        .unwrap();
    for mode in ["matches", "files_only", "count"] {
        for (path, skipped, partial) in [(".", 2, false), ("logo.png", 1, true)] {
            let result = GrepFilesTool
                .execute(json!({"pattern":"needle","path":path,"mode":mode}), &ctx)
                .await
                .unwrap();
            let body: Value = serde_json::from_str(&result.content).unwrap();
            assert_eq!(body["skipped"]["not_utf8"], skipped);
            assert_eq!(body["skipped"]["over_10_mib"], 0);
            assert_eq!(body["partial"] == true, partial);
            assert_eq!(body.get("coverage").is_some(), partial);
            assert_eq!(result.metadata.is_some(), partial);
        }
    }
}
