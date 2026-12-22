use codewhale_execpolicy::{
    AskForApproval, ExecPolicyContext, ExecPolicyEngine, PermissionAction, Ruleset, ToolAskRule,
};

struct AuthorizationCase {
    name: &'static str,
    engine: ExecPolicyEngine,
    command: &'static str,
    approval: AskForApproval,
    expected_allow: bool,
    expected_approval: bool,
    expected_phase: &'static str,
    expected_action: Option<PermissionAction>,
    expected_rule: Option<&'static str>,
}

fn command_rule(command: &str, action: PermissionAction) -> ToolAskRule {
    ToolAskRule {
        action,
        ..ToolAskRule::exec_shell(command)
    }
}

fn tool_rule(action: PermissionAction) -> ToolAskRule {
    ToolAskRule {
        action,
        ..ToolAskRule::new("exec_shell")
    }
}

#[test]
fn authorization_order_contract_matches_documented_precedence() {
    let cases = vec![
        AuthorizationCase {
            name: "hard denied prefix beats typed allow",
            engine: ExecPolicyEngine::with_rulesets(vec![
                Ruleset::user(vec![], vec!["cargo publish".to_string()])
                    .with_ask_rules(vec![command_rule("cargo publish", PermissionAction::Allow)]),
            ]),
            command: "cargo publish --dry-run",
            approval: AskForApproval::OnRequest,
            expected_allow: false,
            expected_approval: false,
            expected_phase: "forbidden",
            expected_action: None,
            expected_rule: Some("cargo publish"),
        },
        AuthorizationCase {
            name: "higher typed layer beats lower action and specificity",
            engine: ExecPolicyEngine::with_rulesets(vec![
                Ruleset::agent(vec![], vec![]).with_ask_rules(vec![command_rule(
                    "cargo test --workspace",
                    PermissionAction::Deny,
                )]),
                Ruleset::user(vec![], vec![])
                    .with_ask_rules(vec![command_rule("cargo test", PermissionAction::Allow)]),
            ]),
            command: "cargo test --workspace",
            approval: AskForApproval::OnRequest,
            expected_allow: true,
            expected_approval: false,
            expected_phase: "allowed",
            expected_action: Some(PermissionAction::Allow),
            expected_rule: Some("tool=exec_shell command=cargo test"),
        },
        AuthorizationCase {
            name: "typed action beats specificity inside one layer",
            engine: ExecPolicyEngine::with_rulesets(vec![
                Ruleset::user(vec![], vec![]).with_ask_rules(vec![
                    tool_rule(PermissionAction::Deny),
                    command_rule("cargo test --workspace", PermissionAction::Allow),
                ]),
            ]),
            command: "cargo test --workspace",
            approval: AskForApproval::OnRequest,
            expected_allow: false,
            expected_approval: false,
            expected_phase: "forbidden",
            expected_action: Some(PermissionAction::Deny),
            expected_rule: Some("tool=exec_shell"),
        },
        AuthorizationCase {
            name: "specificity breaks a same-layer same-action tie",
            engine: ExecPolicyEngine::with_rulesets(vec![
                Ruleset::user(vec![], vec![]).with_ask_rules(vec![
                    tool_rule(PermissionAction::Allow),
                    command_rule("cargo test", PermissionAction::Allow),
                ]),
            ]),
            command: "cargo test --workspace",
            approval: AskForApproval::OnRequest,
            expected_allow: true,
            expected_approval: false,
            expected_phase: "allowed",
            expected_action: Some(PermissionAction::Allow),
            expected_rule: Some("tool=exec_shell command=cargo test"),
        },
        AuthorizationCase {
            name: "typed ask beats a trusted prefix",
            engine: ExecPolicyEngine::with_rulesets(vec![
                Ruleset::user(vec!["cargo test".to_string()], vec![])
                    .with_ask_rules(vec![command_rule("cargo test", PermissionAction::Ask)]),
            ]),
            command: "cargo test --workspace",
            approval: AskForApproval::UnlessTrusted,
            expected_allow: true,
            expected_approval: true,
            expected_phase: "needs_approval",
            expected_action: Some(PermissionAction::Ask),
            expected_rule: Some("tool=exec_shell command=cargo test"),
        },
        AuthorizationCase {
            name: "typed ask fails closed when prompts are forbidden",
            engine: ExecPolicyEngine::with_rulesets(vec![
                Ruleset::user(vec![], vec![])
                    .with_ask_rules(vec![command_rule("cargo test", PermissionAction::Ask)]),
            ]),
            command: "cargo test --workspace",
            approval: AskForApproval::Never,
            expected_allow: false,
            expected_approval: false,
            expected_phase: "forbidden",
            expected_action: Some(PermissionAction::Ask),
            expected_rule: Some("tool=exec_shell command=cargo test"),
        },
        AuthorizationCase {
            name: "trusted prefix feeds the approval fallback",
            engine: ExecPolicyEngine::with_rulesets(vec![Ruleset::user(
                vec!["cargo test".to_string()],
                vec![],
            )]),
            command: "cargo test --workspace",
            approval: AskForApproval::UnlessTrusted,
            expected_allow: true,
            expected_approval: false,
            expected_phase: "allowed",
            expected_action: None,
            expected_rule: Some("cargo test"),
        },
    ];

    for case in cases {
        let decision = case
            .engine
            .check(ExecPolicyContext {
                command: case.command,
                cwd: "/workspace",
                tool: Some("exec_shell"),
                path: None,
                ask_for_approval: case.approval,
                sandbox_mode: Some("workspace-write"),
            })
            .unwrap_or_else(|error| panic!("{}: policy check failed: {error}", case.name));

        assert_eq!(decision.allow, case.expected_allow, "{}: allow", case.name);
        assert_eq!(
            decision.requires_approval, case.expected_approval,
            "{}: requires_approval",
            case.name
        );
        assert_eq!(
            decision.requirement.phase(),
            case.expected_phase,
            "{}: phase",
            case.name
        );
        assert_eq!(
            decision.matched_action, case.expected_action,
            "{}: matched action",
            case.name
        );
        assert_eq!(
            decision.matched_rule.as_deref(),
            case.expected_rule,
            "{}: matched rule",
            case.name
        );
    }
}

fn decide(engine: &ExecPolicyEngine, command: &str, narrow: bool) -> (bool, bool) {
    let decision = engine
        .check_with_narrow_allow(
            ExecPolicyContext {
                command,
                cwd: "/workspace",
                tool: Some("exec_shell"),
                path: None,
                ask_for_approval: AskForApproval::OnFailure,
                sandbox_mode: None,
            },
            narrow,
        )
        .expect("policy check")
        .decision;
    (decision.allow, decision.requires_approval)
}

#[test]
fn an_ask_rule_covers_every_spelling_of_its_command() {
    let engine =
        ExecPolicyEngine::with_rulesets(vec![Ruleset::user(vec![], vec![]).with_ask_rules(vec![
            tool_rule(PermissionAction::Allow),
            command_rule("touch", PermissionAction::Ask),
            command_rule("git push", PermissionAction::Ask),
        ])]);
    for command in [
        "touch a",
        "/usr/bin/touch a",
        "\\touch a",
        "t'o'uch a",
        "\"touch\" a",
        "env X=1 touch a",
        "X=1 touch a",
        "sh -c 'touch a'",
        "ls && touch a",
        "echo $(touch a)",
        "git push",
        "git -C sub push",
        "git -c a=b push origin main",
        "$TOOL a",
    ] {
        for narrow in [false, true] {
            assert_eq!(
                decide(&engine, command, narrow),
                (true, true),
                "{command} narrow={narrow}"
            );
        }
    }
    for command in ["ls", "echo touch", "git status", "git log push", "touchy a"] {
        assert_eq!(decide(&engine, command, false), (true, false), "{command}");
    }
}

#[test]
fn an_ask_rule_keeps_its_place_in_the_rule_order() {
    let exact = ToolAskRule {
        command_exact: true,
        ..command_rule("$TOOL a", PermissionAction::Allow)
    };
    let engine = ExecPolicyEngine::with_rulesets(vec![
        Ruleset::agent(vec![], vec![])
            .with_ask_rules(vec![command_rule("touch", PermissionAction::Ask)]),
        Ruleset::user(vec![], vec![]).with_ask_rules(vec![
            tool_rule(PermissionAction::Allow),
            command_rule("make", PermissionAction::Ask),
            exact,
        ]),
    ]);
    assert_eq!(decide(&engine, "/usr/bin/touch a", false), (true, false));
    assert_eq!(decide(&engine, "$TOOL a", false), (true, false));
    assert_eq!(decide(&engine, "$TOOL b", false), (true, true));
}

#[test]
fn a_deny_rule_holds_when_its_subcommand_is_only_known_at_run_time() {
    let promoted = ExecPolicyEngine::with_rulesets(vec![Ruleset::user(
        vec![],
        vec!["git push".to_string(), "npm run deploy".to_string()],
    )]);
    let typed =
        ExecPolicyEngine::with_rulesets(vec![Ruleset::user(vec![], vec![]).with_ask_rules(vec![
            command_rule("git push", PermissionAction::Deny),
            command_rule("npm run deploy", PermissionAction::Deny),
        ])]);
    let file = codewhale_execpolicy::toml_rules::ExecPolicyConfig::parse(
        "[rules.a]\ndeny = [\"git push\", \"npm run deploy\"]\n",
    )
    .expect("rules");
    let denied = |command: &str| {
        matches!(
            file.evaluate(command),
            codewhale_execpolicy::toml_rules::RuleDecision::Deny(_)
        )
    };
    for command in [
        "s=push; git $s origin main",
        "git $s",
        "git \"$s\" origin",
        "git p$s origin",
        "git $(echo push)",
        "git `echo push`",
        "git {push,origin}",
        "git pus* origin",
        "sudo git $s",
        "/usr/bin/git $s",
        "git -C sub $s",
        "git --no-pager $s origin",
        "sh -c 'git $s'",
        "find . -exec git $s {} +",
        "npm run $s",
        "npm $a deploy",
    ] {
        assert_eq!(
            decide(&promoted, command, false),
            (false, false),
            "{command}"
        );
        assert_eq!(decide(&typed, command, false), (false, false), "{command}");
        assert_eq!(decide(&typed, command, true), (false, false), "{command}");
        assert!(denied(command), "{command}");
    }
    for command in [
        "git log $FLAGS",
        "git diff \"$A\"..HEAD",
        "git -C \"$REPO\" status",
        "git --git-dir $D log",
        "git l$x",
        "git '$s'",
        "npm run test:$x",
        "npm test $x",
        "echo $s",
    ] {
        assert_eq!(
            decide(&promoted, command, false),
            (true, false),
            "{command}"
        );
        assert_eq!(decide(&typed, command, false), (true, false), "{command}");
        assert!(!denied(command), "{command}");
    }
}

#[test]
fn an_option_that_may_take_a_value_does_not_hide_a_run_time_subcommand() {
    let engine = ExecPolicyEngine::with_rulesets(vec![
        Ruleset::user(vec![], vec![]).with_ask_rules(
            [
                "docker compose down",
                "kubectl delete",
                "gh release delete",
                "git push origin",
            ]
            .map(|rule| command_rule(rule, PermissionAction::Deny))
            .to_vec(),
        ),
    ]);
    for command in [
        "docker compose -f compose.yml $s",
        "docker compose -f compose.yml -p app $s",
        "docker compose --file=compose.yml $s",
        "docker compose --ansi never $s",
        "docker --tls compose $s",
        "docker -H host compose $s",
        "kubectl --as admin $s",
        "kubectl --as admin -n prod $s pod",
        "gh --hostname h $s",
        "gh --hostname h release $s",
        "git push --receive-pack x $s",
    ] {
        assert_eq!(decide(&engine, command, false), (false, false), "{command}");
    }
    for command in [
        "git log $FLAGS",
        "git --no-pager log $FLAGS",
        "git -c color.ui=never log $FLAGS",
        "docker compose -f compose.yml up $s",
        "docker ps -a $FILTER",
        "kubectl --as=admin get $s",
        "kubectl -n $NS get pods",
    ] {
        assert_eq!(decide(&engine, command, false), (true, false), "{command}");
    }
}

#[test]
fn an_ask_rule_prompts_when_its_subcommand_is_only_known_at_run_time() {
    let engine =
        ExecPolicyEngine::with_rulesets(vec![Ruleset::user(vec![], vec![]).with_ask_rules(vec![
            tool_rule(PermissionAction::Allow),
            command_rule("git push", PermissionAction::Ask),
        ])]);
    assert_eq!(decide(&engine, "git $s origin", false), (true, true));
    let ask_only = ExecPolicyEngine::with_rulesets(vec![
        Ruleset::user(vec![], vec![])
            .with_ask_rules(vec![command_rule("git push", PermissionAction::Ask)]),
    ]);
    assert_eq!(decide(&ask_only, "git $s origin", false), (true, true));
    assert_eq!(decide(&ask_only, "git status \"$x\"", false), (true, false));
}
