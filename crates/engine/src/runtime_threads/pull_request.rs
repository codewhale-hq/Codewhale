use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ThreadPullRequestState {
    Open,
    Draft,
    Merged,
    Closed,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ThreadPullRequestRef {
    pub repository: String,
    pub number: u64,
    pub url: String,
    pub state: ThreadPullRequestState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_sha: Option<String>,
    pub recorded_at: DateTime<Utc>,
}

impl ThreadPullRequestRef {
    pub fn from_github_url(
        url: &str,
        repository: Option<&str>,
        number: Option<u64>,
        state: ThreadPullRequestState,
        head_sha: Option<&str>,
    ) -> Result<Self> {
        let parsed = url::Url::parse(url.trim()).context("pull request URL is invalid")?;
        anyhow::ensure!(
            parsed.scheme() == "https"
                && parsed
                    .host_str()
                    .is_some_and(|host| host.eq_ignore_ascii_case("github.com"))
                && parsed.port().is_none()
                && parsed.username().is_empty()
                && parsed.password().is_none()
                && parsed.query().is_none()
                && parsed.fragment().is_none(),
            "pull request URL must be an https://github.com pull request"
        );
        let segments = parsed
            .path_segments()
            .map(|segments| segments.collect::<Vec<_>>())
            .unwrap_or_default();
        let (owner, name, parsed_number) = match segments.as_slice() {
            [owner, name, "pull", number] | [owner, name, "pull", number, ""] => {
                (*owner, *name, number.parse::<u64>().ok())
            }
            _ => bail!("pull request URL must name owner/repo/pull/number"),
        };
        let owner_ok = !owner.is_empty()
            && owner.len() <= 39
            && owner.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        let name_ok = !name.is_empty()
            && name.len() <= 100
            && name != "."
            && name != ".."
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
        let parsed_number = parsed_number.filter(|number| *number > 0);
        anyhow::ensure!(
            owner_ok && name_ok && parsed_number.is_some(),
            "pull request URL must name owner/repo/pull/number"
        );
        let parsed_number = parsed_number.unwrap_or_default();
        let canonical_repository = format!("{owner}/{name}");
        if let Some(repository) = repository {
            anyhow::ensure!(
                repository
                    .trim()
                    .eq_ignore_ascii_case(&canonical_repository),
                "pull request repository does not match its URL"
            );
        }
        if let Some(number) = number {
            anyhow::ensure!(
                number == parsed_number,
                "pull request number does not match its URL"
            );
        }
        let head_sha = match head_sha.map(str::trim).filter(|sha| !sha.is_empty()) {
            Some(sha) => {
                anyhow::ensure!(
                    matches!(sha.len(), 40 | 64) && sha.chars().all(|c| c.is_ascii_hexdigit()),
                    "pull request head_sha must be a full commit hash"
                );
                Some(sha.to_ascii_lowercase())
            }
            None => None,
        };
        Ok(Self {
            url: format!("https://github.com/{canonical_repository}/pull/{parsed_number}"),
            repository: canonical_repository,
            number: parsed_number,
            state,
            head_sha,
            recorded_at: Utc::now(),
        })
    }
}
