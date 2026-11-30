//! Production tool and session code writes files through `write_atomic` or
//! `WorkspaceFile`, never a raw `fs::write`, which truncates in place and
//! leaves a torn file when the process dies mid-write.
//!
//! `ALLOWED_RAW_WRITES` is the audited baseline of production sites that still
//! call `fs::write` directly. A new site fails the test; a baseline entry
//! that no longer matches fails it too, so the map only ever shrinks.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

const SCANNED_DIRS: &[&str] = &["src/tools", "src/session_manager"];

const ALLOWED_RAW_WRITES: &[(&str, usize)] = &[
    ("src/tools/github/shape.rs", 1),
    ("src/tools/image_ocr.rs", 1),
    ("src/tools/review.rs", 1),
    ("src/tools/tasks.rs", 1),
    ("src/tools/workflow/verified_candidate/artifact.rs", 2),
];

fn is_test_file(path: &Path) -> bool {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    name == "tests.rs"
        || name.ends_with("_tests.rs")
        || name.starts_with("test_cases")
        || path.components().any(|c| c.as_os_str() == "tests")
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") && !is_test_file(&path) {
            out.push(path);
        }
    }
}

fn raw_writes_in(source: &str) -> usize {
    let lines: Vec<&str> = source.lines().collect();
    let mut count = 0;
    for (index, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with("#[cfg(")
            && trimmed.contains("test")
            && lines[index + 1..]
                .iter()
                .map(|l| l.trim())
                .find(|l| !l.starts_with("#["))
                .is_some_and(|l| l.starts_with("mod ") || l.starts_with("pub mod "))
        {
            break;
        }
        if trimmed.starts_with("//") {
            continue;
        }
        let mut rest = *line;
        while let Some(at) = rest.find("fs::write(") {
            let preceded_by_ident = rest[..at]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_alphanumeric() || c == '_');
            if !preceded_by_ident {
                count += 1;
            }
            rest = &rest[at + "fs::write(".len()..];
        }
    }
    count
}

fn scan() -> BTreeMap<String, usize> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    for dir in SCANNED_DIRS {
        rust_files(&root.join(dir), &mut files);
    }
    let mut found = BTreeMap::new();
    for path in files {
        let source = fs::read_to_string(&path).expect("read source");
        let count = raw_writes_in(&source);
        if count > 0 {
            let rel = path.strip_prefix(root).expect("under crate root");
            found.insert(rel.to_string_lossy().replace('\\', "/"), count);
        }
    }
    found
}

#[test]
fn no_new_raw_fs_write_in_tools_or_session_manager() {
    let found = scan();
    let allowed: BTreeMap<&str, usize> = ALLOWED_RAW_WRITES.iter().copied().collect();
    let mut problems = Vec::new();
    for (path, count) in &found {
        let limit = allowed.get(path.as_str()).copied().unwrap_or(0);
        if *count > limit {
            problems.push(format!(
                "{path}: {count} raw fs::write call(s), baseline {limit}; use write_atomic or WorkspaceFile"
            ));
        }
    }
    for (path, limit) in &allowed {
        let count = found.get(*path).copied().unwrap_or(0);
        if count < *limit {
            problems.push(format!(
                "{path}: {count} raw fs::write call(s) < baseline {limit}; lower ALLOWED_RAW_WRITES"
            ));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn detector_counts_production_writes_only() {
    let source = "fn a() { std::fs::write(p, b)?; }\n// fs::write(x)\nfn b() { tokio::fs::write(p, b).await?; }\n#[cfg(test)]\nmod tests { fn t() { fs::write(p, b); } }\n";
    assert_eq!(raw_writes_in(source), 2);
    assert_eq!(
        raw_writes_in("fn a() { write_atomic(p, b); my_fs::write(p); }"),
        0
    );
}
