use std::sync::OnceLock;

use anyhow::Result;
use serde_json::Value as Json;

use super::parse_npm_range;

pub(crate) struct DshWindow {
    pub(crate) target: semver::Version,
    /// Newest first; the target is one of them.
    pub(crate) supported: Vec<semver::Version>,
}

impl DshWindow {
    fn read(table: &[u8]) -> Result<Self, String> {
        let table: Json = serde_json::from_slice(table)
            .map_err(|_| "The pinned DSH compatibility table is unreadable.".to_string())?;
        let parse = |text: Option<&str>, field: &str| {
            text.and_then(|text| semver::Version::parse(text).ok())
                .ok_or_else(|| {
                    format!("The pinned DSH compatibility table has no valid `{field}`.")
                })
        };
        let target = parse(
            table.get("target_dsh_version").and_then(Json::as_str),
            "target_dsh_version",
        )?;
        let mut supported = table
            .get("supported_dsh_versions")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
            .map(|entry| {
                parse(
                    entry.get("version").and_then(Json::as_str),
                    "supported_dsh_versions",
                )
            })
            .collect::<Result<Vec<_>, _>>()?;
        if !supported.contains(&target) {
            return Err(
                "The pinned DSH compatibility table targets a version it does not support.".into(),
            );
        }
        supported.sort_by(|left, right| right.cmp(left));
        supported.dedup();
        Ok(Self { target, supported })
    }

    fn satisfying(&self, range: &str) -> Result<Vec<&semver::Version>, String> {
        let clauses = parse_npm_range(range)?;
        Ok(self
            .supported
            .iter()
            .filter(|candidate| {
                clauses
                    .iter()
                    .any(|bounds| bounds.iter().all(|bound| bound.matches(candidate)))
            })
            .collect())
    }

    /// The newest supported version every range admits.
    pub(crate) fn newest_for_all(&self, ranges: &[&str]) -> Option<semver::Version> {
        let admitted = ranges
            .iter()
            .map(|range| self.satisfying(range).unwrap_or_default())
            .collect::<Vec<_>>();
        self.supported
            .iter()
            .find(|candidate| admitted.iter().all(|versions| versions.contains(candidate)))
            .cloned()
    }

    pub(crate) fn describe(&self) -> String {
        let others = self
            .supported
            .iter()
            .filter(|version| **version != self.target)
            .map(ToString::to_string)
            .collect::<Vec<_>>();
        if others.is_empty() {
            format!("DSH {}", self.target)
        } else {
            format!("DSH {} (also {})", self.target, others.join(", "))
        }
    }
}

pub(crate) fn window() -> Result<&'static DshWindow> {
    static WINDOW: OnceLock<Result<DshWindow, String>> = OnceLock::new();
    WINDOW
        .get_or_init(|| DshWindow::read(crate::activation::DSH_COMPATIBILITY))
        .as_ref()
        .map_err(|error| anyhow::Error::msg(error.clone()))
}

pub(crate) fn match_supported_dsh_range(range: &str) -> Result<Option<semver::Version>, String> {
    let window = window().map_err(|error| error.to_string())?;
    Ok(window.satisfying(range)?.first().map(|v| (*v).clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(target: &str, versions: &[&str]) -> Vec<u8> {
        serde_json::json!({
            "target_dsh_version": target,
            "supported_dsh_versions": versions.iter().map(|version| serde_json::json!({"version": version})).collect::<Vec<_>>(),
        })
        .to_string()
        .into_bytes()
    }

    #[test]
    fn the_pinned_window_covers_the_current_line_and_the_earlier_one() {
        let window = window().unwrap();
        assert_eq!(window.supported.first(), Some(&window.target));
        for range in [
            "0.4.0-rc.1",
            ">=0.4.0-rc.1",
            "^0.3.0-rc.1 || ^0.4.0-alpha.1",
        ] {
            let matched = match_supported_dsh_range(range).unwrap();
            assert_eq!(matched.unwrap().to_string(), "0.4.0-rc.1", "{range}");
        }
        for (range, version) in [
            ("0.2.1-rc.5", "0.2.1-rc.5"),
            ("0.2.2-rc.1", "0.2.2-rc.1"),
            ("^0.2.1-rc.5", "0.2.2-rc.5"),
            (">=0.2.2-rc.2 <0.2.3", "0.2.2-rc.5"),
        ] {
            let matched = match_supported_dsh_range(range).unwrap();
            assert_eq!(matched.unwrap().to_string(), version, "{range}");
        }
        for range in ["^0.2.3-alpha.1", "0.3.0-rc.4", ">=0.9.0", "^1.0.0"] {
            assert!(
                match_supported_dsh_range(range).unwrap().is_none(),
                "{range}"
            );
        }
        assert!(match_supported_dsh_range("not a range").is_err());
    }

    #[test]
    fn several_ranges_agree_on_the_newest_version_they_share() {
        let window = DshWindow::read(&table("0.4.0", &["0.2.0", "0.4.0", "0.3.0"])).unwrap();
        assert_eq!(window.supported[0].to_string(), "0.4.0");
        let shared = window.newest_for_all(&[">=0.2.0", "<0.4.0"]);
        assert_eq!(shared.unwrap().to_string(), "0.3.0");
        assert!(window.newest_for_all(&["0.2.0", "0.4.0"]).is_none());
        assert_eq!(window.newest_for_all(&[]).unwrap().to_string(), "0.4.0");
        assert_eq!(window.describe(), "DSH 0.4.0 (also 0.3.0, 0.2.0)");
    }

    #[test]
    fn a_table_that_names_no_usable_window_is_refused() {
        assert!(DshWindow::read(b"{").is_err());
        assert!(DshWindow::read(&table("0.4.0", &["0.2.0"])).is_err());
        assert!(DshWindow::read(&table("0.4.0", &["0.4.0", "x"])).is_err());
    }
}
