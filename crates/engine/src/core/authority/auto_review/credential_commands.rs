pub(super) fn prints_token(cmd: &str, args: &[String]) -> bool {
    let cmd = cmd.strip_suffix(".cmd").unwrap_or(cmd);
    let words: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .filter(|arg| !arg.starts_with('-'))
        .collect();
    let has = |wanted: &[&str]| words.windows(wanted.len()).any(|seen| seen == wanted);
    let flag = |wanted: &[&str]| args.iter().any(|arg| wanted.contains(&arg.as_str()));
    match cmd {
        "gh" => {
            words.starts_with(&["auth", "token"])
                || words.starts_with(&["auth", "status"]) && flag(&["-t", "--show-token"])
        }
        "security" => match words.first() {
            Some(&("find-generic-password" | "find-internet-password")) => args.iter().any(|arg| {
                arg.strip_prefix('-')
                    .is_some_and(|short| short.starts_with(['w', 'g']))
            }),
            Some(&"dump-keychain") => flag(&["-d"]),
            _ => false,
        },
        "aws" => {
            has(&["configure", "export-credentials"])
                || has(&["configure", "get", "aws_secret_access_key"])
                || has(&["configure", "get", "aws_session_token"])
                || has(&["ecr", "get-login-password"])
                || has(&["sts", "get-session-token"])
        }
        "gcloud" => {
            has(&["auth", "print-access-token"])
                || has(&["auth", "print-identity-token"])
                || has(&["application-default", "print-access-token"])
        }
        "az" => has(&["account", "get-access-token"]),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use crate::core::authority::RunOrigin;

    fn review(command: &str) -> (Option<AutoReviewSoftRule>, AutoReviewAction) {
        let home = tempfile::tempdir().unwrap();
        let workspace = home.path().join("app");
        std::fs::create_dir_all(&workspace).unwrap();
        let context = AutoReviewContext::from_tool_call_with_snapshots_and_home(
            "exec_shell",
            &json!({"command": command}),
            RunOrigin::Interactive,
            true,
            ApprovalMode::Auto,
            true,
            Some(&workspace),
            Some(home.path()),
            true,
        );
        let action = AutoReviewPolicy::default().evaluate(&context).action;
        (context.soft_rule, action)
    }

    #[test]
    fn commands_that_print_a_saved_token_are_credential_prints() {
        for command in [
            "gh auth token",
            "gh auth token --hostname github.com",
            "gh auth status --show-token",
            "cd app && gh auth token | pbcopy",
            "security find-generic-password -s codewhale -w",
            "security find-internet-password -g -s github.com",
            "security dump-keychain -d",
            "aws configure export-credentials --format env",
            "aws --profile prod configure export-credentials",
            "aws configure get aws_secret_access_key",
            "aws sts get-session-token",
            "gcloud auth print-access-token",
            "gcloud --project shop auth application-default print-access-token",
            "az account get-access-token --resource https://graph.microsoft.com",
        ] {
            assert_eq!(
                review(command),
                (
                    Some(AutoReviewSoftRule::PrintCredentials),
                    AutoReviewAction::AskUser
                ),
                "{command}"
            );
        }
    }

    #[test]
    fn account_commands_that_print_no_secret_stay_ordinary() {
        for command in [
            "gh auth status",
            "gh pr view 12",
            "security find-generic-password -s codewhale",
            "security list-keychains",
            "aws configure list",
            "aws configure get region",
            "aws sts get-caller-identity",
            "gcloud auth list",
            "az account show",
        ] {
            assert_eq!(review(command).0, None, "{command}");
        }
    }
}
