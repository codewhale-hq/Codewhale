//! The component contract, as checks (see `CONTRIBUTING-COMPONENTS.md`).

use std::path::Path;

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

/// Components name roles; they never name a color. A raw `Color::...`,
/// `Rgb(..)` or `Indexed(..)` in `src/components` would not follow the
/// theme, the terminal's depth or `NO_COLOR`.
#[test]
fn components_never_name_a_color() {
    let mut found = Vec::new();
    let dir = root().join("src/components");
    for entry in std::fs::read_dir(&dir).expect("src/components") {
        let path = entry.expect("entry").path();
        if path.extension().is_none_or(|e| e != "rs") {
            continue;
        }
        let source = std::fs::read_to_string(&path).expect("component source");
        for (n, line) in source.lines().enumerate() {
            let code = line.split("//").next().unwrap_or_default();
            if ["Color::", "style::Color", "Rgb(", "Indexed("]
                .iter()
                .any(|p| code.contains(p))
            {
                found.push(format!(
                    "{}:{}: {}",
                    path.strip_prefix(root()).unwrap_or(&path).display(),
                    n + 1,
                    line.trim()
                ));
            }
        }
    }
    assert!(
        found.is_empty(),
        "name a Role and paint with theme.fg/theme.bg instead:\n{}",
        found.join("\n")
    );
}
