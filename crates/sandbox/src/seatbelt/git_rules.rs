use crate::git_guard::shares_a_rule;
use crate::policy::WritableRoot;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Seatbelt refuses a pattern of more than about 1,000 characters.
const PATTERN_LIMIT: usize = 900;

/// Rules that keep Git settings and hooks as they are, because Git loads them
/// later outside the sandbox. Repositories that share a parent folder share a
/// rule: Seatbelt needs seconds for thousands of separate paths, and refuses a
/// profile that compiles to more than 64 KiB.
pub(super) fn denial(roots: &[WritableRoot]) -> String {
    let mut rules = String::new();
    let read_only = filters(
        roots.iter().flat_map(|root| &root.git.read_only),
        &[
            ".git/hooks",
            ".git/config",
            ".git/commondir",
            ".git/config.worktree",
            ".git",
            "HEAD",
            "hooks",
            "config",
            "commondir",
            "config.worktree",
            "gitdir",
        ],
        "subpath",
    );
    if !read_only.is_empty() {
        rules.push_str("\n\n; Git settings and hooks that later run outside the sandbox\n");
        rules.push_str(&format!("(deny file-write*{read_only})\n"));
    }
    let pinned = filters(
        roots.iter().flat_map(|root| &root.git.pinned),
        &[".git", ""],
        "literal",
    );
    if !pinned.is_empty() {
        rules.push_str(&format!(
            "(deny file-write-unlink file-write-create file-write-acl file-write-flags file-write-owner{pinned})\n"
        ));
    }
    let opened: BTreeSet<&PathBuf> = roots.iter().map(|root| &root.root).collect();
    let inner = filters(
        roots
            .iter()
            .flat_map(|root| &root.git.pinned)
            .filter(|folder| !opened.contains(folder)),
        &[".git", ""],
        "literal",
    );
    if !inner.is_empty() {
        rules.push_str(&format!("(deny file-write-mode{inner})\n"));
    }
    for closed in roots.iter().flat_map(|root| &root.git.closed) {
        let reopened: String = roots
            .iter()
            .map(|root| &root.root)
            .filter(|root| *root != closed && root.starts_with(closed))
            .map(|root| exact("subpath", root))
            .collect();
        let reopened = if reopened.is_empty() {
            String::new()
        } else {
            format!(" (require-not (require-any{reopened}))")
        };
        rules.push_str(&format!(
            "(deny file-write* (require-all{}{reopened}))\n",
            exact("subpath", closed)
        ));
    }
    rules
}

fn exact(kind: &str, path: &Path) -> String {
    let path = path
        .to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    format!(" ({kind} \"{path}\")")
}

/// Filters that match `paths`, and for `subpath` everything below them. A
/// path that ends in one of `endings` is grouped with its neighbours.
fn filters<'path>(
    paths: impl Iterator<Item = &'path PathBuf>,
    endings: &[&'static str],
    kind: &str,
) -> String {
    let mut text = String::new();
    let mut folders: BTreeMap<&Path, BTreeSet<&'static str>> = BTreeMap::new();
    for path in paths.collect::<BTreeSet<_>>() {
        let split = endings.iter().find_map(|ending| {
            let mut folder = path.as_path();
            for _ in Path::new(ending).components() {
                folder = folder.parent()?;
            }
            let fits = path.ends_with(ending) || ending.is_empty();
            (fits && shares_a_rule(folder)).then_some((folder, *ending))
        });
        match split {
            Some((folder, ending)) => {
                folders.entry(folder).or_default().insert(ending);
            }
            None => text.push_str(&exact(kind, path)),
        }
    }
    let mut groups: BTreeMap<(&Path, BTreeSet<&'static str>), Vec<String>> = BTreeMap::new();
    for (folder, endings) in folders {
        if let (Some(parent), Some(name)) = (folder.parent(), folder.file_name()) {
            groups
                .entry((parent, endings))
                .or_default()
                .push(escape(&name.to_string_lossy()));
        }
    }
    let below = if kind == "subpath" { "(/|$)" } else { "$" };
    for ((parent, endings), names) in groups {
        let parent = escape(parent.to_string_lossy().trim_end_matches('/'));
        let endings: Vec<String> = endings
            .iter()
            .map(|ending| {
                if ending.is_empty() {
                    String::new()
                } else {
                    format!("/{}", escape(ending))
                }
            })
            .collect();
        let endings = endings.join("|");
        text.push_str(&format!(
            " (require-all (regex #\"^{parent}/[^/]+({endings}){below}\") (require-any"
        ));
        let mut pattern = String::new();
        for name in &names {
            if !pattern.is_empty() && parent.len() + pattern.len() + name.len() > PATTERN_LIMIT {
                text.push_str(&format!(" (regex #\"^{parent}/({pattern})(/|$)\")"));
                pattern.clear();
            }
            if !pattern.is_empty() {
                pattern.push('|');
            }
            pattern.push_str(name);
        }
        text.push_str(&format!(" (regex #\"^{parent}/({pattern})(/|$)\")))"));
    }
    text
}

fn escape(text: &str) -> String {
    text.replace('.', "\\.").replace('+', "\\+")
}

#[cfg(test)]
#[path = "git_rules/tests.rs"]
mod tests;
