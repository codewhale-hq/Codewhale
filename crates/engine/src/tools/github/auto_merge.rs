use super::cli;
use crate::tools::spec::{ToolContext, ToolError};
use serde::Serialize;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Serialize)]
pub struct Proposal {
    pub number: u64,
    pub repo: String,
    pub head: String,
    pub base: String,
    pub dry: bool,
}

impl Proposal {
    pub fn parse(input: &Value) -> Result<Self, ToolError> {
        use crate::tools::spec::{optional_bool, required_str, required_u64};
        let oid = |field| {
            let value = required_str(input, field)?;
            if value.len() != 40 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(ToolError::invalid_input(
                    "Pass full head and base commit IDs from pr_context",
                ));
            }
            Ok(value.to_ascii_lowercase())
        };
        let number = required_u64(input, "number")?;
        if number == 0 || number > i32::MAX as u64 {
            return Err(ToolError::invalid_input("Invalid PR number"));
        }
        Ok(Self {
            number,
            repo: required_str(input, "repo")?.into(),
            head: oid("head_oid")?,
            base: oid("base_oid")?,
            dry: optional_bool(input, "dry_run", true)?,
        })
    }

    fn validate(&self, pr: &Value, policy: &str) -> Result<(), ToolError> {
        let branch = pr["baseRefName"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| ToolError::permission_denied("Missing base branch"))?;
        if policy != format!("{}@{branch}", self.repo)
            || pr["url"] != format!("https://github.com/{}/pull/{}", self.repo, self.number)
            || pr["headRefOid"] != self.head
            || pr["baseRefOid"] != self.base
            || pr["isDraft"] != false
            || pr["state"] != "OPEN"
            || pr["reviewDecision"] != "APPROVED"
            || pr["mergeable"] != "MERGEABLE"
            || pr["mergeStateStatus"] != "BLOCKED"
            || !pr.get("autoMergeRequest").is_some_and(Value::is_null)
            || pr["id"].as_str().is_none_or(str::is_empty)
        {
            return Err(ToolError::permission_denied(
                "Auto-merge requires a policy match, unchanged commits and an approved, conflict-free, blocked PR without an existing request. Refresh pr_context.",
            ));
        }
        Ok(())
    }

    pub(super) async fn prepare(
        &self,
        context: &ToolContext,
        cancel: &CancellationToken,
    ) -> Result<(cli::HostTarget, Value), ToolError> {
        let policy = std::env::var("CODEWHALE_GITHUB_AUTO_MERGE").unwrap_or_default();
        if context.owner_agent_id.is_some()
            || !policy
                .split_once('@')
                .is_some_and(|(r, b)| r == self.repo && !b.is_empty())
            || ["GH_REPO", "GH_HOST"]
                .iter()
                .any(|v| std::env::var_os(v).is_some())
        {
            return Err(ToolError::permission_denied(
                "Agent auto-merge needs an explicit owner/repo@branch launch policy, a root session and no GitHub target overrides.",
            ));
        }
        let target = cli::host_target(context, cancel).await?;
        if target.repo != format!("github.com/{}", self.repo) {
            return Err(ToolError::permission_denied(
                "Auto-merge requires the policy repository as origin",
            ));
        }
        if !cli::host_git_status(context, cancel)
            .await?
            .trim()
            .is_empty()
            || cli::host_git(context, &["rev-parse", "HEAD"], cancel)
                .await?
                .trim()
                != self.head
        {
            return Err(ToolError::permission_denied(
                "A clean checkout of the reviewed PR head is required",
            ));
        }
        let raw=cli::host_gh(context,&target,&["pr","view",&self.number.to_string(),"--json","id,url,state,isDraft,baseRefName,headRefOid,baseRefOid,reviewDecision,mergeable,mergeStateStatus,autoMergeRequest"],None,cancel).await?;
        let pr: Value = serde_json::from_str(&raw)
            .map_err(|_| ToolError::execution_failed("Invalid PR status"))?;
        self.validate(&pr, &policy)?;
        Ok((target, pr))
    }

    pub(super) async fn submit(
        &self,
        context: &ToolContext,
        target: &cli::HostTarget,
        pr: &Value,
        cancel: &CancellationToken,
    ) -> Result<(), ToolError> {
        let body = json!({"query":"mutation($id:ID!, $oid:GitObjectID!) { enablePullRequestAutoMerge(input:{pullRequestId:$id,expectedHeadOid:$oid,mergeMethod:MERGE}) { pullRequest { id headRefOid autoMergeRequest { enabledAt } } } }","variables":{"id":pr["id"],"oid":self.head}});
        let raw = cli::host_gh(
            context,
            target,
            &["api", "graphql", "--hostname", "github.com", "--input", "-"],
            Some(body.to_string().as_bytes()),
            cancel,
        )
        .await?;
        let response: Value = serde_json::from_str(&raw)
            .map_err(|_| ToolError::execution_failed("Unreadable auto-merge receipt"))?;
        let result = &response["data"]["enablePullRequestAutoMerge"]["pullRequest"];
        if response.get("errors").is_some()
            || result["id"] != pr["id"]
            || result["headRefOid"] != self.head
            || !result["autoMergeRequest"]["enabledAt"].is_string()
        {
            return Err(ToolError::execution_failed(
                "No matching auto-merge receipt",
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn policy_binds_repository_target_and_reviewed_commits_and_defaults_to_preview() {
        let input = json!({"repo":"org/product","number":42,"head_oid":"a".repeat(40),"base_oid":"b".repeat(40)});
        let proposal = Proposal::parse(&input).unwrap();
        assert!(proposal.dry);
        let pr = json!({"id":"P","url":"https://github.com/org/product/pull/42","headRefOid":input["head_oid"],"baseRefOid":input["base_oid"],"baseRefName":"main","isDraft":false,"state":"OPEN","reviewDecision":"APPROVED","mergeable":"MERGEABLE","mergeStateStatus":"BLOCKED","autoMergeRequest":null});
        let policy = "org/product@main";
        proposal.validate(&pr, policy).unwrap();
        for denied in ["", "org/product@other", "other/product@main", "*@main"] {
            assert!(proposal.validate(&pr, denied).is_err());
        }
        for (key, value) in [
            ("headRefOid", json!("c".repeat(40))),
            ("baseRefOid", json!("d".repeat(40))),
            ("isDraft", json!(true)),
            ("state", json!("CLOSED")),
            ("reviewDecision", json!("CHANGES_REQUESTED")),
            ("mergeable", json!("CONFLICTING")),
            ("mergeStateStatus", json!("CLEAN")),
            ("autoMergeRequest", json!({})),
            ("url", json!("https://github.com/org/product/pull/43")),
        ] {
            let mut changed = pr.clone();
            changed[key] = value;
            assert!(proposal.validate(&changed, policy).is_err(), "{key}");
        }
    }
    #[test]
    fn pr_status_keeps_linked_issues_without_commit_message_or_email() {
        let raw = super::super::pr_status(
            json!({"closingIssuesReferences":[{"number":7}],"autoMergeRequest":{"mergeMethod":"MERGE","authorEmail":"private","commitBody":"private"}}),
        );
        assert_eq!(raw["closingIssuesReferences"][0]["number"], 7);
        assert_eq!(raw["autoMergeRequest"], json!({"mergeMethod":"MERGE"}));
    }
}
