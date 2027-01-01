use anyhow::{Error, Result};
use serde_json::Value as Json;

const RECEIPT: &str = "The pinned DSH compatibility receipt";

fn receipt() -> Result<Json> {
    serde_json::from_slice(crate::activation::DSH_COMPATIBILITY)
        .map_err(|_| Error::msg(format!("{RECEIPT} is unreadable.")))
}

fn version(value: &Json, field: &str) -> Result<semver::Version> {
    value
        .as_str()
        .and_then(|text| semver::Version::parse(text).ok())
        .ok_or_else(|| Error::msg(format!("{RECEIPT} has an invalid `{field}`.")))
}

pub(super) fn target_dsh_version() -> Result<semver::Version> {
    version(&receipt()?["target_dsh_version"], "target_dsh_version")
}

fn supported_from(receipt: &Json) -> Result<Vec<semver::Version>> {
    const FIELD: &str = "supported_dsh_versions";
    let target = version(&receipt["target_dsh_version"], "target_dsh_version")?;
    let versions = receipt[FIELD]
        .as_array()
        .ok_or_else(|| Error::msg(format!("{RECEIPT} lacks `{FIELD}`.")))?
        .iter()
        .map(|entry| version(entry, FIELD))
        .collect::<Result<Vec<_>>>()?;
    if !versions.contains(&target) {
        return Err(Error::msg(format!(
            "{RECEIPT} leaves its target version out of `{FIELD}`."
        )));
    }
    Ok(versions)
}

pub(crate) fn supported_dsh_versions() -> Result<Vec<semver::Version>> {
    supported_from(&receipt()?)
}

pub(crate) fn supported_dsh_label() -> String {
    match supported_dsh_versions() {
        Ok(mut versions) => {
            versions.sort();
            let listed: Vec<String> = versions.iter().map(ToString::to_string).collect();
            format!("DSH {}", listed.join(", "))
        }
        Err(error) => error.to_string(),
    }
}

#[derive(Clone, Copy)]
enum SemverBoundOp {
    Eq,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Clone)]
struct SemverBound {
    op: SemverBoundOp,
    version: semver::Version,
}

impl SemverBound {
    fn matches(&self, candidate: &semver::Version) -> bool {
        let ord = candidate.cmp_precedence(&self.version);
        match self.op {
            SemverBoundOp::Eq => ord.is_eq(),
            SemverBoundOp::Lt => ord.is_lt(),
            SemverBoundOp::Le => ord.is_le(),
            SemverBoundOp::Gt => ord.is_gt(),
            SemverBoundOp::Ge => ord.is_ge(),
        }
    }
}

enum ParsedPartialVersion {
    Wildcard,
    Major(u64),
    MajorMinor(u64, u64),
    Exact(semver::Version),
}

fn zero_prerelease(major: u64, minor: u64, patch: u64) -> semver::Version {
    semver::Version {
        major,
        minor,
        patch,
        pre: semver::Prerelease::new("0").expect("static prerelease"),
        build: semver::BuildMetadata::EMPTY,
    }
}

fn parse_partial_version(raw: &str) -> Result<ParsedPartialVersion, String> {
    let trimmed = raw.trim();
    let trimmed = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    if trimmed.is_empty() {
        return Err("empty version".into());
    }
    if matches!(trimmed, "*" | "x" | "X") {
        return Ok(ParsedPartialVersion::Wildcard);
    }
    let core = trimmed.split(['-', '+']).next().unwrap_or(trimmed);
    let segments: Vec<&str> = core.split('.').collect();
    let is_wild = |s: &str| matches!(s, "*" | "x" | "X");
    match segments.as_slice() {
        [maj] if is_wild(maj) => Ok(ParsedPartialVersion::Wildcard),
        [maj] if !trimmed.contains(['-', '+']) => {
            let major = maj
                .parse::<u64>()
                .map_err(|_| "invalid major".to_string())?;
            Ok(ParsedPartialVersion::Major(major))
        }
        [maj, min] if is_wild(maj) && is_wild(min) && !trimmed.contains(['-', '+']) => {
            Ok(ParsedPartialVersion::Wildcard)
        }
        [maj, min] if is_wild(min) && !trimmed.contains(['-', '+']) => {
            let major = maj
                .parse::<u64>()
                .map_err(|_| "invalid major".to_string())?;
            Ok(ParsedPartialVersion::Major(major))
        }
        [maj, min] if !trimmed.contains(['-', '+']) => {
            let major = maj
                .parse::<u64>()
                .map_err(|_| "invalid major".to_string())?;
            let minor = min
                .parse::<u64>()
                .map_err(|_| "invalid minor".to_string())?;
            Ok(ParsedPartialVersion::MajorMinor(major, minor))
        }
        [maj, min, pat] if is_wild(pat) && !trimmed.contains(['-', '+']) => {
            if is_wild(maj) && is_wild(min) {
                return Ok(ParsedPartialVersion::Wildcard);
            }
            let major = maj
                .parse::<u64>()
                .map_err(|_| "invalid major".to_string())?;
            if is_wild(min) {
                return Ok(ParsedPartialVersion::Major(major));
            }
            let minor = min
                .parse::<u64>()
                .map_err(|_| "invalid minor".to_string())?;
            Ok(ParsedPartialVersion::MajorMinor(major, minor))
        }
        _ => semver::Version::parse(trimmed)
            .map(ParsedPartialVersion::Exact)
            .map_err(|e| e.to_string()),
    }
}

fn parse_comparator_token(token: &str, out: &mut Vec<SemverBound>) -> Result<(), String> {
    let token = token.trim();
    if token.is_empty() {
        return Err("empty comparator".into());
    }
    if let Some(rest) = token.strip_prefix('^') {
        match parse_partial_version(rest)? {
            ParsedPartialVersion::Wildcard => {}
            ParsedPartialVersion::Major(major) => {
                out.push(SemverBound {
                    op: SemverBoundOp::Ge,
                    version: zero_prerelease(major, 0, 0),
                });
                out.push(SemverBound {
                    op: SemverBoundOp::Lt,
                    version: zero_prerelease(major.saturating_add(1), 0, 0),
                });
            }
            ParsedPartialVersion::MajorMinor(major, minor) => {
                out.push(SemverBound {
                    op: SemverBoundOp::Ge,
                    version: zero_prerelease(major, minor, 0),
                });
                let upper = if major > 0 {
                    zero_prerelease(major.saturating_add(1), 0, 0)
                } else {
                    zero_prerelease(0, minor.saturating_add(1), 0)
                };
                out.push(SemverBound {
                    op: SemverBoundOp::Lt,
                    version: upper,
                });
            }
            ParsedPartialVersion::Exact(version) => {
                let upper = if version.major > 0 {
                    zero_prerelease(version.major.saturating_add(1), 0, 0)
                } else if version.minor > 0 {
                    zero_prerelease(0, version.minor.saturating_add(1), 0)
                } else {
                    zero_prerelease(0, 0, version.patch.saturating_add(1))
                };
                out.push(SemverBound {
                    op: SemverBoundOp::Ge,
                    version,
                });
                out.push(SemverBound {
                    op: SemverBoundOp::Lt,
                    version: upper,
                });
            }
        }
        return Ok(());
    }
    if let Some(rest) = token.strip_prefix('~') {
        match parse_partial_version(rest)? {
            ParsedPartialVersion::Wildcard => {}
            ParsedPartialVersion::Major(major) => {
                out.push(SemverBound {
                    op: SemverBoundOp::Ge,
                    version: zero_prerelease(major, 0, 0),
                });
                out.push(SemverBound {
                    op: SemverBoundOp::Lt,
                    version: zero_prerelease(major.saturating_add(1), 0, 0),
                });
            }
            ParsedPartialVersion::MajorMinor(major, minor) => {
                out.push(SemverBound {
                    op: SemverBoundOp::Ge,
                    version: zero_prerelease(major, minor, 0),
                });
                out.push(SemverBound {
                    op: SemverBoundOp::Lt,
                    version: zero_prerelease(major, minor.saturating_add(1), 0),
                });
            }
            ParsedPartialVersion::Exact(version) => {
                let upper = zero_prerelease(version.major, version.minor.saturating_add(1), 0);
                out.push(SemverBound {
                    op: SemverBoundOp::Ge,
                    version,
                });
                out.push(SemverBound {
                    op: SemverBoundOp::Lt,
                    version: upper,
                });
            }
        }
        return Ok(());
    }
    if let Some(rest) = token.strip_prefix(">=") {
        match parse_partial_version(rest)? {
            ParsedPartialVersion::Wildcard => {}
            ParsedPartialVersion::Major(major) => out.push(SemverBound {
                op: SemverBoundOp::Ge,
                version: zero_prerelease(major, 0, 0),
            }),
            ParsedPartialVersion::MajorMinor(major, minor) => out.push(SemverBound {
                op: SemverBoundOp::Ge,
                version: zero_prerelease(major, minor, 0),
            }),
            ParsedPartialVersion::Exact(version) => out.push(SemverBound {
                op: SemverBoundOp::Ge,
                version,
            }),
        }
        return Ok(());
    }
    if let Some(rest) = token.strip_prefix("<=") {
        match parse_partial_version(rest)? {
            ParsedPartialVersion::Wildcard => {}
            ParsedPartialVersion::Major(major) => out.push(SemverBound {
                op: SemverBoundOp::Lt,
                version: zero_prerelease(major.saturating_add(1), 0, 0),
            }),
            ParsedPartialVersion::MajorMinor(major, minor) => out.push(SemverBound {
                op: SemverBoundOp::Lt,
                version: zero_prerelease(major, minor.saturating_add(1), 0),
            }),
            ParsedPartialVersion::Exact(version) => out.push(SemverBound {
                op: SemverBoundOp::Le,
                version,
            }),
        }
        return Ok(());
    }
    if let Some(rest) = token.strip_prefix('>') {
        match parse_partial_version(rest)? {
            ParsedPartialVersion::Wildcard => {
                return Err("impossible >* comparator".into());
            }
            ParsedPartialVersion::Major(major) => out.push(SemverBound {
                op: SemverBoundOp::Ge,
                version: zero_prerelease(major.saturating_add(1), 0, 0),
            }),
            ParsedPartialVersion::MajorMinor(major, minor) => out.push(SemverBound {
                op: SemverBoundOp::Ge,
                version: zero_prerelease(major, minor.saturating_add(1), 0),
            }),
            ParsedPartialVersion::Exact(version) => out.push(SemverBound {
                op: SemverBoundOp::Gt,
                version,
            }),
        }
        return Ok(());
    }
    if let Some(rest) = token.strip_prefix('<') {
        match parse_partial_version(rest)? {
            ParsedPartialVersion::Wildcard => {
                return Err("impossible <* comparator".into());
            }
            ParsedPartialVersion::Major(major) => out.push(SemverBound {
                op: SemverBoundOp::Lt,
                version: zero_prerelease(major, 0, 0),
            }),
            ParsedPartialVersion::MajorMinor(major, minor) => out.push(SemverBound {
                op: SemverBoundOp::Lt,
                version: zero_prerelease(major, minor, 0),
            }),
            ParsedPartialVersion::Exact(version) => out.push(SemverBound {
                op: SemverBoundOp::Lt,
                version,
            }),
        }
        return Ok(());
    }
    let rest = token.strip_prefix('=').unwrap_or(token);
    match parse_partial_version(rest)? {
        ParsedPartialVersion::Wildcard => {}
        ParsedPartialVersion::Major(major) => {
            out.push(SemverBound {
                op: SemverBoundOp::Ge,
                version: zero_prerelease(major, 0, 0),
            });
            out.push(SemverBound {
                op: SemverBoundOp::Lt,
                version: zero_prerelease(major.saturating_add(1), 0, 0),
            });
        }
        ParsedPartialVersion::MajorMinor(major, minor) => {
            out.push(SemverBound {
                op: SemverBoundOp::Ge,
                version: zero_prerelease(major, minor, 0),
            });
            out.push(SemverBound {
                op: SemverBoundOp::Lt,
                version: zero_prerelease(major, minor.saturating_add(1), 0),
            });
        }
        ParsedPartialVersion::Exact(version) => out.push(SemverBound {
            op: SemverBoundOp::Eq,
            version,
        }),
    }
    Ok(())
}

fn parse_npm_range(range: &str) -> Result<Vec<Vec<SemverBound>>, String> {
    let trimmed = range.trim();
    if trimmed.is_empty() || trimmed.starts_with("workspace:") {
        return Err("invalid range".into());
    }
    let mut clauses = Vec::new();
    for raw_clause in trimmed.split("||") {
        let clause = raw_clause.trim();
        if clause.is_empty() {
            clauses.push(Vec::new());
            continue;
        }
        let raw_tokens: Vec<&str> = clause.split_whitespace().collect();
        let mut merged_tokens = Vec::<String>::new();
        let mut idx = 0;
        while idx < raw_tokens.len() {
            let tok = raw_tokens[idx];
            if tok == "-" && !merged_tokens.is_empty() && idx + 1 < raw_tokens.len() {
                let low = merged_tokens.pop().expect("non-empty");
                let high = raw_tokens[idx + 1];
                merged_tokens.push(format!(">={low}"));
                merged_tokens.push(format!("<={high}"));
                idx += 2;
                continue;
            }
            if matches!(tok, ">=" | "<=" | ">" | "<" | "=" | "^" | "~")
                && idx + 1 < raw_tokens.len()
            {
                merged_tokens.push(format!("{tok}{}", raw_tokens[idx + 1]));
                idx += 2;
                continue;
            }
            merged_tokens.push(tok.to_string());
            idx += 1;
        }
        let mut bounds = Vec::new();
        for tok in &merged_tokens {
            parse_comparator_token(tok, &mut bounds)?;
        }
        clauses.push(bounds);
    }
    if clauses.is_empty() {
        return Err("empty range".into());
    }
    Ok(clauses)
}

pub(crate) fn match_supported_dsh_range(range: &str) -> Result<Option<semver::Version>, String> {
    let clauses = parse_npm_range(range)?;
    let supported = supported_dsh_versions().map_err(|e| e.to_string())?;
    for candidate in supported {
        if clauses
            .iter()
            .any(|bounds| bounds.iter().all(|bound| bound.matches(&candidate)))
        {
            return Ok(Some(candidate));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn supported_dsh_versions_accepts_022_rc2_through_rc5() {
        for range in [
            "0.2.2-rc.2",
            "0.2.2-rc.3",
            "0.2.2-rc.4",
            "0.2.2-rc.5",
            ">=0.2.2-rc.2 <0.2.3",
            "^0.2.2-rc.5",
        ] {
            let matched = match_supported_dsh_range(range).expect("valid semver range");
            assert!(matched.is_some(), "expected {range} to match");
        }
        assert!(
            match_supported_dsh_range("^0.2.3-alpha.1")
                .expect("valid semver range")
                .is_none()
        );
    }

    #[test]
    fn dsh_04_bundles_are_still_refused() {
        for range in ["0.4.0-rc.2", "^0.4.0-rc.1", ">=0.3.0", "~0.4.0"] {
            assert_eq!(match_supported_dsh_range(range), Ok(None), "{range}");
        }
    }

    #[test]
    fn the_receipt_lists_the_versions_and_a_bad_list_refuses() {
        let listed = supported_from(&receipt().unwrap()).unwrap();
        assert_eq!(listed, supported_dsh_versions().unwrap());
        for version in &listed {
            assert!(supported_dsh_label().contains(&version.to_string()));
        }
        for bad in [
            json!({"target_dsh_version": "1.0.0"}),
            json!({"target_dsh_version": "1.0.0", "supported_dsh_versions": []}),
            json!({"target_dsh_version": "1.0.0", "supported_dsh_versions": ["2.0.0"]}),
            json!({"target_dsh_version": "1.0.0", "supported_dsh_versions": ["1.0.0", "two"]}),
            json!({"target_dsh_version": "1.0.0", "supported_dsh_versions": ["1.0.0", 2]}),
            json!({"target_dsh_version": "one", "supported_dsh_versions": ["1.0.0"]}),
        ] {
            assert!(supported_from(&bad).is_err(), "{bad}");
        }
    }
}
